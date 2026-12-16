//! WP-6 Batch A · PUB-12 / PUB-13 动态 PostgreSQL 验收验证（合同目标测试）。
//!
//! 合同真源（dev-ai-om，Owner-approved 2026-12-16）：
//! - WP-6 §9 PUB-12：`confirmed_at` 须在全部必需锁与最终端点/哈希校验之后以
//!   PostgreSQL `clock_timestamp()` 捕获（强锁等待后须反映等待后墙钟，而非
//!   事务起点 `now()`/`CURRENT_TIMESTAMP`；不得弱化为纯时序断言）；
//! - WP-6 §9 PUB-13 + DEC-3：completed 同指纹发布幂等重放返回原始 committed
//!   receipt——其后 Link 撤回 / Product 生命周期变化均不重查当前资格、不建新
//!   assertion；新/非 completed 操作仍须检查当前资格（撤回 Link → 拒绝；
//!   异指纹不得误复用原 receipt）。
//!
//! 基线实现事实（ai-pm@f040e941，动态证实目标）：
//! - publish.rs `SELECT now()` 于授权/事务/advisory 锁**之前**捕获 `confirmed_at`
//!   （WP-7 §9 已静态确认的分歧；PUB-12 用例给出确定性动态证据）；
//! - 发布路径完全不含 Product/Link 行锁与资格检查（WP-5 §4.2/§4.3 未实现）。
//!
//! 用例结果预期（诚实口径，证据=CI/本地日志）：
//! - PUB-12 → 预期 FAIL（生产差距证据；实现修正后转 PASS）；
//! - PUB-13 重放语义（receipt 复用、零新增版本/审计/outbox）→ 预期 PASS；
//! - PUB-13 新操作资格检查（撤回 Link 后新发布须拒绝）→ 预期 FAIL（生产差距）。
//!
//! 纪律：无 sleep 时序证明；屏障 = 有界轮询 pg_stat_activity 等待态；时钟统一
//! 读 PostgreSQL `clock_timestamp()`；失败路径无残留（sqlx::test 每用例独立库）。

#[path = "wp6_common/mod.rs"]
mod wp6_common;

use chrono::{DateTime, Utc};
use sqlx::PgPool;
use uuid::Uuid;

use pm_application::authz::CallerScope;
use pm_application::projc::{publish_version, PublishVersionInput};
use wp6_common::*;

// ── PUB-12 ──────────────────────────────────────────────────────────────────

/// PUB-12：强锁等待后 `confirmed_at` 必须反映等待后墙钟（`clock_timestamp()`），
/// 而非事务/授权起点 `now()`。
///
/// 确定性序列：
/// 1. 连接 A 开事务并取发布路径的**同一把** Project advisory 锁
///    （`hashtext('projc_publish:' || project_id)`，publish.rs 步骤①）；
/// 2. 发布（implements 提案）并发启动；屏障确认其已抵达 advisory 锁等待态
///    （pg_stat_activity wait_event_type='Lock'，有界轮询）；
/// 3. A 读取 `clock_timestamp()` 为 t_release，随后 COMMIT 放锁；
/// 4. 发布完成后读 `projc.cognition_version.confirmed_at`；
/// 5. 合同断言：`confirmed_at >= t_release`（锁等待不得回拨时间戳）。
///
/// 基线预期 FAIL：`confirmed_at` 取自放锁前的 `SELECT now()`（事务起点语义），
/// 确定性 < t_release——证明时间戳先于全部锁捕获（生产差距证据；WP-5 §4.5）。
#[sqlx::test(migrations = "../../migrations")]
async fn pub12_confirmed_at_reflects_post_lock_wait_clock_timestamp(pool: PgPool) {
    let env = seed_env(&pool, "pub12").await;
    let product_id = seed_normal_product(&pool, &env, "wp6-pub12-product").await;
    let _link_id = seed_active_link(&pool, &env, product_id).await;

    // approved implements 提案（先不发布）。
    let (obj_id, obj_rev) = seed_repository_module(&pool, &env, "pub12-feature").await;
    let (rel_id, rr_id) =
        seed_implements_draft(&pool, &env, obj_id, obj_rev, "pub12-feature").await;
    let proposal_id =
        approved_relationship_proposal(&pool, &env, rel_id, rr_id, "wp6 pub12 implements").await;

    // 与 publish.rs 步骤① 完全同源的 advisory 键。
    let advisory_key: i64 =
        sqlx::query_scalar("SELECT hashtext('projc_publish:' || $1::text)::bigint")
            .bind(env.project_id.to_string())
            .fetch_one(&pool)
            .await
            .unwrap();

    // 连接 A：持有发布 advisory 锁（未提交事务；pool.begin 独占一条连接）。
    let mut tx_a = pool.begin().await.unwrap();
    let pid_a = backend_pid(&mut tx_a).await;
    sqlx::query("SELECT pg_advisory_xact_lock($1)")
        .bind(advisory_key)
        .execute(&mut *tx_a)
        .await
        .unwrap();
    eprintln!("{EV} [pub12] advisory lock held: key={advisory_key} holder_pid={pid_a}");

    // 并发发布；屏障 = 观察到其处于 Lock 等待态（显式同步机制）。
    let p2 = pool.clone();
    let project = env.project_id;
    let lead = env.lead.clone();
    let publish_task = tokio::spawn(async move {
        publish_version(&p2, project, &lead, PublishVersionInput { proposal_id }).await
    });
    let waiter_pid = wait_for_lock_waiter(&pool, pid_a, "pub12").await;

    // 放锁前读等待后墙钟；随后放锁。
    let t_release = pg_clock(&pool).await;
    eprintln!("{EV} [pub12] t_release(clock_timestamp)={t_release:?} waiter_pid={waiter_pid}");
    tx_a.commit().await.unwrap();

    let receipt = publish_task
        .await
        .expect("publish task join")
        .expect("publish completes after lock release");
    eprintln!(
        "{EV} [pub12] publish done version_id={} version_no={} replayed={}",
        receipt.version_id, receipt.version_no, receipt.replayed
    );

    let (confirmed_at,): (DateTime<Utc>,) =
        sqlx::query_as("SELECT confirmed_at FROM projc.cognition_version WHERE id = $1")
            .bind(receipt.version_id)
            .fetch_one(&pool)
            .await
            .unwrap();
    let (db_now_after, db_clock_after): (DateTime<Utc>, DateTime<Utc>) =
        sqlx::query_as("SELECT now(), clock_timestamp()")
            .fetch_one(&pool)
            .await
            .unwrap();
    eprintln!(
        "{EV} [pub12] confirmed_at={confirmed_at:?} t_release={t_release:?} \
         db_now_after={db_now_after:?} db_clock_after={db_clock_after:?}"
    );

    // 合同断言（WP-5 §4.5）：confirmed_at 以 clock_timestamp() 于全部锁之后捕获
    // → 不得早于放锁时刻。基线 FAIL = 时间戳先于锁捕获（now() 事务起点语义）。
    assert!(
        confirmed_at >= t_release,
        "PUB-12 FAIL: confirmed_at ({confirmed_at:?}) predates lock release ({t_release:?}) — \
         the publication timestamp was captured BEFORE the advisory lock with now() \
         transaction-start semantics (crates/pm-application/src/projc/publish.rs reads \
         `SELECT now()` before authorization/transaction/locks; WP-5 §4.5 requires \
         clock_timestamp() after all required locks and final revalidation)"
    );
}

// ── PUB-13 ──────────────────────────────────────────────────────────────────

/// PUB-13 / DEC-3（第一半）：发布成功 → 撤回原 Link → 同提案同指纹重放 →
/// 返回原始 committed receipt；不建新 assertion/version membership/审计发布/outbox。
/// 基线预期 PASS：completed 短路重放路径已存在（write_operation completed →
/// 指纹一致 → 返回既有版本）。
#[sqlx::test(migrations = "../../migrations")]
async fn pub13_completed_replay_after_link_withdrawal_returns_original_receipt(pool: PgPool) {
    let env = seed_env(&pool, "pub13a").await;
    let product_id = seed_normal_product(&pool, &env, "wp6-pub13a-product").await;
    let link_id = seed_active_link(&pool, &env, product_id).await;
    let (proposal_id, version_id, version_no, _rel, _rr) =
        publish_one_implements(&pool, &env, "pub13a-feature").await;

    let versions_before = version_count(&pool, env.project_id).await;
    let audits_before = publish_audit_count(&pool, env.project_id).await;
    let outbox_before = publish_outbox_count(&pool, env.project_id).await;

    // 生产撤回路径：end_product_link（Link-only 事务）。
    pm_application::product::end_product_link(
        &pool,
        &env.lead,
        LEAD,
        link_id,
        CallerScope::TrustedHuman,
    )
    .await
    .expect("withdraw link fixture");
    let (withdrawn_at,): (Option<DateTime<Utc>>,) =
        sqlx::query_as("SELECT withdrawn_at FROM core.product_project_link WHERE id = $1")
            .bind(link_id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert!(
        withdrawn_at.is_some(),
        "fixture: link must be withdrawn after end_product_link"
    );

    // 同 completed 操作、同指纹 → 幂等重放（不重查当前资格）。
    let replay = publish_version(
        &pool,
        env.project_id,
        &env.lead,
        PublishVersionInput { proposal_id },
    )
    .await
    .expect("completed same-fingerprint replay must return the original receipt");

    assert!(
        replay.replayed,
        "PUB-13: completed same-fingerprint replay must be replayed=true"
    );
    assert_eq!(
        replay.version_id, version_id,
        "PUB-13: replay returns the original committed version"
    );
    assert_eq!(
        replay.version_no, version_no,
        "PUB-13: replay keeps original version_no"
    );

    let versions_after = version_count(&pool, env.project_id).await;
    let audits_after = publish_audit_count(&pool, env.project_id).await;
    let outbox_after = publish_outbox_count(&pool, env.project_id).await;
    assert_eq!(
        versions_after, versions_before,
        "PUB-13: no new version on replay"
    );
    assert_eq!(
        audits_after, audits_before,
        "PUB-13: no new publication audit on replay"
    );
    assert_eq!(
        outbox_after, outbox_before,
        "PUB-13: no new outbox event on replay"
    );
    eprintln!(
        "{EV} [pub13a] PASS: replay returned original receipt after link withdrawal; \
         versions={versions_after} audits={audits_after} outbox={outbox_after}"
    );
}

/// PUB-13 / DEC-3（生命周期变体）：发布成功 → Product suspend → 同提案同指纹重放
/// → 返回原始 receipt；不建新 assertion；历史 assertion 保持可读不变。
/// 基线预期 PASS（同上，completed 短路不重查资格）。
#[sqlx::test(migrations = "../../migrations")]
async fn pub13_completed_replay_after_product_lifecycle_change_returns_original_receipt(
    pool: PgPool,
) {
    let env = seed_env(&pool, "pub13b").await;
    let product_id = seed_normal_product(&pool, &env, "wp6-pub13b-product").await;
    let _link_id = seed_active_link(&pool, &env, product_id).await;
    let (proposal_id, version_id, _version_no, rel_id, rr_id) =
        publish_one_implements(&pool, &env, "pub13b-feature").await;

    let versions_before = version_count(&pool, env.project_id).await;
    let audits_before = publish_audit_count(&pool, env.project_id).await;
    let outbox_before = publish_outbox_count(&pool, env.project_id).await;

    // DEC-1 生命周期路径：normal → suspended（Product Owner 人类）。
    let profile = pm_application::product::set_product_lifecycle(
        &pool,
        &env.lead,
        LEAD,
        product_id,
        "suspend",
        CallerScope::TrustedHuman,
    )
    .await
    .expect("suspend product fixture");
    assert_eq!(profile.status, "suspended");

    let replay = publish_version(
        &pool,
        env.project_id,
        &env.lead,
        PublishVersionInput { proposal_id },
    )
    .await
    .expect("completed same-fingerprint replay must return the original receipt");
    assert!(
        replay.replayed,
        "PUB-13: lifecycle-changed replay must be replayed=true"
    );
    assert_eq!(
        replay.version_id, version_id,
        "PUB-13: replay returns original version"
    );

    // 历史 assertion（version_member 钉扎 + relationship revision）保持可读。
    let member_count: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM projc.version_member \
          WHERE project_id = $1 AND version_id = $2",
    )
    .bind(env.project_id)
    .bind(version_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert!(
        member_count >= 1,
        "historical version membership remains readable"
    );
    let rr: (Uuid, Uuid) =
        sqlx::query_as("SELECT relationship_id, id FROM projc.relationship_revision WHERE id = $1")
            .bind(rr_id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(
        rr.0, rel_id,
        "historical relationship revision remains readable"
    );

    let versions_after = version_count(&pool, env.project_id).await;
    let audits_after = publish_audit_count(&pool, env.project_id).await;
    let outbox_after = publish_outbox_count(&pool, env.project_id).await;
    assert_eq!(
        versions_after, versions_before,
        "PUB-13: no new version on replay"
    );
    assert_eq!(
        audits_after, audits_before,
        "PUB-13: no new publication audit on replay"
    );
    assert_eq!(
        outbox_after, outbox_before,
        "PUB-13: no new outbox event on replay"
    );
    eprintln!(
        "{EV} [pub13b] PASS: replay returned original receipt after product suspend; \
         versions={versions_after} audits={audits_after} outbox={outbox_after}"
    );
}

/// PUB-13 / DEC-3（第二半）+ PUB-13 追加项：**新**（非 completed、异指纹）操作
/// 在原 Link 已撤回后必须被拒绝（当前资格仍须检查），且不得误复用原 receipt。
///
/// 基线预期 FAIL（生产差距证据）：发布路径无 Product/Link 资格检查——撤回 Link
/// 后的新 implements 断言会成功发布并产生新版本。
#[sqlx::test(migrations = "../../migrations")]
async fn pub13_new_operation_against_withdrawn_link_is_rejected(pool: PgPool) {
    let env = seed_env(&pool, "pub13c").await;
    let product_id = seed_normal_product(&pool, &env, "wp6-pub13c-product").await;
    let link_id = seed_active_link(&pool, &env, product_id).await;
    let (_p1, original_version_id, _no1, _rel1, _rr1) =
        publish_one_implements(&pool, &env, "pub13c-first").await;

    // 撤回 Link。
    pm_application::product::end_product_link(
        &pool,
        &env.lead,
        LEAD,
        link_id,
        CallerScope::TrustedHuman,
    )
    .await
    .expect("withdraw link fixture");

    // 新操作：第二个 implements 断言（新对象/新关系/新提案 = 异指纹）。
    let versions_before_new = version_count(&pool, env.project_id).await;
    let (obj_id, obj_rev) = seed_repository_module(&pool, &env, "pub13c-second").await;
    let (rel_id, rr_id) =
        seed_implements_draft(&pool, &env, obj_id, obj_rev, "pub13c-second-feature").await;
    let proposal2 =
        approved_relationship_proposal(&pool, &env, rel_id, rr_id, "wp6 pub13c second").await;
    assert_ne!(
        proposal2, _p1,
        "fixture: second operation must carry a different proposal (different fingerprint)"
    );

    let result = publish_version(
        &pool,
        env.project_id,
        &env.lead,
        PublishVersionInput {
            proposal_id: proposal2,
        },
    )
    .await;

    // 合同（WP-5 §4.3 步骤4 / DEC-3 第二半）：撤回 Link 上的新操作必须拒绝
    // （association_changed 家族），不得返回原 receipt，不得产生新版本成员。
    match result {
        Err(err) => {
            eprintln!("{EV} [pub13c] PASS-path: new operation rejected with {err:?}");
        }
        Ok(receipt) => {
            eprintln!(
                "{EV} [pub13c] PUB-13 FAIL: new operation against withdrawn link PUBLISHED \
                 version_id={} replayed={} original_version_id={} — production publication \
                 path performs no Product/Link eligibility check (WP-5 §4.3 step 4 \
                 `withdrawn_at IS NULL` / DEC-1 `normal` checks unimplemented)",
                receipt.version_id, receipt.replayed, original_version_id
            );
            let versions_after_new = version_count(&pool, env.project_id).await;
            eprintln!(
                "{EV} [pub13c] versions before new op={versions_before_new} after={versions_after_new}"
            );
            panic!(
                "PUB-13 FAIL: a new (non-completed, different-fingerprint) publication \
                 against a withdrawn Product-Project link succeeded; the original receipt \
                 was not reused (different version_id), but current-eligibility rejection \
                 required by WP-5 §4.3 step 4 / DEC-3 is absent (production gap)"
            );
        }
    }
}
