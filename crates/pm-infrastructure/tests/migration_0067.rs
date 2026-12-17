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

/// 0067 `DELETE outbox_event` 的退役事件类型清单（与迁移 SQL 逐条对应；
/// 见迁移注释：DDL 无 event_type 约束，纯数据清理，含已删目录行
/// `KnowledgeBaseWriteRequested`）。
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

/// 真实数据用例：在 0067 之前（0001..0066）播种旧领域事件行与当前目录事件行，
/// 手工应用 0067 后验证旧行被物理 DELETE、当前目录行不受影响。
/// `#[sqlx::test]` 不带 `migrations` 参数（pm-infrastructure 下无 crate 级
/// migrations 目录）→ 不跑迁移；但 CREATE DATABASE 缺省克隆 template1，本机
/// （wp6-pg16）的 template1 已被 seed_test_template 预置为全链已迁移状态
/// （含 0067），CI 的 template1 则是处女库。为两端确定性一致，先把本用例的
/// 测试库重置为 template0 空库，再经 `raw_sql` 分段手工应用迁移序列，
/// 以便在 0067 之前插入迁移前数据。
#[sqlx::test]
async fn migration_0067_deletes_seeded_legacy_rows_and_spares_current_rows(pool: PgPool) {
    let test_db: String = sqlx::query_scalar("SELECT current_database()")
        .fetch_one(&pool)
        .await
        .unwrap();
    let admin_url = std::env::var("DATABASE_URL").expect("sqlx::test requires DATABASE_URL");
    let admin_opts: sqlx::postgres::PgConnectOptions =
        admin_url.parse().expect("DATABASE_URL must parse");
    let admin_pool = sqlx::postgres::PgPoolOptions::new()
        .max_connections(1)
        .connect_with(admin_opts.clone().database("postgres"))
        .await
        .expect("admin connection to postgres database");
    sqlx::query(&format!(
        "DROP DATABASE IF EXISTS \"{test_db}\" WITH (FORCE)"
    ))
    .execute(&admin_pool)
    .await
    .unwrap();
    sqlx::query(&format!("CREATE DATABASE \"{test_db}\" TEMPLATE template0"))
        .execute(&admin_pool)
        .await
        .unwrap();
    admin_pool.close().await;
    let pool = sqlx::postgres::PgPoolOptions::new()
        .max_connections(5)
        .connect_with(admin_opts.database(&test_db))
        .await
        .expect("reconnect to reset test database");

    let migrator = sqlx::migrate!("../../migrations");
    for m in migrator.iter().filter(|m| m.version < 67) {
        sqlx::raw_sql(&m.sql)
            .execute(&pool)
            .await
            .expect("pre-0067 migration chain must apply cleanly");
    }

    // 取退役清单前 3 个类型播种旧事件；当前目录取 2 个 has_handler 类型播种对照行。
    let seeded_legacy = &RETIRED_EVENT_TYPES[..3];
    let current_types: Vec<&str> = handled_event_types().take(2).collect();
    assert_eq!(
        current_types.len(),
        2,
        "event catalog must expose at least two handled types"
    );
    for event_type in seeded_legacy.iter().chain(current_types.iter()) {
        // project_id 自 0016 起可空；NULL 使 (tenant_id, project_id) 复合外键
        // 按缺省 MATCH SIMPLE 语义直接满足，无需构造 core.project 行；
        // tenant_id 无独立外键。
        sqlx::query(
            "INSERT INTO integration.outbox_event \
             (project_id, event_type, aggregate_type, aggregate_id, payload, \
              idempotency_key, tenant_id) \
             VALUES (NULL, $1, 'seed', 'seed', '{}'::jsonb, $1, gen_random_uuid())",
        )
        .bind(event_type)
        .execute(&pool)
        .await
        .unwrap();
    }

    let m67 = migrator
        .iter()
        .find(|m| m.version == 67)
        .expect("migration 0067 must exist");
    sqlx::raw_sql(&m67.sql)
        .execute(&pool)
        .await
        .expect("migration 0067 must apply over seeded data");

    let legacy_left: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM integration.outbox_event WHERE event_type = ANY($1)",
    )
    .bind(seeded_legacy)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(
        legacy_left, 0,
        "seeded legacy event rows must be deleted by 0067"
    );

    let current_left: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM integration.outbox_event WHERE event_type = ANY($1)",
    )
    .bind(&current_types)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(
        current_left as usize,
        current_types.len(),
        "current catalog event rows must not be touched by 0067"
    );
}
