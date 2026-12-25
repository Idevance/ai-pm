//! DEV-TASK-141 · Product-wide 人工介入聚合读面（纯派生读、零新表、零新状态）。
//!
//! 契约权威：dev-ai-om `docs/设计/Product-wide人工介入聚合读契约-设计候选-V0.3.md`
//! （blob `12ad69cf`；实现授权 = DEV-决策-023 D23-2）。两个读面共用本模块：
//!
//! - **Product 级** [`product_human_attention`]：数据集 = `Links(P) ∩ Visible(caller)`
//!   （V0.3 §2.2/§3.2）——Product 有效关联 ∩ 现行可见性谓词（同一判定点逐字内嵌
//!   [`crate::authz::project_visibility_predicate`]，不存在第二份谓词文本）。
//! - **租户级** [`tenant_human_attention`]：数据集 = `Visible(caller)` 全集
//!   （V0.3 §3.5，D21-1），无 Links 边界；payload 每卡片带 Product 归属派生字段。
//!
//! 对象模型（V0.3 §3.1）：三类 `item_type` 全部从四张权威源表**逐行投影**，不合并、
//! 不物化、不派生新状态——
//! - `interaction_required` ← `delivery.task_interaction`（status='pending'）；
//! - `waiting` ← `delivery.task_waiting`（ended_at IS NULL，活跃语义）；
//! - `approval` ← `governance.review_approval` ∪ `design.design_approval`
//!   （status='pending'；design 行无 task 列 → `task_id=null` 按 GAP-5 如实披露）。
//!
//! 排序与分页（V0.3 §3.4）：`deadline_at ASC NULLS LAST`、次键 `created_at ASC`、
//! 三级键 `item_id ASC`；键集游标（cursor = 末行三元组编码）；`total` 每页独立计算。
//!
//! **实现期定义项口径（契约 NOTE-2 / §3.5.5 授权本实现定义，均为非标准默认行为）**：
//! 1. **游标 NULL 编码**：cursor = URL-safe base64（无 padding）的 JSON
//!    `{"d": <RFC3339|null>, "c": <RFC3339>, "i": <uuid>}`——`d`（deadline_at）
//!    为 `null` 即 NULL 标记；SQL 侧键集谓词显式实现「NULL = 最大值」（与
//!    `deadline_at ASC NULLS LAST` 全序自洽）：`deadline_at > $d`（双非空）∨
//!    `行 NULL ∧ 游标非 NULL`（NULL 段沉底）∨ deadline 等值时 `created_at > $c`
//!    ∨ 再等值时 `item_id > $i`——不用 PG 行构造器比较（其含 NULL 元素结果为
//!    NULL/unknown，无法表达 NULLS LAST 段定位）。
//! 2. **租户级多关联归属**：一个 Project 存在多条有效 Product 关联时，卡片
//!    `product_id/product_name` 取**字典序确定单一值**（`product.name ASC,
//!    product.id ASC` 的第一条）——单值字段而非按关联展开；不推断、不回落，
//!    无关联卡片两字段为 `null`。
//! 3. **waiting 行 payload status**：`delivery.task_waiting` 无 status 列，
//!    入队行恒为活跃（`ended_at IS NULL`）语义，payload `status` 恒为 `'active'`
//!    常量（对应契约 §3.3「入队行恒 pending / active 语义」注记）。
//!
//! **已知继承性拒绝路径（V0.3 §4，如实披露，本读面不改变、不过滤）**：
//! `needs_approval` 交互卡片可见 ≠ 可回复——回复端点应用服务检查③治理级门
//! （Project Lead / 已授权 Approver 才可，其余 403）与检查⑤清扫间隙瞬态
//! Conflict 均为现行 per-project 面既有行为；聚合读面如实呈现卡片（不按角色
//! 过滤字段），回复链零改造复用既有 REST。

use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sqlx::PgPool;
use uuid::Uuid;

use crate::authz::{project_visibility_predicate, CallerScope};

// ───────────────────────────────────────────── 对象模型（§3.1 / §3.3）

/// 聚合卡片行：四源表逐行投影（§3.3 payload items[]）。
#[derive(Debug, sqlx::FromRow, Serialize, Deserialize)]
pub struct HumanAttentionItem {
    /// 源表行 id（uuid，跨类型唯一）。
    pub item_id: Uuid,
    /// `interaction_required | waiting | approval`。
    pub item_type: String,
    /// 权威源表全名（§3.3：每卡披露出处）。
    pub source_table: String,
    pub project_id: Uuid,
    /// `core.project.name` 派生（展示性 JOIN，不改变权威归属）。
    pub project_name: String,
    /// design approval 恒 null（GAP-5 出处边界如实披露）。
    pub task_id: Option<Uuid>,
    pub task_title: Option<String>,
    pub task_status: Option<String>,
    /// 仅 `interaction_required` 必有。
    pub run_id: Option<Uuid>,
    /// 统一展示分类（§3.1 派生关系规则 4）：源 reason 原值或 approval 归一。
    pub reason_class: String,
    /// 源表原生 reason / kind 值（不翻译、不归并）。
    pub reason: String,
    /// approval 原生 kind；其余 null。
    pub kind: Option<String>,
    /// approval 恒 null（源表无列——事实不是疏漏，§3.1 规则 3）。
    pub deadline_at: Option<DateTime<Utc>>,
    /// waiting 行取 `since`（§3.3）。
    pub created_at: DateTime<Utc>,
    /// 源表 status 原值；waiting 行无 status 列 → 恒 'active'（活跃语义常量）。
    pub status: String,
    /// 分型扩展（§3.3）：仅对应 item_type 非空，其余恒 null。
    pub interaction: Option<Value>,
    /// 分型扩展：`questions / requested_from / backed_by_interaction_id`。
    pub waiting: Option<Value>,
    /// 分型扩展：`{source: review|design, target}`（design 携 target_id/hash）。
    pub approval: Option<Value>,
    /// 租户级 Product 归属派生（§3.5.5）；Product 级恒 None 且不出现在 payload。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub product_id: Option<Uuid>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub product_name: Option<String>,
}

/// 一页聚合结果（信封字段由 API 层补 `generated_at` 与 Product 锚）。
#[derive(Debug, Serialize)]
pub struct HumanAttentionPage {
    pub items: Vec<HumanAttentionItem>,
    /// 数据集内符合当前过滤的行总数（独立于本页计算，§3.4）。
    pub total: i64,
    /// 键集游标（末行三元组编码）；无更多行时 null。
    pub next_cursor: Option<String>,
    /// 本次扫描的数据集 Project 数（覆盖范围披露，§3.3）。
    pub project_count: i64,
}

/// 查询过滤器（§3.2 线协议参数的应用层形态）。
#[derive(Debug, Clone, Default)]
pub struct HumanAttentionFilters {
    /// Project 维度筛选器；必须是数据集（Q / T）内成员，否则
    /// [`HumanAttentionError::ProjectNotInScope`]（404，不可见即不存在）。
    pub project_id: Option<Uuid>,
    /// `reason_class` 枚举白名单（已验证值；None = 不过滤）。
    pub reason_classes: Option<Vec<String>>,
    /// `item_type` 枚举白名单（已验证值；None = 不过滤）。
    pub item_types: Option<Vec<String>>,
    /// clamp 1..=200（§3.2：1..200/50 为契约自选参数）。
    pub limit: i64,
    /// 键集游标原文（无效 → [`HumanAttentionError::BadRequest`]）。
    pub cursor: Option<String>,
}

/// `item_type` 合法值（§3.1）。
pub const ITEM_TYPES: [&str; 3] = ["interaction_required", "waiting", "approval"];

/// `reason_class` 合法值（§3.1 派生关系规则 4 的六分呈现域）。
pub const REASON_CLASSES: [&str; 6] = [
    "needs_info",
    "needs_decision",
    "needs_approval",
    "external_dependency",
    "no_executor_available",
    "approval",
];

/// limit clamp 上的契约自选参数（§3.2）。
pub const MAX_LIMIT: i64 = 200;
/// limit 默认值（§3.2）。
pub const DEFAULT_LIMIT: i64 = 50;

/// 校验 `item_type` CSV（未知值 → 400，fail-closed）。
pub fn validate_item_types(csv: &str) -> Result<Vec<String>, HumanAttentionError> {
    let mut out = Vec::new();
    for raw in csv.split(',') {
        let v = raw.trim();
        if v.is_empty() {
            continue;
        }
        if !ITEM_TYPES.contains(&v) {
            return Err(HumanAttentionError::BadRequest(format!(
                "unknown item_type: {v}"
            )));
        }
        out.push(v.to_string());
    }
    if out.is_empty() {
        return Err(HumanAttentionError::BadRequest(
            "item_type filter is empty".into(),
        ));
    }
    Ok(out)
}

/// 校验 `reason_class` CSV（未知值 → 400，fail-closed）。
pub fn validate_reason_classes(csv: &str) -> Result<Vec<String>, HumanAttentionError> {
    let mut out = Vec::new();
    for raw in csv.split(',') {
        let v = raw.trim();
        if v.is_empty() {
            continue;
        }
        if !REASON_CLASSES.contains(&v) {
            return Err(HumanAttentionError::BadRequest(format!(
                "unknown reason_class: {v}"
            )));
        }
        out.push(v.to_string());
    }
    if out.is_empty() {
        return Err(HumanAttentionError::BadRequest(
            "reason_class filter is empty".into(),
        ));
    }
    Ok(out)
}

// ───────────────────────────────────────────── 键集游标（§3.4 + NOTE-2 实现口径）

/// 游标载荷：末行排序键三元组（`d` = deadline_at，`null` 即 NULL 标记）。
#[derive(Debug, Serialize, Deserialize)]
struct CursorPayload {
    d: Option<DateTime<Utc>>,
    c: DateTime<Utc>,
    i: Uuid,
}

/// 编码键集游标（URL-safe base64 的 JSON，见模块文档 NULL 编码口径）。
fn encode_cursor(
    deadline_at: Option<DateTime<Utc>>,
    created_at: DateTime<Utc>,
    item_id: Uuid,
) -> String {
    let payload = CursorPayload {
        d: deadline_at,
        c: created_at,
        i: item_id,
    };
    URL_SAFE_NO_PAD.encode(serde_json::to_vec(&payload).expect("cursor json serializes"))
}

/// 解码键集游标；非法输入返回 None（调用方映射 400）。
fn decode_cursor(raw: &str) -> Option<CursorPayload> {
    let bytes = URL_SAFE_NO_PAD.decode(raw.trim()).ok()?;
    serde_json::from_slice(&bytes).ok()
}

// ───────────────────────────────────────────── 错误

/// 聚合读面错误（API 层映射：NotFound/NotFound/BadRequest/Internal）。
#[derive(Debug, thiserror::Error)]
pub enum HumanAttentionError {
    /// 数据库错误。
    #[error("database error: {0}")]
    Db(#[from] sqlx::Error),
    /// Product 不存在 / 跨租户 / 调用者无 Product 上下文锚资格 → 404（不泄露存在性）。
    #[error("product not found")]
    ProductNotFound,
    /// `project_id` 过滤器不在数据集内（Q / T 外或不可见）→ 404（不可见即不存在）。
    #[error("project not found")]
    ProjectNotInScope,
    /// 无效游标 / 未知过滤枚举 → 400。
    #[error("{0}")]
    BadRequest(String),
}

// ───────────────────────────────────────────── Product 级（§3.2）

/// Product 级聚合队列：`GET /v1/pm/products/{product_id}/human-attention`。
///
/// **Product 上下文锚**（404 口径沿 `list_product_tasks` 先例，不泄露存在性）：
/// Product 存在于租户内，且调用者满足任一——
/// ① owning Team 有效人类成员（现行 Product 读面锚）；② 该 Product 的有效人类
/// 成员（IV-ACCESS-001）。锚资格含 Product membership 是 GAP-2 的直接推论：
/// 若锚只认 owning Team，Product-only 成员会在锚处 404，而同一谓词已判定其
/// 可见关联 Project——授权口径自相矛盾；IV-ACCESS-001 明文 Product 上下文中
/// 关联 Project 资源访问以 Membership + 关联为充分条件（AGENTS.md §1.5）。
pub async fn product_human_attention(
    pool: &PgPool,
    tenant_id: Uuid,
    principal_id: Uuid,
    product_id: Uuid,
    filters: &HumanAttentionFilters,
) -> Result<HumanAttentionPage, HumanAttentionError> {
    let anchored: Option<bool> = sqlx::query_scalar(
        "SELECT EXISTS ( \
             SELECT 1 FROM core.product pr \
             JOIN core.team_member tm \
               ON tm.team_id = pr.team_id AND tm.tenant_id = pr.tenant_id \
             JOIN core.principal hp ON hp.id = tm.principal_id \
              AND hp.kind = 'human' AND hp.is_active \
              WHERE pr.id = $1 AND pr.tenant_id = $2 AND tm.principal_id = $3) \
         OR EXISTS ( \
             SELECT 1 FROM core.product pr2 \
             JOIN core.product_member pm2 \
               ON pm2.product_id = pr2.id AND pm2.tenant_id = pr2.tenant_id \
             JOIN core.principal hp2 ON hp2.id = pm2.principal_id \
              AND hp2.kind = 'human' AND hp2.is_active \
              WHERE pr2.id = $1 AND pr2.tenant_id = $2 AND pm2.principal_id = $3)",
    )
    .bind(product_id)
    .bind(tenant_id)
    .bind(principal_id)
    .fetch_one(pool)
    .await
    .map_err(HumanAttentionError::Db)?;
    if !anchored.unwrap_or(false) {
        return Err(HumanAttentionError::ProductNotFound);
    }
    scan_human_attention(
        pool,
        tenant_id,
        principal_id,
        Some(product_id),
        false,
        filters,
    )
    .await
}

// ───────────────────────────────────────────── 租户级（§3.5）

/// 租户级聚合队列：`GET /v1/pm/human-attention`（D21-1）。
///
/// 数据集 = `Visible(caller)` 全集（无 Product Links 边界，§3.5.2）；调用者
/// 资格（仅 TrustedHuman 通道）由 API 层闸（§2.3-4）。每卡片携带 Product 归属
/// 派生字段（多关联口径见模块文档实现期定义项 2）。
pub async fn tenant_human_attention(
    pool: &PgPool,
    tenant_id: Uuid,
    principal_id: Uuid,
    filters: &HumanAttentionFilters,
) -> Result<HumanAttentionPage, HumanAttentionError> {
    scan_human_attention(pool, tenant_id, principal_id, None, true, filters).await
}

// ───────────────────────────────────────────── 共用扫描（单语句单快照，§3.4）

/// `waiting.questions[0].interaction_id` 的防御性 uuid 提取（派生字段
/// `backed_by_interaction_id` 的数据基础 = interaction.rs 介入写入事务）。
/// 非 object / 无键 / 非 uuid 形态一律 null，不让脏 jsonb 打挂整条查询。
const BACKED_BY_INTERACTION_SQL: &str = "CASE \
         WHEN jsonb_typeof(w.questions->0) = 'object' \
              AND (w.questions->0) ? 'interaction_id' \
              AND (w.questions->0->>'interaction_id') ~ \
                  '^[0-9a-fA-F]{8}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{12}$' \
         THEN (w.questions->0->>'interaction_id')::uuid \
         ELSE NULL END";

/// 共用聚合扫描。`product_boundary = Some(id)`：Product 级（Links 边界 +
/// 无卡片归属派生）；`None`：租户级（Visible 全集 + 归属派生）。
///
/// 单条 SQL 语句完成全部三类投影、过滤、计数与取页（CTE 共享同一快照，
/// §3.4「单请求快照一致性」）。可见性判定 = [`project_visibility_predicate`]
/// 的 TrustedHuman 口径逐字内嵌于 `scan` CTE（单一判定点，§2.3-3）——GAP-2
/// Product 成员支随共享原语自动进入两个读面（§3.5.7）。
#[allow(clippy::too_many_arguments)]
async fn scan_human_attention(
    pool: &PgPool,
    tenant_id: Uuid,
    principal_id: Uuid,
    product_boundary: Option<Uuid>,
    attribution: bool,
    filters: &HumanAttentionFilters,
) -> Result<HumanAttentionPage, HumanAttentionError> {
    let limit = filters.limit.clamp(1, MAX_LIMIT);
    // 取 limit+1 行探测「还有更多」，多取的行截断不入 payload。
    let fetch_limit = limit + 1;

    // 游标解码（无效 → 400）。
    let (cur_deadline, cur_created, cur_item): (
        Option<DateTime<Utc>>,
        Option<DateTime<Utc>>,
        Option<Uuid>,
    ) = match &filters.cursor {
        Some(raw) => {
            let payload = decode_cursor(raw)
                .ok_or_else(|| HumanAttentionError::BadRequest("invalid cursor".into()))?;
            (payload.d, Some(payload.c), Some(payload.i))
        }
        None => (None, None, None),
    };

    // ── 可见性谓词：与 require_project_visible / 回复端点门同一个原语、同一判定点。
    let visibility = project_visibility_predicate(CallerScope::TrustedHuman, "p.id", "$2");

    // ── Product 级数据集边界：Links(P)（有效关联，withdrawn_at IS NULL）。
    let product_boundary_sql = if product_boundary.is_some() {
        "AND EXISTS ( \
             SELECT 1 FROM core.product_project_link l_scan \
              WHERE l_scan.project_id = p.id \
                AND l_scan.product_id = $3 \
                AND l_scan.tenant_id = p.tenant_id \
                AND l_scan.withdrawn_at IS NULL)"
    } else {
        ""
    };

    // ── 租户级 Product 归属派生（§3.5.5）：多关联取 (name, id) 字典序首条。
    let attribution_sql = if attribution {
        "LEFT JOIN LATERAL ( \
             SELECT prod.id AS product_id, prod.name AS product_name \
               FROM core.product_project_link l_at \
               JOIN core.product prod \
                 ON prod.id = l_at.product_id AND prod.tenant_id = l_at.tenant_id \
              WHERE l_at.project_id = ia.project_id \
                AND l_at.tenant_id = $1 \
                AND l_at.withdrawn_at IS NULL \
              ORDER BY prod.name ASC, prod.id ASC LIMIT 1) pa ON TRUE"
    } else {
        ""
    };
    let attribution_columns_sql = if attribution {
        "pa.product_id AS product_id, pa.product_name AS product_name"
    } else {
        "ia.product_id AS product_id, ia.product_name AS product_name"
    };

    let item_columns_sql = "ia.item_id, ia.item_type, ia.source_table, \
                ia.project_id, ia.project_name, \
                ia.task_id, ia.task_title, ia.task_status, ia.run_id, \
                ia.reason_class, ia.reason, ia.kind, \
                ia.deadline_at, ia.created_at, ia.status, \
                ia.interaction, ia.waiting, ia.approval";

    let sql = format!(
        "WITH scan AS ( \
             SELECT p.id, p.name \
               FROM core.project p \
              WHERE p.tenant_id = $1 \
                AND p.status <> 'deleted' \
                AND {visibility} \
                {product_boundary_sql} \
                AND ($6::uuid IS NULL OR p.id = $6)), \
         items AS ( \
             SELECT i.id AS item_id, \
                    'interaction_required'::text AS item_type, \
                    'delivery.task_interaction'::text AS source_table, \
                    s.id AS project_id, s.name AS project_name, \
                    i.task_id, t.title AS task_title, t.status AS task_status, \
                    i.run_id, \
                    i.reason AS reason_class, i.reason AS reason, \
                    NULL::text AS kind, \
                    i.deadline_at AS deadline_at, i.created_at AS created_at, \
                    i.status AS status, \
                    jsonb_build_object('title', i.title, 'question', i.question, \
                                       'options', i.options, \
                                       'required_response', i.required_response, \
                                       'chain_open', i.chain_open, \
                                       'retry_of', i.retry_of) AS interaction, \
                    NULL::jsonb AS waiting, NULL::jsonb AS approval, \
                    NULL::uuid AS product_id, NULL::text AS product_name \
               FROM delivery.task_interaction i \
               JOIN scan s ON s.id = i.project_id \
               LEFT JOIN delivery.task t ON t.id = i.task_id \
              WHERE i.tenant_id = $1 AND i.status = 'pending' \
             UNION ALL \
             SELECT w.id, 'waiting'::text, 'delivery.task_waiting'::text, \
                    s.id, s.name, \
                    w.task_id, t.title, t.status, \
                    NULL::uuid, \
                    w.reason, w.reason, NULL::text, \
                    w.deadline AS deadline_at, w.since AS created_at, \
                    'active'::text AS status, \
                    NULL::jsonb, \
                    jsonb_build_object('questions', w.questions, \
                                       'requested_from', w.requested_from, \
                                       'backed_by_interaction_id', \
                                       {backed_by_interaction_sql}) AS waiting, \
                    NULL::jsonb, NULL::uuid, NULL::text \
               FROM delivery.task_waiting w \
               JOIN scan s ON s.id = w.project_id \
               LEFT JOIN delivery.task t ON t.id = w.task_id \
              WHERE w.tenant_id = $1 AND w.ended_at IS NULL \
             UNION ALL \
             SELECT a.id, 'approval'::text, 'governance.review_approval'::text, \
                    s.id, s.name, \
                    a.task_id, t.title, t.status, \
                    NULL::uuid, \
                    'approval'::text AS reason_class, a.kind AS reason, a.kind AS kind, \
                    NULL::timestamptz AS deadline_at, a.created_at AS created_at, \
                    a.status AS status, \
                    NULL::jsonb, NULL::jsonb, \
                    jsonb_build_object('source', 'review', 'target', NULL::jsonb) AS approval, \
                    NULL::uuid, NULL::text \
               FROM governance.review_approval a \
               JOIN scan s ON s.id = a.project_id \
               LEFT JOIN delivery.task t ON t.id = a.task_id \
              WHERE a.tenant_id = $1 AND a.status = 'pending' \
             UNION ALL \
             SELECT a.id, 'approval'::text, 'design.design_approval'::text, \
                    s.id, s.name, \
                    NULL::uuid AS task_id, NULL::text AS task_title, \
                    NULL::text AS task_status, \
                    NULL::uuid, \
                    'approval'::text, a.kind, a.kind, \
                    NULL::timestamptz, a.created_at, \
                    a.status, \
                    NULL::jsonb, NULL::jsonb, \
                    jsonb_build_object('source', 'design', 'target', \
                        jsonb_build_object('target_id', a.target_id, \
                                           'target_hash', a.target_hash)) AS approval, \
                    NULL::uuid, NULL::text \
               FROM design.design_approval a \
               JOIN scan s ON s.id = a.project_id \
              WHERE a.tenant_id = $1 AND a.status = 'pending'), \
         filtered AS ( \
             SELECT {item_columns_sql}, {attribution_columns_sql} \
               FROM items ia \
               {attribution_sql} \
              WHERE ($4::text[] IS NULL OR ia.reason_class = ANY($4)) \
                AND ($5::text[] IS NULL OR ia.item_type = ANY($5))), \
         page AS ( \
             SELECT f.* FROM filtered f \
              WHERE (($7::timestamptz IS NULL AND $8::timestamptz IS NULL \
                      AND $9::uuid IS NULL) \
                 OR f.deadline_at > $7::timestamptz \
                 OR (f.deadline_at IS NULL AND $7::timestamptz IS NOT NULL) \
                 OR (f.deadline_at IS NOT DISTINCT FROM $7 \
                     AND f.created_at > $8::timestamptz) \
                 OR (f.deadline_at IS NOT DISTINCT FROM $7 \
                     AND f.created_at IS NOT DISTINCT FROM $8 \
                     AND f.item_id > $9::uuid)) \
              ORDER BY f.deadline_at ASC NULLS LAST, f.created_at ASC, f.item_id ASC \
              LIMIT $10) \
         SELECT ts.total_in_scope, sc.project_count, \
                COALESCE((SELECT jsonb_agg(to_jsonb(p) \
                           ORDER BY p.deadline_at ASC NULLS LAST, \
                                    p.created_at ASC, p.item_id ASC) \
                          FROM page p), '[]'::jsonb) AS page_json \
         FROM (SELECT (SELECT count(*) FROM filtered) AS total_in_scope) ts \
         CROSS JOIN (SELECT count(*) AS project_count FROM scan) sc",
        visibility = visibility,
        product_boundary_sql = product_boundary_sql,
        backed_by_interaction_sql = BACKED_BY_INTERACTION_SQL,
        item_columns_sql = item_columns_sql,
        attribution_columns_sql = attribution_columns_sql,
        attribution_sql = attribution_sql,
    );

    let (total, project_count, page_json): (i64, i64, Value) = sqlx::query_as(&sql)
        .bind(tenant_id) // $1
        .bind(principal_id) // $2
        .bind(product_boundary) // $3
        .bind(filters.reason_classes.clone()) // $4
        .bind(filters.item_types.clone()) // $5
        .bind(filters.project_id) // $6
        .bind(cur_deadline) // $7
        .bind(cur_created) // $8
        .bind(cur_item) // $9
        .bind(fetch_limit) // $10
        .fetch_one(pool)
        .await
        .map_err(HumanAttentionError::Db)?;

    let mut fetched: Vec<HumanAttentionItem> = serde_json::from_value(page_json).map_err(|e| {
        HumanAttentionError::BadRequest(format!("attention projection decode failed: {e}"))
    })?;

    // project_id 过滤器不在数据集内（scan 空 = 该 Project 不可见 / 不在 Links /
    // 不存在）→ 404（不可见即不存在，§3.2 / §3.5.2）。
    if filters.project_id.is_some() && project_count == 0 {
        return Err(HumanAttentionError::ProjectNotInScope);
    }

    let mut next_cursor = None;
    if fetched.len() as i64 > limit {
        fetched.truncate(limit as usize);
        if let Some(last) = fetched.last() {
            next_cursor = Some(encode_cursor(
                last.deadline_at,
                last.created_at,
                last.item_id,
            ));
        }
    }

    Ok(HumanAttentionPage {
        items: fetched,
        total,
        next_cursor,
        project_count,
    })
}
