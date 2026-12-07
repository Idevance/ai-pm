# DEV-TASK-016 — SEM Submit / Run Claim 竞态修复报告

- Date: 2026-12-07
- Repository: luqizheng/ai-pm
- Base: master @ 8b3cdf4e997baa0d9f6acb77d38ed93b1cf902d1
- Branch: fix/dev-task-016-sem-submit-claim-fence
- Status: Validated 2026-12-07 (local PostgreSQL evidence); CI shards blocked by pre-existing baseline; ready for independent review
- PR: https://github.com/luqizheng/ai-pm/pull/42 (OPEN, Draft)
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

All evidence below was produced at code HEAD `e9563beb3d8e09a5ae641c472f04eb3c6ea28775` (the branch tip `78bd4acbd5089586f757a637aaf0d75942f2d5c0` differs from it only by documentation commits) in worktree `C:/projects/ai-pm-dt16-wt` against the dev PostgreSQL instance at `127.0.0.1:16433` (`sqlx::test`, per-test ephemeral databases, full migration chain). Raw logs: `C:/projects/ai-pm-dt16-evidence/`.

### 4.1 Positive run (fix present)

`cargo test -p pm-application --test sem_dispatch --test run_dispatch` → **6/6 and 33/33 passed, EXIT=0**.

- `model_a_cannot_claim_run_while_sem_submit_is_blocked` … ok
- `model_b_cannot_claim_run_while_sem_submit_is_blocked` … ok
- `dispatch_round_reuses_request_id_after_submit_failure` … ok (extended fence asserts included)
- `dispatch_round_submits_eligible_run_and_marks_sem` … ok
- `cancel_run_cancels_queued_sem_run_and_sweep_sends_unbound_release` … ok
- `sync_round_advances_status_and_release_sweep_releases_cancelled_run` … ok
- `run_dispatch` (existing Model A/B claim semantics: concurrent claims, exclude list, runner binding, lease expiry recovery, supersede, …) … 33/33 ok

The two race tests coordinate via `tokio::sync::oneshot` (submit-entry signal + held release); no sleep-based timing is used. During the held window the tests assert: `sem_request_id` persisted while `executor_kind` is NULL and status is `queued`; the corresponding Model A / Model B claim is refused (`RunAlreadyClaimed` / no claim); no lease owner, generation stays 0, no lease expiry; Task status stays `ready`; zero claim audit rows and zero `run_claimed` events. After release, dispatch completes with the same `request_id`, `executor_kind='sem'`, exactly one `sem_dispatch_submitted` audit row and one `sem_submitted` event.

### 4.2 Negative control (fence removed)

To prove the new tests detect the race instead of passing vacuously, the four `AND r.sem_request_id IS NULL` predicates were temporarily removed from `claim.rs` and the suite re-run:

- `model_a_cannot_claim_run_while_sem_submit_is_blocked` … FAILED at the claim-refusal assertion
- `model_b_cannot_claim_run_while_sem_submit_is_blocked` … FAILED at the claim-refusal assertion
- `dispatch_round_reuses_request_id_after_submit_failure` … FAILED at the new fence assertion
- The three tests without fence assertions still passed.

The fence was restored (`git checkout`), the working tree verified clean, and the suite re-run green (§4.1). This establishes causality: the fence is what prevents the competing claims, and the tests fail without it.

## 5. CI attribution

CI run `47732718352` (PA-08 Registry Portability @ `e9563beb`, 2026-12-07T02:00Z): all four jobs failed and the PostgreSQL test shards were skipped.

| Job | Failed step | Cause |
|---|---|---|
| `public-registry-build` | Verify all Digua crates resolve from crates.io | Pre-existing baseline: digua_* ≥1.8 only exists on the internal registry |
| `linux-test-archive` | Build and archive the complete workspace test suite | `cognivance-artifact-client` fetch fails — GitHub-hosted runner cannot reach the internal Kellnr registry |
| `Linux workspace doctests` | Run all workspace doctests | Same dependency-fetch failure as above |
| `windows-mirror-lock` | Verify Windows OS-backed mirror lock semantics | Timeout connecting to `192.168.2.12:16444` |
| `Linux full tests (shard N/4)` | — | **SKIPPED** (`needs: linux-test-archive`); these are the PostgreSQL `nextest --partition hash:N/4` shards |

Baseline comparison: master run `47142948634` (@ `43c83d07`, 2026-12-03) failed with the **exact same job set and same failed steps**, with the shards also skipped. The final-HEAD run `47735458215` (@ `c92a9d86`) reproduced the identical set (intermediate run `47735376511` @ `78bd4acb` was cancelled by the follow-up push). The failure set is therefore pre-existing infrastructure, not introduced by this PR (the diff touches no manifest, lockfile, or workflow file).

Because the PostgreSQL shards never executed in CI for this HEAD, the validation evidence for PostgreSQL behaviour is the local execution in §4 (same test code, same migrations, real PostgreSQL), not CI. No CI pass is claimed for the shards.

Additional infrastructure finding (out of scope, recorded only): the internal Kellnr host IP has migrated from `192.168.2.12` to `10.1.1.12` (verified reachable, HTTP 200). The workflow still targets `192.168.2.12`, so even a self-hosted internal runner would currently fail the mirror-lock step. Fixing this belongs to the infrastructure owner and is intentionally not addressed here.

## 6. Coverage boundaries

Covered: submit-failure retry fencing with idempotent request-id reuse; cancellation of an accepted SEM Run; release sweep of terminal/cancelled SEM Runs (bound and unbound release paths).

Not covered (and not claimed): cancellation while a SEM submit is still in flight (reservation held, acceptance not yet returned). No such test exists in the suite at this HEAD; adding it was not in the authorized scope.

## 7. Boundaries

No schema migration, protocol, Runner, SEM architecture, F-03 dual-control-plane, merge, deployment or release change is included.

## 8. Conclusion

Validation is complete with local PostgreSQL evidence and a negative control. Recommendation: move PR #42 out of scope of this task and create an independent REVIEW task for the final HEAD. PR #42 remains Draft; no merge, deploy, or release.

## 9. Commit inventory

Branch `fix/dev-task-016-sem-submit-claim-fence` (base `8b3cdf4e`, PR #42, all pushed to `github`):

| SHA | Subject | Created by | Note |
|---|---|---|---|
| `950043c0` | fix: fence SEM submit reservations from competing claims | implementation session (pre-existing) | no Task-Key prefix; not rewritten |
| `e9563beb` | test: assert Model A reports reserved active run | implementation session (pre-existing) | no Task-Key prefix; not rewritten |
| `78bd4acb` | docs(dev-task-016): record validation evidence and negative control | Harness (this validation session) | **missing `[AI-PM:DEV-TASK-016]` prefix — non-conforming, listed per convention, not rewritten, awaiting evaluation** |
| `c92a9d86` | docs(dev-task-016): clarify validation HEAD vs branch tip | Harness (this validation session) | same as above |

The follow-up inventory commit is the first to carry the mandated `[AI-PM:DEV-TASK-016]` prefix.

Uncommitted working-tree changes in the task worktree: none. Validation logs were moved out of the repository to `C:/projects/ai-pm-dt16-evidence/`.
