# KB / PC / ProjC Independent Rewrite Architecture Baseline V1

- Baseline ID: `IV-COG-REWRITE-001`
- Status: **Owner-confirmed architectural direction; detailed domain contracts remain to be designed**
- Date: 2026-12-16
- Canonical project documentation authority: `Idevance/dev-ai-om`
- Implementation repository: [`Idevance/congition`](https://github.com/Idevance/congition)
- Related cross-domain protocol: [CUT Protocol Baseline V1](../../protocol/CUT-PROTOCOL-BASELINE-V1.md)

## 1. Purpose and decision

KB (Knowledge Base), PC (Product Cognition) and ProjC (Project Cognition) will be independently rewritten in the new `Idevance/congition` repository.

The rewrite is a clean architectural start, not a port or incremental refactor of the legacy KB/PC/ProjC implementation in `Idevance/ai-pm`. The legacy source, database, migrations, tests and historical design packages may be inspected as evidence of prior behavior, discovered constraints, defects and lessons. They do not prescribe the new service boundaries, domain models, storage topology, APIs, database schema or code structure.

The three services remain independent cognition authorities inside one repository. A monorepo is a source-control and delivery choice; it does not create a shared cognition authority or a unified domain model.

This baseline establishes the boundaries and invariants for the rewrite. It does not approve implementation, database selection, schema creation, migration, deployment or API details.

## 2. Three independent cognition authorities

| Service | Owns and decides | Does not own |
|---|---|---|
| **KB — Knowledge Base** | Reusable knowledge assets, source provenance, documents, revisions, working-context memories, evidence and KB retrieval semantics | Product meaning, product structure, project/repository technical truth, Task lifecycle |
| **PC — Product Cognition** | Product-level meaning and structure: product vision, business domains, capabilities, modules, features, actors, scenarios, processes, rules and product decisions | Project/repository technical facts and implementation truth; KB document bodies |
| **ProjC — Project Cognition** | Project/repository technical cognition: repositories, technology stack, repository modules, technical objects, project-specific relationships and evidence | Product-owned semantics and KB content |

Each service is authoritative only within its own domain. Each independently determines whether incoming information belongs to its domain, whether it has value, how it should be represented, and whether it should be accepted or discarded.

No service may write or revise another service's authoritative facts. A shared repository, transport, identity provider, library or retrieval facade does not change this rule.

### 2.1 PC and ProjC are not interchangeable

- PC means **Product Cognition**.
- ProjC means **Project Cognition**.
- ProjC owns technical DomainObjects and their authoritative definitions.
- PC may hold typed references to ProjC objects when product capabilities are realized by project assets. It must not copy or redefine ProjC DomainObjects.
- ProjC may hold typed references to PC objects when a technical object implements or supports a product capability. It must not become the authority for product semantics.
- The cross-domain relationship contract must preserve independent endpoint ownership and authorization. A relationship does not transfer ownership.

### 2.2 KB is not a universal object registry
### 2.3 Canonical file ownership boundaries

Canonical Markdown files are placed under the service that owns the facts they express. Classification is by **authority and meaning**, not by file extension, author, or which service happens to consume the information.

| Service | Files and facts that belong to its canonical corpus | Must not become authoritative for |
|---|---|---|
| **KB** | Reusable knowledge documents and their immutable revisions; concise working-context Memory records and revisions; evidence/citation references and relevant attached artifacts that support those knowledge assets | Product definitions and decisions; project/repository technical facts; Requirement, Task, ADR, Delivery or Run lifecycle |
| **PC** | Product-owned meaning: Product profile/vision; business domains and capabilities; feature modules and features; actors and scenarios; business processes; product pages/interactions where they define product behavior; domain objects, business rules and product decisions; PC-owned relationships and evidence | Actual repository structure, code modules, technology stack, implementation status or project technical contracts |
| **ProjC** | Project/repository technical facts: Project and repository identity; technology stack and environment; repository modules; technical DomainObjects; technical dependencies and relationships; project-owned implementation assertions linking repository modules to PC features; API/interface contracts and implementation evidence owned by a Project, including exact repository/commit references | Product meaning, product capability definitions, business rules or product decisions |

Additional placement rules:

- A KB document may explain or summarize a PC or ProjC fact, but must link to the owning object and exact revision; it does not replace that authority.
- A product feature definition belongs to PC. The repository module that implements it, the actual technology and the implementation evidence belong to ProjC.
- A reusable guide, research synthesis, external standard copy or architecture explanation belongs to KB unless it is itself a formal PC product decision or a ProjC-owned technical fact.
- CUT is an AI-PM-owned request object, not a KB/PC/ProjC knowledge file to be copied into each corpus as an authoritative fact. Services may retain its ID and relevant evidence/reference metadata with their own records.
- A service's todo.md is its local work-tracking aid for AI-PM Task IDs; it is not the Task authority and does not transfer Task lifecycle ownership.
- Cross-domain protocols, shared architecture decisions and Owner decisions belong in Idevance/dev-ai-om, not in any service's canonical cognition corpus.
- Root-level repository instructions, build/test configuration and genuinely domain-neutral shared infrastructure may be shared. They must not contain shared cognition facts or define a common cognition object model.
- The exact directory tree and file naming conventions remain service-specific design work. This boundary does not prescribe paths or front-matter schemas.


- KB owns reusable knowledge documents, their revisions and working-context memories. Provenance is retained as CUT/evidence metadata; V1 does not define a standalone Source object or Source lifecycle.
- Requirements, Tasks, ADRs, delivery records and other business objects retain their respective domain authorities even when KB indexes or references them.
- A document explaining a product capability does not become the authoritative PC capability.
- API specifications and external service contracts may be preserved as KB material, but the authoritative identity, contract and implementation relationships of an Idevance-owned external service/API belong to ProjC.
- KB references to PC/ProjC objects must resolve to their owning service; they do not duplicate those objects.

## 3. Canonical content authority: Markdown + Git

Markdown files stored in Git are the canonical authority for KB, PC and ProjC cognition facts.

Each service owns and maintains its own canonical Markdown content and Git history. A service's accepted content change must be attributable to that service's authority and exact Git commit.

The database, if selected, is supporting infrastructure only. It may provide:
- stable identity lookup and uniqueness enforcement;
- workflow coordination, processing leases and operational state;
- authorization inputs and audit projections;
- parsed metadata, relationship indexes and query projections;
- full-text, vector or other rebuildable retrieval indexes;
- caches and performance-oriented read models.

The database must not become a competing authority for cognition content, published facts, domain relationships or revision bodies. Derived state must be rebuildable or reconcilable from canonical Markdown/Git plus explicitly identified external governance/identity records.

No dual-primary write model is permitted. A database projection cannot override canonical Git content. A successful database write alone cannot establish that a cognition fact was accepted or published.

### 3.1 Revision and governance invariants

- Canonical content history is preserved; published/accepted historical facts are not silently overwritten.
- Content changes are represented through explicit new revisions or new canonical records, with provenance and supersession semantics where the domain requires them.
- Governance is domain-specific, not a shared second confirmation gate for all cognition updates. In particular, a user-confirmed CUT authorizes KB to evaluate, curate and commit accepted KB knowledge without another general-purpose human confirmation.
- PC and ProjC retain their own protected human-decision requirements for formal product/project decisions and publication; AI, Agent and service identities cannot impersonate a human or bypass those protected actions.
- Exact revision identity and Git provenance must be resolvable for citations and cross-domain references.
- The precise revision layout, Front Matter schemas, commit protocol, publication manifests and projection recovery mechanisms remain to be designed per service.

These are content-authority requirements, not a mandate to reuse the legacy schema or its revision state machine.

## 4. Independent service responsibility and shared infrastructure

The repository may contain shared technical infrastructure where reuse is genuinely useful, such as logging, configuration, authentication adapters, Git transport clients, event delivery utilities, observability and test helpers.

Shared infrastructure must remain domain-neutral. It must not:
- define a common cognition object model for all three services;
- own a global cognition lifecycle or publication state;
- decide which service should consume a candidate;
- merge, deduplicate or resolve semantic conflicts across domains;
- create a fourth cognition authority;
- make one service's transaction or failure determine another service's outcome.

Each service owns its domain model, validation, business rules, processing, Markdown/Git writes, projection reconciliation and final decision. Shared libraries may support these operations but cannot make the domain decisions.

The final package/process/deployment topology is open. The implementation must preserve independent service responsibility regardless of whether the services are deployed together or separately.

## 5. CUT integration

The [CUT Protocol Baseline V1](../../protocol/CUT-PROTOCOL-BASELINE-V1.md) governs AI-PM → cognition-service update requests and remains the cross-domain contract.

- Every user-confirmed CUT is dispatched to **KB, PC and ProjC**.
- AI-PM and the LLM do not pre-classify the target service, assess domain value, globally deduplicate or resolve conflicts.
- Each service independently decides whether the CUT is relevant and valuable to its domain.
- Each service may accept, discard or terminally fail its own request independently.
- `accepted` requires the service's canonical Markdown update to be committed to its authoritative Git history, with commit SHA/update locator and durable final result recorded before callback.
- `discarded` is a normal completed decision and does not require a Git content commit.
- The service-generated request UUID, reservation, durable submission ACK, idempotent retry and callback rules remain as defined by CUT V1.
- A service may separately request an AI-PM Task. The service's own `todo.md` tracks returned Task IDs and completion; AI-PM remains authoritative for Task identity and lifecycle.

CUT confirmation is not domain publication approval. Existing or newly designed protected governance gates remain enforced by the owning service.

## 6. Service-specific design direction

This section preserves domain intent while leaving implementation choices open.

### 6.1 KB — Knowledge Base

KB should be designed as a durable, read-heavy and append-oriented knowledge corpus. Its architecture should prioritize provenance, immutable history, retrieval, citations, authority filtering and the ability to distinguish current from historical knowledge.

The conceptual areas to evaluate include:
- durable knowledge documents and explicit immutable revisions;
- concise, freshness-aware working-context memories;
- evidence/provenance references carried by the CUT and attached to relevant document or memory content, without a standalone Source domain object;
- ingestion, curation, indexing and reconciliation as internal service workflows;
- retrieval and citation over canonical content.

Memory is working context, not a competing Task status ledger or replacement for PC/ProjC facts. A Memory should be compact, scoped, freshness-aware and linked to exact authoritative evidence.

Do not assume the old `kb.*` tables, old `ai.project_document` stack, legacy project-bound storage, existing retrieval implementation or prior Git repository topology. Re-evaluate ownership scope, corpus topology, Front Matter, revision model, publication representation and projection design from first principles against current product requirements.

### 6.2 PC — Product Cognition

PC should describe what a Product is and means. Its model should be designed around product-owned semantics and the ability to evolve them through governed, traceable revisions.

The conceptual areas to evaluate include:
- Product identity and scope;
- product vision, business domains and capabilities;
- modules, features, actors, scenarios, processes and rules;
- product-level decisions and their evidence;
- references to external and ProjC-owned technical objects;
- proposal, human decision, publication and historical revision semantics.

PC is Product-scoped in meaning. Product/Project associations may provide context or implementation links but do not transfer product fact ownership to a Project.

Do not inherit the old project-scoped `pc.*` implementation, table names, physical keys, API routes, taxonomy or proposed migration map as constraints. Previously Owner-confirmed semantic decisions remain relevant inputs, but detailed physical/API designs must be revalidated for the clean rewrite before adoption.

### 6.3 ProjC — Project Cognition

ProjC should describe the technical and repository reality of a specific Project, with explicit evidence and traceable evolution.

The conceptual areas to evaluate include:
- Project and repository identity and associations;
- technology stack and technical environment;
- repository modules and technical DomainObjects;
- technical relationships, including implementation relationships to PC-owned product capabilities;
- source-code and external evidence, exact revisions and provenance;
- candidate analysis, human governance where required, publication and historical facts.

ProjC owns the authoritative definitions of its technical DomainObjects and project/repository facts. Source code is evidence of implementation, not automatic authorization to rewrite formal contracts or published cognition.

Do not inherit the old `projc.*` tables, object taxonomy, relationship taxonomy, DDL, trigger design, route layout or migration sequence as constraints. Previously Owner-confirmed cross-domain semantics are inputs for revalidation, not a mandate to reproduce the legacy physical model.

## 7. Access, authorization and protected actions

The rewrite must preserve the project's current central security and collaboration decisions unless an explicit later Owner decision supersedes them.

- Tenant isolation and Team ownership boundaries remain mandatory.
- Human collaboration follows the central Team-wide access baseline; ordinary access must not be inferred from a Product–Project association.
- Agent/Runner access remains explicitly bound to an authorized Project context.
- Authorization is evaluated by the owning service for each operation; a reference or relationship is not an access grant.
- Default-deny and permission intersection apply.
- Protected formal approval/publication actions require the authorized human decision defined by the applicable domain contract. AI/service actors cannot approve their own proposals or manufacture human confirmation.

Detailed service-specific authorization interfaces and persistence are open design items. Do not copy legacy access predicates without revalidating them against current central policy.

## 8. Retrieval and cross-domain references

Retrieval may provide a unified read/assembly experience, but it must not unify write authority.

- KB, PC and ProjC remain independently authoritative.
- Cross-domain references are typed references to owner-controlled identities and exact revisions.
- Evidence must preserve source domain, object identity, revision, authority state and provenance.
- A read facade may resolve and assemble evidence from multiple services, subject to each owner's authorization and authority rules.
- Search indexes, caches, embeddings and ranking results are derived data, never authority.
- A relationship or successful retrieval does not grant permission to read the referenced content.

The existing central retrieval architecture is a source of requirements to review, not a requirement to preserve legacy query plans, indexes, schemas or implementation channels.

## 9. Legacy evidence and decision precedence

The following precedence applies during the rewrite:

1. Current Owner-confirmed project decisions and central policies in `Idevance/dev-ai-om`.
2. This independent rewrite baseline and later Owner-approved service-specific contracts.
3. Historical design documents and legacy implementation evidence, interpreted with their original date, scope and approval status.
4. Current legacy code/schema behavior as evidence of what the old implementation does, not as a design instruction.

No legacy implementation detail becomes a new requirement merely because it exists in code, migrations, tests or a former design document.

Where an older design conflicts with a current Owner-confirmed decision, the current decision governs. Where a historical detail is not covered by a current decision, it is an input for review, not an implicit decision. Do not silently upgrade Proposed or Draft designs to Approved during migration.

## 10. Repository authority and documentation

`Idevance/dev-ai-om` remains the sole central authority for project-level architecture, cross-repository contracts, Owner decisions and governance.

`Idevance/congition` owns:
- implementation source code for KB, PC and ProjC;
- service-local technical documentation that does not redefine central architecture;
- tests, build configuration and implementation evidence;
- service-specific operational runbooks.

Its root `AGENTS.md` must direct contributors to the central `dev-ai-om` documentation for project-level architecture and decisions. Local documents may refine implementation details within the approved boundaries but may not create competing project-level authority.

## 11. Open design work before implementation

The following are intentionally not decided by this baseline:

1. Service package, process and deployment topology.
2. Per-service domain models, object taxonomies and relationship vocabularies.
3. Canonical Markdown directory layout and Front Matter schemas.
4. Stable ID and revision identity formats.
5. Git credentials and controlled write mechanism.
6. Human proposal/approval/publication representation and audit evidence.
7. Database selection and the exact boundary between workflow state and derived projections.
8. Event delivery, idempotency, projection rebuild and reconciliation details.
9. Service API and event contracts beyond the already-defined CUT behavior.
10. Cross-domain typed reference formats and retrieval interfaces.
11. Per-service migration/import policy for any legacy material worth preserving.
12. Deployment, observability, backup, restore and operational recovery.

These must be designed and reviewed before their implementation. Do not create schema, migrations, APIs or service code merely to fill these open items.

## 12. Explicit non-goals

- No shared cognition database or unified cognition object authority.
- No fourth cognition service or global knowledge registry.
- No AI-PM/LLM global target classifier, semantic deduplication or cross-domain conflict resolver.
- No automatic promotion of source-code changes into formal cognition facts.
- No assumption that legacy KB/PC/ProjC code, schemas or APIs should be ported.
- No dual-primary Markdown/Git and database content writes.
- No implementation authorization implied by this baseline.

## 13. Change history

- 2026-12-16: Initial Owner-confirmed direction for an independent KB/PC/ProjC rewrite in `Idevance/congition`; established three independent authorities, Markdown/Git canonical content, CUT integration, legacy-evidence treatment and implementation boundary.


## 14. Owner-confirmed KB V1 design baseline

The detailed KB-specific decisions are maintained in [KB V1 Service Design Baseline](./KB-V1-DESIGN-BASELINE.md). That document supersedes the earlier exploratory KB direction in this architecture baseline wherever they conflict.

Key corrections to the initial exploratory text above:

- KB's only V1 knowledge object is Document. Memory/working context belongs to AI-PM.
- KB does not define standalone Source, Evidence or Document Revision domain objects.
- Markdown in one Git repository is the only KB knowledge-content authority; Git commit history is the only content-history authority.
- PostgreSQL is not a V1 requirement. The normal retrieval path reads Markdown directly, using repository `INDEX.md` and per-Document metadata for navigation.
- Tags are fully LLM-managed; there is no fixed category tree.
- Provenance and evidence references are recorded directly in Document Markdown, allowing many Documents to refer to the same source/evidence and each Document to record multiple references.
- The LLM autonomously creates, updates, splits, merges, reorganizes and deletes Documents, or discards a CUT. It may independently request AI-PM Tasks for unresolved issues.
- Approximately 15 KB is a soft document-splitting review threshold. Splitting is semantic and hierarchical: promote the file to a same-named directory, place its entry Document at `index.md`, and put focused child Documents alongside it. Repeat this pattern for later splits.
- KB query answering uses metadata/indexes to find candidates, reads Markdown bodies for evidence, and has the LLM synthesize an answer with traceable references.
- Accepted CUT changes and the corresponding navigation index are committed together before KB reports `accepted`.

The earlier KB paragraphs in Sections 2.3, 3.1 and 6.1 are historical/exploratory wording and must be read subject to this Owner-confirmed KB V1 baseline. PC and ProjC design direction is unchanged.

## 15. Change history

- 2026-12-16: Added Owner-confirmed KB V1 service design decisions; superseded exploratory KB memory/revision/database assumptions.

## 16. Owner-confirmed three-repository Git topology

KB, PC and ProjC use **three independent Git repositories**, one per cognition service. The repositories have separate working trees, Git histories, Remotes, credentials, Commit operations and scheduled Push operations.

- KB owns and operates its KB repository.
- PC owns and operates its PC repository.
- ProjC owns and operates one ProjC repository containing all Project-specific directories. V1 does not create one Git repository per Project.
- A service's accepted content change is committed to that service's own repository. No cross-service Commit or Push coordination is required.
- Each service configures its own Git Remote URL, credentials and target branch through runtime/deployment configuration. Credentials and URLs are not written into cognition Markdown or CUT content.
- Each service attempts `git push` once per minute. A failed Push preserves local commits and does not change any CUT's `accepted` result; the next scheduled interval retries. Never force-push or reset local history. A remote divergence stops blind retries and is reported for resolution.

### 16.1 RoomKit file-operation layer and service boundaries

- KB, PC and ProjC use the Rust filesystem component from [RoomKit Tools](https://github.com/roomkit-live/roomkit-tools) as a shared implementation component. This does not adopt the broader RoomKit Agent framework.
- The component is an implementation detail behind service-owned tools. Each service remains responsible for caller authorization, CUT ownership, Workspace selection, operation policy, audit, Git diff validation and recovery.
- The LLM operates on canonical Markdown files directly. It does not generate or execute Python, shell or other programs to modify the corpus, and it does not run Git.
- The filesystem component has no Git, CUT lifecycle, Task, publication, approval or cross-service authority.

#### 16.1.1 Workspace model

- A Workspace is a RoomKit file-operation context and authorization boundary; it is not a Git Worktree.
- KB has one service-owned Workspace rooted at its KB repository. PC has one service-owned Workspace rooted at its PC repository.
- ProjC has one stable, unique Workspace per Project, rooted at that Project's fixed directory inside the single ProjC repository and single Git working tree.
- ProjC does not create a Git Worktree or Git branch per Project. Different Project Workspaces may read and mutate their own directories concurrently. Mutations within one Workspace are serialized.
- A Workspace cannot select, address or access another Workspace or another service's repository. The Worker derives the root from authenticated service/Project context; the LLM cannot supply an arbitrary root.
- KB and PC each have one service-local Writer/FIFO queue. ProjC has one logical FIFO queue and at most one active Writer per Project. Project directories remain persistent when Writers stop.
- Read-only operations may run concurrently. Queries intentionally use the same canonical working directory and may observe uncommitted or intermediate content; V1 does not promise snapshot isolation.
- Git staging, Commit and Push are serialized by a lightweight lock at each repository boundary. ProjC Project file mutations may be concurrent, but ProjC Git operations are repository-wide and serialized.

#### 16.1.2 V1 tool surface

The LLM-facing filesystem surface is deliberately small:

| Operation | V1 policy |
|---|---|
| \`read\` | Open; one file per call |
| \`list\` | Open; bounded and paginated |
| \`glob\` | Open; bounded and paginated |
| \`grep\` | Open; bounded and paginated |
| \`write\` | Open; create a new file, or intentionally replace a whole file with a valid expected revision |
| \`edit\` | Open; localized text edit with a valid expected revision |
| \`diff\` | Open; preview proposed/current changes |
| \`move\` | Available only where document reorganization requires it; source revision required and destination must not already exist |
| \`delete\` | Restricted open; explicit target, valid revision and authorized Workspace required |
| \`trash\` | Not exposed |
| \`patch\` | Not exposed in V1 |
| \`copy\` | Not exposed in V1 |
| shell/process execution | Never exposed |
| Git operations | Never exposed to the LLM or filesystem component |

A new file is created with \`write\`. A localized change uses \`edit\`. Full-content \`write\` over an existing file is allowed only when the LLM intentionally rewrites or reorganizes the complete document and supplies the revision it read. A create operation must fail if the path already exists; an overwrite must never be inferred from a create request.

#### 16.1.3 Revision and mutation safety

- A successful \`read\` returns a revision token derived from the exact file content bytes and relevant file identity/version metadata. The token is opaque to the LLM.
- Any mutation of an existing file, including \`edit\`, full replacement, \`move\` and \`delete\`, must carry the exact \`expected_revision\` obtained from the current read. A directory delete must carry a directory revision representing its current descendant set and revisions.
- A missing, malformed or stale revision rejects the mutation. The LLM must reread and reassess; there is no force-overwrite or force-delete option.
- Revision validation is performed again as close as possible to the filesystem mutation. Concurrent mutations in one Workspace are serialized, preventing two writers from both applying against the same old state.
- A successful mutation is atomic at the individual-file level: write to a uniquely named temporary file in the same directory, flush the file, then rename it into place. Temporary files are cleaned up on failure where safe. A partial file must never be exposed as a completed write.
- A multi-file CUT is not an atomic filesystem transaction. If processing fails partway through, preserve the resulting working-tree state for Worker recovery; do not silently roll back files. The Worker must not report \`accepted\` until all intended changes pass validation and the CUT Commit succeeds.
- \`move\` does not overwrite an existing destination. A move is represented as a source removal and destination creation in Git diff and is validated as part of the CUT.
- \`delete\` is an explicit LLM decision, not an implicit side effect of editing, splitting, merging or index maintenance. Recursive deletion is permitted only for a specifically targeted Document directory inside the Workspace. The Workspace root, repository root and Project root cannot be deleted through ordinary file tools.
- Deleting a Document changes only the current working tree and navigation/index content. It does not erase Git history, CUT intake records or provenance material still referenced elsewhere.

#### 16.1.4 Filesystem containment and object types

RoomKit path checks are not an OS sandbox. The service must enforce the following rules in the filesystem adapter and retain container/VM or OS-level service-account isolation as the outer boundary:

- Resolve every operation beneath the Worker-selected Workspace root. Reject absolute paths, parent traversal, path-prefix tricks and any path that resolves outside the root.
- Reject symlinks in every path component; do not create symlinks and do not follow existing symlinks. A symlink encountered during traversal or mutation causes the operation to fail closed.
- Do not create hard links. Reject regular files whose hard-link count is greater than one. Do not treat a hard link as a safe alias or follow it.
- Permit only ordinary directories and regular files. Reject FIFOs, sockets, character/block devices and all other special filesystem object types.
- Use no-follow and race-resistant filesystem operations where supported; do not rely solely on a prior string-path check. Revalidate the target object immediately before mutation to reduce time-of-check/time-of-use races.
- File tools must not change ownership, permissions, ACLs or other security metadata. They operate only on content and approved directory organization.

#### 16.1.5 Content and resource limits

- File content is UTF-8 text; Markdown is the primary format. Validate actual bytes, not merely the filename extension. Reject binary content and any file that cannot be decoded as UTF-8. Do not automatically convert encodings.
- The maximum size of one file is 1 MiB (1,048,576 UTF-8 bytes). \`read\` rejects a larger file; \`write\` and \`edit\` reject a resulting file larger than the limit. No automatic truncation or splitting occurs at the tool layer.
- The KB 15 KB document-splitting threshold remains a semantic review signal and is not replaced by this hard tool limit.
- \`read\` returns one file only. The LLM may issue multiple reads. No bulk-read operation is added in V1.
- Default response bounds: \`list\` returns at most 200 entries per page; \`glob\` returns at most 200 paths per page; \`grep\` returns at most 100 matches per page and at most 256 KiB of match text per response. Results expose an explicit continuation cursor or truncation indicator; they must never silently imply that a bounded result is complete.
- Search operations do not follow symlinks. Files over the 1 MiB limit or invalid UTF-8 files are not searched; the result reports the skipped path and reason rather than silently omitting it.
- Enforce a bounded request/response size and execution deadline at the adapter boundary. Limits are configuration constants, not LLM-controlled parameters. V1 does not add a general-purpose archive, binary or media-processing interface.

#### 16.1.6 Audit and Worker verification

- Every successful mutation operation (\`write\`, \`edit\`, \`move\`, \`delete\`) produces a structured audit event owned by the service Worker. Read-only calls are not individually audited in V1.
- Each mutation event records at least: service identity, CUT ID, Workspace/Project ID where applicable, Writer/run identity, operation type, normalized relative path, operation time, pre-operation revision and post-operation revision. For deletion, the post-operation value is an explicit deleted/tombstone marker.
- Audit records are append-only from the LLM's perspective. The LLM cannot create, edit or delete audit records. The audit sink is operational evidence, not a second authority for file content; Git remains the canonical content history.
- The Worker records the CUT's changed-file manifest from actual successful operations, then compares it with the repository's actual Git diff. Git diff is authoritative; an LLM-reported file list or tool transcript alone is insufficient.
- A CUT may produce at most one knowledge Commit. The Commit message includes the complete CUT ID. The Worker verifies that all changes in the staged diff belong to that CUT and the authorized service/Workspace scope before committing.
- KB/PC each use their own repository-local Git lock. ProjC uses one repository-local lock shared by all Project Writers for staging, Commit and Push; file edits in separate Project Workspaces remain concurrent.
- A Commit failure preserves modified files. Recovery checks full Git history for the exact CUT ID before retrying: one match means the Commit exists and only operational finalization remains; zero matches permits retrying the preserved changes; multiple matches are an integrity error. Pause later CUTs in the affected Workspace, while independent Workspaces may continue if repository-level Git state remains safe.
- Each service pushes on its own one-minute schedule. Push failure does not reverse a local Commit or change a CUT's accepted outcome. Never force-push or reset local history; stop blind retries on remote divergence and report the conflict.

#### 16.1.7 Operational defaults

- A Workspace mutation lock is held only for one filesystem mutation, not for the entire LLM reasoning session or CUT. This allows reads and independent Project Workspaces to make progress without permitting same-Workspace write races.
- The Worker owns the CUT-level processing lease and ensures only one active Writer processes a given KB/PC queue or ProjC Project queue.
- Temporary write files use an internal name that is not returned by normal list/glob/grep results. Startup recovery may remove only clearly abandoned temporary files created by this adapter; it must not delete arbitrary user files.
- File operation failures are explicit and typed (for example: not found, outside Workspace, unsupported file type, invalid UTF-8, size limit, stale revision, destination exists, permission denied, I/O failure). The LLM receives a concise actionable error and may reread/replan; it cannot override a security or revision failure.
- V1 does not promise cross-file transactions, snapshot reads, undo stacks, a trash/recycle bin, general binary file support, arbitrary permissions management or a user-selectable filesystem root.

### 16.2 ProjC Project directory lifecycle

- Each ProjC Project has one stable, unique, persistent directory inside the single ProjC repository.
- That directory is the Project's RoomKit Workspace and authorization boundary; it is not a Git Worktree, branch or separate repository.
- A Project Writer starts lazily when that Project has pending work and may stop when its queue is empty; the directory remains.
- A Project Writer may not modify KB, PC or another Project's directory. Different Project Workspaces may be read and edited concurrently.
- Each Project Workspace serializes its own mutations. ProjC repository staging, Commit and Push operations serialize across all Projects under the single ProjC repository lock.
- Project directory deletion is an explicit Project lifecycle operation, not part of ordinary CUT processing and not exposed through the ordinary Document \`delete\` tool.

## 17. Change history

- 2026-12-16: Owner superseded the unified Git repository and global Commit Coordinator design. KB, PC and ProjC now use three independent Git repositories, each with its own working tree, Git history, Remote, credentials and one-minute Push schedule.
- 2026-12-16: Owner confirmed ProjC remains one repository containing all Project directories, not one repository per Project. Project Writers may edit separate directories concurrently, while ProjC Git staging/Commit/Push operations serialize only within the ProjC repository.
- 2026-12-16: Owner confirmed RoomKit Tools Rust filesystem component as the shared V1 file-operation layer for KB, PC and ProjC, with revision-checked mutations, same-directory temp-file-and-rename writes, bounded tools and no shell/Git authority. Service Workers retain Git diff validation and all Git lifecycle responsibilities.
- 2026-12-16: Owner confirmed LLMs directly read/write Markdown through file tools; each CUT records changed files, validates them against actual Git diff, then commits immediately in its service repository. No generated Python editing scripts or global Coordinator are required.
- 2026-12-16: Earlier unified-repository, shared KB/PC Writer, global Commit Coordinator, global Git queue and shared Remote decisions are superseded.

- 2026-12-16: Owner confirmed restricted LLM delete within the authorized Workspace, including explicit recursive Document-directory deletion, revision validation, prohibition on deleting the Workspace/repository/Project root, and preservation of Git history.
- 2026-12-16: Owner confirmed ProjC Workspace means a RoomKit file-operation authorization context rooted at each Project's persistent directory, not a Git Worktree; no additional Git Worktrees are created.
- 2026-12-16: Owner confirmed symlink creation/following and hard-link creation/use are prohibited, and only regular files and ordinary directories are accepted.
- 2026-12-16: Owner confirmed UTF-8 text-only content and a 1 MiB per-file hard limit; list/glob/grep are bounded and paginated, while read handles one file per call.
- 2026-12-16: Owner delegated remaining RoomKit filesystem implementation defaults to the architecture owner; this section records the complete V1 tool, Workspace, revision, containment, content, resource, audit and recovery contract.
