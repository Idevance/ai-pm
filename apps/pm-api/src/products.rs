//! `/v1/pm/teams/{team_id}/products` 与 `/v1/pm/products/{product_id}/*`
//! （P4-ORG Phase 3 + TEAM-COLLAB Greenfield，2026-12-09）：
//! Product 创建（任意有效 Team Member，创建者即首位 Owner）/ 读面 Team-wide /
//! Membership 保留责任语义 / 生命周期 / Product↔Project Link（同 Team 双端）。
//!
//! 授权事实源 = `core.team_member`（Team-wide 读写边界）+ `core.product_member`
//! （仅 Owner 生命周期与恢复性任命）。跨 Team 一律 404。
//!
//! 稳定错误 code（`{code, message}` 或 `{message}` 契约）：
//! team_member_required / team_owner_required / product_owner_required /
//! last_owner / already_product_member / already_owner / already_member /
//! product_member_not_found / product_abandoned / link_already_exists /
//! product_lifecycle_noop。

use axum::{
    extract::{Extension, Path, Query, State},
    http::StatusCode,
    response::{IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use serde::Deserialize;
use serde_json::json;
use std::collections::HashMap;
use uuid::Uuid;

use pm_application::authz::CallerScope;
use pm_application::product::{self, ProductError};
use pm_application::rows::{ProductTaskRow, PRODUCT_TASK_COLUMNS};
use pm_application::work_package::{self, CreateWorkPackageRequest, WorkPackageView};

use crate::auth::AuthedPrincipal;
use crate::routes::AppState;
use crate::support::{
    paging, require_product_member, ApiError, ApiResult, Paging,
};
use crate::team_llm_guard::{err_not_found, guard_team};

pub(crate) fn router() -> Router<AppState> {
    Router::new()
        // Team 面：创建（Team Owner 指定首位 Owner）与列表（Owner 全量 / Member 过滤）。
        .route(
            "/v1/pm/teams/{team_id}/products",
            get(list_products_handler).post(create_product_handler),
        )
        .route("/v1/pm/products/{product_id}", get(product_profile_handler))
        // 成员（Product Member 平权添加/移除普通成员；Owner 变更走专用端点）。
        .route(
            "/v1/pm/products/{product_id}/members",
            get(list_members_handler).post(add_member_handler),
        )
        .route(
            "/v1/pm/products/{product_id}/members/{principal_id}",
            axum::routing::delete(remove_member_handler),
        )
        .route(
            "/v1/pm/products/{product_id}/members/{principal_id}/appoint-owner",
            post(appoint_owner_handler),
        )
        .route(
            "/v1/pm/products/{product_id}/members/{principal_id}/demote-owner",
            post(demote_owner_handler),
        )
        // 生命周期（任意有效 Product Owner）。
        .route(
            "/v1/pm/products/{product_id}/lifecycle",
            post(lifecycle_handler),
        )
        // Link（abandoned 拦截第一消费点）。
        .route(
            "/v1/pm/products/{product_id}/links",
            get(list_links_handler).post(create_link_handler),
        )
        .route("/v1/pm/product-links/{link_id}/end", post(end_link_handler))
        // PA-07 项目级产品读面（Figma 179:3603 E 系列）。
        .route(
            "/v1/pm/projects/{project_id}/products",
            get(project_products_handler),
        )
        // Product-owned Task 面（DEV-TASK-140，V0.15 §2）：owner_product_id 维度。
        .route(
            "/v1/pm/products/{product_id}/tasks",
            get(product_tasks_handler).post(create_product_task_handler),
        )
        .route(
            "/v1/pm/products/{product_id}/tasks/{task_id}/execution-binding",
            post(bind_execution_handler),
        )
        // WorkPackage 面（DEV-TASK-140：WP 根 Product 锚，创建/列表按 Product）。
        .route(
            "/v1/pm/products/{product_id}/work-packages",
            get(list_work_packages_handler).post(create_work_package_handler),
        )
}

// ─────────────────────────────────────────────────────────────── 错误映射

fn api_err(err: ProductError) -> Response {
    match err {
        ProductError::NotFound => err_not_found("product not found"),
        ProductError::Validation(m) => {
            (StatusCode::BAD_REQUEST, Json(json!({ "message": m }))).into_response()
        }
        ProductError::Conflict(m) => {
            (StatusCode::CONFLICT, Json(json!({ "message": m }))).into_response()
        }
        ProductError::Forbidden(m) => err_forbidden(&m),
        ProductError::RuleRejected(code, message) => match code.as_str() {
            "team_member_required"
            | "not_a_product_member"
            | "team_owner_required"
            | "product_owner_required"
            | "trusted_human_required" => err_forbidden(&message),
            "product_member_not_found" => err_not_found(&message),
            // last_owner / already_* / 其他 → 409。
            _ => (
                StatusCode::CONFLICT,
                Json(json!({ "code": code, "message": message })),
            )
                .into_response(),
        },
        ProductError::Db(e) => {
            tracing::error!(error = %e, "product operation failed");
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({ "message": "internal error" })),
            )
                .into_response()
        }
    }
}

fn err_forbidden(message: &str) -> Response {
    (StatusCode::FORBIDDEN, Json(json!({ "message": message }))).into_response()
}

fn db_ok<T>(result: Result<T, ProductError>, render: impl Fn(T) -> Response) -> Response {
    match result {
        Ok(v) => render(v),
        Err(e) => api_err(e),
    }
}

/// DEV-TASK-046：请求通道真源 = 鉴权层 `auth_mode`（服务端推导，客户端不可自报）。
fn caller_scope(caller: &crate::auth::AuthedPrincipal) -> CallerScope {
    CallerScope::from_auth_mode(&caller.auth_mode)
}

// ─────────────────────────────────────────────────────────────── Team 面

#[derive(Debug, Deserialize)]
struct CreateProductBody {
    name: String,
    #[serde(default)]
    description: Option<String>,
}

async fn create_product_handler(
    State(state): State<AppState>,
    Extension(caller): Extension<AuthedPrincipal>,
    Path(team_id): Path<Uuid>,
    Json(body): Json<CreateProductBody>,
) -> Response {
    if let Err(resp) = guard_team(&caller, &state.pool, team_id).await {
        return resp;
    }
    let actor = caller.audit_actor();
    db_ok(
        // TEAM-COLLAB：创建者即首位 Product Owner（责任记录），不再指定首位 Owner。
        product::create_product(
            &state.pool,
            &actor,
            caller.principal_id,
            team_id,
            &body.name,
            body.description.as_deref(),
            caller_scope(&caller),
        )
        .await,
        |p| (StatusCode::CREATED, Json(p)).into_response(),
    )
}

async fn list_products_handler(
    State(state): State<AppState>,
    Extension(caller): Extension<AuthedPrincipal>,
    Path(team_id): Path<Uuid>,
) -> Response {
    if let Err(resp) = guard_team(&caller, &state.pool, team_id).await {
        return resp;
    }
    db_ok(
        product::list_products(
            &state.pool,
            team_id,
            caller.principal_id,
            caller_scope(&caller),
        )
        .await,
        |rows| Json(json!({ "items": rows })).into_response(),
    )
}

// ─────────────────────────────────────────────────────────────── Product 面

async fn product_profile_handler(
    State(state): State<AppState>,
    Extension(caller): Extension<AuthedPrincipal>,
    Path(product_id): Path<Uuid>,
) -> Response {
    db_ok(
        product::product_profile(
            &state.pool,
            product_id,
            caller.principal_id,
            caller_scope(&caller),
        )
        .await,
        |p| Json(p).into_response(),
    )
}

/// `GET /v1/pm/projects/{project_id}/products`：项目关联产品（link 有效行 +
/// 产品 profile + 本项目内关联任务计数）。项目可见（TEAM-COLLAB Team 口径）。
async fn project_products_handler(
    State(state): State<AppState>,
    Extension(caller): Extension<AuthedPrincipal>,
    Path(project_id): Path<Uuid>,
) -> Response {
    if let Err(resp) =
        crate::support::require_project_visible(&state.pool, project_id, &caller).await
    {
        return resp.into_response();
    }
    db_ok(
        product::list_project_products(
            &state.pool,
            caller.tenant_id,
            project_id,
            caller.principal_id,
            caller_scope(&caller),
        )
        .await,
        |rows| Json(json!({ "items": rows })).into_response(),
    )
}

/// Product-owned Task 列表/分页共用查询（DEV-TASK-140，V0.15 §2）：owner
/// 维度 `delivery.task.owner_product_id`，行形状 = [`ProductTaskRow`]（列集
/// 复用 `rows::PRODUCT_TASK_COLUMNS`，避免复制列清单）。供 GET 列表端点与
/// `GET /v1/pm/tasks?owner_product_id=` 分面（pm_lists）共用。
pub(crate) async fn list_product_task_page(
    pool: &sqlx::PgPool,
    tenant_id: Uuid,
    product_id: Uuid,
    page: &Paging,
) -> ApiResult<(Vec<ProductTaskRow>, i64)> {
    let (total,): (i64,) = sqlx::query_as(
        "SELECT count(*) FROM delivery.task t \
          WHERE t.tenant_id = $1 AND t.owner_product_id = $2",
    )
    .bind(tenant_id)
    .bind(product_id)
    .fetch_one(pool)
    .await?;
    let rows: Vec<ProductTaskRow> = sqlx::query_as::<_, ProductTaskRow>(&format!(
        "SELECT {PRODUCT_TASK_COLUMNS} FROM delivery.task t \
          WHERE t.tenant_id = $1 AND t.owner_product_id = $2 \
          ORDER BY t.created_at DESC \
          LIMIT $3 OFFSET $4"
    ))
    .bind(tenant_id)
    .bind(product_id)
    .bind(page.size)
    .bind(page.offset)
    .fetch_all(pool)
    .await?;
    Ok((rows, total))
}

/// `GET /v1/pm/products/{product_id}/tasks`：Product-owned 任务列表
/// （DEV-TASK-140，V0.15 §2）。取代 PA-07 的 `task_product` 关联反查——
/// Product Task 的权威归属 = `owner_product_id`；授权 = Product 成员
/// （TrustedHuman）可见性，不可见 404 不泄露存在性。
async fn product_tasks_handler(
    State(state): State<AppState>,
    Extension(caller): Extension<AuthedPrincipal>,
    Path(product_id): Path<Uuid>,
    Query(params): Query<HashMap<String, String>>,
) -> ApiResult<Json<serde_json::Value>> {
    require_product_member(&state.pool, product_id, &caller).await?;
    let page = paging(&params);
    let (rows, total) =
        list_product_task_page(&state.pool, caller.tenant_id, product_id, &page).await?;
    Ok(Json(page.to_response(rows, total)))
}

// ─────────────────────── Product-owned Task 创建 / 执行绑定（DEV-TASK-140）

/// `POST /v1/pm/products/{product_id}/tasks`：创建 Product-owned Task
/// （`draft` 态；可无执行上下文；`execution_project_id` 提供时服务在锁内
/// 核验 active Product–Project link）。
async fn create_product_task_handler(
    State(state): State<AppState>,
    Extension(caller): Extension<AuthedPrincipal>,
    Path(product_id): Path<Uuid>,
    Json(body): Json<pm_application::pm_write::CreateProductTaskRequest>,
) -> ApiResult<(StatusCode, Json<ProductTaskRow>)> {
    require_product_member(&state.pool, product_id, &caller).await?;
    let actor = caller.audit_actor();
    let row = pm_application::pm_write::create_product_task(
        &state.pool,
        product_id,
        body,
        &actor,
    )
    .await?;
    Ok((StatusCode::CREATED, Json(row)))
}

#[derive(Debug, Deserialize)]
struct ExecutionBindingBody {
    project_id: Uuid,
}

/// ExecutionBindingError → HTTP（DEV-TASK-140：Task/Project/link 缺失统一
/// 404 不泄露存在性；重复绑定/非 Product-owned 语义拒绝 409）。
fn map_binding_error(err: pm_application::task_execution_binding::ExecutionBindingError) -> ApiError {
    use pm_application::task_execution_binding::ExecutionBindingError as E;
    match err {
        E::TaskNotFound => ApiError::NotFound("task not found"),
        E::ProjectNotFound => ApiError::NotFound("project not found"),
        E::LinkNotActive => ApiError::NotFound("product-project link is not active"),
        E::AlreadyBound(bound) => ApiError::Text(
            StatusCode::CONFLICT,
            format!("task is already bound to execution project {bound}"),
        ),
        E::NotProductOwned => ApiError::Conflict("task is not product-owned"),
        E::Db(e) => ApiError::Internal(e),
    }
}

/// `POST /v1/pm/products/{product_id}/tasks/{task_id}/execution-binding`：
/// 将 Product-owned unbound Task 绑定到执行 Project（V0.15 §2.2）。
/// 授权双侧独立闸（V0.15 §3 binding 边界）：Product 侧成员可见性 +
/// Project 侧成员可见性，任一失败 404 不泄露存在性。
async fn bind_execution_handler(
    State(state): State<AppState>,
    Extension(caller): Extension<AuthedPrincipal>,
    Path((product_id, task_id)): Path<(Uuid, Uuid)>,
    Json(body): Json<ExecutionBindingBody>,
) -> ApiResult<Json<serde_json::Value>> {
    require_product_member(&state.pool, product_id, &caller).await?;
    let scope = CallerScope::from_auth_mode(&caller.auth_mode);
    match pm_application::authz::require_project_member(
        &state.pool,
        caller.principal_id,
        caller.tenant_id,
        body.project_id,
        scope,
    )
    .await
    {
        Ok(()) => {}
        Err(pm_application::authz::AuthzError::NotMember) => {
            return Err(ApiError::NotFound("project not found"));
        }
        Err(err) => {
            return Err(ApiError::Text(
                StatusCode::INTERNAL_SERVER_ERROR,
                format!("project authorization lookup failed: {err}"),
            ));
        }
    }
    let actor = caller.audit_actor();
    let bound = pm_application::task_execution_binding::bind_product_task_to_project(
        &state.pool,
        caller.tenant_id,
        product_id,
        task_id,
        body.project_id,
        &actor,
    )
    .await
    .map_err(map_binding_error)?;
    Ok(Json(json!({ "project_id": bound })))
}

// ─────────────────────────────── WorkPackage（DEV-TASK-140 Product 锚）

/// `POST /v1/pm/products/{product_id}/work-packages`：创建 WorkPackage
/// （聚合行 + 首版 Git 钉修订；realizes 跨域合法）。
async fn create_work_package_handler(
    State(state): State<AppState>,
    Extension(caller): Extension<AuthedPrincipal>,
    Path(product_id): Path<Uuid>,
    Json(body): Json<CreateWorkPackageRequest>,
) -> ApiResult<(StatusCode, Json<serde_json::Value>)> {
    require_product_member(&state.pool, product_id, &caller).await?;
    let view = work_package::create_work_package(
        &state.pool,
        caller.tenant_id,
        product_id,
        body,
        &state.knowledge,
        caller.principal_id,
    )
    .await?;
    Ok((
        StatusCode::CREATED,
        Json(json!({ "work_package": view })),
    ))
}

/// `GET /v1/pm/products/{product_id}/work-packages`：WorkPackage 列表
/// （行形状 = [`WorkPackageView`]，与 view_of 同列集；created_at DESC + page/size）。
async fn list_work_packages_handler(
    State(state): State<AppState>,
    Extension(caller): Extension<AuthedPrincipal>,
    Path(product_id): Path<Uuid>,
    Query(params): Query<HashMap<String, String>>,
) -> ApiResult<Json<serde_json::Value>> {
    require_product_member(&state.pool, product_id, &caller).await?;
    let page = paging(&params);
    let (total,): (i64,) = sqlx::query_as(
        "SELECT count(*) FROM delivery.work_package w \
          WHERE w.tenant_id = $1 AND w.product_id = $2",
    )
    .bind(caller.tenant_id)
    .bind(product_id)
    .fetch_one(&state.pool)
    .await?;
    let rows: Vec<WorkPackageView> = sqlx::query_as(
        "SELECT w.id, w.product_id, w.code, w.status, w.revision, w.doc_key, \
                w.current_revision_id, r.revision_no AS current_revision_no \
         FROM delivery.work_package w \
         LEFT JOIN delivery.work_package_revision r \
                ON r.tenant_id = w.tenant_id AND r.work_package_id = w.id \
               AND r.id = w.current_revision_id \
         WHERE w.tenant_id = $1 AND w.product_id = $2 \
         ORDER BY w.created_at DESC \
         LIMIT $3 OFFSET $4",
    )
    .bind(caller.tenant_id)
    .bind(product_id)
    .bind(page.size)
    .bind(page.offset)
    .fetch_all(&state.pool)
    .await?;
    Ok(Json(page.to_response(rows, total)))
}

async fn list_members_handler(
    State(state): State<AppState>,
    Extension(caller): Extension<AuthedPrincipal>,
    Path(product_id): Path<Uuid>,
) -> Response {
    db_ok(
        product::list_product_members(
            &state.pool,
            product_id,
            caller.principal_id,
            caller_scope(&caller),
        )
        .await,
        |rows| Json(json!({ "items": rows })).into_response(),
    )
}

#[derive(Debug, Deserialize)]
struct AddMemberBody {
    principal_id: Uuid,
}

async fn add_member_handler(
    State(state): State<AppState>,
    Extension(caller): Extension<AuthedPrincipal>,
    Path(product_id): Path<Uuid>,
    Json(body): Json<AddMemberBody>,
) -> Response {
    let actor = caller.audit_actor();
    db_ok(
        product::add_product_member(
            &state.pool,
            &actor,
            caller.principal_id,
            product_id,
            body.principal_id,
            caller_scope(&caller),
        )
        .await,
        |_| (StatusCode::OK, Json(json!({ "added": true }))).into_response(),
    )
}

async fn remove_member_handler(
    State(state): State<AppState>,
    Extension(caller): Extension<AuthedPrincipal>,
    Path((product_id, principal_id)): Path<(Uuid, Uuid)>,
) -> Response {
    let actor = caller.audit_actor();
    db_ok(
        product::remove_product_member(
            &state.pool,
            &actor,
            caller.principal_id,
            product_id,
            principal_id,
            caller_scope(&caller),
        )
        .await,
        |_| (StatusCode::OK, Json(json!({ "removed": true }))).into_response(),
    )
}

async fn appoint_owner_handler(
    State(state): State<AppState>,
    Extension(caller): Extension<AuthedPrincipal>,
    Path((product_id, principal_id)): Path<(Uuid, Uuid)>,
) -> Response {
    let actor = caller.audit_actor();
    db_ok(
        product::appoint_product_owner(
            &state.pool,
            &actor,
            caller.principal_id,
            product_id,
            principal_id,
            caller_scope(&caller),
        )
        .await,
        |_| (StatusCode::OK, Json(json!({ "appointed": true }))).into_response(),
    )
}

async fn demote_owner_handler(
    State(state): State<AppState>,
    Extension(caller): Extension<AuthedPrincipal>,
    Path((product_id, principal_id)): Path<(Uuid, Uuid)>,
) -> Response {
    let actor = caller.audit_actor();
    db_ok(
        product::demote_product_owner(
            &state.pool,
            &actor,
            caller.principal_id,
            product_id,
            principal_id,
            caller_scope(&caller),
        )
        .await,
        |_| (StatusCode::OK, Json(json!({ "demoted": true }))).into_response(),
    )
}

// ─────────────────────────────────────────────────────────────── 生命周期

#[derive(Debug, Deserialize)]
struct LifecycleBody {
    action: String,
}

async fn lifecycle_handler(
    State(state): State<AppState>,
    Extension(caller): Extension<AuthedPrincipal>,
    Path(product_id): Path<Uuid>,
    Json(body): Json<LifecycleBody>,
) -> Response {
    let actor = caller.audit_actor();
    db_ok(
        product::set_product_lifecycle(
            &state.pool,
            &actor,
            caller.principal_id,
            product_id,
            &body.action,
            caller_scope(&caller),
        )
        .await,
        |p| Json(p).into_response(),
    )
}

// ─────────────────────────────────────────────────────────────── Link

async fn list_links_handler(
    State(state): State<AppState>,
    Extension(caller): Extension<AuthedPrincipal>,
    Path(product_id): Path<Uuid>,
) -> Response {
    db_ok(
        product::list_product_links(
            &state.pool,
            product_id,
            caller.principal_id,
            caller_scope(&caller),
        )
        .await,
        |rows| Json(json!({ "items": rows })).into_response(),
    )
}

#[derive(Debug, Deserialize)]
struct CreateLinkBody {
    project_id: Uuid,
}

async fn create_link_handler(
    State(state): State<AppState>,
    Extension(caller): Extension<AuthedPrincipal>,
    Path(product_id): Path<Uuid>,
    Json(body): Json<CreateLinkBody>,
) -> Response {
    let actor = caller.audit_actor();
    db_ok(
        product::create_product_link(
            &state.pool,
            &actor,
            caller.principal_id,
            product_id,
            body.project_id,
            caller_scope(&caller),
        )
        .await,
        |id| (StatusCode::CREATED, Json(json!({ "id": id }))).into_response(),
    )
}

async fn end_link_handler(
    State(state): State<AppState>,
    Extension(caller): Extension<AuthedPrincipal>,
    Path(link_id): Path<Uuid>,
) -> Response {
    let actor = caller.audit_actor();
    db_ok(
        product::end_product_link(
            &state.pool,
            &actor,
            caller.principal_id,
            link_id,
            caller_scope(&caller),
        )
        .await,
        |_| (StatusCode::OK, Json(json!({ "ended": true }))).into_response(),
    )
}
