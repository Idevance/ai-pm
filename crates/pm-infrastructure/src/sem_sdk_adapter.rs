//! SEM 执行通道 adapter——用 `idevance-sem-sdk` 实现
//! `pm_application::sem_execution::SemExecutionPort`。
//!
//! 职责边界（`sem-sdks-integration-guide.md` §3.1）：
//! - 协议签名（Ed25519 request signing / response verification）与传输安全
//!   策略由 SDK 承担，本模块只做 **DTO 转换与错误分类**；
//! - 重试决策不在这里：调用方（Outbox dispatch loop）按业务语义决定重试，
//!   幂等键（`request_id`）必须由调用方在重试间复用（`SemExecutionRequest`
//!   已显式携带；读/释放的 request/message id 不做幂等键，每次新生成）。

use std::sync::Arc;

use async_trait::async_trait;
use idevance_sem_protocol::{
    BoundReleaseRequest, ExecutionCredential, ExecutionCredentialKind, ExecutionMcpRegistration,
    ExecutionMcpTransport, ExecutionReleaseRequest, ExecutionRequest, ExpectedBindingBound,
    ExpectedBindingUnbound, Prompt, ReleaseDisposition, RunnerRequirements, StopPolicy,
    StopPolicyMode, SupervisionMode, UnboundReleaseRequest,
};
use idevance_sem_sdk::{
    Ed25519RequestSigner, Ed25519ResponseVerifier, ExecutionRead, GetExecutionRequest,
    ReleaseExecutionRequest, SemClient, SemClientConfig, SemSdkError, StaticPeerKeys,
    SubmitExecutionRequest, TransportSecurity,
};
use uuid::Uuid;

use pm_application::sem_execution::{
    SemExecutionAcceptance, SemExecutionBootstrap, SemExecutionCredential, SemExecutionPort,
    SemExecutionRead as PortExecutionRead, SemExecutionRequest, SemExecutionSnapshot, SemPortError,
    SemReleaseAcceptance, SemReleaseRequest,
};

/// bound release 的默认优雅停止窗口（秒）。
const DEFAULT_GRACE_PERIOD_SECONDS: u16 = 30;

/// `idevance-sem-sdk` 客户端的 port 适配器。
pub struct SemSdkAdapter {
    client: SemClient,
}

impl SemSdkAdapter {
    /// 以完整 SDK 配置构造（签名器/验证器/传输安全由装配方决定）。
    pub fn new(config: SemClientConfig) -> Result<Self, SemPortError> {
        let client = SemClient::new(config).map_err(map_sdk_error)?;
        Ok(Self { client })
    }

    /// 便捷装配：显式密钥（base64）+ HTTPS 直连（无 pin，内网企业 CA）。
    ///
    /// `ai_pm_signing_key_b64`：Platform 侧请求签名私钥；`sem_peer_key_b64`：
    /// SEM 侧响应验证公钥（来自密钥分发）。密钥管理/轮换是业务装配的事，
    /// 生产应改用支持轮换的 signer/verifier 实现。
    pub fn with_https_keys(
        base_url: &str,
        ai_pm_key_id: &str,
        ai_pm_signing_key_b64: &str,
        sem_peer_key_id: &str,
        sem_peer_key_b64: &str,
    ) -> Result<Self, SemPortError> {
        let base_url = url::Url::parse(base_url)
            .map_err(|e| SemPortError::Config(format!("bad base_url: {e}")))?;
        let request_signer = Ed25519RequestSigner::new(ai_pm_signing_key_b64, ai_pm_key_id)
            .map_err(|e| SemPortError::Config(format!("bad request signer: {e}")))?;
        let mut peer_keys = StaticPeerKeys::new();
        peer_keys
            .insert_base64(sem_peer_key_id, sem_peer_key_b64)
            .map_err(|e| SemPortError::Config(format!("bad peer key: {e}")))?;
        let config = SemClientConfig {
            base_url,
            transport_security: TransportSecurity::Https { pins: vec![] },
            request_signer: Arc::new(request_signer),
            response_verifier: Arc::new(Ed25519ResponseVerifier::new(Arc::new(peer_keys))),
            // SDK 建议默认：单请求总超时 10s、响应体上限 2 MiB。
            request_timeout: std::time::Duration::from_secs(10),
            max_response_bytes: 2 * 1024 * 1024,
        };
        Self::new(config)
    }

    /// 便捷装配：显式密钥（base64）+ **内网明文 HTTP** 直连。
    ///
    /// 仅供内网可信网段（worker 与 SEM 同平面部署）显式声明使用——
    /// `TransportSecurity::InternalHttpAllowed` 明确放弃 TLS，是装配方
    /// 的显式选择，SDK 不做静默降级。密钥语义与 [`Self::with_https_keys`] 相同。
    pub fn with_internal_http_keys(
        base_url: &str,
        ai_pm_key_id: &str,
        ai_pm_signing_key_b64: &str,
        sem_peer_key_id: &str,
        sem_peer_key_b64: &str,
    ) -> Result<Self, SemPortError> {
        let base_url = url::Url::parse(base_url)
            .map_err(|e| SemPortError::Config(format!("bad base_url: {e}")))?;
        let request_signer = Ed25519RequestSigner::new(ai_pm_signing_key_b64, ai_pm_key_id)
            .map_err(|e| SemPortError::Config(format!("bad request signer: {e}")))?;
        let mut peer_keys = StaticPeerKeys::new();
        peer_keys
            .insert_base64(sem_peer_key_id, sem_peer_key_b64)
            .map_err(|e| SemPortError::Config(format!("bad peer key: {e}")))?;
        let config = SemClientConfig {
            base_url,
            transport_security: TransportSecurity::InternalHttpAllowed,
            request_signer: Arc::new(request_signer),
            response_verifier: Arc::new(Ed25519ResponseVerifier::new(Arc::new(peer_keys))),
            request_timeout: std::time::Duration::from_secs(10),
            max_response_bytes: 2 * 1024 * 1024,
        };
        Self::new(config)
    }
}

/// SDK 错误 → port 错误分类（供调用方重试决策）。
fn map_sdk_error(err: SemSdkError) -> SemPortError {
    match err {
        SemSdkError::Configuration(detail) => SemPortError::Config(detail),
        SemSdkError::FencingConflict(conflict) => SemPortError::Fencing(format!("{conflict:?}")),
        SemSdkError::NotFound(_) => SemPortError::NotFound,
        SemSdkError::IdempotencyConflict(_) => SemPortError::IdempotencyConflict,
        SemSdkError::Validation(envelope) | SemSdkError::Authentication(envelope) => {
            SemPortError::Rejected(format!("{envelope:?}"))
        }
        other => SemPortError::Transport(other.to_string()),
    }
}

fn supervision_mode(mode: &str) -> Result<SupervisionMode, SemPortError> {
    match mode {
        "unattended" => Ok(SupervisionMode::Unattended),
        "supervised" => Ok(SupervisionMode::Supervised),
        other => Err(SemPortError::Config(format!(
            "unknown supervision mode: {other}"
        ))),
    }
}

fn disposition_str(d: ReleaseDisposition) -> &'static str {
    match d {
        ReleaseDisposition::BoundReleaseAccepted => "bound_release_accepted",
        ReleaseDisposition::UnboundReleaseFenced => "unbound_release_fenced",
    }
}

/// port bootstrap DTO → 协议 wire DTO（0.3 §3.1；closed set，
/// `deny_unknown_fields` 由协议 crate 保证）。
fn execution_bootstrap(
    bootstrap: SemExecutionBootstrap,
) -> idevance_sem_protocol::ExecutionBootstrap {
    idevance_sem_protocol::ExecutionBootstrap {
        bootstrap_reference: bootstrap.bootstrap_reference,
        instruction_profile: bootstrap.instruction_profile,
        launch_metadata: bootstrap.launch_metadata,
    }
}

/// port credential DTO → 协议 wire DTO（D27-10）。kind/transport 词表越值
/// → `Config`（fail-closed，未触网先拒）。
fn execution_credential(
    credential: SemExecutionCredential,
) -> Result<ExecutionCredential, SemPortError> {
    let kind = match credential.kind.as_str() {
        "cpk_api_key" => ExecutionCredentialKind::CpkApiKey,
        other => {
            return Err(SemPortError::Config(format!(
                "unknown credential kind: {other}"
            )))
        }
    };
    let transport = match credential.mcp_registration.transport.as_str() {
        "http" => ExecutionMcpTransport::Http,
        "sse" => ExecutionMcpTransport::Sse,
        other => {
            return Err(SemPortError::Config(format!(
                "unknown MCP transport: {other}"
            )))
        }
    };
    Ok(ExecutionCredential {
        kind,
        value: credential.value,
        key_id: credential.key_id,
        mcp_registration: ExecutionMcpRegistration {
            server_name: credential.mcp_registration.server_name,
            url: credential.mcp_registration.url,
            header_name: credential.mcp_registration.header_name,
            transport,
        },
    })
}

#[async_trait]
impl SemExecutionPort for SemSdkAdapter {
    async fn submit_execution(
        &self,
        request: SemExecutionRequest,
    ) -> Result<SemExecutionAcceptance, SemPortError> {
        let supervision = supervision_mode(&request.supervision_mode)?;
        // 成对纪律（WP-B 跨工包口径；0.3 §3.1）：bootstrap 与 credential 成对
        // 在场或成对缺席，任一单边 SEM 受理 400——这里未触网先拒（fail-closed）。
        let (bootstrap, credential) = match (request.bootstrap, request.credential) {
            (None, None) => (None, None),
            (Some(b), Some(c)) => (Some(execution_bootstrap(b)), Some(execution_credential(c)?)),
            _ => {
                return Err(SemPortError::Config(
                    "bootstrap and credential must be paired (both present or both absent; PLATFORM-001 0.3 §3.1)"
                        .to_string(),
                ))
            }
        };
        let sdk_request = SubmitExecutionRequest {
            request_id: request.request_id,
            message_id: Uuid::new_v4(),
            correlation_id: request.correlation_id,
            payload: ExecutionRequest {
                execution_id: request.execution_id,
                prompt: Prompt {
                    content_type: request.prompt_content_type,
                    body: request.prompt_body,
                },
                harness_profile: request.harness_profile,
                runner_requirements: RunnerRequirements {
                    capabilities: request.runner_capabilities,
                    supervision_mode: supervision,
                },
                bootstrap,
                credential,
            },
        };
        let envelope = self
            .client
            .submit_execution(sdk_request)
            .await
            .map_err(map_sdk_error)?;
        Ok(SemExecutionAcceptance {
            execution_id: envelope.execution_id,
            accepted_at: envelope.accepted_at.to_rfc3339(),
        })
    }

    async fn get_execution(
        &self,
        execution_id: Uuid,
        condition: Option<String>,
    ) -> Result<PortExecutionRead, SemPortError> {
        let sdk_request = GetExecutionRequest {
            execution_id,
            request_id: Uuid::new_v4(),
            message_id: Uuid::new_v4(),
            condition,
        };
        match self
            .client
            .get_execution(sdk_request)
            .await
            .map_err(map_sdk_error)?
        {
            ExecutionRead::NotModified { etag } => Ok(PortExecutionRead::NotModified { etag }),
            ExecutionRead::Modified { snapshot, etag } => Ok(PortExecutionRead::Modified {
                etag,
                snapshot: SemExecutionSnapshot {
                    execution_id: snapshot.execution_id,
                    infrastructure_state: format!("{:?}", snapshot.infrastructure_state),
                    binding_epoch: snapshot.binding_epoch,
                    runner_id: snapshot.runner_id,
                    observed_at: snapshot.observed_at.to_rfc3339(),
                    version: snapshot.version,
                },
            }),
        }
    }

    async fn request_release(
        &self,
        request: SemReleaseRequest,
    ) -> Result<SemReleaseAcceptance, SemPortError> {
        let release_id = Uuid::new_v4();
        let payload = match request.expected_binding_epoch {
            None => ExecutionReleaseRequest::Unbound(UnboundReleaseRequest {
                execution_id: request.execution_id,
                release_id,
                expected_binding: ExpectedBindingUnbound,
            }),
            Some(epoch) => ExecutionReleaseRequest::Bound(BoundReleaseRequest {
                execution_id: request.execution_id,
                release_id,
                expected_binding: ExpectedBindingBound::Bound {
                    binding_epoch: epoch,
                },
                stop_policy: StopPolicy {
                    mode: StopPolicyMode::GracefulThenForce,
                    grace_period_seconds: request
                        .grace_period_seconds
                        .unwrap_or(DEFAULT_GRACE_PERIOD_SECONDS),
                },
            }),
        };
        let sdk_request = ReleaseExecutionRequest {
            request_id: Uuid::new_v4(),
            message_id: Uuid::new_v4(),
            correlation_id: request.correlation_id,
            payload,
        };
        let envelope = self
            .client
            .request_release(sdk_request)
            .await
            .map_err(map_sdk_error)?;
        Ok(SemReleaseAcceptance {
            execution_id: envelope.execution_id,
            release_id: envelope.release_id,
            release_disposition: disposition_str(envelope.release_disposition).to_string(),
            accepted_at: envelope.accepted_at.to_rfc3339(),
        })
    }
}
