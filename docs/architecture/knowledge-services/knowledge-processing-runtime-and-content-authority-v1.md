# Knowledge Processing Runtime 与知识正文权威边界 V1.0

| 项 | 值 |
|---|---|
| 状态 | **Draft — 待架构复审与人工裁决** |
| 版本 | V1.0 |
| 日期 | 2026-12-06 |
| 审计基线 | `master` @ `f4c9aabca3563e59f3f21b1944eb507654c5184a` |
| 文档性质 | 当前实现事实审计 + 最小目标边界提案；不是实施授权 |
| 范围 | KB、Project Cognition（ProjC）、Product Cognition（PC）、旧 Knowledge、Document Processing、Markdown/Git 写入及索引 |
| 不在范围 | 重做认知领域模型、创建新服务仓库、实施数据库迁移、替换现有 Agent/Runner/SEM |

> **状态纪律：** 本文中的目标架构均为 PROPOSED。本文不覆盖既有已裁决 ADR、P3-11、P4-03 DR 或各领域生命周期；若发生冲突，以既有正式裁决为准。本文不构成代码、Migration、部署或权限变更授权。

## 1. 结论摘要

1. **当前不创建独立 Knowledge Worker 仓库。** 保留 `ai-pm` 单仓库。
2. **不合并 KB、PC、ProjC 的领域模型。** 三者分别拥有对象身份、来源证据、Proposal、人工确认、版本和发布语义。
3. 建议在现有仓库内形成一个轻量的 **Knowledge Processing Runtime** 概念，复用任务领取、执行、超时、重试、日志和资源约束；领域 Processor 保持独立。
4. **Runtime 不拥有知识权威写入权。** Processor 只能生成候选/草稿并调用所属领域 Service；正式发布必须经过领域既有人工确认与发布入口。
5. Git/Markdown Adapter 可以共享，但不能把不同领域的发布事务、权限、版本或对象身份抽成一个通用知识 CRUD。
6. 当前 KB、PC、ProjC 正文仍以 PostgreSQL Markdown content 为权威；旧 Knowledge/Goal/Requirement 已存在 Git 正文写入链。必须逐域完成权威迁移，不得把现状描述成已全面 Git 化。
7. Document Processing 是文件解析与产物生成能力，不是知识发布者；索引器是派生数据消费者，不是正文写入者。
8. 未来若独立部署 Worker，先解决 Outbox 消费隔离与 Handler 装配契约；不得新增一个只消费部分事件、却仍竞争共享 Outbox 的 Worker。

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

## 4. 目标职责划分（提案）

| 层 | 负责 | 不负责 |
|---|---|---|
| AI-PM Platform | 项目上下文、Task/Run 管理、授权、调度、人工决策入口、审计和成果归档 | 自研替代型专业 Agent；绕过领域服务发布知识 |
| 外部成熟 Agent | 按 Task 契约分析、研究、生成候选内容和证据 | 直接成为 AI-PM 的知识权威；自行决定正式发布 |
| Knowledge Processing Runtime | 任务领取/执行协调、超时、重试、日志、资源限制、取消与结果回执 | 决定领域语义、审批、跨域直接写库、绕过人工门 |
| Domain Processor（KB/PC/ProjC） | 领域输入组装、分析任务适配、候选内容整理、来源/证据关联、调用所属领域应用服务 | 直接写其他领域表；自行确认或发布 |
| Domain Service | 领域校验、对象身份、Revision、Proposal、权限、人工确认、正式发布 | 将不同领域生命周期强行统一 |
| Git/Markdown Adapter | 文件路径约束、Markdown 序列化、Git commit/read、内容 hash、基础错误映射 | 领域授权、Proposal 状态机、人工批准 |
| Indexer | 消费正式发布事件、构建/重建 FTS/章节等索引 | 修改正式正文或代替领域发布 |
| Document Processing | 文件解析、转换、抽取、生成附件/Markdown 产物 | 自动把产物升级为正式 KB/PC/ProjC 知识 |

### 4.1 最小 Runtime 能力

Runtime 只需要复用现有可靠执行机制，不新增通用 Agent 平台：

1. 接收已授权任务及明确的领域 Processor 类型。
2. 读取任务声明的输入和来源引用。
3. 执行 Processor；需要专业研究/工程工作的，调度已配置的外部成熟 Agent。
4. 记录运行状态、日志、超时、重试和取消结果。
5. 将候选内容和证据提交到所属领域 Service 的草稿/提案入口。
6. 将正式确认与发布交还领域既有人工门和发布事务。

不要求一次实现新的调度框架；优先复用现有 Task、Outbox、Worker、Runner 和 MCP 契约。

### 4.2 领域 Processor 保持分离

| Processor | 输入 | 输出 |
|---|---|---|
| KB Processor | 文档、外部来源、研究结果、项目经验候选 | KB Document/Memory 草稿或 Proposal |
| ProjC Processor | 项目仓库快照、技术文件、工程证据 | ProjC 对象/提案草稿 |
| PC Processor | 产品资料、业务讨论、项目反馈及证据 | PC 对象/提案草稿 |
| Document Processor | 上传文件、URL 或已授权文件引用 | 解析结果、转换文件、附件/Markdown 产物 |

同一输入可以触发多个 Processor，但不得共享一个不带领域身份的“通用知识写入”接口。

## 5. Markdown / Git 内容权威原则

目标原则继续遵循既有架构裁决：**Markdown + Git 保存正式正文；PostgreSQL 保存身份、状态、审批、审计、Revision 与 Git 引用；索引为可重建派生数据。**

但此原则按领域迁移完成情况生效，当前不得虚报 KB/PC/ProjC 已完成。

### 5.1 当前与目标的权威状态

| 领域 | 当前权威 | 目标权威 | 迁移完成的必要条件 |
|---|---|---|---|
| 旧 Knowledge / Goal / Requirement | Git | Git | 保持现有契约与一致性测试 |
| KB | PostgreSQL content | Git Markdown | Git 写入、Revision↔Commit 绑定、读取路径切换、失败恢复、索引从权威 Git 内容构建 |
| PC | PostgreSQL content | Git Markdown | PCGIT 正式兑现；发布事务与 Git commit 一致；保留 PC 自身确认门 |
| ProjC | PostgreSQL content | Git Markdown | 单独完成 ProjC 内容权威设计与迁移裁决；保留 P3-11 人工门 |
| Analysis Report（如适用） | 按其独立领域现行实现 | 按已批准的 Analysis 内容权威裁决 | 不得依附 KB Revision 作为长期身份 |

### 5.2 Git Adapter 的边界

建议复用一个低层 Git/Markdown Adapter，至少处理：

- 安全且确定性的相对路径解析；
- Markdown 内容写入与读取；
- Git commit 创建和 commit/path 引用；
- 内容规范化与 hash；
- Git 操作错误分类；
- commit 与 DB Revision 的一致性协调所需原语。

Adapter 不决定：

- 谁能写；
- 谁能确认；
- 哪种对象可以发布；
- Revision 的领域状态；
- Proposal 如何关闭；
- 冲突如何裁决。

这些仍由 KB、PC、ProjC 各自领域 Service 决定。

### 5.3 单一正文权威与失败处理

- 每个领域在任一时点只能有一个正式正文权威。
- 禁止长期 Git + PostgreSQL 双写、双主或依靠“最后写入者胜出”。
- 正式发布必须定义 Git commit 与 DB Revision 的原子协调/失败恢复策略；不能把普通文件写成功等同于发布成功。
- 对尚未迁移的领域，PostgreSQL 继续作为当前权威；迁移完成前不允许读写路径悄悄切换。
- 当前仓库按 Greenfield 政策处理：无历史生产数据、无客户、无正式发布兼容承诺。领域切换优先采用直接重构/替换；如确有必要可重建 schema。不得为从未发布的旧实现设计历史数据搬运、长期兼容层、双写或回退开关。
- 切换前必须检查当前代码引用和运行依赖，并通过空库初始化及相关 CI；每个领域切换后只保留一个正文权威。

## 6. 正式知识生命周期

推荐统一表达阶段，但领域状态机仍独立：

```text
外部 Agent / Platform 分析
        |
        v
领域 Processor 整理候选 + 来源/证据
        |
        v
领域 Service 创建 Draft / Proposal
        |
        v
领域人工确认与权限检查
        |
        v
领域发布事务（正式 Revision / Version）
        |
        v
Git Markdown 正文权威（该领域迁移完成后）
        |
        v
发布事件 -> Indexer 更新派生索引
```

约束：

1. Agent Delivery、Analysis Report、Document Processing Artifact 都是输入或证据，不自动等于正式知识。
2. AI 可以生成、整理、比对、提出建议；不得批准自己的提案。
3. KB、PC、ProjC 分别保留自身人工确认门，不能互相借用确认结果。
4. 索引失败只影响索引状态和重试，不回滚或篡改已正式发布的正文。
5. 索引可重建；正文不可由索引反向覆盖。

## 7. Outbox 与未来独立部署约束

当前共享 Outbox 的消费模式必须保持安全。未来如果确有独立部署需求，先完成以下其中一种明确方案并通过并发/故障测试：

- **方案 A：按消费者组/队列隔离。** 事件在存储层有明确的 consumer ownership，多个 Worker 不会互相领取不属于自己的事件。
- **方案 B：统一领取、定向分发。** 由现有 Platform/Worker 领取共享 Outbox，再将任务交给明确的领域执行端；分发有持久化状态、幂等和重试。

本提案不在两者间提前裁决。不得仅依赖“新 Worker 只注册自己的 Handler”实现隔离。

独立进程的触发条件应是实际资源/可用性/安全隔离需求，例如 CPU/内存/磁盘负载、故障域或部署周期，而不是 Processor 数量或代码目录数量。

## 8. 部署与仓库决策

| 选择 | 当前裁决建议 | 说明 |
|---|---|---|
| 每个领域独立 Worker | 不采用 | 复制运行时和部署管理，领域差异并不要求独立进程 |
| 新建通用 Knowledge Worker 仓库 | 不采用 | 当前没有独立版本/部署边界的证据 |
| 在 ai-pm 单仓内保持领域 Processor | 采用 | 复用领域 Service、Outbox、权限与测试 |
| 共享 Git/Markdown Adapter crate | 有条件建议 | 仅抽取低层存储能力，不抽领域生命周期 |
| 单独 Worker binary | 暂不实施 | 等事件消费隔离、资源指标和部署需求明确后决定 |
| Document Processing 独立运行循环 | 保持现状 | 它是文件处理作业，不应为命名统一而强行并入知识 Runtime |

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

## 10. 建议实施顺序（每一步单独授权）

| 顺序 | 切片 | 交付与验收 |
|---|---|---|
| 0 | 本文架构复审与裁决 | 明确边界；记录与既有 ADR/P4-03 的关系 |
| 1 | KB/PC/ProjC Git 权威差距清单 | 逐域列出写入、读取、Revision、发布、回滚/失败恢复、索引调用链 |
| 2 | 共享 Git/Markdown Adapter 最小设计 | 只定义低层接口；验证现有旧 Knowledge 写入链可复用程度 |
| 3 | 选择一个领域作为 Git 权威迁移试点 | 建议按既有排期与成熟度选择，不在本文预设领域；完成端到端测试 |
| 4 | 其余领域分别迁移 | 每域独立验收，不双写、不合并领域模型 |
| 5 | Knowledge Processing Runtime 最小抽取 | 优先复用现有 Worker/Task/Outbox，不新造 Agent/Harness |
| 6 | 独立进程评估 | 有实测资源/隔离需求后再做 |
| 7 | 独立仓库评估 | 只有代码所有权、版本、部署和发布周期确实独立时才重新评估 |

## 11. 评审必须回答的问题

1. 是否确认保持 ai-pm 单仓库，不新建 Knowledge Worker 仓库？
2. 是否确认 KB、PC、ProjC 领域边界与各自人工确认门不变？
3. 是否确认先逐域完成 Git 正文权威，再抽取/部署独立 Runtime？
4. Git Adapter 是否只负责底层存储，不承载领域生命周期？
5. 对未来独立 Worker，是否接受“先解决 Outbox 消费隔离，再独立部署”的硬约束？
6. 是否确认 PC-P / PC-J 仍以 P4-03 正式 DR 裁决为准，本文不提前生效？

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

**当前建议：** 先评审本文件和第 11 节问题；在裁决前不创建新仓库、不改变 Worker 拓扑、不启动 Git 权威迁移实施。
