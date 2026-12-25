//! Team Onboarding 统一应用服务（设计稿 `docs/team-onboarding/`，产品裁决 2026-11-06：
//! Q1 首登必须建团或入团 / Q2 创建者自动 Owner / Q3 邮箱邀请+邀请链接）。
//!
//! 实体映射（2026-11-06 现实扫描裁决，设计稿 §14「Extend 不重建」）：**Team ≡
//! `core.tenant`**（DEC-LLM-001 口径）——团队档案 = tenant 行（0044 补
//! slug（租户键），成员关系 = `core.team_member`（owner|member 两值，DR-ORG-02）；
//! project 保持 tenant_id 组合 FK，不新增 team_id。owner 转移/移除/角色升降沿用
//! `tenant_members` 既有端点，本服务只补 onboarding 缺口：
//!
//! 1. [`create_team`]：**认领**当前 token 租户。前提 = 该租户零 ACTIVE 成员
//!    （provision 自动落 member 行但 principal 未激活，即「首登无团队」态）；
//!    创建者同事务自升 owner + 激活（Q2）。租户已被认领（有 ACTIVE 成员）→ 409。
//! 2. 邮箱邀请（§3.3）：角色仅 admin|member（OWNER 不可经邀请产生）；
//!    同团队同邮箱仅一张 PENDING（部分唯一索引）；接受 = 把本租户 inactive
//!    principal 激活为被邀角色——lmms 账号邀请负责建号/设密码，本链负责
//!    团队角色预授与激活。
//! 3. 邀请链接（§3.4/§3.5）：default_role 仅 'member'；token 只存 SHA-256；
//!    余量在链接行 FOR UPDATE 事务内消耗（并发争最后一个名额只赢一个）；
//!    UNIQUE(link_id, principal_id) 保证同用户幂等。
//!
//! 现实约束（V1 裁决，见 0044 头注释）：a) principal 无 email 列、JWT 无 email
//! claim → 接受时的 email 比对按客户端提交（iam UserInfo）尽力执行；b) 无
//! SMTP → 邀请只返回接受路径供复制分享；c) lmms 单租户用户 → 接受只可能
//! 发生在 token 所在租户（tid 绑定），跨租户邀请显式 mismatch 报错。
//!
//! 审计：`governance.tenant_audit_log`（四列身份口径 + 0041 的
//! target_type/target_id 通用列），审计失败即整体回滚。角色唯一事实源是库内
//! `tenant_member.role`，与全仓口径一致。

use std::time::Duration;

use chrono::{DateTime, Utc};
use getrandom::fill as fill_random;
use serde::Serialize;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use sqlx::{PgPool, Postgres, Transaction};
use uuid::Uuid;

use crate::actor::AuditActor;
use crate::authz::CallerScope;

/// 邀请/链接默认有效期（设计稿 §3.3 建议 7 天起步；产品化配置留后续）。
pub const DEFAULT_TTL: Duration = Duration::from_secs(7 * 24 * 3600);

/// 邀请接受路径（前端路由；token 以查询串携带，仅 V1 复制分享语义）。
pub const INVITATION_ACCEPT_PATH: &str = "/invitation/accept";
pub const LINK_ACCEPT_PATH: &str = "/invitation/accept";

// ─────────────────────────────────────────────────────────── 错误

#[derive(Debug, thiserror::Error)]
pub enum TeamOnboardingError {
    #[error("team not found")]
    NotFound,
    #[error("{0}")]
    Validation(&'static str),
    #[error("{0}")]
    Conflict(&'static str),
    /// 稳定 machine message（前端据其渲染结果态）：email_mismatch /
    /// invitation_tenant_mismatch / team_suspended。
    #[error("{0}")]
    Forbidden(&'static str),
    #[error("invitation_expired")]
    Expired,
    #[error("invitation_revoked")]
    Revoked,
    #[error("invitation_already_accepted")]
    AlreadyAccepted,
    #[error("invitation_link_exhausted")]
    Exhausted,
    #[error("invitation_not_found")]
    InvitationNotFound,
    /// 申请域：租户无团队可申请（V1 一租户一团；前端引导建队路径）。
    #[error("no_team_to_apply")]
    NoTeamToApply,
    /// 申请域：目标申请不存在 / 不属于该团队 / 非本人申请（统一 404 不泄露）。
    #[error("application_not_found")]
    ApplicationNotFound,
    #[error(transparent)]
    Db(#[from] sqlx::Error),
}

// ─────────────────────────────────────────────────────────── 行与载荷

/// 团队档案（tenant 行投影）。
#[derive(Debug, Clone, Serialize, sqlx::FromRow)]
pub struct TeamProfile {
    pub id: Uuid,
    pub name: String,
    pub slug: Option<String>,
    pub description: Option<String>,
}

#[derive(Debug, Clone, Serialize, sqlx::FromRow)]
pub struct InvitationRow {
    pub id: Uuid,
    pub email: String,
    pub role: String,
    /// 计算态：PENDING 且过期显示 EXPIRED（惰性转移只发生在 accept 命中时）。
    pub status: String,
    pub invited_by: Uuid,
    pub invited_by_name: String,
    pub expires_at: DateTime<Utc>,
    pub created_at: DateTime<Utc>,
    pub accepted_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, Serialize, sqlx::FromRow)]
pub struct InvitationLinkRow {
    pub id: Uuid,
    pub default_role: String,
    pub status: String,
    pub max_uses: Option<i32>,
    pub used_count: i32,
    pub expires_at: DateTime<Utc>,
    pub created_at: DateTime<Utc>,
}

/// 未登录不可见的预览面只暴露团队名/邀请人/角色/有效期——token 本身即凭证。
#[derive(Debug, Clone, Serialize)]
pub struct InvitationPreview {
    pub team_name: String,
    pub team_slug: Option<String>,
    pub inviter_name: String,
    pub role: String,
    pub expires_at: DateTime<Utc>,
    pub status: String,
    /// 邀请目标邮箱（规范化），供接受页做 email 比对提示。
    pub email: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct LinkPreview {
    pub team_name: String,
    pub default_role: String,
    pub expires_at: DateTime<Utc>,
    pub status: String,
    pub remaining_uses: Option<i64>,
}

/// 创建邀请/链接的一次性返回：明文 token 只在此刻出现（库内仅哈希）。
#[derive(Debug, Clone, Serialize)]
pub struct InvitationCreated {
    pub id: Uuid,
    pub token: String,
    pub accept_path: String,
    pub expires_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize)]
pub struct LinkCreated {
    pub id: Uuid,
    pub token: String,
    pub accept_path: String,
    pub expires_at: DateTime<Utc>,
}

/// 接受结果：幂等语义——已是 ACTIVE 成员时不重复建关系（设计稿 §7.2/§7.3）。
#[derive(Debug, Clone, Serialize)]
pub struct AcceptOutcome {
    pub outcome: &'static str, // "joined" | "already_member"
    pub team_id: Uuid,
    pub team_name: String,
    pub role: String,
}

#[derive(Debug, Clone, serde::Deserialize)]
pub struct CreateTeamRequest {
    pub name: String,
    #[serde(default)]
    pub slug: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
}

#[derive(Debug, Clone, serde::Deserialize)]
pub struct UpdateTeamRequest {
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub slug: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
}

#[derive(Debug, Clone, serde::Deserialize)]
pub struct CreateInvitationRequest {
    pub email: String,
    pub role: String,
}

#[derive(Debug, Clone, serde::Deserialize)]
pub struct AcceptInvitationRequest {
    pub token: String,
    /// 客户端持有的 iam UserInfo email（JWT 无 email claim，V1 尽力比对）。
    #[serde(default)]
    pub email: Option<String>,
}

#[derive(Debug, Clone, serde::Deserialize)]
pub struct AcceptLinkRequest {
    pub token: String,
}

#[derive(Debug, Clone, serde::Deserialize)]
pub struct CreateLinkRequest {
    #[serde(default)]
    pub default_role: Option<String>,
    /// ISO8601；缺省 = now + 7d。
    #[serde(default)]
    pub expires_at: Option<DateTime<Utc>>,
    /// NULL/缺省 = 不限次数。
    #[serde(default)]
    pub max_uses: Option<i32>,
}

// ─────────────────────────────────────────────────────────── 基础件

fn now() -> chrono::DateTime<chrono::Utc> {
    chrono::Utc::now()
}

fn normalize_email(email: &str) -> String {
    email.trim().to_lowercase()
}

/// 宽松邮箱校验（本地@域名非空、总长 ≤320）：权威校验在上游 iam 注册面。
fn valid_email(email: &str) -> bool {
    let e = email.trim();
    if e.len() > 320 || e.contains(char::is_whitespace) {
        return false;
    }
    match e.split_once('@') {
        Some((local, domain)) => !local.is_empty() && !domain.is_empty() && domain.contains('.'),
        None => false,
    }
}

/// slug 规则：`^[a-z0-9][a-z0-9-]{0,98}$`（设计稿 §3.1，全局唯一落 DB 索引）。
fn valid_slug(slug: &str) -> bool {
    let bytes = slug.as_bytes();
    if bytes.is_empty() || bytes.len() > 100 {
        return false;
    }
    let ok = |b: u8| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-';
    (bytes[0].is_ascii_lowercase() || bytes[0].is_ascii_digit()) && bytes.iter().all(|&b| ok(b))
}

/// 256-bit 随机 token（hex 64 字符）；库内只存 SHA-256（设计稿 §11）。
fn generate_token() -> Result<String, TeamOnboardingError> {
    let mut bytes = [0u8; 32];
    fill_random(&mut bytes).map_err(|_| TeamOnboardingError::Validation("random unavailable"))?;
    Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
}

fn hash_token(token: &str) -> String {
    let digest = Sha256::digest(token.as_bytes());
    digest.iter().map(|b| format!("{b:02x}")).collect()
}

fn validate_team_name(name: &str) -> Result<(), TeamOnboardingError> {
    let trimmed = name.trim();
    if trimmed.is_empty() || trimmed.chars().count() > 120 {
        return Err(TeamOnboardingError::Validation(
            "team name must be 1..=120 chars",
        ));
    }
    Ok(())
}

/// 团队档案列的写入体（认领与改档案共用）。
fn tenant_display_name(name: &str) -> String {
    name.trim().to_string()
}

/// 审计插入（SQL 单源：`pm_write::insert_tenant_audit`，批 A2 归并）。
#[allow(clippy::too_many_arguments)] // 审计插入行，列清单与 governance.audit_log 对应
async fn insert_tenant_audit(
    tx: &mut Transaction<'static, Postgres>,
    tenant_id: Uuid,
    actor: &AuditActor,
    action: &str,
    target_type: &str,
    target_id: Uuid,
    before: Option<Value>,
    after: Option<Value>,
) -> Result<(), sqlx::Error> {
    crate::pm_write::insert_tenant_audit(
        tx,
        tenant_id,
        actor,
        action,
        target_type,
        target_id,
        before,
        after,
    )
    .await
}

/// slug 唯一冲突（23505 on `uq_tenant_slug`）映射为稳定 409。
fn map_slug_conflict(err: sqlx::Error) -> TeamOnboardingError {
    if let sqlx::Error::Database(db) = &err {
        if db
            .constraint()
            .is_some_and(|c| c.contains("uq_tenant_slug"))
        {
            return TeamOnboardingError::Conflict("slug_already_taken");
        }
    }
    TeamOnboardingError::Db(err)
}

/// 同团队同邮箱 PENDING 唯一冲突映射。
fn map_pending_conflict(err: sqlx::Error) -> TeamOnboardingError {
    if let sqlx::Error::Database(db) = &err {
        if db
            .constraint()
            .is_some_and(|c| c.contains("uq_tenant_invitation_pending_email"))
        {
            return TeamOnboardingError::Conflict("pending_invitation_exists");
        }
    }
    TeamOnboardingError::Db(err)
}

// ─────────────────────────────────────────────────────────── 团队档案

/// 团队档案读（成员可见；跨团队由 handler 的 guard_team 收口）。
/// DEV-TASK-046：Team-wide 读面 = 可信交互人类 + owning Team 有效人类成员；
/// `scope` 必填（服务端推导）。非成员/机器通道一律 `None`（上层 404，
/// 不泄露 Team 存在性）。
pub async fn team_profile(
    pool: &PgPool,
    team_id: Uuid,
    principal_id: Uuid,
    scope: CallerScope,
) -> Result<Option<TeamProfile>, sqlx::Error> {
    if scope != CallerScope::TrustedHuman {
        return Ok(None);
    }
    let member: Option<bool> = sqlx::query_scalar(
        "SELECT EXISTS (              SELECT 1 FROM core.team_member tm              JOIN core.principal p ON p.id = tm.principal_id               AND p.kind = 'human' AND p.is_active               WHERE tm.team_id = $1 AND tm.principal_id = $2)",
    )
    .bind(team_id)
    .bind(principal_id)
    .fetch_one(pool)
    .await?;
    if !member.unwrap_or(false) {
        return Ok(None);
    }
    sqlx::query_as(
        "SELECT t.id, t.name, tn.slug, t.description            FROM core.team t            JOIN core.tenant tn ON tn.id = t.tenant_id           WHERE t.id = $1",
    )
    .bind(team_id)
    .fetch_optional(pool)
    .await
}

/// 认领建团（Q1/Q2）：锁 tenant 行 → 校验该租户尚无 Team → 建 Team + 首位
/// Owner 落行 + 激活，单事务。并发认领由行锁串行化，输家 409。
pub async fn create_team(
    pool: &PgPool,
    actor: &AuditActor,
    principal_id: Uuid,
    tenant_id: Uuid,
    req: CreateTeamRequest,
    scope: CallerScope,
) -> Result<TeamProfile, TeamOnboardingError> {
    // DEV-TASK-046：建团认领是 Team-wide bootstrap 操作——先于任何租户改写/
    // Team 行/member 行/审计拒绝机器/委托通道（scope 必填，服务端推导）。
    if scope != CallerScope::TrustedHuman {
        return Err(TeamOnboardingError::Forbidden(
            "team creation requires an interactive human session",
        ));
    }
    let name = req.name.trim();
    validate_team_name(name)?;
    if let Some(slug) = req.slug.as_deref() {
        if !slug.is_empty() && !valid_slug(slug) {
            return Err(TeamOnboardingError::Validation("invalid slug"));
        }
    }

    let mut tx = pool.begin().await?;
    // 行锁串行化并发认领（设计稿 §3.2「以 Team 行为锁定对象的事务方案」）。
    let locked: Option<(String,)> =
        sqlx::query_as("SELECT display_name FROM core.tenant WHERE id = $1 FOR UPDATE")
            .bind(tenant_id)
            .fetch_optional(&mut *tx)
            .await?;
    let Some(_) = locked else {
        return Err(TeamOnboardingError::NotFound);
    };

    // 认领前提：该租户尚无 Team 行（认领制一次成团；provision 预登记行
    // 不算已加入）。系统租户/已认领租户在此被拒绝。
    let existing: Option<Uuid> =
        sqlx::query_scalar("SELECT id FROM core.team WHERE tenant_id = $1 FOR UPDATE")
            .bind(tenant_id)
            .fetch_optional(&mut *tx)
            .await?;
    if existing.is_some() {
        return Err(TeamOnboardingError::Conflict("team_already_exists"));
    }

    let slug = req
        .slug
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    let description = req
        .description
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    let display_name = tenant_display_name(name);

    sqlx::query(
        "UPDATE core.tenant \
            SET display_name = $2, slug = $3, is_active = true, updated_at = now() \
          WHERE id = $1",
    )
    .bind(tenant_id)
    .bind(&display_name)
    .bind(&slug)
    .execute(&mut *tx)
    .await
    .map_err(map_slug_conflict)?;

    // 建 Team 行（Tenant → Team 1:N 的当前 1:1 实例）+ 创建者 = 首位
    // Team Owner（Q2 / DR-ORG-02：多 Owner 任命制）。
    let team_id: Uuid = sqlx::query_scalar(
        "INSERT INTO core.team (tenant_id, name, description) VALUES ($1, $2, $3) RETURNING id",
    )
    .bind(tenant_id)
    .bind(&display_name)
    .bind(&description)
    .fetch_one(&mut *tx)
    .await?;

    sqlx::query(
        "INSERT INTO core.team_member (team_id, principal_id, tenant_id, role, granted_by)          VALUES ($1, $2, $3, 'owner', $2)",
    )
    .bind(team_id)
    .bind(principal_id)
    .bind(tenant_id)
    .execute(&mut *tx)
    .await?;

    sqlx::query("UPDATE core.principal SET is_active = true WHERE id = $1")
        .bind(principal_id)
        .execute(&mut *tx)
        .await?;

    insert_tenant_audit(
        &mut tx,
        tenant_id,
        actor,
        "team.created",
        "team",
        team_id,
        None,
        Some(json!({ "name": display_name, "slug": slug, "owner": principal_id })),
    )
    .await?;

    tx.commit().await?;
    Ok(TeamProfile {
        id: team_id,
        name: display_name,
        slug,
        description,
    })
}

/// 修改团队资料（Team Owner；P4-ORG DR-ORG-02：Team 面无 admin 角色）。
pub async fn update_team_profile(
    pool: &PgPool,
    actor: &AuditActor,
    team_id: Uuid,
    req: UpdateTeamRequest,
    scope: CallerScope,
) -> Result<TeamProfile, TeamOnboardingError> {
    // DEV-TASK-046：Team-wide 资料变更拒绝机器/委托通道（先于任何写入/审计）。
    if scope != CallerScope::TrustedHuman {
        return Err(TeamOnboardingError::Forbidden(
            "team administration requires an interactive human session",
        ));
    }
    if let Some(name) = req.name.as_deref() {
        validate_team_name(name)?;
    }
    if let Some(slug) = req.slug.as_deref() {
        if !slug.is_empty() && !valid_slug(slug) {
            return Err(TeamOnboardingError::Validation("invalid slug"));
        }
    }

    let mut tx = pool.begin().await?;
    let current: Option<TeamProfile> = sqlx::query_as(
        "SELECT t.id, t.name, tn.slug, t.description FROM core.team t JOIN core.tenant tn ON tn.id = t.tenant_id WHERE t.id = $1 FOR UPDATE",
    )
    .bind(team_id)
    .fetch_optional(&mut *tx)
    .await?;
    let Some(current) = current else {
        return Err(TeamOnboardingError::NotFound);
    };
    let tenant_id: Uuid = sqlx::query_scalar("SELECT tenant_id FROM core.team WHERE id = $1")
        .bind(team_id)
        .fetch_one(&mut *tx)
        .await?;

    // 审计 before 快照先行（下方 unwrap_or 会移走 current 的字段）。
    let before = json!({
        "name": current.name,
        "slug": current.slug,
        "description": current.description
    });

    let name = req
        .name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .unwrap_or(current.name);
    let prev_slug = current.slug.clone();
    let slug = match req.slug.as_deref() {
        Some(s) if !s.trim().is_empty() => Some(s.trim().to_owned()),
        Some(_) => None, // 显式空串 = 清除 slug
        None => current.slug,
    };
    let description = match req.description.as_deref() {
        Some(s) if !s.trim().is_empty() => Some(s.trim().to_owned()),
        Some(_) => None,
        None => current.description,
    };

    sqlx::query(
        "UPDATE core.team SET name = $2, description = $3, updated_at = now() WHERE id = $1",
    )
    .bind(team_id)
    .bind(&name)
    .bind(&description)
    .execute(&mut *tx)
    .await?;
    if slug != prev_slug {
        sqlx::query("UPDATE core.tenant SET slug = $2, updated_at = now() WHERE id = $1")
            .bind(tenant_id)
            .bind(&slug)
            .execute(&mut *tx)
            .await
            .map_err(map_slug_conflict)?;
    }

    insert_tenant_audit(
        &mut tx,
        tenant_id,
        actor,
        "team.updated",
        "team",
        team_id,
        Some(before),
        Some(json!({ "name": name, "slug": slug, "description": description })),
    )
    .await?;

    tx.commit().await?;
    Ok(TeamProfile {
        id: team_id,
        name,
        slug,
        description,
    })
}

// ─────────────────────────────────────────────────────────── 邮箱邀请
/// 创建邮箱邀请（Team Owner；角色仅 member——Owner 只能经任命产生，DR-ORG-02）。
pub async fn create_invitation(
    pool: &PgPool,
    actor: &AuditActor,
    team_id: Uuid,
    req: CreateInvitationRequest,
    scope: CallerScope,
) -> Result<InvitationCreated, TeamOnboardingError> {
    // DEV-TASK-046：Team-wide onboarding 管理拒绝机器/委托通道。
    if scope != CallerScope::TrustedHuman {
        return Err(TeamOnboardingError::Forbidden(
            "team administration requires an interactive human session",
        ));
    }
    let email = req.email.trim().to_string();
    if !valid_email(&email) {
        return Err(TeamOnboardingError::Validation("invalid email"));
    }
    let role = req.role.trim().to_lowercase();
    if role != "member" {
        // Owner 只能经 PATCH role 任命产生（P4-ORG DR-ORG-02）。
        return Err(TeamOnboardingError::Validation(
            "invitation role must be member",
        ));
    }
    let email_normalized = normalize_email(&email);
    let expires_at = now() + chrono::Duration::from_std(DEFAULT_TTL).expect("static ttl");
    let token = generate_token()?;

    let mut tx = pool.begin().await?;
    // Team 锚：邀请挂 Team（0039 team_id），tenant_id 保留租户边界列。
    let tenant_id: Uuid = sqlx::query_scalar("SELECT tenant_id FROM core.team WHERE id = $1")
        .bind(team_id)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or(TeamOnboardingError::NotFound)?;
    let id: Uuid = sqlx::query_scalar(
        "INSERT INTO core.tenant_invitation \
             (tenant_id, team_id, email, email_normalized, role, token_hash, invited_by, expires_at) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8) \
         RETURNING id",
    )
    .bind(tenant_id)
    .bind(team_id)
    .bind(&email)
    .bind(&email_normalized)
    .bind(&role)
    .bind(hash_token(&token))
    .bind(actor.principal_id)
    .bind(expires_at)
    .fetch_one(&mut *tx)
    .await
    .map_err(map_pending_conflict)?;

    insert_tenant_audit(
        &mut tx,
        tenant_id,
        actor,
        "team_invitation.created",
        "tenant_invitation",
        id,
        None,
        Some(json!({ "email": email_normalized, "role": role, "expires_at": expires_at })),
    )
    .await?;
    tx.commit().await?;

    let accept_path = format!("{INVITATION_ACCEPT_PATH}?token={token}&type=invite");
    Ok(InvitationCreated {
        id,
        token,
        accept_path,
        expires_at,
    })
}

/// 邀请列表（owner/admin）。PENDING 过期显示 EXPIRED（计算态，惰性翻转
/// 只发生在 accept 命中时——列表是读面，不因查看而写）。
pub async fn list_invitations(
    pool: &PgPool,
    team_id: Uuid,
    scope: CallerScope,
) -> Result<Vec<InvitationRow>, sqlx::Error> {
    // DEV-TASK-046：管理列表面拒绝机器/委托通道（空集语义不泄露）。
    if scope != CallerScope::TrustedHuman {
        return Ok(Vec::new());
    }
    sqlx::query_as(
        "SELECT i.id, i.email, i.role, \
                CASE WHEN i.status = 'PENDING' AND i.expires_at < now() \
                     THEN 'EXPIRED' ELSE i.status END AS status, \
                i.invited_by, COALESCE(p.display_name, i.invited_by::text) AS invited_by_name, \
                i.expires_at, i.created_at, i.accepted_at \
           FROM core.tenant_invitation i \
           LEFT JOIN core.principal p ON p.id = i.invited_by \
          WHERE i.team_id = $1 \
          ORDER BY i.created_at DESC",
    )
    .bind(team_id)
    .fetch_all(pool)
    .await
}

/// 撤销邀请（Team Owner；仅 PENDING 可撤销，设计稿 §7 异常表）。
pub async fn revoke_invitation(
    pool: &PgPool,
    actor: &AuditActor,
    team_id: Uuid,
    invitation_id: Uuid,
    scope: CallerScope,
) -> Result<(), TeamOnboardingError> {
    // DEV-TASK-046：Team-wide onboarding 管理拒绝机器/委托通道。
    if scope != CallerScope::TrustedHuman {
        return Err(TeamOnboardingError::Forbidden(
            "team administration requires an interactive human session",
        ));
    }
    let mut tx = pool.begin().await?;
    let locked: Option<(String,)> = sqlx::query_as(
        "SELECT status FROM core.tenant_invitation \
          WHERE id = $1 AND team_id = $2 FOR UPDATE",
    )
    .bind(invitation_id)
    .bind(team_id)
    .fetch_optional(&mut *tx)
    .await?;
    let Some((status,)) = locked else {
        return Err(TeamOnboardingError::NotFound);
    };
    let tenant_id: Uuid = sqlx::query_scalar("SELECT tenant_id FROM core.team WHERE id = $1")
        .bind(team_id)
        .fetch_one(&mut *tx)
        .await?;
    if status != "PENDING" {
        return Err(TeamOnboardingError::Conflict("invitation_not_pending"));
    }
    sqlx::query(
        "UPDATE core.tenant_invitation SET status = 'REVOKED', revoked_at = now() \
          WHERE id = $1",
    )
    .bind(invitation_id)
    .execute(&mut *tx)
    .await?;
    insert_tenant_audit(
        &mut tx,
        tenant_id,
        actor,
        "team_invitation.revoked",
        "tenant_invitation",
        invitation_id,
        None,
        None,
    )
    .await?;
    tx.commit().await?;
    Ok(())
}

/// 邀请预览（按 token 哈希查；团队名/邀请人/角色/有效期，无任何密钥回显）。
/// 跨租户 caller 也可预览——token 本身即凭证，接受动作才做租户匹配。
pub async fn preview_invitation(
    pool: &PgPool,
    token: &str,
) -> Result<Option<InvitationPreview>, sqlx::Error> {
    type Row = Option<(
        String,
        Option<String>,
        String,
        Option<String>,
        String,
        DateTime<Utc>,
        String,
        String,
    )>;
    let row: Row = sqlx::query_as(
        "SELECT t.name, tn.slug, i.role, p.display_name, \
                    CASE WHEN i.status = 'PENDING' AND i.expires_at < now() \
                         THEN 'EXPIRED' ELSE i.status END AS status, \
                    i.expires_at, i.email_normalized, i.status \
               FROM core.tenant_invitation i \
               JOIN core.team t ON t.id = i.team_id \
               JOIN core.tenant tn ON tn.id = t.tenant_id \
               LEFT JOIN core.principal p ON p.id = i.invited_by \
              WHERE i.token_hash = $1",
    )
    .bind(hash_token(token))
    .fetch_optional(pool)
    .await?;
    let Some((team_name, team_slug, role, inviter_name, status, expires_at, email, raw_status)) =
        row
    else {
        return Ok(None);
    };
    let _ = raw_status;
    Ok(Some(InvitationPreview {
        team_name,
        team_slug,
        inviter_name: inviter_name.unwrap_or_else(|| "unknown".to_string()),
        role,
        expires_at,
        status,
        email,
    }))
}

/// 接受邮箱邀请（设计稿 §7.2）。幂等语义：已是 ACTIVE 成员 → 终结邀请并返回
/// already_member；重复接受同一张已 ACCEPTED 邀请 → AlreadyAccepted。
pub async fn accept_invitation(
    pool: &PgPool,
    actor: &AuditActor,
    principal_id: Uuid,
    caller_tenant_id: Uuid,
    req: AcceptInvitationRequest,
    scope: CallerScope,
) -> Result<AcceptOutcome, TeamOnboardingError> {
    // DEV-TASK-046：接受邀请是身份绑定的 Team 加入动作——仅可信交互人类；
    // 机器/委托通道在任何 token 解析/状态翻转/成员写入之前拒绝。
    if scope != CallerScope::TrustedHuman {
        return Err(TeamOnboardingError::Forbidden(
            "invitation acceptance requires an interactive human session",
        ));
    }
    let mut tx = pool.begin().await?;
    // 锁定即取全决策所需列：id/租户/角色/状态/有效期/规范化邮箱/邀请人。
    type Row = Option<(
        Uuid,
        Uuid,
        Uuid,
        String,
        String,
        DateTime<Utc>,
        String,
        Uuid,
    )>;
    let locked: Row = sqlx::query_as(
        "SELECT id, tenant_id, team_id, role, status, expires_at, email_normalized, invited_by \
               FROM core.tenant_invitation WHERE token_hash = $1 FOR UPDATE",
    )
    .bind(hash_token(&req.token))
    .fetch_optional(&mut *tx)
    .await?;
    let Some((
        invitation_id,
        tenant_id,
        team_id,
        role,
        status,
        expires_at,
        email_normalized,
        invited_by,
    )) = locked
    else {
        return Err(TeamOnboardingError::InvitationNotFound);
    };

    // 状态闸：REVOKED / ACCEPTED / PENDING 但过期（惰性翻转到 EXPIRED）。
    match status.as_str() {
        "REVOKED" => return Err(TeamOnboardingError::Revoked),
        "ACCEPTED" | "EXPIRED" => return Err(TeamOnboardingError::AlreadyAccepted),
        _ => {}
    }
    if expires_at <= now() {
        sqlx::query(
            "UPDATE core.tenant_invitation SET status = 'EXPIRED' \
              WHERE id = $1 AND status = 'PENDING'",
        )
        .bind(invitation_id)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        return Err(TeamOnboardingError::Expired);
    }

    // tid 绑定：接受只可能发生在 token 所在租户（V1 单团队现实，见模块头）。
    if tenant_id != caller_tenant_id {
        return Err(TeamOnboardingError::Forbidden("invitation_tenant_mismatch"));
    }
    let team_active: Option<bool> =
        sqlx::query_scalar("SELECT is_active FROM core.tenant WHERE id = $1")
            .bind(tenant_id)
            .fetch_optional(&mut *tx)
            .await?;
    if team_active != Some(true) {
        return Err(TeamOnboardingError::Forbidden("team_suspended"));
    }

    // email 尽力比对：客户端提交了才比对（JWT 无 email claim，V1 裁决）。
    if let Some(email) = req.email.as_deref() {
        let email = email.trim();
        if !email.is_empty() && normalize_email(email) != email_normalized {
            return Err(TeamOnboardingError::Forbidden("email_mismatch"));
        }
    }

    // 成员现状：ACTIVE 成员 → 幂等终结；否则激活 + 落被邀角色。
    let membership: Option<(String,)> = sqlx::query_as(
        "SELECT tm.role FROM core.team_member tm \
          JOIN core.principal p ON p.id = tm.principal_id \
          WHERE tm.team_id = $1 AND tm.principal_id = $2 AND p.is_active",
    )
    .bind(team_id)
    .bind(principal_id)
    .fetch_optional(&mut *tx)
    .await?;

    let team_name: String = sqlx::query_scalar("SELECT name FROM core.team WHERE id = $1")
        .bind(team_id)
        .fetch_one(&mut *tx)
        .await?;

    let outcome = if membership.is_some() {
        AcceptOutcome {
            outcome: "already_member",
            team_id,
            team_name,
            role,
        }
    } else {
        sqlx::query(
            "INSERT INTO core.team_member (team_id, principal_id, tenant_id, role, granted_by) \
             VALUES ($1, $2, $3, $4, $5)",
        )
        .bind(team_id)
        .bind(principal_id)
        .bind(tenant_id)
        .bind(&role)
        // granted_by = 邀请人（迁移 0019 列语义）。
        .bind(invited_by)
        .execute(&mut *tx)
        .await?;
        sqlx::query("UPDATE core.principal SET is_active = true WHERE id = $1")
            .bind(principal_id)
            .execute(&mut *tx)
            .await?;
        insert_tenant_audit(
            &mut tx,
            tenant_id,
            actor,
            "team_member.activated",
            "principal",
            principal_id,
            None,
            Some(json!({ "role": role, "via": "invitation" })),
        )
        .await?;
        AcceptOutcome {
            outcome: "joined",
            team_id,
            team_name,
            role,
        }
    };

    // 邀请单终结（含 already_member 分支——设计稿 §7.2「明确的终结处理」）。
    sqlx::query(
        "UPDATE core.tenant_invitation \
            SET status = 'ACCEPTED', accepted_principal_id = $2, accepted_at = now() \
          WHERE id = $1 AND status = 'PENDING'",
    )
    .bind(invitation_id)
    .bind(principal_id)
    .execute(&mut *tx)
    .await?;

    insert_tenant_audit(
        &mut tx,
        tenant_id,
        actor,
        "team_invitation.accepted",
        "tenant_invitation",
        invitation_id,
        None,
        Some(json!({ "principal_id": principal_id, "outcome": outcome.outcome, "role": outcome.role })),
    )
    .await?;

    tx.commit().await?;
    Ok(outcome)
}

// ─────────────────────────────────────────────────────────── 邀请链接

/// 创建邀请链接（owner/admin）。V1 链接只发 MEMBER（default_role 仅 'member'，
/// 禁止经链接产生 ADMIN/OWNER）；token 只存哈希，明文一次性返回。
pub async fn create_invitation_link(
    pool: &PgPool,
    actor: &AuditActor,
    team_id: Uuid,
    req: CreateLinkRequest,
    scope: CallerScope,
) -> Result<LinkCreated, TeamOnboardingError> {
    // DEV-TASK-046：Team-wide onboarding 管理拒绝机器/委托通道（先于任何写入）。
    if scope != CallerScope::TrustedHuman {
        return Err(TeamOnboardingError::Forbidden(
            "team administration requires an interactive human session",
        ));
    }
    let role = req
        .default_role
        .as_deref()
        .unwrap_or("member")
        .trim()
        .to_lowercase();
    if role != "member" {
        return Err(TeamOnboardingError::Validation(
            "link default role must be member",
        ));
    }
    if let Some(max_uses) = req.max_uses {
        if max_uses <= 0 {
            return Err(TeamOnboardingError::Validation("max_uses must be positive"));
        }
    }
    let expires_at = req
        .expires_at
        .unwrap_or_else(|| now() + chrono::Duration::from_std(DEFAULT_TTL).expect("static ttl"));
    if expires_at <= now() {
        return Err(TeamOnboardingError::Validation(
            "expires_at must be in the future",
        ));
    }
    let token = generate_token()?;

    let mut tx = pool.begin().await?;
    let tenant_id: Uuid = sqlx::query_scalar("SELECT tenant_id FROM core.team WHERE id = $1")
        .bind(team_id)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or(TeamOnboardingError::NotFound)?;
    let id: Uuid = sqlx::query_scalar(
        "INSERT INTO core.tenant_invitation_link \
             (tenant_id, team_id, token_hash, default_role, max_uses, expires_at, created_by) \
         VALUES ($1, $2, $3, $4, $5, $6, $7) RETURNING id",
    )
    .bind(tenant_id)
    .bind(team_id)
    .bind(hash_token(&token))
    .bind(&role)
    .bind(req.max_uses)
    .bind(expires_at)
    .bind(actor.principal_id)
    .fetch_one(&mut *tx)
    .await?;

    insert_tenant_audit(
        &mut tx,
        tenant_id,
        actor,
        "team_invitation_link.created",
        "tenant_invitation_link",
        id,
        None,
        Some(json!({ "default_role": role, "max_uses": req.max_uses, "expires_at": expires_at })),
    )
    .await?;
    tx.commit().await?;

    let accept_path = format!("{LINK_ACCEPT_PATH}?token={token}&type=link");
    Ok(LinkCreated {
        id,
        token,
        accept_path,
        expires_at,
    })
}

/// 链接列表（owner/admin）；ACTIVE 行按过期/余量给计算态。
pub async fn list_invitation_links(
    pool: &PgPool,
    team_id: Uuid,
    scope: CallerScope,
) -> Result<Vec<InvitationLinkRow>, sqlx::Error> {
    // DEV-TASK-046：管理列表面拒绝机器/委托通道（空集语义不泄露）。
    if scope != CallerScope::TrustedHuman {
        return Ok(Vec::new());
    }
    sqlx::query_as(
        "SELECT l.id, l.default_role, \
                CASE WHEN l.status = 'ACTIVE' AND l.expires_at < now() THEN 'EXPIRED' \
                     WHEN l.status = 'ACTIVE' AND l.max_uses IS NOT NULL \
                          AND l.used_count >= l.max_uses THEN 'EXHAUSTED' \
                     ELSE l.status END AS status, \
                l.max_uses, l.used_count, l.expires_at, l.created_at \
           FROM core.tenant_invitation_link l \
          WHERE l.team_id = $1 \
          ORDER BY l.created_at DESC",
    )
    .bind(team_id)
    .fetch_all(pool)
    .await
}

/// 撤销链接（owner/admin；仅 ACTIVE 可撤销）。
pub async fn revoke_invitation_link(
    pool: &PgPool,
    actor: &AuditActor,
    team_id: Uuid,
    link_id: Uuid,
    scope: CallerScope,
) -> Result<(), TeamOnboardingError> {
    // DEV-TASK-046：Team-wide onboarding 管理拒绝机器/委托通道。
    if scope != CallerScope::TrustedHuman {
        return Err(TeamOnboardingError::Forbidden(
            "team administration requires an interactive human session",
        ));
    }
    let mut tx = pool.begin().await?;
    let locked: Option<(String,)> = sqlx::query_as(
        "SELECT status FROM core.tenant_invitation_link \
          WHERE id = $1 AND team_id = $2 FOR UPDATE",
    )
    .bind(link_id)
    .bind(team_id)
    .fetch_optional(&mut *tx)
    .await?;
    let Some((status,)) = locked else {
        return Err(TeamOnboardingError::NotFound);
    };
    let tenant_id: Uuid = sqlx::query_scalar("SELECT tenant_id FROM core.team WHERE id = $1")
        .bind(team_id)
        .fetch_one(&mut *tx)
        .await?;
    if status != "ACTIVE" {
        return Err(TeamOnboardingError::Conflict("link_not_active"));
    }
    sqlx::query(
        "UPDATE core.tenant_invitation_link SET status = 'REVOKED', revoked_at = now() \
          WHERE id = $1",
    )
    .bind(link_id)
    .execute(&mut *tx)
    .await?;
    insert_tenant_audit(
        &mut tx,
        tenant_id,
        actor,
        "team_invitation_link.revoked",
        "tenant_invitation_link",
        link_id,
        None,
        None,
    )
    .await?;
    tx.commit().await?;
    Ok(())
}

/// 链接预览（token 即凭证；含剩余次数，供接受页展示用量）。
pub async fn preview_invitation_link(
    pool: &PgPool,
    token: &str,
) -> Result<Option<LinkPreview>, sqlx::Error> {
    type Row = Option<(String, String, Option<i32>, i32, DateTime<Utc>, String)>;
    let row: Row = sqlx::query_as(
        "SELECT t.name, l.default_role, l.max_uses, l.used_count, l.expires_at, l.status \
           FROM core.tenant_invitation_link l \
           JOIN core.team t ON t.id = l.team_id \
          WHERE l.token_hash = $1",
    )
    .bind(hash_token(token))
    .fetch_optional(pool)
    .await?;
    let Some((team_name, default_role, max_uses, used_count, expires_at, status)) = row else {
        return Ok(None);
    };
    let status = if status == "ACTIVE" && expires_at <= now() {
        "EXPIRED".to_string()
    } else if status == "ACTIVE" && max_uses.is_some_and(|m| used_count >= m) {
        "EXHAUSTED".to_string()
    } else {
        status
    };
    let remaining_uses = max_uses.map(|m| (m - used_count).max(0) as i64);
    Ok(Some(LinkPreview {
        team_name,
        default_role,
        expires_at,
        status,
        remaining_uses,
    }))
}

/// 接受邀请链接（设计稿 §7.3）。幂等：同用户重复提交不重复计数
/// （UNIQUE(link_id, principal_id) + 已是成员直接 already_member）；
/// 并发争最后一个名额由链接行 FOR UPDATE 串行化，只赢一个。
pub async fn accept_invitation_link(
    pool: &PgPool,
    actor: &AuditActor,
    principal_id: Uuid,
    caller_tenant_id: Uuid,
    token: &str,
    scope: CallerScope,
) -> Result<AcceptOutcome, TeamOnboardingError> {
    // DEV-TASK-046：同 accept_invitation——身份绑定加入动作，机器通道先行拒绝。
    if scope != CallerScope::TrustedHuman {
        return Err(TeamOnboardingError::Forbidden(
            "invitation acceptance requires an interactive human session",
        ));
    }
    let mut tx = pool.begin().await?;
    type Row = Option<(
        Uuid,
        Uuid,
        Uuid,
        String,
        String,
        Option<i32>,
        i32,
        DateTime<Utc>,
    )>;
    let locked: Row = sqlx::query_as(
        "SELECT id, tenant_id, team_id, default_role, status, max_uses, used_count, expires_at \
               FROM core.tenant_invitation_link WHERE token_hash = $1 FOR UPDATE",
    )
    .bind(hash_token(token))
    .fetch_optional(&mut *tx)
    .await?;
    let Some((link_id, tenant_id, team_id, default_role, status, max_uses, used_count, expires_at)) =
        locked
    else {
        return Err(TeamOnboardingError::InvitationNotFound);
    };

    // 状态闸（死 token 先拒）：REVOKED / 过期（惰性翻转）。EXHAUSTED 的判定
    // 延后到成员检查之后——已是成员的重复提交是幂等 already_member，不因
    // 名额耗尽而变 error（UNIQUE(link_id, principal_id) 已有领用记录）。
    if status.as_str() == "REVOKED" {
        return Err(TeamOnboardingError::Revoked);
    }
    if expires_at <= now() {
        sqlx::query(
            "UPDATE core.tenant_invitation_link SET status = 'EXPIRED' \
              WHERE id = $1 AND status = 'ACTIVE'",
        )
        .bind(link_id)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        return Err(TeamOnboardingError::Expired);
    }

    // tid 绑定与租户活性（与邮箱邀请同一口径）。
    if tenant_id != caller_tenant_id {
        return Err(TeamOnboardingError::Forbidden("invitation_tenant_mismatch"));
    }
    let team_active: Option<bool> =
        sqlx::query_scalar("SELECT is_active FROM core.tenant WHERE id = $1")
            .bind(tenant_id)
            .fetch_optional(&mut *tx)
            .await?;
    if team_active != Some(true) {
        return Err(TeamOnboardingError::Forbidden("team_suspended"));
    }

    let membership: Option<(String,)> = sqlx::query_as(
        "SELECT tm.role FROM core.team_member tm \
          JOIN core.principal p ON p.id = tm.principal_id \
          WHERE tm.team_id = $1 AND tm.principal_id = $2 AND p.is_active",
    )
    .bind(team_id)
    .bind(principal_id)
    .fetch_optional(&mut *tx)
    .await?;

    let team_name: String = sqlx::query_scalar("SELECT name FROM core.team WHERE id = $1")
        .bind(team_id)
        .fetch_one(&mut *tx)
        .await?;

    let outcome = if membership.is_some() {
        // 已加入：记录领用（幂等）但不消耗名额。
        sqlx::query(
            "INSERT INTO core.tenant_invitation_link_redemption \
                 (tenant_id, link_id, principal_id) VALUES ($1, $2, $3) \
             ON CONFLICT (link_id, principal_id) DO NOTHING",
        )
        .bind(tenant_id)
        .bind(link_id)
        .bind(principal_id)
        .execute(&mut *tx)
        .await?;
        AcceptOutcome {
            outcome: "already_member",
            team_id,
            team_name,
            role: default_role,
        }
    } else {
        // 名额闸：仅对尚未加入的用户生效（行锁内判定 + 触顶翻 EXHAUSTED）。
        if status == "EXHAUSTED" || max_uses.is_some_and(|m| used_count >= m) {
            sqlx::query(
                "UPDATE core.tenant_invitation_link SET status = 'EXHAUSTED' \
                  WHERE id = $1 AND status = 'ACTIVE'",
            )
            .bind(link_id)
            .execute(&mut *tx)
            .await?;
            tx.commit().await?;
            return Err(TeamOnboardingError::Exhausted);
        }
        sqlx::query(
            "INSERT INTO core.team_member (team_id, principal_id, tenant_id, role, granted_by) \
             VALUES ($1, $2, $3, $4, $5)",
        )
        .bind(team_id)
        .bind(principal_id)
        .bind(tenant_id)
        .bind(&default_role)
        .bind(actor.principal_id) // 链接无邀请人主体，granted_by 记领用人
        .execute(&mut *tx)
        .await?;
        sqlx::query("UPDATE core.principal SET is_active = true WHERE id = $1")
            .bind(principal_id)
            .execute(&mut *tx)
            .await?;
        sqlx::query(
            "INSERT INTO core.tenant_invitation_link_redemption \
                 (tenant_id, link_id, principal_id) VALUES ($1, $2, $3)",
        )
        .bind(tenant_id)
        .bind(link_id)
        .bind(principal_id)
        .execute(&mut *tx)
        .await?;
        // 余量消耗：行锁内 +1，触顶翻 EXHAUSTED。
        let new_count = used_count + 1;
        let new_status = if max_uses.is_some_and(|m| new_count >= m) {
            "EXHAUSTED"
        } else {
            "ACTIVE"
        };
        sqlx::query(
            "UPDATE core.tenant_invitation_link SET used_count = $2, status = $3 WHERE id = $1",
        )
        .bind(link_id)
        .bind(new_count)
        .bind(new_status)
        .execute(&mut *tx)
        .await?;
        insert_tenant_audit(
            &mut tx,
            tenant_id,
            actor,
            "team_member.activated",
            "principal",
            principal_id,
            None,
            Some(json!({ "role": default_role, "via": "invitation_link" })),
        )
        .await?;
        AcceptOutcome {
            outcome: "joined",
            team_id,
            team_name,
            role: default_role,
        }
    };

    insert_tenant_audit(
        &mut tx,
        tenant_id,
        actor,
        "team_invitation_link.redeemed",
        "tenant_invitation_link",
        link_id,
        None,
        Some(json!({ "principal_id": principal_id, "outcome": outcome.outcome })),
    )
    .await?;

    tx.commit().await?;
    Ok(outcome)
}

// ─────────────────────────────────────────────────────── 申请-审批制（DEV-TASK-156）

/// 申请留言长度上限（契约 §2「可选长度限」；trim 后空串按无留言落 NULL）。
pub const MAX_APPLICATION_MESSAGE: usize = 500;

/// 申请单投影（Owner 列表 / 申请人 mine 双面共用）。
#[derive(Debug, Clone, Serialize, sqlx::FromRow)]
pub struct ApplicationRow {
    pub id: Uuid,
    pub team_id: Uuid,
    pub team_name: String,
    pub principal_id: Uuid,
    pub applicant_name: String,
    pub status: String,
    pub message: Option<String>,
    pub decided_by: Option<Uuid>,
    pub decided_at: Option<DateTime<Utc>>,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, serde::Deserialize)]
pub struct ApplyRequest {
    /// 申请留言（可选；≤500 字符）。
    #[serde(default)]
    pub message: Option<String>,
}

/// 批准结果：镜像邀请 accept 的幂等语义——批准时申请人已因其他路径（如
/// 邀请）成为 active 成员，则不重复建关系（outcome="already_member"），
/// 申请单仍终结为 approved。
#[derive(Debug, Clone, Serialize)]
pub struct DecisionOutcome {
    pub outcome: &'static str, // "joined" | "already_member"
    pub application_id: Uuid,
    pub team_id: Uuid,
    pub principal_id: Uuid,
    pub team_name: String,
    pub role: &'static str,
}

/// 申请单行读取（GET 投影 SQL 单源；Owner 列表与 mine 共用列清单）。
const APPLICATION_SELECT: &str = "SELECT a.id, a.team_id, t.name AS team_name, a.principal_id, \
       p.display_name AS applicant_name, a.status, a.message, a.decided_by, a.decided_at, a.created_at \
       FROM core.team_application a \
       JOIN core.team t ON t.id = a.team_id \
       JOIN core.principal p ON p.id = a.principal_id";

/// 提交申请（V1 一租户一团：服务端解析 caller 租户的团队，无 team 发现问题）。
///
/// 守卫：仅可信交互人类（身份绑定的自助动作，DEV-TASK-046 同族）。
/// 错误分型：租户无团队 → `no_team_to_apply`（404 诚实「无可申请团队」）；
/// 已是 active 成员 → 409 `already_member`；重复 pending → 409
/// `application_already_pending`（应用层预检 + 部分唯一索引双闸，
/// `uq_team_application_pending` 冲突映射，map_pending_conflict 同族）。
pub async fn submit_application(
    pool: &PgPool,
    actor: &AuditActor,
    principal_id: Uuid,
    tenant_id: Uuid,
    req: ApplyRequest,
    scope: CallerScope,
) -> Result<ApplicationRow, TeamOnboardingError> {
    if scope != CallerScope::TrustedHuman {
        return Err(TeamOnboardingError::Forbidden(
            "team application requires an interactive human session",
        ));
    }
    let mut tx = pool.begin().await?;

    // V1 一租户一团：目标团队无歧义；无团队行 = 无可申请团队（404 引导建队）。
    let team_id: Uuid = sqlx::query_scalar(
        "SELECT id FROM core.team WHERE tenant_id = $1 ORDER BY created_at, id LIMIT 1",
    )
    .bind(tenant_id)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or(TeamOnboardingError::NoTeamToApply)?;

    // 租户休眠不可入队（accept 同款 team_suspended 口径）。
    let tenant_active: Option<bool> =
        sqlx::query_scalar("SELECT is_active FROM core.tenant WHERE id = $1")
            .bind(tenant_id)
            .fetch_optional(&mut *tx)
            .await?;
    if tenant_active != Some(true) {
        return Err(TeamOnboardingError::Forbidden("team_suspended"));
    }

    // 已是 active 成员无需申请（accept 幂等分支同谓词）。
    let membership: Option<(String,)> = sqlx::query_as(
        "SELECT tm.role FROM core.team_member tm \
          JOIN core.principal p ON p.id = tm.principal_id \
          WHERE tm.team_id = $1 AND tm.principal_id = $2 AND p.is_active",
    )
    .bind(team_id)
    .bind(principal_id)
    .fetch_optional(&mut *tx)
    .await?;
    if membership.is_some() {
        return Err(TeamOnboardingError::Conflict("already_member"));
    }

    // 留言规范化：trim；空 → NULL；超限 → 400。
    let message = req
        .message
        .as_deref()
        .map(str::trim)
        .filter(|m| !m.is_empty())
        .map(str::to_string);
    if message
        .as_deref()
        .is_some_and(|m| m.chars().count() > MAX_APPLICATION_MESSAGE)
    {
        return Err(TeamOnboardingError::Validation(
            "message must be at most 500 chars",
        ));
    }

    sqlx::query(
        "INSERT INTO core.team_application (team_id, principal_id, message) \
         VALUES ($1, $2, $3)",
    )
    .bind(team_id)
    .bind(principal_id)
    .bind(&message)
    // 并发重复 pending 由 uq_team_application_pending 兜底 → 409。
    .execute(&mut *tx)
    .await
    .map_err(map_application_pending_conflict)?;

    let row: ApplicationRow = sqlx::query_as(&format!(
        "{APPLICATION_SELECT} WHERE a.team_id = $1 AND a.principal_id = $2 \
         AND a.status = 'pending' ORDER BY a.created_at DESC LIMIT 1"
    ))
    .bind(team_id)
    .bind(principal_id)
    .fetch_one(&mut *tx)
    .await?;

    insert_tenant_audit(
        &mut tx,
        tenant_id,
        actor,
        "team_application.submitted",
        "team_application",
        row.id,
        None,
        Some(json!({
            "team_id": team_id,
            "principal_id": principal_id,
            "has_message": message.is_some()
        })),
    )
    .await?;

    tx.commit().await?;
    Ok(row)
}

/// 同团队同主体 pending 唯一冲突映射（23505 on `uq_team_application_pending`）。
fn map_application_pending_conflict(err: sqlx::Error) -> TeamOnboardingError {
    if let sqlx::Error::Database(db) = &err {
        if db
            .constraint()
            .is_some_and(|c| c.contains("uq_team_application_pending"))
        {
            return TeamOnboardingError::Conflict("application_already_pending");
        }
    }
    TeamOnboardingError::Db(err)
}

/// Owner 列申请单：pending 优先，其余按时间倒序（简单态，截 100 条）。
pub async fn list_team_applications(
    pool: &PgPool,
    team_id: Uuid,
    scope: CallerScope,
) -> Result<Vec<ApplicationRow>, TeamOnboardingError> {
    if scope != CallerScope::TrustedHuman {
        return Err(TeamOnboardingError::Forbidden(
            "application review requires an interactive human session",
        ));
    }
    let rows: Vec<ApplicationRow> = sqlx::query_as(&format!(
        "{APPLICATION_SELECT} WHERE a.team_id = $1 \
         ORDER BY (a.status = 'pending') DESC, a.created_at DESC LIMIT 100"
    ))
    .bind(team_id)
    .fetch_all(pool)
    .await?;
    Ok(rows)
}

/// Owner 决断（approve/reject 共用锁读；调用方 handler 已做 guard_team +
/// Owner 闸）。锁序：先锁 team 行（与 team_members::run_change 同锚串行化
/// 本 Team 的成员变更）→ 再锁申请单行。跨 team 的申请 id 按不存在处理
/// （404 不泄露；team_id 绑定在 WHERE 里）。
async fn lock_application(
    tx: &mut Transaction<'static, Postgres>,
    team_id: Uuid,
    application_id: Uuid,
) -> Result<(Uuid, Uuid, String), TeamOnboardingError> {
    let (tenant_id, _team_name): (Uuid, String) =
        sqlx::query_as("SELECT tenant_id, name FROM core.team WHERE id = $1 FOR UPDATE")
            .bind(team_id)
            .fetch_optional(&mut **tx)
            .await?
            .ok_or(TeamOnboardingError::NotFound)?;
    let row: (Uuid, String) = sqlx::query_as(
        "SELECT principal_id, status FROM core.team_application \
          WHERE id = $1 AND team_id = $2 FOR UPDATE",
    )
    .bind(application_id)
    .bind(team_id)
    .fetch_optional(&mut **tx)
    .await?
    .ok_or(TeamOnboardingError::ApplicationNotFound)?;
    Ok((tenant_id, row.0, row.1))
}

/// Owner 批准 → 单事务：申请单 approved + INSERT team_member(role=member,
/// granted_by=owner) + principal 激活（镜像邀请 accept 行为，含审计）+ 审计
/// team_application.approved。新成员恒 member（末位 Owner 规则无涉）。
pub async fn approve_application(
    pool: &PgPool,
    actor: &AuditActor,
    owner_principal_id: Uuid,
    team_id: Uuid,
    application_id: Uuid,
    scope: CallerScope,
) -> Result<DecisionOutcome, TeamOnboardingError> {
    if scope != CallerScope::TrustedHuman {
        return Err(TeamOnboardingError::Forbidden(
            "application review requires an interactive human session",
        ));
    }
    let mut tx = pool.begin().await?;
    let (tenant_id, applicant, status) = lock_application(&mut tx, team_id, application_id).await?;
    if status != "pending" {
        return Err(TeamOnboardingError::Conflict("application_already_decided"));
    }
    // 租户休眠不可入队（accept 同款）。
    let tenant_active: Option<bool> =
        sqlx::query_scalar("SELECT is_active FROM core.tenant WHERE id = $1")
            .bind(tenant_id)
            .fetch_optional(&mut *tx)
            .await?;
    if tenant_active != Some(true) {
        return Err(TeamOnboardingError::Forbidden("team_suspended"));
    }

    let team_name: String = sqlx::query_scalar("SELECT name FROM core.team WHERE id = $1")
        .bind(team_id)
        .fetch_one(&mut *tx)
        .await?;

    // 成员现状：已 active（如期间经邀请加入）→ 幂等终结，不重复建关系。
    let membership: Option<(String,)> = sqlx::query_as(
        "SELECT tm.role FROM core.team_member tm \
          JOIN core.principal p ON p.id = tm.principal_id \
          WHERE tm.team_id = $1 AND tm.principal_id = $2 AND p.is_active",
    )
    .bind(team_id)
    .bind(applicant)
    .fetch_optional(&mut *tx)
    .await?;

    let outcome = if membership.is_some() {
        DecisionOutcome {
            outcome: "already_member",
            application_id,
            team_id,
            principal_id: applicant,
            team_name,
            role: "member",
        }
    } else {
        sqlx::query(
            "INSERT INTO core.team_member (team_id, principal_id, tenant_id, role, granted_by) \
             VALUES ($1, $2, $3, 'member', $4)",
        )
        .bind(team_id)
        .bind(applicant)
        .bind(tenant_id)
        // granted_by = 批准的 Owner（迁移 0038 列语义，镜像邀请 accept）。
        .bind(owner_principal_id)
        .execute(&mut *tx)
        .await?;
        sqlx::query("UPDATE core.principal SET is_active = true WHERE id = $1")
            .bind(applicant)
            .execute(&mut *tx)
            .await?;
        insert_tenant_audit(
            &mut tx,
            tenant_id,
            actor,
            "team_member.activated",
            "principal",
            applicant,
            None,
            Some(json!({ "role": "member", "via": "application" })),
        )
        .await?;
        DecisionOutcome {
            outcome: "joined",
            application_id,
            team_id,
            principal_id: applicant,
            team_name,
            role: "member",
        }
    };

    sqlx::query(
        "UPDATE core.team_application \
            SET status = 'approved', decided_by = $2, decided_at = now(), updated_at = now() \
          WHERE id = $1 AND status = 'pending'",
    )
    .bind(application_id)
    .bind(owner_principal_id)
    .execute(&mut *tx)
    .await?;

    insert_tenant_audit(
        &mut tx,
        tenant_id,
        actor,
        "team_application.approved",
        "team_application",
        application_id,
        None,
        Some(json!({
            "principal_id": applicant,
            "outcome": outcome.outcome,
            "granted_by": owner_principal_id
        })),
    )
    .await?;

    tx.commit().await?;
    Ok(outcome)
}

/// Owner 拒绝 → rejected（decided_by/decided_at 留痕 + 审计）。拒绝后申请人
/// 可重新提交（旧行已非 pending，部分唯一索引不阻断新行）。
pub async fn reject_application(
    pool: &PgPool,
    actor: &AuditActor,
    owner_principal_id: Uuid,
    team_id: Uuid,
    application_id: Uuid,
    scope: CallerScope,
) -> Result<(), TeamOnboardingError> {
    if scope != CallerScope::TrustedHuman {
        return Err(TeamOnboardingError::Forbidden(
            "application review requires an interactive human session",
        ));
    }
    let mut tx = pool.begin().await?;
    let (tenant_id, applicant, status) = lock_application(&mut tx, team_id, application_id).await?;
    if status != "pending" {
        return Err(TeamOnboardingError::Conflict("application_already_decided"));
    }

    sqlx::query(
        "UPDATE core.team_application \
            SET status = 'rejected', decided_by = $2, decided_at = now(), updated_at = now() \
          WHERE id = $1 AND status = 'pending'",
    )
    .bind(application_id)
    .bind(owner_principal_id)
    .execute(&mut *tx)
    .await?;

    insert_tenant_audit(
        &mut tx,
        tenant_id,
        actor,
        "team_application.rejected",
        "team_application",
        application_id,
        None,
        Some(json!({ "principal_id": applicant, "decided_by": owner_principal_id })),
    )
    .await?;

    tx.commit().await?;
    Ok(())
}

/// 申请人撤回自己的 pending 申请（自助；非本人/不存在 → 404 不泄露；
/// 非 pending → 409 application_already_decided）。撤回是申请人动作，
/// 不落 decided_*（decided_* 语义 = Owner 决断）。
pub async fn withdraw_application(
    pool: &PgPool,
    actor: &AuditActor,
    principal_id: Uuid,
    application_id: Uuid,
    scope: CallerScope,
) -> Result<(), TeamOnboardingError> {
    if scope != CallerScope::TrustedHuman {
        return Err(TeamOnboardingError::Forbidden(
            "application withdrawal requires an interactive human session",
        ));
    }
    let mut tx = pool.begin().await?;
    let (applicant, status, tenant_id): (Uuid, String, Uuid) = sqlx::query_as(
        "SELECT a.principal_id, a.status, t.tenant_id \
           FROM core.team_application a \
           JOIN core.team t ON t.id = a.team_id \
          WHERE a.id = $1 FOR UPDATE OF a",
    )
    .bind(application_id)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or(TeamOnboardingError::ApplicationNotFound)?;
    if applicant != principal_id {
        return Err(TeamOnboardingError::ApplicationNotFound);
    }
    if status != "pending" {
        return Err(TeamOnboardingError::Conflict("application_already_decided"));
    }

    sqlx::query(
        "UPDATE core.team_application \
            SET status = 'withdrawn', updated_at = now() \
          WHERE id = $1 AND principal_id = $2 AND status = 'pending'",
    )
    .bind(application_id)
    .bind(principal_id)
    .execute(&mut *tx)
    .await?;

    insert_tenant_audit(
        &mut tx,
        tenant_id,
        actor,
        "team_application.withdrawn",
        "team_application",
        application_id,
        None,
        Some(json!({ "principal_id": principal_id })),
    )
    .await?;

    tx.commit().await?;
    Ok(())
}

/// 申请人查自己的申请状态（前端 /join 状态态数据源；时间倒序截 50 条）。
pub async fn my_applications(
    pool: &PgPool,
    principal_id: Uuid,
    scope: CallerScope,
) -> Result<Vec<ApplicationRow>, TeamOnboardingError> {
    if scope != CallerScope::TrustedHuman {
        return Err(TeamOnboardingError::Forbidden(
            "application status requires an interactive human session",
        ));
    }
    let rows: Vec<ApplicationRow> = sqlx::query_as(&format!(
        "{APPLICATION_SELECT} WHERE a.principal_id = $1 \
         ORDER BY a.created_at DESC LIMIT 50"
    ))
    .bind(principal_id)
    .fetch_all(pool)
    .await?;
    Ok(rows)
}
