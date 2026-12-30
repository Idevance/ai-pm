//! CUT user API + callback receiver (DEV-TASK-181 WP-B).
//!
//! - `GET  /v1/pm/cuts` list (tenant-scoped, optional `?status=`)
//! - `POST /v1/pm/cuts` create draft
//! - `GET  /v1/pm/cuts/{cut_id}` detail
//! - `PATCH /v1/pm/cuts/{cut_id}` edit draft (bumps draft_revision, human edit)
//! - `POST /v1/pm/cuts/{cut_id}/llm-review` record review on current revision
//! - `POST /v1/pm/cuts/{cut_id}/confirm` human confirm + freeze + init 3 services
//! - `POST /v1/pm/cuts/{cut_id}/abandon` abandon draft only
//! - `POST /v1/cut/callbacks/{service}` terminal callback (first-terminal-wins)
//!
//! No endpoint auto-confirms; imports via source analysis remain follow-up
//! wiring. Callback auth currently rides the same principal guard as the user
//! API (tenant from principal); service-to-service auth is a separate slice.

use axum::{
    extract::{Extension, Path, Query, State},
    routing::{get, post},
    Json, Router,
};
use chrono::{SecondsFormat, Utc};
use pm_application::cut::CutRecord;
use pm_application::cut_repo::{CutRepoError, PgCutRepository};
use pm_domain::cut_evidence::validate_amp1_payload;
use pm_domain::cut_lifecycle::{
    bump_draft_revision, check_confirm_guard, record_llm_review, ConfirmReject, CutDraftGuardState,
    CutStatus,
};
use pm_domain::cut_service_state::{CallbackApplyResult, CallbackOutcomeKind, CUT_SERVICES};
use serde::Deserialize;
use serde_json::{json, Value};
use uuid::Uuid;

use crate::auth::AuthedPrincipal;
use crate::routes::AppState;
use crate::support::{ApiError, ApiResult};

fn now() -> String {
    Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true)
}

fn repo_err(e: CutRepoError) -> ApiError {
    match e {
        CutRepoError::Sqlx(err) => ApiError::Internal(err),
        CutRepoError::Uuid(m) | CutRepoError::Timestamp(m) | CutRepoError::Status(m) => {
            tracing::warn!(error = %m, "cut repo decode error");
            ApiError::Internal(sqlx::Error::Protocol("cut decode".into()))
        }
        CutRepoError::Conflict(m) => ApiError::Text(axum::http::StatusCode::CONFLICT, m),
    }
}

fn record_json(r: &CutRecord) -> Value {
    json!({
        "id": r.id,
        "tenant_id": r.tenant_id,
        "title": r.title,
        "payload": r.payload,
        "status": match r.status {
            CutStatus::Draft => "draft",
            CutStatus::Confirmed => "confirmed",
            CutStatus::Abandoned => "abandoned",
        },
        "draft_revision": r.draft_revision,
        "user_edited_revision": r.user_edited_revision,
        "llm_reviewed_revision": r.llm_reviewed_revision,
        "source_kind": r.source_kind,
        "source_ref": r.source_ref,
        "confirmed_by": r.confirmed_by,
        "confirmed_at": r.confirmed_at,
        "frozen_at": r.frozen_at,
        "frozen_payload": r.frozen_payload,
        "frozen_payload_digest": r.frozen_payload_digest,
        "service_state": r.service_state,
        "created_at": r.created_at,
        "updated_at": r.updated_at,
    })
}

fn guard_of(r: &CutRecord) -> CutDraftGuardState {
    CutDraftGuardState {
        status: r.status,
        draft_revision: r.draft_revision,
        user_edited_revision: r.user_edited_revision,
        llm_reviewed_revision: r.llm_reviewed_revision,
    }
}

pub(crate) fn router() -> Router<AppState> {
    Router::new()
        .route("/v1/pm/cuts", get(list_handler).post(create_handler))
        .route("/v1/pm/cuts/generate", post(generate_handler))
        .route("/v1/pm/cuts/{cut_id}", get(get_handler).patch(edit_handler))
        .route("/v1/pm/cuts/{cut_id}/llm-review", post(llm_review_handler))
        .route("/v1/pm/cuts/{cut_id}/confirm", post(confirm_handler))
        .route("/v1/pm/cuts/{cut_id}/abandon", post(abandon_handler))
        .route("/v1/cut/callbacks/{service}", post(callback_handler))
}

#[derive(Debug, Deserialize)]
pub(crate) struct ListQuery {
    status: Option<String>,
}

async fn list_handler(
    State(state): State<AppState>,
    Extension(caller): Extension<AuthedPrincipal>,
    Query(q): Query<ListQuery>,
) -> ApiResult<Json<Value>> {
    let status = match q.status.as_deref() {
        None => None,
        Some("draft") => Some(CutStatus::Draft),
        Some("confirmed") => Some(CutStatus::Confirmed),
        Some("abandoned") => Some(CutStatus::Abandoned),
        Some(_) => return Err(ApiError::BadRequest("invalid status filter")),
    };
    let rows = PgCutRepository::new(&state.pool)
        .list(&caller.tenant_id.to_string(), status)
        .await
        .map_err(repo_err)?;
    Ok(Json(json!({
        "items": rows.iter().map(record_json).collect::<Vec<_>>()
    })))
}

#[derive(Debug, Deserialize)]
pub(crate) struct CreateBody {
    title: String,
    payload: Value,
    #[serde(default)]
    source_kind: Option<String>,
    #[serde(default)]
    source_ref: Option<Value>,
}

async fn create_handler(
    State(state): State<AppState>,
    Extension(caller): Extension<AuthedPrincipal>,
    Json(body): Json<CreateBody>,
) -> ApiResult<Json<Value>> {
    if body.title.trim().is_empty() || body.title.chars().count() > 200 {
        return Err(ApiError::BadRequest("invalid title"));
    }
    if !body.payload.is_object() {
        return Err(ApiError::BadRequest("payload must be an object"));
    }
    let ts = now();
    let rec = CutRecord {
        id: Uuid::new_v4().to_string(),
        tenant_id: caller.tenant_id.to_string(),
        title: body.title,
        payload: body.payload,
        payload_digest: None,
        status: CutStatus::Draft,
        draft_revision: 1,
        user_edited_revision: None,
        llm_reviewed_revision: None,
        llm_reviewed_at: None,
        source_kind: body.source_kind.unwrap_or_else(|| "human".into()),
        source_ref: body.source_ref,
        created_by_kind: "user".into(),
        created_by_id: Some(caller.principal_id.to_string()),
        confirmed_by: None,
        confirmed_at: None,
        frozen_at: None,
        frozen_payload: None,
        frozen_payload_digest: None,
        service_state: json!({}),
        created_at: ts.clone(),
        updated_at: ts,
    };
    PgCutRepository::new(&state.pool)
        .insert_draft(&rec)
        .await
        .map_err(repo_err)?;
    Ok(Json(record_json(&rec)))
}

async fn load(state: &AppState, tenant: &str, cut_id: &str) -> ApiResult<CutRecord> {
    PgCutRepository::new(&state.pool)
        .get(tenant, cut_id)
        .await
        .map_err(repo_err)?
        .ok_or(ApiError::NotFound("cut_not_found"))
}

async fn generate_handler(
    State(state): State<AppState>,
    Extension(caller): Extension<AuthedPrincipal>,
    Json(body): Json<GenerateBody>,
) -> ApiResult<Json<Value>> {
    use crate::cut_generation::{GenerationInput, GenerateError};
    use sha2::{Digest, Sha256};

    if !matches!(body.provider.as_str(), "kb" | "pc" | "projc") {
        return Err(ApiError::BadRequest(
            "provider must be one of kb, pc, projc",
        ));
    }
    let content = body.content.trim().to_string();
    if content.is_empty() {
        return Err(ApiError::BadRequest("content must not be empty"));
    }
    if content.chars().count() > 20_000 {
        return Err(ApiError::BadRequest(
            "content must not exceed 20000 characters",
        ));
    }
    crate::support::require_product_member(&state.pool, body.product_id, &caller).await?;
    match (body.provider.as_str(), body.project_id) {
        ("projc", Some(project_id)) => {
            crate::pm_explorer::require_product_project_association(
                &state.pool,
                caller.tenant_id,
                body.product_id,
                project_id,
            )
            .await?;
        }
        ("projc", None) => {
            return Err(ApiError::BadRequest(
                "project_id is required for projc update entry",
            ));
        }
        _ => {}
    }
    let drafts = state
        .cut_generator
        .generate(GenerationInput {
            tenant_id: caller.tenant_id,
            provider: body.provider.clone(),
            content: content.clone(),
        })
        .await
        .map_err(|err| match err {
            GenerateError::NotConfigured(reason) => {
                tracing::warn!(error = %reason, "CUT generation model is not configured");
                ApiError::Text(
                    axum::http::StatusCode::SERVICE_UNAVAILABLE,
                    "cut generation model is not configured for this team".to_string(),
                )
            }
            GenerateError::Upstream(reason) => {
                tracing::warn!(error = %reason, "CUT generation model call failed");
                ApiError::Text(
                    axum::http::StatusCode::BAD_GATEWAY,
                    "cut generation model failed to produce drafts".to_string(),
                )
            }
        })?;
    if drafts.is_empty() {
        return Err(ApiError::Text(
            axum::http::StatusCode::BAD_GATEWAY,
            "cut generation model returned no drafts".to_string(),
        ));
    }
    let mut content_hash = Sha256::new();
    content_hash.update(content.as_bytes());
    let content_sha256 = format!(
        "sha256:{}",
        content_hash
            .finalize()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<String>()
    );
    let tenant = caller.tenant_id.to_string();
    let project_ref = body
        .project_id
        .map(|id| Value::String(id.to_string()))
        .unwrap_or(Value::Null);
    let source_ref = json!({
        "provider": body.provider,
        "product_id": body.product_id.to_string(),
        "project_id": project_ref,
        "content": content,
        "content_sha256": content_sha256,
    });
    let repo = PgCutRepository::new(&state.pool);
    let mut items = Vec::with_capacity(drafts.len());
    for draft in drafts {
        let payload = json!({
            "summary": draft.summary,
            "statement": draft.statement,
            "source": {
                "kind": "human",
                "ref": {
                    "provider": body.provider,
                    "product_id": body.product_id.to_string(),
                    "project_id": project_ref,
                }
            },
            "evidence": [{
                "kind": "conversation",
                "ref": {
                    "provider": body.provider,
                    "product_id": body.product_id.to_string(),
                    "project_id": project_ref,
                }
            }]
        });
        let ts = now();
        let rec = CutRecord {
            id: Uuid::new_v4().to_string(),
            tenant_id: tenant.clone(),
            title: draft.title,
            payload,
            payload_digest: None,
            status: CutStatus::Draft,
            draft_revision: 1,
            user_edited_revision: None,
            llm_reviewed_revision: None,
            llm_reviewed_at: None,
            source_kind: "content_entry".into(),
            source_ref: Some(source_ref.clone()),
            created_by_kind: "user".into(),
            created_by_id: Some(caller.principal_id.to_string()),
            confirmed_by: None,
            confirmed_at: None,
            frozen_at: None,
            frozen_payload: None,
            frozen_payload_digest: None,
            service_state: json!({}),
            created_at: ts.clone(),
            updated_at: ts,
        };
        repo.insert_draft(&rec).await.map_err(repo_err)?;
        items.push(record_json(&rec));
    }
    Ok(Json(json!({ "items": items })))
}

#[derive(Debug, Deserialize)]
pub(crate) struct GenerateBody {
    product_id: Uuid,
    provider: String,
    #[serde(default)]
    project_id: Option<Uuid>,
    content: String,
}

async fn get_handler(
    State(state): State<AppState>,
    Extension(caller): Extension<AuthedPrincipal>,
    Path(cut_id): Path<Uuid>,
) -> ApiResult<Json<Value>> {
    let rec = load(&state, &caller.tenant_id.to_string(), &cut_id.to_string()).await?;
    Ok(Json(record_json(&rec)))
}

#[derive(Debug, Deserialize)]
pub(crate) struct EditBody {
    #[serde(default)]
    title: Option<String>,
    payload: Value,
    #[serde(default)]
    human_edit: Option<bool>,
}

async fn edit_handler(
    State(state): State<AppState>,
    Extension(caller): Extension<AuthedPrincipal>,
    Path(cut_id): Path<Uuid>,
    Json(body): Json<EditBody>,
) -> ApiResult<Json<Value>> {
    let tenant = caller.tenant_id.to_string();
    let rec = load(&state, &tenant, &cut_id.to_string()).await?;
    if rec.status != CutStatus::Draft {
        return Err(ApiError::Conflict("cut_not_draft"));
    }
    if !body.payload.is_object() {
        return Err(ApiError::BadRequest("payload must be an object"));
    }
    let title = match body.title {
        Some(t) => {
            if t.trim().is_empty() || t.chars().count() > 200 {
                return Err(ApiError::BadRequest("invalid title"));
            }
            t
        }
        None => rec.title.clone(),
    };
    // Conditional optimistic guard: only apply if revision did not move.
    let mut guard = guard_of(&rec);
    bump_draft_revision(&mut guard, body.human_edit.unwrap_or(true));
    let updated = PgCutRepository::new(&state.pool)
        .update_draft(
            &tenant,
            &cut_id.to_string(),
            &title,
            &body.payload,
            guard.draft_revision,
            guard.user_edited_revision,
            &now(),
        )
        .await
        .map_err(repo_err)?
        .ok_or(ApiError::Conflict("cut_not_draft"))?;
    Ok(Json(record_json(&updated)))
}

async fn llm_review_handler(
    State(state): State<AppState>,
    Extension(caller): Extension<AuthedPrincipal>,
    Path(cut_id): Path<Uuid>,
) -> ApiResult<Json<Value>> {
    let tenant = caller.tenant_id.to_string();
    let rec = load(&state, &tenant, &cut_id.to_string()).await?;
    if rec.status != CutStatus::Draft {
        return Err(ApiError::Conflict("cut_not_draft"));
    }
    let mut guard = guard_of(&rec);
    record_llm_review(&mut guard);
    let updated = PgCutRepository::new(&state.pool)
        .record_llm_review(&tenant, &cut_id.to_string(), rec.draft_revision, &now())
        .await
        .map_err(repo_err)?
        .ok_or(ApiError::Conflict("cut_revision_conflict"))?;
    Ok(Json(record_json(&updated)))
}

async fn confirm_handler(
    State(state): State<AppState>,
    Extension(caller): Extension<AuthedPrincipal>,
    Path(cut_id): Path<Uuid>,
) -> ApiResult<Json<Value>> {
    let tenant = caller.tenant_id.to_string();
    let mut rec = load(&state, &tenant, &cut_id.to_string()).await?;
    check_confirm_guard(&guard_of(&rec)).map_err(|e| match e {
        ConfirmReject::NotDraft => ApiError::Conflict("cut_not_draft"),
        ConfirmReject::StaleLlmReview => ApiError::Conflict("cut_llm_review_stale"),
        ConfirmReject::InvalidRevisionState => ApiError::Conflict("cut_revision_invalid"),
    })?;
    let ts = now();
    let mut frozen = rec.payload.as_object().cloned().unwrap_or_default();
    frozen.insert("cut_id".into(), json!(rec.id));
    frozen.insert("tenant_id".into(), json!(rec.tenant_id));
    frozen.insert("title".into(), json!(rec.title));
    frozen.insert("created_at".into(), json!(rec.created_at));
    frozen.insert("frozen_at".into(), json!(ts));
    let frozen = Value::Object(frozen);
    let errors = validate_amp1_payload(&frozen);
    if !errors.is_empty() {
        return Err(ApiError::Text(
            axum::http::StatusCode::UNPROCESSABLE_ENTITY,
            format!("invalid AMP-1 payload: {}", errors.join("; ")),
        ));
    }
    let bytes = serde_json::to_vec(&frozen)
        .map_err(|_| ApiError::BadRequest("payload serialize failed"))?;
    let digest = pm_application::cut::payload_digest_bytes(&bytes)
        .map_err(|_| ApiError::BadRequest("payload digest failed"))?;
    let mut service_state = json!({});
    for svc in CUT_SERVICES {
        if let Some(root) = service_state.as_object_mut() {
            root.insert(
                svc.to_string(),
                json!({"submit_state": "pending_reservation"}),
            );
        }
    }
    rec.status = CutStatus::Confirmed;
    rec.confirmed_by = Some(caller.principal_id.to_string());
    rec.confirmed_at = Some(ts.clone());
    rec.frozen_at = Some(ts.clone());
    rec.frozen_payload = Some(frozen);
    rec.frozen_payload_digest = Some(digest.clone());
    rec.payload_digest = Some(digest);
    rec.service_state = service_state;
    rec.updated_at = ts;
    let updated = PgCutRepository::new(&state.pool)
        .confirm(&rec)
        .await
        .map_err(repo_err)?
        .ok_or(ApiError::Conflict("cut_confirm_conflict"))?;
    Ok(Json(record_json(&updated)))
}

async fn abandon_handler(
    State(state): State<AppState>,
    Extension(caller): Extension<AuthedPrincipal>,
    Path(cut_id): Path<Uuid>,
) -> ApiResult<Json<Value>> {
    let tenant = caller.tenant_id.to_string();
    let updated = PgCutRepository::new(&state.pool)
        .abandon(&tenant, &cut_id.to_string(), &now())
        .await
        .map_err(repo_err)?
        .ok_or(ApiError::Conflict("cut_not_draft"))?;
    Ok(Json(record_json(&updated)))
}

#[derive(Debug, Deserialize)]
pub(crate) struct CallbackBody {
    cut_id: Uuid,
    request_uuid: String,
    outcome: String,
    #[serde(default)]
    reason: Option<String>,
    #[serde(default)]
    evidence: Option<Value>,
    #[serde(default)]
    decided_at: Option<String>,
}

async fn callback_handler(
    State(state): State<AppState>,
    Extension(caller): Extension<AuthedPrincipal>,
    Path(service): Path<String>,
    Json(body): Json<CallbackBody>,
) -> ApiResult<Json<Value>> {
    if !CUT_SERVICES.contains(&service.as_str()) {
        return Err(ApiError::NotFound("unknown_service"));
    }
    let Some(outcome) = CallbackOutcomeKind::parse(&body.outcome) else {
        return Err(ApiError::BadRequest("invalid outcome"));
    };
    // Callback is addressed to one CUT row; verify it belongs to caller tenant.
    let tenant = caller.tenant_id.to_string();
    let _ = load(&state, &tenant, &body.cut_id.to_string()).await?;
    let result = PgCutRepository::new(&state.pool)
        .apply_callback(
            &tenant,
            &service,
            &body.request_uuid,
            outcome,
            body.reason.as_deref(),
            body.evidence.as_ref(),
            body.decided_at.as_deref().unwrap_or(&now()),
            &now(),
        )
        .await
        .map_err(repo_err)?;
    let name = match result {
        CallbackApplyResult::RecordedFirstTerminal => "recorded_first_terminal",
        CallbackApplyResult::DuplicateSameTerminal => "duplicate_same_terminal",
        CallbackApplyResult::ConflictDifferentTerminal => "conflict_different_terminal",
        CallbackApplyResult::UnknownRequest => "unknown_request",
    };
    if matches!(
        result,
        pm_domain::cut_service_state::CallbackApplyResult::ConflictDifferentTerminal
    ) {
        return Err(ApiError::Conflict("cut_callback_terminal_conflict"));
    }
    if matches!(
        result,
        pm_domain::cut_service_state::CallbackApplyResult::UnknownRequest
    ) {
        return Err(ApiError::NotFound("cut_callback_unknown_request"));
    }
    Ok(Json(json!({ "result": name })))
}
