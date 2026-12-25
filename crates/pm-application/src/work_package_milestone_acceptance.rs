//! 里程碑验收：基线提议与批准（DEV-TASK-081 增量 1）。
//!
//! 设计契约：DEV-计划-005 v0.5 §6.4（Owner 确认规则，DEV-决策-003 §27——任一
//! 活跃人类项目成员一次确认足够，无特殊角色）、DEV-计划-006 §8（验收证据
//! 类型化信封，可引用已通过 WP 评估）、DEV-计划-002 §4.10 / 0071 表族。
//! 基线修订不可变：提议后判据不得改写，重提走新修订号；批准（draft→approved）
//! 以预期 content_hash 做乐观核验，与 `current_acceptance_revision_id` 指针
//! 更新同一事务（0071：指针更新与 Milestone 乐观 CAS 同事务，应用服务承载）。
//! 正式验收（SignAcceptance 单事务扩展）在增量 2。
//!
//! DEV-TASK-140：Milestone/验收族保持 Project 域（0077/0078 未触及 0071 表族），
//! 本模块各入口的 `project_id` 均为 Milestone 侧 Project 来源（保留），不涉及
//! WP 侧 Product 上下文。WP（Product 域）↔ Milestone 跨域关联合法（0077 后
//! `work_package_milestone` 的 WP 侧 FK 改 (tenant_id, work_package_id)，不再
//! 要求同 Project）；本模块不含该关联的写入与其同 Project 校验（无此类代码）。
//! 审计一致性：本模块动作均为 Milestone 域动作，保持既有 project 审计
//! （append_audit / append_audit_with_after，tenant 由 Milestone 的 project
//! 行派生），不换 Product 变体。

use sqlx::PgPool;
use uuid::Uuid;

use crate::actor::AuditActor;
use crate::pm_write::{append_audit, content_hash_of, PmWriteError};

/// 基线提议：判据集（不可变，随修订冻结）。
#[derive(Debug, serde::Deserialize, serde::Serialize)]
pub struct ProposeAcceptanceBaselineRequest {
    pub criteria: Vec<AcceptanceBaselineCriterion>,
    #[serde(default)]
    pub change_reason: Option<String>,
}

#[derive(Debug, serde::Deserialize, serde::Serialize)]
pub struct AcceptanceBaselineCriterion {
    pub criterion_key: String,
    pub ordinal: i32,
    #[serde(default)]
    pub required: bool,
    /// 上游条目编号锚点（072 U-2 预留，本任务只存不解析）。
    #[serde(default)]
    pub criterion_ref: Option<String>,
}

/// 提议验收基线（人类门）：新修订号 = 当前最大 + 1，draft；判据随修订冻结。
/// DEV-TASK-140：`project_id` = Milestone 侧 Project 来源（保留；0071 表族
/// schema 未变，SQL 不动）。
#[allow(clippy::too_many_arguments)]
pub async fn propose_acceptance_baseline(
    pool: &PgPool,
    tenant_id: Uuid,
    project_id: Uuid,
    milestone_id: Uuid,
    req: &ProposeAcceptanceBaselineRequest,
    actor_principal_id: Uuid,
) -> Result<Uuid, PmWriteError> {
    if req.criteria.is_empty() {
        return Err(PmWriteError::ValidationMsg(
            "acceptance baseline needs at least one criterion".to_string(),
        ));
    }
    let mut seen = std::collections::BTreeSet::new();
    for c in &req.criteria {
        if c.criterion_key.trim().is_empty() {
            return Err(PmWriteError::ValidationMsg(
                "criterion_key must be non-empty".to_string(),
            ));
        }
        if c.ordinal < 1 {
            return Err(PmWriteError::ValidationMsg(
                "criterion ordinal must be >= 1".to_string(),
            ));
        }
        if !seen.insert(c.criterion_key.clone()) {
            return Err(PmWriteError::ValidationMsg(format!(
                "duplicate criterion_key {:?} in baseline",
                c.criterion_key
            )));
        }
    }
    let content_hash = content_hash_of(&serde_json::json!({
        "criteria": req.criteria,
        "change_reason": req.change_reason,
    }));

    let mut tx = pool.begin().await.map_err(PmWriteError::Db)?;
    // 里程碑存在（行锁：修订号分配与指针更新互斥）。
    let locked: Option<(Uuid, i64)> = sqlx::query_as(
        "SELECT tenant_id, revision FROM delivery.milestone \
          WHERE tenant_id = $1 AND project_id = $2 AND id = $3 FOR UPDATE",
    )
    .bind(tenant_id)
    .bind(project_id)
    .bind(milestone_id)
    .fetch_optional(&mut *tx)
    .await
    .map_err(PmWriteError::Db)?;
    let Some((_row_tenant, _milestone_revision)) = locked else {
        return Err(PmWriteError::ValidationMsg(
            "milestone not found".to_string(),
        ));
    };
    let no: i32 = sqlx::query_scalar(
        "SELECT COALESCE(MAX(acceptance_revision_no), 0) + 1 \
         FROM delivery.milestone_acceptance_revision \
         WHERE tenant_id = $1 AND project_id = $2 AND milestone_id = $3",
    )
    .bind(tenant_id)
    .bind(project_id)
    .bind(milestone_id)
    .fetch_one(&mut *tx)
    .await
    .map_err(PmWriteError::Db)?;
    let revision_id: Uuid = sqlx::query_scalar(
        "INSERT INTO delivery.milestone_acceptance_revision \
         (tenant_id, project_id, milestone_id, acceptance_revision_no, baseline_status, \
          content_hash, change_reason, created_by) \
         VALUES ($1, $2, $3, $4, 'draft', $5, $6, $7) RETURNING id",
    )
    .bind(tenant_id)
    .bind(project_id)
    .bind(milestone_id)
    .bind(no)
    .bind(&content_hash)
    .bind(req.change_reason.as_deref())
    .bind(actor_principal_id)
    .fetch_one(&mut *tx)
    .await
    .map_err(PmWriteError::Db)?;
    for c in &req.criteria {
        sqlx::query(
            "INSERT INTO delivery.milestone_acceptance_criterion \
             (tenant_id, project_id, milestone_id, acceptance_revision_id, \
              criterion_key, ordinal, required, criterion_ref) \
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8)",
        )
        .bind(tenant_id)
        .bind(project_id)
        .bind(milestone_id)
        .bind(revision_id)
        .bind(c.criterion_key.trim())
        .bind(c.ordinal)
        .bind(c.required)
        .bind(c.criterion_ref.as_deref())
        .execute(&mut *tx)
        .await
        .map_err(PmWriteError::Db)?;
    }
    append_audit(
        &mut tx,
        project_id,
        &AuditActor::principal(actor_principal_id),
        "milestone.acceptance_baseline_proposed",
        "milestone",
        Some(milestone_id),
    )
    .await?;
    tx.commit().await.map_err(PmWriteError::Db)?;
    Ok(revision_id)
}

/// 批准验收基线（人类红线门）：draft→approved，预期 content_hash 乐观核验，
/// `current_acceptance_revision_id` 指针同事务切换（同一事务内重复批准幂等
/// 返回，指针已指向时不再改写）。
#[allow(clippy::too_many_arguments)]
pub async fn approve_acceptance_baseline(
    pool: &PgPool,
    tenant_id: Uuid,
    project_id: Uuid,
    milestone_id: Uuid,
    acceptance_revision_id: Uuid,
    expected_content_hash: &str,
    actor_principal_id: Uuid,
) -> Result<(), PmWriteError> {
    let mut tx = pool.begin().await.map_err(PmWriteError::Db)?;
    let row: Option<(String, String)> = sqlx::query_as(
        "SELECT baseline_status, content_hash \
         FROM delivery.milestone_acceptance_revision \
         WHERE tenant_id = $1 AND project_id = $2 AND milestone_id = $3 AND id = $4 \
         FOR UPDATE",
    )
    .bind(tenant_id)
    .bind(project_id)
    .bind(milestone_id)
    .bind(acceptance_revision_id)
    .fetch_optional(&mut *tx)
    .await
    .map_err(PmWriteError::Db)?;
    let Some((status, content_hash)) = row else {
        return Err(PmWriteError::ValidationMsg(
            "acceptance revision not found".to_string(),
        ));
    };
    if status == "approved" {
        // 幂等重放：同一基线重复批准返回成功，但哈希不符仍是冲突。
        if content_hash != expected_content_hash {
            return Err(PmWriteError::Conflict("baseline content hash mismatch"));
        }
        tx.commit().await.map_err(PmWriteError::Db)?;
        return Ok(());
    }
    if status != "draft" {
        return Err(PmWriteError::Conflict(
            "only draft acceptance baselines can be approved",
        ));
    }
    if content_hash != expected_content_hash {
        return Err(PmWriteError::Conflict("baseline content hash mismatch"));
    }
    // 里程碑行锁：指针切换与聚合状态互斥（0071 指针注释）。
    let milestone_locked: Option<i64> = sqlx::query_scalar(
        "SELECT revision FROM delivery.milestone \
          WHERE tenant_id = $1 AND project_id = $2 AND id = $3 FOR UPDATE",
    )
    .bind(tenant_id)
    .bind(project_id)
    .bind(milestone_id)
    .fetch_optional(&mut *tx)
    .await
    .map_err(PmWriteError::Db)?;
    if milestone_locked.is_none() {
        return Err(PmWriteError::ValidationMsg(
            "milestone not found".to_string(),
        ));
    }
    sqlx::query(
        "UPDATE delivery.milestone_acceptance_revision \
         SET baseline_status = 'approved' \
         WHERE tenant_id = $1 AND project_id = $2 AND milestone_id = $3 AND id = $4",
    )
    .bind(tenant_id)
    .bind(project_id)
    .bind(milestone_id)
    .bind(acceptance_revision_id)
    .execute(&mut *tx)
    .await
    .map_err(PmWriteError::Db)?;
    sqlx::query(
        "UPDATE delivery.milestone \
         SET current_acceptance_revision_id = $4 \
         WHERE tenant_id = $1 AND project_id = $2 AND id = $3",
    )
    .bind(tenant_id)
    .bind(project_id)
    .bind(milestone_id)
    .bind(acceptance_revision_id)
    .execute(&mut *tx)
    .await
    .map_err(PmWriteError::Db)?;
    append_audit(
        &mut tx,
        project_id,
        &AuditActor::principal(actor_principal_id),
        "milestone.acceptance_baseline_approved",
        "milestone",
        Some(milestone_id),
    )
    .await?;
    tx.commit().await.map_err(PmWriteError::Db)?;
    Ok(())
}

/// 重开已验收里程碑（DEV-计划-005 §6.4；DEV-决策-003 §27）：理由强制；
/// 审计标识行为人、时间与此前验收；历史验收记录不抹除、不改写；聚合指针
/// 保留指向当前 approved 基线（重开后再验收沿用或换新基线）。
#[allow(clippy::too_many_arguments)]
pub async fn reopen_milestone(
    pool: &PgPool,
    tenant_id: Uuid,
    project_id: Uuid,
    milestone_id: Uuid,
    reason: &str,
    expected_revision: i64,
    actor_principal_id: Uuid,
) -> Result<i64, PmWriteError> {
    let reason = reason.trim();
    if reason.is_empty() {
        return Err(PmWriteError::ValidationMsg(
            "reopen requires a mandatory reason".to_string(),
        ));
    }
    let mut tx = pool.begin().await.map_err(PmWriteError::Db)?;
    let row: Option<(String, i64, Option<Uuid>)> = sqlx::query_as(
        "SELECT status, revision, current_acceptance_revision_id FROM delivery.milestone           WHERE tenant_id = $1 AND project_id = $2 AND id = $3 FOR UPDATE",
    )
    .bind(tenant_id)
    .bind(project_id)
    .bind(milestone_id)
    .fetch_optional(&mut *tx)
    .await
    .map_err(PmWriteError::Db)?;
    let Some((status, revision, current_baseline)) = row else {
        return Err(PmWriteError::ValidationMsg(
            "milestone not found".to_string(),
        ));
    };
    if revision != expected_revision {
        return Err(PmWriteError::Conflict("milestone revision conflict"));
    }
    if status != "accepted" {
        return Err(PmWriteError::Conflict(
            "only an accepted milestone can be reopened",
        ));
    }
    // 此前验收（历史标识：行为人/时间），进审计载荷。
    let prior: Option<(Uuid, Uuid, chrono::DateTime<chrono::Utc>)> = sqlx::query_as(
        "SELECT a.id, a.accepted_by, a.accepted_at          FROM delivery.milestone_acceptance a          WHERE a.tenant_id = $1 AND a.project_id = $2 AND a.milestone_id = $3          ORDER BY a.accepted_at DESC LIMIT 1",
    )
    .bind(tenant_id)
    .bind(project_id)
    .bind(milestone_id)
    .fetch_optional(&mut *tx)
    .await
    .map_err(PmWriteError::Db)?;
    sqlx::query(
        "UPDATE delivery.milestone SET status = 'planned', revision = revision + 1           WHERE tenant_id = $1 AND project_id = $2 AND id = $3",
    )
    .bind(tenant_id)
    .bind(project_id)
    .bind(milestone_id)
    .execute(&mut *tx)
    .await
    .map_err(PmWriteError::Db)?;
    let resulting_revision = revision + 1;
    let after = serde_json::json!({
        "status": "planned",
        "revision": resulting_revision,
        "reopen_reason": reason,
        "prior_acceptance": prior.as_ref().map(|(id, by, at)| serde_json::json!({
            "acceptance_id": id,
            "accepted_by": by,
            "accepted_at": at.to_rfc3339(),
        })),
        "current_baseline_revision": current_baseline,
    });
    crate::pm_write::append_audit_with_after(
        &mut tx,
        project_id,
        &AuditActor::principal(actor_principal_id),
        "milestone.reopened",
        "milestone",
        Some(milestone_id),
        after,
    )
    .await?;
    tx.commit().await.map_err(PmWriteError::Db)?;
    Ok(resulting_revision)
}

/// 验收记录读模型（§6.4：历史验收保持可见；每条验收含其证据）。
#[derive(Debug, serde::Serialize, sqlx::FromRow)]
pub struct AcceptanceRecordView {
    pub id: Uuid,
    pub acceptance_revision_id: Uuid,
    pub acceptance_revision_no: i32,
    pub accepted_by: Uuid,
    pub accepted_at: chrono::DateTime<chrono::Utc>,
    pub expected_milestone_revision: i64,
    pub decision_reason: Option<String>,
}

#[derive(Debug, serde::Serialize, sqlx::FromRow)]
pub struct AcceptanceEvidenceView {
    pub milestone_acceptance_id: Uuid,
    pub criterion_key: Option<String>,
    pub evidence_domain: String,
    pub evidence_type: String,
    pub evidence_id: String,
    pub evidence_revision_id: Option<String>,
    pub evidence_uri: Option<String>,
    pub content_hash: String,
}

pub async fn list_acceptances(
    pool: &PgPool,
    tenant_id: Uuid,
    project_id: Uuid,
    milestone_id: Uuid,
) -> Result<(Vec<AcceptanceRecordView>, Vec<AcceptanceEvidenceView>), PmWriteError> {
    let records: Vec<AcceptanceRecordView> = sqlx::query_as(
        "SELECT a.id, a.acceptance_revision_id, r.acceptance_revision_no, a.accepted_by,                 a.accepted_at, a.expected_milestone_revision, a.decision_reason          FROM delivery.milestone_acceptance a          JOIN delivery.milestone_acceptance_revision r            ON r.tenant_id = a.tenant_id AND r.project_id = a.project_id           AND r.milestone_id = a.milestone_id AND r.id = a.acceptance_revision_id          WHERE a.tenant_id = $1 AND a.project_id = $2 AND a.milestone_id = $3          ORDER BY a.accepted_at, a.id",
    )
    .bind(tenant_id)
    .bind(project_id)
    .bind(milestone_id)
    .fetch_all(pool)
    .await
    .map_err(PmWriteError::Db)?;
    let evidence: Vec<AcceptanceEvidenceView> = sqlx::query_as(
        "SELECT milestone_acceptance_id, criterion_key, evidence_domain, evidence_type,                 evidence_id, evidence_revision_id, evidence_uri, content_hash          FROM delivery.milestone_acceptance_evidence          WHERE tenant_id = $1 AND project_id = $2 AND milestone_id = $3          ORDER BY milestone_acceptance_id, id",
    )
    .bind(tenant_id)
    .bind(project_id)
    .bind(milestone_id)
    .fetch_all(pool)
    .await
    .map_err(PmWriteError::Db)?;
    Ok((records, evidence))
}

/// 基线修订视图（含判据）。
#[derive(Debug, serde::Serialize, sqlx::FromRow)]
pub struct AcceptanceBaselineView {
    pub id: Uuid,
    pub acceptance_revision_no: i32,
    pub baseline_status: String,
    pub content_hash: String,
    pub change_reason: Option<String>,
    pub created_at: chrono::DateTime<chrono::Utc>,
}

#[derive(Debug, serde::Serialize, sqlx::FromRow)]
pub struct AcceptanceBaselineCriterionView {
    pub criterion_key: String,
    pub ordinal: i32,
    pub required: bool,
    pub criterion_ref: Option<String>,
}

pub async fn list_acceptance_baselines(
    pool: &PgPool,
    tenant_id: Uuid,
    project_id: Uuid,
    milestone_id: Uuid,
) -> Result<
    (
        Vec<AcceptanceBaselineView>,
        Vec<AcceptanceBaselineCriterionView>,
    ),
    PmWriteError,
> {
    let revisions: Vec<AcceptanceBaselineView> = sqlx::query_as(
        "SELECT id, acceptance_revision_no, baseline_status, content_hash, change_reason, \
                created_at \
         FROM delivery.milestone_acceptance_revision \
         WHERE tenant_id = $1 AND project_id = $2 AND milestone_id = $3 \
         ORDER BY acceptance_revision_no",
    )
    .bind(tenant_id)
    .bind(project_id)
    .bind(milestone_id)
    .fetch_all(pool)
    .await
    .map_err(PmWriteError::Db)?;
    let criteria: Vec<AcceptanceBaselineCriterionView> = sqlx::query_as(
        "SELECT criterion_key, ordinal, required, criterion_ref \
         FROM delivery.milestone_acceptance_criterion \
         WHERE tenant_id = $1 AND project_id = $2 AND milestone_id = $3 \
         ORDER BY acceptance_revision_id, ordinal",
    )
    .bind(tenant_id)
    .bind(project_id)
    .bind(milestone_id)
    .fetch_all(pool)
    .await
    .map_err(PmWriteError::Db)?;
    Ok((revisions, criteria))
}
