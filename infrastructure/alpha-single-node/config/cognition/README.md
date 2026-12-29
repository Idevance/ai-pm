# congition 认知读取服务配置（pc-service / projc-service / kb-service）

本目录以只读方式挂载到三个服务容器的 `/etc/congition`。配置文件不含密钥：
服务只从环境变量读取 JWT 共享密钥（`AI_PC_JWT_SECRET` / `AI_PROJC_JWT_SECRET` /
`AI_KB_JWT_SECRET`），与 `pm-api` 的 `AI_PM_*_READ_JWT_SECRET` 同值。

| 服务 | 配置 | 容器内数据路径 | 宿主目录（可经 alpha.env 覆盖） |
|---|---|---|---|
| `pc-service` | `pc-config.json` | `/var/lib/congition/pc/anchors/<product_id>`、`/var/lib/congition/pc-data` | `CONGITION_PC_ANCHORS_DIR`（默认 `./data/cognition/pc/anchors`）、`CONGITION_PC_DATA_DIR`（默认 `./data/cognition/pc/data`） |
| `projc-service` | `projc-config.json` | `/var/lib/congition/projc/repo` | `CONGITION_PROJC_REPO_DIR`（默认 `./data/cognition/projc/repo`） |
| `kb-service` | `kb-config.json` | `/var/lib/congition/kb/repo` | `CONGITION_KB_REPO_DIR`（默认 `./data/cognition/kb/repo`） |

PC 的每个 Product 需要在 `pc-config.json` 的 `anchors` 追加
`{"anchor_id": "product:<product_id>", "root": "/var/lib/congition/pc/anchors/<product_id>"}`，
并在宿主 `CONGITION_PC_ANCHORS_DIR` 下准备同名目录；`anchors: []` 时服务可启动，
PC 读取返回 404（未配置 anchor）。`allowed_tenants: []` 表示不按租户收窄。

KB 仓库按 `documents/**/*.md` 布局（front matter 必填 `id`）；ProjC 仓库按
`projects/<project-id>/...` 布局；PC anchor 仓库对象目录默认 `objects`。宿主目录为空时
服务仍可启动，部署后把权威 Markdown 仓库内容放入默认目录或通过 env 指向已有目录。