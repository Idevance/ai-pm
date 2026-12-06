# Task 与 Interaction Context 契约（V1.0 · 设计草案）

> **状态：Draft / 待架构评审。** 本文记录已确认的产品原则并给出统一逻辑契约；不授权直接修改数据库、API、MCP、SEM 或 Runner 实现。
>
> **适用范围：** Cognivance（GitHub 仓库暂名 `luqizheng/ai-pm`）及其 MCP、SEM、Runner、Harness 集成。
>
> **核心结论：Task 是管理单位，不是对话单位；Harness 是大多数 Agent 工作的主要交互与执行环境；AI-PM Web 是项目管理和业务交互入口。**

## 1. 目标与非目标

### 1.1 目标

建立一套跨 AI-PM、MCP、SEM、Runner 与成熟 Harness 的统一任务和交互上下文约定，使平台能够：

1. 从项目对话、客户资料提交、人工决策或执行端工作中识别工作目标，并在授权范围内创建 Task。
2. 通过成熟 Harness 完成绝大多数 Agent 执行工作，不在 AI-PM 内重新实现 Agent 编码或通用对话运行时。
3. 允许一次 Web Conversation 或一个逻辑 Harness Interaction Context 关联多个 Task。
4. 允许一个 Task 跨多个 Run、Harness Session 或执行端继续推进，保留完整历史。
5. 使用统一 Delivery 与 Acceptance 记录成果、证据和验收，不依赖对话文本作为完成凭据。
6. 让 AI-PM 保持 Task、Run、权限、审批、交付和审计的业务权威。

### 1.2 非目标

本规范不要求：

- AI-PM Web 承载所有 Agent 对话或完整 Harness 聊天记录。
- AI-PM 自研 Agent、Harness、终端、代码编辑器或通用 Agent Runtime。
- 把 Harness 的原生会话、Runner 进程会话、业务 Run、Task 或 Web Conversation 合并成一个对象。
- 新增微服务、消息中间件或第二套 Task 状态存储。
- 立即重构现有 Task 状态机、Run 表、MCP 工具或 SEM Session Manager。
- 将每条用户消息都转换成 Task。

## 2. 核心架构原则

### 2.1 交互入口分工

| 入口 | 定位 | 典型工作 |
|---|---|---|
| **AI-PM Web** | 项目管理与业务交互入口 | 需求分析与澄清、客户资料/表格/样例提交、项目决策、审批、正式确认、任务规划、结果查看 |
| **Harness** | Agent 工作的主要交互与执行入口 | 技术调研、架构分析、设计、编码、修复、测试、代码审查、技术文档、知识提取，以及需要人持续值守的 Agent 工作 |
| **MCP** | Harness/Agent 与 AI-PM 业务能力之间的连接协议 | 读取任务上下文、提交活动、请求决策、提交 Delivery、读取项目知识、请求授权操作 |
| **SEM** | 执行调度与执行端协调 | Runner 选择、派发、claim 协调、控制通道、执行恢复与交接 |
| **Runner** | 执行端监督器 | 管理本机 Harness 进程、进程身份、资源与退出证据 |
| **Harness** | 被调度的成熟 Agent 工具 | 自身对话、上下文、工具调用、代码/文件工作及其原生 Session |

**A 模式（有人值守）不等于 AI-PM Web 对话。** 用户可以在 Harness 内持续参与 Agent 工作；AI-PM 仍负责 Task、授权、状态和交付治理。B 模式由 AI-PM/SEM 调度执行端，按授权无人值守执行。

### 2.2 权威边界

| 信息 | 权威方 |
|---|---|
| Project / Task / Task Revision / Task 状态 / 业务 Run / Lease / Generation / 权限 / 审批 / 审计 | AI-PM Platform（PostgreSQL 与现有业务服务） |
| 正式项目知识正文 | 约定的 Markdown + Git 权威源 |
| 知识索引与检索投影 | 可重建的派生数据 |
| Harness 原生会话内容与原生 Session ID | 实际运行 Harness 的执行主机及 Harness |
| Runner 进程存活、PID/进程身份、OS 退出观察 | Runner / OS 进程监督事实 |
| SEM 派发与控制通道投递记录 | SEM 私有持久化；不得成为 Task/Run/Lease 的第二业务权威 |
| 交付与验收结论 | AI-PM Delivery / Acceptance 业务记录；不能由聊天文本替代 |

### 2.3 不重复实现原则

AI-PM 负责调度和治理成熟 Agent 工具，不负责开发新的 AI 编码工具或通用 Agent Runtime。Harness 的聊天历史、工具交互和上下文管理优先由 Harness 自己提供。平台只采集完成管理、审计、恢复和验收所需的最小事实与引用。

## 3. Task Contract

### 3.1 Task 定义

Task 是一个具有明确目标、范围、责任、授权、依赖和验收条件的独立工作单元。Task 不是一段对话，也不是一次进程执行。

- 一个 Task 可以包含多个有序步骤；仅当工作需要独立负责人、权限、交付验收或生命周期时才拆分为多个 Task。
- 一个 Task 可以经历多个 Run；失败的 Run 不自动使 Task 失败，也不覆盖历史 Run。
- 一个 Task 可以关联零个或多个 Web Conversation / Harness Interaction Context。
- Task 的创建与执行是两个独立的授权判断。
- 创建 Task 不意味着自动获得代码写入、部署、发布或知识发布权限。

### 3.2 一级 Task Type

V1 业务分类采用以下八种一级类型：

| Type | 适用范围 | 二级 specialization 示例 |
|---|---|---|
| `DISCOVERY` | 调研、调查、信息收集 | `technical_research`、`product_research`、`incident_investigation` |
| `ANALYSIS` | 评估、比较、影响与风险分析 | `business_analysis`、`impact_analysis`、`risk_analysis` |
| `DESIGN` | 业务、产品、架构、技术与接口设计 | `business_process`、`system_architecture`、`api_design`、`database_design` |
| `IMPLEMENTATION` | 编码、修复、配置、集成、迁移 | `feature`、`bug_fix`、`refactor`、`integration`、`migration` |
| `VALIDATION` | 测试、实验与验证 | `functional_test`、`regression_test`、`performance_test`、`experiment` |
| `REVIEW` | 代码审查、安全审计、独立复审 | `code_review`、`architecture_review`、`security_audit`、`independent_review` |
| `DOCUMENTATION` | 文档编写、整理、知识提取 | `specification`、`technical_documentation`、`knowledge_extraction` |
| `OPERATION` | 部署、发布、监控、故障处理 | `deployment`、`release`、`backup_recovery`、`incident_response` |

二级 specialization 可扩展，不要求用户手工选择；AI 可根据目标识别。不得将执行模式、工作性质、优先级、风险等级、能力或权限混入 Task Type。

> **兼容性提醒：** 现有代码中已有多处 `task_type` 字段及既有语义。以上八类是业务分类目标，不代表可以直接重命名现有枚举、事件类型、策略键或数据库字段。必须在 Gap Analysis 中逐项映射并识别兼容性风险。

### 3.3 Task 必要信息

Task 的逻辑契约至少表达：

| 分组 | 信息 |
|---|---|
| Identity | `task_id`、`project_id`、标题、一级类型、可选 specialization、创建者与创建时间 |
| Objective | 目标、描述、背景、范围、明确的范围外事项 |
| Constraints | 约束、依赖、参考资料、输入资料及其版本/来源 |
| Execution | 执行模式、责任主体/执行策略、所需能力、授权权限、步骤 |
| Acceptance | 验收标准、预期交付物、必需证据、完成条件 |
| Management | 状态、优先级、风险评估、截止时间（可选） |
| Knowledge | 知识目标、知识引用、允许提出的知识变更类型与治理要求 |

字段的物理存储应复用现有 Task / Task Revision / Execution Contract / Acceptance Criterion / Knowledge Ref 等模型。此表是逻辑信息清单，不是新增数据库表指令。字段缺省、版本快照、审计与并发控制以现有实现为基础评估。

### 3.4 执行模式

| 模式 | 语义 | 常见入口 |
|---|---|---|
| `HUMAN_INTERACTIVE`（既有 A 模式） | 人负责工作并持续参与，Agent 协助执行；用户可在 Harness 中多轮交互，也可在 Web 提供业务资料/决策 | Harness 或 AI-PM Web，按工作性质选择 |
| `AGENT_EXECUTION`（既有 B 模式） | AI-PM 按授权调度 SEM / Runner / Harness 执行，可无人值守；需要人工决策时暂停并请求介入 | AI-PM 调度，Harness 执行 |

执行模式表达 Task 的监督方式，不是 Task Type。实际每个 Run 还应记录真实执行者、Harness、Runner 和执行事实。不得因 Task 选择 A 模式就推断必须使用 Web，也不得因 B 模式就假设所有动作均已获授权。

### 3.5 Task 自动识别与拆分

对话/输入识别结果：

- `DISCUSSION`：普通讨论，不创建 Task。
- `DECISION`：形成决定或决策候选；按确认权限记录，不因讨论结束就自动创建执行 Task。
- `QUESTION`：需要回答的问题，不创建 Task。
- `ACTION`：有明确工作目标，在授权范围内创建 Task。
- `FOLLOW_UP`：后续工作；依赖未满足时可先进入计划，不必立即创建可执行 Task。

允许在项目授权范围内自动创建 Task；创建权限不等于执行权限。拆分原则：独立责任人、权限边界、交付验收或生命周期通常拆分；仅仅多个步骤、多个文件或多个工具调用通常不拆分。优先按依赖逐步创建下游 Task，避免提前产生大量不可执行任务。

## 4. Task Plan 与依赖

Task Plan 是可选的计划/依赖组织对象，不是对话 Session，也不替代 Task。

- 简单工作可直接创建单个 Task，不强制建立 Task Plan 或额外 Work Item。
- 复杂工作可先建立计划，列出目标、工作项、依赖与预期 Task。
- 采用延迟创建：仅在前置条件满足或即将执行时创建下游 Task。
- 一个 Task Plan 可以包含多个 Task；Task 也可以作为独立工作存在。
- Task Plan 的状态不替代各 Task 的权威状态。

现有 Task Plan 功能与本节语义应在 Gap Analysis 中对照；不新增平行的 Plan 实体或依赖图。

## 5. Run / Attempt Contract

Run 表达一次具体执行尝试，与 Task 分离。

- Task 可有多个 Run/Attempt；历史记录只追加，不覆盖。
- 每次重新执行应形成新的 Attempt 记录并保留前序血缘。
- Run 记录执行者、Harness 类型/版本、Runner、开始结束时间、实际状态、失败原因、执行事件及必要的输入上下文快照/引用。
- Run 失败不等于 Task 失败；是否重试、阻塞或终止由现有状态机和失败判定规则决定。
- Task 的 A/B 执行模式与 Run 的真实 executor_type、Harness、Runner 身份不得混为一谈。
- SEM/Runner 上报的是执行事实；Platform 校验后更新业务 Run 状态。SEM 不持有第二份 Task 或 Lease 权威。

### 5.1 Harness 与 Session 事实

必须区分：

1. **Harness Interaction Context（逻辑交互上下文）**：为一次连续的人-Agent 工作过程提供关联标识；可关联多个 Task。
2. **Harness Native Session（Harness 原生会话）**：由具体 Harness 创建和管理的原生会话标识及历史。
3. **Executor Session（执行进程会话）**：平台/执行器为 spawn 的进程记录的身份。
4. **Runner Process Identity**：OS 层进程身份与生命周期事实。
5. **Run / Attempt**：平台业务执行记录。

以上 ID 不得混用。特别是 `executor_session` 不是 Harness Native Session ID；Harness 原生 Session ID 必须由实际运行 Harness 的执行主机采集。

## 6. Interaction Context Contract

### 6.1 两类交互上下文

| 对象 | 定义 | 主要职责 |
|---|---|---|
| **AI-PM Web Conversation** | 用户与 AI-PM 在 Web 中的业务交流 | 需求澄清、客户资料提交、项目决策、审批、任务规划与管理 |
| **Harness Interaction Context** | 用户与成熟 Harness/Agent 在 Harness 中进行的连续工作交流 | Agent 执行期间的上下文、用户指导、问题澄清、工具交互与工作连续性 |

二者可以通过引用关联，但不合并成一个 Conversation 实体，也不要求 AI-PM 复制完整聊天记录。

### 6.2 多 Task 关联

- 一个 Web Conversation 可以关联零个或多个 Task。
- 一个 Harness Interaction Context 可以关联一个或多个 Task。
- 一个 Task 可以关联多个 Web Conversation 和多个 Harness Interaction Context。
- 关联关系应表达角色/用途，例如 `created_from`、`execution_context`、`follow_up_context`、`decision_context`，但具体枚举应在实现前与现有数据模型核对。
- 一个 Interaction Context 可以有一个当前焦点 Task，但不得假设同一时刻只能关联一个活动 Task。
- 同一上下文可以先后推进多个 Task；Task 完成、失败、阻塞或暂停不自动关闭 Interaction Context。

### 6.3 Task 跨 Session 与 Session 跨 Task

两种情况均需在逻辑上支持：

- **一个 Task 跨多个 Session：** 例如原 Harness 中断、换 Harness/Runner、重新开会话继续工作；新 Session 关联原 Task，新的 Run/Attempt 保留历史。
- **一个 Session 关联多个 Task：** 例如在同一 Harness 工作交流中先完成调研，再创建设计 Task，之后执行已授权的实现 Task；每个 Task 保留独立目标、授权、Run、Delivery 和 Acceptance。

但必须区分逻辑关联与 Harness 原生能力：本规范不保证任意 Harness 都能把同一个原生 Session 安全地跨 Task 复用。是否可复用取决于 Harness 能力、上下文隔离、权限边界和现有 Session Manager 约束；未验证时应建立新的 Harness Native Session 或新的 Attempt，不得伪称原生 Resume。

### 6.4 生命周期与并行关系

- Interaction Context 的打开/关闭不等于 Task 或 Run 的开始/结束。
- Task 完成、失败、取消或暂停不自动关闭关联的 Web Conversation / Harness Interaction Context。
- Web Conversation 关闭不应自动取消已经独立派发的后台 Run。
- Harness 交互暂停或用户离开不自动证明 Harness 进程已停止。
- 后台 Run 可以在用户暂时不交互时继续执行，前提是该 Task 的执行授权和监督策略允许。
- 等待用户输入、等待业务审批、等待 Runner/进程事实、等待外部依赖是不同等待原因，不得压缩成单一“Session paused”状态。
- 同一 Session 下可存在多个关联 Task 和多个 Run；是否允许同时执行多个 Run，仍受项目并发策略、Runner 资源与工作区唯一所有权规则约束。
- Session 关闭只关闭该交互上下文，不得隐式删除聊天历史、Run、Delivery 或审计记录。

### 6.5 权限隔离

- Session 关联不授予权限。
- 每个新 Task 都必须独立检查项目授权、创建者权限、任务策略、执行能力和所需操作权限。
- Task A 的权限不得因为共享 Harness Interaction Context 而自动继承给 Task B。
- Agent 请求扩大 Scope 或新增权限时，必须暂停受影响动作并请求授权。
- 上下文中可见的资料不等于允许修改资料；正式需求确认、架构决策、知识发布、生产操作等仍按各自审批治理执行。
- 任务切换时，Harness 应收到当前 Task 的明确目标、范围、授权与验收标准，不能仅依赖聊天历史推断新 Task 的权限。

### 6.6 最小关联信息（逻辑模型）

建议以关联记录表达，而不是在 Conversation 上只放单一 `active_task_id`：

| 字段 | 含义 |
|---|---|
| `interaction_context_id` | 逻辑交互上下文 ID |
| `context_kind` | `web_conversation` / `harness_interaction` |
| `external_context_id` | Web Conversation ID 或 Harness 侧逻辑 Context ID |
| `task_id` | 关联 Task |
| `relationship` | 创建来源、执行上下文、后续工作或决策上下文等 |
| `is_focus` | 是否为当前 UI/交互焦点（非 Task 状态） |
| `linked_at` / `unlinked_at` | 关联时间；历史关系可审计 |

这是逻辑数据形状，不要求立即新增独立表。若现有 Conversation、Context Item、Task Run 和 Harness Session 字段可表达，则优先复用。

## 7. Delivery Contract

所有正式完成的 Task 都必须有可追溯的 Delivery。Delivery 是结果记录，不是聊天消息。

### 7.1 通用 Envelope

| 字段 | 语义 |
|---|---|
| `delivery_id` | 交付记录 ID |
| `task_id` / `run_id` | 所属 Task 与产生该交付的 Run |
| `delivery_version` | 交付版本；历史版本保留 |
| `summary` | 面向人的简要结果摘要 |
| `result` | 按 Task Type 组织的类型专用结果 |
| `artifacts[]` | 文件、Commit、PR、报告、外部资料等制品引用 |
| `evidence[]` | 可验证的测试、来源、执行结果或审批证据 |
| `limitations[]` | 已知限制与未验证事项 |
| `remaining_work[]` | 尚未完成或建议后续处理事项 |
| `submitted_by` / `submitted_at` | 提交主体与时间 |

验收是独立记录，不应让 Delivery 与 Acceptance 各自维护互相矛盾的最终状态。Delivery 表达提交事实和版本；Acceptance 记录针对具体 Delivery 版本的验收结论。

### 7.2 按 Task Type 的结果内容

| Task Type | 专用结果要点 |
|---|---|
| DISCOVERY | 研究问题、来源、发现、证据、未知项、置信度 |
| ANALYSIS | 分析范围、假设、比较维度、影响、风险、结论与置信度 |
| DESIGN | 问题陈述、方案、备选项、决策理由、架构/接口、风险、实施计划、开放问题 |
| IMPLEMENTATION | 仓库、基线 SHA、分支/工作区、HEAD/Commit、变更文件、测试、CI、PR、工作树状态 |
| VALIDATION | 测试范围、用例、环境、执行结果、通过/失败/跳过项及证据 |
| REVIEW | 审查范围、发现项、严重性、证据、建议与阻断问题 |
| DOCUMENTATION | 新建/修改文档、来源引用、一致性检查、知识候选 |
| OPERATION | 目标环境、前置条件、操作步骤、执行结果、验证与回滚状态 |

专用字段按任务实际需要设为必填或可选；不得要求所有任务填写所有字段。

### 7.3 代码交付证据

正式代码实现应提供可追溯 Git 证据，包括适用的仓库、基线、分支/工作区、HEAD/Commit、变更文件和测试/CI 结果。不得伪造 SHA；没有 Commit 就明确说明没有 Commit。CI 尚未完成不得标记 PASS。代码审查或纯调研任务不应被强制要求创建代码分支。

### 7.4 知识交付

Agent 可以提出知识变更候选，但不得自行把候选发布为正式知识。知识正文的权威源、人工确认、发布和索引重建继续遵循既有 KB、PC、Project Cognition、Product Cognition 治理规范。

## 8. Acceptance Contract

Acceptance 是独立的验收记录，至少评估：

1. **Completeness**：是否完成 Task 目标、范围和预期交付物。
2. **Correctness**：结果是否正确，是否满足验收标准。
3. **Evidence**：证据是否充分、可追溯且能支持结论。

Acceptance 记录应关联 Delivery 版本、验收者、逐条标准结果、结论、理由和时间。建议结果为 `PENDING`、`ACCEPTED`、`REJECTED`、`REVISION_REQUIRED`；最终枚举必须与现有验收模型对账后确定。

技术性、可自动判定的验收可按策略由系统执行；业务决定、正式需求确认、架构决策、正式知识发布及其他受保护操作必须由有权限的人完成。Agent 不得自行批准自己提出的提案。对话中说“完成”不构成 Acceptance。

## 9. Permission / Audit / Knowledge Governance

- 有效权限不得超过创建者权限、项目策略和任务授权的交集；默认拒绝未明确授权的能力。
- Task 的 Scope、Acceptance Criteria 和正式决策不可由 Agent 自行扩大或覆盖。
- Run 只使用本次派发明确授权的能力。
- 新 Task 必须重新评估权限；共享 Session 不继承权限。
- Delivery、Run、Acceptance 和权限变更必须保留审计与历史，不覆盖既有记录。
- 用户提交的客户资料应保留来源、提交者、时间、版本/校验信息及适用范围；资料提交本身不等于需求确认。
- Finding / Decision / Requirement / Knowledge 等领域对象的确认状态遵循各自治理；`PROPOSED`、`ASSUMPTION`、`OPEN` 不得被 Agent 自动升级为 `CONFIRMED`。
- 正式知识正文继续以既有 Markdown + Git 规则为准；PostgreSQL 管理 ID、状态、版本引用、审批、状态机与审计；PageIndex/检索索引是可重建派生物。

## 10. MCP / SEM / Runner / Harness 集成边界

### 10.1 AI-PM Platform

- 创建和管理 Task / Task Plan / Task Revision。
- 提供当前 Task 的目标、范围、约束、验收标准、知识引用和有效授权上下文。
- 处理业务命令、状态机迁移、审批、Delivery、Acceptance 和审计。
- 为 Web Conversation 与 Harness Interaction Context 提供可关联的上下文引用。
- 不负责托管 Harness 聊天或实现 Agent Runtime。

### 10.2 MCP

- 暴露 AI-PM 业务能力给 Harness/Agent。
- 读操作返回明确版本/来源的 Task 与知识上下文。
- 写操作采用语义完整的业务命令；禁止提供任意改 Task 状态或绕过审批的通用写接口。
- 支持提交 Run 活动、等待用户决策、提交 Delivery、读取验收结果等现有/规划能力。
- MCP 工具必须复用 Platform 应用服务与权限校验，不得在 MCP 层建立另一套业务状态。

### 10.3 SEM

- 负责执行派发、Runner 选择、控制通道、交接与执行侧协调。
- 不拥有 Task、业务 Run、Lease、Generation、审批或 Acceptance 的权威状态。
- 不把 SEM 的 transport/session 元数据变成第二套 Task/Run 真相。

### 10.4 Runner

- 负责本机 Harness 进程监督、资源事实、进程身份和终止证据。
- 不直接写 Platform 数据库，不绕过 SEM/Platform 控制链路。
- 不自行决定 Task 已完成或 Delivery 已验收。

### 10.5 Harness

- 负责自身原生交互、上下文、Agent 工作和工具调用。
- 通过 MCP 读取 Task 上下文并提交业务活动与交付。
- 不能因聊天历史中出现某个任务而推断其授权；每个 Task 的边界由 Platform 提供。
- Harness 原生 Session 是否支持恢复、检查、跨 Task 复用，按适配器能力和实测结果声明；未知能力默认关闭。

## 11. 与现有设计资产的兼容规则

本规范是逻辑层收敛，不自动推翻或替代以下现有设计：

- `docs/tasks/ai-pm-task-state-machine-v1.md`：现有 13 态 Task 状态机及审批策略。本文不重新定义状态迁移，不将旧枚举替换为简化状态列表。
- `docs/tasks/ai-pm-task-detail-page-v1.md` 与相关 Delivery/Acceptance 实现：沿用页面状态投影、服务端命令、证据与验收边界。
- `docs/architecture/ai-pm-mcp-executor-positioning-v1.md`：平台是任务控制中心，MCP 是连接协议，执行端是可插拔的成熟 MCP-capable Agent 工具；工具无关性与禁止自研 Agent Runtime 继续有效。
- `docs/architecture/server-execution-management/protocol-contracts.md`：Platform/SEM/Runner 的信任边界、版本化协议、Outbox/Inbox、Claim、Lease、Generation 和控制通道规则继续有效。
- `docs/architecture/server-execution-management/session-manager-design.md`：Run/Attempt、Executor Session、Runner Process Session、Harness Native Session 必须区分；Harness Native Session ID 由实际执行主机采集；Resume 默认关闭，必须按 Harness 版本实测后启用。
- 现有 Conversation Context / Context Item 契约：继续作为 Web AI 协作上下文和对象引用的既有基础，不以本文为由另建一套重复上下文存储。
- 现有 Task Plan、Task Revision、Delivery、Acceptance 与 Knowledge 模型：先映射、再决定是否存在真实缺口；不得仅凭逻辑字段清单新增平行实体。

若本文与上述已批准或已实现规范存在冲突，以既有权威协议和用户已确认决策为准；差异应进入 Gap Analysis 与 ADR/变更审查，不得静默覆盖。

## 12. 待 Gap Analysis 核实事项

以下事项是有意保留的实现核查项，不阻碍逻辑规范成立：

| # | 核查项 | 需要确认的事实 |
|---|---|---|
| G1 | 八种业务 Task Type 与现有 `task_type` | 现有字段在各业务域、事件、策略、MCP 和 UI 中的含义；安全映射方式 |
| G2 | Task 字段与 Revision | 目标、Scope、Acceptance、Execution Contract、约束和知识引用的现有存储/版本语义 |
| G3 | Task Plan | 现有 Plan 与依赖模型是否已覆盖延迟创建、多 Task 关联和依赖满足 |
| G4 | Web Conversation 关联 | Conversation、Context Item、Task 关联是否可表达多 Task 与关联角色 |
| G5 | Harness Interaction Context | 当前是否有逻辑 Context ID；与 Harness Native Session ID 的区别和映射 |
| G6 | Harness Session 跨 Task 连续性 | 现有 Session Manager 对单 Attempt/单 Native Session 的约束；是否仅逻辑关联跨 Task，还是某些 Harness 可安全跨 Task 复用 |
| G7 | Run / Attempt | 现有 `task_run`、`attempt_no`、`supersedes_run_id` 与 Run Contract 的字段覆盖 |
| G8 | Delivery / Acceptance | 现有 Delivery Manifest、结果提交、验收记录和证据模型的覆盖程度 |
| G9 | A/B 模式 | 现有执行策略、监督模式、用户介入和等待决策模型是否一致 |
| G10 | MCP 能力 | 逐项盘点现有工具，识别真正缺口；不因本文默认新增 MCP 工具 |
| G11 | SEM / Runner | 对照现有协议和代码核验派发、Session、进程退出、恢复、交接和资源约束 |
| G12 | 知识治理 | KB、PC、Project Cognition、Product Cognition 的引用、提案、人工确认和发布边界 |

## 13. 实施顺序与变更控制

1. **先完成只读 Gap Analysis**：核对 AI-PM、MCP、SEM、Runner 和 Knowledge Workers 的文档与代码。
2. **输出差异矩阵**：每项标记为已有、部分已有、缺失、冲突、待实测；附真实文件/接口/测试证据。
3. **先解决协议冲突**：尤其是 Task Type 映射、Harness Session 跨 Task 连续性、Task/Run/Delivery 权威边界。
4. **提出最小变更计划**：优先复用已有模型、MCP 和 SEM 能力；不新增服务，不重复实现 Harness 能力。
5. **经独立架构审查后再实施**：代码变更按仓库职责分批进行；不得以文档提交视为实现完成。

任何实现变更都必须保持：
- AI-PM 是 Task 与业务 Run 的唯一权威。
- Harness 是主要执行交互环境，AI-PM Web 仅承载需要的业务交互。
- A 模式可由用户在 Harness 中持续值守，不强制迁移到 Web。
- Session 关联不授予权限。
- Run/Delivery/Acceptance 历史不可覆盖。
- SEM/Runner 不自建 Task 状态机。
- 不开发新的 Agent 编码工具或通用 Agent Runtime。

---

**本文件是 V1.0 设计草案，不是代码实现授权，也不自动修改既有 API/数据库/协议。**
