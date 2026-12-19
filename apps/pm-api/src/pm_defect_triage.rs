//! 缺陷分流 REST 面（DEV-TASK-077 增量 3；073 候选稿 §4.2/§5，DEV-决策-011）。
//!
//! 载体 = 既有 Issue（OD-01）；引用保存即 TR5 同型校验；三次对照材料只读
//! 组装（OD-02/OD-04：判定由规划会话作出，AI 只备料）；关闭依据回填挂在
//! 既有 resolve 动作上（OD-05，见 `issue_risk.rs` resolve_issue_handler），
//! 本模块不新增审批闸。

use axum::{
    extract::{Path, State},
    Extension, Json,
};
use uuid::Uuid;

use crate::auth::AuthedPrincipal;
use crate::routes::AppState;
use crate::support::{require_project_visible, ApiError, ApiResult};
use pm_application::defect_triage::{self, RecordTriageVerdictRequest, RegisterDefectRefRequest};

async fn issue_project_id(
    state: &AppState,
    issue_id: Uuid,
    caller: &AuthedPrincipal,
) -> Result<Uuid, ApiError> {
    let project_id: Option<Uuid> =
        sqlx::query_scalar("SELECT project_id FROM delivery.issue WHERE id = $1")
            .bind(issue_id)
            .fetch_optional(&state.pool)
            .await
            .map_err(ApiError::from)?;
    match project_id {
        Some(pid) => {
            require_project_visible(&state.pool, pid, caller).await?;
            Ok(pid)
        }
        None => Err(ApiError::NotFound("issue not found")),
    }
}

async fn register_defect_ref(
    State(state): State<AppState>,
    Extension(caller): Extension<AuthedPrincipal>,
    Path(issue_id): Path<Uuid>,
    Json(body): Json<RegisterDefectRefRequest>,
) -> ApiResult<(axum::http::StatusCode, Json<serde_json::Value>)> {
    let project_id = issue_project_id(&state, issue_id, &caller).await?;
    let id = defect_triage::register_defect_ref(
        &state.pool,
        caller.tenant_id,
        project_id,
        issue_id,
        &body,
        caller.principal_id,
    )
    .await?;
    Ok((
        axum::http::StatusCode::CREATED,
        Json(serde_json::json!({ "id": id })),
    ))
}

async fn list_defect_refs(
    State(state): State<AppState>,
    Extension(caller): Extension<AuthedPrincipal>,
    Path(issue_id): Path<Uuid>,
) -> ApiResult<Json<serde_json::Value>> {
    let project_id = issue_project_id(&state, issue_id, &caller).await?;
    let rows = defect_triage::list_defect_refs(&state.pool, caller.tenant_id, project_id, issue_id)
        .await?;
    Ok(Json(serde_json::json!({ "items": rows })))
}

async fn record_triage(
    State(state): State<AppState>,
    Extension(caller): Extension<AuthedPrincipal>,
    Path(issue_id): Path<Uuid>,
    Json(body): Json<RecordTriageVerdictRequest>,
) -> ApiResult<(axum::http::StatusCode, Json<serde_json::Value>)> {
    let project_id = issue_project_id(&state, issue_id, &caller).await?;
    let id = defect_triage::record_triage_verdict(
        &state.pool,
        caller.tenant_id,
        project_id,
        issue_id,
        &body,
        caller.principal_id,
    )
    .await?;
    Ok((
        axum::http::StatusCode::CREATED,
        Json(serde_json::json!({ "id": id })),
    ))
}

async fn list_triage(
    State(state): State<AppState>,
    Extension(caller): Extension<AuthedPrincipal>,
    Path(issue_id): Path<Uuid>,
) -> ApiResult<Json<serde_json::Value>> {
    let project_id = issue_project_id(&state, issue_id, &caller).await?;
    let rows =
        defect_triage::list_triage_records(&state.pool, caller.tenant_id, project_id, issue_id)
            .await?;
    Ok(Json(serde_json::json!({ "items": rows })))
}

async fn triage_materials(
    State(state): State<AppState>,
    Extension(caller): Extension<AuthedPrincipal>,
    Path(ref_id): Path<Uuid>,
) -> ApiResult<Json<serde_json::Value>> {
    let project_id: Option<Uuid> =
        sqlx::query_scalar("SELECT project_id FROM delivery.defect_ref WHERE id = $1")
            .bind(ref_id)
            .fetch_optional(&state.pool)
            .await
            .map_err(ApiError::from)?;
    let Some(project_id) = project_id else {
        return Err(ApiError::NotFound("defect ref not found"));
    };
    require_project_visible(&state.pool, project_id, &caller).await?;
    let materials =
        defect_triage::triage_materials_for_ref(&state.pool, caller.tenant_id, project_id, ref_id)
            .await?;
    Ok(Json(serde_json::json!({ "materials": materials })))
}

pub(crate) fn router() -> axum::Router<AppState> {
    use axum::routing::{get, post};
    axum::Router::new()
        .route(
            "/v1/pm/issues/{issue_id}/defect-refs",
            get(list_defect_refs).post(register_defect_ref),
        )
        .route(
            "/v1/pm/issues/{issue_id}/triage",
            get(list_triage).post(record_triage),
        )
        .route(
            "/v1/pm/defect-refs/{ref_id}/materials",
            get(triage_materials),
        )
}
