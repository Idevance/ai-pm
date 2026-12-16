//! WP-6 Batch B · CON-14 / CON-15 动态 PostgreSQL 验收验证（合同目标测试）。
//!
//! 合同真源（dev-ai-om，Owner-approved 2026-12-16）：
//! - WP-6 §10 CON-14 + DEC-1：Product 生命周期迁移与 ProjC 发布竞争时，Product
//!   行锁串行化最终资格判定；新断言仅 Product `normal` 可发布（suspended/
//!   resuming/archived 拒绝）；历史 assertion 在后续生命周期变化后保持不可变可读；
//! - WP-6 §10 CON-15 + DEC-2：提案草稿成员集编辑必须 preflight 候选 Product/Link
//!   IDs 并按 Product→Link 顺序先于提案 `FOR UPDATE` 加锁；发布在提案锁下重验
//!   成员集，集合变化 → 整体回滚/有界重试或稳定冲突；不得出现迟到乱序锁。
//!
//! 基线实现事实（ai-pm@f040e941）：
//! - `projc::publish_inner` 不加 Product/Link 行锁、无 `normal`/活跃性资格检查；
//! - `update_proposal_draft` 直接提案 `FOR UPDATE`，无任何 Product/Link preflight；
//! - 发布对提案哈希重算校验存在（审批锚点 vs 库内成员重算）→ 集合篡改检测原语
//!   已在位（CON-15 第 6 项「稳定冲突」的可测半边）。
//!
//! 用例结果预期（诚实口径）：
//! - con14 outcome1（发布先持 Product 锁）→ 预期 FAIL（发布路径无 Product 锁）；
//! - con14 outcome2（生命周期先行后发布须拒绝）→ 预期 FAIL（无资格检查）；
//! - con14 历史 assertion 不可变可读 → 预期 PASS（库层不可变触发器在位）；
//! - con15 编辑锁序 preflight → 预期 FAIL（编辑路径无 Product/Link preflight）；
//! - con15 成员集变化发布期检测 → 预期 PASS（哈希重算路径在位）。
//!
//! 纪律：无 sleep 时序证明；屏障 = 有界轮询 pg_stat_activity 等待态；无阻塞探测
//! 用 `FOR UPDATE NOWAIT`（立即成功/立即报错，确定性二值证据）；时钟统一
//! `clock_timestamp()`；`FOR UPDATE NOWAIT`/断言失败均不残留（独立测试库）。

#[path = "wp6_common/mod.rs"]
mod wp6_common;

use sqlx::PgPool;
use uuid::Uuid;

use pm_application::authz::CallerScope;
use pm_application::projc::{publish_version, ProposalMemberPin, PublishVersionInput};
use wp6_common::*;

// ── CON-14 ──────────────────────────────────────────────────────────────────

/// CON-14 outcome 1（合同目标）：发布先获 Product 行锁 → 生命周期迁移等待 →
/// 发布在 `normal` 下提交 → 生命周期随后进行。
///
/// 基线可测形式（确定性）：连接 A 持 Product 行 `FOR UPDATE`（模拟先行生命周期
/// 事务），并发发布必须**等 A 放锁才能完成**（发布须先锁 Product）。随后放锁、
/// 生命周期迁移照常执行。
///
/// 基线预期 FAIL：发布路径不触碰 Product 行——在 Product 行锁仍被持有时即完成
/// 发布（t_publish_done < t_lock_release，时间戳证据；无串行化）。
#[sqlx::test(migrations = "../../migrations")]
async fn con14_publication_must_serialize_behind_product_row_lock(pool: PgPool) {
    let env = seed_env(&pool, "con14a").await;
    let product_id = seed_normal_product(&pool, &env, "wp6-con14a-product").await;
    let _link_id = seed_active_link(&pool, &env, product_id).await;
    let (obj_id, obj_rev) = seed_repository_module(&pool, &env, "con14a-module").await;
    let (rel_id, rr_id) =
        seed_implements_draft(&pool, &env, obj_id, obj_rev, "con14a-feature").await;
    let proposal_id =
        approved_relationship_proposal(&pool, &env, rel_id, rr_id, "wp6 con14a").await;

    // 连接 A：持 Product 行锁（lifecycle 事务先行形态；未提交）。
    let mut tx_a = pool.begin().await.unwrap();
    let pid_a = backend_pid(&mut tx_a).await;
    let locked: Option<Uuid> =
        sqlx::query_scalar("SELECT id FROM core.product WHERE id = $1 FOR UPDATE")
            .bind(product_id)
            .fetch_optional(&mut *tx_a)
            .await
            .unwrap();
    assert_eq!(locked, Some(product_id), "fixture: product row locked by A");
    eprintln!("{EV} [con14a] product row lock held by tx A pid={pid_a}");

    // 并发发布：合同要求其阻塞于 Product 行锁直至 A 放锁。完成/阻塞双分支竞速：
    // 基线（无 Product 锁）→ 完成分支（时间戳证据 + 合同断言失败）；
    // 修正后 → 阻塞分支（屏障观察）→ 放锁 → 合同断言通过。两态皆不悬挂。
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
        waiter_pid = wait_for_lock_waiter(&pool, pid_a, "con14a") => {
            eprintln!("{EV} [con14a] publication is lock-waiting (pid={waiter_pid}) behind the Product row lock");
            completed_while_held = false;
        }
    }

    let t_publish_done = if completed_while_held {
        Some(pg_clock(&pool).await)
    } else {
        None
    };
    let t_lock_release = pg_clock(&pool).await;
    eprintln!(
        "{EV} [con14a] completed_while_held={completed_while_held} \
         t_publish_done={t_publish_done:?} t_lock_release={t_lock_release:?}"
    );
    tx_a.commit().await.unwrap();

    // 阻塞分支下此等待立返（放锁后发布完成）；完成分支下已在上方取得结果。
    if publish_outcome.is_none() {
        publish_outcome = Some((&mut result_rx).await.expect("oneshot recv"));
    }

    // 放锁后生命周期迁移照常进行（Product→行锁串行化点在 Product 侧正常工作）。
    let profile = pm_application::product::set_product_lifecycle(
        &pool,
        &env.lead,
        LEAD,
        product_id,
        "suspend",
        CallerScope::TrustedHuman,
    )
    .await
    .expect("lifecycle transition after lock release");
    assert_eq!(profile.status, "suspended");

    // 合同断言（WP-5 §4.2 步骤2 / CON-14）：发布不得在 Product 行锁被他人持有时
    // 完成。基线 FAIL = 发布未触碰 Product 行锁（t_publish_done < t_lock_release）。
    assert!(
        !completed_while_held,
        "CON-14 outcome1 FAIL: publication completed while the Product row lock was still \
         held by another transaction (t_publish_done={t_publish_done:?} < \
         t_lock_release={t_lock_release:?}) — the publication path acquires no Product row \
         lock and does not serialize eligibility against lifecycle transitions \
         (WP-5 §4.2 step 2 unimplemented; production gap); publish result: {publish_outcome:?}"
    );
    let receipt = publish_outcome
        .expect("publish result")
        .expect("publication must succeed after the Product lock is released");
    assert!(!receipt.replayed);
    eprintln!(
        "{EV} [con14a] PASS-path: publication serialized behind Product row lock \
         (version_id={}); lifecycle transition proceeded after release",
        receipt.version_id
    );
}

/// CON-14 outcome 2（合同目标）：生命周期迁移先行提交（Product 非 `normal`）→
/// 新 implements 断言发布必须被拒绝（DEC-1：仅 `normal` 可发布新断言）。
///
/// 基线预期 FAIL（生产差距证据）：无资格检查——suspended Product 上的新断言
/// 发布成功并产生新版本。
#[sqlx::test(migrations = "../../migrations")]
async fn con14_publication_rejects_new_assertion_when_product_not_normal(pool: PgPool) {
    let env = seed_env(&pool, "con14b").await;
    let product_id = seed_normal_product(&pool, &env, "wp6-con14b-product").await;
    let _link_id = seed_active_link(&pool, &env, product_id).await;
    // 首个断言在 normal 下发布（历史 assertion）。
    let (_p1, v1, _no1, _rel1, _rr1) = publish_one_implements(&pool, &env, "con14b-first").await;

    // 生命周期先行：normal → suspended。
    let profile = pm_application::product::set_product_lifecycle(
        &pool,
        &env.lead,
        LEAD,
        product_id,
        "suspend",
        CallerScope::TrustedHuman,
    )
    .await
    .expect("suspend product");
    assert_eq!(profile.status, "suspended");
    let status: String = sqlx::query_scalar("SELECT status FROM core.product WHERE id = $1")
        .bind(product_id)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(
        status, "suspended",
        "fixture: product suspended before new publication"
    );

    // 新（非 completed）操作：第二个 implements 断言。
    let (obj_id, obj_rev) = seed_repository_module(&pool, &env, "con14b-second").await;
    let (rel_id, rr_id) =
        seed_implements_draft(&pool, &env, obj_id, obj_rev, "con14b-second-feature").await;
    let proposal2 =
        approved_relationship_proposal(&pool, &env, rel_id, rr_id, "wp6 con14b second").await;

    let result = publish_version(
        &pool,
        env.project_id,
        &env.lead,
        PublishVersionInput {
            proposal_id: proposal2,
        },
    )
    .await;

    // 合同（DEC-1 / WP-5 §4.3 步骤4）：非 normal Product 上新断言必须拒绝。
    match result {
        Err(err) => {
            eprintln!("{EV} [con14b] PASS-path: publication rejected with {err:?}");
        }
        Ok(receipt) => {
            eprintln!(
                "{EV} [con14b] CON-14 outcome2 FAIL: new assertion PUBLISHED on suspended \
                 product (version_id={} replayed={} first_version_id={v1}) — DEC-1 \
                 `normal`-only eligibility is unimplemented (production gap)",
                receipt.version_id, receipt.replayed
            );
            panic!(
                "CON-14 outcome2 FAIL: a new implements assertion was published while the \
                 Product lifecycle was `suspended`; DEC-1 requires rejection \
                 (product_not_active/association_changed family) — production gap"
            );
        }
    }
}

/// CON-14 历史 assertion 面：发布成功 → Product suspend → 历史 version_member
/// 钉扎与 relationship_revision 保持可读；且库层不可变守卫拒绝 UPDATE/DELETE
/// （trg_projc_vm_immutable / trg_projc_cognition_version_immutable）。
/// 基线预期 PASS（不可变触发器与读面均存在）。
#[sqlx::test(migrations = "../../migrations")]
async fn con14_historical_assertion_immutable_and_readable_after_lifecycle_change(pool: PgPool) {
    let env = seed_env(&pool, "con14c").await;
    let product_id = seed_normal_product(&pool, &env, "wp6-con14c-product").await;
    let _link_id = seed_active_link(&pool, &env, product_id).await;
    let (_p, version_id, _no, rel_id, rr_id) =
        publish_one_implements(&pool, &env, "con14c-feature").await;

    let profile = pm_application::product::set_product_lifecycle(
        &pool,
        &env.lead,
        LEAD,
        product_id,
        "suspend",
        CallerScope::TrustedHuman,
    )
    .await
    .unwrap();
    assert_eq!(profile.status, "suspended");

    // 可读性：版本成员（含 implements 关系钉扎）与关系修订保持可读。
    let members: Vec<(Option<Uuid>, Option<Uuid>, Option<Uuid>)> = sqlx::query_as(
        "SELECT object_id, relationship_id, relationship_revision_id \
           FROM projc.version_member WHERE project_id = $1 AND version_id = $2",
    )
    .bind(env.project_id)
    .bind(version_id)
    .fetch_all(&pool)
    .await
    .unwrap();
    assert!(
        members
            .iter()
            .any(|(_, r, rr)| *r == Some(rel_id) && *rr == Some(rr_id)),
        "historical implements assertion membership remains readable: {members:?}"
    );
    let rr_row: (Uuid, i32) = sqlx::query_as(
        "SELECT relationship_id, revision_no FROM projc.relationship_revision WHERE id = $1",
    )
    .bind(rr_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(rr_row.0, rel_id);

    // 不可变性：库层守卫拒绝 UPDATE/DELETE（CON-14 历史 assertion 面的 DB 证据）。
    let upd =
        sqlx::query("UPDATE projc.version_member SET object_id = object_id WHERE version_id = $1")
            .bind(version_id)
            .execute(&pool)
            .await;
    assert!(
        upd.is_err(),
        "historical version_member must be UPDATE-guarded by trg_projc_vm_immutable"
    );
    let del = sqlx::query("DELETE FROM projc.version_member WHERE version_id = $1")
        .bind(version_id)
        .execute(&pool)
        .await;
    assert!(
        del.is_err(),
        "historical version_member must be DELETE-guarded by trg_projc_vm_immutable"
    );
    let upd_ver = sqlx::query(
        "UPDATE projc.cognition_version SET snapshot_hash = 'wp6-tampered' WHERE id = $1",
    )
    .bind(version_id)
    .execute(&pool)
    .await;
    assert!(
        upd_ver.is_err(),
        "published cognition_version anchor mutation must be rejected \
         (trg_projc_cognition_version_immutable / forbid_version_mutation)"
    );
    eprintln!(
        "{EV} [con14c] PASS: historical assertion readable after suspend; \
         version_member/cognition_version UPDATE+DELETE guards reject ({members:?} members)"
    );
}

// ── CON-15 ──────────────────────────────────────────────────────────────────

/// CON-15（合同目标）：草稿成员集编辑须 preflight 候选 Product/Link IDs 并按
/// Product→Link 顺序先于提案 `FOR UPDATE` 加锁（DEC-2）。
///
/// 确定性构造：连接 A 持提案行锁 → 编辑并发启动并阻塞于提案锁（屏障确认等待态）
/// → 在编辑仍被阻塞时以 `FOR UPDATE NOWAIT` 无阻塞探测 Product/Link 行：
/// 合同要求此刻编辑**已持有** Product/Link 行锁 → 探测必须立即失败；
/// 基线预期 FAIL：探测立即成功 = 编辑未 preflight 任何 Product/Link 锁
/// （`update_proposal_draft` 直接提案 `FOR UPDATE`，DEC-2 排序未实现）。
#[sqlx::test(migrations = "../../migrations")]
async fn con15_draft_edit_must_preflight_product_link_locks_before_proposal_lock(pool: PgPool) {
    let env = seed_env(&pool, "con15a").await;
    let product_id = seed_normal_product(&pool, &env, "wp6-con15a-product").await;
    let link_id = seed_active_link(&pool, &env, product_id).await;
    let (obj_id, obj_rev) = seed_repository_module(&pool, &env, "con15a-module").await;
    let (rel_id, rr_id) =
        seed_implements_draft(&pool, &env, obj_id, obj_rev, "con15a-feature").await;

    // 草稿提案（status=draft：update_proposal_draft 的唯一可编辑态）。
    let drafted = pm_application::projc::create_proposal(
        &pool,
        env.project_id,
        &env.lead,
        pm_application::projc::CreateProposalInput {
            title: "wp6 con15a".into(),
            rationale: "wp6".into(),
            origin_kind: "manual_input".into(),
            source_id: None,
            governance_level: None,
            risk_level: None,
            confidence: None,
            members: vec![ProposalMemberPin {
                change_kind: "create_relationship".into(),
                object_id: None,
                object_revision_id: None,
                relationship_id: Some(rel_id),
                relationship_revision_id: Some(rr_id),
            }],
        },
    )
    .await
    .unwrap();
    assert_eq!(drafted.status, "draft");

    // 连接 A：持提案行锁（未提交）。
    let mut tx_a = pool.begin().await.unwrap();
    let pid_a = backend_pid(&mut tx_a).await;
    let locked: Option<Uuid> =
        sqlx::query_scalar("SELECT id FROM projc.proposal WHERE id = $1 FOR UPDATE")
            .bind(drafted.proposal_id)
            .fetch_optional(&mut *tx_a)
            .await
            .unwrap();
    assert_eq!(locked, Some(drafted.proposal_id));
    eprintln!("{EV} [con15a] proposal row lock held by tx A pid={pid_a}");

    // 并发草稿编辑（合法成员集重写）：合同要求其先锁 Product→Link，再阻塞于提案锁。
    let p2 = pool.clone();
    let project = env.project_id;
    let lead = env.lead.clone();
    let proposal = drafted.proposal_id;
    let members = vec![ProposalMemberPin {
        change_kind: "create_relationship".into(),
        object_id: None,
        object_revision_id: None,
        relationship_id: Some(rel_id),
        relationship_revision_id: Some(rr_id),
    }];
    let edit_task = tokio::spawn(async move {
        pm_application::projc::update_proposal_draft(&p2, project, &lead, proposal, members).await
    });

    // 屏障：编辑已抵达提案锁等待态。
    let waiter_pid = wait_for_lock_waiter(&pool, pid_a, "con15a").await;
    dump_lock_waiters(&pool, "con15a").await;

    // 编辑仍被提案锁阻塞时，无阻塞探测 Product/Link 行锁占用情况。
    // 合同（DEC-2）：编辑此刻必须已持有二者行锁 → NOWAIT 探测必须立即报错。
    let mut tx_c = pool.begin().await.unwrap();
    sqlx::query("SET LOCAL lock_timeout = 0")
        .execute(&mut *tx_c)
        .await
        .unwrap();
    let probe_product = sqlx::query("SELECT id FROM core.product WHERE id = $1 FOR UPDATE NOWAIT")
        .bind(product_id)
        .fetch_optional(&mut *tx_c)
        .await;
    let probe_link =
        sqlx::query("SELECT id FROM core.product_project_link WHERE id = $1 FOR UPDATE NOWAIT")
            .bind(link_id)
            .fetch_optional(&mut *tx_c)
            .await;
    tx_c.rollback().await.unwrap();
    eprintln!(
        "{EV} [con15a] while editor pid={waiter_pid} waits on proposal lock: \
         product NOWAIT probe ok={} link NOWAIT probe ok={}",
        probe_product.is_ok(),
        probe_link.is_ok()
    );

    // 放锁 → 编辑完成（清理）。
    tx_a.commit().await.unwrap();
    let edit_outcome = edit_task.await.expect("edit task join");
    assert!(
        edit_outcome.is_ok(),
        "draft edit must succeed after proposal lock release: {edit_outcome:?}"
    );

    // 合同断言（DEC-2）：阻塞于提案锁的编辑必须已持有 Product/Link 行锁。
    assert!(
        probe_product.is_err() && probe_link.is_err(),
        "CON-15 FAIL: while the draft edit was blocked on the proposal row lock \
         (waiter pid={waiter_pid}), FOR UPDATE NOWAIT probes on both the Product row and \
         the Link row succeeded — `update_proposal_draft` performs NO Product/Link \
         preflight before the proposal lock (DEC-2 sorted Product→Link-before-proposal \
         ordering unimplemented; production gap)"
    );
}

/// CON-15 第 6 项 / PUB-10 同口径：approved 提案的成员集在审批后被改变 →
/// 发布必须以稳定冲突处置。动态实证（基线）：库层锚定约束触发器
/// `trg_projc_proposal_member_anchored` 直接拒绝 approved 提案的成员行
/// INSERT/UPDATE/DELETE（"members are anchored by proposal_content_hash"）——
/// 成员集在审批与发布之间**结构性不可变**，「集合变化」竞争在数据库层被阻断；
/// 服务层发布哈希重算（锚点比对）构成纵深防御。
/// 基线预期 PASS。
#[sqlx::test(migrations = "../../migrations")]
async fn con15_member_set_after_approval_is_anchored_at_db_level(pool: PgPool) {
    let env = seed_env(&pool, "con15b").await;
    let product_id = seed_normal_product(&pool, &env, "wp6-con15b-product").await;
    let _link_id = seed_active_link(&pool, &env, product_id).await;
    let (obj_id, obj_rev) = seed_repository_module(&pool, &env, "con15b-module").await;
    let (rel_id, rr_id) =
        seed_implements_draft(&pool, &env, obj_id, obj_rev, "con15b-feature").await;
    let proposal_id =
        approved_relationship_proposal(&pool, &env, rel_id, rr_id, "wp6 con15b").await;

    let tenant: Uuid = sqlx::query_scalar("SELECT tenant_id FROM core.project WHERE id = $1")
        .bind(env.project_id)
        .fetch_one(&pool)
        .await
        .unwrap();
    let (obj2_id, obj2_rev) = seed_repository_module(&pool, &env, "con15b-module-2").await;

    // INSERT：approved 提案追加成员行必须被锚定触发器拒绝。
    let ins = sqlx::query(
        "INSERT INTO projc.proposal_member \
         (tenant_id, project_id, proposal_id, change_kind, object_id, object_revision_id) \
         VALUES ($1, $2, $3, 'create_object', $4, $5)",
    )
    .bind(tenant)
    .bind(env.project_id)
    .bind(proposal_id)
    .bind(obj2_id)
    .bind(obj2_rev)
    .execute(&pool)
    .await;
    let ins_err = ins.expect_err(
        "approved proposal member INSERT must be rejected by trg_projc_proposal_member_anchored",
    );
    eprintln!("{EV} [con15b] INSERT rejected: {ins_err}");

    // UPDATE / DELETE：同样必须被拒绝。
    let upd = sqlx::query(
        "UPDATE projc.proposal_member SET change_kind = change_kind WHERE proposal_id = $1",
    )
    .bind(proposal_id)
    .execute(&pool)
    .await;
    let upd_err = upd.expect_err("approved proposal member UPDATE must be rejected");
    eprintln!("{EV} [con15b] UPDATE rejected: {upd_err}");
    let del = sqlx::query("DELETE FROM projc.proposal_member WHERE proposal_id = $1")
        .bind(proposal_id)
        .execute(&pool)
        .await;
    let del_err = del.expect_err("approved proposal member DELETE must be rejected");
    eprintln!("{EV} [con15b] DELETE rejected: {del_err}");

    // 成员集仍与审批锚点一致：发布照常成功（未被篡改）。
    let receipt = publish_version(
        &pool,
        env.project_id,
        &env.lead,
        PublishVersionInput { proposal_id },
    )
    .await
    .expect("untouched approved proposal must publish normally");
    assert!(!receipt.replayed);
    eprintln!(
        "{EV} [con15b] PASS: approved-proposal member set is DB-anchored \
         (INSERT/UPDATE/DELETE all rejected); publication proceeds for untouched set \
         (version_id={})",
        receipt.version_id
    );
    let _ = rr_id;
}
