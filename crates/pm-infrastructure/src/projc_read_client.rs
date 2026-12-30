//! Cognition Explorer V1 — ProjC 只读 provider 出站客户端（AI-PM → congition projc-service）。
//!
//! 只读、无状态：转发 `projc-service` 的只读对象面
//! （`GET /v1/projc/projects`、
//! `GET /v1/projc/projects/{project_id}/objects[?limit=&cursor=]`、
//! `GET /v1/projc/projects/{project_id}/objects/{object_id}`），ProjC 对象以
//! Project 为边界（平台 Project ID 的 lowercase 目录形态）。
//!
//! 鉴权（TB-002 模式，与 PC 客户端同款）：projc-service 入站门是 HS256
//! Service JWT，`sub` 必须在调用方白名单、`aud` 必须精确匹配部署 audience。
//! 本客户端以部署注入的共享密钥为每个请求现签 300s 短期 service JWT
//! （`sub=<caller>`、`aud=<audience>`）。缺 `AI_PM_PROJC_READ_BASE_URL` 或密钥
//! 不满足校验时 `from_env()` 返回 `None`，BFF 端点据此 503 fail-closed，不回落
//! 示例数据。
//!
//! 响应透传：成功响应原样返回 provider JSON（`serde_json::Value`）——AI-PM
//! 组合层不重写 ProjC 领域字段、`revision` 或摘要；本模块只做 HTTP 状态分类。

use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// 部署注入：projc-service 基础地址（如 `http://projc-service:8092`）。
pub const ENV_BASE_URL: &str = "AI_PM_PROJC_READ_BASE_URL";
/// 部署注入：与 projc-service 入站验签共享的 HS256 密钥（>= 32 字节）。
pub const ENV_JWT_SECRET: &str = "AI_PM_PROJC_READ_JWT_SECRET";
/// 可选：service JWT 的 `aud`，默认 [`DEFAULT_AUDIENCE`]（须等于 projc-service 部署的 ProjC audience）。
pub const ENV_AUDIENCE: &str = "AI_PM_PROJC_READ_AUDIENCE";
/// 可选：service JWT 的 `sub`（须在 projc-service `allowed_callers` 白名单内），默认 [`DEFAULT_CALLER`]。
pub const ENV_CALLER: &str = "AI_PM_PROJC_READ_CALLER";
pub const DEFAULT_AUDIENCE: &str = "projc";
pub const DEFAULT_CALLER: &str = "ai-pm";

const SERVICE_JWT_TTL_SECONDS: u64 = 300;
const MIN_SECRET_LEN: usize = 32;
const REQUEST_TIMEOUT_SECONDS: u64 = 10;

/// ProjC 只读调用失败分类（到 HTTP 的映射由 pm-api 适配层决定）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProjCReadError {
    /// provider 判定请求参数非法（无效 cursor、非法 project/object id 等）→ 400。
    BadRequest(String),
    /// provider 判定 Project/对象不存在 → BFF 折叠为不泄露存在性的 404。
    NotFound(String),
    /// 服务间凭据被 provider 拒绝（401/403）— 部署配置问题。
    Unauthorized(String),
    /// 传输失败、超时、5xx 或响应不可解析 → 503。
    Unavailable(String),
}

impl ProjCReadError {
    /// provider 错误体 `{"error":{"code":"..."}}` 的 code（无则 `"unknown"`）。
    pub fn provider_code(&self) -> &str {
        match self {
            ProjCReadError::BadRequest(c)
            | ProjCReadError::NotFound(c)
            | ProjCReadError::Unauthorized(c) => c,
            ProjCReadError::Unavailable(_) => "unavailable",
        }
    }
}

/// ProjC 只读出站客户端。
#[derive(Debug, Clone)]
pub struct ProjCReadClient {
    base_url: String,
    jwt_secret: String,
    audience: String,
    caller: String,
    http: reqwest::Client,
}

impl ProjCReadClient {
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
                tracing::warn!(error = %err, "projc read client disabled: invalid configuration");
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
            .map_err(|e| format!("projc read http client build failed: {e}"))?;
        Ok(Self {
            base_url,
            jwt_secret,
            audience,
            caller,
            http,
        })
    }

    /// `GET /v1/projc/projects`：provider 当前持有的 Project 目录列表。
    pub async fn list_projects(&self) -> Result<Value, ProjCReadError> {
        let mut url = self.projects_url()?;
        if let Ok(mut segments) = url.path_segments_mut() {
            segments.pop_if_empty();
        }
        self.get_json(url).await
    }

    /// `GET /v1/projc/projects/{project_id}/objects[?limit=&cursor=]`。
    pub async fn list_objects(
        &self,
        project_id: &str,
        limit: Option<u32>,
        cursor: Option<&str>,
    ) -> Result<Value, ProjCReadError> {
        let mut url = self.project_objects_url(project_id)?;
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

    /// `GET /v1/projc/projects/{project_id}/objects/{object_id}`。
    pub async fn get_object(
        &self,
        project_id: &str,
        object_id: &str,
    ) -> Result<Value, ProjCReadError> {
        let mut url = self.project_objects_url(project_id)?;
        url.path_segments_mut()
            .map_err(|_| ProjCReadError::BadRequest("invalid base url".into()))?
            .push(object_id);
        self.get_json(url).await
    }

    fn projects_url(&self) -> Result<url::Url, ProjCReadError> {
        let mut url = url::Url::parse(&self.base_url)
            .map_err(|_| ProjCReadError::Unavailable("invalid projc read base url".into()))?;
        url.path_segments_mut()
            .map_err(|_| ProjCReadError::Unavailable("invalid projc read base url".into()))?
            .extend(["v1", "projc", "projects"]);
        Ok(url)
    }

    fn project_objects_url(&self, project_id: &str) -> Result<url::Url, ProjCReadError> {
        let mut url = self.projects_url()?;
        url.path_segments_mut()
            .map_err(|_| ProjCReadError::Unavailable("invalid projc read base url".into()))?
            .pop_if_empty()
            .push(project_id)
            .push("objects");
        Ok(url)
    }

    async fn get_json(&self, url: url::Url) -> Result<Value, ProjCReadError> {
        let token = self.service_jwt(now_unix_seconds());
        let response = self
            .http
            .get(url)
            .bearer_auth(&token)
            .header(reqwest::header::ACCEPT, "application/json")
            .send()
            .await
            .map_err(|e| ProjCReadError::Unavailable(format!("projc read request failed: {e}")))?;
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
fn classify_provider_response(status: u16, body: &str) -> Result<Value, ProjCReadError> {
    let code = || provider_error_code(body).unwrap_or_else(|| "unknown".to_string());
    match status {
        200..=299 => serde_json::from_str::<Value>(body)
            .map_err(|e| ProjCReadError::Unavailable(format!("projc read response is not JSON: {e}"))),
        400 | 422 => Err(ProjCReadError::BadRequest(code())),
        404 => Err(ProjCReadError::NotFound(code())),
        401 | 403 => Err(ProjCReadError::Unauthorized(code())),
        other => Err(ProjCReadError::Unavailable(format!(
            "projc read failed with HTTP {other}"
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

    fn test_client(server: &MockServer) -> ProjCReadClient {
        ProjCReadClient::new(
            server.uri(),
            "0123456789abcdef0123456789abcdef",
            "projc",
            "ai-pm",
        )
        .expect("valid test client config")
    }

    // RFC 4231 Test Case 2：HMAC-SHA256 标准向量。
    #[test]
    fn hmac_sha256_matches_rfc4231_vector() {
        let case2 = hmac_sha256(b"Jefe", b"what do ya want for nothing?");
        assert_eq!(
            hex(&case2),
            "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843"
        );
    }

    #[test]
    fn service_jwt_is_hs256_with_caller_audience_and_expiry() {
        let client = ProjCReadClient::new(
            "http://127.0.0.1:1",
            "0123456789abcdef0123456789abcdef",
            "projc",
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
        assert_eq!(claims["aud"], "projc");
        assert_eq!(claims["exp"], 1_700_000_300u64);
        let expected_sig = hmac_sha256(
            b"0123456789abcdef0123456789abcdef",
            format!("{}.{}", parts[0], parts[1]).as_bytes(),
        );
        assert_eq!(parts[2], URL_SAFE_NO_PAD.encode(expected_sig));
    }

    #[test]
    fn new_rejects_weak_or_invalid_configuration() {
        assert!(ProjCReadClient::new("http://x", "short-secret", "projc", "ai-pm").is_err());
        assert!(ProjCReadClient::new(
            "not a url",
            "0123456789abcdef0123456789abcdef",
            "projc",
            "ai-pm"
        )
        .is_err());
        assert!(ProjCReadClient::new(
            "ftp://x",
            "0123456789abcdef0123456789abcdef",
            "projc",
            "ai-pm"
        )
        .is_err());
    }

    #[tokio::test]
    async fn list_projects_calls_projects_route_with_bearer_and_forwards_json() {
        let server = MockServer::start().await;
        let body = serde_json::json!({
            "projects": [{"project_id": "00000000-0000-0000-0000-000000000031"}]
        });
        Mock::given(method("GET"))
            .and(path("/v1/projc/projects"))
            .and(bearer_jwt())
            .respond_with(ResponseTemplate::new(200).set_body_json(body.clone()))
            .expect(1)
            .mount(&server)
            .await;
        let forwarded = test_client(&server)
            .list_projects()
            .await
            .expect("projects should succeed");
        assert_eq!(forwarded, body);
    }

    #[tokio::test]
    async fn list_objects_calls_project_objects_with_bearer_and_forwards_json() {
        let server = MockServer::start().await;
        let project_id = "00000000-0000-0000-0000-000000000031";
        let body = serde_json::json!({
            "project_id": project_id,
            "objects": [{
                "id": "01JF0000000000000000000001",
                "type": "repository",
                "title": "Repo",
                "summary": "s",
                "created_at": "2026-01-01T00:00:00Z",
                "updated_at": "2026-01-02T00:00:00Z",
                "revision": "abc1234"
            }],
            "next_cursor": "opaque-cursor",
            "unreadable": []
        });
        Mock::given(method("GET"))
            .and(path(format!("/v1/projc/projects/{project_id}/objects")))
            .and(query_param("limit", "25"))
            .and(query_param("cursor", "opaque-cursor"))
            .and(bearer_jwt())
            .respond_with(ResponseTemplate::new(200).set_body_json(body.clone()))
            .expect(1)
            .mount(&server)
            .await;
        let forwarded = test_client(&server)
            .list_objects(project_id, Some(25), Some("opaque-cursor"))
            .await
            .expect("list should succeed");
        assert_eq!(forwarded, body);
    }

    #[tokio::test]
    async fn get_object_uses_object_path_segment() {
        let server = MockServer::start().await;
        let project_id = "00000000-0000-0000-0000-000000000031";
        let object_id = "01JF0000000000000000000001";
        let body = serde_json::json!({
            "project_id": project_id,
            "object": {"id": object_id, "type": "repository", "body_markdown": "# hi"}
        });
        Mock::given(method("GET"))
            .and(path(format!(
                "/v1/projc/projects/{project_id}/objects/{object_id}"
            )))
            .and(bearer_jwt())
            .respond_with(ResponseTemplate::new(200).set_body_json(body.clone()))
            .expect(1)
            .mount(&server)
            .await;
        let forwarded = test_client(&server)
            .get_object(project_id, object_id)
            .await
            .expect("get should succeed");
        assert_eq!(forwarded, body);
    }

    #[tokio::test]
    async fn provider_errors_are_classified() {
        let server = MockServer::start().await;
        let project_id = "00000000-0000-0000-0000-000000000031";
        Mock::given(method("GET"))
            .and(path(format!(
                "/v1/projc/projects/{project_id}/objects/01jf00000000000000000000zz"
            )))
            .respond_with(ResponseTemplate::new(404).set_body_json(serde_json::json!({
                "error": {"code": "OBJECT_NOT_FOUND", "message": "nope", "retryable": false}
            })))
            .mount(&server)
            .await;
        let err = test_client(&server)
            .get_object(project_id, "01jf00000000000000000000zz")
            .await
            .unwrap_err();
        assert_eq!(err, ProjCReadError::NotFound("OBJECT_NOT_FOUND".into()));
        assert_eq!(err.provider_code(), "OBJECT_NOT_FOUND");
    }

    #[test]
    fn classify_provider_response_maps_codes() {
        assert_eq!(
            classify_provider_response(400, r#"{"error":{"code":"VALIDATION_FAILED"}}"#),
            Err(ProjCReadError::BadRequest("VALIDATION_FAILED".into()))
        );
        assert_eq!(
            classify_provider_response(403, r#"{"error":{"code":"AUTHORIZATION_DENIED"}}"#),
            Err(ProjCReadError::Unauthorized("AUTHORIZATION_DENIED".into()))
        );
        assert_eq!(
            classify_provider_response(500, "boom"),
            Err(ProjCReadError::Unavailable(
                "projc read failed with HTTP 500".into()
            ))
        );
        assert!(matches!(
            classify_provider_response(200, "not-json"),
            Err(ProjCReadError::Unavailable(_))
        ));
    }

    /// 真实进程联调（默认忽略）：先启动 congition `projc-service`（`AI_PROJC_CONFIG`
    /// 指向含 `projects/<project-id>/objects/` 的 ProjC 仓库，`jwt.mode=hs256`），
    /// 再设置 `AI_PM_PROJC_READ_BASE_URL` / `AI_PM_PROJC_READ_JWT_SECRET`（与
    /// projc-service 的 `jwt.secret_env` 同值）/ `AI_PM_PROJC_READ_SMOKE_PROJECT_ID`
    /// 后运行：
    /// `cargo test -p pm-infrastructure --lib live_contract_with_local_projc_service -- --ignored --nocapture`
    #[tokio::test]
    #[ignore = "live contract smoke: requires a running congition projc-service"]
    async fn live_contract_with_local_projc_service() {
        let client = ProjCReadClient::from_env().expect("AI_PM_PROJC_READ_* env must be set");
        let project_id =
            std::env::var("AI_PM_PROJC_READ_SMOKE_PROJECT_ID").expect("smoke project id env");
        let projects = client
            .list_projects()
            .await
            .expect("projects against live projc-service");
        let ids: Vec<&str> = projects["projects"]
            .as_array()
            .expect("projects array")
            .iter()
            .filter_map(|p| p["project_id"].as_str())
            .collect();
        assert!(
            ids.contains(&project_id.as_str()),
            "live projc-service must expose project {project_id}; got {ids:?}"
        );
        let list = client
            .list_objects(&project_id, None, None)
            .await
            .expect("list against live projc-service");
        assert_eq!(list["project_id"], project_id.as_str());
        let objects = list["objects"].as_array().expect("objects array");
        assert!(
            !objects.is_empty(),
            "project must expose at least one object"
        );
        let object_id = objects[0]["id"].as_str().expect("object id").to_string();
        let detail = client
            .get_object(&project_id, &object_id)
            .await
            .expect("detail against live projc-service");
        let object = &detail["object"];
        assert_eq!(object["id"], object_id.as_str());
        assert!(object["body_markdown"].as_str().unwrap_or_default().len() > 0);
        assert!(object["path"]
            .as_str()
            .unwrap_or_default()
            .starts_with(&format!("projects/{project_id}/objects/")));
        let missing = client
            .get_object(&project_id, "01jf00000000000000000000zz")
            .await
            .expect_err("unknown object must be 404");
        assert!(matches!(missing, ProjCReadError::NotFound(_)));
    }

    use wiremock::Match;
    /// 匹配 `Authorization: Bearer <三段 base64url>`（只校验形状，密钥验签由
    /// projc-service 侧 `Hs256Verifier` 负责；本文件另有 HMAC 标准向量兜底算法）。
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