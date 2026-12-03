# PDO-02B — Planner 知识消费路径与决策语义差异审计

| 项目 | 内容 |
|---|---|
| 审计日期 | 2026-12-03 |
| 仓库 | `luqizheng/ai-pm` |
| 基线 | PR #23 base `master`，`38da0846287a50b92034ec4668de40c727469755` |
| 方法 | 静态追踪 REST → application / pm-ai → domain / contracts → 数据表的调用路径；对照既有架构与验收记录 |
| 未执行 | 未运行测试、迁移或部署；未读取环境变量；未检查生产数据；未证明线上开关状态 |
| 前置审计 | PDO-02A：`PDO-02A-PROJECT-KNOWLEDGE-AND-MEMORY-CURRENT-STATE.md` |
| 目的 | 确认持续 Planner 能否消费现有 PC/KB/Conversation/Requirement/Design/ADR/Task 信息，并保留决策来源、授权范围和影响链 |

---

## 1. 执行结论

**当前 AI-PM 有可复用的 PC / KB 记忆与统一检索基础，但现有 Task Plan Decomposition 并未消费这些能力。Planner 的知识消费闭环尚未建立。**

本次调用链核验得到以下结论：

1. **Task Decomposition 是冻结基线驱动的批量拆解器。** `pm_ai::plan_decomposition::decompose` 读取 frozen Implementation Baseline、其绑定的 Design Revision、实施范围、验收标准、现有 Task 列表和人工 instructions；随后调用 `LlmWriteBackModel::decompose_tasks`，产出 Task Plan Revision draft。
2. **Decomposition 没有调用 RetrievalPort。** 在已追踪的拆解入口、payload builder 和模型调用路径中，没有 PC/KB Unified Retrieval 调用，也没有按 Task/Requirement 读取 Discussion Memory 或 Task Knowledge Anchors。
3. **Unified Retrieval 是独立只读 API。** 当前 REST 入口为 `POST /v1/retrieval/query?project_id=...`，由 `apps/pm-api/src/retrieval.rs` 装配 `RetrievalServiceLive`；未发现 Decomposition / Project Conversation / 持续 Planner 调用此 API 或直接注入同一 RetrievalPort。
4. **检索 Planner 默认关闭。** `AI_PM_RETRIEVAL_PLANNER` 未设置时 off，走确定性 PC+KB 检索计划；本次未读取部署环境变量。检索 API 的可用性不等于 Planner 已自动使用它。
5. **Project Conversation 有项目记录投影与显式对象附加，但不是自动全项目认知检索。** 默认注入项目画像、项目正式记录、仓库事实；用户/界面显式附加的对象才作为对象节进入模型上下文。对象上下文不是 PC/KB 全量检索。
6. **Discovery Interview 是当前更完整的项目上下文消费者，但其上下文专用于访谈。** 它有 PC cognition、KB document digest、approved Requirements、Tasks 和 Interview State 六类动态数据，不能据此推断普通 Planner 已复用。
7. **Task Run Context 的知识注入有明确范围且默认关闭。** Discussion Memory 按 Task + 关联 Requirement 检索 CURRENT L1 摘要；Knowledge Sections 依赖人工确认的 Task Knowledge Anchor。对应开关默认 off，运行环境实际值未知。
8. **PC 有正式提案/审批/发布治理，但不等同于通用项目决策记忆。** PC Proposal 有 draft/submitted/approved/rejected/withdrawn/applied/failed 等领域状态，approve/reject 有真人门；但未发现它表达 PDO 的 Delegated / Assumed / Open 等通用决策语义，也不应强行映射。
9. **影响分析和关系追溯有局部基础，不构成端到端 Planner 影响图。** PC Relationship / Evidence / Proposal、Requirement-Design 绑定、Task-Requirement 关联都可复用；尚未发现从某条会话决策贯通到 Requirement、Design/ADR、Task、Plan Revision、执行结果的通用反向影响链。

**建议：先不新增 Memory 子系统或决策表。优先在 PDO Planner 架构中定义一个“Planner Context Assembly / Evidence Contract”，将现有正式记录、PC/KB Retrieval、对话来源证据和执行结果按用途组合；在此之前先完成下一节所列的最小接口核验。**

## 2. 实际调用路径

### 2.1 Task Plan Decomposition

REST 入口：

- `apps/pm-api/src/pm_plans.rs`
- `POST /v1/pm/projects/{project_id}/task-plans/decompose`
- 项目可见性校验后调用 `pm_ai::plan_decomposition::decompose`。

核心调用：

```text
pm_plans::decompose
  → pm_ai::plan_decomposition::decompose
    → load plan (project_id / source_baseline_id / status)
    → decomposition_admission
       → require Implementation Baseline status = frozen
       → re-evaluate design readiness gate
       → load baseline content
    → build_decompose_payload
       → baseline JSON
       → bound Design Revision markdown
       → implementation_scope.included
       → acceptance_criteria
       → existing Task list (up to 100)
       → optional human instructions
    → LlmWriteBackModel::decompose_tasks
    → validate_plan_tasks
    → diff_against_current
    → create_plan_revision (draft)
```

代码证据：

- `crates/pm-ai/src/plan_decomposition.rs`
- `crates/pm-application/src/task_plan.rs`
- `apps/pm-api/src/pm_plans.rs`

当前拆解上下文的特点：

- frozen baseline 是主要准入依据；Ready Gate 在拆解时复判，避免已失效设计继续被使用。
- Design Revision 正文被显式读取并有总字符预算；baseline JSON 另有预算。
- Existing Task 只提供 key/title/status，用于减少重复拆解，不提供完整 Task 历史和讨论。
- 输出为新的 Task Plan Revision draft；AI 无权批准或直接创建正式 Task。
- Revision content 当前主体是 `tasks[]`；计划 Revision 追溯 plan 与 source baseline，但未看到它记录每个 Task 建议分别依据了哪些 PC/KB/Conversation Evidence。
- 重拆 instructions 记录人工意图，但它们不是通用的用户决策记忆对象。

**明确缺口：Decomposition 不会自动了解 baseline 以外的项目知识，也无法仅凭当前 payload 确认讨论中的 Delegated / Assumed / Open 决策。**

### 2.2 PC / KB Unified Retrieval

当前公开入口：

```text
POST /v1/retrieval/query?project_id=<project>
  → apps/pm-api/src/retrieval.rs
  → RetrievalServiceLive::query
    → build_plan (LLM Planner or deterministic fallback)
    → validator::validate
    → execute_channels
    → optional relationship traversal
    → fusion + evidence assembly
    → EvidenceBundle
```

已核实：

- `RetrievalServiceLive` 实现 `RetrievalPort`，由 PC/KB retrieval contracts 定义计划、校验、证据和降级契约。
- 执行计划先经过项目成员、跨域、历史版本、关系白名单、预算、敏感性和 query safety 校验；只有 `ValidatedPlan` 可以进入执行层。
- 当前通道包含 PC Entity、PC FTS、KB Section；关系遍历按计划和关系白名单执行。
- 证据包具有 source domain、source id、revision id、authority status、locator、relationship path、gaps、degradations、budget report 等信息。
- 确定性 fallback 会查询 PC + KB，但这是检索 API 的 fallback，不是 Planner 任务拆解的 fallback。

重要限制：

- `apps/pm-api/src/retrieval.rs` 的 `AI_PM_RETRIEVAL_PLANNER` 默认 off。此开关只控制 Retrieval API 内部的查询计划生成。
- 已检查的 KB 通道是 Section 索引，不等于 `kb.memory_revision` L1 Discussion Memory 的任意主题检索。
- `kb.memory` 的已交付窄读面是按 Task / Requirement Subject 的 CURRENT 记忆检索，不应把它描述成任意项目级 KB 搜索。
- 当前公开 REST 只暴露 query；plan / execute / expand / evidence 是内部端口边界，不是多个公开端点。
- 本次未发现 Decomposition 或 Project Conversation 直接依赖 RetrievalPort 的调用点。

### 2.3 Project Conversation

当前模型回复链：

```text
ConversationReplyWorker
  → load_history (recent user/assistant turns)
  → load_injection_sources (attached + active conversation context items)
  → build_chat_context_with_objects
     → S1 project_profile
     → S2 project_records
     → S3 repository_facts (only when thread anchor resolves)
     → object:<type>:<id> sections (explicitly attached objects)
  → model reply
  → append assistant message + injection metadata
```

默认项目记录节 `crates/pm-ai/src/project_records.rs` 是状态投影，包含：

- Requirement 当前修订状态，区分 approved 与 draft/pending；
- Design 修订状态；
- ADR 状态与 implementation blocker；
- Task 状态计数和最近 Task；
- Risk / Blocker；
- 待人工处理计数；
- 最近审计事件。

它并不默认把全部 PC cognition 正文、PC 关系、KB L1 Memory、完整 Requirement/Design/ADR 正文或历史会话原文注入每一轮。

对象上下文机制 `ai.conversation_context_item` 可以显式附加 Requirement / Design / ADR / Knowledge / Document / Task，注入层服务端重读正文与版本，不信任客户端提供的内容快照。它是**会话级显式上下文**，不是自动的 Planner 全局知识消费。

上下文记账包括 included / dropped sections 和字符数，但需要区分：
- 某对象未附加；
- 对象被裁剪；
- 记录投影查询失败而省略；
- 某域真实没有记录。

以上不是同一个语义。

### 2.4 Discovery Interview

`crates/pm-ai/src/discovery_context.rs` 的专用访谈上下文：

- Project Profile；
- Product Cognition；
- Knowledge Digest；
- approved Requirements；
- Task counts / recent Tasks；
- Interview Findings / Questions / Answers / Deferred。

具有固定 11 节、36,000 字符总预算、分节裁剪顺序和 dropped 标记。其 PC/KB 读取证明项目内已有可复用的只读上下文投影实现。

但当前发现它被 `InterviewContextBuilder` / Discovery 编排消费；没有证据表明 Task Decomposition 或普通 Project Conversation 直接复用这六类动态上下文。

### 2.5 Task Agent Run Context

Run Context 有两种不同知识来源：

1. **Task Knowledge Sections**
   - 来源为 `delivery.task_knowledge_ref` 显式锚点；
   - 锚点由 Task-Requirement 关联、文档投影回填或人工维护；
   - Run Context 读取 published 文档章节正文；
   - 支持 pinned revision 或 latest published revision；
   - 受章节数量和正文预算约束；
   - `AI_PM_KNOWLEDGE_SECTION_INJECTION` 默认 off。

2. **Discussion Memory**
   - 原文仍在 `ai.conversation_message` / `delivery.task_interaction`；
   - KB L1 记忆通过 `kb.memory_ref` evidence 引用原文；
   - 以 Task 本身 + 关联 Requirement 为检索主题；
   - 仅取 CURRENT L1 记忆，注入摘要而非原始正文；
   - `AI_PM_DISCUSSION_MEMORY_INJECTION` 默认 off。

这两个注入是 Agent 执行时的知识来源，不是项目级 Planner 做需求理解和任务拆解时的通用记忆读取接口。

## 3. 决策语义：现有模型能表达什么

PDO 需要区分“内容/记忆是否审核通过”和“用户对某项决策采取了什么立场/授权”。它们是不同维度。

| PDO 决策概念 | 现有相邻能力 | 当前可表达范围 | 差异/注意事项 |
|---|---|---|---|
| Confirmed | Requirement Confirmation、Design Approval、ADR 状态、PC Approval + Publish、KB Memory Review | 对特定领域对象/修订的正式确认 | 各自领域确认，不等于一个跨域统一决策记录；来源可能通过审计/evidence 回查 |
| Delegated | AuditActor、Conversation Message、Task instructions、PC Proposal | 能留下部分发起人/指令/提案来源 | 未发现通用的授权对象，无法完整表达委托范围、期限、可自主决定事项、禁止事项、撤销/过期与授权证据 |
| Proposed | PC Proposal draft/submitted；KB Memory pending review；Requirement/Design draft revision；Plan Revision draft | 各领域都有提案/草稿形态 | 不同域状态机各自独立，不能用一个泛化 Proposed 状态覆盖 |
| Assumed | Discovery speculation / findings；AI 生成的草稿 | 可在访谈 finding 或草稿中作为推测/候选出现 | 未发现可供 Planner 全局读取的通用 Assumed 决策状态及其失效条件 |
| Open | Discovery Question / deferred / NEEDS_USER_INPUT；待审批对象 | 在访谈或特定审批流程中可表达待解决事项 | 不是所有用户决策都有通用 Open 状态、阻塞程度和责任人 |
| Rejected | PC Proposal rejected/withdrawn；Requirement/Design revision rejected；ADR 相关状态 | 领域对象可被拒绝或撤回 | 一般对话中的否决/撤销不保证被自动沉淀为可检索的结构化决策记录 |

PC Proposal 的实际状态机：

```text
draft → submitted → approved → applied
                  ↘ rejected
draft / submitted → withdrawn
submitted / approved → failed (publish CAS failure)
```

其中 approve / reject 需要真人 + A3 权限 + 可信交互上下文；AI 可以起草/提交提案，但不能审批或正式发布。

PC 的正式认知治理具备：
- cognition object / revision / version；
- proposal / proposal_member；
- approval；
- source / evidence；
- relationship / relationship revision；
- conflict / conflict object；
- publish transaction 与审计/outbox。

这些是重要的可复用基础。**但不能把 PC Proposal 的八态直接映射为 PDO 的六类决策语义**：PC Proposal 管的是“正式产品认知变更流程”，PDO Decision Memory 管的是“项目讨论中某项决定、委托或假设的当前有效性和授权范围”。

## 4. 决策影响链：已有局部关系，尚未形成 Planner 闭环

### 4.1 已有的关系与追溯基础

- PC Evidence 可追溯 Source / Document / Conversation / 其他允许的跨域对象（受 DomainRef 类型矩阵约束）。
- PC Proposal 的 source_id、proposal_member 和审批事实可追溯提案输入、拟变更成员与审批锚点。
- PC Relationship 表达 PC 正式认知对象之间的语义关系。
- Requirement ↔ Design Revision 有多对多关联。
- ADR ↔ Design / Requirement 有关联表。
- Task ↔ Requirement 有 `delivery.task_requirement`。
- Task Plan Revision ↔ Materialized Task 有 `plan_revision_id` / `plan_task_key`。
- Task Run / Result / Run Events 保留执行过程、结果与证据。

### 4.2 缺失的跨域链

本次未发现一条通用查询/服务可以从“某条用户决策来源”反向追踪：

```text
Conversation Message / Task Interaction
  → structured decision + scope + status
  → PC / KB / Requirement / Design / ADR references
  → affected Task / Task Dependency
  → Task Plan Revision
  → Task Run / Result / acceptance evidence
  → re-evaluation / next Plan Revision
```

这不意味着每个节点都必须增加新表。现有 evidence / relation / domain refs / requirement-design-task links / plan revision links 可能足以支撑一部分影响图。真正缺少的是跨域关联的统一消费和影响传播规则，以及对用户授权范围的可查询表达。

### 4.3 需要防止的错误

- PC 认知变更不等于所有关联 Task 自动重开；必须先分析影响，再按治理规则生成变更建议。
- KB Memory 被审核不等于其内容成为 Requirement 或 Design 的批准基线。
- Requirement / Design 新修订不能悄悄覆盖已经批准的 Plan Revision；应生成影响分析和新 Plan Revision。
- Task Agent 的实现细节和局部假设不应全部升级为项目决策。
- 已拒绝的方案不能因检索相关性高而重新被当作当前建议；应携带 authority / status。
- 仅因上下文没有命中某个决定，不能推断该决定从未讨论或用户没有授权。

## 5. 当前 Planner 的上下文完整性问题

| 风险 | 代码现实 | Planner 应有的行为 |
|---|---|---|
| Baseline-only context | Decomposition 主要只看 frozen baseline + bound designs | 识别这只是已批准实施依据，不声称是完整项目知识 |
| PC/KB retrieval not wired | Retrieval API 独立存在 | 未调用检索时标记未检索，不把空结果当作不存在 |
| Memory type mismatch | KB Section 与 KB L1 Memory 是不同通道 | 不声称 PC/KB Retrieval 已覆盖 Discussion Memory |
| Disabled injection | Task 知识注入默认 off；部署值未知 | 运行上下文需显式标注未注入/未知，不能当作没有知识 |
| Context budget clipping | Chat / Discovery / Run Context 有预算和裁剪 | 输出 included / dropped / truncated / unavailable 状态 |
| Query degradation | Retrieval Planner 关闭或异常会 fallback | 将 degradation_reason 与 evidence gaps 传递给 Planner |
| Revision drift | Baseline readiness 会复判，但不等于所有关联对象都自动影响分析 | 决策/需求/设计更新后重新评估相关 Plan |
| User ownership | Conversation 原文有属主隔离 | 不可为了跨会话记忆而绕过会话属主与授权边界 |

## 6. 推荐的最小增强方向（尚待批准）

本次审计**不建议新增独立 Memory 服务、Decision 表或第二套审批状态机**。

优先方案：

### 6.1 建立 Planner Context Assembly（应用层编排能力）

作为 Planner 的一个应用层上下文装配器，按场景读取现有来源，而不是把所有知识一股脑注入：

- Project Profile / Project Records：提供管理状态和正式记录索引；
- PC/KB RetrievalPort：按当前需求/阶段目标检索相关正式认知、知识文档和关系证据；
- Requirements / Design / ADR：通过现有权威对象和 revision 引用获取已批准正文；
- Conversation / Discussion Memory：仅消费具有正确属主、项目范围和 evidence 权限的结构化记忆或引用；
- Task / Run / Result：用于避免重复工作、识别依赖和分析真实执行结果。

该装配器应复用现有 contracts 与应用服务，避免直接跨域 SQL 越权访问其他服务内部表。

### 6.2 为 Planner 定义统一 Evidence / Context Envelope

至少应能表达：

- 来源类型、对象 ID、revision/version；
- authority / lifecycle / review status；
- evidence reference / locator；
- scope（project / product / requirement / design / task）；
- 是否当前、历史、草稿、推测；
- 检索通道与检索计划来源；
- 是否降级、预算裁剪、节缺失、查询失败；
- 该来源支持哪项 Planner 判断或 Task。

此结构首先应作为应用层内存对象/现有 RetrievalEvidence 的组合映射，不预设数据库持久化。

### 6.3 Decision Semantics 先复用现有来源，不立刻新增模型

短期内：
- Requirement/Design/ADR/PC/KB 的正式批准仍使用各自现有领域状态；
- 用户在对话中作出的关键决策，应通过现有 Conversation Message + evidence 引用保留来源；
- Delegated 范围暂作为 Planner Context / Plan Revision instructions 的显式授权输入，并保留原始消息引用；需要在后续运行模型审计中确认是否有可持久化的既有字段；
- Assumed / Open / Rejected 必须显式标注，不可混进已批准正文；
- 只有当调用链证明现有对象无法稳定查询、授权或撤销时，才提出扩展现有 PC Proposal / Evidence / Conversation 关联模型的方案。

注意：上述为设计建议，不是对当前代码已具备这些能力的断言。

### 6.4 逐步替换 Baseline-only Decomposition 的使用方式

不要直接删除 frozen baseline gate。更稳妥的渐进路线：

1. 保留 baseline 作为已批准实施依据和治理硬门；
2. 在 Decomposition 前增加只读 Context Assembly；
3. 先将 PC/KB Evidence 用于需求理解、风险识别、候选 Task 解释与引用；
4. 若检索降级/缺失，允许生成受限草案，但必须暴露信息缺口；遇到影响验收/范围的关键缺口则停下来提问；
5. Task Plan Revision draft 记录上下文快照引用或 evidence manifest（先评估现有 metadata / instructions / audit 可否承载，不直接加表）；
6. 人工审批和正式化规则保持不变；
7. 只有在结果回流、影响分析和重新规划链路审计通过后，再做持续事件驱动 Planner。

## 7. 下一步最小核验清单

在形成最终实现方案前，建议再完成一轮 PDO-02C（接口与证据承载可行性核验）：

1. RetrievalEvidence / EvidenceBundle 是否能被 Task Plan Revision 或 Planner context 直接复用，而不丢 source revision / authority / gaps / degradation。
2. 是否已有 `ai.llm_call_record.metadata`、Plan Revision metadata、audit 或其他既有字段可以记录一次 Planner 的 context manifest。
3. PC Evidence 是否允许引用用户本人 Project Conversation Message，并可由 Planner 在授权范围内读取；若 Conversation 属主私有，项目级 Planner 的读取权限如何界定。
4. Delegated 的范围/期限/撤销是否能由现有 Conversation / Plan / governance 结构表达；若不能，再判断最小扩展点。
5. Requirement / Design / ADR / PC Cognition / KB Memory 的变更事件如何定位受影响 Task 和 Plan Revision。
6. Task Result 回流能否触发 PC/KB 知识提案、Requirement/Design 变更评估与 Plan Replanning，而不绕开人工门。
7. 各注入/检索开关的部署值和生产调用情况（需要单独授权后读取部署环境）。

完成 PDO-02C 后，再决定具体实现边界和是否需要扩展持久化模型。

---

## 8. 关键代码与文档索引

### 调用链
- `apps/pm-api/src/pm_plans.rs`
- `crates/pm-ai/src/plan_decomposition.rs`
- `crates/pm-application/src/task_plan.rs`
- `apps/pm-api/src/retrieval.rs`
- `crates/pm-application/src/retrieval/service.rs`
- `crates/pm-application/src/retrieval/validator.rs`
- `crates/pm-application/src/retrieval/channels.rs`

### Conversation / Context
- `crates/pm-ai/src/conversation_reply.rs`
- `crates/pm-ai/src/chat_context.rs`
- `crates/pm-ai/src/project_records.rs`
- `crates/pm-application/src/ai_context_items.rs`
- `crates/pm-ai/src/discovery_context.rs`

### Task Knowledge / Discussion Memory
- `crates/pm-application/src/run_context.rs`
- `crates/pm-application/src/task_knowledge.rs`
- `crates/pm-application/src/discussion_memory.rs`
- `crates/pm-application/src/kb_service/retrieval.rs`

### PC Governance / Cross-domain evidence
- `crates/pm-application/src/pc/proposal.rs`
- `crates/pm-application/src/pc/publish.rs`
- `crates/pm-application/src/pc/evidence.rs`
- `crates/pm-application/src/pc/relationship.rs`
- `docs/architecture/four-domain/object-registry-v1.md`
- `docs/architecture/knowledge-services/pc-kb-retrieval-technical-design-baseline-v1.md`
- `docs/acceptance/kp2-pc01c-acceptance-record-v1.md`
- `docs/acceptance/kp3-kb-minimal-surface-acceptance-record-v1.md`

（审计结束）
