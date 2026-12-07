# DEV-TASK-016 — Fix SEM Submit / Run Claim Concurrency Race

- Status: Implementation in progress; validation pending
- Goal: DEV-GOAL-001
- Task Type: IMPLEMENTATION
- Repository: luqizheng/ai-pm
- Base: master @ 8b3cdf4e997baa0d9f6acb77d38ed93b1cf902d1
- Branch: fix/dev-task-016-sem-submit-claim-fence
- Authorization: Human authorization received 2026-12-07 in the project conversation
- Related evidence: DEV-TASK-015 readiness audit; PR #38 deterministic race reproduction

## Objective

Prevent Model A and Model B from claiming a delivery Run after SEM dispatch has durably reserved its idempotency request but before the external SEM submit call returns acceptance. Ensure acceptance is recorded only against the exact reserved request id.

## Authorized scope

1. Add `sem_request_id IS NULL` to every Model A / Model B claim candidate discovery and locked re-query predicate.
2. Bind SEM acceptance persistence to the exact persisted `sem_request_id`.
3. Preserve the idempotency key across submit failures and retries; a non-null request id remains reserved while acceptance is uncertain.
4. Convert PR #38's deterministic Model A and Model B interleaving cases into regression tests that assert claims are refused and SEM acceptance is recorded.
5. Extend submit failure/retry coverage to assert both claim surfaces remain fenced while retry is pending.
6. Retain and verify existing post-acceptance cancellation/release-sweep behavior.
7. Run targeted PostgreSQL integration tests and repository CI checks; record exact evidence and limitations.

## Explicit non-goals

- No SEM architecture refactor or new dispatch protocol.
- No Runner implementation or integration.
- No MCP protocol changes.
- No database migration or schema change.
- No F-03 dual-control-plane / dead-switch cleanup.
- No merge, deployment, release, or production operation.

## Invariants

- A Run with a non-null `sem_request_id` is reserved for the SEM submit/retry path and cannot be claimed by Model A or Model B.
- A submit error does not clear the request id: the remote outcome may be ambiguous, and retry must reuse the same idempotency key.
- SEM acceptance is attached only when the persisted request id matches the request id used for the submit.
- Claim lease, generation, Task status, audit and event writes remain unchanged for a refused claim.
- Existing cancellation of an accepted SEM Run continues to use the terminal release sweep.

## Acceptance criteria

- [ ] Model A cannot claim a Run while its SEM submit is blocked after request-id commit.
- [ ] Model B cannot claim the same Run in the equivalent deterministic window.
- [ ] Both cases assert no lease, no generation increment, no Task state transition, and no claim audit/event.
- [ ] After SEM accepts, the Run is marked SEM-owned and the submitted audit/event are present.
- [ ] Failed submit retains the same request id; both claim paths remain fenced during retry.
- [ ] Existing accepted-SEM cancellation/release compensation tests remain passing.
- [ ] Targeted PostgreSQL tests pass without sleep-based timing assumptions.
- [ ] CI results and any skipped/unavailable checks are reported accurately.

## Stop conditions

Stop and report if the implementation requires schema/protocol changes, cannot preserve the existing lock order, changes unrelated claim semantics, or exposes an unresolved ambiguity in cancellation/acceptance ownership. Do not expand scope without human approval.
