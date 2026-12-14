//! PDO-03C — 同 Product Conversation 只读共享读取矩阵（真实库 + 真实 Link CRUD）。
//!
//! 任务书测试要求逐项映射：
//! - 同 Product active sibling 可列表 / 可读消息（跨 Project 跨属主）；
//! - 其他 Product、非传递扩展（sibling 的其他 Product）、撤回 Link、跨租户
//!   伪造 Link 全部不可读（NotFound 防探测）；
//! - Link 撤回**立即**失效（下一次读取即拒绝，无缓存）；
//! - 作者 / 来源 Project / message ID 溯源完整保留；
//! - **共享读取不扩大写权限**：sibling 不能 append / send /（REST 层再回归
//!   handoff-undo / 交互提交，见 pm-api 侧测试）；
//! - anchor 入口仍要求成员资格（非 anchor 成员不可借道）；
//! - deleted sibling 内容零泄漏（复用 PDO-03B resolver 语义）。

use pm_application::actor::AuditActor;
use pm_application::ai_conversations::{append_message, create_conversation, ConversationError};
use pm_application::bootstrap::{bootstrap_project, BootstrapRequest};
use pm_application::conversation_router::{
    send_message, DisabledClassifier, RouterMode, SendMessageRequest,
};
use pm_application::conversation_sharing::{list_conversations_in_scope, list_messages_in_scope};
use pm_application::product::{create_product_link, end_product_link};
use pm_domain::SYSTEM_TENANT;
use sqlx::PgPool;
use uuid::Uuid;

fn actor(principal_id: Uuid) -> AuditActor {
    AuditActor {
        principal_id,
        identity_id: None,
        client: None,
        auth_mode: None,
        claimed_device_id: None,
    }
}

/// 项目 + 人类 principal（bootstrap 产物；principal 自动成为项目成员 owner）。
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

/// 直种 Product（team + product）与 Link（矩阵种子；真实 CRUD 联动有专用用例）。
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

async fn seed_link(pool: &PgPool, product_id: Uuid, project_id: Uuid) -> Uuid {
    sqlx::query_scalar(
        "INSERT INTO core.product_project_link (product_id, project_id, tenant_id) \
         VALUES ($1, $2, (SELECT tenant_id FROM core.project WHERE id = $2)) RETURNING id",
    )
    .bind(product_id)
    .bind(project_id)
    .fetch_one(pool)
    .await
    .unwrap()
}

/// 在 (project, owner) 下建会话并落两条 user 消息（走真实 send 入口，Gate 后）。
async fn conversation_with_messages(
    pool: &PgPool,
    project_id: Uuid,
    owner: Uuid,
    marker: &str,
) -> Uuid {
    conversation_with_messages_in(pool, SYSTEM_TENANT, project_id, owner, marker).await
}

/// 跨租户夹具用：显式租户版本。
async fn conversation_with_messages_in(
    pool: &PgPool,
    tenant_id: Uuid,
    project_id: Uuid,
    owner: Uuid,
    marker: &str,
) -> Uuid {
    // 临时属主可能是测试现造的 UUID——补 principal 行满足 FK（已存在则跳过）。
    sqlx::query(
        "INSERT INTO core.principal (id, kind, display_name)          VALUES ($1, 'human', 'Adhoc') ON CONFLICT (id) DO NOTHING",
    )
    .bind(owner)
    .execute(pool)
    .await
    .unwrap();
    let conversation = create_conversation(pool, tenant_id, project_id, owner, marker, None)
        .await
        .unwrap()
        .id;
    for content in [
        format!("{marker} first question"),
        format!("{marker} second question"),
    ] {
        send_message(
            pool,
            &DisabledClassifier,
            RouterMode::Off,
            tenant_id,
            project_id,
            owner,
            conversation,
            SendMessageRequest {
                content,
                content_type: None,
                mode: None,
                discovery_session_id: None,
            },
        )
        .await
        .unwrap();
    }
    conversation
}

/// 同 Product active sibling：可列表、可读消息、溯源完整（作者/来源 Project/
/// message ID），共享读取不扩大写权限。
#[sqlx::test(migrations = "../../migrations")]
async fn same_product_sibling_can_read_but_not_write(pool: PgPool) {
    let p = seed_product(&pool, "Alpha").await;
    let (a, alice) = project(&pool, "SHA").await;
    let (b, bob) = project(&pool, "SHB").await;
    seed_link(&pool, p, a).await;
    seed_link(&pool, p, b).await;

    let b_conversation = conversation_with_messages(&pool, b, bob, "bob-thread").await;

    // alice（anchor A 成员）列表可见 B 的会话。
    let listed = list_conversations_in_scope(&pool, SYSTEM_TENANT, a, alice)
        .await
        .unwrap();
    assert_eq!(listed.len(), 1, "{listed:?}");
    assert_eq!(listed[0].id, b_conversation);
    assert_eq!(listed[0].project_id, b, "source project preserved");
    assert_eq!(listed[0].principal_id, bob, "owner preserved");

    // alice 可读 B 的会话消息，逐条溯源完整。
    let messages = list_messages_in_scope(
        &pool,
        SYSTEM_TENANT,
        a,
        alice,
        b_conversation,
        None,
        None,
        None,
        None,
        false,
    )
    .await
    .unwrap();
    assert_eq!(messages.len(), 2);
    for m in &messages {
        assert_eq!(m.source_project_id, b, "per-message source project");
        assert_eq!(m.author_principal_id, bob, "per-message author");
        assert_eq!(
            m.conversation_id, b_conversation,
            "per-message conversation id"
        );
        assert_eq!(m.role, "user");
    }
    assert!(messages[0].content.starts_with("bob-thread"));

    // 共享读取 ≠ 共享写入：append_message / send_message 仍属主私有。
    let err = append_message(
        &pool,
        SYSTEM_TENANT,
        b,
        alice, // 非 B 属主
        b_conversation,
        "user",
        "intrusion",
        "markdown",
        serde_json::json!({}),
    )
    .await
    .expect_err("sibling write must fail");
    assert!(matches!(err, ConversationError::NotFound), "{err:?}");

    let err = send_message(
        &pool,
        &DisabledClassifier,
        RouterMode::Off,
        SYSTEM_TENANT,
        b,
        alice,
        b_conversation,
        SendMessageRequest {
            content: "intrusion".into(),
            content_type: None,
            mode: None,
            discovery_session_id: None,
        },
    )
    .await
    .expect_err("sibling send must fail");
    assert!(
        matches!(
            err,
            pm_application::conversation_router::RouterError::ConversationNotFound
        ),
        "{err:?}"
    );
    let count: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM ai.conversation_message WHERE content = 'intrusion'",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(count, 0, "no write may land");
}

/// 其他 Product 的 sibling 不可读（跨 Product 边界）。
#[sqlx::test(migrations = "../../migrations")]
async fn other_product_content_is_not_readable(pool: PgPool) {
    let p = seed_product(&pool, "P-read").await;
    let q = seed_product(&pool, "Q-read").await;
    let (a, alice) = project(&pool, "OPA").await;
    let (b, bob) = project(&pool, "OPB").await;
    seed_link(&pool, p, a).await;
    // B 只关联另一个 Product Q（与 A 无共同 Product）。
    seed_link(&pool, q, b).await;

    let b_conversation = conversation_with_messages(&pool, b, bob, "other-product").await;

    let listed = list_conversations_in_scope(&pool, SYSTEM_TENANT, a, alice)
        .await
        .unwrap();
    assert!(
        listed.is_empty(),
        "other-product conversations must not list: {listed:?}"
    );

    let err = list_messages_in_scope(
        &pool,
        SYSTEM_TENANT,
        a,
        alice,
        b_conversation,
        None,
        None,
        None,
        None,
        false,
    )
    .await
    .expect_err("other-product read must fail");
    assert!(matches!(err, ConversationError::NotFound), "{err:?}");
}

/// 非传递扩张不可读：A→P，B→P+Q，C→Q ⇒ A 的 scope 不含 C。
#[sqlx::test(migrations = "../../migrations")]
async fn transitive_products_are_not_readable(pool: PgPool) {
    let p = seed_product(&pool, "P-tr").await;
    let q = seed_product(&pool, "Q-tr").await;
    let (a, alice) = project(&pool, "TRA").await;
    let (b, _bob) = project(&pool, "TRB").await;
    let (c, carol) = project(&pool, "TRC").await;
    seed_link(&pool, p, a).await;
    seed_link(&pool, p, b).await;
    seed_link(&pool, q, b).await;
    seed_link(&pool, q, c).await;

    let c_conversation = conversation_with_messages(&pool, c, carol, "transitive").await;

    let listed = list_conversations_in_scope(&pool, SYSTEM_TENANT, a, alice)
        .await
        .unwrap();
    assert!(
        listed.iter().all(|cv| cv.project_id != c),
        "transitive project C must not list: {listed:?}"
    );
    let err = list_messages_in_scope(
        &pool,
        SYSTEM_TENANT,
        a,
        alice,
        c_conversation,
        None,
        None,
        None,
        None,
        false,
    )
    .await
    .expect_err("transitive read must fail");
    assert!(matches!(err, ConversationError::NotFound), "{err:?}");
}

/// Link 撤回（真实 CRUD `end_product_link`）后 sibling **立即**失去读取资格。
#[sqlx::test(migrations = "../../migrations")]
async fn withdrawn_link_takes_effect_immediately(pool: PgPool) {
    let p = seed_product(&pool, "P-wd").await;
    let (a, alice) = project(&pool, "WDA").await;
    let (b, bob) = project(&pool, "WDB").await;
    let actor_b = actor(bob);
    // Product Owner 成员行（create_product_link 写权前置，同 planner_scope 套件口径）。
    sqlx::query(
        "INSERT INTO core.product_member (product_id, principal_id, tenant_id, role)          SELECT $2, $1, pr.tenant_id, 'owner' FROM core.product pr WHERE pr.id = $2",
    )
    .bind(bob)
    .bind(p)
    .execute(&pool)
    .await
    .unwrap();
    let link_b = create_product_link(&pool, &actor_b, bob, p, b)
        .await
        .unwrap();
    seed_link(&pool, p, a).await;

    let b_conversation = conversation_with_messages(&pool, b, bob, "withdrawn").await;
    let before = list_messages_in_scope(
        &pool,
        SYSTEM_TENANT,
        a,
        alice,
        b_conversation,
        None,
        None,
        None,
        None,
        false,
    )
    .await
    .unwrap();
    assert_eq!(before.len(), 2, "active link → readable");

    end_product_link(&pool, &actor_b, bob, link_b)
        .await
        .unwrap();

    // 无缓存：下一次解析即生效。
    let listed = list_conversations_in_scope(&pool, SYSTEM_TENANT, a, alice)
        .await
        .unwrap();
    assert!(
        listed.is_empty(),
        "withdrawn sibling must leave the list: {listed:?}"
    );
    let err = list_messages_in_scope(
        &pool,
        SYSTEM_TENANT,
        a,
        alice,
        b_conversation,
        None,
        None,
        None,
        None,
        false,
    )
    .await
    .expect_err("withdrawn sibling read must fail immediately");
    assert!(matches!(err, ConversationError::NotFound), "{err:?}");
}

/// 跨租户伪造 Link（同租户 ID、租户列不符的人造行）不可读——resolver 三端
/// 租户核对在读取路径同样生效。
#[sqlx::test(migrations = "../../migrations")]
async fn cross_tenant_forged_link_is_not_readable(pool: PgPool) {
    let p = seed_product(&pool, "P-fg").await;
    let (a, alice) = project(&pool, "FGA").await;
    let (_b, _bob) = project(&pool, "FGB").await;
    seed_link(&pool, p, a).await;

    // 伪造 Link：Link 行挂 A 的租户，但 project_id 指向**他租户**的项目 B'。
    let foreign_tenant: Uuid = sqlx::query_scalar(
        "INSERT INTO core.tenant (provider, external_key, display_name) \
         VALUES ('lmms', 'forged-tenant', 'forged') RETURNING id",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    let foreign_customer: Uuid = sqlx::query_scalar(
        "INSERT INTO core.customer (tenant_id, code, name, status) \
         VALUES ($1, 'FG', 'forged', 'active') RETURNING id",
    )
    .bind(foreign_tenant)
    .fetch_one(&pool)
    .await
    .unwrap();
    let foreign_project: Uuid = sqlx::query_scalar(
        "INSERT INTO core.project (tenant_id, customer_id, code, name, status) \
         VALUES ($1, $2, 'FGX', 'forged', 'active') RETURNING id",
    )
    .bind(foreign_tenant)
    .bind(foreign_customer)
    .fetch_one(&pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO core.product_project_link (product_id, project_id, tenant_id) \
         VALUES ($1, $2, $3)",
    )
    .bind(p)
    .bind(foreign_project) // project 属他租户，Link 行谎称本租户
    .bind(SYSTEM_TENANT)
    .execute(&pool)
    .await
    .unwrap();

    let foreign_conversation = conversation_with_messages_in(
        &pool,
        foreign_tenant,
        foreign_project,
        Uuid::new_v4(),
        "forged",
    )
    .await;

    let listed = list_conversations_in_scope(&pool, SYSTEM_TENANT, a, alice)
        .await
        .unwrap();
    assert!(
        listed.is_empty(),
        "forged cross-tenant must not list: {listed:?}"
    );
    let err = list_messages_in_scope(
        &pool,
        SYSTEM_TENANT,
        a,
        alice,
        foreign_conversation,
        None,
        None,
        None,
        None,
        false,
    )
    .await
    .expect_err("forged cross-tenant read must fail");
    assert!(matches!(err, ConversationError::NotFound), "{err:?}");
}

/// anchor 入口授权：非 anchor 成员（同租户）不可借道读取 scope 内容。
#[sqlx::test(migrations = "../../migrations")]
async fn anchor_membership_is_required_for_scope_reads(pool: PgPool) {
    let p = seed_product(&pool, "P-am").await;
    let (a, alice) = project(&pool, "AMA").await;
    let (b, bob) = project(&pool, "AMB").await;
    seed_link(&pool, p, a).await;
    seed_link(&pool, p, b).await;
    let b_conversation = conversation_with_messages(&pool, b, bob, "anchor-entry").await;

    // outsider：同租户 principal，但不是 A 的成员。
    let outsider = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO core.principal (id, kind, display_name) VALUES ($1, 'human', 'Outsider')",
    )
    .bind(outsider)
    .execute(&pool)
    .await
    .unwrap();

    let err = list_messages_in_scope(
        &pool,
        SYSTEM_TENANT,
        a,
        outsider,
        b_conversation,
        None,
        None,
        None,
        None,
        false,
    )
    .await
    .expect_err("non-member must not read through the anchor");
    assert!(matches!(err, ConversationError::NotFound), "{err:?}");
    let listed = list_conversations_in_scope(&pool, SYSTEM_TENANT, a, outsider)
        .await
        .unwrap_err();
    assert!(matches!(listed, ConversationError::NotFound), "{listed:?}");

    // 对照：anchor 成员本人仍可读（同一数据、合法入口）。
    let ok = list_messages_in_scope(
        &pool,
        SYSTEM_TENANT,
        a,
        alice,
        b_conversation,
        None,
        None,
        None,
        None,
        false,
    )
    .await
    .unwrap();
    assert_eq!(ok.len(), 2);
}

/// deleted sibling 内容零泄漏（resolver 排除 deleted；读取面同口径）。
#[sqlx::test(migrations = "../../migrations")]
async fn deleted_sibling_content_is_not_readable(pool: PgPool) {
    let p = seed_product(&pool, "P-del").await;
    let (a, alice) = project(&pool, "DEA").await;
    let (b, bob) = project(&pool, "DEB").await;
    seed_link(&pool, p, a).await;
    seed_link(&pool, p, b).await;
    let b_conversation = conversation_with_messages(&pool, b, bob, "deleted-sibling").await;

    sqlx::query("UPDATE core.project SET status = 'deleted' WHERE id = $1")
        .bind(b)
        .execute(&pool)
        .await
        .unwrap();

    let listed = list_conversations_in_scope(&pool, SYSTEM_TENANT, a, alice)
        .await
        .unwrap();
    assert!(
        listed.is_empty(),
        "deleted sibling must not list: {listed:?}"
    );
    let err = list_messages_in_scope(
        &pool,
        SYSTEM_TENANT,
        a,
        alice,
        b_conversation,
        None,
        None,
        None,
        None,
        false,
    )
    .await
    .expect_err("deleted sibling read must fail");
    assert!(matches!(err, ConversationError::NotFound), "{err:?}");
}

/// 跨租户会话 id（他租户同形 id）一律 NotFound（tenant-bound 读取）。
#[sqlx::test(migrations = "../../migrations")]
async fn cross_tenant_conversation_is_not_found(pool: PgPool) {
    let (a, alice) = project(&pool, "XTA").await;
    let foreign_tenant: Uuid = sqlx::query_scalar(
        "INSERT INTO core.tenant (provider, external_key, display_name) \
         VALUES ('lmms', 'xt-tenant', 'xt') RETURNING id",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    let customer: Uuid = sqlx::query_scalar(
        "INSERT INTO core.customer (tenant_id, code, name, status) \
         VALUES ($1, 'XT', 'xt', 'active') RETURNING id",
    )
    .bind(foreign_tenant)
    .fetch_one(&pool)
    .await
    .unwrap();
    let foreign_project: Uuid = sqlx::query_scalar(
        "INSERT INTO core.project (tenant_id, customer_id, code, name, status) \
         VALUES ($1, $2, 'XTX', 'xt', 'active') RETURNING id",
    )
    .bind(foreign_tenant)
    .bind(customer)
    .fetch_one(&pool)
    .await
    .unwrap();
    let foreign_conversation = conversation_with_messages_in(
        &pool,
        foreign_tenant,
        foreign_project,
        Uuid::new_v4(),
        "cross-tenant",
    )
    .await;

    let err = list_messages_in_scope(
        &pool,
        SYSTEM_TENANT,
        a,
        alice,
        foreign_conversation,
        None,
        None,
        None,
        None,
        false,
    )
    .await
    .expect_err("cross-tenant conversation must not be readable");
    assert!(matches!(err, ConversationError::NotFound), "{err:?}");
}
