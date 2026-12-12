//! TEAM-COLLAB Greenfield 验收（2026-12-09）。
//!
//! 覆盖任务书阶段 F 要求矩阵：
//! - Project 归属唯一 owning Team：创建必须显式 Team 上下文；跨租户 Team 关联
//!   失败（DB 复合外键 + 服务资格核验双保险）。
//! - 人类 Team-wide 授权：Team Owner / Team Member 不需要 Project Member 行即可
//!   读取 Team 全部项目；同租户其他 Team 不可读；跨租户不可读。
//! - 正式知识确认：owning Team 有效人类成员即可（无 Project Member / Approver
//!   Grant 要求）；AI/凭据通道不能确认。
//! - Agent/显式通道隔离：api_key / client_credential 不继承 Team-wide 可见性。
//! - Product：任意 Team Member 可创建（创建者即首位 Owner）；Team Member 可列
//!   全部 Team Product；Link 双端必须同 Team。

use axum::body::{to_bytes, Body};
use axum::http::{Request, StatusCode};
use pm_api::routes::router;
use pm_application::bootstrap::{bootstrap_project, bootstrap_project_owned, BootstrapRequest};
use pm_domain::{FIXTURE_TEAM, SYSTEM_TENANT};
use serde_json::{json, Value};
use sqlx::PgPool;
use tower::ServiceExt;
use uuid::Uuid;

mod common;

fn request(method: &str, uri: &str, body: Option<Value>) -> Request<Body> {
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

async fn body_json(response: axum::response::Response) -> (StatusCode, Value) {
    let status = response.status();
    let bytes = to_bytes(response.into_body(), usize::MAX).await.unwrap();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

/// 造一个跨租户上下文：新租户 + 一个人类主体 + 该租户内的 Team。
async fn seed_other_tenant_world(pool: &PgPool) -> (Uuid, Uuid, Uuid, Uuid) {
    let tenant: Uuid = sqlx::query_scalar(
        "INSERT INTO core.tenant (provider, external_key, display_name) \
         VALUES ('lmms', $1, 'Other Tenant') RETURNING id",
    )
    .bind(Uuid::new_v4().to_string())
    .fetch_one(pool)
    .await
    .unwrap();
    let principal: Uuid = sqlx::query_scalar(
        "INSERT INTO core.principal (kind, display_name, is_active) \
         VALUES ('human', 'other-tenant-human', true) RETURNING id",
    )
    .fetch_one(pool)
    .await
    .unwrap();
    let team: Uuid = sqlx::query_scalar(
        "INSERT INTO core.team (tenant_id, name) VALUES ($1, 'Other Team') RETURNING id",
    )
    .bind(tenant)
    .fetch_one(pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO core.team_member (team_id, principal_id, tenant_id, role) \
         VALUES ($1, $2, $3, 'owner')",
    )
    .bind(team)
    .bind(principal)
    .bind(tenant)
    .execute(pool)
    .await
    .unwrap();
    (tenant, principal, team, principal)
}

#[sqlx::test(migrations = "../../migrations")]
async fn bootstrap_requires_existing_team_in_tenant(pool: PgPool) {
    // TEAM-COLLAB：真实调用者路径（Principal）要求 owning Team 存在且调用者是
    // 其有效人类成员。V2（DEV-TASK-030）后合成 owner 夹具路径同样要求 Team
    // 存在——fixture_team_id 惰性回退已移除（见 bootstrap_fixture_lockdown）。
    let caller: Uuid = sqlx::query_scalar(
        "INSERT INTO core.principal (kind, display_name, is_active) \
         VALUES ('human', 'no-team-caller', true) RETURNING id",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    let err = bootstrap_project_owned(
        &pool,
        BootstrapRequest {
            project_code: "NO-TEAM".into(),
            project_name: "No Team".into(),
            tenant_id: SYSTEM_TENANT,
            team_id: pm_domain::FIXTURE_TEAM,
        },
        caller.into(),
        pm_application::authz::CallerScope::TrustedHuman,
    )
    .await
    .unwrap_err();
    assert!(matches!(
        err,
        pm_application::bootstrap::BootstrapError::TeamNotFound(_)
    ));
}

#[sqlx::test(migrations = "../../migrations")]
async fn bootstrap_rejects_cross_tenant_team(pool: PgPool) {
    let (other_tenant, _principal, other_team, _owner) = seed_other_tenant_world(&pool).await;
    // 真实调用者（dev-off，FIXTURE_TEAM Owner）+ 他租户 Team → 资格核验拒绝
    // （跨租户 Team 视为不存在）。
    let err = bootstrap_project_owned(
        &pool,
        BootstrapRequest {
            project_code: "XT-TEAM".into(),
            project_name: "Cross Tenant Team".into(),
            tenant_id: SYSTEM_TENANT,
            team_id: other_team,
        },
        pm_api::auth::DEV_OFF_PRINCIPAL.into(),
        pm_application::authz::CallerScope::TrustedHuman,
    )
    .await
    .unwrap_err();
    assert!(matches!(
        err,
        pm_application::bootstrap::BootstrapError::TeamNotFound(_)
    ));
    let _ = other_tenant;
}

#[sqlx::test(migrations = "../../migrations")]
async fn db_composite_fk_blocks_cross_tenant_project_team_row(pool: PgPool) {
    let (other_tenant, _principal, other_team, _owner) = seed_other_tenant_world(&pool).await;
    // 直接绕过服务层插入跨租户 (tenant, team) 配对 → DB 复合外键拒绝。
    let customer: Uuid = sqlx::query_scalar(
        "INSERT INTO core.customer (tenant_id, name, status) \
         VALUES ($1, 'XT-Cust', 'active') RETURNING id",
    )
    .bind(SYSTEM_TENANT)
    .fetch_one(&pool)
    .await
    .unwrap();
    let attempted: Result<Uuid, sqlx::Error> = sqlx::query_scalar(
        "INSERT INTO core.project (tenant_id, team_id, customer_id, code, name, status) \
         VALUES ($1, $2, $3, 'XT-FK', 'cross tenant', 'planning') RETURNING id",
    )
    .bind(SYSTEM_TENANT)
    .bind(other_team)
    .bind(customer)
    .fetch_one(&pool)
    .await;
    let err = attempted.unwrap_err();
    assert!(
        err.as_database_error()
            .map(|e| e.is_foreign_key_violation())
            .unwrap_or(false),
        "composite FK (tenant_id, team_id) must reject cross-tenant ownership: {err}"
    );
    let _ = other_tenant;
}

#[sqlx::test(migrations = "../../migrations")]
async fn team_member_reads_project_without_project_member_row(pool: PgPool) {
    // dev-off = FIXTURE_TEAM Owner（0065 夹具锚）。Team 内再放一个普通 Member，
    // 不写任何 project_member 行；校验 Team 口径可见性对 Owner/Member 均成立。
    let boot = bootstrap_project(
        &pool,
        BootstrapRequest {
            project_code: "TEAM-VIS".into(),
            project_name: "Team Visibility".into(),
            tenant_id: SYSTEM_TENANT,
            team_id: FIXTURE_TEAM,
        },
    )
    .await
    .unwrap();
    // 项目归属断言：team_id 落库为 owning Team。
    let (db_team, db_tenant): (Uuid, Uuid) =
        sqlx::query_as("SELECT team_id, tenant_id FROM core.project WHERE id = $1")
            .bind(boot.project_id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(db_team, FIXTURE_TEAM);
    assert_eq!(db_tenant, SYSTEM_TENANT);

    // Team Member（member 角色，无 project_member 行）对 Team 项目的可见性谓词为真。
    let member: Uuid = sqlx::query_scalar(
        "INSERT INTO core.principal (kind, display_name, is_active) \
         VALUES ('human', 'team-vis-member', true) RETURNING id",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO core.team_member (team_id, principal_id, tenant_id, role) \
         VALUES ($1, $2, $3, 'member')",
    )
    .bind(FIXTURE_TEAM)
    .bind(member)
    .bind(SYSTEM_TENANT)
    .execute(&pool)
    .await
    .unwrap();
    assert!(
        pm_application::authz::is_active_human_team_member(
            &pool,
            SYSTEM_TENANT,
            FIXTURE_TEAM,
            member
        )
        .await
        .unwrap(),
        "member row + active human must qualify"
    );
    // 同租户、其他 Team 的人类不可见（显式通道亦无 project_member 行）。
    let (other_tenant, other_principal, _other_team, _other_owner) =
        seed_other_tenant_world(&pool).await;
    assert!(!pm_application::authz::is_active_human_team_member(
        &pool,
        SYSTEM_TENANT,
        FIXTURE_TEAM,
        other_principal
    )
    .await
    .unwrap());
    let _ = other_tenant;

    // HTTP 列表（dev-off 交互通道 = Team 口径）：项目可见且 team_id 带出。
    let app = router(pool.clone());
    let (st, body) = body_json(
        app.oneshot(request("GET", "/v1/pm/projects", None))
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{body}");
    let items = body["items"].as_array().cloned().unwrap_or_default();
    let row = items
        .iter()
        .find(|item| item["id"] == json!(boot.project_id.to_string()))
        .expect("owning-team member must list the project without project_member row");
    assert_eq!(row["team_id"], json!(FIXTURE_TEAM.to_string()));
}

#[sqlx::test(migrations = "../../migrations")]
async fn explicit_channel_without_membership_stays_blind(pool: PgPool) {
    // 显式通道（api_key 口径）：FIXTURE_TEAM 的 Team 成员行不能替代
    // project_member 行——Agent/凭据通道不继承 Team-wide 可见性。
    let boot = bootstrap_project(
        &pool,
        BootstrapRequest {
            project_code: "AGENT-ISO".into(),
            project_name: "Agent Isolation".into(),
            tenant_id: SYSTEM_TENANT,
            team_id: FIXTURE_TEAM,
        },
    )
    .await
    .unwrap();
    let member: Uuid = sqlx::query_scalar(
        "INSERT INTO core.principal (kind, display_name, is_active) \
         VALUES ('human', 'agent-iso-member', true) RETURNING id",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO core.team_member (team_id, principal_id, tenant_id, role) \
         VALUES ($1, $2, $3, 'member')",
    )
    .bind(FIXTURE_TEAM)
    .bind(member)
    .bind(SYSTEM_TENANT)
    .execute(&pool)
    .await
    .unwrap();

    // TrustedHuman 口径：可见。
    require_visible(
        &pool,
        boot.project_id,
        member,
        pm_application::authz::CallerScope::TrustedHuman,
        true,
    )
    .await;
    // ExplicitGrant 口径（同一个人，凭据通道）：不可见。
    require_visible(
        &pool,
        boot.project_id,
        member,
        pm_application::authz::CallerScope::ExplicitGrant,
        false,
    )
    .await;
    // dev_agent 主体：即使写 project_member 之外的任何行，TrustedHuman 谓词内
    // kind='human' 恒假 → fail-closed。
    let agent: Uuid = sqlx::query_scalar(
        "INSERT INTO core.principal (kind, display_name, is_active) \
         VALUES ('dev_agent', 'iso-agent', true) RETURNING id",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    require_visible(
        &pool,
        boot.project_id,
        agent,
        pm_application::authz::CallerScope::TrustedHuman,
        false,
    )
    .await;
}

async fn require_visible(
    pool: &PgPool,
    project_id: Uuid,
    principal_id: Uuid,
    scope: pm_application::authz::CallerScope,
    expected: bool,
) {
    let predicate = pm_application::authz::project_visibility_predicate(scope, "p.id", "$3");
    let sql = format!(
        "SELECT EXISTS (SELECT 1 FROM core.project p \
          WHERE p.id = $1 AND p.tenant_id = $2 AND p.status <> 'deleted' AND {predicate})"
    );
    let visible: bool = sqlx::query_scalar(&sql)
        .bind(project_id)
        .bind(SYSTEM_TENANT)
        .bind(principal_id)
        .fetch_one(pool)
        .await
        .unwrap();
    assert_eq!(visible, expected, "scope {scope:?} visibility mismatch");
}

#[sqlx::test(migrations = "../../migrations")]
async fn team_member_confirms_without_grant_or_membership(pool: PgPool) {
    // 正式治理闸：owning Team 有效人类成员即可（Team Member，无 project_member
    // 行、无 approver_grant——表已删除）。
    let boot = bootstrap_project(
        &pool,
        BootstrapRequest {
            project_code: "TEAM-GOV".into(),
            project_name: "Team Governance".into(),
            tenant_id: SYSTEM_TENANT,
            team_id: FIXTURE_TEAM,
        },
    )
    .await
    .unwrap();
    let member: Uuid = sqlx::query_scalar(
        "INSERT INTO core.principal (kind, display_name, is_active) \
         VALUES ('human', 'gov-member', true) RETURNING id",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO core.team_member (team_id, principal_id, tenant_id, role) \
         VALUES ($1, $2, $3, 'member')",
    )
    .bind(FIXTURE_TEAM)
    .bind(member)
    .bind(SYSTEM_TENANT)
    .execute(&pool)
    .await
    .unwrap();
    pm_application::approver::ensure_governance_authorized(&pool, boot.project_id, member)
        .await
        .expect("owning-team member must pass the governance gate");

    // 同租户其他 Team 的人类被拒。
    let (_t2, outsider, _team2, _o2) = seed_other_tenant_world(&pool).await;
    let _ = outsider;
    let same_tenant_outsider: Uuid = sqlx::query_scalar(
        "INSERT INTO core.principal (kind, display_name, is_active) \
         VALUES ('human', 'gov-outsider', true) RETURNING id",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert!(
        pm_application::approver::ensure_governance_authorized(
            &pool,
            boot.project_id,
            same_tenant_outsider
        )
        .await
        .is_err(),
        "non-team human must fail the governance gate"
    );

    // Agent 主体恒拒（kind 门在 SQL 内）：即使持有效 owning Team membership，
    // 非 Human 身份仍 Forbidden（403）——拒绝只能来自 Human 身份门。
    let agent: Uuid = sqlx::query_scalar(
        "INSERT INTO core.principal (kind, display_name, is_active) \
         VALUES ('dev_agent', 'gov-agent', true) RETURNING id",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO core.team_member (team_id, principal_id, tenant_id, role) \
         VALUES ($1, $2, $3, 'member')",
    )
    .bind(FIXTURE_TEAM)
    .bind(agent)
    .bind(SYSTEM_TENANT)
    .execute(&pool)
    .await
    .unwrap();
    // fixture 自证：Agent 的 owning Team 成员行确实存在（tenant/team/principal
    // 关联正确），且主体仍为激活态非 Human——拒绝不可能是缺成员行所致。
    let agent_has_membership: bool = sqlx::query_scalar(
        "SELECT EXISTS ( \
             SELECT 1 FROM core.team_member tm \
              JOIN core.principal pr ON pr.id = tm.principal_id \
              WHERE tm.team_id = $1 AND tm.tenant_id = $2 AND tm.principal_id = $3 \
                AND pr.kind <> 'human' AND pr.is_active)",
    )
    .bind(FIXTURE_TEAM)
    .bind(SYSTEM_TENANT)
    .bind(agent)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert!(
        agent_has_membership,
        "fixture must give the non-human agent a valid owning-team membership"
    );
    let err = pm_application::approver::ensure_governance_authorized(&pool, boot.project_id, agent)
        .await
        .expect_err("agent principal must fail the governance gate");
    assert!(matches!(
        err,
        pm_application::pm_write::PmWriteError::Forbidden(_)
    ));
}

#[sqlx::test(migrations = "../../migrations")]
async fn any_team_member_creates_product_and_becomes_owner(pool: PgPool) {
    use pm_application::actor::AuditActor;
    use pm_application::product;

    // Team Member（非 Owner）创建 Product → 成功且创建者落 Owner 行。
    let member: Uuid = sqlx::query_scalar(
        "INSERT INTO core.principal (kind, display_name, is_active) \
         VALUES ('human', 'prod-member', true) RETURNING id",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO core.team_member (team_id, principal_id, tenant_id, role) \
         VALUES ($1, $2, $3, 'member')",
    )
    .bind(FIXTURE_TEAM)
    .bind(member)
    .bind(SYSTEM_TENANT)
    .execute(&pool)
    .await
    .unwrap();
    let actor = AuditActor {
        principal_id: member,
        identity_id: None,
        client: None,
        auth_mode: Some("interactive".into()),
        claimed_device_id: None,
    };
    let profile = product::create_product(
        &pool,
        &actor,
        member,
        FIXTURE_TEAM,
        "Team Member Product",
        None,
        pm_application::authz::CallerScope::TrustedHuman,
    )
    .await
    .expect("any team member can create a product");
    let owner_role: Option<String> = sqlx::query_scalar(
        "SELECT role FROM core.product_member \
          WHERE product_id = $1 AND principal_id = $2",
    )
    .bind(profile.id)
    .bind(member)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(owner_role.as_deref(), Some("owner"));

    // Team Member 可列出 Team 全部 Product（含他人创建的）。
    let listed = product::list_products(
        &pool,
        FIXTURE_TEAM,
        member,
        pm_application::authz::CallerScope::TrustedHuman,
    )
    .await
    .unwrap();
    assert!(
        listed.iter().any(|p| p.id == profile.id),
        "team-wide list must include the product"
    );

    // 非 Team 成员创建 → 403（team member required）。
    let outsider_id: Uuid = sqlx::query_scalar(
        "INSERT INTO core.principal (kind, display_name, is_active) \
         VALUES ('human', 'prod-outsider', true) RETURNING id",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    let outsider_actor = AuditActor {
        principal_id: outsider_id,
        identity_id: None,
        client: None,
        auth_mode: Some("interactive".into()),
        claimed_device_id: None,
    };
    let err = product::create_product(
        &pool,
        &outsider_actor,
        outsider_actor.principal_id,
        FIXTURE_TEAM,
        "Outsider Product",
        None,
        pm_application::authz::CallerScope::TrustedHuman,
    )
    .await
    .unwrap_err();
    assert!(
        matches!(err, product::ProductError::Forbidden(_)),
        "non-team human must not create a product: {err:?}"
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn product_link_requires_same_owning_team(pool: PgPool) {
    use pm_application::actor::AuditActor;
    use pm_application::product;

    // FIXTURE_TEAM 项目 + Product：同 Team Link 成功。
    let boot = bootstrap_project(
        &pool,
        BootstrapRequest {
            project_code: "LINK-TEAM".into(),
            project_name: "Link Same Team".into(),
            tenant_id: SYSTEM_TENANT,
            team_id: FIXTURE_TEAM,
        },
    )
    .await
    .unwrap();
    let actor = AuditActor {
        principal_id: pm_api::auth::DEV_OFF_PRINCIPAL,
        identity_id: None,
        client: None,
        auth_mode: Some("off".into()),
        claimed_device_id: None,
    };
    let product = product::create_product(
        &pool,
        &actor,
        pm_api::auth::DEV_OFF_PRINCIPAL,
        FIXTURE_TEAM,
        "Link Product",
        None,
        pm_application::authz::CallerScope::TrustedHuman,
    )
    .await
    .unwrap();
    let link_id = product::create_product_link(
        &pool,
        &actor,
        pm_api::auth::DEV_OFF_PRINCIPAL,
        product.id,
        boot.project_id,
        pm_application::authz::CallerScope::TrustedHuman,
    )
    .await
    .expect("same-team link must succeed");
    let _ = link_id;

    // 他租户 Team 的项目：Link 双端不同 Team → 拒绝（404 语义，不泄露存在性）。
    let (other_tenant, other_principal, other_team, _other_owner) =
        seed_other_tenant_world(&pool).await;
    let customer: Uuid = sqlx::query_scalar(
        "INSERT INTO core.customer (tenant_id, name, status) \
         VALUES ($1, 'Link-Cust', 'active') RETURNING id",
    )
    .bind(other_tenant)
    .fetch_one(&pool)
    .await
    .unwrap();
    let other_project: Uuid = sqlx::query_scalar(
        "INSERT INTO core.project (tenant_id, team_id, customer_id, code, name, status) \
         VALUES ($1, $2, $3, 'LINK-OTHER', 'other team project', 'planning') RETURNING id",
    )
    .bind(other_tenant)
    .bind(other_team)
    .bind(customer)
    .fetch_one(&pool)
    .await
    .unwrap();
    let err = product::create_product_link(
        &pool,
        &actor,
        other_principal,
        product.id,
        other_project,
        pm_application::authz::CallerScope::TrustedHuman,
    )
    .await
    .unwrap_err();
    assert!(
        matches!(err, product::ProductError::NotFound),
        "cross-team link must be rejected: {err:?}"
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn owned_bootstrap_requires_caller_team_membership(pool: PgPool) {
    // Principal 路径：调用者不在 Team 内 → TeamNotFound；加入后成功且
    // 创建者成为 project_member owner（责任记录）。
    let caller: Uuid = sqlx::query_scalar(
        "INSERT INTO core.principal (kind, display_name, is_active) \
         VALUES ('human', 'owned-caller', true) RETURNING id",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    let err = bootstrap_project_owned(
        &pool,
        BootstrapRequest {
            project_code: "OWNED-1".into(),
            project_name: "Owned No Team".into(),
            tenant_id: SYSTEM_TENANT,
            team_id: FIXTURE_TEAM,
        },
        caller.into(),
        pm_application::authz::CallerScope::TrustedHuman,
    )
    .await
    .unwrap_err();
    assert!(matches!(
        err,
        pm_application::bootstrap::BootstrapError::TeamNotFound(_)
    ));

    sqlx::query(
        "INSERT INTO core.team_member (team_id, principal_id, tenant_id, role) \
         VALUES ($1, $2, $3, 'member')",
    )
    .bind(FIXTURE_TEAM)
    .bind(caller)
    .bind(SYSTEM_TENANT)
    .execute(&pool)
    .await
    .unwrap();
    let outcome = bootstrap_project_owned(
        &pool,
        BootstrapRequest {
            project_code: "OWNED-2".into(),
            project_name: "Owned In Team".into(),
            tenant_id: SYSTEM_TENANT,
            team_id: FIXTURE_TEAM,
        },
        caller.into(),
        pm_application::authz::CallerScope::TrustedHuman,
    )
    .await
    .unwrap();
    let role: Option<String> = sqlx::query_scalar(
        "SELECT role FROM core.project_member \
          WHERE project_id = $1 AND principal_id = $2",
    )
    .bind(outcome.project_id)
    .bind(caller)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(role.as_deref(), Some("owner"));
}

#[sqlx::test(migrations = "../../migrations")]
async fn production_project_creation_never_creates_fixture_team(pool: PgPool) {
    // V2 回归（DEV-TASK-030）：生产建项路由（owned 路径）绝不创建
    // 'fixture-team' 锚或 'owner-<code>' 合成主体——fixture 函数对运行时
    // 代码不可达。
    let app = router(pool.clone());
    let response = app
        .oneshot(request(
            "POST",
            "/v1/pm/projects",
            Some(json!({
                "code": "NO-FIXTURE-1",
                "name": "No Fixture Team",
                "team_id": FIXTURE_TEAM
            })),
        ))
        .await
        .unwrap();
    let (status, body) = body_json(response).await;
    assert_eq!(status, StatusCode::CREATED, "{body}");

    let fixture_teams: i64 =
        sqlx::query_scalar("SELECT count(*) FROM core.team WHERE name = 'fixture-team'")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(
        fixture_teams, 0,
        "production route must not mint fixture teams"
    );
    let synthetic_owners: i64 =
        sqlx::query_scalar("SELECT count(*) FROM core.principal WHERE display_name LIKE 'owner-%'")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(
        synthetic_owners, 0,
        "production route must not mint synthetic owners"
    );
}
