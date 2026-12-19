# RoomKit Filesystem V1 — Task 05: Consolidated Security Verification

- Status: Execute only after Tasks 01–04 are DONE and reviewed
- Depends on: Tasks 01–04

## Objective

Perform a consolidated audit of the completed shared filesystem component. Fix all known defects in one remediation pass before rerunning the full test suite, then produce implementation evidence.

## Required verification

1. Review every public API/call path for Workspace-root escape, absolute/parent paths, symlink races, hard links, special files and root deletion.
2. Verify every existing-file mutation requires expected_revision; no force mode exists.
3. Verify same-Workspace mutations serialize and independent Workspaces remain independent.
4. Verify atomic replacement and failure cleanup.
5. Verify UTF-8 and 1 MiB enforcement on read/write/edit.
6. Verify list/glob/grep pagination and response/memory/deadline bounds.
7. Verify move/delete and directory snapshot revalidation.
8. Verify audit events cannot be supplied or modified by LLM and are emitted only for successful mutations.
9. Verify filesystem component has no Git, CUT lifecycle, Task, approval, publication, DB or shell authority.
10. Review dependency tree for accidental RoomKit Agent framework or unnecessary dependencies.
11. Run formatting, lint/clippy with warnings denied where repository conventions permit, unit, integration and security tests.
12. Inspect actual command output and test reports. Do not rely on GitHub Actions as substitute for local test evidence.

## Defect handling

- Batch all known defects into one repair pass.
- After repair, rerun the complete relevant test suite and consolidated audit.
- Do not weaken tests or skip failing tests.
- If a requirement cannot be met safely on a supported platform, mark BLOCKED/PARTIAL and describe the platform limitation. Do not silently downgrade security.

## Deliverables

- Implementation evidence report under repository's permitted implementation-evidence location, or concise report in task completion output if no evidence convention exists.
- Requirement-to-code-to-test traceability matrix.
- Exact dependency version and license.
- Exact local commands and results.
- Explicit limitations and unsupported platform cases.
- Final statement whether component is ready for later service Worker integration.

## Acceptance criteria

- All required tests pass locally.
- Security requirements map to concrete code and tests.
- No unsupported guarantees are claimed.
- No service APIs, DB schemas, migrations or domain lifecycle are added incidentally.
- Result is a reusable shared filesystem component only, not a fourth cognition authority.

## Execution prompt

~~~text
Execute only RoomKit Filesystem V1 Task 05 — Consolidated Security Verification.

Read all governing docs and task reports. Audit the completed implementation against every RoomKit filesystem requirement. Batch all known defects into one remediation pass, then rerun the full relevant local test suite and consolidated security audit. Do not weaken tests or substitute GitHub Actions for local test evidence.

Produce a requirement-to-code-to-test matrix, dependency/license record, exact commands/results, platform limitations, and a final readiness assessment for later KB/PC/ProjC Worker integration. Do not invent missing Workers, APIs, database schemas or migrations. Stop after Task 05.
~~~
