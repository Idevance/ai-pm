-- 0090：Git 凭证（SSH Key）统一领域对象 + 作用域归属
--
-- 背景：project_ssh_key 原先只支持 Project 作用域，Product / Team 页面只是
-- 「先选 Project」的代理入口。现升级为同一 Git 凭证对象按 scope 归属：
--   scope_type ∈ project | product | team，scope_id = 对应父级 id。
--   - project 作用域仍填充 project_id（= scope_id），保持既有 FK 与查询兼容；
--   - product / team 作用域 project_id 为 NULL；
--   - 唯一性由 (tenant_id, scope_type, scope_id, label) 与每 scope 至多一个
--     is_default 约束保证；仓库绑定 project_repository.ssh_key_id 不变，
--     解析顺序：仓库显式绑定 → Project 默认 → 关联 Product 默认 → owning Team 默认。
-- 加密 AAD 使用 scope_id：存量 project 行的 scope_id = project_id，密文无需重写。

ALTER TABLE integration.project_ssh_key
    ADD COLUMN scope_type text NOT NULL DEFAULT 'project',
    ADD COLUMN scope_id uuid;

UPDATE integration.project_ssh_key
   SET scope_id = project_id
 WHERE scope_id IS NULL;

ALTER TABLE integration.project_ssh_key
    ALTER COLUMN scope_id SET NOT NULL,
    ALTER COLUMN project_id DROP NOT NULL;

ALTER TABLE integration.project_ssh_key
    ADD CONSTRAINT ck_project_ssh_key_scope_type
        CHECK (scope_type IN ('project', 'product', 'team')),
    ADD CONSTRAINT ck_project_ssh_key_project_scope
        CHECK (scope_type <> 'project' OR (project_id IS NOT NULL AND scope_id = project_id)),
    ADD CONSTRAINT ck_project_ssh_key_non_project_no_project
        CHECK (scope_type = 'project' OR project_id IS NULL);

DROP INDEX IF EXISTS integration.uq_project_ssh_key_default;
DROP INDEX IF EXISTS integration.uq_project_ssh_key_project_label;
DROP INDEX IF EXISTS integration.idx_project_ssh_key_project_status;

CREATE UNIQUE INDEX uq_project_ssh_key_scope_default
    ON integration.project_ssh_key (tenant_id, scope_type, scope_id)
    WHERE is_default;
CREATE UNIQUE INDEX uq_project_ssh_key_scope_label
    ON integration.project_ssh_key (tenant_id, scope_type, scope_id, label);
CREATE INDEX idx_project_ssh_key_scope_status
    ON integration.project_ssh_key (tenant_id, scope_type, scope_id, status);

COMMENT ON COLUMN integration.project_ssh_key.scope_type IS
    'Git credential owner scope: project | product | team';
COMMENT ON COLUMN integration.project_ssh_key.scope_id IS
    'Owner id within scope_type; also the encryption AAD context for private_key_ciphertext';
COMMENT ON COLUMN integration.project_ssh_key.project_id IS
    'Legacy project FK, non-null only when scope_type =''project''';
