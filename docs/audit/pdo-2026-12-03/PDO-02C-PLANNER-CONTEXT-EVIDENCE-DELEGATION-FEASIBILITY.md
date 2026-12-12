# PDO-02C — Planner Context / Evidence / Delegation 承载可行性核验

| 项目 | 内容 |
|---|---|
| 审计日期 | 2026-12-03 |
| 仓库 | `luqizheng/ai-pm` |
| 基线 | PR #23 base `master`，`38da0846287a50b92034ec4668de40c727469755` |
| 前置 | PDO-02A、PDO-02B |
| 方法 | 核对 Migration、contracts、服务层读写代码和现有事件契约 |
| 未执行 | 未运行测试/迁移；未访问部署环境；未检查线上开关和真实数据 |
| 性质 | 可行性审计与建议，不是实施授权 |

---

## 1. 结论

PDO-02A / 02B 提出的增强可以大部分建立在现有结构上，**当前没有充分理由新增独立 Memory 服务或单独的 Decision 表**。

本次核验确认：

1. **Planner Context Manifest 可以优先存入现有 Task Plan Revision 的 JSONB content。** `plan.task_plan_revision` 已有不可变修订、content_hash、source、instructions 和审批锚定；当前 content 主要为 `tasks[]`。可评估向同一 JSONB 增加可选 `context_manifest`，无需新增列。但必须先做前后端兼容与哈希/审批测试。
2. **LLM 调用级观测已有 `ai.llm_call_record.metadata`。** 适合记录本次调用的检索计划、included/dropped/gaps/degradation、token/预算等诊断信息；不应将它作为 Plan Revision 的唯一证据快照，因为它不是 Plan Revision 的权威组成，也不保证未来查询能按 Plan Revision 稳定回溯。
3. **PC Evidence 不能直接把任意 Project Conversation Message 当作 PC 证据域对象。** PC Domain Registry 当前没有 conversation_message domain。KB Discussion Memory 的 `kb.memory_ref` 则已有 conversation_message / task_interaction evidence 引用路径，但 conversation_message 归属属主私有，不能让项目级 Planner 越权读取其他成员的私有原文。
4. **Delegated 授权范围无法由当前通用模型完整表达。** Conversation Interaction 有 action/status/reason/option_id/answer/decided_by，但不是可独立查询的授权范围对象；Task Plan Revision instructions 是自由文本且修订级，不足以可靠表达授权边界、有效期、撤销和影响范围。
5. **已有关系足以建立部分影响分析。** Requirement↔Design、ADR↔Design/Requirement、Task↔Requirement、Task↔Plan Revision、PC Relationship/Evidence 等关系都存在；但还没有统一从决策证据追踪到受影响 Plan Revision 的服务/事件消费者。
6. **Result 回流有正式交付和 D5 事件基础，但知识建议尚未沉淀为提案。** `pm_submit_result` 的 `knowledge_proposals[]` 当前只记录数量，不持久化具体建议；成功交付会产生 `DeliverySubmitted` outbox 事件供 D5 使用，但没有证据表明它已经触发持续 Planner 重规划。
7. **最小增强路径可在不增加新表的前提下开始。** 先把 RetrievalPort、现有项目记录、正式对象版本和受授权的讨论记忆组合成 Planner Context；将证据清单写入 Plan Revision JSONB；调用观测写入 LLM metadata；结果继续走现有 D4/D5 与正式提案流程。

---

## 2. Context Manifest 的持久化位置

### 2.1 Task Plan Revision

Migration `0011_task_plan_domain.sql` 已定义：

- `plan.task_plan`：计划聚合根，含 source_baseline_id、current_revision_id、状态和行版本。
- `plan.task_plan_revision`：append-only 修订，含 `content JSONB`、`content_hash`、`source`、`instructions`、created_by、审批时间和状态。
- 内容列在提交后冻结，Draft→Draft 可改稿；提交后由触发器保护。
- 批准通过既有 `design.design_approval` kind='task_plan'；批准内容由 target_hash 锚定。
- Task 物化后通过 `delivery.task.plan_revision_id` / `plan_task_key` 追溯。

当前应用层 `build_revision_content(tasks)` 生成 `{ "tasks": tasks }`。因此，最小候选方案是：

```json
{
  "tasks": [],
  "context_manifest": {
    "assembled_at": "...",
    "sources": [],
    "evidence_refs": [],
    "decisions": [],
    "gaps": [],
    "degradations": [],
    "budget": {}
  }
}
```

该形状仅为说明，不是冻结的 API schema。

优势：
- 与 Task Plan Revision 的版本和 content_hash 同一事务/同一审批锚点；
- Plan 被批准后证据清单随批准内容不可变；
- 新 Plan Revision 自然形成新的上下文快照；
- 不需要先加表或迁移。

需要核验：
- 前端是否对 content 使用严格 schema / deny_unknown_fields；
- 计划 diff、编辑、审批、物化是否会丢弃未知顶层字段；
- content_hash 是否覆盖整个 JSONB 规范化内容；
- Revision update 是否保留 context_manifest，还是明确要求重新生成；
- Task 物化是否只读取 tasks[]，且忽略 manifest；
- 计划批准详情和审计是否可以展示/回查证据清单。

### 2.2 LLM 调用观测

`migrations/0004_llm_call_record_metadata.sql` 已为 `ai.llm_call_record` 增加可空 JSONB metadata。它是观测面，当前已有上下文注入裁剪记账用途。

适合记录：
- Retrieval Planner 是否启用、实际 plan source；
- Retrieval intent / domains / channels；
- validation report；
- evidence count、gaps、degradation reasons；
- context sections included / dropped / truncated；
- token 与预算摘要。

不适合单独承担：
- 已批准 Plan Revision 的权威证据快照；
- 后续重新规划必须复现的决策依据；
- 用户授权状态与撤销事实。

原因：调用记录是单次模型调用观测，不等同于 Task Plan Revision 的治理对象。它可以作为补充 trace，Plan Revision JSONB 更适合成为该版计划的 context manifest 权威快照。

## 3. Conversation 原文引用与权限边界

### 3.1 现有可用引用

`kb.memory_ref` 的 Discussion Memory 路径允许：

- subject：Task / Requirement；
- evidence：Conversation Message / Task Interaction / Knowledge Base Source；
- Conversation Message 校验要求会话属于当前项目、当前租户，且 `conversation.principal_id = proposer_principal_id`；
- Task Interaction 校验项目/租户归属。

这使得“经过 L1 人工审核的讨论记忆”可以指向原始消息作为证据，而无需复制原文。

### 3.2 PC Evidence 的边界

`kb_pc_contracts::registry::TargetDomain` 当前没有 `conversation` domain；PC Source/Evidence 使用的 DomainRef 只能使用已登记 domain。不能假设 PC Evidence 可直接存入 `ai.conversation_message` 的四元组引用。

`pc.source` 有 `manual_input` / `external_reference` 等非严格对象探测来源，但这不等于拥有安全、可查询、带属主授权的 Conversation Message 引用协议。

### 3.3 Planner 必须遵守的隐私边界

Project Conversation 原文具有属主私有属性。项目成员 A 在自己的线程中说过的话，不自动成为项目成员 B 的可读记忆。

因此：
- 项目级 Planner 默认只能消费正式项目记录、公开/共享的 PC/KB 知识，以及调用者有权访问的 Conversation；
- 如果某条私有消息需要成为团队共享决策，应经用户确认/知识审核，沉淀为有 evidence 引用的共享 L1 Memory 或正式 Requirement/Design/ADR/PC 对象；
- 不能为提高 Planner 召回率而放宽 Conversation Message 的属主隔离；
- 通过共享 KB L1 Memory 消费时，Planner 读取的是经人工审核的摘要和来源引用；如需查看原文仍需满足原始会话权限。

这意味着 Delegated 决策若仅存在于用户私有对话中，应只授权该用户上下文内的 Planner/Agent 使用，不能自动扩散为项目全局授权。

## 4. Delegated 授权范围的承载能力

当前邻近对象：

- `ai.conversation_interaction`：一次 assistant message 的结构化交互终态，包含 action/status/reason/option_id/answer/decided_by；用于 accept/reject/defer/answer 类交互，不是通用委托授权对象。
- `plan.task_plan_revision.instructions`：修订级自由文本说明，可留存人类要求，但无结构化范围、期限、撤销和主体授权约束。
- `governance.audit_log`：记录动作与 before/after，可作为审计事实，但不适合单独作为实时授权判定接口。
- PC Proposal / Approval：用于正式产品认知变更，不是 Agent 执行委托授权。

因此当前可表达“用户给了某条指令”的来源，但无法可靠回答：
- 委托了哪个决策主体/Agent；
- 允许自主决定的范围和对象；
- 明确禁止修改的边界；
- 授权是否只针对一个 Task / 一个阶段 / 整个项目；
- 授权何时失效；
- 用户如何撤销；
- 授权撤销后哪些未完成 Task / Plan 需要重评。

**建议先不新增授权表。** 在 V1 Planner 第一阶段，可以把 Delegated 作为受控的 Planner 输入：保留用户消息引用、项目/Task 范围、允许动作、禁止动作、有效作用域和人工撤销入口；其具体存储优先复用 Plan Revision content / Task instructions / 审计，但若要求跨 Plan 长期复用、机器可判定到期与撤销，就需要后续单独评估最小持久化扩展。不可把自由文本当作强授权凭据。

## 5. 决策影响分析可复用关系

当前关系基础：

| 起点 | 现有关系 | 可定位对象 |
|---|---|---|
| Requirement | `design.design_requirement` / ADR-Requirement links | Design Revision / ADR |
| Design | `design.design_requirement` / ADR-Design links | Requirement Revision / ADR |
| ADR | `design.adr_design_revision` / `adr_requirement` | 受约束 Design / Requirement |
| Requirement | `delivery.task_requirement` | 关联 Task |
| Task | `delivery.task_dependency` | 下游依赖 Task |
| Task | `delivery.task.plan_revision_id` | 来源 Plan Revision |
| PC Cognition | `pc.relationship` / `pc.evidence` | 其他正式认知对象、来源 |
| KB Memory | `kb.memory_ref` | Task / Requirement subject 与 Conversation / Task Interaction evidence |

这些关系可以支持一个**只读 Impact Analysis 查询**，但当前并未发现统一服务把它们串成“决策 → 受影响需求/设计/任务/计划”的闭环。

建议影响分析先返回候选影响集和证据路径，不自动修改 Task 状态：
1. 找到决策来源所关联的 Requirement / PC / KB 对象；
2. 沿 Design / ADR / Task 关联定位受影响对象；
3. 找到 Task 来源 Plan Revision 和下游依赖；
4. 检查当前状态、Run、交付和验收；
5. 输出影响理由、证据、置信度和待确认项；
6. Planner 创建新的 Plan Revision draft 或变更请求；
7. 人工按既有审批门决定是否采纳。

## 6. Result → Knowledge → Planner Replanning

### 6.1 已有 D4 / D5 路径

`pm_submit_result` 现有正式契约包括：
- integration_status；
- repositories[]（repository_id / base_commit / commit_sha / changed_files / tests）；
- summary；
- knowledge_proposals[]（document_id / change_summary）。

D4 对提交做 lease fencing、仓库全集校验、base commit / commit / HEAD 验证，成功后写入 commit manifest、推进 Task 到 submitted，并同事务写出 `DeliverySubmitted` outbox 事件。

### 6.2 当前知识建议缺口

`delivery::KnowledgeProposalInput` 明确标记“只记数不落提案”；接受/驳回审计只记录 `knowledge_proposal_count`，具体内容不持久化为 PC/KB Proposal。

因此 Agent 结果中的知识建议不能直接成为 Planner 的可靠长期知识。必须由后续 D5 / 人工审核链路将实际建议内容转成 KB/PC 正式提案，不能在 D4 中绕过知识治理。

### 6.3 重规划触发

`DeliverySubmitted` 是已有可靠触发事件，D5 负责审查交付是否满足 Task 完成条件。当前没有证据证明该事件已经被持续 Planner 消费并触发项目级重规划。

建议职责顺序：
- D4：记录真实交付事实；
- D5：验证验收、决定 Task 完成/退回/失败，并形成可供 Planner 消费的结构化结果；
- Knowledge：将可长期复用的结果通过既有 KB/PC 提案治理；
- Planner：读取已验证的 Result + 已批准知识变更 + 受影响的 Plan，生成下一版计划草案；
- Human：批准涉及范围、基线或正式计划变化的门。

不要让 D4 直接写 PC/KB 正式知识，也不要让 Task Agent 的“我已完成”报告直接触发项目目标完成。

## 7. 建议的最小实施顺序（待用户批准）

1. **Context Assembly 只读原型**：复用 Project Records + RetrievalPort + Design/ADR/Requirement 正式版本 + 当前 Plan/Task 状态；不读越权私有 Conversation。
2. **Evidence Manifest 试点**：先将证据引用和检索状态加入 Task Plan Revision content JSONB 的可选字段；LLM 调用诊断写 metadata；不加新表。
3. **Decomposition 接入**：保留 frozen baseline / readiness gate；在 baseline 之外增加按目标检索的相关 PC/KB/Requirement/ADR 证据；明确 authority 和 gaps。
4. **Planner 输出解释**：每个 Task 建议至少说明来源依据、关联决策、验收证据、未解决缺口；未批准证据不可冒充批准要求。
5. **Result 回流**：复用 D4 → D5 事件和 Result；先让 D5 的完成/退回结论成为 Planner 可消费输入，再接持续重规划。
6. **Delegation 单独裁决**：短期限定在明确 Task/Plan 的指令范围；如果跨 Task 长期授权、撤销和到期必须机器判定，再提出最小模型扩展。

## 8. 最终架构判断

| 问题 | 结论 |
|---|---|
| 是否需要独立 Memory 服务？ | **不需要** |
| 是否需要再造 PC/KB？ | **不需要** |
| 是否需要新增通用 Decision 状态机？ | **当前不需要；先复用各域正式治理状态** |
| 是否能把 RetrievalPort 接入 Planner？ | **技术上可行；当前未接入** |
| 是否能不加数据库列保存 Plan 证据快照？ | **可优先评估 Plan Revision JSONB 可选 context_manifest** |
| 是否能把私有会话原文直接共享给 Planner？ | **不可以绕过属主权限；共享前需经治理沉淀** |
| 是否能表达长期 Delegated 授权范围？ | **现有对象不足；短期限定范围指令，长期授权另行评估** |
| 是否已有结果回流触发重规划？ | **D4/D5 交付事件存在；持续 Planner 消费未证实** |

**推荐决策：先批准“复用 PC/KB + RetrievalPort，新增 Planner Context Assembly（应用层）+ Plan Revision JSONB Context Manifest（可选字段）”作为设计方向。Delegation 授权模型和跨域影响传播暂缓，先以现有范围受限指令与只读影响查询验证。**

本报告没有修改运行代码、数据库 Schema、前端或部署配置。

---

## 9. 关键代码与证据索引

- `migrations/0011_task_plan_domain.sql`
- `crates/pm-application/src/task_plan.rs`
- `migrations/0004_llm_call_record_metadata.sql`
- `crates/pm-application/src/ai_context_items.rs`
- `crates/pm-application/src/discussion_memory.rs`
- `crates/pm-application/src/pc/evidence.rs`
- `crates/kb-pc-contracts/src/registry.rs`
- `crates/pm-application/src/reference_targets.rs`
- `crates/pm-application/src/delivery/mod.rs`
- `crates/pm-application/src/run_context.rs`
- `docs/slice-d/ai-pm-slice-d4-delivery-v1.md`
- `docs/slice-d/ai-pm-slice-d5-review-v1.md`

（审计结束）
