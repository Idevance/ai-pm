//! Project 成员授权（S01-W13，`docs/ai-pm-s01-project-member-authorization-v1.md`）。
//!
//! `core.project_member` 此前**只读**——除 bootstrap 外全仓零写入路径，
//! 人类无法被授予或撤销项目访问。本模块补齐写侧，并修掉「租户撤权不级联」
//! 的越权洞：移除 `core.tenant_member` 行后，该人此前仍是各项目的
//! `core.project_member`，仍可访问（`require_project_member` 只查后者）。
//!
//! 三条硬规则：
//!
//! 1. **授权主体永远是真人**——`core.principal.kind='human'`；Agent 职能行
//!    （`ai_pm` / `architect` / `developer` / `tester`）由 bootstrap 独占维护。
//! 2. **锁序固定** `core.team → core.tenant → core.project → core.project_member`，
//!    Team 成员移除同样先锁 `core.team`，避免级联撤权与项目授权形成死锁；
//!    不碰 run/task 行（与 I1 的 `project → run → task` 无环）。
//! 3. **审计与写入同事务**——审计写失败即整体回滚。

use sqlx::{PgConnection, PgPool, Postgres, Row, Transaction};
use uuid::Uuid;

use pm_domain::ProjectMemberRole;

use crate::actor::AuditActor;
use crate::authz::CallerScope;
use crate::pm_write::append_audit;

/// Project 成员授权失败。
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ProjectMemberError {
    /// 目标不存在或对调用人不可见（上层映射 404，不泄露存在性）。
    #[error("not found: {0}")]
    NotFound(&'static str),
    /// 调用人不是该项目的管理者。
    #[error("forbidden: {0}")]
    Forbidden(&'static str),
    /// 业务冲突。
    #[error("{code}: {message}")]
    Conflict {
        code: &'static str,
        message: &'static str,
    },
    /// 数据库错误。
    #[error("database error: {0}")]
    Db(String),
}

/// 一次成员变更操作。
#[derive(Debug, Clone, Copy)]
pub enum MemberOp {
    /// 授予项目成员（角色固定 `member`；`owner` 只能走所有权转移）。
    Grant { principal_id: Uuid },
    /// 撤销项目成员。
    Revoke { principal_id: Uuid },
    /// 转移项目所有权。
    TransferOwner { new_owner: Uuid },
}

impl MemberOp {
    /// 操作对象 principal（授予 / 撤销的目标，或所有权转移的新 owner）。
    pub fn target(self) -> Uuid {
        match self {
            Self::Grant { principal_id } | Self::Revoke { principal_id } => principal_id,
            Self::TransferOwner { new_owner } => new_owner,
        }
    }
}

/// 一次成员变更的结果。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MemberChangeOutcome {
    /// 操作对象 principal。
    pub principal_id: Uuid,
    /// 变更后的角色（撤销时为 `None`）。
    pub role: Option<ProjectMemberRole>,
    /// 是否为撤销。
    pub revoked: bool,
    /// 所有权转移的原 owner。
    pub previous_owner: Option<Uuid>,
}

/// 项目成员行（列表视图）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MemberRow {
    pub principal_id: Uuid,
    pub display_name: String,
    /// `core.project_member.role` 原值——可能是真人角色，也可能是 Agent 职能值。
    pub role: String,
    /// `core.principal.kind`：`human` / `dev_agent` / `ai_pm` / `service`。
    pub kind: String,
    pub is_active: bool,
}

/// 列项目成员（含 Agent 职能行；调用方按 `kind` 区分）。
pub async fn list_members(
    pool: &PgPool,
    tenant_id: Uuid,
    project_id: Uuid,
) -> Result<Vec<MemberRow>, ProjectMemberError> {
    let rows = sqlx::query(
        "SELECT m.principal_id, p.display_name, m.role, p.kind, p.is_active \
           FROM core.project_member m \
           JOIN core.principal p ON p.id = m.principal_id \
          WHERE m.tenant_id = $1 AND m.project_id = $2 \
          ORDER BY CASE m.role WHEN 'owner' THEN 0 ELSE 1 END, p.display_name",
    )
    .bind(tenant_id)
    .bind(project_id)
    .fetch_all(pool)
    .await
    .map_err(|e| ProjectMemberError::Db(e.to_string()))?;

    Ok(rows
        .into_iter()
        .map(|r| MemberRow {
            principal_id: r.get("principal_id"),
            display_name: r.get("display_name"),
            role: r.get("role"),
            kind: r.get("kind"),
            is_active: r.get("is_active"),
        })
        .collect())
}

/// 执行一次成员变更（单事务：Team → tenant → project → project_member 锁 → 校验 → 写 → 审计）。
pub async fn apply_member_change(
    pool: &PgPool,
    actor: &AuditActor,
    tenant_id: Uuid,
    project_id: Uuid,
    op: MemberOp,
) -> Result<MemberChangeOutcome, ProjectMemberError> {
    let mut tx = pool.begin().await.map_err(db_err)?;

    // 保持 Grant 的既有错误优先级：principal 不存在 / Agent 身份错误
    // 必须先于租户成员资格检查返回。Agent 即使不是 Team 成员，也应得到
    // AGENT_PRINCIPAL，而不是被 Team-first 锁定逻辑遮蔽为 NOT_TENANT_MEMBER。
    if matches!(op, MemberOp::Grant { .. }) {
        let kind: Option<String> =
            sqlx::query_scalar("SELECT kind FROM core.principal WHERE id = $1")
                .bind(op.target())
                .fetch_optional(&mut *tx)
                .await
                .map_err(db_err)?;
        let kind = kind.ok_or(ProjectMemberError::NotFound("principal not found"))?;
        if kind != "human" {
            return Err(ProjectMemberError::Conflict {
                code: "AGENT_PRINCIPAL",
                message: "only human principals can be granted project membership",
            });
        }
    }

    // 1) 先锁目标所属 Team 行。Team 成员移除也以该行为第一把锁，
    //    随后才会级联删除 project_member 并写 tenant_audit_log。
    //    必须先于 tenant 锁，否则会形成：
    //      Grant: tenant → project → team
    //      Remove: team → project_member → tenant(FK/audit)
    //    的锁环（PostgreSQL deadlock）。Team 行锁保证授权资格检查与移除互斥。
    let team_ids: Vec<Uuid> = sqlx::query_scalar(
        "SELECT t.id FROM core.team t \
         WHERE t.tenant_id = $1 \
           AND EXISTS (SELECT 1 FROM core.team_member tm \
                        WHERE tm.team_id = t.id AND tm.principal_id = $2) \
         ORDER BY t.id FOR UPDATE",
    )
    .bind(tenant_id)
    .bind(op.target())
    .fetch_all(&mut *tx)
    .await
    .map_err(db_err)?;
    if team_ids.is_empty() {
        return Err(ProjectMemberError::Conflict {
            code: "NOT_TENANT_MEMBER",
            message: "principal is not a member of this tenant",
        });
    }
    // FOR UPDATE 等待期间，移除事务可能已经删除 team_member 行；
    // 在拿到 Team 锁后用新语句重新检查，避免依赖等待前的旧快照。
    let still_member: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM core.team_member tm \
           JOIN core.team t ON t.id = tm.team_id \
          WHERE t.tenant_id = $1 AND tm.principal_id = $2)",
    )
    .bind(tenant_id)
    .bind(op.target())
    .fetch_one(&mut *tx)
    .await
    .map_err(db_err)?;
    if !still_member {
        return Err(ProjectMemberError::Conflict {
            code: "NOT_TENANT_MEMBER",
            message: "principal is not a member of this tenant",
        });
    }

    // 2) 锁租户行：Team 锁已先取得，因此不会与 Team 移除路径形成反向等待。
    let tenant_locked: Option<Uuid> =
        sqlx::query_scalar("SELECT id FROM core.tenant WHERE id = $1 FOR UPDATE")
            .bind(tenant_id)
            .fetch_optional(&mut *tx)
            .await
            .map_err(db_err)?;
    if tenant_locked.is_none() {
        return Err(ProjectMemberError::NotFound("tenant not found"));
    }

    // 3) 锁项目行：把同一项目内的成员变更串行化（owner 唯一性、并发授予/撤销）。
    let project_locked: Option<Uuid> = sqlx::query_scalar(
        "SELECT id FROM core.project WHERE id = $1 AND tenant_id = $2 FOR UPDATE",
    )
    .bind(project_id)
    .bind(tenant_id)
    .fetch_optional(&mut *tx)
    .await
    .map_err(db_err)?;
    if project_locked.is_none() {
        return Err(ProjectMemberError::NotFound("project not found"));
    }

    // 4) 判定调用人权限（实时查库，不读 token）。
    if !is_manager(&mut tx, tenant_id, project_id, actor.principal_id).await? {
        return Err(ProjectMemberError::Forbidden("project owner required"));
    }

    let outcome = match op {
        MemberOp::Grant { principal_id } => {
            grant(&mut tx, tenant_id, project_id, actor, principal_id).await?
        }
        MemberOp::Revoke { principal_id } => {
            revoke(&mut tx, project_id, actor, principal_id).await?
        }
        MemberOp::TransferOwner { new_owner } => {
            transfer_owner(&mut tx, tenant_id, project_id, actor, new_owner).await?
        }
    };

    tx.commit().await.map_err(db_err)?;
    Ok(outcome)
}

/// 调用人是否是**目标 Project 归属 Team** 的 Owner（DEV-TASK-049 语义）。
///
/// 项目级管理权（Project 成员管理 / AI Role / execution policy / Team LLM
/// project policy）唯一授权锚 = `core.project.team_id` 对应 Team 的有效人类
/// Owner（实时查库，不读 token）。两条历史 fallback 已按 Owner 裁决移除：
///
/// 1. **Project Member Owner 责任行不再是管理授权**——`project_member
///    .role='owner'` 只是责任/分配数据（DEV-TASK-045 Owner decision，
///    2026-12-09），不能单独授予 AI Role、execution policy 或成员管理权。
/// 2. **不再按 Tenant 查任意 Team**——旧实现 `WHERE t.tenant_id = $1` 在
///    多 Team 租户下会把别的 Team 的 Owner 提升为本项目管理人；现改为
///    `tm.team_id = p.team_id` 目标关联，multi-Team 租户下天然正确
///    （V1 one-Team-per-Tenant 仍由 onboarding 保障，见
///    `team_onboarding::create_team`，本 helper 不再隐式依赖它）。
///
/// 项目不存在/跨租户 → false（不泄露存在性）。
pub async fn is_project_manager(
    pool: &PgPool,
    tenant_id: Uuid,
    project_id: Uuid,
    actor_id: Uuid,
) -> Result<bool, ProjectMemberError> {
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
    .bind(actor_id)
    .fetch_one(pool)
    .await
    .map_err(db_err)?;
    Ok(ok.unwrap_or(false))
}

/// 事务内版本（同 [`is_project_manager`] 语义；锁内实时查库）。
async fn is_manager(
    tx: &mut Transaction<'static, Postgres>,
    tenant_id: Uuid,
    project_id: Uuid,
    actor_id: Uuid,
) -> Result<bool, ProjectMemberError> {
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
    .bind(actor_id)
    .fetch_one(&mut **tx)
    .await
    .map_err(db_err)?;
    Ok(ok.unwrap_or(false))
}

/// 授予项目成员。
async fn grant(
    tx: &mut Transaction<'static, Postgres>,
    tenant_id: Uuid,
    project_id: Uuid,
    actor: &AuditActor,
    principal_id: Uuid,
) -> Result<MemberChangeOutcome, ProjectMemberError> {
    let kind: Option<String> = sqlx::query_scalar("SELECT kind FROM core.principal WHERE id = $1")
        .bind(principal_id)
        .fetch_optional(&mut **tx)
        .await
        .map_err(db_err)?;
    let kind = kind.ok_or(ProjectMemberError::NotFound("principal not found"))?;
    if kind != "human" {
        return Err(ProjectMemberError::Conflict {
            code: "AGENT_PRINCIPAL",
            message: "only human principals can be granted project membership",
        });
    }

    // 成员资格前置与移除的事实源一致（P4-ORG Phase 2：core.team_member；
    // tenant_member 只剩 provision 预登记行，不能作为授权锚）。Team 行已由
    // apply_member_change 在 tenant/project 锁之前锁定；此处只重读成员资格，
    // 避免在锁序中途再次获取 Team 锁。
    let is_tenant_member: Option<bool> = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM core.team_member tm \
           JOIN core.team t ON t.id = tm.team_id \
          WHERE t.tenant_id = $1 AND tm.principal_id = $2)",
    )
    .bind(tenant_id)
    .bind(principal_id)
    .fetch_one(&mut **tx)
    .await
    .map_err(db_err)?;
    if !is_tenant_member.unwrap_or(false) {
        return Err(ProjectMemberError::Conflict {
            code: "NOT_TENANT_MEMBER",
            message: "principal is not a member of this tenant",
        });
    }

    let existing: Option<String> = sqlx::query_scalar(
        "SELECT role FROM core.project_member \
          WHERE project_id = $1 AND principal_id = $2 FOR UPDATE",
    )
    .bind(project_id)
    .bind(principal_id)
    .fetch_optional(&mut **tx)
    .await
    .map_err(db_err)?;
    if existing.is_some() {
        return Err(ProjectMemberError::Conflict {
            code: "ALREADY_MEMBER",
            message: "principal is already a member of this project",
        });
    }

    sqlx::query(
        "INSERT INTO core.project_member (tenant_id, project_id, principal_id, role) \
         VALUES ($1, $2, $3, 'member')",
    )
    .bind(tenant_id)
    .bind(project_id)
    .bind(principal_id)
    .execute(&mut **tx)
    .await
    .map_err(db_err)?;

    append_audit(
        &mut *tx,
        project_id,
        actor,
        "project_member.granted",
        "project_member",
        Some(principal_id),
    )
    .await
    .map_err(db_err)?;

    Ok(MemberChangeOutcome {
        principal_id,
        role: Some(ProjectMemberRole::Member),
        revoked: false,
        previous_owner: None,
    })
}

/// 撤销项目成员。
async fn revoke(
    tx: &mut Transaction<'static, Postgres>,
    project_id: Uuid,
    actor: &AuditActor,
    principal_id: Uuid,
) -> Result<MemberChangeOutcome, ProjectMemberError> {
    let role: Option<String> = sqlx::query_scalar(
        "SELECT role FROM core.project_member \
          WHERE project_id = $1 AND principal_id = $2 FOR UPDATE",
    )
    .bind(project_id)
    .bind(principal_id)
    .fetch_optional(&mut **tx)
    .await
    .map_err(db_err)?;
    let role = role.ok_or(ProjectMemberError::NotFound("member not found"))?;

    // P4-ORG Phase 4：agent 职能行已迁 ai.project_agent_member，本表只有人类行。
    if ProjectMemberRole::parse(&role) == Some(ProjectMemberRole::Owner) {
        return Err(ProjectMemberError::Conflict {
            code: "OWNER_LAST",
            message: "the project owner cannot be revoked; transfer ownership first",
        });
    }

    sqlx::query("DELETE FROM core.project_member WHERE project_id = $1 AND principal_id = $2")
        .bind(project_id)
        .bind(principal_id)
        .execute(&mut **tx)
        .await
        .map_err(db_err)?;

    append_audit(
        &mut *tx,
        project_id,
        actor,
        "project_member.revoked",
        "project_member",
        Some(principal_id),
    )
    .await
    .map_err(db_err)?;

    Ok(MemberChangeOutcome {
        principal_id,
        role: None,
        revoked: true,
        previous_owner: None,
    })
}

/// 转移项目所有权（原 owner 降为 member，新 owner 升为 owner）。
async fn transfer_owner(
    tx: &mut Transaction<'static, Postgres>,
    tenant_id: Uuid,
    project_id: Uuid,
    actor: &AuditActor,
    new_owner: Uuid,
) -> Result<MemberChangeOutcome, ProjectMemberError> {
    let previous_owner: Option<Uuid> = sqlx::query_scalar(
        "SELECT principal_id FROM core.project_member \
          WHERE project_id = $1 AND role = 'owner' FOR UPDATE",
    )
    .bind(project_id)
    .fetch_optional(&mut **tx)
    .await
    .map_err(db_err)?;
    let previous_owner =
        previous_owner.ok_or(ProjectMemberError::NotFound("project has no owner"))?;

    if previous_owner == new_owner {
        return Err(ProjectMemberError::Conflict {
            code: "ALREADY_OWNER",
            message: "principal is already the project owner",
        });
    }

    // 成员资格前置与移除的事实源一致（P4-ORG Phase 2：core.team_member；
    // tenant_member 只剩 provision 预登记行，不能作为授权锚）。Team 行已由
    // apply_member_change 在 tenant/project 锁之前锁定；此处只重读成员资格，
    // 避免在锁序中途再次获取 Team 锁。
    let is_tenant_member: Option<bool> = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM core.team_member tm \
           JOIN core.team t ON t.id = tm.team_id \
          WHERE t.tenant_id = $1 AND tm.principal_id = $2 FOR UPDATE OF t)",
    )
    .bind(tenant_id)
    .bind(new_owner)
    .fetch_one(&mut **tx)
    .await
    .map_err(db_err)?;
    if !is_tenant_member.unwrap_or(false) {
        return Err(ProjectMemberError::Conflict {
            code: "NOT_TENANT_MEMBER",
            message: "principal is not a member of this tenant",
        });
    }

    let target_role: Option<String> = sqlx::query_scalar(
        "SELECT role FROM core.project_member \
          WHERE project_id = $1 AND principal_id = $2 FOR UPDATE",
    )
    .bind(project_id)
    .bind(new_owner)
    .fetch_optional(&mut **tx)
    .await
    .map_err(db_err)?;
    target_role.ok_or(ProjectMemberError::NotFound("member not found"))?;
    sqlx::query(
        "UPDATE core.project_member SET role = 'member' \
                  WHERE project_id = $1 AND principal_id = $2",
    )
    .bind(project_id)
    .bind(previous_owner)
    .execute(&mut **tx)
    .await
    .map_err(db_err)?;
    sqlx::query(
        "UPDATE core.project_member SET role = 'owner' \
                  WHERE project_id = $1 AND principal_id = $2",
    )
    .bind(project_id)
    .bind(new_owner)
    .execute(&mut **tx)
    .await
    .map_err(db_err)?;

    for target in [previous_owner, new_owner] {
        append_audit(
            &mut *tx,
            project_id,
            actor,
            "project_member.owner_transferred",
            "project_member",
            Some(target),
        )
        .await
        .map_err(db_err)?;
    }

    Ok(MemberChangeOutcome {
        principal_id: new_owner,
        role: Some(ProjectMemberRole::Owner),
        revoked: false,
        previous_owner: Some(previous_owner),
    })
}

/// 该 principal 在本租户内担任 owner 的项目。
///
/// 租户成员移除前必须先查这个——否则会静默产生**无主项目**。
pub async fn owned_project_ids(
    pool: &PgPool,
    tenant_id: Uuid,
    principal_id: Uuid,
) -> Result<Vec<Uuid>, sqlx::Error> {
    sqlx::query_scalar(
        "SELECT project_id FROM core.project_member \
          WHERE tenant_id = $1 AND principal_id = $2 AND role = 'owner'",
    )
    .bind(tenant_id)
    .bind(principal_id)
    .fetch_all(pool)
    .await
}

/// 撤销该 principal 在本租户内的**全部真人**项目成员关系。
///
/// 供租户成员移除路径级联调用（`docs/ai-pm-s01-project-member-authorization-v1.md`
/// §2.4）：只删真人角色行（`owner` / `member`），**不动 Agent 职能行**——
/// Agent 是租户级实例（ADR-0001 D3），其项目授权由 bootstrap 维护。
///
/// 返回被撤销的项目 id 列表（逐项目写审计行）。
pub async fn revoke_principal_memberships(
    tx: &mut PgConnection,
    tenant_id: Uuid,
    principal_id: Uuid,
    actor: &AuditActor,
) -> Result<Vec<Uuid>, sqlx::Error> {
    let project_ids: Vec<Uuid> = sqlx::query_scalar(
        "SELECT project_id FROM core.project_member \
          WHERE tenant_id = $1 AND principal_id = $2 AND role IN ('owner', 'member') \
          FOR UPDATE",
    )
    .bind(tenant_id)
    .bind(principal_id)
    .fetch_all(&mut *tx)
    .await?;

    if project_ids.is_empty() {
        return Ok(Vec::new());
    }

    sqlx::query(
        "DELETE FROM core.project_member \
          WHERE tenant_id = $1 AND principal_id = $2 AND role IN ('owner', 'member')",
    )
    .bind(tenant_id)
    .bind(principal_id)
    .execute(&mut *tx)
    .await?;

    for project_id in &project_ids {
        append_audit(
            tx,
            *project_id,
            actor,
            "project_member.revoked",
            "project_member",
            Some(principal_id),
        )
        .await?;
    }

    Ok(project_ids)
}

fn db_err(err: sqlx::Error) -> ProjectMemberError {
    ProjectMemberError::Db(err.to_string())
}

/// 供上层做「不可见即不存在」判定：调用人是否可见该项目成员列表。
///
/// 可见性必须与请求通道一致：TrustedHuman = owning-Team 有效人类成员；
/// ExplicitGrant = 目标 Project 的显式 project_member 行。Tenant admin 标志
/// 不构成独立可见性通道，不能绕过 ExplicitGrant。
pub async fn caller_can_see_members(
    pool: &PgPool,
    tenant_id: Uuid,
    project_id: Uuid,
    principal_id: Uuid,
    scope: CallerScope,
) -> Result<bool, ProjectMemberError> {
    let visible: Option<bool> = match scope {
        CallerScope::TrustedHuman => sqlx::query_scalar(
            "SELECT EXISTS ( \
                 SELECT 1 FROM core.project p \
                 JOIN core.team_member tm \
                   ON tm.team_id = p.team_id AND tm.tenant_id = p.tenant_id \
                 JOIN core.principal pr ON pr.id = tm.principal_id \
                  AND pr.kind = 'human' AND pr.is_active \
                  WHERE p.id = $1 AND p.tenant_id = $2 \
                    AND p.status <> 'deleted' AND tm.principal_id = $3)",
        )
        .bind(project_id)
        .bind(tenant_id)
        .bind(principal_id)
        .fetch_one(pool)
        .await
        .map_err(db_err)?,
        CallerScope::ExplicitGrant => sqlx::query_scalar(
            "SELECT EXISTS ( \
                 SELECT 1 FROM core.project p \
                 JOIN core.project_member pm \
                   ON pm.project_id = p.id AND pm.tenant_id = p.tenant_id \
                  WHERE p.id = $1 AND p.tenant_id = $2 \
                    AND p.status <> 'deleted' AND pm.principal_id = $3)",
        )
        .bind(project_id)
        .bind(tenant_id)
        .bind(principal_id)
        .fetch_one(pool)
        .await
        .map_err(db_err)?,
    };
    Ok(visible.unwrap_or(false))
}
