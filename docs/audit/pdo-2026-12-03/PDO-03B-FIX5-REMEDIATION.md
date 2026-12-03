# PDO-03B FIX5 — 第五轮独立审查问题修复记录（R5-P2-01/02 降级状态误报与漏报）

| 项目 | 内容 |
|---|---|
| 日期 | 2026-12-03 |
| 分支 | `feat/pdo-03b-product-planner-read-scope`（PR #24，保持 Open + Draft，不合并、不转 Ready） |
| 基点 | `12335171`（FIX5 前最后提交；本地 / origin / github 三端一致，工作区 clean） |
| 性质 | **仅**两项降级状态缺陷修复；不改变授权规则、FIX1–FIX4 已验收逻辑、scope 语义、公开 REST Retrieval 行为、Migration/Schema |
| 审查状态 | **未经独立审查**（等待第六轮；本文件不得被引述为「已通过审查」） |

---

## 1. 原始发现（第五轮独立审查）

| 编号 | 发现 | 后果 |
|---|---|---|
| R5-P2-01 | 单 Project scope 请求关系遍历时被误报 `planner_scope_traversal_anchor_only` 降级 | anchor 已覆盖整个可访问范围（scope 内无 sibling），不存在遍历能力缺口，`degraded=true` 是误报 |
| R5-P2-02 | 逐 Project 校验失败把 Project 放入 `projects_skipped`，但整体降级状态不反映 | 数据库读取失败导致的跳过被静默处理：部分证据 + `projects_skipped` 非空 + `degraded=false`，上层误认为结果完整 |

## 2. 根因

### R5-P2-01

`query_for_planner_scope` 把遍历降级判定为 `wants_traversal`（仅「计划是否请求
关系遍历」），未判定「scope 是否实际存在未覆盖的 sibling」。遍历 V1 仅在 anchor
执行，降级的前提是**存在 anchor 之外的可访问 Project 而其结构化遍历未执行**；
单 Project scope 的 anchor 遍历覆盖范围 = 整个 scope，两者被混为一谈。

### R5-P2-02

校验入口 `validate_for_planner_scope` 把两类性质完全不同的失败折叠进同一个
`ValidationReport`：IO 事实收集失败（数据库故障）被合成为 `id="io"` 的检查项，
与契约纯函数的授权裁决拒绝**不可区分**。编排循环对所有失败一律「跳过并记录、
不计降级」——基础设施故障被当成了正常业务跳过（静默漏报）。

## 3. 修复方案

### FIX5-01（service.rs）

遍历降级判定改为 **`wants_traversal && scope_has_sibling(scope)`**：

```rust
fn scope_has_sibling(scope: &PlannerProjectReadScope) -> bool {
    scope.projects().iter().any(|p| p.project_id() != scope.anchor_project_id())
}
```

- 单 Project scope + 请求遍历 → 不产生 anchor-only 码（anchor 遍历已覆盖全部）。
- 多 Project scope + 请求遍历 → 保留 anchor-only 码（sibling 结构化遍历缺口不变，
  仍随 PDO-03D 设计）。
- 遍历**执行**行为不变（仍然只在 anchor 上执行）；不扩大 scope、不增加关系传播、
  不绕过授权——只是误报修正。

### FIX5-02（validator.rs + service.rs）

**结构化区分两类失败**（不再靠检查项 id / 字符串嗅探）：

```rust
pub enum PlannerScopeValidationError {
    Rejected(ValidationReport),  // 授权/合规裁决（权限语义）
    Db(sqlx::Error),             // 校验 IO 事实读取失败（基础设施故障，非授权语义）
}
```

编排循环按**唯一生产分类点** `classify_per_project_validation` 处置：

| 失败类型 | 分类 | 处置 | 降级状态 |
|---|---|---|---|
| 契约校验拒绝（成员资格/跨域/历史/白名单/敏感/查询安全） | **正常跳过** | `projects_skipped` 留痕（渲染报告），继续其余 Project | **不计降级**——遵守既有授权语义，不把权限问题伪装成降级，也不伪装成成功（留痕 ≠ 消失） |
| 校验 IO 读取失败（数据库故障） | **异常跳过** | `projects_skipped` 留痕（`validation inputs unavailable: …`），继续其余 Project（保留部分结果） | **必置降级**：`degradation_reasons` 追加稳定码 `planner_scope_project_validation_unavailable` → `degraded=true`，Evidence / Bundle 全链一致 |

**门禁（②b anchor 计划级校验）明确终止**：门禁失败时无任何已校验计划、不存在
「部分结果」，终止是唯一安全语义（任务书要求 5）。

- `Rejected` → `Forbidden("retrieval plan rejected: …")`，消息与既有行为逐字一致
  （公开 REST 403 语义不变；恶意计划拒绝测试原样通过）。
- `Db` → `RetrievalError::Db`（REST 500）。**行为修正如实声明**：此前门禁 IO
  失败被误标为 `Forbidden`（数据库故障伪装成授权拒绝）；本轮按任务书要求 5
  「明确错误终止 + 正确错误语义」改为 `Db`。授权判定本身零改动——同一请求的
  成功/拒绝结论不变，只有基础设施故障的**错误类别**由 403 修正为 500。
  NotFound / Forbidden 的授权语义（FIX1/FIX3 交付物）未触碰。

**循环内异常跳过的可达性（如实）**：门禁与逐 Project 校验读同一 IO 事实
（relationship 白名单查询，仅 relationship 通道计划触发）。门禁通过后循环内
IO 失败在生产中源于瞬时故障（门禁成功与循环读取之间库状态变化）；确定性复现
该窗口需要竞态注入（任务书禁止），故该分支的**分类与聚合逻辑**以真实错误值
单测验证，门禁处的**终止语义**以真实生产路径集成测试验证（见 §5）。

## 4. 统一降级状态契约（FIX5 后）

| 层 | 语义 |
|---|---|
| `PlannerScopeQuery.degraded` | 任一降级即 true：Planner 计划降级 ∪ 通道不可用 ∪ 遍历受限（有 sibling 时）∪ Project 校验 IO 不可用 |
| `PlannerScopeQuery.degradation_reasons` | 确定性顺序：Planner 原因 → 通道不可用码（收集序）→ `planner_scope_traversal_anchor_only` → `planner_scope_project_validation_unavailable`；去重；与 Evidence 同源同序 |
| `EvidenceBundle.degradations` | 同一 `Vec` 同源喂给组装器（结构上不可能不一致） |
| `PlannerContextBundle.retrieval_degraded` / `retrieval_degradation_reasons` | 直接透传 `PlannerScopeQuery` 对应字段 |
| `projects_skipped` | 两类跳过均留痕（正常/异常 + 原因串）；**不替代** `degraded` 标志 |

原因码设计：FIX1–FIX4 全部既有码保留不改；新增唯一码
`planner_scope_project_validation_unavailable`（类别 4「Project 校验导致结果
不完整」），排在既有三类之后——FIX4 的顺序契约（Planner → 通道 → 遍历）不变，
只做尾部追加。

## 5. 新增测试及实际覆盖

### 集成测试（tests/planner_context.rs，全部走真实生产路径）

| 场景 | 用例 | 断言要点 | 结果 |
|---|---|---|---|
| 单 Project + 请求遍历 | `single_project_scope_never_reports_traversal_degradation` | 脚本化 relationship 计划（`wants_traversal=true`）+ anchor-only scope → `degraded=false`、无 anchor-only 码；Evidence 一致；正对照 anchor 证据非空（非空转）；Assembly 层同状态 | ✅ |
| 多 Project + 请求遍历 | `multi_project_scope_traversal_degradation_only_when_requested`（执行入口层；FIX4 测试 C 为 Assembly 层） | `degraded=true` 且**恰好** `["planner_scope_traversal_anchor_only"]`；Evidence 一致 | ✅ |
| 单 Project + 不请求遍历 | 同用例②（pc_entity 计划）→ 零降级 | ✅ |
| 多 Project + 不请求遍历 | 同用例②；另 FIX4 测试 A（`all_normal_scope_query_reports_no_degradation`）已覆盖 → 零降级 | ✅ |
| Project 校验 IO 失败（终止语义） | `validation_io_failure_at_plan_gate_terminates_with_db_error` | 正对照（白名单健康 → 成功且含缺口码）→ 删 `pc.relationship_type.status` 列（无 FK 依赖，生产错误路径注入）→ `RetrievalError::Db`（非 Forbidden、非部分结果成功、不渲染 plan rejected） | ✅ |
| Project 校验成功 | FIX4 测试 A / `forged_project_ids…` ②（`projects_skipped` 空、无额外降级）存量覆盖 | ✅ |

### 模块内单测（service.rs `degradation_aggregation_tests`，真实错误值/真实校验报告驱动）

| 用例 | 覆盖 | 结果 |
|---|---|---|
| `keeps_all_reasons_when_planner_and_retrieval_degrade_together` | 四类并存：全保留、顺序 Planner→通道→遍历→校验不可用、无重复 | ✅ |
| `dedupes_repeated_codes_and_stays_empty_when_healthy` | 去重；健康 → 空；仅校验不可用 → 唯一稳定码 | ✅ |
| `per_project_validation_classification_separates_normal_from_abnormal` | 分类点：真实 `sqlx::Error` → 异常跳过（基础设施语义）；**真实生产校验报告**（`validate_plan` 对 `project_visible=false` 的拒绝）→ 正常跳过（渲染报告、无基础设施语义） | ✅ |
| `planner_scope_validation_error_variants_are_structurally_distinct` | 两类失败结构化区分的存在性证明（Db 变体包裹原始 sqlx 错误） | ✅ |

### 覆盖边界（如实声明）

1. **循环内异常跳过的端到端确定性复现不可达**（§2 所述竞态窗口）：分类与聚合
   逻辑以真实错误值单测覆盖，门禁终止语义以真实路径集成测试覆盖；两者合成
   即循环分支语义（分类点是被循环实际调用的生产函数，非测试专用构造）。
2. 「多 Project 部分失败、成功证据保留」的端到端形态同理不可确定性构造；
   部分结果 + `degraded=true` + 稳定码 + 留痕的组合由单测逐环验证。

## 6. 测试与验证汇总（实测）

环境：`DATABASE_URL='postgres://aipm:aipm@127.0.0.1:16433/aipm'`（127.0.0.1，
AGENTS 规则 3）；`CARGO_BUILD_RUSTC_WRAPPER=""`；Q10 按 AGENTS 规则 6 排除
单独跑。

- 定向：`planner_context` **21/21**（FIX4 后 18 + FIX5 新增 3）、
  `planner_scope` 14/14、`retrieval_service` 9/9、`retrieval_traversal` 9/9、
  `retrieval_negative_matrix` 6/6、pm-api `planner_scope_boundary` 1/1、
  模块内单测 4/4。
- **四包全量**（`bash scripts/cargo-test.sh -p pm-api -p pm-application
  -p pm-infrastructure -p pm-mcp -E 'not (test(q10))'`，nextest）：
  **1630 passed / 0 failed / 0 skipped**，无重跑（= FIX4 基线 1622 + 本轮
  新增 3 集成 + 2 单测 + 分支上并行会话测试增量）。
- **Q10 单独**（AGENTS 规则 6）：`cargo test -p pm-application --test
  q10_race_closure --test q10_r3_snapshot_check --test q10_classify_matrix`
  → **18/18**（14 + 2 + 2），无重跑。
- doctests：`cargo test --doc -p pm-application -p kb-pc-contracts` →
  pm-application **4/4**（kb-pc-contracts 无 doctest 目标用例）。

## 7. 对 FIX1–FIX4 的影响核验

- **FIX1/FIX2（授权规则）零改动**：`assert_anchor_project_entry` 调用点、谓词、
  执行顺序（先于 build_plan）未触碰；执行入口授权测试（SpyPlanner 计数断言）
  原样全绿。
- **FIX3（错误语义）零改动**：`From<RetrievalError> for PlannerContextError`
  未触碰；`retrieval_error_conversion_preserves_not_found_semantics` /
  `anchor_deleted_race_yields_not_found_through_context_conversion` 原样全绿；
  NotFound 口径不变。
- **FIX4（降级汇总）零回退**：`aggregate_degradations` 既有三类顺序契约不变
  （仅尾部追加第四类）；既有原因码全部保留；FIX4 五组测试（A–E）原样全绿。
- **scope / Link / anchor / sibling 授权边界**：`planner_scope.rs` 零改动；
  Product Link 展开规则、`planner_context.rs` 装配与 `unavailable_domains` /
  `secret_gate_status` 未触碰。
- **4 个前端文件未触碰**（PR 内并行会话 `457fd673` 的 `ai-frontend/**` 改动
  原样保留，本轮零交集）。

## 8. 范围外与遗留（如实）

1. **Caller 身份可信性**（FIX2 既有架构限制）不变：`RetrievalCaller` 是契约层
   公开类型，模块边界无法阻止外部构造；身份来源可信性由 REST 认证层保证。
2. 单 Project REST `query()` 路径的同构降级问题（FIX4 留档项）维持不修——
   任务书禁止事项未解除。
3. **PR #24 仍混有并行会话的 4 个前端文件**；本轮未触碰、未隔离、未 rebase。
4. CI 基础设施问题（PA-08 内网 kellnr 不可达 / Frontend 存量 prettier 漂移）
   维持基线定性，见 §9。

## 9. fmt / clippy / CI（实测，2026-12-03）

- `cargo fmt -p pm-application -- --check`：**clean**（全仓 `cargo fmt --check`
  仅剩 `pm-ai/src/lib.rs` 存量漂移——已知基线，按既有记录不修）。
- `cargo clippy --profile clippy -p pm-application --all-targets -- -D warnings`
  （repo `scripts/clippy.sh` 口径）：报 32 个错误，**全部位于本轮未触碰的存量
  文件**（`workspace_reclamation.rs` / `repository/ssh_key.rs` / `projc/proposal.rs`
  / `pc/proposal.rs` / `ai_context_items.rs` 等，与 FIX3/FIX4 记录的存量 warning
  口径一致）；本轮改动文件（`retrieval/service.rs` / `retrieval/validator.rs` /
  `src/planner_context.rs` / `tests/planner_context.rs`）**零命中**。未放宽任何检查。
- CI（**FIX5 HEAD `eda5b615`** 的 run，与 master 基线逐条对照日志签名，非仅比对
  步骤名；FIX5 前基点 `12335171` 的两条 run `47067193156` / `47067193014` 同签名，
  交叉印证与 FIX5 提交无关）：

| Run | Workflow | 结论 | 实取失败签名 | master 基线对照 | 定性 |
|---|---|---|---|---|---|
| `47099644537` | PA-08 Registry Portability | failure | `Failed to connect to 192.168.2.12:16444` ×19 + `spurious network error` ×54（内网 kellnr 对 GitHub runner 不可达；public-registry-build / linux-test-archive / Linux doctests / windows-mirror-lock 四 job 同因，shard 跳过） | master run `47022787699` 同签名（connect ×19 + spurious ×58，本轮实取） | 基础设施问题，与本 PR 代码无关 |
| `47099644543` | Frontend CI | failure | 步骤级：type check / **Frontend unit tests 全过（success）**，唯一失败步骤 = `ESLint and Prettier`（`prettier/prettier` ×60，22 个失败文件全部在 `ai-frontend/**`：release-guard.ts / designs.ts / TopBar.test.ts / DatePicker / AssistantView / AdrDetailView / TechnicalDesign* / DiscoveryView 等），Production build 因此 skipped；FIX5 改动 4 文件全在 `crates/pm-application/**` + docs，**与失败文件零交集** | master run `47022787768` 同签名（prettier ×60，逐条同因，本轮实取） | 存量基线漂移，与本 PR 代码无关（PR 内 4 个并行会话前端文件亦不在失败清单） |

两条失败均非本轮代码问题；未放宽任何检查。
