# PDO-02D — PC-P / PC-J / ProjC Cognition Domains: Planner Consumption Audit

| 项目 | 内容 |
|---|---|
| 审计日期 | 2026-12-03 |
| 仓库 | `luqizheng/ai-pm` |
| 基线 | PR #23 branch `docs/pdo-01-planner-task-agent-boundary`; related architecture evidence read from current `master` |
| 前置 | PDO-02A / 02B / 02C |
| 方法 | 阅读 P4-03 cognition ownership design、P3-D04-01 domain inventory、P4-03 PC/ProjC code evidence、PC/KB service architecture；与现有 Planner / Retrieval / Task Context 审计交叉核对 |
| 未执行 | 未运行测试、迁移或数据库查询；未访问部署环境；未核验运行时 feature flags |
| 性质 | 只读静态审计；不构成领域裁决、实施授权或数据库变更批准 |

---

## 1. 结论摘要

Planner 必须将以下三个认知域作为**独立上下文来源**读取和标注，不能把它们合并成一个笼统的「项目知识」：

1. **PC-P — Product-authoritative Product Cognition**：产品级权威认知，承载跨项目成立的产品真相。
2. **PC-J — Project-level Product Cognition**：项目级产品域认知，承载项目特有认知、从 PC-P 派生的项目认知，以及项目局部差异。
3. **ProjC — Project Cognition / project technical cognition**：项目技术与实施认知，承载技术架构、技术约定、仓库结构和技术组件。

这三个概念的**目标边界**在 P4-03 V1.1 中有明确设计，但其实施状态并不相同：

- PC-P：当前代码中不存在 Product 主体、PC-P 对象族、产品级认知授权和消费引用实现。
- PC-J：作为 P4-03 的领域概念，仍是 PROPOSED 目标态；当前 `pc.*` 仍是 project-scoped Product Cognition 机制，尚不能声称已完整实现 PC-J 的 provenance / derived / variant / consumption boundary。
- ProjC：`projc.*` 已有独立 schema、服务模块、提案/审批/发布/证据/关系机制和项目作用域；但仍有明确的实现约束差异与旧认知通道并存问题。

因此，Planner Context Assembly 应按**领域权威、作用域、版本、来源关系、可见性/授权**保留来源身份。不能因为 PC-P 被某 Project 引用，就把 PC-P 改标成 PC-J；也不能把 PC-J 的产品域派生认知写入 ProjC；更不能把 ProjC 的技术实施事实误认为产品级正式规则。

## 2. 领域边界与 Planner 消费语义

| 认知域 | 权威主体 | 内容范围 | Planner 典型用途 | 不得发生的混淆 |
|---|---|---|---|---|
| PC-P | Product（产品级人工确认门） | 产品定位、愿景、业务域、能力、业务规则、产品决策等跨项目成立的产品真相 | 判断项目目标是否符合产品方向；引用产品级规则/能力；发现跨项目冲突候选 | Project 成员身份不自动授予 PC-P 读取权；引用不产生修改权 |
| PC-J | Project（项目级人工确认门） | 项目特有产品域认知、基于 PC-P 版本派生的认知、项目局部差异/变体 | 理解本项目采用的产品规则、局部约束、项目特有业务流程；解释与 PC-P 的差异 | 不得冒充 PC-P 正式真相；derived/variant 必须保留来源和版本钉扎 |
| ProjC | Project（项目级人工确认门） | 技术架构、技术约定、仓库结构、技术组件及实施认知 | 选择实现方案、识别仓库/模块依赖、理解技术约束、评估实施结果 | 不与 PC-P/PC-J 共用业务权威、对象字典、确认权威或正文权威 |

### 2.1 PC-P 与 PC-J 不是复制关系

P4-03 V1.1 将 PC-P 与 PC-J 设计为不同身份命名空间、不同权威范围：

- PC-P 是产品真相唯一权威。
- PC-J 是项目上下文中的产品域知识权威；它可以是 project_original、derived 或 variant。
- 项目派生对象有自己的身份和内容，不是 PC-P 对象的代理或副本。
- PC-J 的 derived / variant 必须保留指向 PC-P 来源版本的证据；PC-P 新版本不自动覆盖 PC-J。
- 产品级变更反馈必须进入 PC-P 候选提案和产品级人工确认链；项目实施结果不能直接污染 PC-P 正式认知。

这些是 P4-03 的**目标设计建议**，当前不可当作已上线能力。

### 2.2 ProjC 与 PC-J 的边界

ProjC 不是「所有项目知识」的兜底容器。它只承载项目技术与实施认知。PC-J 承载的则是项目上下文中的产品域认知。

典型区分：
- 「产品要求支持多租户」属于 PC-P 候选/正式产品认知。
- 「本项目因客户合同而采用不同的租户隔离策略」若是产品域规则的项目局部差异，目标上属于 PC-J。
- 「本项目采用 PostgreSQL RLS、该仓库的 tenant guard 位于某模块」属于 ProjC。
- 「该模块的代码已实现、某测试通过」首先是实施/交付证据；经项目认知治理后，才可能成为 ProjC 认知，不应自动变成正式认知。

## 3. 当前实现状态：事实与目标态分开

| 能力 | 当前静态证据 | 状态判定 |
|---|---|---|
| PC 当前存储 | `pc.cognition_object/revision/version` 等现有表；对象作用域仅 project_id；18 张表；14 个 active object types | 已实现，但仍是现有项目作用域 PC 实现 |
| PC-J 独立身份与 provenance | P4-03 提出 PC-J；`project_original/derived/variant` 未在代码中找到字段/列 | DESIGN_ONLY |
| PC-P Product 主体 | `core.product`、Product Rust 模型、Product Owner 角色均未在审计证据中找到 | DESIGN_ONLY |
| PC-P 对象族与产品级确认门 | 无 PC-P 路由/产品级提案链；当前 PC 对象仍 project-scoped | DESIGN_ONLY |
| PC-P 消费授权与钉扎引用 | consumption_grant、产品认知消费 pin / update-pending / rebaseline 均未实现 | DESIGN_ONLY |
| ProjC | `projc.*` 18 张表；独立 application 模块（object/proposal/publish/relationship/conflict/evidence）；独立字典和事件 | 已实现主体链 |
| ProjC 技术对象字典 | 当前 3 类：repository、tech_stack、repository_module | 已实现，但领域字典粒度仍有限 |
| ProjC revision 不可变保护 | 审计发现 cognition_revision 缺少与 PC 同等的不可变触发器；ProjC 全域 0 FK | 已知工程约束/不对称，不能称为与 PC 完全同等强度 |
| 旧 S01-04/05 认知通道 | `ai.cognition_run/item`、`ai.project_knowledge` 等仍有活跃代码路径；旧通道与 ProjC 并存 | 遗留收口未完成 |
| 统一检索 | RetrievalPort 已存在，但统一跨域 resolver / 检索治理仍有开放项；Planner 自动消费未证实 | 部分实现，Planner 接线未证实 |

**重要口径：** P4-03 V1.1 明确标注 Draft、待定向复审，全部 Recommendation 为 PROPOSED；DR-01~DR-09 尚待逐项人工裁决。不能将「方案 C 推荐」写成已批准架构。P3-D04-01 是只读现状调查报告，其 D4 REPLACE / D5 归属建议也不能仅凭报告存在就视为全部完成或已实施。

## 4. Planner Context Assembly 的读取契约建议

每个认知条目进入 Planner 时，至少携带以下元数据（这是 Planner 应用层消费契约建议，不是要求三个领域共用数据库表）：

| 字段 | 用途 |
|---|---|
| `cognition_domain` | PC-P / PC-J / ProjC，明确区分来源领域 |
| `authority_scope` | product / project |
| `authority_owner_ref` | Product 或 Project 的权威主体引用 |
| `object_ref` / `revision_ref` | 稳定对象与具体修订/版本引用 |
| `publication_state` | Draft / Submitted / Approved / Published 等原领域状态；不得自行映射成一个通用状态 |
| `provenance_kind` | PC-J 的 project_original / derived / variant；其他域按各自来源契约 |
| `derived_from_ref` | PC-J 派生对象的 PC-P 来源版本引用（仅当实际存在且可授权读取） |
| `visibility` / `authorization_basis` | 当前调用者/Planner 为什么有权读取 |
| `freshness` | 钉扎版本、最新发布版本或检索时点；必须保留引用模式语义 |
| `evidence_refs` | 来源证据引用及哈希/版本，不复制未授权原文 |
| `conflicts` | 已知冲突、版本差异或跨域不一致；不可静默覆盖 |

### 4.1 权威冲突不得靠简单优先级消解

不建议写成「PC-P 永远覆盖 PC-J / ProjC」的全局优先级。三个领域承载的是不同问题域：

- 同一产品规则的正式权威冲突：PC-P 的正式发布版本是产品真相权威。
- 项目局部变体与产品基线不同：PC-J 保留项目上下文真相，同时显式标记其 PC-P 来源/差异；不是简单判错。
- 技术实现与产品规则冲突：ProjC 描述实际技术约束/现状，PC-P/PC-J 描述产品域要求；Planner 应报告冲突并分析影响，不可让技术现状自动改写产品要求。
- ProjC 发现产品规则不合理：可形成反馈证据/候选，但不能直接写 PC-P。
- Agent 的代码/测试结果：是交付证据，不自动成为任何认知域的正式版本。

## 5. 权限与可见性边界

1. **PC-P：默认拒绝。** Project/Agent 不因项目成员身份或存在 Product-Project Link 自动获得读取权；必须有明确消费授权。引用关系与授权关系是两种不同语义。
2. **PC-J：项目作用域。** 读取必须遵守 Project 成员/项目可见性和对象自身治理状态；不允许跨项目自由遍历。
3. **ProjC：项目作用域。** 沿用 ProjC 自己的权限和人工确认门；不得因与 PC 共用机制代码而共享业务授权。
4. **KB：独立第四类来源。** 本文不把 KB 合并进三类 Cognition；KB Memory 的 review status 与 PDO 的 Confirmed / Delegated / Proposed / Assumed / Open / Rejected 也不是同一维度。
5. **Conversation：不自动提升为 Cognition。** 私有 Conversation Message 不因 Planner 需要上下文而变成项目共享记忆；若要共享，必须通过现有授权与审核/正式对象沉淀路径。
6. **Agent：只读消费不等于写入授权。** Agent 可在授权范围内读取认知并提出草稿；正式确认/发布仍由对应领域的人类门负责。

## 6. 对 PDO-03 的影响

PDO-03 不应把 Planner Context 简化为「PC/KB Retrieval 返回若干片段」。需要在统一上下文装配层处理：

1. **Source discovery**：从正式项目记录、PC-P（若存在且授权）、PC-J、ProjC、KB、当前 Plan/Task/Design/ADR/Requirement 中发现候选上下文。
2. **Authority classification**：每条证据保留来源域、权威主体、版本和治理状态。
3. **Authorization filtering**：先做权限过滤，再排序/裁剪；不得先检索后仅靠 prompt 告诉模型「不要看」。
4. **Cross-domain relation assembly**：只沿明确存在、可解析且有权限的 DomainRef / 领域关系扩展，不猜测或自动跨项目遍历。
5. **Conflict preservation**：保留 PC-P vs PC-J 差异、PC-J vs ProjC 不一致、正式要求 vs 当前实现偏差；将其输出为冲突/缺口，而不是合并成一条事实。
6. **Evidence manifest**：Plan Revision 的 context manifest 记录引用、版本、权限判定摘要、缺口和降级原因；不把私有原文或未经授权内容写入共享 Plan。
7. **Result feedback**：D5 验收后的真实交付结果可触发 ProjC/PC-J/PC-P 候选分析，但每个领域仍走各自的提案/确认门。

## 7. 已知缺口与建议处理

| 缺口 | 影响 | 建议 |
|---|---|---|
| PC-P / PC-J 目标模型尚未完成 DR 裁决 | Planner 不能假定 PC-P 已可读或 PC-J provenance 已可用 | 当前按现有 PC / ProjC 真实接口读取；预留显式领域标注，不实现虚构 endpoint |
| ProjC 领域字典较窄、约束强度不对称 | 技术知识覆盖和数据完整性有限 | PDO 只登记限制；ProjC 自身治理/修复归 ProjC 工作线 |
| 旧 CognitionPage / ai.project_knowledge 通道未收口 | 同一项目知识可能来自多套载体 | Planner 暂时标注 legacy source，不把旧通道内容自动升级为 ProjC 正式认知 |
| DomainRef 完整 resolver 与 PC-P / PC-J 作用域寻址未闭合 | 证据可能无法统一解析/授权 | 复用既有 DomainRef；对未开放/未解析域 fail closed 并记录 gap |
| PC-P 消费授权未实现 | 可能导致跨项目产品认知泄露 | 在消费授权正式实现前，Planner 不读取 PC-P 跨项目内容 |
| 统一 Retrieval 与 Planner 关系未闭合 | 召回不完整或权限边界不明 | 先做只读集成设计与契约验证，不声称已有自动 Planner retrieval |

## 8. 对 PDO-02A/B/C 结论的补充修订

- PDO-02A「复用 Product Cognition、KB、Discussion Memory」需要精确化为：复用 PC 领域能力时必须区分 PC-P 与 PC-J 的目标边界，并把 ProjC 作为独立项目技术认知域读取。
- PDO-02B 的「PC Proposal / Approval / Publish 是正式认知变更治理」必须附带领域归属：当前 PC 与 ProjC 的机制同构不代表业务权威、对象字典、确认权或正文权威相同。
- PDO-02C 的 Planner Context Manifest 必须包含 cognition domain / authority scope / provenance / visibility 等字段；否则只记录 DomainRef 会丢失 Planner 决策所需的关键语义。
- 不建议为这三个认知域新增统一 Memory 表或合并 schema。优先由应用层 Planner Context Assembly 聚合各域只读契约。

## 9. 关键来源文档

- `docs/architecture/phase4/P4-03-cognition-ownership-boundary-design-v1.1.md`（P4-03 方案 C、三族边界、引用/派生/权限/生命周期；全体 DR 仍 PROPOSED）
- `docs/audit/phase4-2026-11-16/P4-03-Phase2-V1.1-Independent-Review-Package/05-PC-ProjC-Code-Evidence.md`（PC / ProjC 代码现状证据）
- `docs/audit/ia-2026-11-16/P3-D04-01-领域模型现状调查报告-v1.0.md`（P3-D04 现状与旧通道处置建议）
- `docs/architecture/product-cognition/pc-phase1-current-review-and-plan-v1.1.md`
- `docs/architecture/knowledge-services/kb-pc-independent-services-architecture-v1.0.md`
- `docs/audit/pdo-2026-12-03/PDO-02A-PROJECT-KNOWLEDGE-AND-MEMORY-CURRENT-STATE.md`
- `docs/audit/pdo-2026-12-03/PDO-02B-PLANNER-KNOWLEDGE-CONSUMPTION-AND-DECISION-SEMANTICS-AUDIT.md`
- `docs/audit/pdo-2026-12-03/PDO-02C-PLANNER-CONTEXT-EVIDENCE-DELEGATION-FEASIBILITY.md`

---

**审计结束。** 本报告仅补齐 Planner 对 PC-P / PC-J / ProjC 的领域消费边界，不改变 P4-03 / P3-D04 的既有裁决状态，也不授权运行代码或数据库实施。


---

## 10. 权限模型修正（依据既有产品决策）

> 本节修正并取代本文第 5 节中关于「PC-P 默认拒绝」「PC-J / ProjC 必须逐项目成员授权」以及第 7 节中相关的过度隔离建议。此前相关表述不作为 PDO-03 的设计依据。

用户已明确：权限设计不需要扩展成复杂的逐对象、逐成员授权系统。此前已有决策采用「普通项目资料共享 + 敏感页面独立访问控制」的方式。

### 10.1 同一 Product 内的普通内容共享

- 同一个 Product 下的 Projects，其普通项目内容可互相访问。
- Planner 可以读取同一 Product 下其他 Project 的普通项目认知、技术实施认知、KB 内容及项目管理资料，以支持跨项目复用和整体分析。
- 不额外引入 Project-member-by-member 的内容授权矩阵，也不因为内容来自另一个 Project 就默认拒绝。
- PC-P、PC-J、ProjC 仍保持各自的领域语义、权威归属、版本和来源关系；**共享可读不代表领域合并，也不代表跨域写入权**。
- 对不同 Product 的内容，遵循既有 Product 边界；本文不擅自扩大为全平台任意可读。

### 10.2 凭据与敏感信息不得进入 Chat

以下内容不应出现在普通 Chat、Planner Prompt、Agent Context、普通 KB / Cognition 正文或常规日志中：

- 密码、账号凭据；
- Access Token、Refresh Token、API Key；
- 私钥、签名密钥及其他可直接用于身份冒充或系统访问的秘密材料。

Planner 应识别此类信息并避免回显、复制、摘要化或持久化到普通对话和知识内容中。业务上需要用户操作敏感配置时，不在 Chat 中收集秘密值。

### 10.3 敏感页面 URL + JWT

- Chat / Planner 可以提供指向专门敏感页面的 URL 或导航动作。
- 用户跳转到敏感页面后，由目标页面/后端使用 JWT 完成身份与访问权限判断。
- 敏感值只在受保护页面内输入、查看或管理；不通过 Chat 消息传递。
- JWT 本身及其签名材料也属于敏感凭据，不得作为普通 Chat 内容展示或写入知识库。
- URL 是导航入口，不是授权凭据；真正的访问判断必须由受保护页面对应的服务端完成。

### 10.4 对 Planner Context Assembly 的简化要求

权限过滤遵循上述既定边界，不设计过度复杂的通用 ACL：

1. 先确定当前 Product；同一 Product 下的普通 Project 内容可作为 Planner 上下文候选。
2. 保留 PC-P / PC-J / ProjC / KB 的领域身份、来源、版本和治理状态，避免认知域语义混淆。
3. 排除密码、账号凭据、Token、密钥等秘密值，不把它们放进 Prompt、Manifest、Chat 或普通知识记录。
4. 需要敏感操作时提供受保护页面 URL，由 JWT 在目标页面/服务端判断能否访问。
5. 其他 Product 的内容不因同一用户身份而自动并入当前 Planner 上下文；遵守 Product 归属边界。

本节是对 PDO-02D 的权限边界修订，后续 PDO-03 应以本节为准。它不改变 PC-P / PC-J / ProjC 各自的认知权威和人工确认/发布流程，也不授权跨域自动写入。
