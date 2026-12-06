//! 对象草稿与修订推号（PC-I1；01B §5）。

use sqlx::PgPool;
use uuid::Uuid;

use crate::actor::AuditActor;

use super::{
    load_object_type, resolve_template, sha256_hex, templates::validate_markdown, PcError,
    TemplateValidation,
};

pub struct UpsertObjectDraft {
    pub object_type: String,
    /// 受控键（项目内幂等锚）；None = 匿名草稿（每次新对象）。
    pub object_key: Option<String>,
    pub display_name: String,
    pub content_markdown: String,
    pub change_summary: Option<String>,
    /// 生成语境摘要（§5.3；AI 链路填分析语境，人工草稿可空）。
    pub source_context: Option<String>,
    /// 分析归因（derived/derived_fallback/llm）；None = 非分析产物（0062 列 NULL）。
    pub analysis_mode: Option<String>,
}

#[derive(Debug, Clone)]
pub struct ObjectUpsertReceipt {
    pub object_id: Uuid,
    pub revision_id: Uuid,
    pub revision_no: i32,
    pub revision_created: bool,
    /// 模板结构校验报告（对象类型配置了模板时恒 Some）。**兼容模式：仅报告不阻断**
    /// ——启用强制校验的前提与启用点见 `templates` 模块文档。
    pub template_validation: Option<TemplateValidation>,
}

fn doc_slug(object_key: Option<&str>, object_id: Uuid) -> (String, String) {
    // 正典 doc_key = pc:{object_type}:{object_key} 仅当 object_key 为 §11.2
    // slug 字符集（[A-Za-z0-9._-]）；否则兜底 pc-object-{object_id}（偏差 e）。
    let valid = object_key
        .map(|k| {
            !k.is_empty()
                && k.chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '_' || c == '-')
        })
        .unwrap_or(false);
    match (valid, object_key) {
        (true, Some(key)) => {
            let doc_key = format!("pc-object-{key}");
            let path = format!("pc/object/{key}.md");
            (doc_key, path)
        }
        _ => (
            format!("pc-object-{object_id}"),
            format!("pc/object/{object_id}.md"),
        ),
    }
}

/// 对象草稿 upsert（分析链路与后续人工草稿共用写入口）：
/// * 匿名草稿（object_key=None）恒新建；
/// * 具名草稿按 object_key 幂等：身份行存在且最新修订内容同 hash → 复用
///   （内容寻址去重，checkpoint-1 同款语义）；否则推号新修订 + CAS 回填指针；
/// * display_name 跟随最新一次 upsert（身份级受控投影，§5.2 注 1）；
/// * 终态（deprecated/superseded）对象拒绝追加修订（复活走新提案，§4.2）。
pub async fn upsert_object_draft(
    pool: &PgPool,
    project_id: Uuid,
    actor: &AuditActor,
    input: UpsertObjectDraft,
) -> Result<ObjectUpsertReceipt, PcError> {
    let spec = load_object_type(pool, &input.object_type).await?;
    // 模板选择唯一依据 = 字典 doc_template_key（pc-document-format-v1 §2）；
    // 未配置模板的类型（None）维持自由 Markdown。兼容模式：只产出报告。
    let template_validation = resolve_template(spec.doc_template_key.as_deref())
        .map(|t| validate_markdown(t, &input.content_markdown));
    let tenant_id: Uuid = sqlx::query_scalar("SELECT tenant_id FROM core.project WHERE id = $1")
        .bind(project_id)
        .fetch_one(pool)
        .await
        .map_err(|_| PcError::NotFound("project not found".into()))?;
    let content_hash = sha256_hex(&input.content_markdown);

    let mut tx = pool.begin().await?;

    let existing: Option<(Uuid, String)> = match &input.object_key {
        Some(key) => {
            sqlx::query_as(
                "SELECT id, lifecycle_status FROM pc.cognition_object \
                  WHERE tenant_id = $1 AND project_id = $2 AND object_key = $3",
            )
            .bind(tenant_id)
            .bind(project_id)
            .bind(key)
            .fetch_optional(&mut *tx)
            .await?
        }
        None => None,
    };

    let receipt = match existing {
        Some((object_id, lifecycle)) => {
            if lifecycle == "deprecated" || lifecycle == "superseded" {
                return Err(PcError::Conflict(format!(
                    "object {object_id} is {lifecycle}; revival requires a new proposal"
                )));
            }
            // 最新修订内容寻址去重
            let latest: Option<(i32, Uuid, String)> = sqlx::query_as(
                "SELECT cr.revision_no, cr.id, cr.content_hash \
                   FROM pc.cognition_revision cr \
                  WHERE cr.tenant_id = $1 AND cr.project_id = $2 AND cr.object_id = $3 \
                  ORDER BY cr.revision_no DESC LIMIT 1",
            )
            .bind(tenant_id)
            .bind(project_id)
            .bind(object_id)
            .fetch_optional(&mut *tx)
            .await?;
            if let Some((no, rev_id, hash)) = latest {
                if hash == content_hash {
                    // 内容未变：仍刷新 display_name（受控投影）
                    sqlx::query(
                        "UPDATE pc.cognition_object SET display_name = $2, updated_by = $3, \
                         updated_at = now() WHERE id = $1",
                    )
                    .bind(object_id)
                    .bind(&input.display_name)
                    .bind(actor.principal_id)
                    .execute(&mut *tx)
                    .await?;
                    // GAP-11：草稿物化同事务审计（每次 upsert 落库均有审计行）。
                    crate::pm_write::append_audit_with_after(
                        &mut tx,
                        project_id,
                        actor,
                        "pc_object.draft_upsert",
                        "pc_object",
                        Some(object_id),
                        serde_json::json!({
                            "object_key": input.object_key,
                            "object_type": input.object_type,
                            "display_name": input.display_name,
                            "content_hash": content_hash,
                            "revision_no": no,
                            "revision_created": false,
                            "template": template_validation,
                        }),
                    )
                    .await?;
                    tx.commit().await?;
                    return Ok(ObjectUpsertReceipt {
                        object_id,
                        revision_id: rev_id,
                        revision_no: no,
                        revision_created: false,
                        template_validation,
                    });
                }
                // 追加修订：对象行锁推号（§17.2-1）
                let locked: (Option<Uuid>, String) = sqlx::query_as(
                    "SELECT current_revision_id, updated_at::text FROM pc.cognition_object \
                      WHERE id = $1 FOR UPDATE",
                )
                .bind(object_id)
                .fetch_one(&mut *tx)
                .await?;
                let revision_id = append_revision(
                    &mut tx,
                    tenant_id,
                    project_id,
                    object_id,
                    no + 1,
                    &content_hash,
                    input.change_summary.as_deref(),
                    input.source_context.as_deref(),
                    input.analysis_mode.as_deref(),
                    actor.principal_id,
                    &input.content_markdown,
                )
                .await?;
                sqlx::query(
                    "UPDATE pc.cognition_object \
                        SET current_revision_id = $2, updated_by = $3, updated_at = now() \
                      WHERE id = $1 AND current_revision_id IS NOT DISTINCT FROM $4",
                )
                .bind(object_id)
                .bind(revision_id)
                .bind(actor.principal_id)
                .bind(locked.0)
                .execute(&mut *tx)
                .await?;
                // GAP-11：草稿物化同事务审计（每次 upsert 落库均有审计行）。
                crate::pm_write::append_audit_with_after(
                    &mut tx,
                    project_id,
                    actor,
                    "pc_object.draft_upsert",
                    "pc_object",
                    Some(object_id),
                    serde_json::json!({
                        "object_key": input.object_key,
                        "object_type": input.object_type,
                        "display_name": input.display_name,
                        "content_hash": content_hash,
                        "revision_no": no + 1,
                        "revision_created": true,
                        "template": template_validation,
                    }),
                )
                .await?;
                tx.commit().await?;
                return Ok(ObjectUpsertReceipt {
                    object_id,
                    revision_id,
                    revision_no: no + 1,
                    revision_created: true,
                    template_validation,
                });
            }
            // 身份行存在但尚无修订（identity 占位）：补首修订
            let revision_id = first_revision_for(
                &mut tx,
                tenant_id,
                project_id,
                object_id,
                &content_hash,
                input.change_summary.as_deref(),
                input.source_context.as_deref(),
                input.analysis_mode.as_deref(),
                actor.principal_id,
                &input.content_markdown,
            )
            .await?;
            sqlx::query(
                "UPDATE pc.cognition_object \
                    SET current_revision_id = $2, lifecycle_status = 'draft', \
                        updated_by = $3, updated_at = now() \
                  WHERE id = $1",
            )
            .bind(object_id)
            .bind(revision_id)
            .bind(actor.principal_id)
            .execute(&mut *tx)
            .await?;
            // GAP-11：草稿物化同事务审计（每次 upsert 落库均有审计行）。
            crate::pm_write::append_audit_with_after(
                &mut tx,
                project_id,
                actor,
                "pc_object.draft_upsert",
                "pc_object",
                Some(object_id),
                serde_json::json!({
                    "object_key": input.object_key,
                    "object_type": input.object_type,
                    "display_name": input.display_name,
                    "content_hash": content_hash,
                    "revision_no": 1,
                    "revision_created": true,
                    "template": template_validation,
                }),
            )
            .await?;
            tx.commit().await?;
            Ok(ObjectUpsertReceipt {
                object_id,
                revision_id,
                revision_no: 1,
                revision_created: true,
                template_validation,
            })
        }
        None => {
            // 新对象：identity → doc → revision(1) → draft + 指针
            let object_id: Uuid = sqlx::query_scalar(
                "INSERT INTO pc.cognition_object \
                 (tenant_id, project_id, object_type, object_key, display_name, lifecycle_status, \
                  created_by, updated_by) \
                 VALUES ($1, $2, $3, $4, $5, 'identity', $6, $6) RETURNING id",
            )
            .bind(tenant_id)
            .bind(project_id)
            .bind(&input.object_type)
            .bind(&input.object_key)
            .bind(&input.display_name)
            .bind(actor.principal_id)
            .fetch_one(&mut *tx)
            .await?;
            let (doc_key, canonical_path) = doc_slug(input.object_key.as_deref(), object_id);
            let document_id: Uuid = sqlx::query_scalar(
                "INSERT INTO pc.document (tenant_id, project_id, doc_key, canonical_path) \
                 VALUES ($1, $2, $3, $4) RETURNING id",
            )
            .bind(tenant_id)
            .bind(project_id)
            .bind(&doc_key)
            .bind(&canonical_path)
            .fetch_one(&mut *tx)
            .await?;
            let document_revision_id: Uuid = sqlx::query_scalar(
                "INSERT INTO pc.document_revision \
                 (tenant_id, project_id, document_id, revision_no, content_hash, content, created_by) \
                 VALUES ($1, $2, $3, 1, $4, $5, $6) RETURNING id",
            )
            .bind(tenant_id)
            .bind(project_id)
            .bind(document_id)
            .bind(&content_hash)
            .bind(&input.content_markdown)
            .bind(actor.principal_id)
            .fetch_one(&mut *tx)
            .await?;
            let revision_id: Uuid = sqlx::query_scalar(
                "INSERT INTO pc.cognition_revision \
                 (tenant_id, project_id, object_id, revision_no, document_id, document_revision_id, \
                  content_hash, change_summary, source_context, analysis_mode, created_by) \
                 VALUES ($1, $2, $3, 1, $4, $5, $6, $7, $8, $9, $10) RETURNING id",
            )
            .bind(tenant_id)
            .bind(project_id)
            .bind(object_id)
            .bind(document_id)
            .bind(document_revision_id)
            .bind(&content_hash)
            .bind(&input.change_summary)
            .bind(&input.source_context)
            .bind(&input.analysis_mode)
            .bind(actor.principal_id)
            .fetch_one(&mut *tx)
            .await?;
            sqlx::query(
                "UPDATE pc.cognition_object \
                    SET current_revision_id = $2, lifecycle_status = 'draft', updated_at = now() \
                  WHERE id = $1",
            )
            .bind(object_id)
            .bind(revision_id)
            .execute(&mut *tx)
            .await?;
            // GAP-11：草稿物化同事务审计（每次 upsert 落库均有审计行）。
            crate::pm_write::append_audit_with_after(
                &mut tx,
                project_id,
                actor,
                "pc_object.draft_upsert",
                "pc_object",
                Some(object_id),
                serde_json::json!({
                    "object_key": input.object_key,
                    "object_type": input.object_type,
                    "display_name": input.display_name,
                    "content_hash": content_hash,
                    "revision_no": 1,
                    "revision_created": true,
                    "template": template_validation,
                }),
            )
            .await?;
            tx.commit().await?;
            Ok(ObjectUpsertReceipt {
                object_id,
                revision_id,
                revision_no: 1,
                revision_created: true,
                template_validation,
            })
        }
    };
    receipt
}

/// identity 占位对象（Profile/Vision 骨架；无修订，§PC-D-06 初始化态）。
pub async fn create_object_identity(
    pool: &PgPool,
    project_id: Uuid,
    actor: &AuditActor,
    object_type: &str,
    object_key: Option<&str>,
    display_name: &str,
) -> Result<Uuid, PcError> {
    load_object_type(pool, object_type).await?;
    let tenant_id: Uuid = sqlx::query_scalar("SELECT tenant_id FROM core.project WHERE id = $1")
        .bind(project_id)
        .fetch_one(pool)
        .await
        .map_err(|_| PcError::NotFound("project not found".into()))?;
    let object_id: Uuid = sqlx::query_scalar(
        "INSERT INTO pc.cognition_object \
         (tenant_id, project_id, object_type, object_key, display_name, lifecycle_status, \
          created_by, updated_by) \
         VALUES ($1, $2, $3, $4, $5, 'identity', $6, $6) RETURNING id",
    )
    .bind(tenant_id)
    .bind(project_id)
    .bind(object_type)
    .bind(object_key)
    .bind(display_name)
    .bind(actor.principal_id)
    .fetch_one(pool)
    .await?;
    Ok(object_id)
}

/// Profile / Vision 两单例骨架（PC-D-06 初始化规则：identity 态、无修订、无版本成员——
/// 「未确认」与「确认为空」由生命周期区分）。可重入：`uq_pc_object_singleton` 与
/// object_key 唯一键冲突即跳过。返回本次新建数。
///
/// 偏差（KP-2 登记）：规则中的模板骨架文档与 manual_input 来源登记随 PCGIT 后置
/// （identity 态无修订即无正文承载，偏差 a 同源）。
pub(crate) async fn ensure_product_singletons_in(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    tenant_id: Uuid,
    project_id: Uuid,
    created_by: Uuid,
    project_name: &str,
) -> Result<u64, sqlx::Error> {
    let mut created = 0;
    for (object_type, object_key, display_name) in [
        (
            "product_profile",
            "product-profile",
            project_name.to_string(),
        ),
        (
            "product_vision",
            "product-vision",
            format!("{project_name} 产品愿景"),
        ),
    ] {
        created += sqlx::query(
            "INSERT INTO pc.cognition_object \
             (tenant_id, project_id, object_type, object_key, display_name, lifecycle_status, \
              created_by, updated_by) \
             VALUES ($1, $2, $3, $4, $5, 'identity', $6, $6) \
             ON CONFLICT DO NOTHING",
        )
        .bind(tenant_id)
        .bind(project_id)
        .bind(object_type)
        .bind(object_key)
        .bind(&display_name)
        .bind(created_by)
        .execute(&mut **tx)
        .await?
        .rows_affected();
    }
    Ok(created)
}

/// [`ensure_product_singletons_in`] 的独立事务入口（存量项目补骨架；可重入）。
pub async fn ensure_product_singletons(
    pool: &PgPool,
    project_id: Uuid,
    actor: &AuditActor,
) -> Result<u64, PcError> {
    let (tenant_id, name): (Uuid, String) =
        sqlx::query_as("SELECT tenant_id, name FROM core.project WHERE id = $1")
            .bind(project_id)
            .fetch_optional(pool)
            .await?
            .ok_or_else(|| PcError::NotFound("project not found".into()))?;
    let mut tx = pool.begin().await?;
    let created =
        ensure_product_singletons_in(&mut tx, tenant_id, project_id, actor.principal_id, &name)
            .await?;
    tx.commit().await?;
    Ok(created)
}

#[allow(clippy::too_many_arguments)]
async fn append_revision(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    tenant_id: Uuid,
    project_id: Uuid,
    object_id: Uuid,
    revision_no: i32,
    content_hash: &str,
    change_summary: Option<&str>,
    source_context: Option<&str>,
    analysis_mode: Option<&str>,
    created_by: Uuid,
    content_markdown: &str,
) -> Result<Uuid, PcError> {
    let document_id: Uuid = sqlx::query_scalar(
        "SELECT id FROM pc.document WHERE tenant_id = $1 AND project_id = $2 \
          AND doc_key LIKE 'pc-object-%' \
          AND id = (SELECT d.id FROM pc.cognition_revision r \
                     JOIN pc.document d ON d.tenant_id = r.tenant_id \
                                  AND d.project_id = r.project_id \
                                  AND d.id = r.document_id \
                    WHERE r.tenant_id = $1 AND r.project_id = $2 AND r.object_id = $3 \
                    ORDER BY r.revision_no DESC LIMIT 1)",
    )
    .bind(tenant_id)
    .bind(project_id)
    .bind(object_id)
    .fetch_optional(&mut **tx)
    .await?
    .ok_or_else(|| PcError::NotFound("object document not found".into()))?;
    let document_revision_id: Uuid = sqlx::query_scalar(
        "INSERT INTO pc.document_revision \
         (tenant_id, project_id, document_id, revision_no, content_hash, content, created_by) \
         VALUES ($1, $2, $3, $4, $5, $6, $7) RETURNING id",
    )
    .bind(tenant_id)
    .bind(project_id)
    .bind(document_id)
    .bind(revision_no)
    .bind(content_hash)
    .bind(content_markdown)
    .bind(created_by)
    .fetch_one(&mut **tx)
    .await?;
    let revision_id: Uuid = sqlx::query_scalar(
        "INSERT INTO pc.cognition_revision \
         (tenant_id, project_id, object_id, revision_no, document_id, document_revision_id, \
          content_hash, change_summary, source_context, analysis_mode, created_by) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11) RETURNING id",
    )
    .bind(tenant_id)
    .bind(project_id)
    .bind(object_id)
    .bind(revision_no)
    .bind(document_id)
    .bind(document_revision_id)
    .bind(content_hash)
    .bind(change_summary)
    .bind(source_context)
    .bind(analysis_mode)
    .bind(created_by)
    .fetch_one(&mut **tx)
    .await?;
    Ok(revision_id)
}

#[allow(clippy::too_many_arguments)]
async fn first_revision_for(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    tenant_id: Uuid,
    project_id: Uuid,
    object_id: Uuid,
    content_hash: &str,
    change_summary: Option<&str>,
    source_context: Option<&str>,
    analysis_mode: Option<&str>,
    created_by: Uuid,
    content_markdown: &str,
) -> Result<Uuid, PcError> {
    // identity 占位行尚无文档：建文档 + 首修订
    let object: (Option<String>, String) =
        sqlx::query_as("SELECT object_key, object_type FROM pc.cognition_object WHERE id = $1")
            .bind(object_id)
            .fetch_one(&mut **tx)
            .await?;
    let (doc_key, canonical_path) = doc_slug(object.0.as_deref(), object_id);
    let document_id: Uuid = sqlx::query_scalar(
        "INSERT INTO pc.document (tenant_id, project_id, doc_key, canonical_path) \
         VALUES ($1, $2, $3, $4) RETURNING id",
    )
    .bind(tenant_id)
    .bind(project_id)
    .bind(&doc_key)
    .bind(&canonical_path)
    .fetch_one(&mut **tx)
    .await?;
    let document_revision_id: Uuid = sqlx::query_scalar(
        "INSERT INTO pc.document_revision \
         (tenant_id, project_id, document_id, revision_no, content_hash, content, created_by) \
         VALUES ($1, $2, $3, 1, $4, $5, $6) RETURNING id",
    )
    .bind(tenant_id)
    .bind(project_id)
    .bind(document_id)
    .bind(content_hash)
    .bind(content_markdown)
    .bind(created_by)
    .fetch_one(&mut **tx)
    .await?;
    let revision_id: Uuid = sqlx::query_scalar(
        "INSERT INTO pc.cognition_revision \
         (tenant_id, project_id, object_id, revision_no, document_id, document_revision_id, \
          content_hash, change_summary, source_context, analysis_mode, created_by) \
         VALUES ($1, $2, $3, 1, $4, $5, $6, $7, $8, $9, $10) RETURNING id",
    )
    .bind(tenant_id)
    .bind(project_id)
    .bind(object_id)
    .bind(document_id)
    .bind(document_revision_id)
    .bind(content_hash)
    .bind(change_summary)
    .bind(source_context)
    .bind(analysis_mode)
    .bind(created_by)
    .fetch_one(&mut **tx)
    .await?;
    Ok(revision_id)
}
