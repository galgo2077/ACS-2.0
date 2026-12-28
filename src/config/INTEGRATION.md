# Portable configuration

## Root changes for the integrator

Add `pub mod config;` to `src/lib.rs`. Add these entries under
`[dependencies]` in Cargo.toml and update Cargo.lock with Cargo.

```toml
serde = { version = "1", features = ["derive"] }
serde_json = "1"
```

No crate feature, build script or platform dependency is needed. The isolated
offline harness resolved serde 1.0.230 and serde_json 1.0.157. After wiring,
run `cargo test --locked --lib config::tests`.

Initialize with `config::defaults()?`. Only after explicit selection, read
the user-owned JSON at the trusted caller boundary and pass its bytes to
`config::apply_override(&mut settings, &bytes)`. Report errors and retain
the current settings. A document replaces all fields. Schema 1 requires
a positive `hotSummaryBytes` representable as `usize` on the target.
No project lookup, Nix evaluation or wake operation occurs in Rust.

## Release preparation

Edit only the trusted repository's `acs.nix` for defaults. Its existing
attribute set needs no change. From the release checkout root, regenerate
the tracked data after edits and review the diff.

```sh
mkdir -p target
sh src/config/export.sh > target/defaults-v1.json &&
    mv target/defaults-v1.json src/config/defaults-v1.json
```

Before packaging, require `sh src/config/export.sh --check` on a release
host with Nix and POSIX tools. This compares the restricted evaluation
byte for byte, including the final LF. Include `src/config/defaults-v1.json`
in Cargo and Nix source filters. Preserve LF in checkouts used for parity.
Normal builds use the committed bytes directly. Update the versioned filename,
embedded reference and parity tests together when the frozen schema changes.
