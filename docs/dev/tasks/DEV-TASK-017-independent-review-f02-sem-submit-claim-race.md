# DEV-TASK-017 — Independent Review of F-02 SEM Submit / Run Claim Race Fix

- Status: AUTHORIZED / READY FOR REVIEW
- Goal: DEV-GOAL-001
- Task Type: REVIEW
- Repository: luqizheng/ai-pm
- Target PR: #42
- Review base: `master`
- Review target branch: `fix/dev-task-016-sem-submit-claim-fence`
- Review target HEAD: `b4827d13c493c2362bac18b0100521ab0a135ff1`
- Authorization: Human authorization received 2026-12-07 in the project conversation
- Predecessor: DEV-TASK-016 (PASS_WITH_FOLLOW_UP)
- Review branch: `review/dev-task-017-f02-independent-review`

## Objective

Perform an independent, evidence-based review of the F-02 concurrency fix delivered by DEV-TASK-016. Determine whether the final code at the exact target HEAD safely prevents Model A and Model B from claiming a Run while SEM submit ownership is reserved or uncertain, and whether SEM acceptance is bound to the correct idempotency request.

The review must be independent of the implementation's conclusions. Reproduce or inspect the relevant behavior where practical, verify the code and tests directly, and report findings with file/line references and severity.

## Review baseline and immutability

The review target is exactly:

`b4827d13c493c2362bac18b0100521ab0a135ff1`

Before reviewing:
1. Fetch the repository and verify PR #42 is OPEN / Draft and its head SHA equals the target above.
2. Verify the target branch has not advanced. If it has advanced, stop and report the new SHA; do not silently review a different target.
3. Compare the target branch against its actual merge base with `master`.
4. Keep the review read-only. Do not push commits to the target branch.

Any later PR head is a different review baseline and requires explicit replanning.

## Authorized scope

1. Review all Model A / Model B claim candidate-discovery and locked re-query predicates affected by F-02.
2. Verify the `sem_request_id IS NULL` fence is complete and consistent across every applicable Claim path.
3. Review SEM submit reservation, external submit, acceptance persistence, and retry sequencing.
4. Verify acceptance persistence is bound to the exact persisted request ID.
5. Assess ambiguous submit outcomes and whether retaining the request ID safely prevents competing ownership.
6. Review lock ordering, transaction boundaries, concurrency windows, and possible deadlocks/lost updates.
7. Inspect the deterministic oneshot-based PostgreSQL regression tests and their negative-control evidence.
8. Review existing cancellation and release-sweep behavior, distinguishing post-acceptance coverage from the untested in-flight cancellation case.
9. Verify the delivery report, Task document, README index, commit history, and stated CI baseline limitations are internally consistent.
10. Produce an independent review report with actionable findings and a final disposition.

## Explicit non-goals and prohibitions

- No implementation changes or fixes.
- No edits to production code, tests, Task #016 documents, or PR #42.
- No commits or pushes to the target branch.
- No PR merge, close, ready-for-review transition, deployment, or release.
- No schema/migration, MCP protocol, SEM architecture, Runner, or F-03 work.
- Do not modify Cargo registry configuration, CI workflows, or internal infrastructure.
- Do not treat skipped CI PostgreSQL shards as passing.
- Do not treat local PostgreSQL evidence as CI evidence.
- Do not claim in-flight cancellation is covered by tests.
- Do not rewrite or amend historical commits to address commit-prefix conventions.

If a defect is found, document it and stop at review disposition. A separate human-authorized implementation Task is required for remediation.

## Required review focus

### A. Claim fencing completeness
- Enumerate all Model A and Model B candidate discovery queries.
- Enumerate all locked/revalidated Claim queries.
- Confirm every relevant path excludes Runs with non-null `sem_request_id`.
- Check for alternate claim paths, bypasses, stale snapshots, or paths that do not use the shared predicates.
- Verify the fence is applied before any lease, generation, Task status, audit, or event mutation.

### B. SEM request lifecycle and acceptance binding
- Trace request ID creation and durable commit.
- Trace external SEM submit invocation and failure handling.
- Confirm uncertain submit outcomes retain the same idempotency key.
- Confirm retry reuses the same key.
- Confirm acceptance update is conditional on the exact persisted request ID.
- Check behavior if the Run becomes terminal while submit is in flight, including whether later acceptance can still be recorded and subsequently released safely.
- Identify any path where a reserved request ID can remain indefinitely and what existing recovery mechanism, if any, handles it.

### C. Transaction and concurrency correctness
- Inspect transaction boundaries and row-lock acquisition order.
- Check for race windows between candidate discovery and locked re-query.
- Check whether the fence and acceptance update compose correctly under PostgreSQL isolation/locking semantics.
- Look for deadlock, starvation, stale-state, and ownership ambiguity risks.

### D. Regression-test quality
- Verify the two named tests:
  - `model_a_cannot_claim_run_while_sem_submit_is_blocked`
  - `model_b_cannot_claim_run_while_sem_submit_is_blocked`
- Verify oneshot synchronization provides deterministic ordering without sleep-based assumptions.
- Verify assertions cover lease, generation, Task status, audit/event side effects, and accepted SEM ownership.
- Inspect the submit failure/retry test and its request-ID reuse assertions.
- Evaluate whether the reported negative control genuinely demonstrates that removing the fence causes the tests to fail.
- Distinguish tests actually run locally from CI jobs that were skipped.

### E. Scope, docs, and evidence integrity
- Verify no unrelated source, schema, protocol, or CI configuration changes are included in the PR diff.
- Check commit history for the reported missing `[AI-PM:DEV-TASK-016]` prefixes; assess as a process/documentation finding only, without rewriting history.
- Confirm the report's CI comparison against master is supported by the cited run/job evidence.
- Record in-flight cancellation as an explicit untested limitation, not a resolved behavior.

## Required methodology

- Start from a fresh clone or otherwise prove the reviewed tree matches the exact target SHA.
- Read the full relevant source and test context, not only the diff.
- Use targeted searches to enumerate every Claim and SEM dispatch path.
- Run read-only/static inspection and, where practical, independently execute the targeted PostgreSQL tests using the documented environment.
- Do not alter the reviewed source tree to make tests pass.
- Preserve logs and exact commands for any independent test execution.
- If the required internal PostgreSQL environment is unavailable, state that limitation and rely only on code-level evidence; do not overstate runtime verification.

## Deliverables

Create an independent review report on this review branch:

`docs/dev/reports/DEV-TASK-017-independent-review-f02-sem-submit-claim-race-2026-12-07.md`

The report must include:
- Exact target SHA and PR state verified.
- Reviewed files and relevant code paths.
- Claim-path enumeration and fence coverage matrix.
- SEM request/acceptance lifecycle analysis.
- Transaction/locking/concurrency analysis.
- Test review and independently executed test evidence.
- CI evidence limitations and baseline comparison.
- Findings, each with severity, location, impact, and reproducibility/evidence.
- Explicit treatment of in-flight cancellation and commit-prefix findings.
- Final disposition: `APPROVED`, `APPROVED_WITH_FOLLOW_UP`, or `CHANGES_REQUIRED`.
- Whether PR #42 is suitable to be presented for human merge adjudication (this is a recommendation only; do not change PR state).

Also update `docs/dev/reports/README.md` with the report index entry. Do not modify DEV-TASK-016's report or source files.

## Acceptance criteria

- [ ] Exact target SHA verified and unchanged throughout review.
- [ ] All applicable Model A / Model B Claim paths enumerated.
- [ ] All candidate and locked re-query fences checked.
- [ ] SEM request reservation, failure/retry, and acceptance binding traced.
- [ ] Transaction and lock-order analysis completed.
- [ ] Regression tests and negative-control evidence independently assessed.
- [ ] CI skipped/failure evidence accurately distinguished from local test evidence.
- [ ] In-flight cancellation limitation explicitly recorded.
- [ ] Commit-prefix issue assessed without history rewrite.
- [ ] Findings include severity and precise evidence.
- [ ] Independent report and report index committed on the review branch.
- [ ] No target-branch changes, fixes, merge, deployment, or release performed.

## Stop conditions

Stop and report immediately if:
- PR #42 head differs from the specified target SHA.
- The reviewed branch changes during the review.
- The review requires modifying implementation or tests to proceed.
- The required runtime environment is unavailable and the remaining evidence is insufficient for a defensible conclusion.
- A serious safety/correctness issue requires a new implementation authorization.

Do not create a remediation Task automatically. Return findings and proposed next steps to Planner for human decision.
