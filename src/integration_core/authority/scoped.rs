use super::*;
use crate::accounts::{AccountRegistration, AccountResolver};
use crate::contracts::session::{AccountRef, ProfileDigest, UserScope};
use crate::integration_core::Core;
use std::collections::{HashMap, HashSet};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Route {
    project: String,
    worktree: String,
    cwd: PathBuf,
    name: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Enrollment {
    user: String,
    account: String,
    profile: String,
    native_user_id: String,
    home: PathBuf,
    config: serde_json::Value,
    expires_unix: u64,
    routes: Vec<Route>,
}

pub struct ScopedIdentity<R>(Arc<Policy<R>>);

struct Policy<R> {
    _home_lock: File,
    identity: GrantAuthority<R>,
    approved: Grant,
    routes: HashMap<(String, String), (PathBuf, PathBuf)>,
}

impl<R: NativeAccountReader> AccountAuthority for ScopedIdentity<R> {
    fn verify(&self, scope: &ServerScope, home: &Path) -> NativeAuthorization {
        self.0.identity.verify_grant(&self.0.approved, scope, home)
    }
}

struct ScopedOwner<R, O>(Arc<Policy<R>>, O);
impl<R, O: EventSink> EventSink for ScopedOwner<R, O> {
    fn record(&mut self, event: &Event) -> AcsResult<()> {
        self.1.record(event)
    }
}
fn denied() -> Diagnostic {
    Diagnostic {
        kind: ErrorKind::Authorization,
        operation: "core.scoped".into(),
        message: "Current owner enrollment and exact binding required".into(),
        location: None,
        evidence: None,
    }
}

impl<R: NativeAccountReader, O: Owner> Owner for ScopedOwner<R, O> {
    fn authorize(
        &self,
        scope: &SessionScope,
        cwd: &Path,
        existing: Option<&ThreadId>,
    ) -> AcsResult<()> {
        let (expected, path) = self
            .0
            .routes
            .get(&(scope.project_id.0.clone(), scope.worktree_id.0.clone()))
            .ok_or_else(denied)?;
        let g: Grant = read_private(path).ok_or_else(denied)?;
        let a = &self.0.approved;
        if expected.as_os_str() != cwd.as_os_str()
            || cwd.canonicalize().ok().as_deref() != Some(cwd)
            || g.cwd != cwd
            || g.project != scope.project_id.0
            || g.worktree != scope.worktree_id.0
            || g.user != a.user
            || g.account != a.account
            || g.profile != a.profile
            || g.native_user_id != a.native_user_id
            || g.home != a.home
            || g.expires_unix != a.expires_unix
            || (existing.is_none() && !g.threads.is_empty())
            || existing.is_some_and(|t| !g.threads.contains(&t.0))
            || !matches!(self.0.identity.verify_grant(&g,&scope.server,&a.home),NativeAuthorization::Verified{valid_until} if valid_until>SystemTime::now())
        {
            return Err(denied());
        }
        self.1.authorize(scope, cwd, existing)
    }
    fn work(&self, scope: &ServerScope) -> AcsResult<Work> {
        self.1.work(scope)
    }
}

/// Failed startup can retain a supervisor. Keep this error in owner custody
/// and retry retirement after inventory clears, before leaving the process.
#[must_use]
pub struct ScopedOpenError {
    pub diagnostic: Diagnostic,
    pending: Option<(Core<ScopedIdentity<SupervisorConnection>>, ServerScope)>,
}

impl From<Diagnostic> for ScopedOpenError {
    fn from(diagnostic: Diagnostic) -> Self {
        Self {
            diagnostic,
            pending: None,
        }
    }
}

impl std::fmt::Debug for ScopedOpenError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ScopedOpenError")
            .field("retirement_pending", &self.pending.is_some())
            .finish()
    }
}

impl ScopedOpenError {
    /// True releases custody only after confirmed retirement (or preflight failure).
    /// False and errors preserve both the coordinator and its exclusive locks.
    pub fn retire(&mut self) -> AcsResult<bool> {
        if let Some((core, scope)) = &self.pending {
            if !core.shutdown_idle(scope)? {
                return Ok(false);
            }
            self.pending = None;
        }
        Ok(true)
    }
}

/// Owner-only production bootstrap. The caller supplies the privately enrolled
/// run directory, never a client-selected grant path.
pub fn open_scoped(
    directory: &Path,
    owner: impl Owner + 'static,
    runtime: PathBuf,
    binary: PathBuf,
) -> Result<Core<ScopedIdentity<SupervisorConnection>>, ScopedOpenError> {
    let enrollment = directory.join("enrollment.json");
    if directory
        .canonicalize()
        .ok()
        .as_deref()
        .map(Path::as_os_str)
        != Some(directory.as_os_str())
        || !fs::metadata(directory).is_ok_and(|m| m.mode() & 0o777 == 0o700)
    {
        return Err(denied().into());
    }
    let e: Enrollment = read_private(&enrollment).ok_or_else(denied)?;
    if UNIX_EPOCH
        .checked_add(Duration::from_secs(e.expires_unix))
        .is_none_or(|d| d <= SystemTime::now())
    {
        return Err(denied().into());
    }
    // The runtime lock alone cannot exclude a second caller using a different
    // runtime for the same enrolled native home.
    let home_lock = File::open(&e.home).map_err(|_| denied())?;
    let meta = home_lock.metadata().map_err(|_| denied())?;
    if !meta.is_dir()
        || meta.uid() != rustix::process::geteuid().as_raw()
        || meta.mode() & 0o777 != 0o700
        || e.home.canonicalize().ok().as_deref().map(Path::as_os_str) != Some(e.home.as_os_str())
    {
        return Err(denied().into());
    }
    home_lock.try_lock().map_err(|_| denied())?;
    let mut routes = HashMap::new();
    let mut files = HashSet::new();
    let mut cwds = HashSet::new();
    for r in e.routes {
        if r.name.is_empty()
            || !r.name.bytes().all(|b| b.is_ascii_alphanumeric())
            || r.name == "enrollment"
            || r.project.is_empty()
            || r.worktree.is_empty()
            || !r.cwd.is_dir()
            || r.cwd.canonicalize().ok() != Some(r.cwd.clone())
            || !files.insert(r.name.clone())
            || !cwds.insert(r.cwd.clone())
            || routes
                .insert(
                    (r.project, r.worktree),
                    (r.cwd, directory.join(format!("{}.json", r.name))),
                )
                .is_some()
        {
            return Err(denied().into());
        }
    }
    if routes.is_empty() || directory.starts_with(&e.home) || e.native_user_id.trim().is_empty() {
        return Err(denied().into());
    }
    let scope = ServerScope {
        user_scope: UserScope(e.user.clone()),
        account_ref: AccountRef(e.account.clone()),
        profile_digest: ProfileDigest(e.profile.clone()),
    };
    let registration = AccountRegistration {
        alias: e.account.clone(),
        account_ref: scope.account_ref.clone(),
        profile_digest: scope.profile_digest.clone(),
        home_name: e
            .home
            .file_name()
            .and_then(|s| s.to_str())
            .ok_or_else(denied)?
            .into(),
    };
    let provider = SupervisorConnection::default();
    let policy = Arc::new(Policy {
        _home_lock: home_lock,
        identity: GrantAuthority::new(enrollment, e.home.clone(), provider.clone()),
        approved: Grant {
            user: e.user,
            account: e.account,
            profile: e.profile,
            native_user_id: e.native_user_id,
            home: e.home.clone(),
            project: String::new(),
            worktree: String::new(),
            cwd: PathBuf::new(),
            threads: vec![],
            expires_unix: e.expires_unix,
        },
        routes,
    });
    let accounts = AccountResolver::new(
        e.home.parent().ok_or_else(denied)?,
        rustix::process::geteuid().as_raw(),
        scope.user_scope.clone(),
        [registration],
        ScopedIdentity(policy.clone()),
    )?;
    let mut core = Core::open(
        accounts,
        ScopedOwner(policy.clone(), owner),
        scope.user_scope.clone(),
        runtime,
        binary,
    )?;
    let startup = core
        .provision_account(&provider, scope.clone(), e.home.clone(), e.config)
        .and_then(|()| {
            match policy
                .identity
                .verify_grant(&policy.approved, &scope, &e.home)
            {
                NativeAuthorization::Verified { valid_until }
                    if valid_until > SystemTime::now() =>
                {
                    Ok(())
                }
                _ => Err(denied()),
            }
        });
    if let Err(diagnostic) = startup {
        let mut failure = ScopedOpenError {
            diagnostic,
            pending: Some((core, scope)),
        };
        // A negative result or inventory error leaves custody in the returned error.
        let _ = failure.retire();
        return Err(failure);
    }
    core.locks = Some(policy);
    Ok(core)
}

impl<R: NativeAccountReader> super::super::local::AdmissionLocks for Policy<R> {
    fn acquire(&self, scope: &SessionScope, cwd: &Path) -> AcsResult<File> {
        let (expected, path) = self
            .routes
            .get(&(scope.project_id.0.clone(), scope.worktree_id.0.clone()))
            .ok_or_else(denied)?;
        if expected.as_os_str() != cwd.as_os_str() {
            return Err(denied());
        }
        let lockpath = path.with_extension("lock");
        let file = File::open(&lockpath).map_err(|_| denied())?;
        let uid = rustix::process::geteuid().as_raw();
        let m = file.metadata().map_err(|_| denied())?;
        if !private_file(&m, uid) || m.mode() & 0o777 != 0o600 {
            return Err(denied());
        }
        file.try_lock().map_err(|_| denied())?;
        let linked = fs::symlink_metadata(lockpath).map_err(|_| denied())?;
        if !linked.is_file() || (linked.dev(), linked.ino()) != (m.dev(), m.ino()) {
            return Err(denied());
        }
        Ok(file)
    }

    fn admit_created(
        &self,
        binding: &crate::contracts::session::SessionBinding,
        cwd: &Path,
    ) -> AcsResult<()> {
        use std::io::Write;
        let scope = &binding.scope;
        let (expected, path) = self
            .routes
            .get(&(scope.project_id.0.clone(), scope.worktree_id.0.clone()))
            .ok_or_else(denied)?;
        let mut g: Grant = read_private(path).ok_or_else(denied)?;
        if g.cwd != cwd
            || expected != cwd
            || g.project != scope.project_id.0
            || g.worktree != scope.worktree_id.0
            || g.native_user_id != self.approved.native_user_id
            || g.expires_unix != self.approved.expires_unix
            || !g.threads.is_empty()
            || binding.thread_id.0.is_empty()
            || !matches!(self.identity.verify_grant(&g,&scope.server,&g.home),NativeAuthorization::Verified{valid_until} if valid_until>SystemTime::now())
        {
            return Err(denied());
        }
        g.threads.push(binding.thread_id.0.clone());
        let mut temp = tempfile::NamedTempFile::new_in(path.parent().ok_or_else(denied)?)
            .map_err(|_| denied())?;
        serde_json::to_writer(&mut temp, &g).map_err(|_| denied())?;
        temp.flush()
            .and_then(|()| temp.as_file().sync_all())
            .map_err(|_| denied())?;
        temp.persist(path).map_err(|_| denied())?;
        Ok(())
    }
}
