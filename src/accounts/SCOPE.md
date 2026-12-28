# 03-switch · Account selection

## Assignment
Branch `p1/03-switch` → `int/core`. Own only `src/accounts/`. Keep changes local to this module. One stock Codex session. No generated credentials or private receipts in Git.

## Objective
Select an authorized account per new session without copying secrets. Evaluate compatible upstream Codex Switch interfaces and preserve each connected session's selected identity. Avoid wrapping every TUI in a new switch run. Keep the native account path available. If proxy mode cannot isolate a session, mark it unsupported for sharing.

## Interface
Resolve an opaque account binding. Do not rotate identities on rate limits, overwrite global auth or read another profile.

Provide a Rust module in this path. Place dependency and wiring requests in this directory for integration. Do not edit Cargo.toml, Cargo.lock, acs.nix, src/main.rs or a sibling. Reuse an existing library or supported native capability before adding code. A module not compiled by the parent is not validated as integrated.

## Acceptance
Two simultaneous identities retain the original account, home, server and thread binding. An unavailable or expired credential prompts the owner.

Return a short receipt with files, evidence, limitations and remaining integration work. Do not claim a live result from a fixture.
