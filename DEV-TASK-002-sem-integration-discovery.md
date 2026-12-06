# DEV-TASK-002 — SEM 集成现状调查

- Goal: DEV-GOAL-001
- Project: SEM
- Type: DISCOVERY
- Status: In progress
- Authorization: 已授权只读现状调查；不包含跨仓实现、合并、发布或部署。

## Objective
确定 AI-PM ↔ SEM 当前正式协议、SDK、服务实现和运行环境的真实状态，明确 SEM 执行基础设施边界与 AI-PM Task/Run/授权权威之间的接口。

## Scope
- 核对 SEM 默认分支、HEAD、Open PR、Draft 设计与实现差异。
- 核对 Platform↔SEM HTTP/HTTPS 协议、SDK、身份、签名、防重放、回调、Outbox/Inbox、幂等、release/fencing。
- 核对 SEM↔Runner 当前正式通信协议及与 Windows/Linux Runner 的兼容性。
- 核对数据库隔离、运行时角色、部署/镜像/发布和测试证据。
- 对照 AI-PM 当前 SEM adapter、migration、worker/outbox、Run 状态同步、取消和释放路径。
- 识别协议批准状态、未决决策、端到端证据缺口及安全审查状态。

## Non-goals
不实现协议或 SDK；不修改任何仓库代码、迁移或部署；不合并/关闭 PR；不将 Draft 设计视为已批准契约。

## Initial evidence
- SEM README 描述 Platform↔SEM 使用版本化 HTTP/HTTPS；SEM↔Runner WSS 延后至 SEM 2.0 评估。
- SEM README 明确称架构迁移中，尚未声明生产实现完成。
- SEM 有多个 Open Draft PR，涉及 Runner Data Channel、Runner Identity 和单机单执行策略。
- AI-PM Cargo.toml 声明 cognivance-sem-sdk / protocol 0.1（kellnr）；需核验 lockfile、发布和部署版本。
- AI-PM plan.md 记录 submit/poll/release 集成，但曾注明 SEM 服务尚无 Runner 执行引擎，需以当前代码复核。

## Deliverables
1. SEM PR / decision / protocol status matrix。
2. AI-PM↔SEM interface and ownership map。
3. State transition and failure/recovery matrix。
4. Bilateral compatibility and E2E evidence matrix。
5. Risks, blockers, unknowns and recommended next Tasks。

## Acceptance
结论标记 Master fact / Draft proposal / Reported validation / Unknown；关键状态流转有双边源文件或测试证据；明确唯一执行权、fencing、取消、进程退出、释放、恢复和重放行为；不得将调查视为实现授权。

## Dependencies
DEV-TASK-003 Runner；DEV-TASK-006 MCP。
