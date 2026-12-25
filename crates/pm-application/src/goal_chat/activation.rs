//! Subject × 正式领域对象激活记录（DEV-TASK-119；契约 V0.1 §3，可视化契约 §3.3）。
//!
//! 激活记录是 Goal-chat 侧独立事实：用户显式把 DomainObjectRef 绑到当前 Subject，
//! 是「相关领域对象列表」的唯一 alpha 来源。禁止从 cognition_digest 推断对象
//! （UI 规范 §13）。deactivate 落显式 inactive 行（可视化契约 O-2 提议）保留历史；
//! activate/deactivate 均幂等。激活是普通交互操作（O-3 提议），授权沿用
//! Goal-chat OwnerScope 规则。激活不校验对象可解析性——绑定时允许权威源不可用，
//! 展示层如实呈现 unavailable（契约 §2.2）。

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sqlx::PgPool;
use uuid::Uuid;

use super::domain_object::{ensure_subject_in_goal_chat, DomainObjectRef};
use super::{load_goal_chat, ActingPrincipal, GoalChatError};

/// 单条激活记录视图。
#[derive(Debug, Clone, Serialize)]
pub struct ActivationView {
    pub r#ref: DomainObjectRef,
    /// active | inactive（显式行；不删行）。
    pub state: String,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

/// 激活快照（可视化契约 SubjectActivationSnapshot 形状）。
#[derive(Debug, Clone, Serialize)]
pub struct ActivationSnapshotView {
    pub subject_id: Uuid,
    pub records: Vec<ActivationView>,
    /// alpha 激活通道为本库直读，成功即 complete。
    pub integrity: &'static str,
}

#[derive(Debug, Deserialize)]
pub struct ActivateDomainObjectRequest {
    pub authority: String,
    pub object_type: String,
    pub object_id: String,
}

impl ActivateDomainObjectRequest {
    fn into_ref(self) -> Result<DomainObjectRef, GoalChatError> {
        let r#ref = DomainObjectRef {
            authority: self.authority.trim().to_string(),
            object_type: self.object_type.trim().to_string(),
            object_id: self.object_id.trim().to_string(),
        };
        r#ref.validate()?;
        Ok(r#ref)
    }
}

async fn upsert_activation(
    pool: &PgPool,
    tenant_id: Uuid,
    goal_chat_id: Uuid,
    subject_id: Uuid,
    r#ref: &DomainObjectRef,
    state: &str,
    created_by: Uuid,
) -> Result<ActivationView, GoalChatError> {
    let row: (String, DateTime<Utc>, DateTime<Utc>) = sqlx::query_as(
        "INSERT INTO goal_chat.subject_domain_object_activation \
             (tenant_id, goal_chat_id, subject_id, authority, object_type, object_id, \
              state, created_by) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8) \
         ON CONFLICT (tenant_id, goal_chat_id, subject_id, authority, object_type, object_id) \
         DO UPDATE SET state = EXCLUDED.state, created_by = EXCLUDED.created_by, \
                       updated_at = now() \
         RETURNING state, created_at, updated_at",
    )
    .bind(tenant_id)
    .bind(goal_chat_id)
    .bind(subject_id)
    .bind(&r#ref.authority)
    .bind(&r#ref.object_type)
    .bind(&r#ref.object_id)
    .bind(state)
    .bind(created_by)
    .fetch_one(pool)
    .await?;
    Ok(ActivationView {
        r#ref: r#ref.clone(),
        state: row.0,
        created_at: row.1,
        updated_at: row.2,
    })
}

/// 绑定 DomainObjectRef 到 Subject（幂等 upsert 为 active）。
pub async fn activate_domain_object(
    pool: &PgPool,
    acting: &ActingPrincipal<'_>,
    goal_chat_id: Uuid,
    subject_id: Uuid,
    body: ActivateDomainObjectRequest,
) -> Result<ActivationView, GoalChatError> {
    let r#ref = body.into_ref()?;
    load_goal_chat(pool, acting, goal_chat_id).await?;
    ensure_subject_in_goal_chat(pool, acting.tenant_id, goal_chat_id, subject_id).await?;
    upsert_activation(
        pool,
        acting.tenant_id,
        goal_chat_id,
        subject_id,
        &r#ref,
        "active",
        acting.principal_id,
    )
    .await
}

/// 解绑（幂等 upsert 为 inactive；显式保留行，不删历史）。
pub async fn deactivate_domain_object(
    pool: &PgPool,
    acting: &ActingPrincipal<'_>,
    goal_chat_id: Uuid,
    subject_id: Uuid,
    body: ActivateDomainObjectRequest,
) -> Result<ActivationView, GoalChatError> {
    let r#ref = body.into_ref()?;
    load_goal_chat(pool, acting, goal_chat_id).await?;
    ensure_subject_in_goal_chat(pool, acting.tenant_id, goal_chat_id, subject_id).await?;
    upsert_activation(
        pool,
        acting.tenant_id,
        goal_chat_id,
        subject_id,
        &r#ref,
        "inactive",
        acting.principal_id,
    )
    .await
}

/// 快照查询行（authority, object_type, object_id, state, created_at, updated_at）。
type ActivationRow = (
    String,
    String,
    String,
    String,
    chrono::DateTime<Utc>,
    chrono::DateTime<Utc>,
);

/// 当前 Subject 的激活快照（active + inactive 全量，state 字段区分）。
pub async fn list_activations(
    pool: &PgPool,
    acting: &ActingPrincipal<'_>,
    goal_chat_id: Uuid,
    subject_id: Uuid,
) -> Result<ActivationSnapshotView, GoalChatError> {
    load_goal_chat(pool, acting, goal_chat_id).await?;
    ensure_subject_in_goal_chat(pool, acting.tenant_id, goal_chat_id, subject_id).await?;
    let rows: Vec<ActivationRow> = sqlx::query_as(
        "SELECT authority, object_type, object_id, state, created_at, updated_at \
           FROM goal_chat.subject_domain_object_activation \
          WHERE tenant_id = $1 AND goal_chat_id = $2 AND subject_id = $3 \
          ORDER BY updated_at DESC, id",
    )
    .bind(acting.tenant_id)
    .bind(goal_chat_id)
    .bind(subject_id)
    .fetch_all(pool)
    .await?;
    Ok(ActivationSnapshotView {
        subject_id,
        records: rows
            .into_iter()
            .map(
                |(authority, object_type, object_id, state, created_at, updated_at)| {
                    ActivationView {
                        r#ref: DomainObjectRef {
                            authority,
                            object_type,
                            object_id,
                        },
                        state,
                        created_at,
                        updated_at,
                    }
                },
            )
            .collect(),
        integrity: "complete",
    })
}
