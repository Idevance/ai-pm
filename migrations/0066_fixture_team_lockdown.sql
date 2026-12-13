-- 0066: 夹具函数收紧（V1，TEAM-COLLAB-GREENFIELD-002 / DEV-TASK-030）。
--
-- 背景：0065 的 core.fixture_team_id(uuid) 是「测试/本地种子」专用夹具锚
-- （为直接 INSERT core.project 的集成测试解析同租户 owning Team）。本迁移
-- 将其执行面收紧，杜绝「普通运行时主体调用它为任意租户铸造 fixture Team」
-- ——它**不得**成为一般 Tenant 引导 API。
--
-- 措施：
-- 1) REVOKE EXECUTE FROM PUBLIC：缺省任何角色都无执行权（函数属主与显式
--    GRANT 除外）。本仓库部署形态下 pm-api 以迁移角色运行（main.rs 启动即
--    sqlx::migrate），该角色即函数属主、保留执行权（夹具/测试不受影响）；
--    在「迁移角色 ≠ 运行时角色」的部署里，运行时角色自此被数据库层拒绝。
-- 2) 显式声明 SECURITY INVOKER（与 0065 定义一致，防后续改动无声升级为
--    DEFINER 提权）。
--
-- 配套应用层措施（同一 PR）：bootstrap 合成路径的 fixture-team 惰性回退已
-- 移除（bootstrap_inner 不再调用本函数）——运行时代码无任何调用点。

REVOKE EXECUTE ON FUNCTION core.fixture_team_id(uuid) FROM PUBLIC;

ALTER FUNCTION core.fixture_team_id(uuid) SECURITY INVOKER;
