# RoomKit Filesystem V1 — Task 04: Move, Delete and Mutation Audit

- Status: Execute only after Task 03 is DONE and reviewed
- Depends on: Task 03

## Objective

Implement the explicitly authorized restricted move/delete behavior and an append-only audit seam without inventing a domain Worker.

## move
- Enable only for document reorganization.
- Source must be inside selected Workspace and carry its current expected_revision.
- Destination must be Workspace-relative, inside the same Workspace and must not exist.
- Do not overwrite or merge with an existing destination.
- Reject symlink/special-file source or destination components.
- Directory move is not enabled unless safe recursive semantics can be proven; default V1 support is file move only.

## delete
- Explicit operation only; never an implicit side effect.
- Require target path and current expected_revision.
- Recursive directory deletion requires a directory revision representing the current descendant set, including relative paths and each descendant revision/type. Revalidate the complete set immediately before deletion.
- Delete only within the authorized Workspace.
- Refuse deletion of Workspace root and, where applicable, repository root and ProjC Project root.
- Refuse symlinks, hard-linked files (link count > 1), special files and unsupported descendants. Fail closed.
- No trash/recycle bin. This changes only the working tree, not Git history, CUT records or shared provenance content.
- Do not create a delete_document domain model in the shared filesystem crate. Service supplies policy/root identity or performs higher-level checks before invoking the bounded operation.

## mutation audit seam
- Every successful write/edit/move/delete produces a structured event.
- Minimum fields: service identity, CUT ID, Workspace/Project ID where applicable, Writer/run identity, operation, normalized Workspace-relative path, timestamp, pre-revision, post-revision or explicit deleted marker.
- The LLM cannot create/update/delete audit events.
- Shared filesystem crate emits a typed event/callback or returns immutable operation metadata for the trusted Worker to persist. Do not add a DB or assume a Worker exists.
- Do not audit every read in V1.
- Audit is operational evidence, not canonical content authority.

## Acceptance criteria

- Tests cover stale move/delete, destination exists, path escape, Workspace-root refusal, ProjC Project-root refusal via policy, recursive directory changed-after-snapshot refusal, symlink/hard-link/special-file rejection and audit event correctness.
- No hard-coded CUT database schema or service lifecycle is introduced.
- No Worker or Git service is invented if absent from repository.
- If no Worker exists, deliver a typed audit event interface and document the future integration seam.

## Execution prompt

~~~text
Execute only RoomKit Filesystem V1 Task 04 — Move, Delete and Mutation Audit.

Read central baselines and prior task reports. Implement restricted file move, revision-checked file delete, and recursive Document-directory delete only when the complete directory revision can be safely snapshotted and revalidated. Protect Workspace/repository/Project roots. Reject symlinks, hard-linked files and special files. Do not expose trash.

Add a trusted append-only mutation audit event seam with required metadata. If no service Worker or persistence layer exists yet, do not invent one and do not add a database; return typed immutable events for future Worker integration. Never let the LLM mutate audit records.

Add adversarial tests for stale revisions, directory changes during deletion, path escape, root deletion, destination collisions, hard links, symlinks and special files. Return the required completion report and stop.
~~~
