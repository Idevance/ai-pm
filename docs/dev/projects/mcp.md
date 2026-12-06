# Project: MCP

- Project key: `mcp`
- Repository: [luqizheng/smark-mcp](https://github.com/luqizheng/smark-mcp)
- Default branch: `main` (GitHub metadata verified; private repository)
- Relationship: AI-PM external Harness / Agent integration and tool-execution boundary

## Purpose

Provide the MCP server and integration surface through which external Harnesses and Agents interact with AI-PM capabilities under explicit authentication, authorization and execution-context constraints.

## Integration Boundaries

- AI-PM remains authoritative for business objects, Task / Run state, authorization decisions, human approvals and acceptance.
- MCP exposes approved capabilities; it must not become a second business-state authority.
- Tool authorization must be exhaustive and fail closed for unknown or unmapped tools.
- Human-only confirmation and approval actions must not be executable by an Agent or API credential acting as a human.
- Project/tenant isolation, Run binding, credential scope, audit attribution and delegated execution lifecycle must be verified against the current implementation.
- Registering this project does not authorize changes to the MCP repository or imply that every tool is safe or production-ready.

## Current Status

`Discovery in progress`. MCP README states that no implementation code exists yet and the repository currently contains a V1.0 architecture design set. Its roadmap explicitly says phases are proposals and not authorized to start; Phase 3 depends on AI-PM G-1 REST faces and G-2 auth pass-through, while Phase 4 depends on G-4 authority-status API. The roadmap keeps AI-PM /mcp serving desktop agents and Runner during coexistence. Several Open Draft PRs remain under review. See DEV-TASK-006.

## Evidence / Follow-up

- DEV-GOAL-001 / DEV-TASK-006
- Critical blockers: upstream REST contracts G-1/G-2/G-4, approved security design, human-only approval isolation, authenticated principal attribution, and no-gap coexistence/migration plan.
- Prior MCP security review and follow-up findings must be revalidated; the design repository currently has no implementation code to certify.
