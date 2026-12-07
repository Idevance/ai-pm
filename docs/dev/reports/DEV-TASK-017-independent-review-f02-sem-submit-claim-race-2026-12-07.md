# DEV-TASK-017 — F-02 SEM Submit / Run Claim 竞态修复独立审查报告

- Date: 2026-12-07
- Review Type: 独立审查（Independent Review），与实现会话（DEV-TASK-016）无共享工作区
- Repository: luqizheng/ai-pm
- Target PR: #42（OPEN / Draft，base=master）
- Target branch: `fix/dev-task-016-sem-submit-claim-fence`
- **Reviewed HEAD: `b4827d13c493c2362bac18b0100521ab0a135ff1`**（审查开始与结束时均核验未移动）
- Review branch: `review/dev-task-017-f02-independent-review`
- Review worktree: `C:/projects/ai-pm-r17-wt`（源码树与 `b4827d13` 逐字节一致，仅多 2 个本任务 docs 文件）
- Predecessor: DEV-TASK-016（PASS_WITH_FOLLOW_UP）
- Authorization: Human authorization received 2026-12-07
- **Final Disposition: `APPROVED_WITH_FOLLOW_UP`**

---

## 1. 审查基线核验

| 检查项 | 结果 | 证据 |
|---|---|---|
| PR #42 状态 | OPEN / Draft | `gh pr view 42` 返回 `state=OPEN, isDraft=true` |
| PR head SHA | `b4827d13c493c2362bac18b0100521ab0a135ff1` | `refs/pull/42/head`（ls-remote + gh 双源一致） |
| 目标分支是否推进 | 未推进 | `refs/heads/fix/dev-task-016-sem-submit-claim-fence` = `b4827d13`，审查结束时复测仍一致 |
| 与 master 的 merge-base | `8b3cdf4e997baa0d9f6acb77d38ed93b1cf902d1` | `git merge-base b4827d13 github/master` |
| PR diff 范围 | 7 文件，+393/−3 | 2 个 src + 1 个 test + 4 个 docs（见 §6） |
| 验证 HEAD 与分支 tip 关系 | `e9563beb..b4827d13` 纯 docs | `git diff --stat`：仅 2 个 docs 文件（+81/−12） |

方法论：独立 worktree（非实现分支）；通读全部相关源码而非仅 diff；全仓枚举 Claim 与 SEM 派发路径；独立执行目标测试与反向验证（见 §5）。

---

## 2. 领域 A — Claim Fencing 完备性

### 2.1 Claim 路径枚举（全仓）

生产代码中把 `delivery.task_run` 写为 `status='claimed'` 的语句**仅有 3 处**（全仓 grep 证据）：

| 写点 | 归属 | 是否受 fence 保护 |
|---|---|---|
| `crates/pm-application/src/run_dispatch/claim.rs:939` | 统一领取 UPDATE（Model A/B 共用事务模板） | ✅（见 2.2） |
| `crates/pm-application/src/run_dispatch/sem_dispatch.rs:397` | SEM sync `MarkClaimed` | N/A（仅作用于 `executor_kind='sem'` 的已受理 Run，该类 Run 本就被 `executor_kind <> 'sem'` 谓词排除在 Claim 之外） |
| `crates/pm-application/src/run_dispatch/sem_dispatch.rs:445` | SEM sync `MarkRunning`（queued→claimed 过桥步） | 同上 |

### 2.2 入口 → fence 覆盖矩阵

| 入口 | 调用链 | 阶段 A 候选发现 | 阶段 B 锁内重查 |
|---|---|---|---|
| Model B（worker）：`claim_once` / `claim_once_with_policy` | → `claim_core`（task_filter=None） | ✅ `claim.rs:349`（无排除列表分支）+ `claim.rs:368`（有排除列表分支） | ✅ `claim.rs:468` |
| Model A（MCP）：`claim_task_run` / `claim_task_run_as` / `claim_task_run_as_client` / `claim_task_run_with_policy`（`pm-mcp/src/tools.rs:700/712`） | → `claim_core`（task_filter=Some）→ 单 Project 直入阶段 B | N/A（A 路径无阶段 A 扫描） | ✅ `claim.rs:449` |
| Probe 模式（`DispatchMode::Probe`） | 同 `claim_core` | ✅ 同 Model B 路径 | ✅ 同上 |

四个 fence 位置均为本 PR 新增的 `AND r.sem_request_id IS NULL`。

### 2.3 绕过与旁路检查

- **无共享谓词之外的其他 Claim 候选查询**：`FOR UPDATE OF r SKIP LOCKED` 全仓仅 3 处使用（claim.rs:453/472、sem_dispatch.rs:105），均已被覆盖或属于 SEM 派发自身（该处不排除 `sem_request_id IS NOT NULL` 是**有意**的——重试必须复用同一键）。
- **`sem_request_id` 无清除路径**：全仓 grep 证明该列只有 3 类生产写点——sem_dispatch.rs:100（读）、204（`WHERE sem_request_id IS NULL` 时写入）、252（受理绑定）；`requeue_with_backoff` / `requeue_for_redispatch` / `recover_lost_run` / `cancel_run`（lease.rs）均不触碰该列；B3-2 新建 Run 是全新行（`sem_request_id` 默认 NULL）。**一旦保留即不可逆，直到受理或 Run 终态。**
- **fence 先于一切变更**：fence 位于候选选择谓词，候选选择先于租约签发（claim.rs:937）、generation 递增、Task 状态推进（claim.rs:881）、审计与事件（claim.rs:1038/1060）。被排除的 Run 不会经历任何 Claim 副作用。
- **旧 `executor_kind` fence 保留**，与新增 `sem_request_id` fence 叠加（defense-in-depth）。

**领域 A 结论：PASS——fence 覆盖完备，无旁路。**

---

## 3. 领域 B — SEM Request 生命周期与受理绑定

### 3.1 生命周期时序（sem_dispatch.rs `prepare_and_submit`）

1. **①锁 Project**（`FOR UPDATE`，claim 同款统一锁序第一位）；
2. **②锁内复核候选**（`FOR UPDATE OF r SKIP LOCKED`：`status='queued' AND executor_kind IS NULL AND scheduling_shield='none'`）——此处**有意不**排除 `sem_request_id IS NOT NULL`，读出现有键供复用；
3. **③锁 Task + 复核 ready**；
4. **④门禁**（依赖 / Product / claimability，与 claim_core 同款，deny 走同一条退避回队）；
5. **⑤幂等键持久化**：`UPDATE ... SET sem_request_id=$2 WHERE id=$1 AND sem_request_id IS NULL`，**随后 commit**——网络调用前落库；
6. **⑥外部提交**（事务外网络调用）：失败 → 仅 warn，**保留键**，下一轮同键重试（`sem_dispatch.rs:233-244`）；
7. **⑦受理落账**（新事务）：`UPDATE ... SET executor_kind='sem' WHERE id=$1 AND project_id=$2 AND sem_request_id=$3 AND executor_kind IS NULL`。

### 3.2 受理绑定正确性（本 PR 核心改动之一）

- 绑定谓词从旧 `status='queued'` 改为 `sem_request_id=$3 AND executor_kind IS NULL`。审查确认该改动**正确且必要**：
  - **防陈旧绑定**：受理只能落在「持久化了本次提交所用同一 request_id」的行上，杜绝陈旧/错配的提交响应把所有权写到别的保留上；
  - **幂等**：`executor_kind IS NULL` 保证并发/重复受理只有一次生效（第二方 rows=0，不写审计/事件）；
  - **状态谓词移除是补偿语义的有意设计**（`sem_dispatch.rs:247-248` 注释 + 实现一致）：网络窗口内 Run 可能已被归档取消（`cancel_queued_runs_tx` 不排除保留 Run）。受理仍落账（`executor_kind='sem'` 标在 cancelled Run 上）→ `release_terminal_round`（扫描 `executor_kind='sem' AND status IN 终态 AND sem_released_at IS NULL`）随后下发释放。**审查确认该补偿闭环存在且与既有测试覆盖一致。**
- **不存在「受理落到 Model A/B 已领取 Run」的场景**：fence 使保留窗口内的 Run 无法被任何 Claim 路径选中；而 `sem_request_id` 一旦设置不可清除，故 Claim 时该列必为 NULL，两者互斥。
- **崩溃收敛**：⑤ commit 后任何时点崩溃（含 SEM 已受理但 ⑦ 未落账），下一轮候选发现仍命中（queued + executor_kind NULL）→ 同键重提交 → SEM 幂等受理 → ⑦ 重落账。**无孤儿状态。**

### 3.3 「request ID 保留是否可能导致永久阻塞」专项分析

| 场景 | 行为 | 自愈/逃生通道 |
|---|---|---|
| 提交持续失败（SEM 宕机） | Run 停留 queued，每 tick 热重试同键；`dispatch_attempts` **不递增**（仅门禁 deny 路径递增）、无退避、无次数上限 | SEM 恢复即收敛；项目归档 `cancel_queued_runs_tx` 无条件取消 queued Run（含保留 Run）→ 逃生通道存在 |
| SEM 返回 `IdempotencyConflict` | 同键重试 → 若 SEM 端按「同键不同载荷」判冲突则永久热循环 | 同上；注：prompt 每轮由 task title/description 现建，任务内容编辑 + 同键 = 潜在永久冲突（SEM 侧语义在 smark-sem 仓，本次未验证 → 记为观察项 O-1） |
| 保留窗口内用户取消 | REST `cancel_run` 门禁：`queued` 仅在 `executor_kind='sem'` 时可取消（`run_executor.rs:52-55`）→ 保留未受理 Run 返回 409 `NOT_CANCELLABLE` | 受理落地后可再取消；归档兜底 |

**结论：不存在数据正确性意义上的永久阻塞（无破坏、无双重所有权、可审计）；存在两个 liveness 缺口（F-017-1 / F-017-2，P3，见 §7）——均为 0060 引入保留机制以来的存量行为，本 PR 的 fence 使其在持续 SEM 故障下从「可被 Claim（那是 F-02 bug）」变为「显式 409 + 等待收敛」，方向正确但暴露了取消面缺口。**

### 3.4 In-flight cancellation（明确未覆盖）

- **无任何测试**覆盖「保留已提交、受理未返回」窗口内的取消行为——DEV-TASK-016 报告 §6 如实声明，本次审查确认声明属实。
- 代码层面事实：该窗口取消 → 409 `NOT_CANCELLABLE`（`apps/pm-api/src/project_lifecycle.rs:272-279`）；受理落地后执行继续，用户需二次取消。**本审查将其记录为显式未测限制，不视为已解决行为。**

**领域 B 结论：PASS WITH FOLLOW-UP——受理绑定正确、保留语义安全；liveness 缺口与 in-flight 取消未测为后续跟进项，不阻断本修复。**

---

## 4. 领域 C — 事务与并发正确性

| 检查项 | 结果 |
|---|---|
| 锁序一致性 | claim 与 SEM 派发均为 `project(FOR UPDATE) → run(FOR UPDATE OF r SKIP LOCKED) → task(FOR UPDATE)`；无反向环 |
| 候选发现 → 锁内重查竞态 | fence 在**两个阶段同时存在**（阶段 A 349/368 + 阶段 B 449/468），重查规则 §5.2(1) 被遵守，无陈旧快照领取窗口 |
| 受理事务（⑦）锁行为 | 仅取 run 行锁（UPDATE 隐式行锁），叶节点锁、不等待其他资源 → 不可能成环死锁 |
| Claim vs SEM 派发互斥 | 同行竞争时 `SKIP LOCKED` 使双方互不阻塞：Claim 跳过被 SEM 持锁行；SEM 复核跳过被 Claim 持锁行 |
| 双派发并发 | Project 锁串行化 + ②复核 + ⑦ `executor_kind IS NULL` → 同键双提交下仅一次受理落账、一份审计/事件 |
| 死锁/饥饿/丢失更新 | 未发现新引入向量；保留 Run 被排除后不再参与 SKIP LOCKED 竞争，反而缩小竞争面 |

**领域 C 结论：PASS。**

---

## 5. 领域 D — 回归测试质量与独立复现

### 5.1 测试设计审查（crates/pm-application/tests/sem_dispatch.rs）

- **`model_a_cannot_claim_run_while_sem_submit_is_blocked` / `model_b_...`**（新增，共用 `assert_claim_blocked_during_sem_submit`）：
  - **确定性**：`BlockingSemPort` 以 `tokio::sync::oneshot` 双通道协调（submit-entry 信号在 `sem_request_id` 已 commit 且外部提交已进入时发出；hold-release 显式放行）。**零 sleep**，竞态窗口被真实持有。✅
  - **断言覆盖**（窗口内）：键已持久化 ∧ `executor_kind` NULL ∧ status queued（487-496）；两公开领取面被拒——Model B `claim_once` 返回 None、Model A `claim_task_run` 返回 `RunAlreadyClaimed`（499-517）；无租约（lease_owner NULL、generation 0、无 lease_expires_at）∧ Task 保持 ready ∧ **0 条 claim 审计 + 0 条 run_claimed 事件**（519-567）；放行后同键受理落账 + `executor_kind='sem'` + 恰好 1 条 `sem_dispatch_submitted` 审计 + 1 条 `sem_submitted` 事件（571-608）。**覆盖任务书要求的 lease/generation/Task/audit/event/受理所有权六面。** ✅
- **`dispatch_round_reuses_request_id_after_submit_failure`**（扩展）：传输失败 → 键保留 ∧ executor_kind NULL → **两 Claim 面在重试窗口内同样被拒**（230-238）→ 二轮同键成功（243-251 断言 `calls[0].1 == calls[1].1`）→ 受理后不再被派发（262-264）。✅

### 5.2 独立正向复现

环境：review worktree（源码树 = `b4827d13`），PostgreSQL `postgres://aipm:aipm@127.0.0.1:16433/aipm`（aipm-dev-postgres 容器，sqlx::test 每用例独立库 + 全迁移链）。

```
DATABASE_URL='postgres://aipm:aipm@127.0.0.1:16433/aipm' CARGO_BUILD_JOBS=4 \
cargo test -p pm-application --test sem_dispatch --test run_dispatch
```

- `run_dispatch`：**33 passed; 0 failed**（1.53s）
- `sem_dispatch`：**6 passed; 0 failed**（0.41s），含两个竞态用例与扩展重试用例

### 5.3 独立反向验证（本审查自行执行，非沿用 016 证据）

在 review worktree 临时移除 claim.rs 中全部 4 个 `AND r.sem_request_id IS NULL` 谓词（`git diff --stat` 确认恰 −4 行），复跑 `--test sem_dispatch`：

- **恰好 3 个用例失败**：`model_a_cannot_claim_run_while_sem_submit_is_blocked`、`model_b_...`、`dispatch_round_reuses_request_id_after_submit_failure`；其余 3 个无 fence 断言用例仍过。
- 失败原因正确：Model B 断言 `claim_once(...).is_none()` 失败（= 无 fence 时 **claim 真的领走了保留 Run**，即 F-02 行为本体重现）；Model A / 重试用例同理在 claim 拒绝断言处失败。
- 恢复（`git checkout`）→ 工作区干净 → 复跑 **6/6 绿**。因果闭环独立成立：**测试不是恒过，fence 即防线的因。**

### 5.4 CI 证据的独立核验与限制

DEV-TASK-016 报告引用的三个 CI runs，本次逐一独立拉取 job 明细核验：

| Run | HEAD | 失败 job 集 | PostgreSQL shards |
|---|---|---|---|
| `47732718352` | `e9563beb`（验证 HEAD） | public-registry-build / linux-test-archive / Linux doctests / windows-mirror-lock | **SKIPPED** |
| `47735458215` | `c92a9d86`（分支 tip 前一 docs commit） | 完全相同 | **SKIPPED** |
| `47142948634` | `43c83d07`（master 基线） | 完全相同 | **SKIPPED** |

- 三个 run 失败集**逐 job 一致** → 「失败为存量基建基线（内网 Kellnr / digua_* 不可达），非本 diff 引入」的归因**成立**（本 PR 不触碰 manifest/lockfile/workflow）。
- **明确区分**：CI PostgreSQL 分片在本 HEAD **从未执行**，不得记为通过；本地 PostgreSQL 证据是本地证据，不等价 CI 证据。DEV-TASK-016 报告 §5 对此表述准确，本次审查予以确认。

**领域 D 结论：PASS——测试真实、确定性、断言完备；正反双向独立复现成功；CI 限制表述诚实且经独立核验支持。**

---

## 6. 领域 E — 范围、文档与证据完整性

- **diff 范围**：`8b3cdf4e..b4827d13` 共 7 文件——`claim.rs`（+4）、`sem_dispatch.rs`（+4/−2）、`tests/sem_dispatch.rs`（+220）、016 报告/任务文档/两个 README 索引。**无 schema/迁移、无 MCP 协议、无 CI workflow、无 Registry 配置变更。** ✅
- **文档一致性**：016 报告（§1 根因、§2 实现、§4 验证、§5 CI 归因、§6 覆盖边界、§9 commit 台账）与任务文档验收清单、代码与测试实况逐项对得上；验证 HEAD `e9563beb` 与分支 tip 差异经核验确为纯 docs。✅
- **commit 前缀（流程发现，不改历史）**：分支 5 commits 中仅 `b4827d13` 携带 `[AI-PM:DEV-TASK-016]`；`950043c0`（fix）、`e9563beb`（test）为实现会话无前缀，`78bd4acb`、`c92a9d86`（docs）为 Harness 会话无前缀。016 报告 §9 已如实列明并声明不改写。按 Harness 规范：**只记录、不评估为代码缺陷、不改写历史。**
- **in-flight cancellation**：016 报告 §6 明确列为未覆盖且未声称覆盖——表述合规，本审查维持「显式未测限制」定性（见 §3.4）。

**领域 E 结论：PASS（含 1 项流程级发现 F-017-4）。**

---

## 7. 发现清单

| # | 等级 | 位置 | 发现与影响 | 证据/复现 | 建议 |
|---|---|---|---|---|---|
| F-017-1 | **P3** | `run_executor.rs:52-55`（取消门禁）、`sem_dispatch.rs:233-244`（提交失败路径）、`sem_dispatch.rs:41-56`（每 tick 重扫） | **保留 Run 的 liveness 缺口**：SEM 持续宕机时，保留（`sem_request_id` 已持久化、`executor_kind` NULL、queued）的 Run 不可被 REST 取消（409 `NOT_CANCELLABLE`），且提交失败不递增 `dispatch_attempts`、无退避、无上限 → 每 tick 热重试无限持续；唯一逃生通道是项目归档。无数据破坏，属可用性/资源噪声 | 代码路径静态证据 + `cancel_run` 门禁谓词逐行核验；归档取消路径核验 | 后续 Task：允许取消 `queued ∧ sem_request_id IS NOT NULL ∧ executor_kind IS NULL` 的 Run（受理不确定即保留可人工撤），或为提交失败加退避/次数上限 |
| F-017-2 | **P3** | `sem_dispatch.rs:44-50`（`JOIN t.status='ready'`）、`claim.rs:449/468`（fence 使 task_terminal 取消分支对保留 Run 不可达）、`run_executor.rs:52-55` | **任务离开 ready 后保留 Run 成僵尸行**：任务被取消/终态后，派发 JOIN 排除（不再重试）、Claim 的 `task_terminal` 取消分支永不选中（fenced）、REST 取消拒绝 → Run 永久停留 queued。副作用：该任务上 Model A 领取报 `RunAlreadyClaimed`（active 计数含僵尸行）而非 `TaskNotReady`，归因略误导。无数据破坏 | 三路径交叉静态核验 | 后续 Task：任务终态化事务内同步取消其保留 Run（与归档同款收口） |
| F-017-3 | **P3** | `run_executor.rs:52-55`、`apps/pm-api/src/project_lifecycle.rs:272-279` | **in-flight cancellation 未测试**：保留窗口取消 → 409；受理落地后执行继续，用户需二次取消。016 报告已如实声明未覆盖，本审查确认并维持「显式限制」定性 | 窗口时序推演 + 无对应测试的全文件核验 | 后续 Task 补确定性测试（可与 F-017-1 合并：先修「保留可取消」再测该窗口） |
| F-017-4 | **P3（流程）** | 分支 5 commits | 4/5 commits 缺 `[AI-PM:DEV-TASK-016]` 前缀（`950043c0`/`e9563beb` 实现会话、`78bd4acb`/`c92a9d86` Harness 会话），仅 `b4827d13` 合规。016 报告 §9 已如实披露 | `git log --format='%h %s'` | 按规范只报告不改写历史；后续 Task 首个 commit 起恢复前缀纪律 |
| O-1 | 观察项（不计级） | `sem_dispatch.rs:214-219`（prompt 现建）、`sem_execution.rs:99-116`（`IdempotencyConflict` 变体） | 重试窗口内若 task title/description 被编辑，prompt 载荷变化 + 同键重试可能在 SEM 端构成永久幂等冲突热循环。SEM 侧幂等语义在 smark-sem 仓，**本审查未验证**，不作为 ai-pm 侧缺陷 | 静态推演 | 建议向 Planner 提出跨仓语义确认问题（同键+异载荷的 SEM 判定），不阻塞本 PR |

**无 P0/P1/P2 发现。** 三项 P3 均为保留机制的存量 liveness/流程问题，不是本修复引入的正确性缺陷；本修复将「竞态双重所有权（F-02，数据破坏级）」转换为「显式拒绝 + 可补偿等待」，方向正确。

---

## 8. 最终结论

**`APPROVED_WITH_FOLLOW_UP`**

依据：
1. 领域 A/C：fence 覆盖完备无旁路、锁序统一、受理绑定幂等且带补偿闭环——无正确性缺陷；
2. 领域 D：正反双向**独立**复现成功（正向 6/6+33/33；反向撤 fence 恰 3 用例红且失败原因即 F-02 本体），测试非恒过成立；
3. 领域 E：diff 范围克制、文档/证据内部一致、CI 限制表述经独立核验属实；
4. 四项 P3 发现 + 一项跨仓观察项均不阻断本修复，适合作为后续跟进 Task 由人工裁决排期。

**建议（仅供参考，不改变 PR 状态）**：PR #42 适合提交人工合并裁决。合并前无需代码改动；F-017-1/2/3 建议合并后立独立后续 Task（可合并为一个「SEM 保留窗口 liveness + 取消语义」小任务），O-1 建议作为跨仓确认问题单独提出。

## 9. 审查过程合规声明

- 未修改 PR #42 实现代码/测试（反向验证在 review worktree 内临时进行，已 `git checkout` 恢复并验证工作区干净、复跑 6/6 绿）；
- 未向实现分支推送任何内容；未合并/关闭/转变 PR 状态；未部署/发布；未自动创建修复 Task；
- 未修改 DEV-TASK-016 历史报告；本报告为新增文件 + 报告索引一行更新；
- 测试后 `_sqlx_test_%` 库泄漏检查：0 泄漏；
- 独立执行证据命令：
  - `gh pr view 42 --json state,isDraft,headRefOid,...`
  - `git ls-remote github refs/pull/42/head refs/heads/fix/dev-task-016-sem-submit-claim-fence`（开始/结束各一次）
  - `gh run view 47732718352 / 47735458215 / 47142948634 --json headSha,conclusion,jobs`
  - `cargo test -p pm-application --test sem_dispatch --test run_dispatch`（DATABASE_URL=127.0.0.1:16433）
  - 反向验证：移除 4 谓词 → `cargo test -p pm-application --test sem_dispatch`（3 FAILED）→ 恢复 → 复跑（6 passed）
