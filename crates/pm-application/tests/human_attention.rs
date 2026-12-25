//! DEV-TASK-141 · 聚合读面应用层测试（GAP-2 可见性谓词 + 聚合扫描投影）。
//!
//! 契约 = dev-ai-om V0.3 blob `12ad69cf`（实现授权 DEV-决策-023 D23-2）。
//! 覆盖点：
//! - **GAP-2 谓词支**（IV-ACCESS-001）：Product 有效成员 + 有效关联 = 可见；
//!   未关联 Project 不授权；链接撤回即失权；显式通道不继承；非人类主体 fail-closed；
//!   owning-Team 现行支不回归。
//! - **聚合扫描**（§3.1/§3.4）：三类来源四条腿纯派生投影；Product 级 Links
//!   边界与租户级 Visible 全集差异；`backed_by_interaction_id` 派生；
//!   design approval `task_id=null`；deadline 升序 NULLS LAST；键集分页与
//!   NULL deadline 游标；reason_class/item_type 过滤；幂等读。

use chrono::{Duration, Utc};
use pm_application::authz::{require_project_member, AuthzError, CallerScope};
use pm_application::human_attention::{
    product_human_attention, tenant_human_attention, HumanAttentionError, HumanAttentionFilters,
};
use sqlx::PgPool;
use uuid::Uuid;

// ─────────────────────────────────────────────────────────────── 夹具种子

/// 独立租户 + 该租户的 fixture 锚 Team。
async fn fresh_tenant(pool: &PgPool) -> (Uuid, Uuid) {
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

/// 激活人类主体。
async fn human(pool: &PgPool, name: &str) -> Uuid {
    sqlx::query_scalar(
        "INSERT INTO core.principal (kind, display_name, is_active) \
         VALUES ('human', $1, true) RETURNING id",
    )
    .bind(name)
    .fetch_one(pool)
    .await
    .unwrap()
}

/// Agent 主体（kind != human，用于 fail-closed 断言）。
async fn agent_principal(pool: &PgPool, name: &str) -> Uuid {
    sqlx::query_scalar(
        "INSERT INTO core.principal (kind, display_name, is_active) \
         VALUES ('dev_agent', $1, true) RETURNING id",
    )
    .bind(name)
    .fetch_one(pool)
    .await
    .unwrap()
}

/// Team 成员行。
async fn join_team(pool: &PgPool, tenant: Uuid, team: Uuid, principal: Uuid, role: &str) {
    sqlx::query(
        "INSERT INTO core.team_member (team_id, principal_id, tenant_id, role) \
         VALUES ($1, $2, $3, $4)",
    )
    .bind(team)
    .bind(principal)
    .bind(tenant)
    .bind(role)
    .execute(pool)
    .await
    .unwrap();
}

/// Project（独立 customer 行）。
async fn project(pool: &PgPool, tenant: Uuid, team: Uuid, code: &str) -> Uuid {
    let customer: Uuid = sqlx::query_scalar(
        "INSERT INTO core.customer (tenant_id, name, status) \
         VALUES ($1, $2, 'placeholder') RETURNING id",
    )
    .bind(tenant)
    .bind(format!("cust-{code}"))
    .fetch_one(pool)
    .await
    .unwrap();
    sqlx::query_scalar(
        "INSERT INTO core.project (tenant_id, team_id, customer_id, code, name, status) \
         VALUES ($1, $2, $3, $4, $5, 'planning') RETURNING id",
    )
    .bind(tenant)
    .bind(team)
    .bind(customer)
    .bind(code)
    .bind(format!("Project {code}"))
    .fetch_one(pool)
    .await
    .unwrap()
}

/// Product（归属 Team）。
async fn product(pool: &PgPool, tenant: Uuid, team: Uuid, name: &str) -> Uuid {
    // key：0049 业务标识（NOT NULL + 格式/全局唯一约束），种子用随机后缀避碰。
    let key = format!(
        "P-{}",
        Uuid::new_v4().simple().to_string()[..8].to_uppercase()
    );
    sqlx::query_scalar(
        "INSERT INTO core.product (tenant_id, team_id, name, key) VALUES ($1, $2, $3, $4) RETURNING id",
    )
    .bind(tenant)
    .bind(team)
    .bind(name)
    .bind(key)
    .fetch_one(pool)
    .await
    .unwrap()
}

/// Product 成员行。
async fn product_member(pool: &PgPool, tenant: Uuid, product: Uuid, principal: Uuid) {
    sqlx::query(
        "INSERT INTO core.product_member (product_id, principal_id, tenant_id, role) \
         VALUES ($1, $2, $3, 'member')",
    )
    .bind(product)
    .bind(principal)
    .bind(tenant)
    .execute(pool)
    .await
    .unwrap();
}

/// 有效 Product–Project 关联。
async fn link(pool: &PgPool, tenant: Uuid, product: Uuid, project: Uuid) {
    sqlx::query(
        "INSERT INTO core.product_project_link (product_id, project_id, tenant_id) \
         VALUES ($1, $2, $3)",
    )
    .bind(product)
    .bind(project)
    .bind(tenant)
    .execute(pool)
    .await
    .unwrap();
}

/// 撤回关联（软删；`withdrawn_at IS NULL` 失效）。
async fn withdraw_link(pool: &PgPool, product: Uuid, project: Uuid) {
    sqlx::query(
        "UPDATE core.product_project_link SET withdrawn_at = now() \
         WHERE product_id = $1 AND project_id = $2 AND withdrawn_at IS NULL",
    )
    .bind(product)
    .bind(project)
    .execute(pool)
    .await
    .unwrap();
}

/// Task。
async fn task(pool: &PgPool, tenant: Uuid, project: Uuid, title: &str) -> Uuid {
    sqlx::query_scalar(
        "INSERT INTO delivery.task (project_id, owner_project_id, title, status, tenant_id) \
         VALUES ($1, $1, $2, 'awaiting_decision', $3) RETURNING id",
    )
    .bind(project)
    .bind(title)
    .bind(tenant)
    .fetch_one(pool)
    .await
    .unwrap()
}

/// Run。
async fn run(pool: &PgPool, tenant: Uuid, project: Uuid, task_id: Uuid) -> Uuid {
    sqlx::query_scalar(
        "INSERT INTO delivery.task_run (tenant_id, project_id, task_id, attempt_no, \
                                        run_kind, status, lease_generation) \
         VALUES ($1, $2, $3, 1, 'delivery', 'running', 0) RETURNING id",
    )
    .bind(tenant)
    .bind(project)
    .bind(task_id)
    .fetch_one(pool)
    .await
    .unwrap()
}

/// pending 交互卡片（deadline / created_at 显式可控）。
async fn interaction(
    pool: &PgPool,
    tenant: Uuid,
    project: Uuid,
    reason: &str,
    deadline: chrono::DateTime<Utc>,
    created: chrono::DateTime<Utc>,
) -> Uuid {
    let task_id = task(pool, tenant, project, "交互任务").await;
    let run_id = run(pool, tenant, project, task_id).await;
    sqlx::query_scalar(
        "INSERT INTO delivery.task_interaction \
         (tenant_id, project_id, task_id, run_id, event_id, reason, title, question, \
          options, required_response, status, chain_open, deadline_at, created_at) \
         VALUES ($1, $2, $3, $4, $5, $6, '需要确认', '请确认方案', \
                 '[{\"label\":\"同意\"}]'::jsonb, true, 'pending', true, $7, $8) \
         RETURNING id",
    )
    .bind(tenant)
    .bind(project)
    .bind(task_id)
    .bind(run_id)
    .bind(format!("evt-{reason}"))
    .bind(reason)
    .bind(deadline)
    .bind(created)
    .fetch_one(pool)
    .await
    .unwrap()
}

/// 活跃 waiting 行（deadline 可空；每行独立 task——活跃唯一约束）。
async fn waiting(
    pool: &PgPool,
    tenant: Uuid,
    project: Uuid,
    deadline: Option<chrono::DateTime<Utc>>,
    since: chrono::DateTime<Utc>,
    backed_by: Option<Uuid>,
) -> Uuid {
    let task_id = task(pool, tenant, project, "等待任务").await;
    let questions = match backed_by {
        Some(id) => serde_json::json!([{ "interaction_id": id.to_string() }]).to_string(),
        None => "[]".to_string(),
    };
    sqlx::query_scalar(
        "INSERT INTO delivery.task_waiting \
         (project_id, task_id, reason, questions, since, deadline, tenant_id) \
         VALUES ($1, $2, 'needs_info', $3::jsonb, $4, $5, $6) RETURNING id",
    )
    .bind(project)
    .bind(task_id)
    .bind(questions)
    .bind(since)
    .bind(deadline)
    .bind(tenant)
    .fetch_one(pool)
    .await
    .unwrap()
}

/// pending review approval。
async fn review_approval(pool: &PgPool, tenant: Uuid, project: Uuid) -> Uuid {
    let task_id = task(pool, tenant, project, "审批任务").await;
    // uq_task_run_active：每 task 至多一条活跃 Run → review/delivery Run 各挂独立 task。
    let review_run = run(
        pool,
        tenant,
        project,
        task(pool, tenant, project, "评审 Run").await,
    )
    .await;
    let delivery_run = run(
        pool,
        tenant,
        project,
        task(pool, tenant, project, "交付 Run").await,
    )
    .await;
    sqlx::query_scalar(
        "INSERT INTO governance.review_approval \
         (tenant_id, project_id, task_id, review_run_id, delivery_run_id, \
          delivery_manifest_hash, kind, status) \
         VALUES ($1, $2, $3, $4, $5, 'hash', 'manual_review', 'pending') RETURNING id",
    )
    .bind(tenant)
    .bind(project)
    .bind(task_id)
    .bind(review_run)
    .bind(delivery_run)
    .fetch_one(pool)
    .await
    .unwrap()
}

/// pending design approval（无 task 出处；requested_by 需真实 principal）。
async fn design_approval(
    pool: &PgPool,
    tenant: Uuid,
    project: Uuid,
    requester: Uuid,
    created: chrono::DateTime<Utc>,
) -> Uuid {
    sqlx::query_scalar(
        "INSERT INTO design.design_approval \
         (tenant_id, project_id, kind, design_id, target_id, target_hash, status, \
          requested_by, created_at) \
         VALUES ($1, $2, 'design_revision', $3, $3, 'hash', 'pending', $4, $5) \
         RETURNING id",
    )
    .bind(tenant)
    .bind(project)
    .bind(Uuid::new_v4())
    .bind(requester)
    .bind(created)
    .fetch_one(pool)
    .await
    .unwrap()
}

/// 微秒精度当前时刻（Postgres timestamptz 只存微秒；种子与断言同源避免精度差）。
fn now_us() -> chrono::DateTime<Utc> {
    chrono::DateTime::<Utc>::from_timestamp_micros(Utc::now().timestamp_micros()).unwrap()
}

fn filters() -> HumanAttentionFilters {
    HumanAttentionFilters {
        limit: 200,
        ..Default::default()
    }
}

// ───────────────────────────────────────────── GAP-2 谓词测试（三种授权来源）

#[sqlx::test(migrations = "../../migrations")]
async fn owning_team_member_remains_visible(pool: PgPool) {
    let (tenant, team) = fresh_tenant(&pool).await;
    let member = human(&pool, "team-member").await;
    join_team(&pool, tenant, team, member, "member").await;
    let p = project(&pool, tenant, team, "team-vis").await;
    // 无 product_member / project_member 行——纯 owning-Team 支。
    assert!(
        require_project_member(&pool, member, tenant, p, CallerScope::TrustedHuman)
            .await
            .is_ok()
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn product_member_visible_on_linked_project(pool: PgPool) {
    let (tenant, team) = fresh_tenant(&pool).await;
    let pm_only = human(&pool, "product-only").await;
    let proj = project(&pool, tenant, team, "linked").await;
    let prod = product(&pool, tenant, team, "Apollo").await;
    product_member(&pool, tenant, prod, pm_only).await;
    link(&pool, tenant, prod, proj).await;
    // GAP-2 / IV-ACCESS-001：Membership + 有效关联 = 充分（无 project_member 行）。
    assert!(
        require_project_member(&pool, pm_only, tenant, proj, CallerScope::TrustedHuman)
            .await
            .is_ok()
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn product_member_not_authorized_on_unlinked_project(pool: PgPool) {
    let (tenant, team) = fresh_tenant(&pool).await;
    let pm_only = human(&pool, "product-only").await;
    // 同 Team 的两个 Project：只关联其一。
    let linked = project(&pool, tenant, team, "linked").await;
    let unlinked = project(&pool, tenant, team, "unlinked").await;
    let prod = product(&pool, tenant, team, "Apollo").await;
    product_member(&pool, tenant, prod, pm_only).await;
    link(&pool, tenant, prod, linked).await;
    // 未关联不授权（IV-ACCESS-001 规则 5）。
    let err =
        require_project_member(&pool, pm_only, tenant, unlinked, CallerScope::TrustedHuman).await;
    assert!(matches!(err, Err(AuthzError::NotMember)));
    // 关联的仍可见。
    assert!(
        require_project_member(&pool, pm_only, tenant, linked, CallerScope::TrustedHuman)
            .await
            .is_ok()
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn combined_team_and_product_sources_visible(pool: PgPool) {
    let (tenant, team) = fresh_tenant(&pool).await;
    let both = human(&pool, "dual-source").await;
    join_team(&pool, tenant, team, both, "member").await;
    let linked = project(&pool, tenant, team, "linked").await;
    let other = project(&pool, tenant, team, "other").await;
    let prod = product(&pool, tenant, team, "Apollo").await;
    product_member(&pool, tenant, prod, both).await;
    link(&pool, tenant, prod, linked).await;
    // 组合来源：两支并集——两项目均可见（linked 走任一支、other 走 Team 支）。
    assert!(
        require_project_member(&pool, both, tenant, linked, CallerScope::TrustedHuman)
            .await
            .is_ok()
    );
    assert!(
        require_project_member(&pool, both, tenant, other, CallerScope::TrustedHuman)
            .await
            .is_ok()
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn link_withdrawal_revokes_product_member_visibility(pool: PgPool) {
    let (tenant, team) = fresh_tenant(&pool).await;
    let pm_only = human(&pool, "product-only").await;
    let proj = project(&pool, tenant, team, "linked").await;
    let prod = product(&pool, tenant, team, "Apollo").await;
    product_member(&pool, tenant, prod, pm_only).await;
    link(&pool, tenant, prod, proj).await;
    assert!(
        require_project_member(&pool, pm_only, tenant, proj, CallerScope::TrustedHuman)
            .await
            .is_ok()
    );
    // 撤回关联即失权（谓词限定 withdrawn_at IS NULL）。
    withdraw_link(&pool, prod, proj).await;
    let err = require_project_member(&pool, pm_only, tenant, proj, CallerScope::TrustedHuman).await;
    assert!(matches!(err, Err(AuthzError::NotMember)));
}

#[sqlx::test(migrations = "../../migrations")]
async fn other_products_membership_does_not_cross(pool: PgPool) {
    let (tenant, team) = fresh_tenant(&pool).await;
    let member_a = human(&pool, "member-a").await;
    let proj = project(&pool, tenant, team, "proj-b").await;
    let prod_b = product(&pool, tenant, team, "Beta").await;
    // 关联不存在（没人建过 link），member_a 是另一个 Product 的成员。
    let prod_a = product(&pool, tenant, team, "Alpha").await;
    product_member(&pool, tenant, prod_a, member_a).await;
    link(&pool, tenant, prod_b, proj).await;
    let err =
        require_project_member(&pool, member_a, tenant, proj, CallerScope::TrustedHuman).await;
    assert!(matches!(err, Err(AuthzError::NotMember)));
}

#[sqlx::test(migrations = "../../migrations")]
async fn explicit_grant_channel_does_not_inherit_product_membership(pool: PgPool) {
    let (tenant, team) = fresh_tenant(&pool).await;
    let pm_only = human(&pool, "product-only").await;
    let proj = project(&pool, tenant, team, "linked").await;
    let prod = product(&pool, tenant, team, "Apollo").await;
    product_member(&pool, tenant, prod, pm_only).await;
    link(&pool, tenant, prod, proj).await;
    // 显式通道（机器/凭据）只认 project_member 行；Product membership 不跨通道。
    let err =
        require_project_member(&pool, pm_only, tenant, proj, CallerScope::ExplicitGrant).await;
    assert!(matches!(err, Err(AuthzError::NotMember)));
    // 显式行仍照常生效（现行分支不回归）。
    sqlx::query(
        "INSERT INTO core.project_member (project_id, principal_id, tenant_id, role) \
         VALUES ($1, $2, $3, 'member')",
    )
    .bind(proj)
    .bind(pm_only)
    .bind(tenant)
    .execute(&pool)
    .await
    .unwrap();
    assert!(
        require_project_member(&pool, pm_only, tenant, proj, CallerScope::ExplicitGrant)
            .await
            .is_ok()
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn non_human_product_member_row_fail_closed(pool: PgPool) {
    let (tenant, team) = fresh_tenant(&pool).await;
    let bot = agent_principal(&pool, "runner-bot").await;
    let proj = project(&pool, tenant, team, "linked").await;
    let prod = product(&pool, tenant, team, "Apollo").await;
    // Agent 主体挂 Product 成员行（数据异常防御）：谓词 kind='human' 恒假。
    product_member(&pool, tenant, prod, bot).await;
    link(&pool, tenant, prod, proj).await;
    let err = require_project_member(&pool, bot, tenant, proj, CallerScope::TrustedHuman).await;
    assert!(matches!(err, Err(AuthzError::NotMember)));
}

// ─────────────────────────────────────────────────────────────── 聚合扫描测试

#[sqlx::test(migrations = "../../migrations")]
async fn product_scan_projects_three_sources_with_derived_fields(pool: PgPool) {
    let (tenant, team) = fresh_tenant(&pool).await;
    let viewer = human(&pool, "team-viewer").await;
    join_team(&pool, tenant, team, viewer, "member").await;
    let proj = project(&pool, tenant, team, "agg").await;
    let prod = product(&pool, tenant, team, "Apollo").await;
    link(&pool, tenant, prod, proj).await;

    let now = now_us();
    let iid = interaction(
        &pool,
        tenant,
        proj,
        "needs_decision",
        now + Duration::hours(2),
        now,
    )
    .await;
    let _wid = waiting(
        &pool,
        tenant,
        proj,
        Some(now + Duration::hours(1)),
        now,
        Some(iid),
    )
    .await;
    let _rid = review_approval(&pool, tenant, proj).await;
    let _did = design_approval(&pool, tenant, proj, viewer, now).await;

    let page = product_human_attention(&pool, tenant, viewer, prod, &filters())
        .await
        .unwrap();
    assert_eq!(page.total, 4);
    assert_eq!(page.project_count, 1);
    assert!(page.next_cursor.is_none());

    let types: Vec<&str> = page.items.iter().map(|i| i.item_type.as_str()).collect();
    // deadline 升序：waiting（1h）先于 interaction（2h），双 approval（无 deadline）沉底。
    assert_eq!(
        types,
        ["waiting", "interaction_required", "approval", "approval"]
    );

    // interaction 卡片：分型扩展 + 出处。
    let interaction_card = &page.items[1];
    assert_eq!(interaction_card.source_table, "delivery.task_interaction");
    assert_eq!(interaction_card.reason_class, "needs_decision");
    assert_eq!(interaction_card.reason, "needs_decision");
    assert!(interaction_card.run_id.is_some());
    assert_eq!(interaction_card.deadline_at, Some(now + Duration::hours(2)));
    let ext = interaction_card.interaction.as_ref().unwrap();
    assert_eq!(ext["question"], "请确认方案");
    assert_eq!(ext["required_response"], true);
    assert_eq!(ext["chain_open"], true);
    assert!(interaction_card.waiting.is_none());
    assert!(interaction_card.approval.is_none());

    // waiting 卡片：backed_by_interaction_id 派生 + status 恒 active（无 status 列）。
    let waiting_card = &page.items[0];
    assert_eq!(waiting_card.source_table, "delivery.task_waiting");
    assert_eq!(waiting_card.status, "active");
    assert_eq!(waiting_card.deadline_at, Some(now + Duration::hours(1)));
    assert_eq!(waiting_card.created_at, now);
    let wext = waiting_card.waiting.as_ref().unwrap();
    assert_eq!(wext["backed_by_interaction_id"], iid.to_string());
    assert!(wext["requested_from"].is_null());
    assert!(waiting_card.interaction.is_none());

    // 双 approval 卡片（同为 NULL deadline / 同 created_at，item_id tie-break，
    // 顺序不依赖具体先后——按 source_table 取卡断言）。
    let by_source = |name: &str| {
        page.items
            .iter()
            .find(|i| i.source_table == name)
            .expect("approval 卡片存在")
    };
    // review approval 卡片：deadline 恒 null、kind 透传、reason_class=approval。
    let review_card = by_source("governance.review_approval");
    assert_eq!(review_card.status, "pending");
    assert!(review_card.deadline_at.is_none());
    assert!(review_card.task_id.is_some());
    assert_eq!(review_card.kind.as_deref(), Some("manual_review"));
    assert_eq!(review_card.reason_class, "approval");
    let rext = review_card.approval.as_ref().unwrap();
    assert_eq!(rext["source"], "review");
    assert!(rext["target"].is_null());

    // design approval 卡片：task_id=null（GAP-5）+ target 派生。
    let design_card = by_source("design.design_approval");
    assert!(design_card.task_id.is_none());
    assert!(design_card.deadline_at.is_none());
    let dext = design_card.approval.as_ref().unwrap();
    assert_eq!(dext["source"], "design");
    assert!(dext["target"]["target_id"].is_string());
    assert_eq!(dext["target"]["target_hash"], "hash");

    // Product 级无卡片归属字段（skip 序列化后不出现在 payload）。
    let raw = serde_json::to_value(&page.items).unwrap();
    assert!(raw[0].get("product_id").is_none());
    assert!(raw[0].get("product_name").is_none());
}

#[sqlx::test(migrations = "../../migrations")]
async fn product_scan_excludes_unlinked_but_visible_project(pool: PgPool) {
    let (tenant, team) = fresh_tenant(&pool).await;
    let viewer = human(&pool, "team-viewer").await;
    join_team(&pool, tenant, team, viewer, "member").await;
    let linked = project(&pool, tenant, team, "linked").await;
    let unlinked = project(&pool, tenant, team, "unlinked").await;
    let prod = product(&pool, tenant, team, "Apollo").await;
    link(&pool, tenant, prod, linked).await;
    let now = now_us();
    interaction(&pool, tenant, linked, "needs_info", now, now).await;
    interaction(&pool, tenant, unlinked, "needs_info", now, now).await;

    // Product 级：Links 边界排除 unlinked（可见但不在 Links(P)）。
    let page = product_human_attention(&pool, tenant, viewer, prod, &filters())
        .await
        .unwrap();
    assert_eq!(page.total, 1);
    assert_eq!(page.items[0].project_id, linked);
    assert_eq!(page.project_count, 1);
}

#[sqlx::test(migrations = "../../migrations")]
async fn product_member_anchor_reads_linked_cards_without_team_membership(pool: PgPool) {
    let (tenant, team) = fresh_tenant(&pool).await;
    let pm_only = human(&pool, "product-only").await;
    let proj = project(&pool, tenant, team, "linked").await;
    let prod = product(&pool, tenant, team, "Apollo").await;
    product_member(&pool, tenant, prod, pm_only).await;
    link(&pool, tenant, prod, proj).await;
    let now = now_us();
    interaction(&pool, tenant, proj, "needs_info", now, now).await;

    // Product-only 成员：Product 上下文锚含 Product membership（IV-ACCESS-001）。
    let page = product_human_attention(&pool, tenant, pm_only, prod, &filters())
        .await
        .unwrap();
    assert_eq!(page.total, 1);
}

#[sqlx::test(migrations = "../../migrations")]
async fn product_anchor_rejects_non_member_and_missing_product(pool: PgPool) {
    let (tenant, team) = fresh_tenant(&pool).await;
    let outsider = human(&pool, "outsider").await;
    let proj = project(&pool, tenant, team, "proj").await;
    let prod = product(&pool, tenant, team, "Apollo").await;
    link(&pool, tenant, prod, proj).await;
    // 无 Team / Product membership → ProductNotFound（不泄露存在性）。
    let err = product_human_attention(&pool, tenant, outsider, prod, &filters())
        .await
        .unwrap_err();
    assert!(matches!(err, HumanAttentionError::ProductNotFound));
    // 不存在的 Product 同口径。
    let err = product_human_attention(&pool, tenant, outsider, Uuid::new_v4(), &filters())
        .await
        .unwrap_err();
    assert!(matches!(err, HumanAttentionError::ProductNotFound));
}

#[sqlx::test(migrations = "../../migrations")]
async fn tenant_scan_covers_full_visible_set_with_product_attribution(pool: PgPool) {
    let (tenant, team) = fresh_tenant(&pool).await;
    let viewer = human(&pool, "team-viewer").await;
    join_team(&pool, tenant, team, viewer, "member").await;
    let linked = project(&pool, tenant, team, "linked").await;
    let unlinked = project(&pool, tenant, team, "unlinked").await;
    let prod = product(&pool, tenant, team, "Apollo").await;
    link(&pool, tenant, prod, linked).await;
    let now = now_us();
    interaction(&pool, tenant, linked, "needs_info", now, now).await;
    interaction(&pool, tenant, unlinked, "needs_info", now, now).await;

    let mut f = filters();
    f.limit = 200;
    let page = tenant_human_attention(&pool, tenant, viewer, &f)
        .await
        .unwrap();
    // Visible 全集：未关联 Project 的卡片也在租户级入队（§3.5.7）。
    assert_eq!(page.total, 2);
    assert_eq!(page.project_count, 2);
    for item in &page.items {
        if item.project_id == linked {
            let pid = item.product_id.expect("已关联卡片带归属");
            assert_eq!(pid, prod);
            assert_eq!(item.product_name.as_deref(), Some("Apollo"));
        } else {
            // 无关联卡片两字段 null（§3.5.5）。
            assert!(item.product_id.is_none());
            assert!(item.product_name.is_none());
        }
    }
}

#[sqlx::test(migrations = "../../migrations")]
async fn tenant_scan_null_attribution_for_unlinked_project(pool: PgPool) {
    let (tenant, team) = fresh_tenant(&pool).await;
    let viewer = human(&pool, "team-viewer").await;
    join_team(&pool, tenant, team, viewer, "member").await;
    let unlinked = project(&pool, tenant, team, "unlinked").await;
    let now = now_us();
    interaction(&pool, tenant, unlinked, "needs_info", now, now).await;

    let page = tenant_human_attention(&pool, tenant, viewer, &filters())
        .await
        .unwrap();
    assert_eq!(page.total, 1);
    assert!(
        page.items[0].product_id.is_none(),
        "无关联卡片 product_id=null"
    );
    assert!(
        page.items[0].product_name.is_none(),
        "无关联卡片 product_name=null"
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn deadline_ordering_nulls_last_and_keyset_pagination(pool: PgPool) {
    let (tenant, team) = fresh_tenant(&pool).await;
    let viewer = human(&pool, "team-viewer").await;
    join_team(&pool, tenant, team, viewer, "member").await;
    let proj = project(&pool, tenant, team, "paged").await;
    let prod = product(&pool, tenant, team, "Apollo").await;
    link(&pool, tenant, prod, proj).await;

    let now = now_us();
    // deadline 升序段：3 个交互卡片（3h/1h/2h）→ 顺序 1h,2h,3h。
    interaction(
        &pool,
        tenant,
        proj,
        "needs_info",
        now + Duration::hours(3),
        now,
    )
    .await;
    interaction(
        &pool,
        tenant,
        proj,
        "needs_decision",
        now + Duration::hours(1),
        now,
    )
    .await;
    interaction(
        &pool,
        tenant,
        proj,
        "needs_approval",
        now + Duration::hours(2),
        now,
    )
    .await;
    // NULL 段：活跃 waiting 无 deadline + review approval（无列）→ 沉底。
    waiting(&pool, tenant, proj, None, now, None).await;
    let _rid = review_approval(&pool, tenant, proj).await;

    // 第一页 limit=2。
    let mut f = filters();
    f.limit = 2;
    let page1 = product_human_attention(&pool, tenant, viewer, prod, &f)
        .await
        .unwrap();
    assert_eq!(page1.total, 5, "total 独立于分页");
    assert_eq!(page1.items.len(), 2);
    assert_eq!(page1.items[0].deadline_at, Some(now + Duration::hours(1)));
    assert_eq!(page1.items[1].deadline_at, Some(now + Duration::hours(2)));
    let cursor = page1.next_cursor.expect("还有下一页");
    // truncated = total > 本页行数（§3.3 契约定义）。
    assert!(page1.total > page1.items.len() as i64);

    // 第二页（游标续页）。
    let mut f2 = filters();
    f2.limit = 2;
    f2.cursor = Some(cursor);
    let page2 = product_human_attention(&pool, tenant, viewer, prod, &f2)
        .await
        .unwrap();
    assert_eq!(page2.items.len(), 2);
    assert_eq!(page2.items[0].deadline_at, Some(now + Duration::hours(3)));
    // NULLS LAST 段开始：waiting（NULL deadline）先于 approval（同 NULL，
    // created_at 升序 tie-break——waiting.since=now 与 approval.created_at≈now，
    // 以 item_type 断言即可）。
    assert_eq!(page2.items[1].item_type, "waiting");
    let cursor2 = page2.next_cursor.expect("还有第三页");

    // 第三页：剩余 NULL 段行。
    let mut f3 = filters();
    f3.limit = 2;
    f3.cursor = Some(cursor2);
    let page3 = product_human_attention(&pool, tenant, viewer, prod, &f3)
        .await
        .unwrap();
    assert_eq!(page3.items.len(), 1);
    assert_eq!(page3.items[0].item_type, "approval");
    assert!(page3.items[0].deadline_at.is_none());
    assert!(page3.next_cursor.is_none(), "取尽即无游标");
}

#[sqlx::test(migrations = "../../migrations")]
async fn cursor_with_null_deadline_key_positions_after_nulls_last_segment(pool: PgPool) {
    let (tenant, team) = fresh_tenant(&pool).await;
    let viewer = human(&pool, "team-viewer").await;
    join_team(&pool, tenant, team, viewer, "member").await;
    let proj = project(&pool, tenant, team, "nulledge").await;
    let prod = product(&pool, tenant, team, "Apollo").await;
    link(&pool, tenant, prod, proj).await;

    let now = now_us();
    waiting(&pool, tenant, proj, None, now, None).await;
    let _rid = review_approval(&pool, tenant, proj).await;

    // 首页取到 NULL deadline 段的 waiting（limit=1，末行键含 NULL → 游标可续）。
    let mut f = filters();
    f.limit = 1;
    let page1 = product_human_attention(&pool, tenant, viewer, prod, &f)
        .await
        .unwrap();
    assert_eq!(page1.items[0].item_type, "waiting");
    let cursor = page1.next_cursor.expect("NULL 段游标必须可定位续页");

    let mut f2 = filters();
    f2.limit = 5;
    f2.cursor = Some(cursor);
    let page2 = product_human_attention(&pool, tenant, viewer, prod, &f2)
        .await
        .unwrap();
    // NULLS LAST 段续页定位唯一：只余 approval，waiting 不重复出现。
    assert_eq!(page2.items.len(), 1);
    assert_eq!(page2.items[0].item_type, "approval");
}

#[sqlx::test(migrations = "../../migrations")]
async fn item_type_and_reason_class_filters(pool: PgPool) {
    let (tenant, team) = fresh_tenant(&pool).await;
    let viewer = human(&pool, "team-viewer").await;
    join_team(&pool, tenant, team, viewer, "member").await;
    let proj = project(&pool, tenant, team, "filter").await;
    let prod = product(&pool, tenant, team, "Apollo").await;
    link(&pool, tenant, prod, proj).await;
    let now = now_us();
    interaction(&pool, tenant, proj, "needs_info", now, now).await;
    let _rid = review_approval(&pool, tenant, proj).await;

    // item_type=approval。
    let mut f = filters();
    f.item_types = Some(vec!["approval".into()]);
    let page = product_human_attention(&pool, tenant, viewer, prod, &f)
        .await
        .unwrap();
    assert_eq!(page.total, 1);
    assert_eq!(page.items[0].item_type, "approval");

    // reason_class CSV。
    let mut f2 = filters();
    f2.reason_classes = Some(vec!["needs_info".into(), "no_executor_available".into()]);
    let page2 = product_human_attention(&pool, tenant, viewer, prod, &f2)
        .await
        .unwrap();
    assert_eq!(page2.total, 1);
    assert_eq!(page2.items[0].reason_class, "needs_info");

    // project_id 过滤器在数据集内。
    let mut f3 = filters();
    f3.project_id = Some(proj);
    let page3 = product_human_attention(&pool, tenant, viewer, prod, &f3)
        .await
        .unwrap();
    assert_eq!(page3.total, 2);
    assert_eq!(page3.project_count, 1);

    // project_id 不在数据集（其他租户项目）→ ProjectNotInScope（404 口径）。
    let (other_tenant, other_team) = fresh_tenant(&pool).await;
    let other_proj = project(&pool, other_tenant, other_team, "elsewhere").await;
    let mut f4 = filters();
    f4.project_id = Some(other_proj);
    let err = product_human_attention(&pool, tenant, viewer, prod, &f4)
        .await
        .unwrap_err();
    assert!(matches!(err, HumanAttentionError::ProjectNotInScope));
}

#[sqlx::test(migrations = "../../migrations")]
async fn invalid_cursor_maps_to_bad_request(pool: PgPool) {
    let (tenant, team) = fresh_tenant(&pool).await;
    let viewer = human(&pool, "team-viewer").await;
    join_team(&pool, tenant, team, viewer, "member").await;
    let proj = project(&pool, tenant, team, "cur").await;
    let prod = product(&pool, tenant, team, "Apollo").await;
    link(&pool, tenant, prod, proj).await;

    let mut f = filters();
    f.cursor = Some("not-a-cursor".into());
    let err = product_human_attention(&pool, tenant, viewer, prod, &f)
        .await
        .unwrap_err();
    assert!(matches!(err, HumanAttentionError::BadRequest(_)));
}

#[sqlx::test(migrations = "../../migrations")]
async fn repeated_reads_are_side_effect_free(pool: PgPool) {
    let (tenant, team) = fresh_tenant(&pool).await;
    let viewer = human(&pool, "team-viewer").await;
    join_team(&pool, tenant, team, viewer, "member").await;
    let proj = project(&pool, tenant, team, "idem").await;
    let prod = product(&pool, tenant, team, "Apollo").await;
    link(&pool, tenant, prod, proj).await;
    let now = now_us();
    interaction(&pool, tenant, proj, "needs_info", now, now).await;

    let a = product_human_attention(&pool, tenant, viewer, prod, &filters())
        .await
        .unwrap();
    let b = product_human_attention(&pool, tenant, viewer, prod, &filters())
        .await
        .unwrap();
    // 纯只读：重复读同型同量（created_at 时间戳比对）。
    assert_eq!(a.total, b.total);
    assert_eq!(a.items.len(), b.items.len());
    assert_eq!(a.items[0].item_id, b.items[0].item_id);
    // 源表未被改写（status 仍 pending）。
    let status: String = sqlx::query_scalar("SELECT status FROM delivery.task_interaction LIMIT 1")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(status, "pending");
}

#[sqlx::test(migrations = "../../migrations")]
async fn multi_link_attribution_picks_deterministic_first(pool: PgPool) {
    let (tenant, team) = fresh_tenant(&pool).await;
    let viewer = human(&pool, "team-viewer").await;
    join_team(&pool, tenant, team, viewer, "member").await;
    let proj = project(&pool, tenant, team, "multi").await;
    // 同一 Project 关联两个 Product（不同行，均有效）。
    let prod_alpha = product(&pool, tenant, team, "Alpha").await;
    let prod_beta = product(&pool, tenant, team, "Beta").await;
    link(&pool, tenant, prod_beta, proj).await;
    link(&pool, tenant, prod_alpha, proj).await;
    let now = now_us();
    interaction(&pool, tenant, proj, "needs_info", now, now).await;

    // 多关联归属口径（实现期定义项 2）：(product.name ASC, product.id ASC) 首条。
    let page = tenant_human_attention(&pool, tenant, viewer, &filters())
        .await
        .unwrap();
    assert_eq!(page.total, 1);
    assert_eq!(
        page.items[0].product_id,
        Some(prod_alpha),
        "按 name ASC 取 Alpha"
    );
    assert_eq!(page.items[0].product_name.as_deref(), Some("Alpha"));
}
