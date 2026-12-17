//! `pm-worker`: claims outbox events and dispatches them to registered
//! handlers.
//!
//! **统一 Handler 装配**（T-061 §6.2.1）：`pm-worker` 与 `ai-pm-worker` 共享
//! 同一张 outbox 表——任一实例抢到的事件都必须能被正确消费。零 Handler 空壳
//! 参与共享队列领取，会把另一 Worker **可正常处理**的事件经重试误判为死信
//! （**假死信**，非业务失败）。因此两个 Worker 都经同一个入口
//! `register_all_handlers` 装配，注册集合必须覆盖 `EventCatalog` 中
//! `has_handler = true` 的全集——由启动时的目录一致性校验保证。

use pm_infrastructure::outbox_handlers::register_all_handlers;
use pm_infrastructure::outbox_worker::OutboxWorker;
use tracing_subscriber::EnvFilter;

#[tokio::main]
async fn main() {
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")),
        )
        .init();

    let database_url = std::env::var("DATABASE_URL").expect("DATABASE_URL must be set");
    let pool = sqlx::postgres::PgPoolOptions::new()
        .max_connections(5)
        .connect(&database_url)
        .await
        .expect("database pool");

    let worker_id = format!("pm-worker-{}", uuid::Uuid::new_v4());
    let worker = register_all_handlers(OutboxWorker::new(pool.clone(), worker_id.clone()), &pool);
    // 目录一致性校验：不一致即 panic（fail fast），不带着假死信配置进入消费循环。
    worker.assert_catalog_consistent();

    // Document Processing job 循环（0016/TD-04）：表即队列，独立于 outbox
    // 消费。未配置 file-service（无 SERVICE_BOOTSTRAP_FILE）⇒ 跳过——诚实
    // 降级，不假消费。
    if let Some(docproc) = pm_infrastructure::docproc_worker::DocprocWorker::from_env(
        pool.clone(),
        pm_infrastructure::docproc_store::FileServiceStore::from_env("pm-worker")
            .map(|s| s as std::sync::Arc<dyn pm_application::docproc_service::ArtifactStore>),
    ) {
        tokio::spawn(async move {
            docproc.run().await;
        });
    } else {
        tracing::warn!("docproc worker disabled (no file-service config)");
    }
    tracing::info!(
        service = "pm-worker",
        %worker_id,
        handlers = ?worker.handled_event_types(),
        "started"
    );
    worker.run().await;
}
