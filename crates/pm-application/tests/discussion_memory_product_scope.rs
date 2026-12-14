//! PDO-03C — Discussion Memory `conversation_message` 引用的同 Product scope 裁决。
//!
//! 任务书测试要求逐项映射：
//! - 同 Product（anchor 或一跳 sibling）普通会话消息引用成功；
//! - 其他 Product / 非传递 scope 引用失败（按不存在拒绝）；
//! - 来源 Project / message ID / 原始作者 / evidence role 完整保留（locator 持久化）；
//! - 引用资格是**只读**判定——不产生任何 KB 写入、不自动发布 KB / PC / ProjC；
//! - Link 撤回后引用资格立即消失。

use pm_application::ai_conversations::{append_message, create_conversation};
use pm_application::bootstrap::{bootstrap_project, BootstrapRequest};
use pm_application::discussion_memory::{resolve_refs, MemoryRefRequest};
use pm_domain::SYSTEM_TENANT;
use sqlx::PgPool;
use uuid::Uuid;

async fn project(pool: &PgPool, code: &str) -> (Uuid, Uuid) {
    let o = bootstrap_project(
        pool,
        BootstrapRequest {
            project_code: code.to_string(),
            project_name: code.to_string(),
            tenant_id: SYSTEM_TENANT,
        },
    )
    .await
    .unwrap();
    (o.project_id, o.human_id)
}

async fn seed_product(pool: &PgPool, name: &str) -> Uuid {
    sqlx::query_scalar(
        "WITH t AS ( \
             INSERT INTO core.team (tenant_id, name) \
             SELECT $2, $1 || '-team' RETURNING id, tenant_id \
         ) INSERT INTO core.product (team_id, tenant_id, key, name) \
           SELECT id, tenant_id, 'P-' || upper(substring(gen_random_uuid()::text from 1 for 8)), $1 \
           FROM t RETURNING id",
    )
    .bind(name)
    .bind(SYSTEM_TENANT)
    .fetch_one(pool)
    .await
    .unwrap()
}

async fn seed_link(pool: &PgPool, product_id: Uuid, project_id: Uuid) {
    sqlx::query(
        "INSERT INTO core.product_project_link (product_id, project_id, tenant_id) \
         VALUES ($1, $2, (SELECT tenant_id FROM core.project WHERE id = $2))",
    )
    .bind(product_id)
    .bind(project_id)
    .execute(pool)
    .await
    .unwrap();
}

/// (project, owner) 下建会话并落一条 user 消息，返回消息 id。
async fn conversation_message(pool: &PgPool, project_id: Uuid, owner: Uuid) -> Uuid {
    let conversation = create_conversation(pool, SYSTEM_TENANT, project_id, owner, "dm", None)
        .await
        .unwrap()
        .id;
    append_message(
        pool,
        SYSTEM_TENANT,
        project_id,
        owner,
        conversation,
        "user",
        "discussion message for evidence",
        "markdown",
        serde_json::json!({}),
    )
    .await
    .unwrap()
    .id
}

fn message_ref(message_id: Uuid) -> MemoryRefRequest {
    MemoryRefRequest {
        ref_role: "evidence".into(),
        target_domain: "requirement".into(),
        target_type: "conversation_message".into(),
        target_id: message_id.to_string(),
        target_revision_id: None,
        locator: None,
    }
}

/// 同 Product sibling 的会话消息可引用，溯源（来源 Project / 作者）进 locator。
#[sqlx::test(migrations = "../../migrations")]
async fn same_product_sibling_message_reference_succeeds_with_provenance(pool: PgPool) {
    let p = seed_product(&pool, "DM-Alpha").await;
    let (anchor, proposer) = project(&pool, "DMA").await;
    let (sibling, author) = project(&pool, "DMB").await;
    seed_link(&pool, p, anchor).await;
    seed_link(&pool, p, sibling).await;
    let message_id = conversation_message(&pool, sibling, author).await;

    let refs = resolve_refs(
        &pool,
        SYSTEM_TENANT,
        anchor,
        proposer,
        vec![message_ref(message_id)],
    )
    .await
    .unwrap();
    assert_eq!(refs.len(), 1);
    let locator = refs[0].locator.as_ref().expect("provenance locator");
    assert_eq!(
        locator["source_project_id"],
        serde_json::Value::String(sibling.to_string()),
        "{locator}"
    );
    assert_eq!(
        locator["author_principal_id"],
        serde_json::Value::String(author.to_string()),
        "{locator}"
    );
    assert_eq!(
        locator["evidence_role"],
        serde_json::Value::String("conversation_message".into())
    );
    assert_eq!(
        refs[0].target_id,
        message_id.to_string(),
        "message id preserved"
    );
    assert_eq!(refs[0].role.as_str(), "evidence", "evidence role preserved");
}

/// anchor 自身的会话消息同样可引用（anchor 恒在）。
#[sqlx::test(migrations = "../../migrations")]
async fn anchor_project_message_reference_succeeds(pool: PgPool) {
    let (anchor, proposer) = project(&pool, "DMA2").await;
    let message_id = conversation_message(&pool, anchor, proposer).await;
    let refs = resolve_refs(
        &pool,
        SYSTEM_TENANT,
        anchor,
        proposer,
        vec![message_ref(message_id)],
    )
    .await
    .unwrap();
    assert_eq!(
        refs[0].locator.as_ref().unwrap()["source_project_id"],
        serde_json::Value::String(anchor.to_string())
    );
}

/// 其他 Product 的会话消息不可引用。
#[sqlx::test(migrations = "../../migrations")]
async fn other_product_message_reference_fails(pool: PgPool) {
    let p = seed_product(&pool, "DM-P").await;
    let q = seed_product(&pool, "DM-Q").await;
    let (anchor, proposer) = project(&pool, "DMC").await;
    let (other, other_owner) = project(&pool, "DMD").await;
    seed_link(&pool, p, anchor).await;
    seed_link(&pool, q, other).await;
    let message_id = conversation_message(&pool, other, other_owner).await;

    let err = resolve_refs(
        &pool,
        SYSTEM_TENANT,
        anchor,
        proposer,
        vec![message_ref(message_id)],
    )
    .await
    .expect_err("other-product reference must fail");
    assert!(
        matches!(err, pm_application::kb_service::KbServiceError::Invalid(_)),
        "{err:?}"
    );
}

/// 非传递扩张不可引用：A→P，B→P+Q，C→Q ⇒ C 的消息对 A 不可引用。
#[sqlx::test(migrations = "../../migrations")]
async fn transitive_message_reference_fails(pool: PgPool) {
    let p = seed_product(&pool, "DM-P2").await;
    let q = seed_product(&pool, "DM-Q2").await;
    let (a, proposer) = project(&pool, "DME").await;
    let (b, _b_owner) = project(&pool, "DMF").await;
    let (c, c_owner) = project(&pool, "DMG").await;
    seed_link(&pool, p, a).await;
    seed_link(&pool, p, b).await;
    seed_link(&pool, q, b).await;
    seed_link(&pool, q, c).await;
    let message_id = conversation_message(&pool, c, c_owner).await;

    let err = resolve_refs(
        &pool,
        SYSTEM_TENANT,
        a,
        proposer,
        vec![message_ref(message_id)],
    )
    .await
    .expect_err("transitive reference must fail");
    assert!(
        matches!(err, pm_application::kb_service::KbServiceError::Invalid(_)),
        "{err:?}"
    );
}

/// Link 撤回后引用资格立即消失。
#[sqlx::test(migrations = "../../migrations")]
async fn withdrawn_link_kills_reference_eligibility(pool: PgPool) {
    let p = seed_product(&pool, "DM-P3").await;
    let (anchor, proposer) = project(&pool, "DMH").await;
    let (sibling, author) = project(&pool, "DMI").await;
    seed_link(&pool, p, anchor).await;
    seed_link(&pool, p, sibling).await;
    let message_id = conversation_message(&pool, sibling, author).await;

    // 撤回前可引用。
    resolve_refs(
        &pool,
        SYSTEM_TENANT,
        anchor,
        proposer,
        vec![message_ref(message_id)],
    )
    .await
    .unwrap();

    sqlx::query(
        "UPDATE core.product_project_link SET withdrawn_at = now() \
         WHERE product_id = $1 AND project_id = $2",
    )
    .bind(p)
    .bind(sibling)
    .execute(&pool)
    .await
    .unwrap();

    let err = resolve_refs(
        &pool,
        SYSTEM_TENANT,
        anchor,
        proposer,
        vec![message_ref(message_id)],
    )
    .await
    .expect_err("withdrawn link must kill eligibility immediately");
    assert!(
        matches!(err, pm_application::kb_service::KbServiceError::Invalid(_)),
        "{err:?}"
    );
}

/// 引用解析是纯只读判定：不写任何 KB 表（不自动发布 KB / PC / ProjC），
/// 也不因引用而产生跨 Project 写权。
#[sqlx::test(migrations = "../../migrations")]
async fn reference_resolution_writes_nothing(pool: PgPool) {
    let p = seed_product(&pool, "DM-P4").await;
    let (anchor, proposer) = project(&pool, "DMJ").await;
    let (sibling, author) = project(&pool, "DMK").await;
    seed_link(&pool, p, anchor).await;
    seed_link(&pool, p, sibling).await;
    let message_id = conversation_message(&pool, sibling, author).await;

    resolve_refs(
        &pool,
        SYSTEM_TENANT,
        anchor,
        proposer,
        vec![message_ref(message_id)],
    )
    .await
    .unwrap();

    for (table, why) in [
        ("kb.memory", "no memory auto-created"),
        ("kb.memory_revision", "no revision auto-created"),
        ("kb.memory_ref", "no ref row auto-created"),
    ] {
        let count: i64 = sqlx::query_scalar(&format!("SELECT count(*) FROM {table}"))
            .fetch_one(&pool)
            .await
            .unwrap();
        assert_eq!(count, 0, "{why} ({table})");
    }
}
