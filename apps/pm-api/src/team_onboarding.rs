//! Team Onboarding HTTP 面（设计稿 `docs/team-onboarding/`，产品裁决 2026-11-06；
//! P4-ORG Phase 2：Team 面锚切换 core.team / team_id，守卫 = guard_team）。
//!
//! 错误契约：`{message}` 单字段（support.rs 口径）；邀请域的终态错误使用稳定
//! machine message（`invitation_expired` / `invitation_revoked` /
//! `invitation_already_accepted` / `invitation_link_exhausted` /
//! `email_mismatch` / `invitation_tenant_mismatch` / `team_suspended` /
//! `invitation_not_found` / `slug_already_taken` / `pending_invitation_exists` /
//! `team_already_exists`），前端据其渲染结果态（设计稿 Screen 07）。
//! 申请域（DEV-TASK-156）machine message：`no_team_to_apply` /
//! `application_not_found` / `application_already_pending` /
//! `application_already_decided` / `already_member`。

use axum::{
    extract::{Path, Query, State},
    response::{IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use pm_application::team_onboarding as svc;
use pm_application::team_onboarding::TeamOnboardingError;
use serde_json::json;
use uuid::Uuid;

use crate::auth::AuthedPrincipal;
use crate::routes::AppState;
use crate::team_llm_guard::err_not_found;

pub(crate) fn router() -> Router<AppState> {
    Router::new()
        // 建团（认领当前 token 租户）：自助路径，未激活 principal 可调。
        .route("/v1/pm/teams", post(create_team_handler))
        // 团队档案：成员读 / Team Owner 写。
        .route(
            "/v1/pm/teams/{team_id}",
            get(team_profile_handler).patch(update_team_handler),
        )
        // 邮箱邀请管理（Team Owner）。
        .route(
            "/v1/pm/teams/{team_id}/invitations",
            get(list_invitations_handler).post(create_invitation_handler),
        )
        .route(
            "/v1/pm/teams/{team_id}/invitations/{invitation_id}/revoke",
            post(revoke_invitation_handler),
        )
        // 邀请链接管理（Team Owner）。
        .route(
            "/v1/pm/teams/{team_id}/invitation-links",
            get(list_links_handler).post(create_link_handler),
        )
        .route(
            "/v1/pm/teams/{team_id}/invitation-links/{link_id}/revoke",
            post(revoke_link_handler),
        )
        // 自助：预览 + 接受（未激活 principal 可调，仍需 bearer）。
        .route(
            "/v1/pm/invitations/preview",
            get(preview_invitation_handler),
        )
        .route("/v1/pm/invitations/accept", post(accept_invitation_handler))
        .route("/v1/pm/invitation-links/preview", get(preview_link_handler))
        .route("/v1/pm/invitation-links/accept", post(accept_link_handler))
        // 申请-审批制（DEV-TASK-156）：申请人自助 + Owner 决断。
        // V1 一租户一团：apply 由服务端解析 caller 租户的团队（无 team_id 入参）。
        .route("/v1/pm/teams/apply", post(apply_handler))
        .route(
            "/v1/pm/teams/{team_id}/applications",
            get(list_applications_handler),
        )
        .route(
            "/v1/pm/teams/{team_id}/applications/{application_id}/approve",
            post(approve_application_handler),
        )
        .route(
            "/v1/pm/teams/{team_id}/applications/{application_id}/reject",
            post(reject_application_handler),
        )
        .route(
            "/v1/pm/applications/{application_id}/withdraw",
            post(withdraw_application_handler),
        )
        .route("/v1/pm/applications/mine", get(my_applications_handler))
}

/// 服务错误 → HTTP。稳定 machine message 直接透传（见模块头契约）。
fn api_err(err: TeamOnboardingError) -> Response {
    use axum::http::StatusCode;
    let message = err.to_string();
    let status = match &err {
        TeamOnboardingError::NotFound
        | TeamOnboardingError::InvitationNotFound
        | TeamOnboardingError::NoTeamToApply
        | TeamOnboardingError::ApplicationNotFound => StatusCode::NOT_FOUND,
        TeamOnboardingError::Validation(_) => StatusCode::BAD_REQUEST,
        TeamOnboardingError::Conflict(_)
        | TeamOnboardingError::Expired
        | TeamOnboardingError::Revoked
        | TeamOnboardingError::AlreadyAccepted
        | TeamOnboardingError::Exhausted => StatusCode::CONFLICT,
        TeamOnboardingError::Forbidden(_) => StatusCode::FORBIDDEN,
        TeamOnboardingError::Db(e) => {
            tracing::error!(error = %e, "team onboarding db error");
            StatusCode::INTERNAL_SERVER_ERROR
        }
    };
    (status, axum::Json(json!({ "message": message }))).into_response()
}

fn internal(e: axum::Error) -> Response {
    tracing::error!(error = %e, "team onboarding handler error");
    (
        axum::http::StatusCode::INTERNAL_SERVER_ERROR,
        axum::Json(json!({ "message": "internal error" })),
    )
        .into_response()
}

// ─────────────────────────────────────────────────────────── 建团

async fn create_team_handler(
    State(state): State<AppState>,
    axum::Extension(caller): axum::Extension<AuthedPrincipal>,
    Json(req): Json<svc::CreateTeamRequest>,
) -> Response {
    match svc::create_team(
        &state.pool,
        &caller.audit_actor(),
        caller.principal_id,
        caller.tenant_id,
        req,
        crate::team_llm_guard::caller_scope(&caller),
    )
    .await
    {
        Ok(team) => (axum::http::StatusCode::CREATED, Json(team)).into_response(),
        Err(err) => api_err(err),
    }
}

// ─────────────────────────────────────────────────────────── 团队档案

async fn team_profile_handler(
    State(state): State<AppState>,
    axum::Extension(caller): axum::Extension<AuthedPrincipal>,
    Path(team_id): Path<Uuid>,
) -> Response {
    if let Err(resp) = crate::team_llm_guard::guard_team(&caller, &state.pool, team_id).await {
        return resp;
    }
    // DEV-TASK-046：Team-wide 档案读 = 可信交互人类 + 有效成员（服务层收口，
    // 非成员/机器通道同回 404）。
    match svc::team_profile(
        &state.pool,
        team_id,
        caller.principal_id,
        crate::team_llm_guard::caller_scope(&caller),
    )
    .await
    {
        Ok(Some(team)) => (axum::http::StatusCode::OK, Json(team)).into_response(),
        Ok(None) => err_not_found("tenant not found"),
        Err(e) => internal(axum::Error::new(e)),
    }
}

async fn update_team_handler(
    State(state): State<AppState>,
    axum::Extension(caller): axum::Extension<AuthedPrincipal>,
    Path(team_id): Path<Uuid>,
    Json(req): Json<svc::UpdateTeamRequest>,
) -> Response {
    if let Err(resp) = crate::team_llm_guard::guard_team(&caller, &state.pool, team_id).await {
        return resp;
    }
    if !caller.is_admin {
        return crate::team_llm_guard::err_forbidden("team owner required");
    }
    match svc::update_team_profile(
        &state.pool,
        &caller.audit_actor(),
        team_id,
        req,
        crate::team_llm_guard::caller_scope(&caller),
    )
    .await
    {
        Ok(team) => (axum::http::StatusCode::OK, Json(team)).into_response(),
        Err(err) => api_err(err),
    }
}

// ─────────────────────────────────────────────────────────── 邮箱邀请

async fn create_invitation_handler(
    State(state): State<AppState>,
    axum::Extension(caller): axum::Extension<AuthedPrincipal>,
    Path(team_id): Path<Uuid>,
    Json(req): Json<svc::CreateInvitationRequest>,
) -> Response {
    if let Err(resp) = crate::team_llm_guard::guard_team(&caller, &state.pool, team_id).await {
        return resp;
    }
    if !caller.is_admin {
        return crate::team_llm_guard::err_forbidden("team owner required");
    }
    match svc::create_invitation(
        &state.pool,
        &caller.audit_actor(),
        team_id,
        req,
        crate::team_llm_guard::caller_scope(&caller),
    )
    .await
    {
        Ok(created) => (axum::http::StatusCode::CREATED, Json(created)).into_response(),
        Err(err) => api_err(err),
    }
}

async fn list_invitations_handler(
    State(state): State<AppState>,
    axum::Extension(caller): axum::Extension<AuthedPrincipal>,
    Path(team_id): Path<Uuid>,
) -> Response {
    if let Err(resp) = crate::team_llm_guard::guard_team(&caller, &state.pool, team_id).await {
        return resp;
    }
    if !caller.is_admin {
        return crate::team_llm_guard::err_forbidden("team owner required");
    }
    match svc::list_invitations(
        &state.pool,
        team_id,
        crate::team_llm_guard::caller_scope(&caller),
    )
    .await
    {
        Ok(rows) => (axum::http::StatusCode::OK, Json(rows)).into_response(),
        Err(e) => internal(axum::Error::new(e)),
    }
}

async fn revoke_invitation_handler(
    State(state): State<AppState>,
    axum::Extension(caller): axum::Extension<AuthedPrincipal>,
    Path((team_id, invitation_id)): Path<(Uuid, Uuid)>,
) -> Response {
    if let Err(resp) = crate::team_llm_guard::guard_team(&caller, &state.pool, team_id).await {
        return resp;
    }
    if !caller.is_admin {
        return crate::team_llm_guard::err_forbidden("team owner required");
    }
    match svc::revoke_invitation(
        &state.pool,
        &caller.audit_actor(),
        team_id,
        invitation_id,
        crate::team_llm_guard::caller_scope(&caller),
    )
    .await
    {
        Ok(()) => (
            axum::http::StatusCode::OK,
            Json(json!({ "id": invitation_id, "status": "REVOKED" })),
        )
            .into_response(),
        Err(err) => api_err(err),
    }
}

// ─────────────────────────────────────────────────────────── 邀请链接

async fn create_link_handler(
    State(state): State<AppState>,
    axum::Extension(caller): axum::Extension<AuthedPrincipal>,
    Path(team_id): Path<Uuid>,
    Json(req): Json<svc::CreateLinkRequest>,
) -> Response {
    if let Err(resp) = crate::team_llm_guard::guard_team(&caller, &state.pool, team_id).await {
        return resp;
    }
    if !caller.is_admin {
        return crate::team_llm_guard::err_forbidden("team owner required");
    }
    match svc::create_invitation_link(
        &state.pool,
        &caller.audit_actor(),
        team_id,
        req,
        crate::team_llm_guard::caller_scope(&caller),
    )
    .await
    {
        Ok(created) => (axum::http::StatusCode::CREATED, Json(created)).into_response(),
        Err(err) => api_err(err),
    }
}

async fn list_links_handler(
    State(state): State<AppState>,
    axum::Extension(caller): axum::Extension<AuthedPrincipal>,
    Path(team_id): Path<Uuid>,
) -> Response {
    if let Err(resp) = crate::team_llm_guard::guard_team(&caller, &state.pool, team_id).await {
        return resp;
    }
    if !caller.is_admin {
        return crate::team_llm_guard::err_forbidden("team owner required");
    }
    match svc::list_invitation_links(
        &state.pool,
        team_id,
        crate::team_llm_guard::caller_scope(&caller),
    )
    .await
    {
        Ok(rows) => (axum::http::StatusCode::OK, Json(rows)).into_response(),
        Err(e) => internal(axum::Error::new(e)),
    }
}

async fn revoke_link_handler(
    State(state): State<AppState>,
    axum::Extension(caller): axum::Extension<AuthedPrincipal>,
    Path((team_id, link_id)): Path<(Uuid, Uuid)>,
) -> Response {
    if let Err(resp) = crate::team_llm_guard::guard_team(&caller, &state.pool, team_id).await {
        return resp;
    }
    if !caller.is_admin {
        return crate::team_llm_guard::err_forbidden("team owner required");
    }
    match svc::revoke_invitation_link(
        &state.pool,
        &caller.audit_actor(),
        team_id,
        link_id,
        crate::team_llm_guard::caller_scope(&caller),
    )
    .await
    {
        Ok(()) => (
            axum::http::StatusCode::OK,
            Json(json!({ "id": link_id, "status": "REVOKED" })),
        )
            .into_response(),
        Err(err) => api_err(err),
    }
}

// ─────────────────────────────────────────────────────────── 自助面

#[derive(Debug, serde::Deserialize)]
struct TokenQuery {
    token: String,
}

async fn preview_invitation_handler(
    State(state): State<AppState>,
    Query(q): Query<TokenQuery>,
) -> Response {
    match svc::preview_invitation(&state.pool, &q.token).await {
        Ok(Some(preview)) => (axum::http::StatusCode::OK, Json(preview)).into_response(),
        Ok(None) => err_not_found("invitation_not_found"),
        Err(e) => internal(axum::Error::new(e)),
    }
}

async fn accept_invitation_handler(
    State(state): State<AppState>,
    axum::Extension(caller): axum::Extension<AuthedPrincipal>,
    Json(req): Json<svc::AcceptInvitationRequest>,
) -> Response {
    match svc::accept_invitation(
        &state.pool,
        &caller.audit_actor(),
        caller.principal_id,
        caller.tenant_id,
        req,
        crate::team_llm_guard::caller_scope(&caller),
    )
    .await
    {
        Ok(outcome) => (axum::http::StatusCode::OK, Json(outcome)).into_response(),
        Err(err) => api_err(err),
    }
}

async fn preview_link_handler(
    State(state): State<AppState>,
    Query(q): Query<TokenQuery>,
) -> Response {
    match svc::preview_invitation_link(&state.pool, &q.token).await {
        Ok(Some(preview)) => (axum::http::StatusCode::OK, Json(preview)).into_response(),
        Ok(None) => err_not_found("invitation_not_found"),
        Err(e) => internal(axum::Error::new(e)),
    }
}

async fn accept_link_handler(
    State(state): State<AppState>,
    axum::Extension(caller): axum::Extension<AuthedPrincipal>,
    Json(req): Json<svc::AcceptLinkRequest>,
) -> Response {
    match svc::accept_invitation_link(
        &state.pool,
        &caller.audit_actor(),
        caller.principal_id,
        caller.tenant_id,
        &req.token,
        crate::team_llm_guard::caller_scope(&caller),
    )
    .await
    {
        Ok(outcome) => (axum::http::StatusCode::OK, Json(outcome)).into_response(),
        Err(err) => api_err(err),
    }
}

// ─────────────────────────────────────────────── 申请-审批制（DEV-TASK-156）

/// `POST /v1/pm/teams/apply`——申请人自助提交（无 team_id 入参：V1 一租户一团，
/// 服务端解析 caller 租户的团队；租户无团队 404 `no_team_to_apply`）。
async fn apply_handler(
    State(state): State<AppState>,
    axum::Extension(caller): axum::Extension<AuthedPrincipal>,
    Json(req): Json<svc::ApplyRequest>,
) -> Response {
    match svc::submit_application(
        &state.pool,
        &caller.audit_actor(),
        caller.principal_id,
        caller.tenant_id,
        req,
        crate::team_llm_guard::caller_scope(&caller),
    )
    .await
    {
        Ok(row) => (axum::http::StatusCode::CREATED, Json(row)).into_response(),
        Err(err) => api_err(err),
    }
}

/// `GET /v1/pm/teams/{team_id}/applications`——Owner 列申请单
/// （pending 优先 + 近期已决，简单态）。
async fn list_applications_handler(
    State(state): State<AppState>,
    axum::Extension(caller): axum::Extension<AuthedPrincipal>,
    Path(team_id): Path<Uuid>,
) -> Response {
    if let Err(resp) = crate::team_llm_guard::guard_team(&caller, &state.pool, team_id).await {
        return resp;
    }
    if !caller.is_admin {
        return crate::team_llm_guard::err_forbidden("team owner required");
    }
    match svc::list_team_applications(
        &state.pool,
        team_id,
        crate::team_llm_guard::caller_scope(&caller),
    )
    .await
    {
        Ok(rows) => (axum::http::StatusCode::OK, Json(rows)).into_response(),
        Err(err) => api_err(err),
    }
}

/// `POST /v1/pm/teams/{team_id}/applications/{id}/approve`——Owner 批准
/// （事务内 approved + 落 team_member + principal 激活 + 审计）。
async fn approve_application_handler(
    State(state): State<AppState>,
    axum::Extension(caller): axum::Extension<AuthedPrincipal>,
    Path((team_id, application_id)): Path<(Uuid, Uuid)>,
) -> Response {
    if let Err(resp) = crate::team_llm_guard::guard_team(&caller, &state.pool, team_id).await {
        return resp;
    }
    if !caller.is_admin {
        return crate::team_llm_guard::err_forbidden("team owner required");
    }
    match svc::approve_application(
        &state.pool,
        &caller.audit_actor(),
        caller.principal_id,
        team_id,
        application_id,
        crate::team_llm_guard::caller_scope(&caller),
    )
    .await
    {
        Ok(outcome) => (axum::http::StatusCode::OK, Json(outcome)).into_response(),
        Err(err) => api_err(err),
    }
}

/// `POST /v1/pm/teams/{team_id}/applications/{id}/reject`——Owner 拒绝。
async fn reject_application_handler(
    State(state): State<AppState>,
    axum::Extension(caller): axum::Extension<AuthedPrincipal>,
    Path((team_id, application_id)): Path<(Uuid, Uuid)>,
) -> Response {
    if let Err(resp) = crate::team_llm_guard::guard_team(&caller, &state.pool, team_id).await {
        return resp;
    }
    if !caller.is_admin {
        return crate::team_llm_guard::err_forbidden("team owner required");
    }
    match svc::reject_application(
        &state.pool,
        &caller.audit_actor(),
        caller.principal_id,
        team_id,
        application_id,
        crate::team_llm_guard::caller_scope(&caller),
    )
    .await
    {
        Ok(()) => (
            axum::http::StatusCode::OK,
            Json(json!({ "id": application_id, "status": "rejected" })),
        )
            .into_response(),
        Err(err) => api_err(err),
    }
}

/// `POST /v1/pm/applications/{id}/withdraw`——申请人撤回自己的 pending。
async fn withdraw_application_handler(
    State(state): State<AppState>,
    axum::Extension(caller): axum::Extension<AuthedPrincipal>,
    Path(application_id): Path<Uuid>,
) -> Response {
    match svc::withdraw_application(
        &state.pool,
        &caller.audit_actor(),
        caller.principal_id,
        application_id,
        crate::team_llm_guard::caller_scope(&caller),
    )
    .await
    {
        Ok(()) => (
            axum::http::StatusCode::OK,
            Json(json!({ "id": application_id, "status": "withdrawn" })),
        )
            .into_response(),
        Err(err) => api_err(err),
    }
}

/// `GET /v1/pm/applications/mine`——申请人查自己的申请状态（前端状态态数据源）。
async fn my_applications_handler(
    State(state): State<AppState>,
    axum::Extension(caller): axum::Extension<AuthedPrincipal>,
) -> Response {
    match svc::my_applications(
        &state.pool,
        caller.principal_id,
        crate::team_llm_guard::caller_scope(&caller),
    )
    .await
    {
        Ok(rows) => (axum::http::StatusCode::OK, Json(rows)).into_response(),
        Err(err) => api_err(err),
    }
}
