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

## Bootstrap and first wave

Use one fresh Stock invocation per branch from its own worktree. Record the exact thread ID once it exists. An unopened session has no thread ID. Never use a global last-thread selector for a handoff. A verified launcher may pass an absolute worktree using `-C`. Worktree ownership is a collaboration rule. Git refs, objects and stash remain shared, so avoid stash, cross-branch edits and repository-wide cleanup during the wave.

The Phase 0 integrator commits from `int/phase0-bootstrap`. Fast-forward only verified clean development branches that still point to the common base. Keep untouched branches at the common foundation until their orders begin. Topic branches go to their assigned integration branch, then dev, then owner-reviewed main. Use ordinary fast-forward publication and verify the remote after synchronization.

Cargo's default `target/` is isolated per workspace. Unset any global target override or set `CARGO_TARGET_DIR` to the active checkout's own target directory. Keep Cargo's dependency cache shared. Use the installed toolchain and linker. During development build and run `acs` from Cargo's local output.

| Session | Branch | Writable paths | Frozen dependencies and acceptance |
|---|---|---|---|
| A | p1/01-config | src/config/ | Consume `contracts::config`. Stage package, lockfile, root wiring and Nix changes as proposals here for the integrator. Verify embedded defaults with no Nix, Nix export parity and rejection of invalid configuration. |
| B | p1/02-server | src/server/ | Consume `contracts::{server,session,platform,event,error}` and native app-server protocol. Use settings supplied at the boundary. Verify four same-scope clients, isolation of another identity and independent detach. |
| C | p1/05-window | src/window/ | Consume `contracts::{config,memory,session,error}` via injected notes and diagnostics. Verify minimal reads for self-contained work, scoped reads for implementation and one relevant expansion on failure. |
| D | p1/08-repair | src/repair/ | Consume `contracts::{error,event,memory,session}` and injected execution evidence. Verify one localized correction, one focused check, escalation of repeated failures and no replay of uncertain effects. |

Each module can work against the frozen public interfaces before the real adapters arrive. Use its own module directory for implementation, focused evidence and dependency proposals. Keep Cargo.toml, Cargo.lock, acs.nix, src/lib.rs, src/main.rs and src/contracts/ under the integrator's exclusive ownership. Coordinate any contract change with affected consumers before integration.
