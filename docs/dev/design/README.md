# Designs

本目录索引 AI-PM 自身开发的 DESIGN Task 设计文档（`docs/dev/tasks/` 中 DESIGN 类型 Task 的交付物落点）。

每个设计文档须包含：执行基线与证据方法、推荐行为与状态转换、时序图、并发竞争矩阵、事务/锁序分析、失败分类处置、确定性测试计划、最小实现切片、Task 拆分建议、待人工裁决问题。设计不构成实现授权；实施以派发的 IMPLEMENTATION Task 为准。

## Index

- [DEV-TASK-019 — SEM Reservation-Window Liveness and Cancellation Semantics](DEV-TASK-019-sem-reservation-liveness-cancellation-design-2026-12-07.md) — 2026-12-07；`DESIGN_COMPLETE_WITH_OPEN_DECISIONS`。闭合 F-017-1/2/3 与 DEV-TASK-020 载荷稳定性约束：载荷快照同事务绑定（`sem_prompt_body`）+ 提交预算/退避（`sem_submit_attempts`）+ 保留 Run 可取消 + 释放义务扫表谓词扩展 + Task 终态化同事务清理（锁序 P→R→T）。零新增 Run 状态；迁移最小集 2 列 + 1 CHECK + 1 可选唯一索引 + 1 索引重建；建议拆两个 IMPLEMENTATION Task（提交面 α / 取消面 β）；8 项 OPEN 待人工裁决。基线 ai-pm `cfb75f64` / smark-sem `4c4bce7`。
- [DEV-TASK-019-R1 — Late-Acceptance Release Linearization（019 修订）](DEV-TASK-019-R1-late-acceptance-release-linearization-design-2026-12-07.md) — 2026-12-07；`DESIGN_COMPLETE_WITH_OPEN_DECISIONS`（复审 REVISE_REQUIRED 的修订）。核心：NotFound 降级为非终局观察，废弃三处 404→`sem_released_at` 终局写点（扫表 get/release ×2 + `cancel_run` 内联 ×1）；终局只认 SEM 正证据（release disposition / request tombstone）；推荐协议 B-min = inbox 作统一请求台账 + `cancelled_at` 墓碑列（migration 0006）+ cancel-by-request 端点 + submit 墓碑键 409 `REQUEST_CANCELLED`，线性化点 = `inbox.request_id` PK 插入提交全序；方案 C（NotFound 永不终局、纯 AI-PM 零协议变更）作为过渡纪律。**SEM 协议变更=实现前置条件**。D1/D4 保留、D2 增补、D3 部分废弃、新增 W3 写点修复；6 项 R1-OPEN。基线同 019（无漂移）。
- [DEV-TASK-019-R2 — Execution Identity Uniqueness and Tombstone Linearization（R1 修订）](DEV-TASK-019-R2-execution-identity-uniqueness-tombstone-linearization-design-2026-12-07.md) — 2026-12-07；`DESIGN_COMPLETE_WITH_OPEN_DECISIONS`（修复 R1 B-min 的键/执行唯一性域不一致：R1 安全定理隐含未证前提 P*「每 execution_id 至多被一个 request_id 提交」）。裁决：采纳 `inbox.execution_id` UNIQUE（C2，并入 B-min 作第二唯一域，墓碑占执行位=封栅）；独立 identity ledger 冗余否决；partial index/先查后插/advisory 锁否决。migration 0006 修订 = cancelled_at 列 + `inbox_execution_id_unique`；submit/cancel 冲突分支全 spec（arbiter-less ON CONFLICT + 归因）；新 409 `EXECUTION_ALREADY_REQUESTED` / `REQUEST_EXECUTION_MISMATCH`（异键同 E 裁决为协议错误，废除静默 202；点亮 ai-pm `IdempotencyConflict` 死代码路径）。R2 安全定理（execution 域、无调用方前提）取代 R1 版；真 PG 确定性并发测试 P1..P10 + 反向验证；R1-OPEN-3 定案，新增 3 项 R2-OPEN。**实现门禁 = §7 套件全绿后 R1 定理方可标记成立**。基线同 R1（无漂移）。
