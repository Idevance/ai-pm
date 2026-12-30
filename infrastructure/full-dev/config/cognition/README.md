# congition 认知读取服务配置（pc-service / projc-service / kb-service）

本目录以只读方式挂载到三个服务容器的 `/etc/congition`。配置文件不含密钥：
服务只从环境变量读取 JWT 共享密钥（`AI_PC_JWT_SECRET` / `AI_PROJC_JWT_SECRET` /
`AI_KB_JWT_SECRET`），与 `pm-api` 的 `AI_PM_*_READ_JWT_SECRET` 同值。

## 服务与数据目录

| 服务 | 配置 | 容器内数据路径 | 宿主目录（可经 .env 覆盖） |
|---|---|---|---|
| `pc-service` | `pc-config.json` | `/var/lib/congition/pc/anchors/<product_id>`（每个 Product 一个 PC anchor 仓库）+ `/var/lib/congition/pc-data`（可重建运行数据） | `CONGITION_PC_ANCHORS_DIR`（默认 `./data/cognition/pc/anchors`）、`CONGITION_PC_DATA_DIR`（默认 `./data/cognition/pc/data`） |
| `projc-service` | `projc-config.json` | `/var/lib/congition/projc/repo`（单一 ProjC 仓库，`projects/<project-id>/...`） | `CONGITION_PROJC_REPO_DIR`（默认 `./data/cognition/projc/repo`） |
| `kb-service` | `kb-config.json` | `/var/lib/congition/kb/repo`（KB 仓库，`documents/**/*.md`） | `CONGITION_KB_REPO_DIR`（默认 `./data/cognition/kb/repo`） |

## PC anchors

`pc-config.json` 的 `anchors` 是数组；每个 Product 需要一个 `product:<product_id>`
锚点。部署方为 Product 准备 anchor 仓库目录（放在宿主
`CONGITION_PC_ANCHORS_DIR/<product_id>`），然后在 `pc-config.json` 的 `anchors` 里追加：

```json
{"anchor_id": "product:<product_id>", "root": "/var/lib/congition/pc/anchors/<product_id>"}
```

修改后重启 `pc-service`。`anchors: []` 仅保证服务可启动；此时 PC 读取请求返回
404（anchor 未配置）。`allowed_tenants: []` 表示不按租户过滤，需要租户收窄时在部署
配置中列出允许的 tenant id 字符串。

## 仓库内容

- KB：`<KB 仓库>/documents/**/*.md`，front matter 含 `id`（必填）、`title`、`summary`、`tags`、`keywords`。
- ProjC：`<ProjC 仓库>/projects/<project-id>/...`（DomainObject 定义按 ProjC 契约布局）。
- PC：每个 Product anchor 仓库按 PC V1 anchor 布局（对象目录 `catalog_dir` 默认 `objects`）。

宿主目录为空时服务仍可启动，列表返回空或按各服务契约报错；部署后把对应的权威
Markdown 仓库内容放进默认目录（或通过 `.env` 指向已有目录）。