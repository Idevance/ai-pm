# DEV-TASK-020 — AI-PM ↔ SEM 幂等语义跨仓核查（DISCOVERY）

- 观察时间：2026-12-07
- 任务：`docs/dev/tasks/DEV-TASK-020-ai-pm-sem-idempotency-discovery.md`（planning 分支 @a1d1fae2）
- 类型：跨仓只读 DISCOVERY；无源代码/测试/Schema/协议/迁移改动；无 PR 创建
- 方法：双仓默认分支源码逐行核查 + 现有测试实跑 + 对暂存 PostgreSQL 逐字复现服务端 handler SQL（handler 语句原样回放，非推断）

## 0. 执行基线（任务验收项 1）

| 仓库 | 默认分支 | 执行开始时 SHA | 核验方式 |
|---|---|---|---|
| luqizheng/ai-pm | master | `cfb75f644133ad30f137cf4ea00bd1893d0e25b1`（PR #42 合并点，与任务 baseline 一致） | `git fetch github` + `git rev-parse` |
| luqizheng/smark-sem | main | `4c4bce7038d1d67b49fdea13e74bf94ce85810a9` | `git ls-remote origin refs/heads/main`（远端=本地一致，工作区干净） |

本报告所有行号以上述 SHA 为准。任务文档、DEV-TASK-019 设计任务文档位于 planning 分支 `planning/dev-task-019-020-sem-followups` @a1d1fae2（其 base 即 cfb75f64）。

## 1. 结论（兼容性裁决）

## **SAFE_WITH_CONSTRAINTS**

- **重放安全（replay safety）：SAFE（已证明）。** 同一 request_id 重试在任何时序下都不会产生第二次执行、不会产生错误、不会产生冲突热循环：SEM 端 `inbox` 主键去重 + `execution` 主键存在性门保证 exactly-once 执行行创建；重复与并发重复一律收敛为 202。
- **载荷稳定性（payload stability）：当前**不满足**，须靠约束保证。** AI-PM 每次重试都从 `delivery.task` 的**实时** title/description 重建 prompt（§3.2），SEM 端**不比对载荷**、静默忽略差异（§4.2）。若首提已受理而 Task title/description 在重试窗口被编辑（UI 允许，§6.1），实际执行的将是**旧载荷**且无任何告警——时序决定新旧载荷谁生效，AI-PM 侧不可观测。
- **关键反直觉发现：文档声称的 `409 IdempotencyConflict` 在当前服务端**从未实现**。** 同 key 异载荷 = 202 Duplicate（忽略 payload）；异 key 同 execution = 202 Accepted（忽略 payload）。AI-PM 侧的 `SemPortError::IdempotencyConflict` 处理分支当前是**不可达死代码**。一旦未来 SEM 按文档补齐 409 语义，O-1 预言的「同键+异载荷永久冲突热循环」将**真实成立**（AI-PM 会以同键+新载荷每 60ms 重试一次并永久 409）。
- 附带确认：提交失败重试路径无退避、无次数上限（60ms tick 热循环）＝已知 F-017-1，本报告在 §5.3 以当前 HEAD 行号复认。

### 分维度裁决表

| 维度 | 裁决 | 依据章节 |
|---|---|---|
| 同 key + 同载荷（顺序重试） | SAFE（测试+代码双证） | §4.1, §7 |
| 同 key + 同载荷（并发重复） | SAFE（PG 原子 ON CONFLICT） | §4.4 |
| 首提受理后响应丢失 → 同键重试 | SAFE（Duplicate 202，状态一致） | §4.3 |
| 同 key + 异载荷 | **行为已证明=202 Duplicate 静默忽略；语义 UNSAFE（旧载荷被执行、无告警）** | §4.2, §6 |
| 异 key + 同 execution | 202 Accepted，无 409（文档契约未实现） | §4.2 |
| 保留/过期/过期后重放 | 保留期=永久（无 TTL 无清理）；不存在过期窗口 → 过期重放 N/A | §4.5 |
| key 作用域 | SEM 端全局主键，无任何维度 scoping；唯一门槛=请求签名 | §4.6 |
| Task title/description 编辑影响 | **现实可达的静默分歧窗口** | §6 |

## 2. request_id 全链追踪（任务验收项 2、3）

### 2.1 AI-PM 侧生成与持久化

`luqizheng/ai-pm @ cfb75f64`：

| 步骤 | 位置 | 内容 |
|---|---|---|
| ① 锁定与复核 | `crates/pm-application/src/run_dispatch/sem_dispatch.rs:80-115` | Project 行锁 → Run 行 `FOR UPDATE OF r SKIP LOCKED` 复核 queued/未认领 → 读 `(sem_request_id, dispatch_attempts)` |
| ② Task 锁定 | `sem_dispatch.rs:118-133` | `SELECT status, retry_exhausted, task_type, title, description ... FOR UPDATE`——**title/description 在此读取（锁定行实时值）** |
| ③ 门禁 | `sem_dispatch.rs:136-198` | 依赖/Product/claimability；deny → `requeue_with_backoff`（唯一会推进 `next_dispatch_at`/`dispatch_attempts` 的路径，`crates/pm-application/src/run_dispatch/lease.rs:110-131`） |
| ④ **幂等键持久化** | `sem_dispatch.rs:200-212` | 首提 `Uuid::new_v4()` 写入 `delivery.task_run.sem_request_id`（`UPDATE ... WHERE id=$1 AND sem_request_id IS NULL`，行锁下无重复生成窗口），**事务提交先于网络调用** |
| ⑤ prompt 现建 | `sem_dispatch.rs:214-219` | `format!("# {title}\n")` + description——**每次派发尝试重建** |
| ⑥ 请求构造 | `sem_dispatch.rs:222-232` | `execution_id = run_id`（task_run 主键，`migrations/0060_sem_dispatch.sql:4`）、`request_id = sem_request_id`、`correlation_id = task_id`、content type=`text/plain; charset=utf-8`（`sem_dispatch.rs:24`） |
| ⑦ 提交 | `sem_dispatch.rs:233-245` | 事务外网络调用；**任何**错误变体→warn→`return false`→下一 tick 同键重试 |
| ⑧ 受理落账 | `sem_dispatch.rs:247-292` | `UPDATE ... SET executor_kind='sem' WHERE ... AND sem_request_id=$3 AND executor_kind IS NULL`——以持久化键绑定受理 |

持久化列：`migrations/0060_sem_dispatch.sql:15` `ALTER TABLE delivery.task_run ADD COLUMN sem_request_id uuid;`（无唯一约束，单行单键由生成守卫保证）。`execution_id = delivery.task_run.id`（同文件 4-6 行、注释与 `sem_execution.rs:20-21` 一致）。

### 2.2 HTTP/API 契约层（SDK）

`luqizheng/smark-sem @ 4c4bce7`，`sdks/rust/crates/cognivance-sem-sdk/src/`：

- `client.rs:21-26`：`request_id` 由调用方提供，**SDK 从不代生成、从不重试**（"a retry by AI-PM must preserve the exact request identity and semantic body"）。
- `client.rs:272,281`（POST 公共管线）：HTTP 头 `Idempotency-Key = envelope.request_id`；`headers.rs:10,20-31` 本地强制头/信封一致。
- `client.rs:506-511,359`：超时/响应体中断 → `SemSdkError::OutcomeUnknown`（歧义结果显式分类，不猜测）。
- `client.rs:421-446`：认证后错误分类——409 且 code≠`BINDING_ALREADY_ESTABLISHED` → `IdempotencyConflict`；404→`NotFound`；400/422→`Validation`；412→`FencingConflict`；429→`RateLimited`；5xx→`TransientService`。

### 2.3 AI-PM Adapter 映射

`crates/pm-infrastructure/src/sem_sdk_adapter.rs @ cfb75f64`：

- `:112-123 map_sdk_error`：`IdempotencyConflict→SemPortError::IdempotencyConflict`（:117）；`Validation/Authentication→Rejected`（:118-119）；`NotFound→NotFound`；`FencingConflict→Fencing`；**其余全部→Transport**（:121，含 `OutcomeUnknown`/`TransientService`/`RateLimited`/`UnverifiedPreAuthentication`）。
- `:149-165`：port 请求→SDK `SubmitExecutionRequest`；`request_id` 原样透传（:150），`message_id` 每次尝试新 UUID（:151，非幂等键）。
- `:171-174`：受理回执只取 `execution_id`+`accepted_at`——**`acceptance`（Accepted/Duplicate）字段被丢弃**，AI-PM 无法感知「这是重放」。

### 2.4 SEM 服务端存储

`luqizheng/smark-sem @ 4c4bce7`：

- `crates/sem-infrastructure/src/execution_api.rs:93`：从 `Idempotency-Key` 头取 request_id（签名中间件内）。
- `execution_api.rs:180-191`：`INSERT INTO inbox (request_id, message_id, execution_id) VALUES ($1,$2,$3) ON CONFLICT (request_id) DO NOTHING RETURNING true`。
- `execution_api.rs:192-219`：新请求路径——`SELECT 1 FROM execution WHERE execution_id=$1`（:193-198）；不存在才 `INSERT INTO execution (...)`（:200-217，含 prompt/requirements/correlation_id）；存在则**跳过写入**但仍回 `Acceptance::Accepted`（:219）。
- `execution_api.rs:220-221`：inbox 冲突 → `Acceptance::Duplicate`——**任何 payload 比对均不存在**。
- `execution_api.rs:225-235`：一律 202 + 回显**当前请求**的 `message_id/request_id` + 新 `accepted_at`（非字节级重放；SDK 侧关联校验只查 request_id 回显，`headers.rs:43-58`，通过）。
- DDL：`migrations/0001_sem_inbox.sql:6-11`（`inbox`，PK=`request_id`）、`:15-29`（`execution`，PK=`execution_id`，持久存 `prompt_body` 等载荷）、`:32-38`（`release_log`）。

### 2.5 key 作用域（任务验收项 4）

`inbox.request_id` 是**裸全局主键**（`0001_sem_inbox.sql:6-11`）：无 Platform 身份、项目、端点、execution 任何 scoping 列；唯一门槛是 D-04 请求签名验证（`execution_api.rs:89-92`，fail-closed）。即：任何持有有效签名密钥的请求方共享同一 request_id 命名空间。AI-PM 把它当作 execution 级（Run 行级）使用，是 AI-PM 侧自律约定，SEM 端不强制。当前单 Platform 消费方前提下无现实冲突面。

## 3. 证据矩阵（任务验收项 4、5、6）

### 4.1 同 request_id + 同 payload

- **顺序重试**：首提 202 `Accepted`（inbox+execution 各一行）；重试 202 `Duplicate`（inbox 冲突，execution 不动）。
  - 实现：`execution_api.rs:180-223`。
  - 测试：`crates/sem-infrastructure/tests/execution_api.rs:81-101 submit_is_idempotent_per_request_id`（同键重提断言 `Acceptance::Duplicate`）。
  - 实跑证据（§7）：5/5 绿。
- **AI-PM 侧同键重试**：`crates/pm-application/tests/sem_dispatch.rs:208-251 dispatch_round_reuses_request_id_after_submit_failure`（首提失败→重试复用同一 request_id，断言 :249-251）。实跑 6/6 绿（§7）。

### 4.2 同 request_id + 不同 payload / 不同 request_id + 同 execution（**核心发现**）

实现（`execution_api.rs:192-222`）：**两条路径都没有任何载荷比对**——

1. inbox 插入成功（新键）→ `exists` 门通过才插 execution；`exists` 为真时**静默跳过**执行行写入，仍回 `Accepted`。
2. inbox 冲突（同键）→ `Duplicate`，请求体从未被执行行内容比对或校验。

即：服务端既不实现文档声明的「同 key 撞不同 body → 409」（§4.7），也不实现任何 fingerprint。

**SQL 逐字复现证据**（2026-12-07，暂存 postgres:16 容器 @127.0.0.1:16533，DDL 取自 `0001_sem_inbox.sql` 原文、语句取自 `execution_api.rs:181-217` 原文；容器已删除）：

| 尝试 | 键/载荷 | inbox INSERT RETURNING | execution 状态 |
|---|---|---|---|
| ① K1+E1+prompt=`ORIGINAL` | 新键新执行 | `t`（1 行）| 插入，prompt=ORIGINAL |
| ② K1+E1+prompt=`EDITED`（**同键异载荷**）| `DO NOTHING` → 0 行（Duplicate 路径）| `exists_gate=1` 跳过写入；**prompt 仍 =ORIGINAL** |
| ③ K2+E1+prompt=`EDITED`（**异键同执行**）| `t`（1 行，新请求路径）| `exists_gate=1` 跳过写入；无错误；**prompt 仍 =ORIGINAL**；inbox 共 2 行 |

对应服务端行为：②=202 Duplicate、③=202 Accepted——**均不产生 409，且新载荷被无声丢弃**。

### 4.3 SEM 已受理但响应丢失后重试（歧义失败）

- SEM 已提交事务但响应未达：AI-PM 下一 tick（60ms）同键重提 → inbox 冲突 → 202 Duplicate → AI-PM 正常落账 `executor_kind='sem'`（`sem_dispatch.rs:247-292`）→ 流程收敛，无第二次执行。
- SEM 未收到（发送前失败/连接失败）：SDK `Transport`（`client.rs:512-516`）；重提走新请求路径 → `Accepted`。
- SEM 收到但事务未及提交（超时类 `OutcomeUnknown`，`client.rs:509-511`）：重提时 inbox 无行 → 新请求路径 → `Accepted`（原请求 nowhere 落账）。
- 三种歧义时序全部收敛：**同一键下不存在「受理了但重试报错」或「双重受理」路径**。响应为新生成回执而非字节重放，但 `X-SEM-Request-Id` 回显强制（`headers.rs:43-58`）+ 服务端签名覆盖（`execution_api.rs:108-115`），SDK 校验必过。

### 4.4 并发重复提交

- **同键并发**：`INSERT ... ON CONFLICT (request_id) DO NOTHING` 单语句原子（PG 唯一索引串行化）：恰一方 `Accepted`（且其事务内完成 execution 插入），另一方等待后得 0 行 → `Duplicate`；双方都 202。无双重执行。
- **异键同 execution 并发**（当前 AI-PM 不可达：一键/Run）：两事务都可插入各自 inbox 行并通过 `exists` 门（普通 SELECT 无锁），随后 execution 主键冲突使**后提交方**得到 unique_violation → `SemApiError::storage` → 500 `SEM_STORAGE_FAILED`（Transient，`execution_api.rs:494-506`）→ AI-PM 映射 Transport → 同键重试 → 下一轮 `Duplicate` 202 收敛。终态一致（execution 恰一行），副作用是 inbox 中同一 execution 可残留多行（无消费影响）。**无测试覆盖此场景**（静态推演，标注：IMPLEMENTATION-DERIVED，未测试）。
- AI-PM 内部并发：同一 Run 的并发派发被 `FOR UPDATE OF r SKIP LOCKED` 复核（`sem_dispatch.rs:105`）+ 受理落账守卫（:250-253）排除。

### 4.5 保留期限与过期行为（任务验收项：须证明或明确标注 unknown）

- **保留=永久**：`inbox`/`execution`/`release_log` 均无 TTL 列参与清理（`inbox.accepted_at` 仅记录）；全仓 grep 无任何 `DELETE FROM inbox/execution` 或清理作业（crates/apps/tests 全查，2026-12-07 @4c4bce7）；`apps/sem-server/src/cli.rs` 无 purge/cleanup 命令（仅帮助文本 :519 提及 DELETE 属角色矩阵说明）。
- **过期窗口：不存在** → 「保留窗口过期后重放」当前 N/A（重放永远走 §4.1/§4.2 路径，行为不随时间变化）。
- 标注：**未知的仅是未来**——若 SEM 引入保留窗口（DEV-TASK-019 域），本节行为将改变；当前默认分支上保留语义已证明为永久。

### 4.6 请求校验失败 / 服务端失败 / 超时（提交错误面）

| 错误 | SEM 行为 | SDK 分类 | AI-PM Adapter | AI-PM 处置 |
|---|---|---|---|---|
| 签名失败 | 401 无协议证据（`execution_api.rs:89-92`）| `UnverifiedPreAuthentication` | Transport | warn，同键下轮重试（会持续失败） |
| 体 >4MiB | 413（`execution_api.rs:33,78-81`）| `UnverifiedPreAuthentication` | Transport | 同上（确定性失败无退避） |
| 信封/类型非法 | 400 `PAYLOAD_INVALID`（:169-176,457-464）| `Validation` | Rejected | warn，同键下轮重试（会持续失败） |
| 存储故障 | 500 `SEM_STORAGE_FAILED`（:494-497）| `TransientService` | Transport | warn，同键下轮重试 |
| 超时/断连 | — | `OutcomeUnknown`/`Transport` | Transport | warn，同键下轮重试 |
| 409 | **submit 路径永不产生**（§4.2）| `IdempotencyConflict` | IdempotencyConflict | warn，同键下轮重试（**当前不可达**） |

AI-PM 对所有变体一视同仁（`sem_dispatch.rs:233-245`）：warn→下一 tick 同键重试。**无错误分类驱动的差异化重试策略**。

### 4.7 四方契约对照（任务验收项 8：文档/SDK/实现/测试 mismatch）

| 层 | 声明/行为 | 来源 |
|---|---|---|
| 文档（集成指南）| 「同一逻辑重试必须原样复用 request_id/message_id 与语义 body（**改 body 换 key = 409 IdempotencyConflict**）」；错误表「`IdempotencyConflict`｜签名的 409(非 fencing)｜key 撞了不同 body」| `docs/integration/sem-sdks-integration-guide.md:108,118`（smark-sem @4c4bce7）|
| SDK 错误注释 | 「Signed 409 idempotency conflict: **same key reused with different body**」| `cognivance-sem-sdk/src/error.rs:49-51` |
| SDK 客户端行为 | 409 且非 `BINDING_ALREADY_ESTABLISHED` → `IdempotencyConflict` | `client.rs:424-439` |
| **服务端实现** | **永不发 409**（submit 路径无任何 conflict 出口；同键异载荷/异键同执行均 202 忽略载荷）| `execution_api.rs:179-235` |
| 测试 | 仅覆盖同键同载荷（Accepted→Duplicate）；异载荷/异键/并发零覆盖 | `tests/execution_api.rs:81-101` |

**失配结论：文档与 SDK 注释描述的是未实现的契约**（或面向未来实现的预留）。下游（AI-PM）依据该文档假设了「换键=冲突」与「payload 漂移会被拒绝」：
- ai-pm `sem_dispatch.rs:7-8`「换键 = SEM 幂等冲突」、`sem_execution.rs:22-23`「否则 SEM 报幂等冲突」、`sem_execution.rs:112-114` `IdempotencyConflict` 变体——在当前服务端**全部不可达**。

## 5. AI-PM 重试调度（任务验收项 5）

### 5.1 触发节奏

- worker 派发循环：`apps/ai-pm-worker/src/main.rs:209-251`，每 tick 依次 `dispatch_round`→`sync_round`→`release_terminal_round`；tick 间隔 `POLL_INTERVAL_MS = 60ms`（`main.rs:29,303`）。
- 候选条件含 `next_dispatch_at <= now()`（`sem_dispatch.rs:48`）；新 Run `next_dispatch_at DEFAULT now() NOT NULL`（`migrations/0001_baseline.sql:1917`）。

### 5.2 成功路径状态推进

受理 202 → `executor_kind='sem'`（`sem_dispatch.rs:250-260`）；后续由 `sync_round` 按 SEM 状态机推进（:307-319，当前服务端仅产出 `accepted`/`release_requested` 两态 → 均映射 NoOp——默认分支 SEM 服务端为最小状态机，无 Runner 绑定/WSS 派发，见 §8 局限）。

### 5.3 失败路径（提交失败）

- **不更新** `next_dispatch_at`、**不递增** `dispatch_attempts`（`sem_dispatch.rs:235-244` 无任何落库）→ Run 仍满足候选条件 → **下一 tick（60ms）立即重试，同键，无上限**。
- 退避与次数推进只存在于门禁 deny 路径（`lease.rs:110-131 requeue_with_backoff`，调用点 `sem_dispatch.rs:137,157,183`）。
- SDK 单请求总超时 10s（`sem_sdk_adapter.rs:73,104`）→ SEM 宕机时实际节拍 ≈ 每 tick 一次、每次至多 10s 的持续重试风暴。
- 此即 DEV-TASK-017 F-017-1「unbounded hot retry loop」，在 cfb75f64 复认成立。
- 业务级重试（Run 失败后重跑）是**新 Run 行**（`run_dispatch/port.rs:39-55`，按 `attempt_no` 新建，携带新 `run_id`=新 `execution_id`）→ 与幂等键无关，属于新执行身份，不与本报告语义交互。

## 6. Task title/description 编辑 × 重试窗口（O-1，任务验收项 7）

### 6.1 编辑可达性（前提核实）

- UI PATCH 允许对 `ready` 任务直改 title/description：`crates/pm-application/src/pm_write/task.rs:265-277`（`SET title=$2, description=$3, ..., revision=revision+1`）；状态迁移校验只管 status 字段（:240-262），title/description「其余字段照常直写」（:238-239 注释）。
- 且该路径明文认定 title/description **不属于执行契约**（:293-294「title/description/knowledge_refs 不属于执行契约」，不触发新 Revision）——而 SEM prompt 恰由这两字段构成。Run 行虽钉住 `task_revision_id`（`port.rs:39-55`），**派发 prompt 不取 Revision 快照，取任务行实时值**。

### 6.2 分歧时序（sequence）

```mermaid
sequenceDiagram
    participant W as ai-pm-worker(60ms tick)
    participant DB as ai-pm PG
    participant SEM as sem-server(inbox/execution)
    participant UI as UI PATCH(task edit)

    W->>DB: ① tx: 锁行/门禁/持久化 sem_request_id=K + 按 title/desc 构造 prompt P1; commit
    W->>SEM: ② submit(execution_id=R, K, P1) —— 假设超时(OutcomeUnknown)
    Note over SEM: 情形 A: ② 已落账(inbox K, execution R= P1)<br/>情形 B: ② 未落账
    UI->>DB: ③ PATCH task: title/desc 改写 → P2 ≠ P1（ready 态允许，revision+1）
    W->>DB: ④ 下一 tick: 锁行复核 + 按**实时** title/desc 构造 P2, 复用 K
    W->>SEM: ⑤ submit(R, K, P2)
    alt 情形 A（②已受理）
        SEM-->>W: 202 Duplicate（P2 被忽略，execution 仍=P1）
        Note over W,SEM: Runner 最终执行 P1（旧内容）；AI-PM 无任何差异信号（adapter 丢弃 acceptance 字段）
    else 情形 B（②未达）
        SEM-->>W: 202 Accepted（P2 落账）
        Note over W,SEM: Runner 执行 P2（新内容）
    end
```

### 6.3 裁决

- **O-1 原预测（同键+异载荷 → 永久幂等冲突热循环）在当前默认分支上不成立**：服务端无 409 出口，重试一轮即 202 收敛（§4.2）。
- **O-1 的风险实质以改造形态成立**：编辑发生在「首提失败后、重试前」窗口时，**新旧载荷谁生效取决于首提是否已到达 SEM**——该事实对 AI-PM 不可观测（`OutcomeUnknown` 定义如此），且分歧发生时无错误、无日志、无告警（Duplicate 被当正常受理）。后果=Runner 执行与 Task 当前内容脱节的 prompt，属**静默数据正确性风险**（交付内容旧/新不可预期），而非可用性风险。
- **前瞻**：若 SEM 按文档（`sem-sdks-integration-guide.md:108,118`）补齐 409 语义，AI-PM 现行「同键+实时重建载荷」重试将使**每次**编辑后重试永久 409 → O-1 预测的热循环**原样成立**（叠加 §5.3 无退避=每 60ms 一次 409 风暴）。因此载荷快照约束不能等 SEM 侧变更，须在 AI-PM 侧先行关闭。

## 7. 测试证据（实跑，2026-12-07）

| 仓库 @ SHA | 命令 | 环境 | 结果 |
|---|---|---|---|
| ai-pm @ cfb75f64 | `cargo test -p pm-application --test sem_dispatch` | `DATABASE_URL=postgres://aipm:aipm@127.0.0.1:16433/aipm`（AGENTS.md 规则 3 口径）；跑后无 `_sqlx_test_%` 泄漏 | **6 passed; 0 failed**（0.46s）——含 `dispatch_round_reuses_request_id_after_submit_failure`、`dispatch_round_submits_eligible_run_and_marks_sem`、Model A/B 提交中 claim fence、取消+释放 sweep |
| smark-sem @ 4c4bce7 | `cargo test -p sem-infrastructure --test execution_api` | 一次性 postgres:16 容器（127.0.0.1:16533，干净 template1，指定 `DATABASE_URL`；15432 专用实例未运行）；容器跑后即删 | **5 passed; 0 failed**（1.43s）——含 `submit_is_idempotent_per_request_id` |

测试覆盖缺口（=「已证明但无回归钉住」清单）：同键异载荷、异键同执行、并发重复、受理后响应丢失重放（Duplicate 分支的服务端测试）、载荷快照语义——两侧均零覆盖。

## 8. 已入默认分支 vs OPEN/Draft PR（任务验收项 6）

### ai-pm（github master=cfb75f64，含 PR#42 已合并的 F-02 fence——本报告审计对象即合并后行为）

OPEN 15 个（#21–#40，仅 #39 非 Draft）：逐一 diff 文件面核查，**无任何 OPEN PR 触及** `sem_dispatch.rs`/`sem_sdk_adapter.rs`/`sem_execution.rs`/`0060` 迁移。唯一触碰 `run_dispatch/` 的是 #25（PDO-03C，Draft）：`claim.rs` 两处 hunks 仅追加 `AND d.status = 'active'` 依赖门条件（@@ -351/-371），与 `sem_request_id` fence 语义无关。

### smark-sem（main=4c4bce7）

OPEN 9 个（#9,#20,#22–#26,#28,#33，**全部 Draft**）：
- **#24（Runner Data Channel V1）**：触及 `execution_api.rs` 但仅在 `request_release` 数据通道接线（@@ -389 邻域）；其新增 `identity/data_api.rs` 为 Runner 观察通道实现了 **payload-hash 比对**（同→Duplicate / **异→Conflict**）——即 Runner 通道已按文档契约实现，**Platform submit 通道没有**（对照证据，Draft 未合入）。另动 `sem-protocol/src/lib.rs` 增数据通道消息类型，不动 Platform submit 契约。
- **#28（RDC R2 hardening）**：`execution_api.rs` 改动同样仅在 `request_release` 投递栅栏（R2-03）；其余为 identity 轮换加固。
- 结论：**两仓当前均无 OPEN PR 改变 Platform submit 幂等语义**；本报告全部裁决只针对默认分支已合并行为，Draft 内容（含 #24 的 hash 比对先例）仅作对照引用。

## 9. O-1 最终裁决（任务验收项 8）

- **裁决：RESOLVED —— 原预测的冲突热循环不成立（当前服务端）；静默载荷分歧成立且现实可达；前瞻热循环条件性成立。**
- 证据：§4.2（服务端无 409 + SQL 复现）、§6（编辑可达性 + 分歧时序）、§4.7（文档契约未实现 → 一旦实现预测即成立）。
- 对 DEV-TASK-017 报告（@2056f8df :185）的修正：O-1 风险定性由「可能永久幂等冲突热循环」修正为「静默载荷分歧（当前）+ 条件性 409 热循环（若文档契约落地）」。处置建议不变：作为 019 设计输入，非 ai-pm 单侧缺陷。

## 10. DEV-TASK-019 交接契约（bounded recommendation，仅设计输入，无实现授权）

1. **载荷快照约束（P0，对应本报告核心风险）**：prompt 必须在 `sem_request_id` 持久化的**同一事务**内定格，重试一律复用快照。落点候选（由 019 权衡，本报告不裁决）：(a) 派发 prompt 改取 Run 已钉住的 `task_revision_id` 对应内容（现有列，`port.rs:39-55`）；(b) 新增 prompt 快照列（需 migration 论证）。无论哪种，须同步修正 `pm_write/task.rs:293-294`「title/description 不属执行契约」的认定与派发事实之间的矛盾（或显式接受该矛盾并文档化）。
2. **重试预算与退避（P0，F-017-1）**：提交失败路径须推进 `dispatch_attempts` 并写 `next_dispatch_at` 指数退避；耗尽后进可见暂停态。不得依赖 SEM 侧限流（429 未在实现中出现于 submit 路径）。
3. **不得依赖 `IdempotencyConflict`**：当前服务端永不产生 409；任何「SEM 会拒绝 payload 漂移」的设计前提为假。反向须守住 019 已列不变量：远端受理不确定时**禁止换键/清键**（当前服务端对异键同执行也回 202 Accepted，换键虽不会双执行（`exists` 门）但破坏受理台账唯一性，且在任何未来严格实现下都会触发冲突）。
4. **可观测性（P2）**：adapter 丢弃了 `acceptance`（Accepted/Duplicate）字段（`sem_sdk_adapter.rs:171-174`）——建议透传至 port/审计，使重放可见（分歧检测的最低成本抓手）。
5. **取消/受理竞态（衔接 F-017-2/3）**：受理落账守卫（`sem_dispatch.rs:250-253`）不检查 status——取消后的迟到受理会把 `executor_kind` 置 `sem`，依赖 `release_terminal_round`（:564-636）补偿释放；019 的取消语义设计须以该守卫现状为基线。
6. **保留窗口**：SEM 侧当前永久保留（§4.5）；019 若设计「保留窗口 liveness」，须先与 smark-sem 侧确认该窗口为**未来契约**（文档缺位），不得按已存在行为设计。

## 11. 局限与 UNPROVEN 项

| 项 | 状态 | 说明 |
|---|---|---|
| smark-sem 执行 API 在 15432 专用实例上的行为 | 未验证（等价性由代码保证） | 该实例未运行；实跑用一次性干净 postgres:16（§7），DDL/语句逐字同源 |
| 异键同执行并发 unique_violation→500 路径 | IMPLEMENTATION-DERIVED（静态推演，无测试） | §4.4；AI-PM 当前不可达 |
| SEM Runner 绑定/WSS 派发后的执行语义 | 超出本任务范围 | 默认分支服务端状态机仅 `accepted`→`release_requested`（`parse_state`，`execution_api.rs:287-293`）；`classify_sem_state`（ai-pm `sem_dispatch.rs:307-319`）所处理的 bound/running 等态在服务端无写入方 |
| 未来保留窗口/409 契约落地 | UNPROVEN | 文档已声明、实现缺位；落地即触发 §6.3 前瞻分支 |
| 协议草案类文档（`sem-sdk-and-consumer-integration-contract-draft.md` 等） | 未作行为依据 | 遵任务禁令：仅以实现+测试+SDK 注释为证据 |

## 12. 执行残留声明

- ai-pm：仅新增本报告+README 索引（`discovery/dev-task-020-sem-idempotency` 分支，基于 cfb75f64）；工作区干净；无源代码/测试/Schema/协议/迁移改动；未创建/更新/合并/关闭任何 PR。
- smark-sem：零改动（工作区干净 @4c4bce7）；临时测试容器与复现库均已删除；无运行态变更。
