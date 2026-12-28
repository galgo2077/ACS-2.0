# Phase 1 · independent development sessions

One working tree per branch. One stock Codex thread per task. Multiple development sessions are independent. The runtime being built runs a single agent per session. No agent spawning or takeover of a live installation in this phase.

| Task | Exclusive path | Review target | Scope |
|---|---|---|---|
| p1/01-config | src/config/ | int/core | Portable configuration |
| p1/02-server | src/server/ | int/core | Session supervisor |
| p1/03-switch | src/accounts/ | int/core | Account selection |
| p1/04-resume | src/resume/ | int/core | Persistent alarm and exact resume |
| p1/05-window | src/window/ | int/context | Progressive context |
| p1/06-memory | src/memory/ | int/context | Shared memory and private notes |
| p1/07-tools | src/tools/ | int/context | CLI and MCP discovery |
| p1/08-repair | src/repair/ | int/ops | Failure-guided repair |
| p1/09-git | src/vcs/ | int/ops | Worktree isolation |
| p1/10-observe | src/observe/ | int/ops | Operational evidence |

## Integration contract

1. Start from the common scaffold. A topic only owns its directory. No other branch touches it while the topic is open. Do not use a worktree as a security sandbox. Use a separate isolated environment for untrusted source.
2. Each integration owner reviews the topic changes. Merge into the matching integration branch after checking path ownership and a focused diagnostic. Keep aggregate wiring under that group’s own directory (src/integration_core/, src/integration_context/ or src/integration_ops/).
3. A single dev integrator owns the root files, lockfile, declared dependency union and root module graph. For the first feature integration use core, then context, then ops. Any new root interface must be agreed with its consumers before merge. Run affected checks against the integrated code.
4. Keep main stable. Submit a release PR only after explicit owner approval. No tags or registry publication at scaffold time.

The name in Cargo.toml is provisional. Never install the scaffold over an existing launcher. A release must provide embedded defaults, a supported Codex runtime and an interactive authentication path without exposing private credentials.
