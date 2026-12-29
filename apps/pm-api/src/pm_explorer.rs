//! Cognition Explorer V1 · Product 工作区 Resources 只读 BFF（PC 纵向切片）。
//!
//! 只读编排：把 Resources 页的 PC 读取请求转发给 congition pc-service 的只读
//! 对象面（`GET /v1/pc/anchors/{anchor_id}/objects[?limit=&cursor=]` 与
//! `GET /v1/pc/anchors/{anchor_id}/objects/{object_id}`），锚点固定为
//! `product:<product_id>`。
//!
//! 职责边界：
//! - 授权：先过 [`require_product_member`]（Product 成员可见；不可见一律 404，
//!   不泄露存在性）；provider 侧缺失对象同样折叠为 404 `resource not found`。
//! - 组合层不重新解释 Domain 事实：成功响应原样透传 provider JSON（`id`、
//!   `kind`、`revision`、`path`、`body_markdown` 等字段由 PC 权威服务定义）。
//! - 未配置 PC 只读客户端（`AI_PM_PC_READ_BASE_URL` / 密钥）⇒ 503 fail-closed，
//!   绝不回落到示例数据。
//!
//! 端点（Product 范围）：
//! - `GET /v1/pm/products/{product_id}/resources/pc/objects`
//! - `GET /v1/pm/products/{product_id}/resources/pc/objects/{object_id}`

use std::collections::HashMap;
use std::sync::Arc;

use axum::{
    extract::{Extension, Path, Query, State},
    http::StatusCode,
    routing::get,
    Json, Router,
};
use uuid::Uuid;

use crate::auth::AuthedPrincipal;
use crate::routes::AppState;
use crate::support::{require_product_member, ApiError, ApiResult};
use pm_infrastructure::pc_read_client::{PcReadClient, PcReadError};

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
}
