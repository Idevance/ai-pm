# DEV-TASK-012 — Investigate Current Repository and Workspace Lifecycle

- Status: Proposed; not yet dispatched
- Goal: DEV-GOAL-001
- Requirement: DEV-REQ-002
- Work Item: DEV-WI-002
- Task Type: DISCOVERY
- Targets: luqizheng/ai-pm, luqizheng/smark-sem, luqizheng/smark-window-runner, luqizheng/smark-linux-runner, luqizheng/smark-mcp
- Authorization: read-only discovery only; no cross-repository writes

## Objective

Determine how repositories, clones, branches, workspaces, Git Worktrees, Task execution directories, Runner leases/processes and cleanup currently work across AI-PM, SEM, Runner and MCP. Establish actual ownership and gaps before designing a lifecycle contract.

## Scope

- Inspect existing Git clone/workspace creation, reuse, isolation and cleanup code/config/docs.
- Trace Task/Run/Runner project identity and workspace associations.
- Inspect concurrency, cancellation, restart/recovery, active process/lease and failure handling.
- Inspect disk monitoring and cleanup behavior, if any.
- Identify persistence, manifest, audit and authorization mechanisms.
- Record repository/branch/commit evidence and distinguish current implementation from plans.

## Non-goals

- No code/config/schema/protocol changes in any repository.
- No cleanup, deletion, reset, clone or worktree mutation.
- No PR creation/merge, deployment or release.
- No assumption that a documented feature is implemented.

## Execution plan

1. Read each target repository's AGENTS and architecture/operating docs.
2. Trace AI-PM dispatch through SEM and Runner workspace lifecycle.
3. Compare Windows/Linux behavior and identify platform-specific gaps.
4. Build a responsibility and capability matrix.
5. Identify failure modes, safety gaps, dependencies and design questions.

## Acceptance criteria

- Findings cite exact repository, branch/commit, files/symbols and tests where possible.
- Repository Clone, Task Worktree, Runner execution workspace and process/lease are distinguished.
- Active execution, uncommitted changes, unpushed commits and delivery state protections are verified rather than assumed.
- AI-PM authorization vs Runner enforcement responsibilities are accurately mapped.
- Cross-platform differences and unknowns are explicit.
- No target repository is modified.

## Deliverables

- Read-only discovery report with capability matrix, sequence diagrams/tables, evidence and prioritized gaps.
- Suggested design questions for DEV-TASK-013 and DEV-TASK-014.
- Harness delivery report.

## Stop conditions

Stop if read access is unavailable, a destructive test would be needed, or any action would mutate a target repository or workspace.
