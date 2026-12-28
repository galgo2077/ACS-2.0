use super::*;
use crate::contracts::{
    config::{ContextSettings, ResumeSettings, SCHEMA_VERSION},
    memory::ProjectDecision,
    session::*,
};
use std::{cell::Cell, time::SystemTime};

fn binding() -> SessionBinding {
    SessionBinding {
        scope: SessionScope {
            server: ServerScope {
                user_scope: UserScope("user".into()),
                account_ref: AccountRef("account".into()),
                profile_digest: ProfileDigest("profile".into()),
            },
            project_id: ProjectId("project".into()),
            worktree_id: WorktreeId("tree".into()),
        },
        thread_id: ThreadId("thread".into()),
    }
}

fn window(limit: usize) -> Window {
    Window::new(
        &Settings {
            schema_version: SCHEMA_VERSION,
            resume: ResumeSettings {
                auto_recover: false,
                system_wake: false,
            },
            context: ContextSettings {
                hot_summary_bytes: limit,
            },
        },
        binding(),
    )
}

#[derive(Default)]
struct Fake {
    reads: Cell<usize>,
    mismatch: bool,
}

const NEXT: &str = "Do not move src/é.rs:42";

impl Fake {
    fn count(&self) {
        self.reads.set(self.reads.get() + 1);
    }

    fn run(&self, window: &mut Window, request: Request, expected: usize) -> AcsResult<Context> {
        let before = self.reads.get();
        let result = window.select(request, self, |scope, reference| {
            assert_eq!(scope, &binding());
            assert!(matches!(reference.0.as_str(), "log" | "log2"));
            self.count();
            Ok("expected 42, got 7".into())
        });
        let reads = self.reads.get() - before;
        assert_eq!(reads, expected);
        println!(
            "reads={reads} bytes={}",
            result.as_ref().map_or(0, |out| out.summary.len())
        );
        result
    }
}

impl Memory for Fake {
    fn load_note(&self, requested: &SessionBinding) -> AcsResult<Option<WorkNote>> {
        assert_eq!(requested, &binding());
        self.count();
        let mut owner = requested.clone();
        if self.mismatch {
            owner.scope.worktree_id = WorktreeId("other".into());
        }
        Ok(Some(WorkNote {
            binding: owner,
            revision: 3,
            last_ok: None,
            failure: None,
            next: Some(NEXT.into()),
            evidence: Some(EvidenceRef("note".into())),
            timestamp: SystemTime::UNIX_EPOCH,
        }))
    }
    fn recall_decisions(
        &self,
        scope: &ProjectScope,
        query: &str,
        limit: usize,
    ) -> AcsResult<Vec<ProjectDecision>> {
        self.count();
        assert_eq!(
            scope,
            &ProjectScope {
                user_scope: UserScope("user".into()),
                account_ref: AccountRef("account".into()),
                project_id: ProjectId("project".into()),
            }
        );
        assert_eq!((query, limit), ("layout", 1));
        Ok(vec![ProjectDecision {
            id: "d".into(),
            content: "Keep 2 files".into(),
            evidence: Some(EvidenceRef("plan".into())),
        }])
    }
    fn save_note(&mut self, _: &WorkNote) -> AcsResult<()> {
        unreachable!()
    }
    fn save_decision(&mut self, _: &ProjectScope, _: &ProjectDecision) -> AcsResult<()> {
        unreachable!()
    }
}

const RESUME: Request = Request::Implementation {
    resume_note: true,
    decision_query: None,
};

#[test]
fn routes() {
    let fake = Fake::default();
    let mut w = window(128);
    assert_eq!(
        fake.run(&mut w, Request::SelfContained, 0).unwrap(),
        Context::default()
    );
    let note = fake.run(&mut w, RESUME, 1).unwrap();
    assert_eq!(note.summary, format!("Next: {NEXT}"));
    assert_eq!(note.note_revision, Some(3));
    let decision = fake
        .run(
            &mut w,
            Request::Implementation {
                resume_note: false,
                decision_query: Some("layout"),
            },
            1,
        )
        .unwrap();
    assert_eq!(decision.summary, "Decision: Keep 2 files");
    assert_eq!(decision.evidence, [EvidenceRef("plan".into())]);
    let mut diag = Diagnostic {
        kind: ErrorKind::Logic,
        operation: "check".into(),
        location: None,
        message: "wrong count".into(),
        evidence: Some(EvidenceRef("log".into())),
    };
    let failure = Request::Failure {
        revision: 3,
        diagnostic: &diag,
    };
    let first = fake.run(&mut w, failure, 1).unwrap();
    assert_eq!(
        first.summary,
        "Failed: check: wrong count\nEvidence: expected 42, got 7"
    );
    assert_eq!(first.evidence, [EvidenceRef("log".into())]);
    assert_eq!(
        fake.run(
            &mut w,
            Request::Failure {
                revision: 3,
                diagnostic: &diag
            },
            0
        )
        .unwrap(),
        Context::default()
    );
    fake.run(
        &mut w,
        Request::Failure {
            revision: 4,
            diagnostic: &diag,
        },
        1,
    )
    .unwrap();
    diag.evidence = Some(EvidenceRef("log2".into()));
    fake.run(
        &mut w,
        Request::Failure {
            revision: 4,
            diagnostic: &diag,
        },
        1,
    )
    .unwrap();
}

#[test]
fn reject_before_shared_lookup() {
    let fake = Fake {
        mismatch: true,
        ..Default::default()
    };
    let err = fake
        .run(
            &mut window(128),
            Request::Implementation {
                resume_note: true,
                decision_query: Some("layout"),
            },
            1,
        )
        .unwrap_err();
    assert_eq!(err.kind, ErrorKind::Authorization);
    assert!(err.evidence.is_none());
}

#[test]
fn whole_fields_only() {
    let fake = Fake::default();
    let bytes = "Next: ".len() + NEXT.len();
    let exact = fake.run(&mut window(bytes), RESUME, 1).unwrap();
    assert_eq!(exact.summary, format!("Next: {NEXT}"));
    assert!(!exact.omitted);
    let short = fake.run(&mut window(bytes - 1), RESUME, 1).unwrap();
    assert!(short.summary.is_empty() && short.omitted);
    assert_eq!(short.evidence, [EvidenceRef("note".into())]);
}
