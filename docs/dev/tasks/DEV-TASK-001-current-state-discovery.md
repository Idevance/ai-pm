# DEV-TASK-001 — AI-PM 当前状态与差距调查

- Goal: DEV-GOAL-001
- Type: DISCOVERY
- Status: Active
- Priority: P0 (planning prerequisite; not a product-severity classification)
- Created: 2026-12-06
- Execution mode: AI-led discovery; no specialist implementation Agent assigned
- Evidence report: `docs/dev/reports/DEV-GOAL-001-current-state-discovery-2026-12-06.md`

## Objective

建立 AI-PM 当前产品、架构、代码、PR/CI、运行环境和跨仓集成的可核验证据视图，为后续 Requirements、Milestones、Plans 和实施 Tasks 提供依据。

## Scope

1. 核对 master 与所有 Open PR 的状态、基线、依赖和相互冲突。
2. 区分已合并实现、未合并分支、正式架构决策、提案和历史审计。
3. 检查关键执行链：Goal/Requirement/Task/Run、Planner、MCP 权限与身份、SEM/Runner、Delivery/Review、KB/PC、Artifact、LMMS。
4. 汇总现有 CI、测试和运行证据；记录无法从当前 GitHub 证据确认的事项。
5. 识别 P0/P1 风险候选、外部依赖、需人类决策点，并提出分阶段规划建议。

## Non-goals

- 不修改业务代码、数据库、迁移、API、权限、运行时或部署。
- 不合并、关闭、重定向或改变任何现有 PR。
- 不将 PR 描述中的本地测试声明当作 CI 证据。
- 不把 Proposed/Draft 架构文档视为正式批准决策。
- 不进行生产环境或破坏性操作。
- 不生成未经分析的实现 Tasks。

## Inputs

- `docs/dev/projects/` 中登记的五个关联 Project：SEM、Runner（Windows/Linux 两仓）、Artifact、LMMS、MCP（共六个 GitHub 仓库）。

- `master` 当前基线及正式文档索引、AGENTS.md、plan.md。
- 当前 Open PR 元数据、PR 描述、CI workflow run 和 commit status。
- `docs/dev/operating-model.md`、DEV-GOAL-001。
- 已有架构决策、审计和验收材料。
- 必要时核对 SEM、Runner、MCP、Artifact、LMMS 等相关仓库的当前默认分支。

## Deliverables

1. 证据分层的现状调查报告（事实 / 分支提案 / 推断 / 未知）。
2. PR 依赖与冲突清单。
3. 产品能力覆盖与差距矩阵（标明证据强度）。
4. 风险、阻断、外部依赖和需人类决策清单。
5. 分阶段 Milestone / Requirement / Plan 建议；不自动批准。
6. 下一批独立可执行 Task 候选及其授权边界。

## Acceptance criteria

- 每项重要结论链接到具体文件、PR、commit、workflow 或测试证据。
- 清楚区分 master、Draft PR 和历史报告。
- CI 状态使用 GitHub 实际 workflow 结果；本地报告单独标注。
- 关键跨仓结论核对各仓当前默认分支，不依赖旧 WSS 目标或旧审计。
- 至少覆盖产品/架构、核心执行链、MCP 安全、知识与交付、测试/CI、运行部署。
- 所有无法验证的结论列为 Unknown / Needs verification。
- 不产生任何超出 discovery/planning 授权的代码或运行时变更。

## Authorization

本 Task 属于 DEV-GOAL-001 已授权的现状调查和规划范围。授权仅覆盖只读调查、分析、文档化和提出建议；不包含实现、合并、部署、生产操作或架构变更。

## Initial findings

- Repository master baseline observed: `07f8197bbd47608716669591f9dc2c56bd635efd`.
- 13 Open PRs were observed on 2026-12-06; all are Draft.
- PR #33 and PR #34 appear to be overlapping alternative PC-template implementations and both describe migration version 0063 under different filenames; reconcile before either is merged.
- PR #29 is a documentation-only cross-repository audit/consolidation proposal. Its P0/P1 findings require fresh verification and must not be treated as accepted architecture or current implementation facts without corroboration.
- Initial CI inspection found failed workflow conclusions on PR #26, #27, #33 and #34; PR #24 also has failed Frontend CI and PA-08 workflow runs. PR #37, #36, #29, #25 and #23 had no pull_request workflow runs and no commit statuses at observation time.
- `plan.md` documents a four-repository preview integration and explicitly says SEM Runner execution is not yet implemented in that plan; current default-branch and deployment evidence must be rechecked.

## Execution log

### 2026-12-06 — Initial GitHub and documentation discovery
- Confirmed repository metadata and default branch.
- Listed all 13 Open PRs.
- Read root AGENTS.md, docs/README.md and plan.md on master.
- Read DEV-GOAL-001 operating records from the PR #37 branch.
- Inspected PR descriptions for #21–#37, with deeper review of #29, #24–#27 and #32–#34.
- Queried workflow runs and commit statuses for a subset of PR heads; detailed results are in the evidence report.
- Registered five managed Projects across six repositories: SEM, Runner (Windows/Linux), Artifact, LMMS and MCP.
- Verified GitHub repository metadata for all six repositories: all default branches are `main`; Windows Runner, Linux Runner and smark-mcp are private, while SEM, Artifact Service and LMMS are public.
- Cross-repository runtime, code-level test reproduction, fresh-clone build and deployed environment inspection remain outstanding.

### 2026-12-07 — Master baseline reset and race revalidation
- PR #37 is now merged; the self-managed development operating model and docs/dev records are part of master.
- Current execution baseline: master @ 1efa1822ed5d886ec256ebcc72da36d712efa2e7. The original baseline commit above remains the historical Goal-start snapshot.
- Re-read current master SEM dispatch and claim source. Confirmed the submit/claim race window: sem_request_id is committed before network submit; executor_kind='sem' is only set after acceptance; Model A and Model B claim SQL filter executor_kind but do not reserve rows with non-NULL sem_request_id.
- Created proposed DEV-TASK-007 for deterministic test-only reproduction. It requires explicit human authorization before test-source changes; no production code changed.

### 2026-12-07 — SEM + Runner deep discovery
- Created DEV-TASK-002 and DEV-TASK-003 with bounded read-only authorization and evidence reports.
- Confirmed SEM HTTP Data Channel PR #28 remains Draft; R2 CI passed but independent R3 review is still required.
- Confirmed Windows/Linux identity R2 branches are not merged and neither Runner has a Data Channel client; host/daemon wiring remains incomplete.
- Identified and revalidated a P1 race mechanism in AI-PM master: sem_request_id is committed before SEM submit, but Model A/B claim filters only executor_kind and do not exclude non-NULL sem_request_id. Source-level interleaving is confirmed; deterministic integration reproduction remains pending in DEV-TASK-007.
- Created read-only task contracts DEV-TASK-004..006 so every linked-project task index entry resolves to an actual file.
- See DEV-TASK-002 and DEV-TASK-003 reports plus linked-projects-integration-landscape-2026-12-07.md.

## Completion

Do not mark complete until the deliverables and acceptance criteria above are met and the report identifies residual unknowns explicitly.


### 2026-12-07 — DEV-TASK-007 authorized test implementation
- Human approved the bounded test-only scope. Added deterministic PostgreSQL integration cases for Model A and Model B using oneshot-gated SEM submit mock in `crates/pm-application/tests/sem_dispatch.rs`.
- Tests inspect request-id persistence, competing claim lease ownership/generation/expiry, Task/Run state, claim audit/event, and missing SEM acceptance audit/event after the mock returns acceptance.
- Test implementation commit: `fe12f6737cefabb588a36a17e88ff015d8706c2b`. Runtime/CI result is still pending; no production logic was changed.
