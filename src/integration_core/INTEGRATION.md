# Core handoff to dev

Expose config, accounts, server, resume and integration_core from the crate root.
Use serde 1 with derive, serde_json 1, and rusqlite 0.43 with bundled SQLite
and default features disabled. Unix also needs rustix 1 with process,
tempfile 3.27 and tungstenite 0.30. Each topic's INTEGRATION.md records its
build and platform requirements. No new root feature is required.

Call integration_core::defaults() at startup. For an explicitly selected
override, apply_override(&mut accepted, bytes) validates before replacement.
Both return serde_json errors. Use the accepted resume settings on every
reconciliation.

## Unix lifecycle

Construct AccountResolver from a private canonical directory, effective UID,
owner registrations and a read-only AccountAuthority. The authority must
verify current grant, credential isolation, account, effective profile and
expiry, including for existing native servers. A registration alone grants
nothing. Keep the resolver and Core for the user's coordinator lifetime.

Core::open(resolver, owner, user, runtime, binary) claims the private runtime.
Owner implements EventSink, authorize(scope, cwd, existing_thread) and
work(server_scope). Authorize the exact durable binding at every existing-thread
admission. Include pending recovery, external subscribers and queued operations
in work. Return a diagnostic when inventory is unknown. Serialize policy
transitions with admissions. Callbacks must never reenter the coordinator.

Core::launch(alias, project, worktree, invocation) selects the authorized scope
and starts the native supervisor on demand. Session::binding() returns the
exact native thread. Session::invocation() preserves the OS arguments and cwd
for the owner. Launch creates a native thread, and CLI argument execution
requires a verified native client adapter. Core::resume(binding, invocation)
attaches only the specified thread. Session::lookup() checks the current
account and binding authorization before a live native thread/read. Route a
verified binding to context and operations only after successful lookup.

For example, given an authorized Core and owner inputs:

```rust,ignore
let session = core.launch(alias, project, worktree, invocation)?;
let binding = session.binding().clone();
let responsive = session.lookup()?;
session.detach()?;
let reaped = core.shutdown_idle(&binding.scope.server)?;
```

Session::detach consumes one writer. Dropping the session also releases that
writer. Core::shutdown_idle returns true only after a successful reap. A false
result requires another idle transition. Publish the owner's redacted EventSink
events. All operations return AcsResult except read-only field accessors. An
uncertain native attach requires reconciliation before retry. The lifecycle
exports require Unix. Other targets need a verified private transport.

## Recovery and remaining adapters

PrivateState::open takes a trusted absolute private directory. Construct the
re-exported resume::Coordinator with the store, clock, provider, threads,
scheduler, system-wake authorization, default-terminal resolver and current
resume settings. Call pause(Pause), wake(&binding, generation),
cancel(&binding, generation) and reconcile() on the corresponding owner events.
Keep per-binding reconcile errors. Persist the exact binding and evidence before
reporting success. The topic handoff documents outcomes and ambiguity handling.

Production account verification, durable project grants, provider reset evidence,
writer-atomic continuation, default-terminal attachment, scheduler and global work
inventory still require trusted adapters. Native Client exposes responsive reads
and attach/detach but no writer-atomic dispatch API.

Linux Stock 0.171.0 accepted thread/read on a detached zero-turn thread, then
rejected thread/resume with matched RPC ID 3 and code -32600 because the thread
had no rollout. Keep this as a negative check. Server repair PR #14 targets
int/core and requires independent review.

With one completed disposable turn, Core::resume recovered the original binding,
cwd and previous user and assistant items. A concurrent writer was refused and
a peer remained responsive. A private harness supplied the turn on the native
connection and counted one loopback provider request. The account authority and
project policy were fixtures. This check covers live native reattachment only.

N must leave monitor admission pending until the owner supplies an authorized
disposable binding, current account/profile grant and a supported read-only
authority. Reauthorize the full binding and cwd, verify native lookup, then
pass that exact binding to the monitor. Keep automatic continuation pending
until writer-atomic dispatch, provider reset evidence, and owner lifecycle
adapters have been verified. Never replay an uncertain effect.

## Disposable account admission on Unix

Use one `Arc<authority::GrantAuthority<_>>` per registered disposable home.
Supply it to the account resolver and to `authority::GrantOwner`, wrapping
the coordinator's existing binding and work inventory. Keep the grant and
its private parent outside the native home under stable trusted ancestors.
Write grants by atomic replacement. Serialize renewal and revocation with
admissions. A removed or expired grant denies the next admission or lookup.

The JSON grant contains strings `user`, `account`, `profile`, `native_user_id`,
`home`, `project`, `worktree`, and `cwd`, a `threads` array of exact permitted
native IDs, and an integer `expires_unix` in UTC seconds. The owner provisions
these values independently. Both paths are absolute and canonical.

`StockAccountReader` requests `account/read` with refresh disabled on a fresh
initialized connection. The coordinator's `AttestedConnection` provider must
pin that connection to the intended process and home, verify file credential
storage and effective profile, and return it without reentering Hub. Admission
requires a matching ChatGPT user ID. Stock's account response alone cannot
verify a project, effective profile or existing server.
On Linux, create a default `SupervisorConnection` and pass a clone to
`GrantAuthority::new`. After Core::open, call Core::provision_account with
the same provider, registered scope, isolated canonical home and complete
independently approved Stock config/read config object for that profile.
The coordinator starts a metadata-only supervisor before admitting any thread.
Provision before exposing the coordinator to clients. Stock is launched with
file credentials forced on its command line. On each checkout the adapter
compares effective settings and connects to the pinned child through its
private Unix endpoint. A reaped child requires fresh provisioning with a new
provider and coordinator. Keep effective configuration private.

For concurrent disposable bindings, the trusted Linux root caller invokes
`integration_core::authority::open_scoped(directory, inventory, runtime, binary)`
once. Supply the owner-enrolled directory and existing owner inventory. Keep
the returned Core and both Session handles in the same coordinator. Use the
enrolled account alias, project, worktree and canonical cwd with Core::launch.
The owner console reserves a new run directory and publishes enrollment last.
Activation delegates adding exactly the first confirmed new binding per route.
All cooperating admissions and revocations use the persistent per-route locks.
The account check uses the independent enrollment and pinned supervisor. A
revoked route cannot borrow a peer record. Keep the released writer detached
only when native continuity is known. Otherwise transfer exclusive use of the
existing Session inside the same coordinator. Stop on ambiguity. On failure or
expiry, stop admissions, revoke the run's grants, detach owned writers and call
Core::shutdown_idle with the enrolled server scope. A false result means the
server is still held or busy. Keep custody until its inventory is resolved.

On open_scoped failure the root owner must retain ScopedOpenError. Call
retire() on that same error. Only Ok(true) releases custody. Ok(false) or
an inventory error requires holding the process and error across bounded
retry attempts until the owner confirms retirement. Keep admissions closed.
