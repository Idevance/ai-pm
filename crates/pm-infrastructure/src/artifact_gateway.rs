//! Artifact Service 接入网关——`cognivance-artifact-client::DelegatingClient` 的薄装配。
//!
//! 职责边界（`ai-pm-sdk-integration.md`）：
//! - **授权判断不在这里**：能否对某项目/产物执行某动作是业务代码的事，
//!   本模块只负责"客户端怎么构造、密钥怎么注入"；
//! - 签发钩子用纯签名 [`Rs256Signer`]（无持久化签发记录）；生产接入应
//!   换成包装了签发记录持久化（delegation_id → jti/exp 落库）的实现，
//!   通过 [`ArtifactGateway::with_shared_signer`] 注入；
//! - JWKS 公钥导出（`public_jwk`）供 AS 验签（`/.well-known/jwks.json`
//!   的 AI-PM 侧数据源）。

use std::sync::Arc;

use cognivance_artifact_client::{
    ArtifactClientConfig, DelegatingClient, Jwk, Rs256Signer, SdkError, SharedDelegationSigner,
};

/// Artifact Service 网关。
pub struct ArtifactGateway {
    delegating: DelegatingClient,
    signer: Arc<Rs256Signer>,
}

/// 装配配置。
pub struct ArtifactGatewayConfig {
    /// AS base URL，如 `http://artifact-api.internal:8110`。
    pub base_url: String,
    /// 委托 token 的 `iss`（AI-PM 的签发方标识）。
    pub issuer: String,
    /// 签名密钥 id（AS 侧 JWKS 验签 kid-strict，必须与导出的 JWK 一致）。
    pub signing_kid: String,
    /// RS256 私钥 PEM（PKCS#1 或 PKCS#8；短于 2048 位会被拒绝）。
    pub private_key_pem: String,
}

impl ArtifactGateway {
    /// 纯签名装配（签发记录不落库；联调/DEV 用）。
    pub fn new(config: ArtifactGatewayConfig) -> Result<Self, SdkError> {
        let signer = Arc::new(Rs256Signer::new(
            config.issuer,
            config.signing_kid,
            &config.private_key_pem,
        )?);
        let shared: SharedDelegationSigner = signer.clone();
        let delegating = DelegatingClient::with_signer(
            ArtifactClientConfig::new(config.base_url),
            shared,
        )?;
        Ok(Self { delegating, signer })
    }

    /// 自定义签发钩子装配（生产：带签发记录持久化的 `DelegationSigner`
    /// 实现；`Rs256Signer` 的 JWKS 导出仍由本网关持有）。
    pub fn with_shared_signer(
        base_url: impl Into<String>,
        signer: Arc<Rs256Signer>,
        delegation_signer: SharedDelegationSigner,
    ) -> Result<Self, SdkError> {
        let delegating =
            DelegatingClient::with_signer(ArtifactClientConfig::new(base_url.into()), delegation_signer)?;
        Ok(Self {
            delegating,
            signer,
        })
    }

    /// 委托调用入口（写调用逐请求签发操作绑定 token）。
    pub fn delegating(&self) -> &DelegatingClient {
        &self.delegating
    }

    /// 验签公钥（JWK）——AS 侧 JWKS 端点的 AI-PM 数据源。
    pub fn public_jwk(&self) -> Jwk {
        self.signer.public_jwk()
    }
}
