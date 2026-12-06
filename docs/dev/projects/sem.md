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

`Discovery in progress`. SEM README 当前称架构迁移中，未声明生产实现完成；Platform↔SEM 使用版本化 HTTP/HTTPS，SEM↔Runner WSS 延后到 SEM 2.0 评估。当前有多个 Open Draft PR，涵盖 Runner Data Channel、Identity 和单机单执行。AI-PM manifest 声明 sem-sdk/protocol 0.1（kellnr）。这些是初步默认分支/manifest 证据，不代表 E2E 已完成。详见 DEV-TASK-002。

## Evidence / Follow-up

- DEV-GOAL-001 / DEV-TASK-002
- 关键待核验：PR 冻结/批准状态、SDK 实际解析与发布版本、Runner 双边协议、进程退出回调、唯一执行权与 fencing、取消/恢复 E2E。
