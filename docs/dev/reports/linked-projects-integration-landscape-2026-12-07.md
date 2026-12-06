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
SEM current README says Platform↔SEM uses versioned HTTP/HTTPS and WSS is deferred to SEM 2.0 evaluation. Windows Runner plan still labels Phase 4 as WSS integration. Linux Runner plan pauses identity-client implementation during protocol review and separately blocks dispatch on the execution protocol. This is a concrete bilateral documentation/contract mismatch. Freeze the current SEM 1.x contract and shared fixtures before implementing either client.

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
| X-01 | SEM/Runner protocol | SEM 1.x HTTP/HTTPS direction conflicts with Windows Runner WSS plan; Linux identity/dispatch remains paused/gated | Confirmed documentation mismatch; protocol implementation status needs verification |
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
