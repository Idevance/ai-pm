# DEV-TASK-006 — MCP 接入、安全与结果交付调查

- Goal: DEV-GOAL-001
- Type: DISCOVERY
- Status: Active
- Priority: P0 (security/integration planning prerequisite)
- Created: 2026-12-07
- Execution mode: AI-led, read-only
- Agent Role: AI Project Manager / AI Planner
- Evidence report: pending

## Objective

核实 smark-mcp 的正式设计、实现状态和依赖的 AI-PM 上游接口，复审工具授权、身份传播、人类审批隔离、Run-bound grant、审计归因和结果交付边界。

## Scope

1. 核对 smark-mcp 默认分支、PR、Roadmap、API contract、security review 和 CI。
2. 核对 AI-PM G-1/G-2/G-4 等上游 REST/API 依赖及当前实现状态。
3. 核对 Harness/Agent principal、token exchange、tool permission、scope intersection、Run-bound grant 和 revocation。
4. 核对人类审批/确认不得由 Agent 自行批准的强制边界。
5. 核对跨项目隔离、审计主体归因、凭据泄漏和 replay/unknown-outcome。
6. 核对旧 AI-PM /mcp 与新 smark-mcp 的共存迁移，不允许 flag-day 切换。
7. 核对 Agent 执行结果、Evidence、Artifact 和 AI-PM Delivery/Review/Acceptance 的回传路径。

## Non-goals

不实现 MCP server/tool、不改变权限、不创建凭据、不合并/关闭 PR、不部署或启用新入口。

## Deliverables

- MCP master/Draft PR 状态与上游依赖矩阵。
- Tool permission / identity / approval / audit 威胁边界清单。
- AI-PM ↔ MCP ↔ Harness 数据与授权流。
- 共存迁移与结果交付验收条件。
- 后续 bounded Task 候选，不自动授权。

## Acceptance criteria

- 设计提案与默认分支实现严格区分。
- 每项安全结论有源码、测试或审查证据。
- 人类确认、权限交集、Run-bound 授权和审计归因分别核对。
- 不把安全设计文档当作已实现能力。
- 只读执行，无仓库变更。

## Authorization

仅授权跨仓只读调查、分析和文档化；不授权实现、权限提升、凭据签发、合并或部署。

## Initial evidence

- smark-mcp README says no implementation code exists yet and the repository contains a V1.0 architecture design set.
- Roadmap states that phases are proposals and are not authorized to start merely because the documents exist.
- Phase 3 depends on AI-PM G-1 REST faces and G-2 auth pass-through; Phase 4 depends on G-4 authority-status API.
- Roadmap preserves AI-PM /mcp for desktop agents and Runner during coexistence; no flag-day migration is planned.
- Current security review and Open Draft PRs require fresh source-level verification; prior review outcomes do not certify current implementation.

## Dependencies

- DEV-TASK-002 — SEM infrastructure boundary and identity separation.
- DEV-TASK-003 — Runner execution and bootstrap boundary.
- DEV-TASK-004 — Artifact result and delivery chain.


## Source evidence

- MCP V1 architecture, API contracts and roadmap: [luqizheng/smark-mcp](https://github.com/luqizheng/smark-mcp).
- AI-PM authentication and principal verification: [apps/pm-api/src/auth.rs](https://github.com/luqizheng/ai-pm/blob/07f8197bbd47608716669591f9dc2c56bd635efd/apps/pm-api/src/auth.rs), [apps/pm-api/src/routes.rs](https://github.com/luqizheng/ai-pm/blob/07f8197bbd47608716669591f9dc2c56bd635efd/apps/pm-api/src/routes.rs).
- AI-PM MCP route integration is visible in the [routes module](https://github.com/luqizheng/ai-pm/blob/07f8197bbd47608716669591f9dc2c56bd635efd/apps/pm-api/src/routes.rs); current tool-by-tool authorization and human-only approval isolation still require the planned dedicated audit.
- Repository design documents and PR proposals must not be treated as implementation or security certification.
