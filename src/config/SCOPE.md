# 01-config · Portable configuration

## Assignment
Branch `p1/01-config` → `int/core`. Own only `src/config/`. Keep changes local to this module. One stock Codex session. No generated credentials or private receipts in Git.

## Objective
Implement against `contracts::config::Settings`. Keep acs.nix the single authoring source. Stage Cargo and Nix changes as integration proposals in this module. Export versioned defaults before packaging. A normal Cargo build and launch must not require Nix. Validate integrity and unknown keys. Use built-in defaults until an explicit user-owned override is selected. Never evaluate a project checkout as user configuration.

## Interface
Portable settings, validation and generation parity on Linux, macOS and Windows. Cargo must work without a local Nix installation. No home-directory writes in build.rs.

Provide a Rust module in this path. Place dependency and wiring requests in this directory for integration. Do not edit Cargo.toml, Cargo.lock, acs.nix, src/main.rs or a sibling. Reuse an existing library or supported native capability before adding code. A module not compiled by the parent is not validated as integrated.

## Acceptance
Boot with no Nix, compare the same settings after Nix evaluation, reject one invalid override.

Return a short receipt with files, evidence, limitations and remaining integration work. Do not claim a live result from a fixture.
