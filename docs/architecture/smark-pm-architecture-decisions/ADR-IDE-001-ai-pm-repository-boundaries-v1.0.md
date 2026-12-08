# ADR-IDE-001 — AI-PM Repository, SDK and Frontend Boundaries

- Status: **Accepted — Owner approved (2026-12-08)**
- Date: 2026-12-08
- Decision owner: Product / Architecture Owner
- Scope: `Idevance/ai-pm` repository structure and its integration boundaries with Idevance SEM and Artifact
- Related implementation baseline: [AI-PM PR #49](https://github.com/Idevance/ai-pm/pull/49), [SEM PR #36](https://github.com/Idevance/sem/pull/36), [Artifact Service PR #36](https://github.com/Idevance/artifact-service/pull/36)
- Related development tasks: [DEV-TASK-024 — SEM SDK](https://github.com/Idevance/dev-ai-om/blob/main/docs/dev/tasks/DEV-TASK-024-sem-sdk-workspace-consolidation.md), [DEV-TASK-025 — Artifact client SDK](https://github.com/Idevance/dev-ai-om/blob/main/docs/dev/tasks/DEV-TASK-025-artifact-sdk-workspace-consolidation.md), [DEV-TASK-026 — Frontend boundary](https://github.com/Idevance/dev-ai-om/blob/main/docs/dev/tasks/DEV-TASK-026-frontend-build-delivery-boundary.md)

> This is a proposed architecture decision. Creating this record or merging its documentation PR does not approve the decision or authorize implementation, merge, publication, deployment, or release.

## 1. Context

AI-PM is currently the only known consumer of the Idevance SEM and Artifact client SDKs. The SDKs are consumed by AI-PM's Rust backend, while AI-PM's frontend is developed alongside the backend and changes frequently need coordinated API-contract work.

Maintaining separate SDK source repositories when there is only one consumer adds cross-repository PR coordination, version synchronization, temporary source patches and release/registry steps to ordinary AI-PM development. Keeping the SDK source in the AI-PM repository would allow one change set to update the SDK and its consumer, run workspace checks, and debug both sides locally.

The frontend has a different concern: it needs an independent toolchain, build, test, CI and deployment artifact, but it does not currently have a demonstrated need for an independent source repository or release governance. Repository separation and build/deployment separation are distinct decisions.

### 1.1 Current evidence and confirmed package identity

- AI-PM consumes `idevance-sem-sdk` and `idevance-artifact-client` as workspace-local client crates. Their service-owned protocol/contract dependencies are consumed from crates.io at exact version `0.1.0`.
- SEM PR #36 introduces `idevance-sem-protocol` and `idevance-sem-sdk`.
- Artifact Service PR #36 introduces `idevance-artifact-contract` and `idevance-artifact-client`.
- The Owner confirmed on 2026-12-08 that `idevance-artifact-client` is the correct Artifact client SDK package name. The shorthand `idevance-artifact-sdk` is incorrect and must not be used. No package rename is proposed or authorized.

The SDK workspace migration PRs have been merged. The Owner confirmed that `idevance-sem-protocol 0.1.0` and `idevance-artifact-contract 0.1.0` were already published to crates.io before the contract-only workflow checks; no duplicate publication is required.

## 2. Decision proposal

### D1 — SDK source ownership

Move the AI-PM-consumed client SDK source crates into the AI-PM Cargo Workspace:

- SEM client SDK: retain the package identity `idevance-sem-sdk`.
- Artifact client SDK: preserve the confirmed package identity `idevance-artifact-client`.

Each SDK remains a separately named and separately tested Rust crate under `ai-pm/crates/`. The crates must not depend on `pm-api` or other application-layer internals. They expose only stable client/transport types and operations required by AI-PM.

This move applies only to the consumer SDK/client layer. It does **not** move SEM server code, Artifact Service server code, or their service-owned protocol/contract definitions into AI-PM. The upstream SEM and Artifact repositories remain authoritative for their service implementations and public API/protocol contracts.

### D2 — Frontend source repository

Keep the AI-PM frontend in the existing `ai-pm` Git repository, under its current frontend application directory (currently documented as `frontend/`). Do not create a separate frontend repository at this stage.

The frontend must nevertheless have an independent application boundary:

- its own package manifest and lockfile;
- its own TypeScript/build/lint/test configuration;
- independent unit and end-to-end test commands;
- independently selectable/path-filtered CI workflows;
- an independently buildable deployment artifact;
- API integration through an explicit, versioned/validated contract rather than backend implementation imports.

The exact contract source (for example, existing OpenAPI or another already-authoritative contract) must be discovered during implementation. Do not create a competing hand-maintained API schema.

### D3 — Preserve independent Idevance services

SEM and Artifact remain independent Idevance products with their own repositories, services, CI, deployment and release lifecycles. AI-PM's local SDK crates are integration clients, not copies of those services.

### D4 — SDK publication and compatibility

The repository move must not rewrite published package history, tags or releases. It must not trigger a new crates.io publication or release.

The two service-owned contract crates remain owned by their upstream service repositories and are consumed by AI-PM through exact crates.io dependencies (`=0.1.0`). The two client SDK crates remain local AI-PM workspace path dependencies and are not published. Future SDK publication/versioning policy is a separate decision if external consumers, compatibility commitments or distribution requirements emerge.

## 3. Alternatives considered

| Option | Advantages | Disadvantages | Disposition |
|---|---|---|---|
| Keep each SDK in its upstream service repository | Clear upstream source ownership; independently versioned | Single consumer requires cross-repo PRs, source patches and version synchronization | Not preferred for current single-consumer situation |
| Move SDK crates into AI-PM Workspace | Atomic consumer+SDK changes, local debugging, unified workspace checks | SDK changes now travel with AI-PM; upstream contract compatibility still needs tests | Proposed |
| Create separate frontend repository now | Independent frontend governance and release | Cross-repo API coordination and PR overhead while product is rapidly evolving | Not preferred now |
| Keep frontend in AI-PM but isolate build/CI/deployment | One coordinated product change set with independent frontend pipeline | Requires disciplined contract and path-filtered CI | Proposed |

## 4. Consequences

### Positive

- SDK and AI-PM consumer changes can be developed, tested and debugged in one repository and one PR.
- Local Cargo path dependencies remove the need to publish a package merely to test an in-progress SDK change.
- SDK crate boundaries remain explicit and independently testable.
- Frontend and backend can share a repository without sharing internal implementation or build tooling.
- SEM and Artifact retain their independent product and service boundaries.

### Costs and risks

- AI-PM becomes the source owner for its client SDK implementations; upstream API/protocol changes still require explicit compatibility work.
- Workspace CI must avoid unnecessarily running every frontend/backend check for unrelated paths while retaining a reliable full integration gate.
- A local path dependency can conceal registry packaging defects unless package metadata and publishability are checked separately.
- The Artifact client package identity is resolved as `idevance-artifact-client`; preserve it during migration.
- Frontend contract generation/validation must have one authoritative source and must not drift from the backend API.

## 5. Required implementation gates

1. Verify the exact current default-branch and PR-head state of AI-PM, SEM and Artifact Service before moving files.
2. Preserve the Owner-confirmed Artifact client package identity `idevance-artifact-client` throughout migration.
3. Confirm the SDK source crate contents, license, dependency graph, feature flags, public API, tests and release metadata.
4. Move only the client SDK crates; preserve service-owned contract/protocol crates and server implementations in their authoritative repositories.
5. Keep client SDKs as workspace-local path dependencies; consume service-owned protocol/contract crates from crates.io at exact approved versions, with Cargo.lock registry source and checksums generated by Cargo.
6. Add workspace tests and package metadata checks that prove each SDK remains independently buildable.
7. Isolate frontend toolchain/build/test/CI and identify the authoritative API contract.
8. Verify path-filtered CI and an explicit full integration workflow.
9. Update repository documentation and the dev-ai-om task/evidence records.

## 6. Explicit non-goals

- No SEM or Artifact Service source-repository consolidation.
- No frontend repository split in this phase.
- No broad internal identifier, database schema, API behavior or UI redesign.
- No package rename without explicit Owner confirmation.
- No automatic crates.io publication, Git tag, GitHub Release, container publication, deployment or production rollout.
- No PR merge or final acceptance authorized by this proposed ADR.

## 7. Approval and change history

- 2026-12-08 — Owner approved the repository boundary: client SDK crates move into the AI-PM Cargo Workspace; frontend remains in the AI-PM repository with independent build/CI/deployment boundaries.
- 2026-12-08 — Owner confirmed `idevance-artifact-client` as the correct Artifact client SDK package name; `idevance-artifact-sdk` is not to be used. DEV-TASK-025 updated accordingly.

- 2026-12-08 — Service-owned `idevance-sem-protocol 0.1.0` and `idevance-artifact-contract 0.1.0` confirmed already published; AI-PM consumes these exact registry versions while keeping both client SDKs local and unpublished.
