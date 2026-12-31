//! `/v1/pm/projects/{id}/repositories`、`/v1/pm/projects/{id}/ssh-keys` 与
//! `/v1/pm/repositories/{id}/*`：仓库关系 CRUD、项目级密钥管理与可达性校验。
//!
//! 错误体沿用 `support` 的 `{message}` 约定：@digua/http 对带 `code` 的错误体
//! 会先走错误码翻译，未知码会把 message 覆盖成码本身；只给 message 才能原样透传。
//! 身份沿用调用方传入的 `AuthedPrincipal`（T-021a）。

use axum::{
    extract::{Extension, Path, State},
    http::StatusCode,
    response::{IntoResponse, Response},
    routing::{get, patch, post, put},
    Json, Router,
};
use serde::Deserialize;
use serde_json::json;
use uuid::Uuid;

use crate::auth::AuthedPrincipal;
use crate::routes::AppState;
use crate::support::repos::guard_query_repo;
use pm_application::repo::GuardQueryRepo;
use pm_application::repository::{
    archive_repository, bind_repository_ssh_key, confirm_repository_version, create_repository,
    delete_repository, ensure_ssh_key, ensure_ssh_key_in_scope, import_ssh_key,
    import_ssh_key_in_scope, list_repositories, list_ssh_keys, list_ssh_keys_in_scope,
    rename_ssh_key_in_scope, revoke_ssh_key_in_scope, ssh_key_scope, update_repository,
    verify_repository, ConfirmVersionRequest, CreateRepositoryRequest, RepositoryError,
    UpdateRepositoryRequest, CREDENTIAL_SCOPE_PRODUCT, CREDENTIAL_SCOPE_PROJECT,
    CREDENTIAL_SCOPE_TEAM,
};

pub(crate) fn router() -> Router<AppState> {
    Router::new()
        .route(
            "/v1/pm/projects/{project_id}/repositories",
            get(list_handler).post(create_handler),
        )
        .route(
            "/v1/pm/repositories/{repository_id}",
            axum::routing::patch(update_handler).delete(delete_handler),
        )
        .route(
            "/v1/pm/repositories/{repository_id}/verify",
            post(verify_handler),
        ) // S01-03 §6.2（G-05）：人类确认更新采用基准——不自动更新，不触碰正式基线。
        .route(
            "/v1/pm/repositories/{repository_id}/update-version",
            post(confirm_version_handler),
        )
        .route(
            "/v1/pm/repositories/{repository_id}/archive",
            post(archive_handler),
        )
        // 迁移 0022：仓库级绑定/解绑 SSH key（None = 回退项目默认）。
        .route(
            "/v1/pm/repositories/{repository_id}/ssh-key",
            put(bind_key_handler),
        )
        // list / create（幂等 ensure 默认把）；吊销/删除一律按 key id 走 /ssh-keys/{id}。
        .route(
            "/v1/pm/projects/{project_id}/ssh-keys",
            get(list_keys_handler).post(create_key_handler),
        )
        // 导入外部私钥（粘贴通道；按 label 落位，同名 = 替换该把）。
        .route(
            "/v1/pm/projects/{project_id}/ssh-keys/import",
            post(import_key_handler),
        )
        // 统一 Git 凭证：Product / Team 自有作用域（project 路由保持既有路径）。
        .route(
            "/v1/pm/products/{product_id}/ssh-keys",
            get(list_product_keys_handler).post(create_product_key_handler),
        )
        .route(
            "/v1/pm/products/{product_id}/ssh-keys/import",
            post(import_product_key_handler),
        )
        .route(
            "/v1/pm/teams/{team_id}/ssh-keys",
            get(list_team_keys_handler).post(create_team_key_handler),
        )
        .route(
            "/v1/pm/teams/{team_id}/ssh-keys/import",
            post(import_team_key_handler),
        )
        // 吊销指定 key（被 verified 仓库绑定 → 409 key_in_use）；
        // 重命名（label 即名称；冲突 → 409 label_taken）供独立设置页改名。
        .route(
            "/v1/pm/ssh-keys/{key_id}",
            patch(rename_key_handler).delete(revoke_one_key_handler),
        )
}

/// `RepositoryError` → `{message}` 响应；映射与前端错误文案一一对应。
fn repository_error(err: RepositoryError) -> Response {
    let (status, message) = match err {
        RepositoryError::ProjectNotFound => (StatusCode::NOT_FOUND, "project not found"),
        RepositoryError::ScopeNotFound => (StatusCode::NOT_FOUND, "credential scope not found"),
        RepositoryError::NotFound => (StatusCode::NOT_FOUND, "repository not found"),
        RepositoryError::SshKeyNotFound => (StatusCode::NOT_FOUND, "ssh key not found"),
        RepositoryError::InvalidUrl => (StatusCode::BAD_REQUEST, "invalid repository url"),
        RepositoryError::Duplicate => (
            StatusCode::CONFLICT,
            "repository url already bound to this project",
        ),
        RepositoryError::RevisionConflict => (StatusCode::CONFLICT, "revision conflict"),
        RepositoryError::InvalidRole => (StatusCode::BAD_REQUEST, "invalid repository role"),
        RepositoryError::Archived => (StatusCode::CONFLICT, "repository is archived"),
        RepositoryError::HasHistory => (
            StatusCode::CONFLICT,
            "repository has history and cannot be deleted",
        ),
        // 稳定 `error` 码供前端独立设置页本地化兜底。
        RepositoryError::KeyInUse => {
            return (
                StatusCode::CONFLICT,
                Json(json!({
                    "message": "ssh key is still referenced by a verified repository",
                    "error": "key_in_use",
                })),
            )
                .into_response();
        }
        RepositoryError::LabelTaken => {
            return (
                StatusCode::CONFLICT,
                Json(json!({
                    "message": "ssh key label already in use",
                    "error": "label_taken",
                })),
            )
                .into_response();
        }
        RepositoryError::Git(detail) => {
            tracing::error!(detail = %detail, "git access failed");
            (StatusCode::BAD_GATEWAY, "git access failed")
        }
        RepositoryError::Validation(message) => (StatusCode::BAD_REQUEST, message),
        RepositoryError::SecretKeyMissing | RepositoryError::Crypto => (
            StatusCode::SERVICE_UNAVAILABLE,
            "AI_PM_SECRET_KEY is not configured",
        ),
        RepositoryError::SshKeygen(detail) => {
            tracing::error!(detail = %detail, "ssh-keygen failed");
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                "ssh-keygen is unavailable on the server",
            )
        }
        RepositoryError::Db(err) => {
            tracing::error!(error = %err, "repository endpoint database error");
            (StatusCode::INTERNAL_SERVER_ERROR, "internal error")
        }
    };
    (status, Json(json!({ "message": message }))).into_response()
}

/// 租户 + 成员边界（对外入口，T-022）：跨租户或调用者不是项目成员的
/// project 一律按不存在处理。
async fn project_in_tenant(
    pool: &sqlx::PgPool,
    project_id: Uuid,
    caller: &AuthedPrincipal,
) -> Result<(), Response> {
    match crate::support::project_visible(pool, project_id, caller).await {
        Ok(true) => Ok(()),
        Ok(false) => Err(repository_error(RepositoryError::ProjectNotFound)),
        Err(err) => Err(repository_error(RepositoryError::Db(err))),
    }
}

/// Team 作用域边界：team 必须在调用者租户内，且调用者是该团队的有效成员
/// （owner 或 member）；不可见一律 404（不泄露存在性）。
async fn team_in_tenant(
    pool: &sqlx::PgPool,
    team_id: Uuid,
    caller: &AuthedPrincipal,
) -> Result<(), Response> {
    let visible: bool = sqlx::query_scalar(
        "SELECT EXISTS ( \
             SELECT 1 FROM core.team t \
               JOIN core.team_member m \
                 ON m.team_id = t.id AND m.tenant_id = t.tenant_id AND m.principal_id = $3 \
              WHERE t.id = $1 AND t.tenant_id = $2)",
    )
    .bind(team_id)
    .bind(caller.tenant_id)
    .bind(caller.principal_id)
    .fetch_one(pool)
    .await
    .map_err(|err| repository_error(RepositoryError::Db(err)))?;
    if visible {
        Ok(())
    } else {
        Err(repository_error(RepositoryError::ScopeNotFound))
    }
}

/// 统一 Git 凭证作用域授权（project / product / team）。
async fn scope_in_tenant(
    pool: &sqlx::PgPool,
    scope_type: &str,
    scope_id: Uuid,
    caller: &AuthedPrincipal,
) -> Result<(), Response> {
    match scope_type {
        CREDENTIAL_SCOPE_PROJECT => project_in_tenant(pool, scope_id, caller).await,
        CREDENTIAL_SCOPE_PRODUCT => {
            crate::support::require_product_member(pool, scope_id, caller)
                .await
                .map_err(IntoResponse::into_response)
        }
        CREDENTIAL_SCOPE_TEAM => team_in_tenant(pool, scope_id, caller).await,
        _ => Err(repository_error(RepositoryError::Validation(
            "invalid credential scope",
        ))),
    }
}

async fn repository_in_tenant(
    pool: &sqlx::PgPool,
    repository_id: Uuid,
    tenant_id: Uuid,
) -> Result<(), Response> {
    match guard_query_repo(pool)
        .repository_exists(tenant_id, repository_id)
        .await
        .map(|exists| if exists { Some(Uuid::default()) } else { None })
    {
        Ok(Some(_)) => Ok(()),
        Ok(None) => Err(repository_error(RepositoryError::NotFound)),
        Err(err) => Err(repository_error(RepositoryError::Db(err))),
    }
}

async fn list_handler(
    State(state): State<AppState>,
    Extension(principal): Extension<AuthedPrincipal>,
    Path(project_id): Path<Uuid>,
) -> Response {
    if let Err(resp) = project_in_tenant(&state.pool, project_id, &principal).await {
        return resp;
    }
    match list_repositories(&state.pool, project_id).await {
        Ok(items) => {
            let total = items.len();
            (
                StatusCode::OK,
                Json(json!({ "items": items, "total": total })),
            )
                .into_response()
        }
        Err(err) => repository_error(err),
    }
}

async fn create_handler(
    State(state): State<AppState>,
    Extension(principal): Extension<AuthedPrincipal>,
    Path(project_id): Path<Uuid>,
    Json(req): Json<CreateRepositoryRequest>,
) -> Response {
    if let Err(resp) = project_in_tenant(&state.pool, project_id, &principal).await {
        return resp;
    }
    let actor = principal.audit_actor();
    match create_repository(&state.pool, project_id, &actor, req).await {
        Ok(row) => (StatusCode::CREATED, Json(row)).into_response(),
        Err(err) => repository_error(err),
    }
}

async fn update_handler(
    State(state): State<AppState>,
    Extension(principal): Extension<AuthedPrincipal>,
    Path(repository_id): Path<Uuid>,
    Json(req): Json<UpdateRepositoryRequest>,
) -> Response {
    if let Err(resp) = repository_in_tenant(&state.pool, repository_id, principal.tenant_id).await {
        return resp;
    }
    let actor = principal.audit_actor();
    match update_repository(&state.pool, repository_id, &actor, req).await {
        Ok(row) => (StatusCode::OK, Json(row)).into_response(),
        Err(err) => repository_error(err),
    }
}

async fn delete_handler(
    State(state): State<AppState>,
    Extension(principal): Extension<AuthedPrincipal>,
    Path(repository_id): Path<Uuid>,
) -> Response {
    if let Err(resp) = repository_in_tenant(&state.pool, repository_id, principal.tenant_id).await {
        return resp;
    }
    let actor = principal.audit_actor();
    match delete_repository(&state.pool, repository_id, &actor).await {
        Ok(()) => (StatusCode::OK, Json(json!({ "id": repository_id }))).into_response(),
        Err(err) => repository_error(err),
    }
}

/// S01-03 §6.2：确认更新采用基准。前端在 `head_commit_sha != selected_commit`
/// （New commits detected）时展示差异并调本端点；人类确认后 Confirmed 基准前移。
async fn confirm_version_handler(
    State(state): State<AppState>,
    Extension(principal): Extension<AuthedPrincipal>,
    Path(repository_id): Path<Uuid>,
    Json(req): Json<ConfirmVersionRequest>,
) -> Response {
    if let Err(resp) = repository_in_tenant(&state.pool, repository_id, principal.tenant_id).await {
        return resp;
    }
    let actor = principal.audit_actor();
    match confirm_repository_version(&state.pool, repository_id, &actor, req).await {
        Ok(row) => (StatusCode::OK, Json(row)).into_response(),
        Err(err) => repository_error(err),
    }
}

async fn verify_handler(
    State(state): State<AppState>,
    Extension(principal): Extension<AuthedPrincipal>,
    Path(repository_id): Path<Uuid>,
) -> Response {
    if let Err(resp) = repository_in_tenant(&state.pool, repository_id, principal.tenant_id).await {
        return resp;
    }
    let actor = principal.audit_actor();
    match verify_repository(&state.pool, repository_id, &actor).await {
        Ok(outcome) => (StatusCode::OK, Json(outcome)).into_response(),
        Err(err) => repository_error(err),
    }
}

/// S1（2026-11-13）：单仓库手动增量分析。
///
/// 请求体可省略；`idempotency_key` 由调用方持有防双击（同键重放零副作用），
async fn archive_handler(
    State(state): State<AppState>,
    Extension(principal): Extension<AuthedPrincipal>,
    Path(repository_id): Path<Uuid>,
) -> Response {
    if let Err(resp) = repository_in_tenant(&state.pool, repository_id, principal.tenant_id).await {
        return resp;
    }
    let actor = principal.audit_actor();
    match archive_repository(&state.pool, repository_id, &actor).await {
        Ok(row) => (StatusCode::OK, Json(row)).into_response(),
        Err(err) => repository_error(err),
    }
}

async fn list_keys_handler(
    State(state): State<AppState>,
    Extension(principal): Extension<AuthedPrincipal>,
    Path(project_id): Path<Uuid>,
) -> Response {
    if let Err(resp) = project_in_tenant(&state.pool, project_id, &principal).await {
        return resp;
    }
    match list_ssh_keys(&state.pool, project_id).await {
        Ok(items) => {
            let total = items.len();
            (
                StatusCode::OK,
                Json(json!({ "items": items, "total": total })),
            )
                .into_response()
        }
        Err(err) => repository_error(err),
    }
}

#[derive(Debug, Default, Deserialize)]
struct CreateKeyRequest {
    #[serde(default)]
    rotate: bool,
}

async fn create_key_handler(
    State(state): State<AppState>,
    Extension(principal): Extension<AuthedPrincipal>,
    Path(project_id): Path<Uuid>,
    body: Option<Json<CreateKeyRequest>>,
) -> Response {
    if let Err(resp) = project_in_tenant(&state.pool, project_id, &principal).await {
        return resp;
    }
    let rotate = body.map(|Json(req)| req.rotate).unwrap_or(false);
    let actor = principal.audit_actor();
    match ensure_ssh_key(&state.pool, project_id, &actor, rotate).await {
        Ok(view) => (StatusCode::OK, Json(view)).into_response(),
        Err(err) => repository_error(err),
    }
}

#[derive(Debug, Deserialize)]
struct ImportKeyRequest {
    private_key: String,
    /// key 名称（label 即身份：同名 = 替换该把）；缺省 'imported'。
    #[serde(default)]
    label: Option<String>,
}

/// 粘贴导入外部私钥：私钥只进不出，响应仅含推导出的公钥与指纹。
/// 无效私钥（格式错误 / 带口令）→ 400 Validation。
async fn import_key_handler(
    State(state): State<AppState>,
    Extension(principal): Extension<AuthedPrincipal>,
    Path(project_id): Path<Uuid>,
    Json(req): Json<ImportKeyRequest>,
) -> Response {
    if let Err(resp) = project_in_tenant(&state.pool, project_id, &principal).await {
        return resp;
    }
    let actor = principal.audit_actor();
    match import_ssh_key(
        &state.pool,
        project_id,
        &actor,
        &req.private_key,
        req.label.as_deref().unwrap_or("imported"),
    )
    .await
    {
        Ok(view) => (StatusCode::OK, Json(view)).into_response(),
        Err(err) => repository_error(err),
    }
}

#[derive(Debug, Deserialize)]
struct BindKeyRequest {
    /// 要绑定的 key id；null = 解绑（回退项目默认）。
    #[serde(default)]
    ssh_key_id: Option<Uuid>,
}

/// PUT /repositories/{id}/ssh-key：仓库绑定/解绑一把 key（迁移 0022）。
/// 越权 key / 已吊销 key → 400；key 不存在 → 404；归档仓库 → 409。
async fn bind_key_handler(
    State(state): State<AppState>,
    Extension(principal): Extension<AuthedPrincipal>,
    Path(repository_id): Path<Uuid>,
    Json(req): Json<BindKeyRequest>,
) -> Response {
    if let Err(resp) = repository_in_tenant(&state.pool, repository_id, principal.tenant_id).await {
        return resp;
    }
    let actor = principal.audit_actor();
    match bind_repository_ssh_key(&state.pool, repository_id, &actor, req.ssh_key_id).await {
        Ok(row) => (StatusCode::OK, Json(row)).into_response(),
        Err(err) => repository_error(err),
    }
}

/// DELETE /ssh-keys/{key_id}：吊销指定 key（被 verified 仓库绑定 → 409 key_in_use）。
#[derive(Deserialize)]
struct RenameKeyBody {
    label: String,
}

async fn list_keys_scoped_response(
    state: &AppState,
    principal: &AuthedPrincipal,
    scope_type: &str,
    scope_id: Uuid,
) -> Response {
    if let Err(resp) = scope_in_tenant(&state.pool, scope_type, scope_id, principal).await {
        return resp;
    }
    match list_ssh_keys_in_scope(&state.pool, scope_type, scope_id).await {
        Ok(items) => {
            let total = items.len();
            (
                StatusCode::OK,
                Json(json!({ "items": items, "total": total })),
            )
                .into_response()
        }
        Err(err) => repository_error(err),
    }
}

async fn create_key_scoped_response(
    state: &AppState,
    principal: &AuthedPrincipal,
    scope_type: &str,
    scope_id: Uuid,
    rotate: bool,
) -> Response {
    if let Err(resp) = scope_in_tenant(&state.pool, scope_type, scope_id, principal).await {
        return resp;
    }
    let actor = principal.audit_actor();
    match ensure_ssh_key_in_scope(&state.pool, scope_type, scope_id, &actor, rotate).await {
        Ok(view) => (StatusCode::OK, Json(view)).into_response(),
        Err(err) => repository_error(err),
    }
}

async fn import_key_scoped_response(
    state: &AppState,
    principal: &AuthedPrincipal,
    scope_type: &str,
    scope_id: Uuid,
    req: ImportKeyRequest,
) -> Response {
    if let Err(resp) = scope_in_tenant(&state.pool, scope_type, scope_id, principal).await {
        return resp;
    }
    let actor = principal.audit_actor();
    match import_ssh_key_in_scope(
        &state.pool,
        scope_type,
        scope_id,
        &actor,
        &req.private_key,
        req.label.as_deref().unwrap_or("imported"),
    )
    .await
    {
        Ok(view) => (StatusCode::OK, Json(view)).into_response(),
        Err(err) => repository_error(err),
    }
}

async fn list_product_keys_handler(
    State(state): State<AppState>,
    Extension(principal): Extension<AuthedPrincipal>,
    Path(product_id): Path<Uuid>,
) -> Response {
    list_keys_scoped_response(&state, &principal, CREDENTIAL_SCOPE_PRODUCT, product_id).await
}

async fn create_product_key_handler(
    State(state): State<AppState>,
    Extension(principal): Extension<AuthedPrincipal>,
    Path(product_id): Path<Uuid>,
    body: Option<Json<CreateKeyRequest>>,
) -> Response {
    let rotate = body.map(|Json(req)| req.rotate).unwrap_or(false);
    create_key_scoped_response(&state, &principal, CREDENTIAL_SCOPE_PRODUCT, product_id, rotate)
        .await
}

async fn import_product_key_handler(
    State(state): State<AppState>,
    Extension(principal): Extension<AuthedPrincipal>,
    Path(product_id): Path<Uuid>,
    Json(req): Json<ImportKeyRequest>,
) -> Response {
    import_key_scoped_response(&state, &principal, CREDENTIAL_SCOPE_PRODUCT, product_id, req)
        .await
}

async fn list_team_keys_handler(
    State(state): State<AppState>,
    Extension(principal): Extension<AuthedPrincipal>,
    Path(team_id): Path<Uuid>,
) -> Response {
    list_keys_scoped_response(&state, &principal, CREDENTIAL_SCOPE_TEAM, team_id).await
}

async fn create_team_key_handler(
    State(state): State<AppState>,
    Extension(principal): Extension<AuthedPrincipal>,
    Path(team_id): Path<Uuid>,
    body: Option<Json<CreateKeyRequest>>,
) -> Response {
    let rotate = body.map(|Json(req)| req.rotate).unwrap_or(false);
    create_key_scoped_response(&state, &principal, CREDENTIAL_SCOPE_TEAM, team_id, rotate).await
}

async fn import_team_key_handler(
    State(state): State<AppState>,
    Extension(principal): Extension<AuthedPrincipal>,
    Path(team_id): Path<Uuid>,
    Json(req): Json<ImportKeyRequest>,
) -> Response {
    import_key_scoped_response(&state, &principal, CREDENTIAL_SCOPE_TEAM, team_id, req).await
}

/// S2（2026-11-14）：重命名一把 key（label 即名称；独立设置页改名通道）。
async fn rename_key_handler(
    State(state): State<AppState>,
    Extension(principal): Extension<AuthedPrincipal>,
    Path(key_id): Path<Uuid>,
    Json(body): Json<RenameKeyBody>,
) -> Response {
    // key 不存在 / 跨租户 / 作用域不可见一律按不存在处理。
    let scope = match ssh_key_scope(&state.pool, key_id).await {
        Ok(Some(scope)) => scope,
        Ok(None) => return repository_error(RepositoryError::SshKeyNotFound),
        Err(err) => return repository_error(err),
    };
    let (scope_type, scope_id, tenant_id) = scope;
    if tenant_id != principal.tenant_id {
        return repository_error(RepositoryError::SshKeyNotFound);
    }
    if let Err(resp) = scope_in_tenant(&state.pool, &scope_type, scope_id, &principal).await {
        return resp;
    }
    let actor = principal.audit_actor();
    match rename_ssh_key_in_scope(
        &state.pool,
        &scope_type,
        scope_id,
        &actor,
        key_id,
        &body.label,
    )
    .await
    {
        Ok(view) => (StatusCode::OK, Json(view)).into_response(),
        Err(err) => repository_error(err),
    }
}

async fn revoke_one_key_handler(
    State(state): State<AppState>,
    Extension(principal): Extension<AuthedPrincipal>,
    Path(key_id): Path<Uuid>,
) -> Response {
    let scope = match ssh_key_scope(&state.pool, key_id).await {
        Ok(Some(scope)) => scope,
        Ok(None) => return repository_error(RepositoryError::SshKeyNotFound),
        Err(err) => return repository_error(err),
    };
    let (scope_type, scope_id, tenant_id) = scope;
    if tenant_id != principal.tenant_id {
        return repository_error(RepositoryError::SshKeyNotFound);
    }
    if let Err(resp) = scope_in_tenant(&state.pool, &scope_type, scope_id, &principal).await {
        return resp;
    }
    let actor = principal.audit_actor();
    match revoke_ssh_key_in_scope(&state.pool, &scope_type, scope_id, &actor, key_id).await {
        Ok(()) => (StatusCode::OK, Json(json!({ "id": key_id }))).into_response(),
        Err(err) => repository_error(err),
    }
}
