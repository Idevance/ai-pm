//! DEV-TASK-141 · 聚合读面 REST 契约测试（Product 级 + 租户级，D23-2 授权）。
//!
//! 契约 = dev-ai-om V0.3 blob `12ad69cf`。覆盖点：
//! - 三类来源（interaction / waiting / review+design approval）建卡 → 聚合可见
//!   （payload 分型扩展、deadline 语义、信封字段）；
//! - 跨 Project 隔离（Product 级 Links 边界）与未关联 Project 排除；
//! - IV-ACCESS-001（GAP-2）：Product-only 成员经 Product 锚访问聚合面；
//! - 键集分页翻页 + NULL deadline 游标续页 + total/truncated 每页独立；
//! - 通道口径（机器/凭据 404）、跨租户 404、project_id 越界 404、
//!   未知过滤枚举 400、无效游标 400；
//! - 幂等读（重复读零副作用）；
//! - 租户级信封无 Product 锚、卡片 Product 归属派生（无关联 null）。

use axum::body::{to_bytes, Body};
use axum::http::{Request, StatusCode};
use chrono::{DateTime, Duration, Utc};
use digua_common_jwt::{sign_token, JWKSCache};
use pm_api::auth::AuthConfig;
use pm_api::routes::router_with_auth_config;
use serde_json::{json, Value};
use sqlx::PgPool;
use std::sync::Arc;
use std::time::Duration as StdDuration;
use tower::ServiceExt;
use uuid::Uuid;

const PUBLIC_PEM: &str = include_str!("keys/public.pem");
const PRIVATE_PEM: &str = include_str!("keys/private.pem");

fn sign(claims: Value) -> String {
    sign_token(PRIVATE_PEM, &claims, StdDuration::from_secs(300)).expect("test token must sign")
}

fn interactive_token(sub: &str) -> String {
    sign(json!({
        "sub": sub, "tid": 1, "username": sub,
        "roles": [], "permissions": [], "aud": "coder-micro-services",
    }))
}

fn api_key_token(sub: &str) -> String {
    sign(json!({
        "sub": sub, "tid": 1, "username": sub,
        "roles": [], "permissions": [], "client_id": "key-abc",
    }))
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

fn call(token: &str, uri: &str) -> Request<Body> {
    Request::builder()
        .uri(uri)
        .header("authorization", format!("Bearer {token}"))
        .body(Body::empty())
        .unwrap()
}

async fn json_of(response: axum::response::Response) -> (StatusCode, Value) {
    let status = response.status();
    let bytes = to_bytes(response.into_body(), usize::MAX).await.unwrap();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

async fn get_json(app: &axum::Router, token: &str, uri: &str) -> (StatusCode, Value) {
    json_of(app.clone().oneshot(call(token, uri)).await.unwrap()).await
}

// ─────────────────────────────────────────────────────────────── 夹具种子

/// 微秒精度当前时刻（种子与断言同源，避开 timestamptz 微秒截断差）。
fn now_us() -> DateTime<Utc> {
    chrono::DateTime::<Utc>::from_timestamp_micros(Utc::now().timestamp_micros()).unwrap()
}

/// tid=1 镜像租户 + fixture 锚 Team。
async fn tenant_and_team(pool: &PgPool) -> (Uuid, Uuid) {
    let tenant: Uuid = sqlx::query_scalar(
        "INSERT INTO core.tenant (provider, external_key, display_name) \
         VALUES ('lmms', '1', 'lmms:1') \
         ON CONFLICT (provider, external_key) DO UPDATE SET display_name = core.tenant.display_name \
         RETURNING id",
    )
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

/// JWT caller：先请求一次触发 provision，再激活并返回 principal id。
async fn caller(app: &axum::Router, pool: &PgPool, tenant: Uuid, sub: &str) -> Uuid {
    let _ = get_json(app, &interactive_token(sub), "/v1/pm/human-attention").await;
    sqlx::query(
        "UPDATE core.principal SET is_active = true \
         WHERE id = (SELECT principal_id FROM core.principal_identity \
                      WHERE tenant_id = $1 AND subject = $2)",
    )
    .bind(tenant)
    .bind(sub)
    .execute(pool)
    .await
    .unwrap();
    sqlx::query_scalar(
        "SELECT principal_id FROM core.principal_identity \
          WHERE tenant_id = $1 AND subject = $2",
    )
    .bind(tenant)
    .bind(sub)
    .fetch_one(pool)
    .await
    .unwrap()
}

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

async fn product(pool: &PgPool, tenant: Uuid, team: Uuid, name: &str) -> Uuid {
    let key = format!(
        "P-{}",
        Uuid::new_v4().simple().to_string()[..8].to_uppercase()
    );
    sqlx::query_scalar(
        "INSERT INTO core.product (tenant_id, team_id, name, key) \
         VALUES ($1, $2, $3, $4) RETURNING id",
    )
    .bind(tenant)
    .bind(team)
    .bind(name)
    .bind(key)
    .fetch_one(pool)
    .await
    .unwrap()
}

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

async fn interaction(
    pool: &PgPool,
    tenant: Uuid,
    project: Uuid,
    reason: &str,
    deadline: DateTime<Utc>,
) -> Uuid {
    let task_id = task(pool, tenant, project, "交互任务").await;
    let run_id = run(pool, tenant, project, task_id).await;
    sqlx::query_scalar(
        "INSERT INTO delivery.task_interaction \
         (tenant_id, project_id, task_id, run_id, event_id, reason, title, question, \
          options, required_response, status, chain_open, deadline_at, created_at) \
         VALUES ($1, $2, $3, $4, $5, $6, '需要确认', '请确认方案', \
                 '[{\"label\":\"同意\"}]'::jsonb, true, 'pending', true, $7, $7) \
         RETURNING id",
    )
    .bind(tenant)
    .bind(project)
    .bind(task_id)
    .bind(run_id)
    .bind(format!("evt-{reason}-{}", Uuid::new_v4()))
    .bind(reason)
    .bind(deadline)
    .fetch_one(pool)
    .await
    .unwrap()
}

async fn waiting(pool: &PgPool, tenant: Uuid, project: Uuid) -> Uuid {
    let task_id = task(pool, tenant, project, "等待任务").await;
    sqlx::query_scalar(
        "INSERT INTO delivery.task_waiting \
         (project_id, task_id, reason, questions, since, tenant_id) \
         VALUES ($1, $2, 'no_executor_available', '[]'::jsonb, $3, $4) RETURNING id",
    )
    .bind(project)
    .bind(task_id)
    .bind(now_us())
    .bind(tenant)
    .fetch_one(pool)
    .await
    .unwrap()
}

async fn review_approval(pool: &PgPool, tenant: Uuid, project: Uuid) -> Uuid {
    let task_id = task(pool, tenant, project, "审批任务").await;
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

async fn design_approval(pool: &PgPool, tenant: Uuid, project: Uuid, requester: Uuid) -> Uuid {
    sqlx::query_scalar(
        "INSERT INTO design.design_approval \
         (tenant_id, project_id, kind, design_id, target_id, target_hash, status, requested_by) \
         VALUES ($1, $2, 'design_revision', $3, $3, 'hash', 'pending', $4) RETURNING id",
    )
    .bind(tenant)
    .bind(project)
    .bind(Uuid::new_v4())
    .bind(requester)
    .fetch_one(pool)
    .await
    .unwrap()
}

// ─────────────────────────────────────────────────────────────── 契约测试

#[sqlx::test(migrations = "../../migrations")]
async fn product_level_aggregates_three_sources_with_envelope(pool: PgPool) {
    let app = authed_app(pool.clone());
    let (tenant, team) = tenant_and_team(&pool).await;
    let lead = caller(&app, &pool, tenant, "usr-lead").await;
    join_team(&pool, tenant, team, lead, "owner").await;
    let proj = project(&pool, tenant, team, "agg").await;
    let prod = product(&pool, tenant, team, "Apollo").await;
    link(&pool, tenant, prod, proj).await;

    let now = now_us();
    interaction(
        &pool,
        tenant,
        proj,
        "needs_decision",
        now + Duration::hours(2),
    )
    .await;
    waiting(&pool, tenant, proj).await;
    review_approval(&pool, tenant, proj).await;
    design_approval(&pool, tenant, proj, lead).await;

    let (status, body) = get_json(
        &app,
        &interactive_token("usr-lead"),
        &format!("/v1/pm/products/{prod}/human-attention"),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    // 信封（§3.3）：Product 锚 + 计数 + 覆盖披露。
    assert_eq!(body["product_id"], prod.to_string());
    assert_eq!(body["total"], 4);
    assert_eq!(body["project_count"], 1);
    assert_eq!(body["truncated"], false);
    assert!(body["next_cursor"].is_null());
    assert!(body["generated_at"].is_string());

    let items = body["items"].as_array().unwrap();
    assert_eq!(items.len(), 4);
    let types: Vec<&str> = items
        .iter()
        .map(|i| i["item_type"].as_str().unwrap())
        .collect();
    assert!(types.contains(&"interaction_required"));
    assert!(types.contains(&"waiting"));
    assert_eq!(types.iter().filter(|t| **t == "approval").count(), 2);

    let by_type = |t: &str| {
        items
            .iter()
            .find(|i| i["item_type"] == t)
            .expect("item exists")
    };
    // interaction 卡片分型扩展。
    let interaction = by_type("interaction_required");
    assert_eq!(interaction["source_table"], "delivery.task_interaction");
    assert_eq!(interaction["reason_class"], "needs_decision");
    assert!(interaction["run_id"].is_string());
    assert!(
        interaction["deadline_at"].is_string(),
        "interaction deadline 必有"
    );
    assert_eq!(interaction["interaction"]["question"], "请确认方案");
    assert_eq!(interaction["interaction"]["required_response"], true);
    // waiting 卡片：deadline 可空、status=active。
    let waiting = by_type("waiting");
    assert_eq!(waiting["source_table"], "delivery.task_waiting");
    assert_eq!(waiting["status"], "active");
    assert!(waiting["deadline_at"].is_null());
    assert_eq!(waiting["waiting"]["backed_by_interaction_id"], Value::Null);
    // design approval：task_id 恒 null（GAP-5）+ target。
    let design = items
        .iter()
        .find(|i| i["source_table"] == "design.design_approval")
        .unwrap();
    assert!(design["task_id"].is_null());
    assert!(design["deadline_at"].is_null());
    assert_eq!(design["approval"]["source"], "design");
    assert!(design["approval"]["target"]["target_id"].is_string());
    // Product 级卡片无归属字段（§3.3 信封锚已表达）。
    assert!(interaction.get("product_id").is_none());
    assert!(interaction.get("product_name").is_none());
}

#[sqlx::test(migrations = "../../migrations")]
async fn cross_project_isolation_between_products(pool: PgPool) {
    let app = authed_app(pool.clone());
    let (tenant, team) = tenant_and_team(&pool).await;
    let lead = caller(&app, &pool, tenant, "usr-lead").await;
    join_team(&pool, tenant, team, lead, "owner").await;
    let proj_a = project(&pool, tenant, team, "alpha").await;
    let proj_b = project(&pool, tenant, team, "beta").await;
    let prod_a = product(&pool, tenant, team, "Alpha").await;
    let prod_b = product(&pool, tenant, team, "Beta").await;
    link(&pool, tenant, prod_a, proj_a).await;
    link(&pool, tenant, prod_b, proj_b).await;
    let now = now_us();
    interaction(&pool, tenant, proj_a, "needs_info", now).await;
    interaction(&pool, tenant, proj_b, "needs_decision", now).await;

    let (_, body_a) = get_json(
        &app,
        &interactive_token("usr-lead"),
        &format!("/v1/pm/products/{prod_a}/human-attention"),
    )
    .await;
    assert_eq!(body_a["total"], 1);
    assert_eq!(body_a["items"][0]["project_id"], proj_a.to_string());

    let (_, body_b) = get_json(
        &app,
        &interactive_token("usr-lead"),
        &format!("/v1/pm/products/{prod_b}/human-attention"),
    )
    .await;
    assert_eq!(body_b["total"], 1);
    assert_eq!(body_b["items"][0]["project_id"], proj_b.to_string());
}

#[sqlx::test(migrations = "../../migrations")]
async fn unlinked_project_excluded_from_product_but_in_tenant_scope(pool: PgPool) {
    let app = authed_app(pool.clone());
    let (tenant, team) = tenant_and_team(&pool).await;
    let lead = caller(&app, &pool, tenant, "usr-lead").await;
    join_team(&pool, tenant, team, lead, "owner").await;
    let linked = project(&pool, tenant, team, "linked").await;
    let unlinked = project(&pool, tenant, team, "unlinked").await;
    let prod = product(&pool, tenant, team, "Apollo").await;
    link(&pool, tenant, prod, linked).await;
    let now = now_us();
    interaction(&pool, tenant, linked, "needs_info", now).await;
    interaction(&pool, tenant, unlinked, "needs_info", now).await;

    // Product 级：Links 边界排除未关联（IV-ACCESS-001 规则 5）。
    let (_, body_p) = get_json(
        &app,
        &interactive_token("usr-lead"),
        &format!("/v1/pm/products/{prod}/human-attention"),
    )
    .await;
    assert_eq!(body_p["total"], 1);
    assert_eq!(body_p["items"][0]["project_id"], linked.to_string());

    // 租户级：Visible 全集——未关联 Project 卡片入队，归属字段 null。
    let (_, body_t) = get_json(
        &app,
        &interactive_token("usr-lead"),
        "/v1/pm/human-attention",
    )
    .await;
    assert_eq!(body_t["total"], 2);
    assert_eq!(body_t["project_count"], 2);
    assert!(
        body_t.get("product_id").is_none(),
        "租户级无顶层 Product 锚"
    );
    let items = body_t["items"].as_array().unwrap();
    let linked_card = items
        .iter()
        .find(|i| i["project_id"] == linked.to_string())
        .unwrap();
    assert_eq!(linked_card["product_id"], prod.to_string());
    assert_eq!(linked_card["product_name"], "Apollo");
    let unlinked_card = items
        .iter()
        .find(|i| i["project_id"] == unlinked.to_string())
        .unwrap();
    assert!(unlinked_card["product_id"].is_null());
    assert!(unlinked_card["product_name"].is_null());
}

#[sqlx::test(migrations = "../../migrations")]
async fn invisible_caller_gets_empty_tenant_queue(pool: PgPool) {
    let app = authed_app(pool.clone());
    let (tenant, team) = tenant_and_team(&pool).await;
    let lead = caller(&app, &pool, tenant, "usr-lead").await;
    join_team(&pool, tenant, team, lead, "owner").await;
    let proj = project(&pool, tenant, team, "owned").await;
    let prod = product(&pool, tenant, team, "Apollo").await;
    link(&pool, tenant, prod, proj).await;
    let now = now_us();
    interaction(&pool, tenant, proj, "needs_info", now).await;

    // eve：无任何 membership（TrustedHuman 通道可用，但 Visible 集为空）。
    // eve：激活（provision + activate）但不加任何 membership。
    caller(&app, &pool, tenant, "eve").await;
    let (status, body) = get_json(&app, &interactive_token("eve"), "/v1/pm/human-attention").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["total"], 0);
    assert_eq!(body["items"].as_array().unwrap().len(), 0);
    assert_eq!(body["project_count"], 0);
    // Product 级：无锚资格 → 404（不泄露存在性）。
    let (status, _) = get_json(
        &app,
        &interactive_token("eve"),
        &format!("/v1/pm/products/{prod}/human-attention"),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[sqlx::test(migrations = "../../migrations")]
async fn product_only_member_reads_aggregation_without_team_membership(pool: PgPool) {
    let app = authed_app(pool.clone());
    let (tenant, team) = tenant_and_team(&pool).await;
    let lead = caller(&app, &pool, tenant, "usr-lead").await;
    join_team(&pool, tenant, team, lead, "owner").await;
    let alice = caller(&app, &pool, tenant, "alice").await;
    // alice：仅 Product 成员（无 Team 行）。
    let proj = project(&pool, tenant, team, "linked").await;
    let other = project(&pool, tenant, team, "other").await;
    let prod = product(&pool, tenant, team, "Apollo").await;
    sqlx::query(
        "INSERT INTO core.product_member (product_id, principal_id, tenant_id, role) \
         VALUES ($1, $2, $3, 'member')",
    )
    .bind(prod)
    .bind(alice)
    .bind(tenant)
    .execute(&pool)
    .await
    .unwrap();
    link(&pool, tenant, prod, proj).await;
    let now = now_us();
    interaction(&pool, tenant, proj, "needs_info", now).await;
    interaction(&pool, tenant, other, "needs_info", now).await;

    // GAP-2 / IV-ACCESS-001：Product 锚含 membership；数据集 = Links(P)（alice
    // 经谓词新支可见关联 Project；未关联 other 对 alice 不可见也不在 Links 内）。
    let (status, body) = get_json(
        &app,
        &interactive_token("alice"),
        &format!("/v1/pm/products/{prod}/human-attention"),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["total"], 1);
    assert_eq!(body["items"][0]["project_id"], proj.to_string());

    // 租户级（alice）：谓词新支让关联 Project 卡片入队；other 不可见。
    let (_, body_t) = get_json(&app, &interactive_token("alice"), "/v1/pm/human-attention").await;
    assert_eq!(body_t["total"], 1);
    assert_eq!(body_t["items"][0]["project_id"], proj.to_string());
}

#[sqlx::test(migrations = "../../migrations")]
async fn keyset_pagination_roundtrip_with_null_deadline_tail(pool: PgPool) {
    let app = authed_app(pool.clone());
    let (tenant, team) = tenant_and_team(&pool).await;
    let lead = caller(&app, &pool, tenant, "usr-lead").await;
    join_team(&pool, tenant, team, lead, "owner").await;
    let proj = project(&pool, tenant, team, "paged").await;
    let prod = product(&pool, tenant, team, "Apollo").await;
    link(&pool, tenant, prod, proj).await;
    let now = now_us();
    interaction(&pool, tenant, proj, "needs_info", now + Duration::hours(3)).await;
    interaction(
        &pool,
        tenant,
        proj,
        "needs_decision",
        now + Duration::hours(1),
    )
    .await;
    interaction(
        &pool,
        tenant,
        proj,
        "needs_approval",
        now + Duration::hours(2),
    )
    .await;
    waiting(&pool, tenant, proj).await; // deadline NULL（NULLS LAST 段）
    review_approval(&pool, tenant, proj).await; // deadline 恒 null

    let base = format!("/v1/pm/products/{prod}/human-attention");
    // 第 1 页。
    let (status, p1) = get_json(
        &app,
        &interactive_token("usr-lead"),
        &format!("{base}?limit=2"),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(p1["total"], 5, "total 每页独立、不随 limit 缩");
    assert_eq!(p1["items"].as_array().unwrap().len(), 2);
    assert_eq!(p1["truncated"], true);
    assert_eq!(
        p1["items"][0]["deadline_at"],
        (now + Duration::hours(1)).to_rfc3339_opts(chrono::SecondsFormat::AutoSi, true)
    );
    let cursor1 = p1["next_cursor"].as_str().unwrap().to_string();
    assert!(!cursor1.is_empty());

    // 第 2 页（游标续页）。
    let (_, p2) = get_json(
        &app,
        &interactive_token("usr-lead"),
        &format!("{base}?limit=2&cursor={cursor1}"),
    )
    .await;
    let items2 = p2["items"].as_array().unwrap();
    assert_eq!(items2.len(), 2);
    assert_eq!(
        items2[0]["deadline_at"],
        (now + Duration::hours(3)).to_rfc3339_opts(chrono::SecondsFormat::AutoSi, true)
    );
    assert!(
        items2[1]["deadline_at"].is_null(),
        "deadline ASC NULLS LAST：NULL 段紧随非空段之后"
    );
    let cursor2 = p2["next_cursor"].as_str().unwrap().to_string();

    // 第 3 页：NULL 段剩余行（approval）——游标 NULL 编码续页定位唯一。
    let (_, p3) = get_json(
        &app,
        &interactive_token("usr-lead"),
        &format!("{base}?limit=2&cursor={cursor2}"),
    )
    .await;
    let items3 = p3["items"].as_array().unwrap();
    assert_eq!(items3.len(), 1);
    assert!(items3[0]["deadline_at"].is_null());
    assert!(p3["next_cursor"].is_null(), "取尽即无游标");
    assert_eq!(p3["total"], 5, "total 每页独立计算");
    assert_eq!(
        p3["truncated"], true,
        "total(5) > 本页行数(1)（§3.3 契约定义）"
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn filters_and_invalid_enums(pool: PgPool) {
    let app = authed_app(pool.clone());
    let (tenant, team) = tenant_and_team(&pool).await;
    let lead = caller(&app, &pool, tenant, "usr-lead").await;
    join_team(&pool, tenant, team, lead, "owner").await;
    let proj = project(&pool, tenant, team, "filter").await;
    let prod = product(&pool, tenant, team, "Apollo").await;
    link(&pool, tenant, prod, proj).await;
    let now = now_us();
    interaction(&pool, tenant, proj, "needs_info", now).await;
    review_approval(&pool, tenant, proj).await;
    let base = format!("/v1/pm/products/{prod}/human-attention");

    let (_, body) = get_json(
        &app,
        &interactive_token("usr-lead"),
        &format!("{base}?item_type=approval"),
    )
    .await;
    assert_eq!(body["total"], 1);
    assert_eq!(body["items"][0]["item_type"], "approval");

    let (_, body2) = get_json(
        &app,
        &interactive_token("usr-lead"),
        &format!("{base}?reason_class=needs_info,no_executor_available"),
    )
    .await;
    assert_eq!(body2["total"], 1);
    assert_eq!(body2["items"][0]["reason_class"], "needs_info");

    // 未知枚举 → 400（fail-closed）。
    let (status, _) = get_json(
        &app,
        &interactive_token("usr-lead"),
        &format!("{base}?item_type=everything"),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let (status, _) = get_json(
        &app,
        &interactive_token("usr-lead"),
        &format!("{base}?reason_class=urgent"),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    // project_id 在数据集内。
    let (_, body3) = get_json(
        &app,
        &interactive_token("usr-lead"),
        &format!("{base}?project_id={proj}"),
    )
    .await;
    assert_eq!(body3["total"], 2);
    assert_eq!(body3["project_count"], 1);
}

#[sqlx::test(migrations = "../../migrations")]
async fn channel_tenant_and_scope_gates(pool: PgPool) {
    let app = authed_app(pool.clone());
    let (tenant, team) = tenant_and_team(&pool).await;
    let lead = caller(&app, &pool, tenant, "usr-lead").await;
    join_team(&pool, tenant, team, lead, "owner").await;
    let proj = project(&pool, tenant, team, "gate").await;
    let prod = product(&pool, tenant, team, "Apollo").await;
    link(&pool, tenant, prod, proj).await;
    let now = now_us();
    interaction(&pool, tenant, proj, "needs_info", now).await;
    let base = format!("/v1/pm/products/{prod}/human-attention");

    // 机器通道（api_key）→ 404（不泄露存在性）。
    let (status, _) = get_json(&app, &api_key_token("usr-lead"), &base).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, _) = get_json(&app, &api_key_token("usr-lead"), "/v1/pm/human-attention").await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    // 跨租户/不存在 Product → 404。
    let (status, _) = get_json(
        &app,
        &interactive_token("usr-lead"),
        &format!("/v1/pm/products/{}/human-attention", Uuid::new_v4()),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    // project_id 过滤器越界（不可见即不存在）→ 404。
    let other_proj = project(&pool, tenant, team, "elsewhere").await;
    let (status, _) = get_json(
        &app,
        &interactive_token("usr-lead"),
        &format!("{base}?project_id={other_proj}"),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    // 无效游标 → 400。
    let (status, _) = get_json(
        &app,
        &interactive_token("usr-lead"),
        &format!("{base}?cursor=%%%"),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
}

#[sqlx::test(migrations = "../../migrations")]
async fn repeated_reads_are_side_effect_free(pool: PgPool) {
    let app = authed_app(pool.clone());
    let (tenant, team) = tenant_and_team(&pool).await;
    let lead = caller(&app, &pool, tenant, "usr-lead").await;
    join_team(&pool, tenant, team, lead, "owner").await;
    let proj = project(&pool, tenant, team, "idem").await;
    let prod = product(&pool, tenant, team, "Apollo").await;
    link(&pool, tenant, prod, proj).await;
    let now = now_us();
    interaction(&pool, tenant, proj, "needs_info", now).await;
    let base = format!("/v1/pm/products/{prod}/human-attention");

    let (_, a) = get_json(&app, &interactive_token("usr-lead"), &base).await;
    let (_, b) = get_json(&app, &interactive_token("usr-lead"), &base).await;
    // 幂等读：items/total 相同（generated_at 是服务端时刻，允许不同）。
    assert_eq!(a["items"], b["items"]);
    assert_eq!(a["total"], b["total"]);
    // 源表零副作用：interaction 仍 pending。
    let status: String = sqlx::query_scalar("SELECT status FROM delivery.task_interaction LIMIT 1")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(status, "pending");
}
