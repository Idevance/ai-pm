# Harness run record

## R2-P1-FIX3 run — 2026-11-29 (55 scenarios)

- Environment: disposable PostgreSQL 16 instance (existing local
  `aipm-dev-postgres` container) on 127.0.0.1:16433, ephemeral database
  `sem_inbox_acceptance_<ts>` created from `fixture_schema.sql`, dropped after
  the run (`pg_database` residue check: 0).
- Static checks: `py_compile` clean, `pyflakes` clean.
- Final result: **55 passed, 0 failed** (all 53 FIX2 scenarios retained and
  green; 1 rewritten in place, 2 new).
- R2-P1-FIX3 (event ordering and replay contract, scheme A):
  - Protocol decision recorded in sem PR #5 protocol draft §7.3: SEM assigns
    `execution_event_sequence` when the event enters the per-execution durable
    stream; the durable envelope is immutable; `host_physically_isolated` may
    only be appended after the execution's started observation is ACK-contiguous
    (scheme A emission precondition); a resolution whose precondition cannot be
    met is never emitted (the D-03 record remains the SEM-side audit object;
    the AI-PM cursor is not blocked); the only legal redelivery of an un-ACKed
    event is the byte-identical canonical envelope.
  - H-52 rewritten (INBOX-79): legal order — binding(1) → started(2) →
    resolution(3) accepted → identical canonical envelope redelivered →
    `duplicate` (no second observation, no projection rewrite). The FIX2
    mutated-sequence recovery (same event_id, sequence 2→3) was a protocol
    violation and is removed.
  - H-45/H-46/H-47 corrected: recovery from an invalid resolution is a NEW
    superseding D-03 record (new resolution_id/event_id, next sequence) —
    never a mutated envelope on the same event_id.
  - New scenarios: H-54 INBOX-81 same event_id + mutated payload =
    `IDEMPOTENCY_CONFLICT`; H-55 INBOX-82 same event_id + mutated sequence =
    `IDEMPOTENCY_CONFLICT`, fresh event skipping the next sequence =
    `EVENT_SEQUENCE_GAP`, contiguous event commits (cursor 3→4).

## R2-P1-FIX2 run — 2026-11-29 (53 scenarios)

- Environment: disposable PostgreSQL 16 instance (existing local
  `aipm-dev-postgres` container) on 127.0.0.1:16433, ephemeral database
  `sem_inbox_acceptance_<ts>` created from `fixture_schema.sql`, dropped after
  the run (`pg_database` residue check: 0).
- Driver: `run_acceptance.py` — two independent connections + barriers,
  injected mid-transaction failures, at-least-once gap-retry.
- Static checks: `py_compile` clean, `pyflakes` clean.
- Final result: **53 passed, 0 failed** (49 R2-P1 scenarios all retained and
  green; 4 new).
- R2-P1-FIX2 additions (fail-closed host-isolation identity):
  - Consumer: BOTH dispositions lock the projection and verify existence +
    real binding + exact runner tuple/binding_epoch BEFORE any branch;
    `host_physically_isolated` additionally requires the recorded process
    identity — `RESOLUTION_PROCESS_IDENTITY_UNAVAILABLE` when the projection
    has no launch/containment identity (no skip-when-empty comparison, no
    default/inferred identity), then exact `launch_id`/`containment_id`
    equality (`RESOLUTION_LAUNCH_MISMATCH`/`RESOLUTION_CONTAINMENT_MISMATCH`).
  - Group 10 (INBOX-77..80): H-50 complete physical isolation with unrecorded
    identity → fail-closed rejection, Inbox/observation/projection/last_event
    pair/cursor all unchanged; H-51 partial identity (launch-only,
    containment-only) proven unrepresentable by the DDL all-or-nothing
    process-identity CHECK; H-52 same event_id + same payload replayed after
    the identity is recorded (sequence advances 2→3 per the contiguous cursor;
    acceptance exactly once, Inbox=observation=cursor=3); H-53
    `inspection_inconclusive` passes the binding gate — wrong epoch/boot/
    supervisor and no-binding cases reject with full rollback, the complete
    matching inconclusive stays observation-only (projection untouched,
    cursor advances).
  - Scenario adaptations forced by the tightened contract (no assertion
    weakened): H-40/H-42/H-44/H-45/H-46/H-47 now record the process identity
    via `harness.process_observed` (started) before the accepted
    `host_physically_isolated` delivery; H-45/H-46 repaired replays reuse the
    recorded identity values.

## R2-P1 run — 2026-11-29 (49 scenarios)

- Environment: disposable PostgreSQL 16 instance (existing local
  `aipm-dev-postgres` container, PostgreSQL 16) on 127.0.0.1:16433, ephemeral
  database `sem_inbox_acceptance_<ts>` created from `fixture_schema.sql`,
  dropped after the run (`pg_database` zero residue verified: 0).
- Driver: `run_acceptance.py` — two independent connections + barriers,
  injected mid-transaction failures, at-least-once gap-retry.
- Final result: **49 passed, 0 failed** (first run).
- R2-P1 additions on top of the 44 R2 scenarios (WP-SEM-P0-CLOSURE-R2-P1-FIX;
  mirrors sem PR #5 D07-F01..F03: `launch_id`/`containment_id`/`reason` are
  required in `HostIsolationResolutionAppliedPayload` for every disposition):
  - Group 9 (R2-P1 seventh-event field completeness): H-45 INBOX-72 missing
    `launch_id` → `RESOLUTION_INCOMPLETE`, full Inbox+observation+projection+
    cursor rollback, repaired same-event_id replay applies; H-46 INBOX-73
    missing `containment_id` likewise; H-47 INBOX-74 missing/empty `reason`
    and empty `containment_id` each rejected, only the complete event commits;
    H-48 INBOX-75 requiredness is disposition-independent (incomplete
    `inspection_inconclusive` rejected, complete one stays observation-only);
    H-49 INBOX-76 `launch_id`/`containment_id` exact-match against the
    recorded process identity (`RESOLUTION_LAUNCH_MISMATCH` /
    `RESOLUTION_CONTAINMENT_MISMATCH` rejections, matching copies apply).
  - Consumer alignment in the same harness path: `harness.process_observed`
    (started) now reads `launch_id`/`containment_id` at the payload top level
    per `ProcessObservedPayload` (platform-sem-v1.schema.yaml); the nested
    `process_identity` shape was never exercised by any prior scenario.
- All 44 previous scenarios unchanged and still green (no coverage reduction).

## R2 run — 2026-11-29 (44 scenarios)

- Environment: disposable `postgres:16` container (PostgreSQL 16.16) on
  127.0.0.1:16433, ephemeral database `sem_inbox_acceptance_<ts>` created from
  `fixture_schema.sql`, dropped after the run (`pg_database` zero residue
  verified).
- Driver: `run_acceptance.py` — two independent connections + barriers,
  injected mid-transaction failures, at-least-once gap-retry.
- Final result: **44 passed, 0 failed**.
- R2 additions on top of the 30 R1 scenarios:
  - Group 6 (R2-04 lock-order concurrency): H-31 INBOX-58 concurrent identical
    event_id (one applies, one duplicate ACK); H-32 INBOX-59 first binding vs
    its exact duplicate concurrently (bound exactly once, both writers follow
    the single lock order).
  - Group 7 (R2-03 eligible/last_event semantics): H-33..H-39 INBOX-60..66 —
    legal eventless `eligible` row, eligible→bound first-binding transition,
    first-bind failure keeps `eligible` with `last_event_id` NULL, epoch=2
    rejected as a first binding, `last_event` pair CHECK truth table,
    `released_unbound` requires a real event identity, duplicate first binding
    never rewrites the projection.
  - Group 8 (R2-05 host-isolation resolution event): H-40..H-44
    INBOX-67..71 — exact tuple+epoch match application, old-boot/old-epoch
    anti-misuse rejection, duplicate no-rewrite, `inspection_inconclusive`
    observation-only, event-driven isolation→authorized rebind full flow.
- R1 contract-defect fix still verified by H-20/H-26 (sixth-event tombstone
  CHECK) and the full group 4 pass list.

## R1 run — 2026-11-28 (30 scenarios)

30 passed, 0 failed after three iterations; the run exposed and fixed the
binding_epoch observation-CHECK defect (sixth event legitimately carries no
epoch). Full pass list preserved in git history of this file.
