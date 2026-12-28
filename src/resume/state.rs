//! One row per full binding, including terminal tombstones. Each save is a
//! synchronous autocommit. Keep the exclusive lock across external calls so
//! that registration, cancellation and dispatch cannot race a second owner.
use std::{
    ffi::OsString,
    fs,
    path::Path,
    time::{Duration, UNIX_EPOCH},
};

use rusqlite::{params, Connection, OpenFlags, OptionalExtension, Row};

use super::{invalid, validate, Attempt, Entry, Pause, Reset};
use crate::contracts::{
    error::{AcsResult, Diagnostic, ErrorKind},
    platform::WakeState,
    session::{
        AccountRef, EvidenceRef, ProfileDigest, ProjectId, ServerScope, SessionBinding,
        SessionScope, ThreadId, TurnId, UserScope, WorktreeId,
    },
};

pub struct PrivateState(Connection);

fn unavailable<T>(_: T) -> Diagnostic {
    Diagnostic {
        kind: ErrorKind::Environment,
        operation: "resume.state".into(),
        message: "Private recovery state unavailable or busy".into(),
        location: None,
        evidence: None,
    }
}

impl PrivateState {
    /// Supply a trusted, local, owner-only directory. On Windows the platform
    /// adapter must first verify the owner, DACL and absence of reparse points.
    pub fn open(dir: &Path) -> AcsResult<Self> {
        let meta = fs::symlink_metadata(dir).map_err(unavailable)?;
        if !dir.is_absolute() || !meta.is_dir() {
            return Err(unavailable(()));
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            if meta.mode() & 0o077 != 0 || meta.uid() != rustix::process::geteuid().as_raw() {
                return Err(unavailable(()));
            }
        }
        let db = Connection::open_with_flags(
            dir.join("resume.sqlite3"),
            OpenFlags::SQLITE_OPEN_READ_WRITE
                | OpenFlags::SQLITE_OPEN_CREATE
                | OpenFlags::SQLITE_OPEN_NOFOLLOW,
        )
        .map_err(unavailable)?;
        db.busy_timeout(Duration::ZERO).map_err(unavailable)?;
        db.execute_batch(
            "PRAGMA locking_mode=EXCLUSIVE;
             PRAGMA journal_mode=DELETE;
             PRAGMA synchronous=EXTRA;
             PRAGMA fullfsync=ON;
             BEGIN EXCLUSIVE;
             CREATE TABLE IF NOT EXISTS wakes (
               user_scope TEXT NOT NULL, account TEXT NOT NULL, profile TEXT NOT NULL,
               project TEXT NOT NULL, worktree TEXT NOT NULL, thread TEXT NOT NULL,
               generation BLOB NOT NULL, cwd BLOB NOT NULL, turn TEXT, intent TEXT NOT NULL,
               seconds INTEGER, nanos INTEGER, evidence TEXT,
               state TEXT NOT NULL, attempt TEXT NOT NULL,
               PRIMARY KEY (user_scope,account,profile,project,worktree,thread)
             ) WITHOUT ROWID;
             COMMIT;",
        )
        .map_err(unavailable)?;
        Ok(Self(db))
    }

    pub(super) fn save(&mut self, entry: &Entry) -> AcsResult<()> {
        let p = &entry.pause;
        let b = &p.binding;
        let s = &b.scope.server;
        let deadline = entry
            .reset
            .as_ref()
            .map(|r| r.deadline_utc.duration_since(UNIX_EPOCH))
            .transpose()
            .map_err(|_| invalid())?;
        let seconds = deadline
            .map(|d| i64::try_from(d.as_secs()))
            .transpose()
            .map_err(|_| invalid())?;
        let state = match entry.state {
            WakeState::Pending => "pending",
            WakeState::AccessCheck => "checking",
            WakeState::AwaitingTerminal => "terminal",
            WakeState::Recovered => "recovered",
            WakeState::Cancelled => "cancelled",
        };
        let attempt = match entry.attempt {
            Attempt::None => "none",
            Attempt::Opening => "opening",
            Attempt::Sending => "sending",
            Attempt::Superseded => "superseded",
        };
        self.0
            .execute(
                "INSERT OR REPLACE INTO wakes
             (user_scope,account,profile,project,worktree,thread,generation,cwd,turn,intent,
              seconds,nanos,evidence,state,attempt)
             VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)",
                params![
                    s.user_scope.0,
                    s.account_ref.0,
                    s.profile_digest.0,
                    b.scope.project_id.0,
                    b.scope.worktree_id.0,
                    b.thread_id.0,
                    p.generation.to_be_bytes(),
                    encode(&p.cwd),
                    p.last_turn_id.as_ref().map(|t| &t.0),
                    p.approved_intent_ref.0,
                    seconds,
                    deadline.map(|d| d.subsec_nanos()),
                    entry.reset.as_ref().map(|r| &r.evidence.0),
                    state,
                    attempt,
                ],
            )
            .map_err(unavailable)?;
        Ok(())
    }

    pub(super) fn load(&self, b: &SessionBinding) -> AcsResult<Option<Entry>> {
        let s = &b.scope.server;
        let result = self.0.query_row(
            "SELECT generation,cwd,turn,intent,seconds,nanos,evidence,state,attempt FROM wakes
             WHERE user_scope=? AND account=? AND profile=? AND project=? AND worktree=? AND thread=?",
            params![s.user_scope.0, s.account_ref.0, s.profile_digest.0, b.scope.project_id.0,
                    b.scope.worktree_id.0, b.thread_id.0],
            |row| decode_entry(b, row),
        ).optional().map_err(unavailable)?;
        if let Some(entry) = &result {
            validate(&entry.pause)?;
        }
        Ok(result)
    }

    pub(super) fn keys(&self) -> AcsResult<Vec<(SessionBinding, u64)>> {
        let mut query = self
            .0
            .prepare(
                "SELECT user_scope,account,profile,project,worktree,thread,generation FROM wakes",
            )
            .map_err(unavailable)?;
        let rows = query
            .query_map([], |row| {
                let binding = SessionBinding {
                    scope: SessionScope {
                        server: ServerScope {
                            user_scope: UserScope(row.get(0)?),
                            account_ref: AccountRef(row.get(1)?),
                            profile_digest: ProfileDigest(row.get(2)?),
                        },
                        project_id: ProjectId(row.get(3)?),
                        worktree_id: WorktreeId(row.get(4)?),
                    },
                    thread_id: ThreadId(row.get(5)?),
                };
                Ok((binding, u64::from_be_bytes(row.get(6)?)))
            })
            .map_err(unavailable)?;
        rows.collect::<rusqlite::Result<_>>().map_err(unavailable)
    }
}

fn decode_entry(binding: &SessionBinding, row: &Row<'_>) -> rusqlite::Result<Entry> {
    let corrupt = rusqlite::Error::InvalidQuery;
    let reset = match (
        row.get::<_, Option<i64>>(4)?,
        row.get::<_, Option<u32>>(5)?,
        row.get::<_, Option<String>>(6)?,
    ) {
        (None, None, None) => None,
        (Some(s), Some(n), Some(id)) if s >= 0 && n < 1_000_000_000 && !id.trim().is_empty() => {
            Some(Reset {
                deadline_utc: UNIX_EPOCH
                    .checked_add(Duration::new(s as u64, n))
                    .ok_or(corrupt)?,
                evidence: EvidenceRef(id),
            })
        }
        _ => return Err(corrupt),
    };
    let state = match row.get::<_, String>(7)?.as_str() {
        "pending" => WakeState::Pending,
        "checking" => WakeState::AccessCheck,
        "terminal" => WakeState::AwaitingTerminal,
        "recovered" => WakeState::Recovered,
        "cancelled" => WakeState::Cancelled,
        _ => return Err(rusqlite::Error::InvalidQuery),
    };
    let attempt = match row.get::<_, String>(8)?.as_str() {
        "none" => Attempt::None,
        "opening" => Attempt::Opening,
        "sending" => Attempt::Sending,
        "superseded" if state == WakeState::Cancelled => Attempt::Superseded,
        _ => return Err(rusqlite::Error::InvalidQuery),
    };
    Ok(Entry {
        pause: Pause {
            binding: binding.clone(),
            generation: u64::from_be_bytes(row.get(0)?),
            cwd: decode(row.get(1)?)?.into(),
            last_turn_id: row.get::<_, Option<_>>(2)?.map(TurnId),
            approved_intent_ref: EvidenceRef(row.get(3)?),
        },
        reset,
        state,
        attempt,
    })
}

#[cfg(unix)]
fn encode(path: &Path) -> Vec<u8> {
    use std::os::unix::ffi::OsStrExt;
    path.as_os_str().as_bytes().to_vec()
}

#[cfg(unix)]
fn decode(bytes: Vec<u8>) -> rusqlite::Result<OsString> {
    use std::os::unix::ffi::OsStringExt;
    Ok(OsString::from_vec(bytes))
}

#[cfg(windows)]
fn encode(path: &Path) -> Vec<u8> {
    use std::os::windows::ffi::OsStrExt;
    path.as_os_str()
        .encode_wide()
        .flat_map(u16::to_le_bytes)
        .collect()
}

#[cfg(windows)]
fn decode(bytes: Vec<u8>) -> rusqlite::Result<OsString> {
    use std::os::windows::ffi::OsStringExt;
    let (pairs, tail) = bytes.as_chunks::<2>();
    if !tail.is_empty() {
        return Err(rusqlite::Error::InvalidQuery);
    }
    let wide: Vec<_> = pairs.iter().copied().map(u16::from_le_bytes).collect();
    Ok(OsString::from_wide(&wide))
}
