//! Audit SSE stream: PG LISTEN/NOTIFY (`pm_audit`) -> in-process broadcast ->
//! `text/event-stream`.
//!
//! `governance.audit_log` fires `pg_notify` on every INSERT (migration 0005),
//! so this feed covers every writer without touching business code. The
//! listener owns one dedicated connection and reconnects with exponential
//! backoff; SSE subscribers only depend on the broadcast channel, so a PG blip
//! never drops the HTTP stream.
//!
//! 作用域（F1，DEV-TASK-030）：广播是进程内的原始信道，**不是授权边界**——
//! 每个订阅者按其认证主体在服务端过滤（见 [`stream_handler`]），跨租户与
//! 非 owning-Team 事件永不发出。

use std::convert::Infallible;
use std::sync::Arc;
use std::time::Duration;

use axum::extract::State;
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use serde::{Deserialize, Serialize};
use sqlx::postgres::PgListener;
use sqlx::PgPool;
use tokio::sync::broadcast;
use tokio_stream::wrappers::BroadcastStream;
use tokio_stream::StreamExt;

use crate::auth::AuthedPrincipal;
use crate::routes::AppState;

/// Notification channel shared with `governance.notify_audit_insert()`.
pub const CHANNEL: &str = "pm_audit";
const CHANNEL_CAPACITY: usize = 256;
const KEEPALIVE: Duration = Duration::from_secs(15);
const MAX_BACKOFF: Duration = Duration::from_secs(30);

/// Wire shape consumed by `frontend/src/api/types.ts::AuditLog`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AuditLog {
    pub id: String,
    pub project_id: String,
    pub actor_id: String,
    pub action: String,
    pub target_type: String,
    pub target_id: Option<String>,
    pub created_at: String,
}

/// Process-wide fan-out handle. Cloneable; subscribers come and go freely.
#[derive(Clone)]
pub struct AuditFeed {
    tx: broadcast::Sender<Arc<AuditLog>>,
}

impl Default for AuditFeed {
    fn default() -> Self {
        Self::new()
    }
}

impl AuditFeed {
    pub fn new() -> Self {
        let (tx, _) = broadcast::channel(CHANNEL_CAPACITY);
        Self { tx }
    }

    pub fn subscribe(&self) -> broadcast::Receiver<Arc<AuditLog>> {
        self.tx.subscribe()
    }

    pub fn publish(&self, log: AuditLog) {
        // Err only means "no subscribers right now" — normal, not a failure.
        let _ = self.tx.send(Arc::new(log));
    }
}

/// Parses one `pg_notify` payload. Malformed rows are logged and dropped so a
/// single bad writer can never kill the stream.
pub fn parse_notification(payload: &str) -> Option<AuditLog> {
    match serde_json::from_str::<AuditLog>(payload) {
        Ok(log) => Some(log),
        Err(err) => {
            tracing::warn!(error = %err, "dropping malformed pm_audit payload");
            None
        }
    }
}

/// Dedicated LISTEN loop. Reconnects with 1s -> 30s exponential backoff and
/// re-subscribes on every successful connect.
pub async fn run_listener(pool: PgPool, feed: AuditFeed) {
    let mut backoff = Duration::from_secs(1);
    loop {
        match PgListener::connect_with(&pool).await {
            Ok(mut listener) => {
                if let Err(err) = listener.listen(CHANNEL).await {
                    tracing::warn!(error = %err, "pm_audit LISTEN failed; retrying");
                } else {
                    tracing::info!(channel = CHANNEL, "pm_audit listener connected");
                    backoff = Duration::from_secs(1);
                    loop {
                        match listener.recv().await {
                            Ok(notification) => {
                                if let Some(log) = parse_notification(notification.payload()) {
                                    feed.publish(log);
                                }
                            }
                            Err(err) => {
                                tracing::warn!(error = %err, "pm_audit listener dropped");
                                break;
                            }
                        }
                    }
                }
            }
            Err(err) => tracing::warn!(error = %err, "pm_audit connect failed"),
        }
        tokio::time::sleep(backoff).await;
        backoff = (backoff * 2).min(MAX_BACKOFF);
    }
}

/// 服务端事件作用域过滤（TEAM-COLLAB-GREENFIELD-002 / F1，DEV-TASK-030）：
/// 每个 SSE 订阅都绑定经过认证的主体，Tenant 与 Team/Project 可见范围一律由
/// 服务端决定——事件在**序列化发送之前**完成权限过滤，前端过滤不是缓解手段。
///
/// 判定复用 `support::project_visible`（TEAM-COLLAB 授权谓词，按通道分流）：
/// - 交互人类（interactive/off）：owning Team 的有效人类成员才收得到；
/// - 机器/凭据通道（api_key/service/…）：仅显式 `core.project_member` 行；
/// - Tenant 配对始终成立（绑定主体租户，跨租户事件必然不可见）。
///
/// 项目不存在/事件解析失败/查询失败一律丢弃（fail-closed，不给错误帧——
/// 帧内容可能携带标识符）。断线重连与 keepalive 行为不变：过滤只作用于
/// broadcast 帧到 HTTP 帧的转换层，`?access_token=` 重连语义保持。
async fn event_visible_to(
    pool: &PgPool,
    principal: &AuthedPrincipal,
    log: &AuditLog,
) -> Result<bool, sqlx::Error> {
    let Ok(project_id) = log.project_id.parse::<uuid::Uuid>() else {
        return Ok(false);
    };
    crate::support::project_visible(pool, project_id, principal).await
}

/// `GET /v1/pm/events/stream` — one `event: audit` frame per new audit row.
///
/// F1 修复（原缺陷：不读取主体、不做任何作用域过滤，所有租户的所有事件对
/// 任意订阅者广播）。主体缺失（未走鉴权层）fail-closed 401。
pub(crate) async fn stream_handler(
    State(state): State<AppState>,
    principal: Option<axum::Extension<AuthedPrincipal>>,
) -> Response {
    let Some(axum::Extension(principal)) = principal else {
        return (
            axum::http::StatusCode::UNAUTHORIZED,
            axum::Json(serde_json::json!({
                "code": "IAM_AUTH_1005", "message": "missing bearer token"
            })),
        )
            .into_response();
    };
    let receiver = state.audit_feed.subscribe();
    let pool = state.pool.clone();
    let stream = BroadcastStream::new(receiver)
        .then(move |item| {
            let pool = pool.clone();
            let principal = principal.clone();
            async move {
                match item {
                    Ok(log) => match event_visible_to(&pool, &principal, &log).await {
                        Ok(true) => Event::default()
                            .event("audit")
                            .json_data(&*log)
                            .ok()
                            .map(Ok::<_, Infallible>),
                        // 不可见/查询失败：静默丢弃，不产生任何帧。
                        Ok(false) => None,
                        Err(err) => {
                            tracing::warn!(error = %err, "audit stream visibility check failed; frame dropped");
                            None
                        }
                    },
                    Err(err) => {
                        // A lagging client skips frames; the stream itself stays open.
                        tracing::warn!(error = %err, "sse subscriber lagged; frame skipped");
                        None
                    }
                }
            }
        })
        .filter_map(|frame| frame);
    Sse::new(stream)
        .keep_alive(KeepAlive::new().interval(KEEPALIVE).text("keepalive"))
        .into_response()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(target_id: Option<&str>) -> String {
        serde_json::json!({
            "id": "11111111-1111-1111-1111-111111111111",
            "project_id": "22222222-2222-2222-2222-222222222222",
            "actor_id": "33333333-3333-3333-3333-333333333333",
            "action": "task.create",
            "target_type": "task",
            "target_id": target_id,
            "created_at": "2026-10-31T03:00:00.000000Z"
        })
        .to_string()
    }

    #[test]
    fn parses_full_payload() {
        let log =
            parse_notification(&sample(Some("44444444-4444-4444-4444-444444444444"))).unwrap();
        assert_eq!(log.action, "task.create");
        assert_eq!(log.target_type, "task");
        assert_eq!(
            log.target_id.as_deref(),
            Some("44444444-4444-4444-4444-444444444444")
        );
    }

    #[test]
    fn parses_null_target_id() {
        let log = parse_notification(&sample(None)).unwrap();
        assert_eq!(log.target_id, None);
    }

    #[test]
    fn malformed_payload_is_dropped() {
        assert!(parse_notification("{\"id\":").is_none());
        assert!(parse_notification("not json").is_none());
    }

    #[tokio::test]
    async fn feed_fans_out_to_subscribers() {
        let feed = AuditFeed::new();
        let mut rx = feed.subscribe();
        feed.publish(AuditLog {
            id: "1".into(),
            project_id: "2".into(),
            actor_id: "3".into(),
            action: "task.create".into(),
            target_type: "task".into(),
            target_id: None,
            created_at: "2026-10-31T03:00:00.000000Z".into(),
        });
        let got = rx.recv().await.unwrap();
        assert_eq!(got.action, "task.create");
    }

    #[tokio::test]
    async fn publish_without_subscribers_does_not_panic() {
        AuditFeed::new().publish(AuditLog {
            id: "1".into(),
            project_id: "2".into(),
            actor_id: "3".into(),
            action: "noop".into(),
            target_type: "task".into(),
            target_id: None,
            created_at: "2026-10-31T03:00:00.000000Z".into(),
        });
    }
}
