# On-demand monitor integration

Register `observe` in the root module graph and dispatch `acs monitor` to
`observe::run(&mut source)` from the CLI. Keep the entry point in a separate
foreground process from the supervisor. The command requires an interactive
stdin and stdout. Up and Down select a session, Enter or Right opens its
single-agent detail, arrows and Page Up/Down scroll, Esc or Left goes back and
q or Ctrl-C quits. Wide terminals show both panels. Narrow terminals switch
between them. The monitor refreshes once per second while open and restores raw
mode, alternate screen and cursor visibility on exit, including returned errors.

## Read-only source and attribution

Supply a bounded, authorized `SnapshotSource` built from existing redacted
native receipts and session state. The frozen contracts define event payloads,
session bindings and an event sink. Production read IPC and its authentication,
snapshot bounds and error/timeout handling still need agreement with the
supervisor integrator. The source must use read-only access for the effective OS
user and authorized session scopes. The monitor has no IPC protocol, native
session database reader, caller authentication, or fallback to live logs.

Return one session entry per exact `SessionBinding`. Attached clients are
separate from sessions. The single agent for a session maps to its exact thread.
Group unbound operation and diagnostic events by binding at the source. Supply
only status labels and already-redacted diagnostic messages. The monitor strips
terminal controls and renders sanitized labels with bounded lengths. It omits
account identifiers, diagnostic paths and evidence references. Keep prompts,
arguments, environment variables and credentials out of the snapshot.

Use stable nonempty event IDs within each binding and stable action IDs within
the current window. Mark inherited events at the source. Include a receipt for
each command, test or other action in a complete observation window, with
typed classification from native evidence. Count a test launched via shell once
as a test. Use explicit zero token fields for actions known to consume zero and
missing fields for unknown usage. Derive per-action counters from native deltas
once at the source when native values are cumulative. When the action window is
incomplete, its aggregate counters are unknown. An inconsistent cached value
makes cached and fresh unknown, while a consistent input and output can still
give a total. Wall time is the adapter's elapsed observation window. It can
include overlapping actions and must not be computed by adding action times.

Source errors end the monitor with an error category. Use field-level unknowns
for missing or unavailable observations. An exited session may stay visible in
a snapshot if the source has retained authorized terminal state. Source calls
run inline. The monitor owns no background poller, model calls, or telemetry
database.

## Process accounting

Supply one process inventory covering the compared clients, shared server,
helpers and cache services. Session attribution and discovery of authorized
descendants remain adapter work. Linux `observe::process` samples only supplied
PIDs with matching start ticks in the current PID namespace and deduplicates
identities. Revalidate inventory membership at each read. A missing or raced
inventory is unknown. CPU needs two samples with the same identities and
monotonic user plus system tick counters. It is expressed as percent of one
logical CPU. Summed per-process RSS can include shared pages multiple times.
This sampler does not observe processes that start and exit between samples,
and its current-process CPU delta excludes those intervals. The monitor's own
process cost can be measured separately.

macOS and Windows need native counter and inventory adapters. Until then pass
unknown process metrics there. Verify raw mode, resize and key behavior on each
target backend. The root build should resolve target-specific features in its
own lockfile and Nix build.

## Cargo and focused verification

Use the upstream releases as-is. The isolated Linux build used Rust 1.100.1.
Ratatui 0.30.2 requires Rust 1.88 or later directly. Check the integrated
dependency graph's MSRV separately.

```toml
[dependencies]
crossterm = "0.29"
ratatui = { version = "0.30.2", default-features = false, features = ["crossterm_0_29", "unstable-rendered-line-info"] }

[target.'cfg(target_os = "linux")'.dependencies]
rustix = { version = "1.1", features = ["param"] }
```

For a disposable harness, use those dependencies in the manifest of a Rust 2021
library under `target/observe-harness/`. Its `src/lib.rs` contains:

```rust
#[path = "../../../src/contracts/mod.rs"]
pub mod contracts;
#[path = "../../../src/observe/mod.rs"]
pub mod observe;
```

```sh
CARGO_TARGET_DIR="$PWD/target/observe-build" cargo test --offline \
  --manifest-path target/observe-harness/Cargo.toml --lib -- --nocapture
```

The fixture injects the same redacted workload as deliveries from 1, 2 and 4
simulated clients. It compares current-action counters, checks duplicates and
inherited history, exercises unknown inputs, renders wide and narrow layouts
on Ratatui's test backend and verifies the foreground sampling loop ends on
quit and errors. Linux process reads use the harness's own PID with duplicate
inventory entries. Fixture results describe the monitor and its accounting.
Live IPC, native process-tree coverage and multi-client latency or cost remain
integration measurements.

An isolated Linux PTY also exercised the real Crossterm entry point with no
sessions and the fixture's own PID. Normal quit and a source error on the second
read restored termios, exited the alternate screen and showed the cursor. Each
run took two snapshots. The debug monitor process used 8.41 ms CPU and
7,412 KiB peak RSS over 1.330 s on quit, and 7.70 ms CPU and 7,424 KiB peak RSS
over 1.046 s on source error. These single-run figures include process startup
and TUI rendering.
