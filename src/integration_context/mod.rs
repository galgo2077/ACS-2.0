//! Broker-owned context for authenticated native attachments.
use crate::{
    contracts::{
        config::Settings,
        error::{AcsResult, Diagnostic, ErrorKind},
        memory::{Memory, ProjectDecision, ProjectScope, WorkNote},
        session::{EvidenceRef, ProjectId, ServerScope, SessionBinding},
    },
    memory::{McpMemory, MemoryAuthority, PrivateNotes, ProjectMemory, SessionMemory},
    tools::{Capability, Resolution, Resolver},
    window::{Context, Request, Window, STARTUP_GUIDE},
};
use std::{
    net::SocketAddr,
    path::Path,
    process::{Child, Command, Stdio},
    sync::Arc,
};

fn error(kind: ErrorKind, message: &str) -> Diagnostic {
    Diagnostic {
        kind,
        operation: "integration_context".into(),
        location: None,
        message: message.into(),
        evidence: None,
    }
}

/// All paths and the reserved loopback address come from the trusted broker.
/// Provision a distinct private directory, credential and CA per profile/project.
pub struct ServiceConfig<'a> {
    pub executable: &'a Path,
    pub state_dir: &'a Path,
    pub address: SocketAddr,
    pub ca_pem: &'a [u8],
}

struct Service(Child);

impl Drop for Service {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

pub struct ProjectContext {
    server: ServerScope,
    scope: ProjectScope,
    memory: Arc<ProjectMemory>,
    _service: Option<Service>,
}

impl ProjectContext {
    pub fn open(
        server: ServerScope,
        project_id: ProjectId,
        authority: Arc<dyn MemoryAuthority>,
        notes: Arc<PrivateNotes>,
        config: Option<ServiceConfig<'_>>,
    ) -> AcsResult<Arc<Self>> {
        let scope = ProjectScope {
            user_scope: server.user_scope.clone(),
            account_ref: server.account_ref.clone(),
            project_id,
        };
        let mut service = None;
        let mut backend = None;
        if let Some(config) = config {
            if !config.executable.is_absolute() || !config.state_dir.is_absolute() {
                return Err(error(ErrorKind::Contract, "service paths must be absolute"));
            }
            let token_path = config.state_dir.join("token");
            let token = std::fs::read_to_string(&token_path)
                .map_err(|_| error(ErrorKind::Environment, "memory credential unavailable"))?;
            backend = Some(McpMemory::local_https(
                scope.clone(),
                config.address,
                config.ca_pem,
                token.trim(),
            )?);
            let child = Command::new(config.executable)
                .env_clear()
                .current_dir(config.state_dir)
                .args(["--transport", "http", "--bind"])
                .arg(config.address.to_string())
                .args([
                    "--enable-graph-read",
                    "--enable-graph-write",
                    "--memory-file",
                    "graph.jsonl",
                    "--auth-token-file",
                    "token",
                    "--tls-cert",
                    "cert.pem",
                    "--tls-key",
                    "key.pem",
                ])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .map_err(|_| error(ErrorKind::Environment, "memory service launch failed"))?;
            service = Some(Service(child));
        }
        let memory = ProjectMemory::new(scope.clone(), authority, notes, backend)?;
        Ok(Arc::new(Self {
            server,
            scope,
            memory,
            _service: service,
        }))
    }

    pub fn attach(
        self: &Arc<Self>,
        settings: &Settings,
        verified: SessionBinding,
    ) -> AcsResult<AttachedContext> {
        if verified.scope.server != self.server {
            return Err(error(ErrorKind::Authorization, "foreign server scope"));
        }
        let memory = self.memory.bind(verified.clone())?;
        Ok(AttachedContext {
            project: self.clone(),
            memory,
            window: Window::new(settings, verified.clone()),
            binding: verified,
            guide: Some(STARTUP_GUIDE),
        })
    }
}

pub struct AttachedContext {
    project: Arc<ProjectContext>,
    memory: SessionMemory,
    binding: SessionBinding,
    window: Window,
    guide: Option<&'static str>,
}

impl AttachedContext {
    pub fn take_startup_guide(&mut self) -> Option<&'static str> {
        self.guide.take()
    }

    pub fn select(
        &mut self,
        request: Request<'_>,
        read: impl FnOnce(&SessionBinding, &EvidenceRef) -> AcsResult<String>,
    ) -> AcsResult<Context> {
        self.window.select(request, &self.memory, read)
    }

    pub fn save_note(&mut self, note: &WorkNote) -> AcsResult<()> {
        self.memory.save_note(note)
    }

    pub fn share(&mut self, decision: &ProjectDecision) -> AcsResult<()> {
        self.memory.save_decision(&self.project.scope, decision)
    }

    pub fn resolve(
        &self,
        resolver: &mut Resolver<'_>,
        key: &Capability,
        reusable: bool,
    ) -> AcsResult<Option<Resolution>> {
        resolver.resolve(&self.binding.scope, key, reusable)
    }
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
pub mod worker;

pub mod catalog;
