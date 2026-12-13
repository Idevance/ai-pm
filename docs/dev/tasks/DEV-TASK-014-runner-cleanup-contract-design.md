# DEV-TASK-014 — Design Runner Cleanup Authorization and Protocol

- Status: Proposed; dependent on DEV-TASK-012 and DEV-TASK-013
- Goal: DEV-GOAL-001
- Requirement: DEV-REQ-002
- Work Item: DEV-WI-002
- Task Type: DESIGN
- Targets: AI-PM ↔ Runner contract (SEM coordination where evidence requires)
- Authorization: protocol/design proposal only; no code or protocol freeze

## Objective

Specify how AI-PM authorizes workspace cleanup and how Runner validates and executes that authorization safely, including disk-pressure handling, reporting and failure recovery.

## Scope

- Define AI-PM cleanup decision/authorization record: target identity, eligibility, reason, policy version, expiry/nonce or equivalent replay protection, allowed operation and audit correlation.
- Define Runner-side validation and refusal conditions.
- Define how Runner verifies no active process, lease, Task/Run, uncommitted change, unpushed commit or protected delivery state remains.
- Define disk pressure observation, candidate reporting, eligible-only scheduling and emergency behavior.
- Define cleanup result/report, partial failure, retries, idempotency and audit events.
- Define trust boundaries and protocol ownership across AI-PM, SEM and Runner.
- Consider Windows/Linux implementation differences and unavailable signals.

## Non-goals

- No implementation in AI-PM, SEM or Runner.
- No wire-protocol freeze, security claims or certificate/TLS scope expansion.
- No automatic cleanup authorization based only on disk pressure.
- No deletion/reset/clean execution.

## Execution plan

1. Consume DEV-TASK-012 and DEV-TASK-013 findings/design.
2. Define authorization lifecycle and protocol messages.
3. Threat-model replay, stale authorization, identity confusion, race conditions and partial failure.
4. Define Runner refusal and fail-closed behavior.
5. Define observability, audit and operator-visible reporting.
6. Present options and unresolved owner decisions.

## Acceptance criteria

- Runner cannot initiate cleanup without a valid, scoped AI-PM authorization.
- Disk pressure cannot override the authorization gate.
- Authorization is bound to exact workspace/repository/task identity and permitted operation.
- Runner revalidates safety conditions immediately before deletion and refuses on uncertainty.
- Concurrent Task execution and cleanup races are addressed.
- Partial failures and retries are safe and auditable.
- Windows/Linux capability differences are explicit.
- No protocol or implementation is changed.

## Deliverables

- AI-PM ↔ Runner cleanup contract proposal, message/state definitions, trust-boundary analysis, refusal matrix and test scenarios.
- Open decisions requiring owner approval.
- Harness delivery report.

## Dependencies and stop conditions

Depends on DEV-TASK-012 and DEV-TASK-013. Stop if the design requires changing existing security/identity/dispatch contracts; report the required decision and do not silently expand scope.

## Follow-up

Implementation and protocol adoption require separate owner-approved Tasks after design review.
