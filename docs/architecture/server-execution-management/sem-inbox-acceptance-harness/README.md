# SEM Callback Inbox Acceptance Harness

- Status: TEST-ONLY executable acceptance harness (latest run 2026-11-29)
- Validates: [SEM Callback Inbox — Exact DDL and Concurrency Design](../sem-callback-inbox-ddl-and-concurrency-design.md) §3/§13/§14
- Scope boundary: this is **not** the production callback adapter, **not** an
  ai-pm migration, and **not** bilateral live HTTP integration. It executes the
  candidate DDL and transaction algorithm against a real, ephemeral PostgreSQL
  16 database and drops that database afterwards.
- CI: this harness runs in GitHub Actions as the
  `SEM Inbox PostgreSQL Contract Tests` workflow
  (`.github/workflows/sem-inbox-contract-tests.yml`) against a PostgreSQL 16
  service container; see RESULTS.md for the local evidence record.

## What it proves

Real-PostgreSQL, two-connection execution of the §13 transaction algorithm
(authoritative lock order: Run FOR UPDATE → execution projection FOR UPDATE →
Inbox uniqueness arbitration → Run observation → cursor CAS → COMMIT) and the
§14 canonical single-table projection rules, across 55 scenarios:

- INBOX-01..09/19/20/21/24/25/26/34/36..38 baseline + idempotency + atomicity
- INBOX-50..57 sixth-event tombstone and projection races
- INBOX-58/59 lock-order concurrency (identical event id; first binding vs
  its duplicate concurrently)
- INBOX-60..66 eligible/last_event semantics (R2-03)
- INBOX-67..71 host-isolation resolution event application (R2-05)
- INBOX-72..74 rejection classes (R2-P1-FIX4): INBOX-72/73 = case A — incomplete resolution candidates (missing/empty launch_id/containment_id/reason) fail the §7.3 SEM pre-append validation BEFORE any sequence is allocated (no durable event, nothing delivered to AI-PM); the corrected D-03 record first-appends sequence 3 exactly once and is accepted; INBOX-74 = case B — an appended-but-rejected resolution keeps its sequence (no substitute event_id, later events EVENT_SEQUENCE_GAP, cursor blocked) and business continues on a new execution_id via a minimal SEM durable-stream TEST MODEL (not the production sequencer)
- INBOX-75..76 seventh-event requiredness and exact-match at the AI-PM boundary: disposition-independent requiredness (`RESOLUTION_INCOMPLETE` with full rollback), launch/containment exact-match against the recorded process identity (R2-P1)
- INBOX-77..80 fail-closed identity: physical isolation rejected while the process identity is unrecorded (partial identity is unrepresentable by DDL CHECK), scheme-A legal order (started precedes resolution; identical-envelope replay is duplicate), `inspection_inconclusive` gated by binding identity before its observation-only branch (R2-P1-FIX2)
- INBOX-81..82 envelope identity immutability: same event_id with mutated payload or mutated sequence is IDEMPOTENCY_CONFLICT; sequence skips are EVENT_SEQUENCE_GAP; an appended event is never replaced or rewritten (R2-P1-FIX3, tightened by R2-P1-FIX4)
- BIND-01..14 binding-projection rules and races
- UNBOUND-01..10 unbound-release tombstone semantics
- DDL backstops: partial unique sequence index, observation detail CHECK,
  projection state/tuple/last-event-pair CHECKs, source CHECK truth table

Result ledger: [RESULTS.md](RESULTS.md).

## Running

Requirements: Python 3 with `psycopg2-binary`, network reachability to a
disposable PostgreSQL 16 instance. The harness creates and drops its own
database; the target server must allow `CREATE DATABASE`.

```bash
python run_acceptance.py --dsn postgres://<user>:<password>@127.0.0.1:5432/postgres
```

On unexpected termination the ephemeral database may leak; clean it with:

```sql
DROP DATABASE sem_inbox_acceptance_<ts> WITH (FORCE);
```

The CI workflow performs the same check and fails if any
`sem_inbox_acceptance_%` database survives the run.

## Files

- `fixture_schema.sql` — test-only fixture schema (mirrored baseline
  constraints + candidate §3/§14 DDL). Never apply to a shared database.
- `run_acceptance.py` — the 55-scenario driver with deterministic barriers,
  injected mid-transaction failures, and at-least-once gap-retry semantics.
- `RESULTS.md` — recorded run output.
