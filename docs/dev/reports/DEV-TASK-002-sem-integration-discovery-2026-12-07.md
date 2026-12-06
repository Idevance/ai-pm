# DEV-TASK-002 — SEM 集成现状与协议审查报告

- Goal: DEV-GOAL-001
- Task: DEV-TASK-002
- Observed: 2026-12-07
- Status: Initial investigation complete; independent review and owner gates remain open
- Repositories: luqizheng/smark-sem, luqizheng/ai-pm
- Coverage: default-branch README, selected architecture/protocol files, PR metadata/diffs/reviews/CI and AI-PM source. Not a fresh-clone build, penetration test or production deployment audit.

## 1. Executive result

SEM's Runner identity HTTP channel is described as implemented and tested in SEM main. Runner Data Channel V1 is a separate, owner-approved HTTP direction, but its protocol/implementation remain in Open Draft PRs #23/#24/#28 and are not wire-frozen or approved for merge.

PR #28 contains R2 hardening and passing CI, but its own final acceptance explicitly requires an independent R3 review before merge. The SEM R2 cross-repository report explicitly states that Windows/Linux Runner Data Channel clients do not exist. Therefore the current evidence does not establish a complete SEM → Runner → Harness execution path.

## 2. Repository and PR baselines

| Item | Baseline / state | Evidence |
|---|---|---|
| SEM main | 4c4bce7038d1d67b49fdea13e74bf94ce85810a9 | [SEM main](https://github.com/luqizheng/smark-sem/tree/main) |
| Data Channel protocol | PR #23, Open / Draft | [PR #23](https://github.com/luqizheng/smark-sem/pull/23) |
| Data Channel initial implementation | PR #24, Open / Draft | [PR #24](https://github.com/luqizheng/smark-sem/pull/24) |
| Data Channel R2 hardening | PR #28, Open / Draft, base = PR #24 branch | [PR #28](https://github.com/luqizheng/smark-sem/pull/28) |
| PR #28 HEAD | a62e728b2a810165597a652b5e84898d04159b14 | [HEAD](https://github.com/luqizheng/smark-sem/commit/a62e728b2a810165597a652b5e84898d04159b14) |
| R2 code fix commit | dc3d94b4f38572e6824af274d584396508597ea0 | [R2 code](https://github.com/luqizheng/smark-sem/commit/dc3d94b4f38572e6824af274d584396508597ea0) |
| R2 cross-repository review | Claims protocol/client parity for identity only; Data Channel clients absent | [Report in PR #28](https://github.com/luqizheng/smark-sem/blob/fix/rdc-r1-hardening/docs/reviews/SMARK-MCP-PHASE2-CROSS-REPO-R2.md) |
| Final acceptance | Allows entry to R3, not automatic merge | [Report in PR #28](https://github.com/luqizheng/smark-sem/blob/fix/rdc-r1-hardening/docs/reviews/SMARK-MCP-PHASE2-FINAL-ACCEPTANCE.md) |

PR #28 is Open/Draft with six commits. GitHub reported mergeable=true, but mergeability is not review approval. Workflow runs 47538727335 (CI) and 47538727340 (SEM Protocol Contract Validation) both completed successfully. The PR reviews endpoint returned no submitted reviews at observation time.

## 3. Protocol direction and boundaries

### 3.1 Runner Identity HTTP V1

SEM main README reports an implemented/tested identity channel with enrollment, challenge-response proof of possession, Ed25519/JCS signatures, key rotation and administrative recovery. It is infrastructure identity only; it does not confer AI-PM business authorization.

### 3.2 Runner Data Channel HTTP V1

Owner-approved direction: Scheme A, HTTP data channel V1, transport-replaceable. The draft covers:
- PoP-issued data sessions bound to Computer / Runner / key version.
- Heartbeat and resource reports.
- Pull + long-poll execution delivery.
- Durable delivery receipts.
- started / exited / uncertain observations.
- Release instruction delivery.

Binding constraints include SEM protocol authority, pull-first delivery, idempotency/fencing by delivery ID + binding epoch, explicit uncertain state, and internal HTTP risk disclosure.

Status: DRAFT / NOT wire-frozen. PR #23/#24/#28 remain Draft. §14 owner items remain open. WSS is not the V1 data-channel direction; the old WSS draft is superseded for Runner transport by the HTTP draft. TLS/mTLS is not part of this V1 scope; the draft explicitly describes plaintext internal HTTP as a controlled-environment risk, not transport security.

## 4. R1 → R2 review status

PR #25 recorded R1 CHANGES_REQUIRED, including incomplete dispatch eligibility, missing in-long-poll session/key revalidation, release-vs-queued-claim race, session issuance transaction/idempotency, resource Field validation/retention and DB CHECK gaps.

PR #26 recorded cross-repository G1 CHANGES_REQUIRED, including origin parsing/URL parity and HTTPS policy mismatch.

PR #28's R2 branch records fixes for the blocking issues: full claim predicate and session revalidation, execution binding fill, queued-release fencing, atomic session issuance, resource validation/retention, migration CHECKs and revoke-session CLI. The cross-repository R2 report records identity origin/transport parity across the two Runner R2 branches and SEM.

Important distinction: the R2 reports and fixes were prepared in the same implementation/review workstream. The final acceptance explicitly says the R3 independent review is still required and that no merge is allowed automatically. Do not treat R2 author statements or green CI as independent R3 approval.

## 5. Runner integration reality

The SEM cross-repository R2 report explicitly states:
- SEM server-side Data Channel implementation and real socket tests exist.
- Linux and Windows Runner Data Channel clients do not exist.
- The identity R2 branches contain shared fixtures and identity clients, but host/daemon wiring remains incomplete.
- No actual Data Channel consumer exists on either Runner.

Thus Phase-E socket evidence is evidence for SEM server-side behavior/test harness, not proof of real Windows/Linux Runner interoperability or Harness process launch.

## 6. Identity lifecycle and Computer-level slot

- SEM PR #9 (single execution per Computer policy) remains Open/Draft; verify whether its required invariants are fully and normatively absorbed into the Data Channel before protocol freeze.
- SEM PR #33 proposes R6 revoke + re-enrollment under the same ComputerId. It remains Open/Draft, awaits fresh independent review, and leaves Owner decision IDL-OD-08 unresolved. Revoke does not terminate processes or release execution capacity; execution fencing remains a separate acceptance gate.
- The Data Channel implementation has a partial unique active-delivery-per-Computer constraint, but that alone does not establish full lifecycle/daemon recovery semantics.

## 7. AI-PM consumer integration

AI-PM master already contains:
- SemExecutionPort and SemSdkAdapter.
- Worker wiring from SEM_BASE_URL, platform signing key, SEM peer key and key ID.
- Explicit TransportSecurity::InternalHttpAllowed adapter construction.
- dispatch_round, sync_round and terminal release sweep.
- A persisted sem_request_id used as the retry idempotency key; SEM execution ID maps to delivery.task_run.id.

Missing proof: the current source inspection does not establish a complete end-to-end Run that is accepted by SEM, claimed by a real Runner Data Channel client, launched under a real Windows/Linux containment boundary, observed and reconciled back into AI-PM.

### P1 risk candidate — SEM dispatch vs ordinary/MCP claim race

Evidence in AI-PM master:
1. sem_dispatch::prepare_and_submit persists sem_request_id and commits before making the SEM network request.
2. Only after SEM acceptance does it conditionally set executor_kind='sem'.
3. Ordinary claim queries in run_dispatch/claim.rs exclude rows where executor_kind='sem', but do not exclude rows with non-NULL sem_request_id.

Potential interleaving: after the SEM dispatch transaction commits the request ID but before the post-acceptance update sets executor_kind, an ordinary or explicit MCP claim can still select the queued Run. This may produce competing execution ownership if SEM also accepted the request.

Classification: P1 risk candidate, not yet a reproduced defect. Required next action is a deterministic concurrency test covering submit-in-flight, SEM acceptance, ordinary worker claim and explicit MCP claim. Until resolved, do not certify exactly-one-executor across the AI-PM↔SEM boundary.

## 8. Required gates before implementation/E2E

1. Complete independent R3 review of SEM PR #28 fixed HEAD and resolve findings.
2. Close owner items in Data Channel §14; publish frozen OpenAPI/JSON Schema/fixtures/error semantics and SDK version.
3. Reconcile PR #9 Computer-level single-slot policy with Data Channel normative contract.
4. Complete and independently review SEM identity revoke/re-enrollment lifecycle (PR #33) and resolve IDL-OD-08.
5. Build Windows and Linux Data Channel clients from the same frozen contract/fixtures.
6. Wire identity clients into actual Windows Desktop Agent and Linux daemon entry points.
7. Complete Linux launch-before-exec + delegated cgroup v2/systemd containment and recovery before enabling dispatch.
8. Fix or disprove the AI-PM submit/claim race with concurrency tests.
9. Run real bilateral E2E: enrollment → session → heartbeat/resource → claim → durable receipt → process start → exited/uncertain → release/reconciliation, including crash, disconnect, cancellation and stale epoch cases.

## 9. Authorization and limitations

This report is read-only. No source code, migration, protocol schema, Runner branch, PR, release or deployment was changed. It is not an independent security review, production-readiness approval, wire-freeze or end-to-end acceptance.