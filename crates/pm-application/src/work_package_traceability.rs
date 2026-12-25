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
//!
//! DEV-TASK-140（0077 Product 锚）：WP 侧上下文参数为 `product_id`；跨域引用
//! 表行内 `project_id` 语义收窄为「对端对象（Requirement/Task）的 Project
//! 来源」——save_upstream_ref 落 Requirement 修订行携带的 project_id；
//! save_delivery_ref / Task 侧查询保留 Task 的 project_id。WP 域内表
//! （判据/分解指向/证据/评估）全部 tenant-safe 锚；跨域下游（交付 Task、
//! 分解子包）不再按 Requirement 的 Project 过滤（跨域合法）。WP 侧动作审计
//! 走 `append_audit_product`；Task 侧动作保持 project 审计。

use sqlx::{PgConnection, PgPool};
use uuid::Uuid;

use crate::pm_write::{append_audit, append_audit_product, PmWriteError};

// ─────────────────────────────────────────────── 上游指向

#[allow(clippy::too_many_arguments)]
pub async fn save_upstream_ref(
    pool: &PgPool,
    tenant_id: Uuid,
    product_id: Uuid,
    outcome_criterion_id: Uuid,
    requirement_id: Uuid,
    requirement_revision_id: Uuid,
    ac_item_key: &str,
    change_reason: Option<&str>,
    actor_principal_id: Uuid,
) -> Result<Uuid, PmWriteError> {
    // TR5a：判据存在且在聚合当前修订上；顺带取聚合租户与当前修订（供平铺插入）。
    // DEV-TASK-140：criterion project_id 已删（0077），锚 (tenant_id, id)，
    // product 上下文守护沿 WP 归属（uq_wp_oc_id）。
    let criterion_row: Option<(Uuid, Uuid, Uuid)> = sqlx::query_as(
        "SELECT w.id, w.current_revision_id, w.tenant_id \
         FROM delivery.work_package_outcome_criterion c \
         JOIN delivery.work_package w \
           ON w.tenant_id = c.tenant_id AND w.id = c.work_package_id \
         WHERE c.tenant_id = $1 AND c.id = $3 AND w.product_id = $2 \
           AND c.work_package_revision_id = w.current_revision_id",
    )
    .bind(tenant_id)
    .bind(product_id)
    .bind(outcome_criterion_id)
    .fetch_optional(pool)
    .await
    .map_err(PmWriteError::Db)?;
    let (work_package_id, current_revision_id, row_tenant) = criterion_row.ok_or_else(|| {
        PmWriteError::ValidationMsg(
            "outcome criterion not found on the aggregate's current revision".to_string(),
        )
    })?;

    // TR5b：需求修订存在、属于该需求、已确认（approved）；修订行自带
    // project_id（= Requirement 的 Project 来源，0077 语义），用于落
    // `wp_criterion_upstream_ref.project_id`（跨域合法：realizes 不再要求
    // Requirement 与 WP 同 Project/同 Product）。
    let rev_row: Option<(String, Uuid)> = sqlx::query_as(
        "SELECT state, project_id FROM delivery.requirement_revision \
         WHERE id = $1 AND requirement_id = $2",
    )
    .bind(requirement_revision_id)
    .bind(requirement_id)
    .fetch_optional(pool)
    .await
    .map_err(PmWriteError::Db)?;
    let Some((rev_state, requirement_project_id)) = rev_row else {
        return Err(PmWriteError::ValidationMsg(
            "upstream ref must pin an approved requirement revision".to_string(),
        ));
    };
    if rev_state != "approved" {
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
    // DEV-TASK-140：上游指向表保留 project_id（= Requirement 的 Project 来源，
    // 取自修订行）；WP 侧列改 tenant-safe 锚（uq_wpup_target (tenant_id,
    // outcome_criterion_id, requirement_revision_id, ac_item_key)）。
    let id: Uuid = sqlx::query_scalar(
        "INSERT INTO delivery.wp_criterion_upstream_ref \
         (tenant_id, project_id, work_package_id, work_package_revision_id, outcome_criterion_id, \
          requirement_id, requirement_revision_id, ac_item_key, recorded_by, change_reason) \
         VALUES ($1, $6, $2, $3, $4, $5, $7, $8, $9, $10) \
         RETURNING id",
    )
    .bind(row_tenant)
    .bind(work_package_id)
    .bind(current_revision_id)
    .bind(outcome_criterion_id)
    .bind(requirement_id)
    .bind(requirement_project_id)
    .bind(requirement_revision_id)
    .bind(ac_item_key)
    .bind(actor_principal_id)
    .bind(change_reason)
    .fetch_one(&mut *tx)
    .await
    .map_err(PmWriteError::Db)?;
    // DEV-TASK-140：WP 侧动作 → Product 审计变体（无 Project 执行上下文）。
    append_audit_product(
        &mut tx,
        row_tenant,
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
    product_id: Uuid,
    child_criterion_id: Uuid,
    parent_criterion_id: Uuid,
    change_reason: Option<&str>,
    actor_principal_id: Uuid,
) -> Result<Uuid, PmWriteError> {
    // TR5：两个判据都在各自聚合的当前修订上，且两包之间有有效分解边（子→父）。
    // DEV-TASK-140：判据/分解边 project_id 已删（0077），全部换 tenant 锚；
    // 子判据按 product 归属守护，分解边按 (tenant, child, parent) 定位。
    let ok: Option<(Uuid, Uuid, Uuid, Uuid, Uuid)> = sqlx::query_as(
        "SELECT c.work_package_id, c.work_package_revision_id, \
                p.work_package_id, p.work_package_revision_id, c.tenant_id \
         FROM delivery.work_package_outcome_criterion c \
         JOIN delivery.work_package cw \
           ON cw.tenant_id = c.tenant_id AND cw.id = c.work_package_id \
         JOIN delivery.work_package_outcome_criterion p \
           ON p.tenant_id = c.tenant_id AND p.id = $1 \
         JOIN delivery.work_package pw \
           ON pw.tenant_id = p.tenant_id AND pw.id = p.work_package_id \
         JOIN delivery.work_package_decomposition d \
           ON d.tenant_id = c.tenant_id \
          AND d.child_work_package_id = cw.id AND d.parent_work_package_id = pw.id \
          AND d.valid_to IS NULL \
         WHERE c.tenant_id = $2 AND cw.product_id = $3 AND c.id = $4 \
           AND c.work_package_revision_id = cw.current_revision_id \
           AND p.work_package_revision_id = pw.current_revision_id",
    )
    .bind(parent_criterion_id)
    .bind(tenant_id)
    .bind(product_id)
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
    // DEV-TASK-140：分解指向表 project_id 已删（0077）；锚 uq_wpcd_pair
    // (tenant_id, child_criterion_id, parent_criterion_id)。
    let id: Uuid = sqlx::query_scalar(
        "INSERT INTO delivery.wp_criterion_decomposition_ref \
         (tenant_id, child_work_package_id, child_revision_id, child_criterion_id, \
          parent_work_package_id, parent_revision_id, parent_criterion_id, recorded_by, change_reason) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9) \
         RETURNING id",
    )
    .bind(row_tenant)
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
    // DEV-TASK-140：WP 侧动作 → Product 审计变体。
    append_audit_product(
        &mut tx,
        row_tenant,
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
    // DEV-TASK-140：Task 侧 project_id 保留（task/task_criterion FK 不变）；
    // work_package_task / work_package / 判据侧换 tenant 锚（0077），不再要求
    // Task 与 WP 同 Project（跨域 membership 合法）。
    let ok: Option<(Uuid, Uuid)> = sqlx::query_as(
        "SELECT tc.task_id, wp.id \
         FROM delivery.task_acceptance_criterion tc \
         JOIN delivery.task t \
           ON t.project_id = tc.project_id AND t.id = tc.task_id \
         JOIN delivery.work_package_task wpt \
           ON wpt.tenant_id = tc.tenant_id AND wpt.task_id = t.id \
         JOIN delivery.work_package wp \
           ON wp.tenant_id = wpt.tenant_id AND wp.id = wpt.work_package_id \
         JOIN delivery.work_package_outcome_criterion oc \
           ON oc.tenant_id = wp.tenant_id \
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
    // DEV-TASK-140：交付指向表保留 project_id（= Task 的 Project 来源）；判据侧
    // FK 已换 (tenant_id, outcome_criterion_id)（uq_tcdr_pair 不变）。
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
    // DEV-TASK-140：Task 侧动作保持既有 project 审计（一致性：跨域引用表
    // project_id = Task 的 Project 来源）。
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
    // DEV-TASK-140：Task 侧 project_id 保留（r.project_id = Task 的 Project
    // 来源）；work_package_task / 判据侧换 tenant 锚（0077 membership PK
    // (tenant_id, task_id)，WP 根 (tenant_id, id)）。
    let rows: Vec<(Uuid, Uuid)> = sqlx::query_as(
        "SELECT r.task_criterion_id, r.outcome_criterion_id \
         FROM delivery.task_criterion_delivery_ref r \
         LEFT JOIN delivery.work_package_task wpt \
           ON wpt.tenant_id = r.tenant_id AND wpt.task_id = r.task_id \
         JOIN delivery.work_package_outcome_criterion oc \
           ON oc.tenant_id = r.tenant_id AND oc.id = r.outcome_criterion_id \
         WHERE r.tenant_id = $1 AND r.project_id = $2 AND r.task_id = $3 \
           AND (wpt.task_id IS NULL OR wpt.work_package_id <> oc.work_package_id \
                OR oc.work_package_revision_id <> \
                   (SELECT current_revision_id FROM delivery.work_package \
                     WHERE tenant_id = oc.tenant_id AND id = oc.work_package_id))",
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
    product_id: Uuid,
    work_package_id: Uuid,
) -> Result<Vec<Tr2Row>, PmWriteError> {
    // DEV-TASK-140：判据 project_id 已删（0077）；WP 侧上下文换 product 归属，
    // 交付方/分解方检查已按 tenant 锚。
    sqlx::query_as(
        "SELECT c.criterion_key \
         FROM delivery.work_package_outcome_criterion c \
         JOIN delivery.work_package w \
           ON w.tenant_id = c.tenant_id AND w.id = c.work_package_id \
         WHERE c.tenant_id = $1 AND w.product_id = $2 AND c.work_package_id = $3 \
           AND c.work_package_revision_id = w.current_revision_id AND c.required \
           AND NOT EXISTS (SELECT 1 FROM delivery.task_criterion_delivery_ref d \
                            WHERE d.tenant_id = c.tenant_id \
                              AND d.outcome_criterion_id = c.id) \
           AND NOT EXISTS (SELECT 1 FROM delivery.wp_criterion_decomposition_ref cd \
                            WHERE cd.tenant_id = c.tenant_id \
                              AND cd.parent_criterion_id = c.id)",
    )
    .bind(tenant_id)
    .bind(product_id)
    .bind(work_package_id)
    .fetch_all(pool)
    .await
    .map_err(PmWriteError::Db)
}

// ─────────────────────────────────────────────── 门禁挂载（§5，增量 2）

/// TR2 计划路径阻止面（§5；OD-05）：提交 Task Plan revision 时，本计划
/// 连接的 WorkPackage 当前修订中必需且无交付方的结果标准。计划连接 =
/// 任务书“指向”列命名的 WP（072 §7；首次提交即真实阻止）∪ 已物化任务
/// 回链的 WP。交付方在该时点的形态：类型化交付指向（物化后）、分解指向，
/// 或本计划修订“指向”列对该结果标准的交付承诺（经计划的路径上，计划
/// 内容即交付计划）。返回 (work_package_code, criterion_key)；非空 = 阻止。
#[allow(clippy::too_many_arguments)]
pub(crate) async fn tr2_block_for_plan(
    conn: &mut PgConnection,
    tenant_id: Uuid,
    project_id: Uuid,
    plan_id: Uuid,
    named_work_packages: &[Uuid],
    plan_named_criteria: &[Uuid],
) -> Result<Vec<(String, String)>, sqlx::Error> {
    // DEV-TASK-140：判据表 project_id 已删（0077）——范围由 WP 集合（任务回链 ∪
    // 指向列命名）界定；任务回链保留 Task 侧 project 过滤，membership 换
    // (tenant_id, task_id) 锚。
    sqlx::query_as(
        "SELECT w.code, c.criterion_key \
         FROM delivery.work_package_outcome_criterion c \
         JOIN delivery.work_package w \
           ON w.tenant_id = c.tenant_id AND w.id = c.work_package_id \
         WHERE c.tenant_id = $1 \
           AND c.work_package_revision_id = w.current_revision_id AND c.required \
           AND (w.id IN ( \
             SELECT DISTINCT wpt.work_package_id \
             FROM delivery.task t \
             JOIN delivery.work_package_task wpt \
               ON wpt.tenant_id = t.tenant_id AND wpt.task_id = t.id \
             WHERE t.tenant_id = $1 AND t.project_id = $2 \
               AND t.plan_revision_id IN ( \
                 SELECT id FROM plan.task_plan_revision WHERE plan_id = $3)) \
             OR w.id = ANY($4)) \
           AND NOT (c.id = ANY($5)) \
           AND NOT EXISTS (SELECT 1 FROM delivery.task_criterion_delivery_ref d \
                            WHERE d.tenant_id = c.tenant_id \
                              AND d.outcome_criterion_id = c.id) \
           AND NOT EXISTS (SELECT 1 FROM delivery.wp_criterion_decomposition_ref cd \
                            WHERE cd.tenant_id = c.tenant_id \
                              AND cd.parent_criterion_id = c.id) \
         ORDER BY w.code, c.criterion_key",
    )
    .bind(tenant_id)
    .bind(project_id)
    .bind(plan_id)
    .bind(named_work_packages)
    .bind(plan_named_criteria)
    .fetch_all(conn)
    .await
}

/// TR1 计划路径报告面（§5，只报告不阻止）：本计划连接的 WP 所 realize 的
/// 需求修订中，未覆盖 AC 与无下游指向的 realizes 链接，随计划审批材料呈现。
/// 连接来源同 TR2（指向列命名 ∪ 物化回链）。
pub(crate) async fn tr1_report_for_plan(
    conn: &mut PgConnection,
    tenant_id: Uuid,
    project_id: Uuid,
    plan_id: Uuid,
    named_work_packages: &[Uuid],
) -> Result<Vec<Tr1Row>, sqlx::Error> {
    // DEV-TASK-140：membership 换 (tenant_id, task_id) 锚；realizes 跨域合法
    // （0077 后 WP 可 realize 任意 Project 的 Requirement），pinned 集合不再按
    // 计划的 Project 过滤 work_package_requirement（活跃链接锚
    // (tenant_id, work_package_id, requirement_id) WHERE valid_to IS NULL）。
    sqlx::query_as(
        "WITH plan_wps AS ( \
           SELECT DISTINCT wpt.work_package_id \
           FROM delivery.task t \
           JOIN delivery.work_package_task wpt \
             ON wpt.tenant_id = t.tenant_id AND wpt.task_id = t.id \
           WHERE t.tenant_id = $1 AND t.project_id = $2 \
             AND t.plan_revision_id IN ( \
               SELECT id FROM plan.task_plan_revision WHERE plan_id = $3) \
           UNION \
           SELECT work_package_id FROM UNNEST($4::uuid[]) AS u(work_package_id)), \
         pinned AS ( \
           SELECT DISTINCT wpr.requirement_id, wpr.requirement_revision_id \
           FROM delivery.work_package_requirement wpr \
           JOIN plan_wps pw ON pw.work_package_id = wpr.work_package_id \
           WHERE wpr.tenant_id = $1 AND wpr.valid_to IS NULL), \
         acs AS ( \
           SELECT p.requirement_id, p.requirement_revision_id, \
                  item->>'id' AS ac_key \
           FROM pinned p \
           JOIN delivery.requirement_revision rr \
             ON rr.id = p.requirement_revision_id, \
                jsonb_array_elements(rr.content->'items') item \
           WHERE item->>'kind' = 'acceptance_criterion' \
             AND COALESCE(item->>'deleted', 'false') <> 'true') \
         SELECT 'ac_uncovered' AS kind, \
                'AC ' || a.ac_key || ' of requirement ' || a.requirement_id::text || \
                ' revision ' || a.requirement_revision_id::text || \
                ' has no upstream pointer' AS detail \
         FROM acs a \
         WHERE NOT EXISTS (SELECT 1 FROM delivery.wp_criterion_upstream_ref u \
                            WHERE u.tenant_id = $1 \
                              AND u.ac_item_key = a.ac_key \
                              AND u.requirement_revision_id = a.requirement_revision_id) \
         UNION ALL \
         SELECT 'realizes_no_downstream' AS kind, \
                'realizes link to requirement ' || p.requirement_id::text || \
                ' revision ' || p.requirement_revision_id::text || \
                ' has no upstream pointers' AS detail \
         FROM pinned p \
         WHERE NOT EXISTS (SELECT 1 FROM delivery.wp_criterion_upstream_ref u \
                            WHERE u.tenant_id = $1 \
                              AND u.requirement_revision_id = p.requirement_revision_id) \
         ORDER BY kind, detail",
    )
    .bind(tenant_id)
    .bind(project_id)
    .bind(plan_id)
    .bind(named_work_packages)
    .fetch_all(conn)
    .await
}

/// TR3 Task 契约检查（§5，OD-05）：交付类 Task（= 有主 WorkPackage 归属；
/// 无主 WP 的 Task 不在交付链上，与"交付对象需要才创建"的域现实一致，
/// 交付指向对其结构上不可能）的每条验收标准要么带交付指向，要么标为
/// "支撑性"并写明理由；且至少一条带交付指向。返回违规描述；空 = 通过。
/// 在调用方事务内执行（ready 受控转换点的单点执法检查）。
pub(crate) async fn tr3_task_contract_violations_conn(
    conn: &mut PgConnection,
    task_id: Uuid,
) -> Result<Vec<String>, sqlx::Error> {
    // DEV-TASK-140：Task 侧 tenant 保留；membership 锚改 (tenant_id, task_id)
    // （0077 PK），不再经 project 中转。
    let tenant_id: Option<Uuid> =
        sqlx::query_scalar("SELECT tenant_id FROM delivery.task WHERE id = $1")
            .bind(task_id)
            .fetch_optional(&mut *conn)
            .await?;
    let Some(tenant_id) = tenant_id else {
        return Ok(vec![]);
    };
    // 主归属存在才属交付链。
    let has_primary_wp: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM delivery.work_package_task \
          WHERE tenant_id = $1 AND task_id = $2)",
    )
    .bind(tenant_id)
    .bind(task_id)
    .fetch_one(&mut *conn)
    .await?;
    if !has_primary_wp {
        return Ok(vec![]);
    }
    // DEV-TASK-140：判据行过滤改 task_id + tenant（task_id 全局唯一）——unbound
    // Task 的判据行 project 为 NULL（0078 放宽），按 (project_id, task_id) 过滤
    // 会漏 NULL 行；对 Project-owned 任务行为等价。
    let rows: Vec<(i32, String, bool, bool)> = sqlx::query_as(
        "SELECT tc.ordinal, tc.text, \
                EXISTS (SELECT 1 FROM delivery.task_criterion_delivery_ref d \
                         WHERE d.tenant_id = tc.tenant_id \
                           AND d.task_criterion_id = tc.id) AS has_delivery_ref, \
                (tc.supportive \
                 AND COALESCE(btrim(tc.supportive_reason, ''), '') <> '') AS supportive_ok \
         FROM delivery.task_acceptance_criterion tc \
         WHERE tc.tenant_id = $1 AND tc.task_id = $2 \
         ORDER BY tc.ordinal",
    )
    .bind(tenant_id)
    .bind(task_id)
    .fetch_all(&mut *conn)
    .await?;
    let mut violations = Vec::new();
    let mut delivered = 0usize;
    for (ordinal, text, has_ref, supportive_ok) in rows {
        if has_ref {
            delivered += 1;
        } else if !supportive_ok {
            violations.push(format!(
                "AC#{ordinal} {:?} has neither a delivery ref nor a supportive flag with reason",
                text
            ));
        }
    }
    if delivered == 0 {
        violations.push("task has no acceptance criterion with a delivery ref".to_string());
    }
    Ok(violations)
}

/// TR3 ready 单点执法闸（命令通道与 UI 直写两个 ready 入口共用）。
/// 返回 Some(违规列表) = 阻止。
pub(crate) async fn tr3_ready_gate(
    conn: &mut PgConnection,
    task_id: Uuid,
) -> Result<Option<Vec<String>>, sqlx::Error> {
    let violations = tr3_task_contract_violations_conn(conn, task_id).await?;
    Ok((!violations.is_empty()).then_some(violations))
}

/// 支撑性标记（§5 TR3 的另一分支；OD-04）：零交付指向的验收标准标为
/// "支撑性"必须写明理由；取消支撑性时清空理由。
pub async fn mark_criterion_supportive(
    pool: &PgPool,
    tenant_id: Uuid,
    project_id: Uuid,
    task_criterion_id: Uuid,
    supportive: bool,
    reason: Option<&str>,
    actor_principal_id: Uuid,
) -> Result<(), PmWriteError> {
    let trimmed = reason.map(str::trim).filter(|r| !r.is_empty());
    if supportive && trimmed.is_none() {
        return Err(PmWriteError::ValidationMsg(
            "supportive criteria require a non-empty supportive_reason".to_string(),
        ));
    }
    let mut tx = pool.begin().await.map_err(PmWriteError::Db)?;
    // DEV-TASK-140：按 (tenant_id, id) 过滤（id 全局唯一）——unbound Task 的
    // 判据行 project 为 NULL（0078 放宽），按 project 过滤会漏行；Task 侧
    // project 参数语义保留（审计口径）。
    let updated = sqlx::query(
        "UPDATE delivery.task_acceptance_criterion \
         SET supportive = $3, \
             supportive_reason = CASE WHEN $3 THEN $4 ELSE NULL END \
         WHERE tenant_id = $1 AND id = $2",
    )
    .bind(tenant_id)
    .bind(task_criterion_id)
    .bind(supportive)
    .bind(trimmed)
    .execute(&mut *tx)
    .await
    .map_err(PmWriteError::Db)?;
    if updated.rows_affected() == 0 {
        return Err(PmWriteError::ValidationMsg(
            "task acceptance criterion not found".to_string(),
        ));
    }
    append_audit(
        &mut tx,
        project_id,
        &crate::actor::AuditActor::principal(actor_principal_id),
        "work_package.criterion_supportive_marked",
        "task_acceptance_criterion",
        Some(task_criterion_id),
    )
    .await?;
    tx.commit().await.map_err(PmWriteError::Db)?;
    Ok(())
}

// ─────────────────────────────────────────────── §6 按编号查影响（增量 3）

/// 影响清单行（§6 第 3 步）。派生只读；`pending_decision`（待决定）恒空，
/// 处置由规划会话在既有规划操作中选择并记录（DEV-决策-003 §32.3 第 5 条），
/// 系统不在清单中填写。
#[derive(Debug, serde::Serialize, sqlx::FromRow)]
pub struct ImpactRow {
    /// 需求 AC 条目键（本清单的驱动编号）
    pub item_key: String,
    /// `direct`（确定影响：条目内容变化）| `referenced`（待验证影响：引用变化条目）
    pub impact_kind: String,
    /// `content_changed` | `added` | `deleted` | `referenced`
    pub change_kind: String,
    pub work_package_id: Uuid,
    pub work_package_code: String,
    pub work_package_revision_id: Uuid,
    pub criterion_id: Uuid,
    pub criterion_key: String,
    /// 经交付指向下行的交付 Task 及其状态（分解路径为空）
    pub task_id: Option<Uuid>,
    pub task_status: Option<String>,
    /// 经分解指向下行的子包判据及其聚合（交付路径为空）
    pub child_criterion_id: Option<Uuid>,
    pub child_criterion_key: Option<String>,
    pub child_work_package_id: Option<Uuid>,
    pub child_work_package_code: Option<String>,
    /// 该结果标准已登记的证据数
    pub evidence_count: i64,
    /// 最新一次确定性评估对该判据的判定
    pub latest_verdict: Option<String>,
    /// 受影响的 Milestone 验收记录引用（按证据身份元组匹配）
    pub milestone_refs: Vec<String>,
    pub pending_decision: Option<String>,
}

/// 两个需求修订的条目闭包（072 §6 第 1 步；071 §7.3 编号与删除留痕规则；
/// DEV-决策-012 U-1d）。返回 (item_key, impact_kind, change_kind)。
///
/// 确定影响（`direct`）：内容变化的条目——新增（`added`）、删除或留痕
/// （`deleted`）、其余不等（`content_changed`）。条目相等按解析后的条目
/// 结构比较，缺省字段与显式写出的缺省值视为相等（072 §6 留给实现设计的
/// 规范化方法）；条目级拆分或合并按删除加新增处理（071 §7.3 第 5 条）。
///
/// 待验证影响（`referenced`）：新修订内引用了闭包中条目的条目，沿引用
/// **传递**到不动点。只走一跳不够：071 §9 的形态是 `AC`→`EX`→`R`，规则
/// 变更要经例子才到达验收标准，而下游的上游指向以验收标准为键。引用边表
/// 与 071 C8 相同（`ClarityItem::outgoing_references`）；已删除留痕的条目
/// 不作为引用方参与。
#[allow(clippy::type_complexity)]
async fn requirement_item_closure(
    pool: &PgPool,
    tenant_id: Uuid,
    project_id: Uuid,
    requirement_id: Uuid,
    from_revision_id: Uuid,
    to_revision_id: Uuid,
) -> Result<Vec<(String, String, String)>, PmWriteError> {
    #[derive(sqlx::FromRow)]
    struct RevContent {
        id: Uuid,
        content: serde_json::Value,
    }
    let rows: Vec<RevContent> = sqlx::query_as(
        "SELECT id, content \
         FROM delivery.requirement_revision \
         WHERE tenant_id = $1 AND project_id = $2 AND requirement_id = $3 \
           AND id IN ($4, $5)",
    )
    .bind(tenant_id)
    .bind(project_id)
    .bind(requirement_id)
    .bind(from_revision_id)
    .bind(to_revision_id)
    .fetch_all(pool)
    .await
    .map_err(PmWriteError::Db)?;
    if rows.len() != 2 {
        return Err(PmWriteError::ValidationMsg(
            "both revisions must exist and belong to the requirement".to_string(),
        ));
    }
    // IN 不保证行序，按 id 取新旧修订。
    let content_of = |rev: Uuid| -> Result<serde_json::Value, PmWriteError> {
        rows.iter()
            .find(|r| r.id == rev)
            .map(|r| r.content.clone())
            .ok_or_else(|| PmWriteError::ValidationMsg("revision not found".to_string()))
    };
    let from_items = crate::requirement_clarity::parse_items(&content_of(from_revision_id)?)
        .map_err(PmWriteError::ValidationMsg)?;
    let to_items = crate::requirement_clarity::parse_items(&content_of(to_revision_id)?)
        .map_err(PmWriteError::ValidationMsg)?;
    let from_map: std::collections::HashMap<&str, &crate::requirement_clarity::ClarityItem> =
        from_items.iter().map(|i| (i.id.as_str(), i)).collect();
    let to_map: std::collections::HashMap<&str, &crate::requirement_clarity::ClarityItem> =
        to_items.iter().map(|i| (i.id.as_str(), i)).collect();

    let mut closure: std::collections::BTreeMap<String, (String, String)> = Default::default();
    // 确定影响。
    for (k, f) in &from_map {
        match to_map.get(k) {
            None => {
                closure.insert((*k).to_string(), ("direct".into(), "deleted".into()));
            }
            Some(t) if t.deleted => {
                closure.insert((*k).to_string(), ("direct".into(), "deleted".into()));
            }
            Some(t) if **t != **f => {
                closure.insert(
                    (*k).to_string(),
                    ("direct".into(), "content_changed".into()),
                );
            }
            Some(_) => {}
        }
    }
    for k in to_map.keys() {
        if !from_map.contains_key(k) {
            closure.insert((*k).to_string(), ("direct".into(), "added".into()));
        }
    }
    // 待验证影响：沿引用传递到不动点。
    loop {
        let mut grew = false;
        for (k, t) in &to_map {
            if t.deleted || closure.contains_key(*k) {
                continue;
            }
            if t.outgoing_references().any(|r| closure.contains_key(r)) {
                closure.insert((*k).to_string(), ("referenced".into(), "referenced".into()));
                grew = true;
            }
        }
        if !grew {
            break;
        }
    }
    Ok(closure
        .into_iter()
        .map(|(k, (impact_kind, change_kind))| (k, impact_kind, change_kind))
        .collect())
}

/// §6 影响清单（需求修订对比输入）：闭包 → 沿指向下行（交付指向 →
/// Task；分解指向 → 子包判据）→ 输出清单。只读派生，不改变任何 Task
/// 的状态、授权或指向（§6 第 4 步；无处置记录的行由读模型另行标记）。
#[allow(clippy::too_many_arguments)]
pub async fn impact_of_requirement_revision_change(
    pool: &PgPool,
    tenant_id: Uuid,
    project_id: Uuid,
    requirement_id: Uuid,
    from_revision_id: Uuid,
    to_revision_id: Uuid,
) -> Result<Vec<ImpactRow>, PmWriteError> {
    let closure = requirement_item_closure(
        pool,
        tenant_id,
        project_id,
        requirement_id,
        from_revision_id,
        to_revision_id,
    )
    .await?;
    if closure.is_empty() {
        return Ok(vec![]);
    }
    let keys: Vec<String> = closure.iter().map(|(k, _, _)| k.clone()).collect();
    let kind_of = |k: &str| {
        closure
            .iter()
            .find(|(key, _, _)| key == k)
            .map(|(_, i, c)| (i.clone(), c.clone()))
            .unwrap_or_else(|| ("direct".to_string(), "content_changed".to_string()))
    };

    // 受影响的上游指向 → 结果标准（钉在旧修订上的指向按 §13.2 不改写）。
    // DEV-TASK-140：u.project_id = Requirement 的 Project 来源（保留过滤）；
    // 判据/WP join 换 tenant 锚（0077）。
    let refs: Vec<(String, Uuid, String, Uuid, Uuid, String)> = sqlx::query_as(
        "SELECT u.ac_item_key, c.id, c.criterion_key, c.work_package_revision_id, \
                w.id, w.code \
         FROM delivery.wp_criterion_upstream_ref u \
         JOIN delivery.work_package_outcome_criterion c \
           ON c.tenant_id = u.tenant_id AND c.id = u.outcome_criterion_id \
         JOIN delivery.work_package w \
           ON w.tenant_id = u.tenant_id AND w.id = u.work_package_id \
         WHERE u.tenant_id = $1 AND u.project_id = $2 \
           AND u.requirement_id = $3 AND u.requirement_revision_id = $4 \
           AND u.ac_item_key = ANY($5) \
         ORDER BY u.ac_item_key, w.code, c.criterion_key",
    )
    .bind(tenant_id)
    .bind(project_id)
    .bind(requirement_id)
    .bind(from_revision_id)
    .bind(&keys)
    .fetch_all(pool)
    .await
    .map_err(PmWriteError::Db)?;
    if refs.is_empty() {
        return Ok(vec![]);
    }
    let criterion_ids: Vec<Uuid> = refs.iter().map(|(_, c, _, _, _, _)| *c).collect();

    // 批量下行（避免逐判据 N+1）：交付 Task、分解子判据、证据数、最新判定、
    // Milestone 验收引用（按证据身份元组匹配）。DEV-TASK-140：跨域合法后，
    // 下行交付 Task / 分解子包 / 证据 / 评估不再按 Requirement 的 Project
    // 过滤（对端各自保留其 Project 来源语义）。
    let tasks: Vec<(Uuid, Uuid, String)> = sqlx::query_as(
        "SELECT d.outcome_criterion_id, t.id, t.status \
         FROM delivery.task_criterion_delivery_ref d \
         JOIN delivery.task t \
           ON t.tenant_id = d.tenant_id AND t.project_id = d.project_id AND t.id = d.task_id \
         WHERE d.tenant_id = $1 \
           AND d.outcome_criterion_id = ANY($2) \
         ORDER BY d.outcome_criterion_id, t.created_at",
    )
    .bind(tenant_id)
    .bind(&criterion_ids)
    .fetch_all(pool)
    .await
    .map_err(PmWriteError::Db)?;
    let children: Vec<(Uuid, Uuid, String, Uuid, String)> = sqlx::query_as(
        "SELECT cd.parent_criterion_id, cc.id, cc.criterion_key, cw.id, cw.code \
         FROM delivery.wp_criterion_decomposition_ref cd \
         JOIN delivery.work_package_outcome_criterion cc \
           ON cc.tenant_id = cd.tenant_id AND cc.id = cd.child_criterion_id \
         JOIN delivery.work_package cw \
           ON cw.tenant_id = cd.tenant_id AND cw.id = cd.child_work_package_id \
         WHERE cd.tenant_id = $1 \
           AND cd.parent_criterion_id = ANY($2) \
         ORDER BY cd.parent_criterion_id, cw.code",
    )
    .bind(tenant_id)
    .bind(&criterion_ids)
    .fetch_all(pool)
    .await
    .map_err(PmWriteError::Db)?;
    let evidence_counts: Vec<(Uuid, i64)> = sqlx::query_as(
        "SELECT outcome_criterion_id, count(*) \
         FROM delivery.work_package_evidence \
         WHERE tenant_id = $1 \
           AND outcome_criterion_id = ANY($2) \
         GROUP BY outcome_criterion_id",
    )
    .bind(tenant_id)
    .bind(&criterion_ids)
    .fetch_all(pool)
    .await
    .map_err(PmWriteError::Db)?;
    let verdicts: Vec<(Uuid, String)> = sqlx::query_as(
        "SELECT DISTINCT ON (ec.outcome_criterion_id) \
                ec.outcome_criterion_id, ec.verdict \
         FROM delivery.work_package_outcome_evaluation_criterion ec \
         JOIN delivery.work_package_outcome_evaluation e \
           ON e.tenant_id = ec.tenant_id AND e.id = ec.evaluation_id \
         WHERE ec.tenant_id = $1 \
           AND ec.outcome_criterion_id = ANY($2) \
         ORDER BY ec.outcome_criterion_id, e.evaluation_no DESC",
    )
    .bind(tenant_id)
    .bind(&criterion_ids)
    .fetch_all(pool)
    .await
    .map_err(PmWriteError::Db)?;
    // DEV-TASK-140：证据表 project_id 已删——身份元组 join 只按 tenant 配对；
    // milestone_acceptance_evidence（0071 族）保留 project 侧列不动。
    let milestone_refs: Vec<(Uuid, Vec<String>)> = sqlx::query_as(
        "SELECT e.outcome_criterion_id, \
                array_agg(DISTINCT 'milestone:' || mae.milestone_id::text || \
                          ':acceptance:' || mae.milestone_acceptance_id::text) \
         FROM delivery.milestone_acceptance_evidence mae \
         JOIN delivery.work_package_evidence e \
           ON e.tenant_id = mae.tenant_id \
          AND e.evidence_domain = mae.evidence_domain \
          AND e.evidence_type = mae.evidence_type \
          AND e.evidence_id = mae.evidence_id \
          AND COALESCE(e.evidence_revision_id, '') = COALESCE(mae.evidence_revision_id, '') \
         WHERE e.tenant_id = $1 \
           AND e.outcome_criterion_id = ANY($2) \
         GROUP BY e.outcome_criterion_id",
    )
    .bind(tenant_id)
    .bind(&criterion_ids)
    .fetch_all(pool)
    .await
    .map_err(PmWriteError::Db)?;

    let mut rows: Vec<ImpactRow> = Vec::new();
    for (ac_key, criterion_id, crit_key, wp_rev, wp_id, wp_code) in refs {
        let (impact_kind, change_kind) = kind_of(&ac_key);
        let crit_tasks: Vec<(Uuid, String)> = tasks
            .iter()
            .filter(|(c, _, _)| c == &criterion_id)
            .map(|(_, t, s)| (*t, s.clone()))
            .collect();
        let crit_children: Vec<(Uuid, String, Uuid, String)> = children
            .iter()
            .filter(|(p, _, _, _, _)| p == &criterion_id)
            .map(|(_, cc, ck, cwid, ccode)| (*cc, ck.clone(), *cwid, ccode.clone()))
            .collect();
        let evidence_count = evidence_counts
            .iter()
            .find(|(c, _)| c == &criterion_id)
            .map(|(_, n)| *n)
            .unwrap_or(0);
        let latest_verdict = verdicts
            .iter()
            .find(|(c, _)| c == &criterion_id)
            .map(|(_, v)| v.clone());
        let mrefs = milestone_refs
            .iter()
            .find(|(c, _)| c == &criterion_id)
            .map(|(_, r)| r.clone())
            .unwrap_or_default();

        let mut push = |task: Option<(Uuid, String)>,
                        child: Option<(Uuid, String, Uuid, String)>| {
            rows.push(ImpactRow {
                item_key: ac_key.clone(),
                impact_kind: impact_kind.clone(),
                change_kind: change_kind.clone(),
                work_package_id: wp_id,
                work_package_code: wp_code.clone(),
                work_package_revision_id: wp_rev,
                criterion_id,
                criterion_key: crit_key.clone(),
                task_id: task.as_ref().map(|t| t.0),
                task_status: task.as_ref().map(|t| t.1.clone()),
                child_criterion_id: child.as_ref().map(|c| c.0),
                child_criterion_key: child.as_ref().map(|c| c.1.clone()),
                child_work_package_id: child.as_ref().map(|c| c.2),
                child_work_package_code: child.as_ref().map(|c| c.3.clone()),
                evidence_count,
                latest_verdict: latest_verdict.clone(),
                milestone_refs: mrefs.clone(),
                pending_decision: None,
            });
        };
        if crit_tasks.is_empty() && crit_children.is_empty() {
            push(None, None);
            continue;
        }
        for t in &crit_tasks {
            push(Some(t.clone()), None);
        }
        for c in &crit_children {
            push(None, Some(c.clone()));
        }
    }
    Ok(rows)
}

/// §6 报告输入的查表行：交付该 AC 的 Task、它的证据、当时钉住的上游修订
/// （有了这些才能对照判断问题出在实现、任务书还是上游内容；判定方法不在
/// 本稿范围）。一行 = 一条（上游指向 × 交付 Task）；无交付 Task 时 task
/// 列为空但仍列出判据与证据。
#[derive(Debug, serde::Serialize, sqlx::FromRow)]
pub struct DeliveryLookupRow {
    pub requirement_revision_id: Uuid,
    pub ac_item_key: String,
    pub work_package_id: Uuid,
    pub work_package_code: String,
    pub work_package_revision_id: Uuid,
    pub criterion_id: Uuid,
    pub criterion_key: String,
    pub task_id: Option<Uuid>,
    pub task_status: Option<String>,
    /// 该结果标准的全部证据 id（含已失效——失效状态另行查失效表）
    pub evidence_ids: Vec<Uuid>,
}

/// 按编号查交付（§6 末段）：输入一个 AC 条目键，给出交付链与证据。
pub async fn lookup_deliverers_by_item_key(
    pool: &PgPool,
    tenant_id: Uuid,
    project_id: Uuid,
    requirement_id: Uuid,
    ac_item_key: &str,
) -> Result<Vec<DeliveryLookupRow>, PmWriteError> {
    // DEV-TASK-140：u.project_id = Requirement 的 Project 来源（保留过滤）；
    // 判据/WP/证据 join 换 tenant 锚；交付 Task 跨域合法——不再按 Requirement
    // 的 Project 过滤 task_criterion_delivery_ref（Task 侧配对保留）。
    sqlx::query_as(
        "SELECT u.requirement_revision_id, u.ac_item_key, \
                w.id AS work_package_id, w.code AS work_package_code, \
                c.work_package_revision_id, c.id AS criterion_id, c.criterion_key, \
                t.id AS task_id, t.status AS task_status, \
                COALESCE((SELECT array_agg(e.id) FROM delivery.work_package_evidence e \
                           WHERE e.tenant_id = u.tenant_id \
                             AND e.outcome_criterion_id = c.id), '{}'::uuid[]) \
                AS evidence_ids \
         FROM delivery.wp_criterion_upstream_ref u \
         JOIN delivery.work_package_outcome_criterion c \
           ON c.tenant_id = u.tenant_id AND c.id = u.outcome_criterion_id \
         JOIN delivery.work_package w \
           ON w.tenant_id = u.tenant_id AND w.id = u.work_package_id \
         LEFT JOIN delivery.task_criterion_delivery_ref d \
           ON d.tenant_id = u.tenant_id AND d.outcome_criterion_id = c.id \
         LEFT JOIN delivery.task t \
           ON t.tenant_id = d.tenant_id AND t.project_id = d.project_id AND t.id = d.task_id \
         WHERE u.tenant_id = $1 AND u.project_id = $2 \
           AND u.requirement_id = $3 AND u.ac_item_key = $4 \
         ORDER BY w.code, c.criterion_key",
    )
    .bind(tenant_id)
    .bind(project_id)
    .bind(requirement_id)
    .bind(ac_item_key)
    .fetch_all(pool)
    .await
    .map_err(PmWriteError::Db)
}
