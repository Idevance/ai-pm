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

`Not yet assessed`. DEV-TASK-001 will inspect the current default branch, open PRs, tool inventory, permission mapping, authentication paths, audit attribution, tests and AI-PM integration compatibility.

## Evidence / Follow-up

- DEV-GOAL-001 / DEV-TASK-001
- Prior MCP security review and follow-up findings must be revalidated against current code; previous review outcomes are not a substitute for current evidence.
