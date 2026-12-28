use super::{diagnostic, AcsResult, ErrorKind, SessionBinding};
use crate::contracts::event::EventKind;
use crate::observe::{
    self,
    process::{ProcessIdentity, ProcessSampler},
    Snapshot, SnapshotSource,
};

/// Only implemented by an authenticated, bounded read-only IPC client.
/// Revoke on detach or exit. Scope both the snapshot and inventory at source.
pub trait MonitorClient {
    fn read(
        &mut self,
        binding: &SessionBinding,
    ) -> AcsResult<(Snapshot, Option<Vec<ProcessIdentity>>)>;
}

pub struct Foreground<C> {
    binding: SessionBinding,
    client: C,
    sampler: ProcessSampler,
}

impl<C: MonitorClient> Foreground<C> {
    pub fn new(binding: SessionBinding, client: C) -> Self {
        Self {
            binding,
            client,
            sampler: ProcessSampler::default(),
        }
    }
    pub fn run(mut self) -> Result<(), observe::MonitorError> {
        observe::run(&mut self)
    }
}

impl<C: MonitorClient> SnapshotSource for Foreground<C> {
    fn snapshot(&mut self) -> AcsResult<Snapshot> {
        let (mut snapshot, inventory) = self.client.read(&self.binding)?;
        let [session] = snapshot.sessions.as_slice() else {
            return Err(diagnostic(
                ErrorKind::Transport,
                "Bound session unavailable.",
            ));
        };
        if session.binding != self.binding
            || session.events.iter().any(|event| match &event.event.kind {
                EventKind::Receipt(r) => r.binding != self.binding,
                EventKind::Recovery { binding, .. } => binding != &self.binding,
                _ => false,
            })
        {
            return Err(diagnostic(
                ErrorKind::Authorization,
                "Monitor binding mismatch.",
            ));
        }
        if matches!(session.state, observe::AgentState::Exited) {
            return Err(diagnostic(ErrorKind::Transport, "Bound session exited."));
        }
        snapshot.processes = self.sampler.sample(inventory.as_deref());
        Ok(snapshot)
    }
}

use std::{
    io::Read,
    os::unix::net::UnixStream,
    time::{Duration, Instant},
};

/// A dedicated push-only snapshot stream, already subscribed to one binding.
/// Peer identity comes from trusted supervisor lifecycle metadata.
pub struct SocketClient<D> {
    stream: UnixStream,
    binding: SessionBinding,
    decode: D,
}

pub type Readout = (Snapshot, Option<Vec<ProcessIdentity>>);
impl<D: FnMut(&[u8]) -> AcsResult<Readout>> SocketClient<D> {
    pub fn attach(
        stream: UnixStream,
        binding: SessionBinding,
        peer: ProcessIdentity,
        decode: D,
    ) -> AcsResult<Self> {
        let cred = rustix::net::sockopt::socket_peercred(&stream).map_err(|_| {
            diagnostic(
                ErrorKind::Authorization,
                "Cannot authenticate monitor peer.",
            )
        })?;
        if cred.uid != rustix::process::geteuid()
            || cred.pid.as_raw_nonzero().get() as u32 != peer.pid
            || observe::process::identify(peer.pid) != Some(peer)
        {
            return Err(diagnostic(
                ErrorKind::Authorization,
                "Unexpected monitor peer.",
            ));
        }
        Ok(Self {
            stream,
            binding,
            decode,
        })
    }
}

impl<D: FnMut(&[u8]) -> AcsResult<Readout>> MonitorClient for SocketClient<D> {
    fn read(&mut self, binding: &SessionBinding) -> AcsResult<Readout> {
        if binding != &self.binding {
            return Err(diagnostic(
                ErrorKind::Authorization,
                "Wrong IPC subscription.",
            ));
        }
        let deadline = Instant::now() + Duration::from_secs(2);
        let mut fill = |mut buffer: &mut [u8]| -> AcsResult<()> {
            while !buffer.is_empty() {
                let remaining = deadline.saturating_duration_since(Instant::now());
                let count = self
                    .stream
                    .set_read_timeout(Some(remaining))
                    .and_then(|_| self.stream.read(buffer))
                    .map_err(|_| diagnostic(ErrorKind::Transport, "Snapshot read failed."))?;
                if count == 0 {
                    return Err(diagnostic(
                        ErrorKind::Transport,
                        "Snapshot source detached.",
                    ));
                }
                buffer = &mut buffer[count..];
            }
            Ok(())
        };
        let mut header = [0; 4];
        fill(&mut header)?;
        let length = u32::from_be_bytes(header) as usize;
        if !(1..=65536).contains(&length) {
            return Err(diagnostic(
                ErrorKind::Contract,
                "Invalid snapshot frame length.",
            ));
        }
        let mut bytes = vec![0; length];
        fill(&mut bytes)?;
        (self.decode)(&bytes)
    }
}
