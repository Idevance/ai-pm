# Tasks

本目录保存 AI-PM 自身开发 Task 的执行契约和状态记录。

每个 Task 至少说明：Task ID、关联 Goal / Requirements / Work Items、一级类型、目标、范围/非目标、输入上下文、来源及约束、交付物、验收条件、依赖、风险、影响和可逆性、授权来源、允许工具/操作、禁止事项、Agent Assignment、执行状态、验证证据和审查结果。

Task 一级类型：DISCOVERY、ANALYSIS、DESIGN、IMPLEMENTATION、VALIDATION、REVIEW、DOCUMENTATION、OPERATION。Task 可含多个步骤；只有可独立分派/负责/验收或有独立生命周期时才拆分。Task 自动创建仅限明确授权范围。当前不预先生成实现 Task。

## Proposed Tasks

### Conversation-to-Work Intelligence

- [DEV-TASK-010 — Investigate Current Conversation-to-Work Capabilities](DEV-TASK-010-conversation-to-work-discovery.md) — DISCOVERY；只读调查现有能力与差距。
- [DEV-TASK-011 — Design the Conversation-to-Work Intelligence Model](DEV-TASK-011-conversation-to-work-design.md) — DESIGN；依赖 DEV-TASK-010，形成待审批设计。

### Repository and Task Workspace Lifecycle

- [DEV-TASK-012 — Investigate Current Repository and Workspace Lifecycle](DEV-TASK-012-workspace-lifecycle-discovery.md) — DISCOVERY；跨相关仓库只读调查。
- [DEV-TASK-013 — Design Repository and Task Workspace Lifecycle](DEV-TASK-013-workspace-lifecycle-design.md) — DESIGN；依赖 DEV-TASK-012。
- [DEV-TASK-014 — Design Runner Cleanup Authorization and Protocol](DEV-TASK-014-runner-cleanup-contract-design.md) — DESIGN；依赖 DEV-TASK-012/013。

### SEM Submit / Run Claim Race

- [DEV-TASK-007 — SEM submit / Run claim 并发竞态确定性复现](DEV-TASK-007-sem-submit-claim-race-validation.md) — VALIDATION；test-only 实现及独立审查已通过；生产修复需独立 Task 和授权。

以上 Proposed Task 尚未派发。DEV-GOAL-001 当前授权允许调查与规划；每个 Task 的实际执行仍须遵守其明确的范围、仓库访问权限和 Harness 派发契约。没有创建实现 Task，也没有授权代码、协议、数据库或跨仓库变更。

### SEM Submit / Run Claim Race

- [DEV-TASK-016 — Fix SEM Submit / Run Claim Concurrency Race](DEV-TASK-016-sem-submit-claim-race-fix.md) — IMPLEMENTATION；修复 `sem_request_id` 派发预留与 Model A/B Claim fencing，并验证失败重试与取消补偿。

### SEM Reservation Liveness and Cross-Repository Idempotency

- [DEV-TASK-020 — Verify AI-PM ↔ SEM Idempotency Semantics](DEV-TASK-020-ai-pm-sem-idempotency-discovery.md) — DISCOVERY；只读核实 AI-PM 与 smark-sem 的 request ID / 幂等重试契约，处理 DEV-TASK-017 O-1；完成，结论 `SAFE_WITH_CONSTRAINTS`。
- [DEV-TASK-019 — Design SEM Reservation-Window Liveness and Cancellation Semantics](DEV-TASK-019-sem-reservation-liveness-cancellation-design.md) — DESIGN；完成（2026-12-07，`DESIGN_COMPLETE_WITH_OPEN_DECISIONS`），报告 [docs/dev/design/DEV-TASK-019-sem-reservation-liveness-cancellation-design-2026-12-07.md](../design/DEV-TASK-019-sem-reservation-liveness-cancellation-design-2026-12-07.md)；建议拆提交面/取消面两个 IMPLEMENTATION Task，8 项 OPEN 待裁决。

## Existing Tasks

- [DEV-TASK-001 — AI-PM 当前状态与差距调查](DEV-TASK-001-current-state-discovery.md) — DISCOVERY；当前进行中。
- [DEV-TASK-002 — SEM 集成现状调查](DEV-TASK-002-sem-integration-discovery.md) — DISCOVERY；初步调查报告已完成，R3/Owner gates 待处理。
- [DEV-TASK-003 — Windows / Linux Runner 集成现状调查](DEV-TASK-003-runner-integration-discovery.md) — DISCOVERY；初步调查报告已完成，Runner host/Data Channel E2E 待处理。
- [DEV-TASK-004 — Artifact 集成与交付链调查](DEV-TASK-004-artifact-integration-discovery.md) — DISCOVERY；进行中。
- [DEV-TASK-005 — LMMS SDK / 服务集成调查](DEV-TASK-005-lmms-integration-discovery.md) — DISCOVERY；进行中。
- [DEV-TASK-006 — MCP 接入、安全与结果交付调查](DEV-TASK-006-mcp-integration-discovery.md) — DISCOVERY；进行中。

DEV-TASK-001 至 006 均为调查/规划任务，不授权关联仓库实现、PR 合并、发布或部署。
