//! Goal-chat Domain Context 服务层测试（DEV-TASK-119）。
//!
//! 覆盖（Owner 契约 14 条验收映射，服务层部分）：
//! - 解析器注册表：delivery 真实解析（requirement/work_package 真实权威版本）；
//!   kb/pc/projc 显式 unavailable（authoritative_source_not_connected，不伪造）；
//!   未注册 authority → unknown_domain_object_authority。
//! - 激活：幂等 upsert / deactivate 落显式 inactive 行（保留历史）。
//! - 认知信封 v2：非权威标记（验收 4）/ 默认摘要剥离 detail / 旧裸形状容错读取。
//! - CAS 并发围栏（验收 14 第二道）：版本被并发推进后 CAS 失败 →
//!   digest_superseded，原认知保留。
//! - 权限基线（验收 13）：跨租户统一 404。

use pm_application::bootstrap::{bootstrap_project, BootstrapRequest};
use pm_application::goal_chat::activation::{
    activate_domain_object, deactivate_domain_object, list_activations, ActivateDomainObjectRequest,
};
use pm_application::goal_chat::cognition::{
    build_envelope, load_subject_cognition, read_digest_view, write_digest_bump_tx,
    write_digest_cas_tx,
};
use pm_application::goal_chat::domain_object::{
    get_domain_object, list_domain_objects, Availability, DomainObjectRef, DomainObjectScope,
    ResolverRegistry,
};
use pm_application::goal_chat::{
    create_goal_chat, ActingPrincipal, CreateGoalChatRequest, GoalChatError, OwnerScope,
};
use sqlx::PgPool;
use uuid::Uuid;

/// 建项目 + 交互人类 principal（owning-Team 成员）+ Project-scoped Goal-chat。
async fn fixture(pool: &PgPool, code: &str) -> (Uuid, Uuid, ActingPrincipal<'static>) {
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
    let principal = Uuid::new_v4();
    sqlx::query("INSERT INTO core.principal (id, kind, display_name, is_active) VALUES ($1, 'human', 'domain-context-test', true)")
        .bind(principal)
        .execute(pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO core.team_member (team_id, principal_id, tenant_id, role) VALUES ($1, $2, $3, 'member')")
        .bind(pm_domain::FIXTURE_TEAM)
        .bind(principal)
        .bind(pm_domain::SYSTEM_TENANT)
        .execute(pool)
        .await
        .unwrap();
    let acting = ActingPrincipal {
        tenant_id: pm_domain::SYSTEM_TENANT,
        principal_id: principal,
        auth_mode: "interactive",
    };
    let gc = create_goal_chat(
        pool,
        &acting,
        CreateGoalChatRequest {
            owner_scope: OwnerScope::Project(boot.project_id),
        },
    )
    .await
    .unwrap();
    (gc.id, gc.current_subject_id, acting)
}

/// 种子一条真实 delivery.requirement（验收 1/2 的权威来源）。
async fn seed_requirement(pool: &PgPool, tenant_id: Uuid, project_id: Uuid) -> (Uuid, String) {
    let id = Uuid::new_v4();
    let code = format!("REQ-{}", id.simple());
    sqlx::query(
        "INSERT INTO delivery.requirement (id, tenant_id, project_id, code, title) \
         VALUES ($1, $2, $3, $4, '真实需求标题')",
    )
    .bind(id)
    .bind(tenant_id)
    .bind(project_id)
    .bind(&code)
    .execute(pool)
    .await
    .unwrap();
    (id, code)
}

fn ref_of(authority: &str, object_type: &str, object_id: &str) -> DomainObjectRef {
    DomainObjectRef {
        authority: authority.to_string(),
        object_type: object_type.to_string(),
        object_id: object_id.to_string(),
    }
}

// ───────────────────────────── P1：OwnerScope 归属边界（跨 Project 不泄露）

/// 带可辨识标题的 requirement 种子（越权断言用：标题字符串不得出现在响应中）。
async fn seed_requirement_titled(
    pool: &PgPool,
    tenant_id: Uuid,
    project_id: Uuid,
    title: &str,
    row_revision: i64,
) -> Uuid {
    let id = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO delivery.requirement (id, tenant_id, project_id, code, title, row_revision) \
         VALUES ($1, $2, $3, $4, $5, $6)",
    )
    .bind(id)
    .bind(tenant_id)
    .bind(project_id)
    .bind(format!("REQ-{}", id.simple()))
    .bind(title)
    .bind(row_revision)
    .execute(pool)
    .await
    .unwrap();
    id
}

/// 带可辨识 code 的 work_package 种子。
async fn seed_work_package_titled(
    pool: &PgPool,
    tenant_id: Uuid,
    project_id: Uuid,
    code: &str,
) -> Uuid {
    let id = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO delivery.work_package (id, tenant_id, project_id, code, doc_key) \
         VALUES ($1, $2, $3, $4, 'docs/wp.md')",
    )
    .bind(id)
    .bind(tenant_id)
    .bind(project_id)
    .bind(code)
    .execute(pool)
    .await
    .unwrap();
    id
}

/// P1 夹具：同租户 Project A / Project B + A 的 GoalChat + 三类对象。
/// A requirement（可辨识标题/版本 7）、B requirement（标题/版本 42）、B work_package。
struct CrossScopeFixture {
    goal_chat_id: Uuid,
    subject_id: Uuid,
    acting: ActingPrincipal<'static>,
    project_a: Uuid,
    requirement_a: Uuid,
    requirement_b: Uuid,
    work_package_b: Uuid,
}

async fn cross_scope_fixture(pool: &PgPool, code: &str) -> CrossScopeFixture {
    let boot_a = bootstrap_project(
        pool,
        BootstrapRequest {
            project_code: format!("{code}-A"),
            project_name: format!("{code}-a"),
            tenant_id: pm_domain::SYSTEM_TENANT,
            team_id: pm_domain::FIXTURE_TEAM,
        },
    )
    .await
    .unwrap();
    let boot_b = bootstrap_project(
        pool,
        BootstrapRequest {
            project_code: format!("{code}-B"),
            project_name: format!("{code}-b"),
            tenant_id: pm_domain::SYSTEM_TENANT,
            team_id: pm_domain::FIXTURE_TEAM,
        },
    )
    .await
    .unwrap();
    let principal = Uuid::new_v4();
    sqlx::query("INSERT INTO core.principal (id, kind, display_name, is_active) VALUES ($1, 'human', 'scope-test', true)")
        .bind(principal)
        .execute(pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO core.team_member (team_id, principal_id, tenant_id, role) VALUES ($1, $2, $3, 'member')")
        .bind(pm_domain::FIXTURE_TEAM)
        .bind(principal)
        .bind(pm_domain::SYSTEM_TENANT)
        .execute(pool)
        .await
        .unwrap();
    let acting = ActingPrincipal {
        tenant_id: pm_domain::SYSTEM_TENANT,
        principal_id: principal,
        auth_mode: "interactive",
    };
    let gc = create_goal_chat(
        pool,
        &acting,
        CreateGoalChatRequest {
            owner_scope: OwnerScope::Project(boot_a.project_id),
        },
    )
    .await
    .unwrap();
    let requirement_a = seed_requirement_titled(
        pool,
        pm_domain::SYSTEM_TENANT,
        boot_a.project_id,
        "Project A 需求标题",
        7,
    )
    .await;
    let requirement_b = seed_requirement_titled(
        pool,
        pm_domain::SYSTEM_TENANT,
        boot_b.project_id,
        "Project B 需求标题",
        42,
    )
    .await;
    let work_package_b = seed_work_package_titled(
        pool,
        pm_domain::SYSTEM_TENANT,
        boot_b.project_id,
        "WP-PROJECT-B-CODE",
    )
    .await;
    CrossScopeFixture {
        goal_chat_id: gc.id,
        subject_id: gc.current_subject_id,
        acting,
        project_a: boot_a.project_id,
        requirement_a,
        requirement_b,
        work_package_b,
    }
}

async fn activate_ref(
    pool: &PgPool,
    acting: &ActingPrincipal<'_>,
    gc: Uuid,
    subject: Uuid,
    r: &DomainObjectRef,
) {
    activate_domain_object(
        pool,
        acting,
        gc,
        subject,
        ActivateDomainObjectRequest {
            authority: r.authority.clone(),
            object_type: r.object_type.clone(),
            object_id: r.object_id.clone(),
        },
    )
    .await
    .unwrap();
}

fn json_of<T: serde::Serialize>(value: &T) -> String {
    serde_json::to_string(value).unwrap()
}

/// 测试一（P1）：跨 Project 对象激活到 A 的 Subject 后，列表绝不返回 B 的
/// 标题/状态/版本/时间；A 的合法对象照常解析（正常路径正向断言同在此）。
#[sqlx::test(migrations = "../../migrations")]
async fn cross_project_object_never_leaks_via_list(pool: PgPool) {
    let f = cross_scope_fixture(&pool, "GC-P1-LIST").await;
    let registry = ResolverRegistry::alpha_default();

    // Project B 的 requirement 与 work_package UUID 激活到 Project A 的 Subject
    //（绑定是 Goal-chat 侧事实；安全边界在解析器）。
    activate_ref(
        &pool,
        &f.acting,
        f.goal_chat_id,
        f.subject_id,
        &ref_of("delivery", "requirement", &f.requirement_b.to_string()),
    )
    .await;
    activate_ref(
        &pool,
        &f.acting,
        f.goal_chat_id,
        f.subject_id,
        &ref_of("delivery", "work_package", &f.work_package_b.to_string()),
    )
    .await;
    // Project A 的合法对象同列表（正常路径）。
    activate_ref(
        &pool,
        &f.acting,
        f.goal_chat_id,
        f.subject_id,
        &ref_of("delivery", "requirement", &f.requirement_a.to_string()),
    )
    .await;

    let view = list_domain_objects(&pool, &f.acting, f.goal_chat_id, f.subject_id, &registry)
        .await
        .unwrap();
    let json = json_of(&view);
    assert!(!json.contains("Project B 需求标题"), "B 标题泄露: {json}");
    assert!(
        !json.contains("WP-PROJECT-B-CODE"),
        "B work_package code 泄露: {json}"
    );
    assert!(!json.contains("\"42\""), "B row_revision 泄露: {json}");
    // 正向：A 的合法对象完整解析（正常路径不被误伤）。
    assert!(json.contains("Project A 需求标题"));
    let a_entry = view
        .objects
        .iter()
        .find(|o| o.r#ref.object_id == f.requirement_a.to_string())
        .unwrap();
    assert_eq!(
        a_entry.availability,
        pm_application::goal_chat::domain_object::Availability::Available
    );
    assert_eq!(a_entry.authority_version.as_deref(), Some("7"));
    // 负向：两个 B 引用均为 not-found 等价不可用（与不存在 UUID 不可区分）。
    for oid in [&f.requirement_b.to_string(), &f.work_package_b.to_string()] {
        let entry = view
            .objects
            .iter()
            .find(|o| &o.r#ref.object_id == oid)
            .unwrap();
        assert_eq!(
            entry.availability,
            pm_application::goal_chat::domain_object::Availability::Unavailable
        );
        assert_eq!(entry.unavailable_reason, Some("domain_object_not_found"));
        assert!(entry.title.is_empty());
        assert!(entry.authority_version.is_none());
        assert!(entry.last_updated_at.is_none());
        assert!(entry.lifecycle_status.is_none());
    }
    assert_eq!(view.integrity, "complete");
}

/// 测试二（P1）：详情与列表同一边界——B 对象详情不泄露，A 对象详情照常。
#[sqlx::test(migrations = "../../migrations")]
async fn cross_project_object_never_leaks_via_detail(pool: PgPool) {
    let f = cross_scope_fixture(&pool, "GC-P1-DTL").await;
    let registry = ResolverRegistry::alpha_default();

    let b_detail = get_domain_object(
        &pool,
        &f.acting,
        f.goal_chat_id,
        f.subject_id,
        ref_of("delivery", "requirement", &f.requirement_b.to_string()),
        &registry,
    )
    .await
    .unwrap();
    let b_json = json_of(&b_detail);
    assert!(!b_json.contains("Project B 需求标题"));
    assert!(!b_json.contains("\"42\""));
    assert_eq!(
        b_detail.availability,
        pm_application::goal_chat::domain_object::Availability::Unavailable
    );
    assert_eq!(b_detail.unavailable_reason, Some("domain_object_not_found"));
    assert!(b_detail.title.is_empty());

    let a_detail = get_domain_object(
        &pool,
        &f.acting,
        f.goal_chat_id,
        f.subject_id,
        ref_of("delivery", "requirement", &f.requirement_a.to_string()),
        &registry,
    )
    .await
    .unwrap();
    assert_eq!(a_detail.title, "Project A 需求标题");
    assert_eq!(a_detail.authority_version.as_deref(), Some("7"));
    assert_eq!(
        a_detail.availability,
        pm_application::goal_chat::domain_object::Availability::Available
    );
}

/// 测试四（P1）：Project A 的合法对象全链路（激活→列表→详情）正常——由
/// 测试一/二的正向断言覆盖；此处补充「不存在 UUID 与越权 UUID 同响应」的
/// 不可区分性（统一不泄露语义的判据）。
#[sqlx::test(migrations = "../../migrations")]
async fn cross_scope_and_nonexistent_uuid_are_indistinguishable(pool: PgPool) {
    let f = cross_scope_fixture(&pool, "GC-P1-IND").await;
    let registry = ResolverRegistry::alpha_default();
    let cross = get_domain_object(
        &pool,
        &f.acting,
        f.goal_chat_id,
        f.subject_id,
        ref_of("delivery", "requirement", &f.requirement_b.to_string()),
        &registry,
    )
    .await
    .unwrap();
    let missing = get_domain_object(
        &pool,
        &f.acting,
        f.goal_chat_id,
        f.subject_id,
        ref_of("delivery", "requirement", &Uuid::new_v4().to_string()),
        &registry,
    )
    .await
    .unwrap();
    // 除身份三元组本身（调用方提供）外，越权与不存在的一切权威字段同响应：
    // 不泄露语义判据 = 不可从响应区分「跨 Project 存在」与「不存在」。
    assert_eq!(cross.title, missing.title);
    assert_eq!(cross.summary, missing.summary);
    assert_eq!(cross.availability, missing.availability);
    assert_eq!(cross.unavailable_reason, missing.unavailable_reason);
    assert_eq!(cross.authority_version, missing.authority_version);
    assert_eq!(cross.last_updated_at, missing.last_updated_at);
    // R2：lifecycle_status 断言补强——序列化后整体比较（剥除 ref 身份三元组），
    // 覆盖其内部字段（code/label）而非仅 is_some()；任何未来新增字段也自动
    // 纳入不可区分性判据。
    let mut cross_json = serde_json::to_value(&cross).unwrap();
    let mut missing_json = serde_json::to_value(&missing).unwrap();
    cross_json.as_object_mut().unwrap().remove("ref");
    missing_json.as_object_mut().unwrap().remove("ref");
    assert_eq!(
        cross_json, missing_json,
        "越权与不存在除 ref 身份外必须逐字段同响应（含 lifecycle_status 内部字段）"
    );
}

/// 测试五（P1）：Product-scoped GoalChat——仅 core.product_project_link 正式
/// 关联的 Project 对象可解析；未关联 fail-closed（not-found 等价，不泄露）。
#[sqlx::test(migrations = "../../migrations")]
async fn product_scope_resolves_only_formally_linked_projects(pool: PgPool) {
    let f = cross_scope_fixture(&pool, "GC-P1-PROD").await;
    // Product（status=normal 满足 ensure_scope_access 谓词）+ principal 为 member。
    let product_id = Uuid::new_v4();
    let product_key = product_id.simple().to_string()[..12].to_uppercase();
    sqlx::query(
        "INSERT INTO core.product (id, team_id, tenant_id, name, key, status) \
         VALUES ($1, $2, $3, 'p1-scope-fixture', $4, 'normal')",
    )
    .bind(product_id)
    .bind(pm_domain::FIXTURE_TEAM)
    .bind(pm_domain::SYSTEM_TENANT)
    .bind(product_key)
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO core.product_member (product_id, principal_id, tenant_id, role) \
         VALUES ($1, $2, $3, 'member')",
    )
    .bind(product_id)
    .bind(f.acting.principal_id)
    .bind(pm_domain::SYSTEM_TENANT)
    .execute(&pool)
    .await
    .unwrap();
    let gc = create_goal_chat(
        &pool,
        &f.acting,
        CreateGoalChatRequest {
            owner_scope: OwnerScope::Product(product_id),
        },
    )
    .await
    .unwrap();
    let registry = ResolverRegistry::alpha_default();

    // 未建立任何 link：A/B 的对象一律 fail-closed。
    activate_ref(
        &pool,
        &f.acting,
        gc.id,
        gc.current_subject_id,
        &ref_of("delivery", "requirement", &f.requirement_a.to_string()),
    )
    .await;
    activate_ref(
        &pool,
        &f.acting,
        gc.id,
        gc.current_subject_id,
        &ref_of("delivery", "requirement", &f.requirement_b.to_string()),
    )
    .await;
    let view = list_domain_objects(&pool, &f.acting, gc.id, gc.current_subject_id, &registry)
        .await
        .unwrap();
    for entry in &view.objects {
        assert_eq!(
            entry.availability,
            pm_application::goal_chat::domain_object::Availability::Unavailable
        );
        assert_eq!(entry.unavailable_reason, Some("domain_object_not_found"));
        assert!(entry.title.is_empty());
    }
    let json = json_of(&view);
    assert!(!json.contains("Project A 需求标题"));
    assert!(!json.contains("Project B 需求标题"));

    // 正式关联 Project A → 该 Project 对象可解析；B 仍 fail-closed。
    sqlx::query(
        "INSERT INTO core.product_project_link (product_id, project_id, tenant_id) \
         VALUES ($1, $2, $3)",
    )
    .bind(product_id)
    .bind(f.project_a)
    .bind(pm_domain::SYSTEM_TENANT)
    .execute(&pool)
    .await
    .unwrap();
    let view = list_domain_objects(&pool, &f.acting, gc.id, gc.current_subject_id, &registry)
        .await
        .unwrap();
    let a_entry = view
        .objects
        .iter()
        .find(|o| o.r#ref.object_id == f.requirement_a.to_string())
        .unwrap();
    assert_eq!(
        a_entry.availability,
        pm_application::goal_chat::domain_object::Availability::Available
    );
    assert_eq!(a_entry.title, "Project A 需求标题");
    assert_eq!(a_entry.authority_version.as_deref(), Some("7"));
    let b_entry = view
        .objects
        .iter()
        .find(|o| o.r#ref.object_id == f.requirement_b.to_string())
        .unwrap();
    assert_eq!(
        b_entry.availability,
        pm_application::goal_chat::domain_object::Availability::Unavailable
    );
    assert!(b_entry.title.is_empty());
}

/// 测试六（P1-01/R3）：Product membership 不是 Project ACL——Product member +
/// 正式 link + **Project authorization=false** 时，list 与 detail 一律 fail-closed
/// （not-found 等价，不泄露对象字段/内容/版本）；调用者对 link Project 具有
/// **独立授权**时正常读取不受影响（正向断言同在此）。
#[sqlx::test(migrations = "../../migrations")]
async fn product_membership_without_project_authorization_fails_closed(pool: PgPool) {
    // Project A：FIXTURE_TEAM（调用者是成员 → 独立授权成立）。
    let boot_a = bootstrap_project(
        &pool,
        BootstrapRequest {
            project_code: "GC-R3-PA".to_string(),
            project_name: "gc-r3-pa".to_string(),
            tenant_id: pm_domain::SYSTEM_TENANT,
            team_id: pm_domain::FIXTURE_TEAM,
        },
    )
    .await
    .unwrap();
    // Project B：独立 Team（调用者不是其归属 Team 成员 → Project authorization=false）。
    let team_b: Uuid = sqlx::query_scalar(
        "INSERT INTO core.team (tenant_id, name) VALUES ($1, 'gc-r3-team-b') RETURNING id",
    )
    .bind(pm_domain::SYSTEM_TENANT)
    .fetch_one(&pool)
    .await
    .unwrap();
    let boot_b = bootstrap_project(
        &pool,
        BootstrapRequest {
            project_code: "GC-R3-PB".to_string(),
            project_name: "gc-r3-pb".to_string(),
            tenant_id: pm_domain::SYSTEM_TENANT,
            team_id: team_b,
        },
    )
    .await
    .unwrap();
    let principal = Uuid::new_v4();
    sqlx::query("INSERT INTO core.principal (id, kind, display_name, is_active) VALUES ($1, 'human', 'r3-prod-test', true)")
        .bind(principal)
        .execute(&pool)
        .await
        .unwrap();
    // 调用者仅是 FIXTURE_TEAM 成员（对 Project A 独立授权）；不是 team_b 成员。
    sqlx::query("INSERT INTO core.team_member (team_id, principal_id, tenant_id, role) VALUES ($1, $2, $3, 'member')")
        .bind(pm_domain::FIXTURE_TEAM)
        .bind(principal)
        .bind(pm_domain::SYSTEM_TENANT)
        .execute(&pool)
        .await
        .unwrap();
    let acting = ActingPrincipal {
        tenant_id: pm_domain::SYSTEM_TENANT,
        principal_id: principal,
        auth_mode: "interactive",
    };
    // Product + membership（product member）。
    let product_id = Uuid::new_v4();
    let product_key = product_id.simple().to_string()[..12].to_uppercase();
    sqlx::query(
        "INSERT INTO core.product (id, team_id, tenant_id, name, key, status) \
         VALUES ($1, $2, $3, 'r3-prod-fixture', $4, 'normal')",
    )
    .bind(product_id)
    .bind(pm_domain::FIXTURE_TEAM)
    .bind(pm_domain::SYSTEM_TENANT)
    .bind(product_key)
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO core.product_member (product_id, principal_id, tenant_id, role) \
         VALUES ($1, $2, $3, 'member')",
    )
    .bind(product_id)
    .bind(principal)
    .bind(pm_domain::SYSTEM_TENANT)
    .execute(&pool)
    .await
    .unwrap();
    // 正式 link 同时指向 A 与 B（link 是关系事实，不是授权）。
    for project_id in [boot_a.project_id, boot_b.project_id] {
        sqlx::query(
            "INSERT INTO core.product_project_link (product_id, project_id, tenant_id) \
             VALUES ($1, $2, $3)",
        )
        .bind(product_id)
        .bind(project_id)
        .bind(pm_domain::SYSTEM_TENANT)
        .execute(&pool)
        .await
        .unwrap();
    }
    let gc = create_goal_chat(
        &pool,
        &acting,
        CreateGoalChatRequest {
            owner_scope: OwnerScope::Product(product_id),
        },
    )
    .await
    .unwrap();
    let registry = ResolverRegistry::alpha_default();

    let requirement_a = seed_requirement_titled(
        &pool,
        pm_domain::SYSTEM_TENANT,
        boot_a.project_id,
        "Project A 需求标题",
        7,
    )
    .await;
    let requirement_b = seed_requirement_titled(
        &pool,
        pm_domain::SYSTEM_TENANT,
        boot_b.project_id,
        "Project B 需求标题",
        42,
    )
    .await;
    let work_package_b = seed_work_package_titled(
        &pool,
        pm_domain::SYSTEM_TENANT,
        boot_b.project_id,
        "WP-R3-PROJECT-B-CODE",
    )
    .await;
    for (authority, object_type, object_id) in [
        ("delivery", "requirement", requirement_a.to_string()),
        ("delivery", "requirement", requirement_b.to_string()),
        ("delivery", "work_package", work_package_b.to_string()),
    ] {
        activate_ref(
            &pool,
            &acting,
            gc.id,
            gc.current_subject_id,
            &ref_of(authority, object_type, &object_id),
        )
        .await;
    }

    // list：Product member=true、link=true、Project authorization=false →
    // B 对象 fail-closed；A（独立授权成立）正常解析。
    let view = list_domain_objects(&pool, &acting, gc.id, gc.current_subject_id, &registry)
        .await
        .unwrap();
    let a_entry = view
        .objects
        .iter()
        .find(|o| o.r#ref.object_id == requirement_a.to_string())
        .unwrap();
    assert_eq!(
        a_entry.availability,
        pm_application::goal_chat::domain_object::Availability::Available,
        "独立 Project 授权成立时正向读取不受影响"
    );
    assert_eq!(a_entry.title, "Project A 需求标题");
    assert_eq!(a_entry.authority_version.as_deref(), Some("7"));
    for oid in [&requirement_b.to_string(), &work_package_b.to_string()] {
        let entry = view
            .objects
            .iter()
            .find(|o| &o.r#ref.object_id == oid)
            .unwrap();
        assert_eq!(
            entry.availability,
            pm_application::goal_chat::domain_object::Availability::Unavailable,
            "link 存在但无独立 Project 授权 → fail-closed"
        );
        assert_eq!(entry.unavailable_reason, Some("domain_object_not_found"));
        assert!(entry.title.is_empty(), "不泄露对象标题");
        assert!(entry.authority_version.is_none(), "不泄露对象版本");
        assert!(entry.last_updated_at.is_none());
        assert!(entry.lifecycle_status.is_none());
    }
    let json = json_of(&view);
    assert!(!json.contains("Project B 需求标题"), "B 标题泄露: {json}");
    assert!(
        !json.contains("WP-R3-PROJECT-B-CODE"),
        "B code 泄露: {json}"
    );

    // detail：与 list 同一边界。
    let b_detail = get_domain_object(
        &pool,
        &acting,
        gc.id,
        gc.current_subject_id,
        ref_of("delivery", "requirement", &requirement_b.to_string()),
        &registry,
    )
    .await
    .unwrap();
    assert_eq!(
        b_detail.availability,
        pm_application::goal_chat::domain_object::Availability::Unavailable
    );
    assert_eq!(b_detail.unavailable_reason, Some("domain_object_not_found"));
    assert!(b_detail.title.is_empty());
    assert!(b_detail.authority_version.is_none());
    let b_json = json_of(&b_detail);
    assert!(!b_json.contains("Project B 需求标题"));
    assert!(!b_json.contains("\"42\""), "B 版本泄露: {b_json}");
    let a_detail = get_domain_object(
        &pool,
        &acting,
        gc.id,
        gc.current_subject_id,
        ref_of("delivery", "requirement", &requirement_a.to_string()),
        &registry,
    )
    .await
    .unwrap();
    assert_eq!(a_detail.title, "Project A 需求标题");
    assert_eq!(a_detail.authority_version.as_deref(), Some("7"));
}

// ────────────────────── R1（DEV-TASK-125-R1）：并发归属变化竞态（TOCTOU 关闭）
//
// R3 交付（af8145f5）的 Product scope 解析为三条独立隐式事务语句
// （locate→authorize→read），对象归属在语句间变化时授权检查与最终读取不一致。
// R1 修复合并为单事务 + 对象行 FOR SHARE（并发语义见 resolve_product_scoped
// 文档）。以下测试以 pg_stat_activity 内核上报做确定性交错屏障（机制同
// cognition_refresh D-1：专用 application_name 身份 + Lock 等待 +
// pg_blocking_pids 锚定阻塞者 + 语句文本二次取证），证明：
// - 未提交改属 Project B → 解析阻塞在 FOR SHARE 定位行锁上；T1 提交后解析
//   按最新行版本读到 B，授权即针对 B 执行（调用者无授权）→ fail-closed 零字段；
// - T1 回滚 → 解析按原行版本读到 Project A，授权针对 A 执行 → 正常返回 A 字段
//   （锁窗口不产生假失败，授权与读取绑定同一行版本）；
// - 解析前已提交改属 B → 两个 resolver 均 fail-closed（「已经归属 Project B
//   不会被读取」），授权 A 的对象照常解析。

/// R1 竞态夹具：Product-scope GoalChat（Product 隶属 FIXTURE_TEAM，调用者是
/// product member）；Project A = FIXTURE_TEAM（调用者独立授权成立）、
/// Project B = 独立 team（调用者无授权）；link 同时指向 A 与 B（link 是关系
/// 事实不是授权）。A 内种一条可辨识 requirement（标题/版本 7）与一条可辨识
/// work_package（code 即 title），供两个 resolver 的竞态覆盖共用。
struct ReassignFixture {
    goal_chat_id: Uuid,
    subject_id: Uuid,
    acting: ActingPrincipal<'static>,
    project_b: Uuid,
    requirement_a: Uuid,
    work_package_a: Uuid,
}

async fn reassign_fixture(pool: &PgPool, code: &str) -> ReassignFixture {
    let boot_a = bootstrap_project(
        pool,
        BootstrapRequest {
            project_code: format!("{code}-A"),
            project_name: format!("{code}-a"),
            tenant_id: pm_domain::SYSTEM_TENANT,
            team_id: pm_domain::FIXTURE_TEAM,
        },
    )
    .await
    .unwrap();
    let team_b: Uuid =
        sqlx::query_scalar("INSERT INTO core.team (tenant_id, name) VALUES ($1, $2) RETURNING id")
            .bind(pm_domain::SYSTEM_TENANT)
            .bind(format!("{code}-team-b"))
            .fetch_one(pool)
            .await
            .unwrap();
    let boot_b = bootstrap_project(
        pool,
        BootstrapRequest {
            project_code: format!("{code}-B"),
            project_name: format!("{code}-b"),
            tenant_id: pm_domain::SYSTEM_TENANT,
            team_id: team_b,
        },
    )
    .await
    .unwrap();
    let principal = Uuid::new_v4();
    sqlx::query("INSERT INTO core.principal (id, kind, display_name, is_active) VALUES ($1, 'human', 'reassign-test', true)")
        .bind(principal)
        .execute(pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO core.team_member (team_id, principal_id, tenant_id, role) VALUES ($1, $2, $3, 'member')")
        .bind(pm_domain::FIXTURE_TEAM)
        .bind(principal)
        .bind(pm_domain::SYSTEM_TENANT)
        .execute(pool)
        .await
        .unwrap();
    let acting = ActingPrincipal {
        tenant_id: pm_domain::SYSTEM_TENANT,
        principal_id: principal,
        auth_mode: "interactive",
    };
    let product_id = Uuid::new_v4();
    let product_key = product_id.simple().to_string()[..12].to_uppercase();
    sqlx::query(
        "INSERT INTO core.product (id, team_id, tenant_id, name, key, status) \
         VALUES ($1, $2, $3, $4, $5, 'normal')",
    )
    .bind(product_id)
    .bind(pm_domain::FIXTURE_TEAM)
    .bind(pm_domain::SYSTEM_TENANT)
    .bind(format!("{code}-prod"))
    .bind(product_key)
    .execute(pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO core.product_member (product_id, principal_id, tenant_id, role) \
         VALUES ($1, $2, $3, 'member')",
    )
    .bind(product_id)
    .bind(principal)
    .bind(pm_domain::SYSTEM_TENANT)
    .execute(pool)
    .await
    .unwrap();
    for project_id in [boot_a.project_id, boot_b.project_id] {
        sqlx::query(
            "INSERT INTO core.product_project_link (product_id, project_id, tenant_id) \
             VALUES ($1, $2, $3)",
        )
        .bind(product_id)
        .bind(project_id)
        .bind(pm_domain::SYSTEM_TENANT)
        .execute(pool)
        .await
        .unwrap();
    }
    let gc = create_goal_chat(
        pool,
        &acting,
        CreateGoalChatRequest {
            owner_scope: OwnerScope::Product(product_id),
        },
    )
    .await
    .unwrap();
    let requirement_a = seed_requirement_titled(
        pool,
        pm_domain::SYSTEM_TENANT,
        boot_a.project_id,
        "Project A 竞态标题",
        7,
    )
    .await;
    let work_package_a = seed_work_package_titled(
        pool,
        pm_domain::SYSTEM_TENANT,
        boot_a.project_id,
        "WP-RACE-A-CODE",
    )
    .await;
    ReassignFixture {
        goal_chat_id: gc.id,
        subject_id: gc.current_subject_id,
        acting,
        project_b: boot_b.project_id,
        requirement_a,
        work_package_a,
    }
}

/// 把对象行改属未授权 Project B 的事务（未提交；行 X 锁保持至调用方收尾）。
/// `pool.begin()` 返回分离的 `Transaction<'static>`（连接随事务持有）。
async fn begin_reassignment_tx(
    pool: &PgPool,
    table: &str,
    object_id: Uuid,
    project_b: Uuid,
) -> (sqlx::Transaction<'static, sqlx::Postgres>, i32) {
    let mut tx = pool.begin().await.unwrap();
    let t1_pid: i32 = sqlx::query_scalar("SELECT pg_backend_pid()")
        .fetch_one(&mut *tx)
        .await
        .unwrap();
    let sql =
        format!("UPDATE delivery.{table} SET project_id = $3 WHERE tenant_id = $1 AND id = $2");
    let result = sqlx::query(&sql)
        .bind(pm_domain::SYSTEM_TENANT)
        .bind(object_id)
        .bind(project_b)
        .execute(&mut *tx)
        .await
        .unwrap();
    assert_eq!(
        result.rows_affected(),
        1,
        "改属 UPDATE 必须命中恰好 1 行（表 {table}，对象 {object_id}）——行锁未建立则竞态前提不成立"
    );
    (tx, t1_pid)
}

/// 专用连接池（独占 application_name 身份，测试私有；随 close 关闭不回
/// 共享池——身份不外泄，机制同 cognition_refresh D-1）。**max=2**：入口
/// `ensure_scope_access` 在持有 principal 门连接的同时以 `fetch_one(pool)`
/// 执行 Product member 查询（并发需 2 连接）；单连接池会使其 acquire 等待
/// 30s 超时，解析永远到不了 FOR SHARE 锁等待。
async fn resolve_pool_with_identity(pool: &PgPool, app_name: &str) -> sqlx::PgPool {
    let opts = pool
        .connect_options()
        .as_ref()
        .clone()
        .application_name(app_name);
    sqlx::postgres::PgPoolOptions::new()
        .max_connections(2)
        .connect_with(opts)
        .await
        .unwrap()
}

/// 确定性锁等待屏障：等待 T2 会话（application_name 唯一身份）处于 active
/// Lock 等待且阻塞者为 T1 backend，并二次取证被阻塞语句确为对象行
/// `FOR SHARE` 定位（排除「解析在别处等锁」的误配）。500×20ms 有界；超时
/// 即测试失败，绝不降级为直接收尾 T1。
async fn wait_locked_by(pool: &PgPool, t1_pid: i32, t2_app_name: &str, table: &str) {
    let mut t2_pid: Option<i32> = None;
    for _ in 0..500 {
        let hit: Option<i32> = sqlx::query_scalar(
            "SELECT pid FROM pg_stat_activity \
              WHERE datname = current_database() \
                AND application_name = $2 \
                AND state = 'active' \
                AND wait_event_type = 'Lock' \
                AND $1 = ANY(pg_blocking_pids(pid))",
        )
        .bind(t1_pid)
        .bind(t2_app_name)
        .fetch_optional(pool)
        .await
        .unwrap();
        if let Some(pid) = hit {
            t2_pid = Some(pid);
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    let Some(t2_pid) = t2_pid else {
        let diag: Vec<(Option<i32>, Option<String>, String)> = sqlx::query_as(
            "SELECT pid, state, query \
               FROM pg_stat_activity \
              WHERE datname = current_database() AND application_name = $1",
        )
        .bind(t2_app_name)
        .fetch_all(pool)
        .await
        .unwrap();
        let all: Vec<(String, String, String)> = sqlx::query_as(
            "SELECT application_name, state, \
                    coalesce(wait_event_type, '-') || '/' || coalesce(wait_event, '-') \
               FROM pg_stat_activity \
              WHERE datname = current_database() AND pid <> pg_backend_pid()",
        )
        .fetch_all(pool)
        .await
        .unwrap();
        panic!(
            "解析会话未被观测到阻塞在 T1 行锁上（application_name={t2_app_name}）——交错证明失败（提交时机未被同步条件约束）；T2 会话状态: {diag:?}; 全部会话: {all:?}"
        );
    };
    let t2_query: String = sqlx::query_scalar("SELECT query FROM pg_stat_activity WHERE pid = $1")
        .bind(t2_pid)
        .fetch_one(pool)
        .await
        .unwrap();
    assert!(
        t2_query.contains(table) && t2_query.contains("FOR SHARE"),
        "T2 被阻塞语句与预期不符（应为 {table} FOR SHARE 定位）：{t2_query}"
    );
}

/// R1 竞态一（requirement，T1 提交路径）：改属事务 T1 持 requirement 行锁未
/// 提交时，解析阻塞在 FOR SHARE 定位行锁上；T1 提交后解析恢复——定位按最新
/// 行版本读到 Project B，授权即针对 B 执行（调用者非 B 归属 Team 成员）→
/// fail-closed not-found，零标题/零版本/零生命周期字段。
#[sqlx::test(migrations = "../../migrations")]
async fn interleaved_requirement_reassignment_commit_fails_closed(pool: PgPool) {
    let fx = reassign_fixture(&pool, "GC-R4-RC").await;
    let registry = ResolverRegistry::alpha_default();
    let (tx1, t1_pid) =
        begin_reassignment_tx(&pool, "requirement", fx.requirement_a, fx.project_b).await;

    let acting = fx.acting;
    let gc = fx.goal_chat_id;
    let subject = fx.subject_id;
    let req = fx.requirement_a;
    const T2_APP: &str = "dev-task-125-r1-race-req-commit";
    let t2_pool = resolve_pool_with_identity(&pool, T2_APP).await;
    let resolve_pool = t2_pool.clone();
    let resolve_task = tokio::spawn(async move {
        get_domain_object(
            &resolve_pool,
            &acting,
            gc,
            subject,
            ref_of("delivery", "requirement", &req.to_string()),
            &registry,
        )
        .await
    });
    wait_locked_by(&pool, t1_pid, T2_APP, "delivery.requirement").await;
    tx1.commit().await.unwrap();

    let detail = match resolve_task.await.unwrap() {
        Ok(d) => d,
        Err(e) => panic!("resolve 任务失败（未到达锁等待？）: {e}"),
    };
    assert_eq!(
        detail.availability,
        Availability::Unavailable,
        "改属未授权 Project B → fail-closed"
    );
    assert_eq!(detail.unavailable_reason, Some("domain_object_not_found"));
    assert!(detail.title.is_empty(), "不泄露对象标题");
    assert!(detail.authority_version.is_none(), "不泄露对象版本");
    assert!(detail.last_updated_at.is_none());
    assert!(detail.lifecycle_status.is_none());
    let json = json_of(&detail);
    assert!(!json.contains("Project A 竞态标题"), "标题泄露: {json}");
    assert!(!json.contains("\"7\""), "版本泄露: {json}");
    t2_pool.close().await;
}

/// R1 竞态二（requirement，T1 回滚路径）：T1 未提交改属后解析阻塞；T1 回滚 →
/// 解析恢复，定位按原行版本读到 Project A，授权即针对 A 执行（调用者是 A
/// 归属 Team 成员）→ 正常返回 A 字段。证明锁窗口内授权与读取绑定同一行
/// 版本：改属未落地不产生假失败，授权针对 Project A 的正向语义保持。
#[sqlx::test(migrations = "../../migrations")]
async fn interleaved_requirement_reassignment_rollback_keeps_authorized_read(pool: PgPool) {
    let fx = reassign_fixture(&pool, "GC-R4-RB").await;
    let registry = ResolverRegistry::alpha_default();
    let (tx1, t1_pid) =
        begin_reassignment_tx(&pool, "requirement", fx.requirement_a, fx.project_b).await;

    let acting = fx.acting;
    let gc = fx.goal_chat_id;
    let subject = fx.subject_id;
    let req = fx.requirement_a;
    const T2_APP: &str = "dev-task-125-r1-race-req-rollback";
    let t2_pool = resolve_pool_with_identity(&pool, T2_APP).await;
    let resolve_pool = t2_pool.clone();
    let resolve_task = tokio::spawn(async move {
        get_domain_object(
            &resolve_pool,
            &acting,
            gc,
            subject,
            ref_of("delivery", "requirement", &req.to_string()),
            &registry,
        )
        .await
    });
    wait_locked_by(&pool, t1_pid, T2_APP, "delivery.requirement").await;
    tx1.rollback().await.unwrap();

    let detail = resolve_task.await.unwrap().unwrap();
    assert_eq!(
        detail.availability,
        Availability::Available,
        "改属未落地（回滚）→ 授权针对 Project A 成立，正常解析"
    );
    assert_eq!(detail.title, "Project A 竞态标题");
    assert_eq!(detail.authority_version.as_deref(), Some("7"));
    assert!(detail.lifecycle_status.is_some());
    t2_pool.close().await;
}

/// R1 竞态三（work_package，T1 提交路径）：与竞态一同构，覆盖 work_package
/// resolver——T1 提交改属 Project B 后，授权针对 B 执行 → fail-closed，
/// 不返回 code（title）/status/revision。
#[sqlx::test(migrations = "../../migrations")]
async fn interleaved_work_package_reassignment_commit_fails_closed(pool: PgPool) {
    let fx = reassign_fixture(&pool, "GC-R4-WC").await;
    let registry = ResolverRegistry::alpha_default();
    let (tx1, t1_pid) =
        begin_reassignment_tx(&pool, "work_package", fx.work_package_a, fx.project_b).await;

    let acting = fx.acting;
    let gc = fx.goal_chat_id;
    let subject = fx.subject_id;
    let wp = fx.work_package_a;
    const T2_APP: &str = "dev-task-125-r1-race-wp-commit";
    let t2_pool = resolve_pool_with_identity(&pool, T2_APP).await;
    let resolve_pool = t2_pool.clone();
    let resolve_task = tokio::spawn(async move {
        get_domain_object(
            &resolve_pool,
            &acting,
            gc,
            subject,
            ref_of("delivery", "work_package", &wp.to_string()),
            &registry,
        )
        .await
    });
    wait_locked_by(&pool, t1_pid, T2_APP, "delivery.work_package").await;
    tx1.commit().await.unwrap();

    let detail = resolve_task.await.unwrap().unwrap();
    assert_eq!(
        detail.availability,
        Availability::Unavailable,
        "改属未授权 Project B → fail-closed"
    );
    assert_eq!(detail.unavailable_reason, Some("domain_object_not_found"));
    assert!(detail.title.is_empty(), "不泄露对象 code（title）");
    assert!(detail.authority_version.is_none(), "不泄露对象版本");
    assert!(detail.last_updated_at.is_none());
    assert!(detail.lifecycle_status.is_none());
    let json = json_of(&detail);
    assert!(!json.contains("WP-RACE-A-CODE"), "code 泄露: {json}");
    t2_pool.close().await;
}

/// R1 竞态四（work_package，T1 回滚路径）：与竞态二同构——T1 回滚后授权
/// 针对 Project A 成立，正常返回 code/status/revision。
#[sqlx::test(migrations = "../../migrations")]
async fn interleaved_work_package_reassignment_rollback_keeps_authorized_read(pool: PgPool) {
    let fx = reassign_fixture(&pool, "GC-R4-WB").await;
    let registry = ResolverRegistry::alpha_default();
    let (tx1, t1_pid) =
        begin_reassignment_tx(&pool, "work_package", fx.work_package_a, fx.project_b).await;

    let acting = fx.acting;
    let gc = fx.goal_chat_id;
    let subject = fx.subject_id;
    let wp = fx.work_package_a;
    const T2_APP: &str = "dev-task-125-r1-race-wp-rollback";
    let t2_pool = resolve_pool_with_identity(&pool, T2_APP).await;
    let resolve_pool = t2_pool.clone();
    let resolve_task = tokio::spawn(async move {
        get_domain_object(
            &resolve_pool,
            &acting,
            gc,
            subject,
            ref_of("delivery", "work_package", &wp.to_string()),
            &registry,
        )
        .await
    });
    wait_locked_by(&pool, t1_pid, T2_APP, "delivery.work_package").await;
    tx1.rollback().await.unwrap();

    let detail = resolve_task.await.unwrap().unwrap();
    assert_eq!(
        detail.availability,
        Availability::Available,
        "改属未落地（回滚）→ 授权针对 Project A 成立，正常解析"
    );
    assert_eq!(detail.title, "WP-RACE-A-CODE");
    assert!(detail.authority_version.is_some());
    assert!(detail.lifecycle_status.is_some());
    t2_pool.close().await;
}

/// R1 竞态五（预提交改属，无屏障）：对象在解析前已归属未授权 Project B
/// （已提交）→ requirement resolver fail-closed（定位即读到 B，授权 B 失败，
/// 「最终对象如果已经归属 Project B，不会被读取」）；仍在授权 Project A 的
/// work_package 照常解析（独立 Project 授权正向语义保持）。
#[sqlx::test(migrations = "../../migrations")]
async fn product_scope_object_moved_to_unauthorized_project_not_read(pool: PgPool) {
    let fx = reassign_fixture(&pool, "GC-R4-MOVE").await;
    let registry = ResolverRegistry::alpha_default();
    sqlx::query("UPDATE delivery.requirement SET project_id = $3 WHERE tenant_id = $1 AND id = $2")
        .bind(pm_domain::SYSTEM_TENANT)
        .bind(fx.requirement_a)
        .bind(fx.project_b)
        .execute(&pool)
        .await
        .unwrap();

    let req_detail = get_domain_object(
        &pool,
        &fx.acting,
        fx.goal_chat_id,
        fx.subject_id,
        ref_of("delivery", "requirement", &fx.requirement_a.to_string()),
        &registry,
    )
    .await
    .unwrap();
    assert_eq!(
        req_detail.availability,
        Availability::Unavailable,
        "已归属未授权 Project B → fail-closed"
    );
    assert_eq!(
        req_detail.unavailable_reason,
        Some("domain_object_not_found")
    );
    assert!(req_detail.title.is_empty());
    assert!(req_detail.authority_version.is_none());
    let req_json = json_of(&req_detail);
    assert!(
        !req_json.contains("Project A 竞态标题"),
        "标题泄露: {req_json}"
    );
    assert!(!req_json.contains("\"7\""), "版本泄露: {req_json}");

    let wp_detail = get_domain_object(
        &pool,
        &fx.acting,
        fx.goal_chat_id,
        fx.subject_id,
        ref_of("delivery", "work_package", &fx.work_package_a.to_string()),
        &registry,
    )
    .await
    .unwrap();
    assert_eq!(
        wp_detail.availability,
        Availability::Available,
        "授权 Project A 的对象照常解析"
    );
    assert_eq!(wp_detail.title, "WP-RACE-A-CODE");
}

// ───────────────────────────── 解析器注册表（验收 1/2）

#[sqlx::test(migrations = "../../migrations")]
async fn registry_resolves_delivery_and_reports_unavailable_cognition(pool: PgPool) {
    let (gc, _subject, acting) = fixture(&pool, "GC-DC-REG").await;
    let scope: (Option<Uuid>, Option<Uuid>) = sqlx::query_as(
        "SELECT owner_project_id, owner_product_id FROM goal_chat.goal_chat \
          WHERE tenant_id = $1 AND id = $2",
    )
    .bind(acting.tenant_id)
    .bind(gc)
    .fetch_one(&pool)
    .await
    .unwrap();
    let project_id = scope.0.unwrap();
    let (requirement_id, _code) = seed_requirement(&pool, acting.tenant_id, project_id).await;
    let registry = ResolverRegistry::alpha_default();
    let scope = DomainObjectScope::Project(project_id);

    // delivery.requirement：真实解析，权威版本 = row_revision（验收 2）。
    let resolved = registry
        .resolve(
            &pool,
            acting.tenant_id,
            &scope,
            &ref_of("delivery", "requirement", &requirement_id.to_string()),
        )
        .await
        .unwrap();
    assert_eq!(
        resolved.availability,
        pm_application::goal_chat::domain_object::Availability::Available
    );
    assert_eq!(resolved.title, "真实需求标题");
    assert_eq!(resolved.authority_version.as_deref(), Some("1"));
    assert_eq!(resolved.lifecycle_status.as_ref().unwrap().code, "active");
    assert!(resolved.last_updated_at.is_some());

    // delivery.work_package：真实解析（title=code，摘要不虚构）。
    let wp_id = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO delivery.work_package (id, tenant_id, project_id, code, doc_key) \
         VALUES ($1, $2, $3, 'WP-TEST', 'docs/wp.md')",
    )
    .bind(wp_id)
    .bind(acting.tenant_id)
    .bind(project_id)
    .execute(&pool)
    .await
    .unwrap();
    let resolved = registry
        .resolve(
            &pool,
            acting.tenant_id,
            &scope,
            &ref_of("delivery", "work_package", &wp_id.to_string()),
        )
        .await
        .unwrap();
    assert_eq!(resolved.title, "WP-TEST");
    assert_eq!(resolved.summary, None);

    // kb / pc / projc：权威源未接通 → 显式 unavailable，不伪造（契约 §2.2）。
    let resolved = registry
        .resolve(
            &pool,
            acting.tenant_id,
            &scope,
            &ref_of("kb", "document", &Uuid::new_v4().to_string()),
        )
        .await
        .unwrap();
    assert_eq!(
        resolved.availability,
        pm_application::goal_chat::domain_object::Availability::Unavailable
    );
    assert_eq!(
        resolved.unavailable_reason,
        Some("authoritative_source_not_connected")
    );
    assert!(resolved.authority_version.is_none());

    // 未注册 authority → 404 不猜测。
    let err = registry
        .resolve(
            &pool,
            acting.tenant_id,
            &scope,
            &ref_of("magic", "thing", "x"),
        )
        .await
        .unwrap_err();
    assert!(matches!(
        err,
        GoalChatError::NotFound("unknown_domain_object_authority")
    ));
}

#[sqlx::test(migrations = "../../migrations")]
async fn ref_validation_rejects_malformed_shapes(pool: PgPool) {
    for (authority, object_type, object_id) in [
        ("KB", "document", "x"),  // 大写
        ("kb", "Do Cument", "x"), // 空格
        ("1kb", "doc", "x"),      // 数字开头
        ("kb", "doc", ""),        // 空 id
        ("kb", "doc", "a/b"),     // canonical 分隔符
    ] {
        let err = ref_of(authority, object_type, object_id)
            .validate()
            .unwrap_err();
        assert!(matches!(
            err,
            GoalChatError::Validation("invalid_domain_object_ref")
        ));
    }
    ref_of("kb", "doc", "x").validate().unwrap();
    let _ = pool; // 形状校验不触库；保持 sqlx::test 签名一致。
}

// ───────────────────────────── 激活（幂等 / 显式 inactive 行）

#[sqlx::test(migrations = "../../migrations")]
async fn activation_is_idempotent_and_deactivate_keeps_row(pool: PgPool) {
    let (gc, subject, acting) = fixture(&pool, "GC-DC-ACT").await;
    let body = || ActivateDomainObjectRequest {
        authority: "kb".to_string(),
        object_type: "document".to_string(),
        object_id: Uuid::new_v4().to_string(),
    };

    let first = activate_domain_object(&pool, &acting, gc, subject, body())
        .await
        .unwrap();
    assert_eq!(first.state, "active");
    let second = activate_domain_object(
        &pool,
        &acting,
        gc,
        subject,
        ActivateDomainObjectRequest {
            authority: first.r#ref.authority.clone(),
            object_type: first.r#ref.object_type.clone(),
            object_id: first.r#ref.object_id.clone(),
        },
    )
    .await
    .unwrap();
    assert_eq!(second.state, "active");

    let rows: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM goal_chat.subject_domain_object_activation \
          WHERE tenant_id = $1 AND goal_chat_id = $2 AND subject_id = $3",
    )
    .bind(acting.tenant_id)
    .bind(gc)
    .bind(subject)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(rows, 1, "重复激活只保留一行");

    let deactivated = deactivate_domain_object(
        &pool,
        &acting,
        gc,
        subject,
        ActivateDomainObjectRequest {
            authority: first.r#ref.authority.clone(),
            object_type: first.r#ref.object_type.clone(),
            object_id: first.r#ref.object_id.clone(),
        },
    )
    .await
    .unwrap();
    assert_eq!(deactivated.state, "inactive");
    let rows: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM goal_chat.subject_domain_object_activation \
          WHERE tenant_id = $1 AND goal_chat_id = $2 AND subject_id = $3",
    )
    .bind(acting.tenant_id)
    .bind(gc)
    .bind(subject)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(rows, 1, "deactivate 落显式 inactive 行（不删历史）");

    let snapshot = list_activations(&pool, &acting, gc, subject).await.unwrap();
    assert_eq!(snapshot.records.len(), 1);
    assert_eq!(snapshot.records[0].state, "inactive");
    assert_eq!(snapshot.integrity, "complete");
}

// ───────────────────────────── 列表（验收 1/12）

#[sqlx::test(migrations = "../../migrations")]
async fn list_domain_objects_resolves_activations_and_degrades(pool: PgPool) {
    let (gc, subject, acting) = fixture(&pool, "GC-DC-LIST").await;
    let scope: (Option<Uuid>, Option<Uuid>) = sqlx::query_as(
        "SELECT owner_project_id, owner_product_id FROM goal_chat.goal_chat \
          WHERE tenant_id = $1 AND id = $2",
    )
    .bind(acting.tenant_id)
    .bind(gc)
    .fetch_one(&pool)
    .await
    .unwrap();
    let (requirement_id, _) = seed_requirement(&pool, acting.tenant_id, scope.0.unwrap()).await;
    let registry = ResolverRegistry::alpha_default();

    // 空绑定 → 显式空态（验收 12：不自动生成对象）。
    let view = list_domain_objects(&pool, &acting, gc, subject, &registry)
        .await
        .unwrap();
    assert!(view.objects.is_empty());
    assert_eq!(view.integrity, "complete");

    // 激活 delivery（可解析）+ kb（未接通）→ 列表如实并列两种可用性。
    activate_domain_object(
        &pool,
        &acting,
        gc,
        subject,
        ActivateDomainObjectRequest {
            authority: "delivery".to_string(),
            object_type: "requirement".to_string(),
            object_id: requirement_id.to_string(),
        },
    )
    .await
    .unwrap();
    activate_domain_object(
        &pool,
        &acting,
        gc,
        subject,
        ActivateDomainObjectRequest {
            authority: "kb".to_string(),
            object_type: "document".to_string(),
            object_id: Uuid::new_v4().to_string(),
        },
    )
    .await
    .unwrap();

    let view = list_domain_objects(&pool, &acting, gc, subject, &registry)
        .await
        .unwrap();
    assert_eq!(view.objects.len(), 2);
    assert_eq!(
        view.integrity, "complete",
        "显式 unavailable 是成功解析，不是通道故障"
    );
    let available = view
        .objects
        .iter()
        .find(|o| o.r#ref.authority == "delivery")
        .unwrap();
    assert_eq!(available.title, "真实需求标题");
    let unavailable = view
        .objects
        .iter()
        .find(|o| o.r#ref.authority == "kb")
        .unwrap();
    assert_eq!(
        unavailable.availability,
        pm_application::goal_chat::domain_object::Availability::Unavailable
    );
    assert_eq!(
        unavailable.unavailable_reason,
        Some("authoritative_source_not_connected")
    );
}

// ───────────────────────────── 认知信封 v2（验收 4）

#[sqlx::test(migrations = "../../migrations")]
async fn digest_envelope_wraps_reads_and_degrades_legacy_shape(pool: PgPool) {
    let (gc, subject, acting) = fixture(&pool, "GC-DC-DIG").await;

    // 未写入过 → None。
    let cognition = load_subject_cognition(&pool, acting.tenant_id, gc, subject)
        .await
        .unwrap();
    assert!(cognition.raw.is_none());
    assert!(read_digest_view(&cognition, true).is_none());

    // LLM 内容 → 信封包装：authority 服务端注入，version 镜像注入。
    let content = serde_json::json!({
        "objects": [{"domain": "t", "key": "k1", "title": "T", "summary": "S", "detail": "完整", "authoritative": null}],
        "notes": "整体备注"
    });
    let mut tx = pool.begin().await.unwrap();
    write_digest_bump_tx(&mut tx, acting.tenant_id, gc, subject, &content)
        .await
        .unwrap();
    tx.commit().await.unwrap();

    let cognition = load_subject_cognition(&pool, acting.tenant_id, gc, subject)
        .await
        .unwrap();
    assert_eq!(cognition.version, 1);
    let view_full = read_digest_view(&cognition, true).unwrap();
    assert_eq!(view_full.authority, "non_authoritative_working_cognition");
    assert_eq!(view_full.version, 1);
    assert_eq!(view_full.source.as_deref(), Some("chat_finalize"));
    assert_eq!(view_full.objects[0]["detail"], "完整");
    assert_eq!(
        view_full.summary.as_deref(),
        Some("整体备注"),
        "summary 缺省回退 notes"
    );
    assert_eq!(
        view_full.objects[0]["authoritative"]["kind"],
        serde_json::Value::Null
    );

    // 默认摘要视图剥离 detail（契约 §4.1 默认摘要）。
    let view_summary = read_digest_view(&cognition, false).unwrap();
    assert!(view_summary.objects[0].get("detail").is_none());
    assert_eq!(view_summary.objects[0]["key"], "k1");

    // 旧裸形状（0077 时代）容错读取：authority 由读取端补默认标记。
    sqlx::query(
        "UPDATE goal_chat.subject SET cognition_digest = $4, cognition_digest_version = cognition_digest_version + 1 \
          WHERE tenant_id = $1 AND goal_chat_id = $2 AND id = $3",
    )
    .bind(acting.tenant_id)
    .bind(gc)
    .bind(subject)
    .bind(serde_json::json!({"objects": [], "notes": "legacy"}))
    .execute(&pool)
    .await
    .unwrap();
    let cognition = load_subject_cognition(&pool, acting.tenant_id, gc, subject)
        .await
        .unwrap();
    let view = read_digest_view(&cognition, false).unwrap();
    assert_eq!(view.authority, "non_authoritative_working_cognition");
    assert_eq!(view.notes.as_deref(), Some("legacy"));

    // build_envelope 不信 LLM 的权威性/版本声明。
    let envelope = build_envelope(
        &serde_json::json!({"authority": "authoritative", "version": 99, "objects": [], "notes": null}),
        "chat_finalize",
        None,
    );
    assert_eq!(envelope["authority"], "non_authoritative_working_cognition");
    assert!(
        envelope.get("version").is_none(),
        "version 由 UPDATE 语句原子注入"
    );
}

// ───────────────────────────── CAS 并发围栏（验收 14 第二道）

#[sqlx::test(migrations = "../../migrations")]
async fn digest_cas_write_conflict_preserves_newer_digest(pool: PgPool) {
    let (gc, subject, acting) = fixture(&pool, "GC-DC-CAS").await;
    let content_v1 = serde_json::json!({"objects": [{"domain": "t", "key": "v1", "title": "v1", "summary": "", "detail": "", "authoritative": null}], "notes": null});
    let content_v2 = serde_json::json!({"objects": [{"domain": "t", "key": "v2", "title": "v2", "summary": "", "detail": "", "authoritative": null}], "notes": null});
    let content_v3 = serde_json::json!({"objects": [{"domain": "t", "key": "v3", "title": "v3", "summary": "", "detail": "", "authoritative": null}], "notes": null});

    // v1 写入（chat_finalize 路径）。
    let mut tx = pool.begin().await.unwrap();
    write_digest_bump_tx(&mut tx, acting.tenant_id, gc, subject, &content_v1)
        .await
        .unwrap();
    tx.commit().await.unwrap();

    // 并发推进（模拟 finalize 在刷新进行中写入 v2）。
    let mut tx = pool.begin().await.unwrap();
    write_digest_bump_tx(&mut tx, acting.tenant_id, gc, subject, &content_v2)
        .await
        .unwrap();
    tx.commit().await.unwrap();

    // 刷新以过期版本 expected=1 写回 → Conflict，原认知（v2）保留。
    let refresh_id = Uuid::new_v4();
    let mut tx = pool.begin().await.unwrap();
    let err = write_digest_cas_tx(
        &mut tx,
        acting.tenant_id,
        gc,
        subject,
        refresh_id,
        &content_v3,
        1,
    )
    .await
    .unwrap_err();
    drop(tx);
    assert!(matches!(err, GoalChatError::Conflict("digest_superseded")));
    let cognition = load_subject_cognition(&pool, acting.tenant_id, gc, subject)
        .await
        .unwrap();
    assert_eq!(cognition.version, 2);
    assert_eq!(cognition.raw.as_ref().unwrap()["objects"][0]["key"], "v2");

    // 以当前版本 expected=2 写回 → 成功并 bump 到 3。
    let mut tx = pool.begin().await.unwrap();
    let new_version = write_digest_cas_tx(
        &mut tx,
        acting.tenant_id,
        gc,
        subject,
        refresh_id,
        &content_v3,
        2,
    )
    .await
    .unwrap();
    tx.commit().await.unwrap();
    assert_eq!(new_version, 3);
    let cognition = load_subject_cognition(&pool, acting.tenant_id, gc, subject)
        .await
        .unwrap();
    assert_eq!(cognition.version, 3);
    let view = read_digest_view(&cognition, true).unwrap();
    assert_eq!(view.source.as_deref(), Some("cognition_refresh"));
    assert_eq!(view.refresh_id, Some(refresh_id));
}

// ───────────────────────────── 权限基线（验收 13）

#[sqlx::test(migrations = "../../migrations")]
async fn cross_tenant_access_collapses_to_not_found(pool: PgPool) {
    let (gc, subject, _acting) = fixture(&pool, "GC-DC-AUTH").await;
    let other_tenant = ActingPrincipal {
        tenant_id: Uuid::new_v4(),
        principal_id: Uuid::new_v4(),
        auth_mode: "interactive",
    };
    let registry = ResolverRegistry::alpha_default();
    let err = list_domain_objects(&pool, &other_tenant, gc, subject, &registry)
        .await
        .unwrap_err();
    assert!(
        matches!(err, GoalChatError::NotFound(_)),
        "跨租户统一 404 不泄露"
    );
    let err = list_activations(&pool, &other_tenant, gc, subject)
        .await
        .unwrap_err();
    assert!(matches!(err, GoalChatError::NotFound(_)));
    let err = activate_domain_object(
        &pool,
        &other_tenant,
        gc,
        subject,
        ActivateDomainObjectRequest {
            authority: "kb".to_string(),
            object_type: "document".to_string(),
            object_id: "x".to_string(),
        },
    )
    .await
    .unwrap_err();
    assert!(matches!(err, GoalChatError::NotFound(_)));
}
