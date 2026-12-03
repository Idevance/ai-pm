//! PDO-03B — Planner Context Assembly（可信 scope 聚合 / provenance / 越界拒绝）。
//!
//! 验收映射（任务书 §7 读取与授权 + 用户任务 §8）：
//! 9/10. Planner 从 A 的可信上下文读到 sibling B 的 PC / 正式记录；每条 Evidence
//!       保留 B 为 source_project_id + Product Link provenance；
//! 13.   LLM/伪造 Project ID 不能扩大集合——校验层按可信 scope 裁决（越界拒绝）；
//! 14.   不同 Product 的普通内容不纳入；
//! 15.   `require_project_visible` 单 Project 路径不回归（service.rs 原 `query`
//!       仍按成员可见性拒绝非成员 sibling 读取）；
//! 18.   敏感信息安全：bundle 显式 `secret_gate_status=pending_pdo_03c`、
//!       Conversation 域显式不可用（PDO-03C），模块 SQL 无凭据引用（模块内测试）。

use std::sync::Arc;

use kb_pc_contracts::retrieval::{PlannerModel, PlannerModelError, RetrievalCaller};
use pm_application::bootstrap::{bootstrap_project, BootstrapRequest};
use pm_application::planner_context::assemble_planner_context;
use pm_application::planner_scope::resolve_planner_project_read_scope;
use pm_application::retrieval::service::RetrievalServiceLive;
use pm_domain::SYSTEM_TENANT;
use sqlx::PgPool;
use uuid::Uuid;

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

async fn seed_link(pool: &PgPool, product_id: Uuid, project_id: Uuid) {
    sqlx::query(
        "INSERT INTO core.product_project_link (product_id, project_id, tenant_id) \
         VALUES ($1, $2, (SELECT tenant_id FROM core.project WHERE id = $2))",
    )
    .bind(product_id)
    .bind(project_id)
    .execute(pool)
    .await
    .unwrap();
}

/// PC 认知对象（含正文修订）——retrieval_service.rs 同款种子。
async fn seed_pc_object(
    pool: &PgPool,
    project_id: Uuid,
    creator: Uuid,
    key: &str,
    name: &str,
    body: &str,
) -> Uuid {
    let document_id: Uuid = sqlx::query_scalar(
        "INSERT INTO pc.document (tenant_id, project_id, doc_key, canonical_path) \
         VALUES ($1, $2, $3, $4) RETURNING id",
    )
    .bind(SYSTEM_TENANT)
    .bind(project_id)
    .bind(format!("pc-{key}"))
    .bind(format!("pc/{key}.md"))
    .fetch_one(pool)
    .await
    .unwrap();
    let document_revision_id: Uuid = sqlx::query_scalar(
        "INSERT INTO pc.document_revision \
         (tenant_id, project_id, document_id, revision_no, content_hash, content, created_by) \
         VALUES ($1, $2, $3, 1, $4, $5, $6) RETURNING id",
    )
    .bind(SYSTEM_TENANT)
    .bind(project_id)
    .bind(document_id)
    .bind(format!("hash-{key}"))
    .bind(body)
    .bind(creator)
    .fetch_one(pool)
    .await
    .unwrap();
    let object_id: Uuid = sqlx::query_scalar(
        "INSERT INTO pc.cognition_object \
         (tenant_id, project_id, object_type, object_key, display_name, lifecycle_status, created_by) \
         VALUES ($1, $2, 'domain_object', $3, $4, 'active', $5) RETURNING id",
    )
    .bind(SYSTEM_TENANT)
    .bind(project_id)
    .bind(key)
    .bind(name)
    .bind(creator)
    .fetch_one(pool)
    .await
    .unwrap();
    let revision_id: Uuid = sqlx::query_scalar(
        "INSERT INTO pc.cognition_revision \
         (tenant_id, project_id, object_id, revision_no, created_by, document_id, \
          document_revision_id, content_hash) \
         VALUES ($1, $2, $3, 1, $4, $5, $6, $7) RETURNING id",
    )
    .bind(SYSTEM_TENANT)
    .bind(project_id)
    .bind(object_id)
    .bind(creator)
    .bind(document_id)
    .bind(document_revision_id)
    .bind(format!("hash-{key}"))
    .fetch_one(pool)
    .await
    .unwrap();
    sqlx::query("UPDATE pc.cognition_object SET current_revision_id = $2 WHERE id = $1")
        .bind(object_id)
        .bind(revision_id)
        .execute(pool)
        .await
        .unwrap();
    object_id
}

async fn seed_requirement(pool: &PgPool, project_id: Uuid, code: &str, title: &str) -> Uuid {
    sqlx::query_scalar(
        "INSERT INTO delivery.requirement (tenant_id, project_id, code, title, lifecycle_status) \
         VALUES ($1, $2, $3, $4, 'active') RETURNING id",
    )
    .bind(SYSTEM_TENANT)
    .bind(project_id)
    .bind(code)
    .bind(title)
    .fetch_one(pool)
    .await
    .unwrap()
}

// ─────────────────────────────────────────────────────────── 用例

/// 聚合主链：A、B 共享 P；B 有 PC 对象 + 需求 → 从 A 装配得到
/// sibling 证据（source_project_id=B + P provenance）与 B 的正式记录。
#[sqlx::test(migrations = "../../migrations")]
async fn assembles_sibling_pc_and_formal_records_with_provenance(pool: PgPool) {
    let (a, human) = project(&pool, "PC-A").await;
    let (b, _) = project(&pool, "PC-B").await;
    let p = seed_product(&pool, "Ctx1").await;
    seed_link(&pool, p, a).await;
    seed_link(&pool, p, b).await;

    seed_pc_object(
        &pool,
        b,
        human,
        "sibling-cognition",
        "Sibling Cognition",
        "共享技术认知正文。",
    )
    .await;
    seed_requirement(&pool, b, "REQ-SIB-1", "Sibling Requirement").await;
    seed_requirement(&pool, a, "REQ-ANC-1", "Anchor Requirement").await;

    let bundle =
        assemble_planner_context(&pool, SYSTEM_TENANT, a, human, "sibling cognition", None)
            .await
            .unwrap();

    // scope：A + B。
    assert_eq!(bundle.scope.project_ids().len(), 2);
    assert!(bundle.projects_queried.contains(&a) && bundle.projects_queried.contains(&b));

    // 检索证据：来自 B 的证据带 B 的 project_id + P provenance。
    let sibling_pc: Vec<_> = bundle
        .evidence
        .iter()
        .filter(|e| e.evidence.project_id == b)
        .collect();
    assert!(
        !sibling_pc.is_empty(),
        "sibling PC content must be retrievable from anchor context"
    );
    assert_eq!(sibling_pc[0].product_links.len(), 1);
    assert_eq!(sibling_pc[0].product_links[0].product_id, p);
    assert_eq!(sibling_pc[0].evidence.source_domain.as_str(), "PC");
    assert!(
        !sibling_pc[0].evidence.source_id.is_empty(),
        "object id preserved"
    );

    // 正式记录：B 的需求带 B 来源 + provenance；A 的记录也保留（anchor 自身）。
    let b_req = bundle
        .formal_records
        .iter()
        .find(|r| r.source_domain == "requirement" && r.source_project_id == b)
        .expect("sibling requirement in formal records");
    assert_eq!(b_req.code, "REQ-SIB-1");
    assert_eq!(b_req.product_links[0].product_id, p);
    assert!(
        bundle
            .formal_records
            .iter()
            .any(|r| r.source_project_id == a),
        "anchor's own formal records retained"
    );

    // 未接入域显式披露。
    let conv = bundle
        .unavailable_domains
        .iter()
        .find(|d| d.domain == "conversation")
        .unwrap();
    assert_eq!(conv.reason_code, "pdo_03c_pending");
    assert_eq!(bundle.secret_gate_status, "pending_pdo_03c");
    assert!(bundle
        .unavailable_domains
        .iter()
        .any(|d| d.domain == "projc" && d.reason_code.contains("pdo_03d")),);
}

/// 非传递 + 不同 Product 内容不纳入：E 只关联 Q（B 的另一个 Product）→
/// E 的内容绝不进入 A 的聚合（任务书 2/14）。
#[sqlx::test(migrations = "../../migrations")]
async fn out_of_scope_content_never_entered(pool: PgPool) {
    let (a, human) = project(&pool, "PD-A").await;
    let (b, _) = project(&pool, "PD-B").await;
    let (e, _) = project(&pool, "PD-E").await;
    let p = seed_product(&pool, "Ctx2").await;
    let q = seed_product(&pool, "OnlyQ").await;
    seed_link(&pool, p, a).await;
    seed_link(&pool, p, b).await;
    seed_link(&pool, q, b).await; // B 的第二个 Product（不扩张）
    seed_link(&pool, q, e).await; // E 只共享 Q

    seed_pc_object(&pool, e, human, "e-private", "E Private", "E 项目的内容").await;

    let bundle = assemble_planner_context(&pool, SYSTEM_TENANT, a, human, "E Private", None)
        .await
        .unwrap();

    assert!(
        !bundle.scope.contains(e),
        "E must not be in scope (no shared product with A)"
    );
    assert!(
        !bundle.projects_queried.contains(&e),
        "execution must not touch out-of-scope projects"
    );
    assert!(
        bundle.evidence.iter().all(|ev| ev.evidence.project_id != e),
        "no evidence may originate from out-of-scope project"
    );
    assert!(
        bundle
            .formal_records
            .iter()
            .all(|r| r.source_project_id != e),
        "no formal records from out-of-scope project"
    );
}

/// 伪造/LLM 注入 Project ID 不能扩大读取：scope 外 Project 的 caller 一律被
/// 校验拒绝（RetrievalPlan 无 project 字段，计划结构上无法表达跨项目意图；
/// 执行层再由 scope 成员资格兜底）。
#[sqlx::test(migrations = "../../migrations")]
async fn forged_project_ids_are_rejected_by_scope_validation(pool: PgPool) {
    let (a, human) = project(&pool, "PF-A").await;
    let (b, _) = project(&pool, "PF-B").await;
    let (stranger, _) = project(&pool, "PF-S").await;
    let p = seed_product(&pool, "Ctx3").await;
    seed_link(&pool, p, a).await;
    seed_link(&pool, p, b).await;

    let scope = resolve_planner_project_read_scope(&pool, SYSTEM_TENANT, a)
        .await
        .unwrap();
    let service = RetrievalServiceLive::new(pool.clone(), None::<Arc<dyn PlannerModel>>);

    // ① caller 上下文与 scope 不一致 → 整体拒绝。
    let mismatch = RetrievalCaller {
        principal_id: human,
        tenant_id: SYSTEM_TENANT,
        project_id: stranger,
        auth_mode: "interactive".into(),
    };
    let err = service
        .query_for_planner_scope("q", &mismatch, &scope)
        .await
        .unwrap_err();
    assert!(err.to_string().contains("does not match caller context"));

    // ② anchor caller + 正常计划 → 只查 scope 内项目。
    let anchor = RetrievalCaller {
        principal_id: human,
        tenant_id: SYSTEM_TENANT,
        project_id: a,
        auth_mode: "interactive".into(),
    };
    let out = service
        .query_for_planner_scope("anything", &anchor, &scope)
        .await
        .unwrap();
    assert_eq!(out.projects_queried, scope.project_ids());
    assert!(out.projects_skipped.is_empty());

    // ③ 单 Project 路径（REST 同款）不回归：非成员读 sibling 仍被拒绝——
    //    planner scope 只存在于内部读路径，公开 `query` 走成员可见性。
    let sibling_caller = RetrievalCaller {
        principal_id: human,
        tenant_id: SYSTEM_TENANT,
        project_id: b,
        auth_mode: "interactive".into(),
    };
    let public = service.query("anything", &sibling_caller).await;
    assert!(
        public.is_err(),
        "public single-project retrieval must still reject non-members (require_project_visible semantics)"
    );
}

/// 去重不丢来源：同 Project 同对象多通道命中合并为一条（via_channels 合并），
/// 不同 Project 的同 key 对象不互相吞并（project_id 各自保留）。
#[sqlx::test(migrations = "../../migrations")]
async fn dedup_keeps_source_projects(pool: PgPool) {
    let (a, human) = project(&pool, "PG-A").await;
    let (b, _) = project(&pool, "PG-B").await;
    let p = seed_product(&pool, "Ctx4").await;
    seed_link(&pool, p, a).await;
    seed_link(&pool, p, b).await;

    seed_pc_object(
        &pool,
        a,
        human,
        "shared-key",
        "Shared Object",
        "A 侧正文 shared-key",
    )
    .await;
    seed_pc_object(
        &pool,
        b,
        human,
        "shared-key",
        "Shared Object",
        "B 侧正文 shared-key",
    )
    .await;

    let bundle = assemble_planner_context(&pool, SYSTEM_TENANT, a, human, "shared-key", None)
        .await
        .unwrap();

    let by_project: Vec<Uuid> = bundle
        .evidence
        .iter()
        .filter(|ev| ev.evidence.source_domain.as_str() == "PC")
        .map(|ev| ev.evidence.project_id)
        .collect();
    assert!(
        by_project.contains(&a) && by_project.contains(&b),
        "same object key in different projects must stay distinct with their own project_id"
    );
}

/// deleted sibling 的内容不出现在聚合结果（scope 过滤在装配前生效）。
#[sqlx::test(migrations = "../../migrations")]
async fn deleted_sibling_content_excluded_from_bundle(pool: PgPool) {
    let (a, human) = project(&pool, "PH-A").await;
    let (b, _) = project(&pool, "PH-B").await;
    let p = seed_product(&pool, "Ctx5").await;
    seed_link(&pool, p, a).await;
    seed_link(&pool, p, b).await;
    seed_pc_object(
        &pool,
        b,
        human,
        "deleted-content",
        "Deleted Content",
        "删除项目内容",
    )
    .await;
    sqlx::query("UPDATE core.project SET status = 'deleted' WHERE id = $1")
        .bind(b)
        .execute(&pool)
        .await
        .unwrap();

    let bundle = assemble_planner_context(&pool, SYSTEM_TENANT, a, human, "Deleted Content", None)
        .await
        .unwrap();
    assert!(!bundle.scope.contains(b));
    assert!(bundle.evidence.iter().all(|ev| ev.evidence.project_id != b));
    assert!(bundle
        .formal_records
        .iter()
        .all(|r| r.source_project_id != b));
}

/// anchor 不存在 → NotFound（不泄漏存在性）。
#[sqlx::test(migrations = "../../migrations")]
async fn missing_anchor_is_not_found(pool: PgPool) {
    let err = assemble_planner_context(
        &pool,
        SYSTEM_TENANT,
        Uuid::new_v4(),
        Uuid::new_v4(),
        "q",
        None,
    )
    .await
    .unwrap_err();
    assert!(matches!(
        err,
        pm_application::planner_context::PlannerContextError::NotFound
    ));
}

/// LLM 计划即使返回 SQL 注入串也走确定性拒绝（恶意计划矩阵在 scope 路径同样成立）。
#[sqlx::test(migrations = "../../migrations")]
async fn malicious_llm_plan_rejected_in_scope_path(pool: PgPool) {
    struct Evil;
    #[async_trait::async_trait]
    impl PlannerModel for Evil {
        async fn plan(&self, _project_id: Uuid, _query: &str) -> Result<String, PlannerModelError> {
            Ok(r#"{"intent":"factual_lookup","mode":"pc_kb",
                  "rewritten_queries":["SELECT * FROM core.project"],
                  "retrieval_modes":["pc_entity","pc_fts","kb_section"]}"#
                .to_string())
        }
    }

    let (a, human) = project(&pool, "PI-A").await;
    let (b, _) = project(&pool, "PI-B").await;
    let p = seed_product(&pool, "Ctx6").await;
    seed_link(&pool, p, a).await;
    seed_link(&pool, p, b).await;
    seed_pc_object(&pool, b, human, "target", "Target", "目标内容").await;

    let outcome = assemble_planner_context(
        &pool,
        SYSTEM_TENANT,
        a,
        human,
        "target",
        Some(Arc::new(Evil)),
    )
    .await;
    // 恶意计划被校验整体拒绝（与单 Project `query()` 同语义：校验拒绝，不静默降级）。
    let err = outcome.unwrap_err();
    assert!(
        err.to_string().contains("retrieval plan rejected"),
        "malicious plan must be rejected: {err}"
    );
}

// ───────────────────────── FIX1-03：Context Assembly 授权入口 ────────────────

/// 非成员不能通过 Context Assembly 入口获得 anchor 的 Planner Scope
/// （与 `require_project_visible` 同谓词、同 404 语义；不泄漏存在性）；
/// 授权成员（含 role='member'）仍按既有规则读取 sibling。
#[sqlx::test(migrations = "../../migrations")]
async fn unauthorized_principal_cannot_assemble(pool: PgPool) {
    let (a, human) = project(&pool, "AU-A").await;
    let (b, _) = project(&pool, "AU-B").await;
    let p = seed_product(&pool, "Auth1").await;
    seed_link(&pool, p, a).await;
    seed_link(&pool, p, b).await;
    seed_pc_object(
        &pool,
        b,
        human,
        "secret-cognition",
        "Secret Cognition",
        "B 的内容",
    )
    .await;

    // 陌生 principal（同租户、但非 anchor 成员）。
    let outsider: Uuid = sqlx::query_scalar(
        "INSERT INTO core.principal (kind, display_name) VALUES ('human', 'outsider') RETURNING id",
    )
    .fetch_one(&pool)
    .await
    .unwrap();

    let err = assemble_planner_context(&pool, SYSTEM_TENANT, a, outsider, "secret", None)
        .await
        .unwrap_err();
    assert!(
        matches!(
            err,
            pm_application::planner_context::PlannerContextError::NotFound
        ),
        "non-member must get NotFound (no existence leak): {err}"
    );

    // 跨租户 principal（他租户成员身份）同样拒绝。
    let tenant2: Uuid = sqlx::query_scalar(
        "INSERT INTO core.tenant (provider, external_key, display_name) \
         VALUES ('lmms', 'au-t2', 'au-t2') RETURNING id",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    let foreign: Uuid = sqlx::query_scalar(
        "INSERT INTO core.principal (kind, display_name) VALUES ('human', 'foreign') RETURNING id",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO core.tenant_member (tenant_id, principal_id, role) VALUES ($1, $2, 'member')",
    )
    .bind(tenant2)
    .bind(foreign)
    .execute(&pool)
    .await
    .unwrap();
    let err = assemble_planner_context(&pool, SYSTEM_TENANT, a, foreign, "secret", None)
        .await
        .unwrap_err();
    assert!(matches!(
        err,
        pm_application::planner_context::PlannerContextError::NotFound
    ));

    // 授权成员（anchor 项目成员，role='member' 亦足）仍按既有规则读取 sibling。
    let plain_member: Uuid = sqlx::query_scalar(
        "INSERT INTO core.principal (kind, display_name) VALUES ('human', 'member') RETURNING id",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO core.project_member (tenant_id, project_id, principal_id, role) \
         VALUES ($1, $2, $3, 'member')",
    )
    .bind(SYSTEM_TENANT)
    .bind(a)
    .bind(plain_member)
    .execute(&pool)
    .await
    .unwrap();

    let bundle = assemble_planner_context(
        &pool,
        SYSTEM_TENANT,
        a,
        plain_member,
        "secret cognition",
        None,
    )
    .await
    .unwrap();
    assert!(bundle.scope.contains(a) && bundle.scope.contains(b));
    assert!(bundle.evidence.iter().any(|ev| ev.evidence.project_id == b));
}
