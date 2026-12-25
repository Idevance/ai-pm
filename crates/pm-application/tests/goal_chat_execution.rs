//! Goal-chat Execution 机制测试（S2）：claim / fencing / heartbeat / finalize /
//! fail 分类 / 生命周期终态化（实现准备设计 V0.2 §5；S0 V0.3 §5）。
//!
//! 每个 `#[sqlx::test]` 用例使用独立数据库；先经聚合服务创建 Goal-chat 并提交
//! 一条用户消息（queued Execution），再驱动本模块的机制函数。

use pm_application::bootstrap::{bootstrap_project, BootstrapRequest};
use pm_application::goal_chat::execution::{
    self, FailureDisposition, FencingError, FinalReply, LEASE_SECS,
};
use pm_application::goal_chat::{
    append_user_message, create_goal_chat, ActingPrincipal, AppendMessageRequest,
    CreateGoalChatRequest, GoalChatError, OwnerScope,
};
use sqlx::PgPool;
use uuid::Uuid;

/// 建项目 + 交互人类 principal（owning-Team 成员）+ Project-scoped Goal-chat。
async fn fixture(pool: &PgPool, code: &str) -> (Uuid, Uuid, ActingPrincipal<'static>) {
    let boot = bootstrap_project(
        pool,
        BootstrapRequest {
            project_code: code.to_string(),
            project_name: code.to_string(),
            tenant_id: pm_domain::SYSTEM_TENANT,
            team_id: pm_domain::FIXTURE_TEAM,
        },
    )
    .await
    .unwrap();
    let principal = Uuid::new_v4();
    sqlx::query("INSERT INTO core.principal (id, kind, display_name, is_active) VALUES ($1, 'human', 'worker-test', true)")
        .bind(principal)
        .execute(pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO core.team_member (team_id, principal_id, tenant_id, role) VALUES ($1, $2, $3, 'member')")
        .bind(pm_domain::FIXTURE_TEAM)
        .bind(principal)
        .bind(pm_domain::SYSTEM_TENANT)
        .execute(pool)
        .await
        .unwrap();
    let acting = ActingPrincipal {
        tenant_id: pm_domain::SYSTEM_TENANT,
        principal_id: principal,
        auth_mode: "interactive",
    };
    let gc = create_goal_chat(
        pool,
        &acting,
        CreateGoalChatRequest {
            owner_scope: OwnerScope::Project(boot.project_id),
        },
    )
    .await
    .unwrap();
    (gc.id, gc.current_subject_id, acting)
}

/// 提交一条用户消息，返回 (message_id, execution_id)。
async fn submit_message(
    pool: &PgPool,
    acting: &ActingPrincipal<'_>,
    gc_id: Uuid,
    subject_id: Uuid,
) -> (Uuid, Uuid) {
    let outcome = append_user_message(
        pool,
        acting,
        gc_id,
        AppendMessageRequest {
            subject_id,
            client_submission_id: Uuid::new_v4(),
            content: "触发执行".to_string(),
            metadata: serde_json::json!({}),
            attachments: serde_json::json!([]),
        },
    )
    .await
    .unwrap();
    (outcome.message.id, outcome.execution.id)
}

#[sqlx::test(migrations = "../../migrations")]
async fn claim_finalize_happy_path(pool: PgPool) {
    let (gc, subject, acting) = fixture(&pool, "GC-EXEC-1").await;
    let (_msg, exec) = submit_message(&pool, &acting, gc, subject).await;

    // ① claim：queued → running，generation=1、attempt=1、签发明文 token。
    let claimed = execution::claim_next(&pool, "worker-a", 10).await.unwrap();
    assert_eq!(claimed.len(), 1, "应恰好领取本执行: {claimed:?}");
    let c = &claimed[0];
    assert_eq!(c.execution_id, exec);
    assert_eq!(c.goal_chat_id, gc);
    assert_eq!(c.claim_generation, 1);
    assert_eq!(c.attempt_count, 1);
    assert_eq!(c.lease_token.len(), 64);
    assert_eq!(c.source_subject_id, subject);

    // ② 有效租约内不可重复领取。
    let again = execution::claim_next(&pool, "worker-b", 10).await.unwrap();
    assert!(again.is_empty(), "有效租约内不得重复领取: {again:?}");

    // ③ finalize：team_reply 与 completed 同事务；sequence 递增、归属源 Subject。
    let reply = execution::finalize_completed(
        &pool,
        c.tenant_id,
        gc,
        exec,
        c.claim_generation,
        &c.lease_token,
        FinalReply {
            content: "团队回复".to_string(),
            metadata: serde_json::json!({}),
            retain_outputs: Vec::new(),
            cognition_digest: None,
        },
    )
    .await
    .unwrap();
    assert_eq!(reply.sequence, 2);
    assert_eq!(reply.subject_id, subject);
    assert_eq!(reply.message_kind, "team_reply");

    // ④ at-most-one：第二条 team_reply 不得出现；重复 finalize 零行。
    let err = execution::finalize_completed(
        &pool,
        c.tenant_id,
        gc,
        exec,
        c.claim_generation,
        &c.lease_token,
        FinalReply {
            content: "迟到回复".to_string(),
            metadata: serde_json::json!({}),
            retain_outputs: Vec::new(),
            cognition_digest: None,
        },
    )
    .await
    .unwrap_err();
    assert_eq!(err, FencingError::StaleClaim);
    let replies: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM goal_chat.message WHERE message_kind = 'team_reply'",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(replies, 1, "至多一条最终团队回复");

    // ⑤ 状态与字段矩阵：completed 清租约、finished_at 非空。
    let (status, finished, hash): (
        String,
        Option<chrono::DateTime<chrono::Utc>>,
        Option<Vec<u8>>,
    ) = sqlx::query_as(
        "SELECT status, finished_at, lease_token_hash FROM goal_chat.execution WHERE id = $1",
    )
    .bind(exec)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(status, "completed");
    assert!(finished.is_some());
    assert!(hash.is_none());

    // ⑥ Execution 终态后 Subject 解除串行：可提交下一条消息。
    let second = append_user_message(
        &pool,
        &acting,
        gc,
        AppendMessageRequest {
            subject_id: subject,
            client_submission_id: Uuid::new_v4(),
            content: "下一条".to_string(),
            metadata: serde_json::json!({}),
            attachments: serde_json::json!([]),
        },
    )
    .await
    .unwrap();
    assert_eq!(second.message.sequence, 3);
}

#[sqlx::test(migrations = "../../migrations")]
async fn reclaim_after_lease_expiry_and_old_worker_fence(pool: PgPool) {
    let (gc, subject, acting) = fixture(&pool, "GC-EXEC-2").await;
    let (_msg, exec) = submit_message(&pool, &acting, gc, subject).await;

    let first = execution::claim_next(&pool, "worker-a", 10)
        .await
        .unwrap()
        .pop()
        .unwrap();

    // ① 模拟 lease 过期（数据库时钟回拨）。
    sqlx::query(
        "UPDATE goal_chat.execution SET lease_expires_at = now() - interval '5 seconds' WHERE id = $1",
    )
    .bind(exec)
    .execute(&pool)
    .await
    .unwrap();

    // ② 旧 Worker heartbeat 立即失败（过期租约不得续命）。
    let err = execution::heartbeat(
        &pool,
        first.tenant_id,
        gc,
        exec,
        first.claim_generation,
        &first.lease_token,
    )
    .await
    .unwrap_err();
    assert_eq!(err, FencingError::StaleClaim);

    // ③ 新 Worker 重领：generation=2、attempt=2。
    let second = execution::claim_next(&pool, "worker-b", 10).await.unwrap();
    assert_eq!(second.len(), 1);
    let c2 = &second[0];
    assert_eq!(c2.execution_id, exec);
    assert_eq!(c2.claim_generation, 2);
    assert_eq!(c2.attempt_count, 2);
    assert_ne!(c2.lease_token, first.lease_token);

    // ④ 旧 Worker finalize 零行（generation/token 双重 fencing）。
    let err = execution::finalize_completed(
        &pool,
        first.tenant_id,
        gc,
        exec,
        first.claim_generation,
        &first.lease_token,
        FinalReply {
            content: "旧 Worker 的回复".to_string(),
            metadata: serde_json::json!({}),
            retain_outputs: Vec::new(),
            cognition_digest: None,
        },
    )
    .await
    .unwrap_err();
    assert_eq!(err, FencingError::StaleClaim);
    let replies: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM goal_chat.message WHERE message_kind = 'team_reply'",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(replies, 0, "旧 Worker 的迟到回复不得落库");

    // ⑤ 新 Worker finalize 成功。
    execution::finalize_completed(
        &pool,
        c2.tenant_id,
        gc,
        exec,
        c2.claim_generation,
        &c2.lease_token,
        FinalReply {
            content: "新 Worker 的回复".to_string(),
            metadata: serde_json::json!({}),
            retain_outputs: Vec::new(),
            cognition_digest: None,
        },
    )
    .await
    .unwrap();
    let content: String = sqlx::query_scalar(
        "SELECT content FROM goal_chat.message WHERE message_kind = 'team_reply'",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(content, "新 Worker 的回复");
}

#[sqlx::test(migrations = "../../migrations")]
async fn heartbeat_extends_only_valid_leases(pool: PgPool) {
    let (gc, subject, acting) = fixture(&pool, "GC-EXEC-3").await;
    let (_msg, exec) = submit_message(&pool, &acting, gc, subject).await;
    let c = execution::claim_next(&pool, "worker-a", 10)
        .await
        .unwrap()
        .pop()
        .unwrap();

    // ① 有效租约内 heartbeat 延长（新到期时间不早于领取到期时间）。
    let extended = execution::heartbeat(
        &pool,
        c.tenant_id,
        gc,
        exec,
        c.claim_generation,
        &c.lease_token,
    )
    .await
    .unwrap();
    assert!(extended >= c.lease_expires_at);
    assert!(extended <= chrono::Utc::now() + chrono::Duration::seconds(LEASE_SECS + 5));

    // ② 错误 token / 错误 generation → StaleClaim。
    let err = execution::heartbeat(&pool, c.tenant_id, gc, exec, c.claim_generation, "deadbeef")
        .await
        .unwrap_err();
    assert_eq!(err, FencingError::StaleClaim);
    let err = execution::heartbeat(
        &pool,
        c.tenant_id,
        gc,
        exec,
        c.claim_generation + 5,
        &c.lease_token,
    )
    .await
    .unwrap_err();
    assert_eq!(err, FencingError::StaleClaim);

    // ③ 过期后 heartbeat 失败。
    sqlx::query(
        "UPDATE goal_chat.execution SET lease_expires_at = now() - interval '1 second' WHERE id = $1",
    )
    .bind(exec)
    .execute(&pool)
    .await
    .unwrap();
    let err = execution::heartbeat(
        &pool,
        c.tenant_id,
        gc,
        exec,
        c.claim_generation,
        &c.lease_token,
    )
    .await
    .unwrap_err();
    assert_eq!(err, FencingError::StaleClaim);
}

#[sqlx::test(migrations = "../../migrations")]
async fn failure_classification_retryable_and_terminal(pool: PgPool) {
    let (gc, subject, acting) = fixture(&pool, "GC-EXEC-4").await;
    let (_msg, exec) = submit_message(&pool, &acting, gc, subject).await;
    let c = execution::claim_next(&pool, "worker-a", 10)
        .await
        .unwrap()
        .pop()
        .unwrap();

    // ① 可重试失败 → 回 queued + 退避；错误码留痕；立即不可领取。
    let d = execution::fail_execution(
        &pool,
        c.tenant_id,
        gc,
        exec,
        c.claim_generation,
        &c.lease_token,
        "provider_transient",
        Some("timeout after 30s"),
        true,
        300,
    )
    .await
    .unwrap();
    assert_eq!(d, FailureDisposition::Requeued);
    let (status, avail, code): (String, chrono::DateTime<chrono::Utc>, Option<String>) =
        sqlx::query_as(
            "SELECT status, available_at, failure_code FROM goal_chat.execution WHERE id = $1",
        )
        .bind(exec)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(status, "queued");
    assert!(avail > chrono::Utc::now(), "退避期内不得立即可领取");
    assert_eq!(code.as_deref(), Some("provider_transient"));
    assert!(execution::claim_next(&pool, "worker-b", 10)
        .await
        .unwrap()
        .is_empty());

    // ② 退避到期后可重领（generation 递增），随后终态失败。
    sqlx::query(
        "UPDATE goal_chat.execution SET available_at = now() - interval '1 second' WHERE id = $1",
    )
    .bind(exec)
    .execute(&pool)
    .await
    .unwrap();
    let c2 = execution::claim_next(&pool, "worker-b", 10)
        .await
        .unwrap()
        .pop()
        .unwrap();
    assert_eq!(c2.claim_generation, 2);
    let d = execution::fail_execution(
        &pool,
        c2.tenant_id,
        gc,
        exec,
        c2.claim_generation,
        &c2.lease_token,
        "provider_definitive_rejection",
        Some("model not authorized"),
        false,
        1,
    )
    .await
    .unwrap();
    assert_eq!(d, FailureDisposition::Failed);
    let (status, code, finished): (String, String, Option<chrono::DateTime<chrono::Utc>>) =
        sqlx::query_as(
            "SELECT status, failure_code, finished_at FROM goal_chat.execution WHERE id = $1",
        )
        .bind(exec)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(status, "failed");
    assert_eq!(code, "provider_definitive_rejection");
    assert!(finished.is_some());
    // failed 不再可领取；finalize 零行。
    assert!(execution::claim_next(&pool, "worker-c", 10)
        .await
        .unwrap()
        .is_empty());
    let err = execution::finalize_completed(
        &pool,
        c2.tenant_id,
        gc,
        exec,
        c2.claim_generation,
        &c2.lease_token,
        FinalReply {
            content: "x".to_string(),
            metadata: serde_json::json!({}),
            retain_outputs: Vec::new(),
            cognition_digest: None,
        },
    )
    .await
    .unwrap_err();
    assert_eq!(err, FencingError::StaleClaim);

    // ③ Subject 解除串行：终态失败后可提交新消息（HCI-22 失败可恢复由 UI/重试面承接）。
    let next = append_user_message(
        &pool,
        &acting,
        gc,
        AppendMessageRequest {
            subject_id: subject,
            client_submission_id: Uuid::new_v4(),
            content: "失败后的下一条".to_string(),
            metadata: serde_json::json!({}),
            attachments: serde_json::json!([]),
        },
    )
    .await
    .unwrap();
    assert!(!next.replay);
}

#[sqlx::test(migrations = "../../migrations")]
async fn lifecycle_terminalize_supersedes_worker(pool: PgPool) {
    let (gc, subject, acting) = fixture(&pool, "GC-EXEC-5").await;
    let (_msg, exec) = submit_message(&pool, &acting, gc, subject).await;
    let c = execution::claim_next(&pool, "worker-a", 10)
        .await
        .unwrap()
        .pop()
        .unwrap();

    // ① 用户终态事务：锁 GoalChat → 终态化 queued/running → 置 cancelled（S5 复用路径）。
    let mut tx = pool.begin().await.unwrap();
    sqlx::query("SELECT id FROM goal_chat.goal_chat WHERE tenant_id = $1 AND id = $2 FOR UPDATE")
        .bind(pm_domain::SYSTEM_TENANT)
        .bind(gc)
        .execute(&mut *tx)
        .await
        .unwrap();
    let killed = execution::terminalize_for_goal_chat(&mut tx, pm_domain::SYSTEM_TENANT, gc)
        .await
        .unwrap();
    assert_eq!(killed, vec![exec]);
    sqlx::query(
        "UPDATE goal_chat.goal_chat SET status = 'cancelled', finished_at = now() \
         WHERE tenant_id = $1 AND id = $2",
    )
    .bind(pm_domain::SYSTEM_TENANT)
    .bind(gc)
    .execute(&mut *tx)
    .await
    .unwrap();
    tx.commit().await.unwrap();

    // ② 迟到 Worker：finalize → Superseded（回复不得写入）；heartbeat/manifest 全部失败。
    let err = execution::finalize_completed(
        &pool,
        c.tenant_id,
        gc,
        exec,
        c.claim_generation,
        &c.lease_token,
        FinalReply {
            content: "迟到".to_string(),
            metadata: serde_json::json!({}),
            retain_outputs: Vec::new(),
            cognition_digest: None,
        },
    )
    .await
    .unwrap_err();
    assert_eq!(err, FencingError::Superseded);
    let err = execution::heartbeat(
        &pool,
        c.tenant_id,
        gc,
        exec,
        c.claim_generation,
        &c.lease_token,
    )
    .await
    .unwrap_err();
    assert_eq!(err, FencingError::StaleClaim);
    let err = execution::append_context_manifest(
        &pool,
        c.tenant_id,
        gc,
        exec,
        c.claim_generation,
        &c.lease_token,
        "p",
        "m",
        serde_json::json!({}),
        [0u8; 32],
    )
    .await
    .unwrap_err();
    assert_eq!(err, FencingError::StaleClaim);
    let replies: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM goal_chat.message WHERE message_kind = 'team_reply'",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(replies, 0);

    // ③ cancelled 不可再被领取。
    assert!(execution::claim_next(&pool, "worker-b", 10)
        .await
        .unwrap()
        .is_empty());
    let (status): (String,) =
        sqlx::query_as("SELECT status FROM goal_chat.execution WHERE id = $1")
            .bind(exec)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(status.0, "cancelled");
}

#[sqlx::test(migrations = "../../migrations")]
async fn context_manifest_fenced_append(pool: PgPool) {
    let (gc, subject, acting) = fixture(&pool, "GC-EXEC-6").await;
    let (_msg, exec) = submit_message(&pool, &acting, gc, subject).await;
    let c = execution::claim_next(&pool, "worker-a", 10)
        .await
        .unwrap()
        .pop()
        .unwrap();

    // ① 追加两条 manifest（重试场景：call_no 递增，不覆盖）。
    let (id1, call1, _) = execution::append_context_manifest(
        &pool,
        c.tenant_id,
        gc,
        exec,
        c.claim_generation,
        &c.lease_token,
        "provider-a",
        "model-a",
        serde_json::json!({"turn": 1}),
        [1u8; 32],
    )
    .await
    .unwrap();
    assert_eq!(call1, 1);
    let (id2, call2, _) = execution::append_context_manifest(
        &pool,
        c.tenant_id,
        gc,
        exec,
        c.claim_generation,
        &c.lease_token,
        "provider-a",
        "model-a",
        serde_json::json!({"turn": 2}),
        [2u8; 32],
    )
    .await
    .unwrap();
    assert_eq!(call2, 2);
    assert_ne!(id1, id2);

    // ② fencing：错误 token → 零行；终态后 → 零行。
    let err = execution::append_context_manifest(
        &pool,
        c.tenant_id,
        gc,
        exec,
        c.claim_generation,
        "bad-token",
        "p",
        "m",
        serde_json::json!({}),
        [3u8; 32],
    )
    .await
    .unwrap_err();
    assert_eq!(err, FencingError::StaleClaim);

    execution::finalize_completed(
        &pool,
        c.tenant_id,
        gc,
        exec,
        c.claim_generation,
        &c.lease_token,
        FinalReply {
            content: "done".to_string(),
            metadata: serde_json::json!({}),
            retain_outputs: Vec::new(),
            cognition_digest: None,
        },
    )
    .await
    .unwrap();
    let err = execution::append_context_manifest(
        &pool,
        c.tenant_id,
        gc,
        exec,
        c.claim_generation,
        &c.lease_token,
        "p",
        "m",
        serde_json::json!({}),
        [4u8; 32],
    )
    .await
    .unwrap_err();
    assert_eq!(err, FencingError::StaleClaim);
    let total: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM goal_chat.context_manifest WHERE execution_id = $1",
    )
    .bind(exec)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(total, 2, "manifest 追加式、终态后不得新增");
}

#[sqlx::test(migrations = "../../migrations")]
async fn claim_skips_inactive_goal_chat(pool: PgPool) {
    let (gc, subject, acting) = fixture(&pool, "GC-EXEC-7").await;
    let (_msg, exec) = submit_message(&pool, &acting, gc, subject).await;
    // 聚合终态（queued 执行仍在）：claim 必须跳过，不授租约。
    sqlx::query(
        "UPDATE goal_chat.goal_chat SET status = 'completed', finished_at = now() \
         WHERE tenant_id = $1 AND id = $2",
    )
    .bind(pm_domain::SYSTEM_TENANT)
    .bind(gc)
    .execute(&pool)
    .await
    .unwrap();
    assert!(execution::claim_next(&pool, "worker-a", 10)
        .await
        .unwrap()
        .is_empty());
    let (status): (String,) =
        sqlx::query_as("SELECT status FROM goal_chat.execution WHERE id = $1")
            .bind(exec)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(status.0, "queued", "预扫描不改变候选状态");
}

#[allow(unused)]
fn assert_error_shape(e: GoalChatError) {
    let _ = e.to_string();
}
