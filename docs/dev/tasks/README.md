# Tasks

本目录保存 AI-PM 自身开发 Task 的执行契约和状态记录。

每个 Task 至少说明：Task ID、关联 Goal / Requirements / Work Items、一级类型、目标、范围/非目标、输入上下文、来源及约束、交付物、验收条件、依赖、风险、影响和可逆性、授权来源、允许工具/操作、禁止事项、Agent Assignment、执行状态、验证证据和审查结果。

Task 一级类型：DISCOVERY、ANALYSIS、DESIGN、IMPLEMENTATION、VALIDATION、REVIEW、DOCUMENTATION、OPERATION。Task 可含多个步骤；只有可独立分派/负责/验收或有独立生命周期时才拆分。Task 自动创建仅限明确授权范围。当前不预先生成实现 Task。

## Active Tasks

- [DEV-TASK-001 — AI-PM 当前状态与差距调查](DEV-TASK-001-current-state-discovery.md) — DISCOVERY；当前进行中。
- [DEV-TASK-002 — SEM 集成现状调查](DEV-TASK-002-sem-integration-discovery.md) — DISCOVERY；初步调查报告已完成，R3/Owner gates 待处理。
- [DEV-TASK-003 — Windows / Linux Runner 集成现状调查](DEV-TASK-003-runner-integration-discovery.md) — DISCOVERY；初步调查报告已完成，Runner host/Data Channel E2E 待处理。
- [DEV-TASK-004 — Artifact 集成与交付链调查](DEV-TASK-004-artifact-integration-discovery.md) — DISCOVERY；进行中。
- [DEV-TASK-005 — LMMS SDK / 服务集成调查](DEV-TASK-005-lmms-integration-discovery.md) — DISCOVERY；进行中。
- [DEV-TASK-006 — MCP 接入、安全与结果交付调查](DEV-TASK-006-mcp-integration-discovery.md) — DISCOVERY；进行中。

## Proposed Tasks

- [DEV-TASK-007 — SEM submit / Run claim 并发竞态确定性复现](DEV-TASK-007-sem-submit-claim-race-validation.md) — VALIDATION；test-only 实现已提交，等待 PostgreSQL CI 验证。

DEV-TASK-001..006 为调查/规划任务，不授权关联仓库实现。DEV-TASK-007 已获 test-only 授权；生产实现仍需独立 Task 和授权。
