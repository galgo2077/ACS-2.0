//! Linux offline worker for independently reviewed self-contained executables.
use super::error;
use crate::{
    contracts::error::{AcsResult, ErrorKind},
    tools::{
        Argument, Artifact, Capability, Effect, IsolatedWorker, Manifest, MAX_ARTIFACT_BYTES,
        MAX_OUTPUT_BYTES,
    },
};
use std::{
    fs,
    io::{Read, Seek, Write},
    os::unix::fs::PermissionsExt,
    path::PathBuf,
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};

/// Broker-provisioned pins and inert bytes. Never interpret catalog install commands.
/// The functional probe must be side-effect free and have deterministic stdout.
pub struct StagedProgram {
    pub manifest: Manifest,
    pub bytes: Vec<u8>,
    pub probe_args: Vec<String>,
    pub probe_output: Vec<u8>,
}

pub struct LinuxWorker {
    pub bwrap: PathBuf,
    pub prlimit: PathBuf,
    pub private_staging: PathBuf,
    pub programs: Vec<StagedProgram>,
}

fn failed() -> crate::contracts::error::Diagnostic {
    error(ErrorKind::Environment, "isolated tool execution failed")
}

/// Classic BPF for the native x86-64 ABI. A positive syscall list keeps
/// process creation, networking and namespace operations unavailable.
fn syscall_filter(dir: &std::path::Path) -> AcsResult<fs::File> {
    let mut file = tempfile::tempfile_in(dir).map_err(|_| failed())?;
    let mut emit = |code: u16, yes: u8, no: u8, value: u32| -> std::io::Result<()> {
        file.write_all(&code.to_ne_bytes())?;
        file.write_all(&[yes, no])?;
        file.write_all(&value.to_ne_bytes())
    };
    // Load seccomp_data.arch. Kill on foreign ABIs, including compat mode.
    emit(0x20, 0, 0, 4)
        .and_then(|_| emit(0x15, 1, 0, 0xc000003e))
        .and_then(|_| emit(0x06, 0, 0, 0x80000000))
        .and_then(|_| emit(0x20, 0, 0, 0))
        .map_err(|_| failed())?;
    // File I/O, static runtime startup, clocks, signals, exec and exit.
    use nix::libc;
    for syscall in [
        libc::SYS_read,
        libc::SYS_write,
        libc::SYS_open,
        libc::SYS_close,
        libc::SYS_stat,
        libc::SYS_fstat,
        libc::SYS_lseek,
        libc::SYS_mmap,
        libc::SYS_mprotect,
        libc::SYS_munmap,
        libc::SYS_brk,
        libc::SYS_rt_sigaction,
        libc::SYS_rt_sigprocmask,
        libc::SYS_rt_sigreturn,
        libc::SYS_pread64,
        libc::SYS_access,
        libc::SYS_madvise,
        libc::SYS_getpid,
        libc::SYS_execve,
        libc::SYS_exit,
        libc::SYS_wait4,
        libc::SYS_uname,
        libc::SYS_fcntl,
        libc::SYS_getcwd,
        libc::SYS_readlink,
        libc::SYS_gettimeofday,
        libc::SYS_arch_prctl,
        libc::SYS_futex,
        libc::SYS_set_tid_address,
        libc::SYS_clock_gettime,
        libc::SYS_exit_group,
        libc::SYS_openat,
        libc::SYS_newfstatat,
        libc::SYS_set_robust_list,
        libc::SYS_prlimit64,
        libc::SYS_getrandom,
        libc::SYS_rseq,
    ] {
        emit(0x15, 0, 1, syscall as u32)
            .and_then(|_| emit(0x06, 0, 0, 0x7fff0000))
            .map_err(|_| failed())?;
    }
    emit(0x06, 0, 0, 0x00050001).map_err(|_| failed())?;
    file.rewind().map_err(|_| failed())?;
    Ok(file)
}

impl LinuxWorker {
    fn program(&self, manifest: &Manifest) -> AcsResult<&StagedProgram> {
        self.programs
            .iter()
            .find(|p| &p.manifest == manifest)
            .ok_or_else(|| {
                error(
                    ErrorKind::Authorization,
                    "candidate lacks a staged approval",
                )
            })
    }

    fn invoke(
        &self,
        artifact: &Artifact,
        args: &[String],
        deadline: Instant,
    ) -> AcsResult<Vec<u8>> {
        if Instant::now() >= deadline
            || artifact.bytes.is_empty()
            || artifact.bytes.len() > MAX_ARTIFACT_BYTES
            || !self.prlimit.is_absolute()
            || !self.bwrap.is_absolute()
            || !self.private_staging.is_absolute()
        {
            return Err(failed());
        }
        let dir = tempfile::tempdir_in(&self.private_staging).map_err(|_| failed())?;
        let exe = dir.path().join("tool");
        fs::write(&exe, &artifact.bytes).map_err(|_| failed())?;
        fs::set_permissions(&exe, fs::Permissions::from_mode(0o500)).map_err(|_| failed())?;
        let mut output = tempfile::tempfile_in(dir.path()).map_err(|_| failed())?;
        let mut command = Command::new(&self.prlimit);
        command
            .env_clear()
            .current_dir(dir.path())
            .args([
                "--as=268435456",
                "--cpu=8",
                "--fsize=1048577",
                "--nofile=64",
                "--",
            ])
            .arg(&self.bwrap)
            .args([
                "--unshare-all",
                "--unshare-user",
                "--disable-userns",
                "--die-with-parent",
                "--new-session",
                "--cap-drop",
                "ALL",
                "--clearenv",
                "--ro-bind",
            ])
            .arg(&exe)
            .arg("/tool");
        if artifact.manifest.effect == Effect::PrivateScratch {
            command.args(["--size", "4194304", "--tmpfs", "/tmp", "--chdir", "/tmp"]);
        }
        let filter = syscall_filter(dir.path())?;
        let mut child = command
            .args(["--remount-ro", "/", "--seccomp", "0", "--", "/tool"])
            .args(args)
            .stdin(filter)
            .stderr(Stdio::null())
            .stdout(output.try_clone().map_err(|_| failed())?)
            .spawn()
            .map_err(|_| failed())?;
        loop {
            match child.try_wait() {
                Ok(Some(status)) if status.success() => break,
                Ok(Some(_)) => return Err(failed()),
                Ok(None) if Instant::now() < deadline => thread::sleep(Duration::from_millis(5)),
                _ => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(failed());
                }
            }
        }
        output.rewind().map_err(|_| failed())?;
        let mut bytes = Vec::new();
        output
            .take(MAX_OUTPUT_BYTES as u64 + 1)
            .read_to_end(&mut bytes)
            .map_err(|_| failed())?;
        if bytes.len() > MAX_OUTPUT_BYTES {
            return Err(failed());
        }
        Ok(bytes)
    }
}

impl IsolatedWorker for LinuxWorker {
    fn acquire(&self, offer: &Manifest, deadline: Instant) -> AcsResult<Vec<u8>> {
        let p = self.program(offer)?;
        if Instant::now() >= deadline || p.bytes.len() > MAX_ARTIFACT_BYTES {
            return Err(failed());
        }
        Ok(p.bytes.clone())
    }

    fn generate(&self, _: &Capability, _: Instant) -> AcsResult<Artifact> {
        Err(error(
            ErrorKind::Environment,
            "authorized CLI-Anything provider bridge unavailable",
        ))
    }
    fn validate(&self, artifact: &Artifact, deadline: Instant) -> AcsResult<()> {
        let p = self.program(&artifact.manifest)?;
        if self.invoke(artifact, &p.probe_args, deadline)? != p.probe_output {
            return Err(error(
                ErrorKind::Contract,
                "functional probe output mismatch",
            ));
        }
        Ok(())
    }
    fn run(&self, artifact: &Artifact, args: &[Argument], deadline: Instant) -> AcsResult<Vec<u8>> {
        let argv = args
            .iter()
            .map(|arg| match arg {
                Argument::Bool(v) => v.to_string(),
                Argument::Integer(v) => v.to_string(),
                Argument::Text(v) => v.clone(),
            })
            .collect::<Vec<_>>();
        self.invoke(artifact, &argv, deadline)
    }
}
