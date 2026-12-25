//! `/v1/pm/*` 业务写端点（Slice A）：审批决策、需求修订起草/定稿、任务创建/编辑。
//! 校验顺序与错误体对齐 `frontend/src/api/mock/fixtures.ts`（404 → 409 →
//! 400 decision → 400 reason；`{message}` 裸体）；决策复用
//! `supervision::decide_approval`（approve 执行提案命令、reject veto）。

use axum::{
    extract::{Extension, Path, State},
    http::StatusCode,
    response::{IntoResponse, Response},
    Json,
};
use serde::Deserialize;
use serde_json::json;
use uuid::Uuid;

use crate::auth::AuthedPrincipal;
use crate::routes::AppState;
use crate::support::repos::guard_query_repo;
use crate::support::{
    require_human_decision_context, require_project_visible, ApiError, ApiResult,
};
use pm_application::pm_write::{self, CreateTaskRequest, MarkTasksReadyRequest, UpdateTaskRequest};
use pm_application::repo::GuardQueryRepo;
use pm_application::supervision::{DecideRequest, Decision, SupervisionError};

/// update_task_handler 双域返回统一为 JSON Value（TaskRow / ProductTaskRow）。
fn serialize_row<T: serde::Serialize>(value: T) -> ApiResult<serde_json::Value> {
    serde_json::to_value(value)
        .map_err(|e| ApiError::Text(StatusCode::INTERNAL_SERVER_ERROR, format!("serialize: {e}")))
}

fn conflict(message: &'static str) -> Response {
    (StatusCode::CONFLICT, Json(json!({ "message": message }))).into_response()
}

// ------------------------------------------------------- tenant pre-checks
//
// 写路径的租户边界在**对外入口**校验：目标行不属于调用者租户时一律 404
// （不泄露存在性）。内部应用层函数继续只看 `project_id`（组合外键已保证同租户）。

async fn project_in_tenant(
    pool: &sqlx::PgPool,
    project_id: Uuid,
    tenant_id: Uuid,
) -> ApiResult<()> {
    if guard_query_repo(pool)
        .project_exists(tenant_id, project_id)
        .await?
    {
        Ok(())
    } else {
        Err(ApiError::NotFound("unknown project"))
    }
}

// ------------------------------------------------------------------ decide

#[derive(Debug, Deserialize)]
pub struct DecideBody {
    #[serde(default)]
    pub decision: Option<String>,
    #[serde(default)]
    pub reason: Option<String>,
}

pub(crate) async fn decide_handler(
    State(state): State<AppState>,
    Extension(principal): Extension<AuthedPrincipal>,
    Path(approval_id): Path<Uuid>,
    Json(body): Json<DecideBody>,
) -> Response {
    // mock 校验顺序：存在性 → pending → decision → reason。
    let (project_id, status): (Uuid, String) = match guard_query_repo(&state.pool)
        .approval_head(principal.tenant_id, approval_id)
        .await
    {
        Ok(Some(row)) => row,
        Ok(None) => {
            return (
                StatusCode::NOT_FOUND,
                Json(json!({ "message": "not found" })),
            )
                .into_response();
        }
        Err(err) => return ApiError::Internal(err).into_response(),
    };
    // DEV-TASK-038-SECURITY-04 / F-1：审批裁决是正式人工决策入口，此前无任何
    // 人工门（仅租户锚定）。与 pm_reviews::decision_handler、监督 decide_handler
    // （SEC-P0-2）同序：存在性 404 → 项目可见性 404 → 统一人工决策通道门 403，
    // 全部先于任何写入/状态迁移/审计落账。
    if let Err(err) = require_project_visible(&state.pool, project_id, &principal).await {
        return err.into_response();
    }
    if let Err(err) = require_human_decision_context(&state.pool, &principal).await {
        return err.into_response();
    }
    if status != "pending" {
        return conflict("already decided");
    }
    let decision = match body.decision.as_deref() {
        Some("approved") => Decision::Approve,
        Some("rejected") => Decision::Reject,
        _ => {
            return (
                StatusCode::BAD_REQUEST,
                Json(json!({ "message": "invalid decision" })),
            )
                .into_response();
        }
    };
    let reason = match body.reason.as_deref().map(str::trim) {
        Some(reason) if !reason.is_empty() => reason.to_string(),
        _ => {
            return (
                StatusCode::BAD_REQUEST,
                Json(json!({ "message": "reason is required" })),
            )
                .into_response();
        }
    };

    // T-021a：操作者 = 真实调用者的 principal（不再按项目 owner 猜测）。
    let actor = principal.audit_actor();
    match pm_application::decide_approval(
        &state.pool,
        &state.executor,
        DecideRequest {
            approval_id,
            actor_id: actor.principal_id,
            decision,
            reason,
            actor: Some(actor.clone()),
        },
    )
    .await
    {
        Ok(_) => {
            if let Err(err) =
                pm_write::record_decision_audit(&state.pool, project_id, &actor, approval_id).await
            {
                return ApiError::from(err).into_response();
            }
            match guard_query_repo(&state.pool)
                .approval_decision_row(approval_id)
                .await
            {
                Ok(Some((status, decided_at))) => (
                    StatusCode::OK,
                    Json(json!({
                        "id": approval_id,
                        "status": status,
                        "decided_at": decided_at,
                    })),
                )
                    .into_response(),
                Ok(None) => ApiError::Internal(sqlx::Error::RowNotFound).into_response(),
                Err(err) => ApiError::Internal(err).into_response(),
            }
        }
        // decide_approval 内部的原子 UPDATE 兜并发（预检与执行之间被决策）。
        Err(SupervisionError::Command(pm_application::CommandError::AlreadyDecided { .. })) => {
            conflict("already decided")
        }
        Err(SupervisionError::NotFound(_)) => (
            StatusCode::NOT_FOUND,
            Json(json!({ "message": "not found" })),
        )
            .into_response(),
        // approve 执行提案命令失败（如目标 revision 已漂移）。
        Err(SupervisionError::Command(err)) => {
            tracing::error!(error = %err, "approval command execution failed");
            conflict("command execution failed")
        }
        Err(err) => {
            tracing::error!(error = %err, "decide failed");
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({ "message": "internal error" })),
            )
                .into_response()
        }
    }
}

// ---------------------------------------------------- tasks create / update

pub(crate) async fn create_task_handler(
    State(state): State<AppState>,
    Extension(principal): Extension<AuthedPrincipal>,
    Json(body): Json<CreateTaskRequest>,
) -> ApiResult<Response> {
    // PA-06-02（2026-11-21 裁决）：Agent 授权走自己的通道（discovery 分解链/MCP）
    // 建 Task；REST 是人类面——统一人工决策通道门（F-1：机器通道 Default Deny +
    // 查库 Human 主体校验；原闸在服务层 pm_write::create_task，C1 放开后闸位
    // 上移到通道面）。
    require_human_decision_context(&state.pool, &principal).await?;
    if let Some(project_id) = body.project_id {
        // DEV-TASK-038-SECURITY-04-R1 / R-04-02：仅租户存在性（project_in_tenant）
        // 不够——须过统一 owning Team 可见性原语 `require_project_visible`
        // （跨 Team / 跨租户 / 已删除一律 404，不泄露存在性）。无 project_id 的
        // 请求不受影响（语义归服务层既有契约）。
        require_project_visible(&state.pool, project_id, &principal).await?;
    }
    let actor = principal.audit_actor();
    let task = pm_write::create_task(&state.pool, body, &actor).await?;
    Ok((StatusCode::CREATED, Json(task)).into_response())
}

pub(crate) async fn update_task_handler(
    State(state): State<AppState>,
    Extension(principal): Extension<AuthedPrincipal>,
    Path(task_id): Path<Uuid>,
    // DEV-TASK-140：同一 PATCH 入口承载两种 owner 域——body 先收 Value，
    // 按 `require_task_visible` 解析出的归属分流反序列化（Project 请求带
    // `status` 字段而 Product 请求不接受 status；serde 默认忽略未知字段，
    // 两个请求结构均无 deny_unknown_fields）。
    Json(body): Json<serde_json::Value>,
) -> ApiResult<Response> {
    // F2（TEAM-COLLAB-GREENFIELD-002 / DEV-TASK-030）：授权范围不再是 Tenant 级
    // ——任务 → 归属（服务端标识解析）→ owner 可见性。交互人类须为 owning
    // Team 的有效人类成员（Project-owned）或 Product 成员（Product-owned）；
    // API Key/Service/Agent 通道保持 ExplicitGrant（仅显式成员行），不继承
    // 人类 Team-wide 协作面。不可见（跨 Team / 跨租户 / 不存在）一律 404，
    // 不泄露存在性。
    //
    // 归属解析取服务端事实（`delivery.task.owner_*`，0076）：请求体无
    // Project/Product 字段，无法伪造归属。V1 无 Project→Team 转移 API
    // （0063 迁移注释明文），pre-check 与写事务之间 owning 归属不可变——
    // 服务层事务内以 `FOR UPDATE` 行锁兜底并发。
    let owner_product = crate::pm_tasks::require_task_visible(&state, task_id, &principal).await?;
    let actor = principal.audit_actor();
    if let Some(product_id) = owner_product {
        // Product-owned：全字段管理编辑（无 status——生命周期迁移只存在于
        // Project 执行面；`title` 必填的契约差异由请求结构本身表达）。
        let req: pm_write::UpdateProductTaskRequest =
            serde_json::from_value(body).map_err(|e| {
                ApiError::BadRequest(Box::leak(
                    format!("invalid product task patch: {e}").into_boxed_str(),
                ))
            })?;
        let task = pm_write::update_product_task(
            &state.pool,
            principal.tenant_id,
            product_id,
            task_id,
            req,
            &actor,
        )
        .await?;
        return Ok((StatusCode::OK, Json(serialize_row(task)?)).into_response());
    }
    let req: UpdateTaskRequest = serde_json::from_value(body).map_err(|e| {
        ApiError::BadRequest(Box::leak(
            format!("invalid task patch: {e}").into_boxed_str(),
        ))
    })?;
    let task = pm_write::update_task(&state.pool, task_id, req, &actor).await?;
    Ok((StatusCode::OK, Json(serialize_row(task)?)).into_response())
}

/// `POST /v1/pm/projects/{project_id}/tasks/mark-ready`（DK-0 §7.4 / D-DK-8 / E5）：
/// 整批 `draft → ready` 的**人类确认**入口。
///
/// 走既有命令通道（`AppState::executor` 的 `UpdateTaskStatus` → 受守卫迁移 +
/// 同事务 `TaskReady`），因此每条任务恰好一个 `TaskReady` 事件；AI 主体调 →
/// 403（服务层 `require_human`，E2）。业务裁决零实现：本 handler 只做租户/成员
/// 前置与参数转交（V-6）。
pub(crate) async fn mark_tasks_ready_handler(
    State(state): State<AppState>,
    Extension(principal): Extension<AuthedPrincipal>,
    Path(project_id): Path<Uuid>,
    Json(body): Json<MarkTasksReadyRequest>,
) -> ApiResult<Json<serde_json::Value>> {
    project_in_tenant(&state.pool, project_id, principal.tenant_id).await?;
    require_project_visible(&state.pool, project_id, &principal).await?;
    // F-1：整批 draft→ready 是「人类确认」入口（E5「AI 永不置 ready」）；服务层
    // require_human 只拦非人类 principal，机器通道（api_key/service/unknown）
    // 携带人类 principal 时由本门 403——在批次状态迁移之前拒绝。
    require_human_decision_context(&state.pool, &principal).await?;
    let outcome = pm_write::mark_task_batch_ready(
        &state.pool,
        &state.executor,
        principal.tenant_id,
        project_id,
        &body.task_ids,
        &principal.audit_actor(),
    )
    .await?;
    Ok(Json(json!({ "result": outcome })))
}
