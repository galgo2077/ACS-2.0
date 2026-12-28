use super::*;
use rustix::process::geteuid;
use serde_json::{json, Value};
use std::{
    fs::{self, File, OpenOptions},
    os::unix::{
        fs::{FileTypeExt, MetadataExt, OpenOptionsExt},
        net::UnixStream,
    },
    process::{Child, Command, Stdio},
    time::{Duration, Instant},
};
use tungstenite::{client, Message, WebSocket};

fn transport<T>(_: T) -> Diagnostic {
    error(ErrorKind::Transport, "native app-server unavailable")
}
fn invalid() -> Diagnostic {
    error(ErrorKind::Contract, "unexpected app-server response")
}
fn private(path: &Path) -> AcsResult<()> {
    let m = fs::symlink_metadata(path).map_err(transport)?;
    if !m.is_dir()
        || m.uid() != geteuid().as_raw()
        || m.mode() & 0o777 != 0o700
        || path.as_os_str() != path.canonicalize().map_err(transport)?.as_os_str()
    {
        return Err(error(
            ErrorKind::Authorization,
            "expected private canonical directory",
        ));
    }
    Ok(())
}

pub(super) fn claim(root: &Path) -> AcsResult<File> {
    private(root)?;
    let lock = OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .mode(0o600)
        .open(root.join("owner.lock"))
        .map_err(transport)?;
    lock.try_lock()
        .map_err(|_| error(ErrorKind::Environment, "supervisor already running"))?;
    Ok(lock)
}

pub(super) struct Server {
    pub settings: Settings,
    child: Child,
    shutdown_requested: bool,
    #[cfg(target_os = "linux")]
    lifetime: Arc<()>,
    socket: PathBuf,
    pinned: Option<(PathBuf, u64, u64)>,
}

impl Server {
    pub fn start(settings: Settings, runtime: &Path) -> AcsResult<Self> {
        Self::spawn(settings, runtime, false)
    }

    pub(super) fn spawn(settings: Settings, runtime: &Path, isolated: bool) -> AcsResult<Self> {
        private(&settings.home)?;
        private(runtime)?;
        if !settings.binary.is_absolute() {
            return Err(error(ErrorKind::Contract, "absolute Stock path required"));
        }
        let dir = tempfile::Builder::new()
            .prefix("s")
            .permissions(std::os::unix::fs::PermissionsExt::from_mode(0o700))
            .tempdir_in(runtime)
            .map_err(transport)?;
        let socket = dir.path().join("s");
        let path = socket.to_str().ok_or_else(invalid)?;
        if path.len() > 100 {
            return Err(error(
                ErrorKind::Environment,
                "private socket path too long",
            ));
        }
        let mut command = Command::new(&settings.binary);
        if isolated {
            command.args(["-c", "cli_auth_credentials_store=\"file\""]);
        }
        let child = command
            .env_clear()
            .env("HOME", &settings.home)
            .env("CODEX_HOME", &settings.home)
            .current_dir(&settings.home)
            .args(["app-server", "--listen", &format!("unix://{path}")])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(transport)?;
        let mut server = Self {
            settings,
            child,
            shutdown_requested: false,
            socket,
            pinned: None,
            #[cfg(target_os = "linux")]
            lifetime: Arc::new(()),
        };
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(10) {
            server.alive()?;
            if server.connect().is_ok() {
                // Never unlink a live server on owner loss.
                let _ = dir.keep();
                return Ok(server);
            }
            std::thread::sleep(Duration::from_millis(40));
        }
        let _ = server.child.kill();
        let _ = server.child.wait();
        server.unlink();
        Err(transport(()))
    }
    pub fn alive(&mut self) -> AcsResult<()> {
        if self.child.try_wait().map_err(transport)?.is_some() {
            return Err(transport(()));
        }
        Ok(())
    }
    pub fn endpoint(&mut self) -> AcsResult<PrivateEndpoint> {
        self.alive()?;
        private(self.socket.parent().unwrap())?;
        // Stock can alias long paths into its per-user socket directory.
        let actual = self.socket.canonicalize().map_err(transport)?;
        private(actual.parent().ok_or_else(invalid)?)?;
        let m = fs::symlink_metadata(&actual).map_err(transport)?;
        if !m.file_type().is_socket() || m.uid() != geteuid().as_raw() || m.mode() & 0o077 != 0 {
            return Err(error(ErrorKind::Authorization, "unsafe native endpoint"));
        }
        let identity = (actual.clone(), m.dev(), m.ino());
        if self.pinned.get_or_insert(identity.clone()) != &identity {
            return Err(error(ErrorKind::Authorization, "native endpoint changed"));
        }
        Ok(PrivateEndpoint::UnixSocket(actual))
    }
    pub fn connect(&mut self) -> AcsResult<Connection> {
        let PrivateEndpoint::UnixSocket(path) = self.endpoint()? else {
            return Err(invalid());
        };
        let stream = UnixStream::connect(path).map_err(transport)?;
        initialize(stream)
    }
    pub fn stop_if_idle(&mut self) -> AcsResult<bool> {
        if self.child.try_wait().map_err(transport)?.is_none() {
            if !self.shutdown_requested {
                let mut c = self.connect()?;
                let list = c.call("thread/loaded/list", json!({}))?;
                if !list["data"].as_array().ok_or_else(invalid)?.is_empty()
                    || !list["nextCursor"].is_null()
                {
                    return Ok(false);
                }
                drop(c);
                // Our unreaped Child reserves its PID. Never escalate or signal twice.
                rustix::process::kill_process(
                    rustix::process::Pid::from_child(&self.child),
                    rustix::process::Signal::INT,
                )
                .map_err(transport)?;
                self.shutdown_requested = true;
            }
            let deadline = Instant::now() + Duration::from_secs(3);
            while self.child.try_wait().map_err(transport)?.is_none() {
                if Instant::now() >= deadline {
                    return Ok(false);
                }
                std::thread::sleep(Duration::from_millis(20));
            }
        }
        self.unlink();
        Ok(true)
    }
    fn unlink(&self) {
        if let Some((path, dev, ino)) = &self.pinned {
            if fs::symlink_metadata(path)
                .is_ok_and(|m| m.file_type().is_socket() && m.dev() == *dev && m.ino() == *ino)
            {
                let _ = fs::remove_file(path);
            }
        }
        if self.socket.is_symlink() {
            let _ = fs::remove_file(&self.socket);
        }
        let _ = fs::remove_dir(self.socket.parent().unwrap());
    }
}

pub(super) struct Connection {
    ws: WebSocket<UnixStream>,
    id: u64,
}
impl Connection {
    fn send(&mut self, value: Value) -> AcsResult<()> {
        self.ws
            .send(Message::text(value.to_string()))
            .map_err(transport)
    }
    fn call(&mut self, method: &str, params: Value) -> AcsResult<Value> {
        self.id += 1;
        self.send(json!({"id":self.id,"method":method,"params":params}))?;
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(10) {
            match self.ws.read().map_err(transport)? {
                Message::Text(text) => {
                    let v: Value = serde_json::from_str(&text).map_err(|_| invalid())?;
                    if v.get("method").is_some() {
                        if v.get("id").is_some() {
                            return Err(invalid());
                        }
                        continue;
                    }
                    if v["id"] != self.id || v.get("error").is_some() {
                        return Err(invalid());
                    }
                    return v.get("result").cloned().ok_or_else(invalid);
                }
                Message::Ping(_) | Message::Pong(_) => continue,
                _ => return Err(transport(())),
            }
        }
        Err(transport(()))
    }
    pub fn read(&mut self, id: &ThreadId, cwd: &Path) -> AcsResult<bool> {
        let v = self.call("thread/read", json!({"threadId":id.0,"includeTurns":false}))?;
        Ok(v["thread"]["id"] == id.0 && v["thread"]["cwd"].as_str() == cwd.to_str())
    }
    pub fn attach(&mut self, cwd: &Path, id: Option<&ThreadId>) -> AcsResult<ThreadId> {
        let (method, params) = if let Some(id) = id {
            if !self.read(id, cwd)? {
                return Err(invalid());
            }
            ("thread/resume", json!({"threadId":id.0}))
        } else {
            ("thread/start", json!({"cwd":cwd}))
        };
        let v = self
            .call(method, params)
            .map_err(|_| error(ErrorKind::UncertainEffect, "native attach unconfirmed"))?;
        let actual = v["thread"]["id"].as_str().ok_or_else(invalid)?;
        if actual.is_empty()
            || id.is_some_and(|i| i.0 != actual)
            || v["cwd"].as_str() != cwd.to_str()
            || v["thread"]["cwd"].as_str() != cwd.to_str()
        {
            return Err(invalid());
        }
        Ok(ThreadId(actual.into()))
    }
}
#[cfg(test)]
impl Server {
    pub(super) fn stop_fixture(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        self.unlink();
    }
}

fn initialize(stream: UnixStream) -> AcsResult<Connection> {
    let timeout = Some(Duration::from_secs(5));
    stream.set_read_timeout(timeout).map_err(transport)?;
    stream.set_write_timeout(timeout).map_err(transport)?;
    let (ws, _) = client("ws://localhost/", stream).map_err(transport)?;
    let mut c = Connection { ws, id: 0 };
    c.call(
        "initialize",
        json!({"clientInfo":{"name":"acs","version":"0.1.0"}}),
    )?;
    c.send(json!({"method":"initialized"}))?;
    Ok(c)
}

#[cfg(target_os = "linux")]
pub(crate) struct AccountEndpoint {
    path: PathBuf,
    inode: (u64, u64),
    home: PathBuf,
    pid: u32,
    start: u64,
    executable: PathBuf,
    lifetime: std::sync::Weak<()>,
}

#[cfg(target_os = "linux")]
fn start_time(pid: u32) -> Option<u64> {
    let stat = fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    stat.rsplit_once(')')?
        .1
        .split_whitespace()
        .nth(19)?
        .parse()
        .ok()
}

#[cfg(target_os = "linux")]
impl Server {
    pub(super) fn account_endpoint(&mut self) -> AcsResult<AccountEndpoint> {
        self.endpoint()?;
        let (path, dev, ino) = self.pinned.clone().ok_or_else(invalid)?;
        let pid = self.child.id();
        Ok(AccountEndpoint {
            path,
            inode: (dev, ino),
            home: self.settings.home.clone(),
            pid,
            start: start_time(pid).ok_or_else(invalid)?,
            executable: self.settings.binary.canonicalize().map_err(transport)?,
            lifetime: Arc::downgrade(&self.lifetime),
        })
    }
}

#[cfg(target_os = "linux")]
impl AccountEndpoint {
    pub(crate) fn verified(&self, home: &Path, approved: &Value) -> Option<WebSocket<UnixStream>> {
        self.lifetime.upgrade()?;
        private(home).ok()?;
        private(self.path.parent()?).ok()?;
        let meta = fs::symlink_metadata(&self.path).ok()?;
        if home != self.home
            || !meta.file_type().is_socket()
            || meta.uid() != geteuid().as_raw()
            || meta.mode() & 0o077 != 0
            || (meta.dev(), meta.ino()) != self.inode
        {
            return None;
        }
        let stream = UnixStream::connect(&self.path).ok()?;
        let peer = rustix::net::sockopt::socket_peercred(&stream).ok()?;
        let exe = fs::read_link(format!("/proc/{}/exe", self.pid)).ok()?;
        if peer.uid != geteuid()
            || u32::try_from(peer.pid.as_raw_pid()).ok() != Some(self.pid)
            || exe != self.executable
            || start_time(self.pid) != Some(self.start)
        {
            return None;
        }
        let mut conn = initialize(stream).ok()?;
        let current = conn
            .call("config/read", json!({"includeLayers":false}))
            .ok()?;
        let config = current.get("config")?;
        if config != approved
            || config.get("cli_auth_credentials_store")?.as_str()? != "file"
            || start_time(self.pid) != Some(self.start)
            || self.lifetime.upgrade().is_none()
        {
            return None;
        }
        Some(conn.ws)
    }
}

#[cfg(all(test, target_os = "linux"))]
mod account_tests {
    use super::*;
    #[test]
    #[ignore = "requires direct disposable ACS_TEST_STOCK"]
    fn pinned_account_transport() {
        use std::os::unix::fs::PermissionsExt;
        let root = tempfile::Builder::new()
            .permissions(fs::Permissions::from_mode(0o700))
            .tempdir_in("/tmp")
            .unwrap();
        let home = root.path().join("home");
        fs::create_dir(&home).unwrap();
        fs::set_permissions(&home, fs::Permissions::from_mode(0o700)).unwrap();
        let mut server = Server::spawn(
            Settings {
                home: home.clone(),
                binary: std::env::var_os("ACS_TEST_STOCK").unwrap().into(),
            },
            root.path(),
            true,
        )
        .unwrap();
        let result = (|| {
            let endpoint = server.account_endpoint().ok()?;
            let config = server
                .connect()
                .ok()?
                .call("config/read", json!({"includeLayers":false}))
                .ok()?;
            let approved = config.get("config")?;
            if endpoint.verified(root.path(), approved).is_some()
                || endpoint.verified(&home, &json!({})).is_some()
            {
                return None;
            }
            let ws = endpoint.verified(&home, approved)?;
            let account = Connection { ws, id: 10 }
                .call("account/read", json!({"refreshToken":false}))
                .ok()?;
            if !account.get("account")?.is_null() {
                return None;
            }
            Some((endpoint, approved.clone()))
        })();
        server.stop_fixture();
        drop(server);
        let (endpoint, approved) = result.expect("pinned logged-out account transport");
        assert!(endpoint.verified(&home, &approved).is_none());
    }
}
