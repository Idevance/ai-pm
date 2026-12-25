//! `/v1/pm/devices*`：开发环境目录域（T-088）。
//!
//! 边界（Codex Bootstrap V1.3 §5.4.1、评审 P0-1/P0-2）：
//! - Device 是**目录实体**，不持有执行凭据；登记 / 绑定**不产生**项目或仓库权限。
//! - 可见范围沿 `core.tenant_member.role` 唯一事实源：member 见自己的设备并可撤销
//!   自己的；tenant owner / admin 见全租户设备并可撤销任意设备；他人设备一律 404。
//! - `verified_repositories` 只表示服务端确认的仓库身份与项目归属。
//! - Ready 只描述设备自身；`GET /{id}` 的 `bindings[].project_accessible` 按**调用人**
//!   实时派生，不落库。
//!
//! 错误体沿用 `support` 的 `{message}` 约定。身份沿用 `AuthedPrincipal`（T-021a）。

use axum::{
    extract::{Extension, Path, State},
    http::StatusCode,
    response::{IntoResponse, Response},
    routing::{delete, get, post},
    Json, Router,
};
use serde::Deserialize;
use serde_json::json;
use uuid::Uuid;

use crate::auth::AuthedPrincipal;
use crate::routes::AppState;
use crate::support::repos::guard_query_repo;
use pm_application::devenv::{
    bind_project, get_device, list_devices, register_device, report_checks, revoke_device,
    unbind_binding, BindingRow, DeviceChecks, DeviceDetail, DeviceError, DeviceRow,
    RegisterDeviceRequest,
};
use pm_application::repo::GuardQueryRepo;

pub(crate) fn router() -> Router<AppState> {
    Router::new()
        .route("/v1/pm/devices", get(list_handler).post(register_handler))
        .route("/v1/pm/devices/{device_id}", get(detail_handler))
        .route("/v1/pm/devices/{device_id}/bindings", post(bind_handler))
        .route(
            "/v1/pm/devices/{device_id}/bindings/{binding_id}",
            delete(unbind_handler),
        )
        .route("/v1/pm/devices/{device_id}/checks", post(checks_handler))
        .route("/v1/pm/devices/{device_id}/revoke", post(revoke_handler))
        // V-05-1 Client Registry（0049）：凭据签发/撤销/权限裁剪。
        .route(
            "/v1/pm/devices/{device_id}/credential",
            post(issue_credential_handler).delete(revoke_credential_handler),
        )
        .route(
            "/v1/pm/devices/{device_id}/credential/permissions",
            axum::routing::put(set_permissions_handler),
        )
}

// ───────────────────────────── 请求体 ─────────────────────────────

#[derive(Debug, Deserialize)]
struct RegisterBody {
    /// 客户端持久化的设备 id（`device.json`）；缺省 = 首次登记。
    device_id: Option<Uuid>,
    name: String,
    platform: String,
    os_version: Option<String>,
    executor_kind: Option<String>,
    executor_version: Option<String>,
    /// D-2=c：领取型 Runner 载体声明（缺省 false）。团队归属登记必须缺省/false
    ///（true 被拒绝——DEV-TASK-084 设计 §4.2）。
    #[serde(default)]
    is_runner: bool,
    /// DEV-TASK-084：团队归属登记（缺省 None = 个人归属，存量行为不变）。
    /// 非 None 时要求调用人是该 Team 的有效人类 Owner（交互人类通道），否则 404。
    owner_team_id: Option<Uuid>,
}

#[derive(Debug, Deserialize)]
struct BindBody {
    project_id: Uuid,
    #[serde(default)]
    declared_repository_ids: Vec<Uuid>,
}

#[derive(Debug, Deserialize)]
struct ChecksBody {
    #[serde(default)]
    installed: bool,
    #[serde(default)]
    connected: bool,
    #[serde(default)]
    tool: bool,
    #[serde(default)]
    accessible_repositories: Vec<Uuid>,
    evidence: Option<serde_json::Value>,
}

// ───────────────────────────── handlers ─────────────────────────────

async fn register_handler(
    State(state): State<AppState>,
    Extension(principal): Extension<AuthedPrincipal>,
    Json(body): Json<RegisterBody>,
) -> Response {
    let req = RegisterDeviceRequest {
        device_id: body.device_id,
        name: body.name,
        platform: body.platform,
        os_version: body.os_version,
        executor_kind: body.executor_kind,
        executor_version: body.executor_version,
        is_runner: Some(body.is_runner),
        owner_team_id: body.owner_team_id,
    };
    match register_device(&state.pool, &principal.human_actor(), &req).await {
        Ok(outcome) => {
            let status = if outcome.reused {
                StatusCode::OK
            } else {
                StatusCode::CREATED
            };
            let mut v = device_json(&outcome.device);
            v["reused"] = json!(outcome.reused);
            (status, Json(v)).into_response()
        }
        Err(e) => map_err(e),
    }
}

async fn list_handler(
    State(state): State<AppState>,
    Extension(principal): Extension<AuthedPrincipal>,
) -> Response {
    match list_devices(&state.pool, &principal.human_actor()).await {
        Ok(rows) => Json(json!({
            "items": rows.iter().map(device_json).collect::<Vec<_>>(),
            "total": rows.len(),
        }))
        .into_response(),
        Err(e) => map_err(e),
    }
}

async fn detail_handler(
    State(state): State<AppState>,
    Extension(principal): Extension<AuthedPrincipal>,
    Path(device_id): Path<Uuid>,
) -> Response {
    match get_device(&state.pool, &principal.human_actor(), device_id).await {
        Ok(detail) => Json(detail_json(&detail)).into_response(),
        Err(e) => map_err(e),
    }
}

async fn bind_handler(
    State(state): State<AppState>,
    Extension(principal): Extension<AuthedPrincipal>,
    Path(device_id): Path<Uuid>,
    Json(body): Json<BindBody>,
) -> Response {
    match bind_project(
        &state.pool,
        &principal.human_actor(),
        device_id,
        body.project_id,
        &body.declared_repository_ids,
    )
    .await
    {
        Ok(b) => (StatusCode::OK, Json(binding_json(&b, None))).into_response(),
        Err(e) => map_err(e),
    }
}

async fn unbind_handler(
    State(state): State<AppState>,
    Extension(principal): Extension<AuthedPrincipal>,
    Path((device_id, binding_id)): Path<(Uuid, Uuid)>,
) -> Response {
    match unbind_binding(&state.pool, &principal.human_actor(), device_id, binding_id).await {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(e) => map_err(e),
    }
}

async fn checks_handler(
    State(state): State<AppState>,
    Extension(principal): Extension<AuthedPrincipal>,
    Path(device_id): Path<Uuid>,
    Json(body): Json<ChecksBody>,
) -> Response {
    let checks = DeviceChecks {
        installed: body.installed,
        connected: body.connected,
        tool: body.tool,
        accessible_repositories: body.accessible_repositories,
        evidence: body.evidence,
    };
    match report_checks(&state.pool, &principal.human_actor(), device_id, &checks).await {
        Ok(d) => Json(device_json(&d)).into_response(),
        Err(e) => map_err(e),
    }
}

/// 凭据管理守卫的归属信息（`ensure_credential_manager` 返回，供响应带出）。
struct DeviceOwnership {
    owner_kind: String,
    owner_team_id: Option<Uuid>,
}

/// 凭据管理动作（守卫口径差异）：
/// - `Issue` / `SetPermissions`（OD-03）：仅所属 Team 的 Owner（TrustedHuman）；
/// - `Revoke`（OD-03 兜底）：另允许可信人类的**租户 Owner**（`principal.is_admin`
///   ——`core.tenant_member.role` 唯一事实源）作为兜底撤销人。
#[derive(Clone, Copy, PartialEq, Eq)]
enum CredentialAction {
    Issue,
    SetPermissions,
    Revoke,
}

/// V-05-1 守卫（DEV-TASK-084 扩展团队归属分支）：按设备归属种类分流——
/// - 个人归属设备（存量行为不变）：device owner（任意通道，设备 owner 行视为
///   显式资源级授权）或 TrustedHuman 租户 admin；
/// - 团队归属设备：该 Team 的有效人类 Owner（TrustedHuman 通道，按团队限定的
///   Owner 原语）；`Revoke` 另允许可信人类的租户 Owner 兜底（OD-03）。
///
/// 租户内其他 Team 的 Owner 与（非兜底场景的）租户管理员不因此获得管理权。
/// 其余一律 404，不泄露存在性。返回归属信息供签发响应带出 `owner_team_id`。
async fn ensure_credential_manager(
    state: &AppState,
    principal: &AuthedPrincipal,
    device_id: Uuid,
    action: CredentialAction,
) -> Result<DeviceOwnership, Response> {
    let db_err = |e: sqlx::Error| {
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "code": "internal", "message": e.to_string() })),
        )
            .into_response()
    };
    let ownership = guard_query_repo(&state.pool)
        .device_ownership(principal.tenant_id, device_id)
        .await
        .map_err(db_err)?;
    let Some((owner_kind, owner_principal_id, owner_team_id)) = ownership else {
        return Err(not_found_response());
    };
    let trusted_human = pm_application::authz::CallerScope::from_auth_mode(&principal.auth_mode)
        == pm_application::authz::CallerScope::TrustedHuman;
    // DEV-TASK-051（043 F-1 同族）：`is_admin` 是租户角色字段，机器令牌解析到
    // 同一管理员主体时不得借它管理他人设备/签发凭据（V-05-1 保护面）。
    // 设备 owner 行是显式资源级授权（设备绑定该主体），对 ExplicitGrant 通道
    // 仍然有效；跨设备管理角色权限仅 TrustedHuman 可用。其余一律 404
    // 不泄露存在性。
    let allowed = match owner_kind.as_str() {
        // 个人归属：存量口径不变。
        "principal" => {
            owner_principal_id == Some(principal.principal_id)
                || (trusted_human && principal.is_admin)
        }
        // 团队归属：该 Team Owner（TrustedHuman）；撤销另允许租户 Owner 兜底。
        "team" => {
            let Some(team_id) = owner_team_id else {
                return Err(not_found_response());
            };
            let is_team_owner = pm_application::authz::is_scoped_team_owner(
                &state.pool,
                principal.tenant_id,
                team_id,
                principal.principal_id,
                pm_application::authz::CallerScope::from_auth_mode(&principal.auth_mode),
            )
            .await
            .map_err(|e| db_err(sqlx::Error::Protocol(e.to_string())))?;
            is_team_owner
                || (action == CredentialAction::Revoke && trusted_human && principal.is_admin)
        }
        // 未知归属（CHECK 之外，防御）：fail-closed。
        _ => false,
    };
    if !allowed {
        return Err(not_found_response());
    }
    Ok(DeviceOwnership {
        owner_kind,
        owner_team_id,
    })
}

fn not_found_response() -> Response {
    (
        StatusCode::NOT_FOUND,
        Json(json!({ "code": "device_not_found", "message": "device not found" })),
    )
        .into_response()
}

/// V-05-1（约束 A）：签发凭据——明文仅本响应返回一次；已有未撤销凭据 → 409。
async fn issue_credential_handler(
    State(state): State<AppState>,
    Extension(principal): Extension<AuthedPrincipal>,
    Path(device_id): Path<Uuid>,
) -> Response {
    let ownership =
        match ensure_credential_manager(&state, &principal, device_id, CredentialAction::Issue)
            .await
        {
            Ok(o) => o,
            Err(resp) => return resp,
        };
    let actor = principal.audit_actor();
    match pm_application::device_credential::issue_device_credential(
        &state.pool,
        principal.tenant_id,
        device_id,
        &actor,
    )
    .await
    {
        Ok(issued) => (
            StatusCode::CREATED,
            Json(json!({
                "device_id": issued.device_id,
                "key": issued.plaintext,
                "issued_at": issued.issued_at,
                "warning": "store this key now; it is not retrievable later",
                // DEV-TASK-084（设计 §4.10 REST）：签发响应带出归属；团队设备的
                // `owner_team_id` 非空（对外可观察变更，IVP-AI-PM-MCP-001 §10）。
                "owner_kind": ownership.owner_kind,
                "owner_team_id": ownership.owner_team_id,
            })),
        )
            .into_response(),
        Err(pm_application::device_credential::DeviceCredentialError::ActiveCredentialExists) => (
            StatusCode::CONFLICT,
            Json(json!({ "code": "CREDENTIAL_ACTIVE", "message": "revoke the active credential first" })),
        )
            .into_response(),
        Err(pm_application::device_credential::DeviceCredentialError::NotFound) => (
            StatusCode::NOT_FOUND,
            Json(json!({ "code": "device_not_found", "message": "device not found" })),
        )
            .into_response(),
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "code": "internal", "message": e.to_string() })),
        )
            .into_response(),
    }
}

/// V-05-1（约束 C）：撤销——下一请求起全通道 401（每请求直查库）。幂等。
async fn revoke_credential_handler(
    State(state): State<AppState>,
    Extension(principal): Extension<AuthedPrincipal>,
    Path(device_id): Path<Uuid>,
) -> Response {
    if let Err(resp) =
        ensure_credential_manager(&state, &principal, device_id, CredentialAction::Revoke).await
    {
        return resp;
    }
    let actor = principal.audit_actor();
    match pm_application::device_credential::revoke_device_credential(
        &state.pool,
        principal.tenant_id,
        device_id,
        &actor,
    )
    .await
    {
        Ok(revoked) => Json(json!({ "device_id": device_id, "revoked": revoked })).into_response(),
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "code": "internal", "message": e.to_string() })),
        )
            .into_response(),
    }
}

/// Q-C：granted_permissions 裁剪（签发后可收紧；值域=已知三码）。
#[derive(serde::Deserialize)]
struct SetPermissionsBody {
    granted_permissions: Vec<String>,
}

async fn set_permissions_handler(
    State(state): State<AppState>,
    Extension(principal): Extension<AuthedPrincipal>,
    Path(device_id): Path<Uuid>,
    axum::Json(body): axum::Json<SetPermissionsBody>,
) -> Response {
    if let Err(resp) = ensure_credential_manager(
        &state,
        &principal,
        device_id,
        CredentialAction::SetPermissions,
    )
    .await
    {
        return resp;
    }
    let actor = principal.audit_actor();
    match pm_application::device_credential::set_granted_permissions(
        &state.pool,
        principal.tenant_id,
        device_id,
        &body.granted_permissions,
        &actor,
    )
    .await
    {
        Ok(perms) => {
            Json(json!({ "device_id": device_id, "granted_permissions": perms })).into_response()
        }
        Err(pm_application::device_credential::DeviceCredentialError::NotFound) => (
            StatusCode::NOT_FOUND,
            Json(json!({ "code": "device_not_found", "message": "device not found" })),
        )
            .into_response(),
        Err(e) => (
            StatusCode::BAD_REQUEST,
            Json(json!({ "code": "invalid_permissions", "message": e.to_string() })),
        )
            .into_response(),
    }
}

async fn revoke_handler(
    State(state): State<AppState>,
    Extension(principal): Extension<AuthedPrincipal>,
    Path(device_id): Path<Uuid>,
) -> Response {
    match revoke_device(&state.pool, &principal.human_actor(), device_id).await {
        Ok(d) => Json(device_json(&d)).into_response(),
        Err(e) => map_err(e),
    }
}

// ───────────────────────────── 序列化 ─────────────────────────────

fn device_json(d: &DeviceRow) -> serde_json::Value {
    json!({
        "id": d.id,
        "tenant_id": d.tenant_id,
        // DEV-TASK-084（设计 §4.10 REST；对外可观察变更）：归属三字段——
        // 团队设备 `owner_principal_id` 为 null、`owner_kind='team'`、
        // `owner_team_id` 非空（IVP-AI-PM-MCP-001 §10 兼容性记录）。
        "owner_kind": d.owner_kind.as_str(),
        "owner_principal_id": d.owner_principal_id,
        "owner_team_id": d.owner_team_id,
        "name": d.name,
        "platform": d.platform,
        "os_version": d.os_version,
        "executor_kind": d.executor_kind,
        "executor_version": d.executor_version,
        "status": d.status.as_str(),
        "readiness": d.readiness.map(|r| r.as_str()),
        "last_check_at": d.last_check_at,
        "last_check": d.last_check,
        "revoked_at": d.revoked_at,
        "created_at": d.created_at,
        "updated_at": d.updated_at,
        "is_runner": d.is_runner,
        "last_heartbeat_at": d.last_heartbeat_at,
    })
}

fn binding_json(b: &BindingRow, project_accessible: Option<bool>) -> serde_json::Value {
    let mut v = json!({
        "id": b.id,
        "device_id": b.device_id,
        "project_id": b.project_id,
        "declared_repository_ids": b.declared_repository_ids,
        "verified_repositories": b.verified_repositories,
        "bound_by": b.bound_by,
        "bound_at": b.bound_at,
        "unbound_at": b.unbound_at,
    });
    if let Some(a) = project_accessible {
        v["project_accessible"] = json!(a);
    }
    v
}

fn detail_json(detail: &DeviceDetail) -> serde_json::Value {
    let mut v = device_json(&detail.device);
    v["bindings"] = json!(detail
        .bindings
        .iter()
        .map(|bv| binding_json(&bv.binding, Some(bv.project_accessible)))
        .collect::<Vec<_>>());
    v
}

fn map_err(e: DeviceError) -> Response {
    let (status, message) = match e {
        DeviceError::NotFound => (StatusCode::NOT_FOUND, "device not found".to_string()),
        DeviceError::BindingNotFound => (StatusCode::NOT_FOUND, "binding not found".to_string()),
        DeviceError::Validation(m) => (StatusCode::BAD_REQUEST, m),
        DeviceError::Db(m) => {
            tracing::error!(error = %m, "devenv internal error");
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                "internal error".to_string(),
            )
        }
    };
    (status, Json(json!({ "message": message }))).into_response()
}
