-- 0065: 系统租户夹具锚（SYSTEM_TENANT 先例的 TEAM-COLLAB 扩展）。
-- SYSTEM_TENANT（0x10）由 0001 基线种子（0001_baseline.sql:10131）、为 dev-off（auth off 注入主体）与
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

-- ─────────────────────────────────────────────────────────────────────────
-- 夹具惰性 Team 锚：任意租户内取（无则建）名为 'fixture-team' 的锚 Team。
-- 仅供集成测试/本地种子直接 INSERT core.project 时解析同租户 owning Team；
-- 生产代码不得调用。部分唯一索引仅约束 fixture 命名行（不影响业务命名空间），
-- 使函数在并发夹具下依旧幂等。
CREATE UNIQUE INDEX IF NOT EXISTS uq_team_fixture_anchor_name
    ON core.team (tenant_id, name) WHERE (name = 'fixture-team');

CREATE OR REPLACE FUNCTION core.fixture_team_id(p_tenant uuid) RETURNS uuid
LANGUAGE plpgsql AS $fn$
DECLARE
    t uuid;
BEGIN
    SELECT id INTO t FROM core.team
      WHERE tenant_id = p_tenant AND name = 'fixture-team'
      LIMIT 1;
    IF t IS NOT NULL THEN
        RETURN t;
    END IF;
    INSERT INTO core.team (tenant_id, name, description)
    VALUES (p_tenant, 'fixture-team', 'per-tenant fixture anchor (dev/test only)')
    ON CONFLICT (tenant_id, name) WHERE (name = 'fixture-team')
    DO UPDATE SET updated_at = now()
    RETURNING id INTO t;
    RETURN t;
END;
$fn$;
