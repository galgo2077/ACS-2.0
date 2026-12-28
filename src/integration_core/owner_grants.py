"""Private Linux owner console for a fresh two-worktree memory-only run."""
import argparse
import contextlib
import fcntl
import getpass
import json
import os
from pathlib import Path
import stat
import sys
import tempfile
import time


def require(condition):
    if not condition:
        raise ValueError("owner precondition failed")


def private_dir(path):
    require(path.resolve(strict=True) == path)
    info = path.stat()
    require(info.st_uid == os.geteuid() and info.st_mode == stat.S_IFDIR | 0o700)


def private_input(path):
    private_dir(path.parent)
    with os.fdopen(os.open(path, os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK)) as f:
        m = os.fstat(f.fileno())
        require(m.st_mode == stat.S_IFREG | 0o600 and m.st_uid == os.geteuid()
                and m.st_nlink == 1 and m.st_size <= 65536)
        return json.load(f)


def publish(path, value):
    with tempfile.NamedTemporaryFile(dir=path.parent, mode="w") as temp:
        json.dump(value, temp)
        temp.flush()
        require(temp.tell() <= 65536)
        os.fsync(temp.fileno())
        os.link(temp.name, path)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("action", choices=["preview", "activate", "revoke"])
    parser.add_argument("run", type=Path)
    parser.add_argument("--home", type=Path)
    parser.add_argument("--trees", type=Path)
    parser.add_argument("--binding", choices=["a", "b", "both"], default="both")
    args = parser.parse_args()
    run = args.run
    private_dir(run.parent)
    if args.action == "revoke":
        private_dir(run)
        enrollment = private_input(run / "enrollment.json")
        names = [r["name"] for r in enrollment["routes"]]
        require(names == ["a", "b"])
        if args.binding != "both":
            names = [args.binding]
        with contextlib.ExitStack() as locks:
            for name in names:
                fd = os.open(run / (name + ".lock"), os.O_RDONLY | os.O_NOFOLLOW)
                lock = locks.enter_context(os.fdopen(fd))
                fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
            for name in names:
                path = run / (name + ".json")
                if path.exists():
                    g = private_input(path)
                    route = next(r for r in enrollment["routes"] if r["name"] == name)
                    require(all(g[k] == enrollment[k] for k in
                                ("user","account","profile","native_user_id","home","expires_unix"))
                            and all(g[k] == route[k] for k in ("project","worktree","cwd")))
                    path.unlink()
        return
    require(args.home and args.trees and not os.path.lexists(run))
    private_dir(args.home)
    require(not run.is_relative_to(args.home))
    routes = []
    for name in ("a", "b"):
        cwd = args.trees / name
        private_dir(cwd)
        routes.append(dict(name=name, cwd=str(cwd), worktree=name, project="wave46"))
    print("Memory only. One new thread per binding. No turns. Common 30-minute expiry.")
    for r in routes:
        print(r["name"], r["cwd"])
    if args.action == "preview":
        return
    require(sys.stdin.isatty() and sys.stdout.isatty())
    print("Use an independently verified registration and complete approved config object.")
    identity = {k: getpass.getpass(k + ": ").strip() for k in
                ("user", "account", "profile", "native_user_id")}
    require(all(identity.values()))
    config = private_input(Path(getpass.getpass("Private approved config object path: ")))
    require(isinstance(config, dict) and config.get("cli_auth_credentials_store") == "file")
    require(input("After R review and N readiness, type AUTHORIZE BOTH: ") == "AUTHORIZE BOTH")
    require(all(c.isascii() and (c.isalnum() or c in "_-") for c in identity["account"]))
    identity.update(home=str(args.home), expires_unix=int(time.time()) + 1800)
    run.mkdir(mode=0o700)  # Exclusive reservation. Enrollment publishes last.
    for r in routes:
        publish(run / (r["name"] + ".lock"), {})
        publish(run / (r["name"] + ".json"), dict(identity, project=r["project"],
                worktree=r["worktree"], cwd=r["cwd"], threads=[]))
    publish(run / "enrollment.json", dict(identity, routes=routes, config=config))


if __name__ == "__main__":
    try:
        main()
    except (EOFError, OSError, ValueError, KeyError, TypeError):
        sys.exit("Owner operation incomplete. Inspect the private run directory.")
