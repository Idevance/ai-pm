//! Goal-chat 生命周期与 sender-side 候选材料交接（S5；HCI-01 基线 §2.1/§2.9）。
//!
//! 红线：
//! - 只有用户显式动作能置 Completed / Cancelled（LLM 只能建议——建议只存在于
//!   回复文本，本模块没有 LLM 入口）；终态不重开（HCI-23）。
//! - complete：锁 GoalChat → 同事务终态化 queued/running Execution（清租约，
//!   迟到 Worker 从此 fencing 失败）→ 置 completed。
//! - Handoff 仅 sender-side（S0 V0.3 §6）：immutable 快照 + fingerprint +
//!   `UNIQUE(tenant_id, handoff_id)` 并发仲裁；重试复用同一 handoff_id 与
//!   同一快照，绑定/内容变化 → Conflict。阶段 1 受理链路（0091）后，REST
//!   mark-submitted 经受控适配层触发 AI-PM Candidate Intake
//!   （`crate::candidate_intake`），成功后 handoff 落 `accepted` + receipt_id。
//!   CUT 权威完全不在本模块（协议 Draft 0.2.8 §20–§22）。
//! - 选择成果不等于采纳，也不替代 AI-PM 中的逐条 CUT 确认（HCI-20）。

use super::{load_goal_chat, ActingPrincipal, GoalChatError, GoalChatRecord};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use sqlx::PgPool;
use uuid::Uuid;

// ───────────────────────────────────────────── 生命周期（HCI-17/18/23）

/// 用户确认完成（仅 Active 可迁移；已终态 → Conflict）。
pub async fn complete_goal_chat(
    pool: &PgPool,
    acting: &ActingPrincipal<'_>,
    goal_chat_id: Uuid,
) -> Result<GoalChatRecord, GoalChatError> {
    transition_to_terminal(pool, acting, goal_chat_id, "completed").await
}

/// 用户取消（同上；Cancelled 保留历史与已保留 Outputs，不进入交接）。
pub async fn cancel_goal_chat(
    pool: &PgPool,
    acting: &ActingPrincipal<'_>,
    goal_chat_id: Uuid,
) -> Result<GoalChatRecord, GoalChatError> {
    transition_to_terminal(pool, acting, goal_chat_id, "cancelled").await
}

async fn transition_to_terminal(
    pool: &PgPool,
    acting: &ActingPrincipal<'_>,
    goal_chat_id: Uuid,
    status: &str,
) -> Result<GoalChatRecord, GoalChatError> {
    let record = load_goal_chat(pool, acting, goal_chat_id).await?;
    if record.status != "active" {
        return Err(GoalChatError::Conflict("goal_chat_not_active"));
    }
    let mut tx = pool.begin().await?;
    // 锁序：GoalChat 行 → 执行终态化（实现准备设计 V0.2 §3.7 用户终态路径）。
    sqlx::query("SELECT id FROM goal_chat.goal_chat WHERE tenant_id = $1 AND id = $2 FOR UPDATE")
        .bind(acting.tenant_id)
        .bind(goal_chat_id)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or(GoalChatError::NotFound("goal_chat_not_found"))?;
    super::execution::terminalize_for_goal_chat(&mut tx, acting.tenant_id, goal_chat_id).await?;
    let updated = sqlx::query(
        "UPDATE goal_chat.goal_chat \
            SET status = $3, finished_at = now(), revision = revision + 1, updated_at = now() \
          WHERE tenant_id = $1 AND id = $2 AND status = 'active'",
    )
    .bind(acting.tenant_id)
    .bind(goal_chat_id)
    .bind(status)
    .execute(&mut *tx)
    .await?
    .rows_affected();
    if updated == 0 {
        // 与并发终态迁移竞态：先成功的一方胜出。
        return Err(GoalChatError::Conflict("goal_chat_not_active"));
    }
    tx.commit().await?;
    load_goal_chat(pool, acting, goal_chat_id).await
}

// ───────────────────────────────────────────── Handoff（HCI-19/20，仅 sender-side）

pub const HANDOFF_CONTRACT_V1: &str = "goal-chat-handoff-v1";

#[derive(Debug, Clone, Serialize, sqlx::FromRow)]
pub struct HandoffRow {
    pub id: Uuid,
    pub handoff_id: Uuid,
    pub goal_chat_id: Uuid,
    pub actor_principal_id: Uuid,
    pub owner_project_id: Option<Uuid>,
    pub owner_product_id: Option<Uuid>,
    pub contract_version: String,
    pub state: String,
    /// AI-PM Candidate Intake 受理回执引用（accepted 态非空，prepared 态为 NULL）。
    pub receipt_id: Option<Uuid>,
    pub created_at: chrono::DateTime<chrono::Utc>,
    pub submitted_at: Option<chrono::DateTime<chrono::Utc>>,
}

#[derive(Debug, Clone, Serialize)]
pub struct HandoffView {
    #[serde(flatten)]
    pub row: HandoffRow,
    /// fingerprint 的 hex 表示（32 字节 → 64 hex；快照不可变性对外凭据）。
    pub fingerprint: String,
}

#[derive(Debug, Deserialize)]
pub struct CreateHandoffRequest {
    /// Goal-chat 侧生成、首次发送前持久化；重试逐字节复用。
    pub handoff_id: Uuid,
    #[serde(default)]
    pub selected_output_ids: Vec<Uuid>,
    #[serde(default)]
    pub selected_goal_ids: Vec<Uuid>,
    /// 仅接受 `goal-chat-handoff-v1`（Alpha 冻结契约标识）。
    pub contract_version: String,
}

fn fingerprint_hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// 创建 sender-side 交接快照（仅 Completed；HCI-19）。
///
/// 幂等（S0 V0.3 §6.3 语义在 sender 侧对应实现）：同 (tenant, handoff_id) 且
/// fingerprint/绑定完全一致 → 返回原记录（重试恢复）；任何内容/绑定变化 →
/// Conflict，原快照不可覆盖。
pub async fn create_handoff(
    pool: &PgPool,
    acting: &ActingPrincipal<'_>,
    goal_chat_id: Uuid,
    req: CreateHandoffRequest,
) -> Result<HandoffView, GoalChatError> {
    let record = load_goal_chat(pool, acting, goal_chat_id).await?;
    if record.status != "completed" {
        // Active/Cancelled 一律不进入交接（HCI-19/AC-22）。
        return Err(GoalChatError::Conflict(
            "goal_chat_handoff_requires_completed",
        ));
    }
    if req.contract_version != HANDOFF_CONTRACT_V1 {
        return Err(GoalChatError::Validation("unsupported_handoff_contract"));
    }
    if req.selected_output_ids.is_empty() && req.selected_goal_ids.is_empty() {
        // HCI-17：允许零项交接——但零项交接不需要 handoff 记录；显式拒绝以免
        // 产生空快照（用户可直接完成而不发起交接）。
        return Err(GoalChatError::Validation("handoff_selection_empty"));
    }
    let dedup = |ids: &[Uuid]| -> Vec<Uuid> {
        let mut seen = std::collections::HashSet::new();
        ids.iter().filter(|id| seen.insert(**id)).copied().collect()
    };
    let output_ids = dedup(&req.selected_output_ids);
    let goal_ids = dedup(&req.selected_goal_ids);

    // 快照 = 不可变受理材料包（selected outputs + goals + provenance）。
    // 来源关系原样随行；所有权不转移。
    let mut tx = pool.begin().await?;
    sqlx::query("SELECT id FROM goal_chat.goal_chat WHERE tenant_id = $1 AND id = $2 FOR UPDATE")
        .bind(acting.tenant_id)
        .bind(goal_chat_id)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or(GoalChatError::NotFound("goal_chat_not_found"))?;
    let mut snapshot = serde_json::json!({
        "contract": HANDOFF_CONTRACT_V1,
        "goal_chat_id": goal_chat_id.to_string(),
        "owner_scope_kind": if record.owner_project_id.is_some() { "project" } else { "product" },
    });
    let mut outputs_json = Vec::with_capacity(output_ids.len());
    for output_id in &output_ids {
        let row: Option<(
            Uuid,
            String,
            String,
            String,
            Option<Uuid>,
            Option<Uuid>,
            Option<Uuid>,
        )> = sqlx::query_as(
            "SELECT o.id, o.title, o.content, o.maturity, sd.subject_id, \
                    o.provenance_goal_discussion_id, o.provenance_subject_discussion_id \
               FROM goal_chat.output o \
               LEFT JOIN goal_chat.subject_discussion sd \
                 ON sd.tenant_id = o.tenant_id AND sd.goal_chat_id = o.goal_chat_id \
                AND sd.id = o.provenance_subject_discussion_id \
              WHERE o.tenant_id = $1 AND o.goal_chat_id = $2 AND o.id = $3 \
                AND o.retained_at IS NOT NULL",
        )
        .bind(acting.tenant_id)
        .bind(goal_chat_id)
        .bind(output_id)
        .fetch_optional(&mut *tx)
        .await?;
        let Some((
            id,
            title,
            content,
            maturity,
            source_subject_id,
            provenance_goal_discussion_id,
            provenance_subject_discussion_id,
        )) = row
        else {
            return Err(GoalChatError::Validation("handoff_output_not_retained"));
        };
        let sources: Vec<Uuid> = sqlx::query_scalar(
            "SELECT source_message_id FROM goal_chat.output_source \
             WHERE tenant_id = $1 AND goal_chat_id = $2 AND output_id = $3 ORDER BY ordinal",
        )
        .bind(acting.tenant_id)
        .bind(goal_chat_id)
        .bind(output_id)
        .fetch_all(&mut *tx)
        .await?;
        outputs_json.push(serde_json::json!({
            "output_id": id,
            "title": title,
            "content": content,
            "maturity": maturity,
            "source_subject_id": source_subject_id,
            "provenance": {
                "goal_discussion_id": provenance_goal_discussion_id,
                "subject_discussion_id": provenance_subject_discussion_id
            },
            "source_message_ids": sources,
        }));
    }
    snapshot["selected_outputs"] = serde_json::Value::Array(outputs_json);
    let mut goals_json = Vec::with_capacity(goal_ids.len());
    for goal_id in &goal_ids {
        let row: Option<(Uuid, serde_json::Value)> = sqlx::query_as(
            "SELECT id, jsonb_build_object('goal_id', id, 'title', title, 'description', description, \
                    'background', background, 'expected_outcome', expected_outcome, 'status', status) \
             FROM goal_chat.goal WHERE tenant_id = $1 AND goal_chat_id = $2 AND id = $3",
        )
        .bind(acting.tenant_id)
        .bind(goal_chat_id)
        .bind(goal_id)
        .fetch_optional(&mut *tx)
        .await?;
        let Some((id, payload)) = row else {
            return Err(GoalChatError::Validation("handoff_goal_not_found"));
        };
        goals_json.push(payload);
        let _ = id;
    }
    snapshot["selected_goals"] = serde_json::Value::Array(goals_json);
    let canonical = serde_json_canonicalizer::to_string(&snapshot)
        .map_err(|_| GoalChatError::Conflict("goal_chat_conflict"))?;
    let fingerprint: [u8; 32] = Sha256::digest(canonical.as_bytes()).into();

    // 插入（UNIQUE(tenant_id, handoff_id) 仲裁并发）；冲突则比对完整绑定。
    let contract_version = req.contract_version.clone();
    let inserted = sqlx::query(
        "INSERT INTO goal_chat.handoff \
             (id, tenant_id, goal_chat_id, handoff_id, actor_principal_id, \
              owner_project_id, owner_product_id, contract_version, fingerprint, package_snapshot, state) \
          VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, 'prepared') \
          ON CONFLICT (tenant_id, handoff_id) DO NOTHING",
    )
    .bind(Uuid::new_v4())
    .bind(acting.tenant_id)
    .bind(goal_chat_id)
    .bind(req.handoff_id)
    .bind(acting.principal_id)
    .bind(record.owner_project_id)
    .bind(record.owner_product_id)
    .bind(contract_version.clone())
    .bind(fingerprint.as_slice())
    .bind(&snapshot)
    .execute(&mut *tx)
    .await?
    .rows_affected();
    tx.commit().await?;
    if inserted == 0 {
        // 已存在：重放（同绑定同指纹）返回原记录；变化 → Conflict。
        let existing = load_handoff_row(pool, acting, goal_chat_id, req.handoff_id).await?;
        let fingerprint_matches = sqlx::query_scalar(
            "SELECT fingerprint = $3 FROM goal_chat.handoff \
             WHERE tenant_id = $1 AND goal_chat_id = $2 AND handoff_id = $4 \
               AND actor_principal_id = $5 AND contract_version = $6",
        )
        .bind(acting.tenant_id)
        .bind(goal_chat_id)
        .bind(fingerprint.as_slice())
        .bind(req.handoff_id)
        .bind(acting.principal_id)
        .bind(contract_version)
        .fetch_one(pool)
        .await?;
        if fingerprint_matches {
            return Ok(existing);
        }
        return Err(GoalChatError::Conflict("goal_chat_conflict"));
    }
    load_handoff_row(pool, acting, goal_chat_id, req.handoff_id).await
}

/// 记录 AI-PM Candidate Intake 受理结果（阶段 1 受理链路，0091）。
///
/// 语义（协议 Draft 0.2.8 §20.6/§20.7；HCI G-6 §6.5）：
/// - `mark-submitted` 适配层先执行 Candidate Intake（receipt + audit 原子事务），
///   成功后调用本函数把 handoff 引用写入为 `accepted`；两段之间崩溃产生的
///   中间态（receipt 已提交、handoff 仍 prepared）由同 `handoff_id` 幂等重试
///   恢复，唯一约束保证至多一份 receipt。
/// - 受理失败时不调用本函数：handoff 保持 `prepared` 可重试；
///   重试复用原 handoff_id 与同一不可变快照。
/// - 已 `accepted` 的重复调用幂等回落到读取，不覆盖既有 receipt 引用。
pub async fn record_handoff_receipt(
    pool: &PgPool,
    acting: &ActingPrincipal<'_>,
    goal_chat_id: Uuid,
    handoff_id: Uuid,
    receipt_id: Uuid,
) -> Result<HandoffView, GoalChatError> {
    load_goal_chat(pool, acting, goal_chat_id).await?;
    sqlx::query(
        "UPDATE goal_chat.handoff \
            SET state = 'accepted', submitted_at = now(), receipt_id = $4 \
          WHERE tenant_id = $1 AND goal_chat_id = $2 AND handoff_id = $3 \
            AND state = 'prepared' AND receipt_id IS NULL",
    )
    .bind(acting.tenant_id)
    .bind(goal_chat_id)
    .bind(handoff_id)
    .bind(receipt_id)
    .execute(pool)
    .await?;
    // 幂等：已 accepted（同 receipt）或无行（404）直接回落到读取。
    load_handoff_row(pool, acting, goal_chat_id, handoff_id).await
}

pub async fn list_handoffs(
    pool: &PgPool,
    acting: &ActingPrincipal<'_>,
    goal_chat_id: Uuid,
) -> Result<Vec<HandoffView>, GoalChatError> {
    load_goal_chat(pool, acting, goal_chat_id).await?;
    let rows: Vec<FlatHandoffRow> = sqlx::query_as(
        "SELECT id, handoff_id, goal_chat_id, actor_principal_id, owner_project_id, \
                owner_product_id, contract_version, state, receipt_id, created_at, \
                submitted_at, fingerprint \
           FROM goal_chat.handoff WHERE tenant_id = $1 AND goal_chat_id = $2 \
          ORDER BY created_at DESC, id DESC",
    )
    .bind(acting.tenant_id)
    .bind(goal_chat_id)
    .fetch_all(pool)
    .await?;
    Ok(rows.into_iter().map(HandoffView::from_flat).collect())
}

async fn load_handoff_row(
    pool: &PgPool,
    acting: &ActingPrincipal<'_>,
    goal_chat_id: Uuid,
    handoff_id: Uuid,
) -> Result<HandoffView, GoalChatError> {
    let row: Option<FlatHandoffRow> = sqlx::query_as(
        "SELECT id, handoff_id, goal_chat_id, actor_principal_id, owner_project_id, \
                owner_product_id, contract_version, state, receipt_id, created_at, \
                submitted_at, fingerprint \
           FROM goal_chat.handoff WHERE tenant_id = $1 AND goal_chat_id = $2 AND handoff_id = $3",
    )
    .bind(acting.tenant_id)
    .bind(goal_chat_id)
    .bind(handoff_id)
    .fetch_optional(pool)
    .await?;
    let Some(flat) = row else {
        return Err(GoalChatError::NotFound("handoff_not_found"));
    };
    Ok(HandoffView::from_flat(flat))
}

/// 扁平查询行（tuple query_as 需要 Decode 列类型，不支持嵌套 struct）。
type FlatHandoffRow = (
    Uuid,
    Uuid,
    Uuid,
    Uuid,
    Option<Uuid>,
    Option<Uuid>,
    String,
    String,
    Option<Uuid>,
    chrono::DateTime<chrono::Utc>,
    Option<chrono::DateTime<chrono::Utc>>,
    Vec<u8>,
);

impl HandoffView {
    fn from_flat(flat: FlatHandoffRow) -> Self {
        HandoffView {
            row: HandoffRow {
                id: flat.0,
                handoff_id: flat.1,
                goal_chat_id: flat.2,
                actor_principal_id: flat.3,
                owner_project_id: flat.4,
                owner_product_id: flat.5,
                contract_version: flat.6,
                state: flat.7,
                receipt_id: flat.8,
                created_at: flat.9,
                submitted_at: flat.10,
            },
            fingerprint: fingerprint_hex(&flat.11),
        }
    }
}
