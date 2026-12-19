# DEV-REVIEW-068-V0.3 — Independent Incremental Review Request

- Review ID: DEV-REVIEW-068-V0.3-IND
- Parent Task: DEV-TASK-068
- Exact target: `docs/cognition/ROOMKIT-COGNITION-SERVICE-INTEGRATION-CONTRACT-CANDIDATE-V0.3.md`
- Candidate blob: `75d81f40fab70ae0aba6b6adf972b8f8c76bc944`
- Candidate creation commit: `0c1c52b83380c4a989accf89ba62c4e4ae3ab81f`; final correction commit: `1ee041a20b8f4723455be50bb7226bc8d4e31f85`
- Review date: 2026-12-18
- Status: **REQUEST PACKAGE READY — independent reviewer not yet assigned**
- Review type: Adversarial incremental architecture / concurrency / recovery / Git integrity review
- Source baseline: `Idevance/congition/main@ade66d5584856921bcddedcc451f46615bea211a`

## 1. Independence

The reviewer must not be the V0.3 Candidate author. The V0.2 independent review verdict was REVISE and is the primary input to this incremental review. The V0.3 author self-review is included as a checklist only; it is not independent evidence and must not be treated as acceptance.

If a genuinely independent reviewer is unavailable, leave this review pending. Do not relabel an author self-review as independent.

## 2. Mandatory reading order

Read the audit and source-evidence materials first, then the design:
1. Owner-provided independent V0.2 review result (REVISE; IND-068-01…09).
2. V0.1 adversarial review result and V0.2 author self-review, to understand prior findings and limitations.
3. RoomKit Filesystem V1 Task 00–05 taskbooks and exact implementation source evidence at `congition/main@ade66d5584856921bcddedcc451f46615bea211a`.
4. cognition-fs `audit.rs`, `workspace.rs`, `lib.rs`, mutation-audit tests and concurrency tests.
5. IV-COG-REWRITE-001, KB V1 baseline, PC V1 candidate, ProjC data/governance baseline, CUT Protocol V1, central/local AGENTS.md.
6. Exact V0.3 candidate and V0.3 author self-review.

Record exact revisions read. A link alone is not proof of reading.

## 3. Review questions

### A. IND-068-01 — one process per directory and recovery takeover
- Does V0.3 correctly distinguish multiple service instances from one active Writer process per canonical directory?
- Is the DB lane owner/generation model sufficient to preserve FIFO while ensuring no two processes mutate the same directory?
- Is it correct that lease expiry/heartbeat timeout enters `recovery_pending` but never authorizes immediate takeover?
- Is the requirement that the old process be proven terminated or reliably fenced before a new process begins sufficiently precise, testable and implementable?
- Does the review identify the physical topology dependency (same host/shared filesystem vs multi-host) without pretending it is solved?
- Is it clear that DB CAS/row locks/TTL alone do not stop a paused old process from resuming?
- Does the per-Workspace in-memory lock in cognition-fs correctly remain scoped to one Workspace instance/process rather than being treated as a cross-process lock?

### B. IND-068-02 — business correction and partial unaccepted work
- Is the rule "accepted CUT is immutable; correction is a new CUT" consistently applied?
- Does V0.3 avoid redefining/removing the Proposed CUT Protocol's `discarded` terminal vocabulary?
- Are partial unaccepted filesystem mutations reconciled through exact journaled operations rather than silently discarded or rolled back?
- Are compensating operations constrained to the recovery context and journal?

### C. IND-068-03 — staged digest integrity
- Is equality required between journal completion evidence, observed working-tree bytes and private-index staged blobs/tree?
- Are create/replace/delete/move cases complete?
- Do missing digests, unexpected paths, path-prefix violations and mismatches fail closed?
- Does the candidate correctly state that a private Git index is not a working-tree snapshot?

### D. Remaining findings
- Are operation-specific idempotency predicates for create/replace/delete/move safe and complete?
- Is the recovery action allowlist sufficiently bounded?
- Is audit-context scope accurately derived from exact source and test evidence?
- Are lease owner, generation, expiry, heartbeat and authoritative time semantics explicit?
- Is commit recovery bounded to branch-reachable history with sufficient request/CUT/manifest/parent/tree identity?
- Are torn journal tails and terminal-state-driven outbox recovery adequately specified?
- Is worktree drift treated as an integrity incident rather than adopted?

### E. Authority and protocol
- Are KB, PC and ProjC independent authorities with separate repositories and Git histories?
- Is DB strictly operational coordination/recovery and not canonical cognition content authority?
- Is KB still operable without requiring PostgreSQL?
- Does ProjC retain one repository, one directory per Project, per-Project Writer lanes and repository-wide Git serialization?
- Does CUT Protocol V1 remain Proposed with wire-level bindings TBD?
- Are no new source/API/schema/database/deployment decisions smuggled into the candidate?

## 4. Required reviewer output

- Verdict: PASS / PASS WITH CONDITIONS / REVISE / REJECT.
- Findings with severity, exact section, impact, evidence and required disposition.
- Explicit disposition of IND-068-01 through IND-068-09.
- At least one multi-instance same-directory contention/recovery trace.
- At least one stale-process pause/lease-expiry/takeover trace.
- At least one ProjC cross-Project mutation/private-index commit trace.
- Crash recovery traces for intent, mutation, completion, Git ref, terminal state and outbox.
- Required future conformance/fault-injection tests.
- Open Owner decisions and implementation prerequisites.
- Explicit statement that the review does not authorize implementation, DB product/schema selection, protocol freeze, API/MCP, deployment or merge.

## 5. Scope

Documentation/design review only. No changes to `Idevance/congition` source/tests, database, schema/migrations, APIs, MCP, CI, runtime, deployment or production data. No CUT Protocol V1 freeze. No implementation PR or merge.
