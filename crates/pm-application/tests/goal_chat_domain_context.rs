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
    get_domain_object, list_domain_objects, DomainObjectRef, DomainObjectScope, ResolverRegistry,
};
use pm_application::goal_chat::lifecycle::{cancel_goal_chat, complete_goal_chat};
use pm_application::goal_chat::{
    append_user_message, create_goal_chat, ActingPrincipal, AppendMessageRequest,
    CreateGoalChatRequest, GoalChatError, OwnerScope,
};
use sqlx::PgPool;
use std::time::Duration;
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
            collaboration_mode: None,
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

/// DEV-TASK-140（0077）：WP 归属 Product——为种子建一次性 Team+Product。
async fn seed_product_for_wp(pool: &PgPool, tenant_id: Uuid, suffix: &str) -> Uuid {
    sqlx::query_scalar(
        "WITH t AS ( \
             INSERT INTO core.team (tenant_id, name) VALUES ($1, 'wp-team-' || $2) RETURNING id \
         ), p AS ( \
             INSERT INTO core.product (team_id, tenant_id, key, name, status) \
             SELECT t.id, $1, 'P-' || upper($2), 'wp-' || $2, 'normal' FROM t \
             RETURNING id \
         ) SELECT id FROM p",
    )
    .bind(tenant_id)
    .bind(suffix)
    .fetch_one(pool)
    .await
    .unwrap()
}

/// 带可辨识 code 的 work_package 种子。
/// DEV-TASK-140（0077）：WP 归属 Product；同时建 product↔project 的 active
/// link——Project 侧解析按「关联到本 Project 的 WP」语义（与解析器一致）。
async fn seed_work_package_titled(
    pool: &PgPool,
    tenant_id: Uuid,
    project_id: Uuid,
    code: &str,
) -> Uuid {
    let id = Uuid::new_v4();
    let product_id =
        seed_product_for_wp(pool, tenant_id, &format!("{}{}", code, id.simple())).await;
    sqlx::query(
        "INSERT INTO delivery.work_package (id, tenant_id, product_id, code, doc_key) \
         VALUES ($1, $2, $3, $4, 'docs/wp.md')",
    )
    .bind(id)
    .bind(tenant_id)
    .bind(product_id)
    .bind(code)
    .execute(pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO core.product_project_link (product_id, project_id, tenant_id) \
         VALUES ($1, $2, $3)",
    )
    .bind(product_id)
    .bind(project_id)
    .bind(tenant_id)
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
            collaboration_mode: None,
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
            collaboration_mode: None,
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
    let wp_product =
        seed_product_for_wp(&pool, acting.tenant_id, &wp_id.simple().to_string()).await;
    sqlx::query(
        "INSERT INTO delivery.work_package (id, tenant_id, product_id, code, doc_key) \
         VALUES ($1, $2, $3, 'WP-TEST', 'docs/wp.md')",
    )
    .bind(wp_id)
    .bind(acting.tenant_id)
    .bind(wp_product)
    .execute(&pool)
    .await
    .unwrap();
    // DEV-TASK-140：Project 侧解析按 active link 语义——补 WP owner 与本
    // Project 的关联。
    sqlx::query(
        "INSERT INTO core.product_project_link (product_id, project_id, tenant_id) \
         VALUES ($1, $2, $3)",
    )
    .bind(wp_product)
    .bind(project_id)
    .bind(acting.tenant_id)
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

/// 两种 GoalChat 终态都禁止 Domain Object activate/deactivate 写入，且不改变既有记录。
async fn assert_activation_writes_rejected_after_terminal(
    pool: &PgPool,
    fixture_code: &str,
    terminal_status: &str,
) {
    let (gc, subject, acting) = fixture(pool, fixture_code).await;
    let existing = activate_domain_object(
        pool,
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

    match terminal_status {
        "completed" => complete_goal_chat(pool, &acting, gc).await.unwrap(),
        "cancelled" => cancel_goal_chat(pool, &acting, gc).await.unwrap(),
        other => panic!("unsupported terminal status: {other}"),
    };

    let activate_err = activate_domain_object(
        pool,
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
    .unwrap_err();
    assert!(matches!(
        activate_err,
        GoalChatError::Conflict("goal_chat_not_active")
    ));

    let deactivate_err = deactivate_domain_object(
        pool,
        &acting,
        gc,
        subject,
        ActivateDomainObjectRequest {
            authority: existing.r#ref.authority.clone(),
            object_type: existing.r#ref.object_type.clone(),
            object_id: existing.r#ref.object_id.clone(),
        },
    )
    .await
    .unwrap_err();
    assert!(matches!(
        deactivate_err,
        GoalChatError::Conflict("goal_chat_not_active")
    ));

    // 终态读取仍开放；两次被拒写入均不得改变原有 active 记录。
    let snapshot = list_activations(pool, &acting, gc, subject).await.unwrap();
    assert_eq!(snapshot.records.len(), 1);
    assert_eq!(snapshot.records[0].state, "active");
}

#[sqlx::test(migrations = "../../migrations")]
async fn activation_writes_are_rejected_after_completed_and_cancelled(pool: PgPool) {
    assert_activation_writes_rejected_after_terminal(&pool, "GC-DC-ACT-COMPLETE", "completed")
        .await;
    assert_activation_writes_rejected_after_terminal(&pool, "GC-DC-ACT-CANCEL", "cancelled").await;
}

/// 等待指定 PostgreSQL backend 持有的锁，检测限定当前测试数据库与真实阻塞关系。
async fn wait_for_lock_waiter(pool: &PgPool, blocker_pid: i32) {
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            let waiting: i64 = sqlx::query_scalar(
                "SELECT count(*) FROM pg_stat_activity \\
                  WHERE datname = current_database() AND pid <> pg_backend_pid() \\
                    AND wait_event_type = 'Lock' \\
                    AND $1 = ANY(pg_blocking_pids(pid))",
            )
            .bind(blocker_pid)
            .fetch_one(pool)
            .await
            .unwrap();
            if waiting > 0 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("background service must wait on the expected PostgreSQL lock");
}

/// 终态服务通过公开 lifecycle API 持有 GoalChat 首锁时，激活必须等待并被拒。
async fn assert_activation_waiting_behind_public_terminal_transition(
    pool: &PgPool,
    fixture_code: &str,
    terminal_status: &'static str,
) {
    let (gc, subject, acting) = fixture(pool, fixture_code).await;
    let submitted = append_user_message(
        pool,
        &acting,
        gc,
        AppendMessageRequest {
            subject_id: subject,
            client_submission_id: Uuid::new_v4(),
            content: "terminal-race fixture".to_string(),
            metadata: serde_json::json!({}),
            attachments: serde_json::json!([]),
        },
    )
    .await
    .unwrap();

    // 锁住 queued Execution。公开 lifecycle 服务先取得 GoalChat 锁，
    // 随后在 terminalize_for_goal_chat 的 execution UPDATE 上等待此锁。
    let mut execution_gate = pool.begin().await.unwrap();
    sqlx::query(
        "SELECT id FROM goal_chat.execution \\
          WHERE tenant_id = $1 AND goal_chat_id = $2 AND id = $3 FOR UPDATE",
    )
    .bind(acting.tenant_id)
    .bind(gc)
    .bind(submitted.execution.id)
    .fetch_one(&mut *execution_gate)
    .await
    .unwrap();
    let gate_pid: i32 = sqlx::query_scalar("SELECT pg_backend_pid()")
        .fetch_one(&mut *execution_gate)
        .await
        .unwrap();

    let lifecycle_pool = pool.clone();
    let lifecycle_acting = acting;
    let lifecycle_task = tokio::spawn(async move {
        match terminal_status {
            "completed" => complete_goal_chat(&lifecycle_pool, &lifecycle_acting, gc).await,
            "cancelled" => cancel_goal_chat(&lifecycle_pool, &lifecycle_acting, gc).await,
            other => panic!("unsupported terminal status: {other}"),
        }
    });

    // 公开 lifecycle 服务已取得 GoalChat 首锁，且确实被 execution gate 阻塞。
    wait_for_lock_waiter(pool, gate_pid).await;
    let lifecycle_pid: i32 = sqlx::query_scalar(
        "SELECT pid FROM pg_stat_activity \\
          WHERE datname = current_database() AND wait_event_type = 'Lock' \\
            AND $1 = ANY(pg_blocking_pids(pid)) \\
            AND query LIKE 'UPDATE goal_chat.execution%' \\
          LIMIT 1",
    )
    .bind(gate_pid)
    .fetch_one(pool)
    .await
    .unwrap();

    // 激活走真实应用路径；它必须被公开 lifecycle 事务持有的 GoalChat 锁阻塞。
    let activation_pool = pool.clone();
    let activation_task = tokio::spawn(async move {
        activate_domain_object(
            &activation_pool,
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
    });
    wait_for_lock_waiter(pool, lifecycle_pid).await;

    // 释放 Execution gate：公开 lifecycle API 完成终态化并提交；
    // 激活随后取得 GoalChat 锁，必须观察到终态并返回 409。
    execution_gate.commit().await.unwrap();
    lifecycle_task.await.unwrap().unwrap();
    let err = activation_task.await.unwrap().unwrap_err();
    assert!(matches!(
        err,
        GoalChatError::Conflict("goal_chat_not_active")
    ));

    let status: String = sqlx::query_scalar(
        "SELECT status FROM goal_chat.goal_chat WHERE tenant_id = $1 AND id = $2",
    )
    .bind(pm_domain::SYSTEM_TENANT)
    .bind(gc)
    .fetch_one(pool)
    .await
    .unwrap();
    assert_eq!(status, terminal_status);

    let rows: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM goal_chat.subject_domain_object_activation \\
          WHERE tenant_id = $1 AND goal_chat_id = $2 AND subject_id = $3",
    )
    .bind(pm_domain::SYSTEM_TENANT)
    .bind(gc)
    .bind(subject)
    .fetch_one(pool)
    .await
    .unwrap();
    assert_eq!(rows, 0, "公开终态服务提交后等待中的激活不得落库");
}

#[sqlx::test(migrations = "../../migrations")]
async fn activation_waiting_behind_public_terminal_transition_is_rejected(pool: PgPool) {
    assert_activation_waiting_behind_public_terminal_transition(
        &pool,
        "GC-DC-ACT-RACE-COMPLETE",
        "completed",
    )
    .await;
    assert_activation_waiting_behind_public_terminal_transition(
        &pool,
        "GC-DC-ACT-RACE-CANCEL",
        "cancelled",
    )
    .await;
}

/// 激活先取得 GoalChat 锁并在激活行上等待时，公开 complete 服务必须排队在其后。
#[sqlx::test(migrations = "../../migrations")]
async fn activation_commits_before_public_terminal_transition_waiting_on_goal_chat_lock(
    pool: PgPool,
) {
    let (gc, subject, acting) = fixture(&pool, "GC-DC-ACT-RACE-A-FIRST").await;
    let request = ActivateDomainObjectRequest {
        authority: "kb".to_string(),
        object_type: "document".to_string(),
        object_id: Uuid::new_v4().to_string(),
    };
    let existing = activate_domain_object(&pool, &acting, gc, subject, request)
        .await
        .unwrap();

    // 锁住既有 activation 行。第二次 activate 会先取得 GoalChat 锁，
    // 然后在 ON CONFLICT 更新该行时等待此 gate。
    let mut activation_gate = pool.begin().await.unwrap();
    sqlx::query(
        "SELECT authority FROM goal_chat.subject_domain_object_activation \\
          WHERE tenant_id = $1 AND goal_chat_id = $2 AND subject_id = $3 \\
            AND authority = $4 AND object_type = $5 AND object_id = $6 FOR UPDATE",
    )
    .bind(acting.tenant_id)
    .bind(gc)
    .bind(subject)
    .bind(&existing.r#ref.authority)
    .bind(&existing.r#ref.object_type)
    .bind(&existing.r#ref.object_id)
    .fetch_one(&mut *activation_gate)
    .await
    .unwrap();
    let gate_pid: i32 = sqlx::query_scalar("SELECT pg_backend_pid()")
        .fetch_one(&mut *activation_gate)
        .await
        .unwrap();

    let activation_pool = pool.clone();
    let activation_acting = acting;
    let activation_request = ActivateDomainObjectRequest {
        authority: existing.r#ref.authority.clone(),
        object_type: existing.r#ref.object_type.clone(),
        object_id: existing.r#ref.object_id.clone(),
    };
    let activation_task = tokio::spawn(async move {
        activate_domain_object(
            &activation_pool,
            &activation_acting,
            gc,
            subject,
            activation_request,
        )
        .await
    });
    wait_for_lock_waiter(&pool, gate_pid).await;
    let activation_pid: i32 = sqlx::query_scalar(
        "SELECT pid FROM pg_stat_activity \\
          WHERE datname = current_database() AND wait_event_type = 'Lock' \\
            AND $1 = ANY(pg_blocking_pids(pid)) \\
            AND query LIKE 'INSERT INTO goal_chat.subject_domain_object_activation%' \\
          LIMIT 1",
    )
    .bind(gate_pid)
    .fetch_one(&pool)
    .await
    .unwrap();

    let lifecycle_pool = pool.clone();
    let lifecycle_task =
        tokio::spawn(async move { complete_goal_chat(&lifecycle_pool, &acting, gc).await });
    wait_for_lock_waiter(&pool, activation_pid).await;

    // 释放激活行：激活先提交，complete 随后获得 GoalChat 锁并完成终态化。
    activation_gate.commit().await.unwrap();
    let activated = activation_task.await.unwrap().unwrap();
    assert_eq!(activated.state, "active");
    lifecycle_task.await.unwrap().unwrap();

    let status: String = sqlx::query_scalar(
        "SELECT status FROM goal_chat.goal_chat WHERE tenant_id = $1 AND id = $2",
    )
    .bind(pm_domain::SYSTEM_TENANT)
    .bind(gc)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(status, "completed");
    let snapshot = list_activations(&pool, &acting, gc, subject).await.unwrap();
    assert_eq!(snapshot.records.len(), 1);
    assert_eq!(snapshot.records[0].state, "active");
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
