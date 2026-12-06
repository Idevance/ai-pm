# DEV-TASK-007 — SEM submit / Run claim 并发竞态确定性复现

- Goal: DEV-GOAL-001
- Type: VALIDATION
- Status: Proposed — awaiting explicit authorization for test-source changes
- Priority: P1
- Created: 2026-12-07
- Base: `master @ 1efa1822ed5d886ec256ebcc72da36d712efa2e7`
- Execution mode: AI-led, test-only
- Agent Role: AI Project Manager / Validator
- Evidence report: pending

## Objective

通过确定性 PostgreSQL 集成测试复现 SEM submit 网络调用期间，Model A / Model B 是否仍可领取同一个 queued Run；验证 SEM 已受理但 AI-PM 落账失败时的状态和审计结果。

## Verified source facts

1. `sem_dispatch::prepare_and_submit` 在事务内持久化 `sem_request_id` 并提交事务。
2. `submit_execution` 在事务外调用 SEM。
3. 只有收到 SEM acceptance 后，才以 `status='queued' AND executor_kind IS NULL` 条件更新 `executor_kind='sem'`。
4. Model A 和 Model B 的 claim 候选 SQL 都排除 `executor_kind='sem'`，但没有排除 `sem_request_id IS NOT NULL`。
5. 因此在 SEM 网络调用阻塞期间，Run 仍符合 claim 候选条件。该窗口由 master 源码确认，尚未由确定性并发测试复现。

## Scope

1. 在 `crates/pm-application/tests/sem_dispatch.rs` 增加可控阻塞的 SemExecutionPort mock。
2. 在 mock 的 submit 调用被阻塞时，确认 request id 已提交且 `executor_kind IS NULL`。
3. 分别验证 Model A（显式 MCP claim）和 Model B（worker claim）能否取得该 Run。
4. 释放 mock 并返回 SEM acceptance，检查 dispatch 落账结果、Run/Task 状态、lease、审计和 run event。
5. 记录确定性复现结果、实际影响和建议修复不变量。

## Non-goals

- 不修改任何生产逻辑、SQL 查询、迁移或协议。
- 不修改 SEM、Windows Runner、Linux Runner、MCP 等其他仓库。
- 不合并 PR，不发布、不部署、不触碰生产数据或凭据。
- 不把测试复现等同于修复完成。

## Deliverables

- 确定性集成测试（覆盖 Model A 与 Model B）。
- 测试运行结果及失败/成功状态证据。
- 对竞态是否导致双执行权、SEM 孤儿执行或状态失联的结论。
- 独立的后续 IMPLEMENTATION Task 候选；不在本 Task 中自动修复。

## Acceptance criteria

- 使用 oneshot/barrier 等明确同步点，不依赖 sleep 或概率性并发。
- 同步点必须证明 SEM request id 已持久化、网络 submit 尚未返回。
- 分别验证 Model A 与 Model B，不以单一路径代表全部 claim 面。
- 断言 SEM acceptance、claim lease、Run/Task 状态、executor_kind、审计和事件。
- 测试不访问外部 SEM 服务，不依赖真实 Runner。
- 不改生产代码、schema、migration 或运行配置。

## Dependencies

- DEV-TASK-002 — SEM submit contract and idempotency.
- DEV-TASK-003 — Runner execution ownership and single-executor evidence.

## Authorization

DEV-GOAL-001 已授权现状调查、分析和规划，但明确要求后续实现按 bounded Task 授权。本 Task 当前为 Proposed；新增或修改测试源文件前，需人类明确批准本 Task 的 test-only scope。批准不包含生产代码修复、合并、部署或发布。

## Proposed test sequence

1. Seed 一个满足 SEM dispatch 与 claimability 的 ready Task + queued delivery Run。
2. 启动 `dispatch_round`，mock 在 `submit_execution` 入口发出 started 信号后阻塞。
3. 等待 started 信号；读取数据库确认 `sem_request_id IS NOT NULL`、`executor_kind IS NULL`、Run 仍 queued。
4. 运行 Model A 或 Model B claim，并记录 claim 是否成功。
5. 放行 mock 返回 acceptance；等待 dispatch 完成。
6. 检查 SEM 已受理而 Platform 条件落账是否成功；记录是否出现两个执行权持有者或孤儿执行。

## Completion

只有测试结果、证据和后续风险处置建议全部记录后才能完成。