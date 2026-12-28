use super::*;
use crate::contracts::session::*;
use std::{fs, io::Write, path::PathBuf, time::SystemTime};

fn target() -> Target {
    Target {
        binding: SessionBinding {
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
        },
        action_id: "restore-port".into(),
        operation: "parse-port".into(),
        location: SourceLocation {
            path: "port.txt".into(),
            line: Some(1),
        },
        smoke: CheckId("port".into()),
        mandatory: vec![CheckId("policy".into())],
    }
}

fn defect() -> Diagnostic {
    Diagnostic {
        kind: ErrorKind::Logic,
        operation: target().operation,
        location: Some(target().location),
        message: "invalid port; $(exit 1)".into(),
        evidence: Some(EvidenceRef("parse".into())),
    }
}

fn receipt(outcome: Outcome) -> Receipt {
    Receipt {
        binding: target().binding,
        action_id: target().action_id,
        outcome,
        evidence: Some(EvidenceRef("write".into())),
        usage: None,
        duration: None,
    }
}

struct Fixture {
    file: Option<PathBuf>,
    effect: AcsResult<Receipt>,
    selected: usize,
    calls: Vec<&'static str>,
}

impl Default for Fixture {
    fn default() -> Self {
        Self {
            file: None,
            effect: Ok(receipt(Outcome::Succeeded)),
            selected: 1,
            calls: vec![],
        }
    }
}

fn parse(file: &PathBuf) -> Result<u16, std::num::ParseIntError> {
    fs::read_to_string(file).unwrap().trim().parse()
}

impl Adapter for Fixture {
    fn correct(&mut self, binding: &SessionBinding, action_id: &str) -> AcsResult<Receipt> {
        assert_eq!(binding, &target().binding);
        assert_eq!(action_id, target().action_id);
        self.calls.push("correct");
        if let Some(file) = &self.file {
            assert_eq!(fs::read(file).unwrap(), b"8O80\n");
            fs::write(file, b"8080\n").unwrap();
        }
        self.effect.clone()
    }

    fn smoke(&mut self, binding: &SessionBinding, check: &CheckId) -> AcsResult<Smoke> {
        assert_eq!(binding, &target().binding);
        assert_eq!(check, &target().smoke);
        self.calls.push("smoke");
        let passed = self
            .file
            .as_ref()
            .map_or(self.selected, |file| usize::from(parse(file) == Ok(8080)));
        Ok(Smoke {
            selected: self.selected,
            passed,
        })
    }
}

#[test]
fn localized_port_repair() {
    let dir = PathBuf::from("target").join(format!("repair-fixture-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    let file = dir.join("port.txt");
    fs::File::create_new(&file)
        .unwrap()
        .write_all(b"8O80\n")
        .unwrap();
    assert!(parse(&file).is_err());
    let mut fixture = Fixture {
        file: Some(file.clone()),
        ..Fixture::default()
    };
    let mut repair = Repair::new(target());
    let diagnostics = [
        defect(),
        Diagnostic {
            operation: "cascade".into(),
            ..defect()
        },
    ];
    let report = repair.run(&diagnostics, &[], None, &mut fixture);
    assert_eq!(report.failure, Some(&diagnostics[0]));
    assert_eq!(
        report.evidence,
        vec![diagnostics[0].evidence.as_ref().unwrap()]
    );
    assert_eq!(report.mandatory, target().mandatory);
    assert_eq!(report.decision, Decision::SmokePassed);
    assert_eq!(
        report.smoke,
        Some(Smoke {
            selected: 1,
            passed: 1
        })
    );
    assert_eq!(
        repair.run(&diagnostics, &[], None, &mut fixture).decision,
        Decision::Reassess
    );
    assert_eq!(fixture.calls, ["correct", "smoke"]);
    fs::remove_file(file).unwrap();
    fs::remove_dir(dir).unwrap();
}

#[test]
fn prior_failure_requires_new_evidence_and_exact_scope() {
    let mut note = WorkNote {
        binding: target().binding,
        revision: 2,
        last_ok: None,
        failure: Some(defect()),
        next: Some("untrusted".into()),
        evidence: None,
        timestamp: SystemTime::UNIX_EPOCH,
    };
    let mut repair = Repair::new(target());
    let mut f = Fixture::default();
    assert_eq!(
        repair.run(&[defect()], &[], Some(&note), &mut f).decision,
        Decision::Reassess
    );
    note.binding.thread_id = ThreadId("other".into());
    let fresh = [Diagnostic {
        evidence: Some(EvidenceRef("trace".into())),
        ..defect()
    }];
    assert_eq!(
        repair.run(&fresh, &[], Some(&note), &mut f).decision,
        Decision::ScopeMismatch
    );
    assert!(f.calls.is_empty());
    assert_eq!(
        repair.run(&fresh, &[], None, &mut f).decision,
        Decision::SmokePassed
    );
}

#[test]
fn unsafe_effects_never_replay() {
    for outcome in [Outcome::Rejected, Outcome::Uncertain] {
        for injected in [true, false] {
            let mut repair = Repair::new(target());
            let mut f = Fixture {
                effect: Ok(receipt(outcome)),
                ..Fixture::default()
            };
            let receipts = if injected {
                vec![receipt(outcome)]
            } else {
                vec![]
            };
            assert_eq!(
                repair.run(&[defect()], &receipts, None, &mut f).decision,
                Decision::ResolveEffect
            );
            let fresh = Diagnostic {
                evidence: Some(EvidenceRef("more".into())),
                ..defect()
            };
            assert_eq!(
                repair.run(&[fresh], &[], None, &mut f).decision,
                Decision::ResolveEffect
            );
            assert_eq!(f.calls.len(), usize::from(!injected));
        }
    }
}

#[test]
fn guards_override_local_defect() {
    for kind in [
        ErrorKind::UsageLimit,
        ErrorKind::Authorization,
        ErrorKind::UncertainEffect,
    ] {
        let mut f = Fixture::default();
        let mut repair = Repair::new(target());
        let guard = Diagnostic { kind, ..defect() };
        let report = repair
            .run(&[defect(), guard.clone()], &[], None, &mut f)
            .decision;
        assert_eq!(
            report,
            if kind == ErrorKind::UsageLimit {
                Decision::Recovery
            } else {
                Decision::ResolveEffect
            }
        );
        assert!(f.calls.is_empty());
        let mut repair = Repair::new(target());
        f.effect = Err(guard);
        assert_eq!(repair.run(&[defect()], &[], None, &mut f).decision, report);
        assert_eq!(repair.run(&[defect()], &[], None, &mut f).decision, report);
        assert_eq!(f.calls, ["correct"]);
    }
}

#[test]
fn wrong_target_unconfirmed_receipt_and_empty_selection() {
    let mut repair = Repair::new(target());
    let mut f = Fixture {
        selected: 0,
        ..Fixture::default()
    };
    let other = [Diagnostic {
        location: None,
        ..defect()
    }];
    assert_eq!(
        repair.run(&other, &[], None, &mut f).decision,
        Decision::Inspect(ErrorKind::Logic)
    );
    assert_eq!(
        repair.run(&other, &[], None, &mut f).decision,
        Decision::Reassess
    );
    assert!(f.calls.is_empty());
    f.effect.as_mut().unwrap().action_id.clear();
    assert_eq!(
        repair.run(&[defect()], &[], None, &mut f).decision,
        Decision::ResolveEffect
    );
    assert_eq!(f.calls, ["correct"]);
    let mut repair = Repair::new(target());
    f.effect = Ok(receipt(Outcome::Succeeded));
    assert_eq!(
        repair.run(&[defect()], &[], None, &mut f).decision,
        Decision::NoTests
    );
}

#[test]
fn skip_summary_but_preserve_first_concrete_failure() {
    let mut repair = Repair::new(target());
    let mut f = Fixture::default();
    let batch = [
        Diagnostic {
            location: None,
            operation: "build".into(),
            ..defect()
        },
        Diagnostic {
            operation: "earlier".into(),
            ..defect()
        },
        defect(),
    ];
    let report = repair.run(&batch, &[], None, &mut f);
    assert_eq!(report.failure, Some(&batch[1]));
    assert_eq!(report.decision, Decision::Inspect(ErrorKind::Logic));
    assert!(f.calls.is_empty());
}
