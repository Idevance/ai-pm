# Interaction Context Contract V1.0 — Web Conversation 与 Harness Session 边界

- 日期：2026-12-06
- 状态：架构审查补充稿（随外部 Agent 调度与成果治理统一架构 PR #29 评审）
- 上位文档：`docs/architecture/external-agent-orchestration/ai-pm-external-agent-orchestration-consolidated-architecture-v1.0.md`
- 适用：AI-PM、MCP、SEM、Windows/Linux Runner 与外部 Harness
- 本文件只定义交互上下文边界，不新建通用 Agent Runtime、聊天系统或 Work Session 数据库。

## 1. 核心结论

1. **Harness 是大部分 Agent Task 的主要对话、协作与执行环境。**
2. **AI-PM Web 是项目管理和业务交互入口**，主要处理需求理解与分析、客户资料/表格/样例提交、业务决策、审批、正式确认、任务规划和成果查看。
3. A 模式（用户主导/有人值守）可以直接在成熟 Harness 中进行；A 模式不等于 AI-PM Web Conversation。
4. B 模式由 AI-PM 按授权经 SEM / Runner 调度成熟 Harness 执行。
5. 一个 Harness 对话过程可以先后处理多个 Task；每个 Task 仍有独立目标、Scope、授权、Run、Delivery 和 Acceptance。
6. Task、Run、Harness Native Session、Runner Process Identity 和 AI-PM Web Conversation 是不同概念，不得合并。
7. **本契约不要求新增 `ai_work_session` / `ai_work_session_task` 表。** 先复用现有 Conversation Context、Task Run 和 Harness Native Session 记录；若仍有无法表达的缺口，必须单独提交最小模型 ADR。

## 2. 交互入口职责

| 入口 | 主要职责 | 典型场景 |
|---|---|---|
| AI-PM Web | 项目业务交流、需求入口、资料收集、确认/审批、项目级规划 | 需求分析、客户资料收集、提供表格格式和样例、确认业务流程、正式决策 |
| Harness | 专业工作过程与 Agent 协作 | 技术调研、架构设计、编码、测试、代码审查、技术文档、知识整理，以及用户需要持续值守的专业任务 |
| MCP | Harness 与 AI-PM 业务能力的受控接口 | 获取 Task/Run 上下文、读取允许的知识、报告进度/阻塞、提交成果/证据、提出知识变更 |
| SEM / Runner | B 模式执行基础设施 | 选择 Runner、启动 Harness、监督进程、回传基础设施事实 |

AI-PM Web 可以创建 Task，也可以让用户提交客户原始资料。它不必承载后续 Harness 执行期间的全部对话。反过来，Harness 对话也不意味着 AI-PM 必须复制完整聊天记录。

## 3. 五种身份必须区分

| 概念 | 定义 | 权威/归属 |
|---|---|---|
| AI-PM Web Conversation | 用户与 AI-PM 的项目业务对话 | AI-PM 的 `ai.conversation` / `conversation_message` |
| Harness Native Session | Codex、Claude Code 等 Harness 自己创建和维护的原生会话 | Harness 与执行该 Harness 的主机 |
| Harness Interaction Context | 对一段连续 Harness 工作过程的逻辑关联标识；可用于关联多个 Task | 仅是关联语义，不是新的 Agent Runtime 或第二套聊天存储 |
| Task / Run | 项目业务目标与一次获授权的执行尝试 | AI-PM Platform |
| Runner Process Identity / Executor Session | OS 进程及执行器会话的身份、启动、退出与恢复事实 | Runner / Platform Session Manager 按既有边界管理 |

不得将 `executor_session` 当作 Harness Native Session ID。Harness Native Session ID 由实际运行 Harness 的执行主机采集。Runner 进程退出只证明执行进程事实，不代表业务 Task 已完成。

## 4. 多 Task 对话与关联规则

### 4.1 一个 Harness Interaction Context 可以关联多个 Task

例如，同一段用户值守的 Harness 工作交流可以先后完成：

1. `DISCOVERY`：调查当前架构与约束；
2. `DESIGN`：根据调查结果形成方案；
3. `IMPLEMENTATION`：在方案获得所需批准后实施；
4. `VALIDATION`：验证实施结果。

它们是独立 Task，而不是把一个 Task 无限扩张。每个 Task 都必须有自己的目标、Scope、Acceptance Criteria、权限检查和 Delivery。前一个 Task 的 Delivery 可以作为后一个 Task 的输入，但不能自动批准后续 Task 或扩大权限。

### 4.2 一个 Task 可以跨多个 Harness Session

例如，Harness 崩溃、Runner 故障、切换设备或更换 Harness 后，用户可以重新开启会话继续同一个 Task。必须创建/关联新的 Run 或 Attempt（按现有状态机），保留原有 Run 和 Delivery 历史，不得覆盖或伪造 Resume。

### 4.3 Harness Native Session 跨 Task 复用是条件能力

逻辑 Interaction Context 可以跨多个 Task；但是否可以让**同一个 Harness Native Session ID**跨 Task 使用，取决于 Harness 本身是否支持、Session Manager 的 Attempt 绑定规则、上下文切换是否可靠，以及是否能够重新注入新 Task 的 Scope/权限/验收标准。

- 默认不假设所有 Harness 支持原生 Session 跨 Task 复用。
- 若 Harness 不支持安全切换，或平台不能证明 Task 上下文已切换，则为新 Task 建立新的 Native Session。
- 即使原生 Session 被复用，新 Task 仍必须重新检查授权；不能从聊天历史推断权限。
- 不得将一个 Native Session ID 当作多个 Run 的唯一身份或替代 Run/Attempt 血缘。

现有 Session Manager 的 per-Attempt Native Session 采集与 Resume 默认关闭规则继续有效；本契约不推翻该设计。

### 4.4 生命周期独立

- Task 完成、失败、暂停或阻塞，不自动关闭 Harness Interaction Context。
- Harness Interaction Context 结束，不自动取消已独立派发的后台 Run。
- AI-PM Web Conversation 关闭，不自动终止 Task 或 Run。
- 用户停止与 Harness 对话，不等于 Harness 进程已退出。
- 后台 Run 可以在用户暂时不交互时继续，但必须符合该 Task 的执行授权和监督策略。
- 多个 Task 可关联同一逻辑 Context；是否允许多个 Run 同时执行，继续由现有并发策略、Runner 资源和工作区唯一所有权规则决定。

## 5. A/B 模式与交互入口

| 模式 | 执行/监督含义 | 主要交互入口 | 是否必须 SEM/Runner |
|---|---|---|---|
| A — `HUMAN_INTERACTIVE` | 用户主导，持续参与；Agent 协助分析、整理、执行或提交结果 | 通常是用户自己的 Harness；业务资料收集/正式决策可在 Web | 否 |
| B — `AGENT_EXECUTION` | AI-PM 按授权调度成熟 Agent，可无人值守；需人类决策时暂停/升级 | AI-PM 调度，Harness 执行 | 是（标准路径） |

A/B 是 Task 的执行模式；Runner 的 `unattended` / `user_supervised` 是执行基础设施监督策略，两者是不同维度，不得合并为同一枚举。

A 模式用户可能在 Harness 中完成多轮讨论，也可能亲自联系客户、操作外部系统或收集资料，再将结果贴给 Harness 经 MCP 提交。Delivery 必须区分：
- Harness 实际执行并可验证的事实；
- 用户亲自完成并提交的事实；
- 客户/外部来源提供的原始资料；
- 平台自动验证得到的证据。

不能把用户贴入的结果错误归因成 Harness 独立执行成功。

## 6. Web Conversation 与既有 DK-0 的边界

现有 DK-0 对话编排设计把 `ai.conversation` 定义为 AI-PM 原生业务对话入口：需求澄清、访谈、资料理解、需求草稿和用户确认。它不是外部 Harness 的聊天存储，也不是通用 Work Session。

因此：

- Web Conversation 可产生、澄清或关联 Task。
- 客户资料可以通过 Web 提交并形成有来源/提交者/时间/版本信息的输入。
- 需要外部专业执行的 Task 进入 Harness，不要求 Web Conversation 与 Harness Session 对话互通。
- 需求、正式确认、审批与知识治理继续走各自既有业务服务和人工权限守卫。
- 不因本契约把 `ai.conversation` 改造成跨 Task Work Session。

## 7. 权限与上下文切换

每次切换到新 Task 时，Harness 必须从 AI-PM 获得当前 Task 的明确上下文，至少包括目标、Scope、输入引用、约束、验收标准和本次 Run 有效授权。

- Session 关联不授予权限。
- Task A 的 Scope、仓库写权限、知识写入权限不得继承给 Task B。
- 资料在聊天历史中可见，不代表允许将其用于其他 Task 或修改其来源对象。
- 新 Task 必须重新执行项目权限、创建者权限、Task 授权和执行策略检查。
- 超出 Scope 或缺少权限时，暂停受影响操作并请求授权。
- 业务确认、需求批准、ADR 决策、知识发布和高风险操作继续遵循人工审批边界。

## 8. 八种一级 Task Type

统一业务 Task Type 采用以下八类：

| Type | 定义 | specialization 示例 |
|---|---|---|
| `DISCOVERY` | 调研、调查、信息收集 | `technical_research`、`product_research`、`incident_investigation` |
| `ANALYSIS` | 评估、比较、影响与风险分析 | `business_analysis`、`impact_analysis`、`risk_analysis` |
| `DESIGN` | 业务、产品、架构、技术与接口设计 | `business_process`、`system_architecture`、`api_design`、`database_design` |
| `IMPLEMENTATION` | 编码、修复、配置、集成、迁移 | `feature`、`bug_fix`、`refactor`、`integration`、`migration` |
| `VALIDATION` | 测试、实验与验证 | `functional_test`、`regression_test`、`performance_test`、`experiment` |
| `REVIEW` | 代码审查、安全审计、独立复审 | `code_review`、`architecture_review`、`security_audit`、`independent_review` |
| `DOCUMENTATION` | 文档编写、整理、知识提取 | `specification`、`technical_documentation`、`knowledge_extraction` |
| `OPERATION` | 部署、发布、监控、故障处理 | `deployment`、`release`、`backup_recovery`、`incident_response` |

二级 specialization 可扩展，由 AI 自动识别，不要求用户选择。Task Type 是业务工作分类，不是执行工具、Role、Harness Profile 或监督模式。

**兼容性要求：** 当前 `delivery.task.task_type` 为 TEXT，且被四层策略（organization/project/task_type/task）使用；另有 `integration.intake_task.task_type` 表示 KB/PC Intake 子任务类型。两者不得混淆。将现有字符串迁移到八类业务分类前，必须先完成旧值映射、策略兼容和历史数据审计；不得直接加 CHECK 或批量重命名。

## 9. 与现有模型的复用规则

- `ai.conversation` / `ai.conversation_context_item`：用于 AI-PM Web 对话和对象级上下文，不改造成 Harness 聊天系统。
- `delivery.task` / Task Revision / Acceptance Criteria：唯一业务 Task 与契约权威。
- `delivery.task_run`：一次 Run/Attempt；现有 `attempt_no`、`supersedes_run_id` 和租约/世代规则继续有效。
- `task_run.harness_session_id` / `harness_kind`：记录具体 Attempt 的 Harness 原生 Session 事实。
- `delivery.task_interaction` / `continuation` / HIR：继续表达执行期阻塞、人工介入和恢复；它们不自动成为通用 Work Session。
- `plan.task_plan_revision`：继续表达规划版本与依赖，不与交互上下文合并。
- MCP 现有 `pm_claim_task`、`pm_get_run_context`、`pm_report_progress`、`pm_submit_result` 是执行交互的既有业务工具；本契约不新增重复工具。但 PR #29 AOR-07 已记录 MCP 工具权限映射和“正式人工确认不得通过 MCP”边界的 P1 安全缺口；这些问题必须先修复/验收，不能因为工具存在就推断授权安全。
- SEM / Runner 只处理执行基础设施事实，不保存第二份 Task 或 Acceptance 状态。

## 10. 现状差距与实施前置核验

| ID | 项目 | 已有事实 | 待核验/缺口 |
|---|---|---|---|
| IC-01 | Web Conversation | `ai.conversation`、消息、Context Item 已存在；Task 可作为 Context Item 引用 | 不等同于跨入口 Work Session；不应扩张其语义 |
| IC-02 | Harness Native Session | Session Manager 已规划/实现 per-Attempt Session ID 采集；Resume 默认关闭 | 不同 Harness 是否支持安全跨 Task 复用需逐个验证 |
| IC-03 | 逻辑 Interaction Context | PR #23 的历史 WorkSession 草案未冻结；V2 代码对齐报告明确不应照稿建新表 | 先判断是否可用现有引用/关联表达；确有必要才另提 ADR |
| IC-04 | A 模式长时交互 | MCP Claim / Context / Progress / Submit 核心工具已有实现 | 长时间等待客户/用户、暂停恢复、租约与证据归因需端到端核验 |
| IC-05 | B 模式 Harness Session | SEM/Runner 职责已分开；Platform 保持 Task/Run 权威 | SEM/Runner 的真实 E2E 与 Run-bound Harness delegated grant 仍按 PR #29 AOR-10 门禁 |
| IC-06 | Task Type | `delivery.task.task_type` TEXT 可存储，四层策略使用字符串键 | 八类业务分类与现有历史值、策略键、Intake 类型映射未完成 |
| IC-07 | Generic Delivery | Git Delivery 主链已有；非 Git 交付仍是 PR #29 AOR-06 核心缺口 | 客户表格、流程文档、创意/业务设计等需要统一非 Git Delivery 与来源归因 |
| IC-08 | MCP 安全 | Claim / Run Context / Progress / Submit 核心工具已存在 | PR #29 AOR-07 记录工具最小权限映射与人工确认隔离 P1 缺口；需 fail-closed 工具分类和 Run-bound 委托凭据验收 |

## 11. 禁止的过度建设

1. 不建设 AI-PM 自有 Harness、Agent Loop 或完整聊天 Runtime。
2. 不复制 Harness 完整聊天历史到 AI-PM。
3. 不新增 `ai_work_session` / `ai_work_session_task` 表来重复表达旧评审稿中的 WorkSession 概念。
4. 不把 Task、Run、Harness Native Session、Executor Session、Runner Process Identity 合并。
5. 不把 Task 完成等同于 Session 关闭或进程退出。
6. 不把共享 Session 当作权限继承机制。
7. 不因八种 Task Type 新增八个专业 Agent 或八套执行流程。
8. 不因本契约新增 MCP 工具或 SEM wire schema。
9. 不把 Runner 的 Unattended / User-supervised 当作 A/B Task 执行模式。
10. 不在完成旧 Task Type 映射前修改现有策略键或历史 Task 数据。

---

**本文件是 PR #29 统一架构审查的补充契约。它明确 Web 与 Harness 的交互职责、八种业务 Task Type 和 Session 边界，不授权数据库迁移、API 改造或跨仓协议实现。**
