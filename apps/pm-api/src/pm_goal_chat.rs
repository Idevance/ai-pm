//! HCI-01 Goal-chat 1.0 Alpha S1 REST 面（DEV-TASK-115 交接包）。
//!
//! 路由/DTO 以 S0 API/DTO 契约候选 V0.1 为参考（技术参考，非实现蓝图）：
//! 全部端点经鉴权层 `AuthedPrincipal` 取得 principal/tenant/auth_mode；
//! 每个端点在服务层按当前 principal + exact OwnerScope 重新授权，
//! 不可访问统一 404 不泄露存在性。S1 范围 = 创建/列表/详情/Subject/消息；
//! Goal/Output/discovery/handoff/complete/cancel 属后续切片。

use std::collections::HashMap;

use axum::{
    extract::{Path, Query, State},
    http::StatusCode,
    Extension, Json,
};
use serde_json::json;
use uuid::Uuid;

use crate::auth::AuthedPrincipal;
use crate::routes::AppState;
use crate::support::{require_human_decision_context, ApiError, ApiResult};
use pm_application::goal_chat::{self, ActingPrincipal, CreateGoalChatRequest, OwnerScope};

/// PATCH /title 请求体：用户显式改名（trim 非空、≤200 字符，服务层校验）。
#[derive(Debug, serde::Deserialize)]
pub struct UpdateGoalChatTitleRequest {
    pub title: String,
}

/// 服务层调用方上下文（principal/tenant/auth_mode 全部来自服务端鉴权结果）。
fn acting(caller: &AuthedPrincipal) -> ActingPrincipal<'_> {
    ActingPrincipal {
        tenant_id: caller.tenant_id,
        principal_id: caller.principal_id,
        auth_mode: &caller.auth_mode,
    }
}

async fn create_goal_chat(
    State(state): State<AppState>,
    Extension(caller): Extension<AuthedPrincipal>,
    Json(body): Json<CreateGoalChatRequest>,
) -> ApiResult<(StatusCode, Json<serde_json::Value>)> {
    let view =
        goal_chat::discussion::create_goal_chat_v04(&state.pool, &acting(&caller), body).await?;
    Ok((StatusCode::CREATED, Json(json!({ "goal_chat": view }))))
}

/// `GET /v1/pm/goal-chats?owner_scope_kind=&owner_scope_id=`——单个精确
/// OwnerScope 内的列表；scope 缺失/非法 → 400，scope 不可访问 → 404。
async fn list_goal_chats(
    State(state): State<AppState>,
    Extension(caller): Extension<AuthedPrincipal>,
    Query(params): Query<HashMap<String, String>>,
) -> ApiResult<Json<serde_json::Value>> {
    let scope = parse_owner_scope(&params)?;
    let items =
        goal_chat::discussion::list_goal_chats_v04(&state.pool, &acting(&caller), scope).await?;
    Ok(Json(json!({ "items": items })))
}

async fn get_goal_chat(
    State(state): State<AppState>,
    Extension(caller): Extension<AuthedPrincipal>,
    Path(goal_chat_id): Path<Uuid>,
) -> ApiResult<Json<serde_json::Value>> {
    let view =
        goal_chat::discussion::load_goal_chat_v04(&state.pool, &acting(&caller), goal_chat_id)
            .await?;
    Ok(Json(json!({ "goal_chat": view })))
}

async fn list_subjects(
    State(state): State<AppState>,
    Extension(caller): Extension<AuthedPrincipal>,
    Path(goal_chat_id): Path<Uuid>,
) -> ApiResult<Json<serde_json::Value>> {
    let subjects =
        goal_chat::discussion::list_subjects_v04(&state.pool, &acting(&caller), goal_chat_id)
            .await?;
    Ok(Json(json!({ "subjects": subjects })))
}

/// `PATCH /v1/pm/goal-chats/{goal_chat_id}/title`——用户显式改名。
/// 非活跃 GoalChat → 409；空/超长标题 → 400（invalid_goal_chat_title）。
async fn update_goal_chat_title(
    State(state): State<AppState>,
    Extension(caller): Extension<AuthedPrincipal>,
    Path(goal_chat_id): Path<Uuid>,
    Json(body): Json<UpdateGoalChatTitleRequest>,
) -> ApiResult<Json<serde_json::Value>> {
    let view = goal_chat::discussion::update_goal_chat_title(
        &state.pool,
        &acting(&caller),
        goal_chat_id,
        &body.title,
    )
    .await?;
    Ok(Json(json!({ "goal_chat": view })))
}

async fn set_current_direction(
    State(state): State<AppState>,
    Extension(caller): Extension<AuthedPrincipal>,
    Path((goal_chat_id, subject_id)): Path<(Uuid, Uuid)>,
    Json(body): Json<goal_chat::discussion::SetSubjectPointerRequest>,
) -> ApiResult<Json<serde_json::Value>> {
    let pointers = goal_chat::discussion::set_subject_pointer(
        &state.pool,
        &acting(&caller),
        goal_chat_id,
        subject_id,
        body.child_subject_id,
        false,
    )
    .await?;
    Ok(Json(json!(pointers)))
}

async fn set_final_conclusion(
    State(state): State<AppState>,
    Extension(caller): Extension<AuthedPrincipal>,
    Path((goal_chat_id, subject_id)): Path<(Uuid, Uuid)>,
    Json(body): Json<goal_chat::discussion::SetSubjectPointerRequest>,
) -> ApiResult<Json<serde_json::Value>> {
    let pointers = goal_chat::discussion::set_subject_pointer(
        &state.pool,
        &acting(&caller),
        goal_chat_id,
        subject_id,
        body.child_subject_id,
        true,
    )
    .await?;
    Ok(Json(json!(pointers)))
}

async fn set_subject_name(
    State(state): State<AppState>,
    Extension(caller): Extension<AuthedPrincipal>,
    Path((goal_chat_id, subject_id)): Path<(Uuid, Uuid)>,
    Json(body): Json<goal_chat::discussion::SetSubjectNameRequest>,
) -> ApiResult<Json<serde_json::Value>> {
    let subject = goal_chat::discussion::set_subject_name(
        &state.pool,
        &acting(&caller),
        goal_chat_id,
        subject_id,
        body,
    )
    .await?;
    Ok(Json(json!(subject)))
}

async fn abolish_preview(
    State(state): State<AppState>,
    Extension(caller): Extension<AuthedPrincipal>,
    Path((goal_chat_id, subject_id)): Path<(Uuid, Uuid)>,
) -> ApiResult<Json<serde_json::Value>> {
    let preview = goal_chat::discussion::abolish_preview(
        &state.pool,
        &acting(&caller),
        goal_chat_id,
        subject_id,
    )
    .await?;
    Ok(Json(json!(preview)))
}

async fn abolish_subject(
    State(state): State<AppState>,
    Extension(caller): Extension<AuthedPrincipal>,
    Path((goal_chat_id, subject_id)): Path<(Uuid, Uuid)>,
    Json(body): Json<goal_chat::discussion::AbolishSubjectRequest>,
) -> ApiResult<Json<serde_json::Value>> {
    let result = goal_chat::discussion::abolish_subject(
        &state.pool,
        &acting(&caller),
        goal_chat_id,
        subject_id,
        body,
    )
    .await?;
    Ok(Json(json!(result)))
}

async fn get_discussion(
    State(state): State<AppState>,
    Extension(caller): Extension<AuthedPrincipal>,
    Path((goal_chat_id, discussion_id)): Path<(Uuid, Uuid)>,
) -> ApiResult<Json<serde_json::Value>> {
    let view = goal_chat::discussion::get_discussion(
        &state.pool,
        &acting(&caller),
        goal_chat_id,
        discussion_id,
    )
    .await?;
    Ok(Json(json!({ "discussion": view })))
}

async fn create_subject(
    State(state): State<AppState>,
    Extension(caller): Extension<AuthedPrincipal>,
    Path(goal_chat_id): Path<Uuid>,
    Json(body): Json<goal_chat::discussion::CreateSubjectRequest>,
) -> ApiResult<(StatusCode, Json<serde_json::Value>)> {
    let (subject, replay) =
        goal_chat::discussion::create_subject(&state.pool, &acting(&caller), goal_chat_id, body)
            .await?;
    let subject_discussion_id = subject.subject_discussion_id;
    Ok((
        StatusCode::CREATED,
        Json(json!({
            "subject": subject,
            "subject_discussion_id": subject_discussion_id,
            "replay": replay
        })),
    ))
}

async fn create_context_reference(
    State(state): State<AppState>,
    Extension(caller): Extension<AuthedPrincipal>,
    Path((goal_chat_id, discussion_id)): Path<(Uuid, Uuid)>,
    Json(body): Json<goal_chat::discussion::CreateContextReferenceRequest>,
) -> ApiResult<(StatusCode, Json<serde_json::Value>)> {
    let reference = goal_chat::discussion::create_context_reference(
        &state.pool,
        &acting(&caller),
        goal_chat_id,
        discussion_id,
        body,
    )
    .await?;
    let status = if reference.existing {
        StatusCode::OK
    } else {
        StatusCode::CREATED
    };
    Ok((status, Json(json!({ "reference": reference }))))
}

async fn list_context_references(
    State(state): State<AppState>,
    Extension(caller): Extension<AuthedPrincipal>,
    Path((goal_chat_id, discussion_id)): Path<(Uuid, Uuid)>,
) -> ApiResult<Json<serde_json::Value>> {
    let page = goal_chat::discussion::list_timeline(
        &state.pool,
        &acting(&caller),
        goal_chat_id,
        discussion_id,
        Some(100),
        None,
        Some("context_reference"),
    )
    .await?;
    let references: Vec<serde_json::Value> = page
        .entries
        .into_iter()
        .filter_map(|entry| entry.get("reference").cloned())
        .map(|mut reference| {
            let source_message = reference["source_message"].clone();
            let content = source_message["content"].as_str().unwrap_or_default();
            let excerpt: String = content.chars().take(240).collect();
            reference["source_message_id"] = source_message["id"].clone();
            reference["source_message"] = json!({
                "id": source_message["id"],
                "sequence": source_message["sequence"],
                "speaker": source_message["speaker"],
                "content_excerpt": excerpt,
                "created_at": source_message["created_at"]
            });
            reference
        })
        .collect();
    Ok(Json(json!({ "references": references })))
}

async fn list_discussion_timeline(
    State(state): State<AppState>,
    Extension(caller): Extension<AuthedPrincipal>,
    Path((goal_chat_id, discussion_id)): Path<(Uuid, Uuid)>,
    Query(params): Query<HashMap<String, String>>,
) -> ApiResult<Json<serde_json::Value>> {
    let limit = parse_i64_param(&params, "limit")?;
    let cursor = params.get("cursor").map(String::as_str);
    let kind = params.get("kind").map(String::as_str);
    let page = goal_chat::discussion::list_timeline(
        &state.pool,
        &acting(&caller),
        goal_chat_id,
        discussion_id,
        limit,
        cursor,
        kind,
    )
    .await?;
    Ok(Json(json!({
        "entries": page.entries,
        "next_cursor": page.next_cursor,
        "has_more": page.has_more
    })))
}

async fn append_discussion_message(
    State(state): State<AppState>,
    Extension(caller): Extension<AuthedPrincipal>,
    Path((goal_chat_id, discussion_id)): Path<(Uuid, Uuid)>,
    Json(body): Json<goal_chat::discussion::AppendDiscussionMessageRequest>,
) -> ApiResult<(StatusCode, Json<serde_json::Value>)> {
    let outcome = goal_chat::discussion::append_discussion_message(
        &state.pool,
        &acting(&caller),
        goal_chat_id,
        discussion_id,
        body,
    )
    .await?;
    // 方案 A：Goal 讨论首条用户消息事务提交后同步生成可读标题。生成失败
    // 静默（WARN + 标题留 NULL，前端以创建时间兜底），不影响本响应结果。
    let first_user_message = outcome.first_user_message;
    let first_message_content = outcome.message.content.clone();
    if !outcome.replay && first_user_message {
        state
            .goal_chat_title_generator
            .generate_and_store(caller.tenant_id, goal_chat_id, &first_message_content)
            .await;
    }
    let status = if outcome.replay {
        StatusCode::OK
    } else {
        StatusCode::CREATED
    };
    Ok((
        status,
        Json(json!({
            "message": outcome.message,
            "execution": outcome.execution,
            "replay": outcome.replay
        })),
    ))
}

async fn list_discussions(
    State(state): State<AppState>,
    Extension(caller): Extension<AuthedPrincipal>,
    Path(goal_chat_id): Path<Uuid>,
) -> ApiResult<Json<serde_json::Value>> {
    let view = goal_chat::discussion::list_discussions(&state.pool, &acting(&caller), goal_chat_id)
        .await?;
    Ok(Json(json!({
        "goal_discussion": view.goal_discussion,
        "subject_discussions": view.subject_discussions
    })))
}

fn parse_owner_scope(params: &HashMap<String, String>) -> Result<OwnerScope, ApiError> {
    let kind = params
        .get("owner_scope_kind")
        .ok_or(invalid_request("owner_scope_kind_required"))?;
    let id = params
        .get("owner_scope_id")
        .ok_or(invalid_request("owner_scope_id_required"))?;
    let id = Uuid::parse_str(id).map_err(|_| invalid_request("invalid_goal_chat_request"))?;
    match kind.as_str() {
        "project" => Ok(OwnerScope::Project(id)),
        "product" => Ok(OwnerScope::Product(id)),
        _ => Err(invalid_request("invalid_goal_chat_request")),
    }
}

fn parse_i64_param(params: &HashMap<String, String>, key: &str) -> Result<Option<i64>, ApiError> {
    params
        .get(key)
        .map(|v| {
            v.parse::<i64>()
                .map_err(|_| invalid_request("invalid_goal_chat_request"))
        })
        .transpose()
}

fn invalid_request(msg: &'static str) -> ApiError {
    ApiError::BadRequest(msg)
}

// ───────────────────────────────────── Goal（HCI-03/04）

async fn list_goals(
    State(state): State<AppState>,
    Extension(caller): Extension<AuthedPrincipal>,
    Path(goal_chat_id): Path<Uuid>,
) -> ApiResult<Json<serde_json::Value>> {
    let items =
        goal_chat::workspace::list_goals(&state.pool, &acting(&caller), goal_chat_id).await?;
    Ok(Json(json!({ "items": items })))
}

async fn create_goal(
    State(state): State<AppState>,
    Extension(caller): Extension<AuthedPrincipal>,
    Path(goal_chat_id): Path<Uuid>,
    Json(body): Json<goal_chat::workspace::UpsertGoalRequest>,
) -> ApiResult<(StatusCode, Json<serde_json::Value>)> {
    let view = goal_chat::workspace::create_goal(&state.pool, &acting(&caller), goal_chat_id, body)
        .await?;
    Ok((StatusCode::CREATED, Json(json!({ "goal": view }))))
}

async fn update_goal(
    State(state): State<AppState>,
    Extension(caller): Extension<AuthedPrincipal>,
    Path((goal_chat_id, goal_id)): Path<(Uuid, Uuid)>,
    Json(body): Json<goal_chat::workspace::UpsertGoalRequest>,
) -> ApiResult<Json<serde_json::Value>> {
    let view = goal_chat::workspace::update_goal(
        &state.pool,
        &acting(&caller),
        goal_chat_id,
        goal_id,
        body,
    )
    .await?;
    Ok(Json(json!({ "goal": view })))
}

async fn confirm_goal(
    State(state): State<AppState>,
    Extension(caller): Extension<AuthedPrincipal>,
    Path((goal_chat_id, goal_id)): Path<(Uuid, Uuid)>,
) -> ApiResult<Json<serde_json::Value>> {
    let view =
        goal_chat::workspace::confirm_goal(&state.pool, &acting(&caller), goal_chat_id, goal_id)
            .await?;
    Ok(Json(json!({ "goal": view })))
}

// ───────────────────────────────────── Output（HCI-09..13）

async fn create_output(
    State(state): State<AppState>,
    Extension(caller): Extension<AuthedPrincipal>,
    Path(goal_chat_id): Path<Uuid>,
    Json(body): Json<goal_chat::workspace::CreateOutputRequest>,
) -> ApiResult<(StatusCode, Json<serde_json::Value>)> {
    let view =
        goal_chat::workspace::create_output(&state.pool, &acting(&caller), goal_chat_id, body)
            .await?;
    Ok((StatusCode::CREATED, Json(json!({ "output": view }))))
}

async fn get_output(
    State(state): State<AppState>,
    Extension(caller): Extension<AuthedPrincipal>,
    Path((goal_chat_id, output_id)): Path<(Uuid, Uuid)>,
) -> ApiResult<Json<serde_json::Value>> {
    let view =
        goal_chat::workspace::get_output(&state.pool, &acting(&caller), goal_chat_id, output_id)
            .await?;
    Ok(Json(json!({ "output": view })))
}

async fn update_output(
    State(state): State<AppState>,
    Extension(caller): Extension<AuthedPrincipal>,
    Path((goal_chat_id, output_id)): Path<(Uuid, Uuid)>,
    Json(body): Json<goal_chat::workspace::UpdateOutputRequest>,
) -> ApiResult<Json<serde_json::Value>> {
    let view = goal_chat::workspace::update_output(
        &state.pool,
        &acting(&caller),
        goal_chat_id,
        output_id,
        body,
    )
    .await?;
    Ok(Json(json!({ "output": view })))
}

async fn retain_output(
    State(state): State<AppState>,
    Extension(caller): Extension<AuthedPrincipal>,
    Path((goal_chat_id, output_id)): Path<(Uuid, Uuid)>,
) -> ApiResult<Json<serde_json::Value>> {
    let view =
        goal_chat::workspace::retain_output(&state.pool, &acting(&caller), goal_chat_id, output_id)
            .await?;
    Ok(Json(json!({ "output": view })))
}

// ───────────────────────────────────── Subject Workspace（HCI-11/24）

async fn get_workspace(
    State(state): State<AppState>,
    Extension(caller): Extension<AuthedPrincipal>,
    Path((goal_chat_id, subject_id)): Path<(Uuid, Uuid)>,
) -> ApiResult<Json<serde_json::Value>> {
    let view = goal_chat::workspace::get_workspace(
        &state.pool,
        &acting(&caller),
        goal_chat_id,
        subject_id,
    )
    .await?;
    Ok(Json(
        json!({ "outputs": view.outputs, "cognition": view.cognition, "goals": view.goals }),
    ))
}

// ───────────────────────────────────── Domain Context（DEV-TASK-119）

/// 解析器注册表：每请求构建（alpha 默认集；Arc 内共享，开销可忽略）。
fn domain_object_registry() -> goal_chat::domain_object::ResolverRegistry {
    goal_chat::domain_object::ResolverRegistry::alpha_default()
}

/// `GET …/subjects/{sid}/domain-objects`——正式领域对象列表（active 激活引用
/// 实时解析；显式空态 + integrity；无法读取的对象如实 unavailable）。
async fn list_domain_objects(
    State(state): State<AppState>,
    Extension(caller): Extension<AuthedPrincipal>,
    Path((goal_chat_id, subject_id)): Path<(Uuid, Uuid)>,
) -> ApiResult<Json<serde_json::Value>> {
    let registry = domain_object_registry();
    let view = goal_chat::domain_object::list_domain_objects(
        &state.pool,
        &acting(&caller),
        goal_chat_id,
        subject_id,
        &registry,
    )
    .await?;
    Ok(Json(
        json!({ "objects": view.objects, "integrity": view.integrity }),
    ))
}

/// `GET …/subjects/{sid}/domain-objects/{authority}/{object_type}/{object_id}`——
/// 对象详情（与列表同一解析路径，身份一致）。
async fn get_domain_object(
    State(state): State<AppState>,
    Extension(caller): Extension<AuthedPrincipal>,
    Path((goal_chat_id, subject_id, authority, object_type, object_id)): Path<(
        Uuid,
        Uuid,
        String,
        String,
        String,
    )>,
) -> ApiResult<Json<serde_json::Value>> {
    let registry = domain_object_registry();
    let view = goal_chat::domain_object::get_domain_object(
        &state.pool,
        &acting(&caller),
        goal_chat_id,
        subject_id,
        goal_chat::domain_object::DomainObjectRef {
            authority,
            object_type,
            object_id,
        },
        &registry,
    )
    .await?;
    Ok(Json(json!({ "object": view })))
}

/// `POST …/subjects/{sid}/domain-objects/activate`——绑定引用（幂等）。
async fn activate_domain_object(
    State(state): State<AppState>,
    Extension(caller): Extension<AuthedPrincipal>,
    Path((goal_chat_id, subject_id)): Path<(Uuid, Uuid)>,
    Json(body): Json<goal_chat::activation::ActivateDomainObjectRequest>,
) -> ApiResult<Json<serde_json::Value>> {
    let view = goal_chat::activation::activate_domain_object(
        &state.pool,
        &acting(&caller),
        goal_chat_id,
        subject_id,
        body,
    )
    .await?;
    Ok(Json(json!({ "activation": view })))
}

/// `POST …/subjects/{sid}/domain-objects/deactivate`——解绑（幂等；显式
/// inactive 行保留历史）。
async fn deactivate_domain_object(
    State(state): State<AppState>,
    Extension(caller): Extension<AuthedPrincipal>,
    Path((goal_chat_id, subject_id)): Path<(Uuid, Uuid)>,
    Json(body): Json<goal_chat::activation::ActivateDomainObjectRequest>,
) -> ApiResult<Json<serde_json::Value>> {
    let view = goal_chat::activation::deactivate_domain_object(
        &state.pool,
        &acting(&caller),
        goal_chat_id,
        subject_id,
        body,
    )
    .await?;
    Ok(Json(json!({ "activation": view })))
}

/// `GET …/subjects/{sid}/activations`——激活快照。
async fn list_activations(
    State(state): State<AppState>,
    Extension(caller): Extension<AuthedPrincipal>,
    Path((goal_chat_id, subject_id)): Path<(Uuid, Uuid)>,
) -> ApiResult<Json<serde_json::Value>> {
    let view = goal_chat::activation::list_activations(
        &state.pool,
        &acting(&caller),
        goal_chat_id,
        subject_id,
    )
    .await?;
    Ok(Json(json!({ "activation_snapshot": view })))
}

/// `GET …/subjects/{sid}/cognition?include=full`——当前 Subject 工作认知读取
///（默认摘要；`include=full` 返回完整内容）。
async fn get_subject_cognition(
    State(state): State<AppState>,
    Extension(caller): Extension<AuthedPrincipal>,
    Path((goal_chat_id, subject_id)): Path<(Uuid, Uuid)>,
    Query(params): Query<HashMap<String, String>>,
) -> ApiResult<Json<serde_json::Value>> {
    let include_full = params.get("include").map(String::as_str) == Some("full");
    let view = goal_chat::cognition::get_subject_cognition(
        &state.pool,
        &acting(&caller),
        goal_chat_id,
        subject_id,
        include_full,
    )
    .await?;
    Ok(Json(json!({ "cognition": view })))
}

/// `POST …/subjects/{sid}/cognition/refresh`——用户主动触发刷新（异步建单；
/// 202 = 已受理，状态以刷新记录为准，不伪造完成）。
async fn request_cognition_refresh(
    State(state): State<AppState>,
    Extension(caller): Extension<AuthedPrincipal>,
    Path((goal_chat_id, subject_id)): Path<(Uuid, Uuid)>,
) -> ApiResult<(StatusCode, Json<serde_json::Value>)> {
    let view = goal_chat::refresh::request_cognition_refresh(
        &state.pool,
        &acting(&caller),
        goal_chat_id,
        subject_id,
    )
    .await?;
    Ok((StatusCode::ACCEPTED, Json(json!({ "refresh": view }))))
}

/// `GET …/subjects/{sid}/cognition/refresh`——刷新历史（LIST_CAP 截断）。
async fn list_cognition_refreshes(
    State(state): State<AppState>,
    Extension(caller): Extension<AuthedPrincipal>,
    Path((goal_chat_id, subject_id)): Path<(Uuid, Uuid)>,
) -> ApiResult<Json<serde_json::Value>> {
    let items = goal_chat::refresh::list_cognition_refreshes(
        &state.pool,
        &acting(&caller),
        goal_chat_id,
        subject_id,
    )
    .await?;
    Ok(Json(json!({ "items": items })))
}

/// `GET …/subjects/{sid}/cognition/refresh/{refresh_id}`——单条刷新记录
///（比较对象/权威版本/受影响项/失败原因）。
async fn get_cognition_refresh(
    State(state): State<AppState>,
    Extension(caller): Extension<AuthedPrincipal>,
    Path((goal_chat_id, subject_id, refresh_id)): Path<(Uuid, Uuid, Uuid)>,
) -> ApiResult<Json<serde_json::Value>> {
    let view = goal_chat::refresh::get_cognition_refresh(
        &state.pool,
        &acting(&caller),
        goal_chat_id,
        subject_id,
        refresh_id,
    )
    .await?;
    Ok(Json(json!({ "refresh": view })))
}

// ───────────────────────────────────── 生命周期与 Handoff（S5）+ Discovery（S4）

async fn complete_goal_chat(
    State(state): State<AppState>,
    Extension(caller): Extension<AuthedPrincipal>,
    Path(goal_chat_id): Path<Uuid>,
) -> ApiResult<Json<serde_json::Value>> {
    let view =
        goal_chat::lifecycle::complete_goal_chat(&state.pool, &acting(&caller), goal_chat_id)
            .await?;
    Ok(Json(json!({ "goal_chat": view })))
}

async fn cancel_goal_chat(
    State(state): State<AppState>,
    Extension(caller): Extension<AuthedPrincipal>,
    Path(goal_chat_id): Path<Uuid>,
) -> ApiResult<Json<serde_json::Value>> {
    let view =
        goal_chat::lifecycle::cancel_goal_chat(&state.pool, &acting(&caller), goal_chat_id).await?;
    Ok(Json(json!({ "goal_chat": view })))
}

async fn get_execution(
    State(state): State<AppState>,
    Extension(caller): Extension<AuthedPrincipal>,
    Path((goal_chat_id, execution_id)): Path<(Uuid, Uuid)>,
) -> ApiResult<Json<serde_json::Value>> {
    let view = goal_chat::ops::get_execution_detail(
        &state.pool,
        &acting(&caller),
        goal_chat_id,
        execution_id,
    )
    .await?;
    Ok(Json(json!({ "execution": view })))
}

/// GET /v1/pm/goal-chats/{id}/executions/{eid}/assignments——成员参与视图
///（OD-2 安全子集；执行中 summary=null）。
async fn list_assignments(
    State(state): State<AppState>,
    Extension(caller): Extension<AuthedPrincipal>,
    Path((goal_chat_id, execution_id)): Path<(Uuid, Uuid)>,
) -> ApiResult<Json<serde_json::Value>> {
    let items =
        goal_chat::ops::list_assignments(&state.pool, &acting(&caller), goal_chat_id, execution_id)
            .await?;
    Ok(Json(json!({ "items": items })))
}

/// POST /v1/pm/goal-chats/{id}/executions/{eid}/cancel——Execution 级取消
///（OD-3；fenced：仅 queued/running；审计 goal_chat_execution_cancelled）。
async fn cancel_execution(
    State(state): State<AppState>,
    Extension(caller): Extension<AuthedPrincipal>,
    Path((goal_chat_id, execution_id)): Path<(Uuid, Uuid)>,
) -> ApiResult<Json<serde_json::Value>> {
    let actor = pm_application::actor::AuditActor {
        principal_id: caller.principal_id,
        identity_id: caller.identity_id,
        client: None,
        auth_mode: Some(caller.auth_mode.clone()),
        claimed_device_id: None,
    };
    let view = goal_chat::ops::cancel_execution(
        &state.pool,
        &acting(&caller),
        &actor,
        goal_chat_id,
        execution_id,
    )
    .await?;
    Ok(Json(json!({ "execution": view })))
}

/// PATCH /v1/pm/goal-chats/{id}/collaboration-mode——协作模式切换（OD-1；
/// 影响下一次 Execution；in-flight 按 claim 时读出的模式走完）。
async fn patch_collaboration_mode(
    State(state): State<AppState>,
    Extension(caller): Extension<AuthedPrincipal>,
    Path(goal_chat_id): Path<Uuid>,
    Json(body): Json<serde_json::Value>,
) -> ApiResult<Json<serde_json::Value>> {
    let mode = body
        .get("mode")
        .and_then(|m| m.as_str())
        .ok_or_else(|| invalid_request("invalid_collaboration_mode"))?;
    goal_chat::ops::set_collaboration_mode(&state.pool, &acting(&caller), goal_chat_id, mode)
        .await?;
    get_goal_chat(State(state.clone()), Extension(caller), Path(goal_chat_id)).await
}

async fn create_handoff(
    State(state): State<AppState>,
    Extension(caller): Extension<AuthedPrincipal>,
    Path(goal_chat_id): Path<Uuid>,
    Json(body): Json<goal_chat::lifecycle::CreateHandoffRequest>,
) -> ApiResult<(StatusCode, Json<serde_json::Value>)> {
    let view =
        goal_chat::lifecycle::create_handoff(&state.pool, &acting(&caller), goal_chat_id, body)
            .await?;
    Ok((StatusCode::CREATED, Json(json!({ "handoff": view }))))
}

/// POST /v1/pm/goal-chats/{id}/handoffs/{handoff_id}/mark-submitted——
/// Goal-chat 提交触发 Candidate Intake（阶段 1 受理链路，IVP-AI-PM-CANDIDATE-INTAKE-001
/// §20/§21；受控 in-process adapter，无独立服务/public HTTP intake endpoint）。
///
/// 流程（HCI G-6 §6.4/§6.5）：
/// ① `require_human_decision_context`（interactive/off + 查库 kind='human'）；
/// ② 以可信上下文（服务端鉴权字段构造，非请求 DTO）+ Goal-chat 已持久化的
///    不可变 sender 快照调用 `candidate_intake::submit_from_goal_chat`——
///    receipt + scope 审计在一个事务原子提交，commit 成功才返回；
/// ③ 单独事务把 handoff 引用落为 `accepted` + receipt_id。
///
/// 失败/恢复语义：② 失败 → 整体回滚，handoff 保持可重试状态，不标记成功；
/// ③ 未完成（中间态）→ 同 handoff_id 重试经幂等 replay 返回原 receipt 后落
/// accepted，不产生第二份 receipt。Receipt 仅表示 durable accepted candidate
/// package，不代表 CUT 已创建/确认/冻结/分发或 Task 已创建。
async fn mark_handoff_submitted(
    State(state): State<AppState>,
    Extension(caller): Extension<AuthedPrincipal>,
    Path((goal_chat_id, handoff_id)): Path<(Uuid, Uuid)>,
) -> ApiResult<Json<serde_json::Value>> {
    require_human_decision_context(&state.pool, &caller).await?;
    let ctx = pm_application::candidate_intake::TrustedHumanContext {
        tenant_id: caller.tenant_id,
        principal_id: caller.principal_id,
        identity_id: caller.identity_id,
        auth_mode: caller.auth_mode.clone(),
    };
    let receipt = pm_application::candidate_intake::submit_from_goal_chat(
        &state.pool,
        &ctx,
        goal_chat_id,
        handoff_id,
    )
    .await?;
    let view = goal_chat::lifecycle::record_handoff_receipt(
        &state.pool,
        &acting(&caller),
        goal_chat_id,
        handoff_id,
        receipt.receipt_id,
    )
    .await?;
    Ok(Json(json!({ "handoff": view, "receipt": receipt })))
}

async fn list_handoffs(
    State(state): State<AppState>,
    Extension(caller): Extension<AuthedPrincipal>,
    Path(goal_chat_id): Path<Uuid>,
) -> ApiResult<Json<serde_json::Value>> {
    let items =
        goal_chat::lifecycle::list_handoffs(&state.pool, &acting(&caller), goal_chat_id).await?;
    Ok(Json(json!({ "items": items })))
}

/// 可信人类上下文（与 `mark_handoff_submitted` 同一信任模型：只由
/// `AuthedPrincipal` 服务端鉴权字段构造，不接受请求 DTO 自报）。
fn trusted_human_context(
    caller: &AuthedPrincipal,
) -> pm_application::candidate_intake::TrustedHumanContext {
    pm_application::candidate_intake::TrustedHumanContext {
        tenant_id: caller.tenant_id,
        principal_id: caller.principal_id,
        identity_id: caller.identity_id,
        auth_mode: caller.auth_mode.clone(),
    }
}

/// Handoff receipt → CUT 草案状态响应（GET / POST 共用形状）。
///
/// `generation.state`: `not_generated`（尚未成功生成，可触发/重试）|
/// `generated`（已成功生成；`items` 可为 0 条）；`items` 为既有 CUT 记录投影。
fn handoff_cut_draft_json(
    source: &pm_application::handoff_cut_draft::HandoffCutSource,
    state: &pm_application::handoff_cut_draft::HandoffCutDraftState,
) -> serde_json::Value {
    let ts =
        |t: chrono::DateTime<chrono::Utc>| t.to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
    json!({
        "receipt": {
            "receipt_id": source.receipt_id.to_string(),
            "handoff_id": source.handoff_id.to_string(),
            "goal_chat_id": source.goal_chat_id.to_string(),
            "owner_scope_kind": source.owner_scope_kind(),
            "owner_scope_id": source.owner_scope_id().to_string(),
            "contract_version": source.contract_version,
            "content_fingerprint": source.content_fingerprint,
            "accepted_at": ts(source.accepted_at),
        },
        "generation": {
            "state": if state.generated() { "generated" } else { "not_generated" },
            "generated_at": state.generated_at.map(ts),
        },
        "items": state
            .cuts
            .iter()
            .map(crate::cuts::record_json)
            .collect::<Vec<_>>(),
    })
}

/// GET /v1/pm/goal-chats/{goal_chat_id}/handoffs/{handoff_id}/cut-drafts。
///
/// Candidate Intake 阶段 2：读取 `accepted` handoff receipt 的 CUT 草案状态与
/// 已生成草案。授权：Goal-chat 可见性（tenant + OwnerScope，404 不泄露存在性）
/// + receipt 精确 OwnerScope 的 Candidate Intake 同规则授权；未受理 → 409
/// `candidate_intake_receipt_not_accepted`；无权限/跨租户 → 404。
async fn list_handoff_cut_drafts(
    State(state): State<AppState>,
    Extension(caller): Extension<AuthedPrincipal>,
    Path((goal_chat_id, handoff_id)): Path<(Uuid, Uuid)>,
) -> ApiResult<Json<serde_json::Value>> {
    let acting = acting(&caller);
    goal_chat::load_goal_chat(&state.pool, &acting, goal_chat_id).await?;
    let ctx = trusted_human_context(&caller);
    let source = pm_application::handoff_cut_draft::load_authorized_source(
        &state.pool,
        &ctx,
        goal_chat_id,
        handoff_id,
    )
    .await?;
    let draft_state = pm_application::handoff_cut_draft::load_state(
        &state.pool,
        caller.tenant_id,
        source.receipt_id,
    )
    .await?;
    Ok(Json(handoff_cut_draft_json(&source, &draft_state)))
}

/// POST /v1/pm/goal-chats/{goal_chat_id}/handoffs/{handoff_id}/cut-drafts。
///
/// 从 `accepted` receipt 的不可变候选包快照起草 0..n 条 CUT 草案（仅 draft）。
/// - 与受理解耦：不修改 receipt；模型未配置（503）或调用失败（502）时不写任何
///   记录，receipt 保持 accepted，可重试。
/// - 幂等：已成功生成（含 0 条结果）直接返回既有结果，不重复调用模型、不新建
///   CUT；并发触发由数据库唯一约束仲裁（败者返回胜者结果）。
/// - 绝不自动确认、冻结或分发；用户须在 CUT 列表中逐条确认。
async fn generate_handoff_cut_drafts(
    State(state): State<AppState>,
    Extension(caller): Extension<AuthedPrincipal>,
    Path((goal_chat_id, handoff_id)): Path<(Uuid, Uuid)>,
) -> ApiResult<Json<serde_json::Value>> {
    use pm_application::handoff_cut_draft::{self, HandoffDraftSpec, PersistOutcome};

    require_human_decision_context(&state.pool, &caller).await?;
    let acting = acting(&caller);
    goal_chat::load_goal_chat(&state.pool, &acting, goal_chat_id).await?;
    let ctx = trusted_human_context(&caller);
    let source =
        handoff_cut_draft::load_authorized_source(&state.pool, &ctx, goal_chat_id, handoff_id)
            .await?;

    // 幂等快路径：已成功生成（含 0 条）→ 返回既有结果，不再调用模型。
    let existing =
        handoff_cut_draft::load_state(&state.pool, caller.tenant_id, source.receipt_id).await?;
    if existing.generated() {
        return Ok(Json(handoff_cut_draft_json(&source, &existing)));
    }

    let specs = state
        .cut_generator
        .generate_handoff_drafts(crate::cut_generation::HandoffDraftInput {
            tenant_id: caller.tenant_id,
            package_payload: source.package_payload.clone(),
        })
        .await
        .map_err(|err| match err {
            crate::cut_generation::GenerateError::NotConfigured(reason) => {
                tracing::warn!(error = %reason, "handoff CUT generation model is not configured");
                ApiError::Text(
                    StatusCode::SERVICE_UNAVAILABLE,
                    "cut generation model is not configured for this team".to_string(),
                )
            }
            crate::cut_generation::GenerateError::Upstream(reason) => {
                tracing::warn!(error = %reason, "handoff CUT generation model call failed");
                ApiError::Text(
                    StatusCode::BAD_GATEWAY,
                    "cut generation model failed to produce drafts".to_string(),
                )
            }
        })?;
    let drafts: Vec<HandoffDraftSpec> = specs
        .into_iter()
        .map(|d| HandoffDraftSpec {
            title: d.title,
            summary: d.summary,
            statement: d.statement,
        })
        .collect();
    let outcome = handoff_cut_draft::persist_generated_drafts(
        &state.pool,
        &ctx,
        &source,
        &drafts,
        chrono::Utc::now(),
    )
    .await?;
    let draft_state = match outcome {
        PersistOutcome::Created(state) | PersistOutcome::AlreadyGenerated(state) => state,
    };
    Ok(Json(handoff_cut_draft_json(&source, &draft_state)))
}

/// 「找一下」（HCI-14/15）：授权前置过滤的 retained Outputs 最小 metadata。
/// 详情读取走 GET /outputs/{id}（请求时再授权；引用不是授权 token）。
async fn discover_outputs(
    State(state): State<AppState>,
    Extension(caller): Extension<AuthedPrincipal>,
    Query(params): Query<HashMap<String, String>>,
) -> ApiResult<Json<serde_json::Value>> {
    let query = params.get("q").cloned().unwrap_or_default();
    if query.trim().is_empty() {
        return Err(invalid_request("invalid_goal_chat_request"));
    }
    let limit = parse_i64_param(&params, "limit")?
        .unwrap_or(10)
        .clamp(1, 50);
    let items =
        goal_chat::discovery::discover_outputs(&state.pool, &acting(&caller), &query, limit)
            .await?;
    Ok(Json(json!({ "items": items })))
}

pub(crate) fn router() -> axum::Router<AppState> {
    use axum::routing::{get, patch, post, put};
    axum::Router::new()
        .route(
            "/v1/pm/goal-chats",
            post(create_goal_chat).get(list_goal_chats),
        )
        .route("/v1/pm/goal-chats/{goal_chat_id}", get(get_goal_chat))
        .route(
            "/v1/pm/goal-chats/{goal_chat_id}/title",
            axum::routing::patch(update_goal_chat_title),
        )
        .route(
            "/v1/pm/goal-chats/{goal_chat_id}/discussions",
            get(list_discussions),
        )
        .route(
            "/v1/pm/goal-chats/{goal_chat_id}/discussions/{discussion_id}",
            get(get_discussion),
        )
        .route(
            "/v1/pm/goal-chats/{goal_chat_id}/discussions/{discussion_id}/messages",
            post(append_discussion_message),
        )
        .route(
            "/v1/pm/goal-chats/{goal_chat_id}/discussions/{discussion_id}/timeline",
            get(list_discussion_timeline),
        )
        .route(
            "/v1/pm/goal-chats/{goal_chat_id}/discussions/{discussion_id}/context-references",
            get(list_context_references).post(create_context_reference),
        )
        .route(
            "/v1/pm/goal-chats/{goal_chat_id}/subjects",
            get(list_subjects).post(create_subject),
        )
        .route(
            "/v1/pm/goal-chats/{goal_chat_id}/subjects/{subject_id}/current-direction",
            put(set_current_direction),
        )
        .route(
            "/v1/pm/goal-chats/{goal_chat_id}/subjects/{subject_id}/final-conclusion",
            put(set_final_conclusion),
        )
        .route(
            "/v1/pm/goal-chats/{goal_chat_id}/subjects/{subject_id}/name",
            put(set_subject_name),
        )
        .route(
            "/v1/pm/goal-chats/{goal_chat_id}/subjects/{subject_id}/abolish-preview",
            get(abolish_preview),
        )
        .route(
            "/v1/pm/goal-chats/{goal_chat_id}/subjects/{subject_id}/abolish",
            post(abolish_subject),
        )
        .route(
            "/v1/pm/goal-chats/{goal_chat_id}/goals",
            get(list_goals).post(create_goal),
        )
        .route(
            "/v1/pm/goal-chats/{goal_chat_id}/goals/{goal_id}",
            put(update_goal),
        )
        .route(
            "/v1/pm/goal-chats/{goal_chat_id}/goals/{goal_id}/confirm",
            post(confirm_goal),
        )
        .route(
            "/v1/pm/goal-chats/{goal_chat_id}/outputs",
            post(create_output),
        )
        .route(
            "/v1/pm/goal-chats/{goal_chat_id}/outputs/{output_id}",
            get(get_output).put(update_output),
        )
        .route(
            "/v1/pm/goal-chats/{goal_chat_id}/outputs/{output_id}/retain",
            post(retain_output),
        )
        .route(
            "/v1/pm/goal-chats/{goal_chat_id}/subjects/{subject_id}/workspace",
            get(get_workspace),
        )
        .route(
            "/v1/pm/goal-chats/{goal_chat_id}/subjects/{subject_id}/domain-objects",
            get(list_domain_objects),
        )
        .route(
            "/v1/pm/goal-chats/{goal_chat_id}/subjects/{subject_id}/domain-objects/{authority}/{object_type}/{object_id}",
            get(get_domain_object),
        )
        .route(
            "/v1/pm/goal-chats/{goal_chat_id}/subjects/{subject_id}/domain-objects/activate",
            post(activate_domain_object),
        )
        .route(
            "/v1/pm/goal-chats/{goal_chat_id}/subjects/{subject_id}/domain-objects/deactivate",
            post(deactivate_domain_object),
        )
        .route(
            "/v1/pm/goal-chats/{goal_chat_id}/subjects/{subject_id}/activations",
            get(list_activations),
        )
        .route(
            "/v1/pm/goal-chats/{goal_chat_id}/subjects/{subject_id}/cognition",
            get(get_subject_cognition),
        )
        .route(
            "/v1/pm/goal-chats/{goal_chat_id}/subjects/{subject_id}/cognition/refresh",
            post(request_cognition_refresh).get(list_cognition_refreshes),
        )
        .route(
            "/v1/pm/goal-chats/{goal_chat_id}/subjects/{subject_id}/cognition/refresh/{refresh_id}",
            get(get_cognition_refresh),
        )
        .route(
            "/v1/pm/goal-chats/{goal_chat_id}/executions/{execution_id}",
            get(get_execution),
        )
        .route(
            "/v1/pm/goal-chats/{goal_chat_id}/executions/{execution_id}/assignments",
            get(list_assignments),
        )
        .route(
            "/v1/pm/goal-chats/{goal_chat_id}/executions/{execution_id}/cancel",
            post(cancel_execution),
        )
        .route(
            "/v1/pm/goal-chats/{goal_chat_id}/collaboration-mode",
            patch(patch_collaboration_mode),
        )
        .route(
            "/v1/pm/goal-chats/{goal_chat_id}/complete",
            post(complete_goal_chat),
        )
        .route(
            "/v1/pm/goal-chats/{goal_chat_id}/cancel",
            post(cancel_goal_chat),
        )
        .route(
            "/v1/pm/goal-chats/{goal_chat_id}/handoffs",
            post(create_handoff).get(list_handoffs),
        )
        .route(
            "/v1/pm/goal-chats/{goal_chat_id}/handoffs/{handoff_id}/mark-submitted",
            post(mark_handoff_submitted),
        )
        .route(
            "/v1/pm/goal-chats/{goal_chat_id}/handoffs/{handoff_id}/cut-drafts",
            get(list_handoff_cut_drafts).post(generate_handoff_cut_drafts),
        )
        .route("/v1/pm/goal-chat-outputs/discover", get(discover_outputs))
}
