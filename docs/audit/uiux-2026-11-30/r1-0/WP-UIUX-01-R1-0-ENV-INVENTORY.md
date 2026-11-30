# WP-UIUX-01-R1-0 · ENV-INVENTORY（阶段 A 实际盘点）

- RUN_ID：`uixr10-1796018050497-jrtery`
- 盘点时间：2026-11-30（本机 DESKTOP-FH74RCK）
- 性质：只读盘点，未修改任何环境。
- 安全约束确认：本阶段零写入用户工作区、零 Docker 变更；用户 197 项暂存 WIP 原样未动。

## 1. Git

| 项 | 值 |
|---|---|
| 仓库根 | `C:/projects/ai-pm` |
| 当前分支 | `audit/uiux-01-review-r1` |
| 当前 HEAD | `45616050f7635a9deb9409222185527639f77e93` |
| remote | `github` = `git@github.com:luqizheng/ai-pm.git`；`origin` = `git@192.168.2.16:tooling/ai-pm.git` |
| staged | 197 项（全部为 `D ` 暂存删除，用户 WIP，禁止触碰） |
| unstaged | 35 项 ` M`（用户 WIP） |
| untracked | 17 项 |
| 基线 `7fc02cc7` | **存在**，完整 SHA `7fc02cc795ba1be1f4ba6cee9e7f1f956e709a44`，2026-11-29 22:49:44 +0800，`chore(deploy): ai-pm 四服务镜像引用固化到 Harbor cognivance 项目（1.0.0）` |
| PR #15 | **OPEN / Draft**，分支 `audit/uiux-01-review-r1`，远端 HEAD = `45616050`（与本地一致） |

**基线 vs 审计 HEAD 差异**：`git log 7fc02cc7..45616050` 共 5 个提交（3e5e56d3 → 1e2184dc → FIX2/FIX3/FIX4），`git diff --stat` 显示 194 files / 6330 insertions **全部位于 `docs/audit/`（纯审计文档，零代码变更）**；`infrastructure/`、`Dockerfile`、`.cargo`、`ai-frontend/docker` 在两提交间 diff 为空。
→ 结论：**`7fc02cc7` 的构建产物代码 = 审计 HEAD 的代码**，基线有效，无需停止。

**基线确认**：`7fc02cc7` 是业务代码基线（deploy 固化提交）；审计文档提交为 `3e5e56d3`（其后），二者不混淆。

## 2. Docker

- Docker Server 版本：**29.9.3**（Windows Desktop，WSL2 后端）
- Compose 项目：`superpowers-full` running(24)，CONFIG FILES = `docker-compose.yml` + `docker-compose-services.prod.yml`（full-dev 目录 `C:/projects/ai-pm/infrastructure/full-dev/`）
- Compose profiles：无显式激活 profile（全栈聚合 include：infra + observability + services + ai-pm；observability 实际以独立项目名运行）

### full-dev（superpowers-full）关键运行服务（不得触碰）

| 服务 | 容器 | 宿主端口 | 状态 |
|---|---|---|---|
| api-gateway | superpowers-full-api-gateway-1 (micro-server:1.8.1) | 3000 | healthy |
| pm-api | superpowers-full-pm-api-1（superpowers-full-pm-api:latest，2026-11-24 构建） | 8090 | up |
| ai-frontend-web | superpowers-full-ai-frontend-web-1（2026-11-24 构建） | 8092 | up |
| postgres | superpowers-full-postgres-1（official/postgres:16） | **无宿主映射**（仅 compose 网络内） | healthy |
| token/iam/file/audit/notification/prue | micro-server:1.8.x-pg | 无宿主映射 | healthy |
| rustfs | superpowers-full-rustfs-1 | 9000 | healthy |
| consul / redis / rabbitmq | official 镜像 | 8500/8502 / 无 / 无 | healthy |
| pm-worker / ai-pm-worker | 本仓构建 | 无 | up |

- 其他在跑（与本次相关）：`aipm-dev-postgres`（16433，开发库）、`sem-dev-postgres`（15432）、`artifact-dev-pg`（16500）、`ci-repair-postgres`（**占用宿主 5432**）、observability 栈、buildkit builder `buildx_buildkit_cross-builder0`（在跑，可用于受控重建）。

### AI-PM 相关镜像与 digest

| 镜像 | Digest (sha256 前缀) | 创建时间 | 备注 |
|---|---|---|---|
| `zhcoder-docker-registry.com:8000/cognivance/pm-api:1.0.0` | e0b8c2d5181b | 2026-11-29 22:49:08 +0800 | 时间戳与基线提交（22:49:44）同分钟；**Config.Labels = null，镜像内无 git SHA 证明** |
| `zhcoder-docker-registry.com:8000/cognivance/ai-pm-worker:1.0.0` | 156ced6c2d20 | 2026-11-29 22:49:13 +0800 | 同上，无标签 |
| superpowers-full-pm-api:latest | 4b3e17162073 | 2026-11-24 17:42 | full-dev 现役镜像，早于基线，**不用于审计** |
| superpowers-full-ai-frontend-web:latest | 81179ead9bac | 2026-11-24 17:43 | 同上 |

**证据链裁决**：cognivance 1.0.0 镜像构建时间与 `7fc02cc7` 提交时间吻合（该提交内容正是将 compose 镜像引用固化为 cognivance:1.0.0），但镜像无 provenance 标签，不满足本任务「tag/digest 不构成版本证明」要求。→ **阶段 C 将从 `7fc02cc7` worktree 重建镜像**（BuildKit 缓存仍在，重建成本可控），以构建日志 + digest + worktree SHA 建立证据链。

### 端口占用（与审计环境选口相关）

已占用：3000、5432（ci-repair-postgres）、8090、8092、8500、8502、9000、9090、9093、15432、16433、16500、16686 等。
**审计环境选用空闲端口**：前端 **8093**、pm-api **8094**、api-gateway **8095**、rustfs **9001**（均已验证空闲）。

## 3. 浏览器 / 工具链

| 项 | 值 |
|---|---|
| 浏览器 | **Microsoft Edge 158.0.4370.45**（Playwright `channel=msedge`，沿用既有方案；ego-browser/CDP 截图对本前端必挂，不用） |
| playwright-core | **1.65.0**（`ai-frontend/node_modules` 本地依赖） |
| Node | **v24.16.0**（ai-frontend 目录 PATH 下实测） |
| pnpm | 仓库 `pnpm-lock.yaml` 现行工作区版本（构建时以实际输出记录） |
| 原始截图目录 | `docs/audit/uiux-2026-11-30/screenshots/` = **163 张**（整目录只读，禁止覆盖） |
| evidence 目录 | `docs/audit/uiux-2026-11-30/evidence/` = 6 项 |
| r1-0 目录 | 原不存在；本次新建 `docs/audit/uiux-2026-11-30/r1-0/`（含 `evidence/`） |

前端构建链（基线 `package.json`）：`build` = `build:packages`（@digua/contracts + @digua/http）→ `sync-vditor-assets.js` → `vite build`；发布态禁 mock（`release-guard.ts` 构建期硬失败，`VITE_USE_MOCK` 不得为 1）。
前端镜像：根 `Dockerfile` target `runtime-web`（alpine+nginx，`COPY ai-frontend/dist`，**dist 必须宿主先产出**）；nginx 将 `/api/`、`/gw/` 反代 `$gw_upstream`（compose 网络内 `api-gateway:3000`）。

## 4. 数据库

| 项 | 值 |
|---|---|
| full-dev 数据库 | superpowers-full-postgres-1 内**单库 `postgres`**（POSTGRES_DB=postgres，lmms 与 ai-pm 共库，POSTGRES_USER=postgres）——实测 `pg_database` 仅 `postgres` 一项 |
| full-dev 库宿主可达性 | 无宿主端口映射，只能经容器网络 / `docker exec` 访问 |
| 开发库 | aipm-dev-postgres（16433，库名 aipm）——现有开发数据，**禁止连接做破坏性测试** |

### 审计数据库隔离方案（阶段 B/C 执行）

- 审计 Compose 项目 `ai-pm-uiux-r1-0` 内**新建独立 postgres 容器**（official/postgres:16），挂**全新命名卷** `uixr10_postgres_data`；库名 `aipm`。
- **不复用、不挂载、不清理任何现有 volume**。现役 hard-coded 卷名清单（override 必须全部改名，防撞）：`superpowers_postgres_data`、`superpowers_consul_data`、`superpowers_redis_data`、`superpowers_rabbitmq_data`、`superpowers_rustfs-data`、`infrastructure_aipm_knowledge`（observability 4 卷不纳入审计栈）。
- 审计栈网络：新建独立外部网络 `ai-pm-uiux-r1-0_net`（compose 内仍用键名 `superpowers`，仅换 `name:`），与现役 `superpowers` 网络零交集 → **前端不可能经容器 DNS 打到原 full-dev 后端**。
- 数据初始化：空库 + 独立审计账号（阶段 D 经前端 setup 流程创建专用管理员与 member，不用 leo / 现有管理员）。

## 5. 阶段 B 预告（配置来源）

- `.env` / `.image.env` 未入库（`git ls-files` 为空），worktree 中不存在 → 以 full-dev 现行文件为底本**复制到审计专用目录**并适配（DATABASE_URL/POSTGRES_DB/端口/RUSTFS_PUBLIC_ENDPOINT 改审计值）；报告中只记录键名与是否改值，**敏感值一律脱敏**。
- 构建依赖（基线 Dockerfile 声明）：kellnr `192.168.2.12:16444`（匿名读）、rsproxy crates 镜像、tuna apt 镜像、`CARGO_PROXY` 可选。

## 6. 结论与放行

| 检查 | 结果 |
|---|---|
| 基线 `7fc02cc7` 可达且为业务代码基线 | ✅ |
| 基线与审计 HEAD 代码零差异（仅 docs） | ✅ |
| PR #15 三端一致（本地=远端 HEAD 45616050） | ✅ |
| 空闲端口可用（8093/8094/8095/9001） | ✅ |
| 独立 DB/network/volume 可建、不撞现役命名 | ✅ |
| 构建依赖（kellnr/rsproxy/tuna）拓扑在位 | ✅（阶段 C 实测验证） |

**放行进入阶段 B。** 唯一遗留风险：cognivance 镜像无内嵌 SHA 标签 → 已裁决以重建方式建立证据链，不依赖既有镜像。
