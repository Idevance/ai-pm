# RoomKit Filesystem V1 — Task 00: Repository and Upstream Audit

- Status: Ready for Codex execution
- Code changes: No production code changes
- Depends on: None

## Objective

Establish the actual implementation baseline before writing code. The Idevance/congition repository may still be a skeleton. Determine what exists rather than assuming a Rust workspace, service Worker, or filesystem adapter already exists.

## Required inspection

1. Read AGENTS.md, repository README.md, and the governing central design baselines:
   - https://github.com/Idevance/dev-ai-om/blob/main/docs/cognition/KB-PC-PROJC-INDEPENDENT-REWRITE-ARCHITECTURE-BASELINE-V1.md
   - https://github.com/Idevance/dev-ai-om/blob/main/docs/cognition/KB-V1-DESIGN-BASELINE.md
2. Inspect the full repository tree, branches, current Git status and recent commits. Preserve all pre-existing user changes.
3. Determine whether Rust workspace/manifests, crate layout, toolchain pinning, lint configuration, test conventions and CI exist. Do not create them in this audit task.
4. Inspect the actual upstream roomkit-live/roomkit-tools repository:
   - source code and crate/package layout;
   - published crate name and version, if published;
   - license and maintenance/release state;
   - exact filesystem API and supported operations;
   - Workspace lifecycle and mutation serialization behavior;
   - revision/hash semantics and stale-write enforcement;
   - path traversal and symlink behavior;
   - write atomicity and temp-file handling;
   - hard-link and special-file behavior;
   - bounded list/glob/grep/read support.
5. Distinguish upstream guarantees from guarantees that must be implemented in Idevance's adapter. Do not infer security guarantees from a type name or README description.
6. Identify design conflicts or impossible requirements, including platform limits around hard-link detection, path races, atomic replace semantics, and revision tokens.
7. Produce a concrete proposed crate/module/file map and exact commands for subsequent tasks. Keep it minimal and compatible with the actual repository.

## Non-goals

- No Rust code, Cargo manifests, dependencies, service API, database schema, migrations, Worker or deployment changes.
- Do not create a substitute filesystem library.
- Do not select an alternate library without Owner review if RoomKit cannot meet the baseline.

## Acceptance criteria

- Repository state and current branch are recorded.
- Actual RoomKit version/commit, license and API are verified from source or authoritative package metadata.
- A requirement-to-upstream-capability matrix identifies native, adapter-required and unsupported properties.
- Security gaps are explicit; no unsupported guarantee is presented as implemented.
- A minimal implementation sequence for Tasks 01–05 is provided.
- No production files are modified.

## Execution prompt

~~~text
You are implementing Idevance Cognition. Execute only RoomKit Filesystem V1 Task 00 — Repository and Upstream Audit.

First read AGENTS.md. Then read the central architecture baseline and KB V1 baseline linked in the taskbook. Inspect the actual repository and actual RoomKit Tools upstream source/package. Do not assume the repository already has Rust code or that RoomKit has any capability until verified.

This is an audit-only task. Do not modify production files, create manifests, add dependencies, or begin implementation. Verify exact crate/version/commit, license, APIs, Workspace semantics, revision behavior, path safety, symlink/hard-link/special-file behavior, atomic writes, and bounded read/search capabilities. Separate upstream guarantees from adapter responsibilities.

Return the completed requirement-to-capability matrix, blockers, minimal file/module plan, exact commands and evidence, and a clear GO/BLOCKED recommendation for Task 01. If RoomKit cannot safely satisfy a mandatory requirement, stop and explain; do not silently substitute another library.

Stop after Task 00. Do not execute later taskbooks.
~~~
