# RoomKit Filesystem V1 — Task 02: Read and Search Operations

- Status: Execute only after Task 01 is DONE and reviewed
- Depends on: Task 01

## Objective

Implement read-only tools with strict content validation and bounded responses.

## Required operations

### read
- Read exactly one file per call.
- Accept only a Workspace-relative path.
- Accept only ordinary regular files; reject symlinks and special files.
- Reject files over 1 MiB (1,048,576 UTF-8 bytes).
- Require valid UTF-8; do not auto-convert encodings.
- Return content and an opaque revision token tied to exact file bytes and relevant file identity/version data.
- Never follow symlinks.

### list
- List one directory at a time.
- Default maximum 200 entries per page.
- Stable, opaque continuation cursor; reject malformed or cross-Workspace cursors.
- Return explicit has_more/continuation information. Never silently imply a partial page is complete.

### glob
- Workspace-relative patterns only.
- Default maximum 200 paths per page.
- No absolute patterns, parent traversal or symlink following.
- Explicit continuation cursor and deterministic ordering.

### grep
- Search valid UTF-8 regular files only, without following symlinks.
- Default maximum 100 matches per page and 256 KiB of match text per response.
- Skip over-limit or invalid UTF-8 files with explicit path/reason diagnostics.
- Explicit continuation cursor; never silently truncate.
- Bound CPU/time and memory. Search parameters cannot disable limits.

## Security and implementation notes

- Do not rely on filename extensions to classify content.
- Revalidate filesystem object type while opening files, using no-follow/race-resistant primitives where available.
- Do not expose raw absolute paths in results or errors.
- Do not include file content in diagnostic logs.
- Cursor tokens must be opaque, scoped to Workspace and query, and resistant to tampering. Authenticated encoding or a server-side cursor is acceptable; do not add a database dependency.
- Keep read operations concurrent. Do not hold a global mutation lock for the duration of reads.

## Acceptance criteria

- Tests cover UTF-8 valid/invalid, 1 MiB boundary, symlink rejection, special-file rejection, pagination, cursor tampering/scope, deterministic order and resource limits.
- read returns exactly one file and revision.
- list/glob/grep expose explicit continuation semantics.
- No unbounded recursive traversal or unbounded result buffering.
- No service API, DB or Git integration is added.

## Execution prompt

~~~text
Execute only RoomKit Filesystem V1 Task 02 — Read and Search Operations.

Read repository instructions, central baselines, Task 00 audit and Task 01 completion report. Implement read/list/glob/grep exactly as specified, using the established Workspace adapter. Respect the 1 MiB UTF-8 file limit, one-file read behavior, pagination defaults (list/glob 200, grep 100 matches and 256 KiB text), explicit continuation, no-follow behavior and resource bounds.

Do not add service APIs, database persistence, Git commands, CUT processing or mutation operations in this task. Add adversarial tests, run them, inspect actual output, and provide the required completion report. Stop after Task 02.
~~~
