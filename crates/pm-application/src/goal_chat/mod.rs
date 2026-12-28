//! HCI-01 Goal-chat 1.0 Alpha S1 服务层（DEV-TASK-115 交接包；技术方案 Owner 确认 2026-12-21）。
//!
//! 领域边界（实现准备设计 V0.2 / S0 物理契约 V0.3）：
//! - Goal-chat 聚合 = GoalChat + 恰好一个 MainConversation + 恰好一个 Root Subject；
//!   Message 追加式单份存储；Subject 派生 = ParentSubject/ForkMessage（无 Branch 实体）。
//! - 事务锁序固定：GoalChat 行 → MainConversation 行 → Execution/子行（V0.2 §3.7）。
//! - 授权：每个入口请求时按当前 principal + exact OwnerScope 校验（S0 V0.3 §1）；
//!   权限/生命周期/存在性失败统一 404 不泄露；principal 门（非 active human）403。
//!   Owner 已决策排除授权并发/TOCTOU fencing（S0 V0.3 §8）——不加授权锁。
//! - 消息提交幂等：client_submission_id 重放比对 actor/subject/kind/fingerprint，
//!   同绑定返回原结果（不占新 sequence），异绑定 Conflict（S0 V0.3 §2/§3.4）。
//! - Subject 可见历史 = 递归 fork lineage 解析后的可见集，分页在可见集上做
//!   （API/DTO 契约 §4.1）；同一 resolver 服务于读面与 lineage 校验。
//!
//! 不在本模块（后续切片）：Worker claim/fencing/finalize（S2）、Goal/Output/
//! Workspace（S3）、discovery（S4）、complete/cancel/handoff（S5）。

pub mod activation;
pub mod cognition;
pub mod discovery;
pub mod domain_object;
pub mod discussion;
pub mod execution;
pub mod fingerprint;
pub mod lifecycle;
/// 成员协作执行面（member_team 模式；crate 内部使用——对外入口在
/// [`orchestration`]）。DEV-TASK-168 T2。
pub(crate) mod member;
pub mod ops;
pub mod orchestration;
pub mod refresh;
pub mod workspace;

use crate::authz::{self, CallerScope};
use serde::{Deserialize, Serialize};
use sqlx::PgPool;
use uuid::Uuid;

pub use fingerprint::{submit_fingerprint, FingerprintError, SubmitFingerprintInput};

/// 消息正文上限（字节；Alpha 防御性上限，非产品语义）。
const MAX_CONTENT_BYTES: usize = 100_000;
/// 可见历史单页默认/上限（API/DTO 契约 §4.1）。
const DEFAULT_MESSAGE_PAGE: i64 = 200;
const MAX_MESSAGE_PAGE: i64 = 500;
/// Goal-chat 列表上限（Alpha 固定截断，无游标）。
const LIST_CAP: i64 = 200;

/// Goal-chat 错误（机器词表；上层映射 404/409/400/403）。
#[derive(Debug, thiserror::Error)]
pub enum GoalChatError {
    /// 不存在/跨租户/无权/生命周期不可用——统一 404，不区分原因（S0 V0.3 §1）。
    #[error("{0}")]
    NotFound(&'static str),
    /// 幂等绑定冲突、重复状态迁移、非重放的活跃执行冲突等 → 409。
    #[error("{0}")]
    Conflict(&'static str),
    /// DTO/参数/语义校验失败 → 400。
    #[error("{0}")]
    Validation(&'static str),
    /// principal 门失败（非 active human / 非交互通道访问 Product scope）→ 403。
    #[error("{0}")]
    Forbidden(&'static str),
    #[error(transparent)]
    Db(#[from] sqlx::Error),
}

/// 服务层调用方上下文（来自 pm-api 鉴权层的 `AuthedPrincipal`，客户端不可自报）。
#[derive(Debug, Clone, Copy)]
pub struct ActingPrincipal<'a> {
    pub tenant_id: Uuid,
    pub principal_id: Uuid,
    /// `auth_mode`：通道矩阵事实源（interactive/off/api_key/client_credential/service/unknown）。
    pub auth_mode: &'a str,
}

/// OwnerScope：Project / Product 二选一（XOR 由 DB CHECK 兜底）。
/// 请求形态 `{"kind": "project"|"product", "id": "<uuid>"}`（S0 API 契约 §3.1）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "id", rename_all = "snake_case")]
pub enum OwnerScope {
    Project(Uuid),
    Product(Uuid),
}

impl OwnerScope {
    fn split(self) -> (Option<Uuid>, Option<Uuid>) {
        match self {
            Self::Project(id) => (Some(id), None),
            Self::Product(id) => (None, Some(id)),
        }
    }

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

// ───────────────────────────────────────────── 视图（S0 API 契约 §4）

#[derive(Debug, Clone, Serialize)]
pub struct GoalChatView {
    pub id: Uuid,
    pub owner_scope: OwnerScopeRef,
    pub status: String,
    pub current_subject_id: Uuid,
    pub collaboration_mode: String,
    pub revision: i64,
    pub created_at: chrono::DateTime<chrono::Utc>,
    pub updated_at: chrono::DateTime<chrono::Utc>,
}

#[derive(Debug, Clone, Serialize, sqlx::FromRow)]
pub struct SubjectView {
    pub id: Uuid,
    pub parent_subject_id: Option<Uuid>,
    pub fork_message_id: Option<Uuid>,
    pub title: Option<String>,
    pub description: Option<String>,
    pub status: String,
    pub created_at: chrono::DateTime<chrono::Utc>,
}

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

/// Execution 对外仅暴露安全子集；租约 token/hash/owner 永不出 API（S0 API 契约 §4）。
#[derive(Debug, Clone, Serialize)]
pub struct ExecutionView {
    pub id: Uuid,
    pub status: String,
    pub attempt_count: i32,
    pub created_at: chrono::DateTime<chrono::Utc>,
    pub updated_at: chrono::DateTime<chrono::Utc>,
}

#[derive(Debug, Clone, Serialize)]
pub struct MessagesPage {
    pub items: Vec<MessageView>,
    /// MainConversation 内 sequence 游标；仅当本页取满时非空。
    pub next_cursor: Option<i64>,
}

/// 消息提交结果：新接受（201）或幂等重放（200，返回原消息与原 Execution）。
#[derive(Debug, Clone)]
pub struct AppendOutcome {
    pub message: MessageView,
    pub execution: ExecutionView,
    pub replay: bool,
}

/// 聚合根持久化形态（含授权所需的 OwnerScope 双列）。
#[derive(Debug, Clone, sqlx::FromRow)]
pub struct GoalChatRecord {
    pub id: Uuid,
    pub owner_project_id: Option<Uuid>,
    pub owner_product_id: Option<Uuid>,
    pub status: String,
    pub current_subject_id: Uuid,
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
                    .expect("xor check guarantees one owner"),
            )
        }
    }

    pub fn view(&self) -> GoalChatView {
        GoalChatView {
            id: self.id,
            owner_scope: self.owner_scope().as_ref(),
            status: self.status.clone(),
            current_subject_id: self.current_subject_id,
            collaboration_mode: self.collaboration_mode.clone(),
            revision: self.revision,
            created_at: self.created_at,
            updated_at: self.updated_at,
        }
    }
}

// ───────────────────────────────────────────── 授权（S0 V0.3 §1）

/// principal 门（AUTH-03）：Goal-chat 所有入口要求 DB 核验的 active human——
/// 不信任 token 声明，与 `require_human_decision_context` 同口径（查库 kind）。
pub(crate) async fn is_active_human(
    conn: &mut sqlx::PgConnection,
    principal_id: Uuid,
) -> Result<bool, GoalChatError> {
    let ok: Option<bool> = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM core.principal \
              WHERE id = $1 AND kind = 'human' AND is_active)",
    )
    .bind(principal_id)
    .fetch_one(&mut *conn)
    .await?;
    Ok(ok.unwrap_or(false))
}

/// Project-scoped 存取谓词（S0 V0.3 §1）：
/// - interactive/off（TrustedHuman）：Project 当前 owning Team 的有效人类成员；
/// - 其余通道（ExplicitGrant）：显式 `core.project_member` 行——不继承 Team-wide。
///
/// Product-scoped：仅交互人类通道 + active human + Product Member(owner|member) +
/// `core.product.status='normal'`；owning Team membership 不构成替代授权。
///
/// 成员资格/生命周期/租户失败统一 [`GoalChatError::NotFound`]（不泄露存在性）；
/// principal/通道门失败 [`GoalChatError::Forbidden`]（资源无关拒绝，403）。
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
            let scope = CallerScope::from_auth_mode(acting.auth_mode);
            match authz::require_project_member(
                pool,
                acting.principal_id,
                acting.tenant_id,
                project_id,
                scope,
            )
            .await
            {
                Ok(()) => Ok(()),
                Err(authz::AuthzError::NotMember) => {
                    Err(GoalChatError::NotFound("owner_scope_not_found"))
                }
                Err(authz::AuthzError::ExecutorMissing) => {
                    Err(GoalChatError::NotFound("owner_scope_not_found"))
                }
                Err(authz::AuthzError::Db(e)) => Err(GoalChatError::Db(sqlx::Error::Protocol(e))),
            }
        }
        OwnerScope::Product(product_id) => {
            // Product scope 只对交互人类开放（S0 V0.3 §1：机器通道默认拒绝）。
            if CallerScope::from_auth_mode(acting.auth_mode) != CallerScope::TrustedHuman {
                return Err(GoalChatError::Forbidden(
                    "product_goal_chat_requires_interactive_human",
                ));
            }
            let ok: Option<bool> = sqlx::query_scalar(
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
            if ok.unwrap_or(false) {
                Ok(())
            } else {
                Err(GoalChatError::NotFound("owner_scope_not_found"))
            }
        }
    }
}

/// 按租户 + id 读取聚合根；不存在 → 404；OwnerScope 当前不可用 → 同一 404
///（统一 `goal_chat_not_found`，不泄露是哪种失败）。principal 门 403 照常上抛。
pub async fn load_goal_chat(
    pool: &PgPool,
    acting: &ActingPrincipal<'_>,
    goal_chat_id: Uuid,
) -> Result<GoalChatRecord, GoalChatError> {
    let record: GoalChatRecord = sqlx::query_as(
        "SELECT id, owner_project_id, owner_product_id, status, goal_discussion_id AS current_subject_id, \
                collaboration_mode, revision, created_at, updated_at \
           FROM goal_chat.goal_chat WHERE tenant_id = $1 AND id = $2",
    )
    .bind(acting.tenant_id)
    .bind(goal_chat_id)
    .fetch_optional(pool)
    .await?
    .ok_or(GoalChatError::NotFound("goal_chat_not_found"))?;
    let scope = record.owner_scope();
    match ensure_scope_access(pool, acting, scope).await {
        Ok(()) => Ok(record),
        Err(GoalChatError::NotFound(_)) => Err(GoalChatError::NotFound("goal_chat_not_found")),
        Err(e) => Err(e),
    }
}

// ───────────────────────────────────────────── 创建（HCI-01；V0.2 §3.7 初始化事务）

#[derive(Debug, Deserialize)]
pub struct CreateGoalChatRequest {
    pub owner_scope: OwnerScope,
    /// 协作模式（DEV-TASK-168 §11.1；None/'single_lead' = 现状行为；
    /// 'member_team' = 多成员协作。非法值 → Validation）。
    #[serde(default)]
    pub collaboration_mode: Option<String>,
}

/// 原子创建 Goal-chat + MainConversation + Root Subject。
///
/// 单事务：预生成三个 id，先插聚合根（`current_subject_id` 暂指向未落行的
/// Root id，deferred FK 在提交时校验），再插唯一 MainConversation 与唯一
/// Root Subject。任一步失败全部回滚——不产生半成品工作空间。
pub async fn create_goal_chat(
    pool: &PgPool,
    acting: &ActingPrincipal<'_>,
    req: CreateGoalChatRequest,
) -> Result<GoalChatView, GoalChatError> {
    ensure_scope_access(pool, acting, req.owner_scope).await?;
    let collaboration_mode = match req.collaboration_mode.as_deref() {
        None | Some("single_lead") => "single_lead",
        Some("member_team") => "member_team",
        Some(_) => {
            return Err(GoalChatError::Validation("invalid_goal_chat_request"));
        }
    };
    let (owner_project_id, owner_product_id) = req.owner_scope.split();
    let gc_id = Uuid::new_v4();
    let conversation_id = Uuid::new_v4();
    let root_subject_id = Uuid::new_v4();

    let mut tx = pool.begin().await?;
    sqlx::query(
        "INSERT INTO goal_chat.goal_chat \
             (id, tenant_id, owner_project_id, owner_product_id, current_subject_id, \
              status, created_by, collaboration_mode) \
          VALUES ($1, $2, $3, $4, $5, 'active', $6, $7)",
    )
    .bind(gc_id)
    .bind(acting.tenant_id)
    .bind(owner_project_id)
    .bind(owner_product_id)
    .bind(root_subject_id)
    .bind(acting.principal_id)
    .bind(collaboration_mode)
    .execute(&mut *tx)
    .await?;
    sqlx::query(
        "INSERT INTO goal_chat.main_conversation (id, tenant_id, goal_chat_id) \
          VALUES ($1, $2, $3)",
    )
    .bind(conversation_id)
    .bind(acting.tenant_id)
    .bind(gc_id)
    .execute(&mut *tx)
    .await?;
    sqlx::query(
        "INSERT INTO goal_chat.subject (id, tenant_id, goal_chat_id, status) \
          VALUES ($1, $2, $3, 'active')",
    )
    .bind(root_subject_id)
    .bind(acting.tenant_id)
    .bind(gc_id)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;

    let record = sqlx::query_as::<
        _,
        (
            Uuid,
            Option<Uuid>,
            Option<Uuid>,
            String,
            Uuid,
            String,
            i64,
            chrono::DateTime<chrono::Utc>,
            chrono::DateTime<chrono::Utc>,
        ),
    >(
        "SELECT id, owner_project_id, owner_product_id, status, current_subject_id, \
                collaboration_mode, revision, created_at, updated_at \
           FROM goal_chat.goal_chat WHERE tenant_id = $1 AND id = $2",
    )
    .bind(acting.tenant_id)
    .bind(gc_id)
    .fetch_one(pool)
    .await?;
    Ok(GoalChatRecord {
        id: record.0,
        owner_project_id: record.1,
        owner_product_id: record.2,
        status: record.3,
        current_subject_id: record.4,
        collaboration_mode: record.5,
        revision: record.6,
        created_at: record.7,
        updated_at: record.8,
    }
    .view())
}

/// 一个 OwnerScope 内的 Goal-chat 列表（Alpha：updated_at DESC，固定截断）。
/// scope 本身不可访问 → 404（不泄露 scope 存在性）。
pub async fn list_goal_chats(
    pool: &PgPool,
    acting: &ActingPrincipal<'_>,
    scope: OwnerScope,
) -> Result<Vec<GoalChatView>, GoalChatError> {
    ensure_scope_access(pool, acting, scope).await?;
    let (owner_project_id, owner_product_id) = scope.split();
    let rows: Vec<GoalChatRecord> = sqlx::query_as(
        "SELECT id, owner_project_id, owner_product_id, status, current_subject_id, \
                collaboration_mode, revision, created_at, updated_at \
           FROM goal_chat.goal_chat \
          WHERE tenant_id = $1 AND owner_project_id IS NOT DISTINCT FROM $2 \
            AND owner_product_id IS NOT DISTINCT FROM $3 \
          ORDER BY updated_at DESC, id DESC LIMIT $4",
    )
    .bind(acting.tenant_id)
    .bind(owner_project_id)
    .bind(owner_product_id)
    .bind(LIST_CAP)
    .fetch_all(pool)
    .await?;
    Ok(rows.iter().map(GoalChatRecord::view).collect())
}

// ───────────────────────────────────────────── Subject（HCI-05/06）

#[derive(Debug, Clone, Serialize)]
pub struct SubjectListPage {
    pub items: Vec<SubjectView>,
}

pub async fn list_subjects(
    pool: &PgPool,
    acting: &ActingPrincipal<'_>,
    goal_chat_id: Uuid,
) -> Result<SubjectListPage, GoalChatError> {
    load_goal_chat(pool, acting, goal_chat_id).await?;
    let items: Vec<SubjectView> = sqlx::query_as(
        "SELECT id, parent_subject_id, fork_message_id, title, description, status, created_at \
           FROM goal_chat.subject WHERE tenant_id = $1 AND goal_chat_id = $2 \
          ORDER BY created_at, id",
    )
    .bind(acting.tenant_id)
    .bind(goal_chat_id)
    .fetch_all(pool)
    .await?;
    Ok(SubjectListPage { items })
}

#[derive(Debug, Deserialize)]
pub struct ForkSubjectRequest {
    pub parent_subject_id: Uuid,
    pub fork_message_id: Uuid,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
}

/// 从父 Subject 的某条**当时可见**消息派生子 Subject（HCI-06）。
///
/// DB 复合 FK 只保证 fork_message 同 Goal-chat；「在 Parent 当时可见 lineage 内」
/// 在本事务内用与读面相同的 lineage resolver 校验。派生不复制消息正文；
/// 不自动切换 current_subject（用户显式 select）。
pub async fn fork_subject(
    pool: &PgPool,
    acting: &ActingPrincipal<'_>,
    goal_chat_id: Uuid,
    req: ForkSubjectRequest,
) -> Result<SubjectView, GoalChatError> {
    let record = load_goal_chat(pool, acting, goal_chat_id).await?;
    if record.status != "active" {
        return Err(GoalChatError::Conflict("goal_chat_not_active"));
    }
    let mut tx = pool.begin().await?;
    // 锁序：GoalChat 行 → 子行。
    sqlx::query("SELECT id FROM goal_chat.goal_chat WHERE tenant_id = $1 AND id = $2 FOR UPDATE")
        .bind(acting.tenant_id)
        .bind(goal_chat_id)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or(GoalChatError::NotFound("goal_chat_not_found"))?;
    let parent: Option<Uuid> = sqlx::query_scalar(
        "SELECT id FROM goal_chat.subject WHERE tenant_id = $1 AND goal_chat_id = $2 AND id = $3",
    )
    .bind(acting.tenant_id)
    .bind(goal_chat_id)
    .bind(req.parent_subject_id)
    .fetch_optional(&mut *tx)
    .await?;
    if parent.is_none() {
        return Err(GoalChatError::Validation("parent_subject_not_found"));
    }
    let fork: Option<Uuid> = sqlx::query_scalar(
        "SELECT id FROM goal_chat.message WHERE tenant_id = $1 AND goal_chat_id = $2 AND id = $3",
    )
    .bind(acting.tenant_id)
    .bind(goal_chat_id)
    .bind(req.fork_message_id)
    .fetch_optional(&mut *tx)
    .await?;
    if fork.is_none() {
        return Err(GoalChatError::Validation("fork_message_not_found"));
    }
    if !message_visible_in_subject(
        &mut tx,
        acting.tenant_id,
        goal_chat_id,
        req.parent_subject_id,
        req.fork_message_id,
    )
    .await?
    {
        return Err(GoalChatError::Validation("fork_message_not_visible"));
    }
    let subject_id = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO goal_chat.subject \
             (id, tenant_id, goal_chat_id, parent_subject_id, fork_message_id, title, description, status) \
          VALUES ($1, $2, $3, $4, $5, $6, $7, 'active')",
    )
    .bind(subject_id)
    .bind(acting.tenant_id)
    .bind(goal_chat_id)
    .bind(req.parent_subject_id)
    .bind(req.fork_message_id)
    .bind(req.title)
    .bind(req.description)
    .execute(&mut *tx)
    .await?;
    let view: SubjectView = sqlx::query_as(
        "SELECT id, parent_subject_id, fork_message_id, title, description, status, created_at \
           FROM goal_chat.subject WHERE tenant_id = $1 AND goal_chat_id = $2 AND id = $3",
    )
    .bind(acting.tenant_id)
    .bind(goal_chat_id)
    .bind(subject_id)
    .fetch_one(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(view)
}

/// 用户显式切换当前 Subject（HCI-05）。目标必须同 Goal-chat 且 active；
/// 切换不改任何 Subject 的 Active/Inactive 状态（设计基线 §2.3）。
pub async fn select_subject(
    pool: &PgPool,
    acting: &ActingPrincipal<'_>,
    goal_chat_id: Uuid,
    subject_id: Uuid,
) -> Result<GoalChatView, GoalChatError> {
    let record = load_goal_chat(pool, acting, goal_chat_id).await?;
    if record.status != "active" {
        return Err(GoalChatError::Conflict("goal_chat_not_active"));
    }
    let mut tx = pool.begin().await?;
    sqlx::query("SELECT id FROM goal_chat.goal_chat WHERE tenant_id = $1 AND id = $2 FOR UPDATE")
        .bind(acting.tenant_id)
        .bind(goal_chat_id)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or(GoalChatError::NotFound("goal_chat_not_found"))?;
    let status: Option<String> = sqlx::query_scalar(
        "SELECT status FROM goal_chat.subject WHERE tenant_id = $1 AND goal_chat_id = $2 AND id = $3",
    )
    .bind(acting.tenant_id)
    .bind(goal_chat_id)
    .bind(subject_id)
    .fetch_optional(&mut *tx)
    .await?;
    match status.as_deref() {
        None => return Err(GoalChatError::Validation("subject_not_found")),
        Some("active") => {}
        Some(_) => return Err(GoalChatError::Conflict("subject_inactive")),
    }
    sqlx::query(
        "UPDATE goal_chat.goal_chat \
            SET current_subject_id = $3, revision = revision + 1, updated_at = now() \
          WHERE tenant_id = $1 AND id = $2",
    )
    .bind(acting.tenant_id)
    .bind(goal_chat_id)
    .bind(subject_id)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    load_goal_chat(pool, acting, goal_chat_id)
        .await
        .map(|r| r.view())
}

// ───────────────────────────────────────────── Subject 可见 lineage resolver

/// 递归 fork lineage 解析（HCI-06；读面与写面校验共用同一谓词）。
///
/// `chain` 每行 = (subject_id, 该 Subject 自身消息的可见上界 max_seq, 上溯边)：
/// 目标 Subject 上界为 NULL（自身消息全可见）；每条祖先边的上界 = 该边
/// fork_message 在祖先内的 sequence。祖先的祖先同样按其自身 fork 边截断。
/// 任何一条消息可见 ⇔ 它属于链上某 Subject 且 sequence ≤ 该 Subject 上界。
pub(crate) async fn message_visible_in_subject(
    conn: &mut sqlx::PgConnection,
    tenant_id: Uuid,
    goal_chat_id: Uuid,
    subject_id: Uuid,
    message_id: Uuid,
) -> Result<bool, GoalChatError> {
    let ok: Option<bool> = sqlx::query_scalar(
        "WITH RECURSIVE chain AS ( \
             SELECT s.id AS subject_id, NULL::bigint AS max_seq, \
                    s.parent_subject_id AS parent, s.fork_message_id AS fork_msg \
               FROM goal_chat.subject s \
              WHERE s.tenant_id = $1 AND s.goal_chat_id = $2 AND s.id = $3 \
             UNION ALL \
             SELECT p.id, \
                    (SELECT m.sequence FROM goal_chat.message m \
                      WHERE m.tenant_id = $1 AND m.goal_chat_id = $2 AND m.id = c.fork_msg), \
                    p.parent_subject_id, p.fork_message_id \
               FROM goal_chat.subject p \
               JOIN chain c ON p.id = c.parent AND p.tenant_id = $1 AND p.goal_chat_id = $2) \
          SELECT EXISTS ( \
              SELECT 1 FROM goal_chat.message m \
               JOIN chain c ON m.subject_id = c.subject_id \
              WHERE m.tenant_id = $1 AND m.goal_chat_id = $2 AND m.id = $4 \
                AND (c.max_seq IS NULL OR m.sequence <= c.max_seq))",
    )
    .bind(tenant_id)
    .bind(goal_chat_id)
    .bind(subject_id)
    .bind(message_id)
    .fetch_one(&mut *conn)
    .await?;
    Ok(ok.unwrap_or(false))
}

/// Subject 可见历史（分页在解析后的可见集上，S0 API 契约 §4.1）。
pub async fn list_subject_messages(
    pool: &PgPool,
    acting: &ActingPrincipal<'_>,
    goal_chat_id: Uuid,
    subject_id: Uuid,
    after_sequence: Option<i64>,
    limit: Option<i64>,
) -> Result<MessagesPage, GoalChatError> {
    load_goal_chat(pool, acting, goal_chat_id).await?;
    let exists: Option<bool> = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM goal_chat.subject \
              WHERE tenant_id = $1 AND goal_chat_id = $2 AND id = $3)",
    )
    .bind(acting.tenant_id)
    .bind(goal_chat_id)
    .bind(subject_id)
    .fetch_one(pool)
    .await?;
    if !exists.unwrap_or(false) {
        return Err(GoalChatError::NotFound("subject_not_found"));
    }
    let limit = limit
        .unwrap_or(DEFAULT_MESSAGE_PAGE)
        .clamp(1, MAX_MESSAGE_PAGE);
    let items = visible_history_rows(
        pool,
        acting.tenant_id,
        goal_chat_id,
        subject_id,
        after_sequence,
        limit,
        false,
    )
    .await?;
    let next_cursor = if items.len() as i64 == limit {
        items.last().map(|m| m.sequence)
    } else {
        None
    };
    Ok(MessagesPage { items, next_cursor })
}

/// Subject 可见历史解析（权威实现；读面 REST 与 Worker 编排共用同一 resolver
/// ——设计基线 §2.4「所有读取、LLM 上下文、执行恢复遵守同一服务端可见性规则」）。
/// 无授权检查：调用方必须先完成自身入口的授权（REST 入口 / Worker fencing）。
///
/// `latest_window`（T0-2 / P0-2）：`false` = REST 游标分页语义（升序取
/// after_sequence 之后最早 N 条，首屏从最早开始）；`true` = 编排上下文窗口
/// （取可见集**最近** N 条，升序输出）——修复此前 `ORDER BY ASC LIMIT` 取到
/// 「最早 40 条」、>40 条时触发消息被截掉的缺陷。可见 lineage 判定两条路径
/// 完全一致，仅取数方向不同。
pub(crate) async fn visible_history_rows(
    pool: &PgPool,
    tenant_id: Uuid,
    goal_chat_id: Uuid,
    subject_id: Uuid,
    after_sequence: Option<i64>,
    limit: i64,
    latest_window: bool,
) -> Result<Vec<MessageView>, GoalChatError> {
    let order_direction = if latest_window { "DESC" } else { "ASC" };
    let inner = format!(
        "WITH RECURSIVE chain AS ( \
             SELECT s.id AS subject_id, NULL::bigint AS max_seq, \
                    s.parent_subject_id AS parent, s.fork_message_id AS fork_msg \
               FROM goal_chat.subject s \
              WHERE s.tenant_id = $1 AND s.goal_chat_id = $2 AND s.id = $3 \
             UNION ALL \
             SELECT p.id, \
                    (SELECT m.sequence FROM goal_chat.message m \
                      WHERE m.tenant_id = $1 AND m.goal_chat_id = $2 AND m.id = c.fork_msg), \
                    p.parent_subject_id, p.fork_message_id \
               FROM goal_chat.subject p \
               JOIN chain c ON p.id = c.parent AND p.tenant_id = $1 AND p.goal_chat_id = $2) \
          SELECT m.id, m.sequence, m.subject_id, m.speaker, m.message_kind, m.content, \
                 m.metadata, m.attachments, m.actor_principal_id, m.created_at \
            FROM goal_chat.message m \
            JOIN chain c ON m.subject_id = c.subject_id \
           WHERE m.tenant_id = $1 AND m.goal_chat_id = $2 \
             AND (c.max_seq IS NULL OR m.sequence <= c.max_seq) \
             AND ($4::bigint IS NULL OR m.sequence > $4) \
           ORDER BY m.sequence {order_direction} LIMIT $5"
    );
    let sql = if latest_window {
        format!("SELECT * FROM ({inner}) t ORDER BY t.sequence ASC")
    } else {
        inner
    };
    sqlx::query_as(&sql)
        .bind(tenant_id)
        .bind(goal_chat_id)
        .bind(subject_id)
        .bind(after_sequence)
        .bind(limit)
        .fetch_all(pool)
        .await
        .map_err(Into::into)
}

// ───────────────────────────────────────────── 消息提交（HCI-07/08；V0.2 §3.4）

fn default_metadata() -> serde_json::Value {
    serde_json::json!({})
}

fn default_attachments() -> serde_json::Value {
    serde_json::json!([])
}

#[derive(Debug, Deserialize)]
pub struct AppendMessageRequest {
    pub subject_id: Uuid,
    /// 同一逻辑提交的网络重试必须逐字节复用。
    pub client_submission_id: Uuid,
    pub content: String,
    /// 缺省 = 空 object（缺省 Null 会被形状校验拒绝，不是合法缺省）。
    #[serde(default = "default_metadata")]
    pub metadata: serde_json::Value,
    /// 缺省 = 空 array。
    #[serde(default = "default_attachments")]
    pub attachments: serde_json::Value,
}

#[derive(Debug, sqlx::FromRow)]
struct MessageRow {
    id: Uuid,
    sequence: i64,
    subject_id: Uuid,
    speaker: String,
    message_kind: String,
    content: String,
    metadata: serde_json::Value,
    attachments: serde_json::Value,
    actor_principal_id: Option<Uuid>,
    created_at: chrono::DateTime<chrono::Utc>,
    request_payload_fingerprint: Vec<u8>,
    execution_id: Option<Uuid>,
    execution_status: Option<String>,
    execution_attempt_count: Option<i32>,
    execution_created_at: Option<chrono::DateTime<chrono::Utc>>,
    execution_updated_at: Option<chrono::DateTime<chrono::Utc>>,
}

impl MessageRow {
    fn view(&self) -> MessageView {
        MessageView {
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
        }
    }

    fn execution_view(&self) -> Option<ExecutionView> {
        Some(ExecutionView {
            id: self.execution_id?,
            status: self.execution_status.clone()?,
            attempt_count: self.execution_attempt_count?,
            created_at: self.execution_created_at?,
            updated_at: self.execution_updated_at?,
        })
    }
}

/// 追加用户消息 + 唯一 queued Execution（原子；S0 V0.3 §3.4 六步事务）。
///
/// - 幂等重放：同 client_submission_id 且 actor/subject/kind/fingerprint 完全
///   一致 → 返回原 Message + 原 Execution（`replay=true`），不占新 sequence；
/// - 绑定不一致 → Conflict，不覆盖原记录；
/// - 非 replay 提交时该 Subject 已有 queued/running Execution → Conflict
///   （同 Subject 串行交互，HCI-01/S0 §3）；
/// - sequence 由持锁事务原子分配；Message 与 Execution 同事务提交。
pub async fn append_user_message(
    pool: &PgPool,
    acting: &ActingPrincipal<'_>,
    goal_chat_id: Uuid,
    req: AppendMessageRequest,
) -> Result<AppendOutcome, GoalChatError> {
    if req.content.is_empty() {
        return Err(GoalChatError::Validation("content_required"));
    }
    if req.content.len() > MAX_CONTENT_BYTES {
        return Err(GoalChatError::Validation("content_too_long"));
    }
    if !req.metadata.is_object() {
        return Err(GoalChatError::Validation("metadata_must_be_object"));
    }
    if !req.attachments.is_array() {
        return Err(GoalChatError::Validation("attachments_must_be_array"));
    }
    if !req.attachments.as_array().is_some_and(|a| a.is_empty()) {
        // Alpha S1：附件引用校验依赖制品域接线，未开放前拒绝非空附件
        //（指纹 envelope 结构已含 attachments 字段，S0 V0.3 §2 不变）。
        return Err(GoalChatError::Validation("attachments_not_supported_yet"));
    }

    let record = load_goal_chat(pool, acting, goal_chat_id).await?;
    if record.status != "active" {
        return Err(GoalChatError::Conflict("goal_chat_not_active"));
    }
    if req.subject_id != record.current_subject_id {
        return Err(GoalChatError::Validation("subject_not_current"));
    }
    let conversation_id: Uuid = sqlx::query_scalar(
        "SELECT id FROM goal_chat.main_conversation WHERE tenant_id = $1 AND goal_chat_id = $2",
    )
    .bind(acting.tenant_id)
    .bind(goal_chat_id)
    .fetch_optional(pool)
    .await?
    .ok_or(GoalChatError::NotFound("goal_chat_not_found"))?;

    let fingerprint = submit_fingerprint(&SubmitFingerprintInput {
        tenant_id: acting.tenant_id,
        goal_chat_id,
        conversation_id,
        subject_id: req.subject_id,
        actor_principal_id: acting.principal_id,
        content: &req.content,
        metadata: &req.metadata,
        attachments: &req.attachments,
    })
    .map_err(|e| match e {
        FingerprintError::MetadataNotObject => GoalChatError::Validation("metadata_must_be_object"),
        FingerprintError::AttachmentsNotArray => {
            GoalChatError::Validation("attachments_must_be_array")
        }
        FingerprintError::UnsupportedNumber => {
            GoalChatError::Validation("metadata_number_out_of_safe_range")
        }
        FingerprintError::Canonicalization => GoalChatError::Conflict("goal_chat_conflict"),
    })?;

    let mut tx = pool.begin().await?;
    // 锁序：GoalChat 行 → MainConversation 行。锁内复验生命周期与当前 Subject
    //（预检与锁之间可能被并发切换/终态化）。
    let locked: Option<(String, Uuid)> = sqlx::query_as(
        "SELECT status, current_subject_id FROM goal_chat.goal_chat \
          WHERE tenant_id = $1 AND id = $2 FOR UPDATE",
    )
    .bind(acting.tenant_id)
    .bind(goal_chat_id)
    .fetch_optional(&mut *tx)
    .await?;
    let (status, current_subject) = locked.ok_or(GoalChatError::NotFound("goal_chat_not_found"))?;
    if status != "active" {
        return Err(GoalChatError::Conflict("goal_chat_not_active"));
    }
    if req.subject_id != current_subject {
        return Err(GoalChatError::Validation("subject_not_current"));
    }
    sqlx::query(
        "SELECT id FROM goal_chat.main_conversation \
          WHERE tenant_id = $1 AND goal_chat_id = $2 FOR UPDATE",
    )
    .bind(acting.tenant_id)
    .bind(goal_chat_id)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or(GoalChatError::NotFound("goal_chat_not_found"))?;

    // ① 幂等查找（部分唯一索引 (tenant, conversation, client_submission_id) WHERE kind='user'）。
    let existing: Option<MessageRow> = sqlx::query_as(
        "SELECT m.id, m.sequence, m.subject_id, m.speaker, m.message_kind, m.content, \
                m.metadata, m.attachments, m.actor_principal_id, m.created_at, \
                m.request_payload_fingerprint, \
                e.id AS execution_id, e.status AS execution_status, \
                e.attempt_count AS execution_attempt_count, \
                e.created_at AS execution_created_at, e.updated_at AS execution_updated_at \
           FROM goal_chat.message m \
           LEFT JOIN goal_chat.execution e \
             ON e.tenant_id = m.tenant_id AND e.goal_chat_id = m.goal_chat_id \
            AND e.source_message_id = m.id \
          WHERE m.tenant_id = $1 AND m.conversation_id = $2 \
            AND m.client_submission_id = $3 AND m.message_kind = 'user'",
    )
    .bind(acting.tenant_id)
    .bind(conversation_id)
    .bind(req.client_submission_id)
    .fetch_optional(&mut *tx)
    .await?;
    if let Some(row) = existing {
        // 重放比对（S0 V0.3 §2）：tenant/conversation/submission key 已由查询锁定，
        // 逐字段验证 actor、subject、kind 与 fingerprint；fingerprint 不替代 actor
        // 的显式比较。行态指纹缺失 = 完整性故障，fail closed。
        let replay = row.actor_principal_id == Some(acting.principal_id)
            && row.subject_id == req.subject_id
            && row.speaker == "user"
            && row.request_payload_fingerprint == fingerprint;
        if !replay {
            return Err(GoalChatError::Conflict("goal_chat_conflict"));
        }
        let execution = row
            .execution_view()
            // 已有 Message 却缺 Execution = 持久化完整性故障，fail closed（V0.2 §3.4）。
            .ok_or(GoalChatError::Conflict("goal_chat_integrity_violation"))?;
        let message = row.view();
        return Ok(AppendOutcome {
            message,
            execution,
            replay: true,
        });
    }

    // ② 同 Subject 串行：已有 queued/running Execution 的非重放提交拒绝。
    let active: Option<bool> = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM goal_chat.execution \
              WHERE tenant_id = $1 AND goal_chat_id = $2 AND source_subject_id = $3 \
                AND status IN ('queued', 'running'))",
    )
    .bind(acting.tenant_id)
    .bind(goal_chat_id)
    .bind(req.subject_id)
    .fetch_one(&mut *tx)
    .await?;
    if active.unwrap_or(false) {
        return Err(GoalChatError::Conflict("goal_chat_conflict"));
    }

    // ③ 原子分配 sequence。
    let sequence: i64 = sqlx::query_scalar(
        "UPDATE goal_chat.main_conversation \
            SET next_sequence = next_sequence + 1 \
          WHERE tenant_id = $1 AND id = $2 RETURNING next_sequence",
    )
    .bind(acting.tenant_id)
    .bind(conversation_id)
    .fetch_one(&mut *tx)
    .await?;

    // ④ 插入 user Message 与唯一 queued Execution（同事务；任一步失败回滚）。
    let message_id = Uuid::new_v4();
    let execution_id = Uuid::new_v4();
    let created_at: chrono::DateTime<chrono::Utc> = sqlx::query_scalar(
        "INSERT INTO goal_chat.message \
             (id, tenant_id, goal_chat_id, conversation_id, subject_id, sequence, \
              speaker, message_kind, content, metadata, attachments, \
              actor_principal_id, client_submission_id, request_payload_fingerprint) \
          VALUES ($1, $2, $3, $4, $5, $6, 'user', 'user', $7, $8, $9, $10, $11, $12) \
          RETURNING created_at",
    )
    .bind(message_id)
    .bind(acting.tenant_id)
    .bind(goal_chat_id)
    .bind(conversation_id)
    .bind(req.subject_id)
    .bind(sequence)
    .bind(&req.content)
    .bind(&req.metadata)
    .bind(&req.attachments)
    .bind(acting.principal_id)
    .bind(req.client_submission_id)
    .bind(&fingerprint[..])
    .fetch_one(&mut *tx)
    .await?;
    let (exec_created, exec_updated): (
        chrono::DateTime<chrono::Utc>,
        chrono::DateTime<chrono::Utc>,
    ) = sqlx::query_as(
        "INSERT INTO goal_chat.execution \
             (id, tenant_id, goal_chat_id, conversation_id, source_subject_id, \
              source_message_id, source_message_kind, status) \
          VALUES ($1, $2, $3, $4, $5, $6, 'user', 'queued') \
          RETURNING created_at, updated_at",
    )
    .bind(execution_id)
    .bind(acting.tenant_id)
    .bind(goal_chat_id)
    .bind(conversation_id)
    .bind(req.subject_id)
    .bind(message_id)
    .fetch_one(&mut *tx)
    .await?;
    tx.commit().await?;

    Ok(AppendOutcome {
        message: MessageView {
            id: message_id,
            sequence,
            subject_id: req.subject_id,
            speaker: "user".to_string(),
            message_kind: "user".to_string(),
            content: req.content,
            metadata: req.metadata,
            attachments: req.attachments,
            actor_principal_id: Some(acting.principal_id),
            created_at,
        },
        execution: ExecutionView {
            id: execution_id,
            status: "queued".to_string(),
            attempt_count: 0,
            created_at: exec_created,
            updated_at: exec_updated,
        },
        replay: false,
    })
}
