//! DEV-TASK-141 · Product-wide 人工介入聚合读面 REST 适配（D23-2 授权）。
//!
//! 两个只读端点（纯派生投影，零新状态；契约 = dev-ai-om V0.3 blob `12ad69cf`）：
//! - `GET /v1/pm/products/{product_id}/human-attention`（Product 级，§3.2）；
//! - `GET /v1/pm/human-attention`（租户级，D21-1，§3.5）。
//!
//! 通道口径（§2.3-4 / §3.5.2）：Harness Inbox 是人类 UI——仅 TrustedHuman
//! （interactive/off）通道可用；机器/凭据通道与跨租户一律 404（不泄露存在性），
//! 沿 `list_product_tasks` 先例。
//!
//! 回复链零改造复用既有 REST（`POST /v1/pm/interactions/{id}/responses`，
//! 本模块不提供任何回复端点）。**已知继承性拒绝路径如实披露（V0.3 §4）**：
//! `needs_approval` 交互卡片可见 ≠ 该 caller 可回复——应用服务检查③治理级门
//! （Project Lead / 已授权 Approver，其余 403）与检查⑤清扫间隙瞬态 Conflict
//! 是现行 per-project 面既有行为；本读面如实呈现卡片、不按角色/权限过滤
//! payload 字段（V0.3 未在读面定义权限过滤字段），也不得为聚合卡片新增回复
//! 端点或授权分支。

use axum::{
    extract::{Extension, Path, Query, State},
    http::StatusCode,
    routing::get,
    Json, Router,
};
use chrono::Utc;
use serde_json::json;
use std::collections::HashMap;
use uuid::Uuid;

use crate::auth::AuthedPrincipal;
use crate::routes::AppState;
use crate::support::{ApiError, ApiResult};
use pm_application::authz::CallerScope;
use pm_application::human_attention::{
    self, HumanAttentionError, HumanAttentionFilters, DEFAULT_LIMIT, MAX_LIMIT,
};

pub(crate) fn router() -> Router<AppState> {
    Router::new()
        .route(
            "/v1/pm/products/{product_id}/human-attention",
            get(product_human_attention),
        )
        .route("/v1/pm/human-attention", get(tenant_human_attention))
}

/// 聚合读错误 → API 错误（404 不泄露存在性；400 仅参数问题）。
fn map_err(err: HumanAttentionError) -> ApiError {
    match err {
        HumanAttentionError::Db(e) => ApiError::Internal(e),
        HumanAttentionError::ProductNotFound => ApiError::NotFound("product not found"),
        HumanAttentionError::ProjectNotInScope => ApiError::NotFound("project not found"),
        HumanAttentionError::BadRequest(m) => ApiError::Text(StatusCode::BAD_REQUEST, m),
    }
}

/// 仅 TrustedHuman 通道可用（§2.3-4）；机器/凭据通道 404（不泄露存在性）。
fn require_trusted_human(caller: &AuthedPrincipal) -> ApiResult<()> {
    if CallerScope::from_auth_mode(&caller.auth_mode) == CallerScope::TrustedHuman {
        Ok(())
    } else {
        Err(ApiError::NotFound("human attention queue not found"))
    }
}

/// 线协议参数 → 过滤器（§3.2）。
///
/// - `project_id`：非法 uuid 视为未传（沿 `support::project_filter` 仓内惯例）；
///   合法但不在数据集内 → 404（不可见即不存在）。
/// - `reason_class` / `item_type`：CSV；未知枚举值 → 400（fail-closed）。
/// - `limit`：clamp 1..=200，默认 50（§3.2 契约自选参数）。
/// - `cursor`：键集游标原文；无效 → 400。
fn parse_filters(params: &HashMap<String, String>) -> ApiResult<HumanAttentionFilters> {
    let filters = HumanAttentionFilters {
        project_id: params
            .get("project_id")
            .and_then(|v| Uuid::parse_str(v).ok()),
        reason_classes: match params.get("reason_class") {
            Some(csv) => Some(human_attention::validate_reason_classes(csv).map_err(map_err)?),
            None => None,
        },
        item_types: match params.get("item_type") {
            Some(csv) => Some(human_attention::validate_item_types(csv).map_err(map_err)?),
            None => None,
        },
        limit: params
            .get("limit")
            .and_then(|v| v.parse::<i64>().ok())
            .unwrap_or(DEFAULT_LIMIT)
            .clamp(1, MAX_LIMIT),
        cursor: params.get("cursor").filter(|v| !v.is_empty()).cloned(),
    };
    Ok(filters)
}

/// `GET /v1/pm/products/{product_id}/human-attention`：Product 级聚合队列。
///
/// 数据集 = `Links(P) ∩ Visible(caller)`（同一可见性谓词判定点）；
/// 信封含 Product 锚（§3.3）；`truncated` = total > 本页行数（§3.3 契约定义）。
async fn product_human_attention(
    State(state): State<AppState>,
    Extension(caller): Extension<AuthedPrincipal>,
    Path(product_id): Path<Uuid>,
    Query(params): Query<HashMap<String, String>>,
) -> ApiResult<Json<serde_json::Value>> {
    require_trusted_human(&caller)?;
    let filters = parse_filters(&params)?;
    let page = human_attention::product_human_attention(
        &state.pool,
        caller.tenant_id,
        caller.principal_id,
        product_id,
        &filters,
    )
    .await
    .map_err(map_err)?;
    Ok(Json(json!({
        "product_id": product_id,
        "items": page.items,
        "total": page.total,
        "next_cursor": page.next_cursor,
        "generated_at": Utc::now(),
        "project_count": page.project_count,
        "truncated": page.total > page.items.len() as i64,
    })))
}

/// `GET /v1/pm/human-attention`：租户级聚合队列（Visible 全集，D21-1）。
///
/// 顶层无 Product 锚（§3.5.5）；每卡片带 Product 归属派生字段
/// （`product_id` / `product_name`，无关联卡片为 null）。
async fn tenant_human_attention(
    State(state): State<AppState>,
    Extension(caller): Extension<AuthedPrincipal>,
    Query(params): Query<HashMap<String, String>>,
) -> ApiResult<Json<serde_json::Value>> {
    require_trusted_human(&caller)?;
    let filters = parse_filters(&params)?;
    let page = human_attention::tenant_human_attention(
        &state.pool,
        caller.tenant_id,
        caller.principal_id,
        &filters,
    )
    .await
    .map_err(map_err)?;
    Ok(Json(json!({
        "items": page.items,
        "total": page.total,
        "next_cursor": page.next_cursor,
        "generated_at": Utc::now(),
        "project_count": page.project_count,
        "truncated": page.total > page.items.len() as i64,
    })))
}
