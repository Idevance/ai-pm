# DEV-TASK-018 — PR #42 冲突解决后最终独立审查

- Task ID: DEV-TASK-018
- Type: REVIEW
- Status: READY_FOR_HARNESS
- Repository: luqizheng/ai-pm
- Target PR: #42
- Target branch: `fix/dev-task-016-sem-submit-claim-fence`
- **审查目标 HEAD：`4fe0121527e2482d40f66b445902a050bc04b676`**
- Conflict-resolution merge commit: `623f02ca2ecc059092706d20d74258026f69807b`
- Base branch: `master` @ `8e8e22af409b7d5e1d1471dd32220bc508887b5b`
- Predecessor implementation: DEV-TASK-016（PASS_WITH_FOLLOW_UP）
- Prior independent review: DEV-TASK-017（APPROVED_WITH_FOLLOW_UP；审查基线 b4827d13）
- Conflict-resolution report: `docs/dev/reports/MERGE-FIX-DEV-TASK-016-pr42-conflict-resolution-2026-12-07.md`
- Authorization: Human authorization received 2026-12-07 to initiate this final review only.

## 1. Goal

Perform a fresh, independent review of the exact final PR #42 HEAD after merge-conflict resolution. Determine whether the conflict-resolution merge tree preserves the already-reviewed F-02 implementation and whether PR #42 is ready for human merge adjudication.

This review closes the review gap between DEV-TASK-017 (reviewed b4827d13) and the current final HEAD (4fe01215).

## 2. Strict scope

### In scope

1. Verify PR #42 metadata, current head/base refs, mergeability, draft state, and exact target SHA.
2. Inspect both parents of merge commit 623f02ca and confirm they are exactly:
   - first parent: b4827d13c493c2362bac18b0100521ab0a135ff1
   - second parent: 8e8e22af409b7d5e1d1471dd32220bc508887b5b
3. Review the complete merge result and conflict-resolution report.
4. Verify that production implementation files are unchanged from the previously reviewed F-02 implementation at b4827d13, except where a proven necessary conflict resolution requires otherwise.
5. Verify the test conflict resolution: the two old `can_claim` bug-reproduction assertions were intentionally replaced by the two `cannot_claim` regression tests; confirm no independent master-side test/setup content was lost.
6. Re-check all four `AND r.sem_request_id IS NULL` fences, SEM acceptance binding to the exact request ID, retry key retention, and deterministic oneshot synchronization.
7. Re-run the relevant PostgreSQL integration tests if feasible:
   - `cargo test -p pm-application --test sem_dispatch`
   - `cargo test -p pm-application --test run_dispatch`
8. Inspect CI for the exact final HEAD. Compare failures with the master baseline and previous PR runs. Distinguish completed checks, in-progress checks, failures, and skipped tests. Do not report skipped PostgreSQL shards as passed.
9. Re-check the DEV-TASK-017 findings F-017-1 through F-017-4 and O-1. Confirm they remain follow-up items and were not silently changed or represented as resolved.
10. Produce a final disposition: `APPROVED`, `APPROVED_WITH_FOLLOW_UP`, or `CHANGES_REQUIRED`.

## 3. Mandatory review method

- Use an independent worktree, separate from the implementation/conflict-resolution worktree.
- Pin all review commands to the exact target HEAD.
- Do not trust the conflict-resolution report alone; independently inspect Git ancestry, diff, source, tests, and CI evidence.
- Review the full merge result against both parents:
  - first-parent delta: what the merge resolution adds to the previously reviewed PR head;
  - second-parent delta: what PR #42 contributes relative to master.
- Confirm that source files and the final test file match the stated resolution claims.
- Run tests against a real PostgreSQL test environment where available; record exact command, database endpoint class (do not expose credentials), and counts.
- If CI is still running, wait for completion if the environment permits. Otherwise record it as pending and do not infer a conclusion.
- Do not alter the target branch or PR.

## 4. Explicit review attention points

### A. Merge ancestry and scope

- Verify the merge commit is a normal two-parent merge, not a rewritten history.
- Verify final docs commit 4fe01215 only adds the conflict-resolution report and report index update.
- Verify there are no unrelated source, schema, migration, workflow, registry, MCP protocol, Runner, or SEM changes.
- Verify no master-only functionality was lost except the explicitly documented replacement of the two pre-fix race reproduction tests with fixed-behavior regression tests.

### B. F-02 production invariants

- Four claim candidate/recheck fences remain present and correctly located.
- SEM submit reservation and acceptance update remain bound to the same persisted request ID.
- Submit failure retains the request ID and retry reuses it.
- No new path allows Model A/B claim to take a reserved Run.
- Existing lock order and transaction boundaries remain intact.

### C. Regression test integrity

- Model A and Model B blocked-submit tests assert claim refusal.
- Synchronization uses oneshot/barriers or equivalent deterministic coordination; no sleep-based race timing.
- Assert no lease, generation increment, Task transition, claim audit, or claim event occurs during the refused claim.
- Assert successful SEM acceptance is recorded exactly once after releasing the blocked submit.
- Retry test asserts both claim surfaces remain fenced while retry is pending.

### D. Follow-up items

The following are not part of this review's implementation scope and must not be fixed here:

- F-017-1: retained queued Run cancellation and hot retry/liveness behavior.
- F-017-2: retained Run orphaned when Task leaves ready.
- F-017-3: missing deterministic in-flight cancellation test.
- F-017-4: historical commit-prefix omissions; do not rewrite history.
- O-1: cross-repository SEM idempotency behavior for same key with changed payload.

Confirm whether conflict resolution introduced any new interaction with these items. Do not create follow-up implementation tasks.

## 5. Prohibited actions

- No source/test/document edits on PR #42.
- No commits or pushes to the target branch.
- No merge, close, reopen, ready-for-review transition, or metadata change on PR #42.
- No deployment or release.
- No changes to master, PR #38, PR #40, or smark-sem.
- No implementation of F-017 items or O-1.
- No rewriting of existing Git history.
- No CI infrastructure, registry, mirror, or workflow modifications.

If a correctness issue requires code changes, stop and report `CHANGES_REQUIRED`; do not repair it in this review task.

## 6. Deliverable

Create:

`docs/dev/reports/DEV-TASK-018-pr42-final-independent-review-2026-12-07.md`

The report must include:

1. Observation time and repository.
2. Exact PR head/base and PR state.
3. Merge commit SHA and verified parent SHAs.
4. Review worktree and clean-state evidence.
5. First-parent and second-parent diff summaries.
6. Per-file conflict-resolution assessment.
7. F-02 invariant verification matrix.
8. Test commands and exact results.
9. CI run/check inventory and baseline comparison.
10. F-017-1..4 and O-1 disposition.
11. Findings with severity and evidence.
12. Final review disposition and whether PR #42 may proceed to human merge adjudication.
13. Explicit statement that no PR state, target code, deployment, or release was changed.

Update `docs/dev/reports/README.md` with the report entry.

All commits created by this task must use the prefix:

`[AI-PM:DEV-TASK-018]`

## 7. Completion state

Expected completion state:

`FINAL_REVIEW_COMPLETE_PENDING_HUMAN_MERGE_DECISION`

This task does not authorize merging PR #42. A passing review only recommends whether it may proceed to the human merge decision.
