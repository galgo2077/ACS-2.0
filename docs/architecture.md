# ACS 2.0 product specification

## Native CLI and lifecycle

The general-purpose Rust package ships under MIT through Cargo on Linux, macOS and Windows from the first release. Users need an existing official Codex installation. Normal use requires no manual configuration. Publish an `acs` executable. Preserve the native `acs`, `acs resume`, `acs exec`, `acs fork`, `acs login` and `acs logout` experience where supported. Forward supported arguments, flags, exit codes, working directories and terminal behavior. Retain the user's `codex` command and the ACS F10 installation. Check for executable collisions and keep development binaries local.

One lightweight, demand-started Rust supervisor serves each operating-system user. It reuses the official Codex app-server protocol and shares one compatible server per authorized account and effective profile. Clients retain independent sessions, threads and worktrees. Only one writer may attach to a thread at a time. Use private local transports, prefer native direct connections, and fail closed when the transport cannot enforce the required boundary. Release idle resources once active clients and pending work permit. Phase 1 runs a single agent per session. Keep Codex's native model selection. Reuse maintained upstream tools and libraries. ECC is a reference only. Upstream MCP implementations remain upstream unless the owner authorizes modifications.

## Configuration and interfaces

`acs.nix` is the sole authoring source. Release preparation exports a versioned data snapshot embedded in the Cargo package. The snapshot is generated from that source. Cargo builds and normal runtime do not require Nix, network downloads, or changes to the home directory. Accept an explicit user-owned override after validating schema and values. Never evaluate a project checkout's Nix as user configuration. Retain the last valid settings on a rejected override. The initial defaults enable automatic recovery, leave system wake disabled, and cap the target hot note at 1 KiB. Phase 1 owns generation, loading and parity checks.

`src/contracts/` defines the frozen interface. IDs are opaque, non-secret and meaningful only within their authorization domain. `ServerScope` keys compatible server sharing. `SessionBinding` combines the full scope with the exact native thread. A worktree coordinate is separate from a path. The platform adapter uses OS-native invocation arguments and paths. Wire deserialization, durable storage, native protocol mapping and all backends belong to Phase 1.

## Context and errors

Keep startup instructions short and stable. Use native skill discovery and load relevant memory or evidence only when the request, a dependency or the first useful diagnostic requires it. Use short natural replies, Caveman for internal summaries, RTK selectively for previews and narrow shell commands. Keep exact evidence available. Work directly when the task is clear and avoid mandatory planning ceremony.

Observe each result, retain actionable diagnostics, and locate the operation, file and line when available. Apply one evidence-backed correction, then verify the affected behavior. Reassess identical failures and escalate when progress requires missing authority or evidence. Use focused smoke checks and negative cases while preserving mandatory checks. Never replay a denied or uncertain mutation. Target token use at or below comparable native Codex Stock workloads. Claim savings only from measured comparisons.

## Memory

Prefer supported upstream releases of [mcp-memory](https://github.com/corporatepiyush/mcp-memory). Evaluate [mcp-obsidian](https://github.com/MarkusPfundstein/mcp-obsidian) and [Cognee](https://github.com/topoteretes/cognee) only when a fallback is needed. Reuse one authorized service and index per boundary. Hot memory holds the active task and immediate state. Warm memory holds recent relevant retrievals. Cold memory holds durable decisions and history. Decisions may be shared only for the same authorized account and project. Private notes are bound to thread and worktree. Enforce authorization at the service boundary. During an outage preserve authorized private notes.

## Accounts and recovery

Evaluate compatible upstream Codex Switch capabilities for one explicitly selected authorized account per session. Preserve the identity of connected peers. If upstream sharing cannot isolate identity, retain the supported native capability or fail closed.

On a provider usage limit, persist the exact binding, last turn, worktree, approved intent and state. Use verified blocking-window reset times to schedule one durable wake per generation. If the reset time is unknown, wait for authoritative evidence. The terminal may close. At wake, reacquire exclusive continuation, verify restored account access and inspect the native turn. Reuse an attached terminal or reopen the system default terminal and resume the exact thread. Continue unfinished authorized work only when effects can be reconciled. If a desktop or default terminal is unavailable, preserve pending handoff. Never install a terminal emulator or circumvent usage restrictions. User controls can disable automatic recovery and OS wake. Use system wake only where supported and authorized. Cancellation disarms recovery. See [recovery](recovery.md).

## Tool acquisition

Use the existing tool, then existing MCP, then CLI-Hub discovery, then isolated CLI generation with upstream [CLI-Anything](https://github.com/HKUDS/CLI-Anything). Verify provenance, integrity, license, effects and compatibility before registration and reuse. Automate routine steps within granted permissions. Refuse to register invalid candidates or bypass access controls. Tool acquisition confers no additional privileges.

## Monitor and updates

The separate lightweight Rust TUI is provisionally invoked with `acs monitor`. Its btop-inspired view groups agents by session and displays token consumption, fresh and cached input, RAM, CPU, shell commands, current operation, last error, recovery status and pending alarms. Reuse native events and counters. Sample on demand. Closing the monitor ends dedicated monitoring and expensive sampling. The design uses no telemetry database or model calls for monitoring and requires no proprietary GUI.

Automatic updates verify integrity and compatibility, stage a reversible rollback and defer replacement during critical operations. Use controlled dependencies and preserve the previous verified executable and session state until the update succeeds.
