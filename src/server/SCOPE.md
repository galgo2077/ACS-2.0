# 02-server · Session supervisor

## Assignment
Branch `p1/02-server` → `int/core`. Own only `src/server/`. Keep changes local to this module. One stock Codex session. No generated credentials or private receipts in Git.

## Objective
Implement against `contracts::server` and `contracts::session`. Reuse the official native Codex app-server protocol. Keep one demand-started supervisor per OS user. Scope the shared server to a single OS user, account and profile. Prefer local private Unix sockets where supported. Verify a private authenticated transport on Windows, or fail closed. Keep a separate thread and working directory per client. Never change credentials under a connected peer. Reap only idle resources after checking subscriptions and running work.

## Interface
Attach, detach, health and lifecycle. Pass opaque identity and a typed endpoint without secrets.

Provide a Rust module in this path. Place dependency and wiring requests in this directory for integration. Do not edit Cargo.toml, Cargo.lock, acs.nix, src/main.rs or a sibling. Reuse an existing library or supported native capability before adding code. A module not compiled by the parent is not validated as integrated.

## Acceptance
Four clients on one identity, closing one leaves the others responsive. A different identity is isolated. Losing a subscriber never discards a pending alarm.

Return a short receipt with files, evidence, limitations and remaining integration work. Do not claim a live result from a fixture.
