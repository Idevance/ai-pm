# PDO-F07：多电脑并行、单电脑单任务执行策略

- 状态：**用户确认的产品/调度不变量；实现映射与跨仓验收待完成**
- 决策日期：2026-12-03
- 适用范围：AI-PM Planner/Scheduler、SEM、Runner Supervisor、AI Agent 执行环境
- 关联审计：`docs/audit/pdo-2026-12-03/PDO-00-CURRENT-STATE-AUDIT.md` §PDO-F07

## 1. 产品目标

用户拥有多台安装 AI Agent 的电脑。AI-PM 统一规划和调度，使不同电脑并行开发；**每台电脑同一时刻只执行一个 Task/Execution**。

目标是提高整个电脑集群的有效并行交付吞吐量，而不是让单台电脑同时运行多个任务。

## 2. 已确认不变量

1. 每个稳定 Computer 身份最多拥有一个活动 Execution。
2. 活动额度覆盖从执行资源被接受/预留开始，到 Harness 已可靠终止、资源释放且完成必要对账为止；Task 业务状态终态本身不自动证明进程已停止。
3. 同一 Computer 安装多个 Agent Provider、CLI 或模型，不增加并发额度；Provider/Agent profile 只是执行能力参数。
4. 不同 Computer 可以并行执行不同的 Ready 且已授权 Task，仍受 Task DAG、项目配额、权限、仓库冲突和集成策略约束。
5. 同一 Task 的重试/重复执行必须走 AI-PM 的 Run/Retry/Generation 规则；重复消息不能产生第二个本机进程。
6. Runner 断连、心跳丢失、SEM 重启、资源遥测过期均不能证明 Harness 已终止；执行状态不确定时必须隔离该 Computer，禁止向其派发新任务。
7. 只有可靠终止/清理证据与执行账本对账满足释放策略后，Computer 才恢复可调度。

## 3. 身份模型

| 概念 | 定义 | 不能混淆为 |
|---|---|---|
| Computer / Device | 稳定的物理或虚拟电脑注册身份，是单任务并发额度的作用域 | TCP/WSS connection、boot_id、Runner process |
| Runner | 连接 SEM、负责本机执行监督的服务实例 | Computer 本身；同一 Computer 可能存在重启或多实例注册 |
| Runner boot / connection | Runner 的启动周期/当前连接 | 稳定 Computer 身份 |
| Execution | 一次任务执行尝试，由 AI-PM 分配不透明 ID，SEM 管理交付与基础设施生命周期 | Task ID、Runner ID |
| Harness / Agent process | 本机实际运行的 Agent 进程 | SEM 的 transport ACK 或业务 Task 完成 |
| Provider / Agent profile | Codex、Claude Code 等工具和配置 | 独立 Computer 或并发 Slot |

Computer identity 的生成、注册认证、重装/迁移、轮换、退役及多 Runner 归属策略仍需在实现映射中明确。不得用不稳定连接 ID 替代稳定 Computer identity。

## 4. 职责边界

- **AI-PM**：维护 Project/Task/Run/依赖/授权；选择业务上可并行的候选任务；制定优先级、公平性、项目级并发配额；接收 SEM 基础设施结果并决定业务重试/人工介入。
- **SEM**：在选择具体 Computer/Runner 时执行原子 Computer 单任务额度预留；同一 Computer 已有活动或不确定 Execution 时拒绝新派发；维护执行交付、绑定 epoch、释放与不确定状态账本。
- **Runner Supervisor**：本机最多启动一个受管 Harness；报告精确进程身份/退出/清理事实；重复 delivery 必须幂等；无法证明旧进程停止时不启动新进程。
- **Harness / Agent**：仅执行本次授权 Task，通过 AI-PM MCP 读写业务状态；不能自行领取下一项 Task 或绕过 AI-PM 调度。

若未来部署拓扑证明一台 Computer 必定只有一个 Runner，SEM 仍应以稳定 Computer identity 为规范作用域；Runner ID 可以作为其当前执行端映射，但不得默认为等价，除非注册协议强制并验证一对一关系。

## 5. 调度语义

1. Planner/Scheduler 先根据 DAG、Task Ready、授权、优先级和项目配额生成可派发候选。
2. SEM 选择可用 Computer/Runner，并在单一原子操作中确认 Computer 无活动/不确定 Execution 后预留额度。
3. 一个 Computer 的预留成功后才允许交付对应 Execution；重复请求复用同一 execution_id/idempotency key，不创建第二个进程。
4. 不同 Computer 可并行接受不同候选 Task。
5. 如果所有 Computer 都忙、离线、资源 unknown 或被隔离，任务留在队列等待，不得通过同机多槽位“提高利用率”绕过产品策略。
6. 资源感知可以用于选择/拒绝新任务，但 CPU、内存、磁盘采样不能代替进程退出证据，也不能释放单任务额度。

## 6. 失败与恢复

- Runner/Computer 断连：标记执行基础设施状态 uncertain，Computer 保持占用/隔离。
- Runner boot_id 变化：重新盘点活动进程并与 SEM 执行账本对账；不能因新 boot_id 自动清空旧 Execution。
- Harness 进程自然退出或异常退出：Runner 报告精确 process identity、exit code、observed_at；SEM 上报事实，AI-PM 决定 Task 结果/重试。
- AI-PM 业务 Task 已完成但 Harness 仍在清理：Computer 仍不可调度，直至可靠清理完成。
- SEM 释放消息重复/迟到：按 execution_id + generation/epoch 幂等与 fencing；旧 generation 的 release 不得影响新执行。
- 释放结果未知：保持额度，不得乐观释放并重派。

## 7. 历史 ADR 处理

ADR-SEM-26《Runner 资源感知与同机并发调度》已标记为 Historical — Not an Implementation Contract。其同机多任务目标不属于当前产品要求，也不构成放宽单机单任务约束的依据。其 CPU/内存/磁盘资源观测、资源安全余量等思想仅可在不违反单机单任务不变量的前提下作为 Runner 选择信号。

## 8. 实施前必须完成的证据核验

- AI-PM migration 0053 唯一索引的真实 DDL、谓词、键列及覆盖状态；`lease_client_id` 的创建、刷新、撤销和稳定性。
- AI-PM SEM dispatch 路径中，Run 与 SEM execution_id 的映射及是否绕过现有 per-device 唯一约束。
- SEM 当前代码是否实现 Computer 级原子唯一预留；若只有 runner_id 级预留，验证同一 Computer 多 Runner 注册是否可能绕过。
- Runner Supervisor 的本机进程互斥、重复 delivery、进程身份、退出证据和 orphan reconciliation。
- SEM DB 的活动/不确定状态恢复、释放幂等、generation fencing、重启恢复。
- 部署清单中 Computer ↔ Runner ↔ Agent Provider 的真实映射和当前并发配置。

## 9. 非目标与实施限制

- 不支持同一 Computer 同时执行多个 Task。
- 不因多安装 Agent Provider 而建立多 Slot。
- 不重建 Task、Run、DAG、Lease 或第二套业务状态机。
- 本文是调度产品不变量，不代表实现已满足；不授权删除/修改唯一索引、迁移数据库或启动多 Agent 并行功能。所有修复需在证据核验后另行拆分评审。
