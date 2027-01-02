//! pm-api binary: axum REST facade over the idempotent ingestion service.
//!
//! Reads `DATABASE_URL` for the Postgres pool and `PM_API_PORT` (default 8090)
//! for the bind port. Bearer auth follows `AI_PM_AUTH_MODE`: `jwks` (default,
//! fail-closed) verifies tokens against the lmms token-service JWKS at
//! `AI_PM_JWKS_URL`; `off` serves the legacy unauthenticated router (local
//! development only). Tracing keeps the standard env-filter setup.

use std::sync::Arc;
use std::time::Duration;

use tracing_subscriber::EnvFilter;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")),
        )
        .init();

    let database_url = std::env::var("DATABASE_URL")
        .expect("DATABASE_URL must be set, e.g. postgres://aipm:aipm@localhost:5433/aipm");
    let pool = sqlx::postgres::PgPoolOptions::new()
        .max_connections(10)
        .connect(&database_url)
        .await?;
    sqlx::migrate!("../../migrations").run(&pool).await?;

    let port: u16 = std::env::var("PM_API_PORT")
        .ok()
        .and_then(|p| p.parse().ok())
        .unwrap_or(8090);
    let listener = tokio::net::TcpListener::bind(("0.0.0.0", port)).await?;

    // Audit SSE: one dedicated LISTEN connection feeds the process-local
    // broadcast. Spawned for both auth modes; a PG blip only delays reconnects.
    let audit_feed = pm_api::audit_stream::AuditFeed::new();
    tokio::spawn(pm_api::audit_stream::run_listener(
        pool.clone(),
        audit_feed.clone(),
    ));

    // 通知刷新信号（DEV-TASK-188 WP-4）：同样一条专用 LISTEN 连接喂进程内
    // broadcast；信号由 outbox worker 的 NotificationBridge 在投递成功后发。
    let notification_feed = pm_api::notification_stream::NotificationFeed::new();
    tokio::spawn(pm_api::notification_stream::run_listener(
        pool.clone(),
        notification_feed.clone(),
    ));

    let mode = std::env::var("AI_PM_AUTH_MODE").unwrap_or_else(|_| "jwks".to_string());
    // DEV-TASK-038-SECURITY-04 / F-1 + R1 / R-04-04：off 模式是本地开发/测试
    // 信任域（dev-off Owner principal 免鉴权），启动守卫为严格允许列表——
    // AI_PM_ENV 必须显式为 dev/test；未设置、production、未知值一律拒绝启动，
    // 不依赖部署侧「应该正确设置环境变量」的约定。
    let deploy_env = std::env::var("AI_PM_ENV").unwrap_or_default();
    if let Err(msg) = pm_api::auth::ensure_off_mode_allowed(&mode, &deploy_env) {
        return Err(msg.into());
    }
    let app = if mode == "off" {
        tracing::warn!("AI_PM_AUTH_MODE=off — bearer auth disabled (local development only)");
        pm_api::routes::router_with_feeds(pool, audit_feed, notification_feed)
    } else {
        let jwks_url = std::env::var("AI_PM_JWKS_URL")
            .unwrap_or_else(|_| "http://127.0.0.1:8082/.well-known/jwks.json".to_string());
        // The JWKS endpoint is an intranet address: build the fetch client with
        // `.no_proxy()` so the Windows system proxy (stale v2rayN ProxyServer
        // registry value) can never hijack the token-service call.
        let jwks_http = reqwest::Client::builder().no_proxy().build()?;
        let jwks = Arc::new(digua_common_jwt::JWKSCache::new(
            digua_common_jwt::JwksConfig {
                url: jwks_url,
                ..Default::default()
            },
            jwks_http,
        ));
        // Fail-closed startup: wait briefly for the first JWKS fetch before
        // serving. If the fetch never lands, the cache has no keys and every
        // request 401s — never a silent pass-through.
        Arc::clone(&jwks)
            .init_with_refresh_loop(Duration::from_secs(30))
            .await;
        tracing::info!(mode = "jwks", "pm-api bearer auth enabled");
        pm_api::routes::router_with_auth_and_feeds(pool, jwks, audit_feed, notification_feed)
    };
    tracing::info!(port, "pm-api listening");

    // 首管理员初始化探测（空库强制注册）：启动完成后第一时间检查（短超时
    // 不阻塞 serve）；检查失败（网关未起等）转后台每 15s 重试直到落定。
    pm_api::setup::run_startup_check(mode == "off").await;

    // Consul 自注册（与 lmms 8 服务同一模型，同一个 digua_common_consul crate）：
    // SERVICE_NAME 未设（裸机 dev）⇒ no-op。compose 契约见
    // infrastructure/docker-compose-services.yml pm-api 的 environment。
    let consul_guard = digua_common_consul::consul_guard();
    tokio::spawn(async move {
        digua_common_consul::wait_for_shutdown_signal().await;
        tracing::info!("received shutdown signal, deregistering from consul");
        consul_guard.deregister().await;
        std::process::exit(0);
    });

    axum::serve(listener, app).await?;
    Ok(())
}
