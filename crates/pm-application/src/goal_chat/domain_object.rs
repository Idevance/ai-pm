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
//! - **P1-01（DEV-TASK-124/R3）：Product membership 不是 Project ACL。**
//!   `core.product_project_link` 是 Product–Project 关系约束，不是访问授权。
//!   Product-scoped GoalChat 解析关联 Project 的 delivery 对象前，必须以调用者
//!   上下文对该 Project **独立执行**服务端授权（`authz::require_project_member`，
//!   与 Project 入口同一权威口径）；授权失败与不存在共用 not-found 等价响应，
//!   不返回任何对象字段/内容/版本。覆盖 list、detail、refresh comparison 与
//!   worker（刷新创建者身份）全部路径。
//! - **R1（DEV-TASK-125-R1）：locate→authorize→read 三条独立语句的 TOCTOU 关闭。**
//!   三条语句各自隐式事务、各自快照，对象归属在语句间变化时授权检查与最终
//!   读取不一致（check-use 竞态）。修复：Product scope 解析合并为**单事务**，
//!   ① `FOR SHARE` 锁定对象行定位当前归属 Project（锁持有至事务结束，并发
//!   改归属的 UPDATE 被阻塞）；② 同事务对该（已锁定、全程不可变）Project 执行
//!   `authz::require_project_member_on`（与 [`crate::authz::require_project_member`]
//!   同一谓词实现）；③ 最终读取同时绑定 tenant + object + **已授权 Project**，
//!   并在同一语句内原子复断 Product link。并发语义证明见
//!   [`DeliveryResolver::resolve_product_scoped`] 文档；确定性交错测试
//!   （pg_stat_activity 屏障）见 goal_chat_domain_context 测试套件。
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

/// Product-scoped GoalChat 的调用者授权上下文（P1-01）。
///
/// Product membership 只授权 Product-scoped GoalChat 本身；它**不是**任何关联
/// Project 的读授权。解析关联 Project 的 delivery 对象前，resolver 必须以本
/// 上下文对该 Project 独立执行 `authz::require_project_member`（权威 Project
/// 授权口径，与 GoalChat Project 入口一致）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ProductScopeCaller {
    pub principal_id: Uuid,
    /// 通道可见性口径（`auth_mode` 服务端事实源分流，不信任客户端自称）。
    pub caller_scope: crate::authz::CallerScope,
}

impl ProductScopeCaller {
    /// 从服务入口的 acting principal 构造（list/detail 路径）。
    pub fn from_acting(acting: &ActingPrincipal<'_>) -> Self {
        Self {
            principal_id: acting.principal_id,
            caller_scope: crate::authz::CallerScope::from_auth_mode(acting.auth_mode),
        }
    }
}

/// Product scope 的完整解析约束（P1-01）：link 关系 + 调用者授权上下文。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ProductScope {
    pub product_id: Uuid,
    pub caller: ProductScopeCaller,
}

/// Domain Object 解析的授权上下文（GoalChat OwnerScope 绑定，P1 修复）。
///
/// 授权边界 = `GoalChat → OwnerScope → Resolver → 权威数据`：任何正式领域对象
/// 的解析都必须经此上下文校验对象归属，**不允许只按 tenant_id + object_id
/// 读取**（同租户跨 Project 泄露）。resolver 签名强制携带 scope，调用方漏传
/// 即编译失败——不可绕过。绑定调用方提供的 UUID 不是安全保障，归属判定在
/// resolver 的 SQL 谓词内完成。
///
/// P1-01（R3）：Product scope 的 link 仅是关系约束；每个关联 Project 的对象
/// 读取前还须通过 [`ProductScope`] 内调用者上下文的**独立 Project 授权**。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DomainObjectScope {
    /// Project-scoped GoalChat：仅可解析归属该 Project 的 delivery 对象
    ///（调用者对该 Project 的授权已在 GoalChat 入口 `ensure_scope_access`
    /// 服务端执行；对象 project 与 scope 恒等）。
    Project(Uuid),
    /// Product-scoped GoalChat：仅可解析其 Project 与该 Product 存在
    /// `core.product_project_link` 正式关联（同租户）的 delivery 对象，
    /// **且调用者对该 Project 具有独立服务端授权**（P1-01）。
    Product(ProductScope),
}

impl DomainObjectScope {
    /// 从 GoalChat 聚合根 owner 列构造（DB XOR CHECK 保证恰一侧非空；
    /// 双空 = 不变量破坏，fail-closed 统一 404）。
    ///
    /// `caller`：Product scope 必须提供调用者授权上下文（P1-01；缺失 =
    /// 无法执行独立 Project 授权，fail-closed 统一 404，不得以 link 代替授权）。
    /// Project scope 不使用该参数（授权在入口已完成，scope 恒等绑定）。
    pub fn from_goal_chat(
        owner_project_id: Option<Uuid>,
        owner_product_id: Option<Uuid>,
        caller: Option<ProductScopeCaller>,
    ) -> Result<Self, GoalChatError> {
        match (owner_project_id, owner_product_id) {
            (Some(project_id), _) => Ok(Self::Project(project_id)),
            (None, Some(product_id)) => {
                let caller = caller.ok_or(GoalChatError::NotFound("owner_scope_not_found"))?;
                Ok(Self::Product(ProductScope { product_id, caller }))
            }
            (None, None) => Err(GoalChatError::NotFound("owner_scope_not_found")),
        }
    }

    /// 查询 GoalChat owner 列并构造（刷新 worker 路径用：claim 后按
    /// tenant + goal_chat_id 现取，不信任调用方携带的任何 scope；调用者
    /// 上下文由 worker 以刷新单创建者身份提供，P1-01）。
    pub async fn load_for_goal_chat(
        pool: &PgPool,
        tenant_id: Uuid,
        goal_chat_id: Uuid,
        caller: Option<ProductScopeCaller>,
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
        Self::from_goal_chat(project, product, caller)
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
/// - Project scope：`project_id = <scope project>`（单条绑定语句，原子）；
/// - Product scope（P1-01/R1 事务化三步，fail-closed）：见
///   [`DeliveryResolver::resolve_product_scoped`]——① FOR SHARE 锁行定位归属；
///   ② 同事务独立执行调用者 Project 授权（**link 不是 ACL**，Product
///   membership 不构成任何关联 Project 的读授权）；③ 绑定已授权 Project +
///   link 原子复断的最终读取。任一失败 = not-found 等价（不泄露对象字段/
///   内容/版本）；授权判定 DB 故障 = 通道故障（列表降级 partial）。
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
    /// Product scope 原子解析驱动（P1-01 + R1，DEV-TASK-125-R1）。
    ///
    /// 把「定位归属 → 独立授权 → 读取字段」从三条独立隐式事务语句合并为
    /// **单事务**，以对象行 `FOR SHARE` 锁关闭 check-use 竞态。并发语义证明：
    ///
    /// 1. **锁窗口**：① 语句 `FOR SHARE` 锁定对象行并持有至事务结束——任何并发
    ///    `UPDATE <表> SET project_id`（改归属）在本事务 commit/rollback 前被
    ///    阻塞；②③ 因此看到的 `project_id` 与 ① 锁定的恒等，不存在
    ///    「定位 Project A → 授权 A → 读取时已改属 B」的窗口。
    /// 2. **先提交的改属**：改归属事务先于 ① 提交 → ① 按最新已提交行版本求值
    ///    （READ COMMITTED；FOR SHARE 锁等待唤醒后重估谓词），授权即针对
    ///    **新归属 Project** 执行——调用者未授权 → fail-closed not-found。
    /// 3. **授权口径**：② 与 ① 同事务，经 [`crate::authz::require_project_member_on`]
    ///    执行（与 [`crate::authz::require_project_member`] 同一谓词实现，无第二套
    ///    口径）；授权对象 = ① 锁定的 Project，最终读取绑定该已授权 Project。
    /// 4. **最终读取**：③ 同事务单语句同时约束 tenant + object + **已授权
    ///    Project**，并在同一语句内原子复断 `core.product_project_link`
    ///    （link 在锁窗口内被删除 → 读取失败 = not-found，fail-closed）。
    /// 5. **fail-closed**：对象不存在 / 未授权 / link 失效统一 not-found 等价
    ///    （零字段零版本）；无捕获降级、无 fallback。事务只读（FOR SHARE +
    ///    SELECT），无写锁升级；SHARE 锁相容，并发解析同一对象互不阻塞。
    async fn resolve_product_scoped(
        &self,
        pool: &PgPool,
        tenant_id: Uuid,
        product: &ProductScope,
        object_id: Uuid,
        locate_sql: &str,
        read_sql: &str,
    ) -> Result<Option<(String, String, i64, DateTime<Utc>)>, ResolverError> {
        let mut tx = pool.begin().await?;
        // ① 定位并锁定对象当前行（project_id 在本事务内不可变）。
        let project_id: Option<Uuid> = sqlx::query_scalar(locate_sql)
            .bind(tenant_id)
            .bind(object_id)
            .fetch_optional(&mut *tx)
            .await?;
        let Some(project_id) = project_id else {
            // 对象不存在（tx 回滚释放行锁；与归属失败统一 not-found 等价）。
            return Ok(None);
        };
        // ② 同事务对该已锁定 Project 独立执行授权（require_project_member 同口径）。
        match crate::authz::require_project_member_on(
            &mut *tx,
            product.caller.principal_id,
            tenant_id,
            project_id,
            product.caller.caller_scope,
        )
        .await
        {
            Ok(()) => {}
            Err(
                crate::authz::AuthzError::NotMember | crate::authz::AuthzError::ExecutorMissing,
            ) => {
                return Ok(None);
            }
            Err(crate::authz::AuthzError::Db(msg)) => {
                return Err(ResolverError::Db(sqlx::Error::Protocol(msg)));
            }
        }
        // ③ 最终读取：tenant + object + 已授权 Project 三重绑定 + link 原子复断。
        let row: Option<(String, String, i64, DateTime<Utc>)> = sqlx::query_as(read_sql)
            .bind(tenant_id)
            .bind(object_id)
            .bind(project_id)
            .bind(product.product_id)
            .fetch_optional(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(row)
    }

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
            DomainObjectScope::Product(product) => {
                // P1-01/R1（DEV-TASK-125-R1）：单事务 + FOR SHARE 关闭
                // locate→authorize→read 的 TOCTOU；授权与最终读取绑定同一
                // （已锁定）Project，link 并入最终读取原子复断（并发语义见
                // resolve_product_scoped 文档）。
                self.resolve_product_scoped(
                    pool,
                    tenant_id,
                    product,
                    object_id,
                    "SELECT project_id FROM delivery.requirement \
                      WHERE tenant_id = $1 AND id = $2 FOR SHARE",
                    "SELECT r.title, r.lifecycle_status, r.row_revision, r.updated_at \
                   FROM delivery.requirement r \
                  WHERE r.tenant_id = $1 AND r.id = $2 AND r.project_id = $3 \
                    AND EXISTS (SELECT 1 FROM core.product_project_link l \
                                 WHERE l.tenant_id = r.tenant_id \
                                   AND l.product_id = $4 \
                                   AND l.project_id = r.project_id)",
                )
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
            DomainObjectScope::Project(project_id) => {
                sqlx::query_as(
                    "SELECT code, status, revision, updated_at \
                   FROM delivery.work_package \
                  WHERE tenant_id = $1 AND id = $2 AND project_id = $3",
                )
                .bind(tenant_id)
                .bind(object_id)
                .bind(project_id)
                .fetch_optional(pool)
                .await?
            }
            DomainObjectScope::Product(product) => {
                // P1-01/R1：与 requirement 同款事务化驱动（单事务 + FOR SHARE +
                // 授权绑定 + link 原子复断，见 resolve_product_scoped）。
                self.resolve_product_scoped(
                    pool,
                    tenant_id,
                    product,
                    object_id,
                    "SELECT project_id FROM delivery.work_package \
                      WHERE tenant_id = $1 AND id = $2 FOR SHARE",
                    "SELECT r.code, r.status, r.revision, r.updated_at \
                   FROM delivery.work_package r \
                  WHERE r.tenant_id = $1 AND r.id = $2 AND r.project_id = $3 \
                    AND EXISTS (SELECT 1 FROM core.product_project_link l \
                                 WHERE l.tenant_id = r.tenant_id \
                                   AND l.product_id = $4 \
                                   AND l.project_id = r.project_id)",
                )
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

    fn get(&self, authority: &str) -> Result<&Arc<dyn DomainObjectResolver>, GoalChatError> {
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
    // P1-01：Product scope 解析必须携带调用者授权上下文（每个关联 Project 的
    // 对象读取前独立执行服务端 Project 授权）。
    let scope = DomainObjectScope::from_goal_chat(
        record.owner_project_id,
        record.owner_product_id,
        Some(ProductScopeCaller::from_acting(acting)),
    )?;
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
    // P1-01：与列表同一调用者授权上下文（详情与列表同一边界）。
    let scope = DomainObjectScope::from_goal_chat(
        record.owner_project_id,
        record.owner_product_id,
        Some(ProductScopeCaller::from_acting(acting)),
    )?;
    ensure_subject_in_goal_chat(pool, acting.tenant_id, goal_chat_id, subject_id).await?;
    registry
        .resolve(pool, acting.tenant_id, &scope, &r#ref)
        .await
}
