# DEV-TASK-003 — Windows / Linux Runner 集成现状调查

- Goal: DEV-GOAL-001
- Project: Runner
- Type: DISCOVERY
- Status: In progress
- Authorization: 已授权只读现状调查；不包含跨仓实现、合并、发布或部署。

## Objective
分别核实 Windows 与 Linux Runner 的本地执行监督成熟度，并确定它们与 SEM 当前正式协议、AI-PM 授权/Run 绑定及 MCP Harness 引导契约的兼容程度。

## Scope
- 分别核对两个仓库默认分支、HEAD、Open PR、CI、测试、构建和平台验证。
- Windows：WPF Desktop Agent、Supervisor、Job Object、进程生命周期、journal、密钥存储、单机单执行。
- Linux：process core、systemd、cgroup v2、launch-before-exec barrier、journal、重启恢复和单机单执行。
- 对照 SEM 当前 HTTP Runner Data Channel / identity contracts，核实 Windows 文档中的 WSS 是否过期。
- 对照 AI-PM legacy ai-pm-runner，核实复用/退役策略，避免两套执行权并存。
- 核实 MCP bootstrap 与授权凭据边界，验证 Run/Task/Runner/epoch 绑定。
- 建立平台能力差异和共同验收矩阵。

## Non-goals
不实现 Runner 协议客户端；不改动执行监督代码；不合并/关闭 PR；不发布安装包；不以本地测试通过宣称端到端完成。

## Initial evidence
- Windows README 声称 REWRITE-01 已实现，232 项测试通过；SEM enrollment/WSS 与 AI-PM delegated-grant 仍 gated。
- Windows plan.md Phase 4 仍按 WSS 描述，与 SEM 当前 README 的 HTTP/HTTPS 方向冲突。
- Linux README 称 standalone process core 本身尚非 production-ready；systemd/cgroup 恢复闭环仍待完成。
- Linux plan.md 将 identity client 暂停在协议评审，dispatch integration 阻塞于独立执行协议；cgroup containment 与 daemon 恢复仍是关键门槛。
- 两个 Runner 仓库当前没有 Open PR；不代表没有本地或未推送工作。

## Deliverables
Windows/Linux implementation and validation matrix；SEM protocol compatibility matrix；legacy AI-PM Runner coexistence/retirement evidence；process safety/fencing/cancellation/crash-recovery matrix；platform-specific blockers and unified E2E acceptance proposal。

## Acceptance
区分本地 supervisor 完成、SEM 双边协议接入、AI-PM 授权接入和真实 E2E；每个平台有可追溯测试/CI/真实机器证据；证明单机单执行和 uncertain-state quarantine；协议冻结前不提出协议实现变更。

## Dependencies
DEV-TASK-002 SEM；DEV-TASK-006 MCP。
