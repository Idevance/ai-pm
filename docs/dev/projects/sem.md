# Project: SEM

- Project key: `sem`
- Repository: [luqizheng/smark-sem](https://github.com/luqizheng/smark-sem)
- Initial default branch: `main` (GitHub 元数据已核验)
- Relationship: AI-PM 的执行管理与基础设施集成项目

## Purpose

提供独立的执行基础设施与执行消息/调度能力。SEM 与 AI-PM 之间的责任边界、协议版本、执行权威和 Runner 管理必须以双方当前正式契约为准。

## Integration Boundaries

- AI-PM 保持 Goal、Requirement、Task、Run、授权、交付和验收等业务权威。
- SEM 负责其正式契约范围内的基础设施派发与执行协调，不得产生第二套 Task/Run 业务状态权威。
- Runner 具体执行能力与 SEM 协议必须双边核对；不能将协议草案或旧 WSS 目标视为当前实现。
- 执行切换必须证明单一执行权、fencing、取消、恢复和失败隔离。

## Current Status

`Not yet assessed`. 本登记不代表 SEM 与 AI-PM 已完成端到端集成。当前协议、默认分支 HEAD、PR、CI、部署版本及实际执行链由 DEV-TASK-001 继续调查。

## Evidence / Follow-up

- DEV-GOAL-001 / DEV-TASK-001
- 待补充：当前正式协议与版本、AI-PM adapter 兼容性、端到端执行证据、故障恢复测试。
