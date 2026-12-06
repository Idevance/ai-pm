# Task & Interaction Context V1.0 跨仓库 Gap Analysis（只读审查）

> **状态：Initial / 只读静态核查，待独立复审。**
>
> **日期：2026-12-06**
>
> **上位设计：** [Task 与 Interaction Context 契约 V1.0](./task-and-interaction-contract-v1.md)
>
> **范围：** `luqizheng/ai-pm`、`luqizheng/smark-sem`、`luqizheng/smark-linux-runner`、`luqizheng/smark-window-runner`。Knowledge Workers 的独立仓库/运行代码尚未完成逐项核验，因此单独标记为待核实。
>
> **方法限制：** 本轮只读取默认分支文件与代码搜索结果；未 checkout、未运行测试、未检查私有运行环境，也未把 Draft 设计当作已实现能力。结论中的“已有”仅表示在所列文档/代码结构中有明确证据，不代表生产验收通过。

## 1. 总体结论

整体职责方向高度一致，尚未发现需要推翻现有 AI-PM / SEM / Runner 边界的理由。当前主要缺口不是再造执行管线，而是把“业务 Task 分类”和“跨 Task 逻辑交互上下文”映射到现有模型，并核对 Harness 原生会话的实际连续性能力。

| 领域 | 初步结论 | 主要差距 |
|---|---|---|
| AI-PM Task / Run / Revision | **已有基础，需映射** | 现有 Task Contract、Task Revision、Task Run、13 态状态机已存在；新规范不能另建简化状态机或重复实体 |
| 八种一级 Task Type | **待核实 / 可能有语义冲突** | 代码中已有多个 `task_type` 用途，但尚无证据证明它们等同于八种业务一级分类 |
| Task Plan / Dependencies | **已有能力，需核实语义** | 前端已有 Task Plan / Breakdown；需核对延迟创建和多 Task 关联，不应另建 Plan |
| Web Conversation | **已有基础** | AI Collaboration Context / Context Item 已形成独立模型；需要核对 Conversation 与 Task 多对多关联 |
| Harness Interaction Context | **逻辑缺口 / 需要定义映射** | 当前 Session Manager 聚焦 Attempt 生命周期和 Native Session 采集，没有证据证明已有跨 Task 的逻辑 Context 关联 |
| Harness Native Session | **部分已有设计，采集/恢复受限** | Session Manager 已定义 Native Session ID；Resume 默认关闭，且不能假设跨主机或跨 Attempt 可恢复 |
| Delivery / Acceptance | **已有基础，需映射** | 已有 Delivery Manifest、结果提交和验收工作台；新 Envelope 需复用，不应另造一套 |
| MCP | **核心执行工具已有实现，需核实模式覆盖** | `pm_claim_task`、`pm_get_run_context`、`pm_report_progress`、`pm_submit_result` 均有实现；不应新增重复工具。重点核实 A/B 模式凭据、B 模式自动派发与 Harness 用户值守流程 |
| SEM | **职责高度一致，协议/实现仍在演进** | SEM 只运送不透明执行消息，不解释 Task；当前活跃协议仍有 Draft / Review Pending 项 |
| Linux Runner | **职责一致，执行监督实现进行中** | Runner 只管理本地 Harness 进程；进程树/containment 终止证据仍有明确硬化项 |
| Windows Runner | **职责一致，SEM 端到端集成有门禁** | 本地 Supervisor 与桌面监督模式已有设计/实现；WSS 与最终协议必须等待 SEM 双边契约冻结 |
| Knowledge Workers | **待核实** | 需要确认 Worker 是否只消费 Task/Run 上下文并提交候选结果，且不创建第二套 Task 真相 |

## 2. AI-PM 现有资产核对

### 2.1 Task、Revision 与状态机

**已发现：**

- `docs/tasks/ai-pm-task-state-machine-v1.md` 定义了 13 态状态机、审批策略、失败判定、Run 历史、交付门槛与 Outbox 等设计。
- `crates/pm-domain/src/task.rs` 明确引用既有 13 态状态机。
- `delivery.task_run` 及其 `attempt_no` / `supersedes_run_id` 已用于表达执行尝试血缘。
- `delivery.task_revision` 保存目标、Scope、验收标准和 Execution Contract 的版本化快照。
- Task Detail 设计强调页面只是状态投影，不能直接改写服务端状态。

**结论：已有。** 新规范中的 Task / Run / Acceptance 不能另建平行模型，也不能将现有 13 态替换成简单的 Draft/Ready/Running/Completed 枚举。

**需要核实：**

1. 新逻辑字段与现有 Task Revision / Execution Contract / Acceptance Criterion 的逐字段映射。
2. 当前 Task 创建、自动创建、拆分和依赖创建入口的权限守卫。
3. 所有 Task Type 的现有存储位置与策略使用者。

证据：
- `docs/tasks/ai-pm-task-state-machine-v1.md`
- `docs/tasks/ai-pm-task-detail-page-v1.md`
- `crates/pm-domain/src/task.rs`
- `crates/pm-domain/src/task_run.rs`
- `crates/pm-application/src/pm_write/task_revision.rs`

### 2.2 八种 Task Type

**已发现：** `delivery.task.task_type` 是 TEXT（迁移 0013 引入），没有八类业务枚举 CHECK；Task Revision Execution Contract 与 Run Context 读取该字段，策略层按该字符串应用 `organization → project → task_type → task` 四层策略。另有独立的 `integration.intake_task.task_type`，其值为 `kb_analyze`、`pc_analyze` 等知识处理阶段类型，不能与业务 Task Type 混用。

**结论：待核实，不能直接复用或替换。** 八种一级分类是本次确定的业务分类目标；当前 `delivery.task.task_type` 是可扩展文本，可能已有历史值（例如 `architecture`），而 Intake 的 `task_type` 是另一套处理类型。必须建立兼容映射表，不能批量重命名字符串，也不能将 Intake 阶段类型映射成用户可见的 Task Type。

建议 Gap Analysis 下一步从以下位置追踪完整读写链路：
- `crates/pm-application/src/pm_write/task_revision.rs`
- `crates/pm-application/src/intake/`
- `crates/pm-application/src/ai_team_policies.rs`
- `crates/pm-application/src/policy_composition.rs`
- `crates/pm-application/src/run_dispatch/policy.rs`
- `crates/pm-application/src/review/decide.rs`
- MCP DTO / REST DTO / 前端任务表单和筛选器

### 2.3 Task Plan

**已发现：** 前端存在 Task Plan API 和 Task Breakdown 视图（例如 `ai-frontend/src/api/task-plans` 与 `ai-frontend/src/views/project/tasks/breakdown`）。

**结论：已有基础，需核实语义。** 不应新增第二套 Task Plan 或 Work Item 数据模型。后续应确认现有 Plan 是否支持：
- 一个 Plan 关联多个 Task；
- Task 依赖与依赖满足判定；
- 先规划、条件满足后再创建下游 Task；
- Task 从多个 Conversation / Context 中被引用。

### 2.4 Web Conversation / Context Item

**已发现：**

- `docs/ui/smark-pm-ai-collaboration-context-contract-v1.md` 已定义 Conversation Context、Context Item、对象版本引用、交互记录和权限隔离。
- 迁移与代码搜索结果表明 `ai.conversation_context_item` 已落地；它通过 `conversation_id` 归属 Conversation，使用多态 `object_type/object_id` 引用对象。
- 对 Task 这类没有独立内容修订的对象，Context Item 使用 `row_version` 表达乐观锁版本，不得伪装成内容版本。
- 当前 Context Item 的唯一性约束是 Conversation + 对象 + 修订引用；它能让 Conversation 引用 Task，但这本身不等于完整的跨 Task Work Session 生命周期。

**结论：已有 Web Conversation 对象引用基础，不能重建一套 Web Conversation。** 但目前检索到的生产模型主要是“Conversation 附加业务对象”，不等同于一个独立、可持续、跨 Conversation/Harness 的逻辑 Work Session。

**重要补充：** `docs/project-ai-team-v2/ai-pm-project-ai-team-v1-review-draft-05-domain-dispatch-governance-acceptance.md` 曾提出 `ai_work_session` 与 `ai_work_session_task`（M:N）模型，但该文件状态为评审稿/未冻结，并明确提醒这些表是建议模型、并未确认当前代码不存在同等实体。因此它是有价值的历史设计输入，不是已实现或已批准的规范。需要把本次 Interaction Context 设计与该 WorkSession 草案合并评估，不能直接再造一张同义表。

证据：
- `docs/ui/smark-pm-ai-collaboration-context-contract-v1.md`
- `migrations/0019_conversation_context_item.sql`（需按当前迁移实际路径复核）
- `docs/project-ai-team-v2/ai-pm-project-ai-team-v1-review-draft-05-domain-dispatch-governance-acceptance.md`

### 2.5 Harness Session 与 Session Manager

**已发现：** `docs/architecture/server-execution-management/session-manager-design.md` 明确区分：
- 业务 Run；
- Attempt（现有 task_run 行链）；
- Executor Session（进程身份）；
- Runner Process Session；
- Harness Native Session；
- 平台生命周期投影视图。

并规定：
- 一个 Attempt 至多一个 Executor Session 与一个 Harness Native Session；
- Native Session ID 由实际执行 Harness 的主机采集；
- Harness Resume 默认关闭，需按 Harness 版本实测；
- 跨设备不能仅凭复制 Session ID 恢复；
- Interaction Continuation、Process Reattachment、Harness Native Resume 是三种不同能力。

**结论：底层执行 Session 的概念已有；跨 Task 的逻辑 Harness Interaction Context 尚未被证明存在。**

这是本次规范最重要的新增建模差距。建议逻辑上增加“Interaction Context 与 Task 的关联层”，但先核对现有 Conversation / Context Item / Run 字段能否承载；不应为了该逻辑关系直接新增一组重复 Session 表。

**关键未决点：** 一个 Harness 原生 Session 能否安全地跨多个 Task 连续复用。当前每 Attempt 一个 Native Session 的设计不能被本文静默推翻。V1 可先保证“一个逻辑 Interaction Context 关联多个 Task/多个 Native Session”，而原生 Session 跨 Task 复用需逐 Harness 能力验证，并执行 Task 上下文与权限切换守卫。

### 2.6 WorkSession 历史设计与本规范的关系

已有 Project AI Team V1.0 评审稿曾提出 `WorkSession` / `WorkSessionTask`，并建议 M:N 关联多个 Task；但该稿标注为评审稿、未冻结。其设计对象是“用户工作过程”，与本规范的逻辑 Interaction Context 接近。

建议后续架构评审先比较三种选择：
1. 复用现有 Web Conversation + Context Item，并为 Harness Context 增加可追溯关联；
2. 将 WorkSession 作为跨入口的逻辑 Interaction Context，但只在确认现有模型无法表达后再引入；
3. 仅保留关联投影，不新增独立 Session 实体。

评审前不得直接新增 `ai_work_session` 表，也不得把旧评审稿当成用户已批准决策。

### 2.7 MCP 执行工具初步核查

**已发现：** 
- `crates/pm-mcp/src/tools.rs` 定义了 `pm_claim_task`、`pm_get_run_context`、`pm_report_progress` 与 `pm_submit_result` 的参数和处理函数。
- `pm_submit_result` 调用 `pm_application::delivery::submit_delivery` 所在的正式 Delivery 管线，并校验 Run 凭据、generation、仓库 Commit 与测试证据；业务驳回与传输异常有区分。
- `docs/slice-d/ai-pm-slice-d2-mcp-context-v1.md` 与 `docs/slice-d/ai-pm-slice-d4-delivery-v1.md` 已记录工具与服务层实现关系。

**结论：** 本次 Task Contract 不应以“补齐 MCP 工具”为目标。核心执行工具已经存在；后续只需核实它们对 Human Interactive 与 Agent Execution 两种模式的身份/凭据/授权路径是否都符合本次语义，并以测试证据确认，而不是重建工具面。

证据：
- `crates/pm-mcp/src/tools.rs`
- `docs/slice-d/ai-pm-slice-d2-mcp-context-v1.md`
- `docs/slice-d/ai-pm-slice-d4-delivery-v1.md`
- `docs/product/mcp-tool-face-channel-division-v1.md`

## 3. SEM 核对

### 3.1 权威边界

**已发现：** SEM README 与 `docs/architecture/SEM-AUTHORITY-BOUNDARY-AND-EXECUTION-MESSAGE-MODEL.md` 均明确：
- AI-PM 是 Project、Task、业务 Run、审批、业务结果与完成状态的唯一权威。
- SEM 负责不透明执行消息的路由、Runner 绑定、基础设施交付和资源状态。
- Runner 负责本地 Harness 进程监督和 OS 进程事实。
- Harness 通过 AI-PM MCP 获取 Task 上下文并执行业务操作。
- SEM 不解析 Prompt 来推断 Task、审批、完成或重试资格。

**结论：与新规范一致，无需新增 SEM Task 模型。**

### 3.2 协议与实现状态

**已发现：**
- SEM 当前 README 声明架构迁移进行中，未声明生产 SEM 实现完成。
- 新的 Platform–SEM Execution Message Protocol Draft 0.2 是架构审查稿，非规范性最终协议。
- Execution Identity / Lifecycle / Fencing / Delivery Contract 仍标记 Review Pending。
- SEM SDK Consumer Integration Contract 仍是 Draft。
- SEM README 对 Runner WSS 的路线状态、当前未实现范围与其他 Runner 集成文档的门禁描述，需要以当前批准的双边协议为准，不可只依赖旧版 Protocol V1。

**结论：职责边界已有明确方向；不能把所有端到端派发、WSS、身份、交付能力写成已完成。** AI-PM 的 Task Contract 应只依赖已经冻结的业务接口；执行消息细节继续由 SEM 拥有和版本化。

证据：
- `README.md`
- `docs/architecture/SEM-AUTHORITY-BOUNDARY-AND-EXECUTION-MESSAGE-MODEL.md`
- `docs/architecture/sem-sdk-and-consumer-integration-contract-draft.md`
- `docs/protocol/PLATFORM-SEM-EXECUTION-MESSAGE-PROTOCOL-DRAFT.md`
- `docs/protocol/EXECUTION-IDENTITY-LIFECYCLE-FENCING-DELIVERY-CONTRACT-DRAFT.md`

## 4. Runner 核对

### 4.1 Linux Runner

**已发现：**
- README 明确 AI-PM 拥有 Task/Run/业务结果，SEM 拥有 Runner enrollment/调度/执行绑定，Linux Runner 拥有本地进程启动、监督、containment、进程观察和资源遥测。
- CLI Agent/Harness 是 Runner 管理的执行能力，不是独立 Runner，也不负责调度。
- Linux Process Core 已有结构化 argv、输出捕获、密钥脱敏、PID + /proc starttime 证据等能力。
- 进程组只用于信号辅助；必须确认 systemd scope/cgroup 为空后才能释放 Computer 执行槽；不确定时隔离。

**结论：职责与新规范一致。** 进程退出证据属于 Runner/SEM 基础设施事实，不得被解释成业务 Task 完成。

**待核实：** systemd scope/cgroup containment、启动恢复和端到端 SEM dispatch 的最终验收状态；当前 README 明确指出仍有未完成的进程安全硬化工作。

证据：
- `README.md`
- `docs/architecture/CLI-AGENT-EXECUTION.md`
- `docs/architecture/LINUX-PROCESS-CORE-V0.1.md`

### 4.2 Windows Runner

**已发现：**
- Windows Runner 定位为 Desktop Agent Launcher + Process Supervisor。
- Codex / OpenCode / Claude Code 等 CLI Agent 由 Runner profile 启动；Agent CLI 自己通过 smark-mcp 获取和提交业务 Task，Runner 不携带 Task 内容。
- AI-PM 拥有业务 Task/Run/授权/完成；SEM 拥有 Runner 身份、连接、派发与基础设施生命周期；Windows Runner 拥有本地进程和桌面交互。
- Unattended / User-supervised 是 Runner 执行监督模式；GUI 自动化必须依赖交互桌面，不能假设锁屏或用户登出后仍可用。
- SEM WSS 与最终 wire schema 仍有明确的双边合同门禁。

**结论：职责与新规范一致。** User-supervised 是执行监督/用户交互模式，不应直接等同于 Task 的 A/B 业务执行模式。

**待核实：** 最终 WSS 合同、delegated Harness grant、监督模式 wire enum 和端到端联调。不得在 Runner 侧另建业务审批状态机。

证据：
- `README.md`
- `docs/architecture/WR-WINDOWS-ARCH-01.md`
- `docs/architecture/SEM-INTEGRATION.md`

## 5. 当前主要差距与优先级

| ID | 优先级 | 差距 | 当前判断 | 最小处理方向 |
|---|---|---|---|---|
| GAP-01 | P0 | 八种业务 Task Type 与现有 `task_type` 用法未映射 | 存在字段，语义未证明一致 | 建立现有值 → 八种一级类型 → specialization 的映射；先不改库 |
| GAP-02 | P0 | Harness Interaction Context 跨 Task 逻辑关联未证明存在 | Web Context 已有；Native Session 是 per-Attempt | 先做现有 Conversation/Context Item/Run 关联能力核查；优先复用 |
| GAP-03 | P0 | 逻辑 Harness Context 与 Native Session 的跨 Task 复用边界未冻结 | Native Resume 默认关闭；Attempt 绑定约束已存在 | 明确逻辑 Context 可关联多个 Task/多个 Native Session；原生复用按 Harness 单独验收 |
| GAP-04 | P1 | A/B Task 执行模式与 Runner supervision mode 容易混淆 | 两套不同维度 | 明确 Task 执行责任模式与 Runner supervision/admission policy 的映射，不合并枚举 |
| GAP-05 | P1 | Task Plan 延迟创建与依赖能力需对照 | 前端已有 Task Plan | 核查现有 API/状态机；缺口只补行为，不新增 Plan |
| GAP-06 | P1 | Delivery Envelope / Acceptance 与现有 Manifest / Review 模型需字段映射 | 已有 Delivery / Acceptance 工作台与记录 | 建立字段映射与证据模型差异表，不新增平行 Delivery 表 |
| GAP-07 | P1 | Web Conversation 与 Task 多对多关联需核实 | Context Item 模型已有 | 核查现有关联与 API；必要时仅增加关系语义 |
| GAP-08 | P1 | MCP 对 A/B 两种模式的身份与授权路径需核实 | Claim / Context / Progress / Submit 核心工具已实现 | 只核对凭据与权限路径、B 模式派发闭环；不新增重复工具 |
| GAP-09 | P1 | SEM / Runner 端到端协议尚有 Draft / Review Pending 门禁 | 职责已清晰，具体协议未全部冻结 | 继续按 SEM 双边协议工作，不由 AI-PM Task 文档定义 Runner wire schema |
| GAP-10 | P2 | Knowledge Workers 与四类知识域的 Task/Delivery 治理映射未审 | 本轮未读相关仓库代码 | 后续独立核查，保持人工确认与发布门禁 |

## 6. 明确不应做的事情

基于本轮证据，暂时没有理由实施以下改动：

1. 不新增 AI-PM 自有 Agent Runtime、聊天运行时或代码编辑器。
2. 不把 Harness 全量聊天记录复制进 AI-PM。
3. 不在 SEM 或 Runner 中新增 Task / Acceptance 状态机。
4. 不把 Runner 的 Unattended / User-supervised 直接用作 Task Type 或 A/B 模式。
5. 不把一个 Harness Native Session ID 直接绑定成多个 Task Run 的唯一执行身份。
6. 不新增 `ai_work_session` / `ai_work_session_task` 平行表；Project AI Team V1.0 评审稿中的该模型已在 V2 对齐比较中判定为“先调和再立”，不能照稿建表。
7. 不新增与现有 Task Plan、Task Revision、Task Run、Delivery Manifest、Conversation Context 重复的表。
8. 不因本次逻辑契约而新增 MCP 工具；现有核心执行工具已实现，先核对凭据和模式覆盖。
9. 不因 Harness Session 共享而继承权限、Scope、仓库写权限或知识发布权限。
10. 不将 Runner 进程退出、SEM 资源释放或 Harness 文本声明解释为业务 Task 完成。
11. 不在 SEM/Runner 协议尚未冻结时自行猜测 wire 字段或提前实现生产客户端。

## 7. 建议下一步核查顺序

建议继续保持只读，先在 AI-PM 内完成最关键的两个核查，再进入多仓协议对照：

1. **GAP-01：Task Type 全链路映射**——从数据库约束、Domain、Application、MCP、REST、前端、策略配置追踪所有读写点。
2. **GAP-02 / GAP-03：Interaction Context 数据映射**——核对 Web Conversation、Context Item、Task、Task Run、Harness Native Session 的现有关系和 API；给出“逻辑 Context 关联多个 Task，但 Native Session 仍按 Attempt 记录”的最小模型。
3. G5：Task Plan API / DB / 依赖模型对照。
4. G6：Delivery / Acceptance / Evidence 对照。
5. G7：MCP 工具清单、权限、集成测试逐项盘点。
6. G8：SEM SDK、执行消息协议、Linux/Windows Runner 双边合同对照。
7. G9：Knowledge Workers 及 KB / PC / Project Cognition / Product Cognition 治理核查。

完成这些核查后，再提出一个最小变更清单；未得到单独授权前，不开始数据库迁移、API 改造或 Runner/SEM 协议实现。

---

**结论：目前最重要的增量是“跨 Task 的逻辑 Harness Interaction Context 关联”，而不是重造 Harness Session Manager。Task Type 映射是另一项 P0 核查；其余大部分领域已有模型或明确的权威边界，应先复用。**
