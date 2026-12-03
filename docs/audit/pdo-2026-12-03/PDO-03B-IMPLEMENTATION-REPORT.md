# PDO-03B 实施报告 — Product-scoped Planner Read Resolver

| 项目 | 内容 |
|---|---|
| 日期 | 2026-12-03 |
| 分支 | `feat/pdo-03b-product-planner-read-scope`（自 master `38da0846` 切出） |
| 任务书 | `docs/architecture/PDO-03B-PRODUCT-SCOPED-PLANNER-READ-RESOLVER-TASK.md` |
| 上位设计 | PDO-03 §19（Planner read scope）、PDO-03A（修正后审计） |
| 状态 | 实施完成 + FIX1 安全边界修复完成，等待第二轮独立复审；PR 保持 Draft |
| 性质 | 应用层只读能力；**无 Migration、无契约 crate 变更、无新 REST 端点、无写授权变化** |

---

## 1. 交付物总览

### 1.1 Scope Resolver（新增 `crates/pm-application/src/planner_scope.rs`）

- 入口：`resolve_planner_project_read_scope(pool, tenant_id, anchor_project_id) -> PlannerProjectReadScope`
- 语义：
  - 输入只接受可信应用上下文（tenant + anchor）；anchor 事实（存在 / 同租户 /
    非 `deleted`）在 resolver 内核验，不成立一律 `NotFound`（不泄漏存在性）；
  - 单层展开：anchor 的有效 Product Links（`withdrawn_at IS NULL`，migration
    0047 语义）→ 这些 Product 下同租户的直接关联 Projects；**不从 sibling 的
    其他 Product 继续扩张**（子查询锚定 anchor 的 project_id）；
  - 排除 `status='deleted'`（0062 软删终态）；`closed` / Product `suspended /
    resuming / archived` 不拦历史读取；
  - 租户硬约束双层：`l.tenant_id = $2` + join 双端 `pr.tenant_id = l.tenant_id`
    （伪造跨租户 Link 行被 join 排除）；
  - 结果稳定排序 `(project code, project id)`；anchor 恒在（无 Product Link 时
    仅返回自身、provenance 空集）；
  - 每个成员保留 Link provenance（`link_id / product_id / product_key /
    product_name / linked_at`）；多共同 Product 归并为单 entry 多 provenance；
  - `PlannerProjectReadScope` 只能由数据库事实解析构造（外部不可手造），提供
    `contains / project_ids / provenance_of` 只读判据。
- 无缓存：每次实时查询，Link 撤回后下一次解析立即生效。

### 1.2 检索层可信 scope 入口（修改 `retrieval/validator.rs`、`retrieval/service.rs`）

- `validator::validate_for_planner_scope(pool, plan, caller, scope)`：与单
  Project 校验共用同一契约纯函数 `kb_pc_contracts::retrieval::validate_plan`；
  唯一差异是 ①（成员可见性）的 IO 事实改由**可信 scope 成员资格**供给，其余
  ②~⑥（跨域、历史、关系白名单、预算、敏感钩子、查询安全）完全一致。
  纵深防御：caller 租户/项目与 scope 不符 → ① 拒绝。
- `RetrievalServiceLive::query_for_planner_scope(query, caller, scope)`：
  - caller 上下文（tenant/project）必须与 scope 一致，否则整体 `Forbidden`；
  - 计划只构建一次（LLM 或确定性降级）；**计划级校验先在 anchor 过一次**，
    恶意/不合规计划整体拒绝（与单 Project `query()` 同语义，不静默降级）；
  - scope 内逐 Project 用同一计划走 `validate_for_planner_scope` → 同一
    `execute_channels` 执行（未经校验的计划仍无法进入执行层；单个 Project 校验
    失败仅可能来自解析后并发撤回等竞态，跳过并记录 `projects_skipped`）；
  - 全部通道命中合并后做一次 RRF 融合 + 组装（跨 Project 同池排序；去重键
    `domain|source_id|revision|locator` 为对象级 UUID，跨 Project 不可能碰撞，
    来源 `project_id` 不丢）；
  - relationship 遍历 V1 仅在 anchor 执行，sibling 遍历以缺口码
    `planner_scope_traversal_anchor_only` 显式记录（随 PDO-03D 设计）。

### 1.3 Planner Context Assembly（新增 `crates/pm-application/src/planner_context.rs`）

- 入口：`assemble_planner_context(pool, tenant_id, anchor_project_id, principal_id, query, planner)`
- 产物 `PlannerContextBundle`：
  - `scope`（可信范围）；`evidence`（跨 Project 检索证据，逐条附
    `product_links` provenance；`RetrievalEvidence` 原生保留 `source_domain` /
    `source_id` / `revision_id` / `authority_status` / `project_id`）；
  - `formal_records`：scope 内各 Project 的需求/设计/ADR/任务**元数据快照**
    （id/code/title/revision/原生治理状态，行数上限 20/10/10/10；不含正文——
    正文权威在 Markdown+Git 与显式附加对象，与 pm-ai `project_records` 同一
    知识边界）；
  - `unavailable_domains`：显式披露未接入域（见 §3）；
  - `secret_gate_status`：固定 `pending_pdo_03c`。
- 模块内静态测试：全部 SQL 常量无凭据列 / Provider 表 / token 引用。

### 1.4 修改文件清单

| 文件 | 变更 |
|---|---|
| `crates/pm-application/src/planner_scope.rs` | **新增**（~250 行）：resolver + DTO |
| `crates/pm-application/src/planner_context.rs` | **新增**（~380 行）：Assembly + formal records adapter + 敏感 SQL 静态测试 |
| `crates/pm-application/src/retrieval/validator.rs` | 修改：抽出 `collect_scope_independent_inputs` 共用事实收集；新增 `validate_for_planner_scope` |
| `crates/pm-application/src/retrieval/service.rs` | 修改：新增 `PlannerScopeQuery` 与 `query_for_planner_scope`（既有 `query` / `RetrievalPort` 实现未动） |
| `crates/pm-application/src/lib.rs` | 修改：注册两个新模块 |
| `crates/pm-application/tests/planner_scope.rs` | **新增**：scope 矩阵 10 用例 |
| `crates/pm-application/tests/planner_context.rs` | **新增**：聚合/provenance/越界/敏感 7 用例 |
| `apps/pm-api/tests/planner_scope_boundary.rs` | **新增**：REST 边界回归 1 用例（5 组断言） |
| `docs/audit/pdo-2026-12-03/PDO-03B-IMPLEMENTATION-REPORT.md` | **新增**：本报告 |

统计：修改 4 文件（+200 行），新增 6 文件。**Migration 变更：无**（复用
0038/0040/0044/0047/0062 既有模型；未新增任何表/列/约束）。**契约 crate
（kb-pc-contracts）零改动**——provenance 包裹在 Assembly 层 DTO，公开检索
wire 形状不变。

## 2. 测试结果

环境：本机开发库 `postgres://aipm:aipm@127.0.0.1:16433/aipm`（127.0.0.1 直连，
AGENTS 规则 3）；`cargo test`（nextest 混跑会触发重编，本批统一 cargo test）。

### 2.1 新增测试（18 + 4 模块内 = 22，全绿）

**`tests/planner_scope.rs`（10/10）**——任务书 §7 Scope 解析 1~11 全覆盖：

| 用例 | 验收映射 |
|---|---|
| `real_crud_link_drives_scope` | 1/4/7：真实 `create_product_link`/`end_product_link` CRUD 与 resolver 联动；撤回即出 scope；provenance 记录 Link ID |
| `scope_is_not_transitive_through_sibling_products` | 2：A→P、B→P+Q、C→Q ⇒ {A,B}，无 C |
| `different_products_do_not_expand_scope` | 3：不同 Product 不纳入 |
| `anchor_without_links_returns_only_itself` | 5：无 Link 仅自身 |
| `lifecycle_filters_deleted_but_keeps_closed` | 6/9：deleted 排除、closed 纳入且保留原生状态 |
| `cross_tenant_projects_and_forged_links_excluded` | 7：跨租户完整链 + 伪造同租户 ID Link（tenant 列与 project 租户不符）均排除 |
| `multiple_shared_products_merge_provenance` | 8：不重复、provenance 双条不丢 |
| `product_lifecycle_does_not_break_read_scope` | 10：suspended/resuming/archived 不破坏历史读取 |
| `anchor_fact_failures_are_not_found` | 11：不存在/跨租户/deleted anchor → NotFound |
| `scope_ordering_is_stable` | 稳定排序 |

**`tests/planner_context.rs`（7/7）**——任务书 §7 读取与授权 9/10/13/14 + 敏感 18：

| 用例 | 验证点 |
|---|---|
| `assembles_sibling_pc_and_formal_records_with_provenance` | sibling PC 证据带 `project_id=B` + Product provenance；B 与 A 的正式记录齐备；Conversation/ProjC 显式不可用披露 |
| `out_of_scope_content_never_entered` | E（只共享 B 的另一 Product）内容绝不进入检索/记录 |
| `forged_project_ids_are_rejected_by_scope_validation` | caller-scope 不一致整体拒绝；scope 外项目不被查询；**单 Project 公开 `query` 对非成员 sibling 仍拒绝**（15 不回归） |
| `dedup_keeps_source_projects` | 同 key 对象跨 Project 不互相吞并 |
| `deleted_sibling_content_excluded_from_bundle` | deleted sibling 内容零泄漏 |
| `missing_anchor_is_not_found` | NotFound 语义 |
| `malicious_llm_plan_rejected_in_scope_path` | LLM 注入 SQL 串 → 计划校验整体拒绝（与单 Project 同语义） |

**`apps/pm-api/tests/planner_scope_boundary.rs`（1/1）**——REST 边界回归（任务书 11/12/15/16/21）：
同 Product 不扩大公开 API：sibling 读 404 / sibling 写 404 / 公开检索 sibling
404 / anchor 检索 200（deterministic fallback）/ anchor 写 201。

**模块内单元测试（4/4）**：provenance 合并纯逻辑、scope 判据、formal-record
SQL 常量凭据扫描、Conversation/Secret-Gate 不可用口径。

### 2.2 回归测试（定向全绿）

| 套件 | 结果 |
|---|---|
| `retrieval_service` / `retrieval_negative_matrix` / `retrieval_traversal`（6+9+9） | 24/24 绿 |
| `retrieval_index` / `retrieval_corpus_smoke`（6+2） | 8/8 绿 |
| `task_traceability` / `task_product_acceptance`（11+1，含 Link CRUD 复用） | 12/12 绿 |
| pm-api `org_model_phase1` / `product_domain` / `visibility` / `project_archive` / `tenant_isolation`（7+12+8+1+3） | 31/31 绿 |

全量回归（`pm-api + pm-application + pm-infrastructure + pm-mcp`，
`-- --skip q10`，AGENTS 规则 6）已完成：cargo 最终汇总**仅 1 个目标失败**
`pm-api --test team_onboarding_qa`——该目标与本次改动域（planner/retrieval/
product link）无交集，单跑复核 **34/34 全绿**，定性为多包并行 DB 资源竞争
flaky（与 Q10 类同类现象，AGENTS 规则 6 记录在案）；其余全部目标通过，
无任何与本次改动相关的失败。

### 2.3 格式与 Lint

- `rustfmt`：本次全部改动文件已格式化（`cargo fmt --check` 仅剩
  `crates/pm-ai/src/lib.rs` 两处 **HEAD 存量漂移**，本分支未触碰该文件）。
- `cargo clippy --profile clippy --all-targets`：新增/修改代码 **0 告警**
  （复杂元组类型以 `FormalRecordRow` 别名修复）；`pc/proposal.rs:1880` 一处
  needless_borrow 为存量告警。

## 3. 接入范围与未覆盖项（如实披露）

| 域 | 状态 | 说明 |
|---|---|---|
| PC / KB（RetrievalPort 通道） | **已接入** | scope 内逐 Project 复用既有通道，聚合 + provenance |
| Requirement / Design / ADR / Task（正式记录） | **已接入（元数据级）** | code/title/revision/原生状态快照；不含正文 |
| Conversation | **未接入（ blocker 归 PDO-03C）** | 现有读取路径 principal-owner 私有（`ai.conversation.principal_id` / `discussion_memory::resolve_refs` owner 检查），本任务**未触碰**任何 owner SQL 条件；bundle 显式 `pdo_03c_pending` |
| ProjC | **未接入（归 PDO-03D）** | 现有 ProjC surface 是治理写链，无跨 Project 只读读面可复用；显式 `no_read_surface_pdo_03d` |
| Repository facts | **未接入（归 PDO-03D）** | `repo_facts` 为 clone 型重读，接入方式待证据聚合设计 |
| 通用 Secret Exclusion Gate | **未实施（归 PDO-03C）** | 本任务不声称解决；`secret_gate_status="pending_pdo_03c"`；formal-record 快照只投影元数据、模块 SQL 通过凭据扫描测试 |

## 4. 权限与安全检查结论

1. **不改变任何现有写授权**：`project_visible` / `require_project_visible`
   未动（REST 边界测试证明 sibling 读写仍 404）；scope resolver 与聚合入口
   均为只读 SELECT；无新增 REST 端点。
2. **LLM 无法扩大范围**：`RetrievalPlan` 契约类型无 project 维度字段（结构性
   保证）；执行前由 `validate_for_planner_scope` 按可信 scope 确定性裁决；
   恶意计划整体拒绝。`PlannerProjectReadScope` 仅能由 resolver 构造。
3. **Product Membership 未被用作内容 ACL**：resolver 不查 `core.product_member`
   （governance 身份与内容读取资格未混淆）。
4. **`delivery.task_product` 未被误用**：resolver 仅走 `core.product_project_link`。
5. **敏感信息安全**：新 SQL 零凭据列/表引用（静态扫描测试）；快照仅元数据；
   bundle 固定声明 `pending_pdo_03c`。**部署含义**：在 PDO-03C 完成通用
   ingress/prompt secret-exclusion 前，不得在生产启用完整 Planner Context
   扩展读取（本 PR 未接入任何生产调用点）。
6. **P4-PA OPEN-6 未被重写**：本任务只建立 Planner 内部读 scope，公开用户
   可见性模型原样。

## 5. 实施期决策记录

1. **计划级校验拒绝（不降级）**：恶意计划在 scope 路径与单 Project 路径同语义
   整体拒绝（`retrieval plan rejected`），不做静默降级——与 RT-026 既有验收
   口径一致。
2. **scope 内单 Project 校验失败 → 跳过并记录**：正常情况下校验事实与 anchor
   一次校验完全一致，失败仅可能来自解析后并发 Link 撤回；跳过不放大授权。
3. **relationship 遍历仅 anchor**：跨 Project 结构化遍历边界属 PDO-03D 证据
   聚合设计，以缺口码显式披露而非静默收缩。
4. **正式记录投影元数据级**：正文不复制进 Planner bundle（知识边界同
   pm-ai project_records）；正文获取沿 RetrievalPort（PC/KB）或后续
   PDO-03D 显式 adapter。
5. **fmt 存量漂移不修**：`crates/pm-ai/src/lib.rs` 两处漂移为 HEAD 存量
   （master `38da0846` 即如此），与本分支无关，不顺手改动以保持 diff 面
   最小（PA-08 记忆：fmt reorder_modules 有 catch-22 历史）。

## 6. 未完成事项与风险

- **PDO-03C**（Conversation 共享 + 通用 Secret Gate）未实施——Planner 完整
  上线的前置阻断条件；本 bundle 已按口径显式声明。
- **PDO-03D**（Evidence Envelope / Context Bundle 完整聚合、ProjC / Repository
  adapter、sibling traversal）待后续任务。
- **调用点未接线**：本 PR 只提供 resolver + assembly 能力层，未在任何
  REST / MCP / Planner 编排处调用（生产启用需显式接线 + PDO-03C gate 完成）。
- **性能**：scope 内逐 Project 串行查询（无缓存）；Product Link 规模大时需
  PDO-03D 评估批量化/预算裁剪。
- 存量问题（非本分支引入）：`crates/pm-ai/src/lib.rs` fmt 漂移；
  `pc/proposal.rs:1880` clippy needless_borrow。

## 7. 完成定义核对（任务书 §10）

| 要求 | 状态 |
|---|---|
| Resolver scope 规则可审计测试 | ✅ 10 用例矩阵 |
| Planner 只从可信 scope 读取 | ✅ 私有构造 + 校验层裁决 + 越界测试 |
| Evidence 保留 source Project / domain / revision / Link provenance | ✅ 去重不丢（测试覆盖） |
| 不改变写授权 | ✅ REST 边界回归 |
| 无新增 Product 数据模型 / Migration | ✅ 零 Migration、零契约变更 |
| 未接入 source / security gate 如实列为 blocker | ✅ §3 表 + bundle 字段 |
| PR 保持 Draft 等独立复审 | ✅（见 PR 描述） |

**结论：READY FOR INDEPENDENT REVIEW（限本任务书范围）。**

---

## 附录 A — FIX1 安全边界修复附记（2026-12-03，第二轮复审前）

第一轮独立审查的三个问题已修复，逐项记录见
`PDO-03B-FIX1-REVIEW-REMEDIATION.md`。摘要：

| 项 | 修复 | 测试证据 |
|---|---|---|
| FIX1-01 租户一致性 | `SQL_SCOPE_LINKS` 三端租户核对（新增 `p.tenant_id = l.tenant_id`）；不引入 Migration，DB 层残留限制如实声明 | 新增 4 用例组合矩阵（组合 B/C/D + 叠加）+ 既有 10 用例全绿 |
| FIX1-02 Scope 封装 | `PlannerProjectReadScope` / `PlannerScopeProject` 关键字段私有 + 只读 getter；唯一构造点 = resolver | 3 个 compile_fail doctest + 1 正例（`cargo test --doc` 4/4）；E0451/E0616 错误码人工复核 |
| FIX1-03 授权入口 | `assemble_planner_context` 装配前核验 anchor 成员资格（复用 `require_project_visible` 同一谓词，非成员 NotFound） | 新增未授权/跨租户/普通成员 3 断言用例；生产调用点接线未发生（如实保留） |

FIX1 后验证：planner_scope 14/14、planner_context 8/8、doctest 4/4、pm-api
边界 1/1、定向回归 15 目标 98 用例全绿；fmt 改动面干净（pm-ai 存量漂移未触碰）；
clippy 新改代码 0 告警；四包全量回归（逐包串行，`-- --skip q10`）：**1617 用例全绿、零失败、
零 flake**：

| 包 | 结果 |
|---|---|
| `pm-api` | 533 passed / 0 failed |
| `pm-application` | 918 passed / 0 failed |
| `pm-infrastructure` | 134 passed / 0 failed |
| `pm-mcp` | 32 passed / 0 failed |

（上一轮全量中并行竞争 flake 的
`team_onboarding_qa` 本轮串行跑 34/34 直接绿；无任何失败目标，无需复跑。）

### FIX1 附记：GitHub Actions `public-registry-build` 失败调查

**与本 PR 变更无关（master 既有状态）。** 失败步骤校验 4 个 digua crate 从
crates.io 解析，但基点 master `38da0846` 的 Cargo.lock 已将 digua_* 指向内网
kellnr（`sparse+http://192.168.2.12:16444`，v1.9.0；引入链 0764df37 → 9018b816
→ e0ae5007，全部先于本分支）；本分支未触碰 Cargo.lock，本地同逻辑 grep 独立
复现同样失败。修复方向（PA-08 校验步骤按内网 registry 拓扑更新或 digua_*
重发 crates.io）超出本任务范围，仅报告不实施。详见 FIX1 记录文档 §CI。

---

## 附录 B — FIX2 附记：执行入口授权闭环与 PR 范围整理（2026-12-03，第三轮复审前）

第二轮独立审查的修复逐项记录见
`PDO-03B-FIX2-REVIEW-REMEDIATION.md`。摘要：

| 项 | 修复 | 测试证据 | 状态 |
|---|---|---|---|
| FIX2-01 执行入口授权绕过 | `query_for_planner_scope` 第 ⓪ 步（先于 build_plan/LLM 与一切数据访问）经**单源** `planner_scope::assert_anchor_project_entry` 核验 anchor 成员资格（`require_project_visible` 同谓词）；Assembly 改为委托同一单源——两入口同谓词同口径；sibling 读取仍只凭 Product Link，不要求 sibling 成员 | 3 新用例：非成员 NotFound + **SpyPlanner 计数=0**（证明 LLM 未执行）、跨租户/deleted 竞态 NotFound、anchor 成员非 sibling 成员读 sibling + scope 外不可达 + 对称性对照 | 已解决；Caller 来源可信性为契约层公开类型的架构限制（已如实报告） |
| FIX2-03 无关前端隔离 | 调查确认 4 前端文件 = 独立提交 `457fd673`（并行会话推送，与 PDO-03B 零依赖）；已建保留分支 `feat/frontend-repo-confirm-dialog` | **从 PR #24 移除需重写已发布历史 + force push**（并行会话活跃、FIX SHA 作废）——按任务书禁令停止，未执行；最终隔离留待所有者授权执行 rebase | **未完成隔离（如实记录）**：PR 含 4 前端 + 10 PDO-03B 文件 |
| FIX2-04 错误码 | 实测外部读私有字段 = `E0616`（非 E0609）；`planner_scope.rs` 注释已统一 | 临时集成测试实取错误码（已删）；doctest 4/4 | 已解决 |

### CI 重核验（本轮全证据重取，含基线比对）

- base（`38da0846`）与 HEAD（`03b3ba43`）Cargo.lock 的 digua_* 均指内网
  kellnr；`git log 38da0846..HEAD -- Cargo.lock` = 0 提交（PR 未触碰）。
- **决定性新证据：master 自身 PA-08 run `47022787699`（base commit，早于本
  PR 首个 run）4 job 全 failure，失败原因逐字相同**（`Failed to connect to
  192.168.2.12:16444` + crates.io `transfer too slow`）——全部 CI 失败为
  基线环境问题，与本 PR 代码无关。
- 本轮在 FIX2 提交 HEAD `eb142eff` 上重跑四包逐包全量（`-- --skip q10`，逐包串行）：
  **1620 用例全绿、零失败、零 flake**（pm-api 533 / pm-application 921 /
  pm-infrastructure 134 / pm-mcp 32）——无失败目标，无需复跑。

---

## 附录 C — FIX3 附记：NotFound 错误语义一致性（2026-12-03，第四轮复审前）

第三轮独立审查 P2 发现的修复；逐项记录见
`PDO-03B-FIX2-REVIEW-REMEDIATION.md` §FIX3。不改变授权体系、FIX2 实现与
PDO-03B 访问范围。

| 项 | 修复 | 测试证据 | 状态 |
|---|---|---|---|
| FIX3-01 错误转换 | `From<RetrievalError> for PlannerContextError` 的 `NotFound` 分支不再折叠成 `Forbidden`（→ `PlannerContextError::NotFound`，与两入口统一 NotFound 口径一致）；Forbidden / Invalid（既有映射，全仓零构造点）/ Db 保留不变 | 四分支纯转换测试 + 全仓其他转换路径审查（`PlannerScopeError` 两跳转换与 REST `map_error` 均正确，无其他 `From<RetrievalError>` 实现） | 已解决 |
| FIX3-02 并发删除竞态 | scope 在 anchor 存活时解析 → anchor 删除 → Retrieval 入口重核验 NotFound（**SpyPlanner=0**：LLM/通道/sibling 读取未发生）→ 生产 `?` 所用同一 `From` 转换 → Assembly 最终语义 NotFound；写入副作用零增量 | `anchor_deleted_race_yields_not_found_through_context_conversion`（真实 DB） | 已解决（等价机制；装配函数内部 interleaving 点无测试接缝，如实声明不声称端到端竞态验证） |

### FIX3 后 CI 结论（run IDs）

- PA-08 `47054763581`：failure = 已知基线环境问题（内网 kellnr 不可达，与
  master 基线 run `47022787699` 同因）；Frontend CI `47054763529`：failure =
  master 基线 prettier 存量漂移（失败文件与本 PR 4 前端文件零交集；master
  自身 run `47022787768` 同因 failure；PR 分支此前 Frontend CI 因 runner
  离线均为 cancelled，本轮首次跑完）。两条 CI 失败均与本 PR 代码无关，
  详见 FIX2 记录文档 §FIX3「CI 重核验」。

### FIX3 后测试汇总（定向 + 全量）

- 定向全绿：`planner_context` 13/13（+2）、`planner_scope` 14/14、
  `retrieval_service` 9/9、`retrieval_negative_matrix` 6/6、
  `retrieval_traversal` 9/9、doctests 4/4、pm-api `planner_scope_boundary`
  1/1。
- fmt：仅剩 `pm-ai/src/lib.rs` 存量漂移；clippy 改动文件 0 告警。
- 四包逐包全量（`-- --skip q10`，逐包串行，实际测试 HEAD 即本节 FIX3 提交前
  工作树 = `81001216` + FIX3 改动）：**1622 用例全绿、0 失败、0 重跑**
  （pm-api 533 / pm-application 923 = FIX2 的 921 + FIX3 新增 2 / 
  pm-infrastructure 134 / pm-mcp 32）；Q10 系列单独跑 **18/18 绿**
  （`q10_race_closure` 14 + `q10_r3_snapshot_check` 2 + `q10_classify_matrix`
  2，AGENTS 规则 6）。

## 附录 D — FIX4 附记：检索降级状态语义统一（2026-12-03，第五轮复审前）

第四轮独立审查 R4-P2-01（PlannerScopeQuery 降级状态不能完整反映 Retrieval
实际降级）的修复。逐项记录见 `PDO-03B-FIX4-REMEDIATION.md`。不改变授权体系、
FIX1/FIX2/FIX3 实现与公开 REST Retrieval 行为。**未经独立审查。**

| 项 | 修复 | 语义变化 | 状态 |
|---|---|---|---|
| FIX4-01 降级状态统一 | 新增唯一生产汇总点 `aggregate_degradations`（Planner 原因 → 通道不可用码 → anchor-only 码；确定性顺序、去重）；同一原因序列同源喂给 Evidence 组装与状态字段 | `PlannerScopeQuery.degraded` = 任一降级即 true；`degradation_reason: Option<String>` → `degradation_reasons: Vec<String>`（不再只含 Planner 原因；现有错误码全部保留） | 已解决（等第五轮审查） |
| FIX4-02 PlannerContext 映射 | `PlannerContextBundle.retrieval_degradation_reason` → `retrieval_degradation_reasons: Vec<String>`；`retrieval_degraded` 随之反映整体降级 | 消费点核查：全仓仅 pm-application 内 1 构造 + 1 映射消费，无 REST/前端消费者（bundle 生产接线未实施）；`cargo check --workspace` 通过 | 已解决（等第五轮审查） |
| FIX4-03 五组回归 | A 全正常 / B 部分通道不可用 / C 遍历受限 / D Planner 降级 / E 多降级并存——全部走 `query_for_planner_scope` / `assemble_planner_context` 真实路径；三类并存组合（当前编排器不可达）由生产汇总函数单测覆盖（如实声明见记录文档 §5） | 新增集成测试 5 + 模块内单测 2 | 全绿 |

### FIX4 测试汇总（实测，环境同附录 C 口径）

- 定向：`planner_context` **18/18**（存量 13 + 新增 5）、`planner_scope` 14/14、
  `retrieval_service` 9/9、`retrieval_traversal` 9/9、
  `retrieval_negative_matrix` 6/6、`retrieval_index` 11/11、
  `retrieval_corpus_smoke` 1/1、汇总单测 2/2。
- pm-application 全量（`-- --skip q10`）：94 二进制 **930 / 0 failed**
  （= FIX3 的 923 + FIX4 新增 7）；Q10 单独 **18/18 绿**。
- doctests 4/4；`cargo check --workspace` 通过；`cargo fmt -p pm-application
  --check` clean（`pm-ai/src/lib.rs` 存量漂移维持不修）；clippy 改动文件
  0 告警；pm-api `planner_scope_boundary` 1/1。

### FIX4 范围外留档（不修，如实）

单 Project REST `query()` 路径存在同构问题（`degraded` 只反映 Planner 降级）；
任务书禁止事项 11 明确不动公开 REST Retrieval 行为，且 R4-P2-01 发现范围仅
针对 PlannerScopeQuery。

### FIX4 后 CI 结论（HEAD `ec82524c`，run IDs 本轮实取）

- PA-08 `47064815728`：failure = 内网 kellnr 对 GitHub runner 不可达（
  `Updating kellnr index → spurious network error`，四 job 同因），与 master
  基线 run `47022787699` 同签名——基础设施问题，与本 PR 代码无关。
- Frontend CI `47064815886`：failure = `ai-frontend/**` prettier 存量漂移
  （失败文件与 FIX4 改动 5 文件零交集；PR 内 4 个并行会话前端文件亦不在失败
  清单），与 master 基线 run `47022787768` 同签名。未放宽任何检查。
- 详见 `PDO-03B-FIX4-REMEDIATION.md` §8。

## 附录 E — FIX5 附记：降级状态误报与漏报修复（2026-12-03，第六轮复审前）

第五轮独立审查两项 P2（R5-P2-01 / R5-P2-02）的修复。逐项记录见
`PDO-03B-FIX5-REMEDIATION.md`。不改变授权规则、FIX1–FIX4 实现与结论、scope
语义、公开 REST 行为、Migration/Schema。**未经独立审查。**

| 项 | 修复 | 语义变化 | 状态 |
|---|---|---|---|
| FIX5-01 遍历降级误报（R5-P2-01） | 遍历降级判定改为 `wants_traversal && scope_has_sibling(scope)`——仅当请求遍历且 scope 实际存在未覆盖 sibling 时才标记 anchor-only 缺口 | 单 Project scope + 请求遍历 → 不再误报 `planner_scope_traversal_anchor_only`；多 Project scope 缺口码保留；遍历执行行为不变（仍仅 anchor），不扩 scope、不绕授权 | 已解决（等第六轮审查） |
| FIX5-02 校验失败漏报（R5-P2-02） | 校验入口失败结构化区分：`PlannerScopeValidationError::{Rejected, Db}`；循环按唯一生产分类点处置——授权拒绝=正常跳过（留痕、不计降级）；校验 IO 失败=异常跳过（留痕 + 稳定码 `planner_scope_project_validation_unavailable` → `degraded=true` 全链一致）；门禁 IO 失败明确终止 | 数据库故障不再被静默当作正常跳过；部分结果必带降级标记。**行为修正如实声明**：门禁 IO 失败此前误标 `Forbidden`（403），本轮按任务书要求 5 修正为 `Db`（500）——授权判定零改动，仅基础设施故障的错误类别修正；门禁 `Rejected`→`Forbidden` 消息逐字不变 | 已解决（等第六轮审查） |
| FIX5-03 回归 | 定向六套件全绿（`planner_context` 21 = FIX4 后 18 + 新增 3；`planner_scope` 14；`retrieval_service` 9；`retrieval_traversal` 9；`retrieval_negative_matrix` 6；pm-api `planner_scope_boundary` 1）+ 模块内单测 4（新增 2） | 新增集成 3 + 单测 2；循环内异常跳过的端到端确定性复现不可达（门禁先行读同一 IO 事实），分类/聚合以真实错误值单测覆盖、门禁终止语义以真实路径集成测试覆盖（如实声明见记录文档 §5） | 全绿 |

### FIX5 测试汇总（实测，环境同附录 C/D 口径）

- 定向六套件 + 单测：全绿（见上表）。
- 四包全量（`cargo-test.sh … -E 'not (test(q10))'`）：**1630 / 0 failed**
  （= FIX4 基线 1622 + 本轮新增 5 + 分支并行测试增量）；Q10 单独 **18/18 绿**；
  doctests **4/4**。
- `cargo fmt -p pm-application --check` clean（`pm-ai/src/lib.rs` 存量漂移维持
  不修）；clippy 改动文件 0 命中（32 个存量错误全部在未触碰文件，`-D warnings`
  口径，未放宽检查）。

### FIX5 后 CI 结论（FIX5 HEAD `eda5b615`，run IDs 与失败签名本轮实取）

- PA-08 `47099644537`：failure = 内网 kellnr `192.168.2.12:16444` 对 GitHub
  runner 不可达（`Failed to connect` ×19 + spurious ×54，四 job 同因），与
  master 基线 run `47022787699` 同签名——基础设施问题，与本 PR 代码无关。
- Frontend CI `47099644543`：type check / unit tests 全过（步骤级 success），
  唯一失败步骤 = lint `prettier/prettier` ×60（22 文件全在 `ai-frontend/**`，
  与 FIX5 改动零交集），与 master 基线 run `47022787768` 同签名（×60 逐条同因）。
  基点 `12335171` 的两条 run（`47067193156` / `47067193014`）同签名交叉印证。
  未放宽任何检查。
- 详见 `PDO-03B-FIX5-REMEDIATION.md` §9。

### FIX5 范围外留档（不修，如实）

Caller 身份可信性（FIX2 既有声明）、单 Project REST `query()` 同构降级问题
（FIX4 留档项）、PR 内 4 个并行会话前端文件归属——三者本轮均未触碰。

## 附录 F — FIX6 附记：信息边界收紧与编排覆盖补齐（2026-12-03，第七轮复审前）

第六轮独立审查两项 P2（R6-P2-01 / R6-P2-02）的修复。逐项记录见
`PDO-03B-FIX6-REMEDIATION.md`。不改变 FIX1–FIX5 已验收行为；零公共 API 新增、
零依赖/Migration/CI 变更。**未经独立审查。**

| 项 | 修复 | 关键设计 | 状态 |
|---|---|---|---|
| FIX6-01 信息泄漏（R6-P2-01） | per-Project 校验 Db 分支的 `projects_skipped` 原因改为稳定安全常量 `validation inputs unavailable`（不再拼接 `sqlx::Error` 内容）；原始错误仅进 `tracing::warn!` 受控日志面（channels/traversal 同款机制） | 分类语义零改动（Db→异常跳过→既有稳定码 `planner_scope_project_validation_unavailable`→degraded）；`Rejected` 分支逐字不变；门禁 `RetrievalError::Db`（REST 错误通道）不在本轮范围、FIX5 语义维持 | 已解决（等第七轮审查） |
| FIX6-02 编排覆盖（R6-P2-02） | 私有 seam `execute_scope`（`query_for_planner_scope` 门禁后编排主体**原样抽取**，校验入口经泛型闭包注入；生产闭包=真实校验器）+ `build_context_bundle`（`pub(crate)`，Bundle 传播尾段唯一生产实现） | 无公共 API/竞态钩子/DI/架构重写；测试注入仅替换校验结果来源——A 走真实校验器产生证据、B 注入携带金丝雀标记的 Db 失败；经**同一**编排/汇总/传播实现断言部分结果 + degraded + 三层一致 + 序列化不含原始数据库错误 | 已解决（等第七轮审查） |
| FIX6-03 回归 | FIX6 定向 3/3、lib 213/213；planner_context 21、planner_scope 14、retrieval_service 9、retrieval_traversal 9、negative_matrix 6、pm-api 边界 1；FIX1–FIX5 既有测试原样全绿（逐项映射见记录文档 §10） | 四包全量/Q10/doctests/fmt/clippy 实测见记录文档 §9 | 全绿 |

### FIX6 后 CI 结论（实测回填于 FIX6 实施提交 push 后）

- 详见 `PDO-03B-FIX6-REMEDIATION.md` §9（run IDs 与失败签名按当时 HEAD 实取，
  对照 master 基线 `47022787699` / `47022787768` 同签名定性）。

### FIX6 范围外留档（不修，如实）

Caller 身份可信性、单 Project REST `query()` 同构降级问题、PR 内 4 个并行会话
前端文件归属——三者本轮均未触碰。PR #24 保持 Open + Draft，停等第七轮审查。

### FIX6 后 CI 结论（FIX6 HEAD `7ff5e583`，run IDs 与失败签名本轮实取）

- PA-08 `47104184491`：failure = 内网 kellnr `192.168.2.12:16444` 对 GitHub
  runner 不可达（`Failed to connect` ×19，四 job 同因），与 master 基线 run
  `47022787699` 同签名——基础设施问题，与本 PR 代码无关。
- Frontend CI `47104184564`：type check / unit tests 步骤级 success，唯一失败
  步骤 = lint `prettier/prettier` ×60（22 文件全在 `ai-frontend/**`，与 FIX6
  改动零交集），与 master 基线 run `47022787768` 同签名。基点 `2bbf812d` 两条
  run（`47099644537`/`47099644543`）同签名交叉印证。未放宽任何检查。
- 详见 `PDO-03B-FIX6-REMEDIATION.md` §9。
