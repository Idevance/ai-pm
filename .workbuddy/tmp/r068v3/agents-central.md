# AGENTS.md — dev-ai-om repository rules

## 1. Repository purpose and authority

This repository is the single authoritative documentation and project-governance home for Idevance, including AI-PM, SEM, Windows/Linux Runner and MCP. Follow [Documentation Authority and Migration Policy](docs/governance/DOCUMENTATION-AUTHORITY-AND-MIGRATION-POLICY.md) and track source-document disposition in the [Cross-Repository Documentation Migration Register](docs/governance/CROSS-REPOSITORY-DOCUMENTATION-MIGRATION-REGISTER.md).

- Project-level product/system architecture, cross-repository design, Owner decisions, ADRs, requirements, plans, Tasks, protocols, security/governance policies, audits, reviews and durable evidence are authoritative here.
- Implementation repositories retain authority only for facts they directly prove: source code, migrations/schema-as-coded, tests, CI and runtime/host evidence, plus local build/test/operation instructions that do not redefine project-level behavior.
- Legacy project-level documents outside this repository are migration sources, not competing authorities. Until reviewed and migrated, preserve their provenance and status; raise material ambiguity or conflict rather than silently treating a local copy as a new decision.
- A specification describes intended behavior. Current code may be incomplete or different; do not silently weaken the target specification to match code.

## 1.1 Cognition-first context loading

- Before any new feature discovery, analysis, design, planning, implementation dispatch or review, read `docs/cognition/README.md` and `docs/cognition/loading-policy.md`.
- Load the relevant KB, Project Cognition (ProjC) and Product Cognition (PC) context before proposing a solution. Load all three domain indexes; retrieve only the relevant objects/documents for the task.
- **Terminology is strict:** PC = Product Cognition; ProjC = Project Cognition. Never use PC to mean Project Cognition.
- Also load related Requirements, Design Revisions, ADRs, Tasks, risks and open review reports.
- Record exact source revisions/commits actually consulted. If a domain cannot be loaded, disclose the missing context and do not claim a complete analysis.
- Follow `docs/governance/feature-development-workflow.md`. External Agent dispatches must carry the context packet and exact references; a link alone is not evidence of loading.

## 1.2 Design-first development and audit-first review

- This is an Idevance-wide mandatory workflow, not an optional checklist. It applies to work in this repository and to work performed in every Idevance implementation repository, including work delegated to external Agents.
- **Before development or implementation planning:** read the applicable Owner-confirmed architecture baseline, service/domain design baseline, approved detailed design/contract, relevant ADRs/decisions, and the active Task. Read the canonical versions from `Idevance/dev-ai-om` first. A local `AGENTS.md`, README, copied design note or code comment may point to central material but must not override it.
- Identify the exact document revision/commit and status (Approved/Owner-confirmed, Proposed, Draft, Superseded). A candidate or historical document is not an approved requirement. If the applicable design is missing, contradictory, stale or still open on a decision required by the work, stop at analysis/design and surface the gap; do not invent behavior or begin implementation against assumptions.
- **Before any review or audit:** read the relevant prior audit reports and source-evidence reports first, including their exact source commit, scope, findings, limitations and unresolved items. Then read the governing design documents, the exact review target, prior review requests/results and the current implementation evidence. Do not review a candidate or code change in isolation from the audit trail.
- For implementation reviews, inspect the exact code/test commit under review and reconcile it against both the central design and prior audit findings. For design reviews, read the audits that establish the current-state facts and constraints; if no relevant audit exists, explicitly record that absence and perform or request the necessary bounded discovery before reaching a verdict.
- Record in the Task/PR/review report the exact central design documents, audit reports, source commits and review artifacts actually read. A link in a prompt or repository instruction is not evidence that its content was loaded.
- If a required design or audit source cannot be accessed, disclose the missing source and its impact. Do not claim a complete review or pass a requirement whose evidence was not checked.
- **Authority precedence:** `Idevance/dev-ai-om` is the sole project-level authority for architecture, Owner decisions, cross-repository contracts, protocols, governance, design baselines and audit/review records. Local repository instructions govern only local execution/build/test mechanics and repository-proven facts; when they conflict with central project-level material, the central material prevails. Local repositories should link to this rule rather than copy or redefine it.

## 1.2 Mainline-only repository workflow

- This repository is maintained directly on its default branch, `main`.
- Do not create feature branches, task branches, release branches or pull requests in this repository.
- Make documentation/governance changes as small, sequential commits directly to `main`; inspect the current mainline content and latest commit before every write.
- Do not batch parallel writes to the same file. After each commit, verify the resulting mainline content and continue from the new HEAD.
- This rule applies only to `dev-ai-om`; implementation repositories retain their own approved source-control workflows.
- Mainline-only does not weaken approval gates: a commit or merged document does not itself approve a proposal, activate a Task, authorize implementation, or grant permission for destructive/irreversible actions.

## 1.3 Cross-repository protocol first

- The canonical Idevance communication protocol registry is `/protocol/` in this repository. Start at `protocol/README.md`, then consult `protocol/catalog/README.md` and the exact Protocol ID specification.
- Before designing, implementing, changing, testing or reviewing any communication that crosses an independently maintained repository, service, process, agent, Runner, MCP server or independently deployed program, read the relevant protocol specification and record its Protocol ID and version in the Task/PR/change description.
- This rule covers HTTP/REST, RPC, events/message buses, webhooks, MCP/tool calls, streaming, CLI/process invocation, file/artifact handoff and agent-to-agent/task handoff. Do not treat a transport as "internal" merely because both programs belong to Idevance.
- If the required protocol does not exist, add a Draft specification from `protocol/PROTOCOL-TEMPLATE.md` and register it in `protocol/catalog/README.md` before implementing the integration. Mark unknown fields and behavior TBD; do not guess wire semantics or implement against an undocumented contract.
- Every protocol specification must follow `protocol/PROTOCOL-AUTHORING-STANDARD.md` and be detailed enough for independent provider and consumer implementations, including schemas, identity/authority, errors, timeouts, retries, idempotency, ordering/state transitions, version compatibility, examples and conformance tests as applicable.
- Any externally observable contract change must update the canonical protocol specification in the same change set, update the catalog if needed, and identify affected consumers, compatibility impact, rollout and rollback.
- Each independent implementation repository must maintain a root `AGENTS.md` and README link to the central registry, identify the Protocol IDs it provides/consumes, and link local machine-readable schemas and generated clients to the canonical behavioral specification.
- The provider owns the semantics of its API/resource/event. Consumers must not silently redefine them. Cross-domain relationship confirmation authority remains with the explicitly designated relationship owner.
- A protocol's presence in the registry does not mean it is Approved or Active. Respect its explicit status; Draft/Proposed/TBD is not implementation authorization.

## 2. Product and execution boundary

Mandatory detailed rule: [Execution Boundary — SEM, Runner, Harness and MCP](docs/cognition/EXECUTION-BOUNDARY-SEM-RUNNER-HARNESS-MCP.md). The taskId-only bootstrap and Runner-does-not-execute rules below are not optional implementation preferences.

AI-PM is a project-management, coordination and work-orchestration platform. It is not a replacement coding Agent or execution Harness.

- AI-PM manages Goals, context, requirements, task planning, dependencies, risks, authorization, scheduling, delivery integration, review and acceptance.
- Professional engineering execution is delegated to mature external Agent tools through approved Runner/MCP integration.
- **Hard execution boundary: Runner only starts and supervises the selected Harness; it is not the Task-content delivery channel and is not the execution agent.** Runner MUST NOT inject, forward, interpret, summarize, transform or repeatedly relay the business Task/prompt as the primary execution input. Its handoff is limited to the selected Harness identity/profile, `taskId`, and the minimum non-secret bootstrap/launch metadata explicitly defined by an approved protocol.
- **After launch, the Harness takes over.** The Harness MUST use `idevance-mcp` to retrieve the Task and authorized context by `taskId`, perform the work through MCP capabilities, and submit progress/results through MCP. Runner MUST NOT participate in Task retrieval, planning, reasoning, tool orchestration, business retries, or result submission; it only supervises the local process and reports infrastructure/process facts.
- The first target Harness is **OpenCode**, with both CLI and desktop forms considered. Do not hardwire OpenCode-specific business semantics into Runner; implement a replaceable Harness launch/profile adapter. The exact bootstrap invocation and `taskId` wire field must be specified in the relevant protocol before implementation.
- Agent Role is a responsibility contract, not proof of an internal Agent service or execution engine.
- The canonical role taxonomy and role names are maintained in `docs/dev/agents/role-catalog.md`. This repository-level policy defines cross-role boundaries; it is not a second role catalog. When older source documents use different role labels, use the role catalog as the canonical operational naming and preserve the source label only as provenance.
- Task types describe work and deliverables; they do not define internal Agent species.

## 3. Human authority and approval

Human owners define Goals and authorization, provide required professional judgment, approve high-impact or irreversible actions and formal architecture/security changes, and perform final acceptance.

- Confidence, model output, repeated statements or task completion claims never create authority.
- Do not expand Goal scope, grant permissions, make external commitments, perform destructive operations, release or accept final delivery without explicit authorization.
- Agent submissions are candidate results/evidence, not automatically authoritative knowledge, decisions or accepted deliverables.

## 4. Document lifecycle and status

- Preserve each document's explicit status: Draft, Proposed, Approved, Active, Completed, Superseded or equivalent.
- A file existing or being merged does not itself mean its contents are approved.
- Distinguish facts, assumptions, proposals, decisions, unknowns and reported-but-unverified claims.
- Record source baseline, owner, date, scope, dependencies and evidence for material decisions and reports.
- Formal product/architecture decisions and their lifecycle are governed centrally in this repository. Local implementation repositories may contribute evidence and proposals but must not create competing project-level authority.

## 5. Task and change discipline

Every executable Task must define objective, scope/non-goals, inputs, constraints, deliverables, acceptance criteria, dependencies, risks, authorization source, allowed tools/actions and evidence requirements.

- Split work only when steps are independently dispatchable, owned, accepted or have their own lifecycle.
- Parallel work requires explicit write boundaries, integration ownership and independent validation where appropriate.
- Never treat a discovery/design task as implementation authorization.
- Preserve stable Goal, Requirement, Work Item and Task identifiers.

## 6. Task result and evidence archive (dev-ai-om only)

- Task execution reports, independent reviews/audits, test reports and durable evidence intended for long-term project records belong under the repository-root `result/<TASK-ID>/` directory (for example, `result/DEV-TASK-030/`).
- Keep Task contracts and governance/status records under `docs/dev/tasks/`; do not move Task definitions into `result/`. Task files should contain concise conclusions and relative links to detailed results, not duplicate long reports.
- Each populated Task result directory must include a `README.md` index describing each artifact, its purpose, creation date, source repository/branch/commit or other provenance, verification status and relevant links. Preserve exact source SHAs for reports tied to code.
- Executors may generate and submit result artifacts. They may write to `result/<TASK-ID>/` in this repository only when the Task handoff explicitly authorizes that exact path and operation. Such permission does not authorize changes to Task definitions, status registers, governance documents or unrelated result directories.
- Without explicit result-directory write authorization, the Project Control Session / designated documentation maintainer reviews and archives submitted artifacts to `result/<TASK-ID>/` through the approved mainline-only workflow.
- Never commit secrets, credentials, personal data, unredacted sensitive logs, caches, build output or unrelated temporary files. Large logs/binary artifacts may remain in approved durable external storage; record the exact link, provenance and checksum in the result index.
- This convention applies only to `Idevance/dev-ai-om`; it does not impose a result-directory layout on implementation repositories.

## 6. Cross-repository references

- Prefer permanent links to exact commits, PRs, reviews and workflow runs for evidence.
- For implementation references that intentionally track the current default branch, use canonical GitHub links and label them as moving references.
- When source material is migrated, repair links and update indexes; do not leave broken relative paths to files that remain in another repository.
- Do not duplicate source code or large logs merely to make a reference local.

## 7. Current execution reality

The full AI-PM management runtime is not assumed to be implemented. Where workflows are simulated with Markdown, Git, external Agent tools, MCP and human authorization, describe them as simulated/manual processes. Never present a target design as an available runtime capability.
