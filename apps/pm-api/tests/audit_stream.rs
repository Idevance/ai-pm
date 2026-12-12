//! Audit SSE contract: auth surface, `text/event-stream` framing and the
//! `pm_audit` trigger payload. Split into two stable halves — the transport is
//! driven by `AuditFeed::publish` (no PG timing), while the trigger is proven
//! with a direct `LISTEN` in the test process.

use std::sync::Arc;
use std::time::Duration;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use digua_common_jwt::{sign_token, JWKSCache};
use pm_api::audit_stream::{parse_notification, run_listener, AuditFeed, AuditLog};
use pm_api::auth::AuthConfig;
use pm_api::routes::router_with_auth_config_and_feed;
use pm_application::bootstrap::{bootstrap_project, BootstrapRequest};
use pm_domain::SYSTEM_TENANT;
use serde_json::json;
use sqlx::postgres::PgListener;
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

/// Boots the real router on an ephemeral port with its PG listener running.
async fn spawn_server(pool: &PgPool) -> (String, AuditFeed) {
    let feed = AuditFeed::new();
    tokio::spawn(run_listener(pool.clone(), feed.clone()));
    // 显式注入入口：生产入口 `router_with_auth_and_feed` 现从环境装配
    // viz/artifact 通道，测试保持环境隔离（见 routes.rs 生产入口注释）。
    let app = router_with_auth_config_and_feed(
        pool.clone(),
        test_jwks(),
        AuthConfig::default(),
        feed.clone(),
    );
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    let listener_ready = format!("{addr}");
    // Give the spawned LISTEN loop a beat so tests never race its handshake.
    tokio::time::sleep(Duration::from_millis(300)).await;
    (listener_ready, feed)
}

async fn open_stream(addr: &str, query: &str) -> TcpStream {
    let mut stream = TcpStream::connect(addr).await.expect("connect");
    let request = format!(
        "GET /v1/pm/events/stream{query} HTTP/1.1\r\nHost: {addr}\r\nAccept: text/event-stream\r\nConnection: keep-alive\r\n\r\n"
    );
    stream.write_all(request.as_bytes()).await.unwrap();
    stream
}

#[sqlx::test(migrations = "../../migrations")]
async fn stream_without_token_is_unauthorized(pool: PgPool) {
    let app = router_with_auth_config_and_feed(
        pool,
        test_jwks(),
        AuthConfig::default(),
        AuditFeed::new(),
    );
    let response = app
        .oneshot(
            Request::builder()
                .uri("/v1/pm/events/stream")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
}

#[sqlx::test(migrations = "../../migrations")]
async fn forged_query_token_is_unauthorized(pool: PgPool) {
    let app = router_with_auth_config_and_feed(
        pool,
        test_jwks(),
        AuthConfig::default(),
        AuditFeed::new(),
    );
    let response = app
        .oneshot(
            Request::builder()
                .uri("/v1/pm/events/stream?access_token=not-a-jwt")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
}

/// F1 测试夹具：一个完整隔离世界 —— 租户(`lmms`/`{tid}`) + 人类主体 +
/// identity 映射 + Team + 成员行（可选）+ 该 Team 拥有的项目。
struct World {
    tenant_id: Uuid,
    principal_id: Uuid,
    team_id: Uuid,
    project_id: Uuid,
    tid: u64,
    subject: &'static str,
}

/// 造一个隔离租户（external_key = tid，与 JWT tid claim 配对）。
async fn seed_tenant(pool: &PgPool, tid: u64) -> Uuid {
    sqlx::query_scalar(
        "INSERT INTO core.tenant (provider, external_key, display_name) \
         VALUES ('lmms', $1, 'audit world') RETURNING id",
    )
    .bind(tid.to_string())
    .fetch_one(pool)
    .await
    .unwrap()
}

/// F1 测试夹具：租户内完整世界 —— 人类主体 + identity 映射 + Team +
/// 成员行（可选）+ 该 Team 拥有的项目。
async fn seed_world(
    pool: &PgPool,
    tenant_id: Uuid,
    tid: u64,
    subject: &'static str,
    team_member: bool,
) -> World {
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
    let team_id: Uuid =
        sqlx::query_scalar("INSERT INTO core.team (tenant_id, name) VALUES ($1, $2) RETURNING id")
            .bind(tenant_id)
            .bind(format!("team-{tid}-{subject}"))
            .fetch_one(pool)
            .await
            .unwrap();
    if team_member {
        sqlx::query(
            "INSERT INTO core.team_member (team_id, principal_id, tenant_id, role) \
             VALUES ($1, $2, $3, 'member')",
        )
        .bind(team_id)
        .bind(principal_id)
        .bind(tenant_id)
        .execute(pool)
        .await
        .unwrap();
    }
    let customer_id: Uuid = sqlx::query_scalar(
        "INSERT INTO core.customer (tenant_id, name, status) VALUES ($1, $2, 'active') RETURNING id",
    )
    .bind(tenant_id)
    .bind(format!("cust-{tid}-{subject}"))
    .fetch_one(pool)
    .await
    .unwrap();
    let project_id: Uuid = sqlx::query_scalar(
        "INSERT INTO core.project (tenant_id, customer_id, code, name, status, team_id) \
         VALUES ($1, $2, $3, $3, 'planning', $4) RETURNING id",
    )
    .bind(tenant_id)
    .bind(customer_id)
    .bind(format!("AUD-{tid}-{subject}"))
    .bind(team_id)
    .fetch_one(pool)
    .await
    .unwrap();
    World {
        tenant_id,
        principal_id,
        team_id,
        project_id,
        tid,
        subject,
    }
}

#[derive(Clone, Copy)]
enum AuthKind {
    /// `purpose=user_login`：可信交互人类会话（TrustedHuman 口径）。
    Interactive,
    /// `purpose=api_key`：机器凭据通道（ExplicitGrant 口径）。
    ApiKey,
}

fn token_for(world: &World, kind: AuthKind) -> String {
    let mut claims = json!({ "sub": world.subject, "tid": world.tid });
    match kind {
        AuthKind::Interactive => {
            claims["purpose"] = json!("user_login");
        }
        AuthKind::ApiKey => {
            claims["purpose"] = json!("api_key");
            claims["client_id"] = json!("key-1");
        }
    }
    sign(claims, Duration::from_secs(300))
}

fn audit_event(project_id: Uuid, marker: &str) -> AuditLog {
    AuditLog {
        id: marker.to_string(),
        project_id: project_id.to_string(),
        actor_id: Uuid::new_v4().to_string(),
        action: "task.create".into(),
        target_type: "task".into(),
        target_id: None,
        created_at: "2026-12-09T03:00:00.000000Z".into(),
    }
}

/// 负向断言：等待窗口内不出现含 needle 的 `event: audit` 帧（keepalive 是
/// 注释帧，不含该 needle；超时 = 未收到 = 符合预期）。
async fn expect_no_audit_frame(stream: &mut TcpStream, needle: &str, wait: Duration) {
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
        "out-of-scope event must not be delivered, got: {seen}"
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn query_token_streams_published_audit_events(pool: PgPool) {
    // F1 改造：订阅者 = own Team 的交互人类成员，事件项目 = 其 Team 拥有的项目。
    // 未知项目事件先行发布——fail-closed 丢弃且不断流（同连接后续可见帧仍送达）。
    let tenant = seed_tenant(&pool, 1).await;
    let world = seed_world(&pool, tenant, 1, "usr-1", true).await;
    let (addr, feed) = spawn_server(&pool).await;
    let mut stream = open_stream(
        &addr,
        &format!("?access_token={}", token_for(&world, AuthKind::Interactive)),
    )
    .await;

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

    let unknown = Uuid::new_v4();
    feed.publish(audit_event(unknown, "out-of-scope-1"));
    feed.publish(audit_event(world.project_id, "in-scope-1"));

    let frame = wait_for(&mut stream, "in-scope-1", Duration::from_secs(5)).await;
    assert!(
        frame.contains("event: audit"),
        "missing event line: {frame}"
    );
    let data_line = frame
        .lines()
        .find(|line| line.starts_with("data: "))
        .expect("data line");
    let payload: serde_json::Value =
        serde_json::from_str(data_line.trim_start_matches("data: ")).expect("json payload");
    assert_eq!(payload["action"], json!("task.create"));
    assert_eq!(payload["project_id"], json!(world.project_id.to_string()));
    assert!(
        !frame.contains(&unknown.to_string()),
        "unknown-project event must be dropped: {frame}"
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn cross_tenant_event_is_never_delivered(pool: PgPool) {
    // 双租户隔离：订阅者（租户 X 人类成员）只收到 X 内 own-Team 项目事件；
    // 租户 Y 项目事件永不出帧（同一连接上后续 X 事件仍送达 → 过滤不断流）。
    let tenant_x = seed_tenant(&pool, 1).await;
    let own = seed_world(&pool, tenant_x, 1, "usr-x", true).await;
    let tenant_y = seed_tenant(&pool, 2).await;
    let other = seed_world(&pool, tenant_y, 2, "usr-y", true).await;
    let (addr, feed) = spawn_server(&pool).await;
    let mut stream = open_stream(
        &addr,
        &format!("?access_token={}", token_for(&own, AuthKind::Interactive)),
    )
    .await;
    wait_for(&mut stream, "\r\n\r\n", Duration::from_secs(5)).await;

    feed.publish(audit_event(other.project_id, "cross-tenant-1"));
    expect_no_audit_frame(&mut stream, "cross-tenant-1", Duration::from_millis(800)).await;

    feed.publish(audit_event(own.project_id, "own-tenant-1"));
    let frame = wait_for(&mut stream, "own-tenant-1", Duration::from_secs(5)).await;
    assert!(
        frame.contains("event: audit") && !frame.contains("cross-tenant-1"),
        "own event must be delivered without the cross-tenant one: {frame}"
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn same_tenant_other_team_event_is_not_delivered(pool: PgPool) {
    // 同租户双 Team：订阅者是 Team A 成员；Team B（同租户）项目事件被服务端
    // 过滤——owning Team 可见性，而非仅 Tenant 配对。
    let shared_tenant = seed_tenant(&pool, 10).await;
    let own = seed_world(&pool, shared_tenant, 10, "team-a-user", true).await;
    let other_team = seed_world(&pool, shared_tenant, 10, "team-b-user", true).await;
    assert_eq!(own.tenant_id, other_team.tenant_id, "same tenant");
    assert_ne!(own.team_id, other_team.team_id, "different teams");

    let (addr, feed) = spawn_server(&pool).await;
    let mut stream = open_stream(
        &addr,
        &format!("?access_token={}", token_for(&own, AuthKind::Interactive)),
    )
    .await;
    wait_for(&mut stream, "\r\n\r\n", Duration::from_secs(5)).await;

    feed.publish(audit_event(other_team.project_id, "other-team-1"));
    expect_no_audit_frame(&mut stream, "other-team-1", Duration::from_millis(800)).await;

    feed.publish(audit_event(own.project_id, "own-team-1"));
    let frame = wait_for(&mut stream, "own-team-1", Duration::from_secs(5)).await;
    assert!(
        frame.contains("event: audit") && !frame.contains("other-team-1"),
        "own-team event must be delivered without the other-team one: {frame}"
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn machine_channel_without_explicit_grant_gets_no_events(pool: PgPool) {
    // API Key（机器凭据通道）不继承 Team-wide 可见性：无显式 project_member 行
    // → 事件被丢弃；补上显式授权行后 → 遵循既有策略开始送达（逐事件判定，
    // 无订阅期缓存）。
    let tenant = seed_tenant(&pool, 3).await;
    let world = seed_world(&pool, tenant, 3, "usr-key", false).await;
    let (addr, feed) = spawn_server(&pool).await;
    let mut stream = open_stream(
        &addr,
        &format!("?access_token={}", token_for(&world, AuthKind::ApiKey)),
    )
    .await;
    wait_for(&mut stream, "\r\n\r\n", Duration::from_secs(5)).await;

    feed.publish(audit_event(world.project_id, "no-grant-1"));
    expect_no_audit_frame(&mut stream, "no-grant-1", Duration::from_millis(800)).await;

    sqlx::query(
        "INSERT INTO core.project_member (project_id, principal_id, tenant_id, role) \
         VALUES ($1, $2, $3, 'member')",
    )
    .bind(world.project_id)
    .bind(world.principal_id)
    .bind(world.tenant_id)
    .execute(&pool)
    .await
    .unwrap();

    feed.publish(audit_event(world.project_id, "with-grant-1"));
    let frame = wait_for(&mut stream, "with-grant-1", Duration::from_secs(5)).await;
    assert!(
        frame.contains("event: audit") && !frame.contains("no-grant-1"),
        "explicitly granted machine channel follows existing policy: {frame}"
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn audit_insert_fires_pm_audit_notification(pool: PgPool) {
    let boot = bootstrap_project(
        &pool,
        BootstrapRequest {
            project_code: "SSE-1".to_string(),
            project_name: "sse project".to_string(),
            tenant_id: SYSTEM_TENANT,
            team_id: pm_domain::FIXTURE_TEAM,
        },
    )
    .await
    .unwrap();

    let mut listener = PgListener::connect_with(&pool).await.unwrap();
    listener.listen("pm_audit").await.unwrap();

    let target = uuid::Uuid::new_v4();
    sqlx::query(
        "INSERT INTO governance.audit_log (project_id, actor_id, action, target_type, target_id, tenant_id) \
         VALUES ($1, $2, 'task.create', 'task', $3, \
                 (SELECT tenant_id FROM core.project WHERE id = $1))",
    )
    .bind(boot.project_id)
    .bind(boot.human_id)
    .bind(target)
    .execute(&pool)
    .await
    .unwrap();

    let notification = tokio::time::timeout(Duration::from_secs(5), listener.recv())
        .await
        .expect("timed out waiting for pm_audit")
        .unwrap();
    assert_eq!(notification.channel(), "pm_audit");

    let log = parse_notification(notification.payload()).expect("payload must parse");
    assert_eq!(log.action, "task.create");
    assert_eq!(log.target_type, "task");
    assert_eq!(log.target_id.as_deref(), Some(target.to_string().as_str()));
    assert_eq!(log.project_id, boot.project_id.to_string());
    assert_eq!(log.actor_id, boot.human_id.to_string());
    assert!(
        log.created_at.ends_with('Z'),
        "created_at must be UTC ISO8601"
    );
}
