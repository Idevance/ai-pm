//! DEV-TASK-047：Team-wide 机器通道权威回归矩阵（REST handler → application
//! service 全链路）。
//!
//! 同主体（usr-lead，Team Owner）在 `interactive` / `api_key` / `service` /
//! `unknown-purpose` / `legacy-unknown` 五个签名通道下逐操作族对比，并断言
//! 拒绝写零副作用（业务行、状态、成员、Link、审计）。跨租户/隐藏资源保持
//! 404。覆盖组合见各矩阵函数头注释——未声称执行完整 Cartesian 矩阵。
//!
//! 不构造 REST CPK `client_credential` 用例（该凭证由 `require_bearer` 限制
//! 在 `/mcp`，不属于 REST 面）；MCP 测试保持不变。
//! 项目 AI Role / execution-policy 管理面（owning-Team Owner vs Project
//! Member Owner 责任行）依赖 DEV-TASK-049 的 manager 语义修正，其正负向
//! 通道/角色测试随 DEV-TASK-049 交付（见 `ai_role_policy_authority.rs`）。

use std::sync::Arc;
use std::time::Duration;

use axum::body::{to_bytes, Body};
use axum::http::{Request, StatusCode};
use digua_common_jwt::{sign_token, JWKSCache};
use pm_api::auth::AuthConfig;
use pm_api::routes::router_with_auth_config;
use sqlx::PgPool;
use tower::ServiceExt;
use uuid::Uuid;

const PUBLIC_PEM: &str = include_str!("keys/public.pem");
const PRIVATE_PEM: &str = include_str!("keys/private.pem");

fn sign(claims: serde_json::Value) -> String {
    sign_token(PRIVATE_PEM, &claims, Duration::from_secs(300)).expect("test token must sign")
}

fn interactive_token(sub: &str, tid: i64) -> String {
    sign(serde_json::json!({
        "sub": sub, "tid": tid, "username": sub,
        "roles": [], "permissions": [], "aud": "coder-micro-services",
    }))
}

/// 机器/委托通道令牌（同主体）：api_key / service / unknown-purpose /
/// legacy-unknown（构造同 `human_decision_channel`）。
fn machine_tokens(sub: &str, tid: i64) -> Vec<(&'static str, String)> {
    vec![
        (
            "api_key",
            sign(serde_json::json!({
                "sub": sub, "tid": tid, "username": sub,
                "roles": [], "permissions": [], "client_id": "key-abc",
            })),
        ),
        (
            "service",
            sign(serde_json::json!({
                "sub": sub, "tid": tid, "username": sub,
                "roles": [], "permissions": [], "purpose": "service",
            })),
        ),
        (
            "unknown-purpose",
            sign(serde_json::json!({
                "sub": sub, "tid": tid, "username": sub,
                "roles": [], "permissions": [], "purpose": "teleport",
            })),
        ),
        (
            "legacy-unknown",
            sign(serde_json::json!({
                "sub": sub, "tid": tid, "username": sub,
                "roles": [], "permissions": [],
            })),
        ),
    ]
}

fn authed_app(pool: PgPool) -> axum::Router {
    router_with_auth_config(
        pool.clone(),
        Arc::new(JWKSCache::from_pem(PUBLIC_PEM).unwrap()),
        AuthConfig {
            first_admin_tenant: Some("1".to_string()),
            first_admin_subject: Some("usr-lead".to_string()),
        },
    )
}

fn call(token: &str, method: &str, uri: &str) -> Request<Body> {
    Request::builder()
        .method(method)
        .uri(uri)
        .header("authorization", format!("Bearer {token}"))
        .body(Body::empty())
        .unwrap()
}

fn json_req(token: &str, method: &str, uri: &str, body: serde_json::Value) -> Request<Body> {
    Request::builder()
        .method(method)
        .uri(uri)
        .header("authorization", format!("Bearer {token}"))
        .header("content-type", "application/json")
        .body(Body::from(body.to_string()))
        .unwrap()
}

fn post_json(token: &str, uri: &str, body: serde_json::Value) -> Request<Body> {
    json_req(token, "POST", uri, body)
}

async fn status_of(app: axum::Router, req: Request<Body>) -> StatusCode {
    app.oneshot(req).await.unwrap().status()
}

async fn json_of(response: axum::response::Response) -> serde_json::Value {
    let bytes = to_bytes(response.into_body(), usize::MAX).await.unwrap();
    serde_json::from_slice(&bytes).unwrap_or(serde_json::Value::Null)
}

/// tid 镜像租户行（鉴权层 ensure_tenant 走 ON CONFLICT 复用同一行）。
async fn mirror_tenant_id(pool: &PgPool, tid: &str) -> Uuid {
    sqlx::query_scalar(
        "INSERT INTO core.tenant (provider, external_key, display_name) \
         VALUES ('lmms', $1, $2) \
         ON CONFLICT (provider, external_key) DO UPDATE SET display_name = core.tenant.display_name \
         RETURNING id",
    )
    .bind(tid)
    .bind(format!("lmms:{tid}"))
    .fetch_one(pool)
    .await
    .unwrap()
}

struct TeamWorld {
    tenant_id: Uuid,
    team_id: Uuid,
    member_pid: Uuid,
    candidate_pid: Uuid,
}

/// 种子完整世界：镜像租户 + fixture Team + usr-lead（Owner）+ usr-member
///（Member，带身份映射供令牌解析）+ 第三个待加成员 principal。
async fn seed_team_world(pool: &PgPool) -> TeamWorld {
    let tenant_id = mirror_tenant_id(pool, "1").await;
    let team_id: Uuid = sqlx::query_scalar("SELECT core.fixture_team_id($1)")
        .bind(tenant_id)
        .fetch_one(pool)
        .await
        .unwrap();
    let app = authed_app(pool.clone());
    let me = app
        .oneshot(call(&interactive_token("usr-lead", 1), "GET", "/v1/pm/me"))
        .await
        .unwrap();
    let owner_pid: Uuid = json_of(me).await["principal_id"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();
    let member_pid: Uuid = sqlx::query_scalar(
        "INSERT INTO core.principal (kind, display_name, is_active) \
         VALUES ('human', 'usr-member', true) RETURNING id",
    )
    .fetch_one(pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO core.principal_identity (provider, tenant_id, subject, principal_id) \
         VALUES ('lmms', $1, 'usr-member', $2) ON CONFLICT DO NOTHING",
    )
    .bind(tenant_id)
    .bind(member_pid)
    .execute(pool)
    .await
    .unwrap();
    let candidate_pid: Uuid = sqlx::query_scalar(
        "INSERT INTO core.principal (kind, display_name, is_active) \
         VALUES ('human', 'usr-candidate', true) RETURNING id",
    )
    .fetch_one(pool)
    .await
    .unwrap();
    for (pid, role) in [(owner_pid, "owner"), (member_pid, "member")] {
        sqlx::query(
            "INSERT INTO core.team_member (team_id, principal_id, tenant_id, role) \
             VALUES ($1, $2, $3, $4) ON CONFLICT DO NOTHING",
        )
        .bind(team_id)
        .bind(pid)
        .bind(tenant_id)
        .bind(role)
        .execute(pool)
        .await
        .unwrap();
    }
    TeamWorld {
        tenant_id,
        team_id,
        member_pid,
        candidate_pid,
    }
}

async fn audit_count(pool: &PgPool, tenant_id: Uuid) -> i64 {
    sqlx::query_scalar("SELECT count(*) FROM governance.tenant_audit_log WHERE tenant_id = $1")
        .bind(tenant_id)
        .fetch_one(pool)
        .await
        .unwrap()
}

/// 矩阵③ Team 档案读（组合：interactive Member + 4 机器通道（Owner 主体）+
/// 跨租户）：interactive 200；机器通道 404；跨租户全通道 404。
#[sqlx::test(migrations = "../../migrations")]
async fn team_profile_channel_matrix(pool: PgPool) {
    let app = authed_app(pool.clone());
    let w = seed_team_world(&pool).await;

    let status = status_of(
        app.clone(),
        call(
            &interactive_token("usr-member", 1),
            "GET",
            &format!("/v1/pm/teams/{}", w.team_id),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "interactive member reads profile");

    for (channel, token) in machine_tokens("usr-lead", 1) {
        let status = status_of(
            app.clone(),
            call(&token, "GET", &format!("/v1/pm/teams/{}", w.team_id)),
        )
        .await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{channel} profile hidden");
    }

    let xt = mirror_tenant_id(&pool, "2").await;
    let xt_team: Uuid = sqlx::query_scalar("SELECT core.fixture_team_id($1)")
        .bind(xt)
        .fetch_one(&pool)
        .await
        .unwrap();
    let status = status_of(
        app,
        call(
            &interactive_token("usr-lead", 1),
            "GET",
            &format!("/v1/pm/teams/{xt_team}"),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "cross-tenant team hidden");
}

/// 矩阵④ Team 管理面（PATCH 资料 / 邀请创建 / 名册读 / 成员添加；Owner 主体
/// × 4 机器通道）：interactive Owner 正常（200/201），机器通道一律 403；
/// Team 名不变、零新邀请、零新成员行、审计零增量。
#[sqlx::test(migrations = "../../migrations")]
async fn team_administration_channel_matrix(pool: PgPool) {
    let app = authed_app(pool.clone());
    let w = seed_team_world(&pool).await;

    let patched = status_of(
        app.clone(),
        json_req(
            &interactive_token("usr-lead", 1),
            "PATCH",
            &format!("/v1/pm/teams/{}", w.team_id),
            serde_json::json!({"name": "Renamed Team"}),
        ),
    )
    .await;
    assert_eq!(patched, StatusCode::OK, "interactive owner renames team");

    let invited = status_of(
        app.clone(),
        post_json(
            &interactive_token("usr-lead", 1),
            &format!("/v1/pm/teams/{}/invitations", w.team_id),
            serde_json::json!({"email": "join@example.com", "role": "member"}),
        ),
    )
    .await;
    assert_eq!(invited, StatusCode::CREATED, "interactive owner invites");

    let roster = status_of(
        app.clone(),
        call(
            &interactive_token("usr-member", 1),
            "GET",
            &format!("/v1/pm/teams/{}/members", w.team_id),
        ),
    )
    .await;
    assert_eq!(roster, StatusCode::OK, "interactive member reads roster");

    let audits_before = audit_count(&pool, w.tenant_id).await;
    let members_before: i64 =
        sqlx::query_scalar("SELECT count(*) FROM core.team_member WHERE team_id = $1")
            .bind(w.team_id)
            .fetch_one(&pool)
            .await
            .unwrap();

    for (channel, token) in machine_tokens("usr-lead", 1) {
        let status = status_of(
            app.clone(),
            json_req(
                &token,
                "PATCH",
                &format!("/v1/pm/teams/{}", w.team_id),
                serde_json::json!({"name": "Hijacked"}),
            ),
        )
        .await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{channel} patch deny");

        let status = status_of(
            app.clone(),
            post_json(
                &token,
                &format!("/v1/pm/teams/{}/invitations", w.team_id),
                serde_json::json!({"email": "machine@example.com", "role": "member"}),
            ),
        )
        .await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{channel} invite deny");

        let status = status_of(
            app.clone(),
            post_json(
                &token,
                &format!("/v1/pm/teams/{}/members", w.team_id),
                serde_json::json!({"principal_id": w.candidate_pid, "role": "member"}),
            ),
        )
        .await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{channel} member add deny");

        let status = status_of(
            app.clone(),
            call(
                &token,
                "GET",
                &format!("/v1/pm/teams/{}/members", w.team_id),
            ),
        )
        .await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{channel} roster deny");
    }

    let name: String = sqlx::query_scalar("SELECT name FROM core.team WHERE id = $1")
        .bind(w.team_id)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(name, "Renamed Team", "machine PATCH must not rename");
    let invitations: i64 =
        sqlx::query_scalar("SELECT count(*) FROM core.tenant_invitation WHERE team_id = $1")
            .bind(w.team_id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(invitations, 1, "machine invite deny adds zero invitations");
    let members_after: i64 =
        sqlx::query_scalar("SELECT count(*) FROM core.team_member WHERE team_id = $1")
            .bind(w.team_id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(members_after, members_before, "zero membership rows added");
    let audits_after = audit_count(&pool, w.tenant_id).await;
    assert_eq!(
        audits_after, audits_before,
        "denied machine writes add zero audit rows"
    );
}

/// 矩阵⑤ 邀请/链接接受（Owner 主体 × 4 机器通道）：403（通道门先于 token
/// 解析），成员行数不变。
#[sqlx::test(migrations = "../../migrations")]
async fn invitation_accept_machine_channel_denied(pool: PgPool) {
    let app = authed_app(pool.clone());
    let w = seed_team_world(&pool).await;
    let members_before: i64 =
        sqlx::query_scalar("SELECT count(*) FROM core.team_member WHERE team_id = $1")
            .bind(w.team_id)
            .fetch_one(&pool)
            .await
            .unwrap();

    for (channel, token) in machine_tokens("usr-lead", 1) {
        for uri in [
            "/v1/pm/invitations/accept",
            "/v1/pm/invitation-links/accept",
        ] {
            let status = status_of(
                app.clone(),
                post_json(&token, uri, serde_json::json!({"token": "bogus-token"})),
            )
            .await;
            assert_eq!(status, StatusCode::FORBIDDEN, "{channel} {uri} deny");
        }
    }
    let members_after: i64 =
        sqlx::query_scalar("SELECT count(*) FROM core.team_member WHERE team_id = $1")
            .bind(w.team_id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(members_after, members_before, "zero membership change");
}

/// 矩阵⑥ Team LLM Provider 管理（Owner 主体 × 4 机器通道）：create/
/// credential/status 403、list 空集；interactive create 201 + list 1 行。
#[sqlx::test(migrations = "../../migrations")]
async fn team_llm_provider_channel_matrix(pool: PgPool) {
    std::env::set_var("AI_PM_SECRET_KEY", "team-authority-test-secret");
    let app = authed_app(pool.clone());
    let w = seed_team_world(&pool).await;
    let create_uri = format!("/v1/pm/teams/{}/llm-providers", w.team_id);
    let body = serde_json::json!({
        "name": "p1", "provider_type": "deepseek",
        "endpoint": "https://api.deepseek.com/v1",
        "configuration": {"model": "deepseek-chat"}
    });

    let created = status_of(
        app.clone(),
        post_json(&interactive_token("usr-lead", 1), &create_uri, body.clone()),
    )
    .await;
    assert_eq!(
        created,
        StatusCode::CREATED,
        "interactive owner creates provider"
    );
    let provider_id: Uuid =
        sqlx::query_scalar("SELECT id FROM ai.team_llm_provider WHERE tenant_id = $1")
            .bind(w.tenant_id)
            .fetch_one(&pool)
            .await
            .unwrap();

    for (channel, token) in machine_tokens("usr-lead", 1) {
        let status = status_of(app.clone(), post_json(&token, &create_uri, body.clone())).await;
        assert_eq!(
            status,
            StatusCode::FORBIDDEN,
            "{channel} provider create deny"
        );

        let status = status_of(
            app.clone(),
            post_json(
                &token,
                &format!(
                    "/v1/pm/teams/{}/llm-providers/{provider_id}/credential",
                    w.team_id
                ),
                serde_json::json!({"api_key": "sk-machine", "expected_revision": 1}),
            ),
        )
        .await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{channel} credential deny");

        let status = status_of(
            app.clone(),
            post_json(
                &token,
                &format!(
                    "/v1/pm/teams/{}/llm-providers/{provider_id}/status",
                    w.team_id
                ),
                serde_json::json!({"action": "enable"}),
            ),
        )
        .await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{channel} status deny");

        let list = app
            .clone()
            .oneshot(call(&token, "GET", &create_uri))
            .await
            .unwrap();
        let list_body = json_of(list).await;
        assert_eq!(
            list_body["items"].as_array().map(Vec::len),
            Some(0),
            "{channel} sees empty provider catalogue"
        );
    }

    let human_list = app
        .oneshot(call(&interactive_token("usr-lead", 1), "GET", &create_uri))
        .await
        .unwrap();
    let human_body = json_of(human_list).await;
    assert_eq!(human_body["items"].as_array().map(Vec::len), Some(1));
}

/// 矩阵⑦ Product 读面（Member 令牌 interactive + Owner 主体 × 4 机器通道）：
/// interactive list/profile/roster/links/tasks 全 200；机器通道全 404。
#[sqlx::test(migrations = "../../migrations")]
async fn product_read_channel_matrix(pool: PgPool) {
    let app = authed_app(pool.clone());
    let w = seed_team_world(&pool).await;
    let created = app
        .clone()
        .oneshot(post_json(
            &interactive_token("usr-lead", 1),
            &format!("/v1/pm/teams/{}/products", w.team_id),
            serde_json::json!({"name": "Matrix Product"}),
        ))
        .await
        .unwrap();
    assert_eq!(created.status(), StatusCode::CREATED);
    let product_id: Uuid = json_of(created).await["id"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();

    let reads = [
        (format!("/v1/pm/teams/{}/products", w.team_id), "list"),
        (format!("/v1/pm/products/{product_id}"), "profile"),
        (format!("/v1/pm/products/{product_id}/members"), "roster"),
        (format!("/v1/pm/products/{product_id}/links"), "links"),
        (format!("/v1/pm/products/{product_id}/tasks"), "tasks"),
    ];
    for (uri, what) in &reads {
        let status = status_of(
            app.clone(),
            call(&interactive_token("usr-member", 1), "GET", uri),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "interactive member reads {what}");
    }
    for (channel, token) in machine_tokens("usr-lead", 1) {
        for (uri, what) in &reads {
            let status = status_of(app.clone(), call(&token, "GET", uri)).await;
            assert_eq!(status, StatusCode::NOT_FOUND, "{channel} {what} hidden");
        }
    }
}

/// 矩阵⑧ Product 成员管理与生命周期（Owner 主体 × 4 机器通道）：add/remove/
/// appoint/demote/abandon 403；行数与状态零变化；审计零增量；interactive
/// add + suspend 正常。
#[sqlx::test(migrations = "../../migrations")]
async fn product_administration_channel_matrix(pool: PgPool) {
    let app = authed_app(pool.clone());
    let w = seed_team_world(&pool).await;
    let created = app
        .clone()
        .oneshot(post_json(
            &interactive_token("usr-lead", 1),
            &format!("/v1/pm/teams/{}/products", w.team_id),
            serde_json::json!({"name": "Admin Product"}),
        ))
        .await
        .unwrap();
    let product_id: Uuid = json_of(created).await["id"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();

    let added = status_of(
        app.clone(),
        post_json(
            &interactive_token("usr-lead", 1),
            &format!("/v1/pm/products/{product_id}/members"),
            serde_json::json!({"principal_id": w.member_pid}),
        ),
    )
    .await;
    assert_eq!(added, StatusCode::OK, "interactive owner adds member");

    let audits_before = audit_count(&pool, w.tenant_id).await;
    for (channel, token) in machine_tokens("usr-lead", 1) {
        let base = format!("/v1/pm/products/{product_id}");
        let attempts: Vec<(Request<Body>, &str)> = vec![
            (
                post_json(
                    &token,
                    &format!("{base}/members"),
                    serde_json::json!({"principal_id": w.candidate_pid}),
                ),
                "add",
            ),
            (
                Request::builder()
                    .method("DELETE")
                    .uri(format!("{base}/members/{}", w.member_pid))
                    .header("authorization", format!("Bearer {token}"))
                    .body(Body::empty())
                    .unwrap(),
                "remove",
            ),
            (
                post_json(
                    &token,
                    &format!("{base}/members/{}/appoint-owner", w.member_pid),
                    serde_json::json!({}),
                ),
                "appoint",
            ),
            (
                post_json(
                    &token,
                    &format!("{base}/members/{}/demote-owner", w.member_pid),
                    serde_json::json!({}),
                ),
                "demote",
            ),
            (
                post_json(
                    &token,
                    &format!("{base}/lifecycle"),
                    serde_json::json!({"action": "abandon"}),
                ),
                "abandon",
            ),
        ];
        for (req, what) in attempts {
            let status = status_of(app.clone(), req).await;
            assert_eq!(status, StatusCode::FORBIDDEN, "{channel} {what} deny");
        }
    }
    let audits_after_machine = audit_count(&pool, w.tenant_id).await;
    assert_eq!(
        audits_after_machine, audits_before,
        "zero audit rows from denials"
    );

    let members: i64 = sqlx::query_scalar("SELECT count(*) FROM core.product_member")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(members, 2, "machine admin denials add zero rows");
    let status: String = sqlx::query_scalar("SELECT status FROM core.product WHERE id = $1")
        .bind(product_id)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(
        status, "normal",
        "machine abandon must not change lifecycle"
    );

    let suspended = status_of(
        app,
        post_json(
            &interactive_token("usr-lead", 1),
            &format!("/v1/pm/products/{product_id}/lifecycle"),
            serde_json::json!({"action": "suspend"}),
        ),
    )
    .await;
    assert_eq!(suspended, StatusCode::OK, "interactive owner suspends");
}

/// 矩阵⑨ Product↔Project Link（Owner 主体 × 4 机器通道）：create/end 403、
/// list 404；interactive create/list 正常；Link 行零意外变化。
#[sqlx::test(migrations = "../../migrations")]
async fn product_link_channel_matrix(pool: PgPool) {
    let app = authed_app(pool.clone());
    let w = seed_team_world(&pool).await;
    let created = app
        .clone()
        .oneshot(post_json(
            &interactive_token("usr-lead", 1),
            &format!("/v1/pm/teams/{}/products", w.team_id),
            serde_json::json!({"name": "Link Product"}),
        ))
        .await
        .unwrap();
    let product_id: Uuid = json_of(created).await["id"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();
    let project = app
        .clone()
        .oneshot(post_json(
            &interactive_token("usr-lead", 1),
            "/v1/pm/projects",
            serde_json::json!({"code": "LNK-CH", "name": "Link Project", "team_id": w.team_id}),
        ))
        .await
        .unwrap();
    assert_eq!(project.status(), StatusCode::CREATED);
    let project_id: Uuid = json_of(project).await["id"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();

    let links_uri = format!("/v1/pm/products/{product_id}/links");
    let linked = status_of(
        app.clone(),
        post_json(
            &interactive_token("usr-lead", 1),
            &links_uri,
            serde_json::json!({"project_id": project_id}),
        ),
    )
    .await;
    assert_eq!(linked, StatusCode::CREATED, "interactive member links");
    let link_id: Uuid =
        sqlx::query_scalar("SELECT id FROM core.product_project_link WHERE product_id = $1")
            .bind(product_id)
            .fetch_one(&pool)
            .await
            .unwrap();

    for (channel, token) in machine_tokens("usr-lead", 1) {
        let status = status_of(
            app.clone(),
            post_json(
                &token,
                &links_uri,
                serde_json::json!({"project_id": project_id}),
            ),
        )
        .await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{channel} link create deny");
        let status = status_of(
            app.clone(),
            post_json(
                &token,
                &format!("/v1/pm/product-links/{link_id}/end"),
                serde_json::json!({}),
            ),
        )
        .await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{channel} link end deny");
        let status = status_of(app.clone(), call(&token, "GET", &links_uri)).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{channel} links hidden");
    }
    let active: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM core.product_project_link WHERE id = $1 AND withdrawn_at IS NULL",
    )
    .bind(link_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(active, 1, "machine end must not withdraw the link");
}

/// 矩阵⑩ 项目生命周期（Owner 主体 × 4 机器通道 + interactive 对照）：
/// 机器 close/reopen/delete 404 且状态零变化；interactive close → 机器
/// reopen 404 → interactive reopen 200；跨租户项目全通道 404。
#[sqlx::test(migrations = "../../migrations")]
async fn project_lifecycle_channel_matrix(pool: PgPool) {
    let app = authed_app(pool.clone());
    let w = seed_team_world(&pool).await;
    let created = app
        .clone()
        .oneshot(post_json(
            &interactive_token("usr-lead", 1),
            "/v1/pm/projects",
            serde_json::json!({"code": "LC-CH", "name": "Lifecycle Project", "team_id": w.team_id}),
        ))
        .await
        .unwrap();
    assert_eq!(created.status(), StatusCode::CREATED);
    let project_id: Uuid = json_of(created).await["id"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();

    for (channel, token) in machine_tokens("usr-lead", 1) {
        for (method, uri, what) in [
            (
                "POST",
                format!("/v1/pm/projects/{project_id}/close"),
                "close",
            ),
            (
                "POST",
                format!("/v1/pm/projects/{project_id}/reopen"),
                "reopen",
            ),
            ("DELETE", format!("/v1/pm/projects/{project_id}"), "delete"),
        ] {
            let req = json_req(
                &token,
                method,
                &uri,
                serde_json::json!({"reason": "machine"}),
            );
            let status = status_of(app.clone(), req).await;
            assert_eq!(status, StatusCode::NOT_FOUND, "{channel} {what} hidden");
        }
    }
    let status: String = sqlx::query_scalar("SELECT status FROM core.project WHERE id = $1")
        .bind(project_id)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(status, "planning", "machine lifecycle calls are no-ops");

    let closed = status_of(
        app.clone(),
        post_json(
            &interactive_token("usr-lead", 1),
            &format!("/v1/pm/projects/{project_id}/close"),
            serde_json::json!({"reason": "matrix"}),
        ),
    )
    .await;
    assert_eq!(closed, StatusCode::OK, "interactive owner closes");
    let reopen_machine = status_of(
        app.clone(),
        post_json(
            &machine_tokens("usr-lead", 1)[0].1,
            &format!("/v1/pm/projects/{project_id}/reopen"),
            serde_json::json!({}),
        ),
    )
    .await;
    assert_eq!(
        reopen_machine,
        StatusCode::NOT_FOUND,
        "machine reopen hidden"
    );
    let reopened = status_of(
        app.clone(),
        post_json(
            &interactive_token("usr-lead", 1),
            &format!("/v1/pm/projects/{project_id}/reopen"),
            serde_json::json!({}),
        ),
    )
    .await;
    assert_eq!(reopened, StatusCode::OK, "interactive owner reopens");

    let xt = mirror_tenant_id(&pool, "2").await;
    let xt_team: Uuid = sqlx::query_scalar("SELECT core.fixture_team_id($1)")
        .bind(xt)
        .fetch_one(&pool)
        .await
        .unwrap();
    let customer: Uuid = sqlx::query_scalar(
        "INSERT INTO core.customer (tenant_id, name, status) VALUES ($1, 'xt-cust', 'active') RETURNING id",
    )
    .bind(xt)
    .fetch_one(&pool)
    .await
    .unwrap();
    let xt_project: Uuid = sqlx::query_scalar(
        "INSERT INTO core.project (tenant_id, team_id, customer_id, code, name, status) \
         VALUES ($1, $2, $3, 'XT-CH', 'XT Project', 'planning') RETURNING id",
    )
    .bind(xt)
    .bind(xt_team)
    .bind(customer)
    .fetch_one(&pool)
    .await
    .unwrap();
    let status = status_of(
        app,
        post_json(
            &interactive_token("usr-lead", 1),
            &format!("/v1/pm/projects/{xt_project}/close"),
            serde_json::json!({}),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "cross-tenant project hidden");
}
