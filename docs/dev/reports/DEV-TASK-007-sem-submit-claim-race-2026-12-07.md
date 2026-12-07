# DEV-TASK-007 — SEM submit / Run claim 竞态复核（2026-12-07）

- Goal: DEV-GOAL-001
- Task: DEV-TASK-007
- Status: Deterministic test implementation committed; CI/runtime outcome pending
- Repository: luqizheng/ai-pm
- Base: master @ 1efa1822ed5d886ec256ebcc72da36d712efa2e7
- Branch for follow-up: test/sem-submit-claim-race-2026-12-07
- Scope: source inspection plus test-only integration coverage; no production source changed

## 1. Executive finding

**P1 race mechanism confirmed by current master source; runtime interleaving not yet reproduced.**

During the interval after SEM dispatch commits `sem_request_id` but before the SEM HTTP call returns acceptance and Platform writes `executor_kind='sem'`, both Model A and Model B claim paths can still select the same Run because they filter on `executor_kind` but do not reserve on `sem_request_id`.

If a claim wins in that interval, the Run transitions from queued to claimed and receives a lease. If SEM subsequently accepts the same execution, the post-acceptance Platform UPDATE requires `status='queued' AND executor_kind IS NULL`; it updates zero rows. SEM may therefore hold an accepted execution while AI-PM records the Run as claimed by a different executor path and does not mark it as SEM-owned. This can create an execution ownership split / orphaned SEM execution.

The deterministic integration cases have now been added to exercise this interleaving independently for Model A and Model B. The test source is committed; do not report runtime reproduction as complete until the PostgreSQL integration tests actually run and pass.

## 2. Evidence from master

### SEM submit

File: `crates/pm-application/src/run_dispatch/sem_dispatch.rs`

- `dispatch_round` selects queued delivery Runs with `executor_kind IS NULL`.
- `prepare_and_submit` locks Project → Run → Task.
- It persists `sem_request_id` and commits the transaction before invoking `port.submit_execution`.
- The network call is outside the database transaction.
- Only after acceptance does the code execute a conditional UPDATE requiring the Run to remain queued and `executor_kind IS NULL`, setting `executor_kind='sem'`.

### Model A / Model B claim

File: `crates/pm-application/src/run_dispatch/claim.rs`

- Model B candidate discovery filters `executor_kind IS NULL OR executor_kind <> 'sem'`.
- Model B's locked candidate re-query applies the same filter.
- Model A's explicit task claim also applies the same filter.
- Neither path checks `sem_request_id IS NULL`.
- Model A is not protected by the Model B runner-project exclusion.

### Existing test coverage

File: `crates/pm-application/tests/sem_dispatch.rs`

Existing tests verify:
- successful SEM submission and post-acceptance marker;
- idempotency-key reuse after submit failure;
- sync and terminal release behavior.

They do not currently pause the SEM submit call after the request ID transaction commits and concurrently invoke Model A / Model B claim.

## 3. Deterministic integration tests added

Use a blocking mock SemExecutionPort with oneshot synchronization:

1. Start `dispatch_round`.
2. Mock `submit_execution` signals that it has been entered and waits on a release channel.
3. The test waits for the signal, then confirms in PostgreSQL that `sem_request_id IS NOT NULL`, `executor_kind IS NULL`, and Run remains queued.
4. Invoke Model A `claim_task_run` and Model B `claim_once` in separate test cases.
5. Assert whether claim obtains a lease while SEM submit remains blocked.
6. Release the mock to return acceptance.
7. Assert the Platform post-acceptance update result and final Run/Task/lease/audit/event state.

No sleep or probabilistic scheduling is required. The mock never calls a real SEM service.

## 4. Scope and authorization

Human authorization for the bounded test-only scope was received on 2026-12-07. The implementation changes only `crates/pm-application/tests/sem_dispatch.rs`; no production code, SQL, migration, protocol, runtime configuration, external repository or deployment has been changed.

Test implementation commit: `fe12f6737cefabb588a36a17e88ff015d8706c2b`.

GitHub Actions runs and commit statuses were not yet visible at report update time. Runtime test results remain pending.

## 5. Next step

Obtain CI/PostgreSQL integration test evidence for both cases. If both reproduce the interleaving, create a separate bounded IMPLEMENTATION Task to address the execution-ownership invariant; do not mix a speculative production fix into this validation task.
