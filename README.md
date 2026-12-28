# ACS 2.0

ACS is a new Rust project for running independent Codex sessions against shared local services. Phase 1 focuses on one active agent per session, recoverable work and small, on-demand context. Multiple developers or independent Codex sessions can work on disjoint paths in parallel.

## Design goals

- One installable Cargo package with embedded defaults and optional Nix configuration.
- One local supervisor per user and an isolated Codex app-server per account and profile.
- Recover the exact thread after interruption. Respect provider limits, user cancellations and approval boundaries.
- Reuse open-source tools. Keep private memory, authentication, task notes and telemetry outside Git.
- Integrate topic branches into integration branches, then dev. Reserve main for releases.

This is an engineering scaffold. No release is published by this commit.
