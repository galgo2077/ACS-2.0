# 10-observe · Operational evidence

## Assignment
Branch `p1/10-observe` → `int/ops`. Own only `src/observe/`. Keep changes local to this module. One stock Codex session. No generated credentials or private receipts in Git.

## Objective
Build a demand-driven Rust TUI, provisionally acs monitor. Group agents by session and report fresh and cached input, token totals, RAM, CPU, shell commands, current operation, last error, recovery status and pending alarms. Closing it ends dedicated sampling. Reuse counters with no telemetry database or model calls. Read existing native receipts for thread, quota state without credentials, last useful action, next wake, pending user action and counters. No periodic prompts. Measure all clients plus helpers and cache services together.

## Interface
Redacted status and reproducible comparison spec. Differentiate commands, tests, tokens, wall time and total memory across the process tree.

Provide a Rust module in this path. Place dependency and wiring requests in this directory for integration. Do not edit Cargo.toml, Cargo.lock, acs.nix, src/main.rs or a sibling. Reuse an existing library or supported native capability before adding code. A module not compiled by the parent is not validated as integrated.

## Acceptance
Report unknown data honestly. One, two and four client samples compare the same workload. Duplicate events do not inflate totals. No secrets in status output.

Return a short receipt with files, evidence, limitations and remaining integration work. Do not claim a live result from a fixture.
