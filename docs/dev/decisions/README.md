# Development Decisions

记录 AI-PM 自身开发过程中的执行与管理决策，例如计划排序、任务拆分、资源分配、风险响应和工作流调整。

凡涉及正式产品语义、领域模型或系统架构的决策，必须走既有架构治理流程并写入 docs/architecture/；本目录只记录过程引用和执行影响，不另立平行架构权威。

## Owner-confirmed working directions (formal approval pending)

- [DEV-DECISION-001 — Conversation as a Source of Governed Work](DEV-DECISION-001-conversation-to-work-intelligence.md) — Conversation 是工作上下文来源，不是 Task；AI-PM 应识别带来源的类型化候选对象。
- [DEV-DECISION-002 — Repository Reuse, Task Worktree Isolation and Authorized Cleanup](DEV-DECISION-002-repository-workspace-lifecycle.md) — 复用 Repository Clone、Task 独立 Worktree；AI-PM 授权回收，Runner 执行并验证。

这些记录是开发管理层的工作方向，不替代正式产品/架构审批，也不授权实现或破坏性操作。
