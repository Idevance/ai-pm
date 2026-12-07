# Reports

保存项目现状、阶段进度、风险和管理质量报告。每份报告必须注明观察时间、仓库分支/提交基线、信息来源和覆盖限制；明确区分已验证事实、推断、建议和未知项。旧报告作为历史快照保留，不静默覆盖。


## Reports

- [PR48-REVIEW — PR #48 MCP trusted-human 与显式工具权限独立复核（2026-12-07）](PR48-REVIEW-mcp-trusted-human-independent-review-2026-12-07.md) — 固定 HEAD b135f3d6 复核：CI 4 job 全红=Kellnr 旧地址存量环境断裂（零测试证据）+本地离线单测发现 P1 测试编译破坏（policy_engine.rs:320 E0308）；SEC-01/SEC-02/POL-02 门禁逻辑经静态审查与本地单测验证 sound；结论 CHANGES REQUIRED。

- [MERGE-FIX-DEV-TASK-016 — PR #42 合并冲突处理报告（2026-12-07）](MERGE-FIX-DEV-TASK-016-pr42-conflict-resolution-2026-12-07.md) — master(PR#43) 复现测试与 PR#42 修复语义同文件冲突的裁决记录；唯一冲突文件 sem_dispatch.rs 取已审查侧，F-02 四谓词/受理绑定/retry 语义与 6/6+33/33 测试核验。

- [DEV-TASK-016 — SEM Submit / Run Claim 竞态修复报告](DEV-TASK-016-sem-submit-claim-race-fix-2026-12-07.md) — 生产 Claim fencing、受理绑定与确定性 PostgreSQL 回归测试。

- [DEV-GOAL-001 当前状态与差距调查（初步报告，2026-12-06）](DEV-GOAL-001-current-state-discovery-2026-12-06.md) — GitHub PR/CI、架构与跨仓集成的首轮证据；明确保留未验证项。

- [五个关联项目集成现状与依赖图（2026-12-07）](linked-projects-integration-landscape-2026-12-07.md) — SEM、Runner、Artifact、LMMS、MCP 的仓库状态、依赖和初步阻断点。

- [DEV-TASK-002 — SEM 集成现状与协议审查（2026-12-07）](DEV-TASK-002-sem-integration-discovery-2026-12-07.md) — SEM Identity/Data Channel、PR #28 R2、R3 独立复审和 AI-PM 交接风险。
- [DEV-TASK-003 — Windows / Linux Runner 集成现状（2026-12-07）](DEV-TASK-003-runner-integration-discovery-2026-12-07.md) — 双端默认分支、身份分支、Supervisor、cgroup 和 Data Channel 缺口。

- [DEV-TASK-007 — SEM submit / Run claim 竞态复核（2026-12-07）](DEV-TASK-007-sem-submit-claim-race-2026-12-07.md) — master 源码级竞态机制确认；确定性复现仍待授权。
