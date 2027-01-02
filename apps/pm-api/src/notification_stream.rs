//! 通知刷新信号 SSE（DEV-TASK-188 WP-4）：PG LISTEN/NOTIFY (`pm_notification`)
//! → 进程内 broadcast → `text/event-stream`。
//!
//! 信号由 AI-PM outbox worker 的 `NotificationBridge` 在**通知成功投递到
//! `notification-service` 之后**发出（`SELECT pg_notify('pm_notification', …)`），
//! 因此不会出现「信号早于公告落库」的竞态（设计 §4.4 R-3）。信号只是刷新提示：
//! 只含 `tenant_id` / `project_id` / `kind`，**不含标题、正文或任何通知内容**；
//! 前端收到后重新拉取既有 `/gw/v1/notification/announcements` 与 `unread-count`。
//!
//! 作用域：广播是进程内原始信道，**不是授权边界**——每个订阅者按认证主体的
//! `tenant_id` 在服务端过滤，跨租户信号永不发出（与 `audit_stream` 同款）。
//! 轮询兜底由前端负责；PG 短暂中断只影响信号延迟，不影响通知落库与读取。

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

/// PG NOTIFY 频道名（与 `pm_infrastructure::notification_bridge` 共用同一常量）。
pub use pm_infrastructure::notification_bridge::NOTIFICATION_STREAM_CHANNEL as CHANNEL;

const CHANNEL_CAPACITY: usize = 256;
const KEEPALIVE: Duration = Duration::from_secs(15);
const MAX_BACKOFF: Duration = Duration::from_secs(30);

/// `pm_notification` 载荷：刷新信号（无通知内容）。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct NotificationSignal {
    pub tenant_id: String,
    pub project_id: String,
    pub kind: String,
}

/// Process-wide fan-out handle. Cloneable; subscribers come and go freely.
#[derive(Clone)]
pub struct NotificationFeed {
    tx: broadcast::Sender<Arc<NotificationSignal>>,
}

impl Default for NotificationFeed {
    fn default() -> Self {
        Self::new()
    }
}

impl NotificationFeed {
    pub fn new() -> Self {
        let (tx, _) = broadcast::channel(CHANNEL_CAPACITY);
        Self { tx }
    }

    pub fn subscribe(&self) -> broadcast::Receiver<Arc<NotificationSignal>> {
        self.tx.subscribe()
    }

    pub fn publish(&self, signal: NotificationSignal) {
        // Err only means "no subscribers right now" — normal, not a failure.
        let _ = self.tx.send(Arc::new(signal));
    }
}

/// 解析一条 `pg_notify` 载荷；坏载荷记 warn 并丢弃，不能杀死整条流。
pub fn parse_notification(payload: &str) -> Option<NotificationSignal> {
    match serde_json::from_str::<NotificationSignal>(payload) {
        Ok(signal) => Some(signal),
        Err(err) => {
            tracing::warn!(error = %err, "dropping malformed pm_notification payload");
            None
        }
    }
}

/// Dedicated LISTEN loop. Reconnects with 1s -> 30s exponential backoff and
/// re-subscribes on every successful connect.
pub async fn run_listener(pool: PgPool, feed: NotificationFeed) {
    let mut backoff = Duration::from_secs(1);
    loop {
        match PgListener::connect_with(&pool).await {
            Ok(mut listener) => {
                if let Err(err) = listener.listen(CHANNEL).await {
                    tracing::warn!(error = %err, "pm_notification LISTEN failed; retrying");
                } else {
                    tracing::info!(channel = CHANNEL, "pm_notification listener connected");
                    backoff = Duration::from_secs(1);
                    loop {
                        match listener.recv().await {
                            Ok(notification) => {
                                if let Some(signal) = parse_notification(notification.payload()) {
                                    feed.publish(signal);
                                }
                            }
                            Err(err) => {
                                tracing::warn!(error = %err, "pm_notification listener dropped");
                                break;
                            }
                        }
                    }
                }
            }
            Err(err) => tracing::warn!(error = %err, "pm_notification connect failed"),
        }
        tokio::time::sleep(backoff).await;
        backoff = (backoff * 2).min(MAX_BACKOFF);
    }
}

fn signal_visible_to(principal: &AuthedPrincipal, signal: &NotificationSignal) -> bool {
    signal
        .tenant_id
        .parse::<uuid::Uuid>()
        .map(|tenant_id| tenant_id == principal.tenant_id)
        .unwrap_or(false)
}

/// `GET /v1/pm/notifications/stream` — 每条投递成功的通知产生一帧
/// `event: notification`（仅刷新提示）。主体缺失（未走鉴权层）fail-closed 401。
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
    let receiver = state.notification_feed.subscribe();
    let stream = BroadcastStream::new(receiver)
        .then(move |item| {
            let principal = principal.clone();
            async move {
                match item {
                    Ok(signal) => {
                        if signal_visible_to(&principal, &signal) {
                            Event::default()
                                .event("notification")
                                .json_data(&*signal)
                                .ok()
                                .map(Ok::<_, Infallible>)
                        } else {
                            None
                        }
                    }
                    Err(err) => {
                        // A lagging client skips frames; the stream itself stays open.
                        tracing::warn!(error = %err, "notification sse subscriber lagged; frame skipped");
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

    fn sample() -> String {
        serde_json::json!({
            "tenant_id": "11111111-1111-1111-1111-111111111111",
            "project_id": "22222222-2222-2222-2222-222222222222",
            "kind": "run_completed"
        })
        .to_string()
    }

    #[test]
    fn parses_signal_payload() {
        let signal = parse_notification(&sample()).unwrap();
        assert_eq!(signal.kind, "run_completed");
        assert_eq!(signal.tenant_id, "11111111-1111-1111-1111-111111111111");
    }

    #[test]
    fn malformed_payload_is_dropped() {
        assert!(parse_notification("{\"tenant_id\":").is_none());
        assert!(parse_notification("not json").is_none());
    }

    #[tokio::test]
    async fn feed_fans_out_to_subscribers() {
        let feed = NotificationFeed::new();
        let mut rx = feed.subscribe();
        feed.publish(parse_notification(&sample()).unwrap());
        let got = rx.recv().await.unwrap();
        assert_eq!(got.kind, "run_completed");
    }

    #[tokio::test]
    async fn publish_without_subscribers_does_not_panic() {
        NotificationFeed::new().publish(parse_notification(&sample()).unwrap());
    }
}
