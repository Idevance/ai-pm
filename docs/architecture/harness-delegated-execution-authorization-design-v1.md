# Harness Delegated Execution Authorization & Bootstrap Reference — AI-PM Design Audit

- Date: 2026-12-15
- Status: **Proposed design / owner review required / not approved for implementation**
- Review scope: AI-PM-owned Task bootstrap-reference resolution, per-execution Harness authorization, Runner-bound ticket redemption, and MCP enforcement.
- Prior related discovery: DEV-GOAL-001 D-06 / AOR-07 (PR #29, closed unmerged); current master evidence is freshly rechecked here.
- Authorization: project owner authorized the AI-PM-side authorization/reference API design audit on 2026-12-15.
- Explicit exclusions: no code, migration, API/schema, credential, deployment, production or runtime changes are authorized by this document.
- Central protocols: `IVP-RUNNER-HARNESS-BOOTSTRAP-001`, `IVP-MCP-AGENT-001`, `IVP-SEM-RUNNER-DATA-001`; related amendment proposal in `Idevance/dev-ai-om/protocol/IVP-RUNNER-HARNESS-DELEGATED-BOOTSTRAP-AMENDMENT-PROPOSAL-2026-12-15.md`.

## 1. Executive conclusion

AI-PM is the correct authority to issue and resolve a Task bootstrap reference and to issue/enforce a per-execution Harness grant. The current AI-PM implementation does not yet provide either capability.

This audit also reconciles the earlier AOR-07 / D-06 finding recorded in the 2026-12-06 [DEV-GOAL-001 current-state discovery report](../dev/reports/DEV-GOAL-001-current-state-discovery-2026-12-06.md). That earlier evidence originated in PR #29, which is now **closed without merge**; its branch-only content is not treated as current master authority. The present report independently rechecks the current AI-PM source and refines the earlier finding with concrete current code/schema boundaries and the exact AI-PM integration gaps.

The existing mechanisms are useful building blocks but are not substitutes:

1. `GET /v1/pm/tasks/{task_id}` is an ordinary authenticated business read endpoint returning a full Task detail model. It does not redeem an opaque reference or validate an execution-scoped Harness grant.
2. The existing `cpk_` Client Credential authenticates a registered device and maps it to the device owner's existing human principal. It is not an independent Harness executor identity or a per-execution grant.
3. `delivery.task_run_execution_authorization` is ACP-07 human Deadline re-authorization. It has different semantics, is explicitly human-authorized, and must not be reused as the Harness grant.
4. Current SEM dispatch code embeds Task title/description in `prompt.body` and places `task_id` in `correlation_id`. This is incompatible with the approved execution boundary and must be replaced through coordinated provider-owned protocol changes.
5. AI-PM currently has no verified Runner public-key enrollment / SEM Runner-ID binding contract in `devenv.device`; the existing device credential is a shared-secret Client credential.

**Recommended direction:** introduce a separate AI-PM-owned bootstrap-reference record and a separate per-execution Harness grant/ticket lifecycle. Preserve human JWT and CPK behavior as separate caller classes. Keep authorization-generation, Run lease-generation and SEM binding-epoch as distinct fencing dimensions.

No implementation should begin until the owner decisions in §9 are closed and the central/provider-owned protocols are ratified.

## 2. Audited current-state facts

### 2.1 SEM dispatch currently leaks business Task content into the infrastructure prompt

In `crates/pm-application/src/run_dispatch/sem_dispatch.rs`:

- `prepare_and_submit` reads Task `title` and `description`;
- it builds `prompt_body` as `# {title}\n{description}`;
- it submits `SemExecutionRequest { execution_id: run_id, prompt_body, correlation_id: Some(task_id), ... }`;
- the file comment defines SEM execution ID as the `task_run` primary key.

In `crates/pm-application/src/sem_execution.rs`, the request DTO has `execution_id`, `request_id`, `prompt_content_type`, `prompt_body`, Harness profile, Runner requirements, supervision mode and optional `correlation_id`. It has no dedicated `bootstrap_reference`, bootstrap-ticket or Harness-grant field.

In `crates/pm-infrastructure/src/sem_sdk_adapter.rs`, these fields are mapped directly into the SEM protocol `Prompt { content_type, body }` and `correlation_id`. The adapter does not resolve or transform business Task data.

**Implication:** the correction belongs at the AI-PM dispatch source and in the coordinated SEM protocol/SDK schemas. Do not reinterpret `prompt.body` or `correlation_id` as a hidden selector. The new bootstrap reference must be a dedicated opaque field; the Runner-facing prompt body must contain no Task title, description, body, acceptance criteria or business context.

### 2.2 Existing Task REST and MCP reads are human/project-scoped

- `apps/pm-api/src/pm_tasks.rs::task_detail` calls `require_task_project(..., &caller)` and then `task_read::task_detail`; it returns the full Task read model.
- Existing MCP `pm_get_task_context` is a different, narrower helper with `project_id + task_ref` input. The MCP caller path uses `HumanActor` and project membership.
- `crates/pm-mcp/src/caller.rs::caller_from_ctx` requires a `HumanActor` extension and optionally reads `DeviceClaim` / `ClientChannel`. It has no Harness executor context.
- `crates/pm-application/src/caller.rs` explicitly defines authorization as always being the human principal; `DeviceClaim` is attribution only and must not change authorization.

**Implication:** do not implement Harness retrieval by calling the existing Task REST endpoint with a raw Task ID, by fabricating a `HumanActor`, or by making the Harness a project member. Add a dedicated MCP authorization context and a dedicated Task-read application operation for the Harness caller class.

### 2.3 CPK is a device credential that inherits its owner's principal

In `crates/pm-application/src/device_credential.rs` and `apps/pm-api/src/auth.rs`:

- `cpk_` credentials are 256-bit random shared secrets; only their SHA-256 hash is stored.
- Every request resolves the credential against the device row and checks active status, tenant consistency, owner principal active state and revocation state.
- The resolved credential returns `device_id`, `tenant_id`, `owner_principal_id` and device permissions.
- The auth middleware constructs an `AuthedPrincipal` whose `principal_id` is the device owner's human principal, and also injects `HumanActor`, `ClientChannel` and `DeviceClaim`.
- CPK is accepted only on `/mcp`; a failed CPK parse does not fall back to the human JWT path.
- The audited `devenv.device` columns include `owner_principal_id`, `is_runner`, `credential_key_hash`, `granted_permissions`, status and device metadata. They do not include a Runner public key, key thumbprint, SEM Runner ID or Harness executor identity.

**Implication:** CPK must remain the existing device/client credential channel. It must not be relabelled as the Harness grant, and an owner-granted CPK must not let an unattended Harness inherit the owner's business authority. A separate non-human executor identity and Runner key enrollment/binding are required.

### 2.4 Existing ACP-07 authorization is not a reusable grant

`delivery.task_run_execution_authorization` is the ACP-07 Deadline re-authorization table:

- it stores `authorized_by`, `reason`, `new_deadline_at`, `expires_at` and `revoked_at`;
- it authorizes recovery/continuation after a Run deadline has elapsed;
- its service functions require a TrustedHuman / interactive caller channel before any write;
- its consumers are deadline/reacquire and continuation checks.

The table has no Harness executor, Runner key, SEM binding epoch, operation allow-list, bootstrap reference, ticket redemption or grant-generation semantics.

**Implication:** do not add Harness token fields to this table or reinterpret an ACP-07 row as an execution grant. Create a separate authorization aggregate.

### 2.5 Current Run and identity dimensions

The audited `delivery.task_run` schema contains:

- `id` (current SEM `execution_id` is this Run ID);
- `task_id`, `project_id`, `tenant_id`;
- `attempt_no`;
- `lease_generation`, `lease_client_id`, `lease_token_hash`, lease timestamps;
- `executor_kind`, `executor_id`, `executor_session`.

The current SEM protocol/snapshot has its own `runner_id` and `binding_epoch`. These are infrastructure identity/fencing facts and are not interchangeable with the Platform Run's lease generation.

**Implication:** the grant must bind the exact Run attempt and SEM Runner/binding epoch. Introduce a distinct authorization generation (or another explicit revocation/version mechanism); do not silently overload `lease_generation` or `binding_epoch`. Important nuance: current SEM dispatch is Platform-owned and uses `execution_id = run_id`; it does not itself claim a legacy Runner lease. Therefore `lease_generation` must not be assumed to be the SEM execution fence or made a mandatory Harness-grant claim unless the final AI-PM/SEM execution contract explicitly retains a lease-bound step. The grant's mandatory identity tuple is Run/attempt/execution + authorization_generation + SEM binding_epoch.

### 2.6 Machine/service token paths are deliberately restricted

- `resolve_principal` rejects LMMS service tokens on business endpoints.
- Existing execution authorization tests assert that api_key, service, unknown-purpose and legacy-unknown channels cannot perform protected human authorization operations.
- Current MCP permission enforcement is designed around human JWT and CPK Client Credential paths. PR #48 is an open Draft that further tightens tool classification; it is not merged and is not modified by this audit.

**Implication:** introduce a third explicit caller class for unattended Harness execution. Do not weaken the human-only gates, do not turn generic service tokens into business principals, and do not change the existing human/CPK behavior as a side effect.

## 3. Proposed AI-PM-owned model

The following is a candidate logical model, not a final physical schema.

### 3.1 Bootstrap Reference

A dedicated `bootstrap_reference` is an opaque selector for exactly one authorized execution attempt.

AI-PM owns the server-side mapping:

- `tenant_id`
- `project_id`
- `task_id`
- `run_id`
- `attempt_no`
- `execution_id` (currently equal to `run_id`; keep both terms explicit at the protocol boundary)
- `authorization_generation`
- `created_at`, `expires_at`, `revoked_at`
- reference status and issuance/idempotency metadata

Properties:

- Generate at least 256 bits of cryptographically secure randomness.
- It is a selector, not a bearer credential and not authorization.
- SEM stores/transports it only as uninterpreted opaque data; it never resolves, decodes or logs it.
- Runner forwards it unchanged into the fixed Bootstrap Prompt.
- Harness supplies it to MCP; AI-PM resolves it only after validating the separate Harness grant.
- Reference A with Grant B, wrong tenant/project/Task/Run/attempt/execution/generation, expired or revoked reference all fail closed.
- Repeated reads may use the same reference while its matching grant remains valid; it is not a one-time credential.

**At-rest delivery concern:** dispatch retries must resend the same reference under the same `request_id`. A hash alone is insufficient if AI-PM must reconstruct the original opaque value for retry. Choose and document one protected strategy: authenticated encryption at rest with key versioning, or a deterministic keyed derivation with a stored nonce/key version. Never log the raw value.

### 3.2 Runner identity and enrollment

AI-PM must independently trust the Runner proof used for ticket redemption.

Candidate mapping:

- SEM `runner_id`;
- AI-PM registered `devenv.device.id` (or a dedicated Runner identity record);
- enrolled Runner public key / thumbprint and key version;
- status, revocation and rotation metadata;
- tenant/ownership and allowed execution binding policy.

The current `devenv.device` row and CPK credential do not provide this key-enrollment contract. The provider owners must define who enrolls the key, how SEM Runner ID is mapped to the AI-PM device, how replacement/revocation is propagated, and how initial trust is established without circularly trusting a key supplied only by SEM.

Do not assume `runner_id == device_id`; no such mapping was established in the audited code.

### 3.3 Bootstrap Ticket

A one-time, short-lived `bootstrap_ticket` is an infrastructure redemption proof, distinct from both the bootstrap reference and the resulting Harness grant.

It must bind:

- execution_id / run_id / attempt_no;
- authorization_generation;
- SEM runner_id and binding_epoch;
- AI-PM device/Runner identity and enrolled key thumbprint;
- intended Harness executor identity;
- expiry, unique ticket ID and one-time redemption state.

Ticket redemption must require proof of possession of the enrolled Runner private key over an authenticated channel. Ticket replay, wrong Runner, wrong binding epoch, wrong execution or stale authorization generation must fail closed.

SEM may relay the ticket only as opaque secret material to the exact bound Runner. SEM must not redeem it, use it as business authorization, persist plaintext or log it.

### 3.4 Delegated Execution Grant

AI-PM issues a separate short-lived grant to a non-human Harness executor after successful Runner-bound ticket redemption.

Required logical claims/record fields:

- issuer and audience (AI-PM business/MCP authorization);
- tenant_id, project_id, task_id, run_id, attempt_no, execution_id;
- authorization_generation;
- SEM binding_epoch;
- current `lease_generation` only if the ratified execution path explicitly uses a Platform lease for this Harness execution (not assumed by the current SEM dispatch code);
- Harness executor identity;
- Runner identity, enrolled key thumbprint and SEM binding_epoch;
- explicit operation allow-list;
- issued_at, not_before, expires_at, unique grant ID;
- revocation/status and audit attribution to the delegating actor.

The grant must not impersonate the human delegating actor. Token format (opaque random secret vs signed token with revocation lookup), key custody, rotation and validation cache policy remain open AI-PM security decisions. In either case AI-PM must be able to revoke promptly and check current authorization state on every business call.

Candidate initial operation allow-list:

- `task.read`: read the exact assigned Task and explicitly authorized context;
- `run_context.read`: read context for the exact Run attempt;
- `progress.report`: report progress for the exact Run attempt;
- `result.submit`: submit result/evidence for the exact Run attempt.

Explicitly excluded:

- cross-Task/project discovery or list operations;
- arbitrary Task/Run selection or claim/reclaim;
- status transitions or Task completion;
- human approval, confirmation, veto or acceptance;
- project/team administration and membership changes;
- broad unrestricted MCP tools or general user/device permissions.

Capability names must map to concrete MCP tools and application operations before implementation. The allow-list is a proposal, not permission to add or broaden tools.

## 4. Proposed API and request flow

The following API shapes are conceptual. Paths, methods, DTOs and schemas require owner approval and central protocol updates.

### 4.1 Dispatch preparation

Within the existing Platform-owned Run dispatch transaction:

1. Revalidate Task/Run dispatchability using the current lock/guard path.
2. Resolve the exact `task_run` attempt and current `lease_generation` policy.
3. Create or load the idempotent bootstrap-reference record for this Run attempt.
4. Persist the SEM `request_id` and reference issuance state atomically.
5. Submit the SEM execution using the dedicated opaque reference field, not Task prompt text or `correlation_id`.
6. Retry with the same `request_id` and same reference.

Current `sem_dispatch.rs` builds business prompt text before submission. The future dispatch path must instead send only a fixed Runner/Harness bootstrap instruction plus the opaque reference in its dedicated protocol field. The Harness retrieves Task content directly through MCP.

### 4.2 SEM binding and ticket delivery

After SEM has selected and bound a Runner:

1. AI-PM must receive or securely observe the SEM-signed `runner_id + binding_epoch + execution_id` binding fact.
2. AI-PM independently resolves the Runner ID to its enrolled Runner key; a Runner public key supplied only in the SEM message is not trusted.
3. AI-PM creates a short-lived one-time bootstrap ticket bound to that exact binding.
4. AI-PM delivers the ticket to SEM over a dedicated provider-owned infrastructure API; SEM relays it opaquely to the exact bound Runner.

**Open integration gap:** current `SemExecutionPort` supports submit, read snapshot and release. It has no dedicated binding callback/verified binding event or ticket-delivery method. The current AI-PM sync path polls infrastructure snapshots. The owners must define the authoritative binding-observation and ticket-relay path, including freshness, retries, idempotency and rebind fencing. A stale snapshot must never authorize ticket issuance.

### 4.3 Runner ticket redemption

The Runner-local credential broker:

1. receives the opaque ticket from SEM;
2. proves possession of the enrolled Runner private key;
3. redeems directly with AI-PM over an authenticated channel;
4. receives the short-lived Harness grant;
5. injects the grant only into the Harness MCP connection.

The grant and ticket must not appear in Bootstrap Prompt text, command-line arguments, workspace files, ordinary environment dumps, process listings or ordinary logs. Runner must not fetch Task content or call the Task API directly.

### 4.4 Harness MCP Task retrieval

Proposed Harness tool:

```json
{
  "name": "smark_get_task",
  "arguments": {
    "bootstrap_reference": "<opaque-reference>"
  }
}
```

Authentication is a separate Harness Delegated Execution Grant on the MCP transport. AI-PM must:

1. authenticate and resolve the Harness grant into a typed non-human executor context;
2. validate issuer, audience, expiry, revocation and current authorization_generation;
3. resolve the bootstrap reference;
4. compare the exact tenant/project/task/run/attempt/execution/generation tuple between reference, grant and current database state;
5. validate the Runner/device/key/binding epoch and the freshness of the trusted binding observation;
6. check `task.read` in the allow-list;
7. return only the Task and context authorized for this exact execution.

The existing `GET /v1/pm/tasks/{task_id}` and human-attended MCP path remain separate. No fallback to raw Task ID, `project_id + task_ref`, owner CPK or human JWT is permitted for this Harness path.

### 4.5 Per-call enforcement

MCP Gateway forwards the authenticated Harness grant to AI-PM. Gateway is not the authority and must not mint, widen or reinterpret grants.

Every Harness business operation must be checked against:

- exact Task/Run/attempt/execution;
- current authorization_generation and lease_generation policy;
- current grant status and expiry;
- current Runner binding epoch / freshness;
- Harness executor identity;
- requested capability and operation allow-list.

A missing or stale binding snapshot, authorization-store failure, unknown caller class, invalid tuple or upstream timeout must fail closed. Do not return Task content before all checks complete.

## 5. Fencing dimensions — do not conflate

| Dimension | Owner | Meaning | Use |
|---|---|---|---|
| `attempt_no` | AI-PM Run model | Logical attempt number for a Task | Identifies the Run attempt |
| `run_id` / `execution_id` | AI-PM / SEM contract | Current code uses Run primary key as SEM execution_id | Exact execution identity |
| `lease_generation` | AI-PM | Legacy Platform lease/claim generation on the Run | Validate only if the ratified execution path actually uses a lease; current SEM dispatch does not establish one |
| `authorization_generation` | AI-PM (new proposal) | Delegated authority generation/revocation fence | Invalidate prior grants and references |
| `binding_epoch` | SEM | Runner binding epoch/fencing token | Reject tickets/grants from a stale Runner binding |
| Runner key version | AI-PM enrollment | Cryptographic key rotation/revocation | Verify current Runner proof of possession |

A new attempt, cancellation, explicit revocation, Runner replacement, binding-epoch change or authorization-policy change must invalidate the affected grant before any successor grant becomes active. Do not increment or compare `lease_generation` as a substitute for `authorization_generation`; only bind the lease dimension where a real lease exists in the selected execution path.

The current AI-PM polling snapshot path is not, by itself, proof that binding changes are observed synchronously. The owner-approved protocol must define an authenticated binding event/callback or a bounded-freshness check that fails closed when stale.

## 6. Audit and data protection

Audit attribution must separately record:

- delegating human/authorized actor (who authorized the Run);
- Harness executor identity (who performed the business MCP call);
- Runner/device identity and enrolled key thumbprint;
- Task/Run/attempt/execution and both AI-PM authorization_generation and SEM binding_epoch;
- capability/tool, decision, timestamp and correlation ID.

Do not represent the Harness executor as the delegating human or use the CPK owner's `principal_id` as the Harness actor. Current `AuditActor` and `HumanActor` types are human-centric; a typed non-human executor audit subject and a reviewed audit schema are required.

Never log raw bootstrap_reference, bootstrap_ticket or grant tokens. Keep secret material out of prompts, process arguments, workspace files and generic tracing fields. Define encrypted-at-rest storage/key rotation and retention before implementation.

## 7. Required negative and concurrency conformance tests

1. Bootstrap reference alone cannot retrieve Task.
2. Harness grant alone cannot select a Task without the matching reference.
3. Reference A + Grant B is rejected.
4. Any tenant/project/task/run/attempt/execution mismatch is rejected.
5. Stale authorization_generation or lease_generation is rejected.
6. Stale SEM binding_epoch, wrong Runner ID, wrong device mapping or wrong key proof is rejected.
7. Expired/revoked/replayed bootstrap ticket is rejected; redemption is single-use and idempotently reconciled.
8. Expired/revoked Harness grant is rejected on the next MCP call; no stale cache permits continued access.
9. A Harness grant cannot list/read another Task, claim an unrelated Run, set Task status or invoke human-only decisions.
10. Human JWT, CPK owner credential, LMMS API key/service token and SEM infrastructure credentials cannot be substituted for the Harness grant.
11. CPK continues to map to its owner as today; the new Harness path never creates a HumanActor or inherits the CPK owner principal.
12. Re-dispatch retries reuse the same `request_id` and bootstrap reference; concurrent dispatch cannot create two active grants for one binding.
13. Runner rebind/revocation racing ticket redemption has one linearization point; stale binding cannot win.
14. Authorization revocation racing an MCP call has a defined serialization point; calls after revocation cannot succeed.
15. AI-PM/SEM/MCP timeout, retry, duplicate ticket delivery and ambiguous redemption do not create duplicate grants or widen scope.
16. Raw reference/ticket/grant values are absent from logs, prompts, argv, workspace files and environment dumps.

## 8. Ownership boundaries

| Concern | Authority / owner |
|---|---|
| Task/Run/attempt and business authorization | AI-PM |
| Bootstrap reference issuance, mapping and redemption | AI-PM |
| Harness grant issuance, revocation and per-call enforcement | AI-PM |
| Runner identity and binding_epoch | SEM |
| Runner key enrollment trust and mapping into AI-PM | AI-PM + SEM + Runner (joint contract) |
| Opaque reference/ticket relay to the exact Runner | SEM |
| Runner private-key proof and local secret injection | Runner |
| MCP tool transport and forwarding | MCP Gateway |
| Harness business Task retrieval and execution | Harness |
| Human approvals/confirmation/acceptance | Existing human-only AI-PM channels |

## 9. Owner decisions required before implementation

| ID | Decision | Owners | Status |
|---|---|---|---|
| A1 | Dedicated reference record, entropy, at-rest encryption/derivation, expiry and revocation | AI-PM Security | Open |
| A2 | Whether `execution_id == run_id` remains the permanent contract and how attempt identity is represented | AI-PM + SEM | Open |
| A3 | Separate `authorization_generation` semantics and atomic invalidation rules | AI-PM | Open |
| A4 | Runner identity enrollment, SEM runner_id ↔ AI-PM device mapping, key proof, rotation and revocation | AI-PM + SEM + Runner | Open |
| A5 | Authenticated SEM binding event/snapshot freshness and ticket-relay API | AI-PM + SEM | Open |
| A6 | Ticket format, TTL, one-time redemption, idempotency and credential broker endpoint | AI-PM + Runner + SEM | Open |
| A7 | Grant token format, issuer/audience, key custody, revocation and per-call lookup/cache policy | AI-PM Security | Open |
| A8 | Non-human Harness executor identity and audit attribution model (without HumanActor impersonation) | AI-PM | Open |
| A9 | Exact MCP tool/capability allow-list and Harness-specific caller context | AI-PM + MCP | Open |
| A10 | Task context projection: fields/attachments/knowledge refs allowed for the exact execution | AI-PM + MCP | Open |
| A11 | Versioned changes to `SemExecutionRequest`, SEM wire schema, Runner delivery and MCP schema | AI-PM + SEM + Runner + MCP | Open |
| A12 | Non-production test Task, Runner enrollment, grant and model credential availability | AI-PM + SEM + Runner + MCP | Open |

## 10. Implementation gates and disposition

Implementation remains blocked until:

1. AI-PM owners approve A1–A3, A7–A8 and A10;
2. SEM/Runner owners approve A4–A6 and the binding/ticket relay contract;
3. MCP owners approve A9 and the transport/authentication contract;
4. central Protocol Catalog and provider-owned machine-readable schemas are updated and ratified in coordinated changes;
5. independent security review approves the trust bootstrap, replay/fencing, audit and secret-handling model;
6. non-production end-to-end fixtures and conformance tests are available;
7. a separate explicit implementation authorization is issued.

**Disposition:** AI-PM-side audit completed; proposed design is ready for provider-owner review. RH-01 and RH-05 remain **BLOCKED FOR IMPLEMENTATION**. No code, migration, API schema, credentials, deployment or runtime behavior was changed in this task.
