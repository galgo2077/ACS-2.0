//! On-demand monitor for redacted, read-only session snapshots.

mod model;
#[cfg(target_os = "linux")]
pub mod process;
mod terminal;

#[cfg(test)]
mod tests;

use std::time::Duration;

use crate::contracts::{error::AcsResult, event::Event, session::SessionBinding};

pub use terminal::{run, MonitorError};

/// Called synchronously by the monitor. Adapters should use bounded reads and
/// must not start a background sampler, wake a session or mutate native state.
pub trait SnapshotSource {
    fn snapshot(&mut self) -> AcsResult<Snapshot>;
}

#[derive(Default)]
pub struct Snapshot {
    /// One entry per exact binding, regardless of the number of attached clients.
    pub sessions: Vec<SessionSnapshot>,
    pub connected_clients: Option<u64>,
    /// Complete authorized process union across the clients, server and helpers.
    pub processes: ProcessMetrics,
}

#[derive(Clone, Copy, Default)]
pub struct ProcessMetrics {
    pub processes: Option<usize>,
    /// Percent of one logical CPU over the sample interval, possibly above 100%.
    pub cpu_percent: Option<f64>,
    /// Sum of per-process RSS. Shared pages can appear in multiple processes.
    pub rss_bytes: Option<u64>,
}

pub struct SessionSnapshot {
    pub binding: SessionBinding,
    pub state: AgentState,
    pub events: Vec<ObservedEvent>,
    /// True when every action in the current observation window has a receipt.
    pub complete: bool,
    /// Wall time of the observation window.
    pub elapsed: Option<Duration>,
    pub quota: Option<QuotaState>,
    pub pending_user_action: Option<bool>,
}

#[derive(Clone, Copy, Debug)]
pub enum AgentState {
    Active,
    Idle,
    Exited,
    Unknown,
}

#[derive(Clone, Copy, Debug)]
pub enum QuotaState {
    Available,
    Limited,
}

pub struct ObservedEvent {
    pub event: Event,
    pub origin: EventOrigin,
    /// Adapter classification for receipts. A test launched through a shell is
    /// classified as a test. Use Other for known non-command actions.
    pub action_kind: Option<ActionKind>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum EventOrigin {
    Current,
    Inherited,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ActionKind {
    Command,
    Test,
    Other,
}
