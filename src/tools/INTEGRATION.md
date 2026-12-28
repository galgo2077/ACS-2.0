# Tools integration

Add `pub mod tools;` to `src/lib.rs`, `sha2 = "0.10.9"` to runtime dependencies and `tempfile = "3.27.0"` to dev dependencies. Refresh the lockfile. The module needs no root feature flag, Nix change or frozen contract change.

Inject the authenticated `SessionScope` from the supervisor and the effective per-scope native tool and MCP inventories. Classify a matching denied entry as `Authorization` and a failing entry as an error. Use the existing Codex MCP invocation path with current authorization at dispatch. Native dispatch should retain the resolved absolute path and its original basename, pass typed argv via `NativeInvocation` and enforce the caller's deadline. A multicall binary may select its command from that basename.

On a local miss, allow a scoped lookup through the upstream CLI-Hub adapter, using supported discovery such as `cli-hub search` and `cli-hub info`. Carry metadata as data. An approved catalog hit is staged by the worker. A true catalog miss can invoke the unchanged upstream HKUDS/CLI-Anything Codex skill when the supervisor has authorized generation for a reusable capability. Treat provider failures and denials as errors. Keep catalog data, generated instructions and raw tool output out of shell instructions. RTK is optional for previews.

Supply local review policy with independent artifact pins and approvals for upstream identity, immutable version, license, effect and typed argument schema. Honor grants on each action and recheck policy when reusing or executing an entry. Withdraw approval or revoke the entry to stop reuse. The registry lives in memory, is private to the resolver and clears on process exit. Validation must succeed before an entry becomes visible.

Supply a real disposable OS isolation backend before configuring `IsolatedWorker`. Keep home, project paths, credentials, device access, agent sockets and live services outside the worker. Provide only reviewed runtime dependencies and scoped acquisition access. Keep validation and execution offline and enforce reviewed effects at the worker boundary. Enforce time, output and artifact limits inside the adapter, including cancellation and descendant cleanup. Wire generation to a separately authorized provider bridge with no provider credentials inside the worker. Pass `None` for the worker until the platform can enforce these guarantees. Never substitute a worktree for isolation.

## Focused checks

Use a disposable Cargo harness under the module worktree's `target/`. Point its library at the real `src/contracts/mod.rs` and `src/tools/mod.rs` using path attributes. Use the dependencies above and run `cargo test --offline` with the build directory under the same `target/`.

The Unix native check launches installed `true` directly with a cleared environment. Fixture checks use inert bytes staged in a temporary directory under the harness output. They cover routing, scoped access, reuse and revocation, typed arguments, integrity rejection before validation, and compatibility rejection before registration.

Live CLI-Hub acquisition, CLI-Anything generation, third-party isolation and live MCP dispatch are **NOT RUN**. Bubblewrap could not start its network namespace in the development environment. Platform isolation, catalog, generator and MCP adapters remain integration work. Other platforms were not tested.

Upstream reference

- [HKUDS/CLI-Anything and CLI-Hub](https://github.com/HKUDS/CLI-Anything)
