use std::{ffi::OsString, path::PathBuf};

macro_rules! opaque_id {
    ($($name:ident),+ $(,)?) => {
        $(
            /// Opaque, non-secret identifier supplied by the responsible adapter.
            #[derive(Clone, Debug, Eq, Hash, PartialEq)]
            pub struct $name(pub String);
        )+
    };
}

opaque_id!(
    UserScope,
    AccountRef,
    ProfileDigest,
    ProjectId,
    WorktreeId,
    ThreadId,
    TurnId,
    EvidenceRef,
);

/// Compatibility key within the supervisor for one effective OS user.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct ServerScope {
    pub user_scope: UserScope,
    pub account_ref: AccountRef,
    pub profile_digest: ProfileDigest,
}

/// Identity selected before asking native Codex to create or attach a thread.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct SessionScope {
    pub server: ServerScope,
    pub project_id: ProjectId,
    pub worktree_id: WorktreeId,
}

/// Durable binding to the exact native Codex thread.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct SessionBinding {
    pub scope: SessionScope,
    pub thread_id: ThreadId,
}

/// Preserve OS-native arguments and working directory across the native CLI boundary.
#[derive(Debug)]
pub struct NativeInvocation {
    pub args: Vec<OsString>,
    pub cwd: PathBuf,
}
