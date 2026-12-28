//! CUT API 生命周期与回调集成测试（DEV-TASK-181 WP-B）。
//!
//! 覆盖：草案创建 → 人工编辑 → 未复核确认 409 → LLM 复核 → 确认冻结（三服务
//! `pending_reservation`）→ 已确认不可再编辑；回调 first-terminal-wins
//! （recorded / duplicate / conflict 409）；放弃仅限草案。

use axum::body::{to_bytes, Body};
use axum::http::{Request, StatusCode};
use pm_api::routes::router;
use pm_application::cut_repo::PgCutRepository;
use serde_json::{json, Value};
use sqlx::PgPool;
use tower::ServiceExt;

mod common;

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
