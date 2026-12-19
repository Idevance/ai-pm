# Idevance Cognition System

- Status: **Proposed baseline / documentation consolidation in progress**
- Owner: AI-PM product governance
- Implementation repository: [Idevance/congition](https://github.com/Idevance/congition) (independent rewrite; implementation not yet started)
- Legacy implementation evidence: [Idevance/ai-pm](https://github.com/Idevance/ai-pm) (historical reference only for the new rewrite)
- Last reviewed against: `Idevance/ai-pm/master` at `f040e94126f29132b48e8d1fde293a328c12ec42` (2026-12-16 documentation-authority alignment; not a code/runtime verification baseline)

This directory defines the product-level meaning, boundaries, source-of-truth rules and loading workflow for the three cognition domains. The independent rewrite target is `Idevance/congition`; legacy implementation details in `Idevance/ai-pm` are historical evidence, not constraints on the new design.

## The three domains

| Domain | Canonical short name | Purpose | Primary authority |
|---|---|---|---|
| Knowledge Base | **KB** | Shared knowledge assets, documents, revisions, memories, references and retrieval evidence | KB-owned Markdown/Git content; DB is governance/operational state and derived projection |
| Product Cognition | **PC** | What a product is: vision, business domains, capabilities, modules, features, actors, scenarios, processes, rules and product decisions | PC-owned Markdown/Git cognition facts; DB is governance/operational state and derived projection |
| Project Cognition | **ProjC** | What a specific project/repository is: repositories, technology stack, repository modules and their evidence/relations | ProjC-owned Markdown/Git cognition facts; DB is governance/operational state and derived projection |

**Terminology warning:** PC means Product Cognition, not Project Cognition. Project Cognition is ProjC. Do not collapse PC and ProjC or use the ambiguous abbreviation “PC” for a project.

**Historical naming clarification (Owner context, 2026-12-09):** The abbreviation was not unambiguous throughout the product's history. Early AI-PM/S01-04 materials used **PC** for *Project Cognition* before Product Cognition became a separate concept. Product Cognition was introduced later and the dedicated `pc.*` implementation uses PC for *Product Cognition*. Project technical cognition was subsequently separated into `projc.*` (ProjC). This historical overlap explains why older documents, legacy `ai.cognition_*` / `ai.project_knowledge` paths and newer `pc.*` / `projc.*` terminology can appear inconsistent.

Canonical interpretation from the split onward:
- `pc.*` = **Product Cognition (PC)**.
- `projc.*` = **Project Cognition (ProjC)**.
- Legacy `ai.cognition_*` / `ai.project_knowledge` references must be interpreted from their document/code date and context; do not mechanically rename or migrate them based on the abbreviation alone.
- Historical documents retain their original wording; new documents and APIs must use the unambiguous names PC and ProjC.


## Documents

- [KB / PC / ProjC Independent Rewrite Architecture Baseline V1](KB-PC-PROJC-INDEPENDENT-REWRITE-ARCHITECTURE-BASELINE-V1.md) — Owner-confirmed direction for a clean rewrite in `Idevance/congition`; three independent authorities, Markdown/Git canonical content, CUT integration and legacy-evidence boundary. Design baseline only; no implementation authorization.

- [CUT Protocol Baseline V1](../../protocol/CUT-PROTOCOL-BASELINE-V1.md) — Owner-confirmed cross-domain work-item contract for AI-PM → KB / PC / ProjC cognition updates; independent domain decisions and Markdown/Git persistence. Proposed design baseline; wire-level bindings remain TBD.

- [AI-PM Product and System Architecture Baseline V1](../architecture/IDEVANCE-AI-PM-PRODUCT-AND-SYSTEM-ARCHITECTURE-BASELINE-V1.md) — AI-PM's responsibility boundary, including CUT lifecycle, dispatch and Task creation.
- [KB Markdown + Git Storage Topology V1](../designs/KB-MARKDOWN-GIT-STORAGE-TOPOLOGY-V1.md) — KB canonical-content target and Git/projection migration dependencies, including the CUT accepted-result requirement.

- [Idevance Five Parallel Development Tracks Architecture V1](../dev/decisions/IDEVANCE-FIVE-PARALLEL-DEVELOPMENT-TRACKS-ARCHITECTURE-V1.md) — five parallel development tracks and the target independence of KB, PC and ProjC; architecture proposal, not implementation authorization.

- [KB V1 Domain Model Proposal](KB-V1-DOMAIN-MODEL-PROPOSAL.md) — first-pass KB-owned concepts, provenance, immutable revisions, Team ownership, Memory boundaries and retrieval semantics; Proposed for Owner review, not implementation-approved.
- [KB — Knowledge Base](kb.md)
- [Cognition Retrieval Architecture Baseline V1](../architecture/COGNITION-RETRIEVAL-ARCHITECTURE-BASELINE-V1.md) — cross-domain retrieval contract; does not merge KB/PC/ProjC/S02 ownership.
- [Orca 与 Idevance：Agent 编排、执行边界及可借鉴能力对照研究](research/ORCA-AGENT-ORCHESTRATION-COMPARISON-2026-12-11.md) — Orca Worker / Worktree / Review / Bot 能力对照；Research / Proposed，不构成架构决策或实现授权。
- [Idevance Attempt → Workspace → Runner 生命周期对照研究](research/IDEVANCE-ATTEMPT-WORKSPACE-RUNNER-LIFECYCLE-RESEARCH-2026-12-11.md) — 对照 AI-PM Attempt、SEM Execution、Runner Process 与 Workspace 的身份、生命周期、Git 证据及恢复边界；Research / Proposed，不构成架构决策或实现授权。
- [Windows / Linux Runner Workspace 能力差距审计](research/IDEVANCE-WINDOWS-LINUX-RUNNER-WORKSPACE-GAP-AUDIT-2026-12-11.md) — 基于默认分支源码与测试审计两端 Workspace 实现、清理风险及 Git 能力差距；Research / Proposed，不构成实现授权。
- [KB Markdown + Git Storage Topology and Front Matter Design V1](../designs/KB-MARKDOWN-GIT-STORAGE-TOPOLOGY-V1.md) — proposed storage topology, Front Matter, Git/DB projection and failure-recovery design; not approved for implementation.
- [KB Memory Freshness and Context Assembly Design V1](../designs/KB-MEMORY-FRESHNESS-AND-CONTEXT-ASSEMBLY-V1.md) — proposed working-memory freshness, source invalidation, refresh lifecycle and cross-domain context assembly; design only.
- [KB Memory Freshness Source Contract Audit — 2026-12-09](../capabilities/audits/KB-MEMORY-FRESHNESS-SOURCE-CONTRACT-AUDIT-2026-12-09.md) — source-level version tokens, exact revision pins, event coverage and implementation gaps.
- [Product Cognition — PC](product-cognition.md)
- [PC V1 Service Design — First-Principles Candidate](PC-V1-SERVICE-DESIGN-CANDIDATE-2026-12-17.md) — DRAFT under DEV-TASK-067; Product-owned PC service design, Markdown/Git content authority, governance, relationships and optional supporting persistence; not approved for implementation.
- [RoomKit Cognition Service Integration Contract Design](../dev/tasks/DEV-TASK-068-roomkit-cognition-service-integration-contract-design.md) — DEV-TASK-068 WP-0; shared filesystem/service adapter, trusted Workspace context, mutation evidence, Writer/queue and Git boundary design; design-only, no implementation authorization.
- [RoomKit Cognition Service Integration Contract Candidate V0.1](ROOMKIT-COGNITION-SERVICE-INTEGRATION-CONTRACT-CANDIDATE-V0.1.md) — DRAFT under DEV-TASK-068; independent review requested, not approved for implementation.
- [RoomKit Cognition Service Integration Contract Candidate V0.3](ROOMKIT-COGNITION-SERVICE-INTEGRATION-CONTRACT-CANDIDATE-V0.3.md) — DRAFT under DEV-TASK-068; incorporates the V0.2 independent review and Owner-confirmed multi-instance / one-Writer-process-per-directory constraints; author self-review PASS WITH CONDITIONS; independent incremental review pending; no implementation authorization.
- [ProjC Data Model and Governance Baseline V1](PROJC-DATA-MODEL-AND-GOVERNANCE-BASELINE-V1.md) — Project-scoped object taxonomy, relationship authority, evidence, proposal/publication, conflict and implementation evidence.
- [Idevance Product Cognition Architecture V1](../designs/IDEVANCE-PRODUCT-COGNITION-ARCHITECTURE-V1.md) — approved PC Product-scope boundary; detailed data model and governance remain in progress.
- [AI-PM KB / PC / ProjC Architecture Migration Review](../governance/reviews/AI-PM-KB-PC-PROJC-ARCHITECTURE-MIGRATION-REVIEW-2026-12-16.md) — reconciliation of legacy KB/PC service architecture, ProjC object registry, retrieval design and historical implementation audits against these central cognition baselines.
- [Idevance AI Knowledge and Access Baseline V1.1](../designs/IDEVANCE-AI-KNOWLEDGE-AND-ACCESS-BASELINE-V1.md) — governing Team-wide human collaboration policy, unified LLM understanding across PC/ProjC/KB/business records/ADR, one-human confirmation and no routine object-level ACLs.
- [Team-wide Access Gap Audit V1](../audit/IDEVANCE-TEAM-WIDE-ACCESS-GAP-AUDIT-V1.md) — static source audit of current PC/ProjC/KB/Project gates, Team membership and the missing Project→Team ownership relation; no runtime changes.
- [Team-wide Collaboration Implementation Plan V1](../designs/IDEVANCE-TEAM-WIDE-COLLABORATION-IMPLEMENTATION-PLAN-V1.md) — phased target plan for Project→Team ownership, shared human authorization, PC/ProjC/KB migration, retrieval and Agent isolation; design only.
- [Project Team Ownership Model V1](../designs/PROJECT-TEAM-OWNERSHIP-MODEL-V1.md) — recommended one-owning-Team model for Projects, including same-Tenant integrity, ownership reconciliation and why Product–Project links must not act as ACLs.
- [Team-wide Collaboration Decision](../decisions/IDEVANCE-DEC-ACCESS-TEAM-WIDE-2026-12-08.md) — Owner-directed decision superseding Product/Project membership gates and dual-owner link authorization for ordinary collaboration, while preserving Team/Agent/security boundaries.
- [Project Team Ownership Dry-run SQL](../audit/PROJECT-TEAM-OWNERSHIP-DRY-RUN-V1.sql) — read-only Project→Team candidate mapping report; prepared, not executed.
- [Team/Product/Project Tenant Integrity Dry-run SQL](../audit/TEAM-PRODUCT-PROJECT-TENANT-INTEGRITY-DRY-RUN-V1.sql) — read-only report for existing same-Tenant FK violations before adding composite constraints; prepared, not executed.
- [Product-scoped PC Data Model V1](../designs/PRODUCT-SCOPED-PC-DATA-MODEL-V1.md) — proposed logical data model for Product-owned PC objects, revisions, versions, proposals, evidence and PC↔ProjC relationships; detailed decisions remain pending.
- [Product-scoped PC Governance and Approval V1](../designs/PC-PROD-GOVERNANCE-AND-APPROVAL-V1.md) — Historical PC-PROD-14A–14C Product-Member-only rule superseded by Team-wide baseline: any active human Team Member in the owning Team may approve/reject/publish ordinary PC; one confirmation, author self-confirmation allowed.
- [PC-PROD Context and Reference Contract V1](../designs/PC-PROD-CONTEXT-AND-REFERENCE-CONTRACT-V1.md) — PC-PROD-15A–15F context/reference contract; Product-Member-only access assumptions superseded by Team-wide baseline, while explicit Product context, multi-Product selection, typed ProjC resolution, Product-addressed events and association semantics remain target constraints.
- [PC-PROD Legacy Migration Plan V1](../designs/PC-PROD-LEGACY-MIGRATION-PLAN-V1.md) — proposed historical PC migration strategy; design only, no runtime inventory or migration execution authorized.
- [PC-PROD Static Schema Inventory V1](../audit/PC-PROD-STATIC-SCHEMA-INVENTORY-V1.md) — repository-only table/constraint inventory, ownership implications and schema/taxonomy discrepancies; no database access.
- [PC-PROD Table Migration Mapping V1](../audit/PC-PROD-TABLE-MIGRATION-MAPPING-V1.md) — per-table migration disposition, 79-FK dependency graph and target constraint/trigger requirements; design only.
- [PC-PROD Consumer Impact Inventory V1](../audit/PC-PROD-CONSUMER-IMPACT-INVENTORY-V1.md) — static impact inventory for PC writes, AI context, retrieval, indexing, visualization, cross-domain references, events and tests.
- [Project Cognition — ProjC](project-cognition.md)
- [Cognition Authoring Standard](authoring-standard.md) — proposed common rules for authoring, evidence, provenance, relationships and review
- Templates:
  - [PC object template](templates/pc-object-template.md)
  - [ProjC object template](templates/projc-object-template.md)
  - [KB document template](templates/kb-document-template.md)
- [Cognition loading policy](loading-policy.md)
- [Feature development workflow](../governance/feature-development-workflow.md)
- [AI-PM implemented capability baseline](../capabilities/ai-pm-capability-baseline.md)
- [PC / ProjC / KB Implementation Baseline (2026-12-09)](../capabilities/audits/IDEVANCE-PC-PROJC-KB-IMPLEMENTATION-BASELINE-2026-12-09.md) — static source audit distinguishing existing implementations from target migrations and remaining gaps.

## Access policy

Team-wide human collaboration is the target default: active human Team Members can read and collaborate across Products and Projects owned by their Team without Product Member or Project Member grants. Agent/Runner access remains explicitly Project-bound. Tenant and Team isolation remain mandatory. See [AI Knowledge and Access Baseline V1.1](../designs/IDEVANCE-AI-KNOWLEDGE-AND-ACCESS-BASELINE-V1.md).

## Cross-domain relationship

- KB holds reusable knowledge and evidence. It is not a substitute for structured product or project cognition.
- PC describes product semantics and product structure.
- ProjC describes the technical/project environment and repository facts.
- Requirements, Design, ADR, Tasks and execution records remain their own business domains. They may link to KB, PC and ProjC; they must not be silently reclassified as cognition objects.
- Unified Retrieval is a cross-domain read/assembly capability. It does not merge ownership or formal confirmation authority.

## Status vocabulary

Use the following labels in all capability documentation:

- `IMPLEMENTED`: current default-branch source and tests provide direct evidence for the stated behavior.
- `PARTIALLY_IMPLEMENTED`: a meaningful subset exists; explicitly list missing paths or constraints.
- `DESIGNED`: an approved or stable design exists, but implementation is not proven.
- `PROPOSED`: an option or draft awaiting decision/approval.
- `UNKNOWN`: evidence has not been inspected sufficiently.
- `DEPRECATED`: explicitly retired; retain provenance and replacement.

A merged document, schema table, route, PR description or passing isolated test is not by itself proof of end-to-end capability. Every implementation claim must identify its evidence and scope.

## Authority and maintenance

- `Idevance/dev-ai-om` owns the project-level cognition contract, terminology, cross-domain boundaries, CUT protocol and Owner decisions.
- `Idevance/congition` will own KB/PC/ProjC implementation code, service-local technical documentation, tests, build configuration and runtime evidence.
- `Idevance/ai-pm` remains a legacy implementation/evidence source during the independent rewrite; its existing code, database migrations and API behavior do not constrain the new design.
- Detailed legacy design records remain linked to their source with exact revision and original status until a separately reviewed migration explicitly moves or rewrites them. The central [AI-PM Product and System Architecture Baseline](../architecture/IDEVANCE-AI-PM-PRODUCT-AND-SYSTEM-ARCHITECTURE-BASELINE-V1.md) and [AI Collaboration Workspace Interaction Baseline](../designs/AI-COLLABORATION-WORKSPACE-INTERACTION-BASELINE-V1.md) are the first partial rewrites; remaining AI-PM documents are tracked in the [central migration register](../governance/CROSS-REPOSITORY-DOCUMENTATION-MIGRATION-REGISTER.md).
- Human confirmation remains mandatory for formal knowledge publication, formal cognition decisions/publication, product/architecture decisions and final acceptance as defined by the relevant domain contract.

- [Execution Boundary: SEM, Runner, Harness and MCP](EXECUTION-BOUNDARY-SEM-RUNNER-HARNESS-MCP.md) — Owner-confirmed cross-domain execution responsibility chain, MCP Delivery submission decision boundary, and distinction between process exit, accepted submission and human acceptance.

## CUT integration — cross-domain work-item contract

The [CUT Protocol Baseline V1](../../protocol/CUT-PROTOCOL-BASELINE-V1.md) is the canonical cross-domain contract for cognition-update candidates.

- Every user-confirmed CUT is dispatched by AI-PM to **all three** independent cognition authorities: KB, PC and ProjC.
- AI-PM/LLM do not select target services or determine domain value. Each owning service decides whether the CUT belongs to its domain and whether to absorb or discard it.
- KB, PC and ProjC independently own their domain decisions, canonical Markdown/Git facts, processing and final result. No cross-service transaction, global acceptance decision or rollback exists.
- Each service-generated request UUID identifies one immutable consumption work item. Submission ACK means durable receipt, not acceptance.
- `accepted` requires the domain-owned Markdown update to be committed to authoritative Git and the commit SHA to be recorded; `discarded` is a normal completed decision; `failed` is reserved for an unrecoverable processing outcome.
- A service may independently request an AI-PM Task for a follow-up issue. Its own `todo.md` tracks those Task IDs; AI-PM remains authoritative for Task identity and lifecycle.
- CUT is immutable after user confirmation and is a one-time work item. Later corrections require a new CUT.

This protocol is a **Proposed design baseline**, not evidence that the asynchronous APIs, Git write path or migration to Git-canonical content are already implemented. Existing domain governance remains in force: CUT confirmation does not itself replace a domain's required formal human approval/publication gate. Current PostgreSQL-backed content paths are recorded as migration gaps where applicable.
