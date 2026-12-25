//! `/v1/pm/tasks/{task_id}/products`：Task→Product 业务服务归属（PA07-IMP-004）。
//!
//! - GET    列出归属（含已撤回历史行，元素 `{product_id, product_name,
//!   product_status, scope, withdrawn, created_at, withdrawn_at}`）；
//! - POST   body `{product_id, scope?}` 建立归属（Product 必须处于 `normal`，
//!   否则 409 `product_abandoned`——错误码沿 Product 域约定，含义泛化为
//!   「不在可承接业务活动的状态」）；
//! - DELETE `?reason=` 必填，撤回为软删除（审查82 同款纪律：解除必须留原因）。
//!
//! DEV-TASK-140：任务归属分流闸——Product-owned 任务（含 unbound）走
//! `require_product_member`；Project-owned 保持既有 Project 可见性。可见性
//! 失败一律 404（不泄露存在性）。

use axum::{
    extract::{Extension, Path, Query, State},
    http::StatusCode,
    response::{IntoResponse, Response},
    routing::{delete, get},
    Json, Router,
};
use pm_application::task_products::{self, TaskProductError};
use serde::Deserialize;
use uuid::Uuid;

use crate::auth::AuthedPrincipal;
use crate::routes::AppState;
use crate::support::{ApiError, ApiResult};

impl From<TaskProductError> for ApiError {
    fn from(e: TaskProductError) -> Self {
        match e {
            TaskProductError::TaskNotFound | TaskProductError::ProductNotFound => {
                ApiError::NotFound("not_found")
            }
            TaskProductError::ProductNotActive(code) => ApiError::Conflict(code),
            TaskProductError::Duplicate => ApiError::Conflict("TASK_PRODUCT_EXISTS"),
            TaskProductError::LinkNotFound => ApiError::NotFound("task_product_not_found"),
            // DR-PA-06 验收守卫：非人类 principal / 非 Product 成员 403。
            TaskProductError::Forbidden(m) => ApiError::Forbidden(m),
            // DEV-TASK-140（O-01 Option A）：验收绑定的 Revision 非当前
            // （或缺席由 REST DTO 拦截）→ 409。
            TaskProductError::StaleRevision(m) => ApiError::Conflict(m),
            TaskProductError::Db(err) => ApiError::Internal(err),
        }
    }
}

#[derive(Debug, Deserialize)]
pub(crate) struct AddTaskProductBody {
    pub product_id: Uuid,
    #[serde(default)]
    pub scope: Option<String>,
}

#[derive(Debug, Deserialize)]
pub(crate) struct WithdrawTaskProductQuery {
    reason: Option<String>,
}

pub(crate) fn router() -> Router<AppState> {
    Router::new()
        .route(
            "/v1/pm/tasks/{task_id}/products",
            get(list_handler).post(add_handler),
        )
        .route(
            "/v1/pm/tasks/{task_id}/products/{product_id}",
            delete(withdraw_handler),
        )
        .route(
            "/v1/pm/tasks/{task_id}/product-acceptances",
            get(list_acceptances_handler).post(record_acceptance_handler),
        )
        .route(
            "/v1/pm/tasks/{task_id}/traceability",
            get(traceability_handler),
        )
}

/// 任务归属分流闸（DEV-TASK-140）：Product-owned（含 unbound）→ Product
/// 成员可见性；Project-owned → 既有 Project 可见性。不存在/跨租户/不可见
/// 一律 404。共用 pm_tasks 的归属解析原语（apps 层唯一解析点）。
async fn require_task_access(
    state: &AppState,
    task_id: Uuid,
    principal: &AuthedPrincipal,
) -> ApiResult<()> {
    crate::pm_tasks::require_task_visible(state, task_id, principal)
        .await
        .map(|_| ())
}

async fn list_handler(
    State(state): State<AppState>,
    Extension(principal): Extension<AuthedPrincipal>,
    Path(task_id): Path<Uuid>,
) -> ApiResult<Json<Vec<task_products::TaskProductLink>>> {
    require_task_access(&state, task_id, &principal).await?;
    let links =
        task_products::list_task_products(&state.pool, principal.tenant_id, task_id).await?;
    Ok(Json(links))
}

async fn add_handler(
    State(state): State<AppState>,
    Extension(principal): Extension<AuthedPrincipal>,
    Path(task_id): Path<Uuid>,
    Json(body): Json<AddTaskProductBody>,
) -> ApiResult<Response> {
    require_task_access(&state, task_id, &principal).await?;
    let actor = principal.audit_actor();
    task_products::add_task_product(
        &state.pool,
        principal.tenant_id,
        task_id,
        body.product_id,
        body.scope.as_deref(),
        &actor,
    )
    .await?;
    Ok(StatusCode::CREATED.into_response())
}

async fn withdraw_handler(
    State(state): State<AppState>,
    Extension(principal): Extension<AuthedPrincipal>,
    Path((task_id, product_id)): Path<(Uuid, Uuid)>,
    Query(params): Query<WithdrawTaskProductQuery>,
) -> ApiResult<Response> {
    require_task_access(&state, task_id, &principal).await?;
    let reason = params
        .reason
        .map(|r| r.trim().to_string())
        .filter(|r| !r.is_empty())
        .ok_or(ApiError::Text(
            StatusCode::BAD_REQUEST,
            "reason query parameter is required to withdraw a task-product link".to_string(),
        ))?;
    let actor = principal.audit_actor();
    task_products::withdraw_task_product(
        &state.pool,
        principal.tenant_id,
        task_id,
        product_id,
        &reason,
        &actor,
    )
    .await?;
    Ok(StatusCode::NO_CONTENT.into_response())
}

// ───────────────────── Product 级验收（PA07-IMP-005，PA-07 §13）

#[derive(Debug, Deserialize)]
pub(crate) struct RecordAcceptanceBody {
    pub product_id: Uuid,
    /// DEV-TASK-140（O-01 Option A）：必填且必须等于 Task 当前 Revision
    /// （过期 Revision 验收仅是历史证据）。缺失 → 提取层 422 Validation；
    /// 不匹配 → 服务层 `StaleRevision` → 409。
    pub task_revision_id: Uuid,
    /// `approved` / `rejected`。
    pub result: String,
    /// `common` / `product_specific`，缺省 product_specific。
    #[serde(default)]
    pub condition_scope: Option<String>,
    #[serde(default)]
    pub evidence_ref: Option<String>,
    /// `human` / `platform_flow`，缺省 human。
    #[serde(default)]
    pub source: Option<String>,
    #[serde(default)]
    pub note: Option<String>,
}

async fn list_acceptances_handler(
    State(state): State<AppState>,
    Extension(principal): Extension<AuthedPrincipal>,
    Path(task_id): Path<Uuid>,
) -> ApiResult<Json<Vec<task_products::ProductAcceptanceRow>>> {
    require_task_access(&state, task_id, &principal).await?;
    let rows =
        task_products::list_product_acceptances(&state.pool, principal.tenant_id, task_id).await?;
    Ok(Json(rows))
}

async fn record_acceptance_handler(
    State(state): State<AppState>,
    Extension(principal): Extension<AuthedPrincipal>,
    Path(task_id): Path<Uuid>,
    Json(body): Json<RecordAcceptanceBody>,
) -> ApiResult<Response> {
    require_task_access(&state, task_id, &principal).await?;
    let actor = principal.audit_actor();
    // DEV-TASK-140：`accepted_by` 参数已从服务签名删除——身份闭环为
    // `accepted_by ≡ actor.principal_id`（服务层内部派生，调用方不可传）。
    let acceptance_id = task_products::record_product_acceptance(
        &state.pool,
        principal.tenant_id,
        task_id,
        task_products::ProductAcceptanceInput {
            product_id: body.product_id,
            task_revision_id: Some(body.task_revision_id),
            result: body.result,
            condition_scope: body
                .condition_scope
                .unwrap_or_else(|| "product_specific".to_string()),
            evidence_ref: body.evidence_ref,
            source: body.source.unwrap_or_else(|| "human".to_string()),
            note: body.note,
        },
        &actor,
    )
    .await?;
    Ok((
        StatusCode::CREATED,
        Json(serde_json::json!({ "id": acceptance_id })),
    )
        .into_response())
}

// ───────────────────── 全链追溯（PA07-IMP-007）

async fn traceability_handler(
    State(state): State<AppState>,
    Extension(principal): Extension<AuthedPrincipal>,
    Path(task_id): Path<Uuid>,
) -> ApiResult<Json<pm_application::task_traceability::TaskTraceability>> {
    require_task_access(&state, task_id, &principal).await?;
    let trace = pm_application::task_traceability::task_traceability(
        &state.pool,
        principal.tenant_id,
        task_id,
    )
    .await
    .map_err(ApiError::Internal)?;
    Ok(Json(trace))
}
