-- 0063: TEAM-COLLAB Greenfield —— Project 归属唯一 owning Team + Tenant 复合完整性锚
-- （Idevance/ai-pm；PROJECT-TEAM-OWNERSHIP-MODEL-V1 + Team-wide Collaboration Baseline
--  的落地物理迁移；以当前真实 migration 链为准，不照抄设计稿 SQL）。
--
-- 目标模型（Greenfield，无存量数据：直接改契约，不做回填/双写/兼容层，AGENTS.md 规则 1）：
-- 1) 每个 Project 恰好归属一个 owning Team：core.project.team_id NOT NULL，
--    (tenant_id, team_id) → core.team(tenant_id, id) 复合外键（跨租户归属被 DB 拒绝）。
-- 2) Team / Product 补 (tenant_id, id) 复合唯一锚（此前只有 Project 有
--    uq_project_tenant_id，0001:4178——复用，不重复创建）。
-- 3) Product→Team、TeamMember→Team、ProductMember→Product、Product↔Project Link
--    →Product/Project 补同租户复合外键；既有单列 FK（CASCADE 语义）保留——复合 FK
--    只新增「同租户配对」约束，不取代存在性/CASCADE 约束。
-- 4) project_member 已有复合 FK fk_project_member_tenant_project（0001:7806），复用。
-- 5) 索引：project(team_id, status) 支撑「按 Team 列项目」的主查询模式。
--
-- 授权语义（应用层落地，见 pm-application team_authz / support.rs）：
-- Project 普通读取与协作 = owning Team 的有效人类成员；Product/Project Member 仅承载
-- 责任/分工/汇报；AI/Agent/Runner/Service 不继承 Team-wide 读取（仍走显式授权行）。
-- Project 归属 Team 转移（team_id 变更）属受保护操作：V1 不提供 API，预留字段与审计纪律。

-- 1) Team / Product 复合唯一锚（复合外键的被引用侧）。
ALTER TABLE core.team ADD CONSTRAINT uq_team_tenant_id UNIQUE (tenant_id, id);
ALTER TABLE core.product ADD CONSTRAINT uq_product_tenant_id UNIQUE (tenant_id, id);

-- 2) Project 归属唯一 Team（同租户复合外键；NOT NULL 直接落——无存量数据可回填）。
ALTER TABLE core.project ADD COLUMN team_id uuid NOT NULL;
ALTER TABLE core.project
    ADD CONSTRAINT fk_project_team_tenant
    FOREIGN KEY (tenant_id, team_id) REFERENCES core.team (tenant_id, id);

-- 3) Product→Team 同租户配对。
ALTER TABLE core.product
    ADD CONSTRAINT fk_product_team_tenant
    FOREIGN KEY (tenant_id, team_id) REFERENCES core.team (tenant_id, id);

-- 4) Team Member→Team 同租户配对。
ALTER TABLE core.team_member
    ADD CONSTRAINT fk_team_member_team_tenant
    FOREIGN KEY (tenant_id, team_id) REFERENCES core.team (tenant_id, id);

-- 5) Product Member→Product 同租户配对。
ALTER TABLE core.product_member
    ADD CONSTRAINT fk_product_member_product_tenant
    FOREIGN KEY (tenant_id, product_id) REFERENCES core.product (tenant_id, id);

-- 6) Product↔Project Link 双端同租户配对（Link 不得混合租户身份）。
ALTER TABLE core.product_project_link
    ADD CONSTRAINT fk_product_project_link_product_tenant
    FOREIGN KEY (tenant_id, product_id) REFERENCES core.product (tenant_id, id),
    ADD CONSTRAINT fk_product_project_link_project_tenant
    FOREIGN KEY (tenant_id, project_id) REFERENCES core.project (tenant_id, id);

-- 7) 查询索引：按 owning Team 列项目（Team 上下文列表/可见性主路径）。
CREATE INDEX idx_project_team_status ON core.project (team_id, status);
