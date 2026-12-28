//! Integration entry points for the trusted per-user coordinator.
pub use crate::config::{apply_override, defaults};
pub use crate::resume::{Coordinator, Pause, PrivateState};

#[cfg(unix)]
mod local;
#[cfg(unix)]
pub use local::{Core, Owner, Session};

#[cfg(unix)]
pub mod authority;
