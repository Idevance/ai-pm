# DM-01：Product Function 作为独立领域对象

**决策编号：** DM-01  
**状态：** 已确认（领域定位、目录分组与业务分解决策）；具体模型与实现待设计  
**决策日期：** 2026-12-06  
**适用范围：** AI-PM 产品 / 领域模型

## 1. 背景与问题

AI-PM 需要维护 Product 的长期功能目录。功能列表不只是某次需求或任务的清单：同一项产品能力会跨越多个 Goal、Requirement、Milestone、Project 和版本持续演进。

如果只把功能写在 Requirement 或 Task 中，功能本身的稳定身份、历史演进和跨工作追踪就会分散在不同记录里。因此，产品功能应具有独立的领域身份。

本决策只确认领域定位与核心语义，不代表数据库、API、UI 或迁移已经设计或实现。

## 2. 已确认决策

### 2.1 Product Function 是独立 Domain Object

Product Function（产品功能）纳入 AI-PM Domain Object，作为 Product 长期功能目录中的独立领域对象。

它表达产品提供或计划提供的业务能力，而不是一次性的工作请求、需求描述或执行任务。

示例：

- 客户管理
- 订单创建与维护
- 订单查询
- 库存管理
- 财务统计

Product Function 应拥有稳定身份，并能在产品生命周期中持续被引用和演进。

### 2.2 Product Function 与其他对象的边界

| 对象 | 核心语义 | 示例 |
|---|---|---|
| Product | 长期存在的软件产品 | 订单管理系统 |
| Product Function | 产品具备或计划具备的能力 | 订单查询 |
| Goal | 一次交由 AI-PM 接管、组织并最终完成的工作委托 | 为订单查询增加组合筛选 |
| Requirement | 为达成 Goal 或描述功能而需要满足的条件、行为和约束 | 支持按客户、日期、状态组合筛选 |
| Milestone | 阶段性目标交付点 | V1.1 |
| Work Item | 统一事项注册、关联和活动记录层中的领域事项入口 | 某项需求、Task 或 ADR 的统一索引 |
| Task | 可调度、执行、跟踪和验收的工作单元 | 实现组合查询 API |

这些对象不能互相替代：

- Function 说明“产品有什么能力”。
- Requirement 说明“能力或交付必须满足什么”。
- Goal 说明“这次委托要达成什么结果”。
- Work Item 提供跨领域事项的统一身份、关联和活动视图。
- Task 说明“具体执行什么工作”。

### 2.3 Product Function 与 Product

Product Function 属于 Product 的功能目录语义。

功能目录同时支持**目录分组（Grouping）**和**业务分解（Decomposition）**。两者必须作为不同语义的关系处理，不得因为界面上都呈现为层级，就将它们混为同一种父子关系。

#### 2.3.1 目录分组（Grouping）

目录分组用于组织、分类和展示 Function，例如按“交易能力”“客户能力”“财务能力”组织目录。

- 分组是目录组织与展示语义，不表示业务组成、依赖或实现关系。
- 一个 Function 可以出现在多个分组中，即允许多分类。
- 分组结构可以调整，不应决定 Function 的稳定身份或生命周期。
- 分组本身是否需要独立领域身份、是否允许嵌套，留待具体模型设计；本决策不要求引入通用分类引擎。

#### 2.3.2 业务分解（Decomposition）

业务分解表达一个较复杂的业务能力由哪些相对独立的子能力构成。例如：

- 订单管理
  - 订单创建
  - 订单修改
  - 订单查询

业务分解不是目录分类：

- 父 Function 表达一个较完整的业务能力；子 Function 表达可独立识别、引用和演进的组成能力。
- 子 Function 保持独立身份，可以单独关联 Goal、Requirement、Milestone、Work Item 和 Task。
- 同一个子 Function 可以被多个父 Function 复用；因此业务分解不强制采用严格树结构。
- 业务分解关系应采用有向无环图（DAG）语义，允许共享子 Function，但禁止形成循环分解。
- 业务分解只表达业务组成，不自动表示执行依赖、技术依赖、调用关系或组织汇报关系；这些关系如有需要，应分别建模。
- 父 Function 的状态、完成度或验收结果不能简单地由子 Function 自动继承或汇总。是否以及如何汇总，必须由后续业务规则明确，不能由分解关系本身推导。

#### 2.3.3 两类关系的边界

| 维度 | 目录分组 Grouping | 业务分解 Decomposition |
|---|---|---|
| 目的 | 分类、导航、展示 | 表达业务能力组成 |
| 是否表示业务组成 | 否 | 是 |
| 是否允许多对多 | 是 | 是，子 Function 可被多个父 Function 复用 |
| 是否约束 Function 身份 | 否 | 否，子 Function 保持独立身份 |
| 是否允许循环 | 分组规则待设计 | 不允许，必须保持 DAG |
| 是否自动继承状态 | 否 | 否 |

本决策确认上述语义边界和 DAG 原则，但不规定关系表结构、边类型字段、排序规则、版本策略或 UI 表现。

### 2.4 功能与工作之间采用多对多关联

不得假设以下关系是一对一或严格父子树：

- 一个 Goal 可以涉及多个 Product Function。
- 一个 Product Function 可以被多个 Goal 持续改进。
- 一个 Requirement 可以约束一个或多个 Function。
- 一个 Function 可以由多个 Requirement 描述或约束。
- 一个 Work Item 可以涉及多个 Function。
- 一个 Task 可以实现一个或多个 Function 的部分内容。
- 一个 Function 的交付可能跨越多个 Project 或 Milestone。

具体关联类型、方向、基数约束及权威归属需要在后续模型设计中明确。

## 3. AI-PM 对功能目录的维护方式

功能目录不是要求人类逐项手工维护的静态菜单。

初始目录可以来自：
- 人类录入的产品功能清单；
- AI 对现有需求、设计、代码和交付资料的分析；
- 已有产品文档或其他可信来源。

AI-PM 可以持续识别功能、提出新增或合并建议、发现重复或过时条目，并将 Goal、Requirement、Design、Task、交付证据与功能目录关联。

治理要求：
- AI 必须保留功能定义的来源和证据，区分已确认事实、推断和建议。
- 在授权范围内，AI 可以维护可逆、可审计的目录信息。
- 涉及业务含义、范围、兼容性或对外承诺的重大变更，遵循既有授权与确认边界。
- AI 不得仅凭代码符号或单次任务名称，就断言它们是正式的产品功能。
- 功能目录的更新不能替代 Requirement 的正式定义和验收，也不能直接改变 Product 的业务承诺。

## 4. 与现有 Work Item 模型的边界

PA-05 已确认采用“统一基础模型 + 独立领域对象”，并已将 Work Item 实现为领域对象注册表及关联、活动记录能力。

因此：
- Product Function 是独立领域对象；是否注册为 Work Item，以及注册粒度，留待具体领域设计确认。
- Work Item 不是 Product Function 的父容器，也不是 Goal / Contract 的工作包容器。
- 当前 Work Item 注册表不应被重新解释为包含多个 Task 的聚合对象。
- Requirement、Task、ADR 等领域对象仍保留自己的领域数据和生命周期。
- 不因新增 Product Function 就引入通用 Domain Object 引擎或通用关系配置引擎。

本决策不修改 PA-05 已确认的注册表形态、关系类型、活动记录或 Feed 规则。

## 5. 示例：功能的持续演进

以“订单查询”为例：

| 维度 | 示例 |
|---|---|
| Product Function | 订单查询 |
| Goal A | 首次交付订单查询能力 |
| Requirement A1 | 支持按订单编号查询 |
| Requirement A2 | 支持按客户和日期筛选 |
| Goal B | 提升订单查询效率 |
| Requirement B1 | 常用查询响应时间满足约定目标 |
| Milestone | V1.0 首次交付；V1.1 增强筛选；V2.0 性能优化 |
| Tasks | API 实现、前端筛选、索引优化、集成测试 |

订单查询这个 Function 持续存在；不同 Goal、Requirement、Milestone 和 Task 描述它在不同阶段的交付与演进。

## 6. 明确不在本决策范围内

以下事项不因 DM-01 自动获批：

1. Product Function 的数据库 Schema、ID 规则和迁移。
2. Grouping 与 Decomposition 的具体数据模型、API 和 UI。
3. Function 的 Key、名称、描述变更及历史版本机制。
4. Function 的目录分组体系、分解粒度、拆分/合并算法或通用分类引擎。
5. Function 与 Project、Repository、Code Symbol 的自动映射。
6. Function 是否作为 Work Item 注册，以及 Work Item 关系类型扩展。
7. Function 的权限、审批流程及现有数据迁移或回填。

现有 Product–Project 多对多关系保持不变。本决策不修改 Product 与 Project 的归属或关联模型。

## 7. 后续设计问题

后续领域设计应优先回答：

- 功能身份如何稳定，名称和描述变化是否保留版本或历史？
- Grouping 的身份、嵌套、排序和多分类如何表达？
- Decomposition 的关系方向、边语义、DAG 校验和变更历史如何表达？
- 父 Function 的状态、完成度和验收证据是否需要显式汇总规则？
- 如何区分正式功能、候选功能、技术组件和内部实现细节？
- AI 从需求、代码和运行证据识别功能时，如何表达置信度、来源和人工修正？
- 功能与 Requirement、Goal、Design、Milestone、Task 的关联由谁维护，何时需要人工确认？
- 多 Project 共同交付一个 Product Function 时，如何表达跨项目贡献和验收证据？

---

**结论：** Product Function 是 Product 的长期业务能力对象，应作为独立 Domain Object 建模。其目录支持多分类分组，业务组成关系支持共享子能力的 DAG 分解；两种关系语义独立。Function 连接产品能力与持续发生的工作，但不取代 Goal、Requirement、Work Item 或 Task。
