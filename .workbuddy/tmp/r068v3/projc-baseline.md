# Project Cognition (ProjC) Data Model and Governance Baseline V1

- Date: 2026-12-16
- Status: **Architecture baseline migrated from frozen source decisions; detailed open items remain**
- Domain: Project Cognition (ProjC), canonical schema **projc.**
- Scope owner: **project_id** (Project-scoped)
- Documentation authority: **Idevance/dev-ai-om**
- Implementation authority: **Idevance/ai-pm**
- Source implementation review baseline: **Idevance/ai-pm@f040e94126f29132b48e8d1fde293a328c12ec42**
- Primary decision source: [ProjC Object Registry Addendum V1.3](https://github.com/Idevance/ai-pm/blob/master/docs/architecture/four-domain/object-registry-v1.1-projc-addendum.md), source blob **d36fdf4c58c1df225a21d853c5381bc39249e1fd**; underlying P3-11 architecture baseline frozen 2026-11-17 with bounded open items O-01…O-09.
- Supporting implementation evidence: [P3-D04-02 Step 5 Batch 1 Implementation and Verification Report](https://github.com/Idevance/ai-pm/blob/master/docs/audit/ia-2026-11-16/P3-D04-02-Step5-Batch1-实施与验证报告-V1.0.md), blob **3606532976d64508242d5ace474f2f26688db3d4**; [P3-11 Code Evidence Package](https://github.com/Idevance/ai-pm/blob/master/docs/audit/phase4-2026-11-16/P4-03-Phase2-V1.1-Independent-Review-Package/05-PC-ProjC-Code-Evidence.md).
- This is a domain/data-model baseline, not a claim that every ProjC object family has a production entry point or that every historical test has been rerun in this migration.

> **Independent rewrite precedence (2026-12-16):** For the clean implementation in [`Idevance/congition`](https://github.com/Idevance/congition), the governing architecture is the [KB / PC / ProjC Independent Rewrite Architecture Baseline V1](KB-PC-PROJC-INDEPENDENT-REWRITE-ARCHITECTURE-BASELINE-V1.md). This document is retained as domain/history/design evidence. Its legacy implementation details, schema, API, storage topology, physical model and migration plan are not constraints on the new implementation unless a detail is separately revalidated and adopted in a new service-specific contract. Current Owner-confirmed domain boundaries, security policies and CUT behavior remain governing inputs. The status and implementation references below describe this document's historical scope; they do not establish the status of the new rewrite.

## 1. Domain boundary and naming

**ProjC means Project Cognition.** It captures the technical reality and structure of one Project and its repositories. It is not Product Cognition (PC), and the two domains must not be collapsed.

| Domain | Canonical owner | Owns |
|---|---|---|
| Product Cognition (PC) | product_id (Owner-approved target boundary) | Product meaning: vision, capabilities, Product Feature Modules, product semantics and decisions |
| Project Cognition (ProjC) | project_id | Project/repository facts: repositories, technology stacks, repository modules, technical observations and implementation assertions |
| Knowledge Base (KB) | Independent KB domain | Documents, memories, revisions, sources and knowledge evidence |

PC-PROD-01 approved Product-scoped PC on 2026-12-08. ProjC remains Project-scoped. A Product–Project association is not an implementation assertion, and it does not transfer ownership of either domain's objects.

Historical documents used “PC” to mean Project Cognition before Product Cognition was split out. Preserve historical terminology when quoting old records; use PC for Product Cognition and ProjC for Project Cognition in all new documents.

## 2. Object taxonomy

The frozen ProjC registry defines three object types:

| Type key | Layer | Meaning |
|---|---|---|
| repository | L1_identity | Repository identity and repository-level technical facts |
| tech_stack | L2_structure | Languages, frameworks, runtimes, infrastructure and technology choices |
| repository_module | L2_structure | A technical module/component within a repository |

All three are Project-scoped. The V1 registry sets object_type_singleton() to false; these are not Product Profile/Vision singleton objects.

A ProjC repository_module is not a PC feature_module. The former describes code/repository structure; the latter describes a Product capability/module. Code structures, Rust types, SQL tables and repository facts must not be promoted to Product business concepts merely because their names resemble Product taxonomy entries.

## 3. Aggregate model

The logical aggregate is independent from PC even where implementation patterns are deliberately mirrored.

| Aggregate | ProjC entities | Responsibility |
|---|---|---|
| Object identity and revision | cognition_object, cognition_revision | Stable Project-scoped object identity and append-only revision history |
| Document content | document, document_revision | Markdown/document body and revision content; current source addendum records PostgreSQL content authority and Git as a target-state deviation |
| Published version | cognition_version, version_member | Immutable, complete published snapshot with version sequence and snapshot hash |
| Proposal and approval | proposal, proposal_member, approval | Candidate change set, member set, approval anchor and formal decision facts |
| Provenance | source, evidence | DomainRef-based source pointers and evidence attached to cognition revisions |
| Typed relationship | relationship_type, relationship, relationship_revision | Project-owned typed relations and immutable endpoint semantics |
| Conflict | conflict, conflict_object | Human-managed conflicts and the objects/relationships inside the freeze scope |
| Idempotent write ledger | write_operation | Command idempotency, request fingerprint and recovery state |
| Type registry | object_type | Controlled ProjC object taxonomy |

The implementation source describes 18 ProjC tables: 13 created by migration 0025 and 5 added by migration 0026. Later migrations add constraints and guards. This table inventory is an implementation fact at the cited source baseline, not a second schema authority; exact DDL remains in AI-PM migrations.

## 4. Relationship model and authority

The frozen V1 relationship registry contains two initial relationship types:

- **depends_on**: ProjC-internal relationship.
- **implements**: a ProjC repository_module asserting implementation of a Product PC feature_module.

The implements relationship is Project-owned. Its confirmation authority is ProjC / the Project domain, represented by projc.relationship_type.owner_domain = 'project_cognition'. This is deliberately separate from the ownership domain of the target object. Never collapse relationship confirmation authority and endpoint object ownership into one Domain field.

The Product–Project link and the implementation edge express different facts:

1. Product–Project association: this Project is associated with this Product.
2. ProjC implements: this specific repository module implements this specific Product PC object, supported by evidence and revision references.

A Product link does not imply implementation. One Product capability may be implemented by multiple Projects; one Project may contribute to multiple Products where policy permits. An implementation assertion does not approve, mutate or publish the referenced Product PC object.

**PC-PROD reconciliation dependency:** the old ProjC addendum's implements target is pc.feature_module, originally designed against Project-scoped PC. PC is now Product-scoped by Owner decision. The semantic relationship remains valid, but endpoint resolution, Product–Project association checks, revision pinning and cross-scope tenant validation must be reconciled against the approved Product-scoped PC model before claiming the end-to-end contract is complete.

## 5. Source and evidence

- projc.source records a typed four-field target reference: target domain, type, ID and optional exact target revision, with an explicit missing-revision reason where appropriate.
- projc.evidence records evidence against a ProjC cognition revision and uses a stable evidence identity/uniqueness rule.
- Source and evidence are distinct: Source identifies where information came from; Evidence records the concrete support/refutation for a cognition revision.
- Confidence is not formal confirmation. High confidence, a successful analysis run or a source pointer does not publish ProjC truth.
- The frozen addendum rates SOURCE as **INTEGRATED**, not COMPLETE: the production analysis path registers it, but row-level idempotency relies on the caller's “one source per analysis” convention rather than a natural-key deduplication guarantee.
- EVIDENCE is rated **COMPLETE** in the frozen addendum based on its evidence identity uniqueness protection.

The cross-domain DomainRef contract uses target-side target_domain / target_type / target_id / target_revision_id plus revision_missing_reason on the owning storage record. The abstract contract naming revision_context versus stored target_revision_id remains an explicit O-09 reconciliation item. A reference-channel registry entry being ReadOnly does not mean all reference resolution or retrieval capabilities are open.

## 6. Proposal, approval and publication lifecycle

The ProjC formalization path is:

1. Analysis or an authorized caller creates/updates a draft object; AI/service drafting is allowed and remains non-formal.
2. A proposal captures the proposed object/relationship revision members, expected current version and proposal content hash.
3. The proposal is submitted; the proposal member set is anchored and cannot be silently extended after submission.
4. A human authorized under the current owning-Team governance model approves or rejects the proposal.
5. Publication runs through the ProjC publish transaction, validates the approval anchor and expected version (CAS), checks unresolved L3 conflicts, creates the immutable version and complete version-member snapshot, records audit and outbox facts, advances proposal/object lifecycle and completes the idempotency ledger.
6. Replays with the same completed operation identity return the prior publication receipt; stale expected-version attempts fail rather than overwriting a newer version.

The source implementation describes the publish operation as an atomic database transaction with an advisory lock, write-operation idempotency, proposal/approval row locks, canonical member hash, version/member insertion, endpoint closure, same-transaction audit/outbox and proposal transition.

### 6.1 Human decision gate

The earlier P3-11 source documents use “human + A3” and older Project Lead/Approver role terminology. The current central Owner direction is Team-wide collaboration: any active human member of the Project's owning Team may create, review, confirm and publish ordinary ProjC changes, including author self-confirmation. Project Lead/Approver are not additional ordinary cognition gates. AI/Agent/Service principals may prepare proposals but cannot perform the formal human decision or publication.

This is the current central governance target and is reported implemented in merged AI-PM PR #55 (merge commit 44bd2be64838032f409708d817d80c7959c0ded3) according to the central cognition record. It supersedes older Project-role-only permission wording. It does not remove tenant/Team isolation, audit, CAS, lifecycle or protected-operation checks.

### 6.2 Conflict and L3 freeze

ProjC owns its own conflict and conflict_object records. The old pc.conflict path is Legacy / Not for New Use; it must not be renamed or repurposed as ProjC conflict storage.

Unresolved conflicts freeze the relevant scope at proposal submit, approval and publication. Human conflict resolution/dismissal releases the freeze when the conflict set is no longer unresolved. Conflict records and their scope are separate from proposal approval and publication state.

## 7. Analysis integration and event boundary

The P3-11 implementation record defines a dual-domain analysis handoff:

- mark_analyzed registers both pc_source_id and projc_source_id in the same transaction.
- Missing ProjC source is a hard failure for a new analyzed report; the failure is recorded as analysis_report.analyze_gate_failed.
- Historical rows predating the dual-source migration may be treated as explicit Legacy; close processing records projc_branch:"legacy_no_source" rather than silently pretending the ProjC branch ran.
- Report close dispatches approved PC and ProjC proposals through separate publication paths/transactions and tracks ProjC applied, withdrawn and publish-failed counts independently.
- ProjC event family includes projc.change_proposed and projc.cognition.version_published; event producer is ProjC service and Platform consumes for traceability.

These contracts preserve separate domain authority even though Analysis coordinates the workflow.

## 8. Implementation evidence and status

The frozen object-registry addendum V1.3 separates architecture decision status from implementation status. Its reported status is preserved below; it is not silently upgraded by this central rewrite.

| Capability | Source addendum status | Qualification |
|---|---|---|
| Object / Revision | COMPLETE | Analysis path creates the three registered object types; revision identity and content hash are recorded |
| Version / Proposal | COMPLETE | T-2 formal proposal/publication path reported complete |
| Source | INTEGRATED | Production analysis call path exists; idempotency depends on caller convention |
| Evidence | COMPLETE | Evidence identity uniqueness reported |
| Relationship | IMPLEMENTED | Service and tests exist; production drafting entry point was still pending in V1.3 |
| Conflict | IMPLEMENTED | Service and L3 freeze consumers exist; production registration/resolution entry point was still pending in V1.3 |
| Unified retrieval | Not implemented in the addendum | P3-10 was assigned; this baseline does not open a ProjC retrieval channel |

Later implementation evidence must be applied as dated deltas, not by rewriting the historical V1.3 status column:

- Migrations 0030 and 0035 add ProjC immutable guards for cognition revisions, version members and cognition-version deletion, with corresponding mirror-guard tests.
- Migration 0036 adds Project-scoped primary/business identity constraints.
- Migration 0037 adds 79 foreign-key edges and 12 FK-reference uniqueness constraints, after preflight orphan checks reported zero.
- projc_mirror_guards.rs documents a full migration test fixture through 0037 and asserts the relevant guard/constraint inventory.
- Current source files exist for ProjC object, proposal, publish, relationship, conflict and evidence services; projc_formal_chain.rs contains integration coverage for proposal, approval, publication, relation and conflict flows.

**Verification limit:** this migration inspected current default-branch files and historical implementation reports; it did not run Cargo tests, apply migrations to a live database, or inspect production runtime state. The 2026-11-18 PASS/acceptance claims remain attributed to their original report and environment. Do not treat source file presence as a fresh test pass.

## 9. Cross-domain and retrieval constraints

- ProjC is Project-scoped and must be filtered by tenant + Project.
- PC is Product-scoped in the approved target model; cross-domain implements references require explicit association-aware authorization and exact revision semantics.
- KB remains independent; evidence references do not grant KB write or publication authority.
- Requirements, Design, ADR, Task, Delivery and Analysis remain owned by their respective domains.
- A relationship's owner_domain identifies who confirms the relationship; it does not identify the endpoint's owning domain.
- The Project Cognition target reference channel was recorded as ReadOnly in the frozen registry. Do not infer that general ProjC retrieval, graph expansion or cross-project traversal is enabled by the existence of DomainRef values or relation tables.
- Complete cross-schema reference resolution remains Partial under O-01; O-02 and O-09 carry reference semantics and naming reconciliation. Preserve the O-01…O-09 open-item ledger from the frozen P3-D04 baseline.

## 10. Open items and non-goals

This baseline does not close the P3-D04 open items O-01…O-09. In particular:
- O-01: complete cross-schema resolver and validation behavior.
- O-02: reference integrity and failure semantics.
- O-05: replacement/retirement of legacy S01-04 cognition channels and completion conditions.
- O-06: production ProjC Conflict registration/resolution entry and product scenarios.
- O-07: unified retrieval integration.
- O-09: revision_context ↔ target_revision_id naming/semantic mapping.
Other O-items remain tracked in the source decision ledger; do not assume the abbreviated list above replaces that ledger.

Non-goals:
1. Merge ProjC and PC schemas or their business authority.
2. Treat repository_module as a Product feature_module.
3. Treat a Product–Project association as an implements relationship.
4. Allow AI/service principals to confirm or publish formal ProjC cognition.
5. Use pc.conflict as ProjC conflict storage.
6. Claim a complete cross-schema resolver or ProjC retrieval channel.
7. Treat old audit snapshots as current implementation facts.
8. Authorize schema/API/code changes or historical data migration.

## 11. Source migration disposition

| Source | Material | Disposition |
|---|---|---|
| ProjC Object Registry Addendum V1.3 | Object taxonomy, owner_domain, DomainRef, R-01…R-10, implementation-state rubric, O-01…O-09 | Core domain decisions rewritten here; original frozen status and open items preserved |
| P3-11 implementation and acceptance reports | 0025…0027, formal chain, worker handoff, close split, source/evidence integration | Historical acceptance claims retained with exact source baseline and environment attribution |
| P3-D04-02 Step 5/6 evidence | 0029…0037 constraints/guards/FKs and corresponding tests | Later deltas incorporated; not re-executed by this migration |
| P4-03 code evidence package | Earlier PC/ProjC code reality snapshot | Historical evidence only; where superseded by 0030…0037 or later Owner decisions, do not repeat as current truth |
| PC-PROD central design family | Product-scoped PC and PC↔ProjC contract | PC scope transition and implements endpoint reconciliation remain cross-document dependencies |

**Migration status: PARTIAL_MIGRATION.** ProjC's stable domain model and governance boundary are centralized. Detailed DDL, API/tool schemas, test mappings, migration execution logs and unresolved P3-D04 decision ledger remain in AI-PM as implementation evidence and decision history.

## CUT consumption and canonical content authority

ProjC participates as an independent cognition authority under the [CUT Protocol Baseline V1](../../protocol/CUT-PROTOCOL-BASELINE-V1.md).

Every user-confirmed CUT is delivered to ProjC by AI-PM. ProjC—not AI-PM or the LLM—decides whether the candidate belongs to Project Cognition and whether it should be absorbed. ProjC's final outcomes are `accepted`, `discarded` or terminal `failed`; these outcomes are independent of KB and PC.

For `accepted`, ProjC must commit the completed ProjC-owned Markdown update to its authoritative Git history, retain the commit SHA and update locator, persist the final request result, and then callback AI-PM. A temporary Git failure is an internal recovery concern, not an immediate `failed` result. `discarded` requires no Git commit.

ProjC may separately request AI-PM Tasks for follow-up work. ProjC owns its `todo.md` tracking list; AI-PM remains the authority for Task identity and lifecycle. CUT consumption and follow-up Task creation are independent.

**Authority migration gap:** This baseline's current implementation evidence records PostgreSQL as the content store for `projc.document_revision.content`; a `git_commit_sha` field alone does not establish Git authority. Owner direction and CUT V1 require Markdown + Git to be the canonical authority for ProjC cognition facts, with PostgreSQL limited to explicitly classified operational/governance state and rebuildable projections. The Git write, commit evidence, reconciliation and recovery design must be completed as a migration before the CUT `accepted` contract can be claimed as implemented. This is a target contract, not a claim that the migration has occurred.
