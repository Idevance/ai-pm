//! WorkPackage 修订的 Markdown+Git 权威投影（DEV-TASK-075；DEV-计划-002 §3.3）。
//!
//! WorkPackage 修订自创建即 Git 钉（与需求"草稿入 DB、submit 绑定"不同）：
//! 本模块按 [`crate::requirement_projection::bind_projection`] 的既有机制
//! （写协调器 + 幂等账本 + Git 先行，§6.7 崩溃窗口坍缩）落地：
//! Git 提交 → 单事务（幂等 claim → 文档/文档修订行 → `delivery.work_package_revision`
//! 插入 → 聚合游标 CAS → 账本 complete）。
//!
//! 命名空间与需求域隔离：`doc_key = wp-{work_package_id}`、
//! `doc_type = "work-package"`、操作前缀 `wp-rev-bind:`、账本命令
//! `bind_work_package_projection`。文档身份表（ai.project_document）是
//! ADR-06a 冻结的共享容器——新增使用方必须落在本文件内。

use crate::knowledge::{self, KnowledgeError, KnowledgeRoot};
use crate::knowledge_write_coordinator::{self, WriteCommand, DEFAULT_WRITE_LOCK_TIMEOUT_MS};
use crate::pm_write::PmWriteError;
use sqlx::PgPool;
use uuid::Uuid;

pub const DOC_TYPE: &str = "work-package";

pub fn doc_key(work_package_id: Uuid) -> String {
    format!("wp-{work_package_id}")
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

/// Git 先行创建一版 WorkPackage 修订：
/// Git 提交 → 单事务（幂等 claim → 文档/文档修订行 → `work_package_revision`
/// 插入（revision_no = 现有最大+1）→ 聚合 `current_revision_id` CAS 更新 → 账本）。
///
/// 调用方（聚合服务）先行锁定聚合行并完成领域校验（status、code 等）；
/// `expected_aggregate_revision` 用于游标更新时的 CAS（0 冲突即 409）。
pub async fn create_revision_git_pinned(
    pool: &PgPool,
    root: &KnowledgeRoot,
    project_id: Uuid,
    work_package_id: Uuid,
    markdown: &str,
    change_reason: Option<&str>,
    expected_aggregate_revision: i64,
    actor_principal_id: Uuid,
) -> Result<(Uuid, i32, WpRevisionPinned), PmWriteError> {
    let doc_key = doc_key(work_package_id);
    let operation_id = format!("wp-rev-bind:{doc_key}:{}", uuid::Uuid::new_v4());

    let guard = knowledge_write_coordinator::acquire(
        pool,
        project_id,
        std::time::Duration::from_millis(DEFAULT_WRITE_LOCK_TIMEOUT_MS),
    )
    .await
    .map_err(knowledge_err)?;

    let result = create_revision_git_pinned_inner(
        pool,
        root,
        project_id,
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
    project_id: Uuid,
    work_package_id: Uuid,
    markdown: &str,
    change_reason: Option<&str>,
    expected_aggregate_revision: i64,
    actor_principal_id: Uuid,
    doc_key: &str,
    operation_id: &str,
) -> Result<(Uuid, i32, WpRevisionPinned), PmWriteError> {
    let project_code: String = sqlx::query_scalar("SELECT code FROM core.project WHERE id = $1")
        .bind(project_id)
        .fetch_optional(pool)
        .await
        .map_err(PmWriteError::Db)?
        .ok_or(PmWriteError::NotFound("unknown project"))?;

    // 文档现状：既有 → 沿用存储路径 + head 序号；新建 → 计算路径，head=0。
    let existing: Option<(Uuid, String, Option<i32>)> = sqlx::query_as(
        "SELECT d.id, d.canonical_path, \
                (SELECT max(revision_no) FROM ai.document_revision r WHERE r.document_id = d.id) \
         FROM ai.project_document d \
         WHERE d.project_id = $1 AND d.doc_key = $2",
    )
    .bind(project_id)
    .bind(doc_key)
    .fetch_optional(pool)
    .await
    .map_err(PmWriteError::Db)?;

    let path = match &existing {
        Some((_, path, _)) => path.clone(),
        None => {
            knowledge::canonical_path(&project_code, DOC_TYPE, doc_key).map_err(knowledge_err)?
        }
    };
    let next_no = existing
        .as_ref()
        .and_then(|(_, _, head)| head.map(|h| h + 1))
        .unwrap_or(1);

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
    knowledge::ensure_project_active_for_write(&mut tx, project_id)
        .await
        .map_err(knowledge_err)?;
    knowledge_write_coordinator::claim_operation(
        &mut tx,
        project_id,
        operation_id,
        WriteCommand::BindWorkPackageProjection,
    )
    .await
    .map_err(knowledge_err)?;

    let document_id = match &existing {
        Some((id, _, _)) => *id,
        None => sqlx::query_scalar(
            "INSERT INTO ai.project_document \
                 (project_id, doc_key, doc_type, canonical_path, tenant_id) \
             VALUES ($1, $2, $3, $4, (SELECT tenant_id FROM core.project WHERE id = $1)) \
             RETURNING id",
        )
        .bind(project_id)
        .bind(doc_key)
        .bind(DOC_TYPE)
        .bind(&path)
        .fetch_one(&mut *tx)
        .await
        .map_err(PmWriteError::Db)?,
    };

    sqlx::query(
        "INSERT INTO ai.document_revision \
         (project_id, document_id, revision_no, git_commit_sha, content_hash, status, \
          change_summary, created_by, tenant_id) \
         VALUES ($1, $2, $3, $4, $5, 'published', $6, $7, \
                 (SELECT tenant_id FROM core.project WHERE id = $1))",
    )
    .bind(project_id)
    .bind(document_id)
    .bind(next_no)
    .bind(&sha)
    .bind(&hash)
    .bind("work-package revision")
    .bind(actor_principal_id)
    .execute(&mut *tx)
    .await
    .map_err(PmWriteError::Db)?;

    // 修订行：revision_no = 该包现有最大 + 1（在聚合行锁 + 写锁下取值）。
    let revision_id: Uuid = sqlx::query_scalar(
        "INSERT INTO delivery.work_package_revision \
         (tenant_id, project_id, work_package_id, revision_no, doc_key, document_store_ref, \
          document_path, git_commit_sha, content_hash, change_reason, authored_by) \
         SELECT t.tenant_id, $1::uuid, $2::uuid, $3, $4, $5, $6, $7, $8, $9, $10::uuid \
         FROM (SELECT tenant_id FROM delivery.work_package \
                WHERE project_id = $1::uuid AND id = $2::uuid) t \
         RETURNING id",
    )
    .bind(project_id)
    .bind(work_package_id)
    .bind(next_no as i32)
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
    let updated = sqlx::query(
        "UPDATE delivery.work_package \
         SET current_revision_id = $4::uuid, updated_at = now(), updated_by = $5::uuid, revision = revision + 1 \
         WHERE tenant_id = (SELECT tenant_id FROM delivery.work_package WHERE project_id = $1::uuid AND id = $2::uuid) \
           AND project_id = $1::uuid AND id = $2::uuid AND revision = $3",
    )
    .bind(project_id)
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

    knowledge_write_coordinator::complete_operation(&mut tx, project_id, operation_id, None, None)
        .await
        .map_err(knowledge_err)?;

    tx.commit().await.map_err(PmWriteError::Db)?;
    Ok((
        revision_id,
        next_no as i32,
        WpRevisionPinned {
            sha,
            hash,
            document_path: path,
        },
    ))
}
