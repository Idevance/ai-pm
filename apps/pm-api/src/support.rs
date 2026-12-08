//! `/v1/pm/*` 端点共用件：统一错误响应与分页解析（Slice A）。
//!
//! 错误体刻意只带 `{message}` 不带 code：@digua/http 对带 code 的错误体会先走
//! contracts 的错误码翻译，未知码会把 message 覆盖成码本身；只给 message 才能
//! 原样透传（沿用 prism-shell-wip 分支的结论）。

use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde_json::json;
use std::collections::HashMap;
use uuid::Uuid;

pub enum ApiError {
    BadRequest(&'static str),
    Conflict(&'static str),
    NotFound(&'static str),
    /// 有身份但无权限（S02-I1：AI 主体确认 / 非 Lead 治理命令）。与 404（不泄露
    /// 存在性）和 400（参数错）区分——S02D-02 #2 的拒绝必须可观测。
    Forbidden(&'static str),
    /// 动态文本错误（ACP-03 交互面）：InteractionError 携带运行时消息，
    /// 静态串变体装不下；状态码由映射方给出。
    Text(StatusCode, String),
    /// 契约路由已挂接、业务未接线（KB/PC 服务化 V1 占位端口；501 ≠ 404 误导）。
    NotImplemented(&'static str),
    Internal(sqlx::Error),
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        // 动态文本先走自有路径（借用不能混入 &'static 序列）。
        if let ApiError::Text(status, m) = &self {
            return (*status, Json(json!({ "message": m }))).into_response();
        }
        let (status, message) = match self {
            ApiError::Text(_, _) => unreachable!("handled above"),
            ApiError::BadRequest(m) => (StatusCode::BAD_REQUEST, m),
            ApiError::Conflict(m) => (StatusCode::CONFLICT, m),
            ApiError::NotFound(m) => (StatusCode::NOT_FOUND, m),
            ApiError::Forbidden(m) => (StatusCode::FORBIDDEN, m),
            ApiError::NotImplemented(m) => (StatusCode::NOT_IMPLEMENTED, m),
            ApiError::Internal(e) => {
                tracing::error!(error = %e, "pm-api internal error");
                (StatusCode::INTERNAL_SERVER_ERROR, "internal error")
            }
        };
        (status, Json(json!({ "message": message }))).into_response()
    }
}

impl From<sqlx::Error> for ApiError {
    fn from(e: sqlx::Error) -> Self {
        ApiError::Internal(e)
    }
}

impl From<pm_application::pm_write::PmWriteError> for ApiError {
    fn from(e: pm_application::pm_write::PmWriteError) -> Self {
        match e {
            pm_application::pm_write::PmWriteError::NotFound(m) => ApiError::NotFound(m),
            pm_application::pm_write::PmWriteError::Conflict(m) => ApiError::Conflict(m),
            pm_application::pm_write::PmWriteError::Validation(m) => ApiError::BadRequest(m),
            pm_application::pm_write::PmWriteError::ValidationMsg(m) => {
                ApiError::Text(axum::http::StatusCode::BAD_REQUEST, m)
            }
            pm_application::pm_write::PmWriteError::Forbidden(m) => ApiError::Forbidden(m),
            pm_application::pm_write::PmWriteError::Db(err) => ApiError::Internal(err),
        }
    }
}

/// ACP-03 交互面（设计稿 smark-pm-s03-acp-slice-design-acp03-v1.md §7）：
/// NotFound 保留静态串（不泄露存在性），动态消息按语义给状态码。
impl From<pm_application::interaction::InteractionError> for ApiError {
    fn from(e: pm_application::interaction::InteractionError) -> Self {
        use pm_application::interaction::InteractionError as E;
        match e {
            E::NotFound => ApiError::NotFound("interaction not found in this project"),
            E::Validation(m) => ApiError::Text(StatusCode::BAD_REQUEST, m),
            E::Conflict(m) => ApiError::Text(StatusCode::CONFLICT, m),
            E::Forbidden(m) => ApiError::Text(StatusCode::FORBIDDEN, m),
            E::Transition(m) => ApiError::Text(StatusCode::CONFLICT, m),
            E::Db(err) => ApiError::Internal(err),
        }
    }
}

/// 确认类命令的可信交互上下文（§7.2 A*）：API Key 等机器凭据一律 403；
/// MCP 无确认工具（保持零工具，H-15）。登录令牌复用不可区分属 A* 已档边界。
/// （自 pm_requirements 上移共用——ACP-03 回复入口同一门。）
pub(crate) fn ensure_trusted_context(principal: &crate::auth::AuthedPrincipal) -> ApiResult<()> {
    if principal.auth_mode == "api_key" {
        return Err(ApiError::Forbidden(
            "confirmation requires a trusted interactive context",
        ));
    }
    Ok(())
}

/// 正式逐项确认的 Human 主体门（SEC-P1-1 · ProjCognition）。
///
/// 适用于 `ai.cognition_item` 与 `ai.baseline_item` 的逐项决策入口，契约：
/// ① 需**交互式真人会话**（`interactive` / `off`）——`api_key`、`unknown`、
///    `client_credential`（cpk）一律 403：携带真人 JWT 的机器凭据不等于真人操作；
/// ② 需 `core.principal.kind='human'`（**查库**，不信任 token 声明）——
///    Agent（dev_agent / ai_pm）与服务主体可以提案、不得确认。
///
/// 不复制 PC `ensure_formal_authorized` 的治理角色部分（PC 发布事务专属）；
/// 项目可见性仍由 handler 的 [`require_project_visible`] 承担（404 不泄露存在性）。
/// 决策记录追加写（append-only）不在本门范围（legacy ai 表无触发器，另行登记）。
pub(crate) async fn require_human_decision_context(
    pool: &sqlx::PgPool,
    principal: &crate::auth::AuthedPrincipal,
) -> ApiResult<()> {
    match principal.auth_mode.as_str() {
        "interactive" | "off" => {}
        _ => {
            return Err(ApiError::Forbidden(
                "confirmation requires an interactive human session",
            ))
        }
    }
    let kind = repos::identity_repo(pool)
        .principal_kind(principal.principal_id)
        .await
        .map_err(|err| {
            ApiError::Text(
                StatusCode::INTERNAL_SERVER_ERROR,
                format!("identity lookup failed: {err}"),
            )
        })?;
    if kind.as_deref() != Some("human") {
        return Err(ApiError::Forbidden(
            "confirmation requires a human principal",
        ));
    }
    Ok(())
}

/// 人类 principal 门（DR-PA-06 第一轮验收守卫 / PA-06 协作边界，2026-11-21）。
///
/// 与 [`require_human_decision_context`] 的差别：不要求交互式会话——只查库
/// `core.principal.kind='human'`（不信任 token 声明），用于「人类面通道」的
/// 显式执法（REST 建任务、验收裁决、consultation 决策等）；agent 与服务主体
/// 一律 403。授权原则：PA-06-02 授权 Agent 走**自己的通道**（MCP/AI 链），
/// REST 人类面与 agent 通道分流执法。
pub(crate) async fn require_human_principal(
    pool: &sqlx::PgPool,
    principal: &crate::auth::AuthedPrincipal,
) -> ApiResult<()> {
    let kind = repos::identity_repo(pool)
        .principal_kind(principal.principal_id)
        .await
        .map_err(|err| {
            ApiError::Text(
                StatusCode::INTERNAL_SERVER_ERROR,
                format!("identity lookup failed: {err}"),
            )
        })?;
    if kind.as_deref() == Some("human") {
        Ok(())
    } else {
        Err(ApiError::Forbidden(
            "this action requires a human principal",
        ))
    }
}

impl From<pm_application::outbox_ops::ReplayError> for ApiError {
    fn from(e: pm_application::outbox_ops::ReplayError) -> Self {
        match e {
            // 跨项目事件与不存在事件统一 404（防事件 ID 探测）。
            pm_application::outbox_ops::ReplayError::NotFound => {
                ApiError::NotFound("outbox event not found")
            }
            pm_application::outbox_ops::ReplayError::NotDeadLetter => {
                ApiError::Conflict("outbox event is not dead-lettered")
            }
            pm_application::outbox_ops::ReplayError::Db(detail) => {
                tracing::error!(error = %detail, "outbox replay failed");
                ApiError::Internal(sqlx::Error::Protocol(detail))
            }
        }
    }
}

pub type ApiResult<T> = Result<T, ApiError>;

pub const DEFAULT_PAGE: i64 = 1;
pub const DEFAULT_SIZE: i64 = 10;
pub const MAX_SIZE: i64 = 200;

pub struct Paging {
    pub page: i64,
    pub size: i64,
    pub offset: i64,
}

impl Paging {
    pub fn to_response<T: serde::Serialize>(self, items: Vec<T>, total: i64) -> serde_json::Value {
        json!({
            "items": items,
            "total": total,
            "page": self.page,
            "size": self.size,
        })
    }
}

/// 解析 page/size（非法或缺省回落默认值，size 截到 MAX_SIZE）。
pub fn paging(params: &HashMap<String, String>) -> Paging {
    let page = params
        .get("page")
        .and_then(|v| v.parse::<i64>().ok())
        .filter(|v| *v >= 1)
        .unwrap_or(DEFAULT_PAGE);
    let size = params
        .get("size")
        .and_then(|v| v.parse::<i64>().ok())
        .filter(|v| *v >= 1)
        .map(|v| v.min(MAX_SIZE))
        .unwrap_or(DEFAULT_SIZE);
    Paging {
        page,
        size,
        offset: (page - 1) * size,
    }
}

/// 可选的 project_id 过滤参数（非法值视为未传）。
pub fn project_filter(params: &HashMap<String, String>) -> Option<Uuid> {
    params
        .get("project_id")
        .and_then(|v| Uuid::parse_str(v).ok())
}

/// 可选的 customer_id 过滤参数（非法值视为未传）。项目列表按客户聚合时使用。
pub fn customer_filter(params: &HashMap<String, String>) -> Option<Uuid> {
    params
        .get("customer_id")
        .and_then(|v| Uuid::parse_str(v).ok())
}

/// 项目可见性（TEAM-COLLAB Greenfield，2026-12-09）：按调用通道分流——
/// - 交互人类会话（`interactive` / `off`）：owning **Team 的有效人类成员**即可见
///   （Team-wide 读与普通协作；Product/Project Member 只是责任记录，不再是门槛）；
/// - 其余通道（`api_key` / `client_credential` / `service` / `unknown`）：仅显式
///   `core.project_member` 行——Agent、Runner、Service 与凭据通道不继承人类
///   Team-wide 可见性。
/// 同租户约束全程保持；跨租户与「他 Team 显式通道」一律按不存在处理。
/// 已删除项目（`status='deleted'` 软删终态）对所有人不可见——包括原成员。
pub async fn project_visible(
    pool: &sqlx::PgPool,
    project_id: Uuid,
    caller: &crate::auth::AuthedPrincipal,
) -> Result<bool, sqlx::Error> {
    let scope = pm_application::authz::CallerScope::from_auth_mode(&caller.auth_mode);
    let predicate = pm_application::authz::project_visibility_predicate(scope, "p.id", "$3");
    let sql = format!(
        "SELECT EXISTS ( \
             SELECT 1 FROM core.project p \
              WHERE p.id = $1 AND p.tenant_id = $2 AND p.status <> 'deleted' \
                AND {predicate})"
    );
    sqlx::query_scalar(&sql)
        .bind(project_id)
        .bind(caller.tenant_id)
        .bind(caller.principal_id)
        .fetch_one(pool)
        .await
}

/// 显式 `project_id` 过滤时的不存在语义：不可见即 404（不泄露存在性）。
pub async fn require_project_visible(
    pool: &sqlx::PgPool,
    project_id: Uuid,
    caller: &crate::auth::AuthedPrincipal,
) -> ApiResult<()> {
    if project_visible(pool, project_id, caller).await? {
        Ok(())
    } else {
        Err(ApiError::NotFound("project not found"))
    }
}

/// 任务级端点的项目边界：任务不存在 / 跨租户 / 调用者不可见一律 404，
/// 返回任务所属 `project_id`（D4 交付清单与 T-070 验收证据端点共用同一口径）。
pub async fn require_task_project(
    pool: &sqlx::PgPool,
    task_id: Uuid,
    caller: &crate::auth::AuthedPrincipal,
) -> ApiResult<Uuid> {
    let project_id = repos::guard_query_repo(pool)
        .task_project_id(caller.tenant_id, task_id)
        .await?
        .ok_or(ApiError::NotFound("task_not_found"))?;
    require_project_visible(pool, project_id, caller).await?;
    Ok(project_id)
}

// ───────────────────────────────────────────── 仓储构造器（批 B 收口辅助）

/// 各 handler/middleware 统一从这儿拿仓储实现（PgPool clone 廉价；
/// 换实现只动此处，调用方只依赖 pm_application 的 trait）。
use pm_application::repo::{GuardQueryRepo, IdentityRepo};

pub mod repos {
    /// pm-api 各模块的仓储集合：按域惰性构造，无全局状态。
    pub fn identity_repo(pool: &sqlx::PgPool) -> pm_infrastructure::repo_identity::PgIdentityRepo {
        pm_infrastructure::repo_identity::PgIdentityRepo::new(pool.clone())
    }

    pub fn list_repo(pool: &sqlx::PgPool) -> pm_infrastructure::repo_lists::PgPmListRepo {
        pm_infrastructure::repo_lists::PgPmListRepo::new(pool.clone())
    }

    pub fn baseline_repo(pool: &sqlx::PgPool) -> pm_infrastructure::repo_baseline::PgBaselineRepo {
        pm_infrastructure::repo_baseline::PgBaselineRepo::new(pool.clone())
    }

    pub fn cognition_repo(
        pool: &sqlx::PgPool,
    ) -> pm_infrastructure::repo_cognition::PgCognitionRepo {
        pm_infrastructure::repo_cognition::PgCognitionRepo::new(pool.clone())
    }

    pub fn member_repo(pool: &sqlx::PgPool) -> pm_infrastructure::repo_team_members::PgMemberRepo {
        pm_infrastructure::repo_team_members::PgMemberRepo::new(pool.clone())
    }

    pub fn run_repo(pool: &sqlx::PgPool) -> pm_infrastructure::repo_runs::PgRunRepo {
        pm_infrastructure::repo_runs::PgRunRepo::new(pool.clone())
    }

    pub fn acceptance_read_repo(
        pool: &sqlx::PgPool,
    ) -> pm_infrastructure::repo_acceptance_read::PgAcceptanceReadRepo {
        pm_infrastructure::repo_acceptance_read::PgAcceptanceReadRepo::new(pool.clone())
    }

    pub fn viz_read_repo(pool: &sqlx::PgPool) -> pm_infrastructure::repo_viz_read::PgVizReadRepo {
        pm_infrastructure::repo_viz_read::PgVizReadRepo::new(pool.clone())
    }

    pub fn platform_ops_repo(
        pool: &sqlx::PgPool,
    ) -> pm_infrastructure::repo_platform_ops::PgPlatformOpsRepo {
        pm_infrastructure::repo_platform_ops::PgPlatformOpsRepo::new(pool.clone())
    }

    pub fn guard_query_repo(
        pool: &sqlx::PgPool,
    ) -> pm_infrastructure::repo_guard_query::PgGuardQueryRepo {
        pm_infrastructure::repo_guard_query::PgGuardQueryRepo::new(pool.clone())
    }

    pub fn customer_repo(pool: &sqlx::PgPool) -> pm_infrastructure::repo_customer::PgCustomerRepo {
        pm_infrastructure::repo_customer::PgCustomerRepo::new(pool.clone())
    }

    pub fn ai_team_monitor_repo(
        pool: &sqlx::PgPool,
    ) -> pm_infrastructure::repo_ai_team_monitor::PgAiTeamMonitorRepo {
        pm_infrastructure::repo_ai_team_monitor::PgAiTeamMonitorRepo::new(pool.clone())
    }

    pub fn design_guard_repo(
        pool: &sqlx::PgPool,
    ) -> pm_infrastructure::repo_design_guard::PgDesignGuardRepo {
        pm_infrastructure::repo_design_guard::PgDesignGuardRepo::new(pool.clone())
    }

    pub fn kb_pc_query_repo(
        pool: &sqlx::PgPool,
    ) -> pm_infrastructure::repo_kb_pc_query::PgKbPcQueryRepo {
        pm_infrastructure::repo_kb_pc_query::PgKbPcQueryRepo::new(pool.clone())
    }
}
