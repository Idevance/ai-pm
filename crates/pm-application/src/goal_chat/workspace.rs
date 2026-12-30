//! Goal/Output/Subject Workspace 服务（S3；HCI-01 基线 §2.2/§2.10–§2.14）。
//!
//! 语义红线（实现不得越界）：
//! - Goal 只有 Pending/Confirmed；只有本模块 `confirm_goal`（显式用户动作）能置
//!   Confirmed；任何字段被修改后同一事务回到 Pending 并递增 revision（HCI-04）。
//!   LLM 的建议/普通对话不产生 Goal 行——提案只存在于 team_reply 的 metadata。
//! - Output 只在用户明确动作时持久化/保留；成熟度（draft/confirmed）是元数据，
//!   不构成访问级别；provenance（来源 Subject/Message）创建后不可被普通编辑改写
//!   （HCI-13/OUT-06）；来源消息必须在 source Subject 的可见 lineage 内（OUT-05）。
//! - Workspace 只列当前 Subject **自身形成**的 retained Outputs（AC-35：同
//!   Goal-chat 其他 Subject 的成果不自动进入）；工作认知（cognition_digest）是
//!   LLM 维护的最新摘要，不是权威 Domain Object（HCI-24）。
//! - 写操作要求 Goal-chat Active（终态保护 HCI-23）；授权同 S1 口径。

use super::{load_goal_chat, ActingPrincipal, GoalChatError};
use serde::{Deserialize, Serialize};
use sqlx::PgPool;
use uuid::Uuid;

// ───────────────────────────────────────────── Goal（HCI-03/04）

#[derive(Debug, Clone, Serialize, sqlx::FromRow)]
pub struct GoalView {
    pub id: Uuid,
    pub title: Option<String>,
    pub description: Option<String>,
    pub background: Option<String>,
    pub expected_outcome: Option<String>,
    pub status: String,
    pub revision: i64,
    pub created_at: chrono::DateTime<chrono::Utc>,
    pub updated_at: chrono::DateTime<chrono::Utc>,
}

#[derive(Debug, Deserialize)]
pub struct UpsertGoalRequest {
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub background: Option<String>,
    #[serde(default)]
    pub expected_outcome: Option<String>,
}

pub async fn list_goals(
    pool: &PgPool,
    acting: &ActingPrincipal<'_>,
    goal_chat_id: Uuid,
) -> Result<Vec<GoalView>, GoalChatError> {
    load_goal_chat(pool, acting, goal_chat_id).await?;
    let items: Vec<GoalView> = sqlx::query_as(
        "SELECT id, title, description, background, expected_outcome, status, revision, \
                created_at, updated_at \
           FROM goal_chat.goal WHERE tenant_id = $1 AND goal_chat_id = $2 \
          ORDER BY created_at, id",
    )
    .bind(acting.tenant_id)
    .bind(goal_chat_id)
    .fetch_all(pool)
    .await?;
    Ok(items)
}

/// 用户显式创建 Goal（Pending）。LLM 提案经用户在 UI 上的创建动作进入本入口。
///
/// 终态保护（HCI-23）：状态校验发生在 GoalChat 行锁之后（同一事务内读锁定行
/// 的 status），与 lifecycle 终态迁移（先锁同一行再改状态）串行化，杜绝
/// 锁外预检与迁移提交之间的竞态窗口。
pub async fn create_goal(
    pool: &PgPool,
    acting: &ActingPrincipal<'_>,
    goal_chat_id: Uuid,
    req: UpsertGoalRequest,
) -> Result<GoalView, GoalChatError> {
    load_goal_chat(pool, acting, goal_chat_id).await?;
    let goal_id = Uuid::new_v4();
    let mut tx = pool.begin().await?;
    // 锁序：GoalChat 行 → 读锁定行 status → 业务写（同一事务）。
    let status: Option<String> = sqlx::query_scalar(
        "SELECT status FROM goal_chat.goal_chat WHERE tenant_id = $1 AND id = $2 FOR UPDATE",
    )
    .bind(acting.tenant_id)
    .bind(goal_chat_id)
    .fetch_optional(&mut *tx)
    .await?;
    let Some(status) = status else {
        return Err(GoalChatError::NotFound("goal_chat_not_found"));
    };
    if status != "active" {
        return Err(GoalChatError::Conflict("goal_chat_not_active"));
    }
    sqlx::query(
        "INSERT INTO goal_chat.goal \
             (id, tenant_id, goal_chat_id, title, description, background, expected_outcome, status) \
          VALUES ($1, $2, $3, $4, $5, $6, $7, 'pending')",
    )
    .bind(goal_id)
    .bind(acting.tenant_id)
    .bind(goal_chat_id)
    .bind(req.title)
    .bind(req.description)
    .bind(req.background)
    .bind(req.expected_outcome)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    get_goal(pool, acting, goal_chat_id, goal_id).await
}

/// 全量替换四个内容字段。已确认 Goal 的任何修改：同一事务回到 Pending +
/// revision+1（HCI-04；V0.2 §3.8）。status/revision 不接受客户端 authority。
pub async fn update_goal(
    pool: &PgPool,
    acting: &ActingPrincipal<'_>,
    goal_chat_id: Uuid,
    goal_id: Uuid,
    req: UpsertGoalRequest,
) -> Result<GoalView, GoalChatError> {
    load_goal_chat(pool, acting, goal_chat_id).await?;
    let mut tx = pool.begin().await?;
    // 锁序：GoalChat 行 → 读锁定行 status → 业务写（同一事务，终态保护 HCI-23）。
    let status: Option<String> = sqlx::query_scalar(
        "SELECT status FROM goal_chat.goal_chat WHERE tenant_id = $1 AND id = $2 FOR UPDATE",
    )
    .bind(acting.tenant_id)
    .bind(goal_chat_id)
    .fetch_optional(&mut *tx)
    .await?;
    let Some(status) = status else {
        return Err(GoalChatError::NotFound("goal_chat_not_found"));
    };
    if status != "active" {
        return Err(GoalChatError::Conflict("goal_chat_not_active"));
    }
    let updated: Option<GoalView> = sqlx::query_as(
        "UPDATE goal_chat.goal \
            SET title = $3, description = $4, background = $5, expected_outcome = $6, \
                status = 'pending', revision = revision + 1, updated_at = now() \
          WHERE tenant_id = $1 AND goal_chat_id = $2 AND id = $7 \
          RETURNING id, title, description, background, expected_outcome, status, \
                    revision, created_at, updated_at",
    )
    .bind(acting.tenant_id)
    .bind(goal_chat_id)
    .bind(req.title)
    .bind(req.description)
    .bind(req.background)
    .bind(req.expected_outcome)
    .bind(goal_id)
    .fetch_optional(&mut *tx)
    .await?;
    tx.commit().await?;
    updated.ok_or(GoalChatError::NotFound("goal_not_found"))
}

/// 用户显式确认（HCI-03/04）。重复确认幂等返回当前行。
pub async fn confirm_goal(
    pool: &PgPool,
    acting: &ActingPrincipal<'_>,
    goal_chat_id: Uuid,
    goal_id: Uuid,
) -> Result<GoalView, GoalChatError> {
    load_goal_chat(pool, acting, goal_chat_id).await?;
    let mut tx = pool.begin().await?;
    // 锁序：GoalChat 行 → 读锁定行 status → 业务写（同一事务，终态保护 HCI-23）。
    let status: Option<String> = sqlx::query_scalar(
        "SELECT status FROM goal_chat.goal_chat WHERE tenant_id = $1 AND id = $2 FOR UPDATE",
    )
    .bind(acting.tenant_id)
    .bind(goal_chat_id)
    .fetch_optional(&mut *tx)
    .await?;
    let Some(status) = status else {
        return Err(GoalChatError::NotFound("goal_chat_not_found"));
    };
    if status != "active" {
        return Err(GoalChatError::Conflict("goal_chat_not_active"));
    }
    let updated: Option<GoalView> = sqlx::query_as(
        "UPDATE goal_chat.goal \
            SET status = 'confirmed', updated_at = now() \
          WHERE tenant_id = $1 AND goal_chat_id = $2 AND id = $3 \
          RETURNING id, title, description, background, expected_outcome, status, \
                    revision, created_at, updated_at",
    )
    .bind(acting.tenant_id)
    .bind(goal_chat_id)
    .bind(goal_id)
    .fetch_optional(&mut *tx)
    .await?;
    tx.commit().await?;
    updated.ok_or(GoalChatError::NotFound("goal_not_found"))
}

async fn get_goal(
    pool: &PgPool,
    acting: &ActingPrincipal<'_>,
    goal_chat_id: Uuid,
    goal_id: Uuid,
) -> Result<GoalView, GoalChatError> {
    load_goal_chat(pool, acting, goal_chat_id).await?;
    sqlx::query_as(
        "SELECT id, title, description, background, expected_outcome, status, revision, \
                created_at, updated_at \
           FROM goal_chat.goal WHERE tenant_id = $1 AND goal_chat_id = $2 AND id = $3",
    )
    .bind(acting.tenant_id)
    .bind(goal_chat_id)
    .bind(goal_id)
    .fetch_optional(pool)
    .await?
    .ok_or(GoalChatError::NotFound("goal_not_found"))
}

// ───────────────────────────────────────────── Output（HCI-09..13）

#[derive(Debug, Clone, Serialize, sqlx::FromRow)]
pub struct OutputRow {
    pub id: Uuid,
    pub source_subject_id: Uuid,
    pub provenance: serde_json::Value,
    pub title: String,
    pub content: String,
    pub maturity: String,
    pub retained_at: Option<chrono::DateTime<chrono::Utc>>,
    pub revision: i64,
    pub created_at: chrono::DateTime<chrono::Utc>,
    pub updated_at: chrono::DateTime<chrono::Utc>,
}

#[derive(Debug, Clone, Serialize)]
pub struct OutputView {
    #[serde(flatten)]
    pub row: OutputRow,
    /// 来源消息引用（创建顺序 ordinal）。
    pub sources: Vec<Uuid>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct CreateOutputRequest {
    pub source_subject_id: Uuid,
    #[serde(default)]
    pub source_message_ids: Vec<Uuid>,
    pub title: String,
    pub content: String,
    /// draft | confirmed（缺省 draft；仅元数据，不构成授权/发现门槛）。
    #[serde(default)]
    pub maturity: Option<String>,
}

/// 事务内共享实现（REST 与 Worker finalize 复用）：校验来源 lineage 后落行。
/// 返回 output id。已在调用方事务的 GoalChat 锁保护下。
pub(crate) async fn create_output_tx(
    conn: &mut sqlx::PgConnection,
    tenant_id: Uuid,
    goal_chat_id: Uuid,
    req: &CreateOutputRequest,
) -> Result<Uuid, GoalChatError> {
    let title = req.title.trim();
    let content = req.content.trim();
    if title.is_empty() {
        return Err(GoalChatError::Validation("output_title_required"));
    }
    if content.is_empty() {
        return Err(GoalChatError::Validation("output_content_required"));
    }
    let maturity = req.maturity.as_deref().unwrap_or("draft");
    if !matches!(maturity, "draft" | "confirmed") {
        return Err(GoalChatError::Validation("invalid_output_maturity"));
    }
    // Output provenance is the SubjectDiscussion owned by the selected Subject.
    let subject_discussion_id: Option<Uuid> = sqlx::query_scalar(
        "SELECT subject_discussion_id FROM goal_chat.subject \
          WHERE tenant_id = $1 AND goal_chat_id = $2 AND id = $3 AND status = 'active'",
    )
    .bind(tenant_id)
    .bind(goal_chat_id)
    .bind(req.source_subject_id)
    .fetch_optional(&mut *conn)
    .await?;
    let subject_discussion_id = subject_discussion_id
        .ok_or(GoalChatError::Validation("output_source_subject_not_found"))?;

    // Sources must be owned by this SubjectDiscussion. Cross-Discussion content
    // enters context only through explicit ContextReference entries.
    let mut seen = std::collections::HashSet::new();
    let mut ordered = Vec::new();
    for message_id in &req.source_message_ids {
        if seen.insert(*message_id) {
            ordered.push(*message_id);
        }
    }
    for message_id in &ordered {
        let exists: bool = sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM goal_chat.message \
              WHERE tenant_id = $1 AND goal_chat_id = $2 AND id = $3 \
                AND timeline_discussion_kind = 'subject' \
                AND timeline_discussion_id = $4)",
        )
        .bind(tenant_id)
        .bind(goal_chat_id)
        .bind(message_id)
        .bind(subject_discussion_id)
        .fetch_one(&mut *conn)
        .await?;
        if !exists {
            return Err(GoalChatError::Validation(
                "output_source_message_not_visible",
            ));
        }
    }
    let output_id = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO goal_chat.output \
             (id, tenant_id, goal_chat_id, provenance_subject_discussion_id, title, content, maturity) \
          VALUES ($1, $2, $3, $4, $5, $6, $7)",
    )
    .bind(output_id)
    .bind(tenant_id)
    .bind(goal_chat_id)
    .bind(subject_discussion_id)
    .bind(title)
    .bind(content)
    .bind(maturity)
    .execute(&mut *conn)
    .await?;
    for (ordinal, message_id) in ordered.iter().enumerate() {
        sqlx::query(
            "INSERT INTO goal_chat.output_source \
                 (tenant_id, goal_chat_id, output_id, source_message_id, ordinal) \
              VALUES ($1, $2, $3, $4, $5)",
        )
        .bind(tenant_id)
        .bind(goal_chat_id)
        .bind(output_id)
        .bind(message_id)
        .bind(ordinal as i32)
        .execute(&mut *conn)
        .await?;
    }
    Ok(output_id)
}

/// 用户显式保留（retained_at = 保留事实；未保留行不进入跨上下文发现）。
pub(crate) async fn retain_output_tx(
    conn: &mut sqlx::PgConnection,
    tenant_id: Uuid,
    goal_chat_id: Uuid,
    output_id: Uuid,
) -> Result<(), GoalChatError> {
    let updated = sqlx::query(
        "UPDATE goal_chat.output SET retained_at = now(), updated_at = now() \
          WHERE tenant_id = $1 AND goal_chat_id = $2 AND id = $3 AND retained_at IS NULL",
    )
    .bind(tenant_id)
    .bind(goal_chat_id)
    .bind(output_id)
    .execute(&mut *conn)
    .await?
    .rows_affected();
    if updated == 0 {
        // 已保留（幂等）或不存在——区分：查存在性。
        let exists: Option<bool> = sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM goal_chat.output \
                  WHERE tenant_id = $1 AND goal_chat_id = $2 AND id = $3)",
        )
        .bind(tenant_id)
        .bind(goal_chat_id)
        .bind(output_id)
        .fetch_one(&mut *conn)
        .await?;
        if exists.unwrap_or(false) {
            Ok(())
        } else {
            Err(GoalChatError::NotFound("output_not_found"))
        }
    } else {
        Ok(())
    }
}

/// 用户明确保留（REST 动作；HCI-10）。
///
/// 终态保护（HCI-23）：`cancelled` 的拒绝发生在 GoalChat 行锁之后（同一事务内
/// 读锁定行的 status），与 lifecycle 终态迁移（先锁同一行再改状态）串行化，杜绝
/// 锁外预检与迁移提交之间的竞态窗口。`completed` 不受影响（保留继续可用）。
pub async fn retain_output(
    pool: &PgPool,
    acting: &ActingPrincipal<'_>,
    goal_chat_id: Uuid,
    output_id: Uuid,
) -> Result<OutputView, GoalChatError> {
    load_goal_chat(pool, acting, goal_chat_id).await?;
    let mut tx = pool.begin().await?;
    // 锁序：GoalChat 行 → 读锁定行 status → 业务写（同一事务）。
    let status: Option<String> = sqlx::query_scalar(
        "SELECT status FROM goal_chat.goal_chat WHERE tenant_id = $1 AND id = $2 FOR UPDATE",
    )
    .bind(acting.tenant_id)
    .bind(goal_chat_id)
    .fetch_optional(&mut *tx)
    .await?;
    let Some(status) = status else {
        return Err(GoalChatError::NotFound("goal_chat_not_found"));
    };
    if status == "cancelled" {
        return Err(GoalChatError::Conflict("goal_chat_not_active"));
    }
    retain_output_tx(&mut tx, acting.tenant_id, goal_chat_id, output_id).await?;
    tx.commit().await?;
    get_output(pool, acting, goal_chat_id, output_id).await
}

/// 用户显式创建（未保留；HCI-09 草稿仅在消息 metadata 中，独立持久行只在
/// 用户动作后存在）。Active 才可创建。
pub async fn create_output(
    pool: &PgPool,
    acting: &ActingPrincipal<'_>,
    goal_chat_id: Uuid,
    req: CreateOutputRequest,
) -> Result<OutputView, GoalChatError> {
    load_goal_chat(pool, acting, goal_chat_id).await?;
    let mut tx = pool.begin().await?;
    // 锁序：GoalChat 行 → 读锁定行 status → 业务写（同一事务，终态保护 HCI-23）。
    let status: Option<String> = sqlx::query_scalar(
        "SELECT status FROM goal_chat.goal_chat WHERE tenant_id = $1 AND id = $2 FOR UPDATE",
    )
    .bind(acting.tenant_id)
    .bind(goal_chat_id)
    .fetch_optional(&mut *tx)
    .await?;
    let Some(status) = status else {
        return Err(GoalChatError::NotFound("goal_chat_not_found"));
    };
    if status != "active" {
        return Err(GoalChatError::Conflict("goal_chat_not_active"));
    }
    let output_id = create_output_tx(&mut tx, acting.tenant_id, goal_chat_id, &req).await?;
    tx.commit().await?;
    get_output(pool, acting, goal_chat_id, output_id).await
}

#[derive(Debug, Deserialize)]
pub struct UpdateOutputRequest {
    pub title: String,
    pub content: String,
    #[serde(default)]
    pub maturity: Option<String>,
}

/// 内容编辑（HCI-13/OUT-06）：命令不接受 provenance 字段；只更新 title/content/
/// maturity 与 revision。来源 Subject/Message 关系物理上不可达本命令。
pub async fn update_output(
    pool: &PgPool,
    acting: &ActingPrincipal<'_>,
    goal_chat_id: Uuid,
    output_id: Uuid,
    req: UpdateOutputRequest,
) -> Result<OutputView, GoalChatError> {
    load_goal_chat(pool, acting, goal_chat_id).await?;
    let title = req.title.trim();
    let content = req.content.trim();
    if title.is_empty() {
        return Err(GoalChatError::Validation("output_title_required"));
    }
    if content.is_empty() {
        return Err(GoalChatError::Validation("output_content_required"));
    }
    let maturity = req.maturity.as_deref().unwrap_or("draft");
    if !matches!(maturity, "draft" | "confirmed") {
        return Err(GoalChatError::Validation("invalid_output_maturity"));
    }
    let mut tx = pool.begin().await?;
    // 锁序：GoalChat 行 → 读锁定行 status → 业务写（同一事务，终态保护 HCI-23）。
    let status: Option<String> = sqlx::query_scalar(
        "SELECT status FROM goal_chat.goal_chat WHERE tenant_id = $1 AND id = $2 FOR UPDATE",
    )
    .bind(acting.tenant_id)
    .bind(goal_chat_id)
    .fetch_optional(&mut *tx)
    .await?;
    let Some(status) = status else {
        return Err(GoalChatError::NotFound("goal_chat_not_found"));
    };
    if status != "active" {
        return Err(GoalChatError::Conflict("goal_chat_not_active"));
    }
    let updated = sqlx::query(
        "UPDATE goal_chat.output \
            SET title = $3, content = $4, maturity = $5, revision = revision + 1, updated_at = now() \
          WHERE tenant_id = $1 AND goal_chat_id = $2 AND id = $6",
    )
    .bind(acting.tenant_id)
    .bind(goal_chat_id)
    .bind(title)
    .bind(content)
    .bind(maturity)
    .bind(output_id)
    .execute(&mut *tx)
    .await?
    .rows_affected();
    if updated == 0 {
        return Err(GoalChatError::NotFound("output_not_found"));
    }
    tx.commit().await?;
    get_output(pool, acting, goal_chat_id, output_id).await
}

pub async fn get_output(
    pool: &PgPool,
    acting: &ActingPrincipal<'_>,
    goal_chat_id: Uuid,
    output_id: Uuid,
) -> Result<OutputView, GoalChatError> {
    load_goal_chat(pool, acting, goal_chat_id).await?;
    let row: OutputRow = sqlx::query_as(
        "SELECT o.id, COALESCE(s.id, '00000000-0000-0000-0000-000000000000'::uuid) AS source_subject_id, \
                jsonb_build_object( \
                    'goal_discussion_id', o.provenance_goal_discussion_id, \
                    'subject_discussion_id', o.provenance_subject_discussion_id \
                ) AS provenance, o.title, o.content, o.maturity, o.retained_at, o.revision, o.created_at, o.updated_at \
           FROM goal_chat.output o \
           LEFT JOIN goal_chat.subject_discussion sd \
             ON sd.tenant_id = o.tenant_id AND sd.goal_chat_id = o.goal_chat_id \
            AND sd.id = o.provenance_subject_discussion_id \
           LEFT JOIN goal_chat.subject s \
             ON s.tenant_id = sd.tenant_id AND s.goal_chat_id = sd.goal_chat_id \
            AND s.id = sd.subject_id \
          WHERE o.tenant_id = $1 AND o.goal_chat_id = $2 AND o.id = $3",
    )
    .bind(acting.tenant_id)
    .bind(goal_chat_id)
    .bind(output_id)
    .fetch_optional(pool)
    .await?
    .ok_or(GoalChatError::NotFound("output_not_found"))?;
    let sources: Vec<Uuid> = sqlx::query_scalar(
        "SELECT source_message_id FROM goal_chat.output_source \
          WHERE tenant_id = $1 AND goal_chat_id = $2 AND output_id = $3 \
          ORDER BY ordinal",
    )
    .bind(acting.tenant_id)
    .bind(goal_chat_id)
    .bind(output_id)
    .fetch_all(pool)
    .await?;
    Ok(OutputView { row, sources })
}

// ───────────────────────────────────────────── Subject Workspace（HCI-11/24）

#[derive(Debug, Clone, Serialize)]
pub struct WorkspaceView {
    /// 当前 Subject **自身形成**的 retained Outputs（AC-35：不自动并入其他
    /// Subject 的成果；跨 Subject 引用走 discovery/显式引用路径）。
    pub outputs: Vec<OutputView>,
    /// LLM 维护的当前工作认知摘要（可为 null；不是权威 Domain Object）。
    /// DEV-TASK-119：信封 v2（authority 恒为 non_authoritative_working_cognition）。
    pub cognition: Option<super::cognition::CognitionDigestView>,
    /// 当前 Subject 的可见 Goals（Workspace Goal 区）。
    pub goals: Vec<GoalView>,
}

pub async fn get_workspace(
    pool: &PgPool,
    acting: &ActingPrincipal<'_>,
    goal_chat_id: Uuid,
    subject_id: Uuid,
) -> Result<WorkspaceView, GoalChatError> {
    load_goal_chat(pool, acting, goal_chat_id).await?;
    let subject_exists: Option<bool> = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM goal_chat.subject \
              WHERE tenant_id = $1 AND goal_chat_id = $2 AND id = $3)",
    )
    .bind(acting.tenant_id)
    .bind(goal_chat_id)
    .bind(subject_id)
    .fetch_one(pool)
    .await?;
    if !subject_exists.unwrap_or(false) {
        return Err(GoalChatError::NotFound("subject_not_found"));
    }
    let rows: Vec<OutputRow> = sqlx::query_as(
        "SELECT o.id, s.id AS source_subject_id, jsonb_build_object( \
                    'goal_discussion_id', o.provenance_goal_discussion_id, \
                    'subject_discussion_id', o.provenance_subject_discussion_id \
                ) AS provenance, o.title, o.content, o.maturity, o.retained_at, \
                o.revision, o.created_at, o.updated_at \
           FROM goal_chat.output o \
           JOIN goal_chat.subject_discussion sd \
             ON sd.tenant_id = o.tenant_id AND sd.goal_chat_id = o.goal_chat_id \
            AND sd.id = o.provenance_subject_discussion_id \
           JOIN goal_chat.subject s \
             ON s.tenant_id = sd.tenant_id AND s.goal_chat_id = sd.goal_chat_id \
            AND s.id = sd.subject_id \
          WHERE o.tenant_id = $1 AND o.goal_chat_id = $2 AND s.id = $3 \
            AND o.retained_at IS NOT NULL \
          ORDER BY o.retained_at DESC, o.id DESC",
    )
    .bind(acting.tenant_id)
    .bind(goal_chat_id)
    .bind(subject_id)
    .fetch_all(pool)
    .await?;
    let mut outputs = Vec::with_capacity(rows.len());
    for row in rows {
        let sources: Vec<Uuid> = sqlx::query_scalar(
            "SELECT source_message_id FROM goal_chat.output_source \
              WHERE tenant_id = $1 AND goal_chat_id = $2 AND output_id = $3 \
              ORDER BY ordinal",
        )
        .bind(acting.tenant_id)
        .bind(goal_chat_id)
        .bind(row.id)
        .fetch_all(pool)
        .await?;
        outputs.push(OutputView { row, sources });
    }
    // DEV-TASK-119：工作认知走信封 v2 容错读取（服务端补非权威标记/版本；
    // objects[] 展示形状保持不变，前端 S6/PR #12 兼容）。workspace 摘要视图
    // 剥离 detail；完整内容经 GET …/cognition?include=full。
    let cognition_row =
        super::cognition::load_subject_cognition(pool, acting.tenant_id, goal_chat_id, subject_id)
            .await?;
    let cognition = super::cognition::read_digest_view(&cognition_row, false);
    let goals: Vec<GoalView> = sqlx::query_as(
        "SELECT id, title, description, background, expected_outcome, status, revision, \
                created_at, updated_at \
           FROM goal_chat.goal WHERE tenant_id = $1 AND goal_chat_id = $2 \
          ORDER BY created_at, id",
    )
    .bind(acting.tenant_id)
    .bind(goal_chat_id)
    .fetch_all(pool)
    .await?;
    Ok(WorkspaceView {
        outputs,
        cognition,
        goals,
    })
}
