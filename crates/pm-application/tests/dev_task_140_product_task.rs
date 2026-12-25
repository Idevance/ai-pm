//! DEV-TASK-140 Alpha 服务层测试：Task Owner XOR（TC-01）、Product-native
//! 生命周期（TC-02）、unbound 执行拒绝（TC-03）、执行绑定（TC-04）、
//! Product–Project link 撤回四行为（TC-05，V0.15 复审 m-01）、Owner/Assignee
//! 不混淆（TC-07）、exact-Revision Product Acceptance（TC-08）。
//!
//! 并发/投影/Evidence/REST 面见配套测试文件。

use pm_application::authz::{require_project_member, AuthzError, CallerScope};
use pm_application::bootstrap::{bootstrap_project, BootstrapRequest};
use pm_application::task_execution_binding::{bind_product_task_to_project, ExecutionBindingError};
use pm_application::task_products::{
    add_task_product, record_product_acceptance, ProductAcceptanceInput,
};
use pm_domain::{CommandError, SYSTEM_TENANT};
use sqlx::PgPool;
use uuid::Uuid;

// ───────────────────────────── 夹具 ─────────────────────────────

struct Fx {
    project_id: Uuid,
    actor_id: Uuid,
}

async fn fx(pool: &PgPool, code: &str) -> Fx {
    let o = bootstrap_project(
        pool,
        BootstrapRequest {
            project_code: code.to_string(),
            project_name: code.to_string(),
            tenant_id: SYSTEM_TENANT,
            team_id: pm_domain::FIXTURE_TEAM,
        },
    )
    .await
    .unwrap();
    Fx {
        project_id: o.project_id,
        actor_id: o.human_id,
    }
}

fn actor(fx: &Fx) -> pm_application::actor::AuditActor {
    pm_application::actor::AuditActor {
        principal_id: fx.actor_id,
        identity_id: None,
        client: None,
        auth_mode: None,
        claimed_device_id: None,
    }
}

/// 不属于任何 Team 的裸人类主体（TC-05 行为 4：Project 授权独立性）。
async fn seed_bare_human(pool: &PgPool, display: &str) -> Uuid {
    sqlx::query_scalar(
        "INSERT INTO core.principal (kind, display_name) VALUES ('human', $1) RETURNING id",
    )
    .bind(display)
    .fetch_one(pool)
    .await
    .unwrap()
}

/// 建 Product（新 Team，`normal`）并播 bootstrap 人类为其 Owner Member。
async fn seed_product(pool: &PgPool, fx: &Fx, name: &str) -> Uuid {
    let product_id: Uuid = sqlx::query_scalar(
        "WITH t AS ( \
             INSERT INTO core.team (tenant_id, name) VALUES ($2, $1 || '-team') RETURNING id \
         ) \
         INSERT INTO core.product (team_id, tenant_id, key, name, status) \
         SELECT id, $2, 'P-' || upper(substring(gen_random_uuid()::text from 1 for 8)), $1, 'normal' \
           FROM t RETURNING id",
    )
    .bind(name)
    .bind(SYSTEM_TENANT)
    .fetch_one(pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO core.product_member (product_id, principal_id, tenant_id, role, granted_by) \
         VALUES ($1, $2, $3, 'owner', $2)",
    )
    .bind(product_id)
    .bind(fx.actor_id)
    .bind(SYSTEM_TENANT)
    .execute(pool)
    .await
    .unwrap();
    product_id
}

async fn seed_link(pool: &PgPool, product_id: Uuid, project_id: Uuid) {
    sqlx::query(
        "INSERT INTO core.product_project_link (product_id, project_id, tenant_id) \
         VALUES ($1, $2, $3)",
    )
    .bind(product_id)
    .bind(project_id)
    .bind(SYSTEM_TENANT)
    .execute(pool)
    .await
    .unwrap();
}

async fn withdraw_link(pool: &PgPool, product_id: Uuid, project_id: Uuid) {
    sqlx::query(
        "UPDATE core.product_project_link SET withdrawn_at = now() \
          WHERE product_id = $1 AND project_id = $2 AND withdrawn_at IS NULL",
    )
    .bind(product_id)
    .bind(project_id)
    .execute(pool)
    .await
    .unwrap();
}

async fn current_revision(pool: &PgPool, task_id: Uuid) -> Option<Uuid> {
    sqlx::query_scalar("SELECT current_task_revision_id FROM delivery.task WHERE id = $1")
        .bind(task_id)
        .fetch_one(pool)
        .await
        .unwrap()
}

#[sqlx::test(migrations = "../../migrations")]
async fn tc01_xor_rejects_zero_and_dual_owner(pool: sqlx::PgPool) {
    let f = fx(&pool, "tc01").await;
    let product = seed_product(&pool, &f, "p1").await;
    // Project-owned 行补 owner 回填（0076 UPDATE）已把既有语义锚定，这里直接验 DB 层：
    // 零 owner 插入 → check_violation。
    let err = sqlx::query(
        "INSERT INTO delivery.task (id, project_id, title, tenant_id) \
         VALUES (gen_random_uuid(), $1, 'xor0', $2)",
    )
    .bind(f.project_id)
    .bind(SYSTEM_TENANT)
    .execute(&pool)
    .await;
    assert!(
        err.is_err(),
        "zero-owner insert must violate ck_task_owner_xor"
    );
    // 双 owner 插入 → check_violation。
    let err = sqlx::query(
        "INSERT INTO delivery.task (id, project_id, title, tenant_id, owner_project_id, owner_product_id) \
         VALUES (gen_random_uuid(), $1, 'xor2', $2, $1, $3)",
    )
    .bind(f.project_id)
    .bind(SYSTEM_TENANT)
    .bind(product)
    .execute(&pool)
    .await;
    assert!(
        err.is_err(),
        "dual-owner insert must violate ck_task_owner_xor"
    );
    // Project-owned 直插（owner_project_id = project_id）成功且 code = PM 段。
    let code: String = sqlx::query_scalar(
        "INSERT INTO delivery.task (id, project_id, owner_project_id, title, tenant_id) \
         VALUES (gen_random_uuid(), $1, $1, 'ok', $2) RETURNING code",
    )
    .bind(f.project_id)
    .bind(SYSTEM_TENANT)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert!(code.starts_with("PM-"), "project-owned code = {code}");
    // Project-owned 上下文不变量：owner_project_id != project_id 被拒。
    let other_project: Uuid = sqlx::query_scalar(
        "INSERT INTO core.project (id, tenant_id, customer_id, team_id, code, name) \
         SELECT gen_random_uuid(), tenant_id, customer_id, team_id, 'OTH1', 'oth' \
           FROM core.project WHERE id = $1 RETURNING id",
    )
    .bind(f.project_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    let err = sqlx::query(
        "INSERT INTO delivery.task (id, project_id, owner_project_id, title, tenant_id) \
         VALUES (gen_random_uuid(), $1, $2, 'mismatch', $3)",
    )
    .bind(f.project_id)
    .bind(other_project)
    .bind(SYSTEM_TENANT)
    .execute(&pool)
    .await;
    assert!(
        err.is_err(),
        "project-owned context mismatch must violate ck_task_project_owned_context"
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn tc02_create_unbound_product_task_freezes_revision_and_pt_code(pool: sqlx::PgPool) {
    let f = fx(&pool, "tc02").await;
    let product = seed_product(&pool, &f, "p1").await;
    let row = pm_application::pm_write::create_product_task(
        &pool,
        product,
        pm_application::pm_write::CreateProductTaskRequest {
            title: Some("unbound".into()),
            description: None,
            priority: None,
            assignee_id: None,
            acceptance_criteria: None,
            goal: Some("goal".into()),
            deliverables: None,
            execution_project_id: None,
        },
        &actor(&f),
    )
    .await
    .unwrap();
    assert_eq!(row.owner_product_id, product);
    assert_eq!(row.project_id, None, "unbound = NULL execution context");
    assert_eq!(row.status, "draft");
    assert!(
        row.code.starts_with("PT-"),
        "product code namespace: {}",
        row.code
    );
    let rev = current_revision(&pool, row.id).await;
    assert!(rev.is_some(), "creation freezes initial revision");
    // 第二个任务连号 PT-002。
    let row2 = pm_application::pm_write::create_product_task(
        &pool,
        product,
        pm_application::pm_write::CreateProductTaskRequest {
            title: Some("unbound-2".into()),
            description: None,
            priority: None,
            assignee_id: None,
            acceptance_criteria: None,
            goal: None,
            deliverables: None,
            execution_project_id: None,
        },
        &actor(&f),
    )
    .await
    .unwrap();
    assert!(row2.code.starts_with("PT-") && row2.code != row.code);
    // Project-owned 创建路径不受影响（owner_project_id 自动补齐）。
    let t = pm_application::pm_write::create_task(
        &pool,
        pm_application::pm_write::CreateTaskRequest {
            project_id: Some(f.project_id),
            milestone_id: None,
            title: Some("project task".into()),
            description: None,
            priority: None,
            assignee_id: None,
            ai_role_version_id: None,
            implementation_baseline_id: None,
            acceptance_criteria: None,
            goal: None,
            deliverables: None,
        },
        &actor(&f),
    )
    .await
    .unwrap();
    let owner: Uuid =
        sqlx::query_scalar("SELECT owner_project_id FROM delivery.task WHERE id = $1")
            .bind(t.id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(owner, f.project_id);
}

#[sqlx::test(migrations = "../../migrations")]
async fn tc03_unbound_task_cannot_transition(pool: sqlx::PgPool) {
    let f = fx(&pool, "tc03").await;
    let product = seed_product(&pool, &f, "p1").await;
    let row = pm_application::pm_write::create_product_task(
        &pool,
        product,
        pm_application::pm_write::CreateProductTaskRequest {
            title: Some("unbound".into()),
            description: None,
            priority: None,
            assignee_id: None,
            acceptance_criteria: None,
            goal: None,
            deliverables: None,
            execution_project_id: None,
        },
        &actor(&f),
    )
    .await
    .unwrap();
    // 人工完成（唯一真人完成通道）显式拒绝 unbound。
    let err = pm_application::command_executor::manual_complete_task(
        &pool,
        SYSTEM_TENANT,
        row.id,
        "try complete unbound".into(),
        None,
        actor(&f),
    )
    .await
    .unwrap_err();
    match err {
        CommandError::Validation(msg) => {
            assert!(
                msg.contains("execution context"),
                "explicit unbound rejection, got: {msg}"
            );
        }
        other => panic!("expected Validation rejection, got: {other:?}"),
    }
    // 状态保持 draft。
    let status: String = sqlx::query_scalar("SELECT status FROM delivery.task WHERE id = $1")
        .bind(row.id)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(status, "draft");
}

#[sqlx::test(migrations = "../../migrations")]
async fn tc04_binding_requires_active_link_and_is_idempotent(pool: sqlx::PgPool) {
    let f = fx(&pool, "tc04").await;
    let product = seed_product(&pool, &f, "p1").await;
    let other = fx(&pool, "tc04b").await;
    let row = pm_application::pm_write::create_product_task(
        &pool,
        product,
        pm_application::pm_write::CreateProductTaskRequest {
            title: Some("bind me".into()),
            description: None,
            priority: None,
            assignee_id: None,
            acceptance_criteria: None,
            goal: None,
            deliverables: None,
            execution_project_id: None,
        },
        &actor(&f),
    )
    .await
    .unwrap();
    // 无 link → 拒绝。
    let err = bind_product_task_to_project(
        &pool,
        SYSTEM_TENANT,
        product,
        row.id,
        f.project_id,
        &actor(&f),
    )
    .await
    .unwrap_err();
    assert!(matches!(err, ExecutionBindingError::LinkNotActive));
    // 建 link → 绑定成功，Owner 不变。
    seed_link(&pool, product, f.project_id).await;
    let bound = bind_product_task_to_project(
        &pool,
        SYSTEM_TENANT,
        product,
        row.id,
        f.project_id,
        &actor(&f),
    )
    .await
    .unwrap();
    assert_eq!(bound, f.project_id);
    let (owner, project): (Uuid, Uuid) =
        sqlx::query_as("SELECT owner_product_id, project_id FROM delivery.task WHERE id = $1")
            .bind(row.id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(owner, product);
    assert_eq!(project, f.project_id);
    // 幂等：重复绑定同 Project 成功。
    let again = bind_product_task_to_project(
        &pool,
        SYSTEM_TENANT,
        product,
        row.id,
        f.project_id,
        &actor(&f),
    )
    .await
    .unwrap();
    assert_eq!(again, f.project_id);
    // 绑定到另一 Project（无 link）→ LinkNotActive；建 link 后 → AlreadyBound。
    let err = bind_product_task_to_project(
        &pool,
        SYSTEM_TENANT,
        product,
        row.id,
        other.project_id,
        &actor(&f),
    )
    .await
    .unwrap_err();
    assert!(matches!(err, ExecutionBindingError::LinkNotActive));
    seed_link(&pool, product, other.project_id).await;
    let err = bind_product_task_to_project(
        &pool,
        SYSTEM_TENANT,
        product,
        row.id,
        other.project_id,
        &actor(&f),
    )
    .await
    .unwrap_err();
    assert!(matches!(err, ExecutionBindingError::AlreadyBound(b) if b == f.project_id));
}

/// TC-05（V0.15 复审 m-01 四行为）：撤回只阻止未来绑定。
#[sqlx::test(migrations = "../../migrations")]
async fn tc05_link_withdrawal_four_behaviors(pool: sqlx::PgPool) {
    let f = fx(&pool, "tc05").await;
    let product = seed_product(&pool, &f, "p1").await;
    seed_link(&pool, product, f.project_id).await;
    let bound_task = pm_application::pm_write::create_product_task(
        &pool,
        product,
        pm_application::pm_write::CreateProductTaskRequest {
            title: Some("bound".into()),
            description: None,
            priority: None,
            assignee_id: None,
            acceptance_criteria: None,
            goal: None,
            deliverables: None,
            execution_project_id: Some(f.project_id),
        },
        &actor(&f),
    )
    .await
    .unwrap();
    let status_before: String =
        sqlx::query_scalar("SELECT status FROM delivery.task WHERE id = $1")
            .bind(bound_task.id)
            .fetch_one(&pool)
            .await
            .unwrap();
    // 撤回 link。
    withdraw_link(&pool, product, f.project_id).await;
    // 行为 1：新绑定被拒（另一个 unbound 任务）。
    let fresh = pm_application::pm_write::create_product_task(
        &pool,
        product,
        pm_application::pm_write::CreateProductTaskRequest {
            title: Some("fresh".into()),
            description: None,
            priority: None,
            assignee_id: None,
            acceptance_criteria: None,
            goal: None,
            deliverables: None,
            execution_project_id: None,
        },
        &actor(&f),
    )
    .await
    .unwrap();
    let err = bind_product_task_to_project(
        &pool,
        SYSTEM_TENANT,
        product,
        fresh.id,
        f.project_id,
        &actor(&f),
    )
    .await
    .unwrap_err();
    assert!(matches!(err, ExecutionBindingError::LinkNotActive));
    // 行为 2：既有 Task 保留其执行 Project。
    let project: Option<Uuid> =
        sqlx::query_scalar("SELECT project_id FROM delivery.task WHERE id = $1")
            .bind(bound_task.id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(project, Some(f.project_id));
    // 行为 3：撤回不自动解绑/暂停（状态与绑定不变）。
    let status_after: String = sqlx::query_scalar("SELECT status FROM delivery.task WHERE id = $1")
        .bind(bound_task.id)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(status_before, status_after);
    // 行为 4：后续 Project 操作独立执行 Project 授权——Product Member（裸人类，
    // 非 owning Team 成员）不获得该 Project 授权（谓词层 fail）。
    let outsider_principal = seed_bare_human(&pool, "outsider-product-member").await;
    sqlx::query(
        "INSERT INTO core.product_member (product_id, principal_id, tenant_id, role, granted_by) \
         VALUES ($1, $2, $3, 'member', $2)",
    )
    .bind(product)
    .bind(outsider_principal)
    .bind(SYSTEM_TENANT)
    .execute(&pool)
    .await
    .unwrap();
    let result = require_project_member(
        &pool,
        outsider_principal,
        SYSTEM_TENANT,
        f.project_id,
        CallerScope::TrustedHuman,
    )
    .await;
    assert!(
        matches!(result, Err(AuthzError::NotMember)),
        "product member must not gain project authorization"
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn tc07_owner_is_not_assignee(pool: sqlx::PgPool) {
    let f = fx(&pool, "tc07").await;
    let product = seed_product(&pool, &f, "p1").await;
    let assignee = fx(&pool, "tc07b").await;
    let row = pm_application::pm_write::create_product_task(
        &pool,
        product,
        pm_application::pm_write::CreateProductTaskRequest {
            title: Some("assignee test".into()),
            description: None,
            priority: None,
            assignee_id: Some(assignee.actor_id),
            acceptance_criteria: None,
            goal: None,
            deliverables: None,
            execution_project_id: None,
        },
        &actor(&f),
    )
    .await
    .unwrap();
    let (owner, assign): (Uuid, Option<Uuid>) =
        sqlx::query_as("SELECT owner_product_id, assignee_id FROM delivery.task WHERE id = $1")
            .bind(row.id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(owner, product);
    assert_eq!(assign, Some(assignee.actor_id));
}

/// TC-08：exact-Revision Product Acceptance（O-01 Option A 服务层契约）。
#[sqlx::test(migrations = "../../migrations")]
async fn tc08_acceptance_binds_exact_current_revision(pool: sqlx::PgPool) {
    let f = fx(&pool, "tc08").await;
    let product = seed_product(&pool, &f, "p1").await;
    let row = pm_application::pm_write::create_product_task(
        &pool,
        product,
        pm_application::pm_write::CreateProductTaskRequest {
            title: Some("accept me".into()),
            description: None,
            priority: None,
            assignee_id: None,
            acceptance_criteria: None,
            goal: None,
            deliverables: None,
            execution_project_id: None,
        },
        &actor(&f),
    )
    .await
    .unwrap();
    let rev = current_revision(&pool, row.id).await.unwrap();
    let input_for = |revision: Option<Uuid>, result: &str| ProductAcceptanceInput {
        product_id: product,
        task_revision_id: revision,
        result: result.to_string(),
        condition_scope: "product_specific".to_string(),
        evidence_ref: None,
        source: "human".to_string(),
        note: None,
    };
    // 缺 Revision → StaleRevision。
    let err = record_product_acceptance(
        &pool,
        SYSTEM_TENANT,
        row.id,
        input_for(None, "approved"),
        &actor(&f),
    )
    .await
    .unwrap_err();
    assert!(matches!(
        err,
        pm_application::task_products::TaskProductError::StaleRevision(_)
    ));
    // 旧/伪造 Revision → StaleRevision。
    let err = record_product_acceptance(
        &pool,
        SYSTEM_TENANT,
        row.id,
        input_for(Some(Uuid::new_v4()), "approved"),
        &actor(&f),
    )
    .await
    .unwrap_err();
    assert!(matches!(
        err,
        pm_application::task_products::TaskProductError::StaleRevision(_)
    ));
    // owner Product 直接可验收（无 beneficiary link 也合法，intrinsic）。
    let ok = record_product_acceptance(
        &pool,
        SYSTEM_TENANT,
        row.id,
        input_for(Some(rev), "approved"),
        &actor(&f),
    )
    .await;
    assert!(ok.is_ok(), "owner product acceptance: {:?}", ok.err());
    // 同 Revision 二次表态 → Duplicate（一票一 Revision）。
    let err = record_product_acceptance(
        &pool,
        SYSTEM_TENANT,
        row.id,
        input_for(Some(rev), "approved"),
        &actor(&f),
    )
    .await
    .unwrap_err();
    assert!(matches!(
        err,
        pm_application::task_products::TaskProductError::Duplicate
    ));
    // unbound beneficiary 登记（provenance NULL）后其成员可验收。
    let beneficiary = seed_product(&pool, &f, "p2").await;
    let ben_member = fx(&pool, "tc08c").await;
    sqlx::query(
        "INSERT INTO core.product_member (product_id, principal_id, tenant_id, role, granted_by) \
         VALUES ($1, $2, $3, 'owner', $2)",
    )
    .bind(beneficiary)
    .bind(ben_member.actor_id)
    .bind(SYSTEM_TENANT)
    .execute(&pool)
    .await
    .unwrap();
    // beneficiary product_member 先需与任务无关联 → LinkNotFound（非 owner 非受益）。
    let err = record_product_acceptance(
        &pool,
        SYSTEM_TENANT,
        row.id,
        input_for(Some(rev), "approved"),
        &actor(&ben_member),
    )
    .await;
    // 注意：ben_member 不是 owner product 成员；product 也不是 owner/beneficiary。
    assert!(err.is_err());
    add_task_product(&pool, SYSTEM_TENANT, row.id, beneficiary, None, &actor(&f))
        .await
        .unwrap();
    let provenance: Option<Uuid> =
        sqlx::query_scalar("SELECT project_id FROM delivery.task_product WHERE task_id = $1")
            .bind(row.id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(provenance, None, "unbound beneficiary provenance = NULL");
    // beneficiary 成员对 owner 的任务验收（该 product 是 beneficiary）→ 需要
    // beneficiary member 身份：ben_member 是其 owner；actor 为 ben_member。
    let ok = record_product_acceptance(
        &pool,
        SYSTEM_TENANT,
        row.id,
        ProductAcceptanceInput {
            product_id: beneficiary,
            task_revision_id: Some(rev),
            result: "approved".to_string(),
            condition_scope: "product_specific".to_string(),
            evidence_ref: None,
            source: "human".to_string(),
            note: None,
        },
        &actor(&ben_member),
    )
    .await;
    assert!(ok.is_ok(), "beneficiary member acceptance: {:?}", ok.err());
}

/// TC-08 补充：非 Product Member 的人类被拒（Forbidden）。
#[sqlx::test(migrations = "../../migrations")]
async fn tc08b_non_member_human_rejected(pool: sqlx::PgPool) {
    let f = fx(&pool, "tc08b").await;
    let product = seed_product(&pool, &f, "p1").await;
    let row = pm_application::pm_write::create_product_task(
        &pool,
        product,
        pm_application::pm_write::CreateProductTaskRequest {
            title: Some("x".into()),
            description: None,
            priority: None,
            assignee_id: None,
            acceptance_criteria: None,
            goal: None,
            deliverables: None,
            execution_project_id: None,
        },
        &actor(&f),
    )
    .await
    .unwrap();
    let rev = current_revision(&pool, row.id).await.unwrap();
    // 非 product member 的人类（另一 bootstrap 人类）→ Forbidden。
    let outsider = fx(&pool, "tc08c").await;
    let err = record_product_acceptance(
        &pool,
        SYSTEM_TENANT,
        row.id,
        ProductAcceptanceInput {
            product_id: product,
            task_revision_id: Some(rev),
            result: "approved".to_string(),
            condition_scope: "product_specific".to_string(),
            evidence_ref: None,
            source: "human".to_string(),
            note: None,
        },
        &actor(&outsider),
    )
    .await
    .unwrap_err();
    assert!(matches!(
        err,
        pm_application::task_products::TaskProductError::Forbidden(_)
    ));
}

/// TC-02 补充：创建即绑定（execution_project_id）走同一 active-link 校验。
#[sqlx::test(migrations = "../../migrations")]
async fn tc04b_create_with_execution_project_validates_link(pool: sqlx::PgPool) {
    let f = fx(&pool, "tc04b2").await;
    let product = seed_product(&pool, &f, "p1").await;
    // 无 link → 创建即绑定被拒（404 语义）。
    let err = pm_application::pm_write::create_product_task(
        &pool,
        product,
        pm_application::pm_write::CreateProductTaskRequest {
            title: Some("bound-at-create".into()),
            description: None,
            priority: None,
            assignee_id: None,
            acceptance_criteria: None,
            goal: None,
            deliverables: None,
            execution_project_id: Some(f.project_id),
        },
        &actor(&f),
    )
    .await
    .unwrap_err();
    assert!(matches!(
        err,
        pm_application::pm_write::PmWriteError::NotFound("unknown product")
    ));
    // 建 link → 成功且已绑定。
    seed_link(&pool, product, f.project_id).await;
    let row = pm_application::pm_write::create_product_task(
        &pool,
        product,
        pm_application::pm_write::CreateProductTaskRequest {
            title: Some("bound-at-create".into()),
            description: None,
            priority: None,
            assignee_id: None,
            acceptance_criteria: None,
            goal: None,
            deliverables: None,
            execution_project_id: Some(f.project_id),
        },
        &actor(&f),
    )
    .await
    .unwrap();
    assert_eq!(row.project_id, Some(f.project_id));
}
