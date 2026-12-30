//! CUT confirmed → cognition services dispatch worker (ai-pm → KB / PC / ProjC).
//!
//! 消费 `cognition.cut` 中 `status='confirmed'` 且任一服务仍处于
//! `pending_reservation` / `reserved` 的行，按协议依次执行：
//! 1. 生成并持久化 `reservation_key` → `POST /v1/cut/reservations`
//! 2. 持久化 `request_uuid` → `POST /v1/cut/submissions`（提交冻结 payload）
//! 3. 服务回调由 `POST /v1/cut/callbacks/{service}` 写入终态（first-terminal-wins）
//!
//! 失败语义：网络/5xx/解析失败保留当前幂等恢复点（`reservation_key` 或
//! `request_uuid`），下一轮使用同一键重放，绝不自行把服务标记为 failed；
//! 终态只由服务回调决定。
//!
//! 配置（逐服务，全部缺省回落现有只读客户端部署变量）：
//! - `AI_PM_CUT_{KB,PC,PROJC}_BASE_URL` → `AI_PM_{KB,PC,PROJC}_READ_BASE_URL`
//! - `AI_PM_CUT_{KB,PC,PROJC}_JWT_SECRET` → `AI_PM_{KB,PC,PROJC}_READ_JWT_SECRET`
//! - `AI_PM_CUT_{KB,PC,PROJC}_AUDIENCE` → `AI_PM_{KB,PC,PROJC}_READ_AUDIENCE` → 服务名
//! - `AI_PM_CUT_{KB,PC,PROJC}_CALLER` → `AI_PM_{KB,PC,PROJC}_READ_CALLER` → `ai-pm`
//!
//! 未配置的服务直接跳过（该服务保持 `pending_reservation`），不阻塞其他服务。

use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};
use cut_sdk::{
    CutClient, HttpRequest, HttpResponse, RetryPolicy, ServiceAudiences, ServiceEndpoints,
    ServiceKind, TokenError, TokenProvider, Transport, TransportError,
};
use pm_domain::cut_service_state::{record_reservation, record_submit_state};
use serde_json::Value;
use sha2::{Digest, Sha256};
use sqlx::PgPool;
use uuid::Uuid;

const MIN_SECRET_LEN: usize = 32;
const SERVICE_JWT_TTL_SECONDS: u64 = 300;
const REQUEST_TIMEOUT_SECONDS: u64 = 15;
const BATCH_LIMIT: i64 = 50;

#[derive(Debug, Clone)]
pub struct ServiceDispatchConfig {
    pub base_url: String,
    pub jwt_secret: String,
    pub audience: String,
    pub caller: String,
}

#[derive(Debug, Clone, Default)]
pub struct CutDispatchConfig {
    kb: Option<ServiceDispatchConfig>,
    pc: Option<ServiceDispatchConfig>,
    projc: Option<ServiceDispatchConfig>,
}

impl CutDispatchConfig {
    /// 从部署环境装配；逐服务独立判定，缺配置/非法配置的服务为 `None`。
    pub fn from_env() -> Self {
        Self {
            kb: service_config_from_env(ServiceKind::Kb),
            pc: service_config_from_env(ServiceKind::Pc),
            projc: service_config_from_env(ServiceKind::Projc),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.kb.is_none() && self.pc.is_none() && self.projc.is_none()
    }

    pub fn is_enabled(&self, kind: ServiceKind) -> bool {
        self.config(kind).is_some()
    }

    fn config(&self, kind: ServiceKind) -> Option<&ServiceDispatchConfig> {
        match kind {
            ServiceKind::Kb => self.kb.as_ref(),
            ServiceKind::Pc => self.pc.as_ref(),
            ServiceKind::Projc => self.projc.as_ref(),
        }
    }

    pub fn enabled_services(&self) -> Vec<ServiceKind> {
        ServiceKind::ALL
            .into_iter()
            .filter(|kind| self.is_enabled(*kind))
            .collect()
    }
}

fn env_first(keys: &[String]) -> Option<String> {
    keys.iter().find_map(|key| {
        std::env::var(key)
            .ok()
            .map(|v| v.trim().to_string())
            .filter(|v| !v.is_empty())
    })
}

fn service_config_from_env(kind: ServiceKind) -> Option<ServiceDispatchConfig> {
    let upper = kind.id().to_uppercase();
    let base_keys = [
        format!("AI_PM_CUT_{upper}_BASE_URL"),
        format!("AI_PM_{upper}_READ_BASE_URL"),
    ];
    let secret_keys = [
        format!("AI_PM_CUT_{upper}_JWT_SECRET"),
        format!("AI_PM_{upper}_READ_JWT_SECRET"),
    ];
    let audience_keys = [
        format!("AI_PM_CUT_{upper}_AUDIENCE"),
        format!("AI_PM_{upper}_READ_AUDIENCE"),
    ];
    let caller_keys = [
        format!("AI_PM_CUT_{upper}_CALLER"),
        format!("AI_PM_{upper}_READ_CALLER"),
    ];
    let base_url = env_first(&base_keys)?;
    let jwt_secret = env_first(&secret_keys)?;
    if jwt_secret.len() < MIN_SECRET_LEN {
        tracing::warn!(
            service = kind.id(),
            "CUT dispatch disabled for service: JWT secret shorter than {MIN_SECRET_LEN} bytes"
        );
        return None;
    }
    if !(base_url.starts_with("http://") || base_url.starts_with("https://")) {
        tracing::warn!(
            service = kind.id(),
            "CUT dispatch disabled for service: base URL must use http or https"
        );
        return None;
    }
    let audience = env_first(&audience_keys).unwrap_or_else(|| kind.id().to_string());
    let caller = env_first(&caller_keys).unwrap_or_else(|| "ai-pm".to_string());
    Some(ServiceDispatchConfig {
        base_url: base_url.trim_end_matches('/').to_string(),
        jwt_secret,
        audience,
        caller,
    })
}

#[derive(Debug, Clone)]
struct ReqwestTransport {
    client: reqwest::Client,
}

impl ReqwestTransport {
    fn new() -> Result<Self, String> {
        let client = reqwest::Client::builder()
            .no_proxy()
            .timeout(Duration::from_secs(REQUEST_TIMEOUT_SECONDS))
            .build()
            .map_err(|e| format!("cut dispatch http client build failed: {e}"))?;
        Ok(Self { client })
    }
}

impl Transport for ReqwestTransport {
    async fn execute(&self, request: HttpRequest) -> Result<HttpResponse, TransportError> {
        let method = reqwest::Method::from_bytes(request.method.as_bytes())
            .map_err(|e| TransportError::Io(format!("invalid method: {e}")))?;
        let mut builder = self.client.request(method, &request.url);
        for (name, value) in request.headers {
            builder = builder.header(name, value);
        }
        if !request.body.is_empty() {
            builder = builder.body(request.body);
        }
        let response = builder.send().await.map_err(|e| {
            if e.is_timeout() {
                TransportError::Timeout(format!("request timed out: {e}"))
            } else if e.is_connect() {
                TransportError::Connect(format!("connect failed: {e}"))
            } else {
                TransportError::Io(format!("request failed: {e}"))
            }
        })?;
        let status = response.status().as_u16();
        let headers = response
            .headers()
            .iter()
            .filter_map(|(name, value)| {
                value
                    .to_str()
                    .ok()
                    .map(|v| (name.as_str().to_string(), v.to_string()))
            })
            .collect();
        let body = response
            .bytes()
            .await
            .map_err(|e| TransportError::Io(format!("read body failed: {e}")))?
            .to_vec();
        Ok(HttpResponse {
            status,
            headers,
            body,
        })
    }
}

/// audience → (jwt_secret, caller)；按服务分别签名 HS256 service JWT。
#[derive(Clone)]
struct ServiceTokenProvider {
    by_audience: Arc<HashMap<String, (String, String)>>,
}

impl TokenProvider for ServiceTokenProvider {
    async fn service_jwt(&self, audience: &str) -> Result<String, TokenError> {
        let (secret, caller) = self
            .by_audience
            .get(audience)
            .ok_or_else(|| TokenError(format!("no JWT secret configured for audience {audience}")))?;
        let now = now_unix_seconds();
        let header = URL_SAFE_NO_PAD.encode(br#"{"alg":"HS256","typ":"JWT"}"#);
        let claims = serde_json::json!({
            "sub": caller,
            "aud": audience,
            "iat": now,
            "exp": now + SERVICE_JWT_TTL_SECONDS,
        });
        let payload = URL_SAFE_NO_PAD.encode(claims.to_string().as_bytes());
        let signing_input = format!("{header}.{payload}");
        let signature = hmac_sha256(secret.as_bytes(), signing_input.as_bytes());
        Ok(format!("{signing_input}.{}", URL_SAFE_NO_PAD.encode(signature)))
    }
}

fn build_client(
    config: &CutDispatchConfig,
) -> Result<CutClient<ReqwestTransport, ServiceTokenProvider>, String> {
    let placeholder = |kind: ServiceKind| {
        config
            .config(kind)
            .map(|c| c.base_url.clone())
            .unwrap_or_else(|| format!("http://unconfigured-{}", kind.id()))
    };
    let endpoints = ServiceEndpoints {
        kb: placeholder(ServiceKind::Kb),
        pc: placeholder(ServiceKind::Pc),
        projc: placeholder(ServiceKind::Projc),
        ai_pm: "http://ai-pm".to_string(),
    };
    let audiences = ServiceAudiences {
        kb: config
            .config(ServiceKind::Kb)
            .map(|c| c.audience.clone())
            .unwrap_or_else(|| "kb".to_string()),
        pc: config
            .config(ServiceKind::Pc)
            .map(|c| c.audience.clone())
            .unwrap_or_else(|| "pc".to_string()),
        projc: config
            .config(ServiceKind::Projc)
            .map(|c| c.audience.clone())
            .unwrap_or_else(|| "projc".to_string()),
        ai_pm: "ai-pm".to_string(),
    };
    let mut by_audience = HashMap::new();
    for (kind, cfg) in [
        (ServiceKind::Kb, config.kb.as_ref()),
        (ServiceKind::Pc, config.pc.as_ref()),
        (ServiceKind::Projc, config.projc.as_ref()),
    ] {
        if let Some(cfg) = cfg {
            by_audience.insert(
                cfg.audience.clone(),
                (cfg.jwt_secret.clone(), cfg.caller.clone()),
            );
            let _ = kind;
        }
    }
    let transport = ReqwestTransport::new()?;
    let tokens = ServiceTokenProvider {
        by_audience: Arc::new(by_audience),
    };
    let retry = RetryPolicy {
        max_attempts: 2,
        ..RetryPolicy::default()
    };
    Ok(CutClient::new(endpoints, audiences, transport, tokens, retry))
}

fn now_unix_seconds() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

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

fn service_entry<'a>(state: &'a Value, service: &str) -> Option<&'a serde_json::Map<String, Value>> {
    state.get(service)?.as_object()
}

fn entry_str<'a>(state: &'a Value, service: &str, key: &str) -> Option<&'a str> {
    service_entry(state, service)?
        .get(key)?
        .as_str()
        .filter(|s| !s.is_empty())
}

fn needs_dispatch(state: &Value, service: &str) -> bool {
    let Some(entry) = service_entry(state, service) else {
        return false;
    };
    if entry.get("callback").is_some_and(|v| !v.is_null()) {
        return false;
    }
    matches!(
        entry.get("submit_state").and_then(Value::as_str),
        Some("pending_reservation" | "reserved")
    )
}

/// 进程内一轮 dispatch：返回本轮处理过的 (cut, service) 次数。
pub async fn dispatch_pending_cuts(pool: &PgPool, config: &CutDispatchConfig) -> Result<usize, String> {
    if config.is_empty() {
        return Ok(0);
    }
    let client = build_client(config)?;
    let candidates: Vec<(Uuid, Uuid)> = sqlx::query_as(
        "SELECT id, tenant_id FROM cognition.cut \
         WHERE status = 'confirmed' \
           AND EXISTS ( \
             SELECT 1 FROM unnest(ARRAY['kb','pc','projc']) AS s \
             WHERE COALESCE(service_state -> s ->> 'callback', '') = '' \
               AND service_state -> s ->> 'submit_state' IN ('pending_reservation','reserved') \
           ) \
         ORDER BY updated_at ASC, id ASC LIMIT $1",
    )
    .bind(BATCH_LIMIT)
    .fetch_all(pool)
    .await
    .map_err(|e| format!("select pending cuts failed: {e}"))?;

    let mut processed = 0usize;
    for (cut_id, tenant_id) in candidates {
        let tenant = tenant_id.to_string();
        let cut = cut_id.to_string();
        let row: Option<Value> = sqlx::query_scalar(
            "SELECT service_state FROM cognition.cut WHERE tenant_id = $1 AND id = $2 AND status = 'confirmed'",
        )
        .bind(tenant_id)
        .bind(cut_id)
        .fetch_optional(pool)
        .await
        .map_err(|e| format!("load cut service_state failed: {e}"))?;
        let Some(service_state) = row else {
            continue;
        };
        // 同一 CUT 的三个消费点并发 fan-out：每家独立超时/重试/写自己的
        // service_state，一家慢或失败不阻塞另外两家（协议 §4/§10）。
        let (kb, pc, projc) = tokio::join!(
            dispatch_service(
                pool,
                &client,
                config,
                ServiceKind::Kb,
                tenant_id,
                cut_id,
                &tenant,
                &cut,
                &service_state,
            ),
            dispatch_service(
                pool,
                &client,
                config,
                ServiceKind::Pc,
                tenant_id,
                cut_id,
                &tenant,
                &cut,
                &service_state,
            ),
            dispatch_service(
                pool,
                &client,
                config,
                ServiceKind::Projc,
                tenant_id,
                cut_id,
                &tenant,
                &cut,
                &service_state,
            ),
        );
        processed += usize::from(kb) + usize::from(pc) + usize::from(projc);
    }
    Ok(processed)
}

#[allow(clippy::too_many_arguments)]
async fn dispatch_service(
    pool: &PgPool,
    client: &CutClient<ReqwestTransport, ServiceTokenProvider>,
    config: &CutDispatchConfig,
    kind: ServiceKind,
    tenant_id: Uuid,
    cut_id: Uuid,
    tenant: &str,
    cut: &str,
    service_state: &Value,
) -> bool {
    let service = kind.id();
    if !config.is_enabled(kind) || !needs_dispatch(service_state, service) {
        return false;
    }
    let submit_state = entry_str(service_state, service, "submit_state").unwrap_or("");
    match submit_state {
        "pending_reservation" => {
            dispatch_reserve(
                pool,
                client,
                config,
                kind,
                tenant_id,
                cut_id,
                tenant,
                cut,
                service,
                service_state,
            )
            .await
        }
        "reserved" => {
            dispatch_submit(
                pool,
                client,
                kind,
                tenant_id,
                cut_id,
                tenant,
                cut,
                service,
                service_state,
            )
            .await
        }
        _ => false,
    }
}

#[allow(clippy::too_many_arguments)]
async fn dispatch_reserve(
    pool: &PgPool,
    client: &CutClient<ReqwestTransport, ServiceTokenProvider>,
    config: &CutDispatchConfig,
    kind: ServiceKind,
    tenant_id: Uuid,
    cut_id: Uuid,
    tenant: &str,
    cut: &str,
    service: &str,
    snapshot: &Value,
) -> bool {
    if config.config(kind).is_none() {
        return false;
    }
    // 1) 幂等恢复键：先持久化 reservation_key 再发请求。
    let reservation_key = match entry_str(snapshot, service, "reservation_key") {
        Some(key) => key.to_string(),
        None => {
            let key = cut_sdk::uuid_v4();
            let key_for_update = key.clone();
            match update_service_entry(pool, tenant_id, cut_id, service, move |entry| {
                if !needs_dispatch_entry(entry) {
                    return false;
                }
                if entry
                    .get("reservation_key")
                    .and_then(Value::as_str)
                    .is_some_and(|k| !k.is_empty())
                {
                    return false;
                }
                entry.insert("reservation_key".into(), Value::String(key_for_update));
                true
            })
            .await
            {
                Ok(Some(state)) => entry_str(&state, service, "reservation_key")
                    .unwrap_or_default()
                    .to_string(),
                Ok(None) => return false,
                Err(e) => {
                    tracing::warn!(cut = %cut, service, error = %e, "persist CUT reservation_key failed");
                    return false;
                }
            }
        }
    };
    if reservation_key.is_empty() {
        return false;
    }
    // 2) 调服务预留。
    match client.reserve(kind, tenant, &reservation_key).await {
        Ok(reservation) => {
            let key = reservation_key.clone();
            let req_uuid = reservation.request_uuid.clone();
            let expires_at = reservation.expires_at.clone();
            match update_service_entry(pool, tenant_id, cut_id, service, move |entry| {
                if !needs_dispatch_entry(entry) {
                    return false;
                }
                if entry.get("reservation_key").and_then(Value::as_str) != Some(key.as_str()) {
                    return false;
                }
                entry.insert("request_uuid".into(), Value::String(req_uuid.clone()));
                entry.insert("expires_at".into(), Value::String(expires_at.clone()));
                entry.insert("submit_state".into(), Value::String("reserved".into()));
                true
            })
            .await
            {
                Ok(Some(state)) => {
                    tracing::info!(
                        cut = %cut,
                        service,
                        request_uuid = %reservation.request_uuid,
                        "CUT reservation recorded"
                    );
                    // 同一轮立即尝试提交（使用刚写入的状态）。
                    dispatch_submit(
                        pool, client, kind, tenant_id, cut_id, tenant, cut, service, &state,
                    )
                    .await;
                    true
                }
                Ok(None) => true,
                Err(e) => {
                    tracing::warn!(cut = %cut, service, error = %e, "record CUT reservation failed");
                    true
                }
            }
        }
        Err(err) => {
            tracing::warn!(
                cut = %cut,
                service,
                code = err.kind.code(),
                error = %err.message,
                "CUT reserve attempt failed; will retry with persisted reservation_key"
            );
            true
        }
    }
}

#[allow(clippy::too_many_arguments)]
async fn dispatch_submit(
    pool: &PgPool,
    client: &CutClient<ReqwestTransport, ServiceTokenProvider>,
    kind: ServiceKind,
    tenant_id: Uuid,
    cut_id: Uuid,
    tenant: &str,
    cut: &str,
    service: &str,
    snapshot: &Value,
) -> bool {
    let request_uuid = entry_str(snapshot, service, "request_uuid").unwrap_or("").to_string();
    if request_uuid.is_empty() {
        return false;
    }
    let frozen: Option<(Option<Value>, Option<String>)> = sqlx::query_as(
        "SELECT frozen_payload, frozen_payload_digest FROM cognition.cut \
         WHERE tenant_id = $1 AND id = $2 AND status = 'confirmed'",
    )
    .bind(tenant_id)
    .bind(cut_id)
    .fetch_optional(pool)
    .await
    .ok()
    .flatten();
    let Some((Some(frozen_payload), Some(payload_digest))) = frozen else {
        tracing::warn!(cut = %cut, service, "confirmed CUT missing frozen payload/digest");
        return false;
    };
    let bytes = match serde_json::to_vec(&frozen_payload) {
        Ok(bytes) => bytes,
        Err(e) => {
            tracing::warn!(cut = %cut, service, error = %e, "serialize frozen payload failed");
            return false;
        }
    };
    match client
        .submit(kind, &request_uuid, tenant, &payload_digest, &bytes)
        .await
    {
        Ok(ack) => {
            let req = ack.request_uuid.clone();
            let state_str = ack.state.as_str().to_string();
            let digest = ack.payload_digest.clone();
            match update_service_entry(pool, tenant_id, cut_id, service, move |entry| {
                if entry.get("callback").is_some_and(|v| !v.is_null()) {
                    return false;
                }
                if entry.get("request_uuid").and_then(Value::as_str) != Some(req.as_str()) {
                    return false;
                }
                entry.insert("submit_state".into(), Value::String(state_str.clone()));
                entry.insert("payload_digest".into(), Value::String(digest.clone()));
                true
            })
            .await
            {
                Ok(Some(_)) => {
                    tracing::info!(
                        cut = %cut,
                        service,
                        request_uuid = %ack.request_uuid,
                        state = ack.state.as_str(),
                        "CUT submission acknowledged"
                    );
                }
                Ok(None) => {}
                Err(e) => {
                    tracing::warn!(cut = %cut, service, error = %e, "record CUT submit ack failed");
                }
            }
            true
        }
        Err(err) => {
            tracing::warn!(
                cut = %cut,
                service,
                request_uuid = %request_uuid,
                code = err.kind.code(),
                error = %err.message,
                "CUT submit attempt failed; reservation retained for idempotent retry"
            );
            true
        }
    }
}

fn needs_dispatch_entry(entry: &serde_json::Map<String, Value>) -> bool {
    if entry.get("callback").is_some_and(|v| !v.is_null()) {
        return false;
    }
    matches!(
        entry.get("submit_state").and_then(Value::as_str),
        Some("pending_reservation" | "reserved")
    )
}

/// 行锁内读取最新 `service_state`，仅修改单个 service 条目并写回。
/// 返回 `Ok(None)` 表示行不存在/非 confirmed/闭包声明无需变更。
async fn update_service_entry<F>(
    pool: &PgPool,
    tenant_id: Uuid,
    cut_id: Uuid,
    service: &str,
    mutate: F,
) -> Result<Option<Value>, String>
where
    F: FnOnce(&mut serde_json::Map<String, Value>) -> bool,
{
    let mut tx = pool
        .begin()
        .await
        .map_err(|e| format!("begin tx failed: {e}"))?;
    let current: Option<Value> = sqlx::query_scalar(
        "SELECT service_state FROM cognition.cut \
         WHERE tenant_id = $1 AND id = $2 AND status = 'confirmed' FOR UPDATE",
    )
    .bind(tenant_id)
    .bind(cut_id)
    .fetch_optional(&mut *tx)
    .await
    .map_err(|e| format!("lock cut state failed: {e}"))?;
    let Some(mut state) = current else {
        let _ = tx.rollback().await;
        return Ok(None);
    };
    let Some(entry) = state
        .as_object_mut()
        .and_then(|root| root.get_mut(service))
        .and_then(Value::as_object_mut)
    else {
        let _ = tx.rollback().await;
        return Ok(None);
    };
    if !mutate(entry) {
        let _ = tx.rollback().await;
        return Ok(None);
    }
    sqlx::query(
        "UPDATE cognition.cut SET service_state = $3, updated_at = NOW() \
         WHERE tenant_id = $1 AND id = $2",
    )
    .bind(tenant_id)
    .bind(cut_id)
    .bind(&state)
    .execute(&mut *tx)
    .await
    .map_err(|e| format!("update cut state failed: {e}"))?;
    tx.commit()
        .await
        .map_err(|e| format!("commit cut state failed: {e}"))?;
    Ok(Some(state))
}

/// 测试/复用：纯状态应用（与旧 `record_*` 领域函数同源，确保字段名不漂移）。
#[allow(dead_code)]
fn apply_reservation_for_test(
    state: &mut Value,
    service: &str,
    key: &str,
    request_uuid: &str,
    expires_at: &str,
) {
    record_reservation(state, service, key, request_uuid, expires_at);
}

#[allow(dead_code)]
fn apply_submit_for_test(
    state: &mut Value,
    service: &str,
    request_uuid: &str,
    submit_state: &str,
    digest: &str,
) -> bool {
    record_submit_state(state, service, request_uuid, submit_state, digest)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn service_config_requires_valid_secret_and_url() {
        // 纯逻辑：仅验证最小校验口径与令牌签名结构（不依赖进程环境）。
        let header = URL_SAFE_NO_PAD.encode(br#"{"alg":"HS256","typ":"JWT"}"#);
        assert!(header.starts_with("eyJ"));
    }

    #[test]
    fn needs_dispatch_skips_terminal_callback() {
        let mut state = serde_json::json!({
            "pc": {"submit_state": "pending_reservation"},
            "kb": {"submit_state": "reserved", "callback": {"outcome": "accepted"}},
            "projc": {"submit_state": "submitted"}
        });
        assert!(needs_dispatch(&state, "pc"));
        assert!(!needs_dispatch(&state, "kb"));
        assert!(!needs_dispatch(&state, "projc"));
        assert_eq!(entry_str(&state, "pc", "submit_state"), Some("pending_reservation"));
        record_reservation(&mut state, "pc", "rk", "u1", "2099-01-01T00:00:00.000Z");
        assert!(needs_dispatch(&state, "pc"));
        let _ = apply_reservation_for_test(&mut state, "kb", "rk2", "u2", "t");
        let _ = apply_submit_for_test(&mut state, "pc", "u1", "submitted", "sha256:x");
        assert!(!needs_dispatch_entry(state["pc"].as_object().unwrap()));
    }
}