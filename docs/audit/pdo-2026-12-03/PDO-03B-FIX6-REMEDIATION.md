# PDO-03B FIX6 — 第六轮独立审查问题修复记录（R6-P2-01/02 信息边界与编排覆盖）

| 项目 | 内容 |
|---|---|
| 日期 | 2026-12-03 |
| 分支 | `feat/pdo-03b-product-planner-read-scope`（PR #24，保持 Open + Draft，不合并、不转 Ready） |
| 基点 | `2bbf812d`（FIX6 前最后提交；本地 / origin / github 三端一致，工作区 clean） |
| 性质 | **仅**两项修复：数据库错误信息泄漏收紧 + per-Project 编排确定性测试补齐；不改变 FIX1–FIX5 任何已验收行为、不新增生产公共 API、无 Migration/依赖/CI 变更 |
| 审查状态 | **未经独立审查**（等待第七轮；本文件不得被引述为「已通过审查」） |

---

## 1. FIX6 基线与目标

- 基线：FIX5 完成（`b71eba5e` + docs `eda5b615`/`2bbf812d`），第六轮独立审查前全链绿
  （四包 1630 / Q10 18 / doctests 4）。
- 本轮目标（仅两项）：
  - **R6-P2-01**：per-Project validation 的 Db 错误分支把 SQLx 原始错误内容拼进
    `projects_skipped`（`validation inputs unavailable: {err}`），随
    `PlannerContextBundle` 序列化暴露数据库内部信息——消除泄漏。
  - **R6-P2-02**：per-Project validation IO failure 缺少完整编排路径的确定性
    测试（A 成功 + B IO 失败 → 部分结果 + 降级 + 一致性 + 序列化安全）——补齐覆盖。

## 2. R6-P2-01 问题分析

- 泄漏路径：`classify_per_project_validation` 的 `Db(err)` 分支 →
  `SkippedValidation::Unavailable(format!("validation inputs unavailable: {err}"))`
  → `PlannerScopeQuery.projects_skipped` → `build_context_bundle` 透传 →
  `PlannerContextBundle`（`Serialize`）序列化产物。`sqlx::Error` Display 可含
  表/列名、约束信息、驱动上下文（如 `relation "pc.relationship_type" does not
  exist`），不属于 Planner Context 信息边界。
- 消费面核查（如实）：当前生产未接线 Planner Context 消费方（PDO-03C 待实施），
  但 `PlannerContextBundle` 是公开 Serialize 类型，泄漏发生在**结构能力层**，
  必须在源头收紧。
- 门禁（②b）路径的 `RetrievalError::Db` **不在本轮范围**：它是 REST 错误通道
  （500 Internal），非面向 Planner 的序列化字段；FIX5 的错误语义修正保持不变。

## 3. R6-P2-01 修复方案及测试

### 修复

`service.rs` 唯一生产分类点收紧：

- 新增常量 `VALIDATION_INPUTS_UNAVAILABLE: &str = "validation inputs unavailable"`；
  `Db` 分支的跳过原因改为**稳定安全常量**，不再拼接 `{err}`。
- 原始错误诊断能力保留：`tracing::warn!(error = %db_err, …)` 进入运维日志面
  （与 `channels.rs` / `traversal.rs` 既有受控日志同款机制，未引入新日志体系），
  **不进任何序列化字段**。
- 分类语义零改动：`Db` → 异常跳过 → `planner_scope_project_validation_unavailable`
  → `degraded=true`（既有稳定码不变）；`Rejected` 分支逐字不变（授权语义）。

### 测试

| 用例 | 断言 | 结果 |
|---|---|---|
| `per_project_validation_classification_separates_normal_from_abnormal`（更新） | 携带金丝雀标记 `SENSITIVE_DB_TABLE_INTERNAL_DETAIL` 的真实 sqlx 错误 → 跳过原因**恰等于**稳定常量、不含标记；金丝雀 sanity：原始错误 Display 确含标记（证明若回归拼接 `{err}` 必被捕获）；`Rejected`（真实 `validate_plan` 拒绝报告）分支不变 | ✅ |
| `unavailable_skip_reason_is_the_stable_constant`（新增） | `RowNotFound` → 原因恰为常量 | ✅ |
| `per_project_io_failure_keeps_partial_results_degraded_and_safe`（新增，见 §5） | 序列化后的 `PlannerContextBundle` 不含金丝雀标记、含稳定原因串与稳定降级码 | ✅ |

## 4. R6-P2-02 测试 seam 设计说明

### 为什么需要 seam

门禁（②b）与逐 Project 校验读**同一 IO 事实**（relationship 白名单查询）——
真实数据库故障会先在门禁处整体终止，无法确定性落在循环内（FIX5 记录 §2/§5
已如实声明该覆盖边界）。补齐覆盖只能靠注入，而注入点必须满足任务书约束
（无生产竞态钩子、无 DI 框架、无架构重写、无孤立 helper 假覆盖）。

### 方案（任务书「抽取最小范围内部编排辅助函数 + 私有验证结果注入」）

1. **`execute_scope`（`service.rs` 私有 async fn，FIX6-02 seam）**：把
   `query_for_planner_scope` 门禁之后的**全部编排主体**（逐 Project 校验 →
   分类处置 → 通道执行 → anchor 遍历 → FIX4 唯一汇总点 → 融合组装 →
   `PlannerScopeQuery`）原样抽取为私有方法，校验入口经泛型闭包参数 `validate`
   注入：
   - **生产调用点**传入真实校验器闭包（`|c| validate_for_planner_scope(pool,
     plan.clone(), c, scope)`，构造形状与 FIX5 前内联调用语义一致）；
   - **测试**注入受控失败（仅 B 的校验返回携带金丝雀标记的
     `PlannerScopeValidationError::Db`；A 走**同一真实校验器**）。
   - 该函数是**生产唯一实现**，无测试专用副本；私有（非 `pub`），零公共 API
     新增；FIX5-01 的遍历判定随迁（`scope_has_sibling` 判定在同一函数内执行，
     行为逐字不变）。
2. **`build_context_bundle`（`planner_context.rs`，`pub(crate)`）**：把
   `assemble_planner_context` 的传播尾段（Evidence provenance 附加 +
   `PlannerScopeQuery` → `PlannerContextBundle` 逐字段透传 + 不可用域/secret
   gate 固定披露）抽取为**唯一生产实现**；`assemble_planner_context` 调用它
   （生产行为不变），crate 内测试复用同一传播路径得到真实 Bundle。
   `pub(crate)` 非 crate 外公开 API。

两条抽取均为**移动既有生产代码**（零逻辑改动），满足「必须实际执行生产使用的
per-Project 编排逻辑、降级汇总逻辑及 PlannerContext 传播逻辑」。

## 5. 完整测试场景及断言

### `per_project_io_failure_keeps_partial_results_degraded_and_safe`（lib 内 `#[sqlx::test]`，真实数据库）

种子：A(anchor)+B(sibling) 共享 Product P；A 有 PC 认知对象（ILIKE 正对照）。

| 步骤 | 断言 | 结果 |
|---|---|---|
| 编排 | `projects_queried == [A]`（仅健康 Project 被查询） | ✅ |
| 编排 | `projects_skipped == [(B, "validation inputs unavailable")]`（安全稳定原因，非原始错误） | ✅ |
| 证据 | A 的证据非空（正对照非空转）且**全部** `project_id == A`（B 零贡献） | ✅ |
| 降级 | `degraded == true`；`degradation_reasons` 恰为 `["planner_disabled", "planner_scope_project_validation_unavailable"]`（Planner 原因来自真实 `build_plan`，既有稳定码不变、FIX4/FIX5 顺序契约不变） | ✅ |
| 一致性 | `Evidence.degradations == degradation_reasons`（同源） | ✅ |
| 传播 | `build_context_bundle` 产物：`retrieval_degraded/reasons/queried/skipped` 与检索层逐字段一致；Evidence provenance 映射保持 | ✅ |
| **序列化** | `serde_json::to_string(&bundle)` **不含** `SENSITIVE_DB_TABLE_INTERNAL_DETAIL`；含稳定原因串与稳定降级码 | ✅ |

### `healthy_orchestration_via_same_seam_reports_no_validation_degradation`（同一路径零注入回归）

同一 `execute_scope`、生产同形真实校验闭包、无注入 → `projects_skipped` 空、
唯一原因为真实 `planner_disabled`、Evidence 一致、证据非空——证明注入是唯一
失败来源（上一测试非空转），并回归生产闭包构造形状。✅

### 覆盖边界（如实声明）

- 注入只替换**校验结果来源**；通道执行、分类、汇总、组装、Bundle 传播、序列化
  全部走生产实现。
- `formal_records` 以空集传入 `build_context_bundle`（它是调用方供给的输入域，
  非降级传播链环节；Assembly 入口的真实采集由既有 planner_context 集成测试覆盖）。
- 「门禁 IO 失败 → Db 终止」的真实路径测试维持 FIX5 既有用例
  （`validation_io_failure_at_plan_gate_terminates_with_db_error`），本轮原样全绿。

## 6. 文件变更清单

| 文件 | 变更 | 原因 |
|---|---|---|
| `crates/pm-application/src/retrieval/service.rs` | ① `VALIDATION_INPUTS_UNAVAILABLE` 常量 + Db 分支去原始错误 + `tracing::warn!`；② `execute_scope` 私有 seam 抽取（编排主体原样移动，`validate` 注入点）；③ 测试模块 `per_project_orchestration_tests`（3 用例：完整编排 + 健康回归 + 常量金丝雀）；④ 聚合单测更新（精确断言 + 金丝雀） | R6-P2-01 + R6-P2-02 |
| `crates/pm-application/src/planner_context.rs` | `build_context_bundle`（`pub(crate)`）传播尾段抽取；`assemble_planner_context` 改为调用它（逻辑零改动） | R6-P2-02 传播路径可测 |

**未触碰**：前端（含 PR 内 4 个并行会话文件）、REST 端点、授权规则、scope 语义、
Migration、Cargo 依赖、CI 配置、FIX1–FIX5 既有测试。

## 7. 测试结果

环境：`DATABASE_URL='postgres://aipm:aipm@127.0.0.1:16433/aipm'`（127.0.0.1，
AGENTS 规则 3）；`CARGO_BUILD_RUSTC_WRAPPER=""`；Q10 按 AGENTS 规则 6 单独跑。

- FIX6 定向：`per_project_orchestration_tests` **3/3**、lib 全部 **213/213**。
- 定向回归：`planner_context` **21/21**、`planner_scope` 14/14、
  `retrieval_service` 9/9、`retrieval_traversal` 9/9、
  `retrieval_negative_matrix` 6/6、pm-api `planner_scope_boundary` 1/1。
- 四包全量 / Q10 / doctests / fmt / clippy：见 §9（实测回填）。

## 8. CI 结果

见 §9（FIX6 HEAD run 实测回填；对照 master 基线签名，非步名推断）。

## 9. fmt / clippy / 全量 / Q10 / CI（实测，2026-12-03）

- `cargo fmt -p pm-application -- --check`：**clean**（`pm-ai/src/lib.rs` 存量
  漂移维持不修）。
- clippy（`scripts/clippy.sh` 口径，`-D warnings`）：本轮改动文件 **0 命中**；
  32 个存量错误全部位于未触碰文件（与 FIX3–FIX5 记录同数同口径），未放宽检查。
- **四包全量**（`bash scripts/cargo-test.sh -p pm-api -p pm-application
  -p pm-infrastructure -p pm-mcp -E 'not (test(q10))'`，nextest）：
  **1633 run / 1631 passed / 2 failed**（1633 = FIX5 基线 1630 + FIX6 新增 3）。
  2 个失败（`pm-application::run_dispatch
  approval_gate_blocks_until_approved_evidence_exists`、
  `pm-infrastructure::migration_0011 status_check_accepts_claimed`）**单独重跑
  均绿**（1/1 与 7/7），且与 FIX6 改动区域（retrieval / planner_context）零
  交集——定性为全量并行 DB 资源竞争 flaky（该轮伴生 26 个 `_sqlx_test_%`
  泄漏库，已按 AGENTS 规则 3 清理后单独复跑）。无代码引入失败。
- **Q10 单独**（AGENTS 规则 6）：**18/18**（14 + 2 + 2）。
- doctests：pm-application **4/4**（kb-pc-contracts 无 doctest 用例）。
- CI（FIX6 HEAD run，签名直取对照，非步名推断；基点 `2bbf812d` 的两条 run
  同签名交叉印证）：

| Run | Workflow | 结论 | 实取失败签名 | master 基线对照 | 定性 |
|---|---|---|---|---|---|
| `47104184491` | PA-08 Registry Portability | failure | `Failed to connect to 192.168.2.12:16444` ×19 + spurious network error（内网 kellnr 对 GitHub runner 不可达，四 job 同因） | master `47022787699` 同签名（×19） | 基础设施问题，与本 PR 代码无关 |
| `47104184564` | Frontend CI | failure | type check / unit tests 步骤级 success，唯一失败步骤 = lint `prettier/prettier` ×60（`ai-frontend/**` 存量漂移，与 FIX6 改动零交集） | master `47022787768` 同签名（×60） | 存量基线漂移，与本 PR 代码无关 |

基点 `2bbf812d` 的两条 run（`47099644537` / `47099644543`）同签名交叉印证；
两条失败均非本轮代码问题；未放宽任何检查。

## 10. FIX1–FIX5 回归验证

| 轮次 | 保持项 | 证据 |
|---|---|---|
| FIX1/FIX2 | 入口授权（`assert_anchor_project_entry` 先于 LLM/数据访问）、NotFound 口径 | 执行入口授权类测试原样全绿（planner_context 21 内） |
| FIX3 | `From<RetrievalError>` 转换语义、NotFound 不折叠 | `retrieval_error_conversion_preserves_not_found_semantics`、`anchor_deleted_race_…` 原样全绿 |
| FIX4 | 唯一汇总点 `aggregate_degradations`、四类顺序契约、Evidence 同源 | 聚合单测 4/4 + 集成 A–E 原样全绿；`execute_scope` 内调用同一汇总点 |
| FIX5-01 | 单 Project scope 遍历不误报 / 多 Project 缺口保留 | `single_project_scope_never_reports_traversal_degradation`、`multi_project_scope_traversal_degradation_only_when_requested` 原样全绿（判定随迁 seam，行为逐字不变） |
| FIX5-02 | Rejected=正常跳过不计降级 / Db=异常跳过 degraded=true / 门禁 Db 终止（非 403）/ 稳定码不变 | `validation_io_failure_at_plan_gate_terminates_with_db_error`、`forged_project_ids…` 原样全绿；本轮 FIX6-02 测试正面复证 Db 分支行为 |
| 信息边界 |本轮新增：跳过原因不含原始数据库错误（R6-P2-01 修复目标） | 序列化金丝雀测试 |

## 11. 未解决问题和覆盖边界

1. **Caller 身份可信性**（FIX2 既有声明）、单 Project REST `query()` 同构降级
   问题（FIX4 留档）、PR 内 4 个并行会话前端文件归属——维持既有遗留，本轮未触碰。
2. 循环内异常跳过仍以 seam 注入方式覆盖（真实竞态不可确定性构造）——FIX5 §5
   声明的边界维持，本轮以完整编排测试把覆盖从「分类/聚合单元级」提升到
   「编排+传播+序列化全链」。
3. **FIX6 未经独立审查**；PR #24 保持 Open + Draft。

## 12. 状态声明

本轮**未合并、未转 Ready**；完成后停等第七轮独立审查。
