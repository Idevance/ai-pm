# PDO-02A — Project Cognition / Knowledge Base / Memory 能力现状审计

| 项目 | 内容 |
|---|---|
| 审计日期 | 2026-12-03 |
| 仓库 | `luqizheng/ai-pm` |
| 基线 | PR #23 base `master`，`38da0846287a50b92034ec4668de40c727469755` |
| 审计方式 | GitHub 源码与既有架构/验收文档静态审计 |
| 未执行 | 未运行测试、迁移或部署；未读取运行环境变量；未验证生产数据和线上开关 |
| 目的 | 为 PDO 持续 Planner 判断现有 PC / KB / 讨论记忆是否可复用，以及其实际上下文覆盖范围 |
| 结论性质 | 现状审计，不构成新增架构批准或实施授权 |

---

## 1. 执行摘要

**结论：应复用现有 Product Cognition（PC）、Knowledge Base（KB）、Discussion Memory、Project Conversation Context 和 Task Run Context。当前没有证据支持另建独立 Memory 子系统。**

但“系统已有记忆能力”不等于“Planner 已获得完整项目理解”。当前能力分散在不同消费场景：

1. Project Conversation 有项目正式记录投影，但默认投影主要是需求、设计、ADR、Task、风险、阻塞、待人工处理和审计元数据；不等于完整注入 PC 正式认知正文、KB L1 记忆或历史讨论。
2. Discovery Interview 有更丰富的六类项目上下文投影，包括 PC cognition、KB digest、approved requirements、tasks 和 interview state；但它是访谈专用上下文，不应假设普通 Project Conversation / Planner 已复用。
3. Task Agent Run Context 有两条知识路径：显式任务知识锚点注入文档章节正文；以及按 Task + 关联 Requirement 检索当前版本 Discussion Memory 摘要。两个注入开关均默认 off。
4. PC/KB Unified Retrieval 已有独立检索服务和 RetrievalPort，具备 PC Entity、PC FTS、KB Section 等通道及统一证据组装；尚未发现它已成为 Project Conversation 或持续 Planner 的统一知识入口。
5. KB L1 Structured Memory 有真人审核、版本不可变和历史状态治理；从资料自动提取记忆草稿仍属未完成/部分兑现能力。
6. 当前检索/注入并未覆盖所有决策记忆语义。尤其需要区分 Confirmed、Delegated、Proposed、Assumed、Open、Rejected 的来源、范围和有效性，不能把普通 KB 记忆状态直接等同于 PDO 决策状态。

**因此下一步应先完成消费路径和语义覆盖的差异分析，再决定是否需要最小增强；不应现在新建表、状态机或记忆模块。**

## 2. 领域边界：PC、KB 与 Platform 原始讨论

现有产品裁决已经明确区分：

| 领域/载体 | 权威职责 | 不应承担的职责 |
|---|---|---|
| Product Cognition（PC） | 正式产品认知对象、关系、版本和治理；例如产品愿景、业务能力、模块、角色、场景、业务规则 | 不取代 Requirements、Design/ADR 或 KB 原始资料管理 |
| Knowledge Base（KB） | 原始资料、文档解析、知识提取、来源追溯、结构化 L1 记忆和 L2 深层资料 | KB 审核通过不自动等于 PC 正式认知确认 |
| Project Cognition（S01-04 技术项目认知） | 技术侧项目认知、技术架构、技术约定、仓库结构和技术演进 | 不与 Product Cognition 合并为同一权威 |
| Project Conversation / Task Interaction | 保存讨论原文；分别属于 Platform 的会话消息与任务交互 | 不应把所有原始消息复制到 KB |
| Requirements / Design / ADR | 各自管理需求、设计修订和架构决策的正式正文/状态 | 不应由 PC 或 KB 另建一套审批权威 |

PC 与 KB 是并列一级能力。KB 负责资料解析和知识提取；经人工审核的 L1 记忆可以成为长期知识；PC 再独立判断是否形成正式产品认知草稿或变更提案。

L1 Shallow Memory 的所有内容变化（新增、修改、删除、合并、语义变化）必须经过人工审核；旧版本保留。L2 Deep Memory 保留原始资料、完整解析内容、历史资料和讨论证据。L1 默认用于日常检索，L2 用于还原历史和核实证据。

## 3. 已实现能力证据

### 3.1 KB Structured Memory / Discussion Memory

代码与验收记录确认：

- `kb.memory`、`kb.memory_revision`、`kb.memory_ref` 已建立。
- L1 记忆支持六类记忆类型；AI/真人均可提出候选，但审核仅允许真人。
- approve / reject / revise 生命周期已实现；版本不可变，CURRENT / SUPERSEDED 历史保留。
- `kb.memory_ref` 使用四元组引用，并区分 subject 与 evidence。
- Discussion 原文不重复存储：Project Conversation 原文留在 `ai.conversation_message`，Task Interaction 原文留在 `delivery.task_interaction`；KB L1 记忆通过 evidence 引用原文。
- Discussion Memory 注入按 Task 检索，仅取 CURRENT 版本，检索主题为 Task 本身及其关联 Requirement（实体级），输出摘要，不输出原始 body。

关键代码：
- `crates/pm-application/src/discussion_memory.rs`
- `crates/pm-application/src/kb_service/retrieval.rs`
- `crates/pm-application/src/run_context.rs`

已知边界：
- `AI_PM_DISCUSSION_MEMORY_INJECTION` 默认 off；拼写错误按 off。
- 开关 off 时不查询，字段不序列化。
- 按 Task 的记忆检索范围仅为 Task + 关联 Requirement；并非全项目任意主题搜索。
- 自动从资料生成 L1 记忆草稿尚未完整实现；现有入口主要是人工/AI 提案 API。
- 统一检索入口与 PageIndex 索引器的完整建设在既有验收记录中明确后置。

### 3.2 Task Knowledge Anchors / Knowledge Sections

已存在 `delivery.task_knowledge_ref`，并有生产写入与回填链路：

- Task 关联 Requirement 时自动生成候选知识锚点；
- Requirement 文档投影完成后回填已关联 Task 的锚点；
- 人工可增删锚点、调整 required、钉定修订版本；
- Run Context 根据锚点读取 published 文档章节正文；
- 钉版优先，否则使用最新 published 修订；Run Context 可记录实际使用的修订版本；
- 内容有预算限制：每篇最多 6 节、总计最多 12 节、每节最多 800 字符。

关键代码：
- `crates/pm-application/src/task_knowledge.rs`
- `crates/pm-application/src/run_context.rs`

边界：
- `AI_PM_KNOWLEDGE_SECTION_INJECTION` 默认 off。
- 这是显式锚点 + 人工确认，不是自由检索。用户此前明确选择该策略，审计不建议擅自改成自由检索。
- 当前注入以锚定文档章节为主，不等同于完整 PC 对象关系图或所有 KB L1 记忆。

### 3.3 PC / KB Unified Retrieval

已发现统一检索服务实现：

- `RetrievalServiceLive` 负责 plan → validate → execute → evidence assembly。
- Planner 不可用时使用确定性 fallback plan；所有路径仍经过同一 Validator 和执行器。
- 已有 PC Entity 通道、PC FTS 通道、KB Section 通道；结果通过 RRF 融合、证据组装和预算裁剪。
- 权限、版本和权威性过滤在通道级完成；检索排序与证据权威性是分离概念。
- 检索输出保留 evidence、来源域、版本/定位信息、关系路径、gaps 和 degradation 信息。

关键代码：
- `crates/pm-application/src/retrieval/service.rs`
- `crates/pm-application/src/retrieval/channels.rs`
- `crates/kb-pc-contracts`（RetrievalPort / RetrievalPlan / EvidenceBundle）

边界：
- 已检查到的通道是 PC Entity、PC FTS、KB Section；不能据此推断任意 KB L1 memory、Project Conversation 原文和所有历史版本都已纳入统一检索。
- 当前服务的存在不证明 Project Conversation 或持续 Planner 已经调用它。
- 历史版本按既有设计采取版本钉定直读与现场解析策略，不是普通当前检索结果的自动展开。
- 既有任务书把统一检索能力、PageIndex 索引器等部分能力列为后续工作；需以实际代码/验收状态逐项核实，不能将设计目标等同于已交付。

### 3.4 Project Conversation 上下文

当前 `crates/pm-ai/src/chat_context.rs` 已不再是旧版仅有项目画像 + 仓库事实的两节形态。当前实现有：

- S1 项目画像（`core.project`）；
- S2 项目正式记录（`project_records::build_project_records_body`）；
- S3 仓库事实（按线程锚点定位仓库，服务端实时读取）；
- 用户手工附加的对象上下文条目（Requirement / Design / ADR / Knowledge / Document / Task），由 `ai.conversation_context_item` 管理。

项目正式记录投影包括：
- 当前需求（区分 approved 与草案/待确认）；
- 设计修订状态；
- ADR 状态及阻塞标记；
- Task 状态计数与最近 Task；
- 风险、阻塞；
- 待人工处理计数；
- 最近审计事件。

投影每轮实时查询，具有预算控制、整行裁剪、空域显式标记、租户/项目过滤；其职责是让 AI 看到项目正式记录的状态和定位信息，不是把所有正文全文灌入对话。

关键代码：
- `crates/pm-ai/src/chat_context.rs`
- `crates/pm-ai/src/project_records.rs`
- `crates/pm-application/src/ai_context_items.rs`

重要限制：
- 已检查到的默认 Project Conversation 三节投影不包含 PC cognition 全量对象/关系正文，也不包含 KB L1 记忆摘要。
- 对象级上下文仍有显式附加机制；不能假定所有对象自动进入对话。
- 目前未发现 Project Conversation 每轮直接调用 PC/KB Unified Retrieval 的证据。
- 旧的 R2 设计/缺陷记录描述了此前缺少项目正式记录的问题；当前代码已经实现 project_records 投影，因此不能继续引用旧缺陷描述为当前事实。

### 3.5 Discovery Interview 上下文

`crates/pm-ai/src/discovery_context.rs` 定义了访谈专用的 11 节上下文，其中动态项目内容包括：

- Project Profile；
- Product Cognition（PC 对象与修订）；
- Knowledge Digest（KB 文档与修订）；
- Requirements（active + approved revision）；
- Tasks；
- 当前 Interview Findings / 已答问答 / deferred 状态。

该上下文有独立的 36,000 字符预算、分节裁剪和来源引用约束。它证明系统已有可复用的分节上下文投影模式，但其注入目标是 Discovery Interview。不能据此认定 Project Conversation 或持续 Planner 已经使用同一上下文。

## 4. 不同消费场景的当前覆盖矩阵

| 能力/来源 | Project Conversation | Discovery Interview | Task Agent Run Context | Unified Retrieval |
|---|---|---|---|---|
| 项目画像 | 自动投影 | 自动投影 | Project Goal Snapshot / Task context | 非主要通道 |
| PC 正式认知 | 默认记录投影未见完整 PC 对象/关系；可手工附加对象 | 有专门 PC cognition 节 | 未发现通用 PC 自动注入 | PC Entity + PC FTS |
| KB 原始文档/章节 | 未见默认全文注入；可手工附加对象 | 有 KB digest | 显式锚点章节正文 | KB Section |
| KB L1 Structured Memory | 未见默认自动注入 | 未确认是否包含 L1 memory（有 KB document digest） | Discussion Memory 按 Task/Requirement 注入（默认 off） | 当前通道实现未证明包含 L1 memory |
| Requirement / Design / ADR | 正式记录元数据投影；对象正文可手工附加 | Requirements 自动投影 | Requirement 文档锚点；其他对象按 Task 显式关系/契约 | 需按通道/关系计划检索 |
| Task / Risk / Blocker / Pending Human | 正式记录摘要/状态投影 | Task 投影 | 当前 Task / acceptance criteria | 可按关系扩展，非全部状态投影 |
| Project Conversation 原文 | 最近消息作为对话历史；原文本身是 L2 | 仅当前访谈状态/证据 | 只能作为被引用 evidence 的来源，不自动灌入全部原文 | 未证明作为当前检索通道 |
| 决策来源与确认语义 | 项目正式记录有状态元数据；不覆盖所有用户授权/讨论语义 | Findings 有 observed/speculation 等约束 | Memory 引用可追溯原文，但主题检索有限 | Evidence/authority 有基础，PDO 决策语义需映射验证 |

注：矩阵反映本次静态检查到的消费路径；“未发现”不等于断言仓库任何位置绝不存在，后续若扩大审计范围应补充调用图证据。

## 5. PDO Planner 视角的真实缺口

### G1 — 记忆能力存在，但不同消费场景没有统一覆盖（高置信）

PC、KB、Discovery、Project Conversation、Task Run Context 各有不同注入/检索路径。Planner 需要的项目理解可能跨越这些来源，但当前没有证据表明持续 Planner 已有统一的上下文装配策略。

### G2 — Project Conversation 默认上下文偏重项目状态投影，不等于完整产品/技术认知（高置信）

项目正式记录投影对管理状态很有价值，但主要提供编号、标题、状态、版本、计数和审计摘要。PC 正式认知正文/关系、KB L1 记忆、讨论中的细粒度用户决策仍可能需要按主题检索或对象引用。

### G3 — Task Agent 知识注入是有意受控的两条窄路径（高置信）

- Discussion Memory：按 Task + Requirement subject 取 CURRENT L1 摘要；
- Knowledge Sections：Task 显式锚点 + 人工确认 + 钉版/最新 published 章节正文。

这符合防止 Agent 随意读取错误/过期知识的既有裁决。后续增强不得绕过显式锚点政策，也不得把自由检索结果伪装成已批准执行依据。

### G4 — 两个 Task 注入开关默认关闭，部署是否开启未知（高置信）

`AI_PM_DISCUSSION_MEMORY_INJECTION` 与 `AI_PM_KNOWLEDGE_SECTION_INJECTION` 都默认 off。此次审计没有读取部署环境变量，因此不能判断生产/开发环境当前是否开启。若开关未开，Run Context 不会查询/序列化相应字段。

### G5 — PC/KB Unified Retrieval 尚未证明接入 Project Conversation / Planner（中高置信）

统一检索服务已存在，但当前 Project Conversation 使用 project_records 静态投影与显式对象附加路径；Discovery 使用独立六节投影；Task Run Context 使用锚点和 Discussion Memory。尚未发现持续 Planner 消费统一 RetrievalPort 的调用证据。

### G6 — 决策语义与记忆审核状态不是同一维度（高置信）

KB L1 的审核/版本状态回答“这条记忆是否经人工审核、是否 CURRENT”；PDO 所需的 Confirmed / Delegated / Proposed / Assumed / Open / Rejected 回答“某项决策处于什么决策状态、由谁授权、范围是什么”。两者不能简单映射：
- 一条 KB memory 可以已审核，但其内容仍可能只是对某个 Proposed 方案的准确记录；
- 用户在对话中 Delegated 的授权需要记录范围和边界，不等于一条普通 Approved Memory；
- Open / Rejected / Superseded 等语义需要能与来源和后续变更关联。

本次没有发现现有 PC/KB 模型已完整表达 PDO 全部决策状态与授权范围的证据。需先验证是否可由现有 PC decision / proposal / governance / evidence 模型表达，不能立即新增状态机。

### G7 — 缺少完整的“决策影响链”证据（中置信）

PC 已有对象关系、版本、冲突、正式审批和影响分析设计；KB 有来源证据引用；Task/Requirement 有关联。仍需核实 Planner 是否能够从某条用户决策定位到受影响的 Requirement、Design/ADR、Task、Plan Revision，以及后续变更是否触发重评。

### G8 — 当前静态投影有预算与降级语义，Planner 必须能识别缺失（高置信）

Project Conversation / Discovery / Run Context 都存在预算上限、分节裁剪或开关关闭时不输出字段。上下文缺席可能是“无记录”、也可能是“未注入/被裁剪/功能关闭/查询失败”。Planner 不得把未命中或缺席解释为“从未讨论”或“用户没有作出决定”。

## 6. 需要补充验证的项目（本次不预先裁决）

1. **完整调用链**：持续 Project Planner / Requirement Understanding / Plan Decomposition 是否调用 RetrievalPort、PC、KB 或 Discovery Context；当前静态证据不足。
2. **PC 正式认知消费**：PC cognition 对象/关系/版本/冲突如何进入 Planner 的上下文；是否有既有项目认知注入器可复用。
3. **KB L1 分类和主题**：六类 memory type 的精确词表、来源与适用范围，是否支持项目级与 Task 级主题检索。
4. **Decision / Delegation 表达**：现有 `pc.decision`、proposal、approval、evidence、conversation refs 是否能表达用户确认、限定授权、AI 假设、待讨论、拒绝及撤销。
5. **Project Conversation 的来源引用**：正式记录投影是否向模型提供稳定 ID / revision / evidence ref，能否从答案定位回原始记录。
6. **项目隔离与权限**：PC/KB/Conversation/Task 的检索在所有路径是否统一执行 tenant/project/principal 过滤；是否有跨域引用悬空或越权风险。
7. **运行开关与配置**：仅在获准访问部署环境后，核实两个 Task 注入开关及相关 Planner/Conversation 配置；本次不猜测部署值。
8. **测试与验收**：需要补充“不同上下文载体之间的事实一致性、缺失语义、决策状态不混淆、版本更新后下一轮可见、跨项目隔离”等端到端场景。

## 7. 当前建议（仅审计结论，不是实施方案批准）

1. 保留 PC / KB / Project Conversation / Task Interaction / Requirement / Design / ADR 的既有权威边界。
2. 不新增独立 Memory 服务、独立记忆表或第二套 Proposal/Approval 状态机，除非后续差异审计证明现有模型无法表达必要语义。
3. 下一步先做 **PDO-02B：Planner 消费路径与决策语义差异审计**，以真实调用链为主，回答：
   - Planner 当前到底读取哪些 PC / KB / 正式记录？
   - 它能否读取并引用用户原始决策证据？
   - 哪些信息必须人工确认，哪些是限定范围 Delegated？
   - 需求/设计/ADR/Task/Plan Revision 的变更如何回溯到受影响决策？
   - 缺失、过期、冲突、预算裁剪、开关关闭如何向 Planner 显式表达？
4. 完成 PDO-02B 后再决定是复用现有检索/注入接口、扩展现有 Decision/Evidence 模型，还是仅调整 Planner 编排。当前不预设新增数据模型。
5. 本次没有读取或修改部署配置，没有运行测试，没有进行数据库迁移，也没有修改 `plan.md`。在 master 未发现 `plan.md` 文件，因此本次不臆造计划文件位置。

---

## 8. 本次主要证据索引

- `docs/product-cognition-knowledge-base/product-cognition-detailed-requirements-v1.1/02-domain-boundaries.md` — PC / KB / Requirements / Design 边界。
- `docs/product-cognition-knowledge-base/product-cognition-detailed-requirements-v1.1/04-cognition-building.md` — L1/L2、来源追溯和人工审核。
- `docs/product-cognition-knowledge-base/product-cognition-detailed-requirements-v1.1/05-formal-governance.md` — PC 决策、冲突、审批和影响分析。
- `docs/acceptance/kp3-kb-minimal-surface-acceptance-record-v1.md` — KB L1、Discussion Memory、检索能力实际交付边界。
- `crates/pm-application/src/discussion_memory.rs` — Discussion Memory 引用校验与 Task 主题检索。
- `crates/pm-application/src/task_knowledge.rs` — Task 知识锚点与章节解析。
- `crates/pm-application/src/run_context.rs` — Run Context 的两个注入开关和字段装配。
- `crates/pm-application/src/retrieval/service.rs` / `retrieval/channels.rs` — PC/KB 统一检索服务与通道。
- `crates/pm-ai/src/chat_context.rs` / `project_records.rs` — Project Conversation 正式记录投影。
- `crates/pm-ai/src/discovery_context.rs` — Discovery Interview 六类上下文投影。
- `docs/architecture/knowledge-services/kp-s05-knowledge-injection-contract-deviations-v1.md` — Task 知识锚点 + 人工确认裁决。
- `docs/architecture/knowledge-services/pc-kb-unified-retrieval-implementation-taskbook-v1.md` — Unified Retrieval 实施范围和后置项。

（审计结束）
