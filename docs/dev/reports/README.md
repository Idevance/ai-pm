# Reports

保存项目现状、阶段进度、风险和管理质量报告。每份报告必须注明观察时间、仓库分支/提交基线、信息来源和覆盖限制；明确区分已验证事实、推断、建议和未知项。旧报告作为历史快照保留，不静默覆盖。


## Reports

- [DEV-GOAL-001 当前状态与差距调查（初步报告，2026-12-06）](DEV-GOAL-001-current-state-discovery-2026-12-06.md) — GitHub PR/CI、架构与跨仓集成的首轮证据；明确保留未验证项。

- [五个关联项目集成现状与依赖图（2026-12-07）](linked-projects-integration-landscape-2026-12-07.md) — SEM、Runner、Artifact、LMMS、MCP 的仓库状态、依赖和初步阻断点。

- [DEV-TASK-002 — SEM 集成现状与协议审查（2026-12-07）](DEV-TASK-002-sem-integration-discovery-2026-12-07.md) — SEM Identity/Data Channel、PR #28 R2、R3 独立复审和 AI-PM 交接风险。
- [DEV-TASK-003 — Windows / Linux Runner 集成现状（2026-12-07）](DEV-TASK-003-runner-integration-discovery-2026-12-07.md) — 双端默认分支、身份分支、Supervisor、cgroup 和 Data Channel 缺口。

- [DEV-TASK-007 — SEM submit / Run claim 竞态复核（2026-12-07）](DEV-TASK-007-sem-submit-claim-race-2026-12-07.md) — master 源码级竞态机制确认；确定性复现仍待授权。

- [EV-TASK-009 Phase A — SEM Submit / Run Claim 事务与并发设计（2026-12-07）](EV-TASK-009-phase-a-design-2026-12-07.md) — 竞态窗口/线性化点/锁序/恢复分析；最小修复 = PR #42 fence 收敛；停等设计审核。
