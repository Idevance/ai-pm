# Managed Projects

本目录登记 DEV-GOAL-001 下需要持续协同的关联项目。这里记录的是 AI-PM 自身开发管理视角中的项目关系，不会自动创建 AI-PM 运行时的 Project/Product 实体，也不代表已连接、授权或验证了对应仓库。

## Projects

| Project | Purpose | Repositories | Discovery Task |
|---|---|---|---|
| [SEM](sem.md) | 执行基础设施与执行消息/调度权威 | luqizheng/smark-sem | [DEV-TASK-002](../tasks/DEV-TASK-002-sem-integration-discovery.md) |
| [Runner](runner.md) | Windows / Linux 执行端（一个 Project，两个仓库） | luqizheng/smark-window-runner, luqizheng/smark-linux-runner | [DEV-TASK-003](../tasks/DEV-TASK-003-runner-integration-discovery.md) |
| [Artifact](artifact.md) | 通用 Artifact 存储、版本和引用服务 | luqizheng/smark-artifact-service | [DEV-TASK-004](../tasks/DEV-TASK-004-artifact-integration-discovery.md) |
| [LMMS](lmms.md) | AI-PM 使用的 LMMS SDK / 服务集成 | luqizheng/lmms | [DEV-TASK-005](../tasks/DEV-TASK-005-lmms-integration-discovery.md) |
| [MCP](mcp.md) | 外部 Harness / Agent 接入与工具执行边界 | luqizheng/smark-mcp | [DEV-TASK-006](../tasks/DEV-TASK-006-mcp-integration-discovery.md) |

## Repository Registry

| Repository | Role | Default branch / visibility |
|---|---|---|
| [smark-sem](https://github.com/luqizheng/smark-sem) | SEM 服务与协议 | main / public |
| [smark-window-runner](https://github.com/luqizheng/smark-window-runner) | Windows Runner | main / private |
| [smark-linux-runner](https://github.com/luqizheng/smark-linux-runner) | Linux Runner | main / private |
| [smark-artifact-service](https://github.com/luqizheng/smark-artifact-service) | Artifact Service | main / public |
| [lmms](https://github.com/luqizheng/lmms) | LMMS SDK / service | main / public |
| [smark-mcp](https://github.com/luqizheng/smark-mcp) | MCP server 与 AI-PM 工具集成 | main / private |

GitHub 元数据已于 2026-12-07 核验仓库存在性、默认分支和可见性；不代表代码、CI、发布或部署已通过核验。

## Maintenance Rules

- 项目边界与仓库边界分开登记：一个 Project 可包含多个仓库；一个仓库不得因出现在此处就被视为已完成集成。
- 默认分支 HEAD、Open PR、CI 和发布版本应在调查时实时核对；Draft PR 仅是提案/分支证据。
- 各仓库正式架构和实现事实以其默认分支及正式发布为准。
- AI-PM 与各项目之间的接口契约、依赖版本、验收和部署证据应链接到对应 Task / Requirement / Evidence。
- 不因登记项目而授权跨仓库写入、合并、发布或部署。
