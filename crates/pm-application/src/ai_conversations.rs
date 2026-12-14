//! Platform 内最小对话存储（V2 D-4=A，裁决 2026-11-08）。
//!
//! 边界（裁决 §〇）：
//!
//! - **最小对话记忆**——承载 AI PM 对话记忆，**不是** Work Session（稿 §8 挂账）；
//!   结构化交互（task_interaction 链）不动。
//! - 消息只存储：assistant / system 消息的生产者是后续 AI 链批次；本模块对
//!   role 只做词表校验（`user` / `assistant` / `system`），REST 侧只允许 `user`。
//! - 无 outbox / 无审计：对话行不进事件链，也不写治理审计。
//! - 属主隔离：**写路径**按 `principal_id` 隔离，跨属主写入一律
//!   [`ConversationError::NotFound`]（防探测）。读路径自 PDO-03C 起放宽为
//!   同 Product 一跳 scope 共享（见 [`crate::conversation_sharing`]），共享
//!   读取不等于共享写入。

use chrono::{DateTime, Utc};
use sqlx::PgPool;
use sqlx::Row;
use uuid::Uuid;

use crate::secret_gate;

/// 消息角色词表（`ai.conversation_message.role` CHECK 同源）。
pub const MESSAGE_ROLES: [&str; 3] = ["user", "assistant", "system"];

/// 默认消息页大小（`list_messages` 未传 limit 时）。
pub const DEFAULT_MESSAGE_LIMIT: i64 = 200;
/// 消息单页上限。
pub const MAX_MESSAGE_LIMIT: i64 = 500;
/// 会话列表上限（updated_at DESC 截断）。
pub const CONVERSATION_LIST_LIMIT: i64 = 100;
/// 标题长度上限。
pub const MAX_TITLE_CHARS: usize = 500;
/// 单条消息内容长度上限。
pub const MAX_CONTENT_CHARS: usize = 100_000;

/// 上下文锚点白名单键（与 0003 迁移 CHECK 同源）。
///
/// 锚点是**只读投影快照**：只记「这个线程当时对着哪个项目/仓库说话」，
/// 不含凭据、指令或可执行内容——注入内容一律由服务端按锚点重新投影
/// （整合计划 Batch 3A），锚点本身只是定位。
pub const CONTEXT_ANCHOR_KEYS: [&str; 5] = [
    "project_id",
    "project_name",
    "repository_name",
    "default_branch",
    "repository_role",
];

/// 锚点单字段长度上限（防超长注入）。
pub const MAX_ANCHOR_FIELD_CHARS: usize = 255;

/// 线程级上下文锚点（建会话时定格，消息级不收）。
///
/// 粒度见整合计划 D-IC-1：一线程一上下文；消息级锚点会让人为每条消息
/// 伪造上下文且每条可漂移。
///
/// **未知字段一律拒绝**（`deny_unknown_fields`）：锚点是白名单结构，
/// 静默忽略未知键等于开了后门——调用方可塞入任意内容而不被察觉。
/// 与 0003 迁移的白名单 CHECK 同源，双层把关。
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ContextAnchor {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repository_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_branch: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repository_role: Option<String>,
}

impl ContextAnchor {
    /// 空锚点（无任何有效字段）→ 不落库。
    pub fn is_empty(&self) -> bool {
        self.project_id.is_none()
            && self.project_name.is_none()
            && self.repository_name.is_none()
            && self.default_branch.is_none()
            && self.repository_role.is_none()
    }

    /// 校验：project_id 须与目标项目一致；各字段长度受限。
    pub fn validate(&self, project_id: Uuid) -> Result<(), ConversationError> {
        if let Some(raw) = self.project_id.as_deref() {
            let parsed = Uuid::parse_str(raw).map_err(|_| {
                ConversationError::Validation("context.project_id must be a uuid".to_string())
            })?;
            if parsed != project_id {
                return Err(ConversationError::Validation(
                    "context.project_id must match the target project".to_string(),
                ));
            }
        }
        for (key, value) in [
            ("project_name", &self.project_name),
            ("repository_name", &self.repository_name),
            ("default_branch", &self.default_branch),
            ("repository_role", &self.repository_role),
        ] {
            if let Some(text) = value {
                if text.trim().chars().count() > MAX_ANCHOR_FIELD_CHARS {
                    return Err(ConversationError::Validation(format!(
                        "context.{key} must be at most {MAX_ANCHOR_FIELD_CHARS} characters"
                    )));
                }
            }
        }
        Ok(())
    }

    /// 落库形态（JSONB 对象；空锚点 → None）。
    pub fn to_json(&self) -> Option<serde_json::Value> {
        if self.is_empty() {
            return None;
        }
        let mut map = serde_json::Map::new();
        for (key, value) in [
            ("project_id", &self.project_id),
            ("project_name", &self.project_name),
            ("repository_name", &self.repository_name),
            ("default_branch", &self.default_branch),
            ("repository_role", &self.repository_role),
        ] {
            if let Some(text) = value {
                let trimmed = text.trim();
                if !trimmed.is_empty() {
                    map.insert(
                        key.to_string(),
                        serde_json::Value::String(trimmed.to_string()),
                    );
                }
            }
        }
        if map.is_empty() {
            None
        } else {
            Some(serde_json::Value::Object(map))
        }
    }

    /// 从库里读回（NULL / 非对象 → None）。
    pub fn from_json(value: Option<serde_json::Value>) -> Option<Self> {
        let obj = value?;
        let obj = obj.as_object()?;
        let get = |key: &str| {
            obj.get(key)
                .and_then(serde_json::Value::as_str)
                .map(str::to_string)
        };
        let anchor = Self {
            project_id: get("project_id"),
            project_name: get("project_name"),
            repository_name: get("repository_name"),
            default_branch: get("default_branch"),
            repository_role: get("repository_role"),
        };
        if anchor.is_empty() {
            None
        } else {
            Some(anchor)
        }
    }
}

/// 会话视图（REST 直接序列化）。
#[derive(Debug, Clone, serde::Serialize)]
pub struct ConversationView {
    pub id: Uuid,
    pub tenant_id: Uuid,
    pub project_id: Uuid,
    pub principal_id: Uuid,
    pub title: String,
    pub status: String,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub last_message_at: Option<DateTime<Utc>>,
    /// DK-A（0065）：线程最近一次升级指向的访谈会话；NULL = 纯 chat 线程。
    pub discovery_session_id: Option<Uuid>,
    /// Batch 2（0003）：线程级上下文锚点；NULL = 无锚点。
    pub context_anchor: Option<ContextAnchor>,
}

/// 消息视图（REST 直接序列化）。
///
/// PDO-03C：共享读取要求每条消息携带完整溯源——来源 Project 与原始作者
/// （会话属主）随视图返回，写入路径（[`insert_message_in`]）单点填充。
#[derive(Debug, Clone, serde::Serialize)]
pub struct MessageView {
    pub id: Uuid,
    pub conversation_id: Uuid,
    /// 来源 Project（会话所属项目；跨 Project 共享读取时不被抹掉）。
    pub source_project_id: Uuid,
    /// 原始作者 principal（会话属主；共享读取时保留，不归并为读者）。
    pub author_principal_id: Uuid,
    pub role: String,
    pub content: String,
    pub content_type: String,
    pub metadata: serde_json::Value,
    pub created_at: DateTime<Utc>,
}

/// 对话域失败。
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ConversationError {
    /// 会话不存在 / 跨属主 / 跨项目 / scope 外（**上层映射 404**，不泄露存在性）。
    #[error("conversation not found")]
    NotFound,
    /// 校验失败。
    #[error("{0}")]
    Validation(String),
    /// PDO-03C Secret Gate 拒绝（错误文本只含分类码与偏移，不含命中原文）。
    #[error("message rejected by secret gate: {0}")]
    SecretRejected(String),
    /// 数据库错误。
    #[error("database error: {0}")]
    Db(String),
}

/// ingress 门禁（PDO-03C）：`user` 消息命中即拒绝（不落库、不分类）；
/// `assistant` / `system` 消息先遮蔽再落库（内部链路的防御纵深——模型输出
/// 复述秘密也不得进入存储）。
fn gate_persisted_content(role: &str, content: &str) -> Result<String, ConversationError> {
    if role == "user" {
        secret_gate::reject(content)
            .map_err(|e| ConversationError::SecretRejected(e.to_string()))?;
        Ok(content.to_string())
    } else {
        Ok(secret_gate::redact(content))
    }
}

/// 建会话（属主 = 调用 principal；标题缺省空串）。
///
/// **上下文锚点**（Batch 2，0003）：建会话时一次性定格，消息级不收
/// （D-IC-1）。锚点校验失败 → [`ConversationError::Validation`]（400）。
pub async fn create_conversation(
    pool: &PgPool,
    tenant_id: Uuid,
    project_id: Uuid,
    principal_id: Uuid,
    title: &str,
    context: Option<&ContextAnchor>,
) -> Result<ConversationView, ConversationError> {
    let title = title.trim();
    // PDO-03C Secret Gate：标题是用户可控文本且会随会话视图 / 交接摘要外发。
    secret_gate::reject(title).map_err(|e| ConversationError::SecretRejected(e.to_string()))?;
    if title.chars().count() > MAX_TITLE_CHARS {
        return Err(ConversationError::Validation(format!(
            "title must be at most {MAX_TITLE_CHARS} characters"
        )));
    }
    let anchor_json = match context {
        Some(anchor) => {
            anchor.validate(project_id)?;
            validate_anchor_repository(pool, tenant_id, project_id, anchor).await?;
            anchor.to_json()
        }
        None => None,
    };
    let row = sqlx::query(
        "INSERT INTO ai.conversation (tenant_id, project_id, principal_id, title, context_anchor) \
         VALUES ($1, $2, $3, $4, $5) RETURNING id",
    )
    .bind(tenant_id)
    .bind(project_id)
    .bind(principal_id)
    .bind(title)
    .bind(anchor_json)
    .fetch_one(pool)
    .await
    .map_err(db)?;
    let id: Uuid = row.get("id");
    fetch_conversation(pool, tenant_id, project_id, principal_id, id)
        .await?
        .ok_or(ConversationError::NotFound)
}

/// 锚点仓库真实性校验（Batch 2 验收 A-5）。
///
/// 锚点里的仓库名/分支必须是**本项目真实存在**的仓库与分支——否则前端
/// 可伪造任意上下文（白名单校验只管形态，不管事实）。仓库不存在 → 400；
/// 分支不属于该仓库 → 400。
///
/// 仓库名缺省时不做仓库校验（锚点只声明项目级上下文是合法用法）。
async fn validate_anchor_repository(
    pool: &PgPool,
    tenant_id: Uuid,
    project_id: Uuid,
    anchor: &ContextAnchor,
) -> Result<(), ConversationError> {
    let repo_name = match anchor.repository_name.as_deref() {
        Some(name) if !name.trim().is_empty() => name.trim(),
        _ => return Ok(()),
    };
    let row = sqlx::query(
        "SELECT default_branch FROM integration.project_repository \
         WHERE tenant_id = $1 AND project_id = $2 AND name = $3 \
         LIMIT 1",
    )
    .bind(tenant_id)
    .bind(project_id)
    .bind(repo_name)
    .fetch_optional(pool)
    .await
    .map_err(db)?;
    let default_branch: Option<String> = match row {
        Some(row) => row.get("default_branch"),
        None => {
            return Err(ConversationError::Validation(
                "context.repository_name must exist in the target project".to_string(),
            ))
        }
    };
    if let Some(branch) = anchor.default_branch.as_deref() {
        let branch = branch.trim();
        if !branch.is_empty() {
            match default_branch.as_deref() {
                Some(default) if default == branch => {}
                _ => {
                    return Err(ConversationError::Validation(
                        "context.default_branch must match the repository default branch"
                            .to_string(),
                    ))
                }
            }
        }
    }
    Ok(())
}

/// 追加一条消息（同事务刷新会话 `updated_at` / `last_message_at`）。
///
/// role 词表见 [`MESSAGE_ROLES`]；REST 侧只允许 `user`（assistant / system
/// 留给内部 AI 链）。`metadata` 为观测面（assistant 回复写 model/latency），
/// REST 侧传 `{}`。会话不存在 / 跨属主 / 跨项目 → [`ConversationError::NotFound`]。
#[allow(clippy::too_many_arguments)]
pub async fn append_message(
    pool: &PgPool,
    tenant_id: Uuid,
    project_id: Uuid,
    principal_id: Uuid,
    conversation_id: Uuid,
    role: &str,
    content: &str,
    content_type: &str,
    metadata: serde_json::Value,
) -> Result<MessageView, ConversationError> {
    if !MESSAGE_ROLES.contains(&role) {
        return Err(ConversationError::Validation(format!(
            "role must be one of {}",
            MESSAGE_ROLES.join("/")
        )));
    }
    let content_type = content_type.trim();
    validate_content(content, content_type)?;
    // PDO-03C Secret Gate（强制执行位置 ②）：底层持久化入口同样强制——内部
    // 调用方（回复 worker 等）绕过 router 也绕不过这里。
    let content = gate_persisted_content(role, content)?;

    let mut tx = pool.begin().await.map_err(db)?;
    // 属主锁：同一行串行化，跨属主 / 跨项目 / 不存在统一 NotFound（防探测）。
    let owned = sqlx::query(
        "SELECT id FROM ai.conversation \
         WHERE id = $1 AND tenant_id = $2 AND project_id = $3 AND principal_id = $4 \
         FOR UPDATE",
    )
    .bind(conversation_id)
    .bind(tenant_id)
    .bind(project_id)
    .bind(principal_id)
    .fetch_optional(&mut *tx)
    .await
    .map_err(db)?;
    if owned.is_none() {
        return Err(ConversationError::NotFound);
    }

    let message = insert_message_in(
        &mut tx,
        project_id,
        principal_id,
        conversation_id,
        role,
        &content,
        content_type,
        metadata,
    )
    .await?;
    tx.commit().await.map_err(db)?;
    Ok(message)
}

/// 内容校验（[`append_message`] 与 DK-A 载体判定 `conversation_router` 同一口径）。
pub(crate) fn validate_content(content: &str, content_type: &str) -> Result<(), ConversationError> {
    if content_type.is_empty() {
        return Err(ConversationError::Validation(
            "content_type must not be empty".into(),
        ));
    }
    if content.trim().is_empty() {
        return Err(ConversationError::Validation(
            "content must not be empty".into(),
        ));
    }
    if content.chars().count() > MAX_CONTENT_CHARS {
        return Err(ConversationError::Validation(format!(
            "content must be at most {MAX_CONTENT_CHARS} characters"
        )));
    }
    Ok(())
}

/// 事务内落一条消息并刷新会话 `updated_at` / `last_message_at`（单点 INSERT）。
///
/// 前置：调用方已在同事务内对会话行 `FOR UPDATE` 并完成属主校验、内容校验
/// 与 Secret Gate（[`append_message`] 与 DK-A `conversation_router` 共用）。
#[allow(clippy::too_many_arguments)]
pub(crate) async fn insert_message_in(
    conn: &mut sqlx::PgConnection,
    source_project_id: Uuid,
    author_principal_id: Uuid,
    conversation_id: Uuid,
    role: &str,
    content: &str,
    content_type: &str,
    metadata: serde_json::Value,
) -> Result<MessageView, ConversationError> {
    // now() 在 Postgres 里是事务时间戳：消息 created_at 与会话刷新值同源。
    // Persist only the safe metadata projection; internal callers must not be able
    // to store credentials in the observation envelope.
    let metadata = secret_gate::redact_json(&metadata);
    let row = sqlx::query(
        "INSERT INTO ai.conversation_message \
             (conversation_id, role, content, content_type, metadata) \
         VALUES ($1, $2, $3, $4, $5) \
         RETURNING id, conversation_id, role, content, content_type, metadata, created_at",
    )
    .bind(conversation_id)
    .bind(role)
    .bind(content)
    .bind(content_type)
    .bind(metadata)
    .fetch_one(&mut *conn)
    .await
    .map_err(db)?;
    sqlx::query(
        "UPDATE ai.conversation \
         SET updated_at = now(), last_message_at = now() \
         WHERE id = $1",
    )
    .bind(conversation_id)
    .execute(&mut *conn)
    .await
    .map_err(db)?;
    Ok(message_from_row(
        &row,
        source_project_id,
        author_principal_id,
    ))
}

/// 按 `(tenant, conversation_id)` 取会话行（**不带**属主/项目边界）。
///
/// PDO-03C 共享读取的定位原语：授权（同 Product scope 成员资格）由
/// [`crate::conversation_sharing`] 在读取前完成；本函数只回答「该租户下
/// 是否存在此会话」这一事实。跨租户 id → None（防探测同口径）。
pub(crate) async fn fetch_conversation_by_tenant(
    pool: &PgPool,
    tenant_id: Uuid,
    conversation_id: Uuid,
) -> Result<Option<ConversationView>, ConversationError> {
    let rows = sqlx::query(
        "SELECT id, tenant_id, project_id, principal_id, title, status, \
                created_at, updated_at, last_message_at, discovery_session_id, \
                context_anchor \
         FROM ai.conversation \
         WHERE id = $1 AND tenant_id = $2",
    )
    .bind(conversation_id)
    .bind(tenant_id)
    .fetch_all(pool)
    .await
    .map_err(db)?;
    Ok(rows.into_iter().next().map(conversation_from_row))
}

/// 列出会话内消息（`created_at, id` ASC；`limit` 缺省
/// [`DEFAULT_MESSAGE_LIMIT`]，截到 [`MAX_MESSAGE_LIMIT`]）。
///
/// **PDO-03C Secret Gate（egress）**：返回前逐条遮蔽——存量污染行
/// （ingress 门禁上线前的历史数据）不得经读取面外泄。溯源字段
/// （来源 Project / 作者）取自会话行，单点填充。
///
/// 双向 keyset 游标：
/// - `before`：向后翻页，只取 `created_at < before`；
/// - `after`（+ 可选 `after_id`）：向前取增量，取
///   `created_at > after OR (created_at = after AND id > after_id)`；
///   不给 `after_id` 时退化为严格 `created_at > after`。
///   `after_id` 是同微秒消息的稳定决胜键（id 随机，但排序确定性由本函数
///   的 `created_at, id` 双键保证），只给 `after_id` 不给 `after` 是无效
///   组合；`before` 与 `after` 同时给出互斥 400（Validation）。
///
/// Batch G：`after` 组合是前端增量轮询的游标（清偿「>500 条新尾部不可达」）。
///
/// Batch H `latest`（首屏「最新窗口」）：true 时按 `(created_at, id)` DESC
/// 取 `limit` 行（即**最新**的 limit 条）再反转为 ASC 返回。**从简裁决**：
/// `latest` 与 `before` / `after` 任一同给一律 400；`latest` 缺省 false。
#[allow(clippy::too_many_arguments)]
pub(crate) async fn load_messages(
    pool: &PgPool,
    conversation: &ConversationView,
    before: Option<DateTime<Utc>>,
    after: Option<DateTime<Utc>>,
    after_id: Option<Uuid>,
    limit: Option<i64>,
    latest: bool,
) -> Result<Vec<MessageView>, ConversationError> {
    if before.is_some() && after.is_some() {
        return Err(ConversationError::Validation(
            "before and after cursors are mutually exclusive".into(),
        ));
    }
    if after_id.is_some() && after.is_none() {
        return Err(ConversationError::Validation(
            "after_id requires the after cursor".into(),
        ));
    }
    // Batch H 从简：latest 与 keyset 游标互斥（组合语义无用例，不做）。
    if latest && (before.is_some() || after.is_some()) {
        return Err(ConversationError::Validation(
            "latest cannot be combined with before/after cursors".into(),
        ));
    }
    let limit = limit
        .unwrap_or(DEFAULT_MESSAGE_LIMIT)
        .clamp(1, MAX_MESSAGE_LIMIT);
    let conversation_id = conversation.id;

    let rows = if latest {
        // 最新窗口：DESC 取 limit 行再按双键 ASC 反转返回（SQL 内完成，
        // 返回顺序与默认分支一致）。
        sqlx::query(
            "SELECT id, conversation_id, role, content, content_type, metadata, created_at \
             FROM ( \
                 SELECT id, conversation_id, role, content, content_type, metadata, created_at \
                 FROM ai.conversation_message \
                 WHERE conversation_id = $1 \
                 ORDER BY created_at DESC, id DESC \
                 LIMIT $2 \
             ) latest_window \
             ORDER BY created_at ASC, id ASC",
        )
        .bind(conversation_id)
        .bind(limit)
        .fetch_all(pool)
        .await
        .map_err(db)?
    } else {
        sqlx::query(
            "SELECT id, conversation_id, role, content, content_type, metadata, created_at \
             FROM ai.conversation_message \
             WHERE conversation_id = $1 \
               AND ($2::timestamptz IS NULL OR created_at < $2) \
               AND ($3::timestamptz IS NULL OR created_at > $3 \
                    OR (created_at = $3 AND $4::uuid IS NOT NULL AND id > $4)) \
             ORDER BY created_at ASC, id ASC \
             LIMIT $5",
        )
        .bind(conversation_id)
        .bind(before)
        .bind(after)
        .bind(after_id)
        .bind(limit)
        .fetch_all(pool)
        .await
        .map_err(db)?
    };
    Ok(rows
        .iter()
        .map(|row| {
            let mut view =
                message_from_row(row, conversation.project_id, conversation.principal_id);
            // PDO-03C egress 遮蔽（含存量污染行）。
            view.content = secret_gate::redact(&view.content);
            view
        })
        .collect())
}

/// 取一行会话（带属主边界）。
async fn fetch_conversation(
    pool: &PgPool,
    tenant_id: Uuid,
    project_id: Uuid,
    principal_id: Uuid,
    conversation_id: Uuid,
) -> Result<Option<ConversationView>, ConversationError> {
    let rows = sqlx::query(
        "SELECT id, tenant_id, project_id, principal_id, title, status, \
                created_at, updated_at, last_message_at, discovery_session_id, \
                context_anchor \
         FROM ai.conversation \
         WHERE id = $1 AND tenant_id = $2 AND project_id = $3 AND principal_id = $4",
    )
    .bind(conversation_id)
    .bind(tenant_id)
    .bind(project_id)
    .bind(principal_id)
    .fetch_all(pool)
    .await
    .map_err(db)?;
    Ok(rows.into_iter().next().map(conversation_from_row))
}

pub(crate) fn conversation_from_row(row: sqlx::postgres::PgRow) -> ConversationView {
    let mut view = ConversationView {
        id: row.get("id"),
        tenant_id: row.get("tenant_id"),
        project_id: row.get("project_id"),
        principal_id: row.get("principal_id"),
        title: row.get("title"),
        status: row.get("status"),
        created_at: row.get("created_at"),
        updated_at: row.get("updated_at"),
        last_message_at: row.get("last_message_at"),
        discovery_session_id: row.get("discovery_session_id"),
        context_anchor: ContextAnchor::from_json(row.get("context_anchor")),
    };
    // PDO-03C egress 遮蔽：存量污染标题不得经会话视图外发（新建标题已被
    // ingress 门禁拒绝，此处是历史行防御）。
    view.title = secret_gate::redact(&view.title);
    view
}

pub(crate) fn message_from_row(
    row: &sqlx::postgres::PgRow,
    source_project_id: Uuid,
    author_principal_id: Uuid,
) -> MessageView {
    // Defense in depth for legacy rows written before metadata ingress was sanitized.
    let metadata: serde_json::Value = row.get("metadata");
    MessageView {
        id: row.get("id"),
        conversation_id: row.get("conversation_id"),
        source_project_id,
        author_principal_id,
        role: row.get("role"),
        content: row.get("content"),
        content_type: row.get("content_type"),
        metadata: secret_gate::redact_json(&metadata),
        created_at: row.get("created_at"),
    }
}

pub(crate) fn db(e: sqlx::Error) -> ConversationError {
    ConversationError::Db(e.to_string())
}
