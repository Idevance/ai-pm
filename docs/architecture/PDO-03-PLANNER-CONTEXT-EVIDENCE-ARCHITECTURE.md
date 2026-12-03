# PDO-03 — Planner Context & Evidence Architecture

| 项目 | 内容 |
|---|---|
| 日期 | 2026-12-03 |
| 状态 | Draft，待独立评审 |
| 上位设计 | PDO-01 Continuous Planner；PDO-02 Requirement Understanding & Planning Routes |
| 前置审计 | PDO-01A、PDO-02A、PDO-02B、PDO-02C、PDO-02D |
| 性质 | 应用架构设计；不代表运行时代码、数据库 Schema 或 PC-P / PC-J 目标模型已获实施批准 |

---

## 0. 核心决策

PDO-03 采用 **Application-layer Planner Context Assembly**：每次需求理解、计划生成、影响分析或阶段结果回流时，按当前 Product 和规划目标，从 AI-PM 现有正式对象、认知域和知识服务中收集必要上下文，形成带来源和版本的 Evidence Bundle，交给 Planner 使用。

核心原则：

1. 不新增独立 Memory 服务，不重建 PC、ProjC 或 KB。
2. PC-P、PC-J、ProjC、KB、正式项目对象和 Conversation 保持各自语义；统一的是 Planner 消费契约，不是底层领域模型。
3. 同一 Product 下各 Project 的普通项目内容可互相读取；不建设繁复的逐项目成员 ACL 矩阵。
4. 密码、账号凭据、Token、API Key、私钥等敏感值不得进入 Chat、Planner Prompt、Agent Context、普通知识正文或常规日志。
5. 需要敏感配置/凭据操作时，Chat 提供专门敏感页面 URL；用户跳转后由目标页面通过 JWT 判断访问权限。URL 只是入口，不是授权凭据。
6. 每个规划建议都能说明依据、缺口、假设和冲突；未确认的建议不能伪装成正式事实。
7. Plan Revision 的 Context Manifest 优先评估作为现有 plan.task_plan_revision.content JSONB 的可选部分；LLM 调用 metadata 只作诊断。
8. Task Agent 交付先走现有 D4/D5；Planner 消费 D5 验证后的结果，不绕过交付与知识治理。
9. 不新增通用 Decision 状态机或统一 Cognition 表；Confirmed / Delegated / Proposed / Assumed / Open / Rejected 是 Planner 对决策语义的标注，不替代各领域原生治理状态。

## 1. 范围与非目标

### 1.1 本架构负责

- 根据规划意图选择相关上下文来源和检索范围；
- 跨来源归并重复信息、保留冲突和来源身份；
- 将正式事实、用户决策、委托范围、AI 建议、临时假设和未决事项区分开；
- 记录上下文证据引用、版本、检索时间、缺口和裁剪情况；
- 为 Planner 输出 Task Plan Revision 草案和可解释 diff 提供证据；
- 对新需求、决策变更、阶段成果和验证结果进行局部影响分析；
- 将敏感凭据挡在普通对话和规划上下文之外。

### 1.2 不负责

- 不替代 PC-P / PC-J / ProjC / KB 的对象、提案、审批和发布机制；
- 不新建 Memory、Decision、Evidence、Task 或 Agent Session 平行领域实体；
- 不把所有来源全文复制到 Plan Revision；
- 不把每轮 LLM prompt 当作长期知识；
- 不把 Agent 的自报完成视为已验收结果；
- 不在本阶段修改 PC / ProjC schema、RetrievalPort API、数据库迁移或运行时代码；
- 不设计通用、复杂的逐用户逐对象 ACL；
- 不把 URL 当作凭据，也不把 JWT 放入 URL、Chat 或 Manifest。

## 2. Context Assembly 总体流程

```text
规划触发
  ├─ 新需求 / 用户补充
  ├─ 关键决策变化
  ├─ Requirement / Design / ADR / Baseline 变化
  ├─ Task 状态变化 / Agent 阻塞 / 变更请求
  └─ D5 验收结果 / 已批准知识变更
        |
        v
确定 Product + Project + Planning Intent
        |
        v
构造 Context Query
  - 当前目标与工作性质
  - 影响对象 / 模块 / 领域
  - 需要的证据类型
  - 当前阶段与计划版本
        |
        v
读取上下文来源
  - Product / Project 正式对象
  - PC-P / PC-J / ProjC
  - KB / 已审核 Discussion Memory
  - Conversation / 当前用户输入
  - Plan / Task / Run / Delivery / Repository facts
        |
        v
标准化 Evidence Envelope
  - 来源域 / 权威主体 / 版本 / 状态
  - 决策语义 / 来源关系 / 时间
  - 产品范围 / 项目范围
        |
        v
敏感信息排除 + 重复归并 + 冲突识别
        |
        v
相关性排序 + 上下文预算裁剪
        |
        v
Planner Context Bundle
  ├─ Planner Prompt 的本次上下文
  ├─ Context Manifest（计划修订证据快照）
  └─ LLM Call Metadata（诊断）
        |
        v
Planner 生成建议 / 影响分析 / Plan Revision Draft
        |
        v
确定性治理校验 + 既有人工审批
        |
        v
Task 执行 → D4/D5 验证 → 新结果进入下一轮
```

Context Assembly 是应用层编排，不要求各领域服务共享数据库或采用相同存储结构。

## 3. Context Sources：来源目录与职责

| 来源 | 权威/用途 | Planner 读取原则 | 现状口径 |
|---|---|---|---|
| Product Profile / Product Records | 当前 Product 的身份、目标、正式范围和产品级元信息 | 作为 Product 定位与范围上下文 | 按现有对象读取 |
| PC-P | 产品级权威认知：跨项目成立的产品定义、能力、规则和决策 | 保留 Product 权威主体与版本；被 Project 引用不改变其来源身份 | PDO-02D 已核实：当前 PC-P 主体/消费链仍为 DESIGN_ONLY；接入前不得假设 endpoint 已存在 |
| PC-J | 项目级产品认知：项目特有、从 PC-P 派生或项目局部变体 | 保留 project_original / derived / variant 语义及来源版本 | 当前 pc.* 是 project-scoped PC；完整 PC-J provenance 目标仍待 P4-03 裁决/实现 |
| ProjC | 项目技术与实施认知：技术架构、技术约定、仓库结构、技术组件 | 独立于 PC-J；用于实现约束、技术事实与实施状态 | projc.* 已有独立实现；需标记字典和完整性限制 |
| KB L1 / L2 | 已审核知识与可检索内容 | L1 可作为已审核共享记忆；L2 按既有可信度/状态标注，不冒充正式认知 | 复用现有 KB / RetrievalPort |
| Discussion Memory | 对讨论的审核后摘要、来源引用 | 读取已审核的记忆摘要；不将其审核状态等同于 Planner 决策状态 | 现有机制可复用；注入开关部署状态未核验 |
| Project Conversation | 用户目标、澄清、项目级决策和上下文 | 消费当前规划所需的对话内容；有用决策可抽取为结构化候选，但不能把每条消息自动升级为正式认知 | 现有对话和交互对象；跨项目共享按同 Product 普通内容规则处理，敏感值例外 |
| Requirement / Design / ADR | 项目正式需求、设计、架构决策与验收约束 | 以正式版本和治理状态为准；检查相互关系和变更影响 | 现有正式对象 |
| Task Plan / Task / Run / Delivery | 当前计划、执行状态、依赖、过程证据与交付结果 | 用于判断当前阶段、重复工作、阻塞、依赖与下一步 | 现有正式对象 |
| Repository / CI / PR facts | 当前代码与真实工程状态 | 作为实现现状和交付证据，不自动成为产品要求或正式 Cognition | 通过现有仓库事实与结果链读取 |

### 3.1 三个 Cognition 域必须保持分离

- **PC-P** 回答“产品本身正式定义了什么”。
- **PC-J** 回答“当前项目在产品域采用了什么认知、派生或局部规则”。
- **ProjC** 回答“当前项目技术上如何实现、受什么工程约束、代码和架构处于什么状态”。

例子：

- “产品必须支持多租户”是 PC-P 领域的产品规则。
- “本项目因合同约束采用特殊租户业务规则”属于 PC-J 候选。
- “本仓库用 PostgreSQL RLS 和 tenant guard 实现隔离”属于 ProjC。
- “某 Commit 的测试通过”是 Delivery / CI 证据；经治理沉淀后才可能形成 ProjC 认知。

同 Product 下多个 Project 的资料可互相读取，但不得把来源 Project 的 PC-J 自动改写为当前 Project 的 PC-J；应标记原始 Project，并由 Planner 判断是可复用事实、参考案例还是需要派生的新认知。

### 3.2 KB 与 Cognition 不合并

KB 是独立知识来源，不是 PC-P / PC-J / ProjC 的统称。Planner 可以同时读取 KB 与 Cognition，但必须保留各自的治理状态、来源和权威等级。

Discussion Memory 的审核状态与 Confirmed / Delegated / Proposed / Assumed / Open / Rejected 不同维度，不能做机械映射。

## 4. Product 范围与敏感信息边界

### 4.1 同 Product 项目内容共享

- Planner 先解析当前 Project 所属 Product。
- 同一 Product 下的其他 Project 普通内容可以进入检索候选，不因 Project 不同而默认拒绝。
- 共享范围包括普通项目认知、技术实施认知、KB 内容、正式项目对象和可用于规划的项目资料。
- 不引入逐成员、逐对象的复杂 ACL 矩阵。
- 跨 Project 读取时仍保留来源 Project、原始对象引用和版本；不能把来源归属抹掉。
- 其他 Product 的内容不自动混入当前 Planner Context。确需跨 Product 参考时，应由用户明确提出或通过正式产品级引用关系引入。

### 4.2 敏感值禁止进入普通 Chat / Planner Context

密码、账号凭据、Access Token、Refresh Token、API Key、私钥、签名密钥和其他可直接访问系统的秘密值：

- 不应由 Chat 向用户索取或要求用户粘贴；
- 不应回显、复制、摘要化或写入 Planner Prompt、Agent Context、普通 KB / Cognition 正文、Plan Manifest 或常规日志；
- 如果输入中意外出现，应遮蔽/省略，不在后续消息中复述；
- Planner 只保留“需要配置凭据”这一非敏感事实，不保留凭据值。

### 4.3 敏感页面 URL + JWT

- Chat / Planner 可提供敏感设置页面 URL 或导航动作。
- 用户跳转到目标页面后，由目标页面和服务端使用 JWT 判断用户能否访问。
- URL 只负责导航；它本身不授予权限。
- JWT、签名材料、临时授权 token 不放入 URL query、Chat、Manifest 或日志。
- 敏感值只在受保护页面中输入、查看或管理。
- 本架构不重新设计敏感页面的既有鉴权协议，只要求 Planner 不搬运秘密值并正确提供入口。

## 5. Planner Context Query

每次规划不做全量无差别检索。Planner 先形成一个轻量 Query，描述本轮需要回答的问题。

建议内部结构（概念契约，非冻结 API）：

```json
{
  "product_id": "uuid",
  "project_id": "uuid",
  "intent": "understand_requirement | plan | impact_analysis | replan_after_result",
  "goal": "当前要解决的问题",
  "work_nature": ["defect", "explicit_change", "design_discovery"],
  "target_refs": [],
  "domains": ["product_cognition", "project_cognition", "project_technical_cognition", "kb", "requirements", "design", "adr", "tasks"],
  "related_project_scope": "same_product",
  "freshness": "latest_published_plus_pinned_references",
  "budget_profile": "planning_default"
}
```

约束：

- product_id 是跨项目普通资料读取的范围锚点。
- project_id 是本轮规划对象；来源对象可来自同 Product 下其他 Project。
- domains 是检索意图，不代表所有域当前都已有可用 API；未实现的域应报告 gap，不能伪造结果。
- target_refs 优先用于窄范围增量检索；没有目标引用时才根据用户目标发现候选对象。
- 规划触发不等于必须调用 LLM Retrieval Planner；简单、明确的任务可以使用确定性对象读取和有限检索。

## 6. Evidence Envelope：统一消费契约

每个被 Planner 使用的事实/片段应包装为 Evidence Envelope。它是应用层 DTO，不是新数据库实体。

| 字段 | 说明 |
|---|---|
| evidence_id | 本次装配内稳定 ID |
| source_domain | PC-P / PC-J / ProjC / KB / Conversation / Requirement / Design / ADR / Task / Delivery / Repository 等 |
| source_project_ref | 来源 Project；产品级来源可为空 |
| authority_owner_ref | Product 或 Project 等权威主体 |
| object_ref / revision_ref | 稳定对象及版本引用 |
| native_state | 来源领域原生治理状态，不统一改写 |
| decision_semantics | 可选 PDO 标注：Confirmed / Delegated / Proposed / Assumed / Open / Rejected |
| provenance_kind | 例如 PC-J project_original / derived / variant |
| derived_from_ref | 派生来源及版本；没有则为空 |
| evidence_refs | 支撑该信息的来源引用 |
| observed_at / valid_at | 检索时点和事实有效时间（若来源提供） |
| freshness_mode | latest / pinned / snapshot / event |
| relevance_reason | 为什么本轮规划需要它 |
| content_digest | 内容摘要哈希（来源支持时） |
| sensitivity | 普通 / 敏感；敏感项不进入 Planner 正文 |
| conflict_group | 与其他证据冲突时的分组标识 |

Evidence Envelope 不要求所有来源填满所有字段。缺失字段应明确为空/unknown，不能由 LLM 猜造。

## 7. Authority 与 Decision Semantics

### 7.1 原生治理状态优先保留

PC / ProjC / KB / Requirement / Design / ADR 各自有自己的正式状态和确认链。Context Assembly 不能把它们强行转换为单一的通用 Published 状态。

Planner 可在证据层增加一个轻量 PDO decision_semantics 标注：

| 语义 | Planner 使用规则 |
|---|---|
| Confirmed | 用户明确确认或有权角色正式批准；可作为当前决策依据 |
| Delegated | 用户明确委托 AI 在指定范围内决定；必须保留委托范围和来源 |
| Proposed | AI 或参与者提出，尚未确认；只能作为候选 |
| Assumed | 为推进临时采用的假设；必须标注依据、影响和待验证条件 |
| Open | 尚未解决；可能需要提问或作为风险/缺口 |
| Rejected | 已否决；不得无理由重新作为首选方案 |

该标注不是新增状态机，也不能覆盖领域原生状态。例如 PC Proposal 的 Approved 不必然等于用户对所有实现细节 Confirmed；KB Memory 的 Reviewed 也不必然代表产品决策 Confirmed。

### 7.2 Delegated 的短期表达

- 只在明确的 Project Conversation / Task / Plan Revision 范围内消费用户委托。
- 记录委托来源、允许 AI 决定的范围、禁止事项及适用阶段。
- 不把自由文本 instructions 当成跨项目、永久有效的机器授权凭据。
- 超出委托范围、影响批准基线、改变跨 Task 契约或涉及敏感权限时，回到既有治理流程。
- 本阶段不新增通用 Delegation 表；若未来需要跨 Task 长期授权、过期和撤销的机器判定，再单独立项。

## 8. 冲突与影响分析

### 8.1 冲突分类

| 冲突 | Planner 行为 |
|---|---|
| PC-P 与 PC-J 不一致 | 保留产品基线与项目局部变体，检查 PC-J 是否有来源版本/差异说明；不静默覆盖 |
| PC-J 与 ProjC 不一致 | 分别呈现产品域规则与技术实施现状，形成实现偏差/影响候选 |
| Requirement 与 Design 不一致 | 依据正式版本、关联关系和批准状态定位待修复对象 |
| ADR 与当前代码不一致 | 将 ADR 作为批准决策、代码作为当前事实，报告漂移 |
| 多个同 Product Project 经验不同 | 保留各自来源 Project，比较适用条件；不直接复制为当前项目正式认知 |
| 最新发布与 Plan pinned revision 不同 | 按引用模式保留 pinned 版本，并提示存在更新，不自动换版 |
| Agent 自报结果与 D5 验证不一致 | 以 D5 验证结果作为交付状态依据 |

### 8.2 只读 Impact Analysis

优先复用现有关联：

- Requirement ↔ Design；
- ADR ↔ Design / Requirement；
- Task ↔ Requirement；
- Task Dependency；
- Task ↔ Plan Revision；
- PC Relationship / Evidence；
- KB Memory References；
- D4/D5 Delivery / Result events。

建议输出：

- 受影响对象列表；
- 每条影响路径和来源证据；
- 当前对象状态（Draft / Approved / Published / Running / Completed 等原生状态）；
- 影响类型（内容过期、验收失效、实现偏差、依赖变化、知识冲突）；
- 置信度和缺口；
- 建议动作（仅建议，不自动修改）。

先建立应用层只读查询/拼装，不引入新的关系图数据库或 Decision Impact 表。

## 9. Context Selection 与预算

### 9.1 相关性优先级

默认排序建议：

1. 本轮用户明确输入和当前规划目标；
2. 当前 Project 的 Goal、Requirement、Design、ADR、批准基线；
3. 当前 Plan Revision、相关 Task / Run / Delivery 状态；
4. 与目标直接关联的 PC-J / ProjC / KB；
5. 同 Product 下其他 Project 中高度相关的 PC-J / ProjC / KB / 正式对象；
6. PC-P（在其领域模型和读取接口可用后）；
7. 经审核的 Discussion Memory 与必要 Conversation 证据；
8. 低相关、过时或存在冲突的背景材料。

此排序是检索相关性和规划用途排序，不是跨领域的权威优先级。PC-P 作为产品级权威事实，在产品规则问题上仍保持其领域权威；PC-J 在项目局部规则问题上保持其项目权威；ProjC 在技术现状问题上保持其技术事实权威。

### 9.2 裁剪原则

- 先按目标和关系缩小候选，再排序，不先拉取所有项目全文。
- 优先使用摘要、结构化字段和小段证据；需要时再展开原文。
- 合并重复内容，但保留多个来源引用。
- 保留冲突证据，不用“最新一条”简单覆盖。
- 超预算时优先丢弃低相关背景，不能丢掉关键批准决策、验收标准或风险。
- 每次裁剪都记录 included / dropped / truncated 和原因。
- 敏感值在进入模型前排除；不能依赖 prompt 指令让模型自行忽略秘密。

### 9.3 降级行为

| 情况 | 行为 |
|---|---|
| RetrievalPort 不可用 | 退化到直接读取已知正式对象；标记 retrieval unavailable |
| 某 Cognition 域尚无实现/API | 标记 domain unavailable / design-only，不伪造空结果或事实 |
| 同 Product 项目范围无法解析 | 只使用当前 Project 的已知资料，并显式标记 scope resolution gap |
| 来源版本/状态缺失 | 降低证据置信度，不能作为已批准事实 |
| 证据冲突无法消解 | 保留双方，Planner 提出澄清或风险 |
| 上下文预算不足 | 裁剪低相关证据并记录降级 |
| 检测到敏感凭据 | 排除秘密值；必要时只提供敏感页面 URL |

## 10. Context Manifest：Plan Revision 的证据快照

### 10.1 承载位置

优先采用 PDO-02C 建议：评估将可选 context_manifest 放入现有 plan.task_plan_revision.content JSONB：

```json
{
  "tasks": [],
  "context_manifest": {
    "schema_version": 1,
    "assembled_at": "2026-12-03T00:00:00Z",
    "product_ref": "product:...",
    "project_ref": "project:...",
    "planning_intent": "plan",
    "sources": [],
    "evidence_refs": [],
    "decision_refs": [],
    "conflicts": [],
    "gaps": [],
    "degradations": [],
    "selection": {
      "included": [],
      "dropped": [],
      "truncated": []
    },
    "budget": {
      "estimated_tokens": 0,
      "limit": 0
    }
  }
}
```

示例只用于表达概念，不是冻结 API schema。

### 10.2 Manifest 记录什么

- Context Assembly 版本和时间；
- 当前 Product / Project；
- 每个来源域和来源对象引用；
- 对象 revision / version / content digest（可用时）；
- 来源 Project（用于跨项目追溯）；
- 本轮决策引用与状态；
- 冲突、缺口和降级原因；
- included / dropped / truncated 的选择记录；
- 预算统计。

### 10.3 Manifest 不记录什么

- 密码、账号凭据、Token、API Key、私钥或任何敏感值；
- JWT、签名材料或可重放的授权票据；
- 大段对话原文或完整知识正文；
- 没有稳定引用的模型臆测；
- 作为长期授权凭据的 Delegated 自由文本。

Manifest 保存的是证据索引和规划依据快照，不是第二份知识库。需要查看正文时，通过原领域对象引用读取。

### 10.4 兼容性验证门

在任何代码实施前，必须验证：

1. 前后端是否对 Plan Revision content 使用严格 schema / unknown-field rejection；
2. Plan 编辑、diff、审批、批准详情和 Task formalization 是否保留可选 manifest；
3. content_hash 是否覆盖完整规范化 JSON（含 manifest）；
4. Draft Revision 编辑后，manifest 是重建还是明确标记 stale；
5. Task materialization 只读取 tasks[]，不把 manifest 字段误解释为 Task；
6. 既有旧 Revision（无 manifest）仍完全兼容；
7. 审计页面能否回查来源和证据引用。

如果上述验证显示 JSONB 不适合，不应直接加表；先比较现有 revision metadata 或最小兼容扩展方案，并单独评审。

## 11. LLM Call Metadata：仅作运行诊断

复用 ai.llm_call_record.metadata 记录单次上下文装配和模型调用观测：

- Context Assembly version；
- retrieval plan / domains / channels；
- source counts；
- included / dropped / truncated counts；
- gap / degradation reasons；
- estimated / actual token budget；
- latency / retry / failure summary；
- 对应 Plan Revision ID（如果已存在）。

不得把 metadata 当作批准计划的唯一证据，也不得写入秘密值或完整敏感 prompt。Plan Revision Manifest 与 LLM metadata 的关系：

- Manifest：本版计划的权威证据索引，随 Revision 冻结；
- LLM metadata：某次模型调用的诊断记录，可有多次调用，不替代 Manifest。

## 12. Result Feedback：D4 → D5 → Knowledge → Planner

```text
Task Agent
  → pm_submit_result / existing D4 delivery contract
  → DeliverySubmitted
  → D5 independent validation / acceptance
  ├─ rejected / returned / failed
  │    → Planner receives verified failure / gap
  │    → local replanning draft
  └─ accepted / completed
       → verified result + acceptance evidence
       → Knowledge proposal review (if any)
       → approved PC / ProjC / KB changes become new context
       → Impact Analysis
       → next Task Plan Revision draft
       → existing approval / formalization gate
```

规则：

1. D4 记录提交事实，不直接写正式 PC/KB。
2. D5 验证 Task 是否完成、验收证据是否成立；Planner 不消费 Agent 自报的“完成”作为最终状态。
3. Knowledge proposal 内容必须经现有治理链处理；未批准建议仍是 Proposed。
4. Planner 同时读取 D5 验证结果、已批准知识变更、当前 Plan 和受影响对象。
5. 只重规划受影响部分；不影响的 Task 继续。
6. 新计划是 Plan Revision Draft，继续遵循现有审批和 Task Ready 闸门。
7. 阶段 Task Completed 不等于 Stage Completed；Stage Completed 不等于 Project Goal Completed。

## 13. 规划触发与上下文装配策略

| 触发 | Context Assembly 策略 | Planner 动作 |
|---|---|---|
| 新需求 / 新目标 | 目标导向检索 + 正式对象 + Cognition / KB | 判断工作性质、明确度、风险和下一步 |
| 用户补充或确认决策 | 读取相关对话、决策来源和受影响对象 | 更新决策标注并做局部影响分析 |
| Requirement / Design / ADR 修订 | 沿现有关联读取受影响对象 | 生成差异与重规划建议 |
| Task blocked / change request | 读取该 Task、依赖、相关设计和资源摘要 | 处理阻塞或变更，不冻结无关工作 |
| Task D5 completed | 读取结果、验收证据、知识变更和后续 Task | 生成下一阶段 Plan Revision |
| Task failed / returned | 读取失败原因、执行证据、相关依赖 | 决定修复、重试、替代或调整计划 |
| 外部 Project 相关知识更新 | 仅在同 Product 且与当前目标相关时查询 | 提示潜在影响，不自动修改当前 Project |
| 周期性 Planner review | 使用变更游标 / 时间窗口增量读取 | 找出遗漏变化，不重复全量规划 |

不要求每个 Task 进度事件都调用 LLM。确定性事件筛选、状态检查和局部关系查询优先；只有需要语义判断、冲突解释或生成计划时才调用模型。

## 14. 与现有系统的集成边界

| 现有能力 | PDO-03 如何消费 | 不做什么 |
|---|---|---|
| PC / ProjC Proposal / Approval / Publish | 读取原生状态和正式版本；输出建议时走原治理链 | 不合并 schema，不绕过人工确认 |
| KB / RetrievalPort | 读取相关知识片段和来源引用 | 不重建检索引擎 |
| Project Conversation / Discussion Memory | 获取用户意图和审核后的讨论摘要 | 不复制所有 Agent transcript，不泄漏秘密 |
| Task Plan Revision | 保存 Task 草案和可选 Context Manifest | 不建第二套计划版本 |
| Requirement / Design / ADR | 作为正式事实、决策和影响路径 | 不自动更改已批准内容 |
| Task / Run / Task Interaction | 读取执行状态、阻塞和结构化人工介入 | 不新增 TaskExecution / WorkSession |
| D4 / D5 | 消费正式提交和验收结果 | 不绕过交付验证 |
| SEM | 只消费已有执行与资源状态摘要 | 不重建身份、Computer、Runner 注册或生命周期 |

## 15. 实施前验证与分期建议

PDO-03 是架构设计，不直接批准运行时代码。后续建议按以下顺序进入实施任务：

### PDO-03A — Context Source Adapter / Resolver 核验

- 列出当前 PC、ProjC、KB、RetrievalPort、正式对象和 Conversation 的真实读取接口；
- 确认同 Product 项目列表/范围解析的现有服务；
- 对当前不存在的 PC-P / 完整 PC-J endpoint 标记待领域设计，不做假接口；
- 确认敏感凭据在输入、检索、日志和 prompt 组装前的排除位置；
- 核验并调整 Conversation 等现有读取路径，使同 Product 下的 Project 内容（包括项目对话内容）按既定 Product 共享范围可读取；不要保留与该产品决策冲突的成员私有隔离。敏感凭据仍必须在进入 Chat / Planner Context 前排除。

### PDO-03B — Evidence Envelope / Context Bundle 原型

- 建立应用层 DTO 和来源适配器；
- 做来源归并、版本保留、冲突和 gap 输出；
- 实现同 Product 的普通 Project 内容发现；
- 先只读，不写 PC / ProjC / KB。

### PDO-03C — Plan Revision Context Manifest 兼容验证

- 测试 content schema、hash、diff、edit、approval、formalization；
- 验证旧 Revision 兼容；
- 通过后才决定是否将 manifest 写入 JSONB。

### PDO-03D — Planner / Decomposition 接入

- 把 Context Bundle 注入需求理解和现有 Decomposition；
- 保留 frozen baseline 与现有治理门；
- 输出每项建议的证据、决策状态、假设和 gap。

### PDO-03E — D5 Result Feedback / Impact Analysis

- 订阅/消费现有 DeliverySubmitted 与 D5 验证结果；
- 先构建只读影响候选；
- 生成下一版 Plan Revision Draft；
- 验证无关 Task 不被阻塞。

## 16. 验收场景

1. **明确 Bug**：Planner 检索相关 Requirement、Design、Task 和 ProjC；有证据直接生成修复 Task；根因未知则先诊断。
2. **明确需求**：密码规则上下文足够时直接规划实现，不额外创建设计阶段；密码/账号凭据值不会出现在 Prompt 或 Manifest。
3. **复杂 WV 设计**：读取同 Product 下相关 WorldView 项目资料和技术认知，保留来源 Project，先形成设计阶段交付。
4. **跨 Project 复用**：Project A 的普通技术方案可被同 Product 的 Project B 检索引用；Planner 保留来源和适用条件，不自动复制为 B 的正式认知。
5. **PC-P / PC-J / ProjC 冲突**：保留产品规则、项目局部变体和技术现状，输出影响与 gap，不静默合并。
6. **敏感设置**：用户问如何配置 Token 时，Chat 提供敏感设置页面 URL；Token 值不经过 Chat，目标页面通过 JWT 验证访问。
7. **假设与委托**：Planner 区分 Confirmed / Delegated / Proposed / Assumed / Open / Rejected；不会把临时假设升级为已确认事实。
8. **Manifest 可追溯**：Plan Revision 可回查本轮使用的对象版本、来源 Project、缺口、冲突和裁剪情况。
9. **D5 结果回流**：Task Agent 自报完成但 D5 未通过时，Planner 不将其当成已完成阶段；根据验证结果局部重规划。
10. **降级透明**：某认知域当前无 API 时，Planner 明确报告 unavailable / design-only，不伪造检索成功。
11. **同 Product 范围**：Planner 可检索同 Product 下多个 Project 的普通内容，不因成员级 ACL 缺失而无谓拒绝。
12. **不重复造轮子**：没有新增 Memory、Decision、Task、Run、Agent Session 或 Cognition schema。

## 17. 待验证事项与明确不确定性

- PC-P、完整 PC-J 的最终领域设计仍受 P4-03 DR 裁决影响；本设计只定义 Planner 消费时应保留的语义。
- 当前 PC / ProjC / KB 的 API 是否能按 Product 范围发现同 Product 下所有 Project，需 PDO-03A 代码核验；本设计不假设现有 RetrievalPort 已支持。
- 现有 Conversation Message 存在 owner-private 校验，与同 Product 项目内容共享的产品决策可能不一致；实施前应将读取范围调整为 Product 级普通内容共享，而不是继续把成员私有隔离作为 Planner 的默认边界。秘密值仍不共享、不进入上下文。
- Plan Revision JSONB 可选 manifest 尚未通过前后端 schema/hash/approval 兼容测试。
- pm_submit_result.knowledge_proposals[] 的具体提案内容持久化缺口仍在 D4/D5 / Knowledge 工作线上处理。
- 敏感页面的具体路由与 JWT claims 由既有敏感页面/身份系统定义；PDO-03 不发明新协议。

---

**设计结论：** 建立应用层 Planner Context Assembly，以 Evidence Envelope 统一消费 PC-P / PC-J / ProjC / KB / 正式项目对象；普通内容按同 Product 范围共享；敏感凭据只经受 JWT 保护的专门页面处理；Plan Revision 保存可追溯的 Context Manifest；Task 结果经 D5 验证后驱动渐进式重规划。

本文件仅定义架构与后续验证顺序，不改变各领域既有权威和人工治理门，不批准运行代码、数据库迁移或部署变更。


---

## 18. PDO-03A audit outcome (2026-12-03)

The static source-adapter / resolver audit is complete. See:

`docs/audit/pdo-2026-12-03/PDO-03A-PLANNER-CONTEXT-SOURCE-ADAPTER-RESOLVER-AUDIT.md`

The audit confirms the Context Assembly direction, but records the following implementation blockers:

1. Product and Product–Project runtime association are implemented (`core.product`, `core.product_member`, `core.product_project_link`, migrations 0038/0040/0047, Product application/API services). What is missing is a Planner-facing, trusted, read-only one-hop resolver that expands an anchor Project to sibling Projects sharing its active Product Links.
2. Current PC, ProjC and RetrievalPort reads remain Project-scoped; RetrievalPort's V1 validation explicitly denies cross-Project traversal. Existing Product Membership is governance membership, not a per-object content ACL.
3. Conversation Message reads and Discussion Memory references retain principal-owner checks, which must be aligned with the later same-Product ordinary-content sharing decision.
4. A generic secret-exclusion gate for Chat ingress → persistence → model prompt was not demonstrated. Provider-credential-free Discovery Context projections do not satisfy this requirement.
5. Task Plan Revision JSONB is a viable Manifest candidate, and the hash covers the full serialized JSON value, but backend create/update currently rebuilds a tasks-only object and drops unmodeled fields.

Accordingly, the implementation order is refined:

- PDO-03B: Product scope resolver and source read contracts (dependent on implementing/confirming the accepted P4-01/P4-02 Product association model).
- PDO-03C: Conversation read-scope alignment and generic secret exclusion.
- PDO-03D: Evidence Envelope / Context Bundle composition.
- PDO-03E: Plan Revision Manifest write-through compatibility.
- PDO-03F: Planner and verified D5 result integration.

This addendum supersedes the earlier assumption that PDO-03A is merely an adapter inventory. No runtime/schema/migration/deployment change is authorized by this audit.


---

## 19. Product-scoped Planner read resolver (PDO-03B)

### 19.1 Existing model reuse

The Product domain and Product–Project Link runtime already exist:

- `core.product` / `core.product_project_link`: migration `0038_org_model_phase1.sql`;
- `core.product_member`: migration `0040_product_membership.sql`;
- Link withdrawal history (`withdrawn_at / withdrawn_by`): migration `0047_product_link_withdraw.sql`;
- Product and Link application operations: `crates/pm-application/src/product.rs`;
- Product / Link HTTP routes: `apps/pm-api/src/products.rs`.

PDO must not recreate these tables or APIs. `delivery.task_product` remains a distinct Task-to-Product business-benefit association and is not the Project scope source.

### 19.2 Planner read scope

For a trusted Planner context anchored in Project A, the Planner may read ordinary content from Projects that share at least one **direct active Product Link** with A.

- Include A itself.
- Resolve A's active Product Links (`withdrawn_at IS NULL`).
- Include Projects linked to those same Product IDs by active Links.
- Do not traverse through sibling Projects' other Product Links.
- Preserve source Project ID and Link provenance on every Evidence.
- Link withdrawal immediately removes that sibling from the next resolved scope.
- Product Member identity is not a per-object content ACL for this Planner read rule.
- Product lifecycle / Project Closed write gates remain separate from historical ordinary-content reading; Project deleted remains excluded.

This is an application-layer, read-only Planner context capability. It does not by itself redefine every public Project API's user-facing eligibility rules.

### 19.3 Authorization separation

Do not widen `project_visible` / `require_project_visible` blindly: existing handlers use these functions for different operations, including writes. PDO must add an explicitly read-only Planner scope contract and keep operation authorization / state gates unchanged.

P4-PA OPEN-6 remains the formal status for general user-facing Project read eligibility until separately updated. The user-confirmed same-Product ordinary-content rule is applied here to Planner Context Assembly only; this is not permission to grant cross-Project writes or to merge Product Member governance with content ACL.

### 19.4 Implementation task

See `docs/architecture/PDO-03B-PRODUCT-SCOPED-PLANNER-READ-RESOLVER-TASK.md`.

The taskbook requires no new Product schema/migration, a trusted one-hop resolver, PC/KB/ProjC/formal-object/Conversation source adapters, explicit source provenance, no model-controlled scope expansion, and regression tests proving that the scope is read-only and non-transitive.


---

## 20. PDO-03C — Conversation read-scope alignment & generic secret exclusion (implemented 2026-12-03)

Status: implemented on branch `feat/pdo-03c-conversation-secret-gate` (Draft PR, base = `feat/pdo-03b-product-planner-read-scope`), **awaiting independent security review**. Zero migration, zero write-permission change, PDO-03B FIX1–FIX6 code untouched. Implementation report: `docs/audit/pdo-2026-12-03/PDO-03C-IMPLEMENTATION-REPORT.md`.

### 20.1 Generic secret exclusion gate (§4.2 enforcement)

One reusable, deterministic, application-layer service: `pm_application::secret_gate` (pure functions, no IO). Three mutually exclusive outcomes:

- **Reject** (`secret_gate::reject`): user-message ingress with any high-confidence finding is refused before persistence and before any classifier/model call.
- **Redact** (`secret_gate::redact`): egress surfaces replace each matched span with `[REDACTED:<classification>]`, keeping surrounding safe text.
- **Pass-through**: no finding → text unchanged (ordinary UUIDs, business prose and normal code must not false-positive; pure UUIDs and digit-only query cursors are explicitly excluded).

Detection is high-confidence only: PEM private key blocks, JWT/JWE (`eyJ` header+payload), `Bearer` header material, AWS `AKIA/ASIA` access key IDs, GitHub (`ghp_/gho_/ghu_/ghs_/ghr_`, `github_pat_`), Slack (`xox?-`), Google (`AIza`), OpenAI (`T3BlbkFJ` structure / `sk-proj-`), Anthropic (`sk-ant-`), Stripe live keys, explicit `password/secret/api_key/…token` assignments (key whitelist + placeholder/code-reference filter), credential-bearing connection strings (`scheme://user:pass@`), and URL query credential parameters. Findings carry **classification + byte offsets only** — no error, log, REST response, model-call record or prompt may contain matched secret text (structurally enforced by `SecretFinding` never holding content).

Enforcement positions (mandatory, each covered by tests):

1. `conversation_router::send_message` — before `decide`, the intent classifier, and any DB write (rejected sends also create no discovery session);
2. `ai_conversations::append_message` — the low-level persistence entry (user role rejects; assistant/system rows are redacted before insert, so internal callers such as the reply worker cannot bypass);
3. `discovery::message::append_message_in_tx` — the single discovery-message write point (user utterances reject, AI utterances redact);
4. `ai_conversations::load_messages` — every message read (owner and shared paths) is redacted on the way out, **including legacy rows written before the ingress gate existed**; conversation titles are redacted in the same manner;
5. `pm_ai::conversation_reply` history → prompt assembly (`redact_history`挂点 in `build_messages`) — contaminated history never reaches the model;
6. conversation **titles** are gated at `create_conversation` (they leak via views and handoff summaries).

### 20.2 Same-Product conversation sharing (read-only, §4.1)

Ordinary conversation content is now readable across the trusted one-hop Product scope, reusing the PDO-03B resolver (`planner_scope::resolve_planner_project_read_scope`) — anchor always included, one hop over active Product Links only, non-transitive, tenant-bound (three-way tenant checks), deleted projects excluded, Link withdrawal effective on the next read (no cache). Entry authorization uses the FIX1-03/FIX2-01 single-source anchor-membership predicate; non-members get NotFound (existence not leaked).

- `GET /conversations` and `GET /conversations/{id}/messages` now serve the scope (cross-Project, cross-principal); every message view carries `source_project_id` and `author_principal_id` provenance in addition to conversation ID, message ID, role and creation time.
- **Sharing is read-only**: append, send, handoff, handoff-undo, interaction submission and all other conversation mutations remain owner-bound (REST boundary tests pin sibling writes at 404). The generic `require_project_visible` contract is unchanged.

### 20.3 Discussion Memory (evidence references)

`discussion_memory::resolve_refs` for `conversation_message` evidence now grants eligibility by the same trusted one-hop scope instead of proposer-private ownership. Resolved references persist `source_project_id`, `author_principal_id` and the evidence role in `kb.memory_ref.locator` (JSONB — zero migration). Out-of-scope references fail as "not found". This is read eligibility only: resolution writes nothing to KB/PC/ProjC tables and does not auto-publish anything.

### 20.4 Sensitive configuration pages (§4.3 verification result)

Source-verified 2026-12-03:

- Real, guarded page: `/settings/team/ai-providers` (`SettingsTeamAiView`; REST `apps/pm-api/src/team_llm.rs`, per-request Team Owner/Admin guard via `team_llm_guard::guard_team`; provider API keys stored AES-256-GCM encrypted).
- Assistant readiness banner (`AssistantReadinessBanner.vue`) already emits a **plain navigation URL** to that page (`RouterLink`, no query parameters, no tokens) — this matches the "navigation only" rule.
- Gap (recorded, not invented): Git credentials page `/settings/team/credentials` is a navigation placeholder (`proposed: true`), no backing service yet. No credential-management subsystem was built in this task; no URL is fabricated.
- No Chat/Planner path places JWT or secrets into URLs; enforcement of "JWT never enters Chat/prompt/logs" is covered by §20.1 positions 1–6.

### 20.5 Residual risks (honest disclosure)

- Generic entropy/random-string detection is deliberately not implemented (false-positive discipline); low-confidence secrets without recognizable structure can pass ingress and would still be masked only if they match the high-confidence rules on egress.
- Discovery structured artifacts (findings/questions/answers/proposals) and interaction reasons are not yet gated — they are separate write surfaces with their own governance; recommended follow-up to extend the same gate.
- `conversation_message.metadata` is system-generated observation surface and is not secret-scanned; the handoff boundary message embeds the (gated) thread title.
- Caller-identity trust model unchanged from PDO-03B (REST authentication layer remains the trust anchor; internal callers must pass verified principals).
