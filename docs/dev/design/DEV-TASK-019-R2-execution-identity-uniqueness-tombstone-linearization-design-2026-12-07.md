# DEV-TASK-019-R2 — Execution Identity Uniqueness and Tombstone Linearization

- 日期：2026-12-07
- 类型：DESIGN（Focused Revision；无生产源码 / 测试 / Schema / Migration / API / MCP / Runner 改动）
- 性质：DEV-TASK-019-R1 修订（修复 B-min 中 request_id 与 execution_id 唯一性域不一致）
- 仓库：luqizheng/ai-pm（设计分支 `design/dev-task-019-sem-reservation-liveness`，追加 R2 commit）
- 前置：DEV-TASK-019-R1 @ `73e6f771`
- 授权范围：只读调查 + 设计修订。**本任务不授权任何代码实现。**

## 执行基线（核实结果）

| 项 | 值 | 核实方式 |
|---|---|---|
| ai-pm github/master | `cfb75f644133ad30f137cf4ea00bd1893d0e25b1` | `git fetch github master` + `rev-parse`（2026-12-07 实时） |
| smark-sem origin/main | `4c4bce7038d1d67b49fdea13e74bf94ce85810a9` | `git fetch origin main` + `rev-parse`（2026-12-07 实时） |
| DEV-TASK-019-R1 | `design/dev-task-019-sem-reservation-liveness` @ `73e6f771`（已推 github，无 PR） | 分支列表 + `git log` |
| ai-pm 工作区 | `C:/projects/ai-pm-dt019-wt` 干净 @ `73e6f771`；主工作树 `feat/pdo-03c-conversation-secret-gate`（与本任务无关，未触碰） | `git status --porcelain` |
| smark-sem 工作区 | `main` 干净 @ `4c4bce7` | `git status --porcelain` 空 |

**基线漂移判定：无漂移**。R1 报告全部锚点（@cfb75f64 / @4c4bce7）继续有效；本修订只对新增锚点给行号。

---

## 0. 报告头

- **Verdict：`DESIGN_COMPLETE_WITH_OPEN_DECISIONS`**
- 核心修订一句话：**R1 的墓碑安全定理把「同 request_id 唯一」误当作「同 execution_id 唯一」；本修订给 inbox 增加 `execution_id` 唯一约束（B-min 的第二个唯一域），使墓碑对执行身份全域封栅，安全定理改述为 execution 域的无条件版本。**
- 已通过的同 request_id 线性化方案（R1 §3.4 线性化点、B-min 墓碑形态、cancel 端点骨架）**不重新设计**——本修订只扩展其效力域与冲突分支。
- 文件变更：本 R2 报告（新增）+ `docs/dev/design/README.md`（索引追加）+ 019 任务文件状态行（追加）
- 是否存在源码变更：**No**；是否创建 PR：**No**

结论一览：

1. **缺陷**：R1 定理证明第②步隐含前提 P*「每个 execution_id 至多被一个 request_id 提交」——SEM 协议无此约束（inbox.execution_id 无唯一，0001 DDL 实证），ai-pm 应用侧无 schema 背书（task_run.sem_request_id 无 UNIQUE，0060 DDL 实证）。前提未声明、未证明 → R1 安全定理不成立（§1）。
2. **方案裁决**：采纳 A（`inbox.execution_id` UNIQUE），作为 B-min 的组成部分（§2.1）；B（独立 identity ledger）冗余否决（§2.2）；C 类最小替代（partial index / 先查后插 / advisory 锁）不可证或错误，否决（§2.3）。
3. **协议增量**：migration 0006 修订为「`cancelled_at` 列 + `inbox_execution_id_unique` 唯一索引」；submit/cancel 冲突分支全 spec（arbiter-less ON CONFLICT + 归因判别）；新错误码 `EXECUTION_ALREADY_REQUESTED`、`REQUEST_EXECUTION_MISMATCH`（§3）。
4. **R2 安全定理（execution 域，无条件）**取代 R1 版定理：tombstoned 响应 ⇒ 该 execution_id 现在不存在且未来不可能存在——不再依赖任何调用方键纪律前提（§4）。
5. **「不同 request_id 对同一 execution_id」裁决为协议错误**（409），废除现状静默 202 Accepted——同时点亮 DEV-TASK-020 发现的 ai-pm `IdempotencyConflict` 死代码路径（§3.4、§5）。
6. 实现前置条件不变（SEM migration + handler 修订 + 真 PG 并发测试先行）；R1 安全定理「标记成立」的实现门禁 = §7 测试套件全绿（§10）。

---

## 1. 缺陷定位：R1 安全定理的域缺口

### 1.1 R1 定理的陈述与其隐含前提

R1 §3.4 安全定理（原文）：「若 AI-PM 收到 `outcome: tombstoned` 响应并据此写 `sem_released_at`，则该 request_id 对应的 execution 现在**不存在且未来不可能存在**」。

其证明第②步：「墓碑插入胜出 ⇒ 提交全序上不存在更早的已提交同键 submit（否则冲突），**而已提交的 submit 是 execution 的唯一创建点**」。这一步在「已提交的 submit」与「execution 创建」之间画了等号——等号成立的唯一途径是隐含前提：

> **P\*：每个 execution_id 至多被一个 request_id 提交。**

P\* 在两侧都无约束背书（§1.2）；R1 未声明它，更未证明它。因此 R1 定理的结论实际只对**键域**成立（K1 永不能再创建 execution），对**执行域**（execution_id = E 的行）不成立——这正是任务书 §1 指出的「唯一性域不一致」。

### 1.2 P\* 无背书的证据（两侧实读）

| # | 证据 | 锚点 | 缺口 |
|---|---|---|---|
| G1 | inbox DDL：`request_id UUID PRIMARY KEY`；`execution_id UUID NOT NULL` **无唯一约束** | `migrations/0001_sem_inbox.sql`（inbox 表定义） | 任意多请求行可声明同一 E |
| G2 | submit 冲突仲裁只有 `ON CONFLICT (request_id)`；异键同 E 时 inbox 插入**成功**，存在性门命中 → 不插 execution → **202 Accepted**（无效果但发放受理回执） | `crates/sem-infrastructure/src/execution_api.rs:182-183`（仲裁）、`:194`（存在性门）、`:219`（Accepted） | 一 execution 可挂多张 Accepted 回执；协议不判错 |
| G3 | 异键同 E 且 E **不存在**时：inbox 插入成功 + 存在性门通过 → **创建 execution** | `execution_api.rs:194-210` | 异键是合法创建路径 |
| G4 | ai-pm `task_run.sem_request_id` 为普通列（无 UNIQUE）；键纪律 = 应用层条件 UPDATE（`WHERE sem_request_id IS NULL`）+ 行锁临界区；全仓唯一写点、无清键路径（grep 实证：写点仅 `sem_dispatch.rs:204`，claim.rs 只读谓词） | `migrations/0060_sem_dispatch.sql:15`；`crates/pm-application/src/run_dispatch/sem_dispatch.rs:201-212` | ai-pm 当前行为满足 P\*，但仅靠代码纪律，无 schema 背书 |

### 1.3 域缺口竞态（R1 定理失效的具体时序）

```mermaid
sequenceDiagram
    participant W as worker
    participant DB as ai-pm PG
    participant SEM as smark-sem

    W->>DB: Run R 键 K1 持久化（execution_id E = run 主键，sem_dispatch.rs:230）
    W->>SEM: submit(K1,E) 在途（未提交）
    Note over DB: R 取消 → 终态；扫表 get(E) → 404（非终局观察）
    W->>SEM: cancel(K1,E)
    SEM->>SEM: 墓碑 (K1,E) 插入胜出并提交（R1 定理前提满足）
    SEM-->>W: 202 { outcome: tombstoned }
    W->>DB: sem_released_at = now()（终局，永不再扫）
    SEM->>SEM: submit(K2,E) 迟到：inbox 插入成功（键域无冲突）→ 存在性门通过 → execution E 创建
    Note over SEM: 孤儿 execution E 永久遗留（无释放义务持有者）
```

- K2 的来源在 ai-pm 当前代码下不可达（G4 键纪律），但**协议安全论证不得以调用方纪律为前提**——R1 §1.4 禁令表否定的四种「正确性保证」全是同类隐含前提，R1 定理自身犯了同类错误。
- 任何未来第二键来源（重派发特性、运维手工补提交、其他调用方接入、ai-pm 键纪律回归）都会使墓碑失去保护力。

### 1.4 缺陷定性

| 项 | 判定 |
|---|---|
| R1 同 request_id 线性化方案（键域墓碑、PK 插入提交序） | **正确，保留不动**（任务书禁令） |
| R1 安全定理原文 | **被取代**：结论域不足（键域 ≠ 执行域），由 §4.2 R2 定理取代 |
| R1 §3.1「不新增唯一索引」声明 | **撤回**：新增 C2 唯一索引 |
| 修复性质 | SEM 协议变更（与 R1 同类），维持「实现前置条件」地位 |

---

## 2. 方案比较（任务书 §2）

约束命名（后文通用）：**C1** = `inbox.request_id` PRIMARY KEY（现状）；**C2** = `inbox.execution_id` UNIQUE（本修订新增）；**C3** = `execution.execution_id` PRIMARY KEY（现状）。

### 2.0 方案总表

| 方案 | 机制 | 正确性 | 复杂度 | 裁决 |
|---|---|---|---|---|
| **A inbox.execution_id UNIQUE** | C2 唯一索引；冲突分支按行归因 | 正确（§4.2 定理） | 低（1 索引 + 冲突分支扩展） | **采纳，并入 B-min** |
| **B 独立 execution identity ledger** | 新表 `execution_identity(execution_id PK, request_id UNIQUE)` | 正确但冗余 | 中（新表 + 跨表互斥机制） | **否决（A 已完全表达）** |
| C1-partial unique | `UNIQUE (execution_id) WHERE cancelled_at IS NULL` | **错误**（墓碑不占位 → 域缺口保留） | — | 否决 |
| C2-先查后插 fencing | submit 前按 E 查占用/墓碑 | **不可证**（READ COMMITTED 无谓词锁，check-then-act 有窗） | — | 否决 |
| C3-advisory lock / SSI | 按 E 咨询锁或可串行化隔离 | 正确但论证负担大 | 高 | 否决（R1 §2.1 同构） |

### 2.1 方案 A：C2 唯一索引（采纳）

- **充分性**：墓碑行与受理行共享同一行结构（R1 §3.1），C2 使「execution_id 在 inbox 中的占位」全局唯一——受理行占位 = 身份绑定，墓碑行占位 = 身份封栅。执行域与键域由此共用同一个线性化点（inbox 行插入提交序，§4.1）。
- **submit 异键同 E 响应语义**：冲突分支归因读行——墓碑 → 409 `REQUEST_CANCELLED`；受理行 → 409 `EXECUTION_ALREADY_REQUESTED`（裁决为协议错误，§3.4）。现状「202 Accepted 静默无效果」（G2）废除。
- **cancel × submit 并发**：单资源（C2 索引条目）竞争，先提交者定义 E 的占位语义（§6 S5）；无死锁（§4.1）。
- **迁移前重复 execution_id 数据检查**：AGENTS 规则 1（greenfield、无存量数据、不做数据搬运）→ `CREATE UNIQUE INDEX` 即检查本身——开发库若存在重复 E（只可能来自测试手工数据），建索引失败即门禁，无修复/回填路径。
- **与 202 / Duplicate / IdempotencyConflict 兼容性**：
  - 同键 Duplicate 202 不变（020 语义，含「无 payload 比对」——本设计不扩大比对范围，见 §3.2）；
  - 异键同 E 从 202 Accepted → 409（契约变更，greenfield 无兼容负担，AGENTS 规则 1）；
  - ai-pm `IdempotencyConflict` Port 变体从死代码（020 实证）**活性化**为该 409 的映射目标——其注释语义「同一执行重复提交且 request_id 不同」（`sem_execution.rs:112-114`）与本裁决对应，Port 面**零新增变体**。

### 2.2 方案 B：独立 execution identity ledger（否决）

- A 之后，inbox 行**就是** identity ledger：`(request_id PK, execution_id UNIQUE)` 恰是 ledger 表定义本身。独立新表复制同一信息，且引入 R1 §2.1 已否决过的跨表互斥机制负担（触发器互查 / SSI / advisory 锁）。
- 「墓碑占位」在 B 下还需 ledger 与墓碑跨表同步——比 A 多一整套一致性问题，无任何正确性增益。
- 任务书判据「只有 A 无法正确表达时才考虑」：A 可正确表达（§4.2 定理）→ B 不满足引入条件。

### 2.3 方案 C 类：更小的替代（全部否决）

| 候选 | 否决理由 |
|---|---|
| partial unique（`WHERE cancelled_at IS NULL`） | 允许墓碑行与后续异键受理行共存同 E——**墓碑失去占位力**，§1.3 时序照演。封栅要求墓碑占用 E → 必须全量唯一索引 |
| 先查后插（submit 前按 E 查占用） | PG READ COMMITTED 无谓词锁：检查与插入之间并发墓碑/异键提交不可见 → check-then-act 窗口；补正确性必须升级为锁/约束机制 → 收敛回 C2 唯一索引或 advisory 锁 |
| advisory lock / SERIALIZABLE | 正确性可达，但把并发裁决从约束层移到应用层/隔离层，论证负担与 R1 §2.1 对独立表方案 A 的否决论证同构；且赢家判定最终仍依赖唯一插入这一原子事实（C2 现成提供） |

---

## 3. 修订后协议（R1 §3 的增量 spec）

### 3.1 SEM migration 0006（修订 R1 版）

```sql
-- migration 0006（占位号；单迁移单部署单元，取代 R1 版仅 1 列的 0006 提案）
ALTER TABLE inbox ADD COLUMN cancelled_at TIMESTAMPTZ;
CREATE UNIQUE INDEX inbox_execution_id_unique ON inbox (execution_id);
-- cancelled_at IS NULL = 受理行（现状不变）；NOT NULL = 取消墓碑（终态）。
-- C1（request_id PK）与 C2（execution_id 唯一索引）共同定义：
--   每个请求行占一个键位 + 一个执行位；墓碑占位即封栅。
```

- 建索引即迁移检查（§2.1）；失败 = 存在非协议数据，门禁生效，无数据修复路径。
- **不设物理外键** `inbox.execution_id → execution.execution_id`：受理路径插入序为 inbox 先、execution 后（同事务），IMMEDIATE FK 会拒绝合法序列；DEFERRABLE 无正确性增益（原子性已由同事务保证）。逻辑关联 = 同事务原子创建 + 值相等（形态复核 = R2-OPEN-2）。

### 3.2 submit handler 冲突分支（全 spec，取代 R1 §3.3 的 submit 修订段）

```text
tx:
  INSERT INTO inbox (request_id, message_id, execution_id)
    VALUES ($K, $msg, $E)
    ON CONFLICT DO NOTHING          -- 无仲裁器：C1/C2 冲突都安静吞掉，23505 永不冒泡
    RETURNING true;
  IF inserted:                      -- 同事务同时赢得键位与执行位
    execution 存在性门（现状 :194）→ 无则 INSERT execution（现状 :201）
    COMMIT → 202 Accepted
  ELSE:                             -- 撞 C1 或 C2，归因判别
    row := SELECT request_id, execution_id, cancelled_at FROM inbox WHERE request_id = $K;
    IF row 存在:                    -- 键位冲突（同值行：C1/C2 同条目，归因到键分支）
      IF row.execution_id ≠ $E:            COMMIT; → 409 REQUEST_EXECUTION_MISMATCH
      ELIF row.cancelled_at IS NOT NULL:   COMMIT; → 409 REQUEST_CANCELLED   -- R1 语义
      ELSE:                                COMMIT; → 202 Duplicate          -- 020 语义不变
    ELSE:                           -- 执行位冲突（异键同 E；键位空闲）
      row2 := SELECT ... WHERE execution_id = $E;   -- 必命中（冲突等待已保证胜者已提交）
      IF row2.cancelled_at IS NOT NULL → 409 REQUEST_CANCELLED
      ELSE                            → 409 EXECUTION_ALREADY_REQUESTED
```

要点：

- **arbiter-less `ON CONFLICT DO NOTHING`** 覆盖全部唯一域，异常路径零 23505 处理；冲突归因由两次 SELECT 完成（先键位后执行位）。
- 同键同 E 异 prompt 载荷 → 仍 Duplicate 202（020 O-1 域；**本设计显式不扩展 prompt 比对范围**）。
- 全部 409 走同一事务回滚路径，无部分状态；不触碰 execution。

### 3.3 cancel handler 冲突分支（对 R1 §3.3 的补充归因）

R1 版 cancel 事务骨架不变（墓碑 INSERT ON CONFLICT DO NOTHING → 胜出 tombstoned / 冲突读行）。R2 补充冲突归因（与 submit 对称）：

```text
  ELSE（冲突）:
    row := SELECT ... WHERE request_id = $K;
    IF row 不存在:                     -- 执行位冲突（异键行占 E：受理行或墓碑行）
      row := SELECT ... WHERE execution_id = $E;
    IF row.cancelled_at IS NOT NULL → 202 { outcome: tombstoned }（echo）
    ELIF row.execution_id ≠ $E      → 409 REQUEST_EXECUTION_MISMATCH（防御分支，ai-pm 不可达）
    ELSE → 共享 request_release 既有释放逻辑（R1 S3 不变：FOR UPDATE execution →
           echo disposition / fencing 409 / 412）→ 202 { outcome: released, ... }
```

- cancel 对 E 的收敛性（无论调用方携带哪个键）：墓碑 → echo；受理行 → 释放路径。**键只影响判别路径，不影响终态。**
- 墓碑行的 `execution_id` 列由此获得精确语义：**占位值 = 封栅目标**（AI-PM 恒传 run 主键，R1 §3.1 不变）。

### 3.4 错误码与 AI-PM 映射（修订 R1 §4.1/§4.3）

| SEM 409 码 | 触发 | AI-PM Port 映射 | 处置（Δ2 既有分类，零新增行为） |
|---|---|---|---|
| `REQUEST_CANCELLED`（R1 已定） | 键位/执行位命中墓碑 | `Rejected` | 永久类首遇终态（R1 §4.3 行保持） |
| `EXECUTION_ALREADY_REQUESTED`（新） | C2 冲突且冲突行为受理行 | `IdempotencyConflict` | 永久类首遇终态，reason `sem_idempotency_conflict`（019 §7.2 既有行**活性化**） |
| `REQUEST_EXECUTION_MISMATCH`（新） | 同键 payload E ≠ 台账行 E（submit/cancel 同规则） | `IdempotencyConflict` | 同上 |

- 三码均 class=Protocol、retryable=false；最终命名 = R2-OPEN-1。
- 020 结论修订：「submit 永不 409、IdempotencyConflict 死代码」→「submit 在三个协议错误域产生 409；IdempotencyConflict 映射面活性化」。020 核心发现（无 payload 比对、同键异载荷 Duplicate 静默）**不变**。
- 019 §7.2 中 IdempotencyConflict「当前服务端永不产生 / 不可能事件」措辞 →「R2 后协议可达，仅由调用方键纪律破坏触发；处置不变（首遇终态 + 人工排查）」。

### 3.5 accepted_at 对墓碑行的语义（任务书 §4 问项）

- `accepted_at TIMESTAMPTZ NOT NULL DEFAULT now()` 保持；语义**重定义**为「该请求行进入台账的线性化时刻」——受理行上 = 受理时刻（现状不变）；墓碑行上 = 墓碑建立时刻（取消请求的线性化点）。
- 消费规则：任何读者必须先读 `cancelled_at` 判别行形态，再解释 `accepted_at`；墓碑行的 `accepted_at` **不得**被解读为「曾被受理」。
- 字段名不改：greenfield 下改名允许，但 `ExecutionAcceptanceEnvelope.accepted_at` 只在 submit 路径回显、cancel 响应用 outcome 字段（R1 §3.3），改名无消费者收益 → 避免 protocol 扰动。

---

## 4. 线性化点与 R2 安全定理

### 4.1 线性化点（扩展 R1 §3.4，不重新设计）

**线性化点不变：inbox 行插入的提交全序。** R2 扩展其效力域：

- R1：该全序定义 request_id 的语义（键域）。
- R2：C2 使同一次行插入**同时**确立 execution_id 的占位（执行域）。每个 inbox 行（受理或墓碑）在提交瞬间一次性、原子地定义两个域——仍是单一线性化点，不是两个。
- 锁序论证扩展：全部事务保持 inbox → execution 单向访问序（submit：inbox INSERT 裁决完才触 execution；cancel：冲突归因完才 FOR UPDATE execution）。inbox 阶段的等待只发生在唯一索引条目上，任意两事务至多共享一个条目（同键 → C1 条目；同 E → C2 条目），单资源竞争无环；execution 阶段发生等待时本事务已无未决 inbox 等待 → 全局无死锁（R1 §3.4 锁序结论保持并覆盖 C2 等待边）。

### 4.2 R2 安全定理（execution 域终局性，无条件）

> **定理**：若 AI-PM 收到 `outcome: tombstoned`（键 K，执行 E）响应并据此写 `sem_released_at`，则 execution_id = E 的 execution 行现在不存在，且未来任何时刻都不可能存在。

证明：

1. tombstoned 响应仅在墓碑事务提交后生成（响应因果含提交；R1 ① 不变）。
2. 墓碑行 (K,E) 得以插入并提交 ⇒ 在其唯一索引插入权确立时，inbox 中不存在 execution_id = E 的任何行（否则 C2 冲突 → 走 §3.3 归因分支，结果为 echo 或 released，不产生 tombstoned）。受理行与 execution 行同事务原子创建（G3）且全仓无删除路径（E4）⇒ 该时刻 execution E 不存在。
3. 未来任何 submit(K',E)（K' 任意，含 K'=K）：inbox INSERT 撞 C2（墓碑占位）→ DO NOTHING 空返回 → 归因分支读到墓碑 → 409 `REQUEST_CANCELLED`，事务回滚，不触达 execution 插入点。∎

对照 R1 版定理：

| 维度 | R1 版 | R2 版 |
|---|---|---|
| 结论域 | request_id「对应的」execution（键域转述） | execution_id 本域（AI-PM 终局决策实际引用的标识） |
| 证明第③步 | 只封同键 submit | 封任意键 submit（C2 栅栏） |
| 前提 | 隐含 P\*（未声明未证明） | 无调用方前提，仅 DB 约束 + 事务语义 |

R1 版定理在「同键域」内作为引理仍真（其①③对 K'=K1 成立），但结论不足以支撑 AI-PM 终局决策——由本定理**取代**。

**对称定理（释放终局性）**：R1 §3.4 原文保持不变——`outcome: released` / release disposition / 快照 `release_requested` 同样只在相应事务提交后生成，execution 一经释放不可复活（E4/E5）。

**推论（恰好一个执行）**：任意交错下，execution_id = E 至多创建一条 execution 行。创建点唯一（G3，submit 新键分支）且要求同事务赢得 C1+C2；C2 在每个提交历史中恰允许一行占位 E；占领者要么受理（创建 execution 恰一次，C3 兜底）要么墓碑（此后无人可达创建点）。∎

### 4.3 不变量增补（R1 §3.5 之上）

| # | 不变量 | 机制 |
|---|---|---|
| R2-I1 | execution_id 全域唯一占位：inbox 中每个 E 至多一行；受理行 ⇒ execution(E) 原子共存，墓碑行 ⇒ execution(E) 不存在 | C2 + 同事务创建 + 无删除（E4）+ §4.2 |
| R2-I2 | 墓碑对任意键封栅：墓碑建立后，任何 request_id 的同 E submit 一律 409，无创建路径 | C2 + §3.2 归因 + §4.2 第3步 |
| R2-I3 | 异键同 E 是协议错误且被约束前置拦截：不靠 handler 纪律，靠唯一索引 | C2 + §3.2/§3.3 |
| R1-I1/I2 | NotFound 非终局 / 终局正证据因果性 | 不变（R1 §3.5） |
| 原 I1–I10 | 019 全部 | 不变 |

---

## 5. 数据模型与协议要求逐项（任务书 §4）

| 问项 | 裁决 |
|---|---|
| request_id ↔ execution_id 基数 | **已确立行上严格 1:1**：每个 inbox 行恰携带一对 (K,E)；C1+C2 使两侧各自全局唯一 → 行集是键集与执行集之间的单射双射。absent 域无约束。同键异 E 与异键同 E 都是协议错误（409） |
| inbox ↔ execution 关联约束 | 逻辑关联：同事务原子创建 + execution_id 值相等 + 无删除路径（E4）。无物理 FK（§3.1） |
| 墓碑是否占用 execution_id | **是**。C2 全量唯一索引（非 partial）——墓碑行占 E 的唯一执行位，封栅的物理载体（§2.3 partial 方案错误性） |
| 墓碑能否阻止其他 request_id 使用同一 E | **能**：任何键的同 E submit 撞 C2 → 409 REQUEST_CANCELLED（§4.2 第3步）；异键 cancel 撞 C2 → echo tombstoned。键只影响判别路径，不影响封栅力 |
| 异键同 E 是否协议错误 | **是**（S4/S6/S7 → 409 `EXECUTION_ALREADY_REQUESTED`）。理由：执行身份 = run 主键是调用方自有标识，双键声明同一执行恒为调用方错误；202 Accepted 静默会发放第二张受理回执并掩盖键纪律破坏（020 O-1 同型静默分歧）。契约变更 greenfield 无兼容负担（AGENTS 规则 1） |
| 旧数据迁移策略 | 无（AGENTS 规则 1：无存量数据）。单 migration 0006 = 1 列 + 1 唯一索引；建索引即检查、失败即门禁；无回填/双写/修复路径 |
| accepted_at 对墓碑行语义 | 行进入台账的线性化时刻（§3.5）；消费必先读 cancelled_at |

---

## 6. 并发证明（任务书 §3 八场景）

通用裁决机制（每场景复用，不重复论证）：

- **仲裁约束**：C1（键位条目）/ C2（执行位条目）/ C3（execution PK）。inbox 插入用 arbiter-less ON CONFLICT → 冲突永不以异常冒泡，空返回即冲突信号。
- **胜者判定**：PG 唯一索引插入等待语义——先确立条目且提交的事务定义占位；后到者等待前序事务出清（commit → 冲突归因路径 / abort → 自行胜出）。
- **失败方读取**：READ COMMITTED 冲突等待保证其后续 SELECT 读到**已提交**胜者行。
- **第二 execution**：唯一创建点 = submit inserted 分支（G3）；该分支要求同事务赢得 C1+C2 → 每历史至多一次（§4.2 推论）。

### 6.1 八场景判定表（六问逐列）

| # | 场景 | 仲裁约束 | 胜者事务 | 失败方读取 | HTTP/API | 第二 execution？ | AI-PM 可安全写 `sem_released_at`？ |
|---|---|---|---|---|---|---|---|
| S1 | K1 submit(E) 先提交，K2 cancel(E) 后提交 | cancel INSERT 撞 C1（K2=K1）或 C2（K2≠K1，受理行占 E） | K1 submit（历史事实） | §3.3 归因 → 受理行 | cancel → 释放路径：202 released + disposition（或 409/412 fencing，E3 既有） | 否 | 是：凭 disposition 正证据终局 |
| S2 | K2 cancel(E) 先提交（墓碑），K1 submit(E) 后提交 | submit INSERT 撞 C2（墓碑占 E；K1=K2 时同时撞 C1） | cancel | §3.2 归因 → 墓碑行 | submit → 409 REQUEST_CANCELLED | 否（创建点不可达） | 是：已凭 tombstoned 终局；迟到 submit 零副作用 |
| S3 | K1 submit(E) ∥ K2 cancel(E) 并发（含 K2=K1） | C2（或 C1）条目单资源竞争，先提交者胜 | submit 胜 → S1 收尾；cancel 胜 → S2 收尾 | 胜者已提交行（冲突等待语义） | 两序分别 202 released / 409 REQUEST_CANCELLED | 否 | 是：两序皆正证据（disposition 或 tombstone），收敛 |
| S4 | K1 submit(E) ∥ K2 submit(E) 并发（K1≠K2） | C2 条目 | 先提交者（创建 execution E） | §3.2 归因 → 受理行 | 胜者 202 Accepted；败者 409 EXECUTION_ALREADY_REQUESTED | 否（败者不达创建点；C3 兜底） | 不涉终局；若败者属 ai-pm（键纪律破坏才可达）→ IdempotencyConflict 永久类终态 |
| S5 | K1 tombstone(E) ∥ K2 submit(E) 并发 | C2 条目 | tombstone 胜 → S2；submit 胜 → tombstone INSERT 归因受理行 → 释放路径（S1 形态） | 同 S1/S2 | 409 REQUEST_CANCELLED 或 202 released | 否 | 是：tombstone 或 disposition，皆正证据 |
| S6 | execution E 已存在，新键 K2 submit(E) | C2（历史受理行占 E） | 历史受理事务 | §3.2 归因 → 受理行 | 409 EXECUTION_ALREADY_REQUESTED | 否 | 是：该 Run 终局义务不受影响（防御面；ai-pm 正常路径不发此请求） |
| S7 | execution E 已释放，异键 K2 submit(E) | C2 前置拦截（先于 E5 存在性门） | 历史受理事务 | 同 S6 | 409 EXECUTION_ALREADY_REQUESTED（现状 202 Accepted 废除） | 否（E4/E5 复活禁止 + C2 前置） | 是：已终局 Run 不变 |
| S8 | Worker 任意网络响应窗口崩溃 | 见 §6.2 分窗口 | — | — | — | 否 | 是：终局只能由正证据触发；证据后崩溃 → 扫表重入幂等重取 |

### 6.2 S8 三窗口展开

| 窗口 | 恢复路径 | 终局保证 |
|---|---|---|
| (a) submit 发出后、响应处理前 | K+快照已持久化（D1）→ 恢复同键重试：SEM 已提交 → Duplicate 202（020）；已墓碑 → 409 REQUEST_CANCELLED（S2）；SEM 未收到 → 正常首提 | 受理或拒绝皆确定；无第二 execution |
| (b) cancel 发出后、响应处理前 | 重试 cancel：墓碑已建 → echo tombstoned；释放已提交 → echo disposition；两者皆未提交（事务随连接死亡回滚）→ 按 S3/S5 重新仲裁 | 幂等收敛；证据响应后崩溃 → 扫表重入（`sem_released_at` 未写）重取 |
| (c) 正证据收到后、`mark_sem_released` 前 | 重启后候选仍在 → 重走 cancel_request → echo → 终局恰一次（条件 UPDATE 幂等，R1 §6.3 保持） | 恰一次写入 |

### 6.3 附加判定（同键异 E——任务书八场景外的协议完整性补充）

| 场景 | 仲裁 | 结果 |
|---|---|---|
| submit(K1,E2)，台账已有 (K1,E1) | C1（键位条目） | 409 REQUEST_EXECUTION_MISMATCH（§3.2；废除现状静默 Duplicate）。键位与执行位的 1:1 由此双向闭合 |

---

## 7. 测试计划（任务书 §5）

载体与纪律：**真 PostgreSQL**（禁 Mock-only）；确定性交错靠**数据库锁控制**（受控事务持唯一索引条目 + 提交/回滚决策点），结果断言不依赖时序；**禁止 sleep**。遵守 AGENTS 规则 3（`127.0.0.1`）与规则 6；smark-sem 侧用例在其自仓测试基建执行（测试职责边界：各仓各管）。

### 7.1 [SEM-IMPL-PG] smark-sem 侧（实现前置，不在本任务实施）

确定性机制模板（全用例共用）：

```text
受控事务 T1（测试代码直驱 handler 同款语句序列）：
  BEGIN; INSERT inbox ...; [INSERT execution ...];   -- 持唯一索引条目，不提交
并发方 F：真实 submit/cancel handler 调用（HTTP 或 handler 直调）
  —— F 在 T1 未决期间必然阻塞于唯一索引等待（PG 保证）；不 await、不轮询
T1 决策点：COMMIT 或 ROLLBACK（参数化两分支）
await F → 断言确定性结果
配套防漂移断言：handler SQL 含 arbiter-less ON CONFLICT（文本断言，防实现回退到带仲裁器写法）
```

| # | 用例 | 任务书 §5 对应证明 |
|---|---|---|
| P1 | 双真实并发 submit(K1,E)/(K2,E) × N 轮（无受控事务，不变量式）：每轮恰一 202 Accepted + 恰一 409 EXECUTION_ALREADY_REQUESTED；两序（任一先提交）皆满足收尾不变量 | 「同一 execution_id 最多创建一条有效 execution」+「最多绑定一个有效 request_id」 |
| P2 | 受控事务占 (K1,E)（inbox+execution）→ COMMIT → handler submit(K2,E) → 409 EXECUTION_ALREADY_REQUESTED | 同上（确定性 S6/S4 败者分支） |
| P3 | 受控事务占位 → ROLLBACK → handler submit(K2,E) → 202 Accepted（败者自行胜出分支） | 交错收敛性（S4 abort 分支） |
| P4 | 先提交墓碑 (K1,E) → handler submit(K2,E) → 409 REQUEST_CANCELLED，且 `SELECT count(*) FROM execution WHERE execution_id=E` = 0 | 「墓碑建立后，不允许其他 request_id 绕过墓碑创建 execution」 |
| P5 | 先提交受理 (K1,E) → handler cancel(K2,E) → 202 released + disposition；重复 cancel → echo | submit/cancel 顺序收敛（S1）+ cancel 幂等 |
| P6 | 同键 submit × cancel 双连接并发（受控事务持 C1 条目）→ 两分支断言（COMMIT → 冲突方走释放路径；ROLLBACK → 冲突方胜出） | S3 的 K2=K1 形态 |
| P7 | 同键异 E：受理 (K1,E1) 后 submit(K1,E2) → 409 REQUEST_EXECUTION_MISMATCH | 1:1 双向闭合（§6.3） |
| P8 | 墓碑后同键 submit → 409 REQUEST_CANCELLED；重复 cancel → tombstoned echo | R1 [SEM-IMPL] 套件沿用（真 PG 版） |
| P9 | fresh DB 迁移链 0001..0006 应用 + 断言 `inbox_execution_id_unique` 存在 + 直插重复 E 被 23505 拒 | 「迁移后的历史数据满足约束」（greenfield：fresh 库即全量历史） |
| P10 | 双真实并发 cancel(K1,E)/(K2,E)（E 无人占位）→ 恰一新建墓碑 + 一 echo；inbox 中 E 恰一行 | 封栅建立竞争收敛（S5 变体） |

统一收尾不变量断言（每用例后执行）：

- INV-1：`execution` 中 E ≤ 1 行；INV-2：`inbox` 中 E ≤ 1 行；
- INV-3：行形态一致性——受理行 ⇒ execution(E) 存在；墓碑行 ⇒ execution(E) 不存在。

### 7.2 AI-PM 侧（本仓；R1 §9 T-R1..R10 套件全部保持，R2 增量三例）

| # | 场景 | 注入 | 断言 |
|---|---|---|---|
| T-R2-A | adapter 映射 | wire 层 409 `EXECUTION_ALREADY_REQUESTED` / `REQUEST_EXECUTION_MISMATCH` | → `SemPortError::IdempotencyConflict`（A23 压平表扩两行） |
| T-R2-B | dispatch 收 IdempotencyConflict | Mock port 返回该错误 | 永久类首遇终态（019 Δ2 既有路径），reason `sem_idempotency_conflict`；`sem_submit_attempts` 不增长 |
| T-R2-C | 扫表 cancel_request 返回 Released(d) | Mock：get 404 → cancel_request 命中异键受理行（防御分支） | disposition 终局（R1 §4.2 Released 分支显式用例化） |

反向验证：P4 在无 C2 索引的 schema 上必须红（submit(K2,E) 成功创建 execution）——证明测试真实命中域缺口。

---

## 8. 对既有文档的修订清单

| 文档 | 位置 | 修订 |
|---|---|---|
| R1 报告 §3.1 | 「不新增唯一索引」 | **撤回**（本设计 §3.1） |
| R1 报告 §3.2 | 状态表 absent 行 | 出边增注：→ accepted / cancelled 均占执行位 |
| R1 报告 §3.3 | submit/cancel handler 修订段 | 由本设计 §3.2/§3.3 全 spec 取代（骨架不变，冲突归因扩展） |
| R1 报告 §3.4 | 线性化点声明 + 安全定理 | 线性化点保留、效力域扩展（§4.1）；**安全定理由 R2 版取代**（§4.2）；对称定理不变 |
| R1 报告 §3.5 | R1-I1/I2 | 保持；新增 R2-I1..I3（§4.3） |
| R1 报告 §4.1 | Port/Adapter 面 | 补充：IdempotencyConflict 活性化，零新增 Port 变体（本设计 §3.4） |
| R1 报告 §6.1 | 「execution 已释放后重复请求」行 | 异键 submit 结果 202 → 409 EXECUTION_ALREADY_REQUESTED |
| R1 报告 §8.1 | migration 0006 提案 | 修订为 1 列 + 1 唯一索引；submit 行为行补三码；新端点行为行补冲突归因 |
| R1 报告 §9 | [SEM-IMPL] 清单 | 由本设计 §7.1 P1..P10 细化取代（原 6 项全被覆盖） |
| R1 报告 §10 | R1-OPEN-2 / R1-OPEN-3 | R1-OPEN-2 扩为三码（并入 R2-OPEN-1）；R1-OPEN-3 墓碑形态**定案** = cancelled_at 列 + C2 唯一索引 |
| 019 报告 §7.2 | IdempotencyConflict「不可能事件」措辞 | 改「协议可达（R2 后），仅键纪律破坏触发；处置不变」 |
| 020 报告 | 「409 未实现 = IdempotencyConflict 死代码」 | 标注「R2 后活性化」（020 核心发现不变） |

---

## 9. OPEN 决策清单

| # | 决策 | 推荐 |
|---|---|---|
| R2-OPEN-1 | 三个 409 码最终命名与 class 复核（`REQUEST_CANCELLED` / `EXECUTION_ALREADY_REQUESTED` / `REQUEST_EXECUTION_MISMATCH`） | 采纳建议值；SEM 协议评审定 |
| R2-OPEN-2 | inbox↔execution 物理关联形态（逻辑关联 vs DEFERRABLE FK） | 逻辑关联（§3.1）；SEM 实施评审可复核 |
| R2-OPEN-3 | 同键异 E 的 409 归属（并入本修订 vs 留给 020 O-1 载荷比对域一并处理） | **并入**（1:1 双向闭合缺一不可；prompt 体比对仍留 020 域） |
| R1-OPEN-1/4/5/6 | 路由域 / 清理同寿 / 过渡期 C 先行 / reason_code 细分 | 维持 R1 推荐不变 |
| R1-OPEN-2 | （被 R2-OPEN-1 扩展） | — |
| R1-OPEN-3 | （**关闭**）墓碑形态 = cancelled_at 列 + C2 唯一索引 | 已定案 |
| 019 OPEN-1..7 | 维持 019 §15 推荐不变 | 不变 |

---

## 10. 验收标准对照（任务书 §6）

任务书门禁：「只有在数据库约束、事务语义和并发测试共同证明 request_id 与 execution_id 的唯一对应关系后，才能将 R1 的安全定理标记为成立。」

| 支柱 | 本设计交付 | 状态 |
|---|---|---|
| 数据库约束 | C2 唯一索引（§3.1）+ C1/C3 现状 | 设计定案；实现前置 |
| 事务语义 | submit/cancel 冲突分支全 spec + 单事务回滚路径（§3.2/§3.3）+ 无死锁锁序（§4.1） | 设计定案；实现前置 |
| 并发测试 | [SEM-IMPL-PG] P1..P10 + 不变量断言 + 反向验证（§7.1）；AI-PM T-R2-A..C（§7.2） | 设计定案；实现前置 |
| 唯一对应关系证明 | 基数 1:1 + 封栅 + 恰一执行推论（§4.2/§4.3、§5） | **本报告给出（协议+约束层证明完成）** |
| R1 安全定理标记 | R1 版被 R2 版取代（§4.2）；**「标记成立」的实现门禁 = §7 套件全绿 + migration 0006 落地** | 待实现 Task |

Verdict `DESIGN_COMPLETE_WITH_OPEN_DECISIONS`：保留 OPEN 全为命名/关联形态/范围归并项，无正确性阻塞项。

## 11. 边界（不在本设计范围）

- SEM/SDK/协议任何代码实现与 migration 执行（实现前置，另派 Task）；**smark-sem 仓零改动**（只读）。
- prompt 体级别的载荷比对（020 O-1 域；R2-OPEN-3 显式留界）。
- 执行中 Run 停止治理（019 D5 域）；R1 §12 其余边界全部保持。
- 实现后 `IdempotencyConflict` Port 变体 doc 注释措辞微调（实现 Task 顺手项）。
