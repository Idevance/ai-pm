# PDO-01A：AI-PM Planner / Task Agent 现状与契约核验

- 日期：2026-12-03
- 核验对象：`luqizheng/ai-pm` 当前 `master`
- 性质：静态代码、迁移、既有设计与执行协议核验；未运行测试、未连接部署环境
- 对应设计：`docs/architecture/PDO-01-CONTINUOUS-PLANNER-TASK-AGENT-COLLABORATION.md`
- 结论：**AI-PM 已有任务计划、执行、人工交互和结构化交付的坚实底座；真正缺口是持续 Planner / 项目级 Scheduler，以及用户直连 Agent Client 的任务会话入口与回流编排。**

## 1. 核验摘要

| 能力 | 当前事实 | 结论 |
|---|---|---|
| Project Conversation | `ai.conversation` / `ai.conversation_message`；Discovery 编排与回复能力已有代码 | 项目级入口已存在，但自动回复开关默认 off；部署值未核验 |
| Task Plan / Revision | `plan.task_plan` / `plan.task_plan_revision`；批准、修订、正式化服务已存在 | 复用，不另建计划聚合 |
| AI Task Decomposition | `pm-ai/src/plan_decomposition.rs` | 目前是冻结 Implementation Baseline 驱动的批量拆解，不是持续 Planner |
| Task / Revision / DAG | `delivery.task`、`delivery.task_revision`、`delivery.task_dependency` | 复用；不另建任务或依赖系统 |
| Run / Dispatch | `delivery.task_run`、claim/lease/fencing、TaskReady、SEM dispatch | 执行基础设施已有；Run Dispatch 不等于项目级 Scheduler |
| Agent Role / Capability | `ai.ai_role_template`、`ai.project_ai_role`、`ai.ai_role_version`、`ai.ai_executor_capability`、`ai.project_agent_member` | 能力目录和项目授权已存在；不新建 Agent Registry |
| Agent 执行上下文 | `pm_get_run_context` 提供 Task、验收、仓库基线、知识引用等契约 | 已有执行上下文，不等于 Agent 客户端会话入口 |
| 进度报告 | `pm_report_progress`：阶段、note、blocked，续租并审计 | 有限结构化进度，不是完整过程 transcript |
| Agent 人工交互 | `pm_report_interaction` / Human Response / Continuation | 是执行中断、提问、人工回复、续跑协议；不是持续聊天 |
| Agent 最终交付 | `pm_submit_result`：仓库 commit、测试证据、集成状态、摘要、知识建议 | 正式交付闭环已存在；需要评估扩展管理结果，不应重造提交管线 |
| 任务级 Agent 会话 | 当前已核验的上述契约中没有发现稳定的“Task → Agent Client 原生会话 URL/ID → 回访”产品入口 | 需单独核验客户端与 SEM 现有协议；不能把 Continuation ID 当成通用聊天 Session ID |
| 项目级 Scheduler | SEM worker 按 queued Run 派发；现有代码没有完整项目级候选评分/公平性/配额/冲突感知 Planner-Scheduler 闭环 | 明确缺口 |

## 2. Planner：当前拆解能力边界

### 2.1 已有实现

`crates/pm-ai/src/plan_decomposition.rs` 的当前实现：
- 请求指向一个 Task Plan，可选 baseline_id 与 instructions；
- 以 `design.implementation_baseline` 为来源，要求基线 frozen；
- 复判 Readiness Gate，确保设计修订仍有效；
- 读取基线中的设计修订正文、scope、acceptance 和现有任务清单构建 prompt；
- 通过 `LlmWriteBackModel::decompose_tasks` 结构化生成；
- 使用 `task_plan::validate_plan_tasks` 做确定性校验；
- 写入新的 Draft Plan Revision，保留 add/update/remove 重拆差异；
- AI 不能批准计划或直接写正式 Task。

### 2.2 当前 PlanTaskDraft 的表达能力

现有 `PlanTaskDraft` 字段：
- `key`、`title`、`description`
- `acceptance_criteria`
- `depends_on`
- `repository_ids`
- `priority`
- `change`（add/update/remove）

尚未在该结构中表达：
- Requirement / Design / ADR 等来源的细粒度追溯引用；
- Module 作为独立领域实体的引用（当前审计已知 Module 域仍不完整）；
- 执行 Role/Capability 要求；
- 风险级别、资源画像、预计耗时；
- 仓库路径/文件区域冲突提示与并行组；
- 人工审批点/权限边界；
- 任务粒度理由、可独立验收说明。

这些字段是否应扩展到 Task Revision 或 execution contract，须先检查现有领域列与 JSONB 内容结构；不能直接全部加进 PlanTaskDraft 形成另一套任务定义。

### 2.3 明确缺口

当前入口围绕 frozen baseline，且由显式拆解请求触发。尚未证明它能在以下事件后自主执行增量影响分析并形成 Plan Revision：
- 新需求或需求修订；
- Task 成功/失败/阻塞；
- CI / Review / Acceptance 失败；
- Design / ADR / Baseline 变化；
- Agent 提交范围/接口变更请求；
- Client/Computer 容量变化。

PDO-01C 应在现有编排器上增加事件分类、项目状态快照、影响子图分析和增量 Plan Revision，而不是另造 Planner 服务的第二套持久化状态。

## 3. Task Plan 与治理闸门

`crates/pm-application/src/task_plan.rs` 已覆盖：
- Plan CRUD 与 append-only Revision；
- 复用 `design.design_approval` 的 task_plan 审批；
- 获批 Revision 正式化为 `delivery.task`；
- 正式化幂等；
- Task 验收标准、仓库绑定、依赖边一并落库；
- 计划进度与阻塞读模型。

治理注释和命令通道明确：
- AI 可生成 Draft Plan Revision；
- AI 不可批准；
- 批准后可由 AI 触发机械正式化；
- `draft → ready` 仍要求真人确认，依赖解锁服务路径是受控例外。

因此，PDO-01 不得把“AI 自动拆解”直接等同于“AI 自动把任务全部置为 ready”。应区分：
1. 已批准计划范围内的机械正式化；
2. 已有明确授权策略的自动执行资格；
3. 新需求/设计/权限变化仍需人工治理。

自动批量 Ready 是否可作为项目级授权策略，是待产品裁决项，不在本次静态核验中自行改变。

## 4. Agent Task Execution：已有协议与边界

### 4.1 Run Context

`pm_get_run_context` 通过 Run + lease token + generation 读取执行契约，包含：
- Task 身份、标题、目标、描述、约束、优先级、交付物；
- 验收标准；
- 仓库列表、基线 commit、读写权限和路径范围；
- 任务锚定知识与可选 discussion memory；
- Run lease / stage 等执行信息。

Discussion Memory 模块明确区分：
- Project Conversation 原文：`ai.conversation_message`；
- Task Interaction 原文：`delivery.task_interaction`；
- KB 记忆只保存 L1 沉淀及指向原文的引用，不复制所有原文。

`AI_PM_DISCUSSION_MEMORY_INJECTION` 默认 off；不能假定部署已经启用。

### 4.2 Progress

`pm_report_progress` 接受 stage、可选 note、blocked，并完成续租/阶段推进/审计。Run Event 只记录有限生命周期事件（claim/start/stage/finish/worker command），并明确不做 heartbeat 级事件，也不替代 interaction/continuation 专表。

因此：
- 当前已有“进度/阶段事实”；
- 没有证据表明它是可承载任意丰富 Agent 对话的消息存储；
- 不应把每条 Agent 聊天消息写入 `task_run_event`。

### 4.3 Human Interaction 与 Continuation

`pm_report_interaction` 的语义是 Agent 执行时请求人类输入（needs_info / needs_decision / needs_approval / external_dependency），同时设置调度保护并按既定 ACP 规则终止当前进程。用户回复持久化后通过 delivery/continuation 协议向新 Session 注入，再由 receipt/ack 恢复执行。

这套设计非常适合“执行遇到必须由人回答的问题”，但不是用户与 Agent 在客户端内持续多轮自由对话的产品入口。Continuation 是同一 Run 内恢复执行的代次/控制记录，不得重新定义为通用 Agent Chat Session。

### 4.4 Final Result

`pm_submit_result` 的当前契约包括：
- project_id / run_id / lease_token / lease_generation；
- integration_status（passed / failed / not_run）；
- repositories[]：repository_id、base_commit、commit_sha、changed_files、tests[]；
- summary；
- knowledge_proposals[]。

提交管线负责租约与 generation fencing、仓库契约全集、基线/HEAD/commit descendant 等校验、幂等指纹、交付 manifest 与任务状态推进；业务拒绝作为结构化 rejected 结果返回，而非工具异常。

这是成熟的正式交付契约，应保留为交付权威入口。PDO-01B 可在不破坏既有字段和语义的前提下，研究添加/关联：
- acceptance criterion → evidence 的逐项映射；
- 风险、阻塞、决策请求、范围变更请求；
- 外部 Agent Client 原生会话引用；
- 更丰富的进度摘要。

具体字段位置（MCP wire / Run Event / manifest / 现有 audit / 独立可选扩展）必须经过字段级设计，不预设新表。

## 5. 当前缺失的不是“Agent 执行引擎”

现有 AI-PM 已经有：
- Agent Role / Capability Registry 与项目成员授权；
- Task Ready / Run Claim / Lease / Fencing；
- Run Context；
- Agent Progress；
- Human Interaction / Response / Continuation；
- Final Result / Repository Commit / Test Evidence；
- SEM Dispatch / State Sync / Release。

所以 PDO-01 的重点不应是重写执行引擎。真正缺口在于把这些基础设施组织成“AI-PM 项目管理脑”：
1. 持续项目理解：把项目对话、需求/设计/任务/执行状态汇总成 Planner 可用快照；
2. 持续任务拆解：事件触发的增量分析与 Plan Revision；
3. 项目级调度：候选优先级、配额、公平性、资源/能力约束、并行冲突和可解释暂缓；
4. 任务级 Agent Client 入口：用户从 Task 进入指定 Agent 客户端原生会话并能重新打开；
5. 结果回流：把 Agent 会话引用、过程摘要、变更请求和最终交付映射到现有 Task/Run/Result 事实；
6. 项目整合：识别跨 Task 接口/提交冲突，决定复核、后续任务和局部重规划。

## 6. PDO-01A 后续核验清单（有针对性）

| # | 核验项 | 目标证据 | 当前状态 |
|---|---|---|---|
| A1 | Task Agent Client 如何启动与回访 | 客户端/SEM 的 task dispatch payload、conversation/session ID、回访 deeplink | 未完成；当前 AI-PM MCP Run 契约不足以证明 |
| A2 | 每台 Computer 单 Task 的权威执行槽位 | SEM Computer reservation/active execution API 与状态语义 | 由用户说明 SEM 注册能力已完成；本次不重做，实施前核验实际契约 |
| A3 | Agent Result Envelope 扩展位置 | 当前 MCP submit_result schema、manifest、run events、audit 的完整字段映射 | 已确认 submit_result 是正式交付入口；扩展设计待做 |
| A4 | Task 级会话与 Project Conversation 隔离 | Task Interaction / Conversation Message 的引用与访问控制 | 已确认原文载体语义不同；外部 Client transcript 不在已核验契约内 |
| A5 | 自动 Ready 授权策略 | 计划批准、项目授权、Task ready 人工闸门之间的明确规则 | 待产品裁决，不得绕过现行闸门 |
| A6 | Scheduler 资源观察 | AI-PM 与 SEM 的容量/可用性权威读模型 | 待基于 SEM 既有接口核验 |

## 7. 建议的后续实施顺序

1. **PDO-02 Outcome-Driven Progressive Planner**：先实现阶段 Task → 阶段成果 → 验收/知识更新 → 影响分析 → 下一版 Plan Revision 的闭环；在现有 `plan_decomposition` / Task Plan Revision 上增加增量规划和阶段边界，不预先生成信息不足的实现 Task。
2. **PDO-03 Task Agent Client Binding + Result Envelope**：定义 Task/Run/Client/SEM execution/session reference 的启动与回访契约，并兼容扩展既有 `pm_submit_result` / progress 合同，回流验收证据、阻塞、风险和变更请求；不托管原始 transcript，不新增会话状态机。
3. **PDO-04 Project Scheduler**：在现有 TaskReady/Run Dispatch/Role Capability/SEM capacity contract 上实现候选排序、配额、公平性、冲突感知。
4. **PDO-05 Integration & Replanning**：将阶段成果、最终交付、CI、Review、Task 结果变成项目级状态更新与局部重规划触发。

## 8. 非目标与禁止重复建设

- 不重建 SEM 身份注册、Computer 注册、Runner 注册。
- 不新增第二套 Task、Task DAG、Run、Lease/Fencing、Agent Capability Registry。
- 不把 `task_interaction` / `continuation` 改造成持续聊天系统。
- 不把 `task_run_event` 当 transcript 或任意消息日志。
- 不复制 Agent 原始聊天到 `ai.conversation_message`。
- 不让 AI 自动批准 Plan、需求、设计基线、权限提升或最终验收。
- 不把 Agent 内部每一步升级为平台 Task。
- 不因本次文档审计改变现有运行时行为。

## 9. 核验限制

- 本次为 GitHub master 静态文件审阅；未运行 Rust 测试、迁移或 E2E。
- 未读取部署环境变量，故 `AI_PM_CONVERSATION_REPLY`、`AI_PM_DISCUSSION_MEMORY_INJECTION` 的线上开关状态未知。
- 未检查用户各台机器上的 Agent Client 本地状态与客户端会话数据库。
- SEM 身份注册与 Computer/Runner 生命周期按用户最新说明视为已完成，本次不据旧分支审计推断其缺失；仅将 AI-PM 消费 SEM 权威接口列为后续契约核验。


## 10. 规划策略补充：成果驱动的渐进式规划

根据 WV 渲染目标的产品讨论，PDO-01 的 Planner 策略明确采用 **Outcome-Driven Progressive Planning（成果驱动的渐进式规划）**。这项产品原则修正了“初始 Planner 一次性拆出所有可想象实现任务”的潜在歧义。

### 10.1 关键含义

用户提出一个较大目标时，AI-PM 先判断当前最有价值且可独立验收的阶段性交付物。如果关键技术/产品信息尚不充分，应优先创建有边界的方案/探索 Task，而不是提前推测全部实现 Task。

阶段 Task 完成后：
1. 接收并验证阶段成果及证据；
2. 提取已确认决策、约束、风险和未决问题；
3. 更新项目理解及相关领域对象（需要确认的内容继续走人工门）；
4. 分析成果对需求、设计、ADR、现有 Task 和依赖图的影响；
5. 生成下一版 Draft Task Plan Revision；
6. 经既有审批/授权机制后，再正式化和调度下一阶段任务。

### 10.2 WV 渲染示例的规划基准

第一轮只创建一个阶段 Task：

- **Task：WV 渲染技术方案设计**
- **交付物：**《WV 渲染技术方案》
- **验收：**现状与边界、技术路线、渲染架构、数据接口、性能预算、美术约束、存储影响、风险、未决事项和阶段建议足以支持后续拆解；未决事项必须显式列出。

第一轮不预先创建渲染代码、美术颜色定稿、后端接口、存储等实现 Task。

方案交付并验证后，Planner 才根据真实内容产生第二轮候选，例如：
- 渲染核心代码实现；
- 美术颜色与风格定稿；
- 后端数据接口实现；
- 地图数据存储支持；
- 集成与验收。

这些只是候选：若现有能力可复用、某工作并无独立验收价值、或依赖关系不同，Planner 必须合并、删除、延后或重新组织。方案中列出的工作项不自动变成正式 Task，也不自动获得执行授权。

### 10.3 任务、阶段、项目目标的完成语义

- Task Completed：当前 Task 交付物满足其验收标准。
- Stage Completed：当前阶段需要的 Task/决策/交付已完成，可进入下一轮规划。
- Project Goal Completed：整个项目目标的必要成果完成集成并通过最终验收。

因此，方案 Task 完成只代表方案阶段完成，不代表功能已经实现。

### 10.4 对原实施顺序的调整

原“先 Task Agent Client Binding，再持续 Planner”的技术依赖顺序需要在产品实施上修正：**先把成果驱动的阶段规划、成果验收与下一轮 Plan Revision 闭环定义清楚，再并行落地会话绑定和结果回流。** Agent Client Binding 是执行入口能力，不应反过来决定 Planner 的产品流程。

本补充是产品设计约束，不改变当前代码、Task Ready 人工门或审批语义。
