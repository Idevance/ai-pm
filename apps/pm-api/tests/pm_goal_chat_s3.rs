//! HCI-01 Goal-chat S3 测试：Goal 生命周期（HCI-03/04）、Output 保留与
//! provenance（HCI-09..13 / OUT-05/06 / AC-35）、编排层（stub 模型）。

use axum::body::{to_bytes, Body};
use axum::http::{Request, StatusCode};
use pm_api::routes::router_with_feed_and_knowledge;
use pm_application::bootstrap::{bootstrap_project, BootstrapRequest};
use pm_application::goal_chat::execution;
use pm_application::goal_chat::orchestration::{
    parse_envelope, run_execution, ModelFailure, ModelMeta, ModelTurn, RunOutcome, TeamReplyModel,
};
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

fn put_json(uri: &str, body: serde_json::Value) -> Request<Body> {
    Request::builder()
        .method("PUT")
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

async fn fixture(pool: &PgPool, code: &str) -> (Uuid, Uuid) {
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
    assert_eq!(status, StatusCode::CREATED);
    let gc: Uuid = body["goal_chat"]["id"].as_str().unwrap().parse().unwrap();
    let (subject_status, subject_body) = send(
        pool,
        post_json(
            &format!("/v1/pm/goal-chats/{gc}/subjects"),
            serde_json::json!({"title": "S3 test subject"}),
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

// ─────────────────────────────── Goal 生命周期（HCI-03/04）

#[sqlx::test(migrations = "../../migrations")]
async fn goal_confirm_and_reopen_on_edit(pool: PgPool) {
    let (gc, _subject) = fixture(&pool, "GC-S3-GOAL").await;

    // ① 创建 → Pending。
    let (status, body) = send(
        &pool,
        post_json(
            &format!("/v1/pm/goal-chats/{gc}/goals"),
            serde_json::json!({"title": "统一登录", "expected_outcome": "单点登录可用"}),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "body: {body}");
    let goal: Uuid = body["goal"]["id"].as_str().unwrap().parse().unwrap();
    assert_eq!(body["goal"]["status"], "pending");

    // ② 显式确认 → Confirmed（唯一确认通道）。
    let (status, body) = send(
        &pool,
        post_json(
            &format!("/v1/pm/goal-chats/{gc}/goals/{goal}/confirm"),
            serde_json::json!({}),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "body: {body}");
    assert_eq!(body["goal"]["status"], "confirmed");

    // ③ 重复确认幂等。
    let (status, body) = send(
        &pool,
        post_json(
            &format!("/v1/pm/goal-chats/{gc}/goals/{goal}/confirm"),
            serde_json::json!({}),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["goal"]["status"], "confirmed");

    // ④ 修改已确认 Goal → 回到 Pending 且 revision+1（HCI-04）。
    let (status, body) = send(
        &pool,
        put_json(
            &format!("/v1/pm/goal-chats/{gc}/goals/{goal}"),
            serde_json::json!({"title": "统一登录（修订）"}),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "body: {body}");
    assert_eq!(body["goal"]["status"], "pending");
    assert_eq!(body["goal"]["revision"], 2);
    assert_eq!(body["goal"]["title"], "统一登录（修订）");

    // ⑤ 不存在的 Goal → 404。
    let (status, _) = send(
        &pool,
        post_json(
            &format!("/v1/pm/goal-chats/{gc}/goals/{}/confirm", Uuid::new_v4()),
            serde_json::json!({}),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

// ─────────────────────────────── Output 保留与 provenance（HCI-09..13）

#[sqlx::test(migrations = "../../migrations")]
async fn output_retention_provenance_and_workspace_isolation(pool: PgPool) {
    let (gc, root) = fixture(&pool, "GC-S3-OUT").await;
    let (m1, exec1) = submit(&pool, gc, root, "讨论结论一").await;
    sqlx::query("UPDATE goal_chat.execution SET status='completed', finished_at=now() WHERE id=$1")
        .bind(exec1)
        .execute(&pool)
        .await
        .unwrap();

    // 派生 Subject B；V0.4 不隐式继承 m1。
    let (status, body) = send(
        &pool,
        post_json(
            &format!("/v1/pm/goal-chats/{gc}/subjects"),
            serde_json::json!({
                "derived_from_subject_id": root.to_string(),
                "title": "派生主题 B"
            }),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let subject_b: Uuid = body["subject"]["id"].as_str().unwrap().parse().unwrap();

    // ① 用户显式创建 Output（未保留）——不在 Workspace 成果列表（HCI-09/11）。
    let (status, body) = send(
        &pool,
        post_json(
            &format!("/v1/pm/goal-chats/{gc}/outputs"),
            serde_json::json!({
                "source_subject_id": root.to_string(),
                "source_message_ids": [m1.to_string()],
                "title": "结论一",
                "content": "讨论形成的结论内容",
                "maturity": "draft"
            }),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "body: {body}");
    let output: Uuid = body["output"]["id"].as_str().unwrap().parse().unwrap();
    assert!(body["output"]["retained_at"].is_null());
    assert_eq!(body["output"]["sources"][0], m1.to_string());

    let (status, ws) = send(
        &pool,
        get(&format!("/v1/pm/goal-chats/{gc}/subjects/{root}/workspace")),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        ws["outputs"].as_array().unwrap().len(),
        0,
        "未保留 Output 不入成果列表"
    );

    // ② 显式保留 → 进入当前 Subject Workspace（HCI-10/11）。
    let (status, body) = send(
        &pool,
        post_json(
            &format!("/v1/pm/goal-chats/{gc}/outputs/{output}/retain"),
            serde_json::json!({}),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "body: {body}");
    assert!(!body["output"]["retained_at"].is_null());

    let (status, ws) = send(
        &pool,
        get(&format!("/v1/pm/goal-chats/{gc}/subjects/{root}/workspace")),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(ws["outputs"].as_array().unwrap().len(), 1);
    assert_eq!(ws["outputs"][0]["title"], "结论一");

    // ③ AC-35：同 Goal-chat 其他 Subject 的成果不自动进入 B 的 Workspace。
    let (status, ws_b) = send(
        &pool,
        get(&format!(
            "/v1/pm/goal-chats/{gc}/subjects/{subject_b}/workspace"
        )),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(ws_b["outputs"].as_array().unwrap().len(), 0);

    // ④ 编辑内容不改 provenance（HCI-13/OUT-06）：PUT 只带内容字段。
    let (status, body) = send(
        &pool,
        put_json(
            &format!("/v1/pm/goal-chats/{gc}/outputs/{output}"),
            serde_json::json!({"title": "结论一（修订）", "content": "修订后的内容"}),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "body: {body}");
    assert_eq!(body["output"]["source_subject_id"], root.to_string());
    assert_eq!(body["output"]["sources"][0], m1.to_string());
    assert_eq!(body["output"]["revision"], 2);

    // ⑤ OUT-05：来源消息不在来源 Subject lineage → 拒绝。
    let (m2, _exec2) = submit(&pool, gc, root, "第二条消息（B 不可见）").await;
    let (status, body) = send(
        &pool,
        post_json(
            &format!("/v1/pm/goal-chats/{gc}/outputs"),
            serde_json::json!({
                "source_subject_id": subject_b.to_string(),
                "source_message_ids": [m2.to_string()],
                "title": "越界来源",
                "content": "x"
            }),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "body: {body}");
    assert_eq!(body["message"], "output_source_message_not_visible");

    // ⑥ 越界 Output 不会被创建（拒绝路径零写入）。
    let total: i64 = sqlx::query_scalar("SELECT count(*) FROM goal_chat.output")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(total, 1);
}

// ─────────────────────────────── 编排层（stub 模型）

struct StubModel {
    response: Option<String>,
    failure: Option<ModelFailure>,
}

#[async_trait::async_trait]
impl TeamReplyModel for StubModel {
    async fn complete(
        &self,
        _turns: Vec<ModelTurn>,
        _timeout: std::time::Duration,
    ) -> Result<pm_application::goal_chat::orchestration::ModelCompletion, ModelFailure> {
        if let Some(f) = &self.failure {
            return Err(f.clone());
        }
        Ok(pm_application::goal_chat::orchestration::ModelCompletion {
            content: self.response.clone().unwrap_or_default(),
            usage_prompt_tokens: None,
            usage_completion_tokens: None,
        })
    }
}

fn stub_meta() -> ModelMeta {
    ModelMeta {
        provider_name: "stub".to_string(),
        model_name: "stub-model".to_string(),
        timeout: std::time::Duration::from_secs(30),
    }
}

#[sqlx::test(migrations = "../../migrations")]
async fn orchestration_completes_reply_retain_and_digest(pool: PgPool) {
    let (gc, subject) = fixture(&pool, "GC-S3-ORCH").await;
    let (msg_id, exec_id) = submit(&pool, gc, subject, "用户明确提出：保留这个结论").await;

    let mut claimed = execution::claim_next(&pool, "worker-test", 8)
        .await
        .unwrap();
    assert_eq!(claimed.len(), 1);
    let claimed = claimed.pop().unwrap();
    assert_eq!(claimed.execution_id, exec_id);

    let envelope = serde_json::json!({
        "reply": "团队已整理结论并按要求保留。",
        "goal_proposals": [{"title": "候选目标", "description": null, "background": null, "expected_outcome": null}],
        "subject_suggestions": [],
        "output_drafts": [],
        "workspace_digest": {"objects": [{"domain": "test", "key": "k1", "title": "对象一", "summary": "摘要", "detail": "完整内容", "authoritative": null}], "notes": null}
    });
    let retain_action = serde_json::json!({
        "title": "用户要求保留的结论",
        "content": "被保留的内容",
        "maturity": "confirmed",
        "source_message_ids": [msg_id.to_string()]
    });
    let mut model_payload = envelope.clone();
    model_payload["retain_action"] = retain_action;
    let model = StubModel {
        response: Some(serde_json::to_string(&model_payload).unwrap()),
        failure: None,
    };

    let outcome = run_execution(&pool, &claimed, &stub_meta(), &model)
        .await
        .unwrap();
    assert_eq!(outcome, RunOutcome::Completed);

    // ① 最终回复唯一且 metadata 携带结构化 envelope（提案不入持久对象——HCI-09）。
    let reply_count: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM goal_chat.message WHERE message_kind = 'team_reply'",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(reply_count, 1);
    let (metadata,): (serde_json::Value,) =
        sqlx::query_as("SELECT metadata FROM goal_chat.message WHERE message_kind = 'team_reply'")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(
        metadata["goal_chat_envelope"]["goal_proposals"][0]["title"],
        "候选目标"
    );

    // ② retain_action → Output 已创建且已保留（AC-19）。
    let (title, retained): (String, Option<chrono::DateTime<chrono::Utc>>) =
        sqlx::query_as("SELECT title, retained_at FROM goal_chat.output")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(title, "用户要求保留的结论");
    assert!(retained.is_some());
    let src_count: i64 = sqlx::query_scalar("SELECT count(*) FROM goal_chat.output_source")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(src_count, 1, "来源关系随保留动作建立");

    // ③ workspace_digest → Subject 工作认知更新（HCI-24；不触碰权威对象）。
    let (digest,): (Option<serde_json::Value>,) =
        sqlx::query_as("SELECT cognition_digest FROM goal_chat.subject WHERE id = $1")
            .bind(subject)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(digest.unwrap()["objects"][0]["key"], "k1");

    // ④ Context Manifest 留痕（call_no=1）。
    let call_no: i32 = sqlx::query_scalar(
        "SELECT call_no FROM goal_chat.context_manifest WHERE execution_id = $1",
    )
    .bind(exec_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(call_no, 1);

    // ⑤ Execution completed。
    let (status,): (String,) =
        sqlx::query_as("SELECT status FROM goal_chat.execution WHERE id = $1")
            .bind(exec_id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(status, "completed");
}

#[sqlx::test(migrations = "../../migrations")]
async fn orchestration_failure_classification(pool: PgPool) {
    let (gc, subject) = fixture(&pool, "GC-S3-FAIL").await;
    let (_msg, exec_id) = submit(&pool, gc, subject, "触发超时").await;
    let claimed = execution::claim_next(&pool, "worker-test", 8)
        .await
        .unwrap()
        .pop()
        .unwrap();
    let meta = stub_meta();

    // ① Timeout → 可重试：回 queued + 退避 + failure_code。
    let timeout_model = StubModel {
        response: None,
        failure: Some(ModelFailure::Timeout),
    };
    let outcome = run_execution(&pool, &claimed, &meta, &timeout_model)
        .await
        .unwrap();
    assert_eq!(outcome, RunOutcome::Requeued);
    let (status, code): (String, Option<String>) =
        sqlx::query_as("SELECT status, failure_code FROM goal_chat.execution WHERE id = $1")
            .bind(exec_id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(status, "queued");
    assert_eq!(code.as_deref(), Some("provider_transient_timeout"));

    // ② 确定性拒绝 → 终态 failed。
    sqlx::query(
        "UPDATE goal_chat.execution SET available_at = now() - interval '1 second' WHERE id = $1",
    )
    .bind(exec_id)
    .execute(&pool)
    .await
    .unwrap();
    let claimed2 = execution::claim_next(&pool, "worker-test", 8)
        .await
        .unwrap()
        .pop()
        .unwrap();
    assert_eq!(claimed2.claim_generation, 2);
    let def_model = StubModel {
        response: None,
        failure: Some(ModelFailure::Definitive(
            "upstream returned HTTP 403".to_string(),
        )),
    };
    let outcome = run_execution(&pool, &claimed2, &meta, &def_model)
        .await
        .unwrap();
    assert_eq!(outcome, RunOutcome::Failed);
    let (status, finished): (String, Option<chrono::DateTime<chrono::Utc>>) =
        sqlx::query_as("SELECT status, finished_at FROM goal_chat.execution WHERE id = $1")
            .bind(exec_id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(status, "failed");
    assert!(finished.is_some());

    // ③ 非 JSON 模型输出 fail-open 为纯文本回复（HCI-02 仍满足）；
    //    failed 是终态，Subject 解除串行，可直接提交下一条。
    let (_m3, exec3) = submit(&pool, gc, subject, "再来一条").await;
    let claimed3 = execution::claim_next(&pool, "worker-test", 8)
        .await
        .unwrap()
        .pop()
        .unwrap();
    assert_eq!(claimed3.execution_id, exec3);
    let plain = StubModel {
        response: Some("这是普通文本回复，不是 JSON。".to_string()),
        failure: None,
    };
    let outcome = run_execution(&pool, &claimed3, &meta, &plain)
        .await
        .unwrap();
    assert_eq!(outcome, RunOutcome::Completed);
    let (content, md): (String, serde_json::Value) = sqlx::query_as(
        "SELECT content, metadata FROM goal_chat.message \
         WHERE execution_id = $1 AND message_kind = 'team_reply'",
    )
    .bind(exec3)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert!(content.contains("普通文本回复"));
    assert_eq!(md["goal_chat_envelope"], serde_json::json!({}));
}

#[test]
fn envelope_fallback_shape() {
    let e = parse_envelope("not json", Uuid::new_v4());
    assert_eq!(e.reply, "not json");
    assert_eq!(e.structured, serde_json::json!({}));
    assert!(e.retain_action.is_none());
    assert!(e.cognition_digest.is_none());
}

// ───────────────── 2026-12-22 语义对齐：Goal 字段允许为空（任务 §6/§10-F）

/// F：Goal 四个内容字段允许为空（全空创建）；显式确认 → Confirmed；
/// 修改已确认 Goal → 回到 Pending（全量替换语义下未填字段回到 null）。
#[sqlx::test(migrations = "../../migrations")]
async fn goal_all_fields_nullable_and_confirm_cycle(pool: PgPool) {
    let (gc, _subject) = fixture(&pool, "GC-S3-GOALNULL").await;

    // ① 全空字段创建 → Pending，四字段均为 null。
    let (status, body) = send(
        &pool,
        post_json(
            &format!("/v1/pm/goal-chats/{gc}/goals"),
            serde_json::json!({}),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "body: {body}");
    let goal: Uuid = body["goal"]["id"].as_str().unwrap().parse().unwrap();
    assert_eq!(body["goal"]["status"], "pending");
    for field in ["title", "description", "background", "expected_outcome"] {
        assert!(body["goal"][field].is_null(), "{field} 应允许为空: {body}");
    }

    // ② 显式确认 → Confirmed（唯一确认通道；与 Subject 创建确认无关）。
    let (status, body) = send(
        &pool,
        post_json(
            &format!("/v1/pm/goal-chats/{gc}/goals/{goal}/confirm"),
            serde_json::json!({}),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "body: {body}");
    assert_eq!(body["goal"]["status"], "confirmed");

    // ③ 修改已确认 Goal → 同一请求回到 Pending；未填字段回到 null。
    let (status, body) = send(
        &pool,
        put_json(
            &format!("/v1/pm/goal-chats/{gc}/goals/{goal}"),
            serde_json::json!({"title": "只填标题"}),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "body: {body}");
    assert_eq!(body["goal"]["status"], "pending");
    assert_eq!(body["goal"]["title"], "只填标题");
    assert!(body["goal"]["description"].is_null());
    assert!(body["goal"]["background"].is_null());
    assert!(body["goal"]["expected_outcome"].is_null());
}
