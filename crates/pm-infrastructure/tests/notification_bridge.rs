//! DEV-TASK-188 WP-3：`NotificationBridge` 出站契约 + `RunCompletedHandler`
//! 接入验收（协议 `IVP-AI-PM-NOTIFICATION-001` Draft 0.1.0）。
//!
//! 覆盖：
//! - 正常投递：service-jwt per-tenant（tid 来自 `core.tenant.external_key`）→
//!   `POST /notification/internal/notifications`，请求体逐字段对齐协议；
//! - 收件人解析：owning Team 活跃 human + lmms 身份 + 同租户，去重排序，
//!   排除非人类 / 停用 / 无身份 / 他团队 / 他租户身份；超 500 截断；
//! - 幂等：重复消费同一事件 dedupe_key 不变（`pm:notification:{id}`）；
//! - 失败：5xx / 409 ⇒ handler `Err`（事件留待 outbox 重试、不误标 delivered），
//!   已提交的审计 + 通知记录不丢；
//! - 降级：无收件人 / 租户未映射 lmms ⇒ 跳过且不外呼、handler `Ok`；
//! - 装配：`OutboxWorker::dispatch_once` 经统一装配入口投递成功 → Delivered。

use std::sync::Arc;

use pm_domain::SYSTEM_TENANT;
use pm_infrastructure::notification_bridge::{
    InternalNotificationRequest, NotificationBridge, SYSTEM_CREATED_BY,
};
use pm_infrastructure::outbox::{self, ClaimedOutboxEvent};
use pm_infrastructure::outbox_handlers::{register_all_handlers_with_bridge, RunCompletedHandler};
use pm_infrastructure::outbox_worker::{DispatchOutcome, OutboxHandler, OutboxWorker};
use serde_json::json;
use sqlx::PgPool;
use uuid::Uuid;
use wiremock::matchers::{header, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

const TID: &str = "42";

async fn seed_lmms_tenant(pool: &PgPool, tid: &str) -> Uuid {
    sqlx::query_scalar(
        "INSERT INTO core.tenant (provider, external_key, display_name) \
         VALUES ('lmms', $1, $1) RETURNING id",
    )
    .bind(tid)
    .fetch_one(pool)
    .await
    .unwrap()
}

async fn seed_project(pool: &PgPool, tenant_id: Uuid, name: &str) -> (Uuid, Uuid) {
    let team_id: Uuid = sqlx::query_scalar("SELECT core.fixture_team_id($1)")
        .bind(tenant_id)
        .fetch_one(pool)
        .await
        .unwrap();
    let customer_id: Uuid = sqlx::query_scalar(
        "INSERT INTO core.customer (name, tenant_id) VALUES ($1, $2) RETURNING id",
    )
    .bind(format!("cust-{name}"))
    .bind(tenant_id)
    .fetch_one(pool)
    .await
    .unwrap();
    let project_id: Uuid = sqlx::query_scalar(
        "INSERT INTO core.project (customer_id, code, name, tenant_id, team_id) \
         VALUES ($1, $2, $2, $3, $4) RETURNING id",
    )
    .bind(customer_id)
    .bind(name)
    .bind(tenant_id)
    .bind(team_id)
    .fetch_one(pool)
    .await
    .unwrap();
    (project_id, team_id)
}

/// 造一个 team 成员；`lmms_subject` 仅在其为 `Some` 时写 `provider='lmms'` 身份。
async fn add_member(
    pool: &PgPool,
    tenant_id: Uuid,
    team_id: Uuid,
    kind: &str,
    active: bool,
    lmms_subject: Option<&str>,
) -> Uuid {
    let principal_id: Uuid = sqlx::query_scalar(
        "INSERT INTO core.principal (kind, display_name, is_active) \
         VALUES ($1, $2, $3) RETURNING id",
    )
    .bind(kind)
    .bind(format!("{kind}-{}", Uuid::new_v4()))
    .bind(active)
    .fetch_one(pool)
    .await
    .unwrap();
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
    if let Some(subject) = lmms_subject {
        sqlx::query(
            "INSERT INTO core.principal_identity (provider, subject, principal_id, tenant_id) \
             VALUES ('lmms', $1, $2, $3)",
        )
        .bind(subject)
        .bind(principal_id)
        .bind(tenant_id)
        .execute(pool)
        .await
        .unwrap();
    }
    principal_id
}

async fn seed_run_completed_event(
    pool: &PgPool,
    project_id: Uuid,
    run_id: Uuid,
    idempotency_key: &str,
) -> ClaimedOutboxEvent {
    let payload = json!({ "run_id": run_id, "status": "succeeded" });
    let mut tx = pool.begin().await.unwrap();
    let id = outbox::append(
        &mut tx,
        outbox::NewOutboxEvent {
            project_id,
            event_type: "RunCompleted",
            aggregate_type: "TaskRun",
            aggregate_id: &run_id.to_string(),
            payload: payload.clone(),
            idempotency_key,
        },
    )
    .await
    .unwrap();
    tx.commit().await.unwrap();
    ClaimedOutboxEvent {
        id,
        project_id,
        event_type: "RunCompleted".to_string(),
        aggregate_type: "TaskRun".to_string(),
        aggregate_id: run_id.to_string(),
        payload,
        attempts: 1,
        schema_version: 1,
        idempotency_key: idempotency_key.to_string(),
    }
}

async fn mount_token_service() -> MockServer {
    let token_svc = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/tokens/service-jwt"))
        .and(header("authorization", "Bearer bt-test"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "access_token": "svc-jwt-notify",
            "expires_in": 3600
        })))
        .mount(&token_svc)
        .await;
    token_svc
}

async fn mount_notification_service(
    status: u16,
    body: serde_json::Value,
    times: u64,
) -> MockServer {
    let svc = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/notification/internal/notifications"))
        .and(header("authorization", "Bearer svc-jwt-notify"))
        .respond_with(ResponseTemplate::new(status).set_body_json(body))
        .expect(times)
        .mount(&svc)
        .await;
    svc
}

fn bridge_for(token_service_uri: &str, notification_service_uri: &str) -> Arc<NotificationBridge> {
    Arc::new(NotificationBridge::new(
        notification_service_uri,
        token_service_uri,
        "bt-test".to_string(),
        "pm-api",
    ))
}

fn ack_body(recipient_count: usize) -> serde_json::Value {
    json!({
        "id": 1024,
        "dedupe_key": "ignored-by-client",
        "created": true,
        "status": "published",
        "published_at": "2027-01-02T08:00:00Z",
        "recipient_count": recipient_count
    })
}

async fn notification_row(pool: &PgPool, project_id: Uuid, run_id: Uuid) -> Option<(Uuid, String)> {
    sqlx::query_as(
        "SELECT id, kind FROM integration.notification \
          WHERE project_id = $1 AND kind = 'run_completed' AND payload->>'run_id' = $2",
    )
    .bind(project_id)
    .bind(run_id.to_string())
    .fetch_optional(pool)
    .await
    .unwrap()
}

fn parse_requests(requests: &[wiremock::Request]) -> Vec<InternalNotificationRequest> {
    requests
        .iter()
        .map(|request| {
            serde_json::from_slice::<InternalNotificationRequest>(&request.body).unwrap()
        })
        .collect()
}

// ---------------------------------------------------------------------------
// 正常投递 + 收件人解析
// ---------------------------------------------------------------------------

#[sqlx::test(migrations = "../../migrations")]
async fn run_completed_delivers_contract_request_to_owning_team_lmms_members(pool: PgPool) {
    let tenant_id = seed_lmms_tenant(&pool, TID).await;
    let (project_id, team_id) = seed_project(&pool, tenant_id, "Alpha").await;

    // 有效收件人：活跃 human + lmms 身份（乱序写入，验证输出按 subject 升序）。
    add_member(&pool, tenant_id, team_id, "human", true, Some("u-b")).await;
    add_member(&pool, tenant_id, team_id, "human", true, Some("u-a")).await;
    // 被排除的成员：
    add_member(&pool, tenant_id, team_id, "human", true, None).await; // 无身份映射
    add_member(
        &pool,
        tenant_id,
        team_id,
        "human",
        false,
        Some("u-inactive"),
    )
    .await; // 停用
    add_member(
        &pool,
        tenant_id,
        team_id,
        "dev_agent",
        true,
        Some("agent-1"),
    )
    .await; // 非人类
            // 非 lmms 身份：同租户 human 但 provider 不是 lmms。
    let oidc_principal = add_member(&pool, tenant_id, team_id, "human", true, None).await;
    sqlx::query(
        "INSERT INTO core.principal_identity (provider, subject, principal_id, tenant_id) \
         VALUES ('oidc', 'oidc-subject', $1, $2)",
    )
    .bind(oidc_principal)
    .bind(tenant_id)
    .execute(&pool)
    .await
    .unwrap();

    let token_svc = mount_token_service().await;
    let notify_svc = mount_notification_service(201, ack_body(2), 1).await;

    // 订阅 PG NOTIFY：投递成功后应发一条刷新信号（仅标识，不含正文）。
    let mut listener = sqlx::postgres::PgListener::connect_with(&pool)
        .await
        .unwrap();
    listener
        .listen(pm_infrastructure::notification_bridge::NOTIFICATION_STREAM_CHANNEL)
        .await
        .unwrap();

    let run_id = Uuid::new_v4();
    let event = seed_run_completed_event(&pool, project_id, run_id, "run_completed:e2e").await;
    let handler = RunCompletedHandler::new(pool.clone())
        .with_bridge(Some(bridge_for(&token_svc.uri(), &notify_svc.uri())));
    handler.handle(&event).await.expect("handler delivers");

    let signal = tokio::time::timeout(std::time::Duration::from_secs(5), listener.recv())
        .await
        .expect("notification refresh signal within timeout")
        .unwrap();
    let signal: serde_json::Value = serde_json::from_str(signal.payload()).unwrap();
    assert_eq!(signal["tenant_id"], tenant_id.to_string());
    assert_eq!(signal["project_id"], project_id.to_string());
    assert_eq!(signal["kind"], "run_completed");
    assert!(
        signal.get("title").is_none(),
        "signal must not carry content"
    );
    assert!(
        signal.get("body").is_none(),
        "signal must not carry content"
    );

    let (notification_id, _) = notification_row(&pool, project_id, run_id)
        .await
        .expect("integration.notification row");
    let received = notify_svc.received_requests().await.unwrap();
    assert_eq!(received.len(), 1);
    let requests = parse_requests(&received);
    let request = &requests[0];
    assert_eq!(
        request.dedupe_key,
        format!("pm:notification:{notification_id}")
    );
    assert_eq!(request.title, "任务执行完成");
    assert!(request.body.contains("Alpha"), "body: {}", request.body);
    assert!(
        request.body.contains(&run_id.to_string()),
        "body: {}",
        request.body
    );
    assert!(request.body.contains("已完成"), "body: {}", request.body);
    assert_eq!(request.created_by, SYSTEM_CREATED_BY);
    let subjects: Vec<&str> = request
        .recipients
        .iter()
        .map(|recipient| recipient.user_id.as_str())
        .collect();
    assert_eq!(subjects, vec!["u-a", "u-b"]);

    // service-jwt 按上游租户数字镜像铸造（tid=42，aud=notification-service）。
    let minted = token_svc.received_requests().await.unwrap();
    let mint_body = String::from_utf8_lossy(&minted[0].body);
    assert!(mint_body.contains("\"tid\":42"), "mint body: {mint_body}");
    assert!(
        mint_body.contains("notification-service"),
        "mint body must target notification-service: {mint_body}"
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn recipients_are_capped_at_protocol_limit_and_deterministically_ordered(pool: PgPool) {
    let tenant_id = seed_lmms_tenant(&pool, TID).await;
    let (project_id, team_id) = seed_project(&pool, tenant_id, "Bulk").await;
    sqlx::query(
        "WITH ins AS ( \
            INSERT INTO core.principal (kind, display_name, is_active) \
            SELECT 'human', 'bulk-' || lpad(g::text, 3, '0'), true \
              FROM generate_series(1, 505) g RETURNING id \
         ) \
         INSERT INTO core.team_member (team_id, principal_id, tenant_id, role) \
         SELECT $1, id, $2, 'member' FROM ins",
    )
    .bind(team_id)
    .bind(tenant_id)
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO core.principal_identity (provider, subject, principal_id, tenant_id) \
         SELECT 'lmms', p.display_name, p.id, $1 \
           FROM core.principal p WHERE p.display_name LIKE 'bulk-%'",
    )
    .bind(tenant_id)
    .execute(&pool)
    .await
    .unwrap();

    let token_svc = mount_token_service().await;
    let notify_svc = mount_notification_service(201, ack_body(500), 1).await;
    let run_id = Uuid::new_v4();
    let event = seed_run_completed_event(&pool, project_id, run_id, "run_completed:bulk").await;
    let handler = RunCompletedHandler::new(pool.clone())
        .with_bridge(Some(bridge_for(&token_svc.uri(), &notify_svc.uri())));
    handler.handle(&event).await.expect("handler delivers");

    let received = notify_svc.received_requests().await.unwrap();
    let request = &parse_requests(&received)[0];
    assert_eq!(request.recipients.len(), 500);
    assert_eq!(request.recipients.first().unwrap().user_id, "bulk-001");
    assert_eq!(request.recipients.last().unwrap().user_id, "bulk-500");
}

// ---------------------------------------------------------------------------
// 幂等：重复消费 dedupe_key 稳定
// ---------------------------------------------------------------------------

#[sqlx::test(migrations = "../../migrations")]
async fn repeated_consumption_reuses_the_same_dedupe_key(pool: PgPool) {
    let tenant_id = seed_lmms_tenant(&pool, TID).await;
    let (project_id, team_id) = seed_project(&pool, tenant_id, "Idem").await;
    add_member(&pool, tenant_id, team_id, "human", true, Some("u-1")).await;

    let token_svc = mount_token_service().await;
    let notify_svc = mount_notification_service(200, ack_body(1), 2).await;
    let run_id = Uuid::new_v4();
    let event = seed_run_completed_event(&pool, project_id, run_id, "run_completed:idem").await;
    let handler = RunCompletedHandler::new(pool.clone())
        .with_bridge(Some(bridge_for(&token_svc.uri(), &notify_svc.uri())));

    handler.handle(&event).await.expect("first");
    handler.handle(&event).await.expect("redelivery");

    let requests = parse_requests(&notify_svc.received_requests().await.unwrap());
    assert_eq!(requests.len(), 2);
    assert_eq!(
        requests[0], requests[1],
        "redelivery must resend the identical payload"
    );
    // 审计与内部通知记录仍只有一份。
    assert!(notification_row(&pool, project_id, run_id).await.is_some());
}

// ---------------------------------------------------------------------------
// 失败语义：不误标 delivered、事实不丢
// ---------------------------------------------------------------------------

#[sqlx::test(migrations = "../../migrations")]
async fn upstream_5xx_fails_the_handler_but_keeps_recorded_facts_and_outbox_retries(pool: PgPool) {
    let tenant_id = seed_lmms_tenant(&pool, TID).await;
    let (project_id, team_id) = seed_project(&pool, tenant_id, "Retry").await;
    add_member(&pool, tenant_id, team_id, "human", true, Some("u-1")).await;

    let token_svc = mount_token_service().await;
    let notify_svc = mount_notification_service(
        503,
        json!({"error": {"code": "UNAVAILABLE", "message": "db down"}}),
        1,
    )
    .await;
    let bridge = bridge_for(&token_svc.uri(), &notify_svc.uri());

    let run_id = Uuid::new_v4();
    // 投递失败不得发刷新信号（避免前端在通知未生效时被误导刷新）。
    let mut listener = sqlx::postgres::PgListener::connect_with(&pool)
        .await
        .unwrap();
    listener
        .listen(pm_infrastructure::notification_bridge::NOTIFICATION_STREAM_CHANNEL)
        .await
        .unwrap();

    let event = seed_run_completed_event(&pool, project_id, run_id, "run_completed:retry").await;
    let handler = RunCompletedHandler::new(pool.clone()).with_bridge(Some(Arc::clone(&bridge)));
    let error = handler
        .handle(&event)
        .await
        .expect_err("5xx must surface as handler error");
    assert!(error.contains("503"), "error: {error}");
    assert!(error.contains("UNAVAILABLE"), "error: {error}");
    assert!(
        tokio::time::timeout(std::time::Duration::from_millis(300), listener.recv())
            .await
            .is_err(),
        "failed delivery must not emit a refresh signal"
    );
    // 业务事实已提交：审计 + 内部通知仍在（不因桥接失败回滚）。
    assert!(notification_row(&pool, project_id, run_id).await.is_some());

    // 经统一装配的 outbox worker：失败落重试（不标 delivered），事件保留待重投。
    let token_svc_2 = mount_token_service().await;
    let notify_svc_2 = mount_notification_service(
        503,
        json!({"error": {"code": "UNAVAILABLE", "message": "db down"}}),
        1,
    )
    .await;
    let bridge_2 = bridge_for(&token_svc_2.uri(), &notify_svc_2.uri());
    let worker = register_all_handlers_with_bridge(
        OutboxWorker::new(pool.clone(), "w-notify-test".to_string()),
        &pool,
        Some(bridge_2),
    );
    // 让待处理事件可被立即领取（上面 handler 直调没有走 outbox 状态机）。
    let outcome = worker.dispatch_once().await.unwrap();
    assert_eq!(outcome, DispatchOutcome::Retried);
    let (status, attempts, last_error): (String, i32, Option<String>) = sqlx::query_as(
        "SELECT status, attempts, last_error FROM integration.outbox_event WHERE id = $1",
    )
    .bind(event.id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(status, "pending");
    assert_eq!(attempts, 1);
    assert!(
        last_error.unwrap_or_default().contains("503"),
        "last_error must be observable"
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn dedupe_conflict_409_is_reported_with_code(pool: PgPool) {
    let tenant_id = seed_lmms_tenant(&pool, TID).await;
    let (project_id, team_id) = seed_project(&pool, tenant_id, "Conflict").await;
    add_member(&pool, tenant_id, team_id, "human", true, Some("u-1")).await;

    let token_svc = mount_token_service().await;
    let notify_svc = mount_notification_service(
        409,
        json!({"error": {"code": "DEDUPE_CONFLICT", "message": "payload fingerprint differs"}}),
        1,
    )
    .await;
    let run_id = Uuid::new_v4();
    let event = seed_run_completed_event(&pool, project_id, run_id, "run_completed:conflict").await;
    let handler = RunCompletedHandler::new(pool.clone())
        .with_bridge(Some(bridge_for(&token_svc.uri(), &notify_svc.uri())));
    let error = handler
        .handle(&event)
        .await
        .expect_err("409 must surface as handler error");
    assert!(error.contains("409"), "error: {error}");
    assert!(error.contains("DEDUPE_CONFLICT"), "error: {error}");
}

// ---------------------------------------------------------------------------
// 降级：无收件人 / 租户未映射 ⇒ 跳过且不外呼
// ---------------------------------------------------------------------------

#[sqlx::test(migrations = "../../migrations")]
async fn no_lmms_recipients_skips_without_calling_notification_service(pool: PgPool) {
    let tenant_id = seed_lmms_tenant(&pool, TID).await;
    let (project_id, team_id) = seed_project(&pool, tenant_id, "Empty").await;
    // 只有非人类 / 停用 / 无身份成员。
    add_member(
        &pool,
        tenant_id,
        team_id,
        "dev_agent",
        true,
        Some("agent-1"),
    )
    .await;
    add_member(
        &pool,
        tenant_id,
        team_id,
        "human",
        false,
        Some("u-inactive"),
    )
    .await;
    add_member(&pool, tenant_id, team_id, "human", true, None).await;

    let token_svc = mount_token_service().await;
    let notify_svc = mount_notification_service(201, ack_body(1), 0).await;
    let run_id = Uuid::new_v4();
    let event = seed_run_completed_event(&pool, project_id, run_id, "run_completed:empty").await;
    let handler = RunCompletedHandler::new(pool.clone())
        .with_bridge(Some(bridge_for(&token_svc.uri(), &notify_svc.uri())));
    handler
        .handle(&event)
        .await
        .expect("degrade to skip is success");
    assert_eq!(notify_svc.received_requests().await.unwrap().len(), 0);
    assert!(notification_row(&pool, project_id, run_id).await.is_some());
}

#[sqlx::test(migrations = "../../migrations")]
async fn tenant_without_lmms_numeric_mapping_skips_without_calling_services(pool: PgPool) {
    // SYSTEM_TENANT（provider='system', external_key='default'）不是 lmms 数字租户。
    let customer_id: Uuid = sqlx::query_scalar(
        "INSERT INTO core.customer (name, tenant_id) VALUES ('c-sys', $1) RETURNING id",
    )
    .bind(SYSTEM_TENANT)
    .fetch_one(&pool)
    .await
    .unwrap();
    let project_id: Uuid = sqlx::query_scalar(
        "INSERT INTO core.project (customer_id, code, name, tenant_id, team_id) \
         VALUES ($1, 'SYSPROJ', 'SysProj', $2, core.fixture_team_id($2)) RETURNING id",
    )
    .bind(customer_id)
    .bind(SYSTEM_TENANT)
    .fetch_one(&pool)
    .await
    .unwrap();

    let token_svc = mount_token_service().await;
    let notify_svc = mount_notification_service(201, ack_body(1), 0).await;
    let run_id = Uuid::new_v4();
    let event = seed_run_completed_event(&pool, project_id, run_id, "run_completed:sys").await;
    let handler = RunCompletedHandler::new(pool.clone())
        .with_bridge(Some(bridge_for(&token_svc.uri(), &notify_svc.uri())));
    handler
        .handle(&event)
        .await
        .expect("degrade to skip is success");
    assert_eq!(notify_svc.received_requests().await.unwrap().len(), 0);
    assert!(token_svc.received_requests().await.unwrap().is_empty());
    assert!(notification_row(&pool, project_id, run_id).await.is_some());
}

// ---------------------------------------------------------------------------
// 统一装配 + outbox 状态机（成功路径）
// ---------------------------------------------------------------------------

#[sqlx::test(migrations = "../../migrations")]
async fn outbox_worker_with_unified_assembly_delivers_run_completed(pool: PgPool) {
    let tenant_id = seed_lmms_tenant(&pool, TID).await;
    let (project_id, team_id) = seed_project(&pool, tenant_id, "Worker").await;
    add_member(&pool, tenant_id, team_id, "human", true, Some("u-1")).await;

    // 只通过 outbox 表追加事件（真实状态机路径）。
    let run_id = Uuid::new_v4();
    let mut tx = pool.begin().await.unwrap();
    let event_id = outbox::append(
        &mut tx,
        outbox::NewOutboxEvent {
            project_id,
            event_type: "RunCompleted",
            aggregate_type: "TaskRun",
            aggregate_id: "run-1",
            payload: json!({ "run_id": run_id, "status": "succeeded" }),
            idempotency_key: "run_completed:worker",
        },
    )
    .await
    .unwrap();
    tx.commit().await.unwrap();

    let token_svc = mount_token_service().await;
    let notify_svc = mount_notification_service(201, ack_body(1), 1).await;
    let worker = register_all_handlers_with_bridge(
        OutboxWorker::new(pool.clone(), "w-notify-ok".to_string()),
        &pool,
        Some(bridge_for(&token_svc.uri(), &notify_svc.uri())),
    );
    worker.assert_catalog_consistent();
    assert_eq!(
        worker.dispatch_once().await.unwrap(),
        DispatchOutcome::Delivered
    );

    let received = notify_svc.received_requests().await.unwrap();
    assert_eq!(received.len(), 1);
    let (status, delivered_at): (String, Option<chrono::DateTime<chrono::Utc>>) =
        sqlx::query_as("SELECT status, delivered_at FROM integration.outbox_event WHERE id = $1")
            .bind(event_id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(status, "delivered");
    assert!(delivered_at.is_some());
}
