# EV-TASK-009 — SEM Submit / Run Claim 生产竞态修复（含 Phase A 设计检查点）

- Date: 2026-12-07
- Type: IMPLEMENTATION（强制 Phase A 设计检查点，Phase A 通过审核前禁止生产代码修改）
- Repository: `luqizheng/ai-pm`
- Priority: P1 — production concurrency correctness
- GitHub Issue: #44
- Authorization: 人类 Planner 派发指令（2026-12-07）

## 关联证据与基线

- EV-TASK-008：PASS（真实运行复现 SEM Submit / Run Claim 竞态）。
- EV-REVIEW-008：PASS（fresh clone 独立审查）。
- 复现基线：PR #43 已合并，merge commit `8e8e22af409b7d5e1d1471dd32220bc508887b5b`
  （= github/master HEAD，本 Task 基线，已实测核验）。
- 已知根因线索：Run Claim 路径仅过滤 `executor_kind <> 'sem'`，未校验
  `sem_request_id`，可抢占已进入 SEM Submit 生命周期的 Run。

## 目标

修复 SEM Submit 与 Run Claim 的生产竞态：已进入 SEM 提交生命周期的 Run 不得被
普通 Claim 抢占；两条转移路径必须具备明确的原子互斥规则。修复须保持既有
lease generation、retry、idempotency、failure recovery 与 event/audit 语义。

## 范围 / 非范围

范围内：事务分析；并发设计；最小生产代码修复；回归测试；文档更新；实现分支
与 Draft PR；CI 验证；独立审查材料。

不在授权范围（发现超出必须暂停上报）：

- 数据库 Schema / Migration 变更（如证明必须，先提交方案等人类单独批准）。
- API / 协议变更；无关模块重构；自动合并 PR；发布部署；修改其他仓库；
  自行扩大目标；自动创建后续任务。

## 执行策略

- **Phase A（只读设计）**：事务时序、竞态精确条件、最小修复方案、原子互斥与
  线性化点、锁序与死锁、回滚/重试/恢复、测试方案、Schema 判定；完成后暂停，
  提交设计报告等待审核。
- **Phase B（生产修复）**：仅最小范围修复；Submit 与 Claim 原子互斥；不破坏
  Lease Generation / Retry / Idempotency / Recovery；不产生重复缺失矛盾的
  Event / Audit；Model A / Model B 同一正确性。
- **Phase C（回归验证）**：Model A/B 竞态、Claim 失败路径、Submit 重复提交、
  并发 Claim、Lease Generation 一致性、失败恢复重试、Event/Audit 一致性；
  EV-TASK-008 测试必须转化为修复回归测试（断言反映修复后正确行为，不得保留
  旧的错误 Claim 成功预期）；测试重复执行避免偶然时序。

## Agent Assignment（Runner 复用裁决）

- EV-TASK-008 执行链 worktree = `C:/projects/ai-pm-dt7-wt`（`test/sem-submit-claim-race-2026-12-07`，已并入 PR #43）。
- 复用同一执行谱系：Phase B 候选 = 既有 PR #42（DEV-TASK-016 fence 修复，
  `fix/dev-task-016-sem-submit-claim-fence` @ b4827d13，基于 8b3cdf4e，本地
  6/6+33/33 绿 + 撤 fence 反向控制红）。EV-TASK-009 在基线 8e8e22af 上收敛
  该实现并补齐缺口（详见 Phase A 设计报告 §9）。
- 派发时状态核验（2026-12-07）：双远端 fetch、HEAD 核验、无在途
  cargo/rustc/nextest 进程、相关 worktree 清洁；复用 Runner 不豁免本核验。

## 状态

- Phase A：完成，报告见 `docs/dev/reports/EV-TASK-009-phase-a-design-2026-12-07.md`。
- 停等：Phase A 设计报告待审核；未获审核不进入 Phase B。
