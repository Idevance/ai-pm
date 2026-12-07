# DEV-TASK-011 — Design the Conversation-to-Work Intelligence Model

- Status: Proposed; dependent on DEV-TASK-010 and owner review
- Goal: DEV-GOAL-001
- Requirement: DEV-REQ-001
- Work Item: DEV-WI-001
- Task Type: DESIGN
- Target: luqizheng/ai-pm
- Authorization: design proposal only; formal product/domain approval remains human-controlled

## Objective

Produce a coherent design for converting conversation context into governed, provenance-preserving candidate domain objects and actionable work, without treating conversation as Task or creating duplicate/excessive Tasks.

## Scope

- Define the conversation/message/source provenance model and extraction lifecycle.
- Define typed candidates and distinctions among facts, assumptions, inferences, proposals, confirmed decisions and unresolved questions.
- Define reconciliation, deduplication, conflict handling and updates to existing records.
- Define relationships among Goal, Requirement, Decision/ADR, Work Item, Task, evidence and approvals.
- Define when to create a Task and when to retain discussion as context only.
- Define human confirmation/approval gates and failure/uncertainty handling.
- Identify UI/interaction implications and phased delivery options.

## Non-goals

- No implementation, schema migration or API/UI modification.
- No bypass of formal approval or architecture governance.
- No autonomous Goal creation or scope expansion.

## Execution plan

1. Consume DEV-TASK-010 findings.
2. Map existing concepts and approved domain semantics.
3. Draft lifecycle/state transitions, relationships and decision rules.
4. Evaluate edge cases: repeated discussion, contradictory messages, partial context, multiple Goals, stale decisions and no actionable work.
5. Document alternatives, trade-offs, open decisions and acceptance scenarios.
6. Submit for owner review before any implementation Task is proposed.

## Acceptance criteria

- Conversation, Requirement, Decision, Work Item and Task semantics are distinct and consistent with existing rules.
- Every extracted candidate has traceable provenance and explicit lifecycle/authority state.
- Deduplication and conflict behavior is specified.
- Task creation follows independent dispatch/ownership/acceptance/lifecycle criteria.
- Human approval gates are explicit and testable.
- Design separates confirmed decisions from options requiring owner approval.
- No implementation is performed.

## Deliverables

- Design document under docs/product/ or docs/architecture/ as determined by the applicable governance process.
- Lifecycle/state diagrams or tables, relationship model, edge cases, acceptance scenarios and open decision list.
- Harness delivery report.

## Dependencies and stop conditions

Depends on DEV-TASK-010. Stop if the design requires changing an already-approved domain contract or architecture decision; present the conflict and options for human decision.

## Follow-up

Only after owner review may bounded implementation Tasks be proposed.
