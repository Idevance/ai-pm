# Managed Projects

本目录登记 DEV-GOAL-001 下需要持续协同的关联项目。这里记录的是 AI-PM 自身开发管理视角中的项目关系，不会自动创建 AI-PM 运行时的 Project/Product 实体，也不代表已连接、授权或验证了对应仓库。

## Projects

| Project | Purpose | Repositories |
|---|---|---|
| [SEM](sem.md) | 执行基础设施与执行消息/调度权威 | `luqizheng/smark-sem` |
| [Runner](runner.md) | Windows / Linux 执行端 | `luqizheng/smark-window-runner`, `luqizheng/smark-linux-runner` |
| [Artifact](artifact.md) | 通用 Artifact 存储、版本和引用服务 | `luqizheng/smark-artifact-service` |
| [LMMS](lmms.md) | AI-PM 使用的 LMMS SDK / 服务集成 | `luqizheng/lmms` |

## Repository Registry

| Repository | Role | Default branch |
|---|---|---|
| [smark-sem](https://github.com/luqizheng/smark-sem) | SEM 服务与协议 | `main` (GitHub 元数据已核验) |
| [smark-window-runner](https://github.com/luqizheng/smark-window-runner) | Windows Runner | `main` (private，已核验) |
| [smark-linux-runner](https://github.com/luqizheng/smark-linux-runner) | Linux Runner | `main` (private，已核验) |
| [smark-artifact-service](https://github.com/luqizheng/smark-artifact-service) | Artifact Service | `main` (public，已核验) |
| [lmms](https://github.com/luqizheng/lmms) | LMMS SDK / service | `main` (public，已核验) |
| [smark-mcp](https://github.com/luqizheng/smark-mcp) | MCP server 与 AI-PM 工具集成 | `main` (private，已核验) |
| [smark-mcp](https://github.com/luqizheng/smark-mcp) | AI-PM 外部 Harness / Agent 接入的 MCP 集成依赖 | 待核验 |

AI-PM 本仓库为主项目，见 [DEV-GOAL-001](../goals/DEV-GOAL-001-ai-pm-self-development.md)。

## Maintenance Rules

- 项目边界与仓库边界分开登记：一个 Project 可包含多个仓库；一个仓库不得因出现在此处就被视为已完成集成。
- 仓库 URL、默认分支、当前 HEAD、Open PR、CI 和发布版本应在执行调查时实时核对；本表中的默认分支仅为初始登记值。
- 各仓库的正式架构和实现事实以其默认分支及正式发布为准；Draft PR 仅是提案/分支证据。
- AI-PM 与各项目之间的接口契约、依赖版本、验收和部署证据应链接到对应 Task / Requirement / Evidence，不在此重复复制。
- 不因登记项目而授权跨仓库写入、合并、发布或部署。
