# DEV-GOAL-001 — 当前状态与差距调查（初步报告）

- Task: [DEV-TASK-001](../tasks/DEV-TASK-001-current-state-discovery.md)
- Status: **In progress — initial repository / PR / CI discovery**
- Observed: 2026-12-06
- Repository: `luqizheng/ai-pm`
- Default branch: `master`
- Master baseline observed: `07f8197bbd47608716669591f9dc2c56bd635efd`
- Scope of this report: GitHub metadata, selected repository documents, selected PR descriptions and selected workflow/status results. This is not a fresh-clone code audit, full CI audit, security certification or live deployment audit.

## 1. Executive assessment

AI-PM has substantial existing product, architecture and implementation foundations, but the current development state is distributed across many unmerged Draft PRs and cross-repository work. The immediate risk is not simply a lack of implementation; it is **integration and authority ambiguity**: competing changes, incomplete CI evidence, architecture proposals that are not yet approved, and a gap between the documented execution target and proven end-to-end operation.

**Recommendation:** do not start broad feature implementation yet. First reconcile the active PR graph and verify the critical end-to-end execution and authorization paths. Continue discovery in bounded slices, then propose a small number of outcome-oriented Milestones and Requirements.

## 2. Evidence rules

This report uses four evidence classes:

- **Master fact** — observed directly in files or code on the current master baseline.
- **PR proposal / branch evidence** — content exists only in an unmerged PR branch; it is not master authority.
- **Reported validation** — a PR description reports local tests or audits; not equivalent to independently observed CI or runtime evidence.
- **Unknown** — not verified in this discovery pass.

A Draft PR is neither an approved architecture decision nor a completed implementation. A failed workflow conclusion is a fact about that workflow run; without inspecting its jobs/logs, this report does not infer the root cause.

## 3. Repository and governance baseline

### 3.1 Master

- Repository is public; default branch is `master`.
- The current PR base SHA observed for PR #36 and #37 is `07f8197bbd47608716669591f9dc2c56bd635efd`.
- Root `AGENTS.md` on master contains 8 rule groups. Rule 8 establishes the hard boundary: AI-PM manages and dispatches mature external Agent/Harness tools and must not build a replacement specialist coding Agent/Harness.
- `docs/README.md` is the documentation index. Its directory counts and snapshot date are explicitly historical (2026-11-24), so they should not be treated as current inventory.
- `plan.md` records the four-repository internal preview integration: ai-pm, smark-sem, smark-artifact-service and LMMS. It reports many AI-PM↔Artifact and AI-PM↔SEM submit/poll/release integration steps as implemented, while explicitly noting that the SEM server version in that plan did not yet provide a Runner WSS execution engine. It also records that the preview's real task execution could still use the in-repo `ai-pm-runner` path when SEM dispatch was off.
- The same plan contains an LMMS 1.9.0 integration section and pending SDK / deployment steps. This differs from earlier conversation references to LMMS 1.8.6; the actual installed/published package and deployed version remain to be verified.

### 3.2 Development management records

PR #37 introduces `docs/dev/` and the dogfooding operating model, but remains Draft and unmerged. Its branch records the Goal, role model, task contract and initial baseline. The new discovery Task and this report are being added to that same PR branch; they do not change master.

The operating model correctly distinguishes Goal, Requirement, Milestone, Task, Work Item, Conversation, Agent Role, Agent Instance and Assignment. It also states that the full management runtime is not yet implemented end-to-end and that the current process is simulated using Markdown, Git, external Agent tools, MCP and explicit human authorization.

## 4. Open PR inventory

At observation time, GitHub returned **13 Open PRs; all 13 were Draft**.

| PR | Topic | Initial classification |
|---:|---|---|
| #37 | Self-managed development workflow | Dogfooding management documents; this report's working branch |
| #36 | Product Function domain object | Domain proposal; unmerged |
| #29 | External Agent orchestration consolidation and cross-repo audit | Broad architecture consolidation / audit proposal; requires review and reconciliation with current upstream contracts |
| #34 | PC Markdown templates, minimal compatibility implementation | Runtime + migration proposal |
| #33 | PC Markdown templates, first-class implementation | Overlapping runtime + migration proposal |
| #32 | PC Markdown template readiness audit | Preceding audit proposal |
| #27 | REST proposal creator identity attribution | Security fix proposal; unmerged |
| #25 | Conversation sharing and secret exclusion | Security / context-sharing proposal; unmerged |
| #23 | Continuous Planner and task-level Agent collaboration | Architecture proposal |
| #26 | Retire in-repo Runner implementation | Runtime deletion / migration proposal |
| #24 | Product-scoped Planner read scope and context assembly | Planner implementation proposal |
| #22 | AI Project Development Organization readiness audit | Static audit proposal |
| #21 | AI Project Development Organization roadmap | Architecture / roadmap proposal |

This is a PR inventory, not a complete branch inventory. Non-PR branches, stale branches and active local worktrees were not enumerated in this pass.

## 5. PR dependency, conflict and review observations

### 5.1 PC Markdown templates — direct merge conflict risk

PR #33 and PR #34 overlap in the same PC Markdown template area and both describe a new migration numbered **0063**, but with different migration filenames and different implementation strategies:

- #33: `0063_pc_markdown_templates.sql`; four template assets, explicit validation and producer prompt alignment; validation is not hard-gated in the write path.
- #34: `0063_pc_doc_template_keys.sql`; four template assets, dictionary key and runtime validation reported in compatibility/report-only mode; no prompt alignment in this scope.

PR #32 is the readiness audit that preceded these implementation proposals.

**Assessment:** #33 and #34 must not be merged independently without reconciling the migration number, schema intent, producer compatibility, validation contract and test evidence. Decide whether one supersedes the other or whether their changes should be combined into one reviewed implementation. This is a concrete integration blocker, not merely a documentation preference.

### 5.2 Planner / Conversation / Secret Gate

- #24 implements a product-scoped Planner read-scope resolver and context assembly proposal.
- Its own PR description marks Conversation sharing and generic secret exclusion as pending PDO-03C.
- #25 proposes that Conversation sharing and Secret Exclusion Gate, but is Draft and no pull_request workflow run or commit status was observed for its head in this pass.
- #23 provides the broader continuous Planner and progressive planning architecture proposal.

**Assessment:** Planner context expansion must remain gated until the secret-exclusion and cross-project visibility boundaries are independently reviewed and proven. Do not infer that a Draft implementation is production-ready from its PR description.

### 5.3 Runner / SEM execution authority

- #26 proposes removal of the in-repo `apps/ai-pm-runner` implementation.
- #29's cross-repository audit says the legacy runner remains the actual execution path when SEM dispatch is disabled, while the SEM path in the audited state did not yet run an external Harness end-to-end.
- `plan.md` independently records the preview arrangement where SEM submit/poll/release could be exercised without a SEM-side execution engine, and the legacy runner could continue to execute real tasks.

**Assessment:** do not retire the legacy runner solely because a replacement architecture exists. First prove exactly-one-executor semantics per Run, fencing, cancellation/recovery, process lifecycle, Runner↔SEM bilateral execution, and rollback. The #29 report's specific P0 labels remain proposals pending fresh cross-repository verification.

### 5.4 Security / authorization

PR #27 proposes correcting REST knowledge proposal audit attribution to the authenticated JWT principal. PR #25 proposes Conversation sharing and secret exclusion. PR #29 reports potential MCP permission-map and human-confirmation isolation defects.

**Assessment:** these are high-priority review targets. The #29 findings must be rechecked against the exact current master code and any subsequent fixes; this report does not certify a vulnerability or assert it remains exploitable. Formal human confirmation must remain human-only, and unknown/unmapped write tools must fail closed.

### 5.5 Product Function

PR #36 proposes Product Function as a durable domain object, with distinct Grouping and Decomposition semantics. It remains unmerged and should not be used as an implementation contract until the domain proposal is reviewed and accepted. Its proposal explicitly leaves schema/API/UI/permissions/migrations out of scope.

## 6. CI / commit status observations

The following are the actual pull_request workflow-run and combined-status observations queried for selected PR heads on 2026-12-06. Empty runs/statuses mean no result was returned by those endpoints at observation time; it does not mean the code passed.

| PR | Workflow runs observed | Commit statuses |
|---:|---|---|
| #37 | None | None |
| #36 | None | None |
| #29 | None | None |
| #34 | PA-08 Registry Portability — failure | None |
| #33 | PA-07 Blast Radius Regression — failure; PA-08 Registry Portability — failure | None |
| #27 | PA-08 Registry Portability — failure; Frontend CI — failure | None |
| #26 | PA-08 Registry Portability — failure; PA-07 Blast Radius Regression — failure | None |
| #25 | None | None |
| #24 | Frontend CI — failure; PA-08 Registry Portability — failure | None |
| #23 | None | None |

Workflow conclusions are not yet root-caused. The next review step is to inspect failed workflow jobs and logs, determine whether failures are code, environment, baseline or configuration issues, and rerun only after establishing the cause. PRs #21 and #22 were not included in the workflow query due to tool-call limits; their CI state is Unknown here.

## 7. Existing architecture and implementation foundations

The current documentation and PR evidence show substantial foundations already exist; the next pass must verify each against master source and tests:

- Goal, Requirement, Task, Task Plan revisions, Task DAG, Run/Lease/Fencing and Run Context.
- Git-oriented `pm_submit_result` delivery and review/acceptance read models.
- Product and Product–Project many-to-many association.
- Product Cognition, Knowledge Base, Discussion Memory and RetrievalPort.
- Artifact Service architecture and AI-PM integration work.
- SEM dispatch submit/poll/release integration and Runner identity foundations.
- MCP authentication, Client Registry credentials and per-tool authorization mechanisms.
- Frontend product scenarios, collaboration surfaces and release mock-data guard.

These are **capability areas to validate**, not a statement that all end-to-end workflows are complete. In particular, non-Git delivery, mixed human/Harness provenance, Run-bound delegated execution grants, immutable execution bundles, and bilateral Runner execution remain explicit verification targets.

## 8. Preliminary gap and risk register

| ID | Area | Preliminary gap / risk | Evidence status | Next verification |
|---|---|---|---|---|
| D-01 | PR governance | 13 Draft PRs; no coherent accepted integration sequence | Master/GitHub fact | Map base/head dependencies, conflicts, stale branches and intended disposition |
| D-02 | PC templates | #33/#34 both propose migration 0063 with different filenames/contracts | PR descriptions | Compare patches and select/reconcile one implementation |
| D-03 | CI health | Several selected PR heads have failed workflows; others have no runs | GitHub workflow metadata | Inspect failed jobs/logs and establish root cause |
| D-04 | Execution authority | Legacy runner vs SEM dispatch transition may lack proven single-executor E2E | #29 + plan.md reports | Inspect current code, SEM default branch and Runner repos; run end-to-end/fault tests |
| D-05 | Security | MCP tool permission completeness and human-only confirmation boundary need fresh audit | #29 reported finding | Enumerate every registered tool and enforce exhaustive fail-closed mapping; test cpk/API-key paths |
| D-06 | Delegated execution | Run-bound short-lived grant/bootstrap and tool allow-list not proven | #29 reported finding | Inspect current MCP/SEM/Runner contracts and credential lifecycle |
| D-07 | Delivery | Git delivery exists; generic non-Git delivery and unified provenance are not proven | #29 reported finding | Map Artifact, Task Delivery, Review, Intake and evidence provenance |
| D-08 | Planner | Continuous outcome-driven planning and safe context assembly are not proven end-to-end | #23/#24/#25 PR proposals | Verify implementation and security gates; test replan from actual accepted outcome |
| D-09 | Runtime | Four-repository preview plan does not prove currently deployed runtime state | plan.md | Inspect deployment environment, image tags, health, DB migrations and real user journey |
| D-10 | LMMS | plan.md says 1.9.0 integration while prior project discussion referenced 1.8.6 | Conflicting version evidence | Inspect Cargo.lock, registry versions, deployed images and SDK API compatibility |
| D-11 | UX | Product scenarios and UI specifications exist; end-to-end UX completeness not assessed | Docs index only | Map approved S01–S05 scenarios to implemented routes/components/API and tests |
| D-12 | Build/test | Workspace test/build baseline and test reproducibility not established | Selected PR metadata only | Run documented four-package tests, Q10 separately, workspace checks and frontend CI |

## 9. Recommended discovery sequence

1. **PR and architecture reconciliation:** inspect #29, #26, #27, #24, #25, #23, #33/#34 and #36 patches; map dependencies, workflow failures and authority status. No merges in this step.
2. **Critical execution-path verification:** inspect current ai-pm, smark-sem, smark-window-runner, smark-linux-runner and smark-mcp default branches. Verify the actual dispatch path, one-executor invariant, cancellation, process exit, fencing and recovery.
3. **Security boundary verification:** enumerate all MCP tools and permissions; test human-only actions, Client Credentials, JWT channels, cross-tenant/project boundaries and Run binding.
4. **Delivery and knowledge verification:** map Git/non-Git artifacts through Delivery, Review, Acceptance, Intake, KB and PC, including human-supplied vs Harness-produced provenance.
5. **Product/UX and runtime coverage:** trace the key user journeys from Goal through planning, execution, review and acceptance; verify full-dev deployment and actual image/dependency versions.
6. **Planning:** only after the above, define a small set of outcome-based Milestones, Requirements and independently executable Tasks with explicit dependencies and acceptance criteria.

## 10. Human decisions not requested yet

No new product or architecture decision is requested from the human at this stage. The investigation can continue within the current Goal authorization.

Potential future decisions will be presented only after evidence is gathered, especially:
- Which competing PRs should be superseded, combined, or independently reviewed.
- Whether the current preview integration target or a revised SEM execution contract is the immediate release-critical path.
- Which risks must block internal preview versus later V1.0 readiness.
- Whether Product Function should be accepted as a formal domain object before implementation planning.

## 11. CI failure root-cause sampling

Representative failed job logs were inspected after the initial workflow inventory:

- PR #26 PA-07 `unit` failed before tests could run because Cargo could not update the internal `kellnr` registry; fetching `cognivance-artifact-client` failed after repeated transfer-too-slow errors. This is a dependency-registry/network failure, not evidence of a unit-test assertion failure.
- PR #27 Frontend CI failed ESLint/Prettier with 61 formatting errors and 1 warning across multiple files. This is a concrete formatting gate failure in that PR head.
- PR #33 PA-08 `public-registry-build` failed its registry portability check: the job expected the `digua_*` crates to resolve from crates.io, but Cargo metadata showed those dependencies using the internal registry. This is a registry-source/portability contract failure, not a Rust compile/test assertion.
- PR #26 and #33 also have failed PA-08 and PA-07 jobs beyond the sampled logs; their remaining failed job logs are not yet inspected. PR #34 has a failed PA-08 workflow; its root cause is not yet verified.

These results show at least two distinct failure classes: CI environment/dependency-source availability and actual frontend formatting violations. Do not label all failures as infrastructure-only. The next step is to inspect the remaining failed jobs and decide whether registry portability is an intentional deployment constraint or a broken CI assumption.

## 12. Limitations and remaining work

This report is **preliminary and incomplete**. It has not yet:
- Inspected all PR patches and review threads.
- Inspected representative failed workflow jobs/logs; remaining failed jobs have not all been inspected and no workflow was rerun.
- Enumerated all non-PR branches.
- Performed fresh-clone builds or the documented full test suites.
- Inspected current master source for every finding in #29.
- Revalidated the current default branches of SEM, Windows/Linux Runner, smark-mcp, Artifact Service and LMMS.
- Inspected the live full-dev environment, database, deployed image tags or real end-to-end flows.
- Mapped all approved product requirements and S01–S05 UX flows to code.

Do not use this report to claim production readiness, release readiness, security approval or completed acceptance. Update it only with traceable evidence and preserve unresolved items as Unknown until verified.

## Change history

- 2026-12-06: Initial GitHub / documentation / selected PR and CI discovery. Added DEV-TASK-001. No business code, schema, migration, runtime, deployment or existing PR state changed.


## 13. Associated project registration

At the user's direction, DEV-GOAL-001 now registers five managed projects under `docs/dev/projects/`:

- SEM → `luqizheng/smark-sem`
- Runner → `luqizheng/smark-window-runner` and `luqizheng/smark-linux-runner` (one managed project, two platform repositories)
- Artifact → `luqizheng/smark-artifact-service`
- LMMS → `luqizheng/lmms`
- MCP → `luqizheng/smark-mcp`

MCP is a first-class managed project in this development-management registry, not merely a shared dependency. GitHub repository metadata was queried on 2026-12-07: all six repositories exist and use `main` as default branch. Visibility observed: SEM, Artifact Service and LMMS are public; both Runner repositories and smark-mcp are private. This verifies repository identity/default branch/visibility only, not code compatibility, CI health, release version or deployed integration.

Files added: `docs/dev/projects/README.md`, `sem.md`, `runner.md`, `artifact.md`, `lmms.md`, `mcp.md`. The DEV-TASK-001 scope now explicitly includes these associated projects. No external project repository was modified.


## 14. Five linked-project discovery pass (2026-12-07)

At the user's direction, the development-management registry now tracks five managed Projects across six repositories: SEM, Runner (Windows + Linux), Artifact, LMMS and MCP. Five read-only discovery Tasks were created:

- DEV-TASK-002 — SEM integration discovery
- DEV-TASK-003 — Windows / Linux Runner integration discovery
- DEV-TASK-004 — Artifact integration and delivery-chain discovery
- DEV-TASK-005 — LMMS SDK/service integration discovery
- DEV-TASK-006 — MCP integration, security and result-delivery discovery

Initial GitHub Open PR inventory across linked repositories:
- SEM: 9 Open PRs, all Draft.
- Windows Runner: 0 Open PRs returned.
- Linux Runner: 0 Open PRs returned.
- Artifact Service: 2 Open PRs, both Draft.
- LMMS: 0 Open PRs returned.
- smark-mcp: 6 Open PRs, all Draft.

This is a point-in-time PR search, not a complete branch inventory or code review.

### 14.1 Initial cross-repository facts

- SEM README states architecture migration is in progress and does not declare a production implementation complete. It describes Platform↔SEM versioned HTTP/HTTPS and defers WSS to SEM 2.0 evaluation.
- Windows Runner README reports REWRITE-01 complete with 232 tests, but its plan still describes WSS in Phase 4 and gates SEM enrollment/runtime and AI-PM delegated-grant integration. The WSS plan conflicts with SEM's current HTTP/HTTPS direction.
- Linux Runner README says the standalone process core is not production-ready by itself. Its plan keeps identity client paused during protocol review and dispatch blocked on a separate execution protocol; cgroup/systemd containment and recovery remain important gates.
- Artifact README describes immutable Artifact metadata/versioning with file bodies owned by LMMS File Service / RustFS. Its plan records an internal release path and warns that a v* tag workflow may publish GHCR images and mutable latest. Two Draft PRs are open.
- AI-PM Cargo.toml declares cognivance-artifact-client 0.1, cognivance-sem-sdk/protocol 0.1 and three digua_* dependencies at 1.9.0 from the internal Kellnr registry. This is manifest evidence, not proof of lockfile resolution, registry availability or deployed version.
- LMMS ai-context snapshot is dated 2026-10-30, while AI-PM plan.md records 1.9.0 integration and some SDK/deployment steps still pending. LMMS current release/registry/deployed version needs separate verification.
- smark-mcp README says no implementation code exists and the repository currently contains a V1.0 architecture design set. Its roadmap says phases are proposals and not authorized to start; Phase 3 depends on AI-PM G-1/G-2 and Phase 4 on G-4. The roadmap preserves coexistence with AI-PM /mcp during migration.

### 14.2 Cross-project priority

The highest-priority integration dependency is SEM ↔ Runner: the protocol direction must be reconciled before either Runner client is implemented, and exactly-one-executor semantics must be proven across legacy AI-PM Runner and SEM-managed execution.

The next gate is MCP upstream readiness and security: G-1/G-2/G-4 APIs, human-only confirmation, authenticated identity attribution and Run-bound authorization must be verified before any MCP implementation phase is authorized.

Artifact/LMMS investigation should then trace the full Artifact → File Service → Task Delivery → Review → human Acceptance path and reconcile manifest, Cargo.lock, registry and deployed versions.

See [linked-projects-integration-landscape-2026-12-07](linked-projects-integration-landscape-2026-12-07.md) for the dependency map and initial blocker register.

### 14.3 Authorization boundary

All five project Tasks are DISCOVERY and read-only. No source code, migrations, deployment configuration or credentials were changed; no PR was merged or closed; no release/tag, package publish, image publish or deployment was triggered. The linked repositories remain unmodified.


## 14. Evidence index

The following links provide direct access to the GitHub objects underlying the PR inventory and the most important code-level observations. PR state and workflow results are point-in-time observations from the report date; re-query before acting.

### PR inventory

| PR | Topic | Direct evidence |
|---:|---|---|
| #37 | Self-managed development workflow | [PR #37](https://github.com/luqizheng/ai-pm/pull/37) |
| #36 | Product Function domain object | [PR #36](https://github.com/luqizheng/ai-pm/pull/36) |
| #29 | External Agent orchestration consolidation | [PR #29](https://github.com/luqizheng/ai-pm/pull/29) |
| #34 | PC Markdown template compatibility implementation | [PR #34](https://github.com/luqizheng/ai-pm/pull/34) |
| #33 | PC Markdown template first-class implementation | [PR #33](https://github.com/luqizheng/ai-pm/pull/33) |
| #32 | PC Markdown template readiness audit | [PR #32](https://github.com/luqizheng/ai-pm/pull/32) |
| #27 | REST proposal creator identity attribution | [PR #27](https://github.com/luqizheng/ai-pm/pull/27) |
| #25 | Conversation sharing and secret exclusion | [PR #25](https://github.com/luqizheng/ai-pm/pull/25) |
| #24 | Product-scoped Planner read scope/context assembly | [PR #24](https://github.com/luqizheng/ai-pm/pull/24) |
| #23 | Continuous Planner and task-level Agent collaboration | [PR #23](https://github.com/luqizheng/ai-pm/pull/23) |
| #26 | Retire in-repo Runner implementation | [PR #26](https://github.com/luqizheng/ai-pm/pull/26) |
| #22 | PDO readiness audit | [PR #22](https://github.com/luqizheng/ai-pm/pull/22) |
| #21 | PDO roadmap | [PR #21](https://github.com/luqizheng/ai-pm/pull/21) |

### Selected source and validation evidence

- SEM submit/claim behavior: [sem_dispatch.rs at the observed master baseline](https://github.com/luqizheng/ai-pm/blob/07f8197bbd47608716669591f9dc2c56bd635efd/crates/pm-application/src/run_dispatch/sem_dispatch.rs), [migration 0060](https://github.com/luqizheng/ai-pm/blob/07f8197bbd47608716669591f9dc2c56bd635efd/migrations/0060_sem_dispatch.sql), [sem_dispatch tests](https://github.com/luqizheng/ai-pm/blob/07f8197bbd47608716669591f9dc2c56bd635efd/crates/pm-application/tests/sem_dispatch.rs).
- Artifact and LMMS integration: [plan.md](https://github.com/luqizheng/ai-pm/blob/07f8197bbd47608716669591f9dc2c56bd635efd/plan.md), [Cargo.toml](https://github.com/luqizheng/ai-pm/blob/07f8197bbd47608716669591f9dc2c56bd635efd/Cargo.toml), [Cargo.lock](https://github.com/luqizheng/ai-pm/blob/07f8197bbd47608716669591f9dc2c56bd635efd/Cargo.lock).
- Authenticated principal / JWT integration: [auth.rs](https://github.com/luqizheng/ai-pm/blob/07f8197bbd47608716669591f9dc2c56bd635efd/apps/pm-api/src/auth.rs), [routes.rs](https://github.com/luqizheng/ai-pm/blob/07f8197bbd47608716669591f9dc2c56bd635efd/apps/pm-api/src/routes.rs).
- PR #34/#33 CI failures: [PR #34](https://github.com/luqizheng/ai-pm/pull/34), [PR #33](https://github.com/luqizheng/ai-pm/pull/33), [PR #27](https://github.com/luqizheng/ai-pm/pull/27), [PR #26](https://github.com/luqizheng/ai-pm/pull/26), [PR #24](https://github.com/luqizheng/ai-pm/pull/24). Workflow details and exact job conclusions must be re-queried before remediation; this index does not certify their current status.

A source link identifies the evidence location, not the conclusion by itself. All reported risks remain at the confidence level stated in the relevant section; in particular, the SEM submit/claim race is a candidate until reproduced deterministically.
