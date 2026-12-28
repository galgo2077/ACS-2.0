# Native supervisor

Export `pub mod server;` from `src/lib.rs`. Add these dependencies and update the shared lockfile. No new ACS feature, Nix service or daemon install is required. Use Rust 1.89 or later for file locking. The disposable harness used Rust 1.100.1.

```toml
[target.'cfg(unix)'.dependencies]
rustix = { version = "1", features = ["process", "net"] }
serde_json = "1"
tempfile = "3.27"
tungstenite = "0.30"
```

## Owner and adapters

- Lazily open one long-lived `Hub` in the effective user's coordinator. Route each subscriber through a distinct `hub.client()`. All callers must share the same canonical user-owned 0700 runtime directory, independent of account and profile. A second owner fails the advisory lock. Route it to the existing coordinator through the integrator's authenticated IPC. No discovery or takeover occurs here.
- Implement `Boundary` with the trusted effective user, approved scope settings, durable exact thread/project/worktree/cwd authorization, event sink and work inventory. Supply one immutable, distinct canonical 0700 home per server scope and the absolute native Stock binary. Avoid wrappers overriding HOME or CODEX_HOME. The child clears inherited environment variables. Configure any needed provider or keyring isolation upstream. Never replace credentials under a live scope.
- Keep endpoint access inside the trusted coordinator. Native clients bypassing it cannot participate in the writer lock. Serialize admissions through the coordinator, including external clients and wake/turn changes during reap. Adapter callbacks run under the registry mutex and must not reenter it. Operations are synchronous. Events are best effort.
- Call `Hub::reap` on idle transitions before releasing the owner. It refuses busy, pending, subscribed or still-loaded servers. Retry on a later idle transition. Owner loss deliberately leaves children alone. Check for orphaned processes before reopening after a crash. Recovery and durable authorization belong to integration. No automatic replay of uncertain starts.
- Non-Unix `Hub::open` reports unsupported. Gate Unix client wiring with `cfg(unix)`. No TCP fallback.

## Focused check

Stock 0.171.0 advertised `unix://PATH` and the stable thread methods. The Unix listener accepted a WebSocket handshake. Stock may alias a long path into a private per-user directory. Both directories and the resolved socket are checked before use.

After wiring, set `CARGO_TARGET_DIR` to the absolute checkout target and `ACS_TEST_STOCK` to the direct executable. Run `cargo test --lib server::tests::isolated_stock -- --ignored`. The test uses fresh homes, controlled identities and no turns. It checks concurrent starts, unique writers, private detach, native reads, scope separation, work guards and idle shutdown. Authenticated providers, persisted resume after restart, Windows and parent integration remain unverified.
