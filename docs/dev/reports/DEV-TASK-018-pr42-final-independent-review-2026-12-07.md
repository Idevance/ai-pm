# DEV-TASK-018 — PR #42 冲突解决后最终独立审查报告

- 观察时间：2026-12-07
- 仓库：`luqizheng/ai-pm`（github 权威远端）
- 任务书：`docs/dev/tasks/DEV-TASK-018-pr42-final-merge-review.md`（@`69e50e39`）
- 审查方法：独立 worktree 双检出（review 分支 + 固定 HEAD 分离检出），Git 祖先/双向 diff/源码/测试/CI 全部独立取证，不以冲突解决报告为依据
- 交付状态：见 §12（FINAL_REVIEW_COMPLETE_PENDING_HUMAN_MERGE_DECISION）

## 1. PR 元数据（API 实测）

| 项 | 值 |
|---|---|
| PR #42 | OPEN / Draft |
| head | `4fe0121527e2482d40f66b445902a050bc04b676`（**与任务书固定审查 HEAD 一致**） |
| base | `master`（github 实测 tip=`8e8e22af`，与任务书一致） |
| mergeable | `MERGEABLE` / mergeStateStatus=`UNSTABLE`（UNSTABLE 仅反映存量 CI 基线，见 §9） |

## 2. Merge commit 与祖先核验

| 项 | 值 |
|---|---|
| merge commit | `623f02ca2ecc059092706d20d74258026f69807b` |
| 双亲 | **first parent=`b4827d13c493c2362bac18b0100521ab0a135ff1`，second parent=`8e8e22af409b7d5e1d1471dd32220bc508887b5b`（与任务书 §2.2 精确一致）** |
| 历史形态 | 普通 two-parent merge，非改写：`git rev-list b4827d13..4fe01215` 仅含 merge+docs 两个新提交，b4827d13 与 8e8e22af 均为 4fe01215 祖先，PR 分支线性增量为 2 commits |
| docs commit `4fe01215` | 仅 2 文件：冲突解决报告（新增 77 行）+ `docs/dev/reports/README.md` 索引（+2） |

## 3. 审查 worktree 与干净状态

- review worktree：`ai-pm-dt18-wt` @ `review/dev-task-018-pr42-final-merge-review`（69e50e39 = master + 任务书 2 docs commits），与实现/冲突解决 worktree（ai-pm-dt16-wt 等）完全独立
- 固定 HEAD 检出：`ai-pm-dt18-head-wt` detached @ `4fe01215`，`git status --short` 干净，全部源码/测试/测试执行均在此树上进行

## 4. First-parent delta（b4827d13 → 623f02ca）：merge 向已审查 PR 头引入了什么

5 文件 +184/−3，**全部为 master 侧 docs**：EV-TASK-007 报告/任务文档（新增 2 件）、`docs/dev/tasks/DEV-TASK-001-current-state-discovery.md`（+14/−3）、两个 README 索引。**零源码/零测试/零 migration/零 workflow**。

## 5. Second-parent delta（8e8e22af → 4fe01215）：PR #42 相对 master 贡献了什么

| 文件 | 变化 | 评估 |
|---|---|---|
| `src/run_dispatch/claim.rs` | +4（见 §6.1 逐条） | F-02 fence 修复本体 |
| `src/run_dispatch/sem_dispatch.rs` | +6−3 | 预留持久化+受理绑定（见 §6.2/6.3） |
| `tests/sem_dispatch.rs` | 135 行改写 | 见 §7 |
| docs ×5 | DEV-TASK-016 报告/任务/索引 + 冲突解决报告/索引 | 纯文档 |

**关键判据：`git diff b4827d13 4fe01215 -- crates/ migrations/ .github/ Cargo.toml Cargo.lock` 为空** —— 最终 HEAD 的生产实现、迁移、CI workflow、依赖锁文件与 DEV-TASK-017 已审查的 `b4827d13` 逐字节一致；DEV-TASK-017 全部源码级结论原样携带至最终 HEAD。

## 6. F-02 生产不变量核验矩阵（最终树逐行取证）

| # | 不变量 | 证据（固定 HEAD 源码） | 判定 |
|---|---|---|---|
| 6.1 | 四处 claim fence | `claim.rs` L349/L368（两个候选发现查询）+ L449（`claim_core_in_project` Model A 锁定重查）/L468（Model B 锁定重查）均含 `AND r.sem_request_id IS NULL`，且四处均位于 `(executor_kind IS NULL OR <> 'sem')` 与 queued/lease 过期条件同一 WHERE 内 | PASS |
| 6.2 | 预留先持久化、网络调用在事务外 | `sem_dispatch.rs` ⑤ 段：首提生成并以 `WHERE id=$1 AND sem_request_id IS NULL` 守卫写键后 `tx.commit()`，⑥ 段 `submit_execution` 在事务外 | PASS |
| 6.3 | 受理绑定同一持久化 request_id | `sem_dispatch.rs` ⑦ 段：`UPDATE ... SET executor_kind='sem' WHERE id=$1 AND project_id=$2 AND sem_request_id=$3 AND executor_kind IS NULL` | PASS |
| 6.4 | 提交失败保留 request_id | ⑥ 段 Err 分支仅 warn 日志 + `return Ok(false)`，不清键；⑤ 段已有键则复用 | PASS |
| 6.5 | 无新领取旁路 | 领取面只有两条 SQL 链（claim_core 两查询组），发现+锁定重查均 fenced；lease 写入（claim.rs L938）仅发生在两段 fence 之后，且有 transition guard；master 未触碰 `src/`，合并不可能引入新旁路 | PASS |
| 6.6 | 锁序与事务边界 | L423/L453/L472/L532 `FOR UPDATE`（OF r SKIP LOCKED）结构未变（源码逐字节一致），DEV-TASK-017 锁序结论直接携带 | PASS |

## 7. 回归测试完整性核验（最终树 `tests/sem_dispatch.rs`）

| # | 要求 | 证据 | 判定 |
|---|---|---|---|
| 7.1 | Model A/B 断言领取被拒 | L612 `model_a_cannot_claim_run_while_sem_submit_is_blocked`、L617 `model_b_cannot_claim_run_...`；Model B→`claim_once`→None（L503）、Model A→`claim_task_run`→`RunAlreadyClaimed`（L515） | PASS |
| 7.2 | 确定性同步无 sleep | 全文件 `sleep`/`time::` 零命中（唯一命中为注释「without sleeps」）；oneshot ×6（started/release 双通道）；窗口由 oneshot 信号持有 | PASS |
| 7.3 | 拒绝期零副作用断言 | reserved_status=`queued`（L535）、lease_owner=None（L538）、lease_generation=0（L539）、无 lease_expiry（L540）、Task 保持 `ready`（L548）、claim audit=0（L558）、claim event=0（L567） | PASS |
| 7.4 | 受理恰好一次 | 放行后 submitted=1（L573）、final `queued`+executor=`sem`（L587-588）、sem_audit=1（L599）、sem_event=1（L608） | PASS |
| 7.5 | 重试保留期双面 fence | 重试测试 L234 `claim_once`→None + L237 `RunAlreadyClaimed` | PASS |
| 7.6 | master 侧内容无静默丢失 | master 版本=同脚手架的 bug 固化断言；最终树为结构严格超集（BlockingSemPort/oneshot/seed 结构全保留，helper 改名 `assert_claim_blocked_during_sem_submit`、seed 键 SEM-RACE→SEM-FENCE、断言反转）；master docs（EV-TASK-007 ×2、DEV-TASK-001、README 索引）在最终树 `git cat-file -e` 全部存在 | PASS |

## 8. 测试执行（真实 PostgreSQL）

- 环境：真实 PostgreSQL（本机 Docker `aipm-dev-postgres`，内网开发实例 127.0.0.1:16433 端口映射；凭据不展开）；sqlx::test 迁移链建库
- 固定 HEAD `4fe01215` 检出树上执行：

```
cargo test -p pm-application --test sem_dispatch   → 6 passed / 0 failed（0.52s）
cargo test -p pm-application --test run_dispatch   → 33 passed / 0 failed（1.45s）
```

两条目标全部通过（EXIT=0），与 DEV-TASK-016/017 验证基线计数一致；其中含 Model A/B `cannot_claim` fence 测试、submit 失败重试测试与确定性 oneshot 同步路径。

## 9. CI（GitHub Actions「PA-08 Registry Portability」）与基线比较

| HEAD | run | 结果 | 失败/skip job 集 |
|---|---|---|---|
| master `8e8e22af` | — | failure | windows-mirror-lock、linux-test-archive、public-registry-build、Linux workspace doctests = failure；Linux full tests shard = skipped |
| `b4827d13`（017 审查基线） | 47737195912 | failure | 同 master，逐一致 |
| `623f02ca`（merge commit） | 47740649432 | failure | 同 master，逐一致 |
| `4fe01215`（最终 HEAD） | 47742415724 | failure | windows-mirror-lock、linux-test-archive、public-registry-build、Linux workspace doctests = failure；Linux full tests shard = skipped —— **与 master 基线及全部先前 PR run 逐一致，零新增失败** |

存量失败均为历史 registry/mirror 基础设施问题（与本次 diff 无关）。**明确声明：skipped 的 Linux full tests（PostgreSQL 分片）不作为通过计入**；PR 代码路径的数据库级验证由 §8 本地真实 PostgreSQL 测试承担。

## 10. DEV-TASK-017 后续项逐项复核（固定 HEAD 源码取证）

| 项 | 定义（017 报告 §7） | 最终树复核 | 处置 |
|---|---|---|---|
| F-017-1（P3） | 保留 Run 不可取消（`run_executor.rs` 取消门禁：`queued` 仅 `executor_kind='sem'` 可取消）+ 提交失败不递增 attempts/无退避上限 | 门禁逻辑原样（queued∧executor=sem 才可取消→保留 Run 仍 409）；submit Err 分支仍无 attempts 递增 | 维持后续项，未被修复也未被改变 |
| F-017-2（P3） | 任务离开 ready 后保留 Run 成僵尸行（dispatch JOIN `t.status='ready'` 排除 + fence 使 task_terminal 取消分支不可达 + REST 拒绝） | `sem_dispatch.rs:50` JOIN 条件原样；`claim.rs:563` task_terminal 分支原样 | 维持后续项 |
| F-017-3（P3） | in-flight cancellation 无确定性测试 | 测试目录 grep 无对应覆盖（仅无关命名命中） | 维持后续项 |
| F-017-4（P3 流程） | 分支 4/5 commits 缺 `[AI-PM:DEV-TASK-016]` 前缀 | `git log 8b3cdf4e..b4827d13` 逐条核对，4/5 缺前缀属实；按规范不改写历史；后续 commits（merge/docs）均带 MERGE-FIX 前缀 | 维持历史事实，不处理 |
| O-1（观察项） | 同键重试 + 载荷变化可能构成 SEM 端永久幂等冲突（跨仓语义，ai-pm 未验证） | prompt 仍每轮由 task title/description 现建（`sem_dispatch.rs:214-219`）；`IdempotencyConflict` 变体在位（`sem_execution.rs:114`） | 维持观察项，仍需跨仓确认 |

**冲突解决与上述项的交互：无新增交互** —— 生产代码逐字节一致（§5 判据），测试改动仅强化拒绝/受理断言，不触及取消门禁、JOIN 条件或幂等语义。

## 11. 发现清单

| 项 | 级别 | 证据 | 说明 |
|---|---|---|---|
| F-017-1/2/3 + O-1 维持 | P3×3 + 观察项（继承，非新增） | §10 | 全部为保留机制存量 liveness/跨仓语义问题，与本合并无关 |
| 无新增发现 | — | §2–§9 全部核验通过 | merge 祖先、双向 diff、F-02 六项不变量、测试六项完整性均 PASS |

## 12. 最终结论

**APPROVED_WITH_FOLLOW_UP**

- 冲突解决合并精确达成其声明目标：最终 HEAD 的生产实现与 DEV-TASK-017 已审查的 `b4827d13` 逐字节一致，master 侧无功能损失（唯一取舍=两个 bug 固化断言测试被两个修复验证测试有意取代，依据任务书 §4 保护语义，DEV-TASK-016 冲突报告已如实记录）。
- 本地真实 PostgreSQL 集成测试与 CI 基线均无新增偏离。
- F-017-1/2/3 与 O-1 继续作为独立后续项存在（维持 017 处置建议：合并后立「SEM 保留窗口 liveness + 取消语义」后续 Task；O-1 作跨仓确认问题单独提出）。
- **PR #42 适合提交人工合并裁决**（本审查不构成合并授权）。

## 13. 合规声明

- 未修改 PR #42 任何代码/测试/文档；未向实现分支推送；未合并/关闭/转变 Draft/变更 PR 元数据。
- 未修改 master、PR #38、PR #40、smark-sem；未实施 F-017/O-1 修复；未改写任何既有 Git 历史；未触碰 CI/registry/mirror/workflow。
- 本任务全部新增 commit 位于 `review/dev-task-018-pr42-final-merge-review`，均带 `[AI-PM:DEV-TASK-018]` 前缀。
