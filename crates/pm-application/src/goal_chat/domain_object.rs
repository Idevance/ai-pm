//! Domain Context 正式领域对象读取（DEV-TASK-119；契约 V0.1 §2）。
//!
//! 权威契约：dev-ai-om `docs/设计/HCI-01-Goal-chat-Domain-Context-数据契约与工作认知刷新-V0.1.md`。
//!
//! - 正式领域对象来自权威来源，**每次读取实时解析**，Goal-chat 不落第二份权威数据
//!   （HCI-24；Owner 契约：并列展示，不是把工作认知转换成正式对象的流程）。
//! - 解析器注册表按 authority 分派；alpha 注册：`delivery`（ai-pm 自有交付域，
//!   真实解析 requirement/work_package）与 `kb`/`pc`/`projc`（认知域权威在
//!   congition，alpha 未接通 → 显式 unavailable，不伪造）。
//! - 解析失败分两层：权威侧显式不可用（对象不存在/权威源未接通）→ 对象仍以身份
//!   出现并携带 unavailable_reason；解析通道故障（DB 错误）→ 列表 integrity=partial，
//!   不让单个对象毁掉整个视图。未注册 authority → 404 不猜测。
//! - **TB-006 披露**：alpha 解析全部进程内完成，不发起任何跨仓库调用；congition
//!   读侧接入须待协议定案（目录预留位 IVP-KB/PC/PROJC-SERVICE-001）。

use std::collections::HashMap;
use std::sync::Arc;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sqlx::PgPool;
use uuid::Uuid;

use super::{load_goal_chat, ActingPrincipal, GoalChatError};

/// 认知域权威源未接通的统一机器原因码（契约 §2.2）。
pub const REASON_SOURCE_NOT_CONNECTED: &str = "authoritative_source_not_connected";
/// 权威侧查无此对象（含 object_id 非法形态）。**OwnerScope 归属校验失败与
/// 真实不存在共用此码**——统一不泄露语义：跨 Project/未链接 Product 的对象
/// 与不存在的 UUID 在响应上不可区分，不返回标题/状态/版本/时间。
pub const REASON_OBJECT_NOT_FOUND: &str = "domain_object_not_found";
/// 解析通道故障（DB 错误；列表降级 partial 时使用）。
pub const REASON_UNRESOLVABLE: &str = "domain_object_unresolvable";

/// Domain Object 解析的授权上下文（GoalChat OwnerScope 绑定，P1 修复）。
///
/// 授权边界 = `GoalChat → OwnerScope → Resolver → 权威数据`：任何正式领域对象
/// 的解析都必须经此上下文校验对象归属，**不允许只按 tenant_id + object_id
/// 读取**（同租户跨 Project 泄露）。resolver 签名强制携带 scope，调用方漏传
/// 即编译失败——不可绕过。绑定调用方提供的 UUID 不是安全保障，归属判定在
/// resolver 的 SQL 谓词内完成。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DomainObjectScope {
    /// Project-scoped GoalChat：仅可解析归属该 Project 的 delivery 对象。
    Project(Uuid),
    /// Product-scoped GoalChat：仅可解析其 Project 与该 Product 存在
    /// `core.product_project_link` 正式关联（同租户）的 delivery 对象。
    Product(Uuid),
}

impl DomainObjectScope {
    /// 从 GoalChat 聚合根 owner 列构造（DB XOR CHECK 保证恰一侧非空；
    /// 双空 = 不变量破坏，fail-closed 统一 404）。
    pub fn from_goal_chat(
        owner_project_id: Option<Uuid>,
        owner_product_id: Option<Uuid>,
    ) -> Result<Self, GoalChatError> {
        match (owner_project_id, owner_product_id) {
            (Some(project_id), _) => Ok(Self::Project(project_id)),
            (None, Some(product_id)) => Ok(Self::Product(product_id)),
            (None, None) => Err(GoalChatError::NotFound("owner_scope_not_found")),
        }
    }

    /// 查询 GoalChat owner 列并构造（刷新 worker 路径用：claim 后按
    /// tenant + goal_chat_id 现取，不信任调用方携带的任何 scope）。
    pub async fn load_for_goal_chat(
        pool: &PgPool,
        tenant_id: Uuid,
        goal_chat_id: Uuid,
    ) -> Result<Self, GoalChatError> {
        let row: Option<(Option<Uuid>, Option<Uuid>)> = sqlx::query_as(
            "SELECT owner_project_id, owner_product_id \
               FROM goal_chat.goal_chat \
              WHERE tenant_id = $1 AND id = $2",
        )
        .bind(tenant_id)
        .bind(goal_chat_id)
        .fetch_optional(pool)
        .await?;
        let (project, product) = row.ok_or(GoalChatError::NotFound("goal_chat_not_found"))?;
        Self::from_goal_chat(project, product)
    }
}

/// 对象身份三元组（可视化契约 V0.1 §3.1；canonical 小写，`/` 为分隔符）。
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct DomainObjectRef {
    pub authority: String,
    pub object_type: String,
    pub object_id: String,
}

impl DomainObjectRef {
    /// canonical 字符串（`<authority>/<object_type>/<object_id>`）。
    pub fn canonical(&self) -> String {
        format!("{}/{}/{}", self.authority, self.object_type, self.object_id)
    }

    /// 形状校验（与 0078 DB CHECK 同规则；不校验 authority 是否已注册——
    /// 绑定时允许权威源未接通）。
    pub fn validate(&self) -> Result<(), GoalChatError> {
        let segment_ok = |s: &str| {
            let mut chars = s.chars();
            matches!(chars.next(), Some(c) if c.is_ascii_lowercase())
                && chars
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '-')
        };
        if !segment_ok(&self.authority)
            || !segment_ok(&self.object_type)
            || self.object_id.trim().is_empty()
            || self.object_id.contains('/')
        {
            return Err(GoalChatError::Validation("invalid_domain_object_ref"));
        }
        Ok(())
    }
}

/// 权威侧对象自身业务生命周期（只读透传 code/label；前端不解释——可视化契约 §5.1）。
#[derive(Debug, Clone, Serialize)]
pub struct LifecycleStatus {
    pub code: String,
    pub label: Option<String>,
}

/// 单对象可用性（权威侧显式声明；缺省 available）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Availability {
    Available,
    Unavailable,
}

/// 权威数据视图（契约 §2.3；与可视化契约 DomainObjectData 对齐，snake_case）。
#[derive(Debug, Clone, Serialize)]
pub struct ResolvedDomainObject {
    pub r#ref: DomainObjectRef,
    pub title: String,
    pub summary: Option<String>,
    pub lifecycle_status: Option<LifecycleStatus>,
    pub authority_version: Option<String>,
    pub last_updated_at: Option<DateTime<Utc>>,
    pub availability: Availability,
    /// availability=unavailable 时的机器原因码（authoritative_source_not_connected /
    /// domain_object_not_found / domain_object_unresolvable）。
    pub unavailable_reason: Option<&'static str>,
}

/// 解析器错误。`Unavailable` 是**成功的解析**（报告不可用事实），不中断列表；
/// `Db` 是通道故障。
#[derive(Debug, thiserror::Error)]
pub enum ResolverError {
    #[error("{0}")]
    Unavailable(&'static str),
    #[error(transparent)]
    Db(#[from] sqlx::Error),
}

/// 权威解析器端口（按 authority 分派；congition 读协议定案后新增实现即接入点）。
/// **签名强制携带 [`DomainObjectScope`]**——归属校验是 resolver 的义务，
/// 调用方无法绕过（P1 修复：编译期强制，不是入口的一次性 UUID 检查）。
#[async_trait::async_trait]
pub trait DomainObjectResolver: Send + Sync {
    fn authority(&self) -> &'static str;
    async fn resolve(
        &self,
        pool: &PgPool,
        tenant_id: Uuid,
        scope: &DomainObjectScope,
        r#ref: &DomainObjectRef,
    ) -> Result<ResolvedDomainObject, ResolverError>;
}

/// alpha 的 `delivery` 权威域解析器：ai-pm 自有交付域权威表直读（真实
/// revision/updated_at；验收 2 的真实权威来源）。
///
/// 归属谓词（P1 修复；统一不泄露——归属失败与不存在共用
/// [`REASON_OBJECT_NOT_FOUND`]，不返回任何对象字段）：
/// - Project scope：`project_id = <scope project>`；
/// - Product scope：对象所属 Project 与 scope Product 存在
///   `core.product_project_link`（0038，UNIQUE pair + 同租户 FK）正式关联
///   ——delivery 模型本身无 Product 归属列，该链接表是 schema 中唯一正式
///   Product↔Project 关系；未关联 = fail-closed。
struct DeliveryResolver;

#[async_trait::async_trait]
impl DomainObjectResolver for DeliveryResolver {
    fn authority(&self) -> &'static str {
        "delivery"
    }

    async fn resolve(
        &self,
        pool: &PgPool,
        tenant_id: Uuid,
        scope: &DomainObjectScope,
        r#ref: &DomainObjectRef,
    ) -> Result<ResolvedDomainObject, ResolverError> {
        match r#ref.object_type.as_str() {
            "requirement" => {
                self.resolve_requirement(pool, tenant_id, scope, r#ref)
                    .await
            }
            "work_package" => {
                self.resolve_work_package(pool, tenant_id, scope, r#ref)
                    .await
            }
            _ => Ok(unavailable(r#ref.clone(), REASON_OBJECT_NOT_FOUND)),
        }
    }
}

impl DeliveryResolver {
    async fn resolve_requirement(
        &self,
        pool: &PgPool,
        tenant_id: Uuid,
        scope: &DomainObjectScope,
        r#ref: &DomainObjectRef,
    ) -> Result<ResolvedDomainObject, ResolverError> {
        // delivery.requirement（0001）：title/lifecycle_status/row_revision/updated_at。
        let Ok(object_id) = Uuid::parse_str(&r#ref.object_id) else {
            return Ok(unavailable(r#ref.clone(), REASON_OBJECT_NOT_FOUND));
        };
        let row: Option<(String, String, i64, DateTime<Utc>)> = match scope {
            DomainObjectScope::Project(project_id) => {
                sqlx::query_as(
                    "SELECT title, lifecycle_status, row_revision, updated_at \
                   FROM delivery.requirement \
                  WHERE tenant_id = $1 AND id = $2 AND project_id = $3",
                )
                .bind(tenant_id)
                .bind(object_id)
                .bind(project_id)
                .fetch_optional(pool)
                .await?
            }
            DomainObjectScope::Product(product_id) => {
                sqlx::query_as(
                    "SELECT r.title, r.lifecycle_status, r.row_revision, r.updated_at \
                   FROM delivery.requirement r \
                  WHERE r.tenant_id = $1 AND r.id = $2 \
                    AND EXISTS (SELECT 1 FROM core.product_project_link l \
                                 WHERE l.tenant_id = r.tenant_id \
                                   AND l.product_id = $3 \
                                   AND l.project_id = r.project_id)",
                )
                .bind(tenant_id)
                .bind(object_id)
                .bind(product_id)
                .fetch_optional(pool)
                .await?
            }
        };
        let Some((title, lifecycle, revision, updated_at)) = row else {
            return Ok(unavailable(r#ref.clone(), REASON_OBJECT_NOT_FOUND));
        };
        Ok(ResolvedDomainObject {
            r#ref: r#ref.clone(),
            title,
            // requirement 无摘要列——不虚构（契约 §2.3）。
            summary: None,
            lifecycle_status: Some(LifecycleStatus {
                code: lifecycle,
                label: None,
            }),
            authority_version: Some(revision.to_string()),
            last_updated_at: Some(updated_at),
            availability: Availability::Available,
            unavailable_reason: None,
        })
    }

    async fn resolve_work_package(
        &self,
        pool: &PgPool,
        tenant_id: Uuid,
        scope: &DomainObjectScope,
        r#ref: &DomainObjectRef,
    ) -> Result<ResolvedDomainObject, ResolverError> {
        // delivery.work_package（0068）：code/status/revision/updated_at；title=code
        //（正文富化属 document store 接入，契约 R-2 未做）。
        let Ok(object_id) = Uuid::parse_str(&r#ref.object_id) else {
            return Ok(unavailable(r#ref.clone(), REASON_OBJECT_NOT_FOUND));
        };
        let row: Option<(String, String, i64, DateTime<Utc>)> = match scope {
            // DEV-TASK-140（0077）：WP 无 project 列（Product-owned）。Project
            // 侧视图 = 经 active Product–Project link 关联到本 Project 的 WP；
            // Product 侧 = owner Product 直接谓词（V0.15 §2.2/§3：link 语义、
            // Product 上下文聚合读不要求 Project ACL）。
            DomainObjectScope::Project(project_id) => {
                sqlx::query_as(
                    "SELECT w.code, w.status, w.revision, w.updated_at \
                   FROM delivery.work_package w \
                  WHERE w.tenant_id = $1 AND w.id = $2 \
                    AND EXISTS (SELECT 1 FROM core.product_project_link l \
                                 WHERE l.tenant_id = w.tenant_id \
                                   AND l.project_id = $3 \
                                   AND l.product_id = w.product_id \
                                   AND l.withdrawn_at IS NULL)",
                )
                .bind(tenant_id)
                .bind(object_id)
                .bind(project_id)
                .fetch_optional(pool)
                .await?
            }
            DomainObjectScope::Product(product_id) => {
                sqlx::query_as(
                    "SELECT w.code, w.status, w.revision, w.updated_at \
                   FROM delivery.work_package w \
                  WHERE w.tenant_id = $1 AND w.id = $2 \
                    AND w.product_id = $3",
                )
                .bind(tenant_id)
                .bind(object_id)
                .bind(product_id)
                .fetch_optional(pool)
                .await?
            }
        };
        let Some((code, status, revision, updated_at)) = row else {
            return Ok(unavailable(r#ref.clone(), REASON_OBJECT_NOT_FOUND));
        };
        Ok(ResolvedDomainObject {
            r#ref: r#ref.clone(),
            title: code,
            summary: None,
            lifecycle_status: Some(LifecycleStatus {
                code: status,
                label: None,
            }),
            authority_version: Some(revision.to_string()),
            last_updated_at: Some(updated_at),
            availability: Availability::Available,
            unavailable_reason: None,
        })
    }
}

/// 认知域权威（kb/pc/projc）的显式不可用解析器：权威本体在 congition，
/// alpha 未接通（无读侧协议，TB-006）——如实报告，不伪造数据。
struct UnavailableAuthorityResolver {
    label: &'static str,
}

#[async_trait::async_trait]
impl DomainObjectResolver for UnavailableAuthorityResolver {
    fn authority(&self) -> &'static str {
        self.label
    }

    async fn resolve(
        &self,
        _pool: &PgPool,
        _tenant_id: Uuid,
        _scope: &DomainObjectScope,
        _ref: &DomainObjectRef,
    ) -> Result<ResolvedDomainObject, ResolverError> {
        Err(ResolverError::Unavailable(REASON_SOURCE_NOT_CONNECTED))
    }
}

fn unavailable(r#ref: DomainObjectRef, reason: &'static str) -> ResolvedDomainObject {
    ResolvedDomainObject {
        r#ref,
        title: String::new(),
        summary: None,
        lifecycle_status: None,
        authority_version: None,
        last_updated_at: None,
        availability: Availability::Unavailable,
        unavailable_reason: Some(reason),
    }
}

/// 解析器注册表（authority → resolver）。alpha 默认集见 [`ResolverRegistry::alpha_default`]。
#[derive(Clone)]
pub struct ResolverRegistry {
    resolvers: Arc<HashMap<&'static str, Arc<dyn DomainObjectResolver>>>,
}

impl ResolverRegistry {
    pub fn alpha_default() -> Self {
        let mut resolvers: HashMap<&'static str, Arc<dyn DomainObjectResolver>> = HashMap::new();
        resolvers.insert("delivery", Arc::new(DeliveryResolver));
        for label in ["kb", "pc", "projc"] {
            resolvers.insert(label, Arc::new(UnavailableAuthorityResolver { label }));
        }
        Self {
            resolvers: Arc::new(resolvers),
        }
    }

    /// congition 读侧接通构造（DEV-TASK-187）：kb/pc/projc 解析器经
    /// [`super::context_provider::CognitionReadPort`] 出站；port 缺配置时
    /// provider 调用自身返回 Unavailable（fail-closed，不伪造）。
    pub fn with_port(port: std::sync::Arc<dyn super::context_provider::CognitionReadPort>) -> Self {
        let mut resolvers: HashMap<&'static str, Arc<dyn DomainObjectResolver>> = HashMap::new();
        resolvers.insert("delivery", Arc::new(DeliveryResolver));
        resolvers.insert(
            "kb",
            Arc::new(super::context_provider::KbAuthorityResolver { port: port.clone() }),
        );
        resolvers.insert(
            "pc",
            Arc::new(super::context_provider::PcAuthorityResolver { port: port.clone() }),
        );
        resolvers.insert(
            "projc",
            Arc::new(super::context_provider::ProjcAuthorityResolver { port }),
        );
        Self {
            resolvers: Arc::new(resolvers),
        }
    }

    pub(crate) fn get(
        &self,
        authority: &str,
    ) -> Result<&Arc<dyn DomainObjectResolver>, GoalChatError> {
        self.resolvers
            .get(authority)
            .ok_or_else(|| GoalChatError::NotFound("unknown_domain_object_authority"))
    }

    /// 单对象解析。**必须携带 GoalChat OwnerScope**（P1：归属校验在 resolver
    /// 内完成，调用方无法绕过）。未注册 authority → 404
    /// `unknown_domain_object_authority`。
    pub async fn resolve(
        &self,
        pool: &PgPool,
        tenant_id: Uuid,
        scope: &DomainObjectScope,
        r#ref: &DomainObjectRef,
    ) -> Result<ResolvedDomainObject, GoalChatError> {
        let resolver = self.get(&r#ref.authority)?;
        match resolver.resolve(pool, tenant_id, scope, r#ref).await {
            Ok(resolved) => Ok(resolved),
            Err(ResolverError::Unavailable(reason)) => Ok(unavailable(r#ref.clone(), reason)),
            Err(ResolverError::Db(e)) => Err(GoalChatError::from(e)),
        }
    }
}

/// 列表视图：对象数组 + 对象通道完整性（可视化契约 §9.2 listObjects 形状）。
#[derive(Debug, Clone, Serialize)]
pub struct DomainObjectListView {
    pub objects: Vec<ResolvedDomainObject>,
    /// complete = 每个绑定引用都完成解析（含显式 unavailable）；
    /// partial = 至少一个引用解析通道故障（以 REASON_UNRESOLVABLE 占位呈现）。
    pub integrity: &'static str,
}

// ───────────────────────────────── 服务入口（REST 与刷新共用）

/// Subject 归属校验（与 workspace.rs get_workspace 同模式；统一 404 不泄露）。
pub(crate) async fn ensure_subject_in_goal_chat(
    pool: &PgPool,
    tenant_id: Uuid,
    goal_chat_id: Uuid,
    subject_id: Uuid,
) -> Result<(), GoalChatError> {
    let ok: Option<bool> = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM goal_chat.subject \
              WHERE tenant_id = $1 AND goal_chat_id = $2 AND id = $3)",
    )
    .bind(tenant_id)
    .bind(goal_chat_id)
    .bind(subject_id)
    .fetch_one(pool)
    .await?;
    if ok.unwrap_or(false) {
        Ok(())
    } else {
        Err(GoalChatError::NotFound("subject_not_found"))
    }
}

/// 当前 Subject 的正式领域对象列表 = 该 Subject 全部 `active` 激活引用逐一实时解析。
/// 空绑定 → 空列表（显式空态；验收 12：不自动生成对象）。
pub async fn list_domain_objects(
    pool: &PgPool,
    acting: &ActingPrincipal<'_>,
    goal_chat_id: Uuid,
    subject_id: Uuid,
    registry: &ResolverRegistry,
) -> Result<DomainObjectListView, GoalChatError> {
    let record = load_goal_chat(pool, acting, goal_chat_id).await?;
    let scope =
        DomainObjectScope::from_goal_chat(record.owner_project_id, record.owner_product_id)?;
    ensure_subject_in_goal_chat(pool, acting.tenant_id, goal_chat_id, subject_id).await?;
    let refs: Vec<(String, String, String)> = sqlx::query_as(
        "SELECT authority, object_type, object_id \
           FROM goal_chat.subject_domain_object_activation \
          WHERE tenant_id = $1 AND goal_chat_id = $2 AND subject_id = $3 \
            AND state = 'active' \
          ORDER BY updated_at DESC, id",
    )
    .bind(acting.tenant_id)
    .bind(goal_chat_id)
    .bind(subject_id)
    .fetch_all(pool)
    .await?;
    let mut objects = Vec::with_capacity(refs.len());
    let mut degraded = false;
    for (authority, object_type, object_id) in refs {
        let r#ref = DomainObjectRef {
            authority,
            object_type,
            object_id,
        };
        let resolver = match registry.get(&r#ref.authority) {
            Ok(resolver) => resolver,
            // DB 内的 ref 形状受 0078 CHECK 约束；未注册 authority 视为通道故障。
            Err(_) => {
                degraded = true;
                objects.push(unavailable(r#ref, REASON_UNRESOLVABLE));
                continue;
            }
        };
        match resolver
            .resolve(pool, acting.tenant_id, &scope, &r#ref)
            .await
        {
            Ok(resolved) => objects.push(resolved),
            Err(ResolverError::Unavailable(reason)) => {
                objects.push(unavailable(r#ref, reason));
            }
            // 单对象通道故障降级 partial，不毁整个列表（契约 §2.2）。
            Err(ResolverError::Db(_)) => {
                degraded = true;
                objects.push(unavailable(r#ref, REASON_UNRESOLVABLE));
            }
        }
    }
    Ok(DomainObjectListView {
        objects,
        integrity: if degraded { "partial" } else { "complete" },
    })
}

/// 正式领域对象详情（与列表同一解析路径——身份一致，验收 3；同一 OwnerScope
/// 归属约束，P1）。
pub async fn get_domain_object(
    pool: &PgPool,
    acting: &ActingPrincipal<'_>,
    goal_chat_id: Uuid,
    subject_id: Uuid,
    r#ref: DomainObjectRef,
    registry: &ResolverRegistry,
) -> Result<ResolvedDomainObject, GoalChatError> {
    let record = load_goal_chat(pool, acting, goal_chat_id).await?;
    let scope =
        DomainObjectScope::from_goal_chat(record.owner_project_id, record.owner_product_id)?;
    ensure_subject_in_goal_chat(pool, acting.tenant_id, goal_chat_id, subject_id).await?;
    registry
        .resolve(pool, acting.tenant_id, &scope, &r#ref)
        .await
}
