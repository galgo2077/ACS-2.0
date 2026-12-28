use super::*;
use std::{os::unix::fs::PermissionsExt, time::SystemTime};

struct Fixture {
    root: PathBuf,
    primary: PathBuf,
    topic: PathBuf,
    base: String,
}

impl Fixture {
    fn new(label: &str) -> Self {
        let source = Path::new(env!("CARGO_MANIFEST_DIR")).join(file!());
        let source = source.canonicalize().unwrap();
        let target = source.ancestors().nth(3).unwrap().join("target");
        let nonce = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap();
        let root = target.join(format!(
            "vcs-fixture-{label}-{}-{}",
            std::process::id(),
            nonce.as_nanos()
        ));
        fs::create_dir(&root).unwrap();
        let primary = root.join("primary");
        let topic = root.join("topic");
        native(
            &root,
            &[
                "init".as_ref(),
                "--template=".as_ref(),
                "--initial-branch=int/ops".as_ref(),
                primary.as_os_str(),
            ],
        );
        native_str(&primary, &["config", "user.name", "ACS Git fixture"]);
        native_str(
            &primary,
            &["config", "user.email", "fixture@example.invalid"],
        );
        native_str(&primary, &["config", "commit.gpgSign", "false"]);
        fs::create_dir_all(primary.join("src/vcs")).unwrap();
        fs::create_dir(primary.join("src/vcs-other")).unwrap();
        fs::write(primary.join("src/vcs/owned"), "owned before\n").unwrap();
        fs::write(primary.join("src/vcs-other/peer"), "peer before\n").unwrap();
        native_str(&primary, &["add", "--", "src"]);
        native_str(&primary, &["commit", "-m", "base"]);
        let base = String::from_utf8(read(&primary, &["rev-parse", "HEAD"]).unwrap()).unwrap();
        native_str(
            &primary,
            &["remote", "add", "origin", "https://example.invalid/acs.git"],
        );
        native_str(
            &primary,
            &["update-ref", "refs/remotes/origin/p1/09-git", &base],
        );
        native_str(
            &primary,
            &["update-ref", "refs/remotes/origin/int/ops", &base],
        );
        native(
            &primary,
            &[
                "worktree".as_ref(),
                "add".as_ref(),
                "--relative-paths".as_ref(),
                "-b".as_ref(),
                "p1/09-git".as_ref(),
                topic.as_os_str(),
                base.as_ref(),
            ],
        );
        native_str(&topic, &["branch", "--set-upstream-to=origin/p1/09-git"]);
        Self {
            root,
            primary,
            topic,
            base,
        }
    }

    fn assignment(&self) -> Assignment {
        Assignment {
            worktree: self.topic.clone(),
            common_dir: self.primary.join(".git"),
            topic: "p1/09-git".into(),
            pr_base: "int/ops".into(),
            fetch_url: "https://example.invalid/acs.git".into(),
            push_url: "https://example.invalid/acs.git".into(),
            frozen_base: self.base.clone(),
            starting_tip: self.base.clone(),
            upstream_tip: self.base.clone(),
            integration_tip: self.base.clone(),
            owned_directory: "src/vcs".into(),
        }
    }

    fn begin(&self) -> Preflight {
        Preflight::begin(&self.topic, self.assignment()).unwrap()
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.root).unwrap();
    }
}

fn native(cwd: &Path, args: &[&OsStr]) {
    let output = Command::new("git")
        .current_dir(cwd)
        .args(args)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{:?}: {}",
        args,
        String::from_utf8_lossy(&output.stderr)
    );
}

fn native_str(cwd: &Path, args: &[&str]) {
    native(cwd, &args.iter().map(OsStr::new).collect::<Vec<_>>());
}

#[test]
fn owned_change_can_be_staged_committed_and_reviewed() {
    let fixture = Fixture::new("allowed");
    fs::write(fixture.primary.join("src/vcs-other/peer"), "peer work\n").unwrap();
    let guard = fixture.begin();
    let path = PathBuf::from(OsString::from_vec(b"src/vcs/new\n\xff".to_vec()));
    fs::write(fixture.topic.join(&path), "new file\n").unwrap();
    let owned = guard.before_stage(&fixture.topic).unwrap().unstaged;
    assert_eq!(owned, BTreeSet::from([path.clone()]));
    native(
        &fixture.topic,
        &["add".as_ref(), "--".as_ref(), path.as_os_str()],
    );
    assert!(guard.before_stage(&fixture.topic).is_err());
    assert!(guard
        .before_commit(&fixture.topic, &BTreeSet::new())
        .is_err());
    guard.before_commit(&fixture.topic, &owned).unwrap();
    native_str(&fixture.topic, &["commit", "-m", "change an owned path"]);
    let tip = String::from_utf8(read(&fixture.topic, &["rev-parse", "HEAD"]).unwrap()).unwrap();
    assert!(guard
        .before_integration(&fixture.topic, &tip, "dev", &fixture.base, &fixture.base)
        .is_err());
    guard
        .before_publish(
            &fixture.topic,
            &tip,
            "int/ops",
            &fixture.base,
            &fixture.base,
        )
        .unwrap();
    assert!(guard
        .before_integration(
            &fixture.topic,
            &tip,
            "int/ops",
            &fixture.base,
            &fixture.base
        )
        .is_err());
    native_str(
        &fixture.topic,
        &["update-ref", "refs/remotes/origin/p1/09-git", &tip],
    );
    guard
        .before_integration(&fixture.topic, &tip, "int/ops", &tip, &fixture.base)
        .unwrap();
    assert_eq!(
        fs::read(fixture.primary.join("src/vcs-other/peer")).unwrap(),
        b"peer work\n"
    );
}

#[test]
fn rejects_wrong_checkout_and_detached_head() {
    let fixture = Fixture::new("checkout");
    let guard = fixture.begin();
    assert!(guard
        .before_stage(&fixture.primary)
        .unwrap_err()
        .message
        .contains("exact assigned"));
    native_str(&fixture.topic, &["checkout", "--detach"]);
    assert!(guard
        .before_stage(&fixture.topic)
        .unwrap_err()
        .message
        .contains("detached"));
}

#[test]
fn rejects_out_of_scope_index_entries_and_preserves_peer_work() {
    let fixture = Fixture::new("rename");
    let guard = fixture.begin();
    let peer = "src/vcs-other/peer";
    let destination = "src/vcs/moved";
    native_str(&fixture.topic, &["mv", peer, destination]);
    fs::write(fixture.topic.join(peer), "unrelated edit\n").unwrap();
    let metadata = fs::read(&guard.layout.index).unwrap();
    assert!(guard
        .before_commit(&fixture.topic, &BTreeSet::from([destination.into()]))
        .unwrap_err()
        .message
        .contains("outside"));
    assert_eq!(fs::read(&guard.layout.index).unwrap(), metadata);
    assert_eq!(
        fs::read(fixture.topic.join(peer)).unwrap(),
        b"unrelated edit\n"
    );
    assert_eq!(
        fs::read(fixture.topic.join(destination)).unwrap(),
        b"peer before\n"
    );

    native_str(
        &fixture.topic,
        &["commit", "-m", "introduce cross-boundary rename"],
    );
    fs::remove_file(fixture.topic.join(peer)).unwrap();
    native_str(&fixture.topic, &["mv", destination, peer]);
    fs::write(fixture.topic.join(peer), "peer before\n").unwrap();
    native_str(&fixture.topic, &["commit", "-m", "put the peer path back"]);
    let tip = String::from_utf8(read(&fixture.topic, &["rev-parse", "HEAD"]).unwrap()).unwrap();
    assert!(guard
        .before_publish(
            &fixture.topic,
            &tip,
            "int/ops",
            &fixture.base,
            &fixture.base
        )
        .unwrap_err()
        .message
        .contains("outside"));
}

#[test]
fn rejects_fixture_lock_and_read_only_metadata() {
    let fixture = Fixture::new("metadata");
    let guard = fixture.begin();
    let lock = guard.layout.git_dir.join("index.lock");
    fs::write(&lock, "other writer\n").unwrap();
    assert!(guard
        .before_stage(&fixture.topic)
        .unwrap_err()
        .message
        .contains("lock"));
    assert_eq!(fs::read(&lock).unwrap(), b"other writer\n");
    fs::remove_file(lock).unwrap();

    let dir = &guard.layout.git_dir;
    let permissions = fs::metadata(dir).unwrap().permissions();
    fs::set_permissions(dir, fs::Permissions::from_mode(0o555)).unwrap();
    let result = guard.before_stage(&fixture.topic);
    fs::set_permissions(dir, permissions).unwrap();
    assert!(result.unwrap_err().message.contains("read-only"));
}

#[test]
fn rejects_dirty_start_remote_drift_and_symlink_escape() {
    let fixture = Fixture::new("drift");
    fs::write(fixture.topic.join("src/vcs/owned"), "early edit\n").unwrap();
    assert!(matches!(
        Preflight::begin(&fixture.topic, fixture.assignment()),
        Err(error) if error.message.contains("clean")
    ));
    native_str(&fixture.topic, &["restore", "--", "src/vcs/owned"]);
    let guard = fixture.begin();
    let owned = fixture.topic.join("src/vcs");
    std::os::unix::fs::symlink(&fixture.primary, owned.join("escape")).unwrap();
    assert!(guard
        .before_stage(&fixture.topic)
        .unwrap_err()
        .message
        .contains("symbolic link"));
    fs::remove_file(owned.join("escape")).unwrap();
    native_str(
        &fixture.topic,
        &[
            "remote",
            "set-url",
            "origin",
            "https://example.invalid/other.git",
        ],
    );
    assert!(guard
        .before_stage(&fixture.topic)
        .unwrap_err()
        .message
        .contains("Origin"));
}
