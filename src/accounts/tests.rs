use std::{
    collections::HashMap,
    ffi::OsString,
    fs::{self, DirBuilder},
    os::unix::{
        ffi::OsStringExt,
        fs::{symlink, DirBuilderExt, MetadataExt},
    },
    path::PathBuf,
    sync::{Barrier, Mutex},
    thread,
    time::Duration,
};

use crate::contracts::{
    server::{PrivateEndpoint, ServerHealth, Supervisor},
    session::{ProjectId, SessionBinding, SessionScope, ThreadId, WorktreeId},
};

use super::*;

#[derive(Default)]
struct FixtureAuthority(Mutex<HashMap<AccountRef, SystemTime>>);

impl AccountAuthority for &FixtureAuthority {
    fn verify(&self, scope: &ServerScope, _: &Path) -> NativeAuthorization {
        match self.0.lock().unwrap().get(&scope.account_ref) {
            Some(&valid_until) => NativeAuthorization::Verified { valid_until },
            None => NativeAuthorization::Missing,
        }
    }
}

#[derive(Default)]
struct FixtureSupervisor {
    endpoints: HashMap<ServerScope, PrivateEndpoint>,
    bindings: Vec<SessionBinding>,
}

impl Supervisor for FixtureSupervisor {
    fn endpoint(&mut self, scope: &ServerScope) -> AcsResult<PrivateEndpoint> {
        Ok(self.endpoints[scope].clone())
    }

    fn attach_new(&mut self, scope: &SessionScope, _: &Path) -> AcsResult<SessionBinding> {
        assert!(self.endpoints.contains_key(&scope.server));
        let binding = SessionBinding {
            scope: scope.clone(),
            thread_id: ThreadId(format!("fixture-thread-{}", self.bindings.len())),
        };
        self.bindings.push(binding.clone());
        Ok(binding)
    }

    fn attach_existing(&mut self, binding: &SessionBinding, _: &Path) -> AcsResult<()> {
        assert!(self.bindings.contains(binding));
        Ok(())
    }

    fn detach(&mut self, _: &SessionBinding) -> AcsResult<()> {
        unreachable!("fixture keeps both clients attached")
    }

    fn health(&self, _: &ServerScope) -> AcsResult<ServerHealth> {
        unreachable!("fixture uses no live transport")
    }
}

struct FixtureRoot(PathBuf);

impl Drop for FixtureRoot {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn registration(alias: &str, home: &str) -> AccountRegistration {
    AccountRegistration {
        alias: alias.into(),
        home_name: home.into(),
        account_ref: AccountRef(format!("fixture-account-{alias}")),
        profile_digest: ProfileDigest("fixture-profile".into()),
    }
}

#[test]
fn concurrent_identity_isolation() {
    let target = Path::new(env!("CARGO_MANIFEST_DIR")).join("target");
    fs::create_dir_all(&target).unwrap();
    let target = target.canonicalize().unwrap();
    let root = target.join(format!("accounts-fixture-{}", std::process::id()));
    let mut private = DirBuilder::new();
    private.mode(0o700).create(&root).unwrap();
    let root = FixtureRoot(root);
    for name in ["first", "second"] {
        let home = root.0.join(name);
        private.create(&home).unwrap();
        fs::write(home.join("fixture-marker"), name).unwrap();
    }
    symlink(root.0.join("first"), root.0.join("linked")).unwrap();

    let authority = FixtureAuthority::default();
    let uid = fs::metadata(&root.0).unwrap().uid();
    let create = |registrations| {
        AccountResolver::new(
            &root.0,
            uid,
            UserScope("fixture-user".into()),
            registrations,
            &authority,
        )
    };
    for invalid in [
        [
            registration("first", "first"),
            registration("second", "first"),
        ],
        [
            registration("first", "first"),
            registration("first", "second"),
        ],
        [
            registration("first", "first"),
            registration("second", "../second"),
        ],
        [
            registration("first", "first"),
            registration("second", "linked"),
        ],
    ] {
        assert!(create(invalid).is_err());
    }

    let resolver = create([
        registration("first", "first"),
        registration("second", "second"),
    ])
    .unwrap();
    let now = SystemTime::now();
    let first_ref = registration("first", "first").account_ref;
    let second_ref = registration("second", "second").account_ref;
    authority.0.lock().unwrap().extend([
        (first_ref.clone(), now + Duration::from_secs(300)),
        (second_ref.clone(), now + Duration::from_secs(300)),
    ]);

    let invocation = NativeInvocation {
        args: vec![
            OsString::from_vec(vec![0xff, b' ']),
            "--".into(),
            "-literal".into(),
        ],
        cwd: root.0.clone(),
    };
    let supervisor = Mutex::new(FixtureSupervisor::default());
    let barrier = Barrier::new(2);
    let start = |alias| {
        barrier.wait();
        let selection = resolver
            .select(AccountMode::NativeIsolated, alias, &invocation)
            .unwrap();
        assert!(std::ptr::eq(selection.invocation(), &invocation));
        let identity = selection.identity();
        let endpoint = PrivateEndpoint::UnixSocket(identity.home().join("fixture.sock"));
        let scope = SessionScope {
            server: identity.scope().clone(),
            project_id: ProjectId("fixture-project".into()),
            worktree_id: WorktreeId("fixture-worktree".into()),
        };
        let mut supervisor = supervisor.lock().unwrap();
        supervisor
            .endpoints
            .insert(scope.server.clone(), endpoint.clone());
        let binding = supervisor
            .attach_new(&scope, &selection.invocation().cwd)
            .unwrap();
        (binding, identity.home().to_owned(), endpoint)
    };
    let (first, second) = thread::scope(|threads| {
        let first = threads.spawn(|| start("first"));
        let second = threads.spawn(|| start("second"));
        (first.join().unwrap(), second.join().unwrap())
    });
    assert_eq!(first.0.scope.server.account_ref, first_ref);
    assert_eq!(second.0.scope.server.account_ref, second_ref);
    assert_ne!(first.0.scope.server, second.0.scope.server);
    assert_ne!(first.0.thread_id, second.0.thread_id);
    assert_ne!(first.2, second.2);
    assert_eq!(first.1, root.0.join("first"));
    assert_eq!(second.1, root.0.join("second"));

    assert_eq!(
        resolver
            .select(AccountMode::CodexSwitchProxy, "first", &invocation)
            .err()
            .unwrap()
            .operation,
        "accounts.unsupported_isolation"
    );
    for alias in ["missing", "../first", "First", "first/other", "first\0"] {
        let diagnostic = resolver
            .select(AccountMode::NativeIsolated, alias, &invocation)
            .err()
            .unwrap();
        assert_eq!(diagnostic.kind, ErrorKind::Authorization);
        assert!(diagnostic.location.is_none());
    }
    authority.0.lock().unwrap().insert(second_ref.clone(), now);
    let stale = resolver.reauthorize(&second.0.scope.server).err().unwrap();
    assert_eq!(stale.kind, ErrorKind::Authorization);
    assert!(stale.message.contains("expired"));
    authority.0.lock().unwrap().remove(&second_ref);
    let missing = resolver
        .select(AccountMode::NativeIsolated, "second", &invocation)
        .err()
        .unwrap();
    assert_eq!(missing.kind, ErrorKind::Authorization);

    let first_identity = resolver.reauthorize(&first.0.scope.server).unwrap();
    assert_eq!(first_identity.home(), first.1);
    assert_eq!(first_identity.scope(), &first.0.scope.server);
    let mut supervisor = supervisor.lock().unwrap();
    supervisor
        .attach_existing(&first.0, &invocation.cwd)
        .unwrap();
    assert_eq!(
        supervisor.endpoint(first_identity.scope()).unwrap(),
        first.2
    );
    assert_eq!(
        supervisor.endpoint(&second.0.scope.server).unwrap(),
        second.2
    );
    assert_eq!(supervisor.bindings.len(), 2);
    assert!(supervisor.bindings.contains(&first.0));
    assert!(supervisor.bindings.contains(&second.0));
    assert_eq!(fs::read(first.1.join("fixture-marker")).unwrap(), b"first");
    assert_eq!(
        fs::read(second.1.join("fixture-marker")).unwrap(),
        b"second"
    );

    fs::rename(&second.1, root.0.join("previous")).unwrap();
    private.create(&second.1).unwrap();
    assert_eq!(
        resolver
            .reauthorize(&second.0.scope.server)
            .err()
            .unwrap()
            .kind,
        ErrorKind::Environment
    );
}
