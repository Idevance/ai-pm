//! `/v1/pm/projects/{project_id}/{issues|risks|blockers}`：Issue / Risk /
//! Blocker 领域对象（PA-05-01 收尾，2026-11-21 V1 最小集）。
//!
//! 守卫：项目可见性（require_project_visible，不可见 404 不泄露存在性）+
//! 统一人工决策通道门（DEV-TASK-038-SECURITY-04 / F-1：服务层 require_human
//! 只拦非人类 principal，机器通道携人类 principal 由通道门 403；PA06-IMP-001
//! A2 + PA-06-02 授权 Agent 的自主管理通道归 MCP 工具面，后续批次 C2）。
//! DEV-TASK-038-SECURITY-04-R1 / R-04-03：ID 级写操作（resolve/cancel/
//! mitigate/close/clear）在通道门前先做**服务端归属解析 + 项目可见性**
//! （[`require_entity_write_context`]：实体 404 → 可见性 404 → 通道门 403）。
//! 终态完整性由 DB CHECK 强制。

use axum::{
    extract::{Path, Query, State},
    http::StatusCode,
    response::{IntoResponse, Response},
    routing::{get, post},
    Extension, Json, Router,
};
use pm_application::actor::AuditActor;
use pm_application::issue_risk::{self, WorkDomainError};
use serde::Deserialize;
use uuid::Uuid;

use crate::auth::AuthedPrincipal;
use crate::routes::AppState;
use crate::support::repos::guard_query_repo;
use crate::support::{
    require_human_decision_context, require_project_visible, ApiError, ApiResult,
};
use pm_application::repo::GuardQueryRepo;

impl From<WorkDomainError> for ApiError {
    fn from(e: WorkDomainError) -> Self {
        match e {
            WorkDomainError::NotFound => ApiError::NotFound("not_found"),
            WorkDomainError::Validation(m) => ApiError::BadRequest(m),
            WorkDomainError::ValidationMsg(m) => {
                ApiError::Text(axum::http::StatusCode::BAD_REQUEST, m)
            }
            WorkDomainError::Forbidden(m) => ApiError::Forbidden(m),
            WorkDomainError::Db(err) => ApiError::Internal(err),
        }
    }
}

pub(crate) fn router() -> Router<AppState> {
    Router::new()
        .route(
            "/v1/pm/projects/{project_id}/issues",
            get(list_issues_handler).post(create_issue_handler),
        )
        .route(
            "/v1/pm/projects/{project_id}/risks",
            get(list_risks_handler).post(create_risk_handler),
        )
        .route(
            "/v1/pm/projects/{project_id}/blockers",
            get(list_blockers_handler).post(create_blocker_handler),
        )
        .route("/v1/pm/issues/{id}/resolve", post(resolve_issue_handler))
        .route("/v1/pm/issues/{id}/cancel", post(cancel_issue_handler))
        .route(
            "/v1/pm/risks/{id}/mitigate",
            post(|state, principal, path| async move {
                risk_transition_handler(state, principal, path, "mitigating").await
            }),
        )
        .route(
            "/v1/pm/risks/{id}/close",
            post(|state, principal, path| async move {
                risk_transition_handler(state, principal, path, "closed").await
            }),
        )
        .route("/v1/pm/blockers/{id}/clear", post(clear_blocker_handler))
}

fn actor_of(principal: &AuthedPrincipal) -> AuditActor {
    AuditActor {
        principal_id: principal.principal_id,
        identity_id: None,
        client: None,
        auth_mode: None,
        claimed_device_id: None,
    }
}

/// DEV-TASK-038-SECURITY-04-R1 / R-04-03：ID 级写操作统一前置（resolve issue /
/// cancel issue / mitigate risk / close risk / clear blocker 五入口同序）：
/// ① 服务端归属解析（实体不存在/跨租户 → 404）→ ② owning Team 可见性
/// （不可见 → 404，不泄露存在性）→ ③ 统一人工决策通道门（非交互真人 → 403）。
/// 归属取 `GuardQueryRepo` 租户锚定查询（DB 事实，请求体无归属字段可伪造）；
/// 全部拒绝发生在状态迁移与审计落账之前。
async fn require_entity_write_context(
    pool: &sqlx::PgPool,
    entity_project_id: Option<Uuid>,
    caller: &AuthedPrincipal,
) -> ApiResult<()> {
    let project_id = entity_project_id.ok_or(ApiError::NotFound("not_found"))?;
    require_project_visible(pool, project_id, caller).await?;
    require_human_decision_context(pool, caller).await?;
    Ok(())
}

#[derive(Deserialize)]
struct IssueBody {
    title: String,
    #[serde(default)]
    description: Option<String>,
    #[serde(default)]
    severity: Option<String>,
}

#[derive(Deserialize)]
struct RiskBody {
    title: String,
    #[serde(default)]
    description: Option<String>,
    #[serde(default)]
    impact: Option<String>,
    #[serde(default)]
    probability: Option<String>,
}

#[derive(Deserialize)]
struct BlockerBody {
    title: String,
    #[serde(default)]
    description: Option<String>,
    #[serde(default)]
    blocked_task_id: Option<Uuid>,
}

#[derive(Deserialize)]
struct ListQuery {
    #[serde(default)]
    status: Option<String>,
}

#[derive(Deserialize)]
struct CancelBody {
    reason: String,
}

async fn create_issue_handler(
    State(state): State<AppState>,
    Extension(principal): Extension<AuthedPrincipal>,
    Path(project_id): Path<Uuid>,
    Json(body): Json<IssueBody>,
) -> ApiResult<Response> {
    require_project_visible(&state.pool, project_id, &principal).await?;
    // DEV-TASK-038-SECURITY-04 / F-1：服务层 require_human 只拦非人类 principal，
    // 机器通道携人类 principal 由本门 403（Default Deny，先于写入）。
    require_human_decision_context(&state.pool, &principal).await?;
    let id = issue_risk::create_issue(
        &state.pool,
        principal.tenant_id,
        project_id,
        &body.title,
        body.description.as_deref(),
        body.severity.as_deref(),
        &actor_of(&principal),
    )
    .await?;
    Ok((StatusCode::CREATED, Json(serde_json::json!({ "id": id }))).into_response())
}

async fn list_issues_handler(
    State(state): State<AppState>,
    Extension(principal): Extension<AuthedPrincipal>,
    Path(project_id): Path<Uuid>,
    Query(query): Query<ListQuery>,
) -> ApiResult<Json<serde_json::Value>> {
    require_project_visible(&state.pool, project_id, &principal).await?;
    let items = issue_risk::list_issues(
        &state.pool,
        principal.tenant_id,
        project_id,
        query.status.as_deref(),
    )
    .await?;
    Ok(Json(serde_json::json!({ "items": items })))
}

async fn resolve_issue_handler(
    State(state): State<AppState>,
    Extension(principal): Extension<AuthedPrincipal>,
    Path(issue_id): Path<Uuid>,
    Query(query): Query<std::collections::HashMap<String, String>>,
) -> ApiResult<Response> {
    // R-04-03：ID 级写操作——实体归属 → 项目可见性 → 人工决策门（先于迁移/审计）。
    require_entity_write_context(
        &state.pool,
        guard_query_repo(&state.pool)
            .issue_project_id(principal.tenant_id, issue_id)
            .await?,
        &principal,
    )
    .await?;
    // 077 OD-05：带分流判定记录的 Issue 关闭须路由目的地对照证据（query
    // 参数携带，空 body 调用方不受影响）。
    let closure_evidence = query.get("closure_evidence").cloned();
    issue_risk::transition_issue(
        &state.pool,
        principal.tenant_id,
        issue_id,
        "resolved",
        None,
        closure_evidence.as_deref(),
        &actor_of(&principal),
    )
    .await?;
    Ok(StatusCode::NO_CONTENT.into_response())
}

async fn cancel_issue_handler(
    State(state): State<AppState>,
    Extension(principal): Extension<AuthedPrincipal>,
    Path(issue_id): Path<Uuid>,
    Json(body): Json<CancelBody>,
) -> ApiResult<Response> {
    // R-04-03：同 resolve_issue_handler。
    require_entity_write_context(
        &state.pool,
        guard_query_repo(&state.pool)
            .issue_project_id(principal.tenant_id, issue_id)
            .await?,
        &principal,
    )
    .await?;
    issue_risk::transition_issue(
        &state.pool,
        principal.tenant_id,
        issue_id,
        "cancelled",
        Some(&body.reason),
        None,
        &actor_of(&principal),
    )
    .await?;
    Ok(StatusCode::NO_CONTENT.into_response())
}

async fn create_risk_handler(
    State(state): State<AppState>,
    Extension(principal): Extension<AuthedPrincipal>,
    Path(project_id): Path<Uuid>,
    Json(body): Json<RiskBody>,
) -> ApiResult<Response> {
    require_project_visible(&state.pool, project_id, &principal).await?;
    // F-1：同 create_issue_handler——统一人工决策通道门。
    require_human_decision_context(&state.pool, &principal).await?;
    let id = issue_risk::create_risk(
        &state.pool,
        principal.tenant_id,
        project_id,
        &body.title,
        body.description.as_deref(),
        body.impact.as_deref(),
        body.probability.as_deref(),
        &actor_of(&principal),
    )
    .await?;
    Ok((StatusCode::CREATED, Json(serde_json::json!({ "id": id }))).into_response())
}

async fn list_risks_handler(
    State(state): State<AppState>,
    Extension(principal): Extension<AuthedPrincipal>,
    Path(project_id): Path<Uuid>,
    Query(query): Query<ListQuery>,
) -> ApiResult<Json<serde_json::Value>> {
    require_project_visible(&state.pool, project_id, &principal).await?;
    let items = issue_risk::list_risks(
        &state.pool,
        principal.tenant_id,
        project_id,
        query.status.as_deref(),
    )
    .await?;
    Ok(Json(serde_json::json!({ "items": items })))
}

async fn risk_transition_handler(
    State(state): State<AppState>,
    Extension(principal): Extension<AuthedPrincipal>,
    Path(risk_id): Path<Uuid>,
    to: &'static str,
) -> ApiResult<Response> {
    // R-04-03：ID 级写操作（mitigate / close 同入口）——实体归属 → 项目可见性
    // → 人工决策门（先于迁移/审计）。
    require_entity_write_context(
        &state.pool,
        guard_query_repo(&state.pool)
            .risk_project_id(principal.tenant_id, risk_id)
            .await?,
        &principal,
    )
    .await?;
    issue_risk::transition_risk(
        &state.pool,
        principal.tenant_id,
        risk_id,
        to,
        &actor_of(&principal),
    )
    .await?;
    Ok(StatusCode::NO_CONTENT.into_response())
}

async fn create_blocker_handler(
    State(state): State<AppState>,
    Extension(principal): Extension<AuthedPrincipal>,
    Path(project_id): Path<Uuid>,
    Json(body): Json<BlockerBody>,
) -> ApiResult<Response> {
    require_project_visible(&state.pool, project_id, &principal).await?;
    // F-1：同 create_issue_handler——统一人工决策通道门。
    require_human_decision_context(&state.pool, &principal).await?;
    let id = issue_risk::create_blocker(
        &state.pool,
        principal.tenant_id,
        project_id,
        &body.title,
        body.description.as_deref(),
        body.blocked_task_id,
        &actor_of(&principal),
    )
    .await?;
    Ok((StatusCode::CREATED, Json(serde_json::json!({ "id": id }))).into_response())
}

async fn list_blockers_handler(
    State(state): State<AppState>,
    Extension(principal): Extension<AuthedPrincipal>,
    Path(project_id): Path<Uuid>,
    Query(query): Query<ListQuery>,
) -> ApiResult<Json<serde_json::Value>> {
    require_project_visible(&state.pool, project_id, &principal).await?;
    let items = issue_risk::list_blockers(
        &state.pool,
        principal.tenant_id,
        project_id,
        query.status.as_deref(),
    )
    .await?;
    Ok(Json(serde_json::json!({ "items": items })))
}

async fn clear_blocker_handler(
    State(state): State<AppState>,
    Extension(principal): Extension<AuthedPrincipal>,
    Path(blocker_id): Path<Uuid>,
) -> ApiResult<Response> {
    // R-04-03：同 resolve_issue_handler（实体归属 → 可见性 → 人工决策门）。
    require_entity_write_context(
        &state.pool,
        guard_query_repo(&state.pool)
            .blocker_project_id(principal.tenant_id, blocker_id)
            .await?,
        &principal,
    )
    .await?;
    issue_risk::clear_blocker(
        &state.pool,
        principal.tenant_id,
        blocker_id,
        &actor_of(&principal),
    )
    .await?;
    Ok(StatusCode::NO_CONTENT.into_response())
}
