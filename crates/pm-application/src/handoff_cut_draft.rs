//! Candidate Intake 阶段 2：Handoff Receipt → CUT 草案生成与关联。
//!
//! 协议依据：`IVP-AI-PM-CANDIDATE-INTAKE-001` Draft 0.2.8 §16.8 / §20.5；
//! CUT 生命周期继续由 `IVP-AI-PM-COGNITION-CUT-001` 与既有 `cognition.cut`
//! 承载（生成、确认、冻结、三服务分发不在此模块扩张）。
//!
//! 红线：
//! - Receipt 仍只表示 durable accepted candidate package；CUT 草案是独立后续
//!   产物（§16.8.1）。本模块只在用户触发时读取 `handoff_receipt.package_payload`
//!   不可变快照，不读取/不改写 Goal-chat 原始消息（§16.6.1）。
//! - 每个 receipt 至多一次成功生成，结果 0..N 条（§16.8.2）。失败不写任何记录，
//!   可重试；重复/并发触发由 `UNIQUE (tenant_id, receipt_id)` 仲裁并返回既有
//!   结果，不产生重复 CUT（§16.7 / 阶段 2 验收）。
//! - 生成结果一律落既有 `cognition.cut` 且 `status = 'draft'`，绝不自动确认、
//!   冻结或分发；确认必须由用户逐条操作（§16.8.4/§16.8.5）。
//! - 来源追溯：每条 CUT 的 `source_kind = 'candidate_intake_handoff'`，
//!   `source_ref` 至少携带 receipt_id / handoff_id / goal_chat_id / 精确
//!   OwnerScope / content_fingerprint；`cut_draft_link` 提供批次与 ordinal 关联。
//! - 授权 fail closed：调用者须通过人机门（interactive/off + active human）与
//!   receipt 精确 OwnerScope 的 Candidate Intake 同规则授权（Project/Product
//!   均要求 owning-Team active human membership；§20.3 / §21.2）；receipt 与
//!   来源 handoff 的绑定不一致即拒绝，不凭客户端自报 scope 放行。
//! - 生成批次 + CUT 草案 + link + scope 审计在同一数据库事务原子提交：要么
//!   全部落盘，要么全部回滚（失败可重试）；Project 走 `governance.audit_log`，
//!   Product 走 `governance.tenant_audit_log`，不混用管线。

use chrono::{DateTime, SecondsFormat, Utc};
use serde_json::{json, Value};
use sqlx::{PgPool, Postgres, Transaction};
use uuid::Uuid;

use crate::authz::CallerScope;
use crate::candidate_intake::{
    audit_actor, authorize_product_scope, authorize_project_scope, fingerprint_hex,
    CandidateIntakeError, TrustedHumanContext,
};
use crate::cut::CutRecord;
use crate::cut_repo::PgCutRepository;
use pm_domain::cut_evidence::validate_amp1_payload;
use pm_domain::cut_lifecycle::CutStatus;

/// CUT `source_kind`：由已受理 handoff receipt 的候选包起草。
pub const HANDOFF_CUT_SOURCE_KIND: &str = "candidate_intake_handoff";

/// 单次生成允许的最大草案条数（与既有 CUT 生成上限一致）。
pub const MAX_HANDOFF_CUT_DRAFTS: usize = 8;

/// 生成批次审计的 target_type（Project/Product 两条管线共用）。
const AUDIT_TARGET_TYPE: &str = "candidate_intake_cut_draft_batch";

/// 审计 action（首次成功生成；重放不重复写）。
const AUDIT_ACTION_GENERATED: &str = "goal_chat_candidate_intake_cut_drafts_generated";

#[derive(Debug, thiserror::Error)]
pub enum HandoffCutDraftError {
    #[error("{0}")]
    NotFound(&'static str),
    #[error("{0}")]
    Conflict(&'static str),
    #[error("{0}")]
    Validation(&'static str),
    #[error("{0}")]
    Forbidden(&'static str),
    #[error(transparent)]
    Db(#[from] sqlx::Error),
}

fn map_intake_error(error: CandidateIntakeError) -> HandoffCutDraftError {
    match error {
        CandidateIntakeError::NotFound(m) => HandoffCutDraftError::NotFound(m),
        CandidateIntakeError::Conflict(m) => HandoffCutDraftError::Conflict(m),
        CandidateIntakeError::Validation(m) => HandoffCutDraftError::Validation(m),
        CandidateIntakeError::Forbidden(m) => HandoffCutDraftError::Forbidden(m),
        CandidateIntakeError::Db(err) => HandoffCutDraftError::Db(err),
    }
}

/// 可生成 CUT 草案的已受理 receipt 来源（服务端权威投影）。
///
/// `package_payload` 仅供生成流程内部使用，不直接对外回显（§22.5）。
#[derive(Debug, Clone)]
pub struct HandoffCutSource {
    pub receipt_id: Uuid,
    pub tenant_id: Uuid,
    pub handoff_id: Uuid,
    pub goal_chat_id: Uuid,
    pub owner_project_id: Option<Uuid>,
    pub owner_product_id: Option<Uuid>,
    pub contract_version: String,
    /// 服务端权威内容指纹 hex（32B → 64 hex）。
    pub content_fingerprint: String,
    pub package_payload: Value,
    pub accepted_at: DateTime<Utc>,
}

impl HandoffCutSource {
    pub fn owner_scope_kind(&self) -> &'static str {
        if self.owner_project_id.is_some() {
            "project"
        } else {
            "product"
        }
    }

    pub fn owner_scope_id(&self) -> Uuid {
        self.owner_project_id
            .or(self.owner_product_id)
            .expect("owner-scope XOR is enforced by the database")
    }
}

/// 一条 LLM 起草结果（待落库的 CUT draft 内容）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HandoffDraftSpec {
    pub title: String,
    pub summary: String,
    pub statement: String,
}

/// 一个 receipt 的 CUT 草案生成状态（GET 与 POST 的统一视图）。
#[derive(Debug, Clone)]
pub struct HandoffCutDraftState {
    /// NULL = 尚未成功生成（可从 zero 重试）。
    pub batch_id: Option<Uuid>,
    pub generated_at: Option<DateTime<Utc>>,
    /// 已生成的 CUT（按批次 ordinal 排序；0 条 = 已生成但无草案）。
    pub cuts: Vec<CutRecord>,
}

impl HandoffCutDraftState {
    pub fn generated(&self) -> bool {
        self.batch_id.is_some()
    }
}

/// `persist_generated_drafts` 的结果。
pub enum PersistOutcome {
    /// 本次事务首次落盘。
    Created(HandoffCutDraftState),
    /// 并发请求已先落盘：返回既有结果，不新建 CUT。
    AlreadyGenerated(HandoffCutDraftState),
}

/// 读取 `accepted` handoff receipt 并完成当前调用者的精确 OwnerScope 授权。
///
/// 顺序（fail closed）：
/// 1. 交互人类通道（interactive / 显式 dev-test off）；
/// 2. 来源 handoff 必须存在且 `state = 'accepted'` + `receipt_id` 非空；
/// 3. principal 当前有效（human + active，查库复验）；
/// 4. receipt 精确 OwnerScope 授权（Project/Product owning-Team active human
///    membership；Product 须 TrustedHuman 通道）；
/// 5. receipt 行与 handoff 绑定逐项一致（handoff_id / source_goal_chat_id /
///    owner scope），不一致按绑定冲突 fail closed。
pub async fn load_authorized_source(
    pool: &PgPool,
    ctx: &TrustedHumanContext,
    goal_chat_id: Uuid,
    handoff_id: Uuid,
) -> Result<HandoffCutSource, HandoffCutDraftError> {
    if ctx.auth_mode != "interactive" && ctx.auth_mode != "off" {
        return Err(HandoffCutDraftError::Forbidden(
            "candidate_intake_requires_interactive_human",
        ));
    }

    type HandoffRow = (String, Option<Uuid>, Option<Uuid>, Option<Uuid>);
    let handoff: Option<HandoffRow> = sqlx::query_as(
        "SELECT state, receipt_id, owner_project_id, owner_product_id \
           FROM goal_chat.handoff \
          WHERE tenant_id = $1 AND goal_chat_id = $2 AND handoff_id = $3",
    )
    .bind(ctx.tenant_id)
    .bind(goal_chat_id)
    .bind(handoff_id)
    .fetch_optional(pool)
    .await?;
    let Some((state, receipt_id, handoff_project, handoff_product)) = handoff else {
        return Err(HandoffCutDraftError::NotFound("handoff_not_found"));
    };
    if state != "accepted" {
        // 未受理的 handoff 不能查看或生成 CUT 草案（明确错误，不静默空结果）。
        return Err(HandoffCutDraftError::Conflict(
            "candidate_intake_receipt_not_accepted",
        ));
    }
    let Some(receipt_id) = receipt_id else {
        return Err(HandoffCutDraftError::Conflict(
            "candidate_intake_receipt_not_accepted",
        ));
    };

    let human_ok: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM core.principal \
          WHERE id = $1 AND kind = 'human' AND is_active)",
    )
    .bind(ctx.principal_id)
    .fetch_one(pool)
    .await?;
    if !human_ok {
        return Err(HandoffCutDraftError::Forbidden(
            "candidate_intake_requires_active_human_principal",
        ));
    }

    // 精确 OwnerScope 授权：与阶段 1 受理同一规则（owning-Team active human
    // membership；Product 不依赖 product_member 角色、不从关联 Project 推导）。
    let mut conn = pool.acquire().await?;
    match (handoff_project, handoff_product) {
        (Some(project_id), None) => {
            authorize_project_scope(&mut conn, ctx.tenant_id, project_id, ctx.principal_id)
                .await
                .map_err(map_intake_error)?;
        }
        (None, Some(product_id)) => {
            if CallerScope::from_auth_mode(&ctx.auth_mode) != CallerScope::TrustedHuman {
                return Err(HandoffCutDraftError::Forbidden(
                    "product_candidate_intake_requires_interactive_human",
                ));
            }
            authorize_product_scope(&mut conn, ctx.tenant_id, product_id, ctx.principal_id)
                .await
                .map_err(map_intake_error)?;
        }
        _ => {
            return Err(HandoffCutDraftError::Validation(
                "candidate_intake_owner_scope_invalid",
            ));
        }
    }
    drop(conn);

    type ReceiptRow = (
        Uuid,
        Uuid,
        Uuid,
        Option<Uuid>,
        Option<Uuid>,
        String,
        Vec<u8>,
        Value,
        DateTime<Utc>,
    );
    let receipt: Option<ReceiptRow> = sqlx::query_as(
        "SELECT id, handoff_id, source_goal_chat_id, owner_project_id, owner_product_id, \
                contract_version, content_fingerprint, package_payload, accepted_at \
           FROM candidate_intake.handoff_receipt \
          WHERE tenant_id = $1 AND id = $2",
    )
    .bind(ctx.tenant_id)
    .bind(receipt_id)
    .fetch_optional(pool)
    .await?;
    let Some((
        id,
        receipt_handoff_id,
        source_goal_chat_id,
        owner_project_id,
        owner_product_id,
        contract_version,
        content_fingerprint,
        package_payload,
        accepted_at,
    )) = receipt
    else {
        return Err(HandoffCutDraftError::NotFound(
            "candidate_intake_receipt_not_found",
        ));
    };
    if receipt_handoff_id != handoff_id
        || source_goal_chat_id != goal_chat_id
        || owner_project_id != handoff_project
        || owner_product_id != handoff_product
    {
        return Err(HandoffCutDraftError::Conflict(
            "candidate_intake_receipt_binding_mismatch",
        ));
    }
    if content_fingerprint.len() != 32 {
        return Err(HandoffCutDraftError::Validation(
            "candidate_intake_receipt_fingerprint_invalid",
        ));
    }
    Ok(HandoffCutSource {
        receipt_id: id,
        tenant_id: ctx.tenant_id,
        handoff_id,
        goal_chat_id,
        owner_project_id,
        owner_product_id,
        contract_version,
        content_fingerprint: fingerprint_hex(&content_fingerprint),
        package_payload,
        accepted_at,
    })
}

/// 读取 receipt 的既有生成状态（batch + 关联 CUT）；未生成返回空状态。
pub async fn load_state(
    pool: &PgPool,
    tenant_id: Uuid,
    receipt_id: Uuid,
) -> Result<HandoffCutDraftState, HandoffCutDraftError> {
    let batch: Option<(Uuid, DateTime<Utc>)> = sqlx::query_as(
        "SELECT id, created_at FROM candidate_intake.cut_draft_batch \
          WHERE tenant_id = $1 AND receipt_id = $2",
    )
    .bind(tenant_id)
    .bind(receipt_id)
    .fetch_optional(pool)
    .await?;
    let Some((batch_id, generated_at)) = batch else {
        return Ok(HandoffCutDraftState {
            batch_id: None,
            generated_at: None,
            cuts: Vec::new(),
        });
    };
    let cuts = PgCutRepository::new(pool)
        .list_for_batch(&tenant_id.to_string(), batch_id)
        .await
        .map_err(|err| match err {
            crate::cut_repo::CutRepoError::Sqlx(e) => HandoffCutDraftError::Db(e),
            other => {
                tracing::warn!(error = %other, "handoff cut draft batch decode failed");
                HandoffCutDraftError::Db(sqlx::Error::Protocol("cut decode".into()))
            }
        })?;
    Ok(HandoffCutDraftState {
        batch_id: Some(batch_id),
        generated_at: Some(generated_at),
        cuts,
    })
}

/// 在一个事务内落盘「生成批次 + 0..N 条 draft CUT + link + scope 审计」。
///
/// - 批次插入以 `ON CONFLICT (tenant_id, receipt_id) DO NOTHING` 仲裁并发：
///   未抢到（`None`）→ 回滚并返回 `AlreadyGenerated(既有状态)`，绝不产生重复
///   CUT。
/// - 任意一条 CUT 校验失败或写入失败 → 整体回滚（批次也不存在），可重试。
/// - 生成结果一律 `status = 'draft'`；本函数没有任何确认/冻结/分发副作用。
pub async fn persist_generated_drafts(
    pool: &PgPool,
    ctx: &TrustedHumanContext,
    source: &HandoffCutSource,
    drafts: &[HandoffDraftSpec],
    now: DateTime<Utc>,
) -> Result<PersistOutcome, HandoffCutDraftError> {
    if drafts.len() > MAX_HANDOFF_CUT_DRAFTS {
        return Err(HandoffCutDraftError::Validation(
            "handoff_cut_draft_too_many",
        ));
    }

    let mut tx: Transaction<'static, Postgres> = pool.begin().await?;
    let batch_id = Uuid::new_v4();
    let inserted: Option<Uuid> = sqlx::query_scalar(
        "INSERT INTO candidate_intake.cut_draft_batch \
             (id, tenant_id, receipt_id, actor_principal_id, created_at) \
         VALUES ($1, $2, $3, $4, $5) \
         ON CONFLICT (tenant_id, receipt_id) DO NOTHING \
         RETURNING id",
    )
    .bind(batch_id)
    .bind(ctx.tenant_id)
    .bind(source.receipt_id)
    .bind(ctx.principal_id)
    .bind(now)
    .fetch_optional(&mut *tx)
    .await?;
    let Some(batch_id) = inserted else {
        // 并发/重复触发：既有批次已落盘；回滚本事务并返回既有结果。
        tx.rollback().await?;
        let existing = load_state(pool, ctx.tenant_id, source.receipt_id).await?;
        return Ok(PersistOutcome::AlreadyGenerated(existing));
    };

    let ts = now.to_rfc3339_opts(SecondsFormat::Millis, true);
    let tenant_str = ctx.tenant_id.to_string();
    let mut created = Vec::with_capacity(drafts.len());
    let mut cut_ids = Vec::with_capacity(drafts.len());

    for (ordinal, spec) in drafts.iter().enumerate() {
        let title = spec.title.trim();
        let statement = spec.statement.trim();
        if title.is_empty() || title.chars().count() > 200 {
            return Err(HandoffCutDraftError::Validation(
                "handoff_cut_draft_invalid_title",
            ));
        }
        if spec.summary.chars().count() > 1000 {
            return Err(HandoffCutDraftError::Validation(
                "handoff_cut_draft_invalid_summary",
            ));
        }
        if statement.is_empty() || statement.chars().count() > 20_000 {
            return Err(HandoffCutDraftError::Validation(
                "handoff_cut_draft_invalid_statement",
            ));
        }

        let cut_id = Uuid::new_v4();
        let source_ref = build_source_ref(source, batch_id, ordinal);
        let payload = build_payload(spec, &source_ref);

        // 提前以 AMP-1 冻结形态校验，避免落一条永远无法确认的草案。
        let mut skeleton = payload.as_object().cloned().unwrap_or_default();
        skeleton.insert("cut_id".into(), json!(cut_id.to_string()));
        skeleton.insert("tenant_id".into(), json!(tenant_str));
        skeleton.insert("title".into(), json!(title));
        skeleton.insert("created_at".into(), json!(ts));
        skeleton.insert("frozen_at".into(), json!(ts));
        let errors = validate_amp1_payload(&Value::Object(skeleton));
        if !errors.is_empty() {
            return Err(HandoffCutDraftError::Validation(
                "handoff_cut_draft_invalid_payload",
            ));
        }

        sqlx::query(
            "INSERT INTO cognition.cut \
                 (id, tenant_id, title, payload, status, draft_revision, source_kind, \
                  source_ref, created_by_kind, created_by_id, service_state, created_at, updated_at) \
             VALUES ($1, $2, $3, $4, 'draft', 1, $5, $6, 'user', $7, '{}'::jsonb, $8, $8)",
        )
        .bind(cut_id)
        .bind(ctx.tenant_id)
        .bind(title)
        .bind(&payload)
        .bind(HANDOFF_CUT_SOURCE_KIND)
        .bind(&source_ref)
        .bind(ctx.principal_id)
        .bind(now)
        .execute(&mut *tx)
        .await?;
        sqlx::query(
            "INSERT INTO candidate_intake.cut_draft_link \
                 (tenant_id, batch_id, ordinal, cut_id, created_at) \
             VALUES ($1, $2, $3, $4, $5)",
        )
        .bind(ctx.tenant_id)
        .bind(batch_id)
        .bind(ordinal as i32)
        .bind(cut_id)
        .bind(now)
        .execute(&mut *tx)
        .await?;

        cut_ids.push(cut_id);
        created.push(CutRecord {
            id: cut_id.to_string(),
            tenant_id: tenant_str.clone(),
            title: title.to_string(),
            payload,
            payload_digest: None,
            status: CutStatus::Draft,
            draft_revision: 1,
            user_edited_revision: None,
            llm_reviewed_revision: None,
            llm_reviewed_at: None,
            source_kind: HANDOFF_CUT_SOURCE_KIND.to_string(),
            source_ref: Some(source_ref),
            created_by_kind: "user".to_string(),
            created_by_id: Some(ctx.principal_id.to_string()),
            confirmed_by: None,
            confirmed_at: None,
            frozen_at: None,
            frozen_payload: None,
            frozen_payload_digest: None,
            service_state: json!({}),
            created_at: ts.clone(),
            updated_at: ts.clone(),
        });
    }

    append_scope_audit(&mut tx, ctx, source, batch_id, &cut_ids).await?;
    tx.commit().await?;

    Ok(PersistOutcome::Created(HandoffCutDraftState {
        batch_id: Some(batch_id),
        generated_at: Some(now),
        cuts: created,
    }))
}

fn build_source_ref(source: &HandoffCutSource, batch_id: Uuid, ordinal: usize) -> Value {
    json!({
        "receipt_id": source.receipt_id.to_string(),
        "batch_id": batch_id.to_string(),
        "ordinal": ordinal,
        "handoff_id": source.handoff_id.to_string(),
        "goal_chat_id": source.goal_chat_id.to_string(),
        "owner_scope_kind": source.owner_scope_kind(),
        "owner_scope_id": source.owner_scope_id().to_string(),
        "contract_version": source.contract_version,
        "content_fingerprint": source.content_fingerprint,
    })
}

fn build_payload(spec: &HandoffDraftSpec, source_ref: &Value) -> Value {
    let reference = json!({
        "kind": HANDOFF_CUT_SOURCE_KIND,
        "ref": source_ref,
    });
    json!({
        "summary": spec.summary.trim(),
        "statement": spec.statement.trim(),
        "source": reference,
        "evidence": [{
            "kind": "conversation",
            "ref": {
                "receipt_id": source_ref["receipt_id"],
                "handoff_id": source_ref["handoff_id"],
                "goal_chat_id": source_ref["goal_chat_id"],
            },
        }],
    })
}

/// scope 审计（与批次/CUT 落盘同一事务）：Project → `governance.audit_log`；
/// Product → `governance.tenant_audit_log`。两条管线不可混用。只记录标识与
/// 计数，不复制候选包正文。
async fn append_scope_audit(
    tx: &mut Transaction<'static, Postgres>,
    ctx: &TrustedHumanContext,
    source: &HandoffCutSource,
    batch_id: Uuid,
    cut_ids: &[Uuid],
) -> Result<(), HandoffCutDraftError> {
    let actor = audit_actor(ctx);
    let after = json!({
        "receipt_id": source.receipt_id,
        "handoff_id": source.handoff_id,
        "goal_chat_id": source.goal_chat_id,
        "owner_scope_kind": source.owner_scope_kind(),
        "owner_scope_id": source.owner_scope_id(),
        "cut_ids": cut_ids.iter().map(|id| id.to_string()).collect::<Vec<_>>(),
        "cut_count": cut_ids.len(),
    });
    match (source.owner_project_id, source.owner_product_id) {
        (Some(project_id), None) => {
            crate::pm_write::audit::append_audit_with_after(
                &mut *tx,
                project_id,
                &actor,
                AUDIT_ACTION_GENERATED,
                AUDIT_TARGET_TYPE,
                Some(batch_id),
                after,
            )
            .await?;
        }
        (None, Some(_product_id)) => {
            // Product 审计走 tenant_audit_log 管线（§21.3），不伪造 Project anchor。
            crate::product::audit(
                tx,
                ctx.tenant_id,
                &actor,
                AUDIT_ACTION_GENERATED,
                AUDIT_TARGET_TYPE,
                batch_id,
                None,
                Some(after),
            )
            .await
            .map_err(|error| map_intake_error(map_product_error(error)))?;
        }
        _ => {
            return Err(HandoffCutDraftError::Validation(
                "candidate_intake_owner_scope_invalid",
            ));
        }
    }
    Ok(())
}

fn map_product_error(error: crate::product::ProductError) -> CandidateIntakeError {
    match error {
        crate::product::ProductError::Db(err) => CandidateIntakeError::Db(err),
        crate::product::ProductError::NotFound => {
            CandidateIntakeError::Validation("candidate_intake_owner_scope_not_found")
        }
        crate::product::ProductError::Validation(m) => CandidateIntakeError::Validation(m),
        crate::product::ProductError::Conflict(m) => CandidateIntakeError::Conflict(m),
        crate::product::ProductError::Forbidden(m) => CandidateIntakeError::Forbidden(m),
        crate::product::ProductError::RuleRejected(_, _) => {
            CandidateIntakeError::Validation("candidate_intake_audit_rejected")
        }
    }
}
