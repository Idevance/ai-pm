# RoomKit Filesystem V1 — Task 03: Revision-Safe Mutations

- Status: Execute only after Task 02 is DONE and reviewed
- Depends on: Task 02

## Objective

Implement write/edit/diff with stale-write protection and atomic single-file replacement.

## Required revision contract

- read returns an opaque revision tied to exact file bytes and relevant identity/version metadata.
- Every mutation of an existing file requires expected_revision.
- Missing, malformed or stale revisions fail closed with a typed conflict error.
- No force-overwrite option exists.
- Validate revision as close as possible to mutation; same-Workspace mutation serialization prevents same-scope write races.
- New-file creation must fail if destination already exists. Never silently turn create into overwrite.

## write
- Create a new UTF-8 text file, or intentionally replace full content of an existing file when caller supplies current expected revision.
- Reject resulting content over 1 MiB.
- Validate UTF-8 and reject unsupported file types.
- Missing parent directories are created automatically and reported in the operation result as `created_directories`, ordered outermost first (Owner decision, 2026-12-17; supersedes the earlier "must already exist in V1; do not create them implicitly" rule). Pre-existing directories are never re-reported as newly created, and a failed creation returns a typed error while removing the directories that the failed call itself had created. This is the V1 behavior contract for every mutating file operation that addresses a destination path (write, move); other operations never create directories.

## edit
- Provide a small deterministic text-edit contract. Prefer explicit range/replace semantics with unambiguous match-count behavior.
- Reject ambiguous edits (expected text matches zero or multiple times unless caller explicitly selects a deterministic occurrence).
- Require expected_revision and validate resulting UTF-8 content and 1 MiB limit.
- Do not add AST editing or general patch scripting.

## atomicity
- Stage content in a uniquely named temporary file in the same directory.
- Write all bytes, flush and sync the temp file as supported, then atomically rename into place.
- Recheck target identity/revision immediately before replacement.
- Clean up only the temp file created by this operation after failure.
- Do not expose partially written target files.
- Document platform-specific durability/rename guarantees; do not overclaim identical crash durability on every OS/filesystem.

## diff
- Return a bounded preview of proposed/current changes.
- Diff is informational; Worker later validates actual repository Git diff.
- Do not expose a path outside Workspace.

## Acceptance criteria

- Tests cover create, intentional full replacement, localized edit, zero/multiple match behavior, stale revision, missing revision, concurrent stale writes, invalid UTF-8, size boundary and simulated write/rename failure.
- Atomic replacement test confirms target is old-complete or new-complete, never partially written.
- No force mode exists.
- No Git, CUT or DB behavior is introduced.

## Execution prompt

~~~text
Execute only RoomKit Filesystem V1 Task 03 — Revision-Safe Mutations.

Read governing instructions and prior task reports. Implement write/edit/diff using the established Workspace adapter. Existing-file mutations must require the exact expected_revision from read and reject stale/missing revisions. New-file creation must fail if the path already exists. Enforce UTF-8 and the 1 MiB resulting-file limit. Use same-directory temp-file staging, flush/sync where supported, revalidate immediately before atomic rename, and clean up only the operation's own temp file on failure.

Keep edit semantics deterministic and small; do not build a general patch language or AST editor. Add failure-injection and concurrency tests. Do not implement move/delete/audit or Git integration in this task. Return the required completion report and stop.
~~~
