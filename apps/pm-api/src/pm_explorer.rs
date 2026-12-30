//! Cognition Explorer V1 · Product 工作区 Resources 只读 BFF（PC + ProjC + KB 纵向切片）。
//!
//! 只读编排：把 Resources 页的读取请求转发给 congition 认知服务的只读对象面：
//! - PC（pc-service）：`GET /v1/pc/anchors/{anchor_id}/objects[?limit=&cursor=]` 与
//!   `GET /v1/pc/anchors/{anchor_id}/objects/{object_id}`，锚点固定为
//!   `product:<product_id>`。
//! - ProjC（projc-service）：`GET /v1/projc/projects`、
//!   `GET /v1/projc/projects/{project_id}/objects[?limit=&cursor=]` 与
//!   `GET /v1/projc/projects/{project_id}/objects/{object_id}`；ProjC 读取是
//!   Project 范围，BFF 先过 Product 成员可见性，再校验该 Product 与目标 Project
//!   存在**有效关联**（IV-ACCESS-001：Product 成员 + 有效关联 = 充分授权，
//!   不额外要求 Project ACL；未关联一律 404，不泄露存在性）。
//! - KB（kb-service）：`GET /v1/kb/documents[?limit=&cursor=]` 与
//!   `GET /v1/kb/documents/{document_id}`；KB 是单一权威知识仓库，不按
//!   Project/Product 分区，BFF 只要求调用方是该 Product 的成员。
//!
//! 职责边界：
//! - 授权：先过 [`require_product_member`]（Product 成员可见；不可见一律 404，
//!   不泄露存在性）；provider 侧缺失对象同样折叠为 404 `resource not found`。
//! - 组合层不重新解释 Domain 事实：成功响应原样透传 provider JSON（`id`、
//!   `kind`/`type`、`revision`、`path`、`body_markdown` 等字段由权威服务定义）。
//! - 未配置对应只读客户端（`AI_PM_PC_READ_*` / `AI_PM_PROJC_READ_*` /
//!   `AI_PM_KB_READ_*`）⇒ 503 fail-closed，绝不回落到示例数据。
//!
//! 端点（Product 范围）：
//! - `GET /v1/pm/products/{product_id}/resources/pc/objects`
//! - `GET /v1/pm/products/{product_id}/resources/pc/objects/{object_id}`
//! - `GET /v1/pm/products/{product_id}/resources/projc/projects`
//! - `GET /v1/pm/products/{product_id}/resources/projc/projects/{project_id}/objects`
//! - `GET /v1/pm/products/{product_id}/resources/projc/projects/{project_id}/objects/{object_id}`
//! - `GET /v1/pm/products/{product_id}/resources/kb/documents`
//! - `GET /v1/pm/products/{product_id}/resources/kb/documents/{document_id}`

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use axum::{
    extract::{Extension, Path, Query, State},
    http::StatusCode,
    routing::get,
    Json, Router,
};
use sqlx::PgPool;
use uuid::Uuid;

use crate::auth::AuthedPrincipal;
use crate::routes::AppState;
use crate::support::{require_product_member, ApiError, ApiResult};
use pm_infrastructure::kb_read_client::{KbReadClient, KbReadError};
use pm_infrastructure::pc_read_client::{PcReadClient, PcReadError};
use pm_infrastructure::projc_read_client::{ProjCReadClient, ProjCReadError};

/// 与 pc-service 的列表上限（`MAX_LIST_LIMIT = 200`）保持一致；越界在 BFF 直接 400。
const MAX_LIST_LIMIT: u32 = 200;

pub(crate) fn router() -> Router<AppState> {
    Router::new()
        .route(
            "/v1/pm/products/{product_id}/resources/pc/objects",
            get(list_pc_objects),
        )
        .route(
            "/v1/pm/products/{product_id}/resources/pc/objects/{object_id}",
            get(get_pc_object),
        )
        .route(
            "/v1/pm/products/{product_id}/resources/projc/projects",
            get(list_projc_projects),
        )
        .route(
            "/v1/pm/products/{product_id}/resources/projc/projects/{project_id}/objects",
            get(list_projc_objects),
        )
        .route(
            "/v1/pm/products/{product_id}/resources/projc/projects/{project_id}/objects/{object_id}",
            get(get_projc_object),
        )
        .route(
            "/v1/pm/products/{product_id}/resources/kb/documents",
            get(list_kb_documents),
        )
        .route(
            "/v1/pm/products/{product_id}/resources/kb/documents/{document_id}",
            get(get_kb_document),
        )
}

/// `GET .../resources/pc/objects?limit=&cursor=`：PC 对象列表（元数据，不含正文）。
async fn list_pc_objects(
    State(state): State<AppState>,
    Extension(caller): Extension<AuthedPrincipal>,
    Path(product_id): Path<Uuid>,
    Query(params): Query<HashMap<String, String>>,
) -> ApiResult<Json<serde_json::Value>> {
    require_product_member(&state.pool, product_id, &caller).await?;
    let (limit, cursor) = parse_list_query(&params)?;
    let client = pc_read_client(&state)?;
    let body = client
        .list_objects(&product_id.to_string(), limit, cursor.as_deref())
        .await
        .map_err(map_pc_error)?;
    Ok(Json(body))
}

/// `GET .../resources/pc/objects/{object_id}`：PC 对象详情（含 Markdown 正文）。
async fn get_pc_object(
    State(state): State<AppState>,
    Extension(caller): Extension<AuthedPrincipal>,
    Path((product_id, object_id)): Path<(Uuid, String)>,
) -> ApiResult<Json<serde_json::Value>> {
    require_product_member(&state.pool, product_id, &caller).await?;
    let client = pc_read_client(&state)?;
    let body = client
        .get_object(&product_id.to_string(), &object_id)
        .await
        .map_err(map_pc_error)?;
    Ok(Json(body))
}

fn pc_read_client(state: &AppState) -> ApiResult<&Arc<PcReadClient>> {
    state.pc_read.as_ref().ok_or_else(|| {
        ApiError::Text(
            StatusCode::SERVICE_UNAVAILABLE,
            "pc cognition service is not configured".to_string(),
        )
    })
}

/// 列表查询参数校验：`limit` 1..=200（缺省沿用 provider 默认），`cursor` 透传
/// 不透明游标原文。
fn parse_list_query(params: &HashMap<String, String>) -> ApiResult<(Option<u32>, Option<String>)> {
    let limit = match params.get("limit").map(|v| v.trim()) {
        None | Some("") => None,
        Some(raw) => {
            let parsed = raw
                .parse::<u32>()
                .ok()
                .filter(|n| (1..=MAX_LIST_LIMIT).contains(n))
                .ok_or(ApiError::BadRequest(
                    "limit must be an integer between 1 and 200",
                ))?;
            Some(parsed)
        }
    };
    let cursor = params.get("cursor").filter(|v| !v.is_empty()).cloned();
    Ok((limit, cursor))
}

/// PC provider 错误 → API 错误。404 折叠为不泄露存在性的固定文案；provider
/// 401/403（服务间凭据被拒）与 5xx/传输失败都不把上游细节暴露给浏览器。
fn map_pc_error(err: PcReadError) -> ApiError {
    match err {
        PcReadError::BadRequest(code) => ApiError::Text(
            StatusCode::BAD_REQUEST,
            format!("invalid resource request ({code})"),
        ),
        PcReadError::NotFound(_) => ApiError::NotFound("resource not found"),
        PcReadError::Unauthorized(code) => {
            tracing::warn!(provider_code = %code, "pc read provider rejected AI-PM service credentials");
            ApiError::Text(
                StatusCode::BAD_GATEWAY,
                "pc cognition service rejected service credentials".to_string(),
            )
        }
        PcReadError::Unavailable(reason) => {
            tracing::warn!(reason = %reason, "pc read provider unavailable");
            ApiError::Text(
                StatusCode::SERVICE_UNAVAILABLE,
                "pc cognition service is unavailable".to_string(),
            )
        }
    }
}

// ───────────────────────────── ProjC（Project 范围，经 Product 关联授权）

/// `GET .../resources/projc/projects`：与该 Product 有效关联、且 ProjC provider
/// 确实持有其目录的 Project 列表（读面选择器数据源；每项 `{project_id, name}`）。
async fn list_projc_projects(
    State(state): State<AppState>,
    Extension(caller): Extension<AuthedPrincipal>,
    Path(product_id): Path<Uuid>,
) -> ApiResult<Json<serde_json::Value>> {
    require_product_member(&state.pool, product_id, &caller).await?;
    let client = projc_read_client(&state)?;
    let provider_body = client.list_projects().await.map_err(map_projc_error)?;
    let provider_ids: HashSet<String> = provider_project_ids(&provider_body).into_iter().collect();
    let associated = associated_projects(&state.pool, caller.tenant_id, product_id).await?;
    let projects: Vec<serde_json::Value> = associated
        .into_iter()
        .map(|(id, name)| (id.to_string(), name))
        .filter(|(id, _)| provider_ids.contains(id))
        .map(|(id, name)| serde_json::json!({ "project_id": id, "name": name }))
        .collect();
    Ok(Json(serde_json::json!({ "projects": projects })))
}

/// `GET .../resources/projc/projects/{project_id}/objects?limit=&cursor=`：
/// 指定 Project 的 ProjC 对象列表（元数据，不含正文）。
async fn list_projc_objects(
    State(state): State<AppState>,
    Extension(caller): Extension<AuthedPrincipal>,
    Path((product_id, project_id)): Path<(Uuid, Uuid)>,
    Query(params): Query<HashMap<String, String>>,
) -> ApiResult<Json<serde_json::Value>> {
    require_product_member(&state.pool, product_id, &caller).await?;
    require_product_project_association(&state.pool, caller.tenant_id, product_id, project_id)
        .await?;
    let (limit, cursor) = parse_list_query(&params)?;
    let client = projc_read_client(&state)?;
    let body = client
        .list_objects(&project_id.to_string(), limit, cursor.as_deref())
        .await
        .map_err(map_projc_error)?;
    Ok(Json(body))
}

/// `GET .../resources/projc/projects/{project_id}/objects/{object_id}`：
/// ProjC 对象详情（含 spec 块与 Markdown 正文）。
async fn get_projc_object(
    State(state): State<AppState>,
    Extension(caller): Extension<AuthedPrincipal>,
    Path((product_id, project_id, object_id)): Path<(Uuid, Uuid, String)>,
) -> ApiResult<Json<serde_json::Value>> {
    require_product_member(&state.pool, product_id, &caller).await?;
    require_product_project_association(&state.pool, caller.tenant_id, product_id, project_id)
        .await?;
    let client = projc_read_client(&state)?;
    let body = client
        .get_object(&project_id.to_string(), &object_id)
        .await
        .map_err(map_projc_error)?;
    Ok(Json(body))
}

fn projc_read_client(state: &AppState) -> ApiResult<&Arc<ProjCReadClient>> {
    state.projc_read.as_ref().ok_or_else(|| {
        ApiError::Text(
            StatusCode::SERVICE_UNAVAILABLE,
            "projc cognition service is not configured".to_string(),
        )
    })
}

/// Product 有效关联的 Project（`core.product_project_link.withdrawn_at IS NULL`，
/// 且 Project 未软删、同租户）：`(project_id, project name)`。顺序稳定（关联建立
/// 时间，其次 project_id）。
async fn associated_projects(
    pool: &PgPool,
    tenant_id: Uuid,
    product_id: Uuid,
) -> ApiResult<Vec<(Uuid, String)>> {
    let rows: Vec<(Uuid, String)> = sqlx::query_as(
        "SELECT l.project_id, p.name FROM core.product_project_link l \
           JOIN core.project p ON p.id = l.project_id \
            AND p.tenant_id = l.tenant_id AND p.status <> 'deleted' \
          WHERE l.product_id = $1 AND l.tenant_id = $2 AND l.withdrawn_at IS NULL \
          ORDER BY l.created_at, l.project_id",
    )
    .bind(product_id)
    .bind(tenant_id)
    .fetch_all(pool)
    .await
    .map_err(|e| {
        ApiError::Text(
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("product-project association lookup failed: {e}"),
        )
    })?;
    Ok(rows)
}

/// 校验 Product 与 Project 存在有效关联（IV-ACCESS-001：Product 成员 + 有效关联
/// 即充分授权，不额外要求 Project ACL）；未关联/跨租户/已解除一律 404。
pub(crate) async fn require_product_project_association(
    pool: &PgPool,
    tenant_id: Uuid,
    product_id: Uuid,
    project_id: Uuid,
) -> ApiResult<()> {
    let linked: Option<bool> = sqlx::query_scalar(
        "SELECT EXISTS ( \
             SELECT 1 FROM core.product_project_link l \
               JOIN core.project p ON p.id = l.project_id \
                AND p.tenant_id = l.tenant_id AND p.status <> 'deleted' \
              WHERE l.product_id = $1 AND l.project_id = $2 AND l.tenant_id = $3 \
                AND l.withdrawn_at IS NULL)",
    )
    .bind(product_id)
    .bind(project_id)
    .bind(tenant_id)
    .fetch_one(pool)
    .await
    .map_err(|e| {
        ApiError::Text(
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("product-project association lookup failed: {e}"),
        )
    })?;
    if linked.unwrap_or(false) {
        Ok(())
    } else {
        Err(ApiError::NotFound("project not found"))
    }
}

/// 解析 provider `GET /v1/projc/projects` 响应里的 `projects[].project_id`。
fn provider_project_ids(body: &serde_json::Value) -> Vec<String> {
    body.get("projects")
        .and_then(|v| v.as_array())
        .map(|items| {
            items
                .iter()
                .filter_map(|p| p.get("project_id").and_then(|v| v.as_str()).map(str::to_string))
                .collect()
        })
        .unwrap_or_default()
}

/// ProjC provider 错误 → API 错误。口径与 PC 相同：404 折叠为不泄露存在性的
/// 固定文案；provider 401/403 与 5xx/传输失败不把上游细节暴露给浏览器。
fn map_projc_error(err: ProjCReadError) -> ApiError {
    match err {
        ProjCReadError::BadRequest(code) => ApiError::Text(
            StatusCode::BAD_REQUEST,
            format!("invalid resource request ({code})"),
        ),
        ProjCReadError::NotFound(_) => ApiError::NotFound("resource not found"),
        ProjCReadError::Unauthorized(code) => {
            tracing::warn!(provider_code = %code, "projc read provider rejected AI-PM service credentials");
            ApiError::Text(
                StatusCode::BAD_GATEWAY,
                "projc cognition service rejected service credentials".to_string(),
            )
        }
        ProjCReadError::Unavailable(reason) => {
            tracing::warn!(reason = %reason, "projc read provider unavailable");
            ApiError::Text(
                StatusCode::SERVICE_UNAVAILABLE,
                "projc cognition service is unavailable".to_string(),
            )
        }
    }
}

// ───────────────────────────── KB（单一权威知识仓库，Product 成员可见）

/// `GET .../resources/kb/documents?limit=&cursor=`：KB 文档发现列表（元数据，
/// 不含正文）。
async fn list_kb_documents(
    State(state): State<AppState>,
    Extension(caller): Extension<AuthedPrincipal>,
    Path(product_id): Path<Uuid>,
    Query(params): Query<HashMap<String, String>>,
) -> ApiResult<Json<serde_json::Value>> {
    require_product_member(&state.pool, product_id, &caller).await?;
    let (limit, cursor) = parse_list_query(&params)?;
    let client = kb_read_client(&state)?;
    let body = client
        .list_documents(limit, cursor.as_deref())
        .await
        .map_err(map_kb_error)?;
    Ok(Json(body))
}

/// `GET .../resources/kb/documents/{document_id}`：KB 文档详情（含 Markdown
/// 正文）。
async fn get_kb_document(
    State(state): State<AppState>,
    Extension(caller): Extension<AuthedPrincipal>,
    Path((product_id, document_id)): Path<(Uuid, String)>,
) -> ApiResult<Json<serde_json::Value>> {
    require_product_member(&state.pool, product_id, &caller).await?;
    let client = kb_read_client(&state)?;
    let body = client
        .get_document(&document_id)
        .await
        .map_err(map_kb_error)?;
    Ok(Json(body))
}

fn kb_read_client(state: &AppState) -> ApiResult<&Arc<KbReadClient>> {
    state.kb_read.as_ref().ok_or_else(|| {
        ApiError::Text(
            StatusCode::SERVICE_UNAVAILABLE,
            "kb cognition service is not configured".to_string(),
        )
    })
}

/// KB provider 错误 → API 错误。口径与 PC / ProjC 相同：404 折叠为不泄露
/// 存在性的固定文案；provider 401/403 与 5xx/传输失败不把上游细节暴露给浏览器。
fn map_kb_error(err: KbReadError) -> ApiError {
    match err {
        KbReadError::BadRequest(code) => ApiError::Text(
            StatusCode::BAD_REQUEST,
            format!("invalid resource request ({code})"),
        ),
        KbReadError::NotFound(_) => ApiError::NotFound("resource not found"),
        KbReadError::Unauthorized(code) => {
            tracing::warn!(provider_code = %code, "kb read provider rejected AI-PM service credentials");
            ApiError::Text(
                StatusCode::BAD_GATEWAY,
                "kb cognition service rejected service credentials".to_string(),
            )
        }
        KbReadError::Unavailable(reason) => {
            tracing::warn!(reason = %reason, "kb read provider unavailable");
            ApiError::Text(
                StatusCode::SERVICE_UNAVAILABLE,
                "kb cognition service is unavailable".to_string(),
            )
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn params(pairs: &[(&str, &str)]) -> HashMap<String, String> {
        pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    }

    #[test]
    fn list_query_accepts_bounds_and_opaque_cursor() {
        assert_eq!(parse_list_query(&params(&[])).ok(), Some((None, None)));
        assert_eq!(
            parse_list_query(&params(&[("limit", "1"), ("cursor", "opaque+/=x")])).ok(),
            Some((Some(1), Some("opaque+/=x".to_string())))
        );
        assert_eq!(
            parse_list_query(&params(&[("limit", "200"), ("cursor", "")])).ok(),
            Some((Some(200), None))
        );
        assert_eq!(
            parse_list_query(&params(&[("limit", " ")])).ok(),
            Some((None, None))
        );
    }

    #[test]
    fn list_query_rejects_invalid_limit() {
        for bad in ["0", "201", "-1", "abc", "1.5"] {
            let err = parse_list_query(&params(&[("limit", bad)])).err();
            assert!(
                matches!(err, Some(ApiError::BadRequest(_))),
                "limit {bad} should be rejected"
            );
        }
    }

    #[test]
    fn provider_errors_map_to_stable_http_statuses() {
        let cases = [
            (
                PcReadError::BadRequest("VALIDATION_FAILED".into()),
                StatusCode::BAD_REQUEST,
            ),
            (
                PcReadError::NotFound("OBJECT_NOT_FOUND".into()),
                StatusCode::NOT_FOUND,
            ),
            (
                PcReadError::Unauthorized("AUTHENTICATION_FAILED".into()),
                StatusCode::BAD_GATEWAY,
            ),
            (
                PcReadError::Unavailable("timeout".into()),
                StatusCode::SERVICE_UNAVAILABLE,
            ),
        ];
        for (err, expected) in cases {
            let response = axum::response::IntoResponse::into_response(map_pc_error(err));
            assert_eq!(response.status(), expected);
        }
    }

    #[test]
    fn provider_project_ids_extracts_only_well_formed_entries() {
        let body = serde_json::json!({
            "projects": [
                {"project_id": "00000000-0000-0000-0000-000000000031"},
                {"project_id": 7},
                {"other": "x"},
                {"project_id": "00000000-0000-0000-0000-000000000032"}
            ]
        });
        assert_eq!(
            provider_project_ids(&body),
            vec![
                "00000000-0000-0000-0000-000000000031".to_string(),
                "00000000-0000-0000-0000-000000000032".to_string()
            ]
        );
        assert!(provider_project_ids(&serde_json::json!({})).is_empty());
        assert!(provider_project_ids(&serde_json::json!({"projects": "nope"})).is_empty());
    }

    #[test]
    fn kb_provider_errors_map_to_stable_http_statuses() {
        let cases = [
            (
                KbReadError::BadRequest("VALIDATION_FAILED".into()),
                StatusCode::BAD_REQUEST,
            ),
            (
                KbReadError::NotFound("DOCUMENT_NOT_FOUND".into()),
                StatusCode::NOT_FOUND,
            ),
            (
                KbReadError::Unauthorized("AUTHENTICATION_FAILED".into()),
                StatusCode::BAD_GATEWAY,
            ),
            (
                KbReadError::Unavailable("timeout".into()),
                StatusCode::SERVICE_UNAVAILABLE,
            ),
        ];
        for (err, expected) in cases {
            let response = axum::response::IntoResponse::into_response(map_kb_error(err));
            assert_eq!(response.status(), expected);
        }
    }

    #[test]
    fn projc_provider_errors_map_to_stable_http_statuses() {
        let cases = [
            (
                ProjCReadError::BadRequest("VALIDATION_FAILED".into()),
                StatusCode::BAD_REQUEST,
            ),
            (
                ProjCReadError::NotFound("PROJECT_NOT_FOUND".into()),
                StatusCode::NOT_FOUND,
            ),
            (
                ProjCReadError::Unauthorized("AUTHENTICATION_FAILED".into()),
                StatusCode::BAD_GATEWAY,
            ),
            (
                ProjCReadError::Unavailable("timeout".into()),
                StatusCode::SERVICE_UNAVAILABLE,
            ),
        ];
        for (err, expected) in cases {
            let response = axum::response::IntoResponse::into_response(map_projc_error(err));
            assert_eq!(response.status(), expected);
        }
    }
}
