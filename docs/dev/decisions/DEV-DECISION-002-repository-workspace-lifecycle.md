# DEV-DECISION-002 — Repository Reuse, Task Worktree Isolation and Authorized Cleanup

- Status: Owner-confirmed working direction; formal architecture approval pending
- Date: 2026-12-07
- Goal: DEV-GOAL-001
- Related Requirement: DEV-REQ-002
- Related Work Item: DEV-WI-002

## Agreed working direction

1. Reuse a persistent Repository Clone where practical; do not clone afresh for every Task.
2. Give each independently executing Task its own writable Git Worktree and exact recorded Base Commit SHA.
3. Allow same-Task continuation to reuse its workspace only through an explicit continuation decision.
4. AI-PM owns workspace lifecycle policy, retention and cleanup authorization.
5. Runner performs disk monitoring, candidate inspection and cleanup only for objects explicitly eligible and authorized by AI-PM.
6. Disk pressure does not override authorization and does not permit deletion of active, uncommitted, unpushed or unaccepted work.
7. Cleanup must verify execution state, worktree state, delivery/review state and retention, and produce an audit report.
8. Repository Clone removal is lower priority than safe Worktree cleanup and requires separate eligibility.

## Candidate operational policy (not yet approved as fixed defaults)

- Periodic inspection plus disk-pressure-triggered inspection.
- Candidate pressure bands discussed: 70% lightweight inspection, 80% warning/eligible cleanup, 90% urgent eligible cleanup.
- These values are examples only. Exact thresholds, retention windows, priority and host-specific behavior require discovery and design.

## Explicit non-decisions

- No final Workspace Manifest schema.
- No final AI-PM ↔ Runner API/protocol.
- No fixed retention periods or disk thresholds.
- No automatic cleanup of protected work.
- No implementation, destructive cleanup or cross-repository changes are authorized by this record.

## Governance

This is a development working decision derived from owner discussion, not yet a formal architecture decision. Any changes to authoritative product/architecture contracts must go through the repository's existing approval process.
