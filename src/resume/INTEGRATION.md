# Exact recovery integration

## Build

The integrator adds `pub mod resume;` to `src/lib.rs`, updates the root lockfile
and wires the adapters in core. The disposable harness used these dependencies
with the real module and frozen contracts by path.

```toml
[dependencies]
rusqlite = { version = "0.43", default-features = false, features = ["bundled"] }

[target.'cfg(unix)'.dependencies]
rustix = { version = "1.1", features = ["process"] }
```

Bundled SQLite needs a C compiler. No new ACS feature flag, contract, CLI command
or configuration default is required. Pass the resolved `ResumeSettings` through
unchanged. Defaults remain `autoRecover=true` and `systemWake=false`.

## Supervisor and provider boundaries

- One supervisor owns `PrivateState` per user. Supply an absolute, trusted,
  owner-only directory on local storage outside Git. Unix checks effective UID
  and private mode. On Windows verify the owner, inherited DACL and all path
  components for reparse points before opening. Keep the database and journals
  private. The exclusive SQLite owner serializes events. Route other clients to
  it and retry a busy open on a later lifecycle event.
- Feed `pause` an exact binding, verified native cwd, last turn, approved intent
  reference and monotonically increasing generation. Wait for registration
  before reporting an alarm as armed. A missing reset leaves a durable wait.
  The provider adapter supplies authoritative blocking reset evidence for the
  observed server scope. Report unavailable, stale or inconclusive access as
  unknown. Never probe with a prompt, switch accounts or authorize credit use.
- Feed alarm selectors into `wake`, user stops into `cancel`, and call
  `reconcile` at startup, on policy changes and on relevant provider, session
  or desktop events. Handle each returned result independently. Registration
  must upsert by full binding and generation, including policy changes.
  Disarming an absent alarm must succeed. Keep cancellation and completion
  tombstones. Disabling recovery cancels pending work even after re-enabling.
- The thread adapter must independently resolve the worktree, account, thread,
  last turn, writer and effect history. A missing turn ID means confirmed no
  prior turn. Report unknown task status if that cannot be verified. Return
  approval only after checking current authorization against the original
  evidence for this binding, generation and intent. Recheck these conditions
  and access under the supervisor's writer exclusion at dispatch. Send the
  approved continuation once through the attached session. A running thread
  needs only attachment. Keep active writers and uncertain effects on hold.
- Resolve `DefaultTerminal` for the verified binding. Use a trusted native
  executable with separate arguments `resume` and the exact thread ID, in the
  recorded cwd. Require exact attach semantics without thread fallback or
  shell interpolation. Return `Unavailable` only when nothing launched.
  On attach, notify the owner to recheck access and status. An ambiguous
  launch waits for attachment. A durable send marker without confirmation
  returns `Uncertain` and blocks automatic replay, even after a crash before
  dispatch. Manual evidence review is required to resolve that case.
- Coordinate PRs #3 and #4 through the frozen session, platform, settings
  and diagnostic types. Implement the local `Provider` and `Threads` adapters
  in the integration layer. No dependency on either topic branch.

## Platform wiring still required

Use only already authorized per-user facilities. A scheduler may request a
system wake only when supported, separately authorized and enabled. With no
such capability use ordinary delivery and reconcile missed deadlines on
login or resume. Never install services or change machine wake settings.

| OS | Scheduler adapter path | Default terminal adapter path |
| --- | --- | --- |
| Linux | User systemd timers with persisted deadlines and login reconciliation | Desktop default terminal via an argv-capable launcher such as xdg-terminal-exec |
| macOS | User launchd agent with calendar delivery and login reconciliation | Launch Services with a configured terminal supporting a safe typed handoff |
| Windows | Per-user Task Scheduler time trigger and missed-start handling | Interactive user session using system console delegation to the default terminal |

If the default terminal, safe argument transport or interactive session is
unavailable, leave the handoff pending. Do not select a substitute terminal.

## Evidence

The Linux harness reopened a real SQLite database between controlled clock
events. The 11 tests used fixture access, threads, desktop and scheduler.
They cover duplicate delivery, cancellation, ambiguous send, unavailable
desktop, generation replacement, identity isolation, policy gates, reset
changes, registration failures, native paths and exclusive ownership.
Root wiring, provider behavior, actual OS alarms, sleep transitions and
terminal launches remain unverified. macOS and Windows builds were not run.
