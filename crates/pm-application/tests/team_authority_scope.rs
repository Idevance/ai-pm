//! DEV-TASK-047：应用服务层「通道 scope 必填」回归证明。
//!
//! 类型层面：所有在围服务方法的 `CallerScope` 参数为**必填**（无 `Option`、
//! 无缺省、无 principal kind/ID 推断——省略参数即编译失败，本套件与
//! DEV-TASK-046 的调用方适配即为证据）。运行时层面：直接绕过 REST handler
//! 调用服务时，`ExplicitGrant` 通道一律被拒、`TrustedHuman` 保持既有行为；
//! 拒绝发生在任何业务行写入/审计之前（零副作用断言）。
//!
//! 覆盖面（DEV-TASK-047 验收「Application-service tests prove typed scope
//! is mandatory」）：team_onboarding（建团/档案/资料/邀请面）、product
//!（创建/读面/成员面/生命周期/Link/任务聚合/项目级产品读）、bootstrap
//!（真实调用者建项）、authz（is_project_team_owner）。Team 成员写事务
//!（MemberRepo::apply_change）的通道拒绝在 pm-infrastructure 测试套件
//! `member_repo_channel_scope.rs` 覆盖（trait 实现所在 crate）。

use pm_application::actor::AuditActor;
use pm_application::authz::CallerScope;
use pm_application::bootstrap::{bootstrap_project_owned, BootstrapRequest};
use pm_application::product;
use pm_application::team_onboarding as svc;
use sqlx::PgPool;
use uuid::Uuid;

const TRUSTED: CallerScope = CallerScope::TrustedHuman;
const EXPLICIT: CallerScope = CallerScope::ExplicitGrant;

/// 独立租户（V1 one-Team-per-Tenant：SYSTEM_TENANT 已被 fixture 锚 Team 占用，
/// create_team 测试用全新租户）。
async fn fresh_tenant(pool: &PgPool) -> Uuid {
    sqlx::query_scalar(
        "INSERT INTO core.tenant (provider, external_key, display_name)          VALUES ('lmms', $1, $1) RETURNING id",
    )
    .bind(Uuid::new_v4().to_string())
    .fetch_one(pool)
    .await
    .unwrap()
}

/// 激活 human principal（无 Team 行；建团自助路径自带激活）。
async fn lone_human(pool: &PgPool, name: &str) -> Uuid {
    sqlx::query_scalar(
        "INSERT INTO core.principal (kind, display_name, is_active)          VALUES ('human', $1, true) RETURNING id",
    )
    .bind(name)
    .fetch_one(pool)
    .await
    .unwrap()
}

/// 系统租户 fixture Team 下种一个项目（含独立 customer 行）。
async fn seed_project(pool: &PgPool, code: &str, name: &str) -> Uuid {
    let customer: Uuid = sqlx::query_scalar(
        "INSERT INTO core.customer (tenant_id, name, status)          VALUES ($1, $2, 'placeholder') RETURNING id",
    )
    .bind(pm_domain::SYSTEM_TENANT)
    .bind(format!("cust-{code}"))
    .fetch_one(pool)
    .await
    .unwrap();
    sqlx::query_scalar(
        "INSERT INTO core.project (tenant_id, team_id, customer_id, code, name, status)          VALUES ($1, $2, $3, $4, $5, 'planning') RETURNING id",
    )
    .bind(pm_domain::SYSTEM_TENANT)
    .bind(pm_domain::FIXTURE_TEAM)
    .bind(customer)
    .bind(code)
    .bind(name)
    .fetch_one(pool)
    .await
    .unwrap()
}

fn actor(pid: Uuid, mode: &str) -> AuditActor {
    AuditActor {
        principal_id: pid,
        identity_id: None,
        client: None,
        auth_mode: Some(mode.to_string()),
        claimed_device_id: None,
    }
}

/// 系统租户内种一个激活 human + fixture Team 成员行。
async fn seed_human(pool: &PgPool, name: &str, role: &str) -> Uuid {
    let pid: Uuid = sqlx::query_scalar(
        "INSERT INTO core.principal (kind, display_name, is_active) \
         VALUES ('human', $1, true) RETURNING id",
    )
    .bind(name)
    .fetch_one(pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO core.team_member (team_id, principal_id, tenant_id, role) \
         VALUES ($1, $2, $3, $4)",
    )
    .bind(pm_domain::FIXTURE_TEAM)
    .bind(pid)
    .bind(pm_domain::SYSTEM_TENANT)
    .bind(role)
    .execute(pool)
    .await
    .unwrap();
    pid
}

// ─────────────────────────────────────────────────────────── team_onboarding

#[sqlx::test(migrations = "../../migrations")]
async fn create_team_requires_trusted_human_scope(pool: PgPool) {
    let pid = lone_human(&pool, "scope-owner").await;
    let tenant = fresh_tenant(&pool).await;
    // ExplicitGrant：先于任何租户改写/Team 行/member 行/审计拒绝。
    let err = svc::create_team(
        &pool,
        &actor(pid, "api_key"),
        pid,
        tenant,
        svc::CreateTeamRequest {
            name: "Machine Team".into(),
            slug: None,
            description: None,
        },
        EXPLICIT,
    )
    .await
    .unwrap_err();
    assert!(matches!(err, svc::TeamOnboardingError::Forbidden(_)));
    let teams: i64 = sqlx::query_scalar("SELECT count(*) FROM core.team WHERE tenant_id = $1")
        .bind(tenant)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(
        teams, 0,
        "denied machine create leaves zero teams in its tenant"
    );

    // TrustedHuman：同主体成功（既有自助建团行为不回归）。
    svc::create_team(
        &pool,
        &actor(pid, "interactive"),
        pid,
        tenant,
        svc::CreateTeamRequest {
            name: "Human Team".into(),
            slug: None,
            description: None,
        },
        TRUSTED,
    )
    .await
    .expect("trusted human may claim team");
}

#[sqlx::test(migrations = "../../migrations")]
async fn team_profile_requires_trusted_human_and_membership(pool: PgPool) {
    let owner = lone_human(&pool, "profile-owner").await;
    let tenant = fresh_tenant(&pool).await;
    let team_id = svc::create_team(
        &pool,
        &actor(owner, "interactive"),
        owner,
        tenant,
        svc::CreateTeamRequest {
            name: "Profile Team".into(),
            slug: None,
            description: None,
        },
        TRUSTED,
    )
    .await
    .unwrap()
    .id;

    // 机器通道 → None（隐藏资源，不泄露 Team 存在性）。
    assert!(svc::team_profile(&pool, team_id, owner, EXPLICIT)
        .await
        .unwrap()
        .is_none());
    // 非成员真人 → None。
    let outsider: Uuid = sqlx::query_scalar(
        "INSERT INTO core.principal (kind, display_name, is_active) \
         VALUES ('human', 'profile-outsider', true) RETURNING id",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert!(svc::team_profile(&pool, team_id, outsider, TRUSTED)
        .await
        .unwrap()
        .is_none());
    // 成员真人 → Some（既有行为不回归）。
    assert!(
        svc::team_profile(&pool, team_id, owner, TRUSTED)
            .await
            .unwrap()
            .is_some(),
        "active member reads team profile"
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn invitation_administration_requires_trusted_human_scope(pool: PgPool) {
    let owner = lone_human(&pool, "invite-owner").await;
    let tenant = fresh_tenant(&pool).await;
    let team_id = svc::create_team(
        &pool,
        &actor(owner, "interactive"),
        owner,
        tenant,
        svc::CreateTeamRequest {
            name: "Invite Team".into(),
            slug: None,
            description: None,
        },
        TRUSTED,
    )
    .await
    .unwrap()
    .id;

    // ExplicitGrant 建邀请 → Forbidden，零邀请行。
    let err = svc::create_invitation(
        &pool,
        &actor(owner, "service"),
        team_id,
        svc::CreateInvitationRequest {
            email: "join@example.com".into(),
            role: "member".into(),
        },
        EXPLICIT,
    )
    .await
    .unwrap_err();
    assert!(matches!(err, svc::TeamOnboardingError::Forbidden(_)));
    // ExplicitGrant 撤销/建链接/列表面 → 拒绝或空集。
    assert!(svc::list_invitations(&pool, team_id, EXPLICIT)
        .await
        .unwrap()
        .is_empty());
    let err = svc::create_invitation_link(
        &pool,
        &actor(owner, "api_key"),
        team_id,
        svc::CreateLinkRequest {
            default_role: None,
            max_uses: None,
            expires_at: None,
        },
        EXPLICIT,
    )
    .await
    .unwrap_err();
    assert!(matches!(err, svc::TeamOnboardingError::Forbidden(_)));
    let invitations: i64 = sqlx::query_scalar("SELECT count(*) FROM core.tenant_invitation")
        .fetch_one(&pool)
        .await
        .unwrap();
    let links: i64 = sqlx::query_scalar("SELECT count(*) FROM core.tenant_invitation_link")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(
        (invitations, links),
        (0, 0),
        "zero onboarding rows on denial"
    );

    // TrustedHuman：建邀请正常（既有行为不回归）。
    svc::create_invitation(
        &pool,
        &actor(owner, "interactive"),
        team_id,
        svc::CreateInvitationRequest {
            email: "join@example.com".into(),
            role: "member".into(),
        },
        TRUSTED,
    )
    .await
    .expect("trusted human may invite");
}

// ─────────────────────────────────────────────────────────── product

#[sqlx::test(migrations = "../../migrations")]
async fn product_service_rejects_explicit_grant_across_surface(pool: PgPool) {
    let member = seed_human(&pool, "product-member", "member").await;
    let a = actor(member, "interactive");

    // TrustedHuman 建一个 Product 作为对照组。
    let p = product::create_product(
        &pool,
        &a,
        member,
        pm_domain::FIXTURE_TEAM,
        "Scope Product",
        None,
        TRUSTED,
    )
    .await
    .unwrap();
    let project_id = seed_project(&pool, "SCOPE-1", "Scope Project").await;
    let link_id = product::create_product_link(&pool, &a, member, p.id, project_id, TRUSTED)
        .await
        .unwrap();

    // 读面：ExplicitGrant → NotFound（隐藏资源契约）。
    assert!(matches!(
        product::list_products(&pool, pm_domain::FIXTURE_TEAM, member, EXPLICIT).await,
        Err(product::ProductError::NotFound)
    ));
    assert!(matches!(
        product::product_profile(&pool, p.id, member, EXPLICIT).await,
        Err(product::ProductError::NotFound)
    ));
    assert!(matches!(
        product::list_product_members(&pool, p.id, member, EXPLICIT).await,
        Err(product::ProductError::NotFound)
    ));
    assert!(matches!(
        product::list_product_links(&pool, p.id, member, EXPLICIT).await,
        Err(product::ProductError::NotFound)
    ));
    assert!(matches!(
        product::list_product_tasks(&pool, p.id, member, EXPLICIT).await,
        Err(product::ProductError::NotFound)
    ));

    // 写面：ExplicitGrant → Forbidden（零状态迁移/零行/零审计）。
    let err = product::set_product_lifecycle(&pool, &a, member, p.id, "suspend", EXPLICIT)
        .await
        .unwrap_err();
    assert!(matches!(err, product::ProductError::Forbidden(_)));
    let err = product::create_product_link(&pool, &a, member, p.id, project_id, EXPLICIT)
        .await
        .unwrap_err();
    assert!(matches!(err, product::ProductError::Forbidden(_)));
    let err = product::end_product_link(&pool, &a, member, link_id, EXPLICIT)
        .await
        .unwrap_err();
    assert!(matches!(err, product::ProductError::Forbidden(_)));

    // 成员面：ExplicitGrant → 规则拒绝（事务回滚通道，HTTP 层映射 403）。
    let target = seed_human(&pool, "product-target", "member").await;
    let err = product::add_product_member(&pool, &a, member, p.id, target, EXPLICIT)
        .await
        .unwrap_err();
    let rule_denied = matches!(
        &err,
        product::ProductError::RuleRejected(code, _) if code == "trusted_human_required"
    );
    assert!(rule_denied, "member ops deny via rule rejection: {err:?}");

    // 零副作用核对：product 状态、成员行、Link 行均未被机器通道触碰。
    let status: String = sqlx::query_scalar("SELECT status FROM core.product WHERE id = $1")
        .bind(p.id)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(status, "normal");
    let members: i64 = sqlx::query_scalar("SELECT count(*) FROM core.product_member")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(members, 1, "only the creator owner row exists");
    let links: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM core.product_project_link WHERE withdrawn_at IS NULL",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(links, 1, "link untouched by machine channel");
}

#[sqlx::test(migrations = "../../migrations")]
async fn project_scoped_products_keeps_explicit_grant_reference(pool: PgPool) {
    let member = seed_human(&pool, "projprod-member", "member").await;
    let project_id = seed_project(&pool, "PP-1", "PP Project").await;
    // 机器通道 + 显式 project_member 行 → 项目限定读面保持 reference 行为。
    sqlx::query(
        "INSERT INTO core.project_member (tenant_id, project_id, principal_id, role) \
         VALUES ($1, $2, $3, 'member')",
    )
    .bind(pm_domain::SYSTEM_TENANT)
    .bind(project_id)
    .bind(member)
    .execute(&pool)
    .await
    .unwrap();
    let rows = product::list_project_products(
        &pool,
        pm_domain::SYSTEM_TENANT,
        project_id,
        member,
        EXPLICIT,
    )
    .await
    .unwrap();
    assert!(rows.is_empty(), "visible project with zero links");
    // 无成员行的机器主体 → NotFound（既有 project_member 授权不回归）。
    let outsider = seed_human(&pool, "projprod-outsider", "member").await;
    assert!(matches!(
        product::list_project_products(
            &pool,
            pm_domain::SYSTEM_TENANT,
            project_id,
            outsider,
            EXPLICIT
        )
        .await,
        Err(product::ProductError::NotFound)
    ));
}

// ─────────────────────────────────────────────────────────── bootstrap / authz

#[sqlx::test(migrations = "../../migrations")]
async fn owned_bootstrap_and_lifecycle_require_trusted_human(pool: PgPool) {
    let owner = seed_human(&pool, "boot-owner", "owner").await;

    // ExplicitGrant 建项 → ExplicitGrantDenied，零 project 行。
    let err = bootstrap_project_owned(
        &pool,
        BootstrapRequest {
            project_code: "BOOT-CH".into(),
            project_name: "Boot Channel".into(),
            tenant_id: pm_domain::SYSTEM_TENANT,
            team_id: pm_domain::FIXTURE_TEAM,
        },
        owner.into(),
        EXPLICIT,
    )
    .await
    .unwrap_err();
    assert!(matches!(
        err,
        pm_application::bootstrap::BootstrapError::ExplicitGrantDenied
    ));
    let projects: i64 = sqlx::query_scalar("SELECT count(*) FROM core.project")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(projects, 0, "denied machine bootstrap leaves zero projects");

    // TrustedHuman 建项成功（真实调用者路径不回归）。
    let outcome = bootstrap_project_owned(
        &pool,
        BootstrapRequest {
            project_code: "BOOT-TH".into(),
            project_name: "Boot Trusted".into(),
            tenant_id: pm_domain::SYSTEM_TENANT,
            team_id: pm_domain::FIXTURE_TEAM,
        },
        owner.into(),
        TRUSTED,
    )
    .await
    .unwrap();

    // is_project_team_owner：ExplicitGrant → false（生命周期闸拒绝机器通道，
    // 上层保持 404 契约）；TrustedHuman Owner → true。
    assert!(!pm_application::authz::is_project_team_owner(
        &pool,
        pm_domain::SYSTEM_TENANT,
        outcome.project_id,
        owner,
        EXPLICIT
    )
    .await
    .unwrap());
    assert!(pm_application::authz::is_project_team_owner(
        &pool,
        pm_domain::SYSTEM_TENANT,
        outcome.project_id,
        owner,
        TRUSTED
    )
    .await
    .unwrap());
}
