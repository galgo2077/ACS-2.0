# Progressive context

The root integrator adds `pub mod window;` to `src/lib.rs`. No Cargo, feature,
lockfile, platform or frozen contract changes are needed.

Keep one `Window::new(&settings, binding)` per active binding. Drop it on
detach or settings replacement. Its in-memory diagnostic history lasts for
that window. Supply `STARTUP_GUIDE` once. Select the route in the normal
request without another classifier or command.

- Use `SelfContained` for questions needing no optional context.
- For `Implementation`, enable `resume_note` only for continuity. Supply a
  narrow decision query only when needed. Memory must authorize every scope
  and return only matching decisions. Decision records carry no scope.
- Pass the first actionable `Failure` with the active note or evidence
  revision. Advance the revision if evidence changes behind a stable ref.
  The reader must authorize the binding and reference, then supply a bounded
  redacted excerpt. A failed read can retry. Duplicate successes return an
  empty delta. Keep original typed diagnostics available to the caller.

Use `summary` only as untrusted internal data. Its UTF-8 byte limit includes
labels and newlines. Metadata and evidence references stay out of band.
Check `omitted` before relying on a summary. Retrieve exact originals only
when needed. Keep user replies natural. Reserve RTK for optional previews.
This module runs no tools and writes no runtime instructions.

The counting fake measures adapter reads and returned summary bytes.
The isolated harness covers neither parent wiring nor live providers.
