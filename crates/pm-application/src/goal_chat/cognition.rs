//! Subject 工作认知（cognition_digest）信封 v2 与并发围栏（DEV-TASK-119；契约 V0.1 §4）。
//!
//! - 工作认知 = LLM 维护的**非权威**内容（UI 规范 §7.2A；HCI-24）。信封由服务端在
//!   写入时包装：`authority` 固定为 [`COGNITION_AUTHORITY`]，版本/时间来自服务端，
//!   LLM 只声明内容（objects/notes/可选 summary），不得自封权威或版本。
//! - 两条写入路径共享同一围栏语义（0078）：
//!   * chat_finalize：fenced 执行事务内无条件 bump（内容来自刚完成的执行，构造上最新）；
//!   * cognition_refresh：CAS 写回——`WHERE cognition_digest_version = $expected`，
//!     期间被 chat_finalize 推进 → 零行 → `digest_superseded`，原认知保留（验收 14）。
//! - 版本镜像一致性：信封 JSON 里的 `version` 由 UPDATE 语句以
//!   `jsonb_set(..., to_jsonb(cognition_digest_version + 1))` 原子注入，与计数列同语句
//!   同值，不存在两处真源漂移。
//! - 读取容错：0077 时代的裸 `{objects, notes}` 形状降级映射并补默认非权威标记
//!   （验收 4：工作认知明确标识非权威）。
//! - **P1-02（DEV-TASK-124/R3）digest 信任标记**：信封由服务端写入
//!   [`DIGEST_CONTEXT_POLICY`] 上下文策略标记——语义为「本 digest 内容仅来源于
//!   调用者已授权 scope 的读取结果」。缺此标记或值不符的持久化 digest 属
//!   legacy 产物（可能包含历史越权读取时期写入的内容），**视为不可信**：
//!   不得进入任何 LLM payload（fail-closed，见 `refresh.rs` 刷新隔离与重建）。
//!   标记由 `build_envelope` 服务端注入，LLM 内容中的同名声明一律不复制——
//!   不可伪造。

use chrono::{DateTime, Utc};
use serde::Serialize;
use sqlx::PgPool;
use uuid::Uuid;

use super::domain_object::ensure_subject_in_goal_chat;
use super::{load_goal_chat, ActingPrincipal, GoalChatError};

/// 信封权威标记（固定值；服务端写入，读取端对旧形状补默认）。
pub const COGNITION_AUTHORITY: &str = "non_authoritative_working_cognition";

/// digest 上下文策略标记（P1-02；服务端写入时注入的信任凭据）。
///
/// 语义：携带本标记的 digest 由「上下文策略 V1」下的代码写入——其内容仅来源
/// 于调用者已授权 scope 的读取结果（R2/R3 后的解析器授权边界）。旧版本写入的
/// digest 无此标记，无法证明内容安全（可能包含历史越权读取时期写入的跨
/// Project 内容），一律视为不可信：不得进入任何 LLM payload。标记经
/// `build_envelope` 服务端注入（LLM 输出的同名键一律不复制），不可伪造。
pub const DIGEST_CONTEXT_POLICY: &str = "caller_scope_authorized_v1";

/// 判断持久化 digest 是否可信（P1-02 fail-closed 判据）。
///
/// 仅当 raw 为 object 且 `context_policy` 精确等于 [`DIGEST_CONTEXT_POLICY`]
/// 时返回 true；任何 legacy / 旧形状 / 标记不符的 digest 一律 false（不可信）。
pub fn is_digest_trusted(raw: &serde_json::Value) -> bool {
    raw.get("context_policy").and_then(|v| v.as_str()) == Some(DIGEST_CONTEXT_POLICY)
}

/// 工作认知读取视图（默认摘要或完整内容；契约 §4.1）。
#[derive(Debug, Clone, Serialize)]
pub struct CognitionDigestView {
    pub authority: &'static str,
    /// 认知版本（= subject.cognition_digest_version；每次写入 +1）。
    pub version: i64,
    pub updated_at: Option<DateTime<Utc>>,
    /// chat_finalize | cognition_refresh | null（旧形状无来源）。
    pub source: Option<String>,
    /// 整体摘要（信封 summary；缺省回退 notes）。
    pub summary: Option<String>,
    /// 对象条目（默认摘要视图剥离 detail；`?include=full` 保留完整内容）。
    pub objects: Vec<serde_json::Value>,
    pub notes: Option<String>,
    /// 最后一次由刷新写入时的刷新记录 id（chat_finalize 写入为 null）。
    pub refresh_id: Option<Uuid>,
}

/// Subject 行上的认知读取结果（未写入过 → None）。
#[derive(Debug, Clone)]
pub struct SubjectCognition {
    pub raw: Option<serde_json::Value>,
    pub version: i64,
    pub updated_at: Option<DateTime<Utc>>,
}

/// 读取 Subject 认知原始值 + 版本（不解析；刷新流程与读取面共用）。
pub async fn load_subject_cognition(
    pool: &PgPool,
    tenant_id: Uuid,
    goal_chat_id: Uuid,
    subject_id: Uuid,
) -> Result<SubjectCognition, GoalChatError> {
    let row: Option<(Option<serde_json::Value>, i64, Option<DateTime<Utc>>)> = sqlx::query_as(
        "SELECT cognition_digest, cognition_digest_version, updated_at \
           FROM goal_chat.subject \
          WHERE tenant_id = $1 AND goal_chat_id = $2 AND id = $3",
    )
    .bind(tenant_id)
    .bind(goal_chat_id)
    .bind(subject_id)
    .fetch_optional(pool)
    .await?;
    row.map(|(raw, version, updated_at)| SubjectCognition {
        raw,
        version,
        updated_at,
    })
    .ok_or(GoalChatError::NotFound("subject_not_found"))
}

/// 容错读取（验收 4）：v2 信封直接映射；0077 裸 `{objects, notes}` 补默认非权威
/// 标记。`include_full=false` 时剥离每个 object 的 `detail`（默认摘要视图）。
pub fn read_digest_view(
    cognition: &SubjectCognition,
    include_full: bool,
) -> Option<CognitionDigestView> {
    let raw = cognition.raw.as_ref()?;
    if !raw.is_object() {
        return None;
    }
    let objects = raw
        .get("objects")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    let objects: Vec<serde_json::Value> = if include_full {
        objects
    } else {
        objects
            .into_iter()
            .map(|mut obj| {
                if let Some(map) = obj.as_object_mut() {
                    map.remove("detail");
                }
                obj
            })
            .collect()
    };
    let notes = raw
        .get("notes")
        .filter(|v| v.is_string())
        .and_then(|v| v.as_str())
        .map(str::to_string);
    let summary = raw
        .get("summary")
        .filter(|v| v.is_string())
        .and_then(|v| v.as_str())
        .map(str::to_string)
        .or_else(|| notes.clone());
    Some(CognitionDigestView {
        authority: COGNITION_AUTHORITY,
        version: cognition.version,
        updated_at: cognition.updated_at,
        source: raw
            .get("source")
            .filter(|v| v.is_string())
            .and_then(|v| v.as_str())
            .map(str::to_string),
        summary,
        objects,
        notes,
        refresh_id: raw
            .get("refresh_id")
            .filter(|v| v.is_string())
            .and_then(|v| v.as_str())
            .and_then(|s| Uuid::parse_str(s).ok()),
    })
}

/// 当前 Subject 工作认知读取（REST 面入口；验收 3 能力 + Owner 契约 §七.3）。
pub async fn get_subject_cognition(
    pool: &PgPool,
    acting: &ActingPrincipal<'_>,
    goal_chat_id: Uuid,
    subject_id: Uuid,
    include_full: bool,
) -> Result<Option<CognitionDigestView>, GoalChatError> {
    load_goal_chat(pool, acting, goal_chat_id).await?;
    ensure_subject_in_goal_chat(pool, acting.tenant_id, goal_chat_id, subject_id).await?;
    let cognition =
        load_subject_cognition(pool, acting.tenant_id, goal_chat_id, subject_id).await?;
    Ok(read_digest_view(&cognition, include_full))
}

/// 由 LLM 内容（workspace_digest 形状：`{objects, notes, summary?}`）构造信封。
/// 服务端只注入权威标记/来源/时间/刷新回链；version 由 UPDATE 语句原子注入。
pub fn build_envelope(
    content: &serde_json::Value,
    source: &str,
    refresh_id: Option<Uuid>,
) -> serde_json::Value {
    let mut envelope = serde_json::Map::new();
    envelope.insert(
        "authority".to_string(),
        serde_json::Value::from(COGNITION_AUTHORITY),
    );
    envelope.insert("source".to_string(), serde_json::Value::from(source));
    // P1-02：服务端写入上下文策略标记（信任凭据）。LLM 内容里的同名声明一律
    // 不复制（本函数只重建 objects/notes/summary），不可伪造。
    envelope.insert(
        "context_policy".to_string(),
        serde_json::Value::from(DIGEST_CONTEXT_POLICY),
    );
    if let Some(id) = refresh_id {
        envelope.insert("refresh_id".to_string(), serde_json::json!(id));
    }
    envelope.insert("updated_at".to_string(), serde_json::json!(Utc::now()));
    // LLM 内容里的版本/权威性声明一律不信：以服务端为准（重建 objects/notes/summary）。
    let objects = content
        .get("objects")
        .cloned()
        .unwrap_or_else(|| serde_json::Value::Array(Vec::new()));
    let notes = content.get("notes").cloned();
    envelope.insert("objects".to_string(), objects);
    envelope.insert(
        "notes".to_string(),
        notes.unwrap_or(serde_json::Value::Null),
    );
    let summary = content
        .get("summary")
        .filter(|v| v.is_string())
        .cloned()
        .or_else(|| content.get("notes").filter(|v| v.is_string()).cloned());
    envelope.insert(
        "summary".to_string(),
        summary.unwrap_or(serde_json::Value::Null),
    );
    serde_json::Value::Object(envelope)
}

/// chat_finalize 写入（fenced 执行事务内；无条件 bump）。事务语义与锁序归调用方
/// （与 0077 行为一致：仅当 LLM 提供了非空 digest 才写）。
pub async fn write_digest_bump_tx(
    conn: &mut sqlx::PgConnection,
    tenant_id: Uuid,
    goal_chat_id: Uuid,
    subject_id: Uuid,
    content: &serde_json::Value,
) -> Result<(), GoalChatError> {
    let envelope = build_envelope(content, "chat_finalize", None);
    sqlx::query(
        "UPDATE goal_chat.subject \
            SET cognition_digest = jsonb_set($4::jsonb, '{version}', \
                    to_jsonb(goal_chat.subject.cognition_digest_version + 1)), \
                cognition_digest_version = cognition_digest_version + 1, \
                updated_at = now() \
          WHERE tenant_id = $1 AND goal_chat_id = $2 AND id = $3",
    )
    .bind(tenant_id)
    .bind(goal_chat_id)
    .bind(subject_id)
    .bind(envelope)
    .execute(conn)
    .await?;
    Ok(())
}

/// 刷新 CAS 写回（验收 14 第二道）：只在认知版本仍等于 `$expected` 时写入并 bump；
/// 期间被 chat_finalize 推进 → 零行 → `Conflict("digest_superseded")`，原认知保留。
/// 调用方事务负责 GoalChat 行锁（锁序：GoalChat 行 → subject 行）。
pub async fn write_digest_cas_tx(
    conn: &mut sqlx::PgConnection,
    tenant_id: Uuid,
    goal_chat_id: Uuid,
    subject_id: Uuid,
    refresh_id: Uuid,
    content: &serde_json::Value,
    expected_version: i64,
) -> Result<i64, GoalChatError> {
    let envelope = build_envelope(content, "cognition_refresh", Some(refresh_id));
    let new_version: Option<i64> = sqlx::query_scalar(
        "UPDATE goal_chat.subject \
            SET cognition_digest = jsonb_set($4::jsonb, '{version}', \
                    to_jsonb(goal_chat.subject.cognition_digest_version + 1)), \
                cognition_digest_version = cognition_digest_version + 1, \
                updated_at = now() \
          WHERE tenant_id = $1 AND goal_chat_id = $2 AND id = $3 \
            AND cognition_digest_version = $5 \
         RETURNING cognition_digest_version",
    )
    .bind(tenant_id)
    .bind(goal_chat_id)
    .bind(subject_id)
    .bind(envelope)
    .bind(expected_version)
    .fetch_optional(conn)
    .await?;
    new_version.ok_or(GoalChatError::Conflict("digest_superseded"))
}
