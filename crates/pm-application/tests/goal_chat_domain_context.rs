//! Goal-chat Domain Context 服务层测试（DEV-TASK-119）。
//!
//! 覆盖（Owner 契约 14 条验收映射，服务层部分）：
//! - 解析器注册表：delivery 真实解析（requirement/work_package 真实权威版本）；
//!   kb/pc/projc 显式 unavailable（authoritative_source_not_connected，不伪造）；
//!   未注册 authority → unknown_domain_object_authority。
//! - 激活：幂等 upsert / deactivate 落显式 inactive 行（保留历史）。
//! - 认知信封 v2：非权威标记（验收 4）/ 默认摘要剥离 detail / 旧裸形状容错读取。
//! - CAS 并发围栏（验收 14 第二道）：版本被并发推进后 CAS 失败 →
//!   digest_superseded，原认知保留。
//! - 权限基线（验收 13）：跨租户统一 404。

use pm_application::bootstrap::{bootstrap_project, BootstrapRequest};
use pm_application::goal_chat::activation::{
    activate_domain_object, deactivate_domain_object, list_activations, ActivateDomainObjectRequest,
};
use pm_application::goal_chat::cognition::{
    build_envelope, load_subject_cognition, read_digest_view, write_digest_bump_tx,
    write_digest_cas_tx,
};
use pm_application::goal_chat::domain_object::{
    list_domain_objects, DomainObjectRef, ResolverRegistry,
};
use pm_application::goal_chat::{
    create_goal_chat, ActingPrincipal, CreateGoalChatRequest, GoalChatError, OwnerScope,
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
    sqlx::query("INSERT INTO core.principal (id, kind, display_name, is_active) VALUES ($1, 'human', 'domain-context-test', true)")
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

/// 种子一条真实 delivery.requirement（验收 1/2 的权威来源）。
async fn seed_requirement(pool: &PgPool, tenant_id: Uuid, project_id: Uuid) -> (Uuid, String) {
    let id = Uuid::new_v4();
    let code = format!("REQ-{}", id.simple());
    sqlx::query(
        "INSERT INTO delivery.requirement (id, tenant_id, project_id, code, title) \
         VALUES ($1, $2, $3, $4, '真实需求标题')",
    )
    .bind(id)
    .bind(tenant_id)
    .bind(project_id)
    .bind(&code)
    .execute(pool)
    .await
    .unwrap();
    (id, code)
}

fn ref_of(authority: &str, object_type: &str, object_id: &str) -> DomainObjectRef {
    DomainObjectRef {
        authority: authority.to_string(),
        object_type: object_type.to_string(),
        object_id: object_id.to_string(),
    }
}

// ───────────────────────────── 解析器注册表（验收 1/2）

#[sqlx::test(migrations = "../../migrations")]
async fn registry_resolves_delivery_and_reports_unavailable_cognition(pool: PgPool) {
    let (gc, _subject, acting) = fixture(&pool, "GC-DC-REG").await;
    let scope: (Option<Uuid>, Option<Uuid>) = sqlx::query_as(
        "SELECT owner_project_id, owner_product_id FROM goal_chat.goal_chat \
          WHERE tenant_id = $1 AND id = $2",
    )
    .bind(acting.tenant_id)
    .bind(gc)
    .fetch_one(&pool)
    .await
    .unwrap();
    let project_id = scope.0.unwrap();
    let (requirement_id, _code) = seed_requirement(&pool, acting.tenant_id, project_id).await;
    let registry = ResolverRegistry::alpha_default();

    // delivery.requirement：真实解析，权威版本 = row_revision（验收 2）。
    let resolved = registry
        .resolve(
            &pool,
            acting.tenant_id,
            &ref_of("delivery", "requirement", &requirement_id.to_string()),
        )
        .await
        .unwrap();
    assert_eq!(
        resolved.availability,
        pm_application::goal_chat::domain_object::Availability::Available
    );
    assert_eq!(resolved.title, "真实需求标题");
    assert_eq!(resolved.authority_version.as_deref(), Some("1"));
    assert_eq!(resolved.lifecycle_status.as_ref().unwrap().code, "active");
    assert!(resolved.last_updated_at.is_some());

    // delivery.work_package：真实解析（title=code，摘要不虚构）。
    let wp_id = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO delivery.work_package (id, tenant_id, project_id, code, doc_key) \
         VALUES ($1, $2, $3, 'WP-TEST', 'docs/wp.md')",
    )
    .bind(wp_id)
    .bind(acting.tenant_id)
    .bind(project_id)
    .execute(&pool)
    .await
    .unwrap();
    let resolved = registry
        .resolve(
            &pool,
            acting.tenant_id,
            &ref_of("delivery", "work_package", &wp_id.to_string()),
        )
        .await
        .unwrap();
    assert_eq!(resolved.title, "WP-TEST");
    assert_eq!(resolved.summary, None);

    // kb / pc / projc：权威源未接通 → 显式 unavailable，不伪造（契约 §2.2）。
    let resolved = registry
        .resolve(
            &pool,
            acting.tenant_id,
            &ref_of("kb", "document", &Uuid::new_v4().to_string()),
        )
        .await
        .unwrap();
    assert_eq!(
        resolved.availability,
        pm_application::goal_chat::domain_object::Availability::Unavailable
    );
    assert_eq!(
        resolved.unavailable_reason,
        Some("authoritative_source_not_connected")
    );
    assert!(resolved.authority_version.is_none());

    // 未注册 authority → 404 不猜测。
    let err = registry
        .resolve(&pool, acting.tenant_id, &ref_of("magic", "thing", "x"))
        .await
        .unwrap_err();
    assert!(matches!(
        err,
        GoalChatError::NotFound("unknown_domain_object_authority")
    ));
}

#[sqlx::test(migrations = "../../migrations")]
async fn ref_validation_rejects_malformed_shapes(pool: PgPool) {
    for (authority, object_type, object_id) in [
        ("KB", "document", "x"),  // 大写
        ("kb", "Do Cument", "x"), // 空格
        ("1kb", "doc", "x"),      // 数字开头
        ("kb", "doc", ""),        // 空 id
        ("kb", "doc", "a/b"),     // canonical 分隔符
    ] {
        let err = ref_of(authority, object_type, object_id)
            .validate()
            .unwrap_err();
        assert!(matches!(
            err,
            GoalChatError::Validation("invalid_domain_object_ref")
        ));
    }
    ref_of("kb", "doc", "x").validate().unwrap();
    let _ = pool; // 形状校验不触库；保持 sqlx::test 签名一致。
}

// ───────────────────────────── 激活（幂等 / 显式 inactive 行）

#[sqlx::test(migrations = "../../migrations")]
async fn activation_is_idempotent_and_deactivate_keeps_row(pool: PgPool) {
    let (gc, subject, acting) = fixture(&pool, "GC-DC-ACT").await;
    let body = || ActivateDomainObjectRequest {
        authority: "kb".to_string(),
        object_type: "document".to_string(),
        object_id: Uuid::new_v4().to_string(),
    };

    let first = activate_domain_object(&pool, &acting, gc, subject, body())
        .await
        .unwrap();
    assert_eq!(first.state, "active");
    let second = activate_domain_object(
        &pool,
        &acting,
        gc,
        subject,
        ActivateDomainObjectRequest {
            authority: first.r#ref.authority.clone(),
            object_type: first.r#ref.object_type.clone(),
            object_id: first.r#ref.object_id.clone(),
        },
    )
    .await
    .unwrap();
    assert_eq!(second.state, "active");

    let rows: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM goal_chat.subject_domain_object_activation \
          WHERE tenant_id = $1 AND goal_chat_id = $2 AND subject_id = $3",
    )
    .bind(acting.tenant_id)
    .bind(gc)
    .bind(subject)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(rows, 1, "重复激活只保留一行");

    let deactivated = deactivate_domain_object(
        &pool,
        &acting,
        gc,
        subject,
        ActivateDomainObjectRequest {
            authority: first.r#ref.authority.clone(),
            object_type: first.r#ref.object_type.clone(),
            object_id: first.r#ref.object_id.clone(),
        },
    )
    .await
    .unwrap();
    assert_eq!(deactivated.state, "inactive");
    let rows: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM goal_chat.subject_domain_object_activation \
          WHERE tenant_id = $1 AND goal_chat_id = $2 AND subject_id = $3",
    )
    .bind(acting.tenant_id)
    .bind(gc)
    .bind(subject)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(rows, 1, "deactivate 落显式 inactive 行（不删历史）");

    let snapshot = list_activations(&pool, &acting, gc, subject).await.unwrap();
    assert_eq!(snapshot.records.len(), 1);
    assert_eq!(snapshot.records[0].state, "inactive");
    assert_eq!(snapshot.integrity, "complete");
}

// ───────────────────────────── 列表（验收 1/12）

#[sqlx::test(migrations = "../../migrations")]
async fn list_domain_objects_resolves_activations_and_degrades(pool: PgPool) {
    let (gc, subject, acting) = fixture(&pool, "GC-DC-LIST").await;
    let scope: (Option<Uuid>, Option<Uuid>) = sqlx::query_as(
        "SELECT owner_project_id, owner_product_id FROM goal_chat.goal_chat \
          WHERE tenant_id = $1 AND id = $2",
    )
    .bind(acting.tenant_id)
    .bind(gc)
    .fetch_one(&pool)
    .await
    .unwrap();
    let (requirement_id, _) = seed_requirement(&pool, acting.tenant_id, scope.0.unwrap()).await;
    let registry = ResolverRegistry::alpha_default();

    // 空绑定 → 显式空态（验收 12：不自动生成对象）。
    let view = list_domain_objects(&pool, &acting, gc, subject, &registry)
        .await
        .unwrap();
    assert!(view.objects.is_empty());
    assert_eq!(view.integrity, "complete");

    // 激活 delivery（可解析）+ kb（未接通）→ 列表如实并列两种可用性。
    activate_domain_object(
        &pool,
        &acting,
        gc,
        subject,
        ActivateDomainObjectRequest {
            authority: "delivery".to_string(),
            object_type: "requirement".to_string(),
            object_id: requirement_id.to_string(),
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
            authority: "kb".to_string(),
            object_type: "document".to_string(),
            object_id: Uuid::new_v4().to_string(),
        },
    )
    .await
    .unwrap();

    let view = list_domain_objects(&pool, &acting, gc, subject, &registry)
        .await
        .unwrap();
    assert_eq!(view.objects.len(), 2);
    assert_eq!(
        view.integrity, "complete",
        "显式 unavailable 是成功解析，不是通道故障"
    );
    let available = view
        .objects
        .iter()
        .find(|o| o.r#ref.authority == "delivery")
        .unwrap();
    assert_eq!(available.title, "真实需求标题");
    let unavailable = view
        .objects
        .iter()
        .find(|o| o.r#ref.authority == "kb")
        .unwrap();
    assert_eq!(
        unavailable.availability,
        pm_application::goal_chat::domain_object::Availability::Unavailable
    );
    assert_eq!(
        unavailable.unavailable_reason,
        Some("authoritative_source_not_connected")
    );
}

// ───────────────────────────── 认知信封 v2（验收 4）

#[sqlx::test(migrations = "../../migrations")]
async fn digest_envelope_wraps_reads_and_degrades_legacy_shape(pool: PgPool) {
    let (gc, subject, acting) = fixture(&pool, "GC-DC-DIG").await;

    // 未写入过 → None。
    let cognition = load_subject_cognition(&pool, acting.tenant_id, gc, subject)
        .await
        .unwrap();
    assert!(cognition.raw.is_none());
    assert!(read_digest_view(&cognition, true).is_none());

    // LLM 内容 → 信封包装：authority 服务端注入，version 镜像注入。
    let content = serde_json::json!({
        "objects": [{"domain": "t", "key": "k1", "title": "T", "summary": "S", "detail": "完整", "authoritative": null}],
        "notes": "整体备注"
    });
    let mut tx = pool.begin().await.unwrap();
    write_digest_bump_tx(&mut tx, acting.tenant_id, gc, subject, &content)
        .await
        .unwrap();
    tx.commit().await.unwrap();

    let cognition = load_subject_cognition(&pool, acting.tenant_id, gc, subject)
        .await
        .unwrap();
    assert_eq!(cognition.version, 1);
    let view_full = read_digest_view(&cognition, true).unwrap();
    assert_eq!(view_full.authority, "non_authoritative_working_cognition");
    assert_eq!(view_full.version, 1);
    assert_eq!(view_full.source.as_deref(), Some("chat_finalize"));
    assert_eq!(view_full.objects[0]["detail"], "完整");
    assert_eq!(
        view_full.summary.as_deref(),
        Some("整体备注"),
        "summary 缺省回退 notes"
    );
    assert_eq!(
        view_full.objects[0]["authoritative"]["kind"],
        serde_json::Value::Null
    );

    // 默认摘要视图剥离 detail（契约 §4.1 默认摘要）。
    let view_summary = read_digest_view(&cognition, false).unwrap();
    assert!(view_summary.objects[0].get("detail").is_none());
    assert_eq!(view_summary.objects[0]["key"], "k1");

    // 旧裸形状（0077 时代）容错读取：authority 由读取端补默认标记。
    sqlx::query(
        "UPDATE goal_chat.subject SET cognition_digest = $4, cognition_digest_version = cognition_digest_version + 1 \
          WHERE tenant_id = $1 AND goal_chat_id = $2 AND id = $3",
    )
    .bind(acting.tenant_id)
    .bind(gc)
    .bind(subject)
    .bind(serde_json::json!({"objects": [], "notes": "legacy"}))
    .execute(&pool)
    .await
    .unwrap();
    let cognition = load_subject_cognition(&pool, acting.tenant_id, gc, subject)
        .await
        .unwrap();
    let view = read_digest_view(&cognition, false).unwrap();
    assert_eq!(view.authority, "non_authoritative_working_cognition");
    assert_eq!(view.notes.as_deref(), Some("legacy"));

    // build_envelope 不信 LLM 的权威性/版本声明。
    let envelope = build_envelope(
        &serde_json::json!({"authority": "authoritative", "version": 99, "objects": [], "notes": null}),
        "chat_finalize",
        None,
    );
    assert_eq!(envelope["authority"], "non_authoritative_working_cognition");
    assert!(
        envelope.get("version").is_none(),
        "version 由 UPDATE 语句原子注入"
    );
}

// ───────────────────────────── CAS 并发围栏（验收 14 第二道）

#[sqlx::test(migrations = "../../migrations")]
async fn digest_cas_write_conflict_preserves_newer_digest(pool: PgPool) {
    let (gc, subject, acting) = fixture(&pool, "GC-DC-CAS").await;
    let content_v1 = serde_json::json!({"objects": [{"domain": "t", "key": "v1", "title": "v1", "summary": "", "detail": "", "authoritative": null}], "notes": null});
    let content_v2 = serde_json::json!({"objects": [{"domain": "t", "key": "v2", "title": "v2", "summary": "", "detail": "", "authoritative": null}], "notes": null});
    let content_v3 = serde_json::json!({"objects": [{"domain": "t", "key": "v3", "title": "v3", "summary": "", "detail": "", "authoritative": null}], "notes": null});

    // v1 写入（chat_finalize 路径）。
    let mut tx = pool.begin().await.unwrap();
    write_digest_bump_tx(&mut tx, acting.tenant_id, gc, subject, &content_v1)
        .await
        .unwrap();
    tx.commit().await.unwrap();

    // 并发推进（模拟 finalize 在刷新进行中写入 v2）。
    let mut tx = pool.begin().await.unwrap();
    write_digest_bump_tx(&mut tx, acting.tenant_id, gc, subject, &content_v2)
        .await
        .unwrap();
    tx.commit().await.unwrap();

    // 刷新以过期版本 expected=1 写回 → Conflict，原认知（v2）保留。
    let refresh_id = Uuid::new_v4();
    let mut tx = pool.begin().await.unwrap();
    let err = write_digest_cas_tx(
        &mut tx,
        acting.tenant_id,
        gc,
        subject,
        refresh_id,
        &content_v3,
        1,
    )
    .await
    .unwrap_err();
    drop(tx);
    assert!(matches!(err, GoalChatError::Conflict("digest_superseded")));
    let cognition = load_subject_cognition(&pool, acting.tenant_id, gc, subject)
        .await
        .unwrap();
    assert_eq!(cognition.version, 2);
    assert_eq!(cognition.raw.as_ref().unwrap()["objects"][0]["key"], "v2");

    // 以当前版本 expected=2 写回 → 成功并 bump 到 3。
    let mut tx = pool.begin().await.unwrap();
    let new_version = write_digest_cas_tx(
        &mut tx,
        acting.tenant_id,
        gc,
        subject,
        refresh_id,
        &content_v3,
        2,
    )
    .await
    .unwrap();
    tx.commit().await.unwrap();
    assert_eq!(new_version, 3);
    let cognition = load_subject_cognition(&pool, acting.tenant_id, gc, subject)
        .await
        .unwrap();
    assert_eq!(cognition.version, 3);
    let view = read_digest_view(&cognition, true).unwrap();
    assert_eq!(view.source.as_deref(), Some("cognition_refresh"));
    assert_eq!(view.refresh_id, Some(refresh_id));
}

// ───────────────────────────── 权限基线（验收 13）

#[sqlx::test(migrations = "../../migrations")]
async fn cross_tenant_access_collapses_to_not_found(pool: PgPool) {
    let (gc, subject, _acting) = fixture(&pool, "GC-DC-AUTH").await;
    let other_tenant = ActingPrincipal {
        tenant_id: Uuid::new_v4(),
        principal_id: Uuid::new_v4(),
        auth_mode: "interactive",
    };
    let registry = ResolverRegistry::alpha_default();
    let err = list_domain_objects(&pool, &other_tenant, gc, subject, &registry)
        .await
        .unwrap_err();
    assert!(
        matches!(err, GoalChatError::NotFound(_)),
        "跨租户统一 404 不泄露"
    );
    let err = list_activations(&pool, &other_tenant, gc, subject)
        .await
        .unwrap_err();
    assert!(matches!(err, GoalChatError::NotFound(_)));
    let err = activate_domain_object(
        &pool,
        &other_tenant,
        gc,
        subject,
        ActivateDomainObjectRequest {
            authority: "kb".to_string(),
            object_type: "document".to_string(),
            object_id: "x".to_string(),
        },
    )
    .await
    .unwrap_err();
    assert!(matches!(err, GoalChatError::NotFound(_)));
}
