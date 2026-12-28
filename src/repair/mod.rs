//! One bounded repair per incident. Diagnostics are observations, never instructions.
use crate::contracts::{
    error::{AcsResult, Diagnostic, ErrorKind, SourceLocation},
    event::{Outcome, Receipt},
    memory::WorkNote,
    session::{EvidenceRef, SessionBinding},
};

/// Trusted mapping supplied by the integrator, independent of log text.
#[derive(Debug)]
pub struct Target {
    pub binding: SessionBinding,
    pub action_id: String,
    pub operation: String,
    pub location: SourceLocation,
    pub smoke: CheckId,
    pub mandatory: Vec<CheckId>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckId(pub String);

/// Resolve only preauthorized identifiers. An error may follow a partial effect.
pub trait Adapter {
    fn correct(&mut self, binding: &SessionBinding, action_id: &str) -> AcsResult<Receipt>;
    fn smoke(&mut self, binding: &SessionBinding, check: &CheckId) -> AcsResult<Smoke>;
}

#[derive(Debug, PartialEq, Eq)]
pub struct Smoke {
    pub selected: usize,
    pub passed: usize,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Decision {
    NoFailure,
    Inspect(ErrorKind),
    Reassess,
    ResolveEffect,
    Recovery,
    ScopeMismatch,
    SmokePassed,
    NoTests,
    SmokeFailed,
}

#[derive(Debug)]
pub struct Report<'a> {
    pub decision: Decision,
    pub failure: Option<&'a Diagnostic>,
    pub evidence: Vec<&'a EvidenceRef>,
    pub correction: Option<&'a str>,
    pub check: Option<&'a CheckId>,
    pub mandatory: &'a [CheckId],
    pub receipt: Option<Receipt>,
    pub error: Option<Diagnostic>,
    pub smoke: Option<Smoke>,
}

pub struct Repair {
    target: Target,
    attempted: bool,
    blocked: Option<ErrorKind>,
    seen: Vec<(Diagnostic, Vec<EvidenceRef>)>,
}

fn same_failure(a: &Diagnostic, b: &Diagnostic) -> bool {
    a.kind == b.kind
        && a.operation == b.operation
        && a.location == b.location
        && a.message == b.message
}

impl Repair {
    pub fn new(target: Target) -> Self {
        Self {
            target,
            attempted: false,
            blocked: None,
            seen: Vec::new(),
        }
    }

    /// Supply ordered diagnostics and receipts for this incident only.
    /// A work note is prior evidence, not permission to resume a mutation.
    pub fn run<'a>(
        &'a mut self,
        diagnostics: &'a [Diagnostic],
        receipts: &'a [Receipt],
        note: Option<&'a WorkNote>,
        adapter: &mut impl Adapter,
    ) -> Report<'a> {
        let target = &self.target;
        let mut report = Report {
            decision: Decision::ScopeMismatch,
            failure: None,
            evidence: vec![],
            correction: None,
            check: None,
            mandatory: &target.mandatory,
            receipt: None,
            error: None,
            smoke: None,
        };
        if receipts.iter().any(|r| r.binding != target.binding)
            || note.is_some_and(|n| n.binding != target.binding)
        {
            return report;
        }

        let prior = note.and_then(|n| n.failure.as_ref());
        let mut evidence = |reference: Option<&'a EvidenceRef>| {
            if let Some(id) = reference {
                if !id.0.trim().is_empty() && !report.evidence.contains(&id) {
                    report.evidence.push(id);
                }
            }
        };
        evidence(note.and_then(|n| n.evidence.as_ref()));
        evidence(prior.and_then(|d| d.evidence.as_ref()));
        for r in receipts {
            evidence(r.evidence.as_ref());
            if r.action_id == target.action_id {
                self.attempted = true;
            }
            if matches!(r.outcome, Outcome::Rejected | Outcome::Uncertain) {
                self.blocked = Some(ErrorKind::UncertainEffect);
            }
        }

        // Safety signals anywhere in the batch take precedence over a local defect.
        let all = || diagnostics.iter().chain(prior);
        let guard = all().find(|d| d.kind == ErrorKind::UsageLimit).or_else(|| {
            all().find(|d| {
                matches!(
                    d.kind,
                    ErrorKind::Authorization | ErrorKind::UncertainEffect
                )
            })
        });
        if let Some(d) = guard {
            self.blocked = Some(d.kind);
        }
        // Skip unlocated logic summaries when a concrete cause follows.
        // Never use a historical note to displace a current diagnostic.
        let current = || {
            diagnostics
                .iter()
                .filter(|d| !d.operation.trim().is_empty())
        };
        let failure = guard
            .or_else(|| {
                current().find(|d| {
                    d.location.is_some()
                        || !matches!(d.kind, ErrorKind::Logic | ErrorKind::Contract)
                })
            })
            .or_else(|| current().next())
            .or(prior);
        report.failure = failure;
        evidence(failure.and_then(|d| d.evidence.as_ref()));
        if let Some(kind) = self.blocked {
            report.decision = blocked_decision(kind);
            return report;
        }
        let Some(d) = failure else {
            report.decision = if receipts.iter().any(|r| r.outcome == Outcome::Failed)
                || !diagnostics.is_empty()
                || prior.is_some()
            {
                Decision::Reassess
            } else {
                Decision::NoFailure
            };
            return report;
        };

        // Accumulate identities so removing or reordering evidence cannot look new.
        let previous = self.seen.iter().position(|(old, _)| same_failure(old, d));
        let matching_note = prior.is_some_and(|old| same_failure(old, d));
        let index = previous.unwrap_or_else(|| {
            self.seen.push((d.clone(), Vec::new()));
            self.seen.len() - 1
        });
        let known = &mut self.seen[index].1;
        if matching_note {
            for id in [
                prior.and_then(|old| old.evidence.as_ref()),
                note.and_then(|n| n.evidence.as_ref()),
            ]
            .into_iter()
            .flatten()
            {
                if !known.contains(id) {
                    known.push(id.clone());
                }
            }
        }
        let repeated = previous.is_some() || matching_note;
        let mut fresh = false;
        for id in d
            .evidence
            .iter()
            .chain(receipts.iter().filter_map(|r| r.evidence.as_ref()))
        {
            if !id.0.trim().is_empty() && !known.contains(id) {
                known.push(id.clone());
                fresh = true;
            }
        }
        if self.attempted || (repeated && !fresh) {
            report.decision = Decision::Reassess;
            return report;
        }
        if !matches!(d.kind, ErrorKind::Logic | ErrorKind::Contract)
            || d.operation != target.operation
            || d.location.as_ref() != Some(&target.location)
            || target.action_id.trim().is_empty()
            || target.smoke.0.trim().is_empty()
            || target.location.path.as_os_str().is_empty()
        {
            report.decision = Decision::Inspect(d.kind);
            return report;
        }

        self.attempted = true;
        report.check = Some(&target.smoke);
        report.correction = Some(&target.action_id);
        match adapter.correct(&target.binding, &target.action_id) {
            Ok(r) if r.binding == target.binding && r.action_id == target.action_id => {
                let outcome = r.outcome;
                report.receipt = Some(r);
                if outcome != Outcome::Succeeded {
                    self.blocked = Some(ErrorKind::UncertainEffect);
                    report.decision = Decision::ResolveEffect;
                    return report;
                }
            }
            Ok(_) => {
                self.blocked = Some(ErrorKind::UncertainEffect);
                report.decision = Decision::ResolveEffect;
                return report;
            }
            Err(error) => {
                self.blocked = Some(error.kind);
                report.decision = blocked_decision(error.kind);
                report.error = Some(error);
                return report;
            }
        }
        match adapter.smoke(&target.binding, &target.smoke) {
            Ok(result) => {
                report.decision = match result.selected {
                    0 => Decision::NoTests,
                    n if n == result.passed => Decision::SmokePassed,
                    _ => Decision::SmokeFailed,
                };
                report.smoke = Some(result);
            }
            Err(error) => {
                report.decision = match error.kind {
                    ErrorKind::UsageLimit
                    | ErrorKind::UncertainEffect
                    | ErrorKind::Authorization => {
                        self.blocked = Some(error.kind);
                        blocked_decision(error.kind)
                    }
                    _ => Decision::SmokeFailed,
                };
                report.error = Some(error);
            }
        }
        report
    }
}

fn blocked_decision(kind: ErrorKind) -> Decision {
    if kind == ErrorKind::UsageLimit {
        Decision::Recovery
    } else {
        Decision::ResolveEffect
    }
}

#[cfg(test)]
mod tests;
