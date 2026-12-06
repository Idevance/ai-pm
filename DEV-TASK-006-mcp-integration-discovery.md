# DEV-TASK-006 — MCP 接入、安全与结果交付调查

- Goal: DEV-GOAL-001
- Project: MCP
- Type: DISCOVERY
- Status: In progress
- Authorization: 已授权只读现状调查；不包含跨仓实现、合并、关闭 PR、发布或部署。

## Objective
确定 smark-mcp V1 架构/安全设计状态、AI-PM 上游 API 前置条件、旧 AI-PM /mcp 共存策略和外部 Agent 授权/审计/交付闭环。

## Scope
- 核对 smark-mcp 默认分支、HEAD、Open PR、独立安全审查和未决决策。
- 核对工具目录、权限分类、认证方式、Host allow-list、代理边界、租户/项目隔离和审计身份传递。
- 核对 roadmap Phase 2–7 前置条件，尤其 AI-PM G-1 REST faces、G-2 auth pass-through、G-4 authority status。
- 核对 AI-PM 当前 /mcp tool inventory、permission map、human-only confirm/veto、REST proposal attribution。
- 核对 MCP、SEM、Runner 的职责边界。
- 核对 Task claim/lease、Run context、progress、result submission、proposal-only knowledge write 的授权与审计。
- 复核历史安全审查结论和跟进项。

## Non-goals
不开始 MCP roadmap Phase 2 或后续阶段；不迁移/删除 AI-PM 现有 /mcp；不更改权限、身份、凭据、上游 API 或部署；不创建生产凭据，不做外部 Harness 灰度。

## Initial evidence
- smark-mcp README 明确称仓库尚无实现代码，当前为 V1.0 架构设计集。
- Roadmap 明确声明各阶段仅为提案，文档本身不授权开工。
- Phase 3 依赖 AI-PM G-1 REST faces 与 G-2 auth pass-through；Phase 4 依赖 G-4 authority status API。
- Roadmap 声明迁移期间 AI-PM /mcp 继续服务 desktop agents 与 Runner，直到 Phase 7 migration review；不做 flag-day，也不在此计划迁移 Runner。
- MCP 当前有多个 Open Draft PR，涉及安全审查、架构决策和阶段审查。

## Deliverables
MCP PR/architecture/security status matrix；AI-PM tool inventory and permission matrix；G-1/G-2/G-4 dependency gap map；human-only approval/identity attribution/project isolation/Run authorization test matrix；coexistence and staged acceptance recommendation。

## Acceptance
区分架构提案、独立审查、批准决策和可执行代码；写工具有 fail-closed 权限归属和人类确认边界证据；Agent 身份不能冒充人类审批者；明确旧 /mcp 共存迁移边界；调查不构成 Phase 2 实现授权。

## Dependencies
DEV-TASK-002 SEM；DEV-TASK-003 Runner；DEV-TASK-004 Artifact。
