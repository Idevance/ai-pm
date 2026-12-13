# DEV-TASK-003 — Windows / Linux Runner 集成现状调查

- Goal: DEV-GOAL-001
- Type: DISCOVERY
- Status: Active
- Priority: P0 (integration planning prerequisite; not a product-severity classification)
- Created: 2026-12-07
- Execution mode: AI-led, read-only investigation
- Agent Role: AI Project Manager / AI Planner
- Agent Instance: No specialist implementation Agent assigned
- Evidence report: docs/dev/reports/DEV-TASK-003-runner-integration-discovery-2026-12-07.md

## Objective

分别核实 Windows 与 Linux Runner 默认分支、身份客户端分支、Supervisor/进程隔离/恢复能力和 SEM Data Channel 接入状态，确认两端能否消费同一协议并形成可靠的单机唯一执行权闭环。

## Scope

1. 核对 Windows Runner main 与 identity R2 branch 的代码、架构文档、测试和 CI 证据。
2. 核对 Linux Runner main 与 identity R2 branch 的代码、架构文档、cgroup/systemd/launch barrier、测试和 CI 证据。
3. 核对两端 SEM identity 客户端是否进入宿主进程、daemon、桌面 UI 或 operator entry point。
4. 核对 Data Channel session/heartbeat/resource/poll/receipt/observation/release 客户端是否存在。
5. 对照 SEM Data Channel HTTP V1、identity lifecycle、shared fixtures、origin/transport policy 和协议文档。
6. 核对各分支是否已创建 PR、是否独立审查、是否合并；不得把分支实现当作默认分支能力。
7. 建立 Windows/Linux 能力差异、共同阻断、单机槽位和进程退出证据验收矩阵。

## Non-goals

- 不修改 Windows/Linux/SEM/AI-PM 源代码、CI、配置、协议或测试。
- 不创建/更新/合并/关闭 Runner 仓库 PR，不改变任何分支。
- 不部署 daemon、安装服务、启动 Harness 或操作真实执行环境。
- 不将 process core、身份库或 SEM server-side test harness 描述为生产级完整 Runner。
- 不假定旧 WSS 计划仍是当前 V1 方向。

## Inputs

- luqizheng/smark-window-runner main、identity V1/R2 branches。
- luqizheng/smark-linux-runner main、identity V1/R2 branches。
- luqizheng/smark-sem main、Data Channel PR #23/#24/#28 和联合审查材料。
- luqizheng/ai-pm master 的 SEM dispatch/claim/release/sync 逻辑。
- DEV-TASK-002 的 SEM 协议与审查结论。

## Deliverables

1. Windows Runner 默认分支与身份 R2 分支的成熟度/集成差距报告。
2. Linux Runner 默认分支与身份 R2 分支的成熟度/集成差距报告。
3. 双端协议一致性、shared fixtures 和 transport/origin parity 证据。
4. 单机唯一执行权、进程退出、uncertain/quarantine、恢复和取消验收矩阵。
5. 双端尚需实现的 bounded Task 候选及依赖；不自动授权实施。

## Acceptance criteria

- 对每个 Runner 分开列明 main 与未合并分支 HEAD。
- 清楚标明 identity client、data channel client、host/daemon wiring 的分别状态。
- 区分单元测试、mock 测试、真实机器测试、SEM test harness 和真实端到端测试。
- 核对 Windows Job Object 与 Linux cgroup v2/systemd 的实际完成程度。
- 证明或明确无法证明一台 Computer 只有一个有效执行者。
- 明确列出取消、进程退出、重启恢复和不确定状态保持的证据缺口。
- 全程只读，不越权修改任何项目仓库。

## Authorization

本 Task 属于 DEV-GOAL-001 已授权的跨项目调查和规划范围。授权仅覆盖只读检索、代码/文档分析、测试与 CI 证据核对、报告编写和建议；不包含代码实现、协议冻结、合并、部署、发布或真实机器操作。

## Initial findings

- Windows main HEAD: 1203a07472177485f56e3d086225e2fc8f06b460; README reports REWRITE-01 and 232 tests, but the main branch has no WindowRunner.Sem project and its connection placeholder remains offline/WSS-not-implemented. Its SEM integration document still describes the superseded WSS plan.
- Windows identity R2 branch: feat/windows-sem-identity-r2 @ da5e49b4f38572e6824af274d584396508597ea0; identity library exists but review marks WIN-R2-01: not wired into any host process. No PR was created; SEM report attributes PR creation failure to token permissions. No Data Channel client exists.
- Linux main HEAD: 0e135683adf4744a845b8d80a33857c07287e264; no daemon or src/sem_identity on main. Process core is explicitly not production-ready; LNX-07 launch-before-exec/cgroup integration and LNX-06 Data Channel dispatch remain incomplete.
- Linux identity R2 branch: feat/linux-sem-identity-r2 @ 7d90146a6a59dfe15725462db3d51c875b648891; identity client library exists but is not wired to a daemon; no Data Channel client. No PR was created.
- The cross-repository R2 report records shared identity fixture parity and HTTP origin/transport parity on R2 branches, but explicitly says Runner Data Channel clients do not exist.

## Execution log

### 2026-12-07 — Windows/Linux branch and code inspection
- Verified default branch HEADs and feature branch HEADs.
- Read Windows main README, implementation plan, SEM integration document and Supervisor/state-store code.
- Read Linux main README/plan and process/cgroup/supervisor source.
- Read SEM R2 cross-repository and final acceptance reports plus Runner R2 security reviews.
- Verified Linux R2 branch CI run 47535796118 succeeded; no workflow run was returned for the exact Windows R2 HEAD in the queried event.
- No source branch or PR was changed.

## Completion

Do not mark complete until both Runners have a reviewed host integration path, a ratified Data Channel client, and real end-to-end failure/recovery evidence.

## Dependencies

- DEV-TASK-002 — SEM identity and Data Channel contract.
- DEV-TASK-006 — MCP bootstrap and delegated Harness authorization boundary.
