# DEV-REVIEW-068-V0.3 — Independent Incremental Review Result

- Review ID: DEV-REVIEW-068-V0.3-IND
- Parent Task: DEV-TASK-068
- Reviewer: WorkBuddy AI agent (independent; not the V0.3 Candidate author; V0.2/V0.3 author self-reviews were not treated as evidence of correctness)
- Review date: 2026-12-18
- Reviewed target (exact blob): `docs/cognition/ROOMKIT-COGNITION-SERVICE-INTEGRATION-CONTRACT-CANDIDATE-V0.3.md` @ blob `75d81f40fab70ae0aba6b6adf972b8f8c76bc944` (30,725 bytes). No other version was substituted.
- Source baseline verified: `Idevance/congition@ade66d5584856921bcddedcc451f46615bea211a`
- Independence statement: the V0.3 author self-review (PASS WITH CONDITIONS) was read **after** forming the independent source-verification conclusions and was used only as a cross-check, never as evidence.

## 0. Verdict

**PASS WITH CONDITIONS.**

All nine V0.2 independent findings (IND-068-01…09) are resolved at the design-invariant level with correct fail-closed semantics, and the candidate's claimed cognition-fs source facts were independently re-verified against the exact baseline and found **accurate**. The remaining gaps are specification-completeness items for the multi-instance runtime (Git-lock scope, journal reachability, normative stale-generation checks) and Owner-level physical-topology/fencing decisions. None changes an invariant; all are dischargeable as conditions below. Implementation design sign-off requires C1–C4; source implementation remains unauthorized regardless.

---

## 1. Materials actually read (versions)

**Full read**
- V0.3 Candidate blob `75d81f40fab70ae0aba6b6adf972b8f8c76bc944` (exact review target).
- `docs/dev/reviews/DEV-REVIEW-068-v0.3-roomkit-cognition-integration-contract-review-request-2026-12-18.md` @ main.
- `docs/dev/reviews/DEV-REVIEW-068-v0.3-roomkit-cognition-integration-contract-author-self-review-2026-12-18.md` @ main.
- `protocol/CUT-PROTOCOL-BASELINE-V1.md` @ main (full; terminal vocabulary, idempotency, callback recovery).
- `docs/dev/tasks/DEV-TASK-068-roomkit-cognition-service-integration-contract-design.md` @ main (full incl. §12 V0.3 revision log).
- Central `AGENTS.md` @ main (full).
- `Idevance/congition@ade66d55…`: `crates/cognition-fs/src/workspace.rs` (full, 492 lines), `crates/cognition-fs/src/audit.rs` (full, 370 lines).

**Targeted read (sections relevant to this review)**
- `docs/dev/reviews/DEV-REVIEW-068-roomkit-…-candidate-review-result-2026-12-17.md` (V0.1 REVISE, R068-01…08).
- `docs/dev/reviews/DEV-REVIEW-068-v0.2-…-author-self-review-result-2026-12-17.md` @ branch `design/dev-task-068-candidate-v0.2-remediation`.
- `docs/cognition/KB-PC-PROJC-INDEPENDENT-REWRITE-ARCHITECTURE-BASELINE-V1.md` — structure, §1–3 (authorities, Markdown+Git authority), §16.1.1 (Workspace model / topology). Note: "IV-COG-REWRITE-001" refers to this baseline document; no file named `IV-COG-REWRITE-001` exists in the repo tree (verified via tree listing).
- `docs/governance/decisions/IV-COG-REWRITE-002-DEV-TASK-066-PR64-RECONCILIATION-2026-12-17.md` — §1 decision (ai-pm is not an implementation home; legacy = evidence only).
- `docs/cognition/KB-V1-DESIGN-BASELINE.md` — authority/storage/no-second-gate sections; `docs/cognition/PC-V1-SERVICE-DESIGN-CANDIDATE-2026-12-17.md` — DRAFT status, fixed human decision gates; `docs/cognition/PROJC-DATA-MODEL-AND-GOVERNANCE-BASELINE-V1.md` — relationship authority and PostgreSQL→Git migration gap.
- `docs/cognition/README.md`, `docs/cognition/loading-policy.md` — boundary/terminology/PC-vs-ProjC sections.
- RoomKit Filesystem V1 Task 00 (audit), Task 01, 03, 05 taskbooks (key contracts: revision-required mutations, created-directories reporting, consolidated security verification); Tasks 02/04 fetched.
- `Idevance/congition@ade66d55…`: `revision.rs` module documentation; tests inspected at assertion level: `tests/concurrency.rs`, `tests/mutation_audit.rs`, `tests/permit_binding.rs`, `tests/isolation.rs`; `lib.rs` public export surface.

**Access notes / disclosures**
- The V0.2 **independent** review result is not present in this repository; it was delivered in the project conversation and is referenced by the V0.3 review request (§1) and candidate §16. This review used that finding list (IND-068-01…10) as the remediation baseline and independently re-derived each disposition; no V0.2 conclusion was accepted on the reviewer's own authority alone.
- The GitHub token in this session cannot access `Idevance/congition` via the REST API (403). The exact baseline commit was obtained by SSH `git fetch origin ade66d5584856921bcddedcc451f46615bea211a` (fetch-by-SHA validates the commit), then read from the checkout. All source facts below cite that checkout.

---

## 2. Source verification results (congition @ ade66d55…)

| # | Fact claimed by V0.3 (§2/§6.4) | Verification | Evidence |
|---|---|---|---|
| S1 | Workspace mutation lock and audit-context slot are per in-process instance | ✅ Confirmed | `workspace.rs:127` `lock: Arc<RwLock<()>>`; `workspace.rs:132` `audit_context: Mutex<Option<AuditContext>>`; both created per `Workspace::open` (`workspace.rs:147–164`). No global lock exists |
| S2 | `MutationPermit` serializes only within the issuing Workspace instance | ✅ Confirmed | Permits carry `owner: WorkspaceId` and every API calls `require_own_permit` → `FsError::ForeignPermit` (`workspace.rs:59–117, 197–207`); test `every_mutation_api_refuses_a_foreign_permit` (permit_binding.rs:103) |
| S3 | Opening the same root in another process does not share lock/audit context | ✅ Confirmed | `WorkspaceId` is minted from a process-global counter (`workspace.rs:60–65`); tokio primitives are process-memory only. `two_workspaces_on_the_same_root_are_distinct` (permit_binding.rs:282) proves even two instances **in one process** on one root are distinct and not mutually serialized |
| S4 | Audit context is optional; context-free mutation events are deliberately permitted | ✅ Confirmed | `audit.rs:24–29` ("events still carry every adapter-known field with cut_id/writer_run absent rather than being dropped"); test `without_a_context_the_adapter_known_fields_are_still_recorded` (mutation_audit.rs:219) |
| S5 | `set_audit_context`/`clear_audit_context` serialize with mutations (permit-required) | ✅ Confirmed | `audit.rs:216–268` — context changes take the exclusive mutation permit; the documented residual ("multiple Writers… discipline lives with the trusted service", audit.rs:222–227) is exactly what V0.3 §6.4 assigns to the service adapter |
| S6 | Revision tokens are process/session scoped, not restart-stable | ✅ Confirmed | `revision.rs` docs: per-process session nonce bound into every token; "every token minted by a previous process fails verification (fail closed across restarts)"; ledger "live only in process memory" |
| S7 | `MutationAuditEvent` is immutable, returned (not persisted), timestamp is not ordering authority | ✅ Confirmed | `audit.rs:10–15` (pub(crate) construction, no setters), `audit.rs:320–327` (timestamp "evidence, not ordering authority") |
| S8 | cognition-fs does not coordinate two service instances on one directory | ✅ Confirmed | No cross-process primitive exists in the crate (S1–S3); `isolation.rs` proves per-instance independence, never cross-process exclusion |

**Conclusion:** V0.3 §2 "Relevant verified source facts" and §6.4 are **accurate**, and §2's claim "This candidate does not require changing cognition-fs" is correct — all required enforcement is service-side.

---

## 3. Findings summary

### 3.1 Disposition of IND-068-01…09

| Finding | Severity | Candidate Section | Evidence | Verdict | Required Action |
|---|---|---|---|---|---|
| IND-068-01 stale Writer after lease expiry / physical exclusivity | P1→resolved | §1(4), §3, §6.1–6.2 | Normative "at most one process may hold write authority per canonical directory"; lease expiry → `recovery_pending`, never takeover authorization; takeover invariant requires prior process proven terminated or reliably fenced; §6.2 explicitly states DB CAS/row lock/TTL alone cannot prove it; fail-closed default: if termination/fencing cannot be proven, lane stays blocked. Consistent with Owner-confirmed constraints and Taskbook §7 | **Resolved at invariant level** | C1: implementation design must select the physical topology (single host/shared FS vs multi-host) and the concrete termination-proof/fencing mechanism, and prove the takeover invariant by fault injection (pause, heartbeat loss, kill). The mechanism must derive termination proof from a kernel/resource-held ownership token (e.g., a lifetime-held exclusive lock released only by process death) or an equivalent resource-enforced ownership — not from heartbeat inference |
| IND-068-02 discard/revert of accepted or partial content | P1→resolved | §8 (Business correction / recovery) | Owner rule adopted: accepted CUT immutable; correction is a new CUT writing the desired prior value (§8 example A→B then B→A); CUT Protocol V1 outcome vocabulary (accepted/discarded/failed) untouched — verified against `CUT-PROTOCOL-BASELINE-V1` §3.3/§7/§8; partial unaccepted mutations reconciled via journaled compensating **forward** operations, `recovery_blocked` when attribution is impossible; `failed` may not be used to release an ambiguous lane | **Resolved** | V3-05 (P3 below): state explicitly that for **uncommitted** speculative edits the HEAD blob content is the authoritative pre-image source for a compensating operation, applied only after digest verification against the journaled precondition |
| IND-068-03 optional ("where available") digest verification | P1→resolved | §7.2 steps 6–7, §8 | Mandatory three-way equality: journal completion ↔ observed working-tree bytes ↔ private-index staged blob/tree; "No optional `where available` digest check is permitted for a content-bearing operation. Missing or mismatched evidence prevents commit"; create/replace digest equality, delete exact-path absence, move source-absence + destination digest; private index explicitly "is not a snapshot of the working tree" (§7.2 closing paragraph) | **Resolved** | None beyond C3/C4 conditions; conformance tests §15(10)(14)(15) cover it |
| IND-068-04 operation idempotency predicates | P2→resolved | §5.2 | Per-kind predicates with explicit ambiguous states: create (absent / digest-match / else ambiguous), replace-edit (pre-image digest / post-image digest / else), delete (existence+pre-image vs proven absence), move (exact before/after pair states; both-present/both-absent/conflicting-dest ambiguous). Envelope now carries precondition content digest for byte-bearing operations (§4) | **Resolved** | Edge case verified harmless: replace whose post-image equals pre-image records "not executed" and retries to the same content (idempotent) |
| IND-068-05 recovery action allowlist | P2→resolved | §5.2, §8, §13 | Bounded allowlist: exact intent replay, evidence-backed recovered completion, journaled compensating forward operation in a controlled recovery context, explicit adjudication; no unjournaled file mutation; no second same-directory Writer; no lane release while ambiguous | **Resolved** | Adjudication operator workflow (who, what inputs, what records) is an implementation-design item |
| IND-068-06 audit-context scope | P2→resolved | §2, §6.4 | Independently verified from source (S1–S5 above). The candidate's statements match `workspace.rs`/`audit.rs` exactly, including the source's own residual note that multi-Writer context discipline belongs to the service | **Resolved (source-verified)** | C4 below: make "exactly one write-capable Workspace instance per canonical directory per process" normative — source shows even same-process double-opens are unsynchronized (S3) |
| IND-068-07 lease/generation/heartbeat semantics | P2→resolved | §6.1–6.2, §13 | Owner record fields enumerated (service, directory, request/CUT, instance ID, process identity, generation, lease/heartbeat, recovery state); expiry → `recovery_pending`; generation is "an additional stale-owner identity and audit guard, not a substitute for physical exclusivity" | **Resolved at contract level** | V3-06 (P3 below): heartbeat measurement/authoritative time source to be defined with the fencing mechanism (C1); C3 below: stale-generation side-effect rejection must be normative, not test-only |
| IND-068-08 Git commit-recovery search scope | P3→resolved | §9 | Search bounded to branch-reachable history by request/CUT/manifest identity + parent/tree/path evidence; explicit refusal to search unbounded dangling/unreachable objects; conflicting/multiple matches block | **Resolved** | None |
| IND-068-09 torn journal / outbox recovery | P3→resolved | §5.2 (torn tail), §5.3, §9 | Torn tail ignorable only when verified prior records are intact **and** no side effect could have occurred after the last verified intent (protocol guarantees mutation only follows durable intent), otherwise `recovery_blocked`; outbox reconstructed from durable terminal accepted state with the same request identity; never repeats the content commit | **Resolved** | None |

### 3.2 New findings (V0.3)

| Finding | Severity | Candidate Section | Evidence | Verdict | Required Action |
|---|---|---|---|---|---|
| V3-01 Repository-wide Git lock scope is unstated under multi-instance | **P2** | §7.2 ("Under the repository-wide Git lock"), §10, §3 | Owner model permits different Project lanes owned by **different processes/instances**; both need Git operations on one repository. The candidate never states that the Git lock is **instance-spanning (cross-process)**; a per-instance in-memory lock would satisfy the letter of the text while allowing two instances to run Git concurrently. Correctness backstop exists — CAS ref update (§7.2 step 9) plus Git's own ref lockfiles keep ref advancement safe (worst case: wasted CAS retries; a transiently unreferenced commit object pruned by a concurrent `gc` surfaces as a failed CAS, i.e. fail-visible, not corrupt) — but the invariant "Git operations remain serialized at the repository boundary" (Taskbook §7 / baseline §16.1.1) requires a cross-process lock | Condition (C2a) | Add one normative sentence to §7.2/§10: the repository-wide Git lock must be held across service instances (e.g., repository-scoped file lock in the service durability domain); mechanism selected in implementation design |
| V3-02 Journal/coordination reachability across instances is unstated | **P2** | §5.1, §5.2, §14(4)(5) | §5.2 recovery "replays journal records" — the recovering instance may be a different process/host than the crashed writer. The journal must therefore live in a durability domain reachable by **every** instance that can own the lane (shared filesystem or the coordination store's backend); the candidate says only "outside canonical content directories and excluded from Git staging". If the journal were instance-local, takeover recovery is impossible and the lane can never unblock | Condition (C2b) | Add one normative sentence to §5.1: journal storage must be reachable by any instance that may take over the lane, within the topology decided under §14(4)/(5) |
| V3-03 Same-process double-open of a write-capable Workspace | P3 | §6.4 | Source fact S3: two Workspace instances on one root are unsynchronized even in one process (permit_binding.rs:282). §6.4 says the lane-owning process "creates/uses a write-capable Workspace" but does not normatively forbid a second instance in the same process | Condition (C4) | Normative rule + conformance test: exactly one write-capable Workspace instance per canonical directory per process |
| V3-04 Stale-generation side-effect rejection is test-only | P3 | §6.2, §13, §15(11) | §15(11) requires "stale process/generation cannot mutate, complete journal, enter Git critical section or persist terminal state", but no normative §5/§6/§8 sentence mandates the generation check at those side-effect points; §6.2 calls generation "an additional… guard". Defense-in-depth should be stated as a requirement, since it is the last barrier if physical enforcement is ever misconfigured | Condition (C3) | One normative sentence: every filesystem mutation, journal completion append, Git-critical-section entry and terminal persistence must be rejected when the writer's generation/process identity is no longer the lane owner |
| V3-05 Pre-image source for compensating operations | P3 | §8 | Compensation for uncommitted speculative edits is a "new journaled forward operation"; the authoritative pre-image source (HEAD blob content, applied only after digest match against the journaled precondition) is not stated. Under the service-only-worktree Owner rule this is safe and derivable; unstated, an implementer might reintroduce unsafe `checkout` | Clarification | Add the digest-verified HEAD-blob pre-image rule to §8 |
| V3-06 Heartbeat authoritative time source | P3 | §6.2 | Heartbeat timeout implies time measurement; V0.3 correctly bans timestamps for **ordering** (§5.4) but does not designate the authoritative clock/measurement semantics for lease expiry | Clarification | Define measurement semantics together with the C1 mechanism (single authority, monotonic-enough, tolerance) |

### 3.3 Authority and protocol checks (§3 questions E)

- KB / PC / ProjC independent authorities, separate repositories and Git lanes: ✅ preserved (§3, §11; consistent with baseline §2/§16.1.1).
- DB is operational coordination/recovery only, never content authority: ✅ (§1, §5.3; journal likewise "operational recovery metadata, not a second content authority").
- KB operable without PostgreSQL: ✅ (§5.1, §14(4) — coordination backend remains an open choice; the no-PostgreSQL constraint is restated).
- ProjC: one repository, one directory per Project, per-Project lanes, repository-wide Git serialization: ✅ (§3, §7; matches baseline §16.1.1/§16.2).
- CUT Protocol V1 remains Proposed, wire-level TBD; no transport/route/schema frozen: ✅ (§14, §15; terminal vocabulary unchanged — verified against protocol §7/§8).
- No DB product/schema, host orchestration, API/MCP or deployment decision smuggled in: ✅ (§14 explicitly open; fencing/topology explicitly listed as open in §14(5)).
- Legacy ai-pm: evidence only ✅ (consistent with IV-COG-REWRITE-002 §1).

---

## 4. Concurrency and crash traces

Each trace states: DB / Writer process / Journal / Working tree / Git / can later requests proceed / recovery action and safety basis.

### T1 — Two service instances contend for the same KB Writer
1. DB: KB lane `free`, requests R1 (older), R2 queued. Instance I1 and I2 both attempt acquisition.
2. Atomic acquisition (single durable row CAS): I1 wins, records owner instance/process/generation g1. I2 loses, **must not open a write-capable Workspace for the KB root** (§6.1) — verified against source: cognition-fs would happily allow a second independent instance (S3), so this prohibition is purely service-contract and must be enforced by the scheduler process (condition C4 strengthens it).
3. I1 processes R1: journal intents/completions in its journal partition; worktree mutations; commit; terminal `accepted` durable; outbox persisted; lane released.
4. DB: R2 head. I2 (or I1) acquires with generation g2 and starts.
5. If I1 crashed mid-R1 instead: lane → `recovery_pending`; R2 waits; recovery reconciles I1's journal (reachable per C2b) before any new Writer.
- Later requests proceed only after durable terminal + no ambiguity. Safety: DB-durable FIFO + single-lane-owner + no-competing-open rule.

### T2 — Two service instances contend for one ProjC Project Writer
Same as T1 with directory scoping: only the Project's directory is affected; other Projects' lanes are independent (§6.1: an instance may own multiple distinct-Project lanes; each directory keeps its own exclusive Writer process). A blocked Project lane never head-of-line blocks other Projects (§6.3, conformance §15(3)).

### T3 — ProjC Projects A and B mutate concurrently; commits run sequentially
1. WA mutates `A/x.md` (intent→mutation→completion flushed); WB mutates `B/y.md` concurrently — different directories, different processes, no shared lock (source-verified independent Workspaces, S1/S3).
2. WA enters the repository-wide Git lock (cross-process per C2a): private index from HEAD H, stage `A/x.md` only; three-way digest equality holds; commit CA(parent=H); CAS H→CA; evidence durable; terminal accepted; release lock. B's worktree bytes were never read into WA's index (explicit paths only).
3. WB then acquires the lock: private index from CA, stage `B/y.md`; commit CB(parent=CA); CAS. CB's tree contains A's committed content — tree inheritance, no lost update.
4. Adversarial variant: an out-of-policy external edit changed `A/x.md` after completion → staged blob digest ≠ journal completion digest → hard integrity failure (§7.2 step 7), commit refused; worktree preserved; lane blocked. This is exactly the V0.2 IND-068-03 scenario; V0.3 now fails closed by rule, not by availability of evidence.
- Safety basis: private per-CUT index + explicit-path staging + mandatory digest equality + CAS; B never enters A's manifest path set.

### T4 — Writer process pauses; heartbeat/lease expires; old process resumes
1. W1 (generation g1) holds the lane; intent for op N flushed; OS pauses W1. Heartbeat times out → DB lane `recovery_pending` (not takeover authorization).
2. A replacement process must **not** begin: §6.2 invariant. Under a kernel-held ownership token (C1), the paused W1 still holds the token, so acquisition fails and the directory stays blocked — expiry alone never becomes takeover.
3. Case a — W1 resumes and completes its request normally: heartbeat resumes, lane returns to owned; no second Writer ever wrote; journal coherent.
4. Case b — W1 resumes **after** operators confirm termination is impossible to establish and lane stays blocked: no new writes; later same-lane requests wait; recovery/adjudication only via the §5.2 allowlist.
5. Case c — W1 dies while paused: token released by the kernel; acquisition then succeeds **and constitutes termination proof**; recovery replays the journal per predicates before admitting new work.
- The decisive property: takeover never relies on "the lease said expired"; it relies on resource-held ownership. This is why DB CAS/TTL alone is explicitly insufficient (§6.2) — confirmed as a design requirement, mechanism deferred to C1.

### T5 — Crash after journal intent flush (before mutation)
- DB: lane owned by g1, recovery_pending after crash. Journal: intent(N) durable, no completion. Worktree: unchanged. Git: unchanged.
- Recovery: predicate says not-executed → retry with same operation_id only if the kind's idempotency predicate permits (§5.2), or record ambiguity → blocked. Subsequent same-lane requests wait. Safety: mutation never precedes durable intent (§5.1 step 3), so "intent without completion" plus "precondition intact" proves no side effect.

### T6 — Crash after filesystem mutation, before completion record
- Journal: intent(N) durable. Worktree: postcondition applied (possibly torn on a partial write). Git: unchanged.
- Recovery: exact postcondition (digest/path evidence) → recovered completion recorded from observed bytes; precondition-only → retry per predicate; neither/both → `recovery_blocked`, worktree preserved. Torn writes land in blocked — safe.
- Later requests blocked until reconciliation. Safety: postconditions are digest-exact; no guessing (§5.2).

### T7 — Crash after Git ref update, before terminal state persisted
- Git: CA committed and reachable, parent=expected H; commit metadata binds request/CUT/manifest digest. Journal/DB: no commit evidence, no terminal state.
- Recovery: branch-reachable search finds exactly one matching commit; parent/tree/path evidence validated → commit evidence recorded durably → terminal persistence continues (§9). No second logical commit.
- Variant: commit object created, ref not advanced (dangling) → recovery rebuilds from current HEAD with CAS; dangling object left to gc (not searched, per §9).
- Variant: branch advanced externally/incompatibly → no match or ambiguous → block for adjudication; never force-update.
- Later requests wait until terminal durable. Safety basis: identity triple + parent/tree evidence + reachable-only search.

### T8 — Accepted terminal persisted; callback/outbox delivery fails
- DB: terminal `accepted` durable; outbox delivery pending. Git: CA reachable. Journal: complete.
- Recovery (§5.3, §9): outbox reconstructed from the durable terminal state, retried with the same service request identity; callback duplicates are idempotent on the AI-PM side (protocol §9); acceptance is never reversed and no second commit occurs.
- Later same-lane requests proceed (lane released after outbox persistence; delivery retry is outbox-driven, not Writer-bound). Safety basis: terminal-first persistence ordering (protocol §9 rule 1) mirrored by §8 step 6→7 ordering.

---

## 5. Unresolved Owner decisions (unchanged, correctly open)

1. Physical canonical-directory topology and the termination-proof/fencing mechanism (§14(5)) — **must be decided before implementation design sign-off (C1)**.
2. Concrete journal + coordination backend and their durability contracts (§14(4)); KB must not require PostgreSQL.
3. Canonical serialization/digest algorithm for manifest and payload (§14(3)).
4. Authentication/identity claims; CUT wire routes/schemas (§14(1)(2)) — CUT Protocol stays Proposed.
5. Git process/library choice per platform (§14(6)); commit trailer syntax (§14(7)); outbox transport/retry (§14(8)); journal encryption/retention (§14(9)).
6. OS/service-account enforcement that only Cognition service processes may mutate canonical working trees (§14(10)) — Owner rule adopted as constraint; enforcement mechanism remains open.

None of these was silently decided inside V0.3 (checked against §14 and every normative section).

## 6. Implementation prerequisites (conformance/fault-injection to define before source work)

V0.3 §15(1)–(16) is adopted as the required baseline suite; it covers all prior review obligations (multi-instance contention, pause/expiry without takeover, cross-Project isolation, digest mismatch refusal, stale-generation rejection, torn journal, outbox reconstruction, corrective CUT pair, external-edit detection, private-index exclusion, branch-reachable recovery identity). Required additions from this review:

- **A1 (C2a):** two instances execute Git operations on one ProjC repository concurrently; ref advancement and index construction remain serialized by the instance-spanning Git lock; a CAS conflict is impossible while the lock is held (and handled fail-visibly if violated).
- **A2 (C2b):** crash of instance I1 with takeover by instance I2 on another process (same host topology): I2 reads I1's journal and reconciles; no journal partition is unreachable.
- **A3 (C4):** a process attempts a second write-capable Workspace instance for a directory it already holds — rejected by the service layer.
- **A4 (C3):** with the lane's generation advanced, the old generation's every side-effect class (mutation, completion append, Git entry, terminal persistence) is rejected.

## 7. Final statement

- **Verdict: PASS WITH CONDITIONS** for proceeding to the implementation-design Task, subject to conditions C1–C4 (C1 is an Owner decision plus design proof; C2a/C2b are two normative-sentence amendments to the candidate; C3/C4 are normative defense-in-depth rules and conformance additions). V0.2 findings IND-068-01…09 are all resolved; the candidate's cognition-fs source-fact claims were independently re-verified and are accurate.
- This review does **not** authorize: source/test changes in `Idevance/congition`, database/schema/migration selection, API/MCP work, CUT Protocol V1 freeze, deployment, implementation PRs, merges, or marking DEV-TASK-068 Completed. V0.3 remains a DRAFT design candidate; implementation requires separate Tasks and explicit Owner authorization.
