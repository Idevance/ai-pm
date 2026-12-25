//! 标准级追溯 REST 面（DEV-TASK-076 增量 3；072 候选稿 §4.2/§5/§6，DEV-决策-010）。
//!
//! 全部走 `require_project_visible`（§26）；三种指向的保存即 TR5 校验（拒绝
//! 即不入库），TR1/TR2/影响清单/按编号查交付都是派生只读模型，不新增审批闸
//! （OD-05：报告面呈现、阻止面在既有动作上）。

use axum::{
    extract::{Path, Query, State},
    Extension, Json,
};
use serde::Deserialize;
use std::collections::HashMap;
use uuid::Uuid;

use crate::auth::AuthedPrincipal;
use crate::routes::AppState;
use crate::support::{require_project_visible, ApiError, ApiResult};
use pm_application::work_package_traceability;

async fn visible_project(
    state: &AppState,
    project_id: Uuid,
    caller: &AuthedPrincipal,
) -> Result<(), ApiError> {
    require_project_visible(&state.pool, project_id, caller).await
}

/// WP 作用域（DEV-TASK-140）：解析归属 Product → Product 成员可见性
/// （0077 后 `delivery.work_package.project_id` 已删，WP 侧上下文换 product）。
async fn wp_product_id(
    state: &AppState,
    work_package_id: Uuid,
    caller: &AuthedPrincipal,
) -> Result<Uuid, ApiError> {
    let product_id: Option<Uuid> =
        sqlx::query_scalar("SELECT product_id FROM delivery.work_package WHERE id = $1")
            .bind(work_package_id)
            .fetch_optional(&state.pool)
            .await
            .map_err(ApiError::from)?;
    match product_id {
        Some(pid) => {
            crate::support::require_product_member(&state.pool, pid, caller).await?;
            Ok(pid)
        }
        None => Err(ApiError::NotFound("work package not found")),
    }
}

/// Task 作用域：解析项目 → §26 可见性。
async fn task_project_id(
    state: &AppState,
    task_id: Uuid,
    caller: &AuthedPrincipal,
) -> Result<Uuid, ApiError> {
    let project_id: Option<Uuid> =
        sqlx::query_scalar("SELECT project_id FROM delivery.task WHERE id = $1")
            .bind(task_id)
            .fetch_optional(&state.pool)
            .await
            .map_err(ApiError::from)?;
    match project_id {
        Some(pid) => {
            visible_project(state, pid, caller).await?;
            Ok(pid)
        }
        None => Err(ApiError::NotFound("task not found")),
    }
}

// ─────────────────────────────────────────────── 写：三种指向 + 支撑性

#[derive(Deserialize)]
struct UpstreamRefBody {
    requirement_id: Uuid,
    requirement_revision_id: Uuid,
    ac_item_key: String,
    #[serde(default)]
    change_reason: Option<String>,
}

async fn save_upstream_ref(
    State(state): State<AppState>,
    Extension(caller): Extension<AuthedPrincipal>,
    Path((work_package_id, criterion_id)): Path<(Uuid, Uuid)>,
    Json(body): Json<UpstreamRefBody>,
) -> ApiResult<(axum::http::StatusCode, Json<serde_json::Value>)> {
    let product_id = wp_product_id(&state, work_package_id, &caller).await?;
    // 判据必须属于该 WP（越界引用按未找到处理，不泄露其他 WP 数据）。
    let owned: Option<Uuid> = sqlx::query_scalar(
        "SELECT id FROM delivery.work_package_outcome_criterion \
         WHERE id = $1 AND work_package_id = $2",
    )
    .bind(criterion_id)
    .bind(work_package_id)
    .fetch_optional(&state.pool)
    .await
    .map_err(ApiError::from)?;
    if owned.is_none() {
        return Err(ApiError::NotFound("outcome criterion not found"));
    }
    // DEV-TASK-140：WP 侧服务参数换 product_id（Requirement 侧语义保留）。
    let id = work_package_traceability::save_upstream_ref(
        &state.pool,
        caller.tenant_id,
        product_id,
        criterion_id,
        body.requirement_id,
        body.requirement_revision_id,
        &body.ac_item_key,
        body.change_reason.as_deref(),
        caller.principal_id,
    )
    .await?;
    Ok((
        axum::http::StatusCode::CREATED,
        Json(serde_json::json!({ "id": id })),
    ))
}

#[derive(Deserialize)]
struct DecompositionRefBody {
    parent_criterion_id: Uuid,
    #[serde(default)]
    change_reason: Option<String>,
}

async fn save_decomposition_ref(
    State(state): State<AppState>,
    Extension(caller): Extension<AuthedPrincipal>,
    Path((work_package_id, criterion_id)): Path<(Uuid, Uuid)>,
    Json(body): Json<DecompositionRefBody>,
) -> ApiResult<(axum::http::StatusCode, Json<serde_json::Value>)> {
    let product_id = wp_product_id(&state, work_package_id, &caller).await?;
    let owned: Option<Uuid> = sqlx::query_scalar(
        "SELECT id FROM delivery.work_package_outcome_criterion \
         WHERE id = $1 AND work_package_id = $2",
    )
    .bind(criterion_id)
    .bind(work_package_id)
    .fetch_optional(&state.pool)
    .await
    .map_err(ApiError::from)?;
    if owned.is_none() {
        return Err(ApiError::NotFound("outcome criterion not found"));
    }
    // DEV-TASK-140：WP 侧服务参数换 product_id。
    let id = work_package_traceability::save_decomposition_ref(
        &state.pool,
        caller.tenant_id,
        product_id,
        criterion_id,
        body.parent_criterion_id,
        body.change_reason.as_deref(),
        caller.principal_id,
    )
    .await?;
    Ok((
        axum::http::StatusCode::CREATED,
        Json(serde_json::json!({ "id": id })),
    ))
}

#[derive(Deserialize)]
struct DeliveryRefBody {
    outcome_criterion_id: Uuid,
    #[serde(default)]
    change_reason: Option<String>,
}

async fn save_delivery_ref(
    State(state): State<AppState>,
    Extension(caller): Extension<AuthedPrincipal>,
    Path((task_id, criterion_id)): Path<(Uuid, Uuid)>,
    Json(body): Json<DeliveryRefBody>,
) -> ApiResult<(axum::http::StatusCode, Json<serde_json::Value>)> {
    let project_id = task_project_id(&state, task_id, &caller).await?;
    let owned: Option<Uuid> = sqlx::query_scalar(
        "SELECT id FROM delivery.task_acceptance_criterion \
         WHERE id = $1 AND task_id = $2",
    )
    .bind(criterion_id)
    .bind(task_id)
    .fetch_optional(&state.pool)
    .await
    .map_err(ApiError::from)?;
    if owned.is_none() {
        return Err(ApiError::NotFound("task acceptance criterion not found"));
    }
    let id = work_package_traceability::save_delivery_ref(
        &state.pool,
        caller.tenant_id,
        project_id,
        criterion_id,
        body.outcome_criterion_id,
        body.change_reason.as_deref(),
        caller.principal_id,
    )
    .await?;
    Ok((
        axum::http::StatusCode::CREATED,
        Json(serde_json::json!({ "id": id })),
    ))
}

#[derive(Deserialize)]
struct SupportiveBody {
    supportive: bool,
    #[serde(default)]
    reason: Option<String>,
}

async fn mark_supportive(
    State(state): State<AppState>,
    Extension(caller): Extension<AuthedPrincipal>,
    Path((task_id, criterion_id)): Path<(Uuid, Uuid)>,
    Json(body): Json<SupportiveBody>,
) -> ApiResult<axum::http::StatusCode> {
    let project_id = task_project_id(&state, task_id, &caller).await?;
    let owned: Option<Uuid> = sqlx::query_scalar(
        "SELECT id FROM delivery.task_acceptance_criterion \
         WHERE id = $1 AND task_id = $2",
    )
    .bind(criterion_id)
    .bind(task_id)
    .fetch_optional(&state.pool)
    .await
    .map_err(ApiError::from)?;
    if owned.is_none() {
        return Err(ApiError::NotFound("task acceptance criterion not found"));
    }
    work_package_traceability::mark_criterion_supportive(
        &state.pool,
        caller.tenant_id,
        project_id,
        criterion_id,
        body.supportive,
        body.reason.as_deref(),
        caller.principal_id,
    )
    .await?;
    Ok(axum::http::StatusCode::OK)
}

// ─────────────────────────────────────────────── 读：覆盖读模型与检查报告

async fn delivery_status(
    State(state): State<AppState>,
    Extension(caller): Extension<AuthedPrincipal>,
    Path(project_id): Path<Uuid>,
    Query(q): Query<HashMap<String, String>>,
) -> ApiResult<Json<serde_json::Value>> {
    visible_project(&state, project_id, &caller).await?;
    let requirement_id = q
        .get("requirement_id")
        .and_then(|v| Uuid::parse_str(v).ok())
        .ok_or_else(|| ApiError::BadRequest("requirement_id query param required"))?;
    let rows = work_package_traceability::delivery_status_for_requirement(
        &state.pool,
        caller.tenant_id,
        project_id,
        requirement_id,
    )
    .await?;
    Ok(Json(serde_json::json!({ "ac_status": rows })))
}

async fn tr1(
    State(state): State<AppState>,
    Extension(caller): Extension<AuthedPrincipal>,
    Path(project_id): Path<Uuid>,
    Query(q): Query<HashMap<String, String>>,
) -> ApiResult<Json<serde_json::Value>> {
    visible_project(&state, project_id, &caller).await?;
    let requirement_id = q
        .get("requirement_id")
        .and_then(|v| Uuid::parse_str(v).ok())
        .ok_or_else(|| ApiError::BadRequest("requirement_id query param required"))?;
    let rows = work_package_traceability::tr1_report(
        &state.pool,
        caller.tenant_id,
        project_id,
        requirement_id,
    )
    .await?;
    Ok(Json(serde_json::json!({ "tr1_report": rows })))
}

async fn tr2(
    State(state): State<AppState>,
    Extension(caller): Extension<AuthedPrincipal>,
    Path(project_id): Path<Uuid>,
    Query(q): Query<HashMap<String, String>>,
) -> ApiResult<Json<serde_json::Value>> {
    visible_project(&state, project_id, &caller).await?;
    let work_package_id = q
        .get("work_package_id")
        .and_then(|v| Uuid::parse_str(v).ok())
        .ok_or_else(|| ApiError::BadRequest("work_package_id query param required"))?;
    // DEV-TASK-140：WP 侧换 product 锚——目标 WP 归属 Product + Product 成员
    // 可见性（wp_product_id 内闸）；路径 Project 保持 Requirement 侧上下文
    // 可见性闸（双侧独立 404，不泄露存在性）。
    let product_id = wp_product_id(&state, work_package_id, &caller).await?;
    let rows = work_package_traceability::tr2_report(
        &state.pool,
        caller.tenant_id,
        product_id,
        work_package_id,
    )
    .await?;
    Ok(Json(serde_json::json!({ "tr2_report": rows })))
}

#[derive(Deserialize)]
struct ImpactBody {
    requirement_id: Uuid,
    from_revision_id: Uuid,
    to_revision_id: Uuid,
}

async fn impact(
    State(state): State<AppState>,
    Extension(caller): Extension<AuthedPrincipal>,
    Path(project_id): Path<Uuid>,
    Json(body): Json<ImpactBody>,
) -> ApiResult<Json<serde_json::Value>> {
    visible_project(&state, project_id, &caller).await?;
    let rows = work_package_traceability::impact_of_requirement_revision_change(
        &state.pool,
        caller.tenant_id,
        project_id,
        body.requirement_id,
        body.from_revision_id,
        body.to_revision_id,
    )
    .await?;
    Ok(Json(serde_json::json!({ "impact": rows })))
}

async fn deliverers(
    State(state): State<AppState>,
    Extension(caller): Extension<AuthedPrincipal>,
    Path(project_id): Path<Uuid>,
    Query(q): Query<HashMap<String, String>>,
) -> ApiResult<Json<serde_json::Value>> {
    visible_project(&state, project_id, &caller).await?;
    let requirement_id = q
        .get("requirement_id")
        .and_then(|v| Uuid::parse_str(v).ok())
        .ok_or_else(|| ApiError::BadRequest("requirement_id query param required"))?;
    let ac_item_key = q
        .get("ac_item_key")
        .cloned()
        .ok_or_else(|| ApiError::BadRequest("ac_item_key query param required"))?;
    let rows = work_package_traceability::lookup_deliverers_by_item_key(
        &state.pool,
        caller.tenant_id,
        project_id,
        requirement_id,
        &ac_item_key,
    )
    .await?;
    Ok(Json(serde_json::json!({ "deliverers": rows })))
}

async fn ref_mismatches(
    State(state): State<AppState>,
    Extension(caller): Extension<AuthedPrincipal>,
    Path(task_id): Path<Uuid>,
) -> ApiResult<Json<serde_json::Value>> {
    let project_id = task_project_id(&state, task_id, &caller).await?;
    let rows = work_package_traceability::reassignment_mismatch_report(
        &state.pool,
        caller.tenant_id,
        project_id,
        task_id,
    )
    .await?;
    Ok(Json(
        serde_json::json!({ "mismatches": rows.iter().map(|(tc, oc)| serde_json::json!({
            "task_criterion_id": tc,
            "outcome_criterion_id": oc,
        })).collect::<Vec<_>>() }),
    ))
}

pub(crate) fn router() -> axum::Router<AppState> {
    use axum::routing::{get, post};
    axum::Router::new()
        .route(
            "/v1/pm/work-packages/{work_package_id}/criteria/{criterion_id}/upstream-refs",
            post(save_upstream_ref),
        )
        .route(
            "/v1/pm/work-packages/{work_package_id}/criteria/{criterion_id}/decomposition-refs",
            post(save_decomposition_ref),
        )
        .route(
            "/v1/pm/tasks/{task_id}/criteria/{criterion_id}/delivery-refs",
            post(save_delivery_ref),
        )
        .route(
            "/v1/pm/tasks/{task_id}/criteria/{criterion_id}/supportive",
            post(mark_supportive),
        )
        .route(
            "/v1/pm/projects/{project_id}/traceability/delivery-status",
            get(delivery_status),
        )
        .route("/v1/pm/projects/{project_id}/traceability/tr1", get(tr1))
        .route("/v1/pm/projects/{project_id}/traceability/tr2", get(tr2))
        .route(
            "/v1/pm/projects/{project_id}/traceability/impact",
            post(impact),
        )
        .route(
            "/v1/pm/projects/{project_id}/traceability/deliverers",
            get(deliverers),
        )
        .route(
            "/v1/pm/tasks/{task_id}/delivery-ref-mismatches",
            get(ref_mismatches),
        )
}
