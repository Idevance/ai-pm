# AI-PM Project Development Organization（PDO）开发规划

> 状态：**规划基线 / 待评审**  
> 规划编号：WP-PDO-1.0  
> 决策基线：Q1=Continuous；Q2=Dynamic；Q3=Mixed  
> 范围：AI-PM 产品能力；与 SEM、Artifact Service、LMMS 的职责边界见本文  
> 本文不代表功能已经实现。阶段完成必须以代码、测试和验收证据为准。

## 1. 产品目标

将 AI-PM 从项目管理与 AI 协作工具，发展为能够组织整个项目生命周期的 AI 项目研发组织（Project Development Organization，PDO）。

项目负责人持续通过自然语言与需求分析 AI 讨论。AI-PM 持续维护项目理解、需求、模块规范、设计产物、版本基线和任务依赖图；Planner 动态识别可并行工作，调度具备相应能力的 Agent / Runner，并将必须由人类处理的事项送入统一人工队列。执行结果回写项目知识，经集成、验证和人类验收形成版本交付。

核心结果不是“创建更多 Task”，而是提高**有效并行交付吞吐量**，同时控制返工、冲突、风险和人工负担。

## 2. 已确认架构决策

| ID | 决策 | 规范 |
|---|---|---|
| PDO-Q1 | Continuous | 对话持续进行；需求和知识持续整理；版本节点形成不可歧义的基线快照。 |
| PDO-Q2 | Dynamic | Planner 持续重算任务就绪状态、依赖、优先级和资源分配；变化必须可解释、可审计。 |
| PDO-Q3 | Mixed | AI 在授权范围内自主执行；业务决策、关键基线、风险接受、权限提升及不可逆动作由人类处理。 |

### 2.1 Continuous 的边界

- 对话是持续输入流，不等于每句话都自动成为正式需求。
- AI 可提取候选需求、问题、假设、决策建议和变更影响；必须保留来源和置信/待确认状态。
- 正式需求确认、版本基线批准和项目目标变更遵循人类确认规则。
- 新信息先形成增量变更，再评估对当前版本、模块、设计、Task 和交付物的影响。
- 历史版本快照不可被静默改写；后续变化通过新版本或显式变更记录表达。

### 2.2 Dynamic 的边界

- 动态排程不是任意改写已批准计划。Planner 可在已批准范围、预算、权限和资源策略内重排。
- 影响版本范围、验收标准、关键架构、成本上限或发布日期的变化，必须产生人工决策项。
- 不满足前置条件的 Task 不得仅为提高并发而启动。
- Planner 必须解释“为什么现在执行、为什么等待、为什么重新分配、为什么暂停”。

### 2.3 Mixed 的边界

- AI Agent 的权限采用默认拒绝与权限交集；不能因 Planner 派发而扩大执行 Agent 权限。
- 人工任务与 AI Task 都是正式工作项，具有负责人、输入、截止/优先级、结果和审计记录。
- AI 不得自行批准自己的关键产出、绕过人工硬门槛或把未验证结果标记为验收完成。
- 人类未响应时，非依赖该决策的工作继续；依赖项保持阻塞或在安全边界内执行可逆的准备工作。

## 3. 核心领域对象与关系

必须区分以下对象，不得把需求、模块、设计文件和 Task 混成同一种实体。

1. **Conversation / Evidence**：对话消息、附件、外部来源、观察和证据。
2. **Requirement**：可追踪、可验证的产品需求或非功能需求，包含来源、状态、优先级、验收条件。
3. **Module**：项目功能规范与责任边界，包含职责、接口、约束、依赖、拥有的需求和设计。
4. **Design Artifact / Design Revision**：设计产物及其修订，例如 UI 原型、数据模型、架构决策、流程图、状态图、API 契约、算法说明。产物格式由内容决定（Markdown、Mermaid、SVG、Figma 等），格式本身不是独立的业务实体。
5. **Decision / ADR**：待决问题、决策选项、决策依据、批准者、影响范围和生效版本。
6. **Version Baseline**：一组明确的 Requirement、Module、Design Revision、ADR、范围和验收标准的版本快照。
7. **Task**：可分配、可执行、可验证的工作单元，包含输入、输出、完成条件、执行策略、依赖和资源需求。
8. **Agent Capability / Runner Capability**：执行者能力、工具、模型、权限、运行环境与资源约束。
9. **Execution / Attempt**：Task 的一次或多次执行记录，隔离工作区、日志、产出、成本、状态和终止原因。
10. **Human Work Item**：需要人类回答、评审、批准、提供材料或执行现实世界动作的队列项。
11. **Integration / Verification / Acceptance**：跨 Task 集成、独立质量验证和人类验收记录。

关键关系：
- Requirement ↔ Module：多对多。
- Requirement ↔ Design Artifact：多对多，并通过修订追踪。
- Module ↔ Design Artifact：多对多。
- Task ↔ Requirement / Module / Design Revision / ADR：多对多关联，必须声明关联类型（implements、validates、designs、updates、blocks 等）。
- Task Dependency：有向无环图（DAG）；禁止循环依赖。
- Version Baseline：引用精确修订，不复制或覆盖其权威正文。
- Execution：属于 Task 的尝试；重试不创建语义重复 Task。

### 3.1 Task 最小契约

每个可进入调度器的 Task 至少具有：
- 明确目标与非目标；
- 输入引用及其版本；
- 可检查的交付物；
- 可验证的完成条件 / 验收标准；
- 依赖与阻塞条件；
- 执行类型：AI_AUTONOMOUS、AI_HUMAN_COLLAB、HUMAN_REQUIRED；
- 所需能力、权限、工具和资源预算；
- 允许修改的文件/模块/接口范围；
- 风险级别、失败策略、重试上限；
- 产出回写位置及需要的 Review / Approval 门槛。

缺少必要信息时，Planner 创建 Clarification / Human Work Item 或低风险探索任务，不得生成虚假的 Ready Task。

## 4. 目标运行模型

### 4.1 生命周期闭环

1. **Discuss**：负责人持续对话；AI 识别候选需求、约束、问题和决策。
2. **Understand**：需求分析 Agent 更新项目理解，检查重复、冲突、缺口和来源。
3. **Structure**：形成 Requirement、Module、Design Artifact、ADR 及相互追踪关系。
4. **Baseline**：在版本节点形成候选基线；人类批准后冻结该基线引用。
5. **Decompose**：Planner 将已确认范围及可安全探索的工作拆为 Task DAG。
6. **Schedule**：计算 Ready 集合、优先级、资源和可并行批次。
7. **Execute**：派发到 AI Agent / Runner，或 Human Work Queue。
8. **Review & Integrate**：独立检查产出，解决接口契约和集成冲突。
9. **Verify & Accept**：按 Requirement 验收标准验证；人类进行规定的最终验收。
10. **Learn & Replan**：更新项目状态、知识和后续计划；新需求触发增量影响分析。

版本可以在不同生命周期阶段设立，不强制采用固定的 0.1/0.2/0.3 研发阶段编号。版本号和阶段语义由项目策略定义。示例 0.5 Alpha 是版本基线，不应被硬编码为产品流程。

### 4.2 Planner 与 Scheduler 的职责分离

**Planner Agent（规划者）**
- 理解项目上下文和目标；
- 分解需求、模块和设计工作；
- 生成/修订 Task DAG；
- 识别任务粒度、接口契约和人工决策点；
- 提交计划变更及理由；
- 检查覆盖率：需求是否有设计、实现和验证路径。

**Scheduler（确定性调度服务）**
- 根据依赖、状态、优先级、能力、权限、资源配额和策略计算可运行任务；
- 实施并发上限、租约、去重、抢占/取消策略；
- 保证同一 Task 不被重复领取；
- 记录每次调度决策及原因。

LLM 负责语义判断和提出计划；确定性服务负责状态转换、锁、配额和派发安全。不得把数据库一致性或权限控制交给 Prompt。

### 4.3 动态重排触发器

- 新需求、需求澄清或决策批准；
- Task 完成、失败、取消、超时或人工退回；
- 依赖输入或设计修订变化；
- Agent / Runner 上线、离线或能力变化；
- CPU、RAM、磁盘、并发配额或成本预算变化；
- Review 发现缺陷、接口不兼容或需求覆盖缺口；
- 版本范围、优先级或风险发生批准变更。

每次重排生成 Plan Revision / Scheduling Event，包含触发原因、变更前后差异、受影响 Task、执行影响和是否需要人工批准。

## 5. 并行执行规则

### 5.1 并行判定

任务只有在以下条件满足时才可并行：
- 依赖已满足，或明确标记为允许先行的探索/草案工作；
- 输入基线明确；
- 写入范围不冲突，或通过独立分支/Worktree、资源隔离和接口契约消除冲突；
- 不依赖尚未批准的关键决策；
- 资源和权限可用；
- 失败不会破坏其他任务或权威数据。

优先通过任务拆分与稳定契约提高并行度，不以强行并发为目标。

### 5.2 执行隔离

- 每个编码 Task 使用独立 Git branch / Worktree / 执行目录。
- 禁止多个 Agent 在同一工作目录中并发写入。
- 端口、临时目录、数据库 schema/tenant、测试数据和缓存必须隔离或唯一命名。
- 共享资源通过租约和显式锁管理；锁必须有过期与恢复机制。
- Task 产出先进入独立集成路径，不直接覆盖主分支或权威知识正文。

### 5.3 集成控制

- 每个代码 Task 交付变更集、测试证据和 PR/集成请求。
- API、数据模型等跨模块契约应先形成可审查的 Contract Artifact。
- 集成队列执行冲突检查、静态检查、测试和基线兼容性验证。
- 合并后对受影响的下游分支进行 rebase/重建/重新验证。
- 自动合并仅限明确策略授权且满足保护规则的变更；不可绕过人工硬门槛。

## 6. 人工协作机制

Human Work Queue 统一承接：
- 需求澄清与业务规则确认；
- 版本范围、优先级和验收标准批准；
- 关键架构/安全/数据模型决策；
- 风险接受、预算变更和权限授权；
- 设计评审与最终验收；
- 需要现实世界账号、凭证或环境操作的任务。

每个队列项必须说明：问题、为何需要人类、可选方案、AI 建议、影响范围、阻塞的 Task、可继续的 Task、所需响应和审计记录。

人类等待期间，Scheduler 只暂停依赖该答案的节点；其他独立节点继续执行。若等待会导致计划失效，Planner 提醒并重新评估，而不是无限堆积执行任务。

## 7. 系统边界与组件

| 组件 | 职责 | 不负责 |
|---|---|---|
| Project Conversation | 连续讨论、上下文引用、结果呈现 | 直接成为正式需求权威 |
| Project Intelligence | Requirement / Module / Artifact / ADR / Version 关联与检索 | 运行 Agent 进程 |
| Planner Agent | 语义分析、分解、提出计划变更 | 数据库锁、最终审批、资源强制执行 |
| Scheduling Service | DAG 就绪计算、并发配额、租约、派发与重排事件 | 自行解释业务需求 |
| Agent Runtime | 执行具体 AI 工作 | 扩大自身权限或批准自身结果 |
| SEM | Runner / Workspace 执行生命周期、资源感知和监督 | 业务需求建模和项目计划权威 |
| Artifact Service | 产物存储、版本与输出交付（按现有集成契约） | 决定设计语义或版本基线 |
| Integration & QA | 代码/设计集成、独立 Review、验证 | 替代人类业务验收 |
| Human Work Queue | 人类输入、评审、批准和验收 | AI 自动完成的人类专属决策 |

AI-PM 是项目状态与任务调度的业务权威；SEM 是执行基础设施。两者通过稳定协议和持久化状态交互，不将业务 Planner 塞入 SEM，也不在 AI-PM 重复实现 Runner 进程监督。

## 8. 数据与状态权威

遵循现有 AI-PM 权威模型：
- Markdown + Git：需求、模块规范、设计说明、ADR、版本说明等权威正文。
- PostgreSQL：实体 ID、状态、关系、版本引用、审批、DAG 边、执行租约、调度事件、审计和 Outbox。
- PageIndex / 检索索引：可重建派生数据，不作为权威。
- Agent 输出先作为候选修订或执行产物；按类型经过 Review / Human Approval 后再成为权威版本。
- 跨项目写入必须强制 project/tenant scope；更新必须使用乐观并发控制，禁止丢失更新。
- 状态变更走显式状态机与事务 Outbox；派发使用幂等键、租约和可恢复消费者。

不得因为本规划而默认把 Requirement 正文迁移至新存储，也不得复制现有 Task/Run 状态机形成第二套权威。

## 9. 分阶段实施路线

### Phase 0 — 现状审计与领域模型定稿
目标：确认复用现有能力，避免重复建设。
- 盘点现有 Requirement、Module、Design Revision、ADR、Version、Task、Task Run、Approval、Conversation、Artifact 的模型与 API。
- 绘制现有状态机、授权点、Worker/SEM 派发链路和审计路径。
- 标注可复用、需扩展、缺失、存在数据一致性风险的部分。
- 产出领域对象映射表、缺口清单、架构决策记录和迁移策略。
验收：每个新能力均有现有代码落点或明确新增边界；无重复权威模型。

### Phase 1 — Continuous Project Intelligence
目标：对话能够持续沉淀为结构化项目知识。
- Conversation Evidence → 候选 Requirement / Question / Decision / Change。
- 需求来源、版本、冲突、重复和待确认状态。
- Requirement ↔ Module ↔ Design Artifact ↔ ADR 追踪。
- Design Artifact 类型、修订、评审状态和格式元数据。
- Version Baseline 快照及差异/影响分析。
验收：从一段连续对话可追踪到候选需求、模块、设计和待确认事项；基线可复现且历史不被静默覆盖。

### Phase 2 — Task Graph & Human Work Queue
目标：AI 能生成有质量、可验证的任务图，并正确表达人工依赖。
- Task Contract 与多对象关联。
- DAG 校验、循环检测、依赖类型和 Ready 判定。
- AI_AUTONOMOUS / AI_HUMAN_COLLAB / HUMAN_REQUIRED。
- Human Work Queue、响应回填和阻塞传播。
- 需求覆盖检查：每项需求具备设计/实现/验证路径，允许显式豁免。
验收：复杂需求可生成可审查 Task DAG；人工等待不阻塞无关 Task；缺少契约的 Task 不可派发。

### Phase 3 — Dynamic Planner & Scheduler
目标：形成可解释、可恢复的动态排程。
- Planner 生成 Plan Revision 和重排建议。
- Scheduler 确定性就绪计算、优先级、配额和租约。
- 任务重排、取消、重试、超时、人工阻塞与恢复。
- 资源感知（Runner 能力、CPU/RAM/磁盘、并发和成本配额）。
- 事件驱动 + 定期 reconciliation，处理丢失事件和孤儿执行。
验收：完成/失败/资源变化/需求变化均能触发正确重排；无重复领取、越权派发或孤儿任务；决策可审计。

### Phase 4 — Parallel Execution & Integration
目标：并行执行安全地产生可集成成果。
- 独立 Worktree / Branch / 执行目录。
- Agent 能力注册、路由和执行策略。
- 并发配额、资源隔离、日志与成本观测。
- PR / Artifact 集成队列、契约检查、独立 Review 和 CI。
- 失败隔离、冲突检测、回滚与重新验证。
验收：多个无冲突 Task 可同时执行；共享工作区写冲突被阻止；集成失败不会污染主分支或已批准基线。

### Phase 5 — Version Delivery & Continuous Improvement
目标：从持续对话到可验收版本形成闭环。
- 版本范围与需求覆盖矩阵。
- 版本交付包、已知问题、风险、测试和审计证据。
- 人类最终验收与发布授权。
- 实际吞吐量、等待时间、返工率和集成瓶颈分析。
验收：每个版本可追溯其需求、设计、Task、代码/产物、测试、决策和批准人。

## 10. 非目标与明确不做

- 不以“Agent 数量”作为成功指标。
- 不让 LLM 直接修改数据库状态或绕过服务端授权。
- 不让 Planner 自动批准需求基线、关键 ADR、风险接受或最终验收。
- 不把所有需求讨论强制切成独立会话或固定阶段。
- 不要求每个 Task 都必须由 Agent 执行；人类工作是正式流程的一部分。
- 不在第一阶段就实现复杂的自动扩容、跨组织市场或完全自治发布。
- 不重复实现 SEM 的 Runner/Workspace 监督能力。
- 不因引入 PDO 而废弃现有 Task / Task Run、审批和审计体系。

## 11. 衡量指标

首要指标：
- **Accepted Throughput**：单位时间内通过验证并被接受的 Task / 交付物数量。
- **Lead Time**：Task 从 Ready 到 Accepted 的时间。
- **Parallelism Efficiency**：实际有效并行执行时间 / 可并行窗口时间。
- **Human Wait Isolation**：人类等待期间仍能推进的非依赖工作比例。

质量与安全护栏：
- 首次验收通过率、返工率、集成冲突率；
- 阻塞 Task 平均等待时间；
- 失败重试率、孤儿执行数、重复执行数；
- 越权操作数（目标为 0）；
- 版本需求追踪覆盖率；
- Agent / Runner 资源利用率与单位交付成本。

不得只通过增加并发数来宣称提速；必须同时观察 Accepted Throughput、Lead Time 和返工率。

## 12. 首批可执行工作包

| WP | 工作包 | 主要交付 | 依赖 |
|---|---|---|---|
| PDO-00 | 现有能力盘点 | 领域映射、复用清单、缺口/风险报告 | 无 |
| PDO-01 | 项目知识关系模型 | Requirement/Module/Artifact/ADR/Version 追踪规范 | PDO-00 |
| PDO-02 | Task Contract & DAG | Task 契约、依赖语义、DAG 校验规范 | PDO-00 |
| PDO-03 | Human Work Queue | 人工工作项、审批/响应/恢复流程 | PDO-02 |
| PDO-04 | Planner Agent Contract | 输入上下文、输出计划修订、工具和权限边界 | PDO-01/02 |
| PDO-05 | Dynamic Scheduler | Ready 计算、租约、配额、事件和重排 | PDO-02/03/04 |
| PDO-06 | Parallel Execution Isolation | Worktree、资源隔离、执行生命周期对接 SEM | PDO-05 |
| PDO-07 | Integration & Acceptance | 集成队列、独立验证、版本验收包 | PDO-01/06 |

工作包不是承诺一次性同时启动。PDO-00 完成后，Planner 应根据实际代码依赖再次拆分成小 Task，并最大化安全并行度。

## 13. 第一阶段审计必须回答的问题

1. 现有 Requirement、Module、Design Revision、ADR 和 Version 模型分别在哪里？哪些关系已实现？
2. 当前 Task / Task Run 状态机能否表达 dependency、human-wait、review、retry、cancel 和 plan revision？
3. 当前 Project Conversation 是否能稳定关联来源消息与结构化需求候选？
4. 现有 Approval 能否承载设计批准、版本基线批准和最终验收，还是只覆盖特定流程？
5. 当前 AI Worker、SEM、MCP 和 Runner 的能力/权限/资源元数据如何获得？
6. 多 Agent 执行是否已有 Worktree 隔离、并发租约和幂等派发？缺口在哪里？
7. 当前 Artifact Service 是否能承载 UI、Mermaid、SVG、模型图等设计修订与输出，哪些内容仍应留在 Git Markdown？
8. DEF-01 跨项目写入、DEF-02 AI AutoApply approve、DEF-03 并发 lost update 等既有审计问题是否已修复并有测试证据？

## 14. 规划治理

- 本文是产品/架构规划，不是实现状态报告。
- Phase 的验收结果必须引用 PR、测试、审计或运行证据。
- 任何改变 Q1/Q2/Q3 的提议都必须形成 ADR 并由项目负责人确认。
- 对本文的修改应更新版本、变更记录和受影响工作包。
- 现有四仓内测部署工作继续独立推进；PDO 先做审计与设计，不应无条件阻断当前集成验收。
