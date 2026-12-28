//! One owner per private user runtime. Give each subscriber its own Client.
use crate::contracts::{
    error::{AcsResult, Diagnostic, ErrorKind},
    event::{Event, EventKind, EventSink},
    platform::{WakeRecord, WakeState},
    server::{PrivateEndpoint, ServerHealth, Supervisor},
    session::{ServerScope, SessionBinding, SessionScope, ThreadId, UserScope},
};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, MutexGuard},
    time::SystemTime,
};

#[cfg(unix)]
mod native;
#[cfg(unix)]
use native::{Connection, Server};

#[cfg(target_os = "linux")]
pub(crate) use native::AccountEndpoint;

pub struct Settings {
    pub binary: PathBuf,
    pub home: PathBuf,
}

/// Trusted adapter. Supply a stable, private runtime for the effective user.
/// Authorize exact durable bindings before resume, including after a restart.
pub trait Boundary: EventSink + Send {
    fn user(&self) -> UserScope;
    fn runtime(&self) -> PathBuf;
    fn settings(&self, scope: &ServerScope) -> AcsResult<Settings>;
    fn authorize(
        &self,
        scope: &SessionScope,
        cwd: &Path,
        existing: Option<&ThreadId>,
    ) -> AcsResult<()>;
    /// Must include external subscribers, in-flight turns and queued operations.
    /// Hold admission closed through cleanup. Return an error on unknown state.
    fn work(&self, scope: &ServerScope) -> AcsResult<Work>;
}

pub struct Work {
    pub busy: bool,
    pub wakes: Vec<WakeRecord>,
}

fn error(kind: ErrorKind, message: &str) -> Diagnostic {
    Diagnostic {
        kind,
        operation: "server".into(),
        message: message.into(),
        location: None,
        evidence: None,
    }
}

#[cfg(unix)]
struct Writer {
    owner: Arc<()>,
    binding: SessionBinding,
    cwd: PathBuf,
    connection: Connection,
}

#[cfg(unix)]
struct State {
    adapter: Box<dyn Boundary>,
    runtime: PathBuf,
    _lock: std::fs::File,
    servers: HashMap<ServerScope, Server>,
    writers: HashMap<ThreadId, Writer>,
    known: HashMap<ThreadId, (SessionScope, PathBuf)>,
    sequence: u64,
}

#[cfg(unix)]
pub struct Hub(Arc<Mutex<State>>);

#[cfg(unix)]
pub struct Client {
    hub: Hub,
    owner: Arc<()>,
}

#[cfg(unix)]
impl Hub {
    pub fn open(adapter: impl Boundary + 'static) -> AcsResult<Self> {
        let runtime = adapter.runtime();
        let lock = native::claim(&runtime)?;
        Ok(Self(Arc::new(Mutex::new(State {
            runtime,
            _lock: lock,
            adapter: Box::new(adapter),
            servers: HashMap::new(),
            writers: HashMap::new(),
            known: HashMap::new(),
            sequence: 0,
        }))))
    }

    #[cfg(target_os = "linux")]
    pub(crate) fn provision_account(
        &self,
        scope: &ServerScope,
        settings: Settings,
    ) -> AcsResult<AccountEndpoint> {
        let mut state = self.state()?;
        state.check(scope)?;
        if state.servers.contains_key(scope)
            || state
                .servers
                .values()
                .any(|s| s.settings.home == settings.home)
        {
            return Err(error(
                ErrorKind::Authorization,
                "scope or home already assigned",
            ));
        }
        let server = Server::spawn(settings, &state.runtime, true)?;
        let server = state.servers.entry(scope.clone()).or_insert(server);
        server.account_endpoint()
    }

    pub fn client(&self) -> Client {
        Client {
            hub: Hub(self.0.clone()),
            owner: Arc::new(()),
        }
    }

    fn state(&self) -> AcsResult<MutexGuard<'_, State>> {
        self.0
            .lock()
            .map_err(|_| error(ErrorKind::Logic, "supervisor poisoned"))
    }

    pub fn reap(&self, scope: &ServerScope) -> AcsResult<bool> {
        let mut state = self.state()?;
        state.check(scope)?;
        if !state.servers.contains_key(scope)
            || state
                .writers
                .values()
                .any(|w| &w.binding.scope.server == scope)
        {
            return Ok(false);
        }
        let work = state.adapter.work(scope)?;
        if work.busy
            || work.wakes.iter().any(|w| {
                &w.binding.scope.server == scope
                    && !matches!(w.state, WakeState::Recovered | WakeState::Cancelled)
            })
        {
            return Ok(false);
        }
        let server = state.servers.get_mut(scope).unwrap();
        if !server.stop_if_idle()? {
            return Ok(false);
        }
        state.servers.remove(scope);
        state.record("reaped");
        Ok(true)
    }
}

#[cfg(unix)]
impl State {
    fn check(&self, scope: &ServerScope) -> AcsResult<()> {
        if self.adapter.user() != scope.user_scope {
            return Err(error(ErrorKind::Authorization, "wrong user"));
        }
        Ok(())
    }

    fn server(&mut self, scope: &ServerScope) -> AcsResult<&mut Server> {
        self.check(scope)?;
        let settings = self.adapter.settings(scope)?;
        if let Some(current) = self.servers.get(scope) {
            if current.settings.home != settings.home || current.settings.binary != settings.binary
            {
                return Err(error(ErrorKind::Authorization, "settings changed"));
            }
        } else {
            if self
                .servers
                .values()
                .any(|s| s.settings.home == settings.home)
            {
                return Err(error(ErrorKind::Authorization, "home already assigned"));
            }
            let server = Server::start(settings, &self.runtime)?;
            self.servers.insert(scope.clone(), server);
            self.record("started");
        }
        let server = self.servers.get_mut(scope).unwrap();
        server.alive()?;
        Ok(server)
    }

    fn record(&mut self, action: &str) {
        self.sequence += 1;
        let timestamp = SystemTime::now();
        // Observability failure must never cause a native operation to be retried.
        let _ = self.adapter.record(&Event {
            id: format!("server-{timestamp:?}-{}", self.sequence),
            timestamp,
            kind: EventKind::Operation(format!("server/{action}")),
        });
    }
}

#[cfg(unix)]
impl Client {
    fn attach(
        &self,
        scope: &SessionScope,
        cwd: &Path,
        id: Option<&ThreadId>,
    ) -> AcsResult<SessionBinding> {
        let mut state = self.hub.state()?;
        state.check(&scope.server)?;
        if !cwd.is_absolute() || !cwd.is_dir() || cwd.to_str().is_none() {
            return Err(error(ErrorKind::Contract, "invalid native cwd"));
        }
        state.adapter.authorize(scope, cwd, id)?;
        if let Some(id) = id {
            if state.writers.contains_key(id) {
                return Err(error(
                    ErrorKind::Authorization,
                    "thread already has a writer",
                ));
            }
            if state
                .known
                .get(id)
                .is_some_and(|(s, p)| s != scope || p.as_os_str() != cwd.as_os_str())
            {
                return Err(error(ErrorKind::Authorization, "binding mismatch"));
            }
        }
        let mut connection = state.server(&scope.server)?.connect()?;
        let thread_id = connection.attach(cwd, id)?;
        if id.is_none() && state.known.contains_key(&thread_id) {
            return Err(error(ErrorKind::Contract, "native thread id reused"));
        }
        let binding = SessionBinding {
            scope: scope.clone(),
            thread_id: thread_id.clone(),
        };
        state
            .known
            .insert(thread_id.clone(), (scope.clone(), cwd.into()));
        state.writers.insert(
            thread_id,
            Writer {
                owner: self.owner.clone(),
                binding: binding.clone(),
                cwd: cwd.into(),
                connection,
            },
        );
        state.record("attached");
        Ok(binding)
    }

    pub fn responsive(&self, binding: &SessionBinding) -> AcsResult<bool> {
        let mut state = self.hub.state()?;
        let writer = self.writer(&mut state, binding)?;
        writer.connection.read(&binding.thread_id, &writer.cwd)
    }

    fn writer<'a>(
        &self,
        state: &'a mut State,
        binding: &SessionBinding,
    ) -> AcsResult<&'a mut Writer> {
        state
            .writers
            .get_mut(&binding.thread_id)
            .filter(|w| w.binding == *binding && Arc::ptr_eq(&w.owner, &self.owner))
            .ok_or_else(|| error(ErrorKind::Authorization, "not this client's binding"))
    }
}

#[cfg(unix)]
impl Supervisor for Client {
    fn endpoint(&mut self, scope: &ServerScope) -> AcsResult<PrivateEndpoint> {
        self.hub.state()?.server(scope)?.endpoint()
    }
    fn attach_new(&mut self, scope: &SessionScope, cwd: &Path) -> AcsResult<SessionBinding> {
        self.attach(scope, cwd, None)
    }
    fn attach_existing(&mut self, binding: &SessionBinding, cwd: &Path) -> AcsResult<()> {
        self.attach(&binding.scope, cwd, Some(&binding.thread_id))
            .map(drop)
    }
    fn detach(&mut self, binding: &SessionBinding) -> AcsResult<()> {
        let mut state = self.hub.state()?;
        self.writer(&mut state, binding)?;
        state.writers.remove(&binding.thread_id);
        state.record("detached");
        Ok(())
    }
    fn health(&self, scope: &ServerScope) -> AcsResult<ServerHealth> {
        let mut state = self.hub.state()?;
        state.check(scope)?;
        Ok(
            if state
                .servers
                .get_mut(scope)
                .is_some_and(|s| s.connect().is_ok())
            {
                ServerHealth::Ready
            } else {
                ServerHealth::Unavailable
            },
        )
    }
}

#[cfg(unix)]
impl Drop for Client {
    fn drop(&mut self) {
        if let Ok(mut state) = self.hub.state() {
            state
                .writers
                .retain(|_, w| !Arc::ptr_eq(&w.owner, &self.owner));
        }
    }
}

#[cfg(not(unix))]
pub struct Hub;
#[cfg(not(unix))]
impl Hub {
    pub fn open(_: impl Boundary + 'static) -> AcsResult<Self> {
        Err(error(
            ErrorKind::Environment,
            "unsupported private app-server transport",
        ))
    }
}

#[cfg(all(test, unix))]
mod tests;
