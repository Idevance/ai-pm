//! PC 四类 Markdown 模板最小闭环 · 集成测试（migration 0067 + 字典读取 + 写入面兼容行为）。
//!
//! 断言面：
//! 1. migration：四类对象模板键在位；未配置类型保持 NULL；snapshot 四类仍 deprecated（0027）。
//! 2. 运行时：`load_object_type` 读取 `doc_template_key`（含 NULL 兼容）。
//! 3. 写入面（兼容模式）：模板对象正文缺必需章节 → **写入成功** + 报告 ok=false；
//!    符合模板正文 → ok=true；未配置模板类型 → 无校验（自由 Markdown 不变）。
//! 4. 校验结果随审计 `pc_object.draft_upsert` 落 `template` 字段。
//! 5. 已废弃 snapshot 类型写入仍 fail-closed 拒绝（回归承载）。
//!
//! 纯结构校验的单测见 `src/pc/templates.rs`（不启 DB）。

use sqlx::PgPool;
use uuid::Uuid;

use pm_application::actor::AuditActor;
use pm_application::pc::{
    load_object_type, template_for_object_type, upsert_object_draft, UpsertObjectDraft,
};

const LEAD: Uuid = Uuid::from_u128(0x7072_0000_0000_0000_0000_0000_0000_0007);

async fn seed(pool: &PgPool, tag: &str) -> Uuid {
    let tenant: Uuid = sqlx::query_scalar(
        "INSERT INTO core.tenant (provider, external_key, display_name) \
         VALUES ('system', $1, $1) RETURNING id",
    )
    .bind(format!("pcmt-{tag}-{}", Uuid::new_v4().simple()))
    .fetch_one(pool)
    .await
    .unwrap();
    let customer: Uuid = sqlx::query_scalar(
        "INSERT INTO core.customer (name, tenant_id) VALUES ($1, $2) RETURNING id",
    )
    .bind(format!("pcmt-c-{tag}"))
    .bind(tenant)
    .fetch_one(pool)
    .await
    .unwrap();
    // 0063 起 core.project.team_id NOT NULL（PR #55 Team/Project-Ownership）：
    // 夹具经 core.fixture_team_id 取每租户夹具锚 Team（batch5_gates_and_draft 同款）。
    let project: Uuid = sqlx::query_scalar(
        "INSERT INTO core.project (customer_id, code, name, tenant_id, team_id) \
         VALUES ($1, $2, $2, $3, core.fixture_team_id($3)) RETURNING id",
    )
    .bind(customer)
    .bind(format!("pcmt-{tag}"))
    .bind(tenant)
    .fetch_one(pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO core.principal (id, kind, display_name, is_active) \
         VALUES ($1, 'human', 'pcmt-lead', true) ON CONFLICT (id) DO NOTHING",
    )
    .bind(LEAD)
    .execute(pool)
    .await
    .unwrap();
    project
}

async fn draft(
    pool: &PgPool,
    project: Uuid,
    object_type: &str,
    key: &str,
    content: &str,
) -> pm_application::pc::ObjectUpsertReceipt {
    upsert_object_draft(
        pool,
        project,
        &AuditActor::principal(LEAD),
        UpsertObjectDraft {
            object_type: object_type.into(),
            object_key: Some(key.into()),
            display_name: key.into(),
            content_markdown: content.into(),
            change_summary: Some("pcmt draft".into()),
            source_context: None,
            analysis_mode: None,
        },
    )
    .await
    .unwrap()
}

/// migration 0067：字典模板键 + NULL 兼容 + snapshot 废弃态不回潮。
#[sqlx::test(migrations = "../../migrations")]
async fn dictionary_template_keys_after_migration(pool: PgPool) {
    let expected = [
        ("product_profile", Some("product-profile")),
        ("product_vision", Some("product-vision")),
        ("business_rule", Some("business-rule")),
        ("product_decision", Some("product-decision")),
        // 未配置模板的活跃类型：NULL（第二批 business_process 等）
        ("business_process", None),
        ("business_domain", None),
        ("feature", None),
    ];
    for (type_key, key) in expected {
        let got: Option<Option<String>> = sqlx::query_scalar(
            "SELECT doc_template_key FROM pc.object_type \
              WHERE type_key = $1 AND status = 'active'",
        )
        .bind(type_key)
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(got.flatten().as_deref(), key, "type {type_key}");
    }
    // snapshot 四类保持废弃（不得被误认为当前正式对象）
    let deprecated: Vec<String> = sqlx::query_scalar(
        "SELECT type_key FROM pc.object_type \
          WHERE status = 'deprecated' ORDER BY type_key",
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(
        deprecated,
        vec![
            "delivery_activity".to_string(),
            "module".to_string(),
            "repository".to_string(),
            "tech_stack".to_string()
        ]
    );
}

/// load_object_type 读取 doc_template_key（运行时模板选择的数据来源）。
#[sqlx::test(migrations = "../../migrations")]
async fn load_object_type_exposes_doc_template_key(pool: PgPool) {
    let spec = load_object_type(&pool, "business_rule").await.unwrap();
    assert_eq!(spec.doc_template_key.as_deref(), Some("business-rule"));

    let spec = load_object_type(&pool, "feature").await.unwrap();
    assert_eq!(spec.doc_template_key, None, "unconfigured type stays NULL");

    assert!(load_object_type(&pool, "repository").await.is_err());
    assert!(load_object_type(&pool, "no_such_type").await.is_err());
}

/// 兼容模式核心：模板对象正文缺必需章节 → 写入成功 + 报告缺失（不阻断既有流程）。
#[sqlx::test(migrations = "../../migrations")]
async fn nonconformant_template_content_reports_without_blocking(pool: PgPool) {
    let project = seed(&pool, "nonconf").await;
    // 模拟既有 Agent/人工正文形态：只有 H1 + 自由文本（当前 pm-ai identity 产物形态）
    let receipt = draft(
        &pool,
        project,
        "product_vision",
        "product-vision",
        "# 产品愿景\n\n面向中小团队的交付管理。",
    )
    .await;
    let report = receipt
        .template_validation
        .expect("template type must report");
    assert!(!report.ok);
    assert_eq!(report.template_key, "product-vision");
    assert_eq!(report.template_version, "v1");
    assert!(report.missing.contains(&"愿景陈述".to_string()));
    assert!(report.missing.contains(&"目标用户与价值".to_string()));
    // 写入未被阻断：修订真实落库
    assert!(receipt.revision_created);
    assert_eq!(receipt.revision_no, 1);
}

/// 符合模板的正文 → ok=true；审计落 template 报告。
#[sqlx::test(migrations = "../../migrations")]
async fn conformant_template_content_passes_and_audits(pool: PgPool) {
    let project = seed(&pool, "conf").await;
    let template = template_for_object_type("business_rule").unwrap();
    let receipt = draft(
        &pool,
        project,
        "business_rule",
        "rule.approve-two-person",
        template.skeleton,
    )
    .await;
    let report = receipt
        .template_validation
        .expect("template type must report");
    assert!(report.ok, "missing: {:?}", report.missing);
    assert!(report.missing.is_empty());

    // 审计行携带 template 报告（每次 upsert 均有审计行，GAP-11 同源）
    let audit_template: serde_json::Value = sqlx::query_scalar(
        "SELECT after_data->'template' FROM governance.audit_log \
          WHERE project_id = $1 AND action = 'pc_object.draft_upsert' \
          ORDER BY created_at DESC LIMIT 1",
    )
    .bind(project)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(audit_template["template_key"], "business-rule");
    assert_eq!(audit_template["ok"], serde_json::Value::Bool(true));
}

/// 未配置模板的类型：自由 Markdown 行为不变（无校验报告，审计无 template 字段）。
#[sqlx::test(migrations = "../../migrations")]
async fn unconfigured_type_keeps_free_markdown(pool: PgPool) {
    let project = seed(&pool, "free").await;
    let receipt = draft(&pool, project, "feature", "p3.y", "# Y").await;
    assert!(receipt.template_validation.is_none());
    // SQL NULL → None：审计 payload 不含 template 报告
    let audit_template: Option<serde_json::Value> = sqlx::query_scalar(
        "SELECT after_data->'template' FROM governance.audit_log \
          WHERE project_id = $1 AND action = 'pc_object.draft_upsert' \
          ORDER BY created_at DESC LIMIT 1",
    )
    .bind(project)
    .fetch_one(&pool)
    .await
    .unwrap();
    // 未配置模板 → payload 的 template 字段为 JSON null（-> 提取得 null 而非 SQL NULL）
    assert!(
        matches!(audit_template, None | Some(serde_json::Value::Null)),
        "unconfigured type must not audit a template report: {audit_template:?}"
    );
}

/// 已废弃 snapshot 类型：fail-closed 拒绝（0027 回归承载，模板化不复活）。
#[sqlx::test(migrations = "../../migrations")]
async fn deprecated_snapshot_type_rejected(pool: PgPool) {
    let project = seed(&pool, "snap").await;
    let err = upsert_object_draft(
        &pool,
        project,
        &AuditActor::principal(LEAD),
        UpsertObjectDraft {
            object_type: "repository".into(),
            object_key: Some("repo.x".into()),
            display_name: "repo.x".into(),
            content_markdown: "# repo".into(),
            change_summary: None,
            source_context: None,
            analysis_mode: None,
        },
    )
    .await
    .unwrap_err();
    assert!(
        matches!(err, pm_application::pc::PcError::Invalid(ref m) if m.contains("unknown object type")),
        "{err:?}"
    );
}

/// product_decision 决策记录最小闭环：符合模板 → ok；缺必需 → 报告。
#[sqlx::test(migrations = "../../migrations")]
async fn product_decision_template_flow(pool: PgPool) {
    let project = seed(&pool, "dec").await;
    let ok = draft(
        &pool,
        project,
        "product_decision",
        "decision.v1-release-scope",
        concat!(
            "# 发布范围决策\n\n",
            "## 决策背景\n\nalpha 验收临近。\n\n",
            "## 决策内容\n\n砍掉 experiment 面板。\n\n",
            "## 决策理由\n\n验收关键路径不依赖。\n",
        ),
    )
    .await;
    assert!(ok.template_validation.unwrap().ok);

    let missing = draft(
        &pool,
        project,
        "product_decision",
        "decision.v1-release-scope",
        "# 发布范围决策\n\n只有背景。\n\n## 决策背景\n\n……\n",
    )
    .await;
    let report = missing.template_validation.unwrap();
    assert!(!report.ok);
    assert!(report.missing.contains(&"决策内容".to_string()));
    assert!(report.missing.contains(&"决策理由".to_string()));
}
