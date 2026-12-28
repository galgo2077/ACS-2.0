# 07-tools · CLI and MCP discovery

## Assignment
Branch `p1/07-tools` → `int/context`. Own only `src/tools/`. Keep changes local to this module. One stock Codex session. No generated credentials or private receipts in Git.

## Objective
Try an existing tool, then an existing scoped MCP. Verify provenance, integrity, license, effects and compatibility before registration and reuse. Use CLI-Hub on a gap. Generate with the CLI-Anything skill only for a reusable missing capability. Isolate acquisition, generation and validation. Do not enable unreviewed executables, plugins or hooks.

## Interface
Capability discovery, decisions and validation evidence. RTK is optional for summaries. Keep raw errors and exact reads accessible.

Provide a Rust module in this path. Place dependency and wiring requests in this directory for integration. Do not edit Cargo.toml, Cargo.lock, acs.nix, src/main.rs or a sibling. Reuse an existing library or supported native capability before adding code. A module not compiled by the parent is not validated as integrated.

## Acceptance
An installed tool takes the direct path. A missing tool produces an isolated candidate. An invalid candidate never enters the active registry.

Return a short receipt with files, evidence, limitations and remaining integration work. Do not claim a live result from a fixture.
