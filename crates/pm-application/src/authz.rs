//! 授权判定（T-088 → TEAM-COLLAB Greenfield 扩展）：项目可见性 + Team 授权原语
//! + 项目执行主体解析。
//!
//! 三件事，都是服务端强制、不可由客户端自称：
//!
//! 1. [`CallerScope`] + [`project_visibility_predicate`]——**项目可见性谓词**按
//!    请求通道分流（TEAM-COLLAB 目标模型 + IV-ACCESS-001 Product 成员支）：
//!    - `TrustedHuman`（interactive/off 会话）：owning Team 的**有效人类成员**
//!      即可见（Team-wide 读与普通协作）；或 **Product 有效成员 + 有效关联**
//!      （IV-ACCESS-001，DEV-TASK-141 GAP-2：Membership + 关联 = 充分，
//!      未关联不授权，无额外 Project ACL）；
//!    - `ExplicitGrant`（api_key / client_credential / service / unknown）：
//!      仅显式 `core.project_member` 行——AI、Agent、Runner、Service **不继承**
//!      人类的 Team-wide / Product-membership 可见性，仍受显式执行范围约束。
//! 2. [`ensure_active_human_team_member`] / [`ensure_project_team_owner`]——
//!    Team 授权原语：普通协作 = owning Team 有效人类成员；受保护操作
//!    （close/delete/reopen、成员管理等）= owning Team **Owner**。
//!    正式知识确认走 [`crate::approver::ensure_governance_authorized`]（同一
//!    Team 口径的域内唯一入口）。
//! 3. [`resolve_project_executor`]——该项目的**执行主体**（dev_agent / ai_pm）。
//!    **找不到即报错**，不得回退真人 Principal（会破 ADR-0001 D2 的执行主体口径）。
//!
//! 跨租户一律按不存在处理（谓词内均带 tenant 配对；DB 层另有 0063 复合外键兜底）。

use sqlx::PgPool;
use uuid::Uuid;

/// 请求通道的可见性口径（TEAM-COLLAB Greenfield，2026-12-09）。
///
/// 分流真源 = 鉴权层的 `auth_mode`（`AuthedPrincipal::auth_mode`）：
/// - `interactive` / `off`：可信交互人类会话 → [`CallerScope::TrustedHuman`]；
/// - `api_key` / `client_credential` / `service` / `unknown`：机器或委托凭据 →
///   [`CallerScope::ExplicitGrant`]（保守降级：人类 API Key 也只保留显式授权行，
///   与 Agent 同通道口径，杜绝凭据通道借用 Team-wide 面扩大可见性）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CallerScope {
    /// 可信交互人类会话：owning Team 的有效人类成员即可见/可协作（Team-wide）；
    /// 或 Product 有效成员 + 有效关联（IV-ACCESS-001，见谓词函数文档）。
    TrustedHuman,
    /// 显式授权主体：仅显式 `core.project_member` 行（Agent/Service/设备凭据）。
    ExplicitGrant,
}

impl CallerScope {
    /// 按 `auth_mode` 分流（服务端事实源，不信任任何客户端自称）。
    pub fn from_auth_mode(auth_mode: &str) -> Self {
        match auth_mode {
            "interactive" | "off" => Self::TrustedHuman,
            _ => Self::ExplicitGrant,
        }
    }
}

/// 项目可见性 EXISTS 谓词（嵌入外层查询；两种通道口径同一绑定形状）。
///
/// - `project_ref`：外层查询中 project_id 的表达式（如 `p.id`、`r.project_id`）。
/// - `principal_bind`：principal_id 绑定占位（如 `$4`）。
///
/// `TrustedHuman` 口径（两支并集，DEV-TASK-141 GAP-2 / IV-ACCESS-001，2026-12-25）：
/// ① owning Team：项目归属 Team 的 `core.team_member` 行 + 主体为 active human
/// （查库核验，不信任 token）+ 项目未软删（TEAM-COLLAB Greenfield 现行支）；
/// ② Product 成员支（IV-ACCESS-001 新增）：调用者是某 Product 的有效人类成员
/// 且该 Product 与目标项目存在**有效关联**（`product_project_link.withdrawn_at
/// IS NULL`）。Membership + 有效关联 = 充分授权；**不授权未关联 Project**
/// （链接断开即失权）；不引入任何额外 `project_member` / Project ACL 检查。
/// 该支与 ① 同属 TrustedHuman 人类可见性通道，同样做查库 `kind='human'
/// AND is_active` 核验（与 ① 同款 fail-closed，排除 Agent 主体挂 Product 行）。
/// `ExplicitGrant` 口径不变：显式 `core.project_member` 行且项目未软删，
/// 避免生命周期终态后残留授权继续生效；机器/凭据通道**不继承**两支人类
/// Team-wide / Product-membership 可见性。
///
/// 跨租户一律按不存在处理（两支内均带 tenant 配对；DB 层另有 0063 复合外键兜底）。
pub fn project_visibility_predicate(
    scope: CallerScope,
    project_ref: &str,
    principal_bind: &str,
) -> String {
    match scope {
        // TrustedHuman 两支并集整体加括号：所有调用点都以 `... AND {predicate}`
        // 形式内嵌，不括号会让 OR 抢走外层 AND 的租户/软删约束（优先级破窗）。
        CallerScope::TrustedHuman => format!(
            "(EXISTS ( \
                 SELECT 1 FROM core.project p_vis \
                 JOIN core.team_member tm_vis \
                   ON tm_vis.team_id = p_vis.team_id AND tm_vis.tenant_id = p_vis.tenant_id \
                 JOIN core.principal pr_vis ON pr_vis.id = tm_vis.principal_id \
                  AND pr_vis.kind = 'human' AND pr_vis.is_active \
                  WHERE p_vis.id = {project_ref} AND p_vis.status <> 'deleted' \
                    AND tm_vis.principal_id = {principal_bind}) \
             OR EXISTS ( \
                 SELECT 1 FROM core.product_member pm_vis \
                 JOIN core.product_project_link l_vis \
                   ON l_vis.product_id = pm_vis.product_id \
                  AND l_vis.tenant_id = pm_vis.tenant_id \
                  AND l_vis.withdrawn_at IS NULL \
                 JOIN core.project pp_vis \
                   ON pp_vis.id = l_vis.project_id \
                  AND pp_vis.tenant_id = l_vis.tenant_id \
                  AND pp_vis.status <> 'deleted' \
                 JOIN core.principal pm_pr_vis ON pm_pr_vis.id = pm_vis.principal_id \
                  AND pm_pr_vis.kind = 'human' AND pm_pr_vis.is_active \
                  WHERE pp_vis.id = {project_ref} \
                    AND pm_vis.principal_id = {principal_bind}))"
        ),
        CallerScope::ExplicitGrant => format!(
            "EXISTS ( \
                 SELECT 1 FROM core.project_member m_vis \
                 JOIN core.project p_vis \
                   ON p_vis.id = m_vis.project_id AND p_vis.tenant_id = m_vis.tenant_id \
                  WHERE m_vis.project_id = {project_ref} \
                    AND m_vis.principal_id = {principal_bind} \
                    AND p_vis.status <> 'deleted')"
        ),
    }
}

/// 判断主体是否为指定 Team 的**有效人类成员**（kind='human' + is_active + 成员行）。
/// 跨租户一律 false（DB 复合外键 + 显式 tenant 配对双保险）。
pub async fn is_active_human_team_member(
    pool: &PgPool,
    tenant_id: Uuid,
    team_id: Uuid,
    principal_id: Uuid,
) -> Result<bool, AuthzError> {
    let ok: Option<bool> = sqlx::query_scalar(
        "SELECT EXISTS ( \
             SELECT 1 FROM core.team_member tm \
             JOIN core.principal p ON p.id = tm.principal_id \
              AND p.kind = 'human' AND p.is_active \
              WHERE tm.team_id = $1 AND tm.tenant_id = $2 AND tm.principal_id = $3)",
    )
    .bind(team_id)
    .bind(tenant_id)
    .bind(principal_id)
    .fetch_one(pool)
    .await
    .map_err(|e| AuthzError::Db(e.to_string()))?;
    Ok(ok.unwrap_or(false))
}

/// 要求主体是指定 Team 的有效人类成员（普通读/协作/普通知识确认的唯一资格闸）。
pub async fn ensure_active_human_team_member(
    pool: &PgPool,
    tenant_id: Uuid,
    team_id: Uuid,
    principal_id: Uuid,
) -> Result<(), AuthzError> {
    if is_active_human_team_member(pool, tenant_id, team_id, principal_id).await? {
        Ok(())
    } else {
        Err(AuthzError::NotMember)
    }
}

/// DEV-TASK-084 设计 §4.4：**团队凭据**的项目可见性判定（仅 `/mcp` 工具层使用，
/// 不进任何 REST 谓词——`CallerScope` 枚举与既有谓词不动，OD-02）。
///
/// C-5 口径：项目存在、与凭据同租户、未软删，且 `core.project.team_id` 等于
/// 凭据的所属团队。项目归属随 `project.team_id` 实时生效（每次请求都读该列）。
/// 跨租户 / 他团队 / 已软删一律 `NotMember`（上层映射 404，不泄露存在性）。
pub async fn require_project_member_for_team(
    pool: &PgPool,
    caller_tenant_id: Uuid,
    caller_team_id: Uuid,
    project_id: Uuid,
) -> Result<(), AuthzError> {
    let ok: Option<bool> = sqlx::query_scalar(
        "SELECT EXISTS ( \
             SELECT 1 FROM core.project p \
              WHERE p.id = $1 AND p.tenant_id = $2 AND p.status <> 'deleted' \
                AND p.team_id = $3)",
    )
    .bind(project_id)
    .bind(caller_tenant_id)
    .bind(caller_team_id)
    .fetch_one(pool)
    .await
    .map_err(|e| AuthzError::Db(e.to_string()))?;
    if ok.unwrap_or(false) {
        Ok(())
    } else {
        Err(AuthzError::NotMember)
    }
}

/// DEV-TASK-084 设计 §4.2：**按团队限定且带通道参数**的 Owner 判定（团队凭据
/// 签发/撤销/权限裁剪的管理闸）。
///
/// 与既有 `caller_is_team_owner`（租户内任一 Team 的 Owner、不看通道）不同：
/// - `scope` 必须是 [`CallerScope::TrustedHuman`]（交互人类会话）——机器/委托
///   通道一律 false，不因 token 解析到人类 principal 而继承管理权；
/// - 只认**该 Team** 的有效人类 Owner——租户内其他 Team 的 Owner 与租户管理员
///   不因此获得该团队凭据的管理权（OD-03 的判定原语；租户 Owner 兜底撤销是
///   调用侧的独立分支，不在本原语内）。
pub async fn is_scoped_team_owner(
    pool: &PgPool,
    tenant_id: Uuid,
    team_id: Uuid,
    principal_id: Uuid,
    scope: CallerScope,
) -> Result<bool, AuthzError> {
    if scope != CallerScope::TrustedHuman {
        return Ok(false);
    }
    let ok: Option<bool> = sqlx::query_scalar(
        "SELECT EXISTS ( \
             SELECT 1 FROM core.team_member tm \
             JOIN core.principal pr ON pr.id = tm.principal_id \
              AND pr.kind = 'human' AND pr.is_active \
              WHERE tm.team_id = $1 AND tm.tenant_id = $2 \
                AND tm.principal_id = $3 AND tm.role = 'owner')",
    )
    .bind(team_id)
    .bind(tenant_id)
    .bind(principal_id)
    .fetch_one(pool)
    .await
    .map_err(|e| AuthzError::Db(e.to_string()))?;
    Ok(ok.unwrap_or(false))
}

/// 判断主体是否为**项目归属 Team** 的 Owner（受保护生命周期操作闸）。
/// 项目不存在/跨租户 → false（不泄露存在性）。
///
/// DEV-TASK-046：`scope` 必填、由 REST 鉴权层从 `auth_mode` 推导后透传，
/// 不允许缺省或由 principal kind/ID 推断。机器/委托通道
///（`ExplicitGrant`）一律 false——关闭/重开/删除是 Team-wide 受保护
/// 生命周期操作，不因 token 解析到人类 principal 而继承；handler 保持
/// 「其余 404」契约（false → 404，不泄露存在性）。
pub async fn is_project_team_owner(
    pool: &PgPool,
    tenant_id: Uuid,
    project_id: Uuid,
    principal_id: Uuid,
    scope: CallerScope,
) -> Result<bool, AuthzError> {
    if scope != CallerScope::TrustedHuman {
        return Ok(false);
    }
    let ok: Option<bool> = sqlx::query_scalar(
        "SELECT EXISTS ( \
             SELECT 1 FROM core.project p \
             JOIN core.team_member tm \
               ON tm.team_id = p.team_id AND tm.tenant_id = p.tenant_id \
              AND tm.role = 'owner' \
             JOIN core.principal pr ON pr.id = tm.principal_id \
              AND pr.kind = 'human' AND pr.is_active \
              WHERE p.id = $1 AND p.tenant_id = $2 AND tm.principal_id = $3)",
    )
    .bind(project_id)
    .bind(tenant_id)
    .bind(principal_id)
    .fetch_one(pool)
    .await
    .map_err(|e| AuthzError::Db(e.to_string()))?;
    Ok(ok.unwrap_or(false))
}

/// 授权判定失败。
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum AuthzError {
    /// 调用人不是该项目的成员（**上层映射 404**，不泄露存在性）。
    #[error("caller is not a member of the project")]
    NotMember,
    /// 该项目没有对应的执行主体（dev_agent / ai_pm）。
    #[error("project has no executor principal of the required kind")]
    ExecutorMissing,
    /// 数据库错误。
    #[error("database error: {0}")]
    Db(String),
}

/// 校验调用者是否可访问目标项目（TEAM-COLLAB + IV-ACCESS-001 口径：按
/// [`CallerScope`] 分流）。
///
/// - `TrustedHuman`：owning Team 有效人类成员，**或** Product 有效成员 + 该
///   Product 与项目的有效关联（GAP-2 / IV-ACCESS-001，均无需 project_member 行）；
/// - `ExplicitGrant`：显式 `core.project_member` 行（Agent/Service/设备凭据通道）。
///
/// 不可见 → `NotMember`（上层映射 **404**，与 T-022「不可见即不存在」一致，
/// 防项目/任务 ID 探测）。**不要传 Agent/Service principal 走 TrustedHuman**——
/// 谓词两支内 `kind='human'` 恒假，天然 fail-closed。
pub async fn require_project_member(
    pool: &PgPool,
    caller_principal_id: Uuid,
    caller_tenant_id: Uuid,
    project_id: Uuid,
    scope: CallerScope,
) -> Result<(), AuthzError> {
    let predicate = project_visibility_predicate(scope, "p.id", "$2");
    let sql = format!(
        "SELECT EXISTS ( \
             SELECT 1 FROM core.project p \
              WHERE p.id = $1 AND p.tenant_id = $3 AND p.status <> 'deleted' \
                AND {predicate})"
    );
    let ok: Option<bool> = sqlx::query_scalar(&sql)
        .bind(project_id)
        .bind(caller_principal_id)
        .bind(caller_tenant_id)
        .fetch_one(pool)
        .await
        .map_err(|e| AuthzError::Db(e.to_string()))?;
    if ok.unwrap_or(false) {
        Ok(())
    } else {
        Err(AuthzError::NotMember)
    }
}

/// Product 上下文可见性谓词（DEV-TASK-140，V0.15 §3 第一/二/五边界 + 实现规划
/// §6.1/§6.2）。
///
/// - `TrustedHuman`（interactive/off 交互人类会话）：`core.product_member` 行
///   **或** owning Team 的有效人类 Team 成员——与 Product 管理面事实源
///   （`apps/pm-api/src/products.rs`）及 feeds.rs Product 谓词同口径；
/// - `ExplicitGrant`（api_key/client_credential/service/unknown 机器/委托通道）：
///   **fail-closed**——Alpha 无机器通道操作 Product Task/WorkPackage 的需求，
///   不引入 Product-scope 显式授权行模型（feeds.rs 同款决策）。
///
/// 不可见 → `NotMember`（上层映射 404，不泄露存在性）；谓词带 tenant 配对。
/// 读面分层依据（IV-ACCESS-001）：Product 上下文聚合读不要求 Project ACL；
/// Project 执行面授权不受本谓词影响（各 Project 谓词独立执法）。
pub async fn require_product_member(
    pool: &PgPool,
    caller_principal_id: Uuid,
    caller_tenant_id: Uuid,
    product_id: Uuid,
    scope: CallerScope,
) -> Result<(), AuthzError> {
    if scope == CallerScope::ExplicitGrant {
        return Err(AuthzError::NotMember);
    }
    let ok: Option<bool> = sqlx::query_scalar(
        "SELECT EXISTS ( \
             SELECT 1 FROM core.product p \
              WHERE p.id = $1 AND p.tenant_id = $3 \
                AND ( EXISTS (SELECT 1 FROM core.product_member pm \
                               WHERE pm.product_id = p.id \
                                 AND pm.principal_id = $2) \
                   OR EXISTS (SELECT 1 FROM core.team_member tm \
                               JOIN core.principal pr ON pr.id = tm.principal_id \
                               WHERE tm.team_id = p.team_id \
                                 AND tm.tenant_id = p.tenant_id \
                                 AND tm.principal_id = $2 \
                                 AND pr.kind = 'human' AND pr.is_active) ) )",
    )
    .bind(product_id)
    .bind(caller_principal_id)
    .bind(caller_tenant_id)
    .fetch_one(pool)
    .await
    .map_err(|e| AuthzError::Db(e.to_string()))?;
    if ok.unwrap_or(false) {
        Ok(())
    } else {
        Err(AuthzError::NotMember)
    }
}

/// 项目执行主体的种类（维持各工具现状口径，不统一改口径）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExecutorKind {
    /// 任务 / 运行类工具的执行主体。
    DevAgent,
    /// 文档 / 知识类工具的执行主体。
    AiPm,
}

impl ExecutorKind {
    /// `core.principal.kind` 的取值。
    pub const fn principal_kind(self) -> &'static str {
        match self {
            Self::DevAgent => "dev_agent",
            Self::AiPm => "ai_pm",
        }
    }
}

/// 取该项目的执行主体 principal。
///
/// **找不到即 `ExecutorMissing`**——不静默回退真人 Principal。
pub async fn resolve_project_executor(
    pool: &PgPool,
    project_id: Uuid,
    kind: ExecutorKind,
) -> Result<Uuid, AuthzError> {
    // P4-ORG Phase 4：执行主体锚 = ai.project_agent_member（agent 职能行已迁出
    // project_member）。按 principal.kind 过滤保留（ExecutorKind 语义不变）。
    let principal_id: Option<Uuid> = sqlx::query_scalar(
        "SELECT am.principal_id FROM ai.project_agent_member am \
         JOIN core.principal p ON p.id = am.principal_id \
         WHERE am.project_id = $1 AND p.kind = $2 \
         ORDER BY am.principal_id LIMIT 1",
    )
    .bind(project_id)
    .bind(kind.principal_kind())
    .fetch_optional(pool)
    .await
    .map_err(|e| AuthzError::Db(e.to_string()))?;
    principal_id.ok_or(AuthzError::ExecutorMissing)
}
