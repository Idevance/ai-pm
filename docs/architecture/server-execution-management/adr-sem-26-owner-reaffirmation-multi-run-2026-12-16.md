# ADR-SEM-26 Owner Reaffirmation — Multi-Run Admission on One Computer

- Date: 2026-12-16
- Repository: Idevance/ai-pm
- Related decision: [Idevance Owner Decision DEV-DECISION-008](https://github.com/Idevance/dev-ai-om/blob/main/docs/dev/decisions/DEV-DECISION-008-multi-task-parallel-execution.md)
- Status: **Owner reaffirmed — architecture direction; provider contract reconciliation pending**
- Authority: Design clarification only. No implementation, schema migration, protocol freeze, test execution, merge, release, or deployment authorization.

## 1. Decision

The Owner selects multiple independent Task/Run executions concurrently on the same Computer for Idevance V1. The prior "one active execution slot per Computer" constraint is superseded.

This reaffirms the resource-aware same-PC concurrent Run admission direction already recorded as ADR-SEM-26 in the SEM architecture consistency review and testing/acceptance design. It does not mean ADR-SEM-26 implementation or acceptance is complete.

## 2. Required behavior

- SEM evaluates fresh Runner resource telemetry and Task resource profiles.
- Capacity reservations are atomic and scoped to dispatch operation plus Run+Generation before Platform Claim.
- Ambiguous Claim outcomes retain the reservation and recover with the same idempotency key.
- Stale/unknown telemetry blocks new dispatch only; it does not terminate or invalidate active Runs.
- Reservations are released only after definitive Claim rejection or safe terminal/termination handling.
- Runner Supervisor supervises multiple independent execution process trees and their independent Workspaces.
- Each Run Attempt owns its own execution Workspace, Git Worktree per repository, branch, Harness Session, process identity, and durable journal.
- The default of one active execution instance per Task remains unchanged.
- No two active executions may share a writable Worktree or execution Workspace.

## 3. Transport reconciliation

ADR-SEM-26's historical resource-report wording refers to WSS. The current SEM↔Runner V1 transport decision is HTTP POST/JSON with SEM-held HTTP long-poll. Therefore, the resource-report and reservation semantics remain the design intent, but the concrete HTTP V1 message/schema representation must be reconciled by SEM as protocol provider before protocol freeze. Do not reintroduce WSS as a fallback or assume the historical transport text is still normative.

## 4. Acceptance requirements

- Concurrent claim/reservation race tests prove no oversubscription and exactly-once Run claim.
- Two or more independent Tasks can execute on one Computer with separate Workspace/process/session identities.
- Resource exhaustion queues/rejects new admissions without disturbing active work.
- Telemetry staleness blocks only new admissions.
- Restart/replay reconciles each execution independently and never launches duplicate Harness processes.
- Windows and Linux must each provide their own process-containment, journal, Workspace-isolation, and sustained-load evidence.
- Resource profile defaults, thresholds, fairness, and reservation reconciliation must be documented and calibrated before production enablement.

## 5. Scope boundary

This note records the Owner's selection of concurrent same-Computer execution and the relationship to ADR-SEM-26. It is not a wire/API/schema specification and does not grant implementation or production authorization.
