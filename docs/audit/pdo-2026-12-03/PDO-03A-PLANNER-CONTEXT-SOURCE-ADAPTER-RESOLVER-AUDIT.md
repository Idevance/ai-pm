# PDO-03A — Planner Context Source Adapter / Resolver Audit

| 项目 | 内容 |
|---|---|
| 日期 | 2026-12-03 |
| 状态 | Static code audit complete; implementation gaps identified |
| 审计基线 | `master` code snapshot `38da0846287a50b92034ec4668de40c727469755` |
| 关联设计 | PDO-03 Planner Context & Evidence Architecture |
| PR | #23, documentation-only branch; no runtime changes in this audit |
| 结论 | Existing PC/KB retrieval and context projections are reusable, but same-Product scope, shared Conversation reads, generic secret exclusion, and Manifest write-through are not implemented end-to-end. |

---

## 0. Executive Summary

PDO-03's application-layer Context Assembly direction remains valid. The repository already contains useful building blocks:

- PC/KB Unified Retrieval with a typed `RetrievalPort`, deterministic fallback, plan validation, evidence metadata and bounded traversal;
- separate PC and ProjC services, plus KB L1 memory and Discussion Memory references;
- Project Conversation, Discovery Interview and Task Run Context projections;
- Task Plan Revision JSONB, immutable revision governance, SHA-256 content hashing and Task formalization;
- D4/D5 delivery and verification foundations described by PDO-01A/02C.

However, the current code does **not** yet satisfy the product-level sharing and security contract required by PDO-03.

### Blocking findings

1. **Product and Product–Project runtime entities are implemented; the Planner read-scope resolver is not.** `core.product`, `core.product_member`, and `core.product_project_link` exist (migrations 0038/0040); Product API and application services support Product/Link CRUD; migration 0047 preserves withdrawn Link history. The missing capability is a trusted read-only resolver that expands an anchor Project to directly linked sibling Projects for Planner context. Do not recreate Product tables, Product Membership, or Link CRUD.
2. **Conversation reads remain principal-owner scoped.** `ai.conversation` carries `principal_id`; message retrieval and Discussion Memory reference validation enforce the owner. This conflicts with the user's later decision that ordinary content, including project conversation content, is readable across Projects of the same Product.
3. **No general secret scrubber was found in the Chat → persistence → prompt path.** Existing Discovery Context deliberately avoids provider credential tables and has credential-free SQL tests, but that is not equivalent to detecting and excluding secrets accidentally pasted into user messages, project records or KB content.
4. **Plan Revision Manifest is not write-through compatible yet.** JSONB and hash primitives are suitable in principle, but create/update APIs rebuild content from `tasks[]` only. A supplied Manifest would not currently survive those paths.
5. **PC-P / full PC-J are not implemented as the target three-domain model.** Current `pc.*` and `projc.*` remain Project-scoped; PC-P and PC-J provenance/authority semantics remain subject to P4-03 decisions.

No code, schema, migration, deployment or permission behavior was changed by this audit.

---

## 1. Audit Baseline and Scope

The PR #23 head at audit start was `06e2faa15fee7748bfae869b71d7f4fa430b1154`; PR #23 remained Open / Draft / unmerged. The PR's base commit is `38da0846287a50b92034ec4668de40c727469755`, which is the code snapshot used by the default-branch code search and file reads.

The audit inspected:

- Retrieval REST route, contract and implementation;
- PC / ProjC schema and scope evidence;
- Product and Product–Project design/decision records;
- Discussion Memory reference resolution;
- Conversation application/API and model-reply paths;
- Discovery Context security and credential-exclusion tests;
- Task Plan backend, migration contract and frontend API type;
- existing `plan.md` to avoid mixing PDO work into the unrelated four-repository integration plan.

This is a static repository audit. It did not inspect deployed environment variables, production database rows, live Product configuration, external JWT claims, or running service behavior.

---

## 2. Product Scope Resolver — BLOCKING

### 2.1 Current implementation facts

- `migrations/0038_org_model_phase1.sql` creates `core.product` and `core.product_project_link`; Product belongs to one Team and Product↔Project is N:M.
- `migrations/0040_product_membership.sql` creates `core.product_member`.
- `migrations/0047_product_link_withdraw.sql` adds `withdrawn_at / withdrawn_by` and an active-link partial unique index. A valid link is `withdrawn_at IS NULL`; withdrawal preserves history and permits a later new Link row.
- `crates/pm-application/src/product.rs` implements Product and Link application operations, including `create_product_link`, `end_product_link`, `list_product_links`; `apps/pm-api/src/products.rs` exposes Product and Link routes.
- `apps/pm-api/src/support.rs::project_visible / require_project_visible` still define ordinary Project visibility by direct `core.project_member` membership. This helper does not expand scope through Product Links.
- The Product API's Link listing is a Product administration/read surface; it is not a general project-content resolver.

### 2.2 What is still missing

- No shared application-layer service was found that takes a trusted anchor Project and returns all directly linked sibling Projects through active Product Links.
- Existing `RetrievalCaller` / `ValidatedPlan` bind one `project_id`; retrieval validation explicitly denies cross-Project traversal.
- Existing PC and ProjC read services are Project-scoped. The Product Link model exists, but neither domain has a Planner-facing Product-scope adapter.
- `core.product_member` represents Product governance membership. It must not be reused as a per-object content ACL, nor confused with the user's simpler same-Product ordinary-content sharing rule.
- `delivery.task_product` is a separate Task-to-Product business-benefit association; it is not the Project-to-Product scope relationship.

### 2.3 Consequence

No Product tables, Product Membership table, Product–Project Link table, or Link CRUD should be recreated. The missing component is a trusted, read-only, one-hop Product-linked Project scope resolver for Planner Context Assembly. Widening `project_id` inside the LLM retrieval plan or dropping `require_project_visible` is not an acceptable substitute.

### 2.4 Recommendation

1. Reuse `core.product_project_link` and its active/withdrawn semantics; no schema migration is required for the resolver itself.
2. Resolve the anchor Project's active Product Links, then directly linked sibling Projects for those same Product IDs. Do not traverse through a sibling Project's other Product Links.
3. Keep current Project entry authorization separate from sibling read scope. Do not broaden a generic helper used by write handlers; use an explicit read-only Planner scope contract.
4. Do not require `core.product_member` membership as a content ACL for this Planner context rule. Product Member remains a governance identity.
5. Keep other Product content out of scope unless directly linked through a Product shared with the anchor Project.
6. Preserve each source Project ID and object revision in Evidence Envelopes.

**Status: Product/Link runtime exists; Planner Product-scope read resolver is missing.**

---

## 3. PC-P / PC-J / ProjC / KB Source Adapters

### 3.1 PC

Current PC is a Project-scoped Product Cognition implementation:

- `pc.cognition_object`, `pc.cognition_revision`, `pc.cognition_version` and related tables carry `project_id`.
- The P4-03 code-evidence audit states that all PC tables lack `product_id`.
- The P4-03 V1.1 PC-P / PC-J three-family target remains Draft / PROPOSED pending DR-01~DR-09.
- PC-J provenance values `project_original / derived / variant` are DESIGN_ONLY; no corresponding columns/fields were found in the audited implementation.

**Adapter status:** current Project-scoped PC reads can be reused for the current Project. Do not label them PC-P or claim cross-Project PC-J provenance until the corresponding domain model and authority rules are implemented.

### 3.2 ProjC

- ProjC is a separate implemented domain and must remain separate from PC-J.
- Object creation and relationship resolution are scoped by `tenant_id + project_id`.
- Its current object dictionary and integrity constraints have known limitations recorded by the P4-03 audit.
- It has no Product-wide read resolver.

**Adapter status:** reusable for current-Project technical cognition. Same-Product sibling Project access depends on the Product resolver and a deliberately authorized read path.

### 3.3 KB / Discussion Memory

- The PC/KB RetrievalPort is a reusable unified retrieval component, but its current query boundary is one Project.
- Discussion Memory stores approved L1 summaries in KB and references Platform conversation/task-interaction records; it does not replace the original message stores.
- `discussion_memory_for_task()` computes memories from Task and associated Requirement subjects within the supplied Project.
- `AI_PM_DISCUSSION_MEMORY_INJECTION` defaults off.
- `resolve_refs()` checks the target Project and, for Conversation Message evidence, requires `c.principal_id = proposer_principal_id`.

**Adapter status:** reuse KB retrieval and approved memory summaries. Do not treat Discussion Memory as all Conversation history. Do not promote raw conversation text into shared KB/PC automatically.

### 3.4 RetrievalPort reuse and required extension

The current RetrievalPort is a useful foundation, not a complete Planner Context API:

- Existing strengths: LLM proposes a retrieval plan; deterministic code validates it; validated plan is required for execution; bounded traversal and deterministic fallback exist.
- Current domain coverage: PC and KB. ProjC, Requirements, Design, ADR, Tasks, Delivery and Repository facts need their existing source adapters / direct object projections.
- Current scope: one Project. Cross-Project retrieval is explicitly denied by current V1 validation.
- Public REST surface: `POST /v1/retrieval/query?project_id=...`; the internal plan/execute/expand/evidence operations are not separate REST endpoints.
- `AI_PM_RETRIEVAL_PLANNER` defaults off; deterministic fallback remains available.

Recommendation: PDO-03B should compose the existing RetrievalPort with formal-object and ProjC adapters. Product scope must be resolved by trusted application code, not inferred by the LLM. Any extension to retrieval authorization must carry the resolver's validated Product scope and sibling Project set through validation and execution.

---

## 4. Conversation Read Scope — BLOCKING

### 4.1 Current implementation facts

- Conversation rows include `tenant_id`, `project_id` and `principal_id`.
- Conversation API operations pass both `project_id` and `principal_id` to application services.
- `ai_interactions` checks `c.principal_id = $5` when resolving a message interaction.
- `discussion_memory::resolve_refs()` checks `c.principal_id = proposer_principal_id` for Conversation Message evidence; comments explicitly describe the message as owner-private.
- `conversation_reply` loads the user/assistant message contents for the conversation to form a model reply.
- The current Conversation model is therefore not simply a Project-shared transcript.

### 4.2 Required alignment

The user's later product decision supersedes the older owner-private read restriction for ordinary project content:

- Ordinary project conversation content must be readable by other Projects in the same Product.
- Keep author identity and audit attribution; do not erase who wrote a message.
- Do not automatically turn every raw chat message into PC / ProjC / KB knowledge. Structured decisions, summaries and evidence promotion remain governed by the relevant domain process.
- Do not include sensitive values in shared reads or Planner prompts.

The existing principal-owner predicate must not remain the default Planner read boundary for same-Product ordinary content. The exact Conversation API and reference-resolution changes must be designed against the Product resolver rather than bypassing SQL checks ad hoc.

**Status: BLOCKED on Product scope resolver and explicit Conversation read-path alignment.**

---

## 5. Sensitive Information Exclusion — BLOCKING SECURITY GAP

### 5.1 Existing positive controls

- `crates/pm-ai/src/discovery_context.rs` documents a credential-free projection: its SQL projection does not touch `ai.team_llm_provider` or token/secret columns.
- Discovery Context tests scan SQL constants for provider/credential references.
- The Discovery Context prompt has role/security boundary sections and treats context as untrusted data.
- The codebase has a `secret` module and protected credential-management paths for application-managed secrets.

These controls protect specific projections and application-managed secret storage. They do not establish a general Chat-input secret-exclusion guarantee.

### 5.2 Gap

The audited Chat path stores message content in `ai.conversation_message`; the conversation reply path reads user/assistant content to construct the model interaction. No general-purpose secret detection/redaction gate was identified in the inspected Chat ingress → persistence → prompt path.

The repository search also did not identify a definitive existing design document specifying the exact dedicated sensitive-page route and its JWT authorization contract. This does not change the user's already-confirmed rule; it means the implementation must locate and reuse the established route/contract rather than invent a new one.

### 5.3 Required controls before Planner rollout

1. Prevent credential values from being accepted into ordinary Chat/Planner input where feasible; do not echo detected values back to the user.
2. Apply a deterministic secret-exclusion gate before ordinary message persistence and again before any model prompt assembly. A prompt instruction alone is insufficient.
3. Ensure context adapters, KB/Cognition projections, Manifest serialization, LLM metadata and routine logs do not copy secret values.
4. If a secret is needed, return only a navigation action / URL for the dedicated sensitive page. The target page/backend validates the user's JWT; URL is not authorization.
5. Never place JWTs, bearer tokens, API keys or secret values in URL query strings, Chat, Planner context, Agent context, Manifest or routine logs.
6. Add tests proving that representative credential patterns never appear in persisted Chat content, generated prompts, result summaries, manifests or logs.

Do not treat `crates/pm-application/src/secret.rs` as a generic user-message sanitizer unless a separate call-path audit proves that it serves that purpose.

**Status: BLOCKED on generic ingress/prompt exclusion and sensitive-page route verification.**

---

## 6. Plan Revision Context Manifest — NOT YET WRITE-COMPATIBLE

### 6.1 Existing strengths

- `plan.task_plan_revision.content` is JSONB.
- Backend `TaskPlanRevisionView.content` is `serde_json::Value`.
- Frontend `TaskPlanRevision.content` is `Record<string, unknown>`, so the read type is not restricted to a fixed TypeScript object shape.
- `content_hash_of()` serializes the entire `serde_json::Value` with `serde_json::to_vec` and computes SHA-256. Therefore a Manifest included in the actual content value would be covered by the content hash.
- Plan Revision content is governed as an immutable revision after submission/approval.
- Task formalization extracts `content.tasks`; the Manifest should remain metadata and must not be materialized as Tasks.

### 6.2 Current incompatibilities

- `PlanTaskDraft` and `DraftPlanRevisionRequest` expose task fields and instructions, not a `context_manifest` field.
- `build_revision_content()` currently returns only `{ "tasks": tasks }`.
- Create and update revision paths rebuild content through that helper and calculate the hash from the rebuilt value. An unknown Manifest field sent in the request would not be preserved by this code path.
- The frontend's broad `Record<string, unknown>` read type does not make the backend write path forward-compatible.
- The frontend helper `planTaskDrafts()` reads only `content.tasks`, which is compatible with an additional field, but it does not prove that edit forms or write requests preserve unknown fields.
- The audit has not yet proven that every approval, diff, revision-edit and materialization path preserves the optional field end-to-end.

### 6.3 Recommendation

Before adopting JSONB Manifest persistence:

1. Define a typed optional Manifest DTO and explicitly preserve it in create/update revision paths.
2. Keep `tasks[]` validation and materialization behavior unchanged; reject or ignore Manifest fields in Task materialization by construction.
3. Verify `content_hash_of()` includes the complete normalized content, including Manifest.
4. Verify revision immutability triggers protect both `content` and `content_hash`.
5. Verify draft edit behavior: regenerate Manifest or mark it stale; never retain a Manifest that claims to describe a different task body.
6. Test frontend edit/read/write round trips, diff, approval and formalization.
7. Test old revisions without Manifest.
8. Only then decide whether JSONB is the correct persistence location.

**Status: JSONB is a viable candidate, but current API write-through is not compatible. No new table is justified by this audit.**

---

## 7. Current Context Projection Reuse

| Existing component | Reusable capability | Gap for PDO |
|---|---|---|
| Project Conversation Context | Project profile, project records, repository facts, attached object context | No unified Product-wide PC/KB/ProjC evidence assembly |
| Discovery Interview Context | Structured project cognition, KB digest, Requirements, Tasks, bounded prompt sections, credential-free provider projection | Interview-specific; not a general Planner Context service |
| Task Run Context | Task-scoped knowledge anchors and Discussion Memory injection | Not a project-level Planner context resolver; injection switches default off |
| PC/KB RetrievalPort | Unified PC + KB retrieval, deterministic fallback, evidence and validation | One-Project scope; no ProjC/formal project-object adapters |
| Task Plan Decomposition | Frozen Implementation Baseline + bound Design Revision + scope + acceptance criteria + existing Task summaries | Does not call RetrievalPort or consume unified Cognition / KB context |
| D4/D5 | Formal result submission and validation foundation | Continuous Planner event consumption / replan loop remains a separate integration task |

These existing projections should be composed or adapted where appropriate, not duplicated as a new Memory service.

---

## 8. Findings Register

| ID | Severity | Finding | Consequence | Required next action |
|---|---|---|---|---|
| PDO-03A-01 | P1 / blocker | Product/Link entities and CRUD exist, but no Planner one-hop Product-linked read-scope resolver | Planner cannot read sibling Project content through existing RetrievalPort | Reuse 0038/0047 and Product service; add a trusted read-only scope resolver, no Product schema rebuild |
| PDO-03A-02 | P0 / blocker | Chat/Conversation owner-private read path conflicts with Product-level ordinary-content sharing | Planner cannot read sibling Project conversation content as decided | Align read and evidence-reference paths with Product scope; retain attribution and governance |
| PDO-03A-03 | P0 / security | No general secret exclusion gate found in Chat ingress → persistence → prompt path | Secrets pasted into Chat may persist or reach LLM | Add deterministic ingress and prompt gates; verify sensitive-page JWT route |
| PDO-03A-04 | P1 | RetrievalPort validates a single Project and denies cross-Project traversal | Existing retrieval cannot satisfy Product-wide Planner context | Extend trusted scope validation only after Product resolver exists |
| PDO-03A-05 | P1 | PC-P / full PC-J target semantics not implemented | Do not claim current PC is already the three-domain target model | Keep adapters honest; wait for P4-03 domain decisions/implementation |
| PDO-03A-06 | P1 | ProjC remains Project-scoped | Same-Product technical cognition requires Product resolver/read path | Reuse ProjC service with validated sibling scope |
| PDO-03A-07 | P1 | Plan Revision backend rebuilds content as tasks-only | Manifest would be dropped by create/update APIs | Add typed optional field and round-trip compatibility tests |
| PDO-03A-08 | P1 | Existing context projections are specialized and split across consumers | Planner would otherwise receive incomplete/inconsistent context | Build one application-layer composition service over existing adapters |

---

## 9. Recommended Implementation Sequence

This sequence is intentionally dependency-aware; it does not authorize implementation by itself.

### PDO-03B — Product Scope and Source Read Contracts

- Verify P4-01/P4-02 implementation status and exact migration/route plan.
- Implement or complete the accepted Product–Project runtime association if it is still absent.
- Add a trusted same-Product Project resolver.
- Define read contracts for PC, ProjC, KB, formal project objects and Conversation using that resolver.
- Preserve source Project identity and prevent automatic inclusion of other Products.
- Add cross-Project tests for ordinary content; add negative tests for other Products.

### PDO-03C — Conversation Sharing and Secret Exclusion

- Align Conversation ordinary-content reads with Product scope.
- Update Discussion Memory reference validation so same-Product ordinary evidence can be referenced without a proposer-owner-only restriction.
- Keep knowledge promotion governed; do not auto-promote raw transcript messages.
- Locate the existing dedicated sensitive-page route/contract.
- Implement/test deterministic secret exclusion before persistence and prompt assembly.

### PDO-03D — Evidence Envelope / Context Bundle

- Compose current PC/KB RetrievalPort with ProjC and formal-object adapters.
- Preserve source domain, Product/Project origin, authority owner, native state, revision and provenance.
- Add conflict, gap, degradation and budget-selection reporting.
- Keep retrieval planner LLM optional; trusted code determines scope and authorization.

### PDO-03E — Plan Manifest Compatibility

- Add optional typed Manifest write-through to Task Plan Revision content.
- Test hash, immutable revision, draft editing, diff, approval and Task materialization.
- Keep old revisions compatible and keep Manifest out of materialized Task data.

### PDO-03F — Planner Integration and Result Feedback

- Connect Context Bundle to requirement understanding and continuous Planner.
- Keep current Plan approval and Task Ready human gates.
- Feed Planner from verified D5 outcomes and approved knowledge changes only.
- Replan only affected work; unrelated Tasks continue.

---

## 10. Required Acceptance Tests

1. A Project can resolve its Product and active sibling Projects through the authoritative Product association service.
2. A user working in Project A can read ordinary Project B content when A and B belong to the same Product, without requiring membership in B.
3. The same request cannot read Project C when C belongs to another Product unless an explicit cross-Product reference is provided.
4. Evidence from Project B retains Project B as its source; it is not silently rewritten as Project A cognition.
5. PC-J, ProjC and KB remain distinct source domains and preserve their native governance state.
6. Same-Product ordinary Conversation content is readable according to Product scope; message author attribution remains intact.
7. Raw Conversation messages do not automatically become published PC / ProjC / KB knowledge.
8. Representative passwords, API keys, bearer tokens and private-key material are excluded before persistence and before prompt assembly; no echo in response, Manifest or logs.
9. Sensitive-page navigation contains no JWT or secret; target service independently validates the JWT.
10. RetrievalPort cannot broaden scope based on an LLM-generated plan; only trusted Product scope resolution can authorize sibling Project reads.
11. Context Manifest survives backend create → read → edit → read → submit → approve → materialize round trips.
12. Manifest content is included in the revision hash and protected by revision immutability.
13. Old Task Plan Revisions without Manifest remain readable, approvable and materializable.
14. A missing PC-P endpoint or incomplete PC-J model is reported as unavailable/design-only, not fabricated as an empty successful retrieval.

---

## 11. Final Conclusion

PDO-03 should proceed, but **not directly to Planner integration**.

The critical prerequisite is a real Product-level scope resolver based on the already accepted P4-01/P4-02 Product model. The current retrieval, PC and ProjC implementations are Project-scoped. Conversation reads additionally enforce principal ownership, and the generic Chat secret-exclusion requirement is not demonstrated by existing provider-credential-free context projections.

Plan Revision JSONB remains the preferred Manifest candidate, but current backend create/update APIs reconstruct a tasks-only object and would drop the Manifest. The content hash itself is suitable because it covers the complete serialized JSON value once the field is actually preserved.

Recommended next step: PDO-03B should implement the read-only Planner Product-scope resolver over the existing Product Link model and define source-read contracts. PDO-03C should align project Conversation evidence reads and implement generic secret exclusion. The existing public Project visibility helper must not be widened blindly because it is also used by write/operation handlers. Only after these blockers are resolved should the Evidence Bundle be wired into the Planner.

This audit is read-only. It does not alter the accepted P4-01/P4-02 decisions, authorize schema/runtime changes, or approve PR #23 for merge.
