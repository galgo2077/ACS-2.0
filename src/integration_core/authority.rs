//! Owner-issued grants for a single disposable project and native account.
//! Place the grant in a coordinator-controlled directory outside the native home.
//! Atomically replace the grant to renew it, or remove it to revoke admission.
use super::Owner;
use crate::{
    accounts::{AccountAuthority, NativeAuthorization},
    contracts::{
        error::{AcsResult, Diagnostic, ErrorKind},
        event::{Event, EventSink},
        session::{ServerScope, SessionScope, ThreadId},
    },
    server::Work,
};
use serde::{Deserialize, Serialize};
use std::{
    fs::{self, File},
    io::Read,
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

/// Trusted coordinator transport. Read account/read(refreshToken=false) on the
/// pinned native endpoint and independently attest the effective launch profile.
/// Return None if either the endpoint or the effective settings cannot be verified.
pub trait NativeAccountReader: Send + Sync {
    fn read(&self, scope: &ServerScope, home: &Path) -> Option<NativeAccountSnapshot>;
}

pub struct NativeAccountSnapshot {
    pub account_read_result: serde_json::Value,
    pub effective_profile: crate::contracts::session::ProfileDigest,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Grant {
    user: String,
    account: String,
    profile: String,
    native_user_id: String,
    home: PathBuf,
    project: String,
    worktree: String,
    cwd: PathBuf,
    threads: Vec<String>,
    expires_unix: u64,
}

pub struct GrantAuthority<R> {
    grant_file: PathBuf,
    registered_home: PathBuf,
    reader: R,
}

impl<R: NativeAccountReader> GrantAuthority<R> {
    /// The coordinator supplies the path under stable trusted ancestors.
    pub fn new(grant_file: PathBuf, registered_home: PathBuf, reader: R) -> Self {
        Self {
            grant_file,
            registered_home,
            reader,
        }
    }

    fn load(&self) -> Option<Grant> {
        read_private(&self.grant_file)
    }

    fn verify_grant(&self, grant: &Grant, scope: &ServerScope, home: &Path) -> NativeAuthorization {
        if self.registered_home != home
            || self.grant_file.starts_with(home)
            || grant.home != home
            || home.canonicalize().ok().as_deref() != Some(home)
            || grant.user != scope.user_scope.0
            || grant.account != scope.account_ref.0
            || grant.profile != scope.profile_digest.0
            || grant.native_user_id.is_empty()
        {
            return NativeAuthorization::Missing;
        }
        let Some(deadline) = UNIX_EPOCH.checked_add(Duration::from_secs(grant.expires_unix)) else {
            return NativeAuthorization::Missing;
        };
        if deadline <= SystemTime::now() {
            return NativeAuthorization::Expired;
        }
        let uid = rustix::process::geteuid().as_raw();
        if !fs::metadata(home).is_ok_and(|m| m.is_dir() && m.uid() == uid && m.mode() & 0o077 == 0)
            || !fs::symlink_metadata(home.join("auth.json")).is_ok_and(|m| private_file(&m, uid))
        {
            return NativeAuthorization::UnsupportedIsolation;
        }
        let Some(snapshot) = self.reader.read(scope, home) else {
            return NativeAuthorization::UnsupportedIsolation;
        };
        if snapshot.effective_profile != scope.profile_digest
            || snapshot
                .account_read_result
                .pointer("/account/type")
                .and_then(|s| s.as_str())
                != Some("chatgpt")
            || snapshot.account_read_result["userId"].as_str()
                != Some(grant.native_user_id.as_str())
        {
            return NativeAuthorization::Missing;
        }
        NativeAuthorization::Verified {
            valid_until: deadline,
        }
    }
}

fn private_file(meta: &fs::Metadata, uid: u32) -> bool {
    meta.is_file() && meta.uid() == uid && meta.mode() & 0o077 == 0 && meta.nlink() == 1
}

impl<R: NativeAccountReader> AccountAuthority for Arc<GrantAuthority<R>> {
    fn verify(&self, scope: &ServerScope, home: &Path) -> NativeAuthorization {
        self.load().map_or(NativeAuthorization::Missing, |g| {
            self.verify_grant(&g, scope, home)
        })
    }
}

/// Compose durable grant checks with the coordinator's existing binding and work inventory.
pub struct GrantOwner<R, O> {
    pub authority: Arc<GrantAuthority<R>>,
    pub owner: O,
}

impl<R, O: EventSink> EventSink for GrantOwner<R, O> {
    fn record(&mut self, event: &Event) -> AcsResult<()> {
        self.owner.record(event)
    }
}

impl<R: NativeAccountReader, O: Owner> Owner for GrantOwner<R, O> {
    fn authorize(
        &self,
        scope: &SessionScope,
        cwd: &Path,
        existing: Option<&ThreadId>,
    ) -> AcsResult<()> {
        let allowed = self.authority.load().is_some_and(|g| {
            g.project == scope.project_id.0
                && g.worktree == scope.worktree_id.0
                && g.cwd == cwd
                && cwd.canonicalize().ok().as_deref() == Some(cwd)
                && existing.is_none_or(|id| g.threads.contains(&id.0))
                && matches!(self.authority.verify_grant(&g, &scope.server, &g.home),
                NativeAuthorization::Verified { valid_until } if valid_until > SystemTime::now())
        });
        if !allowed {
            return Err(Diagnostic {
                kind: ErrorKind::Authorization,
                operation: "core.grant".into(),
                message: "Current project authorization required".into(),
                location: None,
                evidence: None,
            });
        }
        self.owner.authorize(scope, cwd, existing)
    }
    fn work(&self, scope: &ServerScope) -> AcsResult<Work> {
        self.owner.work(scope)
    }
}

/// Obtain a freshly initialized connection from the trusted coordinator. The
/// provider verifies the server process, endpoint, file credential store and
/// immutable effective profile for exactly this scope and home at checkout.
pub trait AttestedConnection: Send + Sync {
    fn connect(
        &self,
        scope: &ServerScope,
        home: &Path,
    ) -> Option<(
        tungstenite::WebSocket<std::os::unix::net::UnixStream>,
        crate::contracts::session::ProfileDigest,
    )>;
}

pub struct StockAccountReader<C>(pub C);

impl<C: AttestedConnection> NativeAccountReader for StockAccountReader<C> {
    fn read(&self, scope: &ServerScope, home: &Path) -> Option<NativeAccountSnapshot> {
        use tungstenite::Message;
        let (mut client, effective_profile) = self.0.connect(scope, home)?;
        let timeout = Some(Duration::from_secs(1));
        client.get_ref().set_read_timeout(timeout).ok()?;
        client.get_ref().set_write_timeout(timeout).ok()?;
        let request = serde_json::json!({"id":"acs-account-read","method":"account/read","params":{"refreshToken":false}});
        client.send(Message::text(request.to_string())).ok()?;
        for _ in 0..8 {
            let Message::Text(frame) = client.read().ok()? else {
                return None;
            };
            let reply: serde_json::Value = serde_json::from_str(&frame).ok()?;
            if reply.get("id").is_none() && reply["method"].is_string() {
                continue;
            }
            if reply["id"] != "acs-account-read" || reply.get("error").is_some() {
                return None;
            }
            return Some(NativeAccountSnapshot {
                account_read_result: reply.get("result")?.clone(),
                effective_profile,
            });
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::contracts::session::*;
    use std::os::unix::fs::PermissionsExt;

    struct Fixture;
    impl NativeAccountReader for Fixture {
        fn read(&self, scope: &ServerScope, _: &Path) -> Option<NativeAccountSnapshot> {
            Some(NativeAccountSnapshot {
                account_read_result: serde_json::json!({"account":{"type":"chatgpt"},"userId":"fixture"}),
                effective_profile: scope.profile_digest.clone(),
            })
        }
    }
    impl EventSink for Fixture {
        fn record(&mut self, _: &Event) -> AcsResult<()> {
            Ok(())
        }
    }
    impl Owner for Fixture {
        fn authorize(&self, _: &SessionScope, _: &Path, _: Option<&ThreadId>) -> AcsResult<()> {
            Ok(())
        }
        fn work(&self, _: &ServerScope) -> AcsResult<Work> {
            Ok(Work {
                busy: false,
                wakes: vec![],
            })
        }
    }

    #[test]
    fn disposable_policy_changes_fail_closed() {
        let root = tempfile::tempdir().unwrap();
        let root = root.path().canonicalize().unwrap();
        let home = root.join("disposable");
        fs::create_dir(&home).unwrap();
        for dir in [&root, &home] {
            fs::set_permissions(dir, fs::Permissions::from_mode(0o700)).unwrap();
        }
        let store = home.join("auth.json");
        fs::write(&store, []).unwrap();
        fs::set_permissions(&store, fs::Permissions::from_mode(0o600)).unwrap();
        let path = root.join("grant");
        let scope = SessionScope {
            server: ServerScope {
                user_scope: UserScope("u".into()),
                account_ref: AccountRef("a".into()),
                profile_digest: ProfileDigest("p".into()),
            },
            project_id: ProjectId("project".into()),
            worktree_id: WorktreeId("w".into()),
        };
        let owner = GrantOwner {
            authority: Arc::new(GrantAuthority::new(path.clone(), home.clone(), Fixture)),
            owner: Fixture,
        };
        let id = ThreadId("disposable".into());
        let check = || owner.authorize(&scope, &root, Some(&id)).is_ok();
        let grant = serde_json::json!({"user":"u","account":"a","profile":"p","native_user_id":"fixture","home":home,"project":"project","worktree":"w","cwd":root,"threads":["disposable"],"expires_unix":4102444800u64});
        let write = |g: &serde_json::Value| {
            fs::write(&path, g.to_string()).unwrap();
            fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
        };
        assert!(!check());
        write(&grant);
        assert!(check());
        assert!(owner
            .authorize(&scope, &root, Some(&ThreadId("different".into())))
            .is_err());
        for field in [
            "user",
            "account",
            "profile",
            "native_user_id",
            "project",
            "worktree",
            "cwd",
            "home",
            "expires_unix",
        ] {
            let mut wrong = grant.clone();
            wrong[field] = if field == "expires_unix" {
                0.into()
            } else {
                "wrong".into()
            };
            write(&wrong);
            assert!(!check(), "{field}");
        }
        write(&grant);
        fs::hard_link(&store, root.join("other")).unwrap();
        assert!(!check());
        fs::remove_file(root.join("other")).unwrap();
        assert!(check());
        fs::remove_file(&path).unwrap();
        assert!(!check());
    }
}

/// One owner-provisioned scope. Callbacks consult only this independent slot.
#[cfg(target_os = "linux")]
#[derive(Default, Clone)]
pub struct SupervisorConnection(Arc<std::sync::OnceLock<ApprovedEndpoint>>);

#[cfg(target_os = "linux")]
struct ApprovedEndpoint {
    scope: ServerScope,
    config: serde_json::Value,
    native: crate::server::AccountEndpoint,
}

#[cfg(target_os = "linux")]
impl SupervisorConnection {
    pub(super) fn provision(
        &self,
        hub: &crate::server::Hub,
        scope: ServerScope,
        settings: crate::server::Settings,
        config: serde_json::Value,
    ) -> AcsResult<()> {
        let invalid = || Diagnostic {
            kind: ErrorKind::Authorization,
            operation: "core.provision".into(),
            message: "Invalid or already provisioned owner profile".into(),
            location: None,
            evidence: None,
        };
        if self.0.get().is_some() || config["cli_auth_credentials_store"] != "file" {
            return Err(invalid());
        }
        let native = hub.provision_account(&scope, settings)?;
        self.0
            .set(ApprovedEndpoint {
                scope,
                config,
                native,
            })
            .map_err(|_| invalid())
    }
}

#[cfg(target_os = "linux")]
impl NativeAccountReader for SupervisorConnection {
    fn read(&self, scope: &ServerScope, home: &Path) -> Option<NativeAccountSnapshot> {
        StockAccountReader(Checkout(self)).read(scope, home)
    }
}

#[cfg(target_os = "linux")]
struct Checkout<'a>(&'a SupervisorConnection);

#[cfg(target_os = "linux")]
impl AttestedConnection for Checkout<'_> {
    fn connect(
        &self,
        scope: &ServerScope,
        home: &Path,
    ) -> Option<(
        tungstenite::WebSocket<std::os::unix::net::UnixStream>,
        crate::contracts::session::ProfileDigest,
    )> {
        let approved = (self.0).0.get()?;
        if &approved.scope != scope {
            return None;
        }
        Some((
            approved.native.verified(home, &approved.config)?,
            approved.scope.profile_digest.clone(),
        ))
    }
}

fn read_private<T: serde::de::DeserializeOwned>(path: &Path) -> Option<T> {
    let parent = path.parent()?;
    let uid = rustix::process::geteuid().as_raw();
    let dir = fs::metadata(parent).ok()?;
    if parent.canonicalize().ok()? != parent || dir.uid() != uid || dir.mode() & 0o077 != 0 {
        return None;
    }
    let before = fs::symlink_metadata(path).ok()?;
    if !private_file(&before, uid) || before.len() > 65536 {
        return None;
    }
    let file = File::open(path).ok()?;
    let opened = file.metadata().ok()?;
    if !private_file(&opened, uid) || (opened.dev(), opened.ino()) != (before.dev(), before.ino()) {
        return None;
    }
    let mut bytes = Vec::new();
    file.take(65537).read_to_end(&mut bytes).ok()?;
    if bytes.len() > 65536 {
        return None;
    }
    serde_json::from_slice(&bytes).ok()
}

#[cfg(target_os = "linux")]
mod scoped;
#[cfg(target_os = "linux")]
pub use scoped::{open_scoped, ScopedOpenError};
#[cfg(target_os = "linux")]
pub use scoped::ScopedIdentity;
