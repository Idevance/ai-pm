# Project: LMMS

- Project key: `lmms`
- Repository: [luqizheng/lmms](https://github.com/luqizheng/lmms)
- Initial default branch: `main` (GitHub 元数据已核验)
- Relationship: AI-PM 的 LMMS SDK / 服务集成项目

## Purpose

为 AI-PM 提供 LMMS 能力与 SDK 接入。AI-PM 应直接消费正式发布的 LMMS SDK/API，而不是依赖未发布分支或复制实现。

## Integration Boundaries

- LMMS 的服务与 SDK 契约以仓库正式版本、发布包和兼容性说明为准。
- AI-PM 的锁定依赖版本、适配层和运行部署版本必须可追溯。
- 版本升级需要检查 API 兼容、测试覆盖和部署一致性；不得仅凭仓库 HEAD 推断实际使用版本。
- AI-PM 当前 Cargo.toml 已声明 digua_common_jwt / digua_common_consul / digua_file_sdk 1.9.0，registry=kellnr；AI-PM plan.md 记录 1.9.0 集成，但部分 SDK 发布/部署步骤仍待完成。Cargo.toml 声明不等于锁定、registry 可用或部署版本。

## Current Status

`Discovery in progress`. LMMS 当前 README 提供 Rust SDK 和 File Service / token-service 等服务入口；其 ai-context 快照最后核验日期为 2026-10-30，可能落后于 1.9.0 集成记录。AI-PM manifest 与 Cargo.lock 均已核实为 1.9.0，且 lockfile 来源为内部 Kellnr；cognivance-sem-sdk/protocol 与 cognivance-artifact-client 也已锁定 0.1.0。实际 registry 可用性和部署镜像/服务版本仍待核验。当前无 Open PR。详见 DEV-TASK-005。

## Evidence / Follow-up

- DEV-GOAL-001 / DEV-TASK-005
- 关键待核验：manifest vs Cargo.lock vs Kellnr vs deployed version、实际调用点、File Service 和 service-jwt/bootstrap 契约、LMMS 安全审计 follow-ups。
