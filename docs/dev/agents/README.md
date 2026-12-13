# Agent Roles and Assignments

本目录定义 AI-PM 自身开发过程中使用的 Agent 职责契约和实际工作分配。role-catalog.md 是角色清单；roles/ 保存角色定义；assignments/ 保存 Task 到外部 Agent Instance 的实际分配。

Role 是职责契约，不意味着要实现独立 Agent、微服务、模型或 Harness。Agent Instance 是实际外部工具/会话。Assignment 将 Role、Task、Instance、授权和执行窗口绑定。同一 Instance 可承担多个 Role；同一 Role 可由多个 Instance 承担。专业工程执行遵循根目录 AGENTS.md 第 8 条。
