//! 里程碑验收 REST 面（DEV-TASK-081 增量 1：验收基线提议/批准）。
//!
//! 基线提议与批准都是人类门（DEV-计划-005 §6.4 / DEV-决策-003 §27：任一
//! 活跃人类项目成员一次确认）；批准以预期 content_hash 乐观核验并与
//! `current_acceptance_revision_id` 指针切换同事务。正式验收（SignAcceptance
//! 红线）在增量 2 接线，不在本模块。

use axum::{
    extract::{Path, State},
    Extension, Json,
};
use serde::Deserialize;
use uuid::Uuid;

use crate::auth::AuthedPrincipal;
use crate::routes::AppState;
use crate::support::{require_project_visible, ApiError, ApiResult};
use pm_application::work_package_milestone_acceptance::{self, ProposeAcceptanceBaselineRequest};

async fn milestone_project_id(
    state: &AppState,
    milestone_id: Uuid,
    caller: &AuthedPrincipal,
) -> Result<Uuid, ApiError> {
    let project_id: Option<Uuid> =
        sqlx::query_scalar("SELECT project_id FROM delivery.milestone WHERE id = $1")
            .bind(milestone_id)
            .fetch_optional(&state.pool)
            .await
            .map_err(ApiError::from)?;
    match project_id {
        Some(pid) => {
            require_project_visible(&state.pool, pid, caller).await?;
            Ok(pid)
        }
        None => Err(ApiError::NotFound("milestone not found")),
    }
}

async fn propose_baseline(
    State(state): State<AppState>,
    Extension(caller): Extension<AuthedPrincipal>,
    Path(milestone_id): Path<Uuid>,
    Json(body): Json<ProposeAcceptanceBaselineRequest>,
) -> ApiResult<(axum::http::StatusCode, Json<serde_json::Value>)> {
    let project_id = milestone_project_id(&state, milestone_id, &caller).await?;
    let revision_id = work_package_milestone_acceptance::propose_acceptance_baseline(
        &state.pool,
        caller.tenant_id,
        project_id,
        milestone_id,
        &body,
        caller.principal_id,
    )
    .await?;
    Ok((
        axum::http::StatusCode::CREATED,
        Json(serde_json::json!({ "acceptance_revision_id": revision_id })),
    ))
}

#[derive(Deserialize)]
struct ApproveBaselineBody {
    expected_content_hash: String,
}

async fn approve_baseline(
    State(state): State<AppState>,
    Extension(caller): Extension<AuthedPrincipal>,
    Path((milestone_id, acceptance_revision_id)): Path<(Uuid, Uuid)>,
    Json(body): Json<ApproveBaselineBody>,
) -> ApiResult<axum::http::StatusCode> {
    let project_id = milestone_project_id(&state, milestone_id, &caller).await?;
    work_package_milestone_acceptance::approve_acceptance_baseline(
        &state.pool,
        caller.tenant_id,
        project_id,
        milestone_id,
        acceptance_revision_id,
        &body.expected_content_hash,
        caller.principal_id,
    )
    .await?;
    Ok(axum::http::StatusCode::OK)
}

async fn list_baselines(
    State(state): State<AppState>,
    Extension(caller): Extension<AuthedPrincipal>,
    Path(milestone_id): Path<Uuid>,
) -> ApiResult<Json<serde_json::Value>> {
    let project_id = milestone_project_id(&state, milestone_id, &caller).await?;
    let (revisions, criteria) = work_package_milestone_acceptance::list_acceptance_baselines(
        &state.pool,
        caller.tenant_id,
        project_id,
        milestone_id,
    )
    .await?;
    Ok(Json(
        serde_json::json!({ "revisions": revisions, "criteria": criteria }),
    ))
}

#[derive(Deserialize)]
struct ReopenBody {
    reason: String,
    expected_revision: i64,
}

async fn reopen_milestone(
    State(state): State<AppState>,
    Extension(caller): Extension<AuthedPrincipal>,
    Path(milestone_id): Path<Uuid>,
    Json(body): Json<ReopenBody>,
) -> ApiResult<Json<serde_json::Value>> {
    let project_id = milestone_project_id(&state, milestone_id, &caller).await?;
    let resulting_revision = work_package_milestone_acceptance::reopen_milestone(
        &state.pool,
        caller.tenant_id,
        project_id,
        milestone_id,
        &body.reason,
        body.expected_revision,
        caller.principal_id,
    )
    .await?;
    Ok(Json(
        serde_json::json!({ "resulting_revision": resulting_revision }),
    ))
}

async fn list_acceptances(
    State(state): State<AppState>,
    Extension(caller): Extension<AuthedPrincipal>,
    Path(milestone_id): Path<Uuid>,
) -> ApiResult<Json<serde_json::Value>> {
    let project_id = milestone_project_id(&state, milestone_id, &caller).await?;
    let (records, evidence) = work_package_milestone_acceptance::list_acceptances(
        &state.pool,
        caller.tenant_id,
        project_id,
        milestone_id,
    )
    .await?;
    Ok(Json(
        serde_json::json!({ "acceptances": records, "evidence": evidence }),
    ))
}

pub(crate) fn router() -> axum::Router<AppState> {
    use axum::routing::{get, post};
    axum::Router::new()
        .route(
            "/v1/pm/milestones/{milestone_id}/acceptance-revisions",
            get(list_baselines).post(propose_baseline),
        )
        .route(
            "/v1/pm/milestones/{milestone_id}/acceptance-revisions/{acceptance_revision_id}/approve",
            post(approve_baseline),
        )
        .route(
            "/v1/pm/milestones/{milestone_id}/reopen",
            post(reopen_milestone),
        )
        .route(
            "/v1/pm/milestones/{milestone_id}/acceptances",
            get(list_acceptances),
        )
}
