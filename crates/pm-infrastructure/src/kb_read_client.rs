//! Cognition Explorer V1 — KB 只读 provider 出站客户端（AI-PM → congition kb-service）。
//!
//! 只读、无状态：转发 `kb-service` 的只读文档面
//! （`GET /v1/kb/documents[?limit=&cursor=]`、
//! `GET /v1/kb/documents/{document_id}`）。KB 是单一权威知识仓库，读取不按
//! Project/Product 分区；Product 范围授权在 BFF 层完成（Product 成员可见性）。
//!
//! 鉴权（TB-002 / 协议 §6）：kb-service 入站门是 HS256 Service JWT，`sub` 必须
//! 在调用方白名单、`aud` 必须精确匹配部署 audience。本客户端以部署注入的共享
//! 密钥为每个请求现签 300s 短期 service JWT（`sub=<caller>`、`aud=<audience>`）。
//! 缺 `AI_PM_KB_READ_BASE_URL` 或密钥不满足校验时 `from_env()` 返回 `None`，
//! BFF 端点据此 503 fail-closed，不回落示例数据。
//!
//! 响应透传：成功响应原样返回 provider JSON（`serde_json::Value`）——AI-PM
//! 组合层不重写 KB 领域字段、`revision` 或摘要；本模块只做 HTTP 状态分类。

use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// 部署注入：kb-service 基础地址（如 `http://kb-service:8092`）。
pub const ENV_BASE_URL: &str = "AI_PM_KB_READ_BASE_URL";
/// 部署注入：与 kb-service 入站验签共享的 HS256 密钥（>= 32 字节）。
pub const ENV_JWT_SECRET: &str = "AI_PM_KB_READ_JWT_SECRET";
/// 可选：service JWT 的 `aud`，默认 [`DEFAULT_AUDIENCE`]（须等于 kb-service 部署的 KB audience）。
pub const ENV_AUDIENCE: &str = "AI_PM_KB_READ_AUDIENCE";
/// 可选：service JWT 的 `sub`（须在 kb-service `allowed_callers` 白名单内），默认 [`DEFAULT_CALLER`]。
pub const ENV_CALLER: &str = "AI_PM_KB_READ_CALLER";
pub const DEFAULT_AUDIENCE: &str = "kb";
pub const DEFAULT_CALLER: &str = "ai-pm";

const SERVICE_JWT_TTL_SECONDS: u64 = 300;
const MIN_SECRET_LEN: usize = 32;
const REQUEST_TIMEOUT_SECONDS: u64 = 10;

/// KB 只读调用失败分类（到 HTTP 的映射由 pm-api 适配层决定）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KbReadError {
    /// provider 判定请求参数非法（无效 cursor、不安全 document id 等）→ 400。
    BadRequest(String),
    /// provider 判定文档不存在 → BFF 折叠为不泄露存在性的 404。
    NotFound(String),
    /// 服务间凭据被 provider 拒绝（401/403）— 部署配置问题。
    Unauthorized(String),
    /// 传输失败、超时、5xx 或响应不可解析 → 503。
    Unavailable(String),
}

impl KbReadError {
    /// provider 错误体 `{"error":{"code":"..."}}` 的 code（无则 `"unknown"`）。
    pub fn provider_code(&self) -> &str {
        match self {
            KbReadError::BadRequest(c)
            | KbReadError::NotFound(c)
            | KbReadError::Unauthorized(c) => c,
            KbReadError::Unavailable(_) => "unavailable",
        }
    }
}

/// KB 只读出站客户端。
#[derive(Debug, Clone)]
pub struct KbReadClient {
    base_url: String,
    jwt_secret: String,
    audience: String,
    caller: String,
    http: reqwest::Client,
}

impl KbReadClient {
    /// 从部署环境装配；缺基础地址或配置不合法 ⇒ `None`（BFF 503 fail-closed）。
    pub fn from_env() -> Option<Self> {
        let base_url = match std::env::var(ENV_BASE_URL) {
            Ok(v) if !v.trim().is_empty() => v,
            _ => return None,
        };
        let jwt_secret = std::env::var(ENV_JWT_SECRET).unwrap_or_default();
        let audience = std::env::var(ENV_AUDIENCE).unwrap_or_else(|_| DEFAULT_AUDIENCE.into());
        let caller = std::env::var(ENV_CALLER).unwrap_or_else(|_| DEFAULT_CALLER.into());
        match Self::new(base_url, jwt_secret, audience, caller) {
            Ok(client) => Some(client),
            Err(err) => {
                tracing::warn!(error = %err, "kb read client disabled: invalid configuration");
                None
            }
        }
    }

    /// 显式构造（测试/装配用）。`base_url` 只接受 http/https；密钥至少 32 字节。
    pub fn new(
        base_url: impl Into<String>,
        jwt_secret: impl Into<String>,
        audience: impl Into<String>,
        caller: impl Into<String>,
    ) -> Result<Self, String> {
        let base_url = base_url.into().trim().trim_end_matches('/').to_string();
        let parsed = url::Url::parse(&base_url)
            .map_err(|e| format!("{ENV_BASE_URL} is not a valid URL: {e}"))?;
        if !matches!(parsed.scheme(), "http" | "https") {
            return Err(format!("{ENV_BASE_URL} must use http or https"));
        }
        let jwt_secret = jwt_secret.into();
        if jwt_secret.len() < MIN_SECRET_LEN {
            return Err(format!(
                "{ENV_JWT_SECRET} must be at least {MIN_SECRET_LEN} bytes"
            ));
        }
        let audience = audience.into();
        if audience.trim().is_empty() {
            return Err(format!("{ENV_AUDIENCE} must not be empty"));
        }
        let caller = caller.into();
        if caller.trim().is_empty() {
            return Err(format!("{ENV_CALLER} must not be empty"));
        }
        let http = reqwest::Client::builder()
            .no_proxy()
            .timeout(Duration::from_secs(REQUEST_TIMEOUT_SECONDS))
            .build()
            .map_err(|e| format!("kb read http client build failed: {e}"))?;
        Ok(Self {
            base_url,
            jwt_secret,
            audience,
            caller,
            http,
        })
    }

    /// `GET /v1/kb/documents[?limit=&cursor=]`。
    pub async fn list_documents(
        &self,
        limit: Option<u32>,
        cursor: Option<&str>,
    ) -> Result<Value, KbReadError> {
        let mut url = self.documents_url()?;
        {
            let mut pairs = url.query_pairs_mut();
            if let Some(limit) = limit {
                pairs.append_pair("limit", &limit.to_string());
            }
            if let Some(cursor) = cursor.filter(|c| !c.is_empty()) {
                pairs.append_pair("cursor", cursor);
            }
        }
        self.get_json(url).await
    }

    /// `GET /v1/kb/documents/{document_id}`。
    pub async fn get_document(&self, document_id: &str) -> Result<Value, KbReadError> {
        let mut url = self.documents_url()?;
        url.path_segments_mut()
            .map_err(|_| KbReadError::BadRequest("invalid base url".into()))?
            .push(document_id);
        self.get_json(url).await
    }

    fn documents_url(&self) -> Result<url::Url, KbReadError> {
        let mut url = url::Url::parse(&self.base_url)
            .map_err(|_| KbReadError::Unavailable("invalid kb read base url".into()))?;
        url.path_segments_mut()
            .map_err(|_| KbReadError::Unavailable("invalid kb read base url".into()))?
            .extend(["v1", "kb", "documents"]);
        Ok(url)
    }

    async fn get_json(&self, url: url::Url) -> Result<Value, KbReadError> {
        let token = self.service_jwt(now_unix_seconds());
        let response = self
            .http
            .get(url)
            .bearer_auth(&token)
            .header(reqwest::header::ACCEPT, "application/json")
            .send()
            .await
            .map_err(|e| KbReadError::Unavailable(format!("kb read request failed: {e}")))?;
        let status = response.status();
        let body = response.text().await.unwrap_or_default();
        classify_provider_response(status.as_u16(), &body)
    }

    /// 现签 HS256 service JWT（`sub` / `aud` / `iat` / `exp`，秒级）。
    fn service_jwt(&self, now_s: u64) -> String {
        let header = URL_SAFE_NO_PAD.encode(br#"{"alg":"HS256","typ":"JWT"}"#);
        let claims = serde_json::json!({
            "sub": self.caller,
            "aud": self.audience,
            "iat": now_s,
            "exp": now_s + SERVICE_JWT_TTL_SECONDS,
        });
        let payload = URL_SAFE_NO_PAD.encode(claims.to_string().as_bytes());
        let signing_input = format!("{header}.{payload}");
        let signature = hmac_sha256(self.jwt_secret.as_bytes(), signing_input.as_bytes());
        format!("{signing_input}.{}", URL_SAFE_NO_PAD.encode(signature))
    }
}

/// 把 provider 的 HTTP 响应分类：2xx 解析 JSON 透传，其余按状态码归类。
fn classify_provider_response(status: u16, body: &str) -> Result<Value, KbReadError> {
    let code = || provider_error_code(body).unwrap_or_else(|| "unknown".to_string());
    match status {
        200..=299 => serde_json::from_str::<Value>(body)
            .map_err(|e| KbReadError::Unavailable(format!("kb read response is not JSON: {e}"))),
        400 | 422 => Err(KbReadError::BadRequest(code())),
        404 => Err(KbReadError::NotFound(code())),
        401 | 403 => Err(KbReadError::Unauthorized(code())),
        other => Err(KbReadError::Unavailable(format!(
            "kb read failed with HTTP {other}"
        ))),
    }
}

/// 取 provider 错误体里的 `error.code`。
fn provider_error_code(body: &str) -> Option<String> {
    serde_json::from_str::<Value>(body)
        .ok()?
        .pointer("/error/code")?
        .as_str()
        .map(str::to_string)
}

fn now_unix_seconds() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// 标准库之外的 HMAC-SHA256（`sha2` 已在依赖图内，不引入 `hmac` crate）。
fn hmac_sha256(key: &[u8], data: &[u8]) -> [u8; 32] {
    const BLOCK: usize = 64;
    let mut block_key = [0u8; BLOCK];
    if key.len() > BLOCK {
        let digest = Sha256::digest(key);
        block_key[..32].copy_from_slice(&digest);
    } else {
        block_key[..key.len()].copy_from_slice(key);
    }
    let mut inner_pad = [0x36u8; BLOCK];
    let mut outer_pad = [0x5cu8; BLOCK];
    for i in 0..BLOCK {
        inner_pad[i] ^= block_key[i];
        outer_pad[i] ^= block_key[i];
    }
    let mut inner = Sha256::new();
    inner.update(inner_pad);
    inner.update(data);
    let inner_digest = inner.finalize();
    let mut outer = Sha256::new();
    outer.update(outer_pad);
    outer.update(inner_digest);
    let out = outer.finalize();
    let mut result = [0u8; 32];
    result.copy_from_slice(&out);
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use wiremock::matchers::{method, path, query_param};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    fn hex(bytes: &[u8]) -> String {
        bytes.iter().map(|b| format!("{b:02x}")).collect()
    }

    fn test_client(server: &MockServer) -> KbReadClient {
        KbReadClient::new(
            server.uri(),
            "0123456789abcdef0123456789abcdef",
            "kb",
            "ai-pm",
        )
        .expect("valid test client config")
    }

    // RFC 4231 Test Case 1 / 2：HMAC-SHA256 标准向量。
    #[test]
    fn hmac_sha256_matches_rfc4231_vectors() {
        let case1 = hmac_sha256(&[0x0b; 20], b"Hi There");
        assert_eq!(
            hex(&case1),
            "b0344c61d8db38535ca8afceaf0bf12b881dc200c9833da726e9376c2e32cff7"
        );
        let case2 = hmac_sha256(b"Jefe", b"what do ya want for nothing?");
        assert_eq!(
            hex(&case2),
            "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843"
        );
    }

    #[test]
    fn service_jwt_is_hs256_with_caller_audience_and_expiry() {
        let client = KbReadClient::new(
            "http://127.0.0.1:1",
            "0123456789abcdef0123456789abcdef",
            "kb",
            "ai-pm",
        )
        .unwrap();
        let token = client.service_jwt(1_700_000_000);
        let parts: Vec<&str> = token.split('.').collect();
        assert_eq!(parts.len(), 3);
        let header = URL_SAFE_NO_PAD.decode(parts[0]).unwrap();
        assert_eq!(
            serde_json::from_slice::<Value>(&header).unwrap(),
            serde_json::json!({"alg": "HS256", "typ": "JWT"})
        );
        let claims: Value =
            serde_json::from_slice(&URL_SAFE_NO_PAD.decode(parts[1]).unwrap()).unwrap();
        assert_eq!(claims["sub"], "ai-pm");
        assert_eq!(claims["aud"], "kb");
        assert_eq!(claims["exp"], 1_700_000_300u64);
        let expected_sig = hmac_sha256(
            b"0123456789abcdef0123456789abcdef",
            format!("{}.{}", parts[0], parts[1]).as_bytes(),
        );
        assert_eq!(parts[2], URL_SAFE_NO_PAD.encode(expected_sig));
    }

    #[test]
    fn new_rejects_weak_or_invalid_configuration() {
        assert!(KbReadClient::new("http://x", "short-secret", "kb", "ai-pm").is_err());
        assert!(KbReadClient::new(
            "not a url",
            "0123456789abcdef0123456789abcdef",
            "kb",
            "ai-pm"
        )
        .is_err());
        assert!(
            KbReadClient::new("ftp://x", "0123456789abcdef0123456789abcdef", "kb", "ai-pm")
                .is_err()
        );
    }

    #[tokio::test]
    async fn list_documents_calls_kb_documents_with_bearer_and_forwards_json() {
        let server = MockServer::start().await;
        let body = serde_json::json!({
            "documents": [{
                "id": "kbdoc-order-aggregation",
                "title": "订单工单聚合设计说明",
                "summary": "s",
                "tags": ["架构"],
                "keywords": ["聚合"],
                "path": "documents/order-aggregation.md",
                "revision": "abc1234"
            }],
            "next_cursor": "opaque-cursor",
            "unreadable": ["documents/bad.md"],
            "scan_truncated": false
        });
        Mock::given(method("GET"))
            .and(path("/v1/kb/documents"))
            .and(query_param("limit", "25"))
            .and(query_param("cursor", "opaque-cursor"))
            .and(bearer_jwt())
            .respond_with(ResponseTemplate::new(200).set_body_json(body.clone()))
            .expect(1)
            .mount(&server)
            .await;
        let forwarded = test_client(&server)
            .list_documents(Some(25), Some("opaque-cursor"))
            .await
            .expect("list should succeed");
        assert_eq!(forwarded, body);
    }

    #[tokio::test]
    async fn get_document_uses_document_path_segment() {
        let server = MockServer::start().await;
        let body = serde_json::json!({
            "document": {
                "id": "kbdoc-order-aggregation",
                "title": "订单工单聚合设计说明",
                "body_markdown": "# hi",
                "path": "documents/order-aggregation.md"
            }
        });
        Mock::given(method("GET"))
            .and(path("/v1/kb/documents/kbdoc-order-aggregation"))
            .and(bearer_jwt())
            .respond_with(ResponseTemplate::new(200).set_body_json(body.clone()))
            .expect(1)
            .mount(&server)
            .await;
        let forwarded = test_client(&server)
            .get_document("kbdoc-order-aggregation")
            .await
            .expect("get should succeed");
        assert_eq!(forwarded, body);
    }

    #[tokio::test]
    async fn provider_errors_are_classified() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/v1/kb/documents/missing"))
            .respond_with(ResponseTemplate::new(404).set_body_json(serde_json::json!({
                "error": {"code": "DOCUMENT_NOT_FOUND", "message": "nope", "retryable": false}
            })))
            .mount(&server)
            .await;
        let err = test_client(&server)
            .get_document("missing")
            .await
            .unwrap_err();
        assert_eq!(err, KbReadError::NotFound("DOCUMENT_NOT_FOUND".into()));
        assert_eq!(err.provider_code(), "DOCUMENT_NOT_FOUND");
    }

    #[test]
    fn classify_provider_response_maps_codes() {
        assert_eq!(
            classify_provider_response(400, r#"{"error":{"code":"VALIDATION_FAILED"}}"#),
            Err(KbReadError::BadRequest("VALIDATION_FAILED".into()))
        );
        assert_eq!(
            classify_provider_response(403, r#"{"error":{"code":"AUTHORIZATION_DENIED"}}"#),
            Err(KbReadError::Unauthorized("AUTHORIZATION_DENIED".into()))
        );
        assert_eq!(
            classify_provider_response(500, "boom"),
            Err(KbReadError::Unavailable(
                "kb read failed with HTTP 500".into()
            ))
        );
        assert!(matches!(
            classify_provider_response(200, "not-json"),
            Err(KbReadError::Unavailable(_))
        ));
    }

    /// 真实进程联调（默认忽略）：先启动 congition `kb-service`（`AI_KB_CONFIG` 指向含
    /// `documents/**/*.md` 的 KB 仓库，`jwt.mode=hs256`），再设置
    /// `AI_PM_KB_READ_BASE_URL` / `AI_PM_KB_READ_JWT_SECRET`（与 kb-service 的
    /// `jwt.secret_env` 同值）后运行：
    /// `cargo test -p pm-infrastructure --lib live_contract_with_local_kb_service -- --ignored --nocapture`
    #[tokio::test]
    #[ignore = "live contract smoke: requires a running congition kb-service"]
    async fn live_contract_with_local_kb_service() {
        let client = KbReadClient::from_env().expect("AI_PM_KB_READ_* env must be set");
        let list = client
            .list_documents(None, None)
            .await
            .expect("list against live kb-service");
        let documents = list["documents"].as_array().expect("documents array");
        assert!(
            !documents.is_empty(),
            "KB repo must expose at least one document"
        );
        let document_id = documents[0]["id"]
            .as_str()
            .expect("document id")
            .to_string();
        let detail = client
            .get_document(&document_id)
            .await
            .expect("detail against live kb-service");
        let document = &detail["document"];
        assert_eq!(document["id"], document_id.as_str());
        assert!(document["body_markdown"].as_str().unwrap_or_default().len() > 0);
        assert!(document["path"]
            .as_str()
            .unwrap_or_default()
            .starts_with("documents/"));
        let missing = client
            .get_document("no-such-document")
            .await
            .expect_err("unknown document must be 404");
        assert!(matches!(missing, KbReadError::NotFound(_)));
    }

    use wiremock::Match;
    /// 匹配 `Authorization: Bearer <三段 base64url>`（只校验形状，密钥验签由
    /// kb-service 侧 `Hs256Verifier` 负责；本文件另有 HMAC 标准向量兜底算法）。
    struct BearerJwt;
    fn bearer_jwt() -> BearerJwt {
        BearerJwt
    }
    impl Match for BearerJwt {
        fn matches(&self, request: &wiremock::Request) -> bool {
            request
                .headers
                .get("authorization")
                .and_then(|v| v.to_str().ok())
                .and_then(|v| v.strip_prefix("Bearer "))
                .map(|token| {
                    let parts: Vec<&str> = token.split('.').collect();
                    parts.len() == 3
                        && parts.iter().all(|p| {
                            !p.is_empty()
                                && p.bytes()
                                    .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
                        })
                })
                .unwrap_or(false)
        }
    }
}
