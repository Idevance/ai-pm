# deploy-alpha —— Idevance 1.0 alpha 单机最小编排（已实施）

> **已实施（2026-12-19 1.0 alpha 首次部署在 10.1.1.20 使用本目录编排；Owner 授权链见
> dev-ai-om DEV-决策-014 与 DEV-TASK-082 状态日志）。** 本目录由 DEV-TASK-082 增量 1 候选稿
> 经增量 2 预检与增量 3 实际部署修订后落入 ai-pm 仓库；独立评审补做中（DEV-REVIEW-076 覆盖
> 初稿，实施差异见下方「实际部署镜像清单」）。
> 方案与依据见上一级的 `1.0-alpha-单机部署方案-草案-V1.md`。

- 首次部署实际版本（2026-12-19）：ai-pm master `81c7dc299841daf0b3e128d8fa5582050408b702`（含 DEV-TASK-084）；ai-pm-frontend main `ca5c4db164fc895b371eb47e05cf53355de0acba`（含 DEV-TASK-083）；infra main `f7343c54afd08a6447f6def396348f98006b0ea4`
- 起草日期：2026-12-19
- 核实状态：已用于实际部署（启动前经两项目 `docker compose config | grep image:` 钉版断言；增量 2 证据见 dev-ai-om `result/DEV-TASK-082/preflight/`）

## 1. 这些文件应落到哪里

建议落入 ai-pm 仓库的 `infrastructure/alpha-single-node/`（沿用 `infrastructure/full-dev/` 以部署场景命名目录的惯例，独立成目录，不改动 `full-dev/`）：

| 本目录文件 | 拟落入路径 | 作用 |
|---|---|---|
| `docker-compose.alpha.yml` | `infrastructure/alpha-single-node/docker-compose.alpha.yml` | ai-pm 自有服务 + congition 认知读取服务的最小编排 |
| `config/cognition/` | `infrastructure/alpha-single-node/config/cognition/` | pc/projc/kb-service 的 JSON 配置（不含密钥）与部署说明 |
| `lmms-overlay.yml` | `infrastructure/alpha-single-node/lmms-overlay.yml` | 叠加在 infra 部署单元之上的最小差异片 |
| `.env.example` | `infrastructure/alpha-single-node/.env.example` | 环境样例，只有占位符 |
| `gateway/pm.router.toml` | `infrastructure/alpha-single-node/gateway/pm.router.toml` | ai-pm 自有的网关路由 |
| `gateway/egress_map.pm-api.toml` | `infrastructure/alpha-single-node/gateway/egress_map.pm-api.toml` | pm-api 的 egress_map 条目 |
| `README.md` | `infrastructure/alpha-single-node/README.md` | 本说明 |

## 2. 与 LMMS 部署单元的关系

LMMS 平台服务（PostgreSQL、Redis、token-service、iam-service、api-gateway）**不在本目录定义**。它们复用 infra 仓库的 `examples/docker-deploy-full/`：把该目录在 infra 精确提交上的内容原样拷到主机，作为独立目录使用。本目录只提供 `lmms-overlay.yml`，在同一 compose 项目内叠加四处差异：

1. api-gateway 改用 ai-pm 侧装配的路由与主配置（加入 `/v1/pm/*`、`/mcp` 路由和 pm-api 的 egress 条目）；
2. api-gateway 的宿主端口改为可配置；consul 不占宿主端口；
3. 三个 LMMS 服务的镜像固定为本机构建产物（`pull_policy: never`）；
4. 置空 `SERVICE_NAME`（不部署 consul 时关闭自注册），清空 iam-service 仅仓内开发用的挂载。

两个 compose 项目（LMMS 为 `superpowers-full`，ai-pm 为 `ai-pm-alpha`）通过外部 Docker 网络 `superpowers` 以容器名互访；前端镜像内的 nginx 按 `api-gateway:3000` 与 `pm-api:8090` 反代。

## 3. 主机上的目录布局（建议）

```
/opt/idevance-alpha/
├── lmms/            infra examples/docker-deploy-full 在精确提交上的原样拷贝
│   ├── .env         由 lmms/.env.example 生成；不入库；0640
│   └── config/token-service/service-bootstrap.json   由 .example 生成；不入库；0640
├── ai-pm/           本目录内容的拷贝
│   ├── alpha.env    由 .env.example 生成；不入库；0640
│   ├── config/cognition/   认知服务 JSON 配置（无密钥）
│   └── data/cognition/     默认的 PC/ProjC/KB 内容仓库与 PC 运行数据目录（或由 alpha.env 指向已有目录）
├── gateway/         网关配置的装配产物（见 §5）
│   ├── api-gateway.toml
│   └── routes/*.toml
└── images/          docker load 用的镜像包（校验后可删除）
```

## 4. 准备 alpha.env

```bash
cd /opt/idevance-alpha/ai-pm
cp .env.example alpha.env && chmod 0640 alpha.env
# 逐项替换 __SET_BY_OPS__；不要把真实值写回 .env.example
```

`alpha.env` 对两个 compose 项目都传入。它不含 `DATABASE_URL` 与 `POSTGRES_*`：这两个项目共用 LMMS 部署单元的 `.env`，保证 ai-pm 与 LMMS 连接同一个 PostgreSQL。

### 密钥生成（只写方法，不写取值）

在主机上生成。结果只写入 0640 的 env 文件或 seed 文件，不得出现在其他文件、工单、证据或聊天记录中（重定向写入，例如 `umask 077; openssl rand -hex 32 > /root/.aipm-secret-key.tmp`，再手工并入 env 文件并删除临时文件）：

| 用途 | 生成方法 | 约束 |
|---|---|---|
| `AI_PM_SECRET_KEY` | `openssl rand -hex 32` | 首次生成后保持不变；更换会使库内已封存的 LLM Key、SSH 私钥不可解 |
| `AI_PC_JWT_SECRET` / `AI_PROJC_JWT_SECRET` / `AI_KB_JWT_SECRET` | 每把各执行一次 `openssl rand -hex 32` | 三把互相独立、均 ≥ 32 字节；AIPM 出站签发与各认知服务入站验签共用同值 |
| LMMS `POSTGRES_PASSWORD`、`RABBITMQ_DEFAULT_PASS` | `openssl rand -hex 16` | 会拼进 `DATABASE_URL`，必须是 URL 安全字符 |
| `service-bootstrap.json` 中每个 owner 的 token | 每个_owner_各执行一次 `openssl rand -hex 48` | 每个 owner 独立随机；不得保留模板占位值；不得多个 owner 共用一个值 |

`service-bootstrap.json` 至少须含 `owner` 为 `iam-service` 的一项，其 token 与 LMMS `.env` 中 `IAM_DEV_BT` 完全一致；token-service 启动时校验，缺失即拒绝启动（infra `services/token-service/src/models/service_jwt_grant.rs:36-38,163-192`）。

## 5. 网关配置装配

infra 部署单元里的网关配置不知道 pm-api。装配时保持 infra 部署单元原样，在另一个目录生成合并结果：

```bash
set -eu
A=/opt/idevance-alpha
mkdir -p "$A/gateway/routes"
cp "$A/lmms/config/api-gateway/routes/"*.toml "$A/gateway/routes/"
cp "$A/ai-pm/gateway/pm.router.toml" "$A/gateway/routes/"
cat "$A/lmms/config/api-gateway/api-gateway.toml" \
    "$A/ai-pm/gateway/egress_map.pm-api.toml" > "$A/gateway/api-gateway.toml"
# 核对：路由目录应比 infra 多出且仅多出 pm.router.toml；主配置只多出 pm-api 一行
diff -rq "$A/lmms/config/api-gateway/routes" "$A/gateway/routes"
diff  "$A/lmms/config/api-gateway/api-gateway.toml" "$A/gateway/api-gateway.toml"
```

然后在 `alpha.env` 中填入绝对路径：

```
AIPM_GATEWAY_ROUTES_DIR=/opt/idevance-alpha/gateway/routes
AIPM_GATEWAY_CONFIG=/opt/idevance-alpha/gateway/api-gateway.toml
```

## 6. 启动（顺序敏感；完整 runbook 见方案文档 §8）

```bash
A=/opt/idevance-alpha

# 0) 外部网络
docker network create superpowers

# 1) LMMS：先中间件，再 token-service，最后 iam-service 与 api-gateway；每步等健康后再进行下一步
#    （等待循环与每步的判据见方案文档 §8 第 3–6 步：显式 `until docker inspect … = healthy` 循环；
#      容器名形如 superpowers-full-postgres-1，以 docker compose ps 实际输出为准）
cd "$A/lmms"
LM="docker compose -p superpowers-full --env-file .env --env-file .image.env --env-file $A/ai-pm/alpha.env \
  -f docker-compose-infra.yml -f docker-compose-services.yml -f docker-compose-services.prod.yml \
  -f $A/ai-pm/lmms-overlay.yml"
# 先渲染核对，再启动
$LM config --quiet
$LM up -d --no-build postgres redis
$LM up -d --no-build token-service
$LM up -d --no-build iam-service api-gateway

# 2) 注册首个 LMMS 用户并取得其 id（见方案 §8.6）；把 AI_PM_FIRST_ADMIN_TENANT / _SUBJECT 填入 alpha.env

# 3) ai-pm：先 pm-api（启动时应用全部迁移），健康后再起其余三个
#    pm-api 的 depends_on 会一并拉起 pc-service / projc-service / kb-service；
#    首次部署前先把三个镜像按精确提交构建并 load 到本机，内容仓库放入 CONGITION_*_DIR。
cd "$A/ai-pm"
AP="docker compose -p ai-pm-alpha --env-file $A/lmms/.env --env-file alpha.env -f docker-compose.alpha.yml"
$AP config --quiet
$AP up -d pm-api
$AP up -d pm-worker ai-pm-worker ai-pm-frontend
```

认知服务镜像构建（在 congition 仓库根，来源提交须记入 alpha.env 的 `CONGITION_COMMIT`）：

```bash
docker build --target runtime-pc-service    -t aipm/pc-service:git-<short>    .
docker build --target runtime-projc-service -t aipm/projc-service:git-<short> .
docker build --target runtime-kb-service    -t aipm/kb-service:git-<short>    .
```

上例中 `$LM`、`$AP` 是为了排版写成的变量；实际执行时应把命令写全，或定义为 shell 函数（`lm() { docker compose … "$@"; }`），避免变量分词带来的歧义。

## 7. 健康检查

| 服务 | 方式 | 期望 |
|---|---|---|
| postgres、redis | `docker compose -p superpowers-full ps` | `healthy`（infra compose 自带探针） |
| token-service、iam-service、api-gateway | 同上 | `healthy`（镜像自带 HEALTHCHECK） |
| api-gateway 对外 | `curl -fsS http://<DEPLOY_HOST>:<LMMS_GATEWAY_HOST_PORT>/health` | `{"status":"ok"}` |
| pm-api | 经网关 `curl -fsS http://<DEPLOY_HOST>:<LMMS_GATEWAY_HOST_PORT>/v1/pm/health` | `{"status":"ok","service":"pm-api"}` |
| ai-pm-frontend | 浏览器或 `curl -fsS http://<DEPLOY_HOST>:<AIPM_FRONTEND_HOST_PORT>/` | 返回首页 HTML |
| pm-worker、ai-pm-worker | 无 HTTP 探针；看 `docker logs` 的 `started` 行与容器 `Up` 状态 | 持续运行、无重启循环 |
| pc-service、projc-service、kb-service | `docker compose ... ps` 为 Up；`docker logs` 出现 `listening on`；容器内 `GET /health` 返回 `{"status":"ok","service":"pc|projc|kb"}`（不发布宿主端口） | 持续运行、无重启循环 |

`docker-compose.alpha.yml` 中 pm-api 与前端的 healthcheck 尚未实测（运行时镜像里可用的探测命令未验证）。不可用时删除对应段落，以上表的宿主侧探测为准。

## 8. 停止与回滚

```bash
cd /opt/idevance-alpha/ai-pm  && docker compose -p ai-pm-alpha --env-file $A/lmms/.env --env-file alpha.env -f docker-compose.alpha.yml down
cd /opt/idevance-alpha/lmms   && docker compose -p superpowers-full --env-file .env --env-file .image.env --env-file $A/ai-pm/alpha.env \
  -f docker-compose-infra.yml -f docker-compose-services.yml -f docker-compose-services.prod.yml -f $A/ai-pm/lmms-overlay.yml down
```

`down` 保留命名卷（ai-pm 的 `ai-pm-alpha_aipm_knowledge`；LMMS 的 `superpowers_postgres_data`、`superpowers_redis_data`、`superpowers_token-keys`——token-service 的 JWT 签发密钥卷，删除会使已签发令牌全部失效并强制重新播种）。删除卷须另行确认，不在本草案授权范围内。不要在 10.1.1.20 上运行 ai-pm 仓库的 `infrastructure/scripts/deploy-remote.sh`：它会自行安装软件包并执行 `docker image prune -f`，会波及本任务之外的主机资源（`deploy-remote.sh:38-60,323-324`）。

## 9. 尚未评审与尚未核实的事项

- 全部文件未经独立评审；2026-12-30 接入 congition 认知读取服务后在开发机执行过 `docker compose config` 渲染校验，目标主机上的镜像构建、启动与读取链路仍未实机验证。
- `!override` 的合并行为（清空 ports / volumes）依据 Compose 文档语义，未在目标主机的 Compose 版本上实测。
- `docker-compose.alpha.yml` 中 pm-api、前端的 healthcheck 命令未在真实镜像中运行过。
- infra 的 compose 文件对未启动的服务同样做整份插值：`RABBITMQ_DEFAULT_PASS` 等带 `:?` 的变量在最小集合下是否仍为必填，须以 `docker compose config` 实测确认。
- 从 infra main 构建三个 LMMS 镜像（musl 构建）未实测；builder 镜像与基础镜像的可达性取决于主机网络。
- 本目录不包含：file-service、consul、RabbitMQ、可观测性栈的接入方式；它们在方案文档 §3 中列为可选或不部署。


## 实际部署镜像清单（2026-12-19，10.1.1.20）

| 镜像与标签 | 来源 | 构建输入 |
|---|---|---|
| `aipm/pm-api:git-81c7dc29`（360MB） | 开发机构建 → save/load | ai-pm master `81c7dc29`（含 DEV-TASK-084），`--target runtime-pm-api` |
| `aipm/pm-worker:git-81c7dc29`（140MB） | 同上 | `--target runtime-pm-worker` |
| `aipm/ai-pm-worker:git-81c7dc29`（299MB） | 同上 | `--target runtime-ai-pm-worker` |
| `aipm/ai-pm-frontend:git-ca5c4db`（66.3MB） | **主机构建**（基础镜像见下） | ai-pm-frontend main `ca5c4db`（含 DEV-TASK-083），NODE_IMAGE/NGINX_IMAGE 见下 |
| `idevance/api-gateway:git-f7343c5`（48.5MB） | 开发机构建 → save/load | infra main `f7343c54`，BUILDER_IMAGE=`192.168.2.182:8000/builder/rust:1.96-slim-musl`、BASE_REGISTRY=`192.168.2.182:8000/builder`（均为开发机本地镜像） |
| `idevance/token-service:git-f7343c5`（76.1MB） | 同上 | 同上 |
| `idevance/iam-service:git-f7343c5`（117MB） | 同上 | 同上 |

中间件与前端基础镜像（第三方，来源与 provenance）：

| 镜像（compose 引用标签） | 实际来源 | 说明 |
|---|---|---|
| `harbor.kudi.inter:8000/official/rabbitmq:4.2.0-management`（275MB） | Harbor 匿名拉取（主机） | **RabbitMQ 4.2**（经 alpha.env 末段 `IMAGE_RABBITMQ` 覆盖 3.13） |
| `zhcoder-docker-registry.com:8000/official/postgres:16` | aityp 镜像源拉取后重打标签：`swr.cn-north-4.myhuaweicloud.com/ddn-k8s/docker.io/postgres:16`（431.58MB，linux/amd64） | Docker Hub 大镜像拉取不稳的替代源 |
| `zhcoder-docker-registry.com:8000/official/redis:7-alpine` | aityp：`swr.cn-north-4.myhuaweicloud.com/ddn-k8s/docker.io/redis:7-alpine`（41.21MB）；Harbor 同款亦已就位 | 二选一 |
| `zhcoder-docker-registry.com:8000/builder/node:v24-alpine` | zhcoder 拉取（主机） | 前端构建 NODE_IMAGE |
| `zhcoder-docker-registry.com:8000/official/nginx:alpine` | zhcoder 拉取（主机） | 前端构建 NGINX_IMAGE |

## 实际部署差异（相对初稿）

1. `up` 命令带 `--pull never`：compose v2 会对全部服务做 registry manifest 解析，远端 manifest 缺 linux/amd64 时即使本地有镜像也报错——镜像先就位、启动禁拉取。
2. `--pull never` 在 v2.39 是 `up` 的 flag（不是顶层 flag）；alpha.env 末段以 `IMAGE_RABBITMQ` 覆盖 rabbitmq 为 Harbor 4.2。
3. 端口定案：前端 8092、网关 3000（预检确认空闲；D14-11 关闭）。
4. rabbitmq 升级为 4.2：compose 挂载的 definitions.json / rabbitmq.conf 沿用 infra 原文件；如 4.2 对 3.13 时代的配置有兼容问题，按容器日志处置并在本文件记录。

## 2026-12-30 congition 认知读取服务接入（待实机部署）

- 新增同 compose 项目的 `pc-service` / `projc-service` / `kb-service`（`pull_policy: never`，端口仅容器内 8091/8092/8093）；`pm-api` 通过 `AI_PM_PC_READ_*` / `AI_PM_PROJC_READ_*` / `AI_PM_KB_READ_*` 访问，不再以 503 表示未配置。
- 占用新增镜像变量 `IMAGE_PC_SERVICE` / `IMAGE_PROJC_SERVICE` / `IMAGE_KB_SERVICE`（tag 约定 `git-<7 位短提交>`）与密钥 `AI_PC_JWT_SECRET` / `AI_PROJC_JWT_SECRET` / `AI_KB_JWT_SECRET`。
- 配置文件挂载 `./config/cognition`；内容仓库默认 `./data/cognition/{pc/anchors,projc/repo,kb/repo}`，可用 `CONGITION_*_DIR` 指向已有目录。PC 的 Product anchor 需编辑 `config/cognition/pc-config.json` 的 `anchors` 后重启 `pc-service`（见该目录 README）。
- 以上变更尚未在 10.1.1.20 实机构建/启动验证；部署前须按 §6 重新构建/传入三个镜像并核对 `docker compose config`。
