# WP-UIUX-01-R1-0 · ENV-BUILD（阶段 B/C 构建与验证报告）

- RUN_ID：`uixr10-1796018050497-jrtery`
- 构建时间：2026-11-30 13:55~14:10 +0800
- 前置：`WP-UIUX-01-R1-0-ENV-INVENTORY.md`（阶段 A 放行结论）

## 1. 代码基线证据链

| 环节 | 值 |
|---|---|
| Git worktree | `C:/projects/ai-pm-uiux-r1-0-audit`（`git worktree add`，detached HEAD） |
| worktree HEAD | `7fc02cc795ba1be1f4ba6cee9e7f1f956e709a44`（2026-11-29 22:49:44 +0800，chore(deploy) 四服务镜像引用固化） |
| worktree 脏文件 | 0（`git status --porcelain` 为空） |
| 与审计 HEAD 关系 | `7fc02cc7..45616050` 共 5 提交全部为 docs(audit)（194 files/6330 insertions 全在 docs/audit/，0 代码文件） |
| 基线误认排除 | 未使用 `3e5e56d3`（纯审计文档提交）作构建源 |

## 2. Compose 独立环境（阶段 B）

| 项 | 值 |
|---|---|
| Compose project | `ai-pm-uiux-r1-0`（override 文件顶层 `name` + `-p` 双保险） |
| 服务数 | 18（infra 4 + lmms 基座 10 + ai-pm 4）；**刻意排除 observability 片**（其 `container_name` 写死，与现役栈必然冲突） |
| Compose 文件 | `-f docker-compose-infra.yml -f docker-compose-services.yml -f docker-compose-services.prod.yml -f docker-compose.ai-pm.yml -f docker-compose.audit-override.yml`（前四份 = worktree 基线原版，零修改） |
| override 文件 | `C:/projects/ai-pm-uiux-r1-0-audit-env/docker-compose.audit-override.yml`（**在 worktree 与业务仓之外**，避免进入构建上下文） |
| env files | `.image.env`（原样复制）+ `.audit.env`（自 full-dev `.env` 复制后仅改 4 键：`POSTGRES_PASSWORD`→新随机值、`POSTGRES_DB`→`aipm`、`DATABASE_URL`→`postgres://postgres:<新口令>@postgres:5432/aipm`、`RUSTFS_PUBLIC_ENDPOINT`→`http://rustfs.local:9001`；其余键含 lmms bootstrap tokens/AI_PM 开关与现役 full-dev 同值） |
| 网络 | `ai-pm-uiux-r1-0_net`（新建 external network；compose 键名保持 `superpowers`）——与现役 `superpowers` 网络零交集，容器 DNS 不可能解析到原 full-dev 服务 |
| 卷 | 全部改名：`uixr10_{postgres,consul,redis,rabbitmq,rustfs}_data` + `uixr10_aipm_knowledge`——现役 `superpowers_*`/`infrastructure_*` 命名卷零复用 |
| 宿主端口（全部绑 127.0.0.1，经 `ports: !override`） | 前端 **8093** / pm-api **8094** / api-gateway **8095** / rustfs **9001**；其余服务无宿主暴露（沿用 prod 片收口） |
| 数据库 | 审计栈自有 postgres 容器（official/postgres:16）+ 全新卷 `uixr10_postgres_data`，库名 `aipm`，独立随机口令——**与 full-dev `postgres` 库、aipm-dev-postgres(16433) 完全隔离** |

`docker compose config --format json` 已核验：network/volume 名、4 端口映射、`POSTGRES_DB=aipm`、ai-pm 服务镜像指均如上（报告不含任何敏感值）。

## 3. 镜像构建（阶段 C）

### 3.1 构建命令与参数（四个镜像共用一套）

```bash
cd C:/projects/ai-pm-uiux-r1-0-audit   # worktree 根 = 构建上下文
docker --context=default buildx build --builder default \
  --build-context rust:1-slim=docker-image://rust:1.96-slim-bookworm \
  --build-context debian:trixie-slim=docker-image://debian:bookworm-slim \
  --build-context alpine:3.21=docker-image://192.168.2.182:8000/official/alpine:3.21 \
  --target <runtime-pm-api|runtime-pm-worker|runtime-ai-pm-worker|runtime-web> \
  -t uixr10/<name>:uiux-r1-0-7fc02cc7 \
  --label org.opencontainers.image.revision=7fc02cc795ba1be1f4ba6cee9e7f1f956e709a44 .
```

- Dockerfile：worktree 根 `Dockerfile`（基线版，四 target 共用 build 阶段）；构建上下文按 `.dockerignore`（基线）排除 docs/、target/、node_modules/ 等。
- **基镜像受控替换（受控偏差，显式记录）**：docker.io 网络黑洞（`auth.docker.io` 拒连；全公网 HTTPS 不通，含公共镜像代理；内网 Harbor 无 rust/debian trixie 缓存）→ 以本地已有镜像替换三处 FROM：`rust:1-slim`→`rust:1.96-slim-bookworm`(e18a79fc84df)、`debian:trixie-slim`→`debian:bookworm-slim`(734a72b3d614)、`alpine:3.21`→内网 Harbor 同名镜像(bc21487101ae，与官方同镜像)。**构建/运行两阶段同步替换保持 GLIBC 自洽**（原 Dockerfile 的约束是"构建与运行必须同 Debian 大版本"，bookworm↔bookworm 满足）；业务代码层不受 OS 层影响。rustc=1.96（原 trixie `rust:1-slim` 版本号未知，Cargo.lock 锁定依赖不受影响）。
- Cargo 依赖源：kellnr `192.168.2.12:16444`（私有 digua_* crates）+ rsproxy（公共 crates，实测 200 可达）；apt 走 tuna（200 可达）。

### 3.2 前端 dist 宿主构建（runtime-web 前置）

| 项 | 值 |
|---|---|
| 命令 | `pnpm install --frozen-lockfile`（6.1s）→ `pnpm build`（= build:packages @digua/contracts+@digua/http → sync-vditor-assets → vite build，`✓ built in 2.42s`） |
| 工具链 | pnpm 12.21.0 / node v24.16.0；npm registry = 内网 Verdaccio `http://192.168.2.12:14873/`（ai-frontend/.npmrc 基线原文） |
| mock 门禁 | 未设 `VITE_USE_MOCK`；release-guard 构建期通过（构建成功即证明）；dist 内 136 个 JS chunk |
| 内容抽验 | 镜像内 `index.html` `<title>Cognivance</title>` ✓（基线代码特征；旧镜像为 "AI R&D Workspace"）、`user-scalable` 仍在（A11Y-01 基线未修复=预期） |

### 3.3 镜像清单与 digest

| 镜像 | Image ID (sha256) | Manifest Digest | 大小 | revision label |
|---|---|---|---|---|
| `uixr10/pm-api:uiux-r1-0-7fc02cc7` | fed5dc5e9271 | fed5dc5e927174e29623545a5f4b09d3fc003bf5752cade909aef7d3ee748d04 | 317 MB | 7fc02cc795ba…✓ |
| `uixr10/pm-worker:uiux-r1-0-7fc02cc7` | 16ecc3c39ba6 | 16ecc3c39ba678d03a3fda4bbbaf58feb9c4976e1b712d057df96c7d47bfe5ee | 274 MB | ✓ |
| `uixr10/ai-pm-worker:uiux-r1-0-7fc02cc7` | 22684a42ca93 | 22684a42ca938aa99d097e42e4188af68ccd99861d66cf652435eb4a0013ee52 | 282 MB | ✓ |
| `uixr10/ai-frontend-web:uiux-r1-0-7fc02cc7` | 6fb05f25e090 | 6fb05f25e09020e8d8f4944185710b85ebcf1e44fdd00e2abd2a7833aeaee9a3 | 34 MB | ✓ |

- 内容抽验：pm-api 二进制 `/app/pm-api` 44.9MB（2026-11-30 06:04 UTC 构建产物）。
- ** cognivance:1.0.0 本地引用未被触碰**（仍是 Harbor 固化镜像 e0b8c2d5181b）；审计栈经 override 指向 uixr10 专用 tag。

### 3.4 版本证据链结论（阶段 C 放行条件）

1. **构建源 = 7fc02cc7** ✓：构建上下文为 detached worktree @ `7fc02cc7`（HEAD 与脏文件双重核验）+ 镜像 `org.opencontainers.image.revision` 标签 + 构建命令记录。
2. **容器用本次镜像** ✓：compose override 显式 `image:` 指向 uixr10 tag；启动后将以 `docker inspect` 复核容器 Image digest 与上表一致（见 §5）。
3. **前端指向同一审计环境** ✓：nginx `set $gw_upstream api-gateway:3000` 在**审计网络内**解析 = 审计网关；无任何配置指向 3000/8090 宿主口。
4. **不会打到原 full-dev** ✓：审计容器全部挂在 `ai-pm-uiux-r1-0_net`；原栈容器在 `superpowers` 网络；两网络无共享。
5. 浏览器访问 8093 = 本次构建前端（由 §5 启动后健康检查 + title 特征复核）。

## 4. 与原审计环境的差异声明（诚实边界）

| 差异 | 影响 |
|---|---|
| OS 基镜像 bookworm（原 trixie） | 服务端运行时 OS 层差异；业务代码与前端静态产物一致；对 UI/布局复测无影响（前端为纯静态产物，浏览器仅接触 dist + API JSON） |
| 数据全新（空库起步） | 原观测基于 TASKFLOW 项目含 e2e 种子数据；复测条件记为 `ORIGINAL-CONDITION-UNAVAILABLE`（数据量不完全对齐），以种子数据近似复现并在报告中如实标注 |
| 无 observability 栈 | 仅影响链路追踪采集；服务 OTEL 上报失败为非致命（与布局复测无关） |
| rustc 1.96 vs 原 trixie 版 rustc | 服务端二进制编译器小版本差异；前端产物不涉及 |

## 5. 启动后核验（阶段 D 执行记录）

启动命令：`docker compose -p ai-pm-uiux-r1-0 --env-file … -f <四基线片> -f <audit-override> up -d`（worktree 的 infrastructure/full-dev 目录下执行）。

| 核验项 | 结果 |
|---|---|
| 容器数 | **18/18 Up**（14 healthy；pm-api/pm-worker/ai-pm-worker/ai-frontend-web 无 healthcheck 定义，为 Up 态）——2026-11-30 14:1x +0800 |
| 容器镜像 digest 复核 | pm-api=fed5dc5e9271 ✓、ai-frontend-web=6fb05f25e090 ✓、pm-worker=16ecc3c39ba6 ✓、ai-pm-worker=22684a42ca93 ✓（`docker inspect .Image` 与 §3.3 表逐一相等） |
| pm-api 健康 | `GET 127.0.0.1:8094/health` → `{"service":"pm-api","status":"ok"}` |
| 前端可达 | `GET 127.0.0.1:8093/` → 200，`<title>Cognivance</title>`（基线代码特征；旧镜像为 "AI R&D Workspace" → **RUNTIME-05 审计环境部分成立**） |
| setup-status | `GET 127.0.0.1:8095/v1/iam/auth/setup-status` → `{"setup_required":true,"user_count":0}`（全新空系统） |
| 数据库 | 库名 `aipm`（audit postgres 容器内实测），迁移完成 public 表 49 张；**与 full-dev `postgres` 库、aipm-dev-postgres(16433) 零交集** |
| 环境间请求隔离 | 前端 nginx `$gw_upstream=api-gateway:3000` 在审计网络内解析=审计网关（容器 DNS 网络级隔离）；浏览器侧复测阶段将以 Network 请求实测复核（§6） |

### 审计账号与种子数据（独立于用户现有账号；凭据在 `C:/projects/ai-pm-uiux-r1-0-audit-env/.env.audit-r10`，0600，不入仓）

| 账号 | 角色 | 建立方式 |
|---|---|---|
| `uixr10admin` | 租户管理员 / Team Owner / 项目 Owner | **产品路径**：空系统 `/auth/setup` 注册 → `/onboarding` 创建团队（`R10 审计团队`，slug `r10-audit`，tenant `7532bf89…`，team `f8556ff5…`） |
| `uixr10member` | 团队 member，**无项目成员**，非管理员 | **SQL 附加（与原审计同款可逆方法）**：产品无新用户自助注册面（`/invitation/accept` 须已登录 principal、iam 邮件邀请 token 不跨服务通兑）→ argon2id(m=19456,t=2,p=1) 哈希 + iam_users/core.principal/core.principal_identity/core.team_member 四行直插；DELETE 四行即回收。登录实测通过 |

种子数据（Owner 经 REST API 创建，中文经 node fetch 保证 UTF-8）：项目 `R10 审计项目`（code `R10AUD`，id `e66bea60-ca25-4a15-b16d-1b6e1b4b2d2c`）+ 需求 5（R10-1~5）+ 任务 8（PM-001~008，均 backlog 态）。
**数据量与原观测（TASKFLOW e2e 种子）不同** → 溢出复测条件标记 `ORIGINAL-CONDITION-UNAVAILABLE`（见 RETEST-REPORT）。

## 6. 放行结论

§3.4 五项版本证明全部满足 + §5 健康核验通过 → **放行进入正式复测（阶段 F）**。
