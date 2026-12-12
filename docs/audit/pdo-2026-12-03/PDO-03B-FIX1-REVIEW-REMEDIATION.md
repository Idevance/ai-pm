# PDO-03B FIX1 — 独立审查问题修复记录

| 项目 | 内容 |
|---|---|
| 日期 | 2026-12-03 |
| 分支 | `feat/pdo-03b-product-planner-read-scope`（PR #24，保持 Draft） |
| 基点 | `cfeb3b21`（FIX1 前最后提交；远端无他人新增提交） |
| 性质 | 安全边界修复；不重新设计 PDO-03B、无 Migration、无 REST 行为变化 |

---

## FIX1-01 Product 与 Link 的租户一致性校验

### 原始发现

`core.product_project_link` 有独立 `tenant_id`，但 migration 0038 的 FK 只约束
行存在性，无「Product / Project / Link 三方同租户」的复合约束；Scope SQL 的
Product join 仅 `p.id = l.product_id`——若库中存在「跨租户 Product + 本租户
Link + 本租户 Project」的异常行，本租户 scope 可经他租户 Product 扩张。

### 根因

读取路径只核对了 Link↔Project 的租户一致（`pr.tenant_id = l.tenant_id`）与
Link 行自身租户（`l.tenant_id = $2`），**漏了 Product↔Link** 这一端。

### 修复方案

`SQL_SCOPE_LINKS` 的 product join 增加 `AND p.tenant_id = l.tenant_id`——
三端租户独立核对，任一不符整行排除（fail-closed）：

1. `l.tenant_id = $2`（Link 租户 = 调用租户）；
2. `pr.tenant_id = l.tenant_id`（Project 租户 = Link 租户）；
3. `p.tenant_id = l.tenant_id`（**Product 租户 = Link 租户，本次新增**）；
4. 子查询锚定 anchor（`project_id = $1 AND tenant_id = $2`），anchor 自身的
   Link 行同样受 1~3 核对。

修改文件：`crates/pm-application/src/planner_scope.rs`。

### 是否引入 Migration：否

- 复合 FK 需要被引用方存在 `(id, tenant_id)` 唯一约束：`core.product` /
  `core.project` 主键均为单列 `id`，引入复合 FK 必须先加两个冗余唯一索引并
  改造既有 FK——schema 变更影响面超出本修复，且不满足「不可替代」门槛。
- **数据库层残留限制（如实声明）**：三方不同租户的异常行仍可被直接 SQL 写入
  （防线在读取路径，fail-closed）；正常 API 写入路径已有规范（`create_product_link`
  在事务内核验 product 与 project 同租户，见 `crates/pm-application/src/product.rs`
  `create_product_link`），但读取路径不依赖写入规范（符合「不得仅依赖 API 写入
  路径校验」要求）。

### 测试证据（新增 4 集成用例，`tests/planner_scope.rs`）

| 用例 | 组合 | 断言 |
|---|---|---|
| `product_tenant_mismatch_with_local_link_excluded` | **组合 B**（审查点名形态）：Product@TenantA + Link@TenantB + Project@TenantB | sibling 不入 Tenant B scope，scope 仅 anchor 且 provenance 空；**随后补正常同租户链立即生效**（不误伤） |
| `link_tenant_matches_product_but_not_project_excluded` | 组合 D：Link@A = Product@A ≠ Project@B | excluded |
| `link_tenant_mismatch_excluded_even_when_product_and_project_local` | 组合 C：Link@其他租户 + Product/Project 本租户 | excluded |
| `mixed_forged_links_all_excluded` | B/C/D 三种伪造叠加 | scope 仅 anchor；正常 Link 随后生效，provenance 唯一 |

既有 10 用例（正常链、撤回、跨租户完整链、传递性等）全部保持绿——正常关系
不受影响。

**状态：已解决（读取路径；数据库层完整性限制如上声明）。**

---

## FIX1-02 Scope 不允许调用方伪造

### 原始发现

`PlannerProjectReadScope`（tenant_id / anchor_project_id / projects）与
`PlannerScopeProject` 字段公开，外部可构造/修改，与「只有数据库 resolver 能
产生可信 Scope」意图不一致。

### 根因

初版 DTO 采用全公开字段（便于测试），未按 `ValidatedPlan` 同纪律封装。

### 修复方案（`crates/pm-application/src/planner_scope.rs`）

- `PlannerProjectReadScope`：`tenant_id / anchor_project_id / projects` 私有；
  新增只读 getter `tenant_id() / anchor_project_id() / projects()`，保留
  `contains / project_ids / provenance_of` 判据。
- `PlannerScopeProject`：五个字段全部私有；新增 `project_id() / code() /
  name() / status() / links() -> &[..]`。
- 无公开构造函数、无 setter、无 `&mut` 途径；唯一构造点 = resolver（同模块
  内部）。`PlannerScopeLinkProvenance` 为纯值类型（只能经 `links()` 以共享
  引用暴露），字段保持公开不影响不可伪造性（文档声明）。
- 调用点适配：`retrieval/validator.rs`、`retrieval/service.rs`、
  `planner_context.rs`、两个集成测试文件全部改走 getter。

### 编译期证据（`cargo test --doc` 实跑，4/4 绿）

模块文档内置 3 个 `compile_fail` doctest + 1 个正常 getter doctest：

```text
test ... - compile fail ... ok   # 构造 PlannerProjectReadScope → 编译失败
test ... - compile fail ... ok   # 读取 scope.projects 字段 → 编译失败
test ... - compile fail ... ok   # 构造 PlannerScopeProject → 编译失败
test ... (line 65) ... ok        # getter 消费正常编译（证明外部可用性）
```

失败原因单独人工复核：临时集成测试构造 Scope，cargo 报
`error[E0451]: fields 'tenant_id', 'anchor_project_id' and 'projects' of
struct 'PlannerProjectReadScope' are private`（该临时文件已删除）；
此前字段公开时的集成测试字段访问亦实测报 `E0616: field ... is private`。

### 边界如实声明

Rust 隐私是**模块级**：`planner_scope` 模块内部（resolver 与其
`#[cfg(test)]` 子模块）仍可构造；模块外（含 pm-application 其他模块、tests/、
下游 crate pm-ai/pm-api）一律不可。这是可保证的全部编译期边界；模块内部滥用
由 code review 与「唯一构造点」纪律承担——不声称超出此范围的保证。

### 测试证据

- compile_fail doctest 4/4（上表）；既有 scope 矩阵 10 用例 + FIX1-01 新增
  4 用例全部改走 getter 后保持绿（顺序、provenance、稳定性不受影响）。
- 新增模块内测试断言 getter 口径（`scope_predicates` 扩展）。

**状态：已解决（编译期 + 集成双层证据；边界按模块可见性如实声明）。**

---

## FIX1-03 Planner Context Assembly 的授权入口

### 原始发现

`assemble_planner_context` 接收原始 tenant/anchor/principal UUID，函数本身
不保证调用者有权进入 anchor project——存在未来接线时的误用风险（当前无生产
调用点，非已确认越权）。

### 调用链追踪（现状）

| 链路 | 入口授权点 | 现状 |
|---|---|---|
| 公开检索 REST `/v1/retrieval/query` | `pm-api/retrieval.rs` → `require_project_visible` → 单 Project `RetrievalServiceLive::query` | 未变（本修复不触碰） |
| Conversation 链 | REST auth → `conversation_router::send_message`（conversation service 层按 principal_id 隔离）→ `conversation_reply::build_injection`（pm-ai） | 未触碰 |
| Planner 未来接线点 | `conversation_reply` / `plan_decomposition` 均在已过 REST 授权的可信上下文内执行 | 本 PR 未接线 |
| `assemble_planner_context` | **初版无校验** | **本修复补齐** |

### 修复方案（`crates/pm-application/src/planner_context.rs`）

- 入口新增 `assert_anchor_entry`：装配**之前**在库内核验 `principal_id` 是
  anchor Project 的可见成员——**复用既有成员可见性谓词**（与公开 REST
  `require_project_visible`（`pm-api/support.rs::project_visible`）和检索校验
  器（`retrieval/validator.rs` ①）完全同一 SQL 判定：`core.project_member` +
  同租户 + 项目非 deleted）。不新建角色 / ACL / 授权表 / 权限体系。
- 未授权（非成员 / 跨租户 / 项目不存在或已 deleted）→
  `PlannerContextError::NotFound`（404 口径，不泄漏存在性）。
- scope 机制本体（`planner_scope` + `query_for_planner_scope`）保持内部低层
  契约：受 FIX1-02 封装保护（scope 不可伪造），文档明确要求调用方完成 anchor
  入口授权；不暴露任何公开 REST 面（本 PR 无新 REST 端点）。
- 公开 REST `/v1/retrieval/query` 语义不变；同 Product 关系不授予任何公开
  REST 访问（`planner_scope_boundary` 回归证明）。

### 测试证据（新增 1 集成用例，`tests/planner_context.rs`）

`unauthorized_principal_cannot_assemble`：
1. 同租户非成员 principal → `NotFound`（B 的内容不可达）；
2. 跨租户 principal（他租户 tenant_member）→ `NotFound`；
3. anchor 成员（role='member'，非 owner）→ 正常装配，sibling 内容可读
   （授权用户按既有 PDO-03B 规则不受影响）。

**状态：入口授权已解决（生产入口不再接受任意 UUID）。如实声明尚存限制：**
完整「生产 Planner 调用点接线」仍未发生（本 PR 无生产调用方），未来接入时
调用方身份仍需走既有 REST/服务层认证（JWT → AuthedPrincipal）取得 principal
——入口自校验是双保险而非替代；P4-PA OPEN-6（通用用户可见性模型）保持原状。

---

## 既有设计保持核对（§3 清单）

1~14 全部未变：单层展开 / 不递归 / 撤回不参与 / deleted 排除 / Product 生命周期
不拦读取 / 多 Product provenance 保留 / 稳定排序 / 仅内部只读 / 不跨租户（加强）/
不改写入权限 / 不接入 03C 域 / `pending_pdo_03c` 不变 / 无新增 Migration。
回归证据见主报告 FIX1 附记。

## GitHub Actions 失败调查（`PA-08 Registry Portability / public-registry-build`）

**结论：与本 PR 变更无关——master 既有状态，依赖源已迁内网 kellnr，与 PA-08
的 crates.io 解析校验步骤不再相容。**

证据链：

1. 失败 run `47042659967`（2026-12-03T05:27Z），失败步骤命令：
   `for crate in digua_common_jwt digua_common_consul digua_file_sdk
   digua_http_client; do grep -A3 -F "name = \"$crate\"" Cargo.lock |
   grep -F "registry+https://github.com/rust-lang/crates.io-index"; done` → exit 1。
2. 独立复现：本地 Cargo.lock 中 4 个 digua crate 的 `source` 全部为
   `sparse+http://192.168.2.12:16444/api/v1/crates/`（内网 kellnr，v1.9.0），
   无 crates.io source 行 → 同一 grep 逻辑本地必然 exit 1。
3. 归因：`git show 38da0846:Cargo.lock`（**本 PR 基点 = master HEAD**）已是
   kellnr source——引入链 `0764df37`（2026-11-29 内网 kellnr SDK 接入）→
   `9018b816`（2026-12-02 集成）→ `e0ae5007`（2026-12-03 升 1.9.0），全部在
   master；本分支两提交（`4a028e59`、`cfeb3b21`）**未触碰 Cargo.lock**
   （`git log -- Cargo.lock` 无本分支提交）。
4. 修复方向建议（超出本任务范围，未实施）：PA-08 该步骤按内网 registry 拓扑
   更新（校验 kellnr source / digua_* 白名单），或 digua_* 重新发布 crates.io。
   不为变绿擅自改依赖版本 / 删校验 / 放宽 CI。

## 测试与验证汇总

- 新增测试：**5 集成 + 4 doctest（3 compile_fail + 1 正例）+ 模块内 getter
  断言扩展**；FIX1 后 planner_scope 14/14、planner_context 8/8、doctest 4/4、
  pm-api 边界 1/1、定向回归 15 目标 98 用例全绿（retrieval/product/visibility/
  lifecycle 全家族）。
- 四包全量回归（逐包串行，`-- --skip q10`）结果见主报告 FIX1 附记。
- fmt：改动文件已格式化（`crates/pm-ai/src/lib.rs` 存量漂移未触碰）。
- clippy（`--profile clippy --all-targets`）：新改代码 0 告警。

## 逐项关闭状态

| 项 | 状态 |
|---|---|
| FIX1-01 租户一致性 | **已解决**（读取路径三端核对 + 4 用例矩阵；DB 层限制如实声明） |
| FIX1-02 Scope 封装 | **已解决**（E0451/E0616 编译期证据 + getter 化 + doctest 4/4；模块级边界如实声明） |
| FIX1-03 授权入口 | **入口授权已解决**；生产调用点接线未发生（如实保留，非「完全解决」） |
