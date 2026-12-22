//! 调用人身份的三层结构（T-088 / Codex Bootstrap V1.3 §5.1.1、评审 P0-1/P0-4）。
//!
//! 三层各司其职，**生产点唯一、消费点只读**：
//!
//! ```text
//! HTTP Authentication
//!        │
//!        ▼
//!    HumanActor          请求级：经过认证的真人（pm-api 鉴权层生产）
//!        │  或 TeamCredentialActor（DEV-TASK-084：团队凭据，无任何个人主体）
//!        ▼
//!    DeviceClaim         请求级：已处理过的设备声明结果（pm-api 设备层生产）
//!        │
//!        ▼
//!   CallerContext        MCP 请求级：subject（human | team_credential）+ device
//!                        （pm-mcp 组装，不访问数据库）
//!        │
//!        ▼
//! require_project_member / require_project_member_for_team（按主体分流）
//!        │
//!        ▼
//! resolve_project_executor → AuditActor （项目级执行审计身份）
//! ```
//!
//! **红线**：设备声明仅用于归因，**绝不**写进真人身份列，也**绝不**影响授权结果；
//! **人类通道的授权主体永远是真人**——`dev_agent` 本身就是 `core.project_member`
//! 的一行，用它做成员校验恒真。
//!
//! **DEV-TASK-084（团队级 Harness 凭据，设计 §4.4/§4.5，OD-02）**：调用主体由
//! 「人类」扩展为「人类或团队凭据」——团队凭据不解析为任何个人主体，只携带
//! 租户、团队与设备标识；项目可见范围 = 所属团队的项目（仅 `/mcp` 工具层生效，
//! 不动 `CallerScope` 与 REST 谓词）。

use uuid::Uuid;

/// 请求级：**经过认证的真人**身份。生产点唯一——pm-api 鉴权层。
#[derive(Debug, Clone)]
pub struct HumanActor {
    /// 真人 principal（授权主体）。
    pub principal_id: Uuid,
    /// 真人所属租户。
    pub tenant_id: Uuid,
    /// `core.principal_identity.id`（`actor_identity_id` 的来源）。
    pub identity_id: Option<Uuid>,
    /// 执行端名（如 `codex` / `trae`），来自 key 的 `client_id` claim。
    pub client: Option<String>,
    /// 认证形态：`client_credential` / `api_key` / `interactive` / `off` / `unknown`。
    pub auth_mode: String,
}

/// 设备声明被忽略的原因（`DeviceClaim` 的忽略侧）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeviceClaimIgnoredReason {
    /// 未提供该头。
    Absent,
    /// 不是合法 UUID。
    Malformed,
    /// 设备不存在。
    NotFound,
    /// 设备 owner ≠ 当前调用人。
    NotOwner,
    /// 设备已被撤销。
    Revoked,
    /// 团队归属设备（DEV-TASK-084）：X-Header 声明路径**默认拒绝**——该路径
    /// 的声明语义是「设备 owner 本人声明自己的设备」，团队设备没有个人 owner，
    /// 不接受任何人的 X-Header 声明（明确语义，设计 §4.10 / DEV-REVIEW-075
    /// F-03；团队设备的归因主路径是凭据即声明，不受影响）。
    TeamOwned,
}

impl DeviceClaimIgnoredReason {
    /// 审计用的稳定动作名（不进 `after_data` 的自由文本）。
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Absent => "absent",
            Self::Malformed => "malformed",
            Self::NotFound => "not_found",
            Self::NotOwner => "not_owner",
            Self::Revoked => "revoked",
            Self::TeamOwned => "team_owned",
        }
    }
}

/// 请求级：**已经处理过的**设备声明结果（不是待验证的请求）。
///
/// 生产点唯一——pm-api 的 `attach_device_claim` 层；**每请求最多一次**设备查询。
#[derive(Debug, Clone)]
pub struct DeviceClaim {
    /// 已校验的设备 id；声明非法 / 缺席 → `None`。
    pub claimed_device_id: Option<Uuid>,
    /// 忽略原因（供审计留痕）。
    pub ignored_reason: Option<DeviceClaimIgnoredReason>,
}

impl DeviceClaim {
    /// 未提供设备声明。
    pub fn absent() -> Self {
        Self {
            claimed_device_id: None,
            ignored_reason: Some(DeviceClaimIgnoredReason::Absent),
        }
    }

    /// 声明被忽略（附原因）。
    pub fn ignored(reason: DeviceClaimIgnoredReason) -> Self {
        Self {
            claimed_device_id: None,
            ignored_reason: Some(reason),
        }
    }

    /// 声明有效。
    pub fn valid(device_id: Uuid) -> Self {
        Self {
            claimed_device_id: Some(device_id),
            ignored_reason: None,
        }
    }
}

/// V-05-1 Client Registry：凭据通道声明（cpk_ 解析成功后由 pm-api 鉴权层注入）。
/// `device_id` 即稳定 Client 身份（claim 写 `lease_client_id` / `lease_owner
/// = client:{id}`；约束 A：凭据与 Device 唯一绑定，解析层已验四项）。
#[derive(Debug, Clone, Copy)]
pub struct ClientChannel {
    pub device_id: Uuid,
}

/// DEV-TASK-084：团队凭据通道的调用人（设计 §4.5「团队凭据标记」扩展）。
///
/// 生产点唯一——pm-api 鉴权层 `require_bearer` 的 cpk_ 团队归属分支：解析成功
/// （active 设备、未撤销、所属团队存在）后注入请求 extensions。它同时是：
/// 1. `resolve_principal` / `require_active` 的**放行标记**——命中即放行，绝不
///    进入 JWT 身份路径（不镜像租户、不 provision 主体；C7-4 依据）；
/// 2. `/mcp` 工具层的调用人事实（租户 + 团队 + 设备）——**不携带任何个人
///    principal**，这是 C-6「团队凭据不能执行正式人工决策」的结构性保证。
#[derive(Debug, Clone, Copy)]
pub struct TeamCredentialActor {
    /// 凭据所属租户（与设备同租户，复合外键保证）。
    pub tenant_id: Uuid,
    /// 凭据归属的团队（`devenv.device.owner_team_id`，解析层已核对存在）。
    pub team_id: Uuid,
    /// 登记设备（Client 身份；`lease_client_id` / 归因用）。
    pub device_id: Uuid,
}

/// MCP 请求级的调用主体（DEV-TASK-084：人类或团队凭据）。
#[derive(Debug, Clone)]
pub enum CallerSubject {
    /// 经过认证的真人（存量通道，行为不变）。
    Human(HumanActor),
    /// 团队凭据（DEV-TASK-084）：无任何个人主体，授权记录 = 团队归属行
    ///（OD-02 定性；仅 `/mcp` 工具层生效）。
    TeamCredential(TeamCredentialActor),
}

/// MCP 请求级：调用主体 + 设备声明。由 pm-mcp 的 `caller_from_ctx` 组装——**只读
/// extensions，不访问数据库**。
#[derive(Debug, Clone)]
pub struct CallerContext {
    pub subject: CallerSubject,
    pub device: DeviceClaim,
    /// 凭据通道（V-05-1）；真人 JWT 通道恒 None。
    pub client_channel: Option<ClientChannel>,
}

impl CallerContext {
    /// 真人通道构造（存量签名不变；既有测试与调用点零改动）。
    pub fn new(human: HumanActor, device: DeviceClaim) -> Self {
        Self {
            subject: CallerSubject::Human(human),
            device,
            client_channel: None,
        }
    }

    /// 团队凭据通道构造（DEV-TASK-084；`caller_from_ctx` 识别标记时用）。
    pub fn team_credential(actor: TeamCredentialActor, device: DeviceClaim) -> Self {
        Self {
            subject: CallerSubject::TeamCredential(actor),
            device,
            client_channel: None,
        }
    }

    /// 凭据通道构造（`caller_from_ctx` 用；真人通道不受影响）。
    pub fn with_client_channel(mut self, channel: ClientChannel) -> Self {
        self.client_channel = Some(channel);
        self
    }

    /// 已校验的设备 id（若有）。
    pub fn claimed_device_id(&self) -> Option<Uuid> {
        self.device.claimed_device_id
    }

    /// 真人主体（团队凭据恒 `None`——结构性保证，不伪造人类主体）。
    pub fn human(&self) -> Option<&HumanActor> {
        match &self.subject {
            CallerSubject::Human(human) => Some(human),
            CallerSubject::TeamCredential(_) => None,
        }
    }

    /// 团队凭据主体（真人通道恒 `None`）。
    pub fn team_credential_actor(&self) -> Option<&TeamCredentialActor> {
        match &self.subject {
            CallerSubject::Human(_) => None,
            CallerSubject::TeamCredential(actor) => Some(actor),
        }
    }

    /// 调用人租户（两种主体都携带；工具层取租户一律走这里）。
    pub fn tenant_id(&self) -> Uuid {
        match &self.subject {
            CallerSubject::Human(human) => human.tenant_id,
            CallerSubject::TeamCredential(actor) => actor.tenant_id,
        }
    }

    /// 人类 principal（团队凭据恒 `None`）。正式人工决策工具据此取
    /// `confirmed_by` / `vetoed_by`——团队分支上**根本不存在**（C-6）。
    pub fn human_principal_id(&self) -> Option<Uuid> {
        self.human().map(|human| human.principal_id)
    }
}
