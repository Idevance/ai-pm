# DEV-GOAL-001 — 五个关联项目集成现状与依赖图

- Goal: DEV-GOAL-001
- Related Tasks: DEV-TASK-002 through DEV-TASK-006
- Observed: 2026-12-07
- Status: Initial cross-repository discovery; detailed verification in progress
- Scope: Default-branch README/plan/roadmap snapshots, GitHub Open PR inventory, AI-PM Cargo.toml / Cargo.lock and AI-PM plan.md. Not a fresh-clone build, full CI, source audit or live deployment audit.

## 1. Managed project inventory

| Project | Repository count | Open PRs observed | Initial maturity signal | Task |
|---|---:|---:|---|---|
| SEM | 1 | 9 (all Draft) | Architecture migration; no production implementation declared complete in README | DEV-TASK-002 |
| Runner | 2 | 0 | Windows local supervisor reports implementation complete; SEM integration gated. Linux process core exists, but cgroup/daemon/dispatch work remains | DEV-TASK-003 |
| Artifact | 1 | 2 (both Draft) | Service/API/SDK and AI-PM integration foundations exist; release and delivery acceptance need verification | DEV-TASK-004 |
| LMMS | 1 | 0 | Mature multi-service platform; AI-PM declares 1.9.0 dependencies, but actual locked/published/deployed alignment unknown | DEV-TASK-005 |
| MCP | 1 | 6 (all Draft) | V1 architecture/security design only; README says no implementation code | DEV-TASK-006 |

Total: 5 managed Projects, 6 GitHub repositories, 17 Open PRs observed. Runner is intentionally one Project with two platform repositories. Open PR counts are a point-in-time GitHub search result, not a branch inventory or approval judgment.

## 2. Cross-project dependency map

```text
External Harnesses / Agents
          |
          v
      smark-mcp  <------>  AI-PM
          |                 |
          |                 +---- business authority:
          |                       Goal / Task / Run / approval / delivery / acceptance
          |                 |
          |                 +---- cognivance-sem-sdk / protocol ----> SEM
          |                 |                                        |
          |                 |                                        v
          |                 |                                  Windows Runner
          |                 |                                  Linux Runner
          |                 |
          |                 +---- cognivance-artifact-client ----> Artifact Service
          |                                                        |
          +---- uses approved AI-PM APIs                            v
                                                            LMMS File Service
                                                                  ^
                                                                  |
                                                     AI-PM digua_* SDKs / token-service
```

Authority boundaries:
- AI-PM owns business objects, Task/Run state, authorization, approvals, delivery and acceptance.
- MCP exposes remote Agent-facing capabilities; it is not a business-state authority or Agent runtime.
- SEM owns execution infrastructure, Runner identity/dispatch coordination and infrastructure observations; it must not mirror AI-PM business state.
- Windows/Linux Runner own local Harness process launch, containment and lifecycle evidence.
- Artifact Service owns Artifact metadata/version and generation-job infrastructure; it does not accept a Task.
- LMMS provides shared platform services/SDKs such as File Service and token-service; it does not own AI-PM Task/Run business semantics.

## 3. Critical contract dependencies

### 3.1 SEM ↔ Runner
SEM main README defers persistent WSS to SEM 2.0. The later owner-approved Runner Data Channel V1 direction is HTTP (PR #23) and supersedes WSS for the V1 data channel, but remains Draft/not wire-frozen in PRs #23/#24/#28. Windows Runner main plan and integration document still contain WSS-era instructions; Linux main plan blocks dispatch on the separate execution protocol. Reconcile stale docs against the current HTTP Data Channel draft before either client is implemented.

### 3.2 AI-PM ↔ SEM ↔ Runner
AI-PM has sem-sdk/protocol 0.1 manifest dependencies and a submit/poll/release integration plan. That alone does not prove an external Harness is actually launched through SEM. Verify the single-executor invariant across legacy ai-pm-runner and SEM dispatch, Run-bound grant, identity/fencing, cancellation, process exit, cleanup and crash recovery before retiring any path.

### 3.3 AI-PM ↔ MCP
MCP repository has no implementation code. Its roadmap is proposal-only and identifies hard upstream dependencies:
- G-1: AI-PM REST faces for task loop.
- G-2: auth pass-through / identity propagation.
- G-4: authority-status fields for knowledge/document reads.
The roadmap explicitly keeps AI-PM /mcp serving desktop agents and Runner during coexistence; no flag-day migration. The AI-PM upstream APIs, human-only confirmation boundary and authenticated-principal audit attribution must be verified before MCP Phase 2/3 authorization.

### 3.4 AI-PM ↔ Artifact ↔ LMMS
AI-PM manifest declares cognivance-artifact-client 0.1 and digua_common_jwt / digua_common_consul / digua_file_sdk 1.9.0 from the internal registry. Artifact stores metadata/immutable versions while LMMS File Service / RustFS stores file bodies. Verify delegated claims/JWKS, upload-session/object IDs/content hashes, tenant identity, SDK crate names and Cargo.lock versions, then follow an artifact through Task Delivery, Review and human Acceptance.

## 4. Initial blockers and risk candidates

| ID | Area | Initial finding | Status |
|---|---|---|---|
| X-01 | SEM/Runner protocol | Owner-approved HTTP Data Channel V1 supersedes WSS for Runner data transport, but Windows main docs still describe WSS and the HTTP draft remains Draft | Confirmed documentation/version mismatch; wire-freeze and R3 review outstanding |
| X-02 | Execution authority | AI-PM legacy Runner, SEM dispatch and new platform Runners must never concurrently own one Run | Critical E2E verification required |
| X-03 | MCP readiness | smark-mcp design-only; roadmap phases are not authorized and depend on AI-PM G-1/G-2/G-4 | Master README/roadmap fact |
| X-04 | MCP security | Human-only approval, tool permission completeness, identity attribution and Run binding need source-level verification | Open security review |
| X-05 | Artifact delivery | Artifact ready/job complete is not equivalent to Task delivery or acceptance | Domain boundary; E2E evidence required |
| X-06 | LMMS versions | AI-PM manifest says 1.9.0; lockfile, internal registry and deployed services not yet cross-checked | Partially verified |
| X-07 | Artifact release | plan.md identifies a v* release workflow that may publish GHCR images and mutable latest; no release tag should be triggered during discovery | Requires workflow/config review |
| X-08 | PR governance | SEM 9 Draft + Artifact 2 Draft + MCP 6 Draft; no Runner/LMMS Open PRs returned | GitHub inventory fact |

## 5. Current recommended order

1. DEV-TASK-002 and DEV-TASK-003 together: settle SEM 1.x ↔ Windows/Linux Runner protocol and execution authority.
2. DEV-TASK-006: verify AI-PM upstream contracts/security boundaries needed before any MCP implementation authorization.
3. DEV-TASK-004 and DEV-TASK-005: verify Artifact/File Service and SDK/version/tenant contracts, then trace non-Git delivery to acceptance.
4. Integrate evidence into one end-to-end execution + delivery acceptance matrix.
5. Only after discovery, propose Requirements, Milestones and bounded implementation Tasks. Do not create implementation Tasks before contract blockers and human decisions are clear.

## 6. Constraints

- All five Tasks are DISCOVERY and read-only.
- No source code, migrations, deployment configuration or credentials were changed.
- No PR was merged, closed, converted, or otherwise mutated.
- No release/tag, package publish, image publish or deployment was triggered.
- README/plan/roadmap claims remain attributed to their source; reported test counts are not independently reproduced.
- This report does not certify security, production readiness, E2E completion or release readiness.


## 7. SEM + Runner deep discovery (2026-12-07)

### 7.1 SEM status

- SEM main HEAD: 4c4bce7038d1d67b49fdea13e74bf94ce85810a9. README says architecture migration is in progress and does not declare production implementation complete; identity HTTP channel is described as implemented/tested.
- Runner Data Channel V1 is an owner-approved HTTP direction, but PR #23 (protocol), #24 (implementation) and #28 (R2 hardening) remain Open/Draft and not wire-frozen.
- PR #28 HEAD: a62e728b2a810165597a652b5e84898d04159b14. R2 code fix commit: dc3d94b4f38572e6824af274d584396508597ea0. CI runs 47538727335 and 47538727340 passed; no submitted PR reviews were present at query time. Final acceptance requires independent R3 review before merge.
- R2 cross-repository report explicitly says the Windows/Linux Runner Data Channel clients do not exist. SEM server-side live-socket tests are not real Runner-to-Harness E2E.
- PR #33 revoke/re-enrollment R6 remains Draft and awaits independent review; IDL-OD-08 is still an Owner decision. PR #9 single execution per Computer remains Draft and must be reconciled with the Data Channel contract.
- HTTP internal transport risk is explicit. TLS/mTLS is outside this V1 scope; do not infer transport security.

### 7.2 Runner status

| Platform | Default branch | Identity R2 branch | Host/daemon wiring | Data Channel client |
|---|---|---|---|---|
| Windows | main @ 1203a07472177485f56e3d086225e2fc8f06b460 | feat/windows-sem-identity-r2 @ da5e49b4f38572e6824af274d584396508597ea0 | Identity library not wired to Desktop/Core/Windows host | Absent |
| Linux | main @ 0e135683adf4744a845b8d80a33857c07287e264 | feat/linux-sem-identity-r2 @ 7d90146a6a59dfe15725462db3d51c875b648891 | No daemon; identity library not wired | Absent |

- Windows main has local Supervisor/Job Object/journal foundations and README-reported 232 tests, but no WindowRunner.Sem project; its connection placeholder remains WSS-not-implemented and its main integration document is stale.
- Linux main's process core is explicitly not production-ready; LNX-07 launch-before-exec/cgroup v2/systemd recovery remains incomplete and LNX-06 Data Channel dispatch is blocked.
- Runner R2 branches are pushed but have no PRs; SEM final acceptance records token permission prevented PR creation. Branch code is not merged or independently accepted.
- Linux R2 workflow run 47535796118 succeeded for Linux process core. No workflow run was returned for the exact Windows R2 HEAD in the queried event.

### 7.3 AI-PM submit/claim race candidate

AI-PM master contains a SEM submit/sync/release adapter and worker loop. In sem_dispatch, the request id is persisted and its transaction committed before the SEM network request; executor_kind='sem' is only set after SEM acceptance. The ordinary/MCP claim SQL excludes executor_kind='sem' but does not exclude a queued row whose sem_request_id is already non-NULL.

This creates a possible window where an ordinary or explicit MCP claim can select a Run while its SEM submission is in flight. If SEM accepts the same request, execution ownership may become ambiguous. This is a P1 risk candidate, not yet reproduced. A deterministic concurrency test is required before calling it a confirmed defect or designing a fix.

### 7.4 Updated priority

1. Obtain independent R3 review for SEM Data Channel R2 and close Owner items.
2. Resolve the AI-PM submit/claim race candidate with concurrency tests.
3. Open/review the Windows/Linux identity R2 branches and address host/daemon integration.
4. Build both Data Channel clients from the frozen SEM contract.
5. Complete Linux launch-before-exec/cgroup v2 recovery and bilateral real E2E.
6. Only then authorize bounded implementation Tasks for production dispatch integration.

## 8. Authorization boundary

DEV-TASK-002 through DEV-TASK-006 are read-only discovery tasks. No linked repository code, migration, workflow, branch, PR, release or deployment was changed.


## 9. Evidence index

The following links identify the exact repositories, source baselines, pull requests, commits and workflow runs used for the material claims above. A repository or branch link establishes where to inspect; it does not itself prove runtime deployment or acceptance.

| Area / claim | Primary evidence |
|---|---|
| AI-PM SEM dispatch and submit/claim race candidate | [SEM dispatch implementation at observed master baseline](https://github.com/luqizheng/ai-pm/blob/07f8197bbd47608716669591f9dc2c56bd635efd/crates/pm-application/src/run_dispatch/sem_dispatch.rs), [migration 0060](https://github.com/luqizheng/ai-pm/blob/07f8197bbd47608716669591f9dc2c56bd635efd/migrations/0060_sem_dispatch.sql), [dispatch tests](https://github.com/luqizheng/ai-pm/blob/07f8197bbd47608716669591f9dc2c56bd635efd/crates/pm-application/tests/sem_dispatch.rs) |
| AI-PM Artifact integration and LMMS SDK declarations | [AI-PM plan](https://github.com/luqizheng/ai-pm/blob/07f8197bbd47608716669591f9dc2c56bd635efd/plan.md), [Cargo.toml](https://github.com/luqizheng/ai-pm/blob/07f8197bbd47608716669591f9dc2c56bd635efd/Cargo.toml), [Cargo.lock](https://github.com/luqizheng/ai-pm/blob/07f8197bbd47608716669591f9dc2c56bd635efd/Cargo.lock), [Artifact gateway](https://github.com/luqizheng/ai-pm/blob/07f8197bbd47608716669591f9dc2c56bd635efd/crates/pm-infrastructure/src/artifact_gateway.rs), [Artifact publisher](https://github.com/luqizheng/ai-pm/blob/07f8197bbd47608716669591f9dc2c56bd635efd/crates/pm-infrastructure/src/artifact_publisher.rs) |
| SEM HTTP Data Channel direction and review gates | [SEM repository](https://github.com/luqizheng/smark-sem), [PR #23 protocol](https://github.com/luqizheng/smark-sem/pull/23), [PR #24 implementation](https://github.com/luqizheng/smark-sem/pull/24), [PR #28 R2 hardening](https://github.com/luqizheng/smark-sem/pull/28), [R2 HEAD](https://github.com/luqizheng/smark-sem/commit/a62e728b2a810165597a652b5e84898d04159b14), [R2 fix commit](https://github.com/luqizheng/smark-sem/commit/dc3d94b4f38572e6824af274d584396508597ea0) |
| SEM CI evidence | [CI run 47538727335](https://github.com/luqizheng/smark-sem/actions/runs/47538727335), [Protocol Contract Validation run 47538727340](https://github.com/luqizheng/smark-sem/actions/runs/47538727340) |
| Windows / Linux Runner branch evidence | [Windows Runner main](https://github.com/luqizheng/smark-window-runner/tree/main), [Windows identity R2 commit](https://github.com/luqizheng/smark-window-runner/commit/da5e49b4f38572e6824af274d584396508597ea0), [Linux Runner main](https://github.com/luqizheng/smark-linux-runner/tree/main), [Linux identity R2 commit](https://github.com/luqizheng/smark-linux-runner/commit/7d90146a6a59dfe15725462db3d51c875b648891), [Linux R2 workflow run 47535796118](https://github.com/luqizheng/smark-linux-runner/actions/runs/47535796118) |
| Artifact Service implementation and PR inventory | [Artifact Service repository](https://github.com/luqizheng/smark-artifact-service) |
| LMMS SDK and service source | [LMMS repository](https://github.com/luqizheng/lmms) |
| MCP V1 design and roadmap | [smark-mcp repository](https://github.com/luqizheng/smark-mcp) |

The AI-PM submit/claim race remains a **candidate**, not a confirmed defect: the implementation and tests are linked above, but a deterministic concurrent reproduction has not yet been produced. Likewise, passing SEM/Runner workflow runs apply only to the named workflows and commits; they are not bilateral Runner-to-Harness E2E evidence.
