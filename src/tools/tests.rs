use std::{cell::Cell, env, fs};

use crate::contracts::session::{
    AccountRef, ProfileDigest, ProjectId, ServerScope, UserScope, WorktreeId,
};

use super::*;

const VALID: &[u8] = b"inert fixture: valid";
const INVALID: &[u8] = b"inert fixture: invalid";

fn scope(project: &str) -> SessionScope {
    SessionScope {
        server: ServerScope {
            user_scope: UserScope("test-user".into()),
            account_ref: AccountRef("test-account".into()),
            profile_digest: ProfileDigest("test-profile".into()),
        },
        project_id: ProjectId(project.into()),
        worktree_id: WorktreeId("test-worktree".into()),
    }
}

fn key() -> Capability {
    Capability("test-capability".into())
}

fn manifest(origin: Origin) -> Manifest {
    Manifest {
        capability: key(),
        origin,
        upstream: "fixture.invalid".into(),
        version: "1.0.0".into(),
        license: "MIT".into(),
        effect: Effect::ReadOnly,
    }
}

#[derive(Default)]
struct Local {
    native: Option<PathBuf>,
    mcp: Option<AcsResult<McpTool>>,
    mcp_lookups: Cell<usize>,
}

impl LocalTools for Local {
    fn native(&self, _: &SessionScope, _: &Capability) -> AcsResult<Option<PathBuf>> {
        Ok(self.native.clone())
    }

    fn mcp(&self, _: &SessionScope, _: &Capability) -> AcsResult<Option<McpTool>> {
        self.mcp_lookups.set(self.mcp_lookups.get() + 1);
        match &self.mcp {
            Some(Ok(tool)) => Ok(Some(McpTool {
                server: tool.server.clone(),
                tool: tool.tool.clone(),
            })),
            Some(Err(error)) => Err(error.clone()),
            None => Ok(None),
        }
    }
}

struct Approvals {
    deny: Cell<Option<Action>>,
    approved: &'static [u8],
}

impl Policy for Approvals {
    fn authorize(&self, _: &SessionScope, _: &Capability, action: Action) -> AcsResult<()> {
        if self.deny.get() == Some(action) {
            return Err(diagnostic(
                ErrorKind::Authorization,
                "fixture denies action",
            ));
        }
        Ok(())
    }

    fn review(&self, _: &SessionScope, candidate: &Manifest) -> AcsResult<Review> {
        Ok(Review {
            manifest: manifest(candidate.origin),
            sha256: Sha256::digest(self.approved).into(),
            arguments: vec![ArgumentKind::Text],
        })
    }
}

#[derive(Default)]
struct Catalog {
    looks: Cell<usize>,
    entry: Option<Manifest>,
}

impl Hub for Catalog {
    fn lookup(&self, _: &Capability, deadline: Instant) -> AcsResult<Option<Manifest>> {
        assert!(deadline > Instant::now());
        self.looks.set(self.looks.get() + 1);
        Ok(self.entry.clone())
    }
}

/// The fixture copies inert bytes into a separate private scratch directory.
/// It never executes those bytes and does not exercise OS process isolation.
struct Fixture {
    bytes: &'static [u8],
    staged: Cell<usize>,
    validated: Cell<usize>,
    ran: Cell<usize>,
}

impl Fixture {
    fn new(bytes: &'static [u8]) -> Self {
        Self {
            bytes,
            staged: Cell::new(0),
            validated: Cell::new(0),
            ran: Cell::new(0),
        }
    }

    fn stage(&self, deadline: Instant) -> Vec<u8> {
        assert!(deadline > Instant::now());
        let exe = env::current_exe().unwrap();
        let scratch = tempfile::tempdir_in(exe.parent().unwrap()).unwrap();
        let path = scratch.path().join("inert-candidate");
        fs::write(&path, self.bytes).unwrap();
        self.staged.set(self.staged.get() + 1);
        fs::read(path).unwrap()
    }
}

impl IsolatedWorker for Fixture {
    fn acquire(&self, _: &Manifest, deadline: Instant) -> AcsResult<Vec<u8>> {
        Ok(self.stage(deadline))
    }

    fn generate(&self, _: &Capability, deadline: Instant) -> AcsResult<Artifact> {
        Ok(Artifact {
            manifest: manifest(Origin::CliAnything),
            bytes: self.stage(deadline),
        })
    }

    fn validate(&self, artifact: &Artifact, deadline: Instant) -> AcsResult<()> {
        assert!(deadline > Instant::now());
        self.validated.set(self.validated.get() + 1);
        if artifact.bytes != VALID {
            return Err(invalid("fixture failed compatibility probe"));
        }
        Ok(())
    }

    fn run(&self, _: &Artifact, arguments: &[Argument], deadline: Instant) -> AcsResult<Vec<u8>> {
        assert!(deadline > Instant::now());
        self.ran.set(self.ran.get() + 1);
        let [Argument::Text(value)] = arguments else {
            panic!("unexpected fixture arguments");
        };
        Ok(value.as_bytes().to_vec())
    }
}

#[cfg(unix)]
#[test]
fn installed_native_tool_runs_directly() {
    let native = [
        "/usr/bin/true",
        "/bin/true",
        "/run/current-system/sw/bin/true",
    ]
    .iter()
    .map(PathBuf::from)
    .find(|path| path.is_file())
    .expect("installed system true");
    let local = Local {
        native: Some(native.clone()),
        ..Local::default()
    };
    let approvals = Approvals {
        deny: Cell::new(Some(Action::LookupHub)),
        approved: VALID,
    };
    let hub = Catalog::default();
    let mut resolver = Resolver::new(&local, &approvals, &hub, None);

    let Some(Resolution::Native(path)) = resolver.resolve(&scope("one"), &key(), true).unwrap()
    else {
        panic!("expected native resolution");
    };
    assert_eq!(path, native);
    assert!(std::process::Command::new(path)
        .env_clear()
        .status()
        .unwrap()
        .success());
    assert_eq!(local.mcp_lookups.get(), 0);
    assert_eq!(hub.looks.get(), 0);
}

#[test]
fn stale_native_entry_stops_discovery() {
    let exe = env::current_exe().unwrap();
    let scratch = tempfile::tempdir_in(exe.parent().unwrap()).unwrap();
    let local = Local {
        native: Some(scratch.path().join("missing")),
        ..Local::default()
    };
    let approvals = Approvals {
        deny: Cell::new(None),
        approved: VALID,
    };
    let hub = Catalog::default();
    let mut resolver = Resolver::new(&local, &approvals, &hub, None);

    assert_eq!(
        resolver
            .resolve(&scope("one"), &key(), true)
            .unwrap_err()
            .kind,
        ErrorKind::Environment
    );
    assert_eq!(local.mcp_lookups.get(), 0);
    assert_eq!(hub.looks.get(), 0);
}

#[test]
fn mcp_match_and_mcp_errors_stop_discovery() {
    let approvals = Approvals {
        deny: Cell::new(None),
        approved: VALID,
    };
    let hub = Catalog::default();
    let worker = Fixture::new(VALID);
    let scope = scope("one");
    let key = key();

    let tool = || McpTool {
        server: "server".into(),
        tool: "operation".into(),
    };
    let local = Local {
        mcp: Some(Ok(tool())),
        ..Local::default()
    };
    let mut resolver = Resolver::new(&local, &approvals, &hub, Some(&worker));
    assert_eq!(
        resolver.resolve(&scope, &key, true).unwrap(),
        Some(Resolution::Mcp(tool()))
    );

    for kind in [ErrorKind::Authorization, ErrorKind::Transport] {
        let local = Local {
            mcp: Some(Err(diagnostic(kind, "fixture MCP error"))),
            ..Local::default()
        };
        let mut resolver = Resolver::new(&local, &approvals, &hub, Some(&worker));
        assert_eq!(resolver.resolve(&scope, &key, true).unwrap_err().kind, kind);
    }
    assert_eq!(hub.looks.get(), 0);
    assert_eq!(worker.staged.get(), 0);
}

#[test]
fn gap_generates_only_when_reusable_and_isolation_is_available() {
    let local = Local::default();
    let approvals = Approvals {
        deny: Cell::new(None),
        approved: VALID,
    };
    let hub = Catalog::default();
    let worker = Fixture::new(VALID);
    let scope = scope("one");
    let key = key();

    let mut resolver = Resolver::new(&local, &approvals, &hub, None);
    assert_eq!(resolver.resolve(&scope, &key, false).unwrap(), None);
    assert_eq!(
        resolver.resolve(&scope, &key, true).unwrap_err().kind,
        ErrorKind::Environment
    );

    let mut resolver = Resolver::new(&local, &approvals, &hub, Some(&worker));
    assert_eq!(resolver.resolve(&scope, &key, false).unwrap(), None);
    assert_eq!(worker.staged.get(), 0);
    assert_eq!(
        resolver.resolve(&scope, &key, true).unwrap(),
        Some(Resolution::Registered)
    );
    assert_eq!(worker.staged.get(), 1);
    assert_eq!(worker.validated.get(), 1);
}

#[test]
fn tampered_and_incompatible_artifacts_never_register() {
    let local = Local::default();
    let hub = Catalog {
        entry: Some(manifest(Origin::CliHub)),
        ..Catalog::default()
    };
    let scope = scope("one");
    let key = key();

    for (approved, reached_validation) in [(VALID, 0), (INVALID, 1)] {
        let worker = Fixture::new(INVALID);
        let approvals = Approvals {
            deny: Cell::new(None),
            approved,
        };
        let mut resolver = Resolver::new(&local, &approvals, &hub, Some(&worker));
        assert_eq!(
            resolver.resolve(&scope, &key, true).unwrap_err().kind,
            ErrorKind::Contract
        );
        assert_eq!(worker.staged.get(), 1);
        assert_eq!(worker.validated.get(), reached_validation);
        assert_eq!(
            resolver.execute_registered(&scope, &key, &[]).unwrap(),
            None
        );
        assert!(!resolver.revoke(&scope, &key).unwrap());
        assert_eq!(worker.ran.get(), 0);
    }
}

#[test]
fn registration_is_scoped_reversible_and_reauthorized() {
    let local = Local::default();
    let approvals = Approvals {
        deny: Cell::new(Some(Action::Acquire)),
        approved: VALID,
    };
    let hub = Catalog {
        entry: Some(manifest(Origin::CliHub)),
        ..Catalog::default()
    };
    let worker = Fixture::new(VALID);
    let mut resolver = Resolver::new(&local, &approvals, &hub, Some(&worker));
    let owner = scope("one");
    let other = scope("two");
    let key = key();

    assert_eq!(
        resolver.resolve(&owner, &key, true).unwrap_err().kind,
        ErrorKind::Authorization
    );
    assert_eq!(worker.staged.get(), 0);
    approvals.deny.set(None);
    assert_eq!(
        resolver.resolve(&owner, &key, false).unwrap(),
        Some(Resolution::Registered)
    );
    assert_eq!(
        resolver.resolve(&owner, &key, false).unwrap(),
        Some(Resolution::Registered)
    );
    assert_eq!(hub.looks.get(), 2);
    assert_eq!(worker.staged.get(), 1);

    approvals.deny.set(Some(Action::Reuse));
    assert_eq!(
        resolver.resolve(&owner, &key, false).unwrap_err().kind,
        ErrorKind::Authorization
    );
    assert_eq!(hub.looks.get(), 2);

    let args = [Argument::Text("literal ; $(fixture)".into())];
    assert_eq!(
        resolver.execute_registered(&other, &key, &args).unwrap(),
        None
    );
    assert!(!resolver.revoke(&other, &key).unwrap());

    approvals.deny.set(Some(Action::Execute));
    assert_eq!(
        resolver
            .execute_registered(&owner, &key, &args)
            .unwrap_err()
            .kind,
        ErrorKind::Authorization
    );
    approvals.deny.set(None);
    assert_eq!(
        resolver
            .execute_registered(&owner, &key, &[Argument::Bool(false)])
            .unwrap_err()
            .kind,
        ErrorKind::Contract
    );
    assert_eq!(worker.ran.get(), 0);
    assert_eq!(
        resolver
            .execute_registered(&owner, &key, &args)
            .unwrap()
            .unwrap(),
        b"literal ; $(fixture)"
    );
    assert_eq!(worker.ran.get(), 1);
    assert!(resolver.revoke(&owner, &key).unwrap());
    assert_eq!(
        resolver.execute_registered(&owner, &key, &args).unwrap(),
        None
    );
}
