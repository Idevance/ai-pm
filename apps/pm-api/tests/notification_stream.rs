//! DEV-TASK-188 WP-4：通知刷新信号 SSE 契约（`GET /v1/pm/notifications/stream`）。
//!
//! 覆盖：
//! - 未带 token → 401；`?access_token=` 白名单对本路径放行、对其它业务路径
//!   不放行（token-in-URL 面不扩大）；
//! - `text/event-stream` 帧格式（`event: notification` + JSON 载荷仅
//!   tenant/project/kind，不含通知正文）；
//! - 租户隔离：跨租户信号永不出帧、不断流；
//! - 真实 PG NOTIFY 链路：`pg_notify('pm_notification', …)` → LISTEN →
//!   broadcast → SSE；坏载荷被丢弃且不杀流。

use std::sync::Arc;
use std::time::Duration;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use digua_common_jwt::{sign_token, JWKSCache};
use pm_api::audit_stream::AuditFeed;
use pm_api::auth::AuthConfig;
use pm_api::notification_stream::{
    parse_notification, run_listener, NotificationFeed, NotificationSignal,
};
use pm_api::routes::router_with_auth_config_and_feeds;
use serde_json::json;
use sqlx::PgPool;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tower::ServiceExt;
use uuid::Uuid;

const PRIVATE_PEM: &str = include_str!("keys/private.pem");
const PUBLIC_PEM: &str = include_str!("keys/public.pem");

fn test_jwks() -> Arc<JWKSCache> {
    Arc::new(JWKSCache::from_pem(PUBLIC_PEM).expect("test public key must parse"))
}

fn sign(claims: serde_json::Value, ttl: Duration) -> String {
    sign_token(PRIVATE_PEM, &claims, ttl).expect("test token must sign")
}

async fn wait_for(stream: &mut TcpStream, needle: &str, timeout: Duration) -> String {
    let mut buf = Vec::new();
    let mut chunk = [0u8; 1024];
    tokio::time::timeout(timeout, async {
        loop {
            let read = stream.read(&mut chunk).await.expect("socket read");
            if read == 0 {
                break;
            }
            buf.extend_from_slice(&chunk[..read]);
            if String::from_utf8_lossy(&buf).contains(needle) {
                break;
            }
        }
    })
    .await
    .unwrap_or_else(|_| panic!("timed out waiting for {needle:?}"));
    String::from_utf8_lossy(&buf).into_owned()
}

async fn expect_no_frame(stream: &mut TcpStream, needle: &str, wait: Duration) {
    let mut buf = Vec::new();
    let mut chunk = [0u8; 1024];
    let _ = tokio::time::timeout(wait, async {
        loop {
            let read = stream.read(&mut chunk).await.expect("socket read");
            if read == 0 {
                break;
            }
            buf.extend_from_slice(&chunk[..read]);
            if String::from_utf8_lossy(&buf).contains(needle) {
                break;
            }
        }
    })
    .await;
    let seen = String::from_utf8_lossy(&buf).into_owned();
    assert!(
        !seen.contains(needle),
        "out-of-scope signal must not be delivered, got: {seen}"
    );
}

/// 造一个隔离租户（external_key = tid）与其人类成员（JWT sub = subject）。
async fn seed_user(pool: &PgPool, tid: u64, subject: &str) -> (Uuid, Uuid) {
    let tenant_id: Uuid = sqlx::query_scalar(
        "INSERT INTO core.tenant (provider, external_key, display_name) \
         VALUES ('lmms', $1, 'notify world') RETURNING id",
    )
    .bind(tid.to_string())
    .fetch_one(pool)
    .await
    .unwrap();
    let principal_id: Uuid = sqlx::query_scalar(
        "INSERT INTO core.principal (kind, display_name, is_active) \
         VALUES ('human', $1, true) RETURNING id",
    )
    .bind(subject)
    .fetch_one(pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO core.principal_identity (provider, tenant_id, subject, principal_id) \
         VALUES ('lmms', $1, $2, $3)",
    )
    .bind(tenant_id)
    .bind(subject)
    .bind(principal_id)
    .execute(pool)
    .await
    .unwrap();
    (tenant_id, principal_id)
}

fn token_for(tid: u64, subject: &str) -> String {
    sign(
        json!({ "sub": subject, "tid": tid, "purpose": "user_login" }),
        Duration::from_secs(300),
    )
}

async fn spawn_server(pool: &PgPool) -> (String, NotificationFeed) {
    let feed = NotificationFeed::new();
    tokio::spawn(run_listener(pool.clone(), feed.clone()));
    let app = router_with_auth_config_and_feeds(
        pool.clone(),
        test_jwks(),
        AuthConfig::default(),
        AuditFeed::new(),
        feed.clone(),
    );
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    // Give the spawned LISTEN loop a beat so tests never race its handshake.
    tokio::time::sleep(Duration::from_millis(300)).await;
    (format!("{addr}"), feed)
}

async fn open_stream(addr: &str, query: &str) -> TcpStream {
    let mut stream = TcpStream::connect(addr).await.expect("connect");
    let request = format!(
        "GET /v1/pm/notifications/stream{query} HTTP/1.1\r\nHost: {addr}\r\nAccept: text/event-stream\r\nConnection: keep-alive\r\n\r\n"
    );
    stream.write_all(request.as_bytes()).await.unwrap();
    stream
}

#[sqlx::test(migrations = "../../migrations")]
async fn stream_without_token_is_unauthorized(pool: PgPool) {
    let app = router_with_auth_config_and_feeds(
        pool,
        test_jwks(),
        AuthConfig::default(),
        AuditFeed::new(),
        NotificationFeed::new(),
    );
    let response = app
        .oneshot(
            Request::builder()
                .uri("/v1/pm/notifications/stream")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
}

#[sqlx::test(migrations = "../../migrations")]
async fn query_token_fallback_is_scoped_to_sse_paths(pool: PgPool) {
    let (_, _) = seed_user(&pool, 7, "usr-7").await;
    let token = token_for(7, "usr-7");
    let app = router_with_auth_config_and_feeds(
        pool,
        test_jwks(),
        AuthConfig::default(),
        AuditFeed::new(),
        NotificationFeed::new(),
    );
    // 普通业务路径不接受 query token（只认 Authorization 头）。
    let response = app
        .oneshot(
            Request::builder()
                .uri(format!("/v1/pm/me?access_token={token}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
}

#[sqlx::test(migrations = "../../migrations")]
async fn query_token_streams_tenant_scoped_refresh_signals_via_pg_notify(pool: PgPool) {
    let (tenant_x, _) = seed_user(&pool, 1, "usr-x").await;
    let (tenant_y, _) = seed_user(&pool, 2, "usr-y").await;
    let project_x = Uuid::new_v4();
    let project_y = Uuid::new_v4();
    let (addr, feed) = spawn_server(&pool).await;
    let mut stream = open_stream(&addr, &format!("?access_token={}", token_for(1, "usr-x"))).await;

    let head = wait_for(&mut stream, "\r\n\r\n", Duration::from_secs(5)).await;
    assert!(
        head.starts_with("HTTP/1.1 200"),
        "expected 200, got: {head}"
    );
    assert!(
        head.to_ascii_lowercase()
            .contains("content-type: text/event-stream"),
        "expected SSE content type, got: {head}"
    );

    // 跨租户信号（直接经 feed，相当于别的租户的 NOTIFY 被同进程 LISTEN 收到）
    // 必须被丢弃且不断流。
    feed.publish(NotificationSignal {
        tenant_id: tenant_y.to_string(),
        project_id: project_y.to_string(),
        kind: "run_completed".into(),
    });
    expect_no_frame(
        &mut stream,
        &project_y.to_string(),
        Duration::from_millis(600),
    )
    .await;

    // 真实链路：坏载荷（丢弃、不杀流）→ 合法 pg_notify（发出 event: notification）。
    sqlx::query("SELECT pg_notify('pm_notification', $1)")
        .bind("not json")
        .execute(&pool)
        .await
        .unwrap();
    let payload = json!({
        "tenant_id": tenant_x.to_string(),
        "project_id": project_x.to_string(),
        "kind": "run_completed",
    })
    .to_string();
    sqlx::query("SELECT pg_notify('pm_notification', $1)")
        .bind(&payload)
        .execute(&pool)
        .await
        .unwrap();

    let frame = wait_for(&mut stream, &project_x.to_string(), Duration::from_secs(5)).await;
    assert!(
        frame.contains("event: notification"),
        "missing event line: {frame}"
    );
    let data_line = frame
        .lines()
        .find(|line| line.starts_with("data: "))
        .expect("data line");
    let parsed: serde_json::Value =
        serde_json::from_str(data_line.trim_start_matches("data: ")).expect("json payload");
    assert_eq!(parsed["tenant_id"], json!(tenant_x.to_string()));
    assert_eq!(parsed["project_id"], json!(project_x.to_string()));
    assert_eq!(parsed["kind"], json!("run_completed"));
    assert!(
        parsed.get("title").is_none(),
        "signal must not carry content"
    );
    assert!(
        parsed.get("body").is_none(),
        "signal must not carry content"
    );
    assert!(
        !frame.contains(&project_y.to_string()),
        "cross-tenant signal must not be delivered: {frame}"
    );
}

#[test]
fn malformed_payload_is_dropped() {
    assert!(parse_notification("{\"tenant_id\":").is_none());
    assert!(parse_notification("not json").is_none());
    let parsed = parse_notification(
        r#"{"tenant_id":"11111111-1111-1111-1111-111111111111","project_id":"22222222-2222-2222-2222-222222222222","kind":"run_completed"}"#,
    )
    .unwrap();
    assert_eq!(parsed.kind, "run_completed");
}
