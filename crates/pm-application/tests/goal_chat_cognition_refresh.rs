//! Goal-chat 工作认知刷新流程测试（DEV-TASK-119）。
//!
//! 覆盖（Owner 契约验收 5/6/7/8/9/10/11/14，stub 模型驱动全流程）：
//! - 刷新只更新当前 Subject（5）；Parent / 兄弟 Child 不被触碰（7/8）；
//! - 刷新不修改任何正式领域对象（6）；
//! - 版本无变化 change=none（9）/ 版本变化识别差异（10）；
//! - 比较失败（输出不可解析 / 模型失败）原认知不破坏（11）；
//! - 空对象集不自动生成（12）；
//! - 并发刷新：入口串行（部分唯一索引）+ CAS 旧不盖新（14）。

use pm_application::bootstrap::{bootstrap_project, BootstrapRequest};
use pm_application::goal_chat::activation::{activate_domain_object, ActivateDomainObjectRequest};
use pm_application::goal_chat::cognition::{
    is_digest_trusted, load_subject_cognition, read_digest_view, write_digest_bump_tx,
    DIGEST_CONTEXT_POLICY,
};
use pm_application::goal_chat::domain_object::ResolverRegistry;
use pm_application::goal_chat::orchestration::{ModelMeta, TeamReplyModel};
use pm_application::goal_chat::refresh::{
    claim_next_cognition_refresh, request_cognition_refresh, run_cognition_refresh,
};
use pm_application::goal_chat::{
    append_user_message, create_goal_chat, fork_subject, ActingPrincipal, AppendMessageRequest,
    CreateGoalChatRequest, ForkSubjectRequest, GoalChatError, OwnerScope,
};
use sqlx::{Acquire, PgPool};
use uuid::Uuid;

/// 项目 + 交互人类 principal + Project-scoped Goal-chat（含 Root Subject）。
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
    sqlx::query("INSERT INTO core.principal (id, kind, display_name, is_active) VALUES ($1, 'human', 'refresh-test', true)")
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

/// Parent → (ChildA, ChildB)：先在 Parent 追加一条用户消息作 fork 锚点。
async fn fork_two_children(
    pool: &PgPool,
    acting: &ActingPrincipal<'_>,
    gc: Uuid,
    parent: Uuid,
) -> (Uuid, Uuid) {
    let anchor = append_user_message(
        pool,
        acting,
        gc,
        AppendMessageRequest {
            subject_id: parent,
            client_submission_id: Uuid::new_v4(),
            content: "父主题讨论锚点".to_string(),
            metadata: serde_json::json!({}),
            attachments: serde_json::json!([]),
        },
    )
    .await
    .unwrap();
    let child_a = fork_subject(
        pool,
        acting,
        gc,
        ForkSubjectRequest {
            parent_subject_id: parent,
            fork_message_id: anchor.message.id,
            title: Some("ChildA".to_string()),
            description: None,
        },
    )
    .await
    .unwrap();
    let child_b = fork_subject(
        pool,
        acting,
        gc,
        ForkSubjectRequest {
            parent_subject_id: parent,
            fork_message_id: anchor.message.id,
            title: Some("ChildB".to_string()),
            description: None,
        },
    )
    .await
    .unwrap();
    (child_a.id, child_b.id)
}

/// 直接以 chat_finalize 路径种一份可辨识基线认知。
async fn seed_digest(pool: &PgPool, tenant_id: Uuid, gc: Uuid, subject: Uuid, key: &str) -> i64 {
    let content = serde_json::json!({
        "objects": [{"domain": "t", "key": key, "title": key, "summary": format!("{key} 摘要"), "detail": format!("{key} 完整内容"), "authoritative": null}],
        "notes": format!("{key} 备注")
    });
    let mut tx = pool.begin().await.unwrap();
    write_digest_bump_tx(&mut tx, tenant_id, gc, subject, &content)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    load_subject_cognition(pool, tenant_id, gc, subject)
        .await
        .unwrap()
        .version
}

/// 刷新 stub 模型：可配置输出（合法 JSON / 垃圾文本 / 模型失败）。
struct StubRefreshModel {
    response: Option<String>,
    failure: Option<pm_application::goal_chat::orchestration::ModelFailure>,
}

#[async_trait::async_trait]
impl TeamReplyModel for StubRefreshModel {
    async fn complete(
        &self,
        _turns: Vec<pm_application::goal_chat::orchestration::ModelTurn>,
        _timeout: std::time::Duration,
    ) -> Result<String, pm_application::goal_chat::orchestration::ModelFailure> {
        if let Some(f) = &self.failure {
            return Err(f.clone());
        }
        Ok(self.response.clone().unwrap_or_default())
    }
}

fn stub_meta() -> ModelMeta {
    ModelMeta {
        provider_name: "stub".to_string(),
        model_name: "stub-model".to_string(),
        timeout: std::time::Duration::from_secs(30),
    }
}

/// 捕获型 stub：委托 [`StubRefreshModel`] 并记录全部 turns 内容
///（P1 测试三：断言跨 Project 权威字段不进入 LLM payload）。
struct CapturingModel {
    inner: StubRefreshModel,
    captured: std::sync::Arc<std::sync::Mutex<Vec<String>>>,
}

#[async_trait::async_trait]
impl TeamReplyModel for CapturingModel {
    async fn complete(
        &self,
        turns: Vec<pm_application::goal_chat::orchestration::ModelTurn>,
        timeout: std::time::Duration,
    ) -> Result<String, pm_application::goal_chat::orchestration::ModelFailure> {
        self.captured
            .lock()
            .unwrap()
            .extend(turns.iter().map(|t| t.content.clone()));
        self.inner.complete(turns, timeout).await
    }
}

/// 合法刷新输出：重写 digest 并声明受影响项。
fn refresh_payload(keys: &[&str], affected: serde_json::Value) -> String {
    serde_json::json!({
        "digest_update": {
            "summary": "刷新后的整体摘要",
            "objects": keys.iter().map(|k| serde_json::json!({
                "domain": "t", "key": k, "title": k,
                "summary": format!("{k} 刷新摘要"), "detail": format!("{k} 刷新完整内容"), "authoritative": null
            })).collect::<Vec<_>>(),
            "notes": "刷新备注"
        },
        "affected": affected
    })
    .to_string()
}

/// 建单 → 认领 → 执行 的驱动助手（worker 装配的同款顺序）。
async fn drive_refresh(
    pool: &PgPool,
    acting: &ActingPrincipal<'_>,
    gc: Uuid,
    subject: Uuid,
    model: &dyn TeamReplyModel,
) -> Result<pm_application::goal_chat::refresh::RefreshOutcome, GoalChatError> {
    request_cognition_refresh(pool, acting, gc, subject).await?;
    let mut batch = claim_next_cognition_refresh(pool, "refresh-test", 8).await?;
    assert_eq!(batch.len(), 1, "本用例串行环境恰领一单");
    let claimed = batch.pop().unwrap();
    assert_eq!(claimed.subject_id, subject);
    let registry = ResolverRegistry::alpha_default();
    run_cognition_refresh(pool, &claimed, &stub_meta(), model, &registry).await
}

async fn refresh_record(
    pool: &PgPool,
    tenant_id: Uuid,
    gc: Uuid,
    subject: Uuid,
) -> (String, Option<String>, Option<serde_json::Value>) {
    let row: (String, Option<String>, Option<serde_json::Value>) = sqlx::query_as(
        "SELECT status, failure_code, compared_objects FROM goal_chat.cognition_refresh \
          WHERE tenant_id = $1 AND goal_chat_id = $2 AND subject_id = $3 \
          ORDER BY created_at DESC LIMIT 1",
    )
    .bind(tenant_id)
    .bind(gc)
    .bind(subject)
    .fetch_one(pool)
    .await
    .unwrap();
    row
}

// ───────────────────────────── 验收 5/7/8：隔离

#[sqlx::test(migrations = "../../migrations")]
async fn refresh_updates_only_current_subject(pool: PgPool) {
    let (gc, parent, acting) = fixture(&pool, "GC-CR-ISO").await;
    let (child_a, child_b) = fork_two_children(&pool, &acting, gc, parent).await;
    let parent_v = seed_digest(&pool, acting.tenant_id, gc, parent, "parent").await;
    let child_a_v = seed_digest(&pool, acting.tenant_id, gc, child_a, "childA").await;
    let child_b_v = seed_digest(&pool, acting.tenant_id, gc, child_b, "childB").await;

    let model = StubRefreshModel {
        response: Some(refresh_payload(
            &["childA-new"],
            serde_json::json!([{"ref": null, "digest_object_keys": ["childA"], "reason": "权威变化"}]),
        )),
        failure: None,
    };
    let outcome = drive_refresh(&pool, &acting, gc, child_a, &model)
        .await
        .unwrap();
    assert_eq!(
        outcome,
        pm_application::goal_chat::refresh::RefreshOutcome::Completed
    );

    // 当前 Subject 已更新（内容 + 版本 + 来源 + 回链）。
    let a = load_subject_cognition(&pool, acting.tenant_id, gc, child_a)
        .await
        .unwrap();
    assert_eq!(a.version, child_a_v + 1);
    let a_view = read_digest_view(&a, true).unwrap();
    assert_eq!(a_view.source.as_deref(), Some("cognition_refresh"));
    assert_eq!(a_view.objects[0]["key"], "childA-new");
    assert_eq!(a_view.summary.as_deref(), Some("刷新后的整体摘要"));

    // Parent / 兄弟 Child 的认知逐字节未动（验收 7/8）。
    let p = load_subject_cognition(&pool, acting.tenant_id, gc, parent)
        .await
        .unwrap();
    assert_eq!(p.version, parent_v);
    assert_eq!(p.raw.as_ref().unwrap()["objects"][0]["key"], "parent");
    let b = load_subject_cognition(&pool, acting.tenant_id, gc, child_b)
        .await
        .unwrap();
    assert_eq!(b.version, child_b_v);
    assert_eq!(b.raw.as_ref().unwrap()["objects"][0]["key"], "childB");

    // 刷新记录：before/after 版本 + affected。
    let (status, failure, _compared) = refresh_record(&pool, acting.tenant_id, gc, child_a).await;
    assert_eq!(status, "completed");
    assert!(failure.is_none());
    let after: Option<i64> = sqlx::query_scalar(
        "SELECT digest_version_after FROM goal_chat.cognition_refresh \
          WHERE tenant_id = $1 AND goal_chat_id = $2 AND subject_id = $3 \
          ORDER BY created_at DESC LIMIT 1",
    )
    .bind(acting.tenant_id)
    .bind(gc)
    .bind(child_a)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(after, Some(child_a_v + 1));
    let result: serde_json::Value = sqlx::query_scalar(
        "SELECT result FROM goal_chat.cognition_refresh \
          WHERE tenant_id = $1 AND goal_chat_id = $2 AND subject_id = $3 \
          ORDER BY created_at DESC LIMIT 1",
    )
    .bind(acting.tenant_id)
    .bind(gc)
    .bind(child_a)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(result["affected"][0]["digest_object_keys"][0], "childA");
}

// ───────────────────────────── 验收 6：正式对象不动

#[sqlx::test(migrations = "../../migrations")]
async fn refresh_does_not_modify_formal_domain_objects(pool: PgPool) {
    let (gc, subject, acting) = fixture(&pool, "GC-CR-FORMAL").await;
    seed_digest(&pool, acting.tenant_id, gc, subject, "base").await;
    // 权威对象（真实行）+ 激活。
    let req_id = Uuid::new_v4();
    let project_id: Uuid = sqlx::query_scalar(
        "SELECT owner_project_id FROM goal_chat.goal_chat WHERE tenant_id = $1 AND id = $2",
    )
    .bind(acting.tenant_id)
    .bind(gc)
    .fetch_one(&pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO delivery.requirement (id, tenant_id, project_id, code, title) \
         VALUES ($1, $2, $3, 'REQ-FORMAL', '正式需求')",
    )
    .bind(req_id)
    .bind(acting.tenant_id)
    .bind(project_id)
    .execute(&pool)
    .await
    .unwrap();
    let (row_revision_before, updated_before): (i64, chrono::DateTime<chrono::Utc>) = sqlx::query_as(
        "SELECT row_revision, updated_at FROM delivery.requirement WHERE tenant_id = $1 AND id = $2",
    )
    .bind(acting.tenant_id)
    .bind(req_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    activate_domain_object(
        &pool,
        &acting,
        gc,
        subject,
        ActivateDomainObjectRequest {
            authority: "delivery".to_string(),
            object_type: "requirement".to_string(),
            object_id: req_id.to_string(),
        },
    )
    .await
    .unwrap();

    let model = StubRefreshModel {
        response: Some(refresh_payload(&["base"], serde_json::json!([]))),
        failure: None,
    };
    let outcome = drive_refresh(&pool, &acting, gc, subject, &model)
        .await
        .unwrap();
    assert_eq!(
        outcome,
        pm_application::goal_chat::refresh::RefreshOutcome::Completed
    );

    let (row_revision_after, updated_after): (i64, chrono::DateTime<chrono::Utc>) = sqlx::query_as(
        "SELECT row_revision, updated_at FROM delivery.requirement WHERE tenant_id = $1 AND id = $2",
    )
    .bind(acting.tenant_id)
    .bind(req_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(
        row_revision_after, row_revision_before,
        "正式对象权威版本不被刷新修改"
    );
    assert_eq!(updated_after, updated_before);
    // 激活记录也不被刷新触碰。
    let rows: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM goal_chat.subject_domain_object_activation \
          WHERE tenant_id = $1 AND goal_chat_id = $2 AND subject_id = $3 AND state = 'active'",
    )
    .bind(acting.tenant_id)
    .bind(gc)
    .bind(subject)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(rows, 1);
}

// ───────────────────────────── 验收 9/10：版本比较

#[sqlx::test(migrations = "../../migrations")]
async fn refresh_compares_authority_versions(pool: PgPool) {
    let (gc, subject, acting) = fixture(&pool, "GC-CR-VER").await;
    seed_digest(&pool, acting.tenant_id, gc, subject, "base").await;
    let project_id: Uuid = sqlx::query_scalar(
        "SELECT owner_project_id FROM goal_chat.goal_chat WHERE tenant_id = $1 AND id = $2",
    )
    .bind(acting.tenant_id)
    .bind(gc)
    .fetch_one(&pool)
    .await
    .unwrap();
    let req_id = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO delivery.requirement (id, tenant_id, project_id, code, title) \
         VALUES ($1, $2, $3, 'REQ-VER', '版本比较需求')",
    )
    .bind(req_id)
    .bind(acting.tenant_id)
    .bind(project_id)
    .execute(&pool)
    .await
    .unwrap();
    activate_domain_object(
        &pool,
        &acting,
        gc,
        subject,
        ActivateDomainObjectRequest {
            authority: "delivery".to_string(),
            object_type: "requirement".to_string(),
            object_id: req_id.to_string(),
        },
    )
    .await
    .unwrap();
    let model = StubRefreshModel {
        response: Some(refresh_payload(&["base"], serde_json::json!([]))),
        failure: None,
    };

    // 第一次刷新：first_observation（无既往 completed 记录）。
    let outcome = drive_refresh(&pool, &acting, gc, subject, &model)
        .await
        .unwrap();
    assert_eq!(
        outcome,
        pm_application::goal_chat::refresh::RefreshOutcome::Completed
    );
    let (_, _, compared) = refresh_record(&pool, acting.tenant_id, gc, subject).await;
    assert_eq!(compared.as_ref().unwrap()[0]["change"], "first_observation");
    assert_eq!(compared.as_ref().unwrap()[0]["authority_version"], "1");
    assert!(compared.as_ref().unwrap()[0]["previous_authority_version"].is_null());

    // 权威版本推进（正式修订；row_revision 1→2）。
    sqlx::query(
        "UPDATE delivery.requirement SET row_revision = row_revision + 1, updated_at = now() \
          WHERE tenant_id = $1 AND id = $2",
    )
    .bind(acting.tenant_id)
    .bind(req_id)
    .execute(&pool)
    .await
    .unwrap();

    // 第二次刷新：changed + previous_authority_version（验收 10）。
    let outcome = drive_refresh(&pool, &acting, gc, subject, &model)
        .await
        .unwrap();
    assert_eq!(
        outcome,
        pm_application::goal_chat::refresh::RefreshOutcome::Completed
    );
    let (_, _, compared) = refresh_record(&pool, acting.tenant_id, gc, subject).await;
    assert_eq!(compared.as_ref().unwrap()[0]["change"], "changed");
    assert_eq!(compared.as_ref().unwrap()[0]["authority_version"], "2");
    assert_eq!(
        compared.as_ref().unwrap()[0]["previous_authority_version"],
        "1"
    );

    // 第三次刷新（版本未再变）：none（验收 9）。
    let outcome = drive_refresh(&pool, &acting, gc, subject, &model)
        .await
        .unwrap();
    assert_eq!(
        outcome,
        pm_application::goal_chat::refresh::RefreshOutcome::Completed
    );
    let (_, _, compared) = refresh_record(&pool, acting.tenant_id, gc, subject).await;
    assert_eq!(compared.as_ref().unwrap()[0]["change"], "none");
}

// ───────────────────────────── 验收 11：失败不破坏

#[sqlx::test(migrations = "../../migrations")]
async fn refresh_failure_preserves_existing_digest(pool: PgPool) {
    let (gc, subject, acting) = fixture(&pool, "GC-CR-FAIL").await;
    let before = load_subject_cognition(&pool, acting.tenant_id, gc, subject)
        .await
        .unwrap();
    let version_before = seed_digest(&pool, acting.tenant_id, gc, subject, "keep").await;
    assert_eq!(before.version + 1, version_before);

    // ① 模型输出不可解析 → failed，原认知保留。
    let model = StubRefreshModel {
        response: Some("这不是 JSON".to_string()),
        failure: None,
    };
    let outcome = drive_refresh(&pool, &acting, gc, subject, &model)
        .await
        .unwrap();
    assert_eq!(
        outcome,
        pm_application::goal_chat::refresh::RefreshOutcome::Failed
    );
    let (status, failure, compared) = refresh_record(&pool, acting.tenant_id, gc, subject).await;
    assert_eq!(status, "failed");
    assert_eq!(failure.as_deref(), Some("llm_output_unparseable"));
    assert!(compared.is_some(), "compared_objects 已定格（可追踪）");
    let after = load_subject_cognition(&pool, acting.tenant_id, gc, subject)
        .await
        .unwrap();
    assert_eq!(after.version, version_before);
    assert_eq!(after.raw.as_ref().unwrap()["objects"][0]["key"], "keep");

    // ② 缺 digest_update → failed。
    let model = StubRefreshModel {
        response: Some(serde_json::json!({"affected": []}).to_string()),
        failure: None,
    };
    let outcome = drive_refresh(&pool, &acting, gc, subject, &model)
        .await
        .unwrap();
    assert_eq!(
        outcome,
        pm_application::goal_chat::refresh::RefreshOutcome::Failed
    );
    let (status, failure, _) = refresh_record(&pool, acting.tenant_id, gc, subject).await;
    assert_eq!(status, "failed");
    assert_eq!(failure.as_deref(), Some("llm_output_missing_digest_update"));

    // ③ 模型瞬时失败 → failed（Alpha 无自动重试，重新触发 = 新单）。
    let model = StubRefreshModel {
        response: None,
        failure: Some(
            pm_application::goal_chat::orchestration::ModelFailure::Transient(
                "upstream 503".to_string(),
            ),
        ),
    };
    let outcome = drive_refresh(&pool, &acting, gc, subject, &model)
        .await
        .unwrap();
    assert_eq!(
        outcome,
        pm_application::goal_chat::refresh::RefreshOutcome::Failed
    );
    let (status, failure, _) = refresh_record(&pool, acting.tenant_id, gc, subject).await;
    assert_eq!(status, "failed");
    assert_eq!(failure.as_deref(), Some("model_unavailable"));

    let after = load_subject_cognition(&pool, acting.tenant_id, gc, subject)
        .await
        .unwrap();
    assert_eq!(after.version, version_before, "三次失败均不触碰原认知");
}

// ───────────────────────────── 验收 12：空对象集

#[sqlx::test(migrations = "../../migrations")]
async fn refresh_with_no_formal_objects_never_fabricates(pool: PgPool) {
    let (gc, subject, acting) = fixture(&pool, "GC-CR-EMPTY").await;
    seed_digest(&pool, acting.tenant_id, gc, subject, "solo").await;
    let model = StubRefreshModel {
        response: Some(refresh_payload(&["solo"], serde_json::json!([]))),
        failure: None,
    };
    let outcome = drive_refresh(&pool, &acting, gc, subject, &model)
        .await
        .unwrap();
    assert_eq!(
        outcome,
        pm_application::goal_chat::refresh::RefreshOutcome::Completed
    );
    let (_, _, compared) = refresh_record(&pool, acting.tenant_id, gc, subject).await;
    assert_eq!(compared.as_ref().unwrap().as_array().unwrap().len(), 0);
    // 列表仍为空：工作认知内容不产生正式对象（验收 12）。
    let registry = ResolverRegistry::alpha_default();
    let view = pm_application::goal_chat::domain_object::list_domain_objects(
        &pool, &acting, gc, subject, &registry,
    )
    .await
    .unwrap();
    assert!(view.objects.is_empty());
}

// ───────────────────────────── 验收 14：并发

#[sqlx::test(migrations = "../../migrations")]
async fn concurrent_refresh_serialized_and_superseded(pool: PgPool) {
    let (gc, subject, acting) = fixture(&pool, "GC-CR-CONC").await;
    let v1 = seed_digest(&pool, acting.tenant_id, gc, subject, "v1").await;

    // ① 入口串行：第二单在途冲突。
    request_cognition_refresh(&pool, &acting, gc, subject)
        .await
        .unwrap();
    let err = request_cognition_refresh(&pool, &acting, gc, subject)
        .await
        .unwrap_err();
    assert!(matches!(
        err,
        GoalChatError::Conflict("refresh_already_in_progress")
    ));

    // ② CAS：领取定格 before=v1 后，模拟并发 finalize 推进到 v2，刷新写回失败
    //   （digest_superseded），原认知（v2）保留——旧不盖新。
    let mut batch = claim_next_cognition_refresh(&pool, "refresh-test", 8)
        .await
        .unwrap();
    assert_eq!(batch.len(), 1);
    let claimed = batch.pop().unwrap();
    assert_eq!(claimed.digest_version_before, v1);

    let content_v2 = serde_json::json!({
        "objects": [{"domain": "t", "key": "v2-finalize", "title": "v2", "summary": "", "detail": "", "authoritative": null}],
        "notes": null
    });
    let mut tx = pool.begin().await.unwrap();
    write_digest_bump_tx(&mut tx, acting.tenant_id, gc, subject, &content_v2)
        .await
        .unwrap();
    tx.commit().await.unwrap();

    let model = StubRefreshModel {
        response: Some(refresh_payload(&["stale"], serde_json::json!([]))),
        failure: None,
    };
    let registry = ResolverRegistry::alpha_default();
    let outcome = run_cognition_refresh(&pool, &claimed, &stub_meta(), &model, &registry)
        .await
        .unwrap();
    assert_eq!(
        outcome,
        pm_application::goal_chat::refresh::RefreshOutcome::Failed
    );
    let (status, failure, _) = refresh_record(&pool, acting.tenant_id, gc, subject).await;
    assert_eq!(status, "failed");
    assert_eq!(failure.as_deref(), Some("digest_superseded"));
    let after = load_subject_cognition(&pool, acting.tenant_id, gc, subject)
        .await
        .unwrap();
    assert_eq!(after.version, v1 + 1);
    assert_eq!(
        after.raw.as_ref().unwrap()["objects"][0]["key"],
        "v2-finalize"
    );
}

// ───────────────────────────── 终态保护

#[sqlx::test(migrations = "../../migrations")]
async fn refresh_on_completed_goal_chat_fails_cleanly(pool: PgPool) {
    let (gc, subject, acting) = fixture(&pool, "GC-CR-TERM").await;
    seed_digest(&pool, acting.tenant_id, gc, subject, "term").await;
    sqlx::query(
        "UPDATE goal_chat.goal_chat SET status = 'completed', finished_at = now() \
          WHERE tenant_id = $1 AND id = $2",
    )
    .bind(acting.tenant_id)
    .bind(gc)
    .execute(&pool)
    .await
    .unwrap();
    // 建单在终态聚合上直接拒绝（fork_subject 同款 409 语义；不产生滞留单）。
    let err = request_cognition_refresh(&pool, &acting, gc, subject)
        .await
        .unwrap_err();
    assert!(matches!(
        err,
        GoalChatError::Conflict("goal_chat_not_active")
    ));
    let _ = subject;
}

// ───────────────────── 独立复核 R1：终态收敛与并发安全

/// 读刷新单的完整状态行（status, failure_code, finished_at, claim_generation,
/// lease_token_hash, lease_owner, lease_expires_at）。
type RefreshStateRow = (
    String,
    Option<String>,
    Option<chrono::DateTime<chrono::Utc>>,
    i64,
    Option<Vec<u8>>,
    Option<String>,
    Option<chrono::DateTime<chrono::Utc>>,
);

async fn refresh_state(pool: &PgPool, tenant_id: Uuid, gc: Uuid, subject: Uuid) -> RefreshStateRow {
    sqlx::query_as(
        "SELECT status, failure_code, finished_at, claim_generation, lease_token_hash, \
                lease_owner, lease_expires_at \
           FROM goal_chat.cognition_refresh \
          WHERE tenant_id = $1 AND goal_chat_id = $2 AND subject_id = $3 \
          ORDER BY created_at DESC, id LIMIT 1",
    )
    .bind(tenant_id)
    .bind(gc)
    .bind(subject)
    .fetch_one(pool)
    .await
    .unwrap()
}

/// GoalChat 置为终态（completed）。
async fn terminalize_goal_chat(pool: &PgPool, tenant_id: Uuid, gc: Uuid) {
    sqlx::query(
        "UPDATE goal_chat.goal_chat SET status = 'completed', finished_at = now() \
          WHERE tenant_id = $1 AND id = $2",
    )
    .bind(tenant_id)
    .bind(gc)
    .execute(pool)
    .await
    .unwrap();
}

/// 测试 A：非 active GoalChat 的 queued 刷新任务被 claim 流程可靠终结。
///（真实链路：active 期建单 → 聚合终态 → worker claim → 收敛。）
#[sqlx::test(migrations = "../../migrations")]
async fn claim_terminalizes_queued_refresh_of_inactive_goal_chat(pool: PgPool) {
    let (gc, subject, acting) = fixture(&pool, "GC-R1-A").await;
    request_cognition_refresh(&pool, &acting, gc, subject)
        .await
        .unwrap();
    terminalize_goal_chat(&pool, acting.tenant_id, gc).await;

    let batch = claim_next_cognition_refresh(&pool, "r1-worker", 8)
        .await
        .unwrap();
    assert!(batch.is_empty(), "非 active 聚合不得授租约");

    let (status, failure, finished, generation, token_hash, owner, expires) =
        refresh_state(&pool, acting.tenant_id, gc, subject).await;
    assert_eq!(status, "failed");
    assert_eq!(failure.as_deref(), Some("goal_chat_not_active"));
    assert!(finished.is_some(), "finished_at 必落值");
    assert!(token_hash.is_none(), "lease_token_hash 清空");
    assert!(owner.is_none(), "lease_owner 清空");
    assert!(expires.is_none(), "lease_expires_at 清空");
    assert_eq!(generation, 0, "终态收敛不是领取：不 bump claim_generation");

    // 收敛后 worker 再扫描不再遇到该记录（不再滞留）。
    let again = claim_next_cognition_refresh(&pool, "r1-worker", 8)
        .await
        .unwrap();
    assert!(again.is_empty());
}

/// 测试 B：running 记录（其他 worker 已领取）不得被本逻辑终结——租约字段与
/// claim_generation 保持不变。
#[sqlx::test(migrations = "../../migrations")]
async fn claim_never_overwrites_running_refresh_of_inactive_goal_chat(pool: PgPool) {
    let (gc, subject, acting) = fixture(&pool, "GC-R1-B").await;
    request_cognition_refresh(&pool, &acting, gc, subject)
        .await
        .unwrap();
    let mut batch = claim_next_cognition_refresh(&pool, "r1-worker-a", 8)
        .await
        .unwrap();
    assert_eq!(batch.len(), 1, "active 期正常领取");
    let claimed = batch.pop().unwrap();

    // 其他 worker 持租约期间聚合终态。
    terminalize_goal_chat(&pool, acting.tenant_id, gc).await;
    let before = refresh_state(&pool, acting.tenant_id, gc, subject).await;

    let batch = claim_next_cognition_refresh(&pool, "r1-worker-b", 8)
        .await
        .unwrap();
    assert!(batch.is_empty());

    let after = refresh_state(&pool, acting.tenant_id, gc, subject).await;
    assert_eq!(after.0, "running", "running 不被改写为 failed");
    assert_eq!(after.1, None);
    assert_eq!(after.3, before.3, "claim_generation 不变");
    assert_eq!(after.4, before.4, "lease_token_hash 不变");
    assert_eq!(after.5, before.5, "lease_owner 不变");
    assert_eq!(after.6, before.6, "lease_expires_at 不变");
    let _ = claimed;
}

/// 测试 C：completed / failed 终态记录不得被重复改写。
#[sqlx::test(migrations = "../../migrations")]
async fn claim_never_touches_terminal_refresh_records(pool: PgPool) {
    let (gc, subject, acting) = fixture(&pool, "GC-R1-C").await;
    seed_digest(&pool, acting.tenant_id, gc, subject, "c").await;

    // ① completed 记录（真实完成一单）后聚合终态。
    let model = StubRefreshModel {
        response: Some(refresh_payload(&["c"], serde_json::json!([]))),
        failure: None,
    };
    drive_refresh(&pool, &acting, gc, subject, &model)
        .await
        .unwrap();
    terminalize_goal_chat(&pool, acting.tenant_id, gc).await;
    let completed_before = refresh_state(&pool, acting.tenant_id, gc, subject).await;
    claim_next_cognition_refresh(&pool, "r1-worker", 8)
        .await
        .unwrap();
    let completed_after = refresh_state(&pool, acting.tenant_id, gc, subject).await;
    assert_eq!(completed_after.0, "completed");
    assert_eq!(completed_after.1, None);
    assert_eq!(
        completed_after.2, completed_before.2,
        "finished_at 不被改写"
    );
    assert_eq!(completed_after.4, None);
    assert_eq!(completed_after.5, None);
    assert_eq!(completed_after.6, None);
}

/// 测试 C（续）：failed 记录同样不被改写（先经 goal_chat_not_active 收敛，
/// 再触发一次 claim——不得二次改写 finished_at/failure_code）。
#[sqlx::test(migrations = "../../migrations")]
async fn claim_never_rewrites_failed_refresh_records(pool: PgPool) {
    let (gc, subject, acting) = fixture(&pool, "GC-R1-C2").await;
    request_cognition_refresh(&pool, &acting, gc, subject)
        .await
        .unwrap();
    terminalize_goal_chat(&pool, acting.tenant_id, gc).await;
    let batch = claim_next_cognition_refresh(&pool, "r1-worker", 8)
        .await
        .unwrap();
    assert!(batch.is_empty());
    let failed_before = refresh_state(&pool, acting.tenant_id, gc, subject).await;
    assert_eq!(failed_before.0, "failed");

    // 再次 claim（无新单可领，但验证已终态记录零行不覆盖）。
    let batch = claim_next_cognition_refresh(&pool, "r1-worker", 8)
        .await
        .unwrap();
    assert!(batch.is_empty());
    let failed_after = refresh_state(&pool, acting.tenant_id, gc, subject).await;
    assert_eq!(failed_after, failed_before, "failed 记录逐字段不变");
}

/// 测试 D-1（事务内交错，观测同步屏障）：另一事务 T1 持有 GoalChat 行锁并把
/// 记录置 running（未提交）时，T2（claim）在 GoalChat 锁上排队；T1 提交后
/// T2 恢复，看到 running（租约未到期）→ 零行不覆盖。
///
/// 确定性证明机制（证据链：T1 持锁 → **T2 已被身份识别并处于该 SQL 的实际锁
/// 等待** → 内核报告 T1 是 T2 的阻塞者 → T1 提交 → T2 恢复 → 租约未覆盖）：
///
/// 1. **T2 身份识别**：T2 的 claim 跑在测试自建的**专用单连接 PgPool** 上，
///    连接串注入独占 `application_name='dev-task-119-r1-d1-t2-claim'`（连接级
///    startup 标识；该池仅本测试创建并随测试结束 drop，连接关闭不回池，不会
///    污染其他测试或会话）。主测试 pool 与其他任何会话都不携带该标识——
///    `pg_stat_activity.application_name` 命中即唯一确定 T2 backend，不依赖
///    `pid <> t1_pid` 推断。
/// 2. **屏障条件（全部成立才允许 T1 提交）**：`datname = current_database()
///    AND application_name = <T2 标识> AND state='active' AND
///    wait_event_type='Lock' AND t1_pid = ANY(pg_blocking_pids(pid))`。
/// 3. **二次取证**：观测命中后回读该会话 `query` 文本，断言其确为 claim 的
///    GoalChat `FOR UPDATE` 语句（排除「T2 在别处等锁」的误配）。
/// 4. `pg_stat_activity`/`pg_blocking_pids` 是内核上报，非 yield/sleep 时序
///    假设；观测循环仅在 await 点（sleep 轮询间隔）让出调度，使 T2 得以推进
///    到锁等待（sqlx::test 为 current-thread runtime）。sleep 不构成证明。
/// 5. **有界与失败语义**：500×20ms 轮询上限；超时断言失败（证明失败即测试
///    失败），绝不降级为直接提交 T1。
/// 6. 观测命中后提交 T1——提交必然发生在 T2 行锁等待期间；T2 恢复后的执行
///    全序由行锁保证。
#[sqlx::test(migrations = "../../migrations")]
async fn interleaved_claim_resumes_after_concurrent_state_change(pool: PgPool) {
    let (gc, subject, acting) = fixture(&pool, "GC-R1-D1").await;
    request_cognition_refresh(&pool, &acting, gc, subject)
        .await
        .unwrap();
    terminalize_goal_chat(&pool, acting.tenant_id, gc).await;

    // 事务 T1：持 GoalChat 行锁，模拟另一 worker 的 claim 已更新未提交；
    // 记录本事务 backend pid（屏障条件的阻塞者锚点）。
    let mut conn1 = pool.acquire().await.unwrap();
    let mut tx1 = conn1.begin().await.unwrap();
    let t1_pid: i32 = sqlx::query_scalar("SELECT pg_backend_pid()")
        .fetch_one(&mut *tx1)
        .await
        .unwrap();
    sqlx::query(
        "SELECT status FROM goal_chat.goal_chat WHERE tenant_id = $1 AND id = $2 FOR UPDATE",
    )
    .bind(acting.tenant_id)
    .bind(gc)
    .fetch_one(&mut *tx1)
    .await
    .unwrap();
    let other_token_hash: Vec<u8> = (0u8..32).collect();
    sqlx::query(
        "UPDATE goal_chat.cognition_refresh \
            SET status = 'running', claim_generation = claim_generation + 1, \
                lease_token_hash = $3, lease_owner = 'other-worker', \
                lease_expires_at = now() + make_interval(secs => 300), \
                digest_version_before = 0, updated_at = now() \
          WHERE tenant_id = $1 AND goal_chat_id = $2 AND status = 'queued'",
    )
    .bind(acting.tenant_id)
    .bind(gc)
    .bind(other_token_hash.clone())
    .execute(&mut *tx1)
    .await
    .unwrap();

    // T2（claim）：专用单连接池（独占 application_name 身份标识，测试私有，
    // 随 drop 关闭不回共享池——隔离要求）。spawn 后不提交 T1——先观测。
    const T2_APP_NAME: &str = "dev-task-119-r1-d1-t2-claim";
    let t2_opts = pool
        .connect_options()
        .as_ref()
        .clone()
        .application_name(T2_APP_NAME);
    let t2_pool = sqlx::postgres::PgPoolOptions::new()
        .max_connections(1)
        .connect_with(t2_opts)
        .await
        .unwrap();
    let claim_task_pool = t2_pool.clone();
    let claim_task = tokio::spawn(async move {
        claim_next_cognition_refresh(&claim_task_pool, "r1-worker-b", 8)
            .await
            .unwrap()
    });
    // 观测同步屏障（完整条件：T2 backend 已识别 + active + Lock 等待 + 阻塞者
    // = T1）。命中才允许 T1 提交。
    let mut t2_pid: Option<i32> = None;
    for _ in 0..500 {
        let hit: Option<i32> = sqlx::query_scalar(
            "SELECT pid FROM pg_stat_activity \
              WHERE datname = current_database() \
                AND application_name = $2 \
                AND state = 'active' \
                AND wait_event_type = 'Lock' \
                AND $1 = ANY(pg_blocking_pids(pid))",
        )
        .bind(t1_pid)
        .bind(T2_APP_NAME)
        .fetch_optional(&pool)
        .await
        .unwrap();
        if let Some(pid) = hit {
            t2_pid = Some(pid);
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    let t2_pid = t2_pid.unwrap_or_else(|| {
        panic!("T2 claim 未被观测到（application_name={T2_APP_NAME}）阻塞在 T1 的 GoalChat 行锁上——交错证明失败（提交时机未被同步条件约束）")
    });
    // 二次取证：被阻塞语句确为 claim 的 GoalChat FOR UPDATE（排除误配）。
    let t2_query: String = sqlx::query_scalar("SELECT query FROM pg_stat_activity WHERE pid = $1")
        .bind(t2_pid)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert!(
        t2_query.contains("goal_chat.goal_chat") && t2_query.contains("FOR UPDATE"),
        "T2 会话当前语句与预期不符，非 GoalChat 行锁等待：{t2_query}"
    );
    tx1.commit().await.unwrap();
    drop(conn1);

    let batch = claim_task.await.unwrap();
    assert!(batch.is_empty(), "T1 提交的 running 记录不得被领取或终结");
    let state = refresh_state(&pool, acting.tenant_id, gc, subject).await;
    assert_eq!(state.0, "running");
    assert_eq!(state.4, Some(other_token_hash), "租约字段保持 T1 写入值");
    assert_eq!(state.5.as_deref(), Some("other-worker"));
    // T2 专用池随作用域结束关闭（连接不回共享池，application_name 不外泄）。
    t2_pool.close().await;
}

/// 测试 D-2（claim 内收敛的幂等性）：同一 queued 单被连续两轮 claim——首轮
/// 完成收敛（failed/goal_chat_not_active），第二轮为幂等空扫，终态逐字段不变。
///（「收敛先于 claim」全序由 terminalize_before_claim_is_idempotent_under_lock_order
/// 以显式事务锁序覆盖。）
#[sqlx::test(migrations = "../../migrations")]
async fn claim_terminalization_is_idempotent_across_scans(pool: PgPool) {
    let (gc, subject, acting) = fixture(&pool, "GC-R1-D2").await;
    request_cognition_refresh(&pool, &acting, gc, subject)
        .await
        .unwrap();
    terminalize_goal_chat(&pool, acting.tenant_id, gc).await;

    assert!(claim_next_cognition_refresh(&pool, "r1-w1", 8)
        .await
        .unwrap()
        .is_empty());
    let s1 = refresh_state(&pool, acting.tenant_id, gc, subject).await;
    assert_eq!(s1.0, "failed");
    assert_eq!(s1.1.as_deref(), Some("goal_chat_not_active"));

    // 第二轮扫描：已终态记录零行不覆盖。
    assert!(claim_next_cognition_refresh(&pool, "r1-w2", 8)
        .await
        .unwrap()
        .is_empty());
    let s2 = refresh_state(&pool, acting.tenant_id, gc, subject).await;
    assert_eq!(s2, s1, "failed 记录逐字段不变");
}

/// 测试 D-2（续）：上述序 2 的 request 在非 active 聚合上应被拒绝，
/// 改用 active→终态翻转的真实链路重建 queued 单后验证「先收敛后 claim」全序。
#[sqlx::test(migrations = "../../migrations")]
async fn terminalize_before_claim_is_idempotent_under_lock_order(pool: PgPool) {
    let (gc, subject, acting) = fixture(&pool, "GC-R1-D3").await;
    request_cognition_refresh(&pool, &acting, gc, subject)
        .await
        .unwrap();
    terminalize_goal_chat(&pool, acting.tenant_id, gc).await;

    // 持锁事务内做与 claim 相同锁序的收敛（GoalChat FOR UPDATE → 条件 UPDATE），
    // 提交后 claim 再进入：GoalChat 锁串行，看到 failed → 零行。
    let mut conn1 = pool.acquire().await.unwrap();
    let mut tx1 = conn1.begin().await.unwrap();
    sqlx::query(
        "SELECT status FROM goal_chat.goal_chat WHERE tenant_id = $1 AND id = $2 FOR UPDATE",
    )
    .bind(acting.tenant_id)
    .bind(gc)
    .fetch_one(&mut *tx1)
    .await
    .unwrap();
    let n: i64 = sqlx::query_scalar(
        "WITH doomed AS ( \
             UPDATE goal_chat.cognition_refresh \
                SET status = 'failed', failure_code = 'goal_chat_not_active', \
                    finished_at = now(), updated_at = now(), \
                    lease_token_hash = NULL, lease_owner = NULL, lease_expires_at = NULL \
              WHERE tenant_id = $1 AND goal_chat_id = $2 AND status = 'queued' \
             RETURNING id ) \
         SELECT count(*) FROM doomed",
    )
    .bind(acting.tenant_id)
    .bind(gc)
    .fetch_one(&mut *tx1)
    .await
    .unwrap();
    assert_eq!(n, 1);
    tx1.commit().await.unwrap();
    drop(conn1);

    let batch = claim_next_cognition_refresh(&pool, "r1-worker", 8)
        .await
        .unwrap();
    assert!(batch.is_empty());
    let s = refresh_state(&pool, acting.tenant_id, gc, subject).await;
    assert_eq!(s.0, "failed");
    assert_eq!(s.1.as_deref(), Some("goal_chat_not_active"));
    assert!(s.2.is_some());
    assert_eq!(s.3, 0);
}

// ───────────────────── 独立复核 R1：OwnerScope 查询错误处理（refresh 装配路径）

use pm_application::goal_chat::refresh::{
    classify_refresh_owner_scope, resolve_refresh_owner_scope_or_fail, OwnerScopeOutcome,
};

/// 已领取单夹具：active 期建单并领取，返回 claimed。
async fn claimed_refresh(
    pool: &PgPool,
    acting: &ActingPrincipal<'_>,
    gc: Uuid,
    subject: Uuid,
) -> pm_application::goal_chat::refresh::ClaimedCognitionRefresh {
    request_cognition_refresh(pool, acting, gc, subject)
        .await
        .unwrap();
    let mut batch = claim_next_cognition_refresh(pool, "r1-scope-worker", 8)
        .await
        .unwrap();
    assert_eq!(batch.len(), 1);
    batch.pop().unwrap()
}

/// 真实无记录（分类层确定性覆盖）：以幻影 goal_chat id 等价模拟「查询成功但
/// 零行」→ Missing。FK（cognition_refresh.goal_chat_id）使真实已领取单的
/// GoalChat 行缺失不可达，故「Missing → fail 写入真实记录」的组合 e2e 不可
/// 构造；其写入环节由 fail_claimed 终态写回 e2e（见
/// fail_claimed_writes_traceable_failure_for_real_claim）分段证明，组合缺口如实
/// 登记于交付报告。
#[sqlx::test(migrations = "../../migrations")]
async fn owner_scope_missing_is_classified_and_resolves_to_none(pool: PgPool) {
    let (gc, subject, acting) = fixture(&pool, "GC-R1-OS1").await;
    let claimed = claimed_refresh(&pool, &acting, gc, subject).await;

    let phantom = pm_application::goal_chat::refresh::ClaimedCognitionRefresh {
        tenant_id: claimed.tenant_id,
        goal_chat_id: Uuid::new_v4(),
        refresh_id: claimed.refresh_id,
        subject_id: claimed.subject_id,
        claim_generation: claimed.claim_generation,
        lease_token: claimed.lease_token.clone(),
        lease_expires_at: claimed.lease_expires_at,
        digest_version_before: claimed.digest_version_before,
        attempt_count: claimed.attempt_count,
    };
    assert!(matches!(
        classify_refresh_owner_scope(&pool, &phantom).await,
        OwnerScopeOutcome::Missing
    ));
    // resolve 入口：Missing → None（内部对幻影 scope 的 fail 写零行、安全无副作用
    // ——等价于"记录已被其他事务处理，安全返回"）。
    assert!(resolve_refresh_owner_scope_or_fail(&pool, &phantom)
        .await
        .is_none());
    // 真实记录不受幻影解析影响：仍在 running，租约完好。
    let state = refresh_state(&pool, acting.tenant_id, gc, subject).await;
    assert_eq!(state.0, "running");
    assert!(state.4.is_some() && state.5.is_some() && state.6.is_some());
}

/// fail_claimed 终态写回 e2e（真实租约 fencing）：任意可追踪 failure_code
/// 落 failed + 清租约 + finished_at（worker 装配层 Missing/QueryFailed/模型
/// 解析失败共用的同一写回机制）。
#[sqlx::test(migrations = "../../migrations")]
async fn fail_claimed_writes_traceable_failure_for_real_claim(pool: PgPool) {
    let (gc, subject, acting) = fixture(&pool, "GC-R1-OS1B").await;
    let claimed = claimed_refresh(&pool, &acting, gc, subject).await;
    pm_application::goal_chat::refresh::fail_claimed_cognition_refresh(
        &pool,
        &claimed,
        "owner_scope_missing",
    )
    .await;
    let (status, failure, finished, _, token_hash, owner, expires) =
        refresh_state(&pool, acting.tenant_id, gc, subject).await;
    assert_eq!(status, "failed");
    assert_eq!(failure.as_deref(), Some("owner_scope_missing"));
    assert!(finished.is_some());
    assert!(token_hash.is_none() && owner.is_none() && expires.is_none());
}

/// 查询成功且 scope 有效：返回 scope，不做任何终态写（fail-closed 边界不松动）。
#[sqlx::test(migrations = "../../migrations")]
async fn owner_scope_present_passes_through_untouched(pool: PgPool) {
    let (gc, subject, acting) = fixture(&pool, "GC-R1-OS2").await;
    let claimed = claimed_refresh(&pool, &acting, gc, subject).await;
    let project_id: Uuid = sqlx::query_scalar(
        "SELECT owner_project_id FROM goal_chat.goal_chat WHERE tenant_id = $1 AND id = $2",
    )
    .bind(acting.tenant_id)
    .bind(gc)
    .fetch_one(&pool)
    .await
    .unwrap();
    match resolve_refresh_owner_scope_or_fail(&pool, &claimed).await {
        Some((p, product)) => {
            assert_eq!(p, Some(project_id));
            assert!(product.is_none());
        }
        None => panic!("有效 scope 不得进入终态失败"),
    }
    let state = refresh_state(&pool, acting.tenant_id, gc, subject).await;
    assert_eq!(
        state.0, "running",
        "scope 有效时记录保持 running 交由刷新执行"
    );
}

/// 查询失败分类：连接池关闭 → QueryFailed（纯分类层确定性覆盖；
/// e2e 限制见交付报告——DB 故障下 fail 写入同样无法落库，属基础设施边界）。
#[sqlx::test(migrations = "../../migrations")]
async fn owner_scope_query_failure_is_classified_not_silently_none(pool: PgPool) {
    let (gc, subject, acting) = fixture(&pool, "GC-R1-OS3").await;
    let claimed = claimed_refresh(&pool, &acting, gc, subject).await;
    let closed = pool.clone();
    closed.close().await;
    assert!(matches!(
        classify_refresh_owner_scope(&closed, &claimed).await,
        OwnerScopeOutcome::QueryFailed(_)
    ));
    let _ = (gc, subject, acting);
}

// ───────────────────── P1：刷新比较路径的 OwnerScope 归属边界

/// 测试三（P1）：跨 Project 对象作为激活引用时，刷新比较快照不含其任何权威
/// 字段，LLM payload（捕获型 stub 记录的全部 turns）同样不含——列表/详情/
/// 刷新共享同一 scope-aware 解析 choke point 的刷新面证明。
#[sqlx::test(migrations = "../../migrations")]
async fn cross_project_object_never_leaks_into_refresh_payload(pool: PgPool) {
    // 同租户双 Project：GoalChat 挂 Project A；A/B 各一条可辨识 requirement。
    let boot_a = bootstrap_project(
        &pool,
        BootstrapRequest {
            project_code: "GC-P1-CR-A".to_string(),
            project_name: "gc-p1-cr-a".to_string(),
            tenant_id: pm_domain::SYSTEM_TENANT,
            team_id: pm_domain::FIXTURE_TEAM,
        },
    )
    .await
    .unwrap();
    let boot_b = bootstrap_project(
        &pool,
        BootstrapRequest {
            project_code: "GC-P1-CR-B".to_string(),
            project_name: "gc-p1-cr-b".to_string(),
            tenant_id: pm_domain::SYSTEM_TENANT,
            team_id: pm_domain::FIXTURE_TEAM,
        },
    )
    .await
    .unwrap();
    let principal = Uuid::new_v4();
    sqlx::query("INSERT INTO core.principal (id, kind, display_name, is_active) VALUES ($1, 'human', 'p1-refresh-test', true)")
        .bind(principal)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO core.team_member (team_id, principal_id, tenant_id, role) VALUES ($1, $2, $3, 'member')")
        .bind(pm_domain::FIXTURE_TEAM)
        .bind(principal)
        .bind(pm_domain::SYSTEM_TENANT)
        .execute(&pool)
        .await
        .unwrap();
    let acting = ActingPrincipal {
        tenant_id: pm_domain::SYSTEM_TENANT,
        principal_id: principal,
        auth_mode: "interactive",
    };
    let gc_view = create_goal_chat(
        &pool,
        &acting,
        CreateGoalChatRequest {
            owner_scope: OwnerScope::Project(boot_a.project_id),
        },
    )
    .await
    .unwrap();
    let gc = gc_view.id;
    let subject = gc_view.current_subject_id;
    seed_digest(&pool, acting.tenant_id, gc, subject, "base").await;

    let req_a = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO delivery.requirement (id, tenant_id, project_id, code, title, row_revision) \
         VALUES ($1, $2, $3, $4, 'Project A 需求标题', 7)",
    )
    .bind(req_a)
    .bind(pm_domain::SYSTEM_TENANT)
    .bind(boot_a.project_id)
    .bind(format!("REQ-{}", req_a.simple()))
    .execute(&pool)
    .await
    .unwrap();
    let req_b = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO delivery.requirement (id, tenant_id, project_id, code, title, row_revision) \
         VALUES ($1, $2, $3, $4, 'Project B 需求标题', 42)",
    )
    .bind(req_b)
    .bind(pm_domain::SYSTEM_TENANT)
    .bind(boot_b.project_id)
    .bind(format!("REQ-{}", req_b.simple()))
    .execute(&pool)
    .await
    .unwrap();
    // 绑定是 Goal-chat 侧事实：A 与 B 的 ref 均可激活；边界在解析器。
    activate_domain_object(
        &pool,
        &acting,
        gc,
        subject,
        ActivateDomainObjectRequest {
            authority: "delivery".to_string(),
            object_type: "requirement".to_string(),
            object_id: req_a.to_string(),
        },
    )
    .await
    .unwrap();
    activate_domain_object(
        &pool,
        &acting,
        gc,
        subject,
        ActivateDomainObjectRequest {
            authority: "delivery".to_string(),
            object_type: "requirement".to_string(),
            object_id: req_b.to_string(),
        },
    )
    .await
    .unwrap();

    let captured = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let model = CapturingModel {
        inner: StubRefreshModel {
            response: Some(refresh_payload(&["base"], serde_json::json!([]))),
            failure: None,
        },
        captured: captured.clone(),
    };
    let outcome = drive_refresh(&pool, &acting, gc, subject, &model)
        .await
        .unwrap();
    assert_eq!(
        outcome,
        pm_application::goal_chat::refresh::RefreshOutcome::Completed
    );

    // 比较快照：B 引用 = ref 身份 + unavailable/not-found，无任何权威字段；
    // A 引用照常 first_observation + 真实版本。
    let (_, _, compared) = refresh_record(&pool, acting.tenant_id, gc, subject).await;
    let items = compared.as_ref().unwrap().as_array().unwrap();
    let a_entry = items
        .iter()
        .find(|i| i["ref"]["object_id"] == req_a.to_string())
        .unwrap();
    assert_eq!(a_entry["availability"], "available");
    assert_eq!(a_entry["authority_version"], "7");
    assert_eq!(a_entry["change"], "first_observation");
    let b_entry = items
        .iter()
        .find(|i| i["ref"]["object_id"] == req_b.to_string())
        .unwrap();
    assert_eq!(b_entry["availability"], "unavailable");
    assert_eq!(b_entry["authority_version"], serde_json::Value::Null);
    assert_eq!(
        b_entry["previous_authority_version"],
        serde_json::Value::Null
    );
    assert_eq!(b_entry["unavailable_reason"], "domain_object_not_found");
    assert!(b_entry.get("title").is_none(), "比较快照形状不含标题字段");
    let compared_json = compared.unwrap().to_string();
    // 标题是受控字符串（不含 UUID 十六进制撞车），子串检查安全；版本值不做
    // 子串检查（ref 的 UUID 十六进制可能合法含 "42" 等），以结构化断言为准。
    assert!(!compared_json.contains("Project B 需求标题"));

    // LLM payload：结构化解析 user turn 中嵌入的 JSON，逐字段断言 B 条目无任何
    // 权威字段；标题子串检查安全（受控字符串），版本值一律走结构化路径。
    let turns = captured.lock().unwrap().join("\n");
    assert!(
        !turns.contains("Project B 需求标题"),
        "B 标题进入 LLM payload"
    );
    assert!(
        !turns.contains("Project A 需求标题"),
        "任何对象标题都不进 payload"
    );
    let marker = "权威读取结果与当前工作认知如下（JSON）：";
    let payload_text = turns
        .split(marker)
        .nth(1)
        .expect("刷新 user turn 未包含 payload 标记");
    let payload_text = payload_text
        .strip_prefix("\n\n")
        .and_then(|rest| rest.split("\n\n请按系统提示输出 JSON。").next())
        .expect("payload 边界不完整");
    let payload: serde_json::Value =
        serde_json::from_str(payload_text.trim()).expect("payload JSON 可解析");
    let payload_items = payload["compared_objects"].as_array().unwrap();
    let payload_b = payload_items
        .iter()
        .find(|i| i["ref"]["object_id"] == req_b.to_string())
        .expect("payload 缺少 B 引用条目");
    assert_eq!(payload_b["availability"], "unavailable");
    assert_eq!(payload_b["authority_version"], serde_json::Value::Null);
    assert_eq!(
        payload_b["previous_authority_version"],
        serde_json::Value::Null
    );
    assert_eq!(payload_b["unavailable_reason"], "domain_object_not_found");
    assert!(payload_b.get("title").is_none(), "payload 形状不含标题字段");
    let payload_a = payload_items
        .iter()
        .find(|i| i["ref"]["object_id"] == req_a.to_string())
        .expect("payload 缺少 A 引用条目");
    assert_eq!(payload_a["authority_version"], "7");
    // ref 身份（用户提供的绑定事实）允许出现在 payload 中——这正是比对的输入。
    assert!(turns.contains(&req_b.to_string()));
}

// ───────────────────── R2：历史快照 previous_authority_version 泄漏修复

/// 测试（R2）：遗留快照中的越权版本号不得经新快照或 LLM payload 复现。
/// 场景（Owner R2 规范）：历史比较快照生成于越权读取时期，已含 Project B 的
/// authority_version=42；当前刷新在 Project A scope 下执行，B 解析为
/// unavailable——新快照必须清除 B 的历史版本；A 的正常对象版本比较
///（7→8，changed）不受影响。
#[sqlx::test(migrations = "../../migrations")]
async fn stale_leaked_previous_version_is_never_propagated(pool: PgPool) {
    // 双 Project + A 的 GoalChat + 双对象（A rev=7，B rev=42）。
    let boot_a = bootstrap_project(
        &pool,
        BootstrapRequest {
            project_code: "GC-R2-A".to_string(),
            project_name: "gc-r2-a".to_string(),
            tenant_id: pm_domain::SYSTEM_TENANT,
            team_id: pm_domain::FIXTURE_TEAM,
        },
    )
    .await
    .unwrap();
    let boot_b = bootstrap_project(
        &pool,
        BootstrapRequest {
            project_code: "GC-R2-B".to_string(),
            project_name: "gc-r2-b".to_string(),
            tenant_id: pm_domain::SYSTEM_TENANT,
            team_id: pm_domain::FIXTURE_TEAM,
        },
    )
    .await
    .unwrap();
    let principal = Uuid::new_v4();
    sqlx::query("INSERT INTO core.principal (id, kind, display_name, is_active) VALUES ($1, 'human', 'r2-test', true)")
        .bind(principal)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO core.team_member (team_id, principal_id, tenant_id, role) VALUES ($1, $2, $3, 'member')")
        .bind(pm_domain::FIXTURE_TEAM)
        .bind(principal)
        .bind(pm_domain::SYSTEM_TENANT)
        .execute(&pool)
        .await
        .unwrap();
    let acting = ActingPrincipal {
        tenant_id: pm_domain::SYSTEM_TENANT,
        principal_id: principal,
        auth_mode: "interactive",
    };
    let gc_view = create_goal_chat(
        &pool,
        &acting,
        CreateGoalChatRequest {
            owner_scope: OwnerScope::Project(boot_a.project_id),
        },
    )
    .await
    .unwrap();
    let gc = gc_view.id;
    let subject = gc_view.current_subject_id;
    seed_digest(&pool, acting.tenant_id, gc, subject, "base").await;

    let req_a = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO delivery.requirement (id, tenant_id, project_id, code, title, row_revision) \
         VALUES ($1, $2, $3, $4, 'Project A 需求标题', 7)",
    )
    .bind(req_a)
    .bind(pm_domain::SYSTEM_TENANT)
    .bind(boot_a.project_id)
    .bind(format!("REQ-{}", req_a.simple()))
    .execute(&pool)
    .await
    .unwrap();
    let req_b = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO delivery.requirement (id, tenant_id, project_id, code, title, row_revision) \
         VALUES ($1, $2, $3, $4, 'Project B 需求标题', 42)",
    )
    .bind(req_b)
    .bind(pm_domain::SYSTEM_TENANT)
    .bind(boot_b.project_id)
    .bind(format!("REQ-{}", req_b.simple()))
    .execute(&pool)
    .await
    .unwrap();

    // 遗留泄漏快照：直接注入一条 completed 刷新记录（模拟越权读取时期的产物），
    // compared_objects 同时含 B（leaked authority_version="42"）与 A（"7"）。
    let legacy_compared = serde_json::json!([
        {
            "ref": {"authority": "delivery", "object_type": "requirement", "object_id": req_b.to_string()},
            "canonical_ref": format!("delivery/requirement/{req_b}"),
            "authority_version": "42",
            "previous_authority_version": null,
            "availability": "available",
            "unavailable_reason": null,
            "change": "first_observation"
        },
        {
            "ref": {"authority": "delivery", "object_type": "requirement", "object_id": req_a.to_string()},
            "canonical_ref": format!("delivery/requirement/{req_a}"),
            "authority_version": "7",
            "previous_authority_version": null,
            "availability": "available",
            "unavailable_reason": null,
            "change": "first_observation"
        }
    ]);
    sqlx::query(
        "INSERT INTO goal_chat.cognition_refresh \
             (tenant_id, goal_chat_id, subject_id, status, digest_version_before, \
              digest_version_after, compared_objects, result, created_at, updated_at, finished_at) \
         VALUES ($1, $2, $3, 'completed', 1, 1, $4, '{\"affected\": []}', \
                 now() - interval '1 hour', now() - interval '1 hour', now() - interval '59 minutes')",
    )
    .bind(acting.tenant_id)
    .bind(gc)
    .bind(subject)
    .bind(legacy_compared)
    .execute(&pool)
    .await
    .unwrap();

    // 两个引用都处于激活态（绑定是 Goal-chat 侧事实；边界在解析器）。
    for (authority, object_type, object_id) in [
        ("delivery", "requirement", req_a.to_string()),
        ("delivery", "requirement", req_b.to_string()),
    ] {
        activate_domain_object(
            &pool,
            &acting,
            gc,
            subject,
            ActivateDomainObjectRequest {
                authority: authority.to_string(),
                object_type: object_type.to_string(),
                object_id,
            },
        )
        .await
        .unwrap();
    }
    // A 的权威版本正常推进（7→8）：验证正常对象的历史版本比较不被误伤。
    sqlx::query(
        "UPDATE delivery.requirement SET row_revision = 8, updated_at = now() \
          WHERE tenant_id = $1 AND id = $2",
    )
    .bind(pm_domain::SYSTEM_TENANT)
    .bind(req_a)
    .execute(&pool)
    .await
    .unwrap();

    let captured = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let model = CapturingModel {
        inner: StubRefreshModel {
            response: Some(refresh_payload(&["base"], serde_json::json!([]))),
            failure: None,
        },
        captured: captured.clone(),
    };
    let outcome = drive_refresh(&pool, &acting, gc, subject, &model)
        .await
        .unwrap();
    assert_eq!(
        outcome,
        pm_application::goal_chat::refresh::RefreshOutcome::Completed
    );

    // 新快照：B = unavailable + 历史版本清除（不得出现 "42"）；A = 正常比较
    //（changed，previous "7" → current "8"）。
    let (_, _, compared) = refresh_record(&pool, acting.tenant_id, gc, subject).await;
    let items = compared.as_ref().unwrap().as_array().unwrap();
    let b_entry = items
        .iter()
        .find(|i| i["ref"]["object_id"] == req_b.to_string())
        .unwrap();
    assert_eq!(b_entry["availability"], "unavailable");
    assert_eq!(b_entry["authority_version"], serde_json::Value::Null);
    assert_eq!(
        b_entry["previous_authority_version"],
        serde_json::Value::Null,
        "遗留越权版本 42 不得经 previous_authority_version 复现"
    );
    assert_eq!(b_entry["change"], "unavailable");
    assert_eq!(b_entry["unavailable_reason"], "domain_object_not_found");
    let a_entry = items
        .iter()
        .find(|i| i["ref"]["object_id"] == req_a.to_string())
        .unwrap();
    assert_eq!(a_entry["availability"], "available");
    assert_eq!(a_entry["authority_version"], "8");
    assert_eq!(a_entry["previous_authority_version"], "7");
    assert_eq!(a_entry["change"], "changed");
    let compared_json = compared.unwrap().to_string();
    assert!(
        !compared_json.contains("\"42\""),
        "新快照不得含遗留越权版本值: {compared_json}"
    );

    // LLM payload（结构化解析）：B 条目历史版本为 null，payload 无 "42" 字符串
    // 值；A 条目正常比较值在场。
    let turns = captured.lock().unwrap().join("\n");
    let marker = "权威读取结果与当前工作认知如下（JSON）：";
    let payload_text = turns
        .split(marker)
        .nth(1)
        .expect("刷新 user turn 未包含 payload 标记");
    let payload_text = payload_text
        .strip_prefix("\n\n")
        .and_then(|rest| rest.split("\n\n请按系统提示输出 JSON。").next())
        .expect("payload 边界不完整");
    let payload: serde_json::Value =
        serde_json::from_str(payload_text.trim()).expect("payload JSON 可解析");
    let payload_items = payload["compared_objects"].as_array().unwrap();
    let payload_b = payload_items
        .iter()
        .find(|i| i["ref"]["object_id"] == req_b.to_string())
        .expect("payload 缺少 B 引用条目");
    assert_eq!(payload_b["availability"], "unavailable");
    assert_eq!(payload_b["authority_version"], serde_json::Value::Null);
    assert_eq!(
        payload_b["previous_authority_version"],
        serde_json::Value::Null,
        "遗留越权版本不得进入 LLM payload"
    );
    let payload_a = payload_items
        .iter()
        .find(|i| i["ref"]["object_id"] == req_a.to_string())
        .expect("payload 缺少 A 引用条目");
    assert_eq!(payload_a["authority_version"], "8");
    assert_eq!(payload_a["previous_authority_version"], "7");
    assert!(
        !payload.to_string().contains("\"42\""),
        "LLM payload 不得含遗留越权版本值"
    );
}

// ───────────────────── P1-01（R3）：worker 比较路径的独立 Project 授权

/// 测试（P1-01/R3）：Product-scoped GoalChat 的刷新 worker 路径以刷新单创建者
/// 身份对每个关联 Project 独立执行服务端授权。Product member=true、link=true、
/// Project authorization=false → 比较快照与 LLM payload 均不含该 Project 的
/// 任何权威字段/版本；独立授权成立的 Project 正常比较（正向断言同在此）。
#[sqlx::test(migrations = "../../migrations")]
async fn product_scope_refresh_comparison_requires_project_authorization(pool: PgPool) {
    // Project A：FIXTURE_TEAM（创建者是成员 → 独立授权成立）；Project B：独立
    // Team（创建者不是成员 → Project authorization=false）。
    let boot_a = bootstrap_project(
        &pool,
        BootstrapRequest {
            project_code: "GC-R3-CR-A".to_string(),
            project_name: "gc-r3-cr-a".to_string(),
            tenant_id: pm_domain::SYSTEM_TENANT,
            team_id: pm_domain::FIXTURE_TEAM,
        },
    )
    .await
    .unwrap();
    let team_b: Uuid = sqlx::query_scalar(
        "INSERT INTO core.team (tenant_id, name) VALUES ($1, 'gc-r3-cr-team-b') RETURNING id",
    )
    .bind(pm_domain::SYSTEM_TENANT)
    .fetch_one(&pool)
    .await
    .unwrap();
    let boot_b = bootstrap_project(
        &pool,
        BootstrapRequest {
            project_code: "GC-R3-CR-B".to_string(),
            project_name: "gc-r3-cr-b".to_string(),
            tenant_id: pm_domain::SYSTEM_TENANT,
            team_id: team_b,
        },
    )
    .await
    .unwrap();

    let principal = Uuid::new_v4();
    sqlx::query("INSERT INTO core.principal (id, kind, display_name, is_active) VALUES ($1, 'human', 'r3-refresh-test', true)")
        .bind(principal)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO core.team_member (team_id, principal_id, tenant_id, role) VALUES ($1, $2, $3, 'member')")
        .bind(pm_domain::FIXTURE_TEAM)
        .bind(principal)
        .bind(pm_domain::SYSTEM_TENANT)
        .execute(&pool)
        .await
        .unwrap();
    let acting = ActingPrincipal {
        tenant_id: pm_domain::SYSTEM_TENANT,
        principal_id: principal,
        auth_mode: "interactive",
    };
    // Product + membership + 双 link（关系事实；授权在解析器）。
    let product_id = Uuid::new_v4();
    let product_key = product_id.simple().to_string()[..12].to_uppercase();
    sqlx::query(
        "INSERT INTO core.product (id, team_id, tenant_id, name, key, status) \
         VALUES ($1, $2, $3, 'r3-refresh-fixture', $4, 'normal')",
    )
    .bind(product_id)
    .bind(pm_domain::FIXTURE_TEAM)
    .bind(pm_domain::SYSTEM_TENANT)
    .bind(product_key)
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO core.product_member (product_id, principal_id, tenant_id, role) \
         VALUES ($1, $2, $3, 'member')",
    )
    .bind(product_id)
    .bind(principal)
    .bind(pm_domain::SYSTEM_TENANT)
    .execute(&pool)
    .await
    .unwrap();
    for project_id in [boot_a.project_id, boot_b.project_id] {
        sqlx::query(
            "INSERT INTO core.product_project_link (product_id, project_id, tenant_id) \
             VALUES ($1, $2, $3)",
        )
        .bind(product_id)
        .bind(project_id)
        .bind(pm_domain::SYSTEM_TENANT)
        .execute(&pool)
        .await
        .unwrap();
    }
    let gc_view = create_goal_chat(
        &pool,
        &acting,
        CreateGoalChatRequest {
            owner_scope: OwnerScope::Product(product_id),
        },
    )
    .await
    .unwrap();
    let gc = gc_view.id;
    let subject = gc_view.current_subject_id;
    seed_digest(&pool, acting.tenant_id, gc, subject, "base").await;

    let req_a = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO delivery.requirement (id, tenant_id, project_id, code, title, row_revision) \
         VALUES ($1, $2, $3, $4, 'Project A 需求标题', 7)",
    )
    .bind(req_a)
    .bind(pm_domain::SYSTEM_TENANT)
    .bind(boot_a.project_id)
    .bind(format!("REQ-{}", req_a.simple()))
    .execute(&pool)
    .await
    .unwrap();
    let req_b = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO delivery.requirement (id, tenant_id, project_id, code, title, row_revision) \
         VALUES ($1, $2, $3, $4, 'Project B 需求标题', 42)",
    )
    .bind(req_b)
    .bind(pm_domain::SYSTEM_TENANT)
    .bind(boot_b.project_id)
    .bind(format!("REQ-{}", req_b.simple()))
    .execute(&pool)
    .await
    .unwrap();
    for oid in [req_a.to_string(), req_b.to_string()] {
        activate_domain_object(
            &pool,
            &acting,
            gc,
            subject,
            ActivateDomainObjectRequest {
                authority: "delivery".to_string(),
                object_type: "requirement".to_string(),
                object_id: oid,
            },
        )
        .await
        .unwrap();
    }

    let captured = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let model = CapturingModel {
        inner: StubRefreshModel {
            response: Some(refresh_payload(&["base"], serde_json::json!([]))),
            failure: None,
        },
        captured: captured.clone(),
    };
    let outcome = drive_refresh(&pool, &acting, gc, subject, &model)
        .await
        .unwrap();
    assert_eq!(
        outcome,
        pm_application::goal_chat::refresh::RefreshOutcome::Completed
    );

    // 比较快照：A（独立授权成立）正常 first_observation + 真实版本；B（link=true
    // 但 Project authorization=false）= not-found 等价，无任何权威字段/版本。
    let (_, _, compared) = refresh_record(&pool, acting.tenant_id, gc, subject).await;
    let items = compared.as_ref().unwrap().as_array().unwrap();
    let a_entry = items
        .iter()
        .find(|i| i["ref"]["object_id"] == req_a.to_string())
        .unwrap();
    assert_eq!(a_entry["availability"], "available");
    assert_eq!(a_entry["authority_version"], "7");
    assert_eq!(a_entry["change"], "first_observation");
    let b_entry = items
        .iter()
        .find(|i| i["ref"]["object_id"] == req_b.to_string())
        .unwrap();
    assert_eq!(b_entry["availability"], "unavailable");
    assert_eq!(b_entry["authority_version"], serde_json::Value::Null);
    assert_eq!(
        b_entry["previous_authority_version"],
        serde_json::Value::Null
    );
    assert_eq!(b_entry["unavailable_reason"], "domain_object_not_found");
    let compared_json = compared.unwrap().to_string();
    assert!(
        !compared_json.contains("Project B 需求标题"),
        "比较快照泄露 B 标题: {compared_json}"
    );

    // LLM payload（捕获型 stub 记录的全部 turns，结构化解析）：B 条目无任何
    // 权威字段/版本；标题子串检查（受控字符串）；版本走结构化断言。
    let turns = captured.lock().unwrap().join("\n");
    assert!(
        !turns.contains("Project B 需求标题"),
        "B 标题进入 LLM payload"
    );
    let marker = "权威读取结果与当前工作认知如下（JSON）：";
    let payload_text = turns
        .split(marker)
        .nth(1)
        .expect("刷新 user turn 未包含 payload 标记");
    let payload_text = payload_text
        .strip_prefix("\n\n")
        .and_then(|rest| rest.split("\n\n请按系统提示输出 JSON。").next())
        .expect("payload 边界不完整");
    let payload: serde_json::Value =
        serde_json::from_str(payload_text.trim()).expect("payload JSON 可解析");
    let payload_items = payload["compared_objects"].as_array().unwrap();
    let payload_b = payload_items
        .iter()
        .find(|i| i["ref"]["object_id"] == req_b.to_string())
        .expect("payload 缺少 B 引用条目");
    assert_eq!(payload_b["availability"], "unavailable");
    assert_eq!(payload_b["authority_version"], serde_json::Value::Null);
    assert_eq!(
        payload_b["previous_authority_version"],
        serde_json::Value::Null
    );
    assert_eq!(payload_b["unavailable_reason"], "domain_object_not_found");
    let payload_a = payload_items
        .iter()
        .find(|i| i["ref"]["object_id"] == req_a.to_string())
        .expect("payload 缺少 A 引用条目");
    assert_eq!(payload_a["authority_version"], "7");
}

// ───────────────────── P1-02（R3）：legacy contaminated digest 隔离与重建

/// 以直接 SQL 种一份 **legacy（无信任标记）** 污染 digest：模拟旧版本在越权
/// 读取时期写入的持久化认知（含 Project B 的标题/详情/版本三类独特标记）。
async fn seed_legacy_contaminated_digest(
    pool: &PgPool,
    tenant_id: Uuid,
    gc: Uuid,
    subject: Uuid,
) -> (i64, serde_json::Value) {
    let legacy = serde_json::json!({
        "authority": "non_authoritative_working_cognition",
        "source": "cognition_refresh",
        "updated_at": "2026-12-01T00:00:00Z",
        "version": 1,
        "objects": [
            {
                "domain": "t",
                "key": "b-secret",
                "title": "PROJECT_B_SECRET_TITLE_MARKER",
                "summary": "PROJECT_B_SECRET_SUMMARY_MARKER",
                "detail": "PROJECT_B_SECRET_DETAIL_MARKER",
                "authoritative": null
            }
        ],
        "notes": "PROJECT_B_SECRET_VERSION_MARKER rev=42"
    });
    sqlx::query(
        "UPDATE goal_chat.subject \
            SET cognition_digest = $4, cognition_digest_version = cognition_digest_version + 1, \
                updated_at = now() \
          WHERE tenant_id = $1 AND goal_chat_id = $2 AND id = $3",
    )
    .bind(tenant_id)
    .bind(gc)
    .bind(subject)
    .bind(&legacy)
    .execute(pool)
    .await
    .unwrap();
    let version: i64 = sqlx::query_scalar(
        "SELECT cognition_digest_version FROM goal_chat.subject \
          WHERE tenant_id = $1 AND goal_chat_id = $2 AND id = $3",
    )
    .bind(tenant_id)
    .bind(gc)
    .bind(subject)
    .fetch_one(pool)
    .await
    .unwrap();
    (version, legacy)
}

/// 解析捕获 turns 中刷新 user turn 的完整 payload JSON（与实现侧 payload 形状
/// 耦合的标记字符串；P1-02 全量 payload 断言共用）。
fn extract_refresh_payload(turns: &str) -> serde_json::Value {
    let marker = "权威读取结果与当前工作认知如下（JSON）：";
    let payload_text = turns
        .split(marker)
        .nth(1)
        .expect("刷新 user turn 未包含 payload 标记");
    let payload_text = payload_text
        .strip_prefix("\n\n")
        .and_then(|rest| rest.split("\n\n请按系统提示输出 JSON。").next())
        .expect("payload 边界不完整");
    serde_json::from_str(payload_text.trim()).expect("payload JSON 可解析")
}

/// 测试（P1-01/R3）：legacy digest 隔离 fail-closed——历史持久化 digest 中的
/// Project B 三类独特标记（标题/详情/版本）不得出现在完整 LLM payload（捕获型
/// stub 记录的全部 turns）的任何位置；当前调用者无法访问 Project B（link 与
/// 绑定存在、独立授权失败），其权威字段也不进入比较快照；当前授权 scope 的
/// 正常内容照常比较；刷新成功后以授权 scope 数据重建 digest（携带信任标记）。
#[sqlx::test(migrations = "../../migrations")]
async fn legacy_contaminated_digest_never_reaches_llm_payload(pool: PgPool) {
    // Project A（FIXTURE_TEAM，调用者成员）挂 GoalChat；Project B（独立 team，
    // 调用者无权）含被历史污染引用的 requirement。
    let boot_a = bootstrap_project(
        &pool,
        BootstrapRequest {
            project_code: "GC-R3-LG-A".to_string(),
            project_name: "gc-r3-lg-a".to_string(),
            tenant_id: pm_domain::SYSTEM_TENANT,
            team_id: pm_domain::FIXTURE_TEAM,
        },
    )
    .await
    .unwrap();
    let team_b: Uuid = sqlx::query_scalar(
        "INSERT INTO core.team (tenant_id, name) VALUES ($1, 'gc-r3-lg-team-b') RETURNING id",
    )
    .bind(pm_domain::SYSTEM_TENANT)
    .fetch_one(&pool)
    .await
    .unwrap();
    let boot_b = bootstrap_project(
        &pool,
        BootstrapRequest {
            project_code: "GC-R3-LG-B".to_string(),
            project_name: "gc-r3-lg-b".to_string(),
            tenant_id: pm_domain::SYSTEM_TENANT,
            team_id: team_b,
        },
    )
    .await
    .unwrap();
    let principal = Uuid::new_v4();
    sqlx::query("INSERT INTO core.principal (id, kind, display_name, is_active) VALUES ($1, 'human', 'r3-legacy-test', true)")
        .bind(principal)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO core.team_member (team_id, principal_id, tenant_id, role) VALUES ($1, $2, $3, 'member')")
        .bind(pm_domain::FIXTURE_TEAM)
        .bind(principal)
        .bind(pm_domain::SYSTEM_TENANT)
        .execute(&pool)
        .await
        .unwrap();
    let acting = ActingPrincipal {
        tenant_id: pm_domain::SYSTEM_TENANT,
        principal_id: principal,
        auth_mode: "interactive",
    };
    let gc_view = create_goal_chat(
        &pool,
        &acting,
        CreateGoalChatRequest {
            owner_scope: OwnerScope::Project(boot_a.project_id),
        },
    )
    .await
    .unwrap();
    let gc = gc_view.id;
    let subject = gc_view.current_subject_id;

    // 当前授权 scope 的正常权威对象（A，rev=7）+ 当前调用者无法访问的 B 对象
    //（绑定存在 → 真实经过解析器拒绝路径）。
    let req_a = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO delivery.requirement (id, tenant_id, project_id, code, title, row_revision) \
         VALUES ($1, $2, $3, $4, 'Project A 需求标题', 7)",
    )
    .bind(req_a)
    .bind(pm_domain::SYSTEM_TENANT)
    .bind(boot_a.project_id)
    .bind(format!("REQ-{}", req_a.simple()))
    .execute(&pool)
    .await
    .unwrap();
    let req_b = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO delivery.requirement (id, tenant_id, project_id, code, title, row_revision) \
         VALUES ($1, $2, $3, $4, 'Project B 需求标题', 42)",
    )
    .bind(req_b)
    .bind(pm_domain::SYSTEM_TENANT)
    .bind(boot_b.project_id)
    .bind(format!("REQ-{}", req_b.simple()))
    .execute(&pool)
    .await
    .unwrap();
    for oid in [req_a.to_string(), req_b.to_string()] {
        activate_domain_object(
            &pool,
            &acting,
            gc,
            subject,
            ActivateDomainObjectRequest {
                authority: "delivery".to_string(),
                object_type: "requirement".to_string(),
                object_id: oid,
            },
        )
        .await
        .unwrap();
    }
    // 历史污染 digest（legacy：无 context_policy 信任标记）。
    let (version_before, legacy_raw) =
        seed_legacy_contaminated_digest(&pool, acting.tenant_id, gc, subject).await;
    assert!(!is_digest_trusted(&legacy_raw), "夹具本身必须为不可信形状");

    let captured = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let model = CapturingModel {
        inner: StubRefreshModel {
            response: Some(refresh_payload(
                &["rebuilt-from-authorized-scope"],
                serde_json::json!([]),
            )),
            failure: None,
        },
        captured: captured.clone(),
    };
    let outcome = drive_refresh(&pool, &acting, gc, subject, &model)
        .await
        .unwrap();
    assert_eq!(
        outcome,
        pm_application::goal_chat::refresh::RefreshOutcome::Completed
    );

    // 全量 LLM payload 断言：三类标记一律不出现（标题/详情/版本），隔离状态
    // 显式在 payload 中，current_digest 为 null。
    let turns = captured.lock().unwrap().join("\n");
    for marker in [
        "PROJECT_B_SECRET_TITLE_MARKER",
        "PROJECT_B_SECRET_DETAIL_MARKER",
        "PROJECT_B_SECRET_VERSION_MARKER",
        "PROJECT_B_SECRET_SUMMARY_MARKER",
        "Project B 需求标题",
    ] {
        assert!(
            !turns.contains(marker),
            "污染标记进入完整 LLM payload: {marker}"
        );
    }
    let payload = extract_refresh_payload(&turns);
    assert_eq!(
        payload["current_digest"],
        serde_json::Value::Null,
        "legacy digest 不得作为 current_digest 进入 payload"
    );
    assert_eq!(payload["current_digest_status"]["quarantined"], true);
    assert_eq!(
        payload["current_digest_status"]["reason"],
        "legacy_digest_unverified"
    );
    // 比较快照（payload 内）：A 正常 available；B（无权）not-found 等价。
    let payload_items = payload["compared_objects"].as_array().unwrap();
    let payload_a = payload_items
        .iter()
        .find(|i| i["ref"]["object_id"] == req_a.to_string())
        .expect("payload 缺少 A 引用条目");
    assert_eq!(payload_a["availability"], "available");
    assert_eq!(payload_a["authority_version"], "7");
    let payload_b = payload_items
        .iter()
        .find(|i| i["ref"]["object_id"] == req_b.to_string())
        .expect("payload 缺少 B 引用条目");
    assert_eq!(payload_b["availability"], "unavailable");
    assert_eq!(payload_b["authority_version"], serde_json::Value::Null);
    assert_eq!(payload_b["unavailable_reason"], "domain_object_not_found");

    // 重建路径：刷新成功后 digest 以授权 scope 数据重写并携带信任标记；
    // 重建内容不含任何污染标记。
    let after = load_subject_cognition(&pool, acting.tenant_id, gc, subject)
        .await
        .unwrap();
    assert_eq!(after.version, version_before + 1);
    let raw_after = after.raw.as_ref().unwrap();
    assert!(
        is_digest_trusted(raw_after),
        "重建 digest 必须携带上下文策略信任标记"
    );
    let raw_after_str = raw_after.to_string();
    assert_eq!(
        raw_after.get("context_policy").and_then(|v| v.as_str()),
        Some(DIGEST_CONTEXT_POLICY),
        "重建 digest 必须携带上下文策略信任标记"
    );
    for marker in [
        "PROJECT_B_SECRET_TITLE_MARKER",
        "PROJECT_B_SECRET_DETAIL_MARKER",
        "PROJECT_B_SECRET_VERSION_MARKER",
    ] {
        assert!(
            !raw_after_str.contains(marker),
            "重建 digest 不得复述污染标记: {marker}"
        );
    }
    assert_eq!(
        read_digest_view(&after, true).unwrap().objects[0]["key"],
        "rebuilt-from-authorized-scope"
    );
}

/// 测试（P1-02/R3）：当前授权 scope 的正常 digest（携带信任标记）仍全量进入
/// LLM payload（正常刷新行为不变；无 quarantine 状态标注）。
#[sqlx::test(migrations = "../../migrations")]
async fn trusted_current_scope_digest_still_reaches_llm_payload(pool: PgPool) {
    let (gc, subject, acting) = fixture(&pool, "GC-R3-TRUST").await;
    // seed_digest 经 chat_finalize 写入路径（携带服务端信任标记）。
    seed_digest(&pool, acting.tenant_id, gc, subject, "base").await;
    let current = load_subject_cognition(&pool, acting.tenant_id, gc, subject)
        .await
        .unwrap();
    assert!(is_digest_trusted(current.raw.as_ref().unwrap()));

    let captured = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let model = CapturingModel {
        inner: StubRefreshModel {
            response: Some(refresh_payload(&["base"], serde_json::json!([]))),
            failure: None,
        },
        captured: captured.clone(),
    };
    let outcome = drive_refresh(&pool, &acting, gc, subject, &model)
        .await
        .unwrap();
    assert_eq!(
        outcome,
        pm_application::goal_chat::refresh::RefreshOutcome::Completed
    );

    let turns = captured.lock().unwrap().join("\n");
    let payload = extract_refresh_payload(&turns);
    // 正常行为：完整历史 digest 仍作为 current_digest 进入 payload。
    assert_eq!(payload["current_digest"], *current.raw.as_ref().unwrap());
    assert!(
        turns.contains("base 备注"),
        "正常授权 scope 的 digest 内容应完整进入 LLM payload"
    );
    assert!(
        payload.get("current_digest_status").is_none(),
        "可信 digest 不得携带 quarantine 状态"
    );
}

/// 测试（P1-02/R3）：刷新失败（模型失败）时原始持久化 digest 逐字节保留
///（failure-preserves-original 对 legacy 隔离路径同样成立）。
#[sqlx::test(migrations = "../../migrations")]
async fn failed_refresh_preserves_legacy_digest_unchanged(pool: PgPool) {
    let (gc, subject, acting) = fixture(&pool, "GC-R3-FAIL").await;
    let (version_before, legacy_raw) =
        seed_legacy_contaminated_digest(&pool, acting.tenant_id, gc, subject).await;

    let model = StubRefreshModel {
        response: None,
        failure: Some(pm_application::goal_chat::orchestration::ModelFailure::Timeout),
    };
    let outcome = drive_refresh(&pool, &acting, gc, subject, &model)
        .await
        .unwrap();
    assert_eq!(
        outcome,
        pm_application::goal_chat::refresh::RefreshOutcome::Failed
    );
    let (status, failure, _) = refresh_record(&pool, acting.tenant_id, gc, subject).await;
    assert_eq!(status, "failed");
    assert_eq!(failure.as_deref(), Some("model_unavailable"));

    // 原始持久化 digest 逐字节保留（内容 + 版本）。
    let after = load_subject_cognition(&pool, acting.tenant_id, gc, subject)
        .await
        .unwrap();
    assert_eq!(after.version, version_before);
    assert_eq!(
        after.raw.as_ref().unwrap(),
        &legacy_raw,
        "刷新失败不得破坏原始持久化 digest"
    );
    assert!(!is_digest_trusted(after.raw.as_ref().unwrap()));
}
