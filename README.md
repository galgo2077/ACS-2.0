# ACS 2.0

ACS is a new Rust project for running independent Codex sessions against shared local services. Phase 1 focuses on one active agent per session, recoverable work and small, on-demand context. Multiple developers or independent Codex sessions can work on disjoint paths in parallel.

## Design goals

- One installable Cargo package with embedded defaults and optional Nix configuration.
- One local supervisor per user and an isolated Codex app-server per account and profile.
- Recover the exact thread after interruption. Respect provider limits, user cancellations and approval boundaries.
- Reuse open-source tools. Keep private memory, authentication, task notes and telemetry outside Git.
- Integrate topic branches into integration branches, then dev. Reserve main for releases.

This is an engineering scaffold. No release is published by this commit.

## Release contract

Target Linux, macOS and Windows with one Rust package under MIT. Nix is optional for consumers. A release must work with embedded settings and no handwritten setup. Authentication and provider access remain necessary. The development executable is named `acs2` to avoid replacing either existing Codex launcher. It currently provides help and version output only.

The supervisor may share sanitized project decisions within the same account. Private active notes stay scoped to the worktree and thread. Only the system default terminal may reopen an armed, interrupted task. No extra terminal is installed.

See [the branch and ownership map](CONTRIBUTING.md). Topic PRs target their integration branch. Integration PRs target dev. An owner reviews any release PR to main.
