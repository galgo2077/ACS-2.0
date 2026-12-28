use super::*;
use crate::contracts::session::*;
use std::{
    cell::RefCell,
    collections::HashMap,
    fs,
    sync::atomic::{AtomicUsize, Ordering},
    time::{Duration, UNIX_EPOCH},
};

fn time(seconds: u64) -> SystemTime {
    UNIX_EPOCH + Duration::new(seconds, 123_400)
}

fn blocked(seconds: u64) -> Access {
    Access::Blocked(Some(Reset {
        deadline_utc: time(seconds),
        evidence: EvidenceRef("limit".into()),
    }))
}

struct Source(ServerScope, Access);
impl Provider for Source {
    fn access(&mut self, _: &ServerScope) -> AcsResult<(ServerScope, Access)> {
        Ok((self.0.clone(), self.1.clone()))
    }
}

#[derive(Default)]
struct Alarms {
    active: HashMap<(SessionBinding, u64), (WakeRecord, bool)>,
    fail_arm: bool,
    fail_disarm: bool,
}

impl WakeScheduler for Alarms {
    fn arm(&mut self, record: &WakeRecord, wake_system: bool) -> AcsResult<()> {
        if self.fail_arm {
            return Err(invalid());
        }
        self.active.insert(
            (record.binding.clone(), record.generation),
            (record.clone(), wake_system),
        );
        Ok(())
    }

    fn disarm(&mut self, binding: &SessionBinding, generation: u64) -> AcsResult<()> {
        if self.fail_disarm {
            return Err(invalid());
        }
        self.active.remove(&(binding.clone(), generation));
        Ok(())
    }
}

struct Client {
    live: Status,
    turns: Vec<WakeRecord>,
    ambiguous: bool,
}

impl Threads for Client {
    fn inspect(&mut self, _: &Pause) -> AcsResult<Status> {
        Ok(self.live.clone())
    }
    fn continue_once(&mut self, record: &WakeRecord) -> AcsResult<()> {
        self.turns.push(record.clone());
        if self.ambiguous {
            Err(invalid())
        } else {
            Ok(())
        }
    }
}

struct Desktop(TerminalHandoff, RefCell<Vec<NativeInvocation>>);
impl DefaultTerminal for Desktop {
    fn open(&self, invocation: &NativeInvocation) -> AcsResult<TerminalHandoff> {
        self.1.borrow_mut().push(NativeInvocation {
            args: invocation.args.clone(),
            cwd: invocation.cwd.clone(),
        });
        Ok(self.0)
    }
}

struct Fixture {
    dir: PathBuf,
    pause: Pause,
    now: SystemTime,
    source: Source,
    client: Client,
    alarms: Alarms,
    desktop: Desktop,
    settings: ResumeSettings,
    authorized: bool,
}

impl Fixture {
    fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("target");
        fs::create_dir_all(&root).unwrap();
        let dir = root.join(format!(
            "wake-test-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let mut builder = fs::DirBuilder::new();
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            builder.mode(0o700);
        }
        builder.create(&dir).unwrap();
        let server = ServerScope {
            user_scope: UserScope("user".into()),
            account_ref: AccountRef("account".into()),
            profile_digest: ProfileDigest("profile".into()),
        };
        let pause = Pause {
            binding: SessionBinding {
                scope: SessionScope {
                    server: server.clone(),
                    project_id: ProjectId("project".into()),
                    worktree_id: WorktreeId("worktree".into()),
                },
                thread_id: ThreadId("exact-thread".into()),
            },
            cwd: dir.join("tree with spaces"),
            last_turn_id: Some(TurnId("turn".into())),
            approved_intent_ref: EvidenceRef("intent".into()),
            generation: 1,
        };
        let live = Status {
            binding: pause.binding.clone(),
            cwd: pause.cwd.clone(),
            last_turn_id: pause.last_turn_id.clone(),
            approved_intent_ref: Some(pause.approved_intent_ref.clone()),
            task: Task::Unfinished,
            active_writer: false,
            effects_clear: true,
            terminal_attached: true,
        };
        Self {
            dir,
            pause,
            now: time(10),
            source: Source(server, blocked(20)),
            client: Client {
                live,
                turns: Vec::new(),
                ambiguous: false,
            },
            alarms: Alarms::default(),
            desktop: Desktop(TerminalHandoff::Unavailable, RefCell::default()),
            settings: ResumeSettings {
                auto_recover: true,
                system_wake: false,
            },
            authorized: false,
        }
    }

    // Each event gets a new coordinator and an independently reopened database.
    fn run<T>(&mut self, action: impl FnOnce(&mut Coordinator<'_>) -> T) -> T {
        let mut db = PrivateState::open(&self.dir).unwrap();
        let desktop = &self.desktop;
        action(&mut Coordinator {
            store: &mut db,
            now: &|| self.now,
            provider: &mut self.source,
            threads: &mut self.client,
            scheduler: &mut self.alarms,
            terminal: &|_| Ok(desktop),
            settings: &self.settings,
            system_wake_authorized: self.authorized,
        })
    }

    fn pause(&mut self) -> AcsResult<Outcome> {
        let pause = self.pause.clone();
        self.run(|c| c.pause(pause))
    }

    fn deliver(&mut self) -> Outcome {
        let p = self.pause.clone();
        self.run(|c| c.wake(&p.binding, p.generation)).unwrap()
    }

    fn restart(&mut self) -> Outcome {
        let mut results = self.run(|c| c.reconcile()).unwrap();
        assert_eq!(results.len(), 1);
        results.pop().unwrap().1.unwrap()
    }

    fn due(&mut self) {
        assert_eq!(self.pause().unwrap(), Outcome::Armed);
        self.now = time(20);
        self.source.1 = Access::Available;
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.dir).unwrap();
    }
}

#[test]
fn reopen_and_deliver_twice() {
    let mut f = Fixture::new();
    f.pause.generation = u64::MAX;
    f.due();
    let (armed, wake_system) = f.alarms.active.values().next().unwrap().clone();
    assert!(!wake_system);
    assert_eq!(armed.deadline_utc, time(20));
    assert_eq!(armed.reset_evidence.0, "limit");
    assert_eq!(f.deliver(), Outcome::Recovered);
    assert_eq!(f.deliver(), Outcome::Recovered);
    assert_eq!(f.restart(), Outcome::Recovered);
    assert_eq!(
        f.client.turns,
        [WakeRecord {
            state: WakeState::AccessCheck,
            ..armed
        }]
    );
    assert!(f.alarms.active.is_empty());
    assert!(f.desktop.1.borrow().is_empty());
}

#[test]
fn scheduler_failures_leave_repairable_state_and_cancellation_wins() {
    let mut f = Fixture::new();
    f.alarms.fail_arm = true;
    assert!(f.pause().is_err());
    f.alarms.fail_arm = false;
    f.source.1 = Access::Available;
    assert_eq!(f.restart(), Outcome::Armed);
    assert_eq!(f.alarms.active.len(), 1);
    f.alarms.fail_disarm = true;
    let p = f.pause.clone();
    assert!(f.run(|c| c.cancel(&p.binding, p.generation)).is_err());
    f.alarms.fail_disarm = false;
    f.now = time(30);
    assert_eq!(f.deliver(), Outcome::Cancelled);
    assert!(f.alarms.active.is_empty());
    assert!(f.client.turns.is_empty());
}

#[test]
fn no_desktop_then_exact_attach_then_continue() {
    let mut f = Fixture::new();
    f.due();
    f.client.live.terminal_attached = false;
    assert_eq!(f.deliver(), Outcome::AwaitingTerminal);
    assert!(f.client.turns.is_empty());
    f.desktop.0 = TerminalHandoff::Opened;
    assert_eq!(f.restart(), Outcome::AwaitingTerminal);
    assert_eq!(f.deliver(), Outcome::AwaitingTerminal);
    {
        let calls = f.desktop.1.borrow();
        assert_eq!(calls.len(), 2);
        assert_eq!(calls[1].args, ["resume", "exact-thread"]);
        assert_eq!(calls[1].cwd, f.pause.cwd);
    }
    f.client.live.terminal_attached = true;
    assert_eq!(f.deliver(), Outcome::Recovered);
    assert_eq!(f.client.turns.len(), 1);
}

#[test]
fn ambiguous_send_survives_restart_and_new_alarm_generation() {
    let mut f = Fixture::new();
    f.due();
    f.client.ambiguous = true;
    assert_eq!(f.deliver(), Outcome::Uncertain);
    f.client.ambiguous = false;
    assert_eq!(f.restart(), Outcome::Uncertain);
    f.pause.generation += 1;
    assert_eq!(f.pause().unwrap(), Outcome::Uncertain);
    assert_eq!(f.client.turns.len(), 1);
}

#[test]
fn unknown_and_renewed_limits_never_guess_a_deadline() {
    let mut f = Fixture::new();
    f.source.1 = Access::Blocked(None);
    assert_eq!(f.pause().unwrap(), Outcome::WaitingForReset);
    f.source.1 = Access::Available;
    assert_eq!(f.restart(), Outcome::WaitingForReset);
    assert!(f.alarms.active.is_empty());
    f.source.1 = blocked(20);
    assert_eq!(f.deliver(), Outcome::Armed);
    f.now = time(20);
    f.source.1 = blocked(40);
    assert_eq!(f.deliver(), Outcome::Armed);
    assert_eq!(f.alarms.active.len(), 1);
    f.source.1 = Access::Available;
    assert_eq!(f.deliver(), Outcome::Armed);
    assert!(f.client.turns.is_empty());
    f.now = time(40);
    assert_eq!(f.deliver(), Outcome::Recovered);
}

#[test]
fn independent_policy_gates_and_disabled_tombstone() {
    let mut f = Fixture::new();
    f.settings.system_wake = true;
    f.pause().unwrap();
    assert!(!f.alarms.active.values().next().unwrap().1);
    f.authorized = true;
    assert_eq!(f.restart(), Outcome::Armed);
    assert!(f.alarms.active.values().next().unwrap().1);
    f.settings.auto_recover = false;
    assert_eq!(f.restart(), Outcome::Cancelled);
    f.settings.auto_recover = true;
    f.now = time(30);
    f.source.1 = Access::Available;
    assert_eq!(f.deliver(), Outcome::Cancelled);
    assert!(f.alarms.active.is_empty());
    assert!(f.client.turns.is_empty());
}

#[test]
fn mismatches_and_unsafe_status_never_dispatch() {
    let mut f = Fixture::new();
    f.due();
    let live = f.client.live.clone();
    f.source.0.account_ref.0.push('x');
    assert_eq!(f.deliver(), Outcome::Held);
    f.source.0 = live.binding.scope.server.clone();
    let changes: &[fn(&mut Status)] = &[
        |s| s.binding.scope.worktree_id.0.push('x'),
        |s| s.binding.thread_id.0.push('x'),
        |s| s.cwd.push("elsewhere"),
        |s| s.active_writer = true,
        |s| s.effects_clear = false,
        |s| s.approved_intent_ref = None,
        |s| s.task = Task::Unknown,
    ];
    for change in changes {
        f.client.live = live.clone();
        change(&mut f.client.live);
        assert_eq!(f.deliver(), Outcome::Held);
    }
    f.client.live = live;
    f.client.live.last_turn_id = None;
    assert_eq!(f.deliver(), Outcome::Cancelled);
    assert!(f.client.turns.is_empty());
}

#[test]
fn stale_generation_cannot_disturb_running_thread() {
    let mut f = Fixture::new();
    f.pause().unwrap();
    f.pause.generation += 1;
    f.due();
    let b = f.pause.binding.clone();
    assert_eq!(f.run(|c| c.wake(&b, 1)).unwrap(), Outcome::Stale);
    assert_eq!(f.run(|c| c.cancel(&b, 1)).unwrap(), Outcome::Stale);
    assert_eq!(f.alarms.active.len(), 1);
    f.client.live.task = Task::Running;
    assert_eq!(f.deliver(), Outcome::Recovered);
    assert!(f.client.turns.is_empty());
}

#[test]
fn second_owner_cannot_take_over() {
    let f = Fixture::new();
    let first = PrivateState::open(&f.dir).unwrap();
    assert!(PrivateState::open(&f.dir).is_err());
    drop(first);
    assert!(PrivateState::open(&f.dir).is_ok());
}

#[test]
fn interrupted_replacement_and_distinct_worktrees() {
    let mut f = Fixture::new();
    f.pause().unwrap();
    f.pause.generation += 1;
    f.alarms.fail_disarm = true;
    assert!(f.pause().is_err());
    f.alarms.fail_disarm = false;
    assert_eq!(f.pause().unwrap(), Outcome::Armed);
    let original = f.pause.clone();
    f.pause.binding.scope.worktree_id.0.push('2');
    f.pause.cwd.push("second");
    assert_eq!(f.pause().unwrap(), Outcome::Armed);
    assert_eq!(f.alarms.active.len(), 2);
    f.now = time(20);
    f.source.1 = Access::Available;
    assert_eq!(f.deliver(), Outcome::Held);
    f.pause = original;
    assert_eq!(f.deliver(), Outcome::Recovered);
    assert_eq!(f.client.turns.len(), 1);
    assert_eq!(f.client.turns[0].binding, f.pause.binding);
}

#[cfg(unix)]
#[test]
fn private_directory_required_and_native_cwd_preserved() {
    use std::os::unix::{ffi::OsStringExt, fs::PermissionsExt};
    let mut f = Fixture::new();
    let public = f.dir.join("public");
    fs::create_dir(&public).unwrap();
    fs::set_permissions(&public, fs::Permissions::from_mode(0o755)).unwrap();
    assert!(PrivateState::open(&public).is_err());
    f.pause.cwd.push(std::ffi::OsString::from_vec(vec![0xff]));
    f.client.live.cwd = f.pause.cwd.clone();
    f.due();
    assert_eq!(f.deliver(), Outcome::Recovered);
    assert_eq!(f.client.turns[0].cwd, f.pause.cwd);
}
