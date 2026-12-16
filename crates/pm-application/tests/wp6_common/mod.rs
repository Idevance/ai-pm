//! WP-6 动态 PostgreSQL 验收验证共用夹具（CON-13/14/15、PUB-12/13）。
//!
//! 依据（dev-ai-om，Owner-approved 2026-12-16）：
//! - PROJC-IMPLEMENTS-CROSS-DOMAIN-ACCEPTANCE-TEST-DESIGN-WP6-V1 §9/§10；
//! - PROJC-IMPLEMENTS-PUBLICATION-WITHDRAWAL-TRANSACTION-CONTRACT-WP5-V1 §3/§4。
//!
//! 源基线 = ai-pm@f040e94126f29132b48e8d1fde293a328c12ec42（本分支唯一改动面 =
//! 测试代码；生产实现未改——预期 FAIL 的用例即生产差距的动态证据，按 WP-6 §4
//! 「暴露生产缺陷」路径保留失败用例与日志）。
//!
//! 确定性纪律：不做 sleep 时序假设；屏障 = 有界轮询 `pg_stat_activity` 等待态
//! （观察门控，非证明手段）；全部墙钟读数统一取 PostgreSQL `clock_timestamp()`
//! （单一时钟域，避免跨机钟差）；排序断言只依赖时间戳/状态事实。
#![allow(dead_code)]

use std::time::Duration;

use sqlx::{PgConnection, PgPool};
use uuid::Uuid;

use pm_application::actor::AuditActor;
use pm_application::authz::CallerScope;
use pm_application::projc::{
    approve_proposal, create_proposal, create_relationship_draft, submit_proposal,
    upsert_object_draft, CreateProposalInput, ProjcEndpoint, ProposalMemberPin,
    RelationshipDraftInput, UpsertObjectDraft,
};

/// 独立测试主体（每个 `#[sqlx::test]` 独占一个新建库，常量 ID 安全）。
pub const LEAD: Uuid = Uuid::from_u128(0x7777_0000_0000_0000_0000_0000_0000_0001);

/// 证据日志前缀（CI/本地日志统一 grep 锚点）。
pub const EV: &str = "WP6-EVIDENCE";

/// 有界轮询参数：等待态观察门（30s 上限；超时=测试失败并输出诊断，非时序断言）。
pub const WAIT_DEADLINE: Duration = Duration::from_secs(30);
pub const WAIT_POLL: Duration = Duration::from_millis(25);

pub struct Env {
    pub tenant_id: Uuid,
    pub project_id: Uuid,
    pub lead: AuditActor,
}

/// 种子：租户 + 项目（fixture team）+ LEAD（project owner + team owner 人类）。
/// 模式真源 = projc_formal_chain::seed_project_with_lead。
pub async fn seed_env(pool: &PgPool, tag: &str) -> Env {
    sqlx::query(
        "INSERT INTO core.principal (id, kind, display_name, is_active) \
         VALUES ($1, 'human', 'wp6-lead', true) ON CONFLICT (id) DO NOTHING",
    )
    .bind(LEAD)
    .execute(pool)
    .await
    .unwrap();
    let tenant_id: Uuid = sqlx::query_scalar(
        "INSERT INTO core.tenant (provider, external_key, display_name) \
         VALUES ('system', $1, $1) RETURNING id",
    )
    .bind(format!("wp6-{tag}-{}", Uuid::new_v4().simple()))
    .fetch_one(pool)
    .await
    .unwrap();
    let customer_id: Uuid = sqlx::query_scalar(
        "INSERT INTO core.customer (name, tenant_id) VALUES ($1, $2) RETURNING id",
    )
    .bind(format!("wp6-c-{tag}"))
    .bind(tenant_id)
    .fetch_one(pool)
    .await
    .unwrap();
    let project_id: Uuid = sqlx::query_scalar(
        "INSERT INTO core.project (customer_id, code, name, tenant_id, team_id) \
         VALUES ($1, $2, $2, $3, core.fixture_team_id($3)) RETURNING id",
    )
    .bind(customer_id)
    .bind(format!("wp6-{tag}"))
    .bind(tenant_id)
    .fetch_one(pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO core.project_member (tenant_id, project_id, principal_id, role) \
         VALUES ($1, $2, $3, 'owner')",
    )
    .bind(tenant_id)
    .bind(project_id)
    .bind(LEAD)
    .execute(pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO core.team_member (team_id, principal_id, tenant_id, role) \
         VALUES (core.fixture_team_id($1), $2, $1, 'owner') ON CONFLICT DO NOTHING",
    )
    .bind(tenant_id)
    .bind(LEAD)
    .execute(pool)
    .await
    .unwrap();
    Env {
        tenant_id,
        project_id,
        lead: AuditActor::principal(LEAD),
    }
}

/// 种子 Product（status='normal'，归属项目同款 fixture team）+ LEAD 为 Product
/// Owner（lifecycle 管理门）。模式真源 = task_traceability::seed_task_product CTE。
pub async fn seed_normal_product(pool: &PgPool, env: &Env, name: &str) -> Uuid {
    let product_id: Uuid = sqlx::query_scalar(
        "INSERT INTO core.product (team_id, tenant_id, key, name, status) \
         SELECT core.fixture_team_id($1), $1, 'P-' || upper(substring(gen_random_uuid()::text from 1 for 8)), $2, 'normal' \
         RETURNING id",
    )
    .bind(env.tenant_id)
    .bind(name)
    .fetch_one(pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO core.product_member (product_id, principal_id, tenant_id, role, granted_by) \
         VALUES ($1, $2, $3, 'owner', $2)",
    )
    .bind(product_id)
    .bind(LEAD)
    .bind(env.tenant_id)
    .execute(pool)
    .await
    .unwrap();
    product_id
}

/// 建立 active Product–Project Link（生产路径 create_product_link；TrustedHuman）。
pub async fn seed_active_link(pool: &PgPool, env: &Env, product_id: Uuid) -> Uuid {
    pm_application::product::create_product_link(
        pool,
        &env.lead,
        LEAD,
        product_id,
        env.project_id,
        CallerScope::TrustedHuman,
    )
    .await
    .expect("create_product_link fixture")
}

/// 种子 ProjC repository_module 对象草稿（implements 源端点）。
pub async fn seed_repository_module(pool: &PgPool, env: &Env, key: &str) -> (Uuid, Uuid) {
    let obj = upsert_object_draft(
        pool,
        env.project_id,
        &env.lead,
        UpsertObjectDraft {
            object_type: "repository_module".into(),
            object_key: Some(key.into()),
            display_name: key.into(),
            content_markdown: format!("# {key}"),
            change_summary: Some("wp6 fixture".into()),
            source_context: None,
            analysis_mode: None,
        },
    )
    .await
    .expect("repository_module draft fixture");
    (obj.object_id, obj.revision_id)
}

/// 种子 implements 关系草稿（源 = ProjC repository_module；目标 = `pc.feature_module`
/// 跨域 ext 四元组 + 精确 revision 钉扎；0026 种子字典允许的组合）。
pub async fn seed_implements_draft(
    pool: &PgPool,
    env: &Env,
    src_object_id: Uuid,
    src_revision_id: Uuid,
    pc_feature_key: &str,
) -> (Uuid, Uuid) {
    create_relationship_draft(
        pool,
        env.project_id,
        &env.lead,
        RelationshipDraftInput {
            relationship_type: "implements".into(),
            source: ProjcEndpoint::Object {
                object_id: src_object_id,
                revision_id: Some(src_revision_id),
            },
            target: ProjcEndpoint::External {
                domain: "pc".into(),
                target_type: "feature_module".into(),
                target_id: pc_feature_key.into(),
                revision_id: Some(format!("{pc_feature_key}-rev-1")),
            },
            properties: serde_json::json!({ "note": "wp6" }),
            change_summary: Some("wp6 implements fixture".into()),
        },
    )
    .await
    .expect("implements relationship draft fixture")
}

/// 全链 approved 提案夹具：draft → submit → approve（成员 = create_relationship）。
pub async fn approved_relationship_proposal(
    pool: &PgPool,
    env: &Env,
    relationship_id: Uuid,
    relationship_revision_id: Uuid,
    title: &str,
) -> Uuid {
    let receipt = create_proposal(
        pool,
        env.project_id,
        &env.lead,
        CreateProposalInput {
            title: title.into(),
            rationale: "wp6".into(),
            origin_kind: "manual_input".into(),
            source_id: None,
            governance_level: None,
            risk_level: None,
            confidence: None,
            members: vec![ProposalMemberPin {
                change_kind: "create_relationship".into(),
                object_id: None,
                object_revision_id: None,
                relationship_id: Some(relationship_id),
                relationship_revision_id: Some(relationship_revision_id),
            }],
        },
    )
    .await
    .expect("create proposal fixture");
    submit_proposal(pool, env.project_id, &env.lead, receipt.proposal_id, None)
        .await
        .expect("submit proposal fixture");
    // 提案自身基线（首个发布前=0；已有版本后=N）——审批锚点须一致。
    let baseline: i64 =
        sqlx::query_scalar("SELECT expected_version_no FROM projc.proposal WHERE id = $1")
            .bind(receipt.proposal_id)
            .fetch_one(pool)
            .await
            .unwrap();
    approve_proposal(
        pool,
        env.project_id,
        &env.lead,
        receipt.proposal_id,
        pm_application::projc::DecisionInput {
            reason: Some("wp6".into()),
            expected_version_no: baseline,
        },
    )
    .await
    .expect("approve proposal fixture");
    receipt.proposal_id
}

/// 端到端 implements 发布夹具：对象 + 关系 + approved 提案 + publish。
/// 返回 (proposal_id, version_id, version_no, relationship_id, relationship_revision_id)。
pub async fn publish_one_implements(
    pool: &PgPool,
    env: &Env,
    pc_feature_key: &str,
) -> (Uuid, Uuid, i64, Uuid, Uuid) {
    let (obj_id, obj_rev) = seed_repository_module(pool, env, pc_feature_key).await;
    let (rel_id, rr_id) = seed_implements_draft(pool, env, obj_id, obj_rev, pc_feature_key).await;
    let proposal_id =
        approved_relationship_proposal(pool, env, rel_id, rr_id, "wp6 implements publish").await;
    let receipt = pm_application::projc::publish_version(
        pool,
        env.project_id,
        &env.lead,
        pm_application::projc::PublishVersionInput { proposal_id },
    )
    .await
    .expect("publish fixture");
    (
        proposal_id,
        receipt.version_id,
        receipt.version_no,
        rel_id,
        rr_id,
    )
}

// ── 确定性屏障与读数 ────────────────────────────────────────────────────────

/// PostgreSQL 墙钟（单一时钟域读数）。
pub async fn pg_clock(pool: &PgPool) -> chrono::DateTime<chrono::Utc> {
    let (t,): (chrono::DateTime<chrono::Utc>,) = sqlx::query_as("SELECT clock_timestamp()")
        .fetch_one(pool)
        .await
        .unwrap();
    t
}

/// 连接后端 PID（pg_stat_activity/pg_locks 关联键）。
pub async fn backend_pid(conn: &mut PgConnection) -> i32 {
    let pid: i32 = sqlx::query_scalar("SELECT pg_backend_pid()")
        .fetch_one(conn)
        .await
        .unwrap();
    pid
}

/// 屏障：等待「除 exclude_pid 外，本库存在处于 Lock 等待态的活跃会话」。
/// 观察门控——证明被测事务已抵达锁等待点（WP-6 PUB-12 步骤 3 / CON 用例）；
/// 有界轮询，超时=失败并输出 pg_stat_activity 诊断。
pub async fn wait_for_lock_waiter(pool: &PgPool, exclude_pid: i32, label: &str) -> i32 {
    let deadline = tokio::time::Instant::now() + WAIT_DEADLINE;
    loop {
        let row: Option<(i32, String, String)> = sqlx::query_as(
            "SELECT pid, wait_event_type, coalesce(wait_event, '') \
               FROM pg_stat_activity \
              WHERE datname = current_database() \
                AND pid <> pg_backend_pid() AND pid <> $1 \
                AND state = 'active' AND wait_event_type = 'Lock' \
              LIMIT 1",
        )
        .bind(exclude_pid)
        .fetch_optional(pool)
        .await
        .unwrap();
        if let Some((pid, wet, we)) = row {
            eprintln!("{EV} [{label}] barrier reached: waiter pid={pid} wait_event_type={wet} wait_event={we}");
            return pid;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "{EV} [{label}] timed out waiting for a Lock-waiting session; \
             the transaction under test never reached its lock wait point"
        );
        tokio::time::sleep(WAIT_POLL).await;
    }
}

/// 诊断快照：本库当前锁等待关系（pg_locks/pg_stat_activity 联查，证据留存用）。
pub async fn dump_lock_waiters(pool: &PgPool, label: &str) {
    let rows: Vec<(i32, String, String, Option<String>, bool)> = sqlx::query_as(
        "SELECT a.pid, a.wait_event_type, coalesce(a.wait_event, ''), \
                coalesce(l.locktype, ''), coalesce(l.granted, true) \
           FROM pg_stat_activity a \
           LEFT JOIN pg_locks l ON l.pid = a.pid \
          WHERE a.datname = current_database() AND a.pid <> pg_backend_pid() \
                AND a.state = 'active' \
          ORDER BY a.pid",
    )
    .fetch_all(pool)
    .await
    .unwrap();
    for (pid, wet, we, lt, granted) in rows {
        eprintln!("{EV} [{label}] pg_stat_activity pid={pid} wait_event_type={wet} wait_event={we} locktype={lt:?} granted={granted}");
    }
}

/// 当前库已发布版本计（PUB-13 幂等重放断言基元）。
pub async fn version_count(pool: &PgPool, project_id: Uuid) -> i64 {
    sqlx::query_scalar("SELECT count(*) FROM projc.cognition_version WHERE project_id = $1")
        .bind(project_id)
        .fetch_one(pool)
        .await
        .unwrap()
}

/// 发布审计事件计（action='projc_version.publish'）。
pub async fn publish_audit_count(pool: &PgPool, project_id: Uuid) -> i64 {
    sqlx::query_scalar(
        "SELECT count(*) FROM governance.audit_log \
          WHERE project_id = $1 AND action = 'projc_version.publish'",
    )
    .bind(project_id)
    .fetch_one(pool)
    .await
    .unwrap()
}

/// 发布 outbox 事件计（projc.cognition.version_published）。
pub async fn publish_outbox_count(pool: &PgPool, project_id: Uuid) -> i64 {
    sqlx::query_scalar(
        "SELECT count(*) FROM integration.outbox_event \
          WHERE project_id = $1 AND event_type = 'projc.cognition.version_published'",
    )
    .bind(project_id)
    .fetch_one(pool)
    .await
    .unwrap()
}
