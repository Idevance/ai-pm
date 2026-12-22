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
    load_subject_cognition, read_digest_view, write_digest_bump_tx,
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
use sqlx::PgPool;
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
    model: &StubRefreshModel,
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
