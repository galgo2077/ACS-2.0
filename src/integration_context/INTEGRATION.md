# Context integration for the development candidate

**Hold acceptance.** Authenticated writes work against unmodified mcp-memory
v5.2.1. Its search_nodes returns a JSON array of Entity. The pinned memory
adapter expects an object with an entities field. Every nonempty decision
query against this release returns a Contract diagnostic. The memory owner
must decode the search result separately from read_graph and open_nodes,
retain per-node scope checks, and add a real two-session recall regression.
Avoid retrying writes to compensate for a failed read.

## Broker interface

Export window, memory, tools and integration_context at the crate root. Use
the topic dependency union documented in the three sibling INTEGRATION.md
files. Promote tempfile 3.27 to a normal Linux x86-64 dependency for staging.
The worker also uses nix 0.31's libc re-export. No new feature flags.

ProjectContext::open(server, project_id, authority, notes, config) takes
authenticated server identity, the authorized project, a live MemoryAuthority,
owner-only PrivateNotes, and optionally ServiceConfig. Retain a single Arc
per user/account/profile/project. Supply distinct, persistent private state,
a distinct strong token, CA, port and graph per route. The broker provisions
a trusted absolute upstream executable, an exclusive directory with trusted
ancestors, files token, cert.pem and key.pem, and the matching loopback CA.
Keep secrets and writable state inaccessible to sessions. Never accept these
paths or trust material from requests. The child runs with a cleared
environment. Calls are synchronous. Attach performs no MCP I/O. A shared
read during startup can return Transport. Surface that error and preserve
private notes. If provisioning is unavailable, explicitly report degradation
and open with None for private continuity. Drop attachments and the broker's
last project reference on retirement to terminate and reap the child.

Call attach(settings, verified_native_binding) once per active binding. The
supervisor owns attachment uniqueness, revocation and detach. Reject foreign
server/profile/account/project before returning the handle. Call
take_startup_guide once, then select(request, authorized_evidence_reader) in
the normal request. Bound and redact evidence before returning it from the
reader. Example: select(Request::SelfContained, reader) makes zero optional
reads. Use Request::Failure with the evidence revision for deduplication.
save_note checks the full binding and SQLite revision. share checks live
authority and sanitizes the decision. Propagate AcsResult diagnostics. After
a shared lookup failure, a note-only request remains available.

## Capabilities

AttachedContext::resolve(resolver, capability, reusable) supplies the bound
session scope. Inject LocalTools and Policy from the live supervisor inventory
and reauthorize dispatch. Use the existing native/MCP dispatchers.
CliHubCatalog::from_snapshot requires both registries from a verified
HKUDS/CLI-Anything revision, independent approvals and an expiry. It resolves
exact package names against complete local snapshots. Missing approval,
ambiguous approval, invalid data and expiry return errors. Provision and
refresh snapshots in the platform broker. No catalog command string executes.

On Linux x86-64, LinuxWorker implements IsolatedWorker for reviewed,
self-contained executable bytes. Supply absolute trusted Bubblewrap/prlimit
paths, an owner-only staging parent and StagedProgram entries. Each entry
has an exact manifest and a deterministic argument/output probe. Resolver
separately checks live policy and its independent digest before activation
and rechecks integrity on reuse and dispatch. Each probe and invocation
gets new namespaces, a read-only program mount, a syscall allowlist and
resource limits. PrivateScratch adds a size-limited tmpfs. Other platforms
must inject an appropriate worker or pass None. An unavailable provider
bridge fails closed. Network catalog acquisition, live supervisor MCP
dispatch and authorized CLI-Anything generation remain platform adapters.
Paid generation is deferred.

## Local evidence

The 14 topic tests passed in one offline harness. A disposable real Linux
probe passed isolated validation and execution. The tamper and denial tests
used fixtures. Both real CLI-Hub registries at
34f519533bc175d2fe287ab8316b0dd99bb9cc43 were loaded. A present
unapproved entry was denied and an absent entry returned a miss.
Unmodified Apache-2.0 mcp-memory v5.2.1 at
c28d96f54f433e7fc0d9ff10b271072b8d8a2a02 was built with its lockfile
and default features disabled. Disposable TLS tests confirmed authenticated
write/read-back, the search incompatibility, private continuity, foreign
profile and stale revision rejection, and child cleanup. Other OSes and
production account attachment remain unverified.
