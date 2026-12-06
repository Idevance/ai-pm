# DEV-TASK-004 — Artifact 集成与交付链调查

- Goal: DEV-GOAL-001
- Type: DISCOVERY
- Status: Active
- Priority: P1 (integration planning prerequisite)
- Created: 2026-12-07
- Execution mode: AI-led, read-only
- Agent Role: AI Project Manager / AI Planner
- Evidence report: pending

## Objective

核实 Artifact Service 的正式 API/SDK、版本与文件存储边界，以及 AI-PM 中 Artifact、Task Delivery、Review 和人类 Acceptance 的真实连接情况。

## Scope

1. 核对 smark-artifact-service 默认分支、Open PR、CI、release workflow 和版本。
2. 核对 Artifact metadata/version、generation job、文件正文存储与 LMMS File Service/RustFS 的边界。
3. 核对 AI-PM artifact client 的实际调用点、配置、鉴权和租户隔离。
4. 追踪 Artifact 到 Delivery、Review、Acceptance 的对象关系与证据要求。
5. 核对非 Git 交付、内容哈希、不可变版本、失败重试和外部交付边界。
6. 检查 tag/release workflow 的副作用；只读审查，不触发发布。

## Non-goals

不修改代码、迁移、配置、workflow、release 或部署；不触发 tag、package/image publish；不批准任何交付或验收。

## Deliverables

- Artifact/LMMS/AI-PM API 与版本矩阵。
- Artifact → File Service → Delivery → Review → Acceptance 流程图及证据缺口。
- 鉴权、租户、不可变版本和非 Git 交付风险清单。
- 后续 bounded Task 候选，不自动授权。

## Acceptance criteria

- 区分默认分支实现、Draft PR、CI、release 和部署证据。
- 重要结论链接到源码/API/测试/workflow。
- 明确 Artifact ready 不等于 Task delivered 或 accepted。
- 只读执行，无仓库变更。

## Authorization

仅授权跨仓只读调查、分析和文档化；不授权实现、合并、发布、部署或人类 Acceptance。

## Initial evidence

- Artifact README defines an independent artifact infrastructure boundary: Artifact owns metadata and immutable versions; platform File Service / RustFS owns file bodies.
- AI-PM manifest declares cognivance-artifact-client 0.1.0 from the internal registry; actual locked/published/deployed alignment and call sites require verification.
- Artifact plan records an internal release path and warns that a v* tag workflow may publish images and mutable latest.
- Two Open Draft PRs were observed: worker heartbeat abort handling and complexity-boundary documentation.

## Dependencies

- DEV-TASK-005 — LMMS File Service / SDK contracts.
- DEV-TASK-006 — MCP result submission and delegated authorization boundary.


## Source evidence

- Artifact Service default-branch source and documentation: [luqizheng/smark-artifact-service](https://github.com/luqizheng/smark-artifact-service).
- AI-PM declared Artifact SDK and integration plan: [Cargo.toml](https://github.com/luqizheng/ai-pm/blob/07f8197bbd47608716669591f9dc2c56bd635efd/Cargo.toml), [Cargo.lock](https://github.com/luqizheng/ai-pm/blob/07f8197bbd47608716669591f9dc2c56bd635efd/Cargo.lock), [plan.md](https://github.com/luqizheng/ai-pm/blob/07f8197bbd47608716669591f9dc2c56bd635efd/plan.md).
- AI-PM Artifact adapter call sites: [artifact_gateway.rs](https://github.com/luqizheng/ai-pm/blob/07f8197bbd47608716669591f9dc2c56bd635efd/crates/pm-infrastructure/src/artifact_gateway.rs), [artifact_publisher.rs](https://github.com/luqizheng/ai-pm/blob/07f8197bbd47608716669591f9dc2c56bd635efd/crates/pm-infrastructure/src/artifact_publisher.rs).
- Artifact PR inventory and release-workflow risk remain to be revalidated directly against the current repository before implementation or release authorization.
