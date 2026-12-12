# PDO-03B — Product-scoped Planner Read Resolver 实施任务书

**状态：** READY FOR IMPLEMENTATION（仅本任务书范围；不授权合并 PR）  
**日期：** 2026-12-03  
**所属主线：** PDO-03 Planner Context & Evidence Architecture  
**前置审计：** PDO-03A（含本轮纠正）  
**目标仓库：** `luqizheng/ai-pm`

---

## 1. 任务目标

在不重建 Product / Product Membership / Product–Project Link 模型的前提下，为 AI-PM Planner Context Assembly 增加一个**可信、只读、单层的 Product-linked Project scope resolver**。

Planner 在 Project A 的可信项目上下文中工作时，可以读取与 A 通过同一有效 Product Link 直接关联的其他 Projects 的普通项目内容。此能力用于 Planner 的跨项目理解、知识复用和影响分析。

本任务不是重建 Product 域，不是新增通用 ACL 系统，也不是扩大 Task Agent 的写权限。

## 2. 已存在能力（必须复用）

以下运行时能力已存在，不得重复建设：

| 能力 | 当前实现 |
|---|---|
| Product 主体 | `core.product`，migration `0038_org_model_phase1.sql` |
| Product–Project N:M | `core.product_project_link`，migration `0038_org_model_phase1.sql` |
| Product Membership | `core.product_member`，migration `0040_product_membership.sql` |
| Link 撤回历史 | `withdrawn_at / withdrawn_by`，migration `0047_product_link_withdraw.sql` |
| Product / Link 应用服务 | `crates/pm-application/src/product.rs` |
| Product API | `apps/pm-api/src/products.rs` |
| 当前项目可见性 | `apps/pm-api/src/support.rs::project_visible / require_project_visible` |
| RetrievalPort | `crates/kb-pc-contracts/src/retrieval.rs` 与现有 PC/KB Retrieval 实现 |

特别注意：

- `delivery.task_product` 是 Task 的业务受益归属，不是 Project–Product Link，不得拿它解析 Project 共享范围。
- `core.product_member` 是 Product 治理成员身份，不是普通内容的逐对象 ACL；本 Planner 读取规则不得要求调用者逐个加入目标 Product Member 名单。
- `require_project_visible` 当前按 `core.project_member` 判断，并被多个 API 用于不同操作。不得简单删除或扩大该函数的语义。

## 3. Scope 解析规则

### 3.1 输入

解析器只接受可信应用上下文提供的：

- `tenant_id`
- `anchor_project_id`

二者必须来自已验证的 Task / Project / Conversation 执行上下文，不得由 LLM 检索计划或普通用户可控的任意目标列表决定。

### 3.2 解析算法

1. 将 anchor Project 自身纳入结果。
2. 查询 anchor Project 当前所有有效 Product Links：`core.product_project_link.withdrawn_at IS NULL`。
3. 通过这些 Product ID 查询同一租户内、也具有相同有效 Product Link 的直接关联 Projects。
4. 结果为 anchor Project + 所有直接共享至少一个 Product 的 sibling Projects。
5. 对目标 Project 排除 `status='deleted'` 的软删终态。
6. 返回排序稳定的 Project IDs、Product IDs 以及必要的 Link provenance（至少能追溯由哪个 Product / Link 纳入）。

逻辑关系：

```text
Anchor Project A
  ├─ active Link → Product P
  │                  ├─ active Link → Project B
  │                  └─ active Link → Project C
  └─ active Link → Product Q
                     └─ active Link → Project D

Planner scope = {A, B, C, D}
```

### 3.3 多 Product 与非传递约束

- Anchor Project 若关联多个 Product，按这些**直接关联的 Product**取 sibling Projects 并集。
- 不允许从 sibling Project 再沿其其他 Product Links 继续扩张。
- 不允许跨 Product 递归传播。
- 不能因 Project B 同时关联 Product R，就把只关联 R 的 Project E 纳入 A 的 scope，除非 A 自己也直接关联 R。
- 不需要 Product primary 标记；按实际有效 Link 关系计算。

### 3.4 Link / Project 生命周期

- Link 撤回（`withdrawn_at` 变为非空）后，下一次解析立即不再通过该 Link 纳入 sibling Project。
- 不使用历史 ended/withdrawn Link 授权。
- Product 处于暂停/归档等非执行态，不等于历史资料不可读；读取 scope 不得把执行门禁当成历史读取门禁。是否读取由有效 Link 和 Project 可读状态决定。
- Project Closed 的历史普通内容仍可读取；Project deleted 不可纳入。
- 不缓存长期授权结果；若短期缓存不可避免，必须有 Link 变更失效机制，并默认实时 DB 查询。

## 4. 权限边界

### 4.1 只读

本 scope 只允许 Planner 读取普通项目资料。它不授予：

- 修改其他 Project 的 Requirement / Design / ADR / Cognition / KB；
- 创建、修改、Ready、取消或验收其他 Project 的 Task；
- 操作其他 Project 的 Agent / Run / Budget / Repository；
- 修改 Product / Product Link；
- 代表用户批准、确认或发布知识。

写操作仍走现有领域授权、Project/Product Gate 和人工审批门。

### 4.2 与现有 Project 可见性函数分离

- 不得将 `require_project_visible` 简单改成“同 Product 即可见”，因为该函数被多个写操作和操作权限入口复用。
- 新增明确命名的只读 Planner scope API，例如 `resolve_planner_project_read_scope`；名称可按仓库风格调整，但必须表达只读用途。
- Planner Context Assembly 通过该服务获得允许读取的 Project 集合，再将该集合传给 PC/KB/ProjC/Conversation 等 source adapters。
- LLM retrieval planner 只能在可信解析器给出的 Project 集合内提出查询；它不能自行扩大 Project / Product 范围。

### 4.3 Product Membership 不作为内容 ACL

- 不检查调用者是否是每一个 sibling Product 的 `core.product_member`。
- Product Membership 仍服务于 Product 治理和日常决策资格，不与 Planner 普通内容读取资格混为一谈。
- 当前 Project 的入口身份仍由已有可信 Task/Project/Conversation 上下文保证；本任务不重写人类 Project 入口授权模型。

### 4.4 敏感内容

本任务只扩展普通项目内容读取范围：

- Password、Token、API Key、私钥、账号凭据等绝不能进入 Planner Context。
- 敏感配置只允许返回专门敏感页面的导航 URL；JWT 在目标页面/后端验证，不放入 Chat、Prompt、URL query 或 Manifest。
- 不得把 P4-09 PROPOSED 敏感区草案误作完整已冻结 ACL 模型。
- 通用 Chat ingress / persistence / prompt secret-exclusion gate 由 PDO-03C 独立实现；PDO-03B 不得声称已解决该安全缺口。
- 各知识域原有的发布、确认、撤回、版本和可见性状态仍须遵守；“普通内容共享”不绕过领域治理。

## 5. Source Adapter 接入要求

解析器只解决 Project scope，不复制各领域数据。

Planner Context Assembly 应复用现有服务并为每条 Evidence 保留：

- `source_domain`：PC / ProjC / KB / Requirement / Design / ADR / Task / Conversation / Repository 等；
- `source_project_id`；
- `product_scope_ids` 或可追溯 Link provenance；
- 对象 ID、revision/version、原生状态；
- authority owner、provenance、visibility / governance state。

当前 RetrievalPort 的 `RetrievalCaller` / `ValidatedPlan` 以单 Project 为范围。实施者可选择：
1. 对 resolver 返回的每个 Project 调用现有 Project-scoped RetrievalPort，再合并 Evidence；或
2. 为内部 Planner 增加显式的多 Project validated scope。

无论选择哪种方式：
- 必须在可信应用层先解析并固定 Project 集合；
- 不允许把 LLM 输出的 Project ID 直接当作授权范围；
- REST 的用户 Project 可见性检查不得被静默绕过；
- 内部 Planner read adapter 必须与公开写 API 分离；
- 同一 Evidence 不因多条 Link 重复输出，需稳定去重并保留 provenance。

Conversation 特别要求：

- 允许读取 scope 内的普通 Project Conversation 内容，包括其他 Project 的项目对话内容。
- 不能把用户个人会话、无 Project 归属的会话或其他 Product 的会话纳入。
- 当前 Conversation Message 的 `principal_id` owner-private 限制需在 PDO-03C 明确调整；PDO-03B 可定义 adapter contract，但不得用绕过 SQL 条件的临时做法上线。
- 原始聊天记录不自动晋升为 PC / ProjC / KB 正式知识。

## 6. 实施范围

### 必须交付

1. `pm-application` 中的只读 Product-linked Project scope resolver（或等价端口 + infrastructure 实现）。
2. Planner Context Assembly 使用该 resolver，不接受模型自行扩大 scope。
3. RetrievalPort / PC / KB 的内部多 Project 聚合接线（如本 PR 能安全完成）；若 Conversation/secret gate 尚未完成，明确标注不可完整上线。
4. 对 Evidence source Project / Product Link provenance 的保留。
5. 单元 / 集成测试。
6. 本任务实现报告，列出所有 read path 接入范围和未覆盖项。

### 明确不做

- 不新建 Product / Product Member / Product Link 表。
- 不新增 Migration；除非审计证明现有 Link 模型无法满足本任务，且先提交独立设计说明。
- 不改 Product Owner / Member 角色。
- 不改 Product 生命周期。
- 不重写全局 `project_visible` / `require_project_visible`。
- 不赋予跨 Project 写入权限。
- 不实现通用 ACL 矩阵。
- 不把 PC-P / PC-J / ProjC 合并。
- 不创建新的 Memory / Evidence / Cognition subsystem。
- 不将 Task→Product Link 当作 Project scope。

## 7. 验收测试

### Scope 解析

1. A、B 同时 active-linked 到 Product P：A 的 Planner scope 包含 B。
2. A linked P，B linked P + Q，C 只 linked Q：A 的 scope 包含 B，但不包含 C（证明不递归）。
3. A linked P、B linked Q：B 不进入 A 的 scope。
4. A linked P、B linked P，但 B 的 Link withdrawn：B 不进入 A 的 scope。
5. A 没有有效 Product Link：scope 仅包含 A。
6. A linked P、B linked P，但 B 已 deleted：B 不进入 scope。
7. Link withdrawn 后立即重新解析：不再包含原 sibling Project。
8. 跨 Tenant 的伪造 Link / Project ID 不得扩大 scope；数据库同租户事实必须在查询中验证。

### 读取与授权

9. Planner 从 A 的可信上下文读取 B 的普通 PC / ProjC / KB / formal project records。
10. 每条 Evidence 保留 B 为 source_project_id，不伪装成 A 的认知。
11. Product Member 身份不作为逐项目内容 ACL；不要求同一用户加入每个 sibling Product Member 名单。
12. Planner scope 只能用于读取；尝试通过该 scope 修改 B 的对象仍被现有写授权拒绝。
13. LLM 计划中注入未授权 Project ID 时，执行层拒绝。
14. 不把其他 Product 的非共享 Project 纳入。
15. 不通过 sibling Project 的第二个 Product 进行传递扩张。
16. Product 暂停/归档不阻止历史普通内容读取；执行 Gate 仍独立阻止相应 Run / Task 写入。
17. Project Closed 的普通历史内容可读，Project deleted 不可读。
18. 敏感凭据样例不出现在 Context Bundle、Prompt、Evidence 摘要和常规日志（与 PDO-03C gate 联合验收）。

### 回归

19. 现有 `require_project_visible` 的原有成员可见性测试不回归。
20. 现有写操作、Project Gate、Product Gate、D4/D5 和权限测试不回归。
21. RetrievalPort 原有单 Project 查询行为保持兼容。
22. 无 Product Link 的独立 Project 行为保持原样。

## 8. 实施顺序

1. 先实现并测试 resolver，独立于 LLM。
2. 为 Planner Context Assembly 注入可信 resolver。
3. 为 PC/KB RetrievalPort 接入多 Project 聚合。
4. 接入 ProjC / formal objects / Conversation adapters。
5. 做 scope 与权限边界测试。
6. 与 PDO-03C secret exclusion gate 集成后才允许启用生产 Planner Context 扩展。
7. 输出独立复审包；不得自行合并 PR。

## 9. 当前代码事实与风险提醒

- Product / Product–Project Link 的数据库模型、CRUD API 和应用服务已经存在；不要再创建一次。
- `apps/pm-api/src/support.rs::project_visible` 仍只按 `core.project_member` 判断；它不是 Product-aware resolver。
- RetrievalPort 当前只绑定单个 Project，内部 cross-project traversal 默认拒绝。
- Conversation Message evidence 当前有 principal-owner 检查。
- Product 执行生命周期已由后续 PA-07 扩展为 `normal / suspended / resuming / archived`（migration 0044）；本任务只处理历史读取 scope，不重写 Product lifecycle。
- Product Link 的有效性以 `withdrawn_at IS NULL` 为准（migration 0047），不要把旧 P4-02 的 ended 状态名机械照搬到现行 SQL。
- 当前 `core.product_member` 与 `delivery.task_product` 都不是 Project content read-scope 的替代品。

## 10. 完成定义

- Resolver 的 scope 规则有可审计测试；
- Planner 只从可信 scope 读取；
- 所有 Evidence 都保留 source Project / domain / revision / Link provenance；
- 不改变写授权；
- 无新增 Product 数据模型或 migration；
- 所有未接入 source / security gate 如实列为 blocker；
- PR 保持 Draft，等待独立复审与用户后续授权。
