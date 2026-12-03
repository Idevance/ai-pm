//! PDO-03B — Product-scoped Planner 读取范围解析器（scope 矩阵）。
//!
//! 验收映射（任务书 §7 Scope 解析 1~10 + 读取权限 11/14/15）：
//! 1. 共同 Product Link → sibling 入 scope；
//! 2. 不从 sibling 的其他 Product 传递扩张；
//! 3. 不同 Product 不纳入；
//! 4. Link withdrawn 后 sibling 即刻出 scope；
//! 5. 无 Product Link 的 anchor 仅返回自身；
//! 6. deleted sibling 不返回；
//! 7. 跨租户 Project / 伪造 Link 不入 scope；
//! 8. 多共同 Product：Project 不重复、provenance 不丢；
//! 9. Project Closed 历史内容可读（scope 含 closed）；
//! 10. Product 暂停/归档不破坏历史读取 scope；
//! 11. anchor 缺失/跨租户/deleted → NotFound（不泄漏存在性）；
//! 12. 真实 Link CRUD（`create_product_link` / `end_product_link`）与 resolver 联动。

use pm_application::actor::AuditActor;
use pm_application::bootstrap::{bootstrap_project, BootstrapRequest};
use pm_application::planner_scope::{resolve_planner_project_read_scope, PlannerScopeError};
use pm_application::product::{create_product_link, end_product_link};
use pm_domain::SYSTEM_TENANT;
use sqlx::PgPool;
use uuid::Uuid;

/// 项目 + 人类 principal（bootstrap 产物；principal 自动成为项目成员 owner）。
async fn project(pool: &PgPool, code: &str) -> (Uuid, Uuid) {
    let o = bootstrap_project(
        pool,
        BootstrapRequest {
            project_code: code.to_string(),
            project_name: code.to_string(),
            tenant_id: SYSTEM_TENANT,
        },
    )
    .await
    .unwrap();
    (o.project_id, o.human_id)
}

/// 直种 Product（team + product；状态默认 normal）。
async fn seed_product(pool: &PgPool, name: &str) -> Uuid {
    sqlx::query_scalar(
        "WITH t AS ( \
             INSERT INTO core.team (tenant_id, name) \
             SELECT $2, $1 || '-team' RETURNING id, tenant_id \
         ) INSERT INTO core.product (team_id, tenant_id, key, name) \
           SELECT id, tenant_id, 'P-' || upper(substring(gen_random_uuid()::text from 1 for 8)), $1 \
           FROM t RETURNING id",
    )
    .bind(name)
    .bind(SYSTEM_TENANT)
    .fetch_one(pool)
    .await
    .unwrap()
}

/// 直种有效 Link（绕过 CRUD 守卫的矩阵种子；真实 CRUD 联动见 dedicated 用例）。
async fn seed_link(pool: &PgPool, product_id: Uuid, project_id: Uuid) -> Uuid {
    sqlx::query_scalar(
        "INSERT INTO core.product_project_link (product_id, project_id, tenant_id) \
         VALUES ($1, $2, (SELECT tenant_id FROM core.project WHERE id = $2)) RETURNING id",
    )
    .bind(product_id)
    .bind(project_id)
    .fetch_one(pool)
    .await
    .unwrap()
}

/// 直种 Product Owner 成员行（create_product_link 写权前置）。
async fn seed_product_owner(pool: &PgPool, product_id: Uuid, principal_id: Uuid) {
    sqlx::query(
        "INSERT INTO core.product_member (product_id, principal_id, tenant_id, role) \
         SELECT $2, $1, p.tenant_id, 'owner' FROM core.product p WHERE p.id = $2",
    )
    .bind(principal_id)
    .bind(product_id)
    .execute(pool)
    .await
    .unwrap();
}

fn actor(principal_id: Uuid) -> AuditActor {
    AuditActor {
        principal_id,
        identity_id: None,
        client: None,
        auth_mode: None,
        claimed_device_id: None,
    }
}

async fn scope_of(
    pool: &PgPool,
    anchor: Uuid,
) -> pm_application::planner_scope::PlannerProjectReadScope {
    resolve_planner_project_read_scope(pool, SYSTEM_TENANT, anchor)
        .await
        .unwrap()
}

/// ① 真实 CRUD 联动：A、B 经 `create_product_link` 共同关联 P → A 能解析到 B；
/// `end_product_link` 撤回后 B 即刻出 scope（任务书 1/4/7 组合）。
#[sqlx::test(migrations = "../../migrations")]
async fn real_crud_link_drives_scope(pool: PgPool) {
    let (a, human) = project(&pool, "PS-01").await;
    let (b, _) = project(&pool, "PS-02").await;
    let p = seed_product(&pool, "Alpha").await;
    seed_product_owner(&pool, p, human).await;

    let link_a = create_product_link(&pool, &actor(human), human, p, a)
        .await
        .unwrap();
    create_product_link(&pool, &actor(human), human, p, b)
        .await
        .unwrap();

    let scope = scope_of(&pool, a).await;
    assert!(
        scope.contains(b),
        "sibling sharing active link must be in scope"
    );
    assert!(scope.contains(a));
    let prov = scope.provenance_of(b).unwrap();
    assert_eq!(prov.len(), 1);
    assert_eq!(
        prov[0].product_id, p,
        "provenance records the Product that admitted the sibling"
    );
    assert_eq!(prov[0].link_id, {
        // anchor 视角下 B 的 link 即 CRUD 返回的那条
        sqlx::query_scalar::<_, Uuid>(
            "SELECT id FROM core.product_project_link \
              WHERE product_id = $1 AND project_id = $2 AND withdrawn_at IS NULL",
        )
        .bind(p)
        .bind(b)
        .fetch_one(&pool)
        .await
        .unwrap()
    });

    // 撤回 B 的 Link → 下一次解析 B 不再出现（撤回用 B 那条；先查出其 link_id）。
    let link_b: Uuid = sqlx::query_scalar(
        "SELECT id FROM core.product_project_link \
          WHERE product_id = $1 AND project_id = $2 AND withdrawn_at IS NULL",
    )
    .bind(p)
    .bind(b)
    .fetch_one(&pool)
    .await
    .unwrap();
    end_product_link(&pool, &actor(human), human, link_b)
        .await
        .unwrap();
    let _ = link_a; // anchor 自己的 link 仍在 scope

    let scope = scope_of(&pool, a).await;
    assert!(
        !scope.contains(b),
        "withdrawn link must remove sibling immediately"
    );
    assert!(scope.contains(a), "anchor always included");
}

/// ② 非传递：A→P；B→P+Q；C→Q。A 的 scope = {A,B}，不含 C。
#[sqlx::test(migrations = "../../migrations")]
async fn scope_is_not_transitive_through_sibling_products(pool: PgPool) {
    let (a, _) = project(&pool, "PT-A").await;
    let (b, _) = project(&pool, "PT-B").await;
    let (c, _) = project(&pool, "PT-C").await;
    let p = seed_product(&pool, "P1").await;
    let q = seed_product(&pool, "Q1").await;
    seed_link(&pool, p, a).await;
    seed_link(&pool, p, b).await;
    seed_link(&pool, q, b).await;
    seed_link(&pool, q, c).await;

    let scope = scope_of(&pool, a).await;
    assert!(scope.contains(b));
    assert!(
        !scope.contains(c),
        "must not traverse through sibling's other product"
    );
    assert_eq!(scope.project_ids().len(), 2);
}

/// ③ 不同 Product：A→P、B→Q → B 不入 A 的 scope。
#[sqlx::test(migrations = "../../migrations")]
async fn different_products_do_not_expand_scope(pool: PgPool) {
    let (a, _) = project(&pool, "PU-A").await;
    let (b, _) = project(&pool, "PU-B").await;
    let p = seed_product(&pool, "P2").await;
    let q = seed_product(&pool, "Q2").await;
    seed_link(&pool, p, a).await;
    seed_link(&pool, q, b).await;

    let scope = scope_of(&pool, a).await;
    assert!(!scope.contains(b));
    assert_eq!(scope.project_ids(), vec![a]);
}

/// ⑤ 无有效 Product Link 的 anchor：仅返回自身（links 为空）。
#[sqlx::test(migrations = "../../migrations")]
async fn anchor_without_links_returns_only_itself(pool: PgPool) {
    let (a, _) = project(&pool, "PV-A").await;
    let (b, _) = project(&pool, "PV-B").await; // 干扰项：其他项目存在但不该出现

    let scope = scope_of(&pool, a).await;
    assert_eq!(scope.project_ids(), vec![a]);
    assert!(scope.provenance_of(a).unwrap().is_empty());
    assert!(!scope.contains(b));
}

/// ⑥ deleted sibling 不纳入；⑨ closed sibling 纳入（历史普通内容可读）。
#[sqlx::test(migrations = "../../migrations")]
async fn lifecycle_filters_deleted_but_keeps_closed(pool: PgPool) {
    let (a, _) = project(&pool, "PW-A").await;
    let (deleted_b, _) = project(&pool, "PW-D").await;
    let (closed_c, _) = project(&pool, "PW-C").await;
    let p = seed_product(&pool, "P3").await;
    seed_link(&pool, p, a).await;
    seed_link(&pool, p, deleted_b).await;
    seed_link(&pool, p, closed_c).await;

    sqlx::query("UPDATE core.project SET status = 'deleted' WHERE id = $1")
        .bind(deleted_b)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("UPDATE core.project SET status = 'closed' WHERE id = $1")
        .bind(closed_c)
        .execute(&pool)
        .await
        .unwrap();

    let scope = scope_of(&pool, a).await;
    assert!(
        !scope.contains(deleted_b),
        "deleted (soft-delete terminal) must be excluded"
    );
    assert!(
        scope.contains(closed_c),
        "closed keeps historical ordinary content readable"
    );
    let c_entry = scope
        .projects()
        .iter()
        .find(|e| e.project_id() == closed_c)
        .unwrap();
    assert_eq!(
        c_entry.status(),
        "closed",
        "native lifecycle status preserved for planner"
    );
}

/// ⑦ 跨租户不纳入：tenant2 的完整 Product/Project/Link 链 + 伪造同租户 ID 的
/// Link 行（tenant=SYSTEM 但 project 属 tenant2）均不得进入。
#[sqlx::test(migrations = "../../migrations")]
async fn cross_tenant_projects_and_forged_links_excluded(pool: PgPool) {
    let (a, _) = project(&pool, "PX-A").await;
    let p = seed_product(&pool, "P4").await;
    seed_link(&pool, p, a).await;

    // tenant2 完整链。
    let tenant2: Uuid = sqlx::query_scalar(
        "INSERT INTO core.tenant (provider, external_key, display_name) \
         VALUES ('lmms', 'pdo03b-t2', 't2') RETURNING id",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    let customer2: Uuid = sqlx::query_scalar(
        "INSERT INTO core.customer (tenant_id, code, name, status) \
         VALUES ($1, 'C2', 'c2', 'active') RETURNING id",
    )
    .bind(tenant2)
    .fetch_one(&pool)
    .await
    .unwrap();
    let b2: Uuid = sqlx::query_scalar(
        "INSERT INTO core.project (tenant_id, customer_id, code, name, status) \
         VALUES ($1, $2, 'PX-T2', 'PX-T2', 'active') RETURNING id",
    )
    .bind(tenant2)
    .bind(customer2)
    .fetch_one(&pool)
    .await
    .unwrap();
    let team2: Uuid = sqlx::query_scalar(
        "INSERT INTO core.team (tenant_id, name) VALUES ($1, 't2-team') RETURNING id",
    )
    .bind(tenant2)
    .fetch_one(&pool)
    .await
    .unwrap();
    let p2: Uuid = sqlx::query_scalar(
        "INSERT INTO core.product (team_id, tenant_id, key, name) \
         VALUES ($1, $2, 'P-T2', 'T2 Product') RETURNING id",
    )
    .bind(team2)
    .bind(tenant2)
    .fetch_one(&pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO core.product_project_link (product_id, project_id, tenant_id) \
         VALUES ($1, $2, $3)",
    )
    .bind(p2)
    .bind(b2)
    .bind(tenant2)
    .execute(&pool)
    .await
    .unwrap();

    // 伪造：tenant 列写 SYSTEM_TENANT，project 却是 tenant2 的（FK 不校验租户）。
    sqlx::query(
        "INSERT INTO core.product_project_link (product_id, project_id, tenant_id) \
         VALUES ($1, $2, $3)",
    )
    .bind(p)
    .bind(b2)
    .bind(SYSTEM_TENANT)
    .execute(&pool)
    .await
    .unwrap();

    let scope = scope_of(&pool, a).await;
    assert!(
        !scope.contains(b2),
        "cross-tenant project must never enter scope"
    );
    assert_eq!(scope.project_ids(), vec![a]);
}

/// ⑧ 多共同 Product：B 不重复、provenance 两条不丢。
#[sqlx::test(migrations = "../../migrations")]
async fn multiple_shared_products_merge_provenance(pool: PgPool) {
    let (a, _) = project(&pool, "PY-A").await;
    let (b, _) = project(&pool, "PY-B").await;
    let p1 = seed_product(&pool, "Multi1").await;
    let p2 = seed_product(&pool, "Multi2").await;
    seed_link(&pool, p1, a).await;
    seed_link(&pool, p1, b).await;
    seed_link(&pool, p2, a).await;
    seed_link(&pool, p2, b).await;

    let scope = scope_of(&pool, a).await;
    let b_entries: Vec<_> = scope
        .projects()
        .iter()
        .filter(|e| e.project_id() == b)
        .collect();
    assert_eq!(
        b_entries.len(),
        1,
        "project must not be duplicated across products"
    );
    let mut products: Vec<Uuid> = b_entries[0].links().iter().map(|l| l.product_id).collect();
    products.sort();
    let mut expected = vec![p1, p2];
    expected.sort();
    assert_eq!(
        products, expected,
        "provenance must keep every admitting product/link (ordered by link time, not insertion)"
    );
    let link_ids: Vec<_> = b_entries[0].links().iter().map(|l| l.link_id).collect();
    assert_eq!(link_ids.len(), 2);
}

/// ⑩ Product 暂停/归档不破坏历史读取 scope（执行门禁 ≠ 读取门禁）。
#[sqlx::test(migrations = "../../migrations")]
async fn product_lifecycle_does_not_break_read_scope(pool: PgPool) {
    let (a, _) = project(&pool, "PZ-A").await;
    let (b, _) = project(&pool, "PZ-B").await;
    let p = seed_product(&pool, "P5").await;
    seed_link(&pool, p, a).await;
    seed_link(&pool, p, b).await;

    for status in ["suspended", "resuming", "archived"] {
        sqlx::query("UPDATE core.product SET status = $2 WHERE id = $1")
            .bind(p)
            .bind(status)
            .execute(&pool)
            .await
            .unwrap();
        let scope = scope_of(&pool, a).await;
        assert!(
            scope.contains(b),
            "product status {status} must not break historical read scope"
        );
    }
}

/// ⑪ anchor 缺失 / 跨租户 / deleted → NotFound（统一不泄漏存在性）。
#[sqlx::test(migrations = "../../migrations")]
async fn anchor_fact_failures_are_not_found(pool: PgPool) {
    // 不存在。
    let err = resolve_planner_project_read_scope(&pool, SYSTEM_TENANT, Uuid::new_v4())
        .await
        .unwrap_err();
    assert!(matches!(err, PlannerScopeError::NotFound));

    // tenant2 里的项目用 SYSTEM_TENANT 查 → NotFound。
    let tenant2: Uuid = sqlx::query_scalar(
        "INSERT INTO core.tenant (provider, external_key, display_name) \
         VALUES ('lmms', 'pdo03b-t3', 't3') RETURNING id",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    let customer2: Uuid = sqlx::query_scalar(
        "INSERT INTO core.customer (tenant_id, code, name, status) \
         VALUES ($1, 'C3', 'c3', 'active') RETURNING id",
    )
    .bind(tenant2)
    .fetch_one(&pool)
    .await
    .unwrap();
    let b3: Uuid = sqlx::query_scalar(
        "INSERT INTO core.project (tenant_id, customer_id, code, name, status) \
         VALUES ($1, $2, 'PN-T3', 'PN-T3', 'active') RETURNING id",
    )
    .bind(tenant2)
    .bind(customer2)
    .fetch_one(&pool)
    .await
    .unwrap();
    let err = resolve_planner_project_read_scope(&pool, SYSTEM_TENANT, b3)
        .await
        .unwrap_err();
    assert!(matches!(err, PlannerScopeError::NotFound));

    // deleted anchor → NotFound（deleted 无可读上下文）。
    let (d, _) = project(&pool, "PN-D").await;
    sqlx::query("UPDATE core.project SET status = 'deleted' WHERE id = $1")
        .bind(d)
        .execute(&pool)
        .await
        .unwrap();
    let err = resolve_planner_project_read_scope(&pool, SYSTEM_TENANT, d)
        .await
        .unwrap_err();
    assert!(matches!(err, PlannerScopeError::NotFound));
}

/// ⑫ 稳定排序：多 sibling 按 (code, project_id) 稳定输出。
#[sqlx::test(migrations = "../../migrations")]
async fn scope_ordering_is_stable(pool: PgPool) {
    let (a, _) = project(&pool, "SO-00").await;
    let (b1, _) = project(&pool, "SO-02").await;
    let (b2, _) = project(&pool, "SO-01").await;
    let p = seed_product(&pool, "P6").await;
    seed_link(&pool, p, a).await;
    seed_link(&pool, p, b1).await;
    seed_link(&pool, p, b2).await;

    for _ in 0..3 {
        let scope = scope_of(&pool, a).await;
        let codes: Vec<String> = scope
            .projects()
            .iter()
            .map(|e| e.code().to_string())
            .collect();
        assert_eq!(
            codes,
            vec!["SO-00", "SO-01", "SO-02"],
            "stable (code, id) ordering"
        );
    }
}

// ───────────────────────── FIX1-01：Product/Link/Project 租户组合矩阵 ────────

/// 多租户种子：租户 + 客户 + 项目（不经 bootstrap——需要任意租户的项目行）。
async fn seed_tenant_project(pool: &PgPool, tenant: Uuid, code: &str) -> Uuid {
    let customer: Uuid = sqlx::query_scalar(
        "INSERT INTO core.customer (tenant_id, code, name, status) \
         VALUES ($1, $2, $2, 'active') RETURNING id",
    )
    .bind(tenant)
    .bind(code)
    .fetch_one(pool)
    .await
    .unwrap();
    sqlx::query_scalar(
        "INSERT INTO core.project (tenant_id, customer_id, code, name, status) \
         VALUES ($1, $2, $3, $3, 'active') RETURNING id",
    )
    .bind(tenant)
    .bind(customer)
    .bind(code)
    .fetch_one(pool)
    .await
    .unwrap()
}

/// 任意租户的 Product（独立 team）。
async fn seed_product_in(pool: &PgPool, tenant: Uuid, name: &str) -> Uuid {
    sqlx::query_scalar(
        "WITH t AS ( \
             INSERT INTO core.team (tenant_id, name) \
             SELECT $2, $1 || '-team' RETURNING id, tenant_id \
         ) INSERT INTO core.product (team_id, tenant_id, key, name) \
           SELECT id, tenant_id, 'P-' || upper(substring(gen_random_uuid()::text from 1 for 8)), $1 \
           FROM t RETURNING id",
    )
    .bind(name)
    .bind(tenant)
    .fetch_one(pool)
    .await
    .unwrap()
}

/// 显式三参数 Link（FIX1-01 租户组合矩阵种子；FK 只校验存在性，
/// 允许写入三方不同租户的异常行——正是读取路径必须防御的形态）。
async fn seed_link_raw(pool: &PgPool, product_id: Uuid, project_id: Uuid, tenant_id: Uuid) {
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
}

/// 组合 B（审查点名的原缺口形态）：Product 属 Tenant A、anchor 与 sibling
/// Project 属 Tenant B、Link 行 tenant 写成 Tenant B——「跨租户 Product +
/// 本租户 Link + 本租户 Project」不得把 sibling 纳入 Tenant B 的 scope
/// （`p.tenant_id = l.tenant_id` 核对）；正常同租户链不受影响。
#[sqlx::test(migrations = "../../migrations")]
async fn product_tenant_mismatch_with_local_link_excluded(pool: PgPool) {
    let tenant_a: Uuid = sqlx::query_scalar(
        "INSERT INTO core.tenant (provider, external_key, display_name) \
         VALUES ('lmms', 'fx1-a', 'fx-a') RETURNING id",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    let tenant_b: Uuid = sqlx::query_scalar(
        "INSERT INTO core.tenant (provider, external_key, display_name) \
         VALUES ('lmms', 'fx1-b', 'fx-b') RETURNING id",
    )
    .fetch_one(&pool)
    .await
    .unwrap();

    let product_a = seed_product_in(&pool, tenant_a, "ForeignProduct").await;
    let anchor_b = seed_tenant_project(&pool, tenant_b, "FX-ANB").await;
    let sibling_b = seed_tenant_project(&pool, tenant_b, "FX-SNB").await;

    // 异常行：Product(Tenant A) ← Link(tenant=B) → Project(Tenant B)。
    seed_link_raw(&pool, product_a, anchor_b, tenant_b).await;
    seed_link_raw(&pool, product_a, sibling_b, tenant_b).await;

    let scope = resolve_planner_project_read_scope(&pool, tenant_b, anchor_b)
        .await
        .unwrap();
    assert!(
        !scope.contains(sibling_b),
        "cross-tenant product must never admit a local sibling"
    );
    assert_eq!(
        scope.project_ids(),
        vec![anchor_b],
        "scope falls back to anchor only"
    );
    assert!(scope.provenance_of(anchor_b).unwrap().is_empty());

    // 正常同租户对照：同租户 Product + Link + Project 立即生效（不受影响）。
    let product_b = seed_product_in(&pool, tenant_b, "LocalProduct").await;
    seed_link_raw(&pool, product_b, anchor_b, tenant_b).await;
    seed_link_raw(&pool, product_b, sibling_b, tenant_b).await;
    let scope = resolve_planner_project_read_scope(&pool, tenant_b, anchor_b)
        .await
        .unwrap();
    assert!(
        scope.contains(sibling_b),
        "legitimate same-tenant chain unaffected"
    );
    let prov = scope.provenance_of(sibling_b).unwrap();
    assert_eq!(prov.len(), 1, "only the legitimate link survives");
    assert_eq!(prov[0].product_id, product_b);
    assert_ne!(prov[0].product_id, product_a);
}

/// 组合 D：Link tenant = Product tenant（Tenant A），Project 属 Tenant B
/// ——`pr.tenant_id = l.tenant_id` 排除（Link 与 Project 不同租户）。
#[sqlx::test(migrations = "../../migrations")]
async fn link_tenant_matches_product_but_not_project_excluded(pool: PgPool) {
    let tenant_a: Uuid = sqlx::query_scalar(
        "INSERT INTO core.tenant (provider, external_key, display_name) \
         VALUES ('lmms', 'fx2-a', 'fx2-a') RETURNING id",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    let tenant_b: Uuid = sqlx::query_scalar(
        "INSERT INTO core.tenant (provider, external_key, display_name) \
         VALUES ('lmms', 'fx2-b', 'fx2-b') RETURNING id",
    )
    .fetch_one(&pool)
    .await
    .unwrap();

    let product_a = seed_product_in(&pool, tenant_a, "AProduct").await;
    let anchor_b = seed_tenant_project(&pool, tenant_b, "FX2-ANB").await;
    let sibling_b = seed_tenant_project(&pool, tenant_b, "FX2-SNB").await;

    // 异常行：tenant=A 的 Link 挂 A 的 Product 与 B 的 Project。
    seed_link_raw(&pool, product_a, anchor_b, tenant_a).await;
    seed_link_raw(&pool, product_a, sibling_b, tenant_a).await;

    let scope = resolve_planner_project_read_scope(&pool, tenant_b, anchor_b)
        .await
        .unwrap();
    assert!(!scope.contains(sibling_b));
    assert_eq!(scope.project_ids(), vec![anchor_b]);
}

/// 组合 C：Product 与 Project 同属本租户，Link 行 tenant 却写成其他租户
/// ——`l.tenant_id = $2` 排除（Link 租户不符）。
#[sqlx::test(migrations = "../../migrations")]
async fn link_tenant_mismatch_excluded_even_when_product_and_project_local(pool: PgPool) {
    let other: Uuid = sqlx::query_scalar(
        "INSERT INTO core.tenant (provider, external_key, display_name) \
         VALUES ('lmms', 'fx3-x', 'fx3-x') RETURNING id",
    )
    .fetch_one(&pool)
    .await
    .unwrap();

    let product = seed_product(&pool, "LocalProduct").await;
    let anchor = project(&pool, "FX3-AN").await.0;
    let sibling = project(&pool, "FX3-SN").await.0;

    // 异常行：本租户 Product/Project，Link tenant = other。
    seed_link_raw(&pool, product, anchor, other).await;
    seed_link_raw(&pool, product, sibling, other).await;

    let scope = scope_of(&pool, anchor).await;
    assert!(
        !scope.contains(sibling),
        "link with foreign tenant_id must be ignored"
    );
    assert_eq!(scope.project_ids(), vec![anchor]);
    assert!(scope.provenance_of(anchor).unwrap().is_empty());
}

/// 全异常组合叠加：三种伪造 Link 同时存在时 scope 仍只含 anchor，且随后补入
/// 的正常 Link 立即生效（fail-closed 且不误伤）。
///
/// 注意 (product_id, project_id) 活跃对唯一（`uq_product_project_link_active`），
/// 各组合须用不同 Product/Project 配对。
#[sqlx::test(migrations = "../../migrations")]
async fn mixed_forged_links_all_excluded(pool: PgPool) {
    let tenant_x: Uuid = sqlx::query_scalar(
        "INSERT INTO core.tenant (provider, external_key, display_name) \
         VALUES ('lmms', 'fx4-x', 'fx4-x') RETURNING id",
    )
    .fetch_one(&pool)
    .await
    .unwrap();

    let foreign_product = seed_product_in(&pool, tenant_x, "XProduct").await;
    let foreign_product2 = seed_product_in(&pool, tenant_x, "XProduct2").await;
    let anchor = project(&pool, "FX4-AN").await.0;
    let sibling = project(&pool, "FX4-SN").await.0;
    let product = seed_product(&pool, "LocalProduct").await;
    let legit_product = seed_product(&pool, "LegitProduct").await;

    // 三种伪造形态：
    // ① Product 外租户 + Link 本租户 + Project 本租户（组合 B）。
    seed_link_raw(&pool, foreign_product, anchor, SYSTEM_TENANT).await;
    seed_link_raw(&pool, foreign_product, sibling, SYSTEM_TENANT).await;
    // ② Link 外租户 + Product/Project 本租户（组合 C）。
    seed_link_raw(&pool, product, sibling, tenant_x).await;
    // ③ Link/Product 外租户 + Project 本租户（组合 D 变体）。
    seed_link_raw(&pool, foreign_product2, sibling, tenant_x).await;

    let scope = scope_of(&pool, anchor).await;
    assert_eq!(
        scope.project_ids(),
        vec![anchor],
        "all forged combos excluded"
    );

    // 随后补一条正常 Link → 立即生效（fail-closed 不误伤正常链）。
    seed_link(&pool, legit_product, anchor).await;
    seed_link(&pool, legit_product, sibling).await;
    let scope = scope_of(&pool, anchor).await;
    assert!(scope.contains(sibling));
    assert_eq!(scope.provenance_of(sibling).unwrap().len(), 1);
}
