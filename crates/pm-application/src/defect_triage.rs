//! 缺陷分流：类型化缺陷引用与分流判定记录（DEV-TASK-077 增量 1；
//! 073 候选稿 §4.2/§5.3 blob 4921fc23；DEV-决策-011）。
//!
//! 载体是既有对象（OD-01：默认 Issue；评审发现与运行失败按来源，本任务
//! 先落 Issue 载体）。引用不复制内容：判据编号 + 编号所在确切修订（+ 交付方
//! Task），字段集按 DEV-决策-003 §13.2 第 1 条。没有判据编号的缺陷不允许
//! 静默留在流程外（P6/§4.2）：确属环境、数据或误解的按"非缺陷"判定关闭；
//! 无法归属的显式标为"无引用缺陷"（unref_kind）——两者都落判定记录。
//!
//! 判定记录追加不改写（P5）；关闭依据按 OD-05 回填（路由目的地的工作交付
//! 并有对照证据），判定作出即关闭不被允许。

use sqlx::{PgConnection, PgPool};
use uuid::Uuid;

use crate::pm_write::{append_audit, PmWriteError};
use crate::work_package_traceability::lookup_deliverers_by_item_key;

/// 类型化缺陷引用登记（073 §4.2）。保存时校验编号在钉住修订中存在且未删除
/// （TR5 同型：拒绝即不入库）。
#[derive(Debug, serde::Deserialize)]
pub struct RegisterDefectRefRequest {
    /// `ac` | `rule` | `example` | `outcome_criterion` | `task_criterion`
    pub ref_kind: String,
    /// 编号：ac/rule/example = 071 content.items 的 `id`；outcome_criterion =
    /// WP 结果标准 `criterion_key`；task_criterion = 判据 id
    pub item_key: String,
    #[serde(default)]
    pub requirement_id: Option<Uuid>,
    #[serde(default)]
    pub requirement_revision_id: Option<Uuid>,
    #[serde(default)]
    pub work_package_id: Option<Uuid>,
    #[serde(default)]
    pub work_package_revision_id: Option<Uuid>,
    /// 交付方 Task（可空＝尚未定位交付方）
    #[serde(default)]
    pub task_id: Option<Uuid>,
    /// task_criterion 引用的判据行
    #[serde(default)]
    pub task_criterion_id: Option<Uuid>,
    #[serde(default)]
    pub change_reason: Option<String>,
}

pub async fn register_defect_ref(
    pool: &PgPool,
    tenant_id: Uuid,
    project_id: Uuid,
    issue_id: Uuid,
    req: &RegisterDefectRefRequest,
    actor_principal_id: Uuid,
) -> Result<Uuid, PmWriteError> {
    // 载体存在（FK 兜底，先给出可读错误）。
    let issue_ok: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM delivery.issue \
          WHERE tenant_id = $1 AND project_id = $2 AND id = $3)",
    )
    .bind(tenant_id)
    .bind(project_id)
    .bind(issue_id)
    .fetch_one(pool)
    .await
    .map_err(PmWriteError::Db)?;
    if !issue_ok {
        return Err(PmWriteError::ValidationMsg("issue not found".to_string()));
    }

    match req.ref_kind.as_str() {
        // 判据编号引用：编号必须活在钉住修订的 content.items 中（未删除）。
        "ac" | "rule" | "example" => {
            let (Some(_req_id), Some(rev_id)) = (req.requirement_id, req.requirement_revision_id)
            else {
                return Err(PmWriteError::ValidationMsg(
                    "ac/rule/example references must pin requirement and requirement_revision"
                        .to_string(),
                ));
            };
            let item_kind = req.ref_kind.as_str();
            let kind_in_items = match item_kind {
                "ac" => "acceptance_criterion",
                other => other,
            };
            let exists: bool = sqlx::query_scalar(
                "SELECT EXISTS ( \
                   SELECT 1 FROM delivery.requirement_revision rr, \
                        jsonb_array_elements(rr.content->'items') item \
                   WHERE rr.id = $2::uuid \
                     AND item->>'id' = $1 AND item->>'kind' = $3 \
                     AND COALESCE(item->>'deleted', 'false') <> 'true')",
            )
            .bind(&req.item_key)
            .bind(rev_id)
            .bind(kind_in_items)
            .fetch_one(pool)
            .await
            .map_err(PmWriteError::Db)?;
            if !exists {
                return Err(PmWriteError::ValidationMsg(format!(
                    "item key {:?} does not exist (live, kind={}) in the pinned revision",
                    req.item_key, item_kind
                )));
            }
        }
        // 结果标准引用：criterion_key 必须在该 WP 修订上存在。
        "outcome_criterion" => {
            let (Some(wp_id), Some(wp_rev)) = (req.work_package_id, req.work_package_revision_id)
            else {
                return Err(PmWriteError::ValidationMsg(
                    "outcome_criterion references must pin work_package and work_package_revision"
                        .to_string(),
                ));
            };
            // DEV-TASK-140（0077）：criterion 表无 project 列；锚 = (tenant, wp, rev, key)。
            let exists: bool = sqlx::query_scalar(
                "SELECT EXISTS (SELECT 1 FROM delivery.work_package_outcome_criterion \
                  WHERE tenant_id = $1 \
                    AND work_package_id = $2 AND work_package_revision_id = $3 \
                    AND criterion_key = $4)",
            )
            .bind(tenant_id)
            .bind(wp_id)
            .bind(wp_rev)
            .bind(&req.item_key)
            .fetch_one(pool)
            .await
            .map_err(PmWriteError::Db)?;
            if !exists {
                return Err(PmWriteError::ValidationMsg(format!(
                    "criterion key {:?} does not exist on the pinned work package revision",
                    req.item_key
                )));
            }
        }
        // Task 验收标准引用：判据行存在（其行 id 即 item_key）。
        "task_criterion" => {
            let Some(tc_id) = req.task_criterion_id else {
                return Err(PmWriteError::ValidationMsg(
                    "task_criterion references must carry task_criterion_id".to_string(),
                ));
            };
            let exists: bool = sqlx::query_scalar(
                "SELECT EXISTS (SELECT 1 FROM delivery.task_acceptance_criterion \
                  WHERE tenant_id = $1 AND project_id = $2 AND id = $3)",
            )
            .bind(tenant_id)
            .bind(project_id)
            .bind(tc_id)
            .fetch_one(pool)
            .await
            .map_err(PmWriteError::Db)?;
            if !exists {
                return Err(PmWriteError::ValidationMsg(
                    "task acceptance criterion not found".to_string(),
                ));
            }
        }
        other => {
            return Err(PmWriteError::ValidationMsg(format!(
                "ref_kind {other:?} is not one of ac|rule|example|outcome_criterion|task_criterion"
            )));
        }
    }

    // 交付方 Task 若给出，须属本项目（FK 兜底 + 可读错误）。
    if let Some(task_id) = req.task_id {
        let ok: bool = sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM delivery.task \
              WHERE tenant_id = $1 AND project_id = $2 AND id = $3)",
        )
        .bind(tenant_id)
        .bind(project_id)
        .bind(task_id)
        .fetch_one(pool)
        .await
        .map_err(PmWriteError::Db)?;
        if !ok {
            return Err(PmWriteError::ValidationMsg(
                "delivering task not found in this project".to_string(),
            ));
        }
    }

    let mut tx = pool.begin().await.map_err(PmWriteError::Db)?;
    let id: Uuid = sqlx::query_scalar(
        "INSERT INTO delivery.defect_ref \
         (tenant_id, project_id, issue_id, ref_kind, item_key, \
          requirement_id, requirement_revision_id, work_package_id, work_package_revision_id, \
          task_id, task_criterion_id, recorded_by, change_reason) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13) \
         RETURNING id",
    )
    .bind(tenant_id)
    .bind(project_id)
    .bind(issue_id)
    .bind(&req.ref_kind)
    .bind(&req.item_key)
    .bind(req.requirement_id)
    .bind(req.requirement_revision_id)
    .bind(req.work_package_id)
    .bind(req.work_package_revision_id)
    .bind(req.task_id)
    .bind(req.task_criterion_id)
    .bind(actor_principal_id)
    .bind(req.change_reason.as_deref())
    .fetch_one(&mut *tx)
    .await
    .map_err(PmWriteError::Db)?;
    append_audit(
        &mut tx,
        project_id,
        &crate::actor::AuditActor::principal(actor_principal_id),
        "issue.defect_ref_registered",
        "issue",
        Some(issue_id),
    )
    .await?;
    tx.commit().await.map_err(PmWriteError::Db)?;
    Ok(id)
}

/// 引用视图（073 §4.2 字段集投影）。
#[derive(Debug, serde::Serialize, sqlx::FromRow)]
pub struct DefectRefView {
    pub id: Uuid,
    pub ref_kind: String,
    pub item_key: String,
    pub requirement_id: Option<Uuid>,
    pub requirement_revision_id: Option<Uuid>,
    pub work_package_id: Option<Uuid>,
    pub work_package_revision_id: Option<Uuid>,
    pub task_id: Option<Uuid>,
    pub task_criterion_id: Option<Uuid>,
    pub change_reason: Option<String>,
    pub created_at: chrono::DateTime<chrono::Utc>,
}

pub async fn list_defect_refs(
    pool: &PgPool,
    tenant_id: Uuid,
    project_id: Uuid,
    issue_id: Uuid,
) -> Result<Vec<DefectRefView>, PmWriteError> {
    sqlx::query_as(
        "SELECT id, ref_kind, item_key, requirement_id, requirement_revision_id, \
                work_package_id, work_package_revision_id, task_id, task_criterion_id, \
                change_reason, created_at \
         FROM delivery.defect_ref \
         WHERE tenant_id = $1 AND project_id = $2 AND issue_id = $3 \
         ORDER BY created_at, id",
    )
    .bind(tenant_id)
    .bind(project_id)
    .bind(issue_id)
    .fetch_all(pool)
    .await
    .map_err(PmWriteError::Db)
}

/// 判定记录登记（073 §5.2/§5.3；P6：判定没有对照依据不得作出——各层出处
/// 必填，不适用的层填"不适用"+原因；C3 意图对照由 Owner 或其授权的规划
/// 会话确认，AI 只准备材料（OD-04），本服务不校验确认人身份，由既有流程
/// 授权面承载）。追加不改写（P5）；本函数不产生关闭。
#[derive(Debug, serde::Deserialize)]
pub struct RecordTriageVerdictRequest {
    /// 判定针对的引用；无引用缺陷时为 None 且必须给出 unref_kind
    #[serde(default)]
    pub defect_ref_id: Option<Uuid>,
    /// `non_defect`（确属环境/数据/误解，关闭）| `unreferenced`（走 Phase F/规划路径）
    #[serde(default)]
    pub unref_kind: Option<String>,
    /// `spec_gap` | `spec_defect` | `task_book_defect` |
    /// `implementation_deviation` | `non_defect`
    pub verdict: String,
    pub c1_source: String,
    #[serde(default)]
    pub c1_quote: Option<String>,
    pub c2_source: String,
    #[serde(default)]
    pub c2_quote: Option<String>,
    pub c3_source: String,
    #[serde(default)]
    pub c3_quote: Option<String>,
    /// 路由目的地（如：新候选修订 / 修订任务书 / 交付评审 changes_requested）
    pub route: String,
}

pub async fn record_triage_verdict(
    pool: &PgPool,
    tenant_id: Uuid,
    project_id: Uuid,
    issue_id: Uuid,
    req: &RecordTriageVerdictRequest,
    actor_principal_id: Uuid,
) -> Result<Uuid, PmWriteError> {
    if !matches!(
        req.verdict.as_str(),
        "spec_gap" | "spec_defect" | "task_book_defect" | "implementation_deviation" | "non_defect"
    ) {
        return Err(PmWriteError::ValidationMsg(
            "verdict must be one of spec_gap|spec_defect|task_book_defect|\
             implementation_deviation|non_defect"
                .to_string(),
        ));
    }
    // P6：出处必填（原文摘录可不填，但出处（编号+修订/不适用+原因）必须给）。
    for (name, source) in [
        ("c1", &req.c1_source),
        ("c2", &req.c2_source),
        ("c3", &req.c3_source),
    ] {
        if source.trim().is_empty() {
            return Err(PmWriteError::ValidationMsg(format!(
                "{name}_source is required (criterion+revision+quote, or 不适用+reason)"
            )));
        }
        let _ = name;
    }
    // 引用与无引用标记二选一（表级 CHECK 兜底，提前给可读错误）。
    if req.defect_ref_id.is_none() {
        match req.unref_kind.as_deref() {
            Some("non_defect") | Some("unreferenced") => {}
            _ => {
                return Err(PmWriteError::ValidationMsg(
                    "no-reference verdicts require unref_kind = non_defect|unreferenced"
                        .to_string(),
                ))
            }
        }
        // 非缺陷（无引用）的判定恒为 non_defect（§4.2：按"非缺陷"判定并关闭）。
        if req.unref_kind.as_deref() == Some("non_defect") && req.verdict != "non_defect" {
            return Err(PmWriteError::ValidationMsg(
                "unref_kind = non_defect requires verdict = non_defect".to_string(),
            ));
        }
    }

    let mut tx = pool.begin().await.map_err(PmWriteError::Db)?;
    let id: Uuid = sqlx::query_scalar(
        "INSERT INTO delivery.defect_triage \
         (tenant_id, project_id, issue_id, defect_ref_id, unref_kind, verdict, \
          c1_source, c1_quote, c2_source, c2_quote, c3_source, c3_quote, \
          route, routed_by, recorded_by) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15) \
         RETURNING id",
    )
    .bind(tenant_id)
    .bind(project_id)
    .bind(issue_id)
    .bind(req.defect_ref_id)
    .bind(req.unref_kind.as_deref())
    .bind(&req.verdict)
    .bind(req.c1_source.trim())
    .bind(req.c1_quote.as_deref())
    .bind(req.c2_source.trim())
    .bind(req.c2_quote.as_deref())
    .bind(req.c3_source.trim())
    .bind(req.c3_quote.as_deref())
    .bind(req.route.trim())
    .bind(actor_principal_id)
    .bind(actor_principal_id)
    .fetch_one(&mut *tx)
    .await
    .map_err(PmWriteError::Db)?;
    append_audit(
        &mut tx,
        project_id,
        &crate::actor::AuditActor::principal(actor_principal_id),
        "issue.defect_triage_recorded",
        "issue",
        Some(issue_id),
    )
    .await?;
    tx.commit().await.map_err(PmWriteError::Db)?;
    Ok(id)
}

/// 判定记录视图。
#[derive(Debug, serde::Serialize, sqlx::FromRow)]
pub struct TriageView {
    pub id: Uuid,
    pub defect_ref_id: Option<Uuid>,
    pub unref_kind: Option<String>,
    pub verdict: String,
    pub c1_source: String,
    pub c2_source: String,
    pub c3_source: String,
    pub route: String,
    pub routed_at: chrono::DateTime<chrono::Utc>,
    pub closed_at: Option<chrono::DateTime<chrono::Utc>>,
    pub closure_evidence: Option<String>,
}

pub async fn list_triage_records(
    pool: &PgPool,
    tenant_id: Uuid,
    project_id: Uuid,
    issue_id: Uuid,
) -> Result<Vec<TriageView>, PmWriteError> {
    sqlx::query_as(
        "SELECT id, defect_ref_id, unref_kind, verdict, c1_source, c2_source, c3_source, \
                route, routed_at, closed_at, closure_evidence \
         FROM delivery.defect_triage \
         WHERE tenant_id = $1 AND project_id = $2 AND issue_id = $3 \
         ORDER BY routed_at, id",
    )
    .bind(tenant_id)
    .bind(project_id)
    .bind(issue_id)
    .fetch_all(pool)
    .await
    .map_err(PmWriteError::Db)
}

/// OD-05 关闭回填：issue → resolved 时对判定记录回填关闭依据（一次，不改写
/// 判定本体）。带判定记录的 Issue 关闭必须携带对照证据（OD-05：路由目的地的
/// 工作交付并有对照证据后关闭；判定作出即关闭不被允许）。无判定记录的 Issue
/// 关闭行为不变（既有流程）。在调用方事务内执行（transition_issue 挂载）。
pub async fn close_backfill_conn(
    conn: &mut PgConnection,
    tenant_id: Uuid,
    project_id: Uuid,
    issue_id: Uuid,
    closure_evidence: Option<&str>,
    actor_principal_id: Uuid,
) -> Result<(), PmWriteError> {
    let triage_ids: Vec<Uuid> = sqlx::query_scalar(
        "SELECT id FROM delivery.defect_triage \
         WHERE tenant_id = $1 AND project_id = $2 AND issue_id = $3 \
           AND closed_at IS NULL \
         ORDER BY routed_at",
    )
    .bind(tenant_id)
    .bind(project_id)
    .bind(issue_id)
    .fetch_all(&mut *conn)
    .await
    .map_err(PmWriteError::Db)?;
    if triage_ids.is_empty() {
        return Ok(());
    }
    let evidence = closure_evidence.map(str::trim).filter(|e| !e.is_empty());
    let Some(evidence) = evidence else {
        return Err(PmWriteError::ValidationMsg(
            "OD-05: closing an issue with triage verdicts requires closure_evidence \
             (route-destination work delivered with comparison evidence)"
                .to_string(),
        ));
    };
    sqlx::query(
        "UPDATE delivery.defect_triage \
         SET closed_at = now(), closure_evidence = $4 \
         WHERE tenant_id = $1 AND project_id = $2 AND id = ANY($3) \
           AND closed_at IS NULL",
    )
    .bind(tenant_id)
    .bind(project_id)
    .bind(&triage_ids)
    .bind(evidence)
    .execute(&mut *conn)
    .await
    .map_err(PmWriteError::Db)?;
    append_audit(
        &mut *conn,
        project_id,
        &crate::actor::AuditActor::principal(actor_principal_id),
        "issue.defect_triage_closed",
        "issue",
        Some(issue_id),
    )
    .await?;
    Ok(())
}

// ───────────────────────── 三次对照材料组装（073 §5.1；增量 2）

/// C1 材料：任务书验收标准原文（任务书钉住的版本）。
#[derive(Debug, serde::Serialize, sqlx::FromRow)]
pub struct TaskCriterionMaterial {
    pub task_id: Uuid,
    pub task_status: Option<String>,
    pub text: String,
}

/// C2 材料：上游条目原文（钉住修订）。
#[derive(Debug, serde::Serialize)]
pub struct UpstreamMaterial {
    /// 出处串（编号@修订 或 WP@修订@criterion_key）
    pub source: String,
    pub text: String,
    /// 条目内 refs（引用链材料）
    pub refs: Vec<String>,
}

/// 三次对照材料（OD-02：机械组装，判定由规划会话作出；OD-04：C3 意图
/// 对照由 Owner 或其授权的规划会话确认，本材料只给出对照原文与出处，
/// 不含也不推断意图）。
#[derive(Debug, serde::Serialize)]
pub struct TriageMaterials {
    pub ref_id: Uuid,
    pub ref_kind: String,
    pub item_key: String,
    /// C1：任务书验收标准原文（空 = 任务书没要求该行为——规格缺口/缺陷的
    /// C1 特征；实现偏离的 C1 特征是原文存在且与观察行为不符）
    pub c1_task_criteria: Vec<TaskCriterionMaterial>,
    /// C2：上游条目原文（None = 上游没有该情形的对照对象——规格缺口的
    /// C2 特征）
    pub c2_upstream: Option<UpstreamMaterial>,
    /// C3 材料 = c2_upstream 原文 + 本说明（意图确认由人作出）
    pub c3_note: &'static str,
}

/// 按缺陷引用组装三次对照材料（073 §5.1；072 §6 查表的判据级投影）。
pub async fn triage_materials_for_ref(
    pool: &PgPool,
    tenant_id: Uuid,
    project_id: Uuid,
    defect_ref_id: Uuid,
) -> Result<TriageMaterials, PmWriteError> {
    type RefRow = (
        String,
        String,
        Option<Uuid>,
        Option<Uuid>,
        Option<Uuid>,
        Option<Uuid>,
        Option<Uuid>,
    );
    let r: Option<RefRow> = sqlx::query_as(
        "SELECT ref_kind, item_key, requirement_id, requirement_revision_id, \
                work_package_id, work_package_revision_id, task_criterion_id \
         FROM delivery.defect_ref \
         WHERE tenant_id = $1 AND project_id = $2 AND id = $3",
    )
    .bind(tenant_id)
    .bind(project_id)
    .bind(defect_ref_id)
    .fetch_optional(pool)
    .await
    .map_err(PmWriteError::Db)?;
    let Some((ref_kind, item_key, req_id, rev_id, wp_id, wp_rev, tc_id)) = r else {
        return Err(PmWriteError::ValidationMsg(
            "defect ref not found".to_string(),
        ));
    };

    let c1_task_criteria: Vec<TaskCriterionMaterial> = match ref_kind.as_str() {
        // 判据编号引用：经由上游指向链找交付方 Task（072 §6 查表）；
        // 规则引用按覆盖关系（直接或经例子）、例子引用按直接指向，取
        // 对应验收标准的交付方。
        "ac" | "rule" | "example" => {
            let Some(req) = req_id else {
                return Err(PmWriteError::ValidationMsg(
                    "item ref lost its requirement".to_string(),
                ));
            };
            let Some(rev) = rev_id else {
                return Err(PmWriteError::ValidationMsg(
                    "item ref lost its pinned revision".to_string(),
                ));
            };
            let keys: Vec<String> = match ref_kind.as_str() {
                "ac" => vec![item_key.clone()],
                // 规则引用：按覆盖关系取验收标准——直接指向该规则，或经检查
                // 该规则的例子（DEV-决策-012 U-1a；071 §9 的 AC→EX→R 形态下
                // 只认直接指向会取到空集）。
                "rule" => {
                    let content: serde_json::Value = sqlx::query_scalar(
                        "SELECT content FROM delivery.requirement_revision \
                         WHERE id = $1 AND requirement_id = $2",
                    )
                    .bind(rev)
                    .bind(req)
                    .fetch_one(pool)
                    .await
                    .map_err(PmWriteError::Db)?;
                    let items = crate::requirement_clarity::parse_items(&content)
                        .map_err(PmWriteError::ValidationMsg)?;
                    crate::requirement_clarity::acceptance_criteria_covering_rule(&items, &item_key)
                        .into_iter()
                        .map(str::to_string)
                        .collect()
                }
                // 例子引用：直接指向该例子的验收标准。
                _ => sqlx::query_scalar(
                    "SELECT item->>'id' \
                         FROM delivery.requirement_revision rr, \
                              jsonb_array_elements(rr.content->'items') item \
                         WHERE rr.id = $1 \
                           AND item->>'kind' = 'acceptance_criterion' \
                           AND COALESCE(item->>'deleted', 'false') <> 'true' \
                           AND EXISTS (SELECT 1 FROM jsonb_array_elements_text(item->'refs') ref \
                                        WHERE ref = $2)",
                )
                .bind(rev)
                .bind(&item_key)
                .fetch_all(pool)
                .await
                .map_err(PmWriteError::Db)?,
            };
            let mut rows: Vec<TaskCriterionMaterial> = Vec::new();
            for key in keys {
                for d in
                    lookup_deliverers_by_item_key(pool, tenant_id, project_id, req, &key).await?
                {
                    let Some(task_id) = d.task_id else {
                        continue;
                    };
                    let crits: Vec<(i32, String)> = sqlx::query_as(
                        "SELECT tc.ordinal, tc.text \
                         FROM delivery.task_acceptance_criterion tc \
                         WHERE tc.tenant_id = $1 AND tc.project_id = $2 \
                           AND tc.task_id = $3 ORDER BY tc.ordinal",
                    )
                    .bind(tenant_id)
                    .bind(project_id)
                    .bind(task_id)
                    .fetch_all(pool)
                    .await
                    .map_err(PmWriteError::Db)?;
                    for (ordinal, text) in crits {
                        rows.push(TaskCriterionMaterial {
                            task_id,
                            task_status: d.task_status.clone(),
                            text: format!("AC#{ordinal} {text}"),
                        });
                    }
                }
            }
            rows
        }
        // 结果标准引用：交付指向下的 Task 验收标准原文。
        "outcome_criterion" => {
            let Some(wp) = wp_id else {
                return Err(PmWriteError::ValidationMsg(
                    "outcome_criterion ref lost its work package".to_string(),
                ));
            };
            let Some(rev) = wp_rev else {
                return Err(PmWriteError::ValidationMsg(
                    "outcome_criterion ref lost its pinned revision".to_string(),
                ));
            };
            // DEV-TASK-140（0077）：criterion 表无 project 列；锚 = (tenant, wp, rev, key)。
            let criterion: Option<(Uuid,)> = sqlx::query_as(
                "SELECT oc.id FROM delivery.work_package_outcome_criterion oc \
                 WHERE oc.tenant_id = $1 \
                   AND oc.work_package_id = $2 AND oc.work_package_revision_id = $3 \
                   AND oc.criterion_key = $4",
            )
            .bind(tenant_id)
            .bind(wp)
            .bind(rev)
            .bind(&item_key)
            .fetch_optional(pool)
            .await
            .map_err(PmWriteError::Db)?;
            let Some((criterion_id,)) = criterion else {
                return Err(PmWriteError::ValidationMsg(
                    "pinned outcome criterion not found".to_string(),
                ));
            };
            sqlx::query_as(
                "SELECT t.id AS task_id, t.status AS task_status, tc.text \
                 FROM delivery.task_criterion_delivery_ref d \
                 JOIN delivery.task t \
                   ON t.tenant_id = d.tenant_id AND t.project_id = d.project_id \
                  AND t.id = d.task_id \
                 JOIN delivery.task_acceptance_criterion tc \
                   ON tc.tenant_id = d.tenant_id AND tc.project_id = d.project_id \
                  AND tc.id = d.task_criterion_id \
                 WHERE d.tenant_id = $1 AND d.project_id = $2 \
                   AND d.outcome_criterion_id = $3 \
                 ORDER BY t.created_at",
            )
            .bind(tenant_id)
            .bind(project_id)
            .bind(criterion_id)
            .fetch_all(pool)
            .await
            .map_err(PmWriteError::Db)?
        }
        // Task 验收标准引用：任务书原文即该判据行（C1 自身）。
        "task_criterion" => {
            let Some(tc) = tc_id else {
                return Err(PmWriteError::ValidationMsg(
                    "task_criterion ref lost its criterion row".to_string(),
                ));
            };
            sqlx::query_as(
                "SELECT t.id AS task_id, t.status AS task_status, tc.text \
                 FROM delivery.task_acceptance_criterion tc \
                 JOIN delivery.task t \
                   ON t.tenant_id = tc.tenant_id AND t.project_id = tc.project_id \
                  AND t.id = tc.task_id \
                 WHERE tc.tenant_id = $1 AND tc.project_id = $2 AND tc.id = $3",
            )
            .bind(tenant_id)
            .bind(project_id)
            .bind(tc)
            .fetch_all(pool)
            .await
            .map_err(PmWriteError::Db)?
        }
        other => {
            return Err(PmWriteError::ValidationMsg(format!(
                "unknown ref_kind {other:?}"
            )));
        }
    };

    let c2_upstream: Option<UpstreamMaterial> = match ref_kind.as_str() {
        "ac" | "rule" | "example" => {
            let Some(rev) = rev_id else {
                return Err(PmWriteError::ValidationMsg(
                    "item ref lost its pinned revision".to_string(),
                ));
            };
            let row: Option<(serde_json::Value,)> = sqlx::query_as(
                "SELECT item \
                 FROM delivery.requirement_revision rr, \
                      jsonb_array_elements(rr.content->'items') item \
                 WHERE rr.id = $1 \
                   AND item->>'id' = $2 AND item->>'kind' = $3 \
                   AND COALESCE(item->>'deleted', 'false') <> 'true'",
            )
            .bind(rev)
            .bind(&item_key)
            .bind(match ref_kind.as_str() {
                "ac" => "acceptance_criterion",
                other => other,
            })
            .fetch_optional(pool)
            .await
            .map_err(PmWriteError::Db)?;
            row.map(|(item,)| UpstreamMaterial {
                source: format!("{}@{} ({})", item_key, rev, ref_kind),
                text: item
                    .get("text")
                    .and_then(|t| t.as_str())
                    .unwrap_or_default()
                    .to_string(),
                refs: item
                    .get("refs")
                    .and_then(|r| r.as_array())
                    .map(|a| {
                        a.iter()
                            .filter_map(|v| v.as_str().map(str::to_string))
                            .collect()
                    })
                    .unwrap_or_default(),
            })
        }
        "outcome_criterion" => {
            let Some(wp) = wp_id else {
                return Err(PmWriteError::ValidationMsg(
                    "outcome_criterion ref lost its work package".to_string(),
                ));
            };
            let Some(rev) = wp_rev else {
                return Err(PmWriteError::ValidationMsg(
                    "outcome_criterion ref lost its pinned revision".to_string(),
                ));
            };
            // DEV-TASK-140（0077）：criterion 表无 project 列；锚 = (tenant, wp, rev, key)。
            let row: Option<(bool, String, String)> = sqlx::query_as(
                "SELECT required, verification_kind, \
                        COALESCE(criterion_definition_hash, '') \
                 FROM delivery.work_package_outcome_criterion \
                 WHERE tenant_id = $1 \
                   AND work_package_id = $2 AND work_package_revision_id = $3 \
                   AND criterion_key = $4",
            )
            .bind(tenant_id)
            .bind(wp)
            .bind(rev)
            .bind(&item_key)
            .fetch_optional(pool)
            .await
            .map_err(PmWriteError::Db)?;
            row.map(|(required, vk, h)| UpstreamMaterial {
                source: format!("{}/{}@{} (outcome_criterion)", item_key, wp, rev),
                text: format!("required={required} verification_kind={vk} definition_hash={h}"),
                refs: vec![],
            })
        }
        // Task 验收标准引用的 C2 = 其交付指向的上游结果标准（如已登记）。
        "task_criterion" => {
            let Some(tc) = tc_id else {
                return Err(PmWriteError::ValidationMsg(
                    "task_criterion ref lost its criterion row".to_string(),
                ));
            };
            let row: Option<(String, Uuid, Uuid, String)> = sqlx::query_as(
                "SELECT oc.criterion_key, d.work_package_id, \
                        oc.work_package_revision_id, \
                        COALESCE(oc.criterion_definition_hash, '') \
                 FROM delivery.task_criterion_delivery_ref d \
                 JOIN delivery.work_package_outcome_criterion oc \
                   ON oc.tenant_id = d.tenant_id \
                  AND oc.id = d.outcome_criterion_id \
                 WHERE d.tenant_id = $1 AND d.project_id = $2 \
                   AND d.task_criterion_id = $3 \
                 LIMIT 1",
            )
            .bind(tenant_id)
            .bind(project_id)
            .bind(tc)
            .fetch_optional(pool)
            .await
            .map_err(PmWriteError::Db)?;
            row.map(|(key, wp, rev, h)| UpstreamMaterial {
                source: format!("{}/{}@{} (outcome_criterion)", key, wp, rev),
                text: format!("criterion_key={key} definition_hash={h}"),
                refs: vec![],
            })
        }
        _ => None,
    };

    Ok(TriageMaterials {
        ref_id: defect_ref_id,
        ref_kind,
        item_key,
        c1_task_criteria,
        c2_upstream,
        c3_note: "C3 意图对照：比较上游条目原文与 Owner 现在的意图陈述；确认由 Owner 或其授权的规划会话作出（OD-04），AI 只准备材料",
    })
}
