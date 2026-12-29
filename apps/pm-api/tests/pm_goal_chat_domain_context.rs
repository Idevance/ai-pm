//! HCI-01 Goal-chat Domain Context REST 面集成测试（DEV-TASK-119）。
//!
//! 覆盖（Owner 契约验收映射，HTTP 部分）：
//! - 1：Workspace 能读取真实正式领域对象列表（delivery 真实种子行）；
//! - 2：对象显示真实权威来源和版本（authority=delivery、authority_version=row_revision）；
//! - 3：详情与列表对象身份一致（同一解析路径）；
//! - 4：工作认知明确标识非权威（workspace / cognition 两读面）；
//! - 12：不存在正式对象 → 显式空态，不自动生成；
//! - 13：Subject 越界（跨 GoalChat）404 不泄露（跨租户矩阵在服务层直调用例覆盖）。
//!
//! 刷新为异步流程（202 建单 + 记录可查）；流程终态由服务层直调测试覆盖
//!（goal_chat_cognition_refresh.rs），此处验证 REST 形状。

use axum::body::{to_bytes, Body};
use axum::http::{Request, StatusCode};
use pm_api::routes::router_with_feed_and_knowledge;
use pm_application::bootstrap::{bootstrap_project, BootstrapRequest};
use pm_application::goal_chat::cognition::write_digest_bump_tx;
use sqlx::PgPool;
use tower::ServiceExt;
use uuid::Uuid;

mod common;

fn post_json(uri: &str, body: serde_json::Value) -> Request<Body> {
    Request::builder()
        .method("POST")
        .uri(uri)
        .header("content-type", "application/json")
        .body(Body::from(body.to_string()))
        .unwrap()
}

fn get(uri: &str) -> Request<Body> {
    Request::builder()
        .method("GET")
        .uri(uri)
        .body(Body::empty())
        .unwrap()
}

async fn send(pool: &PgPool, request: Request<Body>) -> (StatusCode, serde_json::Value) {
    let app = router_with_feed_and_knowledge(
        pool.clone(),
        pm_api::audit_stream::AuditFeed::new(),
        pm_api::mcp_hosts::McpHosts::default(),
        common::knowledge_root(),
    );
    let res = app.oneshot(request).await.unwrap();
    let status = res.status();
    let bytes = to_bytes(res.into_body(), usize::MAX).await.unwrap();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(serde_json::Value::Null),
    )
}

async fn seed_dev_off_team_member(pool: &PgPool) {
    sqlx::query(
        "INSERT INTO core.principal (id, kind, display_name, is_active) \
         VALUES ($1, 'human', 'dev-off', true) ON CONFLICT (id) DO NOTHING",
    )
    .bind(pm_api::auth::DEV_OFF_PRINCIPAL)
    .execute(pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO core.team_member (team_id, principal_id, tenant_id, role) \
         VALUES ($2, $1, $3, 'member') ON CONFLICT DO NOTHING",
    )
    .bind(pm_api::auth::DEV_OFF_PRINCIPAL)
    .bind(pm_domain::FIXTURE_TEAM)
    .bind(pm_domain::SYSTEM_TENANT)
    .execute(pool)
    .await
    .unwrap();
}

struct Fixture {
    goal_chat_id: Uuid,
    subject_id: Uuid,
    project_id: Uuid,
}

async fn fixture(pool: &PgPool, code: &str) -> Fixture {
    let boot = bootstrap_project(
        pool,
        BootstrapRequest {
            project_code: code.to_string(),
            project_name: code.to_string(),
            tenant_id: pm_domain::SYSTEM_TENANT,
            team_id: pm_domain::FIXTURE_TEAM,
        },
    )
    .await
    .unwrap();
    seed_dev_off_team_member(pool).await;
    let (status, body) = send(
        pool,
        post_json(
            "/v1/pm/goal-chats",
            serde_json::json!({"owner_scope": {"kind": "project", "id": boot.project_id.to_string()}}),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "body: {body}");
    let goal_chat_id: Uuid = body["goal_chat"]["id"].as_str().unwrap().parse().unwrap();
    let (subject_status, subject_body) = send(
        pool,
        post_json(
            &format!("/v1/pm/goal-chats/{goal_chat_id}/subjects"),
            serde_json::json!({"title": "Domain context subject"}),
        ),
    )
    .await;
    assert_eq!(subject_status, StatusCode::CREATED, "body: {subject_body}");
    let subject_id: Uuid = subject_body["subject"]["id"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();
    Fixture {
        goal_chat_id,
        subject_id,
        project_id: boot.project_id,
    }
}

/// 种子一条真实 delivery.requirement（验收 1/2 的权威来源）。
async fn seed_requirement(pool: &PgPool, project_id: Uuid) -> Uuid {
    let id = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO delivery.requirement (id, tenant_id, project_id, code, title) \
         VALUES ($1, $2, $3, $4, '真实权威需求')",
    )
    .bind(id)
    .bind(pm_domain::SYSTEM_TENANT)
    .bind(project_id)
    .bind(format!("REQ-{}", id.simple()))
    .execute(pool)
    .await
    .unwrap();
    id
}

async fn activate(pool: &PgPool, f: &Fixture, authority: &str, object_type: &str, object_id: &str) {
    let (status, body) = send(
        pool,
        post_json(
            &format!(
                "/v1/pm/goal-chats/{}/subjects/{}/domain-objects/activate",
                f.goal_chat_id, f.subject_id
            ),
            serde_json::json!({"authority": authority, "object_type": object_type, "object_id": object_id}),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "body: {body}");
}

// ───────────────────────────── 验收 1/2/3：真实列表 / 权威版本 / 详情一致

#[sqlx::test(migrations = "../../migrations")]
async fn domain_objects_list_and_detail_reflect_real_authority(pool: PgPool) {
    let f = fixture(&pool, "GC-DC-API").await;
    let requirement_id = seed_requirement(&pool, f.project_id).await;
    activate(
        &pool,
        &f,
        "delivery",
        "requirement",
        &requirement_id.to_string(),
    )
    .await;
    // kb 对象绑定（权威源未接通）。
    let kb_id = Uuid::new_v4();
    activate(&pool, &f, "kb", "document", &kb_id.to_string()).await;

    // 列表：真实解析 + 显式 unavailable 并列（integrity=complete）。
    let (status, body) = send(
        &pool,
        get(&format!(
            "/v1/pm/goal-chats/{}/subjects/{}/domain-objects",
            f.goal_chat_id, f.subject_id
        )),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "body: {body}");
    assert_eq!(body["integrity"], "complete");
    let objects = body["objects"].as_array().unwrap();
    assert_eq!(objects.len(), 2);
    let delivery = objects
        .iter()
        .find(|o| o["ref"]["authority"] == "delivery")
        .unwrap();
    assert_eq!(delivery["ref"]["object_type"], "requirement");
    assert_eq!(delivery["ref"]["object_id"], requirement_id.to_string());
    assert_eq!(delivery["title"], "真实权威需求");
    assert_eq!(delivery["availability"], "available");
    assert_eq!(
        delivery["authority_version"], "1",
        "权威版本 = row_revision 真实值"
    );
    assert_eq!(delivery["lifecycle_status"]["code"], "active");
    assert!(!delivery["last_updated_at"].is_null());
    let kb = objects
        .iter()
        .find(|o| o["ref"]["authority"] == "kb")
        .unwrap();
    assert_eq!(kb["availability"], "unavailable");
    assert_eq!(
        kb["unavailable_reason"],
        "authoritative_source_not_connected"
    );
    assert!(kb["authority_version"].is_null(), "不可用对象不虚构版本");

    // 详情与列表身份一致（同一解析路径，验收 3）。
    let (status, body) = send(
        &pool,
        get(&format!(
            "/v1/pm/goal-chats/{}/subjects/{}/domain-objects/delivery/requirement/{}",
            f.goal_chat_id, f.subject_id, requirement_id
        )),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "body: {body}");
    let detail = &body["object"];
    assert_eq!(detail["ref"]["authority"], "delivery");
    assert_eq!(detail["ref"]["object_id"], requirement_id.to_string());
    assert_eq!(detail["title"], "真实权威需求");
    assert_eq!(detail["authority_version"], delivery["authority_version"]);
    assert_eq!(detail["last_updated_at"], delivery["last_updated_at"]);

    // 未注册 authority → 404 不猜测。
    let (status, body) = send(
        &pool,
        get(&format!(
            "/v1/pm/goal-chats/{}/subjects/{}/domain-objects/magic/thing/x",
            f.goal_chat_id, f.subject_id
        )),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "body: {body}");
    assert_eq!(body["message"], "unknown_domain_object_authority");
}

// ───────────────────────────── 验收 12：空态

#[sqlx::test(migrations = "../../migrations")]
async fn empty_activation_list_is_explicit_empty_state(pool: PgPool) {
    let f = fixture(&pool, "GC-DC-EMPTY").await;
    let (status, body) = send(
        &pool,
        get(&format!(
            "/v1/pm/goal-chats/{}/subjects/{}/domain-objects",
            f.goal_chat_id, f.subject_id
        )),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["objects"].as_array().unwrap().len(), 0);
    assert_eq!(body["integrity"], "complete");
    // LLM 工作认知里出现对象形状 ≠ 正式对象（不自动生成）。
    let mut tx = pool.begin().await.unwrap();
    write_digest_bump_tx(
        &mut tx,
        pm_domain::SYSTEM_TENANT,
        f.goal_chat_id,
        f.subject_id,
        &serde_json::json!({"objects": [{"domain": "t", "key": "k", "title": "T", "summary": "S", "detail": "D", "authoritative": {"kind": "kb", "id": Uuid::new_v4()}}], "notes": null}),
    )
    .await
    .unwrap();
    tx.commit().await.unwrap();
    let (status, body) = send(
        &pool,
        get(&format!(
            "/v1/pm/goal-chats/{}/subjects/{}/domain-objects",
            f.goal_chat_id, f.subject_id
        )),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["objects"].as_array().unwrap().len(), 0);
}

// ───────────────────────────── 验收 4：工作认知非权威标识

#[sqlx::test(migrations = "../../migrations")]
async fn cognition_reads_mark_non_authoritative(pool: PgPool) {
    let f = fixture(&pool, "GC-DC-COG").await;
    // 未写入：cognition 为 null。
    let (status, body) = send(
        &pool,
        get(&format!(
            "/v1/pm/goal-chats/{}/subjects/{}/cognition",
            f.goal_chat_id, f.subject_id
        )),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "body: {body}");
    assert!(body["cognition"].is_null());

    let mut tx = pool.begin().await.unwrap();
    write_digest_bump_tx(
        &mut tx,
        pm_domain::SYSTEM_TENANT,
        f.goal_chat_id,
        f.subject_id,
        &serde_json::json!({"objects": [{"domain": "t", "key": "k1", "title": "T", "summary": "S", "detail": "完整内容", "authoritative": null}], "notes": "备注"}),
    )
    .await
    .unwrap();
    tx.commit().await.unwrap();

    // workspace 读面：authority 恒为非权威标记；objects[] 形状保持。
    let (status, body) = send(
        &pool,
        get(&format!(
            "/v1/pm/goal-chats/{}/subjects/{}/workspace",
            f.goal_chat_id, f.subject_id
        )),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "body: {body}");
    assert_eq!(
        body["cognition"]["authority"],
        "non_authoritative_working_cognition"
    );
    assert_eq!(body["cognition"]["version"], 1);
    assert_eq!(body["cognition"]["objects"][0]["key"], "k1");
    assert!(
        body["cognition"]["objects"][0].get("detail").is_none(),
        "workspace 为摘要视图"
    );

    // 默认摘要 vs include=full（契约 §4.1）。
    let (status, body) = send(
        &pool,
        get(&format!(
            "/v1/pm/goal-chats/{}/subjects/{}/cognition",
            f.goal_chat_id, f.subject_id
        )),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(body["cognition"]["objects"][0].get("detail").is_none());
    let (status, body) = send(
        &pool,
        get(&format!(
            "/v1/pm/goal-chats/{}/subjects/{}/cognition?include=full",
            f.goal_chat_id, f.subject_id
        )),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["cognition"]["objects"][0]["detail"], "完整内容");
}

// ───────────────────────────── 刷新 REST 形状 + 验收 13

#[sqlx::test(migrations = "../../migrations")]
async fn refresh_endpoint_accepts_and_records(pool: PgPool) {
    let f = fixture(&pool, "GC-DC-REF").await;
    let (status, body) = send(
        &pool,
        post_json(
            &format!(
                "/v1/pm/goal-chats/{}/subjects/{}/cognition/refresh",
                f.goal_chat_id, f.subject_id
            ),
            serde_json::json!({}),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED, "body: {body}");
    assert_eq!(body["refresh"]["status"], "queued");
    let refresh_id: Uuid = body["refresh"]["id"].as_str().unwrap().parse().unwrap();

    // 历史与单条记录可查。
    let (status, body) = send(
        &pool,
        get(&format!(
            "/v1/pm/goal-chats/{}/subjects/{}/cognition/refresh",
            f.goal_chat_id, f.subject_id
        )),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["items"].as_array().unwrap().len(), 1);
    let (status, body) = send(
        &pool,
        get(&format!(
            "/v1/pm/goal-chats/{}/subjects/{}/cognition/refresh/{refresh_id}",
            f.goal_chat_id, f.subject_id
        )),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["refresh"]["id"], refresh_id.to_string());

    // 重复触发 → 409（每 Subject 至多一条在途）。
    let (status, body) = send(
        &pool,
        post_json(
            &format!(
                "/v1/pm/goal-chats/{}/subjects/{}/cognition/refresh",
                f.goal_chat_id, f.subject_id
            ),
            serde_json::json!({}),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "body: {body}");
    assert_eq!(body["message"], "refresh_already_in_progress");
}

#[sqlx::test(migrations = "../../migrations")]
async fn subject_from_other_goal_chat_is_not_found(pool: PgPool) {
    let f1 = fixture(&pool, "GC-DC-X1").await;
    let f2 = fixture(&pool, "GC-DC-X2").await;
    // 用 f2 的 Subject 打 f1 的 Goal-chat → 404 不泄露（验收 13 的 HTTP 面）。
    let (status, body) = send(
        &pool,
        get(&format!(
            "/v1/pm/goal-chats/{}/subjects/{}/domain-objects",
            f1.goal_chat_id, f2.subject_id
        )),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "body: {body}");
    assert_eq!(body["message"], "subject_not_found");
    let (status, _) = send(
        &pool,
        post_json(
            &format!(
                "/v1/pm/goal-chats/{}/subjects/{}/cognition/refresh",
                f1.goal_chat_id, f2.subject_id
            ),
            serde_json::json!({}),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}
