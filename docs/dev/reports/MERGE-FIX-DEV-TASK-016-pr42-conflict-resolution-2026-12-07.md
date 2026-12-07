# MERGE-FIX-DEV-TASK-016 — PR #42 合并冲突处理报告

- 观察时间：2026-12-07
- 仓库：`luqizheng/ai-pm`（github 为权威远端）
- 分支：`fix/dev-task-016-sem-submit-claim-fence`
- 任务书：MERGE-FIX-DEV-TASK-016（只处理合并冲突；不重设计 F-02；不处理 DEV-TASK-017 后续项）
- 交付状态：**CONFLICT_RESOLVED_PENDING_INDEPENDENT_REVIEW**（未合并 PR、未关闭 PR、未部署、未改 master）

## 1. 基线核实（修改前）

| 项 | 值 |
|---|---|
| 起始 PR HEAD | `b4827d13c493c2362bac18b0100521ab0a135ff1`（与任务书指定一致，推送前无人改动该分支） |
| 起始 master（github） | `8e8e22af409b7d5e1d1471dd32220bc508887b5b`（PR#43 合并提交） |
| Merge-base | `8b3cdf4e`（PR#42 分叉点，恰为 master 现父提交；PR REST API 返回的 `baseRefOid` 快照即此值，非 master 实时 tip） |
| master 相对分叉点的新增量 | PR#43（`integrate/pr-38-sem-submit-claim-race-2026-12-07`）：`sem_dispatch.rs` 测试 +218 行；docs 4 个文件 + 2 个 README 索引行；**未触碰任何 `src/` 文件** |
| 工作区 | worktree `ai-pm-dt16-wt` 起始干净 @ `b4827d13` |
| 独立审查 | DEV-TASK-017 `APPROVED_WITH_FOLLOW_UP`（`review/dev-task-017-f02-independent-review` @ `2056f8df`）仍在预期分支与提交，未受本次影响 |
| 冲突预判 | `git merge-tree --write-tree` 预判唯一冲突文件 `crates/pm-application/tests/sem_dispatch.rs`，与实际合并完全一致 |

## 2. 冲突文件逐文件记录

唯一冲突文件：`crates/pm-application/tests/sem_dispatch.rs`（9 个冲突区块；`docs/dev/reports/README.md`、`docs/dev/tasks/README.md` 自动合并）。

| 项目 | 内容 |
|---|---|
| 文件路径 | `crates/pm-application/tests/sem_dispatch.rs` |
| master 变化（PR#43 合入的 PR#38 内容） | 新增 `BlockingSemPort` + oneshot 竞态场景脚手架；helper `assert_claim_during_blocked_sem_submit`（seed `SEM-RACE-A/B`）；2 个测试 `model_{a,b}_can_claim_run_while_sem_submit_is_blocked`，断言 SEM 提交窗口内竞争 claim **成功**（run→claimed、lease generation=1、claim 审计=1、acceptance 落空 submitted=0）——固化修复前 bug 行为的复现测试 |
| PR 变化 | 同一脚手架的修复语义版：helper 改名 `assert_claim_blocked_during_sem_submit`（seed `SEM-FENCE-A/B`）；测试改名 `model_{a,b}_cannot_claim_run_while_sem_submit_is_blocked`，断言竞争 claim **被拒绝**（`claim_once`→None / `claim_task_run`→`RunAlreadyClaimed`；run 保持 `queued` 且保留 request_id、无 lease、claim 审计/事件=0；放行后 acceptance 绑定成功：submitted=1、executor=sem、audit=1、event=1）；另在 `dispatch_round_reuses_request_id_after_submit_failure` 增补 request_id 保留期 claim 拒绝断言 + `RunDispatchError` 导入 |
| 冲突原因 | 两侧从同一 base 对同一文件各自追加 ~220 行，插入位置重叠且对同一场景断言逻辑相反，Git 无法自动合并。9 个区块：①import 行 ②helper 改名 ③注释措辞 ④Model B 竞争断言 ⑤Model A 竞争断言 ⑥DB 状态断言（reserved vs claimed）⑦task 状态+审计断言+放行结果 ⑧终态断言 ⑨sem_audit+sem_event+测试函数名 |
| 解决策略 | 9 个区块全部取 PR#42（ours，DEV-TASK-017 已审查）侧。依据：master 侧独有内容仅为「竞态成功」复现断言，与 PR#42 修复语义互斥、逻辑上不可能共存；任务书 §4 保护语义 A（fence 拒绝竞争 claim）、B（acceptance 绑定）、C（retry 保留 id）、D（回归测试形态）只在 PR#42 侧成立。合并树 = PR#42 全部内容 + master 纯 docs 增量 |
| 风险 | master 的 2 个 `can_claim` 复现测试被 PR#42 的 2 个 `cannot_claim` 修复验证测试**有意取代**（语义反转，非静默删除，本节显式记录）；master 附带的 EV-TASK-007 文档保留为历史快照（其「竞态未修」结论已被本修复取代）。除此之外 master 无任何功能损失（其改动仅测试+docs） |

结构性核验：对 master 版本与 PR#42 版本做全量 diff 逐块核对——PR#42 版本是 master 版本的**结构严格超集**（同 helper、同脚手架，仅改名+断言反转+增补），master 侧不存在被丢弃的独立内容。

## 3. F-02 保护语义核验（合并树上验证）

| 语义 | 核验结果 |
|---|---|
| A. Claim Fence 4 谓词 | `claim.rs` L349/L368/L449/L468 `AND r.sem_request_id IS NULL` 全部在位（master 未触碰 `src/`，自动合并零改动） |
| B. SEM acceptance 绑定 | `run_dispatch/sem_dispatch.rs` L252 `WHERE id=$1 AND project_id=$2 AND sem_request_id=$3`；测试断言 submitted=1 且 executor=sem |
| C. Retry 保留 request_id | src L100–L205 持久化 `sem_request_id` 复用；`dispatch_round_reuses_request_id_after_submit_failure` 含保留期双 claim 面拒绝断言 |
| D. 回归测试 | Model A/B `cannot_claim` ×2（`BlockingSemPort`+oneshot 确定性同步，无 sleep）+ submit 失败重试测试全绿 |
| E. 无范围扩张 | 零 migration 变更（`git diff --cached 8e8e22af --stat -- migrations` 为空）；无新 MCP 协议/Runner/F-03/架构改动 |

## 4. 提交与测试

| 项 | 值 |
|---|---|
| 冲突解决 commit | `623f02ca2ecc059092706d20d74258026f69807b`（普通 merge commit，双亲 `b4827d13` × `8e8e22af`；无 rebase、无 force push） |
| 提交信息 | `[AI-PM:MERGE-FIX-DEV-TASK-016] fix: resolve PR #42 merge conflicts` |
| `cargo test -p pm-application --test sem_dispatch` | **6 passed / 0 failed**（0.42s，真实 PostgreSQL `127.0.0.1:16433`，aipm-dev-postgres） |
| `cargo test -p pm-application --test run_dispatch` | **33 passed / 0 failed**（1.47s） |
| `git diff --check` | 干净（exit 0） |
| 解决正确性 | 解决后测试文件与已审查 HEAD 逐字节一致（`git diff b4827d13 -- <测试文件>` 为空）；合并树相对 `b4827d13` 仅含 master docs 5 文件，相对 `8e8e22af` 仅含 PR#42 原 7 文件变更 |
| 工作区 | 冲突解决 commit 后干净 |

## 5. CI（GitHub Actions，PA-08 Registry Portability）

| HEAD | 失败 job 集 |
|---|---|
| master 基线 `8e8e22af` | windows-mirror-lock、linux-test-archive、public-registry-build、Linux workspace doctests = failure；Linux full tests shard = skipped |
| 旧 PR HEAD `b4827d13` | 与 master 基线**完全一致**（存量 registry/mirror 基础设施问题） |
| 本次 `623f02ca` | run 47740649432：**失败 job 集与 master 基线、旧 PR HEAD 完全一致**（linux-test-archive、Linux workspace doctests、windows-mirror-lock、public-registry-build = failure；Linux full tests shard = skipped）。存量 registry/mirror 基础设施基线同因，**本次合并零新增失败**，与 master 基线比较无偏离 |

## 6. 推送与 PR 状态

- github（权威远端）：`b4827d13..623f02ca` 已推送（普通 push，无 force）。
- origin（192.168.2.16 同步副本）：推送失败（访问权/不可达，与 2026-12-07 已知状态一致），同步挂起待网络恢复后补推。
- PR #42 当前状态（报告补录时）：**OPEN / Draft，head=`623f02ca`，base=master；GitHub 判定 `mergeable=MERGEABLE`，`mergeStateStatus=UNSTABLE`（UNSTABLE 仅反映上述存量 CI 基线，冲突状态 CONFLICTING/DIRTY 已解除）**。https://github.com/luqizheng/ai-pm/pull/42

## 7. 新增风险与审查关注点

1. master 的 2 个「竞态可复现」测试被 PR#42 的 2 个「竞态被拒绝」测试有意取代（§2 风险行），语义反转依据为任务书 §4 保护语义，提请独立审查确认。
2. master 附带的 EV-TASK-007 报告/任务文档（描述竞态未修）现为历史快照，与合并后现实不一致；改写超出本任务授权，未动。
3. origin 分支同步挂起（github 已推）。
4. 除上述外无新增风险：`src/` 修复与已审查 HEAD 逐字节一致，测试 6/6+33/33 与 DEV-TASK-016 验证基线一致。
