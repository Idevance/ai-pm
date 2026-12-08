-- 0065: 系统租户夹具锚（SYSTEM_TENANT 先例的 TEAM-COLLAB 扩展）。
-- SYSTEM_TENANT（0x10）由 0019 幂等种子、为 dev-off（auth off 注入主体）与
-- 集成测试夹具共用（AGENTS.md Q6 / auth.rs DEV_OFF_PRINCIPAL）。本迁移在其
-- 内播种唯一「System Team」+ dev-off 人类主体与 Owner 成员行，作为
-- bootstrap / 直接夹具 INSERT 的默认 owning Team 锚。生产租户从不受影响
-- （上游 tid 1:1 镜像建租户，永不等于 SYSTEM_TENANT；dev-off 仅 auth=off 模式注入）。
-- 幂等种子：重复执行无副作用（0001 基线同款惯例）。

-- dev-off 人类主体（auth.rs DEV_OFF_PRINCIPAL = Uuid::from_u128(0x00ff)）。
INSERT INTO core.principal (id, kind, display_name, is_active)
VALUES ('00000000-0000-0000-0000-0000000000ff', 'human', 'dev-off', true)
ON CONFLICT (id) DO NOTHING;

-- System Team（FIXTURE_TEAM = Uuid::from_u128(0x7ea1)）。
INSERT INTO core.team (id, tenant_id, name, description)
VALUES ('00000000-0000-0000-0000-000000007ea1', '00000000-0000-0000-0000-000000000010',
        'System Team', 'System-tenant fixture anchor team (dev/test only)')
ON CONFLICT DO NOTHING;

-- dev-off 为 System Team Owner（夹具 bootstrap_project_owned 路径资格锚）。
INSERT INTO core.team_member (team_id, principal_id, tenant_id, role, granted_by)
VALUES ('00000000-0000-0000-0000-000000007ea1', '00000000-0000-0000-0000-0000000000ff',
        '00000000-0000-0000-0000-000000000010', 'owner', NULL)
ON CONFLICT DO NOTHING;
