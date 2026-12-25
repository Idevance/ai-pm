//! DEV-TASK-156：团队申请加入 + Owner 批准流（申请-审批制入队路径）验收。
//!
//! 覆盖（契约 §2 后端 4）：
//!   - 申请提交：无团队 404 / 成功 pending+审计 / 重复 pending 409 / 成员 409 / 留言长度限 400；
//!   - Owner 面：列 pending（+已决）/ 非 Owner 403 / 跨租户 404；
//!   - approve 全链：member 落行 + 激活 + 审计 + 状态迁移 + 幂等 already_member；
//!   - reject / withdraw（本人自助；非本人 404）/ mine 只见自己的申请；
//!   - 机器通道拒绝（零副作用）+ 末位 Owner 规则无涉回归。
//!
//! harness 与 `team_onboarding.rs` 同款：`keys/*.pem` 自签 JWT +
//! `router_with_auth_config`；DB 用 `DATABASE_URL` 指向的 sqlx::test 夹具库。

use axum::body::{to_bytes, Body};
use axum::http::{Request, StatusCode};
use axum::Router;
use digua_common_jwt::{sign_token, JWKSCache};
use pm_api::auth::AuthConfig;
use pm_api::routes::router_with_auth_config;
use serde_json::{json, Value};
use sqlx::PgPool;
use std::sync::Arc;
use std::time::Duration;
use tower::ServiceExt;
use uuid::Uuid;

const PRIVATE_PEM: &str = include_str!("keys/private.pem");
const PUBLIC_PEM: &str = include_str!("keys/public.pem");

fn test_jwks() -> Arc<JWKSCache> {
    Arc::new(JWKSCache::from_pem(PUBLIC_PEM).expect("test public key must parse"))
}

fn token_for(sub: &str, tid: i64) -> String {
    sign_token(
        PRIVATE_PEM,
        &json!({
            "sub": sub, "tid": tid, "username": sub, "roles": [],
            "permissions": [], "aud": "coder-micro-services",
        }),
        Duration::from_secs(3600),
    )
    .expect("test token must sign")
}

/// 机器通道令牌（`client_id` → api_key 旧推断；team_authority_channels 同款）。
fn machine_token(sub: &str, tid: i64) -> String {
    sign_token(
        PRIVATE_PEM,
        &json!({
            "sub": sub, "tid": tid, "username": sub, "roles": [],
            "permissions": [], "client_id": "key-abc",
        }),
        Duration::from_secs(3600),
    )
    .expect("test token must sign")
}

fn request(method: &str, uri: &str, token: &str, body: Option<Value>) -> Request<Body> {
    let mut builder = Request::builder()
        .method(method)
        .uri(uri)
        .header("authorization", format!("Bearer {token}"));
    let body = match body {
        Some(value) => {
            builder = builder.header("content-type", "application/json");
            Body::from(value.to_string())
        }
        None => Body::empty(),
    };
    builder.body(body).unwrap()
}

async fn json_of(response: axum::response::Response) -> Value {
    let bytes = to_bytes(response.into_body(), usize::MAX).await.unwrap();
    serde_json::from_slice(&bytes).unwrap_or(Value::Null)
}

async fn call(
    app: &Router,
    method: &str,
    uri: &str,
    token: &str,
    body: Option<Value>,
) -> (StatusCode, Value) {
    let response = app
        .clone()
        .oneshot(request(method, uri, token, body))
        .await
        .unwrap();
    let status = response.status();
    (status, json_of(response).await)
}

async fn me(app: &Router, token: &str) -> Value {
    let (status, body) = call(app, "GET", "/v1/pm/me", token, None).await;
    assert_eq!(status, StatusCode::OK, "me must stay reachable: {body}");
    body
}

/// 无 first-admin 配置：未知 subject 落成 inactive member（首登无团队态）。
async fn fresh_app(pool: PgPool) -> Router {
    router_with_auth_config(pool.clone(), test_jwks(), AuthConfig::default())
}

/// 已治理租户（owner=usr-owner 经建团认领产生；tid=1）。
async fn governed_world(pool: PgPool) -> (Router, PgPool, Uuid, Uuid, String) {
    std::env::set_var("AI_PM_SECRET_KEY", "team-application-test-secret");
    let config = AuthConfig {
        first_admin_tenant: Some("1".to_string()),
        first_admin_subject: Some("usr-owner".to_string()),
    };
    let app = router_with_auth_config(pool.clone(), test_jwks(), config);
    let owner_token = token_for("usr-owner", 1);
    let _ = me(&app, &owner_token).await; // provision（inactive，无 Team）
    let (status, team) = call(
        &app,
        "POST",
        "/v1/pm/teams",
        &owner_token,
        Some(json!({ "name": "Acme Team" })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{team}");
    let team_id = Uuid::parse_str(team["id"].as_str().unwrap()).unwrap();
    let owner = me(&app, &owner_token).await;
    let tenant_id = Uuid::parse_str(owner["tenant_id"].as_str().unwrap()).unwrap();
    (app, pool, tenant_id, team_id, owner_token)
}

/// 申请人提交申请（tid=1；可选留言），返回 (application_id, body)。
async fn apply(app: &Router, sub: &str, message: Option<&str>) -> (StatusCode, Value) {
    let token = token_for(sub, 1);
    let _ = me(app, &token).await; // provision
    let body = match message {
        Some(m) => json!({ "message": m }),
        None => json!({}),
    };
    call(app, "POST", "/v1/pm/teams/apply", &token, Some(body)).await
}

/// 已激活成员两步（POST members → PATCH 激活；team_onboarding 同款）。
async fn add_active_member(
    app: &Router,
    team_id: Uuid,
    owner_token: &str,
    sub: &str,
) -> (String, Uuid) {
    let token = token_for(sub, 1);
    let id = Uuid::parse_str(me(app, &token).await["principal_id"].as_str().unwrap()).unwrap();
    let (status, body) = call(
        app,
        "POST",
        &format!("/v1/pm/teams/{team_id}/members"),
        owner_token,
        Some(json!({ "principal_id": id, "role": "member" })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "add {sub}: {body}");
    let (status, body) = call(
        app,
        "PATCH",
        &format!("/v1/pm/principals/{id}"),
        owner_token,
        Some(json!({ "is_active": true })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "activate {sub}: {body}");
    (token, id)
}

// ────────────────────────────────────────────── 申请提交

#[sqlx::test(migrations = "../../migrations")]
async fn apply_without_team_is_honest_404(pool: PgPool) {
    let app = fresh_app(pool).await;
    let (status, body) = apply(&app, "usr-nobody", None).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
    assert_eq!(body["message"], json!("no_team_to_apply"));
}

#[sqlx::test(migrations = "../../migrations")]
async fn apply_creates_pending_with_audit_and_message(pool: PgPool) {
    let (app, db, _tenant, team_id, _owner) = governed_world(pool).await;
    let (status, row) = apply(&app, "usr-applicant", Some("想加入一起干活")).await;
    assert_eq!(status, StatusCode::CREATED, "{row}");
    assert_eq!(row["status"], json!("pending"));
    assert_eq!(row["team_id"], json!(team_id.to_string()));
    assert_eq!(row["team_name"], json!("Acme Team"));
    assert_eq!(row["message"], json!("想加入一起干活"));
    let application_id = Uuid::parse_str(row["id"].as_str().unwrap()).unwrap();

    // pending 部分唯一索引落库执法（DB 层双闸）。
    let pending: (i64,) = sqlx::query_as(
        "SELECT count(*) FROM core.team_application \
          WHERE team_id = $1 AND principal_id = $2 AND status = 'pending'",
    )
    .bind(team_id)
    .bind(Uuid::parse_str(row["principal_id"].as_str().unwrap()).unwrap())
    .fetch_one(&db)
    .await
    .unwrap();
    assert_eq!(pending.0, 1);

    // 审计：submitted 单行，target_type = team_application。
    let audits: Vec<(String, String, Uuid)> = sqlx::query_as(
        "SELECT action, target_type, target_id FROM governance.tenant_audit_log \
          WHERE action = 'team_application.submitted'",
    )
    .fetch_all(&db)
    .await
    .unwrap();
    assert_eq!(audits.len(), 1, "{audits:?}");
    assert_eq!(audits[0].1, "team_application");
    assert_eq!(audits[0].2, application_id);
}

#[sqlx::test(migrations = "../../migrations")]
async fn duplicate_pending_conflicts_409(pool: PgPool) {
    let (app, _db, _tenant, _team, _owner) = governed_world(pool).await;
    let (status, _) = apply(&app, "usr-dup", None).await;
    assert_eq!(status, StatusCode::CREATED);
    let (status, body) = apply(&app, "usr-dup", None).await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert_eq!(body["message"], json!("application_already_pending"));
}

#[sqlx::test(migrations = "../../migrations")]
async fn active_member_cannot_apply(pool: PgPool) {
    let (app, _db, _tenant, team_id, owner_token) = governed_world(pool).await;
    let (member_token, _id) = add_active_member(&app, team_id, &owner_token, "usr-member").await;
    let (status, body) = call(
        &app,
        "POST",
        "/v1/pm/teams/apply",
        &member_token,
        Some(json!({})),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert_eq!(body["message"], json!("already_member"));
}

#[sqlx::test(migrations = "../../migrations")]
async fn message_over_limit_is_400(pool: PgPool) {
    let (app, _db, _tenant, _team, _owner) = governed_world(pool).await;
    let long = "长".repeat(501);
    let (status, body) = apply(&app, "usr-longmsg", Some(&long)).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
}

#[sqlx::test(migrations = "../../migrations")]
async fn mine_lists_only_own_applications(pool: PgPool) {
    let (app, _db, _tenant, _team, _owner) = governed_world(pool).await;
    let _ = apply(&app, "usr-a", Some("A")).await;
    let _ = apply(&app, "usr-b", Some("B")).await;

    let (status, rows) = call(
        &app,
        "GET",
        "/v1/pm/applications/mine",
        &token_for("usr-a", 1),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{rows}");
    assert_eq!(rows.as_array().unwrap().len(), 1);
    assert_eq!(rows[0]["message"], json!("A"));

    // 机器通道：mine 同样拒绝（身份绑定读面）。
    let (status, body) = call(
        &app,
        "GET",
        "/v1/pm/applications/mine",
        &machine_token("usr-a", 1),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
}

// ────────────────────────────────────────────── Owner 列表与决断

#[sqlx::test(migrations = "../../migrations")]
async fn owner_lists_pending_and_non_owner_forbidden(pool: PgPool) {
    let (app, _db, _tenant, team_id, owner_token) = governed_world(pool).await;
    let (status, _) = apply(&app, "usr-l1", Some("one")).await;
    assert_eq!(status, StatusCode::CREATED);
    let (status, _) = apply(&app, "usr-l2", None).await;
    assert_eq!(status, StatusCode::CREATED);

    let (status, rows) = call(
        &app,
        "GET",
        &format!("/v1/pm/teams/{team_id}/applications"),
        &owner_token,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{rows}");
    let rows = rows.as_array().unwrap();
    assert_eq!(rows.len(), 2);
    assert!(rows.iter().all(|r| r["status"] == json!("pending")));
    assert!(
        rows.iter().any(|r| r["applicant_name"] == json!("usr-l1")),
        "申请人名投影: {rows:?}"
    );

    // 非 Owner（未入队新用户）403。
    let (status, body) = call(
        &app,
        "GET",
        &format!("/v1/pm/teams/{team_id}/applications"),
        &token_for("usr-outsider", 1),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");

    // 机器通道 Owner 403。
    let (status, body) = call(
        &app,
        "GET",
        &format!("/v1/pm/teams/{team_id}/applications"),
        &machine_token("usr-owner", 1),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
}

#[sqlx::test(migrations = "../../migrations")]
async fn cross_tenant_owner_endpoints_are_404(pool: PgPool) {
    let (app, _db, _tenant, team_id, _owner) = governed_world(pool).await;
    // 第二租户（tid=2）自建团，其 Owner 对第一租户团队的管理面按不存在处理。
    let t2 = token_for("usr-t2-owner", 2);
    let _ = me(&app, &t2).await;
    let (status, _) = call(
        &app,
        "POST",
        "/v1/pm/teams",
        &t2,
        Some(json!({ "name": "Beta" })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);

    for (method, path) in [
        ("GET", format!("/v1/pm/teams/{team_id}/applications")),
        (
            "POST",
            format!(
                "/v1/pm/teams/{team_id}/applications/{}/approve",
                Uuid::nil()
            ),
        ),
    ] {
        let (status, body) = call(&app, method, &path, &t2, None).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{method} {path}: {body}");
    }
}

#[sqlx::test(migrations = "../../migrations")]
async fn approve_full_chain_member_row_activation_audits(pool: PgPool) {
    let (app, db, _tenant, team_id, owner_token) = governed_world(pool).await;
    let (status, row) = apply(&app, "usr-joiner", Some("please")).await;
    assert_eq!(status, StatusCode::CREATED, "{row}");
    let application_id = Uuid::parse_str(row["id"].as_str().unwrap()).unwrap();
    let principal_id = Uuid::parse_str(row["principal_id"].as_str().unwrap()).unwrap();
    let owner_principal = Uuid::parse_str(
        me(&app, &owner_token).await["principal_id"]
            .as_str()
            .unwrap(),
    )
    .unwrap();

    let (status, outcome) = call(
        &app,
        "POST",
        &format!("/v1/pm/teams/{team_id}/applications/{application_id}/approve"),
        &owner_token,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{outcome}");
    assert_eq!(outcome["outcome"], json!("joined"));
    assert_eq!(outcome["role"], json!("member"));
    assert_eq!(outcome["team_name"], json!("Acme Team"));

    // team_member 落行：role=member、granted_by=owner。
    let member: (String, Uuid) = sqlx::query_as(
        "SELECT role, granted_by FROM core.team_member \
          WHERE team_id = $1 AND principal_id = $2",
    )
    .bind(team_id)
    .bind(principal_id)
    .fetch_one(&db)
    .await
    .unwrap();
    assert_eq!(member.0, "member");
    assert_eq!(member.1, owner_principal);

    // principal 激活（镜像邀请 accept）。
    let active: (bool,) = sqlx::query_as("SELECT is_active FROM core.principal WHERE id = $1")
        .bind(principal_id)
        .fetch_one(&db)
        .await
        .unwrap();
    assert!(active.0);

    // 申请单状态迁移 + decided 留痕。
    let app_row: (String, Uuid) =
        sqlx::query_as("SELECT status, decided_by FROM core.team_application WHERE id = $1")
            .bind(application_id)
            .fetch_one(&db)
            .await
            .unwrap();
    assert_eq!(app_row.0, "approved");
    assert_eq!(app_row.1, owner_principal);

    // 审计：team_application.approved + team_member.activated（via=application）。
    let approved: Vec<(String,)> = sqlx::query_as(
        "SELECT action FROM governance.tenant_audit_log \
          WHERE action = 'team_application.approved' AND target_id = $1",
    )
    .bind(application_id)
    .fetch_all(&db)
    .await
    .unwrap();
    assert_eq!(approved.len(), 1);
    let activated: Vec<(Value,)> = sqlx::query_as(
        "SELECT after_data FROM governance.tenant_audit_log \
          WHERE action = 'team_member.activated' AND target_id = $1",
    )
    .bind(principal_id)
    .fetch_all(&db)
    .await
    .unwrap();
    assert_eq!(activated.len(), 1, "{activated:?}");
    assert_eq!(activated[0].0["via"], json!("application"));

    // mine 反映 approved（前端状态态数据源）。
    let (status, rows) = call(
        &app,
        "GET",
        "/v1/pm/applications/mine",
        &token_for("usr-joiner", 1),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(rows[0]["status"], json!("approved"));
    assert!(rows[0]["decided_at"].is_string());

    // 申请人已入队上下文（/me 团队面）。
    let m = me(&app, &token_for("usr-joiner", 1)).await;
    assert_eq!(m["onboarding_required"], json!(false));
    assert_eq!(m["team"]["id"], json!(team_id.to_string()));
    assert_eq!(m["memberships"][0]["role"], json!("member"));

    // 已决申请再 approve/reject → 409 application_already_decided。
    for action in ["approve", "reject"] {
        let (status, body) = call(
            &app,
            "POST",
            &format!("/v1/pm/teams/{team_id}/applications/{application_id}/{action}"),
            &owner_token,
            None,
        )
        .await;
        assert_eq!(status, StatusCode::CONFLICT, "{action}: {body}");
        assert_eq!(body["message"], json!("application_already_decided"));
    }
}

#[sqlx::test(migrations = "../../migrations")]
async fn approve_when_already_member_via_invite_is_idempotent(pool: PgPool) {
    let (app, db, _tenant, team_id, owner_token) = governed_world(pool).await;
    let (status, row) = apply(&app, "usr-race", None).await;
    assert_eq!(status, StatusCode::CREATED, "{row}");
    let application_id = Uuid::parse_str(row["id"].as_str().unwrap()).unwrap();
    let principal_id = Uuid::parse_str(row["principal_id"].as_str().unwrap()).unwrap();

    // 申请 pending 期间经邀请入队。
    add_active_member(&app, team_id, &owner_token, "usr-race").await;

    let (status, outcome) = call(
        &app,
        "POST",
        &format!("/v1/pm/teams/{team_id}/applications/{application_id}/approve"),
        &owner_token,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{outcome}");
    assert_eq!(outcome["outcome"], json!("already_member"));

    // 不重复建关系（镜像邀请 accept 幂等语义）。
    let rows: Vec<(String,)> = sqlx::query_as(
        "SELECT role FROM core.team_member WHERE team_id = $1 AND principal_id = $2",
    )
    .bind(team_id)
    .bind(principal_id)
    .fetch_all(&db)
    .await
    .unwrap();
    assert_eq!(rows.len(), 1, "{rows:?}");
}

#[sqlx::test(migrations = "../../migrations")]
async fn reject_then_reapply_allowed(pool: PgPool) {
    let (app, db, _tenant, team_id, owner_token) = governed_world(pool).await;
    let (status, row) = apply(&app, "usr-rejected", None).await;
    assert_eq!(status, StatusCode::CREATED, "{row}");
    let application_id = Uuid::parse_str(row["id"].as_str().unwrap()).unwrap();

    let (status, body) = call(
        &app,
        "POST",
        &format!("/v1/pm/teams/{team_id}/applications/{application_id}/reject"),
        &owner_token,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["status"], json!("rejected"));

    let (status, action): (String, Option<Uuid>) =
        sqlx::query_as("SELECT status, decided_by FROM core.team_application WHERE id = $1")
            .bind(application_id)
            .fetch_one(&db)
            .await
            .unwrap();
    assert_eq!(status, "rejected");
    assert!(action.is_some(), "decided_by 必落");

    // mine 诚实呈现拒绝态。
    let (status, rows) = call(
        &app,
        "GET",
        "/v1/pm/applications/mine",
        &token_for("usr-rejected", 1),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(rows[0]["status"], json!("rejected"));

    // 拒绝后可重新申请（非 pending 行不阻断）。
    let (status, row2) = apply(&app, "usr-rejected", None).await;
    assert_eq!(status, StatusCode::CREATED, "{row2}");
    assert_ne!(row2["id"], row["id"]);
}

#[sqlx::test(migrations = "../../migrations")]
async fn withdraw_own_pending_and_reapply(pool: PgPool) {
    let (app, db, _tenant, _team, _owner) = governed_world(pool).await;
    let (status, row) = apply(&app, "usr-withdrawer", None).await;
    assert_eq!(status, StatusCode::CREATED, "{row}");
    let application_id = Uuid::parse_str(row["id"].as_str().unwrap()).unwrap();

    // 非本人撤回 → 404 不泄露。
    let (status, body) = call(
        &app,
        "POST",
        &format!("/v1/pm/applications/{application_id}/withdraw"),
        &token_for("usr-stranger", 1),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
    assert_eq!(body["message"], json!("application_not_found"));

    // 本人撤回 → 200 withdrawn；decided_* 不落（撤回非 Owner 决断）。
    let (status, body) = call(
        &app,
        "POST",
        &format!("/v1/pm/applications/{application_id}/withdraw"),
        &token_for("usr-withdrawer", 1),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["status"], json!("withdrawn"));

    let (status, decided_by): (String, Option<Uuid>) =
        sqlx::query_as("SELECT status, decided_by FROM core.team_application WHERE id = $1")
            .bind(application_id)
            .fetch_one(&db)
            .await
            .unwrap();
    assert_eq!(status, "withdrawn");
    assert!(decided_by.is_none());

    // 撤回后可重新申请；再撤同 id → 409（已终态）。
    let (status, row2) = apply(&app, "usr-withdrawer", None).await;
    assert_eq!(status, StatusCode::CREATED, "{row2}");
    let (status, body) = call(
        &app,
        "POST",
        &format!("/v1/pm/applications/{application_id}/withdraw"),
        &token_for("usr-withdrawer", 1),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert_eq!(body["message"], json!("application_already_decided"));
}

// ────────────────────────────────────────────── 机器通道与既有守卫回归

#[sqlx::test(migrations = "../../migrations")]
async fn machine_channel_is_rejected_with_zero_side_effects(pool: PgPool) {
    let (app, db, _tenant, team_id, _owner_token) = governed_world(pool).await;
    let (status, row) = apply(&app, "usr-target", None).await;
    assert_eq!(status, StatusCode::CREATED, "{row}");
    let application_id = Uuid::parse_str(row["id"].as_str().unwrap()).unwrap();

    // 机器通道：apply / approve / reject / withdraw 一律 403，且零副作用。
    let (status, _) = call(
        &app,
        "POST",
        "/v1/pm/teams/apply",
        &machine_token("usr-machine", 1),
        Some(json!({})),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    for action in ["approve", "reject"] {
        let (status, _) = call(
            &app,
            "POST",
            &format!("/v1/pm/teams/{team_id}/applications/{application_id}/{action}"),
            &machine_token("usr-owner", 1),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{action}");
    }
    let (status, _) = call(
        &app,
        "POST",
        &format!("/v1/pm/applications/{application_id}/withdraw"),
        &machine_token("usr-target", 1),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    // 申请单仍 pending，成员/激活零变化。
    let (status,): (String,) =
        sqlx::query_as("SELECT status FROM core.team_application WHERE id = $1")
            .bind(application_id)
            .fetch_one(&db)
            .await
            .unwrap();
    assert_eq!(status, "pending");
    let count: (i64,) = sqlx::query_as("SELECT count(*) FROM core.team_member WHERE team_id = $1")
        .bind(team_id)
        .fetch_one(&db)
        .await
        .unwrap();
    assert_eq!(count.0, 1, "仅 Owner 一行");
}

#[sqlx::test(migrations = "../../migrations")]
async fn last_owner_rules_unaffected_by_application_flow(pool: PgPool) {
    let (app, _db, _tenant, team_id, owner_token) = governed_world(pool).await;
    let (status, row) = apply(&app, "usr-last", None).await;
    assert_eq!(status, StatusCode::CREATED, "{row}");

    // 存在 pending 申请时，末位 Owner 守卫照常（leave 409 OWNER_LAST）。
    let (status, body) = call(
        &app,
        "POST",
        &format!("/v1/pm/teams/{team_id}/leave"),
        &owner_token,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert_eq!(body["message"], json!("the last owner cannot leave"));

    // 批准入队后新成员恒 member，不产生第二 Owner。
    let application_id = Uuid::parse_str(row["id"].as_str().unwrap()).unwrap();
    let (status, outcome) = call(
        &app,
        "POST",
        &format!("/v1/pm/teams/{team_id}/applications/{application_id}/approve"),
        &owner_token,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{outcome}");
    let owners: Vec<(String,)> =
        sqlx::query_as("SELECT role FROM core.team_member WHERE team_id = $1 AND role = 'owner'")
            .bind(team_id)
            .fetch_all(&_db)
            .await
            .unwrap();
    assert_eq!(owners.len(), 1, "仍是唯一 Owner");
}
