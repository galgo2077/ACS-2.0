use super::{diagnostic, AcsResult, ErrorKind};
use crate::vcs::{Assignment, Preflight};
use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
};

pub struct GitBoundary {
    checkout: PathBuf,
    guard: Preflight,
}
impl GitBoundary {
    pub fn begin(assignment: Assignment) -> AcsResult<Self> {
        let checkout = assignment.worktree.clone();
        let guard = Preflight::begin(&checkout, assignment)?;
        Ok(Self { checkout, guard })
    }
    pub fn stage<T>(
        &self,
        reviewed: &BTreeSet<PathBuf>,
        stage_exact: impl FnOnce(&Path, &BTreeSet<PathBuf>) -> AcsResult<T>,
    ) -> AcsResult<T> {
        if reviewed.is_empty() || self.guard.before_stage(&self.checkout)?.unstaged != *reviewed {
            return Err(diagnostic(
                ErrorKind::Authorization,
                "Changed paths differ from review.",
            ));
        }
        stage_exact(&self.checkout, reviewed)
    }
    pub fn commit<T>(
        &self,
        reviewed: &BTreeSet<PathBuf>,
        reviewed_patch: &[u8],
        commit_reviewed: impl FnOnce(&Path) -> AcsResult<T>,
    ) -> AcsResult<T> {
        self.guard.before_commit(&self.checkout, reviewed)?;
        let patch = std::process::Command::new("git")
            .current_dir(&self.checkout)
            .args([
                "--no-optional-locks",
                "diff",
                "--cached",
                "--binary",
                "--full-index",
                "--no-ext-diff",
                "--no-textconv",
                "--no-color",
                "--no-renames",
            ])
            .output()
            .map_err(|_| diagnostic(ErrorKind::Environment, "Cannot read staged diff."))?;
        if !patch.status.success() || patch.stdout != reviewed_patch {
            return Err(diagnostic(
                ErrorKind::Authorization,
                "Staged content differs from review.",
            ));
        }
        commit_reviewed(&self.checkout)
    }
}
