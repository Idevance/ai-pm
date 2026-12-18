//! WorkPackage REST 面（DEV-TASK-075 增量 5；DEV-计划-002 §4、DEV-决策-010/011 授权链）。
//!
//! 全部走 `require_project_visible`（§26：项目成员 = 普通操作授权边界）；
//! 评估与 Reopen 是确定性/受控转换，不新增审批闸（DEV-决策-003 §25/§26）；
//! 正式里程碑验收（SignAcceptance 红线闸）不在本模块。

use axum::{
    extract::{Path, State},
    Extension, Json,
};
use uuid::Uuid;

use crate::auth::AuthedPrincipal;
use crate::routes::AppState;
use crate::support::require_project_visible;
use pm_application::work_package::{
    self, CreateWorkPackageRequest, OutcomeCriterionInput, RealizesPin,
};
use pm_application::work_package_evaluation::{self, RecordEvidenceRequest};

async fn wp_project_id(
    state: &AppState,
    work_package_id: Uuid,
    caller: &AuthedPrincipal,
) -> Result<Uuid, crate::support::ApiError> {
    let project_id: Option<Uuid> =
        sqlx::query_scalar("SELECT project_id FROM delivery.work_package WHERE id = $1")
            .bind(work_package_id)
            .fetch_optional(&state.pool)
            .await
            .map_err(crate::support::ApiError::from)?;
    match project_id {
        Some(pid) => {
            require_project_visible(&state.pool, pid, caller).await?;
            Ok(pid)
        }
        None => Err(crate::support::ApiError::NotFound("work package not found")),
    }
}

async fn create_work_package(
    State(state): State<AppState>,
    Extension(caller): Extension<AuthedPrincipal>,
    Path(project_id): Path<Uuid>,
    Json(body): Json<CreateWorkPackageRequest>,
) -> ApiResult<(axum::http::StatusCode, Json<serde_json::Value>)> {
    require_project_visible(&state.pool, project_id, &caller).await?;
    let view = work_package::create_work_package(
        &state.pool,
        caller.tenant_id,
        project_id,
        body,
        &state.knowledge,
        caller.principal_id,
    )
    .await?;
    Ok((
        axum::http::StatusCode::CREATED,
        Json(serde_json::json!({ "work_package": view })),
    ))
}

async fn get_work_package(
    State(state): State<AppState>,
    Extension(caller): Extension<AuthedPrincipal>,
    Path(work_package_id): Path<Uuid>,
) -> ApiResult<Json<serde_json::Value>> {
    let project_id = wp_project_id(&state, work_package_id, &caller).await?;
    let view =
        work_package::view_of(&state.pool, caller.tenant_id, project_id, work_package_id).await?;
    let criteria: Vec<serde_json::Value> = sqlx::query_as(
        "SELECT c.criterion_key, c.ordinal, c.required, c.criterion_ref, \
                c.verification_kind, c.criterion_definition_hash \
         FROM delivery.work_package_outcome_criterion c \
         JOIN delivery.work_package w \
           ON w.project_id = c.project_id AND w.id = c.work_package_id \
         WHERE c.work_package_revision_id = w.current_revision_id AND w.id = $1 \
         ORDER BY c.ordinal",
    )
    .bind(work_package_id)
    .fetch_all(&state.pool)
    .await?
    .into_iter()
    .map(
        |(key, ordinal, required, criterion_ref, kind, hash): (
            String,
            i32,
            bool,
            Option<String>,
            Option<String>,
            Option<String>,
        )| {
            serde_json::json!({
                "criterion_key": key, "ordinal": ordinal, "required": required,
                "criterion_ref": criterion_ref, "verification_kind": kind,
                "criterion_definition_hash": hash
            })
        },
    )
    .collect();
    Ok(Json(serde_json::json!({
        "work_package": view, "criteria": criteria
    })))
}

async fn create_wp_revision(
    State(state): State<AppState>,
    Extension(caller): Extension<AuthedPrincipal>,
    Path(work_package_id): Path<Uuid>,
    Json(body): Json<serde_json::Value>,
) -> ApiResult<Json<serde_json::Value>> {
    let project_id = wp_project_id(&state, work_package_id, &caller).await?;
    let markdown = body["markdown"].as_str().unwrap_or_default().to_string();
    let change_reason = body["change_reason"].as_str().map(str::to_string);
    let expected: i64 =
        body["expected_aggregate_revision"]
            .as_i64()
            .ok_or(crate::support::ApiError::NotFound(
                "expected_aggregate_revision is required",
            ))?;
    let criteria: Vec<OutcomeCriterionInput> = serde_json::from_value(body["criteria"].clone())
        .map_err(|e| {
            crate::support::ApiError::NotFound(Box::leak(
                format!("invalid criteria: {e}").into_boxed_str(),
            ))
        })?;
    let (revision_id, revision_no) = work_package::create_revision(
        &state.pool,
        caller.tenant_id,
        project_id,
        work_package_id,
        &markdown,
        change_reason.as_deref(),
        &criteria,
        expected,
        &state.knowledge,
        caller.principal_id,
    )
    .await?;
    Ok(Json(serde_json::json!({
        "revision": { "id": revision_id, "revision_no": revision_no }
    })))
}

async fn pin_realizes(
    State(state): State<AppState>,
    Extension(caller): Extension<AuthedPrincipal>,
    Path(work_package_id): Path<Uuid>,
    Json(body): Json<RealizesPin>,
) -> ApiResult<axum::http::StatusCode> {
    let project_id = wp_project_id(&state, work_package_id, &caller).await?;
    work_package::pin_realizes(
        &state.pool,
        caller.tenant_id,
        project_id,
        work_package_id,
        &body,
        caller.principal_id,
    )
    .await?;
    Ok(axum::http::StatusCode::OK)
}

async fn assign_task(
    State(state): State<AppState>,
    Extension(caller): Extension<AuthedPrincipal>,
    Path((work_package_id, task_id)): Path<(Uuid, Uuid)>,
    Json(body): Json<serde_json::Value>,
) -> ApiResult<axum::http::StatusCode> {
    let project_id = wp_project_id(&state, work_package_id, &caller).await?;
    let task_project: Option<Uuid> =
        sqlx::query_scalar("SELECT project_id FROM delivery.task WHERE id = $1")
            .bind(task_id)
            .fetch_optional(&state.pool)
            .await
            .map_err(crate::support::ApiError::from)?;
    if task_project.as_ref() != Some(&project_id) {
        return Err(crate::support::ApiError::NotFound("task not found"));
    }
    work_package::assign_primary_task(
        &state.pool,
        caller.tenant_id,
        project_id,
        task_id,
        work_package_id,
        body["reason"].as_str(),
        caller.principal_id,
    )
    .await?;
    Ok(axum::http::StatusCode::OK)
}

async fn record_evidence(
    State(state): State<AppState>,
    Extension(caller): Extension<AuthedPrincipal>,
    Path(work_package_id): Path<Uuid>,
    Json(mut body): Json<serde_json::Value>,
) -> ApiResult<Json<serde_json::Value>> {
    let project_id = wp_project_id(&state, work_package_id, &caller).await?;
    body["work_package_id"] = serde_json::json!(work_package_id);
    let req: RecordEvidenceRequest = serde_json::from_value(body).map_err(|e| {
        crate::support::ApiError::NotFound(Box::leak(
            format!("invalid evidence: {e}").into_boxed_str(),
        ))
    })?;
    let evidence_id = work_package_evaluation::record_evidence(
        &state.pool,
        caller.tenant_id,
        project_id,
        req,
        caller.principal_id,
    )
    .await?;
    Ok(Json(serde_json::json!({ "evidence_id": evidence_id })))
}

async fn run_evaluation(
    State(state): State<AppState>,
    Extension(caller): Extension<AuthedPrincipal>,
    Path(work_package_id): Path<Uuid>,
    Json(body): Json<serde_json::Value>,
) -> ApiResult<Json<serde_json::Value>> {
    let project_id = wp_project_id(&state, work_package_id, &caller).await?;
    let expected: i64 =
        body["expected_aggregate_revision"]
            .as_i64()
            .ok_or(crate::support::ApiError::NotFound(
                "expected_aggregate_revision is required",
            ))?;
    let operation_id = body["operation_id"]
        .as_str()
        .unwrap_or("evaluation")
        .to_string();
    let view = work_package_evaluation::run_evaluation(
        &state.pool,
        caller.tenant_id,
        project_id,
        work_package_id,
        expected,
        &operation_id,
        caller.principal_id,
    )
    .await?;
    Ok(Json(serde_json::json!({ "evaluation": view })))
}

async fn reopen_work_package(
    State(state): State<AppState>,
    Extension(caller): Extension<AuthedPrincipal>,
    Path(work_package_id): Path<Uuid>,
    Json(body): Json<serde_json::Value>,
) -> ApiResult<axum::http::StatusCode> {
    let project_id = wp_project_id(&state, work_package_id, &caller).await?;
    let expected: i64 =
        body["expected_aggregate_revision"]
            .as_i64()
            .ok_or(crate::support::ApiError::NotFound(
                "expected_aggregate_revision is required",
            ))?;
    let reason = body["reason"].as_str().unwrap_or_default();
    work_package_evaluation::reopen(
        &state.pool,
        caller.tenant_id,
        project_id,
        work_package_id,
        reason,
        expected,
        caller.principal_id,
    )
    .await?;
    Ok(axum::http::StatusCode::OK)
}

use crate::support::ApiResult;

pub(crate) fn router() -> axum::Router<AppState> {
    use axum::routing::{get, post};
    axum::Router::new()
        .route(
            "/v1/pm/projects/{project_id}/work-packages",
            post(create_work_package),
        )
        .route(
            "/v1/pm/work-packages/{work_package_id}",
            get(get_work_package),
        )
        .route(
            "/v1/pm/work-packages/{work_package_id}/revisions",
            post(create_wp_revision),
        )
        .route(
            "/v1/pm/work-packages/{work_package_id}/realizes",
            post(pin_realizes),
        )
        .route(
            "/v1/pm/work-packages/{work_package_id}/tasks/{task_id}",
            post(assign_task),
        )
        .route(
            "/v1/pm/work-packages/{work_package_id}/evidence",
            post(record_evidence),
        )
        .route(
            "/v1/pm/work-packages/{work_package_id}/evaluations",
            post(run_evaluation),
        )
        .route(
            "/v1/pm/work-packages/{work_package_id}/reopen",
            post(reopen_work_package),
        )
}
