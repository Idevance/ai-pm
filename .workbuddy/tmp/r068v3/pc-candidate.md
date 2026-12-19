# Product Cognition V1 Service Design — First-Principles Candidate

- Design ID: `PC-V1-SERVICE-DESIGN-CANDIDATE-2026-12-17`
- Status: **DRAFT / DESIGN CANDIDATE — independent review and Owner decisions required**
- Parent Task: [DEV-TASK-067 — Product Cognition V1 Service Domain and Persistence Design](../dev/tasks/DEV-TASK-067-product-cognition-v1-service-design.md)
- Governing architecture: [IV-COG-REWRITE-001](./KB-PC-PROJC-INDEPENDENT-REWRITE-ARCHITECTURE-BASELINE-V1.md)
- Reconciliation decision: [IV-COG-REWRITE-002](../governance/decisions/IV-COG-REWRITE-002-DEV-TASK-066-PR64-RECONCILIATION-2026-12-17.md)
- Approved logical contract input: [Product PC Logical Model and DomainRef Contract V1 — WP-0](../designs/PRODUCT-PC-LOGICAL-MODEL-AND-DOMAINREF-CONTRACT-V1-2026-12-16.md)
- Prepared: 2026-12-17
- Implementation target: `Idevance/congition`
- Source baseline checked: `Idevance/congition/main@fe8f7001337ae21cdddd2f89ca8a82a86fb49002`

> **Decision boundary:** This is a new PC service-design candidate. It is not a schema, API, code or implementation authorization. The approved PC logical contract is retained where it remains consistent with IV-COG-REWRITE-001/002. Legacy physical models, including PR #64's `pcprod.*`, are evidence only and are not porting instructions.

## 1. Executive summary

PC is the independent authority for **Product meaning**. It owns Product-level semantics such as vision, business domains, capabilities, Product feature modules, features, actors, scenarios, business processes, business rules and Product decisions. It does not own repository structure, implementation status, technology stacks or code-level modules; those belong to ProjC.

The V1 design must preserve five already-fixed architectural rules:

1. PC is Product-scoped by `(tenant_id, product_id)`; there is no anchor Project and no per-Project PC overlay.
2. PC cognition content and content history are canonical in Markdown + Git. The PC service owns its own independent Git repository.
3. PC, KB and ProjC are independent authorities. A shared monorepo or shared filesystem adapter does not merge their domain models or decision rights.
4. Ordinary PC collaboration and formal confirmation/publication are available to any active human member of the Product's owning Team; AI/service identities cannot approve, reject or publish as a human.
5. Every user-confirmed CUT is independently evaluated by PC. PC reports `accepted` only after its accepted Markdown changes are committed to PC's canonical Git history.

The design candidate recommends a **Git-first domain model**: canonical object documents, immutable proposal/decision evidence and complete published-version manifests live in Markdown/Git. A database is not required to establish Product truth. A database or search index may be added only as a supporting, rebuildable projection or operational store after a concrete need is demonstrated.

The exact file layout, identity token, revision-reference encoding, version manifest shape and optional operational database remain open decisions in this candidate.

## 2. Decision inventory: fixed, proposed and open

| Topic | Current disposition | Governing rule |
|---|---|---|
| PC meaning | **Fixed** | Product Cognition, not Project Cognition |
| Owner scope | **Fixed** | Product aggregate `(tenant_id, product_id)`; no anchor Project |
| ProjC scope | **Fixed** | Project/repository technical facts remain Project-scoped |
| KB boundary | **Fixed** | KB is an independent knowledge authority |
| Canonical content | **Fixed** | Markdown + Git is the sole canonical content/history authority |
| Git topology | **Fixed** | Separate Git repositories for KB, PC and ProjC |
| PC↔ProjC implementation assertion | **Fixed** | `implements` is ProjC-owned and confirmed by ProjC; it references PC |
| Human decision gate | **Fixed** | Active human member of Product's owning Team; one confirmation; author self-confirmation allowed |
| AI/service decision authority | **Fixed** | AI/service may prepare proposals but cannot approve/reject/publish as a human |
| DomainRef | **Fixed logical shape** | `target_domain`, `target_type`, `target_id`, optional `target_revision_id`; canonical Cognition domains are `pc` and `projc` |
| Object taxonomy | **Mostly fixed** | Existing Product-semantic taxonomy is the candidate; three boundary types need revalidation |
| Markdown file layout | **Open** | Candidate options in §5 |
| Stable object ID format | **Open** | Must not depend on mutable title/path |
| Revision identity encoding | **Open** | Must resolve exact immutable content and Git provenance |
| Proposal/decision representation | **Open** | Must preserve exact proposal hash, human actor and expected Product version |
| Published version manifest | **Required logically; format open** | Complete immutable Product snapshot, not a delta |
| Database | **Open / optional** | Supporting and rebuildable only; no DB-as-content-authority |
| Retrieval index | **Open / optional** | Derived from canonical Markdown; no mandatory database or vector service |
| Physical namespace/schema | **Not selected** | `pcprod.*` is not approved for congition; PR #64 DDL is not a schema baseline |

## 3. Domain boundaries and aggregate model

### 3.1 Ownership matrix

| Fact / object | Canonical owner | PC behavior |
|---|---|---|
| Product identity, stable Product key, Team ownership, Product lifecycle | Core Product / platform authority | Resolve and validate Product scope; do not recreate Product identity |
| Product Profile and Product Vision | PC | Own and govern Product semantics |
| Business Domain and Business Capability | PC | Own Product business structure |
| Feature Module and Feature | PC | Own Product feature semantics |
| Actor, Scenario, Business Process | PC | Own Product behavior and usage semantics |
| Business Rule | PC | Own Product/business rule semantics |
| Product Decision | PC | Own Product decision content; ADR remains Design/ADR authority |
| Page and Interaction | PC only when describing customer/Product UX semantics | Do not absorb internal engineering/admin UI or code-level interaction details |
| Domain Object | PC only when describing business/domain language | Do not absorb database schemas, Rust structs or implementation models |
| Repository, technology stack, repository module, technical observation | ProjC | Reference exact ProjC objects; never redefine them |
| `implements` relationship from repository module to Product capability/module | ProjC | Consume as an external, ProjC-owned assertion |
| Reusable knowledge Document and provenance | KB | Cite exact KB references; do not own KB body |
| Requirement, Design, ADR, Task, Delivery, Run | Their respective business domains | Link to them; do not reclassify them as PC objects |

### 3.2 Product aggregate

The canonical PC aggregate is one Product, identified by the existing Product identity authority. Product Cognition is not copied into each linked Project. A Product may have multiple associated Projects; those associations do not create Product PC copies and do not prove implementation.

The logical Product PC aggregate retains the approved WP-0 concepts:

- stable Cognition Object identity;
- append-only object revisions;
- Product-owned PC-to-PC relationships and immutable relationship revisions;
- proposals with a frozen member set and exact approval anchor;
- human approval/rejection decisions;
- complete immutable Product publication versions;
- evidence/provenance references;
- conflict/freeze information where needed;
- idempotent processing and recovery evidence.

These are logical responsibilities, not a requirement to create one database table per concept. The Markdown/Git representation may encode them as files and manifests.

### 3.3 Product-wide version semantics

A published Product version is a complete snapshot of the selected Product object revisions and PC-owned relationship revisions. It is not a delta. A published version is immutable.

A PC revision is historically published only when the exact object/revision pair is a member of at least one successfully published Product version. A mutable `current` flag or latest-draft pointer is not proof of publication.

A ProjC-owned `implements` relationship is not a PC version member. PC may derive a coverage view from ProjC references, but must not copy the relationship into a writable PC relationship store.

## 4. Object taxonomy and identity

### 4.1 Candidate taxonomy

The following Product-semantic object types remain the starting inventory. `product_profile` and `product_vision` are Product-wide singletons; all other cardinality/identity rules must be specified by type.

- `product_profile` — one canonical Product profile.
- `product_vision` — one canonical Product vision.
- `business_domain`
- `business_capability`
- `feature_module` — Product capability/module semantics, not a code module.
- `feature`
- `actor`
- `scenario`
- `business_process`
- `page` — only customer/Product UX pages.
- `interaction` — only Product behavior/UX interactions.
- `domain_object` — business/domain language object, not a persistence schema or code struct.
- `business_rule`
- `product_decision` — Product decision content; ADR remains a separate domain.

The semantic ownership of `page`, `interaction` and `domain_object` requires a final taxonomy review before implementation. The default is PC only when the content expresses Product/customer semantics.

### 4.2 Stable identity

**Candidate rule:** every PC object receives an opaque, immutable object ID generated by the PC service. The ID must not be derived from title, slug, path, Product name or mutable taxonomy labels.

The canonical owner scope is stored with the object as Product identity metadata. The Product ID is resolved from the existing Product authority; PC must not invent a second Product identity or rely on a linked Project as an anchor.

**Open choice:** the exact ID encoding (UUID, ULID or another opaque identifier) is not selected here. Selection must consider offline creation, collision resistance, portability, human readability requirements and whether an external authority already supplies a stable ID. Readable keys/slugs may be secondary locators, never the sole identity.

### 4.3 Revision identity

A revision reference must resolve the exact immutable content, not merely “the latest file at this path”.

Candidate ingredients for an exact reference are:
- stable object ID;
- canonical repository-relative path at the referenced commit;
- Git commit SHA;
- Git blob/content hash;
- optionally a service-level opaque revision token derived from the above.

The exact serialized revision ID remains open. It must be stable across renames/moves and must not silently resolve to a newer revision. Git commit history remains the content-history authority; a separate database revision sequence is not required by the architecture.

## 5. Canonical Markdown/Git representation

### 5.1 Storage principles

- The PC service owns one independent Git repository for Product cognition content.
- Product directories are namespaced by stable Product identity.
- Canonical object content is Markdown.
- Git commits are the authoritative history of accepted content changes.
- The LLM reads and edits Markdown through the bounded file-operation layer; it does not run Git or shell commands.
- The PC Worker validates the changed-file manifest against the actual Git diff, stages only the authorized PC scope, commits with the complete CUT/proposal identifier and manages scheduled Push.
- A failed Push does not reverse a local accepted Commit; never force-push or reset history. Remote divergence pauses blind retries and is surfaced for resolution.

### 5.2 Candidate directory layout — not frozen

One candidate layout is:

```text
<pc-repository>/
  INDEX.md
  products/
    <stable-product-key>/
      index.md
      objects/
        <object-id>.md
      relationships/
        <relationship-id>.md
      proposals/
        <proposal-id>.md
      decisions/
        <decision-id>.md
      versions/
        <version-id>.md
      evidence/
        <evidence-record-id>.md
```

This layout favors stable identity filenames and explicit aggregate records. A semantic-folder alternative (for example, `features/`, `capabilities/`, `rules/`) may improve human navigation but increases path churn when object types are refined. The stable-ID layout is the current candidate because paths remain stable when titles change; `INDEX.md` and front matter provide human-readable navigation.

No path grammar is frozen. Product key stability, directory fan-out, object count, split/merge behavior and cross-platform path limits must be validated before adoption.

### 5.3 Candidate object front matter

A minimal candidate metadata shape is:

```yaml
---
id: "<opaque-object-id>"
type: "feature"
product_id: "<existing-product-id>"
title: "Human-readable title"
summary: "Short navigation summary"

created_at: "RFC3339 timestamp"
updated_at: "RFC3339 timestamp"
---
```

This is illustrative only. It intentionally does not freeze:
- a database-generated revision number;
- an authoritative `published=true` flag detached from version membership;
- a free-form caller-supplied owner/team/tenant value;
- a status that could contradict the published-version manifest.

The final front matter must distinguish canonical identity/ownership metadata from derived navigation fields. Team authorization is resolved from the existing Product authority, not trusted from Markdown supplied by an LLM.

### 5.4 Proposal, decision and publication records

The logical lifecycle requires three distinct facts:

1. **Proposal:** immutable candidate content/member set, Product identity, expected current Product version, proposer identity/channel, content hashes and submission time.
2. **Human decision:** immutable approve/reject decision over the exact proposal hash and expected Product version, with server-derived human actor, owning Team, timestamp and optional reason.
3. **Publication:** immutable complete Product version manifest proving which exact object and relationship revisions were published.

Candidate representation:
- Proposal content is stored as a Markdown proposal record under `proposals/`.
- Submission freezes the proposal member set and hash.
- The human decision is recorded as a separate immutable decision artifact referencing that exact proposal hash; do not rewrite the proposal to make it appear as if it was originally approved.
- Publication writes a complete version manifest and the accepted canonical object changes in one service-controlled commit boundary, subject to the exact commit protocol design.
- Rejected proposals and their decisions remain in Git history as audit evidence but do not become published Product truth.

Whether a proposal's candidate object bodies are embedded in the proposal file or stored as immutable proposal-member files is open. The choice must prevent later draft edits from mutating the submitted proposal.

### 5.5 Complete version manifest

A published version manifest must contain:
- Product identity;
- monotonically ordered Product version identity;
- publication timestamp and exact human decision reference;
- exact proposal ID/hash that authorized the publication;
- the complete set of included PC object identities and exact revision references;
- the complete set of included PC-owned relationship identities and exact revision references;
- a content/manifest hash suitable for integrity verification.

The manifest must be immutable. The exact version numbering and storage representation are open. If a manifest is stored in Git, its referenced object revisions must be resolvable from the same PC repository history. It must be possible to prove historical publication membership without consulting a mutable database row.

## 6. Governance and authorization

### 6.1 Ordinary human authority

For ordinary PC collaboration and formal confirmation/publication, the target is any active human member of the Team that owns the Product. One human confirmation is sufficient. The author may confirm their own proposal.

Product membership or Project membership is not an additional ordinary PC gate. Project Lead status does not grant Product PC decision authority merely because the Project is linked to the Product.

### 6.2 AI and service identities

AI agents and service principals may prepare drafts and proposals only through explicitly allowed capabilities. They cannot approve, reject or publish as a human.

The server must derive actor identity and channel from authenticated context. Caller-supplied fields such as `confirmed_by`, `approved_by` or `actor_kind` are not identity evidence. Machine credentials do not inherit their owning human's interactive decision authority.

### 6.3 Protected publication path

The logical path remains:

1. Create/update draft candidate.
2. Submit proposal and freeze its member set/hash and expected Product version.
3. Resolve a trusted interactive-human decision context.
4. Record immutable approval/rejection against the exact proposal hash/version.
5. On approval, validate Product lifecycle, current version/CAS, proposal integrity and conflict gates.
6. Publish a complete immutable Product version.
7. Record a durable receipt/idempotency result and audit evidence.

Approval is not publication. A successful analysis run or accepted CUT is not itself a protected PC approval.

## 7. Relationships, evidence and cross-domain references

### 7.1 PC-to-PC relationships

PC-owned relationships connect PC objects within the same Product. Their revisions pin exact endpoint object/revision identities. A relationship cannot be published into a Product version unless both exact endpoints are included in that same Product snapshot, consistent with WP-0.

Cross-Product PC relationships are not assumed. They require a separate explicit Owner decision and a cross-Product authorization model.

### 7.2 PC-to-ProjC relationship

The `implements` assertion is ProjC-owned because it asserts a Project/repository implementation fact. It references a Product-owned PC endpoint but does not transfer ownership or confirmation authority.

- ProjC endpoint: Project-owned repository module and exact eligible revision.
- PC endpoint: Product-owned feature module/capability and exact historically published Product revision.
- Confirmation authority: ProjC's own proposal/human approval/publication lifecycle.
- Product semantic authority: PC's own Product-level lifecycle.
- Product–Project association is a prerequisite for the relevant implementation assertion, not the assertion itself and not an access grant.

PC may provide a derived coverage/read view across linked Projects. That view is not a second writable relationship store.

### 7.3 DomainRef

The logical reference shape remains:

- `target_domain`
- `target_type`
- `target_id`
- optional `target_revision_id`

Canonical Cognition domain values are exactly `pc` and `projc`. KB remains its separate registered domain (currently `knowledge_base` in the pinned contract).

A DomainRef is an identity pointer, not an authorization grant. PC must resolve its own objects and revisions under Product scope. It must never fall back to legacy project-scoped `pc.*`, `ai.cognition_item` or a matching UUID in another domain. A reference requiring historical publication must include an exact revision and be checked against a published version manifest.

### 7.4 Evidence

Evidence and provenance must retain the true origin: CUT ID, source domain, source object/revision, repository/commit/path/locator or other exact reference. Evidence supports a proposal; it does not itself confirm or publish the Product fact.

Whether evidence is represented as inline references, proposal-member metadata or separate Markdown evidence records is open. Avoid creating a standalone evidence lifecycle unless a concrete use case requires it.

## 8. CUT processing and runtime responsibilities

PC receives each user-confirmed CUT independently of KB and ProjC. AI-PM does not pre-classify it.

Candidate PC processing:
1. Durably accept the service-generated request identity and idempotency key.
2. Load CUT content and provenance through the governed integration contract.
3. Decide independently whether the CUT contains useful Product Cognition information.
4. If irrelevant/no value, record `discarded` as a normal completed result.
5. If relevant, prepare candidate Markdown/proposal changes under PC rules.
6. Where a protected formal decision/publication is required, wait for the human decision; CUT confirmation alone is not approval.
7. Validate all changed paths and metadata against PC Product scope and actual Git diff.
8. Commit accepted canonical Markdown changes to the PC repository.
9. Persist the exact commit SHA/update locator and durable final result before callback.
10. Report `accepted`, `discarded` or terminal `failed` under CUT V1 semantics.

The exact asynchronous API, callback transport, durable ACK, retry/backoff and Worker process topology are separate contract work. This design does not freeze their wire representation.

## 9. Persistence and retrieval options

### 9.1 Option A — Markdown + Git only

**Description:** canonical object/proposal/decision/version Markdown is read and written directly; `INDEX.md` and any generated navigation/search files are rebuildable.

Advantages:
- one clear authority for content and history;
- no DB/Git dual-write transaction;
- naturally preserves exact historical content;
- simple portability and backup model;
- no schema migration or database selection required for domain truth.

Costs:
- queries may require parsing/searching files;
- Product-wide version/member closure and uniqueness require deterministic validation;
- concurrent writers and idempotency need a durable operational design;
- large corpora may need derived indexes.

### 9.2 Option B — Markdown + Git with rebuildable database projection

**Description:** Git remains canonical. A database stores parsed metadata, relationship indexes, search projections, workflow leases/idempotency and operational receipts where justified.

Advantages:
- indexed queries, filtering and relationship traversal;
- efficient coordination and durable processing leases;
- queryable audit/operational projections.

Costs:
- projection lag and reconciliation logic;
- database/Git consistency failure modes;
- schema lifecycle and backup/rebuild obligations;
- risk of accidental database authority unless write paths are constrained.

Required safeguards:
- every content projection is traceable to an exact Git commit/path/blob;
- no database-only mutation can establish or change Product truth;
- projections can be rebuilt from Git plus explicitly named external identity/governance inputs;
- stale or missing projections fail safely or fall back to canonical Git reads;
- no published state is inferred from a database flag alone.

### 9.3 Option C — Database as canonical PC content authority

**Disposition: rejected.** This conflicts with IV-COG-REWRITE-001's Markdown + Git authority and no-dual-primary rule. It is not a valid V1 option unless the Owner changes the governing architecture through a separate decision.

### 9.4 Candidate recommendation

Start with **Option A for canonical PC domain content**. Add only the minimum operational persistence required for durable CUT intake, idempotency and processing leases if those needs cannot be safely met by the existing service/runtime facilities. Treat any parsed metadata/search store as Option B projection, not as a second source of truth.

Do not select PostgreSQL or another database in this document. A later design must quantify object count, query latency, concurrency, operational durability and rebuild costs before selecting a supporting store.

### 9.5 Retrieval

V1 retrieval should:
- use a rebuildable Product-level index for candidate discovery;
- read the canonical Markdown body for evidence and synthesis;
- filter by Product scope and caller authorization before returning results;
- support exact object and exact historical revision resolution;
- distinguish current published facts, historical published facts, drafts/proposals and superseded revisions;
- keep PC/ProjC/KB ownership separate when assembling cross-domain context.

Vector search, graph databases and dedicated search services are optional future optimizations, not V1 prerequisites.

## 10. Operational and failure invariants

- One PC service-local Writer/FIFO queue serializes canonical PC mutations; read-only queries may run concurrently.
- Repository staging/Commit/Push operations are serialized at the PC repository boundary.
- A stale expected revision or Product version rejects the mutation; there is no force-overwrite path.
- Proposal member sets and human decisions are immutable after submission/decision.
- A retry with the same CUT/proposal operation identity returns the prior durable result or resumes from preserved state; it must not create duplicate publication.
- Commit failure preserves modified files for recovery; no silent rollback of unrelated working-tree state.
- Push failure preserves local commits; never force-push or reset. Remote divergence pauses blind retries.
- A projection failure does not invalidate an already committed canonical content change; it triggers reconciliation/rebuild.
- A database outage must not cause a database projection to be treated as more authoritative than Git.
- Cross-service failure does not roll back another cognition service's independent result.

These invariants follow the central architecture and three-repository Git topology. Exact lock, lease, receipt and recovery records remain implementation-contract work.

## 11. Legacy evidence disposition

| Legacy input | Candidate disposition |
|---|---|
| PR #64 / Migration 0068 / 19-table `pcprod.*` schema | **Do not port.** Historical evidence only; no schema or database choice is approved. |
| WP1-A Product ownership and tenant-isolation reasoning | Re-evaluate as semantic/integrity requirements; do not copy its FK or SQL implementation. |
| WP1-A exact revision and immutable publication invariants | Preserve where consistent with WP-0 logical contract; re-express in Markdown/Git. |
| Human-only approval and protected publication gates | Preserve; align with Team-wide human policy and current authenticated identity boundary. |
| `canonical_path` duplication between legacy document and revision records | Historical design defect to avoid repeating; it does not require either legacy table or field. |
| Legacy `pc.*` project-scoped objects | Not a Product PC fallback and not a migration source of truth. |
| Legacy `projc.*` project-scoped model | Candidate semantic evidence only; ProjC must be independently designed under the new repository boundary. |
| Legacy `kb.*` schema and PG content model | Not a KB porting requirement; KB V1 service baseline controls. |

## 12. Decisions required before a service-specific design can be frozen

1. Confirm the taxonomy boundary for `page`, `interaction` and `domain_object`.
2. Select stable object ID encoding and whether IDs are generated centrally or by PC.
3. Select the canonical file layout and naming/rename policy.
4. Select exact revision reference serialization (commit/path/blob or opaque derived ID).
5. Select proposal/decision file representation and how submitted candidate content is frozen.
6. Define Product version numbering and complete manifest serialization.
7. Decide whether evidence is inline or represented by separate records.
8. Decide whether V1 needs a rebuildable metadata/search projection or can start with Git-only reads.
9. If operational persistence is needed, define the minimum operational records and evaluate technology options without changing canonical content authority.
10. Finalize CUT service integration and the boundary between PC domain processing and shared cognition-fs operations.

## 13. Review and approval status

- This candidate is **not yet independently reviewed or Owner-approved**.
- Fixed architecture invariants are restated, not reopened.
- Open choices are intentionally left as decisions, not silently frozen by this draft.
- No code, schema, migration, API, database or deployment work is authorized by this candidate.
