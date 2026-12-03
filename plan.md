# 四仓内网内测集成计划（ai-pm + smark-sem + smark-artifact-service + lmms）

> 状态：进行中（2026-12-02）｜分支：`feat/sem-artifact-integration-preview`

## 1. 目标与边界

- **目标**：发布公司内网内部预览/内测版本，打通 `ai-pm`、`smark-sem`、`smark-artifact-service`、`lmms` 四仓核心功能链路（身份/文件 + 可视化产物生成与展示 + 执行通道派发/同步/释放）。
- **边界**：内测版优先验证功能闭环；LMMS 1.8.6 审计中发现的安全加固项由 LMMS 侧并行修复，内测后纳入正式发布门槛。

## 2. S2S 鉴权现状与后续演进（LMMS `token-service` 收口）

| 链路 | 本次内测协议（沿用既有实现） | 与 LMMS `service-jwt` 差异 |
|---|---|---|
| `ai-pm` / `artifact-service` → `file-service` | **LMMS `token-service` `POST /tokens/service-jwt`** | 原生服务级授权 `(owner, aud, tid)` |
| `ai-pm` → `artifact-api` | `cognivance-artifact-client`（AI-PM RS256 委托 JWT + `/.well-known/jwks.json` 验签） | 携带操作级 claims（`project_id`、`artifact_id`、`actions`、`request_hash`） |
| `ai-pm` → `sem-server` | `cognivance-sem-sdk`（Ed25519 请求/响应双向签名） | 双向防重放与响应验签，不走 JWT |

**后续演进登记（非本次内测阻断）**：
- 若后续需要将 `artifact-service` / `sem-server` 的 S2S 凭证统一收口到 LMMS `token-service`，需在 LMMS `token-service` 扩展**支持业务自定义 claims / 操作绑定指纹的 delegation token 签发能力**（并同步演进 `artifact-api` 委托验证器切换为 LMMS JWKS 候选 A）；LMMS `api-gateway` 继续定位于北向用户流量入口，不强行代理内网东西向 S2S 流量。

## 3. 本次集成实施清单

### 3.1 `smark-artifact-service`（分支 `feat/internal-http-opt-in`）
- [x] 新增显式开关 `ARTIFACT_ALLOW_INTERNAL_HTTP`（缺省 `false`），允许 Docker Compose 内网服务名使用 `http://pm-api:8090`、`http://token-service:8082`、`http://file-service:8082`，通过全部单测与测试编译校验。

### 3.2 `ai-pm` ↔ `smark-artifact-service` 端到端闭环
- [x] `Cargo.toml` / `pm-infrastructure` 将旧名 `artifact-client` 切换至 Kellnr 规范名 `cognivance-artifact-client@0.1`。
- [x] `pm-api` 挂载公开端点 `GET /.well-known/jwks.json`（免 Bearer 鉴权，导出 `ArtifactGateway` RS256 公钥）。
- [x] `DelegatingArtifactPublisher` 补齐：
  - 从 `core.tenant.external_key` 解析并透传 `lmms_tid` 至委托 `Grant`；
  - 对接 `FileServiceStore` 上传 `VizSpec` JSON 字节，将真实 `source_object_id` + `source_sha256` 传入 `create_version_session`；
  - 草案创建时尽力触发 `seecode` `generation-jobs`（用 `seecode_compiler::compile` 编译输入信封）；
  - `fetch_spec` 支持从 `file-service` 读回真实 `VizSpec` JSON（无对象存储时保留本地快照回退）；
  - 新增 `fetch_output` 查询就绪渲染版本并从 `file-service` 代理下载 SVG 字节；
  - 支持单行 `\n` 转义私钥 PEM 环境变量加载。
- [x] `viz_handlers.rs` 新增 `GET /v1/pm/visualizations/artifacts/{artifact_id}/outputs/{format}`（对齐 `VizArtifactFrame.vue`）；`POST .../artifacts` 自动补算缺省 `spec_hash`/`source_hash` 并对齐 `ai-frontend/src/api/visualizations.ts` 的 `createDraft`。

### 3.3 `ai-pm` ↔ `smark-sem` 通道闭环
- [x] `migrations/0060_sem_dispatch.sql` 增加 `sem_released_at timestamptz` 追踪释放幂等态。
- [x] `run_dispatch/sem_dispatch.rs` 补齐：
  - `sync_round`：轮询 `get_execution` 将 SEM `InfrastructureState` 同步推进到 `delivery.task_run`（`Bound/Delivering/Starting → claimed`，`Running → running`，`DeliveryFailed/StartFailed → failed`）；
  - `release_terminal_round`：扫描 REST 取消/归档/终态且 `sem_released_at IS NULL` 的 `executor_kind='sem'` Run，查询 `binding_epoch` 后下发 bound/unbound release 并记录 `sem_released_at`。
- [x] `run_executor::cancel_run` 支持取消 `queued + executor_kind='sem'` 的 Run。
- [x] `ai-pm-worker` 第四条循环接入 `sync_round` 与 `release_terminal_round`，并修正默认签名 keyid 与 `sem-server` 一致（`SEM_PLATFORM_KEY_ID`，默认 `ai-pm-key-v1`）。
- [x] *说明*：`smark-sem 0.2.0` 服务端暂未实现 Runner WSS 执行引擎；内测期间默认可用 `AI_PM_RUN_DISPATCH=off` 走 `ai-pm-runner`/MCP 完成真实任务，设为 `on` 验证 `ai-pm ↔ sem-server` submit/poll/release 全协议链。

### 3.4 四仓内网内测联调编排（`infrastructure/full-dev/`）
- [x] 新增 `docker-compose.cognivance.yml`（`sem-server` + `artifact-migrate` + `artifact-db-grants` + `artifact-api` + `artifact-worker` + 独立 PG）。
- [x] 更新 `docker-compose.ai-pm.yml` 与 `start.sh`：`pm-api` 透传 `ARTIFACT_SERVICE_*`，`ai-pm-worker` 透传 `SEM_*`，自动加载 `.env.preview`。
- [x] 新增 `scripts/init-preview-keys.sh` 生成本地 `.env.preview` 密钥（32 字节裸 Ed25519 Base64 + 单行转义 RSA-2048 PEM，不入库）。

### 3.5 LMMS 侧联动前置（由 LMMS fix 分支完成后衔接）
- [ ] LMMS `digua_file_sdk` 修复 `FileInfo.tenant_id: i64` 并发布至 Kellnr 后，升级 `ai-pm/Cargo.toml` 中的 `digua_*` 版本。
- [ ] LMMS `token-service` 的 `SERVICE_BOOTSTRAP_FILE` 同时登记 `ai-pm` 与 `artifact-service` 身份，并授予两者 `→ file-service` audience grant。

## 4. WP-FULL-STACK-DEPLOY-1.9.0（2026-12-03，lmms 1.9.0 正式集成与测试服部署）

### 4.1 `ai-pm` 对接 lmms 1.9.0
- [x] `/mcp` 方案 A 权限解耦：`require_mcp_permission` 按 provider 分流——`client-registry`（cpk_）严格按 `granted_permissions` 校验；`lmms` 人类 JWT（已无 `PM_*` claim）放行至 L2 授权；删除 F-7 过渡开关 `AI_PM_MCP_LEGACY_PERMISSION_GRANT` 及 compose 透传。
- [x] `device_credential::KNOWN_PERMISSIONS` 3→4 码（补 `PM_MCP_DOCUMENT_WRITE`）。
- [x] `docproc_store` presign `operation` "download"→"get"（对齐 file-service `PresignOperation`）。
- [x] bootstrap 契约切换：`SERVICE_BOOTSTRAP_FILE`（JSON seed，owner=pm-api）取代 `SERVICE_BOOTSTRAP_TOKEN`/`PM_DEV_BT`；新增 `pm_infrastructure::bootstrap_token` 共享读取器（files.rs / docproc_store / artifact_publisher 三点统一）。
- [x] 清理 `prue_backend` 全部残留（compose 三片、gateway egress/rate-limits/路由文件、grafana dashboard、nginx 模板、start.sh/ps1、infrastructure/scripts、前端 `api/base/prue.ts`）。
- [x] api-gateway 路由同步 lmms 1.9.0：token.router.toml（resource 签发收口 + bootstrap-tokens/service-jwt-grants 管理面）、iam.router.toml（/iam/tenants 收口）。
- [ ] `digua_*` SDK 1.8.1→1.9.0（等 Kellnr 发布后执行；`FileInfo.tenant_id: i64` 适配点 = files.rs 测试夹具）。
- [x] start.sh/ps1：seed 文件 fail-closed 预检（CHANGE_ME/占位/重复 token/旧 CSV env）、`LMMS_INIT_PASSWORD` 与四类 `TOKEN_SERVICE_*_ADMINS` 接线、`.image.env` 新增 ai-pm/SEM/Artifact 7 个 `IMAGE_*` 钉版。

### 4.2 镜像与部署
- [ ] Harbor：`cognivance/{pm-api,pm-worker,ai-pm-worker,ai-frontend-web}:1.0.1`、`cognivance/artifact-{api,worker}:0.1.1`（0.1.0 已存在不可覆盖）；`cognivance/sem-server:0.2.0` 复用已发布镜像（sem 仓无代码变更）。
- [ ] 部署 `192.168.2.145` 并完成五链路端到端验收。


## 5. WP-PDO-1.0 审计进展（2026-12-03）

- [x] PDO-00 静态代码/迁移/架构文档审计：`docs/audit/pdo-2026-12-03/PDO-00-CURRENT-STATE-AUDIT.md`
- [ ] PDO-00 部署态与数据库核验（worker 开关、实际 schema/数据、Runner 身份和并发配置）。
- [x] PDO-00 跨仓 SEM 静态代码核验：SEM 当前只有 Platform HTTP inbox/get/release API，尚无 Runner WSS/执行引擎/Computer 级预留；migration 0053 只覆盖 AI-PM Device Client claim 路径，不覆盖 SEM execution 路径。
- [ ] PDO-00 当前 HEAD 全量测试/关键 E2E 复验。

**静态审计结论**：已有 Requirement/Design/ADR/Implementation Baseline、Task Plan/Revision、Task Revision、Task Dependency DAG、Human Consultation/Approval、Run Dispatch 等基础能力；不得重复建设。主要缺口为 Module 独立模型、持续对话到需求/变更的 provenance、事件驱动 Planner、项目级 Dynamic Scheduler、通用人工工作读面、Project Release 语义，以及 Markdown/Git 权威正文与当前 JSONB 实现之间的差距。

**实施前阻断项**：先解决 Device/Runner/Executor Session/Slot 身份与并发策略冲突；先建立 Authority Matrix；再裁定 Module / Release / Conversation provenance 的最小语义。PDO-01 不应提前进入大规模 migration。



## 6. PDO-F07 调度不变量（2026-12-03 用户确认）

- [x] 产品策略确认：多台 Computer 组成执行集群，由 AI-PM 统一调度并行开发；每台 Computer 同一时刻最多一个活动/不确定 Execution。
- [x] 历史 ADR-SEM-26 已标记 Historical / Not an Implementation Contract，不再作为同机多任务并发依据。
- [x] 决策文档：`docs/architecture/decisions/PDO-F07-MULTI-COMPUTER-SINGLE-TASK.md`。
- [x] PDO-00 F07 审计结论已修正：原“当前跨仓并发设计冲突”改为“产品不变量已确认、实现映射待核验”。
- [x] 核验 migration 0053：`lease_client_id` = Client Registry `devenv.device.id`，唯一索引仅保护有该列值的 claimed/running Run；SEM dispatch 未写入 Computer ID，不能依赖此索引保护 SEM 路径。
- [ ] 在 SEM 实现 Runner 执行引擎前，设计稳定 Computer identity、Computer 级原子单任务预留、Runner 多实例映射、断连隔离、进程终止证据与重启恢复；完成前不启用真实 Runner 派发。
- [ ] 完成部署态 Computer ↔ Runner ↔ Agent Provider 映射核验。
- [ ] 根据证据形成最小实现修复 PR；不得先删除唯一约束或引入同机多 Slot。
