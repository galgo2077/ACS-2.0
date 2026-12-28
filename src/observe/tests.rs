use std::{
    cell::Cell,
    io,
    time::{Duration, SystemTime},
};

use crossterm::event::{Event as Input, KeyCode, KeyEvent, KeyModifiers};
use ratatui::{backend::TestBackend, Terminal};

use crate::contracts::{
    error::{Diagnostic, ErrorKind, SourceLocation},
    event::{Event, EventKind, Outcome, Receipt, TokenUsage},
    platform::WakeState,
    session::{
        AccountRef, ProfileDigest, ProjectId, ServerScope, SessionBinding, SessionScope, ThreadId,
        UserScope, WorktreeId,
    },
};

use super::{
    model::{Activity, Counters},
    terminal, *,
};

fn binding(thread: &str) -> SessionBinding {
    SessionBinding {
        scope: SessionScope {
            server: ServerScope {
                user_scope: UserScope("fixture-user".into()),
                account_ref: AccountRef("private-account".into()),
                profile_digest: ProfileDigest("fixture-profile".into()),
            },
            project_id: ProjectId("fixture-project".into()),
            worktree_id: WorktreeId("fixture-worktree".into()),
        },
        thread_id: ThreadId(thread.into()),
    }
}

fn at(seconds: u64) -> SystemTime {
    SystemTime::UNIX_EPOCH + Duration::from_secs(seconds)
}

fn observed(
    id: &str,
    seconds: u64,
    kind: EventKind,
    action_kind: Option<ActionKind>,
) -> ObservedEvent {
    ObservedEvent {
        event: Event {
            id: id.into(),
            timestamp: at(seconds),
            kind,
        },
        origin: EventOrigin::Current,
        action_kind,
    }
}

fn diagnostic() -> Diagnostic {
    Diagnostic {
        kind: ErrorKind::Transport,
        operation: "private-operation".into(),
        location: Some(SourceLocation {
            path: "/private/location".into(),
            line: None,
        }),
        message: "service\x1b[2J\nretry".into(),
        evidence: None,
    }
}

fn receipt(binding: &SessionBinding, action: &str, usage: TokenUsage) -> EventKind {
    EventKind::Receipt(Receipt {
        binding: binding.clone(),
        action_id: action.into(),
        outcome: Outcome::Succeeded,
        evidence: None,
        usage: Some(usage),
        duration: None,
    })
}

fn sessions(clients: u64) -> Vec<SessionSnapshot> {
    let main = binding("thread-main");
    let empty = TokenUsage {
        input: Some(0),
        cached_input: Some(0),
        output: Some(0),
    };
    let known = TokenUsage {
        input: Some(150),
        cached_input: Some(110),
        output: Some(20),
    };
    let mut events = Vec::new();
    for _ in 0..clients {
        events.extend([
            observed(
                "operation",
                5,
                EventKind::Operation("Check workspace".into()),
                None,
            ),
            observed(
                "command",
                1,
                receipt(&main, "command-once", empty),
                Some(ActionKind::Command),
            ),
            observed(
                "test",
                2,
                receipt(&main, "test-once", known),
                Some(ActionKind::Test),
            ),
            observed(
                "test-republished",
                3,
                receipt(&main, "test-once", known),
                Some(ActionKind::Test),
            ),
            observed("error", 4, EventKind::Diagnostic(diagnostic()), None),
            observed(
                "wake",
                6,
                EventKind::Recovery {
                    binding: main.clone(),
                    state: WakeState::Pending,
                    deadline: Some(at(25)),
                },
                None,
            ),
        ]);
    }
    let other = binding("thread-other\u{202e}");
    let malformed = TokenUsage {
        input: Some(1),
        cached_input: Some(2),
        output: None,
    };
    let mut inherited = observed(
        "historical",
        1,
        receipt(&main, "old-action", known),
        Some(ActionKind::Other),
    );
    inherited.origin = EventOrigin::Inherited;
    events.push(inherited);
    events.push(observed(
        "from-other",
        11,
        receipt(&other, "foreign-action", known),
        Some(ActionKind::Other),
    ));
    vec![
        SessionSnapshot {
            binding: main,
            state: AgentState::Active,
            events,
            complete: true,
            elapsed: Some(Duration::from_secs(12)),
            quota: Some(QuotaState::Limited),
            pending_user_action: Some(true),
        },
        SessionSnapshot {
            events: vec![observed(
                "malformed",
                7,
                receipt(&other, "untyped", malformed),
                None,
            )],
            binding: other,
            state: AgentState::Idle,
            complete: true,
            elapsed: None,
            quota: None,
            pending_user_action: None,
        },
    ]
}

struct Fixture<'a> {
    reads: &'a Cell<u64>,
    clients: u64,
    fail_at: Option<u64>,
    #[cfg(target_os = "linux")]
    sampler: process::ProcessSampler,
}

impl SnapshotSource for Fixture<'_> {
    fn snapshot(&mut self) -> AcsResult<Snapshot> {
        let reads = self.reads.get() + 1;
        self.reads.set(reads);
        if self.fail_at == Some(reads) {
            return Err(diagnostic());
        }
        let mut sessions = sessions(self.clients);
        if reads >= 5 {
            sessions[1].state = AgentState::Exited;
        }
        #[cfg(target_os = "linux")]
        let processes = self.sampler.sample(
            process::identify(std::process::id())
                .map(|identity| vec![identity; self.clients as usize])
                .as_deref(),
        );
        #[cfg(not(target_os = "linux"))]
        let processes = ProcessMetrics::default();
        Ok(Snapshot {
            sessions,
            connected_clients: Some(self.clients),
            processes,
        })
    }
}

fn key(code: KeyCode) -> Input {
    Input::Key(KeyEvent::new(code, KeyModifiers::NONE))
}

fn rendered(terminal: &Terminal<TestBackend>) -> String {
    let buffer = terminal.backend().buffer();
    buffer
        .content
        .chunks(usize::from(buffer.area.width))
        .map(|row| row.iter().map(|cell| cell.symbol()).collect::<String>())
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn simulated_client_comparison_and_monitor_lifetime() {
    for clients in [1, 2, 4] {
        let reads = Cell::new(0);
        let mut source = Fixture {
            reads: &reads,
            clients,
            fail_at: None,
            #[cfg(target_os = "linux")]
            sampler: Default::default(),
        };
        let terminal = std::cell::RefCell::new(Terminal::new(TestBackend::new(100, 20)).unwrap());
        let mut events = [
            key(KeyCode::Down),
            Input::Resize(34, 15),
            key(KeyCode::Enter),
            key(KeyCode::Down),
            key(KeyCode::Esc),
            key(KeyCode::Char('q')),
        ]
        .into_iter();
        let mut frames = Vec::new();
        terminal::drive(
            &mut source,
            Duration::ZERO,
            |snapshot, screen| {
                let expected = Counters {
                    commands: Some(1),
                    tests: Some(1),
                    fresh: Some(40),
                    cached: Some(110),
                    total: Some(170),
                };
                assert_eq!(
                    Activity::from_session(&snapshot.sessions[0]).counters,
                    expected
                );
                assert_eq!(
                    Activity::from_session(&snapshot.sessions[1]).counters,
                    Counters::default()
                );
                #[cfg(target_os = "linux")]
                {
                    assert_eq!(snapshot.processes.processes, Some(1));
                    assert!(snapshot.processes.rss_bytes.is_some());
                    assert_eq!(snapshot.processes.cpu_percent.is_some(), reads.get() > 1);
                }
                let mut terminal = terminal.borrow_mut();
                terminal
                    .draw(|frame| screen.render(frame, snapshot, at(20)))
                    .unwrap();
                frames.push(rendered(&terminal));
                Ok(())
            },
            |_| {
                let event = events.next().expect("loop must stop on q");
                if let Input::Resize(width, height) = event {
                    terminal.borrow_mut().backend_mut().resize(width, height);
                }
                Ok(Some(event))
            },
        )
        .unwrap();

        assert_eq!(reads.get(), 6);
        assert!(events.next().is_none());
        let wide = &frames[0];
        for label in [
            "Check workspace",
            "Transport · service�[2J�retry",
            "Next wake  in 5s",
            "User action pending  yes",
            "CPU unknown",
            "RSS",
            "Commands  1",
            "Tests  1",
            "Wall  12.0s",
            "fresh 40",
            "cached 110",
            "total 170",
        ] {
            assert!(wide.contains(label), "missing {label:?} in\n{wide}");
        }
        assert!(wide.contains(&format!("2 sessions  /  {clients} clients")));
        for hidden in [
            "private-operation",
            "private-account",
            "/private/location",
            "\x1b",
            "\u{202e}",
        ] {
            assert!(!wide.contains(hidden));
        }
        assert!(frames[1].contains("Idle"));
        assert!(frames[2].contains("Sessions") && !frames[2].contains("Last error"));
        assert!(frames[3].contains("Agent") && frames[3].contains("thread-other�"));
        assert!(!frames[4].contains("Exited"));
        assert!(frames[4].contains("unknown"));
        assert!(frames[5].contains("Exited") && frames[5].contains("Sessions"));

        // No draw or read ran for the exit key. The loop owns no background work.
        println!("{clients} simulated clients: 1 command, 1 test, 40 fresh, 110 cached, 170 total; {} snapshots, no exit sample", reads.get());
    }
}

#[test]
fn conflicting_or_incomplete_observations_and_errors_are_safe() {
    let mut session = sessions(1).remove(0);
    let duplicate = observed("command", 20, EventKind::Operation("conflict".into()), None);
    session.events.push(duplicate);
    let activity = Activity::from_session(&session);
    assert_eq!(activity.counters, Counters::default());
    assert_eq!(activity.operation, Some("Check workspace"));

    let mut session = sessions(1).remove(0);
    session.complete = false;
    assert_eq!(
        Activity::from_session(&session).counters,
        Counters::default()
    );

    let reads = Cell::new(0);
    let mut source = Fixture {
        reads: &reads,
        clients: 1,
        fail_at: Some(2),
        #[cfg(target_os = "linux")]
        sampler: Default::default(),
    };
    let error =
        terminal::drive(&mut source, Duration::ZERO, |_, _| Ok(()), |_| Ok(None)).unwrap_err();
    assert_eq!(
        error.to_string(),
        "monitor snapshot unavailable (Transport)"
    );
    assert_eq!(reads.get(), 2);

    let error = terminal::drive(
        &mut source,
        Duration::ZERO,
        |_, _| Err(io::Error::other("fixture draw failure")),
        |_| panic!("draw failed"),
    )
    .unwrap_err();
    assert!(matches!(error, MonitorError::Terminal(_)));
    assert_eq!(reads.get(), 3);
}
