# 06-memory · Shared memory and private notes

## Assignment
Branch `p1/06-memory` → `int/context`. Own only `src/memory/`. Keep changes local to this module. One stock Codex session. No generated credentials or private receipts in Git.

## Objective
Separate a private hot task summary from sanitized cold project decisions. Require both project and account identity to share decisions. Keep active notes private by worktree and thread. Reuse one MCP memory backend per authorized data boundary, shared by eligible sessions. Prefer supported upstream mcp-memory releases. Consider mcp-obsidian and Cognee as fallbacks. Keep warm retrieval scoped and recent, and cold history durable. No second index or implicit cross-account access.

## Interface
Memory adapter contracts, opt-in shared writes, lifecycle and fallback to local notes. No credentials, transcripts or live logs in Git.

Provide a Rust module in this path. Place dependency and wiring requests in this directory for integration. Do not edit Cargo.toml, Cargo.lock, acs.nix, src/main.rs or a sibling. Reuse an existing library or supported native capability before adding code. A module not compiled by the parent is not validated as integrated.

## Acceptance
Two permitted sessions recall a shared decision. Private notes and every cross-project or cross-account canary remain invisible. Continue locally during a backend outage.

Return a short receipt with files, evidence, limitations and remaining integration work. Do not claim a live result from a fixture.
