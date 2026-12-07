# DEV-TASK-020 — Verify AI-PM ↔ SEM Idempotency Semantics

- Status: READY_FOR_HARNESS
- Goal: DEV-GOAL-001
- Task Type: DISCOVERY
- Repository of record: luqizheng/ai-pm
- Cross-repository scope: luqizheng/ai-pm and luqizheng/smark-sem
- Planning branch: planning/dev-task-019-020-sem-followups
- Baseline: ai-pm master @ cfb75f644133ad30f137cf4ea00bd1893d0e25b1 (PR #42 merge); record the exact current smark-sem default-branch SHA at execution start
- Related: DEV-TASK-016, DEV-TASK-017, DEV-TASK-018; observation O-1
- Authorization: User requested continuation after PR #42 merge; this Task authorizes read-only cross-repository discovery only.

## Objective

Determine whether AI-PM's persisted SEM request ID is a safe idempotency key across initial submission, ambiguous transport failure, retry, payload mutation, duplicate concurrent submissions, and response replay. Resolve DEV-TASK-017 observation O-1 with source-level evidence from both repositories.

## Authorized scope

1. Inspect the current AI-PM SEM submit construction and retry path at the exact current master HEAD.
2. Inspect the current smark-sem Platform execution submit endpoint, idempotency persistence, uniqueness constraints, request fingerprint/payload comparison, duplicate handling, conflict behavior, and response replay.
3. Trace the exact request ID field from AI-PM through the HTTP/API contract into SEM storage and execution creation.
4. Establish whether the idempotency key is scoped by Platform identity, project, endpoint, execution, or another dimension.
5. Determine behavior for:
   - same key + same payload, sequential and concurrent;
   - same key + different payload;
   - first request accepted but response lost, followed by retry;
   - request validation failure / server failure / timeout;
   - retention, expiry, and replay after the retention window;
   - payload changes caused by Task title/description edits between attempts.
6. Check current default branches and relevant open PRs that may change these semantics. Clearly distinguish merged behavior from draft/unmerged changes.
7. Produce a source-linked evidence matrix, sequence diagram, compatibility conclusion, and bounded recommendation for AI-PM retry behavior.
8. Identify any mismatch between documented contract, SDK behavior, server implementation, and tests.

## Explicit non-goals

- No source-code, test, protocol, schema, migration, or documentation changes in either repository.
- No PR creation/update/merge/close.
- No branch pushes or rebases.
- No deployment, release, service operation, or live mutation request.
- Do not infer behavior from README claims alone; inspect implementation and tests.
- Do not treat open Draft PR content as deployed or merged behavior.

## Required evidence

For each conclusion, record repository, branch, exact commit SHA, file path and line range, relevant test name, and whether the evidence is implementation, contract, test, or documentation. If any repository state cannot be inspected, mark it UNKNOWN rather than infer.

## Deliverables

- `docs/dev/reports/DEV-TASK-020-ai-pm-sem-idempotency-discovery-2026-12-07.md`
- Update `docs/dev/reports/README.md` with one index entry on a dedicated report branch based on current ai-pm master.
- A concise compatibility verdict:
  - SAFE: same-key retries are replay-safe and payload semantics are stable;
  - SAFE_WITH_CONSTRAINTS: safe only with explicit payload/key immutability constraints;
  - UNSAFE_OR_UNPROVEN: insufficient or contradictory evidence.
- A recommended handoff contract for DEV-TASK-019.

## Acceptance criteria

- [ ] Exact current default-branch commit SHAs are recorded for both repositories.
- [ ] AI-PM request construction and retry code are traced end-to-end.
- [ ] SEM idempotency implementation, persistence constraints, and tests are inspected.
- [ ] Same-key/same-payload and same-key/different-payload behavior are proven from code/tests.
- [ ] Ambiguous acceptance followed by retry is explicitly analyzed.
- [ ] Retention/expiry behavior is proven or explicitly marked unknown.
- [ ] Relevant open PRs are separated from merged/default-branch behavior.
- [ ] O-1 receives a clear verdict and evidence-backed recommendation.
- [ ] No repository source or runtime state is changed.

## Stop conditions

Stop and report if the current implementation cannot be inspected, the relevant protocol contract is ambiguous, or resolving the question would require a live request or modification. Do not silently broaden into protocol redesign or implementation.
