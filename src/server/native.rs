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
    socket: PathBuf,
    pinned: Option<(PathBuf, u64, u64)>,
}

impl Server {
    pub fn start(settings: Settings, runtime: &Path) -> AcsResult<Self> {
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
        let child = Command::new(&settings.binary)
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
            socket,
            pinned: None,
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
    pub fn stop_if_idle(&mut self) -> AcsResult<bool> {
        if self.child.try_wait().map_err(transport)?.is_none() {
            let mut c = self.connect()?;
            let list = c.call("thread/loaded/list", json!({}))?;
            if !list["data"].as_array().ok_or_else(invalid)?.is_empty()
                || !list["nextCursor"].is_null()
            {
                return Ok(false);
            }
            self.child.kill().map_err(transport)?;
            self.child.wait().map_err(transport)?;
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
        let reply = self.exchange(method, params)?;
        if reply.get("error").is_some() {
            return Err(invalid());
        }
        reply.get("result").cloned().ok_or_else(invalid)
    }

    fn exchange(&mut self, method: &str, params: Value) -> AcsResult<Value> {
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
                    if v["id"] != self.id {
                        return Err(invalid());
                    }
                    return Ok(v);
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
        let uncertain = || error(ErrorKind::UncertainEffect, "native attach unconfirmed");
        let reply = self.exchange(method, params).map_err(|_| uncertain())?;
        if let Some(id) = id {
            if reply.get("result").is_none()
                && reply["error"]["code"] == -32600
                && reply["error"]["message"].as_str()
                    == Some(format!("no rollout found for thread id {}", id.0).as_str())
            {
                return Err(error(
                    ErrorKind::Contract,
                    "thread/resume rejected: no rollout",
                ));
            }
        }
        if reply.get("error").is_some() {
            return Err(uncertain());
        }
        let v = reply.get("result").ok_or_else(uncertain)?;
        let actual = v["thread"]["id"].as_str().ok_or_else(uncertain)?;
        if actual.is_empty()
            || id.is_some_and(|i| i.0 != actual)
            || v["cwd"].as_str() != cwd.to_str()
            || v["thread"]["cwd"].as_str() != cwd.to_str()
        {
            return Err(uncertain());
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
