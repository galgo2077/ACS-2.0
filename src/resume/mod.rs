//! Exact-thread recovery. One supervisor owns the private ledger and serializes
//! settings changes, cancellations, provider events and native alarm deliveries.
mod state;
#[cfg(test)]
mod tests;

use std::{path::PathBuf, time::SystemTime};

use crate::contracts::{
    config::ResumeSettings,
    error::{AcsResult, Diagnostic, ErrorKind},
    platform::{DefaultTerminal, TerminalHandoff, WakeRecord, WakeScheduler, WakeState},
    session::{EvidenceRef, NativeInvocation, ServerScope, SessionBinding, TurnId},
};
pub use state::PrivateState;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pause {
    pub binding: SessionBinding,
    pub cwd: PathBuf,
    pub last_turn_id: Option<TurnId>,
    pub approved_intent_ref: EvidenceRef,
    /// Monotonically increasing for this exact binding, including across restarts.
    pub generation: u64,
}

#[derive(Clone, Debug)]
pub struct Reset {
    pub deadline_utc: SystemTime,
    pub evidence: EvidenceRef,
}

#[derive(Clone)]
pub enum Access {
    /// Only an authoritative blocking limit. Estimates and counters are not resets.
    Blocked(Option<Reset>),
    Available,
    Unknown,
}

pub trait Provider {
    /// Read-only native evidence. Return the actual identity observed.
    fn access(&mut self, expected: &ServerScope) -> AcsResult<(ServerScope, Access)>;
}

#[derive(Clone, PartialEq, Eq)]
pub enum Task {
    Unfinished,
    Running,
    Completed,
    Cancelled,
    Unknown,
}

#[derive(Clone)]
pub struct Status {
    /// Independently verified live binding, including the current worktree.
    pub binding: SessionBinding,
    pub cwd: PathBuf,
    pub last_turn_id: Option<TurnId>,
    /// Some only for still-authorized evidence covering this exact pause.
    pub approved_intent_ref: Option<EvidenceRef>,
    pub task: Task,
    pub active_writer: bool,
    /// True only when there are no outstanding or uncertain mutations.
    pub effects_clear: bool,
    pub terminal_attached: bool,
}

pub trait Threads {
    fn inspect(&mut self, pause: &Pause) -> AcsResult<Status>;

    /// Atomically revalidate authorization, access, writer and turn preconditions
    /// at dispatch. Continue only the approved intent. Never retry internally.
    fn continue_once(&mut self, record: &WakeRecord) -> AcsResult<()>;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    Stale,
    WaitingForReset,
    Armed,
    Held,
    AwaitingTerminal,
    Uncertain,
    Recovered,
    Cancelled,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Attempt {
    None,
    Opening,
    Sending,
    Superseded,
}

struct Entry {
    pause: Pause,
    reset: Option<Reset>,
    state: WakeState,
    attempt: Attempt,
}

impl Entry {
    fn record(&self) -> AcsResult<WakeRecord> {
        let reset = self.reset.as_ref().ok_or_else(invalid)?;
        let p = &self.pause;
        Ok(WakeRecord {
            binding: p.binding.clone(),
            cwd: p.cwd.clone(),
            deadline_utc: reset.deadline_utc,
            reset_evidence: reset.evidence.clone(),
            last_turn_id: p.last_turn_id.clone(),
            approved_intent_ref: p.approved_intent_ref.clone(),
            generation: p.generation,
            state: self.state,
        })
    }
}

pub struct Coordinator<'a> {
    pub store: &'a mut PrivateState,
    pub now: &'a dyn Fn() -> SystemTime,
    pub provider: &'a mut dyn Provider,
    pub threads: &'a mut dyn Threads,
    pub scheduler: &'a mut dyn WakeScheduler,
    /// Scoped by the supervisor to the verified identity and worktree.
    pub terminal: &'a dyn Fn(&SessionBinding) -> AcsResult<&'a dyn DefaultTerminal>,
    pub settings: &'a ResumeSettings,
    /// True only when the platform supports and separately authorizes it.
    pub system_wake_authorized: bool,
}

impl Coordinator<'_> {
    pub fn pause(&mut self, pause: Pause) -> AcsResult<Outcome> {
        validate(&pause)?;
        if let Some(mut old) = self.store.load(&pause.binding)? {
            if pause.generation < old.pause.generation {
                return Ok(Outcome::Stale);
            }
            if pause.generation == old.pause.generation {
                if old.pause != pause || old.pause.cwd.as_os_str() != pause.cwd.as_os_str() {
                    return Err(invalid());
                }
                return self.register(&mut old);
            }
            // A new alarm generation is not permission to replay a turn.
            if old.attempt == Attempt::Sending && old.state != WakeState::Recovered {
                return Ok(Outcome::Uncertain);
            }
            if old.pause.last_turn_id == pause.last_turn_id
                && (old.state == WakeState::Recovered
                    || (old.state == WakeState::Cancelled && old.attempt != Attempt::Superseded)
                    || old.attempt == Attempt::Opening)
            {
                return Ok(Outcome::Stale);
            }
            // A crash while removing an older alarm must allow the replacement
            // pause to be retried without reviving the old one.
            if !matches!(old.state, WakeState::Cancelled | WakeState::Recovered) {
                old.attempt = Attempt::Superseded;
                old.state = WakeState::Cancelled;
                self.store.save(&old)?;
            }
            self.disarm(&old)?;
        }

        let mut entry = Entry {
            pause,
            reset: None,
            state: WakeState::Pending,
            attempt: Attempt::None,
        };
        if !self.settings.auto_recover {
            return self.finish(&mut entry, WakeState::Cancelled);
        }
        // A provider read failure must not lose the paused intent.
        self.store.save(&entry)?;
        self.observe_reset(&mut entry)
    }

    pub fn cancel(&mut self, binding: &SessionBinding, generation: u64) -> AcsResult<Outcome> {
        let Some(mut entry) = self.store.load(binding)? else {
            return Ok(Outcome::Stale);
        };
        if entry.pause.generation != generation {
            return Ok(Outcome::Stale);
        }
        if entry.state == WakeState::Recovered {
            return self.register(&mut entry);
        }
        self.finish(&mut entry, WakeState::Cancelled)
    }

    /// On restart, policy change or desktop availability. An adapter failure for
    /// one binding must not prevent repair of other alarms.
    pub fn reconcile(&mut self) -> AcsResult<Vec<(SessionBinding, AcsResult<Outcome>)>> {
        Ok(self
            .store
            .keys()?
            .into_iter()
            .map(|(binding, generation)| {
                let result = self.wake(&binding, generation);
                (binding, result)
            })
            .collect())
    }

    /// Alarm payloads are selectors only. Reload all authority from private state.
    pub fn wake(&mut self, binding: &SessionBinding, generation: u64) -> AcsResult<Outcome> {
        let Some(mut entry) = self.store.load(binding)? else {
            return Ok(Outcome::Stale);
        };
        if entry.pause.generation != generation {
            return Ok(Outcome::Stale);
        }
        if !self.settings.auto_recover
            || matches!(entry.state, WakeState::Cancelled | WakeState::Recovered)
            || entry.attempt == Attempt::Sending
        {
            return self.register(&mut entry);
        }
        let Some(reset) = &entry.reset else {
            return self.observe_reset(&mut entry);
        };
        if reset.deadline_utc > (self.now)() {
            return self.register(&mut entry);
        }

        entry.state = WakeState::AccessCheck;
        self.store.save(&entry)?;
        self.disarm(&entry)?;
        match self.access(&entry)? {
            Access::Available => self.resume(&mut entry),
            Access::Blocked(reset) => self.replace_reset(&mut entry, reset),
            Access::Unknown => Ok(Outcome::Held),
        }
    }

    fn access(&mut self, entry: &Entry) -> AcsResult<Access> {
        let expected = &entry.pause.binding.scope.server;
        let (scope, access) = self.provider.access(expected)?;
        Ok(if &scope == expected {
            access
        } else {
            Access::Unknown
        })
    }

    fn observe_reset(&mut self, entry: &mut Entry) -> AcsResult<Outcome> {
        let reset = match self.access(entry)? {
            Access::Blocked(reset) => reset,
            _ => None,
        };
        self.replace_reset(entry, reset)
    }

    fn replace_reset(&mut self, entry: &mut Entry, reset: Option<Reset>) -> AcsResult<Outcome> {
        entry.reset =
            reset.filter(|r| !r.evidence.0.trim().is_empty() && r.deadline_utc > (self.now)());
        entry.state = WakeState::Pending;
        self.store.save(entry)?;
        self.register(entry)
    }

    fn register(&mut self, entry: &mut Entry) -> AcsResult<Outcome> {
        match entry.state {
            WakeState::Recovered => return self.finish(entry, WakeState::Recovered),
            WakeState::Cancelled => return self.finish(entry, WakeState::Cancelled),
            _ if !self.settings.auto_recover => return self.finish(entry, WakeState::Cancelled),
            _ => {}
        }
        if entry.attempt == Attempt::Sending {
            self.disarm(entry)?;
            return Ok(Outcome::Uncertain);
        }
        if entry.reset.is_none() {
            self.disarm(entry)?;
            return Ok(Outcome::WaitingForReset);
        }
        if entry.state != WakeState::Pending {
            return Ok(if entry.state == WakeState::AwaitingTerminal {
                Outcome::AwaitingTerminal
            } else {
                Outcome::Held
            });
        }
        self.scheduler.arm(
            &entry.record()?,
            self.settings.system_wake && self.system_wake_authorized,
        )?;
        Ok(Outcome::Armed)
    }

    fn resume(&mut self, entry: &mut Entry) -> AcsResult<Outcome> {
        let p = &entry.pause;
        let status = self.threads.inspect(p)?;
        if status.binding != p.binding
            || status.cwd.as_os_str() != p.cwd.as_os_str()
            || status.task == Task::Unknown
        {
            return Ok(Outcome::Held);
        }
        if matches!(status.task, Task::Cancelled | Task::Completed)
            || status.last_turn_id != p.last_turn_id
        {
            return self.finish(entry, WakeState::Cancelled);
        }
        if status.approved_intent_ref.as_ref() != Some(&p.approved_intent_ref)
            || !status.effects_clear
            || status.active_writer
        {
            return Ok(Outcome::Held);
        }
        if !status.terminal_attached {
            entry.state = WakeState::AwaitingTerminal;
            if entry.attempt != Attempt::Opening {
                // Opening only attaches. A later attach notification rechecks
                // everything before authorizing a new turn.
                let terminal = (self.terminal)(&p.binding)?;
                entry.attempt = Attempt::Opening;
                self.store.save(entry)?;
                let invocation = NativeInvocation {
                    args: vec!["resume".into(), p.binding.thread_id.0.clone().into()],
                    cwd: p.cwd.clone(),
                };
                if terminal.open(&invocation)? == TerminalHandoff::Unavailable {
                    entry.attempt = Attempt::None;
                }
            }
            self.store.save(entry)?;
            return Ok(Outcome::AwaitingTerminal);
        }
        if status.task == Task::Unfinished {
            entry.attempt = Attempt::Sending;
            self.store.save(entry)?;
            if self.threads.continue_once(&entry.record()?).is_err() {
                return Ok(Outcome::Uncertain);
            }
        }
        // Running threads already attached need no new turn.
        self.finish(entry, WakeState::Recovered)
    }

    fn disarm(&mut self, entry: &Entry) -> AcsResult<()> {
        self.scheduler
            .disarm(&entry.pause.binding, entry.pause.generation)
    }

    fn finish(&mut self, entry: &mut Entry, state: WakeState) -> AcsResult<Outcome> {
        if entry.state != state {
            entry.state = state;
            self.store.save(entry)?;
        }
        self.disarm(entry)?;
        Ok(if state == WakeState::Recovered {
            Outcome::Recovered
        } else {
            Outcome::Cancelled
        })
    }
}

fn invalid() -> Diagnostic {
    Diagnostic {
        kind: ErrorKind::Contract,
        operation: "resume".into(),
        message: "Invalid recovery record".into(),
        location: None,
        evidence: None,
    }
}

fn validate(p: &Pause) -> AcsResult<()> {
    let b = &p.binding;
    let s = &b.scope.server;
    let ids = [
        &s.user_scope.0,
        &s.account_ref.0,
        &s.profile_digest.0,
        &b.scope.project_id.0,
        &b.scope.worktree_id.0,
        &b.thread_id.0,
        &p.approved_intent_ref.0,
    ];
    if !p.cwd.is_absolute()
        || p.cwd.as_os_str().as_encoded_bytes().contains(&0)
        || b.thread_id.0.starts_with('-')
        || ids
            .iter()
            .any(|id| id.trim().is_empty() || id.contains('\0'))
        || p.last_turn_id
            .as_ref()
            .is_some_and(|id| id.0.trim().is_empty() || id.0.contains('\0'))
    {
        return Err(invalid());
    }
    Ok(())
}
