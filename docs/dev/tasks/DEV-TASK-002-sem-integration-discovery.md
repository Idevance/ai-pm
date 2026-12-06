# DEV-TASK-002 — SEM 集成现状调查

- Goal: DEV-GOAL-001
- Type: DISCOVERY
- Status: Active
- Priority: P0 (integration planning prerequisite; not a product-severity classification)
- Created: 2026-12-07
- Execution mode: AI-led, read-only investigation
- Agent Role: AI Project Manager / AI Planner
- Agent Instance: No specialist implementation Agent assigned
- Evidence report: docs/dev/reports/DEV-TASK-002-sem-integration-discovery-2026-12-07.md

## Objective

核实 SEM 默认分支和未合并实现分支的当前事实，明确 Platform↔SEM 与 SEM↔Runner 两条协议的权威、状态、实现范围、独立审查门禁及待人类决策，给出可执行的后续调查/实现前置条件。

## Scope

1. 核验 smark-sem/main 当前 HEAD、README、正式架构索引、身份通道和 Runner Data Channel 状态。
2. 检查相关 PR：#9、#20、#23、#24、#25、#26、#28、#33；区分合并事实、Draft 提案、实现分支和审查材料。
3. 复核 Data Channel R1/R2 发现、修复提交、R2 报告、跨仓一致性报告、最终验收和 R3 独立审查门禁。
4. 核对 HTTP Data Channel 的 endpoints、session/PoP、dispatch claim、delivery/receipt、observation、release、uncertainty 和单机槽位约束。
5. 核对 Runner identity revoke/re-enrollment 生命周期设计与未决 Owner Decision。
6. 对照 AI-PM Platform SDK/adapter 与 SEM API 契约；识别接口版本、配置和授权边界。
7. 形成 wire-freeze checklist、风险清单和跨仓 E2E 验收条件。

## Non-goals

- 不修改 SEM/AI-PM/Runner 源代码、迁移、协议 DTO、OpenAPI、JSON Schema 或测试。
- 不合并、关闭、重定向或改变任何 PR/分支。
- 不触发 release/tag、package/image publish、部署或生产操作。
- 不将实现分支、PR 描述或实施者自审当作独立安全审查通过。
- 不重新讨论已由 Owner 决定的 V1 HTTP Data Channel 方向或 TLS 延后约束。

## Inputs

- luqizheng/smark-sem 默认分支 main。
- SEM PR #9/#20/#23/#24/#25/#26/#28/#33 及相关 review/acceptance 文档。
- AI-PM master 中 cognivance-sem-sdk adapter、sem_dispatch、Run claim/release/sync 逻辑。
- Windows/Linux Runner 默认分支及 identity R2 分支的双边证据。
- DEV-TASK-003 联合调查结果。

## Deliverables

1. SEM 当前实现与 Draft PR 状态报告。
2. Platform↔SEM 与 SEM↔Runner 的接口/版本/权威边界矩阵。
3. R2 修复与 R3 独立复审状态核验。
4. 未决 Owner Decision、wire-freeze 和安全审查清单。
5. 与 AI-PM/Runner 的 E2E 阻断与验收条件。

## Acceptance criteria

- 每项关键结论指向仓库、分支、HEAD、文件、PR、workflow 或审查报告。
- 明确区分 SEM main、PR 分支和历史基线。
- 说明 HTTP Data Channel 已批准方向但尚未 wire-freeze；TLS 不属于本 V1 范围。
- 不把 SEM 端测试客户端/双 socket 测试称为真实 Windows/Linux Runner E2E。
- R3 独立审查、Runner client、daemon、执行权和单机槽位均有明确状态。
- 未知项和人类决策项单独列出。
- 全程只读，不越权修改任何项目仓库。

## Authorization

本 Task 属于 DEV-GOAL-001 已授权的跨项目调查和规划范围。授权仅覆盖只读检索、代码/文档分析、测试与 CI 证据核对、报告编写和建议；不包含代码实现、协议冻结、合并、部署、发布或生产操作。

## Initial findings

- SEM main HEAD observed: 4c4bce7038d1d67b49fdea13e74bf94ce85810a9.
- SEM main README declares architecture migration in progress and does not declare production implementation complete; the identity channel is described as implemented/tested, while Runner Data Channel remains a Draft implementation stack.
- PR #23 (HTTP Data Channel draft), #24 (implementation) and #28 (R2 hardening) remain Open/Draft. PR #28 head: a62e728b2a810165597a652b5e84898d04159b14; its R2 code fix commit is dc3d94b4f38572e6824af274d584396508597ea0.
- PR #28 CI runs 47538727335 and 47538727340 succeeded, but no submitted PR review was present when queried; its final acceptance explicitly requires independent R3 review before merge.
- The R2 cross-repository report says Windows/Linux Runner Data Channel clients do not exist; no actual Runner-to-SEM-to-Harness end-to-end path is established.
- PR #33 identity revoke/re-enrollment R6 remains Draft, awaiting fresh independent review and Owner decision IDL-OD-08.

## Execution log

### 2026-12-07 — SEM protocol and review-stack investigation
- Verified SEM main HEAD and README; read the HTTP Data Channel draft on the R2 fix branch.
- Inspected PR #23/#24/#25/#26/#28/#33 metadata, diffs, commit history and review status.
- Read SEM R2 security review, cross-repository R2 report and final acceptance.
- Verified PR #28 CI success and absence of submitted PR reviews at observation time.
- Compared SEM Data Channel server-side claims against Windows/Linux Runner main and identity R2 branches.
- Detailed evidence and remaining gates: see the linked evidence report.

## Completion

Do not mark complete until Owner decisions, R3 review status, Data Channel wire-freeze conditions and bilateral Runner E2E requirements are fully reconciled.

## Dependencies

- DEV-TASK-003 — Runner bilateral compatibility and host integration.
- DEV-TASK-006 — MCP delegated Harness identity and AI-PM business authorization boundary.
