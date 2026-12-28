use super::*;
use crate::contracts::session::*;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Barrier,
};
struct Fixture(
    PathBuf,
    PathBuf,
    Arc<AtomicBool>,
    Arc<Mutex<Vec<WakeRecord>>>,
);
impl EventSink for Fixture {
    fn record(&mut self, _: &Event) -> AcsResult<()> {
        Ok(())
    }
}
impl Boundary for Fixture {
    fn user(&self) -> UserScope {
        UserScope("fixture".into())
    }
    fn runtime(&self) -> PathBuf {
        self.0.clone()
    }
    fn settings(&self, s: &ServerScope) -> AcsResult<Settings> {
        Ok(Settings {
            binary: self.1.clone(),
            home: self.0.join(&s.account_ref.0),
        })
    }
    fn authorize(&self, _: &SessionScope, _: &Path, _: Option<&ThreadId>) -> AcsResult<()> {
        Ok(())
    }
    fn work(&self, _: &ServerScope) -> AcsResult<Work> {
        Ok(Work {
            busy: self.2.load(Ordering::SeqCst),
            wakes: self.3.lock().unwrap().clone(),
        })
    }
}
#[test]
#[ignore = "requires ACS_TEST_STOCK and private Unix socket support"]
fn isolated_stock() {
    use std::os::unix::fs::DirBuilderExt;
    let dir = tempfile::Builder::new()
        .prefix("r")
        .permissions(std::os::unix::fs::PermissionsExt::from_mode(0o700))
        .tempdir_in(std::env::var_os("CARGO_TARGET_DIR").unwrap())
        .unwrap();
    for name in ["a", "b", "0", "1", "2", "3"] {
        std::fs::DirBuilder::new()
            .mode(0o700)
            .create(dir.path().join(name))
            .unwrap();
    }
    let busy = Arc::new(AtomicBool::new(true));
    let wakes = Arc::new(Mutex::new(Vec::new()));
    let fixture = || {
        Fixture(
            dir.path().into(),
            std::env::var_os("ACS_TEST_STOCK").unwrap().into(),
            busy.clone(),
            wakes.clone(),
        )
    };
    let hub = Hub::open(fixture()).unwrap();
    assert!(Hub::open(fixture()).is_err());
    struct Cleanup<'a>(&'a Hub);
    impl Drop for Cleanup<'_> {
        fn drop(&mut self) {
            for server in self
                .0
                 .0
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .servers
                .values_mut()
            {
                server.stop_fixture();
            }
        }
    }
    let _cleanup = Cleanup(&hub);
    let mut scope = SessionScope {
        server: ServerScope {
            user_scope: fixture().user(),
            account_ref: AccountRef("a".into()),
            profile_digest: ProfileDigest("default".into()),
        },
        project_id: ProjectId("project".into()),
        worktree_id: WorktreeId("0".into()),
    };
    assert_eq!(
        hub.client().health(&scope.server).unwrap(),
        ServerHealth::Unavailable
    );
    let barrier = Barrier::new(4);
    let mut clients = std::thread::scope(|threads| {
        let handles: Vec<_> = (0..4)
            .map(|i| {
                let mut s = scope.clone();
                s.worktree_id = WorktreeId(i.to_string());
                let cwd = dir.path().join(i.to_string());
                let mut client = hub.client();
                let gate = &barrier;
                threads.spawn(move || {
                    gate.wait();
                    let b = client.attach_new(&s, &cwd).unwrap();
                    let ep = client.endpoint(&s.server).unwrap();
                    (client, b, ep)
                })
            })
            .collect();
        handles
            .into_iter()
            .map(|h| h.join().unwrap())
            .collect::<Vec<_>>()
    });
    assert_eq!(hub.state().unwrap().servers.len(), 1);
    assert_eq!(hub.state().unwrap().writers.len(), 4);
    let (mut first, b, ep) = clients.remove(0);
    assert!(clients[0]
        .0
        .attach_existing(&b, &dir.path().join("0"))
        .is_err());
    assert!(clients[0].0.detach(&b).is_err());
    first.detach(&b).unwrap();
    assert_eq!(first.health(&scope.server).unwrap(), ServerHealth::Ready);
    assert!(first.attach_existing(&b, &dir.path().join("1")).is_err());
    for (client, b, endpoint) in &clients {
        assert_eq!(endpoint, &ep);
        assert!(client.responsive(b).unwrap());
    }
    busy.store(false, Ordering::SeqCst);
    assert!(!hub.reap(&scope.server).unwrap());
    let original = scope.server.clone();
    scope.server.account_ref = AccountRef("b".into());
    let other = first.attach_new(&scope, &dir.path().join("0")).unwrap();
    assert_ne!(ep, first.endpoint(&scope.server).unwrap());
    assert!(first.responsive(&other).unwrap());
    first.detach(&other).unwrap();
    drop(clients);
    busy.store(true, Ordering::SeqCst);
    assert!(!hub.reap(&original).unwrap());
    busy.store(false, Ordering::SeqCst);
    wakes.lock().unwrap().push(WakeRecord {
        binding: b,
        cwd: dir.path().join("0"),
        deadline_utc: SystemTime::now(),
        reset_evidence: EvidenceRef("fixture".into()),
        last_turn_id: None,
        approved_intent_ref: EvidenceRef("fixture".into()),
        generation: 1,
        state: WakeState::Pending,
    });
    assert!(!hub.reap(&original).unwrap());
    assert_eq!(first.health(&original).unwrap(), ServerHealth::Ready);
    assert_eq!(wakes.lock().unwrap()[0].state, WakeState::Pending);
    let mut idle = original;
    idle.profile_digest = ProfileDigest("another".into());
    assert!(first.endpoint(&idle).is_err());
    idle.account_ref = AccountRef("idle".into());
    std::fs::DirBuilder::new()
        .mode(0o700)
        .create(dir.path().join("idle"))
        .unwrap();
    first.endpoint(&idle).unwrap();
    assert!(hub.reap(&idle).unwrap());
    assert_eq!(first.health(&idle).unwrap(), ServerHealth::Unavailable);
}
