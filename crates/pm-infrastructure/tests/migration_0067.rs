//! 0067_retire_kb_pc_projc 迁移验证：旧 PC/KB/ProjC 领域对象已物理删除，
//! 近邻的 AI-PM 共享对象完整保留。真实数据库，不 Mock。

use pm_application::outbox::handled_event_types;
use sqlx::PgPool;

async fn schema_exists(pool: &PgPool, name: &str) -> bool {
    sqlx::query_scalar::<_, bool>("SELECT EXISTS (SELECT 1 FROM pg_namespace WHERE nspname = $1)")
        .bind(name)
        .fetch_one(pool)
        .await
        .unwrap()
}

async fn table_exists(pool: &PgPool, qualified: &str) -> bool {
    let (schema, table) = qualified.split_once('.').expect("schema.table");
    sqlx::query_scalar::<_, bool>(
        "SELECT EXISTS (
            SELECT 1 FROM pg_class c JOIN pg_namespace n ON n.oid = c.relnamespace
            WHERE n.nspname = $1 AND c.relname = $2 AND c.relkind = 'r')",
    )
    .bind(schema)
    .bind(table)
    .fetch_one(pool)
    .await
    .unwrap()
}

#[sqlx::test(migrations = "../../migrations")]
async fn retired_kb_pc_projc_objects_are_gone(pool: PgPool) {
    for schema in ["kb", "pc", "projc", "platform"] {
        assert!(
            !schema_exists(&pool, schema).await,
            "schema `{schema}` must be dropped by 0067"
        );
    }
    for table in [
        "integration.intake_task",
        "integration.intake_record",
        "integration.repo_analysis_report",
        "ai.baseline_proposal",
        "ai.baseline_item",
        "ai.project_baseline",
    ] {
        assert!(
            !table_exists(&pool, table).await,
            "table `{table}` must be dropped by 0067"
        );
    }
}

#[sqlx::test(migrations = "../../migrations")]
async fn adjacent_aipm_objects_survive(pool: PgPool) {
    for table in [
        "ai.project_document",
        "ai.document_revision",
        "ai.project_knowledge",
        "ai.cognition_run",
        "ai.cognition_item",
        "integration.inbound_event",
        "integration.outbox_event",
        "source.source_input",
        "delivery.requirement_source_input",
        "integration.project_repository",
    ] {
        assert!(
            table_exists(&pool, table).await,
            "table `{table}` is an AI-PM asset and must survive 0067"
        );
    }
}

#[sqlx::test(migrations = "../../migrations")]
async fn retired_outbox_events_are_absent_and_current_catalog_is_excluded(pool: PgPool) {
    const RETIRED_EVENT_TYPES: &[&str] = &[
        "intake.received",
        "kb.analysis.requested",
        "kb.analysis.completed",
        "kb.cognition_signal.emitted",
        "kb.memory.approved",
        "kb.document_revision.published",
        "pc.analyze.requested",
        "pc.decision.submitted",
        "pc.analysis.completed",
        "pc.change_proposed",
        "pc.conflict.detected",
        "pc.cognition.version_published",
        "pc.evidence_requested",
        "projc.change_proposed",
        "projc.cognition.version_published",
        "processing.failed",
        "KnowledgeBaseWriteRequested",
    ];
    let migration = include_str!("../../../migrations/0067_retire_kb_pc_projc.sql");
    assert!(migration.contains("DELETE FROM integration.outbox_event"));
    for event_type in RETIRED_EVENT_TYPES {
        assert!(
            migration.contains(&format!("'{event_type}'")),
            "missing reviewed legacy event {event_type}"
        );
    }
    for event_type in handled_event_types() {
        assert!(
            !migration.contains(&format!("'{event_type}'")),
            "migration targets current event {event_type}"
        );
    }
    let remaining: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM integration.outbox_event WHERE event_type = ANY($1)",
    )
    .bind(RETIRED_EVENT_TYPES)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(
        remaining, 0,
        "retired legacy event rows must not survive 0067"
    );
}
