# DEV-TASK-010 — Investigate Current Conversation-to-Work Capabilities

- Status: Proposed; not yet dispatched
- Goal: DEV-GOAL-001
- Requirement: DEV-REQ-001
- Work Item: DEV-WI-001
- Task Type: DISCOVERY
- Target: luqizheng/ai-pm
- Authorization: DEV-GOAL-001 permits investigation/planning; read-only scope only

## Objective

Establish an evidence-based map of existing AI-PM capabilities relevant to Conversation, Requirement, Decision/ADR, Work Item, Task, provenance, approvals and conversation context. Identify what exists, what is partial, what is designed only and what is missing.

## Scope

- Inspect relevant domain models, application services, API/MCP surfaces, persistence, frontend flows and docs.
- Trace current relationships and lifecycle transitions among Conversation, Goal, Requirement, Work Item, Task and Decision/ADR.
- Identify existing extraction, proposal, confirmation, deduplication, source provenance and approval gates.
- Record concrete code/doc references and tests.

## Non-goals

- No code, schema, migration, API, MCP or UI changes.
- No new product behavior or architecture decisions.
- No creating or approving runtime business objects.

## Execution plan

1. Read root AGENTS.md and current development/product/architecture guidance.
2. Locate the relevant domain objects and trace their write/read paths.
3. Inspect tests and existing docs for lifecycle/authorization evidence.
4. Build a capability matrix: implemented, partial, documented-only, absent, unknown.
5. Identify contradictions, risks and questions; recommend bounded design follow-up.

## Acceptance criteria

- Every material finding has a file/symbol/test/document reference.
- The capability matrix distinguishes implementation evidence from documentation intent.
- Current approval and provenance guarantees are described accurately.
- Gaps are prioritized by impact and dependency.
- No files are modified.

## Deliverables

- Discovery report under docs/dev/reports/ or docs/dev/evidence/ (location to be confirmed before writing).
- Source references, unresolved questions and design recommendations.
- Execution/delivery report using the Harness Task Dispatch Contract.

## Allowed / prohibited operations

Allowed: read-only repository inspection, search, test inspection and reporting in the authorized documentation location once confirmed.

Prohibited: source changes, test changes, schema/API changes, PR merge, deployment, release or scope expansion.

## Dependencies and stop conditions

No prerequisite Task. Stop and report if investigation requires access beyond the authorized repository/read-only scope or if authoritative product/architecture decisions are needed to interpret conflicting sources.

## Follow-up

Results inform DEV-TASK-011. This Task does not authorize implementation.
