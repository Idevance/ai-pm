# DEV-REQ-001 — Conversation-to-Work Intelligence

- Status: Proposed
- Goal: DEV-GOAL-001
- Work Item: DEV-WI-001
- Source: 2026-12-07 project-owner discussion
- Priority: Foundational product capability; sequencing subject to Planner assessment

## Requirement

AI-PM must turn project conversations into traceable, governed project work without treating every conversation or message as a Task.

AI-PM must understand conversation context and identify candidate:
- Requirements and requirement changes;
- Design decisions, constraints, assumptions and unresolved questions;
- Risks, dependencies, findings and evidence;
- Work Items and independently actionable Tasks;
- links to the originating Goal, Conversation, source messages and supporting evidence.

## Required behavior

1. Conversation remains an interaction/context container; it is not itself a Task or Work Item.
2. Extracted objects retain provenance to the originating conversation and relevant message/source evidence.
3. Distinguish confirmed facts, owner-confirmed decisions, proposals, assumptions, inferences and unresolved items.
4. Create or update draft/proposed objects within the explicitly authorized Goal scope; deduplicate and reconcile with existing objects rather than blindly creating duplicates.
5. Work Item remains a unified domain registration/relationship/activity layer, not a parent container for Tasks. Requirement, Task, Decision/ADR and other objects retain their own semantics and lifecycle.
6. A Task is created only when there is a concrete, independently trackable work contract. A Task may contain multiple steps; split only when steps are independently dispatchable/owned/accepted or have independent lifecycles.
7. Formal confirmation, approval, architecture decisions, permission changes and final acceptance remain subject to their human approval gates. Agent extraction or confidence scores never constitute approval.
8. Changes to existing Requirements/Decisions must preserve history, provenance and reviewability.

## Acceptance criteria

- Given a conversation containing a need, a design choice and an open question, AI-PM proposes distinct typed records and preserves their source links.
- A conversation with no actionable work does not generate artificial Tasks.
- Repeated discussion updates/links an existing candidate instead of creating duplicate objects.
- Proposed content is not represented as formally approved.
- Task decomposition follows the independent-dispatch/lifecycle rule.
- Human approval gates remain enforceable and cannot be bypassed by automatic extraction.
- The resulting Goal → Requirement / Decision → Work Item / Task → execution/evidence relationships are navigable and auditable.

## Constraints and non-goals

- This requirement does not prescribe a particular LLM, extraction pipeline, database schema or UI.
- It does not authorize autonomous creation of a new Goal, scope expansion, architecture approval or execution outside existing authorization.
- It does not imply that the current runtime already implements this capability.

## Originating discussion

The 2026-12-07 discussion used the Repository / Worktree / Runner cleanup conversation as an example and identified Conversation-to-Work Intelligence as a core AI-PM capability, not merely a chat-to-Task converter.
