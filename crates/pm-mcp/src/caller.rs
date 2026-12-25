//! MCP 工具层的调用人上下文（T-088；DEV-TASK-084 团队凭据扩展）。
//!
//! 职责边界（设计稿 §4.3~§4.5、冻结约束）：
//!
//! - [`caller_from_ctx`] **只读** rmcp `RequestContext.extensions` 里由 pm-api 鉴权层
//!   注入的 `HumanActor` / `TeamCredentialActor` 与 `DeviceClaim`，组装
//!   [`CallerContext`]——**不访问数据库、不重新判断设备 owner / status**（设备声明
//!   的唯一校验点在 pm-api `attach_device_claim`）。
//! - 可见性按调用主体分流（DEV-TASK-084 设计 §4.4，OD-02）：
//!   - 人类主体：[`authorize`] 用**真人** principal 做项目成员校验（`dev_agent`
//!     本身就是 `project_member` 一行，用它校验恒真），再解析当前 Project 的执行
//!     主体（dev_agent / ai_pm，**维持各工具现状口径**），构造项目级 [`AuditActor`]。
//!   - 团队凭据主体：走 [`pm_application::authz::require_project_member_for_team`]
//!     （项目归属 Team == 凭据所属团队；仅 `/mcp` 工具层生效，不动 `CallerScope`
//!     与 REST 谓词）。执行主体解析与审计归属不变。
//!
//! 找不到执行主体即报错，**不回退真人**。
//! - 非成员/不可见 → `ToolError::NotFound`（与 T-022「不可见即不存在」一致，防 ID 探测）。

use pm_application::actor::AuditActor;
use pm_application::authz::{
    require_project_member, require_project_member_for_team, resolve_project_executor, AuthzError,
    CallerScope, ExecutorKind,
};
use pm_application::caller::{
    CallerContext, CallerSubject, ClientChannel, DeviceClaim, HumanActor,
};
use pm_application::device_credential::{CLIENT_CREDENTIAL_AUTH_MODE, TEAM_CREDENTIAL_AUTH_MODE};
use rmcp::service::RequestContext;
use rmcp::RoleServer;
use sqlx::PgPool;
use uuid::Uuid;

use crate::tools::ToolError;

/// 从 rmcp 请求上下文读取调用人（**无 IO**）。
///
/// 读取链：`ctx.extensions` → `http::request::Parts` → `parts.extensions`
/// → `HumanActor` / `TeamCredentialActor` / `DeviceClaim`。rmcp 3.8 在 `tower.rs`
/// 把请求 parts 注入消息 extensions，再于 `service.rs:1579` 换进
/// `RequestContext.extensions`——已 spike 实证。
///
/// 主体判定：团队凭据标记（`TeamCredentialActor`，pm-api 鉴权层团队分支注入）
/// 优先——它不存在人类形态主体；否则要求 `HumanActor`（存量真人路径，缺失即拒绝）。
pub fn caller_from_ctx(ctx: &RequestContext<RoleServer>) -> Result<CallerContext, ToolError> {
    let parts = ctx
        .extensions
        .get::<http::request::Parts>()
        .ok_or_else(|| ToolError::Forbidden("caller identity missing (no http parts)".into()))?;
    // 设备声明层缺席（理论上不可达）→ 视为未声明，不影响授权。
    let device = parts
        .extensions
        .get::<DeviceClaim>()
        .cloned()
        .unwrap_or_else(DeviceClaim::absent);
    // V-05-1 凭据通道（cpk_）：鉴权层解析成功时注入——claim 据此写稳定
    // Client 身份（lease_client_id / lease_owner=client:{id}）。
    let client_channel = parts.extensions.get::<ClientChannel>().copied();

    // DEV-TASK-084：团队凭据通道——标记即调用人事实（租户 + 团队 + 设备，
    // 无任何个人主体）。
    if let Some(team_actor) = parts
        .extensions
        .get::<pm_application::caller::TeamCredentialActor>()
    {
        let ctx = CallerContext::team_credential(*team_actor, device);
        return Ok(match client_channel {
            Some(channel) => ctx.with_client_channel(channel),
            None => ctx,
        });
    }

    let human = parts
        .extensions
        .get::<HumanActor>()
        .cloned()
        .ok_or_else(|| ToolError::Forbidden("caller identity missing".into()))?;
    let ctx = CallerContext::new(human, device);
    Ok(match client_channel {
        Some(channel) => ctx.with_client_channel(channel),
        None => ctx,
    })
}

/// 仅做可访问性校验（不取执行主体）——供只读与 discovery 类工具使用。
///
/// 按调用主体分流可见性口径（DEV-TASK-084 设计 §4.4）：
/// - 人类：按调用人 `auth_mode` 分流——交互人类 JWT 走 owning Team 口径
///   （人类用自己的身份经 MCP 检索时保持其 Team 范围）；Agent/设备凭据/服务通道
///   （`client_credential` / `api_key`）仍限显式成员行，不继承 Team-wide 面；
/// - 团队凭据：项目归属 Team == 凭据所属团队（C-5；同租户他团队、他租户、
///   已软删项目一律不可见）。
pub async fn ensure_member(
    pool: &PgPool,
    caller: &CallerContext,
    project_id: Uuid,
) -> Result<(), ToolError> {
    ensure_project_visible(pool, caller, project_id).await
}

/// 可见性判定主体分流（`ensure_member` 与 `authorize` 共用；两处失败同形 404）。
async fn ensure_project_visible(
    pool: &PgPool,
    caller: &CallerContext,
    project_id: Uuid,
) -> Result<(), ToolError> {
    let result = match &caller.subject {
        CallerSubject::Human(human) => {
            require_project_member(
                pool,
                human.principal_id,
                human.tenant_id,
                project_id,
                CallerScope::from_auth_mode(&human.auth_mode),
            )
            .await
        }
        CallerSubject::TeamCredential(team) => {
            require_project_member_for_team(pool, team.tenant_id, team.team_id, project_id).await
        }
    };
    result.map_err(|e| match e {
        AuthzError::NotMember => {
            ToolError::NotFound(format!("project {project_id} not found (or not visible)"))
        }
        AuthzError::ExecutorMissing => unreachable!("member check never yields ExecutorMissing"),
        AuthzError::Db(m) => ToolError::InvalidRequest(format!("authorization failed: {m}")),
    })
}

/// 正式人工决策的**统一通道门**（DEV-TASK-038-SECURITY-05，Default Deny）。
///
/// MCP 侧的正式人类决策工具（`pm_confirm_document_proposal` /
/// `pm_veto_document_revision`）与 REST `require_human_decision_context`
/// （pm-api support.rs，F-1）共用同一通道矩阵。真源 = 鉴权层 `auth_mode`
/// （客户端不可自报）：
///
/// | 调用主体 | 判定 |
/// |---|---|
/// | 团队凭据（`TeamCredentialActor`） | **结构性拒绝**——不产生任何人类主体，确认与否决所需的 `caller.human.principal_id` 在团队分支上根本不存在（DEV-TASK-084 设计 §4.5，C-6） |
/// | `interactive` 真人会话 | 允许（继续成员可见性与域内 Human 校验）|
/// | `off` | 仅限显式 dev/test 信任域（`auth::ensure_off_mode_allowed` 启动守卫）|
/// | `api_key` / `client_credential` / `service` / `unknown` | **一律拒绝** |
///
/// 边界依据：CPK（client_credential）解析出的授权主体是**凭据 owner**
/// ——Owner 授予 Runner 的 CPK 会以 Owner 的真人 principal 通过成员校验与域内
/// `require_human`。携带 Owner 授权的机器凭据 ≠ Owner 本人操作：CPK 的普通授权
/// （DOCUMENT_WRITE 等普通读写工具）到此为止，不得越过人工决策边界。团队凭据
/// 则更进一步：它不解析到任何人类账户，不存在「继承人类账户权限」的可能。
/// 域服务 `require_human`（查库 kind='human'）继续承担主体种类校验，与 REST
/// 的分层一致（通道在工具层、主体在域内）。判定失败发生在任何写入/状态
/// 迁移/审计落账之前。
pub fn ensure_human_decision_channel(caller: &CallerContext) -> Result<(), ToolError> {
    match &caller.subject {
        // 团队凭据：结构性拒绝（第一重保证；权限门与域内 Human 校验是后续防线）。
        CallerSubject::TeamCredential(_) => Err(ToolError::Forbidden(
            "confirmation requires an interactive human session".into(),
        )),
        CallerSubject::Human(human) => match human.auth_mode.as_str() {
            "interactive" | "off" => Ok(()),
            _ => Err(ToolError::Forbidden(
                "confirmation requires an interactive human session".into(),
            )),
        },
    }
}

/// 可访问性校验 + 执行主体解析 → 项目级审计身份。
///
/// 顺序固定：先按主体口径校验可访问性（不可见 404），再解析执行主体。
pub async fn authorize(
    pool: &PgPool,
    caller: &CallerContext,
    project_id: Uuid,
    kind: ExecutorKind,
) -> Result<AuditActor, ToolError> {
    ensure_project_visible(pool, caller, project_id).await?;

    let executor = resolve_project_executor(pool, project_id, kind)
        .await
        .map_err(|e| match e {
            AuthzError::ExecutorMissing => ToolError::InvalidRequest(format!(
                "project {project_id} has no {} principal",
                kind.principal_kind()
            )),
            AuthzError::NotMember => unreachable!("executor lookup never yields NotMember"),
            AuthzError::Db(m) => ToolError::InvalidRequest(format!("authorization failed: {m}")),
        })?;

    // 审计归属（DEV-TASK-084 设计 §4.7）：`actor_id` 恒为项目的执行主体；
    // 认证身份列按调用主体分流——真人带 identity/client/auth_mode；团队凭据
    // `actor_auth_mode = 'team_credential'`、`actor_client = 'cpk'`、
    // `actor_identity_id` 为空、`claimed_device_id` 是团队设备。
    let (identity_id, client, auth_mode) = match &caller.subject {
        CallerSubject::Human(human) => (
            human.identity_id,
            human.client.clone(),
            Some(human.auth_mode.clone()),
        ),
        CallerSubject::TeamCredential(_) => (
            None,
            Some(CLIENT_CREDENTIAL_AUTH_MODE.to_string()),
            Some(TEAM_CREDENTIAL_AUTH_MODE.to_string()),
        ),
    };
    Ok(AuditActor {
        principal_id: executor,
        identity_id,
        client,
        auth_mode,
        claimed_device_id: caller.device.claimed_device_id,
    })
}
