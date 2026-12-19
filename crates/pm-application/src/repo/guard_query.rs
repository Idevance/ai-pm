//! 跨域锚定守卫 port（任务书批 B 域 11，自 pm-api 各 handler 的同构
//! 「租户内取归属 project_id / 存在性」单查询收口）。
//!
//! 全部语义：租户边界内按 id 锚定归属（不存在/跨租户 → None，HTTP 层一律
//! 404 不泄露存在性）。业务读写在各自域仓储。
use async_trait::async_trait;
use uuid::Uuid;

#[async_trait]
pub trait GuardQueryRepo: Send + Sync {
    async fn task_project_id(
        &self,
        tenant_id: Uuid,
        task_id: Uuid,
    ) -> Result<Option<Uuid>, sqlx::Error>;

    async fn requirement_project_id(
        &self,
        tenant_id: Uuid,
        requirement_id: Uuid,
    ) -> Result<Option<Uuid>, sqlx::Error>;

    async fn plan_project_id(
        &self,
        tenant_id: Uuid,
        plan_id: Uuid,
    ) -> Result<Option<Uuid>, sqlx::Error>;

    async fn interaction_project_id(
        &self,
        tenant_id: Uuid,
        interaction_id: Uuid,
    ) -> Result<Option<Uuid>, sqlx::Error>;

    async fn run_project_id(
        &self,
        tenant_id: Uuid,
        run_id: Uuid,
    ) -> Result<Option<Uuid>, sqlx::Error>;

    /// Issue 归属项目（DEV-TASK-038-SECURITY-04-R1 / R-04-03：ID 级写操作
    /// 可见性前置——不存在/跨租户 → None，HTTP 层统一 404）。
    async fn issue_project_id(
        &self,
        tenant_id: Uuid,
        issue_id: Uuid,
    ) -> Result<Option<Uuid>, sqlx::Error>;

    /// Risk 归属项目（同 [`GuardQueryRepo::issue_project_id`] 口径）。
    async fn risk_project_id(
        &self,
        tenant_id: Uuid,
        risk_id: Uuid,
    ) -> Result<Option<Uuid>, sqlx::Error>;

    /// Blocker 归属项目（同 [`GuardQueryRepo::issue_project_id`] 口径）。
    async fn blocker_project_id(
        &self,
        tenant_id: Uuid,
        blocker_id: Uuid,
    ) -> Result<Option<Uuid>, sqlx::Error>;

    /// 项目存在性（pm_write 任务创建的归属前置）。
    async fn project_exists(&self, tenant_id: Uuid, project_id: Uuid) -> Result<bool, sqlx::Error>;

    /// 任务存在性（pm_write 编辑/决策的归属前置）。
    async fn task_exists(&self, tenant_id: Uuid, task_id: Uuid) -> Result<bool, sqlx::Error>;

    /// 审批单头（decide 校验序第①步：存在性 + 归属 + 状态）。
    async fn approval_head(
        &self,
        tenant_id: Uuid,
        approval_id: Uuid,
    ) -> Result<Option<(Uuid, String)>, sqlx::Error>;

    /// 审批单当前状态与裁决时刻（并发输家的回读）。
    async fn approval_decision_row(
        &self,
        approval_id: Uuid,
    ) -> Result<Option<(String, Option<chrono::DateTime<chrono::Utc>>)>, sqlx::Error>;

    /// 项目行租户归属（ai_team_policies / ai_roles 的项目边界；不存在 → None）。
    async fn project_tenant(&self, project_id: Uuid) -> Result<Option<Uuid>, sqlx::Error>;

    /// 仓库存在性（租户边界）。
    async fn repository_exists(
        &self,
        tenant_id: Uuid,
        repository_id: Uuid,
    ) -> Result<bool, sqlx::Error>;

    /// 设备属主（租户边界；凭据管理权判定输入）。
    async fn device_owner(
        &self,
        tenant_id: Uuid,
        device_id: Uuid,
    ) -> Result<Option<Uuid>, sqlx::Error>;

    /// 设备归属三元组（DEV-TASK-084：`(owner_kind, owner_principal_id,
    /// owner_team_id)`；团队归属设备 owner_principal_id 为 NULL）。凭据管理守卫
    /// 按归属种类分流（个人 owner / 团队 Owner / 租户 Owner 兜底撤销）。
    async fn device_ownership(
        &self,
        tenant_id: Uuid,
        device_id: Uuid,
    ) -> Result<Option<(String, Option<Uuid>, Option<Uuid>)>, sqlx::Error>;

    /// 发现问题存在性（租户 + 会话边界）。
    async fn discovery_question_exists(
        &self,
        tenant_id: Uuid,
        session_id: Uuid,
        question_id: Uuid,
    ) -> Result<bool, sqlx::Error>;

    /// 项目已发布文档修订 id 列表（documents 批量处理范围）。
    async fn published_document_revision_ids(
        &self,
        tenant_id: Uuid,
        project_id: Uuid,
    ) -> Result<Vec<Uuid>, sqlx::Error>;
}
