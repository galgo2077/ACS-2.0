use std::path::{Path, PathBuf};

use super::{
    error::AcsResult,
    session::{ServerScope, SessionBinding, SessionScope},
};

/// A private endpoint validated by the platform adapter before use.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum PrivateEndpoint {
    UnixSocket(PathBuf),
    WindowsPipe(String),
    AuthenticatedLoopback(std::net::SocketAddr),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ServerHealth {
    Ready,
    Unavailable,
}

pub trait Supervisor {
    /// Return the existing compatible app-server or start it on demand.
    fn endpoint(&mut self, scope: &ServerScope) -> AcsResult<PrivateEndpoint>;
    fn attach_new(&mut self, scope: &SessionScope, cwd: &Path) -> AcsResult<SessionBinding>;
    fn attach_existing(&mut self, binding: &SessionBinding, cwd: &Path) -> AcsResult<()>;
    /// Detach this client and preserve other clients and pending work.
    fn detach(&mut self, binding: &SessionBinding) -> AcsResult<()>;
    fn health(&self, scope: &ServerScope) -> AcsResult<ServerHealth>;
}
