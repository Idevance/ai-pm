//! 标准级追溯：三种指向的保存校验（TR5）与交付状态读模型
//! （DEV-TASK-076 增量 1；072 候选稿 §4.2/§4.3/§5 blob 4921fc23；DEV-决策-010）。
//!
//! 指向是一等类型化关系记录（§13.2 第 1 条字段集：稳定身份/范围/来源/理由/
//! 时间戳/审计——本模块逐条 INSERT 语义携带）；保存时执行 TR5 有效性校验，
//! 拒绝即不入库。交付状态与"上游已变更"标记为派生只读模型，不产生验收结论
//! （§13.3 不级联；§32.3 第 4/5 条不静默改写）。
//!
//! 键语义：`ac_item_key` = 需求修订 content.items 中 kind=acceptance_criterion
//! 条目的 `id`（071 §7.3：跨修订稳定、删除留痕）；`criterion_key` = WP 结果
//! 标准（DEV-决策-010 OD-02，跨修订稳定）。

use sqlx::PgPool;
use uuid::Uuid;

use crate::pm_write::{PmWriteError, append_audit};

// ─────────────────────────────────────────────── 上游指向

#[allow(clippy::too_many_arguments)]
pub async fn save_upstream_ref(
    pool: &PgPool,
    tenant_id: Uuid,
    project_id: Uuid,
    outcome_criterion_id: Uuid,
    requirement_id: Uuid,
    requirement_revision_id: Uuid,
    ac_item_key: &str,
    change_reason: Option<&str>,
    actor_principal_id: Uuid,
) -> Result<Uuid, PmWriteError> {
    // TR5a：判据存在且在聚合当前修订上；顺带取聚合租户与当前修订（供平铺插入）。
    let criterion_row: Option<(Uuid, Uuid, Uuid)> = sqlx::query_as(
        "SELECT w.id, w.current_revision_id, w.tenant_id \
         FROM delivery.work_package_outcome_criterion c \
         JOIN delivery.work_package w \
           ON w.project_id = c.project_id AND w.id = c.work_package_id \
         WHERE c.tenant_id = $1 AND c.project_id = $2 AND c.id = $3 \
           AND c.work_package_revision_id = w.current_revision_id",
    )
    .bind(tenant_id)
    .bind(project_id)
    .bind(outcome_criterion_id)
    .fetch_optional(pool)
    .await
    .map_err(PmWriteError::Db)?;
    let (work_package_id, current_revision_id, row_tenant) = criterion_row.ok_or_else(|| {
        PmWriteError::ValidationMsg(
            "outcome criterion not found on the aggregate's current revision".to_string(),
        )
    })?;

    // TR5b：需求修订存在、属于该需求、已确认（approved）。
    let rev_state: Option<String> = sqlx::query_scalar(
        "SELECT state FROM delivery.requirement_revision \
         WHERE id = $1 AND requirement_id = $2",
    )
    .bind(requirement_revision_id)
    .bind(requirement_id)
    .fetch_optional(pool)
    .await
    .map_err(PmWriteError::Db)?;
    if rev_state.as_deref() != Some("approved") {
        return Err(PmWriteError::ValidationMsg(
            "upstream ref must pin an approved requirement revision".to_string(),
        ));
    }

    // TR5c：AC 条目键存在于该修订且未删除（071 content.items）。
    let ac_ok: bool = sqlx::query_scalar(
        "SELECT EXISTS ( \
           SELECT 1 FROM delivery.requirement_revision rr, \
                jsonb_array_elements(rr.content->'items') item \
           WHERE rr.id = $2::uuid \
             AND item->>'id' = $1 AND item->>'kind' = 'acceptance_criterion' \
             AND COALESCE(item->>'deleted', 'false') <> 'true')",
    )
    .bind(ac_item_key)
    .bind(requirement_revision_id)
    .fetch_one(pool)
    .await
    .map_err(PmWriteError::Db)?;
    if !ac_ok {
        return Err(PmWriteError::ValidationMsg(format!(
            "ac_item_key {ac_item_key:?} does not exist (live) in the pinned revision"
        )));
    }

    let mut tx = pool.begin().await.map_err(PmWriteError::Db)?;
    let id: Uuid = sqlx::query_scalar(
        "INSERT INTO delivery.wp_criterion_upstream_ref \
         (tenant_id, project_id, work_package_id, work_package_revision_id, outcome_criterion_id, \
          requirement_id, requirement_revision_id, ac_item_key, recorded_by, change_reason) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10) \
         RETURNING id",
    )
    .bind(row_tenant)
    .bind(project_id)
    .bind(work_package_id)
    .bind(current_revision_id)
    .bind(outcome_criterion_id)
    .bind(requirement_id)
    .bind(requirement_revision_id)
    .bind(ac_item_key)
    .bind(actor_principal_id)
    .bind(change_reason)
    .fetch_one(&mut *tx)
    .await
    .map_err(PmWriteError::Db)?;
    append_audit(
        &mut tx,
        project_id,
        &crate::actor::AuditActor::principal(actor_principal_id),
        "work_package.upstream_ref_saved",
        "work_package",
        Some(work_package_id),
    )
    .await?;
    tx.commit().await.map_err(PmWriteError::Db)?;
    Ok(id)
}

// ─────────────────────────────────────────────── 分解指向

#[allow(clippy::too_many_arguments)]
pub async fn save_decomposition_ref(
    pool: &PgPool,
    tenant_id: Uuid,
    project_id: Uuid,
    child_criterion_id: Uuid,
    parent_criterion_id: Uuid,
    change_reason: Option<&str>,
    actor_principal_id: Uuid,
) -> Result<Uuid, PmWriteError> {
    // TR5：两个判据都在各自聚合的当前修订上，且两包之间有有效分解边（子→父）。
    let ok: Option<(Uuid, Uuid, Uuid, Uuid, Uuid)> = sqlx::query_as(
        "SELECT c.work_package_id, c.work_package_revision_id, \
                p.work_package_id, p.work_package_revision_id, c.tenant_id \
         FROM delivery.work_package_outcome_criterion c \
         JOIN delivery.work_package cw \
           ON cw.project_id = c.project_id AND cw.id = c.work_package_id \
         JOIN delivery.work_package_outcome_criterion p \
           ON p.tenant_id = c.tenant_id AND p.project_id = c.project_id AND p.id = $1 \
         JOIN delivery.work_package pw \
           ON pw.project_id = p.project_id AND pw.id = p.work_package_id \
         JOIN delivery.work_package_decomposition d \
           ON d.tenant_id = c.tenant_id AND d.project_id = c.project_id \
          AND d.child_work_package_id = cw.id AND d.parent_work_package_id = pw.id \
          AND d.valid_to IS NULL \
         WHERE c.tenant_id = $2 AND c.project_id = $3 AND c.id = $4 \
           AND c.work_package_revision_id = cw.current_revision_id \
           AND p.work_package_revision_id = pw.current_revision_id",
    )
    .bind(parent_criterion_id)
    .bind(tenant_id)
    .bind(project_id)
    .bind(child_criterion_id)
    .fetch_optional(pool)
    .await
    .map_err(PmWriteError::Db)?;
    let (child_wp, child_rev, parent_wp, parent_rev, row_tenant) = ok.ok_or_else(|| {
        PmWriteError::ValidationMsg(
            "decomposition ref requires both criteria on their aggregates' current revisions \
             and a live child→parent decomposition edge"
                .to_string(),
        )
    })?;

    let mut tx = pool.begin().await.map_err(PmWriteError::Db)?;
    let id: Uuid = sqlx::query_scalar(
        "INSERT INTO delivery.wp_criterion_decomposition_ref \
         (tenant_id, project_id, child_work_package_id, child_revision_id, child_criterion_id, \
          parent_work_package_id, parent_revision_id, parent_criterion_id, recorded_by, change_reason) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10) \
         RETURNING id",
    )
    .bind(row_tenant)
    .bind(project_id)
    .bind(child_wp)
    .bind(child_rev)
    .bind(child_criterion_id)
    .bind(parent_wp)
    .bind(parent_rev)
    .bind(parent_criterion_id)
    .bind(actor_principal_id)
    .bind(change_reason)
    .fetch_one(&mut *tx)
    .await
    .map_err(PmWriteError::Db)?;
    append_audit(
        &mut tx,
        project_id,
        &crate::actor::AuditActor::principal(actor_principal_id),
        "work_package.decomposition_ref_saved",
        "work_package",
        Some(child_wp),
    )
    .await?;
    tx.commit().await.map_err(PmWriteError::Db)?;
    Ok(id)
}

// ─────────────────────────────────────────────── 交付指向

pub async fn save_delivery_ref(
    pool: &PgPool,
    tenant_id: Uuid,
    project_id: Uuid,
    task_criterion_id: Uuid,
    outcome_criterion_id: Uuid,
    change_reason: Option<&str>,
    actor_principal_id: Uuid,
) -> Result<Uuid, PmWriteError> {
    // TR5：任务判据存在；其 Task 的主 WP = 判据所属 WP 且判据在该 WP 当前修订上。
    let ok: Option<(Uuid, Uuid)> = sqlx::query_as(
        "SELECT tc.task_id, wp.id \
         FROM delivery.task_acceptance_criterion tc \
         JOIN delivery.task t \
           ON t.project_id = tc.project_id AND t.id = tc.task_id \
         JOIN delivery.work_package_task wpt \
           ON wpt.project_id = tc.project_id AND wpt.task_id = t.id \
         JOIN delivery.work_package wp \
           ON wp.project_id = wpt.project_id AND wp.id = wpt.work_package_id \
         JOIN delivery.work_package_outcome_criterion oc \
           ON oc.tenant_id = tc.tenant_id AND oc.project_id = tc.project_id \
          AND oc.work_package_revision_id = wp.current_revision_id \
         WHERE tc.tenant_id = $1 AND tc.project_id = $2 AND tc.id = $3 \
           AND oc.id = $4 AND wpt.work_package_id = oc.work_package_id",
    )
    .bind(tenant_id)
    .bind(project_id)
    .bind(task_criterion_id)
    .bind(outcome_criterion_id)
    .fetch_optional(pool)
    .await
    .map_err(PmWriteError::Db)?;
    let (task_id, work_package_id) = ok.ok_or_else(|| {
        PmWriteError::ValidationMsg(
            "delivery ref requires the task criterion to exist and the outcome criterion to be \
             on the task's primary work package's current revision"
                .to_string(),
        )
    })?;

    let mut tx = pool.begin().await.map_err(PmWriteError::Db)?;
    let id: Uuid = sqlx::query_scalar(
        "INSERT INTO delivery.task_criterion_delivery_ref \
         (tenant_id, project_id, task_id, task_criterion_id, work_package_id, \
          outcome_criterion_id, recorded_by, change_reason) \
         VALUES ($1::uuid, $2::uuid, $3::uuid, $4::uuid, $5::uuid, $6::uuid, $7::uuid, $8) \
         RETURNING id",
    )
    .bind(tenant_id)
    .bind(project_id)
    .bind(task_id)
    .bind(task_criterion_id)
    .bind(work_package_id)
    .bind(outcome_criterion_id)
    .bind(actor_principal_id)
    .bind(change_reason)
    .fetch_one(&mut *tx)
    .await
    .map_err(PmWriteError::Db)?;
    append_audit(
        &mut tx,
        project_id,
        &crate::actor::AuditActor::principal(actor_principal_id),
        "work_package.delivery_ref_saved",
        "work_package",
        Some(work_package_id),
    )
    .await?;
    tx.commit().await.map_err(PmWriteError::Db)?;
    Ok(id)
}

/// 主 WorkPackage 重指派后的 TR5 归属复查（§5 增量 3/F-06 处置）：
/// 返回归属失配的交付指向（task_criterion_id, outcome_criterion_id）。
/// 只报告不阻止——重指派动作触发本复查，处置走既有规划操作。
pub async fn reassignment_mismatch_report(
    pool: &PgPool,
    tenant_id: Uuid,
    project_id: Uuid,
    task_id: Uuid,
) -> Result<Vec<(Uuid, Uuid)>, PmWriteError> {
    let rows: Vec<(Uuid, Uuid)> = sqlx::query_as(
        "SELECT r.task_criterion_id, r.outcome_criterion_id \
         FROM delivery.task_criterion_delivery_ref r \
         LEFT JOIN delivery.work_package_task wpt \
           ON wpt.tenant_id = r.tenant_id AND wpt.project_id = r.project_id \
          AND wpt.task_id = r.task_id \
         JOIN delivery.work_package_outcome_criterion oc \
           ON oc.tenant_id = r.tenant_id AND oc.project_id = r.project_id \
          AND oc.id = r.outcome_criterion_id \
         WHERE r.tenant_id = $1 AND r.project_id = $2 AND r.task_id = $3 \
           AND (wpt.task_id IS NULL OR wpt.work_package_id <> oc.work_package_id \
                OR oc.work_package_revision_id <> \
                   (SELECT current_revision_id FROM delivery.work_package \
                     WHERE project_id = r.project_id AND id = oc.work_package_id))",
    )
    .bind(tenant_id)
    .bind(project_id)
    .bind(task_id)
    .fetch_all(pool)
    .await
    .map_err(PmWriteError::Db)?;
    Ok(rows)
}

// ─────────────────────────────────────────────── 交付状态读模型（§4.3）

/// AC 交付状态（派生只读；不是验收结论）。
#[derive(Debug, serde::Serialize, sqlx::FromRow)]
pub struct AcDeliveryStatus {
    pub ac_item_key: String,
    /// `uncovered` | `covered_not_delivered` | `delivered`
    pub state: String,
    /// "上游已变更"：指向该 AC 的上游指向所钉修订 ≠ 需求当前修订
    pub upstream_changed: bool,
}

/// 需求当前修订逐 AC 交付状态（G1 读模型）。
pub async fn delivery_status_for_requirement(
    pool: &PgPool,
    tenant_id: Uuid,
    project_id: Uuid,
    requirement_id: Uuid,
) -> Result<Vec<AcDeliveryStatus>, PmWriteError> {
    sqlx::query_as(
        "WITH cur AS ( \
           SELECT r.id AS revision_id, r.content \
           FROM delivery.requirement_revision r \
           WHERE r.tenant_id = $1 AND r.project_id = $2 AND r.requirement_id = $3 \
             AND r.state = 'approved' \
           ORDER BY r.version DESC LIMIT 1), \
         acs AS ( \
           SELECT item->>'id' AS ac_item_key \
           FROM cur, jsonb_array_elements(cur.content->'items') item \
           WHERE item->>'kind' = 'acceptance_criterion' \
             AND COALESCE(item->>'deleted', 'false') <> 'true'), \
         covered AS ( \
           SELECT u.ac_item_key, \
                  bool_or( \
                    EXISTS ( \
                      SELECT 1 FROM delivery.task_criterion_delivery_ref d \
                      WHERE d.tenant_id = u.tenant_id \
                        AND d.outcome_criterion_id = u.outcome_criterion_id) \
                    AND EXISTS ( \
                      SELECT 1 FROM delivery.work_package_evidence e \
                      WHERE e.tenant_id = u.tenant_id \
                        AND e.outcome_criterion_id = u.outcome_criterion_id \
                        AND NOT EXISTS ( \
                          SELECT 1 FROM delivery.work_package_evidence_invalidation i \
                          WHERE i.tenant_id = e.tenant_id AND i.evidence_id = e.id)) \
                  ) AS delivered \
           FROM delivery.wp_criterion_upstream_ref u JOIN cur ON true \
           GROUP BY u.ac_item_key), \
         up AS ( \
           SELECT u.ac_item_key, \
                  bool_or(u.requirement_revision_id <> cur.revision_id) AS changed \
           FROM delivery.wp_criterion_upstream_ref u JOIN cur ON true \
           GROUP BY u.ac_item_key) \
         SELECT a.ac_item_key, \
                CASE WHEN cov.delivered IS TRUE THEN 'delivered' \
                     WHEN cov.ac_item_key IS NOT NULL THEN 'covered_not_delivered' \
                     ELSE 'uncovered' END AS state, \
                COALESCE(up.changed, false) AS upstream_changed \
         FROM acs a \
         LEFT JOIN covered cov ON cov.ac_item_key = a.ac_item_key \
         LEFT JOIN up ON up.ac_item_key = a.ac_item_key \
         ORDER BY a.ac_item_key",
    )
    .bind(tenant_id)
    .bind(project_id)
    .bind(requirement_id)
    .fetch_all(pool)
    .await
    .map_err(PmWriteError::Db)
}

// ─────────────────────────────────────────────── TR1 / TR2 报告（§5）

/// TR1 报告行。
#[derive(Debug, serde::Serialize, sqlx::FromRow)]
pub struct Tr1Row {
    pub kind: String, // "ac_uncovered" | "realizes_no_downstream"
    pub detail: String,
}

/// TR1：未覆盖 AC 与无下游指向的 realizes 链接。只报告不阻止（OD-05）。
pub async fn tr1_report(
    pool: &PgPool,
    tenant_id: Uuid,
    project_id: Uuid,
    requirement_id: Uuid,
) -> Result<Vec<Tr1Row>, PmWriteError> {
    sqlx::query_as(
        "WITH cur AS ( \
           SELECT r.id AS revision_id, r.content \
           FROM delivery.requirement_revision r \
           WHERE r.tenant_id = $1 AND r.project_id = $2 AND r.requirement_id = $3 \
             AND r.state = 'approved' \
           ORDER BY r.version DESC LIMIT 1), \
         acs AS ( \
           SELECT item->>'id' AS ac_key \
           FROM cur, jsonb_array_elements(cur.content->'items') item \
           WHERE item->>'kind' = 'acceptance_criterion' \
             AND COALESCE(item->>'deleted', 'false') <> 'true') \
         SELECT 'ac_uncovered' AS kind, \
                'AC ' || a.ac_key || ' has no upstream pointer' AS detail \
         FROM acs a \
         WHERE NOT EXISTS (SELECT 1 FROM delivery.wp_criterion_upstream_ref u \
                            JOIN cur ON true \
                            WHERE u.ac_item_key = a.ac_key \
                              AND u.requirement_revision_id = cur.revision_id) \
         UNION ALL \
         SELECT 'realizes_no_downstream' AS kind, \
                'realizes link to revision ' || rz.requirement_revision_id::text || \
                ' has no upstream pointers' AS detail \
         FROM (SELECT requirement_revision_id FROM delivery.work_package_requirement \
                WHERE tenant_id = $1 AND project_id = $2 AND requirement_id = $3 \
                  AND valid_to IS NULL) rz \
         WHERE NOT EXISTS (SELECT 1 FROM delivery.wp_criterion_upstream_ref u \
                            WHERE u.requirement_revision_id = rz.requirement_revision_id)",
    )
    .bind(tenant_id)
    .bind(project_id)
    .bind(requirement_id)
    .fetch_all(pool)
    .await
    .map_err(PmWriteError::Db)
}

/// TR2 报告行：必需但无交付方的结果标准键。
#[derive(Debug, serde::Serialize, sqlx::FromRow)]
pub struct Tr2Row {
    pub criterion_key: String,
}

/// TR2：当前修订中必需且无交付方的结果标准（阻止面在 OD-05，报告面在此）。
pub async fn tr2_report(
    pool: &PgPool,
    tenant_id: Uuid,
    project_id: Uuid,
    work_package_id: Uuid,
) -> Result<Vec<Tr2Row>, PmWriteError> {
    sqlx::query_as(
        "SELECT c.criterion_key \
         FROM delivery.work_package_outcome_criterion c \
         JOIN delivery.work_package w \
           ON w.project_id = c.project_id AND w.id = c.work_package_id \
         WHERE c.tenant_id = $1 AND c.project_id = $2 AND c.work_package_id = $3 \
           AND c.work_package_revision_id = w.current_revision_id AND c.required \
           AND NOT EXISTS (SELECT 1 FROM delivery.task_criterion_delivery_ref d \
                            WHERE d.tenant_id = c.tenant_id \
                              AND d.outcome_criterion_id = c.id) \
           AND NOT EXISTS (SELECT 1 FROM delivery.wp_criterion_decomposition_ref cd \
                            WHERE cd.tenant_id = c.tenant_id \
                              AND cd.parent_criterion_id = c.id)",
    )
    .bind(tenant_id)
    .bind(project_id)
    .bind(work_package_id)
    .fetch_all(pool)
    .await
    .map_err(PmWriteError::Db)
}
