# Acceptance

## Phase 0

- Match the GitHub repository, SHA-256 development baseline, supplied ZIP digests and bundle ref map.
- Verify distinct clean worktrees, branch heads and upstreams. Advance only branches at the reviewed base by fast-forward. Keep main on its existing head.
- Run `cargo metadata --locked --offline --no-deps --format-version 1`, `cargo fmt --all -- --check` and a locked offline build. Confirm Cargo, rustc, rustfmt and Clippy availability.
- Check that the shared contracts compile and the four writable module paths do not overlap. Verify independent Cargo targets and a fresh Stock command for each directory without opening a thread.
- Verify the existing ACS F10 and native Codex entry points. Phase 0 excludes runtime tests, benchmarks, installation, release promotion and deployment.

## Phase 1

| Area | Evidence for acceptance |
|---|---|
| Configuration and CLI | Cargo package, embedded defaults and working native commands on Linux, macOS and Windows without Nix. Verify an invalid override and Nix export parity. |
| Supervisor and accounts | One, two and four independent clients. Compatible clients reuse a server, a different account is isolated, and one client closes cleanly. |
| Recovery | Verified reset, durable alarm, restored access and exact thread continuation after client exit. Verify cancellation, missing desktop and uncertain side effects. Distinguish simulated and provider evidence. |
| Memory | Share an authorized decision and deny cross-account, cross-project and private-note canaries. Keep private notes available during backend failure. |
| Context and repair | A self-contained request triggers no optional reads. A failure triggers one relevant expansion, correction and focused check. |
| Tools | Route an installed capability directly. Validate and register one real acquired capability and reject an invalid candidate without privilege changes. |
| Git and updates | Review isolated topic deltas, check tested integration and verify rollback before release. |
| Monitor | Reuse native counters, deduplicate events and stop monitor-only work when closed. Label unavailable data. |
| Resource comparison | Pair equivalent workloads with matching Codex model, effort and permissions. Record fresh and cached input, output, attempts, time, CPU and process-tree memory. Report measurements and limits. |
