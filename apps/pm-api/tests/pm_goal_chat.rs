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

/// DEV-TASK-176：同一条 user 消息的 `execution_id` 必须在三个公开读取入口
/// （首次发送响应、幂等重放响应、Timeline 查询）完全一致，且不同消息之间
/// 不得错误关联 execution。字段值逐一断言，不止验证消息 ID 或 replay 标记。
#[sqlx::test(migrations = "../../migrations")]
async fn v04_message_execution_id_consistent_across_first_replay_and_timeline(pool: PgPool) {
    let (goal_chat_id, goal_discussion_id, _project_id) = fixture(&pool, "GC-V04-EXEC").await;
    let (_subject_id, subject_discussion_id) =
        create_subject(&pool, goal_chat_id, "执行一致性", None).await;

    let messages_url = |discussion_id: Uuid| {
        format!("/v1/pm/goal-chats/{goal_chat_id}/discussions/{discussion_id}/messages")
    };
    let timeline_url = |discussion_id: Uuid| {
        format!("/v1/pm/goal-chats/{goal_chat_id}/discussions/{discussion_id}/timeline")
    };

    // 1) Goal discussion 首次发送：响应携带非空 execution_id，且与 execution
    //    视图同源。
    let first_body = serde_json::json!({
        "client_submission_id": Uuid::new_v4(),
        "content": "goal-level first message",
        "metadata": {},
        "attachments": []
    });
    let (status, first) = send(
        &pool,
        "POST",
        &messages_url(goal_discussion_id),
        Some(first_body.clone()),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "body: {first}");
    assert_eq!(first["replay"], false);
    let first_message_id: Uuid = first["message"]["id"].as_str().unwrap().parse().unwrap();
    let first_execution_id: Uuid = first["message"]["execution_id"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();
    assert_eq!(
        first["execution"]["id"].as_str().unwrap(),
        first_execution_id.to_string()
    );
    assert_eq!(first["message"]["sequence"], 1);

    // 2) 相同 idempotency key 重放：同一条消息、同一个 execution_id。
    let (status, replay) = send(
        &pool,
        "POST",
        &messages_url(goal_discussion_id),
        Some(first_body),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "body: {replay}");
    assert_eq!(replay["replay"], true);
    assert_eq!(replay["message"]["id"], first_message_id.to_string());
    let replay_execution_id: Uuid = replay["message"]["execution_id"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();
    assert_eq!(replay_execution_id, first_execution_id);
    assert_eq!(
        replay["execution"]["id"].as_str().unwrap(),
        first_execution_id.to_string()
    );

    // 3) Timeline：该消息的 execution_id 与首次响应完全一致。
    let (status, timeline) = send(&pool, "GET", &timeline_url(goal_discussion_id), None).await;
    assert_eq!(status, StatusCode::OK, "body: {timeline}");
    let goal_entry = timeline["entries"]
        .as_array()
        .unwrap()
        .iter()
        .find(|entry| {
            entry["entry_kind"] == "message"
                && entry["message"]["id"] == first_message_id.to_string()
        })
        .expect("goal timeline must contain the first user message");
    let timeline_execution_id: Uuid = goal_entry["message"]["execution_id"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();
    assert_eq!(timeline_execution_id, first_execution_id);

    // 4) 不同消息不得错误关联 execution：同一 Discussion 在首个 execution 仍为
    //    queued 时追加会被串行约束拒绝（既有行为不变）；先取消该 execution，
    //    再发送新消息并断言它携带新的 execution_id。
    let (status, cancelled) = send(
        &pool,
        "POST",
        &format!("/v1/pm/goal-chats/{goal_chat_id}/executions/{first_execution_id}/cancel"),
        Some(serde_json::json!({})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "body: {cancelled}");
    assert_eq!(cancelled["execution"]["status"], "cancelled");

    let (status, second) = send(
        &pool,
        "POST",
        &messages_url(goal_discussion_id),
        Some(serde_json::json!({
            "client_submission_id": Uuid::new_v4(),
            "content": "goal-level second message",
            "metadata": {},
            "attachments": []
        })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "body: {second}");
    let second_execution_id: Uuid = second["message"]["execution_id"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();
    assert_ne!(second_execution_id, first_execution_id);
    assert_eq!(second["message"]["sequence"], 2);

    // 5) Subject discussion 路径（timeline_discussion_kind='subject'）遵循同一
    //    派生规则：首次发送、重放与 Timeline 三个入口一致。
    let subject_body = serde_json::json!({
        "client_submission_id": Uuid::new_v4(),
        "content": "subject-level message",
        "metadata": {},
        "attachments": []
    });
    let (status, subject_first) = send(
        &pool,
        "POST",
        &messages_url(subject_discussion_id),
        Some(subject_body.clone()),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "body: {subject_first}");
    let subject_message_id: Uuid = subject_first["message"]["id"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();
    let subject_execution_id: Uuid = subject_first["message"]["execution_id"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();
    assert_ne!(subject_execution_id, first_execution_id);
    assert_ne!(subject_execution_id, second_execution_id);
    assert_eq!(subject_first["message"]["sequence"], 1);

    let (status, subject_replay) = send(
        &pool,
        "POST",
        &messages_url(subject_discussion_id),
        Some(subject_body),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "body: {subject_replay}");
    assert_eq!(subject_replay["replay"], true);
    assert_eq!(
        subject_replay["message"]["id"],
        subject_message_id.to_string()
    );
    let subject_replay_execution_id: Uuid = subject_replay["message"]["execution_id"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();
    assert_eq!(subject_replay_execution_id, subject_execution_id);

    let (status, subject_timeline) =
        send(&pool, "GET", &timeline_url(subject_discussion_id), None).await;
    assert_eq!(status, StatusCode::OK, "body: {subject_timeline}");
    let subject_entry = subject_timeline["entries"]
        .as_array()
        .unwrap()
        .iter()
        .find(|entry| {
            entry["entry_kind"] == "message"
                && entry["message"]["id"] == subject_message_id.to_string()
        })
        .expect("subject timeline must contain the subject user message");
    let subject_timeline_execution_id: Uuid = subject_entry["message"]["execution_id"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();
    assert_eq!(subject_timeline_execution_id, subject_execution_id);
}

// ---------------------------------------------------------------------------
// 可读标题（0093）：LLM 生成 + 用户改名
// ---------------------------------------------------------------------------

async fn goal_chat_title(pool: &PgPool, goal_chat_id: Uuid) -> Option<String> {
    sqlx::query_scalar("SELECT title FROM goal_chat.goal_chat WHERE id = $1")
        .bind(goal_chat_id)
        .fetch_one(pool)
        .await
        .unwrap()
}

#[sqlx::test(migrations = "../../migrations")]
async fn v04_title_create_is_null_and_user_rename_roundtrip(pool: PgPool) {
    let (goal_chat_id, _goal_discussion_id, _project_id) =
        fixture(&pool, "GC-V04-TITLE").await;

    // 创建后 title 尚未生成（HTTP 契约：字段恒存在，值为 null）
    let (status, body) = send(
        &pool,
        "GET",
        &format!("/v1/pm/goal-chats/{goal_chat_id}"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "body: {body}");
    assert!(body["goal_chat"]["title"].is_null());

    // 用户改名：trim 非空生效，改名后 GET/list 均可见
    let (status, body) = send(
        &pool,
        "PATCH",
        &format!("/v1/pm/goal-chats/{goal_chat_id}/title"),
        Some(serde_json::json!({ "title": "  认知服务联调  " })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "body: {body}");
    assert_eq!(body["goal_chat"]["title"], "认知服务联调");
    assert_eq!(
        goal_chat_title(&pool, goal_chat_id).await,
        Some("认知服务联调".to_string())
    );

    let project_id: Uuid = sqlx::query_scalar(
        "SELECT owner_project_id FROM goal_chat.goal_chat WHERE id = $1",
    )
    .bind(goal_chat_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    let (_, list) = send(
        &pool,
        "GET",
        &format!(
            "/v1/pm/goal-chats?owner_scope_kind=project&owner_scope_id={project_id}"
        ),
        None,
    )
    .await;
    let items = list["items"].as_array().unwrap();
    let item = items
        .iter()
        .find(|item| item["id"] == goal_chat_id.to_string())
        .expect("renamed goal chat must appear in scope list");
    assert_eq!(item["title"], "认知服务联调");

    // 空标题 → 400；超长（>200 字符）→ 400
    for bad in ["   ".to_string(), "标".repeat(201)] {
        let (status, _) = send(
            &pool,
            "PATCH",
            &format!("/v1/pm/goal-chats/{goal_chat_id}/title"),
            Some(serde_json::json!({ "title": bad })),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "body title: {bad}");
    }
    // 失败请求不改动已有标题
    assert_eq!(
        goal_chat_title(&pool, goal_chat_id).await,
        Some("认知服务联调".to_string())
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn v04_generated_title_store_is_idempotent_and_never_overwrites(pool: PgPool) {
    let (goal_chat_id, _goal_discussion_id, _project_id) =
        fixture(&pool, "GC-V04-GENTITLE").await;
    let tenant = pm_domain::SYSTEM_TENANT;

    // 服务端生成写入：压平空白，保留内容
    pm_application::goal_chat::discussion::store_generated_title(
        &pool,
        tenant,
        goal_chat_id,
        "  LLM
        生成标题  ",
    )
    .await
    .unwrap();
    assert_eq!(
        goal_chat_title(&pool, goal_chat_id).await,
        Some("LLM 生成标题".to_string())
    );

    // 幂等：title 已存在时第二次生成不覆盖（不与用户改名竞争）
    pm_application::goal_chat::discussion::store_generated_title(
        &pool,
        tenant,
        goal_chat_id,
        "第二个标题",
    )
    .await
    .unwrap();
    assert_eq!(
        goal_chat_title(&pool, goal_chat_id).await,
        Some("LLM 生成标题".to_string())
    );

    // 空输出静默跳过（错误也不落库语义由调用方保证）
    pm_application::goal_chat::discussion::store_generated_title(
        &pool,
        tenant,
        goal_chat_id,
        "   ",
    )
    .await
    .unwrap();
    assert_eq!(
        goal_chat_title(&pool, goal_chat_id).await,
        Some("LLM 生成标题".to_string())
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn v04_first_goal_message_append_succeeds_without_provider(pool: PgPool) {
    // 测试路由装配默认 LLM 生成器；团队未配置模型时解析失败 → 静默跳过：
    // 消息照常写入、标题留 NULL（前端创建时间兜底），绝不影响 append 结果。
    let (goal_chat_id, goal_discussion_id, _project_id) =
        fixture(&pool, "GC-V04-NOGEN").await;

    let (status, body) = send(
        &pool,
        "POST",
        &format!(
            "/v1/pm/goal-chats/{goal_chat_id}/discussions/{goal_discussion_id}/messages"
        ),
        Some(serde_json::json!({
            "client_submission_id": Uuid::new_v4(),
            "content": "帮我梳理认知服务的联调计划",
            "metadata": {},
            "attachments": []
        })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "body: {body}");
    assert_eq!(goal_chat_title(&pool, goal_chat_id).await, None);
}
