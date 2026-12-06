# PC（Product Cognition）文档格式规范 V1

> 状态：供评审的领域规范草案  
> 上位规范：[Markdown 内容基础规范 V1](./markdown-content-contract-v1.md)  
> 领域：PC（Product Cognition，产品认知）

## 1. 目标与边界

PC 用于表达对产品及其业务的结构化认知，例如产品身份、产品愿景、业务规则、业务流程、产品决策及其关系。

**PC = Product Cognition。** Product Cognition 是 PC 的全称，不是额外的第四个领域。

PC 是独立业务领域。其对象类型、模板、Proposal、Revision、Version、证据、关系、审批和发布均服从 PC 自身的领域模型与正式协议。

## 2. 模板选择

1. PC 文档模板必须与 PC 受控对象类型对应。
2. 对象类型登记的 `doc_template_key` 是模板选择依据；不得仅按文件名或 Agent 自由发挥选择模板。
3. 模板字段及章节应与 PC 领域模型、对象类型和治理级别保持一致。
4. 不同对象类型不强求使用同一套章节；例如产品愿景、业务规则和产品决策的正文结构应允许不同。
5. 模板变更属于 PC 领域变更，应单独评审，不由通用 Markdown 规范隐式改变。

## 3. V1 首批模板资产

首批启用模板的对象类型及模板键如下：

| PC 对象类型 | `doc_template_key` | 模板文件 |
|---|---|---|
| `product_profile` | `product-profile` | [product-profile.md](./templates/pc/product-profile.md) |
| `product_vision` | `product-vision` | [product-vision.md](./templates/pc/product-vision.md) |
| `business_rule` | `business-rule` | [business-rule.md](./templates/pc/business-rule.md) |
| `product_decision` | `product-decision` | [product-decision.md](./templates/pc/product-decision.md) |

`business_process` 暂不配置模板，作为后续批次评估。其他未配置 `doc_template_key` 的对象继续使用自由 Markdown；已废弃的 snapshot 类型不纳入模板注册。

PC 应用层提供显式模板结构校验能力：按对象类型读取字典中的 `doc_template_key`，并检查模板必需章节。**V1 不在通用草稿写入入口强制执行该校验**；调用方可在模板适配完成后显式调用。模板结构校验不判断内容真实性、证据有效性或审批状态，也不改变人工确认与发布门禁。

## 3. 推荐章节内容

以下仅作为模板设计的内容参考，不替代现有对象类型模板，也不要求每个 PC 对象都包含全部章节：

| 内容 | 适用对象示例 |
|---|---|
| 产品/业务背景与目标 | product_profile、product_vision |
| 核心陈述与范围 | 各类认知对象 |
| 用户、角色与使用场景 | 产品能力、业务流程 |
| 业务规则与约束 | business_rule、business_process |
| 决策背景、候选方案与理由 | product_decision |
| 与其他产品认知对象的关系 | 由 PC Relationship 模型表达 |
| 证据、来源与适用范围 | 各类认知对象 |
| 假设、冲突与待确认事项 | 各类认知对象 |

## 4. 正文表达纪律

- 将产品事实、客户明确表达、业务规则、分析推断和建议区分开。
- 不把未经确认的 Agent 分析写成已确认产品事实。
- 需求、业务规则、产品愿景和产品决策之间应保持语义区分；不要为了方便而把所有内容塞进一个大文档。
- 关系应通过 PC 既有 Relationship 模型表达，不以正文中的自由文本列表取代结构化关系。
- 引用 KB 或 ProjC 内容时，应使用 PC 认可的来源/证据引用机制，不直接复制并声称拥有对方内容。

## 5. 证据与来源

证据应支持具体的产品认知陈述。客户原话、访谈记录、需求资料、KB 文档、项目观察等来源应按 PC 已有来源类型和证据模型登记。

正文可以解释证据与结论之间的关系，但不能代替来源登记，也不能自行改变证据的验证状态。

## 6. 生命周期纪律

- Agent 可以按 PC 现有规则创建草稿和 Proposal。
- 人工确认、审批级别、Proposal 状态及正式 Version 发布必须遵循 PC 既有治理流程。
- Markdown 中的“已批准”“正式版本”等文字不构成审批或发布动作。
- 不允许通过直接编辑 Markdown 绕过 PC 服务的领域规则。

## 7. 不在本规范范围内

- PC 对象类型字典、`doc_template_key` 的具体数据库定义。
- Proposal / Approval / Revision / Version 状态机。
- PC-Git 与 PostgreSQL 的正文权威及一致性协议。
- PC-Service 的 API、权限和服务部署边界。
