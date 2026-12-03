//! Artifact 服务发布通道 adapter——用 `cognivance-artifact-client::DelegatingClient` 实现
//! `pm_application::visualization::ArtifactPublisher` 端口。
//!
//! 职责边界（与 `sem_sdk_adapter` 同款分工）：
//! - 协议细节（委托 token 签发、请求指纹化、传输）由 SDK 承担，本模块只做
//!   **Grant 构造、DTO 转换、对象面中转与错误分类**；
//! - 业务授权判断不在 adapter：`Grant` 的 tenant/project/subject 全部来自
//!   AI-PM 已验证的调用方上下文（由 port DTO 携带）；
//! - `delegation_id` 是 AI-PM 侧签发记录标识——当前网关是纯签名装配
//!   （签发记录不落库，见 `artifact_gateway` 模块注释），故每次写调用生成
//!   新 Uuid；接入签发记录持久化后应改为读取落库记录的 id；
//! - 对象存储面：装配了 `ArtifactStore`（LMMS `file-service`）时，写草稿先上传
//!   `VizSpec` JSON 字节拿到真实 `source_object_id` + `sha256` 再建版本会话，并尽力
//!   触发 `seecode` 渲染生成 Job；读产物按版本 `manifest.object_id` 从 `file-service`
//!   回取字节。未装配 `ArtifactStore`（如纯 wiremock 契约单测）时走元数据直通。

use std::sync::Arc;

use async_trait::async_trait;
use cognivance_artifact_client::{
    contract::{
        CreateArtifactRequest, CreateGenerationJobRequest, CreateVersionSessionRequest,
        SetCurrentVersionRequest,
    },
    ArtifactClientConfig, DelegatingClient, ErrorCode, Grant, ReadAction, Rs256Signer, SdkError,
    SharedDelegationSigner, WriteOptions,
};
use sha2::{Digest, Sha256};
use uuid::Uuid;

use pm_application::docproc_service::ArtifactStore;
use pm_application::visualization::artifact_service::{
    ArtifactPublisher, ArtifactServiceError, ServiceArtifactRef, ServiceDraftRequest,
    ServiceOutputPayload, ServiceOutputRequest, ServicePublishRequest, ServiceSpecRequest,
};

use crate::artifact_gateway::ArtifactGatewayConfig;

/// `cognivance-artifact-client::DelegatingClient` 的 viz 产物发布通道 adapter。
pub struct DelegatingArtifactPublisher {
    delegating: DelegatingClient,
    signer: Arc<Rs256Signer>,
    object_store: Option<Arc<dyn ArtifactStore>>,
}

impl DelegatingArtifactPublisher {
    /// 以网关配置构造（签名密钥解析失败即失败——fail-fast；默认无对象存储）。
    pub fn new(config: ArtifactGatewayConfig) -> Result<Self, SdkError> {
        let signer = Arc::new(Rs256Signer::new(
            config.issuer,
            config.signing_kid,
            &config.private_key_pem,
        )?);
        let shared: SharedDelegationSigner = signer.clone();
        let delegating =
            DelegatingClient::with_signer(ArtifactClientConfig::new(config.base_url), shared)?;
        Ok(Self {
            delegating,
            signer,
            object_store: None,
        })
    }

    /// 注入对象存储面（LMMS `file-service`），启用源 spec 上传、SeeCode 生成触发与输出下载。
    pub fn with_object_store(mut self, store: Arc<dyn ArtifactStore>) -> Self {
        self.object_store = Some(store);
        self
    }

    /// 导出 `GET /.well-known/jwks.json` 公钥集（供 `smark-artifact-service` 验签）。
    pub fn jwks_json(&self) -> serde_json::Value {
        serde_json::to_value(Rs256Signer::jwks([self.signer.as_ref()]))
            .unwrap_or_else(|_| serde_json::json!({ "keys": [] }))
    }

    /// 环境装配：`ARTIFACT_SERVICE_BASE_URL` / `_ISSUER` / `_SIGNING_KID` /
    /// `_PRIVATE_KEY_PEM` 任一缺失或为空 → `None`（服务未配置，调用方
    /// fail-closed）；配置了但密钥无效同样返回 `None`（warn 日志可观测）。
    ///
    /// 若同时配置了 LMMS `SERVICE_BOOTSTRAP_FILE`，自动装配 `FileServiceStore`
    /// 作为源 spec 与渲染输出的对象面。
    pub fn from_env() -> Option<Self> {
        let env = |name: &str| {
            std::env::var(name)
                .ok()
                .map(|v| v.trim().to_string())
                .filter(|v| !v.is_empty())
        };
        let Some(base_url) = env("ARTIFACT_SERVICE_BASE_URL") else {
            return None;
        };
        let missing = |name: &str| {
            tracing::warn!("ARTIFACT_SERVICE_BASE_URL 已配置但缺 {name}，artifact 服务通道停用");
            None
        };
        let issuer =
            env("ARTIFACT_SERVICE_ISSUER").or_else(|| missing("ARTIFACT_SERVICE_ISSUER"))?;
        let signing_kid = env("ARTIFACT_SERVICE_SIGNING_KID")
            .or_else(|| missing("ARTIFACT_SERVICE_SIGNING_KID"))?;
        let private_key_pem = env("ARTIFACT_SERVICE_PRIVATE_KEY_PEM")
            .or_else(|| missing("ARTIFACT_SERVICE_PRIVATE_KEY_PEM"))?
            .replace("\\n", "\n");
        match Self::new(ArtifactGatewayConfig {
            base_url,
            issuer,
            signing_kid,
            private_key_pem,
        }) {
            Ok(mut publisher) => {
                if let Some(store) = crate::docproc_store::FileServiceStore::from_env("pm-api") {
                    publisher.object_store = Some(store);
                }
                Some(publisher)
            }
            Err(e) => {
                tracing::warn!(error = %e, "artifact 服务通道装配失败（密钥无效？），停用");
                None
            }
        }
    }

    /// 写/读调用 Grant（DEV 纯签名装配：delegation_id 每次新生成，见模块注释）。
    fn grant(
        tenant_id: Uuid,
        project_id: Uuid,
        subject: &str,
        lmms_tid: Option<&str>,
        artifact: Option<Uuid>,
    ) -> Grant {
        let mut grant = Grant::new(tenant_id, project_id, subject, Uuid::new_v4());
        if let Some(tid) = lmms_tid.filter(|v| !v.trim().is_empty()) {
            grant = grant.lmms_tid(tid);
        }
        match artifact {
            Some(id) => grant.narrowed_to(id),
            None => grant,
        }
    }

    /// 尽力触发 `seecode` 渲染生成 Job（供 `artifact-worker` 异步渲染 SVG）。
    /// 不阻断草稿创建：若 spec 为空图或渲染服务暂不可用，仅记录告警。
    async fn trigger_seecode_generation(&self, request: &ServiceDraftRequest, artifact_id: Uuid) {
        let Ok(viz_spec) =
            serde_json::from_value::<pm_domain::visualization::VizSpec>(request.spec.clone())
        else {
            return;
        };
        let Ok(compiled) = pm_application::visualization::seecode_compiler::compile(&viz_spec)
        else {
            return;
        };
        let grant = Self::grant(
            request.tenant_id,
            request.project_id,
            &request.subject,
            request.lmms_tid.as_deref(),
            Some(artifact_id),
        );
        let input = serde_json::json!({
            "schema": "smark.seecode.input",
            "schema_version": "1",
            "diagram": compiled.spec,
        });
        let job_req = CreateGenerationJobRequest {
            generator_id: "seecode".to_string(),
            input,
            options: None,
            expected_current_version_id: None,
            caller_request_id: Uuid::new_v4(),
        };
        if let Err(err) = self
            .delegating
            .request_generation(&grant, artifact_id, job_req, WriteOptions::new())
            .await
        {
            tracing::warn!(
                artifact_id = %artifact_id,
                error = %err,
                "trigger seecode generation job failed (draft preserved)"
            );
        }
    }
}

fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut out = String::with_capacity(64);
    for b in digest {
        use std::fmt::Write as _;
        let _ = write!(&mut out, "{b:02x}");
    }
    out
}

fn looks_like_viz_spec(value: &serde_json::Value) -> bool {
    let Some(obj) = value.as_object() else {
        return false;
    };
    obj.contains_key("spec_version") || obj.contains_key("nodes") || obj.contains_key("view")
}

/// SDK 错误 → port 错误分类。
fn map_sdk_error(err: SdkError) -> ArtifactServiceError {
    match err {
        SdkError::Api { code, message, .. } => match code {
            ErrorCode::VersionConflict
            | ErrorCode::ArtifactKeyConflict
            | ErrorCode::IdempotencyKeyReused
            | ErrorCode::CallerRequestIdReused
            | ErrorCode::IdempotencyKeyCrossIdentity => ArtifactServiceError::Conflict(message),
            ErrorCode::ResourceNotFound => {
                ArtifactServiceError::Conflict(format!("not found: {message}"))
            }
            other => ArtifactServiceError::Rejected(format!("{}: {message}", other.as_str())),
        },
        SdkError::Transport(e) => ArtifactServiceError::Transport(e.to_string()),
        SdkError::Unexpected { status, body } => {
            ArtifactServiceError::Rejected(format!("unexpected response ({status}): {body}"))
        }
        SdkError::Delegation(detail) | SdkError::InvalidInput(detail) => {
            ArtifactServiceError::Config(detail)
        }
        // SDK 标记 #[non_exhaustive]：未来新变体按拒绝处理（前向安全）
        other => ArtifactServiceError::Rejected(other.to_string()),
    }
}

#[async_trait]
impl ArtifactPublisher for DelegatingArtifactPublisher {
    async fn create_artifact_with_version(
        &self,
        request: ServiceDraftRequest,
    ) -> Result<ServiceArtifactRef, ArtifactServiceError> {
        // 幂等锚：同槽位重复 draft 解析为 ExistingKey（服务侧 artifact_key 唯一）
        let grant = Self::grant(
            request.tenant_id,
            request.project_id,
            &request.subject,
            request.lmms_tid.as_deref(),
            None,
        );
        let options = WriteOptions::new()
            .caller_request_id(Uuid::new_v4())
            .idempotency_key(format!(
                "viz-artifact:{}:{}",
                request.project_id, request.artifact_key
            ));
        let artifact = self
            .delegating
            .create_artifact(
                &grant,
                CreateArtifactRequest {
                    project_id: request.project_id,
                    name: request.name.clone(),
                    artifact_type: request.artifact_type.clone(),
                    artifact_key: Some(request.artifact_key.clone()),
                    description: None,
                    category: None,
                },
                options,
            )
            .await
            .map_err(map_sdk_error)?
            .into_value()
            .artifact;

        let artifact_id = artifact.id;

        // 若装配了对象存储（LMMS file-service）且租户具备 lmms_tid，先把 spec JSON 上传为源对象，
        // 满足 smark-artifact-service WP-AS-05 的 `source_object_id` + `source_sha256` 校验契约。
        let (source_object_id, source_sha256) =
            match (self.object_store.as_ref(), request.lmms_tid.as_deref()) {
                (Some(store), Some(tid)) => {
                    let bytes = serde_json::to_vec(&request.spec).map_err(|e| {
                        ArtifactServiceError::Rejected(format!("serialize viz spec failed: {e}"))
                    })?;
                    let sha = sha256_hex(&bytes);
                    let filename = format!("{}.spec.json", request.artifact_key.replace('/', "_"));
                    let object_id = store.put(tid, &filename, bytes).await.map_err(|e| {
                        ArtifactServiceError::Transport(format!(
                            "upload viz spec to file-service failed: {e}"
                        ))
                    })?;
                    (Some(object_id), sha)
                }
                _ => (None, request.source_sha256.clone()),
            };

        let grant = Self::grant(
            request.tenant_id,
            request.project_id,
            &request.subject,
            request.lmms_tid.as_deref(),
            Some(artifact_id),
        );
        let idempotency_key = format!(
            "viz-version:{}:{}:{}",
            request.project_id, request.artifact_key, source_sha256
        );
        let version = self
            .delegating
            .create_version_session(
                &grant,
                artifact_id,
                CreateVersionSessionRequest {
                    source_format: Some(request.source_format.clone()),
                    source_object_id,
                    source_sha256: Some(source_sha256),
                },
                WriteOptions::new()
                    .caller_request_id(Uuid::new_v4())
                    .idempotency_key(idempotency_key),
            )
            .await
            .map_err(map_sdk_error)?
            .into_value();

        // 若已接入对象面，异步触发 SeeCode 渲染生成 Job（SVG 输出由 artifact-worker 产出）
        if self.object_store.is_some() {
            self.trigger_seecode_generation(&request, artifact_id).await;
        }

        Ok(ServiceArtifactRef {
            service_artifact_id: artifact_id,
            service_version_id: version.id,
        })
    }

    async fn publish_version(
        &self,
        request: ServicePublishRequest,
    ) -> Result<(), ArtifactServiceError> {
        // 顺序契约：commit（pending → ready）**然后** setCurrent（当前指针切换）
        let grant = Self::grant(
            request.tenant_id,
            request.project_id,
            &request.subject,
            request.lmms_tid.as_deref(),
            Some(request.service_artifact_id),
        );
        self.delegating
            .commit_version(
                &grant,
                request.service_artifact_id,
                request.service_version_id,
                WriteOptions::new().caller_request_id(Uuid::new_v4()),
            )
            .await
            .map_err(map_sdk_error)?;
        self.delegating
            .set_current_version(
                &grant,
                request.service_artifact_id,
                SetCurrentVersionRequest {
                    version_id: request.service_version_id,
                    expected_current_version_id: None,
                },
                WriteOptions::new().caller_request_id(Uuid::new_v4()),
            )
            .await
            .map_err(map_sdk_error)?;
        Ok(())
    }

    async fn fetch_spec(
        &self,
        request: ServiceSpecRequest,
    ) -> Result<Option<serde_json::Value>, ArtifactServiceError> {
        // 读委托不绑定具体请求，TTL 内可复用；这里逐调用签发（adapter 无状态）
        let grant = Self::grant(
            request.tenant_id,
            request.project_id,
            &request.subject,
            request.lmms_tid.as_deref(),
            Some(request.service_artifact_id),
        );
        let token = self
            .delegating
            .authorize(&grant, ReadAction::VersionRead)
            .await
            .map_err(map_sdk_error)?;
        let version = match self
            .delegating
            .get_version(
                &token,
                request.service_artifact_id,
                request.service_version_id,
            )
            .await
        {
            Ok(v) => v,
            Err(SdkError::Api {
                code: ErrorCode::ResourceNotFound,
                ..
            }) => return Ok(None),
            Err(e) => return Err(map_sdk_error(e)),
        };

        // 1. manifest 直接承载完整 VizSpec（如契约测试或内联模式）
        if looks_like_viz_spec(&version.manifest) {
            return Ok(Some(version.manifest));
        }

        // 2. WP-AS-05 模式：从 source_object_id 或 manifest.object_id 下载源 JSON
        let object_id = version.source_object_id.as_deref().or_else(|| {
            version
                .manifest
                .get("object_id")
                .and_then(serde_json::Value::as_str)
        });
        if let (Some(store), Some(tid), Some(oid)) = (
            self.object_store.as_ref(),
            request.lmms_tid.as_deref(),
            object_id,
        ) {
            let bytes = store.get(tid, oid).await.map_err(|e| {
                ArtifactServiceError::Transport(format!(
                    "download viz spec from file-service failed: {e}"
                ))
            })?;
            let parsed: serde_json::Value = serde_json::from_slice(&bytes).map_err(|e| {
                ArtifactServiceError::Rejected(format!("parse viz spec json failed: {e}"))
            })?;
            return Ok(Some(parsed));
        }

        Ok(None)
    }

    async fn fetch_output(
        &self,
        request: ServiceOutputRequest,
    ) -> Result<Option<ServiceOutputPayload>, ArtifactServiceError> {
        let (Some(store), Some(tid)) = (self.object_store.as_ref(), request.lmms_tid.as_deref())
        else {
            return Ok(None);
        };
        let grant = Self::grant(
            request.tenant_id,
            request.project_id,
            &request.subject,
            Some(tid),
            Some(request.service_artifact_id),
        );
        let token = self
            .delegating
            .authorize(&grant, ReadAction::VersionRead)
            .await
            .map_err(map_sdk_error)?;

        let want_svg = request.format.eq_ignore_ascii_case("svg");
        let versions = self
            .delegating
            .list_versions(&token, request.service_artifact_id, Some(20))
            .await
            .map_err(map_sdk_error)?;

        // 优先取最新的 ready SeeCode 渲染版本（manifest.object_id 指向 SVG 对象）
        let selected = if want_svg {
            versions.items.iter().find(|v| {
                v.state == "ready"
                    && v.generator_id.as_deref() == Some("seecode")
                    && v.manifest
                        .get("object_id")
                        .and_then(serde_json::Value::as_str)
                        .is_some()
            })
        } else {
            versions.items.iter().find(|v| {
                v.id == request.service_version_id
                    && v.manifest
                        .get("object_id")
                        .and_then(serde_json::Value::as_str)
                        .is_some()
            })
        };

        let Some(version) = selected else {
            return Ok(None);
        };
        let Some(object_id) = version
            .manifest
            .get("object_id")
            .and_then(serde_json::Value::as_str)
        else {
            return Ok(None);
        };
        let content_type = version
            .manifest
            .get("content_type")
            .and_then(serde_json::Value::as_str)
            .unwrap_or(if want_svg {
                "image/svg+xml; charset=utf-8"
            } else {
                "application/octet-stream"
            })
            .to_string();
        let bytes = store.get(tid, object_id).await.map_err(|e| {
            ArtifactServiceError::Transport(format!("download artifact output failed: {e}"))
        })?;
        Ok(Some(ServiceOutputPayload {
            bytes,
            content_type,
        }))
    }
}
