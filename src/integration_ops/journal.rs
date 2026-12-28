//! One pre-provisioned private directory per incident, stable across restarts.
use super::*;
use serde_json::{json, Value};
use std::{
    fs::{self, File, OpenOptions},
    io::Write,
    os::unix::fs::{MetadataExt, OpenOptionsExt},
    path::PathBuf,
};

pub struct FileJournal {
    directory: PathBuf,
    binding: SessionBinding,
}
impl FileJournal {
    pub fn open(directory: PathBuf, binding: SessionBinding) -> AcsResult<Self> {
        let meta = fs::symlink_metadata(&directory).map_err(|_| unavailable())?;
        if !directory.is_absolute()
            || directory.canonicalize().ok().as_ref() != Some(&directory)
            || !meta.is_dir()
            || meta.uid() != rustix::process::geteuid().as_raw()
            || meta.mode() & 0o077 != 0
        {
            return Err(diagnostic(
                ErrorKind::Authorization,
                "Expected a private incident directory.",
            ));
        }
        Ok(Self { directory, binding })
    }
    fn write_once(
        &self,
        name: &str,
        binding: &SessionBinding,
        action: &str,
        details: Value,
    ) -> AcsResult<()> {
        if binding != &self.binding {
            return Err(diagnostic(
                ErrorKind::Authorization,
                "Journal binding mismatch.",
            ));
        }
        let scope = &binding.scope;
        let data = json!({"version":1,"binding":[scope.server.user_scope.0,scope.server.account_ref.0,
            scope.server.profile_digest.0,scope.project_id.0,scope.worktree_id.0,binding.thread_id.0],
            "action":action,"details":details});
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(self.directory.join(name))
            .map_err(|_| unavailable())?;
        file.write_all(data.to_string().as_bytes())
            .and_then(|_| file.sync_all())
            .and_then(|_| File::open(&self.directory)?.sync_all())
            .map_err(|_| unavailable())
    }
}
fn unavailable() -> Diagnostic {
    diagnostic(
        ErrorKind::UncertainEffect,
        "Incident journal requires reconciliation.",
    )
}
impl IncidentJournal for FileJournal {
    fn claim(&mut self, binding: &SessionBinding, action: &str) -> AcsResult<()> {
        self.write_once("intent", binding, action, Value::Null)
    }
    fn record(&mut self, r: &Receipt) -> AcsResult<()> {
        self.write_once("receipt", &r.binding, &r.action_id, json!({
            "outcome":format!("{:?}",r.outcome),"evidence":r.evidence.as_ref().map(|v| &v.0),
            "usage":r.usage.map(|u| json!({"input":u.input,"cached_input":u.cached_input,"output":u.output})),
            "duration":r.duration.map(|d| [d.as_secs(),u64::from(d.subsec_nanos())])
        }))
    }
}
