# KB / PC / ProjC Rewrite — DEV-TASK-066 and Product PC WP-1A Authorization Reconciliation

- Decision ID: `IV-COG-REWRITE-002`
- Date: 2026-12-17
- Status: **OWNER-DIRECTED — legacy ai-pm Product PC implementation authorization revoked; independent rewrite boundary reaffirmed**
- Governing repository: `Idevance/dev-ai-om`
- Supersedes: the implementation-repository assignment and implementation authorization in DEV-TASK-066 and the 2026-12-16 Product PC WP-1 physical design package, only where they authorize Product PC persistence implementation in `Idevance/ai-pm`.
- Governing baseline: [IV-COG-REWRITE-001 — KB / PC / ProjC Independent Rewrite Architecture Baseline V1](../../cognition/KB-PC-PROJC-INDEPENDENT-REWRITE-ARCHITECTURE-BASELINE-V1.md)
- Related implementation evidence: [Idevance/ai-pm PR #64](https://github.com/Idevance/ai-pm/pull/64), head `711d0aa085b804ebb67f758d4db4df2a9a4908e6`; [PR #65](https://github.com/Idevance/ai-pm/pull/65), merge `194f2b49c66babc09cbf843d04b62e13530f1a24`; [PR #66](https://github.com/Idevance/ai-pm/pull/66), merge `24e1d6b0e8ef62b2b8813c7401809e43d9298a89).

> Owner direction recorded on 2026-12-17 (“go”): reconcile the earlier DEV-TASK-066 / WP1-A authorization with the later IV-COG-REWRITE-001 direction; stop Product PC persistence implementation in ai-pm; preserve WP1-A as historical design/audit input; and prepare PR #64 for closure without merging.

## 1. Decision

KB, Product Cognition (PC) and Project Cognition (ProjC) are independently rewritten in `Idevance/congition`, as established by IV-COG-REWRITE-001.

Accordingly:

1. **Idevance/ai-pm is not an implementation home for KB, PC or ProjC domain persistence.** Its legacy code, migrations, tests and design packages remain historical evidence only. AI-PM may interact with the independently owned cognition services through separately governed integration contracts such as CUT; it does not own their domain models or persistence.
2. **The earlier DEV-TASK-066 authorization to implement Product PC physical persistence in ai-pm is revoked effective 2026-12-17.** Its previous `Ready / Authorized` state is no longer valid. No further WP1-A remediation, WP1-B/C/D/E, WP-2, WP-3 or other Product PC persistence work may proceed in ai-pm under that authorization.
3. **PR #64 must not be merged and must be closed as superseded by the independent rewrite direction.** At the Owner's subsequent request, the PR #64 branch `feat/product-pc-wp1a-schema` was deleted after closure. The PR, its commits, diff, migration, tests, ledger entry, defect history, review comments and verification reports remain historical evidence; branch deletion does not erase the PR record or commit provenance.
4. **No direct port of Migration 0068 or the 19-table `pcprod.*` DDL to congition is authorized.** The new implementation repository is `Idevance/congition`, but the choice of database, persistence topology, schema, API and transaction design remains open until separately designed and reviewed there.
5. **WP1-A semantic decisions and evidence may be reused only as candidate design inputs.** They must be revalidated against IV-COG-REWRITE-001, current product requirements and congition's own infrastructure choices before adoption.
6. The `canonical_path` duplication finding between the old `pcprod.document` and `pcprod.document_revision` is retained as a historical design defect to evaluate during the new design. It is not to be fixed in ai-pm and does not imply that either table or field must exist in congition.

## 2. Reconciliation of the conflicting records

| Record | Earlier direction | Disposition under this decision |
|---|---|---|
| Product PC Physical Schema Design V1, 2026-12-16 | Names `Idevance/ai-pm` as implementation repository and describes `pcprod.*` | Historical approved design package. Its implementation-repository assignment is superseded by IV-COG-REWRITE-001 and this decision. Physical DDL is not an approved congition schema. |
| DEV-TASK-066 | Ready / Authorized for WP1-A in ai-pm | Authorization revoked; Task is Cancelled. Preserve execution history and evidence. |
| PR #64 | Adds 19-table `pcprod.*` schema in ai-pm | Do not merge; close as superseded. Preserve branch and all commits. |
| PR #65 / migration 0067 | Retires old KB / PC / ProjC persistence from ai-pm | Remains valid and unchanged. This decision does not amend or reverse the retirement migration. |
| PR #66 | Renumbers PR #64 migration to avoid collision | Treat as migration-number collision coordination only; it is not renewed architecture authorization for PC persistence in ai-pm. |
| IV-COG-REWRITE-001 | Clean rewrite in congition; legacy ai-pm is evidence only | Governing architecture direction. |

The apparent conflict is resolved by the explicit precedence rule in IV-COG-REWRITE-001: the later Owner-confirmed rewrite direction supersedes earlier design choices where they conflict. The later physical retirement of KB / PC / ProjC from ai-pm is consistent implementation evidence, not a grant to recreate those domains under a new schema name.

## 3. What is reusable from WP1-A

The following are **candidate semantic inputs**, not automatically approved new design decisions:

- Product-owned scope and explicit Tenant/Product ownership reasoning.
- Stable document identity versus immutable revision metadata as a modeling question.
- Exact revision provenance and Git commit/content-hash pinning.
- Human-only protected approval/publication boundary; AI/service identities cannot impersonate a human.
- Immutable accepted/published history and explicit proposal/approval semantics.
- Same-version relationship endpoint closure and exact-revision reference requirements.
- Failure cases, negative tests, defect findings F-01…F-16, audit notes and PostgreSQL experiments as historical evidence.

The following are **not reusable as implementation instructions without new design approval**:

- Migration 0068 or its SQL text as a ready-to-apply migration.
- The 19-table `pcprod.*` inventory as a frozen physical schema.
- Foreign keys to `ai-pm` platform tables such as `core.product`, `core.team`, `core.principal`, `governance.tenant_audit_log` or `integration.outbox_event`.
- SQLx migration ordering, migration ledger entries or ai-pm-specific tests.
- PostgreSQL as a selected database, or any DB-as-authority interpretation.
- Any application/API/runtime work that assumes the WP1-A physical contract.

IV-COG-REWRITE-001 §3 remains controlling: Markdown + Git is the canonical authority for cognition content. A database, if selected, is supporting/rebuildable infrastructure and must not become a competing authority. IV-COG-REWRITE-001 §6.2 and §11 require fresh design validation before implementation; database selection remains open.

## 4. Required follow-up

1. **Completed:** close ai-pm PR #64 without merge and delete branch `feat/product-pc-wp1a-schema` at the Owner's request. PR #64 remains closed/unmerged; its review and commit history remain visible.
2. Update DEV-TASK-066 to `Cancelled / Revoked`, preserve its historical execution report and link this decision.
3. Reconcile the Task Register and Task Status Board so neither presents DEV-TASK-066 as Ready / Authorized.
4. **Completed:** registered [DEV-TASK-067 — Product Cognition V1 Service Domain and Persistence Design](../../dev/tasks/DEV-TASK-067-product-cognition-v1-service-design.md) as **Proposed / Not Authorized**. Subsequent Owner instruction “推进下一步” activated it as **In Progress / Authorized** for bounded PC analysis/design/documentation only. The first-principles candidate is [PC V1 Service Design](../../cognition/PC-V1-SERVICE-DESIGN-CANDIDATE-2026-12-17.md); no congition service implementation, schema or database selection is authorized.
5. Reconcile the dev-ai-om local-main/origin-main divergence separately; do not force-push or overwrite either history. Preserve WP1-A result artifacts from the local-only history before any reconciliation.
6. **Completed:** corrected the repository name to `Idevance/congition` in the AI-PM migration ledger's retirement entry and removed the stale PR #64 / migration-0068 pending-merge note. The historical SQL migration file was not rewritten; migration semantics and history remain unchanged.
7. **Completed:** verify that `feat/product-pc-wp1a-schema` no longer appears in the `Idevance/ai-pm` branch listing.

## 5. Explicit non-authorizations

This decision does not authorize:

- Any Product PC DDL, schema, migration, API, runtime, worker, read-port or deployment work in ai-pm.
- Direct copying of the old WP1-A DDL or its platform dependencies into congition.
- Selection of PostgreSQL or any other database for congition.
- WP1-B/C/D/E, WP-2, WP-3 or ProjC implements implementation under the old ai-pm task package.
- Production/shared database access, data migration, backfill, cutover or release.
- Deletion of PR #64's commits, reports or audit history. (The branch itself was later deleted at the Owner's request; this does not authorize deleting the PR or its retained evidence.)
- Force-pushing or reconciling dev-ai-om's divergent local and remote histories without a separate explicit procedure.

A future congition implementation requires its own approved domain design, infrastructure decision, Task contract, independent review and explicit implementation authorization.

## 6. Approval and verification boundary

**OWNER-DIRECTED — 2026-12-17.** The Owner's “go” authorizes this bounded governance reconciliation and PR #64 closure preparation.

This record changes governance/documentation authority only. It does not claim that the congition design or implementation is complete. No tests, database operations, data movement or deployment are performed by this decision.
