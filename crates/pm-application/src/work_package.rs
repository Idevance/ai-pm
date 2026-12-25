//! WorkPackage 聚合服务（DEV-TASK-075；DEV-计划-002 §4.1–4.8、§5；DEV-决策-003 §13；
//! DEV-TASK-140 T-06 起 Product 锚定，V0.15 §2.3）。
//!
//! 范围（增量 2，骨架）：聚合创建（含首版 Git 钉修订 + 判据投影 + realizes
//! 链接 + 主归属）、修订推进、realizes 显式重钉（关旧开新）。证据登记与确定性评估
//! 归证据/评估增量（迁移 0069 之后）。
//!
//! 不变式（本模块执行）：
//! - §30：每个不可变修订至少一条 `required = true` 的结果标准；空集不视为满足；
//! - §13.2/§17.2：realizes 钉住确切已确认 Requirement 修订；重钉 = 关旧开新，
//!   不改写历史链接；DEV-TASK-140 起跨域显式引用合法（不要求 WP 与 Requirement
//!   同 Project，`work_package_requirement.project_id` 语义 = Requirement 的
//!   Project 来源，0077）；
//! - §4.8：每个 Task 全局至多一个主 WorkPackage（0077：DDL PK
//!   `(tenant_id, task_id)` 兜底，服务层预检文案；membership 跨 Project 合法，
//!   不转移 Owner、不改执行上下文、不授予权限）。

use sqlx::PgPool;
use uuid::Uuid;

use crate::knowledge::KnowledgeRoot;
use crate::pm_write::{append_audit_product, PmWriteError};
use crate::work_package_projection;

pub const DOC_TYPE: &str = "work-package";

/// 结果标准投影输入（定义权威在 Markdown 修订；本结构是类型化投影）。
#[derive(Debug, Clone, serde::Deserialize, serde::Serialize)]
pub struct OutcomeCriterionInput {
    pub criterion_key: String,
    pub ordinal: i32,
    #[serde(default = "default_true")]
    pub required: bool,
    /// U-3/072 U-3：`criterion_ref` 语义留待实现设计调和——允许缺省。
    #[serde(default)]
    pub criterion_ref: Option<String>,
    #[serde(default)]
    pub verification_kind: Option<String>,
    #[serde(default)]
    pub verification_config: Option<serde_json::Value>,
    #[serde(default)]
    pub verification_contract_version: Option<i32>,
    #[serde(default)]
    pub criterion_definition_hash: Option<String>,
}

fn default_true() -> bool {
    true
}

#[derive(Debug, serde::Deserialize)]
pub struct CreateWorkPackageRequest {
    pub code: String,
    pub markdown: String,
    #[serde(default)]
    pub change_reason: Option<String>,
    pub criteria: Vec<OutcomeCriterionInput>,
    /// 首个 realizes 链接：钉住确切已确认 Requirement 修订（§4.5）。
    #[serde(default)]
    pub realizes: Option<RealizesPin>,
}

#[derive(Debug, Clone, serde::Deserialize)]
pub struct RealizesPin {
    pub requirement_id: Uuid,
    pub requirement_revision_id: Uuid,
}

#[derive(Debug, serde::Serialize, sqlx::FromRow)]
pub struct WorkPackageView {
    pub id: Uuid,
    /// 归属 Product（DEV-TASK-140：WP 根 Product 锚，project 键退场）。
    pub product_id: Uuid,
    pub code: String,
    pub status: String,
    pub revision: i64,
    pub doc_key: String,
    pub current_revision_id: Option<Uuid>,
    pub current_revision_no: Option<i32>,
}

/// 创建 WorkPackage：聚合行 + 首版 Git 钉修订（含判据投影）+ 可选 realizes。
///
/// DEV-TASK-140：WP 归属 Product；tenant 以 `core.product` 行为准（同时完成
/// Product 存在性校验）。realizes 跨域合法——Requirement 可来自任意 Project
/// （显式引用；0077 后不再要求同 Project）。
#[allow(clippy::too_many_arguments)]
pub async fn create_work_package(
    pool: &PgPool,
    tenant_id: Uuid,
    product_id: Uuid,
    req: CreateWorkPackageRequest,
    root: &KnowledgeRoot,
    actor_principal_id: Uuid,
) -> Result<WorkPackageView, PmWriteError> {
    let code = req.code.trim().to_string();
    if code.is_empty() {
        return Err(PmWriteError::Validation("work package code is required"));
    }
    if req.markdown.trim().is_empty() {
        return Err(PmWriteError::Validation(
            "work package markdown is required",
        ));
    }
    // §30（DEV-决策-003）：修订零必需判据无效；空集不视为满足。
    ensure_required_criteria_present(&req.criteria)?;

    let work_package_id = Uuid::new_v4();
    let mut tx = pool.begin().await.map_err(PmWriteError::Db)?;
    let inserted = sqlx::query(
        "INSERT INTO delivery.work_package \
         (id, tenant_id, product_id, code, status, doc_key, created_by, updated_by) \
         VALUES ($1, (SELECT tenant_id FROM core.product WHERE id = $2), $2, $3, 'draft', $4, $5, $5)",
    )
    .bind(work_package_id)
    .bind(product_id)
    .bind(&code)
    .bind(crate::work_package_projection::doc_key(work_package_id))
    .bind(actor_principal_id)
    .execute(&mut *tx)
    .await;
    if let Err(err) = inserted {
        if let sqlx::Error::Database(db) = &err {
            if db.code().as_deref() == Some("23505") {
                return Err(PmWriteError::Conflict(
                    "work package code already exists for this product",
                ));
            }
        }
        return Err(PmWriteError::Db(err));
    }
    tx.commit().await.map_err(PmWriteError::Db)?;

    // 首版修订（Git 先行；聚合游标 CAS 以 revision=1 预期）。
    let (revision_id, _no, _pin) = work_package_projection::create_revision_git_pinned(
        pool,
        root,
        product_id,
        work_package_id,
        &req.markdown,
        req.change_reason.as_deref(),
        1,
        actor_principal_id,
    )
    .await?;

    // 判据投影行（挂首版修订）。
    insert_criteria(pool, work_package_id, revision_id, &req.criteria).await?;

    if let Some(pin) = &req.realizes {
        pin_realizes(
            pool,
            tenant_id,
            product_id,
            work_package_id,
            pin,
            actor_principal_id,
        )
        .await?;
    }

    let mut atx = pool.begin().await.map_err(PmWriteError::Db)?;
    append_audit_product(
        &mut atx,
        tenant_id,
        &crate::actor::AuditActor::principal(actor_principal_id),
        "work_package.created",
        "work_package",
        Some(work_package_id),
    )
    .await?;
    atx.commit().await.map_err(PmWriteError::Db)?;

    view_of(pool, tenant_id, product_id, work_package_id).await
}

/// 推进修订（Markdown 变更 → 新 Git 钉修订；判据投影整体替换为新修订的行）。
#[allow(clippy::too_many_arguments)]
pub async fn create_revision(
    pool: &PgPool,
    tenant_id: Uuid,
    product_id: Uuid,
    work_package_id: Uuid,
    markdown: &str,
    change_reason: Option<&str>,
    criteria: &[OutcomeCriterionInput],
    expected_aggregate_revision: i64,
    root: &KnowledgeRoot,
    actor_principal_id: Uuid,
) -> Result<(Uuid, i32), PmWriteError> {
    if markdown.trim().is_empty() {
        return Err(PmWriteError::Validation(
            "work package markdown is required",
        ));
    }
    ensure_required_criteria_present(criteria)?;
    ensure_criterion_key_continuity(pool, tenant_id, work_package_id, criteria).await?;

    let (revision_id, no, _pin) = work_package_projection::create_revision_git_pinned(
        pool,
        root,
        product_id,
        work_package_id,
        markdown,
        change_reason,
        expected_aggregate_revision,
        actor_principal_id,
    )
    .await?;
    insert_criteria(pool, work_package_id, revision_id, criteria).await?;

    let mut atx = pool.begin().await.map_err(PmWriteError::Db)?;
    append_audit_product(
        &mut atx,
        tenant_id,
        &crate::actor::AuditActor::principal(actor_principal_id),
        "work_package.revision_created",
        "work_package",
        Some(work_package_id),
    )
    .await?;
    atx.commit().await.map_err(PmWriteError::Db)?;
    Ok((revision_id, no))
}

/// 显式重钉 realizes（§32.3 第 5 条的规划动作）：关旧开新，历史不改写。
///
/// DEV-TASK-140：跨域显式引用——Requirement 侧仍以其自身 Project 复合键读取
/// （`work_package_requirement.project_id` 落 Requirement 的 Project 来源），
/// 不再要求 WP 与 Requirement 同 Project。
pub async fn pin_realizes(
    pool: &PgPool,
    tenant_id: Uuid,
    product_id: Uuid,
    work_package_id: Uuid,
    pin: &RealizesPin,
    actor_principal_id: Uuid,
) -> Result<(), PmWriteError> {
    // WP 归属校验（tenant × product × id 三元一致；0077 根锚 (tenant_id, id)）。
    let _wp: Option<Uuid> = sqlx::query_scalar(
        "SELECT tenant_id FROM delivery.work_package \
          WHERE tenant_id = $1 AND product_id = $2 AND id = $3",
    )
    .bind(tenant_id)
    .bind(product_id)
    .bind(work_package_id)
    .fetch_optional(pool)
    .await
    .map_err(PmWriteError::Db)?;
    if _wp.is_none() {
        return Err(PmWriteError::NotFound(
            "unknown work package for this product",
        ));
    }

    // 修订必须属于该 Requirement 且已确认（approved）；requirement_revision 行
    // 自带 `project_id`（= Requirement 的 Project 来源，0077 语义），用于落
    // `work_package_requirement.project_id`（FK (project_id, requirement_id)
    // → delivery.requirement 兜底归属一致性）。
    let pinned: Option<(String, Uuid)> = sqlx::query_as(
        "SELECT state, project_id FROM delivery.requirement_revision \
         WHERE id = $1 AND requirement_id = $2",
    )
    .bind(pin.requirement_revision_id)
    .bind(pin.requirement_id)
    .fetch_optional(pool)
    .await
    .map_err(PmWriteError::Db)?;
    let (state, requirement_project_id) = pinned.ok_or(PmWriteError::NotFound(
        "unknown requirement revision for this requirement",
    ))?;
    match state.as_str() {
        "approved" => {}
        _ => {
            return Err(PmWriteError::Validation(
                "realizes must pin an approved requirement revision",
            ))
        }
    }

    let mut tx = pool.begin().await.map_err(PmWriteError::Db)?;
    // 关旧（同包同需求的活跃链接置 valid_to；0077 活跃唯一锚
    // (tenant_id, work_package_id, requirement_id) WHERE valid_to IS NULL）。
    sqlx::query(
        "UPDATE delivery.work_package_requirement \
         SET valid_to = now() \
         WHERE tenant_id = $1 AND work_package_id = $2 \
           AND requirement_id = $3 AND valid_to IS NULL",
    )
    .bind(tenant_id)
    .bind(work_package_id)
    .bind(pin.requirement_id)
    .execute(&mut *tx)
    .await
    .map_err(PmWriteError::Db)?;
    sqlx::query(
        "INSERT INTO delivery.work_package_requirement \
         (tenant_id, project_id, work_package_id, requirement_id, requirement_revision_id, \
          relation_type, recorded_by, change_reason) \
         VALUES ($1, $6, $2, $3, $4, 'realizes', $5, $7)",
    )
    .bind(tenant_id)
    .bind(work_package_id)
    .bind(pin.requirement_id)
    .bind(pin.requirement_revision_id)
    .bind(actor_principal_id)
    .bind(requirement_project_id)
    .bind("explicit re-pin of approved requirement revision")
    .execute(&mut *tx)
    .await
    .map_err(PmWriteError::Db)?;
    tx.commit().await.map_err(PmWriteError::Db)?;

    let mut atx = pool.begin().await.map_err(PmWriteError::Db)?;
    append_audit_product(
        &mut atx,
        tenant_id,
        &crate::actor::AuditActor::principal(actor_principal_id),
        "work_package.realizes_pinned",
        "work_package",
        Some(work_package_id),
    )
    .await?;
    atx.commit().await.map_err(PmWriteError::Db)?;
    Ok(())
}

/// 主归属（§4.8）：每个 Task **全局**至多一个主 WorkPackage
/// （0077：`work_package_task` PK = `(tenant_id, task_id)` 兜底）。
///
/// - 同 WP 重入 → 幂等成功（返回约定与既有实现一致：`Ok(())`）；
/// - 已挂其他 WP → 409 Conflict；
/// - Task 侧仅要求 `(tenant_id, task_id)` 存在（FK 兜底）：不再要求 Task 与 WP
///   同 Project——跨 Project membership 合法，Product-owned unbound Task
///   （`task.project_id IS NULL`）同样可入 WP（V0.15 §2.3）。
pub async fn assign_primary_task(
    pool: &PgPool,
    tenant_id: Uuid,
    product_id: Uuid,
    task_id: Uuid,
    work_package_id: Uuid,
    reason: Option<&str>,
    actor_principal_id: Uuid,
) -> Result<(), PmWriteError> {
    // WP 归属校验（tenant × product × id 三元一致）。
    let _wp: Option<Uuid> = sqlx::query_scalar(
        "SELECT tenant_id FROM delivery.work_package \
          WHERE tenant_id = $1 AND product_id = $2 AND id = $3",
    )
    .bind(tenant_id)
    .bind(product_id)
    .bind(work_package_id)
    .fetch_optional(pool)
    .await
    .map_err(PmWriteError::Db)?;
    if _wp.is_none() {
        return Err(PmWriteError::NotFound(
            "unknown work package for this product",
        ));
    }

    let mut tx = pool.begin().await.map_err(PmWriteError::Db)?;
    let existing: Option<Uuid> = sqlx::query_scalar(
        "SELECT work_package_id FROM delivery.work_package_task \
         WHERE tenant_id = $1 AND task_id = $2",
    )
    .bind(tenant_id)
    .bind(task_id)
    .fetch_optional(&mut *tx)
    .await
    .map_err(PmWriteError::Db)?;
    if let Some(current) = existing {
        if current != work_package_id {
            return Err(PmWriteError::Conflict(
                "task already has a different primary work package",
            ));
        }
        tx.commit().await.map_err(PmWriteError::Db)?;
        return Ok(()); // 幂等重入
    }
    let inserted = sqlx::query(
        "INSERT INTO delivery.work_package_task \
         (tenant_id, task_id, work_package_id, assigned_by, reason) \
         VALUES ($1, $2, $3, $4, $5) \
         ON CONFLICT (tenant_id, task_id) DO NOTHING",
    )
    .bind(tenant_id)
    .bind(task_id)
    .bind(work_package_id)
    .bind(actor_principal_id)
    .bind(reason)
    .execute(&mut *tx)
    .await
    .map_err(PmWriteError::Db)?;
    if inserted.rows_affected() == 0 {
        // 并发兜底：SELECT 与 INSERT 之间 PK 被并发占用 → 重读判定幂等/冲突。
        let current: Option<Uuid> = sqlx::query_scalar(
            "SELECT work_package_id FROM delivery.work_package_task \
             WHERE tenant_id = $1 AND task_id = $2",
        )
        .bind(tenant_id)
        .bind(task_id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(PmWriteError::Db)?;
        match current {
            Some(c) if c == work_package_id => {
                tx.commit().await.map_err(PmWriteError::Db)?;
                return Ok(()); // 幂等重入
            }
            _ => {
                return Err(PmWriteError::Conflict(
                    "task already has a different primary work package",
                ));
            }
        }
    }
    tx.commit().await.map_err(PmWriteError::Db)?;

    let mut atx = pool.begin().await.map_err(PmWriteError::Db)?;
    append_audit_product(
        &mut atx,
        tenant_id,
        &crate::actor::AuditActor::principal(actor_principal_id),
        "work_package.task_assigned",
        "work_package",
        Some(work_package_id),
    )
    .await?;
    atx.commit().await.map_err(PmWriteError::Db)?;
    Ok(())
}

// ─────────────────────────────────────────────── 内部

fn ensure_required_criteria_present(
    criteria: &[OutcomeCriterionInput],
) -> Result<(), PmWriteError> {
    let mut keys = std::collections::BTreeSet::new();
    let mut required = 0usize;
    for c in criteria {
        let key = c.criterion_key.trim();
        if key.is_empty() {
            return Err(PmWriteError::Validation("criterion_key is required"));
        }
        if !keys.insert(key.to_string()) {
            return Err(PmWriteError::ValidationMsg(format!(
                "duplicate criterion_key {key:?}"
            )));
        }
        if c.required {
            required += 1;
        }
    }
    if required == 0 {
        return Err(PmWriteError::Validation(
            "a work package revision needs at least one required outcome criterion (DEV-决策-003 §30)",
        ));
    }
    Ok(())
}

/// OD-02：criterion_key 跨修订稳定——新修订必须覆盖上一修订的全部活跃键
/// （删除须以"已删除"语义在下一版处理，骨架期禁止静默丢键），不得改种类复用。
/// 锚形态（0077）：`(tenant_id, work_package_id)`；修订键唯一锚
/// `(tenant_id, work_package_id, revision_no)`。
async fn ensure_criterion_key_continuity(
    pool: &PgPool,
    tenant_id: Uuid,
    work_package_id: Uuid,
    next: &[OutcomeCriterionInput],
) -> Result<(), PmWriteError> {
    let prev: Vec<String> = sqlx::query_scalar(
        "SELECT c.criterion_key FROM delivery.work_package_outcome_criterion c \
         JOIN delivery.work_package_revision r \
                ON r.tenant_id = c.tenant_id AND r.id = c.work_package_revision_id \
         WHERE c.tenant_id = $1 AND c.work_package_id = $2 \
           AND r.revision_no = (SELECT max(revision_no) FROM delivery.work_package_revision \
                                 WHERE tenant_id = $1 AND work_package_id = $2)",
    )
    .bind(tenant_id)
    .bind(work_package_id)
    .fetch_all(pool)
    .await
    .map_err(PmWriteError::Db)?
    .into_iter()
    .map(|k: String| k)
    .collect();
    if prev.is_empty() {
        return Ok(());
    }
    let next_keys: std::collections::BTreeSet<&str> =
        next.iter().map(|c| c.criterion_key.trim()).collect();
    for k in &prev {
        if !next_keys.contains(k.as_str()) {
            return Err(PmWriteError::ValidationMsg(format!(
                "criterion key {k:?} existed in the previous revision and must be carried forward (071-style stability)"
            )));
        }
    }
    Ok(())
}

async fn insert_criteria(
    pool: &PgPool,
    work_package_id: Uuid,
    revision_id: Uuid,
    criteria: &[OutcomeCriterionInput],
) -> Result<(), PmWriteError> {
    for c in criteria {
        sqlx::query(
            "INSERT INTO delivery.work_package_outcome_criterion \
             (tenant_id, work_package_id, work_package_revision_id, criterion_key, \
              ordinal, required, criterion_ref, verification_kind, verification_config, \
              verification_contract_version, criterion_definition_hash) \
             SELECT tenant_id, $1, $2, $3, $4, $5, $6, $7, \
                    COALESCE($8, '{}'::jsonb), $9, $10 \
             FROM delivery.work_package WHERE id = $1",
        )
        .bind(work_package_id)
        .bind(revision_id)
        .bind(c.criterion_key.trim())
        .bind(c.ordinal)
        .bind(c.required)
        .bind(c.criterion_ref.as_deref())
        .bind(c.verification_kind.as_deref())
        .bind(c.verification_config.clone())
        .bind(c.verification_contract_version)
        .bind(c.criterion_definition_hash.as_deref())
        .execute(pool)
        .await
        .map_err(PmWriteError::Db)?;
    }
    Ok(())
}

pub async fn view_of(
    pool: &PgPool,
    tenant_id: Uuid,
    product_id: Uuid,
    work_package_id: Uuid,
) -> Result<WorkPackageView, PmWriteError> {
    sqlx::query_as(
        "SELECT w.id, w.product_id, w.code, w.status, w.revision, w.doc_key, \
                w.current_revision_id, r.revision_no AS current_revision_no \
         FROM delivery.work_package w \
         LEFT JOIN delivery.work_package_revision r \
                ON r.tenant_id = w.tenant_id AND r.work_package_id = w.id \
               AND r.id = w.current_revision_id \
         WHERE w.tenant_id = $1 AND w.product_id = $2 AND w.id = $3",
    )
    .bind(tenant_id)
    .bind(product_id)
    .bind(work_package_id)
    .fetch_one(pool)
    .await
    .map_err(PmWriteError::Db)
}
