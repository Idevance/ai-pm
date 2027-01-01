//! HCI-01 V0.4 GoalChat application boundary.
//!
//! GoalChat owns one GoalDiscussion. Each Subject owns one SubjectDiscussion.
//! All user-visible histories are addressed by Discussion; there is no
//! MainConversation, Root Subject, fork-message anchor, or current-subject pointer.
//! GoalChat Execution remains PostgreSQL-backed (claim/lease/fencing); no RabbitMQ
//! dispatch path is used for GoalChat.

pub mod activation;
pub mod cognition;
pub mod context_provider;
pub mod discovery;
pub mod discussion;
pub mod domain_object;
pub mod execution;
pub mod fingerprint;
pub mod lifecycle;
pub(crate) mod member;
pub mod ops;
pub mod orchestration;
pub mod refresh;
pub mod workspace;

use crate::authz::{self, CallerScope};
use serde::{Deserialize, Serialize};
use sqlx::PgPool;
use uuid::Uuid;

pub use fingerprint::{
    discussion_submit_fingerprint, DiscussionSubmitFingerprintInput, FingerprintError,
};

#[derive(Debug, thiserror::Error)]
pub enum GoalChatError {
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

#[derive(Debug, Clone, Copy)]
pub struct ActingPrincipal<'a> {
    pub tenant_id: Uuid,
    pub principal_id: Uuid,
    pub auth_mode: &'a str,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "id", rename_all = "snake_case")]
pub enum OwnerScope {
    Project(Uuid),
    Product(Uuid),
}

impl OwnerScope {
    pub fn as_ref(&self) -> OwnerScopeRef {
        match *self {
            Self::Project(id) => OwnerScopeRef {
                kind: "project",
                id,
            },
            Self::Product(id) => OwnerScopeRef {
                kind: "product",
                id,
            },
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct OwnerScopeRef {
    pub kind: &'static str,
    pub id: Uuid,
}

#[derive(Debug, Deserialize)]
pub struct CreateGoalChatRequest {
    pub owner_scope: OwnerScope,
    #[serde(default)]
    pub collaboration_mode: Option<String>,
}

/// Message projection used internally by Execution/Worker and timeline reads.
/// subject_id is nil for GoalDiscussion messages.
#[derive(Debug, Clone, Serialize, sqlx::FromRow)]
pub struct MessageView {
    pub id: Uuid,
    pub sequence: i64,
    pub subject_id: Uuid,
    pub speaker: String,
    pub message_kind: String,
    pub content: String,
    pub metadata: serde_json::Value,
    pub attachments: serde_json::Value,
    pub actor_principal_id: Option<Uuid>,
    pub created_at: chrono::DateTime<chrono::Utc>,
}

/// Execution API safe projection. Lease/token/owner material is never exposed.
#[derive(Debug, Clone, Serialize)]
pub struct ExecutionView {
    pub id: Uuid,
    pub status: String,
    pub attempt_count: i32,
    pub created_at: chrono::DateTime<chrono::Utc>,
    pub updated_at: chrono::DateTime<chrono::Utc>,
}

#[derive(Debug, Clone, Serialize, sqlx::FromRow)]
pub struct GoalChatRecord {
    pub id: Uuid,
    pub owner_project_id: Option<Uuid>,
    pub owner_product_id: Option<Uuid>,
    pub status: String,
    pub collaboration_mode: String,
    pub revision: i64,
    pub created_at: chrono::DateTime<chrono::Utc>,
    pub updated_at: chrono::DateTime<chrono::Utc>,
}

impl GoalChatRecord {
    pub fn owner_scope(&self) -> OwnerScope {
        if let Some(id) = self.owner_project_id {
            OwnerScope::Project(id)
        } else {
            OwnerScope::Product(
                self.owner_product_id
                    .expect("owner-scope XOR is enforced by the database"),
            )
        }
    }
}

pub(crate) async fn is_active_human(
    conn: &mut sqlx::PgConnection,
    principal_id: Uuid,
) -> Result<bool, GoalChatError> {
    let ok: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM core.principal \
          WHERE id = $1 AND kind = 'human' AND is_active)",
    )
    .bind(principal_id)
    .fetch_one(&mut *conn)
    .await?;
    Ok(ok)
}

/// Current-principal OwnerScope authorization. Resource and membership failures
/// deliberately share the same 404 behavior.
pub async fn ensure_scope_access(
    pool: &PgPool,
    acting: &ActingPrincipal<'_>,
    scope: OwnerScope,
) -> Result<(), GoalChatError> {
    let mut conn = pool.acquire().await?;
    if !is_active_human(&mut conn, acting.principal_id).await? {
        return Err(GoalChatError::Forbidden(
            "goal_chat_requires_active_human_principal",
        ));
    }

    match scope {
        OwnerScope::Project(project_id) => {
            match authz::require_project_member(
                pool,
                acting.principal_id,
                acting.tenant_id,
                project_id,
                CallerScope::from_auth_mode(acting.auth_mode),
            )
            .await
            {
                Ok(()) => Ok(()),
                Err(authz::AuthzError::NotMember | authz::AuthzError::ExecutorMissing) => {
                    Err(GoalChatError::NotFound("owner_scope_not_found"))
                }
                Err(authz::AuthzError::Db(error)) => {
                    Err(GoalChatError::Db(sqlx::Error::Protocol(error)))
                }
            }
        }
        OwnerScope::Product(product_id) => {
            if CallerScope::from_auth_mode(acting.auth_mode) != CallerScope::TrustedHuman {
                return Err(GoalChatError::Forbidden(
                    "product_goal_chat_requires_interactive_human",
                ));
            }
            let ok: bool = sqlx::query_scalar(
                "SELECT EXISTS ( \
                    SELECT 1 FROM core.product p \
                    JOIN core.product_member pm \
                      ON pm.product_id = p.id AND pm.tenant_id = p.tenant_id \
                    JOIN core.principal pr ON pr.id = pm.principal_id \
                     AND pr.kind = 'human' AND pr.is_active \
                    WHERE p.id = $1 AND p.tenant_id = $2 AND p.status = 'normal' \
                      AND pm.principal_id = $3 AND pm.role IN ('owner', 'member'))",
            )
            .bind(product_id)
            .bind(acting.tenant_id)
            .bind(acting.principal_id)
            .fetch_one(pool)
            .await?;
            if ok {
                Ok(())
            } else {
                Err(GoalChatError::NotFound("owner_scope_not_found"))
            }
        }
    }
}

pub async fn load_goal_chat(
    pool: &PgPool,
    acting: &ActingPrincipal<'_>,
    goal_chat_id: Uuid,
) -> Result<GoalChatRecord, GoalChatError> {
    let record: GoalChatRecord = sqlx::query_as(
        "SELECT id, owner_project_id, owner_product_id, status, collaboration_mode, \
                revision, created_at, updated_at \
           FROM goal_chat.goal_chat WHERE tenant_id = $1 AND id = $2",
    )
    .bind(acting.tenant_id)
    .bind(goal_chat_id)
    .fetch_optional(pool)
    .await?
    .ok_or(GoalChatError::NotFound("goal_chat_not_found"))?;

    match ensure_scope_access(pool, acting, record.owner_scope()).await {
        Ok(()) => Ok(record),
        Err(GoalChatError::NotFound(_)) => Err(GoalChatError::NotFound("goal_chat_not_found")),
        Err(error) => Err(error),
    }
}
