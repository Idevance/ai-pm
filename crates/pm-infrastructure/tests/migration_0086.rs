//! 0086_remove_legacy_llm_roles 迁移验证。
//!
//! 在 0085 状态（含 0084 的 project_cognition 词表）播种旧 Role 与保留 Role 的
//! 策略/项目覆盖行，手工应用 0086 后验证：
//! - 5 个退役 Role 的 Team 策略与项目覆盖行被物理删除；
//! - 保留 Role（含 project_cognition / knowledge_management / Goal-chat）不受影响；
//! - 两张表的 CHECK 已收缩，旧 Role 无法再写入。

use sqlx::PgPool;
use uuid::Uuid;

const RETIRED_ROLES: &[&str] = &[
    "ai_pm_lead",
    "requirement_analysis",
    "task_analysis",
    "risk_analysis",
    "architecture_analysis",
];

const PRESERVED_ROLES: &[&str] = &[
    "knowledge_management",
    "goal_chat_team_lead",
    "project_cognition",
];

async fn seed_model(pool: &PgPool, tenant_id: Uuid) -> Uuid {
    let principal = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO core.principal (id, kind, display_name, is_active) VALUES ($1, 'human', 'm86-test', true)",
    )
    .bind(principal)
    .execute(pool)
    .await
    .unwrap();
    let provider: Uuid = sqlx::query_scalar(
        "INSERT INTO ai.team_llm_provider \
           (tenant_id, name, provider_type, endpoint, configuration, status, created_by) \
         VALUES ($1, 'm86-provider', 'openai_compatible', 'https://example.invalid/api', '{}'::jsonb, \
                 'not_configured', $2) \
         RETURNING id",
    )
    .bind(tenant_id)
    .bind(principal)
    .fetch_one(pool)
    .await
    .unwrap();
    sqlx::query_scalar(
        "INSERT INTO ai.team_llm_model \
           (tenant_id, provider_id, model_id, display_name, capabilities, context_window, \
            enabled, source, created_by) \
         VALUES ($1, $2, 'm86-model', 'M86 Test Model', ARRAY['text_generation']::text[], 8192, \
                 true, 'manual', $3) \
         RETURNING id",
    )
    .bind(tenant_id)
    .bind(provider)
    .bind(principal)
    .fetch_one(pool)
    .await
    .unwrap()
}

async fn seed_project(pool: &PgPool, tenant_id: Uuid) -> Uuid {
    let customer_id: Uuid = sqlx::query_scalar(
        "INSERT INTO core.customer (tenant_id, name) VALUES ($1, 'm86-customer') RETURNING id",
    )
    .bind(tenant_id)
    .fetch_one(pool)
    .await
    .unwrap();
    let team_id: Uuid = sqlx::query_scalar(
        "INSERT INTO core.team (tenant_id, name) VALUES ($1, 'm86-team') RETURNING id",
    )
    .bind(tenant_id)
    .fetch_one(pool)
    .await
    .unwrap();
    sqlx::query_scalar(
        "INSERT INTO core.project (tenant_id, customer_id, code, name, status, team_id) \
         VALUES ($1, $2, 'M86', 'M86 Project', 'planning', $3) RETURNING id",
    )
    .bind(tenant_id)
    .bind(customer_id)
    .bind(team_id)
    .fetch_one(pool)
    .await
    .unwrap()
}

/// 真实升级用例：将测试库重置为 template0 空库，手工应用 0001..0085，
/// 播种旧/保留 Role 行，再应用 0086 SQL 验证清理与约束收缩。
#[sqlx::test]
async fn migration_0086_cleans_retired_roles_and_preserves_current_roles(pool: PgPool) {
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
    for m in migrator.iter().filter(|m| m.version < 86) {
        sqlx::raw_sql(&m.sql)
            .execute(&pool)
            .await
            .expect("pre-0086 migration chain must apply cleanly");
    }

    let tenant = pm_domain::SYSTEM_TENANT;
    let model = seed_model(&pool, tenant).await;
    let project = seed_project(&pool, tenant).await;
    let author = Uuid::new_v4();

    for role in RETIRED_ROLES.iter().chain(PRESERVED_ROLES.iter()) {
        sqlx::query(
            "INSERT INTO ai.team_llm_model_policy (tenant_id, role_key, model_id, updated_by) \
             VALUES ($1, $2, $3, $4)",
        )
        .bind(tenant)
        .bind(role)
        .bind(model)
        .bind(author)
        .execute(&pool)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO ai.project_ai_model_override \
               (tenant_id, project_id, role_key, model_id, updated_by) \
             VALUES ($1, $2, $3, $4, $5)",
        )
        .bind(tenant)
        .bind(project)
        .bind(role)
        .bind(model)
        .bind(author)
        .execute(&pool)
        .await
        .unwrap();
    }

    let m86 = migrator
        .iter()
        .find(|m| m.version == 86)
        .expect("migration 0086 must exist");
    sqlx::raw_sql(&m86.sql)
        .execute(&pool)
        .await
        .expect("migration 0086 must apply over seeded legacy rows");

    let retired_policy: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM ai.team_llm_model_policy WHERE role_key = ANY($1)",
    )
    .bind(RETIRED_ROLES)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(retired_policy, 0, "retired policy rows must be deleted");

    let retired_override: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM ai.project_ai_model_override WHERE role_key = ANY($1)",
    )
    .bind(RETIRED_ROLES)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(retired_override, 0, "retired override rows must be deleted");

    let preserved_policy: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM ai.team_llm_model_policy WHERE role_key = ANY($1)",
    )
    .bind(PRESERVED_ROLES)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(
        preserved_policy,
        PRESERVED_ROLES.len() as i64,
        "current policy rows must survive 0086"
    );

    let preserved_override: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM ai.project_ai_model_override WHERE role_key = ANY($1)",
    )
    .bind(PRESERVED_ROLES)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(
        preserved_override,
        PRESERVED_ROLES.len() as i64,
        "current override rows must survive 0086"
    );

    for role in RETIRED_ROLES {
        let policy_insert = sqlx::query(
            "INSERT INTO ai.team_llm_model_policy (tenant_id, role_key, model_id, updated_by) \
             VALUES ($1, $2, $3, $4)",
        )
        .bind(tenant)
        .bind(role)
        .bind(model)
        .bind(author)
        .execute(&pool)
        .await;
        assert!(
            policy_insert.is_err(),
            "retired role must be rejected by team policy CHECK: {role}"
        );

        let override_insert = sqlx::query(
            "INSERT INTO ai.project_ai_model_override \
               (tenant_id, project_id, role_key, model_id, updated_by) \
             VALUES ($1, $2, $3, $4, $5)",
        )
        .bind(tenant)
        .bind(project)
        .bind(role)
        .bind(model)
        .bind(author)
        .execute(&pool)
        .await;
        assert!(
            override_insert.is_err(),
            "retired role must be rejected by override CHECK: {role}"
        );
    }
}
