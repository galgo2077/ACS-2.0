use std::{path::PathBuf, time::SystemTime};

use super::{
    error::AcsResult,
    session::{EvidenceRef, NativeInvocation, SessionBinding, TurnId},
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WakeState {
    Pending,
    AccessCheck,
    AwaitingTerminal,
    Recovered,
    Cancelled,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct WakeRecord {
    pub binding: SessionBinding,
    pub cwd: PathBuf,
    pub deadline_utc: SystemTime,
    pub reset_evidence: EvidenceRef,
    pub last_turn_id: Option<TurnId>,
    pub approved_intent_ref: EvidenceRef,
    pub generation: u64,
    pub state: WakeState,
}

pub trait WakeScheduler {
    /// Register at most one durable wake per binding and generation.
    fn arm(&mut self, record: &WakeRecord, wake_system: bool) -> AcsResult<()>;
    fn disarm(&mut self, binding: &SessionBinding, generation: u64) -> AcsResult<()>;
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TerminalHandoff {
    Opened,
    Unavailable,
}

pub trait DefaultTerminal {
    /// Use only the system default terminal and pass arguments without shell interpolation.
    fn open(&self, invocation: &NativeInvocation) -> AcsResult<TerminalHandoff>;
}
