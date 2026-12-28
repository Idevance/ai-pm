//! Test adapters for the V0.4 Discussion model.
//!
//! The helpers deliberately create an ordinary Subject after GoalChat creation;
//! there is no production Root Subject or current-subject pointer.

use chrono::{DateTime, Utc};
use pm_application::goal_chat::{
    discussion::{
        self, AppendDiscussionMessageRequest, CreateSubjectRequest, SubjectView,
    },
    ActingPrincipal, CreateGoalChatRequest, ExecutionView, GoalChatError, OwnerScope,
};
use serde::Deserialize;
use sqlx::PgPool;
use uuid::Uuid;

pub struct TestGoalChatView {
    pub id: Uuid,
    /// Existing tests use this field as the ID of the ordinary Subject fixture.
    pub current_subject_id: Uuid,
    pub goal_discussion_id: Uuid,
}

pub struct AppendMessageRequest {
    pub subject_id: Uuid,
    pub client_submission_id: Uuid,
    pub content: String,
    pub metadata: serde_json::Value,
    pub attachments: serde_json::Value,
}

pub struct TestMessageView {
    pub id: Uuid,
    pub sequence: i64,
    pub subject_id: Uuid,
    pub speaker: String,
    pub message_kind: String,
    pub content: String,
    pub metadata: serde_json::Value,
    pub attachments: serde_json::Value,
    pub actor_principal_id: Option<Uuid>,
    pub created_at: DateTime<Utc>,
}

pub struct AppendOutcome {
    pub message: TestMessageView,
    pub execution: ExecutionView,
    pub replay: bool,
}

pub struct ForkSubjectRequest {
    pub parent_subject_id: Uuid,
    pub fork_message_id: Uuid,
    pub title: Option<String>,
    pub description: Option<String>,
}

pub struct MessagesPage {
    pub items: Vec<TestMessageView>,
    pub next_cursor: Option<String>,
}

#[derive(Deserialize)]
struct MessageJson {
    id: Uuid,
    sequence: i64,
    speaker: String,
    message_kind: String,
    content: String,
    metadata: serde_json::Value,
    attachments: serde_json::Value,
    actor_principal_id: Option<Uuid>,
    created_at: DateTime<Utc>,
}

pub async fn create_goal_chat(
    pool: &PgPool,
    acting: &ActingPrincipal<'_>,
    req: CreateGoalChatRequest,
) -> Result<TestGoalChatView, GoalChatError> {
    let goal_chat = discussion::create_goal_chat_v04(pool, acting, req).await?;
    let (subject, _) = discussion::create_subject(
        pool,
        acting,
        goal_chat.id,
        CreateSubjectRequest {
            derived_from_subject_id: None,
            title: Some("Test Subject".to_string()),
            description: None,
            client_request_id: None,
        },
    )
    .await?;
    Ok(TestGoalChatView {
        id: goal_chat.id,
        current_subject_id: subject.id,
        goal_discussion_id: goal_chat.goal_discussion_id,
    })
}

pub async fn append_user_message(
    pool: &PgPool,
    acting: &ActingPrincipal<'_>,
    goal_chat_id: Uuid,
    req: AppendMessageRequest,
) -> Result<AppendOutcome, GoalChatError> {
    let discussion_id: Option<Uuid> = sqlx::query_scalar(
        "SELECT subject_discussion_id FROM goal_chat.subject \
          WHERE tenant_id = $1 AND goal_chat_id = $2 AND id = $3",
    )
    .bind(acting.tenant_id)
    .bind(goal_chat_id)
    .bind(req.subject_id)
    .fetch_optional(pool)
    .await?;
    let discussion_id = discussion_id.ok_or(GoalChatError::NotFound("subject_not_found"))?;
    let outcome = discussion::append_discussion_message(
        pool,
        acting,
        goal_chat_id,
        discussion_id,
        AppendDiscussionMessageRequest {
            client_submission_id: req.client_submission_id,
            content: req.content,
            metadata: req.metadata,
            attachments: req.attachments,
        },
    )
    .await?;
    let execution = outcome
        .execution
        .ok_or(GoalChatError::Conflict("execution_missing"))?;
    Ok(AppendOutcome {
        message: TestMessageView {
            id: outcome.message.id,
            sequence: outcome.message.sequence,
            subject_id: req.subject_id,
            speaker: outcome.message.speaker,
            message_kind: outcome.message.message_kind,
            content: outcome.message.content,
            metadata: outcome.message.metadata,
            attachments: outcome.message.attachments,
            actor_principal_id: outcome.message.actor_principal_id,
            created_at: outcome.message.created_at,
        },
        execution,
        replay: outcome.replay,
    })
}

/// Old test cases used fork_message_id to construct a branch. V0.4 preserves
/// only explicit Subject derivation; the message is not implicitly inherited.
pub async fn fork_subject(
    pool: &PgPool,
    acting: &ActingPrincipal<'_>,
    goal_chat_id: Uuid,
    req: ForkSubjectRequest,
) -> Result<SubjectView, GoalChatError> {
    let _obsolete_anchor = req.fork_message_id;
    let (subject, _) = discussion::create_subject(
        pool,
        acting,
        goal_chat_id,
        CreateSubjectRequest {
            derived_from_subject_id: Some(req.parent_subject_id),
            title: req.title,
            description: req.description,
            client_request_id: None,
        },
    )
    .await?;
    Ok(subject)
}

pub async fn list_subject_messages(
    pool: &PgPool,
    acting: &ActingPrincipal<'_>,
    goal_chat_id: Uuid,
    subject_id: Uuid,
    after_sequence: Option<i64>,
    limit: Option<i64>,
) -> Result<MessagesPage, GoalChatError> {
    let discussion_id: Option<Uuid> = sqlx::query_scalar(
        "SELECT subject_discussion_id FROM goal_chat.subject \
          WHERE tenant_id = $1 AND goal_chat_id = $2 AND id = $3",
    )
    .bind(acting.tenant_id)
    .bind(goal_chat_id)
    .bind(subject_id)
    .fetch_optional(pool)
    .await?;
    let discussion_id = discussion_id.ok_or(GoalChatError::NotFound("subject_not_found"))?;
    let page = discussion::list_timeline(
        pool,
        acting,
        goal_chat_id,
        discussion_id,
        Some(100),
        None,
        Some("message"),
    )
    .await?;
    let mut items = Vec::new();
    for entry in page.entries {
        if let Some(message) = entry.get("message") {
            let row: MessageJson = serde_json::from_value(message.clone())
                .map_err(|_| GoalChatError::Conflict("goal_chat_integrity_violation"))?;
            if after_sequence.is_none_or(|after| row.sequence > after) {
                items.push(TestMessageView {
                    id: row.id,
                    sequence: row.sequence,
                    subject_id,
                    speaker: row.speaker,
                    message_kind: row.message_kind,
                    content: row.content,
                    metadata: row.metadata,
                    attachments: row.attachments,
                    actor_principal_id: row.actor_principal_id,
                    created_at: row.created_at,
                });
            }
        }
    }
    if let Some(limit) = limit {
        items.truncate(limit.max(0) as usize);
    }
    Ok(MessagesPage {
        items,
        next_cursor: page.next_cursor,
    })
}


/// V0.4 has no GoalChat current-subject pointer. Kept only to make older tests
/// explicit about their former selection step while their assertions are migrated.
pub async fn select_subject(
    _pool: &PgPool,
    _acting: &ActingPrincipal<'_>,
    _goal_chat_id: Uuid,
    _subject_id: Uuid,
) -> Result<(), GoalChatError> {
    Ok(())
}
