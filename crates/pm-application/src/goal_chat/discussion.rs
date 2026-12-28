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
    })
}


pub async fn load_goal_chat_v04(
    pool: &PgPool,
    acting: &ActingPrincipal<'_>,
    goal_chat_id: Uuid,
) -> Result<GoalChatV04View, GoalChatError> {
    let (status, scope) = authorized_goal_chat(pool, acting, goal_chat_id).await?;
    let row: Option<(Uuid, String, i64, DateTime<Utc>, DateTime<Utc>)> = sqlx::query_as(
        "SELECT gc.goal_discussion_id, gc.collaboration_mode, gc.revision, \
                gd.created_at, gc.updated_at \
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
    let (discussion_id, collaboration_mode, revision, created_at, updated_at) =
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
    let rows: Vec<(Uuid, String, Uuid, String, i64, DateTime<Utc>, DateTime<Utc>)> = sqlx::query_as(
        "SELECT gc.id, gc.status, gc.goal_discussion_id, gc.collaboration_mode, gc.revision, gd.created_at, gc.updated_at \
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
    Ok(rows.into_iter().map(|(id,status,did,collaboration_mode,revision,created_at,updated_at)| {
        GoalChatV04View {
            id,
            owner_scope: scope.as_ref(),
            status,
            goal_discussion_id: did,
            collaboration_mode,
            revision,
            created_at,
            updated_at,
        }
    }).collect())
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
    if req.title.as_ref().is_some_and(|title| title.trim().is_empty()) {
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
    let confirmed_by = req.title.as_ref().map(|_| acting.principal_id);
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
    .bind(req.title)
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
