# Git worktree isolation integration

Wire `vcs` from the ops module graph on Linux (`#[cfg(target_os = "linux")]`).
Expose the assignment and preflight API to the integration caller and reuse
`contracts::error::AcsResult`. Enable the `fs` feature on the existing Linux `rustix` dependency
(verified with locked version 1.1.6). Use native Git with support for `--no-lazy-fetch`, `--show-ref-format`
and porcelain v1 NUL output. The fixture uses Git's relative linked-worktree
support. Git 2.56.1 was used for verification. Provision native Git in the Linux
runtime. Apple and Windows adapters need their own effective-access checks and
lossless Git path handling before wiring this module on those platforms.

Construct `Assignment` from trusted task metadata. Pin the exact linked
checkout, common metadata directory, fetch and push origin URLs, starting tip,
frozen base, observed origin topic and integration tips, owned directory and
PR base. Synchronize the two origin tracking refs through the normal Git
workflow before starting. The production checks assume a complete repository
using files refs and a conventional linked-worktree index. Relative linked
registrations are supported. The caller supplies fresh remote observations.

Call `begin` once before editing. At the staging boundary, `before_stage`
requires an empty index diff and returns changed owned paths. Use native Git
with exact, literal paths and review the exact staged diff. Pass the reviewed
path set to `before_commit` immediately before committing. Keep normal Git
hooks and repository rules enabled. `before_publish` verifies the reviewed
local tip against the observed origin topic and integration tips immediately
before a normal push. Read origin back and run `before_integration` immediately
before opening or merging the PR. This check requires the published reviewed
tip. Reconcile changed remote tips with the integration owner. Keep regular
status queries outside these write boundaries.

The preflight checks paths component by component and rejects changed symlinks,
unresolved conflicts, hidden index entries and merge commits in the topic range
for manual review. Native Git supplies both sides of moves as deletion and
addition records with rename detection disabled. The topic history check
includes paths touched and later reverted. Ignored untracked scratch files are
excluded by Git status. Forced staged changes are checked. No path, remote URL
or raw Git stderr is copied to diagnostics.

Read-only inspection checks effective access and relevant worktree/shared locks
without taking a write lock. Filesystem modes, lock presence, ref comparisons
and index reads are point-in-time observations. An external writer can change
the index, worktree contents or refs between Git commands and after the final
check. This is a cooperative guard. Keep a single authorized writer in the
checkout, let native Git acquire its own locks, and let the hosting service
enforce branch rules and the reviewed PR head. A real write remains authoritative
for sandbox, filesystem and server permission decisions.

Submit the topic to its assigned integration branch. The integration owner
checks scope and the focused diagnostic before merging. The dev integrator
takes reviewed integration branches into dev in core, context, ops order,
owns root wiring, and runs affected integrated checks. Main advances by
owner-approved release PR after dev verification.
