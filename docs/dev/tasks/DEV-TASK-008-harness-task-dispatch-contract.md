# DEV-TASK-008 — 建立 Harness Task 派发契约标准

- Status: Documentation implemented in PR; pending independent review and integration
- Goal: DEV-GOAL-001
- Task Type: DOCUMENTATION
- Owner: AI Project Manager (documentation coordination)
- Target repository: https://github.com/luqizheng/ai-pm
- Branch: `docs/harness-task-dispatch-contract`
- Base: `master` @ `1efa1822ed5d886ec256ebcc72da36d712efa2e7`

## Objective

将已由项目负责人认可的 Harness 执行提示词结构沉淀为 AI-PM 自身开发管理的正式文档标准，使外部 Harness 接收的任务具备统一、完整、可授权、可执行、可验证和可审查的 Task 契约。

## Context

2026-12-07，项目负责人认可在 DEV-TASK-007（SEM submit / Run claim 竞态验证）中使用的 Harness Task 派发结构可作为 AI-PM 外部任务派发的标准格式，并明确要求记录入仓库。原始任务记录及执行报告见标准文档 §7。

现有开发管理规则已要求 Task 包含目标、范围、输入、约束、验收、交付和授权。本 Task 将其细化为面向 Harness 的派发结构与可复用模板。

## Scope

### In scope
- 新增 `docs/dev/standards/harness-task-dispatch-contract.md`。
- 在 `docs/dev/README.md` 登记 standards 目录职责。
- 在 `docs/dev/tasks/README.md` 登记本 Task。
- 明确 Harness 执行、AI-PM 管理/协调、独立 Reviewer 验收及人类审批之间的责任边界。
- 提供跨 Task Type 可复用的标准模板。

### Out of scope
- 修改根目录 `AGENTS.md` 或产品/架构文档。
- 修改 AI-PM 产品代码、数据库、API、MCP 或 Runner。
- 实现运行时 Task dispatch 功能。
- 授权任何业务实现、PR 合并、部署或发布。
- 修改 DEV-TASK-007 的执行范围或生产代码。

## Inputs and Constraints

- `AGENTS.md`，尤其是 AI-PM 外部 Agent 调度定位及自身开发工作方式。
- `docs/dev/README.md`
- `docs/dev/operating-model.md`
- `docs/dev/tasks/README.md`
- 项目负责人认可的 DEV-TASK-007 Harness Task 格式。

本标准是开发管理实践规范，不代表完整 AI-PM Runtime 已经实现。Task 文件和派发提示词本身不能扩大授权；Harness 不得自行批准架构决策、权限提升或最终验收。

## Authorization

项目负责人于 2026-12-07 明确要求“请写入仓库”，授权范围限于本 Task 所列开发管理文档新增/索引更新。

## Deliverables

1. `docs/dev/standards/harness-task-dispatch-contract.md`
2. 本 Task 执行记录。
3. 更新 `docs/dev/README.md` 和 `docs/dev/tasks/README.md` 索引。

## Acceptance Criteria

| ID | Criterion | Verification |
|---|---|---|
| A | 标准明确 Task 信息、目标、输入、范围、授权边界、执行计划、验收、证据、交付报告和后续流程 | 检查标准文档章节 |
| B | 标准包含可复制的 Harness Dispatch Template | 检查模板完整性 |
| C | 明确 Harness 不得自行扩大授权，执行报告不等于独立验收 | 检查责任和授权条款 |
| D | 覆盖八类 Task Type 的差异化要求 | 检查 Tailoring by Task Type |
| E | docs/dev 与 tasks 索引已更新 | 检查索引链接 |
| F | 变更严格限于开发管理文档 | 检查 PR changed files |
| G | Markdown 结构、链接和 diff 无明显问题 | Markdown/diff 检查及 Reviewer 检查 |

## Execution Plan

1. 从当前 master 基线创建独立文档分支。
2. 阅读并遵循根目录 AGENTS.md、docs/dev README 和 Operating Model。
3. 新增 Harness Task 派发标准与可复制模板。
4. 更新开发管理目录说明和 Task 索引。
5. 检查变更文件、链接、章节和授权措辞。
6. 提交独立 PR，保持未合并状态，交由独立 Reviewer 检查。

## Allowed Operations

- 读取本仓库管理文档。
- 在本 Task 指定的 docs/dev 文档范围内新增或更新 Markdown。
- 创建文档分支、提交文档变更并创建 PR。

## Prohibited Operations

- 修改任何业务/产品源代码、测试、数据库、API、MCP、Runner 或正式架构决策。
- 修改根目录 AGENTS.md。
- 合并 PR、部署、发布。
- 以本 Task 为由扩大到其他文档体系或产品流程实现。

## Stop Conditions

若发现需要改变现有正式架构、授权模型、Task 领域契约或根目录规则才能完成，应停止并提交问题，不自行扩展范围。

## Delivery and Review

- Deliverables are submitted through the documentation PR.
- Independent Reviewer checks consistency with AGENTS.md and docs/dev/operating-model.md, scope compliance, completeness and clarity.
- Human retains final acceptance and any required approval.
- This Task does not authorize merge; merge follows the repository's normal review/approval process.

## Execution Log

- 2026-12-07: Created branch from master `1efa1822ed5d886ec256ebcc72da36d712efa2e7`.
- 2026-12-07: Added the Harness Task Dispatch Contract and reusable template; updated docs/dev and Task indexes.
- 2026-12-07: Opened Draft PR [#40](https://github.com/luqizheng/ai-pm/pull/40); independent review pending.
