use std::{
    ffi::OsString,
    path::{Path, PathBuf},
    sync::Mutex,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use rusqlite::{params, Connection, OpenFlags, OptionalExtension};
use serde::{Deserialize, Serialize};

use crate::contracts::{
    error::{AcsResult, Diagnostic, ErrorKind, SourceLocation},
    memory::WorkNote,
    session::{EvidenceRef, SessionBinding},
};

use super::failure;

const MAX_NOTE: usize = 8192;
const MAX_KEY: usize = 8192;

/// Durable local storage for one broker OS user. The broker provides a private,
/// stable directory outside the checkout, below trusted parent directories.
pub struct PrivateNotes {
    db: Mutex<Connection>,
}

impl PrivateNotes {
    #[cfg(unix)]
    pub fn open(directory: &Path) -> AcsResult<Self> {
        use std::{
            fs::{self, OpenOptions},
            os::unix::fs::{MetadataExt, OpenOptionsExt},
        };

        let metadata = fs::symlink_metadata(directory).map_err(|_| storage_error())?;
        let uid = nix::unistd::geteuid().as_raw();
        if !directory.is_absolute()
            || !metadata.is_dir()
            || metadata.uid() != uid
            || metadata.mode() & 0o777 != 0o700
        {
            return Err(private_directory_required());
        }

        let path = directory.join("work-notes-v1.sqlite3");
        let file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&path);
        match file {
            Ok(_) => {}
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(_) => return Err(storage_error()),
        }

        let metadata = fs::symlink_metadata(&path).map_err(|_| storage_error())?;
        if !metadata.is_file()
            || metadata.uid() != uid
            || metadata.nlink() != 1
            || metadata.mode() & 0o777 != 0o600
        {
            return Err(private_directory_required());
        }

        Self::open_database(&path)
    }

    /// The platform adapter must verify an owner-only DACL on the dedicated
    /// directory and its existing contents and reject reparse points.
    #[cfg(windows)]
    pub fn open_with_platform_check(
        directory: &Path,
        verify_private_directory: impl FnOnce(&Path) -> AcsResult<()>,
    ) -> AcsResult<Self> {
        if !directory.is_absolute() || !directory.is_dir() {
            return Err(private_directory_required());
        }
        verify_private_directory(directory)?;
        Self::open_database(&directory.join("work-notes-v1.sqlite3"))
    }

    fn open_database(path: &Path) -> AcsResult<Self> {
        let db = Connection::open_with_flags(
            path,
            OpenFlags::SQLITE_OPEN_READ_WRITE
                | OpenFlags::SQLITE_OPEN_CREATE
                | OpenFlags::SQLITE_OPEN_NOFOLLOW,
        )
        .map_err(|_| storage_error())?;
        db.busy_timeout(Duration::from_secs(2))
            .map_err(|_| storage_error())?;
        db.execute_batch(
            "PRAGMA synchronous = FULL;
             CREATE TABLE IF NOT EXISTS notes (
                 binding TEXT PRIMARY KEY,
                 revision BLOB NOT NULL CHECK(length(revision) = 8),
                 summary BLOB NOT NULL CHECK(length(summary) <= 8192)
             ) WITHOUT ROWID;",
        )
        .map_err(|_| storage_error())?;
        Ok(Self { db: Mutex::new(db) })
    }

    pub(super) fn load(&self, binding: &SessionBinding) -> AcsResult<Option<WorkNote>> {
        let key = binding_key(binding)?;
        let db = self.db.lock().map_err(|_| storage_error())?;
        let row: Option<([u8; 8], Vec<u8>)> = db
            .query_row(
                "SELECT revision, summary FROM notes WHERE binding = ?1",
                [&key],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()
            .map_err(|_| storage_error())?;
        row.map(|(revision, summary)| {
            let payload: Summary = serde_json::from_slice(&summary).map_err(|_| storage_error())?;
            payload.into_note(binding.clone(), u64::from_be_bytes(revision))
        })
        .transpose()
    }

    pub(super) fn save(&self, note: &WorkNote) -> AcsResult<()> {
        let key = binding_key(&note.binding)?;
        let summary = serde_json::to_vec(&Summary::from(note)).map_err(|_| storage_error())?;
        if summary.len() > MAX_NOTE {
            return Err(failure(
                ErrorKind::Contract,
                "private summary exceeds 8192 bytes",
            ));
        }
        let db = self.db.lock().map_err(|_| storage_error())?;
        let changed = db.execute(
            "INSERT INTO notes (binding, revision, summary) VALUES (?1, ?2, ?3)
             ON CONFLICT(binding) DO UPDATE SET revision = excluded.revision, summary = excluded.summary
             WHERE excluded.revision > notes.revision",
            params![key, note.revision.to_be_bytes(), summary],
        ).map_err(|_| storage_error())?;
        if changed == 0 {
            return Err(failure(ErrorKind::Logic, "stale private note revision"));
        }
        Ok(())
    }
}

fn binding_key(binding: &SessionBinding) -> AcsResult<String> {
    let scope = &binding.scope;
    let parts = [
        &scope.server.user_scope.0,
        &scope.server.account_ref.0,
        &scope.server.profile_digest.0,
        &scope.project_id.0,
        &scope.worktree_id.0,
        &binding.thread_id.0,
    ];
    let key = serde_json::to_string(&parts).map_err(|_| storage_error())?;
    if key.len() > MAX_KEY || parts.iter().any(|part| part.is_empty()) {
        return Err(failure(ErrorKind::Contract, "invalid private note binding"));
    }
    Ok(key)
}

#[derive(Serialize, Deserialize)]
struct Summary {
    last_ok: Option<String>,
    failure: Option<StoredDiagnostic>,
    next: Option<String>,
    evidence: Option<String>,
    before_epoch: bool,
    since_epoch: Duration,
}

impl From<&WorkNote> for Summary {
    fn from(note: &WorkNote) -> Self {
        let (before_epoch, since_epoch) = match note.timestamp.duration_since(UNIX_EPOCH) {
            Ok(duration) => (false, duration),
            Err(error) => (true, error.duration()),
        };
        Self {
            last_ok: note.last_ok.clone(),
            failure: note.failure.as_ref().map(StoredDiagnostic::from),
            next: note.next.clone(),
            evidence: note.evidence.as_ref().map(|e| e.0.clone()),
            before_epoch,
            since_epoch,
        }
    }
}

impl Summary {
    fn into_note(self, binding: SessionBinding, revision: u64) -> AcsResult<WorkNote> {
        let timestamp: Option<SystemTime> = if self.before_epoch {
            UNIX_EPOCH.checked_sub(self.since_epoch)
        } else {
            UNIX_EPOCH.checked_add(self.since_epoch)
        };
        Ok(WorkNote {
            binding,
            revision,
            last_ok: self.last_ok,
            failure: self.failure.map(Diagnostic::from),
            next: self.next,
            evidence: self.evidence.map(EvidenceRef),
            timestamp: timestamp.ok_or_else(storage_error)?,
        })
    }
}

#[derive(Serialize, Deserialize)]
enum StoredKind {
    Logic,
    Environment,
    Transport,
    Contract,
    Authorization,
    UsageLimit,
    UncertainEffect,
}

macro_rules! kind_conversion {
    ($from:ident, $to:ident) => {
        impl From<$from> for $to {
            fn from(kind: $from) -> Self {
                match kind {
                    $from::Logic => Self::Logic,
                    $from::Environment => Self::Environment,
                    $from::Transport => Self::Transport,
                    $from::Contract => Self::Contract,
                    $from::Authorization => Self::Authorization,
                    $from::UsageLimit => Self::UsageLimit,
                    $from::UncertainEffect => Self::UncertainEffect,
                }
            }
        }
    };
}
kind_conversion!(ErrorKind, StoredKind);
kind_conversion!(StoredKind, ErrorKind);

#[derive(Serialize, Deserialize)]
struct StoredDiagnostic {
    kind: StoredKind,
    operation: String,
    location: Option<(OsString, Option<u32>)>,
    message: String,
    evidence: Option<String>,
}

impl From<&Diagnostic> for StoredDiagnostic {
    fn from(diagnostic: &Diagnostic) -> Self {
        Self {
            kind: diagnostic.kind.into(),
            operation: diagnostic.operation.clone(),
            location: diagnostic
                .location
                .as_ref()
                .map(|location| (location.path.as_os_str().to_os_string(), location.line)),
            message: diagnostic.message.clone(),
            evidence: diagnostic.evidence.as_ref().map(|e| e.0.clone()),
        }
    }
}

impl From<StoredDiagnostic> for Diagnostic {
    fn from(stored: StoredDiagnostic) -> Self {
        Self {
            kind: stored.kind.into(),
            operation: stored.operation,
            location: stored.location.map(|(path, line)| SourceLocation {
                path: PathBuf::from(path),
                line,
            }),
            message: stored.message,
            evidence: stored.evidence.map(EvidenceRef),
        }
    }
}

fn private_directory_required() -> Diagnostic {
    failure(ErrorKind::Authorization, "owner-only note storage required")
}

fn storage_error() -> Diagnostic {
    failure(
        ErrorKind::Environment,
        "private note storage is unavailable or invalid",
    )
}
