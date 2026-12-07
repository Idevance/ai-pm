# DEV-REQ-002 — Repository and Task Workspace Lifecycle Management

- Status: Proposed
- Goal: DEV-GOAL-001
- Work Item: DEV-WI-002
- Source: 2026-12-07 project-owner discussion

## Requirement

AI-PM and its execution infrastructure must manage Git repositories and Task workspaces safely across repeated and parallel Task executions, while preserving reproducibility, isolation and user work.

## Required behavior

1. Reuse a persistent local Repository Clone where appropriate; do not delete and re-clone for every Task.
2. Create a separate writable Git Worktree for each independently executing Task, based on an explicitly recorded Base Branch and exact Base Commit SHA.
3. Do not share a writable working directory between different Tasks. Same-Task continuation may reuse its existing workspace through an explicit continuation decision.
4. Record workspace identity, repository/task association, path, branch, base commit, current head, timestamps and lifecycle/cleanup state in a durable manifest or equivalent authoritative record.
5. Avoid destructive reset/clean operations as routine initialization. Preserve uncommitted changes and unpushed commits unless an explicit, authorized recovery or cleanup action says otherwise.
6. AI-PM owns lifecycle policy, retention decisions and cleanup authorization. Runner performs host-level monitoring, validation and the authorized cleanup operation; Runner cannot independently infer Task completion or discard work.
7. Disk pressure can trigger inspection and cleanup of already eligible workspaces, but cannot grant permission to delete otherwise protected work.
8. Cleanup must check active execution/lease/process state, uncommitted changes, unpushed commits, delivery/review/acceptance state and retention policy; record an auditable cleanup report.
9. Repository Clone removal is a last-resort operation, separate from Worktree cleanup, and requires recoverability and explicit eligibility.
10. Retention thresholds and scheduling are configurable policy, not hard-coded authorization rules.

## Acceptance criteria

- Two Tasks on the same repository receive isolated worktrees with explicit, reproducible base commits.
- A Task can resume its own workspace without affecting another Task.
- Concurrent Task operations cannot silently share or overwrite one writable checkout.
- Active, uncommitted, unpushed or not-yet-accepted work is protected from automatic cleanup.
- Runner rejects cleanup requests without valid AI-PM authorization and reports why.
- Disk-pressure handling cleans only eligible objects and does not bypass authorization.
- Cleanup actions are auditable and preserve enough metadata to understand what was removed and why.
- Repository Clone and Task Worktree lifecycles are represented separately.

## Constraints and non-goals

- This requirement does not select a final database schema, Runner API, Git library or host-specific implementation.
- Initial discussion values such as 70/80/90 percent disk thresholds are examples for investigation, not approved fixed defaults.
- This requirement does not authorize changes to SEM, Runner or AI-PM runtime code.
