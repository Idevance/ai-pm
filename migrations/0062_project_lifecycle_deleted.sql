-- 0062: Project 生命周期补「删除」终态（软删 status='deleted'）。
-- 前序：0048 把状态域收敛为 {active, closed, planning, initializing}（DR-PA-05）。
-- 本迁移把 `deleted` 纳入合法域：DELETE /v1/pm/projects/{id}（Product Owner 守卫，
-- 复用关闭收口事务）落 deleted 终态；可见性与项目列表全链排除（project_visible /
-- repo_lists.list_projects），不可恢复。审计不可硬删纪律不变——行保留，仅状态终态化。
-- 无存量数据约束（AGENTS.md 规则 1）：不做历史数据处置，仅扩状态域。

ALTER TABLE core.project DROP CONSTRAINT ck_project_status;
ALTER TABLE core.project
    ADD CONSTRAINT ck_project_status CHECK (
        (status = ANY (ARRAY['active'::text, 'closed'::text, 'planning'::text,
                             'initializing'::text, 'deleted'::text]))
    );
