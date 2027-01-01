//! HCI-01 V0.4 Discussion and Subject application operations.
//!
//! GoalDiscussion and SubjectDiscussion are first-class, independent histories.
//! GoalChat remains PostgreSQL-backed; this module does not publish to RabbitMQ.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sqlx::PgPool;
use uuid::Uuid;

use super::{ensure_scope_access, ActingPrincipal, GoalChatError, OwnerScope};

#[derive(Debug, Clone, Serialize, sqlx::FromRow)]
pub struct GoalDiscussionView {
    pub id: Uuid,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, sqlx::FromRow)]
pub struct SubjectDiscussionView {
    pub id: Uuid,
    pub subject_id: Uuid,
    pub subject_title: Option<String>,
    pub status: String,
    pub abolished_subject_status: String,
    pub archived_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, Serialize)]
pub struct DiscussionsView {
    pub goal_discussion: GoalDiscussionView,
    pub subject_discussions: Vec<SubjectDiscussionView>,
}

#[derive(Debug, Clone, Serialize)]
pub struct SubjectView {
    pub id: Uuid,
    pub derived_from_subject_id: Option<Uuid>,
    pub title: Option<String>,
    pub description: Option<String>,
    pub status: String,
    pub abolished_at: Option<DateTime<Utc>>,
    pub official_name_confirmed_by: Option<Uuid>,
    pub official_name_confirmed_at: Option<DateTime<Utc>>,
    pub current_direction_child_subject_id: Option<Uuid>,
    pub final_conclusion_child_subject_id: Option<Uuid>,
    pub subject_discussion_id: Uuid,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Deserialize)]
pub struct CreateSubjectRequest {
    #[serde(default)]
    pub derived_from_subject_id: Option<Uuid>,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub client_request_id: Option<Uuid>,
}

#[derive(Debug, Clone, sqlx::FromRow)]
struct SubjectRow {
    id: Uuid,
    derived_from_subject_id: Option<Uuid>,
    title: Option<String>,
    description: Option<String>,
    status: String,
    abolished_at: Option<DateTime<Utc>>,
    official_name_confirmed_by: Option<Uuid>,
    official_name_confirmed_at: Option<DateTime<Utc>>,
    current_direction_child_subject_id: Option<Uuid>,
    final_conclusion_child_subject_id: Option<Uuid>,
    subject_discussion_id: Uuid,
    created_at: DateTime<Utc>,
    updated_at: DateTime<Utc>,
}

impl From<SubjectRow> for SubjectView {
    fn from(row: SubjectRow) -> Self {
        Self {
            id: row.id,
            derived_from_subject_id: row.derived_from_subject_id,
            title: row.title,
            description: row.description,
            status: row.status,
            abolished_at: row.abolished_at,
            official_name_confirmed_by: row.official_name_confirmed_by,
            official_name_confirmed_at: row.official_name_confirmed_at,
            current_direction_child_subject_id: row.current_direction_child_subject_id,
            final_conclusion_child_subject_id: row.final_conclusion_child_subject_id,
            subject_discussion_id: row.subject_discussion_id,
            created_at: row.created_at,
            updated_at: row.updated_at,
        }
    }
}

async fn authorized_goal_chat(
    pool: &PgPool,
    acting: &ActingPrincipal<'_>,
    goal_chat_id: Uuid,
) -> Result<(String, OwnerScope), GoalChatError> {
    let row: Option<(String, Option<Uuid>, Option<Uuid>)> = sqlx::query_as(
        "SELECT status, owner_project_id, owner_product_id \
           FROM goal_chat.goal_chat WHERE tenant_id = $1 AND id = $2",
    )
    .bind(acting.tenant_id)
    .bind(goal_chat_id)
    .fetch_optional(pool)
    .await?;

    let (status, project_id, product_id) =
        row.ok_or(GoalChatError::NotFound("goal_chat_not_found"))?;
    let scope = match (project_id, product_id) {
        (Some(id), None) => OwnerScope::Project(id),
        (None, Some(id)) => OwnerScope::Product(id),
        _ => return Err(GoalChatError::NotFound("goal_chat_not_found")),
    };
    ensure_scope_access(pool, acting, scope).await?;
    Ok((status, scope))
}

#[derive(Debug, Clone, Serialize)]
pub struct GoalChatV04View {
    pub id: Uuid,
    pub owner_scope: super::OwnerScopeRef,
    pub status: String,
    pub goal_discussion_id: Uuid,
    pub collaboration_mode: String,
    pub revision: i64,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    /// 可读标题（LLM 依 Goal 首条用户消息生成，用户可改；NULL = 尚未生成）。
    pub title: Option<String>,
}

/// Create a GoalChat with its single GoalDiscussion. V0.4 creates no Root Subject.
pub async fn create_goal_chat_v04(
    pool: &PgPool,
    acting: &ActingPrincipal<'_>,
    req: super::CreateGoalChatRequest,
) -> Result<GoalChatV04View, GoalChatError> {
    ensure_scope_access(pool, acting, req.owner_scope).await?;
    let collaboration_mode = match req.collaboration_mode.as_deref() {
        None | Some("single_lead") => "single_lead",
        Some("member_team") => "member_team",
        Some(_) => return Err(GoalChatError::Validation("invalid_goal_chat_request")),
    };
    let (owner_project_id, owner_product_id) = match req.owner_scope {
        OwnerScope::Project(id) => (Some(id), None),
        OwnerScope::Product(id) => (None, Some(id)),
    };

    let goal_chat_id = Uuid::new_v4();
    let discussion_id = Uuid::new_v4();
    let mut tx = pool.begin().await?;

    sqlx::query(
        "INSERT INTO goal_chat.goal_chat \
             (id, tenant_id, owner_project_id, owner_product_id, status, created_by, \
              collaboration_mode, goal_discussion_id) \
          VALUES ($1, $2, $3, $4, 'active', $5, $6, $7)",
    )
    .bind(goal_chat_id)
    .bind(acting.tenant_id)
    .bind(owner_project_id)
    .bind(owner_product_id)
    .bind(acting.principal_id)
    .bind(collaboration_mode)
    .bind(discussion_id)
    .execute(&mut *tx)
    .await?;

    let created_at: DateTime<Utc> = sqlx::query_scalar(
        "INSERT INTO goal_chat.goal_discussion (id, tenant_id, goal_chat_id) \
         VALUES ($1, $2, $3) RETURNING created_at",
    )
    .bind(discussion_id)
    .bind(acting.tenant_id)
    .bind(goal_chat_id)
    .fetch_one(&mut *tx)
    .await?;

    let (revision, updated_at): (i64, DateTime<Utc>) = sqlx::query_as(
        "SELECT revision, updated_at FROM goal_chat.goal_chat \
          WHERE tenant_id = $1 AND id = $2",
    )
    .bind(acting.tenant_id)
    .bind(goal_chat_id)
    .fetch_one(&mut *tx)
    .await?;

    tx.commit().await?;

    Ok(GoalChatV04View {
        id: goal_chat_id,
        owner_scope: req.owner_scope.as_ref(),
        status: "active".to_string(),
        goal_discussion_id: discussion_id,
        collaboration_mode: collaboration_mode.to_string(),
        revision,
        created_at,
        updated_at,
        title: None,
    })
}

pub async fn load_goal_chat_v04(
    pool: &PgPool,
    acting: &ActingPrincipal<'_>,
    goal_chat_id: Uuid,
) -> Result<GoalChatV04View, GoalChatError> {
    let (status, scope) = authorized_goal_chat(pool, acting, goal_chat_id).await?;
    let row: Option<(Uuid, String, i64, DateTime<Utc>, DateTime<Utc>, Option<String>)> =
        sqlx::query_as(
            "SELECT gc.goal_discussion_id, gc.collaboration_mode, gc.revision, \
                gd.created_at, gc.updated_at, gc.title \
           FROM goal_chat.goal_chat gc \
           JOIN goal_chat.goal_discussion gd \
             ON gd.tenant_id = gc.tenant_id AND gd.goal_chat_id = gc.id \
            AND gd.id = gc.goal_discussion_id \
          WHERE gc.tenant_id = $1 AND gc.id = $2",
        )
    .bind(acting.tenant_id)
    .bind(goal_chat_id)
    .fetch_optional(pool)
    .await?;
    let (discussion_id, collaboration_mode, revision, created_at, updated_at, title) =
        row.ok_or(GoalChatError::NotFound("goal_chat_not_found"))?;
    Ok(GoalChatV04View {
        id: goal_chat_id,
        owner_scope: scope.as_ref(),
        status,
        goal_discussion_id: discussion_id,
        collaboration_mode,
        revision,
        created_at,
        updated_at,
        title,
    })
}

pub async fn list_goal_chats_v04(
    pool: &PgPool,
    acting: &ActingPrincipal<'_>,
    scope: OwnerScope,
) -> Result<Vec<GoalChatV04View>, GoalChatError> {
    ensure_scope_access(pool, acting, scope).await?;
    let (project_id, product_id) = match scope {
        OwnerScope::Project(id) => (Some(id), None),
        OwnerScope::Product(id) => (None, Some(id)),
    };
    let rows: Vec<(
        Uuid,
        String,
        Uuid,
        String,
        i64,
        DateTime<Utc>,
        DateTime<Utc>,
        Option<String>,
    )> = sqlx::query_as(
        "SELECT gc.id, gc.status, gc.goal_discussion_id, gc.collaboration_mode, gc.revision, gd.created_at, gc.updated_at, gc.title \
           FROM goal_chat.goal_chat gc \
           JOIN goal_chat.goal_discussion gd \
             ON gd.tenant_id = gc.tenant_id AND gd.goal_chat_id = gc.id \
            AND gd.id = gc.goal_discussion_id \
          WHERE gc.tenant_id = $1 \
            AND gc.owner_project_id IS NOT DISTINCT FROM $2 \
            AND gc.owner_product_id IS NOT DISTINCT FROM $3 \
          ORDER BY gc.updated_at DESC, gc.id DESC LIMIT 200",
    )
    .bind(acting.tenant_id)
    .bind(project_id)
    .bind(product_id)
    .fetch_all(pool)
    .await?;
    Ok(rows
        .into_iter()
        .map(
            |(id, status, did, collaboration_mode, revision, created_at, updated_at, title)| {
                GoalChatV04View {
                    id,
                    owner_scope: scope.as_ref(),
                    status,
                    goal_discussion_id: did,
                    collaboration_mode,
                    revision,
                    created_at,
                    updated_at,
                    title,
                }
            },
        )
        .collect())
}

/// 存储服务端生成的标题（方案 A，幂等）：仅在 title 仍为 NULL 时写入，
/// 不覆盖用户显式改名；空标题静默跳过。超长截断到 200 字符（与 CHECK 一致）。
pub async fn store_generated_title(
    pool: &PgPool,
    tenant_id: Uuid,
    goal_chat_id: Uuid,
    title: &str,
) -> Result<(), GoalChatError> {
    let trimmed = title.split_whitespace().collect::<Vec<_>>().join(" ");
    if trimmed.is_empty() {
        return Ok(());
    }
    let title: String = trimmed.chars().take(200).collect();
    sqlx::query(
        "UPDATE goal_chat.goal_chat \
            SET title = $3, updated_at = now() \
          WHERE tenant_id = $1 AND id = $2 AND title IS NULL",
    )
    .bind(tenant_id)
    .bind(goal_chat_id)
    .bind(title)
    .execute(pool)
    .await?;
    Ok(())
}

/// 用户改名：PATCH /v1/pm/goal-chats/{id}/title 的应用服务。
/// 校验 trim 非空、≤200 字符（与 0093 的 CHECK 约束一致）；改名不改变
/// LLM 生成语义（已有 title 被显式覆盖，不再自动重新生成）。
pub async fn update_goal_chat_title(
    pool: &PgPool,
    acting: &ActingPrincipal<'_>,
    goal_chat_id: Uuid,
    title: &str,
) -> Result<GoalChatV04View, GoalChatError> {
    let trimmed = title.trim();
    if trimmed.is_empty() {
        return Err(GoalChatError::Validation("invalid_goal_chat_title"));
    }
    if trimmed.chars().count() > 200 {
        return Err(GoalChatError::Validation("invalid_goal_chat_title"));
    }
    let (status, _) = authorized_goal_chat(pool, acting, goal_chat_id).await?;
    if status != "active" {
        return Err(GoalChatError::Conflict("goal_chat_not_active"));
    }
    let updated = sqlx::query(
        "UPDATE goal_chat.goal_chat \
            SET title = $3, updated_at = now() \
          WHERE tenant_id = $1 AND id = $2 AND status = 'active'",
    )
    .bind(acting.tenant_id)
    .bind(goal_chat_id)
    .bind(trimmed)
    .execute(pool)
    .await?;
    if updated.rows_affected() == 0 {
        return Err(GoalChatError::Conflict("goal_chat_not_active"));
    }
    load_goal_chat_v04(pool, acting, goal_chat_id).await
}

pub async fn list_subjects_v04(
    pool: &PgPool,
    acting: &ActingPrincipal<'_>,
    goal_chat_id: Uuid,
) -> Result<Vec<SubjectView>, GoalChatError> {
    authorized_goal_chat(pool, acting, goal_chat_id).await?;
    let rows: Vec<SubjectRow> = sqlx::query_as(
        "SELECT id, derived_from_subject_id, title, description, status, abolished_at, \
                official_name_confirmed_by, official_name_confirmed_at, \
                current_direction_child_subject_id, final_conclusion_child_subject_id, \
                subject_discussion_id, created_at, updated_at \
           FROM goal_chat.subject \
          WHERE tenant_id = $1 AND goal_chat_id = $2 \
          ORDER BY created_at, id",
    )
    .bind(acting.tenant_id)
    .bind(goal_chat_id)
    .fetch_all(pool)
    .await?;
    Ok(rows.into_iter().map(Into::into).collect())
}

/// Return the GoalChat's one GoalDiscussion and all SubjectDiscussion summaries.
/// Archived histories remain readable; writability is decided by write operations.
pub async fn list_discussions(
    pool: &PgPool,
    acting: &ActingPrincipal<'_>,
    goal_chat_id: Uuid,
) -> Result<DiscussionsView, GoalChatError> {
    authorized_goal_chat(pool, acting, goal_chat_id).await?;

    let goal_discussion: GoalDiscussionView = sqlx::query_as(
        "SELECT d.id, d.created_at \
           FROM goal_chat.goal_discussion d \
          WHERE d.tenant_id = $1 AND d.goal_chat_id = $2",
    )
    .bind(acting.tenant_id)
    .bind(goal_chat_id)
    .fetch_optional(pool)
    .await?
    .ok_or(GoalChatError::NotFound("discussion_not_found"))?;

    let subject_discussions: Vec<SubjectDiscussionView> = sqlx::query_as(
        "SELECT sd.id, sd.subject_id, s.title AS subject_title, sd.status, \
                s.status AS abolished_subject_status, sd.archived_at \
           FROM goal_chat.subject_discussion sd \
           JOIN goal_chat.subject s \
             ON s.tenant_id = sd.tenant_id AND s.goal_chat_id = sd.goal_chat_id \
            AND s.id = sd.subject_id \
          WHERE sd.tenant_id = $1 AND sd.goal_chat_id = $2 \
          ORDER BY sd.created_at, sd.id",
    )
    .bind(acting.tenant_id)
    .bind(goal_chat_id)
    .fetch_all(pool)
    .await?;

    Ok(DiscussionsView {
        goal_discussion,
        subject_discussions,
    })
}

/// Create a Subject and its one-to-one SubjectDiscussion atomically.
/// A derived Subject starts with an empty discussion; no parent history is copied
/// and no context reference is created implicitly.
pub async fn create_subject(
    pool: &PgPool,
    acting: &ActingPrincipal<'_>,
    goal_chat_id: Uuid,
    req: CreateSubjectRequest,
) -> Result<(SubjectView, bool), GoalChatError> {
    if req
        .title
        .as_ref()
        .is_some_and(|title| title.trim().is_empty())
    {
        return Err(GoalChatError::Validation("invalid_subject"));
    }

    let (status, _) = authorized_goal_chat(pool, acting, goal_chat_id).await?;
    if status != "active" {
        return Err(GoalChatError::Conflict("goal_chat_not_active"));
    }

    let mut tx = pool.begin().await?;
    let locked: Option<String> = sqlx::query_scalar(
        "SELECT status FROM goal_chat.goal_chat \
          WHERE tenant_id = $1 AND id = $2 FOR UPDATE",
    )
    .bind(acting.tenant_id)
    .bind(goal_chat_id)
    .fetch_optional(&mut *tx)
    .await?;
    if locked.as_deref() != Some("active") {
        return Err(GoalChatError::Conflict("goal_chat_not_active"));
    }

    if let Some(request_id) = req.client_request_id {
        let existing: Option<SubjectRow> = sqlx::query_as(
            "SELECT id, derived_from_subject_id, title, description, status, abolished_at, \
                    official_name_confirmed_by, official_name_confirmed_at, \
                    current_direction_child_subject_id, final_conclusion_child_subject_id, \
                    subject_discussion_id, created_at, updated_at \
               FROM goal_chat.subject \
              WHERE tenant_id = $1 AND goal_chat_id = $2 AND client_request_id = $3",
        )
        .bind(acting.tenant_id)
        .bind(goal_chat_id)
        .bind(request_id)
        .fetch_optional(&mut *tx)
        .await?;
        if let Some(row) = existing {
            // 重放必须绑定请求内容（F-02）：作用域（tenant/goal_chat）由本查询
            // 的 WHERE 限定；语义字段逐一比对——任何字段不同都是新请求复用旧
            // 键，显式幂等冲突，绝不静默返回他人请求的 Subject。title 与落库
            // 归一化一致按 trim 比对。
            let replay_title = req.title.as_ref().map(|value| value.trim().to_string());
            if row.derived_from_subject_id != req.derived_from_subject_id
                || row.title != replay_title
                || row.description != req.description
            {
                return Err(GoalChatError::Conflict("idempotency_conflict"));
            }
            tx.commit().await?;
            return Ok((row.into(), true));
        }
    }

    if let Some(parent_id) = req.derived_from_subject_id {
        let parent_status: Option<String> = sqlx::query_scalar(
            "SELECT status FROM goal_chat.subject \
              WHERE tenant_id = $1 AND goal_chat_id = $2 AND id = $3 FOR UPDATE",
        )
        .bind(acting.tenant_id)
        .bind(goal_chat_id)
        .bind(parent_id)
        .fetch_optional(&mut *tx)
        .await?;
        match parent_status.as_deref() {
            None => return Err(GoalChatError::NotFound("derived_subject_not_found")),
            Some("active") => {}
            Some(_) => return Err(GoalChatError::Conflict("subject_not_active")),
        }
    }

    let subject_id = Uuid::new_v4();
    let discussion_id = Uuid::new_v4();
    let title = req.title.map(|value| value.trim().to_string());
    let confirmed_by = title.as_ref().map(|_| acting.principal_id);
    let row: SubjectRow = sqlx::query_as(
        "INSERT INTO goal_chat.subject \
             (id, tenant_id, goal_chat_id, derived_from_subject_id, title, description, status, \
              subject_discussion_id, official_name_confirmed_by, official_name_confirmed_at, \
              client_request_id) \
          VALUES ($1, $2, $3, $4, $5, $6, 'active', $7, $8, \
                  CASE WHEN $8 IS NULL THEN NULL ELSE now() END, $9) \
          RETURNING id, derived_from_subject_id, title, description, status, abolished_at, \
                    official_name_confirmed_by, official_name_confirmed_at, \
                    current_direction_child_subject_id, final_conclusion_child_subject_id, \
                    subject_discussion_id, created_at, updated_at",
    )
    .bind(subject_id)
    .bind(acting.tenant_id)
    .bind(goal_chat_id)
    .bind(req.derived_from_subject_id)
    .bind(title)
    .bind(req.description)
    .bind(discussion_id)
    .bind(confirmed_by)
    .bind(req.client_request_id)
    .fetch_one(&mut *tx)
    .await?;

    sqlx::query(
        "INSERT INTO goal_chat.subject_discussion (id, tenant_id, goal_chat_id, subject_id) \
         VALUES ($1, $2, $3, $4)",
    )
    .bind(discussion_id)
    .bind(acting.tenant_id)
    .bind(goal_chat_id)
    .bind(subject_id)
    .execute(&mut *tx)
    .await?;

    tx.commit().await?;
    Ok((row.into(), false))
}

fn default_metadata() -> serde_json::Value {
    serde_json::json!({})
}

fn default_attachments() -> serde_json::Value {
    serde_json::json!([])
}

#[derive(Debug, Deserialize)]
pub struct AppendDiscussionMessageRequest {
    pub client_submission_id: Uuid,
    pub content: String,
    #[serde(default = "default_metadata")]
    pub metadata: serde_json::Value,
    #[serde(default = "default_attachments")]
    pub attachments: serde_json::Value,
}

#[derive(Debug, Clone, Serialize)]
pub struct DiscussionMessageView {
    pub id: Uuid,
    pub sequence: i64,
    pub subject_id: Option<Uuid>,
    pub speaker: String,
    pub message_kind: String,
    pub content: String,
    pub metadata: serde_json::Value,
    pub attachments: serde_json::Value,
    pub actor_principal_id: Option<Uuid>,
    pub created_at: DateTime<Utc>,
    pub execution_id: Option<Uuid>,
}

#[derive(Debug, Clone, Serialize)]
pub struct AppendDiscussionOutcome {
    pub message: DiscussionMessageView,
    pub execution: Option<super::ExecutionView>,
    pub replay: bool,
    /// 本条消息是否为该 Goal 讨论的首条用户消息（仅 goal 讨论可能为 true）。
    /// 供 HTTP 层触发 LLM 标题生成（方案 A：消息事务提交后同步生成）。
    pub first_user_message: bool,
}

#[derive(Debug, sqlx::FromRow)]
struct DiscussionMessageRow {
    id: Uuid,
    sequence: i64,
    subject_id: Option<Uuid>,
    speaker: String,
    message_kind: String,
    content: String,
    metadata: serde_json::Value,
    attachments: serde_json::Value,
    actor_principal_id: Option<Uuid>,
    created_at: DateTime<Utc>,
    request_payload_fingerprint: Vec<u8>,
    execution_id: Option<Uuid>,
    execution_status: Option<String>,
    execution_attempt_count: Option<i32>,
    execution_created_at: Option<DateTime<Utc>>,
    execution_updated_at: Option<DateTime<Utc>>,
}

impl DiscussionMessageRow {
    fn message_view(&self) -> DiscussionMessageView {
        DiscussionMessageView {
            id: self.id,
            sequence: self.sequence,
            subject_id: self.subject_id,
            speaker: self.speaker.clone(),
            message_kind: self.message_kind.clone(),
            content: self.content.clone(),
            metadata: self.metadata.clone(),
            attachments: self.attachments.clone(),
            actor_principal_id: self.actor_principal_id,
            created_at: self.created_at,
            execution_id: self.execution_id,
        }
    }

    fn execution_view(&self) -> Option<super::ExecutionView> {
        Some(super::ExecutionView {
            id: self.execution_id?,
            status: self.execution_status.clone()?,
            attempt_count: self.execution_attempt_count?,
            created_at: self.execution_created_at?,
            updated_at: self.execution_updated_at?,
        })
    }
}

/// Append a user message to the exact Discussion identified by the route.
/// Message, timeline entry and PostgreSQL-backed Execution are committed together.
pub async fn append_discussion_message(
    pool: &PgPool,
    acting: &ActingPrincipal<'_>,
    goal_chat_id: Uuid,
    discussion_id: Uuid,
    req: AppendDiscussionMessageRequest,
) -> Result<AppendDiscussionOutcome, GoalChatError> {
    if req.content.trim().is_empty() || req.content.len() > 100_000 {
        return Err(GoalChatError::Validation("invalid_message"));
    }
    if !req.metadata.is_object() || !req.attachments.is_array() {
        return Err(GoalChatError::Validation("invalid_message"));
    }
    authorized_goal_chat(pool, acting, goal_chat_id).await?;

    let mut tx = pool.begin().await?;
    let goal_status: Option<String> = sqlx::query_scalar(
        "SELECT status FROM goal_chat.goal_chat \
          WHERE tenant_id = $1 AND id = $2 FOR UPDATE",
    )
    .bind(acting.tenant_id)
    .bind(goal_chat_id)
    .fetch_optional(&mut *tx)
    .await?;
    if goal_status.as_deref() != Some("active") {
        return Err(GoalChatError::Conflict("goal_chat_not_active"));
    }

    let goal_discussion: Option<Uuid> = sqlx::query_scalar(
        "SELECT id FROM goal_chat.goal_discussion \
          WHERE tenant_id = $1 AND goal_chat_id = $2 AND id = $3 FOR UPDATE",
    )
    .bind(acting.tenant_id)
    .bind(goal_chat_id)
    .bind(discussion_id)
    .fetch_optional(&mut *tx)
    .await?;

    let (discussion_kind, subject_id, goal_discussion_id, subject_discussion_id) =
        if goal_discussion.is_some() {
            ("goal", None, Some(discussion_id), None)
        } else {
            let subject_row: Option<(Uuid, String)> = sqlx::query_as(
                "SELECT s.id, s.status \
                   FROM goal_chat.subject_discussion sd \
                   JOIN goal_chat.subject s \
                     ON s.tenant_id = sd.tenant_id AND s.goal_chat_id = sd.goal_chat_id \
                    AND s.id = sd.subject_id \
                  WHERE sd.tenant_id = $1 AND sd.goal_chat_id = $2 AND sd.id = $3 \
                  FOR UPDATE OF s",
            )
            .bind(acting.tenant_id)
            .bind(goal_chat_id)
            .bind(discussion_id)
            .fetch_optional(&mut *tx)
            .await?;

            let (subject_id, subject_status) =
                subject_row.ok_or(GoalChatError::NotFound("discussion_not_found"))?;

            let sd_status: Option<String> = sqlx::query_scalar(
                "SELECT status FROM goal_chat.subject_discussion \
                  WHERE tenant_id = $1 AND goal_chat_id = $2 AND id = $3 FOR UPDATE",
            )
            .bind(acting.tenant_id)
            .bind(goal_chat_id)
            .bind(discussion_id)
            .fetch_optional(&mut *tx)
            .await?;

            if subject_status != "active" || sd_status.as_deref() != Some("active") {
                return Err(GoalChatError::Conflict("discussion_archived"));
            }
            ("subject", Some(subject_id), None, Some(discussion_id))
        };

    let fingerprint =
        super::discussion_submit_fingerprint(&super::DiscussionSubmitFingerprintInput {
            tenant_id: acting.tenant_id,
            goal_chat_id,
            discussion_kind,
            discussion_id,
            actor_principal_id: acting.principal_id,
            content: &req.content,
            metadata: &req.metadata,
            attachments: &req.attachments,
        })
        .map_err(|_| GoalChatError::Validation("invalid_message"))?;

    // execution_id 的唯一派生来源是 goal_chat.message.execution_id 持久化列
    // （与 Timeline 一致）；LEFT JOIN execution 仅用于派生 ExecutionView 详情。
    let existing: Option<DiscussionMessageRow> = sqlx::query_as(
        "SELECT m.id, m.sequence, s.id AS subject_id, m.speaker, m.message_kind, m.content, m.metadata, \
                m.attachments, m.actor_principal_id, m.created_at, \
                m.request_payload_fingerprint, m.execution_id, \
                e.status AS execution_status, e.attempt_count AS execution_attempt_count, \
                e.created_at AS execution_created_at, e.updated_at AS execution_updated_at \
           FROM goal_chat.message m \
           LEFT JOIN goal_chat.subject_discussion sd \
             ON sd.tenant_id = m.tenant_id AND sd.goal_chat_id = m.goal_chat_id \
            AND sd.id = m.subject_discussion_id \
           LEFT JOIN goal_chat.subject s \
             ON s.tenant_id = sd.tenant_id AND s.goal_chat_id = sd.goal_chat_id \
            AND s.id = sd.subject_id \
           LEFT JOIN goal_chat.execution e \
             ON e.tenant_id = m.tenant_id AND e.goal_chat_id = m.goal_chat_id \
            AND e.source_message_id = m.id \
          WHERE m.tenant_id = $1 AND m.goal_chat_id = $2 \
            AND m.timeline_discussion_kind = $3 AND m.timeline_discussion_id = $4 \
            AND m.client_submission_id = $5 AND m.message_kind = 'user'",
    )
    .bind(acting.tenant_id)
    .bind(goal_chat_id)
    .bind(discussion_kind)
    .bind(discussion_id)
    .bind(req.client_submission_id)
    .fetch_optional(&mut *tx)
    .await?;

    if let Some(row) = existing {
        let replay = row.actor_principal_id == Some(acting.principal_id)
            && row.speaker == "user"
            && row.request_payload_fingerprint.as_slice() == fingerprint.as_slice();
        if !replay {
            return Err(GoalChatError::Conflict("idempotency_conflict"));
        }
        let execution = row
            .execution_view()
            .ok_or(GoalChatError::Conflict("goal_chat_integrity_violation"))?;
        let message = row.message_view();
        tx.commit().await?;
        return Ok(AppendDiscussionOutcome {
            message,
            execution: Some(execution),
            replay: true,
            first_user_message: false,
        });
    }

    let in_flight: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM goal_chat.execution \
          WHERE tenant_id = $1 AND goal_chat_id = $2 \
            AND source_discussion_kind = $3 AND source_discussion_id = $4 \
            AND status IN ('queued', 'running'))",
    )
    .bind(acting.tenant_id)
    .bind(goal_chat_id)
    .bind(discussion_kind)
    .bind(discussion_id)
    .fetch_one(&mut *tx)
    .await?;
    if in_flight {
        return Err(GoalChatError::Conflict("discussion_execution_conflict"));
    }

    // 首条用户消息标记（仅 goal 讨论）：供 HTTP 层在事务提交后触发 LLM
    // 标题生成（方案 A）。标记与消息写入同事务判定，判定不含本条消息。
    let first_user_message = if discussion_kind == "goal" {
        !sqlx::query_scalar::<_, bool>(
            "SELECT EXISTS (SELECT 1 FROM goal_chat.message \
              WHERE tenant_id = $1 AND goal_chat_id = $2 \
                AND timeline_discussion_kind = 'goal' \
                AND timeline_discussion_id = $3 AND message_kind = 'user')",
        )
        .bind(acting.tenant_id)
        .bind(goal_chat_id)
        .bind(discussion_id)
        .fetch_one(&mut *tx)
        .await?
    } else {
        false
    };

    let message_id = Uuid::new_v4();
    let execution_id = Uuid::new_v4();
    let timeline_entry_id = Uuid::new_v4();
    let sequence: i64 = sqlx::query_scalar(
        "SELECT goal_chat.append_discussion_timeline_entry( \
            $1, $2, $3, $4, $5, 'message', $6, NULL)",
    )
    .bind(timeline_entry_id)
    .bind(acting.tenant_id)
    .bind(goal_chat_id)
    .bind(discussion_kind)
    .bind(discussion_id)
    .bind(message_id)
    .fetch_one(&mut *tx)
    .await?;

    let created_at: DateTime<Utc> = sqlx::query_scalar(
        "INSERT INTO goal_chat.message \
             (id, tenant_id, goal_chat_id, goal_discussion_id, subject_discussion_id, \
              timeline_discussion_kind, timeline_discussion_id, timeline_entry_id, sequence, \
              speaker, message_kind, content, metadata, attachments, actor_principal_id, \
              client_submission_id, request_payload_fingerprint, execution_id) \
          VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, 'user', 'user', $10, $11, $12, $13, $14, $15, $16) \
          RETURNING created_at",
    )
    .bind(message_id)
    .bind(acting.tenant_id)
    .bind(goal_chat_id)
    .bind(goal_discussion_id)
    .bind(subject_discussion_id)
    .bind(discussion_kind)
    .bind(discussion_id)
    .bind(timeline_entry_id)
    .bind(sequence)
    .bind(&req.content)
    .bind(&req.metadata)
    .bind(&req.attachments)
    .bind(acting.principal_id)
    .bind(req.client_submission_id)
    .bind(&fingerprint[..])
    .bind(execution_id)
    .fetch_one(&mut *tx)
    .await?;

    let (execution_created_at, execution_updated_at): (DateTime<Utc>, DateTime<Utc>) =
        sqlx::query_as(
            "INSERT INTO goal_chat.execution \
                 (id, tenant_id, goal_chat_id, source_message_id, source_message_kind, \
                  source_discussion_kind, source_discussion_id, source_goal_discussion_id, \
                  source_subject_discussion_id, context_sequence, status) \
              VALUES ($1, $2, $3, $4, 'user', $5, $6, $7, $8, $9, 'queued') \
              RETURNING created_at, updated_at",
        )
        .bind(execution_id)
        .bind(acting.tenant_id)
        .bind(goal_chat_id)
        .bind(message_id)
        .bind(discussion_kind)
        .bind(discussion_id)
        .bind(goal_discussion_id)
        .bind(subject_discussion_id)
        .bind(sequence)
        .fetch_one(&mut *tx)
        .await?;

    tx.commit().await?;

    Ok(AppendDiscussionOutcome {
        message: DiscussionMessageView {
            id: message_id,
            sequence,
            subject_id,
            speaker: "user".to_string(),
            message_kind: "user".to_string(),
            content: req.content,
            metadata: req.metadata,
            attachments: req.attachments,
            actor_principal_id: Some(acting.principal_id),
            created_at,
            execution_id: Some(execution_id),
        },
        execution: Some(super::ExecutionView {
            id: execution_id,
            status: "queued".to_string(),
            attempt_count: 0,
            created_at: execution_created_at,
            updated_at: execution_updated_at,
        }),
        replay: false,
        first_user_message,
    })
}

#[derive(Debug, Clone, Serialize)]
pub struct DiscussionTimelinePage {
    pub entries: Vec<serde_json::Value>,
    pub next_cursor: Option<String>,
    pub has_more: bool,
}

#[derive(Debug, Deserialize, Serialize)]
struct DiscussionTimelineCursor {
    v: u8,
    g: String,
    d: String,
    s: i64,
    k: String,
}

/// Read one Discussion's unified Message + ContextReference timeline.
/// Cursor is opaque to consumers and bound to GoalChat, Discussion and filter.
pub async fn list_timeline(
    pool: &PgPool,
    acting: &ActingPrincipal<'_>,
    goal_chat_id: Uuid,
    discussion_id: Uuid,
    limit: Option<i64>,
    cursor: Option<&str>,
    requested_kind: Option<&str>,
) -> Result<DiscussionTimelinePage, GoalChatError> {
    use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};

    authorized_goal_chat(pool, acting, goal_chat_id).await?;
    let limit = limit.unwrap_or(50);
    if !(1..=100).contains(&limit) {
        return Err(GoalChatError::Validation("invalid_limit"));
    }

    let mut after_sequence = 0_i64;
    if requested_kind.is_some_and(|kind| !matches!(kind, "message" | "context_reference")) {
        return Err(GoalChatError::Validation("invalid_cursor"));
    }
    let mut effective_kind = requested_kind.unwrap_or("all").to_string();

    if let Some(encoded) = cursor {
        let decoded = URL_SAFE_NO_PAD
            .decode(encoded)
            .map_err(|_| GoalChatError::Validation("invalid_cursor"))?;
        let parsed: DiscussionTimelineCursor = serde_json::from_slice(&decoded)
            .map_err(|_| GoalChatError::Validation("invalid_cursor"))?;
        let parsed_goal =
            Uuid::parse_str(&parsed.g).map_err(|_| GoalChatError::Validation("invalid_cursor"))?;
        let parsed_discussion =
            Uuid::parse_str(&parsed.d).map_err(|_| GoalChatError::Validation("invalid_cursor"))?;
        if parsed.v != 1
            || parsed_goal != goal_chat_id
            || parsed_discussion != discussion_id
            || parsed.s < 1
            || !matches!(parsed.k.as_str(), "all" | "message" | "context_reference")
            || (requested_kind.is_some() && parsed.k != effective_kind)
        {
            return Err(GoalChatError::Validation("invalid_cursor"));
        }
        after_sequence = parsed.s;
        effective_kind = parsed.k;
    }

    let discussion_kind: Option<String> = sqlx::query_scalar(
        "SELECT 'goal'::text WHERE EXISTS ( \
             SELECT 1 FROM goal_chat.goal_discussion \
              WHERE tenant_id = $1 AND goal_chat_id = $2 AND id = $3) \
         UNION ALL \
         SELECT 'subject'::text WHERE EXISTS ( \
             SELECT 1 FROM goal_chat.subject_discussion \
              WHERE tenant_id = $1 AND goal_chat_id = $2 AND id = $3) \
         LIMIT 1",
    )
    .bind(acting.tenant_id)
    .bind(goal_chat_id)
    .bind(discussion_id)
    .fetch_optional(pool)
    .await?;
    let discussion_kind = discussion_kind.ok_or(GoalChatError::NotFound("discussion_not_found"))?;

    let filter_kind = if effective_kind == "all" {
        None
    } else {
        Some(effective_kind.as_str())
    };
    let rows: Vec<(Uuid, String, i64)> = sqlx::query_as(
        "SELECT id, entry_kind, sequence \
           FROM goal_chat.discussion_timeline_entry \
          WHERE tenant_id = $1 AND goal_chat_id = $2 \
            AND discussion_kind = $3 AND discussion_id = $4 AND sequence > $5 \
            AND ($6::text IS NULL OR entry_kind = $6) \
          ORDER BY sequence ASC LIMIT $7",
    )
    .bind(acting.tenant_id)
    .bind(goal_chat_id)
    .bind(&discussion_kind)
    .bind(discussion_id)
    .bind(after_sequence)
    .bind(filter_kind)
    .bind(limit + 1)
    .fetch_all(pool)
    .await?;

    let has_more = rows.len() as i64 > limit;
    let visible = rows.into_iter().take(limit as usize);
    let mut entries = Vec::new();

    for (entry_id, entry_kind, sequence) in visible {
        let payload: serde_json::Value = if entry_kind == "message" {
            sqlx::query_scalar(
                "SELECT jsonb_build_object( \
                    'id', m.id, 'sequence', m.sequence, 'subject_id', s.id, \
                    'speaker', CASE WHEN m.speaker = 'assistant' THEN 'team' ELSE m.speaker END, \
                    'message_kind', m.message_kind, 'content', m.content, \
                    'metadata', m.metadata, 'attachments', m.attachments, \
                    'actor_principal_id', m.actor_principal_id, 'created_at', m.created_at, \
                    'execution_id', m.execution_id) \
                   FROM goal_chat.message m \
                   LEFT JOIN goal_chat.subject_discussion sd \
                     ON sd.tenant_id = m.tenant_id AND sd.goal_chat_id = m.goal_chat_id \
                    AND sd.id = m.subject_discussion_id \
                   LEFT JOIN goal_chat.subject s \
                     ON s.tenant_id = sd.tenant_id AND s.goal_chat_id = sd.goal_chat_id \
                    AND s.id = sd.subject_id \
                  WHERE m.timeline_entry_id = $1",
            )
            .bind(entry_id)
            .fetch_one(pool)
            .await?
        } else {
            sqlx::query_scalar(
                "SELECT jsonb_build_object( \
                    'id', cr.id, 'sequence', cr.sequence, \
                    'created_by', cr.created_by, 'created_at', cr.created_at, \
                    'source_discussion', jsonb_build_object( \
                        'id', m.timeline_discussion_id, 'kind', m.timeline_discussion_kind, \
                        'subject_title', s.title, \
                        'status', CASE \
                            WHEN m.timeline_discussion_kind = 'subject' AND s.status = 'abolished' THEN 'abolished' \
                            WHEN m.timeline_discussion_kind = 'subject' AND sd.status = 'archived' THEN 'archived' \
                            WHEN m.timeline_discussion_kind = 'subject' THEN 'active' \
                            WHEN m.timeline_discussion_kind = 'goal' AND gc.status = 'active' THEN 'active' ELSE 'archived' END), \
                    'source_message', jsonb_build_object( \
                        'id', m.id, 'sequence', m.sequence, 'subject_id', s.id, \
                        'speaker', CASE WHEN m.speaker = 'assistant' THEN 'team' ELSE m.speaker END, \
                        'message_kind', m.message_kind, 'content', m.content, \
                        'metadata', m.metadata, 'attachments', m.attachments, \
                        'actor_principal_id', m.actor_principal_id, 'created_at', m.created_at, \
                        'execution_id', m.execution_id)) \
                   FROM goal_chat.context_reference cr \
                   JOIN goal_chat.message m \
                     ON m.tenant_id = cr.tenant_id AND m.goal_chat_id = cr.goal_chat_id \
                    AND m.id = cr.source_message_id \
                   JOIN goal_chat.goal_chat gc \
                     ON gc.tenant_id = m.tenant_id AND gc.id = m.goal_chat_id \
                   LEFT JOIN goal_chat.subject_discussion sd \
                     ON sd.tenant_id = m.tenant_id AND sd.goal_chat_id = m.goal_chat_id \
                    AND sd.id = m.subject_discussion_id \
                   LEFT JOIN goal_chat.subject s \
                     ON s.tenant_id = sd.tenant_id AND s.goal_chat_id = sd.goal_chat_id \
                    AND s.id = sd.subject_id \
                  WHERE cr.timeline_entry_id = $1",
            )
            .bind(entry_id)
            .fetch_one(pool)
            .await?
        };

        let mut item = serde_json::json!({
            "entry_kind": entry_kind,
            "sequence": sequence
        });
        if entry_kind == "message" {
            item["message"] = payload;
        } else {
            item["reference"] = payload;
        }
        entries.push(item);
    }

    let next_cursor = if has_more {
        entries
            .last()
            .and_then(|entry| entry.get("sequence"))
            .and_then(|s| s.as_i64())
            .map(|sequence| {
                let cursor = DiscussionTimelineCursor {
                    v: 1,
                    g: goal_chat_id.to_string(),
                    d: discussion_id.to_string(),
                    s: sequence,
                    k: effective_kind,
                };
                URL_SAFE_NO_PAD.encode(serde_json::to_vec(&cursor).expect("cursor serialization"))
            })
    } else {
        None
    };

    Ok(DiscussionTimelinePage {
        entries,
        next_cursor,
        has_more,
    })
}

#[derive(Debug, Deserialize)]
pub struct CreateContextReferenceRequest {
    pub source_message_id: Uuid,
}

fn is_false(value: &bool) -> bool {
    !*value
}

#[derive(Debug, Clone, Serialize, sqlx::FromRow)]
pub struct ContextReferenceCreated {
    pub id: Uuid,
    pub sequence: i64,
    #[serde(skip_serializing)]
    pub source_message_id: Uuid,
    pub created_by: Uuid,
    pub created_at: DateTime<Utc>,
    #[serde(skip_serializing_if = "is_false")]
    pub existing: bool,
    pub source_discussion: serde_json::Value,
    pub source_message: serde_json::Value,
}

/// Add a persistent reference to a message in another Discussion in the same GoalChat.
/// The source Message remains owned by its original Discussion and is never copied.
pub async fn create_context_reference(
    pool: &PgPool,
    acting: &ActingPrincipal<'_>,
    goal_chat_id: Uuid,
    target_discussion_id: Uuid,
    req: CreateContextReferenceRequest,
) -> Result<ContextReferenceCreated, GoalChatError> {
    authorized_goal_chat(pool, acting, goal_chat_id).await?;

    let mut tx = pool.begin().await?;
    let goal_status: Option<String> = sqlx::query_scalar(
        "SELECT status FROM goal_chat.goal_chat \
          WHERE tenant_id = $1 AND id = $2 FOR UPDATE",
    )
    .bind(acting.tenant_id)
    .bind(goal_chat_id)
    .fetch_optional(&mut *tx)
    .await?;
    if goal_status.as_deref() != Some("active") {
        return Err(GoalChatError::Conflict("goal_chat_not_active"));
    }

    let (target_kind, target_goal_id, target_subject_id) = if sqlx::query_scalar::<_, bool>(
        "SELECT EXISTS (SELECT 1 FROM goal_chat.goal_discussion \
              WHERE tenant_id = $1 AND goal_chat_id = $2 AND id = $3 FOR UPDATE)",
    )
    .bind(acting.tenant_id)
    .bind(goal_chat_id)
    .bind(target_discussion_id)
    .fetch_one(&mut *tx)
    .await?
    {
        ("goal", Some(target_discussion_id), None)
    } else {
        let target: Option<(Uuid, String)> = sqlx::query_as(
            "SELECT s.id, s.status \
                   FROM goal_chat.subject_discussion sd \
                   JOIN goal_chat.subject s \
                     ON s.tenant_id = sd.tenant_id AND s.goal_chat_id = sd.goal_chat_id \
                    AND s.id = sd.subject_id \
                  WHERE sd.tenant_id = $1 AND sd.goal_chat_id = $2 AND sd.id = $3 \
                  FOR UPDATE OF s",
        )
        .bind(acting.tenant_id)
        .bind(goal_chat_id)
        .bind(target_discussion_id)
        .fetch_optional(&mut *tx)
        .await?;
        let (_subject_id, subject_status) =
            target.ok_or(GoalChatError::NotFound("discussion_not_found"))?;
        let sd_status: Option<String> = sqlx::query_scalar(
            "SELECT status FROM goal_chat.subject_discussion \
                  WHERE tenant_id = $1 AND goal_chat_id = $2 AND id = $3 FOR UPDATE",
        )
        .bind(acting.tenant_id)
        .bind(goal_chat_id)
        .bind(target_discussion_id)
        .fetch_optional(&mut *tx)
        .await?;
        if subject_status != "active" || sd_status.as_deref() != Some("active") {
            return Err(GoalChatError::Conflict("discussion_archived"));
        }
        ("subject", None, Some(target_discussion_id))
    };

    let source: Option<(String, Uuid)> = sqlx::query_as(
        "SELECT timeline_discussion_kind, timeline_discussion_id \
           FROM goal_chat.message \
          WHERE tenant_id = $1 AND goal_chat_id = $2 AND id = $3",
    )
    .bind(acting.tenant_id)
    .bind(goal_chat_id)
    .bind(req.source_message_id)
    .fetch_optional(&mut *tx)
    .await?;
    let (source_kind, source_discussion_id) =
        source.ok_or(GoalChatError::NotFound("message_not_found"))?;

    if source_kind == target_kind && source_discussion_id == target_discussion_id {
        return Err(GoalChatError::Validation("invalid_context_reference"));
    }

    let existing: Option<ContextReferenceCreated> = sqlx::query_as(
        "SELECT cr.id, cr.sequence, cr.source_message_id, cr.created_by, cr.created_at, \
                true AS existing, \
                jsonb_build_object( \
                    'id', m.timeline_discussion_id, 'kind', m.timeline_discussion_kind, \
                    'subject_title', s.title, \
                    'status', CASE \
                        WHEN m.timeline_discussion_kind = 'subject' AND s.status = 'abolished' THEN 'abolished' \
                        WHEN m.timeline_discussion_kind = 'subject' AND sd.status = 'archived' THEN 'archived' \
                        WHEN m.timeline_discussion_kind = 'subject' THEN 'active' \
                        WHEN m.timeline_discussion_kind = 'goal' AND gc.status = 'active' THEN 'active' ELSE 'archived' END) AS source_discussion, \
                jsonb_build_object( \
                    'id', m.id, 'sequence', m.sequence, 'subject_id', s.id, \
                    'speaker', CASE WHEN m.speaker = 'assistant' THEN 'team' ELSE m.speaker END, \
                    'message_kind', m.message_kind, 'content', m.content, \
                    'metadata', m.metadata, 'attachments', m.attachments, \
                    'actor_principal_id', m.actor_principal_id, 'created_at', m.created_at, \
                    'execution_id', m.execution_id) AS source_message \
           FROM goal_chat.context_reference cr \
           JOIN goal_chat.message m ON m.tenant_id = cr.tenant_id \
            AND m.goal_chat_id = cr.goal_chat_id AND m.id = cr.source_message_id \
           JOIN goal_chat.goal_chat gc ON gc.tenant_id = m.tenant_id AND gc.id = m.goal_chat_id \
           LEFT JOIN goal_chat.subject_discussion sd ON sd.tenant_id = m.tenant_id \
            AND sd.goal_chat_id = m.goal_chat_id AND sd.id = m.subject_discussion_id \
           LEFT JOIN goal_chat.subject s ON s.tenant_id = sd.tenant_id \
            AND s.goal_chat_id = sd.goal_chat_id AND s.id = sd.subject_id \
          WHERE cr.tenant_id = $1 AND cr.goal_chat_id = $2 \
            AND cr.target_discussion_kind = $3 AND cr.target_discussion_id = $4 \
            AND cr.source_message_id = $5",
    )
    .bind(acting.tenant_id)
    .bind(goal_chat_id)
    .bind(target_kind)
    .bind(target_discussion_id)
    .bind(req.source_message_id)
    .fetch_optional(&mut *tx)
    .await?;
    if let Some(existing) = existing {
        tx.commit().await?;
        return Ok(existing);
    }

    let reference_id = Uuid::new_v4();
    let entry_id = Uuid::new_v4();
    let sequence: i64 = sqlx::query_scalar(
        "SELECT goal_chat.append_discussion_timeline_entry( \
            $1, $2, $3, $4, $5, 'context_reference', NULL, $6)",
    )
    .bind(entry_id)
    .bind(acting.tenant_id)
    .bind(goal_chat_id)
    .bind(target_kind)
    .bind(target_discussion_id)
    .bind(reference_id)
    .fetch_one(&mut *tx)
    .await?;

    sqlx::query(
        "INSERT INTO goal_chat.context_reference \
             (id, tenant_id, goal_chat_id, timeline_entry_id, target_discussion_kind, \
              target_discussion_id, target_goal_discussion_id, target_subject_discussion_id, \
              sequence, source_message_id, created_by) \
          VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11)",
    )
    .bind(reference_id)
    .bind(acting.tenant_id)
    .bind(goal_chat_id)
    .bind(entry_id)
    .bind(target_kind)
    .bind(target_discussion_id)
    .bind(target_goal_id)
    .bind(target_subject_id)
    .bind(sequence)
    .bind(req.source_message_id)
    .bind(acting.principal_id)
    .execute(&mut *tx)
    .await?;

    let created: ContextReferenceCreated = sqlx::query_as(
        "SELECT cr.id, cr.sequence, cr.source_message_id, cr.created_by, cr.created_at, \
                false AS existing, \
                jsonb_build_object( \
                    'id', m.timeline_discussion_id, 'kind', m.timeline_discussion_kind, \
                    'subject_title', s.title, \
                    'status', CASE \
                        WHEN m.timeline_discussion_kind = 'subject' AND s.status = 'abolished' THEN 'abolished' \
                        WHEN m.timeline_discussion_kind = 'subject' AND sd.status = 'archived' THEN 'archived' \
                        WHEN m.timeline_discussion_kind = 'subject' THEN 'active' \
                        WHEN m.timeline_discussion_kind = 'goal' AND gc.status = 'active' THEN 'active' ELSE 'archived' END) AS source_discussion, \
                jsonb_build_object( \
                    'id', m.id, 'sequence', m.sequence, 'subject_id', s.id, \
                    'speaker', CASE WHEN m.speaker = 'assistant' THEN 'team' ELSE m.speaker END, \
                    'message_kind', m.message_kind, 'content', m.content, \
                    'metadata', m.metadata, 'attachments', m.attachments, \
                    'actor_principal_id', m.actor_principal_id, 'created_at', m.created_at, \
                    'execution_id', m.execution_id) AS source_message \
           FROM goal_chat.context_reference cr \
           JOIN goal_chat.message m ON m.tenant_id = cr.tenant_id \
            AND m.goal_chat_id = cr.goal_chat_id AND m.id = cr.source_message_id \
           JOIN goal_chat.goal_chat gc ON gc.tenant_id = m.tenant_id AND gc.id = m.goal_chat_id \
           LEFT JOIN goal_chat.subject_discussion sd ON sd.tenant_id = m.tenant_id \
            AND sd.goal_chat_id = m.goal_chat_id AND sd.id = m.subject_discussion_id \
           LEFT JOIN goal_chat.subject s ON s.tenant_id = sd.tenant_id \
            AND s.goal_chat_id = sd.goal_chat_id AND s.id = sd.subject_id \
          WHERE cr.tenant_id = $1 AND cr.goal_chat_id = $2 AND cr.id = $3",
    )
    .bind(acting.tenant_id)
    .bind(goal_chat_id)
    .bind(reference_id)
    .fetch_one(&mut *tx)
    .await?;

    tx.commit().await?;
    Ok(created)
}

/// Resolve a Discussion's own messages for Worker context. Subject lineage does
/// not imply history inheritance in V0.4; explicit references are separate entries.
pub async fn visible_discussion_history_rows(
    pool: &PgPool,
    tenant_id: Uuid,
    goal_chat_id: Uuid,
    discussion_kind: &str,
    discussion_id: Uuid,
    through_sequence: i64,
    limit: i64,
) -> Result<Vec<super::MessageView>, GoalChatError> {
    let rows: Vec<super::MessageView> = sqlx::query_as(
        "SELECT m.id, m.sequence, COALESCE(s.id, '00000000-0000-0000-0000-000000000000'::uuid) AS subject_id, \
                m.speaker, m.message_kind, m.content, m.metadata, m.attachments, \
                m.actor_principal_id, m.created_at \
           FROM goal_chat.message m \
           LEFT JOIN goal_chat.subject_discussion sd \
             ON sd.tenant_id = m.tenant_id AND sd.goal_chat_id = m.goal_chat_id \
            AND sd.id = m.subject_discussion_id \
           LEFT JOIN goal_chat.subject s \
             ON s.tenant_id = sd.tenant_id AND s.goal_chat_id = sd.goal_chat_id \
            AND s.id = sd.subject_id \
          WHERE m.tenant_id = $1 AND m.goal_chat_id = $2 \
            AND m.timeline_discussion_kind = $3 AND m.timeline_discussion_id = $4 AND m.sequence <= $5 \
          ORDER BY m.sequence DESC LIMIT $6",
    )
    .bind(tenant_id)
    .bind(goal_chat_id)
    .bind(discussion_kind)
    .bind(discussion_id)
    .bind(through_sequence)
    .bind(limit)
    .fetch_all(pool)
    .await?;
    let mut rows = rows;
    rows.reverse();
    Ok(rows)
}

#[derive(Debug, Clone, Serialize)]
pub struct DiscussionDetailView {
    pub id: Uuid,
    pub kind: String,
    pub subject_id: Option<Uuid>,
    pub subject_title: Option<String>,
    pub status: String,
    pub writable: bool,
    pub created_at: DateTime<Utc>,
    pub archived_at: Option<DateTime<Utc>>,
}

pub async fn get_discussion(
    pool: &PgPool,
    acting: &ActingPrincipal<'_>,
    goal_chat_id: Uuid,
    discussion_id: Uuid,
) -> Result<DiscussionDetailView, GoalChatError> {
    let (goal_status, _) = authorized_goal_chat(pool, acting, goal_chat_id).await?;

    let goal: Option<DateTime<Utc>> = sqlx::query_scalar(
        "SELECT created_at FROM goal_chat.goal_discussion \
          WHERE tenant_id = $1 AND goal_chat_id = $2 AND id = $3",
    )
    .bind(acting.tenant_id)
    .bind(goal_chat_id)
    .bind(discussion_id)
    .fetch_optional(pool)
    .await?;

    if let Some(created_at) = goal {
        return Ok(DiscussionDetailView {
            id: discussion_id,
            kind: "goal".to_string(),
            subject_id: None,
            subject_title: None,
            status: goal_status.clone(),
            writable: goal_status == "active",
            created_at,
            archived_at: None,
        });
    }

    let subject: Option<(
        Uuid,
        Option<String>,
        String,
        String,
        DateTime<Utc>,
        Option<DateTime<Utc>>,
    )> = sqlx::query_as(
        "SELECT s.id, s.title, s.status, sd.status, sd.created_at, sd.archived_at \
               FROM goal_chat.subject_discussion sd \
               JOIN goal_chat.subject s \
                 ON s.tenant_id = sd.tenant_id AND s.goal_chat_id = sd.goal_chat_id \
                AND s.id = sd.subject_id \
              WHERE sd.tenant_id = $1 AND sd.goal_chat_id = $2 AND sd.id = $3",
    )
    .bind(acting.tenant_id)
    .bind(goal_chat_id)
    .bind(discussion_id)
    .fetch_optional(pool)
    .await?;

    let Some((subject_id, title, subject_status, discussion_status, created_at, archived_at)) =
        subject
    else {
        return Err(GoalChatError::NotFound("discussion_not_found"));
    };

    let status = if subject_status == "abolished" {
        "abolished"
    } else if discussion_status == "archived" {
        "archived"
    } else {
        "active"
    };

    Ok(DiscussionDetailView {
        id: discussion_id,
        kind: "subject".to_string(),
        subject_id: Some(subject_id),
        subject_title: title,
        status: status.to_string(),
        writable: goal_status == "active"
            && subject_status == "active"
            && discussion_status == "active",
        created_at,
        archived_at,
    })
}

#[derive(Debug, Deserialize)]
pub struct SetSubjectPointerRequest {
    pub child_subject_id: Option<Uuid>,
}

#[derive(Debug, Clone, Serialize, sqlx::FromRow)]
pub struct SubjectPointersView {
    pub current_direction_child_subject_id: Option<Uuid>,
    pub final_conclusion_child_subject_id: Option<Uuid>,
}

pub async fn set_subject_pointer(
    pool: &PgPool,
    acting: &ActingPrincipal<'_>,
    goal_chat_id: Uuid,
    subject_id: Uuid,
    child_subject_id: Option<Uuid>,
    final_conclusion: bool,
) -> Result<SubjectPointersView, GoalChatError> {
    authorized_goal_chat(pool, acting, goal_chat_id).await?;
    let mut tx = pool.begin().await?;
    let goal_status: Option<String> = sqlx::query_scalar(
        "SELECT status FROM goal_chat.goal_chat WHERE tenant_id = $1 AND id = $2 FOR UPDATE",
    )
    .bind(acting.tenant_id)
    .bind(goal_chat_id)
    .fetch_optional(&mut *tx)
    .await?;
    if goal_status.as_deref() != Some("active") {
        return Err(GoalChatError::Conflict("goal_chat_not_active"));
    }

    let parent_status: Option<String> = sqlx::query_scalar(
        "SELECT status FROM goal_chat.subject \
          WHERE tenant_id = $1 AND goal_chat_id = $2 AND id = $3 FOR UPDATE",
    )
    .bind(acting.tenant_id)
    .bind(goal_chat_id)
    .bind(subject_id)
    .fetch_optional(&mut *tx)
    .await?;
    match parent_status.as_deref() {
        None => return Err(GoalChatError::NotFound("subject_not_found")),
        Some("active") => {}
        Some(_) => return Err(GoalChatError::Conflict("subject_not_active")),
    }

    if let Some(child_id) = child_subject_id {
        let child: Option<(Option<Uuid>, String)> = sqlx::query_as(
            "SELECT derived_from_subject_id, status FROM goal_chat.subject \
              WHERE tenant_id = $1 AND goal_chat_id = $2 AND id = $3 FOR UPDATE",
        )
        .bind(acting.tenant_id)
        .bind(goal_chat_id)
        .bind(child_id)
        .fetch_optional(&mut *tx)
        .await?;
        let Some((derived_from, child_status)) = child else {
            return Err(GoalChatError::NotFound("subject_not_found"));
        };
        if derived_from != Some(subject_id) {
            return Err(GoalChatError::Validation("pointer_target_not_direct_child"));
        }
        if child_status != "active" {
            return Err(GoalChatError::Conflict("pointer_target_not_active"));
        }
    }

    if final_conclusion {
        sqlx::query(
            "UPDATE goal_chat.subject SET final_conclusion_child_subject_id = $4, updated_at = now() \
              WHERE tenant_id = $1 AND goal_chat_id = $2 AND id = $3",
        )
        .bind(acting.tenant_id)
        .bind(goal_chat_id)
        .bind(subject_id)
        .bind(child_subject_id)
        .execute(&mut *tx)
        .await?;
    } else {
        sqlx::query(
            "UPDATE goal_chat.subject SET current_direction_child_subject_id = $4, updated_at = now() \
              WHERE tenant_id = $1 AND goal_chat_id = $2 AND id = $3",
        )
        .bind(acting.tenant_id)
        .bind(goal_chat_id)
        .bind(subject_id)
        .bind(child_subject_id)
        .execute(&mut *tx)
        .await?;
    }

    let pointers: SubjectPointersView = sqlx::query_as(
        "SELECT current_direction_child_subject_id, final_conclusion_child_subject_id \
           FROM goal_chat.subject WHERE tenant_id = $1 AND goal_chat_id = $2 AND id = $3",
    )
    .bind(acting.tenant_id)
    .bind(goal_chat_id)
    .bind(subject_id)
    .fetch_one(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(pointers)
}

#[derive(Debug, Deserialize)]
pub struct SetSubjectNameRequest {
    pub title: String,
}

pub async fn set_subject_name(
    pool: &PgPool,
    acting: &ActingPrincipal<'_>,
    goal_chat_id: Uuid,
    subject_id: Uuid,
    req: SetSubjectNameRequest,
) -> Result<SubjectView, GoalChatError> {
    let title = req.title.trim();
    if title.is_empty() {
        return Err(GoalChatError::Validation("invalid_subject"));
    }
    authorized_goal_chat(pool, acting, goal_chat_id).await?;
    let mut tx = pool.begin().await?;
    let goal_status: Option<String> = sqlx::query_scalar(
        "SELECT status FROM goal_chat.goal_chat WHERE tenant_id = $1 AND id = $2 FOR UPDATE",
    )
    .bind(acting.tenant_id)
    .bind(goal_chat_id)
    .fetch_optional(&mut *tx)
    .await?;
    if goal_status.as_deref() != Some("active") {
        return Err(GoalChatError::Conflict("goal_chat_not_active"));
    }
    let subject_status: Option<String> = sqlx::query_scalar(
        "SELECT status FROM goal_chat.subject \
          WHERE tenant_id = $1 AND goal_chat_id = $2 AND id = $3 FOR UPDATE",
    )
    .bind(acting.tenant_id)
    .bind(goal_chat_id)
    .bind(subject_id)
    .fetch_optional(&mut *tx)
    .await?;
    match subject_status.as_deref() {
        None => return Err(GoalChatError::NotFound("subject_not_found")),
        Some("active") => {}
        Some(_) => return Err(GoalChatError::Conflict("subject_not_active")),
    }
    let row: Option<SubjectRow> = sqlx::query_as(
        "UPDATE goal_chat.subject \
            SET title = $4, official_name_confirmed_by = $5, \
                official_name_confirmed_at = now(), updated_at = now() \
          WHERE tenant_id = $1 AND goal_chat_id = $2 AND id = $3 AND status = 'active' \
          RETURNING id, derived_from_subject_id, title, description, status, abolished_at, \
                    official_name_confirmed_by, official_name_confirmed_at, \
                    current_direction_child_subject_id, final_conclusion_child_subject_id, \
                    subject_discussion_id, created_at, updated_at",
    )
    .bind(acting.tenant_id)
    .bind(goal_chat_id)
    .bind(subject_id)
    .bind(title)
    .bind(acting.principal_id)
    .fetch_optional(&mut *tx)
    .await?;
    let row = row.ok_or(GoalChatError::Conflict("subject_not_active"))?;
    tx.commit().await?;
    Ok(row.into())
}

#[derive(Debug, Clone, Serialize, sqlx::FromRow)]
pub struct InFlightExecutionView {
    pub execution_id: Uuid,
    pub status: String,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize)]
pub struct AbolishPreviewSubjectView {
    pub id: Uuid,
    pub title: Option<String>,
    pub status: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct WillClearSubjectPointersView {
    pub as_current_direction: bool,
    pub as_final_conclusion: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct AbolishPreviewView {
    pub subject: AbolishPreviewSubjectView,
    pub will_clear_pointers: WillClearSubjectPointersView,
    pub in_flight_executions: Vec<InFlightExecutionView>,
    pub will_archive_discussion_id: Uuid,
}

#[derive(Debug, Deserialize)]
pub struct AbolishSubjectRequest {
    pub confirm_abolish: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct ClearedSubjectPointersView {
    pub current_direction: bool,
    pub final_conclusion: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct AbolishSubjectResult {
    pub subject: SubjectView,
    pub subject_discussion: SubjectDiscussionView,
    pub cleared_pointers: ClearedSubjectPointersView,
}

pub async fn abolish_preview(
    pool: &PgPool,
    acting: &ActingPrincipal<'_>,
    goal_chat_id: Uuid,
    subject_id: Uuid,
) -> Result<AbolishPreviewView, GoalChatError> {
    authorized_goal_chat(pool, acting, goal_chat_id).await?;
    let row: Option<(Option<String>, String, Uuid, Option<Uuid>)> = sqlx::query_as(
        "SELECT s.title, s.status, s.subject_discussion_id, s.derived_from_subject_id \
           FROM goal_chat.subject s \
          WHERE s.tenant_id = $1 AND s.goal_chat_id = $2 AND s.id = $3",
    )
    .bind(acting.tenant_id)
    .bind(goal_chat_id)
    .bind(subject_id)
    .fetch_optional(pool)
    .await?;
    let (title, status, discussion_id, parent_id) =
        row.ok_or(GoalChatError::NotFound("subject_not_found"))?;

    let pointers = if let Some(parent_id) = parent_id {
        sqlx::query_as::<_, (bool, bool)>(
            "SELECT COALESCE(current_direction_child_subject_id = $4, FALSE), \
                    COALESCE(final_conclusion_child_subject_id = $4, FALSE) \
               FROM goal_chat.subject \
              WHERE tenant_id = $1 AND goal_chat_id = $2 AND id = $3",
        )
        .bind(acting.tenant_id)
        .bind(goal_chat_id)
        .bind(parent_id)
        .bind(subject_id)
        .fetch_optional(pool)
        .await?
        .unwrap_or((false, false))
    } else {
        (false, false)
    };

    let in_flight_executions: Vec<InFlightExecutionView> = sqlx::query_as(
        "SELECT id AS execution_id, status, created_at FROM goal_chat.execution \
          WHERE tenant_id = $1 AND goal_chat_id = $2 \
            AND source_subject_discussion_id = $3 AND status IN ('queued', 'running') \
          ORDER BY created_at, id",
    )
    .bind(acting.tenant_id)
    .bind(goal_chat_id)
    .bind(discussion_id)
    .fetch_all(pool)
    .await?;

    Ok(AbolishPreviewView {
        subject: AbolishPreviewSubjectView {
            id: subject_id,
            title,
            status,
        },
        will_clear_pointers: WillClearSubjectPointersView {
            as_current_direction: pointers.0,
            as_final_conclusion: pointers.1,
        },
        in_flight_executions,
        will_archive_discussion_id: discussion_id,
    })
}

pub async fn abolish_subject(
    pool: &PgPool,
    acting: &ActingPrincipal<'_>,
    goal_chat_id: Uuid,
    subject_id: Uuid,
    req: AbolishSubjectRequest,
) -> Result<AbolishSubjectResult, GoalChatError> {
    if !req.confirm_abolish {
        return Err(GoalChatError::Validation("abolish_not_confirmed"));
    }
    authorized_goal_chat(pool, acting, goal_chat_id).await?;

    let mut tx = pool.begin().await?;
    let goal_status: Option<String> = sqlx::query_scalar(
        "SELECT status FROM goal_chat.goal_chat WHERE tenant_id = $1 AND id = $2 FOR UPDATE",
    )
    .bind(acting.tenant_id)
    .bind(goal_chat_id)
    .fetch_optional(&mut *tx)
    .await?;
    if goal_status.as_deref() != Some("active") {
        return Err(GoalChatError::Conflict("goal_chat_not_active"));
    }

    let parent_id: Option<Uuid> = sqlx::query_scalar(
        "SELECT derived_from_subject_id FROM goal_chat.subject \
          WHERE tenant_id = $1 AND goal_chat_id = $2 AND id = $3",
    )
    .bind(acting.tenant_id)
    .bind(goal_chat_id)
    .bind(subject_id)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or(GoalChatError::NotFound("subject_not_found"))?;

    let parent_pointers = if let Some(parent_id) = parent_id {
        sqlx::query_as::<_, (Option<Uuid>, Option<Uuid>)>(
            "SELECT current_direction_child_subject_id, final_conclusion_child_subject_id \
               FROM goal_chat.subject \
              WHERE tenant_id = $1 AND goal_chat_id = $2 AND id = $3 FOR UPDATE",
        )
        .bind(acting.tenant_id)
        .bind(goal_chat_id)
        .bind(parent_id)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or(GoalChatError::NotFound("subject_not_found"))?
    } else {
        (None, None)
    };

    let subject: Option<SubjectRow> = sqlx::query_as(
        "SELECT id, derived_from_subject_id, title, description, status, abolished_at, \
                official_name_confirmed_by, official_name_confirmed_at, \
                current_direction_child_subject_id, final_conclusion_child_subject_id, \
                subject_discussion_id, created_at, updated_at \
           FROM goal_chat.subject \
          WHERE tenant_id = $1 AND goal_chat_id = $2 AND id = $3 FOR UPDATE",
    )
    .bind(acting.tenant_id)
    .bind(goal_chat_id)
    .bind(subject_id)
    .fetch_optional(&mut *tx)
    .await?;
    let subject = subject.ok_or(GoalChatError::NotFound("subject_not_found"))?;
    if subject.status != "active" {
        return Err(GoalChatError::Conflict("subject_not_active"));
    }

    sqlx::query(
        "SELECT id FROM goal_chat.subject_discussion \
          WHERE tenant_id = $1 AND goal_chat_id = $2 AND id = $3 FOR UPDATE",
    )
    .bind(acting.tenant_id)
    .bind(goal_chat_id)
    .bind(subject.subject_discussion_id)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or(GoalChatError::NotFound("discussion_not_found"))?;

    let in_flight: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM goal_chat.execution \
          WHERE tenant_id = $1 AND goal_chat_id = $2 \
            AND source_subject_discussion_id = $3 AND status IN ('queued', 'running'))",
    )
    .bind(acting.tenant_id)
    .bind(goal_chat_id)
    .bind(subject.subject_discussion_id)
    .fetch_one(&mut *tx)
    .await?;
    if in_flight {
        return Err(GoalChatError::Conflict("subject_execution_in_flight"));
    }

    let updated_subject: SubjectRow = sqlx::query_as(
        "UPDATE goal_chat.subject \
            SET status = 'abolished', abolished_at = now(), updated_at = now() \
          WHERE tenant_id = $1 AND goal_chat_id = $2 AND id = $3 \
          RETURNING id, derived_from_subject_id, title, description, status, abolished_at, \
                    official_name_confirmed_by, official_name_confirmed_at, \
                    current_direction_child_subject_id, final_conclusion_child_subject_id, \
                    subject_discussion_id, created_at, updated_at",
    )
    .bind(acting.tenant_id)
    .bind(goal_chat_id)
    .bind(subject_id)
    .fetch_one(&mut *tx)
    .await?;

    if let Some(parent_id) = parent_id {
        sqlx::query(
            "UPDATE goal_chat.subject \
                SET current_direction_child_subject_id = CASE \
                        WHEN current_direction_child_subject_id = $4 THEN NULL \
                        ELSE current_direction_child_subject_id END, \
                    final_conclusion_child_subject_id = CASE \
                        WHEN final_conclusion_child_subject_id = $4 THEN NULL \
                        ELSE final_conclusion_child_subject_id END, \
                    updated_at = now() \
              WHERE tenant_id = $1 AND goal_chat_id = $2 AND id = $3",
        )
        .bind(acting.tenant_id)
        .bind(goal_chat_id)
        .bind(parent_id)
        .bind(subject_id)
        .execute(&mut *tx)
        .await?;
    }

    let archived = sqlx::query(
        "UPDATE goal_chat.subject_discussion \
            SET status = 'archived', archived_at = now() \
          WHERE tenant_id = $1 AND goal_chat_id = $2 AND id = $3 AND status = 'active'",
    )
    .bind(acting.tenant_id)
    .bind(goal_chat_id)
    .bind(subject.subject_discussion_id)
    .execute(&mut *tx)
    .await?
    .rows_affected();
    if archived != 1 {
        return Err(GoalChatError::Conflict("discussion_archived"));
    }

    let discussion: SubjectDiscussionView = sqlx::query_as(
        "SELECT sd.id, sd.subject_id, s.title AS subject_title, sd.status, \
                s.status AS abolished_subject_status, sd.archived_at \
           FROM goal_chat.subject_discussion sd \
           JOIN goal_chat.subject s ON s.tenant_id = sd.tenant_id \
            AND s.goal_chat_id = sd.goal_chat_id AND s.id = sd.subject_id \
          WHERE sd.tenant_id = $1 AND sd.goal_chat_id = $2 AND sd.id = $3",
    )
    .bind(acting.tenant_id)
    .bind(goal_chat_id)
    .bind(subject.subject_discussion_id)
    .fetch_one(&mut *tx)
    .await?;

    tx.commit().await?;
    Ok(AbolishSubjectResult {
        subject: updated_subject.into(),
        subject_discussion: discussion,
        cleared_pointers: ClearedSubjectPointersView {
            current_direction: parent_pointers.0 == Some(subject_id),
            final_conclusion: parent_pointers.1 == Some(subject_id),
        },
    })
}

/// Resolve the exact unified timeline for model context, including live source
/// Message content for persistent ContextReference entries.
pub async fn render_discussion_context(
    pool: &PgPool,
    tenant_id: Uuid,
    goal_chat_id: Uuid,
    discussion_kind: &str,
    discussion_id: Uuid,
    through_sequence: i64,
    limit: i64,
) -> Result<String, GoalChatError> {
    let rows: Vec<(i64, String, Option<String>, Option<String>, Option<String>, Option<String>, Option<String>)> =
        sqlx::query_as(
            "SELECT e.sequence, e.entry_kind, \
                    CASE WHEN e.entry_kind = 'message' THEN own.speaker ELSE source.speaker END, \
                    CASE WHEN e.entry_kind = 'message' THEN own.content ELSE source.content END, \
                    CASE WHEN e.entry_kind = 'context_reference' THEN source.timeline_discussion_kind END, \
                    CASE WHEN e.entry_kind = 'context_reference' THEN source_subject.title END, \
                    CASE WHEN e.entry_kind = 'context_reference' THEN \
                        CASE \
                            WHEN source.timeline_discussion_kind = 'subject' AND source_subject.status = 'abolished' THEN 'abolished' \
                            WHEN source.timeline_discussion_kind = 'subject' AND source_sd.status = 'archived' THEN 'archived' \
                            WHEN source.timeline_discussion_kind = 'subject' THEN 'active' \
                            WHEN source_gc.status = 'active' THEN 'active' ELSE 'archived' \
                        END \
                    END \
               FROM goal_chat.discussion_timeline_entry e \
               LEFT JOIN goal_chat.message own ON own.id = e.message_id \
               LEFT JOIN goal_chat.context_reference cr ON cr.id = e.context_reference_id \
               LEFT JOIN goal_chat.message source ON source.id = cr.source_message_id \
               LEFT JOIN goal_chat.subject_discussion source_sd \
                 ON source_sd.tenant_id = source.tenant_id AND source_sd.goal_chat_id = source.goal_chat_id \
                AND source_sd.id = source.subject_discussion_id \
               LEFT JOIN goal_chat.subject source_subject \
                 ON source_subject.tenant_id = source_sd.tenant_id \
                AND source_subject.goal_chat_id = source_sd.goal_chat_id \
                AND source_subject.id = source_sd.subject_id \
               LEFT JOIN goal_chat.goal_chat source_gc \
                 ON source_gc.tenant_id = source.tenant_id AND source_gc.id = source.goal_chat_id \
              WHERE e.tenant_id = $1 AND e.goal_chat_id = $2 \
                AND e.discussion_kind = $3 AND e.discussion_id = $4 AND e.sequence <= $5 \
              ORDER BY e.sequence DESC LIMIT $6",
        )
        .bind(tenant_id)
        .bind(goal_chat_id)
        .bind(discussion_kind)
        .bind(discussion_id)
        .bind(through_sequence)
        .bind(limit.clamp(1, 100))
        .fetch_all(pool)
        .await?;

    if rows.is_empty() {
        return Ok("（该讨论尚无可见历史）".to_string());
    }

    let mut rendered = Vec::with_capacity(rows.len());
    for (sequence, entry_kind, speaker, content, source_kind, source_title, source_status) in
        rows.into_iter().rev()
    {
        let speaker = speaker.unwrap_or_else(|| "unknown".to_string());
        let speaker = if speaker == "assistant" {
            "团队"
        } else if speaker == "user" {
            "用户"
        } else {
            "系统"
        };
        let content = content.unwrap_or_default();
        if entry_kind == "context_reference" {
            rendered.push(format!(
                "[seq {sequence}][显式引用][来源 {} / {} / {}] {content}",
                source_kind.unwrap_or_else(|| "unknown".to_string()),
                source_status.unwrap_or_else(|| "unknown".to_string()),
                source_title.unwrap_or_else(|| "GoalDiscussion".to_string())
            ));
        } else {
            rendered.push(format!("[seq {sequence}][{speaker}] {content}"));
        }
    }
    Ok(rendered.join("\n"))
}
