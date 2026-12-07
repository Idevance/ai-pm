# DEV-TASK-019-R1 — SEM Late-Acceptance Release Linearization Design

- 日期：2026-12-07
- 类型：DESIGN（无生产源码 / 测试 / Schema / Migration / API / MCP / Runner 改动）
- 性质：DEV-TASK-019 设计修订（独立复审结论 `REVISE_REQUIRED`）
- 仓库：luqizheng/ai-pm（设计分支 `design/dev-task-019-sem-reservation-liveness`，追加 R1 commit）
- 前置：DEV-TASK-019 设计报告 @a498d0ae；DEV-TASK-020 发现（幂等语义）；DEV-TASK-016/017/018（F-02 fence）
- 授权范围：只读调查 + 设计修订。**本任务不授权任何代码实现。**

## 执行基线（任务书 §2 核实结果）

| 项 | 值 | 核实方式 |
|---|---|---|
| ai-pm github/master | `cfb75f644133ad30f137cf4ea00bd1893d0e25b1` | `git fetch github master` + `rev-parse`（2026-12-07 实时） |
| smark-sem origin/main | `4c4bce7038d1d67b49fdea13e74bf94ce85810a9` | `git fetch origin main` + `rev-parse`（2026-12-07 实时） |
| DEV-TASK-019 原设计 | `design/dev-task-019-sem-reservation-liveness` @ `a498d0ae`（已推 github，无 PR） | 分支列表 + `git cat-file` |
| ai-pm 工作区 | 主工作树在 `feat/pdo-03c-conversation-secret-gate`（M AGENTS.md + .workbuddy 未跟踪文件，与本任务无关，未触碰） | `git status` |
| smark-sem 工作区 | `main` 干净 | `git status --porcelain` 空 |
| 相关 PR | PR#42/#43 已 MERGED；019 设计分支未开 PR；无其他 SEM 相关在途 PR | `gh pr list --state all` |

**基线漂移判定：无漂移**——ai-pm master 与 smark-sem main 均与 019 原设计执行基线完全一致，原报告 §1.2 锚点表（A1–A28）继续有效，本修订直接引用并只对新增/修订锚点给出行号。独立复审的 REVISE_REQUIRED 结论以任务书 §3 为准（复审文档未提交到任何分支；其竞态场景在本修订 §1 中以代码证据复现）。

---

## 0. 报告头

- **Verdict：`DESIGN_COMPLETE_WITH_OPEN_DECISIONS`**
- ai-pm 基线：`cfb75f64`；smark-sem 基线：`4c4bce7`
- 设计分支：`design/dev-task-019-sem-reservation-liveness`（R1 commit 见报告交付时 SHA）
- 文件变更：本 R1 报告（新增）+ `docs/dev/design/README.md`（索引追加）+ 019 任务文件状态行（追加）
- 是否存在源码变更：**No**（迁移 SQL 仅为设计提案文本）
- 是否创建 PR：**No**

核心修订结论一览：

1. **NotFound 从「终局证据」降级为「非终局观察」**。原设计 Δ3 及现状代码共三处把 `get_execution`/`request_release` 的 404 当作永久收敛依据写 `sem_released_at`；本修订废弃全部三处（§1）。
2. **终局化只接受 SEM 侧正证据**：execution 已释放（快照/release disposition）或 **request tombstone 已建立**（新协议能力）。
3. **推荐方案 = B-min：SEM inbox 作为统一请求台账，新增 `cancelled_at` 列实现按 request_id 的持久化取消墓碑**（§3）。方案 A（独立墓碑表）在 PG 约束体系下必然收敛到 B-min（§2.1）；方案 C（纯 AI-PM、NotFound 永不终局）正确性成立但留下无界扫表尾，作为 B-min 落地前的过渡纪律（§2.3、R1-OPEN-5）。
4. **这是 SEM 协议变更，属实现前置条件**：无 tombstone 时，「submit 不可能在取消确认后再次创建 execution」在协议上不可证明（§1.2）。
5. D1/D2/D4 保留；D3 的取消门禁与扫表谓词扩展保留、NotFound 终局语义废弃；新增第四处修订点（`cancel_run` 内联 NotFound 写点，019 未列出）（§7）。

---

## 1. 缺陷定位：NotFound ≠ 永久不存在

### 1.1 三处 NotFound → `sem_released_at` 终局写点（全部 @cfb75f64 实读）

| # | 写点 | 锚点 | 语句 |
|---|---|---|---|
| W1 | 释放扫表 `get_execution` 404 分支 | `sem_dispatch.rs:599-601` | `mark_sem_released(pool, run_id, project_id, "not_found_on_sem")` |
| W2 | 释放扫表 `request_release` 404 分支 | `sem_dispatch.rs:621-623` | 同上（同一 disposition） |
| W3 | `cancel_run` 内联 release 的 `NotFound` 臂 | `run_executor.rs:80-88`（写点 :83-84） | `Ok(_) \| Err(NotFound) => UPDATE ... SET sem_released_at = now() WHERE ... IS NULL` |

- W3 的可达入口：`archive.rs:324`（项目 close/archive 路径传 `Some(sem_port)`）；REST 取消传 `None`（`apps/pm-api/src/project_lifecycle.rs:266`）走扫表。019 原报告 A12 提及内联 release 但**未把 W3 列为独立缺陷实例**——本修订补列。
- W2 在现协议下不可达（`get_execution` 200 后 `request_release` 404 要求 execution 在两调用之间消失，而 SEM 无任何 execution 删除路径，§1.3 证据 E4），但作为防御分支必须与 W1 同规则改造，否则未来协议演化会重新打开缺口。
- `mark_sem_released` 本身（`sem_dispatch.rs:638-660`）是幂等条件 UPDATE（`WHERE sem_released_at IS NULL`）+ 审计，无问题；问题只在**调用它的触发条件**。
- 原设计 Δ3（扫表谓词从 `executor_kind='sem'` 放宽到 `sem_request_id IS NOT NULL`）**不是缺陷引入点，但放大了竞态暴露面**：谓词扩展前 W1 只覆盖已受理 Run（其 submit 早已提交，404 只可能来自 SEM 数据丢失）；扩展后每个「取消于受理不确定窗口」的 P1 Run 都会进扫表并大概率命中 404（SEM 尚未提交该 submit）——正是任务书 §3 场景的主路径。

### 1.2 竞态复现（REVISE_REQUIRED 场景的代码级时序）

```mermaid
sequenceDiagram
    participant W as worker dispatch
    participant DB as ai-pm PG
    participant SEM as smark-sem
    participant U as 用户(取消)

    W->>DB: tx1 键持久化 K（sem_dispatch.rs:203-212 提交先于网络）
    W->>SEM: submit(K) —— 在途（黑洞分区/对端 GC/代理缓冲，无时长上界）
    U->>DB: cancel：queued→cancelled（Δ1 后 P1 可取消）；executor_kind 保持 NULL
    W->>DB: 扫表（Δ3 谓词命中）：get_execution → 404（submit 尚未在 SEM 提交）
    W->>DB: W1：sem_released_at=now()（'not_found_on_sem'）→ 永久退出扫表
    SEM->>SEM: 迟到的 submit(K) 提交：inbox INSERT 成功 + execution 创建（state='accepted'）
    alt worker 仍存活
        SEM-->>W: 202 Accepted
        W->>DB: 受理落账（无 status 谓词）：executor_kind='sem' 记录到已取消 Run
    else worker 已死/响应永久丢失
        Note over DB: 无人记录受理
    end
    Note over W,SEM: 扫表谓词 sem_released_at IS NULL 恒假 → 该 Run 永不再处理<br/>SEM 侧 execution 永久遗留（ai-pm 视角不可见）
```

### 1.3 SEM 侧证据（smark-sem @4c4bce7 实读；区分协议声明 / handler 实现 / DB 保证）

| # | 证据 | 锚点 | 结论 |
|---|---|---|---|
| E1 | submit handler：`INSERT INTO inbox ... ON CONFLICT (request_id) DO NOTHING` → 冲突即 `Duplicate` 202；新键在同一事务内查 execution 存在性、不存在才 INSERT execution | `execution_api.rs:180-219` | request_id 去重只在**提交后**有效；提交前的请求不在去重域内。**无 payload 比对**（020 已证） |
| E2 | get_execution：`SELECT ... FROM execution WHERE execution_id=$1`，无行 → 404 `EXECUTION_UNKNOWN` | `execution_api.rs:252-270`、`:465-473` | 404 是「该时刻该表无该行」的读快照，与并发提交之间**无 happens-before** |
| E3 | request_release：`SELECT ... FOR UPDATE`，无行 → 404；有 `release_id` → echo 原 disposition（Duplicate 202）；unbound release 仅在 `binding_epoch IS NULL` 时受理，否则 409 `BINDING_ALREADY_ESTABLISHED`；bound release epoch 精确匹配否则 412 | `execution_api.rs:299-419`、`:475-489` | release 对「尚不存在的 execution」与 get 一样只给出非终局 404 |
| E4 | 全仓无 `DELETE FROM inbox/execution/release_log`（仅测试代码清表）；无 cleanup/retention 任务 | grep 实证（`crates/sem-infrastructure/src`、`sem-server/src` 零命中） | 三表数据永久保留；execution 一旦创建永不消失 |
| E5 | execution 唯一写点在 submit handler 新键分支 `if exists.is_none()` | `execution_api.rs:192-211` | **execution 不可复活**：已存在（含已释放）的 execution_id 上，任何新键 submit 都不插入、返回 `Accepted` 但无效果 |
| E6 | inbox/execution/release_log DDL | `migrations/0001_sem_inbox.sql` | `inbox.request_id` UUID PRIMARY KEY 是唯一的全局请求唯一性域——这是方案设计的支点 |

**协议层结论**：现有 SEM 接口面（submit/get/release）中**不存在任何能表达「该 request_id 永不产生 execution」的机制**。因此任务书 §3 要求的证明——「竞态无法造成永久遗留的远端 execution」——在不修改 SEM 协议的前提下**不可达成**；能达成的只有「AI-PM 永不提前放弃扫表义务」（方案 C，正确但有代价，§2.3）。协议级闭合必须引入 tombstone。

### 1.4 任务书 §3 禁令逐条核验（为什么这些都不构成正确性保证）

| 禁令 | 为什么不成立 |
|---|---|
| 固定等待时间 / grace period | TCP 重传可在分钟级分区愈合后送达首次「在途」请求；客户端 SDK 超时（默认 10s，`sdks/.../config.rs:149`）只关闭客户端连接，**不约束服务端 handler 的提交时刻**（SEM 可在客户端放弃后 commit）。任意窗口 W 都存在到达时刻 T>W |
| 仅依赖客户端重试次数 | 同理：预算耗尽只停止本地发送，对远端到达时刻零约束。019 原报告 §9 「预算耗尽后受理在机制上不可能」的括注**撤回**（该论断依赖「受理成功即离开重试路径」，但「受理成功」本身以收到响应为观测前提，响应可永久丢失） |
| 仅依赖 SEM request_id 去重 | E1：去重域 = 已提交的 inbox 行；「尚未抵达的首次提交」不在域内。Duplicate 是事后收敛，不是事前排除 |
| 一次 NotFound = 永久不存在 | E2：404 是单表单键在某时刻的读快照；与并发提交无 happens-before 边 |
| 假设网络请求不会较长时间后抵达 | 与第一条同理，HTTP/TCP 无到达时限契约 |

---

## 2. 协议方案比较（交付物 8）

### 2.0 方案总表

| 方案 | 机制 | 正确性 | 复杂度 | 迁移成本 | 裁决 |
|---|---|---|---|---|---|
| **A 独立墓碑表** | SEM 新增 `cancel_tombstone(request_id PK, ...)` 表 | 正确（若解决跨表唯一） | **高**：PG 无跨表 UNIQUE，需触发器互查/advisory 锁/可串行化隔离 | 新表 + 新并发机制 | **否决（被 B-min 吸收）** |
| **B-min 统一请求台账 + 墓碑列** | `inbox` 增 `cancelled_at timestamptz NULL`；取消 = INSERT 墓碑行（与受理行共享 `request_id` PK）；submit 冲突分支读墓碑 | **正确**（单表 PK 即线性化点） | 低（1 列 + 1 端点 + 1 错误码） | SEM migration 0006 + SDK 方法 + adapter 映射 | **推荐** |
| **B-full 统一请求状态机表** | 新 `platform_request` 表承载 reserved/accepted/cancelled/released 全态 | 正确 | 高：重写 0001 三表语义、execution 字段并入或外键化 | 大 | **否决（过度设计）** |
| **C 纯 AI-PM（NotFound 永不终局）** | 三处写点废弃；NotFound 永久保留扫表义务（退避节流）；仅正证据终局 | **正确**（迟到 execution 必被发现并释放） | 低（AI-PM 单侧，零协议变更） | 零迁移；扫表尾无界 | **采纳为 B-min 前的过渡纪律 + 永久防御纵深** |

### 2.1 方案 A：SEM Durable Cancellation Tombstone（独立表形态）——为何被吸收

任务书要求 A 单独分析，核心子问题逐项：

- **跨表唯一性无法用 PG 约束直接表达**：`UNIQUE` 只作用于单表。`tombstone.request_id` 与 `inbox.request_id` 的互斥（同一 request_id 二者恰有其一）需要：①两表触发器互查 + 显式锁（引入与数据写入同事务的自定义锁序，正确性论证负担大）；②可串行化隔离级（吞吐与 SSI 重试面扩大）；③advisory lock 按 request_id（把并发正确性从约束层移到应用层）。
- 无论选哪一种，**胜者判定最终都依赖「request_id 唯一插入」这一个原子事实**——而这正是 `inbox.request_id` PRIMARY KEY 现成提供的（E6）。把墓碑放进 inbox（同表不同列语义）即以零新增并发机制获得同一保证。
- 因此 A 的所有子问题（submit 与 cancel 并发裁决、幂等、恢复、约束关系）在 B-min 中有更简单的等价答案（§3）；A 作为独立方案被 B-min **吸收**而非否决其目标。

### 2.2 方案 B-full：统一请求状态机表——为何过度

现有三表已分别承载：请求受理台账（inbox）、执行生命周期（execution：accepted → release_requested）、释放台账（release_log）。任务书设想的四态（reserved/accepted/cancelled/released）中：

- `reserved`（已锁定提交身份、受理未定）**在 SEM 侧无对应物**——SEM 只在 submit 抵达时才有请求事实；「保留窗口」是 AI-PM 本地相位（019 §3.2 P1），把它搬进 SEM 会制造两侧状态复制。
- `accepted`/`cancelled`/`released` 分别由 inbox 行、inbox 墓碑行、execution.release_id + release_log 现成承载。
- 统一单表要求把 execution 的 fencing 字段（binding_epoch/runner_id/version）并入或外键化，重写 0001 语义，爆炸半径覆盖 runner 绑定链路。
- 结论：四态模型中唯一缺失的只有 `cancelled`（受理前取消），一个可空列即表达（B-min）；B-full 为不存在的消费者付重写成本。

### 2.3 方案 C：纯 AI-PM 侧修正——正确性证明与代价

**机制**：三处写点（W1/W2/W3）的 NotFound 分支不再写 `sem_released_at`；扫表谓词保持 `sem_request_id IS NOT NULL ∧ sem_released_at IS NULL ∧ status IN 终态`；NotFound 处置 = 记账（disposition 记 `not_found_on_sem` 到 `release_reason`/观测面）+ 退避重试（S5 的按 Run 扫表退避从可选升级为建议）；终局仅接受正证据（released / already_released / release disposition）。

**正确性证明**（满足任务书 §5 方案 C 的两条必须证明）：
- 「迟到 execution 必然仍可被发现并释放」：迟到的 submit 在 SEM 提交后必然创建 execution 行（E1/E5），`get_execution` 随即返回 200 → 扫表走既有 release 闭环。扫表永不因 NotFound 退出 ⇒ 发现性无时限。
- 「不会因本地状态提前终结而丢失释放义务」：`sem_released_at` 的全部写点都以 SEM 正证据为前提；本地终态、预算耗尽、worker 重启均不影响候选谓词。

**代价（不违反正确性，但违反可宣告性）**：
- 无界扫表尾：从未受理的取消 Run 永久留在候选集（退避节流后每次一个轻量 GET）。
- 无终局记账：运维无法区分「已安全无事」与「仍有未决义务」；`sem_released_at` 永不落 = 永不收口。
- 无法证明「submit 不会在取消确认后再创建 execution」——义务必须无限期保持。

**裁决**：C 是 B-min 落地前唯一可立即恢复正确性的手段（零协议变更），也是 B-min 之后值得保留的防御纵深（B-min 的终局证据规则本身就是 C 规则的子集）。是否先行实施 C 作为过渡 = R1-OPEN-5。

---

## 3. 推荐方案 B-min 详设（交付物 1：修订后的架构与协议）

### 3.1 SEM 侧数据模型增量

```sql
-- migration 0006（占位号，以实施时下一可用号为准）
ALTER TABLE inbox ADD COLUMN cancelled_at TIMESTAMPTZ;
-- 语义：cancelled_at IS NULL = 受理行（现状不变）；NOT NULL = 取消墓碑（终态）。
-- request_id PRIMARY KEY 不变 = submit/cancel 的唯一线性化域（E6）。
```

- 不新增表、不新增唯一索引——`inbox.request_id` PK 同时约束受理行与墓碑行，二者天然互斥（全局恰有其一）。
- 墓碑行的 `execution_id` 列 = 取消请求方声明「该请求将来会创建的 execution」（AI-PM 恒传 run 主键）；`message_id` = 取消信封的 message_id。均不参与判定。
- 可选加固（实施评审定，R1-OPEN-3）：`CHECK (cancelled_at IS NULL OR accepted_at IS NOT NULL)` 无意义故不需要；墓碑行与受理行靠 `cancelled_at` 判别已足够。

### 3.2 SEM 请求级状态模型（交付物 2 之 SEM 侧）

**请求（inbox 行）状态**——由 `cancelled_at` 判别：

| 状态 | 判定 | 进入转换 | 出边 | 终态性 |
|---|---|---|---|---|
| absent | 无行 | — | → accepted（submit 赢 PK 插入）/ → cancelled（cancel 赢 PK 插入） | — |
| accepted | `cancelled_at IS NULL` | submit 事务提交（inbox+execution 同事务原子创建） | **无**（不可转 cancelled；取消改走 execution 释放路径） | 受理事实不可变 |
| cancelled | `cancelled_at IS NOT NULL` | cancel 事务提交（仅当插入时无既有行） | **无** | **不可逆终态**：后续任何同键 submit 永拒 |

**执行（execution 行）状态**——不变：`accepted → release_requested`（经 request_release 或 cancel 内嵌的释放逻辑）；`release_requested` 终态。

**合法转换全表**（含触发方与并发规则）：

| # | 转换 | 触发 | 前置条件 | 并发规则 |
|---|---|---|---|---|
| S1 | absent → accepted | submit | PK 插入胜出 | 与 S2 按 PK 唯一索引全序，先提交者定语义 |
| S2 | absent → cancelled | cancel-by-request | PK 插入胜出 | 同上 |
| S3 | （execution）accepted → release_requested | request_release / cancel-by-request 冲突分支 | inbox 行为 accepted（`cancelled_at IS NULL`）⇒ execution 必存在（同事务原子性，§3.5 证明 P2） | 既有 release 幂等/fencing（E3） |
| S4 | release_requested → release_requested | 重复 release/cancel | `release_id IS NOT NULL` | echo 原 disposition（E3） |
| — | accepted → cancelled / cancelled → accepted | **不存在** | — | 请求语义由先提交者定死，不可中途改写 |

### 3.3 SEM 新端点：POST `/internal/sem/v1/requests/{request_id}/cancel`

（路由归属域 = R1-OPEN-1；下文以 requests 域表述。）

**请求**：`PlatformRequestEnvelope<CancelRequest { execution_id, correlation_id }>`（`request_id` 在路径与信封，必须一致——与 request_release 的 path/payload 校验同款，`execution_api.rs:318-323` 先例）。

**Handler 事务**（单事务，锁序 inbox → execution，与 submit handler 同向无死锁，§3.5）：

```text
tx:
  INSERT INTO inbox (request_id, message_id, execution_id, cancelled_at)
    VALUES ($req, $msg, $exec, now())
    ON CONFLICT (request_id) DO NOTHING
    RETURNING true;
  IF inserted:                                   -- 赢得 PK 插入
    COMMIT; → 202 { outcome: "tombstoned" }
  ELSE:                                          -- 已有同键行
    SELECT cancelled_at, execution_id FROM inbox WHERE request_id=$req;
    IF row.cancelled_at IS NOT NULL:             -- 重复 cancel / 墓碑 echo
      COMMIT; → 202 { outcome: "tombstoned", acceptance: Duplicate }
    ELSE:                                        -- 受理行存在 ⇒ execution 必存在（P2）
      （共享 request_release 既有逻辑：FOR UPDATE execution →
        已释放 → echo disposition；未释放 → fencing 裁决 → release_log + 置 release_requested）
      COMMIT; → 202 { outcome: "released", release_disposition, ... }
               或 409 BINDING_ALREADY_ESTABLISHED / 412 STALE_BINDING_EPOCH
```

**语义要点**：
- cancel 对「未知键」不返回 404——它创建墓碑。NotFound 在 cancel 语义域中不存在（消除歧义源）。
- cancel 对「已受理键」= 对该 execution 的释放（幂等 echo / fencing 与 E3 完全一致），**不**把受理行改写为墓碑（状态表：accepted 不可转 cancelled）。
- 重复 cancel 幂等：墓碑 echo 或 release echo，两种都收敛到 202 确定结果。

**submit handler 修订**（唯一改动点 = 冲突分支）：

```text
现有：INSERT ... ON CONFLICT DO NOTHING → 无行返回 ⇒ SELECT execution 存在性 → Accepted/Duplicate
修订：冲突（返回空）时 SELECT cancelled_at：
      NULL  → Duplicate 202（现状不变，含 E5 的 execution 存在性门）
      NOT NULL → 409 { code: "REQUEST_CANCELLED", class: Protocol, retryable: false }
                 （同一事务回滚路径上，不触碰 execution）
```

- 新错误码 = R1-OPEN-2；submit 路径自此**有条件地**产生 409（仅墓碑键）——DEV-TASK-020 「submit 永不 409」的结论在墓碑域内被有意修订，其余（同键异载荷 → Duplicate 静默）不变。

### 3.4 线性化点声明（交付物 4 核心；数据库事务级，非 API 调用序级）

**唯一线性化点 = `inbox.request_id` PRIMARY KEY 唯一索引上的插入提交序。**

- PG 对唯一索引插入实施全序：并发 submit/cancel 事务中，先在索引上确立插入权并提交的事务定义该 request_id 的永久语义；后到者在冲突路径上读到的行必然来自已提交的胜者事务（READ COMMITTED 冲突等待语义：INSERT ON CONFLICT 在唯一索引上等待前序事务出清再判定）。
- 两侧事务的锁序一致（inbox → execution）：submit 新键分支插 inbox 后才插 execution；cancel 冲突分支读 inbox 行后才 FOR UPDATE execution。同向锁序 + 单行唯一域 ⇒ submit × cancel / cancel × cancel / submit × submit（同键）均无死锁。
- **安全定理（墓碑终局性）**：若 AI-PM 收到 `outcome: tombstoned` 响应并据此写 `sem_released_at`，则该 request_id 对应的 execution 现在**不存在且未来不可能存在**。
  证明：①tombstoned 响应仅在墓碑事务提交后生成（响应因果含提交）；②墓碑插入胜出 ⇒ 提交全序上不存在更早的已提交同键 submit（否则冲突），而已提交的 submit 是 execution 的唯一创建点（E1/E5）；③任何晚于墓碑的同键 submit 在冲突路径读到 `cancelled_at NOT NULL` → 409，不进入 execution 插入。∎
- **对称定理（释放终局性）**：`outcome: released` / release disposition / 快照 `release_requested` 响应同样只在相应事务提交后生成，且 execution 一经释放不可复活（E4 无删除 + E5 存在性门）。∎
- 由此，AI-PM 侧 `sem_released_at` 的每个写点都有了「响应因果 ⊇ SEM 提交事实」的正证据前提；W1/W2/W3 的 404 路径因不满足该前提而被废弃。

### 3.5 关键不变量（承接 019 I1–I10，全部保持；新增 R1 两条）

| # | 不变量 | 机制 |
|---|---|---|
| R1-I1 | NotFound 单独永不触发 `sem_released_at` | 三处写点改造（§6.1）+ 全仓唯一终局证据清单（§3.4 正证据枚举） |
| R1-I2 | 终局写点的证据因果性：`sem_released_at = now()` 仅在收到「提交后生成」的 SEM 正证据响应后执行 | §3.4 两定理 + 扫表/内联写点改造 |
| 原 I1–I10 | F-02 fence / 不清键换键 / 传输失败≠未受理 / 迟到受理记账 / 锁序 P→R→T / 载荷快照…… | 全部不受本修订影响（019 §2 表照旧成立） |

---

## 4. AI-PM 侧修订详设

### 4.1 Port / Adapter / SDK 面（交付物 7 之 AI-PM 侧）

| 层 | 变更 | 说明 |
|---|---|---|
| `sem_execution.rs` Port trait | 新增方法 `cancel_request(&self, req: SemCancelRequest) -> Result<SemCancelOutcome, SemPortError>` | `SemCancelRequest { request_id, execution_id, correlation_id }`；`SemCancelOutcome::Tombstoned { request_id }` \| `Released(SemReleaseAcceptance)` |
| `sem_sdk_adapter.rs` | cancel_request 的 wire 映射；submit 新增 409 `REQUEST_CANCELLED` → `SemPortError::Rejected`（永久类） | 既有压平表（A23）不变；`FencingConflict→Fencing`、`NotFound→NotFound` 等照旧 |
| SDK（cognivance-sem-sdk） | 新增 cancel 请求方法 + `REQUEST_CANCELLED` 错误变体 | smark-sem 仓改动，实现前置 |
| Mock port（`tests/sem_dispatch.rs:30-75` 模式） | 扩展 cancel_request 脚本化桩 | 测试前置 |

- 不新增 `SemPortError` 变体：`Rejected` 已表达「永久、无 execution」语义（Δ2 表已有处置行）。是否为观测细分 reason（`sem_request_cancelled`）= R1-OPEN-6。

### 4.2 三处写点改造（交付物 1 之 AI-PM 行为修订）

| 写点 | 现状 | 修订后 |
|---|---|---|
| W1 `sem_dispatch.rs:599-601` | get 404 → `mark_sem_released('not_found_on_sem')` | get 404 → 调 `cancel_request(request_id)`：`Tombstoned` → `mark_sem_released('request_tombstoned')`；`Released(d)` → `mark_sem_released(d)`；`Fencing`/`Transport` → 下一 tick 重试（get 会给出 epoch 走 bound release 既有路径） |
| W2 `sem_dispatch.rs:621-623` | release 404 → 同上 | 同 W1 改造（现协议不可达的防御分支，同规则消除未来缺口） |
| W3 `run_executor.rs:80-88` | `Ok(_) \| Err(NotFound)` → 写 `sem_released_at` | `Ok(_)` 保留写（正证据）；**`Err(NotFound)` 臂移除写库动作**（warn + 交扫表兜底） |

配套小改：
- 扫表候选 SELECT（`sem_dispatch.rs:569-578`）增列 `sem_request_id`（现仅 `id, project_id`）；候选谓词维持 Δ3 扩展后口径不变。
- 扫表候选谓词不变（`sem_request_id IS NOT NULL ∧ sem_released_at IS NULL ∧ status IN 终态`）；由于 NotFound 不再收敛，B-min 前的过渡期该集合含「NotFound 悬置」Run（C 形态），B-min 落地后由墓碑证据清空。
- 0063 索引重建提案（019 §8.4 ⑤）谓词不变，但 `sem_released_at IS NULL` 的语义收紧为「未获正证据」——尾部容量远小于原方案（原方案 NotFound 也清空，本方案只有墓碑/释放清空），量级 = 从未受理即被取消的 Run 数。

### 4.3 D2 错误分类增补（019 §7.2 表追加一行）

| 类别 | 触发 | 处置 | 可达性论证 |
|---|---|---|---|
| submit 收 409 `REQUEST_CANCELLED`（Port `Rejected`） | dispatch 的在途/重试 submit 撞上墓碑 | 永久类首遇终态化（Δ2 既有路径） | **现实恒 no-op**：墓碑只能由扫表为已终态 Run 创建 ⇒ 提交已在终态之后 ⇒ 退避 UPDATE / 终态化的 `WHERE status='queued'` 与 transition guard 均 no-op。保留分类是为了观测（warn）与防御未来新调用方 |

同步修订 019 §9 关键否定式声明：重试耗尽终态化的 Run 若远端实际已受理，不再宣称「机制上不可能」，改为「**不依赖其不可能性**：该 Run 进扫表后由 cancel_request 给出墓碑或释放正证据闭合」。

### 4.4 AI-PM 侧 Run 生命周期状态表（交付物 2 之 AI-PM 侧）

019 §3.2 相位表（P0–P4/Parked）全部保持；**唯一修订 = P4 的释放义务列**：

| 相位 | 释放义务语义（R1 修订后） |
|---|---|
| P4 终态 ∧ 有键 ∧ `sem_released_at IS NULL` | 扫表持续处理：get →（200 released → 终局 `already_released`）/（200 其他 → request_release → 终局 disposition）/（**404 → cancel_request → 终局 `request_tombstoned` 或 disposition；瞬态 → 重试无预算**）。NotFound 悬置期 = C 形态义务保留 |
| P4 ∧ `sem_released_at IS NOT NULL` | 已凭正证据终局；永不再处理 |

`sem_released_at` 写点清单（修订后全仓，终局证据类型标注）：

| 写点 | 证据 |
|---|---|
| 扫表 get 200 released/released_unbound | 快照 `release_requested` |
| 扫表 request_release Ok | release disposition |
| 扫表 cancel_request `Released(d)` | release disposition |
| 扫表 cancel_request `Tombstoned` | **墓碑（新）** |
| `cancel_run` 内联 `Ok(_)` | release disposition |
| ~~扫表 get 404~~ / ~~扫表 release 404~~ / ~~内联 NotFound~~ | **删除（404 非证据）** |

---

## 5. 时序图（交付物 3）

### 5.1 cancel 先于 submit（墓碑胜出——原竞态场景闭合后）

```mermaid
sequenceDiagram
    participant W as worker
    participant DB as ai-pm PG
    participant SEM as smark-sem

    W->>DB: tx1 键 K + 快照持久化（D1）
    W->>SEM: submit(K) 在途（无上界延迟）
    Note over DB: Run 取消 → 终态（键保留）
    W->>SEM: 扫表 get_execution → 404（非终局观察）
    W->>SEM: cancel_request(K)
    SEM->>SEM: tx: inbox INSERT 墓碑（cancelled_at=now）胜出提交
    SEM-->>W: 202 { outcome: tombstoned }
    W->>DB: mark_sem_released('request_tombstoned')（正证据终局）
    SEM->>SEM: 迟到的 submit(K)抵达：PK 冲突 → 读到墓碑 → 409 REQUEST_CANCELLED（无 execution）
    Note over W,SEM: 无 execution、无孤儿、终局可宣告
```

### 5.2 submit 先于 cancel（释放路径）

```mermaid
sequenceDiagram
    participant W as worker
    participant DB as ai-pm PG
    participant SEM as smark-sem

    W->>DB: tx1 键 K + 快照持久化
    W->>SEM: submit(K)
    SEM->>SEM: tx: inbox INSERT（cancelled_at NULL）+ execution 创建，提交
    SEM-->>W: 202 Accepted（响应可丢失/延迟）
    Note over DB: Run 取消 → 终态
    W->>SEM: 扫表：get_execution → 200 accepted（epoch）
    alt 走既有路径（get 未 404）
        W->>SEM: request_release(epoch)
        SEM-->>W: 202 disposition
        W->>DB: sem_released_at（disposition）
    else get 404 后 submit 才提交（窗口竞态）
        W->>SEM: cancel_request(K)
        SEM->>SEM: tx: PK 冲突 → 读 accepted 行 → execution FOR UPDATE → release 提交
        SEM-->>W: 202 { outcome: released, disposition }
        W->>DB: sem_released_at（disposition）
    end
    Note over W,SEM: 若受理落账迟到：无 status 谓词照记 executor_kind（记录事实，不影响终局）
```

### 5.3 cancel 响应丢失 / 重复 cancel（幂等）

```mermaid
sequenceDiagram
    participant W as worker
    participant SEM as smark-sem

    W->>SEM: cancel_request(K)
    SEM->>SEM: 墓碑事务提交（响应丢失）
    W->>SEM: cancel_request(K) 重试
    SEM-->>W: 202 { outcome: tombstoned, Duplicate echo }
    W->>DB: sem_released_at（幂等：WHERE sem_released_at IS NULL）
    Note over SEM: execution 已释放场景同理：release_log 台账 echo 原 disposition
```

---

## 6. 并发竞态矩阵（交付物 5）

### 6.1 任务书 §6 线性化语义表——十场景全部确定结果（B-min 下）

| 场景 | 结果 | 线性化依据 |
|---|---|---|
| cancel 先于 submit | 迟到 submit 被墓碑拒（409），无 execution；扫表凭 tombstoned 终局 | §3.4 安全定理 |
| submit 先于 cancel | cancel 冲突分支找到 accepted 行 → 释放 execution → 凭 disposition 终局 | S3 + E3 幂等 |
| submit 与 cancel 并发 | PK 唯一索引提交全序定唯一胜者；败者读胜者已提交行走对应分支 | §3.4 线性化点 |
| submit 已发出但响应丢失 | 重试同键 → 已提交则 Duplicate 202（语义不变）；已墓碑则 409（无 execution）。两种都不改变原请求语义 | E1 + 修订冲突分支 |
| cancel 响应丢失 | 重试 → 墓碑 echo / release echo（release_log 台账）；终局幂等 | §5.3 |
| cancel 后 Worker 才收到 202 | submit 先提交 ⇒ execution 已被 cancel 释放（可追踪可释放）；墓碑先提交 ⇒ submit 收 409 无 execution。不存在不可追踪 execution | S1/S2/S3 组合 |
| Worker 在 submit 后崩溃 | 键+快照已持久化；重启后 queued → 同键重试（Duplicate 幂等）或终态 → 扫表墓碑/释放。两分支闭合 | D1 + 扫表谓词 |
| retry budget 耗尽 | 耗尽仅停止本地重试，不宣告远端；终态 Run 进扫表由墓碑证据闭合。远端「永不到达」不是任何决策前提 | §4.3 |
| SEM 暂时不可用 | get/cancel/release 瞬态错误 → 下一 tick 重试；`sem_released_at` 不写；义务保留（释放无预算，019 §7.2 保持） | 既有扫表语义 |
| execution 已释放后重复请求 | 同键 submit → Duplicate（无复活）；异键同 execution_id submit → 存在性门不插入（E5）；cancel → echo disposition | E4/E5 |

### 6.2 竞态对增量（019 §5 矩阵的补充行；其余行全部保持有效）

| 竞争对 | 层面 | 结果 |
|---|---|---|
| SW(cancel_request) × DISP(late submit) @SEM | SEM PK 域 | 全序：墓碑胜 → submit 409 无 execution；submit 胜 → cancel 走释放。两者皆终局可宣告 |
| SW × SW（同 Run 双扫表者/重试） | AI-PM 幂等 + SEM 幂等 | 双发 cancel_request：第二发 echo；`mark_sem_released` 条件 UPDATE 幂等。最坏多一次调用 |
| cancel_request × request_release @SEM（同 execution） | execution FOR UPDATE 串行 | 先到者置 release_requested，后到者 echo；fencing 规则与现状一致（E3） |
| ACC(迟到受理落账) × SW(终局) | AI-PM 不同行域（executor_kind vs sem_released_at） | 任意序收敛：落账是记录事实，终局凭 SEM 证据，互不依赖 |
| cancel_run 内联 release × SW | AI-PM `mark_sem_released`/内联 UPDATE 均 `WHERE sem_released_at IS NULL` | 双写幂等；NotFound 臂废除后内联只写正证据 |
| W3 废除 × archive 路径 | archive.rs:324 传 Some(port) | 归档取消的 Run 若 404 → 交扫表墓碑闭合（修复前=直接终局，同 §1.2 竞态） |

### 6.3 Worker crash / restart 恢复分析（交付物 6）

| 崩溃时点 | 恢复路径 | 终局保证 |
|---|---|---|
| 键持久化事务提交后、submit 发送前 | queued → dispatch 重试同键同快照（D1）；已终态 → 扫表 cancel_request 墓碑 | 墓碑/释放正证据 |
| submit 网络发出后、响应处理前（含进程死） | SEM 可能已提交（inbox+execution 原子）：queued → 重试收 Duplicate 幂等落账；终态 → 扫表 get 200 → release | 释放 disposition |
| 受理落账前崩溃 | 同上（受理落账幂等守卫 `executor_kind IS NULL` 先到先得） | 同上 |
| 扫表 get 404 与 cancel_request 之间崩溃 | 重启后扫表重新进入候选（`sem_released_at` 未写）→ 重走 get→cancel_request | 墓碑 echo 幂等 |
| cancel_request 提交后、`mark_sem_released` 前崩溃 | 重启后候选仍在 → cancel_request echo → 终局一次 | §5.3 |
| `mark_sem_released` 提交后 | 已终局；墓碑在 SEM 侧保证后续 submit 永拒 | 安全定理 |

SEM 服务重启：PG 持久化保证 inbox/execution/release_log/墓碑全部存活；崩溃瞬间的在途请求对客户端表现为 OutcomeUnknown → 重试收敛（同键 Duplicate / 墓碑 409）。无 AI-PM 可见的状态丢失。

---

## 7. 对原 DEV-TASK-019 D1–D4 的逐项结论（交付物 11）

| 项 | 结论 | 修订内容 |
|---|---|---|
| **D1 载荷快照**（`sem_prompt_body` 同事务绑定） | **保留，零修改** | 与本竞态正交；快照是重试语义前提（同键同载荷），墓碑是终局语义前提，二者互补 |
| **D2 提交预算/退避**（`sem_submit_attempts`） | **保留 + 两处修订** | ①错误分类表追加 REQUEST_CANCELLED 行（§4.3，现实恒 no-op）；②撤回 019 §9「预算耗尽后受理机制上不可能」的声明，改为「不依赖其不可能性——扫表墓碑证据兜底」（§1.4、§4.3） |
| **D3 取消门禁 + 扫表谓词扩展** | **保留门禁与谓词；废弃 NotFound 终局语义（本修订核心）** | ①`run_executor.rs:52-56` 门禁扩展保持；②扫表候选谓词扩展保持；③W1/W2 的 404→终局替换为 cancel_request 正证据流（§4.2）；④扫表 SELECT 增列；⑤0063 索引谓词语义随 `sem_released_at` 收紧自动修正（DDL 文本不变） |
| **D4 Task 终态化同事务清理**（锁序 P→R→T） | **保留，零修改** | 与终局证据机制正交；被 D4 取消的 Run 的远端义务由修订后扫表履行 |
| **新增 R1-Δ** | **新增** | W3（`cancel_run` 内联 NotFound 写点）废除——019 A12 未将其列为独立缺陷实例，本修订补列并修复（§1.1、§4.2） |

019 的 Task 拆分建议（§12：α=提交面 S1+S2 / β=取消面 S3+S4）保持，但 **β 的扫表部分必须包含本修订的写点改造**；且 β 现在依赖 SEM tombstone 协议落地（跨仓协调项从「无」改为「SEM 0006 + SDK cancel 方法先行」，或以方案 C 过渡 = R1-OPEN-5）。

---

## 8. API 与数据模型变更清单（交付物 7）

### 8.1 smark-sem（实现前置；本任务不实施）

| 项 | 类型 | 内容 |
|---|---|---|
| migration 0006（占位号） | Schema | `ALTER TABLE inbox ADD COLUMN cancelled_at TIMESTAMPTZ;`（1 列，无 NOT NULL/CHECK 需求） |
| submit handler | API 行为 | 冲突分支读 `cancelled_at`：NOT NULL → 409 `REQUEST_CANCELLED`（新错误码，class=Protocol，retryable=false）；NULL → Duplicate 202（不变） |
| 新端点 | API | `POST /internal/sem/v1/requests/{request_id}/cancel`（路由域 R1-OPEN-1）；单事务 INSERT 墓碑 ON CONFLICT DO NOTHING → 胜出 tombstoned / 冲突读行 → echo 或共享既有 release 逻辑（含 fencing 409/412） |
| 协议类型 | crate | `CancelRequest`/`CancelOutcome` envelope（protocol crate） |
| 清理策略 | 政策 | 现状无清理（E4 实证）→ 无需改；未来若引入，墓碑必须与 inbox 同域同寿（不得先于 inbox 删除墓碑）= R1-OPEN-4 |

### 8.2 cognivance-sem-sdk（实现前置）

新增 cancel 请求方法；`REQUEST_CANCELLED` 409 → SDK 错误变体（或复用 Rejected 形态，随 R1-OPEN-2 定）。

### 8.3 ai-pm（实现 Task β 承载；无新增 migration）

| 项 | 类型 | 内容 |
|---|---|---|
| `sem_execution.rs` | Port | `cancel_request` 方法 + DTO/Outcome 枚举 |
| `sem_sdk_adapter.rs` | Adapter | cancel 映射；submit 409 REQUEST_CANCELLED → `Rejected` |
| `sem_dispatch.rs` 扫表 | 行为 | W1/W2 改造 + 候选 SELECT 增列 |
| `run_executor.rs` | 行为 | W3 NotFound 臂废除 |
| Mock port / 测试 | 测试 | §9 计划 |
| 0063 迁移（019 提案） | Schema | 五项保持不变（`sem_prompt_body`、`sem_submit_attempts`、CHECK、可选唯一索引、索引重建）；**不因 R1 新增列** |

---

## 9. 确定性测试计划（交付物 10；任务书 §9 十场景全覆盖）

载体与纪律：AI-PM 侧 = `crates/pm-application/tests/`（sqlx::test + 脚本化 Mock port，`tests/sem_dispatch.rs:30-75` 现成模式扩展）；并发顺序用**显式挂起点（oneshot/队列）与剧本化响应注入**控制，**禁止 sleep**。遵守 AGENTS 规则 3（127.0.0.1）与规则 6（与 q10 无关，可入全量）。SEM 侧用例标注 **[SEM-IMPL]** = 实现前置，在 smark-sem 仓实施（本任务不实现）。

| # | 场景（任务书 §9） | 注入与顺序控制 | 断言 |
|---|---|---|---|
| T-R1 | cancel → NotFound → delayed submit | 扫表时 mock get→404、cancel_request→Tombstoned；随后注入迟到 submit→409 REQUEST_CANCELLED | 终局 disposition=`request_tombstoned`；迟到 submit 不产生受理落账/审计 `sem_dispatch_submitted`；Run 终态不可变 |
| T-R2 | submit in-flight → cancel | submit 挂起点 → REST cancel 200 → 放行 submit 返回 Accepted → 跑受理落账 + 扫表（get 200 → release） | 已取消 Run 上 `executor_kind='sem'`（记录事实）→ `request_release` 被调用 → `sem_released_at` 落（019 T5 保持） |
| T-R3 | submit accepted → response lost → retry | 第一次 submit 返回 Err(Transport) 但 mock 标记远端已受理；重试同键返回 Duplicate | 受理落账恰一次（审计/事件单条）；键与快照跨轮恒定（D1 回归） |
| T-R4 | cancel accepted → response lost → retry | 第一次 cancel_request 返回 Err(Transport)（mock 标记墓碑已建）；重试返回 Tombstoned echo | 终局恰一次；`sem_released_at` 恰一次写入 |
| T-R5 | cancel 与 submit 并发竞争 | tokio 双任务 + 显式交错：submit 挂起 → cancel_request 完成（Tombstoned）→ 放行 submit 注入 409 | 无受理落账、无 execution 语义进入 AI-PM；反向剧本（submit 先 Accepted → cancel 后 Released disposition）同样断言终局 |
| T-R6 | Worker 在 submit 后、接收响应前崩溃 | 键已持久化 + 无受理落账；重启=重新调用 dispatch_round；mock 返回 Duplicate | 同键幂等收敛，受理落账恰一次 |
| T-R7 | Worker 在 cancel 后、记录结果前崩溃 | cancel_request Tombstoned 返回后、`mark_sem_released` 前注入崩溃点；重启扫表 | 二次 cancel_request echo → 终局恰一次 |
| T-R8 | retry budget exhausted 后迟到 acceptance | Transport ×N 耗尽预算 → 终态 failed；其后注入 submit Accepted（迟到受理） | 受理落账记录于 failed Run；扫表 get 200 → release 被调用 → `sem_released_at` 落；无孤儿 |
| T-R9 | release 重试过程中 SEM 重启 | cancel_request Transport ×2 → Tombstoned（模拟重启后恢复） | 终局恰一次；期间 `sem_released_at` 恒 NULL 直至正证据 |
| T-R10 | 已取消 request ID 再次 submit | 终局（墓碑）后注入 submit 409 | 断言同 T-R1 尾段 + [SEM-IMPL] 真实断言：SEM 不创建 execution |

配套（019 §10 保留）：T1–T12 全部保持有效；其中 **T4/T5 的扫表断言按本修订改写**（404 路径不再是终局，改为墓碑证据流）；新增反向验证：修改前运行 T-R1/T-R8 必须红（T-R1 红于 404 即终局、T-R8 红于孤儿无释放调用），证明断言真实命中缺陷。

[SEM-IMPL] 清单（smark-sem 仓，实现前置）：①cancel/submit 双连接 PK 竞争真并发用例（两事务交错、断言恰一胜者与败者分支）；②墓碑后 submit → 409 且无 execution 行；③重复 cancel echo；④释放后异键 submit 不复活（E5 钉住）；⑤cancel 命中 bound execution → 409 dispatch_wins 且 epoch 回传；⑥墓碑与受理行互斥约束（同键双 INSERT 全序）。

---

## 10. OPEN 决策清单（交付物 12；仅保留需产品/安全/跨仓授权项）

| # | 决策 | 推荐 |
|---|---|---|
| R1-OPEN-1 | cancel-by-request 路由域（`/requests/{id}/cancel` vs 挂 executions 域） | requests 域（键是请求标识不是执行标识）；SEM 协议评审定 |
| R1-OPEN-2 | 新 409 错误码命名与 class（`REQUEST_CANCELLED`，Protocol/retryable=false） | 采纳建议值；SEM 协议评审定 |
| R1-OPEN-3 | 墓碑实现形态（`inbox.cancelled_at` 列 vs 独立状态列） | cancelled_at（最小增量）；SEM 实施评审可调 |
| R1-OPEN-4 | SEM 未来数据清理策略必须墓碑与 inbox 同域同寿 | 在 smark-sem 开跟踪 issue（继承 019 OPEN-8）；本设计不依赖清理策略存在与否 |
| R1-OPEN-5 | 过渡期是否先行实施方案 C（AI-PM 单侧 NotFound 永不终局，零协议变更） | **建议是**：正确性立即恢复，代价=无界扫表尾（量小、可退避节流）；B-min 落地后墓碑证据自然清空尾部，且 C 的谓词纪律永久保留为防御纵深 |
| R1-OPEN-6 | REQUEST_CANCELLED 在 AI-PM 的 reason_code 细分（复用 `sem_submit_rejected` vs 新值） | 实施时定（观测语义，不影响正确性） |
| 019 OPEN-1/2/3/4/5/6/7 | 原八项中不受本修订影响的七项 | 维持 019 §15 推荐不变（OPEN-8 已由 R1-OPEN-4 承接） |

---

## 11. 验收标准对照（任务书 §11）

| 验收项 | 覆盖 |
|---|---|
| P1 竞态有协议级解决方案 | §3（B-min 墓碑）+ §2.3（C 过渡） |
| NotFound 语义被严格限定 | §1.3 E2/E3 + §3.4（非终局观察）+ §4.2（三写点废弃） |
| submit 与 cancel 有明确可验证线性化点 | §3.4（inbox.request_id PK 插入提交全序，DB 事务级） |
| 所有并发场景确定结果 | §6.1 十场景 + §6.2 竞态对 |
| 迟到 acceptance 不导致永久遗留 execution | §3.4 安全定理 + T-R1/T-R8 |
| 崩溃/重启后释放义务可恢复 | §6.3 |
| 两侧状态机无不可恢复状态 | §3.2（墓碑/受理均终态但语义确定；execution 终态 release_requested）+ §4.4 |
| 测试计划覆盖竞态 | §9（T-R1..R10 全场景 + [SEM-IMPL] 清单 + 反向验证） |
| 独立复审可仅凭文档+代码证据验证 | 全部锚点 @cfb75f64 / @4c4bce7 实读（§1.1/§1.3/§4.2），无沿用陈旧行号 |

**保留的 OPEN 均为协议形态/政策/跨仓授权项，无正确性阻塞项** —— 故 verdict 为 `DESIGN_COMPLETE_WITH_OPEN_DECISIONS` 而非 `BLOCKED`。

## 12. 显式边界（不在本设计范围）

- SEM/SDK/协议的任何代码实现与 migration 执行（实现前置条件，另派 Task）。
- 执行中（claimed/running）Run 的停止治理（019 D5 域）；sync 阶段持久 404 处置（019 OPEN-7）。
- Runner/Harness 执行语义（I10 不变）；019 OPEN-1（P0 取消政策）。
- 原设计分支上未结 PR（无）；F-017-4 历史事项。
