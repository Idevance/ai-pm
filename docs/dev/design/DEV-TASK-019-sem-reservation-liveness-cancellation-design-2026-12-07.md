# DEV-TASK-019 — SEM 保留窗口 Liveness 与取消语义设计

- 日期：2026-12-07
- 类型：DESIGN（无生产源码 / 测试 / Schema / Migration / API / MCP / Runner 改动）
- 仓库：luqizheng/ai-pm（设计分支 `design/dev-task-019-sem-reservation-liveness`）
- 任务文件：`docs/dev/tasks/DEV-TASK-019-sem-reservation-liveness-cancellation-design.md`（planning 分支 @48627782）
- 关联：DEV-TASK-016 / 017 / 018 / 020；发现项 F-017-1 / F-017-2 / F-017-3；DEV-TASK-020 O-1
- 授权：用户 2026-12-07 派发；范围 = 设计 + 只读代码核查

## 执行基线

| 仓库 | 分支 | 执行时 SHA | 与前置报告的关系 |
|---|---|---|---|
| luqizheng/ai-pm | master | `cfb75f644133ad30f137cf4ea00bd1893d0e25b1`（PR #42 合并点） | 与 DEV-TASK-019 任务 baseline、DEV-TASK-020 报告基线一致，未漂移 |
| luqizheng/smark-sem | main | `4c4bce7038d1d67b49fdea13e74bf94ce85810a9` | 与 DEV-TASK-020 报告基线一致（`git ls-remote` 远端=本地），服务端幂等行为无变化 |

方法：独立 worktree（`C:/projects/ai-pm-dt019-wt`）基于 github/master 全量重读相关源码；所有行号以执行时 HEAD 实读为准，不沿用 017/020 报告行号。smark-sem 侧行为结论直接承继 DEV-TASK-020（基线未变，无需重跑）。

## 结论

**DESIGN_COMPLETE_WITH_OPEN_DECISIONS。**

- F-017-1 / F-017-2 / F-017-3 与 DEV-TASK-020 载荷稳定性约束可以用**一套统一方案**闭合，核心机制只有四个：
  1. **D1 载荷快照**：`sem_request_id` 首持久化的同一条 UPDATE 同事务写入 prompt 快照（新列 `sem_prompt_body`）；
  2. **D2 提交失败分类处置**：独立 `sem_submit_attempts` 计数 + 复用现有指数退避 + 预算耗尽落现有终态 `failed`；
  3. **D3 取消门禁扩展 + 释放义务扫表谓词扩展**：保留 Run（reserved）可取消；释放扫表从 `executor_kind='sem'` 放宽到 `sem_request_id IS NOT NULL`；
  4. **D4 Task 终态化同事务清理**：终态写路径按既有统一锁序 `project → run → task` 重排后，同事务取消其 queued Run。
- **零新增 Run 状态**：全部复用现有 `delivery.task_run` 状态机、列、计数器、扫表与 SEM API；状态机合法边零变更。
- Schema 变更最小集（一个迁移，0063 号为占位、以实施时下一可用号为准）：2 列 + 1 CHECK + 1 可选部分唯一索引 + 1 部分索引重建；每项均有「现有字段不可满足不变量」的证明与替代方案成本对照（§10、§6.3）。
- 不依赖 SEM 侧任何未来契约（409 IdempotencyConflict、保留窗口）。
- 8 项产品政策问题需人工裁决（§15），全部有推荐项，不阻塞设计定稿。

---

## 1. 现有生命周期与代码路径图（as-is，@cfb75f64）

### 1.1 SEM 保留窗口相关路径总览

```mermaid
flowchart LR
    subgraph Task["Task 写路径（ready 态前置）"]
        UI["update_task<br/>pm_write/task.rs:173"]
        CMD["apply_task_transition<br/>command_executor/transition.rs:47"]
    end
    subgraph Worker["ai-pm-worker 每 60ms tick（main.rs:29,209-251）"]
        DISP["dispatch_round<br/>sem_dispatch.rs:36"]
        SYNC["sync_round<br/>sem_dispatch.rs:324"]
        REL["release_terminal_round<br/>sem_dispatch.rs:564"]
    end
    subgraph Claim["Model A/B 认领"]
        CL["claim_core<br/>claim.rs:323"]
    end
    subgraph REST["pm-api"]
        RC["POST /v1/pm/task-runs/{id}/cancel<br/>project_lifecycle.rs:236"]
        AR["project close/archive<br/>archive.rs:69"]
    end
    SEM[("smark-sem<br/>inbox / execution / release_log")]

    UI -- "①派发候选 JOIN t.status='ready'<br/>sem_dispatch.rs:50" --> DISP
    CMD -.->|"仅通过门禁后间接驱动"| DISP
    DISP -- "②锁定复核 P→R→T<br/>键持久化 sem_dispatch.rs:203-212" --> SEM
    DISP -- "③受理落账守卫<br/>sem_dispatch.rs:250-254" --> SYNC
    SYNC -- "④get_execution 状态推进" --> SEM
    RC -- "⑤取消门禁<br/>run_executor.rs:52-56" --> REL
    AR -- "⑥queued Run 条件取消<br/>archive.rs:213-268" --> REL
    CL -- "⑦fence sem_request_id IS NULL<br/>claim.rs:349/368/449/468" --> DISP
    REL -- "⑧get/request_release" --> SEM
```

### 1.2 关键代码锚点表（全部 @cfb75f64 实读）

| # | 路径 | 锚点 | 行为 |
|---|---|---|---|
| A1 | 派发候选发现 | `sem_dispatch.rs:41-56` | `run_kind='delivery' ∧ status='queued' ∧ executor_kind IS NULL ∧ next_dispatch_at<=now() ∧ scheduling_shield='none'`，**JOIN `t.status='ready'`**（:50）；批量 16 |
| A2 | 锁定复核 | `sem_dispatch.rs:80-115` | 锁序 `project(FOR UPDATE) → run(FOR UPDATE OF r SKIP LOCKED) → task(FOR UPDATE)`；复核不含 `t.status` 以外的候选条件变化 |
| A3 | Task 锁定读 | `sem_dispatch.rs:118-133` | `SELECT status, retry_exhausted, task_type, title, description ... FOR UPDATE` —— **prompt 原料在此取任务行实时值** |
| A4 | 门禁 deny | `sem_dispatch.rs:136-198` | 依赖/Product/claimability 三门 → `requeue_with_backoff`（`lease.rs:110-132`：`dispatch_attempts+1`、`next_dispatch_at=now()+min(cap,2^attempts)`、`release_reason`、`WHERE status='queued'`） |
| A5 | 幂等键持久化 | `sem_dispatch.rs:200-212` | 首提 `Uuid::new_v4()` 写 `sem_request_id`（`UPDATE ... WHERE id=$1 AND sem_request_id IS NULL`），**事务提交先于网络调用**（:212） |
| A6 | prompt 现建 | `sem_dispatch.rs:214-219` | `format!("# {title}\n") + description` —— **每次提交尝试重建** |
| A7 | 提交 | `sem_dispatch.rs:233-245` | 事务外网络调用；**任何** `SemPortError` 变体 → `tracing::warn` → `return false`，**零落库**（不推进 attempts、不写退避） |
| A8 | 受理落账守卫 | `sem_dispatch.rs:249-291` | `UPDATE ... SET executor_kind='sem' WHERE id AND project_id AND sem_request_id=$3 AND executor_kind IS NULL` —— **无 status 谓词**；受理即写审计 + `RUN_STAGE_CHANGED/sem_submitted` 事件 |
| A9 | 状态同步 | `sem_dispatch.rs:324-364` | 活跃集 `executor_kind='sem' ∧ status IN (queued,claimed,running)`；`classify_sem_state`（:307-319）映射 claimed/running/failed |
| A10 | 释放补偿扫表 | `sem_dispatch.rs:564-636` | `executor_kind='sem' ∧ sem_released_at IS NULL ∧ status IN (cancelled,failed,timed_out,succeeded)`；先 `get_execution`（released → 直接记账；NotFound → `not_found_on_sem` 记账），再 `request_release`（携带实时 `binding_epoch`） |
| A11 | REST 取消门禁 | `run_executor.rs:52-56` | `cancellable = status∈{claimed,running} ∨ (status='queued' ∧ executor_kind='sem')` —— **保留 Run（queued ∧ sem_request_id NOT NULL ∧ executor_kind NULL）不在内** |
| A12 | REST 取消执行 | `run_executor.rs:107-240` | `record_termination`：transition guard → 条件 UPDATE 终态 + 清凭据 + failure 行（按 reason）+ 审计 + `RUN_FINISHED` 事件 + `RunCompleted` outbox；随后（:71-98）`request_release` + `sem_released_at`；**pm-api 不持 SEM port（`project_lifecycle.rs:266` 传 `None`），release 全靠 worker 扫表** |
| A13 | 状态机合法边 | `run_transition_guard.rs:99-126` | Delivery：**`(queued→cancelled)` 本来就是合法边（:104）**；`(queued→failed)` 也合法（:103） |
| A14 | Claim fence | `claim.rs:349,368,449,468` | 阶段 A/B 候选一律 `sem_request_id IS NULL`（叠加既有 `executor_kind<>'sem'`） |
| A15 | Claim 任务终态分支 | `claim.rs:558-566` | 候选通过 fence 后才会走到 `cancel_run(...,"task_terminal")` —— **fence 使保留 Run 永不进入该分支** |
| A16 | Model A 活跃计数 | `claim.rs:496-511` | 无候选时按 `status IN (queued,claimed,running)` 计数 → **含保留僵尸 Run，误报 `RunAlreadyClaimed`** |
| A17 | Task 直写 | `pm_write/task.rs:173-277` | 终态迁移先取项目级图 advisory 锁（:202-212，仅 `unlocks_downstream` 时）→ task `FOR UPDATE`（:216-221）→ 13 态机校验 → **`title/description` 直写 + revision+1，不产生 Revision 快照**；注释（:282-283）「title/description/knowledge_refs 不属于执行契约」 |
| A18 | 命令通道迁移 | `command_executor/transition.rs:47-100` | 图 advisory 锁（:62）→ task `FOR UPDATE`（:67）；`active_run_stopped` 是调用方事实声明（:8,:100），**事务内不清 Run** |
| A19 | Task 终态集合 | `pm-domain/src/task.rs:35-39` | `TERMINAL = [completed, cancelled, failed, superseded]` |
| A20 | Revision 快照内容 | `pm_write/task_revision.rs:23-63`、`migrations/0042_task_revision.sql:12-27` | 快照列 = goal / scope(constraints) / deliverables / task_type / git_branch / milestone_id / ai_role_version_id / acceptance_criteria —— **不含 title / description** |
| A21 | 归档收口 | `archive.rs:69-105,213-268` | 锁序 `project(FOR UPDATE) → queued runs(FOR UPDATE)`；**取消全部 queued Run（无 sem_request_id / executor_kind 过滤）**，但仅置 `status/termination_reason/terminated_at` |
| A22 | Worker 配置 | `run_dispatch/mod.rs:146-176`、`apps/ai-pm-worker/src/main.rs:29` | tick=60ms；`lease_secs=300`；`backoff_cap_secs=300`（env 可调） |
| A23 | Adapter 错误压平 | `pm-infrastructure/src/sem_sdk_adapter.rs:112-123` | `IdempotencyConflict→IdempotencyConflict`；`Validation/Authentication→Rejected`；`FencingConflict→Fencing`；`NotFound→NotFound`；`Configuration→Config`；**其余（`OutcomeUnknown`/`TransientService`/`RateLimited{retry_after}`/`Transport`/`UnverifiedPreAuthentication`/`Protocol`）全部→`Transport`** |
| A24 | Adapter 受理丢弃 | `sem_sdk_adapter.rs:171-174` | 受理回执只取 `execution_id`+`accepted_at`；**`Acceptance::Accepted/Duplicate` 判别被丢弃**（重放不可观测） |
| A25 | Port 错误面 | `pm-application/src/sem_execution.rs:98-118` | 6 变体：`Config / Rejected / Fencing / NotFound / IdempotencyConflict / Transport` |
| A26 | SEM 服务端 | smark-sem @4c4bce7 `execution_api.rs:180-235` | `inbox ON CONFLICT (request_id) DO NOTHING`（:180-191）→ 冲突即 `Duplicate` 202；新键走 `execution` 主键存在性门（:192-219）；**无任何 payload 比对、submit 路径永不 409**（DEV-TASK-020 §4.2 已证） |
| A27 | 保留列 | `migrations/0060_sem_dispatch.sql:15-16,23-27` | `sem_request_id uuid`（无唯一约束）、`sem_released_at timestamptz`、部分索引 `idx_task_run_sem_release_pending`（谓词含 `executor_kind='sem'`） |
| A28 | 失败表 | `migrations/0001_baseline.sql:2058-2070,4582-4586` | `delivery.task_run_failure` **主键 = run_id（每 Run 至多一行）**；category ∈ {infrastructure, execution, validation, permission, policy_violation, missing_dependency, unknown} |

### 1.3 现状缺陷映射（F-017-1/2/3 + O-1 @执行时 HEAD）

| 发现 | 现状机制缺陷 | 锚点 |
|---|---|---|
| F-017-1a 提交失败热重试 | A7 零落库 → 候选条件（`next_dispatch_at<=now()`）恒真 → 每 60ms 同键重试，无退避无上限；SEM 宕机时叠加 SDK 10s 单请求超时 | `sem_dispatch.rs:233-245` |
| F-017-1b 保留 Run 不可取消 | A11 门禁不含保留 Run → 409 `NOT_CANCELLABLE`（`project_lifecycle.rs:270-277`）；唯一逃生通道 = 项目归档（A21） | `run_executor.rs:52-56` |
| F-017-2 终态任务僵尸 Run | A1 JOIN `ready` 排除再派发；A14 fence 排除 Claim 终态清理分支（A15）；A11 排除 REST 取消 → Run 永久 `queued`；副作用 A16 误报 | 三路径交叉 |
| F-017-3 in-flight 取消未定义未测试 | 受理守卫（A8）不查 status：取消后迟到受理会把 `executor_kind` 置 `sem`，依赖 A10 扫表收敛——行为成立但无确定性测试钉住 | `sem_dispatch.rs:249-291` |
| O-1 载荷漂移 | A6 每次重建 prompt（实时 title/description）+ A26 服务端不比对载荷（同键异载荷=202 Duplicate 静默保留首次载荷）；`update_task` 允许 ready 态直改 title/description（A17）→ 首提失败 + 编辑 + 重试窗口内**执行载荷不可预期且不可观测**（A24 连 Duplicate 信号都丢弃） | `sem_dispatch.rs:214-219` |

**对前置报告的两处修正（本设计执行时实读发现）**：

1. **取消缺口的精确定位**：`(queued→cancelled)` 在 Delivery 状态机里**本来就是合法边**（A13，`run_transition_guard.rs:104`），`record_termination` 对 `IllegalEdge{from:Queued}` 的特判（`run_executor.rs:150-163`）只服务于非 Cancelled 目标态（如 `timeout`→`timed_out`）。保留 Run 不可取消的原因**纯粹是 A11 门禁谓词**，不需要动状态机与守卫。修复面 = 一处谓词 + 测试。
2. **DEV-TASK-020 §10.1 交接建议 (a) 不可直接落地**：「prompt 改取 Run 已钉住的 `task_revision_id` 对应内容」——Revision 快照**根本不含 title/description**（A20，`0042` 建表列清单 + `task_revision.rs:23-63` 快照 SELECT 字段清单）。Run 行钉住的指针无法恢复派发 prompt。载荷绑定必须另选机制（§10）。

---

## 2. 设计不变量（任务文件 → 机制映射）

| # | 不变量（任务文件原文口径） | 机制落点 |
|---|---|---|
| I1 | F-02 fence 保持有效：`sem_request_id IS NOT NULL` 不可被 Model A/B 认领 | 本设计不触碰 A14 四处谓词；保留 Run 取消后落终态，天然退出候选集 |
| I2 | 远端受理不确定时禁止清键/换键 | 全设计无任何 `sem_request_id` 清除/替换写点（现状唯一写点 A5 的 `WHERE sem_request_id IS NULL` 保持）；D1 快照与键同事务、同生命周期 |
| I3 | 传输失败 ≠ SEM 未受理 | D3 取消一律落本地终态后交释放扫表；扫表只认 SEM 契约证据（`get_execution` 快照 / 404 NotFound / release disposition），从不以本地超时推断远端 |
| I4 | 不因本地超时/心跳缺失宣告远端已释放 | 同 I3；`sem_released_at` 仅由 A10/`record_termination` 的 SEM 证据路径写入 |
| I5 | 迟到受理必须对持久化键记账；本地终态 Run 必须有安全补偿 | 受理守卫（A8）保持不查 status（记录事实）；释放义务扫表谓词扩展到全部 `sem_request_id IS NOT NULL` 终态 Run（D3-2） |
| I6 | 取消不产生双重所有权、不丢失可能已受理的远端执行、不需要手工改库 | 所有权公理（§4）；P1 取消 = 本地撤回调度意图 + 保留远端释放义务，两个生命周期都由既有机制闭环 |
| I7 | 重试不得是无界热循环；耗尽/暂停须可见可恢复 | D2：指数退避 + 独立预算 + 耗尽落现有终态 `failed`（失败行 + 审计 + 事件）；恢复 = 既有业务重试（新 Run 新身份） |
| I8 | 持久化键绑定的语义载荷跨重试、跨重启稳定 | D1：快照与键同事务持久化；重试只读快照；CHECK 约束钉住不变量 |
| I9 | 保持既有锁序，除非另行证明安全 | 全部写路径维持 `project → run → task`；D4 终态化清理按同序重排（§8.3） |
| I10 | 同键重放收敛为一个 SEM 执行行 ≠ 端到端 exactly-once Harness 执行 | 显式保留 DEV-TASK-020 §1 区分：本设计只治理 Platform 侧行为；Runner 侧执行语义归 SEM/Runner 域 |

---

## 3. 所有权公理与保留相位模型（推荐状态转换表）

### 3.1 所有权公理

- Run 执行所有权唯一权威 = `delivery.task_run.executor_kind`（`'sem'` = SEM 通道已受理；`'mcp'` = 设备路径；`NULL` = 未定）。
- **P1 保留相位不是第三种所有权**：`sem_request_id NOT NULL ∧ executor_kind NULL` 表示「Platform 已为本次执行锁定提交身份、受理结果未定」。此时 Platform 保留调度权（可退避重试、可取消），SEM 侧可能已持久化受理（不可观测）。
- 取消 P1 Run = 撤回 Platform 调度意图（本地终态），**不**清除提交身份、**不**伪造受理事实；若远端实际已受理，释放义务由扫表履行（I5/I6）。
- 迟到受理落账（`executor_kind='sem'` 置于已取消 Run）是**记录远端事实**，不是把执行权授予一个已取消的 Run；其唯一后续 = 释放补偿。

### 3.2 保留相位复合状态表（全部由现有列派生，零新状态）

| 相位 | 判定谓词（现有列） | Model A/B Claim | SEM dispatch | REST cancel | Task 终态化联动 | 释放义务（扫表） |
|---|---|---|---|---|---|---|
| **P0 未预留** | `queued ∧ sem_request_id IS NULL ∧ executor_kind IS NULL` | 可认领（现状） | 可首提 | 409（现状，OPEN-1） | 现状：Claim `task_terminal` 分支懒清理（A15）；推荐后变为 D4 同事务清理 | 无 |
| **P1 保留** | `queued ∧ sem_request_id IS NOT NULL ∧ executor_kind IS NULL` | fence 拒（A14） | 同键同快照重试 + 退避 + 预算（D1/D2） | **✔ 新增允许（D3-1）** | **✔ 同事务取消（D4）** | **✔ 谓词扩展后覆盖（D3-2）** |
| **P2 已受理·未启动** | `executor_kind='sem' ∧ status='queued'` | fence 拒 | 否（`executor_kind IS NULL` 不满足） | ✔（现状 A11） | ✔ 同事务取消（D4，queued 即取消） | ✔（现状 A10） |
| **P3 执行中** | `executor_kind='sem' ∧ status∈{claimed,running}` | n/a | sync_round 推进（A9） | ✔（现状） | 不在本设计范围（执行中 Run 停止归 D5/显式取消，§14 边界） | 终态后 ✔ |
| **P4 终态** | `status ∈ {succeeded,failed,cancelled,timed_out}` | n/a | 否（终态不可变） | 409（现状） | n/a | `sem_request_id IS NOT NULL ∧ sem_released_at IS NULL` 时扫表直到记账 |
| **Parked（非终态·非 ready）** | `status='queued' ∧ sem_request_id IS NOT NULL ∧ t.status ∉ {ready} ∪ TERMINAL`（如 blocked） | fence 拒 | 否（JOIN `ready` 排除）→ 就绪后自动恢复同键同快照提交 | **✔ 新增允许（人工撤回出口，D3-1）** | 非终态不触发；回到 ready 自动恢复 | 若被取消则同 P1→P4 |

**状态机合法边 delta：零**。所有相位跃迁都落在既有合法边上（`queued→cancelled`、`queued→failed`、`queued→claimed`、`claimed→running`、终态不可变）；本设计只改变「谁在什么条件下允许触发既有边」。

### 3.3 新增/变更行为 delta 表

| # | 变更 | 触发条件 | 行为 | 现状对比 |
|---|---|---|---|---|
| Δ1 | 保留 Run 可取消 | REST cancel 且 P1（含 Parked） | `record_termination` 走既有 `queued→cancelled`；`executor_kind` 不动；审计 reason 沿用 `user_cancel` | 现状 409 |
| Δ2 | 提交失败分类记账 | `port.submit_execution` 返回 Err | Transport 类：`sem_submit_attempts+1` + 指数退避写 `next_dispatch_at` + `release_reason='sem_submit_failed'`；超预算 → 终态 `failed`（reason `sem_submit_exhausted`）。永久类（Config/Rejected/Fencing/IdempotencyConflict）：**首遇即终态**，reason 按类区分 | 现状零落库 |
| Δ3 | 释放义务扫表谓词扩展 | `release_terminal_round` 候选谓词放宽为 `sem_request_id IS NOT NULL ∧ sem_released_at IS NULL ∧ status IN 终态` | P1 取消的 Run 若远端已受理（或未来才受理）也会被释放；未受理 → `get_execution` 404 → `not_found_on_sem` 记账收敛 | 现状仅 `executor_kind='sem'` |
| Δ4 | Task 终态化同事务清理 | `update_task` / `apply_task_transition` 迁移到 TERMINAL 态 | 同事务按 `project→run→task` 锁序取消该 Task 全部 queued Run（复用 `lease::cancel_run`），含保留/已受理 Run | 现状依赖 Claim 懒分支（fence 下对保留 Run 失效） |
| Δ5 | 载荷快照 | 首提键持久化 UPDATE | 同一条 UPDATE 同事务写 `sem_prompt_body`；重试只读快照；CHECK 约束 `sem_request_id IS NULL OR sem_prompt_body IS NOT NULL` | 现状每次重建 |

---

## 4. Submit / Retry / Cancel / Acceptance / Release 时序图

### 4.1 正常提交（一次成功）

```mermaid
sequenceDiagram
    participant W as worker tick
    participant DB as ai-pm PG
    participant SEM as smark-sem

    W->>DB: tx1 锁序 P→R→T 复核 + 门禁
    W->>DB: tx1 首提 UPDATE: sem_request_id=K, sem_prompt_body=快照P（同一语句同事务）
    W->>DB: commit tx1（受理不确定窗口自此开始）
    W->>SEM: submit(execution_id=run_id, K, P)（事务外）
    SEM-->>W: 202 Accepted（inbox K + execution run_id=P）
    W->>DB: tx2 受理落账: executor_kind='sem' WHERE sem_request_id=K AND executor_kind IS NULL
    W->>DB: tx2 审计 sem_dispatch_submitted + 事件 sem_submitted; commit
    Note over W,DB: P1 → P2，之后 sync_round 推进
```

### 4.2 提交失败 → 退避 → 重试 → 预算耗尽（D2）

```mermaid
sequenceDiagram
    participant W as worker tick
    participant DB as ai-pm PG
    participant SEM as smark-sem

    W->>DB: tx1 键+快照持久化（同 4.1）
    W->>SEM: submit(K, P)
    SEM-->>W: 错误（分类见 §6）
    alt Transport 类（可重试）
        W->>DB: tx3: sem_submit_attempts+1, next_dispatch_at=now()+min(cap,2^n), release_reason='sem_submit_failed' WHERE status='queued'
        Note over W: 退避期间不进候选；取消/终态化使本 UPDATE no-op
        loop 直至受理或预算耗尽（默认 8 次）
            W->>SEM: submit(同一 K, 同一快照 P —— 只读 sem_prompt_body)
        end
        W->>DB: 预算耗尽 → tx4: queued→failed（termination_reason='sem_submit_exhausted'）+ failure 行(infrastructure, retryable=true) + 审计 + RUN_FINISHED 事件
        Note over DB: 恢复 = 既有业务重试：新 Run 行 = 新 execution_id = 新键（身份不变量不破坏）
    else 永久类（Config/Rejected/Fencing/IdempotencyConflict）
        W->>DB: 首遇即 tx4 同款终态化（reason=sem_submit_rejected / sem_client_config / sem_fencing_conflict / sem_idempotency_conflict; failure category=validation/infrastructure, retryable=false）
        Note over W: 不烧退避预算；IdempotencyConflict 在 D1 快照下应为不可能事件，出现即人工排查
    end
```

### 4.3 P1 取消 × 三种远端时序（D3，闭合 F-017-3）

```mermaid
sequenceDiagram
    participant U as 用户(REST cancel)
    participant DB as ai-pm PG
    participant W as worker
    participant SEM as smark-sem

    U->>DB: cancel_run: 门禁通过（P1 新增允许）
    U->>DB: record_termination: queued→cancelled（合法边）+ 审计 + RUN_FINISHED
    Note over DB: executor_kind 保持 NULL；sem_request_id 保留（I2）
    alt SEM 从未收到提交
        W->>SEM: 扫表 get_execution(run_id)
        SEM-->>W: 404
        W->>DB: mark_sem_released('not_found_on_sem') 收敛
    else SEM 已受理但受理未落账（或提交仍在网络中）
        Note over SEM: submit 已/将持久化 inbox K + execution
        W->>DB: 迟到受理落账守卫（无 status 谓词）: executor_kind='sem'（记录远端事实）
        W->>SEM: 扫表 get_execution → 携 binding_epoch request_release
        SEM-->>W: release 受理
        W->>DB: sem_released_at=now() + 审计（disposition）
    else 提交失败（SEM 未受理）
        W->>DB: 退避 UPDATE WHERE status='queued' → no-op（已取消）
    end
    Note over W,DB: 全程无双重执行所有权；无手工改库；一次取消即终态
```

### 4.4 Task 终态化同事务清理（D4，闭合 F-017-2）

```mermaid
sequenceDiagram
    participant C as 调用人(UI/命令通道)
    participant DB as ai-pm PG
    participant D as dispatch_round(并发)
    participant W as worker 扫表

    C->>DB: tx: 图 advisory 锁（终态迁移，现状）
    C->>DB: tx: project FOR UPDATE（新增，锁序第一把）
    C->>DB: tx: 该 Task 全部 queued Run FOR UPDATE（新增）
    C->>DB: tx: task FOR UPDATE + 13 态机校验（现状）
    C->>DB: tx: task 终态 UPDATE（现状）
    C->>DB: tx: 逐 Run lease::cancel_run（queued→cancelled + 事件）+ 一条终态化审计
    C->>DB: commit
    par 并发派发（同一 Run）
        D->>DB: tx: project FOR UPDATE（等 C 提交，同锁序无死锁）
        D->>DB: 复核 status='queued' 失败 → 跳过（或 SKIP LOCKED 直接跳过）
    end
    opt 取消的保留/已受理 Run
        W->>SEM: release_terminal_round（Δ3 谓词）释放补偿
    end
    Note over C,DB: 纵深防御：worker 周期小扫（S5 可选）兜底本事务外的残留（SKIP 竞争、未来新写路径）
```

### 4.5 释放补偿（含失败重试，现状 A10 语义保持）

```mermaid
sequenceDiagram
    participant W as worker release_terminal_round
    participant DB as ai-pm PG
    participant SEM as smark-sem

    W->>DB: 候选 = sem_request_id IS NOT NULL AND sem_released_at IS NULL AND status IN 终态（Δ3）
    loop 每 Run（批量 32）
        W->>SEM: get_execution
        alt 已 released/released_unbound
            W->>DB: mark_sem_released('already_released')
        else 404
            W->>DB: mark_sem_released('not_found_on_sem')
        else 存在
            W->>SEM: request_release(binding_epoch, unbound 时 epoch=None)
            alt 成功
                W->>DB: sem_released_at=now() + 审计 disposition
            else Fencing（get 与 release 间绑定变化）
                Note over W: 下一 tick 以新 epoch 重试（现有行为）
            else 其他错误（SEM 宕机等）
                Note over W: 下一 tick 重试；释放是补偿义务不设预算（transient 类）；
                Note over W: 批量串行 + 10s 超时天然节流；S5 可选按 Run 退避
            end
        end
    end
```

---

## 5. 并发竞争矩阵

参与者：`DISP`=dispatch_round 单 Run 段、`CL`=claim_core、`RC`=REST cancel（record_termination）、`TT`=Task 终态化（D4）、`AR`=归档、`ACC`=受理落账、`SW`=释放扫表、`SYNC`=sync_round、`BKF`=提交失败退避记账（Δ2）、`ED`=提交编辑（update_task 非终态直写）。

| 竞争对 | 锁交集与顺序 | 结果（先到者 / 后到者） | 依据机制 |
|---|---|---|---|
| DISP × DISP（同 Run） | run 行 `FOR UPDATE OF r SKIP LOCKED` | 一方锁定复核，另一方跳过 | A2 现状 |
| DISP × CL | 同一 run 行：CL fence 在候选谓词层排除保留 Run；P0 Run 双方 SKIP LOCKED 串行 | P0：先到者胜（认领或预留，互斥）；P1+：CL 永不见 | A14 现状（F-02 保持） |
| DISP × RC | DISP 事务在键持久化后即提交（网络在事务外）→ 行锁持有窗口毫秒级；RC 在 DISP 事务期间阻塞后读到 queued | 先 RC 后 DISP 提交：受理落账照记（无 status 谓词）→ SW 释放收敛；先 DISP 提交键后 RC：同左 | §4.3；Δ1+A8 |
| DISP × TT | 双方同锁序 `P→R→T`，project 行锁线性化 | 先 TT：DISP 复核 `status='queued'`/SKIP LOCKED 失败 → 跳过；先 DISP：TT 等 P，提交后 TT 取消 queued Run（若受理在网络窗口落地 → SW 收敛） | D4 + §8.3 |
| DISP × AR | project 行锁线性化（现状 I1-010/012/013） | 先 AR：DISP 读 `closed` 跳过；先 DISP：AR 随后条件取消全部 queued | A21 现状 |
| RC × RC（同 Run） | record_termination transition guard 行锁 | 先者 200 终态；后者终态不可变 → `Ok(false)` → 409 | A12 现状 |
| RC × BKF | 均为 run 行短事务 | 退避 UPDATE 带 `WHERE status='queued'`：先 RC 后 BKF → no-op；先 BKF 后 RC → 正常取消 | Δ2 |
| ACC × RC | ACC 行锁毫秒级；无 status 谓词 | 任意顺序：`executor_kind='sem'` 落在 cancelled Run 上 = 记录远端事实 → SW 收敛 | A8 保持（I5） |
| ACC × TT | TT 持 R 锁期间 ACC 阻塞；TT 提交后 ACC 落账 | 同上，收敛 | 同上 |
| SW × SW | 无行锁预取（候选读不加锁）；`mark_sem_released` 条件 UPDATE `WHERE sem_released_at IS NULL` 幂等 | 可能双发 request_release：SEM 侧 release 幂等/fencing 兜底，disposition 如实记账；最坏多一次释放调用 | A10 现状 |
| SW × DISP | 不同 Run 集（终态 vs queued），无交集；同 Run 时序上 SW 只看终态 | 无竞争 | — |
| SYNC × RC | SYNC 活跃集 `status IN (queued,claimed,running)`；RC 先到 → SYNC transition guard 对终态失败 → no-op；SYNC 先到 → 状态推进后 RC 照常取消 | 收敛 | A9/A12 现状 |
| TT × ED（同 Task 并发写） | 图 advisory 锁（终态侧）+ task 行 CAS/`FOR UPDATE` | 现状机制不变；ED 的 revision CAS 拒绝过期写 | A17 现状 |
| TT × 依赖建边 | 双方先取同一把项目级图 advisory 锁 → 互斥串行，行锁不交叉 | 无死锁 | A17/A18 现状（T-025） |
| ED × DISP（title/description 编辑 × 重试） | 不同行（task vs run+project）；D1 后 DISP 重试读快照 | 编辑不再影响在途提交载荷；快照 = 首提时点内容 | D1（闭合 O-1 漂移面） |
| AR × RC | AR 取消 queued（含保留）；RC 只处理 queued/claimed/running | 先 AR 后 RC：Run 已终态 → RC 409；先 RC 后 AR：AR 条件 UPDATE 不含已终态行 | A21/A12 现状 |

**双花/双执行不可能性**：任何时序下，一个 Run 至多一次 SEM 受理落账（A8 守卫 `executor_kind IS NULL`）；同键重放由 SEM inbox 主键收敛（A26）；换键路径不存在（I2）；Model A/B 与 SEM 通道互斥由 fence 保证（I1）。

---

## 6. PostgreSQL 事务与锁顺序分析

### 6.1 统一锁序清单（现状 + 设计后）

| 路径 | 行锁序列 | 一致性 |
|---|---|---|
| dispatch（A2） | `project → run(SKIP LOCKED) → task` | 基准序 |
| claim（A14 上下文） | `project → run(SKIP LOCKED) → task` | 基准序 |
| 归档（A21） | `project → queued runs` | 基准序前缀 |
| REST cancel（A12） | `run`（transition guard） | 单锁，无环 |
| 受理落账（A8）/ 释放记账（A10 尾）/ 退避记账（Δ2） | `run` | 单锁，无环 |
| sync 推进（A9） | `run`（transition guard） | 单锁，无环 |
| **Task 终态化（D4 改造后）** | `图 advisory → project → queued runs → task` | **与基准序同向，无环**（§8.3） |

死锁判定：以 `project` 为全局第一把行锁、`run` 次之、`task` 最后，任何持 run 等 task 的事务（DISP/CL）与任何持 task 等 run 的事务（不存在——D4 后终态化先取 P/R 再取 T）不构成环；advisory 锁只出现在「先于一切行锁」的位置（T-025 既有约定），不参与行锁环。

### 6.2 事务边界（网络调用一律在事务外）

| 事务 | 内容 | 时长 | 竞态防护 |
|---|---|---|---|
| tx-dispatch（A2-A5） | P→R→T 锁 + 门禁 + 键与快照持久化 | 毫秒级 | 键守卫 `WHERE sem_request_id IS NULL`（行锁下无重复生成） |
| 网络（A6-A7） | submit | ≤10s（SDK 超时） | 不持锁；取消/终态化/编辑可并发 |
| tx-accept（A8） | 受理落账 + 审计 + 事件 | 毫秒级 | `sem_request_id=$3 ∧ executor_kind IS NULL`（保持无 status 谓词，I5） |
| tx-backoff（Δ2 新增） | attempts+1 + 退避 + release_reason | 毫秒级 | `WHERE id AND status='queued'`（取消/终态后 no-op） |
| tx-exhausted（Δ2 新增） | 终态 failed + failure 行 + 审计 + 事件 | 毫秒级 | transition guard 终态不可变幂等 |
| tx-cancel（A12） | record_termination（+可选内联 release） | 毫秒级 | transition guard |
| tx-terminalize（D4 新增段） | 图 advisory + P + queued runs + task + cancel_run×n + 审计 | 与 queued Run 数线性（通常 ≤1-2） | 锁序同向；cancel_run 内 transition guard 复核 |
| tx-release（A10 尾） | mark_sem_released | 毫秒级 | `WHERE sem_released_at IS NULL` 幂等 |

### 6.3 「Task 终态化与 reservation 清理能否同一事务」裁决

**可以，且推荐同一事务**；前提是终态化事务内的取锁顺序重排为 `project → runs → task`（即把新增的 project 行锁与 queued-run 行锁插到现有 task `FOR UPDATE` **之前**）。

- 可行性依据：`update_task`（A17）与 `apply_task_transition`（A18）的现有结构是 `图 advisory →（新增 P→R 插入点）→ task FOR UPDATE → 校验 → 更新`；插入点在 advisory 之后、task 锁之前，不违反 T-025「advisory 先于一切行锁」约定，也与 DISP/CL/AR 同向。
- 若不重排（先锁 task 再锁 runs，即 `T→R` 逆序）：与 DISP 的 `R→T` 构成经典环（DISP 持 R 等 T、终态化持 T 等 R），PG `deadlock_timeout`（默认 1s）兜底回滚之一，60ms tick 下会周期性触发 40P01 噪声——**禁止该实现方式**。
- 退路（若实施时发现未枚举的锁交互）：退化为「终态化事务不动 Run，仅靠 worker 周期小扫清理保留 Run」（D4-备选）。代价：清理延迟 ≤1 tick（60ms）+ Model A 误报窗口（A16）存续一个 tick；零锁序变更。本设计以同事务为主选、小扫为纵深防御（S5 可选）。

---

## 7. 失败类型处理策略（交付物 6）

### 7.1 三层错误分类对照

| SEM 服务端 | SDK 变体（`error.rs:25-72`） | Port 变体（A23 压平后） | 类别裁决 |
|---|---|---|---|
| 签名失败 401（无协议证据） | `UnverifiedPreAuthentication` | Transport | 重试类（配置错误的表现；退避烧完可见） |
| 体 >4MiB → 413 | `UnverifiedPreAuthentication` | Transport | 重试类（载荷确定性超限会耗尽预算终态化；S5 可选细分） |
| 信封/类型非法 400/422 | `Validation` | **Rejected** | **永久类** |
| 认证拒绝（签名后 401） | `Authentication` | **Rejected** | **永久类**（配置修复后走业务重试新 Run） |
| 存储 500 | `TransientService` | Transport | 重试类 |
| 429 | `RateLimited{retry_after_seconds}` | Transport（hint 丢弃） | 重试类（退避下界 ≥2^n s 覆盖；S5 可选透传 hint） |
| 5xx 其他 | `TransientService` | Transport | 重试类 |
| 连接失败 / DNS（发送前） | `Transport` | Transport | 重试类 |
| 超时 / 中途断连（发送后） | `OutcomeUnknown` | Transport | 重试类（**歧义结果**：同键重放按 A26 三种时序全部收敛，DEV-TASK-020 §4.3 已证；无需对账特殊路径） |
| 409（同键异载荷，**当前服务端永不产生**） | `IdempotencyConflict` | **IdempotencyConflict** | **永久类 + 告警**（D1 快照下应为不可能事件；若出现 = 键被外部复用或 SEM 契约变更，人工排查，禁换键） |
| 409 BINDING_ALREADY_ESTABLISHED / 412 | `FencingConflict` | **Fencing** | **永久类**（submit 路径不携带 fencing token，出现即异常） |
| 404 | `NotFound` | NotFound | submit 阶段不可能（提交即创建）；sync/release 阶段按 A10 现有处置 |

### 7.2 每类处置表（Δ2 机制）

| 类别 | 处置 | 计数与退避 | 终态 reason_code | failure 行 | 恢复路径 |
|---|---|---|---|---|---|
| Transport（含 OutcomeUnknown/5xx/429/401/413） | 退避重试（同键同快照） | `sem_submit_attempts+1`；`next_dispatch_at = now()+min(AI_PM_RUN_BACKOFF_CAP_SECS, 2^attempts)`；默认 8 次预算（env `AI_PM_SEM_SUBMIT_MAX_ATTEMPTS`） | 耗尽 → `sem_submit_exhausted` | category=`infrastructure`，retryable=`true`，reason_code=`sem_dispatch_exhausted` | 业务重试 = 新 Run（新身份新键），人工或 D5 触发（OPEN-3） |
| Rejected（Validation/Authentication） | 首遇即终态化，不重试 | — | `sem_submit_rejected` | category=`validation`，retryable=`false` | 修数据/配置后业务重试（新 Run） |
| Config | 首遇即终态化 | — | `sem_client_config` | category=`infrastructure`，retryable=`false` | 修配置后业务重试 |
| Fencing | 首遇即终态化 + warn 告警 | — | `sem_fencing_conflict` | category=`infrastructure`，retryable=`false` | 人工排查 |
| IdempotencyConflict | 首遇即终态化 + warn 告警（不可能事件防线） | — | `sem_idempotency_conflict` | category=`infrastructure`，retryable=`false` | 人工排查（键被外部复用 / SEM 契约变更） |

- 终态化复用 `record_termination` 同款动作序列（transition guard `queued→failed` 合法边、条件 UPDATE、failure 行 `ON CONFLICT (run_id) DO NOTHING`、审计、`RUN_FINISHED` 事件、`RunCompleted` outbox）。
- 退避记账不写审计/事件（避免每 tick 告警风暴）；可观测性 = `release_reason='sem_submit_failed'` + `sem_submit_attempts` + `next_dispatch_at`（列表页可见）+ `tracing::warn`（现状保留）。
- 与 deny 退避（A4）的关系：deny（依赖未满足等资格类）继续走 `requeue_with_backoff` 与 `dispatch_attempts`，**不消耗**提交预算；两个计数器语义分立（§10.2）。
- 释放路径（release/get_execution 失败）**不设预算**：释放是补偿义务，失败均为 transient 且有终态兜底语义（NotFound/released 记账收敛）；节流靠批量串行 + SDK 10s 超时天然形成；S5 可选按 Run 退避。

---

## 8. Request ID 与载荷稳定绑定（任务书问题 A，D1 详设）

### 8.1 问题重述（DEV-TASK-020 结论承继）

- SEM 以 `request_id` 去重且**不比对载荷**：同键异载荷 = 202 Duplicate，静默保留首次执行行（A26）。
- AI-PM 每次重试从 Task 行实时重建 prompt（A6）；ready 态 title/description 可被直改（A17）。
- 文档声称的 409 IdempotencyConflict 在当前服务端 submit 路径**未实现**——**禁止把「SEM 会拒绝载荷漂移」当作设计前提**（020 §4.7 失配结论）。

### 8.2 方案对比（任务书要求至少比较三种）

| 方案 | 机制 | 能否恢复原始请求 | 评价 |
|---|---|---|---|
| **(A) 扩展 Task Revision 快照**：把 title/description 纳入 `task_revision`，派发 prompt 改取 Run 已钉的 `task_revision_id` | 复用现有不可变快照机制 | 能（快照含全部原料） | **否决**。理由：① A20 证明现 Revision 不含 title/description，需改 `snapshot_and_insert` 字段集 + `update_task` 触发逻辑，**每次标题/描述编辑都产生 Revision 行**，与 PA07-IMP-002「实质变更才快照」的字段分类直接冲突，爆炸半径远超本问题；② 冻结点错位：Run 创建（queued）即冻结，而正确的契约点是**首次提交**；创建→首提窗口内的编辑会被错误地排除；③ 仍需改派发读路径，节省的只是 1 列，代价是执行契约语义全局变动 |
| **(B) 仅持久化 canonical fingerprint（hash）** | 键持久化时同存 `sha256(prompt_body)` | **不能**（hash 不可逆） | **否决作为唯一机制**（任务书明令：不能仅凭 fingerprint 假定能重建原始请求）。可作**补充**（S5 可选：审计/对账用指纹，检测 SEM 侧证据与本地快照一致性），不承担恢复职责 |
| **(C) Run 级载荷快照列（推荐）**：`delivery.task_run.sem_prompt_body text`，与 `sem_request_id` 在**同一条 UPDATE、同一事务**写入；重试只读快照 | 键与载荷同生共死 | 能（快照即原始请求体；其余请求字段全是常量或既有列：`execution_id`=run 主键、`content_type`/`harness_profile`/`supervision_mode`=常量、`correlation_id`=task_id 既有列、`request_id`=键本身） | **推荐**。单写点（首提）、单读点（重试）、零跨域语义变动；CHECK 约束把不变量钉进 Schema；成本 = 1 列 + 1 CHECK（§8.4） |
| (D) outbox/事件载荷暂存 | 把首提载荷写入 outbox 事件 | 能（事件 payload） | **否决**。outbox 生命周期 = 事件消费与清理，不是持久执行契约存储；清理策略会删载荷；语义错位 |
| (E) 依赖 SEM 409 检测漂移 | 不存快照，靠服务端拒绝 | — | **禁止**（当前永不产生 409；未来即使实现，也只能作为 D1 失效时的告警防线，不能作为绑定机制） |

### 8.3 「fingerprint 是否足以恢复原始请求」的明确回答

**不足**。指纹只能证明「两次字节序列相同/不同」，不能恢复内容；在「快照丢失 + 仅存指纹」的场景下无法重放原始请求。因此本设计中指纹（若采纳）只用于审计对账，恢复职责完全由快照列承担。

### 8.4 推荐机制细目（迁移 0063 占位号，以实施时下一可用号为准）

```sql
-- ① 载荷快照：与 sem_request_id 同事务写入；重试只读。
ALTER TABLE delivery.task_run ADD COLUMN sem_prompt_body text;
-- ② 提交预算计数器（独立于 dispatch_attempts，见 §8.5）。
ALTER TABLE delivery.task_run ADD COLUMN sem_submit_attempts integer NOT NULL DEFAULT 0;
-- ③ 不变量入约束：有键必有快照。
ALTER TABLE delivery.task_run ADD CONSTRAINT chk_task_run_sem_snapshot
    CHECK (sem_request_id IS NULL OR sem_prompt_body IS NOT NULL);
-- ④（OPEN-4，推荐采纳）键全局唯一：与 SEM inbox 全局主键命名空间对齐的防御纵深。
CREATE UNIQUE INDEX uq_task_run_sem_request_id
    ON delivery.task_run (sem_request_id) WHERE sem_request_id IS NOT NULL;
-- ⑤ 释放义务部分索引随 Δ3 谓词重建（替换 0060 的 idx_task_run_sem_release_pending）。
DROP INDEX IF EXISTS delivery.idx_task_run_sem_release_pending;
CREATE INDEX idx_task_run_sem_release_pending ON delivery.task_run (project_id, id)
    WHERE sem_request_id IS NOT NULL AND sem_released_at IS NULL
      AND status IN ('cancelled','failed','timed_out','succeeded');
```

- 写点（唯一）：`sem_dispatch.rs:203-211` 的 UPDATE 扩展为 `SET sem_request_id=$2, sem_prompt_body=$3 WHERE id=$1 AND sem_request_id IS NULL`；prompt 构造（现 :214-219）上移进事务（title/description 本就在 A3 锁内读取，快照内容 = 锁定行值，无新增读）。
- 读点（唯一）：重试路径 `sem_request_id IS NOT NULL` 时 `sem_prompt_body` 直接作为 `prompt_body`；NULL + 键 NULL = 首提（构造并持久化）。快照存在即不再读 title/description 构造载荷（两列仍随 A3 读出，仅不再参与载荷）。
- 不变量陈述：**∀ Run：`sem_request_id IS NOT NULL ⇒ sem_prompt_body IS NOT NULL ∧ 恒定`**（约束 ③ + 全仓唯一写点保证；无任何 UPDATE 触碰该列）。
- Greenfield 附注（AGENTS 规则 1）：不做数据回填/兼容分支；开发库若存在「有键无快照」的在途行，实施时直接清理重建（无生产数据）。
- 口径修正随本机制落地：`pm_write/task.rs:282-283`「title/description 不属于执行契约」的注释改为「不属于 Task Revision 契约；Run 级提交契约以 `sem_prompt_body` 快照为准」（OPEN-5）。

### 8.5 为什么需要独立 `sem_submit_attempts`（替代方案已排除）

现有 `dispatch_attempts` 已被资格 deny 退避（A4）占用：依赖未满足、Product 门禁、claimability deny 每次都会 `+1`。若提交预算复用它，一个长期被依赖阻塞的 Task 会在**零次提交失败**的情况下烧完预算被误终态化；反之若只在提交失败时写 `dispatch_attempts`，deny 退避的指数基数语义被破坏。两计数器语义分立是可证明必要的最小 Schema 变更之一。

---

## 9. 取消语义矩阵（任务书问题 C 的九个时点）

| # | 时点 | 本地动作 | SEM 侧 | 收敛路径 | 双重所有权？ |
|---|---|---|---|---|---|
| 1 | submit 之前取消（P0，无键） | 现状 409（Run 仍可被 Model A/B 认领，属正常调度竞争） | 无 | 无（OPEN-1 产品问题） | 否 |
| 2 | submit 之前取消（P1 保留，Δ1 后） | `queued→cancelled`；键与快照保留 | 若远端已受理不可观测 → 同 #3 | 扫表释放 / not_found_on_sem | 否 |
| 3 | submit 正在进行时取消（网络在事务外） | 同 #2；退避记账对已取消 Run no-op | 提交可能成功 | 受理守卫照记 `executor_kind='sem'`（无 status 谓词）→ 扫表释放 | 否（§3.1 公理） |
| 4 | SEM 已接受、AI-PM 未落账时取消 | 同 #2 | 已持久化 | 同 #3（迟到受理落账 → 释放） | 否 |
| 5 | SEM 已接受且已落账（P2/P3） | 现状允许；`record_termination` + 扫表释放（pm-api 不内联 release） | 已受理 | 现状 A10/A12 | 否 |
| 6 | Run 已终态 | 409（终态不可变） | — | 已终态即无新义务；释放扫表继续兜底 | 否 |
| 7 | Task 离开 ready（非终态，如 blocked） | 不自动取消（可能回到 ready）；Parked 相位：停派发、保留键与快照、就绪后自动恢复同键提交；人工可经 Δ1 取消 | 视提交时序 | 同 #2-4 | 否 |
| 8 | Task 终态化 / Superseded（D4） | 同事务取消全部 queued Run（含 P1/P2）；终态 Run 不受影响 | 视提交时序 | 同 #3-5 | 否 |
| 9 | Project Archive | 现状 `cancel_queued_runs_tx` 已取消全部 queued（A21）；Δ3 后其释放义务被扫表履行（现状缺口：保留 Run 取消后无人释放——本设计闭合） | 视提交时序 | 同 #2-4 | 否 |
| 10（补充） | SEM release 失败 | 不影响已落终态；扫表逐 tick 重试（transient，无预算）；NotFound/released 记账收敛 | — | §4.5 | 否 |

**关键否定式声明**：任何路径都**不会**因为本地超时、tick 缺失或重试耗尽而推断「SEM 未受理」；`sem_released_at` 的每个写点都以 SEM 契约证据（快照态/404/release disposition）为前提（I3/I4）。重试耗尽终态化（`sem_submit_exhausted`）的 Run 若远端实际已受理——该情形在机制上不可能（受理成功即离开重试路径，见 §4.2 注）——即便因实现缺陷发生，Δ3 扫表仍会释放远端执行，不产生永久孤儿。

---

## 10. 确定性 PostgreSQL 测试计划（交付物 7）

载体：`crates/pm-application/tests/`（sqlx::test + 既有 Mock `SemExecutionPort` 模式，`tests/sem_dispatch.rs:30-75` 现成脚本化 port 可扩展）；遵守 AGENTS 规则 3（`127.0.0.1`）与规则 6（与 q10 系列无关，可入全量）。

| # | 用例 | 注入 | 断言 | 闭合 |
|---|---|---|---|---|
| T1 | 提交失败推进退避 | Mock port 恒 Transport；连跑 3 轮 dispatch_round | 每轮后 `sem_submit_attempts` 递增、`next_dispatch_at` 单调后移、`release_reason='sem_submit_failed'`；键与快照跨轮恒定 | F-017-1a |
| T2 | 预算耗尽终态化 | Transport ×N（N=预算）后第 N+1 轮 | Run `failed` + `termination_reason='sem_submit_exhausted'` + failure 行(infrastructure,true) + 审计 + RUN_FINISHED 事件；此后不再进 dispatch 候选 | F-017-1a/I7 |
| T3 | 永久类首遇即终态 | Rejected / Config / Fencing / IdempotencyConflict 各一例 | 各自 reason_code + failure category/retryable；`sem_submit_attempts` 不增长（未烧预算） | §7.2 |
| T4 | P1 取消 × 远端未受理 | 首提 Transport 失败 → REST cancel 200 → 扫表（port get_execution 返回 NotFound） | Run cancelled 且 `executor_kind IS NULL`；`sem_released_at` 落 + disposition=`not_found_on_sem` | F-017-1b/F-017-3 |
| T5 | P1 取消 × 迟到受理 | 脚本化 port：submit 挂起 → cancel 200 → 放行 submit 返回 Accepted → 跑受理落账 + 扫表 | cancelled Run 上 `executor_kind='sem'`（记录事实）→ `request_release` 被调用（断言 port 收到该 execution_id）→ `sem_released_at` 落 | F-017-3/I5 |
| T6 | 受理后取消（现状回归钉） | 首提 Accepted → REST cancel 200 → 扫表 | 现有行为快照：取消 + 释放闭环（防回归） | — |
| T7 | Task 终态化同事务清理 | ready Task + 保留 Run（键已持久化）→ update_task 置 cancelled | 同事务后 Run `cancelled`；Model A 领取该 Task 返回 `TaskNotReady`（不再是 `RunAlreadyClaimed` 误报） | F-017-2 |
| T8 | 快照跨编辑稳定 | 键持久化后（首提失败）`update_task` 改 title/description → 重试 | Mock port 收到的第二次 `prompt_body` == 首次（快照），≠ 实时重建值 | O-1/I8 |
| T9 | 快照不变量约束 | 直接 INSERT 有键无快照行 | 违反 `chk_task_run_sem_snapshot` 被拒；首提路径两列同事务落位 | D1 |
| T10 | 归档保留 Run 释放义务 | 含 P1 Run 的项目 close → 扫表 | Run cancelled（现状）+ Δ3 扫表履行释放/NotFound 记账（修前该义务无人履行） | §9-9 |
| T11 | 终态化 × 派发无死锁 | tokio 并发循环：dispatch_round ⇄ update_task 终态化（同 Task）N=50 轮 | 零 40P01；每轮恰一方对 Run 的意图成立（cancelled 或 submitted/rejected），无中间悬挂态 | §6.3/I9 |
| T12 | 取消幂等 | 并发双 REST cancel | 恰一 200，另一 409；终态唯一 | A12 现状 |

**反向验证纪律**（承继 DEV-TASK-016/017 惯例）：T1/T4/T7 在修复前运行必须红（证明断言真实命中缺陷），修复后绿；T5 在修前红于「取消被 409 拒绝」。

---

## 11. 最小实现切片与依赖（交付物 8）

| 切片 | 内容 | 迁移 | 依赖 | 验收 |
|---|---|---|---|---|
| **S1 载荷快照（P0）** | `sem_prompt_body` 列 + CHECK（+OPEN-4 唯一索引）；首提 UPDATE 扩展；重试读快照；`pm_write/task.rs:282-283` 口径注释修正 | 0063（占位号） | 无 | T8/T9；既有 6/6 sem_dispatch 测试绿 |
| **S2 重试预算（P0，F-017-1a）** | `sem_submit_attempts` 列；提交错误分类处置（§7.2）；退避记账事务；耗尽/永久终态化；env `AI_PM_SEM_SUBMIT_MAX_ATTEMPTS` | 同 0063（一并评审） | S1（快照先行，重试载荷才有稳定语义） | T1/T2/T3 |
| **S3 取消门禁与释放义务（P0，F-017-1b/3）** | `run_executor.rs:52-56` 谓词扩展；`release_terminal_round` 谓词扩展 + 部分索引重建（同 0063）；409 文案更新 | 同 0063 | 独立于 S2（可并行）；建议与 S2 同 Task 合并评审 | T4/T5/T6/T10/T12 |
| **S4 Task 终态化清理（P0，F-017-2）** | `update_task` + `apply_task_transition` 终态分支的锁序重排（P→R→T）与同事务 cancel_run；纵深小扫（可选，S5） | 无 | S3（取消路径与扫表兜底先就位） | T7/T11 |
| **S5 观测与加固（P2，可选）** | acceptance（Accepted/Duplicate）透传至审计/事件（修 A24）；terminal-task 保留 Run 周期小扫；release 扫表按 Run 退避；指纹审计列；Transport 细分/Retry-After 透传 | 视子项 | S1-S4 | 各子项单项测试 |

跨仓协调项：无（本设计不要求 SEM/Runner 任何变更；SEM 未来 409/保留窗口归 smark-sem 侧任务，OPEN-8）。

## 12. 是否拆分 IMPLEMENTATION Task 的建议（交付物 9）

**建议拆为两个 IMPLEMENTATION Task**（S5 单列或不做）：

- **Task α「SEM 提交面：载荷快照 + 重试预算」= S1+S2**（共享一个迁移文件，一次评审；验证面 = dispatch/重试路径，测试 T1-T3/T8/T9）。
- **Task β「SEM 取消面：取消语义 + 终态化清理」= S3+S4**（依赖 α 的迁移先行合入；验证面 = cancel/sweep/task 终态化路径，测试 T4-T7/T10-T12）。

拆分理由：① 两面的事务与锁域不同（提交事务 vs 取消/终态化事务），独立可验证；② 各自 diff 面 ≤4 个源文件 + 1 迁移 + 1 测试文件，符合小批审查惯例（PR#42 先例）；③ F-017-3 的确定性测试天然落在 β。**不建议**三或四个更细 Task（迁移文件拆分反而增加耦合协调成本）；**不建议**合成一个（review 面过大，且 β 依赖 α 落地后的语义基线）。

---

## 13. 现有机制复用清单（任务书「优先复用」对照）

| 需求 | 复用的现有机制 | 新增 |
|---|---|---|
| 退避 | `requeue_with_backoff` 的公式与 `next_dispatch_at` 列 | 仅换计数器与触发点（A4 deny 路径不动） |
| 耗尽可见性/恢复 | 现有终态 `failed` + `delivery.task_run_failure` + 审计 + `RUN_FINISHED` 事件 + `RunCompleted` outbox + 业务重试（新 Run，`port.rs:39-55`） | 零 |
| 取消 | `record_termination` 全套（合法边/凭据撤销/failure 行/事件）+ `lease::cancel_run` | 仅门禁谓词一行 |
| 释放补偿 | `release_terminal_round` 全套（get→release→记账幂等） | 仅候选谓词与索引谓词 |
| Task 终态化清理 | `lease::cancel_run` + transition guard + 归档同款收口语义 | 仅两处终态分支的锁序插入 |
| 载荷不可变 | 现有事务边界（键先于网络提交） | `sem_prompt_body` 列 + CHECK |

---

## 14. 显式边界（不在本设计范围）

- 执行中（claimed/running）SEM Run 的停止/超时治理（D5 域）；sync 阶段 `get_execution` 持久 404 的已受理 Run 处置（现状 warn 死循环，OPEN-7 记录）。
- P0（未预留 queued）Run 的 REST 取消（OPEN-1）。
- Runner/Harness 侧执行语义（I10：重放安全 ≠ 端到端 exactly-once）。
- SEM 服务端任何变更（含未来 409 / 保留窗口契约）。
- F-017-4 历史提交事项；未改动的 OPEN PR（#29/#36/#39/#40 等）。

## 15. 尚需人工裁决的产品政策问题（交付物 10）

| # | 问题 | 推荐 |
|---|---|---|
| OPEN-1 | P0 未预留 queued Run 维持 REST 取消 409（现状，可被 Model A/B 认领属调度竞争）是否放开 | 维持现状（认领优先于取消是合理调度语义）；如需放开另行小 Task |
| OPEN-2 | 提交预算默认值 8 次（约 9 分钟耗尽）与 `AI_PM_SEM_SUBMIT_MAX_ATTEMPTS` env 化 | 采纳默认 8 + env 可调 |
| OPEN-3 | 耗尽后是否自动创建重试 Run | 不自动（业务重试 = 新 Run 新身份的既有原则；人工或 D5 触发） |
| OPEN-4 | `sem_request_id` 部分唯一索引加固 | 加（防御纵深，写放大可忽略；与 SEM 全局键命名空间对齐） |
| OPEN-5 | 「title/description 不属执行契约」注释/文档口径随 S1 修正 | 采纳（Run 级提交契约以快照为准；Task Revision 契约不变） |
| OPEN-6 | Parked（blocked 等）保留 Run 的 UI 呈现（可取消提示） | 列入前端跟进项，不阻塞后端 |
| OPEN-7 | sync 阶段已受理 Run 遭 SEM 持久 404 的处置 | P2 记录（可按 `sem_released_at='not_found_on_sem'` 同款收敛 + 告警），单独小 Task |
| OPEN-8 | SEM 未来 409 / 保留窗口契约的跨仓确认 | 在 smark-sem 开跟踪 issue；本设计已做到「不依赖、只防御」 |

## 16. 任务验收标准对照

| 任务文件验收项 | 覆盖 |
|---|---|
| 当前 F-02 行为在执行时 HEAD 重验 | §1.2 A14/A15（claim.rs:349/368/449/468 实读，fence 完整、无清除路径） |
| 三发现全链路溯源 | §1.3 |
| DEV-TASK-020 结论纳入 | §1.3 O-1 行、§8 全节；含对 020 建议 (a) 的可行性修正 |
| 重试/退避与耗尽态显式 | §4.2、§7.2 |
| 确定性失败不无限重试 | §7.2 永久类首遇终态化 |
| 载荷跨重试/重启稳定 | §8（快照同事务 + CHECK + 唯一写点） |
| 前提/进行中/受理后/终态后取消语义 | §4.3、§9 |
| 终态化清理事务安全、不悬挂保留 Run | §6.3、§4.4、Δ4 |
| 迟到受理与释放补偿 | §4.3、§4.5、I5 |
| 锁序/竞态/幂等 | §5、§6 |
| 确定性 PG 测试覆盖关键交错 | §10（T1-T12，含反向验证纪律） |
| 无生产代码/测试/Schema/协议/运行态改动 | 本文纯文档；迁移 SQL 仅为设计提案文本 |

## 17. Planner 交接建议（bounded）

1. 按 §12 拆分 Task α（S1+S2）→ Task β（S3+S4）两个 IMPLEMENTATION Task，α 先行；两者迁移共用 0063（占位号）一次评审。
2. 派发前请人类负责人裁决 §15 OPEN-1..8（全部有推荐项；未裁决项不阻塞 α 的 S1 部分以外——OPEN-4 唯一索引与 OPEN-2 预算默认值需先定，因其进入迁移/配置常量）。
3. 实施纪律：反向验证（§10）；每切片保留既有测试全绿证据；Q10 系列不相干但全量仍按 AGENTS 规则 6 排除跑。
4. 本设计全部行号锚点基于 cfb75f64；若实施时 master 前移，须按 DEV-TASK-019 任务书惯例重新核对锚点。
