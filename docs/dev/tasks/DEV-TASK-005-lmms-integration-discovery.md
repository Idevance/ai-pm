# DEV-TASK-005 — LMMS SDK / 服务集成调查

- Goal: DEV-GOAL-001
- Type: DISCOVERY
- Status: Active
- Priority: P1 (integration planning prerequisite)
- Created: 2026-12-07
- Execution mode: AI-led, read-only
- Agent Role: AI Project Manager / AI Planner
- Evidence report: pending

## Objective

核实 AI-PM 对 LMMS SDK 与服务的实际依赖版本、调用方式、内部 Registry、Token Service、File Service、Consul 和部署配置，避免把 manifest/lockfile 版本误认为生产运行版本。

## Scope

1. 核对 LMMS 默认分支、tags/releases、Open PR、CI 和服务目录。
2. 对照 AI-PM Cargo.toml、Cargo.lock、crates.io 可用包、容器镜像和部署配置。
3. 追踪 digua_common_jwt、digua_common_consul、digua_file_sdk 等 SDK 的实际调用点。
4. 核对 Token Service bootstrap/admin、JWT claims/JWKS、File Service upload/download 和 tenant identity。
5. 核对 AI-PM/Artifact 的文件正文存储链与凭据边界。
6. 识别 SDK 升级兼容性、安全审计和运行时配置未知项。

## Non-goals

不升级依赖、不发布包、不改部署、不轮换密钥、不操作生产服务。

## Deliverables

- manifest/lockfile/registry/release/deployed version 矩阵。
- SDK 实际调用点与服务契约图。
- Token/File/Consul 鉴权和租户边界清单。
- 后续 bounded Task 候选，不自动授权。

## Acceptance criteria

- 逐项核对 package name/version/source 和部署版本证据。
- 区分代码声明、锁文件、Registry 发布和运行时部署。
- 不暴露或读取敏感凭据值。
- 只读执行，无仓库变更。

## Authorization

仅授权跨仓只读调查、分析和文档化；不授权升级、发布、密钥操作或部署。

## Initial evidence

- AI-PM Cargo.toml declares digua_common_jwt, digua_common_consul and digua_file_sdk at 1.9.0. The SDK dependency source is being migrated from Kellnr to crates.io in AI-PM PR #49, based on the product owner's confirmation that Digua has been published publicly; hosted CI will validate the locked resolution.
- AI-PM plan.md records LMMS 1.9.0 integration, with some SDK/deployment steps still pending.
- LMMS ai-context snapshot is dated 2026-10-30, earlier than the AI-PM 1.9.0 integration record.
- Earlier 1.8.6 discussion is historical context and must not override current manifest/lockfile/registry/deployed evidence.

## Dependencies

- DEV-TASK-004 — Artifact File Service integration and delivery chain.


## Source evidence

- LMMS repository and service/SDK source: [luqizheng/lmms](https://github.com/luqizheng/lmms).
- AI-PM SDK package declarations: [Cargo.toml at observed master baseline](https://github.com/luqizheng/ai-pm/blob/07f8197bbd47608716669591f9dc2c56bd635efd/Cargo.toml).
- Resolved package versions and registry source: [Cargo.lock at observed master baseline](https://github.com/luqizheng/ai-pm/blob/07f8197bbd47608716669591f9dc2c56bd635efd/Cargo.lock).
- AI-PM File Service / JWT integration call sites: [apps/pm-api/src/files.rs](https://github.com/luqizheng/ai-pm/blob/07f8197bbd47608716669591f9dc2c56bd635efd/apps/pm-api/src/files.rs), [apps/pm-api/src/auth.rs](https://github.com/luqizheng/ai-pm/blob/07f8197bbd47608716669591f9dc2c56bd635efd/apps/pm-api/src/auth.rs).
- These source links establish code and lockfile declarations only; they do not establish registry availability or deployed service/image versions.
