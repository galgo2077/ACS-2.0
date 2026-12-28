//! Read-only native Git checks at the boundaries of a worktree assignment.
use std::{
    collections::BTreeSet,
    ffi::{CString, OsStr, OsString},
    fs, io,
    os::unix::ffi::{OsStrExt, OsStringExt},
    path::{Component, Path, PathBuf},
    process::{Command, Output},
};

use crate::contracts::error::{AcsResult, Diagnostic, ErrorKind};

/// Values come from the trusted assignment and verified remote observations.
pub struct Assignment {
    pub worktree: PathBuf,
    pub common_dir: PathBuf,
    pub topic: String,
    pub pr_base: String,
    pub fetch_url: String,
    pub push_url: String,
    pub frozen_base: String,
    pub starting_tip: String,
    pub upstream_tip: String,
    pub integration_tip: String,
    pub owned_directory: PathBuf,
}

#[derive(Debug, Eq, PartialEq)]
pub struct Inspection {
    pub staged: BTreeSet<PathBuf>,
    pub unstaged: BTreeSet<PathBuf>,
}

#[derive(Eq, PartialEq)]
struct Layout {
    git_dir: PathBuf,
    common_dir: PathBuf,
    index: PathBuf,
}

pub struct Preflight {
    assignment: Assignment,
    layout: Layout,
}

impl Preflight {
    /// Capture the assignment in a clean checkout before any edits.
    pub fn begin(cwd: &Path, assignment: Assignment) -> AcsResult<Self> {
        validate_assignment(&assignment)?;
        let layout = identify(cwd, &assignment, &assignment.starting_tip)?;
        let guard = Self { assignment, layout };
        let state = guard.inspect_verified(
            cwd,
            &guard.assignment.starting_tip,
            &guard.assignment.upstream_tip,
        )?;
        if !state.staged.is_empty() || !state.unstaged.is_empty() {
            return Err(deny(
                "Start from a clean worktree and index. Preserve existing edits.",
            ));
        }
        guard.check_history(cwd, &guard.assignment.starting_tip)?;
        Ok(guard)
    }

    /// Require an empty staging area before staging the returned owned paths.
    pub fn before_stage(&self, cwd: &Path) -> AcsResult<Inspection> {
        let state = self.inspect(cwd, &self.assignment.starting_tip)?;
        if !state.staged.is_empty() {
            return Err(deny(
                "The index already contains staged changes. Review it before staging.",
            ));
        }
        Ok(state)
    }

    /// Compare the whole index against the exact set of paths reviewed by the caller.
    pub fn before_commit(&self, cwd: &Path, reviewed_paths: &BTreeSet<PathBuf>) -> AcsResult<()> {
        let state = self.inspect(cwd, &self.assignment.starting_tip)?;
        if state.staged.is_empty() || &state.staged != reviewed_paths {
            return Err(deny(
                "Staged paths differ from the reviewed set. Recheck the staged diff.",
            ));
        }
        Ok(())
    }

    /// Run immediately before a normal topic push, with freshly read origin tips.
    pub fn before_publish(
        &self,
        cwd: &Path,
        reviewed_tip: &str,
        target: &str,
        observed_topic_tip: &str,
        observed_base_tip: &str,
    ) -> AcsResult<()> {
        if observed_topic_tip != self.assignment.upstream_tip {
            return Err(deny(
                "The remote topic tip moved. Reconcile it before publication.",
            ));
        }
        self.review(
            cwd,
            reviewed_tip,
            target,
            observed_topic_tip,
            observed_base_tip,
        )
    }

    /// Run immediately before opening or merging the PR, with freshly read origin tips.
    pub fn before_integration(
        &self,
        cwd: &Path,
        reviewed_tip: &str,
        target: &str,
        observed_topic_tip: &str,
        observed_base_tip: &str,
    ) -> AcsResult<()> {
        if observed_topic_tip != reviewed_tip {
            return Err(deny(
                "Verify that the reviewed commit is the published origin topic tip.",
            ));
        }
        self.review(
            cwd,
            reviewed_tip,
            target,
            observed_topic_tip,
            observed_base_tip,
        )
    }

    fn review(
        &self,
        cwd: &Path,
        reviewed_tip: &str,
        target: &str,
        observed_topic_tip: &str,
        observed_base_tip: &str,
    ) -> AcsResult<()> {
        if target != self.assignment.pr_base {
            return Err(deny("Use the PR base assigned to this topic."));
        }
        if !valid_oid(reviewed_tip) || observed_base_tip != self.assignment.integration_tip {
            return Err(deny("The reviewed commit is invalid or the integration tip drifted. Reconcile it first."));
        }
        let state = self.inspect_with_upstream(cwd, reviewed_tip, observed_topic_tip)?;
        if !state.staged.is_empty() || !state.unstaged.is_empty() {
            return Err(deny("Integration requires a clean worktree and index."));
        }
        if reviewed_tip == self.assignment.integration_tip {
            return Err(deny("There are no topic commits to integrate."));
        }
        ancestor(cwd, &self.assignment.starting_tip, reviewed_tip)?;
        self.check_history(cwd, reviewed_tip)?;
        check_meta(&self.layout, &self.assignment)?;
        check_tip(cwd, &self.assignment, reviewed_tip)
    }

    fn inspect(&self, cwd: &Path, tip: &str) -> AcsResult<Inspection> {
        self.inspect_with_upstream(cwd, tip, &self.assignment.upstream_tip)
    }

    fn inspect_with_upstream(
        &self,
        cwd: &Path,
        tip: &str,
        upstream: &str,
    ) -> AcsResult<Inspection> {
        let assignment = &self.assignment;
        if identify(cwd, assignment, tip)? != self.layout {
            return Err(deny(
                "Git metadata or index moved. Reopen the assigned worktree.",
            ));
        }
        self.inspect_verified(cwd, tip, upstream)
    }

    fn inspect_verified(&self, cwd: &Path, tip: &str, upstream: &str) -> AcsResult<Inspection> {
        let assignment = &self.assignment;
        check_meta(&self.layout, assignment)?;
        let topic_tracking = format!("refs/remotes/origin/{}", assignment.topic);
        let base_tracking = format!("refs/remotes/origin/{}", assignment.pr_base);
        let local_upstream = read(cwd, &["rev-parse", "--verify", &topic_tracking])?;
        // A push may update the tracking ref. Any other move invalidates the inspection.
        if local_upstream != assignment.upstream_tip.as_bytes()
            && local_upstream != upstream.as_bytes()
        {
            return Err(deny(
                "The local upstream ref drifted. Verify the origin topic tip.",
            ));
        }
        expect_ref(cwd, &base_tracking, &assignment.integration_tip)?;
        ancestor(cwd, &assignment.frozen_base, &assignment.integration_tip)?;
        ancestor(cwd, &assignment.integration_tip, tip)?;
        ancestor(cwd, upstream, tip)?;
        let state = inspect_paths(cwd, &assignment.owned_directory)?;
        check_meta(&self.layout, assignment)?;
        check_tip(cwd, assignment, tip)?;
        Ok(state)
    }

    fn check_history(&self, cwd: &Path, tip: &str) -> AcsResult<()> {
        let range = format!("{}..{tip}", self.assignment.integration_tip);
        if !read(cwd, &["rev-list", "--merges", "--max-count=1", &range])?.is_empty() {
            return Err(deny(
                "Topic history contains a merge. Request integration-owner review.",
            ));
        }
        let paths = git(
            cwd,
            &[
                "log",
                "--no-show-signature",
                "--format=",
                "--name-only",
                "--no-renames",
                "--ignore-submodules=none",
                "-z",
                &range,
                "--",
            ],
        )?;
        for path in records(&paths)? {
            check_path(cwd, &self.assignment.owned_directory, path)?;
        }
        Ok(())
    }
}

fn deny(message: &str) -> Diagnostic {
    diagnostic(ErrorKind::Authorization, message)
}

fn diagnostic(kind: ErrorKind, message: &str) -> Diagnostic {
    Diagnostic {
        kind,
        operation: "git preflight".into(),
        location: None,
        message: message.into(),
        evidence: None,
    }
}

fn environment(message: &str) -> Diagnostic {
    diagnostic(ErrorKind::Environment, message)
}

fn validate_assignment(a: &Assignment) -> AcsResult<()> {
    if !a.worktree.is_absolute()
        || !a.common_dir.is_absolute()
        || !normal_relative(&a.owned_directory)
        || a.topic == a.pr_base
        || !a.topic.starts_with("p1/")
        || !["int/core", "int/context", "int/ops"].contains(&a.pr_base.as_str())
        || [&a.fetch_url, &a.push_url]
            .iter()
            .any(|url| url.is_empty() || url.bytes().any(|byte| byte.is_ascii_control()))
        || [
            &a.frozen_base,
            &a.starting_tip,
            &a.upstream_tip,
            &a.integration_tip,
        ]
        .iter()
        .any(|oid| !valid_oid(oid) || oid.len() != a.frozen_base.len())
    {
        return Err(deny(
            "Check the trusted worktree, topic, origin and integration assignment.",
        ));
    }
    let reference = format!("refs/heads/{}", a.topic);
    git(&a.worktree, &["check-ref-format", &reference])?;
    Ok(())
}

fn valid_oid(oid: &str) -> bool {
    matches!(oid.len(), 40 | 64)
        && oid
            .bytes()
            .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
}

fn normal_relative(path: &Path) -> bool {
    !path.as_os_str().is_empty()
        && path
            .components()
            .all(|part| matches!(part, Component::Normal(_)))
        && path
            .as_os_str()
            .as_bytes()
            .split(|byte| *byte == b'/')
            .all(|part| !part.is_empty() && part != b"." && part != b".." && part != b".git")
}

fn command(cwd: &Path, args: &[&str]) -> AcsResult<Output> {
    // Reject routing overrides so native writes and this inspection see the same repository.
    const OVERRIDES: &[&str] = &[
        "GIT_DIR",
        "GIT_WORK_TREE",
        "GIT_COMMON_DIR",
        "GIT_INDEX_FILE",
        "GIT_NAMESPACE",
        "GIT_OBJECT_DIRECTORY",
        "GIT_ALTERNATE_OBJECT_DIRECTORIES",
        "GIT_REPLACE_REF_BASE",
        "GIT_GRAFT_FILE",
        "GIT_SHALLOW_FILE",
        "GIT_CONFIG",
        "GIT_CONFIG_PARAMETERS",
        "GIT_CONFIG_COUNT",
        "GIT_QUARANTINE_PATH",
        "GIT_IMPLICIT_WORK_TREE",
        "GIT_SUPER_PREFIX",
    ];
    if OVERRIDES
        .iter()
        .any(|name| std::env::var_os(name).is_some())
    {
        return Err(deny(
            "Run from the assigned worktree without Git routing overrides.",
        ));
    }
    let mut command = Command::new("git");
    command
        .current_dir(cwd)
        .args([
            "--no-optional-locks",
            "--no-replace-objects",
            "--no-lazy-fetch",
            "-c",
            "core.fsmonitor=false",
            "-c",
            "core.untrackedCache=false",
        ])
        .args(args);
    for (name, _) in std::env::vars_os() {
        if name.as_bytes().starts_with(b"GIT_TRACE") {
            command.env_remove(name);
        }
    }
    command
        .output()
        .map_err(|_| environment("Git could not start. Check the worktree and Git installation."))
}

fn git(cwd: &Path, args: &[&str]) -> AcsResult<Vec<u8>> {
    let output = command(cwd, args)?;
    if !output.status.success() {
        let message = match args[0] {
            "rev-parse" => "Git could not resolve the checkout or a required ref. Verify local metadata and tracking refs.",
            "remote" => "Git could not resolve origin. Verify the configured fetch and push URLs.",
            "status" | "ls-files" => "Git could not inspect the index and worktree. Check metadata access.",
            _ => "Git could not inspect the assignment. Check Git support and repository metadata.",
        };
        return Err(environment(message));
    }
    Ok(output.stdout)
}

fn read(cwd: &Path, args: &[&str]) -> AcsResult<Vec<u8>> {
    let mut bytes = git(cwd, args)?;
    if bytes.last() == Some(&b'\n') {
        bytes.pop();
    }
    Ok(bytes)
}

fn git_path(cwd: &Path, args: &[&str]) -> AcsResult<PathBuf> {
    let path = PathBuf::from(OsString::from_vec(read(cwd, args)?));
    if !path.is_absolute() {
        return Err(environment(
            "Git did not resolve an absolute metadata path.",
        ));
    }
    Ok(path)
}

fn canonical(path: &Path) -> AcsResult<PathBuf> {
    path.canonicalize()
        .map_err(|_| environment("The assigned checkout or Git metadata is inaccessible."))
}

fn identify(cwd: &Path, a: &Assignment, tip: &str) -> AcsResult<Layout> {
    let worktree = canonical(&a.worktree)?;
    if canonical(cwd)? != worktree
        || canonical(&git_path(cwd, &["rev-parse", "--show-toplevel"])?)? != worktree
    {
        return Err(deny("Use the exact assigned worktree root."));
    }
    let git_dir = canonical(&git_path(cwd, &["rev-parse", "--absolute-git-dir"])?)?;
    let common_dir = canonical(&git_path(
        cwd,
        &["rev-parse", "--path-format=absolute", "--git-common-dir"],
    )?)?;
    let index = git_path(
        cwd,
        &["rev-parse", "--path-format=absolute", "--git-path", "index"],
    )?;
    if common_dir != canonical(&a.common_dir)?
        || git_dir.parent() != Some(common_dir.join("worktrees").as_path())
        || index.file_name() != Some(OsStr::new("index"))
        || canonical(
            index
                .parent()
                .ok_or_else(|| environment("Git returned an invalid index path."))?,
        )? != git_dir
    {
        return Err(deny(
            "Use the assigned repository's linked worktree and native index.",
        ));
    }
    let mut backlink = fs::read(git_dir.join("gitdir"))
        .map_err(|_| environment("The linked worktree registration is unreadable."))?;
    if backlink.last() == Some(&b'\n') {
        backlink.pop();
    }
    if canonical(&git_dir.join(OsString::from_vec(backlink)))? != worktree.join(".git") {
        return Err(deny(
            "The linked worktree registration points at a different checkout.",
        ));
    }
    if read(cwd, &["rev-parse", "--show-ref-format"])? != b"files"
        || read(cwd, &["rev-parse", "--is-shallow-repository"])? != b"false"
        || exists(&common_dir.join("info/grafts"))?
    {
        return Err(deny(
            "Use a complete repository with native files refs and no grafts.",
        ));
    }
    if read(cwd, &["remote", "get-url", "--all", "origin"])? != a.fetch_url.as_bytes()
        || read(cwd, &["remote", "get-url", "--push", "--all", "origin"])? != a.push_url.as_bytes()
    {
        return Err(deny(
            "Origin fetch or push configuration differs from the approved repository.",
        ));
    }
    check_tip(cwd, a, tip)?;
    let upstream = format!("refs/remotes/origin/{}", a.topic);
    let remote_key = format!("branch.{}.remote", a.topic);
    let merge_key = format!("branch.{}.merge", a.topic);
    if git(cwd, &["config", "--null", "--get-all", &remote_key])? != b"origin\0"
        || git(cwd, &["config", "--null", "--get-all", &merge_key])?
            != format!("refs/heads/{}\0", a.topic).as_bytes()
        || read(cwd, &["rev-parse", "--symbolic-full-name", "@{upstream}"])? != upstream.as_bytes()
    {
        return Err(deny("The topic must track the matching origin branch."));
    }
    let index = git_dir.join("index");
    Ok(Layout {
        git_dir,
        common_dir,
        index,
    })
}

fn check_tip(cwd: &Path, a: &Assignment, tip: &str) -> AcsResult<()> {
    let head = command(cwd, &["symbolic-ref", "--quiet", "HEAD"])?;
    if !head.status.success() || head.stdout != format!("refs/heads/{}\n", a.topic).as_bytes() {
        return Err(deny(
            "HEAD is detached or on another branch. Use the assigned topic checkout.",
        ));
    }
    expect_ref(cwd, "HEAD", tip)
}

fn expect_ref(cwd: &Path, reference: &str, oid: &str) -> AcsResult<()> {
    if read(cwd, &["rev-parse", "--verify", reference])? != oid.as_bytes() {
        return Err(deny(
            "A required branch tip moved. Verify the checkout and integration base.",
        ));
    }
    Ok(())
}

fn ancestor(cwd: &Path, base: &str, tip: &str) -> AcsResult<()> {
    match command(cwd, &["merge-base", "--is-ancestor", base, tip])?
        .status
        .code()
    {
        Some(0) => Ok(()),
        Some(1) => Err(deny(
            "The checkout lacks a required base or upstream ancestor. Reconcile stale history.",
        )),
        _ => Err(environment(
            "Git could not verify ancestry. Check the required commit objects.",
        )),
    }
}

fn metadata(path: &Path) -> AcsResult<Option<fs::Metadata>> {
    match fs::symlink_metadata(path) {
        Ok(metadata) => Ok(Some(metadata)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(_) => Err(environment(
            "A path could not be inspected. Check filesystem access.",
        )),
    }
}

fn exists(path: &Path) -> AcsResult<bool> {
    Ok(metadata(path)?.is_some())
}

fn writable(path: &Path, directory: bool) -> AcsResult<()> {
    // Linux faccessat with effective IDs checks access without opening a lock for writing.
    extern "C" {
        fn faccessat(
            dirfd: std::ffi::c_int,
            pathname: *const std::ffi::c_char,
            mode: std::ffi::c_int,
            flags: std::ffi::c_int,
        ) -> std::ffi::c_int;
    }
    const AT_FDCWD: std::ffi::c_int = -100;
    const AT_EACCESS: std::ffi::c_int = 0x200;
    const W_OK: std::ffi::c_int = 2;
    const X_OK: std::ffi::c_int = 1;

    let kind_matches = metadata(path)?.is_some_and(|value| {
        if directory {
            value.is_dir()
        } else {
            value.is_file()
        }
    });
    let name = CString::new(path.as_os_str().as_bytes())
        .map_err(|_| environment("Git metadata contains an invalid native path."))?;
    let mode = if directory { W_OK | X_OK } else { W_OK };
    // SAFETY: name is NUL-terminated and remains alive for the duration of the call.
    if !kind_matches || unsafe { faccessat(AT_FDCWD, name.as_ptr(), mode, AT_EACCESS) } != 0 {
        return Err(environment(
            "Git metadata is read-only or inaccessible. Use an authorized writable session.",
        ));
    }
    Ok(())
}

fn check_meta(layout: &Layout, a: &Assignment) -> AcsResult<()> {
    let git_dir = &layout.git_dir;
    let common_dir = &layout.common_dir;
    for name in [
        "index.lock",
        "HEAD.lock",
        "config.worktree.lock",
        "locked",
        "MERGE_HEAD",
        "CHERRY_PICK_HEAD",
        "REVERT_HEAD",
        "REBASE_HEAD",
        "rebase-merge",
        "rebase-apply",
        "sequencer",
        "BISECT_START",
    ] {
        if exists(&git_dir.join(name))? {
            return Err(deny("The linked worktree has a Git lock or operation in progress. Coordinate with its writer."));
        }
    }
    for name in ["packed-refs.lock", "config.lock", "shallow.lock"] {
        if exists(&common_dir.join(name))? {
            return Err(deny(
                "Shared Git metadata is locked. Coordinate with the repository writer.",
            ));
        }
    }
    for directory in [git_dir, common_dir, &common_dir.join("objects")] {
        writable(directory, true)?;
    }
    for file in [
        layout.index.clone(),
        git_dir.join("HEAD"),
        git_dir.join("config.worktree"),
        common_dir.join("config"),
        common_dir.join("packed-refs"),
    ] {
        if exists(&file)? {
            writable(&file, false)?;
        }
    }
    for reference in [
        format!("refs/heads/{}", a.topic),
        format!("refs/remotes/origin/{}", a.topic),
        format!("refs/remotes/origin/{}", a.pr_base),
    ] {
        let path = common_dir.join(reference);
        let mut lock = path.as_os_str().to_os_string();
        lock.push(".lock");
        if exists(Path::new(&lock))? {
            return Err(deny(
                "A required Git ref is locked. Coordinate with the repository writer.",
            ));
        }
        if exists(&path)? {
            writable(&path, false)?;
        }
        for directory in path
            .ancestors()
            .skip(1)
            .take_while(|dir| *dir != common_dir)
        {
            if exists(directory)? {
                writable(directory, true)?;
            }
        }
    }
    Ok(())
}

fn records(bytes: &[u8]) -> AcsResult<impl Iterator<Item = &[u8]>> {
    if !bytes.is_empty() && !bytes.ends_with(b"\0") {
        return Err(environment(
            "Git returned an incomplete NUL-delimited path record.",
        ));
    }
    Ok(bytes
        .split_inclusive(|byte| *byte == 0)
        .map(|record| &record[..record.len() - 1]))
}

fn inspect_paths(cwd: &Path, owned: &Path) -> AcsResult<Inspection> {
    let entries = git(cwd, &["ls-files", "-v", "-z"])?;
    for entry in records(&entries)? {
        if entry.len() < 3 || entry[1] != b' ' {
            return Err(environment("Git returned an invalid index entry."));
        }
        if entry[0] == b'S' || entry[0].is_ascii_lowercase() {
            return Err(deny(
                "The index hides paths via skip-worktree or assume-unchanged. Review index flags.",
            ));
        }
    }
    // Disabling rename detection yields both sides as separate paths even when
    // Git would identify an edit as a rename or a copy.
    let changes = git(
        cwd,
        &[
            "status",
            "--porcelain=v1",
            "-z",
            "--no-renames",
            "--untracked-files=all",
            "--ignore-submodules=none",
        ],
    )?;
    let mut state = Inspection {
        staged: BTreeSet::new(),
        unstaged: BTreeSet::new(),
    };
    for row in records(&changes)? {
        if row.len() < 4
            || row[2] != b' '
            || !row[..2].iter().all(|code| b" MADTUC?!".contains(code))
        {
            return Err(environment(
                "Git returned an unexpected worktree status record.",
            ));
        }
        if row[..2].contains(&b'U') || matches!(&row[..2], b"AA" | b"DD") {
            return Err(deny("The worktree contains unresolved index conflicts."));
        }
        let untracked = &row[..2] == b"??";
        let path = if untracked {
            row[3..].strip_suffix(b"/").unwrap_or(&row[3..])
        } else {
            &row[3..]
        };
        let path = check_path(cwd, owned, path)?;
        if !untracked && row[0] != b' ' {
            state.staged.insert(path.clone());
        }
        if row[1] != b' ' {
            state.unstaged.insert(path);
        }
    }
    Ok(state)
}

fn check_path(cwd: &Path, owned: &Path, bytes: &[u8]) -> AcsResult<PathBuf> {
    let path = Path::new(OsStr::from_bytes(bytes));
    if !normal_relative(path) || !path.starts_with(owned) || path == owned {
        return Err(deny("A changed path falls outside the assigned directory. Preserve it and review the full Git diff."));
    }
    let mut current = cwd.to_path_buf();
    for component in path.components() {
        current.push(component);
        match metadata(&current)? {
            Some(entry) if entry.file_type().is_symlink() => {
                return Err(deny("A changed path traverses a symbolic link. Review it outside automatic integration."));
            }
            Some(entry) if !entry.is_dir() => break,
            None => break,
            _ => {}
        }
    }
    Ok(path.to_path_buf())
}

#[cfg(test)]
mod tests;
