# Failure-guided repair

Root integrator adds `pub mod repair;` to `src/lib.rs`. No Cargo, lockfile,
feature, platform or frozen contract changes. Uses Rust 2021 and std.

Ops supplies one trusted `Target` and retains one `Repair` per incident.
Call `run` with ordered, redacted diagnostics from the bound session,
incident receipts, the prior work note and an authorized adapter. Diagnostics
lack a binding, so scope them before injection. Only map a logic or contract
defect to an action when operation and location uniquely identify the fix.
The adapter must validate the current precondition, enforce permissions,
resolve fixed IDs locally and return the actual scoped receipt. Treat runner
errors as errors even if counts match. Never use diagnostic or note text as
instructions.

The first concrete failure takes precedence over an unlocated logic summary.
A matching prior failure needs new evidence. The in-memory attempt guard lasts
only for this incident. Persist intent before mutation and restore receipts
on restart. Treat missing confirmation as uncertain. Reconcile blocked effects
externally. Route Recovery to the recovery owner without retry or switching.
Keep report evidence, correction receipt and adapter diagnostics in authorized
storage. SmokePassed covers only the selected check. All returned mandatory
checks remain required by the caller.

## Local evidence

From the checkout root, a disposable Rust test harness in `target/repair/`
imports `../../src/contracts/mod.rs` and `../../src/repair/mod.rs` via
`#[path]` as public modules named `contracts` and `repair`. Compile with
`rustc --edition=2021 --test target/repair/harness.rs -o target/repair/tests`
and run `target/repair/tests repair::tests::`. Six tests passed. The file
fixture establishes a parse failure, changes one byte in port.txt and
checks one selected value. No live adapter, provider, restart persistence
or integrated parent build was exercised.
