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
