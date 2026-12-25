//! WorkPackage 修订的 Markdown+Git 权威投影（DEV-TASK-075；DEV-计划-002 §3.3；
//! DEV-TASK-140 T-06 起 Product 锚定，V0.15 §7 / 实现规划 V0.1 §5.7）。
//!
//! WorkPackage 修订自创建即 Git 钉（与需求"草稿入 DB、submit 绑定"不同）：
//! 本模块按 [`crate::requirement_projection::bind_projection`] 的既有机制
//! （写协调器 + 幂等账本 + Git 先行，§6.7 崩溃窗口坍缩）落地：
//! Git 提交 → 单事务（幂等 claim → 文档行 → `delivery.work_package_revision`
//! 插入 → 聚合游标 CAS → 账本 complete）。
//!
//! 命名空间与需求域隔离：`doc_key = wp-{work_package_id}`（全局 uuid，稳定身份
//! 不变）、`doc_type = "work-package"`、操作前缀 `wp-rev-bind:`、账本命令
//! `bind_product_work_package_projection`。文档身份表（ai.project_document）是
//! ADR-06a 冻结的共享容器——新增使用方必须落在本文件内。
//!
//! **DEV-TASK-140 最小适配器扩展记录（V0.15 §7 披露）**：`ai.document_revision`
//! 仍为 Project 键（0001 `project_id NOT NULL` + 复合 FK 指向
//! `ai.project_document(project_id, id)`，0078 未放宽）——Product-scope 文档
//! （`owner_product_id` 非空、`project_id` NULL）的修订无法落该表。因此 WP 修订
//! 台账唯一权威为 `delivery.work_package_revision`（doc_key/sha/hash/path 齐备），
//! head 序号与 `next_no` 直接由其推导；不再写 `ai.document_revision`，也不走
//! Project 归档门（`ensure_project_active_for_write`）。

use crate::knowledge::{self, KnowledgeError, KnowledgeRoot};
use crate::knowledge_write_coordinator::{self, WriteCommand, DEFAULT_WRITE_LOCK_TIMEOUT_MS};
use crate::pm_write::PmWriteError;
use sqlx::PgPool;
use uuid::Uuid;

pub const DOC_TYPE: &str = "work-package";

pub fn doc_key(work_package_id: Uuid) -> String {
    format!("wp-{work_package_id}")
}

/// Product 域存储路径（DEV-TASK-140 T-06）：`products/<product_id>/<doc_type>/<doc_key>.md`。
///
/// 三段均为生成值（uuid / 本模块常量 / `wp-{uuid}`，`doc_key` 满足
/// `project_document_doc_key_check` 字符集），无用户输入，天然 path-safe；
/// 与 Project 域 `projects/<code>/…`（`knowledge::canonical_path`）隔离，
/// 满足实现规划 V0.1 §5.7「canonical_path 携带 product 段」。
fn canonical_path(product_id: Uuid, doc_type: &str, doc_key: &str) -> String {
    format!("products/{product_id}/{doc_type}/{doc_key}.md")
}

fn knowledge_err(e: KnowledgeError) -> PmWriteError {
    match e {
        KnowledgeError::NotFound => PmWriteError::NotFound("knowledge document not found"),
        KnowledgeError::Stale => PmWriteError::Conflict("knowledge projection is stale"),
        KnowledgeError::ProjectWriteBusy(_) => {
            PmWriteError::Conflict("knowledge write lock is busy — retry shortly")
        }
        KnowledgeError::Conflict(msg) | KnowledgeError::Git(msg) | KnowledgeError::Io(msg) => {
            PmWriteError::ValidationMsg(msg)
        }
        KnowledgeError::Forbidden(msg) => PmWriteError::Forbidden(Box::leak(msg.into_boxed_str())),
        other => PmWriteError::ValidationMsg(other.to_string()),
    }
}

/// 一次 Git 钉修订的结果。
pub struct WpRevisionPinned {
    pub sha: String,
    pub hash: String,
    pub document_path: String,
}

/// Git 先行创建一版 WorkPackage 修订（DEV-TASK-140 T-06：Product 锚定）：
/// Git 提交 → 单事务（幂等 claim → 文档行 → `work_package_revision`
/// 插入（revision_no = 现有最大+1）→ 聚合 `current_revision_id` CAS 更新 → 账本）。
///
/// 调用方（聚合服务）先行锁定聚合行并完成领域校验（status、code 等）；
/// `expected_aggregate_revision` 用于游标更新时的 CAS（0 冲突即 409）。
/// 写锁/账本按 WP 根行的 `product_id` 走 Product 维度；传入 `product_id` 必须
/// 与根行一致（不一致按未知包拒绝，跨 Product 挂靠即身份错误）。
#[allow(clippy::too_many_arguments)] // 钉修订创建面字段齐写（072 契约），打包结构反增映射层
pub async fn create_revision_git_pinned(
    pool: &PgPool,
    root: &KnowledgeRoot,
    product_id: Uuid,
    work_package_id: Uuid,
    markdown: &str,
    change_reason: Option<&str>,
    expected_aggregate_revision: i64,
    actor_principal_id: Uuid,
) -> Result<(Uuid, i32, WpRevisionPinned), PmWriteError> {
    let doc_key = doc_key(work_package_id);
    let operation_id = format!("wp-rev-bind:{doc_key}:{}", uuid::Uuid::new_v4());

    // Product 从 WP 根行解析（DEV-TASK-140 T-06）：根行 (tenant_id, id) 锚保留；
    // 同时完成 WP 存在性 + 调用方 product 归属一致性校验。
    let wp_product_id: Uuid = sqlx::query_scalar(
        "SELECT product_id FROM delivery.work_package \
          WHERE tenant_id = (SELECT tenant_id FROM core.product WHERE id = $1) \
            AND id = $2",
    )
    .bind(product_id)
    .bind(work_package_id)
    .fetch_optional(pool)
    .await
    .map_err(PmWriteError::Db)?
    .ok_or(PmWriteError::NotFound(
        "unknown work package for this product",
    ))?;
    if wp_product_id != product_id {
        return Err(PmWriteError::NotFound(
            "unknown work package for this product",
        ));
    }

    let guard = knowledge_write_coordinator::acquire_for_product(
        pool,
        product_id,
        std::time::Duration::from_millis(DEFAULT_WRITE_LOCK_TIMEOUT_MS),
    )
    .await
    .map_err(knowledge_err)?;

    let result = create_revision_git_pinned_inner(
        pool,
        root,
        product_id,
        work_package_id,
        markdown,
        change_reason,
        expected_aggregate_revision,
        actor_principal_id,
        &doc_key,
        &operation_id,
    )
    .await;

    guard.release().await;
    result
}

#[allow(clippy::too_many_arguments)]
async fn create_revision_git_pinned_inner(
    pool: &PgPool,
    root: &KnowledgeRoot,
    product_id: Uuid,
    work_package_id: Uuid,
    markdown: &str,
    change_reason: Option<&str>,
    expected_aggregate_revision: i64,
    actor_principal_id: Uuid,
    doc_key: &str,
    operation_id: &str,
) -> Result<(Uuid, i32, WpRevisionPinned), PmWriteError> {
    // 文档现状：既有 → 沿用存储路径；新建 → 计算路径。
    // 按 (owner_product_id, doc_key) 幂等查（与原 project_id+doc_key 同构；
    // doc_key 含全局 wp-id，Product 归属不可变，两键语义等价）。
    let existing: Option<(Uuid, String)> = sqlx::query_as(
        "SELECT d.id, d.canonical_path \
         FROM ai.project_document d \
         WHERE d.owner_product_id = $1 AND d.doc_key = $2",
    )
    .bind(product_id)
    .bind(doc_key)
    .fetch_optional(pool)
    .await
    .map_err(PmWriteError::Db)?;

    // 修订序号：WP 修订台账（delivery.work_package_revision）现有最大 + 1——
    // Product-scope 文档不写 ai.document_revision（见模块头扩展记录），
    // 该表是唯一权威台账；取值仍在聚合行锁 + Product 写锁下进行。
    let next_no: i32 = sqlx::query_scalar(
        "SELECT COALESCE(max(revision_no), 0) + 1 FROM delivery.work_package_revision \
          WHERE work_package_id = $1",
    )
    .bind(work_package_id)
    .fetch_one(pool)
    .await
    .map_err(PmWriteError::Db)?;

    let path = match &existing {
        Some((_, path)) => path.clone(),
        None => canonical_path(product_id, DOC_TYPE, doc_key),
    };

    root.ensure_ready().map_err(knowledge_err)?;
    // Git 先行（§6.7）：提交成功后再进 PG 事务；孤儿提交由幂等账本坍缩。
    let (sha, hash) = knowledge::write_revision(
        root,
        &path,
        markdown,
        &format!("docs(work-package): {doc_key} r{next_no}"),
    )
    .map_err(knowledge_err)?;

    let mut tx = pool.begin().await.map_err(PmWriteError::Db)?;
    knowledge_write_coordinator::claim_product_operation(
        &mut tx,
        product_id,
        operation_id,
        WriteCommand::BindProductWorkPackageProjection,
    )
    .await
    .map_err(knowledge_err)?;

    if existing.is_none() {
        // 说明：Product-scope 文档不写 ai.document_revision（project_id NOT NULL +
        // 复合 FK 均为 Project 键，0078 未放宽；见模块头最小适配器扩展记录）。
        // Git 修订事实由下方 delivery.work_package_revision 行承载。
        sqlx::query(
            "INSERT INTO ai.project_document \
                 (owner_product_id, doc_key, doc_type, canonical_path, tenant_id) \
             VALUES ($1, $2, $3, $4, (SELECT tenant_id FROM core.product WHERE id = $1))",
        )
        .bind(product_id)
        .bind(doc_key)
        .bind(DOC_TYPE)
        .bind(&path)
        .execute(&mut *tx)
        .await
        .map_err(PmWriteError::Db)?;
    }

    // 修订行：revision_no = 该包现有最大 + 1（在聚合行锁 + 写锁下取值）；
    // tenant 从 WP 根行取（0077：FK (tenant_id, work_package_id) → work_package）。
    let revision_id: Uuid = sqlx::query_scalar(
        "INSERT INTO delivery.work_package_revision \
         (tenant_id, work_package_id, revision_no, doc_key, document_store_ref, \
          document_path, git_commit_sha, content_hash, change_reason, authored_by) \
         SELECT t.tenant_id, $1::uuid, $2, $3, $4, $5, $6, $7, $8, $9::uuid \
         FROM (SELECT tenant_id FROM delivery.work_package WHERE id = $1::uuid) t \
         RETURNING id",
    )
    .bind(work_package_id)
    .bind(next_no)
    .bind(doc_key)
    .bind(root.path().to_string_lossy().as_ref())
    .bind(&path)
    .bind(&sha)
    .bind(&hash)
    .bind(change_reason)
    .bind(actor_principal_id)
    .fetch_one(&mut *tx)
    .await
    .map_err(PmWriteError::Db)?;

    // 聚合游标 CAS（DEV-计划-002 §3.2）：0 行 = 乐观并发冲突。
    // 0077：根锚 (tenant_id, id) 保留，project 键退场。
    let updated = sqlx::query(
        "UPDATE delivery.work_package \
         SET current_revision_id = $3::uuid, updated_at = now(), updated_by = $4::uuid, revision = revision + 1 \
         WHERE id = $1::uuid AND revision = $2",
    )
    .bind(work_package_id)
    .bind(expected_aggregate_revision)
    .bind(revision_id)
    .bind(actor_principal_id)
    .execute(&mut *tx)
    .await
    .map_err(PmWriteError::Db)?;
    if updated.rows_affected() == 0 {
        return Err(PmWriteError::Conflict(
            "work package drifted — refresh and retry (optimistic concurrency)",
        ));
    }

    knowledge_write_coordinator::complete_product_operation(
        &mut tx,
        product_id,
        operation_id,
        None,
        None,
    )
    .await
    .map_err(knowledge_err)?;

    tx.commit().await.map_err(PmWriteError::Db)?;
    Ok((
        revision_id,
        next_no,
        WpRevisionPinned {
            sha,
            hash,
            document_path: path,
        },
    ))
}
