# Project: Runner

- Project key: `runner`
- Repositories:
  - Windows: [luqizheng/smark-window-runner](https://github.com/luqizheng/smark-window-runner)
  - Linux: [luqizheng/smark-linux-runner](https://github.com/luqizheng/smark-linux-runner)
- Initial default branches: `main` (GitHub 元数据已核验)
- Relationship: SEM 管理下的跨平台执行端项目

## Project Boundary

Runner 是一个统一管理项目，Windows 与 Linux 是两个独立执行端仓库，不应误登记为两个业务 Project。它们仍需分别跟踪代码、PR、CI、版本和平台特定能力。

## Purpose

在受控执行环境中承接 SEM 授权的执行工作，并向 SEM 提供可核验的执行状态、进程生命周期和结果证据。

## Integration Boundaries

- Runner 不拥有 AI-PM 的 Task / Run 业务状态或授权决策。
- Runner 只能执行来自受信任 SEM 路径的授权请求；执行身份、租约/代际、取消和恢复必须有明确契约。
- Windows 与 Linux 实现可以不同，但协议语义、状态和安全边界必须一致。
- 不得仅凭本地 Supervisor 测试或 README 声明推断 SEM 端到端链路已完成。

## Current Status

`Discovery in progress`. Windows README 报告 REWRITE-01 已完成且 232 项测试通过，但 SEM enrollment/transport 与 AI-PM delegated-grant 仍 gated；其 plan 仍按 WSS 描述，与 SEM 当前 HTTP/HTTPS 方向不一致。Linux README 明确 process core 单独尚非 production-ready；plan 中 cgroup containment、daemon 恢复和 dispatch 接入仍有阻断。两个 Runner 仓库当前无 Open PR。详见 DEV-TASK-003。

## Evidence / Follow-up

- DEV-GOAL-001 / DEV-TASK-003
- 关键待核验：HTTP Data Channel / identity 双边兼容、Windows 文档更新、Linux cgroup v2 执行隔离、AI-PM legacy Runner 共存/退役、Run 授权绑定和故障注入 E2E。
