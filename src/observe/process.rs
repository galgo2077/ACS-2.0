//! Linux process counters for an inventory supplied by the authorized adapter.

use std::{
    collections::{HashMap, HashSet},
    fs,
    time::Instant,
};

use super::ProcessMetrics;

#[derive(Clone, Copy, Debug, Hash, PartialEq, Eq)]
pub struct ProcessIdentity {
    pub pid: u32,
    /// Field 22 of /proc/PID/stat, used to reject PID reuse.
    pub start_ticks: u64,
}

#[derive(Default)]
pub struct ProcessSampler {
    previous: Option<(Instant, HashMap<ProcessIdentity, u64>)>,
}

impl ProcessSampler {
    /// None marks an unavailable or incomplete inventory. A known empty union
    /// has zero RSS and CPU. Call only while the monitor is open.
    pub fn sample(&mut self, inventory: Option<&[ProcessIdentity]>) -> ProcessMetrics {
        let Some(inventory) = inventory else {
            self.previous = None;
            return ProcessMetrics::default();
        };
        let now = Instant::now();
        let identities: HashSet<_> = inventory.iter().copied().collect();
        let mut rss_bytes = Some(0_u64);
        let mut ticks = HashMap::new();
        for identity in &identities {
            let Some(stat) =
                read_stat(identity.pid).filter(|stat| stat.start_ticks == identity.start_ticks)
            else {
                self.previous = None;
                return ProcessMetrics::default();
            };
            if let Some(cpu_ticks) = stat.cpu_ticks {
                ticks.insert(*identity, cpu_ticks);
            }
            rss_bytes = rss_bytes
                .zip(stat.rss_bytes)
                .and_then(|(total, rss)| total.checked_add(rss));
        }

        let mut cpu_percent = None;
        if identities.is_empty() {
            cpu_percent = Some(0.0);
        } else if let Some((then, previous)) = &self.previous {
            let seconds = now.duration_since(*then).as_secs_f64();
            let ticks_per_second = rustix::param::clock_ticks_per_second();
            if seconds > 0.0
                && ticks_per_second > 0
                && previous.len() == ticks.len()
                && ticks.len() == identities.len()
            {
                let delta = ticks.iter().try_fold(0_u64, |sum, (identity, current)| {
                    sum.checked_add(current.checked_sub(*previous.get(identity)?)?)
                });
                cpu_percent =
                    delta.map(|delta| (delta as f64 / ticks_per_second as f64 / seconds) * 100.0);
            }
        }
        self.previous = Some((now, ticks));
        ProcessMetrics {
            processes: Some(identities.len()),
            cpu_percent,
            rss_bytes,
        }
    }
}

struct Stat {
    start_ticks: u64,
    cpu_ticks: Option<u64>,
    rss_bytes: Option<u64>,
}

fn read_stat(pid: u32) -> Option<Stat> {
    let bytes = fs::read(format!("/proc/{pid}/stat")).ok()?;
    // comm can contain spaces, right parentheses and non-UTF-8 bytes.
    let end = bytes.iter().rposition(|byte| *byte == b')')?;
    let tail = std::str::from_utf8(bytes.get(end + 1..)?).ok()?;
    let fields: Vec<_> = tail.split_ascii_whitespace().take(22).collect();
    let start_ticks = fields.get(19)?.parse().ok()?;
    let cpu_ticks = fields[11]
        .parse::<u64>()
        .ok()
        .zip(fields[12].parse::<u64>().ok())
        .and_then(|(user, system)| user.checked_add(system));
    let rss_bytes = fields
        .get(21)
        .and_then(|field| field.parse::<u64>().ok())
        .and_then(|pages| pages.checked_mul(rustix::param::page_size() as u64));
    Some(Stat {
        start_ticks,
        cpu_ticks,
        rss_bytes,
    })
}

/// Take the identity of a process already authorized by the caller.
pub fn identify(pid: u32) -> Option<ProcessIdentity> {
    read_stat(pid).map(|stat| ProcessIdentity {
        pid,
        start_ticks: stat.start_ticks,
    })
}
