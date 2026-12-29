//! HCI-01 V0.4 GoalChat HTTP contract tests.
//!
//! Covers independent GoalDiscussion/SubjectDiscussion histories, persistent
//! ContextReference entries, Subject pointers and abolishment/read-only behavior.

use axum::body::{to_bytes, Body};
use axum::http::{Request, StatusCode};
use pm_api::routes::router_with_feed_and_knowledge;
use pm_application::bootstrap::{bootstrap_project, BootstrapRequest};
use sqlx::PgPool;
use tower::ServiceExt;
use uuid::Uuid;

mod common;

fn request(method: &str, uri: &str, body: Option<serde_json::Value>) -> Request<Body> {
    let mut builder = Request::builder().method(method).uri(uri);
    let body = match body {
        Some(value) => {
            builder = builder.header("content-type", "application/json");
            Body::from(value.to_string())
        }
        None => Body::empty(),
    };
    builder.body(body).unwrap()
}

async fn send(
    pool: &PgPool,
    method: &str,
    uri: &str,
    body: Option<serde_json::Value>,
) -> (StatusCode, serde_json::Value) {
    let app = router_with_feed_and_knowledge(
        pool.clone(),
        pm_api::audit_stream::AuditFeed::new(),
        pm_api::mcp_hosts::McpHosts::default(),
        common::knowledge_root(),
    );
    let response = app.oneshot(request(method, uri, body)).await.unwrap();
    let status = response.status();
    let bytes = to_bytes(response.into_body(), usize::MAX).await.unwrap();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(serde_json::Value::Null),
    )
}

async fn fixture(pool: &PgPool, code: &str) -> (Uuid, Uuid, Uuid) {
    let project = bootstrap_project(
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

    let (status, body) = send(
        pool,
        "POST",
        "/v1/pm/goal-chats",
        Some(serde_json::json!({
            "owner_scope": {"kind": "project", "id": project.project_id}
        })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "body: {body}");
    let goal_chat_id: Uuid = body["goal_chat"]["id"].as_str().unwrap().parse().unwrap();
    let goal_discussion_id: Uuid = body["goal_chat"]["goal_discussion_id"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();
    assert!(body["goal_chat"].get("current_subject_id").is_none());

    (goal_chat_id, goal_discussion_id, project.project_id)
}

async fn create_subject(
    pool: &PgPool,
    goal_chat_id: Uuid,
    title: &str,
    derived_from_subject_id: Option<Uuid>,
) -> (Uuid, Uuid) {
    let (status, body) = send(
        pool,
        "POST",
        &format!("/v1/pm/goal-chats/{goal_chat_id}/subjects"),
        Some(serde_json::json!({
            "title": title,
            "derived_from_subject_id": derived_from_subject_id,
            "client_request_id": Uuid::new_v4()
        })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "body: {body}");
    (
        body["subject"]["id"].as_str().unwrap().parse().unwrap(),
        body["subject_discussion_id"]
            .as_str()
            .unwrap()
            .parse()
            .unwrap(),
    )
}

#[sqlx::test(migrations = "../../migrations")]
async fn v04_discussions_references_and_subject_lifecycle(pool: PgPool) {
    let (goal_chat_id, goal_discussion_id, _project_id) = fixture(&pool, "GC-V04-HTTP").await;

    // GoalChat starts with one GoalDiscussion and no synthetic Root Subject.
    let (status, discussions) = send(
        &pool,
        "GET",
        &format!("/v1/pm/goal-chats/{goal_chat_id}/discussions"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "body: {discussions}");
    assert_eq!(
        discussions["goal_discussion"]["id"],
        goal_discussion_id.to_string()
    );
    assert_eq!(
        discussions["subject_discussions"].as_array().unwrap().len(),
        0
    );

    let (subject_id, subject_discussion_id) =
        create_subject(&pool, goal_chat_id, "研究主题", None).await;
    let (child_id, child_discussion_id) =
        create_subject(&pool, goal_chat_id, "派生方向", Some(subject_id)).await;

    // GoalDiscussion and SubjectDiscussion have independent message sequences.
    let submission_id = Uuid::new_v4();
    let message_body = serde_json::json!({
        "client_submission_id": submission_id,
        "content": "Goal-level message",
        "metadata": {},
        "attachments": []
    });
    let (status, first) = send(
        &pool,
        "POST",
        &format!("/v1/pm/goal-chats/{goal_chat_id}/discussions/{goal_discussion_id}/messages"),
        Some(message_body.clone()),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "body: {first}");
    assert_eq!(first["message"]["sequence"], 1);

    let (status, replay) = send(
        &pool,
        "POST",
        &format!("/v1/pm/goal-chats/{goal_chat_id}/discussions/{goal_discussion_id}/messages"),
        Some(message_body),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "body: {replay}");
    assert_eq!(replay["message"]["id"], first["message"]["id"]);
    assert_eq!(replay["replay"], true);

    let (status, subject_message) = send(
        &pool,
        "POST",
        &format!("/v1/pm/goal-chats/{goal_chat_id}/discussions/{subject_discussion_id}/messages"),
        Some(serde_json::json!({
            "client_submission_id": Uuid::new_v4(),
            "content": "Subject-level message",
            "metadata": {},
            "attachments": []
        })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "body: {subject_message}");
    assert_eq!(subject_message["message"]["sequence"], 1);

    // ContextReference points to the source Message; it does not copy it.
    let source_message_id: Uuid = first["message"]["id"].as_str().unwrap().parse().unwrap();
    let ref_body = serde_json::json!({"source_message_id": source_message_id});
    let (status, reference) = send(
        &pool,
        "POST",
        &format!("/v1/pm/goal-chats/{goal_chat_id}/discussions/{subject_discussion_id}/context-references"),
        Some(ref_body.clone()),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "body: {reference}");
    assert_eq!(
        reference["reference"]["source_message"]["id"],
        source_message_id.to_string()
    );

    let (status, reference_replay) = send(
        &pool,
        "POST",
        &format!("/v1/pm/goal-chats/{goal_chat_id}/discussions/{subject_discussion_id}/context-references"),
        Some(ref_body),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "body: {reference_replay}");
    assert_eq!(
        reference_replay["reference"]["id"],
        reference["reference"]["id"]
    );

    let (status, timeline) = send(
        &pool,
        "GET",
        &format!("/v1/pm/goal-chats/{goal_chat_id}/discussions/{subject_discussion_id}/timeline"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "body: {timeline}");
    let entries = timeline["entries"].as_array().unwrap();
    assert!(entries
        .iter()
        .any(|entry| entry["entry_kind"] == "context_reference"));
    assert!(entries.iter().any(|entry| entry["entry_kind"] == "message"));

    let (status, references) = send(
        &pool,
        "GET",
        &format!("/v1/pm/goal-chats/{goal_chat_id}/discussions/{subject_discussion_id}/context-references"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "body: {references}");
    assert_eq!(references["references"].as_array().unwrap().len(), 1);

    // Explicit Subject name and direct-child pointer.
    let (status, renamed) = send(
        &pool,
        "PUT",
        &format!("/v1/pm/goal-chats/{goal_chat_id}/subjects/{subject_id}/name"),
        Some(serde_json::json!({"title": "正式研究主题"})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "body: {renamed}");
    assert_eq!(renamed["title"], "正式研究主题");

    let (status, pointers) = send(
        &pool,
        "PUT",
        &format!("/v1/pm/goal-chats/{goal_chat_id}/subjects/{subject_id}/current-direction"),
        Some(serde_json::json!({"child_subject_id": child_id})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "body: {pointers}");
    assert_eq!(
        pointers["current_direction_child_subject_id"],
        child_id.to_string()
    );

    let (status, preview) = send(
        &pool,
        "GET",
        &format!("/v1/pm/goal-chats/{goal_chat_id}/subjects/{child_id}/abolish-preview"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "body: {preview}");
    assert_eq!(preview["will_clear_pointers"]["as_current_direction"], true);
    assert_eq!(
        preview["will_archive_discussion_id"],
        child_discussion_id.to_string()
    );

    let (status, abolished) = send(
        &pool,
        "POST",
        &format!("/v1/pm/goal-chats/{goal_chat_id}/subjects/{child_id}/abolish"),
        Some(serde_json::json!({"confirm_abolish": true})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "body: {abolished}");
    assert_eq!(abolished["subject"]["status"], "abolished");
    assert_eq!(abolished["subject_discussion"]["status"], "archived");
    assert_eq!(abolished["cleared_pointers"]["current_direction"], true);

    let (status, detail) = send(
        &pool,
        "GET",
        &format!("/v1/pm/goal-chats/{goal_chat_id}/discussions/{child_discussion_id}"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "body: {detail}");
    assert_eq!(detail["discussion"]["writable"], false);

    let (status, rejected) = send(
        &pool,
        "POST",
        &format!("/v1/pm/goal-chats/{goal_chat_id}/discussions/{child_discussion_id}/messages"),
        Some(serde_json::json!({
            "client_submission_id": Uuid::new_v4(),
            "content": "must be rejected",
            "metadata": {},
            "attachments": []
        })),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "body: {rejected}");
}
