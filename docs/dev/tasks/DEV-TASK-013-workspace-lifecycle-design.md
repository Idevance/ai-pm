# DEV-TASK-013 — Design Repository and Task Workspace Lifecycle

- Status: Proposed; dependent on DEV-TASK-012 and owner review
- Goal: DEV-GOAL-001
- Requirement: DEV-REQ-002
- Work Item: DEV-WI-002
- Task Type: DESIGN
- Target: luqizheng/ai-pm architecture/development docs
- Authorization: design proposal only; no implementation or cross-project contract change

## Objective

Design a reproducible, isolated lifecycle for persistent Repository Clones and per-Task Git Worktrees, including creation, continuation, handoff, retention and safe cleanup.

## Scope

- Define Repository, Clone, Workspace/Worktree, Task, Run and Runner execution associations.
- Define Base Branch/Base Commit selection and immutable Base SHA recording.
- Define workspace creation, reuse, same-Task continuation, branch ownership, parallel execution and completion handoff.
- Define manifest fields and authoritative ownership.
- Define workspace state machine, recovery, orphan detection and retention.
- Define safe cleanup eligibility and preconditions.
- Define audit events, cleanup reports and failure/partial-cleanup handling.
- Evaluate disk monitoring policy and configurable thresholds without turning pressure into authorization.

## Non-goals

- No implementation or runtime contract changes.
- No destructive Git operations or workspace deletion.
- No fixed threshold/retention policy unless owner-approved.
- No assumption that all target platforms support identical Git operations.

## Execution plan

1. Consume DEV-TASK-012 evidence.
2. Draft domain model and lifecycle/state machine.
3. Specify Git operations and concurrency invariants.
4. Specify manifest and recovery semantics.
5. Specify cleanup eligibility and audit requirements.
6. Evaluate edge cases and platform constraints.
7. Submit alternatives and open decisions for owner review.

## Acceptance criteria

- Repository Clone and Task Worktree lifecycles are distinct.
- Each independent Task has isolated writable workspace and recorded Base SHA.
- Same-Task continuation is explicit and safe.
- Parallel tasks cannot silently share a writable checkout or branch.
- Uncommitted/unpushed/unaccepted work is protected.
- State transitions, recovery, cleanup eligibility and audit are specified.
- Design is consistent with actual AI-PM/SEM/Runner ownership found in discovery.
- No implementation occurs.

## Deliverables

- Architecture/design proposal with entity relationships, lifecycle diagrams, invariants, manifest proposal, failure handling and alternatives.
- Open decisions requiring owner approval.
- Harness delivery report.

## Dependencies and stop conditions

Depends on DEV-TASK-012. Stop if current approved architecture conflicts with the proposed design; document the conflict rather than changing the contract.

## Follow-up

Any implementation must be separately planned and authorized after design review.
