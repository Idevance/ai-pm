//! DEV-TASK-176 / HCI-01 V0.4 Greenfield migration contract checks.
//!
//! Applies the complete migration chain to an empty test database and verifies
//! that the old MainConversation/Fork schema has been replaced by the
//! GoalDiscussion/SubjectDiscussion/Timeline schema.

use sqlx::PgPool;

#[sqlx::test]
async fn migration_0087_installs_v04_discussion_schema(pool: PgPool) {
    let migrator = sqlx::migrate!("../../migrations");

    for migration in migrator.iter().filter(|m| m.version < 87) {
        sqlx::raw_sql(&migration.sql)
            .execute(&pool)
            .await
            .unwrap_or_else(|error| {
                panic!(
                    "migration {} ({}) must apply before 0087: {error}",
                    migration.version, migration.description
                )
            });
    }

    let migration = migrator
        .iter()
        .find(|m| m.version == 87)
        .expect("migration 0087 must exist");

    sqlx::raw_sql(&migration.sql)
        .execute(&pool)
        .await
        .expect("0087 must apply to the empty GoalChat schema");

    let tables: Vec<String> = sqlx::query_scalar(
        "SELECT table_name FROM information_schema.tables \
         WHERE table_schema = 'goal_chat' AND table_type = 'BASE TABLE'",
    )
    .fetch_all(&pool)
    .await
    .unwrap();

    for expected in [
        "goal_discussion",
        "subject_discussion",
        "discussion_timeline_entry",
        "context_reference",
    ] {
        assert!(
            tables.iter().any(|name| name == expected),
            "V0.4 table {expected} must exist"
        );
    }

    assert!(
        !tables.iter().any(|name| name == "main_conversation"),
        "MainConversation must be retired"
    );

    // 0083 installs three static team-member catalog rows. They are not
    // historical GoalChat business data and must not block the Greenfield reset.
    let team_member_count: i64 = sqlx::query_scalar("SELECT count(*) FROM goal_chat.team_member")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(
        team_member_count, 3,
        "the static team-member catalog must survive 0087"
    );

    let old_columns: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM information_schema.columns \
         WHERE table_schema = 'goal_chat' AND \
           ((table_name = 'goal_chat' AND column_name = 'current_subject_id') OR \
            (table_name = 'subject' AND column_name IN ('parent_subject_id', 'fork_message_id')) OR \
            (table_name = 'message' AND column_name IN ('conversation_id', 'subject_id')) OR \
            (table_name = 'execution' AND column_name IN ('conversation_id', 'source_subject_id')))",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(old_columns, 0, "legacy discussion columns must be absent");

    let timeline_sequence_unique: bool = sqlx::query_scalar(
        "SELECT EXISTS ( \
           SELECT 1 FROM pg_constraint \
           WHERE conrelid = 'goal_chat.discussion_timeline_entry'::regclass \
             AND conname = 'uq_timeline_entry_discussion_sequence' \
             AND contype = 'u')",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert!(
        timeline_sequence_unique,
        "one unique constraint must protect sequence across timeline entry kinds"
    );

    let execution_source_binding: bool = sqlx::query_scalar(
        "SELECT EXISTS ( \
           SELECT 1 FROM pg_constraint \
           WHERE conrelid = 'goal_chat.execution'::regclass \
             AND conname = 'fk_execution_source_message' \
             AND contype = 'f')",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert!(
        execution_source_binding,
        "Execution must remain bound to its source Message and Discussion"
    );
    let execution_context_snapshot: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM information_schema.columns \
          WHERE table_schema = 'goal_chat' AND table_name = 'execution' \
            AND column_name = 'context_sequence' AND is_nullable = 'NO')",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert!(
        execution_context_snapshot,
        "Execution must persist its submission-time Discussion context boundary"
    );

    let timeline_append_function: bool = sqlx::query_scalar(
        "SELECT to_regprocedure( \
           'goal_chat.append_discussion_timeline_entry(uuid,uuid,uuid,text,uuid,text,uuid,uuid)' \
         ) IS NOT NULL",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert!(
        timeline_append_function,
        "all timeline writes must use the shared append function"
    );

    let immutable_history_triggers: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM pg_trigger \
          WHERE NOT tgisinternal \
            AND tgname IN ( \
              'trg_discussion_timeline_entry_immutable', \
              'trg_context_reference_immutable', \
              'trg_discussion_message_immutable')",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(
        immutable_history_triggers, 3,
        "discussion history must be append-only"
    );
}
