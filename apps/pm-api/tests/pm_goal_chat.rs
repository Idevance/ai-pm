//! HCI-01 Goal-chat 1.0 Alpha S1 集成测试（DEV-TASK-115 交接包）。
//!
//! 覆盖（开发交付要求 V1.0 §5 验收场景映射）：
//! - HCI-01 自然语言开始：创建即得完整工作空间（聚合事务原子性）；
//! - HCI-05 Subject 创建与切换；HCI-06 派生可见边界（含祖先边界递归）；
//! - HCI-07 执行上下文固定（提交绑定提交时当前 Subject）；HCI-08 幂等重放/冲突/
//!   同 Subject 串行；HCI-23 终态保护（后端基线）；HCI-21 授权 fail-closed 基线。
//!
//! 授权矩阵（AUTH-01/02/03、跨租户）在服务层直调用例覆盖（off 模式 HTTP 链路
//! 只有单一 dev-off principal，通道矩阵需合成 principal）。
//! Worker 未实现（S2）：用例以直接 SQL 置终态充当"worker 已完成"替身。

use axum::body::{to_bytes, Body};
use axum::http::{Request, StatusCode};
use pm_api::routes::router_with_feed_and_knowledge;
use pm_application::bootstrap::{bootstrap_project, BootstrapRequest};
use pm_application::goal_chat::{
    self, ActingPrincipal, AppendMessageRequest, CreateGoalChatRequest, ForkSubjectRequest,
    OwnerScope,
};
use sqlx::PgPool;
use tower::ServiceExt;
use uuid::Uuid;

mod common;

// ───────────────────────────────────────────── HTTP 夹具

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

/// dev-off principal（off 模式写请求物化）加入 FIXTURE_TEAM——Project-scoped
/// TrustedHuman 通道的 owning-Team 有效人类成员资格。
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

#[derive(Clone, Copy)]
struct ProductFixture {
    id: Uuid,
}

/// 建 Product（status 可控）+ 可选 product_member 行（owner|member）。
async fn seed_product(pool: &PgPool, status: &str, member: Option<(Uuid, &str)>) -> ProductFixture {
    let product_id = Uuid::new_v4();
    // core.product.key 全局唯一（lower(key) 唯一索引，0049）且须满足
    // ck_product_key_format（^[A-Z0-9][A-Z0-9-]{0,62}[A-Z0-9]$）；用 id 前缀保证。
    let product_key = product_id.simple().to_string()[..12].to_uppercase();
    sqlx::query(
        "INSERT INTO core.product (id, team_id, tenant_id, name, key, status) \
         VALUES ($1, $2, $3, 'goal-chat-fixture', $4, $5)",
    )
    .bind(product_id)
    .bind(pm_domain::FIXTURE_TEAM)
    .bind(pm_domain::SYSTEM_TENANT)
    .bind(product_key)
    .bind(status)
    .execute(pool)
    .await
    .unwrap();
    if let Some((principal_id, role)) = member {
        sqlx::query(
            "INSERT INTO core.product_member (product_id, principal_id, tenant_id, role) \
             VALUES ($1, $2, $3, $4)",
        )
        .bind(product_id)
        .bind(principal_id)
        .bind(pm_domain::SYSTEM_TENANT)
        .bind(role)
        .execute(pool)
        .await
        .unwrap();
    }
    ProductFixture { id: product_id }
}

async fn create_project_goal_chat(
    pool: &PgPool,
    project_id: Uuid,
) -> (StatusCode, serde_json::Value) {
    send(
        pool,
        post_json(
            "/v1/pm/goal-chats",
            serde_json::json!({"owner_scope": {"kind": "project", "id": project_id.to_string()}}),
        ),
    )
    .await
}

/// S2 前替身：直接置 Execution 终态（DB CHECK 矩阵内的合法行态）。
async fn complete_execution(pool: &PgPool, execution_id: Uuid) {
    sqlx::query(
        "UPDATE goal_chat.execution SET status = 'completed', finished_at = now() WHERE id = $1",
    )
    .bind(execution_id)
    .execute(pool)
    .await
    .unwrap();
}

// ───────────────────────────────────────────── HCI-01 创建原子性

#[sqlx::test(migrations = "../../migrations")]
async fn create_goal_chat_yields_complete_workspace(pool: PgPool) {
    let boot = bootstrap_project(
        &pool,
        BootstrapRequest {
            project_code: "GC-S1".to_string(),
            project_name: "gc-s1".to_string(),
            tenant_id: pm_domain::SYSTEM_TENANT,
            team_id: pm_domain::FIXTURE_TEAM,
        },
    )
    .await
    .unwrap();
    seed_dev_off_team_member(&pool).await;

    // ① 创建：不填 Goal/Subject/执行参数，一个请求得到完整工作空间（HCI-01）。
    let (status, body) = create_project_goal_chat(&pool, boot.project_id).await;
    assert_eq!(status, StatusCode::CREATED, "body: {body}");
    let gc = &body["goal_chat"];
    let gc_id: Uuid = gc["id"].as_str().unwrap().parse().unwrap();
    assert_eq!(gc["status"], "active");
    assert_eq!(gc["owner_scope"]["kind"], "project");
    assert_eq!(gc["owner_scope"]["id"], boot.project_id.to_string());

    // ② 详情与列表同形可见。
    let (status, body) = send(&pool, get(&format!("/v1/pm/goal-chats/{gc_id}"))).await;
    assert_eq!(status, StatusCode::OK, "body: {body}");
    assert_eq!(body["goal_chat"]["id"], gc["id"]);

    let (status, body) = send(
        &pool,
        get(&format!(
            "/v1/pm/goal-chats?owner_scope_kind=project&owner_scope_id={}",
            boot.project_id
        )),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["items"].as_array().unwrap().len(), 1);

    // ③ 恰好一个 MainConversation + 恰好一个 Root Subject（提交后即非空）。
    let (status, subjects) = send(&pool, get(&format!("/v1/pm/goal-chats/{gc_id}/subjects"))).await;
    assert_eq!(status, StatusCode::OK);
    let items = subjects["items"].as_array().unwrap();
    assert_eq!(items.len(), 1, "创建后应恰好一个 Root Subject: {subjects}");
    assert!(items[0]["parent_subject_id"].is_null());
    assert!(items[0]["fork_message_id"].is_null());
    let root_subject: Uuid = items[0]["id"].as_str().unwrap().parse().unwrap();
    assert_eq!(root_subject.to_string(), gc["current_subject_id"]);

    // ④ Product scope 同样可建（种子 Product Member + status=normal）。
    let product = seed_product(
        &pool,
        "normal",
        Some((pm_api::auth::DEV_OFF_PRINCIPAL, "member")),
    )
    .await;
    let (status, body) = send(
        &pool,
        post_json(
            "/v1/pm/goal-chats",
            serde_json::json!({"owner_scope": {"kind": "product", "id": product.id.to_string()}}),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "body: {body}");
    assert_eq!(body["goal_chat"]["owner_scope"]["kind"], "product");
}

// ───────────────────────────────────────────── HCI-08 幂等 / 串行

#[sqlx::test(migrations = "../../migrations")]
async fn message_submit_idempotency_conflict_and_serial(pool: PgPool) {
    let boot = bootstrap_project(
        &pool,
        BootstrapRequest {
            project_code: "GC-S1".to_string(),
            project_name: "gc-s1".to_string(),
            tenant_id: pm_domain::SYSTEM_TENANT,
            team_id: pm_domain::FIXTURE_TEAM,
        },
    )
    .await
    .unwrap();
    seed_dev_off_team_member(&pool).await;
    let (_, body) = create_project_goal_chat(&pool, boot.project_id).await;
    let gc_id: Uuid = body["goal_chat"]["id"].as_str().unwrap().parse().unwrap();
    let subject_id: Uuid = body["goal_chat"]["current_subject_id"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();

    let submission = Uuid::new_v4();
    let payload = serde_json::json!({
        "subject_id": subject_id.to_string(),
        "client_submission_id": submission.to_string(),
        "content": "帮我梳理这个想法",
        "metadata": {},
        "attachments": []
    });

    // ① 新提交 201，绑定 queued Execution。
    let (status, body) = send(
        &pool,
        post_json(
            &format!("/v1/pm/goal-chats/{gc_id}/messages"),
            payload.clone(),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "body: {body}");
    let msg1 = &body["message"];
    let exec1 = &body["execution"];
    assert_eq!(msg1["sequence"], 1);
    assert_eq!(msg1["message_kind"], "user");
    assert_eq!(exec1["status"], "queued");
    let msg1_id: Uuid = msg1["id"].as_str().unwrap().parse().unwrap();

    // ② 同 payload 重试 → 200 幂等重放，返回同一 Message/Execution（HCI-08）。
    let (status, body) = send(
        &pool,
        post_json(
            &format!("/v1/pm/goal-chats/{gc_id}/messages"),
            payload.clone(),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "body: {body}");
    assert_eq!(body["message"]["id"], msg1_id.to_string());
    assert_eq!(body["execution"]["id"], exec1["id"]);

    // ③ 同 submission id 不同内容 → 409 冲突，不覆盖原记录。
    let mut conflict = payload.clone();
    conflict["content"] = "被篡改的内容".into();
    let (status, body) = send(
        &pool,
        post_json(&format!("/v1/pm/goal-chats/{gc_id}/messages"), conflict),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "body: {body}");
    assert_eq!(body["message"], "goal_chat_conflict");

    // ④ 活跃 Execution 未终态时新提交 → 409（同 Subject 串行）。
    let mut second = payload.clone();
    second["client_submission_id"] = Uuid::new_v4().to_string().into();
    let (status, body) = send(
        &pool,
        post_json(&format!("/v1/pm/goal-chats/{gc_id}/messages"), second),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "body: {body}");

    // ⑤ worker 替身完成 Execution 后：同 submission id 重放仍 200（原执行已完成），
    //    新 submission id → 201 且 sequence=2。
    let exec1_id: Uuid = exec1["id"].as_str().unwrap().parse().unwrap();
    complete_execution(&pool, exec1_id).await;
    let (status, body) = send(
        &pool,
        post_json(
            &format!("/v1/pm/goal-chats/{gc_id}/messages"),
            payload.clone(),
        ),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::OK,
        "重放在执行完成后仍须返回原结果: {body}"
    );
    assert_eq!(body["execution"]["id"], exec1["id"]);
    assert_eq!(body["execution"]["status"], "completed");

    let mut third = payload.clone();
    third["client_submission_id"] = Uuid::new_v4().to_string().into();
    third["content"] = "第二条".into();
    let (status, body) = send(
        &pool,
        post_json(&format!("/v1/pm/goal-chats/{gc_id}/messages"), third),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "body: {body}");
    assert_eq!(body["message"]["sequence"], 2);

    // ⑥ 非当前 Subject 提交 → 400（写入仅限当前 Subject）。
    let mut wrong = payload.clone();
    wrong["client_submission_id"] = Uuid::new_v4().to_string().into();
    wrong["subject_id"] = Uuid::new_v4().to_string().into();
    let (status, body) = send(
        &pool,
        post_json(&format!("/v1/pm/goal-chats/{gc_id}/messages"), wrong),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "body: {body}");

    // ⑦ 非空附件 Alpha 拒绝（S0 §2 envelope 已含字段，引用校验后续接线）。
    let mut att = payload.clone();
    att["client_submission_id"] = Uuid::new_v4().to_string().into();
    att["attachments"] =
        serde_json::json!([{"id": Uuid::new_v4().to_string(), "media_type": "text/plain"}]);
    let (status, _) = send(
        &pool,
        post_json(&format!("/v1/pm/goal-chats/{gc_id}/messages"), att),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
}

// ───────────────────────────────────────────── HCI-05/06/07 Subject 边界

#[sqlx::test(migrations = "../../migrations")]
async fn subject_fork_visibility_switch_and_fixed_binding(pool: PgPool) {
    let boot = bootstrap_project(
        &pool,
        BootstrapRequest {
            project_code: "GC-S1".to_string(),
            project_name: "gc-s1".to_string(),
            tenant_id: pm_domain::SYSTEM_TENANT,
            team_id: pm_domain::FIXTURE_TEAM,
        },
    )
    .await
    .unwrap();
    seed_dev_off_team_member(&pool).await;
    let (_, body) = create_project_goal_chat(&pool, boot.project_id).await;
    let gc_id: Uuid = body["goal_chat"]["id"].as_str().unwrap().parse().unwrap();
    let root: Uuid = body["goal_chat"]["current_subject_id"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();

    // 三条消息（worker 替身逐条终态化）。
    let mut message_ids = Vec::new();
    for content in ["第一条", "第二条", "第三条"] {
        let payload = serde_json::json!({
            "subject_id": root.to_string(),
            "client_submission_id": Uuid::new_v4().to_string(),
            "content": content,
            "metadata": {},
            "attachments": []
        });
        let (status, body) = send(
            &pool,
            post_json(&format!("/v1/pm/goal-chats/{gc_id}/messages"), payload),
        )
        .await;
        assert_eq!(status, StatusCode::CREATED);
        let exec_id: Uuid = body["execution"]["id"].as_str().unwrap().parse().unwrap();
        complete_execution(&pool, exec_id).await;
        message_ids.push(
            body["message"]["id"]
                .as_str()
                .unwrap()
                .parse::<Uuid>()
                .unwrap(),
        );
    }

    // ① 从 Root 的第二条消息派生子 Subject（HCI-06）。
    let fork_body = serde_json::json!({
        "parent_subject_id": root.to_string(),
        "fork_message_id": message_ids[1].to_string(),
        "title": "替代方向",
        "description": null
    });
    let (status, body) = send(
        &pool,
        post_json(
            &format!("/v1/pm/goal-chats/{gc_id}/subjects"),
            fork_body.clone(),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "body: {body}");
    let child: Uuid = body["subject"]["id"].as_str().unwrap().parse().unwrap();
    assert_eq!(body["subject"]["parent_subject_id"], root.to_string());
    assert_eq!(
        body["subject"]["fork_message_id"],
        message_ids[1].to_string()
    );

    // ② 消息正文只存一份：fork 后总行数不变。
    let total: i64 = sqlx::query_scalar("SELECT count(*) FROM goal_chat.message")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(total, 3, "派生不得复制消息正文");

    // ③ 可见边界：子可见 seq ≤ fork 边界（含），不可见其后（HCI-06 / AC-04）。
    let (status, body) = send(
        &pool,
        get(&format!(
            "/v1/pm/goal-chats/{gc_id}/subjects/{child}/messages"
        )),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let child_seqs: Vec<i64> = body["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| m["sequence"].as_i64().unwrap())
        .collect();
    assert_eq!(child_seqs, vec![1, 2], "子 Subject 可见集错误: {body}");

    let (status, body) = send(
        &pool,
        get(&format!(
            "/v1/pm/goal-chats/{gc_id}/subjects/{root}/messages"
        )),
    )
    .await;
    let root_seqs: Vec<i64> = body["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| m["sequence"].as_i64().unwrap())
        .collect();
    assert_eq!(status, StatusCode::OK);
    assert_eq!(root_seqs, vec![1, 2, 3]);

    // ④ fork 消息不可见于父可见 lineage → 400（第三条在 fork 边界之后）。
    let bad_fork = serde_json::json!({
        "parent_subject_id": child.to_string(),
        "fork_message_id": message_ids[2].to_string(),
        "title": "越界派生"
    });
    let (status, body) = send(
        &pool,
        post_json(&format!("/v1/pm/goal-chats/{gc_id}/subjects"), bad_fork),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "body: {body}");
    assert_eq!(body["message"], "fork_message_not_visible");

    // ⑤ 祖先边界内的派生仍允许（孙 Subject 从子的继承边界处再派生）。
    let grand_fork = serde_json::json!({
        "parent_subject_id": child.to_string(),
        "fork_message_id": message_ids[1].to_string(),
        "title": "孙主题"
    });
    let (status, body) = send(
        &pool,
        post_json(&format!("/v1/pm/goal-chats/{gc_id}/subjects"), grand_fork),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "body: {body}");
    let grand: Uuid = body["subject"]["id"].as_str().unwrap().parse().unwrap();

    // ⑥ 切换回 Root 后提交 → 绑定 Root（HCI-05/07：提交固定于提交时当前 Subject）。
    let (status, _) = send(
        &pool,
        post_json(
            &format!("/v1/pm/goal-chats/{gc_id}/subjects/{root}/select"),
            serde_json::json!({}),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let payload = serde_json::json!({
        "subject_id": root.to_string(),
        "client_submission_id": Uuid::new_v4().to_string(),
        "content": "第四条",
        "metadata": {},
        "attachments": []
    });
    let (status, body) = send(
        &pool,
        post_json(&format!("/v1/pm/goal-chats/{gc_id}/messages"), payload),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "body: {body}");
    assert_eq!(body["message"]["subject_id"], root.to_string());

    // ⑦ Root 前进不改变子/孙的可见边界（上下文隔离）。
    for subject in [child, grand] {
        let (status, body) = send(
            &pool,
            get(&format!(
                "/v1/pm/goal-chats/{gc_id}/subjects/{subject}/messages"
            )),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        let seqs: Vec<i64> = body["items"]
            .as_array()
            .unwrap()
            .iter()
            .map(|m| m["sequence"].as_i64().unwrap())
            .collect();
        assert_eq!(
            seqs,
            vec![1, 2],
            "Subject {subject} 可见集受 fork 边界保护: {body}"
        );
    }

    // ⑧ 分页游标：在可见集上取第一页后 next_cursor=末条 sequence。
    let (status, body) = send(
        &pool,
        get(&format!(
            "/v1/pm/goal-chats/{gc_id}/subjects/{root}/messages?limit=2"
        )),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["items"].as_array().unwrap().len(), 2);
    assert_eq!(body["next_cursor"], 2);

    // ⑨ 不存在的 Subject → 404 不泄露。
    let (status, _) = send(
        &pool,
        get(&format!(
            "/v1/pm/goal-chats/{gc_id}/subjects/{}/messages",
            Uuid::new_v4()
        )),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

// ───────────────────────────────────────────── HCI-23 终态保护（后端基线）

#[sqlx::test(migrations = "../../migrations")]
async fn terminal_goal_chat_rejects_discussion_writes(pool: PgPool) {
    let boot = bootstrap_project(
        &pool,
        BootstrapRequest {
            project_code: "GC-S1".to_string(),
            project_name: "gc-s1".to_string(),
            tenant_id: pm_domain::SYSTEM_TENANT,
            team_id: pm_domain::FIXTURE_TEAM,
        },
    )
    .await
    .unwrap();
    seed_dev_off_team_member(&pool).await;
    let (_, body) = create_project_goal_chat(&pool, boot.project_id).await;
    let gc_id: Uuid = body["goal_chat"]["id"].as_str().unwrap().parse().unwrap();
    let root: Uuid = body["goal_chat"]["current_subject_id"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();
    let payload = serde_json::json!({
        "subject_id": root.to_string(),
        "client_submission_id": Uuid::new_v4().to_string(),
        "content": "取消前最后一条",
        "metadata": {},
        "attachments": []
    });
    let (status, _) = send(
        &pool,
        post_json(&format!("/v1/pm/goal-chats/{gc_id}/messages"), payload),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);

    // 用户取消（S5 提供 REST；此处直接置终态模拟生命周期事务完成）。
    sqlx::query(
        "UPDATE goal_chat.goal_chat SET status = 'cancelled', finished_at = now() \
         WHERE tenant_id = $1 AND id = $2",
    )
    .bind(pm_domain::SYSTEM_TENANT)
    .bind(gc_id)
    .execute(&pool)
    .await
    .unwrap();

    // 终态后：消息/fork/select 一律拒绝（HCI-23；迟到 Worker 由 S2 fencing 保证）。
    let (status, body) = send(
        &pool,
        post_json(
            &format!("/v1/pm/goal-chats/{gc_id}/messages"),
            serde_json::json!({
                "subject_id": root.to_string(),
                "client_submission_id": Uuid::new_v4().to_string(),
                "content": "终态后追加",
                "metadata": {},
                "attachments": []
            }),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "body: {body}");
    assert_eq!(body["message"], "goal_chat_not_active");

    let (status, _) = send(
        &pool,
        post_json(
            &format!("/v1/pm/goal-chats/{gc_id}/subjects"),
            serde_json::json!({
                "parent_subject_id": root.to_string(),
                "fork_message_id": Uuid::new_v4().to_string(),
                "title": "终态后派生"
            }),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);

    let (status, _) = send(
        &pool,
        post_json(
            &format!("/v1/pm/goal-chats/{gc_id}/subjects/{root}/select"),
            serde_json::json!({}),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);

    // 终态后历史与成果仍可读（Cancelled 保留历史）。
    let (status, _) = send(
        &pool,
        get(&format!(
            "/v1/pm/goal-chats/{gc_id}/subjects/{root}/messages"
        )),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
}

// ───────────────────────────────────────────── HCI-21 授权 fail-closed（HTTP 面）

#[sqlx::test(migrations = "../../migrations")]
async fn scope_access_fail_closed(pool: PgPool) {
    let _boot = bootstrap_project(
        &pool,
        BootstrapRequest {
            project_code: "GC-S1".to_string(),
            project_name: "gc-s1".to_string(),
            tenant_id: pm_domain::SYSTEM_TENANT,
            team_id: pm_domain::FIXTURE_TEAM,
        },
    )
    .await
    .unwrap();
    seed_dev_off_team_member(&pool).await;

    // 无 owning-Team 成员资格的 Project scope → 404（不泄露存在性）。
    let (status, body) = create_project_goal_chat(&pool, Uuid::new_v4()).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "body: {body}");
    assert_eq!(body["message"], "owner_scope_not_found");

    // Product 未注册成员 / 生命周期非 normal → 404。
    let product_no_member = seed_product(&pool, "normal", None).await;
    let (status, body) = send(
        &pool,
        post_json(
            "/v1/pm/goal-chats",
            serde_json::json!({"owner_scope": {"kind": "product", "id": product_no_member.id.to_string()}}),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "body: {body}");

    let product_suspended = seed_product(
        &pool,
        "suspended",
        Some((pm_api::auth::DEV_OFF_PRINCIPAL, "owner")),
    )
    .await;
    let (status, _) = send(
        &pool,
        post_json(
            "/v1/pm/goal-chats",
            serde_json::json!({"owner_scope": {"kind": "product", "id": product_suspended.id.to_string()}}),
        ),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::NOT_FOUND,
        "suspended Product 必须 fail-closed"
    );

    // 不存在的 Goal-chat → 404 统一口径。
    let (status, body) = send(&pool, get(&format!("/v1/pm/goal-chats/{}", Uuid::new_v4()))).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(body["message"], "goal_chat_not_found");

    // owner_scope_kind 缺失 → 400。
    let (status, _) = send(&pool, get("/v1/pm/goal-chats")).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
}

// ───────────────────────────────────────────── 授权矩阵（服务层直调）

/// 建合成 principal（kind/is_active 可控）。
async fn seed_principal(pool: &PgPool, kind: &str, is_active: bool) -> Uuid {
    let id = Uuid::new_v4();
    sqlx::query("INSERT INTO core.principal (id, kind, display_name, is_active) VALUES ($1, $2, 'matrix', $3)")
        .bind(id)
        .bind(kind)
        .bind(is_active)
        .execute(pool)
        .await
        .unwrap();
    id
}

async fn acting_of(principal_id: Uuid, auth_mode: &'static str) -> ActingPrincipal<'static> {
    ActingPrincipal {
        tenant_id: pm_domain::SYSTEM_TENANT,
        principal_id,
        auth_mode,
    }
}

#[sqlx::test(migrations = "../../migrations")]
async fn auth_matrix_project_and_product_and_tenant(pool: PgPool) {
    let boot = bootstrap_project(
        &pool,
        BootstrapRequest {
            project_code: "GC-AUTH".to_string(),
            project_name: "gc-auth".to_string(),
            tenant_id: pm_domain::SYSTEM_TENANT,
            team_id: pm_domain::FIXTURE_TEAM,
        },
    )
    .await
    .unwrap();

    // AUTH-01：interactive + owning-Team 有效人类成员 → 允许。
    let human_member = seed_principal(&pool, "human", true).await;
    sqlx::query("INSERT INTO core.team_member (team_id, principal_id, tenant_id, role) VALUES ($1, $2, $3, 'member')")
        .bind(pm_domain::FIXTURE_TEAM)
        .bind(human_member)
        .bind(pm_domain::SYSTEM_TENANT)
        .execute(&pool)
        .await
        .unwrap();
    let acting = acting_of(human_member, "interactive").await;
    let created = goal_chat::create_goal_chat(
        &pool,
        &acting,
        CreateGoalChatRequest {
            collaboration_mode: None,
            owner_scope: OwnerScope::Project(boot.project_id),
        },
    )
    .await
    .unwrap();

    // AUTH-02：api_key 通道不继承 Team-wide；无显式 project_member → 404。
    let machine_human = seed_principal(&pool, "human", true).await;
    let acting = acting_of(machine_human, "api_key").await;
    let err = goal_chat::create_goal_chat(
        &pool,
        &acting,
        CreateGoalChatRequest {
            collaboration_mode: None,
            owner_scope: OwnerScope::Project(boot.project_id),
        },
    )
    .await
    .unwrap_err();
    assert!(
        matches!(err, goal_chat::GoalChatError::NotFound(_)),
        "got: {err:?}"
    );

    // AUTH-02（有显式授权）：显式 project_member 行 → 允许。
    sqlx::query("INSERT INTO core.project_member (tenant_id, project_id, principal_id, role) VALUES ($1, $2, $3, 'member')")
        .bind(pm_domain::SYSTEM_TENANT)
        .bind(boot.project_id)
        .bind(machine_human)
        .execute(&pool)
        .await
        .unwrap();
    goal_chat::create_goal_chat(
        &pool,
        &acting,
        CreateGoalChatRequest {
            collaboration_mode: None,
            owner_scope: OwnerScope::Project(boot.project_id),
        },
    )
    .await
    .unwrap();

    // AUTH-03：非 human principal 即使有显式成员行也拒绝（Goal-chat 仅限 active human）。
    let agent = seed_principal(&pool, "dev_agent", true).await;
    sqlx::query("INSERT INTO core.project_member (tenant_id, project_id, principal_id, role) VALUES ($1, $2, $3, 'member')")
        .bind(pm_domain::SYSTEM_TENANT)
        .bind(boot.project_id)
        .bind(agent)
        .execute(&pool)
        .await
        .unwrap();
    let acting = acting_of(agent, "api_key").await;
    let err = goal_chat::create_goal_chat(
        &pool,
        &acting,
        CreateGoalChatRequest {
            collaboration_mode: None,
            owner_scope: OwnerScope::Project(boot.project_id),
        },
    )
    .await
    .unwrap_err();
    assert!(
        matches!(err, goal_chat::GoalChatError::Forbidden(_)),
        "got: {err:?}"
    );

    // AUTH-03：inactive human 拒绝。
    let inactive = seed_principal(&pool, "human", false).await;
    sqlx::query("INSERT INTO core.team_member (team_id, principal_id, tenant_id, role) VALUES ($1, $2, $3, 'member')")
        .bind(pm_domain::FIXTURE_TEAM)
        .bind(inactive)
        .bind(pm_domain::SYSTEM_TENANT)
        .execute(&pool)
        .await
        .unwrap();
    let acting = acting_of(inactive, "interactive").await;
    let err = goal_chat::load_goal_chat(&pool, &acting, created.id)
        .await
        .unwrap_err();
    assert!(
        matches!(err, goal_chat::GoalChatError::Forbidden(_)),
        "got: {err:?}"
    );

    // Product：api_key 通道即便持有成员行也拒绝（机器通道默认 deny）。
    let product = seed_product(&pool, "normal", Some((machine_human, "owner"))).await;
    let acting = acting_of(machine_human, "api_key").await;
    let err = goal_chat::create_goal_chat(
        &pool,
        &acting,
        CreateGoalChatRequest {
            collaboration_mode: None,
            owner_scope: OwnerScope::Product(product.id),
        },
    )
    .await
    .unwrap_err();
    assert!(
        matches!(err, goal_chat::GoalChatError::Forbidden(_)),
        "got: {err:?}"
    );

    // Product：interactive + 成员行 → 允许。
    let acting = acting_of(machine_human, "interactive").await;
    goal_chat::create_goal_chat(
        &pool,
        &acting,
        CreateGoalChatRequest {
            collaboration_mode: None,
            owner_scope: OwnerScope::Product(product.id),
        },
    )
    .await
    .unwrap();

    // AUTH-05 跨租户：另一租户的 principal 读不到本租户聚合（统一 404）。
    let other_tenant = Uuid::new_v4();
    sqlx::query("INSERT INTO core.tenant (id, provider, external_key, display_name) VALUES ($1, 'test', 'other', 'other')")
        .bind(other_tenant)
        .execute(&pool)
        .await
        .unwrap();
    let outsider = seed_principal(&pool, "human", true).await;
    // 跨租户侧需要自洽夹具：另一租户自己的 Team + 成员行（FIXTURE_TEAM 属
    // SYSTEM_TENANT，跨租户复用会违反 fk_team_member_team_tenant）。
    let other_team = Uuid::new_v4();
    sqlx::query("INSERT INTO core.team (id, tenant_id, name) VALUES ($1, $2, 'other-tenant-team')")
        .bind(other_team)
        .bind(other_tenant)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO core.team_member (team_id, principal_id, tenant_id, role) VALUES ($1, $2, $3, 'owner')")
        .bind(other_team)
        .bind(outsider)
        .bind(other_tenant)
        .execute(&pool)
        .await
        .unwrap();
    let acting = ActingPrincipal {
        tenant_id: other_tenant,
        principal_id: outsider,
        auth_mode: "interactive",
    };
    let err = goal_chat::load_goal_chat(&pool, &acting, created.id)
        .await
        .unwrap_err();
    assert!(
        matches!(
            err,
            goal_chat::GoalChatError::NotFound("goal_chat_not_found")
        ),
        "跨租户读取必须 404 不泄露: {err:?}"
    );

    // fork DTO：跨聚合派生由复合 FK 拒绝（同租户内伪造 parent/fork 不同聚合）。
    let acting = acting_of(human_member, "interactive").await;
    let err = goal_chat::fork_subject(
        &pool,
        &acting,
        created.id,
        ForkSubjectRequest {
            parent_subject_id: Uuid::new_v4(),
            fork_message_id: Uuid::new_v4(),
            title: None,
            description: None,
        },
    )
    .await
    .unwrap_err();
    assert!(matches!(
        err,
        goal_chat::GoalChatError::Validation("parent_subject_not_found")
    ));

    // 消息直调：AppendMessageRequest 正常路径（服务层签名冒烟，幂等已由 HTTP 覆盖）。
    let subject_id = created.current_subject_id;
    let outcome = goal_chat::append_user_message(
        &pool,
        &acting,
        created.id,
        AppendMessageRequest {
            subject_id,
            client_submission_id: Uuid::new_v4(),
            content: "服务层直调".to_string(),
            metadata: serde_json::json!({}),
            attachments: serde_json::json!([]),
        },
    )
    .await
    .unwrap();
    assert_eq!(outcome.message.sequence, 1);
    assert!(!outcome.replay);
    assert_eq!(outcome.execution.status, "queued");
}

// ───────────────────────── 2026-12-22 方案探索语义：多子派生 / 多层边界 / 创建不自动切换
// （HCI-01 后台调整任务 §10-A/B/C；语义来源：dev-ai-om 设计基线 V0.1 §2.3 2026-12-22 补记）

/// 提交一条用户消息并置其 Execution 终态（解除同 Subject 串行约束的替身），
/// 返回 (message_id, sequence)。
async fn submit_and_complete(
    pool: &PgPool,
    gc_id: Uuid,
    subject_id: Uuid,
    content: &str,
) -> (Uuid, i64) {
    let payload = serde_json::json!({
        "subject_id": subject_id.to_string(),
        "client_submission_id": Uuid::new_v4().to_string(),
        "content": content,
        "metadata": {},
        "attachments": []
    });
    let (status, body) = send(
        pool,
        post_json(&format!("/v1/pm/goal-chats/{gc_id}/messages"), payload),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "body: {body}");
    let exec: Uuid = body["execution"]["id"].as_str().unwrap().parse().unwrap();
    complete_execution(pool, exec).await;
    let message_id: Uuid = body["message"]["id"].as_str().unwrap().parse().unwrap();
    (message_id, body["message"]["sequence"].as_i64().unwrap())
}

/// 从 parent 的 fork_message 派生子 Subject，返回新 Subject id。
async fn fork_child(
    pool: &PgPool,
    gc_id: Uuid,
    parent: Uuid,
    fork_message: Uuid,
    title: &str,
) -> Uuid {
    let (status, body) = send(
        pool,
        post_json(
            &format!("/v1/pm/goal-chats/{gc_id}/subjects"),
            serde_json::json!({
                "parent_subject_id": parent.to_string(),
                "fork_message_id": fork_message.to_string(),
                "title": title
            }),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "body: {body}");
    body["subject"]["id"].as_str().unwrap().parse().unwrap()
}

/// 读取聚合根当前 CurrentSubjectId。
async fn current_subject(pool: &PgPool, gc_id: Uuid) -> Uuid {
    let (status, body) = send(pool, get(&format!("/v1/pm/goal-chats/{gc_id}"))).await;
    assert_eq!(status, StatusCode::OK, "body: {body}");
    body["goal_chat"]["current_subject_id"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap()
}

/// 显式切换当前 Subject，并复核响应已指向目标。
async fn select(pool: &PgPool, gc_id: Uuid, subject_id: Uuid) {
    let (status, body) = send(
        pool,
        post_json(
            &format!("/v1/pm/goal-chats/{gc_id}/subjects/{subject_id}/select"),
            serde_json::json!({}),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "body: {body}");
    assert_eq!(
        body["goal_chat"]["current_subject_id"],
        subject_id.to_string()
    );
}

/// 目标 Subject 的可见历史 sequence 列表。
async fn visible_seqs(pool: &PgPool, gc_id: Uuid, subject_id: Uuid) -> Vec<i64> {
    let (status, body) = send(
        pool,
        get(&format!(
            "/v1/pm/goal-chats/{gc_id}/subjects/{subject_id}/messages"
        )),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "body: {body}");
    body["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| m["sequence"].as_i64().unwrap())
        .collect()
}

/// A：一个 Parent 派生多个 Child、Child 继续派生；B：ForkMessageId 含边界 +
/// 兄弟互不可见 + 多层逐层截断；C：创建不自动切换、切换独立、切换后上下文对应。
#[sqlx::test(migrations = "../../migrations")]
async fn fork_multi_child_multilevel_visibility_no_autoswitch(pool: PgPool) {
    let boot = bootstrap_project(
        &pool,
        BootstrapRequest {
            project_code: "GC-S1X".to_string(),
            project_name: "gc-s1x".to_string(),
            tenant_id: pm_domain::SYSTEM_TENANT,
            team_id: pm_domain::FIXTURE_TEAM,
        },
    )
    .await
    .unwrap();
    seed_dev_off_team_member(&pool).await;
    let (_, body) = create_project_goal_chat(&pool, boot.project_id).await;
    let gc_id: Uuid = body["goal_chat"]["id"].as_str().unwrap().parse().unwrap();
    let root: Uuid = body["goal_chat"]["current_subject_id"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();

    // Parent（Root）自身消息 M1..M4。
    let mut m = Vec::new();
    for content in ["M1", "M2", "M3", "M4"] {
        let (id, seq) = submit_and_complete(&pool, gc_id, root, content).await;
        assert_eq!(seq, m.len() as i64 + 1);
        m.push(id);
    }

    // A-1：同一 Parent 派生两个 Child（A@M2、B@M3）——多候选方案方向。
    let child_a = fork_child(&pool, gc_id, root, m[1], "方向A").await;
    let child_b = fork_child(&pool, gc_id, root, m[2], "方向B").await;
    assert_ne!(child_a, child_b);

    // C-1：每次创建 Child 成功后 CurrentSubjectId 不变（不得隐式切换）。
    assert_eq!(
        current_subject(&pool, gc_id).await,
        root,
        "派生不得自动切换"
    );

    // A-2：两个 Child 均已持久化，且 ParentSubjectId/ForkMessageId 保存正确。
    let (status, body) = send(&pool, get(&format!("/v1/pm/goal-chats/{gc_id}/subjects"))).await;
    assert_eq!(status, StatusCode::OK, "body: {body}");
    let subjects = body["items"].as_array().unwrap();
    assert_eq!(subjects.len(), 3, "Root + 2 Child 应全部持久化: {body}");
    for subject in subjects {
        let id: Uuid = subject["id"].as_str().unwrap().parse().unwrap();
        let parent: Option<Uuid> = subject["parent_subject_id"]
            .as_str()
            .map(|v| v.parse().unwrap());
        let fork: Option<Uuid> = subject["fork_message_id"]
            .as_str()
            .map(|v| v.parse().unwrap());
        if id == root {
            assert_eq!(parent, None, "Root 无父节点");
            assert_eq!(fork, None);
        } else {
            assert_eq!(parent, Some(root), "派生 Subject 必须成对记录 Parent");
            assert_eq!(
                fork,
                if id == child_a {
                    Some(m[1])
                } else {
                    Some(m[2])
                },
                "派生 Subject 必须成对记录 ForkMessageId"
            );
        }
    }

    // B-1：继承边界含 ForkMessageId 本身（A@M2 → [1,2]；B@M3 → [1,2,3]）。
    select(&pool, gc_id, child_a).await;
    assert_eq!(visible_seqs(&pool, gc_id, child_a).await, vec![1, 2]);
    select(&pool, gc_id, child_b).await;
    assert_eq!(visible_seqs(&pool, gc_id, child_b).await, vec![1, 2, 3]);

    // A-3：Child A 派生后的自身后续消息（同 Subject 串行已由替身解除）。
    select(&pool, gc_id, child_a).await;
    let (ma1, seq5) = submit_and_complete(&pool, gc_id, child_a, "MA1").await;
    assert_eq!(seq5, 5);
    let (_ma2, seq6) = submit_and_complete(&pool, gc_id, child_a, "MA2").await;
    assert_eq!(seq6, 6);

    // B-2：兄弟隔离——B 不可见 A 的后续；Root 不受 Child 后续影响。
    select(&pool, gc_id, child_b).await;
    assert_eq!(visible_seqs(&pool, gc_id, child_b).await, vec![1, 2, 3]);
    assert_eq!(visible_seqs(&pool, gc_id, child_a).await, vec![1, 2, 5, 6]);
    assert_eq!(visible_seqs(&pool, gc_id, root).await, vec![1, 2, 3, 4]);

    // B-3：多层派生以祖先**自身**消息（MA1）为 fork 点——每层 ForkMessageId
    // 边界独立生效（孙可见 [1,2,5]，不可见 MA2=6 与更早边界外的 3、4）。
    let grand = fork_child(&pool, gc_id, child_a, ma1, "方向A-1").await;
    select(&pool, gc_id, grand).await;
    assert_eq!(visible_seqs(&pool, gc_id, grand).await, vec![1, 2, 5]);

    // B-4：B 的后续消息对 A / 孙不可见（跨分支隔离）。
    select(&pool, gc_id, child_b).await;
    let (mb1, seq7) = submit_and_complete(&pool, gc_id, child_b, "MB1").await;
    assert_eq!(seq7, 7);
    assert_eq!(visible_seqs(&pool, gc_id, child_a).await, vec![1, 2, 5, 6]);
    assert_eq!(visible_seqs(&pool, gc_id, grand).await, vec![1, 2, 5]);

    // B-5：跨分支越界 fork → 400（MB1 不在 A 的可见 lineage 内）。
    let (status, body) = send(
        &pool,
        post_json(
            &format!("/v1/pm/goal-chats/{gc_id}/subjects"),
            serde_json::json!({
                "parent_subject_id": child_a.to_string(),
                "fork_message_id": mb1.to_string(),
                "title": "越界派生"
            }),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "body: {body}");
    assert_eq!(body["message"], "fork_message_not_visible");

    // C-2：切换后消息历史与 Workspace 数据对应目标 Subject；Root 不被污染。
    select(&pool, gc_id, root).await;
    assert_eq!(current_subject(&pool, gc_id).await, root);
    assert_eq!(visible_seqs(&pool, gc_id, root).await, vec![1, 2, 3, 4]);
    let (status, ws_root) = send(
        &pool,
        get(&format!(
            "/v1/pm/goal-chats/{gc_id}/subjects/{root}/workspace"
        )),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(ws_root["outputs"].as_array().unwrap().len(), 0);
    assert!(ws_root["cognition"].is_null());

    select(&pool, gc_id, child_a).await;
    assert_eq!(visible_seqs(&pool, gc_id, child_a).await, vec![1, 2, 5, 6]);
    let (status, ws_a) = send(
        &pool,
        get(&format!(
            "/v1/pm/goal-chats/{gc_id}/subjects/{child_a}/workspace"
        )),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(ws_a["outputs"].as_array().unwrap().len(), 0);
    assert!(ws_a["cognition"].is_null());
}
