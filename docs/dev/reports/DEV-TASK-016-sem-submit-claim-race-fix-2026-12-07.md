# DEV-TASK-016 — SEM Submit / Run Claim 竞态修复报告

- Date: 2026-12-07
- Repository: luqizheng/ai-pm
- Base: master @ 8b3cdf4e997baa0d9f6acb77d38ed93b1cf902d1
- Branch: fix/dev-task-016-sem-submit-claim-fence
- Status: Implementation committed; PostgreSQL/CI validation pending
- Authorization: Human authorization received 2026-12-07
- Scope: F-02 only; no merge/deploy/release

## 1. Root cause

SEM dispatch persists `sem_request_id` and commits before calling the external SEM submit port. The Run is not marked `executor_kind='sem'` until the external call returns acceptance. The Model A and Model B claim SQL previously excluded SEM-owned Runs only by `executor_kind`, so both could claim the reserved Run during this interval.

## 2. Implementation

- Add `sem_request_id IS NULL` to all four Model A / Model B candidate-discovery and locked-requery predicates.
- Bind the acceptance update to the exact `sem_request_id`, preventing a stale or mismatched submit response from attaching ownership to a different reservation.
- Preserve the same request id after submit failure. The id remains a reservation because a transport error does not prove SEM rejected the request; clearing it could permit a competing executor while SEM may already have accepted the execution.

## 3. Regression coverage

- Deterministic Model A and Model B tests hold the SEM submit port after the request-id transaction commits and assert both claim paths are refused.
- Assert the refused claims do not create a lease, increment generation, change Task status, or write claim audit/events.
- After the blocked submit is released, assert SEM ownership and submitted audit/event are recorded.
- Extend the failure/retry test to assert the request-id reservation fences both claim surfaces before retry.
- Existing accepted-SEM cancellation/release-sweep coverage remains in the suite.

## 4. Validation

Pending execution of the targeted PostgreSQL integration tests and GitHub Actions checks. No test pass is claimed in this report until evidence is available.

## 5. Boundaries

No schema migration, protocol, Runner, SEM architecture, F-03 dual-control-plane, merge, deployment or release change is included.
