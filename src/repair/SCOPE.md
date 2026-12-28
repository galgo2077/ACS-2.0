# 08-repair · Failure-guided repair

## Assignment
Branch `p1/08-repair` → `int/ops`. Own only `src/repair/`. Keep changes local to this module. One stock Codex session. No generated credentials or private receipts in Git.

## Objective
Consume shared diagnostics, receipts and work notes. Use existing diagnostics to identify the first useful error, file and line when known. Preserve evidence. Apply one targeted change and verify the affected outcome. Avoid repeated suites, silent retries and zero-test success.

## Interface
Compact diagnostic projection, decision on the next useful check, reusable evidence identity. Preserve mandatory checks and security boundaries.

Provide a Rust module in this path. Place dependency and wiring requests in this directory for integration. Do not edit Cargo.toml, Cargo.lock, acs.nix, src/main.rs or a sibling. Reuse an existing library or supported native capability before adding code. A module not compiled by the parent is not validated as integrated.

## Acceptance
One deterministic defect produces one localized repair and a relevant smoke check. Repeated identical errors trigger reassessment. A denied or ambiguous mutation never auto-replays.

Return a short receipt with files, evidence, limitations and remaining integration work. Do not claim a live result from a fixture.
