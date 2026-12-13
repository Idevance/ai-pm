//! `/v1/pm/teams/{team_id}/llm-providers*`：Team-owned Provider 管理面
//! （设计稿 `docs/ui/smark-pm-team-llm-provider-management-v1.md` §6/§12/§16；
//! DEC-LLM-001~004；核验报告 R-LLM-01 修复载体）。
//!
//! 权限矩阵（§12）：查看/管理/替换凭证/测试/启停/归档/删除全部限
//! Team Owner/Admin（`is_admin` = `tenant_role.is_tenant_admin()`，每请求查库，
//! 降级即时生效）；Project Admin 与 Member 无入口。跨租户一律 404。
//!
//! 旧全局端点 `/v1/pm/llm/providers*`（0007 全局表、零角色守卫）已随 0041
//! 退役——本模块是唯一 Provider 管理入口。
//!
//! 错误体沿用 `/v1/pm/*` 约定：只带 `{message}`；CAS 冲突 409 带
//! `{code, message}`（`conflict()`，与 tenant_members 同款）。

use axum::{
    extract::{Extension, Path, State},
    http::StatusCode,
    response::{IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use serde_json::{json, Value};
use uuid::Uuid;

use pm_application::actor::AuditActor;
use pm_application::team_llm::{
    create_team_provider, delete_team_provider, list_team_providers, replace_team_credential,
    set_project_ai_policy, set_team_provider_status, test_team_provider, update_team_provider,
    CreateTeamProviderRequest, ReplaceCredentialRequest, SetStatusRequest, TeamLlmError,
    UpdateTeamProviderRequest,
};
use pm_application::team_llm_catalog::{
    get_project_ai_policies, set_project_overrides, PolicyItem,
};

use crate::auth::AuthedPrincipal;
use crate::routes::AppState;
use crate::support::repos::guard_query_repo;
use crate::team_llm_guard::{err_forbidden, err_not_found};
use pm_application::repo::GuardQueryRepo;

pub(crate) fn router() -> Router<AppState> {
    Router::new()
        .route(
            "/v1/pm/teams/{team_id}/llm-providers",
            get(list_handler).post(create_handler),
        )
        .route(
            "/v1/pm/teams/{team_id}/llm-providers/{provider_id}",
            axum::routing::patch(update_handler).delete(delete_handler),
        )
        .route(
            "/v1/pm/teams/{team_id}/llm-providers/{provider_id}/test",
            post(test_handler),
        )
        .route(
            "/v1/pm/teams/{team_id}/llm-providers/{provider_id}/credential",
            post(credential_handler),
        )
        .route(
            "/v1/pm/teams/{team_id}/llm-providers/{provider_id}/status",
            post(status_handler),
        )
        // 项目 AI 模型策略（§10.2/§16）：项目在团队范围内指定 Provider。
        .route(
            "/v1/pm/projects/{project_id}/ai-model-policies",
            get(project_policy_handler).put(project_policy_put_handler),
        )
}

/// 项目域守卫（DEV-TASK-049 语义）：项目租户边界 404 → 可信交互人类 403
///（DEV-TASK-044 通道口径）→ **目标 Project 归属 Team 的 Owner**
///（`is_project_manager` 目标关联裁决；Project Member Owner 责任行与任意
/// Team/Tenant admin 标志均不再是授权）。
async fn guard_project_manager(
    state: &AppState,
    caller: &AuthedPrincipal,
    project_id: Uuid,
) -> Result<(), Response> {
    let project_tenant: Option<Uuid> = guard_query_repo(&state.pool)
        .project_tenant(project_id)
        .await
        .ok()
        .flatten();
    if project_tenant.is_none() {
        return Err(err_not_found("project not found"));
    }
    let _ = project_tenant
        .filter(|t| t == &caller.tenant_id)
        .ok_or_else(|| err_not_found("project not found"))?;
    if crate::team_llm_guard::caller_scope(caller)
        != pm_application::authz::CallerScope::TrustedHuman
    {
        return Err(err_forbidden(
            "project administration requires an interactive human session",
        ));
    }
    match pm_application::project_member::is_project_manager(
        &state.pool,
        caller.tenant_id,
        project_id,
        caller.principal_id,
    )
    .await
    {
        Ok(true) => Ok(()),
        Ok(false) => Err(err_forbidden("project manager required")),
        Err(_) => Err(err_not_found("project not found")),
    }
}

#[derive(serde::Deserialize)]
struct ProjectPolicyPutBody {
    /// None = 恢复继承 Team Default（删除指定行）。
    #[serde(default)]
    provider_id: Option<Uuid>,
    #[serde(default)]
    expected_revision: i64,
    /// Role 覆盖批量（model_id=None = 恢复继承 Team）；缺省 = 不动覆盖面
    /// （Phase 3A 语义扩展，任务书 §5）。
    #[serde(default)]
    overrides: Option<Vec<PolicyItem>>,
}

async fn project_policy_handler(
    State(state): State<AppState>,
    Extension(caller): Extension<AuthedPrincipal>,
    Path(project_id): Path<Uuid>,
) -> Response {
    if let Err(resp) = guard_project_manager(&state, &caller, project_id).await {
        return resp;
    }
    // Phase 3A：返回完整视图（Provider 约束 + Role 覆盖 + Team 默认参照）
    match get_project_ai_policies(&state.pool, caller.tenant_id, project_id).await {
        Ok(view) => (StatusCode::OK, Json(view)).into_response(),
        Err(err) => error_response(err),
    }
}

async fn project_policy_put_handler(
    State(state): State<AppState>,
    Extension(caller): Extension<AuthedPrincipal>,
    Path(project_id): Path<Uuid>,
    Json(body): Json<ProjectPolicyPutBody>,
) -> Response {
    if let Err(resp) = guard_project_manager(&state, &caller, project_id).await {
        return resp;
    }
    // Provider 约束原语义不变（None = 恢复继承，CAS）；Role 覆盖可选批量。
    if let Err(err) = set_project_ai_policy(
        &state.pool,
        &audit_actor(&caller),
        caller.tenant_id,
        project_id,
        body.provider_id,
        body.expected_revision,
    )
    .await
    {
        return error_response(err);
    }
    if let Some(overrides) = body.overrides {
        if let Err(err) = set_project_overrides(
            &state.pool,
            &audit_actor(&caller),
            caller.tenant_id,
            project_id,
            overrides,
        )
        .await
        {
            return error_response(err);
        }
    }
    match get_project_ai_policies(&state.pool, caller.tenant_id, project_id).await {
        Ok(view) => (StatusCode::OK, Json(view)).into_response(),
        Err(err) => error_response(err),
    }
}

pub(crate) fn audit_actor(caller: &AuthedPrincipal) -> AuditActor {
    caller.audit_actor()
}

pub(crate) fn error_response(err: TeamLlmError) -> Response {
    let (status, body) = match &err {
        TeamLlmError::NotFound => (
            StatusCode::NOT_FOUND,
            json!({ "message": "provider not found" }),
        ),
        TeamLlmError::Forbidden(message) => (StatusCode::FORBIDDEN, json!({ "message": message })),
        TeamLlmError::Validation(message) => {
            (StatusCode::BAD_REQUEST, json!({ "message": message }))
        }
        TeamLlmError::AdapterUnavailable(message) => (
            StatusCode::BAD_REQUEST,
            json!({ "message": message, "code": "adapter_unavailable" }),
        ),
        TeamLlmError::StatusTransition(message) => (
            StatusCode::CONFLICT,
            json!({ "code": "status_transition", "message": message }),
        ),
        TeamLlmError::ReferencedBy(what) => (
            StatusCode::CONFLICT,
            json!({ "code": "referenced", "message": format!("provider is referenced by {what}") }),
        ),
        TeamLlmError::RevisionConflict { expected, actual } => (
            StatusCode::CONFLICT,
            json!({ "code": "revision_conflict", "message": format!("revision conflict: expected {expected}, actual {actual}"), "actual_revision": actual }),
        ),
        TeamLlmError::SecretKeyMissing => (
            StatusCode::SERVICE_UNAVAILABLE,
            json!({ "message": "AI_PM_SECRET_KEY is not configured; API key cannot be stored" }),
        ),
        TeamLlmError::Crypto => {
            tracing::error!(error = %err, "team llm api key crypto failure");
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                json!({ "message": "internal error" }),
            )
        }
        TeamLlmError::Db(_) => {
            tracing::error!(error = %err, "team llm provider db failure");
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                json!({ "message": "internal error" }),
            )
        }
    };
    (status, Json(body)).into_response()
}

async fn list_handler(
    State(state): State<AppState>,
    Extension(caller): Extension<AuthedPrincipal>,
    Path(team_id): Path<Uuid>,
) -> Response {
    // P4-ORG Phase 4b：Team 锚切换（事实源 core.team_member；is_admin=Team Owner）。
    if let Err(resp) = crate::team_llm_guard::guard_team(&caller, &state.pool, team_id).await {
        return resp;
    }
    if !caller.is_admin {
        return err_forbidden("team owner required");
    }
    let tenant_id = caller.tenant_id;
    match list_team_providers(
        &state.pool,
        tenant_id,
        crate::team_llm_guard::caller_scope(&caller),
    )
    .await
    {
        Ok(items) => {
            let total = items.len();
            (
                StatusCode::OK,
                Json(json!({ "items": items, "total": total })),
            )
                .into_response()
        }
        Err(err) => error_response(TeamLlmError::Db(err)),
    }
}

async fn create_handler(
    State(state): State<AppState>,
    Extension(caller): Extension<AuthedPrincipal>,
    Path(team_id): Path<Uuid>,
    Json(body): Json<CreateTeamProviderRequest>,
) -> Response {
    // P4-ORG Phase 4b：Team 锚切换（事实源 core.team_member；is_admin=Team Owner）。
    if let Err(resp) = crate::team_llm_guard::guard_team(&caller, &state.pool, team_id).await {
        return resp;
    }
    if !caller.is_admin {
        return err_forbidden("team owner required");
    }
    let tenant_id = caller.tenant_id;
    match create_team_provider(
        &state.pool,
        &audit_actor(&caller),
        tenant_id,
        body,
        crate::team_llm_guard::caller_scope(&caller),
    )
    .await
    {
        Ok(row) => (StatusCode::CREATED, Json(row)).into_response(),
        Err(err) => error_response(err),
    }
}

async fn update_handler(
    State(state): State<AppState>,
    Extension(caller): Extension<AuthedPrincipal>,
    Path((team_id, provider_id)): Path<(Uuid, Uuid)>,
    Json(body): Json<UpdateTeamProviderRequest>,
) -> Response {
    // P4-ORG Phase 4b：Team 锚切换（事实源 core.team_member；is_admin=Team Owner）。
    if let Err(resp) = crate::team_llm_guard::guard_team(&caller, &state.pool, team_id).await {
        return resp;
    }
    if !caller.is_admin {
        return err_forbidden("team owner required");
    }
    let tenant_id = caller.tenant_id;
    match update_team_provider(
        &state.pool,
        &audit_actor(&caller),
        tenant_id,
        provider_id,
        body,
        crate::team_llm_guard::caller_scope(&caller),
    )
    .await
    {
        Ok(row) => (StatusCode::OK, Json(row)).into_response(),
        Err(err) => error_response(err),
    }
}

async fn delete_handler(
    State(state): State<AppState>,
    Extension(caller): Extension<AuthedPrincipal>,
    Path((team_id, provider_id)): Path<(Uuid, Uuid)>,
) -> Response {
    // P4-ORG Phase 4b：Team 锚切换（事实源 core.team_member；is_admin=Team Owner）。
    if let Err(resp) = crate::team_llm_guard::guard_team(&caller, &state.pool, team_id).await {
        return resp;
    }
    if !caller.is_admin {
        return err_forbidden("team owner required");
    }
    let tenant_id = caller.tenant_id;
    match delete_team_provider(
        &state.pool,
        &audit_actor(&caller),
        tenant_id,
        provider_id,
        crate::team_llm_guard::caller_scope(&caller),
    )
    .await
    {
        Ok(()) => (StatusCode::OK, Json(json!({ "deleted": true }))).into_response(),
        Err(err) => error_response(err),
    }
}

async fn test_handler(
    State(state): State<AppState>,
    Extension(caller): Extension<AuthedPrincipal>,
    Path((team_id, provider_id)): Path<(Uuid, Uuid)>,
) -> Response {
    // P4-ORG Phase 4b：Team 锚切换（事实源 core.team_member；is_admin=Team Owner）。
    if let Err(resp) = crate::team_llm_guard::guard_team(&caller, &state.pool, team_id).await {
        return resp;
    }
    if !caller.is_admin {
        return err_forbidden("team owner required");
    }
    let tenant_id = caller.tenant_id;
    match test_team_provider(
        &state.pool,
        &audit_actor(&caller),
        tenant_id,
        provider_id,
        crate::team_llm_guard::caller_scope(&caller),
    )
    .await
    {
        Ok(result) => (StatusCode::OK, Json(result)).into_response(),
        Err(err) => error_response(err),
    }
}

async fn credential_handler(
    State(state): State<AppState>,
    Extension(caller): Extension<AuthedPrincipal>,
    Path((team_id, provider_id)): Path<(Uuid, Uuid)>,
    Json(body): Json<ReplaceCredentialRequest>,
) -> Response {
    // P4-ORG Phase 4b：Team 锚切换（事实源 core.team_member；is_admin=Team Owner）。
    if let Err(resp) = crate::team_llm_guard::guard_team(&caller, &state.pool, team_id).await {
        return resp;
    }
    if !caller.is_admin {
        return err_forbidden("team owner required");
    }
    let tenant_id = caller.tenant_id;
    match replace_team_credential(
        &state.pool,
        &audit_actor(&caller),
        tenant_id,
        provider_id,
        body,
        crate::team_llm_guard::caller_scope(&caller),
    )
    .await
    {
        Ok(row) => (StatusCode::OK, Json(row)).into_response(),
        Err(err) => error_response(err),
    }
}

async fn status_handler(
    State(state): State<AppState>,
    Extension(caller): Extension<AuthedPrincipal>,
    Path((team_id, provider_id)): Path<(Uuid, Uuid)>,
    body: Option<Json<Value>>,
) -> Response {
    // P4-ORG Phase 4b：Team 锚切换（事实源 core.team_member；is_admin=Team Owner）。
    if let Err(resp) = crate::team_llm_guard::guard_team(&caller, &state.pool, team_id).await {
        return resp;
    }
    if !caller.is_admin {
        return err_forbidden("team owner required");
    }
    let tenant_id = caller.tenant_id;
    let raw = body.map(|Json(value)| value).unwrap_or(Value::Null);
    let request: SetStatusRequest = match serde_json::from_value(raw) {
        Ok(request) => request,
        Err(_) => {
            return (
                StatusCode::BAD_REQUEST,
                Json(json!({ "message": "action must be enable|disable|archive" })),
            )
                .into_response();
        }
    };
    match set_team_provider_status(
        &state.pool,
        &audit_actor(&caller),
        tenant_id,
        provider_id,
        request,
        crate::team_llm_guard::caller_scope(&caller),
    )
    .await
    {
        Ok(row) => (StatusCode::OK, Json(row)).into_response(),
        Err(err) => error_response(err),
    }
}
