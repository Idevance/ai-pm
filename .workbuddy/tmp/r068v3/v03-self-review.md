# DEV-REVIEW-068-V0.3 — Author Adversarial Self-Review

- Review ID: DEV-REVIEW-068-V0.3-AUTHOR
- Parent Task: DEV-TASK-068
- Target: ROOMKIT-COGNITION-INTEGRATION-CONTRACT-CANDIDATE-V0.3
- Candidate blob: 75d81f40fab70ae0aba6b6adf972b8f8c76bc944
- Review date: 2026-12-18
- Independence: **NOT INDEPENDENT** — performed by the Candidate author.
- Verdict: **PASS WITH CONDITIONS — suitable for independent incremental review only**
- Source baseline: `Idevance/congition/main@ade66d5584856921bcddedcc451f46615bea211a`

## 1. Scope and materials read

This is an author self-review, not an independent acceptance review. The following materials were read before reviewing the candidate:

- Central `Idevance/dev-ai-om/AGENTS.md`, Cognition README and loading policy.
- IV-COG-REWRITE-001, KB V1 baseline, PC V1 service-design candidate, ProjC data/governance baseline and CUT Protocol V1.
- DEV-TASK-068 and RoomKit Filesystem V1 Task 00–05 taskbooks.
- V0.2 Candidate, V0.2 author self-review, V0.2 independent-review request, V0.2 revision plan and the Owner-provided independent review result (REVISE, findings IND-068-01…09).
- `Idevance/congition/main@ade66d5584856921bcddedcc451f46615bea211a`: `crates/cognition-fs/src/audit.rs` blob `a471bc7107ea5c48ccd3e4127edf5193d55e90a9`; `workspace.rs` blob `895d74ffced66d73d9935c5c6a36c25170f7e375`; `lib.rs`; mutation-audit and concurrency tests.

The Owner-provided V0.2 independent review was supplied in the project conversation; it is not represented as a repository-authored independent review artifact.

## 2. Findings disposition

| Finding | Self-review result | Evidence / remaining condition |
|---|---|---|
| IND-068-01 stale Writer after lease expiry | Addressed at invariant level; concrete mechanism intentionally open | V0.3 requires one process per canonical directory and prohibits takeover until prior process termination/fencing is proven. DB CAS/TTL alone is explicitly insufficient. Independent review must decide whether this is sufficiently normative or requires a specific infrastructure contract before design acceptance. |
| IND-068-02 discard/revert pre-image | Reframed to Owner's business rule | Accepted CUT correction is a new CUT; partial unaccepted work is journal-reconciled. CUT Protocol outcome vocabulary is not modified. |
| IND-068-03 optional digest | Addressed | Exact journal completion ↔ observed working-tree bytes ↔ private-index staged blob/tree equality is mandatory; missing evidence fails closed. |
| IND-068-04 operation idempotency | Addressed | Create/replace/delete/move each have explicit pre/postcondition predicates and ambiguous states block. |
| IND-068-05 recovery action allowlist | Addressed | Only exact resume/reconcile, evidence-backed postcondition recognition, journaled compensating forward operation, or explicit adjudication; no unjournaled file mutation. |
| IND-068-06 audit-context scope | Verified and incorporated | Source shows lock and audit context belong to one in-process Workspace instance; separate processes do not share it. Service must enforce one Writer process per directory. |
| IND-068-07 lease semantics | Addressed at contract level | Expiry enters recovery_pending; it is not takeover authorization. Host/process fencing remains an open physical choice. |
| IND-068-08 Git history search | Addressed | Recovery is bounded to branch-reachable history with request/CUT/manifest and parent/tree evidence. |
| IND-068-09 torn journal/outbox | Addressed | Torn tail policy and terminal-state-driven outbox reconstruction are specified. |
| Worktree drift reconciliation | Addressed | External/manual edits are prohibited; detected drift is an integrity incident and never silently adopted. |

## 3. Verified cognition-fs scope

At the pinned source commit:
- `Workspace` owns a Tokio mutation lock and audit-context slot in process memory.
- Mutation permits are tied to the Workspace instance that created them.
- `set_audit_context` / `clear_audit_context` require that instance's mutation permit.
- The audit module explicitly leaves cross-Writer context discipline to the trusted service.
- MutationAuditEvent is returned on successful operations and is not persisted by cognition-fs.
- The crate's concurrency tests prove same-Workspace-instance serialization and independent Workspace concurrency; they do not prove cross-process same-directory exclusion.

Consequently, a DB queue alone cannot be described as making cognition-fs's in-memory lock cross-process. V0.3 correctly places directory-level process exclusivity in the service/runtime contract.

## 4. Residual conditions before implementation design

1. An independent reviewer must challenge whether "old process is proven terminated/fenced before replacement" is sufficiently testable without choosing a concrete supervisor/host mechanism.
2. The eventual runtime design must identify the physical canonical-directory topology (single host/shared filesystem vs other arrangement) and prove that two instances cannot open competing write-capable Workspace objects for the same directory.
3. Journal durability, DB transaction/isolation semantics, process fencing, digest algorithm, Git platform behavior and outbox delivery remain physical design decisions. No product/schema/API choice is made here.
4. The candidate's 16 conformance scenarios are future requirements, not tests executed by this documentation task.

## 5. Authority and scope checks

- KB, PC and ProjC remain independent authorities and repositories.
- Markdown + Git remains canonical content/history; DB is operational coordination only.
- KB does not require PostgreSQL.
- PC remains a Draft service-design candidate; no PC-specific open question is promoted to an approved requirement.
- ProjC retains one repository, per-Project directories and repository-wide Git serialization.
- CUT Protocol V1 remains Proposed with wire-level bindings TBD.
- No cognition-fs source/test changes, DB selection, API/MCP, deployment, protocol freeze, implementation PR or merge occurred.

## 6. Verdict

**PASS WITH CONDITIONS — submit V0.3 for independent incremental design review only.**

This verdict is not independent and does not authorize implementation. The independent reviewer must inspect the exact candidate blob and may return REVISE if the process-exclusivity/fencing invariant is not sufficiently implementable or testable.
