# PDO-00：AI-PM 研发组织现状审计报告

> 审计编号：PDO-00-AUDIT-2026-12-03  
> 仓库：`luqizheng/ai-pm`  
> 审计基准：`master @ 9f7da21e6aecec7915201c993b240d40f2f085b8`（2026-12-03）  
> 审计范围：Continuous Project Intelligence、Requirement/Module/Design/ADR/Version、Task Plan/DAG、Human Consultation/Approval、Planner/Scheduler、Agent/Runner/SEM、并行隔离与权威数据  
> 方法：Git tree、迁移、领域/应用代码、既有架构决策和实施验收文档静态核对  
> 状态：**静态审计完成；运行时/数据库/部署态核验待补**

## 1. 执行摘要

**结论：AI-PM 已有相当完整的项目研发管理与任务执行底座，但尚未形成用户所定义的 Continuous + Dynamic + Mixed 研发组织闭环。**

现有能力并非从零开始：

- Requirement、Design Revision、ADR、Implementation Baseline 已有正式模型与人类确认门。
- Task Plan / Task Plan Revision 已能承载 AI 任务拆解草案、审批、正式化和重拆 diff。
- Task Revision、Task Dependency DAG、依赖条件、环检测、并发建边保护和解锁事件已实现。
- Human Consultation、设计/ADR/基线/计划审批及 Task 状态人类门已有实现。
- Task / Run / Lease / Retry / Outbox / Runner / MCP 执行链已有相当多基础能力。
- SEM 已有资源感知 Runner 调度的批准架构决策。

主要缺口不在“再造 Task、DAG 或 Agent Runtime”，而在于把现有对象连接成持续演进的项目计划，并实现真正的动态规划与调度闭环。

**建议：PDO-01 不应新建 Task、DAG、审批或 Runner 子系统。第一批重点应是补齐领域语义和增量变更链路，并先解决下文列出的架构冲突。**

## 2. 审计结论矩阵

状态定义：
- **Implemented**：当前 master 可定位到实现代码/迁移。
- **Partial**：底层能力存在，但不满足 PDO 目标完整语义。
- **Design only / Runtime unverified**：有架构决策或设计文档，当前代码/部署实现未在本次审计中证实。
- **Gap**：未找到对应的正式领域模型或闭环实现。

| 能力 | 当前状态 | 代码/文档证据 | PDO 结论 |
|---|---|---|---|
| Project Conversation 持续存储 | Implemented | `crates/pm-application/src/ai_conversations.rs`；`migrations/0001_baseline.sql` 中 ai conversation schema | 复用 |
| Assistant 自动回复 | Partial | `crates/pm-ai/src/conversation_reply.rs`；worker 第七循环 | 有消费者，但代码默认开关 off；实际部署配置未核验 |
| 对话自动形成候选需求/变更并持续更新项目模型 | Partial | `crates/pm-ai/src/discovery_orchestrator.rs`、`docs/product/ai-pm-dialog-orchestration-design-v1.md` | 需补齐连续增量编排与来源追踪 |
| Requirement + Revision + 真人确认 | Implemented | `crates/pm-application/src/requirement.rs`；`requirement_traceability.rs`；`pm_requirements.rs` | 复用；核实正文权威落点 |
| Module 独立领域对象 | Gap | 未发现 Module 表/聚合根；设计内容的 `implementation_scope.modules` 是结构化字段/字符串 | 不应误把标签当模块模型 |
| Design Revision + Requirement 多对多 | Implemented | `migrations/0010_design_domain.sql`；`design.design_requirement` | 复用 |
| ADR 独立版本与审批 | Implemented | `design.adr` / `adr_revision` / `design_approval`；`crates/pm-application/src/design/approval.rs` | 复用 |
| Implementation Baseline | Implemented | `design.implementation_baseline`；`crates/pm-application/src/design/baseline.rs` | 复用，但不等同于通用产品 Release/版本实体 |
| Task Plan / Revision / 审批 / 正式化 | Implemented | `migrations/0011_task_plan_domain.sql`；`crates/pm-application/src/task_plan.rs` | 复用 |
| AI 任务拆解 | Partial | `crates/pm-ai/src/plan_decomposition.rs` | 以冻结实施基线为输入，产出 Draft Revision；不是持续动态规划 |
| Task Revision | Implemented | `migrations/0042_task_revision.sql`（当前已 squash 进 baseline）；`delivery.task_run.task_revision_id` | 复用 |
| Task Dependency DAG | Implemented | `crates/pm-application/src/task_dependency.rs`；`docs/tasks/ai-pm-task-dependency-v1.md` | 复用，不新建 DAG |
| Task Ready / Run Claim | Implemented | `command_executor/transition.rs`；`run_dispatch/claim.rs` | 复用；Ready 有明确真人门 |
| Human Consultation | Implemented | `migrations/0046_human_consultation.sql`；`crates/pm-application/src/human_consultation.rs` | 复用，但仅覆盖正式咨询/决策，不是通用人工工作队列 |
| Human Approval | Implemented | `design.design_approval`；`governance.review_approval`；`run_dispatch/policy.rs` | 复用，不能再建通用审批系统 |
| Dynamic Planner（事件触发重拆/影响分析/计划修订） | Gap / Partial | 现有 `plan_decomposition` 是基线驱动显式拆解；无完整事件驱动重规划闭环证据 | PDO 核心新增能力 |
| Dynamic Scheduler（跨 Task DAG、能力、优先级、配额动态调度） | Partial | TaskReady + Run Dispatch/Claim + SEM 资源准入设计 | 现有 Run 派发不等于项目级任务排程 |
| Agent Capability Registry | Gap（且不建议新增） | PA-07 Agent Team 基线规定 Agent 是按需能力角色，不建平台 Agent 组织树/生命周期 | 用现有角色、Provider/Harness 配置与执行能力路由 |
| Runner 资源感知 | Design only / Runtime unverified | `resource-aware-runner-scheduling.md` / ADR-SEM-26 | SEM 是资源准入方；需单独核验 SEM 实际实现 |
| 多 Run 并发与隔离 | Conflict / Partial | AI-PM migration 0053 per-device 单活跃 Run；SEM ADR-SEM-26 目标支持同机资源预算并发 | 必须先解决策略冲突 |
| Version / Release 生命周期 | Partial / Gap | Implementation Baseline 与 Task Plan Revision 已有；未发现统一项目 Release 聚合根 | 需要定义是否新增 Release 语义，不能混用 Baseline |
| Markdown + Git 正文权威 | Partial（实现偏差） | 架构文档如此定义；Requirement/Design/Task Plan Revision 当前实现含 JSONB 正文 | 需要以代码为准列明迁移差异，不能宣称已完全实现 |

## 3. 主要审计发现

### PDO-F01 — 缺少独立 Module 领域模型

**级别：P1（领域建模缺口）**

当前设计修订包含 `implementation_scope.modules`，可表达某个设计涉及哪些模块，但没有发现正式 Module 身份、独立修订、职责边界、接口契约、生命周期或 Requirement ↔ Module 多对多关系。

这意味着当前系统可以在文档/设计中提到“模块”，却无法可靠地：
- 追踪模块长期身份及模块拆分/合并；
- 将需求分配给一个或多个模块；
- 记录模块负责人、边界、接口和依赖；
- 识别模块变更对其他需求、设计和 Task 的影响。

**建议**：先定义最小 Module 领域模型与其权威正文落点。避免直接新增庞大模块管理子系统；首版至少需要稳定 ID、code、名称、责任范围、状态/修订引用，以及 Requirement/Design 的关联。与现有 design revision 的 `modules` 字段建立迁移/兼容规则。

### PDO-F02 — 现有 Task Plan 是基线驱动的批次计划，不是持续动态 Planner

**级别：P1（核心产品能力缺口）**

当前实现非常值得复用：
- `plan.task_plan` / `plan.task_plan_revision`；
- AI 拆解输出 Draft Revision；
- Plan 审批后才允许正式化；
- 正式化复用 `delivery.task`；
- Task 依赖键在正式化时写入现有 `delivery.task_dependency`；
- 重拆通过新 Revision + add/update/remove diff 表达，不覆盖旧 Revision。

但 `pm-ai/src/plan_decomposition.rs` 的准入要求是 frozen Implementation Baseline，输入是基线中的设计修订、范围和验收条件。它属于“已完成设计后生成一批任务”，并未证明能够持续监听对话、需求修订、Task 失败、设计变更、资源变化并持续修订整个计划。

另外，计划修订的依赖键校验要求依赖指向任务列表中更早出现的任务，表达的是有序 DAG 草案，不是一个可独立编辑的完整图规划器。

**建议**：保留 Task Plan 为计划修订与审批聚合根；新增的是 Planner 的触发、影响分析、差异生成、解释与受控自动应用能力，而不是第二个 Plan/Task 系统。明确哪些变更只生成 Draft Revision，哪些授权范围内的重排可直接形成系统计划修订。

### PDO-F03 — 当前 Run Dispatch 不是 Dynamic Scheduler

**级别：P1（核心产品能力缺口）**

当前 Task DAG 已有成熟实现：多种依赖条件（completed / accepted / deliverable_approved）、环检测、同项目约束、项目级 advisory lock、并发建边/完成竞态保护，以及 TaskReady 事件解锁。

当前 Run Dispatch 负责领取可执行 Run、校验策略/审批/等待/执行端/仓库/基线等条件，并执行 Lease/Generation fencing。它解决“已进入执行队列的 Run 如何安全领取”，不等于“整个项目当前应该做哪些 Task、由哪个能力执行、如何最大化并行”的 Scheduler。

SEM ADR-SEM-26 则定义 Runner 资源准入和原子资源预留。职责边界应继续保持：AI-PM 决定业务任务优先级和可执行候选；SEM 选择资源合适的 Runner；Platform Claim 决定正式执行权。

**建议**：增加轻量的项目级调度协调层，复用 Task DAG、TaskReady、Run Dispatch 和 SEM 资源准入。LLM Planner 负责提出计划；确定性 Scheduler 负责 Ready 判定、优先级规则、配额、租约与幂等。不要引入独立微服务或第二套状态机。

### PDO-F04 — Human Consultation 不是通用 Human Work Queue

**级别：P1（人机协作能力缺口）**

`governance.human_consultation` 是最小正式决策事项：pending/in_progress/decided/cancelled，支持 decision content、decider、时间和 supersede；挂 Task 时同事务创建 `task_waiting(needs_decision)`。设计、ADR、Baseline、Task Plan 等另有专用审批语义。

这很好地解决了“必须由人类正式决定”的问题，但不能直接承载所有人类工作，例如提供素材、账号配置、外部联络、人工测试、人工操作、普通协作反馈等。

**建议**：先把已有 Consultation / Approval / Task Waiting 聚合成统一 Human Attention 读模型与 Inbox；只有在确有“非决策型人工工作”需求且现有 Task/Consultation 无法表达时，再设计最小 Human Work Item。不要把现有审批全部迁移到通用表。

### PDO-F05 — Continuous Conversation 的生产链路有开关与语义断层

**级别：P1（产品闭环缺口；部署态待验证）**

`ai.conversation` / `conversation_message` 提供持续会话存储，线程有 Project 关联与有限 Context Anchor；`conversation_context_item` 可引用 requirement/design/adr/knowledge/document/task 等对象。Discovery Orchestrator 与 Conversation Reply Worker 已有代码。

但：
- `AI_PM_CONVERSATION_REPLY` 代码默认 off，需环境显式开启；本次未检查部署环境是否已开启。
- Conversation Reply 只负责生成 assistant 回复，不等同于需求对象自动治理。
- Conversation Context Item 是上下文对象引用，不是每条用户陈述到 Requirement Revision / Change Record 的完整 provenance。
- Continuous 项目知识更新、冲突检测、需求变更影响分析和增量计划修订尚未形成一个可证明的统一事务/事件链。

**建议**：PDO-01 将用户消息作为 Evidence，生成候选 Requirement Change / Question / Decision，再通过现有 Requirement / Discovery / Approval 服务提交；每个正式对象必须能回溯到来源消息/附件及 AI 分析版本。不得让聊天回复直接写成正式需求。

### PDO-F06 — Version Baseline 与产品 Release 概念尚未统一

**级别：P1（版本治理缺口）**

当前 `design.implementation_baseline` 是设计就绪后冻结的实施依据快照，包含设计修订、需求修订、ADR、范围和验收；`plan.task_plan_revision` 是计划内容修订；Task Revision 是单个任务执行契约快照。

这些对象不等同于用户所说的 `0.5 Alpha` 项目版本。当前未发现一个统一对象把版本号/阶段、纳入需求、模块、设计、Task、验收、已知问题、发布状态和变更记录关联起来。

**建议**：先确定 Project Release / Version 是否需要独立聚合根，避免把 Implementation Baseline 改名冒充 Release。可先用版本清单/快照引用验证业务流程，再决定数据库实体。Release 应钉定 Requirement Revision、Design Revision、ADR、Task/Delivery 和 Acceptance Evidence 的精确引用。

### PDO-F07 — 多电脑并行、单电脑单任务执行策略

**级别：P1（核心调度不变量；产品方向已确认，跨仓实现核验待完成）**

**用户确认的目标：多台电脑组成 AI Agent 执行集群；AI-PM 统一调度不同电脑并行开发；每台电脑同一时间只执行一个 Task/Execution。** 一台电脑可安装多个 Agent Provider/类型，但安装数量不增加该电脑的并发额度。目标是提高集群总吞吐量，不是提高单机 Agent 并发数。

本次跨仓复核发现，不能继续把旧 ADR-SEM-26 当作当前实现契约：该文档已明确标记为 **Historical — Not an Implementation Contract**，其“同一 Runner 多任务”目标已被新的 SEM Authority Boundary、Execution Message Protocol Draft 和 Identity/Lifecycle/Fencing/Delivery Contract Draft 取代。新基线将 SEM 定位为基础设施执行消息路由与资源协调层，AI-PM 保持业务任务和 Run 的唯一权威；SEM 选择 Runner 并管理执行资源，Runner Supervisor 管理本机 Harness 进程。

因此，原审计所述“AI-PM per-device 单活跃 Run 与 SEM 多槽位并发设计冲突”**不再成立为当前架构冲突**。ADR-SEM-26 是历史材料，不能据此删除或放宽任何单活跃约束。

#### 目标不变量

1. 一个稳定的 Computer 身份，在任一时刻最多有一个未被可靠终止/释放的活动 Execution。
2. Computer 身份不能等同于 TCP/WSS 连接、Runner 进程实例、OS boot、Harness 进程或一次性 Execution ID；这些都是可变化的连接/进程/尝试身份。
3. Runner 是连接和执行服务实例；若同一台物理/虚拟电脑允许多个 Runner 注册，仍必须在 Computer 级别共享同一个并发额度，不能按 Runner 数量重复计额。
4. 一台电脑上的多个 Agent Provider/CLI 是可选执行能力；同一时刻只能有一个 Task 被该电脑执行。Provider 选择属于执行配置，不创建额外 Slot。
5. 不同 Computer 可同时执行不同的、依赖已满足且已获授权的 Task；同一 Task 的重复尝试仍受 AI-PM Run/Retry 规则约束。
6. 断连、心跳超时、SEM 重启或资源样本过期都不证明旧 Harness 已停止。旧执行状态不确定时，该 Computer 必须隔离，不得向它派发第二个 Execution。
7. 只有获得可靠进程终止/清理证据并完成 SEM 与 AI-PM 对账后，才可释放 Computer 的单任务额度。

#### 身份与职责建议（待代码核验）

| 概念 | 语义 | 稳定性/权威 |
|---|---|---|
| Computer / Device | 一台实际运行 Agent 的物理或虚拟电脑 | 稳定注册身份；需明确注册、轮换、退役与重装策略 |
| Runner | 连接 SEM 的执行服务实例 | SEM 管理；重启/重连可变化 |
| Runner boot / connection | Runner 本次启动与连接 | 临时身份，不可作为并发额度主键 |
| Execution | 一次被接受的执行尝试 | AI-PM 创建不透明 execution_id；SEM 管交付与基础设施生命周期 |
| Harness / Agent process | 本机实际执行进程 | Runner Supervisor 观测和清理 |
| Provider / Agent profile | Codex、Claude Code 等执行工具/配置 | 能力参数，不是并发身份 |

**并发门禁归属建议**：AI-PM 决定哪些业务 Task/Run 可并行、优先级与项目配额；SEM 在实际选择 Computer/Runner 时，以稳定 Computer 身份原子预留唯一执行额度，拒绝同机第二个活动 Execution；Runner Supervisor 对本机进程执行单任务启动/清理约束。AI-PM 不应在未确定 SEM 所选 Computer 的情况下，假设自己的 Run 唯一索引已经完成 SEM 侧的 Computer 级防重。现有 `uq_task_run_device_active` 的实际适用路径、`lease_client_id` 语义，以及它是否覆盖 SEM dispatch，仍需结合 migration 0053、0060、当前协议实现和部署配置核验。

#### 当前代码复核结果（2026-12-03，静态）

**已确认：现有 per-device 唯一索引不能证明 SEM 执行通道满足单电脑单任务。**

- AI-PM `migrations/0053_device_single_active_run.sql` 的唯一索引键是 `delivery.task_run.lease_client_id`，谓词为 `status IN ('claimed','running') AND lease_client_id IS NOT NULL`。
- AI-PM `claim_task_run_as_client` 路径明确将稳定的 `devenv.device.id` 写入 `lease_client_id`；该约束可防止同一 Client Registry Device 经该领取路径同时持有多个 claimed/running Run。
- AI-PM 的 SEM 派发路径（`run_dispatch/sem_dispatch.rs` + migration 0060）以 Run UUID 作为 SEM execution_id，提交后标记 `executor_kind='sem'`；状态同步只推进 Run 状态，没有把 SEM 选择的 Computer ID 写入 `lease_client_id`。因此 migration 0053 的索引不能被视为 SEM 路径的 Computer 级并发门禁。
- SEM 当前 `sem-domain` 只有 `RunnerId`、`ConnectionId`、`DispatchOperationId` 等身份类型，没有 ComputerId。
- SEM 当前唯一数据库迁移 `migrations/0001_sem_inbox.sql` 只有 `inbox`、`execution`、`release_log`；`execution` 记录 `runner_id`，没有稳定 Computer 身份或 Computer 级活动执行预留表/唯一约束。
- SEM 当前服务入口仅挂载 `/health/live` 和 Platform↔SEM HTTP execution API。现有 `execution_api.rs` 只实现 request 幂等受理、读取 execution 快照、release 受理；快照状态只解析 `accepted` 与 `release_requested`。当前 main 分支没有 Runner WSS 注册/连接、Runner 选择/派发、资源预留或 Harness 进程监督实现。
- Runner enrollment/cryptographic identity 文档仍标为 Revised proposal / user review required；它提出 Runner 注册身份，但没有证明一台 Computer 只能注册一个 Runner。详细 execution contract 也仍为 Draft。

**当前判定：SEM 新执行通道尚未实现 Runner 执行引擎，因此“多电脑并行、单电脑单任务”尚未在 SEM 路径得到实现；不是已发现一个可直接修复的并发 bug。** 目前无需修改 AI-PM 的 0053 唯一索引；未来应在 SEM 引入稳定 Computer identity 和原子 Computer 级单任务预留，并在 Runner Supervisor 落实本机进程互斥。协议/数据库/代码方案需单独评审。

#### 尚待验证

- `lease_client_id` 是否代表稳定 Computer/Device，还是某种 Runner/客户端凭证身份；其生命周期是否跨 Runner 重启保持。
- migration 0053 的唯一索引具体覆盖哪些 Run 状态和执行通道，是否会影响 SEM 新协议路径。
- SEM 当前实现是否已经具备 Computer 级唯一活动执行预留；若只有 runner_id 级锁，则多个 Runner 注册到同一台电脑可能绕过约束。
- Runner 重连、boot_id 变化、重复/迟到请求、释放失败、进程退出证据和 SEM 重启后的隔离/恢复是否闭环。
- 真实部署中 Computer、Runner、Agent Provider 的一对多映射。

**结论**：产品策略已明确为“多电脑并行、单电脑单任务”。不新增多槽位能力，不放宽现有唯一约束。下一步是按该不变量做 AI-PM + SEM 代码/迁移/协议/部署的证据审计；只有发现实现缺口后，才提出最小修复方案。

### PDO-F08 — 权威正文架构与当前实现存在差距

**级别：P1（架构一致性 / 数据治理）**

架构基线规定 Markdown + Git 是需求/知识正文权威、PostgreSQL 保存状态和引用。但当前实现中：
- Requirement Revision 正文仍由 PostgreSQL JSONB 承载；
- Design Revision 使用 JSONB `content`；
- Task Plan Revision 使用 JSONB `content`；
- Implementation Baseline 使用 JSONB 冻结快照。

这不是说 JSONB 方案一定错误，而是当前实现不能被描述为“正文已全面由 Markdown + Git 权威承载”。需要区分：哪些内容现在是 PostgreSQL 权威，哪些 Markdown/Git 文档只是派生/并行记录，哪些未来需要迁移。

**建议**：PDO-00 不做数据迁移。先建立对象级 Authority Matrix（Requirement、Design、ADR、Task Plan、Baseline、Knowledge、Artifact），每类明确正文权威、版本权威、状态权威、写入服务和回滚策略。之后单独决策迁移，避免双写双权威。

## 4. 已有能力应直接复用

### 4.1 领域与治理
- Requirement Revision / 真人确认 / 来源关联。
- Design Revision ↔ Requirement Revision 多对多。
- ADR Revision / 设计审批 / 实施基线冻结。
- Task Plan / Task Plan Revision / 审批 / 正式化 / 重拆 diff。
- Task Revision / Task Dependency / Acceptance Criteria。
- Human Consultation / Task Waiting / 专用 Approval。

### 4.2 执行与可靠性
- 13 态 Task 状态机和唯一状态转换入口。
- Task Dependency 条件谓词、环检测、并发保护和 Outbox 解锁。
- Task Run、Lease、Generation fencing、Retry/Recovery、Run Events。
- Task Repository / Run Repository 快照、仓库范围与路径范围。
- AI Worker、Runner、Harness Adapter、MCP 权限边界。
- SEM 资源感知调度架构；实际实现需在 SEM 仓库另审。

### 4.3 既有 Agent 组织决策
PA-07 Agent Team 基线明确：每个 Project 一个逻辑 AI-PM；专业 Agent 是按需能力角色，不是固定常驻 Agent 身份；不建立平台 Agent 组织树，也不创建 Agent Work Unit 状态机；Harness 负责内部 Agent 协作。

因此 PDO 不应新增持久化 Agent 组织树或 Agent Work Unit 状态机。调度对象应是正式 Task / Run，Agent 角色仅作为执行能力/策略参数。

## 5. PDO 规划修订建议

原 WP-PDO-1.0 路线保留阶段顺序，但要修正任务范围：

| 原工作包 | 审计后修订 |
|---|---|
| PDO-00 现状审计 | 本报告完成静态审计；需补部署态、数据库、SEM 跨仓和并发冲突核验 |
| PDO-01 Project Intelligence | 优先做 Module 最小模型、Conversation Evidence provenance、Authority Matrix、Release 语义裁定；复用 Requirement/Design/ADR |
| PDO-02 Task Contract & DAG | 已有 Task Revision / DAG；仅补 Task 与 Module/Version/Change 的关联和调度需要的元数据 |
| PDO-03 Human Work Queue | 先聚合现有 Consultation/Approval/Waiting；评估是否需要非决策型 Human Work Item |
| PDO-04 Planner Contract | 基于现有 `plan_decomposition` 增加持续输入、影响分析、Plan Revision diff 和解释契约 |
| PDO-05 Dynamic Scheduler | 复用 TaskReady、Run Dispatch、SEM；增加项目级候选选择/优先级/配额/重排，不重复 Claim/Lease |
| PDO-06 Parallel Execution | 先解决 F07 多槽位冲突；再做隔离工作区、并发与集成验证 |
| PDO-07 Version Delivery | 明确 Project Release 聚合根或最小快照方案，串起需求/设计/Task/交付/验收证据 |

## 6. 必须先解决的架构问题

1. **F07 并发身份冲突**：Device vs Runner vs Executor Session vs Slot，AI-PM 唯一索引与 SEM 多槽位调度的关系。
2. **F08 正文权威差距**：当前 JSONB 权威与 Markdown/Git 目标如何分阶段收敛。
3. **F06 Version/Release 语义**：Implementation Baseline 与 Project Release 的边界。
4. **F01 Module 身份**：是否作为正式领域对象，及其最小范围。
5. **F05 Continuous provenance**：消息如何成为候选需求/变更并回溯来源。

这些事项完成后再定义 PDO-01 的具体 migration 和 PR 切片。

## 7. 审计限制与待补证据

本报告是代码与文档静态审计，不是运行时安全认证，也未执行完整测试：
- 未连接当前内测 PostgreSQL 查询实际 schema、row counts、触发器和数据分布。
- 未读取生产/测试服实际 `.env`，因此无法确认 Conversation Reply / Discovery Orchestrator / Run Dispatch 开关状态。
- 未在本次重新运行 Rust 全量测试或 Playwright E2E；PA07 FINAL 验收报告记录的是 2026-11-22 的测试结果，不应冒充 2026-12-03 复测。
- 未审计 `smark-sem` 当前代码与 Runner WSS 资源预留实现；仅核对 AI-PM 侧接口文档和 SEM ADR-SEM-26。
- 未验证当前真实部署的 Runner 数量、设备身份映射和同机并发限制。
- GitHub master 审计快照为 2026-12-03 commit `9f7da21e6aecec7915201c993b240d40f2f085b8`；后续 master 变化需重新核对。

## 8. 最终判定

**PDO 可以进入下一阶段的架构收敛，但不建议直接开始 Dynamic Scheduler 或多 Agent 并发功能编码。**

推荐顺序：
1. 按已确认的“多电脑并行、单电脑单任务”不变量完成跨仓身份、并发门禁与恢复路径核验；
2. 对 F08 建立 Authority Matrix；
3. 裁定 F01/F06/F05 的最小领域语义；
4. 形成 PDO-01 实施设计；
5. 再拆成小粒度 PR，并让 Planner/Scheduler 的首版先以现有 Task Plan + DAG + TaskReady + Run Dispatch 为基础。

本审计没有建议重建现有 Task、Task Run、Dependency、Approval、Human Consultation 或 Runner 系统。
