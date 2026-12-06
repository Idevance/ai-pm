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

`Discovery in progress`. Windows main @ 1203a07 的 REWRITE-01 本地 Supervisor/Job Object 基础已成形，但无 WindowRunner.Sem 项目，连接占位仍显示 WSS 未实现；identity R2 分支 @ da5e49b 有客户端库但未接入宿主，且无 PR。Linux main @ 0e13568 无 daemon/identity client，process core 非 production-ready；identity R2 分支 @ 7d90146 仍未接入 daemon。两端都没有 HTTP Data Channel client。详见 DEV-TASK-003。

## Evidence / Follow-up

- DEV-GOAL-001 / DEV-TASK-003
- 当前 gates：SEM Data Channel 冻结与 R3；Windows identity host wiring；Linux daemon + launch-before-exec + cgroup v2/systemd recovery；双端 Data Channel clients；单机唯一执行权、取消、退出、uncertain 和重启恢复 E2E。
