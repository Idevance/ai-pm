//! pcprod.* Product PC 物理 schema DDL 断言（DEV-TASK-066 / WP1-A；真实数据库，
//! 不 Mock）。设计权威 = dev-ai-om PRODUCT-PC-PHYSICAL-SCHEMA-DESIGN-V1-2026-12-16
//! §§3–8/12/15；验收矩阵 = 中央任务契约 DEV-TASK-066 §6/§7（A1–A14）。
//!
//! 覆盖：
//! - A2：pcprod 恰 19 表、无 object_document 平行对；
//! - A3：19 表逐一挂 (tenant_id, product_id) → core.product(tenant_id,id) 复合 FK；
//! - A4：索引全 B-tree（无 GIN/trigram/vector），§15.6 关键唯一键在位；
//! - A5：跨租户/跨 Product/错对象修订引用被拒；
//! - A6：关系成员两端精确修订必须同版本闭合（DEFERRED 约束触发器）；
//! - A7：revision/version/成员/审批/回执不可变；提交后提案成员冻结；
//! - A8：suspended/archived 拒绝发布；历史可读；Product 删除不级联；
//! - A9：document_revision 无正文列（Git 唯一权威，仅 Git 元数据）；
//! - A11：SQLx 迁移链含 0068（原取号 0067，因 #65 先行占用而顺移；
//!   sqlx::test 全链重放即 A1 证据）。
//! - FIX-1：成员锚定 DELETE 以 OLD 为锚（draft 可删成员，提交后冻结）；
//! - FIX-2：approval_decision 终态整行冻结（含同状态改字段）；
//! - FIX-3：发布门完整化（approved proposal + approved 决策行 + hash /
//!   expected-version 一致 + 人类 publisher；版本与回执双侧）；
//! - FIX-4：write_operation 状态机全矩阵（§15.7）。
//! - F-05：发布回执关联真实性（proposal_id / snapshot_hash / published_by /
//!   内容哈希与所引 Version/Proposal 逐字段绑定；幂等键派生 CHECK）；
//! - F-06：write_operation 身份锚不可变（pending / git_committed 全阶段）；
//! - F-08 补全：审批行 INSERT 决策字段全 NULL；终态化复核提案仍处 submitted
//!   且 hash / expected 锚一致；
//! - F-09：proposer_kind 一致性核验覆盖 UPDATE（draft 改写冒充拒绝）；
//! - F-10：proposal created_by / created_at / submitted_at 锚不可变；
//! - F-11：对象 / 关系禁止自我承接；
//! - F-12：document 稳定身份冻结；
//! - F-13：cognition_version 版本号连续（head + 1）。
//! - F-15：对象/关系行 id 与所有权锚冻结（id 换写自承接绕过拒绝）；
//! - F-16：write_operation 预留门（INSERT 仅允许 pending）。

use sqlx::PgPool;
use uuid::Uuid;

// ────────────────────────────────────────────────────────────────────────
// 种子助手
// ────────────────────────────────────────────────────────────────────────

async fn seed_tenant(pool: &PgPool, tag: &str) -> Uuid {
    sqlx::query_scalar(
        "INSERT INTO core.tenant (provider, external_key, display_name) \
         VALUES ('system', $1, $1) RETURNING id",
    )
    .bind(format!("pc67-{tag}-{}", Uuid::new_v4().simple()))
    .fetch_one(pool)
    .await
    .unwrap()
}

/// 建队 + Product（lifecycle 走 core.product.status，默认 normal；key 为 0049
/// 起的必填稳定业务标识）。
async fn seed_product(pool: &PgPool, tenant: Uuid, name: &str, status: &str) -> (Uuid, Uuid) {
    let team: Uuid = sqlx::query_scalar("SELECT core.fixture_team_id($1)")
        .bind(tenant)
        .fetch_one(pool)
        .await
        .unwrap();
    let product: Uuid = sqlx::query_scalar(
        "INSERT INTO core.product (tenant_id, team_id, name, key, status) \
         VALUES ($1, $2, $3, $4, $5) RETURNING id",
    )
    .bind(tenant)
    .bind(team)
    .bind(format!("{name}-{}", Uuid::new_v4().simple()))
    .bind(format!(
        "P-{}",
        Uuid::new_v4().simple().to_string().to_uppercase()
    ))
    .bind(status)
    .fetch_one(pool)
    .await
    .unwrap();
    (team, product)
}

async fn seed_principal(pool: &PgPool, kind: &str) -> Uuid {
    sqlx::query_scalar(
        "INSERT INTO core.principal (kind, display_name, is_active) \
         VALUES ($1, $2, true) RETURNING id",
    )
    .bind(kind)
    .bind(format!("pc67-p-{}", Uuid::new_v4().simple()))
    .fetch_one(pool)
    .await
    .unwrap()
}

async fn add_team_member(pool: &PgPool, tenant: Uuid, team: Uuid, principal: Uuid) {
    sqlx::query(
        "INSERT INTO core.team_member (tenant_id, team_id, principal_id, role) \
         VALUES ($1, $2, $3, 'member')",
    )
    .bind(tenant)
    .bind(team)
    .bind(principal)
    .execute(pool)
    .await
    .unwrap();
}

async fn seed_project(pool: &PgPool, tenant: Uuid, tag: &str) -> Uuid {
    let customer: Uuid = sqlx::query_scalar(
        "INSERT INTO core.customer (name, tenant_id) VALUES ($1, $2) RETURNING id",
    )
    .bind(format!("pc67-c-{tag}-{}", Uuid::new_v4().simple()))
    .bind(tenant)
    .fetch_one(pool)
    .await
    .unwrap();
    sqlx::query_scalar(
        "INSERT INTO core.project (customer_id, code, name, tenant_id, team_id) \
         VALUES ($1, $2, $2, $3, core.fixture_team_id($3)) RETURNING id",
    )
    .bind(customer)
    .bind(format!("pc67-{tag}-{}", Uuid::new_v4().simple()))
    .bind(tenant)
    .fetch_one(pool)
    .await
    .unwrap()
}

async fn seed_object(
    pool: &PgPool,
    tenant: Uuid,
    product: Uuid,
    object_type: &str,
    creator: Uuid,
) -> Uuid {
    sqlx::query_scalar(
        "INSERT INTO pcprod.cognition_object \
         (tenant_id, product_id, object_type, object_key, display_name, created_by) \
         VALUES ($1, $2, $3, $4, $4, $5) RETURNING id",
    )
    .bind(tenant)
    .bind(product)
    .bind(object_type)
    .bind(format!("{object_type}-{}", Uuid::new_v4().simple()))
    .bind(creator)
    .fetch_one(pool)
    .await
    .unwrap()
}

/// 1 文档 + 1 文档修订（Git 元数据定位，无正文列）+ 1 对象修订。
/// creator_kind 与 creator 的 principal.kind 必须一致（库层核验）。
async fn seed_revision(
    pool: &PgPool,
    tenant: Uuid,
    product: Uuid,
    object_id: Uuid,
    creator_kind: &str,
    creator: Uuid,
) -> Uuid {
    let doc: Uuid = sqlx::query_scalar(
        "INSERT INTO pcprod.document (tenant_id, product_id, doc_key, canonical_path) \
         VALUES ($1, $2, $3, $4) RETURNING id",
    )
    .bind(tenant)
    .bind(product)
    .bind(format!("pc67-doc-{}", Uuid::new_v4().simple()))
    .bind(format!(
        "tenants/{tenant}/products/{product}/pc/feature/{}.md",
        Uuid::new_v4().simple()
    ))
    .fetch_one(pool)
    .await
    .unwrap();
    let doc_rev: Uuid = sqlx::query_scalar(
        "INSERT INTO pcprod.document_revision \
         (tenant_id, product_id, document_id, revision_no, git_commit_sha, \
          canonical_path, content_hash, created_by) \
         VALUES ($1, $2, $3, 1, $4, $5, $6, $7) RETURNING id",
    )
    .bind(tenant)
    .bind(product)
    .bind(doc)
    .bind(format!("{:040x}", Uuid::new_v4().as_u128()))
    .bind(format!(
        "tenants/{tenant}/products/{product}/pc/feature/{}.md",
        Uuid::new_v4().simple()
    ))
    .bind(format!("sha256:{}", Uuid::new_v4().simple()))
    .bind(creator)
    .fetch_one(pool)
    .await
    .unwrap();
    sqlx::query_scalar(
        "INSERT INTO pcprod.object_revision \
         (tenant_id, product_id, object_id, revision_no, content_hash, \
          document_id, document_revision_id, creator_kind, created_by) \
         VALUES ($1, $2, $3, 1, $4, $5, $6, $7, $8) RETURNING id",
    )
    .bind(tenant)
    .bind(product)
    .bind(object_id)
    .bind(format!("sha256:{}", Uuid::new_v4().simple()))
    .bind(doc)
    .bind(doc_rev)
    .bind(creator_kind)
    .bind(creator)
    .fetch_one(pool)
    .await
    .unwrap()
}

async fn seed_relationship(
    pool: &PgPool,
    tenant: Uuid,
    product: Uuid,
    source: Uuid,
    target: Uuid,
    creator: Uuid,
) -> Uuid {
    sqlx::query_scalar(
        "INSERT INTO pcprod.cognition_relationship \
         (tenant_id, product_id, relationship_type_key, lifecycle_status, \
          source_object_id, target_object_id, created_by) \
         VALUES ($1, $2, 'contains', 'draft', $3, $4, $5) RETURNING id",
    )
    .bind(tenant)
    .bind(product)
    .bind(source)
    .bind(target)
    .bind(creator)
    .fetch_one(pool)
    .await
    .unwrap()
}

#[allow(clippy::too_many_arguments)]
async fn seed_rel_revision(
    pool: &PgPool,
    tenant: Uuid,
    product: Uuid,
    relationship: Uuid,
    source: Uuid,
    source_rev: Uuid,
    target: Uuid,
    target_rev: Uuid,
    creator: Uuid,
) -> Uuid {
    sqlx::query_scalar(
        "INSERT INTO pcprod.relationship_revision \
         (tenant_id, product_id, relationship_id, revision_no, relationship_type_key, \
          directionality, source_object_id, source_object_revision_id, \
          target_object_id, target_object_revision_id, content_hash, created_by) \
         VALUES ($1, $2, $3, 1, 'contains', 'directed', $4, $5, $6, $7, $8, $9) RETURNING id",
    )
    .bind(tenant)
    .bind(product)
    .bind(relationship)
    .bind(source)
    .bind(source_rev)
    .bind(target)
    .bind(target_rev)
    .bind(format!("sha256:{}", Uuid::new_v4().simple()))
    .bind(creator)
    .fetch_one(pool)
    .await
    .unwrap()
}

/// 提案（status 可直接落 submitted：submit_anchor CHECK 要求严格提交后状态带
/// submitted_at，CASE 内联满足）。expected = 提交冻结的预期已发布 head 版本号
///（0 = 尚无已发布版本；发布门 CAS 依据，FIX-3）。
async fn seed_proposal(
    pool: &PgPool,
    tenant: Uuid,
    product: Uuid,
    status: &str,
    proposer_kind: &str,
    proposer: Uuid,
    expected: i64,
) -> Uuid {
    sqlx::query_scalar(
        "INSERT INTO pcprod.proposal \
         (tenant_id, product_id, title, rationale, origin_kind, governance_level, \
          expected_version_no, proposal_content_hash, status, proposer_kind, \
          created_by, submitted_at) \
         VALUES ($1, $2, 't', 'r', 'manual_input', 'L1', $7, $3, $4, $5, $6, \
                 CASE WHEN $4 = 'draft' THEN NULL ELSE now() END) \
         RETURNING id",
    )
    .bind(tenant)
    .bind(product)
    .bind(format!("h-{}", Uuid::new_v4().simple()))
    .bind(status)
    .bind(proposer_kind)
    .bind(proposer)
    .bind(expected)
    .fetch_one(pool)
    .await
    .unwrap()
}

async fn submit_proposal(pool: &PgPool, proposal: Uuid) {
    sqlx::query(
        "UPDATE pcprod.proposal SET status = 'submitted', submitted_at = now() WHERE id = $1",
    )
    .bind(proposal)
    .execute(pool)
    .await
    .unwrap();
}

/// 提交 + 建审批行 + 指定人类成员终态批准 + 提案推进到 approved（库层门最小
/// 通过路径；发布门要求提案自身处于 approved，FIX-3）。
async fn submit_and_approve(pool: &PgPool, proposal: Uuid, decider: Uuid) {
    submit_proposal(pool, proposal).await;
    sqlx::query(
        "INSERT INTO pcprod.approval_decision \
         (tenant_id, product_id, proposal_id, proposal_content_hash, expected_version_no) \
         SELECT tenant_id, product_id, id, proposal_content_hash, expected_version_no \
         FROM pcprod.proposal WHERE id = $1",
    )
    .bind(proposal)
    .execute(pool)
    .await
    .unwrap();
    sqlx::query(
        "UPDATE pcprod.approval_decision \
          SET status = 'approved', decided_by = $2, decided_at = now() \
          WHERE proposal_id = $1",
    )
    .bind(proposal)
    .bind(decider)
    .execute(pool)
    .await
    .unwrap();
    sqlx::query("UPDATE pcprod.proposal SET status = 'approved' WHERE id = $1")
        .bind(proposal)
        .execute(pool)
        .await
        .unwrap();
}

/// seed_version 返回 Result：发布门触发器（suspended/archived 拒绝）以 Err 暴露。
async fn seed_version(
    pool: &PgPool,
    tenant: Uuid,
    product: Uuid,
    version_no: i64,
    proposal: Uuid,
    publisher: Uuid,
) -> Result<Uuid, sqlx::Error> {
    sqlx::query_scalar(
        "INSERT INTO pcprod.cognition_version \
         (tenant_id, product_id, version_no, published_by, snapshot_hash, source_proposal_id) \
         VALUES ($1, $2, $3, $4, $5, $6) RETURNING id",
    )
    .bind(tenant)
    .bind(product)
    .bind(version_no)
    .bind(publisher)
    .bind(format!("snap-{}", Uuid::new_v4().simple()))
    .bind(proposal)
    .fetch_one(pool)
    .await
}

async fn add_version_object_member(
    pool: &PgPool,
    tenant: Uuid,
    product: Uuid,
    version: Uuid,
    object: Uuid,
    revision: Uuid,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "INSERT INTO pcprod.version_object_member \
         (tenant_id, product_id, version_id, object_id, object_revision_id) \
         VALUES ($1, $2, $3, $4, $5)",
    )
    .bind(tenant)
    .bind(product)
    .bind(version)
    .bind(object)
    .bind(revision)
    .execute(pool)
    .await
    .map(|_| ())
}

async fn add_version_rel_member(
    pool: &PgPool,
    tenant: Uuid,
    product: Uuid,
    version: Uuid,
    relationship: Uuid,
    revision: Uuid,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "INSERT INTO pcprod.version_relationship_member \
         (tenant_id, product_id, version_id, relationship_id, relationship_revision_id) \
         VALUES ($1, $2, $3, $4, $5)",
    )
    .bind(tenant)
    .bind(product)
    .bind(version)
    .bind(relationship)
    .bind(revision)
    .execute(pool)
    .await
    .map(|_| ())
}

/// `UPDATE core.product.status`（测试面直接落库；生命周期命令属应用层）。
async fn set_product_status(pool: &PgPool, product: Uuid, status: &str) {
    sqlx::query("UPDATE core.product SET status = $2 WHERE id = $1")
        .bind(product)
        .bind(status)
        .execute(pool)
        .await
        .unwrap();
}

// ────────────────────────────────────────────────────────────────────────
// 用例 1：schema 目录断言（A2/A3/A4/A9/A11）
// ────────────────────────────────────────────────────────────────────────

#[sqlx::test(migrations = "../../migrations")]
async fn pcprod_schema_catalog(pool: PgPool) {
    // A2：恰 19 表，名册精确匹配
    let tables: Vec<(String,)> = sqlx::query_as(
        "SELECT tablename FROM pg_tables WHERE schemaname = 'pcprod' ORDER BY tablename",
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    let names: Vec<String> = tables.into_iter().map(|r| r.0).collect();
    assert_eq!(
        names,
        [
            "approval_decision",
            "cognition_object",
            "cognition_relationship",
            "cognition_version",
            "document",
            "document_revision",
            "evidence_assessment",
            "object_revision",
            "object_revision_source",
            "proposal",
            "proposal_object_member",
            "proposal_relationship_member",
            "publication_receipt",
            "relationship_revision",
            "relationship_revision_source",
            "source_reference",
            "version_object_member",
            "version_relationship_member",
            "write_operation",
        ],
        "pcprod must contain exactly the 19-table WP-1 inventory"
    );
    assert!(
        !names.iter().any(|n| n.contains("object_document")),
        "no parallel object_document pair (F-01/A2)"
    );

    // A3：每表一条 (tenant_id, product_id) → core.product(tenant_id, id) 复合 FK
    let fk_tables: Vec<(String,)> = sqlx::query_as(
        "SELECT t.relname \
         FROM pg_constraint c \
         JOIN pg_class t ON c.conrelid = t.oid \
         JOIN pg_namespace n ON t.relnamespace = n.oid \
         JOIN pg_class p ON c.confrelid = p.oid \
         JOIN pg_namespace pn ON p.relnamespace = pn.oid \
         WHERE n.nspname = 'pcprod' AND pn.nspname = 'core' \
           AND p.relname = 'product' AND c.contype = 'f' \
           AND c.conkey = ARRAY[
               (SELECT attnum::smallint FROM pg_attribute \
                 WHERE attrelid = t.oid AND attname = 'tenant_id'), \
               (SELECT attnum::smallint FROM pg_attribute \
                 WHERE attrelid = t.oid AND attname = 'product_id')] \
           AND c.confkey = ARRAY[
               (SELECT attnum::smallint FROM pg_attribute \
                 WHERE attrelid = p.oid AND attname = 'tenant_id'), \
               (SELECT attnum::smallint FROM pg_attribute \
                 WHERE attrelid = p.oid AND attname = 'id')] \
         GROUP BY t.relname ORDER BY t.relname",
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(
        fk_tables.len(),
        19,
        "all 19 pcprod tables must carry the composite product owner FK"
    );

    // A4：索引全 B-tree（无 GIN/trigram/vector —— WP-3 范围）
    let non_btree: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM pg_index i \
         JOIN pg_class c ON i.indexrelid = c.oid \
         JOIN pg_namespace n ON c.relnamespace = n.oid \
         JOIN pg_am am ON c.relam = am.oid \
         WHERE n.nspname = 'pcprod' AND am.amname <> 'btree'",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(non_btree, 0, "no speculative GIN/trigram/vector indexes");

    // §15.6 关键索引在位
    for idx in [
        "uq_object_singleton",
        "idx_proposal_inbox",
        "idx_vom_object_reverse",
        "uq_version_source_proposal",
        "uq_receipt_proposal",
    ] {
        let n: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM pg_indexes WHERE schemaname = 'pcprod' AND indexname = $1",
        )
        .bind(idx)
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(n, 1, "index {idx} must exist (§15.6)");
    }

    // A9：document_revision 只有 Git 元数据，无正文列
    let doc_rev_cols: Vec<(String,)> = sqlx::query_as(
        "SELECT column_name FROM information_schema.columns \
         WHERE table_schema = 'pcprod' AND table_name = 'document_revision' \
         ORDER BY column_name",
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    let cols: Vec<String> = doc_rev_cols.into_iter().map(|r| r.0).collect();
    assert!(
        cols.contains(&"git_commit_sha".to_string())
            && cols.contains(&"canonical_path".to_string())
            && cols.contains(&"content_hash".to_string()),
        "document_revision pins exact Git commit/path/hash"
    );
    assert!(
        !cols.contains(&"content".to_string()),
        "Markdown body must NOT be stored in PostgreSQL (A9/P1-04)"
    );

    // cognition_version 无 status 列：发布行即终态不可变（A7/A8）
    let version_status: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM information_schema.columns \
         WHERE table_schema = 'pcprod' AND table_name = 'cognition_version' \
           AND column_name = 'status'",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(version_status, 0, "version rows are immutable by shape");

    // A11：SQLx 迁移账本推进到 0068（原取号 0067，因 #65 先行占用而顺移）
    let (max_version, n_migrations): (i64, i64) =
        sqlx::query_as("SELECT max(version)::bigint, count(*)::bigint FROM _sqlx_migrations")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(max_version, 68, "migration head must be 0068");
    assert_eq!(n_migrations, 68, "0001..0068 chain fully applied");
}

// ────────────────────────────────────────────────────────────────────────
// 用例 2：所有权 / 修订完整性负面 + 单例 + 身份锚（A5 + 边界）
// ────────────────────────────────────────────────────────────────────────

#[sqlx::test(migrations = "../../migrations")]
async fn pcprod_ownership_and_revision_negatives(pool: PgPool) {
    let tenant = seed_tenant(&pool, "a").await;
    let (_team, product) = seed_product(&pool, tenant, "prod-a", "normal").await;
    let tenant_b = seed_tenant(&pool, "b").await;
    let (_team_b, product_b) = seed_product(&pool, tenant_b, "prod-b", "normal").await;
    let human = seed_principal(&pool, "human").await;
    let service = seed_principal(&pool, "service").await;

    // 边界：无 project 锚即可建对象（原则 5：可选溯源、绝不要求 project_id）
    let obj = seed_object(&pool, tenant, product, "feature", human).await;
    let rev = seed_revision(&pool, tenant, product, obj, "human", human).await;

    // 可选溯源：同租户 origin project 可挂（provenance only，可空可回填）
    let project = seed_project(&pool, tenant, "origin").await;
    sqlx::query("UPDATE pcprod.cognition_object SET origin_project_id = $2 WHERE id = $1")
        .bind(obj)
        .bind(project)
        .execute(&pool)
        .await
        .unwrap();

    // 边界负面：跨租户 origin project 被复合 FK 拒绝
    let project_b = seed_project(&pool, tenant_b, "origin-b").await;
    let cross_origin = sqlx::query(
        "INSERT INTO pcprod.cognition_object \
         (tenant_id, product_id, object_type, object_key, display_name, \
          origin_project_id, created_by) \
         VALUES ($1, $2, 'feature', 'x1', 'x1', $3, $4)",
    )
    .bind(tenant) // 租户 A 的对象行
    .bind(product)
    .bind(project_b) // 租户 B 的 Project
    .bind(human)
    .execute(&pool)
    .await;
    assert!(
        cross_origin.is_err(),
        "cross-tenant origin project must violate composite FK"
    );

    // A5：跨租户 Product 引用拒绝（租户 B 行挂租户 A 的 Product）
    let cross_tenant = sqlx::query(
        "INSERT INTO pcprod.cognition_object \
         (tenant_id, product_id, object_type, object_key, display_name, created_by) \
         VALUES ($1, $2, 'feature', 'x2', 'x2', $3)",
    )
    .bind(tenant_b)
    .bind(product)
    .bind(human)
    .execute(&pool)
    .await;
    assert!(cross_tenant.is_err(), "cross-tenant product FK must reject");

    // A5：跨 Product 子引用拒绝（租户 B 修订行引用租户 A 的对象修订元组）
    let cross_product = sqlx::query(
        "INSERT INTO pcprod.object_revision \
         (tenant_id, product_id, object_id, revision_no, content_hash, \
          document_id, document_revision_id, creator_kind, created_by) \
         SELECT $1, $2, r.object_id, 1, 'h', r.document_id, r.document_revision_id, \
                'human', $4 \
         FROM pcprod.object_revision r WHERE r.id = $3",
    )
    .bind(tenant_b)
    .bind(product_b)
    .bind(rev)
    .bind(human)
    .execute(&pool)
    .await;
    assert!(
        cross_product.is_err(),
        "cross-product revision reference must violate composite FK"
    );

    // 对象本地修订号唯一
    let dup_no = sqlx::query(
        "INSERT INTO pcprod.object_revision \
         (tenant_id, product_id, object_id, revision_no, content_hash, \
          document_id, document_revision_id, creator_kind, created_by) \
         SELECT tenant_id, product_id, object_id, 1, 'h2', document_id, \
                document_revision_id, creator_kind, created_by \
         FROM pcprod.object_revision WHERE id = $1",
    )
    .bind(rev)
    .execute(&pool)
    .await;
    assert!(
        dup_no.is_err(),
        "duplicate object-local revision_no must reject"
    );

    // creator_kind 必须与 core.principal.kind 权威事实一致（caller flag 不得冒充）
    let svc_obj = seed_object(&pool, tenant, product, "page", human).await;
    let svc_rev = seed_revision(&pool, tenant, product, svc_obj, "service", service).await;
    let svc_lying = sqlx::query(
        "INSERT INTO pcprod.object_revision \
         (tenant_id, product_id, object_id, revision_no, content_hash, \
          document_id, document_revision_id, creator_kind, created_by) \
         SELECT tenant_id, product_id, $2, 2, 'h', document_id, \
                document_revision_id, 'human', created_by \
         FROM pcprod.object_revision WHERE id = $1",
    )
    .bind(svc_rev)
    .bind(svc_obj)
    .execute(&pool)
    .await;
    assert!(
        svc_lying.is_err(),
        "creator_kind 'human' must be rejected when principal is service (no caller-supplied flags)"
    );

    // 单例（§15.6）：product_profile 第二活跃实例拒绝；终态让位后可再建
    let _p1 = seed_object(&pool, tenant, product, "product_profile", human).await;
    let dup_singleton = sqlx::query(
        "INSERT INTO pcprod.cognition_object \
         (tenant_id, product_id, object_type, object_key, display_name, created_by) \
         VALUES ($1, $2, 'product_profile', 'p2', 'p2', $3)",
    )
    .bind(tenant)
    .bind(product)
    .bind(human)
    .execute(&pool)
    .await;
    assert!(dup_singleton.is_err(), "singleton slot must be exclusive");
    sqlx::query(
        "UPDATE pcprod.cognition_object SET lifecycle_status = 'deprecated', deprecated_at = now() \
          WHERE tenant_id = $1 AND product_id = $2 AND object_type = 'product_profile'",
    )
    .bind(tenant)
    .bind(product)
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO pcprod.cognition_object \
         (tenant_id, product_id, object_type, object_key, display_name, created_by) \
         VALUES ($1, $2, 'product_profile', 'p3', 'p3', $3)",
    )
    .bind(tenant)
    .bind(product)
    .bind(human)
    .execute(&pool)
    .await
    .expect("deprecated singleton frees the slot");

    // 对象生命周期：终态不可复活；superseded 必填承接对象；身份锚不可变
    let revived = sqlx::query(
        "UPDATE pcprod.cognition_object SET lifecycle_status = 'active' \
          WHERE tenant_id = $1 AND product_id = $2 AND object_type = 'product_profile' \
            AND lifecycle_status = 'deprecated'",
    )
    .bind(tenant)
    .bind(product)
    .execute(&pool)
    .await;
    assert!(revived.is_err(), "terminal object cannot revive");

    let m3 = seed_object(&pool, tenant, product, "feature_module", human).await;
    let sup = sqlx::query(
        "UPDATE pcprod.cognition_object SET lifecycle_status = 'superseded' WHERE id = $1",
    )
    .bind(m3)
    .execute(&pool)
    .await;
    assert!(sup.is_err(), "superseded requires superseded_by_id");

    let rekey =
        sqlx::query("UPDATE pcprod.cognition_object SET object_key = 'hijacked' WHERE id = $1")
            .bind(obj)
            .execute(&pool)
            .await;
    assert!(rekey.is_err(), "object identity anchors are immutable");

    // 非 identity 态删除被拒（§4.4 无清除路径）
    let del = sqlx::query("DELETE FROM pcprod.cognition_object WHERE id = $1")
        .bind(obj)
        .execute(&pool)
        .await;
    assert!(del.is_err(), "draft/active object deletion is forbidden");

    // 修订 append-only（A7）
    let touched =
        sqlx::query("UPDATE pcprod.object_revision SET change_summary = 'x' WHERE id = $1")
            .bind(rev)
            .execute(&pool)
            .await;
    assert!(touched.is_err(), "object_revision must be append-only");
}

// ────────────────────────────────────────────────────────────────────────
// 用例 3：版本成员精确性 / 端点闭合 / 发布门 / 不可变 / 归档可读（A5/A6/A7/A8）
// ────────────────────────────────────────────────────────────────────────

#[sqlx::test(migrations = "../../migrations")]
async fn pcprod_version_closure_and_publication_gate(pool: PgPool) {
    let tenant = seed_tenant(&pool, "v").await;
    let (team, product) = seed_product(&pool, tenant, "prod-v", "normal").await;
    let tenant_b = seed_tenant(&pool, "vb").await;
    let (team_b, product_b) = seed_product(&pool, tenant_b, "prod-vb", "normal").await;
    let human = seed_principal(&pool, "human").await;
    add_team_member(&pool, tenant, team, human).await;

    let obj1 = seed_object(&pool, tenant, product, "feature", human).await;
    let rev1 = seed_revision(&pool, tenant, product, obj1, "human", human).await;
    let obj2 = seed_object(&pool, tenant, product, "actor", human).await;
    let rev2 = seed_revision(&pool, tenant, product, obj2, "human", human).await;
    let rel = seed_relationship(&pool, tenant, product, obj1, obj2, human).await;
    let rel_rev =
        seed_rel_revision(&pool, tenant, product, rel, obj1, rev1, obj2, rev2, human).await;

    // 版本 1：提交 + 人类成员批准 + 发布；端点成员后置补齐（DEFERRED 闭合）
    let proposal = seed_proposal(&pool, tenant, product, "draft", "human", human, 0).await;
    submit_and_approve(&pool, proposal, human).await;
    let v1 = seed_version(&pool, tenant, product, 1, proposal, human)
        .await
        .unwrap();
    add_version_object_member(&pool, tenant, product, v1, obj1, rev1)
        .await
        .unwrap();
    add_version_object_member(&pool, tenant, product, v1, obj2, rev2)
        .await
        .unwrap();
    add_version_rel_member(&pool, tenant, product, v1, rel, rel_rev)
        .await
        .unwrap();

    // A6 负面：端点成员缺失的关系成员在提交点被闭合触发器拒绝
    let obj3 = seed_object(&pool, tenant, product, "scenario", human).await;
    let rev3 = seed_revision(&pool, tenant, product, obj3, "human", human).await;
    let rel2 = seed_relationship(&pool, tenant, product, obj1, obj3, human).await;
    let rel_rev2 =
        seed_rel_revision(&pool, tenant, product, rel2, obj1, rev1, obj3, rev3, human).await;

    // expected=1：发布门 CAS 依据当前 head（v1 已发布）
    let proposal2 = seed_proposal(&pool, tenant, product, "draft", "human", human, 1).await;
    submit_and_approve(&pool, proposal2, human).await;
    let v2 = seed_version(&pool, tenant, product, 2, proposal2, human)
        .await
        .unwrap();
    let broken = add_version_rel_member(&pool, tenant, product, v2, rel2, rel_rev2).await;
    assert!(
        broken.is_err(),
        "trg_vrm_closure must reject relationship member with endpoints missing"
    );
    // 补齐两端对象成员后同一关系成员可入库
    add_version_object_member(&pool, tenant, product, v2, obj1, rev1)
        .await
        .unwrap();
    add_version_object_member(&pool, tenant, product, v2, obj3, rev3)
        .await
        .unwrap();
    add_version_rel_member(&pool, tenant, product, v2, rel2, rel_rev2)
        .await
        .unwrap();

    // A5：跨 Product 版本成员拒绝（租户 B 版本行引用租户 A 的对象修订）。
    // 租户 B 自备人类成员走完整审批/发布门（FIX-3）。
    let human_b = seed_principal(&pool, "human").await;
    add_team_member(&pool, tenant_b, team_b, human_b).await;
    let proposal_b = seed_proposal(&pool, tenant_b, product_b, "draft", "human", human_b, 0).await;
    submit_and_approve(&pool, proposal_b, human_b).await;
    let v_b = seed_version(&pool, tenant_b, product_b, 1, proposal_b, human_b)
        .await
        .unwrap();
    let cross = add_version_object_member(&pool, tenant_b, product_b, v_b, obj1, rev1).await;
    assert!(
        cross.is_err(),
        "cross-product version member must be rejected"
    );

    // A5：错对象修订元组拒绝（member 声称 obj2 却带 obj3 的修订）
    let wrong_pin = sqlx::query(
        "INSERT INTO pcprod.version_object_member \
         (tenant_id, product_id, version_id, object_id, object_revision_id) \
         VALUES ($1, $2, $3, $4, $5)",
    )
    .bind(tenant)
    .bind(product)
    .bind(v2)
    .bind(obj2)
    .bind(rev3) // rev3 属于 obj3 —— (tenant,product,obj2,rev3) 无精确匹配
    .execute(&pool)
    .await;
    assert!(
        wrong_pin.is_err(),
        "member must pin a revision of its own object (exact-tuple FK)"
    );

    // §15.2：每提案至多一个成功版本（UNIQUE source_proposal_id；发布门 CAS 与
    // 该唯一键双重拒绝——expected=0 对当前 head=2 已属过期提案）
    let dup_version = seed_version(&pool, tenant, product, 3, proposal, human).await;
    assert!(
        dup_version.is_err(),
        "a second version for the same proposal must be rejected (publish gate + uq_version_source_proposal)"
    );

    // A7：版本/成员/回执不可变
    let touch_version =
        sqlx::query("UPDATE pcprod.cognition_version SET snapshot_hash = 'x' WHERE id = $1")
            .bind(v1)
            .execute(&pool)
            .await;
    assert!(touch_version.is_err(), "published version is immutable");
    let del_version = sqlx::query("DELETE FROM pcprod.cognition_version WHERE id = $1")
        .bind(v1)
        .execute(&pool)
        .await;
    assert!(del_version.is_err(), "published version cannot be deleted");
    let touch_member = sqlx::query(
        "UPDATE pcprod.version_object_member SET object_revision_id = object_revision_id \
          WHERE version_id = $1",
    )
    .bind(v1)
    .execute(&pool)
    .await;
    assert!(touch_member.is_err(), "version members are immutable");
    let del_member = sqlx::query("DELETE FROM pcprod.version_object_member WHERE version_id = $1")
        .bind(v1)
        .execute(&pool)
        .await;
    assert!(del_member.is_err(), "version members cannot be deleted");

    // 发布回执：唯一性 + 不可变
    sqlx::query(
        "INSERT INTO pcprod.publication_receipt \
         (tenant_id, product_id, proposal_id, idempotency_key, proposal_content_hash, \
          version_id, snapshot_hash, published_by) \
         SELECT p.tenant_id, p.product_id, p.id, $2, p.proposal_content_hash, \
                $3, v.snapshot_hash, $4 \
         FROM pcprod.proposal p \
         JOIN pcprod.cognition_version v \
           ON v.tenant_id = p.tenant_id AND v.product_id = p.product_id \
          AND v.source_proposal_id = p.id \
         WHERE p.id = $1",
    )
    .bind(proposal)
    .bind(format!("pcprod-publish:{}", proposal))
    .bind(v1)
    .bind(human)
    .execute(&pool)
    .await
    .unwrap();
    let dup_receipt = sqlx::query(
        "INSERT INTO pcprod.publication_receipt \
         (tenant_id, product_id, proposal_id, idempotency_key, proposal_content_hash, \
          version_id, snapshot_hash, published_by) \
         SELECT p.tenant_id, p.product_id, p.id, 'pcprod-publish:' || p.id::text, \
                p.proposal_content_hash, $2, v.snapshot_hash, $3 \
         FROM pcprod.proposal p \
         JOIN pcprod.cognition_version v \
           ON v.tenant_id = p.tenant_id AND v.product_id = p.product_id \
          AND v.source_proposal_id = p.id \
         WHERE p.id = $1",
    )
    .bind(proposal)
    .bind(v1)
    .bind(human)
    .execute(&pool)
    .await;
    assert!(dup_receipt.is_err(), "one receipt per proposal (§15.2)");
    let touch_receipt = sqlx::query(
        "UPDATE pcprod.publication_receipt SET snapshot_hash = 'x' WHERE proposal_id = $1",
    )
    .bind(proposal)
    .execute(&pool)
    .await;
    assert!(touch_receipt.is_err(), "receipt is append-only");

    // A8：suspended / archived 拒绝新版本；既有历史仍可读
    let proposal3 = seed_proposal(&pool, tenant, product, "draft", "human", human, 2).await;
    submit_proposal(&pool, proposal3).await;
    set_product_status(&pool, product, "suspended").await;
    let suspended = seed_version(&pool, tenant, product, 3, proposal3, human).await;
    assert!(suspended.is_err(), "suspended product must not publish");
    set_product_status(&pool, product, "archived").await;
    let archived = seed_version(&pool, tenant, product, 3, proposal3, human).await;
    assert!(archived.is_err(), "archived product must not publish");
    let history: (i64, i64) = sqlx::query_as(
        "SELECT count(*)::bigint, \
                count(*) FILTER (WHERE version_no = 2)::bigint \
         FROM pcprod.cognition_version \
         WHERE tenant_id = $1 AND product_id = $2",
    )
    .bind(tenant)
    .bind(product)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(
        history,
        (2, 1),
        "archived product history remains intact and readable"
    );

    // O-5/§4.4：Product 删除不得级联删除 PC 历史（NO ACTION FK）
    let del_product = sqlx::query("DELETE FROM core.product WHERE id = $1")
        .bind(product)
        .execute(&pool)
        .await;
    assert!(
        del_product.is_err(),
        "product delete must not cascade PC history"
    );
}

// ────────────────────────────────────────────────────────────────────────
// 用例 4：提案冻结 / 状态机 / 人类审批门 / 写账本（A7 + Permissions）
// ────────────────────────────────────────────────────────────────────────

#[sqlx::test(migrations = "../../migrations")]
async fn pcprod_proposal_approval_guards(pool: PgPool) {
    let tenant = seed_tenant(&pool, "g").await;
    let (team, product) = seed_product(&pool, tenant, "prod-g", "normal").await;
    let human = seed_principal(&pool, "human").await;
    let member = seed_principal(&pool, "human").await;
    let outsider = seed_principal(&pool, "human").await;
    let service = seed_principal(&pool, "service").await;
    add_team_member(&pool, tenant, team, member).await;

    // 提案人 kind 一致性：service 身份不得标 proposer_kind='human'
    let lying = sqlx::query(
        "INSERT INTO pcprod.proposal \
         (tenant_id, product_id, title, rationale, origin_kind, governance_level, \
          expected_version_no, proposal_content_hash, status, proposer_kind, created_by) \
         VALUES ($1, $2, 't', 'r', 'ai_agent', 'L1', 0, 'h0', 'draft', 'human', $3)",
    )
    .bind(tenant)
    .bind(product)
    .bind(service)
    .execute(&pool)
    .await;
    assert!(
        lying.is_err(),
        "proposer_kind must match core.principal.kind (no caller-supplied flags)"
    );

    // 成员锚定：draft 可增/改/删；submitted 后增/改/删全部冻结（A7/FIX-1）
    let p1 = seed_proposal(&pool, tenant, product, "draft", "human", human, 0).await;
    let obj = seed_object(&pool, tenant, product, "feature", human).await;
    let rev = seed_revision(&pool, tenant, product, obj, "human", human).await;
    sqlx::query(
        "INSERT INTO pcprod.proposal_object_member \
         (tenant_id, product_id, proposal_id, object_id, object_revision_id) \
         VALUES ($1, $2, $3, $4, $5)",
    )
    .bind(tenant)
    .bind(product)
    .bind(p1)
    .bind(obj)
    .bind(rev)
    .execute(&pool)
    .await
    .unwrap();
    // FIX-1 正例：draft 提案成员可删除（DELETE 以 OLD 为锚，不再被 NULL NEW 误拒）
    sqlx::query("DELETE FROM pcprod.proposal_object_member WHERE proposal_id = $1")
        .bind(p1)
        .execute(&pool)
        .await
        .expect("draft proposal member delete must succeed (FIX-1)");
    // 删除后仍处 draft，可重建成员
    sqlx::query(
        "INSERT INTO pcprod.proposal_object_member \
         (tenant_id, product_id, proposal_id, object_id, object_revision_id) \
         VALUES ($1, $2, $3, $4, $5)",
    )
    .bind(tenant)
    .bind(product)
    .bind(p1)
    .bind(obj)
    .bind(rev)
    .execute(&pool)
    .await
    .unwrap();
    submit_proposal(&pool, p1).await;
    let frozen_add = sqlx::query(
        "INSERT INTO pcprod.proposal_object_member \
         (tenant_id, product_id, proposal_id, object_id, object_revision_id) \
         SELECT tenant_id, product_id, proposal_id, object_id, object_revision_id \
         FROM pcprod.proposal_object_member WHERE proposal_id = $1",
    )
    .bind(p1)
    .execute(&pool)
    .await;
    assert!(
        frozen_add.is_err(),
        "submitted proposal member set is frozen (add)"
    );
    let frozen_del =
        sqlx::query("DELETE FROM pcprod.proposal_object_member WHERE proposal_id = $1")
            .bind(p1)
            .execute(&pool)
            .await;
    assert!(
        frozen_del.is_err(),
        "submitted proposal member set is frozen (delete)"
    );
    let frozen_upd = sqlx::query(
        "UPDATE pcprod.proposal_object_member SET object_revision_id = object_revision_id \
          WHERE proposal_id = $1",
    )
    .bind(p1)
    .execute(&pool)
    .await;
    assert!(
        frozen_upd.is_err(),
        "submitted proposal member set is frozen (update)"
    );
    let frozen_content = sqlx::query("UPDATE pcprod.proposal SET title = 'hijack' WHERE id = $1")
        .bind(p1)
        .execute(&pool)
        .await;
    assert!(
        frozen_content.is_err(),
        "submitted proposal content anchors frozen"
    );

    // 状态机（0034 allowlist 同款）：非法迁移拒绝；终态冻结
    let p2 = seed_proposal(&pool, tenant, product, "draft", "human", human, 0).await;
    let jump = sqlx::query("UPDATE pcprod.proposal SET status = 'applied' WHERE id = $1")
        .bind(p2)
        .execute(&pool)
        .await;
    assert!(jump.is_err(), "draft -> applied must be rejected");
    sqlx::query("UPDATE pcprod.proposal SET status = 'withdrawn' WHERE id = $1")
        .bind(p2)
        .execute(&pool)
        .await
        .unwrap();
    let resurrect = sqlx::query("UPDATE pcprod.proposal SET status = 'submitted' WHERE id = $1")
        .bind(p2)
        .execute(&pool)
        .await;
    assert!(resurrect.is_err(), "withdrawn is terminal");

    // 审批门：
    // 1) 草稿不可审批
    let p3 = seed_proposal(&pool, tenant, product, "draft", "human", human, 0).await;
    let draft_approval = sqlx::query(
        "INSERT INTO pcprod.approval_decision \
         (tenant_id, product_id, proposal_id, proposal_content_hash, expected_version_no) \
         SELECT tenant_id, product_id, id, proposal_content_hash, expected_version_no \
         FROM pcprod.proposal WHERE id = $1",
    )
    .bind(p3)
    .execute(&pool)
    .await;
    assert!(
        draft_approval.is_err(),
        "approval requires a submitted proposal"
    );
    submit_proposal(&pool, p3).await;

    // 2) 哈希漂移不可审批
    let bad_hash = sqlx::query(
        "INSERT INTO pcprod.approval_decision \
         (tenant_id, product_id, proposal_id, proposal_content_hash, expected_version_no) \
         VALUES ($1, $2, $3, 'drifted-hash', 0)",
    )
    .bind(tenant)
    .bind(product)
    .bind(p3)
    .execute(&pool)
    .await;
    assert!(bad_hash.is_err(), "approval must pin the submitted hash");

    // 2b) expected-version 漂移不可审批（§15.2：审批钉定 hash + expected version）
    let bad_expected = sqlx::query(
        "INSERT INTO pcprod.approval_decision \
         (tenant_id, product_id, proposal_id, proposal_content_hash, expected_version_no) \
         VALUES ($1, $2, $3, \
                 (SELECT proposal_content_hash FROM pcprod.proposal WHERE id = $3), 7)",
    )
    .bind(tenant)
    .bind(product)
    .bind(p3)
    .execute(&pool)
    .await;
    assert!(
        bad_expected.is_err(),
        "approval must pin the proposal expected_version_no"
    );

    // 3) 非 pending 起建拒绝；每提案恰一行
    let wrong_state = sqlx::query(
        "INSERT INTO pcprod.approval_decision \
         (tenant_id, product_id, proposal_id, proposal_content_hash, expected_version_no, \
          status, decided_by, decided_at) \
         SELECT tenant_id, product_id, id, proposal_content_hash, expected_version_no, \
                'approved', $2, now() FROM pcprod.proposal WHERE id = $1",
    )
    .bind(p3)
    .bind(member)
    .execute(&pool)
    .await;
    assert!(
        wrong_state.is_err(),
        "approval_decision must be created pending"
    );

    sqlx::query(
        "INSERT INTO pcprod.approval_decision \
         (tenant_id, product_id, proposal_id, proposal_content_hash, expected_version_no) \
         SELECT tenant_id, product_id, id, proposal_content_hash, expected_version_no \
         FROM pcprod.proposal WHERE id = $1",
    )
    .bind(p3)
    .execute(&pool)
    .await
    .unwrap();
    let second_row = sqlx::query(
        "INSERT INTO pcprod.approval_decision \
         (tenant_id, product_id, proposal_id, proposal_content_hash, expected_version_no) \
         SELECT tenant_id, product_id, id, proposal_content_hash, expected_version_no \
         FROM pcprod.proposal WHERE id = $1",
    )
    .bind(p3)
    .execute(&pool)
    .await;
    assert!(
        second_row.is_err(),
        "exactly one decision per proposal (§15.2)"
    );

    // 3b) FIX-2：pending 行不得在终态化前改写决策字段（保持 pending 的 UPDATE 拒绝）
    let pending_drift = sqlx::query(
        "UPDATE pcprod.approval_decision SET decision_reason = 'pre-drift' WHERE proposal_id = $1",
    )
    .bind(p3)
    .execute(&pool)
    .await;
    assert!(
        pending_drift.is_err(),
        "pending approval must not mutate decision fields before terminalizing"
    );

    // 4) 机器身份冒充人类 → 拒；非 Team 成员人类 → 拒（权威表核验）
    let svc_decide = sqlx::query(
        "UPDATE pcprod.approval_decision \
          SET status = 'approved', decided_by = $2, decided_at = now() WHERE proposal_id = $1",
    )
    .bind(p3)
    .bind(service)
    .execute(&pool)
    .await;
    assert!(svc_decide.is_err(), "service principal cannot approve");
    let outsider_decide = sqlx::query(
        "UPDATE pcprod.approval_decision \
          SET status = 'approved', decided_by = $2, decided_at = now() WHERE proposal_id = $1",
    )
    .bind(p3)
    .bind(outsider)
    .execute(&pool)
    .await;
    assert!(outsider_decide.is_err(), "non-member human cannot approve");

    // 5) Team 成员人类可批；单向；锚列不可变；append-only
    sqlx::query(
        "UPDATE pcprod.approval_decision \
          SET status = 'approved', decided_by = $2, decided_at = now() WHERE proposal_id = $1",
    )
    .bind(p3)
    .bind(member)
    .execute(&pool)
    .await
    .unwrap();
    let flip = sqlx::query(
        "UPDATE pcprod.approval_decision SET status = 'rejected' WHERE proposal_id = $1",
    )
    .bind(p3)
    .execute(&pool)
    .await;
    assert!(flip.is_err(), "decided approval is one-way");
    let reanchor = sqlx::query(
        "UPDATE pcprod.approval_decision SET proposal_content_hash = 'x' WHERE proposal_id = $1",
    )
    .bind(p3)
    .execute(&pool)
    .await;
    assert!(reanchor.is_err(), "approval anchors are immutable");

    // 5b) FIX-2：approved 终态整行冻结——保持 status 不变改写决策字段同样拒绝
    let hijack_decider =
        sqlx::query("UPDATE pcprod.approval_decision SET decided_by = $2 WHERE proposal_id = $1")
            .bind(p3)
            .bind(human)
            .execute(&pool)
            .await;
    assert!(
        hijack_decider.is_err(),
        "approved decision row is immutable (decided_by cannot be rewritten)"
    );
    let hijack_time = sqlx::query(
        "UPDATE pcprod.approval_decision SET decided_at = now() WHERE proposal_id = $1",
    )
    .bind(p3)
    .execute(&pool)
    .await;
    assert!(
        hijack_time.is_err(),
        "approved decision row is immutable (decided_at cannot be rewritten)"
    );
    let hijack_reason = sqlx::query(
        "UPDATE pcprod.approval_decision SET decision_reason = 'rewritten' WHERE proposal_id = $1",
    )
    .bind(p3)
    .execute(&pool)
    .await;
    assert!(
        hijack_reason.is_err(),
        "approved decision row is immutable (decision_reason cannot be rewritten)"
    );

    // 6) FIX-2：pending → rejected 合法；rejected 终态整行冻结、不可翻转为 approved
    let p4 = seed_proposal(&pool, tenant, product, "draft", "human", human, 0).await;
    submit_proposal(&pool, p4).await;
    sqlx::query(
        "INSERT INTO pcprod.approval_decision \
         (tenant_id, product_id, proposal_id, proposal_content_hash, expected_version_no) \
         SELECT tenant_id, product_id, id, proposal_content_hash, expected_version_no \
         FROM pcprod.proposal WHERE id = $1",
    )
    .bind(p4)
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query(
        "UPDATE pcprod.approval_decision \
          SET status = 'rejected', decided_by = $2, decided_at = now(), \
              decision_reason = 'out of scope' WHERE proposal_id = $1",
    )
    .bind(p4)
    .bind(member)
    .execute(&pool)
    .await
    .unwrap();
    let rewrite_rejected = sqlx::query(
        "UPDATE pcprod.approval_decision SET decision_reason = 'rewritten' WHERE proposal_id = $1",
    )
    .bind(p4)
    .execute(&pool)
    .await;
    assert!(
        rewrite_rejected.is_err(),
        "rejected terminal row is immutable (decision_reason)"
    );
    let flip_rejected = sqlx::query(
        "UPDATE pcprod.approval_decision SET status = 'approved' WHERE proposal_id = $1",
    )
    .bind(p4)
    .execute(&pool)
    .await;
    assert!(
        flip_rejected.is_err(),
        "rejected terminal row cannot flip to approved"
    );
    let del_decision = sqlx::query("DELETE FROM pcprod.approval_decision WHERE proposal_id = $1")
        .bind(p3)
        .execute(&pool)
        .await;
    assert!(del_decision.is_err(), "approval decision is append-only");

    // 写账本状态机：pending→git_committed→completed；终态不可回退；幂等键唯一
    let op_id = format!("op-{}", Uuid::new_v4().simple());
    let op: Uuid = sqlx::query_scalar(
        "INSERT INTO pcprod.write_operation \
         (tenant_id, product_id, operation_id, command, expected_content_hash, created_by) \
         VALUES ($1, $2, $3, 'pcprod_publish_version', 'h', $4) RETURNING id",
    )
    .bind(tenant)
    .bind(product)
    .bind(&op_id)
    .bind(human)
    .fetch_one(&pool)
    .await
    .unwrap();
    sqlx::query(
        "UPDATE pcprod.write_operation \
          SET status = 'git_committed', git_commit_sha = $2 WHERE id = $1",
    )
    .bind(op)
    .bind(format!("{:040x}", Uuid::new_v4().as_u128()))
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query("UPDATE pcprod.write_operation SET status = 'completed' WHERE id = $1")
        .bind(op)
        .execute(&pool)
        .await
        .unwrap();
    let rewound = sqlx::query("UPDATE pcprod.write_operation SET status = 'pending' WHERE id = $1")
        .bind(op)
        .execute(&pool)
        .await;
    assert!(rewound.is_err(), "completed write_operation is terminal");

    let dup_op = sqlx::query(
        "INSERT INTO pcprod.write_operation \
         (tenant_id, product_id, operation_id, command, expected_content_hash, created_by) \
         VALUES ($1, $2, $3, 'pcprod_publish_version', 'h', $4)",
    )
    .bind(tenant)
    .bind(product)
    .bind(&op_id)
    .bind(human)
    .execute(&pool)
    .await;
    assert!(
        dup_op.is_err(),
        "operation_id idempotency key must be unique"
    );
}

// ────────────────────────────────────────────────────────────────────────
// 用例 5：发布门完整化（FIX-3 / §3.4、§15.2、§6.1）——版本直插必须锚定
// 已批准提案 + 匹配审批行 + 人类 publisher；回执 publisher 同门
// ────────────────────────────────────────────────────────────────────────

#[sqlx::test(migrations = "../../migrations")]
async fn pcprod_version_publication_gate_requirements(pool: PgPool) {
    let tenant = seed_tenant(&pool, "pub").await;
    let (team, product) = seed_product(&pool, tenant, "prod-pub", "normal").await;
    let member = seed_principal(&pool, "human").await;
    let human = seed_principal(&pool, "human").await; // 人类但非 owning Team 成员
    let service = seed_principal(&pool, "service").await;
    add_team_member(&pool, tenant, team, member).await;

    // 合法提案基座：draft 内挂成员 → 提交 → 人类成员批准 → 提案 approved
    let obj = seed_object(&pool, tenant, product, "feature", human).await;
    let rev = seed_revision(&pool, tenant, product, obj, "human", human).await;
    let approved = seed_proposal(&pool, tenant, product, "draft", "human", human, 0).await;
    sqlx::query(
        "INSERT INTO pcprod.proposal_object_member \
         (tenant_id, product_id, proposal_id, object_id, object_revision_id) \
         VALUES ($1, $2, $3, $4, $5)",
    )
    .bind(tenant)
    .bind(product)
    .bind(approved)
    .bind(obj)
    .bind(rev)
    .execute(&pool)
    .await
    .unwrap();
    submit_and_approve(&pool, approved, member).await;

    // 1) 未审批 proposal（draft）创建 version：拒绝
    let draft_p = seed_proposal(&pool, tenant, product, "draft", "human", human, 0).await;
    let from_draft = seed_version(&pool, tenant, product, 1, draft_p, member).await;
    assert!(
        from_draft.is_err(),
        "unapproved (draft) proposal must not publish"
    );

    // 2) submitted 但尚未 approved 创建 version：拒绝
    let submitted_p = seed_proposal(&pool, tenant, product, "draft", "human", human, 0).await;
    submit_proposal(&pool, submitted_p).await;
    let from_submitted = seed_version(&pool, tenant, product, 1, submitted_p, member).await;
    assert!(
        from_submitted.is_err(),
        "submitted-but-unapproved proposal must not publish"
    );

    // 2b) 审批行已 approved 但提案自身未推进（仍 submitted）：仍拒绝——
    //     发布门核验提案自身状态，不止看审批行
    let stalled_p = seed_proposal(&pool, tenant, product, "draft", "human", human, 0).await;
    submit_proposal(&pool, stalled_p).await;
    sqlx::query(
        "INSERT INTO pcprod.approval_decision \
         (tenant_id, product_id, proposal_id, proposal_content_hash, expected_version_no) \
         SELECT tenant_id, product_id, id, proposal_content_hash, expected_version_no \
         FROM pcprod.proposal WHERE id = $1",
    )
    .bind(stalled_p)
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query(
        "UPDATE pcprod.approval_decision \
          SET status = 'approved', decided_by = $2, decided_at = now() WHERE proposal_id = $1",
    )
    .bind(stalled_p)
    .bind(member)
    .execute(&pool)
    .await
    .unwrap();
    let from_stalled = seed_version(&pool, tenant, product, 1, stalled_p, member).await;
    assert!(
        from_stalled.is_err(),
        "proposal itself must be advanced to approved, not just its approval row"
    );

    // 3) approval hash 与 proposal 冻结 hash 不一致：拒绝。该状态无法经任何
    //    授权写入路径构造（审批行创建时已核验一致且此后双向冻结），只能以
    //    未授权直改模拟损坏态——发布门作为纵深防御仍必须拒绝。测试按最小
    //    侵入构造：仅临时禁用提案内容锚触发器后直改，随即恢复。
    let hash_p = seed_proposal(&pool, tenant, product, "draft", "human", human, 0).await;
    submit_and_approve(&pool, hash_p, member).await;
    sqlx::query("ALTER TABLE pcprod.proposal DISABLE TRIGGER trg_proposal_anchors")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("UPDATE pcprod.proposal SET proposal_content_hash = 'corrupted' WHERE id = $1")
        .bind(hash_p)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("ALTER TABLE pcprod.proposal ENABLE TRIGGER trg_proposal_anchors")
        .execute(&pool)
        .await
        .unwrap();
    let hash_mismatch = seed_version(&pool, tenant, product, 1, hash_p, member).await;
    assert!(
        hash_mismatch.is_err(),
        "approval/proposal hash mismatch must not publish"
    );

    // 4) 非 human / service publisher：拒绝（head CAS 此时可通过，确保拒绝
    //    发生在 publisher 人类门）
    let svc_pub = seed_version(&pool, tenant, product, 1, approved, service).await;
    assert!(
        svc_pub.is_err(),
        "service principal must not be a publisher"
    );

    // 5) 不属于 owning Team 的人类：拒绝
    let outsider_pub = seed_version(&pool, tenant, product, 1, approved, human).await;
    assert!(
        outsider_pub.is_err(),
        "human outside the owning team must not publish"
    );

    // 6) owning Team active human member + 合法 approved proposal：成功
    let v1 = seed_version(&pool, tenant, product, 1, approved, member)
        .await
        .unwrap();

    // 7) expected version 与当前发布条件不匹配（过期提案）：拒绝——
    //    v1 已发布（head=1），期望 head=0 的提案不得再发布（CAS，§6.1/§15.2）
    let stale_p = seed_proposal(&pool, tenant, product, "draft", "human", human, 0).await;
    submit_and_approve(&pool, stale_p, member).await;
    let stale = seed_version(&pool, tenant, product, 2, stale_p, member).await;
    assert!(
        stale.is_err(),
        "stale expected_version_no must not publish (CAS)"
    );

    // 8) 回执 publisher 人类门（FIX-3 第 7 条纵深防御）：service 拒、成员过。
    //    除 publisher 外其余字段与 v1 逐字段一致（含 F-05 派生幂等键），确保
    //    拒绝确实发生在人类门而非关联一致性核验。
    let bad_receipt = sqlx::query(
        "INSERT INTO pcprod.publication_receipt \
         (tenant_id, product_id, proposal_id, idempotency_key, proposal_content_hash, \
          version_id, snapshot_hash, published_by) \
         SELECT p.tenant_id, p.product_id, p.id, 'pcprod-publish:' || p.id::text, \
                p.proposal_content_hash, $2, v.snapshot_hash, $3 \
         FROM pcprod.proposal p \
         JOIN pcprod.cognition_version v \
           ON v.tenant_id = p.tenant_id AND v.product_id = p.product_id \
          AND v.source_proposal_id = p.id \
         WHERE p.id = $1",
    )
    .bind(approved)
    .bind(v1)
    .bind(service)
    .execute(&pool)
    .await;
    assert!(
        bad_receipt.is_err(),
        "receipt publisher must be an active human team member"
    );
    sqlx::query(
        "INSERT INTO pcprod.publication_receipt \
         (tenant_id, product_id, proposal_id, idempotency_key, proposal_content_hash, \
          version_id, snapshot_hash, published_by) \
         SELECT p.tenant_id, p.product_id, p.id, 'pcprod-publish:' || p.id::text, \
                p.proposal_content_hash, $2, v.snapshot_hash, $3 \
         FROM pcprod.proposal p \
         JOIN pcprod.cognition_version v \
           ON v.tenant_id = p.tenant_id AND v.product_id = p.product_id \
          AND v.source_proposal_id = p.id \
         WHERE p.id = $1",
    )
    .bind(approved)
    .bind(v1)
    .bind(member)
    .execute(&pool)
    .await
    .expect("active human team member may be the receipt publisher");
}

// ────────────────────────────────────────────────────────────────────────
// 用例 6：写账本状态机全矩阵（FIX-4 / §15.7）
// ────────────────────────────────────────────────────────────────────────

async fn seed_write_op(pool: &PgPool, tenant: Uuid, product: Uuid, creator: Uuid) -> Uuid {
    // request_fingerprint 按中央设计 §15.7 在预留时即写入（F-06 身份锚）。
    sqlx::query_scalar(
        "INSERT INTO pcprod.write_operation \
         (tenant_id, product_id, operation_id, command, expected_content_hash, \
          request_fingerprint, created_by) \
         VALUES ($1, $2, $3, 'pcprod_commit_object_revision', 'h', $5, $4) RETURNING id",
    )
    .bind(tenant)
    .bind(product)
    .bind(format!("op-{}", Uuid::new_v4().simple()))
    .bind(creator)
    .bind(format!("fp-{}", Uuid::new_v4().simple()))
    .fetch_one(pool)
    .await
    .unwrap()
}

async fn set_write_op_status(pool: &PgPool, op: Uuid, status: &str) -> Result<(), sqlx::Error> {
    sqlx::query("UPDATE pcprod.write_operation SET status = $2 WHERE id = $1")
        .bind(op)
        .bind(status)
        .execute(pool)
        .await
        .map(|_| ())
}

#[sqlx::test(migrations = "../../migrations")]
async fn pcprod_write_operation_state_machine(pool: PgPool) {
    let tenant = seed_tenant(&pool, "w").await;
    let (_team, product) = seed_product(&pool, tenant, "prod-w", "normal").await;
    let human = seed_principal(&pool, "human").await;

    // 1) pending → git_committed 成功；2) git_committed → completed 成功
    let op_ok = seed_write_op(&pool, tenant, product, human).await;
    set_write_op_status(&pool, op_ok, "git_committed")
        .await
        .unwrap();
    set_write_op_status(&pool, op_ok, "completed")
        .await
        .unwrap();
    // 10) completed 终态整行冻结：同状态下改字段同样拒绝
    let touch_completed =
        sqlx::query("UPDATE pcprod.write_operation SET last_error = 'x' WHERE id = $1")
            .bind(op_ok)
            .execute(&pool)
            .await;
    assert!(
        touch_completed.is_err(),
        "completed write_operation row is immutable"
    );

    // 7) pending → completed 直达拒绝
    let op_jump = seed_write_op(&pool, tenant, product, human).await;
    let jump = set_write_op_status(&pool, op_jump, "completed").await;
    assert!(jump.is_err(), "pending -> completed must be rejected");

    // 8) git_committed → pending 回退拒绝；5) git_committed → failed 成功；
    // 9) failed 终态整行冻结
    let op_rewind = seed_write_op(&pool, tenant, product, human).await;
    set_write_op_status(&pool, op_rewind, "git_committed")
        .await
        .unwrap();
    let rewind = set_write_op_status(&pool, op_rewind, "pending").await;
    assert!(rewind.is_err(), "git_committed -> pending must be rejected");
    set_write_op_status(&pool, op_rewind, "failed")
        .await
        .unwrap();
    let touch_failed =
        sqlx::query("UPDATE pcprod.write_operation SET last_error = 'x' WHERE id = $1")
            .bind(op_rewind)
            .execute(&pool)
            .await;
    assert!(
        touch_failed.is_err(),
        "failed write_operation row is immutable"
    );

    // 3) pending → failed 成功
    let op_fail = seed_write_op(&pool, tenant, product, human).await;
    set_write_op_status(&pool, op_fail, "failed").await.unwrap();

    // 4) pending → abandoned 成功；11) abandoned 终态整行冻结
    let op_abandon = seed_write_op(&pool, tenant, product, human).await;
    set_write_op_status(&pool, op_abandon, "abandoned")
        .await
        .unwrap();
    let touch_abandoned =
        sqlx::query("UPDATE pcprod.write_operation SET last_error = 'x' WHERE id = $1")
            .bind(op_abandon)
            .execute(&pool)
            .await;
    assert!(
        touch_abandoned.is_err(),
        "abandoned write_operation row is immutable"
    );

    // 6) git_committed → abandoned 成功
    let op_give_up = seed_write_op(&pool, tenant, product, human).await;
    set_write_op_status(&pool, op_give_up, "git_committed")
        .await
        .unwrap();
    set_write_op_status(&pool, op_give_up, "abandoned")
        .await
        .unwrap();
}

// ────────────────────────────────────────────────────────────────────────
// 用例 7：发布回执关联真实性（F-05 / §15.2）——拼接 / 篡改一律拒绝
// ────────────────────────────────────────────────────────────────────────

#[sqlx::test(migrations = "../../migrations")]
async fn pcprod_receipt_association_authenticity(pool: PgPool) {
    let tenant = seed_tenant(&pool, "rc").await;
    let (team, product) = seed_product(&pool, tenant, "prod-rc", "normal").await;
    let member = seed_principal(&pool, "human").await;
    let member2 = seed_principal(&pool, "human").await; // 同队另一名有效人类成员
    add_team_member(&pool, tenant, team, member).await;
    add_team_member(&pool, tenant, team, member2).await;

    // 两个已批准提案各发布一版（v1 / v2），作为正负样本素材
    let p1 = seed_proposal(&pool, tenant, product, "draft", "human", member, 0).await;
    submit_and_approve(&pool, p1, member).await;
    let v1 = seed_version(&pool, tenant, product, 1, p1, member)
        .await
        .unwrap();
    let p2 = seed_proposal(&pool, tenant, product, "draft", "human", member, 1).await;
    submit_and_approve(&pool, p2, member).await;
    let v2 = seed_version(&pool, tenant, product, 2, p2, member)
        .await
        .unwrap();

    // 正例：与 v1 逐字段一致 + 派生幂等键的正确回执通过
    sqlx::query(
        "INSERT INTO pcprod.publication_receipt \
         (tenant_id, product_id, proposal_id, idempotency_key, proposal_content_hash, \
          version_id, snapshot_hash, published_by) \
         SELECT p.tenant_id, p.product_id, p.id, 'pcprod-publish:' || p.id::text, \
                p.proposal_content_hash, $2, v.snapshot_hash, $3 \
         FROM pcprod.proposal p \
         JOIN pcprod.cognition_version v \
           ON v.tenant_id = p.tenant_id AND v.product_id = p.product_id \
          AND v.source_proposal_id = p.id \
         WHERE p.id = $1",
    )
    .bind(p1)
    .bind(v1)
    .bind(member)
    .execute(&pool)
    .await
    .expect("a field-exact receipt for the published version must pass (F-05)");

    // F-05 负例 1：跨提案拼接——回执声称属于 p2，却指向 p1 的 v1（其余字段
    // 均按各自真实值填齐，确保拒绝发生在 proposal_id 绑定核验）
    let splice = sqlx::query(
        "INSERT INTO pcprod.publication_receipt \
         (tenant_id, product_id, proposal_id, idempotency_key, proposal_content_hash, \
          version_id, snapshot_hash, published_by) \
         SELECT $1, $2, $3, 'pcprod-publish:' || $3::text, p2.proposal_content_hash, \
                $4, v.snapshot_hash, $5 \
         FROM pcprod.proposal p2, pcprod.cognition_version v \
         WHERE p2.id = $3 AND v.id = $4",
    )
    .bind(tenant)
    .bind(product)
    .bind(p2)
    .bind(v1)
    .bind(member)
    .execute(&pool)
    .await;
    assert!(
        splice.is_err(),
        "receipt proposal_id must equal version.source_proposal_id (F-05 splice)"
    );

    // F-05 负例 2：snapshot_hash 与 Version 不一致
    let bad_snap = sqlx::query(
        "INSERT INTO pcprod.publication_receipt \
         (tenant_id, product_id, proposal_id, idempotency_key, proposal_content_hash, \
          version_id, snapshot_hash, published_by) \
         SELECT p.tenant_id, p.product_id, p.id, 'pcprod-publish:' || p.id::text, \
                p.proposal_content_hash, $2, 'forged-snap', $3 \
         FROM pcprod.proposal p WHERE p.id = $1",
    )
    .bind(p2)
    .bind(v2)
    .bind(member)
    .execute(&pool)
    .await;
    assert!(
        bad_snap.is_err(),
        "receipt snapshot_hash must match version.snapshot_hash (F-05)"
    );

    // F-05 负例 3：published_by 与 Version 发布者不一致（member2 同为有效
    // 人类成员——证明拒绝来自发布者绑定而非人类门）
    let bad_pub = sqlx::query(
        "INSERT INTO pcprod.publication_receipt \
         (tenant_id, product_id, proposal_id, idempotency_key, proposal_content_hash, \
          version_id, snapshot_hash, published_by) \
         SELECT p.tenant_id, p.product_id, p.id, 'pcprod-publish:' || p.id::text, \
                p.proposal_content_hash, $2, v.snapshot_hash, $3 \
         FROM pcprod.proposal p, pcprod.cognition_version v \
         WHERE p.id = $1 AND v.id = $2",
    )
    .bind(p2)
    .bind(v2)
    .bind(member2)
    .execute(&pool)
    .await;
    assert!(
        bad_pub.is_err(),
        "receipt published_by must match version.published_by (F-05 binding)"
    );

    // F-05 负例 4：proposal_content_hash 与提案冻结哈希不一致
    let bad_hash = sqlx::query(
        "INSERT INTO pcprod.publication_receipt \
         (tenant_id, product_id, proposal_id, idempotency_key, proposal_content_hash, \
          version_id, snapshot_hash, published_by) \
         SELECT p.tenant_id, p.product_id, p.id, 'pcprod-publish:' || p.id::text, \
                'drifted-hash', $2, v.snapshot_hash, $3 \
         FROM pcprod.proposal p, pcprod.cognition_version v \
         WHERE p.id = $1 AND v.id = $2",
    )
    .bind(p2)
    .bind(v2)
    .bind(member)
    .execute(&pool)
    .await;
    assert!(
        bad_hash.is_err(),
        "receipt proposal_content_hash must match the frozen proposal hash (F-05)"
    );

    // F-05 负例 5：幂等键不自选——非派生格式一律拒绝（§15.2 caller 不可自选）
    let bad_key = sqlx::query(
        "INSERT INTO pcprod.publication_receipt \
         (tenant_id, product_id, proposal_id, idempotency_key, proposal_content_hash, \
          version_id, snapshot_hash, published_by) \
         SELECT p.tenant_id, p.product_id, p.id, 'rcpt-manual-key', \
                p.proposal_content_hash, $2, v.snapshot_hash, $3 \
         FROM pcprod.proposal p, pcprod.cognition_version v \
         WHERE p.id = $1 AND v.id = $2",
    )
    .bind(p2)
    .bind(v2)
    .bind(member)
    .execute(&pool)
    .await;
    assert!(
        bad_key.is_err(),
        "idempotency key must be server-derived pcprod-publish:{{proposal_id}} (F-05)"
    );

    // F-05 负例 6：跨 Product 拼接——回执行落在租户 B 的 Product 上却引用
    // 租户 A 的版本（同行查找 + 复合 FK 双重不可达）
    let tenant_b = seed_tenant(&pool, "rcb").await;
    let (_team_b, product_b) = seed_product(&pool, tenant_b, "prod-rcb", "normal").await;
    let cross_product = sqlx::query(
        "INSERT INTO pcprod.publication_receipt \
         (tenant_id, product_id, proposal_id, idempotency_key, proposal_content_hash, \
          version_id, snapshot_hash, published_by) \
         VALUES ($1, $2, $3, 'pcprod-publish:' || $3::text, 'h', $4, 'snap', $5)",
    )
    .bind(tenant_b)
    .bind(product_b)
    .bind(Uuid::new_v4())
    .bind(v1)
    .bind(member)
    .execute(&pool)
    .await;
    assert!(
        cross_product.is_err(),
        "cross-product receipt reference must be rejected (F-05)"
    );

    // 正例 2：p2 / v2 的逐字段一致回执通过
    sqlx::query(
        "INSERT INTO pcprod.publication_receipt \
         (tenant_id, product_id, proposal_id, idempotency_key, proposal_content_hash, \
          version_id, snapshot_hash, published_by) \
         SELECT p.tenant_id, p.product_id, p.id, 'pcprod-publish:' || p.id::text, \
                p.proposal_content_hash, $2, v.snapshot_hash, $3 \
         FROM pcprod.proposal p \
         JOIN pcprod.cognition_version v \
           ON v.tenant_id = p.tenant_id AND v.product_id = p.product_id \
          AND v.source_proposal_id = p.id \
         WHERE p.id = $1",
    )
    .bind(p2)
    .bind(v2)
    .bind(member)
    .execute(&pool)
    .await
    .expect("a field-exact receipt for p2/v2 must pass (F-05)");
}

// ────────────────────────────────────────────────────────────────────────
// 用例 8：write_operation 身份锚不可变（F-06）——pending / git_committed
// 全阶段篡改拒绝，状态机进度/结果列放行
// ────────────────────────────────────────────────────────────────────────

#[sqlx::test(migrations = "../../migrations")]
async fn pcprod_write_operation_identity_anchors(pool: PgPool) {
    let tenant = seed_tenant(&pool, "wa").await;
    let (_team, product) = seed_product(&pool, tenant, "prod-wa", "normal").await;
    let tenant_b = seed_tenant(&pool, "wab").await;
    let (_team_b, product_b) = seed_product(&pool, tenant_b, "prod-wab", "normal").await;
    let human = seed_principal(&pool, "human").await;
    let human2 = seed_principal(&pool, "human").await;

    let op = seed_write_op(&pool, tenant, product, human).await;

    // pending 阶段：文本型身份锚逐一篡改拒绝（F-06）
    for (col, value) in [
        ("operation_id", "hijacked-op"),
        ("command", "pcprod_publish_version"),
        ("expected_content_hash", "evil-hash"),
        ("request_fingerprint", "evil-fp"),
    ] {
        let res = sqlx::query(&format!(
            "UPDATE pcprod.write_operation SET {col} = $1 WHERE id = $2"
        ))
        .bind(value)
        .bind(op)
        .execute(&pool)
        .await;
        assert!(
            res.is_err(),
            "{col} identity anchor must be immutable (F-06)"
        );
    }

    // pending 阶段：创建者 / 时间锚 / 主键 / 所有权锚篡改拒绝（F-06）
    let tamper_creator =
        sqlx::query("UPDATE pcprod.write_operation SET created_by = $2 WHERE id = $1")
            .bind(op)
            .bind(human2)
            .execute(&pool)
            .await;
    assert!(
        tamper_creator.is_err(),
        "created_by anchor must be immutable (F-06)"
    );
    let tamper_created_at =
        sqlx::query("UPDATE pcprod.write_operation SET created_at = now() WHERE id = $1")
            .bind(op)
            .execute(&pool)
            .await;
    assert!(
        tamper_created_at.is_err(),
        "created_at anchor must be immutable (F-06)"
    );
    let tamper_id =
        sqlx::query("UPDATE pcprod.write_operation SET id = gen_random_uuid() WHERE id = $1")
            .bind(op)
            .execute(&pool)
            .await;
    assert!(tamper_id.is_err(), "row id anchor must be immutable (F-06)");
    let tamper_tenant =
        sqlx::query("UPDATE pcprod.write_operation SET tenant_id = $2 WHERE id = $1")
            .bind(op)
            .bind(tenant_b)
            .execute(&pool)
            .await;
    assert!(
        tamper_tenant.is_err(),
        "tenant_id anchor must be immutable (F-06)"
    );
    let tamper_product =
        sqlx::query("UPDATE pcprod.write_operation SET product_id = $2 WHERE id = $1")
            .bind(op)
            .bind(product_b)
            .execute(&pool)
            .await;
    assert!(
        tamper_product.is_err(),
        "product_id anchor must be immutable (F-06)"
    );

    // 合法进度回填（同状态）：last_error / retry_count / git_commit_sha 放行
    sqlx::query(
        "UPDATE pcprod.write_operation \
          SET last_error = 'transient', retry_count = retry_count + 1 WHERE id = $1",
    )
    .bind(op)
    .execute(&pool)
    .await
    .expect("progress columns may be backfilled in the same state (F-06)");
    sqlx::query("UPDATE pcprod.write_operation SET git_commit_sha = $2 WHERE id = $1")
        .bind(op)
        .bind(format!("{:040x}", Uuid::new_v4().as_u128()))
        .execute(&pool)
        .await
        .expect("git_commit_sha may be backfilled before transition (F-06)");

    // 合法结果指针：object_revision_id 指向精确修订放行
    let obj = seed_object(&pool, tenant, product, "feature", human).await;
    let rev = seed_revision(&pool, tenant, product, obj, "human", human).await;
    sqlx::query("UPDATE pcprod.write_operation SET object_revision_id = $2 WHERE id = $1")
        .bind(op)
        .bind(rev)
        .execute(&pool)
        .await
        .expect("result pointer columns may be set per state machine (F-06)");

    // 合法状态迁移：pending → git_committed
    set_write_op_status(&pool, op, "git_committed")
        .await
        .unwrap();

    // git_committed 阶段身份锚篡改仍拒绝（F-06 全阶段）
    let tamper_fp_later =
        sqlx::query("UPDATE pcprod.write_operation SET request_fingerprint = $2 WHERE id = $1")
            .bind(op)
            .bind("rotated-fp")
            .execute(&pool)
            .await;
    assert!(
        tamper_fp_later.is_err(),
        "request_fingerprint anchor must be immutable at git_committed too (F-06)"
    );

    // 完成正路径 + 终态行冻结（状态机与身份锚双重保障）
    set_write_op_status(&pool, op, "completed").await.unwrap();
    let touch_terminal =
        sqlx::query("UPDATE pcprod.write_operation SET last_error = 'x' WHERE id = $1")
            .bind(op)
            .execute(&pool)
            .await;
    assert!(
        touch_terminal.is_err(),
        "completed write_operation remains row-frozen (FIX-4)"
    );

    // F-16：账本行只能以 pending 预留——直插伪终态/中间态一律拒绝
    for status in ["git_committed", "completed", "failed", "abandoned"] {
        let forged = sqlx::query(&format!(
            "INSERT INTO pcprod.write_operation \
             (tenant_id, product_id, operation_id, command, expected_content_hash, status) \
             VALUES ($1, $2, $3, 'pcprod_commit_object_revision', 'h', '{status}')"
        ))
        .bind(tenant)
        .bind(product)
        .bind(format!("forged-op-{}-{}", status, Uuid::new_v4().simple()))
        .execute(&pool)
        .await;
        assert!(
            forged.is_err(),
            "write_operation must not be inserted as '{status}' (F-16 reservation gate)"
        );
    }
    sqlx::query(
        "INSERT INTO pcprod.write_operation \
         (tenant_id, product_id, operation_id, command, expected_content_hash, \
          request_fingerprint, created_by) \
         VALUES ($1, $2, $3, 'pcprod_commit_object_revision', 'h', $5, $4)",
    )
    .bind(tenant)
    .bind(product)
    .bind(format!("pending-ok-{}", Uuid::new_v4().simple()))
    .bind(human)
    .bind(format!("fp-{}", Uuid::new_v4().simple()))
    .execute(&pool)
    .await
    .expect("a pending reservation is the only legal insert path (F-16)");
}

// ────────────────────────────────────────────────────────────────────────
// 用例 9：审批初始状态与提案一致性（F-08）——INSERT 决策字段必须全 NULL；
// 终态化时提案必须仍处 submitted 且锚一致
// ────────────────────────────────────────────────────────────────────────

#[sqlx::test(migrations = "../../migrations")]
async fn pcprod_approval_initial_state_and_proposal_binding(pool: PgPool) {
    let tenant = seed_tenant(&pool, "ab").await;
    let (team, product) = seed_product(&pool, tenant, "prod-ab", "normal").await;
    let member = seed_principal(&pool, "human").await;
    add_team_member(&pool, tenant, team, member).await;

    let p1 = seed_proposal(&pool, tenant, product, "draft", "human", member, 0).await;
    submit_proposal(&pool, p1).await;

    // F-08 负例：pending 起建即带 decided_by / decided_at / decision_reason 拒绝
    let preset_decider = sqlx::query(
        "INSERT INTO pcprod.approval_decision \
         (tenant_id, product_id, proposal_id, proposal_content_hash, expected_version_no, \
          decided_by) \
         SELECT tenant_id, product_id, id, proposal_content_hash, expected_version_no, \
                $2 FROM pcprod.proposal WHERE id = $1",
    )
    .bind(p1)
    .bind(member)
    .execute(&pool)
    .await;
    assert!(
        preset_decider.is_err(),
        "pending approval must not carry decided_by at INSERT (F-08)"
    );
    let preset_time = sqlx::query(
        "INSERT INTO pcprod.approval_decision \
         (tenant_id, product_id, proposal_id, proposal_content_hash, expected_version_no, \
          decided_at) \
         SELECT tenant_id, product_id, id, proposal_content_hash, expected_version_no, \
                now() FROM pcprod.proposal WHERE id = $1",
    )
    .bind(p1)
    .execute(&pool)
    .await;
    assert!(
        preset_time.is_err(),
        "pending approval must not carry decided_at at INSERT (F-08)"
    );
    let preset_reason = sqlx::query(
        "INSERT INTO pcprod.approval_decision \
         (tenant_id, product_id, proposal_id, proposal_content_hash, expected_version_no, \
          decision_reason) \
         SELECT tenant_id, product_id, id, proposal_content_hash, expected_version_no, \
                'pre-written' FROM pcprod.proposal WHERE id = $1",
    )
    .bind(p1)
    .execute(&pool)
    .await;
    assert!(
        preset_reason.is_err(),
        "pending approval must not carry decision_reason at INSERT (F-08)"
    );

    // 干净 pending 行建行成功
    sqlx::query(
        "INSERT INTO pcprod.approval_decision \
         (tenant_id, product_id, proposal_id, proposal_content_hash, expected_version_no) \
         SELECT tenant_id, product_id, id, proposal_content_hash, expected_version_no \
         FROM pcprod.proposal WHERE id = $1",
    )
    .bind(p1)
    .execute(&pool)
    .await
    .unwrap();

    // F-08 负例：提案 withdraw 后终态化拒绝（不得对非 submitted 提案作出决定）
    sqlx::query("UPDATE pcprod.proposal SET status = 'withdrawn' WHERE id = $1")
        .bind(p1)
        .execute(&pool)
        .await
        .unwrap();
    let decide_withdrawn = sqlx::query(
        "UPDATE pcprod.approval_decision \
          SET status = 'approved', decided_by = $2, decided_at = now() WHERE proposal_id = $1",
    )
    .bind(p1)
    .bind(member)
    .execute(&pool)
    .await;
    assert!(
        decide_withdrawn.is_err(),
        "a decision requires the proposal to still be submitted (F-08, withdrawn)"
    );

    // F-08 负例：提案 expire 后终态化同样拒绝
    let p2 = seed_proposal(&pool, tenant, product, "draft", "human", member, 0).await;
    submit_proposal(&pool, p2).await;
    sqlx::query(
        "INSERT INTO pcprod.approval_decision \
         (tenant_id, product_id, proposal_id, proposal_content_hash, expected_version_no) \
         SELECT tenant_id, product_id, id, proposal_content_hash, expected_version_no \
         FROM pcprod.proposal WHERE id = $1",
    )
    .bind(p2)
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query("UPDATE pcprod.proposal SET status = 'expired' WHERE id = $1")
        .bind(p2)
        .execute(&pool)
        .await
        .unwrap();
    let decide_expired = sqlx::query(
        "UPDATE pcprod.approval_decision \
          SET status = 'rejected', decided_by = $2, decided_at = now() WHERE proposal_id = $1",
    )
    .bind(p2)
    .bind(member)
    .execute(&pool)
    .await;
    assert!(
        decide_expired.is_err(),
        "a decision requires the proposal to still be submitted (F-08, expired)"
    );

    // 正例：提案仍处 submitted 时终态化通过（复核通过后提案再推进 approved）
    let p3 = seed_proposal(&pool, tenant, product, "draft", "human", member, 0).await;
    submit_proposal(&pool, p3).await;
    sqlx::query(
        "INSERT INTO pcprod.approval_decision \
         (tenant_id, product_id, proposal_id, proposal_content_hash, expected_version_no) \
         SELECT tenant_id, product_id, id, proposal_content_hash, expected_version_no \
         FROM pcprod.proposal WHERE id = $1",
    )
    .bind(p3)
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query(
        "UPDATE pcprod.approval_decision \
          SET status = 'approved', decided_by = $2, decided_at = now() WHERE proposal_id = $1",
    )
    .bind(p3)
    .bind(member)
    .execute(&pool)
    .await
    .expect("terminalizing while the proposal is still submitted must pass (F-08)");
    sqlx::query("UPDATE pcprod.proposal SET status = 'approved' WHERE id = $1")
        .bind(p3)
        .execute(&pool)
        .await
        .unwrap();
}

// ────────────────────────────────────────────────────────────────────────
// 用例 10：身份锚与历史锚强化（F-09 / F-10 / F-11 / F-12）
// ────────────────────────────────────────────────────────────────────────

#[sqlx::test(migrations = "../../migrations")]
async fn pcprod_identity_and_history_anchor_hardening(pool: PgPool) {
    let tenant = seed_tenant(&pool, "ih").await;
    let (_team, product) = seed_product(&pool, tenant, "prod-ih", "normal").await;
    let human = seed_principal(&pool, "human").await;
    let human2 = seed_principal(&pool, "human").await;
    let service = seed_principal(&pool, "service").await;

    // F-09：draft 提案改写 proposer_kind 冒充人类提案人拒绝（UPDATE 双向核验）
    let p_svc = seed_proposal(&pool, tenant, product, "draft", "service", service, 0).await;
    let kind_flip = sqlx::query("UPDATE pcprod.proposal SET proposer_kind = 'human' WHERE id = $1")
        .bind(p_svc)
        .execute(&pool)
        .await;
    assert!(
        kind_flip.is_err(),
        "draft proposer_kind flip to 'human' must be rejected (F-09)"
    );
    // 正例：draft 内改标题仍合法（内容锚仅提交后冻结）
    sqlx::query("UPDATE pcprod.proposal SET title = 'revised-in-draft' WHERE id = $1")
        .bind(p_svc)
        .execute(&pool)
        .await
        .expect("draft content edits remain legal");

    // F-10：提案创建事实锚与提交时点锚不可篡改
    let p_a = seed_proposal(&pool, tenant, product, "draft", "human", human, 0).await;
    submit_proposal(&pool, p_a).await;
    let tamper_submitted_at =
        sqlx::query("UPDATE pcprod.proposal SET submitted_at = now() WHERE id = $1")
            .bind(p_a)
            .execute(&pool)
            .await;
    assert!(
        tamper_submitted_at.is_err(),
        "submitted_at anchor is immutable once set (F-10)"
    );
    let tamper_created_at =
        sqlx::query("UPDATE pcprod.proposal SET created_at = now() WHERE id = $1")
            .bind(p_a)
            .execute(&pool)
            .await;
    assert!(
        tamper_created_at.is_err(),
        "created_at anchor is immutable (F-10)"
    );
    let tamper_creator = sqlx::query("UPDATE pcprod.proposal SET created_by = $2 WHERE id = $1")
        .bind(p_a)
        .bind(human2)
        .execute(&pool)
        .await;
    assert!(
        tamper_creator.is_err(),
        "created_by anchor is immutable (F-10)"
    );

    // F-11：对象 / 关系禁止自我承接
    let obj = seed_object(&pool, tenant, product, "feature", human).await;
    let self_supersede = sqlx::query(
        "UPDATE pcprod.cognition_object \
          SET lifecycle_status = 'superseded', superseded_by_id = id WHERE id = $1",
    )
    .bind(obj)
    .execute(&pool)
    .await;
    assert!(
        self_supersede.is_err(),
        "an object cannot supersede itself (F-11)"
    );
    let obj2 = seed_object(&pool, tenant, product, "actor", human).await;
    let rel = seed_relationship(&pool, tenant, product, obj, obj2, human).await;
    let rel_self_supersede = sqlx::query(
        "UPDATE pcprod.cognition_relationship \
          SET lifecycle_status = 'superseded', superseded_by_id = id WHERE id = $1",
    )
    .bind(rel)
    .execute(&pool)
    .await;
    assert!(
        rel_self_supersede.is_err(),
        "a relationship cannot supersede itself (F-11)"
    );

    // F-15：同语句换写行 id 使 OLD.id 自承接比较失效的绕过构造必须被拒
    // （行 id 与所有权锚冻结 + 比较锚改 NEW.id 双闸）
    let obj3 = seed_object(&pool, tenant, product, "scenario", human).await;
    let id_swap_supersede = sqlx::query(
        "UPDATE pcprod.cognition_object \
          SET id = gen_random_uuid(), superseded_by_id = id, \
              lifecycle_status = 'superseded' WHERE id = $1",
    )
    .bind(obj3)
    .execute(&pool)
    .await;
    assert!(
        id_swap_supersede.is_err(),
        "id-rewrite must not bypass the self-supersede guard (F-15)"
    );
    let obj4 = seed_object(&pool, tenant, product, "business_process", human).await;
    let rel3 = seed_relationship(&pool, tenant, product, obj4, obj2, human).await;
    let rel_id_swap = sqlx::query(
        "UPDATE pcprod.cognition_relationship \
          SET id = gen_random_uuid(), superseded_by_id = id, \
              lifecycle_status = 'superseded' WHERE id = $1",
    )
    .bind(rel3)
    .execute(&pool)
    .await;
    assert!(
        rel_id_swap.is_err(),
        "relationship id-rewrite must not bypass the self-supersede guard (F-15)"
    );
    // 行 id 单纯换写（无承接语义）同样拒绝（身份锚冻结，F-15）
    let plain_id_swap =
        sqlx::query("UPDATE pcprod.cognition_object SET id = gen_random_uuid() WHERE id = $1")
            .bind(obj)
            .execute(&pool)
            .await;
    assert!(
        plain_id_swap.is_err(),
        "object row id is an immutable identity anchor (F-15)"
    );

    // F-12：document 稳定身份冻结；被修订引用的文档不可删除；空身份行可清理
    let doc: Uuid = sqlx::query_scalar(
        "INSERT INTO pcprod.document (tenant_id, product_id, doc_key, canonical_path) \
         VALUES ($1, $2, $3, $4) RETURNING id",
    )
    .bind(tenant)
    .bind(product)
    .bind(format!("pc67-doc-{}", Uuid::new_v4().simple()))
    .bind(format!(
        "tenants/{tenant}/products/{product}/pc/feature/{}.md",
        Uuid::new_v4().simple()
    ))
    .fetch_one(&pool)
    .await
    .unwrap();
    let tamper_path =
        sqlx::query("UPDATE pcprod.document SET canonical_path = 'moved.md' WHERE id = $1")
            .bind(doc)
            .execute(&pool)
            .await;
    assert!(
        tamper_path.is_err(),
        "document canonical_path identity is immutable (F-12)"
    );
    let tamper_doc_key =
        sqlx::query("UPDATE pcprod.document SET doc_key = 'new-key' WHERE id = $1")
            .bind(doc)
            .execute(&pool)
            .await;
    assert!(
        tamper_doc_key.is_err(),
        "document doc_key identity is immutable (F-12)"
    );
    let tamper_row_id =
        sqlx::query("UPDATE pcprod.document SET id = gen_random_uuid() WHERE id = $1")
            .bind(doc)
            .execute(&pool)
            .await;
    assert!(
        tamper_row_id.is_err(),
        "document row identity is immutable (F-12)"
    );

    // 被修订引用的文档删除被复合 FK 阻止（§4.4 无清除路径）
    let doc_rev_owner: Uuid = sqlx::query_scalar(
        "INSERT INTO pcprod.document (tenant_id, product_id, doc_key, canonical_path) \
         VALUES ($1, $2, $3, $4) RETURNING id",
    )
    .bind(tenant)
    .bind(product)
    .bind(format!("pc67-doc-{}", Uuid::new_v4().simple()))
    .bind(format!(
        "tenants/{tenant}/products/{product}/pc/feature/{}.md",
        Uuid::new_v4().simple()
    ))
    .fetch_one(&pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO pcprod.document_revision \
         (tenant_id, product_id, document_id, revision_no, git_commit_sha, \
          canonical_path, content_hash, created_by) \
         VALUES ($1, $2, $3, 1, $4, $5, $6, $7)",
    )
    .bind(tenant)
    .bind(product)
    .bind(doc_rev_owner)
    .bind(format!("{:040x}", Uuid::new_v4().as_u128()))
    .bind(format!(
        "tenants/{tenant}/products/{product}/pc/feature/{}.md",
        Uuid::new_v4().simple()
    ))
    .bind(format!("sha256:{}", Uuid::new_v4().simple()))
    .bind(human)
    .execute(&pool)
    .await
    .unwrap();
    let del_referenced_doc = sqlx::query("DELETE FROM pcprod.document WHERE id = $1")
        .bind(doc_rev_owner)
        .execute(&pool)
        .await;
    assert!(
        del_referenced_doc.is_err(),
        "a document referenced by revisions cannot be deleted (F-12/§4.4)"
    );
    // 无修订的空身份文档可清理（不受 F-12 冻结触发器影响）
    sqlx::query("DELETE FROM pcprod.document WHERE id = $1")
        .bind(doc)
        .execute(&pool)
        .await
        .expect("an unreferenced document identity row may be removed");
}

// ────────────────────────────────────────────────────────────────────────
// 用例 11：版本号连续性（F-13）——版本号必须为当前 head + 1，跳号拒绝
// ────────────────────────────────────────────────────────────────────────

#[sqlx::test(migrations = "../../migrations")]
async fn pcprod_version_number_continuity(pool: PgPool) {
    let tenant = seed_tenant(&pool, "vc").await;
    let (team, product) = seed_product(&pool, tenant, "prod-vc", "normal").await;
    let member = seed_principal(&pool, "human").await;
    add_team_member(&pool, tenant, team, member).await;

    // head = 0：跳过 1 直发 2 拒绝；1 通过
    let p1 = seed_proposal(&pool, tenant, product, "draft", "human", member, 0).await;
    submit_and_approve(&pool, p1, member).await;
    let skip_first = seed_version(&pool, tenant, product, 2, p1, member).await;
    assert!(
        skip_first.is_err(),
        "first version_no must be 1 (gap-free sequence, F-13)"
    );
    let _v1 = seed_version(&pool, tenant, product, 1, p1, member)
        .await
        .unwrap();

    // head = 1：跳号 3 拒绝；2 通过
    let p2 = seed_proposal(&pool, tenant, product, "draft", "human", member, 1).await;
    submit_and_approve(&pool, p2, member).await;
    let skip_second = seed_version(&pool, tenant, product, 3, p2, member).await;
    assert!(
        skip_second.is_err(),
        "version_no must be head + 1, not a skip (F-13)"
    );
    seed_version(&pool, tenant, product, 2, p2, member)
        .await
        .unwrap();
}
