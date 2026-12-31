use super::*;

/// Git 凭证（SSH Key）统一按作用域归属：`project | product | team`。
/// `scope_id` 同时是私钥密文加密的 AAD 上下文（存量 project scope 行
/// 迁移后 scope_id = project_id，密文无需重写）。
///
/// 仓库绑定 `project_repository.ssh_key_id` 可指向对项目可见的任意作用域 key；
/// 未绑定时回退顺序：Project 默认 → 关联 Product 默认 → owning Team 默认。
pub const CREDENTIAL_SCOPE_PROJECT: &str = "project";
pub const CREDENTIAL_SCOPE_PRODUCT: &str = "product";
pub const CREDENTIAL_SCOPE_TEAM: &str = "team";

/// 作用域归属的 tenant（同时校验作用域存在）。
async fn scope_tenant_id(
    pool: &PgPool,
    scope_type: &str,
    scope_id: Uuid,
) -> Result<Uuid, RepositoryError> {
    let sql = match scope_type {
        CREDENTIAL_SCOPE_PROJECT => {
            "SELECT tenant_id FROM core.project WHERE id = $1 AND status <> 'deleted'"
        }
        CREDENTIAL_SCOPE_PRODUCT => "SELECT tenant_id FROM core.product WHERE id = $1",
        CREDENTIAL_SCOPE_TEAM => "SELECT tenant_id FROM core.team WHERE id = $1",
        _ => return Err(RepositoryError::Validation("invalid credential scope")),
    };
    let tenant: Option<Uuid> = sqlx::query_scalar(sql)
        .bind(scope_id)
        .fetch_optional(pool)
        .await?;
    tenant.ok_or(match scope_type {
        CREDENTIAL_SCOPE_PROJECT => RepositoryError::ProjectNotFound,
        _ => RepositoryError::ScopeNotFound,
    })
}

type KeyRow = (
    Uuid,           // id
    Option<Uuid>,   // project_id
    String,         // scope_type
    Uuid,           // scope_id
    String,         // label
    String,         // public_key
    String,         // fingerprint
    String,         // status
    bool,           // is_default
    DateTime<Utc>,  // created_at
);

const KEY_COLUMNS: &str = "id, project_id, scope_type, scope_id, label, public_key, fingerprint, status, is_default, created_at";

fn key_view(row: KeyRow) -> SshKeyView {
    SshKeyView {
        id: row.0,
        project_id: row.1,
        scope_type: row.2,
        scope_id: row.3,
        label: row.4,
        public_key: row.5,
        fingerprint: row.6,
        status: row.7,
        is_default: row.8,
        created_at: row.9,
    }
}

async fn scope_audit(
    tx: &mut sqlx::Transaction<'static, sqlx::Postgres>,
    tenant_id: Uuid,
    scope_type: &str,
    scope_id: Uuid,
    actor: &AuditActor,
    action: &str,
    key_id: Uuid,
) -> Result<(), sqlx::Error> {
    if scope_type == CREDENTIAL_SCOPE_PROJECT {
        append_audit(tx, scope_id, actor, action, "project_ssh_key", Some(key_id)).await
    } else {
        crate::pm_write::insert_tenant_audit(
            tx,
            tenant_id,
            actor,
            action,
            "project_ssh_key",
            key_id,
            None,
            None,
        )
        .await
    }
}

/// 列出指定作用域全部密钥（含已吊销），默认把排最前，其余按创建时间倒序。
pub async fn list_ssh_keys_in_scope(
    pool: &PgPool,
    scope_type: &str,
    scope_id: Uuid,
) -> Result<Vec<SshKeyView>, RepositoryError> {
    let tenant_id = scope_tenant_id(pool, scope_type, scope_id).await?;
    let rows: Vec<KeyRow> = sqlx::query_as(&format!(
        "SELECT {KEY_COLUMNS} FROM integration.project_ssh_key \
         WHERE tenant_id = $1 AND scope_type = $2 AND scope_id = $3 \
         ORDER BY is_default DESC, created_at DESC"
    ))
    .bind(tenant_id)
    .bind(scope_type)
    .bind(scope_id)
    .fetch_all(pool)
    .await?;
    Ok(rows.into_iter().map(key_view).collect())
}

/// 兼容既有项目调用方：项目作用域列表。
pub async fn list_ssh_keys(
    pool: &PgPool,
    project_id: Uuid,
) -> Result<Vec<SshKeyView>, RepositoryError> {
    list_ssh_keys_in_scope(pool, CREDENTIAL_SCOPE_PROJECT, project_id).await
}

/// 作用域默认 key（is_default 且 active）；wizard 幂等锚点。
async fn default_key_view(
    pool: &PgPool,
    tenant_id: Uuid,
    scope_type: &str,
    scope_id: Uuid,
) -> Result<Option<SshKeyView>, RepositoryError> {
    let row: Option<KeyRow> = sqlx::query_as(&format!(
        "SELECT {KEY_COLUMNS} FROM integration.project_ssh_key \
         WHERE tenant_id = $1 AND scope_type = $2 AND scope_id = $3 \
           AND is_default AND status = 'active'"
    ))
    .bind(tenant_id)
    .bind(scope_type)
    .bind(scope_id)
    .fetch_optional(pool)
    .await?;
    Ok(row.map(key_view))
}

/// 生成或复用指定作用域的默认 key。`rotate=false` 时已有 active 默认把直接返回；
/// `rotate=true` 时覆盖 label='default' 那把为新密钥材料（绑定它的仓库自动跟随）。
/// 其它把的 `is_default` 先清位，保证每 scope 至多一个默认的唯一索引不冲突。
pub async fn ensure_ssh_key_in_scope(
    pool: &PgPool,
    scope_type: &str,
    scope_id: Uuid,
    actor: &AuditActor,
    rotate: bool,
) -> Result<SshKeyView, RepositoryError> {
    let tenant_id = scope_tenant_id(pool, scope_type, scope_id).await?;
    if !rotate {
        if let Some(existing) = default_key_view(pool, tenant_id, scope_type, scope_id).await? {
            return Ok(existing);
        }
    }

    let subject = if scope_type == CREDENTIAL_SCOPE_PROJECT {
        project_code(pool, scope_id).await?
    } else {
        format!("{scope_type}:{scope_id}")
    };
    let generated = secret::generate_ed25519(&format!("ai-pm:{subject}"))?;
    let ciphertext = secret::seal_text(scope_id, generated.private_key.as_bytes())?;
    let project_id = (scope_type == CREDENTIAL_SCOPE_PROJECT).then_some(scope_id);

    let mut tx = pool.begin().await?;
    sqlx::query(
        "UPDATE integration.project_ssh_key SET is_default = false, updated_at = now() \
         WHERE tenant_id = $1 AND scope_type = $2 AND scope_id = $3 \
           AND is_default AND label <> 'default'",
    )
    .bind(tenant_id)
    .bind(scope_type)
    .bind(scope_id)
    .execute(&mut *tx)
    .await?;
    let row: (Uuid, Option<Uuid>, String, Uuid, String, String, String, String, bool, DateTime<Utc>) =
        sqlx::query_as(
            "INSERT INTO integration.project_ssh_key \
             (project_id, scope_type, scope_id, label, key_type, public_key, private_key_ciphertext, \
              fingerprint, is_default, status, created_by, tenant_id) \
             VALUES ($1, $2, $3, 'default', 'ed25519', $4, $5, $6, true, 'active', $7, $8) \
             ON CONFLICT (tenant_id, scope_type, scope_id, label) DO UPDATE SET \
                 key_type = EXCLUDED.key_type, \
                 public_key = EXCLUDED.public_key, \
                 private_key_ciphertext = EXCLUDED.private_key_ciphertext, \
                 fingerprint = EXCLUDED.fingerprint, \
                 status = 'active', \
                 revoked_at = NULL, \
                 is_default = true, \
                 created_by = EXCLUDED.created_by, \
                 updated_at = now() \
             RETURNING id, project_id, scope_type, scope_id, label, public_key, fingerprint, \
                       status, is_default, created_at",
        )
        .bind(project_id)
        .bind(scope_type)
        .bind(scope_id)
        .bind(&generated.public_key)
        .bind(&ciphertext)
        .bind(&generated.fingerprint)
        .bind(actor.principal_id)
        .bind(tenant_id)
        .fetch_one(&mut *tx)
        .await?;
    let view = key_view(row);
    scope_audit(
        &mut tx,
        tenant_id,
        scope_type,
        scope_id,
        actor,
        if rotate {
            "ssh_key.rotated"
        } else {
            "ssh_key.generated"
        },
        view.id,
    )
    .await?;
    tx.commit().await?;
    Ok(view)
}

/// 兼容既有项目调用方：项目作用域生成/轮换默认 key。
pub async fn ensure_ssh_key(
    pool: &PgPool,
    project_id: Uuid,
    actor: &AuditActor,
    rotate: bool,
) -> Result<SshKeyView, RepositoryError> {
    ensure_ssh_key_in_scope(
        pool,
        CREDENTIAL_SCOPE_PROJECT,
        project_id,
        actor,
        rotate,
    )
    .await
}

/// 兼容既有调用方：等同于 rotate=true。
pub async fn generate_ssh_key(
    pool: &PgPool,
    project_id: Uuid,
    actor: &AuditActor,
) -> Result<SshKeyView, RepositoryError> {
    ensure_ssh_key(pool, project_id, actor, true).await
}

/// 导入外部私钥到指定作用域：`ssh-keygen -y` 推导公钥/指纹/key_type，
/// 推导失败（格式错误 / 带口令）→ 400 Validation。按 label 落位：
/// 同名 = 替换该把密钥材料（is_default 保持原状），新名 = 新增一把；
/// 作用域第一把 active key 自动成为默认把。
pub async fn import_ssh_key_in_scope(
    pool: &PgPool,
    scope_type: &str,
    scope_id: Uuid,
    actor: &AuditActor,
    private_key: &str,
    label: &str,
) -> Result<SshKeyView, RepositoryError> {
    let label = require_text(
        Some(label.to_string()),
        "ssh key label is required",
        MAX_KEY_LABEL_LEN,
    )?;
    let tenant_id = scope_tenant_id(pool, scope_type, scope_id).await?;
    let normalized = secret::normalize_private_key(private_key);
    let derived = secret::derive_public_key(&normalized)?;
    let ciphertext = secret::seal_text(scope_id, normalized.as_bytes())?;
    let project_id = (scope_type == CREDENTIAL_SCOPE_PROJECT).then_some(scope_id);

    let mut tx = pool.begin().await?;
    let row: (Uuid, Option<Uuid>, String, Uuid, String, String, String, String, bool, DateTime<Utc>) =
        sqlx::query_as(
            "INSERT INTO integration.project_ssh_key \
             (project_id, scope_type, scope_id, label, key_type, public_key, private_key_ciphertext, \
              fingerprint, is_default, status, created_by, tenant_id) \
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, \
                     NOT EXISTS (SELECT 1 FROM integration.project_ssh_key \
                                 WHERE tenant_id = $9 AND scope_type = $2 AND scope_id = $3 \
                                   AND status = 'active'), \
                     'active', $10, $9) \
             ON CONFLICT (tenant_id, scope_type, scope_id, label) DO UPDATE SET \
                 key_type = EXCLUDED.key_type, \
                 public_key = EXCLUDED.public_key, \
                 private_key_ciphertext = EXCLUDED.private_key_ciphertext, \
                 fingerprint = EXCLUDED.fingerprint, \
                 status = 'active', \
                 revoked_at = NULL, \
                 created_by = EXCLUDED.created_by, \
                 updated_at = now() \
             RETURNING id, project_id, scope_type, scope_id, label, public_key, fingerprint, \
                       status, is_default, created_at",
        )
        .bind(project_id)
        .bind(scope_type)
        .bind(scope_id)
        .bind(&label)
        .bind(&derived.key_type)
        .bind(&derived.public_key)
        .bind(&ciphertext)
        .bind(&derived.fingerprint)
        .bind(tenant_id)
        .bind(actor.principal_id)
        .fetch_one(&mut *tx)
        .await?;
    let view = key_view(row);
    scope_audit(
        &mut tx,
        tenant_id,
        scope_type,
        scope_id,
        actor,
        "ssh_key.imported",
        view.id,
    )
    .await?;
    tx.commit().await?;
    Ok(view)
}

/// 兼容既有项目调用方：项目作用域导入私钥。
pub async fn import_ssh_key(
    pool: &PgPool,
    project_id: Uuid,
    actor: &AuditActor,
    private_key: &str,
    label: &str,
) -> Result<SshKeyView, RepositoryError> {
    import_ssh_key_in_scope(
        pool,
        CREDENTIAL_SCOPE_PROJECT,
        project_id,
        actor,
        private_key,
        label,
    )
    .await
}

/// 吊销指定作用域的一把 key；仍被 verified 仓库绑定引用时拒绝（409 key_in_use）。
pub async fn revoke_ssh_key_in_scope(
    pool: &PgPool,
    scope_type: &str,
    scope_id: Uuid,
    actor: &AuditActor,
    key_id: Uuid,
) -> Result<(), RepositoryError> {
    let tenant_id = scope_tenant_id(pool, scope_type, scope_id).await?;
    let in_use: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM integration.project_repository \
         WHERE ssh_key_id = $1 AND status = 'verified'",
    )
    .bind(key_id)
    .fetch_one(pool)
    .await?;
    if in_use > 0 {
        return Err(RepositoryError::KeyInUse);
    }
    let mut tx = pool.begin().await?;
    let affected = sqlx::query(
        "UPDATE integration.project_ssh_key \
         SET status = 'revoked', revoked_at = now(), updated_at = now() \
         WHERE id = $1 AND tenant_id = $2 AND scope_type = $3 AND scope_id = $4 \
           AND status = 'active'",
    )
    .bind(key_id)
    .bind(tenant_id)
    .bind(scope_type)
    .bind(scope_id)
    .execute(&mut *tx)
    .await?
    .rows_affected();
    if affected == 0 {
        return Err(RepositoryError::SshKeyNotFound);
    }
    scope_audit(
        &mut tx,
        tenant_id,
        scope_type,
        scope_id,
        actor,
        "ssh_key.revoked",
        key_id,
    )
    .await?;
    tx.commit().await?;
    Ok(())
}

/// 兼容既有项目调用方：项目作用域吊销。
pub async fn revoke_ssh_key(
    pool: &PgPool,
    project_id: Uuid,
    actor: &AuditActor,
    key_id: Uuid,
) -> Result<(), RepositoryError> {
    revoke_ssh_key_in_scope(
        pool,
        CREDENTIAL_SCOPE_PROJECT,
        project_id,
        actor,
        key_id,
    )
    .await
}

/// 重命名指定作用域的一把 key（同作用域内 label 冲突 → 409 LabelTaken）。
pub async fn rename_ssh_key_in_scope(
    pool: &PgPool,
    scope_type: &str,
    scope_id: Uuid,
    actor: &AuditActor,
    key_id: Uuid,
    label: &str,
) -> Result<SshKeyView, RepositoryError> {
    let label = require_text(
        Some(label.to_string()),
        "ssh key label is required",
        MAX_KEY_LABEL_LEN,
    )?;
    let tenant_id = scope_tenant_id(pool, scope_type, scope_id).await?;
    let mut tx = pool.begin().await?;
    let row: Option<KeyRow> = sqlx::query_as(
        "UPDATE integration.project_ssh_key SET label = $5, updated_at = now() \
         WHERE id = $1 AND tenant_id = $2 AND scope_type = $3 AND scope_id = $4 \
         RETURNING id, project_id, scope_type, scope_id, label, public_key, fingerprint, \
                   status, is_default, created_at",
    )
    .bind(key_id)
    .bind(tenant_id)
    .bind(scope_type)
    .bind(scope_id)
    .bind(&label)
    .fetch_optional(&mut *tx)
    .await
    .map_err(|e| {
        if e.as_database_error()
            .map(|db| {
                db.constraint()
                    .is_some_and(|c| c == "uq_project_ssh_key_scope_label")
            })
            .unwrap_or(false)
        {
            RepositoryError::LabelTaken
        } else {
            RepositoryError::Db(e)
        }
    })?;
    let Some(row) = row else {
        return Err(RepositoryError::SshKeyNotFound);
    };
    let view = key_view(row);
    scope_audit(
        &mut tx,
        tenant_id,
        scope_type,
        scope_id,
        actor,
        "ssh_key.renamed",
        key_id,
    )
    .await?;
    tx.commit().await?;
    Ok(view)
}

/// 兼容既有项目调用方：项目作用域重命名。
pub async fn rename_ssh_key(
    pool: &PgPool,
    project_id: Uuid,
    actor: &AuditActor,
    key_id: Uuid,
    label: &str,
) -> Result<SshKeyView, RepositoryError> {
    rename_ssh_key_in_scope(
        pool,
        CREDENTIAL_SCOPE_PROJECT,
        project_id,
        actor,
        key_id,
        label,
    )
    .await
}

/// 物理删除指定作用域的一把 key；被任何仓库绑定引用（FK RESTRICT）→ 409 KeyInUse。
pub async fn delete_ssh_key_in_scope(
    pool: &PgPool,
    scope_type: &str,
    scope_id: Uuid,
    actor: &AuditActor,
    key_id: Uuid,
) -> Result<(), RepositoryError> {
    let tenant_id = scope_tenant_id(pool, scope_type, scope_id).await?;
    let mut tx = pool.begin().await?;
    let affected = sqlx::query(
        "DELETE FROM integration.project_ssh_key \
         WHERE id = $1 AND tenant_id = $2 AND scope_type = $3 AND scope_id = $4",
    )
    .bind(key_id)
    .bind(tenant_id)
    .bind(scope_type)
    .bind(scope_id)
    .execute(&mut *tx)
    .await
    .map_err(|e| {
        if e.as_database_error()
            .map(|db| db.is_foreign_key_violation())
            .unwrap_or(false)
        {
            RepositoryError::KeyInUse
        } else {
            RepositoryError::Db(e)
        }
    })?
    .rows_affected();
    if affected == 0 {
        return Err(RepositoryError::SshKeyNotFound);
    }
    scope_audit(
        &mut tx,
        tenant_id,
        scope_type,
        scope_id,
        actor,
        "ssh_key.deleted",
        key_id,
    )
    .await?;
    tx.commit().await?;
    Ok(())
}

/// 兼容既有项目调用方：项目作用域物理删除。
pub async fn delete_ssh_key(
    pool: &PgPool,
    project_id: Uuid,
    actor: &AuditActor,
    key_id: Uuid,
) -> Result<(), RepositoryError> {
    delete_ssh_key_in_scope(
        pool,
        CREDENTIAL_SCOPE_PROJECT,
        project_id,
        actor,
        key_id,
    )
    .await
}

/// 仓库未显式绑定时的作用域回退解析：
/// Project 默认/最新 active → 关联 Product 默认/最新 active → owning Team 默认/最新 active。
/// 返回 `(ciphertext, context_id)`；context_id 为 key 所属 scope_id（加密 AAD）。
pub async fn fallback_key_ciphertext(
    pool: &PgPool,
    project_id: Uuid,
) -> Result<Option<(Vec<u8>, Uuid)>, RepositoryError> {
    let project: Option<(Vec<u8>, Uuid)> = sqlx::query_as(
        "SELECT private_key_ciphertext, scope_id FROM integration.project_ssh_key \
         WHERE scope_type = 'project' AND scope_id = $1 AND status = 'active' \
         ORDER BY is_default DESC, created_at DESC LIMIT 1",
    )
    .bind(project_id)
    .fetch_optional(pool)
    .await?;
    if project.is_some() {
        return Ok(project);
    }

    let product: Option<(Vec<u8>, Uuid)> = sqlx::query_as(
        "SELECT k.private_key_ciphertext, k.scope_id \
           FROM integration.project_ssh_key k \
           JOIN core.product_project_link l \
             ON l.product_id = k.scope_id AND l.tenant_id = k.tenant_id \
            AND l.project_id = $1 AND l.withdrawn_at IS NULL \
          WHERE k.scope_type = 'product' AND k.status = 'active' \
          ORDER BY k.is_default DESC, k.updated_at DESC, k.created_at DESC LIMIT 1",
    )
    .bind(project_id)
    .fetch_optional(pool)
    .await?;
    if product.is_some() {
        return Ok(product);
    }

    let team: Option<(Vec<u8>, Uuid)> = sqlx::query_as(
        "SELECT k.private_key_ciphertext, k.scope_id \
           FROM integration.project_ssh_key k \
           JOIN core.project p ON p.id = $1 AND p.tenant_id = k.tenant_id AND p.team_id = k.scope_id \
          WHERE k.scope_type = 'team' AND k.status = 'active' \
          ORDER BY k.is_default DESC, k.updated_at DESC, k.created_at DESC LIMIT 1",
    )
    .bind(project_id)
    .fetch_optional(pool)
    .await?;
    Ok(team)
}

/// 按 id 取仓库绑定 key 的密文：仅当 key active 且对项目可见
/// （同 Project / 关联 Product / owning Team）才返回 `(ciphertext, scope_id)`。
pub async fn key_ciphertext_by_id(
    pool: &PgPool,
    project_id: Uuid,
    key_id: Uuid,
) -> Result<Option<(Vec<u8>, Uuid)>, RepositoryError> {
    let row: Option<(Vec<u8>, Uuid)> = sqlx::query_as(
        "SELECT k.private_key_ciphertext, k.scope_id \
           FROM integration.project_ssh_key k \
           JOIN core.project p ON p.id = $1 AND p.tenant_id = k.tenant_id \
          WHERE k.id = $2 AND k.status = 'active' \
            AND ( \
              (k.scope_type = 'project' AND k.scope_id = p.id) \
              OR (k.scope_type = 'team' AND k.scope_id = p.team_id) \
              OR (k.scope_type = 'product' AND EXISTS ( \
                    SELECT 1 FROM core.product_project_link l \
                     WHERE l.product_id = k.scope_id AND l.project_id = p.id \
                       AND l.tenant_id = k.tenant_id AND l.withdrawn_at IS NULL)) \
            )",
    )
    .bind(project_id)
    .bind(key_id)
    .fetch_optional(pool)
    .await?;
    Ok(row)
}

/// key 的作用域归属 `(scope_type, scope_id, tenant_id)`；不存在 → None。
pub async fn ssh_key_scope(
    pool: &PgPool,
    key_id: Uuid,
) -> Result<Option<(String, Uuid, Uuid)>, RepositoryError> {
    let row: Option<(String, Uuid, Uuid)> = sqlx::query_as(
        "SELECT scope_type, scope_id, tenant_id FROM integration.project_ssh_key WHERE id = $1",
    )
    .bind(key_id)
    .fetch_optional(pool)
    .await?;
    Ok(row)
}

/// 兼容旧调用：key 所属项目（仅 project scope 返回 Some）。
pub async fn ssh_key_project_id(
    pool: &PgPool,
    key_id: Uuid,
) -> Result<Option<Uuid>, RepositoryError> {
    Ok(ssh_key_scope(pool, key_id)
        .await?
        .and_then(|(scope_type, scope_id, _)| {
            (scope_type == CREDENTIAL_SCOPE_PROJECT).then_some(scope_id)
        }))
}

/// 解密私钥（AAD 上下文 = key 所属 scope_id；rest 不暴露）。
pub fn open_ssh_private_key(
    scope_id: Uuid,
    ciphertext: &[u8],
) -> Result<String, RepositoryError> {
    let plain = secret::open_text(scope_id, ciphertext)?;
    String::from_utf8(plain).map_err(|_| RepositoryError::Crypto)
}

// ----------------------------------------------------------------- repositories
