//! WorkPackage 确定性结果评估（DEV-TASK-075 增量 3；DEV-计划-006 §3.2–§3.5、§6）。
//!
//! DEV-TASK-140：WP 聚合 Product 归属（0077 锚）——公开入口的 WP 侧上下文
//! 参数为 `product_id`（tenant 显式保留）；全部 SQL 换 tenant-safe 锚；审计走
//! `append_audit_product`（Project 执行上下文不再存在）。证据来源最小契约
//! （V0.15 §6 / 0078）：`source_project_id` 登记 + 成员可见性校验；
//! `authority_status` 值域收紧为 published|revoked|unavailable，且仅
//! `published` 证据参与判据满足。
//!
//! 骨架版协议（§6 的两段式结构保留，适配器面收窄）：
//! - Phase A（preflight，事务外）：解析当前修订判据清单、收集各判据候选证据、
//!   剔除已失效证据、按算子判定、计算规范哈希；
//! - Phase B（单事务）：锁聚合行 → 复核修订与判据清单哈希未漂移 → 复查
//!   preflight 期间提交的失效（§6 Phase B.4）→ 插入评估头/逐判据结果/证据映射 →
//!   全部必需判据通过时 CAS 切 `outcome_achieved` + 指针 → 同事务审计。
//!
//! 判定规则（确定性；模型判断不参与，DEV-计划-006 §6 Phase B.6）：
//! 必需判据通过 ⇔ 至少一条未失效的支撑证据；缺失即 failed；`indeterminate`
//! 保留给源适配器不可用（骨架无外部源，不产生）。算子语义的完整版
//! （six operators + adapter contract）归评估适配器增量。
//!
//! 幂等：`operation_id` 唯一（账本级）；重放返回原评估。
//! 失效只影响未来评估（§3.2）：不自动改写 outcome_achieved；恢复走 Reopen。

use sha2::{Digest, Sha256};
use sqlx::PgPool;
use uuid::Uuid;

use crate::pm_write::{append_audit_product, hex_sha256, PmWriteError};

pub const EVALUATOR_CONTRACT_VERSION: i32 = 1;

/// `authority_status` 合法值域（0078 `ck_wpe_authority_status`；应用层先于
/// DB CHECK 给出可读错误）。
const EVIDENCE_AUTHORITY_STATUSES: [&str; 3] = ["published", "revoked", "unavailable"];

#[derive(Debug, serde::Deserialize)]
pub struct RecordEvidenceRequest {
    pub work_package_id: Uuid,
    pub outcome_criterion_id: Uuid,
    pub evidence_domain: String,
    pub evidence_type: String,
    pub evidence_id: String,
    #[serde(default)]
    pub evidence_revision_id: Option<String>,
    #[serde(default)]
    pub evidence_uri: Option<String>,
    pub content_hash: String,
    /// 权威状态快照（记录时刻）；值域 published|revoked|unavailable（0078）。
    pub authority_status: String,
    /// 来源 Project（V0.15 §6 最小来源契约；NULL = 非执行域来源）。登记时
    /// 非空即校验调用方对该 Project 的成员可见性。
    #[serde(default)]
    pub source_project_id: Option<Uuid>,
    #[serde(default)]
    pub rationale: Option<String>,
}

/// 登记证据（append-only；类型化源引用 + 记录时刻哈希，不复制源正文）。
#[allow(clippy::too_many_arguments)]
pub async fn record_evidence(
    pool: &PgPool,
    tenant_id: Uuid,
    product_id: Uuid,
    req: RecordEvidenceRequest,
    actor_principal_id: Uuid,
) -> Result<Uuid, PmWriteError> {
    // DEV-TASK-140：authority_status 值域校验（应用层先于 DB CHECK）。
    if !EVIDENCE_AUTHORITY_STATUSES.contains(&req.authority_status.as_str()) {
        return Err(PmWriteError::Validation(
            "authority_status must be one of published|revoked|unavailable",
        ));
    }
    // DEV-TASK-140（V0.15 §6 来源契约）：登记来源 Project 证据需调用方对该
    // Project 具备成员可见性。本模块无 auth 通道上下文，按 fail-closed 口径
    // 取 ExplicitGrant（仅显式 core.project_member 行）；通道化 scope 由后续
    // 适配器增量接线。
    if let Some(source_project) = req.source_project_id {
        match crate::authz::require_project_member(
            pool,
            actor_principal_id,
            tenant_id,
            source_project,
            crate::authz::CallerScope::ExplicitGrant,
        )
        .await
        {
            Ok(()) => {}
            Err(crate::authz::AuthzError::NotMember) => {
                return Err(PmWriteError::Forbidden(
                    "evidence source project is not visible to the caller",
                ));
            }
            Err(e) => {
                return Err(PmWriteError::ValidationMsg(format!(
                    "evidence source project visibility check failed: {e}"
                )));
            }
        }
    }

    // 判据必须存在于聚合当前修订（0077 锚：criterion 由 tenant × WP × 修订定位，
    // WP 归属 Product）。
    let criterion_ok: Option<Uuid> = sqlx::query_scalar(
        "SELECT c.id FROM delivery.work_package_outcome_criterion c \
         JOIN delivery.work_package w ON w.tenant_id = c.tenant_id AND w.id = c.work_package_id \
         WHERE w.tenant_id = $1 AND w.product_id = $2 AND c.id = $3 AND c.work_package_id = $4 \
           AND w.current_revision_id IS NOT NULL \
           AND c.work_package_revision_id = w.current_revision_id",
    )
    .bind(tenant_id)
    .bind(product_id)
    .bind(req.outcome_criterion_id)
    .bind(req.work_package_id)
    .fetch_optional(pool)
    .await
    .map_err(PmWriteError::Db)?;
    if criterion_ok.is_none() {
        return Err(PmWriteError::Validation(
            "evidence must target a criterion of the aggregate's current revision",
        ));
    }

    let mut tx = pool.begin().await.map_err(PmWriteError::Db)?;
    let _revision_id: Uuid = sqlx::query_scalar(
        "SELECT work_package_revision_id FROM delivery.work_package_outcome_criterion \
         WHERE tenant_id = $1 AND id = $2",
    )
    .bind(tenant_id)
    .bind(req.outcome_criterion_id)
    .fetch_one(&mut *tx)
    .await
    .map_err(PmWriteError::Db)?;
    // DEV-TASK-140：证据表 project_id 已删（0077），新增 source_project_id
    // （0078）；INSERT 换 tenant 锚（uq_wpe_source (tenant, criterion, source
    // 身份元组)）。
    let evidence_id: Uuid = sqlx::query_scalar(
        "INSERT INTO delivery.work_package_evidence \
         (tenant_id, work_package_id, work_package_revision_id, outcome_criterion_id, \
          evidence_domain, evidence_type, evidence_id, evidence_revision_id, evidence_uri, \
          content_hash, authority_status, source_project_id, recorded_by, rationale) \
         SELECT w.tenant_id, $2::uuid, c.work_package_revision_id, c.id, \
                $3, $4, $5, $6, $7, $8, $9, $10::uuid, $11::uuid, $12 \
         FROM delivery.work_package w \
         JOIN delivery.work_package_outcome_criterion c \
           ON c.tenant_id = w.tenant_id AND c.work_package_id = w.id AND c.id = $14 \
         WHERE w.tenant_id = $1::uuid AND w.product_id = $13::uuid AND w.id = $2::uuid \
         RETURNING id",
    )
    .bind(tenant_id)
    .bind(req.work_package_id)
    .bind(&req.evidence_domain)
    .bind(&req.evidence_type)
    .bind(&req.evidence_id)
    .bind(req.evidence_revision_id.as_deref())
    .bind(req.evidence_uri.as_deref())
    .bind(&req.content_hash)
    .bind(&req.authority_status)
    .bind(req.source_project_id)
    .bind(actor_principal_id)
    .bind(req.rationale.as_deref())
    .bind(product_id)
    .bind(req.outcome_criterion_id)
    .fetch_one(&mut *tx)
    .await
    .map_err(PmWriteError::Db)?;
    tx.commit().await.map_err(PmWriteError::Db)?;

    // DEV-TASK-140：WP 侧动作无 Project 执行上下文 → Product 审计变体
    // （tenant 显式；audit_log.project_id 落 NULL）。
    let mut atx = pool.begin().await.map_err(PmWriteError::Db)?;
    append_audit_product(
        &mut atx,
        tenant_id,
        &crate::actor::AuditActor::principal(actor_principal_id),
        "work_package.evidence_recorded",
        "work_package",
        Some(req.work_package_id),
    )
    .await?;
    atx.commit().await.map_err(PmWriteError::Db)?;
    Ok(evidence_id)
}

/// 失效一条证据（append-only；外部源事件幂等或人工 operation_id 幂等）。
#[allow(clippy::too_many_arguments)]
pub async fn invalidate_evidence(
    pool: &PgPool,
    tenant_id: Uuid,
    product_id: Uuid,
    evidence_id: Uuid,
    invalidation_kind: &str,
    source_domain: Option<&str>,
    source_event_key: Option<&str>,
    reason: &str,
    source_event_hash: Option<&str>,
    operation_id: &str,
    actor_principal_id: Uuid,
) -> Result<Uuid, PmWriteError> {
    if source_domain.is_none() != source_event_key.is_none() {
        return Err(PmWriteError::Validation(
            "source_domain and source_event_key must be provided together",
        ));
    }
    let mut tx = pool.begin().await.map_err(PmWriteError::Db)?;
    // 幂等重放：同 operation_id 已存在 → 返回原记录（0077 账本锚
    // uq_wpei_operation (tenant_id, operation_id)；product 上下文一致性守护）。
    let existing: Option<Uuid> = sqlx::query_scalar(
        "SELECT i.id FROM delivery.work_package_evidence_invalidation i \
         WHERE i.tenant_id = $1 AND i.operation_id = $3 \
           AND EXISTS (SELECT 1 FROM delivery.work_package w \
                       WHERE w.tenant_id = i.tenant_id AND w.id = i.work_package_id \
                         AND w.product_id = $2)",
    )
    .bind(tenant_id)
    .bind(product_id)
    .bind(operation_id)
    .fetch_optional(&mut *tx)
    .await
    .map_err(PmWriteError::Db)?;
    if let Some(id) = existing {
        tx.commit().await.map_err(PmWriteError::Db)?;
        return Ok(id);
    }
    // DEV-TASK-140：失效表 project_id 已删（0077）；列值取自证据行，锚
    // uq_wpe_id (tenant_id, id)，product 上下文守护沿 WP 归属。
    let id: Uuid = sqlx::query_scalar(
        "INSERT INTO delivery.work_package_evidence_invalidation \
         (tenant_id, work_package_id, work_package_revision_id, outcome_criterion_id, \
          evidence_id, invalidation_kind, source_domain, source_event_key, reason, \
          source_event_hash, recorded_by, operation_id) \
         SELECT e.tenant_id, e.work_package_id, e.work_package_revision_id, \
                e.outcome_criterion_id, e.id, $2, $3, $4, $5, $6, $7::uuid, $8 \
         FROM delivery.work_package_evidence e \
         WHERE e.tenant_id = $9::uuid AND e.id = $1::uuid \
           AND EXISTS (SELECT 1 FROM delivery.work_package w \
                       WHERE w.tenant_id = e.tenant_id AND w.id = e.work_package_id \
                         AND w.product_id = $10::uuid) RETURNING id",
    )
    .bind(evidence_id)
    .bind(invalidation_kind)
    .bind(source_domain)
    .bind(source_event_key)
    .bind(reason)
    .bind(source_event_hash)
    .bind(actor_principal_id)
    .bind(operation_id)
    .bind(tenant_id)
    .bind(product_id)
    .fetch_one(&mut *tx)
    .await
    .map_err(|e| match &e {
        sqlx::Error::Database(db) if db.code().as_deref() == Some("23505") => {
            PmWriteError::Conflict("invalidation already exists for this source event")
        }
        _ => PmWriteError::Db(e),
    })?;
    tx.commit().await.map_err(PmWriteError::Db)?;
    Ok(id)
}

#[derive(Debug, serde::Serialize)]
pub struct EvaluationView {
    pub evaluation_id: Uuid,
    pub evaluation_no: i32,
    pub result: String,
    pub criteria_manifest_hash: String,
    pub evidence_set_hash: String,
    pub snapshot_hash: String,
    pub work_package_status_after: String,
}

#[derive(Clone)]
struct CriterionRow {
    id: Uuid,
    criterion_key: String,
    required: bool,
    verification_kind: String,
    criterion_definition_hash: Option<String>,
}

/// 显式评估（§6 两段式骨架版）。`operation_id` 幂等。
pub async fn run_evaluation(
    pool: &PgPool,
    tenant_id: Uuid,
    product_id: Uuid,
    work_package_id: Uuid,
    expected_aggregate_revision: i64,
    operation_id: &str,
    actor_principal_id: Uuid,
) -> Result<EvaluationView, PmWriteError> {
    // 幂等重放：同 operation_id 的既有评估直接返回（含聚合当前状态）。
    let replay: Option<Uuid> = sqlx::query_scalar(
        "SELECT id FROM delivery.work_package_outcome_evaluation \
         WHERE tenant_id = $1 AND work_package_id = $2 AND operation_id = $3",
    )
    .bind(tenant_id)
    .bind(work_package_id)
    .bind(operation_id)
    .fetch_optional(pool)
    .await
    .map_err(PmWriteError::Db)?;
    if let Some(eid) = replay {
        return view_of_existing(pool, tenant_id, product_id, work_package_id, eid).await;
    }

    // ── Phase A（preflight，事务外）───────────────────────────────
    let manifest = preflight_manifest(pool, tenant_id, product_id, work_package_id).await?;
    if manifest.required_count == 0 {
        return Err(PmWriteError::Validation(
            "current revision has no required outcome criterion (DEV-决策-003 §30)",
        ));
    }
    let manifest_hash = manifest_hash(&manifest.rows);
    // 逐判据：候选证据（DEV-TASK-140：仅 authority_status='published' 参与
    // 判据满足；revoked/unavailable 与来源 Project 不可见视为不满足但不阻断
    // 其他证据），存在即通过（骨架算子语义）。
    let mut per_criterion: Vec<(CriterionRow, bool, Vec<Uuid>)> = Vec::new();
    for c in manifest.rows.clone() {
        let candidates: Vec<(Uuid, Option<Uuid>)> = sqlx::query_as(
            "SELECT e.id, e.source_project_id FROM delivery.work_package_evidence e \
             WHERE e.work_package_revision_id = $1 AND e.outcome_criterion_id = $2 \
               AND e.authority_status = 'published' \
               AND NOT EXISTS ( \
                 SELECT 1 FROM delivery.work_package_evidence_invalidation i \
                 WHERE i.tenant_id = e.tenant_id AND i.evidence_id = e.id)",
        )
        .bind(manifest.revision_id)
        .bind(c.id)
        .fetch_all(pool)
        .await
        .map_err(PmWriteError::Db)?;
        let mut evidence = Vec::with_capacity(candidates.len());
        for (id, source_project) in candidates {
            // DEV-TASK-140（V0.15 §6 来源契约）：消费来源 Project 证据需发起
            // 评估的 actor 对该 Project 具备成员可见性（与登记同一契约；
            // fail-closed ExplicitGrant 口径）。不可见 → 该证据不进入候选集。
            if let Some(sp) = source_project {
                if crate::authz::require_project_member(
                    pool,
                    actor_principal_id,
                    tenant_id,
                    sp,
                    crate::authz::CallerScope::ExplicitGrant,
                )
                .await
                .is_err()
                {
                    continue;
                }
            }
            evidence.push(id);
        }
        let passed = !evidence.is_empty() || !c.required;
        per_criterion.push((c.clone(), passed, evidence));
    }
    let all_required_passed = per_criterion
        .iter()
        .all(|(c, passed, _)| !c.required || *passed);
    let result = if all_required_passed {
        "passed"
    } else {
        "failed"
    };
    let evidence_set_hash = evidence_set_hash(&per_criterion);
    let snapshot_hash = snapshot_hash(&manifest_hash, result, &evidence_set_hash, &per_criterion);

    // ── Phase B（单事务）─────────────────────────────────────────
    let mut tx = pool.begin().await.map_err(PmWriteError::Db)?;
    // 锁聚合行 + 复核当前修订未漂移（§6 Phase B.2；0077 根锚 (tenant_id, id)，
    // 归属 Product）。
    let agg: (Uuid, Option<Uuid>, i64) = sqlx::query_as(
        "SELECT id, current_revision_id, revision FROM delivery.work_package \
         WHERE tenant_id = $1 AND product_id = $2 AND id = $3 FOR UPDATE",
    )
    .bind(tenant_id)
    .bind(product_id)
    .bind(work_package_id)
    .fetch_one(&mut *tx)
    .await
    .map_err(PmWriteError::Db)?;
    if agg.2 != expected_aggregate_revision {
        return Err(PmWriteError::Conflict(
            "work package drifted — refresh and retry (optimistic concurrency)",
        ));
    }
    if agg.1 != Some(manifest.revision_id) {
        return Err(PmWriteError::Conflict(
            "current revision changed during preflight — rerun the evaluation",
        ));
    }
    // 复核 preflight 期间的失效（§6 Phase B.4：锁后再查一次）。
    let post_invalidated: Vec<Uuid> = sqlx::query_scalar(
        "SELECT e.id FROM delivery.work_package_evidence e \
         WHERE e.work_package_revision_id = $1 \
           AND EXISTS (SELECT 1 FROM delivery.work_package_evidence_invalidation i \
                       WHERE i.tenant_id = e.tenant_id AND i.evidence_id = e.id)",
    )
    .bind(manifest.revision_id)
    .fetch_all(&mut *tx)
    .await
    .map_err(PmWriteError::Db)?;
    if !post_invalidated.is_empty() {
        let pre: std::collections::BTreeSet<Uuid> = per_criterion
            .iter()
            .flat_map(|(_, _, evs)| evs.iter().cloned())
            .collect();
        if post_invalidated.iter().any(|id| pre.contains(id)) {
            return Err(PmWriteError::Conflict(
                "evidence was invalidated during preflight — rerun the evaluation",
            ));
        }
    }

    // evaluation_no = 现有最大 + 1（聚合行锁下取值；0077 锚
    // uq_wpoe_no (tenant_id, work_package_id, evaluation_no)）。
    let evaluation_no: i32 = sqlx::query_scalar(
        "SELECT COALESCE(max(evaluation_no), 0) + 1 FROM delivery.work_package_outcome_evaluation \
         WHERE tenant_id = $1 AND work_package_id = $2",
    )
    .bind(tenant_id)
    .bind(work_package_id)
    .fetch_one(&mut *tx)
    .await
    .map_err(PmWriteError::Db)?;
    // DEV-TASK-140：评估头 project_id 已删（0077）；锚 uq_wpoe_operation
    // (tenant_id, operation_id)、uq_wpoe_id (tenant_id, id)。
    let evaluation_id: Uuid = sqlx::query_scalar(
        "INSERT INTO delivery.work_package_outcome_evaluation \
         (tenant_id, work_package_id, work_package_revision_id, evaluation_no, result, \
          criteria_manifest_hash, evaluator_contract_version, evidence_set_hash, snapshot_hash, \
          evaluated_by, operation_id) \
         VALUES ($1::uuid, $2::uuid, $3::uuid, $4, $5, $6, $7, $8, $9, $10::uuid, $11) \
         RETURNING id",
    )
    .bind(tenant_id)
    .bind(work_package_id)
    .bind(manifest.revision_id)
    .bind(evaluation_no)
    .bind(result)
    .bind(&manifest_hash)
    .bind(EVALUATOR_CONTRACT_VERSION)
    .bind(&evidence_set_hash)
    .bind(&snapshot_hash)
    .bind(actor_principal_id)
    .bind(operation_id)
    .fetch_one(&mut *tx)
    .await
    .map_err(PmWriteError::Db)?;

    for (c, passed, evidence) in &per_criterion {
        let verdict = if *passed { "passed" } else { "failed" };
        // DEV-TASK-140：逐判据结果 project_id 已删（保留 work_package_id 列）；
        // 锚 uq_woec_unique_result (tenant_id, evaluation_id, outcome_criterion_id)。
        let criterion_result_id: Uuid = sqlx::query_scalar(
            "INSERT INTO delivery.work_package_outcome_evaluation_criterion \
             (tenant_id, work_package_id, work_package_revision_id, evaluation_id, \
              outcome_criterion_id, verdict, verification_kind, verification_contract_version, \
              input_hash) \
             VALUES ($1::uuid, $2::uuid, $3::uuid, $4::uuid, $5::uuid, $6, $7, $8, $9) \
             RETURNING id",
        )
        .bind(tenant_id)
        .bind(work_package_id)
        .bind(manifest.revision_id)
        .bind(evaluation_id)
        .bind(c.id)
        .bind(verdict)
        .bind(&c.verification_kind)
        .bind(EVALUATOR_CONTRACT_VERSION)
        .bind(hex_sha256(
            c.criterion_definition_hash
                .as_deref()
                .unwrap_or("")
                .as_bytes(),
        ))
        .fetch_one(&mut *tx)
        .await
        .map_err(PmWriteError::Db)?;
        for evidence_id in evidence {
            // DEV-TASK-140：证据映射 project_id 已删；锚
            // uq_woee_mapping (tenant_id, evaluation_id, evaluation_criterion_id,
            // evidence_id, disposition)。
            sqlx::query(
                "INSERT INTO delivery.work_package_outcome_evaluation_evidence \
                 (tenant_id, evaluation_id, evaluation_criterion_id, \
                  outcome_criterion_id, evidence_id, disposition) \
                 VALUES ($1, $2, $3, $4, $5, 'supporting')",
            )
            .bind(tenant_id)
            .bind(evaluation_id)
            .bind(criterion_result_id)
            .bind(c.id)
            .bind(evidence_id)
            .execute(&mut *tx)
            .await
            .map_err(PmWriteError::Db)?;
        }
    }

    // 全部必需通过 → outcome_achieved（CAS，同事务；0077 根锚
    // (tenant_id, id)，指针 FK 目标 uq_wpoe_aggregate_pointer_target
    // (tenant_id, work_package_id, id) 由评估行天然满足）。
    let mut status_after = agg_status(&mut tx, tenant_id, product_id, work_package_id).await?;
    if all_required_passed {
        let updated = sqlx::query(
            "UPDATE delivery.work_package \
             SET status = 'outcome_achieved', outcome_achieved_at = now(), \
                 current_outcome_evaluation_id = $5::uuid, updated_at = now(), \
                 updated_by = $6::uuid, revision = revision + 1 \
             WHERE tenant_id = $1::uuid AND product_id = $2::uuid AND id = $3::uuid \
               AND revision = $4",
        )
        .bind(tenant_id)
        .bind(product_id)
        .bind(work_package_id)
        .bind(expected_aggregate_revision)
        .bind(evaluation_id)
        .bind(actor_principal_id)
        .execute(&mut *tx)
        .await
        .map_err(PmWriteError::Db)?;
        if updated.rows_affected() == 0 {
            return Err(PmWriteError::Conflict(
                "work package drifted — refresh and retry (optimistic concurrency)",
            ));
        }
        status_after = "outcome_achieved".to_string();
    }

    // DEV-TASK-140：WP 侧动作 → Product 审计变体（tenant 显式）。
    append_audit_product(
        &mut tx,
        tenant_id,
        &crate::actor::AuditActor::principal(actor_principal_id),
        "work_package.evaluated",
        "work_package",
        Some(work_package_id),
    )
    .await?;
    tx.commit().await.map_err(PmWriteError::Db)?;

    Ok(EvaluationView {
        evaluation_id,
        evaluation_no,
        result: result.to_string(),
        criteria_manifest_hash: manifest_hash,
        evidence_set_hash,
        snapshot_hash,
        work_package_status_after: status_after,
    })
}

/// 显式 Reopen（DEV-决策-003 §24）：退出 outcome_achieved，保留全部评估历史。
pub async fn reopen(
    pool: &PgPool,
    tenant_id: Uuid,
    product_id: Uuid,
    work_package_id: Uuid,
    reason: &str,
    expected_aggregate_revision: i64,
    actor_principal_id: Uuid,
) -> Result<(), PmWriteError> {
    if reason.trim().is_empty() {
        return Err(PmWriteError::Validation("reopen reason is required"));
    }
    let mut tx = pool.begin().await.map_err(PmWriteError::Db)?;
    // DEV-TASK-140：根锚 (tenant_id, id) + 归属 Product（0077）。
    let updated = sqlx::query(
        "UPDATE delivery.work_package \
         SET status = 'in_progress', current_outcome_evaluation_id = NULL, \
             outcome_achieved_at = NULL, updated_at = now(), updated_by = $5::uuid, \
             revision = revision + 1 \
         WHERE tenant_id = $1::uuid AND product_id = $2::uuid AND id = $3::uuid \
           AND status = 'outcome_achieved' AND revision = $4",
    )
    .bind(tenant_id)
    .bind(product_id)
    .bind(work_package_id)
    .bind(expected_aggregate_revision)
    .bind(actor_principal_id)
    .execute(&mut *tx)
    .await
    .map_err(PmWriteError::Db)?;
    if updated.rows_affected() == 0 {
        return Err(PmWriteError::Conflict(
            "work package is not outcome_achieved at the expected revision — cannot reopen",
        ));
    }
    append_audit_product(
        &mut tx,
        tenant_id,
        &crate::actor::AuditActor::principal(actor_principal_id),
        "work_package.reopened",
        "work_package",
        Some(work_package_id),
    )
    .await?;
    tx.commit().await.map_err(PmWriteError::Db)?;
    Ok(())
}

// ─────────────────────────────────────────────── 内部

struct Manifest {
    revision_id: Uuid,
    rows: Vec<CriterionRow>,
    required_count: usize,
}

async fn preflight_manifest(
    pool: &PgPool,
    tenant_id: Uuid,
    product_id: Uuid,
    work_package_id: Uuid,
) -> Result<Manifest, PmWriteError> {
    // DEV-TASK-140：判据表 project_id 已删（0077）；tenant × WP × 当前修订定位。
    let rows: Vec<(Uuid, String, bool, String, Option<String>)> = sqlx::query_as(
        "SELECT c.id, c.criterion_key, c.required, \
                COALESCE(c.verification_kind, 'manual'), c.criterion_definition_hash \
         FROM delivery.work_package_outcome_criterion c \
         JOIN delivery.work_package w ON w.tenant_id = c.tenant_id AND w.id = c.work_package_id \
         WHERE w.tenant_id = $1 AND w.product_id = $2 AND c.work_package_id = $3 \
           AND c.work_package_revision_id = w.current_revision_id \
         ORDER BY c.ordinal, c.criterion_key",
    )
    .bind(tenant_id)
    .bind(product_id)
    .bind(work_package_id)
    .fetch_all(pool)
    .await
    .map_err(PmWriteError::Db)?;
    let rows = rows
        .into_iter()
        .map(
            |(id, criterion_key, required, verification_kind, criterion_definition_hash)| {
                CriterionRow {
                    id,
                    criterion_key,
                    required,
                    verification_kind,
                    criterion_definition_hash,
                }
            },
        )
        .collect::<Vec<_>>();
    let required_count = rows.iter().filter(|c| c.required).count();
    let revision_id: Uuid = sqlx::query_scalar(
        "SELECT current_revision_id FROM delivery.work_package \
         WHERE tenant_id = $1 AND product_id = $2 AND id = $3",
    )
    .bind(tenant_id)
    .bind(product_id)
    .bind(work_package_id)
    .fetch_one(pool)
    .await
    .map_err(PmWriteError::Db)?;
    Ok(Manifest {
        revision_id,
        rows,
        required_count,
    })
}

fn sha256_hex(input: &str) -> String {
    let mut h = Sha256::new();
    h.update(input.as_bytes());
    hex_sha256(input.as_bytes())
}

fn manifest_hash(rows: &[CriterionRow]) -> String {
    // 规范序列：按 criterion_key 排序的 (key, kind, definition_hash) 串接。
    let mut parts: Vec<String> = rows
        .iter()
        .map(|c| {
            format!(
                "{}|{}|{}",
                c.criterion_key,
                c.verification_kind,
                c.criterion_definition_hash.as_deref().unwrap_or("")
            )
        })
        .collect();
    parts.sort();
    sha256_hex(&parts.join("\n"))
}

fn evidence_set_hash(per_criterion: &[(CriterionRow, bool, Vec<Uuid>)]) -> String {
    let mut parts: Vec<String> = per_criterion
        .iter()
        .flat_map(|(c, _, evs)| {
            evs.iter()
                .map(move |e| format!("{}|{}", c.criterion_key, e))
        })
        .collect();
    parts.sort();
    sha256_hex(&parts.join("\n"))
}

fn snapshot_hash(
    manifest_hash: &str,
    result: &str,
    evidence_set_hash: &str,
    per_criterion: &[(CriterionRow, bool, Vec<Uuid>)],
) -> String {
    let mut parts: Vec<String> = std::iter::once(format!("manifest={manifest_hash}"))
        .chain(std::iter::once(format!("result={result}")))
        .chain(std::iter::once(format!("evidence={evidence_set_hash}")))
        .chain(
            per_criterion
                .iter()
                .map(|(c, passed, evs)| format!("{}|{}|{}", c.criterion_key, passed, evs.len())),
        )
        .collect();
    parts.sort();
    sha256_hex(&parts.join("\n"))
}

async fn agg_status(
    tx: &mut sqlx::PgTransaction<'_>,
    tenant_id: Uuid,
    product_id: Uuid,
    work_package_id: Uuid,
) -> Result<String, PmWriteError> {
    let (status,): (String,) = sqlx::query_as(
        "SELECT status FROM delivery.work_package \
         WHERE tenant_id = $1 AND product_id = $2 AND id = $3",
    )
    .bind(tenant_id)
    .bind(product_id)
    .bind(work_package_id)
    .fetch_one(&mut **tx)
    .await
    .map_err(PmWriteError::Db)?;
    Ok(status)
}

async fn view_of_existing(
    pool: &PgPool,
    tenant_id: Uuid,
    product_id: Uuid,
    work_package_id: Uuid,
    evaluation_id: Uuid,
) -> Result<EvaluationView, PmWriteError> {
    let (evaluation_no, result, manifest, evidence, snapshot): (
        i32,
        String,
        String,
        String,
        String,
    ) = sqlx::query_as(
        "SELECT evaluation_no, result, criteria_manifest_hash, evidence_set_hash, snapshot_hash \
             FROM delivery.work_package_outcome_evaluation WHERE id = $1 AND tenant_id = $2",
    )
    .bind(evaluation_id)
    .bind(tenant_id)
    .fetch_one(pool)
    .await
    .map_err(PmWriteError::Db)?;
    let (status_after,): (String,) = sqlx::query_as(
        "SELECT status FROM delivery.work_package \
         WHERE tenant_id = $1 AND product_id = $2 AND id = $3",
    )
    .bind(tenant_id)
    .bind(product_id)
    .bind(work_package_id)
    .fetch_one(pool)
    .await
    .map_err(PmWriteError::Db)?;
    Ok(EvaluationView {
        evaluation_id,
        evaluation_no,
        result,
        criteria_manifest_hash: manifest,
        evidence_set_hash: evidence,
        snapshot_hash: snapshot,
        work_package_status_after: status_after,
    })
}

// Silence unused helper warning for sha256_hex wrapper (kept for future
// canonical inputs that are already String).
#[allow(dead_code)]
fn _sha256_hex_is_used_by_public_api(input: &str) -> String {
    let _ = Sha256::new();
    sha256_hex(input)
}
