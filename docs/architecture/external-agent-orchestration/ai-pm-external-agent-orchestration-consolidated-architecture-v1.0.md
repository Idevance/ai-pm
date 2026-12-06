# AI-PM 外部 AI Agent 调度与成果治理统一架构审查 V1.0

- 状态：架构统一审查稿（供评审；不是代码已实现声明）
- 日期：2026-12-06
- 范围：Agent Management、Task Orchestration、SEM、Runner、MCP、Delivery、KB、Project Cognition、Product Cognition
- 上位约束：仓库根目录 `AGENTS.md` 第 8 条；PA-06；PA-07 Task Execution；KB/PC 独立服务架构 V1.1
- 本次基线：AI-PM master `f4c9aabca3563e59f3f21b1944eb507654c5184a`（本审查引用的代码/文档证据均应在实施前对最新 HEAD 再核对）

> **核心红线：AI-PM 是项目管理、任务编排、外部 Agent 调度和成果治理平台，不是 AI Agent 编码工具。** AI-PM 不实现自己的代码生成、架构设计、技术研究或其他专业工程执行 Agent/Harness。实际专业工作由 Codex、Trae、Claude Code、DSH、OpenCode 等成熟外部工具完成。AI-PM 可以使用模型完成需求理解、任务拆解、项目级协调、门禁判断和知识治理；这属于平台管理能力，不得演变成替代外部工具的专业执行 Runtime。

## 1. 本次审查结论

### 1.1 目标架构

平台采用一条业务权威链和一条执行基础设施链：

- **业务权威链（AI-PM）**：Project / Product Context → Requirement → Task / Revision → Run 授权与门禁 → Delivery → Review / Acceptance → Knowledge Intake / Cognition Governance。
- **执行基础设施链（SEM）**：AI-PM Outbox / Dispatch Intent → SEM → Runner → 外部 Harness / Agent 工具。
- **业务工具链（MCP）**：外部 Harness 在获授权的 Run 上，通过 AI-PM MCP 读取任务上下文、检索允许的知识、报告进度、提交成果或提出知识变更。MCP 不是 Runner，也不是调度器。
- **知识治理链**：已提交成果 → Platform Intake 路由 → KB / Project Cognition / Product Cognition 各自领域处理 → 对应治理和确认 → 发布为权威版本（如适用）。

### 1.2 关键统一原则

1. **一个业务权威源**：Task、Run 业务状态、授权、验收和业务审计由 AI-PM Platform 管理；SEM 不复制业务状态权威。
2. **一个 Runner 调度权威**：SEM 是 Runner dispatch / handoff 协调者；AI-PM 是业务资格、Task 和 Run 的权威，SEM 不决定专业任务内容。
3. **一个专业执行者**：实际专业执行来自外部 Harness；Runner 仅负责启动和监督，不执行专业工作。
4. **一个稳定业务接口**：MCP 暴露 AI-PM 受授权的业务工具，不承担进程管理、资源调度或专业推理 Runtime。
5. **一个交付入口，多种交付类型**：编码、架构设计、技术调查/比较/讨论、测试、审查、文档和实验均通过统一 Task / Run / Delivery 契约；不要求所有任务产生 Git Commit。
6. **成果与权威分离**：提交成功不等于交付验收通过，更不等于 KB/Project Cognition/Product Cognition 正式发布。
7. **角色不等于 Agent 实例**：Agent Role/Task Type/Skill/Tool Profile 是配置或分类，不意味着平台内部存在对应专业执行 Agent 进程。

## 2. 统一组件关系

```mermaid
flowchart TB
  H[Human] --> PM[AI-PM Platform]
  PM --> RQ[Requirements / Project Context]
  RQ --> TO[Task Orchestration]
  TO --> T[Task + Revision + Dependency]
  T --> G[Run Gate / Authorization / Snapshot]
  G --> O[Platform Outbox / Dispatch Intent]
  O --> S[SEM]
  S --> R[Windows / Linux Runner]
  R --> X[External Harness: Codex / Trae / Claude Code / DSH / OpenCode]
  X <-->|MCP: task context / knowledge / progress / submission| M[AI-PM MCP]
  M <--> PM
  X --> D[Delivery Submission]
  D --> V[Validation / Review / Acceptance]
  V --> I[Platform Intake / Routing]
  I --> KB[KB Service]
  I --> PCG[Project Cognition]
  I --> PC[Product Cognition Service]
  KB --> GOV[Domain Governance / Approval]
  PCG --> GOV
  PC --> GOV
  GOV --> AUTH[Published Authoritative Knowledge]
```

图中表达逻辑所有权与主要调用关系，不代表所有组件必须独立部署。KB / PC 的部署形态继续遵循已批准的 KB-PC V1.1：先领域独立、进程内端口协作；不得借本审查擅自提前拆分部署。

## 3. 六个领域的职责边界

| 领域 | 唯一负责 | 明确不负责 |
|---|---|---|
| Agent Management | 管理外部工具注册、版本、启动适配、能力声明/验证、可用性、授权绑定、工具选择策略、可复现的指令/Skill 引用 | 不运行自有编码/架构 Agent；不复制 Harness 内部子 Agent、Session、工具调用或推理循环 |
| Task Orchestration | 需求分析、Task 创建/拆分/分类、依赖、优先级、资源意图、Run 资格与门禁、派发意图、进度协调、跨 Task 冲突处理 | 不启动 OS 进程；不取代 SEM 的 Runner dispatch；不把任务类型等同 Agent 类型 |
| SEM | **目标职责**：Runner/Computer 注册与身份、目标 Runner 选择、dispatch/handoff、执行基础设施状态、投递幂等与基础设施恢复协调 | 当前仅部分实现 Platform↔SEM execution Inbox/快照/release 与 Runner 身份接口；WSS 会话、Runner dispatch/delivery/ACK/observations 尚未实现，不能宣称已拥有可运行的唯一控制面 |
| Runner | **目标职责**：主机资源与健康、接收 SEM 执行命令、启动已配置的外部 Harness、进程树监督、心跳/退出证据、取消/清理、基础设施回执 | Windows/Linux 新 Runner 当前主要是本机 Supervisor；SEM 客户端/派发集成尚未完成。AI-PM 中旧 apps/ai-pm-runner 仍保留直接 MCP Claim/续租/命令轮询并启动进程的路径，必须与正式 Model A 用户交互模式区分并治理 |
| MCP | 对外部 Harness 暴露受授权的任务上下文、知识检索、进度/阻塞报告、结果/证据/交付引用提交、知识变更提案等业务工具 | 不创建 OS 进程、不做 Runner 调度、不做业务资格的第二套裁决、不直接访问数据库绕过应用服务 |
| Delivery & Knowledge Management | 接收、验证、分类、追踪、评审、验收、路由、沉淀和发布成果 | 不把原始提交直接提升为权威知识；不把不同知识域合并成一个共享写库 |

### 3.1 AI-PM 可以使用模型做什么

允许平台模型完成：需求理解与澄清、需求关系分析、Task 拆分建议、依赖与风险分析、项目级架构一致性检查、工具选择建议、执行结果汇总、知识候选分类与冲突检测。

以下工作需要形成明确 Task 并委派外部 Harness：深入技术选型和比较、详细架构方案、领域技术问题研究（例如地图渲染方案、Bevy 像素级光影实现）、代码级调查、实验验证、编码、测试、代码/设计审查和交付物制作。

边界判据：**AI-PM 的输出是管理决策、任务契约、路由与治理决定；外部 Harness 的输出是专业任务成果。** 不允许以“Architecture Agent”“Development Agent”“QA Agent”等名称在平台内部实现替代型专业执行循环。

## 4. Agent Management：管理外部执行能力，不管理自研 Agent 组织

Agent Management 的核心对象应按以下概念理解：

| 概念 | 含义 | 是否代表运行进程 |
|---|---|---|
| External Tool / Harness | Codex、Trae、Claude Code、DSH、OpenCode 等产品/工具 | 否 |
| Tool Installation / Runner Binding | 某 Runner 上安装并可调用的工具及版本 | 否 |
| Capability | 经声明/验证的能力，如 headless、MCP transport、可恢复性、支持的交付类型 | 否 |
| Tool Profile | 工具启动方式、参数映射、环境要求、超时/取消能力和适配器版本 | 否 |
| Task Type | 编码、架构设计、技术调查、测试、审查、文档等工作类型 | 否 |
| Skill / Instruction Package | 给外部 Harness 使用的专业工作方法/指令包及版本引用 | 否 |
| Run | AI-PM 授权的一次业务执行 | 否（业务记录） |
| Harness Process / Session | Runner 启动后实际发生的外部进程/会话 | 是（外部运行时事实） |

V1 不需要建立九个常驻专业 Agent。多个相同工具实例可按 Run 并行启动；同一工具可以执行不同 Task Type；不同工具也可以执行相同 Task Type。执行者选择应基于任务要求、Runner 可用性、工具安装状态、能力验证、权限和资源，而不是固定角色与固定模型的一对一绑定。

### 4.1 Prompt / Workflow / Skill 的更新边界

- 平台 Prompt 只负责 AI-PM 管理分析、Task 生成、协调、分类和治理等平台行为。
- 外部专业工作方法优先使用可版本化 Skill / Instruction Package，并由 Task Contract 引用；外部工具如何加载由 Runner Tool Profile / Adapter 处理。
- Task / Workflow Template / Policy / Skill 每次执行应固定版本或内容哈希；更新不得改变已创建 Run 的历史上下文。
- 更新平台分析 Prompt、Task 模板、策略和 Skill 引用不必发布软件版本（前提是已有能力和契约足够）。
- 新增工具适配器、MCP 工具、权限语义、状态机、数据库结构或 Runner/SEM 协议能力才需要软件版本/代码发布。
- 不把“DB Prompt”设计成可执行任意代码或绕过权限的动态脚本；数据库内容仍须 schema 校验、版本、审批、审计、回滚和生效范围。

## 5. Task Orchestration：任务是统一的业务执行契约

### 5.1 Task Type 不限于编码

V1 统一采用八种一级业务 Task Type（具体定义、specialization 和旧值兼容规则见 [Interaction Context Contract V1.0](docs/architecture/external-agent-orchestration/interaction-context-contract-v1.md)）：

| Task Type | 典型工作 |
|---|---|
| `DISCOVERY` | 调研、调查、信息收集 |
| `ANALYSIS` | 评估、比较、影响与风险分析 |
| `DESIGN` | 业务、产品、架构、技术与接口设计 |
| `IMPLEMENTATION` | 编码、修复、配置、集成、迁移 |
| `VALIDATION` | 测试、实验与验证 |
| `REVIEW` | 代码审查、安全审计、独立复审 |
| `DOCUMENTATION` | 文档编写、整理、知识提取 |
| `OPERATION` | 部署、发布、监控、故障处理 |

二级 specialization 可扩展，由 AI 自动识别，不要求用户选择。Task Type 表达业务工作性质，不决定 Harness、Tool Profile、Agent Role 或监督模式。现有 `delivery.task.task_type` 的 TEXT 值与四层策略键、Intake 子任务类型必须先映射再迁移；不得直接加枚举约束或批量重命名。

### 5.2 Task Contract 最小内容

每个 Task 至少明确：目标/背景、Task Type、范围、输入上下文引用、硬约束、依赖、风险、验收标准、预期交付物类型、允许工具/权限范围、建议 Skill/Instruction 版本、时间/资源约束及来源。

非编码 Task 不应强制填写 repository write scope、branch 或 commit expectation；编码 Task 才按仓库权限和交付契约要求 Git 工作区。

### 5.3 Task / Run / Workflow 分离

- Task：长期业务目标与验收契约。
- Task Revision：不可变的目标、约束、验收和上下文版本。
- Run：一次有授权、有 generation/lease、有固定配置快照的执行。
- Workflow Execution：Task 执行过程中的阶段进度，不另建 Task 状态机。
- Harness Session / Job / Process：外部工具和 Runner 的运行时事实，不自动变成新的业务 Task 或 Run。

Run 失败重试创建/恢复规则沿现有 PA-07 与代码契约，不得用 Harness Session 覆盖 Task/Run 历史。

## 6. 两种领取/执行模式必须统一到同一业务模型

现有代码保留 Model A（用户主导的交互式执行）与 Model B（Worker 通过 SEM 调度 Runner）的两种执行模式。**Model B 是正式标准模式；Model A 是正式支持的用户交互模式，不是待淘汰的旧路径。** 两者不是两个业务状态体系，必须共享 Task / Run / Lease / Generation / Delivery / Review 权威。

### 6.1 标准无人值守模式（目标主路径）

1. AI-PM 分析需求并创建 Task / Revision。
2. Task 满足 ready、依赖、授权、资源和策略门禁。
3. Platform 在事务中创建/选定 Run 与执行意图并写 Outbox。
4. SEM 消费/接收执行意图，选择并协调目标 Runner。
5. Runner 启动指定外部 Harness；Runner 不调用 Platform MCP 领取或控制 Run。
6. 外部 Harness 使用受限 MCP 身份读取该 Run 对应的 Task Contract、知识和允许资料。
7. Harness 执行专业工作，通过 MCP 报告进度、阻塞、结果和交付引用。
8. Runner 回传进程/退出/资源等基础设施事实；Platform 结合 MCP 业务成果和执行事实推进 Run。
9. Delivery 校验提交、证据与契约；Review/Acceptance 决定业务交付是否通过。
10. 完成的成果进入 Intake 路由和相应知识领域治理。

**注意**：SEM/Runner 负责“在哪里运行、如何启动、如何监督”；AI-PM 负责“是否允许执行、执行什么任务、如何验收”；Harness 负责“如何完成专业工作”。

### 6.2 用户交互模式（Model A，正式支持）

Model A 用于**必须由用户持续参与、由用户主导决策或由用户亲自完成部分工作的任务**。它不是简单的“手动启动 Runner”，也不要求经过 SEM/Runner。典型过程是：用户在自己选择的成熟 Harness 中启动或继续会话；Harness 通过 AI-PM MCP 获取已授权的 Task/Run 上下文；用户与 Harness 多轮讨论、补充资料、确认方案、执行现实世界操作；必要时用户可以亲自完成某项工作，再把成功结果、客户材料或证据贴入 Harness，由 Harness 通过 MCP 提交。平台不要求这类工作必须由 Agent 自动完成。

典型场景：

- **客户资料收集**：要求客户提供指定格式的表格和相关样例。人负责联系客户、解释格式、跟进收集并确认资料完整；Harness 可协助拟定要求、检查资料和整理结果。
- **业务流程共创**：例如全程讨论发票录入流程。人提供实际业务知识、解释例外情况并逐步确认流程；Harness 协助结构化、追问、整理流程和形成文档。
- **创意与方向决策**：例如游戏总体风格。人持续参与审美判断、比较方向和最终决策；Harness 协助探索、归纳和记录，但不得把主观决策伪装成自动验收。

Model A 的核心约束：

1. Task / Revision / 验收标准仍由 AI-PM 管理；需要时可在交互过程中修订 Task，但必须创建新 Revision，不能静默改变已授权 Run 的上下文。
2. Model A 同样创建/绑定唯一业务 Run，并执行相同的资格、权限、项目范围、Lease/Generation、审计和交付校验；不得因为用户参与就绕过门禁。
3. Model A 可以不分配 Runner、不调用 SEM；Harness 由用户自行启动和操作。执行事实应如实区分 Harness 报告、用户提供的事实和平台可验证证据。
4. 用户直接提供的结果/附件可以通过 Harness MCP 提交。MCP 必须保留提交者、来源、时间和证据归因；不能把“用户贴入成功结果”错误记录为 Harness 独立执行成功。
5. 允许多轮讨论、等待客户/用户输入、人工确认和长时间暂停；暂停/等待不能被误判为 Runner 故障或无人值守执行超时。
6. Model A 与 Model B 对同一 Task 的活动 Run 必须互斥。切换模式必须走明确的 Run 终止/释放/重新授权或既定恢复规则，不能让两条路径并行争夺同一业务目标。
7. 人类参与不改变成果治理：提交、验证、Review/Acceptance、知识 Intake 和正式发布仍是不同阶段。

Model A 的交互工具可以是 Codex、Trae、Claude Code、DSH、OpenCode 等成熟 Harness；也可以由用户在 Harness 中手动粘贴资料或结果。平台不开发自己的交互式专业 Agent Runtime。

#### 6.2.1 当前代码核对（master，AOR-02 初步结果）

- `claim_task_run` / `claim_task_run_as_client` 与 Worker 的 `claim_once` 共用 `claim_core`；同一 Task 的活动 Run 检查、Project→Run→Task 锁序和唯一活动执行权由同一事务模板维护。
- `crates/pm-application/tests/run_context.rs::c16_dual_entry_concurrency_keeps_one_active_run` 已有 `tokio::join!` 双入口并发测试：同时运行 MCP Model A 指定 Task 领取与 Worker Model B 领取，断言恰有一个入口成功且活动 Run 不超过一个。**AOR-02 的双入口原子互斥有代码与测试证据，不是待从零设计。**
- 现有 `scheduling_shield` / `task_interaction` / `task_waiting` 机制可保护等待人工回复的执行，不让被屏蔽的 Run 被普通调度器重领；但 `pm_report_interaction` 的实现明确限定 `execution_mode='spawn'`（Model B ACP），会创建人工介入记录、转 `awaiting_decision` 并终止原执行进程。这是“Agent 执行中请求人类介入”的专用流程，**不能直接等同于 Model A 的用户全程参与/共创模式**。
- 当前 `pm_claim_task`、`pm_get_run_context`、`pm_report_progress` 已提供领取、上下文和带租约续期的进度接口；但长时间等待客户、等待用户下次讨论或用户离开会话时，Model A 的暂停/恢复/租约持有语义仍需专门验收。不能要求用户为了保住 Run 而伪造持续进度。
- 当前 `pm_submit_result` 的契约以 `repositories[]`、Commit、测试事实和 Git 校验为核心；它不是通用非 Git Delivery Envelope。`pm_submit_document` / 知识提案接口也不等于通用任务交付入口，不能把用户贴入的表格、流程说明或创意方案直接冒充为已完成的通用 Delivery。

**AOR-02 初步结论：** 双模式“同一 Task 唯一活动 Run”的原子互斥已有实现和并发测试；Model A 的用户交互语义、长时间等待/恢复及非 Git 成果提交仍是需要后续核验/补齐的能力缺口。此结论不授权立即改数据库或协议。


### 6.3 AOR-03：SEM 唯一 Runner 控制面核验（2026-12-06）

> **2026-12-06 跨仓复核修订：** 本节下方关于「WSS 是 V1 唯一 Runner 控制通道」的早期判断已被 `smark-sem/main` 新权威文件 `SEM-AUTHORITY-BOUNDARY-AND-EXECUTION-MESSAGE-MODEL.md` 和当前 README supersede。SEM 当前 V1 方向是独立执行消息服务，Platform↔SEM 使用版本化 HTTP/HTTPS 服务契约，Runner↔SEM 采用待双边冻结的执行消息协议；WSS 持久连接与 Runner 调度派发已延期至 SEM 2.0 Roadmap。下文关于「当前无 Runner 交付/进程观察闭环」「旧 AI-PM Runner 仍存在」「Windows/Linux 未完成 SEM 双边接入」的缺口仍然有效，但不得把旧 WSS 草案作为实施依据。SEM 新协议/SDK目前仍为 Draft，HTTP Inbox durable accept 也不代表 Runner 已收到或启动 Harness。


**目标架构裁决不变：SEM 是唯一 Runner 基础设施控制面；AI-PM 是唯一业务 Run/授权权威；Runner 只监督本机 Harness 进程；Harness 通过 AI-PM MCP 使用业务能力。** 但当前实现尚未达到该目标，且存在旧控制路径与潜在并发窗口。

#### 已核验事实

1. **SEM 当前 HTTP 服务并未实现 Runner 执行控制通道。** smark-sem/apps/sem-server/src/main.rs 装配 execution_api 与 identity::router；crates/sem-infrastructure/src/http.rs 仅合并 liveness、Platform↔SEM execution API 和 Runner identity API。Platform execution API 当前为 POST /executions、GET /executions/{id}、POST /executions/{id}/release；Runner identity API 为 enrollment redeem、challenge、verification、key rotation。没有 WSS session runtime、Runner delivery、ACK、heartbeat/resource report、process observation 或 replay/reconciliation handler。
2. **Runner 通道默认关闭。** SEM_RUNNER_CHANNEL_MODE 默认 disabled（fail-closed）。现有 Runner identity HTTP API 只建立/验证身份，不等于执行派发。SEM README 明确声明“Architecture migration in progress. No production SEM implementation is declared complete”，并将 WSS 持久连接与 Runner 调度派发列为 SEM 2.0 roadmap。
3. **WSS 文件仍是 Draft。** RUNNER-SEM-WSS-PROTOCOL-DRAFT.md 标注 Draft 0.2、非规范、未授权实施；其握手、delivery/replay、binding 等不能被当成已经可供 Runner 连接的生产协议。
4. **Windows Runner 尚无 SEM WSS 客户端。** docs/architecture/SEM-INTEGRATION.md 明确指出当前 SEM main 没有 Runner WSS runtime，且 Windows main 只完成本机 Desktop Launcher / Process Supervisor；该文档把 WSS client 和 bilateral E2E 列为后续门禁。README 的“Connects outbound to SEM over the approved authenticated WSS protocol”与同一 README 的“no protocol client”及 SEM 当前基线矛盾，应修正为未接入/待协议冻结。
5. **Linux Runner 尚无 SEM dispatch client。** 当前代码主要是本地进程监督核心；CLI-AGENT-EXECUTION.md 明确标注 proposal、pending bilateral ratification，README 明确 SEM dispatch integration gated on ratified protocol/SDK。不能把本地 process core 视为已连接 SEM。
6. **AI-PM 仍保留旧的直接 MCP Runner，而且部署配置将它作为默认真实执行路径。** apps/ai-pm-runner 仍有可构建/可分发的独立程序：runner_loop.rs 通过 Platform MCP 执行 pm_list_tasks、pm_claim_task、pm_report_progress、pm_poll_commands、pm_ack_command，并在本机 spawn 外部 CLI；scripts/build-runners.sh 会构建二进制，pm-api 配置提供 runner 分发目录。更关键的是 infrastructure/full-dev/docker-compose.ai-pm.yml 注释明确写明：AI_PM_RUN_DISPATCH=off（默认）时由 ai-pm-runner/MCP 完成真实任务；on 时只是验证 ai-pm↔sem-server submit/poll/release 通道，执行引擎为空。该配置默认状态意味着当前目标 SEM Model B 尚未成为实际任务执行主路径。它不是用户直接操作 Harness 的 Model A，也不是新 Windows/Linux Runner。实际部署环境是否覆盖该默认值仍需读取部署配置确认。
7. **AI-PM→SEM 目前只是“提交受理 + 快照同步 + release”。** SemExecutionPort 与 Worker dispatch_round 已接线；SEM 202/受理只表示 SEM 持久化接受 opaque execution request，不代表 Runner 已绑定或 Harness 已启动。SEM README 也明确说明这一点。

#### 潜在双重派发竞态（需专项测试）

run_dispatch::sem_dispatch::prepare_and_submit 在事务内持久化 sem_request_id 后先提交事务，再调用 SemExecutionPort::submit_execution；收到 SEM 受理后才执行 UPDATE ... WHERE status='queued' AND executor_kind IS NULL 写入 executor_kind='sem'。而 claim_core / Model A claim_task_run_as_client 在 executor_kind 尚未写成 sem 时仍可竞争领取同一 queued Run。若 MCP Claim 在 SEM 已受理、Platform 尚未完成 executor_kind='sem' 落账的窗口内先成功，SEM 侧已经存在 execution，而 Platform 侧 Run 已被另一入口领取；随后条件 UPDATE 只会影响 0 行，但不能撤销 SEM 已受理的请求。

当前 sem_dispatch.rs 测试覆盖正常受理、传输失败重试、状态同步和 release 补偿；未发现覆盖“SEM submit 暂停在受理返回前，同时 MCP/Worker claim 竞争”的并发测试。因此这是一项**由当前事务顺序推导出的潜在竞态（P1，需复现测试确认）**，不是已观察到的生产重复执行事故。必须在外部网络调用前建立可恢复、可 fencing 的唯一派发意图/保留状态，确保所有 claim 入口排除该 Run；不能依赖 SEM 受理后的条件 UPDATE 作为互斥门禁。

#### AOR-03 初步裁决

- **架构所有权：PASS（目标定义清楚）**——SEM 应是 Runner 唯一控制面，Platform 保持业务权威。
- **SEM 生产控制面：NOT IMPLEMENTED / BLOCKED**——当前服务尚无 WSS 执行控制通道和 Runner 派发闭环。
- **Runner 集成：NOT IMPLEMENTED / BLOCKED**——Windows/Linux 尚未接入已冻结且实现的 SEM Runner 协议。
- **旧路径隔离：CHANGES REQUIRED**——apps/ai-pm-runner 仍提供直接 Platform MCP 控制路径；需确认部署使用情况并明确停用/迁移策略。
- **唯一派发互斥：CHANGES REQUIRED（P1 待复现）**——SEM submit 与 MCP Claim 之间存在受理后、标记前的竞态窗口；必须增加确定性并发测试和修正设计。

**执行边界硬规则：** Runner 不通过 Platform MCP Claim/renew/poll/ACK/recovery；Harness 的业务 MCP 保留。Model A 的 MCP Claim 只允许由用户主导的交互式 Harness/Client 使用，不能成为旧 Runner 自主调度的后门。当前 compose 默认将旧 ai-pm-runner 作为真实任务执行路径，故必须先明确生产迁移/切换计划：不能在 SEM Runner dispatch 未完成时简单关闭旧路径导致任务无人执行，也不能让两套控制面同时启用并争夺同一 Run。任何过渡期旧 Runner 必须显式标为 legacy，并以唯一活动 Run fencing 防止与 SEM Model B 双重执行。


### 6.4 AOR-04：Harness 启动与业务 MCP 引导核验（初步，2026-12-06）

AOR-04 的核心不是“能否在主机上启动 Codex/Claude CLI”，而是**能否在不泄漏人类/Runner/SEM 凭据的前提下，把一个经过授权且绑定到精确 Run/Generation 的 Harness 启动起来，并让它通过业务 MCP 工作**。

#### 已核验事实

1. **AI-PM 当前 SEM 请求缺少完整 Harness 执行契约。** SemExecutionRequest 只有 execution_id、request_id、opaque prompt、harness_profile、runner_capabilities、supervision_mode 和 correlation_id；当前 sem_dispatch 固定 harness_profile=codex、runner_capabilities=[]、supervision_mode=unattended，prompt 只拼接 Task title/description。当前请求没有明确携带 Task Revision/验收契约、Tool Profile 版本、Runner 绑定目标、MCP endpoint bootstrap 引用或 delegated grant/bootstrap ticket。
2. **Windows Runner 的 MCP bootstrap 目前只有连接信息。** AgentLauncher 的 McpServerSpec 只有 name/transport/command/url；McpBootstrapJson schema 明确为 transport/command/url connection facts，不包含 credential/auth 字段。McpBootstrapFileWriter 将该 JSON 写入 execution workspace。这个安全约束本身是正确的，但当前也意味着它尚不能为 Harness 建立已授权的 AI-PM MCP 会话。
3. **Windows Runner 没有本地 Credential Broker。** 现有实现是 profile → workspace → MCP bootstrap → Supervisor launch；它不会代理 MCP 流量，也不会获取 Task。Delegated grant 文档提出 Runner 本地 broker 直接向 AI-PM redeem 一次性 ticket、持有短时 token 并为 Harness 提供本地 MCP proxy/stdio bridge，但这仍是 SEM-D-02 提案，未批准、未实现。
4. **SEM-D-02 委托授权设计仍是 Proposed。** 草案要求 Grant 精确绑定 tenant/project/task/Run attempt/SEM execution/authorization_generation/Runner key version，采用一次性 bootstrap ticket 和短时 MCP token；SEM 只转运加密 opaque bootstrap material，不能解密。该设计正确区分 Human、Delegating Actor、Harness Executor、Runner 和 SEM Service Identity，但当前没有实现证据。
5. **Linux Runner 当前仅有本机执行核心。** LaunchSpec/Execution 负责结构化 argv、隔离启动、进程身份、输出采集和退出观察；模块文档明确排除 SEM transport、enrollment、AI-PM Task/Run 语义和 credential lifecycle。它不能单独完成业务 MCP 授权引导。

#### AOR-04 初步裁决

- **本机 Harness 启动/监督：部分 PASS**——Windows REWRITE-01 与 Linux process core 已有本机进程能力，但两者成熟度和生产准入不同。
- **Run-bound Harness bootstrap：NOT IMPLEMENTED / BLOCKED**——AI-PM→SEM 请求、SEM→Runner 投递、Runner→Credential Broker、Harness→业务 MCP 尚未形成完整授权链。
- **凭据隔离方向：设计 PASS，实施 BLOCKED**——Windows profile/bootstrap 不接受秘密字段是正确的 fail-closed 方向；不能通过把长期 token 塞入 env/argv/workspace 来“补通”。
- **委托授权与撤销：NOT IMPLEMENTED / BLOCKED**——SEM-D-02 仍是 Proposed，AI-PM 尚未发现可核验的 grant/ticket/token 持久化和 MCP delegated caller 实现。

**实施前必须补齐：** 由 AI-PM 定义并签发 Run/Generation-bound grant；SEM 仅转运 Runner 可验证的 opaque/encrypted bootstrap material；Runner Supervisor/本地 Broker 持有 Runner 私钥并向 AI-PM redeem；Harness 只连接本地代理或等效安全通道；AI-PM MCP 每次调用重新校验 grant、generation、操作 allow-list 和撤销状态。不得把 Runner 身份、SEM service identity、用户凭据和 Harness delegated identity 合并，也不得让 Harness 获得 SEM service key 或 Runner private key。

### 6.5 AOR-05：Task Type 与非编码 Task Contract 核验（2026-12-06）

本项核验重点是：现有 Task / Revision / Run 是否能够把架构设计、技术研究、实验、审查、文档、客户资料收集、业务流程共创和创意决策表达为可执行、可验收的业务契约；而不是只检查数据库是否有一个 `task_type` 字段。

#### 已核验事实

1. **Task Type 字段存在，但不是受控类型目录。** 当前 `delivery.task.task_type` 为可空 TEXT；D2 契约设计明确裁决“不引入枚举约束、原样透传 task_type，取值规范化留策略阶段”。现有 task-type policy scope 也是按文本键匹配，不等于平台已经有 Task Type Registry、版本、Schema 或能力声明。
2. **Task Contract 已有可复用基础。** 当前 RunContract/TaskInfo 携带 `task_type`、goal、description、constraints JSON、deliverables、逐条 acceptance_criteria、knowledge_refs 和 policy。验收标准独立存储，包含文本与 verification_kind；现有类型包括 manual、automated_test、artifact_exists、review。Model A / Model B 读取同一 Run-bound 契约，不需要两套 Task Type。
3. **交付物表达仍偏路径型。** 当前 `DeliverableView` 主要是 id/path；它没有完整表达 artifact kind、媒体类型、内容版本、交付项角色、作者/来源、证据强度或特定 Task Type 的必需字段。
4. **目标类型目录尚未落地。** 本架构 §5.1 建议的 implementation / architecture_design / technical_research / experiment / testing_validation / review / documentation 是目标分类建议，不应被误读为现有受控枚举或已经完成的业务契约。业务流程共创、客户材料收集、创意方向决策也需要作为合法 Task 工作类型表达，不应强行映射为编码任务。
5. **策略按 task_type 分层，不等于验收契约已类型化。** 当前四层 Policy Composition 可读取 task_type 层规则，但没有证据表明类型目录已绑定专属 Deliverable Schema、Acceptance Profile、必需证据和人工审批约束。

#### AOR-05 初步裁决

- **Task / Revision / Run 基础：PASS**——目标、约束、交付路径、逐条验收、知识引用和 Run 快照已有可复用载体；Model A / B 共用同一契约。
- **Task Type Registry / 类型治理：NOT IMPLEMENTED / BLOCKED**——当前是可空自由文本，不存在已核验的正式类型注册、版本或生命周期。
- **非编码 Task 的类型化交付与验收：PARTIAL / CHANGES REQUIRED**——可通过自由文本和 JSON 提供部分信息，但缺少可校验的类型化交付项、来源属性、类型专属验收 Profile 和完整证据映射。
- **不能通过把 TEXT 改成封闭 ENUM 来解决。** 类型目录应可扩展、可版本化；历史 Task/Run 必须固定类型契约版本或内容哈希，类型更新不得改变已授权 Run 的既有契约。
- **不得按 Task Type 创建内部专业 Agent。** Task Type 只描述工作契约与验收方式；实际专业工作仍由成熟外部 Harness 执行。

**实施前要求：** 定义受控但可扩展的 Task Type Catalog / Contract Profile；为每类任务明确输入、输出类型、必需证据、验收方式、人工参与/确认要求和风险门禁；把契约版本固定进 Task Revision / Run 快照。先完成设计与代码级差异清单，不在本次架构审查中新增表或迁移。

### 6.6 AOR-06：通用 Delivery Envelope 与非 Git 成果核验（2026-12-06）

本项核验重点是：人类或外部 Harness 能否将文件、表格、报告、研究结论、流程说明、实验数据、设计稿和证据作为某个 Task/Run 的正式交付提交，并进入现有验收闭环；不能把“某个工具能写知识文档”误认为“通用 Task Delivery 已完成”。

#### 已核验事实

1. **现有 `pm_submit_result` 已实现，但交付契约是 Git-centric。** D4 的 SubmitResultArgs 包含 Run/lease/generation、repositories[]、integration_status、summary、knowledge_proposals；逐仓提交校验实际 Git 工作区 HEAD、基线后代关系、changed_files 与测试证据。落库主体是 `delivery.task_repository_commit` 与 `task_run.integration_status`，Manifest 按 Task × Repository 聚合。它不能提交一个没有 Repository/Commit 的独立报告或表格。
2. **现有知识工具不等于 Task Delivery。** `pm_submit_document` 创建 Git-backed 知识文档和 revision；`pm_propose_document` 进入知识质量门/红线确认；两者的目标是知识文档权威与提案治理，不是绑定当前 Task/Run 的通用交付项。不能把它们当成非 Git Delivery 的替代入口。
3. **技术设计提交也不是完整交付。** `pm_submit_technical_design` 当前只提交 task_ref、fixture、summary 等信息，写入幂等 inbound event 并排队分析；没有 Technical Design 实体/版本/正文/审批/需求关联，不能据此判定设计成果已作为 Task Delivery 验收。
4. **Discovery Evidence 是领域内证据，不是通用 Delivery。** `pm_discovery_submit_findings` / `pm_submit_evidence` 支持 finding 收集、证据锚定和 observed / user_confirmed / speculation / contradicted 等来源语义，但它们绑定 Discovery Finding / 分析轮次，不是任意 Task 的交付项；collection-only 也不等于 Delivery Acceptance。
5. **文件和 Artifact 基础设施存在，但与 Task Delivery 的业务接线未被证明。** AI-PM 已有 file-service / RustFS、Document Processing 的 Document/Version/Artifact 与 checksum/storage_key 模式；ART-00 审计指出当时没有已独立部署的通用 Artifact Web Service。ADR-ART-001 / ART-01 已定义通用 Artifact Service 目标模型（不可变 Version、Reference、内容 Hash、业务对象外部引用、独立授权），但设计文档不代表服务及 Task/Run 集成已经交付。
6. **现有验收工作台依赖 Git Manifest。** T-070 交付验收工作台按 `v_task_delivery_manifest`、Run integration_status、Review Findings、criterion verdicts 计算验收资格；其验收流程可复用，但当前证据完整性判定并未证明能够校验非 Git Artifact/Delivery Item。
7. **人类来源与 Harness 来源尚无统一归因封套。** 现有 Commit Author、MCP caller、Discovery finding 的来源分类各自服务于不同领域；未发现通用 Delivery 层统一记录 produced_by、submitted_by、source_kind、参与者、外部原始来源、收集者与平台验证者的完整模型。因此不能把用户粘贴进 Harness 的客户表格标成 Harness 自产。

#### AOR-06 初步裁决

- **Git Commit Delivery：PASS（现有范围内）**——D4 已有幂等、fencing、逐仓验证、Manifest、Review/Acceptance 接线。
- **文件存储与 Artifact 基础：PARTIAL**——file-service / RustFS / docproc 已有基础；通用 Artifact Service 的目标架构已有，但独立服务、生产授权和业务集成不能仅凭设计稿判定完成。
- **通用非 Git Delivery：NOT IMPLEMENTED / BLOCKED**——没有核验到能将非 Git 交付项与 Task Revision / Run / Lease / Generation 绑定，并纳入同一 Manifest/Review/Acceptance 的完整提交路径。
- **人类与 Harness 来源归因：PARTIAL / CHANGES REQUIRED**——局部领域已有来源字段，但缺少通用交付层的统一来源/作者/参与者/验证者语义。
- **现有 Review/Acceptance：可复用，不应复制状态机。** 扩展应以现有 Task/Run/Delivery/Review 为权威，不建立第二套 Delivery Task 或 Artifact Approval 状态机；Artifact 技术 READY 不能替代业务 Acceptance。

**实施前要求：** 设计统一 Delivery Envelope 与可重复交付项列表。每个交付项至少应有稳定引用、类型/格式、版本、内容 Hash、大小/媒体类型（适用时）、Task/Revision/Run 归属、提交者、实际产出者、来源类型、创建时间、证据关系和幂等标识。文件字节和不可变 Artifact Version 复用 file-service / Artifact Service；业务归属、权限、验收与审计仍由 AI-PM 管理。Review 必须锚定提交时的不可变 Delivery Manifest Hash。对人类直接提供/完成的内容，必须明确标记为 human_provided / human_produced 等来源事实；Harness 仅可标记为 collected/transcribed/organized，不得伪报为独立生成或验证。精确枚举与字段仍待独立设计，不在本次审查中冻结。

### 6.7 AOR-07：MCP 身份、权限与 Run 绑定核验（2026-12-06）

本项核验区分四种不能混同的身份/权限事实：真人 JWT 身份、Client Registry 凭据身份、Project 成员资格、Run/Lease 执行权。设备归因、成员资格或有效 JWT 均不能单独推导出对所有 MCP 工具的写权限；Model A 的用户交互身份也不能被当作 Model B 的 SEM/Runner 身份。

#### 已核验事实

1. **HTTP 身份认证基础较完整。** `require_bearer` 验证 JWT/JWKS；拒绝 service token 与 cross-tenant token；`require_active` 对未激活主体 fail-closed。未知主体按 inactive 建档。Client Registry 的 `cpk_` 凭据只允许用于 `/mcp`，每次请求实时查库，验证 hash、设备 active、owner/tenant 与撤销状态；失败不回退 JWT。该部分符合凭据撤销即时生效的方向。
2. **设备声明与授权分离是正确的。** 真人 JWT 的 `X-AI-PM-Device-Id` 只用于归因，缺席或无效不会授予项目权限；设备绑定 Project 不会代替真人项目成员校验。Client Credential 以 owner 真人作为授权锚点，工具层仍调用 `require_project_member`，非成员按 404 隐藏项目存在性。这一边界应保留。
3. **两类 MCP 调用的权限策略不同。** `require_mcp_permission` 只对 `provider=client-registry` 的 cpk 通道检查 `PM_MCP_READ` 与 per-tool 权限；LMMS JWT（包括 interactive / api_key purpose）直接通过该层，后续主要依赖项目成员门和具体工具业务校验。该分流是 2026-12-03 方案 A 的现行实现，不应误报为 JWT 签名验证缺失；但它意味着人类 JWT 的 MCP 操作面远宽于 Client Credential，不能代表已完成的最小权限委托。
4. **工具权限映射存在 fail-open 缺口。** 当前 `server.rs` 注册 26 个工具，`MCP_TOOL_PERMISSIONS` 仅列 12 个；`required_tool_permission` 对未列出的工具返回 `None`，即 cpk 只要拥有 `PM_MCP_READ` 就能调用这些工具。未映射的写工具至少包括 `pm_discovery_submit_findings`、`pm_submit_evidence`、`pm_discovery_submit_answers`、`pm_discovery_submit_proposal`、`pm_discovery_complete`、`pm_claim_task`、`pm_report_progress`、`pm_submit_result`。其中 `pm_discovery_submit_proposal` 的工具描述声称需要 `PM_MCP_DOCUMENT_WRITE`，但权限表没有对应行；`PM_MCP_TASK_UPDATE` 仍未分配。现有测试只验证部分映射样例，未证明所有已注册工具均被分类，也未证明未知/新增写工具默认拒绝。
5. **权限表与正式人工确认红线直接矛盾。** `auth.rs` 注释明确写“人类正式确认永不入任何 MCP 权限码（A*：仅可信 REST/UI）”，但表中却把 `pm_confirm_document_proposal` 与 `pm_veto_document_revision` 映射为 `PM_MCP_DOCUMENT_WRITE`，且 `server.rs` 仍注册这两个 MCP 工具。S03-00 API/MCP Inventory V1.1 已明确把它们标为现存实现缺陷，目标是 MCP 不提供正式确认入口。
6. **应用层 `require_human` 不能替代通道/来源授权。** 知识提案 Application Service 只检查 `core.principal.kind='human'`。MCP 工具将认证调用人的 `caller.human.principal_id` 传入确认/否决；cpk 通道的 `AuthedPrincipal` 正是设备 owner 的真人 principal。因此，只要该 Client Credential 获得 `PM_MCP_DOCUMENT_WRITE`，它就能以 owner 真人身份通过当前 `require_human`，与 A* “仅可信 REST/UI”冲突。现有 `non_human_cannot_confirm_a_redline_proposal` 测试验证的是非 human principal，不能覆盖 human owner 的 cpk 通道或 JWT purpose 为 api_key 的通道。另有 S03 审计指出 principal provisioning 的 kind 与 auth_mode/purpose 未形成可靠的人工确认双门；不能只依赖 kind 字段。
7. **Run 级 fencing 已在部分执行工具落地。** `pm_get_run_context` 校验 project membership + lease token + generation；`pm_report_progress` 与 `pm_submit_result` 进入 Run/Delivery 服务，校验 lease/generation；Client Credential claim 使用稳定 device id 作为 lease owner，命令/恢复工具限制 client channel。该基础值得复用。
8. **但不是所有写操作都绑定 Run。** Discovery 写入、技术设计事件提交、知识文档提案等是项目级工具；它们依赖项目成员或执行主体校验，并非全部受 Run lease/generation 约束。Model A 用户交互可以需要项目级资料收集，但应有明确的交互 Task/Run 关联、委托范围或显式的人类输入来源，不能把项目成员身份视作任意项目写权限。
9. **当前没有统一的“外部 Harness 委托授权”模型。** CallerContext 目前表达 human、device 与 ClientChannel；没有已核验的 Run-bound delegated subject / grant、允许的工具集合、Task/Run/Generation 绑定和撤销快照。AOR-04 的 SEM-D-02 也是 Proposed。Model B 的 Harness 不应继承 Runner 身份或真人长期 JWT；Model A 的 Harness 也不应因为用户手动启动就自动获得用户的全部项目权限。

#### AOR-07 初步裁决

- **JWT/Client Credential 认证与即时撤销：PASS（现有范围内）**——认证与凭据生命周期有明确边界；仍需结合真实生产配置核验。
- **设备归因与 Project 成员授权分离：PASS**——设备声明不是权限；owner 成员资格是 Client Credential 的项目授权锚点。
- **Run/Lease/Generation 校验：PARTIAL / PASS（仅 Run-bound 工具）**——执行上下文、进展和 Git Delivery 有 fencing；项目级写工具并不自动获得 Run 级限制。
- **Client Credential per-tool least privilege：CHANGES REQUIRED（P1）**——26 个注册工具仅 12 个映射；未映射写工具回落到只读基线，属于权限分类 fail-open。
- **人工确认隔离：CHANGES REQUIRED（P1）**——确认/否决 MCP 工具违反 A*；仅检查 principal.kind 无法识别 cpk/API-key 委托通道。
- **Model A / Model B Harness 委托身份：NOT IMPLEMENTED / BLOCKED**——没有 Run-bound delegated grant / tool allow-list / generation fencing / revoke 机制可供 Harness 使用。

**实施前要求：**

1. 对全部 MCP 工具建立唯一、穷尽、机器可验证的权限分类。未知工具、未分类写工具必须默认拒绝；测试应自动比较 `server.rs` 注册集合与权限矩阵集合，防止新增工具漏登记。
2. 把读、项目级资料/提案写、Run 级执行上报、命令通道、管理操作分开；逐工具写明 Caller 类型、Project/Task/Run 范围、是否必须 lease/generation、是否允许 Model A/Model B、审计身份和负向测试。不要把 `PM_MCP_READ` 当成通用写权限。
3. 按 A* 从 MCP 正式工具面移除/禁用 `pm_confirm_document_proposal` 与 `pm_veto_document_revision`；正式人工确认/否决只保留可信 REST/UI，并由认证主体与真实 human / interactive purpose 双重校验。Client Credential、API Key、service、Harness 委托身份均不得确认。
4. 为 Harness 定义独立 delegated caller / grant：绑定 tenant、project、task、task revision、run、attempt、generation、授权人、Harness identity/profile、允许工具集合、有效期与撤销状态。Model A 的人类协作也必须显式声明 Harness 是代办、转录、收集还是人类产出提交者；不能共享真人 bearer token。
5. 以负向集成测试验证：READ-only Client 不能执行任一写工具；缺少 per-tool grant 被拒；已撤销 Client 下一请求全工具拒绝；非成员不能跨项目读取/写入；过期/旧 generation 不能读写 Run；cpk 与 api_key 不能调用正式确认入口；Runner/SEM service identity 不能调用业务工具；新注册工具未分类时 fail-closed。



### 6.8 AOR-08：知识路由与 Intake 核验（2026-12-06）

> 本节以 AI-PM 当前 `master` 代码为只读核验基线。知识入口不是待从零建设：现有 MCP、Git-backed 知识提案、KB 发布、Intake、PC/ProjC 领域治理均已有实现；本核验判断它们是否组成从 Task Delivery 到权威知识发布的统一闭环。

#### 已核实的现有能力

1. **AI-PM 原有 MCP 知识入口已实现，且有不同语义，不能合并解释：**
   - `pm_submit_document`：创建 Git-backed Markdown 知识文档，产生 Git commit 与 revision；`doc_key` 唯一，按 `operation_id` 幂等。
   - `pm_propose_document`：调用既有 `knowledge_proposal::submit_proposal`，经质量门、红线规则、`base_revision_id` 乐观并发和 Project 级 `KnowledgeWriteCoordinator`；普通 clean 提案自动 Git commit，红线提案挂起待真人确认，拒绝则保留拒绝事实。Project Goal 提案强制红线。
   - `pm_discovery_submit_findings` / `pm_submit_evidence` / `pm_discovery_submit_answers`：Discovery 采集层，只记录发现、证据和问答，不直接写正式知识。
   - `pm_discovery_submit_proposal`：复用既有 `propose_document` 知识提案链，并镜像记录 `discovery_proposal`；不是第二条正式知识写入路径。
   - `pm_submit_technical_design`：提交幂等 inbound event 并排队分析，不等同于 Design 实体/修订/审批或通用 Delivery。
2. **KB 的 `kb.document_revision` 发布通道已经实现，旧审计结论已过时。** `kb_service::document::confirm_revision` 执行 draft→published，要求可信 `interactive` auth_mode、真人主体和项目成员；状态、真人确认信息、审计与 `kb.document_revision.published` outbox 在同一事务提交。事件消费者现已执行 `index_published_revision`（章节索引）并写通知留痕。2026-11-15 的 KB-01 / retrieval expert-review 文档中“无 draft→published 转换”是 WP-0 实施前事实，不能作为当前状态引用。
3. **统一 Intake 已有可运行的 Platform 业务载体。** `integration.intake_record` / `intake_task` 由 `pm-application::intake` 唯一写入；受理事务原子创建 Intake、子任务和 Outbox 事件。具有 `intake_type`、`channel`、`submitted_by`、`source_ref`、`content_hash`、`idempotency_key`；任务有 target_service/type/phase/status、attempt、result_ref。重复受理按 `(tenant, project, idempotency_key)` 返回原 Intake，不重复派发。
4. **Intake 路由和生命周期已有实现，但覆盖范围有限。** 八类 intake type 映射默认 KB 或 PC 任务；KB 信号经 RoutingPolicy 按 relevance、confidence、signal merge、终态后信号策略决定是否派生 PC 任务。父 Intake 状态查询派生；子任务由 Platform 消费端推进 DISPATCHED/PROCESSING/COMPLETED/FAILED/NEEDS_HUMAN_REVIEW 等状态。失败任务按既有行 attempt+1 重试；Outbox 有租约、退避和 dead-letter 运维能力。
5. **KB 与 Product Cognition 的治理是分离的。** KB 文档修订发布仅代表该 KB 修订通过真人发布门；KB memory 另有独立 proposal/review/version 规则。PC 使用独立 `pc.proposal` / `pc.approval` / cognition revision/version；发布事务校验审批事实、内容 hash、版本 CAS、L3 未解决冲突冻结，并同事务发 `pc.cognition.version_published`。`pc.change_proposed` 表示分析起草了待审提案，不表示已发布。
6. **Project Cognition 不等于 Product Cognition。** S01-04 技术认知、S01-05 项目基线属于 Platform 项目域；当前仓库还有独立 ProjC 项目技术认知派生/提案路径。它们不能被路由成 Product Cognition 的正式产品事实。正式 Requirement 仍归 S02 需求域；Design/ADR 归 S03 领域，不能仅因文档 `doc_type` 字符串而改写权威归属。
7. **来源信息在各域已有局部载体。** Intake 保留提交主体、通道、source_ref 和内容 hash；KB document revision / proposal 保留 source_ref、source_event_id、analysis_run_id、created_by、Git commit/hash；Discovery finding/evidence 保留发现类型、证据和会话；PC/ProjC 以 source/evidence 四元组和 revision 锚定来源。各处已有来源追踪基础，但还不是跨所有交付类型统一的 provenance envelope。

#### AOR-08 初步裁决

| 核验项 | 结论 |
|---|---|
| 现有 MCP 知识/Discovery 入口 | PASS（能力已存在；权限缺陷仍归 AOR-07） |
| Git-backed 知识提案质量门、幂等与并发协调 | PASS（不等于通用 Task Delivery） |
| KB draft→published + 同事务事件 + 索引消费者 | PASS（WP-0/WP-3 已接线；旧审计文档需标记 superseded） |
| Platform Intake / Outbox / 子任务状态与重试 | PASS（现有受理/派发链范围内） |
| KB→PC 条件路由 | PARTIAL（路由骨架和仓库快照路径存在；非仓库资料分析仍有桩路径/阶段限制） |
| Product Cognition 独立审批/发布 | PASS（已实现路径；不代表所有产品认知类型均有完整业务覆盖） |
| Project Cognition / Product Cognition / Requirement / Design / ADR 权威分离 | PASS（既有领域边界；跨域引用仍须遵循各自契约） |
| 任意 Task Delivery 自动进入统一 Intake | NOT IMPLEMENTED / NOT PROVEN |
| 人类与 Harness 多参与者来源的统一归因 | PARTIAL |
| 从 Delivery → Intake → 领域治理 → 正式知识发布的端到端闭环 | PARTIAL / CHANGES REQUIRED |

#### 必须保持的语义边界

- Delivery 已提交 ≠ Review/Acceptance 已通过。
- Review/Acceptance 通过 ≠ KB/PC/ProjC/Requirement/Design/ADR 已正式发布或确认。
- `kb.document_revision.published` 只表示 KB 文档修订发布；不能据此推断已自动提取 Memory 或更新 PC。
- `pc.change_proposed` 是待审批提案；只有对应领域的审批与发布事务成功后才形成正式认知版本。
- 用户提供的客户材料、用户本人完成的工作、Harness 转录/整理的材料、Harness 独立研究生成的内容必须保留不同来源和参与者归因。不得把 MCP 调用者一律当作实际产出者。
- KB、Project Cognition/ProjC、Product Cognition、Requirements、Design/ADR 各自保留领域权威；Platform Intake 负责路由与流程状态，不取得目标域正文或审批权威。

#### 实施前要求

1. 以现有 `integration.intake_record/intake_task` 为基础，定义 Task Delivery/Review 结果何时创建 Intake、何时只保留交付记录；禁止另建平行 Intake 状态机。
2. 统一 Delivery/Intake provenance 字段或引用契约：提交主体、实际产出者、参与者、来源类别（human / harness / imported / mixed）、Harness/profile/version、Task/Revision/Run/Generation、源材料引用、内容 hash、证据引用、幂等键。
3. 明确各领域路由规则：KB 文档、KB Memory、Project Cognition/ProjC、Product Cognition、Requirement、Design/ADR 的目标对象、入口 API/事件、人工门和失败/重试责任；不得由 Harness 自行选择并直接写入权威域。
4. 对 KB→PC 路由补齐非仓库输入的真实分析路径与覆盖测试；保留 relevance/confidence 规则，禁止每份 KB 资料无条件触发 PC。
5. 更新 2026-11-15 KB-01 与 retrieval expert-review 的状态说明：其“KB published 转换不存在”属于 WP-0 前历史结论；当前发布通道已实现。仍未实现的 Document→Memory 自动提取、Memory 引用文档章节、MCP Memory 工具等缺口不得与发布/索引能力混淆。
6. 补端到端验收：重复/迟到事件、跨项目引用拒绝、来源哈希漂移、人工确认通道、KB 发布后索引失败重试、PC 提案审批/发布、Intake 失败重试和终态后信号处理，以及人类/Harness 混合来源的回放。

**初步总判定：** 现有知识域和 Intake 并非空白，且多条正式治理链已实现；真正缺口是通用 Task Delivery 与既有 Intake/领域路由的统一接线，以及跨 Model A/B 的人类/Harness 参与者归因。不得把这一缺口误写成“重建 MCP”或“重建 KB/PC”。




### 6.9 AOR-09：Prompt / Skill / Workflow / Tool Profile 版本快照核验（2026-12-06）

> 核验目标不是要求 AI-PM 自研 Agent、Prompt Engine 或 Skill Runtime，而是确认平台如何固定并追溯「本次 Run 实际交给哪个成熟 Harness 的执行指令、能力配置和工具环境」。Harness 仍由外部成熟产品执行专业工作；AI-PM 负责管理契约、授权、版本引用和审计。

#### 已核实的现有能力

1. **Run Policy Snapshot 已实现，且不是空壳。** D2.1 已实现四层策略合成（organization → project → task_type → task），能力类 AND、约束类累加；`policy_snapshot` 保存 `policy_schema=composed-v1`、内容寻址 `policy_hash` / `policy_version`、`captured_at`、审批状态、`execution_enabled`、仓库基线及完整 `effective_policy`。SHA-256 哈希针对 canonical 有效策略，不含时间字段；同内容同 hash，任一策略字段变化则 hash/version 变化。该能力有合成单测、真实 PostgreSQL 集成测试和迁移测试记录。
2. **RunContract 已实现结构化业务上下文，但明确不承载工具与 Prompt。** 当前 `RunContract` 包含 Task/Run、Goal、验收标准、仓库范围、知识引用、可选 Discussion Memory / Knowledge Sections、Policy；代码注释和 D2 契约明确禁止 tool 名、prompt 模板、model 名进入该契约。Policy 读面只暴露审批要求/状态、执行开关和 snapshot scope；没有暴露完整策略 hash/version/effective policy。
3. **上下文可复现性本身存在已知非冻结部分。** `knowledge_refs[]` 默认 live resolve 最新 published revision，只有设置 `pinned_revision_no` 才能钉版；`discussion_memory` 与 `knowledge_sections` 由环境开关控制（默认 off），内容不是完整 Run 固化快照。因此，即使 Policy Snapshot 不可变，也不能据此推断完整业务上下文逐字节可复现。
4. **AI-PM 旧 Runner 已有 Adapter Profile 和 Prompt 物化。** `apps/ai-pm-runner/src/profiles.rs` 提供 zcode/codex/dsh/custom 四种启动模板；`build_prompt` 生成任务提示，`write_prompt_file` 将提示写入 Run workspace 的 `.aipm/task-prompt.md`（DSH 走 stdin）。D3 的 `CodexLaunchProfile` 已把 executable/args/workdir/environment/MCP bootstrap/instruction/approval/sandbox/timeout 结构化，并将每 Run profile 序列化到 Run 目录，执行事件留脱敏摘要。这是已有执行启动配置能力，不应误判为完全没有 Profile。
5. **但启动 Profile 尚未成为平台可验证的不可变版本对象。** 当前 `SemExecutionRequest` 只有 opaque prompt、`harness_profile`、Runner capabilities、supervision mode；`sem_dispatch` 固定 `harness_profile=codex`、capabilities 为空、unattended，prompt 只拼 Task title/description。请求未携带 Task Revision / Run Contract hash、Launch Profile version/hash、Harness 安装版本、Prompt/Instruction bundle ref、Skill/Workflow refs 或授权快照引用。SEM 对 prompt 按 opaque bytes 传输，不能替 Platform 生成这些权威记录。
6. **Client/Adapter Registry 与 Capability/Role/Skill Registry 不是一回事。** 现有 Client Registry、Runner readiness 和 zcode/codex/dsh/custom adapter 模板是真实能力；但 S05 / V2 代码对齐材料仍把 Capability Registry、Project Role、自动 Role-Capability 匹配列为未实现/后续项。AI Team Role 对接文档状态为「已裁决未实现」，其中 Instructions + Skills 随 Task 下发是目标设计，不是当前已完成能力。仓库 `.agents/skills` 是本仓库开发工作流资产，不能当成外部 Harness 的运行时 Skill Catalog。
7. **Model A 与 Model B 的证据采集能力不同。** Model B 由平台/Runner 生成启动参数和 workspace 文件，具备采集结构化 Launch Profile 与进程事件的基础；Model A 是用户自行交互的外部 Harness，AI-PM 不控制其本机安装、模型、扩展、指令文件和工具版本。当前没有统一声明/签名/采集机制把 Model A 的实际环境与 Model B 的启动快照归一为 Run 级证据。

#### AOR-09 初步裁决

| 核验项 | 结论 |
|---|---|
| 四层 Policy Snapshot 内容寻址与 Run 固化 | PASS |
| RunContract 业务上下文结构化 | PASS |
| RunContract 完整上下文逐字节冻结 | PARTIAL（知识引用可 live resolve，注入受开关控制） |
| 旧 Runner Adapter Profile / Prompt 物化 | PASS（当前实现范围） |
| D3 Codex Launch Profile 每 Run 结构化生成 | PASS（本机 Run workspace 与脱敏事件范围） |
| Launch Profile / Harness / Prompt / Skill / Workflow 的平台权威版本与 hash | NOT IMPLEMENTED / NOT PROVEN |
| SEM 派发绑定具体 Task Revision / Run Contract / Profile 快照 | NOT IMPLEMENTED / BLOCKED |
| Capability / Project Role / Skill Catalog 与自动匹配 | NOT IMPLEMENTED（目标设计已登记，不应称现有功能） |
| Model A / Model B 统一执行环境归因与可复现性 | PARTIAL / CHANGES REQUIRED |

#### 设计边界与实施要求

1. **不建设自有专业 Agent 或编码 Harness。** Prompt/Skill/Workflow 是平台给成熟外部 Harness 的任务契约与执行材料；Harness 负责专业执行，AI-PM 不复制 Codex/Claude Code/OpenCode 等产品能力。
2. 在现有 Task Revision / Run / Policy Snapshot 上增加版本引用，不新建第二套 Task/Run 状态机。建议形成不可变 `ExecutionBundle`（名称待裁决），最少引用：
   - Task Revision 与 Run Contract canonical hash；
   - Policy schema/version/hash；
   - Prompt/Instruction bundle id、version、content hash；
   - Skill bundle refs（每个 skill 的 id/version/hash；不将本仓开发 Skills 自动纳入）；
   - Workflow id/version/hash（若本次任务使用）；
   - Harness Adapter/Profile id/version/hash；
   - Harness 产品与实际安装版本、启动参数规范化摘要；
   - MCP bootstrap/schema 版本与授权 grant 引用（不含明文 token）；
   - Runner OS/架构、必要 Runtime/依赖版本和能力声明；
   - 知识引用的具体 revision/content hash，及实际注入的 memory/section refs。
3. `ExecutionBundle` 在授权/Run 启动前形成并不可变；更新 Prompt、Skill、Workflow、Policy、Adapter 或 Harness Profile 只影响后续 Run。任何重试新 Run 必须明确选择继承原 bundle 或重新解析新 bundle，并记录选择理由；禁止悄悄漂移。
4. Bundle 同时保存可审计的内容引用和 hash。Hash 只能校验内容，不能替代可取回的版本正文；正文应存放在现有 Git/Artifact/配置权威存储中，Run 只保存不可变引用与校验值。不得将密钥、长期 token 或私有凭据写入 Prompt、Profile 文件、事件或 bundle。
5. Model B：由 AI-PM 固定 bundle，SEM 只传递 opaque 引用/材料，Runner 按批准的 Profile 启动外部 Harness 并回报实际安装版本、启动事实和进程证据；不能只靠 SEM 受理 202 认定已启动。
6. Model A：不要求 AI-PM 控制用户本机 Harness，但用户启动/首次提交时应允许记录 Harness 名称/版本、Profile/Skill/Instruction 声明、Run Contract hash 与来源归因；无法验证的字段标记为 self-reported/unknown，不伪装成平台验证。用户可继续在 Harness 中讨论、补材料和人工完成工作。
7. 将 Policy Snapshot、业务上下文快照、执行环境 Bundle 分成三个明确层次；不得把 `policy_hash` 误用为完整执行环境哈希，也不得把 RunContract 的 `contract_version` 当作 Prompt/Skill/Tool Profile 版本。
8. 后续实施必须提供负向与回放测试：版本更新不改变活动 Run；同一 Bundle hash 稳定；内容变化必改 hash；缺失/无法取回版本 fail-closed 或明确人工介入；重试继承/升级选择可审计；Model A 未验证声明不被标成 verified；Model B 真实 Harness 启动版本与授权 Profile 一致；凭据从所有审计和快照内容中脱敏。

**初步总判定：** Policy Snapshot 与旧 Runner 启动 Profile 均有真实实现，但它们不是统一的 Run 执行环境版本快照。完整缺口是将业务上下文、策略、Prompt/Skill/Workflow、Harness Profile/安装版本和 MCP 委托授权统一固定为 Run-bound Execution Bundle，并让 Model A 能诚实记录其外部环境声明、Model B 能验证实际启动环境。该工作应复用现有 Platform/Runner/SEM/MCP 能力，不新建专业 Agent。



### 6.10 AOR-10：跨仓端到端权威链与运行事实核验（2026-12-06）

> 本轮按各仓库当前默认分支读取 README、架构基线、协议草案与验收材料。跨仓结论区分「目标职责」「文档草案」「代码已实现」「双边验收通过」，不能以单仓 README 或旧审计结论自动覆盖另一仓当前契约。

#### A. 跨仓核验基线

| 仓库 | 当前核验基线 | 关键事实 |
|---|---|---|
| `ai-pm` | `master` 与本 PR 分支 | Task/Run/Lease/Generation、Policy Snapshot、原有 MCP、Git Delivery、KB/PC/Intake 已有实现；旧 `apps/ai-pm-runner` 仍可构建并持有直接 Platform MCP 控制路径 |
| `smark-sem` | `main` README + 新 Authority Boundary / SDK / Protocol Draft | 已有 Platform↔SEM HTTP Inbox/snapshot/release 与 Runner identity 基础；WSS 持久连接明确延期至 SEM 2.0；新执行消息协议/SDK仍在 Draft / review pending |
| `smark-window-runner` | `main` README + `SEM-INTEGRATION.md` | REWRITE-01 本机 Desktop Launcher/Supervisor 已完成并有测试；SEM WSS client/双边派发验收未完成；MCP bootstrap 只有连接事实，不含凭据 |
| `smark-linux-runner` | `main` README + `CLI-AGENT-EXECUTION.md` | 本机进程核心开发中；systemd scope/cgroup 与重启对账仍是生产门禁；SEM 集成等待正式协议/SDK |
| `smark-mcp` | `main` README | 独立远程 MCP Gateway 的 V1.0 架构设计仓，明确无实现代码；迁移 AI-PM MCP 需上游 API 和安全模型批准 |
| `smark-engineering-skills` | `main` README | 可移植工程 Skill 内容源仓；不等于 AI-PM 已实现运行时 Skill Catalog / Execution Bundle |

#### B. 全链权威边界裁决

1. **业务权威留在 AI-PM。** Task/Revision/Run/Lease/Generation、授权、Task 状态、业务命令、Interaction/HIR/Barrier、Delivery 验证、Review/Acceptance、Task retry/successor 和业务审计均由 AI-PM 负责。SEM 的 execution/binding/delivery ledger 是基础设施事实，不得复制成第二套业务 Run 状态。
2. **SEM 负责基础设施执行消息和资源。** SEM 新 Authority Boundary 明确：Platform 发送不透明 execution message；SEM 负责受理、Runner 路由/投递、基础设施状态、资源预留/释放和 Runner 观察回报；Runner 负责本机 Harness 进程启动/停止和 OS 证据。SEM 不解析 Prompt 推断业务意图，也不决定业务成功/失败/重试。
3. **重要架构漂移：旧 WSS 目标设计已被新 SEM V1 方向取代。** SEM 当前 README 明确 WSS 持久连接与 Runner 调度派发延期到 SEM 2.0 Roadmap；新权威边界和替代协议草案正在定义 Platform↔SEM HTTP、Runner↔SEM 传输和独立执行生命周期。因此 AOR-03 早期「WSS 是唯一控制路径」已过时，不能作为当前冻结决策。应统一为「SEM 是唯一 Runner 基础设施协调/派发权威」，具体传输以 SEM 新协议双边批准后的规范为准。不得在 AI-PM/Runner 侧继续实现旧 WSS 草案，也不得把 HTTP Inbox 受理误认为 Runner 已收到或启动 Harness。
4. **SEM 当前实现不等于生产 Runner 执行闭环。** SEM README 声明 `/internal/sem/v1` Inbox/snapshot/release 与 `/internal/runner/v1` identity 有真实 PostgreSQL 集成测试；但 WSS 持久连接/Runner 调度派发未实现，Runner 客户端也不在 SEM 仓库。新协议、SDK、双边生命周期/身份/fencing/delivery 契约仍为 Draft / review pending。HTTP 受理、身份 enrollment、Runner 派发、进程观察和释放回执必须分别验收。
5. **Runner 仓库只负责本机进程事实。** Windows REWRITE-01 的本机 Supervisor 测试完成，不等于 SEM 端到端接入。Windows README 声称已连接 approved WSS，与自身 `SEM-INTEGRATION.md`（WSS 客户端未实现）及 SEM README（WSS 延期）矛盾，必须修正。Linux README/CLI 架构仍把 SEM 集成列为协议门禁，systemd containment/restart reconciliation 未完成，不能宣称生产 Runner 就绪。
6. **旧 AI-PM Runner 是 Model B 迁移阻断。** `apps/ai-pm-runner` 通过 Platform MCP Claim/Lease/command polling/ACK 并启动 Harness；它不是 Model A。SEM/Runner 新链路未通过 E2E 前不能简单关闭旧 Runner；正式 Model B 上线前也不能允许旧路径与 SEM 对同一 Run 同时调度。必须定义 fencing 切换/灰度策略、单一 active executor 路径、回滚条件和生产配置验证。
7. **AI-PM 原有 MCP 仍是现行业务 MCP。** `smark-mcp` 仅有 V1.0 设计集、无实现代码。它是未来独立 Gateway 候选，不是已经替代 ai-pm MCP 的现役服务。迁移需上游 API、安全模型、工具权限映射、兼容与双边验收；在此之前 Model A/B Harness 均以现有 AI-PM MCP 为业务接口基线。
8. **身份信任域必须独立。** SEM Runner enrollment 只证明基础设施设备身份，不授予 Task/Project 业务权限；Harness 使用 AI-PM Run-bound delegated identity/grant；Model A 用户身份/参与者归因与 Harness 代办身份不能混同。SEM SDK service identity、Runner key、AI-PM human JWT、Client Credential 和 delegated Harness grant 不是可互换凭据。
9. **交付阶段不可合并。** Harness MCP 提交是业务 Delivery；Runner/SEM process exit 是基础设施观察；AI-PM Review/Acceptance 是业务验收；KB/PC/ProjC 等领域审批与发布是知识权威变更。任一前置成功不能自动替代后续门禁。
10. **Skills 仓库是内容来源，不是运行时执行器。** `smark-engineering-skills` 提供可移植 Skill 内容；AI-PM 选用时仍需版本/Hash 引用、适用范围、来源与审批，并由外部 Harness 加载。不得把 Skill 源仓误认为 Agent Runtime 或 AI-PM Capability Registry。

#### C. 跨仓冲突与风险

| ID | 严重度 | 冲突/风险 | 处理要求 |
|---|---|---|---|
| X-01 | P0 | AI-PM 旧 Runner MCP 控制路径与目标 SEM 唯一 Runner 控制面并存 | 定义单一派发开关、互斥、fencing、观测与回滚；不得双发 |
| X-02 | P0 | SEM 新执行消息协议/HTTP 生命周期与 PR #29 旧 WSS 目标措辞不一致 | 以 SEM 新 Authority Boundary + 双边批准的规范协议更新 PR #29；旧 WSS 仅作为历史方案 |
| X-03 | P1 | Windows README 声称已连接 WSS，但集成文档和 SEM README 证明尚未实现 | 修正 README 为本机 Supervisor 已实现、SEM transport/client 未实现/待双边合同 |
| X-04 | P1 | AI-PM 现有 MCP 与独立 `smark-mcp` Gateway 设计易被误读为两套现役 MCP | 明确原有 MCP 现役；Gateway 仅设计候选，迁移需单独批准 |
| X-05 | P1 | SEM HTTP Inbox 受理、Runner enrollment 与真实 Runner delivery/process lifecycle 易混淆 | 分别验收 durable accept、Runner authenticated delivery、process start/exit、release/reconciliation |
| X-06 | P1 | Runner 本机测试绿不代表 SEM 双边/独立主机/重启/故障注入通过 | 必须有 shared fixtures、真实 Windows/Linux Runner 与 SEM bilateral E2E |
| X-07 | P1 | Runner、SEM service、Harness delegated、Human 身份信任域不同 | 独立密钥/受众/授权/撤销和负向测试证明不可混用 |
| X-08 | P1 | Task Delivery、SEM process observation、Review、Knowledge publication 分属不同权威 | 保持事件/状态分离，不把某一层成功映射为下一层成功 |
| X-09 | P2 | Skills 内容仓已存在，但运行时 Skill Registry/版本 Bundle 未实现 | Execution Bundle 引用不可变内容，不建设自有专业 Agent |

#### D. AOR-01～10 全链综合判定

| 链路阶段 | 当前判定 | 主要未闭合点 |
|---|---|---|
| Task / Revision / Run / Lease / Generation | PARTIAL | Platform 业务权威与 A/B 互斥基础存在；旧 Runner 回收及新 SEM 执行链切换仍需验证 |
| Authorization / Policy Snapshot | PARTIAL | Policy Snapshot 已实现；AOR-07 工具权限 fail-open、正式人工确认 MCP 冲突、Harness grant 未实现 |
| Execution Bundle | NOT IMPLEMENTED | Policy 与本机 Launch Profile 已有；Run-bound Prompt/Skill/Workflow/Harness/Context bundle 缺失 |
| Platform Outbox → SEM | PARTIAL | HTTP Inbox 与 SDK 方向存在；新协议/SDK仍 Draft，双边签名/幂等/回调/重试验收未闭合 |
| SEM → Runner → Harness | BLOCKED | SEM Runner transport/dispatch 未完成；Windows 文档冲突；Linux containment/恢复门禁未过 |
| Harness → AI-PM MCP | PARTIAL | 原有 MCP 业务能力已实现；least privilege、正式确认隔离、delegated identity P1 未闭合 |
| Delivery → Review/Acceptance | PARTIAL | Git Delivery 与验收已有；通用非 Git Delivery 和完整 provenance 缺失 |
| Delivery/Acceptance → Intake | PARTIAL | Intake 已实现；任意 Task Delivery 的统一接线未证明 |
| Intake → KB/ProjC/PC/Requirements/Design/ADR | PARTIAL | 多个领域治理路径已实现；各自权威与审批发布门必须保持独立 |
| 全链审计/故障回放 | NOT PROVEN | 各层有局部审计/幂等/测试；缺少跨 Model A/B 统一 correlation、chronology replay 和完整 fault matrix |

#### E. 端到端验收场景

1. **Model A**：用户自行启动成熟 Harness；建立唯一 Task-bound Run；人类多轮讨论/客户资料输入/人工成果粘贴；Harness 经现有 AI-PM MCP 读取和提交；Human/Harness/Mixed 来源分别记录；长时间 waiting 不误判为 Runner timeout；Delivery、Review、Intake 和领域发布门独立。
2. **Model B**：AI-PM 固定 Revision/Authorization/Execution Bundle 并写 Outbox；SEM 幂等受理、授权目标 Runner、容量预留并完成真实 delivery；Runner 启动准确 Profile/Harness；Harness 使用短时 Run-bound MCP grant；业务 Delivery 与进程观察分别回传；Platform Review/Acceptance 后发 release；Runner/SEM 提供进程终止和资源释放证据。
3. **双入口并发**：Model A 与 Model B 同时尝试同 Task，只能有一个活动 Run/执行权；跨模式切换必须经过明确释放/终止/重新授权，不能只靠 UI 隐藏入口。
4. **故障恢复**：Platform/SEM/Runner 重启、Outbox/Inbox 重复、HTTP 超时结果未知、Runner 断网但 Harness 仍存活、workspace/volume 丢失、旧 generation 回报、取消 ACK 丢失、进程退出证据迟到；不确定状态不得被误判为终止或安全重派。
5. **交付与知识治理**：重复 Delivery 幂等；manifest hash 固定；Review 只针对不可变 Delivery；Intake 重试不重复派生；KB/PC/ProjC 发布失败可恢复；Human 来源不被 Harness 覆盖。
6. **身份权限**：Human、Model A Harness、Model B Harness、Runner、SEM service、AI-PM Platform service、MCP Client Credential 互相不能冒充；未知 MCP 工具 fail-closed；撤销按规定时限生效；正式人类确认只允许可信交互入口。
7. **迁移回滚**：旧 AI-PM Runner → SEM 新路径切换时，证明某一 Run 只有一个派发者；切回旧路径前确认 SEM 执行已释放/终止或被 Barrier 隔离，不能因 feature flag 回滚而启动第二份 Harness。

#### F. AOR-10 裁决与下一步

- **AOR-10：CHANGES REQUIRED / 全链尚未具备生产准入证据。**
- 本轮不要求重写现有 MCP、Task/Run、KB/PC 或 Runner 本机 Supervisor；要求收敛权威、补齐跨服务合同、修正过时文档并完成真实双边测试。
- PR #29 中 AOR-03 的旧 WSS 目标描述必须按 SEM 新权威边界修订：SEM 唯一负责 Runner 基础设施派发/协调，但当前 V1 transport 是待双边审查的 HTTP/执行消息方向；WSS 持久连接延期至 SEM 2.0，不能继续作为当前 V1 冻结前提。
- 建议实施顺序：P0-1 MCP 权限 fail-closed + 人工确认隔离；P0-2 唯一派发路径/旧 Runner 迁移 fencing；P0-3 SEM↔Runner 正式协议与双边验收；P1-1 Run-bound Harness grant/bootstrap；P1-2 通用 Delivery/provenance；P1-3 Execution Bundle；P1-4 Delivery→Intake 接线与端到端回放。依赖关系需由独立实施计划细化，本审查不授权代码修改。

**最终结论：** AI-PM 的业务权威基础和原有 MCP 能力不应重建；SEM 与两个 Runner 仓库已形成新的职责方向，但跨仓协议与实现状态尚未闭合。当前最大系统风险不是缺少新的 Agent，而是旧 Runner 与目标 SEM 控制面迁移、MCP 授权/委托、Runner 实际派发、交付归因和知识治理之间尚未形成一条可端到端验证的唯一链路。

### 6.11 需要修订的术语

“Runner 通过 MCP 获取任务”应改为精确表达：**Runner 经 SEM 获得执行意图并启动外部 Harness；外部 Harness 通过 AI-PM MCP 获取业务 Task 上下文并提交结果。** Runner 的 SEM 控制通道与 Harness 的业务 MCP 通道分离。


### 6.4 Web Conversation 与 Harness Interaction Context

大多数 Agent Task 的实际对话应发生在成熟 Harness 中；AI-PM Web 主要承担需求分析、客户资料提交、业务决策、审批、任务规划和成果查看。A 模式（用户主导/有人值守）可以直接在 Harness 中持续交互，不等同于 Web Conversation。

一次 Harness 工作交流可以先后关联多个 Task；一个 Task 也可以跨多个 Harness Session/Attempt 继续。Task、Run、Harness Native Session、Executor Session 和 Runner Process Identity 必须保持不同身份。每个 Task 重新检查权限、Scope 和验收标准；共享对话上下文不继承权限。

现有 DK-0 的 `ai.conversation` 是 AI-PM 原生业务对话入口，不是外部 Harness 聊天存储，也不是通用 Work Session。现有 Session Manager 的 per-Attempt Native Session 采集与 Resume 默认关闭规则继续有效。**本架构不新增 `ai_work_session` / `ai_work_session_task` 平行表。**

具体生命周期、跨 Task 关联、Harness Native Session 复用条件、A/B 模式映射、八种 Task Type 与实现前置核验，见 [Interaction Context Contract V1.0](docs/architecture/external-agent-orchestration/interaction-context-contract-v1.md)。该补充契约不授权新数据库表、API、MCP 工具或 SEM wire schema。

## 7. MCP：业务工具面，不是调度与执行 Runtime

MCP 工具应保持工具厂商中立、业务语义稳定、权限最小化。至少覆盖：

- 查询当前 Run/Task 上下文和授权范围；
- 读取 Task Revision、验收条件、依赖和必需知识引用；
- 在授权范围内搜索 KB / Project Cognition / Product Cognition；
- 报告进度、阻塞、需要人类决策；
- 提交结构化结果、证据、附件/文件引用、Git 交付引用；
- 提交知识变更候选，不提供绕过治理的通用知识写接口；
- 查询 Review/Acceptance 结果与修改意见。

MCP 的 claim 工具若保留，必须明确属于 Model A 外部 Client 主动领取路径；在 SEM 标准模式下，Harness 的 MCP 会话绑定既有 Run/lease，不能再另起一条独立领取路径。具体工具名继续遵循现有 `pm_*` 契约，不因旧讨论文档而另建 `task.*` 平行 API。

MCP 成果提交的响应语义应区分“已接收/已登记”“验证通过”“Review 通过”“Task 完成”“知识已发布”，不得把这些状态合并成一个 success。

## 8. Delivery：所有专业任务统一交付，但交付物类型不同

### 8.1 通用 Delivery Envelope

**目标契约（尚未由当前实现完整提供）**：每次提交至少带有 project/task/revision/run 标识、执行者身份、lease/generation、幂等键、summary、完成/未完成范围、evidence、risk、unresolved_questions、deliverable_refs、建议后续动作。当前 D4 `pm_submit_result` 是 Git Commit 专用实现，不是该通用 Envelope。

### 8.2 按交付类型校验

- 编码：Commit/PR、仓库/分支、基线、变更文件、测试结果、构建证据。
- 架构设计：设计文档、方案比较、约束追踪、ADR 草案、待决项；没有 Commit 不代表失败。
- 技术调查：资料来源、版本/日期、证据与推断分离、比较维度、建议与不确定性。
- 实验：原型/代码（如有）、环境、参数、结果数据、复现步骤。
- 测试/审查：测试范围、环境、用例/Findings、严重度、证据、未覆盖部分。
- 文档：文档路径/修订、读者、覆盖范围和引用来源。

现有 `pm_submit_result` / `task_repository_commit` / delivery manifest 是编码交付链的重要实现；`pm_submit_document`、`pm_submit_technical_design`、Discovery Findings/Evidence 和 docproc Artifact 各有独立语义，均不能单独替代通用非 Git Delivery。AOR-06 已核验：当前没有完整的 Task/Run 绑定非 Git 交付路径。应复用现有 file-service / Artifact Service 方向和 Task/Run/Review 权威，补齐通用 Delivery 引用、来源归因与 Manifest/Acceptance 接线；不得直接新增第二套 Task/Run/Delivery 状态机。

## 9. Knowledge Management：按领域归属，不把成果直接写成知识

### 9.1 成果路由目标

| 结果归属 | 适用内容 | 目标领域/权威 |
|---|---|---|
| Attachment / Delivery Artifact | 原始报告、图表、补丁、日志、实验数据、截图、二进制等 | 附件/对象存储及 Delivery 引用；保留来源与哈希 |
| KB | 可跨项目复用的技术资料、操作知识、经验、研究材料及其证据 | KB-Service；遵循 KB revision / proposal / publish 规则 |
| Project Cognition | 当前项目目标、领域模型、架构、约束、项目约定、项目技术事实 | Platform 项目认知域（现有 S01-04 / S01-05 等边界）；不是 PC 正文 |
| Product Cognition | 跨项目的产品定位、产品事实、产品约束、正式产品认知和关系 | 独立 PC-Service；遵循 PC L0-L3、PC Proposal/Conflict/Review/Publish 治理 |
| Requirements / Design / ADR | 正式需求、设计基线、架构决策 | 对应业务域与人类确认/审批边界 |
| Task / Delivery / Review | 执行状态、交付记录、验收和审查结论 | AI-PM Platform |

### 9.2 统一 Intake，不统一知识所有权

外部 Harness 的提交先作为 Delivery / Evidence / Artifact / Intake Candidate。Platform 依据内容类型和来源创建或关联 Intake，路由到目标领域；KB 与 PC 不直接互相调用，遵循 KB-PC V1.1 的“KB 信号 → Platform 路由 → PC 分析”协作方式。Project Cognition 仍属于 Platform 项目知识域，不得误路由为 Product Cognition。

AI-PM 可以提出归档建议、去重、关联和冲突分析；目标领域服务执行自己的领域校验和版本治理。正式需求、重大架构决策、Product Cognition 权威版本以及其他受保护内容，必须经过既有人工确认/审批。Agent 提交成功不自动发布。

### 9.3 来源追踪

每个知识候选至少保留 source Task、Task Revision、Run、外部工具/版本、提交者、时间、原始交付物引用、证据引用、内容哈希、目标领域和审批/发布结果。知识修订必须能回溯到产生它的交付。

## 10. 当前实现映射与审查发现

以下是本次对现有文档与指定代码文件的只读核对结果。PA07-IMP-003 等历史审计有明确 HEAD/迁移范围；其 VERIFIED 不能自动视为 2026-12-06 当前 HEAD 的重新验收结果。

| 领域 | 已有实现/证据 | 当前审查判断 |
|---|---|---|
| Platform 管理分析 | `pm-ai::Orchestrator`、`AnalysisModel`、PolicyEngine、Worker Analysis Job；`ai-pm-worker` 有分析、导入、Outbox、调度等循环 | 这是平台管理分析，不应被命名或扩展成替代编码 Agent；需在代码注释/模块边界持续明确 |
| Agent 身份/Role | `ai.agent_definition`、`core.tenant_agent`、`core.project_member.role` 等 | 现有身份归因/职能值不能直接解释为外部工具注册目录或专业执行 Agent；旧 Project AI Team V2 文档中新增 Role Catalog 的提案不能自动视为已批准架构 |
| Task / Run | `delivery.task`、Task 状态机、Task Revision、Task Dependency、Run、Run Gate Snapshot、Product Acceptance 等 | 核心业务执行模型已有；Task Type 仍为可空 TEXT，无受控 Catalog/Contract Profile；必须保持唯一状态机与单一 Run 授权权威 |
| Dispatch | `run_dispatch::claim_once` / `claim_task_run` / `claim_task_run_as_client` 共用 `claim_core`；`run_context.rs::c16_dual_entry_concurrency_keeps_one_active_run` 覆盖双入口并发；七门资格评估、TaskReady Outbox Handler、SEM Execution Port | 同一 Task 的 Model A / Model B 活动 Run 原子互斥已有测试证据；Model A 用户交互等待/恢复语义仍需验收 |
| SEM | `SemExecutionPort` / `SemSdkAdapter`；Worker 调用 dispatch/sync/release terminal rounds | 与 SEM 作为唯一 Runner dispatch/handoff coordinator 的近期决策方向一致；不能把旧文档中 Runner 直接控制平台执行的描述当成现状 |
| Runner | Windows/Linux Runner 仓库分别负责主机侧生命周期 | 当前审查仅确认 AI-PM 侧 SEM Port 接线；Runner 各仓库当前 HEAD 的真实工具启动能力、工具适配器、MCP 环境注入和退出回执仍需跨仓 Fresh-Clone 复核 |
| MCP | `crates/pm-mcp` 有 task list/context/claim/progress/submit 等工具；`pm_report_interaction` 是 `spawn` / Model B ACP 人工介入流程；Caller/Lease 校验已存在 | Model A 人类全程参与不等同于 Model B ACP `report_interaction`；`pm_submit_result` 是已实现的 Git 专用提交，通用非 Git Delivery 尚未实现 |
| Delivery | `pm_submit_result`、`delivery.task_repository_commit`、`delivery.v_task_delivery_manifest`、任务/项目交付读模型、Review/Acceptance；file-service/RustFS、docproc、Artifact Service 设计 | Git 交付已有实现；非 Git Delivery 与 Task/Run/Review 的业务接线未实现/未证明；通用来源归因仍缺 |
| KB | `knowledge_proposal::submit_proposal`、质量门、红线、confirm/veto、KnowledgeWriteCoordinator、Markdown+Git | 已有受治理的知识提案与写入链；不能用通用 MCP 写接口绕过 |
| Project Cognition | S01-04 技术认知、S01-05 项目基线等 Platform 域能力 | 与 PC-Service 分开；其确定性派生/现有审批规则不能因为引入外部 Agent 而自动改成 LLM 自治写入 |
| Product Cognition | PC-01A/01B 设计、PC-Service V1.1 架构；当前独立服务化 Phase 4-7 未授权，PC 核心实现不等同于已完成 | 只能按既有 PC 设计和治理实施；本审查不授权提前拆服务或更改 PC 领域模型 |

### 10.1 必须统一的文档张力

1. PA-07 Agent Team 文档中的“专业 Agent”必须解释为**外部 Harness 承载的专业工作能力/逻辑角色**，不是平台自有执行 Agent。建议后续增量修订术语，不建立九个固定 Agent。
2. PA-07 Task Execution 与 PA-07 Agent Team 对 Runner 控制链的描述，必须服从近期 SEM 基线：Platform 是 Run/Lease/Generation 权威；SEM 是 Runner dispatch/handoff 唯一协调者；Runner 不通过 Platform MCP Claim/renew/control；Harness 业务 MCP 保留。
3. 旧 `ai-pm-mcp-executor-positioning-v1.md` 是讨论记录，不能覆盖现有 `pm_*` 工具契约或更新的 SEM 控制通道决策。
4. 旧 Project AI Team V2 的 13 Role Catalog、Work Session、Agent Role Version 等提案不能仅因文档存在就新增为正式实体；须与已合并的 AGENTS.md 红线及现有实现重新裁决。
5. Model A 是用户主导的交互模式，Model B 是 SEM 调度的标准执行模式；两者必须明确区分入口、执行事实和暂停语义，同时共用授权与 Run 唯一性，不得发展成独立状态机。

## 11. 需要实施前完成的代码级核验

本审查不是完整 fresh-clone 实施审计。以下项目必须以最新 master HEAD、迁移和真实运行配置重新核对后才能进入代码修改：

| ID | 核验项 | 证据要求 |
|---|---|---|
| AOR-01 | 外部工具注册/安装/版本/能力 | AI-PM、SEM、Windows/Linux Runner 三仓真实模型与配置映射；区分“已安装”“已验证”“可调度” |
| AOR-02 | Model A / Model B 共存 | 双入口 `claim_core` 与 C16 并发测试已有证据；继续核验 Model A 长时交互等待/恢复、暂停期间 lease 语义、模式切换与迟到提交 fencing |
| AOR-03 | SEM 控制面唯一性 | 已发现 SEM WSS/dispatch runtime 未实现、Windows/Linux 未接入、AI-PM 旧 apps/ai-pm-runner 仍可直接 MCP Claim/控制，以及 SEM submit→executor_kind='sem' 落账窗口的潜在 Claim 竞态；需停用旧路径、补唯一派发 fencing 和跨仓 E2E |
| AOR-04 | Harness 启动契约 | 本机 Launcher/Supervisor 已有部分实现；但 Run-bound MCP bootstrap、SEM opaque grant delivery、Runner Credential Broker、AI-PM delegated caller/grant/ticket/token/revocation 均未实现；SEM-D-02 仍为 Proposed。禁止以长期 token 写入 env/argv/workspace 作为绕过 |
| AOR-05 | Task Type 与非编码 Task Contract | Task Type Catalog/Contract Profile、非编码任务输入/输出/证据/验收规则、Model A/B 共用契约及 Run 快照 |
| AOR-06 | Delivery 统一性 | 通用非 Git Delivery Envelope、Artifact Reference、Manifest Hash、来源/作者/参与者归因、幂等提交及现有 Review/Acceptance 接线；复用现有 Task/Run 状态机 |
| AOR-07 | MCP 身份/权限与 Run 绑定 | 26 个工具穷尽权限分类且未知默认拒绝；修复 8 个未映射写工具；按 A* 禁止 MCP 正式确认/否决；建立 Model A/B Run-bound delegated caller/grant、allow-list、generation fencing 与撤销；补全负向集成测试 |
| AOR-08 | 知识路由 | Intake 的目标域、父子任务状态、重试/幂等、KB/PC 事件契约、Project Cognition 与 Product Cognition 不混淆 |
| AOR-09 | Prompt/Skill/Workflow/Tool Profile 版本快照 | Policy Snapshot 已实现；Adapter/Prompt 物化已有基础；完整 Run-bound Execution Bundle 与 Model A/B 统一归因未实现 |
| AOR-10 | 跨仓全链路审计 | 业务/基础设施权威分离、协议版本对齐、旧 Runner 迁移 fencing、双边 E2E 与故障回放 |

## 12. 实施分批建议

### Phase 0 — 架构和代码事实对齐（当前阶段）

- 逐项完成 AOR-01~10。
- 修订 PA-07 Agent Team 与 Runtime 文档，消除“平台自有专业 Agent”的歧义。
- 将 SEM 近期架构决策同步为 PA-07 执行链的上位实现约束。
- 复核旧 Project AI Team V2 提案的有效性，标记 Accepted / Superseded / Historical / Needs Decision。
- 形成跨仓接口与所有权矩阵、代码路径矩阵、缺陷/冲突清单。
- 本阶段只做文档与只读代码审查；未经单独批准不改业务代码、DB、迁移和协议。

### Phase 1 — 外部工具管理与统一执行契约

- 定义 Tool Profile / Installation / Capability / Runner Binding 的最小模型（先复用现有 device/runner 结构，不预设新表）。
- 定义 Task Type 与 Delivery Contract 的最小扩展。
- 固化 Model B 标准执行与 Model A 用户交互模式的关系、模式标识、唯一活动 Run 互斥和切换规则。
- 固定 Prompt/Workflow/Skill/Tool Profile 的 Run 快照策略。

### Phase 2 — 非编码交付闭环

- 支持架构设计、技术调查、实验、审查、文档等不产生 Git Commit 的交付。
- 统一附件/报告/证据引用和验收记录。
- 与 Delivery Review / Acceptance 现有流程集成，不新增平行状态机。

### Phase 3 — 知识 Intake 与领域路由闭环

- 将外部 Agent 提交的知识候选/资料/结论映射到 Intake。
- 路由至 KB、Project Cognition、Product Cognition 或 Requirements/Design/ADR。
- 完成来源追踪、冲突检测、人工确认、版本发布与回滚。
- 遵循 KB-PC V1.1，PC Phase 4-7 仍需既定授权。

### Phase 4 — 运行与治理质量验收

- 多 Runner、多外部工具混合执行。
- Run/lease/generation fencing、取消、崩溃恢复、重复提交、迟到回报和权限撤销测试。
- 完成从任务创建到知识发布的端到端审计回放。

## 13. 明确不做

- 不创建 9 个固定专业 Agent 作为平台执行服务。
- 不开发自有 Coding Agent、Architecture Agent、Research Agent、QA Agent 或替代 Harness。
- 不在 AI-PM、SEM、Runner 或 MCP 仓库重复实现成熟外部工具的专业执行能力。
- 不将 MCP 作为 Runner 调度/进程控制通道。
- 不让 Runner 成为业务 Task/Run 权威。
- 不为非编码任务强制创建 Git Commit。
- 不让外部 Agent 直接写入正式需求、ADR、KB 或 Product Cognition 权威版本。
- 不把 Project Cognition 与 Product Cognition 混为一域。
- 不因本审查自动创建 DB 表、迁移、API 或新的 Agent Role Catalog。
- 不将历史审计报告中的 VERIFIED 当作最新 HEAD 已重新验收的证据。

## 14. 本审查请求确认的事项

本稿优先统一已明确的架构约束，不擅自改变既有授权。以下仅列需要人类最终裁决的少数事项：

1. **执行模式（已由用户确认）**：Model B 是正式标准的无人值守/可调度执行模式；Model A 是正式支持的用户交互模式，用于需要用户全程参与、提供资料、持续讨论、亲自操作或亲自完成后经 Harness/MCP 提交结果的工作。两者共用同一 Task/Run/权限/审计/Delivery/Review 权威，并保证同一 Task 唯一活动 Run。
2. **外部工具管理范围**：是否确认 V1 先管理“工具安装/版本/能力/Runner 绑定/授权”，不建立平台自有专业 Agent Role Catalog？
3. **非编码交付**：是否确认架构设计、技术研究、实验、审查和文档作为一等 Task Type，并支持无 Git Commit 的 Delivery？
4. **知识路由**：是否确认成果先经 Platform Intake 路由，Project Cognition 留在 Platform 域，KB 与 Product Cognition 分别由其领域规则治理？

除上述事项外，本稿不重新打开 PA-06 人类授权、PA-07 Task/Run 状态机、KB-PC V1.1 领域自治等已批准决策。


## 附录 A：跨仓库基线核对（2026-12-06）

> 本附录只核对各仓库当前默认分支的 AGENTS.md / README.md 与 AI-PM 当前代码。它不是独立安全审查，也不代表跨仓执行 E2E 已通过。

### A.1 仓库现状

| 仓库 | 当前文档明确的职责/状态 | 对统一架构的影响 |
|---|---|---|
| `ai-pm` | Platform 维护业务 Task/Run；Worker 经 `SemExecutionPort` / SEM SDK adapter 做 dispatch/sync/release；内嵌 `pm-mcp` 提供业务工具 | Platform→SEM 适配已有代码接线，但不能据此宣称 SEM→Runner 生产闭环已验收 |
| `smark-sem` | README 明确“Architecture migration in progress. No production SEM implementation is declared complete”；WSS 持久连接与 Runner 调度派发列为 SEM 2.0 Roadmap；SEM 不提供业务上下文 | SEM 是目标执行基础设施控制面；目前生产执行闭环尚未完成。AI-PM 代码中的 SEM adapter ≠ SEM 端到端已交付 |
| `smark-window-runner` | REWRITE-01 的 Desktop Launcher / Process Supervisor 已实现；README 报告 232 测试绿；SEM-INTEGRATION.md 明确没有 WSS client，SEM enrollment/WSS 与 delegated-grant integration 仍受契约门控 | Windows 本机进程监督已实现，但没有 SEM Runner 控制客户端；README 声称已连接 approved WSS 属于文档错误，必须与 SEM 基线统一 |
| `smark-linux-runner` | Linux Process Core 正在开发；CLI-AGENT-EXECUTION.md 是待双方批准的架构提案，README 明确 SEM enrollment/key-rotation 与 dispatch integration 仍受协议/SDK 门控 | Linux 没有 SEM dispatch client；systemd scope/cgroup 为空与重启对账也是生产准入条件 |
| `smark-mcp` | README 明确是 V1.0 架构设计集、proposal for independent review、无实现代码；迁移依赖 AI-PM upstream API 与安全模型 | 当前业务 MCP 的实际代码仍在 ai-pm `crates/pm-mcp`；独立 smark-mcp 是目标产品/迁移项目，不能描述为已替换现有 MCP |

### A.2 必须显式登记的文档/协议张力

1. **Runner WSS 与 SEM 2.0 时间线冲突（AOR-03 已复核为真实实现缺口）**：Windows Runner README 声称连接 approved WSS，但 SEM-INTEGRATION.md 明确没有 WSS client；SEM README 写 WSS 持久连接与 Runner 派发 deferred to SEM 2.0，且 sem-server 当前只装配 Platform execution API + Runner identity API。必须修正 Windows README，并由 SEM/Runner 联合裁决 V1 Runner 通道及实施阶段；在实现前不得宣称 Runner 已接入 SEM。
2. **SEM 生产状态与 AI-PM 接线状态混淆**：AI-PM worker 已有 `SemExecutionPort` 适配器，但 SEM README 明确无生产 SEM 实现声明。需把“Platform SDK/Adapter 接线”“SEM 服务端能力”“Runner 客户端能力”“真实部署 E2E”拆成四个独立验收状态。
3. **独立 smark-mcp 尚未实现**：smark-mcp README 明确无实现代码；当前 `pm-mcp` 仍在 ai-pm。不得把目标网关设计当成已部署网关，也不得在 MCP 仓库未获得上游 API/安全批准前迁移业务逻辑或数据库访问。
4. **委托身份/凭据闭环未完成**：Windows Runner README 明确 delegated Harness grant integration 仍 gated；不能把 Runner 身份、Harness 访问 AI-PM 的业务身份、Run lease/generation、用户个人凭据混为同一凭据。此项需 Platform/SEM/Runner/MCP 联合安全契约和负向测试。
5. **Task Claim 权威路径仍需核验**：ai-pm MCP 现有 Model A claim 工具与 SEM 标准调度模式共存；新架构必须明确 Harness MCP 会话如何绑定到预先授权 Run，而非在标准 SEM 模式再次创建独立 Claim。

### A.3 跨仓责任确认

- AI-PM：业务 Task / Run / Revision / Gate / Delivery / Review / Intake / 知识路由的权威。
- SEM：Computer/Runner 身份、执行基础设施、调度/交付协调及 SEM 私有状态；不拥有业务 Task/Run。
- Windows/Linux Runner：本机 Harness 启动、监督、进程身份、资源遥测和基础设施回执。
- Harness：专业分析、架构设计、技术研究、编码、测试、审查和成果生成。
- 当前 AI-PM `pm-mcp` / 未来独立 `smark-mcp`：业务上下文与成果交互；独立 smark-mcp 迁移前不得重复实现业务规则。

### A.4 更新后的实施准入顺序

1. 先由 SEM + Windows Runner + Linux Runner 对齐当前 V1 通道协议与 WSS 延期口径，产出单一协议权威文档和各仓 README 勘误。
2. 由 AI-PM + SEM 完成 Platform Outbox/SDK/SEM Inbox/回执 API 的契约与真实端到端测试。
3. 由 SEM + Runner 完成注册、身份、执行投递、启动、进程退出证据、取消、失联隔离与恢复的端到端测试。
4. 由 AI-PM + Runner + Harness + MCP 完成委托业务身份、MCP 访问范围、Run/lease/generation 绑定、凭据撤销和负向授权测试。
5. 在上述通路稳定后，再迁移/实现独立 smark-mcp；其服务契约只经 AI-PM 上游 API，不直接访问 Platform/KB/PC 数据库。
6. 最后补齐非编码 Delivery 与 Intake→KB/Project Cognition/Product Cognition 的端到端成果治理。

不得因 AI-PM 与 Windows Runner 单边已实现，就跳过 SEM 服务端、Linux Runner、委托授权或知识治理验收。
 需要修订的术语

“Runner 通过 MCP 获取任务”应改为精确表达：**Runner 经 SEM 获得执行意图并启动外部 Harness；外部 Harness 通过 AI-PM MCP 获取业务 Task 上下文并提交结果。** Runner 的 SEM 控制通道与 Harness 的业务 MCP 通道分离。

## 7. MCP：业务工具面，不是调度与执行 Runtime

MCP 工具应保持工具厂商中立、业务语义稳定、权限最小化。至少覆盖：

- 查询当前 Run/Task 上下文和授权范围；
- 读取 Task Revision、验收条件、依赖和必需知识引用；
- 在授权范围内搜索 KB / Project Cognition / Product Cognition；
- 报告进度、阻塞、需要人类决策；
- 提交结构化结果、证据、附件/文件引用、Git 交付引用；
- 提交知识变更候选，不提供绕过治理的通用知识写接口；
- 查询 Review/Acceptance 结果与修改意见。

MCP 的 claim 工具若保留，必须明确属于 Model A 外部 Client 主动领取路径；在 SEM 标准模式下，Harness 的 MCP 会话绑定既有 Run/lease，不能再另起一条独立领取路径。具体工具名继续遵循现有 `pm_*` 契约，不因旧讨论文档而另建 `task.*` 平行 API。

MCP 成果提交的响应语义应区分“已接收/已登记”“验证通过”“Review 通过”“Task 完成”“知识已发布”，不得把这些状态合并成一个 success。

## 8. Delivery：所有专业任务统一交付，但交付物类型不同

### 8.1 通用 Delivery Envelope

**目标契约（尚未由当前实现完整提供）**：每次提交至少带有 project/task/revision/run 标识、执行者身份、lease/generation、幂等键、summary、完成/未完成范围、evidence、risk、unresolved_questions、deliverable_refs、建议后续动作。当前 D4 `pm_submit_result` 是 Git Commit 专用实现，不是该通用 Envelope。

### 8.2 按交付类型校验

- 编码：Commit/PR、仓库/分支、基线、变更文件、测试结果、构建证据。
- 架构设计：设计文档、方案比较、约束追踪、ADR 草案、待决项；没有 Commit 不代表失败。
- 技术调查：资料来源、版本/日期、证据与推断分离、比较维度、建议与不确定性。
- 实验：原型/代码（如有）、环境、参数、结果数据、复现步骤。
- 测试/审查：测试范围、环境、用例/Findings、严重度、证据、未覆盖部分。
- 文档：文档路径/修订、读者、覆盖范围和引用来源。

现有 `pm_submit_result` / `task_repository_commit` / delivery manifest 是编码交付链的重要实现；`pm_submit_document`、`pm_submit_technical_design`、Discovery Findings/Evidence 和 docproc Artifact 各有独立语义，均不能单独替代通用非 Git Delivery。AOR-06 已核验：当前没有完整的 Task/Run 绑定非 Git 交付路径。应复用现有 file-service / Artifact Service 方向和 Task/Run/Review 权威，补齐通用 Delivery 引用、来源归因与 Manifest/Acceptance 接线；不得直接新增第二套 Task/Run/Delivery 状态机。

## 9. Knowledge Management：按领域归属，不把成果直接写成知识

### 9.1 成果路由目标

| 结果归属 | 适用内容 | 目标领域/权威 |
|---|---|---|
| Attachment / Delivery Artifact | 原始报告、图表、补丁、日志、实验数据、截图、二进制等 | 附件/对象存储及 Delivery 引用；保留来源与哈希 |
| KB | 可跨项目复用的技术资料、操作知识、经验、研究材料及其证据 | KB-Service；遵循 KB revision / proposal / publish 规则 |
| Project Cognition | 当前项目目标、领域模型、架构、约束、项目约定、项目技术事实 | Platform 项目认知域（现有 S01-04 / S01-05 等边界）；不是 PC 正文 |
| Product Cognition | 跨项目的产品定位、产品事实、产品约束、正式产品认知和关系 | 独立 PC-Service；遵循 PC L0-L3、PC Proposal/Conflict/Review/Publish 治理 |
| Requirements / Design / ADR | 正式需求、设计基线、架构决策 | 对应业务域与人类确认/审批边界 |
| Task / Delivery / Review | 执行状态、交付记录、验收和审查结论 | AI-PM Platform |

### 9.2 统一 Intake，不统一知识所有权

外部 Harness 的提交先作为 Delivery / Evidence / Artifact / Intake Candidate。Platform 依据内容类型和来源创建或关联 Intake，路由到目标领域；KB 与 PC 不直接互相调用，遵循 KB-PC V1.1 的“KB 信号 → Platform 路由 → PC 分析”协作方式。Project Cognition 仍属于 Platform 项目知识域，不得误路由为 Product Cognition。

AI-PM 可以提出归档建议、去重、关联和冲突分析；目标领域服务执行自己的领域校验和版本治理。正式需求、重大架构决策、Product Cognition 权威版本以及其他受保护内容，必须经过既有人工确认/审批。Agent 提交成功不自动发布。

### 9.3 来源追踪

每个知识候选至少保留 source Task、Task Revision、Run、外部工具/版本、提交者、时间、原始交付物引用、证据引用、内容哈希、目标领域和审批/发布结果。知识修订必须能回溯到产生它的交付。

## 10. 当前实现映射与审查发现

以下是本次对现有文档与指定代码文件的只读核对结果。PA07-IMP-003 等历史审计有明确 HEAD/迁移范围；其 VERIFIED 不能自动视为 2026-12-06 当前 HEAD 的重新验收结果。

| 领域 | 已有实现/证据 | 当前审查判断 |
|---|---|---|
| Platform 管理分析 | `pm-ai::Orchestrator`、`AnalysisModel`、PolicyEngine、Worker Analysis Job；`ai-pm-worker` 有分析、导入、Outbox、调度等循环 | 这是平台管理分析，不应被命名或扩展成替代编码 Agent；需在代码注释/模块边界持续明确 |
| Agent 身份/Role | `ai.agent_definition`、`core.tenant_agent`、`core.project_member.role` 等 | 现有身份归因/职能值不能直接解释为外部工具注册目录或专业执行 Agent；旧 Project AI Team V2 文档中新增 Role Catalog 的提案不能自动视为已批准架构 |
| Task / Run | `delivery.task`、Task 状态机、Task Revision、Task Dependency、Run、Run Gate Snapshot、Product Acceptance 等 | 核心业务执行模型已有；Task Type 仍为可空 TEXT，无受控 Catalog/Contract Profile；必须保持唯一状态机与单一 Run 授权权威 |
| Dispatch | `run_dispatch::claim_once` / `claim_task_run` / `claim_task_run_as_client` 共用 `claim_core`；`run_context.rs::c16_dual_entry_concurrency_keeps_one_active_run` 覆盖双入口并发；七门资格评估、TaskReady Outbox Handler、SEM Execution Port | 同一 Task 的 Model A / Model B 活动 Run 原子互斥已有测试证据；Model A 用户交互等待/恢复语义仍需验收 |
| SEM | `SemExecutionPort` / `SemSdkAdapter`；Worker 调用 dispatch/sync/release terminal rounds | 与 SEM 作为唯一 Runner dispatch/handoff coordinator 的近期决策方向一致；不能把旧文档中 Runner 直接控制平台执行的描述当成现状 |
| Runner | Windows/Linux Runner 仓库分别负责主机侧生命周期 | 当前审查仅确认 AI-PM 侧 SEM Port 接线；Runner 各仓库当前 HEAD 的真实工具启动能力、工具适配器、MCP 环境注入和退出回执仍需跨仓 Fresh-Clone 复核 |
| MCP | `crates/pm-mcp` 有 task list/context/claim/progress/submit 等工具；`pm_report_interaction` 是 `spawn` / Model B ACP 人工介入流程；Caller/Lease 校验已存在 | Model A 人类全程参与不等同于 Model B ACP `report_interaction`；`pm_submit_result` 是已实现的 Git 专用提交，通用非 Git Delivery 尚未实现 |
| Delivery | `pm_submit_result`、`delivery.task_repository_commit`、`delivery.v_task_delivery_manifest`、任务/项目交付读模型、Review/Acceptance；file-service/RustFS、docproc、Artifact Service 设计 | Git 交付已有实现；非 Git Delivery 与 Task/Run/Review 的业务接线未实现/未证明；通用来源归因仍缺 |
| KB | `knowledge_proposal::submit_proposal`、质量门、红线、confirm/veto、KnowledgeWriteCoordinator、Markdown+Git | 已有受治理的知识提案与写入链；不能用通用 MCP 写接口绕过 |
| Project Cognition | S01-04 技术认知、S01-05 项目基线等 Platform 域能力 | 与 PC-Service 分开；其确定性派生/现有审批规则不能因为引入外部 Agent 而自动改成 LLM 自治写入 |
| Product Cognition | PC-01A/01B 设计、PC-Service V1.1 架构；当前独立服务化 Phase 4-7 未授权，PC 核心实现不等同于已完成 | 只能按既有 PC 设计和治理实施；本审查不授权提前拆服务或更改 PC 领域模型 |

### 10.1 必须统一的文档张力

1. PA-07 Agent Team 文档中的“专业 Agent”必须解释为**外部 Harness 承载的专业工作能力/逻辑角色**，不是平台自有执行 Agent。建议后续增量修订术语，不建立九个固定 Agent。
2. PA-07 Task Execution 与 PA-07 Agent Team 对 Runner 控制链的描述，必须服从近期 SEM 基线：Platform 是 Run/Lease/Generation 权威；SEM 是 Runner dispatch/handoff 唯一协调者；Runner 不通过 Platform MCP Claim/renew/control；Harness 业务 MCP 保留。
3. 旧 `ai-pm-mcp-executor-positioning-v1.md` 是讨论记录，不能覆盖现有 `pm_*` 工具契约或更新的 SEM 控制通道决策。
4. 旧 Project AI Team V2 的 13 Role Catalog、Work Session、Agent Role Version 等提案不能仅因文档存在就新增为正式实体；须与已合并的 AGENTS.md 红线及现有实现重新裁决。
5. Model A 是用户主导的交互模式，Model B 是 SEM 调度的标准执行模式；两者必须明确区分入口、执行事实和暂停语义，同时共用授权与 Run 唯一性，不得发展成独立状态机。

## 11. 需要实施前完成的代码级核验

本审查不是完整 fresh-clone 实施审计。以下项目必须以最新 master HEAD、迁移和真实运行配置重新核对后才能进入代码修改：

| ID | 核验项 | 证据要求 |
|---|---|---|
| AOR-01 | 外部工具注册/安装/版本/能力 | AI-PM、SEM、Windows/Linux Runner 三仓真实模型与配置映射；区分“已安装”“已验证”“可调度” |
| AOR-02 | Model A / Model B 共存 | 双入口 `claim_core` 与 C16 并发测试已有证据；继续核验 Model A 长时交互等待/恢复、暂停期间 lease 语义、模式切换与迟到提交 fencing |
| AOR-03 | SEM 控制面唯一性 | 已发现 SEM WSS/dispatch runtime 未实现、Windows/Linux 未接入、AI-PM 旧 apps/ai-pm-runner 仍可直接 MCP Claim/控制，以及 SEM submit→executor_kind='sem' 落账窗口的潜在 Claim 竞态；需停用旧路径、补唯一派发 fencing 和跨仓 E2E |
| AOR-04 | Harness 启动契约 | 本机 Launcher/Supervisor 已有部分实现；但 Run-bound MCP bootstrap、SEM opaque grant delivery、Runner Credential Broker、AI-PM delegated caller/grant/ticket/token/revocation 均未实现；SEM-D-02 仍为 Proposed。禁止以长期 token 写入 env/argv/workspace 作为绕过 |
| AOR-05 | Task Type 与非编码 Task Contract | Task Type Catalog/Contract Profile、非编码任务输入/输出/证据/验收规则、Model A/B 共用契约及 Run 快照 |
| AOR-06 | Delivery 统一性 | 通用非 Git Delivery Envelope、Artifact Reference、Manifest Hash、来源/作者/参与者归因、幂等提交及现有 Review/Acceptance 接线；复用现有 Task/Run 状态机 |
| AOR-07 | MCP 身份/权限与 Run 绑定 | 26 个工具穷尽权限分类且未知默认拒绝；修复 8 个未映射写工具；按 A* 禁止 MCP 正式确认/否决；建立 Model A/B Run-bound delegated caller/grant、allow-list、generation fencing 与撤销；补全负向集成测试 |
| AOR-08 | 知识路由 | Intake 的目标域、父子任务状态、重试/幂等、KB/PC 事件契约、Project Cognition 与 Product Cognition 不混淆 |
| AOR-09 | Prompt/Skill/Workflow/Tool Profile 版本快照 | Policy Snapshot 已实现；Adapter/Prompt 物化已有基础；完整 Run-bound Execution Bundle 与 Model A/B 统一归因未实现 |
| AOR-10 | 跨仓全链路审计 | 业务/基础设施权威分离、协议版本对齐、旧 Runner 迁移 fencing、双边 E2E 与故障回放 |

## 12. 实施分批建议

### Phase 0 — 架构和代码事实对齐（当前阶段）

- 逐项完成 AOR-01~10。
- 修订 PA-07 Agent Team 与 Runtime 文档，消除“平台自有专业 Agent”的歧义。
- 将 SEM 近期架构决策同步为 PA-07 执行链的上位实现约束。
- 复核旧 Project AI Team V2 提案的有效性，标记 Accepted / Superseded / Historical / Needs Decision。
- 形成跨仓接口与所有权矩阵、代码路径矩阵、缺陷/冲突清单。
- 本阶段只做文档与只读代码审查；未经单独批准不改业务代码、DB、迁移和协议。

### Phase 1 — 外部工具管理与统一执行契约

- 定义 Tool Profile / Installation / Capability / Runner Binding 的最小模型（先复用现有 device/runner 结构，不预设新表）。
- 定义 Task Type 与 Delivery Contract 的最小扩展。
- 固化 Model B 标准执行与 Model A 用户交互模式的关系、模式标识、唯一活动 Run 互斥和切换规则。
- 固定 Prompt/Workflow/Skill/Tool Profile 的 Run 快照策略。

### Phase 2 — 非编码交付闭环

- 支持架构设计、技术调查、实验、审查、文档等不产生 Git Commit 的交付。
- 统一附件/报告/证据引用和验收记录。
- 与 Delivery Review / Acceptance 现有流程集成，不新增平行状态机。

### Phase 3 — 知识 Intake 与领域路由闭环

- 将外部 Agent 提交的知识候选/资料/结论映射到 Intake。
- 路由至 KB、Project Cognition、Product Cognition 或 Requirements/Design/ADR。
- 完成来源追踪、冲突检测、人工确认、版本发布与回滚。
- 遵循 KB-PC V1.1，PC Phase 4-7 仍需既定授权。

### Phase 4 — 运行与治理质量验收

- 多 Runner、多外部工具混合执行。
- Run/lease/generation fencing、取消、崩溃恢复、重复提交、迟到回报和权限撤销测试。
- 完成从任务创建到知识发布的端到端审计回放。

## 13. 明确不做

- 不创建 9 个固定专业 Agent 作为平台执行服务。
- 不开发自有 Coding Agent、Architecture Agent、Research Agent、QA Agent 或替代 Harness。
- 不在 AI-PM、SEM、Runner 或 MCP 仓库重复实现成熟外部工具的专业执行能力。
- 不将 MCP 作为 Runner 调度/进程控制通道。
- 不让 Runner 成为业务 Task/Run 权威。
- 不为非编码任务强制创建 Git Commit。
- 不让外部 Agent 直接写入正式需求、ADR、KB 或 Product Cognition 权威版本。
- 不把 Project Cognition 与 Product Cognition 混为一域。
- 不因本审查自动创建 DB 表、迁移、API 或新的 Agent Role Catalog。
- 不将历史审计报告中的 VERIFIED 当作最新 HEAD 已重新验收的证据。

## 14. 本审查请求确认的事项

本稿优先统一已明确的架构约束，不擅自改变既有授权。以下仅列需要人类最终裁决的少数事项：

1. **执行模式（已由用户确认）**：Model B 是正式标准的无人值守/可调度执行模式；Model A 是正式支持的用户交互模式，用于需要用户全程参与、提供资料、持续讨论、亲自操作或亲自完成后经 Harness/MCP 提交结果的工作。两者共用同一 Task/Run/权限/审计/Delivery/Review 权威，并保证同一 Task 唯一活动 Run。
2. **外部工具管理范围**：是否确认 V1 先管理“工具安装/版本/能力/Runner 绑定/授权”，不建立平台自有专业 Agent Role Catalog？
3. **非编码交付**：是否确认架构设计、技术研究、实验、审查和文档作为一等 Task Type，并支持无 Git Commit 的 Delivery？
4. **知识路由**：是否确认成果先经 Platform Intake 路由，Project Cognition 留在 Platform 域，KB 与 Product Cognition 分别由其领域规则治理？

除上述事项外，本稿不重新打开 PA-06 人类授权、PA-07 Task/Run 状态机、KB-PC V1.1 领域自治等已批准决策。


## 附录 A：跨仓库基线核对（2026-12-06）

> 本附录只核对各仓库当前默认分支的 AGENTS.md / README.md 与 AI-PM 当前代码。它不是独立安全审查，也不代表跨仓执行 E2E 已通过。

### A.1 仓库现状

| 仓库 | 当前文档明确的职责/状态 | 对统一架构的影响 |
|---|---|---|
| `ai-pm` | Platform 维护业务 Task/Run；Worker 经 `SemExecutionPort` / SEM SDK adapter 做 dispatch/sync/release；内嵌 `pm-mcp` 提供业务工具 | Platform→SEM 适配已有代码接线，但不能据此宣称 SEM→Runner 生产闭环已验收 |
| `smark-sem` | README 明确“Architecture migration in progress. No production SEM implementation is declared complete”；WSS 持久连接与 Runner 调度派发列为 SEM 2.0 Roadmap；SEM 不提供业务上下文 | SEM 是目标执行基础设施控制面；目前生产执行闭环尚未完成。AI-PM 代码中的 SEM adapter ≠ SEM 端到端已交付 |
| `smark-window-runner` | REWRITE-01 的 Desktop Launcher / Process Supervisor 已实现；README 报告 232 测试绿；SEM-INTEGRATION.md 明确没有 WSS client，SEM enrollment/WSS 与 delegated-grant integration 仍受契约门控 | Windows 本机进程监督已实现，但没有 SEM Runner 控制客户端；README 声称已连接 approved WSS 属于文档错误，必须与 SEM 基线统一 |
| `smark-linux-runner` | Linux Process Core 正在开发；CLI-AGENT-EXECUTION.md 是待双方批准的架构提案，README 明确 SEM enrollment/key-rotation 与 dispatch integration 仍受协议/SDK 门控 | Linux 没有 SEM dispatch client；systemd scope/cgroup 为空与重启对账也是生产准入条件 |
| `smark-mcp` | README 明确是 V1.0 架构设计集、proposal for independent review、无实现代码；迁移依赖 AI-PM upstream API 与安全模型 | 当前业务 MCP 的实际代码仍在 ai-pm `crates/pm-mcp`；独立 smark-mcp 是目标产品/迁移项目，不能描述为已替换现有 MCP |

### A.2 必须显式登记的文档/协议张力

1. **Runner WSS 与 SEM 2.0 时间线冲突（AOR-03 已复核为真实实现缺口）**：Windows Runner README 声称连接 approved WSS，但 SEM-INTEGRATION.md 明确没有 WSS client；SEM README 写 WSS 持久连接与 Runner 派发 deferred to SEM 2.0，且 sem-server 当前只装配 Platform execution API + Runner identity API。必须修正 Windows README，并由 SEM/Runner 联合裁决 V1 Runner 通道及实施阶段；在实现前不得宣称 Runner 已接入 SEM。
2. **SEM 生产状态与 AI-PM 接线状态混淆**：AI-PM worker 已有 `SemExecutionPort` 适配器，但 SEM README 明确无生产 SEM 实现声明。需把“Platform SDK/Adapter 接线”“SEM 服务端能力”“Runner 客户端能力”“真实部署 E2E”拆成四个独立验收状态。
3. **独立 smark-mcp 尚未实现**：smark-mcp README 明确无实现代码；当前 `pm-mcp` 仍在 ai-pm。不得把目标网关设计当成已部署网关，也不得在 MCP 仓库未获得上游 API/安全批准前迁移业务逻辑或数据库访问。
4. **委托身份/凭据闭环未完成**：Windows Runner README 明确 delegated Harness grant integration 仍 gated；不能把 Runner 身份、Harness 访问 AI-PM 的业务身份、Run lease/generation、用户个人凭据混为同一凭据。此项需 Platform/SEM/Runner/MCP 联合安全契约和负向测试。
5. **Task Claim 权威路径仍需核验**：ai-pm MCP 现有 Model A claim 工具与 SEM 标准调度模式共存；新架构必须明确 Harness MCP 会话如何绑定到预先授权 Run，而非在标准 SEM 模式再次创建独立 Claim。

### A.3 跨仓责任确认

- AI-PM：业务 Task / Run / Revision / Gate / Delivery / Review / Intake / 知识路由的权威。
- SEM：Computer/Runner 身份、执行基础设施、调度/交付协调及 SEM 私有状态；不拥有业务 Task/Run。
- Windows/Linux Runner：本机 Harness 启动、监督、进程身份、资源遥测和基础设施回执。
- Harness：专业分析、架构设计、技术研究、编码、测试、审查和成果生成。
- 当前 AI-PM `pm-mcp` / 未来独立 `smark-mcp`：业务上下文与成果交互；独立 smark-mcp 迁移前不得重复实现业务规则。

### A.4 更新后的实施准入顺序

1. 先由 SEM + Windows Runner + Linux Runner 对齐当前 V1 通道协议与 WSS 延期口径，产出单一协议权威文档和各仓 README 勘误。
2. 由 AI-PM + SEM 完成 Platform Outbox/SDK/SEM Inbox/回执 API 的契约与真实端到端测试。
3. 由 SEM + Runner 完成注册、身份、执行投递、启动、进程退出证据、取消、失联隔离与恢复的端到端测试。
4. 由 AI-PM + Runner + Harness + MCP 完成委托业务身份、MCP 访问范围、Run/lease/generation 绑定、凭据撤销和负向授权测试。
5. 在上述通路稳定后，再迁移/实现独立 smark-mcp；其服务契约只经 AI-PM 上游 API，不直接访问 Platform/KB/PC 数据库。
6. 最后补齐非编码 Delivery 与 Intake→KB/Project Cognition/Product Cognition 的端到端成果治理。

不得因 AI-PM 与 Windows Runner 单边已实现，就跳过 SEM 服务端、Linux Runner、委托授权或知识治理验收。
