use super::*;

pub async fn list_repositories(
    pool: &PgPool,
    project_id: Uuid,
) -> Result<Vec<RepositoryRow>, RepositoryError> {
    project_code(pool, project_id).await?;
    let rows = sqlx::query_as::<_, RepositoryRow>(
        "SELECT id, project_id, name, url, role, default_branch, description, \
                ssh_key_id, status, head_commit_sha, selected_branch, selected_commit, selected_confirmed_at, selected_confirmed_by, last_verified_at, \
                last_error_code, last_error_detail, revision, created_at, updated_at \
         FROM integration.project_repository \
         WHERE project_id = $1 \
         ORDER BY created_at ASC, name ASC",
    )
    .bind(project_id)
    .fetch_all(pool)
    .await?;
    Ok(rows)
}

pub async fn create_repository(
    pool: &PgPool,
    project_id: Uuid,
    actor: &AuditActor,
    req: CreateRepositoryRequest,
) -> Result<RepositoryRow, RepositoryError> {
    project_code(pool, project_id).await?;
    let name = require_text(Some(req.name), "repository name is required", MAX_NAME_LEN)?;
    let url = normalize_url(&req.url)?;
    let role = normalize_role(req.role.as_deref().unwrap_or("main"))?;
    let default_branch = optional_text(req.default_branch, MAX_BRANCH_LEN)?;
    let description = optional_text(req.description, MAX_DESCRIPTION_LEN)?;
    let selected_branch = optional_text(req.selected_branch, MAX_BRANCH_LEN)?;
    let selected_commit = optional_text(req.selected_commit, MAX_COMMIT_SHA_LEN)?;
    if selected_commit.is_some() && selected_branch.is_none() {
        return Err(RepositoryError::Validation(
            "selected_branch is required when selected_commit is provided",
        ));
    }

    let mut tx = pool.begin().await?;
    let row = sqlx::query_as::<_, RepositoryRow>(
        "INSERT INTO integration.project_repository \
         (project_id, name, url, role, default_branch, description, tenant_id, \
          selected_branch, selected_commit, selected_confirmed_at, selected_confirmed_by) \
         VALUES ($1, $2, $3, $4, $5, $6, \
                 (SELECT tenant_id FROM core.project WHERE id = $1), $7, $8, \
                 CASE WHEN $8 IS NOT NULL THEN now() END, \
                 CASE WHEN $8 IS NOT NULL THEN $9 END) \
         RETURNING id, project_id, name, url, role, default_branch, description, \
                   ssh_key_id, status, head_commit_sha, selected_branch, selected_commit, \
                   selected_confirmed_at, selected_confirmed_by, last_verified_at, \
                   last_error_code, last_error_detail, revision, created_at, updated_at",
    )
    .bind(project_id)
    .bind(&name)
    .bind(&url)
    .bind(&role)
    .bind(&default_branch)
    .bind(&description)
    .bind(&selected_branch)
    .bind(&selected_commit)
    .bind(actor.principal_id)
    .fetch_one(&mut *tx)
    .await
    .map_err(|e| match &e {
        sqlx::Error::Database(db) if db.is_unique_violation() => RepositoryError::Duplicate,
        _ => RepositoryError::Db(e),
    })?;

    // 接入时用户显式给出初始基准 = 首次人工确认（S01-03 §5.2），落 append-only 确认记录。
    if let Some(commit) = selected_commit.clone() {
        sqlx::query(
            "INSERT INTO integration.repository_version_confirmation \
             (tenant_id, repository_id, previous_branch, previous_commit, \
              selected_branch, selected_commit, confirmed_by) \
             VALUES ((SELECT tenant_id FROM core.project WHERE id = $1), $2, \
                     NULL, NULL, $3, $4, $5)",
        )
        .bind(project_id)
        .bind(row.id)
        .bind(&selected_branch)
        .bind(&commit)
        .bind(actor.principal_id)
        .execute(&mut *tx)
        .await?;
    }

    append_audit(
        &mut tx,
        project_id,
        actor,
        "repository.created",
        "project_repository",
        Some(row.id),
    )
    .await?;
    tx.commit().await?;
    Ok(row)
}

/// 更新仓库身份/角色/分支/备注。**不触碰** selected_*（Confirmed 基准）——
/// 那只能走 `confirm_repository_version`（S01-03 §5.1：不得绕过人工确认）。
pub async fn update_repository(
    pool: &PgPool,
    repository_id: Uuid,
    actor: &AuditActor,
    req: UpdateRepositoryRequest,
) -> Result<RepositoryRow, RepositoryError> {
    let name = require_text(Some(req.name), "repository name is required", MAX_NAME_LEN)?;
    let url = normalize_url(&req.url)?;
    let role = normalize_role(req.role.as_deref().unwrap_or("main"))?;
    let default_branch = optional_text(req.default_branch, MAX_BRANCH_LEN)?;
    let description = optional_text(req.description, MAX_DESCRIPTION_LEN)?;

    let mut tx = pool.begin().await?;
    let existing: Option<(Uuid, i64)> = sqlx::query_as(
        "SELECT project_id, revision FROM integration.project_repository WHERE id = $1",
    )
    .bind(repository_id)
    .fetch_optional(&mut *tx)
    .await?;
    let (project_id, revision) = existing.ok_or(RepositoryError::NotFound)?;
    if revision != req.revision {
        return Err(RepositoryError::RevisionConflict);
    }

    let row = sqlx::query_as::<_, RepositoryRow>(
        "UPDATE integration.project_repository SET \
             name = $2, url = $3, role = $4, default_branch = $5, description = $6, \
             revision = revision + 1, updated_at = now() \
         WHERE id = $1 \
         RETURNING id, project_id, name, url, role, default_branch, description, \
                   ssh_key_id, status, head_commit_sha, selected_branch, selected_commit, selected_confirmed_at, selected_confirmed_by, last_verified_at, \
                   last_error_code, last_error_detail, revision, created_at, updated_at",
    )
    .bind(repository_id)
    .bind(&name)
    .bind(&url)
    .bind(&role)
    .bind(&default_branch)
    .bind(&description)
    .fetch_one(&mut *tx)
    .await
    .map_err(|e| match &e {
        sqlx::Error::Database(db) if db.is_unique_violation() => RepositoryError::Duplicate,
        _ => RepositoryError::Db(e),
    })?;

    append_audit(
        &mut tx,
        project_id,
        actor,
        "repository.updated",
        "project_repository",
        Some(row.id),
    )
    .await?;
    tx.commit().await?;
    Ok(row)
}

pub async fn delete_repository(
    pool: &PgPool,
    repository_id: Uuid,
    actor: &AuditActor,
) -> Result<(), RepositoryError> {
    let mut tx = pool.begin().await?;
    let project_id: Option<Uuid> =
        sqlx::query_scalar("SELECT project_id FROM integration.project_repository WHERE id = $1")
            .bind(repository_id)
            .fetch_optional(&mut *tx)
            .await?;
    let project_id = project_id.ok_or(RepositoryError::NotFound)?;

    let deleted = sqlx::query("DELETE FROM integration.project_repository WHERE id = $1")
        .bind(repository_id)
        .execute(&mut *tx)
        .await;
    // 历史引用保护（基线 §5.1；迁移 0031 把仓库引用换轨为 ON DELETE RESTRICT）：
    // 被 Import / Finding / Task 引用的仓库**不可物理删除**，映射为领域错误而不是 500。
    if let Err(err) = deleted {
        if err
            .as_database_error()
            .map(|db| db.is_foreign_key_violation())
            .unwrap_or(false)
        {
            return Err(RepositoryError::HasHistory);
        }
        return Err(err.into());
    }
    append_audit(
        &mut tx,
        project_id,
        actor,
        "repository.deleted",
        "project_repository",
        Some(repository_id),
    )
    .await?;
    tx.commit().await?;
    Ok(())
}

// ------------------------------------------------------------------- internals

/// 一次可达性校验的结果（同时已回写到仓库行）。
#[derive(Debug, Clone, Serialize)]
pub struct VerifyOutcome {
    pub repository_id: Uuid,
    pub status: String,
    pub default_branch: Option<String>,
    pub head_commit_sha: Option<String>,
    pub error_code: Option<String>,
    pub error_detail: Option<String>,
}

/// 归档：保留行与历史，只把状态置 `archived`。
pub async fn archive_repository(
    pool: &PgPool,
    repository_id: Uuid,
    actor: &AuditActor,
) -> Result<RepositoryRow, RepositoryError> {
    let mut tx = pool.begin().await?;
    let project_id: Option<Uuid> =
        sqlx::query_scalar("SELECT project_id FROM integration.project_repository WHERE id = $1")
            .bind(repository_id)
            .fetch_optional(&mut *tx)
            .await?;
    let project_id = project_id.ok_or(RepositoryError::NotFound)?;

    let row = sqlx::query_as::<_, RepositoryRow>(
        "UPDATE integration.project_repository \
         SET status = 'archived', revision = revision + 1, updated_at = now() \
         WHERE id = $1 \
         RETURNING id, project_id, name, url, role, default_branch, description, \
                   ssh_key_id, status, head_commit_sha, selected_branch, selected_commit, selected_confirmed_at, selected_confirmed_by, last_verified_at, \
                   last_error_code, last_error_detail, revision, created_at, updated_at",
    )
    .bind(repository_id)
    .fetch_one(&mut *tx)
    .await?;

    append_audit(
        &mut tx,
        project_id,
        actor,
        "repository.archived",
        "project_repository",
        Some(repository_id),
    )
    .await?;
    tx.commit().await?;
    Ok(row)
}

/// 仓库绑定/解绑 SSH key（迁移 0022，PUT /repositories/{id}/ssh-key）。
/// `Some(key_id)` = 绑定该项目下的 active key；`None` = 解绑（回退项目默认）。
/// 不走 PATCH revision（同 verify：治理动作不经乐观并发），已归档仓库拒绝。
pub async fn bind_repository_ssh_key(
    pool: &PgPool,
    repository_id: Uuid,
    actor: &AuditActor,
    ssh_key_id: Option<Uuid>,
) -> Result<RepositoryRow, RepositoryError> {
    let mut tx = pool.begin().await?;
    let repo: Option<(Uuid, String)> = sqlx::query_as(
        "SELECT project_id, status FROM integration.project_repository WHERE id = $1",
    )
    .bind(repository_id)
    .fetch_optional(&mut *tx)
    .await?;
    let (project_id, status) = repo.ok_or(RepositoryError::NotFound)?;
    if status == "archived" {
        return Err(RepositoryError::Archived);
    }
    if let Some(key_id) = ssh_key_id {
        let key: Option<(String, Uuid, String)> = sqlx::query_as(
            "SELECT k.scope_type, k.scope_id, k.status \
               FROM integration.project_ssh_key k \
               JOIN core.project p ON p.id = $2 AND p.tenant_id = k.tenant_id \
              WHERE k.id = $1 \
                AND ( \
                  (k.scope_type = 'project' AND k.scope_id = p.id) \
                  OR (k.scope_type = 'team' AND k.scope_id = p.team_id) \
                  OR (k.scope_type = 'product' AND EXISTS ( \
                        SELECT 1 FROM core.product_project_link l \
                         WHERE l.product_id = k.scope_id AND l.project_id = p.id \
                           AND l.tenant_id = k.tenant_id AND l.withdrawn_at IS NULL)) \
                )",
        )
        .bind(key_id)
        .bind(project_id)
        .fetch_optional(&mut *tx)
        .await?;
        let Some((_scope_type, _scope_id, key_status)) = key else {
            return Err(RepositoryError::SshKeyNotFound);
        };
        if key_status != "active" {
            return Err(RepositoryError::Validation("ssh key is revoked"));
        }
    }

    let row = sqlx::query_as::<_, RepositoryRow>(
        "UPDATE integration.project_repository SET ssh_key_id = $2, updated_at = now() \
         WHERE id = $1 \
         RETURNING id, project_id, name, url, role, default_branch, description, \
                   ssh_key_id, status, head_commit_sha, selected_branch, selected_commit, \
                   selected_confirmed_at, selected_confirmed_by, last_verified_at, \
                   last_error_code, last_error_detail, revision, created_at, updated_at",
    )
    .bind(repository_id)
    .bind(ssh_key_id)
    .fetch_one(&mut *tx)
    .await?;

    append_audit(
        &mut tx,
        project_id,
        actor,
        if ssh_key_id.is_some() {
            "repository.ssh_key_bound"
        } else {
            "repository.ssh_key_unbound"
        },
        "project_repository",
        Some(repository_id),
    )
    .await?;
    tx.commit().await?;
    Ok(row)
}

/// 人类确认更新项目采用基准（G-05 承载，POST /update-version）。
///
/// S01-03 §5.2：Observed HEAD（`head_commit_sha`）只属 verify 自动回写；
/// 本函数只写 `selected_*`（Confirmed Commit）并追加 append-only 确认记录
/// （谁/何时/从什么/到什么/原因），不触碰任何正式基线（S01-05 边界 §一）。
/// 已归档仓库不得确认（软解绑后基准治理停止）。
pub async fn confirm_repository_version(
    pool: &PgPool,
    repository_id: Uuid,
    actor: &AuditActor,
    req: ConfirmVersionRequest,
) -> Result<RepositoryRow, RepositoryError> {
    let branch = require_text(
        Some(req.selected_branch),
        "selected branch is required",
        MAX_BRANCH_LEN,
    )?;
    let commit = require_text(
        Some(req.selected_commit),
        "selected commit is required",
        MAX_COMMIT_SHA_LEN,
    )?;
    let reason = optional_text(req.reason, MAX_DESCRIPTION_LEN)?;

    let mut tx = pool.begin().await?;
    type Row = Option<(
        Uuid,
        Option<String>,
        Option<String>,
        Option<String>,
        Option<Uuid>,
        String,
        String,
        String,
        Uuid,
    )>;
    let existing: Row = sqlx::query_as(
        "SELECT r.project_id, r.selected_branch, r.selected_commit, r.head_commit_sha, \
                r.selected_confirmed_by, r.status, r.name, r.url, \
                (SELECT tenant_id FROM core.project WHERE id = r.project_id) \
         FROM integration.project_repository r WHERE r.id = $1",
    )
    .bind(repository_id)
    .fetch_optional(&mut *tx)
    .await?;
    let (project_id, prev_branch, prev_commit, _observed_head, _prev_by, status, ..) =
        existing.ok_or(RepositoryError::NotFound)?;
    if status == "archived" {
        return Err(RepositoryError::Archived);
    }

    sqlx::query(
        "INSERT INTO integration.repository_version_confirmation \
         (tenant_id, repository_id, previous_branch, previous_commit, \
          selected_branch, selected_commit, reason, confirmed_by) \
         VALUES ((SELECT tenant_id FROM core.project WHERE id = $1), $2, \
                 $3, $4, $5, $6, $7, $8)",
    )
    .bind(project_id)
    .bind(repository_id)
    .bind(&prev_branch)
    .bind(&prev_commit)
    .bind(&branch)
    .bind(&commit)
    .bind(&reason)
    .bind(actor.principal_id)
    .execute(&mut *tx)
    .await?;

    let row = sqlx::query_as::<_, RepositoryRow>(
        "UPDATE integration.project_repository SET \
             selected_branch = $2, selected_commit = $3, \
             selected_confirmed_at = now(), selected_confirmed_by = $4, \
             revision = revision + 1, updated_at = now() \
         WHERE id = $1 \
         RETURNING id, project_id, name, url, role, default_branch, description, \
                   ssh_key_id, status, head_commit_sha, selected_branch, selected_commit, \
                   selected_confirmed_at, selected_confirmed_by, last_verified_at, \
                   last_error_code, last_error_detail, revision, created_at, updated_at",
    )
    .bind(repository_id)
    .bind(&branch)
    .bind(&commit)
    .bind(actor.principal_id)
    .fetch_one(&mut *tx)
    .await?;

    append_audit(
        &mut tx,
        project_id,
        actor,
        "repository.version_confirmed",
        "project_repository",
        Some(repository_id),
    )
    .await?;
    tx.commit().await?;

    Ok(row)
}

/// `git ls-remote --heads` 校验可达性并回写状态。
///
/// SSH 地址必须有 active 项目密钥；本地 `file://`（测试夹具）走匿名。
/// 失败不返回 Err（除数据库错误），而是把仓库标记为 `unreachable` 并给出
/// 稳定错误码，供前端展示原因。
/// verify 初始行投影。
type VerifyRepoRow = (
    Uuid,           // project_id
    String,         // url
    Option<String>, // default_branch
    Option<Uuid>,   // ssh_key_id（仓库级绑定；None = 跟随项目默认）
);

pub async fn verify_repository(
    pool: &PgPool,
    repository_id: Uuid,
    actor: &AuditActor,
) -> Result<VerifyOutcome, RepositoryError> {
    let row: Option<VerifyRepoRow> = sqlx::query_as(
        "SELECT project_id, url, default_branch, ssh_key_id \
         FROM integration.project_repository WHERE id = $1",
    )
    .bind(repository_id)
    .fetch_optional(pool)
    .await?;
    let (project_id, url, current_branch, bound_key) = row.ok_or(RepositoryError::NotFound)?;

    // 迁移 0090：绑定 key 必须对项目可见；未绑定回退项目默认 → 关联产品默认 → owning Team 默认。
    let resolved_key: Option<(Vec<u8>, Uuid)> = match bound_key {
        Some(key_id) => key_ciphertext_by_id(pool, project_id, key_id).await?,
        None => fallback_key_ciphertext(pool, project_id).await?,
    };

    let is_ssh = url.starts_with("ssh://") || url.starts_with("git@");
    let outcome = if is_ssh && resolved_key.is_none() {
        VerifyOutcome {
            repository_id,
            status: "unreachable".to_string(),
            default_branch: current_branch,
            head_commit_sha: None,
            error_code: Some("ssh_key_missing".to_string()),
            error_detail: Some("no active ssh key bound to this repository".to_string()),
        }
    } else {
        let material = match resolved_key {
            Some((bytes, context_id)) => {
                let private = open_ssh_private_key(context_id, &bytes)?;
                Some(git_access::write_temp_key(&private)?)
            }
            None => None,
        };
        let key_path = material.as_ref().map(|m| m.key_path());
        let result = git_access::ls_remote(
            &url,
            key_path.as_deref(),
            std::time::Duration::from_secs(30),
        )
        .await;
        match result {
            Ok(heads) => {
                let branch = current_branch
                    .clone()
                    .filter(|wanted| heads.iter().any(|h| &h.branch == wanted))
                    .or_else(|| {
                        heads
                            .iter()
                            .find(|h| h.branch == "main")
                            .map(|h| h.branch.clone())
                    })
                    .or_else(|| {
                        heads
                            .iter()
                            .find(|h| h.branch == "master")
                            .map(|h| h.branch.clone())
                    })
                    .or_else(|| heads.first().map(|h| h.branch.clone()));
                let sha = branch.as_ref().and_then(|branch| {
                    heads
                        .iter()
                        .find(|h| &h.branch == branch)
                        .map(|h| h.sha.clone())
                });
                VerifyOutcome {
                    repository_id,
                    status: "verified".to_string(),
                    default_branch: branch,
                    head_commit_sha: sha,
                    error_code: None,
                    error_detail: None,
                }
            }
            Err(err) => {
                let (code, detail) = match &err {
                    GitError::Timeout => ("timeout", "git ls-remote timed out".to_string()),
                    GitError::AuthFailed => ("auth_failed", err.to_string()),
                    GitError::NotFound => ("not_found", err.to_string()),
                    GitError::Network(msg) => ("network_error", msg.clone()),
                    GitError::TooLarge => ("too_large", err.to_string()),
                    GitError::Other(msg) => ("git_failed", msg.clone()),
                    GitError::Io(msg) => ("git_failed", msg.clone()),
                };
                let detail = detail.chars().take(500).collect::<String>();
                VerifyOutcome {
                    repository_id,
                    status: "unreachable".to_string(),
                    default_branch: current_branch,
                    head_commit_sha: None,
                    error_code: Some(code.to_string()),
                    error_detail: Some(detail),
                }
            }
        }
    };

    let mut tx = pool.begin().await?;
    sqlx::query(
        "UPDATE integration.project_repository SET \
             status = $2, default_branch = $3, head_commit_sha = $4, \
             last_verified_at = now(), last_error_code = $5, last_error_detail = $6, \
             revision = revision + 1, updated_at = now() \
         WHERE id = $1",
    )
    .bind(repository_id)
    .bind(&outcome.status)
    .bind(&outcome.default_branch)
    .bind(&outcome.head_commit_sha)
    .bind(&outcome.error_code)
    .bind(&outcome.error_detail)
    .execute(&mut *tx)
    .await?;
    append_audit(
        &mut tx,
        project_id,
        actor,
        "repository.verified",
        "project_repository",
        Some(repository_id),
    )
    .await?;
    tx.commit().await?;

    Ok(outcome)
}
