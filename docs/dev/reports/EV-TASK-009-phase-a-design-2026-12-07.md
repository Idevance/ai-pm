# EV-TASK-009 Phase A 设计报告 — SEM Submit / Run Claim 事务与并发设计

- Date: 2026-12-07
- Baseline: github/master @ `8e8e22af409b7d5e1d1471dd32220bc508887b5b`（PR #43 merge）
- 方法：只读分析（`git show 8e8e22af:...` 提取），未修改任何生产代码；行号引用均指该基线。
- 分析范围：`crates/pm-application/src/run_dispatch/{claim.rs,sem_dispatch.rs,lease.rs,mod.rs}`、
  `crates/pm-application/src/sem_execution.rs`、`crates/pm-application/tests/sem_dispatch.rs`、
  `migrations/0060_sem_dispatch.sql`、PR #42 全量 diff（`fix/dev-task-016-sem-submit-claim-fence` @ b4827d13）。

## 1. 两条路径的事务时序

### 1.1 SEM Submit（`sem_dispatch.rs::prepare_and_submit`，两阶段）

| 阶段 | 事务 | 关键 SQL / 动作 | 锁 |
|---|---|---|---|
| 候选发现 | 无事务 | `dispatch_round`：`run_kind='delivery' AND status='queued' AND executor_kind IS NULL AND next_dispatch_at<=now() AND scheduling_shield='none' AND t.status='ready'`（sem_dispatch.rs:41-56） | 无锁 |
| Tx1（⑤ 幂等键持久化，77-220） | 单事务 | ① `core.project FOR UPDATE`（83）→ ② Run 锁内复核 `status='queued' AND executor_kind IS NULL AND scheduling_shield='none' FOR UPDATE OF r SKIP LOCKED`（99-105）→ ③ `delivery.task FOR UPDATE`（118）→ ④ 门禁（依赖/Product/claimability）→ ⑤ `UPDATE task_run SET sem_request_id=$2 WHERE id=$1 AND sem_request_id IS NULL`（203-210）→ **COMMIT**（212） | project → run → task |
| ⑥ 外部提交（222-245） | **事务外网络调用** | `port.submit_execution(request)`，`request_id` 为 HTTP `Idempotency-Key` | 无（窗口敞开） |
| Tx2（⑦ 受理落账，247-291） | 单事务 | 条件 UPDATE `SET executor_kind='sem' WHERE id AND project_id AND status='queued' AND executor_kind IS NULL`（249-253）；命中才写 audit `sem_dispatch_submitted` + run_event `sem_submitted`（dedupe_tag） | 仅 run 行 |

### 1.2 Run Claim（`claim.rs::claim_core → claim_core_in_project`，单事务）

- Model B worker：`claim_once` → `claim_core`（claim.rs:109-143）；Model A：`claim_task_run*` /
  `claim_task_run_as_client` → 同一 `claim_core` 模板（A-2，claim.rs:304-322），差异仅由
  `ClaimOptions`（project/task 过滤、审计身份）表达。**全部领取面收敛于一个事务模板。**
- 阶段 A 候选发现（无锁，claim.rs:344-384）：过滤 `(executor_kind IS NULL OR executor_kind <> 'sem')
  AND ((queued AND next_dispatch_at<=now()) OR (claimed AND lease_expires_at<now()))`。
- 阶段 B 单事务（claim.rs:407-1080）：① `project FOR UPDATE`（421）→ ② Run 锁内重查候选
  （同上过滤 + `FOR UPDATE OF r SKIP LOCKED`，439-474）→ ③ `task FOR UPDATE`（526）→
  ④ 回收分支（B3-1 同 Run 重领 / B3-2 隔离新建，claim.rs:580-679）→ ⑤-⑦ 门禁 →
  ⑧ `apply_transition(task ready→claimed)`（877）→ ⑨ 租约签发：条件 UPDATE
  `SET status='claimed', ..., lease_generation=COALESCE(lease_generation,0)+1 WHERE id AND project_id AND status='queued' RETURNING lease_generation`（933-968）
  → policy 快照 / git_branch / audit `claim_task_run` / run_event `RUN_CLAIMED`(generation) → COMMIT（1071）。

### 1.3 相关状态列关系（delivery.task_run）

- `executor_kind`：**全仓唯一写点 = Submit Tx2**（`git grep "SET executor_kind"` @8e8e22af 仅 sem_dispatch.rs:250）；
  cancel/归档/任务终态路径均不写它（`cancel_run` 仅清 lease 字段，lease.rs:218-233）。
- `sem_request_id`：0060 引入的普通 uuid 列，SEM 提交幂等键；Tx1 set-once（`WHERE sem_request_id IS NULL`），
  提交失败**保留**复用（sem_dispatch.rs:200-211, 236-244）。
- `lease_generation`：仅 Claim 成功路径递增（claim.rs:940）；Submit Tx1/Tx2 不触碰。
- 回收路径不可触及 SEM Run：sync 的 `MarkClaimed`（sem_dispatch.rs:393-403）不写 `lease_expires_at`，
  `lease_expires_at < now()` 对 NULL 恒 false → SEM Run 永不进入 B3-1/B3-2 回收分支。

## 2. 竞态发生的精确条件

**窗口 W = Tx1 COMMIT（sem_request_id 持久化）之后 → Tx2 条件 UPDATE 执行之前**（含 ⑥ 网络调用全程）。
W 内 Run 状态 = `queued` ∧ `executor_kind IS NULL` ∧ `sem_request_id IS NOT NULL`。

竞态交错（已由 EV-TASK-008 确定性测试实证，tests/sem_dispatch.rs:458-608）：

1. Tx1 提交 → W 打开；
2. Claim 候选过滤仅看 `executor_kind`，`sem_request_id` 不在谓词中（claim.rs:348/366/446/464）→ 候选命中；
3. Claim 完整事务提交：task→claimed、run→claimed、`lease_generation=1`、audit + RUN_CLAIMED 事件；
4. SEM 受理返回（202，SEM 侧 execution 已存在）→ Tx2 谓词 `status='queued'` 不再成立 → **0 行**，
   无 audit、无 event、无补偿路径；
5. 结果：**孤儿 SEM execution**（SEM 侧已被受理但平台侧无归属记录，sync/release 补偿轮询均以
   `executor_kind='sem'` 为扫描前提，永远不会发现它）+ 双重执行（normal runner 与 SEM 并行）。

反向顺序安全：Claim 先提交 → Tx1 锁内复核 `status='queued'` 不成立 → Submit 跳过（sem_dispatch.rs:111-115）。
即竞态是**单向**的，仅 W 内 Claim 抢占成立。

附带边界（均无危害）：W 内并发双 `dispatch_round` → 复用同一 request_id → SEM 幂等吸收；Tx2 先到先得，
败者 0 行无重复账。W 内 cancel（REST/任务终态）→ Tx2 谓词失败 → 同样孤儿（同根因，第 5 步无补偿）。

## 3. 推荐的最小修复方案（= PR #42 / DEV-TASK-016 的 fence，经本次独立复推认可）

生产改动仅两处、零迁移（§8）：

1. **Claim 侧 fence**：四处候选谓词（claim.rs 阶段 A ×2、阶段 B ×2）追加 `AND r.sem_request_id IS NULL`。
2. **Submit Tx2 谓词收窄绑定**：受理落账从 `status='queued' AND executor_kind IS NULL`
   改为 `sem_request_id = $3 AND executor_kind IS NULL`（绑定到本次持久化的幂等键）。

选型理由（对比替代方案）：

- 「Tx2 前全程持锁」被否：网络调用入事务 = 行锁跨 RTT，吞存认领并发，与 §5.2 短事务原则冲突。
- 「取消 sem_request_id 提前持久化」被否：传输失败不证明 SEM 未受理，清键会把可能已存在的 SEM
  execution 暴露给其他执行器（PR #42 报告 §2 同结论）。
- 「提交后先标记 executor_kind 再提交网络调用」被否：提交失败需要回滚标记，产生与
  `sem_request_id` set-once 语义矛盾的第二状态机，且不能解决「SEM 已受理但响应丢失」。

## 4. 原子互斥机制与线性化点

- **Submit 线性化点 = Tx1 COMMIT**：`sem_request_id` set-once 写原子可见，即 Run 被预约进 SEM 生命周期；
  外部网络调用有意置于事务外（不持行锁）。
- **Claim 线性化点 = 阶段 B 锁内重查 + 条件 UPDATE**：`sem_request_id IS NULL` 谓词在
  project 行锁 + run 行锁（FOR UPDATE）保护下求值，与 Tx1 的写构成可串行化冲突对：
  - Tx1 先 COMMIT → Claim 锁内重查读到 NOT NULL → 无候选（Model B 转下一候选/Project；Model A
    报 `RunAlreadyClaimed`：任务存在且 active run=1，走既有映射，claim.rs:492-507）；
  - Claim 先 COMMIT → Tx1 锁内复核 `status='queued'` 失败 → Submit 跳过。
- 两个线性化点分别位于同一锁序（project → run → task）的行锁保护下，**先提交者赢，败者在锁内
  观察到一致败果**，不存在中间可见状态。
- Tx2 谓词绑定 `sem_request_id`：即使 W 内 Run 被非 Claim 路径转移（cancel 等），受理结果仍落账
  （executor_kind='sem'）→ 进入 `release_terminal_round` 补偿扫描前提（`executor_kind='sem' AND
  status IN 终态 AND sem_released_at IS NULL`，sem_dispatch.rs:566-578）→ **先记录、后补偿**，
  结构性消灭孤儿。Tx2 败者仅剩「重复并发提交且胜者已记账」一种 0 行情形，语义正确（幂等吸收）。

## 5. 锁获取顺序与死锁分析

- Claim、Submit-Tx1 均按 `project → run → task` 统一锁序；run 行用 `FOR UPDATE SKIP LOCKED`
  （从不等待）；project 锁是唯一阻塞点且恒为第一把 → 无反向边，无环。
- Submit-Tx2 仅单 run 行 UPDATE，不获取 project/task 锁 → 单锁事务不可能参与死锁环。
- SKIP LOCKED 争用退化为「跳过、下一轮重试」：Tx1 在途 → Claim 跳过该候选（Model B）或
  `RunAlreadyClaimed`（Model A）；Claim 在途 → Submit 跳过。均无阻塞、无部分状态。
- sync（`lock_and_validate_transition`）与 cancel 均在既有守卫锁序内，本修复不引入新锁。

## 6. 回滚、重试与异常恢复分析

| 场景 | 行为 | 正确性依据 |
|---|---|---|
| Tx1 后进程崩溃（未发网络请求） | request_id 已持久化，Run 保持 queued+预约态；下一轮复用同一键重提 | Claim 被 fence 挡住（SEM 可能已受理，不得易主）；幂等键重放安全 |
| 网络请求已受理但响应丢失/崩溃 | 同上，重提同键 → SEM 幂等返回受理 → Tx2 落账 | 幂等键语义；保留 request_id 是正确设计（清键=可能双执行） |
| 提交被 SEM 拒绝（非幂等冲突） | warn 下一轮重试（既有），预约态保持 | 预约不得因传输层失败解除 |
| Claim 在 W 内（修复后） | 拒绝：Model B 无候选 / Model A `RunAlreadyClaimed`；无 lease、generation=0、零审计零事件 | fence 谓词在锁内求值 |
| W 内 cancel / 任务终态 | Run 落 cancelled；Tx2 仍落账 executor_kind='sem' → 补偿扫描释放（audit `sem_release_completed`） | cancel 不写 executor_kind（唯一写点=Tx2） |
| 重复提交（并发双 dispatch） | 同 request_id → SEM 幂等；Tx2 先到先得，败者 0 行不记账 | 无重复 audit/event |
| Tx2 回滚/崩溃 | 未落账，下轮同键重提 → 幂等重放 → Tx2 重试 | set-once + 幂等键 |
| Lease Generation | fence 后 Claim 无法触及预约 Run；generation 仅 Claim 成功路径递增；SEM 链路（sync MarkClaimed/MarkRunning/MarkFailed）不触碰 generation | 无覆盖/回退可能 |

遗留（超出本任务授权，仅记录）：SEM 永久拒绝时 Run 无限保持预约态，需人工 cancel 兜底（既有行为，
非本次竞态引入）；SEM Run 无 `deadline_at`，悬挂由 sync 轮询语义兜底——两者属 Run 生命周期设计，
不属 Submit/Claim 互斥问题。

## 7. 测试方案（Phase C）

1. **断言反转**：EV-TASK-008 的 `model_a/b_can_claim_run_while_sem_submit_is_blocked`
   （tests/sem_dispatch.rs:610-618，断言错误行为）必须替换为「拒绝」断言——PR #42 已给出
   `cannot_claim` 版本（其 tests:612/617）：阻塞窗口内 Model B `claim_once` 无候选 / Model A
   报 `RunAlreadyClaimed`；断言零 lease、generation=0、task 仍 ready、零 claim 审计、零
   `run_claimed` 事件；放行提交后 `executor_kind='sem'` + 恰一条 `sem_dispatch_submitted` 审计
   + 一条 `sem_submitted` 事件。确定性门控沿用 oneshot（Tx1 提交后信号 + 手动放行），无 sleep。
2. **反向控制**：撤除四处 fence 谓词重跑 → 竞态用例必须红（PR #42 已验证 3 用例红；
   rebase 后须重做一次作为 Phase C 证据）。
3. **缺口补测（本次新增）**：
   a. W 内 cancel → 放行提交 → 断言 cancelled Run 仍落 `executor_kind='sem'` 且
      `release_terminal_round` 发起释放（孤儿补偿链路实证）；
   b. （建议）并发双 dispatch_round 同 Run → 恰一条 `sem_dispatch_submitted` 审计/事件。
4. **既有面回归**：`dispatch_round_reuses_request_id_after_submit_failure`（重试同键 + 提交前
   fence 断言）、run_dispatch 套件 33 用例（并发 Claim、exclude、租约过期回收、supersede 等）全绿。
5. **重复执行**：sem_dispatch + run_dispatch 套件连续 ≥3 轮；四包全量
   `cargo test -p pm-api -p pm-application -p pm-infrastructure -p pm-mcp -- --skip q10` +
   Q10 单独跑（AGENTS.md 规则 6）；并行度 4（本机测试工具链约束）。
6. **CI**：rebase 分支触发；已知存量红分片（digua_* crates.io 校验等基线同因）按失败集
   与 master 基线比对归因，仅新失败需解释。

## 8. 是否需要数据库 Schema / Migration 变更

**不需要。** `sem_request_id` 列已存在（migrations/0060_sem_dispatch.sql:15，普通 uuid 列，
无唯一约束依赖——fence 为谓词级，不依赖新索引；候选查询已有 status/executor_kind 过滤，
`sem_request_id IS NULL` 附加判定的性能影响可忽略）。PR #42 无迁移文件，符合授权边界
（Schema 变更需人类单独批准——本方案不触发）。

## 9. 与在途工作的收敛（Planner 裁决请求）

**发现：PR #42（OPEN Draft，`fix/dev-task-016-sem-submit-claim-fence` @ b4827d13，DEV-TASK-016）
即本竞态的 fence 修复实现**，与 EV-TASK-009 目标同源同范围：

- 生产改动 = 本报告 §3 方案，逐条吻合；
- 本地验证（C:/projects/ai-pm-dt16-evidence/）：sem_dispatch 6/6 + run_dispatch 33/33 绿、
  撤 fence 反向控制 3 用例红（因果闭环）；
- 分叉点 8b3cdf4e = 8e8e22af 的父提交；PR #43 与 PR #42 均在 `tests/sem_dispatch.rs` 尾部
  追加竞态用例（断言相反：can-claim vs cannot-claim），合并需手工消解（保留 cannot-claim 版本、
  去重 BlockingSemPort 等夹具）。

**建议收敛路径**（待审核批准）：EV-TASK-009 不重写实现，以 PR #42 的 diff 为 Phase B 基底：
在新分支（提交带 `[AI-PM:EV-TASK-009]` 前缀）将修复 rebase 到 8e8e22af、消解测试文件重叠、
补 §7.3 缺口用例 → 新 Draft PR 关联 Issue #44；PR #42 与 DEV-TASK-016 由人类裁决标记为
被取代（superseded）；已登记的 DEV-TASK-017 独立审查指向最终 PR。备选（不推荐）：忽略
PR #42 全新实现——重复劳动且制造相互冲突的 Draft。

## 10. 结论

- 根因确认：Claim 四处候选谓词缺 `sem_request_id IS NULL`，W = Tx1 COMMIT → Tx2 之间；
  危害 = 抢占 + 孤儿 SEM execution（无补偿扫描入口）+ 双执行。
- 最小修复：fence 四谓词 + Tx2 谓词绑定 request_id（先记录后补偿）；零迁移；锁序不变；无死锁新增。
- 恢复/幂等/事件账目在 fence 下闭合；Model A/B 同模板同一正确性。
- Phase A 完成，**停等设计审核**；Phase B/C 按 §9 批准后的收敛路径执行。
