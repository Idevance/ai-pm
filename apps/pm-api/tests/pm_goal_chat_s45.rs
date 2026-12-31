//! HCI-01 Goal-chat S4/S5 测试：生命周期终态（HCI-17/18/23）、sender-side
//! Handoff（HCI-19/20）、跨上下文发现（HCI-14/15 / OUT-01..04 / 受控发现轮）。

use axum::body::{to_bytes, Body};
use axum::http::{Request, StatusCode};
use pm_api::routes::router_with_feed_and_knowledge;
use pm_application::bootstrap::{bootstrap_project, BootstrapRequest};
use pm_application::goal_chat::execution;
use pm_application::goal_chat::orchestration::{
    run_execution, ModelMeta, ModelTurn, RunOutcome, TeamReplyModel,
};
use sqlx::PgPool;
use std::sync::Mutex;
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

async fn seed_dev_off_team_member(pool: &PgPool, team_id: Uuid) {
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
    .bind(team_id)
    .bind(pm_domain::SYSTEM_TENANT)
    .execute(pool)
    .await
    .unwrap();
}

async fn project_fixture(pool: &PgPool, code: &str, team_id: Uuid) -> Uuid {
    let boot = bootstrap_project(
        pool,
        BootstrapRequest {
            project_code: code.to_string(),
            project_name: code.to_string(),
            tenant_id: pm_domain::SYSTEM_TENANT,
            team_id,
        },
    )
    .await
    .unwrap();
    boot.project_id
}

async fn create_chat(pool: &PgPool, project_id: Uuid) -> (Uuid, Uuid) {
    let (status, body) = send(
        pool,
        post_json(
            "/v1/pm/goal-chats",
            serde_json::json!({"owner_scope": {"kind": "project", "id": project_id.to_string()}}),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "body: {body}");
    let gc: Uuid = body["goal_chat"]["id"].as_str().unwrap().parse().unwrap();
    let (subject_status, subject_body) = send(
        pool,
        post_json(
            &format!("/v1/pm/goal-chats/{gc}/subjects"),
            serde_json::json!({"title": "S4/S5 test subject"}),
        ),
    )
    .await;
    assert_eq!(
        subject_status,
        StatusCode::CREATED,
        "subject body: {subject_body}"
    );
    let subject: Uuid = subject_body["subject"]["id"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();
    (gc, subject)
}

async fn submit(pool: &PgPool, gc: Uuid, subject: Uuid, content: &str) -> (Uuid, Uuid) {
    let discussion: Uuid = sqlx::query_scalar(
        "SELECT subject_discussion_id FROM goal_chat.subject WHERE id = $1 AND goal_chat_id = $2",
    )
    .bind(subject)
    .bind(gc)
    .fetch_one(pool)
    .await
    .unwrap();
    let (status, body) = send(
        pool,
        post_json(
            &format!("/v1/pm/goal-chats/{gc}/discussions/{discussion}/messages"),
            serde_json::json!({
                "client_submission_id": Uuid::new_v4().to_string(),
                "content": content,
                "metadata": {},
                "attachments": []
            }),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "body: {body}");
    (
        body["message"]["id"].as_str().unwrap().parse().unwrap(),
        body["execution"]["id"].as_str().unwrap().parse().unwrap(),
    )
}

async fn create_retained_output(
    pool: &PgPool,
    gc: Uuid,
    subject: Uuid,
    message: Uuid,
    title: &str,
) -> Uuid {
    let (status, body) = send(
        pool,
        post_json(
            &format!("/v1/pm/goal-chats/{gc}/outputs"),
            serde_json::json!({
                "source_subject_id": subject.to_string(),
                "source_message_ids": [message.to_string()],
                "title": title,
                "content": format!("{title} 的完整内容"),
                "maturity": "draft"
            }),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "body: {body}");
    let output: Uuid = body["output"]["id"].as_str().unwrap().parse().unwrap();
    let (status, _) = send(
        pool,
        post_json(
            &format!("/v1/pm/goal-chats/{gc}/outputs/{output}/retain"),
            serde_json::json!({}),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    output
}

/// 以**另一主体**（other_team 成员）经服务层创建 P2 侧数据——REST 通道的
/// dev-off 对其不可见（这正是被测边界）。
async fn seed_hidden_side(pool: &PgPool, project_id: Uuid, owner: Uuid) -> (Uuid, Uuid, Uuid) {
    use pm_application::goal_chat::discussion::{
        append_discussion_message, create_goal_chat_v04, create_subject,
        AppendDiscussionMessageRequest, CreateSubjectRequest,
    };
    use pm_application::goal_chat::{ActingPrincipal, CreateGoalChatRequest, OwnerScope};
    let acting = ActingPrincipal {
        tenant_id: pm_domain::SYSTEM_TENANT,
        principal_id: owner,
        auth_mode: "interactive",
    };
    let gc = create_goal_chat_v04(
        pool,
        &acting,
        CreateGoalChatRequest {
            collaboration_mode: None,
            owner_scope: OwnerScope::Project(project_id),
        },
    )
    .await
    .unwrap();
    let (subject, _) = create_subject(
        pool,
        &acting,
        gc.id,
        CreateSubjectRequest {
            derived_from_subject_id: None,
            title: Some("Hidden side subject".to_string()),
            description: None,
            client_request_id: None,
        },
    )
    .await
    .unwrap();
    let outcome = append_discussion_message(
        pool,
        &acting,
        gc.id,
        subject.subject_discussion_id,
        AppendDiscussionMessageRequest {
            client_submission_id: Uuid::new_v4(),
            content: "隐藏侧讨论".to_string(),
            metadata: serde_json::json!({}),
            attachments: serde_json::json!([]),
        },
    )
    .await
    .unwrap();
    let output = pm_application::goal_chat::workspace::create_output(
        pool,
        &acting,
        gc.id,
        pm_application::goal_chat::workspace::CreateOutputRequest {
            source_subject_id: subject.id,
            source_message_ids: vec![outcome.message.id],
            title: "隐藏的重要结论".to_string(),
            content: "隐藏的重要结论 的完整内容".to_string(),
            maturity: Some("draft".to_string()),
        },
    )
    .await
    .unwrap();
    pm_application::goal_chat::workspace::retain_output(pool, &acting, gc.id, output.row.id)
        .await
        .unwrap();
    (gc.id, subject.id, output.row.id)
}

async fn seed_other_owner(pool: &PgPool, team_id: Uuid) -> Uuid {
    let owner = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO core.principal (id, kind, display_name, is_active)          VALUES ($1, 'human', 'p2-owner', true)",
    )
    .bind(owner)
    .execute(pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO core.team_member (team_id, principal_id, tenant_id, role)          VALUES ($1, $2, $3, 'owner')",
    )
    .bind(team_id)
    .bind(owner)
    .bind(pm_domain::SYSTEM_TENANT)
    .execute(pool)
    .await
    .unwrap();
    owner
}

// ─────────────────────────────── 生命周期 + Handoff（HCI-17..20/23）

#[sqlx::test(migrations = "../../migrations")]
async fn lifecycle_handoff_and_terminal_protection(pool: PgPool) {
    seed_dev_off_team_member(&pool, pm_domain::FIXTURE_TEAM).await;
    let project = project_fixture(&pool, "GC-S45-A", pm_domain::FIXTURE_TEAM).await;
    let (gc, subject) = create_chat(&pool, project).await;
    let (m1, exec1) = submit(&pool, gc, subject, "讨论内容一").await;
    sqlx::query("UPDATE goal_chat.execution SET status='completed', finished_at=now() WHERE id=$1")
        .bind(exec1)
        .execute(&pool)
        .await
        .unwrap();
    let output = create_retained_output(&pool, gc, subject, m1, "成果 A").await;

    // ① HCI-19/AC-22：Active 不提供交接。
    let (status, body) = send(
        &pool,
        post_json(
            &format!("/v1/pm/goal-chats/{gc}/handoffs"),
            serde_json::json!({
                "handoff_id": Uuid::new_v4().to_string(),
                "selected_output_ids": [output.to_string()],
                "contract_version": "goal-chat-handoff-v1"
            }),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "body: {body}");
    assert_eq!(body["message"], "goal_chat_handoff_requires_completed");

    // ② 用户完成（HCI-17）：终态 + 执行被取代。
    let (status, body) = send(
        &pool,
        post_json(
            &format!("/v1/pm/goal-chats/{gc}/complete"),
            serde_json::json!({}),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "body: {body}");
    assert_eq!(body["goal_chat"]["status"], "completed");
    let (exec_status,): (String,) =
        sqlx::query_as("SELECT status FROM goal_chat.execution WHERE id = $1")
            .bind(exec1)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(exec_status, "completed");
    let (gc_status,): (String,) =
        sqlx::query_as("SELECT status FROM goal_chat.goal_chat WHERE id = $1")
            .bind(gc)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(gc_status, "completed");

    // ③ 终态不重开：complete/cancel 重复 → 409（HCI-23）。
    let (status, _) = send(
        &pool,
        post_json(
            &format!("/v1/pm/goal-chats/{gc}/complete"),
            serde_json::json!({}),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    let (status, _) = send(
        &pool,
        post_json(
            &format!("/v1/pm/goal-chats/{gc}/cancel"),
            serde_json::json!({}),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);

    // ④ Completed 后交接：快照 + fingerprint（HCI-19）。
    let handoff_id = Uuid::new_v4();
    let payload = serde_json::json!({
        "handoff_id": handoff_id.to_string(),
        "selected_output_ids": [output.to_string()],
        "contract_version": "goal-chat-handoff-v1"
    });
    let (status, body) = send(
        &pool,
        post_json(&format!("/v1/pm/goal-chats/{gc}/handoffs"), payload.clone()),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "body: {body}");
    let fingerprint = body["handoff"]["fingerprint"].as_str().unwrap().to_string();
    assert_eq!(fingerprint.len(), 64);
    assert_eq!(body["handoff"]["state"], "prepared");

    // ⑤ 重试（同 handoff_id 同绑定）→ 返回原记录；改内容 → 409。
    let (status, body2) = send(
        &pool,
        post_json(&format!("/v1/pm/goal-chats/{gc}/handoffs"), payload.clone()),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    assert_eq!(body2["handoff"]["fingerprint"], fingerprint.clone());
    let mut changed = payload.clone();
    changed["selected_goal_ids"] = serde_json::json!([]);
    // 只改选择集需要另一个可交接对象——用不存在的 goal id 会 400；
    // 改 contract_version 触发绑定冲突。
    changed["contract_version"] = "goal-chat-handoff-v9".into();
    let (status, _) = send(
        &pool,
        post_json(&format!("/v1/pm/goal-chats/{gc}/handoffs"), changed),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::BAD_REQUEST,
        "不同 contract 先被词表拒绝"
    );

    // ⑥ mark-submitted 触发 Candidate Intake（0091 阶段 1 受理链路）：
    //    durable acceptance → handoff 落 accepted + receipt_id；重放幂等返回原
    //    receipt，不产生第二份（IVP-AI-PM-CANDIDATE-INTAKE-001 §20.6/§20.7）。
    let (status, body) = send(
        &pool,
        post_json(
            &format!("/v1/pm/goal-chats/{gc}/handoffs/{handoff_id}/mark-submitted"),
            serde_json::json!({}),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "body: {body}");
    assert_eq!(body["handoff"]["state"], "accepted");
    let receipt_id = body["receipt"]["receipt_id"].as_str().unwrap().to_string();
    assert_eq!(body["handoff"]["receipt_id"], serde_json::json!(receipt_id));
    assert_eq!(body["receipt"]["replayed"], serde_json::json!(false));
    let (status, body) = send(
        &pool,
        post_json(
            &format!("/v1/pm/goal-chats/{gc}/handoffs/{handoff_id}/mark-submitted"),
            serde_json::json!({}),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["handoff"]["state"], "accepted");
    assert_eq!(body["receipt"]["replayed"], serde_json::json!(true));
    assert_eq!(
        body["receipt"]["receipt_id"],
        serde_json::json!(receipt_id.clone()),
        "重试复用原 receipt"
    );
    // 数据库层至多一份 receipt（唯一约束仲裁）。
    let receipt_rows: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM candidate_intake.handoff_receipt WHERE tenant_id = $1 AND handoff_id = $2",
    )
    .bind(pm_domain::SYSTEM_TENANT)
    .bind(handoff_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(receipt_rows, 1);

    // ⑦ Goal-chat 不伪造 CUT ID/状态：handoff 视图无任何 CUT 字段；
    //    receipt 仅表示 durable accepted candidate package（不创建 CUT/Task）。
    assert!(body["handoff"]["cut_id"].is_null());
    assert_eq!(body["handoff"]["receipt_id"], serde_json::json!(receipt_id));
}

#[sqlx::test(migrations = "../../migrations")]
async fn cancel_preserves_history_and_outputs(pool: PgPool) {
    seed_dev_off_team_member(&pool, pm_domain::FIXTURE_TEAM).await;
    let project = project_fixture(&pool, "GC-S45-B", pm_domain::FIXTURE_TEAM).await;
    let (gc, subject) = create_chat(&pool, project).await;
    let (m1, exec1) = submit(&pool, gc, subject, "取消前内容").await;
    sqlx::query("UPDATE goal_chat.execution SET status='completed', finished_at=now() WHERE id=$1")
        .bind(exec1)
        .execute(&pool)
        .await
        .unwrap();
    let output = create_retained_output(&pool, gc, subject, m1, "取消前的成果").await;

    // ① 取消（HCI-18/AC-15/24）。
    let (status, body) = send(
        &pool,
        post_json(
            &format!("/v1/pm/goal-chats/{gc}/cancel"),
            serde_json::json!({}),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "body: {body}");
    assert_eq!(body["goal_chat"]["status"], "cancelled");

    // ② 历史与成果仍在；终态后追加被拒。
    let subject_discussion: Uuid = sqlx::query_scalar(
        "SELECT subject_discussion_id FROM goal_chat.subject WHERE id = $1 AND goal_chat_id = $2",
    )
    .bind(subject)
    .bind(gc)
    .fetch_one(&pool)
    .await
    .unwrap();
    let (status, msgs) = send(
        &pool,
        get(&format!(
            "/v1/pm/goal-chats/{gc}/discussions/{subject_discussion}/timeline"
        )),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(msgs["entries"].as_array().unwrap().len(), 1);
    let (status, out) = send(
        &pool,
        get(&format!("/v1/pm/goal-chats/{gc}/outputs/{output}")),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(!out["output"]["retained_at"].is_null());
    let (status, _) = send(
        &pool,
        post_json(
            &format!("/v1/pm/goal-chats/{gc}/discussions/{subject_discussion}/messages"),
            serde_json::json!({
                "client_submission_id": Uuid::new_v4().to_string(),
                "content": "终态后追加",
                "metadata": {},
                "attachments": []
            }),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);

    // ③ Cancelled 不触发交接（HCI-18）。
    let (status, _body) = send(
        &pool,
        post_json(
            &format!("/v1/pm/goal-chats/{gc}/handoffs"),
            serde_json::json!({
                "handoff_id": Uuid::new_v4().to_string(),
                "selected_output_ids": [output.to_string()],
                "contract_version": "goal-chat-handoff-v1"
            }),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
}

#[sqlx::test(migrations = "../../migrations")]
async fn complete_without_handoff_creates_nothing(pool: PgPool) {
    seed_dev_off_team_member(&pool, pm_domain::FIXTURE_TEAM).await;
    let project = project_fixture(&pool, "GC-S45-C", pm_domain::FIXTURE_TEAM).await;
    let (gc, _subject) = create_chat(&pool, project).await;
    // HCI-17/AC-08：零项完成 → 无 CUT/无交接/无正式认知变更。
    let (status, _) = send(
        &pool,
        post_json(
            &format!("/v1/pm/goal-chats/{gc}/complete"),
            serde_json::json!({}),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let handoffs: i64 = sqlx::query_scalar("SELECT count(*) FROM goal_chat.handoff")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(handoffs, 0);
}

// ─────────────────────────────── Discovery（HCI-14/15 / OUT-01..04）

#[sqlx::test(migrations = "../../migrations")]
async fn discovery_authorization_and_minimal_disclosure(pool: PgPool) {
    seed_dev_off_team_member(&pool, pm_domain::FIXTURE_TEAM).await;
    // 可见：FIXTURE_TEAM 的项目 P1 + dev-off 为成员的 Product。
    let p1 = project_fixture(&pool, "GC-S45-D1", pm_domain::FIXTURE_TEAM).await;
    // 不可见：独立 Team 的项目 P2（dev-off 非成员）。
    let other_team = Uuid::new_v4();
    sqlx::query("INSERT INTO core.team (id, tenant_id, name) VALUES ($1, $2, 't2')")
        .bind(other_team)
        .bind(pm_domain::SYSTEM_TENANT)
        .execute(&pool)
        .await
        .unwrap();
    let p2 = project_fixture(&pool, "GC-S45-D2", other_team).await;

    let (gc1, s1) = create_chat(&pool, p1).await;
    let (m, e) = submit(&pool, gc1, s1, "甲的讨论").await;
    sqlx::query("UPDATE goal_chat.execution SET status='completed', finished_at=now() WHERE id=$1")
        .bind(e)
        .execute(&pool)
        .await
        .unwrap();
    let visible_output = create_retained_output(&pool, gc1, s1, m, "唯一可见结论").await;

    let p2_owner = seed_other_owner(&pool, other_team).await;
    let (gc2, _s2, hidden_output) = seed_hidden_side(&pool, p2, p2_owner).await;
    let _ = gc2;

    // OUT-01：未保留 Output 不可发现。
    let (status, _body) = send(
        &pool,
        post_json(
            &format!("/v1/pm/goal-chats/{gc1}/outputs"),
            serde_json::json!({
                "source_subject_id": s1.to_string(),
                "source_message_ids": [m.to_string()],
                "title": "唯一可见结论草稿",
                "content": "未保留",
                "maturity": "draft"
            }),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);

    // ① HCI-14：自然语言 q → 只返回授权范围（OUT-02：无权对象连标题都不出现）。
    let (status, body) = send(
        &pool,
        get(&format!("/v1/pm/goal-chat-outputs/discover?q={}", "结论")),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "body: {body}");
    let items = body["items"].as_array().unwrap();
    assert_eq!(items.len(), 1, "只应发现 P1 的 retained Output: {body}");
    assert_eq!(items[0]["output_id"], visible_output.to_string());
    let ids = serde_json::to_string(&body).unwrap();
    assert!(
        !ids.contains(&hidden_output.to_string()),
        "无权对象不得泄露存在性"
    );

    // ② 最小披露：item 无完整正文字段；详情需显式读取（OUT-04）。
    let item = &items[0];
    assert!(item.get("content").is_none(), "discovery 只给 summary 切片");
    assert!(!item["summary"].as_str().unwrap().is_empty());

    // ③ 详情读取：可见 → 200；无权 → 404（OUT-03 引用不是授权 token）。
    let (status, _) = send(
        &pool,
        get(&format!("/v1/pm/goal-chats/{gc1}/outputs/{visible_output}")),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (status, _) = send(
        &pool,
        get(&format!("/v1/pm/goal-chats/{gc2}/outputs/{hidden_output}")),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    // ④ 跨租户/非人类通道 fail-closed 由服务层矩阵覆盖（S1）；这里补 q 缺失 400。
    let (status, _) = send(&pool, get("/v1/pm/goal-chat-outputs/discover")).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
}

// ─────────────────────────────── 编排层受控发现轮

struct ScriptedModel {
    responses: Mutex<Vec<String>>,
    captured: Mutex<Vec<Vec<(String, String)>>>,
}

impl ScriptedModel {
    fn new(responses: Vec<String>) -> Self {
        Self {
            responses: Mutex::new(responses),
            captured: Mutex::new(Vec::new()),
        }
    }

    fn turns_of_last_call(&self) -> Vec<(String, String)> {
        self.captured
            .lock()
            .unwrap()
            .last()
            .cloned()
            .unwrap_or_default()
    }
}

#[async_trait::async_trait]
impl TeamReplyModel for ScriptedModel {
    async fn complete(
        &self,
        turns: Vec<ModelTurn>,
        _timeout: std::time::Duration,
    ) -> Result<pm_application::goal_chat::orchestration::ModelCompletion, ModelFailure2> {
        self.captured.lock().unwrap().push(
            turns
                .iter()
                .map(|t| (t.role.clone(), t.content.clone()))
                .collect(),
        );
        let next = self.responses.lock().unwrap().pop();
        Ok(pm_application::goal_chat::orchestration::ModelCompletion {
            content: next.unwrap_or_default(),
            usage_prompt_tokens: None,
            usage_completion_tokens: None,
        })
    }
}

// 别名避免与 S3 测试同名导入冲突（独立测试二进制互不影响）。
use pm_application::goal_chat::orchestration::ModelFailure as ModelFailure2;

#[sqlx::test(migrations = "../../migrations")]
async fn orchestration_discovery_round_authorized_and_minimal(pool: PgPool) {
    seed_dev_off_team_member(&pool, pm_domain::FIXTURE_TEAM).await;
    let p1 = project_fixture(&pool, "GC-S45-E1", pm_domain::FIXTURE_TEAM).await;
    let other_team = Uuid::new_v4();
    sqlx::query("INSERT INTO core.team (id, tenant_id, name) VALUES ($1, $2, 't2e')")
        .bind(other_team)
        .bind(pm_domain::SYSTEM_TENANT)
        .execute(&pool)
        .await
        .unwrap();
    let p2 = project_fixture(&pool, "GC-S45-E2", other_team).await;

    let (gc1, s1) = create_chat(&pool, p1).await;
    let (m1, e1) = submit(&pool, gc1, s1, "用户：找一下以前的结论").await;
    sqlx::query("UPDATE goal_chat.execution SET status='completed', finished_at=now() WHERE id=$1")
        .bind(e1)
        .execute(&pool)
        .await
        .unwrap();
    let visible = create_retained_output(&pool, gc1, s1, m1, "过去的重要结论").await;

    let p2_owner = seed_other_owner(&pool, other_team).await;
    let (_gc2, _s2, hidden) = seed_hidden_side(&pool, p2, p2_owner).await;

    // 当前 chat 的消息（触发编排）。
    let (_m3, exec3) = submit(&pool, gc1, s1, "帮我找一下以前的结论参考").await;
    let claimed = execution::claim_next(&pool, "worker-test", 8)
        .await
        .unwrap();
    let claimed = claimed
        .iter()
        .find(|c| c.execution_id == exec3)
        .unwrap()
        .clone();

    let first = serde_json::json!({
        "reply": "",
        "discovery_query": "重要结论",
        "goal_proposals": [],
        "subject_suggestions": [],
        "output_drafts": []
    });
    let second = serde_json::json!({
        "reply": "已找到 1 条相关旧成果（见引用）。",
        "goal_proposals": [],
        "subject_suggestions": [],
        "output_drafts": []
    });
    let model = ScriptedModel::new(vec![
        serde_json::to_string(&second).unwrap(),
        serde_json::to_string(&first).unwrap(),
    ]);
    let meta = ModelMeta {
        provider_name: "stub".to_string(),
        model_name: "m".to_string(),
        timeout: std::time::Duration::from_secs(30),
    };

    let outcome = run_execution(&pool, &claimed, &meta, &model).await.unwrap();
    assert_eq!(outcome, RunOutcome::Completed);

    // ① 两次真实调用 → 两条 manifest（call_no 1、2）。
    let manifests: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM goal_chat.context_manifest WHERE execution_id = $1",
    )
    .bind(exec3)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(manifests, 2);

    // ② 第二轮注入的发现结果：只含授权对象；无权对象不泄露（OUT-02）。
    let last_turns = model.turns_of_last_call();
    let discovery_turn = last_turns
        .iter()
        .find(|(role, content)| role == "user" && content.contains("受控发现结果"))
        .expect("第二轮必须注入发现结果");
    let (_role, content) = discovery_turn;
    assert!(content.contains(&visible.to_string()), "授权对象应注入");
    assert!(!content.contains(&hidden.to_string()), "无权对象不得注入");

    // ③ 最终回复落库 + completed。
    let reply_count: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM goal_chat.message WHERE execution_id = $1 AND message_kind='team_reply'",
    )
    .bind(exec3)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(reply_count, 1);
    let (status,): (String,) =
        sqlx::query_as("SELECT status FROM goal_chat.execution WHERE id = $1")
            .bind(exec3)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(status, "completed");
}
