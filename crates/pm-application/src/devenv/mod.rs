//! 开发环境目录域（T-088）：设备登记 / 绑定 / 自检 / 撤销。
//!
//! 边界（Codex Bootstrap V1.3 §5.4.1、评审 P0-1/P0-2）：
//!
//! - **Device 是目录实体**——V1 不持有执行凭据，不进认证链；设备声明只是
//!   「客户端声称的开发环境」，**不产生**项目或仓库权限。
//! - **Binding 是声明与事实记录**，不是权限授予机制。
//! - **Ready 只描述设备自身**（installed / connected / authenticated / ready /
//!   degraded / failed）；项目可用性是「绑定 × 当前调用人成员资格」的派生值，
//!   按调用人实时计算，**不落库**（设计稿 M7）。
//! - 审计：设备生命周期与「设备声明被忽略」事件写**租户级**
//!   `governance.tenant_audit_log`；绑定类事件写**项目级** `governance.audit_log`。

use sqlx::PgPool;
use sqlx::Row;
use uuid::Uuid;

use crate::caller::HumanActor;

mod availability;
mod binding;
mod checks;

pub use availability::{
    is_runner_available, refresh_runner_heartbeat, runner_availability_stale_secs,
};
pub use binding::{bind_project, unbind_binding};
pub use checks::{report_checks, DeviceChecks};

/// 设备生命周期状态。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeviceStatus {
    Active,
    Revoked,
}

impl DeviceStatus {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Active => "active",
            Self::Revoked => "revoked",
        }
    }

    pub fn parse(value: &str) -> Self {
        match value {
            "revoked" => Self::Revoked,
            _ => Self::Active,
        }
    }
}

/// 设备就绪快照（六层取值）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeviceReadiness {
    Installed,
    Connected,
    Authenticated,
    Ready,
    Degraded,
    Failed,
}

impl DeviceReadiness {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Installed => "installed",
            Self::Connected => "connected",
            Self::Authenticated => "authenticated",
            Self::Ready => "ready",
            Self::Degraded => "degraded",
            Self::Failed => "failed",
        }
    }

    pub fn parse(value: &str) -> Self {
        match value {
            "installed" => Self::Installed,
            "connected" => Self::Connected,
            "authenticated" => Self::Authenticated,
            "ready" => Self::Ready,
            "failed" => Self::Failed,
            _ => Self::Degraded,
        }
    }
}

/// 设备归属种类（DEV-TASK-084 设计 §4.1，迁移 0075 `owner_kind`）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeviceOwnerKind {
    /// 个人归属：`owner_principal_id` 非空、`owner_team_id` 空（存量行为）。
    Principal,
    /// 团队归属：`owner_team_id` 非空、`owner_principal_id` 空（团队凭据载体）。
    Team,
}

impl DeviceOwnerKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Principal => "principal",
            Self::Team => "team",
        }
    }

    /// 未知取值（CHECK 之外，防御）回落个人归属不可取——这里按 fail-closed
    /// 返回 None，由调用方决定语义；当前仅解析库内受 CHECK 约束的值。
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "principal" => Some(Self::Principal),
            "team" => Some(Self::Team),
            _ => None,
        }
    }
}

/// 设备目录行。
#[derive(Debug, Clone)]
pub struct DeviceRow {
    pub id: Uuid,
    pub tenant_id: Uuid,
    /// 归属种类（0075）；个人归属时有 principal owner，团队归属时为空。
    pub owner_kind: DeviceOwnerKind,
    /// 个人归属的 owner principal；团队归属恒 `None`（0075 放宽可空）。
    pub owner_principal_id: Option<Uuid>,
    /// 团队归属的所属团队；个人归属恒 `None`。
    pub owner_team_id: Option<Uuid>,
    pub name: String,
    pub platform: String,
    pub os_version: Option<String>,
    pub executor_kind: String,
    pub executor_version: Option<String>,
    pub status: DeviceStatus,
    pub readiness: Option<DeviceReadiness>,
    pub last_check_at: Option<chrono::DateTime<chrono::Utc>>,
    pub last_check: Option<serde_json::Value>,
    pub revoked_at: Option<chrono::DateTime<chrono::Utc>>,
    pub created_at: chrono::DateTime<chrono::Utc>,
    pub updated_at: chrono::DateTime<chrono::Utc>,
    /// D-2=c Q-D2C-1：领取型 Runner 载体（其绑定项目由 Runner 显式领取，
    /// worker 无人值守派发静默排除）。团队归属设备**恒 false**（设计 §4.2：
    /// 登记层拒绝 true——该列会把绑定项目带入领取型载体语义，阶段 B 载体
    /// 语义归 W7 裁定）。
    pub is_runner: bool,
    /// D-2=c Q-D2C-2：设备级心跳（可用性真源），已认证设备活动服务端归因刷新。
    pub last_heartbeat_at: Option<chrono::DateTime<chrono::Utc>>,
}

/// 绑定行。
#[derive(Debug, Clone)]
pub struct BindingRow {
    pub id: Uuid,
    pub tenant_id: Uuid,
    pub device_id: Uuid,
    pub project_id: Uuid,
    pub declared_repository_ids: Vec<Uuid>,
    pub verified_repositories: Vec<Uuid>,
    pub bound_by: Uuid,
    pub bound_at: chrono::DateTime<chrono::Utc>,
    pub unbound_at: Option<chrono::DateTime<chrono::Utc>>,
}

/// 设备详情：设备 + 绑定 + **按调用人计算**的项目可用性。
#[derive(Debug, Clone)]
pub struct DeviceDetail {
    pub device: DeviceRow,
    pub bindings: Vec<BindingView>,
}

/// 单条绑定的对外视图（含派生字段）。
#[derive(Debug, Clone)]
pub struct BindingView {
    pub binding: BindingRow,
    /// 当前调用人是否为该 Project 的成员（派生值，不落库）。
    pub project_accessible: bool,
}

/// 设备域失败。
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum DeviceError {
    /// 设备不存在 / 不可见（**上层映射 404**，不泄露存在性）。
    #[error("device not found")]
    NotFound,
    /// 绑定不存在。
    #[error("binding not found")]
    BindingNotFound,
    /// 校验失败。
    #[error("{0}")]
    Validation(String),
    /// 数据库错误。
    #[error("database error: {0}")]
    Db(String),
}

/// 登记请求。
#[derive(Debug, Clone)]
pub struct RegisterDeviceRequest {
    /// 客户端生成的设备 id；`None` = 首次登记（服务端生成）。
    pub device_id: Option<Uuid>,
    pub name: String,
    pub platform: String,
    pub os_version: Option<String>,
    pub executor_kind: Option<String>,
    pub executor_version: Option<String>,
    /// D-2=c：领取型 Runner 载体声明（缺省 false）。复用登记时可更新。
    /// 团队归属登记（`owner_team_id` 非 None）时**必须 false**——请求体 true
    /// 被登记层拒绝（设计 §4.2 / DEV-REVIEW-075 F-06）。
    pub is_runner: Option<bool>,
    /// DEV-TASK-084：团队归属登记（缺省 None = 个人归属，存量行为不变）。
    /// 非 None 时要求调用通道是 `TrustedHuman` 且是该 Team 的有效人类 Owner，
    /// 否则 404（不泄露存在性）；设备 `owner_principal_id` 落空、显式写入
    /// 团队默认权限码（`TEAM_DEFAULT_PERMISSIONS`，不依赖列默认）。
    pub owner_team_id: Option<Uuid>,
}

/// 登记结果。
#[derive(Debug, Clone)]
pub struct RegisterDeviceOutcome {
    pub device: DeviceRow,
    /// 是否复用了既有（active 且 owner 匹配）设备。
    pub reused: bool,
}

/// 登记 / 复用设备（D5：id 优先）。
///
/// 并发语义：同一 UUID 的并发请求**收敛为一行**——INSERT 走
/// `ON CONFLICT DO NOTHING`，随后回读并按复用规则判定；已存在但已撤销的
/// 设备**不得自动恢复**（新建新 id，旧行留历史）。
///
/// **仲裁索引不能只写 `id`**：本表同时有 `PRIMARY KEY (id)` 与
/// `UNIQUE (tenant_id, id)`；并发插入同一 id 时 PostgreSQL 可能先命中复合
/// 唯一约束，而 `ON CONFLICT (id)` 只吞仲裁索引上的冲突 → 错误逃逸（并发登记
/// 报唯一键冲突而非收敛为一行）。故 INSERT **不指定仲裁目标**，任何唯一冲突
/// 都归入「已存在」分支，由回读 + 复用规则收敛。
pub async fn register_device(
    pool: &PgPool,
    caller: &HumanActor,
    req: &RegisterDeviceRequest,
) -> Result<RegisterDeviceOutcome, DeviceError> {
    validate_register(req)?;
    // DEV-TASK-084（设计 §4.2）：团队归属登记守卫——调用通道必须是
    // `TrustedHuman`（交互人类会话；机器/委托通道不继承管理权）且调用人是
    // **该 Team** 的有效人类 Owner（按团队限定的 Owner 原语；租户内其他 Team
    // 的 Owner 与租户管理员不因此获得登记权）。其余一律 404（不泄露存在性）。
    if let Some(team_id) = req.owner_team_id {
        let scope = crate::authz::CallerScope::from_auth_mode(&caller.auth_mode);
        let is_owner = crate::authz::is_scoped_team_owner(
            pool,
            caller.tenant_id,
            team_id,
            caller.principal_id,
            scope,
        )
        .await
        .map_err(|e| DeviceError::Db(e.to_string()))?;
        if !is_owner {
            return Err(DeviceError::NotFound);
        }
    }
    // 竞态窗口内冲突行可能被删除 → 重试（最多 3 轮；实践中一轮即收敛）。
    for _ in 0..3 {
        match register_once(pool, caller, req).await? {
            RegisterAttempt::Done(outcome) => return Ok(outcome),
            RegisterAttempt::Retry => continue,
        }
    }
    Err(DeviceError::Db(
        "device registration did not converge after retries".into(),
    ))
}

/// 登记的一次尝试（逐 attempt 瞬时信封，264B 拷贝无谓 boxing）。
#[allow(clippy::large_enum_variant)]
enum RegisterAttempt {
    Done(RegisterDeviceOutcome),
    /// 冲突行在锁定前被删除——需要重试。
    Retry,
}

async fn register_once(
    pool: &PgPool,
    caller: &HumanActor,
    req: &RegisterDeviceRequest,
) -> Result<RegisterAttempt, DeviceError> {
    let mut tx = pool
        .begin()
        .await
        .map_err(|e| DeviceError::Db(e.to_string()))?;

    let requested_id = req.device_id.unwrap_or_else(Uuid::new_v4);
    let inserted = match req.owner_team_id {
        // DEV-TASK-084 团队归属：owner_principal_id 落空、owner_team_id 落团队；
        // granted_permissions **显式写入**团队默认权限码（READ + AGENT_REPORT +
        // DOCUMENT_WRITE，不含 COMMAND——列默认与本集合相反，不得依赖列默认，
        // 设计 §4.3 / OD-05）；is_runner 强制 false（守卫已拒 true）。
        Some(team_id) => {
            let team_perms: Vec<String> = crate::device_credential::TEAM_DEFAULT_PERMISSIONS
                .iter()
                .map(|p| p.to_string())
                .collect();
            sqlx::query(
                "INSERT INTO devenv.device \
                 (id, tenant_id, owner_kind, owner_principal_id, owner_team_id, \
                  name, platform, os_version, executor_kind, executor_version, \
                  status, readiness, is_runner, granted_permissions) \
                 VALUES ($1, $2, 'team', NULL, $3, $4, $5, $6, $7, $8, \
                         'active', NULL, false, $9) \
                 ON CONFLICT DO NOTHING",
            )
            .bind(requested_id)
            .bind(caller.tenant_id)
            .bind(team_id)
            .bind(req.name.trim())
            .bind(req.platform.trim())
            .bind(req.os_version.as_deref().map(str::trim))
            .bind(req.executor_kind.as_deref().unwrap_or("codex"))
            .bind(req.executor_version.as_deref().map(str::trim))
            .bind(team_perms)
            .execute(&mut *tx)
            .await
            .map_err(|e| DeviceError::Db(e.to_string()))?
            .rows_affected()
                == 1
        }
        // 个人归属（存量行为）：owner_kind 显式落 'principal'（与列默认一致）。
        None => {
            sqlx::query(
                "INSERT INTO devenv.device \
                 (id, tenant_id, owner_kind, owner_principal_id, name, platform, \
                  os_version, executor_kind, executor_version, status, readiness, \
                  is_runner) \
                 VALUES ($1, $2, 'principal', $3, $4, $5, $6, $7, $8, 'active', \
                         NULL, $9) \
                 ON CONFLICT DO NOTHING",
            )
            .bind(requested_id)
            .bind(caller.tenant_id)
            .bind(caller.principal_id)
            .bind(req.name.trim())
            .bind(req.platform.trim())
            .bind(req.os_version.as_deref().map(str::trim))
            .bind(req.executor_kind.as_deref().unwrap_or("codex"))
            .bind(req.executor_version.as_deref().map(str::trim))
            .bind(req.is_runner.unwrap_or(false))
            .execute(&mut *tx)
            .await
            .map_err(|e| DeviceError::Db(e.to_string()))?
            .rows_affected()
                == 1
        }
    };

    if inserted {
        let row = fetch_device_in(&mut tx, requested_id)
            .await?
            .ok_or(DeviceError::NotFound)?;
        tx.commit()
            .await
            .map_err(|e| DeviceError::Db(e.to_string()))?;
        return Ok(RegisterAttempt::Done(RegisterDeviceOutcome {
            device: row,
            reused: false,
        }));
    }

    // 已存在：加锁后判定（并发请求串行化）。
    let existing = sqlx::query(
        "SELECT id, tenant_id, owner_kind, owner_principal_id, owner_team_id, \
                name, platform, os_version, \
                executor_kind, executor_version, status, readiness, last_check_at, \
                last_check, revoked_at, created_at, updated_at, is_runner, \
                last_heartbeat_at \
         FROM devenv.device WHERE id = $1 FOR UPDATE",
    )
    .bind(requested_id)
    .fetch_optional(&mut *tx)
    .await
    .map_err(|e| DeviceError::Db(e.to_string()))?;

    let existing = match existing {
        Some(row) => row,
        None => {
            // 竞态：冲突行已被删除。回滚后重试。
            tx.rollback().await.ok();
            return Ok(RegisterAttempt::Retry);
        }
    };

    // 他人（或他团队）的设备 id → 不可见（404），不新建。按归属种类比对：
    // 个人登记比对 owner principal；团队登记比对所属团队（调用方已过团队
    // Owner 守卫）。个人 id 与团队归属互斥（CHECK），跨类登记同样 404。
    let existing_tenant: Uuid = existing.get("tenant_id");
    let existing_kind: String = existing.get("owner_kind");
    let existing_owner: Option<Uuid> = existing.get("owner_principal_id");
    let existing_team: Option<Uuid> = existing.get("owner_team_id");
    let ownership_matches = match req.owner_team_id {
        Some(team_id) => existing_kind == "team" && existing_team == Some(team_id),
        None => existing_kind == "principal" && existing_owner == Some(caller.principal_id),
    };
    if !ownership_matches || existing_tenant != caller.tenant_id {
        tx.rollback().await.ok();
        return Err(DeviceError::NotFound);
    }

    let status = DeviceStatus::parse(existing.get::<String, _>("status").as_str());
    if status == DeviceStatus::Revoked {
        // 已撤销设备不得自动恢复：新建新 id，旧行留历史。
        let fresh_id = Uuid::new_v4();
        match req.owner_team_id {
            Some(team_id) => {
                let team_perms: Vec<String> = crate::device_credential::TEAM_DEFAULT_PERMISSIONS
                    .iter()
                    .map(|p| p.to_string())
                    .collect();
                sqlx::query(
                    "INSERT INTO devenv.device \
                     (id, tenant_id, owner_kind, owner_principal_id, owner_team_id, \
                      name, platform, os_version, executor_kind, executor_version, \
                      status, readiness, is_runner, granted_permissions) \
                     VALUES ($1, $2, 'team', NULL, $3, $4, $5, $6, $7, $8, \
                             'active', NULL, false, $9)",
                )
                .bind(fresh_id)
                .bind(caller.tenant_id)
                .bind(team_id)
                .bind(req.name.trim())
                .bind(req.platform.trim())
                .bind(req.os_version.as_deref().map(str::trim))
                .bind(req.executor_kind.as_deref().unwrap_or("codex"))
                .bind(req.executor_version.as_deref().map(str::trim))
                .bind(team_perms)
                .execute(&mut *tx)
                .await
                .map_err(|e| DeviceError::Db(e.to_string()))?;
            }
            None => {
                sqlx::query(
                    "INSERT INTO devenv.device \
                     (id, tenant_id, owner_kind, owner_principal_id, name, platform, \
                      os_version, executor_kind, executor_version, status, readiness, \
                      is_runner) \
                     VALUES ($1, $2, 'principal', $3, $4, $5, $6, $7, $8, 'active', \
                             NULL, $9)",
                )
                .bind(fresh_id)
                .bind(caller.tenant_id)
                .bind(caller.principal_id)
                .bind(req.name.trim())
                .bind(req.platform.trim())
                .bind(req.os_version.as_deref().map(str::trim))
                .bind(req.executor_kind.as_deref().unwrap_or("codex"))
                .bind(req.executor_version.as_deref().map(str::trim))
                .bind(req.is_runner.unwrap_or(false))
                .execute(&mut *tx)
                .await
                .map_err(|e| DeviceError::Db(e.to_string()))?;
            }
        }
        let row = fetch_device_in(&mut tx, fresh_id)
            .await?
            .ok_or(DeviceError::NotFound)?;
        tx.commit()
            .await
            .map_err(|e| DeviceError::Db(e.to_string()))?;
        return Ok(RegisterAttempt::Done(RegisterDeviceOutcome {
            device: row,
            reused: false,
        }));
    }

    // 复用：更新可变字段（不改归属列；团队复用仍强制 is_runner=false，
    // 由 INSERT 守卫保证请求体 true 已被拒）。
    sqlx::query(
        "UPDATE devenv.device \
         SET name = $2, platform = $3, os_version = $4, executor_kind = $5, \
             executor_version = $6, is_runner = $7, updated_at = now() \
         WHERE id = $1",
    )
    .bind(requested_id)
    .bind(req.name.trim())
    .bind(req.platform.trim())
    .bind(req.os_version.as_deref().map(str::trim))
    .bind(req.executor_kind.as_deref().unwrap_or("codex"))
    .bind(req.executor_version.as_deref().map(str::trim))
    .bind(req.is_runner.unwrap_or(false))
    .execute(&mut *tx)
    .await
    .map_err(|e| DeviceError::Db(e.to_string()))?;
    let row = fetch_device_in(&mut tx, requested_id)
        .await?
        .ok_or(DeviceError::NotFound)?;
    tx.commit()
        .await
        .map_err(|e| DeviceError::Db(e.to_string()))?;
    Ok(RegisterAttempt::Done(RegisterDeviceOutcome {
        device: row,
        reused: true,
    }))
}

/// 列出调用人可见的设备：member 见自己的；团队归属设备对所属 Team 的有效
/// 人类成员可见（DEV-TASK-084 设计 §4.2-4，便于 Owner/成员找到 device_id）；
/// tenant owner/admin 见全租户（存量行为不变）。
pub async fn list_devices(
    pool: &PgPool,
    caller: &HumanActor,
) -> Result<Vec<DeviceRow>, DeviceError> {
    let is_admin = caller_is_team_owner(pool, caller).await?;
    let rows = sqlx::query(
        "SELECT d.id, d.tenant_id, d.owner_kind, d.owner_principal_id, d.owner_team_id, \
                d.name, d.platform, d.os_version, \
                d.executor_kind, d.executor_version, d.status, d.readiness, d.last_check_at, \
                d.last_check, d.revoked_at, d.created_at, d.updated_at, d.is_runner, \
                d.last_heartbeat_at \
         FROM devenv.device d \
         WHERE d.tenant_id = $1 \
           AND ( $2 \
                 OR d.owner_principal_id = $3 \
                 OR EXISTS (SELECT 1 FROM core.team_member tm \
                             JOIN core.principal p_vis ON p_vis.id = tm.principal_id \
                              AND p_vis.kind = 'human' AND p_vis.is_active \
                             WHERE tm.team_id = d.owner_team_id \
                               AND tm.tenant_id = d.tenant_id \
                               AND tm.principal_id = $3) ) \
         ORDER BY d.created_at DESC",
    )
    .bind(caller.tenant_id)
    .bind(is_admin)
    .bind(caller.principal_id)
    .fetch_all(pool)
    .await
    .map_err(|e| DeviceError::Db(e.to_string()))?;
    Ok(rows.into_iter().map(device_from_row).collect())
}

/// 设备是否对调用人可见（get/revoke 共用的归属判定；DEV-TASK-084：团队归属
/// 设备对所属 Team 的有效人类成员可见）。
async fn device_visible_to(
    pool: &PgPool,
    caller: &HumanActor,
    device: &DeviceRow,
    is_admin: bool,
) -> Result<bool, DeviceError> {
    if device.tenant_id != caller.tenant_id {
        return Ok(false);
    }
    if is_admin {
        return Ok(true);
    }
    match device.owner_kind {
        DeviceOwnerKind::Principal => Ok(device.owner_principal_id == Some(caller.principal_id)),
        DeviceOwnerKind::Team => {
            let Some(team_id) = device.owner_team_id else {
                return Ok(false);
            };
            crate::authz::is_active_human_team_member(
                pool,
                device.tenant_id,
                team_id,
                caller.principal_id,
            )
            .await
            .map_err(|e| DeviceError::Db(e.to_string()))
        }
    }
}

/// 取设备详情（含绑定与按调用人计算的项目可用性）。
pub async fn get_device(
    pool: &PgPool,
    caller: &HumanActor,
    device_id: Uuid,
) -> Result<DeviceDetail, DeviceError> {
    let is_admin = caller_is_team_owner(pool, caller).await?;
    let device = fetch_device(pool, device_id)
        .await?
        .ok_or(DeviceError::NotFound)?;
    if !device_visible_to(pool, caller, &device, is_admin).await? {
        return Err(DeviceError::NotFound);
    }
    let bindings = list_bindings(pool, device_id).await?;
    let mut views = Vec::with_capacity(bindings.len());
    for binding in bindings {
        let accessible = crate::authz::require_project_member(
            pool,
            caller.principal_id,
            caller.tenant_id,
            binding.project_id,
            crate::authz::CallerScope::from_auth_mode(&caller.auth_mode),
        )
        .await
        .is_ok();
        views.push(BindingView {
            binding,
            project_accessible: accessible,
        });
    }
    Ok(DeviceDetail {
        device,
        bindings: views,
    })
}

/// 设备生命周期操作（撤销）的资格判定——**严于可见性**：个人设备 owner 本人；
/// 团队设备没有个人 owner，仅租户 admin（任一 Team Owner，存量口径）可执行。
/// （团队 Owner 如需下线团队设备，走凭据撤销 OD-03 兜底；本判定不扩大既有
/// REST 授权面。）
fn device_manageable_by(device: &DeviceRow, caller: &HumanActor, is_admin: bool) -> bool {
    if device.tenant_id != caller.tenant_id {
        return false;
    }
    if is_admin {
        return true;
    }
    match device.owner_kind {
        DeviceOwnerKind::Principal => device.owner_principal_id == Some(caller.principal_id),
        DeviceOwnerKind::Team => false,
    }
}

/// 撤销设备（生命周期 → revoked）。幂等。
///
/// DEV-TASK-084 边界说明：本处理器是**设备生命周期**撤销，不属于凭据管理面
/// （OD-03 只扩展凭据签发/撤销/权限的守卫）。团队归属设备没有个人 owner，
/// 其生命周期撤销保持既有守卫形状：仅租户 admin（任一 Team Owner，存量口径）
/// 可执行；团队成员对团队设备只有可见性（见 [`device_visible_to`]）。
pub async fn revoke_device(
    pool: &PgPool,
    caller: &HumanActor,
    device_id: Uuid,
) -> Result<DeviceRow, DeviceError> {
    let is_admin = caller_is_team_owner(pool, caller).await?;
    let device = fetch_device(pool, device_id)
        .await?
        .ok_or(DeviceError::NotFound)?;
    if !device_manageable_by(&device, caller, is_admin) {
        return Err(DeviceError::NotFound);
    }
    sqlx::query(
        "UPDATE devenv.device \
         SET status = 'revoked', revoked_at = now(), readiness = NULL, updated_at = now() \
         WHERE id = $1",
    )
    .bind(device_id)
    .execute(pool)
    .await
    .map_err(|e| DeviceError::Db(e.to_string()))?;
    fetch_device(pool, device_id)
        .await?
        .ok_or(DeviceError::NotFound)
}

/// 取一行设备（不判可见性——调用方自行判）。
pub(crate) async fn fetch_device(
    pool: &PgPool,
    device_id: Uuid,
) -> Result<Option<DeviceRow>, DeviceError> {
    let row = sqlx::query(
        "SELECT id, tenant_id, owner_kind, owner_principal_id, owner_team_id, \
                name, platform, os_version, \
                executor_kind, executor_version, status, readiness, last_check_at, \
                last_check, revoked_at, created_at, updated_at, is_runner, \
                last_heartbeat_at \
         FROM devenv.device WHERE id = $1",
    )
    .bind(device_id)
    .fetch_optional(pool)
    .await
    .map_err(|e| DeviceError::Db(e.to_string()))?;
    Ok(row.map(device_from_row))
}

/// 取一行设备（事务内）。
pub(crate) async fn fetch_device_in(
    tx: &mut sqlx::Transaction<'static, sqlx::Postgres>,
    device_id: Uuid,
) -> Result<Option<DeviceRow>, DeviceError> {
    let row = sqlx::query(
        "SELECT id, tenant_id, owner_kind, owner_principal_id, owner_team_id, \
                name, platform, os_version, \
                executor_kind, executor_version, status, readiness, last_check_at, \
                last_check, revoked_at, created_at, updated_at, is_runner, \
                last_heartbeat_at \
         FROM devenv.device WHERE id = $1",
    )
    .bind(device_id)
    .fetch_optional(&mut **tx)
    .await
    .map_err(|e| DeviceError::Db(e.to_string()))?;
    Ok(row.map(device_from_row))
}

/// 列出设备的有效绑定（未解绑）。
pub(crate) async fn list_bindings(
    pool: &PgPool,
    device_id: Uuid,
) -> Result<Vec<BindingRow>, DeviceError> {
    let rows = sqlx::query(
        "SELECT id, tenant_id, device_id, project_id, declared_repository_ids, \
                verified_repositories, bound_by, bound_at, unbound_at \
         FROM devenv.device_project_binding \
         WHERE device_id = $1 AND unbound_at IS NULL \
         ORDER BY bound_at DESC",
    )
    .bind(device_id)
    .fetch_all(pool)
    .await
    .map_err(|e| DeviceError::Db(e.to_string()))?;
    Ok(rows.into_iter().map(binding_from_row).collect())
}

/// 调用人是否是 Team Owner（`core.team_member.role` 是唯一事实源，
/// P4-ORG DR-ORG-02：admin 角色已取消，token 的 roles 不参与授权）。
pub(crate) async fn caller_is_team_owner(
    pool: &PgPool,
    caller: &HumanActor,
) -> Result<bool, DeviceError> {
    let role: Option<String> = sqlx::query_scalar(
        "SELECT tm.role FROM core.team_member tm            JOIN core.team t ON t.id = tm.team_id           WHERE t.tenant_id = $1 AND tm.principal_id = $2",
    )
    .bind(caller.tenant_id)
    .bind(caller.principal_id)
    .fetch_optional(pool)
    .await
    .map_err(|e| DeviceError::Db(e.to_string()))?;
    Ok(role.as_deref() == Some("owner"))
}

/// 取设备的 owner（用于绑定/自检的个人 owner 判定）。
/// 团队归属设备（0075）`owner_principal_id` 为空 → `owner = None`：绑定与
/// 自检沿用个人 owner 比对语义，团队设备一律 404（fail-closed；这两条路径
/// 是个人设备工作流，团队凭据不经它们）。
pub(crate) async fn device_owner(
    pool: &PgPool,
    device_id: Uuid,
) -> Result<Option<(Uuid, Option<Uuid>)>, DeviceError> {
    let row: Option<(Uuid, Option<Uuid>)> =
        sqlx::query_as("SELECT tenant_id, owner_principal_id FROM devenv.device WHERE id = $1")
            .bind(device_id)
            .fetch_optional(pool)
            .await
            .map_err(|e| DeviceError::Db(e.to_string()))?;
    Ok(row)
}

fn validate_register(req: &RegisterDeviceRequest) -> Result<(), DeviceError> {
    let name = req.name.trim();
    if name.is_empty() {
        return Err(DeviceError::Validation("device name is required".into()));
    }
    if name.chars().count() > 120 {
        return Err(DeviceError::Validation("device name is too long".into()));
    }
    let platform = req.platform.trim();
    if !matches!(platform, "windows" | "macos" | "linux") {
        return Err(DeviceError::Validation(
            "platform must be one of windows/macos/linux".into(),
        ));
    }
    // DEV-TASK-084（设计 §4.2 / DEV-REVIEW-075 F-06）：团队归属登记强制
    // `is_runner = false`——请求体 true 直接拒绝（该列会把绑定项目带入领取型
    // 载体语义；阶段 B 载体语义归 W7 裁定，先按 false 封死）。C3-7 依据。
    if req.owner_team_id.is_some() && req.is_runner == Some(true) {
        return Err(DeviceError::Validation(
            "team-owned devices cannot be registered as runner carriers (is_runner must be false)"
                .into(),
        ));
    }
    Ok(())
}

fn device_from_row(row: sqlx::postgres::PgRow) -> DeviceRow {
    let owner_kind: String = row.get("owner_kind");
    DeviceRow {
        id: row.get("id"),
        tenant_id: row.get("tenant_id"),
        // owner_kind 值域由 DB CHECK（device_owner_kind_allowed）保证；防御性
        // 回落按 0075 前的存量语义视作个人归属——此类行的可见性/管理判定走
        // owner_principal_id 比对，与 0075 前行为一致。
        owner_kind: DeviceOwnerKind::parse(&owner_kind).unwrap_or(DeviceOwnerKind::Principal),
        owner_principal_id: row.get("owner_principal_id"),
        owner_team_id: row.get("owner_team_id"),
        name: row.get("name"),
        platform: row.get("platform"),
        os_version: row.get("os_version"),
        executor_kind: row.get("executor_kind"),
        executor_version: row.get("executor_version"),
        status: DeviceStatus::parse(row.get::<String, _>("status").as_str()),
        readiness: row
            .get::<Option<String>, _>("readiness")
            .map(|v| DeviceReadiness::parse(v.as_str())),
        last_check_at: row.get("last_check_at"),
        last_check: row.get("last_check"),
        revoked_at: row.get("revoked_at"),
        created_at: row.get("created_at"),
        updated_at: row.get("updated_at"),
        is_runner: row.get("is_runner"),
        last_heartbeat_at: row.get("last_heartbeat_at"),
    }
}

fn binding_from_row(row: sqlx::postgres::PgRow) -> BindingRow {
    BindingRow {
        id: row.get("id"),
        tenant_id: row.get("tenant_id"),
        device_id: row.get("device_id"),
        project_id: row.get("project_id"),
        declared_repository_ids: uuid_list(row.get("declared_repository_ids")),
        verified_repositories: uuid_list(row.get("verified_repositories")),
        bound_by: row.get("bound_by"),
        bound_at: row.get("bound_at"),
        unbound_at: row.get("unbound_at"),
    }
}

/// JSONB 里的 uuid 数组 → `Vec<Uuid>`（非数组 / 元素非法时为空）。
pub(crate) fn uuid_list(value: serde_json::Value) -> Vec<Uuid> {
    serde_json::from_value(value).unwrap_or_default()
}
