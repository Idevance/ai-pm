//! WorkPackage REST 面（DEV-TASK-075 增量 5；DEV-计划-002 §4、DEV-决策-010/011 授权链）。
//!
//! DEV-TASK-140：WP 根锚 = Product（0077 后 `delivery.work_package.project_id`
//! 已删）。全部路由授权改走 `require_product_member`（V0.15 §3：Product 成员
//! 可见性，不可见 404 不泄露存在性）；服务签名 `project_id → product_id`
//! 同步换锚。评估与 Reopen 是确定性/受控转换，不新增审批闸（DEV-决策-003
//! §25/§26）；正式里程碑验收（SignAcceptance 红线闸）不在本模块。

use axum::{
    extract::{Path, State},
    Extension, Json,
};
use uuid::Uuid;

use crate::auth::AuthedPrincipal;
use crate::routes::AppState;
use crate::support::{require_product_member, ApiError, ApiResult};
use pm_application::work_package::{self, OutcomeCriterionInput, RealizesPin};
use pm_application::work_package_evaluation::{self, RecordEvidenceRequest};

/// WP 作用域（DEV-TASK-140）：解析归属 Product → Product 成员可见性。
/// 不存在 / 跨租户 / 不可见一律 404。
async fn wp_product_id(
    state: &AppState,
    work_package_id: Uuid,
    caller: &AuthedPrincipal,
) -> Result<Uuid, ApiError> {
    let product_id: Option<Uuid> =
        sqlx::query_scalar("SELECT product_id FROM delivery.work_package WHERE id = $1")
            .bind(work_package_id)
            .fetch_optional(&state.pool)
            .await
            .map_err(ApiError::from)?;
    match product_id {
        Some(pid) => {
            require_product_member(&state.pool, pid, caller).await?;
            Ok(pid)
        }
        None => Err(ApiError::NotFound("work package not found")),
    }
}

async fn get_work_package(
    State(state): State<AppState>,
    Extension(caller): Extension<AuthedPrincipal>,
    Path(work_package_id): Path<Uuid>,
) -> ApiResult<Json<serde_json::Value>> {
    let product_id = wp_product_id(&state, work_package_id, &caller).await?;
    let view =
        work_package::view_of(&state.pool, caller.tenant_id, product_id, work_package_id).await?;
    let criteria: Vec<serde_json::Value> = sqlx::query_as(
        "SELECT c.criterion_key, c.ordinal, c.required, c.criterion_ref, \
                c.verification_kind, c.criterion_definition_hash \
         FROM delivery.work_package_outcome_criterion c \
         JOIN delivery.work_package w \
           ON w.tenant_id = c.tenant_id AND w.id = c.work_package_id \
         WHERE c.work_package_revision_id = w.current_revision_id \
           AND w.tenant_id = $1 AND w.id = $2 \
         ORDER BY c.ordinal",
    )
    .bind(caller.tenant_id)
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
    let product_id = wp_product_id(&state, work_package_id, &caller).await?;
    let markdown = body["markdown"].as_str().unwrap_or_default().to_string();
    let change_reason = body["change_reason"].as_str().map(str::to_string);
    let expected: i64 =
        body["expected_aggregate_revision"]
            .as_i64()
            .ok_or(ApiError::NotFound(
                "expected_aggregate_revision is required",
            ))?;
    let criteria: Vec<OutcomeCriterionInput> = serde_json::from_value(body["criteria"].clone())
        .map_err(|e| {
            ApiError::BadRequest(Box::leak(format!("invalid criteria: {e}").into_boxed_str()))
        })?;
    let (revision_id, revision_no) = work_package::create_revision(
        &state.pool,
        caller.tenant_id,
        product_id,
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
    let product_id = wp_product_id(&state, work_package_id, &caller).await?;
    work_package::pin_realizes(
        &state.pool,
        caller.tenant_id,
        product_id,
        work_package_id,
        &body,
        caller.principal_id,
    )
    .await?;
    Ok(axum::http::StatusCode::OK)
}

/// `POST /v1/pm/work-packages/{work_package_id}/tasks/{task_id}`：钉主任务
/// （DEV-TASK-140：Task 跨域合法——`work_package_task` 全局每 Task 一 WP，
/// membership 不再要求 Task 与 WP 同 Project；删除跨 Project 拒绝分支）。
/// 仅保留存在性 404 语义：WP 缺失由服务层 404；Task 缺失在 apps 层预检
/// （服务层无存在性校验，缺失会以 FK 违约 500 泄露为内部错误）。
async fn assign_task(
    State(state): State<AppState>,
    Extension(caller): Extension<AuthedPrincipal>,
    Path((work_package_id, task_id)): Path<(Uuid, Uuid)>,
    Json(body): Json<serde_json::Value>,
) -> ApiResult<axum::http::StatusCode> {
    let product_id = wp_product_id(&state, work_package_id, &caller).await?;
    let task_exists: Option<i32> = sqlx::query_scalar(
        "SELECT 1 FROM delivery.task WHERE id = $1 AND tenant_id = $2",
    )
    .bind(task_id)
    .bind(caller.tenant_id)
    .fetch_optional(&state.pool)
    .await
    .map_err(ApiError::from)?;
    if task_exists.is_none() {
        return Err(ApiError::NotFound("task not found"));
    }
    work_package::assign_primary_task(
        &state.pool,
        caller.tenant_id,
        product_id,
        task_id,
        work_package_id,
        body["reason"].as_str(),
        caller.principal_id,
    )
    .await?;
    Ok(axum::http::StatusCode::OK)
}

/// `DELETE /v1/pm/work-packages/{work_package_id}/tasks/{task_id}`：解除主任务
/// 钉选（DEV-TASK-140 REST 面新增）。apps 层直删 + `governance.audit_log`
/// 行（无既有服务；行形状对齐 `pm_write::append_audit_product_with_after`——
/// `project_id=NULL` + 显式 tenant_id）。删除行数 0 → 404。
async fn unassign_task(
    State(state): State<AppState>,
    Extension(caller): Extension<AuthedPrincipal>,
    Path((work_package_id, task_id)): Path<(Uuid, Uuid)>,
) -> ApiResult<axum::http::StatusCode> {
    let product_id = wp_product_id(&state, work_package_id, &caller).await?;
    let actor = caller.audit_actor();
    let mut tx = state.pool.begin().await?;
    let deleted = sqlx::query(
        "DELETE FROM delivery.work_package_task \
          WHERE tenant_id = $1 AND work_package_id = $2 AND task_id = $3",
    )
    .bind(caller.tenant_id)
    .bind(work_package_id)
    .bind(task_id)
    .execute(&mut *tx)
    .await?;
    if deleted.rows_affected() == 0 {
        return Err(ApiError::NotFound("work package task not found"));
    }
    sqlx::query(
        "INSERT INTO governance.audit_log \
         (id, project_id, actor_id, actor_identity_id, actor_client, actor_auth_mode, \
          claimed_device_id, action, target_type, target_id, after_data, tenant_id) \
         VALUES ($1, NULL, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11)",
    )
    .bind(Uuid::new_v4())
    .bind(actor.principal_id)
    .bind(actor.identity_id)
    .bind(&actor.client)
    .bind(&actor.auth_mode)
    .bind(actor.claimed_device_id)
    .bind("work_package.task_unassigned")
    .bind("work_package")
    .bind(work_package_id)
    .bind(serde_json::json!({
        "product_id": product_id,
        "task_id": task_id,
    }))
    .bind(caller.tenant_id)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(axum::http::StatusCode::NO_CONTENT)
}

async fn record_evidence(
    State(state): State<AppState>,
    Extension(caller): Extension<AuthedPrincipal>,
    Path(work_package_id): Path<Uuid>,
    Json(mut body): Json<serde_json::Value>,
) -> ApiResult<Json<serde_json::Value>> {
    let product_id = wp_product_id(&state, work_package_id, &caller).await?;
    body["work_package_id"] = serde_json::json!(work_package_id);
    let req: RecordEvidenceRequest = serde_json::from_value(body).map_err(|e| {
        ApiError::BadRequest(Box::leak(format!("invalid evidence: {e}").into_boxed_str()))
    })?;
    let evidence_id = work_package_evaluation::record_evidence(
        &state.pool,
        caller.tenant_id,
        product_id,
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
    let product_id = wp_product_id(&state, work_package_id, &caller).await?;
    let expected: i64 =
        body["expected_aggregate_revision"]
            .as_i64()
            .ok_or(ApiError::NotFound(
                "expected_aggregate_revision is required",
            ))?;
    let operation_id = body["operation_id"]
        .as_str()
        .unwrap_or("evaluation")
        .to_string();
    let view = work_package_evaluation::run_evaluation(
        &state.pool,
        caller.tenant_id,
        product_id,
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
    let product_id = wp_product_id(&state, work_package_id, &caller).await?;
    let expected: i64 =
        body["expected_aggregate_revision"]
            .as_i64()
            .ok_or(ApiError::NotFound(
                "expected_aggregate_revision is required",
            ))?;
    let reason = body["reason"].as_str().unwrap_or_default();
    work_package_evaluation::reopen(
        &state.pool,
        caller.tenant_id,
        product_id,
        work_package_id,
        reason,
        expected,
        caller.principal_id,
    )
    .await?;
    Ok(axum::http::StatusCode::OK)
}

pub(crate) fn router() -> axum::Router<AppState> {
    use axum::routing::{get, post};
    axum::Router::new()
        // DEV-TASK-140：WP 创建迁移到 Product 面
        // （POST /v1/pm/products/{product_id}/work-packages，见 products.rs）；
        // 旧 Project-scoped 创建路径随 `delivery.work_package.project_id`
        // 列删除一并退役。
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
            post(assign_task).delete(unassign_task),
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
