# DEV-TASK-019 — Design SEM Reservation-Window Liveness and Cancellation Semantics

- Status: DESIGN_COMPLETE_WITH_OPEN_DECISIONS
- Design report: `docs/dev/design/DEV-TASK-019-sem-reservation-liveness-cancellation-design-2026-12-07.md` (design branch `design/dev-task-019-sem-reservation-liveness`)
- Completion note (2026-12-07): executed against master @cfb75f64 / smark-sem @4c4bce7; verdict and OPEN decisions 1-8 in report §15.
- Revision note (2026-12-07, R1): independent review returned `REVISE_REQUIRED` (NotFound ≠ permanent nonexistence: an in-flight submit can create an SEM execution after a 404-based `sem_released_at` finalize). Revision report: `docs/dev/design/DEV-TASK-019-R1-late-acceptance-release-linearization-design-2026-12-07.md` — D1/D4 kept, D2 amended, D3's NotFound-final semantics superseded, plus one newly enumerated write point (`cancel_run` inline NotFound). Recommended protocol: SEM request-ledger tombstone (`inbox.cancelled_at` + cancel-by-request endpoint); interim AI-PM-only discipline: NotFound never finalizes.
- Revision note (2026-12-07, R2): focused revision of R1 B-min — R1's tombstone safety theorem implicitly assumed P* (each execution_id submitted by at most one request_id), which no constraint backs (inbox.execution_id not unique in 0001; ai-pm sem_request_id not unique in 0060). Revision report: `docs/dev/design/DEV-TASK-019-R2-execution-identity-uniqueness-tombstone-linearization-design-2026-12-07.md` — adopts `inbox.execution_id` UNIQUE as B-min's second uniqueness domain (tombstone occupies the execution slot = domain-wide fence); foreign-key/same-execution submits ruled protocol errors (409 `EXECUTION_ALREADY_REQUESTED` / `REQUEST_EXECUTION_MISMATCH`, silently-202Accepted removed; ai-pm `IdempotencyConflict` port variant becomes live). R2 safety theorem (execution-domain, no caller-discipline premises) supersedes R1's. R1 theorem may be marked established only after SEM migration 0006 (cancelled_at + unique index) plus the real-PostgreSQL concurrency suite (P1..P10) land. R1-OPEN-3 closed; 3 new R2-OPEN.
- Goal: DEV-GOAL-001
- Task Type: DESIGN
- Repository of record: luqizheng/ai-pm
- Planning branch: planning/dev-task-019-020-sem-followups
- Baseline: ai-pm master @ cfb75f644133ad30f137cf4ea00bd1893d0e25b1 (PR #42 merge)
- Related: DEV-TASK-016, DEV-TASK-017, DEV-TASK-018, DEV-TASK-020; findings F-017-1, F-017-2, F-017-3
- Dependency: **Satisfied** — DEV-TASK-020 completed at `luqizheng/ai-pm` commit `1e91cfd1ceb6a6fb99c67573d41490b9bf7336b4`; report: `docs/dev/reports/DEV-TASK-020-ai-pm-sem-idempotency-discovery-2026-12-07.md` (verdict `SAFE_WITH_CONSTRAINTS`).
- Authorization: User requested continuation after PR #42 merge; this Task authorizes design and read-only code investigation only.

## Objective

Produce a minimal, internally consistent design that closes the three SEM reservation-window liveness/cancellation follow-ups discovered by DEV-TASK-017, without weakening the F-02 claim fence or introducing a parallel execution lifecycle.

## Findings in scope

- F-017-1 — A queued Run with persisted `sem_request_id` and `executor_kind IS NULL` is fenced from Model A/B claims but REST cancellation currently rejects it; submit failures do not advance retry attempts or backoff, causing an unbounded hot retry loop. Include deterministic/permanent failures (e.g. validation/rejection) as well as transient and ambiguous failures in the retry classification.
- F-017-2 — A reserved Run may become ineligible for SEM dispatch after its Task leaves `ready`; because the claim fence excludes it and REST cancellation rejects it, the Run may remain queued indefinitely. The owning Task's terminalization path must be examined for atomic cleanup opportunities.
- F-017-3 — No deterministic test covers cancellation while SEM submit is in flight and acceptance has not yet been observed. The current behavior can return 409 during this window; if acceptance later lands, a second cancellation may be needed.
- DEV-TASK-020 payload constraint — SEM currently deduplicates by `request_id` but does not compare payloads: same-key/different-payload requests return 202 Duplicate and silently retain the first accepted execution row. AI-PM currently reconstructs prompt content from live Task title/description on each retry. The design must ensure a persisted request identity is always coupled to an immutable semantic request body (or explicitly justify a safer alternative); never rely on SEM returning 409 to detect payload drift. The current server implementation does not emit that 409 on the submit path.
- DEV-TASK-020 replay finding — Same-key retries converge to one SEM execution row; this proves row-creation replay safety, not end-to-end exactly-once Harness execution. Keep that distinction explicit.

## Authorized scope

1. Read current code at execution-time master HEAD; do not rely solely on DEV-TASK-017 line numbers because PR #42 has since merged.
2. Trace Run reservation, submit, retry, acceptance persistence, Model A/B claim fencing, REST cancellation, Task status transitions, project archive cancellation, SEM release, and terminal release sweep.
3. Incorporate DEV-TASK-020's verified same-key replay and payload immutability findings.
4. Define explicit lifecycle behavior for:
   - transient submit failures and ambiguous outcomes;
   - deterministic/permanent submit rejections versus retryable failures;
   - retry backoff, retry budget, and exhausted/paused handling;
   - user cancellation before submit, during in-flight submit, after acceptance, and after terminalization;
   - Task cancellation/terminalization while a Run is reserved but not yet SEM-owned;
   - eventual SEM acceptance after local cancellation intent;
   - release retry and idempotent compensation;
   - stale reservations and operator-visible recovery.
5. Prefer existing Run/Task states, timestamps, counters, outbox/retry mechanisms, and existing SEM APIs. Any new state, column, endpoint, protocol, or migration must be justified as the minimum necessary and presented as an explicit alternative, not silently assumed.
6. Preserve one authoritative Task/Run/Lease/Generation/Delivery lifecycle; no parallel state machine.
7. Produce a sequence diagram, state-transition table, transaction/lock-order analysis, race matrix, test plan, and minimal implementation slices.
8. Recommend whether F-017-1/2/3 should be one implementation Task or split into independently verifiable Tasks.

## Non-negotiable invariants

- F-02 fence remains effective: a non-null `sem_request_id` cannot be claimed by Model A or Model B.
- Never clear or replace a persisted idempotency key merely to unblock a Run while remote acceptance is uncertain.
- A transport error is not proof that SEM did not accept the request.
- Never mark remote execution released/cancelled solely from a local timeout or heartbeat absence; require the SEM contract's actual evidence.
- Eventual acceptance must be recorded against the exact persisted request ID, and terminal/cancelled local Runs must have a safe compensation path if SEM accepted them.
- Cancellation must not create dual ownership, lose a potentially accepted remote execution, or require unsafe manual database edits.
- Retry must not be an unbounded hot loop; exhausted/paused work must remain visible and recoverable.
- The semantic body associated with a persisted request ID must remain stable across retries, including Task title/description edits and worker restarts.
- Preserve existing lock ordering unless a separately proven safe change is required.

## Explicit non-goals

- No production source-code, test, schema, migration, API, MCP protocol, or Runner changes in this DESIGN Task.
- No PR creation/update/merge/close.
- No deployment, release, production operation, or live SEM request.
- No broad SEM/Runner architecture refactor.
- No F-017-4 historical commit rewriting or remediation.
- No changes to unrelated open PRs (#29, #36, #39, #40 in ai-pm or unrelated smark-sem PRs).

## Deliverables

- `docs/dev/design/DEV-TASK-019-sem-reservation-liveness-cancellation-design-2026-12-07.md` (or repository's established design-doc location after verifying conventions).
- Update the relevant design index if one exists.
- Include exact source baseline, findings, evidence references, alternatives considered, recommended behavior, unresolved owner decisions, and implementation acceptance criteria.
- A concise handoff recommendation to Planner for a subsequent IMPLEMENTATION Task.

## Acceptance criteria

- [x] Current merged F-02 behavior is revalidated at execution-time HEAD (report §1.2 A14/A15).
- [x] All three findings are traced through current source and lifecycle paths (report §1.3).
- [x] DEV-TASK-020's idempotency conclusion is incorporated (report §8; includes feasibility correction to 020 handoff option (a)).
- [x] Retry/backoff and exhausted-state behavior are explicit (report §4.2, §7.2).
- [x] Deterministic/permanent rejections are not blindly retried forever (report §7.2).
- [x] Request payload immutability is guaranteed across retries and worker restarts (report §8, D1 snapshot).
- [x] Pre-submit, in-flight, post-acceptance, and post-terminal cancellation semantics are explicit (report §4.3, §9).
- [x] Task terminalization cleanup is transactionally safe and cannot strand a reserved Run (report §6.3, §4.4).
- [x] Eventual acceptance and SEM release compensation are covered (report §4.5, I5).
- [x] Lock ordering, concurrency races, and idempotency are analyzed (report §5, §6).
- [x] Deterministic PostgreSQL test cases cover each critical interleaving (report §10, T1-T12).
- [x] No production code, tests, schema, protocol, or runtime state is changed.

## Stop conditions

Stop and present alternatives if safe cancellation or retry semantics cannot be achieved with current contracts, if a product-level policy decision is required, or if a schema/protocol change is unavoidable. Do not implement a preferred alternative without a new explicit authorization.
