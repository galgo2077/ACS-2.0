# Memory integration

## Wiring

- Export `pub mod memory;` from `src/lib.rs`. Keep `contracts::memory` unchanged.
- Add `serde` 1 with `derive`, `serde_json` 1, `sha2` 0.10, `rusqlite` 0.43 with `bundled`, and `reqwest` 0.12.28 with default features disabled and `blocking`, `json` and `rustls-tls-manual-roots`. Add Unix-only `nix` 0.31 with `user` and the `tempfile` 3 dev dependency. Resolve the root lockfile in integration. No ACS feature flag is required by the module.
- The trusted broker opens one `PrivateNotes` per effective OS user in a dedicated local state directory with trusted ancestors. Unix requires an owned 0700 directory and 0600 database. On Windows, inject the native owner-only directory and file DACL and reparse-point check through `open_with_platform_check`. Keep this state outside Git. Session processes need OS isolation from the broker's state and credentials if they can run arbitrary commands.
- Inject one live `MemoryAuthority`. Derive bindings from verified native attachment and runtime account/project identity. Keep `ProjectMemory` construction and binding in the broker. Recheck access on each invocation, including warm hits. A share grant must be explicit. The sanitizer approves a public decision ID and produces a bounded, shareable summary. Reject material that cannot safely be shared. The module drops evidence references before sending or returning decisions. Supply short search terms from the authorized project context.
- Keep one `Arc<ProjectMemory>` and one isolated backend per user/account/project tuple. The warm entry is shared by eligible sessions, expires after 15 seconds and is cleared before an attempted decision write. It stores at most 32 results. Route all writers through that broker. Private notes use the full binding and an atomic SQLite revision guard. The latest summary is capped at 8 KiB serialized.

## Backend lifecycle

Provision the unmodified [corporatepiyush/mcp-memory](https://github.com/corporatepiyush/mcp-memory) 5.2.1-compatible server with only `--enable-graph-read` and `--enable-graph-write`. Prefer a build without upstream default features. The broker owns the short-lived process and retires it when the boundary is released. This module does not launch a process. Use a dedicated persistent `--memory-file` in private state, `--transport http` on a literal loopback address, `--auth-token-file` with a distinct strong token, and `--tls-cert` / `--tls-key` with a loopback IP SAN and per-boundary trust. Keep state, token, key, port selection and child lifetime in the platform integration. Keep the endpoint out of Stock tool discovery. Caller-supplied scopes never choose a database or connection.

Pass the verified route to `McpMemory::local_https`. It requires the supplied CA, disables proxying, redirects and retries, verifies that anonymous initialization is rejected, and checks the graph-only tool set before it sends project data. Run its synchronous calls on the broker's blocking worker. Upstream stores durable decisions. Decision IDs are immutable. Save a superseding decision under a new ID. Reasserting identical approved content is safe. A failed write with uncertain outcome is reported to the caller. Private notes remain available during outages. Shared operations report the outage after any recent warm hit expires. The adapter reconnects on demand after transport errors. Route identity and credentials stay stable across backend restarts.

## PR #2 seam

From the supervisor's already-verified `SessionBinding`, derive the project route and call `ProjectMemory::bind` once on attach. Retain the resulting `SessionMemory` in the authenticated client context and inject it as `contracts::memory::Memory` where continuity is needed. Detach drops that handle. Binding performs zero note, graph or transcript reads. Use the existing binding for a direct `load_note`, or one `recall_decisions` for project context when requested. There is no need to read the native thread, query the provider at attach, or maintain a supervisor cache. This topic uses frozen interfaces without a direct dependency on the supervisor branch.

## Verification

The disposable crate references the real contract and module paths. Its Linux tests exercise synthetic decisions and private notes over controlled MCP responses and local SQLite. Live upstream, live TLS and macOS/Windows runtime checks were **NOT RUN**.
