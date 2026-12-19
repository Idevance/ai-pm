# RoomKit Filesystem V1 — Task 01: Dependency and Workspace Foundation

- Status: Execute only after Task 00 is DONE and reviewed
- Depends on: Task 00

## Objective

Add the smallest shared Rust filesystem component integration and establish a service-selected, bounded Workspace root. Do not implement the full tool surface yet.

## Required implementation

1. Follow the actual Rust workspace/package structure discovered in Task 00. If no Rust workspace exists, propose and implement only the smallest maintainable workspace layout and shared filesystem crate needed for this task.
2. Add a pinned, reviewed RoomKit Tools dependency/version. Do not use an unpinned Git branch or floating version.
3. Create a small Idevance-owned adapter around RoomKit. Keep upstream types behind the adapter where practical.
4. A Workspace is a file-operation context and authorization boundary, not a Git Worktree.
5. Workspace root must be supplied by trusted service/Worker context. No public constructor or LLM-callable operation may accept an arbitrary root path from untrusted input.
6. Support distinct roots for KB, PC and each ProjC Project. ProjC Project Workspaces are fixed directories inside one ProjC repository/working tree; do not create per-Project Git Worktrees or branches.
7. Ensure one Workspace serializes mutations while allowing safe concurrent reads. Use verified upstream behavior or the smallest adapter-level lock; no global lock.
8. Enforce relative-path-only inputs. Reject absolute paths, parent traversal and paths escaping the canonical root.
9. Do not follow or create symlinks. Use race-resistant/no-follow primitives where supported. Do not claim full OS sandboxing; container/OS permissions remain the outer boundary.
10. Provide typed errors for invalid path, outside Workspace, unsupported object type, permission failure and I/O failure.

## Non-goals

- No service APIs, DB/schema/migrations, CUT queue, Git commit/push implementation or LLM orchestration.
- No Worker/domain model.
- No user-selectable Workspace roots.
- No binary/media support.

## Acceptance criteria

- Dependency is pinned and license/source are recorded.
- No RoomKit Agent framework is pulled in.
- Trusted code alone chooses Workspace roots.
- Path traversal and symlink escape tests pass.
- Independent Workspace roots can operate concurrently; same-Workspace mutations serialize.
- No Git Worktree is created.
- Existing build/lint conventions remain intact; if none exist, only minimal Rust tooling is added and explained.

## Execution prompt

~~~text
Execute only RoomKit Filesystem V1 Task 01 — Dependency and Workspace Foundation.

Read AGENTS.md, both central baselines, and the reviewed Task 00 audit report first. Implement only the minimal shared Rust adapter and Workspace/root foundation specified by Task 01. Use the exact RoomKit version/API verified in Task 00; do not guess APIs or pull in the broader Agent framework.

The Workspace root must come from trusted service context, never from an LLM-supplied path. Enforce relative paths, reject traversal and symlink escapes, and serialize mutations per Workspace while allowing reads concurrently. Keep ProjC as one Git working tree with per-Project directory Workspaces.

Do not implement read/search/mutation tools, CUT processing, Git operations, service APIs, database schemas or Workers in this task. Add focused tests and return the required completion report. Stop after Task 01.
~~~
