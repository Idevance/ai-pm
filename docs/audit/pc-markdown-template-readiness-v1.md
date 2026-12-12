# PC Markdown 模板就绪度专项审查 V1

> 状态：审查结论 / 待领域裁决  
> 基线：`master`，PR #31 合并后（`07f8197bbd47608716669591f9dc2c56bd635efd`）  
> 范围：PC（Product Cognition）的对象类型、`doc_template_key`、Markdown 模板与正文写入边界  
> 非目标：本审查不修改 PC 生命周期、Proposal / Approval / Version、PC-Git 正文权威或 Worker 拓扑。

## 1. 结论

**PC 模板能力目前只有数据模型预留和少量种子值，没有形成可执行的模板闭环。**

当前实现不能被描述为“PC 已按对象类型模板生成/校验 Markdown”。直接增加强制校验也不合适：绝大多数对象类型没有模板键，且部分类型是仓库快照派生对象，不一定需要人工文档模板。

本次不修改运行时代码。先明确模板适用范围，再按最小范围补齐。

## 2. 代码与数据事实

### 2.1 对象类型字典

`migrations/0001_baseline.sql` 中的 `pc.object_type` 种子共 18 类：

| 对象类型 | 当前层级 | 当前治理级别 | 当前 `doc_template_key` | 初步模板适用判断 |
|---|---|---:|---|---|
| `product_profile` | L1_identity | L1 | `product-profile` | 需要 |
| `product_vision` | L1_identity | L2 | `product-vision` | 需要 |
| `business_domain` | L2_structure | L1 | NULL | 待确认 |
| `business_capability` | L2_structure | L1 | NULL | 待确认 |
| `feature_module` | L2_structure | L1 | NULL | 待确认 |
| `feature` | L2_structure | L1 | NULL | 待确认 |
| `actor` | L3_usage | L1 | NULL | 待确认 |
| `scenario` | L3_usage | L1 | NULL | 待确认 |
| `business_process` | L3_usage | L2 | NULL | 需要 |
| `page` | L3_usage | L1 | NULL | 待确认 |
| `interaction` | L3_usage | L1 | NULL | 待确认 |
| `domain_object` | L4_semantic | L1 | NULL | 待确认 |
| `business_rule` | L4_semantic | L2 | NULL | 需要 |
| `product_decision` | L5_decision | L2 | NULL | 需要 |
| `repository` | snapshot | L1 | NULL | 由生成器定义结构，不强制人工模板 |
| `module` | snapshot | L1 | NULL | 由生成器定义结构，不强制人工模板 |
| `tech_stack` | snapshot | L1 | NULL | 由生成器定义结构，不强制人工模板 |
| `delivery_activity` | snapshot | L1 | NULL | 由生成器定义结构，不强制人工模板 |

说明：上表“初步模板适用判断”是审查建议，不是已批准的类型治理决策。特别是 L1 对象是否需要固定模板，应由具体内容与消费场景决定，不能仅按层级推断。

### 2.2 写入服务

- `crates/pm-application/src/pc/mod.rs` 的 `ObjectTypeSpec` 只包含 `type_key`、`governance_level`、`singleton`。
- `load_object_type()` 只读取 `governance_level` 和 `singleton`，不读取 `doc_template_key`。
- `crates/pm-application/src/pc/object.rs` 的 `UpsertObjectDraft` 接收调用方传入的 `content_markdown`；`upsert_object_draft()` 对正文计算 SHA-256 并保存修订，没有按对象类型进行模板渲染或模板结构校验。
- `create_object_identity()` 和项目初始化的 Profile/Vision 单例骨架只创建 identity 对象；当前没有创建模板正文或模板骨架文档。
- `crates/pm-application/src/pc/mod.rs` 注释提及“字典表 + 代码注册表共同约束”，但当前展示的 `load_object_type()` 实际只查询数据库字典，未见模板注册表比对。该注释不能作为模板注册表已实现的证据。

### 2.3 模板资产

仓库内有 PC Markdown 格式规范和 PC 架构文档，但没有发现与上述 18 类对象对应的运行时模板资产目录或模板加载器。现有两个 `doc_template_key` 值是字典数据，不等于模板文件已经存在或可被运行时加载。

### 2.4 规范与实现差距

`docs/standards/markdown/pc-document-format-v1.md` 要求 PC 文档模板与受控对象类型对应，并以 `doc_template_key` 为选择依据；但该规范同时明确具体模板资产不在其范围内。

所以目前准确状态应表述为：

- 已有：对象类型字典字段、两个模板键种子、通用 PC Markdown 内容约束。
- 尚无：模板资产注册/加载、模板键与资产一致性检查、写入前模板校验、对象类型到具体模板的完整映射。
- 不应声称：所有 PC 对象类型已经有正式模板，或运行时已强制执行 PC Markdown 规范。

## 3. 设计风险

1. **把所有对象类型强制模板化会过度设计。** 快照对象是分析派生数据；有些结构化对象可能只需少量字段，不需要长篇 Markdown。
2. **仅凭 `doc_template_key` 非空进行校验不够。** 必须确认模板资产真实存在、版本稳定、模板适用的对象类型明确。
3. **不能在应用层静默重写用户正文。** 模板应帮助生成或提示缺失章节；校验失败应返回明确错误，不得自动改写历史修订。
4. **模板不能替代证据和治理。** 正文中的“已确认/已批准”不能改变 Proposal、Approval、Version 状态。
5. **不能让 Worker 绕过 PC 写入边界。** Agent / Worker 可产出候选 Markdown，仍通过 PC 领域服务创建草稿和提案。

## 4. 推荐的最小闭环

### 阶段 A：先裁决模板适用范围（不改代码）

建议先只把以下四类作为首批强模板候选：

- `product_profile`
- `product_vision`
- `business_rule`
- `product_decision`

`business_process` 可以作为下一批候选。其他 L1/L2 对象先采用轻量字段约定或自由 Markdown；snapshot 类型明确不要求人工文档模板，由 ProjC/PC 分析生成器负责其输出结构。

上述清单是建议，须经领域负责人确认后才成为实施范围。

### 阶段 B：建立真实模板资产

- 在 PC 领域内部建立模板资产，模板键与文件/常量注册一一对应。
- 模板至少包含：模板键、适用对象类型、必需章节、可选章节、版本。
- 模板内容只规定正文结构，不承载审批状态、发布状态或权限事实。
- 不新建通用 Markdown 服务，不将模板治理放进 KB、ProjC 或共享 Worker。

### 阶段 C：写入边界最小校验

- `load_object_type()` 读取 `doc_template_key`，但只对已批准的强模板类型启用校验。
- 校验放在 PC 领域写入入口，覆盖 AI 分析与人工草稿的共同入口。
- 校验只检查 Markdown 结构与必需章节，不对语义真实性作自动确认。
- 未配置模板的类型保持现有自由 Markdown 行为；不批量回填、不重写历史正文。
- 为模板缺失、未知模板键、缺少必需章节增加单元/集成测试。

### 阶段 D：再逐步扩展生成器

PC 分析器按对象类型选择模板生成草稿；人工输入可以选择模板或继续自由编辑。无论来源如何，最终仍经过现有 PC Proposal / 人工审批 / Publish 链。

## 5. 本次审查建议的下一步

先批准阶段 A 的对象类型适用范围，再开一个小型实现 PR，范围仅限首批已批准模板类型。不要把模板系统、Markdown AST 框架、全领域格式校验或 Worker 改造打包进同一 PR。

## 6. 本次未做事项

- 未修改数据库迁移或对象类型种子。
- 未添加模板资产、模板引擎或运行时校验器。
- 未改写任何既有 PC Markdown。
- 未改变 PC-Git / PostgreSQL 正文权威关系。
- 未修改 KB、ProjC、Document Processing、Worker、Outbox 或 Runner。
