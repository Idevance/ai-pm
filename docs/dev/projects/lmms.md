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
- 之前对话中出现过 1.8.6；AI-PM 的 `plan.md` 又记录了 1.9.0 相关集成信息。当前实际发布、锁定和部署版本需要通过仓库、registry 和运行环境证据确认。

## Current Status

`Not yet assessed`. DEV-TASK-001 将核对当前 release/tag、SDK package、AI-PM Cargo.lock / 配置、CI 与部署版本。

## Evidence / Follow-up

- DEV-GOAL-001 / DEV-TASK-001
- 待补充：版本兼容矩阵、AI-PM 依赖升级状态、SDK 调用链和集成测试。
