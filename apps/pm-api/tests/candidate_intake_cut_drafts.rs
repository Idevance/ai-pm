//! Candidate Intake 阶段 2 HTTP 集成测试：Handoff Receipt → CUT 草案与确认入口。
//!
//! 覆盖：
//! - 受理与 CUT 生成解耦：mark-submitted 成功后 receipt accepted；CUT 生成
//!   模型未配置（503）/上游失败（502）不写库、不回滚 receipt，可重试；
//! - GET/POST `/v1/pm/goal-chats/{gc}/handoffs/{handoff_id}/cut-drafts` 状态机
//!   `not_generated → generated`；生成结果为既有 CUT（status=draft，不自动确认
//!   冻结分发）；0 条结果同样视为 `generated`；
//! - 幂等：已生成后重复 POST 不再调用模型、不产生重复 CUT、不重复审计；
//! - 未受理 handoff → 409 `candidate_intake_receipt_not_accepted`；
//! - 跨租户/不可见 → 404；Project/Product 两种 OwnerScope 均可生成；
//! - 用户通过既有 `POST /v1/pm/cuts/{cut_id}/confirm` 逐条确认（仅确认的那条）。

use axum::body::{to_bytes, Body};
use axum::http::{Request, StatusCode};
use axum::Router;
use pm_api::cut_generation::{
    CutDraftGenerator, DraftSpec, GenerateError, GenerationInput, HandoffDraftInput,
};
use pm_api::routes::router_with_cut_generator;
use pm_application::bootstrap::{bootstrap_project, BootstrapRequest};
use serde_json::{json, Value};
use sqlx::PgPool;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use tower::ServiceExt;
use uuid::Uuid;

mod common;

#[derive(Clone)]
enum Behavior {
    Ok(Vec<DraftSpec>),
    NotConfigured,
    Upstream,
}

struct ScriptedCutGenerator {
    behavior: Mutex<Behavior>,
    handoff_calls: AtomicUsize,
    generic_calls: AtomicUsize,
}

impl ScriptedCutGenerator {
    fn new(behavior: Behavior) -> Arc<Self> {
        Arc::new(Self {
            behavior: Mutex::new(behavior),
            handoff_calls: AtomicUsize::new(0),
            generic_calls: AtomicUsize::new(0),
        })
    }

    fn set(&self, behavior: Behavior) {
        *self.behavior.lock().unwrap() = behavior;
    }

    fn handoff_calls(&self) -> usize {
        self.handoff_calls.load(Ordering::SeqCst)
    }
}

#[async_trait::async_trait]
impl CutDraftGenerator for ScriptedCutGenerator {
    async fn generate(&self, _input: GenerationInput) -> Result<Vec<DraftSpec>, GenerateError> {
        self.generic_calls.fetch_add(1, Ordering::SeqCst);
        Ok(Vec::new())
    }

    async fn generate_handoff_drafts(
        &self,
        _input: HandoffDraftInput,
    ) -> Result<Vec<DraftSpec>, GenerateError> {
        self.handoff_calls.fetch_add(1, Ordering::SeqCst);
        match self.behavior.lock().unwrap().clone() {
            Behavior::Ok(drafts) => Ok(drafts),
            Behavior::NotConfigured => Err(GenerateError::NotConfigured("no model".to_string())),
            Behavior::Upstream => Err(GenerateError::Upstream("upstream down".to_string())),
        }
    }
}

fn spec(title: &str) -> DraftSpec {
    DraftSpec {
        title: title.to_string(),
        summary: format!("{title} 摘要"),
        statement: format!("{title} 陈述正文"),
    }
}

fn post_json(uri: &str, body: Value) -> Request<Body> {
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

async fn send(
    pool: &PgPool,
    generator: &Arc<ScriptedCutGenerator>,
    request: Request<Body>,
) -> (StatusCode, Value) {
    let app: Router = router_with_cut_generator(pool.clone(), generator.clone());
    let res = app.oneshot(request).await.unwrap();
    let status = res.status();
    let bytes = to_bytes(res.into_body(), usize::MAX).await.unwrap();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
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

async fn project_fixture(pool: &PgPool, code: &str) -> Uuid {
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
    boot.project_id
}

async fn product_fixture(pool: &PgPool, name: &str) -> Uuid {
    let key = format!(
        "P2-{}",
        Uuid::new_v4().simple().to_string()[..8].to_uppercase()
    );
    let product_id: Uuid = sqlx::query_scalar(
        "INSERT INTO core.product (tenant_id, team_id, name, key, status) \
         VALUES ($1, $2, $3, $4, 'normal') RETURNING id",
    )
    .bind(pm_domain::SYSTEM_TENANT)
    .bind(pm_domain::FIXTURE_TEAM)
    .bind(name)
    .bind(key)
    .fetch_one(pool)
    .await
    .unwrap();
    // Goal-chat 创建门需要 product_member（role owner/member）；dev-off 同时是
    // FIXTURE_TEAM 成员（Candidate Intake/阶段 2 的 owning-Team 规则）。
    sqlx::query(
        "INSERT INTO core.product_member (product_id, principal_id, tenant_id, role) \
         VALUES ($1, $2, $3, 'owner')",
    )
    .bind(product_id)
    .bind(pm_api::auth::DEV_OFF_PRINCIPAL)
    .bind(pm_domain::SYSTEM_TENANT)
    .execute(pool)
    .await
    .unwrap();
    product_id
}

async fn create_chat(
    pool: &PgPool,
    generator: &Arc<ScriptedCutGenerator>,
    scope_kind: &str,
    scope_id: Uuid,
) -> Uuid {
    let (status, body) = send(
        pool,
        generator,
        post_json(
            "/v1/pm/goal-chats",
            json!({"owner_scope": {"kind": scope_kind, "id": scope_id.to_string()}}),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "chat body: {body}");
    body["goal_chat"]["id"].as_str().unwrap().parse().unwrap()
}

/// 经真实 HTTP 流程造出一份 accepted handoff（Completed Goal-chat + retained
/// Output + handoff + mark-submitted），返回 (gc, handoff_id, receipt_id)。
async fn setup_accepted_handoff(
    pool: &PgPool,
    generator: &Arc<ScriptedCutGenerator>,
    scope_kind: &str,
    scope_id: Uuid,
) -> (Uuid, Uuid, String) {
    let gc = create_chat(pool, generator, scope_kind, scope_id).await;
    let (status, body) = send(
        pool,
        generator,
        post_json(
            &format!("/v1/pm/goal-chats/{gc}/subjects"),
            json!({"title": "Phase2 subject"}),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "subject body: {body}");
    let subject: Uuid = body["subject"]["id"].as_str().unwrap().parse().unwrap();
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
        generator,
        post_json(
            &format!("/v1/pm/goal-chats/{gc}/discussions/{discussion}/messages"),
            json!({
                "client_submission_id": Uuid::new_v4().to_string(),
                "content": "阶段 2 讨论内容",
                "metadata": {},
                "attachments": []
            }),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "message body: {body}");
    let message: Uuid = body["message"]["id"].as_str().unwrap().parse().unwrap();
    let execution: Uuid = body["execution"]["id"].as_str().unwrap().parse().unwrap();
    sqlx::query(
        "UPDATE goal_chat.execution SET status = 'completed', finished_at = now() WHERE id = $1",
    )
    .bind(execution)
    .execute(pool)
    .await
    .unwrap();
    let (status, body) = send(
        pool,
        generator,
        post_json(
            &format!("/v1/pm/goal-chats/{gc}/outputs"),
            json!({
                "source_subject_id": subject.to_string(),
                "source_message_ids": [message.to_string()],
                "title": "阶段 2 成果",
                "content": "阶段 2 成果内容",
                "maturity": "draft"
            }),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "output body: {body}");
    let output: Uuid = body["output"]["id"].as_str().unwrap().parse().unwrap();
    let (status, _) = send(
        pool,
        generator,
        post_json(
            &format!("/v1/pm/goal-chats/{gc}/outputs/{output}/retain"),
            json!({}),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (status, body) = send(
        pool,
        generator,
        post_json(&format!("/v1/pm/goal-chats/{gc}/complete"), json!({})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "complete body: {body}");
    let handoff_id = Uuid::new_v4();
    let (status, body) = send(
        pool,
        generator,
        post_json(
            &format!("/v1/pm/goal-chats/{gc}/handoffs"),
            json!({
                "handoff_id": handoff_id.to_string(),
                "selected_output_ids": [output.to_string()],
                "contract_version": "goal-chat-handoff-v1"
            }),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "handoff body: {body}");
    let (status, body) = send(
        pool,
        generator,
        post_json(
            &format!("/v1/pm/goal-chats/{gc}/handoffs/{handoff_id}/mark-submitted"),
            json!({}),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "mark-submitted body: {body}");
    assert_eq!(body["handoff"]["state"], "accepted");
    let receipt_id = body["receipt"]["receipt_id"].as_str().unwrap().to_string();
    (gc, handoff_id, receipt_id)
}

fn drafts_uri(gc: Uuid, handoff_id: Uuid) -> String {
    format!("/v1/pm/goal-chats/{gc}/handoffs/{handoff_id}/cut-drafts")
}

async fn tenant_cut_count(pool: &PgPool, tenant: Uuid) -> i64 {
    sqlx::query_scalar("SELECT count(*) FROM cognition.cut WHERE tenant_id = $1")
        .bind(tenant)
        .fetch_one(pool)
        .await
        .unwrap()
}

async fn batch_rows(pool: &PgPool) -> i64 {
    sqlx::query_scalar("SELECT count(*) FROM candidate_intake.cut_draft_batch")
        .fetch_one(pool)
        .await
        .unwrap()
}

async fn generation_audit_rows(pool: &PgPool) -> i64 {
    sqlx::query_scalar(
        "SELECT count(*) FROM governance.audit_log \
          WHERE action = 'goal_chat_candidate_intake_cut_drafts_generated' \
            AND target_type = 'candidate_intake_cut_draft_batch'",
    )
    .fetch_one(pool)
    .await
    .unwrap()
}

async fn tenant_generation_audit_rows(pool: &PgPool, tenant: Uuid) -> i64 {
    sqlx::query_scalar(
        "SELECT count(*) FROM governance.tenant_audit_log \
          WHERE tenant_id = $1 AND action = 'goal_chat_candidate_intake_cut_drafts_generated' \
            AND target_type = 'candidate_intake_cut_draft_batch'",
    )
    .bind(tenant)
    .fetch_one(pool)
    .await
    .unwrap()
}

async fn receipt_rows_for_handoff(pool: &PgPool, tenant: Uuid, handoff_id: Uuid) -> i64 {
    sqlx::query_scalar(
        "SELECT count(*) FROM candidate_intake.handoff_receipt \
          WHERE tenant_id = $1 AND handoff_id = $2",
    )
    .bind(tenant)
    .bind(handoff_id)
    .fetch_one(pool)
    .await
    .unwrap()
}

// ───────────────────────────────────────────── 解耦 / 失败重试 / 幂等 / 逐条确认

#[sqlx::test(migrations = "../../migrations")]
async fn generation_failure_does_not_block_acceptance_and_retry_succeeds(pool: PgPool) {
    common::ensure_knowledge_env();
    seed_dev_off_team_member(&pool, pm_domain::FIXTURE_TEAM).await;
    let project = project_fixture(&pool, "CI-P2-HTTP-A").await;
    let generator = ScriptedCutGenerator::new(Behavior::Ok(vec![spec("草案一"), spec("草案二")]));
    let (gc, handoff_id, receipt_id) =
        setup_accepted_handoff(&pool, &generator, "project", project).await;

    // 尚未生成：GET 返回 not_generated + receipt 元信息。
    let (status, body) = send(&pool, &generator, get(&drafts_uri(gc, handoff_id))).await;
    assert_eq!(status, StatusCode::OK, "GET body: {body}");
    assert_eq!(body["generation"]["state"], "not_generated");
    assert_eq!(body["items"], json!([]));
    assert_eq!(body["receipt"]["receipt_id"], json!(receipt_id));
    assert_eq!(body["receipt"]["handoff_id"], json!(handoff_id.to_string()));
    assert_eq!(body["receipt"]["goal_chat_id"], json!(gc.to_string()));
    assert_eq!(body["receipt"]["owner_scope_kind"], "project");
    assert_eq!(
        body["receipt"]["owner_scope_id"],
        json!(project.to_string())
    );

    // ① 模型未配置 → 503；receipt 保持 accepted、不写任何批次/CUT/审计、可重试。
    generator.set(Behavior::NotConfigured);
    let (status, body) = send(
        &pool,
        &generator,
        post_json(&drafts_uri(gc, handoff_id), json!({})),
    )
    .await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "body: {body}");
    let (hstate, receipt_ref): (String, Option<Uuid>) = sqlx::query_as(
        "SELECT state, receipt_id FROM goal_chat.handoff \
          WHERE tenant_id = $1 AND goal_chat_id = $2 AND handoff_id = $3",
    )
    .bind(pm_domain::SYSTEM_TENANT)
    .bind(gc)
    .bind(handoff_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(hstate, "accepted", "CUT 生成失败不得回滚已受理 handoff");
    assert_eq!(receipt_ref.unwrap().to_string(), receipt_id);
    assert_eq!(batch_rows(&pool).await, 0);
    assert_eq!(tenant_cut_count(&pool, pm_domain::SYSTEM_TENANT).await, 0);
    assert_eq!(generation_audit_rows(&pool).await, 0);
    let (status, body) = send(&pool, &generator, get(&drafts_uri(gc, handoff_id))).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["generation"]["state"], "not_generated");
    assert_eq!(body["items"], json!([]));

    // ② 上游失败 → 502；同样不写库、可重试。
    generator.set(Behavior::Upstream);
    let (status, body) = send(
        &pool,
        &generator,
        post_json(&drafts_uri(gc, handoff_id), json!({})),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_GATEWAY, "body: {body}");
    assert_eq!(batch_rows(&pool).await, 0);
    assert_eq!(tenant_cut_count(&pool, pm_domain::SYSTEM_TENANT).await, 0);
    assert_eq!(
        receipt_rows_for_handoff(&pool, pm_domain::SYSTEM_TENANT, handoff_id).await,
        1
    );

    // ③ 重试成功：生成 2 条 draft（不自动确认/冻结/分发）。
    generator.set(Behavior::Ok(vec![spec("草案一"), spec("草案二")]));
    let (status, body) = send(
        &pool,
        &generator,
        post_json(&drafts_uri(gc, handoff_id), json!({})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "body: {body}");
    assert_eq!(body["generation"]["state"], "generated");
    assert!(body["generation"]["generated_at"].is_string());
    let items = body["items"].as_array().unwrap();
    assert_eq!(items.len(), 2);
    for (idx, item) in items.iter().enumerate() {
        assert_eq!(item["title"], json!(format!("草案{}", ["一", "二"][idx])));
        assert_eq!(item["status"], "draft");
        assert_eq!(item["source_kind"], "candidate_intake_handoff");
        assert_eq!(item["draft_revision"], 1);
        assert!(item["confirmed_at"].is_null());
        assert!(item["frozen_at"].is_null());
        assert!(item["frozen_payload"].is_null());
        assert_eq!(item["source_ref"]["receipt_id"], json!(receipt_id));
        assert_eq!(
            item["source_ref"]["handoff_id"],
            json!(handoff_id.to_string())
        );
        assert_eq!(item["source_ref"]["goal_chat_id"], json!(gc.to_string()));
        assert_eq!(item["source_ref"]["owner_scope_kind"], "project");
        assert_eq!(
            item["source_ref"]["owner_scope_id"],
            json!(project.to_string())
        );
        // payload 引用 handoff 来源（AMP-1 既有形状）。
        assert_eq!(
            item["payload"]["source"]["kind"],
            "candidate_intake_handoff"
        );
        assert_eq!(
            item["payload"]["source"]["ref"]["receipt_id"],
            json!(receipt_id)
        );
    }
    let calls_after_generation = generator.handoff_calls();
    assert_eq!(calls_after_generation, 3, "1 次 503 + 1 次 502 + 1 次成功");
    assert_eq!(batch_rows(&pool).await, 1);
    assert_eq!(tenant_cut_count(&pool, pm_domain::SYSTEM_TENANT).await, 2);
    assert_eq!(generation_audit_rows(&pool).await, 1);

    // ④ 重复 POST 幂等：返回同一批 CUT，不再调用模型、不新建 CUT、不重复审计。
    let first_ids: Vec<String> = items
        .iter()
        .map(|i| i["id"].as_str().unwrap().to_string())
        .collect();
    let (status, again) = send(
        &pool,
        &generator,
        post_json(&drafts_uri(gc, handoff_id), json!({})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "body: {again}");
    assert_eq!(again["generation"]["state"], "generated");
    let again_ids: Vec<String> = again["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|i| i["id"].as_str().unwrap().to_string())
        .collect();
    assert_eq!(again_ids, first_ids);
    assert_eq!(
        generator.handoff_calls(),
        calls_after_generation,
        "已生成后不得再次调用模型"
    );
    assert_eq!(batch_rows(&pool).await, 1);
    assert_eq!(tenant_cut_count(&pool, pm_domain::SYSTEM_TENANT).await, 2);
    assert_eq!(generation_audit_rows(&pool).await, 1);
    assert_eq!(
        receipt_rows_for_handoff(&pool, pm_domain::SYSTEM_TENANT, handoff_id).await,
        1
    );

    // ⑤ 用户通过既有 CUT 确认流程逐条确认：只确认第 1 条，第 2 条仍为 draft。
    let (status, confirmed) = send(
        &pool,
        &generator,
        post_json(&format!("/v1/pm/cuts/{}/confirm", first_ids[0]), json!({})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "confirm body: {confirmed}");
    assert_eq!(confirmed["status"], "confirmed");
    assert_eq!(confirmed["frozen_payload"]["cut_id"], json!(first_ids[0]));
    let second_status: String =
        sqlx::query_scalar("SELECT status FROM cognition.cut WHERE id = $1")
            .bind(first_ids[1].parse::<Uuid>().unwrap())
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(second_status, "draft", "不得自动确认其他草案");
}

#[sqlx::test(migrations = "../../migrations")]
async fn zero_results_reported_as_generated_and_not_regenerated(pool: PgPool) {
    common::ensure_knowledge_env();
    seed_dev_off_team_member(&pool, pm_domain::FIXTURE_TEAM).await;
    let project = project_fixture(&pool, "CI-P2-HTTP-B").await;
    let generator = ScriptedCutGenerator::new(Behavior::Ok(Vec::new()));
    let (gc, handoff_id, _receipt_id) =
        setup_accepted_handoff(&pool, &generator, "project", project).await;

    let (status, body) = send(
        &pool,
        &generator,
        post_json(&drafts_uri(gc, handoff_id), json!({})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "body: {body}");
    assert_eq!(body["generation"]["state"], "generated");
    assert_eq!(body["items"], json!([]));
    assert_eq!(generator.handoff_calls(), 1);
    assert_eq!(batch_rows(&pool).await, 1);
    assert_eq!(tenant_cut_count(&pool, pm_domain::SYSTEM_TENANT).await, 0);
    assert_eq!(generation_audit_rows(&pool).await, 1);

    // 已生成（0 条）后重复 POST：不调用模型，仍返回 generated + 空 items。
    let (status, again) = send(
        &pool,
        &generator,
        post_json(&drafts_uri(gc, handoff_id), json!({})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "body: {again}");
    assert_eq!(again["generation"]["state"], "generated");
    assert_eq!(again["items"], json!([]));
    assert_eq!(generator.handoff_calls(), 1);
    assert_eq!(batch_rows(&pool).await, 1);
    assert_eq!(tenant_cut_count(&pool, pm_domain::SYSTEM_TENANT).await, 0);

    // GET 同样读到 generated + 空 items。
    let (status, body) = send(&pool, &generator, get(&drafts_uri(gc, handoff_id))).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["generation"]["state"], "generated");
    assert_eq!(body["items"], json!([]));
}

// ───────────────────────────────────────────── 未受理 409 / 不可见 404 / Product scope

#[sqlx::test(migrations = "../../migrations")]
async fn unaccepted_handoff_rejected_409(pool: PgPool) {
    common::ensure_knowledge_env();
    seed_dev_off_team_member(&pool, pm_domain::FIXTURE_TEAM).await;
    let project = project_fixture(&pool, "CI-P2-HTTP-C").await;
    let generator = ScriptedCutGenerator::new(Behavior::Ok(vec![spec("不应生成")]));
    let gc = create_chat(&pool, &generator, "project", project).await;
    // 直接经 SQL 造一个 prepared handoff（未 mark-submitted）走不通真实流程的
    // 全部步骤，这里复用完整流程但在 mark-submitted 前停下。
    let (status, body) = send(
        &pool,
        &generator,
        post_json(
            &format!("/v1/pm/goal-chats/{gc}/subjects"),
            json!({"title": "Unaccepted subject"}),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    let subject: Uuid = body["subject"]["id"].as_str().unwrap().parse().unwrap();
    let discussion: Uuid = sqlx::query_scalar(
        "SELECT subject_discussion_id FROM goal_chat.subject WHERE id = $1 AND goal_chat_id = $2",
    )
    .bind(subject)
    .bind(gc)
    .fetch_one(&pool)
    .await
    .unwrap();
    let (status, body) = send(
        &pool,
        &generator,
        post_json(
            &format!("/v1/pm/goal-chats/{gc}/discussions/{discussion}/messages"),
            json!({
                "client_submission_id": Uuid::new_v4().to_string(),
                "content": "未受理前内容",
                "metadata": {},
                "attachments": []
            }),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    let message: Uuid = body["message"]["id"].as_str().unwrap().parse().unwrap();
    let execution: Uuid = body["execution"]["id"].as_str().unwrap().parse().unwrap();
    sqlx::query(
        "UPDATE goal_chat.execution SET status = 'completed', finished_at = now() WHERE id = $1",
    )
    .bind(execution)
    .execute(&pool)
    .await
    .unwrap();
    let (status, body) = send(
        &pool,
        &generator,
        post_json(
            &format!("/v1/pm/goal-chats/{gc}/outputs"),
            json!({
                "source_subject_id": subject.to_string(),
                "source_message_ids": [message.to_string()],
                "title": "未受理成果",
                "content": "未受理成果内容",
                "maturity": "draft"
            }),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    let output: Uuid = body["output"]["id"].as_str().unwrap().parse().unwrap();
    let (status, _) = send(
        &pool,
        &generator,
        post_json(
            &format!("/v1/pm/goal-chats/{gc}/outputs/{output}/retain"),
            json!({}),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (status, _) = send(
        &pool,
        &generator,
        post_json(&format!("/v1/pm/goal-chats/{gc}/complete"), json!({})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let handoff_id = Uuid::new_v4();
    let (status, body) = send(
        &pool,
        &generator,
        post_json(
            &format!("/v1/pm/goal-chats/{gc}/handoffs"),
            json!({
                "handoff_id": handoff_id.to_string(),
                "selected_output_ids": [output.to_string()],
                "contract_version": "goal-chat-handoff-v1"
            }),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");

    // prepared（未 accepted）→ GET / POST 均 409 明确错误，不调用模型、不写库。
    let (status, body) = send(&pool, &generator, get(&drafts_uri(gc, handoff_id))).await;
    assert_eq!(status, StatusCode::CONFLICT, "GET body: {body}");
    assert_eq!(body["message"], "candidate_intake_receipt_not_accepted");
    let (status, body) = send(
        &pool,
        &generator,
        post_json(&drafts_uri(gc, handoff_id), json!({})),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "POST body: {body}");
    assert_eq!(body["message"], "candidate_intake_receipt_not_accepted");
    assert_eq!(generator.handoff_calls(), 0);
    assert_eq!(batch_rows(&pool).await, 0);
    assert_eq!(tenant_cut_count(&pool, pm_domain::SYSTEM_TENANT).await, 0);

    // 不存在的 handoff → 404。
    let (status, _) = send(&pool, &generator, get(&drafts_uri(gc, Uuid::new_v4()))).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[sqlx::test(migrations = "../../migrations")]
async fn product_scope_generation_uses_tenant_audit(pool: PgPool) {
    common::ensure_knowledge_env();
    seed_dev_off_team_member(&pool, pm_domain::FIXTURE_TEAM).await;
    let product = product_fixture(&pool, "Phase2 HTTP Product").await;
    let generator = ScriptedCutGenerator::new(Behavior::Ok(vec![spec("产品草案")]));
    let (gc, handoff_id, receipt_id) =
        setup_accepted_handoff(&pool, &generator, "product", product).await;

    let (status, body) = send(&pool, &generator, get(&drafts_uri(gc, handoff_id))).await;
    assert_eq!(status, StatusCode::OK, "body: {body}");
    assert_eq!(body["receipt"]["owner_scope_kind"], "product");
    assert_eq!(
        body["receipt"]["owner_scope_id"],
        json!(product.to_string())
    );

    let (status, body) = send(
        &pool,
        &generator,
        post_json(&drafts_uri(gc, handoff_id), json!({})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "body: {body}");
    assert_eq!(body["generation"]["state"], "generated");
    let items = body["items"].as_array().unwrap();
    assert_eq!(items.len(), 1);
    assert_eq!(items[0]["status"], "draft");
    assert_eq!(items[0]["source_ref"]["owner_scope_kind"], "product");
    assert_eq!(
        items[0]["source_ref"]["owner_scope_id"],
        json!(product.to_string())
    );
    assert_eq!(items[0]["source_ref"]["receipt_id"], json!(receipt_id));

    // Product 生成审计落 tenant_audit_log，不进 Project 管线。
    assert_eq!(
        tenant_generation_audit_rows(&pool, pm_domain::SYSTEM_TENANT).await,
        1
    );
    assert_eq!(generation_audit_rows(&pool).await, 0);
}

// ───────────────────────────────────────────── 跨租户/不可见 fail closed（404）

async fn foreign_tenant(pool: &PgPool) -> (Uuid, Uuid) {
    let tenant: Uuid = sqlx::query_scalar(
        "INSERT INTO core.tenant (provider, external_key, display_name) \
         VALUES ('lmms', $1, $1) RETURNING id",
    )
    .bind(Uuid::new_v4().to_string())
    .fetch_one(pool)
    .await
    .unwrap();
    let team: Uuid = sqlx::query_scalar("SELECT core.fixture_team_id($1)")
        .bind(tenant)
        .fetch_one(pool)
        .await
        .unwrap();
    (tenant, team)
}

/// 在另一租户内用领域服务造出 accepted handoff（不属于 off-mode dev-off 租户）。
async fn seed_foreign_accepted_handoff(pool: &PgPool) -> (Uuid, Uuid) {
    use pm_application::candidate_intake::{submit_from_goal_chat, TrustedHumanContext};
    use pm_application::goal_chat::discussion::{
        append_discussion_message, create_goal_chat_v04, create_subject,
        AppendDiscussionMessageRequest, CreateSubjectRequest,
    };
    use pm_application::goal_chat::lifecycle::{
        complete_goal_chat, create_handoff, record_handoff_receipt, CreateHandoffRequest,
        HANDOFF_CONTRACT_V1,
    };
    use pm_application::goal_chat::workspace::{create_output, retain_output, CreateOutputRequest};
    use pm_application::goal_chat::{ActingPrincipal, CreateGoalChatRequest, OwnerScope};

    let (tenant, team) = foreign_tenant(pool).await;
    let owner: Uuid = sqlx::query_scalar(
        "INSERT INTO core.principal (kind, display_name, is_active) \
         VALUES ('human', 'foreign-owner', true) RETURNING id",
    )
    .fetch_one(pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO core.team_member (team_id, principal_id, tenant_id, role) \
         VALUES ($1, $2, $3, 'member')",
    )
    .bind(team)
    .bind(owner)
    .bind(tenant)
    .execute(pool)
    .await
    .unwrap();
    let customer: Uuid = sqlx::query_scalar(
        "INSERT INTO core.customer (tenant_id, name, status) \
         VALUES ($1, 'foreign-cust', 'placeholder') RETURNING id",
    )
    .bind(tenant)
    .fetch_one(pool)
    .await
    .unwrap();
    let project_id: Uuid = sqlx::query_scalar(
        "INSERT INTO core.project (tenant_id, team_id, customer_id, code, name, status) \
         VALUES ($1, $2, $3, 'FOREIGN-P2', 'Foreign P2', 'planning') RETURNING id",
    )
    .bind(tenant)
    .bind(team)
    .bind(customer)
    .fetch_one(pool)
    .await
    .unwrap();
    let acting = ActingPrincipal {
        tenant_id: tenant,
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
            title: Some("Foreign subject".to_string()),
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
            content: "Foreign content".to_string(),
            metadata: json!({}),
            attachments: json!([]),
        },
    )
    .await
    .unwrap();
    let output = create_output(
        pool,
        &acting,
        gc.id,
        CreateOutputRequest {
            source_subject_id: subject.id,
            source_message_ids: vec![outcome.message.id],
            title: "Foreign output".to_string(),
            content: "Foreign output content".to_string(),
            maturity: Some("draft".to_string()),
        },
    )
    .await
    .unwrap();
    retain_output(pool, &acting, gc.id, output.row.id)
        .await
        .unwrap();
    complete_goal_chat(pool, &acting, gc.id).await.unwrap();
    let handoff_id = Uuid::new_v4();
    create_handoff(
        pool,
        &acting,
        gc.id,
        CreateHandoffRequest {
            handoff_id,
            selected_output_ids: vec![output.row.id],
            selected_goal_ids: vec![],
            contract_version: HANDOFF_CONTRACT_V1.to_string(),
        },
    )
    .await
    .unwrap();
    let ctx = TrustedHumanContext {
        tenant_id: tenant,
        principal_id: owner,
        identity_id: None,
        auth_mode: "interactive".to_string(),
    };
    let receipt = submit_from_goal_chat(pool, &ctx, gc.id, handoff_id)
        .await
        .unwrap();
    record_handoff_receipt(pool, &acting, gc.id, handoff_id, receipt.receipt_id)
        .await
        .unwrap();
    (gc.id, handoff_id)
}

#[sqlx::test(migrations = "../../migrations")]
async fn cross_tenant_or_invisible_handoff_is_404(pool: PgPool) {
    common::ensure_knowledge_env();
    seed_dev_off_team_member(&pool, pm_domain::FIXTURE_TEAM).await;
    let (foreign_gc, foreign_handoff) = seed_foreign_accepted_handoff(&pool).await;
    let generator = ScriptedCutGenerator::new(Behavior::Ok(vec![spec("不可见草案")]));

    // dev-off（SYSTEM_TENANT）访问另一租户的已受理 handoff：404 不泄露存在性，
    // GET/POST 均不得调用模型或写库。
    let (status, body) = send(
        &pool,
        &generator,
        get(&drafts_uri(foreign_gc, foreign_handoff)),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "GET body: {body}");
    let (status, body) = send(
        &pool,
        &generator,
        post_json(&drafts_uri(foreign_gc, foreign_handoff), json!({})),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "POST body: {body}");
    assert_eq!(generator.handoff_calls(), 0);
    assert_eq!(batch_rows(&pool).await, 0);
    assert_eq!(generation_audit_rows(&pool).await, 0);
}
