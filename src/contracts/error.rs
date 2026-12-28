use std::{error::Error, fmt, path::PathBuf};

use super::session::EvidenceRef;

pub type AcsResult<T> = Result<T, Diagnostic>;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ErrorKind {
    Logic,
    Environment,
    Transport,
    Contract,
    Authorization,
    UsageLimit,
    UncertainEffect,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SourceLocation {
    pub path: PathBuf,
    pub line: Option<u32>,
}

/// Redacted diagnostic pointing to separately retained, access-controlled evidence.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Diagnostic {
    pub kind: ErrorKind,
    pub operation: String,
    pub location: Option<SourceLocation>,
    pub message: String,
    pub evidence: Option<EvidenceRef>,
}

impl fmt::Display for Diagnostic {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.operation, self.message)?;
        if let Some(location) = &self.location {
            write!(f, " ({})", location.path.display())?;
            if let Some(line) = location.line {
                write!(f, ":{line}")?;
            }
        }
        Ok(())
    }
}

impl Error for Diagnostic {}
