//! T1（P0-1）验收：Team LLM 策略 role_key 词表扩展（DEV-TASK-168 迁移 0083）。
//!
//! 修复前：`goal_chat_team_lead` 在 Rust `ROLE_KEYS` 常量中但不在
//! `ai.team_llm_model_policy` / `ai.project_ai_model_override` 的 role_key
//! CHECK 内——策略行无法写入，Goal-chat 实际恒落 `general`（证据 B §4.5）。
//! 迁移后：8 个既有语义键 + `goal_chat_team_lead` + 三个成员键可写；
//! 词表外键仍被 CHECK 拒绝；成员目录种子三行就位。

use sqlx::PgPool;
use uuid::Uuid;

/// 置备一租户可用的 Provider + Model（策略行的 FK 依赖），返回 model_id。
async fn seed_model(pool: &PgPool, tenant_id: Uuid) -> Uuid {
    let principal = Uuid::new_v4();
    sqlx::query("INSERT INTO core.principal (id, kind, display_name, is_active) VALUES ($1, 'human', 't1-test', true)")
        .bind(principal)
        .execute(pool)
        .await
        .unwrap();
    let provider: Uuid = sqlx::query_scalar(
        "INSERT INTO ai.team_llm_provider \
           (tenant_id, name, provider_type, endpoint, configuration, status, created_by) \
         VALUES ($1, 't1-provider', 'openai_compatible', 'https://example.invalid/api', '{}'::jsonb, \
                 'not_configured', $2) \
         RETURNING id",
    )
    .bind(tenant_id)
    .bind(principal)
    .fetch_one(pool)
    .await
    .unwrap();
    let model: Uuid = sqlx::query_scalar(
        "INSERT INTO ai.team_llm_model \
           (tenant_id, provider_id, model_id, display_name, capabilities, context_window, \
            enabled, source, created_by) \
         VALUES ($1, $2, 't1-model', 'T1 Test Model', ARRAY['text_generation']::text[], 8192, \
                 true, 'manual', $3) \
         RETURNING id",
    )
    .bind(tenant_id)
    .bind(provider)
    .bind(principal)
    .fetch_one(pool)
    .await
    .unwrap();
    model
}

#[sqlx::test(migrations = "../../migrations")]
async fn goal_chat_team_lead_policy_row_is_writable(pool: PgPool) {
    let tenant = pm_domain::SYSTEM_TENANT;
    let model = seed_model(&pool, tenant).await;
    let author = Uuid::new_v4();

    // P0-1 核心：修复前该 INSERT 触发 CHECK 违例；迁移后必须成功。
    sqlx::query(
        "INSERT INTO ai.team_llm_model_policy (tenant_id, role_key, model_id, updated_by) \
         VALUES ($1, 'goal_chat_team_lead', $2, $3)",
    )
    .bind(tenant)
    .bind(model)
    .bind(author)
    .execute(&pool)
    .await
    .unwrap();
}

#[sqlx::test(migrations = "../../migrations")]
async fn member_role_keys_are_writable_and_others_still_rejected(pool: PgPool) {
    let tenant = pm_domain::SYSTEM_TENANT;
    let model = seed_model(&pool, tenant).await;
    let author = Uuid::new_v4();

    for role_key in [
        "goal_chat_member_pm",
        "goal_chat_member_architect",
        "goal_chat_member_qa",
    ] {
        sqlx::query(
            "INSERT INTO ai.team_llm_model_policy (tenant_id, role_key, model_id, updated_by) \
             VALUES ($1, $2, $3, $4)",
        )
        .bind(tenant)
        .bind(role_key)
        .bind(model)
        .bind(author)
        .execute(&pool)
        .await
        .unwrap();
    }

    // 词表外键与已退役旧 Role 均被拒绝（CHECK 已收缩）。
    for role_key in [
        "goal_chat_member_nonexistent",
        "ai_pm_lead",
        "requirement_analysis",
        "task_analysis",
        "risk_analysis",
        "architecture_analysis",
    ] {
        let rejected = sqlx::query(
            "INSERT INTO ai.team_llm_model_policy (tenant_id, role_key, model_id, updated_by) \
             VALUES ($1, $2, $3, $4)",
        )
        .bind(tenant)
        .bind(role_key)
        .bind(model)
        .bind(author)
        .execute(&pool)
        .await;
        assert!(
            rejected.is_err(),
            "词表外或已退役 role_key 必须被 CHECK 拒绝: {role_key}"
        );
    }
}

#[sqlx::test(migrations = "../../migrations")]
async fn team_member_catalog_seeded_with_three_members(pool: PgPool) {
    let rows: Vec<(String, String, bool, String)> = sqlx::query_as(
        "SELECT member_key, display_name_en, enabled, participation \
           FROM goal_chat.team_member ORDER BY member_key",
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    let keys: Vec<&str> = rows.iter().map(|(k, ..)| k.as_str()).collect();
    assert_eq!(
        keys,
        vec![
            "goal_chat_member_architect",
            "goal_chat_member_pm",
            "goal_chat_member_qa"
        ]
    );
    assert!(rows
        .iter()
        .all(|(_, _, enabled, participation)| *enabled && participation == "optional"));
    // 契约为合法 JSON 对象且 identity.member_key 与行一致（附录 B 逐字种子的抽样校验）。
    for (key, contract) in sqlx::query_as::<_, (String, serde_json::Value)>(
        "SELECT member_key, role_contract FROM goal_chat.team_member",
    )
    .fetch_all(&pool)
    .await
    .unwrap()
    {
        assert_eq!(
            contract["identity"]["member_key"].as_str().unwrap(),
            key,
            "role_contract.identity.member_key 必须与行 member_key 一致"
        );
    }
}
