# ADR-IDE-002 — Extract AI-PM Frontend into an Independent Repository

- Status: **Approved — Owner-directed decision, 2026-12-12**
- Date: 2026-12-12
- Decision owner: AI-PM Product / Architecture Owner
- Scope: AI-PM frontend source ownership and repository boundary
- Supersedes: [ADR-IDE-001 D2](ADR-IDE-001-ai-pm-repository-boundaries-v1.0.md) only, which proposed keeping frontend source in the AI-PM backend repository
- Related implementation repositories: [Idevance/ai-pm](https://github.com/Idevance/ai-pm), [Idevance/ai-pm-frontend](https://github.com/Idevance/ai-pm-frontend)
- Related development Task: [DEV-TASK-053 — Extract AI-PM Frontend into an Independent Repository](https://github.com/Idevance/dev-ai-om/blob/main/docs/dev/tasks/DEV-TASK-053-frontend-repository-extraction.md)
- Decision source: Owner instruction to establish the independent frontend repository and follow-up authorization to proceed, 2026-12-12

## 1. Context

AI-PM's frontend and backend have different implementation toolchains and repository responsibilities. The frontend is a Vue 3 / Vite / TypeScript application using pnpm workspaces; the backend repository owns Rust services, APIs, database migrations and server runtime.

ADR-IDE-001 proposed an independent frontend build and delivery boundary while keeping frontend source in the backend repository. The Owner subsequently created the private repository `Idevance/ai-pm-frontend` and explicitly directed that the frontend be separated into it.

## 2. Decision

### D1 — Separate frontend source repository

The AI-PM frontend source is owned by `Idevance/ai-pm-frontend`. The existing `ai-frontend/` directory in `Idevance/ai-pm` is the migration source and remains in place until the migration has been verified and source cleanup is separately authorized.

The extraction must preserve the relevant frontend Git history, including original authorship and commit metadata. A source snapshot without verified history is not a completed migration.

### D2 — Backend remains API and business authority

`Idevance/ai-pm` remains authoritative for backend APIs, business logic, authentication/authorization, database schema and migrations, and server runtime behavior.

The frontend consumes backend-owned API contracts through explicit HTTP/API boundaries. It must not import Rust/backend implementation internals or create a competing manually maintained API schema. Contract generation or validation must continue to derive from the backend's authoritative contract source.

### D3 — Independent frontend toolchain

The frontend repository owns its Vue application, pnpm workspace, `@digua/contracts`, `@digua/http`, frontend-local build tooling, tests, Docker assets and developer instructions. Required scripts and assets must be self-contained within the frontend repository.

Preserve current dependency versions and behavior during extraction. Dependency upgrades, UI redesign and API behavior changes are outside the repository migration.

### D4 — CI remains paused

This decision does not activate Frontend CI. Frontend CI remains suspended by explicit Owner direction. No workflow may be enabled or dispatched as part of the extraction.

When the Owner later authorizes CI reactivation, it must execute on the approved self-hosted Runner with the required internal registry access. Do not introduce GitHub-hosted runners or run untrusted fork code on an internal-network runner.

### D5 — No automatic source retirement or release

The source `ai-frontend/` directory and its supporting files remain in `Idevance/ai-pm` until the destination repository is independently validated and the Owner separately authorizes cleanup.

This decision does not authorize publication, release, deployment, production routing changes, secrets changes or any destructive operation.

## 3. Consequences

### Positive

- Frontend and backend can evolve with independent repository-level ownership and toolchain boundaries.
- Frontend changes no longer require unrelated backend source checkout or backend build tooling.
- The backend remains the single authority for APIs and business behavior.
- Existing frontend history and workspace packages remain traceable after extraction.

### Costs and risks

- Frontend/backend API compatibility must be managed explicitly across repositories.
- Cross-repository changes may require coordinated reviews and version/contract evidence.
- Frontend scripts, Docker assets, workflow configuration and Vditor synchronization currently reference files outside `ai-frontend/`; these dependencies must be made self-contained.
- Private repository access and self-hosted Runner availability remain operational dependencies for later CI activation.

## 4. Migration and verification requirements

1. Record the exact source `Idevance/ai-pm` commit used for extraction.
2. Preserve and verify the relevant frontend commit history and authorship.
3. Move the complete frontend application and its required workspace packages to the destination repository root.
4. Identify and migrate/adapt all frontend-owned scripts and assets currently outside `ai-frontend/`.
5. Exclude credentials, secrets, environment-specific production values, caches and build outputs.
6. Verify workspace installation, typecheck, lint, unit tests and production build locally against an exact destination commit. Record E2E availability and any tests not run.
7. Keep Frontend CI paused; local validation is not CI evidence.
8. Retain the source frontend until the Owner accepts the migration and separately authorizes cleanup.

## 5. Relationship to ADR-IDE-001

ADR-IDE-001 remains the record for the AI-PM/SEM/Artifact SDK and service boundaries. Its D2 frontend repository-location proposal is superseded by this ADR. Other decisions in ADR-IDE-001 are unaffected.

The frontend's independent build/test/API boundary remains valid, but its source location is now the separate `Idevance/ai-pm-frontend` repository. This ADR does not approve or alter the separate SEM/Artifact SDK decisions.

## 6. Decision history

- 2026-12-12 — Owner selected a separate frontend repository, created `Idevance/ai-pm-frontend`, and authorized the migration to proceed. This ADR records that decision; implementation and source cleanup remain governed by DEV-TASK-053 and the explicit limits above.
