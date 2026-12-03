//! Visualization Artifact 生命周期与审批流程（V0-2 + artifact-service 接线）。
//!
//! 依据 13 号数据模型设计 §4/§6 与 ADR-ART-001 / viz-27 集成边界：
//! - **状态机（业务权威）留在本地**：artifact / approval 两台状态机、乐观并发
//!   双锚（target_hash + expected_version_no）照旧落 `viz.*`；
//! - **产物正身迁往 smark-artifact-service**：draft 创建 = 服务建 Artifact +
//!   建 pending 版本会话；审批通过 = 服务 commitVersion + setCurrentVersion
//!   （发布 = 服务当前指针切换）。本地 `viz.artifact` 只保留业务投影行
//!   （slot / version_no / 审批状态 / spec_hash / source_hash）+ 服务引用列
//!   （`service_artifact_id` / `service_version_id`，迁移 0061）；
//! - `mark_stale` / `/refresh` 是纯本地状态（服务无 stale 概念）。
//!
//! ## 服务通道（port / adapter，与 sem_execution 同款形态）
//!
//! 本模块定义窄端口 [`ArtifactPublisher`]（DTO 全为本域类型，不含 SDK 类型）；
//! `pm-infrastructure` 用 `artifact-client::DelegatingClient` 实现之
//! （`artifact_publisher.rs`）。端口未装配（服务未配置）时写路径返回
//! [`VizError::ServiceNotConfigured`]——**fail-closed，不 mock、不降级为本地-only**。
//!
//! ## 一致性与失败顺序
//!
//! - `create_draft`：先服务后本地——服务失败则本地零写入；服务成功而本地
//!   入库失败会留下服务侧孤儿 Artifact（幂等键 = slot_key，重试解析为
//!   ExistingKey，不会重复建）；
//! - `decide_approval(approve)`：本地校验（pending / 双锚）通过后、落裁决前，
//!   调服务 publish；服务失败 → 本地事务回滚，审批保持 pending 可重试；
//!   服务成功而本地提交失败 → 服务版本已 ready 但本地仍 draft（残余窗口，
//!   重试会被服务端 pending→ready 幂等性拒绝，需人工对账）。
//!
//! ## 状态机（库级触发器兜底，本模块是入口）
//!
//! - `draft → published`：审批通过（或免审批槽位直接发布）；
//! - `published → stale`：stale 检测命中（不自动重渲染）；
//! - `draft → rejected`：审批拒绝（reason 必填）；
//! - **published 不可回退、spec 不可改写；stale 是终态**（触发器强制）。
//!
//! ## 错误语义（对齐仓库惯例）
//!
//! - 不存在 / 跨属主 → `NotFound`（404 同形，不泄露存在性）；
//! - 哈希漂移 / pending 冲突 / 终态重审 → `Conflict`（409）；
//! - 校验失败 → `Validation`（400）；
//! - 服务未配置 → `ServiceNotConfigured`（503）；服务调用失败 → `Service`（502）。

use async_trait::async_trait;
use sqlx::PgPool;
use uuid::Uuid;

use crate::actor::AuditActor;
use crate::pm_write::audit::append_audit;

// ───────────────────────────────────────────── 服务端口（port）

/// draft 阶段的服务侧请求（createArtifact + createVersionSession 合并意图）。
#[derive(Debug, Clone)]
pub struct ServiceDraftRequest {
    pub tenant_id: Uuid,
    pub project_id: Uuid,
    /// 实际用户标识（服务 Grant.subject；AI-PM 用 principal_id 字符串形态）。
    pub subject: String,
    /// LMMS 数字租户标识（来源追溯 & 对象面路由；`core.tenant.external_key` 镜像）。
    pub lmms_tid: Option<String>,
    /// 服务侧 artifact_key——AI-PM 语义 = slot_key（每槽位一个服务 Artifact，
    /// 版本在服务侧累积；重复 draft 解析为 ExistingKey，不重复建）。
    pub artifact_key: String,
    /// 服务侧显示名。
    pub name: String,
    /// 服务侧 artifact 类型（AI-PM 固定 `visualization`）。
    pub artifact_type: String,
    /// 版本来源格式（AI-PM 固定 `viz-spec-json`）。
    pub source_format: String,
    /// spec 指纹（本地 spec_hash，透传服务作完整性锚）。
    pub source_sha256: String,
    /// 完整 VizSpec JSON（用于上传 file-service 源对象与触发 SeeCode 渲染生成）。
    pub spec: serde_json::Value,
}

/// 发布阶段的服务侧请求（commitVersion + setCurrentVersion 合并意图）。
#[derive(Debug, Clone)]
pub struct ServicePublishRequest {
    pub tenant_id: Uuid,
    pub project_id: Uuid,
    pub subject: String,
    pub lmms_tid: Option<String>,
    pub service_artifact_id: Uuid,
    pub service_version_id: Uuid,
}

/// 正身读取的服务侧请求（授权上下文 + 目标版本）。
#[derive(Debug, Clone)]
pub struct ServiceSpecRequest {
    pub tenant_id: Uuid,
    pub project_id: Uuid,
    pub subject: String,
    pub lmms_tid: Option<String>,
    pub service_artifact_id: Uuid,
    pub service_version_id: Uuid,
}

/// 渲染产物读取请求（代理前端 `GET .../outputs/{format}`）。
#[derive(Debug, Clone)]
pub struct ServiceOutputRequest {
    pub tenant_id: Uuid,
    pub project_id: Uuid,
    pub subject: String,
    pub lmms_tid: Option<String>,
    pub service_artifact_id: Uuid,
    pub service_version_id: Uuid,
    pub format: String,
}

/// 渲染产物字节与 MIME。
#[derive(Debug, Clone)]
pub struct ServiceOutputPayload {
    pub bytes: Vec<u8>,
    pub content_type: String,
}

/// 服务侧正身引用（迁移 0061 的 `viz.artifact` 两列的来源）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServiceArtifactRef {
    pub service_artifact_id: Uuid,
    pub service_version_id: Uuid,
}

/// 服务通道错误（对齐 `SemPortError` 的分类形态；重试决策在调用方）。
#[derive(Debug, thiserror::Error)]
pub enum ArtifactServiceError {
    /// 服务明确拒绝（契约错误信封）。
    #[error("artifact service rejected: {0}")]
    Rejected(String),
    /// 服务侧冲突（版本已 commit、当前指针乐观锚漂移等）。
    #[error("artifact service conflict: {0}")]
    Conflict(String),
    /// 传输/临时类失败（网络、鉴权、限流等）。
    #[error("artifact service transport failure: {0}")]
    Transport(String),
    /// 客户端装配配置错误（base_url、签名密钥等）。
    #[error("artifact service configuration error: {0}")]
    Config(String),
}

/// Artifact 服务通道端口——产物正身的创建 / 发布 / 正身读取。
///
/// 实现在 `pm-infrastructure`（`artifact_client::DelegatingClient` 适配器）；
/// 本 trait 与 DTO **不含任何 SDK 类型**（依赖倒置，与
/// `pm_application::sem_execution::SemExecutionPort` 同款缝）。
#[async_trait]
pub trait ArtifactPublisher: Send + Sync {
    /// draft：服务建 Artifact（幂等锚 = artifact_key）+ 建 pending 版本会话，
    /// 返回服务侧正身引用。
    async fn create_artifact_with_version(
        &self,
        request: ServiceDraftRequest,
    ) -> Result<ServiceArtifactRef, ArtifactServiceError>;

    /// 发布：服务 commitVersion（pending → ready）**然后** setCurrentVersion
    /// （当前指针切换 = 业务发布语义）。两步必须按此顺序。
    async fn publish_version(
        &self,
        request: ServicePublishRequest,
    ) -> Result<(), ArtifactServiceError>;

    /// 读版本正身（服务侧 manifest 或对象存储中的 spec 快照）。服务未命中返回 `Ok(None)`。
    async fn fetch_spec(
        &self,
        request: ServiceSpecRequest,
    ) -> Result<Option<serde_json::Value>, ArtifactServiceError>;

    /// 读渲染产物（如 SVG 字节）。默认返回 `Ok(None)`（供 stub 实现兼容）。
    async fn fetch_output(
        &self,
        _request: ServiceOutputRequest,
    ) -> Result<Option<ServiceOutputPayload>, ArtifactServiceError> {
        Ok(None)
    }
}

/// 从 `core.tenant.external_key` 解析 LMMS 数字租户 tid（`"-"` dev 系统租户映射 `"1"`）。
pub async fn resolve_lmms_tid(pool: &PgPool, tenant_id: Uuid) -> Option<String> {
    let raw: Option<String> =
        sqlx::query_scalar("SELECT external_key FROM core.tenant WHERE id = $1")
            .bind(tenant_id)
            .fetch_optional(pool)
            .await
            .ok()
            .flatten();
    let key = raw?.trim().to_string();
    if key == "-" {
        return Some("1".to_string());
    }
    if key.parse::<i64>().is_ok() {
        Some(key)
    } else {
        None
    }
}

// ───────────────────────────────────────────── 本地投影与生命周期

/// Artifact 记录（服务层视图；spec 列保留本地快照，正身读取走
/// [`ArtifactPublisher::fetch_spec`]）。
#[derive(Debug, Clone, sqlx::FromRow, serde::Serialize)]
pub struct ArtifactRecord {
    pub id: Uuid,
    pub tenant_id: Uuid,
    pub project_id: Uuid,
    pub slot_key: String,
    pub version_no: i32,
    pub state: String,
    pub nature: String,
    pub spec: serde_json::Value,
    pub spec_hash: String,
    pub source_hash: String,
    pub renderer_id: Option<String>,
    pub renderer_version: Option<String>,
    /// 服务侧正身引用（迁移 0061；draft 创建即写入）。
    pub service_artifact_id: Option<Uuid>,
    pub service_version_id: Option<Uuid>,
    pub created_by: Uuid,
    pub created_at: chrono::DateTime<chrono::Utc>,
}

/// 服务层错误。
#[derive(Debug, thiserror::Error)]
pub enum VizError {
    /// 不存在或跨属主（404 同形，不泄露存在性）。
    #[error("visualization artifact not found")]
    NotFound,
    /// 乐观并发冲突（哈希漂移 / pending 撞单 / 终态重审）。
    #[error("visualization conflict: {0}")]
    Conflict(String),
    /// 输入校验失败。
    #[error("visualization validation failed: {0}")]
    Validation(String),
    /// Artifact 服务未配置（端口未装配）——写路径 fail-closed。
    #[error("artifact service not configured")]
    ServiceNotConfigured,
    /// Artifact 服务调用失败。
    #[error(transparent)]
    Service(#[from] ArtifactServiceError),
    /// 数据库错误。
    #[error(transparent)]
    Db(#[from] sqlx::Error),
}

/// 唯一约束冲突判定（对齐 `pm_write::support`）。
fn is_unique_violation(e: &sqlx::Error) -> bool {
    matches!(e, sqlx::Error::Database(db) if db.code().as_deref() == Some("23505"))
}

const RECORD_COLUMNS: &str = "id, tenant_id, project_id, slot_key, version_no, state, nature, \
     spec, spec_hash, source_hash, renderer_id, renderer_version, \
     service_artifact_id, service_version_id, created_by, created_at";

/// 创建 draft 的输入（收敛参数——后续加字段不再扩散签名）。
pub struct CreateDraftInput<'a> {
    pub slot_key: &'a str,
    pub nature: &'a str,
    pub spec: &'a serde_json::Value,
    pub spec_hash: &'a str,
    pub source_hash: &'a str,
    pub provenance: &'a serde_json::Value,
}

/// 插入 draft Artifact（校验已由上游校验器完成）。
///
/// 版本号按槽位递增（重新生成 = 新版本，不覆盖历史——ADR-VIZ-006）。
///
/// 服务接线：先经 [`ArtifactPublisher`] 建服务侧 Artifact + pending 版本
/// 会话，再把服务引用随本地投影行同事务落库。`publisher` 为 `None`（服务
/// 未配置）→ 直接 fail-closed 报 [`VizError::ServiceNotConfigured`]。
pub async fn create_draft(
    pool: &PgPool,
    publisher: Option<&dyn ArtifactPublisher>,
    project_id: Uuid,
    actor: &AuditActor,
    input: CreateDraftInput<'_>,
) -> Result<ArtifactRecord, VizError> {
    let CreateDraftInput {
        slot_key,
        nature,
        spec,
        spec_hash,
        source_hash,
        provenance,
    } = input;
    if slot_key.trim().is_empty() {
        return Err(VizError::Validation("slot_key 不得为空".to_string()));
    }
    let publisher = publisher.ok_or(VizError::ServiceNotConfigured)?;

    // 项目归属校验（同一租户内；非成员/跨租户一律 404 同形）
    let tenant_id: Uuid = sqlx::query_scalar("SELECT tenant_id FROM core.project WHERE id = $1")
        .bind(project_id)
        .fetch_optional(pool)
        .await?
        .ok_or(VizError::NotFound)?;

    let next_version: i32 = sqlx::query_scalar(
        "SELECT COALESCE(max(version_no), 0) + 1 FROM viz.artifact \
          WHERE project_id = $1 AND slot_key = $2",
    )
    .bind(project_id)
    .bind(slot_key)
    .fetch_one(pool)
    .await?;

    let lmms_tid = resolve_lmms_tid(pool, tenant_id).await;

    // 服务侧正身先行（fail-closed：服务失败则本地零写入）
    let service_ref = publisher
        .create_artifact_with_version(ServiceDraftRequest {
            tenant_id,
            project_id,
            subject: actor.principal_id.to_string(),
            lmms_tid,
            artifact_key: slot_key.to_string(),
            name: format!("viz/{slot_key}"),
            artifact_type: "visualization".to_string(),
            source_format: "viz-spec-json".to_string(),
            source_sha256: spec_hash.to_string(),
            spec: spec.clone(),
        })
        .await
        .map_err(VizError::Service)?;

    let mut tx = pool.begin().await?;
    let record: ArtifactRecord = sqlx::query_as(
        "INSERT INTO viz.artifact \
             (tenant_id, project_id, slot_key, version_no, state, nature, \
              spec, spec_hash, source_hash, provenance, \
              service_artifact_id, service_version_id, created_by) \
          VALUES ($1, $2, $3, $4, 'draft', $5, $6, $7, $8, $9, $10, $11, $12) \
          RETURNING id, tenant_id, project_id, slot_key, version_no, state, nature, \
                    spec, spec_hash, source_hash, renderer_id, renderer_version, \
                    service_artifact_id, service_version_id, created_by, created_at",
    )
    .bind(tenant_id)
    .bind(project_id)
    .bind(slot_key)
    .bind(next_version)
    .bind(nature)
    .bind(spec)
    .bind(spec_hash)
    .bind(source_hash)
    .bind(provenance)
    .bind(service_ref.service_artifact_id)
    .bind(service_ref.service_version_id)
    .bind(actor.principal_id)
    .fetch_one(&mut *tx)
    .await
    .map_err(|e| {
        if is_unique_violation(&e) {
            VizError::Conflict("并发提交同槽位新版本，请重试".to_string())
        } else {
            VizError::Db(e)
        }
    })?;

    append_audit(
        &mut tx,
        project_id,
        actor,
        "viz.artifact.created",
        "viz_artifact",
        Some(record.id),
    )
    .await?;

    tx.commit().await?;
    Ok(record)
}

/// 读取 Artifact 本地投影行（跨属主 404 同形）。
///
/// spec 列是本地快照；正身读取走 [`ArtifactPublisher::fetch_spec`]（读侧
/// handler 负责，见 viz_handlers::artifact_detail）。
pub async fn get_artifact(pool: &PgPool, artifact_id: Uuid) -> Result<ArtifactRecord, VizError> {
    sqlx::query_as(&format!(
        "SELECT {RECORD_COLUMNS} FROM viz.artifact WHERE id = $1"
    ))
    .bind(artifact_id)
    .fetch_optional(pool)
    .await?
    .ok_or(VizError::NotFound)
}

/// 请求发布审批（draft → pending）。
///
/// 并发：同槽位第二条 pending 被部分唯一索引拒绝 → 409。
pub async fn request_approval(
    pool: &PgPool,
    artifact_id: Uuid,
    actor: &AuditActor,
) -> Result<Uuid, VizError> {
    let mut tx = pool.begin().await?;

    let artifact: (Uuid, Uuid, String, String, String, i32) = sqlx::query_as(
        "SELECT tenant_id, project_id, slot_key, nature, spec_hash, version_no \
           FROM viz.artifact WHERE id = $1",
    )
    .bind(artifact_id)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or(VizError::NotFound)?;

    let (tenant_id, project_id, slot_key, nature, spec_hash, version_no) = artifact;

    // 解释图不可进入发布流程（DV-13；库级 CHECK 兜底，此处提前给可读错误）
    if nature == "explanatory" {
        return Err(VizError::Validation(
            "解释图（AI 生成 · 非正式认知）不得发布到业务槽位".to_string(),
        ));
    }

    // 只有 draft 可请求发布
    let state: String = sqlx::query_scalar("SELECT state FROM viz.artifact WHERE id = $1")
        .bind(artifact_id)
        .fetch_one(&mut *tx)
        .await?;
    if state != "draft" {
        return Err(VizError::Conflict(format!(
            "仅 draft 可请求发布（当前 {state}）"
        )));
    }

    let approval_id: Uuid = sqlx::query_scalar(
        "INSERT INTO viz.approval \
             (tenant_id, project_id, artifact_id, slot_key, target_hash, \
              expected_version_no, requested_by) \
          VALUES ($1, $2, $3, $4, $5, $6, $7) RETURNING id",
    )
    .bind(tenant_id)
    .bind(project_id)
    .bind(artifact_id)
    .bind(slot_key)
    .bind(spec_hash)
    .bind(version_no)
    .bind(actor.principal_id)
    .fetch_one(&mut *tx)
    .await
    .map_err(|e| {
        if is_unique_violation(&e) {
            VizError::Conflict("该槽位已有待审发布请求".to_string())
        } else {
            VizError::Db(e)
        }
    })?;

    append_audit(
        &mut tx,
        project_id,
        actor,
        "viz.approval.requested",
        "viz_approval",
        Some(approval_id),
    )
    .await?;

    tx.commit().await?;
    Ok(approval_id)
}

/// 裁决审批（approve / reject / cancel）。
///
/// 乐观并发：target_hash 漂移（spec 被改过）或版本号漂移 → 409。
/// approve 同事务把 artifact 置 published，**且先调服务 publish**
/// （commitVersion + setCurrentVersion；发布 = 服务当前指针切换）——
/// 服务失败则本地事务整体回滚，审批保持 pending 可重试。
pub async fn decide_approval(
    pool: &PgPool,
    publisher: Option<&dyn ArtifactPublisher>,
    approval_id: Uuid,
    actor: &AuditActor,
    action: &str,
    reason: Option<&str>,
) -> Result<(), VizError> {
    if action != "approve" && action != "reject" && action != "cancel" {
        return Err(VizError::Validation(format!("非法裁决动作：{action}")));
    }
    if action == "reject" && reason.map(str::trim).unwrap_or("").is_empty() {
        return Err(VizError::Validation("拒绝必须带理由".to_string()));
    }

    let mut tx = pool.begin().await?;

    // 行锁读取（并发裁决全序化）
    let approval: (Uuid, Uuid, Uuid, String, String, i32, String) = sqlx::query_as(
        "SELECT tenant_id, project_id, artifact_id, slot_key, target_hash, \
                expected_version_no, status \
           FROM viz.approval WHERE id = $1 FOR UPDATE",
    )
    .bind(approval_id)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or(VizError::NotFound)?;

    let (tenant_id, project_id, artifact_id, _slot_key, target_hash, expected_version, status) =
        approval;

    if status != "pending" {
        return Err(VizError::Conflict("该审批已裁决".to_string()));
    }

    // 哈希 / 版本漂移检测（与被审 artifact 当前值比对）
    let current: (String, i32) =
        sqlx::query_as("SELECT spec_hash, version_no FROM viz.artifact WHERE id = $1")
            .bind(artifact_id)
            .fetch_one(&mut *tx)
            .await?;
    if current.0 != target_hash {
        return Err(VizError::Conflict(
            "artifact 已在审批请求后变更（哈希漂移），请重新发起".to_string(),
        ));
    }
    if current.1 != expected_version {
        return Err(VizError::Conflict(
            "artifact 版本号已漂移，请重新发起".to_string(),
        ));
    }

    // approve：先服务发布（commit + set_current），失败则整体回滚（fail-closed）
    if action == "approve" {
        let publisher = publisher.ok_or(VizError::ServiceNotConfigured)?;
        let (service_artifact_id, service_version_id): (Option<Uuid>, Option<Uuid>) =
            sqlx::query_as(
                "SELECT service_artifact_id, service_version_id FROM viz.artifact WHERE id = $1",
            )
            .bind(artifact_id)
            .fetch_one(&mut *tx)
            .await?;
        let (Some(service_artifact_id), Some(service_version_id)) =
            (service_artifact_id, service_version_id)
        else {
            return Err(VizError::Conflict(
                "artifact 缺少服务侧版本引用，无法发布".to_string(),
            ));
        };
        let lmms_tid = resolve_lmms_tid(pool, tenant_id).await;
        publisher
            .publish_version(ServicePublishRequest {
                tenant_id,
                project_id,
                subject: actor.principal_id.to_string(),
                lmms_tid,
                service_artifact_id,
                service_version_id,
            })
            .await
            .map_err(VizError::Service)?;
    }

    let new_status = match action {
        "approve" => "approved",
        "reject" => "rejected",
        _ => "cancelled",
    };

    // 库级触发器会拒绝终态再改与锚点变更；这里显式写入裁决列
    sqlx::query(
        "UPDATE viz.approval SET status = $2, decided_by = $3, decided_at = now(), \
                decision_reason = $4 WHERE id = $1 AND status = 'pending'",
    )
    .bind(approval_id)
    .bind(new_status)
    .bind(actor.principal_id)
    .bind(reason)
    .execute(&mut *tx)
    .await?;

    // reject 同事务把 artifact 置 rejected（draft → rejected；13 号 §4.1）
    if action == "reject" {
        sqlx::query("UPDATE viz.artifact SET state = 'rejected' WHERE id = $1 AND state = 'draft'")
            .bind(artifact_id)
            .execute(&mut *tx)
            .await?;
    }

    // approve 同事务发布（库级触发器校验 nature / 不可变；服务侧已先行切换）
    if action == "approve" {
        let result = sqlx::query(
            "UPDATE viz.artifact SET state = 'published', published_by = $2, published_at = now() \
              WHERE id = $1 AND state = 'draft'",
        )
        .bind(artifact_id)
        .bind(actor.principal_id)
        .execute(&mut *tx)
        .await?;
        if result.rows_affected() == 0 {
            return Err(VizError::Conflict(
                "artifact 不在 draft 状态，无法发布".to_string(),
            ));
        }
    }

    append_audit(
        &mut tx,
        project_id,
        actor,
        "viz.approval.decided",
        "viz_approval",
        Some(approval_id),
    )
    .await?;

    tx.commit().await?;
    Ok(())
}

/// 标记 stale（source_hash 失配时由 stale 检测调用）。
///
/// 只对 published 生效；纯本地状态（服务无 stale 概念），不自动重渲染
/// （ADR-VIZ-006）。
pub async fn mark_stale(
    pool: &PgPool,
    artifact_id: Uuid,
    actor: &AuditActor,
) -> Result<(), VizError> {
    let mut tx = pool.begin().await?;

    let project_id: Uuid = sqlx::query_scalar("SELECT project_id FROM viz.artifact WHERE id = $1")
        .bind(artifact_id)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or(VizError::NotFound)?;
    let state: String = sqlx::query_scalar("SELECT state FROM viz.artifact WHERE id = $1")
        .bind(artifact_id)
        .fetch_one(&mut *tx)
        .await?;
    if state != "published" {
        return Err(VizError::Conflict("仅 published 可标记 stale".to_string()));
    }

    sqlx::query("UPDATE viz.artifact SET state = 'stale' WHERE id = $1")
        .bind(artifact_id)
        .execute(&mut *tx)
        .await?;

    append_audit(
        &mut tx,
        project_id,
        actor,
        "viz.artifact.stale",
        "viz_artifact",
        Some(artifact_id),
    )
    .await?;

    tx.commit().await?;
    Ok(())
}
