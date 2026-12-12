# PDO-01：持续 Planner、任务级 Agent 协作与成果回流设计

- 日期：2026-12-03
- 状态：Draft，待独立评审
- 范围：AI-PM 项目级规划、任务拆解、任务级 Agent 协作、动态调度与成果回流
- 上位依据：Project AI Team V2.0 Architecture Baseline；DK-0 对话编排终态登记；S04 后端实施报告；Task Dependency V1。
- SEM 身份注册、Computer 注册、Runner 注册均视为既有能力；本设计只核验和消费现有接口，不重建这些机制。

## 0. 执行摘要

PDO-01 不建设第二套任务系统，也不把所有实现步骤都拆成平台 Task。核心边界：

- **AI-PM 是项目级管理与控制平面**：理解目标和项目状态，决定需要哪些可独立交付的工作，创建/调整项目 Task，维护依赖、优先级、授权边界，安排执行并验收成果。
- **AI-Agent 是任务级执行者**：在用户的 Agent 客户端中围绕一个已分配 Task 与用户直接协作，自主完成实现分析、细节拆分、代码修改、测试、调试和修复。
- **Task 是执行过程与成果的归属锚点**：保存关键执行活动、进度、决策摘要、产物引用、测试证据、阻塞和最终结果。AI-PM 只接收管理所需的结构化进展和最终交付，不需要把 Agent 的每条对话实时转发到项目对话。
- **优先复用现有领域模型**：`delivery.task`、`delivery.task_run`、`delivery.task_run_event`、`delivery.task_interaction`、`delivery.continuation`、`plan.task_plan(_revision)`、`delivery.task_dependency` 及现有审批/权限机制。不得新建同义 Task、TaskExecution、Task DAG、Work Session 或独立 Agent Work Unit 状态机。

例：用户提出“实现 WV 渲染功能”。AI-PM 先理解现状、定义交付目标并创建少量可并行 Task。Agent 接手“渲染管线实现”后，用户直接在 Agent 客户端中讨论实现细节。Agent 内部步骤留在所属 Task 的执行活动记录中；只有项目层阻塞/变更和最终成果回到 AI-PM。

## 1. 产品原则

### P1. 项目级与任务级对话分离

| 入口 | 参与者 | 职责 | 权威落点 |
|---|---|---|---|
| Project Conversation | 用户 ↔ Native AI-PM | 目标、需求、项目状态、计划、跨任务协调和项目级决策 | 现有 `ai.conversation` / Discovery / 领域对象 |
| Task Agent Conversation | 用户 ↔ 被分配的外部 Agent Client | 当前 Task 的技术讨论、实现、调试和验证 | Agent Client 原生会话 + Task 关联的执行记录/产物引用 |

两者不得混为一条对话流。Task Agent Conversation 不应伪装成 Project Conversation，也不要求用户经 AI-PM 中转每条执行消息。

### P2. Task 粒度按“独立管理价值”决定

满足以下任一条件时，才倾向创建独立 Task：
- 需要独立调度到另一台 Computer/另一个 Agent Client；
- 有独立前置依赖或可并行关系；
- 有独立授权/人工审批边界；
- 有独立交付物和可独立验收结果；
- 需要独立重试、取消、延期或风险管理。

同一交付物内部的实现步骤、代码编辑、临时调试、单测修复，由 Agent 在所属 Task 内部拆分并记录，不创建平台 Task。Planner 优先生成“最小可独立验收交付物”，而不是“最小代码操作”。紧密耦合且需同一工作树连续完成的工作应合并。

### P3. Agent 自主执行，但不拥有项目治理权

Agent 可自主选择已批准边界内的实现方式、内部步骤、测试策略和普通修复。以下事项必须回到 AI-PM 治理流程，必要时经过人工审批：
- 改变已批准需求范围、验收标准或项目目标；
- 改变已批准架构/ADR/实施基线；
- 引入新的外部依赖、重大安全或数据迁移风险；
- 扩大仓库、环境、凭据或操作权限；
- 影响其他 Task 的接口/依赖变更；
- 任务无法按目标完成，需要取消、替代或重新规划。

### P4. AI-PM 汇总管理事实，不搬运全部 Agent 对话

Agent 提交结构化报告：状态、完成工作、证据、风险、阻塞、决策请求、变更请求和最终交付。原始会话仍由 Agent 客户端负责；平台保存可审计的任务活动、关键事件、会话/执行引用、产物和结果摘要。是否托管完整 transcript 是单独的数据保留与隐私决策，本批不默认引入新聊天存储。

### P5. 多机并行按 Computer 调度，不按 Agent 进程数量调度

产品约束：每台稳定 Computer 同时最多执行一个 AI-Agent Task；不同 Computer 可以并行。同一 Computer 安装多个 CLI/Provider/模型只是执行选项，不增加并发槽位。

AI-PM 决定业务 Task 的就绪、优先级、依赖、授权、项目配额和并行意图；SEM 负责基础设施层 Computer/Runner 可用性、实际放置、派发、进程生命周期和清理。AI-PM 不重复实现 SEM 身份注册或机器生命周期。

连接丢失/心跳消失不等于进程已停止。未获得明确终止/清理证据前，Computer 执行槽位视为不确定且不可重新分配；AI-PM 依据 SEM 权威执行状态避免重复派发。

## 2. 现有代码与领域模型映射

| 能力 | 现有落点 | PDO-01 原则 |
|---|---|---|
| 项目级对话 | `ai.conversation` / `ai.conversation_message`、Discovery | 保持项目级语义，不承载 Agent 原始执行会话 |
| Task Plan | `plan.task_plan` / `plan.task_plan_revision`、`task_plan.rs` | 项目级计划提案、批准和正式化机制继续复用 |
| AI 批量拆解 | `pm-ai/src/plan_decomposition.rs` | 从 frozen baseline 批量拆解，演进为多触发源、增量影响分析；仍产出 Plan Revision 草案 |
| 正式 Task | `delivery.task`（13 态） | 唯一正式任务实体 |
| Task Revision | `delivery.task_revision` | 复用任务版本/变更追踪 |
| 依赖 DAG | `delivery.task_dependency` | 复用检环、同项目约束、解锁与 TaskReady |
| Run / 执行租约 | `delivery.task_run` | 唯一执行实例与 fencing 语义，不建 task_execution |
| 执行事件 | `delivery.task_run_event` | 追加式事件证据，不复制生命周期状态 |
| 执行期人工交互 | `task_interaction` / `interaction_response` / `continuation` | 仅用于执行中断/人工输入/续跑，不是通用 Agent Chat |
| Agent Role / Capability | `ai_role` / `ai_role_version` / `ai_executor_capability` / 项目授权 | 使用现有能力目录与授权，按 Task 动态选择 Client |
| SEM 派发 | `run_dispatch/sem_dispatch.rs` + SEM SDK | 消费现有契约，不重造 Computer/Runner 注册 |

### 2.1 不得混淆的现有语义

1. `ai.conversation` 是项目级对话记忆，不是 Task Agent 会话容器。
2. `task_interaction` 是执行期结构化人工介入，不等于完整 Agent Chat。
3. `task_run_event` 是事件账，不是逐 token/逐消息 transcript。
4. `task_run` 已是执行实例，不新增 `task_execution`。
5. Task DAG、TaskReady Outbox、Run Claim/Lease 和审批闸门必须复用。

现有文档还登记过“不得新建 task_execution / work_session”的约束；PDO-01 继续遵守。进入实施前需以当时 master 最新代码和迁移再次核验，不能用旧审计分支替代。

## 3. 目标工作流

```text
用户目标/新需求
  → Project Conversation / Native AI-PM
  → Project Understanding + Impact Analysis
  → Planner：决定需要交付什么、拆到什么粒度
  → Task Plan Revision：草案、差异和解释
  → 人工/治理 Gate（按变更类型）
  → 正式化 delivery.task
  → Project Scheduler：决定现在执行什么
  → SEM：按既有接口完成 Computer/Runner 放置与派发
  → Agent Client 中的 Task Agent Conversation（用户直接协作）
  → Task 执行活动、进度、决策摘要、证据与结果
  → AI-PM Integration & Verification
  → 更新项目理解、需求/设计/知识状态和后续计划
```

## 4. Planner 与 Scheduler 分工

### 4.1 Planner：决定“需要做什么”

输入：用户目标、需求及确认状态、Project Goal、模块/设计/ADR/基线、已有 Task/依赖/Run/提交/验收、风险、授权和资源摘要。

输出：
- 交付目标及来源追溯；
- Task 候选及粒度理由；
- 描述、验收标准、仓库范围、Role/Capability、风险级别、资源需求；
- 依赖 DAG 建议、可并行组、潜在文件/模块冲突；
- 人工决策/审批点；
- 与当前计划的 add/update/remove/supersede diff 及原因；
- 未确定事项、证据和置信度。

Planner 不创建 Run、不分配 Computer、不绕过批准与 Task Ready 人工门。

### 4.2 Scheduler：决定“现在执行什么”

输入：已正式化且符合执行资格的 Task、DAG、优先级、项目配额、授权 Agent Client 的 Role/Capability、Computer/Runner 容量观察、资源需求和冲突信息。

输出：候选排序、暂缓原因、执行资源/能力要求和派发意图。实际 Computer 放置由 SEM 完成。

调度目标是**最大化可合并、可验收的交付吞吐量**，而非最大化 Agent 进程数。需避免依赖未满足、单机多 Task、仓库/文件写冲突、资源超额、高优先级饥饿、未授权/能力不匹配 Client，以及执行状态不确定的 Computer 被重新占用。

## 5. Task 执行与结果契约

项目级 Task 至少表达：目标与价值、Requirement/Design/ADR/Project Goal 来源、包含/排除边界、仓库范围、验收标准、依赖、Role/Capability、资源需求、风险与授权、Run/Agent Client/SEM execution 的关联、交付物与测试证据。

Agent 内部步骤只在所属 Task 的执行过程中表达；除非满足 P2 的独立管理价值标准，否则不提升为项目 Task。

### 5.1 Agent Result Envelope

重要进度和最终交付通过结构化信封回流：

```json
{
  "task_id": "uuid",
  "run_id": "uuid",
  "report_kind": "progress | final | blocked | change_request",
  "status": "in_progress | completed | blocked | failed",
  "summary": "面向项目管理的摘要",
  "completed": ["已完成工作"],
  "deliverables": [
    {"kind": "commit | pull_request | file | artifact | test_report", "ref": "稳定引用"}
  ],
  "acceptance_evidence": [
    {"criterion": "验收标准标识", "result": "passed | failed | inconclusive", "evidence_ref": "稳定引用"}
  ],
  "risks": [],
  "blockers": [],
  "decisions": [],
  "change_requests": [],
  "next_actions": []
}
```

契约要求：
- progress 可低频提交，不逐消息同步；
- blocked/change_request 及时上报，尤其是影响其他 Task、设计基线或授权的事项；
- final 必须逐项映射验收标准，不能只写“已完成”；
- 缺证据/未通过不得标记通过；
- Agent 不得批准计划、需求、设计基线或自身交付；
- AI-PM 独立校验机器可验证证据，必要时安排独立 Review/QA；
- 结构化结果接入现有结果/事件/交付/审计通道。字段映射须在 PDO-01A 核验，不预设新表。

## 6. 动态重新规划

触发：新/变更需求、Design/ADR/Baseline 变更、Task 完成/失败/取消/退回/重试、Agent 阻塞/变更请求/新风险、CI/Review/验收失败、Commit/PR 合并、Client/Computer 容量变化、用户决策/优先级/期限变化。

原则：
1. 事件分类先行，并非每个事件都调用 LLM 全量重规划。
2. 增量影响分析优先，只分析受影响的 Requirement/Design/Task/依赖子图。
3. 状态机、依赖、授权、审批和项目边界由确定性代码校验；LLM 只提出建议。
4. 重规划生成新 Plan Revision 和可解释 diff，不覆盖批准历史。
5. 不自动删除/改写正在执行或已交付 Task；取消/替代走现有命令和治理。
6. 不受影响的 Task 继续执行，不因单一阻塞冻结整个项目。

## 7. 人工介入边界

| 场景 | Agent 自主 | 回到 AI-PM | 人工硬门 |
|---|---:|---:|---:|
| 普通实现、调试、单测修复 | 是 | 最终摘要 | 否 |
| 已批准范围内的实现方案选择 | 是 | 关键决策摘要 | 否 |
| 影响其他 Task 的接口/契约变更 | 否，先提变更 | 是 | 视影响审批 |
| 需求/架构/ADR/批准基线变更 | 不可自行批准 | 是 | 是 |
| 权限提升、敏感操作、生产变更 | 不可 | 是 | 是 |
| 最终验收/项目完成 | 不可自我验收 | 是 | 人类最终接受 |

## 8. 实施分期

### PDO-01A：现状与契约核验
核对 master 当前 Task/Run/Role/Capability/Task Interaction/Continuation/SEM dispatch；确认 Agent Client 原生会话与 Task 执行记录的稳定关联/回传能力；核对 SEM 当前身份、Computer、Runner 注册和容量/占用接口（只消费，不重做）；形成字段级复用表、缺口清单和禁止新增对象清单。

### PDO-01B：成果驱动的渐进式 Planner 闭环
先定义并实现“阶段 Task → 阶段成果 → 验收/知识更新 → 影响分析 → 下一版 Plan Revision”的确定性闭环；将 baseline-only `plan_decomposition` 演进为支持阶段成果、多上下文和多触发源的增量规划；实现阶段交付物、Task 粒度/合并规则、计划差异与理由。保留人工审批，不提前创建信息不足的实现 Task。

### PDO-01C：Task 级 Agent 会话与结果回流契约
定义 Task 如何打开/回访 Agent Client 会话、Task/Run/Client/SEM execution 关联键、progress/final/blocked/change_request 版本化契约、幂等和来源认证。原始对话默认留在 Agent Client；平台保存管理必需活动/引用/摘要。此阶段为 Planner 提供可靠的阶段成果与执行事实来源。

### PDO-01D：项目级 Scheduler
基于现有 TaskReady、Run Dispatch、Role/Capability 和 SEM 资源观察形成候选排序；实现项目配额、公平性、冲突感知和可解释暂缓原因；遵守每台 Computer 同时最多一个 Agent Task；不复制 SEM 资源管理/状态机。

### PDO-01E：集成、验收与动态重规划
Agent Result Envelope 接入现有结果/事件链；独立验证、CI/Review 和跨 Task 影响分析；完成/失败/阻塞/资源变化触发局部重规划。

## 9. 验收场景

1. **WV 渲染目标**：用户只提出“实现 WV 渲染功能”；AI-PM 根据现状创建合理数量的独立交付 Task，不把每个代码步骤建成 Task。
2. **Task 级直连协作**：用户从 Task 直接打开分配的 Agent Client 会话；不经 Project Conversation 中转。
3. **过程归属**：阶段进度、关键决策、变更、Commit、测试证据均可在所属 Task 追溯。
4. **结果回流**：Agent 完成后提交结构化结果；AI-PM 逐项核对验收标准，拒绝无证据的完成声明。
5. **动态重规划**：某 Task 失败或设计变化时，只重算受影响子图，无关 Task 继续。
6. **多机并行**：三台 Computer 可同时执行三个独立 Task；同一 Computer 不得同时执行两个 Agent Task。
7. **断连安全**：心跳丢失但无终止证据时，不释放占用、不重复派发。
8. **权限红线**：Agent 请求改变批准设计/扩大权限时转入 AI-PM/人工审批。
9. **不重复造轮子**：复用现有 Task DAG、Run、TaskReady、Lease/Fencing、Task Interaction/Continuation 和 SEM 接口，无平行状态机。

## 10. 不在本批范围

- SEM 身份注册、Computer 注册、Runner 注册或执行协议重建；
- 新建 `ai_task`、`task_execution`、第二套 `task_dependency`、`ai_work_session` 或第二套 Task 状态机；
- 将 Agent 原始聊天逐条复制到 `ai.conversation_message`；
- Platform 内部建设专业 Agent Runtime；
- Role 固定绑定某个 Agent Client；
- AI 自动批准需求、计划、架构、权限或最终验收；
- 为每个实现步骤创建平台 Task。

## 11. PDO-01A 待核验问题（先核验，不猜接口）

1. 当前 Agent Client 协议是否支持 Task 级会话 URL/会话 ID 稳定关联与回访？
2. 现有 Task 活动/Run 事件中哪些字段可承载进度、决策摘要和结果引用？是否需最小扩展？
3. Agent Result Envelope 复用现有 MCP `submit_result`、事件接口还是新增兼容字段？
4. SEM API 能否提供足够的 Computer/Runner 容量与占用观察？AI-PM Scheduler 消费哪个权威读模型？
5. 自动创建 Task 与真人 `draft→ready` 闸门如何衔接？是否需要“已批准范围内自动批量 ready”授权策略？默认不绕过现行人工门，除非另行裁决。


---

## 12. 核心规划原则补充：成果驱动的渐进式规划（Normative）

本节根据 WV 渲染方案讨论补充，优先级高于本文早期示例中可能暗示的“一次性拆出实现任务”的表达。

### 12.1 原则定义

**Outcome-Driven Progressive Planning（成果驱动的渐进式规划）**是 AI-PM Planner 的默认工作方式：

> 用户提出项目目标后，AI-PM 不要求一次性预测整个项目的完整 Task DAG。它先识别当前最有价值、信息足够且可独立验收的阶段性交付物；阶段成果完成并经过验证后，再以真实成果和更新后的项目状态为依据，规划下一阶段。

标准循环：

```text
用户目标
  → 识别当前信息缺口与最有价值的阶段性交付
  → 创建少量阶段 Task（例如：技术方案）
  → Agent 在 Task 内与用户直接协作
  → 提交阶段成果及证据
  → AI-PM 验证当前 Task 的交付
  → 更新项目理解 / 需求 / 设计 / ADR / 风险
  → Planner 分析成果及其影响
  → 生成下一版 Task Plan Revision
  → 审批 / 授权 / 调度
  → 进入下一阶段
```

规划是持续循环，不是初始阶段的一次性动作。

### 12.2 阶段性交付物是规划边界

Task 的粒度由“当前阶段是否有独立、可验证的成果”决定，而不是由最终目标中能否想象出更多子系统决定。

典型阶段性交付物：
- 技术方案、架构设计、ADR；
- 美术规范、颜色体系、交互规范；
- 可运行的代码功能；
- 数据模型/迁移/存储能力；
- 集成结果、测试报告、发布候选。

探索性 Task 可以先产出方案，不必同时实现方案中列出的所有内容。一个方案 Task 完成后，其成果成为 Planner 下一轮的输入；它不会自动把方案中提到的每个工作项变成已批准 Task。

### 12.3 WV 渲染示例：先方案，再拆实现

用户只提出：“实现 WV 渲染功能”。

**第一轮规划：**
- Task WV-PLAN：WV 渲染技术方案设计。
- 目标：澄清渲染目标、现有地图/场景边界、技术路线、渲染管线、数据接口、性能预算、美术约束、存储影响、风险和验收建议。
- 交付物：正式《WV 渲染技术方案》，包含决策、备选项及取舍、架构/流程图、接口草案、风险、未决问题、分阶段建议和验收标准。
- 验收：方案足以支持下一轮项目级任务拆解；关键未决事项被明确标识，不以假设冒充决策。

此阶段不预先创建渲染代码、美术定稿、后端实现、存储实现等 Task。

**第二轮规划：**
WV-PLAN 交付后，AI-PM 先检查方案是否完整、与现有 WV 架构/代码/数据模型是否一致，以及哪些事项需要用户决定。随后才形成下一版 Plan Revision。可能的 Task 候选包括：

| 候选 Task | 独立成果 | 可能依赖 |
|---|---|---|
| 渲染核心实现 | 可运行的渲染管线/核心功能 | 技术方案批准 |
| 美术颜色与风格定稿 | 正式颜色、材质、视觉规范 | 方案中的视觉方向；可能先于核心实现 |
| 后端数据接口 | 渲染所需的数据查询/转换接口 | 方案接口约定 |
| 地图数据存储支持 | 数据结构、迁移、读写与加载能力 | 方案中的持久化决策 |
| 集成与验收 | 端到端功能、性能与视觉验收报告 | 对应实现 Task 完成 |

以上只是候选，不是固定拆分模板。AI-PM 必须根据方案内容、现有代码复用情况、真实依赖和独立验收价值，合并、删除、延后或增加任务。例如若现有后端接口和存储已足够，则不应创建对应 Task。

### 12.4 任务完成与项目目标完成必须分离

- **Task Completed**：当前 Task 的交付物满足其验收标准，证据已记录。
- **Stage Completed**：当前阶段需要的 Task/决策/交付均已完成，阶段成果可供下一轮规划。
- **Project Goal Completed**：项目级目标的所有必要成果均已集成并通过最终验收。

完成 WV-PLAN 只意味着“方案阶段完成”，不意味着 WV 渲染功能已经实现。Task 完成也不意味着下一阶段 Task 自动获得执行授权。

### 12.5 Planner 的阶段转换职责

每个阶段性成果回流后，Planner 应执行：
1. **成果验证**：对照当前 Task 验收标准检查文档/代码/测试证据；未通过则进入修复或补充，不得直接推进。
2. **知识与决策提取**：识别新确认的需求、设计约束、ADR 候选、风险、未决问题和外部依赖；需要正式确认的内容仍走原有人工门。
3. **差异与影响分析**：比较成果与现有项目理解/批准基线，分析受影响的 Task、接口、依赖和风险。
4. **下一阶段建议**：生成新的 Plan Revision，说明新增、修改、取消/替代候选 Task 的原因，以及合并/拆分理由。
5. **治理检查**：区分已批准范围内的机械推进与需要人类决策/批准的变化。
6. **调度交接**：只有满足现有 Task Ready、授权和资源约束的工作才进入调度。

### 12.6 初始规划与持续规划的不同策略

| 维度 | 初始规划 | 阶段成果后的持续规划 |
|---|---|---|
| 主要依据 | 用户目标、现有项目状态、已确认需求 | 新成果、验收证据、决策、项目状态变化 |
| 规划范围 | 只规划信息足够的近期阶段 | 规划成果解锁的下一阶段及受影响子图 |
| 任务数量 | 尽量少，避免过度推测 | 按新证据增量添加/调整 |
| 不确定性 | 显式列出，必要时先安排探索 Task | 根据成果收敛或暴露新问题 |
| 执行并行 | 只并行真正独立且边界清楚的工作 | 根据新方案和依赖关系重新判断 |
| 计划记录 | 新建 Draft Plan Revision | 新建 Draft Plan Revision，保留历史 |

### 12.7 对实现的约束

- Planner 不得为了“计划完整”而提前创建尚缺乏信息依据的实现 Task。
- 方案/探索 Task 必须有明确交付物和验收标准，不能成为无边界研究任务。
- 方案文档中的工作项默认是候选建议，不自动等于正式 Task 或授权。
- 阶段成果是后续规划输入，不是自动审批凭证。
- Task Plan Revision 保留每轮规划的来源、差异和理由；不得覆盖已批准历史。
- 不受成果影响的既有 Task 可继续执行；阶段门只约束确实依赖该成果的工作。
- AI-PM 可以先规划一轮，也可以在证据足够时预览后续候选，但默认只正式化当前可确定的阶段工作。


## 13. 需求理解与规划入口

PDO-01 的成果驱动规划原则由独立设计文档进一步细化：

- [PDO-02：需求理解、复杂度判断与渐进式规划入口](PDO-02-REQUIREMENT-UNDERSTANDING-AND-PLANNING-ROUTES.md)

Planner 不应对所有输入使用相同的拆解策略。它需要分别判断工作性质、明确程度、风险和信息缺口：
- 明确 Bug 可以直接形成修复 Task；根因未知时先做有界诊断；
- 明确需求可以直接形成实现 Task，不额外制造设计阶段；
- 复杂设计需求通过小步讨论、事实查证和决策沉淀形成阶段成果，再进入实现拆解；
- 风险独立评估，不能因为需求明确或简单就跳过安全、审批和验收要求。

上述判断是 Planner 内部决策，不要求用户每次手工选择分类，也不新增 Task 类型或状态机。
