# 知识处理职责与正文权威边界 V1.1

| 项 | 值 |
|---|---|
| 状态 | **Draft — 待架构复审与人工裁决** |
| 版本 | V1.1 |
| 日期 | 2026-12-06 |
| 审计基线 | `master` @ `f4c9aabca3563e59f3f21b1944eb507654c5184a` |
| 文档性质 | 当前实现事实审计 + 既有架构对齐修订；不是实施授权 |
| 范围 | KB、Project Cognition（ProjC）、Product Cognition（PC）、旧 Knowledge、Document Processing、Markdown/Git 写入及索引 |
| 不在范围 | 重做认知领域模型、创建新服务仓库、实施数据库迁移、替换现有 Agent/Runner/SEM |

> **状态纪律：** 本文中的目标架构均为 PROPOSED。本文不覆盖既有已裁决 ADR、P3-11、P4-03 DR 或各领域生命周期；若发生冲突，以既有正式裁决为准。本文不构成代码、Migration、部署或权限变更授权。

## 1. 结论摘要

1. **不创建独立 Knowledge Worker 仓库，也不创建统一 Knowledge Processing Runtime。** 继续使用 ai-pm 现有 Platform / Worker / Outbox / Runner / MCP 执行机制；当前没有证据要求新增一层通用运行时。
2. **KB、PC、ProjC 保持各自领域边界和自治责任。** 对象身份、来源证据、Proposal、人工确认、Revision、正式发布和权限规则均归所属领域，不因都产生 Markdown 而合并。
3. **Platform 负责流程接收、路由、任务调度、状态聚合和人工交互；不接管 KB/PC 的领域处理与发布。** KB-Service 与 PC-Service 是独立一级业务服务，各自拥有领域处理、业务写入和发布责任；ProjC 是 Platform 进程内的项目技术认知领域，不是 PC-Service 子功能，也不是与 KB-Service / PC-Service 并列的独立服务。
4. **领域处理归属按领域服务边界确定，而不是按共享 Worker 或 Handler 所在 crate 确定。** KB 与 PC 分别由各自自治服务负责；ProjC 是 Platform 进程内的独立项目技术认知领域。当前代码中，PcAnalyzeRequestedHandler 的仓库分析路径实际调用 derive_projc_cognition 和 projc::propose_from_analysis，产出 ProjC 提案；不能将其误称为已经实现的 Product Cognition Processor。
5. Git/Markdown 的底层工具可以在代码层复用，但**不预设抽取独立 Adapter crate 或跨领域写入服务**。每个领域必须自己决定写入、权限、版本、确认和发布。
6. KB、PC、ProjC 正文目前仍以 PostgreSQL Markdown content 为权威；旧 Knowledge / Goal / Requirement 已有 Git 正文写入链。各领域 Git 权威迁移服从各自已批准路线，不由本文另立统一迁移顺序。
7. Document Processing 是文件解析、转换和产物生成能力，不是知识发布者；Indexer 只消费正式发布结果并维护可重建索引。
8. 现有共享 Outbox 的消费者所有权必须保持安全。未来如需拆分 Worker 进程，先解决消费者隔离；不允许部分 Handler 的 Worker 竞争领取共享 Outbox 事件。

本文只澄清和对齐职责边界，不重新裁决既有 ADR、P3-11、P4-03 DR、PC-01A/01B/01C 或各领域 Git-PG 协议。

## 2. 术语与领域边界

| 名称 | 本文含义 | 权威范围 |
|---|---|---|
| KB | 可跨项目复用的知识、经验、规则、方法及外部资料 | KB 自己的知识对象和发布链 |
| ProjC | Project Cognition，项目技术与实施认知 | 项目架构、技术约定、仓库结构、技术组件 |
| PC | Product Cognition，产品域认知 | 产品定位、业务领域、能力、业务规则及相关认知 |
| PC-P / PC-J | P4-03 V1.1 提出的产品级与项目级产品域认知概念 | **仅按 P4-03 对应 DR 的正式裁决生效；本文不预先认定其已落地或已批准** |
| Old Knowledge | 旧 `ai.project_document` / `ai.document_revision` Git 内容链及其业务对象 | Platform/旧 Knowledge 既有业务边界 |
| Document Processing | 文档解析、转换、抽取和产物生成 | 原始文件及处理产物，不拥有 KB/PC/ProjC 正式知识权威 |
| Indexing | FTS、章节索引及未来检索派生数据 | 可重建派生数据 |

**不可合并原则：**

- Project Cognition ≠ 通用 KB 知识 ≠ Product Cognition。
- 一次仓库分析可以同时产出多个领域候选，但每个候选必须分别进入其领域的来源、证据、提案、确认与发布链。
- 分析结果或 Agent Delivery 不因生成成功、提交成功或入库成功而自动成为正式知识。
- PC-P / PC-J 是 P4-03 的领域概念，不是本文授权创建的新 schema、Worker 或独立仓库。

## 3. 当前实现事实（审计基线）

### 3.1 正文权威与写入链

| 领域/对象 | 当前正文位置 | Git 状态 | 当前判断 |
|---|---|---|---|
| 旧 Knowledge | Git 工作区文件；DB 保存 revision 与 commit 引用 | 已有 fs write + git add/commit | Git 是正文权威 |
| Project Goal | 旧 Knowledge Git 文档链 | 复用 Git 写入能力 | 已有 Git 写入 |
| Requirement | Git 正文；DB projection 受哈希约束 | 已有 Git 写入 | Git 是正文权威，DB 为受控投影 |
| KB | `kb.document_revision.content` | 尚未接通 Git 正文写入 | PostgreSQL 是当前正文权威 |
| Product Cognition | `pc.document_revision.content` / cognition revisions | `git_commit_sha` 现阶段不可达/未兑现 | PostgreSQL 是当前正文权威 |
| Project Cognition | `projc.document_revision.content` 等领域修订数据 | 未发现已完成 Git 正文权威闭环 | PostgreSQL 是当前正文权威 |
| Document Processing | 处理任务和产物存储 | 不等于正式知识 Git 写入 | 产物生产，不负责知识发布 |
| KB Index | `kb.document_section_index` 等 | 不适用 | 发布事件驱动的派生索引 |

以上结论以当前代码和存储权威审计为准。不得仅凭 `canonical_path`、Markdown 字段、hash 字段或 `git_commit_sha` 列存在，就认定 Git 写入已经实现。

### 3.2 实际生产与处理入口

- `KbAnalyzeRequestedHandler` 与 `PcAnalyzeRequestedHandler` 位于 `crates/pm-infrastructure/src/kb_pc_handlers.rs`。
- 仓库分析/认知派生逻辑位于 `crates/pm-infrastructure/src/kb_pc_analysis.rs`；其中一次仓库分析可以产生 KB 与 ProjC 不同领域的候选结果。
- PC 与 ProjC 的对象、Proposal、发布逻辑分别位于 `crates/pm-application/src/pc/` 与 `crates/pm-application/src/projc/`。
- 旧 Knowledge Git 写入和版本协调位于 `crates/pm-application/src/knowledge.rs`、`knowledge_write_coordinator.rs`。
- Document Processing 执行循环位于 `crates/pm-infrastructure/src/docproc_worker.rs`，业务处理位于相应 docproc service。
- KB 发布事件消费者负责索引更新；索引更新失败应重试，但不得反向改变正式正文权威。

### 3.3 Worker / Outbox 现状

当前 `pm-worker` 与 `ai-pm-worker` 共享 Outbox 事件消费基础设施。Handler 装配由 `register_all_handlers` / `register_kb_pc_handlers` 等集中注册，并通过目录一致性校验避免事件有生产者却没有可消费 Handler。

因此：

- 不能直接增加一个只注册 KB/PC/ProjC Handler 的 Worker 并让它竞争现有共享 Outbox。
- Worker binary 的独立不等于事件消费权的独立。
- Document Processing 使用自己的 job/lease 执行循环，与 Outbox 知识分析事件处理不是同一种任务领取模型。
- 本文不建议现在改变现有 Worker 数量、运行配置或 Outbox 拓扑。

## 4. 职责划分与现有执行链

本节是对既有架构和当前代码的边界说明，不提出新的 Runtime、通用 Processor 框架或 Worker 层级。

| 层/领域 | 负责 | 不负责 |
|---|---|---|
| AI-PM Platform | 项目上下文、Task/Run 管理、授权、流程路由、调度、人工决策入口、状态聚合、审计和成果归档 | 接管知识领域治理；绕过领域服务发布知识；自研替代型专业 Agent |
| 外部成熟 Agent | 按 Task 契约分析、研究、生成候选内容和证据 | 直接成为 AI-PM 的知识权威；自行决定正式发布 |
| KB 领域 | KB 自己的知识分析、资料整理、来源/证据、Proposal、人工确认和发布 | 写入 PC/ProjC 领域业务表；决定其他领域是否发布 |
| ProjC 领域（Platform 进程内） | 项目技术与实施认知的对象、来源、证据、提案、人工确认和发布；由 Platform 所属领域承载并保持自身领域模型与生命周期 | 被当作 PC 子功能；误建为与 KB-Service / PC-Service 并列的独立服务；借用 KB/PC 的审批结果 |
| PC 领域 | 正式产品认知对象、关系、版本、Proposal、治理级别、人工确认和发布 | 与 ProjC 合并；让 Platform 或 KB 代替其认知判断 |
| Document Processing | 文件解析、转换、抽取和处理产物生成 | 自动把处理产物提升为正式 KB/PC/ProjC 知识 |
| Git/Markdown 底层工具 | 在不持有领域语义的前提下提供可复用的文件与 Git 原语 | 领域授权、Proposal 状态机、Revision 生命周期、人工批准 |
| Indexer | 消费正式发布事件，构建/重建 FTS、章节等派生索引 | 修改正式正文或代替领域发布 |

### 4.1 现有执行机制优先

- 继续复用现有 Task、Outbox、Worker、Runner 和 MCP **执行基础设施/契约**；这种复用不改变领域服务所有权。
- **KB 与 PC：** 领域分析、业务规则、Proposal、Revision、权限检查、正式业务写入和发布必须分别归 KB-Service、PC-Service 所有；Platform 只负责路由/调度与跨域流程编排，不把领域 Handler 或领域写入逻辑沉入共享 Platform 执行层。
- **ProjC：** 属于 Platform 进程内的项目技术认知领域，保留自身领域模型、证据、Proposal、人工确认和发布链；它既不是 PC-Service 的子功能，也不是独立的第三个一级服务。
- 外部成熟 Agent 的选择、启动和执行仍由现有调度/Runner 体系负责；AI-PM 是调度与治理平台，不是自研 Agent 编码工具。
- 当前 `pm-infrastructure` 中的 Handler 装配/执行位置是实现现状，不构成未来领域归属的架构目标；调整时必须服从上述服务自治边界。
- Worker binary 是否拆分是部署问题，不改变领域归属；没有资源、故障域、安全或发布周期证据时不拆分。

### 4.2 当前 Handler 的实际领域归属

当前实现不能只按 Handler 名称判断领域归属：

| 代码入口 | 当前实际行为 | 领域归属判断 |
|---|---|---|
| KbAnalyzeRequestedHandler | 调用 KB 仓库快照分析，写入 KB 文档/修订并产出 KB 结果/认知信号 | KB 分析路径 |
| PcAnalyzeRequestedHandler | 从 KB 文档引用和仓库事实派生技术认知，调用 derive_projc_cognition，登记 ProjC 来源/证据，并调用 projc::propose_from_analysis | **当前真实仓库分析产物是 ProjC 提案，不是 PC 正式产品认知提案** |
| pm-application/src/pc/ | PC 自己的对象、来源、提案、关系、版本和治理应用逻辑 | PC 领域 |
| pm-application/src/projc/ | ProjC 自己的对象、来源、证据、提案及确认/发布逻辑 | ProjC 领域 |
| docproc_worker.rs | Document Processing job/lease 执行循环 | 文件处理，不是知识发布者 |

因此，不能把 PcAnalyzeRequestedHandler 的名称当作 PC Processor 已完成的证据。若未来增加真正面向 Product Cognition 的分析执行入口，必须从 PC 领域目标和既有 PC-01A/01B/01C 裁决出发，另行核实，不在本文预设实现方案。

### 4.3 Outbox 与 Worker 现状

当前 pm-worker 与 ai-pm-worker 共享 Outbox 事件消费基础设施。Handler 装配由 register_all_handlers / register_kb_pc_handlers 等集中注册，并通过目录一致性校验避免事件有生产者却没有可消费 Handler。

因此：

- 不能直接增加一个只注册 KB/PC/ProjC Handler 的 Worker 并让它竞争现有共享 Outbox。
- Worker binary 的独立不等于事件消费权的独立。
- Document Processing 使用自己的 job/lease 执行循环，与 Outbox 知识分析事件处理不是同一种任务领取模型。
- 本文不建议现在改变现有 Worker 数量、运行配置或 Outbox 拓扑。

## 5. Markdown / Git 内容权威原则

目标原则继续遵循既有架构裁决：Markdown + Git 保存正式正文；PostgreSQL 保存身份、状态、审批、审计、Revision 与 Git 引用；索引为可重建派生数据。

但此原则按领域迁移完成情况生效，当前不得虚报 KB/PC/ProjC 已完成。

### 5.1 当前与目标的权威状态

| 领域 | 当前权威 | 目标权威 | 说明 |
|---|---|---|---|
| 旧 Knowledge / Goal / Requirement | Git | Git | 保持现有契约与一致性协议 |
| KB | PostgreSQL content | Git Markdown | 按 KB 已批准的 KGIT 路线实施 |
| PC | PostgreSQL content | PCGIT | 按 PC-01A/01B/01C 与 PCGIT 既有协议实施 |
| ProjC | PostgreSQL content | 依 ProjC 正式裁决 | 不因 KB/PC Git 路线而自动迁移；保留 P3-11 的领域确认/发布边界 |
| Document Processing Artifact | 处理产物存储 | 不属于知识正文权威 | 进入领域前仍是输入或证据 |
| KB Index | kb.document_section_index 等 | 可重建派生数据 | 正式发布事件驱动 |

### 5.2 Git/Markdown 底层能力的复用边界

允许在代码层复用纯底层工具，但**是否抽取独立 crate 尚无必要性证据，当前不作架构决定**。

可复用的候选原语仅包括：安全且确定性的相对路径处理、Markdown 内容读写和规范化、Git read / commit 等基础命令封装、内容 hash、Git 操作错误分类。

复用必须满足：

1. 不持有多个领域的业务凭据或跨领域写权限。
2. 不决定目标领域、对象身份、Revision 状态或发布资格。
3. 不管理 Proposal、人工确认、版本治理或领域事务。
4. 各领域分别持有自己的 Git root、路径策略、权限和发布入口。
5. 只有在代码重复已实际出现、依赖边界清楚且测试能证明复用收益时，才考虑抽取 crate；否则留在现有领域实现中。

### 5.3 Git-PG 一致性服从既有领域协议

- KB、PC 的 Git-PG 一致性必须分别遵循各自已批准的架构/ADR/实施协议；ProjC 遵循其自己的正式领域生命周期裁决。
- 本文不建立新的通用发布协调器，不重新定义账本、状态机、Git trailer、reconcile 或失败恢复协议。
- 任何领域迁移时，必须先指出对应既有协议、当前未实现项和验收证据；不得以本文件替代领域协议。
- 每个领域在任一时点只能有一个正式正文权威；禁止长期双主或无边界双写。
- 对尚未迁移的领域，PostgreSQL 继续作为当前权威；不得因新增 Git 字段或 commit SHA 字段就宣称 Git 权威已兑现。
- 当前仓库按 Greenfield 政策处理：无历史生产数据、无客户、无正式发布兼容承诺。领域切换优先采用直接重构/替换；如确有必要可重建 schema。不得为从未发布的旧实现设计历史数据搬运、长期兼容层、双写或回退开关。
- 切换前必须检查当前代码引用和运行依赖，并通过空库初始化及相关 CI；每个领域切换后只保留一个正文权威。

## 6. 正式知识生命周期

各领域可以共享“候选 → 领域治理 → 正式发布 → 派生索引”的概念描述，但不得因此合并状态机或发布事务。

```text
外部成熟 Agent / 已授权分析任务
        |
        v
所属领域整理候选 + 来源/证据
        |
        v
所属领域 Service 创建 Draft / Proposal
        |
        v
所属领域人工确认与权限检查
        |
        v
所属领域正式发布事务（Revision / Version）
        |
        v
该领域正文权威（Git 迁移完成后为 Git Markdown）
        |
        v
发布事件 -> Indexer 更新派生索引
```

约束：

1. Agent Delivery、Analysis Report、Document Processing Artifact 都是输入或证据，不自动等于正式知识。
2. AI 可以生成、整理、比对、提出建议；不得批准自己的提案。
3. KB、PC、ProjC 分别保留自身人工确认门、领域状态机和发布事务。
4. ProjC 的人工确认/发布遵循 P3-11 及其后续正式裁决；PC 的对象、关系、版本与 L0-L3 治理遵循 PC-01A/01B/01C；KB 遵循 KB 自身已批准生命周期。本文不统一这些门禁。
5. 索引失败只影响索引状态和重试，不回滚或篡改已正式发布的正文。
6. 索引可重建；正文不可由索引反向覆盖。

## 7. Outbox 与未来独立部署约束

当前共享 Outbox 的消费模式必须保持安全。若未来出现独立 Worker 部署需求，实施前必须明确每类事件的唯一消费者所有权，证明多个 Worker 不会互相领取无法处理的事件，并通过并发、重试和故障恢复测试。

本文件不选择或设计新的消费者组、队列、Broker 或定向分发架构。先复用现有 Outbox/Worker 机制；只有实际拆分需求出现后，才针对现有实现做最小必要设计。

不得仅依赖“新 Worker 只注册自己的 Handler”实现隔离。独立进程的触发条件应是实测资源、可用性或安全隔离需求，而不是 Processor 数量或代码目录数量。

## 8. 部署与仓库决策

| 选择 | 当前结论 | 说明 |
|---|---|---|
| 每个领域独立 Worker 仓库 | 不采用 | 没有独立代码所有权、版本和部署周期的充分证据 |
| 新建统一 Knowledge Worker 仓库 | 不采用 | 不能以 Markdown 产物相同作为领域合并理由 |
| 统一 Knowledge Processing Runtime | 不采用 | 现有 Worker / Task / Outbox / Runner 足以作为当前执行基础；新增 Runtime 会重复现有职责并模糊 Platform 与领域边界 |
| 在 ai-pm 单仓库保持领域边界 | 维持 | 领域自治不等于必须立即拆仓或拆进程 |
| 共享 Git/Markdown Adapter crate | 暂不决定 | 先验证真实重复和复用收益；禁止先造抽象再寻找使用场景 |
| 单独 Worker binary | 暂不实施 | 等事件消费隔离、资源指标和部署需求明确后再评估 |
| Document Processing 独立运行循环 | 保持现状 | 它是文件处理作业，不应为命名统一而并入知识 Worker |

独立进程仅由实测资源、故障隔离、安全边界或独立发布周期触发；独立仓库还需要额外证明代码所有权、版本治理和发布周期确实独立。

## 9. 明确禁止事项

- 不创建 KB、PC、ProjC 三个独立知识 Worker 仓库。
- 不创建“万能 Markdown 写入服务”供所有领域绕过领域 Service 使用。
- 不合并 KB、PC、ProjC 的领域对象、Proposal、Approval、Revision 或权限。
- 不允许 Agent 或 Worker 直接把草稿标记为正式发布。
- 不允许跨领域直接写表。
- 不允许把 Document Processing 产物、Agent Delivery 或分析报告自动提升为正式知识。
- 不允许在共享 Outbox 未隔离前部署部分 Handler 的竞争消费者。
- 不允许以增加抽象层、插件系统、消息中间件或微服务数量作为本提案的默认实现。
- 不允许以本文为依据提前修改 Migration、数据库、运行配置或现有 Worker 拓扑。

## 10. 后续工作建议（每一步单独授权）

| 顺序 | 工作 | 交付与验收 |
|---|---|---|
| 0 | 本文与既有架构裁决对齐 | 不覆盖 ADR、P3-11、P4-03 DR、PC-01A/01B/01C |
| 1 | 逐领域核实 Git 权威差距 | 分别列出写入、读取、Revision、发布、失败恢复、索引调用链；复用各领域既有实施计划 |
| 2 | 验证底层 Git/Markdown 代码重复 | 只读比较现有实现；若无明确重复，不抽取 Adapter crate |
| 3 | 按既有领域计划推进 Git 权威工作 | 每个领域独立授权、独立验收；不以本文新建统一迁移顺序 |
| 4 | 评估 Worker 进程拆分 | 先有资源/故障域/安全隔离证据，并先解决 Outbox 消费所有权 |
| 5 | 重新评估独立仓库 | 仅在代码所有权、版本和部署周期确实独立时讨论 |

本文件不授权上述任何代码、Migration、部署或权限变更。

## 11. 评审结论与边界确认

本次修订后的建议结论：

1. 保持 ai-pm 单仓库；不新建统一 Knowledge Worker 仓库。
2. 不创建统一 Knowledge Processing Runtime；复用现有 Worker、Task、Outbox、Runner 和 MCP。
3. KB、PC、ProjC 的领域逻辑、确认门、Revision 和发布事务继续独立。
4. 不预设独立 Git/Markdown Adapter crate；只允许经验证的底层工具复用。
5. 未来 Worker 进程拆分必须先解决 Outbox 消费隔离，且需要实际运行需求作为依据。
6. PC-P / PC-J 仍完全服从 P4-03 正式 DR；本文不提前认定其已落地或生效。
7. PcAnalyzeRequestedHandler 当前仓库快照路径产出 ProjC 提案；未来 PC 真正的产品认知分析能力应按 PC 领域正式计划另行核实。

## 12. 依据与代码入口

- [KB/PC 独立服务总体架构 V1.1](kb-pc-independent-services-architecture-v1.1.md)
- [Markdown Knowledge Space](ai-pm-markdown-knowledge-space.md)
- [三域存储权威审计](../../audit/kb-analysis-pc-2026-11-15/06_storage_authority_audit.md)
- [三域架构裁决记录](../../audit/kb-analysis-pc-2026-11-15/architecture-ruling-v1.md)
- [P4-03 Cognition Ownership Boundary Design V1.1](../phase4/P4-03-cognition-ownership-boundary-design-v1.1.md)
- [KB/PC Handler 装配](../../../crates/pm-infrastructure/src/kb_pc_handlers.rs)
- [Outbox Handler 装配](../../../crates/pm-infrastructure/src/outbox_handlers.rs)
- [KB/PC 仓库分析](../../../crates/pm-infrastructure/src/kb_pc_analysis.rs)
- [PC Application](../../../crates/pm-application/src/pc/)
- [ProjC Application](../../../crates/pm-application/src/projc/)
- [Knowledge Write Coordinator](../../../crates/pm-application/src/knowledge_write_coordinator.rs)
- [Document Processing Worker](../../../crates/pm-infrastructure/src/docproc_worker.rs)

---

**当前建议：** 本文件是对现有架构的职责边界澄清，不建立新的 Runtime 或 Adapter 层；不创建新仓库、不改变 Worker 拓扑、不启动 Git 权威迁移实施。
