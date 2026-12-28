//! Scoped project decisions and durable private continuity.
mod mcp;
mod notes;

use std::{
    sync::{Arc, Mutex, MutexGuard},
    time::{Duration, Instant},
};

use sha2::{Digest, Sha256};

use crate::contracts::{
    error::{AcsResult, Diagnostic, ErrorKind},
    memory::{Memory, ProjectDecision, ProjectScope, WorkNote},
    session::SessionBinding,
};

pub use mcp::McpMemory;
pub use notes::PrivateNotes;

const MAX_QUERY: usize = 512;
const MAX_RESULTS: usize = 32;
const MAX_DECISION: usize = 2048;
const WARM_TTL: Duration = Duration::from_secs(15);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Access {
    ReadNote,
    WriteNote,
    ReadDecisions,
    ShareDecision,
}

/// Trusted, live session policy. A share grant must be explicit. The sanitizer
/// must review the ID as well as produce a shareable summary from the input.
pub trait MemoryAuthority: Send + Sync {
    fn allows(&self, binding: &SessionBinding, access: Access) -> bool;

    fn sanitize_decision(
        &self,
        binding: &SessionBinding,
        decision: &ProjectDecision,
    ) -> AcsResult<ProjectDecision>;
}

/// Own one instance per trusted user/account/project route in the broker.
/// Attach verified native bindings only. Keep the broker and endpoint private.
pub struct ProjectMemory {
    scope: ProjectScope,
    authority: Arc<dyn MemoryAuthority>,
    notes: Arc<PrivateNotes>,
    shared: Mutex<Shared>,
}

struct Shared {
    backend: Option<McpMemory>,
    warm: Option<Warm>,
}

struct Warm {
    query: String,
    limit: usize,
    at: Instant,
    results: Vec<ProjectDecision>,
}

impl ProjectMemory {
    pub fn new(
        scope: ProjectScope,
        authority: Arc<dyn MemoryAuthority>,
        notes: Arc<PrivateNotes>,
        backend: Option<McpMemory>,
    ) -> AcsResult<Arc<Self>> {
        if backend
            .as_ref()
            .is_some_and(|backend| backend.scope() != &scope)
        {
            return Err(denied());
        }
        Ok(Arc::new(Self {
            scope,
            authority,
            notes,
            shared: Mutex::new(Shared {
                backend,
                warm: None,
            }),
        }))
    }

    pub fn bind(self: &Arc<Self>, binding: SessionBinding) -> AcsResult<SessionMemory> {
        if !matches_scope(&binding, &self.scope) {
            return Err(denied());
        }
        Ok(SessionMemory {
            project: Arc::clone(self),
            binding,
        })
    }
}

pub struct SessionMemory {
    project: Arc<ProjectMemory>,
    binding: SessionBinding,
}

impl SessionMemory {
    fn authorize(&self, matches: bool, access: Access) -> AcsResult<()> {
        if matches && self.project.authority.allows(&self.binding, access) {
            Ok(())
        } else {
            Err(denied())
        }
    }

    fn shared(&self) -> AcsResult<MutexGuard<'_, Shared>> {
        self.project
            .shared
            .lock()
            .map_err(|_| failure(ErrorKind::Environment, "project memory is unavailable"))
    }
}

impl Memory for SessionMemory {
    fn load_note(&self, binding: &SessionBinding) -> AcsResult<Option<WorkNote>> {
        self.authorize(binding == &self.binding, Access::ReadNote)?;
        self.project.notes.load(&self.binding)
    }

    fn save_note(&mut self, note: &WorkNote) -> AcsResult<()> {
        self.authorize(note.binding == self.binding, Access::WriteNote)?;
        self.project.notes.save(note)
    }

    fn recall_decisions(
        &self,
        scope: &ProjectScope,
        query: &str,
        limit: usize,
    ) -> AcsResult<Vec<ProjectDecision>> {
        self.authorize(scope == &self.project.scope, Access::ReadDecisions)?;
        let query = query.trim();
        if query.len() > MAX_QUERY || query.chars().any(char::is_control) {
            return Err(failure(ErrorKind::Contract, "invalid decision query"));
        }
        let limit = limit.min(MAX_RESULTS);
        if limit == 0 {
            return Ok(Vec::new());
        }

        let mut shared = self.shared()?;
        if let Some(warm) = &shared.warm {
            if warm.query == query && warm.limit == limit && warm.at.elapsed() < WARM_TTL {
                return Ok(warm.results.clone());
            }
        }
        shared.warm = None;
        let results = shared
            .backend
            .as_mut()
            .ok_or_else(unavailable)?
            .search(query, limit)?;
        shared.warm = Some(Warm {
            query: query.to_owned(),
            limit,
            at: Instant::now(),
            results: results.clone(),
        });
        Ok(results)
    }

    fn save_decision(&mut self, scope: &ProjectScope, decision: &ProjectDecision) -> AcsResult<()> {
        self.authorize(scope == &self.project.scope, Access::ShareDecision)?;
        let mut approved = self
            .project
            .authority
            .sanitize_decision(&self.binding, decision)?;
        approved.evidence = None;
        approved.content = approved.content.trim().to_owned();
        if !valid_decision(&approved) {
            return Err(failure(ErrorKind::Contract, "invalid sanitized decision"));
        }

        let mut shared = self.shared()?;
        shared.warm = None; // Even an interrupted write may have committed.
        shared
            .backend
            .as_mut()
            .ok_or_else(unavailable)?
            .save(&approved)
    }
}

fn matches_scope(binding: &SessionBinding, scope: &ProjectScope) -> bool {
    binding.scope.server.user_scope == scope.user_scope
        && binding.scope.server.account_ref == scope.account_ref
        && binding.scope.project_id == scope.project_id
}

fn valid_decision(decision: &ProjectDecision) -> bool {
    !decision.id.is_empty()
        && decision.id.len() <= 128
        && decision
            .id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
        && !decision.content.trim().is_empty()
        && decision.content.len() <= MAX_DECISION
        && !decision
            .content
            .chars()
            .any(|c| c.is_control() && c != '\n')
}

fn entity_type(scope: &ProjectScope) -> String {
    let key = serde_json::json!([scope.user_scope.0, scope.account_ref.0, scope.project_id.0]);
    format!("acs_decision_v1_{:x}", Sha256::digest(key.to_string()))
}

fn denied() -> Diagnostic {
    failure(ErrorKind::Authorization, "memory access denied")
}

fn unavailable() -> Diagnostic {
    failure(ErrorKind::Transport, "project memory is unavailable")
}

fn failure(kind: ErrorKind, message: &str) -> Diagnostic {
    Diagnostic {
        kind,
        operation: "memory".into(),
        location: None,
        message: message.into(),
        evidence: None,
    }
}

#[cfg(test)]
mod tests;
