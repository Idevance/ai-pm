# DEV-TASK-005 — LMMS SDK / 服务集成调查

- Goal: DEV-GOAL-001
- Project: LMMS
- Type: DISCOVERY
- Status: In progress
- Authorization: 已授权只读现状调查；不包含跨仓实现、合并、发布或部署。

## Objective
确定 AI-PM 当前实际消费的 LMMS crate/API 版本、发布源和部署服务版本，识别 SDK 与服务端契约漂移。

## Scope
- 核对 LMMS 默认分支、HEAD、Open PR、release/tag、CI 和发布说明。
- 核对 AI-PM Cargo.toml、Cargo.lock、registry config 与具体调用点。
- 对比 AI-PM 1.9.0 manifest 声明、lockfile 实际解析版本、内部 Kellnr 发布版本和部署服务版本。
- 核对 digua_common_jwt、digua_common_consul、digua_file_sdk API compatibility。
- 核对 File Service 上传/下载、service-jwt/bootstrap、tenant identity、JWKS 和审计/权限契约。
- 检查 LMMS AI context 更新时间和文档漂移，以源码、Cargo metadata、CI 和发布制品为准。

## Non-goals
不升级 SDK、不修改 LMMS 或 AI-PM；不发布 crate、不部署镜像、不轮换服务凭据；不将 Cargo.toml 声明直接当作已部署版本。

## Initial evidence
- AI-PM Cargo.toml 当前声明三个 digua_* crates 均为 1.9.0，registry=kellnr。
- AI-PM plan.md 记录 LMMS 1.9.0 集成，部分 SDK 升级和部署步骤仍待完成。
- LMMS docs-site/ai-context.md 最后核验日期为 2026-10-30，早于 AI-PM 1.9.0 集成记录，存在状态快照过期风险。
- plan.md 仍保留 1.8.6 历史集成上下文，需用 lockfile、registry 和部署证据厘清。

## Deliverables
Declared/locked/published/deployed version matrix；SDK API compatibility and call-site map；LMMS service/auth contract map；version/documentation drift and security follow-ups；upgrade recommendations without implementation.

## Acceptance
每个 SDK 明确 manifest、lockfile、registry、deployed versions；关键调用点有源码和测试证据；未知发布/部署版本标 Unknown；不因版本差异自动升级。

## Dependencies
DEV-TASK-004 Artifact。
