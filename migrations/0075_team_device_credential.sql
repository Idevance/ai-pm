-- 0075: 团队级 Harness 凭据（DEV-TASK-084 增量 2）
-- 设计：《团队级 Harness 凭据设计 V1》§4.1（Owner 已确认 2026-12-19，blob 767518bc；
--       dev-ai-om docs/设计/团队级-Harness-凭据-设计-V1-2026-12-19.md，OD-01 方案甲）。
-- 协议记录：IVP-AI-PM-MCP-001（Draft V0.1，通道③ team_credential；对外可观察变更
-- 设备 REST 字段见设计 §4.12）。
--
-- 在 devenv.device 上新增「归属种类」owner_kind 与团队锚 owner_team_id：
-- 不建新表、不造主体（Client Registry 禁重建区：不建 principal 新 kind、不建凭据表）。
-- 团队凭据与个人 cpk_ 同前缀、同解析入口，区别只在归属锚点（团队而不是个人）。
--
-- 恰好一种归属（互斥 CHECK，与 owner_kind 值域 CHECK 并列）：
--   个人归属 = owner_kind='principal' 且 owner_principal_id 非空 且 owner_team_id 为空；
--   团队归属 = owner_kind='team'       且 owner_principal_id 为空 且 owner_team_id 非空。
-- 团队锚用复合外键 (tenant_id, owner_team_id) → core.team (tenant_id, id)
--（复用 0063 的复合唯一锚 uq_team_tenant_id），保证团队与设备同租户；无级联：
-- 仍有团队设备的团队不能删除（设计 §4.6，C-4-4 依据）。
-- 存量行经列默认 'principal' 全部落为个人归属，行为不变；无数据回填（Greenfield）。
-- 既有 fk_device_tenant_owner (tenant_id, owner_principal_id) 在 owner_principal_id
-- 为空（团队归属）时不强制（PostgreSQL MATCH SIMPLE 语义，设计假设 A-2）。

ALTER TABLE devenv.device
    ADD COLUMN owner_kind text NOT NULL DEFAULT 'principal',
    ADD COLUMN owner_team_id uuid;

ALTER TABLE devenv.device ALTER COLUMN owner_principal_id DROP NOT NULL;

-- owner_kind 值域：未知取值一律拒绝入库（解析层另有防御分支：读到未知值视为无效）。
ALTER TABLE devenv.device ADD CONSTRAINT device_owner_kind_allowed
    CHECK (owner_kind IN ('principal', 'team'));

-- 恰好一种归属：两种归属同时为空或同时非空、或与 owner_kind 不匹配 → 拒绝。
ALTER TABLE devenv.device ADD CONSTRAINT device_owner_exclusive
    CHECK (
        (owner_kind = 'principal'
         AND owner_principal_id IS NOT NULL AND owner_team_id IS NULL)
        OR
        (owner_kind = 'team'
         AND owner_principal_id IS NULL AND owner_team_id IS NOT NULL)
    );

ALTER TABLE devenv.device
    ADD CONSTRAINT fk_device_owner_team_tenant
    FOREIGN KEY (tenant_id, owner_team_id) REFERENCES core.team (tenant_id, id);
