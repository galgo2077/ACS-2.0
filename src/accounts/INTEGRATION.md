# Account resolver integration

Wire `pub mod accounts;` from `src/lib.rs`. The module uses the standard library and the frozen contracts. Cargo dependencies, lockfile changes, and feature flags are unnecessary. Unix directory checks use canonical paths, UID, private mode bits, and device/inode identity. Other targets return `accounts.unsupported_isolation` until a platform ownership and path validator is available.

## Supervisor boundary

Connect the resolver to `Boundary` when integrating the Wave 1 server from [PR #4](https://github.com/galgo2077/ACS-2.0/pull/4). Construct one resolver per effective OS user for the lifetime of the supervisor. Core supplies the authenticated user's UID and opaque `UserScope`, a canonical private root, and owner-managed registrations mapping exact aliases to opaque `AccountRef` and `ProfileDigest` values. Each `ServerScope` owns one pre-provisioned direct child directory. Keep the mapping stable across restarts for persisted bindings. Protect ancestors from replacement by untrusted principals and keep the private root and its children under supervisor-owner control.

- For a new session, pass the explicit alias separately to `select`. Pass its exact `ServerScope` into `SessionScope` for `contracts::server::Supervisor`. Use the returned `NativeInvocation` directly for the native client, including its original OS arguments and working directory.
- For an existing session, reauthorize the server scope from the persisted `SessionBinding` and attach that exact binding, including its native thread ID. Wire scoped server startup through `reauthorize` immediately before launch. Apply the canonical home as child-local `CODEX_HOME`. Honor the caller's authenticated scope on reuse and attachment as well as on launch.
- Supply a read-only `AccountAuthority` that verifies the current owner grant, its validity deadline, the actual account and effective profile, and native credential isolation for the exact launch configuration. Verify the credential source and any existing server's identity before granting access. A documented native option is the file store under the scoped `CODEX_HOME`. The adapter must verify its file is private to that scope, including link and path validation, and reject inherited credentials or runtime overrides that would change the account or store. Account authorization also applies when native launcher settings permit relaxed sandboxing. Route missing or expired grants to the owner before any attachment. [Codex configuration reference](https://developers.openai.com/codex/config-reference)

## Upstream capability

Installed `codex-switch` 0.3.4 reports account switching and runtime auto-switching in `switch --help` and `run --help`. The help exposes no fixed isolated proxy for sharing. The resolver rejects `CodexSwitchProxy` with `accounts.unsupported_isolation`. An explicit `NativeIsolated` selection succeeds only with verified authorization for the registered home. An unverifiable native store receives the same unsupported diagnostic. Keep credentials and runtime account data in private owner-provisioned storage outside Git, Nix and logs.

## Verification

A disposable crate under `target/accounts-check/` compiled the actual module and frozen contracts by path. The focused `concurrent_identity_isolation` test passed on Linux. Two concurrent synthetic clients received distinct homes, server scopes, mock endpoints and thread IDs. The test checked the original invocation, retained peer bindings and unchanged fixture contents after missing or expired authorization, and rejected unsafe aliases, conflicting registrations, symlinked homes and a replaced home.

The focused check used an injected verifier and a mock supervisor. Real provider login and account identity, native credential isolation, transport, persisted resume, root wiring and other platforms still need integration validation.
