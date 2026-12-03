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

// ─────────── FIX2-01/02：Retrieval 执行入口自身的授权闭环 ───────────

use std::sync::atomic::{AtomicUsize, Ordering};

/// 计数 spy：证明授权拒绝发生在 Planner LLM `build_plan` **之前**（任务书
/// FIX2-02 第 9 项——不能只凭错误类型推断顺序，必须证明 planner 未被调用）。
struct SpyPlanner {
    calls: AtomicUsize,
}

#[async_trait::async_trait]
impl PlannerModel for SpyPlanner {
    async fn plan(&self, _project_id: Uuid, _query: &str) -> Result<String, PlannerModelError> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        Err(PlannerModelError::NoProvider) // 触发确定性降级，不阻塞授权成功路径
    }
}

/// 非 anchor 成员直接调用执行入口 `query_for_planner_scope`：NotFound 拒绝，
/// 且 **Planner LLM 从未被调用**（spy 计数 = 0）；授权成员则放行且 spy 被调用
/// （正对照，证明 spy 有效、顺序断言有意义）。
#[sqlx::test(migrations = "../../migrations")]
async fn execution_entry_rejects_non_member_before_planner(pool: PgPool) {
    let (a, human) = project(&pool, "EA-A").await;
    let (b, _) = project(&pool, "EA-B").await;
    let p = seed_product(&pool, "Entry1").await;
    seed_link(&pool, p, a).await;
    seed_link(&pool, p, b).await;
    seed_pc_object(
        &pool,
        b,
        human,
        "entry-sib",
        "Entry Sibling",
        "sibling 内容",
    )
    .await;

    let scope = resolve_planner_project_read_scope(&pool, SYSTEM_TENANT, a)
        .await
        .unwrap();
    let spy = Arc::new(SpyPlanner {
        calls: AtomicUsize::new(0),
    });
    let service =
        RetrievalServiceLive::new(pool.clone(), Some(spy.clone() as Arc<dyn PlannerModel>));

    // ① 非 anchor 成员（同租户）→ NotFound，且 planner 未被调用。
    let outsider: Uuid = sqlx::query_scalar(
        "INSERT INTO core.principal (kind, display_name) VALUES ('human', 'ea-outsider') RETURNING id",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    let caller = RetrievalCaller {
        principal_id: outsider,
        tenant_id: SYSTEM_TENANT,
        project_id: a,
        auth_mode: "interactive".into(),
    };
    let err = service
        .query_for_planner_scope("entry sibling", &caller, &scope)
        .await
        .unwrap_err();
    assert!(
        matches!(
            err,
            pm_application::retrieval::service::RetrievalError::NotFound(_)
        ),
        "non-member must be NotFound at the execution entry: {err}"
    );
    assert_eq!(
        spy.calls.load(Ordering::SeqCst),
        0,
        "authorization must fail BEFORE build_plan (planner LLM never invoked)"
    );

    // ② 正对照：授权成员同一入口 → 通过授权，planner 被调用（spy 计数 > 0）。
    let member_caller = RetrievalCaller {
        principal_id: human,
        tenant_id: SYSTEM_TENANT,
        project_id: a,
        auth_mode: "interactive".into(),
    };
    let out = service
        .query_for_planner_scope("entry sibling", &member_caller, &scope)
        .await
        .unwrap();
    assert!(
        spy.calls.load(Ordering::SeqCst) >= 1,
        "positive control: planner IS invoked for authorized caller"
    );
    assert!(
        out.projects_queried.contains(&b),
        "authorized member reaches sibling scope"
    );
}

/// 跨租户 caller（伪造 tenant/project 组合）在执行入口一律 NotFound；
/// anchor 在 scope 解析后被删除的竞态也由入口重核验拦下（NotFound）。
#[sqlx::test(migrations = "../../migrations")]
async fn execution_entry_rejects_cross_tenant_and_deleted_anchor(pool: PgPool) {
    let (a, human) = project(&pool, "EB-A").await;
    let (b, _) = project(&pool, "EB-B").await;
    let p = seed_product(&pool, "Entry2").await;
    seed_link(&pool, p, a).await;
    seed_link(&pool, p, b).await;

    let scope = resolve_planner_project_read_scope(&pool, SYSTEM_TENANT, a)
        .await
        .unwrap();
    let service = RetrievalServiceLive::new(pool.clone(), None::<Arc<dyn PlannerModel>>);

    // ① 跨租户 caller：伪造 caller.tenant_id（tenant2），principal 在 tenant2
    //    有成员身份也不行——anchor membership 谓词要求同租户 + anchor 成员。
    let tenant2: Uuid = sqlx::query_scalar(
        "INSERT INTO core.tenant (provider, external_key, display_name) \
         VALUES ('lmms', 'eb-t2', 'eb-t2') RETURNING id",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    let foreign: Uuid = sqlx::query_scalar(
        "INSERT INTO core.principal (kind, display_name) VALUES ('human', 'eb-foreign') RETURNING id",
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
    let forged = RetrievalCaller {
        principal_id: foreign,
        tenant_id: tenant2,
        project_id: a,
        auth_mode: "interactive".into(),
    };
    let err = service
        .query_for_planner_scope("q", &forged, &scope)
        .await
        .unwrap_err();
    assert!(matches!(
        err,
        pm_application::retrieval::service::RetrievalError::NotFound(_)
    ));

    // ② anchor 在解析后被删除：入口对 DB 事实重核验 → NotFound（竞态防御）。
    sqlx::query("UPDATE core.project SET status = 'deleted' WHERE id = $1")
        .bind(a)
        .execute(&pool)
        .await
        .unwrap();
    let stale_caller = RetrievalCaller {
        principal_id: human,
        tenant_id: SYSTEM_TENANT,
        project_id: a,
        auth_mode: "interactive".into(),
    };
    let err = service
        .query_for_planner_scope("q", &stale_caller, &scope)
        .await
        .unwrap_err();
    assert!(matches!(
        err,
        pm_application::retrieval::service::RetrievalError::NotFound(_)
    ));
}

/// 授权语义三支柱（FIX2 §3.2）：anchor 成员即入口（6）；非 sibling 成员仍可读
/// sibling 允许范围（7）；scope 外 Project 不可达（8，入口后的执行仍被 scope
/// 校验兜底）。
#[sqlx::test(migrations = "../../migrations")]
async fn entry_authorization_semantics(pool: PgPool) {
    let (a, human_a) = project(&pool, "EC-A").await;
    let (b, human_b) = project(&pool, "EC-B").await;
    let (e, _) = project(&pool, "EC-E").await;
    let p = seed_product(&pool, "Entry3").await;
    let q = seed_product(&pool, "OnlyQ3").await;
    seed_link(&pool, p, a).await;
    seed_link(&pool, p, b).await;
    seed_link(&pool, q, b).await;
    seed_link(&pool, q, e).await;
    seed_pc_object(
        &pool,
        b,
        human_b,
        "b-cognition",
        "B Cognition",
        "B 的普通内容",
    )
    .await;
    seed_pc_object(
        &pool,
        e,
        human_b,
        "e-cognition",
        "E Cognition",
        "E 的普通内容",
    )
    .await;

    // 请求者 human_a 不是 sibling B 的成员（bootstrap 只让他成为 A 成员）——
    // 仍可经 anchor A 的入口读取 B 的允许范围（sibling membership 不要求）。
    let caller = RetrievalCaller {
        principal_id: human_a,
        tenant_id: SYSTEM_TENANT,
        project_id: a,
        auth_mode: "interactive".into(),
    };
    let service = RetrievalServiceLive::new(pool.clone(), None::<Arc<dyn PlannerModel>>);
    let scope = resolve_planner_project_read_scope(&pool, SYSTEM_TENANT, a)
        .await
        .unwrap();
    let out = service
        .query_for_planner_scope("b cognition", &caller, &scope)
        .await
        .unwrap();
    assert_eq!(
        out.projects_queried,
        vec![a, b],
        "only valid product scope queried"
    );
    assert!(out.evidence.evidence.iter().any(|ev| ev.project_id == b));
    assert!(
        out.evidence.evidence.iter().all(|ev| ev.project_id != e),
        "out-of-scope project (other product) never accessed"
    );

    // 对称性对照：B 的成员经 B 自己的 Q Link 读 E 是**合法**行为（同一规则，
    // 不是绕过）——scope_b = {A, B, E}；真正的否定断言（A 的 caller 触不到 E）
    // 已在上方 `out` 完成。
    let caller_b = RetrievalCaller {
        principal_id: human_b,
        tenant_id: SYSTEM_TENANT,
        project_id: b,
        auth_mode: "interactive".into(),
    };
    let scope_b = resolve_planner_project_read_scope(&pool, SYSTEM_TENANT, b)
        .await
        .unwrap();
    assert!(
        scope_b.contains(a) && scope_b.contains(e),
        "B scope covers A and E by the same one-hop rule"
    );
    let out_b = service
        .query_for_planner_scope("e cognition", &caller_b, &scope_b)
        .await
        .unwrap();
    assert!(
        out_b.evidence.evidence.iter().any(|ev| ev.project_id == e),
        "B's member reads E through B's own Q link — symmetric rule, not a bypass"
    );
}

// ─────────── FIX3-01/02：NotFound 错误语义一致性（并发删除竞态）───────────

/// FIX3-01 纯转换回归：`From<RetrievalError> for PlannerContextError` 不得把
/// NotFound 折叠成 Forbidden（也不得折叠成内部错误）；Forbidden 消息原样保留；
/// Invalid 维持既有映射（全仓无 `RetrievalError::Invalid` 构造点，防御分支）；
/// Db 传播语义保留。
#[test]
fn retrieval_error_conversion_preserves_not_found_semantics() {
    use pm_application::planner_context::PlannerContextError;
    use pm_application::retrieval::service::RetrievalError;

    // NotFound → NotFound（FIX3 修复点：anchor 并发删除竞态的最终语义）。
    let ctx = PlannerContextError::from(RetrievalError::NotFound("project not found".into()));
    assert!(
        matches!(ctx, PlannerContextError::NotFound),
        "NotFound must stay NotFound, got: {ctx}"
    );

    // Forbidden → Forbidden（既有语义保留，消息不丢）。
    let ctx = PlannerContextError::from(RetrievalError::Forbidden("denied".into()));
    match ctx {
        PlannerContextError::Forbidden(m) => assert_eq!(m, "denied"),
        other => panic!("Forbidden must stay Forbidden, got: {other}"),
    }

    // Invalid → Forbidden（既有映射维持不变；本轮不改）。
    let ctx = PlannerContextError::from(RetrievalError::Invalid("bad".into()));
    match ctx {
        PlannerContextError::Forbidden(m) => assert_eq!(m, "bad"),
        other => panic!("Invalid keeps its existing mapping, got: {other}"),
    }

    // Db → Db（数据库错误传播语义保留）。
    let ctx = PlannerContextError::from(RetrievalError::Db(sqlx::Error::RowNotFound));
    assert!(
        matches!(ctx, PlannerContextError::Db(_)),
        "Db must stay Db, got: {ctx}"
    );
}

/// FIX3-02 并发删除竞态回归：scope 在 anchor 存活时解析完成（Assembly 入口检查
/// 与 scope 解析均已通过）→ anchor 被删除 → Retrieval 执行入口重核验拦截。
///
/// 覆盖说明（如实）：`assemble_planner_context` 内部（scope 解析与检索入口之间）
/// 没有测试接缝，无法在不引入生产竞态注入钩子的前提下做端到端 interleaving；
/// 按任务书允许的等价机制验证竞态链的两段——
/// ① 真实数据库状态下（解析后删除 anchor）执行入口返回 `RetrievalError::NotFound`
///    且 **SpyPlanner 计数 = 0**：`build_plan`/LLM 先于一切通道执行，计数为 0
///    证明流程在入口检查即中止 ⇒ sibling 证据/正式记录零读取、无写入副作用；
/// ② 该**真实错误值**（非手造）经生产 `?` 传播所用的同一 `From` 转换后为
///    `PlannerContextError::NotFound`——Assembly `?` 处无其他逻辑，两段合成即
///    Assembly 在该竞态下的最终错误语义。
#[sqlx::test(migrations = "../../migrations")]
async fn anchor_deleted_race_yields_not_found_through_context_conversion(pool: PgPool) {
    let (a, human) = project(&pool, "ER-A").await;
    let (b, _) = project(&pool, "ER-B").await;
    let p = seed_product(&pool, "Entry4").await;
    seed_link(&pool, p, a).await;
    seed_link(&pool, p, b).await;
    seed_pc_object(
        &pool,
        b,
        human,
        "race-sib",
        "Race Sibling",
        "sibling 竞态内容",
    )
    .await;

    // ① anchor 存活时解析 scope（等价于 Assembly ⓪入口检查 + ①scope 解析通过）。
    let scope = resolve_planner_project_read_scope(&pool, SYSTEM_TENANT, a)
        .await
        .unwrap();
    assert!(scope.contains(a) && scope.contains(b));

    // ⑤a 写入副作用基线：错误路径执行前快照 Link 行 / sibling PC 对象 / 正式
    //    记录行数（⑤b 用零增量断言收口；delta 对比不依赖 bootstrap 的 identity
    //    预置对象数）。
    let links_before: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM core.product_project_link WHERE tenant_id = $1")
            .bind(SYSTEM_TENANT)
            .fetch_one(&pool)
            .await
            .unwrap();
    let objs_before: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM pc.cognition_object WHERE project_id = $1")
            .bind(b)
            .fetch_one(&pool)
            .await
            .unwrap();
    let reqs_before: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM delivery.requirement WHERE project_id = $1")
            .bind(b)
            .fetch_one(&pool)
            .await
            .unwrap();

    // ② 竞态窗口内 anchor 被并发删除。
    sqlx::query("UPDATE core.project SET status = 'deleted' WHERE id = $1")
        .bind(a)
        .execute(&pool)
        .await
        .unwrap();

    // ③ Retrieval 入口重核验 → NotFound；spy=0 ⇒ LLM 未调用、通道未执行。
    let spy = Arc::new(SpyPlanner {
        calls: AtomicUsize::new(0),
    });
    let service =
        RetrievalServiceLive::new(pool.clone(), Some(spy.clone() as Arc<dyn PlannerModel>));
    let caller = RetrievalCaller {
        principal_id: human,
        tenant_id: SYSTEM_TENANT,
        project_id: a,
        auth_mode: "interactive".into(),
    };
    let err = service
        .query_for_planner_scope("race sibling", &caller, &scope)
        .await
        .unwrap_err();
    assert!(
        matches!(
            err,
            pm_application::retrieval::service::RetrievalError::NotFound(_)
        ),
        "deleted-anchor race must be NotFound at the retrieval entry, got: {err}"
    );
    assert_eq!(
        spy.calls.load(Ordering::SeqCst),
        0,
        "entry check must abort before build_plan (LLM/channels/sibling reads never ran)"
    );

    // ④ 生产 `?` 传播所用的同一 From 转换：真实错误值 → PlannerContextError。
    let ctx_err: pm_application::planner_context::PlannerContextError = err.into();
    assert!(
        matches!(
            ctx_err,
            pm_application::planner_context::PlannerContextError::NotFound
        ),
        "Assembly final error must be NotFound (not Forbidden), got: {ctx_err}"
    );

    // ⑤b 无写入副作用：错误路径后与基线零增量（全链 SELECT）。
    let links_after: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM core.product_project_link WHERE tenant_id = $1")
            .bind(SYSTEM_TENANT)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(
        links_after, links_before,
        "no link rows written on the error path"
    );
    let objs_after: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM pc.cognition_object WHERE project_id = $1")
            .bind(b)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(objs_after, objs_before, "no sibling PC objects written");
    let reqs_after: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM delivery.requirement WHERE project_id = $1")
            .bind(b)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(reqs_after, reqs_before, "no sibling formal records written");
}

// ─────────── FIX4-01/02/03：降级状态语义统一（R4-P2-01）───────────
//
// Planner 计划降级（如 planner_disabled）与 Retrieval 执行降级（通道不可用 /
// scope 遍历受限）都必须进 `degraded` / `degradation_reasons`；Evidence 的
// degradations 与 PlannerScopeQuery 状态同源一致。

/// 脚本化规划模型（按预设返回；`Ok(合法计划 JSON)` = Planner 正常）。
struct ScriptedPlanner {
    result: Result<String, PlannerModelError>,
}

#[async_trait::async_trait]
impl PlannerModel for ScriptedPlanner {
    async fn plan(&self, _project_id: Uuid, _query: &str) -> Result<String, PlannerModelError> {
        self.result.clone()
    }
}

/// 合法计划 JSON（PcOnly + pc_entity 通道；retrieval_service.rs 同款形状）。
fn pc_entity_plan_json(query: &str) -> String {
    serde_json::json!({
        "intent": "factual_lookup",
        "mode": "pc_only",
        "domains": ["PC"],
        "retrieval_modes": ["pc_entity"],
        "entities": [],
        "rewritten_queries": [query],
        "include_history": false,
        "budget": { "max_candidates": 60, "max_hops": 3, "timeout_ms": 8000 }
    })
    .to_string()
}

/// 合法计划 JSON（PC 双通道：pc_entity + pc_fts）。
fn pc_entity_fts_plan_json(query: &str) -> String {
    serde_json::json!({
        "intent": "factual_lookup",
        "mode": "pc_only",
        "domains": ["PC"],
        "retrieval_modes": ["pc_entity", "pc_fts"],
        "entities": [],
        "rewritten_queries": [query],
        "include_history": false,
        "budget": { "max_candidates": 60, "max_hops": 3, "timeout_ms": 8000 }
    })
    .to_string()
}

/// 合法计划 JSON（cross_domain + relationship 通道 → 请求受限关系遍历）。
fn cross_domain_relationship_plan_json(query: &str) -> String {
    serde_json::json!({
        "intent": "impact_analysis",
        "mode": "cross_domain",
        "retrieval_modes": ["pc_entity", "relationship"],
        "rewritten_queries": [query],
        "traversal": { "enabled": true, "max_hops": 3 },
        "budget": { "max_candidates": 60, "max_hops": 3, "timeout_ms": 8000 }
    })
    .to_string()
}

/// 模拟 FTS 索引设施故障：删除 `pc.document_revision.search_tsv` 列使 pc_fts
/// 通道 SQL 必然执行失败（通道将执行错误映射为不可用码 `pc_fts_index_unavailable`
/// ——走生产错误路径，非注入钩子）。pc_entity 通道不引用该列，仍健康（正对照：
/// 证据非空，证明通道确实执行、断言非空转）。
async fn break_pc_fts_index(pool: &PgPool) {
    sqlx::query("ALTER TABLE pc.document_revision DROP COLUMN search_tsv")
        .execute(pool)
        .await
        .unwrap();
}

/// FIX4 共用种子：A(anchor)+B(sibling) 共享 Product P；B 有一个 PC 认知对象。
async fn seed_fix4_scope(pool: &PgPool, tag: &str) -> (Uuid, Uuid, Uuid) {
    let (a, human) = project(pool, &format!("{tag}-A")).await;
    let (b, _) = project(pool, &format!("{tag}-B")).await;
    let p = seed_product(pool, &format!("Fix4-{tag}")).await;
    seed_link(pool, p, a).await;
    seed_link(pool, p, b).await;
    seed_pc_object(
        pool,
        b,
        human,
        &format!("fix4-{}", tag.to_lowercase()),
        &format!("Fix4 {tag}"),
        "FIX4 共享认知正文",
    )
    .await;
    (a, b, human)
}

/// 测试 A（全部正常）：Planner 正常 + 通道健康 + 不请求受限遍历 →
/// degraded=false、无虚假降级原因、sibling 证据照常取回（非空转）。
#[sqlx::test(migrations = "../../migrations")]
async fn all_normal_scope_query_reports_no_degradation(pool: PgPool) {
    let (a, b, human) = seed_fix4_scope(&pool, "Normal").await;
    let planner = Arc::new(ScriptedPlanner {
        result: Ok(pc_entity_plan_json("fix4 normal")),
    }) as Arc<dyn PlannerModel>;

    let bundle =
        assemble_planner_context(&pool, SYSTEM_TENANT, a, human, "fix4 normal", Some(planner))
            .await
            .unwrap();

    // 正对照：通道确实执行（sibling 证据非空）——false 不是空转假象。
    assert!(
        bundle.evidence.iter().any(|e| e.evidence.project_id == b),
        "sibling evidence must be retrieved on the healthy path"
    );
    assert!(
        !bundle.retrieval_degraded,
        "healthy planner + healthy channels must not be degraded"
    );
    assert!(
        bundle.retrieval_degradation_reasons.is_empty(),
        "no fabricated degradation reasons, got {:?}",
        bundle.retrieval_degradation_reasons
    );
}

/// 测试 B（部分检索通道不可用）：Planner 正常 + pc_fts 通道执行失败 →
/// degraded=true、原因含 unavailable code、Evidence 与 PlannerScopeQuery 状态
/// 同源一致、Assembly 映射同步。
#[sqlx::test(migrations = "../../migrations")]
async fn unavailable_channel_sets_degraded_with_code(pool: PgPool) {
    let (a, b, human) = seed_fix4_scope(&pool, "Channel").await;
    break_pc_fts_index(&pool).await;

    // ① 执行入口层：统一降级状态 + Evidence 一致性。
    let scope = resolve_planner_project_read_scope(&pool, SYSTEM_TENANT, a)
        .await
        .unwrap();
    let service = RetrievalServiceLive::new(
        pool.clone(),
        Some(Arc::new(ScriptedPlanner {
            result: Ok(pc_entity_fts_plan_json("fix4 channel")),
        }) as Arc<dyn PlannerModel>),
    );
    let caller = RetrievalCaller {
        principal_id: human,
        tenant_id: SYSTEM_TENANT,
        project_id: a,
        auth_mode: "interactive".into(),
    };
    let out = service
        .query_for_planner_scope("fix4 channel", &caller, &scope)
        .await
        .unwrap();
    assert!(
        out.evidence.evidence.iter().any(|e| e.project_id == b),
        "pc_entity stays healthy (positive control, not a vacuous run)"
    );
    assert!(out.degraded, "unavailable retrieval channel must degrade");
    assert_eq!(
        out.degradation_reasons,
        vec!["pc_fts_index_unavailable".to_string()],
        "unavailable code must be surfaced, got {:?}",
        out.degradation_reasons
    );
    assert_eq!(
        out.evidence.degradations, out.degradation_reasons,
        "Evidence degradations must equal PlannerScopeQuery state (same source)"
    );

    // ② Assembly 层（FIX4-02）：bundle 反映同一状态。
    let bundle = assemble_planner_context(
        &pool,
        SYSTEM_TENANT,
        a,
        human,
        "fix4 channel",
        Some(Arc::new(ScriptedPlanner {
            result: Ok(pc_entity_fts_plan_json("fix4 channel")),
        }) as Arc<dyn PlannerModel>),
    )
    .await
    .unwrap();
    assert!(bundle.retrieval_degraded);
    assert_eq!(
        bundle.retrieval_degradation_reasons,
        vec!["pc_fts_index_unavailable".to_string()]
    );
}

/// 测试 C（关系遍历受限）：Planner 正常 + 请求关系遍历（V1 仅 anchor 执行）→
/// degraded=true、含 `planner_scope_traversal_anchor_only` 且不重复。
#[sqlx::test(migrations = "../../migrations")]
async fn traversal_anchor_only_limitation_sets_degraded(pool: PgPool) {
    let (a, _b, human) = seed_fix4_scope(&pool, "Traversal").await;
    let planner = Arc::new(ScriptedPlanner {
        result: Ok(cross_domain_relationship_plan_json("fix4 traversal")),
    }) as Arc<dyn PlannerModel>;

    let bundle = assemble_planner_context(
        &pool,
        SYSTEM_TENANT,
        a,
        human,
        "fix4 traversal",
        Some(planner),
    )
    .await
    .unwrap();

    assert!(
        bundle.retrieval_degraded,
        "anchor-only traversal limitation must degrade"
    );
    assert_eq!(
        bundle.retrieval_degradation_reasons,
        vec!["planner_scope_traversal_anchor_only".to_string()],
        "exactly the anchor-only gap code, got {:?}",
        bundle.retrieval_degradation_reasons
    );
}

/// 测试 D（Planner 自身降级）：Planner 未注入（关闭）+ Retrieval 通道全部健康 →
/// degraded=true 且保留 Planner 原始原因 `planner_disabled`（唯一原因）；
/// 确定性降级计划仍取回 sibling 证据（降级 ≠ 不可用）。
#[sqlx::test(migrations = "../../migrations")]
async fn planner_degradation_reason_preserved_with_healthy_retrieval(pool: PgPool) {
    let (a, b, human) = seed_fix4_scope(&pool, "PlannerOff").await;

    let bundle = assemble_planner_context(&pool, SYSTEM_TENANT, a, human, "fix4 planneroff", None)
        .await
        .unwrap();

    assert!(bundle.retrieval_degraded, "planner-off must degrade");
    assert_eq!(
        bundle.retrieval_degradation_reasons,
        vec!["planner_disabled".to_string()],
        "planner reason preserved verbatim; healthy channels add no codes, got {:?}",
        bundle.retrieval_degradation_reasons
    );
    assert!(
        bundle.evidence.iter().any(|e| e.evidence.project_id == b),
        "deterministic fallback still retrieves sibling evidence"
    );
}

/// 测试 E（多种降级同时发生，编排器可达组合）：Planner 关闭 + pc_fts 通道不可用
/// → 两类原因都保留（Planner 在前、通道码在后）、无重复、重复执行顺序稳定、
/// Evidence 与状态一致。
///
/// 覆盖说明（如实）：「Planner 降级 + anchor-only 遍历受限」经当前生产
/// `build_plan` 不可同时产生（确定性降级计划不请求 relationship 通道）；该
/// 三类并存组合在**生产汇总函数** `aggregate_degradations` 的模块内单测覆盖
/// （service.rs `degradation_aggregation_tests`）——汇总逻辑是真实验产逻辑，
/// 非手造结果。
#[sqlx::test(migrations = "../../migrations")]
async fn multiple_degradations_all_preserved_in_stable_order(pool: PgPool) {
    let (a, _b, human) = seed_fix4_scope(&pool, "Multi").await;
    break_pc_fts_index(&pool).await;

    let scope = resolve_planner_project_read_scope(&pool, SYSTEM_TENANT, a)
        .await
        .unwrap();
    let service = RetrievalServiceLive::new(pool.clone(), None::<Arc<dyn PlannerModel>>);
    let caller = RetrievalCaller {
        principal_id: human,
        tenant_id: SYSTEM_TENANT,
        project_id: a,
        auth_mode: "interactive".into(),
    };
    let out = service
        .query_for_planner_scope("fix4 multi", &caller, &scope)
        .await
        .unwrap();

    assert!(
        out.degraded,
        "planner-off + unavailable channel must degrade"
    );
    assert_eq!(
        out.degradation_reasons,
        vec![
            "planner_disabled".to_string(),
            "pc_fts_index_unavailable".to_string(),
        ],
        "both planner and retrieval reasons preserved, planner first, no loss"
    );
    assert_eq!(
        out.evidence.degradations, out.degradation_reasons,
        "Evidence degradations must equal PlannerScopeQuery state"
    );

    // 顺序确定性：同一状态重复执行，原因序列不变。
    let again = service
        .query_for_planner_scope("fix4 multi", &caller, &scope)
        .await
        .unwrap();
    assert_eq!(
        again.degradation_reasons, out.degradation_reasons,
        "degradation reason order must be deterministic across runs"
    );
}

// ─────────── FIX5-01/02：遍历降级误报与逐 Project 校验失败降级（R5-P2-01/02）───────
//
// FIX5-01：单 Project scope 请求遍历 ≠ 降级（anchor 遍历已覆盖全部可访问范围）；
// 多 Project scope 请求遍历仍降级（sibling 结构化遍历缺口不变）。
// FIX5-02：校验 IO 事实读取失败（基础设施故障）不得静默跳过——门禁处明确终止
// （Db 语义），循环内异常跳过（门禁通过后的瞬时故障）触发整体降级码。
// 全部用例走真实生产执行路径（query_for_planner_scope / assemble_planner_context），
// 故障注入只用数据库能力（删列使校验 IO 必然失败），无生产竞态钩子。

/// FIX5 共用种子：独立 anchor（无任何 Product Link）+ PC 对象——scope = 仅 anchor。
async fn seed_single_project_scope(pool: &PgPool, tag: &str) -> (Uuid, Uuid) {
    let (a, human) = project(pool, &format!("{tag}-A")).await;
    seed_pc_object(
        pool,
        a,
        human,
        &format!("f5-{}", tag.to_lowercase()),
        &format!("F5 {tag}"),
        "FIX5 anchor 内容",
    )
    .await;
    (a, human)
}

fn entry_caller(principal_id: Uuid, project_id: Uuid) -> RetrievalCaller {
    RetrievalCaller {
        principal_id,
        tenant_id: SYSTEM_TENANT,
        project_id,
        auth_mode: "interactive".into(),
    }
}

/// FIX5-01 场景①③：单 Project scope——请求遍历与不请求遍历都**不得**产生
/// 遍历降级（anchor 遍历已覆盖整个 scope，无未覆盖 sibling）。
/// 正对照：通道确实执行（anchor 证据非空），断言非空转。
#[sqlx::test(migrations = "../../migrations")]
async fn single_project_scope_never_reports_traversal_degradation(pool: PgPool) {
    let (a, human) = seed_single_project_scope(&pool, "Single").await;
    let scope = resolve_planner_project_read_scope(&pool, SYSTEM_TENANT, a)
        .await
        .unwrap();
    assert_eq!(scope.projects().len(), 1, "precondition: anchor-only scope");

    let caller = entry_caller(human, a);

    // ① 请求关系遍历（cross_domain + relationship 通道，Planner 正常产出）：
    //    wants_traversal=true 但 scope 无 sibling → 不误报 anchor-only 降级。
    //    （确定性降级计划不请求 relationship 通道，须用脚本化计划驱动遍历请求。）
    let planner = Arc::new(ScriptedPlanner {
        result: Ok(cross_domain_relationship_plan_json("f5 single")),
    }) as Arc<dyn PlannerModel>;
    let service = RetrievalServiceLive::new(pool.clone(), Some(planner));
    let out = service
        .query_for_planner_scope("f5 single", &caller, &scope)
        .await
        .unwrap();
    assert_eq!(
        out.projects_queried,
        vec![a],
        "single-project scope queries exactly the anchor"
    );
    assert!(
        !out.degraded,
        "single-project scope with requested traversal must NOT be degraded, got {:?}",
        out.degradation_reasons
    );
    assert!(
        !out.degradation_reasons
            .iter()
            .any(|r| r == "planner_scope_traversal_anchor_only"),
        "anchor-only code must not appear without siblings, got {:?}",
        out.degradation_reasons
    );
    assert_eq!(
        out.evidence.degradations, out.degradation_reasons,
        "Evidence degradations must equal PlannerScopeQuery state"
    );
    assert!(
        !out.evidence.evidence.is_empty(),
        "positive control: anchor evidence must be retrieved (channels actually ran)"
    );

    // ② 不请求遍历（planner 正常 + pc_entity 单通道）→ 同样零降级。
    let planner = Arc::new(ScriptedPlanner {
        result: Ok(pc_entity_plan_json("f5 single")),
    }) as Arc<dyn PlannerModel>;
    let service = RetrievalServiceLive::new(pool.clone(), Some(planner));
    let out = service
        .query_for_planner_scope("f5 single", &caller, &scope)
        .await
        .unwrap();
    assert!(
        !out.degraded && out.degradation_reasons.is_empty(),
        "single-project scope without traversal must not degrade, got {:?}",
        out.degradation_reasons
    );

    // ③ Assembly 层同状态：bundle（健康 Planner）不产生遍历降级。
    let bundle = assemble_planner_context(
        &pool,
        SYSTEM_TENANT,
        a,
        human,
        "f5 single",
        Some(Arc::new(ScriptedPlanner {
            result: Ok(pc_entity_plan_json("f5 single")),
        }) as Arc<dyn PlannerModel>),
    )
    .await
    .unwrap();
    assert!(
        !bundle.retrieval_degraded,
        "assembly must not report traversal degradation for single-project scope, got {:?}",
        bundle.retrieval_degradation_reasons
    );
    assert!(bundle.retrieval_degradation_reasons.is_empty());
}

/// FIX5-01 场景②④：多 Project scope——请求遍历仍降级（sibling 缺口保留），
/// 不请求遍历不降级。执行入口层断言（FIX4 测试 C 为 Assembly 层，此处补齐
/// `query_for_planner_scope` 层）。
#[sqlx::test(migrations = "../../migrations")]
async fn multi_project_scope_traversal_degradation_only_when_requested(pool: PgPool) {
    let (a, _b, human) = seed_fix4_scope(&pool, "F5Multi").await;
    let scope = resolve_planner_project_read_scope(&pool, SYSTEM_TENANT, a)
        .await
        .unwrap();
    assert_eq!(scope.projects().len(), 2, "precondition: anchor + sibling");
    let caller = entry_caller(human, a);

    // ① 请求遍历 → degraded=true 且**恰好**是 anchor-only 缺口码。
    let planner = Arc::new(ScriptedPlanner {
        result: Ok(cross_domain_relationship_plan_json("f5 multi")),
    }) as Arc<dyn PlannerModel>;
    let service = RetrievalServiceLive::new(pool.clone(), Some(planner));
    let out = service
        .query_for_planner_scope("f5 multi", &caller, &scope)
        .await
        .unwrap();
    assert!(
        out.degraded,
        "multi-project scope with requested traversal must degrade"
    );
    assert_eq!(
        out.degradation_reasons,
        vec!["planner_scope_traversal_anchor_only".to_string()],
        "exactly the anchor-only gap code, got {:?}",
        out.degradation_reasons
    );
    assert_eq!(
        out.evidence.degradations, out.degradation_reasons,
        "Evidence degradations must equal PlannerScopeQuery state"
    );

    // ② 不请求遍历（planner 正常 + pc_entity）→ 无遍历降级。
    let planner = Arc::new(ScriptedPlanner {
        result: Ok(pc_entity_plan_json("f5 multi")),
    }) as Arc<dyn PlannerModel>;
    let service = RetrievalServiceLive::new(pool.clone(), Some(planner));
    let out = service
        .query_for_planner_scope("f5 multi", &caller, &scope)
        .await
        .unwrap();
    assert!(
        !out.degradation_reasons
            .iter()
            .any(|r| r == "planner_scope_traversal_anchor_only"),
        "no traversal degradation without a traversal request, got {:?}",
        out.degradation_reasons
    );
}

/// FIX5-02 场景：校验 IO 事实读取失败（基础设施故障，生产错误路径）——计划
/// 门禁处**明确终止**，错误语义为 `Db`（REST 500），不得伪装成授权拒绝
/// （403 plan rejected），也不得静默跳过 anchor 继续执行。
/// 注入方式与 FIX4 `break_pc_fts_index` 同纪律：删列使白名单查询必然失败。
#[sqlx::test(migrations = "../../migrations")]
async fn validation_io_failure_at_plan_gate_terminates_with_db_error(pool: PgPool) {
    let (a, _b, human) = seed_fix4_scope(&pool, "F5Io").await;
    let scope = resolve_planner_project_read_scope(&pool, SYSTEM_TENANT, a)
        .await
        .unwrap();
    let caller = entry_caller(human, a);
    let planner = Arc::new(ScriptedPlanner {
        result: Ok(cross_domain_relationship_plan_json("f5 io")),
    }) as Arc<dyn PlannerModel>;
    let service = RetrievalServiceLive::new(pool.clone(), Some(planner));

    // ① 正对照：白名单 IO 健康 → 查询成功（多 Project + 请求遍历 → 含缺口码）。
    let ok = service
        .query_for_planner_scope("f5 io", &caller, &scope)
        .await
        .unwrap();
    assert!(
        ok.degraded
            && ok
                .degradation_reasons
                .contains(&"planner_scope_traversal_anchor_only".to_string()),
        "positive control: healthy run must succeed with the traversal gap code, got {:?}",
        ok.degradation_reasons
    );

    // ② 注入基础设施故障：删 `pc.relationship_type.status` 列（白名单查询的
    //    过滤列，无 FK 依赖）→ 校验 IO 事实读取必然失败。
    sqlx::query("ALTER TABLE pc.relationship_type DROP COLUMN status")
        .execute(&pool)
        .await
        .unwrap();

    // ③ 门禁终止 + 正确错误语义：Db（非 Forbidden、非部分结果成功）。
    let err = service
        .query_for_planner_scope("f5 io", &caller, &scope)
        .await
        .unwrap_err();
    assert!(
        matches!(
            err,
            pm_application::retrieval::service::RetrievalError::Db(_)
        ),
        "validation IO failure must terminate as Db (infrastructure), not be disguised as \
         authorization rejection or partial success, got: {err}"
    );
    assert!(
        !err.to_string().contains("plan rejected"),
        "infrastructure failure must not render as plan rejection, got: {err}"
    );
}
