# DEV-DECISION-001 — Conversation as a Source of Governed Work

- Status: Owner-confirmed working direction; formal product/domain approval pending
- Date: 2026-12-07
- Goal: DEV-GOAL-001
- Related Requirement: DEV-REQ-001
- Related Work Item: DEV-WI-001

## Decision

AI-PM treats Conversation as an interaction and context source, not as a Task or Work Item. AI-PM should identify and maintain typed candidate domain objects from conversations, including Requirements, Decisions, constraints, findings, risks, Work Items and Tasks, with source provenance and lifecycle state.

Work Item is a unified registration/relationship/activity layer, not a parent container for Tasks. Tasks remain independently trackable execution contracts and are created only when there is concrete work to dispatch, own and accept.

## Governance

- Draft/proposed extraction is allowed only within the authorized Goal scope.
- Formal confirmation and approval remain human-controlled.
- Confidence, repeated agent statements or successful extraction do not confer authority.
- Existing records should be reconciled and linked rather than duplicated.
- This record captures the agreed working direction; formal product semantics and architecture changes must follow the existing governance process and be recorded in the authoritative product/architecture locations.

## Rationale

A chat-to-Task-only model loses Requirements, decisions, constraints, evidence and unresolved questions, while creating excessive Tasks from ordinary discussion. A typed, provenance-preserving model lets AI-PM manage work without turning every conversation into an execution unit.
