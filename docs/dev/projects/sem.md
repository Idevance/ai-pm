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

`Discovery in progress`. SEM main @ 4c4bce7 描述架构迁移中，身份 HTTP 通道已实现/测试但不构成生产安全声明。Runner Data Channel V1 已批准 HTTP 方向，但 PR #23/#24/#28 仍为 Open/Draft；PR #28 R2 CI 通过，尚无独立 R3 review，且未 wire-freeze。R2 联合报告明确 Windows/Linux Data Channel 客户端不存在。TLS/mTLS 不在 V1 范围；内部 HTTP 风险需按协议记录。详见 DEV-TASK-002。

## Evidence / Follow-up

- DEV-GOAL-001 / DEV-TASK-002
- 当前 gates：PR #28 R3 独立复审；Data Channel §14 Owner items；PR #9 单机槽位语义；PR #33 revoke/re-enrollment R6 与 IDL-OD-08；Windows/Linux 客户端和真实 E2E；AI-PM submit/claim 并发竞态复现。
