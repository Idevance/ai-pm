# PDO-03B FIX2 — 第二轮独立审查问题修复记录

| 项目 | 内容 |
|---|---|
| 日期 | 2026-12-03 |
| 分支 | `feat/pdo-03b-product-planner-read-scope`（PR #24，保持 Open + Draft） |
| 基点 | `03b3ba43`（FIX2 前最后提交；与远端一致，工作区无归属不明变更） |
| 性质 | 授权闭环修复 + PR 范围整理；不扩大功能、不改变 PDO-03B 既定范围规则 |

---

## FIX2-01 Retrieval 执行入口授权绕过

### 原始发现

`assemble_planner_context` 已核验 anchor membership，但
`resolve_planner_project_read_scope` 与
`RetrievalServiceLive::query_for_planner_scope` 均为公开函数：调用方可绕过
Assembly，直接以原始 Scope + Caller 进入 Planner Retrieval；执行入口此前只校验
caller 与 scope 的 tenant/project 一致性，**没有**校验 `caller.principal_id`
是否为 anchor Project 成员。

### 根因

授权谓词只存在于 Assembly 入口（FIX1-03 的 `planner_context` 私有函数），
执行入口未复用——授权与执行分层后出现旁路。

### 授权边界设计

以 anchor Project 为授权入口，语义（任务书 §3.2 逐条落实）：

1. 请求者必须是 anchor Project 的**有效成员**（同租户 + `core.project_member`
   + 项目非 `deleted`，即 `project_visible` 既有口径）；
2. anchor 不存在 / 跨租户 / 非成员 / 已 deleted → 统一 **NotFound**
   （不泄漏存在性）；
3. 通过后按**单层有效 Product Link** 获得同 Product 下其他 Project 的
   Planner 只读上下文；
4. **不要求** sibling Project 成员身份（用户已确认规则：只需有权访问起始
   Project）；sibling 读取依据是经验证的 Product 关联范围；
5. 不授予跨 Project 写 / 审批 / 修改权限（无任何写路径）。

### 代码修改位置

| 文件 | 修改 |
|---|---|
| `crates/pm-application/src/planner_scope.rs` | 新增 **anchor 入口授权单源**：`anchor_entry_visible` / `assert_anchor_project_entry`（`pub(crate)`，谓词 = `require_project_visible` 同款 SQL）；模块文档新增「Resolver 可见性与授权语义」「入口授权单源」「Caller 身份可信性」三节 |
| `crates/pm-application/src/retrieval/service.rs` | `query_for_planner_scope` **第 ⓪ 步**（先于 `build_plan`/LLM、通道执行、证据读取等一切数据访问）调用 `assert_anchor_project_entry`；失败 → `RetrievalError::NotFound` |
| `crates/pm-application/src/planner_context.rs` | `assert_anchor_entry` 改为**委托**单源函数（删除本地 SQL 副本）——Assembly 与 Retrieval 两入口同谓词同口径，不可能一个允许一个拒绝 |

复用说明：成员可见性查询此前以同构 SQL 散在 `pm-api/support.rs`、
`retrieval/validator.rs`、`planner_context.rs` 三处；本修复在 pm-application
内收敛为单源，**不**新建 port / ACL / 角色 / 权限表（现有 repo 层无
project-membership 可见性 port；新增 port 属于超出必要面的抽象，详见
「未解决事项」第 3 条）。依赖方向不变（pm-application 不依赖 pm-api）。

### 身份可信性处理（如实声明，不掩盖）

- **已落实**：执行入口对 `caller.principal_id` 核验的是**数据库事实**（该
  principal 是否真为 anchor 可见成员）——伪造非成员身份必被 NotFound 拒绝。
- **架构限制（已报告，非已消除）**：`RetrievalCaller` 是契约层
  （kb-pc-contracts）公开类型、字段公开，`RetrievalPort` 是公开 trait——
  当前模块边界**无法**阻止外部构造伪造 Caller（收紧构造会破坏契约与公开
  REST 路径）。身份**来源**可信性由 REST 认证层保证（JWT → `AuthedPrincipal`
  → Caller）；持有**真实成员** principal_id 的伪造 Caller 在本层与该成员
  不可区分。若需更强保证（私有 Caller 构造入口 / 内部身份类型），须契约层
  变更，超出本修复范围。

### Scope Resolver 可见性

`resolve_planner_project_read_scope` 保持 `pub`（scope 矩阵集成测试需外部
视角调用；`pub(crate)` 会切断 tests/）。文档明确：**解析 Scope ≠ 获得授权；
Scope 不是可信授权凭证**；执行入口对 principal 重新核验成员资格，持有 Scope
不能跳过任何授权检查。

### 测试证据（`tests/planner_context.rs` 新增 3 用例；真实执行入口验证）

| 用例 | 覆盖 |
|---|---|
| `execution_entry_rejects_non_member_before_planner` | 任务书 §四-1 + §四-9：非成员调 `query_for_planner_scope` → `NotFound`，**且 SpyPlanner 计数 = 0**（证明 `build_plan`/LLM 从未执行，非凭错误类型推断）；正对照：授权成员同一入口 spy 计数 ≥ 1 且到达 sibling scope |
| `execution_entry_rejects_cross_tenant_and_deleted_anchor` | §四-2 + §四-4：跨租户 caller（在 tenant2 有真实成员身份）→ NotFound；anchor 在 scope 解析后被 deleted 的竞态 → 入口重核验 NotFound |
| `entry_authorization_semantics` | §四-5/6/7/8：anchor 成员放行；请求者**非 sibling 成员**仍可读 sibling 允许范围；scope 外（他 Product）Project 不被访问（`projects_queried` 只含有效 scope）；对称性对照（B 经自己的 Q Link 读 E 合法，非绕过） |

§四-10（Assembly 检查继续有效）：既有 `unauthorized_principal_cannot_assemble`
保持绿（委托单源后语义不变）。§四-11（公开 REST 不削弱）：
`planner_scope_boundary` API 测试保持绿。

失败路径不访问 sibling 数据：membership 检查是 `query_for_planner_scope`
的第一条语句（返回即中止），spy 证明 LLM 未调用；sibling 数据访问只发生在
授权后的逐 Project 校验执行内。无写入副作用：全链 SELECT（scope 矩阵与
`planner_scope_boundary` 既有断言覆盖）。

**状态：已解决（执行入口授权闭环 + spy 顺序证据）；Caller 来源可信性为已
报告的架构限制（见上）。**

---

## FIX2-03 PR 中无关前端改动隔离

### 调查结论

- 四个前端文件（`ai-frontend/locales/{en,zh-CN}/s01/repositories.yaml`、
  `SettingsProjectRepositoriesView.vue/.test.ts`）由 commit **`457fd673`**
  （「feat(repositories): 使用公用确认弹层优化移出和全量重分析流程」）引入，
  单一独立提交，作者/推送时间为 2026-12-03 13:51（本 FIX2 工作期间），
  推送者是同一仓库的**并行开发会话**。
- 与 PDO-03B **零依赖**（纯 `ai-frontend/` 改动，不触碰任何 Rust/契约文件）。
- 该提交此前只存在于 PR #24 分支（无独立分支/PR）。

### 已执行的安全动作

新建独立保留分支 **`feat/frontend-repo-confirm-dialog`** = `457fd673` 并推送
github——前端改动已有独立归属地，后续可由其所有者开独立 PR。

### 未执行的动作与原因（如实记录，不得描述为已完成隔离）

「从 PR #24 移除」需要 rebase 重写分支历史并 force push（github 已含
`457fd673`）。本轮**不做**：

1. §五.6 明令：拆分可能覆盖其他工作 / 无法确认归属时停止并报告，不得擅自
   force push——该提交由活跃的并行会话提交并推送，其本地分支状态未知；
2. 重写历史会连带改写 FIX1/FIX2 提交 SHA，作废已交付评审的 HEAD 引用；
3. PR #24 当前含 14 文件 = 4 前端（`457fd673`）+ 10 PDO-03B，PDO-03B 部分
   自身干净。

**剩余事项**：待并行会话确认后，由仓库所有者执行
`git rebase --onto 457fd673^ 457fd673 feat/pdo-03b-product-planner-read-scope`
+ force push（或 GitHub 官方「remove commit」流程），即可完成最终隔离；
本报告不作「已完成隔离」表述。

---

## FIX2-04 文档错误码修正

实测确认（临时集成测试 → cargo 实际输出 → 删除）：

- 外部**构造** Scope：`error[E0451]`（字段私有）——文档原记录正确；
- 外部**读取**私有字段：`error[E0616]`（field ... is private）——
  `planner_scope.rs` compile_fail 注释原记 `E0609` 为**错误**，已统一为
  `E0616`（FIX1 记录文档处本就写 E0616，无需改）。

修改后 `cargo test -p pm-application --doc planner_scope` 4/4 绿
（3 compile_fail + 1 正例）。

---

## GitHub Actions 失败重核验（§8.4，不复制 FIX1 结论，全证据重取）

| 核验项 | 结果 |
|---|---|
| PR base SHA（`38da0846`）Cargo.lock | digua_* 4 crate source = 内网 kellnr `sparse+http://192.168.2.12:16444`（git show 实取） |
| PR HEAD（`03b3ba43`）Cargo.lock | 同上（4 crate 全 kellnr） |
| 本 PR 是否修改 Cargo.lock | `git log 38da0846..HEAD -- Cargo.lock` = **0 提交**（未触碰） |
| CI 失败日志具体错误 | ① `public-registry-build`：grep crates.io source 不中 → exit 1；② `windows-mirror-lock`：`Failed to connect to 192.168.2.12:16444`（内网 kellnr 对 GitHub runner 不可达）；③ `linux-test-archive`/doctests：crates.io index `transfer too slow` 网络错误 |
| 独立复现 | 本地执行 CI 同款 grep 逻辑：4 crate 均无 crates.io source → 必然 exit 1 |
| **基线比对（本轮新增决定性证据）** | **master 自身的 PA-08 run `47022787699`（commit `38da0846`，2026-12-03T02:49Z，早于本 PR 首个 run）同样 4 job 全 failure，失败原因逐字相同**（kellnr 连接超时 + 网络传输过慢） |

结论：PR 全部 CI 失败 = **基线环境问题**（内网 kellnr 对 GitHub runner 不可达
+ crates.io 出网受限 + registry 校验步骤与依赖源迁移不同步），与本 PR 代码
无关；未放宽检查、未改依赖、未换 registry 配置。

## 测试与验证汇总

- FIX2 后定向：planner_scope 14/14、planner_context 11/11（+3）、doctest
  4/4、pm-api `planner_scope_boundary` 1/1、retrieval 家族与 product/lifecycle
  家族定向回归全绿（详见 PR 描述）。
- fmt：改动文件干净（pm-ai 存量漂移未触碰）；clippy 新改代码 0 告警。
- 四包逐包全量（FIX2 提交 HEAD 上，`--skip q10`）：结果见 PR 评论与主报告
  附录 B。

## 未解决事项

1. **前端隔离未完成**：需仓库所有者授权的重写历史步骤（见 §FIX2-03）。
2. **Caller 来源可信性**：契约层公开类型的架构限制（见 §FIX2-01），如需
   消除须独立契约变更任务。
3. **成员可见性 port 化**：当前以 `pub(crate)` 单源函数收敛；若后续
   infrastructure 拆分（Phase 7 HTTP 化）需要，再评估抽象为 application
   port——本修复不预先抽象。
4. CI 基线问题（kellnr 可达性 / registry 校验步骤）属基础设施任务，本 PR
   不处理。

---

# FIX3 — NotFound 错误语义一致性（第三轮独立审查，2026-12-03）

| 项目 | 内容 |
|---|---|
| 基点 | `81001216`（FIX2 后文档提交；三方 HEAD 一致，工作区无归属不明变更） |
| 性质 | 错误语义修复；不改变授权体系、FIX2 实现与 PDO-03B 访问范围 |

## FIX3-01 错误转换修复

### 原始发现（P2）

`From<RetrievalError> for PlannerContextError`（`crates/pm-application/src/
planner_context.rs`）把 `RetrievalError::NotFound` 折叠成
`PlannerContextError::Forbidden`。并发 anchor 删除竞态下的实际链条：
Assembly ⓪ 入口检查通过 → ① scope 解析成功 → Retrieval 入口 ⓪ 重核验拦截
（FIX2-01 设计正确）返回 `RetrievalError::NotFound` → 该错误经装配调用点的
`?` 被转换成 `Forbidden`——同一 anchor 事实，Assembly 自身路径报 NotFound、
Retrieval 竞态路径报 Forbidden，语义不一致。

### 修复

`RetrievalError::NotFound(_) => PlannerContextError::NotFound`——与 Assembly
入口 / `require_project_visible` / `PlannerScopeError` 同口径（不泄漏存在性）；
`Forbidden → Forbidden`、`Invalid → Forbidden`（既有映射）、`Db → Db` 保留不变。

**Invalid 分支保留依据**：全仓 grep 证实 `RetrievalError::Invalid` **零构造点**
（唯一出现处即该转换分支本身，纯防御分支；REST 侧
`apps/pm-api/src/retrieval.rs` 已有 Invalid→400 映射）——无现有代码证据表明
该分支存在错误，按任务书要求维持既有语义不动。

### 其他转换路径审查结果（全仓 grep 核对）

| 转换路径 | 位置 | 结论 |
|---|---|---|
| `From<PlannerScopeError> for PlannerContextError` | `planner_context.rs` | ✓ NotFound→NotFound、Db→Db，正确 |
| `PlannerScopeError → RetrievalError`（执行入口 ⓪） | `retrieval/service.rs` | ✓ NotFound→NotFound、Db→Db，正确 |
| REST `map_error`（403/400/404/500） | `apps/pm-api/src/retrieval.rs` | ✓ 正确；只服务公开单项目 `query()`，`query_for_planner_scope` 无 REST 暴露 |
| 其他 `From<RetrievalError>` 实现 | 全仓 | 无（planner_context.rs 唯一） |
| `PlannerContextError` 的 REST 映射 | — | 不存在（生产调用点未接线，与 FIX1/FIX2 声明一致） |

## FIX3-02 回归测试（新增 2 用例，`tests/planner_context.rs`）

| 用例 | 覆盖 |
|---|---|
| `retrieval_error_conversion_preserves_not_found_semantics`（纯转换，无 DB） | 四分支全测：NotFound→NotFound（修复点）、Forbidden→Forbidden（消息不丢）、Invalid→Forbidden（既有映射）、Db→Db |
| `anchor_deleted_race_yields_not_found_through_context_conversion`（真实 DB） | 竞态链：scope 在 anchor 存活时解析（等价 Assembly ⓪①已过）→ anchor 删除 → Retrieval 入口重核验 `RetrievalError::NotFound` 且 **SpyPlanner 计数=0**（build_plan/LLM、通道执行、sibling 证据/正式记录读取均未发生；计划构建先于一切通道执行，计数 0 证明流程在入口检查即中止）→ 该**真实错误值**经生产 `?` 所用同一 `From` 转换 → `PlannerContextError::NotFound`；Link / sibling PC 对象 / 正式记录行数零增量（无写入副作用） |

### 真实竞态覆盖边界（如实声明）

`assemble_planner_context` 内部 ①scope 解析与 ②检索入口之间**没有测试接缝**
（同一函数内的连续 await，不引入生产竞态注入钩子——任务书禁止——无法拦截
interleaving 点）。本轮按任务书允许的等价机制验证竞态链两段（真实 DB 状态下
入口返回 NotFound + 生产传播所用同一 From 转换），`?` 传播处无其他逻辑，两段
合成即 Assembly 最终语义；**不声称已验证「删除恰发生在装配函数内部两步之间」
的端到端 interleaving**。

## 测试结果（本节 HEAD 实测）

- 定向：`planner_context` 13/13（+2）、`planner_scope` 14/14、
  `retrieval_service` 9/9、`retrieval_negative_matrix` 6/6、
  `retrieval_traversal` 9/9、pm-application doctests 4/4、pm-api
  `planner_scope_boundary` 1/1（REST 边界不变）——全部绿。
- fmt：仅剩 `crates/pm-ai/src/lib.rs` HEAD 存量漂移（本分支未触碰）；
  clippy `-p pm-application --profile clippy --all-targets`：planner/retrieval
  改动文件 0 告警（其余告警为存量文件既有项，非本轮引入）。
- 四包逐包全量与 Q10 单独跑：见 `PDO-03B-IMPLEMENTATION-REPORT.md` 附录 C。

## CI 重核验（FIX3 HEAD `48409edd`，2026-12-03）

| Run | 结论 | 根因定性 |
|---|---|---|
| PA-08 Registry Portability `47054763581` | failure（4 job 全红） | 已知基线环境问题：`Failed to connect to 192.168.2.12:16444`（内网 kellnr 对 GitHub runner 不可达），失败签名与 FIX1/FIX2 轮及 master 自身基线 run `47022787699` 逐字相同；本 FIX3 提交未触碰 Cargo.lock |
| Frontend CI `47054763529` | failure | **master 基线问题**：`~20` 个与本 PR 无关的存量文件 prettier 格式漂移（AdrView/AssistantView/DatePicker/TopBar/auth.ts 等）；**本 PR 的 4 个前端文件 0 次出现**于失败日志；master 自身同 commit 的 Frontend CI run `47022787768`（base `38da0846`，早于本 PR 全部 run）同样 failure 同因 |

补充事实：本 PR 分支此前 5 次 Frontend CI（`457fd673`→`81001216`）全部为
**cancelled**（self-hosted runner 离线、排队后被新 push 取消）——FIX1/FIX2
轮从未有 Frontend CI 真正跑完；`48409edd` 是首次完成，结果与 master 基线
一致。结论：两条 CI 失败均为基线问题，与本 PR 代码无关；未放宽检查、未改
格式配置。

## 遗留事项（承 FIX2，不变）

1. **四个前端文件仍在 PR #24**（commit `457fd673`，并行会话；保留分支
   `feat/frontend-repo-confirm-dialog` 已存在）。GitHub 当前真实 changed
   files = **15**（4 前端 + 11 PDO-03B）——FIX2 节「14 文件」系少计（漏计
   FIX2 记录文档自身），本轮修正口径；移除仍需所有者授权的历史重写，未执行。
2. Caller 来源可信性：契约层公开类型的架构限制（FIX2-01 如实声明，本 FIX3
   不改变该状态）。
3. PA-08 CI 基线环境问题（内网 kellnr 对 GitHub runner 不可达），与本 PR
   代码无关。
