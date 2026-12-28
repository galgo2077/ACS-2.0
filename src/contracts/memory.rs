use std::time::SystemTime;

use super::{
    error::{AcsResult, Diagnostic},
    session::{AccountRef, EvidenceRef, ProjectId, SessionBinding, UserScope},
};

/// Shared decisions and warm lookups require this account and project scope.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct ProjectScope {
    pub user_scope: UserScope,
    pub account_ref: AccountRef,
    pub project_id: ProjectId,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct WorkNote {
    pub binding: SessionBinding,
    pub revision: u64,
    pub last_ok: Option<String>,
    pub failure: Option<Diagnostic>,
    pub next: Option<String>,
    pub evidence: Option<EvidenceRef>,
    pub timestamp: SystemTime,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ProjectDecision {
    pub id: String,
    pub content: String,
    pub evidence: Option<EvidenceRef>,
}

/// Authorization is required at the storage boundary for every supplied scope.
pub trait Memory {
    fn load_note(&self, binding: &SessionBinding) -> AcsResult<Option<WorkNote>>;
    /// Reject stale revisions so one session cannot overwrite newer work.
    fn save_note(&mut self, note: &WorkNote) -> AcsResult<()>;
    fn recall_decisions(
        &self,
        scope: &ProjectScope,
        query: &str,
        limit: usize,
    ) -> AcsResult<Vec<ProjectDecision>>;
    fn save_decision(&mut self, scope: &ProjectScope, decision: &ProjectDecision) -> AcsResult<()>;
}
