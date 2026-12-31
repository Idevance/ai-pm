//! AI-PM Candidate Intake（IVP-AI-PM-CANDIDATE-INTAKE-001 Draft 0.2.8 §20–§22）。
//!
//! Goal-chat → AI-PM Candidate Handoff 的服务端受理链路（阶段 1）。红线：
//! - Receipt 只表示 **durable accepted candidate package**；不表示 CUT 已创建、
//!   已确认、冻结、分发或 Task 已创建（§20.7）。本模块不做 CUT/Task/Cognition。
//! - 受理聚合 = 单一 `candidate_intake.handoff_receipt` 记录（回执元数据 +
//!   不可变候选包快照，§22.1/§22.2）；`UNIQUE(tenant_id, handoff_id)` 是并发
//!   首次提交的最终仲裁（§22.3），失败方读取胜者并做完整绑定比较。
//! - 受理 + scope 审计在**同一事务**原子提交；只有 commit 成功才返回 receipt
//!   （§20.5/§22.4）。失败整体回滚，不得返回虚假成功。
//! - 幂等：同 (tenant, handoff_id) 且完整绑定/指纹一致 → 返回原 receipt，
//!   不新建、不更新 accepted_at、不重复审计「首次受理」（replay 审计单独记录，
//!   §16.9 区分受理/幂等重放）。任一绑定或指纹不同 → Conflict，禁止覆盖或
//!   重新绑定。跨租户/非授权/actor/scope/operation 不匹配 → 拒绝且不泄露
//!   既有 receipt 细节。
//! - Trusted human context 由认证适配层提供（pm-api 从 `AuthedPrincipal` +
//!   `require_human_decision_context` 构造，§20.2/§21.1）；不接受请求 DTO /
//!   UI / LLM 自报的 actor、tenant、auth channel 或授权结果。机器凭据即使映射
//!   到 human principal 也不获得交互人类决策权；inactive principal fail closed。
//! - OwnerScope 在 AI-PM 侧独立校验（§20.3/§21.2）：Project = 同租户、未删除、
//!   owning-Team active human membership；Product = exact Product identity +
//!   owning-Team active human membership（`product::product_profile` 同一规则；
//!   不依赖 `product_member.role='owner'`，不从关联 Project 推导）。Project
//!   Member Owner / Product Member Owner 责任行不是授权来源。
//! - 已 durable accepted 的 receipt 是历史事实，不因后续 membership 变化删除；
//!   但重试（replay）仍重新执行当前读取授权（AUTH-08），不泄露包内容。
//! - 授权并发/TOCTOU fencing 由 Owner 决策排除（0076 记载 S0 V0.3 §8）：
//!   授权校验在受理事务内以快照读完成，不加显式行锁；资格撤销后的行为由
//!   replay 再校验与审计保证。
//!
//! SEL-01 信任边界不变：fingerprint 只证明提交包与重试包一致（完整性），
//! 不证明 UI 展示完整、来源真实或 LLM 摘要忠实（§20.4）。

use crate::actor::AuditActor;
use crate::authz::CallerScope;
use crate::goal_chat::lifecycle::HANDOFF_CONTRACT_V1;
use serde::Serialize;
use sha2::{Digest, Sha256};
use sqlx::{PgPool, Postgres, Transaction};
use uuid::Uuid;

/// 本次受理的固定操作身份（§20.4：不允许客户端任意扩展操作）。
pub const SUBMIT_OPERATION: &str = "submit_candidate_handoff";

/// Intake 侧指纹 envelope 的契约标识（区别于 Goal-chat sender 侧
/// `goal-chat-handoff-v1` 快照指纹：见下方 fingerprint 映射说明）。
const INTAKE_FINGERPRINT_CONTRACT: &str = "ai-pm-candidate-intake-submit-v1";

/// 候选包快照序列化字节上限（实现级绑定；迁移 0091 头注记载）。
const MAX_PACKAGE_BYTES: usize = 4 * 1024 * 1024;

/// 受理操作在审计中的 target_type（Project 与 Product 两条管线共用）。
const AUDIT_TARGET_TYPE: &str = "goal_chat_candidate_handoff_receipt";

#[derive(Debug, thiserror::Error)]
pub enum CandidateIntakeError {
    #[error("{0}")]
    NotFound(&'static str),
    #[error("{0}")]
    Conflict(&'static str),
    #[error("{0}")]
    Validation(&'static str),
    #[error("{0}")]
    Forbidden(&'static str),
    #[error(transparent)]
    Db(#[from] sqlx::Error),
}

/// 受控认证适配层提供的可信人类上下文（§20.2）。
///
/// 字段全部来自服务端鉴权结果（`AuthedPrincipal` + human decision gate），
/// 不是请求 DTO。与 `AuditActor` 同一信任模型：构造路径限于已认证适配层，
/// 普通模块/payload 不得自行组装。
#[derive(Debug, Clone)]
pub struct TrustedHumanContext {
    pub tenant_id: Uuid,
    pub principal_id: Uuid,
    pub identity_id: Option<Uuid>,
    pub auth_mode: String,
}

/// 受理回执视图（§22.2 语义字段的 API 投影；package_payload 不对外回显，
/// 重试读取不得泄露包内容，§22.5）。
#[derive(Debug, Clone, Serialize)]
pub struct HandoffReceiptView {
    pub receipt_id: Uuid,
    pub tenant_id: Uuid,
    pub handoff_id: Uuid,
    pub source_goal_chat_id: Uuid,
    pub owner_scope_kind: &'static str,
    pub owner_scope_id: Uuid,
    pub actor_principal_id: Uuid,
    pub submit_operation: &'static str,
    pub contract_version: String,
    /// 服务端权威指纹的 hex（32B → 64 hex）。
    pub content_fingerprint: String,
    pub accepted_at: chrono::DateTime<chrono::Utc>,
    /// true = 幂等重放返回既有 receipt（未新建受理）。
    pub replayed: bool,
}

/// sender 侧 handoff 行（goal_chat.handoff 的受理输入投影）。
struct SenderHandoffRow {
    goal_chat_id: Uuid,
    handoff_id: Uuid,
    actor_principal_id: Uuid,
    owner_project_id: Option<Uuid>,
    owner_product_id: Option<Uuid>,
    contract_version: String,
    fingerprint: Vec<u8>,
    package_snapshot: serde_json::Value,
}

/// Goal-chat 受控适配入口（§20.1 / §21.4）：以可信上下文 + Goal-chat 已持久化
/// 的不可变 sender 快照执行 Candidate Intake 受理。
///
/// 调用方（pm-api mark-submitted 适配层）须先行通过
/// `require_human_decision_context`；本函数内部再做独立 fail-closed 校验
/// （交互通道 + human kind + active + 精确 OwnerScope），human gate 不替代
/// 资源授权（§21.1）。
pub async fn submit_from_goal_chat(
    pool: &PgPool,
    ctx: &TrustedHumanContext,
    goal_chat_id: Uuid,
    handoff_id: Uuid,
) -> Result<HandoffReceiptView, CandidateIntakeError> {
    // ① 交互人类通道（Default Deny）：interactive / 显式 dev/test off（§20.2.2）。
    if ctx.auth_mode != "interactive" && ctx.auth_mode != "off" {
        return Err(CandidateIntakeError::Forbidden(
            "candidate_intake_requires_interactive_human",
        ));
    }
    // ② sender 侧不可变快照（Goal-chat 权威事实；§16.6.1）。
    let sender = load_sender_handoff(pool, ctx.tenant_id, goal_chat_id, handoff_id).await?;
    // ③ 快照完整性与结构校验（实现级映射：goal-chat-handoff-v1 快照字段 →
    //    Candidate Intake 逻辑包字段，见 `validate_snapshot` 文档）。
    validate_snapshot(&sender)?;
    // ④ 服务端权威指纹（§20.4）。
    let fingerprint = receipt_fingerprint(ctx, &sender)?;

    let mut tx: Transaction<'static, Postgres> = pool.begin().await?;
    let receipt = submit_in_tx(&mut tx, ctx, &sender, fingerprint).await?;
    tx.commit().await?;
    Ok(receipt)
}

/// 事务内受理核心（供受控组合根在同一数据库事务内编排；当前 pm-api 适配层
/// 独立提交本事务，随后单独更新 goal_chat.handoff 引用——中间态由同
/// handoff_id 幂等重试恢复，见 `submit_from_goal_chat` 模块文档）。
async fn submit_in_tx(
    tx: &mut Transaction<'static, Postgres>,
    ctx: &TrustedHumanContext,
    sender: &SenderHandoffRow,
    fingerprint: [u8; 32],
) -> Result<HandoffReceiptView, CandidateIntakeError> {
    // ① principal 当前有效性：human kind + active（查库，不信任 token 声明）。
    let human_ok: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM core.principal \
          WHERE id = $1 AND kind = 'human' AND is_active)",
    )
    .bind(ctx.principal_id)
    .fetch_one(&mut **tx)
    .await?;
    if !human_ok {
        return Err(CandidateIntakeError::Forbidden(
            "candidate_intake_requires_active_human_principal",
        ));
    }

    // ② 精确 OwnerScope 授权（sender 快照为绑定权威，非客户端输入；§20.3）。
    match (sender.owner_project_id, sender.owner_product_id) {
        (Some(project_id), None) => {
            authorize_project_scope(tx, ctx.tenant_id, project_id, ctx.principal_id).await?;
        }
        (None, Some(product_id)) => {
            // Product 必须是 TrustedHuman（交互人类）通道（§21.2）。
            if CallerScope::from_auth_mode(&ctx.auth_mode) != CallerScope::TrustedHuman {
                return Err(CandidateIntakeError::Forbidden(
                    "product_candidate_intake_requires_interactive_human",
                ));
            }
            authorize_product_scope(tx, ctx.tenant_id, product_id, ctx.principal_id).await?;
        }
        _ => {
            // XOR 由 DDL 保证；到达此处即数据不变式被破坏，fail closed。
            return Err(CandidateIntakeError::Validation(
                "candidate_intake_owner_scope_invalid",
            ));
        }
    }

    // ③ actor 绑定（scope 授权之后）：提交主体必须与创建快照的主体一致，
    //    重试不得改变主体（§20.6）；非成员在 ② 已按 404 fail closed，
    //    不向其泄露 handoff/receipt 存在性（AUTH-04/AUTH-08）。
    if sender.actor_principal_id != ctx.principal_id {
        return Err(CandidateIntakeError::Forbidden(
            "candidate_intake_actor_mismatch",
        ));
    }

    // ④ 幂等仲裁（§22.3）：先查既有 receipt；并发插入由唯一约束兜底。
    let existing: Option<ReceiptBindingRow> = sqlx::query_as(
        "SELECT id, actor_principal_id, accepted_at, content_fingerprint, \
                source_goal_chat_id, owner_project_id, owner_product_id, contract_version \
           FROM candidate_intake.handoff_receipt \
          WHERE tenant_id = $1 AND handoff_id = $2",
    )
    .bind(ctx.tenant_id)
    .bind(sender.handoff_id)
    .fetch_optional(&mut **tx)
    .await?;
    if let Some((
        receipt_id,
        existing_actor,
        accepted_at,
        existing_fingerprint,
        existing_goal_chat,
        existing_project,
        existing_product,
        existing_contract,
    )) = existing
    {
        if replay_matches(
            ctx,
            sender,
            fingerprint,
            existing_actor,
            &existing_fingerprint,
            existing_goal_chat,
            existing_project,
            existing_product,
            &existing_contract,
        ) {
            let actor = audit_actor(ctx);
            append_scope_audit(
                tx,
                ctx.tenant_id,
                sender,
                &actor,
                "goal_chat_candidate_intake_replayed",
                receipt_id,
                &fingerprint,
            )
            .await?;
            return Ok(HandoffReceiptView {
                receipt_id,
                tenant_id: ctx.tenant_id,
                handoff_id: sender.handoff_id,
                source_goal_chat_id: sender.goal_chat_id,
                owner_scope_kind: scope_kind(sender),
                owner_scope_id: scope_id(sender),
                actor_principal_id: existing_actor,
                submit_operation: SUBMIT_OPERATION,
                contract_version: existing_contract,
                content_fingerprint: fingerprint_hex(&existing_fingerprint),
                accepted_at,
                replayed: true,
            });
        }
        return Err(CandidateIntakeError::Conflict(
            "candidate_intake_idempotency_conflict",
        ));
    }

    // ⑤ 首次受理：插入 receipt（唯一约束仲裁并发）；败者读取胜者并做同样绑定比较。
    let receipt_id = Uuid::new_v4();
    let inserted: Option<(Uuid, chrono::DateTime<chrono::Utc>)> = sqlx::query_as(
        "INSERT INTO candidate_intake.handoff_receipt \
             (id, tenant_id, handoff_id, source_goal_chat_id, owner_project_id, \
              owner_product_id, actor_principal_id, submit_operation, contract_version, \
              content_fingerprint, package_payload) \
          VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11) \
          ON CONFLICT (tenant_id, handoff_id) DO NOTHING \
          RETURNING id, accepted_at",
    )
    .bind(receipt_id)
    .bind(ctx.tenant_id)
    .bind(sender.handoff_id)
    .bind(sender.goal_chat_id)
    .bind(sender.owner_project_id)
    .bind(sender.owner_product_id)
    .bind(ctx.principal_id)
    .bind(SUBMIT_OPERATION)
    .bind(&sender.contract_version)
    .bind(fingerprint.as_slice())
    .bind(&sender.package_snapshot)
    .fetch_optional(&mut **tx)
    .await?;

    let Some((receipt_id, accepted_at)) = inserted else {
        // 并发首次提交：唯一约束裁决；读取胜者记录并执行相同绑定比较（§22.3）。
        let winner: Option<ReceiptBindingRow> = sqlx::query_as(
            "SELECT id, actor_principal_id, accepted_at, content_fingerprint, \
                    source_goal_chat_id, owner_project_id, owner_product_id, contract_version \
               FROM candidate_intake.handoff_receipt \
              WHERE tenant_id = $1 AND handoff_id = $2",
        )
        .bind(ctx.tenant_id)
        .bind(sender.handoff_id)
        .fetch_optional(&mut **tx)
        .await?;
        let Some((
            receipt_id,
            winner_actor,
            accepted_at,
            winner_fingerprint,
            winner_goal_chat,
            winner_project,
            winner_product,
            winner_contract,
        )) = winner
        else {
            // 理论不可达（约束胜者必已提交）；按结果未知处理，调用方以相同
            // handoff_id/内容重试（§20.6 outcome_unknown 恢复路径）。
            return Err(CandidateIntakeError::Conflict(
                "candidate_intake_concurrent_unknown",
            ));
        };
        if replay_matches(
            ctx,
            sender,
            fingerprint,
            winner_actor,
            &winner_fingerprint,
            winner_goal_chat,
            winner_project,
            winner_product,
            &winner_contract,
        ) {
            let actor = audit_actor(ctx);
            append_scope_audit(
                tx,
                ctx.tenant_id,
                sender,
                &actor,
                "goal_chat_candidate_intake_replayed",
                receipt_id,
                &fingerprint,
            )
            .await?;
            return Ok(HandoffReceiptView {
                receipt_id,
                tenant_id: ctx.tenant_id,
                handoff_id: sender.handoff_id,
                source_goal_chat_id: sender.goal_chat_id,
                owner_scope_kind: scope_kind(sender),
                owner_scope_id: scope_id(sender),
                actor_principal_id: winner_actor,
                submit_operation: SUBMIT_OPERATION,
                contract_version: winner_contract,
                content_fingerprint: fingerprint_hex(&winner_fingerprint),
                accepted_at,
                replayed: true,
            });
        }
        return Err(CandidateIntakeError::Conflict(
            "candidate_intake_idempotency_conflict",
        ));
    };

    // ⑥ scope 审计（§20.7/§22.4：与受理同一事务；两条管线不可混用）。
    let actor = audit_actor(ctx);
    append_scope_audit(
        tx,
        ctx.tenant_id,
        sender,
        &actor,
        "goal_chat_candidate_intake_accepted",
        receipt_id,
        &fingerprint,
    )
    .await?;

    Ok(HandoffReceiptView {
        receipt_id,
        tenant_id: ctx.tenant_id,
        handoff_id: sender.handoff_id,
        source_goal_chat_id: sender.goal_chat_id,
        owner_scope_kind: scope_kind(sender),
        owner_scope_id: scope_id(sender),
        actor_principal_id: ctx.principal_id,
        submit_operation: SUBMIT_OPERATION,
        contract_version: sender.contract_version.clone(),
        content_fingerprint: fingerprint_hex(&fingerprint),
        accepted_at,
        replayed: false,
    })
}

// ───────────────────────────────────────────── OwnerScope 授权（§20.3/§21.2）

/// Project scope：同租户、未删除、owning-Team active human membership。
/// Project Member Owner 责任行不单独授予受理权。
pub(crate) async fn authorize_project_scope(
    conn: &mut sqlx::PgConnection,
    tenant_id: Uuid,
    project_id: Uuid,
    principal_id: Uuid,
) -> Result<(), CandidateIntakeError> {
    let row: Option<Uuid> = sqlx::query_scalar(
        "SELECT team_id FROM core.project \
          WHERE tenant_id = $1 AND id = $2 AND status <> 'deleted'",
    )
    .bind(tenant_id)
    .bind(project_id)
    .fetch_optional(&mut *conn)
    .await?;
    let Some(team_id) = row else {
        // 不可见统一 404，不泄露存在性（HCI AUTH-04/05/06/10）。
        return Err(CandidateIntakeError::NotFound("owner_scope_not_found"));
    };
    let member: bool = sqlx::query_scalar(
        "SELECT EXISTS ( \
             SELECT 1 FROM core.team_member tm \
             JOIN core.principal p ON p.id = tm.principal_id \
              AND p.kind = 'human' AND p.is_active \
             WHERE tm.team_id = $1 AND tm.tenant_id = $2 AND tm.principal_id = $3)",
    )
    .bind(team_id)
    .bind(tenant_id)
    .bind(principal_id)
    .fetch_one(&mut *conn)
    .await?;
    if member {
        Ok(())
    } else {
        Err(CandidateIntakeError::NotFound("owner_scope_not_found"))
    }
}

/// Product scope：exact Product identity（同租户、'normal' 生命周期）+
/// owning-Team active human membership（`product::product_profile` 同一规则；
/// 不依赖 `product_member`，不从关联 Project 推导）。
pub(crate) async fn authorize_product_scope(
    conn: &mut sqlx::PgConnection,
    tenant_id: Uuid,
    product_id: Uuid,
    principal_id: Uuid,
) -> Result<(), CandidateIntakeError> {
    let row: Option<Uuid> = sqlx::query_scalar(
        "SELECT team_id FROM core.product \
          WHERE tenant_id = $1 AND id = $2 AND status = 'normal'",
    )
    .bind(tenant_id)
    .bind(product_id)
    .fetch_optional(&mut *conn)
    .await?;
    let Some(team_id) = row else {
        return Err(CandidateIntakeError::NotFound("owner_scope_not_found"));
    };
    let member: bool = sqlx::query_scalar(
        "SELECT EXISTS ( \
             SELECT 1 FROM core.team_member tm \
             JOIN core.principal p ON p.id = tm.principal_id \
              AND p.kind = 'human' AND p.is_active \
             WHERE tm.team_id = $1 AND tm.tenant_id = $2 AND tm.principal_id = $3)",
    )
    .bind(team_id)
    .bind(tenant_id)
    .bind(principal_id)
    .fetch_one(&mut *conn)
    .await?;
    if member {
        Ok(())
    } else {
        Err(CandidateIntakeError::NotFound("owner_scope_not_found"))
    }
}

// ───────────────────────────────────────────── 审计（§20.7/§22.4）

pub(crate) fn audit_actor(ctx: &TrustedHumanContext) -> AuditActor {
    AuditActor {
        principal_id: ctx.principal_id,
        identity_id: ctx.identity_id,
        client: None,
        auth_mode: Some(ctx.auth_mode.clone()),
        claimed_device_id: None,
    }
}

/// 既有/胜者 receipt 绑定查询行（actor、accepted_at、指纹、scope 绑定）。
type ReceiptBindingRow = (
    Uuid,
    Uuid,
    chrono::DateTime<chrono::Utc>,
    Vec<u8>,
    Uuid,
    Option<Uuid>,
    Option<Uuid>,
    String,
);

/// scope 审计：Project → `governance.audit_log`（pm_write helper）；Product →
/// `governance.tenant_audit_log`（Product module audit helper）。仅记录身份/
/// 范围/指纹等必要信息，不复制候选包（§22.4）。两条管线不可混用；不得为
/// Product 伪造 Project anchor。
async fn append_scope_audit(
    tx: &mut Transaction<'static, Postgres>,
    tenant_id: Uuid,
    sender: &SenderHandoffRow,
    actor: &AuditActor,
    action: &str,
    receipt_id: Uuid,
    fingerprint: &[u8; 32],
) -> Result<(), CandidateIntakeError> {
    let after = serde_json::json!({
        "handoff_id": sender.handoff_id,
        "source_goal_chat_id": sender.goal_chat_id,
        "owner_scope_kind": scope_kind(sender),
        "owner_scope_id": scope_id(sender),
        "submit_operation": SUBMIT_OPERATION,
        "contract_version": sender.contract_version,
        "content_fingerprint": fingerprint_hex(fingerprint),
    });
    match (sender.owner_project_id, sender.owner_product_id) {
        (Some(project_id), None) => {
            crate::pm_write::audit::append_audit_with_after(
                &mut *tx,
                project_id,
                actor,
                action,
                AUDIT_TARGET_TYPE,
                Some(receipt_id),
                after,
            )
            .await?;
        }
        (None, Some(_product_id)) => {
            // Product 审计走 tenant_audit_log 管线（§21.3），tenant 显式落；
            // target 指向 receipt（product/owner_scope 细节在 after_data），
            // 不伪造 Project anchor。
            crate::product::audit(
                tx,
                tenant_id,
                actor,
                action,
                AUDIT_TARGET_TYPE,
                receipt_id,
                None,
                Some(after),
            )
            .await
            .map_err(map_product_error)?;
        }
        _ => {
            return Err(CandidateIntakeError::Validation(
                "candidate_intake_owner_scope_invalid",
            ));
        }
    }
    Ok(())
}

/// ProductError → CandidateIntakeError 映射（仅审计路径的 DB/内部错误）。
fn map_product_error(error: crate::product::ProductError) -> CandidateIntakeError {
    match error {
        crate::product::ProductError::Db(err) => CandidateIntakeError::Db(err),
        other => CandidateIntakeError::Validation(match other {
            crate::product::ProductError::NotFound => "candidate_intake_owner_scope_not_found",
            crate::product::ProductError::Validation(m) => m,
            crate::product::ProductError::Conflict(m) => m,
            crate::product::ProductError::Forbidden(m) => m,
            crate::product::ProductError::RuleRejected(_, _) => "candidate_intake_audit_rejected",
            crate::product::ProductError::Db(_) => unreachable!("mapped above"),
        }),
    }
}

// ───────────────────────────────────────────── fingerprint（§20.4）

/// 服务端权威指纹：SHA-256(RFC 8785 JCS(canonical envelope))。
///
/// envelope 覆盖所有影响交接语义的内容与绑定：tenant、handoff、来源 Goal-chat、
/// 精确 OwnerScope、actor、固定 submit operation、contract version 与完整候选包
/// 快照。与 Goal-chat sender 侧指纹的映射（实现级绑定，记录于协议实现附注）：
/// - `goal_chat.handoff.fingerprint`（sender）= SHA-256(JCS(package_snapshot))，
///   仅证明 sender 快照完整性；受理前复算比对以校验快照未被篡改。
/// - `candidate_intake.handoff_receipt.content_fingerprint`（server）= 全绑定
///   envelope 指纹，是幂等比较与受理凭据的权威指纹（§20.4）。
fn receipt_fingerprint(
    ctx: &TrustedHumanContext,
    sender: &SenderHandoffRow,
) -> Result<[u8; 32], CandidateIntakeError> {
    let envelope = serde_json::json!({
        "contract": INTAKE_FINGERPRINT_CONTRACT,
        "submit_operation": SUBMIT_OPERATION,
        "tenant_id": ctx.tenant_id.to_string(),
        "handoff_id": sender.handoff_id.to_string(),
        "source_goal_chat_id": sender.goal_chat_id.to_string(),
        "owner_scope_kind": scope_kind(sender),
        "owner_scope_id": scope_id(sender).to_string(),
        "actor_principal_id": ctx.principal_id.to_string(),
        "contract_version": sender.contract_version,
        "package_payload": sender.package_snapshot,
    });
    let canonical = serde_json_canonicalizer::to_string(&envelope).map_err(|_| {
        CandidateIntakeError::Validation("candidate_intake_canonicalization_failed")
    })?;
    Ok(Sha256::digest(canonical.as_bytes()).into())
}

/// sender 快照完整性校验：复算 SHA-256(JCS(package_snapshot)) 必须等于
/// `goal_chat.handoff.fingerprint`（快照不可变性对外凭据，lifecycle.rs 同法）。
fn verify_sender_fingerprint(sender: &SenderHandoffRow) -> Result<(), CandidateIntakeError> {
    let canonical = serde_json_canonicalizer::to_string(&sender.package_snapshot)
        .map_err(|_| CandidateIntakeError::Conflict("candidate_intake_snapshot_invalid"))?;
    let computed: [u8; 32] = Sha256::digest(canonical.as_bytes()).into();
    if computed.as_slice() != sender.fingerprint.as_slice() {
        return Err(CandidateIntakeError::Conflict(
            "candidate_intake_snapshot_fingerprint_mismatch",
        ));
    }
    Ok(())
}

// ───────────────────────────────────────────── 快照校验与映射（实现级）

/// goal-chat-handoff-v1 快照 → Candidate Intake 逻辑包字段的映射与校验
///（协议 §5.1 概念结构 vs 0076/lifecycle.rs 物理快照；映射记录于协议附注）：
/// - `contract` ≙ `contract_version`（必须 == `goal-chat-handoff-v1`）；
/// - `goal_chat_id` ≙ `source_goal_chat_id`（必须与行绑定一致）；
/// - `owner_scope_kind` ≙ OwnerScope kind（必须与行 XOR 绑定一致）；
/// - `selected_outputs` / `selected_goals` ≙ selected outcomes + candidate
///   materials + provenance（含 source_message_ids 与 discussion 引用；逐项
///   保留原样，AI-PM 不重解释 Goal-chat 语义）；
/// - selection evidence reference ≙ sender handoff 记录本身（不可变快照 +
///   actor 绑定），随 package_payload 原样受理。
fn validate_snapshot(sender: &SenderHandoffRow) -> Result<(), CandidateIntakeError> {
    let Some(obj) = sender.package_snapshot.as_object() else {
        return Err(CandidateIntakeError::Validation(
            "candidate_intake_package_not_object",
        ));
    };
    if obj.get("contract").and_then(|v| v.as_str()) != Some(HANDOFF_CONTRACT_V1) {
        return Err(CandidateIntakeError::Validation(
            "candidate_intake_unsupported_contract",
        ));
    }
    let snapshot_goal_chat = obj
        .get("goal_chat_id")
        .and_then(|v| v.as_str())
        .and_then(|v| Uuid::parse_str(v).ok());
    if snapshot_goal_chat != Some(sender.goal_chat_id) {
        return Err(CandidateIntakeError::Validation(
            "candidate_intake_package_goal_chat_mismatch",
        ));
    }
    let expected_kind = scope_kind(sender);
    if obj.get("owner_scope_kind").and_then(|v| v.as_str()) != Some(expected_kind) {
        return Err(CandidateIntakeError::Validation(
            "candidate_intake_package_scope_mismatch",
        ));
    }
    let outputs = obj.get("selected_outputs").and_then(|v| v.as_array());
    let goals = obj.get("selected_goals").and_then(|v| v.as_array());
    let has_selection = matches!(outputs, Some(items) if !items.is_empty())
        || matches!(goals, Some(items) if !items.is_empty());
    if !has_selection {
        return Err(CandidateIntakeError::Validation(
            "candidate_intake_package_selection_empty",
        ));
    }
    // payload 大小上限（实现级绑定；超限拒绝，不受理）。
    let serialized = serde_json::to_vec(&sender.package_snapshot)
        .map_err(|_| CandidateIntakeError::Validation("candidate_intake_package_invalid"))?;
    if serialized.len() > MAX_PACKAGE_BYTES {
        return Err(CandidateIntakeError::Validation(
            "candidate_intake_package_too_large",
        ));
    }
    verify_sender_fingerprint(sender)?;
    Ok(())
}

// ───────────────────────────────────────────── 绑定比较（§22.3）

/// replay/并发败者的完整绑定比较：actor、指纹、来源 Goal-chat、精确 OwnerScope、
/// contract version 必须全部一致（submit_operation 固定常量，无需比较）。
#[allow(clippy::too_many_arguments)]
fn replay_matches(
    ctx: &TrustedHumanContext,
    sender: &SenderHandoffRow,
    fingerprint: [u8; 32],
    existing_actor: Uuid,
    existing_fingerprint: &[u8],
    existing_goal_chat: Uuid,
    existing_project: Option<Uuid>,
    existing_product: Option<Uuid>,
    existing_contract: &str,
) -> bool {
    existing_actor == ctx.principal_id
        && existing_fingerprint == fingerprint.as_slice()
        && existing_goal_chat == sender.goal_chat_id
        && existing_project == sender.owner_project_id
        && existing_product == sender.owner_product_id
        && existing_contract == sender.contract_version
}

// ───────────────────────────────────────────── 小工具

/// sender 侧 handoff 行查询投影（goal_chat.handoff 受理输入）。
type SenderRowTuple = (
    Uuid,
    Uuid,
    Option<Uuid>,
    Option<Uuid>,
    String,
    Vec<u8>,
    serde_json::Value,
);

async fn load_sender_handoff(
    pool: &PgPool,
    tenant_id: Uuid,
    goal_chat_id: Uuid,
    handoff_id: Uuid,
) -> Result<SenderHandoffRow, CandidateIntakeError> {
    let row: Option<SenderRowTuple> = sqlx::query_as(
        "SELECT goal_chat_id, actor_principal_id, owner_project_id, owner_product_id, \
                    contract_version, fingerprint, package_snapshot \
               FROM goal_chat.handoff \
              WHERE tenant_id = $1 AND goal_chat_id = $2 AND handoff_id = $3",
    )
    .bind(tenant_id)
    .bind(goal_chat_id)
    .bind(handoff_id)
    .fetch_optional(pool)
    .await?;
    let Some((
        row_goal_chat,
        actor_principal_id,
        owner_project_id,
        owner_product_id,
        contract_version,
        fingerprint,
        package_snapshot,
    )) = row
    else {
        return Err(CandidateIntakeError::NotFound("handoff_not_found"));
    };
    if row_goal_chat != goal_chat_id {
        return Err(CandidateIntakeError::NotFound("handoff_not_found"));
    }
    Ok(SenderHandoffRow {
        goal_chat_id: row_goal_chat,
        handoff_id,
        actor_principal_id,
        owner_project_id,
        owner_product_id,
        contract_version,
        fingerprint,
        package_snapshot,
    })
}

fn scope_kind(sender: &SenderHandoffRow) -> &'static str {
    if sender.owner_project_id.is_some() {
        "project"
    } else {
        "product"
    }
}

fn scope_id(sender: &SenderHandoffRow) -> Uuid {
    sender
        .owner_project_id
        .or(sender.owner_product_id)
        .expect("owner-scope XOR is enforced by the database")
}

pub(crate) fn fingerprint_hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}
