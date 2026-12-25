//! SEM 执行通道 port（`sem-sdks-integration-guide.md` §3.1 既定缝）。
//!
//! 本模块只定义业务侧 port trait 与 DTO，**不含 SEM HTTP/协议类型**：
//! 协议细节（签名、envelope、fencing token 形态）由 `pm-infrastructure`
//! 的 [`crate` 层 adapter]（`sem_sdk_adapter`）用 `idevance-sem-sdk` 转换。
//!
//! 权威边界（CROSS-REPOSITORY-CODE-OWNERSHIP / SEM-AUTHORITY-BOUNDARY）：
//! - SEM 只是执行消息传输与 Runner 运行时管理器，202 = SEM 持久化受理，
//!   **不等于** Runner 绑定或 Harness 启动；
//! - 任务完成/取消由 Platform 决策后**显式**下发 release；SEM 侧受理是
//!   基础设施事实，不是业务完成凭证；
//! - 重试与重试标识由业务侧（Outbox dispatch loop）决策，SDK 不做持久重试。

use std::collections::BTreeMap;

use async_trait::async_trait;
use uuid::Uuid;

/// `credential.kind` v1 词表单值（135 凭据族；PLATFORM-001 0.3 §3.1 / D27-10）。
pub const CREDENTIAL_KIND_CPK_API_KEY: &str = "cpk_api_key";

/// `mcp_registration.transport` v1 词表：HTTP（closed vocabulary，SEM 400 拒绝越值）。
pub const MCP_TRANSPORT_HTTP: &str = "http";
/// `mcp_registration.transport` v1 词表：SSE。
pub const MCP_TRANSPORT_SSE: &str = "sse";

/// bootstrap 对象（PLATFORM-001 0.3 §3.1；closed set，SEM 逐层
/// `deny_unknown_fields`）。`bootstrap_reference` v1 = execution_id 同值
/// （D27-2）；`instruction_profile` v1 词表单值 `opencode-cli-bootstrap-v1`
/// （D27-3，模板权威单源落 Runner 仓库）；`launch_metadata` v1 = 空对象
/// `{}`（allowlist 为空，新字段须协议修订逐字段进入）。
///
/// 成对纪律（WP-B 跨工包口径）：`bootstrap` 与 `credential` 必须**成对在场或
/// 成对缺席**——任一单边 SEM 受理 400。派发装配侧恒成对填充（凭据签发失败
/// fail-closed 跳过派发）；adapter 层另有防御校验。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SemExecutionBootstrap {
    /// 不透明引导引用。v1 = `execution_id` 的 UUID 字符串形态（D27-2）。
    pub bootstrap_reference: String,
    /// Runner 侧固定引导指令模板标识（v1 单值，见协议 §3.1 / D27-3）。
    pub instruction_profile: String,
    /// 非机密、非业务启动字段。v1 必须为空映射（线形态 `{}`）。
    pub launch_metadata: BTreeMap<String, String>,
}

/// MCP 注册回显（135 `McpRegistration` 同形先例）。四字段来自派发配置
/// （env/常量配置面）；`url` = harness 实际连接的 MCP 面（D27-10 双 URL
/// 约定：redeem 基址是 SEM 协议固定端点，二者不得假设同基）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SemExecutionMcpRegistration {
    pub server_name: String,
    pub url: String,
    pub header_name: String,
    /// `http` | `sse`（closed vocabulary）。
    pub transport: String,
}

/// harness 设备凭据（D27-10；135 setup_ticket 先例的最小适配）。
///
/// **TB-013**：`value` 明文只在签发瞬间经手并进 wire 载荷，日志/审计/测试
/// 断言零明文（本类型的 [`Debug`] 手工实现按 `***` 脱敏）。SEM 受理时
/// AES-256-GCM vault 封存，claim 时签发一次性 `(runner, execution)` 票。
#[derive(Clone, PartialEq, Eq)]
pub struct SemExecutionCredential {
    /// v1 词表单值 `cpk_api_key`（[`CREDENTIAL_KIND_CPK_API_KEY`]）。
    pub kind: String,
    /// 凭据明文（≤ 8 KiB；仅签发瞬间经手，TB-013）。
    pub value: String,
    /// 凭据标识（SEM 记账/指纹关联用；来自派发配置）。
    pub key_id: String,
    pub mcp_registration: SemExecutionMcpRegistration,
}

impl std::fmt::Debug for SemExecutionCredential {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SemExecutionCredential")
            .field("kind", &self.kind)
            .field("value", &"***") // TB-013：明文永不进日志/调试输出
            .field("key_id", &self.key_id)
            .field("mcp_registration", &self.mcp_registration)
            .finish()
    }
}

/// 提交执行请求（Platform → SEM）。
#[derive(Debug, Clone)]
pub struct SemExecutionRequest {
    /// 平台侧执行标识（幂等键；重复提交同一 id 由 SEM 幂等受理）。
    pub execution_id: Uuid,
    /// 幂等键（HTTP `Idempotency-Key`）。**业务重试必须复用同一 request_id**，
    /// 否则 SEM 报幂等冲突；首提由调用方生成。
    pub request_id: Uuid,
    /// 不透明 prompt 的 content type（SEM 不解释内容）。
    pub prompt_content_type: String,
    /// 不透明 prompt 内容（SEM 按 opaque bytes 传输）。
    ///
    /// 0.3 §3.2 / D27-4 迁移后：固定非业务占位文本；业务内容（title/
    /// description/指令/验收标准）**禁止**进入本字段（TB-007）。
    pub prompt_body: String,
    /// Harness 配置档标识（由 Runner 侧解释；选型语义归 ai-pm 映射配置，D27-5）。
    pub harness_profile: String,
    /// Runner 能力要求（如 `["linux", "docker"]`）。
    pub runner_capabilities: Vec<String>,
    /// 监管模式：`supervised` 或 `unattended`（Runner 默认 unattended）。
    pub supervision_mode: String,
    /// 业务关联 id（Task/Run 维度的可追溯锚点，可选）。
    pub correlation_id: Option<Uuid>,
    /// bootstrap 对象（与 `credential` 成对在场/缺席；见
    /// [`SemExecutionBootstrap`]）。
    pub bootstrap: Option<SemExecutionBootstrap>,
    /// harness 设备凭据（与 `bootstrap` 成对；见 [`SemExecutionCredential`]）。
    pub credential: Option<SemExecutionCredential>,
}

/// 提交受理结果（202：SEM 持久化受理，非 Runner 绑定凭证）。
#[derive(Debug, Clone)]
pub struct SemExecutionAcceptance {
    pub execution_id: Uuid,
    /// SEM 受理时间（RFC3339 字符串）。
    pub accepted_at: String,
}

/// 读取执行的基础设施快照（对账/展示用）。
#[derive(Debug, Clone)]
pub struct SemExecutionSnapshot {
    pub execution_id: Uuid,
    /// 基础设施状态（六维 runner 状态模型的字符串形态）。
    pub infrastructure_state: String,
    /// 绑定纪元（fencing token；未绑定时为 `None`）。
    pub binding_epoch: Option<u64>,
    /// 绑定的 Runner（未绑定时为 `None`）。
    pub runner_id: Option<Uuid>,
    pub observed_at: String,
    /// SEM 侧快照版本（单调递增）。
    pub version: u64,
}

/// 读取结果：快照更新或 ETag 未变（条件重试由调用方持 ETag）。
#[derive(Debug, Clone)]
pub enum SemExecutionRead {
    Modified {
        snapshot: SemExecutionSnapshot,
        etag: Option<String>,
    },
    NotModified {
        etag: String,
    },
}

/// 释放请求（任务完成/取消后由 Platform 显式下发）。
#[derive(Debug, Clone)]
pub struct SemReleaseRequest {
    pub execution_id: Uuid,
    /// `Some(epoch)` = bound release（fence 到该绑定纪元）；`None` =
    /// unbound release（执行从未绑定 Runner 时的释放）。两种形态是协议
    /// 严格 oneOf，adapter 据此选择 wire 形状。
    pub expected_binding_epoch: Option<u64>,
    /// bound release 的优雅停止窗口秒数（`None` 用实现默认值；unbound
    /// release 不携带 stop policy）。
    pub grace_period_seconds: Option<u16>,
    pub correlation_id: Option<Uuid>,
}

/// 释放受理结果。
#[derive(Debug, Clone)]
pub struct SemReleaseAcceptance {
    pub execution_id: Uuid,
    pub release_id: Uuid,
    /// 释放处置（bound released / unbound fenced 等的字符串形态）。
    pub release_disposition: String,
    pub accepted_at: String,
}

#[derive(Debug, thiserror::Error)]
pub enum SemPortError {
    /// 客户端配置错误（base_url、超时、签名器缺失等）。
    #[error("SEM client configuration error: {0}")]
    Config(String),
    /// SEM 明确拒绝（协议错误信封）。
    #[error("SEM rejected: {0}")]
    Rejected(String),
    /// fencing 冲突（binding epoch 过期/不匹配、dispatch 赢得 release 等）。
    #[error("SEM fencing conflict: {0}")]
    Fencing(String),
    /// 执行对 SEM 未知（404 是未知标识，不是空队列）。
    #[error("execution unknown to SEM")]
    NotFound,
    /// 幂等冲突（同一执行重复提交且 request_id 不同）。
    #[error("SEM idempotency conflict")]
    IdempotencyConflict,
    /// 传输/临时类失败（网络、鉴权、未验证响应、限流等）。
    #[error("SEM transport failure: {0}")]
    Transport(String),
}

/// SEM 执行通道 port。
///
/// 实现方（`pm-infrastructure::sem_sdk_adapter`）负责协议签名与类型转换；
/// 调用方（`ai-pm-worker` Outbox dispatch loop）负责重试决策与业务状态迁移。
#[async_trait]
pub trait SemExecutionPort: Send + Sync {
    /// 提交执行。202 表示 SEM 持久化受理；重复 `execution_id` 幂等。
    async fn submit_execution(
        &self,
        request: SemExecutionRequest,
    ) -> Result<SemExecutionAcceptance, SemPortError>;

    /// 读取执行基础设施快照。`condition` 为调用方保存的 ETag（HTTP
    /// `If-None-Match` 原样回传；SDK 不缓存）。
    async fn get_execution(
        &self,
        execution_id: Uuid,
        condition: Option<String>,
    ) -> Result<SemExecutionRead, SemPortError>;

    /// 请求释放（binding-fenced；任务完成/取消后调用）。
    async fn request_release(
        &self,
        request: SemReleaseRequest,
    ) -> Result<SemReleaseAcceptance, SemPortError>;
}
