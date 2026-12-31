//! CUT API 生命周期与回调集成测试（DEV-TASK-181 WP-B）。
//!
//! 覆盖：草案创建 → 人工编辑 → 未复核确认 409 → LLM 复核 → 确认冻结（三服务
//! `pending_reservation`）→ 已确认不可再编辑；回调 first-terminal-wins
//! （recorded / duplicate / conflict 409）；放弃仅限草案。

use axum::body::{to_bytes, Body};
use axum::http::{Request, StatusCode};
use pm_api::cut_generation::{
    CutDraftGenerator, DraftSpec, GenerateError, GenerationInput, HandoffDraftInput,
};
use pm_api::routes::{router, router_with_cut_generator};
use pm_application::bootstrap::{bootstrap_project, BootstrapRequest};
use pm_application::cut_repo::PgCutRepository;
use pm_domain::SYSTEM_TENANT;
use serde_json::{json, Value};
use sqlx::PgPool;
use std::sync::Arc;
use tower::ServiceExt;

mod common;
use common::join_dev;

struct StubCutGenerator {
    drafts: Vec<DraftSpec>,
}

#[async_trait::async_trait]
impl CutDraftGenerator for StubCutGenerator {
    async fn generate(
        &self,
        _input: GenerationInput,
    ) -> Result<Vec<DraftSpec>, GenerateError> {
        Ok(self.drafts.clone())
    }

    async fn generate_handoff_drafts(
        &self,
        _input: HandoffDraftInput,
    ) -> Result<Vec<DraftSpec>, GenerateError> {
        Ok(Vec::new())
    }
}

async fn seed_product_with_dev_member(pool: &PgPool) -> uuid::Uuid {
    let boot = bootstrap_project(
        pool,
        BootstrapRequest {
            project_code: "CUTG".into(),
            project_name: "cut-generation-fixture".into(),
            tenant_id: SYSTEM_TENANT,
            team_id: pm_domain::FIXTURE_TEAM,
        },
    )
    .await
    .unwrap();
    join_dev(pool, boot.project_id).await;
    let product_id: uuid::Uuid = sqlx::query_scalar(
        "WITH t AS (SELECT team_id AS id, tenant_id FROM core.project WHERE id = $1), \
         p AS (INSERT INTO core.product (team_id, tenant_id, key, name, status) \
               SELECT id, tenant_id, 'P-CUTG', 'CUT Generation Product', 'normal' FROM t RETURNING id) \
         SELECT id FROM p",
    )
    .bind(boot.project_id)
    .fetch_one(pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO core.product_member (product_id, principal_id, tenant_id, role) \
         VALUES ($1, $2, (SELECT tenant_id FROM core.product WHERE id = $1), 'owner')",
    )
    .bind(product_id)
    .bind(pm_api::auth::DEV_OFF_PRINCIPAL)
    .execute(pool)
    .await
    .unwrap();
    product_id
}

fn req(method: &str, uri: &str, body: Option<Value>) -> Request<Body> {
    let mut b = Request::builder().method(method).uri(uri);
    match body {
        Some(v) => {
            b = b.header("content-type", "application/json");
            b.body(Body::from(v.to_string())).unwrap()
        }
        None => b.body(Body::empty()).unwrap(),
    }
}

async fn body_json(res: axum::response::Response) -> Value {
    let bytes = to_bytes(res.into_body(), usize::MAX).await.unwrap();
    serde_json::from_slice(&bytes).unwrap_or_else(|_| json!({}))
}

fn draft_payload() -> Value {
    json!({
        "summary": "摘要",
        "statement": "陈述正文",
        "source": {"kind": "human", "ref": {"note": "manual"}},
        "evidence": [{"kind": "requirement", "ref": "REQ-1"}]
    })
}

async fn call(
    app: &axum::Router,
    method: &str,
    uri: &str,
    body: Option<Value>,
) -> (StatusCode, Value) {
    let res = app.clone().oneshot(req(method, uri, body)).await.unwrap();
    let status = res.status();
    (status, body_json(res).await)
}

#[sqlx::test(migrations = "../../migrations")]
async fn confirm_requires_llm_review_after_human_edit(pool: PgPool) {
    let app = router(pool.clone());
    let (status, created) = call(
        &app,
        "POST",
        "/v1/pm/cuts",
        Some(json!({"title": "标题", "payload": draft_payload()})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let id = created["id"].as_str().unwrap().to_string();
    assert_eq!(created["status"], "draft");
    assert_eq!(created["draft_revision"], 1);

    // Human edit → revision 2, user_edited_revision = 2, no review yet.
    let (status, edited) = call(
        &app,
        "PATCH",
        &format!("/v1/pm/cuts/{id}"),
        Some(json!({"payload": draft_payload()})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(edited["draft_revision"], 2);
    assert_eq!(edited["user_edited_revision"], 2);

    // Confirm blocked until reviewed at revision 2.
    let (status, _) = call(&app, "POST", &format!("/v1/pm/cuts/{id}/confirm"), None).await;
    assert_eq!(status, StatusCode::CONFLICT);

    // Review then edit again → stale again.
    let (status, reviewed) =
        call(&app, "POST", &format!("/v1/pm/cuts/{id}/llm-review"), None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(reviewed["llm_reviewed_revision"], 2);
    let (status, edited3) = call(
        &app,
        "PATCH",
        &format!("/v1/pm/cuts/{id}"),
        Some(json!({"payload": draft_payload(), "human_edit": true})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(edited3["draft_revision"], 3);
    let (status, _) = call(&app, "POST", &format!("/v1/pm/cuts/{id}/confirm"), None).await;
    assert_eq!(status, StatusCode::CONFLICT);

    // Review at revision 3 → confirm succeeds and freezes.
    let (status, _) = call(&app, "POST", &format!("/v1/pm/cuts/{id}/llm-review"), None).await;
    assert_eq!(status, StatusCode::OK);
    let (status, confirmed) = call(&app, "POST", &format!("/v1/pm/cuts/{id}/confirm"), None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(confirmed["status"], "confirmed");
    assert!(confirmed["frozen_payload_digest"]
        .as_str()
        .unwrap()
        .starts_with("sha256:"));
    assert_eq!(confirmed["frozen_payload"]["cut_id"], id.as_str());
    for svc in ["kb", "pc", "projc"] {
        assert_eq!(
            confirmed["service_state"][svc]["submit_state"],
            "pending_reservation"
        );
    }

    // Confirmed is immutable.
    let (status, _) = call(
        &app,
        "PATCH",
        &format!("/v1/pm/cuts/{id}"),
        Some(json!({"payload": draft_payload()})),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);

    // List / get work.
    let (status, list) = call(&app, "GET", "/v1/pm/cuts?status=confirmed", None).await;
    assert_eq!(status, StatusCode::OK);
    assert!(list["items"]
        .as_array()
        .unwrap()
        .iter()
        .any(|c| c["id"] == id.as_str()));
}

#[sqlx::test(migrations = "../../migrations")]
async fn callback_first_terminal_wins_and_unknown_request(pool: PgPool) {
    let app = router(pool.clone());
    let (_, created) = call(
        &app,
        "POST",
        "/v1/pm/cuts",
        Some(json!({"title": "回调测试", "payload": draft_payload()})),
    )
    .await;
    let id = created["id"].as_str().unwrap().to_string();
    let (status, confirmed) = call(&app, "POST", &format!("/v1/pm/cuts/{id}/confirm"), None).await;
    assert_eq!(status, StatusCode::OK);
    let tenant = confirmed["tenant_id"].as_str().unwrap().to_string();

    // Seed a reservation for pc (reserve worker endpoint is a later slice).
    let repo = PgCutRepository::new(&pool);
    let mut state = confirmed["service_state"].clone();
    state["pc"] = json!({
        "submit_state": "reserved",
        "reservation_key": "rk-1",
        "request_uuid": "u-1",
        "expires_at": "2099-01-01T00:00:00.000Z"
    });
    repo.update_service_state(&tenant, &id, &state, "2026-12-28T00:00:00.000Z")
        .await
        .unwrap();

    // Unknown request UUID → 404.
    let (status, _) = call(
        &app,
        "POST",
        "/v1/cut/callbacks/pc",
        Some(json!({"cut_id": id, "request_uuid": "nope", "outcome": "accepted", "evidence": {"git_commit_sha": "sha1:aa"}})),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    // First terminal recorded.
    let (status, body) = call(
        &app,
        "POST",
        "/v1/cut/callbacks/pc",
        Some(json!({"cut_id": id, "request_uuid": "u-1", "outcome": "accepted", "evidence": {"git_commit_sha": "sha1:aa"}, "decided_at": "t1"})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["result"], "recorded_first_terminal");

    // Duplicate same terminal → idempotent.
    let (status, body) = call(
        &app,
        "POST",
        "/v1/cut/callbacks/pc",
        Some(json!({"cut_id": id, "request_uuid": "u-1", "outcome": "accepted", "evidence": {"git_commit_sha": "sha1:aa"}, "decided_at": "t2"})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["result"], "duplicate_same_terminal");

    // Different terminal → 409 conflict, stored state remains accepted.
    let (status, _) = call(
        &app,
        "POST",
        "/v1/cut/callbacks/pc",
        Some(json!({"cut_id": id, "request_uuid": "u-1", "outcome": "failed", "reason": "boom"})),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);

    let stored = repo.get(&tenant, &id).await.unwrap().unwrap();
    assert_eq!(
        stored.service_state["pc"]["callback"]["outcome"],
        "accepted"
    );
    assert_eq!(
        stored.service_state["projc"]["submit_state"],
        "pending_reservation"
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn generate_content_to_multiple_drafts_and_confirm(pool: PgPool) {
    let product_id = seed_product_with_dev_member(&pool).await;
    let app = router_with_cut_generator(
        pool.clone(),
        Arc::new(StubCutGenerator {
            drafts: vec![
                DraftSpec {
                    title: "订单聚合规则".into(),
                    summary: "订单按工单聚合".into(),
                    statement: "订单列表按工单维度聚合，展示 SLA 约束。".into(),
                },
                DraftSpec {
                    title: "错误码约定".into(),
                    summary: "认证/权限/依赖失败的错误语义".into(),
                    statement: "认证失败返回 401，权限不足返回 403，依赖失败返回 503。".into(),
                },
            ],
        }),
    );

    // 非成员不可见该 Product（404），不泄露存在性。
    let other_product = uuid::Uuid::new_v4();
    let (status, _) = call(
        &app,
        "POST",
        "/v1/pm/cuts/generate",
        Some(json!({
            "product_id": other_product,
            "provider": "pc",
            "content": "更新内容"
        })),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    // 校验 provider / content。
    let (status, _) = call(
        &app,
        "POST",
        "/v1/pm/cuts/generate",
        Some(json!({
            "product_id": product_id,
            "provider": "unknown",
            "content": "x"
        })),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let (status, _) = call(
        &app,
        "POST",
        "/v1/pm/cuts/generate",
        Some(json!({
            "product_id": product_id,
            "provider": "pc",
            "content": "   "
        })),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    let (status, body) = call(
        &app,
        "POST",
        "/v1/pm/cuts/generate",
        Some(json!({
            "product_id": product_id,
            "provider": "pc",
            "content": "订单按工单聚合；认证失败 401，权限不足 403，依赖失败 503。"
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "body: {body}");
    let items = body["items"].as_array().unwrap();
    assert_eq!(items.len(), 2);
    for item in items {
        assert_eq!(item["status"], "draft");
        assert_eq!(item["source_kind"], "content_entry");
        assert_eq!(item["source_ref"]["provider"], "pc");
        assert_eq!(item["source_ref"]["product_id"], product_id.to_string());
        assert!(item["payload"]["summary"].is_string());
        assert!(item["payload"]["statement"].is_string());
    }

    // 逐条确认：无需人工编辑 → 直接通过确认门并进入三服务 pending_reservation。
    let first_id = items[0]["id"].as_str().unwrap().to_string();
    let (status, confirmed) =
        call(&app, "POST", &format!("/v1/pm/cuts/{first_id}/confirm"), None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(confirmed["status"], "confirmed");
    for svc in ["kb", "pc", "projc"] {
        assert_eq!(
            confirmed["service_state"][svc]["submit_state"],
            "pending_reservation"
        );
    }
    // 已确认草案不可放弃。
    let (status, _) = call(
        &app,
        "POST",
        &format!("/v1/pm/cuts/{first_id}/abandon"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);

    // 第二条可放弃。
    let second_id = items[1]["id"].as_str().unwrap().to_string();
    let (status, abandoned) = call(
        &app,
        "POST",
        &format!("/v1/pm/cuts/{second_id}/abandon"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(abandoned["status"], "abandoned");
}

#[sqlx::test(migrations = "../../migrations")]
async fn abandon_only_for_drafts(pool: PgPool) {
    let app = router(pool.clone());
    let (_, created) = call(
        &app,
        "POST",
        "/v1/pm/cuts",
        Some(json!({"title": "放弃测试", "payload": draft_payload()})),
    )
    .await;
    let id = created["id"].as_str().unwrap();
    let (status, abandoned) = call(&app, "POST", &format!("/v1/pm/cuts/{id}/abandon"), None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(abandoned["status"], "abandoned");

    let (_, created2) = call(
        &app,
        "POST",
        "/v1/pm/cuts",
        Some(json!({"title": "已确认", "payload": draft_payload()})),
    )
    .await;
    let id2 = created2["id"].as_str().unwrap();
    let (status, _) = call(&app, "POST", &format!("/v1/pm/cuts/{id2}/confirm"), None).await;
    assert_eq!(status, StatusCode::OK);
    let (status, _) = call(&app, "POST", &format!("/v1/pm/cuts/{id2}/abandon"), None).await;
    assert_eq!(status, StatusCode::CONFLICT);
}
