use std::time::{Duration, SystemTime};

use super::{
    error::{AcsResult, Diagnostic},
    platform::WakeState,
    session::{EvidenceRef, SessionBinding},
};

/// Normalized native counters for one action. Missing counters remain unknown.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct TokenUsage {
    pub input: Option<u64>,
    pub cached_input: Option<u64>,
    pub output: Option<u64>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Outcome {
    Succeeded,
    Failed,
    Rejected,
    Uncertain,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Receipt {
    pub binding: SessionBinding,
    pub action_id: String,
    pub outcome: Outcome,
    pub evidence: Option<EvidenceRef>,
    pub usage: Option<TokenUsage>,
    pub duration: Option<Duration>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum EventKind {
    Operation(String),
    Diagnostic(Diagnostic),
    Receipt(Receipt),
    Recovery {
        binding: SessionBinding,
        state: WakeState,
        deadline: Option<SystemTime>,
    },
}

/// Use native event identity when available so consumers can deduplicate.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Event {
    pub id: String,
    pub timestamp: SystemTime,
    pub kind: EventKind,
}

pub trait EventSink {
    fn record(&mut self, event: &Event) -> AcsResult<()>;
}
