# PDO-03C Conversation Sharing & Secret Exclusion — Initial Code Audit

Date: 2026-12-03  
Repository: `luqizheng/ai-pm`  
Audit base: `feat/pdo-03b-product-planner-read-scope` at `9d550dbdcc04d84a817dc74048a43098d78aa31e`  
Audit branch: `feat/pdo-03c-conversation-secret-gate`

## 1. Scope and method

Read-only source inspection of the existing Conversation storage, send/router, REST, reply-worker, and Discussion Memory paths. No runtime, schema, migration, or permission behavior was changed in this audit commit.

Inspected:
- `crates/pm-application/src/ai_conversations.rs`
- `crates/pm-application/src/conversation_router.rs`
- `crates/pm-application/src/discussion_memory.rs`
- `crates/pm-ai/src/conversation_reply.rs`
- `apps/pm-api/src/ai_conversations.rs`

## 2. Confirmed current-state findings

### C3C-A01 — Conversation storage is principal-private

- `list_conversations` filters by `tenant_id + project_id + principal_id`.
- `append_message` locks the conversation row with the same four-part predicate before inserting.
- `list_messages` performs the same owner predicate before reading message rows.
- `fetch_conversation` is also owner-bound.
- REST handlers call `require_project_visible`, then pass the authenticated principal to those owner-bound application functions.

Conclusion: current behavior is stricter than the confirmed product rule. Ordinary conversation content is not yet shared across Projects in the same Product, or even across principals in the same Project.

### C3C-A02 — Send path has an early validation point, but no Secret Gate

- REST `append_message_handler` forwards the raw body content to `conversation_router::send_message`.
- `send_message` calls `validate_content` before opening its routing transaction.
- It then calls `decide`; when router mode is enabled and local intent keywords match, `decide` can call `classifier.classify(project_id, &request.content)`.
- Only after routing does the transaction persist the user message in the selected destination.

Conclusion: the first mandatory Secret Gate belongs immediately after ordinary content/type validation and before `decide` / classifier invocation. It must also be enforced at lower-level persistence entry points so internal callers cannot bypass it.

### C3C-A03 — Reply worker currently trusts stored history

- `conversation_reply::load_history` selects recent user/assistant content directly from `ai.conversation_message`.
- `build_messages` appends that history to the model messages without secret filtering.
- The worker's pending scan also reads conversation metadata, but the prompt exposure path is specifically `load_history -> build_messages -> model.complete`.

Conclusion: a second, mandatory Secret Gate is required when history is loaded or immediately before prompt construction. Historical rows must be filtered even after ingress protection ships.

### C3C-A04 — Discussion Memory requires proposer ownership

- `discussion_memory::resolve_refs` validates a `conversation_message` by joining message to conversation and requiring matching tenant, project, and `c.principal_id = proposer_principal_id`.
- The existing evidence envelope does not yet preserve an explicit cross-Project author/source-project projection for this case.

Conclusion: the evidence resolver must adopt the same trusted one-hop active Product scope as PDO-03B, while preserving source Project, source message ID, original author, and evidence role. This is read eligibility only; it must not create cross-Project write authority.

### C3C-A05 — Existing generic content validation is not a credential detector

- `validate_content` enforces message/content shape and size.
- The inspected Conversation code contains no demonstrated generic secret-pattern detector or reusable secret-exclusion service.
- Existing provider credential encryption or repository credential services are separate credential-management paths and must not be treated as a Chat ingress/prompt filter.

Conclusion: implement one reusable application-layer Secret Exclusion component and call it from all relevant ingress, persistence, history, and read projections.

## 3. Required target behavior

1. Ordinary Conversation content is readable across Projects connected by the same active Product Link, using the PDO-03B resolver's trusted one-hop, tenant-bound, non-transitive scope.
2. Anchor Project remains included. A sibling's other Product Links must never expand the scope. Other Products remain excluded.
3. Preserve conversation owner/author and source Project provenance in every shared projection.
4. Sharing is read-only. Do not widen message append, conversation mutation, handoff, handoff undo, interaction submission, discovery writes, or other write paths.
5. Secret Gate runs before persistence and before any classifier/model call. Historical messages are filtered again before prompt construction and REST output.
6. Rejected ingress must not persist content, invoke the classifier, or emit the secret in logs/errors/model-call records.
7. High-confidence detections must cover PEM private keys, Bearer credentials, JWTs, common API/access tokens, common GitHub/Slack/cloud credentials, explicit password/secret/api_key assignments, and credential-bearing connection strings. Avoid treating ordinary UUIDs, business prose, and normal source code as secrets without strong contextual evidence.
8. Discussion Memory may cite same-Product ordinary Conversation messages, retaining author and source Project; other-Product and out-of-scope references remain rejected. This does not auto-publish KB, PC-P, PC-J, or ProjC content.
9. Sensitive configuration remains on a dedicated page/service. Chat may provide a navigation URL only. The URL is not authorization; target page/backend validates JWT independently. JWT and secret values must not enter Chat, prompts, Planner context, or routine logs.

## 4. Security-critical implementation order

1. Build a reusable, deterministic Secret Exclusion API with safe classifications and redaction/deny outcomes; never include matched secret substrings in diagnostics.
2. Enforce it at `send_message` before `decide` and classifier calls.
3. Enforce it again at every lower-level user-message persistence entry point, including direct `append_message` callers and any transactional insert helper reachable by external application code.
4. Apply the same filter to legacy stored history before `build_messages`; use a safe placeholder or exclude the entire contaminated message.
5. Apply safe projection/redaction to REST message reads, including legacy rows.
6. Add same-Product read scope through the PDO-03B resolver for conversation listing and message reading only; keep write APIs owner-bound unless an explicit product decision later says otherwise.
7. Update Discussion Memory reference validation with source provenance and same-Product read eligibility.
8. Audit the existing sensitive-configuration UI/routes and report exact existing URL(s) only when source-verified. If none exists, record the gap; do not invent a URL or build a new credential-management subsystem as part of this task.

## 5. Tests required before implementation can be accepted

### Product-scope and read-only boundary
- Same-Product active sibling Project can list/read ordinary conversations.
- Other Product, withdrawn link, deleted/suspended link, cross-tenant forged link, and transitive sibling-Product paths are rejected.
- Source Project, conversation owner, message author, and message ID remain stable in returned views.
- Sibling users cannot append, handoff, undo, submit interaction, or mutate another user's conversation merely because read scope is shared.
- Link withdrawal takes effect immediately for subsequent reads.
- Anchor Project access still requires the normal authenticated project-entry check.

### Secret ingress and egress
- Canary private key, Bearer token, JWT, API token, password assignment, and credential-bearing DSN are rejected before DB write and before classifier invocation.
- Spy classifier proves zero invocations on rejected content.
- Canary value absent from database, REST response, logs, errors, model-call records, and generated prompt.
- Direct application persistence entry points cannot bypass the gate.
- Legacy contaminated history is masked/excluded before prompt assembly and REST response.
- Ordinary UUIDs, prose, and normal code fixtures do not trigger high-confidence rejection.

### Discussion Memory
- Same-Product ordinary message reference succeeds.
- Source Project, message ID, author, and evidence role are retained.
- Other Product and non-transitive scope references fail.
- Existing proposer ownership is not accidentally converted into a write grant.
- No automatic KB/Cognition publication occurs.

## 6. Explicit non-goals

- No new Memory subsystem or shared Cognition schema.
- No changes to PC-P / PC-J / ProjC domain authority or lifecycle.
- No generic `require_project_visible` widening.
- No cross-Project write/interaction/handoff permission changes.
- No PDO-03D/03E/03F implementation.
- No new credential-management subsystem or invented sensitive-page URL.
- No database migration unless a concrete, unavoidable storage requirement is demonstrated and separately justified.
- No changes to PDO-03B PR #24, its branch, commits, state, or review records.

## 7. Audit status

This is an initial source-traced audit, not an implementation-complete report. The principal-private read predicates, pre-classifier routing position, raw history-to-prompt path, and Discussion Memory owner check are directly confirmed in source.

The existing sensitive-page route inventory and all lower-level direct message insertion call sites still require a complete repository-wide search before implementation. No claim is made that those inventories are complete.

PDO-03C remains Draft and must receive independent security review before any production Planner/Agent full-context use.
