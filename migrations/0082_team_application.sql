-- 0082_team_application.sql
-- DEV-TASK-156：团队申请加入 + Owner 批准流（申请-审批制入队路径，邀请制并存）。
--
-- 契约：docs/开发/任务/DEV-TASK-156-团队申请加入与Owner批准流.md §2（后端 1）。
-- 模型（Greenfield，无存量数据：直接建表，AGENTS.md 规则 1）：
--   - core.team_application：无团队用户对本工作空间团队（V1 一租户一团）
--     提交申请 → Team Owner approve/reject → 批准侧服务层镜像邀请 accept
--     （INSERT team_member(role=member, granted_by=owner) + principal 激活）。
--   - status ∈ {pending, approved, rejected, withdrawn}（小写，区别于邀请域
--     大写枚举——申请是本任务新契约，非 0001 遗留投影）。
--   - message 申请留言可选，长度限 500（应用层收口）。
--   - decided_by / decided_at：Owner 决断留痕（withdraw 不落 decided_*——
--     撤回是申请人自助，非 Owner 决断）。
--   - 部分唯一索引 (team_id, principal_id) WHERE status='pending'：同团队同
--     主体至多一条 pending（防重复申请；应用层 409 application_already_pending
--     与 DB 层执法双闸）。
--   - V1 同租户边界（caller.tenant_id == team.tenant_id）在应用层收口
--     （guard_team 家族惯例）；跨租户申请涉及租户模型演进，不在本任务。

CREATE TABLE core.team_application (
    id uuid DEFAULT gen_random_uuid() NOT NULL,
    team_id uuid NOT NULL,
    principal_id uuid NOT NULL,
    status text DEFAULT 'pending'::text NOT NULL,
    message text,
    decided_by uuid,
    decided_at timestamp with time zone,
    created_at timestamp with time zone DEFAULT now() NOT NULL,
    updated_at timestamp with time zone DEFAULT now() NOT NULL,
    CONSTRAINT team_application_pkey PRIMARY KEY (id),
    CONSTRAINT ck_team_application_status CHECK ((status = ANY (ARRAY['pending'::text, 'approved'::text, 'rejected'::text, 'withdrawn'::text]))),
    CONSTRAINT fk_team_application_team FOREIGN KEY (team_id) REFERENCES core.team(id) ON DELETE CASCADE,
    CONSTRAINT fk_team_application_principal FOREIGN KEY (principal_id) REFERENCES core.principal(id),
    CONSTRAINT fk_team_application_decided_by FOREIGN KEY (decided_by) REFERENCES core.principal(id)
);

-- 防重复 pending：同团队同主体至多一条 pending 申请（契约 §2 部分唯一索引）。
CREATE UNIQUE INDEX uq_team_application_pending
    ON core.team_application USING btree (team_id, principal_id)
    WHERE (status = 'pending'::text);

-- Owner 列 pending（+近期已决）与申请人查自己申请状态（mine）的主查询索引。
CREATE INDEX idx_team_application_team_created
    ON core.team_application (team_id, created_at DESC);
CREATE INDEX idx_team_application_principal_created
    ON core.team_application (principal_id, created_at DESC);
