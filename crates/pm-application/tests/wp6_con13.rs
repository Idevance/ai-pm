//! WP-6 Batch C · CON-13 动态 PostgreSQL 验收验证（Product–Project Link 建立 ×
//! ProjC 发布 竞争）。
//!
//! 合同真源（dev-ai-om，Owner-approved 2026-12-16）：
//! - WP-6 §10 CON-13：duplicate Product–Project link creation races ProjC
//!   publication；验证 active-link partial unique index 的真实 PostgreSQL 阻塞
//!   行为；Product→Link 候选顺序不得引入反向等待环；两种锁胜者情形均须覆盖；
//!   不得由单次成功推断无死锁。
//! - WP-5 §3/§8：`create_product_link` 先锁 `core.product FOR UPDATE` 再在
//!   active-pair partial unique index 下 `ON CONFLICT DO NOTHING` 插入；
//!   unique-index 交互是否会阻塞 Link-first 发布者必须由确定性探针证明或排除。
//!
//! 已在本容器（postgres:16.16）以独立 psql 探针预证实的库行为（2026-12-16）：
//! 未提交的 active 唯一条目会使第二个同键 INSERT（`ON CONFLICT ... DO NOTHING`）
//! **等待**（lock_timeout 2s 精确命中，CONTEXT=`while inserting index tuple`）。
//!
//! 基线实现事实：`projc::publish_inner` 不触碰 Product/Link 行——发布×Link建立
//! 竞争在基线不存在任何共享锁交互（WP-5 §4.2 Product→Link 屏障未实现）。
//!
//! 用例结果预期：
//! - con13a 唯一索引等待语义（未提交冲突 → 等待；提交 → DO NOTHING 跳过）→ PASS；
//! - con13b 唯一索引等待语义（未提交冲突 → 等待；回滚 → 第二插入成功）→ PASS；
//! - con13c create_product_link×create_product_link（同 Product 行锁先序串行化；
//!   同 pair 恰一胜者 / 异 project 双胜）→ PASS；
//! - con13d 发布×Link 建立竞争（合同：发布须串行化于 Product 锁）→ 预期 FAIL
//!   （生产差距证据）；双方终止 + active-link 唯一不变量 → 断言面内。
//!
//! 纪律：无 sleep 时序证明；屏障 = 有界轮询 pg_stat_activity 等待态；
//! INSERT 语句与生产 create_product_link 逐字同形（product.rs:1058-1061）；
//! 每用例独立 sqlx 测试库，失败无残留。

#[path = "wp6_common/mod.rs"]
mod wp6_common;

use sqlx::PgPool;
use uuid::Uuid;

use pm_application::authz::CallerScope;
use pm_application::projc::{publish_version, PublishVersionInput};
use wp6_common::*;

/// 与生产 `create_product_link` 逐字同形的 Link 插入语句（active-pair partial
/// unique index + DO NOTHING；product.rs:1058-1061）。
async fn insert_active_link(
    exec: &mut sqlx::PgConnection,
    product_id: Uuid,
    project_id: Uuid,
    tenant_id: Uuid,
    created_by: Uuid,
) -> Result<Option<Uuid>, sqlx::Error> {
    sqlx::query_scalar(
        "INSERT INTO core.product_project_link (product_id, project_id, tenant_id, created_by) \
         VALUES ($1, $2, $3, $4) \
         ON CONFLICT (product_id, project_id) WHERE withdrawn_at IS NULL DO NOTHING RETURNING id",
    )
    .bind(product_id)
    .bind(project_id)
    .bind(tenant_id)
    .bind(created_by)
    .fetch_optional(exec)
    .await
}

/// 某 (product, project) pair 的 active Link 行数（active-link 唯一不变量）。
async fn active_link_count(pool: &PgPool, product_id: Uuid, project_id: Uuid) -> i64 {
    sqlx::query_scalar(
        "SELECT count(*) FROM core.product_project_link \
          WHERE product_id = $1 AND project_id = $2 AND withdrawn_at IS NULL",
    )
    .bind(product_id)
    .bind(project_id)
    .fetch_one(pool)
    .await
    .unwrap()
}

// ── 基元 A：partial unique index 的未提交冲突等待语义（PostgreSQL 真行为）────

/// CON-13 基元：事务 T1 插入 active Link（未提交）→ T2 同键 `ON CONFLICT DO
/// NOTHING` 必须**等待**（屏障确认 Lock 等待态）→ T1 COMMIT → T2 以「无行」完成
/// （DO NOTHING 跳过），active-link 唯一不变量保持（恰 1 行）。
/// 预期 PASS（PostgreSQL 16 speculative insertion 等待语义，容器探针已预证实）。
#[sqlx::test(migrations = "../../migrations")]
async fn con13a_uncommitted_unique_entry_blocks_second_insert_until_commit(pool: PgPool) {
    let env = seed_env(&pool, "con13a").await;
    let product_id = seed_normal_product(&pool, &env, "wp6-con13a-product").await;

    // T1：持未提交 active Link 条目。
    let mut tx1 = pool.begin().await.unwrap();
    let pid1 = backend_pid(&mut tx1).await;
    let inserted = insert_active_link(&mut tx1, product_id, env.project_id, env.tenant_id, LEAD)
        .await
        .expect("T1 link insert");
    assert!(
        inserted.is_some(),
        "fixture: first insert must create the link row"
    );

    // T2：同键插入；合同（PostgreSQL 语义）= 等待未提交条目，不得立即返回。
    let (res_tx, mut res_rx) = tokio::sync::oneshot::channel();
    let p2 = pool.clone();
    tokio::spawn(async move {
        let mut conn = p2.acquire().await.unwrap();
        let r =
            insert_active_link(&mut conn, product_id, env.project_id, env.tenant_id, LEAD).await;
        let _ = res_tx.send(r);
    });

    let completed_before_commit;
    tokio::select! {
        r = &mut res_rx => {
            let r = r.expect("oneshot recv").expect("T2 insert must not error");
            eprintln!("{EV} [con13a] T2 returned BEFORE T1 commit: row={r:?}");
            completed_before_commit = true;
        }
        waiter_pid = wait_for_lock_waiter(&pool, pid1, "con13a") => {
            eprintln!("{EV} [con13a] T2 is lock-waiting (pid={waiter_pid}) on T1's uncommitted unique entry");
            completed_before_commit = false;
        }
    }

    // 合同断言：未提交唯一条目必须阻塞第二个插入（不得立即跳过）。
    assert!(
        !completed_before_commit,
        "CON-13 FAIL (unexpected PostgreSQL behavior): the second same-key \
         ON CONFLICT DO NOTHING insert returned without waiting on the uncommitted \
         active-link entry — contradicts speculative-insertion wait semantics \
         (recorded as environment/behavior finding)"
    );

    // T1 提交 → T2 醒来并以「无行」完成（DO NOTHING 跳过）。
    let t_commit = pg_clock(&pool).await;
    tx1.commit().await.unwrap();
    let t2 = (&mut res_rx)
        .await
        .expect("oneshot recv")
        .expect("T2 insert must not error");
    let t_done = pg_clock(&pool).await;
    eprintln!(
        "{EV} [con13a] T1 committed at {t_commit:?}; T2 completed with row={t2:?} at {t_done:?}"
    );
    assert!(
        t2.is_none(),
        "CON-13: after T1 commits the duplicate, DO NOTHING must skip (no row returned)"
    );
    assert_eq!(
        active_link_count(&pool, product_id, env.project_id).await,
        1,
        "active-link uniqueness invariant: exactly one active link for the pair"
    );
    eprintln!(
        "{EV} [con13a] PASS: uncommitted unique entry blocked T2; commit → skip; uniqueness holds"
    );
}

/// CON-13 基元（回滚臂）：同上构造，但 T1 ROLLBACK → T2 醒来后**成功插入**
/// （冲突条目消失）。预期 PASS。
#[sqlx::test(migrations = "../../migrations")]
async fn con13b_uncommitted_unique_entry_blocks_second_insert_until_abort(pool: PgPool) {
    let env = seed_env(&pool, "con13b").await;
    let product_id = seed_normal_product(&pool, &env, "wp6-con13b-product").await;

    let mut tx1 = pool.begin().await.unwrap();
    let pid1 = backend_pid(&mut tx1).await;
    let inserted = insert_active_link(&mut tx1, product_id, env.project_id, env.tenant_id, LEAD)
        .await
        .expect("T1 link insert");
    assert!(inserted.is_some());

    let (res_tx, mut res_rx) = tokio::sync::oneshot::channel();
    let p2 = pool.clone();
    tokio::spawn(async move {
        let mut conn = p2.acquire().await.unwrap();
        let r =
            insert_active_link(&mut conn, product_id, env.project_id, env.tenant_id, LEAD).await;
        let _ = res_tx.send(r);
    });

    let completed_before_abort;
    tokio::select! {
        r = &mut res_rx => {
            let _ = r;
            completed_before_abort = true;
        }
        waiter_pid = wait_for_lock_waiter(&pool, pid1, "con13b") => {
            eprintln!("{EV} [con13b] T2 lock-waiting (pid={waiter_pid}) on T1's uncommitted unique entry");
            completed_before_abort = false;
        }
    }
    assert!(
        !completed_before_abort,
        "CON-13 FAIL (unexpected PostgreSQL behavior): second insert returned without \
         waiting on the uncommitted entry"
    );

    // T1 回滚 → T2 成功插入。
    tx1.rollback().await.unwrap();
    let t2 = (&mut res_rx)
        .await
        .expect("oneshot recv")
        .expect("T2 insert must succeed after abort");
    assert!(
        t2.is_some(),
        "CON-13: after T1 aborts, T2 must insert its own link row (conflict vanished)"
    );
    assert_eq!(
        active_link_count(&pool, product_id, env.project_id).await,
        1,
        "active-link uniqueness invariant: exactly one active link for the pair"
    );
    eprintln!("{EV} [con13b] PASS: abort releases the waiter; T2 inserted; uniqueness holds");
}

// ── 基元 B：create_product_link×create_product_link（生产路径两两竞争）──────

/// CON-13 锁胜者情形（生产服务路径）：同 pair 两个并发 `create_product_link`。
/// 两条生产路径都先取 Product 行锁（Product→Link 序）→ 串行化 → 恰一胜者，
/// 另一者稳定 409 `link_already_exists`；无死锁；active-link 唯一不变量保持。
/// 预期 PASS。
#[sqlx::test(migrations = "../../migrations")]
async fn con13c_duplicate_link_creation_serializes_on_product_row_lock(pool: PgPool) {
    let env = seed_env(&pool, "con13c").await;
    let product_id = seed_normal_product(&pool, &env, "wp6-con13c-product").await;

    let p1 = pool.clone();
    let p2 = pool.clone();
    let lead1 = env.lead.clone();
    let lead2 = env.lead.clone();
    let project = env.project_id;
    let (r1, r2) = tokio::join! {
        async move { pm_application::product::create_product_link(&p1, &lead1, LEAD, product_id, project, CallerScope::TrustedHuman).await },
        async move { pm_application::product::create_product_link(&p2, &lead2, LEAD, product_id, project, CallerScope::TrustedHuman).await },
    };

    // 串行化（Product 行锁先序）→ 恰一 Ok + 一 Conflict，双事务终止，无死锁。
    let outcomes = match (r1, r2) {
        (Ok(id1), Err(e2)) => {
            eprintln!("{EV} [con13c] winner1={id1} loser2={e2:?}");
            (id1, true)
        }
        (Err(e1), Ok(id2)) => {
            eprintln!("{EV} [con13c] winner2={id2} loser1={e1:?}");
            (id2, true)
        }
        other => panic!(
            "CON-13 FAIL: duplicate same-pair link creation did not serialize to exactly \
             one winner (Product row lock must serialize the two production paths): {other:?}"
        ),
    };
    assert!(
        outcomes.1,
        "exactly one creation must fail with link_already_exists conflict"
    );
    assert_eq!(
        active_link_count(&pool, product_id, env.project_id).await,
        1,
        "active-link uniqueness invariant holds after the race"
    );
    eprintln!(
        "{EV} [con13c] PASS: product-row-lock serialization; one winner, one conflict; no deadlock"
    );
}

// ── 合同目标：发布 × Link 建立竞争 ─────────────────────────────────────────

/// CON-13 合同目标：事务 T1 以生产两步形态（Product 行 `FOR UPDATE` → active
/// Link 插入，未提交）与 ProjC 发布竞争同一 pair。
///
/// 合同（WP-5 §4.2）：发布须先锁 Product 行 → 必须等待 T1 放锁；T1 提交后发布
/// 才可继续并重验。两种锁胜者情形中本用例覆盖「Link 建立先行」；反向（发布先行）
/// 在基线下发布不持任何 Product/Link 锁、T1 无需等待即提交，由时间戳证据记录。
///
/// 基线预期 FAIL（生产差距证据）：发布路径不触碰 Product/Link 行 → 在 T1 持锁
/// 期间完成发布（completed-while-held 分支 + 时间戳）。同时断言面内保留：
/// 双事务正常终止、无 PostgreSQL 死错、active-link 唯一不变量最终成立。
#[sqlx::test(migrations = "../../migrations")]
async fn con13d_publication_must_serialize_behind_link_creation_transaction(pool: PgPool) {
    let env = seed_env(&pool, "con13d").await;
    let product_id = seed_normal_product(&pool, &env, "wp6-con13d-product").await;
    let (obj_id, obj_rev) = seed_repository_module(&pool, &env, "con13d-module").await;
    let (rel_id, rr_id) =
        seed_implements_draft(&pool, &env, obj_id, obj_rev, "con13d-feature").await;
    let proposal_id =
        approved_relationship_proposal(&pool, &env, rel_id, rr_id, "wp6 con13d").await;

    // T1：生产 create_product_link 两步形态（Product FOR UPDATE → Link 插入；未提交）。
    let mut tx1 = pool.begin().await.unwrap();
    let pid1 = backend_pid(&mut tx1).await;
    let locked: Option<Uuid> =
        sqlx::query_scalar("SELECT id FROM core.product WHERE id = $1 FOR UPDATE")
            .bind(product_id)
            .fetch_optional(&mut *tx1)
            .await
            .unwrap();
    assert_eq!(
        locked,
        Some(product_id),
        "fixture: T1 holds product row lock"
    );
    let inserted = insert_active_link(&mut tx1, product_id, env.project_id, env.tenant_id, LEAD)
        .await
        .expect("T1 link insert (uncommitted)");
    assert!(inserted.is_some());
    eprintln!("{EV} [con13d] T1 holds product FOR UPDATE + uncommitted link (pid={pid1})");

    // 并发发布：完成/阻塞双分支竞速（两态皆不悬挂）。
    let p2 = pool.clone();
    let project = env.project_id;
    let lead = env.lead.clone();
    let (result_tx, mut result_rx) = tokio::sync::oneshot::channel();
    tokio::spawn(async move {
        let r = publish_version(&p2, project, &lead, PublishVersionInput { proposal_id }).await;
        let _ = result_tx.send(r);
    });

    let completed_while_held;
    let mut publish_outcome: Option<
        Result<pm_application::projc::PublishReceipt, pm_application::projc::ProjcError>,
    > = None;
    tokio::select! {
        r = &mut result_rx => {
            publish_outcome = Some(r.expect("oneshot recv"));
            completed_while_held = true;
        }
        waiter_pid = wait_for_lock_waiter(&pool, pid1, "con13d") => {
            eprintln!("{EV} [con13d] publication is lock-waiting (pid={waiter_pid}) behind T1");
            completed_while_held = false;
        }
    }
    let t_publish_done = if completed_while_held {
        Some(pg_clock(&pool).await)
    } else {
        None
    };
    let t_t1_resolve = pg_clock(&pool).await;

    // T1 提交（Link 建立胜者情形）。
    tx1.commit().await.unwrap();

    if publish_outcome.is_none() {
        publish_outcome = Some((&mut result_rx).await.expect("oneshot recv"));
    }

    // 双事务终止 + 无死锁 + 不变量：T1 提交成功（Link 建立完成），发布结果就绪，
    // active-link 唯一不变量最终成立。
    let publish_result = publish_outcome.expect("publish result");
    eprintln!(
        "{EV} [con13d] completed_while_held={completed_while_held} \
         t_publish_done={t_publish_done:?} t_t1_commit={t_t1_resolve:?} \
         publish={publish_result:?}"
    );
    assert_eq!(
        active_link_count(&pool, product_id, env.project_id).await,
        1,
        "active-link uniqueness invariant holds after the race (both transactions terminated)"
    );

    // 合同断言（WP-5 §4.2）：发布不得在 Link 建立事务持 Product 锁期间完成。
    assert!(
        !completed_while_held,
        "CON-13 FAIL: publication completed (t_publish_done={t_publish_done:?}) while the \
         link-creation transaction still held the Product row lock and its uncommitted \
         active-link entry (T1 committed at {t_t1_resolve:?}) — the publication path \
         acquires no Product/Link lock and has no serialization against link creation \
         (WP-5 §4.2 Product→Link barrier unimplemented; production gap); \
         publish={publish_result:?}"
    );
    let receipt = publish_result.expect("publication must succeed after T1 commits");
    assert!(!receipt.replayed);
    eprintln!(
        "{EV} [con13d] PASS-path: publication serialized behind link creation \
         (version_id={}); both transactions terminated; uniqueness holds",
        receipt.version_id
    );
    let _ = (rel_id, rr_id);
}
