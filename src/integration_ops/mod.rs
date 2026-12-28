//! Operations adapters for the authenticated session dispatcher.
use crate::contracts::{
    error::{AcsResult, Diagnostic, ErrorKind},
    event::Receipt,
    memory::WorkNote,
    session::SessionBinding,
};
use crate::repair::{Adapter, CheckId, Repair, Report, Smoke, Target};

fn diagnostic(kind: ErrorKind, message: &str) -> Diagnostic {
    Diagnostic {
        kind,
        operation: "ops".into(),
        location: None,
        message: message.into(),
        evidence: None,
    }
}

/// A private, durable incident journal. Claim atomically, once per binding and
/// incident, before mutation. A pending claim always requires reconciliation.
pub trait IncidentJournal {
    fn claim(&mut self, binding: &SessionBinding, action: &str) -> AcsResult<()>;
    fn record(&mut self, receipt: &Receipt) -> AcsResult<()>;
}

struct Journaled<'a, A, J>(&'a mut A, &'a mut J);

impl<A: Adapter, J: IncidentJournal> Adapter for Journaled<'_, A, J> {
    fn correct(&mut self, binding: &SessionBinding, action: &str) -> AcsResult<Receipt> {
        self.1.claim(binding, action)?;
        let receipt = self.0.correct(binding, action)?;
        if &receipt.binding != binding || receipt.action_id != action {
            return Err(diagnostic(
                ErrorKind::UncertainEffect,
                "Correction receipt mismatch.",
            ));
        }
        self.1.record(&receipt)?;
        Ok(receipt)
    }
    fn smoke(&mut self, binding: &SessionBinding, check: &CheckId) -> AcsResult<Smoke> {
        self.0.smoke(binding, check)
    }
}

pub struct Incident {
    binding: SessionBinding,
    repair: Repair,
}
impl Incident {
    pub fn new(target: Target) -> Self {
        Self {
            binding: target.binding.clone(),
            repair: Repair::new(target),
        }
    }

    pub fn run<'a>(
        &'a mut self,
        authenticated: &SessionBinding,
        diagnostics: &'a [Diagnostic],
        receipts: &'a [Receipt],
        note: Option<&'a WorkNote>,
        adapter: &mut impl Adapter,
        journal: &mut impl IncidentJournal,
    ) -> AcsResult<Report<'a>> {
        if authenticated != &self.binding {
            return Err(diagnostic(
                ErrorKind::Authorization,
                "Incident binding mismatch.",
            ));
        }
        Ok(self.repair.run(
            diagnostics,
            receipts,
            note,
            &mut Journaled(adapter, journal),
        ))
    }
}

#[cfg(target_os = "linux")]
pub mod git;
#[cfg(target_os = "linux")]
pub mod monitor;

#[cfg(target_os = "linux")]
pub mod journal;
