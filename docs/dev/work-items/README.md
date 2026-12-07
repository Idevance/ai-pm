# Work Items

本目录保存 AI-PM 自身开发 Work Item 的索引和关系说明。Work Item 是统一领域对象注册、关系和 Activity 层，不是 Goal 的替代品，也不是多个 Task 的父容器。Requirement、Task、ADR 等仍保留各自独立领域对象与生命周期；Work Item 通过 typed relations 建立关联。不要为了目录组织而重复创建数据库 Work Item，或假设 Markdown 文件就是运行时 Work Item 实体。初始阶段仅维护索引/引用，具体 Work Item 由 Planner 在识别出适当领域对象后登记。

## Proposed Work Items

- [DEV-WI-001 — Conversation-to-Work Intelligence](DEV-WI-001-conversation-to-work-intelligence.md) — 关联 DEV-REQ-001，组织对话理解、来源追踪、对象提取与人工治理能力的调查和设计工作。
- [DEV-WI-002 — Repository and Task Workspace Lifecycle](DEV-WI-002-repository-workspace-lifecycle.md) — 关联 DEV-REQ-002，组织 Repository / Worktree 生命周期及 Runner 授权回收机制的调查和设计工作。

Work Item 是关联与活动聚合层，不是 Task 父容器；上述记录当前为 Proposed。
