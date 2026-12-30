//! Goal-chat Execution 机制测试（S2）：claim / fencing / heartbeat / finalize /
//! fail 分类 / 生命周期终态化（实现准备设计 V0.2 §5；S0 V0.3 §5）。
//!
//! 每个 `#[sqlx::test]` 用例使用独立数据库；先经聚合服务创建 Goal-chat 并提交
//! 一条用户消息（queued Execution），再驱动本模块的机制函数。

use pm_application::bootstrap::{bootstrap_project, BootstrapRequest};
use pm_application::goal_chat::discussion::{
    self, CreateContextReferenceRequest, CreateSubjectRequest,
};
use pm_application::goal_chat::execution::{
    self, FailureDisposition, FencingError, FinalReply, LEASE_SECS,
};
use pm_application::goal_chat::workspace;
use pm_application::goal_chat::{
    ActingPrincipal, CreateGoalChatRequest, GoalChatError, OwnerScope,
};
mod common;
use common::goal_chat_v04::{
    append_user_message, create_derived_subject, create_goal_chat, list_subject_messages,
    AppendMessageRequest, CreateDerivedSubjectRequest,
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
            collaboration_mode: None,
        },
    )
    .await
    .unwrap();
    (gc.id, gc.subject_id, acting)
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
        None,
        None,
        None,
        None,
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
    let status: (String,) = sqlx::query_as("SELECT status FROM goal_chat.execution WHERE id = $1")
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
        None,
        None,
        None,
        None,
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
        None,
        None,
        None,
        None,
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
        None,
        None,
        None,
        None,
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
        None,
        None,
        None,
        None,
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
    let status: (String,) = sqlx::query_as("SELECT status FROM goal_chat.execution WHERE id = $1")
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

// ───────────── 2026-12-22 方案探索语义：切换不改执行上下文 + Child 隔离（任务 §10-D/E）
// 语义来源：dev-ai-om 设计基线 V0.1 §2.3 2026-12-22 补记 + 可见性契约 §6/§7。

/// 读取 Subject 行的 cognition_digest。
async fn subject_digest(
    pool: &PgPool,
    tenant_id: Uuid,
    gc_id: Uuid,
    subject_id: Uuid,
) -> Option<serde_json::Value> {
    sqlx::query_scalar(
        "SELECT cognition_digest FROM goal_chat.subject \
          WHERE tenant_id = $1 AND goal_chat_id = $2 AND id = $3",
    )
    .bind(tenant_id)
    .bind(gc_id)
    .bind(subject_id)
    .fetch_one(pool)
    .await
    .unwrap()
}

/// 按信封 v2 契约断言 digest 已写入目标 Subject 行：
/// DEV-TASK-119 起 finalize 存储为服务端包装信封（authority/source 注入、
/// version 由 UPDATE 原子注入、updated_at 为服务端写入时间），LLM 输入
/// 不再原样落库；此处对确定性字段逐一比较，归属 Subject 的隔离语义不变。
async fn assert_envelope_digest(
    pool: &PgPool,
    tenant_id: Uuid,
    gc_id: Uuid,
    subject_id: Uuid,
    input: &serde_json::Value,
) -> serde_json::Value {
    let stored = subject_digest(pool, tenant_id, gc_id, subject_id)
        .await
        .expect("digest 应写入目标 Subject 行");
    let expected =
        pm_application::goal_chat::cognition::build_envelope(input, "chat_finalize", None);
    for (k, v) in expected.as_object().expect("envelope 应为对象") {
        if k == "updated_at" {
            continue; // 服务端注入的写入时间不参与比较
        }
        assert_eq!(
            stored.get(k),
            Some(v),
            "Subject {subject_id} 的 digest 字段 {k} 不符合信封 v2 契约"
        );
    }
    assert!(
        stored.get("version").is_some(),
        "信封 v2 version 应由 UPDATE 原子注入"
    );
    stored
}

/// D：不同 Child 的 cognition_digest / Outputs / 消息互不覆盖、派生不复制成果、
/// Child 变化不回写 Parent；E：已启动 Execution 绑定 SourceSubjectId，
/// 用户切换 CurrentSubjectId 不改变其上下文与回复归属。
#[sqlx::test(migrations = "../../migrations")]
async fn switch_during_running_execution_and_sibling_isolation(pool: PgPool) {
    let (gc, root, acting) = fixture(&pool, "GC-EXEC-ISO").await;

    // ① Root 自身消息 M1（claim+finalize 走真实机制路径）。
    let (m1, _e1) = submit_message(&pool, &acting, gc, root).await;
    let claimed_root = execution::claim_next(&pool, "worker-a", 10).await.unwrap();
    assert_eq!(claimed_root.len(), 1);
    let r1 = &claimed_root[0];
    assert_eq!(r1.source_subject_id, root);
    execution::finalize_completed(
        &pool,
        r1.tenant_id,
        gc,
        r1.execution_id,
        r1.claim_generation,
        &r1.lease_token,
        FinalReply {
            content: "Root 回复".to_string(),
            metadata: serde_json::json!({}),
            retain_outputs: Vec::new(),
            cognition_digest: None,
        },
    )
    .await
    .unwrap();

    // ② 同一 Parent 派生两个 Child（A、B 均 @M1）。
    let child_a = create_derived_subject(
        &pool,
        &acting,
        gc,
        CreateDerivedSubjectRequest {
            derived_from_subject_id: root,
            title: Some("方向A".to_string()),
            description: None,
        },
    )
    .await
    .unwrap();
    let child_a = child_a.id;
    let child_b = create_derived_subject(
        &pool,
        &acting,
        gc,
        CreateDerivedSubjectRequest {
            derived_from_subject_id: root,
            title: Some("方向B".to_string()),
            description: None,
        },
    )
    .await
    .unwrap();
    let child_b = child_b.id;

    // ③ Child A 上启动 Execution（queued → running）。
    let (ma1, e_a) = submit_message(&pool, &acting, gc, child_a).await;
    let claimed_a = execution::claim_next(&pool, "worker-a", 10).await.unwrap();
    assert_eq!(claimed_a.len(), 1);
    let ca = &claimed_a[0];
    assert_eq!(ca.execution_id, e_a);
    // E-1：已启动 Execution 绑定原始 SourceSubjectId。
    assert_eq!(ca.source_subject_id, child_a);

    // E-2：V0.4 不存在 CurrentSubject 指针；Execution 固定绑定创建时的 SubjectDiscussion。
    let child_a_discussion: Uuid = sqlx::query_scalar(
        "SELECT subject_discussion_id FROM goal_chat.subject \
          WHERE tenant_id = $1 AND goal_chat_id = $2 AND id = $3",
    )
    .bind(acting.tenant_id)
    .bind(gc)
    .bind(child_a)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(ca.source_subject_id, child_a);
    assert_eq!(ca.source_discussion_id, child_a_discussion);

    // ④ finalize（此刻 current=root）：回复与 digest 仍归属源 Subject A；
    // 自然语言保留动作在该事务内创建+保留 A 的 Output。
    let digest_a = serde_json::json!({"direction": "A", "summary": "A 的工作认知"});
    let reply_a = execution::finalize_completed(
        &pool,
        ca.tenant_id,
        gc,
        ca.execution_id,
        ca.claim_generation,
        &ca.lease_token,
        FinalReply {
            content: "A 的回复".to_string(),
            metadata: serde_json::json!({}),
            retain_outputs: vec![pm_application::goal_chat::workspace::CreateOutputRequest {
                source_subject_id: child_a,
                source_message_ids: vec![ma1],
                title: "A 的结论".to_string(),
                content: "A 方向形成的结论内容".to_string(),
                maturity: None,
            }],
            cognition_digest: Some(digest_a.clone()),
        },
    )
    .await
    .unwrap();
    assert_eq!(
        reply_a.subject_id, child_a,
        "回复必须归属源 Subject 而非切换后的 Current"
    );

    // E-3：切换后读取路径——回复只在 A 的可见历史，不在 Root 的。
    let root_msgs = list_subject_messages(&pool, &acting, gc, root, None, None)
        .await
        .unwrap();
    assert!(root_msgs.items.iter().all(|msg| msg.content != "A 的回复"));
    let a_msgs = list_subject_messages(&pool, &acting, gc, child_a, None, None)
        .await
        .unwrap();
    assert!(a_msgs.items.iter().any(|msg| msg.content == "A 的回复"));

    // D-1：digest 只写源 Subject 行；Parent 与兄弟仍为 NULL。
    assert_envelope_digest(&pool, acting.tenant_id, gc, child_a, &digest_a).await;
    assert_eq!(
        subject_digest(&pool, acting.tenant_id, gc, root).await,
        None,
        "Child 变化不得回写 Parent"
    );
    assert_eq!(
        subject_digest(&pool, acting.tenant_id, gc, child_b).await,
        None
    );

    // D-2：Output 只归属 A；派生未复制 Root/任何成果；兄弟 Workspace 为空。
    let ws_a = workspace::get_workspace(&pool, &acting, gc, child_a)
        .await
        .unwrap();
    assert_eq!(ws_a.outputs.len(), 1);
    assert_eq!(ws_a.outputs[0].row.title, "A 的结论");
    let ws_root = workspace::get_workspace(&pool, &acting, gc, root)
        .await
        .unwrap();
    assert!(ws_root.outputs.is_empty(), "Parent 不得收到 Child 的成果");
    let ws_b = workspace::get_workspace(&pool, &acting, gc, child_b)
        .await
        .unwrap();
    assert!(ws_b.outputs.is_empty(), "兄弟不得自动获得彼此成果");
    let output_total: i64 = sqlx::query_scalar("SELECT count(*) FROM goal_chat.output")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(output_total, 1, "派生后全库仍只有 A 自己的成果，无复制");

    // D-3：兄弟 B 自己的 digest 写入不覆盖 A、不回写 Root。
    let (_mb1, _e_b) = submit_message(&pool, &acting, gc, child_b).await;
    let claimed_b = execution::claim_next(&pool, "worker-a", 10).await.unwrap();
    assert_eq!(claimed_b.len(), 1);
    let cb = &claimed_b[0];
    assert_eq!(cb.source_subject_id, child_b);
    let digest_b = serde_json::json!({"direction": "B", "summary": "B 的工作认知"});
    execution::finalize_completed(
        &pool,
        cb.tenant_id,
        gc,
        cb.execution_id,
        cb.claim_generation,
        &cb.lease_token,
        FinalReply {
            content: "B 的回复".to_string(),
            metadata: serde_json::json!({}),
            retain_outputs: Vec::new(),
            cognition_digest: Some(digest_b.clone()),
        },
    )
    .await
    .unwrap();
    // B 的 digest 不得覆盖 A；B 自己的行写入自己的信封。
    assert_envelope_digest(&pool, acting.tenant_id, gc, child_a, &digest_a).await;
    assert_envelope_digest(&pool, acting.tenant_id, gc, child_b, &digest_b).await;
    assert_eq!(
        subject_digest(&pool, acting.tenant_id, gc, root).await,
        None
    );

    // D-4：消息面互不影响——A/B/Root 各自可见集互不泄漏。
    let b_msgs = list_subject_messages(&pool, &acting, gc, child_b, None, None)
        .await
        .unwrap();
    assert!(b_msgs.items.iter().any(|msg| msg.content == "B 的回复"));
    assert!(b_msgs.items.iter().all(|msg| msg.content != "A 的回复"));
    let a_msgs = list_subject_messages(&pool, &acting, gc, child_a, None, None)
        .await
        .unwrap();
    assert!(a_msgs.items.iter().all(|msg| msg.content != "B 的回复"));
    let root_msgs = list_subject_messages(&pool, &acting, gc, root, None, None)
        .await
        .unwrap();
    assert!(root_msgs
        .items
        .iter()
        .all(|msg| msg.content != "A 的回复" && msg.content != "B 的回复"));
}

// ───────────────────────── T0 缺陷修复验收（DEV-TASK-168 设计 §2.3）─────────────────────────

/// 直插一条可见历史 user 消息（绕过服务层串行约束，只为构造窗口用例）。
/// 0089 起 chk_message_speaker_kind 要求 user 消息持久化 execution_id，
/// 因此同一事务内补插一条已完成状态的历史 Execution（非 active，不占用
/// uq_execution_one_active_per_discussion）。
async fn insert_history_message(
    pool: &sqlx::PgPool,
    tenant_id: Uuid,
    goal_chat_id: Uuid,
    discussion_id: Uuid,
    subject_id: Uuid,
    principal_id: Uuid,
    sequence: i64,
) {
    let message_id = Uuid::new_v4();
    let entry_id = Uuid::new_v4();
    let execution_id = Uuid::new_v4();
    // timeline -> message 的外键为 INITIALLY DEFERRED，两条写入必须在同一事务内提交。
    let mut tx = pool.begin().await.unwrap();
    let allocated: i64 = sqlx::query_scalar(
        "SELECT goal_chat.append_discussion_timeline_entry( \
            $1, $2, $3, 'subject', $4, 'message', $5, NULL)",
    )
    .bind(entry_id)
    .bind(tenant_id)
    .bind(goal_chat_id)
    .bind(discussion_id)
    .bind(message_id)
    .fetch_one(&mut *tx)
    .await
    .unwrap();
    assert_eq!(allocated, sequence);

    sqlx::query(
        "INSERT INTO goal_chat.message \
           (id, tenant_id, goal_chat_id, subject_discussion_id, \
            timeline_discussion_kind, timeline_discussion_id, timeline_entry_id, sequence, \
            speaker, message_kind, content, metadata, attachments, actor_principal_id, \
            client_submission_id, request_payload_fingerprint, execution_id) \
         VALUES ($1, $2, $3, $4, 'subject', $5, $6, $7, 'user', 'user', $8, \
                 '{}'::jsonb, '[]'::jsonb, $9, $10, $11, $12)",
    )
    .bind(message_id)
    .bind(tenant_id)
    .bind(goal_chat_id)
    .bind(discussion_id)
    .bind(discussion_id)
    .bind(entry_id)
    .bind(sequence)
    .bind(format!("历史消息 {sequence}"))
    .bind(principal_id)
    .bind(Uuid::new_v4())
    .bind(vec![0u8; 32])
    .bind(execution_id)
    .execute(&mut *tx)
    .await
    .unwrap();

    sqlx::query(
        "INSERT INTO goal_chat.execution \
           (id, tenant_id, goal_chat_id, source_message_id, source_message_kind, \
            source_discussion_kind, source_discussion_id, source_subject_discussion_id, \
            context_sequence, status, finished_at) \
         VALUES ($1, $2, $3, $4, 'user', 'subject', $5, $5, $6, 'completed', now())",
    )
    .bind(execution_id)
    .bind(tenant_id)
    .bind(goal_chat_id)
    .bind(message_id)
    .bind(discussion_id)
    .bind(sequence)
    .execute(&mut *tx)
    .await
    .unwrap();
    tx.commit().await.unwrap();
}

fn stub_meta() -> pm_application::goal_chat::orchestration::ModelMeta {
    pm_application::goal_chat::orchestration::ModelMeta {
        provider_name: "stub".to_string(),
        model_name: "stub-model".to_string(),
        timeout: std::time::Duration::from_secs(30),
    }
}

/// 捕获全部调用 turns 的 stub（T0-1：断言进入模型上下文的是最近 40 条）。
#[derive(Clone)]
struct TurnCapturingModel {
    captured: std::sync::Arc<std::sync::Mutex<Vec<Vec<String>>>>,
    reply: String,
}

#[async_trait::async_trait]
impl pm_application::goal_chat::orchestration::TeamReplyModel for TurnCapturingModel {
    async fn complete(
        &self,
        turns: Vec<pm_application::goal_chat::orchestration::ModelTurn>,
        _timeout: std::time::Duration,
    ) -> Result<
        pm_application::goal_chat::orchestration::ModelCompletion,
        pm_application::goal_chat::orchestration::ModelFailure,
    > {
        self.captured
            .lock()
            .unwrap()
            .push(turns.iter().map(|t| t.content.clone()).collect());
        Ok(pm_application::goal_chat::orchestration::ModelCompletion {
            content: self.reply.clone(),
            usage_prompt_tokens: None,
            usage_completion_tokens: None,
        })
    }
}

/// T0-1（P0-2）：历史窗口取「最近 40 条」——46 条可见时窗口 = seq 7..=46，
/// 最早的消息（1..=6）不得进入模型上下文。
#[sqlx::test(migrations = "../../migrations")]
async fn visible_history_window_takes_latest_40(pool: sqlx::PgPool) {
    let (gc, subject, acting) = fixture(&pool, "GC-T0-WIN").await;
    let tenant = pm_domain::SYSTEM_TENANT;
    let discussion_id: Uuid = sqlx::query_scalar(
        "SELECT subject_discussion_id FROM goal_chat.subject \
          WHERE tenant_id = $1 AND goal_chat_id = $2 AND id = $3",
    )
    .bind(tenant)
    .bind(gc)
    .bind(subject)
    .fetch_one(&pool)
    .await
    .unwrap();
    for seq in 1..=45i64 {
        insert_history_message(
            &pool,
            tenant,
            gc,
            discussion_id,
            subject,
            acting.principal_id,
            seq,
        )
        .await;
    }
    let captured = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let model = TurnCapturingModel {
        captured: captured.clone(),
        reply: "ok".to_string(),
    };
    let (_msg, exec) = submit_message(&pool, &acting, gc, subject).await;
    let claimed = execution::claim_next(&pool, "t0-window-test", 8)
        .await
        .unwrap()
        .into_iter()
        .find(|c| c.execution_id == exec)
        .expect("execution claimable");
    let outcome = pm_application::goal_chat::orchestration::run_execution(
        &pool,
        &claimed,
        &stub_meta(),
        &model,
    )
    .await
    .unwrap();
    assert_eq!(
        outcome,
        pm_application::goal_chat::orchestration::RunOutcome::Completed
    );

    let calls = captured.lock().unwrap();
    assert_eq!(calls.len(), 1);
    let user_turn = &calls[0][1]; // turns = [system, user]
    assert!(user_turn.contains("[seq 46]"), "触发消息必须在窗口内");
    assert!(user_turn.contains("[seq 7]"), "窗口起点 = 46-40+1 = 7");
    assert!(!user_turn.contains("[seq 6]"), "seq<=6 不得进入窗口");
    assert!(!user_turn.contains("[seq 1]"));
}

/// T0-2（P0-3）：attempt_count 达预算（5）后不再签发新租约，就地终态化。
#[sqlx::test(migrations = "../../migrations")]
async fn attempt_budget_exhausted_terminalizes_on_claim(pool: sqlx::PgPool) {
    let (gc, subject, acting) = fixture(&pool, "GC-T0-BUDGET").await;
    let (_msg, exec) = submit_message(&pool, &acting, gc, subject).await;

    // 第 1 次领取成功（attempt=1），重跑历史：置 attempt=4 回 queued。
    let first = execution::claim_next(&pool, "t0-budget-test", 8)
        .await
        .unwrap();
    assert_eq!(first.len(), 1);
    sqlx::query(
        "UPDATE goal_chat.execution \
            SET attempt_count = 4, status = 'queued', failure_code = 'provider_transient', \
                lease_token_hash = NULL, lease_owner = NULL, lease_expires_at = NULL, \
                available_at = now() \
          WHERE id = $1",
    )
    .bind(exec)
    .execute(&pool)
    .await
    .unwrap();

    // attempt=4 → 允许第 5 次领取。
    let second = execution::claim_next(&pool, "t0-budget-test", 8)
        .await
        .unwrap();
    assert_eq!(second.len(), 1);
    assert_eq!(second[0].attempt_count, 5);

    // 可重试失败回 queued；清退避等待后第 6 次领取被预算拦截 → 终态化。
    let claimed = &second[0];
    execution::fail_execution(
        &pool,
        claimed.tenant_id,
        claimed.goal_chat_id,
        claimed.execution_id,
        claimed.claim_generation,
        &claimed.lease_token,
        "provider_transient",
        Some("budget path"),
        true,
        1,
    )
    .await
    .unwrap();
    sqlx::query("UPDATE goal_chat.execution SET available_at = now() WHERE id = $1")
        .bind(exec)
        .execute(&pool)
        .await
        .unwrap();

    let third = execution::claim_next(&pool, "t0-budget-test", 8)
        .await
        .unwrap();
    assert!(third.is_empty(), "预算耗尽的执行不得再被领取");
    let (status, code): (String, String) =
        sqlx::query_as("SELECT status, failure_code FROM goal_chat.execution WHERE id = $1")
            .bind(exec)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(status, "failed");
    assert_eq!(code, "attempt_budget_exhausted");
}

/// T0-3（P0-4）：租约已过期的旧 Worker 调 fail_execution 必须零行
///（StaleClaim），不得改写状态。
#[sqlx::test(migrations = "../../migrations")]
async fn fail_execution_rejects_expired_lease(pool: sqlx::PgPool) {
    let (gc, subject, acting) = fixture(&pool, "GC-T0-FENCE").await;
    let (_msg, exec) = submit_message(&pool, &acting, gc, subject).await;
    let claimed = execution::claim_next(&pool, "t0-fence-test", 8)
        .await
        .unwrap()
        .into_iter()
        .find(|c| c.execution_id == exec)
        .expect("execution claimable");

    sqlx::query("UPDATE goal_chat.execution SET lease_expires_at = now() - interval '1 seconds' WHERE id = $1")
        .bind(exec)
        .execute(&pool)
        .await
        .unwrap();

    let result = execution::fail_execution(
        &pool,
        claimed.tenant_id,
        claimed.goal_chat_id,
        claimed.execution_id,
        claimed.claim_generation,
        &claimed.lease_token,
        "provider_transient",
        Some("expired lease"),
        true,
        1,
    )
    .await;
    assert!(matches!(result, Err(FencingError::StaleClaim)));
    let (status, code, has_hash): (String, Option<String>, bool) = sqlx::query_as(
        "SELECT status, failure_code, lease_token_hash IS NOT NULL FROM goal_chat.execution WHERE id = $1",
    )
    .bind(exec)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(status, "running");
    assert_eq!(code, None);
    assert!(has_hash);
}

#[sqlx::test(migrations = "../../migrations")]
async fn execution_context_sequence_excludes_references_added_after_submission(pool: PgPool) {
    let (gc, target_subject, acting) = fixture(&pool, "GC-EXEC-CONTEXT-SNAPSHOT").await;
    let (source_subject, _) = discussion::create_subject(
        &pool,
        &acting,
        gc,
        CreateSubjectRequest {
            derived_from_subject_id: Some(target_subject),
            title: Some("Reference source".to_string()),
            description: None,
            client_request_id: None,
        },
    )
    .await
    .unwrap();

    let (_target_message_id, target_execution_id) =
        submit_message(&pool, &acting, gc, target_subject).await;
    let (source_message_id, _source_execution_id) =
        submit_message(&pool, &acting, gc, source_subject.id).await;

    let target_discussion_id: Uuid = sqlx::query_scalar(
        "SELECT subject_discussion_id FROM goal_chat.subject \
          WHERE tenant_id = $1 AND goal_chat_id = $2 AND id = $3",
    )
    .bind(acting.tenant_id)
    .bind(gc)
    .bind(target_subject)
    .fetch_one(&pool)
    .await
    .unwrap();

    let reference = discussion::create_context_reference(
        &pool,
        &acting,
        gc,
        target_discussion_id,
        CreateContextReferenceRequest { source_message_id },
    )
    .await
    .unwrap();
    assert_eq!(
        reference.sequence, 2,
        "reference follows the submitted user message"
    );

    let claimed = execution::claim_next(&pool, "snapshot-worker", 10)
        .await
        .unwrap();
    let target_claim = claimed
        .iter()
        .find(|item| item.execution_id == target_execution_id)
        .expect("target execution should be claimable");
    assert_eq!(target_claim.context_sequence, 1);

    let frozen_context = discussion::render_discussion_context(
        &pool,
        acting.tenant_id,
        gc,
        "subject",
        target_discussion_id,
        target_claim.context_sequence,
        40,
    )
    .await
    .unwrap();
    assert!(frozen_context.contains("触发执行"));
    assert!(!frozen_context.contains("[显式引用]"));

    let current_context = discussion::render_discussion_context(
        &pool,
        acting.tenant_id,
        gc,
        "subject",
        target_discussion_id,
        reference.sequence,
        40,
    )
    .await
    .unwrap();
    assert!(current_context.contains("[显式引用]"));
}
