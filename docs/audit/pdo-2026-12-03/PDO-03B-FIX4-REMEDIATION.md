# PDO-03B FIX4 — 第四轮独立审查问题修复记录（R4-P2-01 检索降级状态语义）

| 项目 | 内容 |
|---|---|
| 日期 | 2026-12-03 |
| 分支 | `feat/pdo-03b-product-planner-read-scope`（PR #24，保持 Open + Draft，不合并、不转 Ready） |
| 基点 | `3b99dcbb`（FIX4 前最后提交；本地 / origin / github 三端一致，工作区 clean） |
| 性质 | **仅**降级状态语义统一；不改变授权规则、FIX1 / FIX2 / FIX3 已验收逻辑、公开 REST Retrieval 行为 |
| 审查状态 | **未经独立审查**（等待第五轮；本文件不得被引述为「已通过审查」） |

---

## 1. 原始发现（R4-P2-01）

第四轮独立审查发现：`PlannerScopeQuery` 的降级状态不能完整反映 Retrieval 实际
降级情况。`query_for_planner_scope` 中 Evidence 的 `degradations` 已汇总
Planner 降级 + 通道不可用码 + `planner_scope_traversal_anchor_only`，但返回
结构使用：

```rust
degraded: degradation.is_some(),          // 只反映 Planner 计划降级
degradation_reason: degradation.map(...)  // 只保留 Planner 原因
```

后果：Planner 正常但部分 Retrieval 通道不可用（或遍历只能 anchor-only）时
`degraded=false`、原因丢失；`planner_context.rs` 将其映射到
`retrieval_degraded`，可能向 Agent 错误表示检索结果完整。

## 2. 根因

降级信息在组装点**分叉**：Evidence 路径收集全量原因（Planner + unavailable_codes
+ anchor-only），而状态路径（`degraded` / `degradation_reason`）只从
`degradation: Option<RetrievalDegradationReason>`（Planner 计划阶段降级）单值
派生——Retrieval 执行期降级（通道不可用 / scope 遍历受限）没有进入状态字段，
且 `Option<String>` 单值结构天然无法承载多原因。

## 3. 修复方案

**唯一生产汇总点**（`crates/pm-application/src/retrieval/service.rs`）：

```rust
fn aggregate_degradations(
    planner_degradation: Option<RetrievalDegradationReason>,
    unavailable_codes: &[String],
    traversal_anchor_only: bool,
) -> Vec<String>
```

- 顺序契约（确定性）：Planner 原因（如有）→ 通道不可用码（收集序）→ 遍历
  受限码；同一原因只保留首次出现（多 Project 同码不重复）。
- 空输入 → 空序列（`degraded=false`，无虚假原因）。
- 同一 `Vec` 同时作为 Evidence 组装输入与 `PlannerScopeQuery` 状态字段——
  **同源**，结构上不可能不一致。
- 现有错误码全部保留（Planner 六码 / `*_index_unavailable` /
  `planner_scope_traversal_anchor_only`），无新增、无改名。

### 数据结构及字段语义变化（契约直改，无兼容层——AGENTS 规则 1）

| 结构 | 变化 | 语义 |
|---|---|---|
| `PlannerScopeQuery.degraded` | 类型不变（bool），语义修正 | Planner 降级 **或** Retrieval 执行降级，任一即 `true` |
| `PlannerScopeQuery.degradation_reason` → `degradation_reasons` | `Option<String>` → `Vec<String>` | 全部降级原因（不再只含 Planner 原因） |
| `PlannerContextBundle.retrieval_degradation_reason` → `retrieval_degradation_reasons` | `Option<String>` → `Vec<String>` | 同上（Assembly 映射层） |
| `PlannerContextBundle.retrieval_degraded` | 类型不变，语义随之修正 | 同 `PlannerScopeQuery.degraded` |

### 消费点核查（全仓 grep 实证）

- `PlannerScopeQuery` 构造点仅 1 处（`service.rs`）、消费点仅 1 处
  （`planner_context.rs` 字段映射）；`PlannerContextBundle` 构造点仅 1 处。
- 除 pm-application 内上述两点外，全仓（含 pm-api / pm-mcp /
  pm-infrastructure / 前端）无任何引用；bundle 的生产接线（Planner /
  Conversation 注入）尚未实施，无 REST/序列化消费者。
- 公开 REST `RetrievalResponse`（单 Project `query()` 路径）**未触碰**
  （任务书禁止事项 11）。
- `cargo check --workspace` 通过（依赖方零破坏）。

## 4. 修改文件

| 文件 | 修改 |
|---|---|
| `crates/pm-application/src/retrieval/service.rs` | 新增 `PLANNER_SCOPE_TRAVERSAL_ANCHOR_ONLY` 常量与 `aggregate_degradations` 唯一汇总点；`PlannerScopeQuery` 字段改版；`query_for_planner_scope` ④ 改走汇总点（Evidence 与状态同源）；新增模块内单测 `degradation_aggregation_tests`（2 用例） |
| `crates/pm-application/src/planner_context.rs` | `PlannerContextBundle` 字段改版 + 映射同步（2 行） |
| `crates/pm-application/tests/planner_context.rs` | 新增 FIX4 五组集成测试 + 测试设施（`ScriptedPlanner` / 计划 JSON 构造器 / `break_pc_fts_index` 列删除模拟通道故障） |

## 5. 五组测试（全部走真实生产路径，非手造结果）

| 组 | 场景 | 用例 | 断言要点 | 结果 |
|---|---|---|---|---|
| A | 全部正常 | `all_normal_scope_query_reports_no_degradation` | Planner 正常（脚本化合法计划）+ 通道健康 + 不请求遍历 → `degraded=false`、原因空；正对照 sibling 证据非空（非空转） | ✅ |
| B | 部分通道不可用 | `unavailable_channel_sets_degraded_with_code` | Planner 正常 + pc_fts 执行失败（删 `search_tsv` 列走生产错误路径）→ `degraded=true`、含 `pc_fts_index_unavailable`；**Evidence.degradations == degradation_reasons**；Assembly 映射同步；pc_entity 正对照非空 | ✅ |
| C | 遍历受限 | `traversal_anchor_only_limitation_sets_degraded` | Planner 正常 + 请求关系遍历 → `degraded=true`、恰含一个 `planner_scope_traversal_anchor_only` | ✅ |
| D | Planner 自身降级 | `planner_degradation_reason_preserved_with_healthy_retrieval` | Planner 关闭（None）+ 通道全健康 → `degraded=true`、原因恰为 `["planner_disabled"]`（原始码逐字保留）；确定性降级计划仍取回 sibling 证据 | ✅ |
| E | 多降级并存 | `multiple_degradations_all_preserved_in_stable_order` | Planner 关闭 + pc_fts 不可用 → 两类原因都保留（`["planner_disabled","pc_fts_index_unavailable"]`，Planner 在前）、无重复、重复执行顺序稳定、Evidence 一致 | ✅ |

**覆盖边界（如实声明）**：「Planner 降级 + anchor-only 遍历受限」经当前生产
`build_plan` 不可同时产生——确定性降级计划（`deterministic_fallback_plan`，
mode=PcKb、无 relationship 通道）结构上不会触发 `wants_traversal`。该三类并存
组合由**生产汇总函数** `aggregate_degradations` 的模块内单测覆盖
（`keeps_all_reasons_when_planner_and_retrieval_degrade_together`：全保留、
顺序 Planner→通道→anchor-only；`dedupes_repeated_codes_and_stays_empty_when_healthy`）。
汇总函数是被编排器实际调用的真实验产逻辑，非测试专用构造；编排器可达的全部
组合（A/B/C/D/E）均走 `query_for_planner_scope` / `assemble_planner_context`
真实路径。

## 6. 测试与验证汇总（实测）

环境：`DATABASE_URL='postgres://aipm:aipm@127.0.0.1:16433/aipm'`（127.0.0.1，
AGENTS 规则 3）；`CARGO_BUILD_RUSTC_WRAPPER=""`；Q10 按 AGENTS 规则 6 排除
单独跑。

- 定向：`planner_context` **18/18**（FIX2/FIX3 存量 13 + FIX4 新增 5）、
  `planner_scope` 14/14、`retrieval_service` 9/9、`retrieval_traversal` 9/9、
  `retrieval_negative_matrix` 6/6、`retrieval_index` 11/11、
  `retrieval_corpus_smoke` 1/1、模块内汇总单测 2/2。
- **pm-application 全量**（`cargo test -p pm-application --no-fail-fast --
  --skip q10`）：94 个测试二进制，**930 passed / 0 failed**（= FIX3 基线 923
  + FIX4 新增 7：集成 5 + 单测 2）。
- **Q10 单独**：18/18 绿（`q10_race_closure` 14 + `q10_r3_snapshot_check` 2 +
  `q10_classify_matrix` 2）。
- doctests：pm-application 4/4。
- `cargo check --workspace`：通过（全仓依赖方编译零破坏）。
- `cargo fmt -p pm-application --check`：clean（全仓 `cargo fmt --check` 仅剩
  `pm-ai/src/lib.rs` 存量漂移——已知基线，按既有记录不修）。
- `cargo clippy -p pm-application --all-targets`：改动文件 0 告警（全包存量
  71 条 warning 与本次改动无关，分布在其他文件，与 FIX3 记录口径一致）。
- pm-api 消费侧抽查：`planner_scope_boundary` 1/1。

## 7. 对 FIX1 / FIX2 / FIX3 的影响核验

- **授权规则零改动**：`assert_anchor_project_entry` 调用点、谓词、执行顺序
  （先于 build_plan）未触碰；`execution_entry_rejects_non_member_before_planner`
  / `entry_authorization_semantics` / `execution_entry_rejects_cross_tenant_and_deleted_anchor`
  原样全绿（SpyPlanner 计数断言不变）。
- **错误语义零改动**：`From<RetrievalError> for PlannerContextError` 未触碰；
  `retrieval_error_conversion_preserves_not_found_semantics` /
  `anchor_deleted_race_yields_not_found_through_context_conversion` 原样全绿。
- **scope / Link / anchor / sibling 授权**：`planner_scope.rs`、
  `planner_context.rs` 装配与 `unavailable_domains` / `secret_gate_status`
  未触碰（本轮仅改降级两个字段的类型与来源）。
- 回归证据：第 6 节全量 930 + Q10 18 全绿。

## 8. CI 结论（HEAD `ec82524c`，2026-12-03，全证据本轮实取）

| Run | Workflow | 结论 | 失败签名 | 与 master 基线对照 | 定性 |
|---|---|---|---|---|---|
| `47064815728` | PA-08 Registry Portability | failure | `Updating kellnr index → spurious network error: transfer too slow (transferred 0 bytes)`，四个 job（public-registry-build / linux-test-archive / Linux doctests / windows-mirror-lock）同因 | master 自身 run `47022787699` 同因 failure（内网 kellnr 对 GitHub runner 不可达） | 基础设施问题，与本 PR 代码无关 |
| `47064815886` | Frontend CI | failure | ESLint+Prettier `prettier/prettier` 存量漂移，失败文件全部在 `ai-frontend/**`（AdrDetailView / DatePicker / AssistantView / DiscoveryView / TechnicalDesign* 等 20 文件）；FIX4 提交改动 5 文件 = pm-application×3 + docs×2，**与失败文件零交集** | master 自身 run `47022787768` 同因 failure | 存量基线漂移，与本 PR 代码无关（PR 内 4 个并行会话前端文件亦不在失败清单） |

两条失败均非本轮代码问题；未放宽任何检查。run list 另见 master 两条基线
run 现仍为最新 master push run（本轮实查，非复制 FIX3 结论）。

## 9. 范围外与遗留（如实）

1. **单 Project REST `query()` 路径存在同构问题**（`degraded` 只反映 Planner
   降级，unavailable_codes 不置位）——任务书禁止事项 11 明确本轮不动公开 REST
   Retrieval 行为，且该路径不在 R4-P2-01 发现范围（针对 PlannerScopeQuery）。
   如实留档，不在本轮修复。
2. 三类降级并存的编排器级组合当前不可达（见第 5 节覆盖边界）——若未来降级
   计划请求遍历，汇总函数已验证可正确处理。
3. **FIX4 未经独立审查**；PR #24 仍混有并行会话 `457fd673` 的四个前端文件，
   本轮未触碰、未隔离、未 rebase。
