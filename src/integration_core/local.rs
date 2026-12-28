use crate::{
    accounts::{AccountAuthority, AccountMode, AccountResolver},
    contracts::{
        error::{AcsResult, Diagnostic, ErrorKind},
        event::{Event, EventSink},
        server::Supervisor,
        session::{
            NativeInvocation, ProjectId, ServerScope, SessionBinding, SessionScope, ThreadId,
            UserScope, WorktreeId,
        },
    },
    server::{Boundary, Client, Hub, Settings, Work},
};
use std::{
    path::{Path, PathBuf},
    sync::{Arc, Mutex, MutexGuard},
};

/// Owner-controlled policy and inventory. Run callbacks under hub exclusion.
pub trait Owner: EventSink + Send {
    fn authorize(
        &self,
        scope: &SessionScope,
        cwd: &Path,
        existing: Option<&ThreadId>,
    ) -> AcsResult<()>;
    fn work(&self, scope: &ServerScope) -> AcsResult<Work>;
}

type SharedOwner = Arc<Mutex<dyn Owner>>;

fn lock(owner: &SharedOwner) -> AcsResult<MutexGuard<'_, dyn Owner + 'static>> {
    owner.lock().map_err(|_| Diagnostic {
        kind: ErrorKind::Logic,
        operation: "core".into(),
        message: "owner state unavailable".into(),
        location: None,
        evidence: None,
    })
}

struct Adapter<A> {
    accounts: Arc<AccountResolver<A>>,
    owner: SharedOwner,
    user: UserScope,
    runtime: PathBuf,
    binary: PathBuf,
}

impl<A> EventSink for Adapter<A> {
    fn record(&mut self, event: &Event) -> AcsResult<()> {
        lock(&self.owner)?.record(event)
    }
}

impl<A: AccountAuthority + Send + Sync> Boundary for Adapter<A> {
    fn user(&self) -> UserScope {
        self.user.clone()
    }
    fn runtime(&self) -> PathBuf {
        self.runtime.clone()
    }
    fn settings(&self, scope: &ServerScope) -> AcsResult<Settings> {
        Ok(Settings {
            binary: self.binary.clone(),
            home: self.accounts.reauthorize(scope)?.home().into(),
        })
    }
    fn authorize(
        &self,
        scope: &SessionScope,
        cwd: &Path,
        existing: Option<&ThreadId>,
    ) -> AcsResult<()> {
        self.accounts.reauthorize(&scope.server)?;
        lock(&self.owner)?.authorize(scope, cwd, existing)
    }
    fn work(&self, scope: &ServerScope) -> AcsResult<Work> {
        lock(&self.owner)?.work(scope)
    }
}

pub(super) trait AdmissionLocks: Send + Sync {
    fn acquire(&self, scope: &SessionScope, cwd: &Path) -> AcsResult<std::fs::File>;
    fn admit_created(&self, binding: &SessionBinding, cwd: &Path) -> AcsResult<()>;
}

pub struct Core<A> {
    pub(super) locks: Option<Arc<dyn AdmissionLocks>>,
    #[cfg(target_os = "linux")]
    binary: PathBuf,
    accounts: Arc<AccountResolver<A>>,
    hub: Hub,
    owner: SharedOwner,
}

pub struct Session<'a, A> {
    core: &'a Core<A>,
    client: Client,
    binding: SessionBinding,
    invocation: NativeInvocation,
}

impl<A: AccountAuthority> Session<'_, A> {
    pub fn lookup(&self) -> AcsResult<bool> {
        let _guard = self
            .core
            .locks
            .as_ref()
            .map(|l| l.acquire(&self.binding.scope, &self.invocation.cwd))
            .transpose()?;
        self.core.accounts.reauthorize(&self.binding.scope.server)?;
        lock(&self.core.owner)?.authorize(
            &self.binding.scope,
            &self.invocation.cwd,
            Some(&self.binding.thread_id),
        )?;
        self.client.responsive(&self.binding)
    }
    pub fn binding(&self) -> &SessionBinding {
        &self.binding
    }
    pub fn invocation(&self) -> &NativeInvocation {
        &self.invocation
    }
    pub fn detach(mut self) -> AcsResult<()> {
        self.client.detach(&self.binding)
    }
}

impl<A: AccountAuthority + Send + Sync + 'static> Core<A> {
    pub fn open(
        accounts: AccountResolver<A>,
        owner: impl Owner + 'static,
        user: UserScope,
        runtime: PathBuf,
        binary: PathBuf,
    ) -> AcsResult<Self> {
        let accounts = Arc::new(accounts);
        let owner: SharedOwner = Arc::new(Mutex::new(owner));
        let hub = Hub::open(Adapter {
            accounts: accounts.clone(),
            owner: owner.clone(),
            user,
            runtime,
            binary: binary.clone(),
        })?;
        Ok(Self {
            locks: None,
            #[cfg(target_os = "linux")]
            binary,
            accounts,
            hub,
            owner,
        })
    }

    /// Owner-only bootstrap before exposing Core to clients. The owner binds
    /// the complete approved config to the registered profile independently.
    #[cfg(target_os = "linux")]
    pub fn provision_account(
        &mut self,
        provider: &super::authority::SupervisorConnection,
        scope: ServerScope,
        home: PathBuf,
        config: serde_json::Value,
    ) -> AcsResult<()> {
        provider.provision(
            &self.hub,
            scope,
            Settings {
                home,
                binary: self.binary.clone(),
            },
            config,
        )
    }

    pub fn launch(
        &self,
        alias: &str,
        project_id: ProjectId,
        worktree_id: WorktreeId,
        invocation: NativeInvocation,
    ) -> AcsResult<Session<'_, A>> {
        let selected = self
            .accounts
            .select(AccountMode::NativeIsolated, alias, &invocation)?;
        let scope = SessionScope {
            server: selected.identity().scope().clone(),
            project_id,
            worktree_id,
        };
        let mut client = self.hub.client();
        let _guard = self
            .locks
            .as_ref()
            .map(|l| l.acquire(&scope, &invocation.cwd))
            .transpose()?;
        let binding = client.attach_new(&scope, &invocation.cwd)?;
        if let Some(locks) = &self.locks {
            if let Err(e) = locks.admit_created(&binding, &invocation.cwd) {
                client.detach(&binding)?;
                return Err(e);
            }
        }
        Ok(Session {
            core: self,
            client,
            binding,
            invocation,
        })
    }

    pub fn resume(
        &self,
        binding: SessionBinding,
        invocation: NativeInvocation,
    ) -> AcsResult<Session<'_, A>> {
        let mut client = self.hub.client();
        let _guard = self
            .locks
            .as_ref()
            .map(|l| l.acquire(&binding.scope, &invocation.cwd))
            .transpose()?;
        client.attach_existing(&binding, &invocation.cwd)?;
        Ok(Session {
            core: self,
            client,
            binding,
            invocation,
        })
    }

    pub fn shutdown_idle(&self, scope: &ServerScope) -> AcsResult<bool> {
        self.hub.reap(scope)
    }
}
