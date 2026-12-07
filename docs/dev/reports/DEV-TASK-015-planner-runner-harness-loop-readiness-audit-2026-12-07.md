# DEV-TASK-015 — Planner → Runner → Harness 派发回路就绪度审计报告

- Goal: DEV-GOAL-001
- Task: DEV-TASK-015（DISCOVERY，只读）
- Observed: 2026-12-07
- Repository: luqizheng/ai-pm
- Branch: `discovery/dev-task-015-harness-loop-readiness`（自 github/master 创建）
- Base: github/master `8b3cdf4e997baa0d9f6acb77d38ed93b1cf902d1`（preflight 时记录；origin SSH 当日不可达，github 为权威远端）
- AOR 引用基线: PR #29 架构审查基线 `f4c9aabc`；`git log f4c9aabc..8b3cdf4e` 确认两基线之间**全部为 docs 提交，零代码变更**，因此 AOR 代码结论可平移到本基线，关键项已在本任务中独立复核
- Status: 调查完成；最终判定 **全链未具备运行态能力（NOT OPERATIONAL END-TO-END）**，其中 Model A Git 交付最小闭环与 Model B 通道验证链为代码级 IMPLEMENTED

证据分级口径（本报告全文适用，不互相提升）：

| 级别 | 含义 |
|---|---|
| SOURCE_VERIFIED | 本任务在 `8b3cdf4e` 上直接读取源码/迁移并给出 file:line |
| TEST_VERIFIED | 本任务于 2026-12-07 实际执行并取得退出码/计数 |
| CI_VERIFIED | GitHub Actions run 元数据/注解实际查询结果 |
| RUNTIME_VERIFIED | 真实部署栈运行事实（本任务未取得） |
| DOCUMENTATION_ONLY | 仅文档/设计稿声明 |
| NOT_VERIFIED | 未取得任何一级证据 |

调查方法：5 路并行源码追踪（Goal→Task 链 / Model A / Model B / MCP 鉴权 / Delivery→Review→验收+测试盘点）+ 对 6 项最承重结论的独立抽查复核 + PR#38 竞态测试本地重跑 + CI run 实查。下文 file:line 均为本任务追踪所得；标注「抽查复核」的项为审计者亲自二次验证。

---

## 1. 结论摘要

1. **业务权威链（AI-PM 仓内）已基本成形**：Goal→Task 创建→Task 契约→Run 创建与七门资格→Policy Snapshot→claim（A/B 单一事务模板）→lease/generation fencing→Git 交付→Review 锚定→人工验收裁决，每段都有实现与真库测试。
2. **执行基础设施链断在两处，两处都是硬断**：
   - **Model B（SEM 标准模式）**：Platform→SEM 的提交受理/状态同步/释放三段已实现（通道验证级），但 **SEM 派发的 Run 在仓内无法到达成功终态、无法交付**——SEM 路径从不签发 lease，`pm_submit_result` 的 fencing 对其必然拒绝；SEM→Runner→Harness 三段在所有相关仓库中均不存在（SEM Runner 调度派发未实现、双 Runner 无 Data Channel client、执行引擎为空）。
   - **Model A（用户交互模式）**：claim→context→progress→submit 的**执行闭环**成立（c16 双入口互斥测试背书），但**「用户交互」本体缺失**——`pm_report_interaction` 显式拒绝 human 模式、无任何让 Model A 进入等待/恢复的工具、人工成果粘贴归因零实现、非 Git 交付零实现。
3. **当前唯一能真正完成任务的执行路径是遗留 `apps/ai-pm-runner` 直连 Platform MCP 路径**，它仍是部署默认（compose 注释明示），且绕过 SEM——与「SEM 唯一 Runner 控制面」的目标架构并存，构成双重派发风险；`AI_PM_RUN_DISPATCH` 开关已死（读取函数全仓零调用者），配置注释与代码激活条件脱节。
4. **PR#38 已把 SEM submit/claim 竞态从「候选」升级为「确定性复现的缺陷」**：本任务在 PR#38 HEAD `d3028df2` 本地重跑 6/6 全绿（TEST_VERIFIED），测试证明 SEM 受理返回后条件 UPDATE 影响 0 行、claim 已持有 Run——而生产代码未修（claim 候选 SQL 只排除 `executor_kind<>'sem'`，不排除 `sem_request_id IS NOT NULL`），竞态失败后 SEM 侧 execution 成为永久孤儿（同步与释放清扫均按 `executor_kind='sem'` 过滤，孤儿两条都进不去，也无补偿分支）。这些用例从未在 CI 运行（PR#38 CI「Linux full tests shard skipping」）。
5. **安全面**：MCP 26 个注册工具仅 12 个有权限映射（fail-open，未映射实为 14 个）；`pm_confirm_document_proposal`/`pm_veto_document_revision` 仍在 MCP 面（与「人工确认不入 MCP」红线矛盾）；Harness 委托授权（Run-bound delegated grant）零实现。

---

## 2. 验收矩阵（Task §7 A1–A9）

| ID | 判据 | 结果 | 关键证据 |
|---|---|---|---|
| A1 | Goal-to-Task 路径识别 | **PASS** | Goal=`ai.project_document(doc_key='project-goal')`（`project_goal.rs:88`）；AI 通道 A=Discovery 写回→`pm_write::create_task`（`discovery_writeback.rs:1257-1300`→`pm_write/task.rs:91-109`）；通道 B=Planner draft 修订→人批→`materialize_plan`（`task_plan.rs:891-961`）；`create_task` 已无 require_human（`task.rs:20-27` 注释，PA-06-02/04 裁决），真闸在 `draft→ready`（`task.rs:565,575`）。SOURCE_VERIFIED |
| A2 | Model A 路径（claim/launch/MCP/提交） | **PASS（执行闭环）／FAIL（交互语义）** | `claim_core` 单一事务模板（`claim.rs:323`，A/B 共用，`execution_mode='human'` @911-922）；`c16_dual_entry_concurrency_keeps_one_active_run`（`run_context.rs:814-842`，断言恰一入口成功+活跃 Run ≤1）；`pm_report_interaction` spawn-only 显式拒绝 human（`interaction.rs:138-145`）。SOURCE_VERIFIED |
| A3 | Model B 路径（SEM/Runner/Harness/恢复） | **PARTIAL（通道验证级）** | Platform→SEM：`prepare_and_submit`（`sem_dispatch.rs:69-291`）+`sync_round`（:322-362）+`release_terminal_round`（:562-634）；SEM→Runner：NOT IMPLEMENTED（SEM main `4c4bce7` http.rs:30-31 仅 execution+identity 路由；双 Runner 无 Data Channel client，见 DEV-TASK-003 报告 §6 矩阵）；Harness 启动委托链 NOT IMPLEMENTED。SOURCE_VERIFIED + DOCUMENTATION_ONLY（跨仓部分引用 DEV-TASK-002/003） |
| A4 | 共享权威验证（Task/Run/Lease/Delivery/Review） | **PASS** | A/B 共用 `claim_core` 与同一 `delivery.task_run` 行；lease token sha256+generation 双验证（`run_context.rs:124-157`，抽查复核）；c16+c19+c23 测试背书；四态分离 submitted/reviewing/completed + integration_status + review_verdict（`pm-domain/task.rs:15-38`、`0001_baseline.sql:1932-1960`）。SOURCE_VERIFIED |
| A5 | 安全边界评估（身份/委托/权限） | **PARTIAL / CHANGES REQUIRED** | require_bearer/JWKS/service-拒绝/cross-tenant 拒绝/fail-closed 全在（`apps/pm-api/src/auth.rs:211-383`）；cpk 实时查库四项验证（`device_credential.rs:277-308`）；**权限矩阵 fail-open**：26 注册 vs 12 映射（`server.rs:73-576` vs `auth.rs:574-586`），`required_tool_permission` 未列出返回 None 放行（`auth.rs:643-653`）；confirm/veto 仍在 MCP 面（`auth.rs:578-579` vs 注释红线 `571-572`）；delegated grant 零实现（全仓无 grant/ticket/bootstrap 表）。SOURCE_VERIFIED |
| A6 | 结果与验收路径（Delivery/evidence/人工验收） | **PASS（Git 交付）／MISSING（非 Git）** | `pm_submit_result` 七步单事务管线+9 个机器可读驳回码（`delivery/mod.rs:55-98,400+`）；双哈希 Review 锚（`review/anchor.rs:93-123`）+漂移检测 409 anchor_drift（`review/decide.rs:541-560`）；人工裁决 `POST /v1/pm/review-approvals/{id}/decision`（`pm_reviews.rs:35-42`）+`require_human_principal` 查库人类主体（`support.rs:147-167`）；D2 人工完成双层人类门（`transition.rs:250-314`）。非 Git 交付：无任何表把非 Git 产物挂到 task_run。SOURCE_VERIFIED |
| A7 | 测试分类 | **PASS** | 见 §5。单测/集成/前端 E2E/脚本级 E2E 齐备；**跨服务 Platform→SEM→Runner 真全链 E2E 仓内 MISSING**（`sem_dispatch.rs` 全部用 mock port）。SOURCE_VERIFIED |
| A8 | 差距分级 | **PASS** | 见 §4：P0×3、P1×5、P2×4、P3×3，逐条带证据。 |
| A9 | 后续任务建议 | **PASS** | 见 §6，全部标注依赖与授权门，未自动创建。 |

---

## 3. 能力矩阵（按工作流阶段）

状态口径：IMPLEMENTED=代码实现且有测试证据；PARTIAL=有实现但有明确缺口；MISSING=无实现；DESIGN_ONLY=仅设计文档；BLOCKED=被上游依赖阻断。

| # | 阶段 | Model A | Model B | 证据（file:line / 来源） | 主要缺口 | 阻断依赖 |
|---|---|---|---|---|---|---|
| 1 | Goal 捕获与正式化 | IMPLEMENTED（平台共用） | 同左 | `project_goal.rs:88`；`load_official_goal` | —（Web/文档面另有 docs/dev Markdown 模拟层，operating-model.md §7 自认非运行时） | — |
| 2 | 需求分析 / Planner | PARTIAL（平台共用） | 同左 | 通道 A `discovery_orchestrator.rs:1155`+`discovery_writeback.rs:1138`；通道 B `plan_decomposition.rs:248`→`task_plan.rs:891-907` | 编排默认 off（`AI_PM_DISCOVERY_ORCHESTRATOR`）且 fail-soft 静默（`discovery_orchestrator.rs:1203-1291`，错误仅 WARN 无死信）；task_type 恒 NULL | 开关治理+失败可见性 |
| 3 | Task 创建与契约 | IMPLEMENTED（平台共用） | 同左 | `pm_write/task.rs:91-116`（status=draft+Revision 冻结）；RunContract（`run_context.rs:202-231`）；Revision 不可变 `0042`，Run 钉定 fail-closed（`port.rs:35-39`） | task_type 自由 TEXT 且 AI 通道不写（`0001_baseline.sql:1697`）；run_context 读活行非钉定 Revision | Task Type Catalog（AOR-05）；读侧接线 |
| 4 | Task ready 与角色分派 | PARTIAL（平台共用） | 同左 | `mark_task_batch_ready`（`task.rs:565,575` require_human）；TaskReadyHandler 自动按角色解析承接人（`outbox_handlers.rs:108-219`） | 解析落空→`task_waiting(no_executor_available)` 永久等待，无自动重试器 | dev_agent 角色目录运维 |
| 5 | Run 创建与门禁 | IMPLEMENTED（平台共用） | 同左 | TaskReadyHandler→`insert_task_run`（`outbox_handlers.rs:243`）；七门 `policy.rs:136-231`；Policy Snapshot 内容寻址 composed-v2（`policy_composition.rs:74-121`）写入于 claim 成功（`claim.rs:986-1022`，抽查复核） | 默认拒绝：未配置 policy_scope 则一律 deny（设计如此，需配置前置） | 策略层配置 |
| 6 | claim / lease / fencing | IMPLEMENTED | 不适用（SEM 路径不签发 lease） | `claim_core` `claim.rs:323-1069`；token sha256+generation+绝对 deadline（`run_context.rs:124-157`，抽查复核）；c16/c19/c23 | —（执行闭环本身） | — |
| 7 | Harness 启动与监督 | 不适用（用户自启动，DOCUMENTATION_ONLY 语义） | MISSING（SEM 腿） | 遗留 runner 完整实现：`runner_loop.rs:252-461` 自领→`adapter.rs:135` spawn zcode/codex/dsh/custom；SEM 腿：SEM main 无 Runner 执行通道（http.rs:30-31，抽查复核），双 Runner Data Channel client ABSENT（DEV-TASK-003 §6） | Runner 选择/启动/监督在 SEM 路径整段缺失；Windows README 仍称 WSS（X-03 未修） | SEM Data Channel wire-freeze（PR #23/#24/#28 Draft）+双 Runner client 实现+身份 host 接线（R2 分支未合） |
| 8 | Harness bootstrap 与委托授权 | MISSING | MISSING | McpBootstrapJson 仅连接事实无凭据（PR#29 AOR-04）；全仓无 grant/ticket/bootstrap 实现（本任务全仓检索） | Run-bound delegated grant / allow-list / 撤销整链 | SEM-D-02 设计批准+平台实现 |
| 9 | 进度/心跳/取消/超时/恢复 | PARTIAL | PARTIAL | 续租=唯一心跳（`run_context.rs:792-818`）；取消 `run_executor.rs:33`+release 补偿；**无主动超时清扫**（deadline 仅续租时被动生效；claim 回收分支排除 sem run，`claim.rs:348/366`，抽查复核）；SEM run 竞态孤儿无同步无释放无补偿（`sem_dispatch.rs:259` 无 else 分支，抽查复核） | SEM 路径超时终止缺位；孤儿回收排除 sem | F-01/F-02 修复 |
| 10 | 交付提交（Delivery） | IMPLEMENTED（仅 Git） | **MISSING（SEM run 无法提交）** | 七步管线+git 验证链（`delivery/mod.rs:400+`+`git_verify.rs:74-175`）；**SEM run 无 lease_token_hash→`verify_row` 一律 Forbidden（`run_context.rs:131`，抽查复核）；`sync_round` 永不写 succeeded（grep 全文件仅 release 过滤器出现 succeeded）** | 非 Git 交付零实现；SEM run 成功终态路径不存在 | F-01（Model B 成功回传语义裁决） |
| 11 | Review / 独立审查 | IMPLEMENTED（Git 交付） | 同左 | enqueue→review_step（`review/mod.rs:17-25`）；双哈希锚+漂移 409（`review/anchor.rs:93-123`、`decide.rs:541-560`） | 来源归因（human/harness/mixed）未统一（AOR-06） | 通用 Delivery Envelope |
| 12 | 人工验收 | IMPLEMENTED（Git 交付） | 同左 | 裁决端点+查库人类主体（`pm_reviews.rs:35-42`+`support.rs:147-167`）；资格徽标唯一实现（`acceptance_overview.rs:133-158`）；Product 级追加式验收（0045） | 验收不要求 interactive auth_mode（`support.rs:140-146` 注释自认与 require_human_decision_context 差异） | 视裁决是否收紧 |
| 13 | 知识 Intake 路由 | PARTIAL（平台共用） | 同左 | intake_record/intake_task 原子受理（AOR-08 PASS 项） | Task Delivery→Intake 统一接线未证明（AOR-08 NOT IMPLEMENTED 项） | AOR-08 实施要求 |

---

## 4. 缺陷与差距分级（Findings）

### P0 — 使目标链路不具备运行态能力的硬断点

**F-01（P0）Model B 的 SEM Run 无法到达成功终态、无法交付。**
SEM 派发路径从不 claim、不签发 lease（`prepare_and_submit` 只落 `executor_kind='sem'`）；`pm_submit_result`/`accept_executor_result` 均要求 lease token hash 匹配（`run_context.rs:131`：hash NULL 一律 Forbidden，抽查复核），`sync_round` 只推进到 running、永不写 `succeeded`。因此即使 SEM→Runner→Harness 腿将来接通，仓内也没有任何代码能让 SEM Run 以「成功+交付」收尾。**当前 Model B 全链=通道验证（submit/sync/release），不是可完成任务的执行模式。** 证据：SOURCE_VERIFIED（`sem_dispatch.rs:305-317,364-555`；`delivery/mod.rs:434-441`）。

**F-02（P0）SEM submit/claim 竞态：已确定性复现（PR#38），生产未修，失败后果为永久孤儿。**
- 事务顺序：`sem_request_id` 持久化+提交事务（`sem_dispatch.rs:200-212`）→ 事务外网络调用（:223-245）→ 条件 UPDATE `WHERE status='queued' AND executor_kind IS NULL`（:249-258，抽查复核）。
- claim 候选查询只排除 `executor_kind <> 'sem'`，**不排除 `sem_request_id IS NOT NULL`**（`claim.rs:439-451`，抽查复核）。
- PR#38 @`d3028df2` 的 `model_a/model_b_can_claim_run_while_sem_submit_is_blocked` 确定性复现：SEM Submit 阻塞期间 claim 成功、SEM 受理返回后条件 UPDATE 影响 0 行。**本任务 TEST_VERIFIED：2026-12-07 在 `d3028df2`（worktree ai-pm-dt7-wt，DATABASE_URL=postgres://aipm:aipm@127.0.0.1:16433/aipm）重跑 `cargo test --locked -p pm-application --test sem_dispatch`＝6 passed / 0 failed / 0.82s / EXIT=0**；运行后 `_sqlx_test_%` 泄漏库=0。
- 失败后果不对称：竞态发生时 SEM 侧 execution 已受理（202），但 Platform 侧 Run 已被另一入口持有；该 execution 因 `sync_round` 与 `release_terminal_round` 都按 `executor_kind='sem'` 过滤而**永远不会被同步或释放**（`sem_dispatch.rs:322-331,562-575`，抽查复核），且条件 UPDATE 失败分支无补偿代码（:259 仅 `if updated == 1`）。
- 证据分级修正：DEV-TASK-007 之前该竞态为「P1 候选，未复现」；PR#38 的确定性测试通过即**复现成立**——竞态是确证缺陷（生产行为如测试所断言），修复仍未实施（PR#38 仅改测试断言列名，无生产代码变更，`git diff 8b3cdf4e...d3028df2`＝6 文件 +401/−3 全为测试与文档）。
- CI 从未运行过这些用例：PR#38 CI run 47720377971（head_sha=`d3028df2`，CI_VERIFIED）4 job fail（Linux workspace doctests exit 101 / linux-test-archive exit 102 / windows-mirror-lock / public-registry-build 10s）+「Linux full tests (shard x/4) skipping」；同因失败在旧 HEAD 5e09807e（run 47718352808）与 master 近期 run（43c83d07/96c5382f/38da0846 均 failure）同样出现——红为存量基线（public-registry-build 步骤=「Verify all Digua crates resolve from crates.io」，Cargo.lock digua_* 未指向 crates.io，DEV-TASK-008 元数据已定性），与本 diff 无关，但也意味着 diff 引入的测试**没有任何 CI 运行证据**。

**F-03（P0）双重控制面并存且开关治理失效。**
- 遗留 `apps/ai-pm-runner`（`runner_loop.rs:252-461`）经 Platform MCP 自领 Run（`pm_list_tasks→pm_claim_task→spawn 外部 CLI→pm_report_progress→pm_poll_commands→pm_ack_command`），零 SEM 引用，与「SEM 唯一 Runner 控制面」目标并存（X-01）。
- `AI_PM_RUN_DISPATCH` 开关已死：读取函数 `DispatchMode::from_env`（`run_dispatch/mod.rs:125-127`）**全仓零调用者**（grep 验证，抽查复核）；SEM 循环实际激活条件=SEM_* 签名密钥四件套齐备（`apps/ai-pm-worker/src/main.rs:154-194`）。
- compose 注释与代码脱节：`infrastructure/full-dev/docker-compose.ai-pm.yml:145-152` 仍宣称「off=走 ai-pm-runner/MCP 完成真实任务（生产默认）；on=验证 submit/poll/release 通道」，但 off/on 已无人消费；同文件 :164 硬编码 `SEM_BASE_URL: http://sem-server:8080`——密钥一旦配置，SEM 派发即激活，与 ai-pm-runner 同时在场（runner 以预编译二进制分发 `AI_PM_RUNNER_DIST_DIR` :84）。竞态 F-02 未修前，两控制面对同一 queued Run 的争夺窗口是真实存在的。

### P1 — 安全与能力缺口

**F-04（P1）MCP 权限面 fail-open 与人工确认红线矛盾。**
26 注册工具 vs 12 权限映射（`server.rs:73-576` vs `auth.rs:574-586`，抽查复核）；未映射 14 个（AOR-07 声称 8 个，实为 14，新增 6 个只读/执行工具：`pm_get_submission_status/pm_get_task_context/pm_list_tasks/pm_discovery_get/pm_discovery_get_context/pm_get_run_context`）；未映射工具仅需 `PM_MCP_READ` 即可调用（`auth.rs:608-653`，fail-open）。`pm_confirm_document_proposal`/`pm_veto_document_revision` 仍注册且映射 `PM_MCP_DOCUMENT_WRITE`（`auth.rs:578-579`），与同文件 :571-572 注释「人类正式确认永不入任何 MCP 权限码」直接矛盾；工具实现只查成员+取 caller 真人 principal（`tools.rs:523-569`），cpk 设备凭据可以 owner 身份确认。权限矩阵完备性测试不存在（`auth.rs:763` 名为 exact 实为 3 工具抽查）。LMMS JWT 绕过权限码为有意设计（`auth.rs:604-607`，2026-12-03 方案 A）。

**F-05（P1）Harness 委托授权链零实现。**
Run-bound delegated grant / bootstrap ticket / allow-list / 撤销快照在代码与迁移中均不存在（全仓检索：`delegate` 命中仅为 artifact 网关 DelegatingClient，`grant` 命中为文档审批 approver_grant 等无关表）；SEM-D-02 仍 Proposed。Model A 人类用户若共享真人 bearer 即等于交出全部项目权限；Model B Harness 无可用的短时 Run 绑定身份。证据：SOURCE_VERIFIED（本任务 MCP 鉴权追踪）。

**F-06（P1）Model A「用户交互模式」本体缺失。**
`pm_report_interaction` 显式限定 spawn（`interaction.rs:138-145`，错误文案自述 Model A 走 awaiting_decision/task_waiting）；但**没有任何工具/入口让 Model A 自行进入等待态**——scheduling_shield 的写入点全部在 spawn 交互链（`interaction.rs:252-264`）与人工 UI；Model A 的 shield 保护实际不可达。人工成果粘贴归因（human_provided/harness_produced 区分）零实现；非 Git 交付零实现（唯一进 Delivery→Review→Acceptance 链的是 Git commit 交付；`pm_submit_document` 无 task/run 绑定）。Model A 现状=`execution_mode='human'` 标记+与 worker 完全相同的 lease 工作流（`server.rs:917` 注释自认「退化路径 ACP-425」）。

**F-07（P1）SemExecutionRequest 不携带任务契约，Harness 选择写死。**
`harness_profile` 写死 `"codex"`、`supervision_mode` 写死 `"unattended"`、`runner_capabilities` 恒空（`sem_dispatch.rs:27-30,229`，抽查复核）；prompt 仅拼 title/description（:214-218），无验收标准/约束/仓库基线/知识引用/MCP bootstrap 引用。即使 Runner 腿接通，被启动的 Harness 也拿不到 Task Contract。全仓无按 task_type/能力匹配选择 harness 的代码。Execution Bundle（AOR-09）未实现。

**F-08（P1）跨服务真全链 E2E 缺失。**
`sem_dispatch.rs` 全部 4 个 master 测试用 mock `SemExecutionPort`（trait `sem_execution.rs:124-145`）；无 Platform→SEM→Runner→Harness 仓内自动化。最接近的替代：`scripts/e2e/run_storyline.py`（真实栈+Runner，走遗留 runner 路径，依赖外部已部署环境）；`apps/pm-api/tests/e2e_flow.rs`（真 router+PG+SSH git 远端，但不跨 SEM/Runner 进程）。SEM R2 服务端 socket 测试只证明 SEM 服务侧行为（DEV-TASK-002 §5）。

### P2 — 契约与运维缺口

**F-09（P2）task_type 为自由 TEXT 且 AI 通道恒不写**（`0001_baseline.sql:1697` 无 CHECK；`CreateTaskRequest` 无该字段；`materialize_plan` INSERT 亦无）→四层策略的 task_type 层与任何按类型的选择逻辑对 AI 产任务实际不生效；Task Type Catalog（八类，PR#29 契约 §8）未落地。
**F-10（P2）Run 钉定了不可变 `task_revision_id`（fail-closed）但 run_context 读契约时读活任务行**——Revision 快照的读侧消费未接线（`task_revision.rs` 模块注释自述归 PA07-IMP-004）。活动 Run 期间改 Task 会漂移已授权上下文。
**F-11（P2）Discovery 编排默认 off 且失败静默**：写回钩子所有错误仅 WARN（`discovery_orchestrator.rs:1203-1291`），无死信/告警面；compose 默认 `AI_PM_DISCOVERY_ORCHESTRATOR: off`。
**F-12（P2）角色解析落空→`task_waiting(no_executor_available)` 永久等待**，V1 无自动重试器（`outbox_handlers.rs:108-219`）。

### P3 — 文档与治理

**F-13（P3）文档张力未收敛**：Windows Runner README:14 仍宣称「Connects outbound to SEM over the approved authenticated WSS protocol」与 HTTP Data Channel V1 方向（owner 已批，SEM PR #23/#24/#28 Draft）矛盾（X-03）；compose 注释宣称的开关语义与死代码现状矛盾（F-03）；smark-mcp 已冻结 V1.0 架构（ARCH-03）但仍零实现代码、迁移依赖 G-1/G-2/G-4。
**F-14（P3）CI 存量基线红**（digua_* crates.io 校验等 4 job）长期遮蔽 diff 级失败信号，本次 PR#38 的「Linux full tests shard skipping」即为例证。
**F-15（P3）DEV-TASK-007/008 的任务记录与报告只存在于 PR#38 分支**，master 的 docs/dev/tasks/README.md 未登记 DEV-TASK-015（本任务）；任务索引治理滞后于实际派发。

---

## 5. 测试与 CI 证据清单（A7）

**本任务实际执行（TEST_VERIFIED，2026-12-07）**：

| 命令 | 基线 | 结果 |
|---|---|---|
| `cargo test --locked -p pm-application --test sem_dispatch`（worktree ai-pm-dt7-wt，DATABASE_URL=127.0.0.1:16433） | PR#38 HEAD `d3028df2` | **6 passed / 0 failed / 0.82s / EXIT=0**（含 `model_a_can_claim_run_while_sem_submit_is_blocked`、`model_b_can_claim_run_while_sem_submit_is_blocked`、dispatch/sync/cancel/release 各正常用例）；跑后 `_sqlx_test_%` 泄漏=0 |

**仓内测试盘点（SOURCE_VERIFIED，未运行）**：
- 执行链核心集成测试（真 PG）：`run_context.rs`（1038 行，C1-C28 契约/租约+c16 双入口并发+c19 重领换代+c23 并发续租）、`sem_dispatch.rs`（master 4 用例=正常受理/重试复用/sync+bound release/unbound release；PR#38 +2 竞态用例）、`delivery.rs`（1116 行 D4 C71-C97）、`review.rs`（1187 行 D5 C99-C101）、`run_dispatch.rs`（policy 快照/默认拒绝/审批门/无死锁）、`policy_composition.rs`（四层合成+内容寻址）、`outbox_handlers.rs`（TaskReady→单 queued Run 并发恰一）。
- q10 三文件（`q10_race_closure/q10_r3_snapshot_check/q10_classify_matrix`）：为 P3-D04 知识提案 close×decide 竞态族，**与 SEM/Run 调度无关**（本任务澄清：任务书将 PR#38 测试与 q10 并提易误导；PR#38 的竞态测试在 `sem_dispatch.rs`，不属 AGENTS.md 规则 6 的 q10 排除范围）。
- 前端 E2E（Playwright `ai-frontend/e2e/`）：p0/p1/pa07/viz/chain/flow/team，含 p0-05-task-delivery。
- 后端 REST+Git E2E：`apps/pm-api/tests/e2e_flow.rs`（FLOW-01~16）。
- 脚本级真实栈 E2E：`scripts/e2e/acp09_e2e.py`、`scripts/e2e/run_storyline.py`（RUNTIME_VERIFIED 类证据，本任务未运行）。
- **缺口**：Platform→SEM→Runner 三服务真全链 E2E＝仓内 MISSING。

**CI（CI_VERIFIED，2026-12-07 实查）**：
- PR#38 run 47720377971（head `d3028df2`，pull_request，failure）：4 job fail（doctests exit 101／linux-test-archive exit 102／windows-mirror-lock exit 1／public-registry-build exit 1）+ Linux full tests shard skipping。同因失败先于本 diff 存在（run 47718352808 @5e09807e 四 job 全红；master 近期 43c83d07/96c5382f/38da0846 均 failure）。失败步骤定性：public-registry-build=「Verify all Digua crates resolve from crates.io」（存量基线）。
- PR#40、PR#29：纯 docs 分支，无 CI checks（「no checks reported」）。
- master @`8b3cdf4e`：docs 提交无 CI 信号可引用。

---

## 6. 依赖图与后续任务建议（A9）

### 6.1 缺陷依赖图

```text
F-13 协议未冻结(SEM PR#23/24/28 Draft, R3 待审)
        │
        ▼
F-08 SEM→Runner 腿缺失（双 Runner 无 client、身份分支未合/未接线）
        │                       ▲
        │                       │ F-05 委托授权零实现（Harness 拿不到安全身份）
        ▼                       │
F-07 SemExecutionRequest 无契约/写死 codex ── 即便腿接通也启动不了正确的 Harness
        │
        ▼
F-01 SEM Run 无成功终态路径（仓内硬断）◀── 独立于腿缺失，须先裁决
        │
F-02 竞态已确证未修（孤儿 execution 永久泄漏）── 与 F-03 叠加成双重派发实险
        │
F-03 双控制面并存 + 死开关
```

### 6.2 建议的最小可独立验证后续任务（按序；均须按 Harness 派发契约另行立约与授权，本任务不创建、不派发）

| # | 建议 | 类型 | 最小交付物 | 依赖/授权门 |
|---|---|---|---|---|
| R-01 | **修 F-02 竞态生产代码**：claim 候选 SQL 增加 `sem_request_id IS NULL` 排除（或等效唯一派发意图 fencing），并把 PR#38 两条竞态用例并入常规测试面（不属 q10 排除范围） | IMPLEMENTATION | 生产 diff+竞态用例转绿+零孤儿证明 | 改执行语义须人类批准；PR#38/#40 合并与否属人类决策 |
| R-02 | **Model B 成功终态裁决（F-01）**：先 DESIGN——为 SEM Run 定义成功回传语义（SEM 路径签发 lease vs 无 lease 提交通道 vs Runner 回执驱动），产出待审设计 | DESIGN | 设计稿+与 AOR-02/06 一致性核对 | 架构裁决须人类批准；不写代码 |
| R-03 | **MCP 权限 fail-closed + 人工确认隔离（F-04）**：穷尽 26 工具权限分类+默认拒绝+完备性测试；按 A* 移除 confirm/veto MCP 工具 | IMPLEMENTATION | 权限矩阵+负向测试集 | S03-00 既有结论背书；仍须授权（安全边界变更） |
| R-04 | **开关与部署事实治理（F-03/F-13）**：删除或复活 `AI_PM_RUN_DISPATCH`、勘误 compose 注释、legacy runner 显式标记 legacy | DOCUMENTATION/IMPLEMENTATION | 配置+注释+标记 diff | 低风险；先裁决死开关去留 |
| R-05 | **最小跨服务 E2E（F-08）**：真实 sem-server + 假 Runner client（enrollment→delivery 受理→sync→release）证明 durable accept 与 release 闭环 | VALIDATION | E2E 脚本+运行证据 | 依赖 SEM R3 wire-freeze；不要求真 Harness |
| R-06 | **Model A 交互语义与非 Git Delivery 设计（F-05/F-06）**：等待/恢复/shield 可达性+human_provided 归因+统一 Delivery Envelope 设计 | DESIGN | 设计稿（衔接 AOR-06/交互上下文契约） | 人类裁决非编码交付是否一等公民 |
| R-07 | **任务索引治理（F-15）**：DEV-TASK-015/007/008 登记 docs/dev/tasks/README.md；DEV-TASK-007/008 记录在 PR#38 合并时随迁 master | DOCUMENTATION | 索引 diff | 随 R-01/PR#38 处理 |

---

## 7. 执行报告（Task §9）

### Harness Execution Report
- Task ID / title: DEV-TASK-015 — Planner → Runner → Harness Dispatch Loop Readiness Audit
- Repository / target: luqizheng/ai-pm（github 权威；origin 192.168.2.16 SSH 当日不可达未推）
- Branch / base / final HEAD: `discovery/dev-task-015-harness-loop-readiness` / base `8b3cdf4e` / final HEAD＝本报告提交（见提交信息）
- Worktree status: 独立 worktree `C:/projects/ai-pm-dt15-wt`，仅新增本报告文件，master 基线零修改；主工作树 `C:/projects/ai-pm` 的在途改动（AGENTS.md 协议追加等）未被触碰
- PR status: **未开 PR**——Task §6.11 以「仅当当前授权覆盖时才开 Draft PR」为条件，§5 Allowed 未明列 PR 创建；按 DEV-TASK-011 先例，报告推送分支、PR 创建留待 AI PM/人类决定
- Execution environment: Windows 本机（DESKTOP-FH74RCK）；DB=aipm-dev-postgres 容器 127.0.0.1:16433（复用 2026-12-07 在 dt7 worktree 的已编译产物执行测试）；5 个并行只读代码追踪通道

### Scope Compliance
- 生产文件改动：无；测试文件改动：无；文档/schema/配置改动：仅本报告（docs/dev/reports/）；commit/push：本报告单提交推送至 discovery 分支；未 merge、未开 PR、未触发 CI（docs 分支无 CI 触发）、未动外部仓库、未动凭据、未跑生产栈。

### Deviations and Limitations
- 偏差：无（全部操作在 §5 Allowed 内；测试重跑属「safe local non-production read-only diagnostics」——sqlx::test 每用例建临时库自清理，已核零泄漏）。
- 局限：①跨仓（SEM/Runner/MCP）结论引用 DEV-TASK-002/003 报告与各仓 README/源码当前 HEAD 抽查，未做跨仓 fresh-clone 全量复核；②`scripts/e2e` 真实栈证据未在本任务重跑（RUNTIME 层证据缺失）；③行号为本任务追踪时点（`8b3cdf4e`）快照；④未评估前端 UI 面（不在工作流链关键路径）。

### Final Status

**PASS**（就绪度审计的验收标准 A1–A9 全部满足；注意 PASS 指审计任务本身完成，**不是**判定被审计链路就绪——判定见 §1：全链 NOT OPERATIONAL END-TO-END）。

---

## 8. 后续工作流（Task §10）

本报告提交 AI Project Manager 独立评估。需人类/AI PM 裁决的最小决策集：
1. R-01（竞态修复）是否立即立约——它是唯一一个「已确证、修复小、且与 F-03 叠加会产生真实重复执行风险」的项。
2. R-02（Model B 成功终态语义）先于一切 SEM/Runner 投资进行裁决——否则 SEM 通道投资只能是通道验证。
3. Model A 与 Model B 的推进优先序：本审计证据支持 **Model A 先行**（其执行闭环+验收链已通，缺的是交互语义与安全委托；Model B 受 SEM 协议冻结+双 Runner client+委托授权三重外部依赖阻断，最短路径更长）。
4. PR#38（测试）/PR#40（契约标准）的合并决策与 DEV-TASK-015 分支是否开 PR。
