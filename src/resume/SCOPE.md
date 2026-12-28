# 04-resume · Persistent alarm and exact resume

## Assignment
Branch `p1/04-resume` → `int/core`. Own only `src/resume/`. Keep changes local to this module. One stock Codex session. No generated credentials or private receipts in Git.

## Objective
Persist the exact thread binding and confirmed provider reset timestamp before pausing. Arrange one durable wake event and deduplicate wakeups. At wake verify account, current access, task status and worktree. Reattach to a running thread or resume the exact inactive one. Reopen only the user’s system default terminal for an armed task. Never install terminals. Allow disabling automatic recovery and system wake. Use system wake only when supported and authorized. Support Linux, macOS and Windows. With no eligible desktop, preserve the pending handoff.

## Interface
State machine, durable wake scheduling and terminal handoff. A user cancellation disarms. Never replay uncertain effects. No polling by model, credential changes or billing changes.

Provide a Rust module in this path. Place dependency and wiring requests in this directory for integration. Do not edit Cargo.toml, Cargo.lock, acs.nix, src/main.rs or a sibling. Reuse an existing library or supported native capability before adding code. A module not compiled by the parent is not validated as integrated.

## Acceptance
Close the client while paused, exercise a clock-controlled wake twice, recover one exact thread once. Verify cancellation and an unavailable graphical session. Distinguish simulation from live quota recovery.

Return a short receipt with files, evidence, limitations and remaining integration work. Do not claim a live result from a fixture.
