# 09-git · Worktree isolation

## Assignment
Branch `p1/09-git` → `int/ops`. Own only `src/vcs/`. Keep changes local to this module. One stock Codex session. No generated credentials or private receipts in Git.

## Objective
Prefer native Git worktrees and reviewed pull requests. Check repository, worktree, branch, exact base and assigned paths. Do not change global hooks or user trust. Use GitHub MCP for remote work only when required.

## Interface
Read-only preflight and integration policy. Do not replace Git, bypass repository rules or install a persistent hook.

Provide a Rust module in this path. Place dependency and wiring requests in this directory for integration. Do not edit Cargo.toml, Cargo.lock, acs.nix, src/main.rs or a sibling. Reuse an existing library or supported native capability before adding code. A module not compiled by the parent is not validated as integrated.

## Acceptance
Detect a wrong checkout or out-of-scope file. Preserve unrelated edits and reject conflicting inclusion. Never force a branch move.

Return a short receipt with files, evidence, limitations and remaining integration work. Do not claim a live result from a fixture.
