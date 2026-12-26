//! Execution reference resolution (DEV-TASK-157 / D28-1): the
//! `bootstrap_reference` a harness receives at bootstrap is a
//! `delivery.task_run` primary key. Locating it back to the
//! `(project, task, run, attempt)` tuple plus the task's working instructions
//! happens at MCP time inside AI-PM (D27-2: "a selector, never an
//! authorization") — this module only *locates*; the caller-side visibility
//! gate is applied by the pm-mcp tool layer with the existing `ensure_member`
//! family (D28-3, no new permission semantics) before any field is returned.

use sqlx::{PgPool, Row};
use uuid::Uuid;

/// One execution reference: the `(project, task, run, attempt)` tuple plus
/// the human-readable working context of the task.
#[derive(Debug, Clone)]
pub struct ExecutionRef {
    pub project_id: Uuid,
    pub task_id: Uuid,
    /// The resolved run itself (`execution_id` echoes back as `run_id`).
    pub run_id: Uuid,
    pub attempt_no: i32,
    pub project_name: String,
    pub title: String,
    /// Harness working instruction (`delivery.task.description`; may be null).
    pub description: Option<String>,
}

#[derive(Debug, thiserror::Error)]
pub enum ExecutionResolveError {
    /// No run with this id. Whether a *found* run is visible to the caller is
    /// decided by the tool layer's visibility gate — both collapse into the
    /// same caller-visible not-found body there.
    #[error("execution reference not found")]
    NotFound,
    #[error("database error: {0}")]
    Db(#[from] sqlx::Error),
}

/// Locates one `delivery.task_run` primary key and joins the owning project's
/// name and the task's `title`/`description` in a single query — one run is
/// one row, so there is no N+1.
pub async fn resolve_execution(
    pool: &PgPool,
    execution_id: Uuid,
) -> Result<ExecutionRef, ExecutionResolveError> {
    let row = sqlx::query(
        "SELECT r.project_id, r.task_id, r.id AS run_id, r.attempt_no, \
                p.name AS project_name, t.title, t.description \
         FROM delivery.task_run r \
         JOIN core.project p ON p.id = r.project_id \
         JOIN delivery.task t ON t.id = r.task_id \
         WHERE r.id = $1",
    )
    .bind(execution_id)
    .fetch_optional(pool)
    .await
    .map_err(ExecutionResolveError::Db)?;
    row.map(|row| ExecutionRef {
        project_id: row.get("project_id"),
        task_id: row.get("task_id"),
        run_id: row.get("run_id"),
        attempt_no: row.get("attempt_no"),
        project_name: row.get("project_name"),
        title: row.get("title"),
        description: row.get("description"),
    })
    .ok_or(ExecutionResolveError::NotFound)
}
