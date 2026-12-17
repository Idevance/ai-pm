-- ============================================================================
-- 0068: Product PC (PC = Product Cognition) 物理schema —— pcprod.* 19表
--（DEV-TASK-066 / WP1-A；中央设计权威 dev-ai-om
--   docs/designs/PRODUCT-PC-PHYSICAL-SCHEMA-DESIGN-V1-2026-12-16.md
--   §§3–8、12（P1-01~P1-10）、15.1–15.8；WP-1/WP-2 实施任务包 WP1-A；
--   Owner 2026-12-16 授权 WP1-A~E，钉定基线 f040e94126f29132b48e8d1fde293a328c12ec42，
--   授权时迁移头 0066 → 原取号 0067；2026-12-17 #65 先行合入占用 0067
--   （0067_retire_kb_pc_projc.sql），本迁移随 PR #64 rebase 至 master
--   24e1d6b0（#66 后）顺移取号 0068；DDL 业务逻辑不变）。
--
-- WP1-A 复审定向修正（2026-12-16，PR #64 Owner 授权，四项）：
--   FIX-1 成员锚定触发器 DELETE 分支以 OLD 为锚（原实现无条件用 NEW，DELETE 时
--        NEW 为 NULL，连 draft 提案的成员删除也误拒）；
--   FIX-2 approval_decision 进入 approved/rejected 终态后整行冻结（原实现同
--        状态下仍可改 decided_by / decided_at / decision_reason）；
--   FIX-3 cognition_version 发布门完整化（见裁决 7）：approved proposal +
--        approved 审批行 + hash / expected version 一致 + publisher 为 owning
--        Team active human member（publication_receipt.published_by 同门）；
--   FIX-4 write_operation 完整状态机（见裁决 9）。
--
-- WP1-A 全量缺陷修复与最终复验轮（2026-12-16，同分支原位修订，PR #64 Draft）：
--   F-05 publication_receipt 关联真实性触发器（回执必须与所引 Version /
--        Proposal 逐字段绑定：proposal_id = version.source_proposal_id、
--        snapshot_hash / published_by 与 Version 一致、proposal_content_hash
--        与 Proposal 冻结哈希一致；幂等键派生 CHECK
--        pcprod-publish:{proposal_id}，§15.2「caller 不可自选」）；
--   F-06 write_operation 身份锚不可变触发器（operation_id / command /
--        expected_content_hash / request_fingerprint / created_by 与所有权锚
--        (tenant_id, product_id, id) / created_at 任何状态不可改写；仅状态机
--        进度/结果列可演进）；
--   F-08 补全：审批行 INSERT 强制决策字段全 NULL（pending 与 decided_* 互斥）；
--        终态化时复核提案仍处 submitted 且 hash / expected 锚未漂移（不得对
--        withdrawn / expired 等非 submitted 提案作出决定）；
--   F-07 DB 侧边界：发布门触发器内部锁序 core.product FOR UPDATE → proposal
--        FOR SHARE → approval FOR SHARE（§15.1 全局锁序步骤 3→5→6 的子序，
--        不发明新锁序）；成员锚定 / 审批锚定读提案加 FOR SHARE 钉定状态窗口
--        （F-14）。Team / Team Member / Principal 的 FOR SHARE 屏障（§15.1
--        步骤 1–2）与 write-operation / 幂等编排（步骤 4）及完整事务锁序仍属
--        WP1-C 应用事务编排，本迁移不实现、不虚称完成；
--   F-09 proposer_kind / creator_kind 与 principal.kind 的一致性核验从仅
--        INSERT 扩展到 UPDATE（draft 阶段不得改写冒充人类提案人）；
--   F-10 proposal created_by / created_at 任意状态不可变；submitted_at 一经
--        写入即冻结（提交时点锚不可重排/抹除）；
--   F-11 对象 / 关系禁止自我承接（superseded_by_id ≠ 自身 id）；
--   F-12 document 稳定身份冻结（§15.5：doc_key / canonical_path / 所有权锚
--        不可改写；被修订引用的行由复合 FK 阻止删除）；
--   F-13 cognition_version 版本号连续性入库门（version_no = 当前 head + 1，
--        与 expected-version CAS 互证，杜绝跳号/重排版本序列）；
--   F-14 上述触发器内提案状态读取的并发窗口以 FOR SHARE 钉定：并发
--        submit / withdraw / expire / terminalize 不再可能交错胜出（READ
--        COMMITTED 下「读 draft / 并行提交 / 落成员」窗口关闭）。
--
-- WP1-A 独立审计后同轮追加修复（2026-12-16）：
--   F-15 cognition_object / cognition_relationship 行 id 与所有权锚
--        (tenant_id, product_id) 冻结；自我承接比较改以 NEW.id 判定——
--        关闭「同语句换写行 id 使 OLD.id 比较失效」的自承接绕过；
--   F-16 write_operation 预留门（trg_write_op_insert_pending）：账本行
--        只能以 pending 创建，禁止直插伪造 git_committed / completed /
--        failed / abandoned 终态行（与审批行「必须建为 pending」同一
--        处置口径）；
--   锁强度对账（审计 CONCERN）：中央设计 §15.1 步骤 5/6 的 Proposal /
--        Approval row FOR UPDATE 属 WP1-C 应用事务编排；本迁移触发器侧
--        对同一行取 FOR SHARE 作读钉定（同事务内自兼容；FOR SHARE 亦
--        阻断并发 UPDATE/DELETE，钉定语义成立），两者分层而非替代，
--        不构成对 §15.1 的偏离。
--
-- 边界（任务契约 Non-goals）：
--   * 不改 legacy pc.* / projc.* / ai.cognition_item（A10）；本迁移只新建 pcprod
--     schema 内对象，对既有 schema 零 ALTER。
--   * 不建 Product PC 专属 audit / outbox 表（A10 / P1-09）：复用
--     governance.tenant_audit_log 与 integration.outbox_event（0016 已使
--     project_id 可空）；运行期 worker 适配属 WP1-D。
--   * 不含 API/命令/读端口/PCGIT 运行时（WP1-B/C/D/E、WP-2 另行授权）。
--
-- 关键物理裁决（均为设计文档明文，非自创；实现层取舍见执行报告）：
--   1) 表名 document / document_revision（§15.5/§15.7 + 准备审查 F-01 修正；
--      不建 object_document 平行对，A2）。
--   2) Git 是 Markdown 正文的唯一权威（P1-04/§15.7）：document_revision 只存
--      不可变 revision 元数据 + 精确 Git 定位（git_commit_sha / canonical_path /
--      content_hash），**无 content 正文列**（A9）；legacy pc.document_revision
--      的 PostgreSQL 正文列是已记录偏差，不带入 pcprod。
--   3) 所有权锚 = (tenant_id, product_id) 复合外键 → core.product(tenant_id,id)
--      （P1-01：0063 的 uq_product_tenant_id）；全部 19 表逐一挂锚（A3）；
--      子表复合外键钉「同租户 + 同 Product + 精确父行」（§4.2，UUID 单列 FK 不够）。
--      可选 origin_project_id 仅溯源（cognition_object 一处；§3.1「provenance
--      only」），不进任何所有权键；Product PC 不要求 project 锚（原则 5）。
--   4) 版本 = Product 级完整快照，行级不可变（A7/A8）：cognition_version 无
--      status 列（legacy 的 published→archived 状态迁移不带入；head 恒取已发布
--      version_no 最大者，§3.2/O-4）。每个提案至多产出一个成功版本 + 一张回执
--      （§15.2 双 UNIQUE）。发布新版本要求 core.product.status='normal'
--      （库层触发器兜底；suspended/resuming/archived 拒绝，A8）；归档不清史：
--      Product FK 一律 NO ACTION/RESTRICT，无级联删除（§4.4/O-5）。
--   5) 精确 revision 引用与版本成员完整（A5/A6）：version/proposal 成员表按
--      object/relationship 分表（原则 4，无多态 FK 后门）；关系修订入版要求
--      两端精确修订同为该版本成员（DEFERRED 约束触发器，0001:314/7064 同款，
--      允许同事务内端点成员后置补齐）。
--   6) 不可变历史（A7）：object/document/relationship revision、version、版本
--      成员、approval_decision、publication_receipt 全部 append-only
--      （UPDATE/DELETE 拒绝）；提交后 proposal 内容锚 + 成员集冻结（成员锚定
--      按 TG_OP 取 OLD/NEW，FIX-1）；approval_decision 每提案恰一行（§15.2
--      全唯一）、pending→approved/rejected 单向；进入终态后整行冻结，同状态
--      下改 decided_by / decided_at / decision_reason 同样拒绝（FIX-2）。
--   7) 人类审批/发布门（§3.4/§15.2 覆盖矩阵「不得以 caller 供给 flag 冒充人类」）：
--      approval_decision 终态化时库层核验 decided_by 对应 core.principal.kind
--      ='human' 且 is_active，且为该 Product owning Team 的有效 core.team_member
--      ——一切以权威表事实为准，无调用方可写 kind 列。object_revision.creator_kind /
--      proposal.proposer_kind 与 principal.kind 的一致性同样库层核验。
--      cognition_version 直插发布门完整化（FIX-3，§3.4/§15.2/§6.1）：source
--      proposal 须处于 approved（状态机单向到达，蕴含提交冻结），恰有 approved
--      审批行，且 proposal 冻结 hash / expected version 与审批行冻结值一致，
--      expected_version_no 等于当前已发布 head（0 = 尚无已发布版本，CAS），
--      publisher 为 owning Team active human member（共享实现
--      assert_active_human_team_member；publication_receipt.published_by 同门）；
--      core.product 行 FOR UPDATE = §15.1 每 Product 发布互斥锁，head CAS 在
--      锁下求值。审批行创建即须钉定 proposal 的 hash 与 expected version。
--      AI/service principal 不得成为有效审批人/publisher；AI/service 仍可起草
--      提案（库层不拒起草，只拒确认与发布）。
--   8) 提案状态机：0034 同款 allowlist（draft→{submitted,withdrawn}；
--      submitted→{approved,rejected,withdrawn,expired}；approved→{applied,failed}；
--      其余终态），与 §15.2 一致。
--   9) write_operation：pending→git_committed→completed/failed/abandoned 账本
--      （§15.7；完整 allowlist 状态机，FIX-4：failed/completed/abandoned 三终态
--      整行冻结；禁止 pending→completed 直达与 git_committed→pending 回退；
--      非终态同状态回填 git_commit_sha / retry_count / last_error 放行）；命令
--      枚举按 0032 的「域前缀」惯例取 pcprod_*；request_fingerprint 列随 0032
--      惯例（发布幂等键 = 服务端派生 pcprod-publish:{proposal_id}，§15.2——键值
--      生成属 WP1-C，本迁移只提供 UNIQUE (tenant_id,product_id,operation_id)）。
--  10) 索引 = §15.6 查询-索引矩阵（B-tree 唯一键即完整性不变量；不引入
--      GIN/trigram/vector —— WP-3 范围，A4）。
--  11) 对象类型字典：P1-05 冻结的 14 个 Product 语义类型键直接落 CHECK 约束
--      （受控 schema 注册表；增类/重分类 = 中央设计变更 + 迁移）。单例
--      product_profile / product_vision 部分唯一索引按 §15.6。
--      relationship 类型目录未冻结（P1-05 结语），本迁移不对
--      relationship_type_key 加枚举约束。
--
-- 语义说明（与 legacy pc.* 的刻意差异，均为设计明文或 Greenfield 收敛）：
--   * cognition_version 去掉 status 列（见 4)；published_by/published_at 对应
--     legacy confirmed_by/confirmed_at，命名对齐 §3.2「publication」语境。
--   * relationship 仅 PC↔PC 同 Product 内（§3.3）；legacy 的 *_ext_* 跨域端点列
--     不带入——跨域引用走 source_reference/evidence（§3.5）。
--   * 关系修订的可选 Markdown 绑定（§15.7「Relationship Markdown remains
--     optional」）：document_id/document_revision_id 成对可空 CHECK。
-- ============================================================================

CREATE SCHEMA pcprod;

-- ══════════════════════════════════════════════════════════════════════════
-- 3.1 文档身份与不可变文档修订（P1-04/§15.5/§15.7）
-- ══════════════════════════════════════════════════════════════════════════

CREATE TABLE pcprod.document (
    id uuid DEFAULT gen_random_uuid() NOT NULL,
    tenant_id uuid NOT NULL,
    product_id uuid NOT NULL,
    doc_key text NOT NULL,
    canonical_path text NOT NULL,
    created_at timestamp with time zone DEFAULT now() NOT NULL,
    CONSTRAINT ck_document_doc_key_nonempty CHECK (length(btrim(doc_key)) > 0),
    CONSTRAINT ck_document_canonical_path_nonempty CHECK (length(btrim(canonical_path)) > 0)
);

ALTER TABLE pcprod.document ADD CONSTRAINT document_pkey PRIMARY KEY (tenant_id, product_id, id);
ALTER TABLE pcprod.document ADD CONSTRAINT fk_document_product_tenant
    FOREIGN KEY (tenant_id, product_id) REFERENCES core.product (tenant_id, id);

CREATE TABLE pcprod.document_revision (
    id uuid DEFAULT gen_random_uuid() NOT NULL,
    tenant_id uuid NOT NULL,
    product_id uuid NOT NULL,
    document_id uuid NOT NULL,
    revision_no integer NOT NULL,
    git_commit_sha text NOT NULL,
    canonical_path text NOT NULL,
    content_hash text NOT NULL,
    created_by uuid NOT NULL,
    created_at timestamp with time zone DEFAULT now() NOT NULL,
    CONSTRAINT document_revision_revision_no_check CHECK (revision_no >= 1),
    CONSTRAINT ck_document_revision_git_sha CHECK (length(btrim(git_commit_sha)) > 0),
    CONSTRAINT ck_document_revision_hash CHECK (length(btrim(content_hash)) > 0)
    -- 刻意无 content 正文列：Git（PCGIT 专用根）是 Markdown 正文唯一权威，
    -- 本行只存精确不可变定位（§15.7；A9）。
);

ALTER TABLE pcprod.document_revision
    ADD CONSTRAINT document_revision_pkey PRIMARY KEY (tenant_id, product_id, document_id, id);
ALTER TABLE pcprod.document_revision
    ADD CONSTRAINT uq_document_revision_no UNIQUE (tenant_id, product_id, document_id, revision_no);
ALTER TABLE pcprod.document_revision ADD CONSTRAINT fk_document_revision_product_tenant
    FOREIGN KEY (tenant_id, product_id) REFERENCES core.product (tenant_id, id);
ALTER TABLE pcprod.document_revision ADD CONSTRAINT fk_document_revision_document
    FOREIGN KEY (tenant_id, product_id, document_id)
    REFERENCES pcprod.document (tenant_id, product_id, id);

COMMENT ON TABLE pcprod.document_revision IS
    'Product PC 文档修订不可变元数据：精确 Git commit/path/content_hash 定位（§15.7）；正文权威在 Git（PCGIT），PostgreSQL 无正文副本（A9/P1-04）。';

-- ══════════════════════════════════════════════════════════════════════════
-- 3.1 认知对象身份与不可变修订
-- ══════════════════════════════════════════════════════════════════════════

-- P1-05 冻结的 14 个 Product 语义类型键（§15.3）。
CREATE TABLE pcprod.cognition_object (
    id uuid DEFAULT gen_random_uuid() NOT NULL,
    tenant_id uuid NOT NULL,
    product_id uuid NOT NULL,
    object_type text NOT NULL,
    object_key text NOT NULL,
    display_name text NOT NULL,
    lifecycle_status text DEFAULT 'draft'::text NOT NULL,
    origin_project_id uuid,
    current_revision_id uuid,
    superseded_by_id uuid,
    created_by uuid NOT NULL,
    updated_by uuid,
    created_at timestamp with time zone DEFAULT now() NOT NULL,
    updated_at timestamp with time zone DEFAULT now() NOT NULL,
    deprecated_at timestamp with time zone,
    CONSTRAINT ck_object_type CHECK ((object_type = ANY (ARRAY[
        'product_profile'::text, 'product_vision'::text,
        'business_domain'::text, 'business_capability'::text,
        'feature_module'::text, 'feature'::text,
        'actor'::text, 'scenario'::text, 'business_process'::text,
        'page'::text, 'interaction'::text,
        'domain_object'::text, 'business_rule'::text,
        'product_decision'::text]))),
    CONSTRAINT ck_object_lifecycle CHECK ((lifecycle_status = ANY (ARRAY[
        'identity'::text, 'draft'::text, 'active'::text,
        'deprecated'::text, 'superseded'::text])))
    -- origin_project_id：可选溯源引用（§3.1 provenance only），复合 FK 钉同租户；
    -- 不在任何所有权键/唯一键中（原则 5：绝不成为 Product owner 锚）。
);

ALTER TABLE pcprod.cognition_object
    ADD CONSTRAINT cognition_object_pkey PRIMARY KEY (tenant_id, product_id, id);
ALTER TABLE pcprod.cognition_object
    ADD CONSTRAINT uq_object_key UNIQUE (tenant_id, product_id, object_key);
ALTER TABLE pcprod.cognition_object ADD CONSTRAINT fk_object_product_tenant
    FOREIGN KEY (tenant_id, product_id) REFERENCES core.product (tenant_id, id);
ALTER TABLE pcprod.cognition_object ADD CONSTRAINT fk_object_origin_project_tenant
    FOREIGN KEY (tenant_id, origin_project_id) REFERENCES core.project (tenant_id, id);
ALTER TABLE pcprod.cognition_object ADD CONSTRAINT fk_object_creator
    FOREIGN KEY (created_by) REFERENCES core.principal (id);
ALTER TABLE pcprod.cognition_object ADD CONSTRAINT fk_object_updater
    FOREIGN KEY (updated_by) REFERENCES core.principal (id);
-- 自引用（superseded 承接对象必须同 Product 同租户）。
ALTER TABLE pcprod.cognition_object ADD CONSTRAINT fk_object_superseded_by
    FOREIGN KEY (tenant_id, product_id, superseded_by_id)
    REFERENCES pcprod.cognition_object (tenant_id, product_id, id);

-- §15.6 单例：product_profile / product_vision 每 Product 至多一个非终态实例。
CREATE UNIQUE INDEX uq_object_singleton ON pcprod.cognition_object
    USING btree (tenant_id, product_id, object_type)
    WHERE (object_type = ANY (ARRAY['product_profile'::text, 'product_vision'::text])
           AND lifecycle_status <> ALL (ARRAY['deprecated'::text, 'superseded'::text]));

-- §15.6 按 类型/状态 列对象（updated_at DESC 主查询路径）。
CREATE INDEX idx_object_type_state ON pcprod.cognition_object
    USING btree (tenant_id, product_id, object_type, lifecycle_status, updated_at DESC, id);

CREATE TABLE pcprod.object_revision (
    id uuid DEFAULT gen_random_uuid() NOT NULL,
    tenant_id uuid NOT NULL,
    product_id uuid NOT NULL,
    object_id uuid NOT NULL,
    revision_no integer NOT NULL,
    content_hash text NOT NULL,
    schema_version text,
    document_id uuid NOT NULL,
    document_revision_id uuid NOT NULL,
    change_summary text,
    source_context text,
    creator_kind text NOT NULL,
    created_by uuid NOT NULL,
    created_at timestamp with time zone DEFAULT now() NOT NULL,
    CONSTRAINT object_revision_revision_no_check CHECK (revision_no >= 1),
    CONSTRAINT ck_object_revision_creator_kind CHECK ((creator_kind = ANY (ARRAY[
        'human'::text, 'dev_agent'::text, 'ai_pm'::text, 'service'::text]))),
    CONSTRAINT ck_object_revision_hash CHECK (length(btrim(content_hash)) > 0)
);

ALTER TABLE pcprod.object_revision
    ADD CONSTRAINT object_revision_pkey PRIMARY KEY (tenant_id, product_id, id);
-- 对象本地修订号唯一（§3.1）+ 精确修订引用被引用侧（§4.2）。
ALTER TABLE pcprod.object_revision
    ADD CONSTRAINT uq_object_revision_no UNIQUE (tenant_id, product_id, object_id, revision_no);
ALTER TABLE pcprod.object_revision
    ADD CONSTRAINT uq_object_revision_identity UNIQUE (tenant_id, product_id, object_id, id);
ALTER TABLE pcprod.object_revision ADD CONSTRAINT fk_object_revision_product_tenant
    FOREIGN KEY (tenant_id, product_id) REFERENCES core.product (tenant_id, id);
ALTER TABLE pcprod.object_revision ADD CONSTRAINT fk_object_revision_object
    FOREIGN KEY (tenant_id, product_id, object_id)
    REFERENCES pcprod.cognition_object (tenant_id, product_id, id);
ALTER TABLE pcprod.object_revision ADD CONSTRAINT fk_object_revision_document
    FOREIGN KEY (tenant_id, product_id, document_id)
    REFERENCES pcprod.document (tenant_id, product_id, id);
-- 精确文档修订钉定：被引修订必须属于同一 (tenant, product, document)（§15.5）。
ALTER TABLE pcprod.object_revision ADD CONSTRAINT fk_object_revision_document_revision
    FOREIGN KEY (tenant_id, product_id, document_id, document_revision_id)
    REFERENCES pcprod.document_revision (tenant_id, product_id, document_id, id);
ALTER TABLE pcprod.object_revision ADD CONSTRAINT fk_object_revision_creator
    FOREIGN KEY (created_by) REFERENCES core.principal (id);

-- 回指：对象当前修订指针（可变工作指针，绝不作为发布证明，P-2/§3.2）。
-- 引用列 (tenant_id, product_id, id, current_revision_id)：自 id 即 object 维度，
-- 钉定「当前修订属于本对象」。
ALTER TABLE pcprod.cognition_object ADD CONSTRAINT fk_object_current_revision
    FOREIGN KEY (tenant_id, product_id, id, current_revision_id)
    REFERENCES pcprod.object_revision (tenant_id, product_id, object_id, id);

-- §15.6 取对象最新修订（UNIQUE ASC 索引反向扫描即 DESC 路径，不建重复索引）。

-- ══════════════════════════════════════════════════════════════════════════
-- 3.3 关系身份（V1：仅 PC↔PC 同 Product 内；先建身份表，修订表随后回指）
-- ══════════════════════════════════════════════════════════════════════════

CREATE TABLE pcprod.cognition_relationship (
    id uuid DEFAULT gen_random_uuid() NOT NULL,
    tenant_id uuid NOT NULL,
    product_id uuid NOT NULL,
    relationship_type_key text NOT NULL,
    lifecycle_status text DEFAULT 'identity'::text NOT NULL,
    source_object_id uuid NOT NULL,
    target_object_id uuid NOT NULL,
    current_revision_id uuid,
    superseded_by_id uuid,
    created_by uuid NOT NULL,
    updated_by uuid,
    created_at timestamp with time zone DEFAULT now() NOT NULL,
    updated_at timestamp with time zone DEFAULT now() NOT NULL,
    CONSTRAINT ck_relationship_lifecycle CHECK ((lifecycle_status = ANY (ARRAY[
        'identity'::text, 'draft'::text, 'active'::text,
        'deprecated'::text, 'superseded'::text])))
    -- relationship_type_key 目录未冻结（P1-05 结语）：不加枚举约束，
    -- 目录收编属中央设计变更。
);

ALTER TABLE pcprod.cognition_relationship
    ADD CONSTRAINT cognition_relationship_pkey PRIMARY KEY (tenant_id, product_id, id);
ALTER TABLE pcprod.cognition_relationship ADD CONSTRAINT fk_relationship_product_tenant
    FOREIGN KEY (tenant_id, product_id) REFERENCES core.product (tenant_id, id);
ALTER TABLE pcprod.cognition_relationship ADD CONSTRAINT fk_relationship_source
    FOREIGN KEY (tenant_id, product_id, source_object_id)
    REFERENCES pcprod.cognition_object (tenant_id, product_id, id);
ALTER TABLE pcprod.cognition_relationship ADD CONSTRAINT fk_relationship_target
    FOREIGN KEY (tenant_id, product_id, target_object_id)
    REFERENCES pcprod.cognition_object (tenant_id, product_id, id);
ALTER TABLE pcprod.cognition_relationship ADD CONSTRAINT fk_relationship_creator
    FOREIGN KEY (created_by) REFERENCES core.principal (id);
ALTER TABLE pcprod.cognition_relationship ADD CONSTRAINT fk_relationship_updater
    FOREIGN KEY (updated_by) REFERENCES core.principal (id);
ALTER TABLE pcprod.cognition_relationship ADD CONSTRAINT fk_relationship_superseded_by
    FOREIGN KEY (tenant_id, product_id, superseded_by_id)
    REFERENCES pcprod.cognition_relationship (tenant_id, product_id, id);

-- 活跃身份唯一（legacy uq_pc_relationship_identity 同款语义，Product 维度）。
CREATE UNIQUE INDEX uq_relationship_identity ON pcprod.cognition_relationship
    USING btree (tenant_id, product_id, relationship_type_key, source_object_id, target_object_id)
    WHERE (lifecycle_status = ANY (ARRAY['identity'::text, 'draft'::text, 'active'::text]));

CREATE TABLE pcprod.relationship_revision (
    id uuid DEFAULT gen_random_uuid() NOT NULL,
    tenant_id uuid NOT NULL,
    product_id uuid NOT NULL,
    relationship_id uuid NOT NULL,
    revision_no integer NOT NULL,
    relationship_type_key text NOT NULL,
    directionality text NOT NULL,
    source_object_id uuid NOT NULL,
    source_object_revision_id uuid NOT NULL,
    target_object_id uuid NOT NULL,
    target_object_revision_id uuid NOT NULL,
    properties jsonb DEFAULT '{}'::jsonb NOT NULL,
    change_summary text,
    document_id uuid,
    document_revision_id uuid,
    content_hash text NOT NULL,
    created_by uuid NOT NULL,
    created_at timestamp with time zone DEFAULT now() NOT NULL,
    CONSTRAINT relationship_revision_revision_no_check CHECK (revision_no >= 1),
    CONSTRAINT ck_rel_revision_directionality
        CHECK ((directionality = ANY (ARRAY['directed'::text, 'undirected'::text]))),
    CONSTRAINT ck_rel_revision_doc_pair
        CHECK (((document_id IS NULL) = (document_revision_id IS NULL))),
    CONSTRAINT ck_rel_revision_hash CHECK (length(btrim(content_hash)) > 0)
    -- V1 仅 PC↔PC 同 Product 内关系（§3.3）：两端均为 pcprod.cognition_object
    -- 精确修订（复合 FK），无跨域 ext 端点列；跨域引用走 source_reference。
);

ALTER TABLE pcprod.relationship_revision
    ADD CONSTRAINT relationship_revision_pkey PRIMARY KEY (tenant_id, product_id, id);
ALTER TABLE pcprod.relationship_revision
    ADD CONSTRAINT uq_rel_revision_no UNIQUE (tenant_id, product_id, relationship_id, revision_no);
ALTER TABLE pcprod.relationship_revision
    ADD CONSTRAINT uq_rel_revision_identity UNIQUE (tenant_id, product_id, relationship_id, id);
ALTER TABLE pcprod.relationship_revision ADD CONSTRAINT fk_rel_revision_product_tenant
    FOREIGN KEY (tenant_id, product_id) REFERENCES core.product (tenant_id, id);
ALTER TABLE pcprod.relationship_revision ADD CONSTRAINT fk_rel_revision_rel
    FOREIGN KEY (tenant_id, product_id, relationship_id)
    REFERENCES pcprod.cognition_relationship (tenant_id, product_id, id);
-- 端点精确修订：复合 FK 同时证明「同租户 + 同 Product + 该修订属于该端点对象」。
ALTER TABLE pcprod.relationship_revision ADD CONSTRAINT fk_rel_revision_source
    FOREIGN KEY (tenant_id, product_id, source_object_id, source_object_revision_id)
    REFERENCES pcprod.object_revision (tenant_id, product_id, object_id, id);
ALTER TABLE pcprod.relationship_revision ADD CONSTRAINT fk_rel_revision_target
    FOREIGN KEY (tenant_id, product_id, target_object_id, target_object_revision_id)
    REFERENCES pcprod.object_revision (tenant_id, product_id, object_id, id);
ALTER TABLE pcprod.relationship_revision ADD CONSTRAINT fk_rel_revision_creator
    FOREIGN KEY (created_by) REFERENCES core.principal (id);
ALTER TABLE pcprod.relationship_revision ADD CONSTRAINT fk_rel_revision_document
    FOREIGN KEY (tenant_id, product_id, document_id)
    REFERENCES pcprod.document (tenant_id, product_id, id);
ALTER TABLE pcprod.relationship_revision ADD CONSTRAINT fk_rel_revision_document_revision
    FOREIGN KEY (tenant_id, product_id, document_id, document_revision_id)
    REFERENCES pcprod.document_revision (tenant_id, product_id, document_id, id);

-- 回指：关系当前修订指针（自 id 即 relationship 维度，钉定归属）。
ALTER TABLE pcprod.cognition_relationship ADD CONSTRAINT fk_relationship_current_revision
    FOREIGN KEY (tenant_id, product_id, id, current_revision_id)
    REFERENCES pcprod.relationship_revision (tenant_id, product_id, relationship_id, id);

-- ══════════════════════════════════════════════════════════════════════════
-- 3.4 提案（身份聚合；先建，版本/回执随后回指）
-- ══════════════════════════════════════════════════════════════════════════

CREATE TABLE pcprod.proposal (
    id uuid DEFAULT gen_random_uuid() NOT NULL,
    tenant_id uuid NOT NULL,
    product_id uuid NOT NULL,
    title text NOT NULL,
    rationale text NOT NULL,
    origin_kind text NOT NULL,
    source_id uuid,
    governance_level text NOT NULL,
    risk_level text DEFAULT 'medium'::text NOT NULL,
    confidence text DEFAULT 'medium'::text NOT NULL,
    expected_version_no bigint NOT NULL,
    proposal_content_hash text NOT NULL,
    status text DEFAULT 'draft'::text NOT NULL,
    proposer_kind text NOT NULL,
    created_by uuid NOT NULL,
    submitted_at timestamp with time zone,
    created_at timestamp with time zone DEFAULT now() NOT NULL,
    updated_at timestamp with time zone DEFAULT now() NOT NULL,
    CONSTRAINT ck_proposal_origin_kind CHECK ((origin_kind = ANY (ARRAY[
        'ai_agent'::text, 'kb_memory'::text, 'manual_input'::text,
        'requirement_change'::text, 'conflict_resolution'::text]))),
    CONSTRAINT ck_proposal_governance_level
        CHECK ((governance_level = ANY (ARRAY['L1'::text, 'L2'::text]))),
    CONSTRAINT ck_proposal_risk_level CHECK ((risk_level = ANY (ARRAY[
        'low'::text, 'medium'::text, 'high'::text, 'critical'::text]))),
    CONSTRAINT ck_proposal_confidence CHECK ((confidence = ANY (ARRAY[
        'high'::text, 'medium'::text, 'low'::text]))),
    CONSTRAINT ck_proposal_expected_version_no CHECK (expected_version_no >= 0),
    CONSTRAINT ck_proposal_status CHECK ((status = ANY (ARRAY[
        'draft'::text, 'submitted'::text, 'approved'::text, 'rejected'::text,
        'withdrawn'::text, 'expired'::text, 'applied'::text, 'failed'::text]))),
    CONSTRAINT ck_proposal_proposer_kind CHECK ((proposer_kind = ANY (ARRAY[
        'human'::text, 'dev_agent'::text, 'ai_pm'::text, 'service'::text]))),
    CONSTRAINT ck_proposal_hash CHECK (length(btrim(proposal_content_hash)) > 0),
    -- 提交锚：所有严格处于提交后阶段的行必带 submitted_at（提交时点由
    -- guard_proposal_transition 在 draft→submitted 时强制写入）；
    -- withdrawn 容许来自 draft（未提交即弃置，submitted_at 为空）。
    CONSTRAINT ck_proposal_submit_anchor CHECK (
        status NOT IN ('submitted'::text, 'approved'::text, 'rejected'::text,
                       'expired'::text, 'applied'::text, 'failed'::text)
        OR (submitted_at IS NOT NULL))
    -- AI/service 可起草/提交提案（库层不设身份门）；人类确认门在 approval_decision
    -- 与发布路径（§3.4）。expected_version_no = 提交时所依据的当前已发布版本号
    -- （0 = 尚无已发布版本；发布时 CAS 属 WP1-C 运行时语义，§6.1）。
);

ALTER TABLE pcprod.proposal ADD CONSTRAINT proposal_pkey PRIMARY KEY (tenant_id, product_id, id);
ALTER TABLE pcprod.proposal ADD CONSTRAINT fk_proposal_product_tenant
    FOREIGN KEY (tenant_id, product_id) REFERENCES core.product (tenant_id, id);
ALTER TABLE pcprod.proposal ADD CONSTRAINT fk_proposal_creator
    FOREIGN KEY (created_by) REFERENCES core.principal (id);

-- §15.6 提案收件箱主查询路径。
CREATE INDEX idx_proposal_inbox ON pcprod.proposal
    USING btree (tenant_id, product_id, status, created_at DESC, id);

-- ══════════════════════════════════════════════════════════════════════════
-- 3.2 Product 级版本（完整快照）与精确版本成员
--（物理建表顺序在 3.4 提案之后：cognition_version.source_proposal_id 需先有
--  被引用侧唯一键；节号对应设计文档章节，非建表顺序。）
-- ══════════════════════════════════════════════════════════════════════════

CREATE TABLE pcprod.cognition_version (
    id uuid DEFAULT gen_random_uuid() NOT NULL,
    tenant_id uuid NOT NULL,
    product_id uuid NOT NULL,
    version_no bigint NOT NULL,
    published_by uuid NOT NULL,
    published_at timestamp with time zone DEFAULT now() NOT NULL,
    snapshot_hash text NOT NULL,
    source_proposal_id uuid NOT NULL,
    predecessor_version_id uuid,
    CONSTRAINT cognition_version_version_no_check CHECK (version_no >= 1),
    CONSTRAINT ck_version_snapshot_hash CHECK (length(btrim(snapshot_hash)) > 0)
    -- 无 status 列：发布行即终态不可变（A7/A8）；head = version_no 最大已发布行
    -- （§3.2/O-4）。每个提案至多一个成功版本（§15.2 UNIQUE source_proposal_id）。
);

ALTER TABLE pcprod.cognition_version
    ADD CONSTRAINT cognition_version_pkey PRIMARY KEY (tenant_id, product_id, id);
ALTER TABLE pcprod.cognition_version
    ADD CONSTRAINT uq_version_no UNIQUE (tenant_id, product_id, version_no);
ALTER TABLE pcprod.cognition_version
    ADD CONSTRAINT uq_version_source_proposal UNIQUE (tenant_id, product_id, source_proposal_id);
ALTER TABLE pcprod.cognition_version ADD CONSTRAINT fk_version_product_tenant
    FOREIGN KEY (tenant_id, product_id) REFERENCES core.product (tenant_id, id);
ALTER TABLE pcprod.cognition_version ADD CONSTRAINT fk_version_proposal
    FOREIGN KEY (tenant_id, product_id, source_proposal_id)
    REFERENCES pcprod.proposal (tenant_id, product_id, id);
ALTER TABLE pcprod.cognition_version ADD CONSTRAINT fk_version_predecessor
    FOREIGN KEY (tenant_id, product_id, predecessor_version_id)
    REFERENCES pcprod.cognition_version (tenant_id, product_id, id);
ALTER TABLE pcprod.cognition_version ADD CONSTRAINT fk_version_publisher
    FOREIGN KEY (published_by) REFERENCES core.principal (id);

CREATE TABLE pcprod.version_object_member (
    id uuid DEFAULT gen_random_uuid() NOT NULL,
    tenant_id uuid NOT NULL,
    product_id uuid NOT NULL,
    version_id uuid NOT NULL,
    object_id uuid NOT NULL,
    object_revision_id uuid NOT NULL,
    created_at timestamp with time zone DEFAULT now() NOT NULL
);

ALTER TABLE pcprod.version_object_member
    ADD CONSTRAINT version_object_member_pkey PRIMARY KEY (tenant_id, product_id, id);
-- 每版本每对象恰一个精确修订（§4.3）。
ALTER TABLE pcprod.version_object_member
    ADD CONSTRAINT uq_vom_object UNIQUE (tenant_id, product_id, version_id, object_id);
ALTER TABLE pcprod.version_object_member ADD CONSTRAINT fk_vom_product_tenant
    FOREIGN KEY (tenant_id, product_id) REFERENCES core.product (tenant_id, id);
ALTER TABLE pcprod.version_object_member ADD CONSTRAINT fk_vom_version
    FOREIGN KEY (tenant_id, product_id, version_id)
    REFERENCES pcprod.cognition_version (tenant_id, product_id, id);
-- 精确修订引用：跨对象/跨 Product/跨租户元组一律被拒（A5）。
ALTER TABLE pcprod.version_object_member ADD CONSTRAINT fk_vom_object_revision
    FOREIGN KEY (tenant_id, product_id, object_id, object_revision_id)
    REFERENCES pcprod.object_revision (tenant_id, product_id, object_id, id);

-- §15.6 反查「对象/修订出现在哪些版本」。
CREATE INDEX idx_vom_object_reverse ON pcprod.version_object_member
    USING btree (tenant_id, product_id, object_id, version_id DESC);

CREATE TABLE pcprod.version_relationship_member (
    id uuid DEFAULT gen_random_uuid() NOT NULL,
    tenant_id uuid NOT NULL,
    product_id uuid NOT NULL,
    version_id uuid NOT NULL,
    relationship_id uuid NOT NULL,
    relationship_revision_id uuid NOT NULL,
    created_at timestamp with time zone DEFAULT now() NOT NULL
);

ALTER TABLE pcprod.version_relationship_member
    ADD CONSTRAINT version_relationship_member_pkey PRIMARY KEY (tenant_id, product_id, id);
ALTER TABLE pcprod.version_relationship_member
    ADD CONSTRAINT uq_vrm_relationship UNIQUE (tenant_id, product_id, version_id, relationship_id);
ALTER TABLE pcprod.version_relationship_member ADD CONSTRAINT fk_vrm_product_tenant
    FOREIGN KEY (tenant_id, product_id) REFERENCES core.product (tenant_id, id);
ALTER TABLE pcprod.version_relationship_member ADD CONSTRAINT fk_vrm_version
    FOREIGN KEY (tenant_id, product_id, version_id)
    REFERENCES pcprod.cognition_version (tenant_id, product_id, id);
ALTER TABLE pcprod.version_relationship_member ADD CONSTRAINT fk_vrm_rel_revision
    FOREIGN KEY (tenant_id, product_id, relationship_id, relationship_revision_id)
    REFERENCES pcprod.relationship_revision (tenant_id, product_id, relationship_id, id);

-- ══════════════════════════════════════════════════════════════════════════
-- 3.4 提案成员 / 审批 / 发布回执
-- ══════════════════════════════════════════════════════════════════════════

CREATE TABLE pcprod.proposal_object_member (
    id uuid DEFAULT gen_random_uuid() NOT NULL,
    tenant_id uuid NOT NULL,
    product_id uuid NOT NULL,
    proposal_id uuid NOT NULL,
    object_id uuid NOT NULL,
    object_revision_id uuid NOT NULL,
    created_at timestamp with time zone DEFAULT now() NOT NULL
);

ALTER TABLE pcprod.proposal_object_member
    ADD CONSTRAINT proposal_object_member_pkey PRIMARY KEY (tenant_id, product_id, id);
-- 每提案每对象恰一个拟议修订（§4.3）。
ALTER TABLE pcprod.proposal_object_member
    ADD CONSTRAINT uq_pom_object UNIQUE (tenant_id, product_id, proposal_id, object_id);
ALTER TABLE pcprod.proposal_object_member ADD CONSTRAINT fk_pom_product_tenant
    FOREIGN KEY (tenant_id, product_id) REFERENCES core.product (tenant_id, id);
ALTER TABLE pcprod.proposal_object_member ADD CONSTRAINT fk_pom_proposal
    FOREIGN KEY (tenant_id, product_id, proposal_id)
    REFERENCES pcprod.proposal (tenant_id, product_id, id);
ALTER TABLE pcprod.proposal_object_member ADD CONSTRAINT fk_pom_object_revision
    FOREIGN KEY (tenant_id, product_id, object_id, object_revision_id)
    REFERENCES pcprod.object_revision (tenant_id, product_id, object_id, id);

CREATE TABLE pcprod.proposal_relationship_member (
    id uuid DEFAULT gen_random_uuid() NOT NULL,
    tenant_id uuid NOT NULL,
    product_id uuid NOT NULL,
    proposal_id uuid NOT NULL,
    relationship_id uuid NOT NULL,
    relationship_revision_id uuid NOT NULL,
    created_at timestamp with time zone DEFAULT now() NOT NULL
);

ALTER TABLE pcprod.proposal_relationship_member
    ADD CONSTRAINT proposal_relationship_member_pkey PRIMARY KEY (tenant_id, product_id, id);
ALTER TABLE pcprod.proposal_relationship_member
    ADD CONSTRAINT uq_prm_relationship UNIQUE (tenant_id, product_id, proposal_id, relationship_id);
ALTER TABLE pcprod.proposal_relationship_member ADD CONSTRAINT fk_prm_product_tenant
    FOREIGN KEY (tenant_id, product_id) REFERENCES core.product (tenant_id, id);
ALTER TABLE pcprod.proposal_relationship_member ADD CONSTRAINT fk_prm_proposal
    FOREIGN KEY (tenant_id, product_id, proposal_id)
    REFERENCES pcprod.proposal (tenant_id, product_id, id);
ALTER TABLE pcprod.proposal_relationship_member ADD CONSTRAINT fk_prm_rel_revision
    FOREIGN KEY (tenant_id, product_id, relationship_id, relationship_revision_id)
    REFERENCES pcprod.relationship_revision (tenant_id, product_id, relationship_id, id);

CREATE TABLE pcprod.approval_decision (
    id uuid DEFAULT gen_random_uuid() NOT NULL,
    tenant_id uuid NOT NULL,
    product_id uuid NOT NULL,
    proposal_id uuid NOT NULL,
    proposal_content_hash text NOT NULL,
    expected_version_no bigint NOT NULL,
    status text DEFAULT 'pending'::text NOT NULL,
    decided_by uuid,
    decision_reason text,
    decided_at timestamp with time zone,
    created_at timestamp with time zone DEFAULT now() NOT NULL,
    CONSTRAINT ck_approval_status CHECK ((status = ANY (ARRAY[
        'pending'::text, 'approved'::text, 'rejected'::text])))
    -- 每提案恰一条审批决定（§15.2 全唯一，非 legacy 的 pending 部分唯一）；
    -- 无调用方可写身份列：decided_by 的「人类 + 活跃 + owning Team 有效成员」
    -- 由库层触发器对权威表核验（覆盖矩阵 Permissions/security 行）。
);

ALTER TABLE pcprod.approval_decision
    ADD CONSTRAINT approval_decision_pkey PRIMARY KEY (tenant_id, product_id, id);
ALTER TABLE pcprod.approval_decision
    ADD CONSTRAINT uq_approval_proposal UNIQUE (tenant_id, product_id, proposal_id);
ALTER TABLE pcprod.approval_decision ADD CONSTRAINT fk_approval_product_tenant
    FOREIGN KEY (tenant_id, product_id) REFERENCES core.product (tenant_id, id);
ALTER TABLE pcprod.approval_decision ADD CONSTRAINT fk_approval_proposal
    FOREIGN KEY (tenant_id, product_id, proposal_id)
    REFERENCES pcprod.proposal (tenant_id, product_id, id);
ALTER TABLE pcprod.approval_decision ADD CONSTRAINT fk_approval_decider
    FOREIGN KEY (decided_by) REFERENCES core.principal (id);

CREATE TABLE pcprod.publication_receipt (
    id uuid DEFAULT gen_random_uuid() NOT NULL,
    tenant_id uuid NOT NULL,
    product_id uuid NOT NULL,
    proposal_id uuid NOT NULL,
    idempotency_key text NOT NULL,
    proposal_content_hash text NOT NULL,
    version_id uuid NOT NULL,
    snapshot_hash text NOT NULL,
    published_by uuid NOT NULL,
    published_at timestamp with time zone DEFAULT now() NOT NULL,
    CONSTRAINT ck_receipt_idempotency_key CHECK (length(btrim(idempotency_key)) > 0),
    CONSTRAINT ck_receipt_snapshot_hash CHECK (length(btrim(snapshot_hash)) > 0),
    -- 幂等键派生一致性（F-05/§15.2）：发布幂等键由服务端派生为
    -- pcprod-publish:{proposal_id}，caller 不可自选——库层 CHECK 直接钉定
    -- 派生关系，拼接其他提案的键或手工命名一律拒绝（键值生成仍属 WP1-C）。
    CONSTRAINT ck_receipt_key_derived CHECK (
        idempotency_key = 'pcprod-publish:'::text || proposal_id::text)
    -- 仅成功发布产生回执（§15.2）；失败终态记录在 proposal/write_operation。
    -- 每提案一张回执 + 幂等键唯一（同键同指纹重放取原回执属 WP1-C 运行时语义）；
    -- 回执与 Version/Proposal 的逐字段关联真实性由 enforce_receipt_consistency
    -- 触发器保证（F-05）。
);

ALTER TABLE pcprod.publication_receipt
    ADD CONSTRAINT publication_receipt_pkey PRIMARY KEY (tenant_id, product_id, id);
ALTER TABLE pcprod.publication_receipt
    ADD CONSTRAINT uq_receipt_proposal UNIQUE (tenant_id, product_id, proposal_id);
ALTER TABLE pcprod.publication_receipt
    ADD CONSTRAINT uq_receipt_idempotency UNIQUE (tenant_id, product_id, idempotency_key);
ALTER TABLE pcprod.publication_receipt ADD CONSTRAINT fk_receipt_product_tenant
    FOREIGN KEY (tenant_id, product_id) REFERENCES core.product (tenant_id, id);
ALTER TABLE pcprod.publication_receipt ADD CONSTRAINT fk_receipt_proposal
    FOREIGN KEY (tenant_id, product_id, proposal_id)
    REFERENCES pcprod.proposal (tenant_id, product_id, id);
ALTER TABLE pcprod.publication_receipt ADD CONSTRAINT fk_receipt_version
    FOREIGN KEY (tenant_id, product_id, version_id)
    REFERENCES pcprod.cognition_version (tenant_id, product_id, id);
ALTER TABLE pcprod.publication_receipt ADD CONSTRAINT fk_receipt_publisher
    FOREIGN KEY (published_by) REFERENCES core.principal (id);

-- ══════════════════════════════════════════════════════════════════════════
-- 3.5 来源引用与证据（跨域引用按 §3.5：不做跨 schema 级联 FK）
-- ══════════════════════════════════════════════════════════════════════════

CREATE TABLE pcprod.source_reference (
    id uuid DEFAULT gen_random_uuid() NOT NULL,
    tenant_id uuid NOT NULL,
    product_id uuid NOT NULL,
    source_domain text NOT NULL,
    source_type text NOT NULL,
    source_id text NOT NULL,
    source_revision_id text,
    locator text,
    content_hash text,
    created_by uuid NOT NULL,
    created_at timestamp with time zone DEFAULT now() NOT NULL,
    CONSTRAINT ck_source_domain_nonempty CHECK (length(btrim(source_domain)) > 0),
    CONSTRAINT ck_source_type_nonempty CHECK (length(btrim(source_type)) > 0),
    CONSTRAINT ck_source_id_nonempty CHECK (length(btrim(source_id)) > 0)
    -- source_domain/type/id/revision 为正典来源定位（如 kb/projc/req 的精确修订）；
    -- 目标域读端口负责解析与授权（§3.5/§8），本表不作跨域存在性承诺。
);

ALTER TABLE pcprod.source_reference
    ADD CONSTRAINT source_reference_pkey PRIMARY KEY (tenant_id, product_id, id);
ALTER TABLE pcprod.source_reference ADD CONSTRAINT fk_source_reference_product_tenant
    FOREIGN KEY (tenant_id, product_id) REFERENCES core.product (tenant_id, id);
ALTER TABLE pcprod.source_reference ADD CONSTRAINT fk_source_reference_creator
    FOREIGN KEY (created_by) REFERENCES core.principal (id);

-- §15.6 来源反查主路径。
CREATE INDEX idx_source_reference_reverse ON pcprod.source_reference
    USING btree (tenant_id, product_id, source_domain, source_type, source_id, source_revision_id);

CREATE TABLE pcprod.object_revision_source (
    id uuid DEFAULT gen_random_uuid() NOT NULL,
    tenant_id uuid NOT NULL,
    product_id uuid NOT NULL,
    object_revision_id uuid NOT NULL,
    source_reference_id uuid NOT NULL,
    created_by uuid NOT NULL,
    created_at timestamp with time zone DEFAULT now() NOT NULL
);

ALTER TABLE pcprod.object_revision_source
    ADD CONSTRAINT object_revision_source_pkey PRIMARY KEY (tenant_id, product_id, id);
-- 同一修订对同一来源不重复挂接（§4.3 去重靠唯一约束，不靠应用层静默去重）。
ALTER TABLE pcprod.object_revision_source
    ADD CONSTRAINT uq_ors_pair UNIQUE (tenant_id, product_id, object_revision_id, source_reference_id);
ALTER TABLE pcprod.object_revision_source ADD CONSTRAINT fk_ors_product_tenant
    FOREIGN KEY (tenant_id, product_id) REFERENCES core.product (tenant_id, id);
ALTER TABLE pcprod.object_revision_source ADD CONSTRAINT fk_ors_revision
    FOREIGN KEY (tenant_id, product_id, object_revision_id)
    REFERENCES pcprod.object_revision (tenant_id, product_id, id);
ALTER TABLE pcprod.object_revision_source ADD CONSTRAINT fk_ors_source
    FOREIGN KEY (tenant_id, product_id, source_reference_id)
    REFERENCES pcprod.source_reference (tenant_id, product_id, id);
ALTER TABLE pcprod.object_revision_source ADD CONSTRAINT fk_ors_creator
    FOREIGN KEY (created_by) REFERENCES core.principal (id);

CREATE TABLE pcprod.relationship_revision_source (
    id uuid DEFAULT gen_random_uuid() NOT NULL,
    tenant_id uuid NOT NULL,
    product_id uuid NOT NULL,
    relationship_revision_id uuid NOT NULL,
    source_reference_id uuid NOT NULL,
    created_by uuid NOT NULL,
    created_at timestamp with time zone DEFAULT now() NOT NULL
);

ALTER TABLE pcprod.relationship_revision_source
    ADD CONSTRAINT relationship_revision_source_pkey PRIMARY KEY (tenant_id, product_id, id);
ALTER TABLE pcprod.relationship_revision_source
    ADD CONSTRAINT uq_rrs_pair UNIQUE (tenant_id, product_id, relationship_revision_id, source_reference_id);
ALTER TABLE pcprod.relationship_revision_source ADD CONSTRAINT fk_rrs_product_tenant
    FOREIGN KEY (tenant_id, product_id) REFERENCES core.product (tenant_id, id);
ALTER TABLE pcprod.relationship_revision_source ADD CONSTRAINT fk_rrs_revision
    FOREIGN KEY (tenant_id, product_id, relationship_revision_id)
    REFERENCES pcprod.relationship_revision (tenant_id, product_id, id);
ALTER TABLE pcprod.relationship_revision_source ADD CONSTRAINT fk_rrs_source
    FOREIGN KEY (tenant_id, product_id, source_reference_id)
    REFERENCES pcprod.source_reference (tenant_id, product_id, id);
ALTER TABLE pcprod.relationship_revision_source ADD CONSTRAINT fk_rrs_creator
    FOREIGN KEY (created_by) REFERENCES core.principal (id);

CREATE TABLE pcprod.evidence_assessment (
    id uuid DEFAULT gen_random_uuid() NOT NULL,
    tenant_id uuid NOT NULL,
    product_id uuid NOT NULL,
    subject_type text NOT NULL,
    subject_object_revision_id uuid,
    subject_relationship_revision_id uuid,
    source_reference_id uuid,
    verification_status text NOT NULL,
    assessment text,
    assessed_by uuid NOT NULL,
    assessed_at timestamp with time zone DEFAULT now() NOT NULL,
    created_at timestamp with time zone DEFAULT now() NOT NULL,
    CONSTRAINT ck_evidence_subject_shape CHECK (
        ((subject_type = 'object_revision'::text)
             AND (subject_object_revision_id IS NOT NULL)
             AND (subject_relationship_revision_id IS NULL))
        OR ((subject_type = 'relationship_revision'::text)
             AND (subject_relationship_revision_id IS NOT NULL)
             AND (subject_object_revision_id IS NULL))),
    CONSTRAINT ck_evidence_status CHECK ((verification_status = ANY (ARRAY[
        'verified'::text, 'refuted'::text, 'conflicted'::text, 'unverified'::text])))
    -- 证据核验状态独立于提案审批与发布状态（§3.5）：本表可 UPDATE（复核改判），
    -- 不在 A7 不可变清单内；主体/来源锚列变更按「锚不可变」触发器约束。
);

ALTER TABLE pcprod.evidence_assessment
    ADD CONSTRAINT evidence_assessment_pkey PRIMARY KEY (tenant_id, product_id, id);
ALTER TABLE pcprod.evidence_assessment ADD CONSTRAINT fk_evidence_product_tenant
    FOREIGN KEY (tenant_id, product_id) REFERENCES core.product (tenant_id, id);
ALTER TABLE pcprod.evidence_assessment ADD CONSTRAINT fk_evidence_object_revision
    FOREIGN KEY (tenant_id, product_id, subject_object_revision_id)
    REFERENCES pcprod.object_revision (tenant_id, product_id, id);
ALTER TABLE pcprod.evidence_assessment ADD CONSTRAINT fk_evidence_rel_revision
    FOREIGN KEY (tenant_id, product_id, subject_relationship_revision_id)
    REFERENCES pcprod.relationship_revision (tenant_id, product_id, id);
ALTER TABLE pcprod.evidence_assessment ADD CONSTRAINT fk_evidence_source
    FOREIGN KEY (tenant_id, product_id, source_reference_id)
    REFERENCES pcprod.source_reference (tenant_id, product_id, id);
ALTER TABLE pcprod.evidence_assessment ADD CONSTRAINT fk_evidence_assessor
    FOREIGN KEY (assessed_by) REFERENCES core.principal (id);

-- §15.6 证据主体查询（分型列 + 分型部分索引，替代多态 subject_id 单列）。
CREATE INDEX idx_evidence_subject ON pcprod.evidence_assessment
    USING btree (tenant_id, product_id, subject_type, verification_status);
CREATE INDEX idx_evidence_object_subject ON pcprod.evidence_assessment
    USING btree (tenant_id, product_id, subject_object_revision_id)
    WHERE (subject_object_revision_id IS NOT NULL);
CREATE INDEX idx_evidence_rel_subject ON pcprod.evidence_assessment
    USING btree (tenant_id, product_id, subject_relationship_revision_id)
    WHERE (subject_relationship_revision_id IS NOT NULL);

-- ══════════════════════════════════════════════════════════════════════════
-- 3.6 写操作账本（幂等；audit/outbox 复用平台设施，不在此建表，A10）
-- ══════════════════════════════════════════════════════════════════════════

CREATE TABLE pcprod.write_operation (
    id uuid DEFAULT gen_random_uuid() NOT NULL,
    tenant_id uuid NOT NULL,
    product_id uuid NOT NULL,
    operation_id text NOT NULL,
    command text NOT NULL,
    status text DEFAULT 'pending'::text NOT NULL,
    expected_content_hash text NOT NULL,
    request_fingerprint text,
    git_commit_sha text,
    object_revision_id uuid,
    relationship_revision_id uuid,
    version_id uuid,
    last_error text,
    retry_count integer DEFAULT 0 NOT NULL,
    created_by uuid NOT NULL,
    created_at timestamp with time zone DEFAULT now() NOT NULL,
    updated_at timestamp with time zone DEFAULT now() NOT NULL,
    CONSTRAINT ck_write_op_command CHECK ((command = ANY (ARRAY[
        'pcprod_commit_object_revision'::text,
        'pcprod_commit_relationship_revision'::text,
        'pcprod_publish_version'::text]))),
    CONSTRAINT ck_write_op_status CHECK ((status = ANY (ARRAY[
        'pending'::text, 'git_committed'::text, 'completed'::text,
        'failed'::text, 'abandoned'::text])))
    -- operation_id = 服务端派生幂等键（§15.2：发布键 pcprod-publish:{proposal_id}
    -- 由 WP1-C 生成；本迁移只保证 (tenant, product, operation_id) 唯一）。
    -- pending→git_committed→completed/failed/abandoned 状态机见 §15.7。
);

ALTER TABLE pcprod.write_operation
    ADD CONSTRAINT write_operation_pkey PRIMARY KEY (tenant_id, product_id, id);
ALTER TABLE pcprod.write_operation
    ADD CONSTRAINT uq_write_op_operation_id UNIQUE (tenant_id, product_id, operation_id);
ALTER TABLE pcprod.write_operation ADD CONSTRAINT fk_write_op_product_tenant
    FOREIGN KEY (tenant_id, product_id) REFERENCES core.product (tenant_id, id);
ALTER TABLE pcprod.write_operation ADD CONSTRAINT fk_write_op_creator
    FOREIGN KEY (created_by) REFERENCES core.principal (id);
ALTER TABLE pcprod.write_operation ADD CONSTRAINT fk_write_op_object_revision
    FOREIGN KEY (tenant_id, product_id, object_revision_id)
    REFERENCES pcprod.object_revision (tenant_id, product_id, id);
ALTER TABLE pcprod.write_operation ADD CONSTRAINT fk_write_op_rel_revision
    FOREIGN KEY (tenant_id, product_id, relationship_revision_id)
    REFERENCES pcprod.relationship_revision (tenant_id, product_id, id);
ALTER TABLE pcprod.write_operation ADD CONSTRAINT fk_write_op_version
    FOREIGN KEY (tenant_id, product_id, version_id)
    REFERENCES pcprod.cognition_version (tenant_id, product_id, id);

-- ══════════════════════════════════════════════════════════════════════════
-- 守卫触发器
-- ══════════════════════════════════════════════════════════════════════════

-- ── 通用：append-only 行（A7 不可变清单）──
CREATE FUNCTION pcprod.forbid_row_update() RETURNS trigger
    LANGUAGE plpgsql
    AS $$
BEGIN
    RAISE EXCEPTION 'row % in %.% is immutable', OLD.id, TG_TABLE_SCHEMA, TG_TABLE_NAME;
END;
$$;

-- ── 对象生命周期：终态不可复活；superseded 必填承接对象；身份锚不可变
--    （object_type / object_key / 行 id / 所有权锚，F-15：行 id 冻结关闭
--    「同语句换写 id 使自我承接比较失效」的绕过路径）──
CREATE FUNCTION pcprod.enforce_object_lifecycle() RETURNS trigger
    LANGUAGE plpgsql
    AS $$
BEGIN
    IF (OLD.object_type IS DISTINCT FROM NEW.object_type)
       OR (OLD.object_key IS DISTINCT FROM NEW.object_key)
       OR (OLD.id IS DISTINCT FROM NEW.id)
       OR (OLD.tenant_id IS DISTINCT FROM NEW.tenant_id)
       OR (OLD.product_id IS DISTINCT FROM NEW.product_id) THEN
        RAISE EXCEPTION 'pcprod.cognition_object % identity anchors are immutable', OLD.id;
    END IF;
    IF OLD.lifecycle_status IN ('deprecated','superseded')
       AND NEW.lifecycle_status IS DISTINCT FROM OLD.lifecycle_status THEN
        RAISE EXCEPTION 'pcprod.cognition_object % is terminal (%)', OLD.id, OLD.lifecycle_status;
    END IF;
    IF NEW.lifecycle_status = 'superseded' AND NEW.superseded_by_id IS NULL THEN
        RAISE EXCEPTION 'superseded object % must reference its successor', NEW.id;
    END IF;
    IF NEW.lifecycle_status = 'superseded' AND NEW.superseded_by_id = NEW.id THEN
        RAISE EXCEPTION 'object % cannot supersede itself', OLD.id;  -- F-11/F-15
    END IF;
    RETURN NEW;
END;
$$;

-- ── 关系生命周期：端点/类型锚不可变；终态规则同对象；行 id / 所有权锚
--    同步冻结（F-15，理由同对象）──
CREATE FUNCTION pcprod.enforce_relationship_anchors() RETURNS trigger
    LANGUAGE plpgsql
    AS $$
BEGIN
    IF (OLD.relationship_type_key IS DISTINCT FROM NEW.relationship_type_key)
       OR (OLD.source_object_id IS DISTINCT FROM NEW.source_object_id)
       OR (OLD.target_object_id IS DISTINCT FROM NEW.target_object_id)
       OR (OLD.id IS DISTINCT FROM NEW.id)
       OR (OLD.tenant_id IS DISTINCT FROM NEW.tenant_id)
       OR (OLD.product_id IS DISTINCT FROM NEW.product_id) THEN
        RAISE EXCEPTION 'pcprod.cognition_relationship % endpoint anchors are immutable', OLD.id;
    END IF;
    IF OLD.lifecycle_status IN ('deprecated','superseded')
       AND NEW.lifecycle_status IS DISTINCT FROM OLD.lifecycle_status THEN
        RAISE EXCEPTION 'pcprod.cognition_relationship % is terminal (%)', OLD.id, OLD.lifecycle_status;
    END IF;
    IF NEW.lifecycle_status = 'superseded' AND NEW.superseded_by_id IS NULL THEN
        RAISE EXCEPTION 'superseded relationship % must reference its successor', NEW.id;
    END IF;
    IF NEW.lifecycle_status = 'superseded' AND NEW.superseded_by_id = NEW.id THEN
        RAISE EXCEPTION 'relationship % cannot supersede itself', OLD.id;  -- F-11/F-15
    END IF;
    RETURN NEW;
END;
$$;

-- ── 身份态之外禁止删除（§4.4：无清除路径；identity 仅登记未起草行可删）──
CREATE FUNCTION pcprod.forbid_identity_delete() RETURNS trigger
    LANGUAGE plpgsql
    AS $$
BEGIN
    IF OLD.lifecycle_status <> 'identity' THEN
        RAISE EXCEPTION 'pcprod.% % is not identity; deletion is forbidden', TG_TABLE_NAME, OLD.id;
    END IF;
    RETURN OLD;
END;
$$;

-- ── 文档稳定身份冻结（F-12/§15.5）：document 是稳定文档身份，doc_key /
--    canonical_path / 所有权锚 (tenant_id, product_id, id) 一经创建不可改写，
--    修订引用的定位一致性由此保证。删除不在本触发器约束内：被 document_revision
--    引用的行由复合 FK（NO ACTION）阻止删除，无修订的空身份行可清理。──
CREATE FUNCTION pcprod.forbid_document_identity_mutation() RETURNS trigger
    LANGUAGE plpgsql
    AS $$
BEGIN
    IF (OLD.tenant_id IS DISTINCT FROM NEW.tenant_id)
       OR (OLD.product_id IS DISTINCT FROM NEW.product_id)
       OR (OLD.id IS DISTINCT FROM NEW.id)
       OR (OLD.doc_key IS DISTINCT FROM NEW.doc_key)
       OR (OLD.canonical_path IS DISTINCT FROM NEW.canonical_path) THEN
        RAISE EXCEPTION 'pcprod.document % identity is immutable', OLD.id;
    END IF;
    RETURN NEW;
END;
$$;

-- ── 关系修订端点一致性：类型键与端点对象必须与关系行一致（0001:398 同款）──
CREATE FUNCTION pcprod.enforce_rel_revision_endpoint_match() RETURNS trigger
    LANGUAGE plpgsql
    AS $$
DECLARE r_row pcprod.cognition_relationship%ROWTYPE;
BEGIN
    SELECT * INTO r_row FROM pcprod.cognition_relationship
     WHERE tenant_id = NEW.tenant_id AND product_id = NEW.product_id
       AND id = NEW.relationship_id;
    IF (r_row.relationship_type_key IS DISTINCT FROM NEW.relationship_type_key)
       OR (r_row.source_object_id IS DISTINCT FROM NEW.source_object_id)
       OR (r_row.target_object_id IS DISTINCT FROM NEW.target_object_id) THEN
        RAISE EXCEPTION 'relationship_revision % endpoint identity does not match relationship %',
            NEW.id, NEW.relationship_id;
    END IF;
    RETURN NEW;
END;
$$;

-- ── 版本成员端点闭合（A6）：关系成员入版要求两端精确修订同为该版本对象成员。
--    DEFERRABLE 约束触发器（0001:7064 同款）：允许同事务内端点成员后置补齐，
--    提交时仍不闭合则整体拒绝。版本成员不可变（append-only 触发器）保证闭合
--    一经成立不再被成员删除破坏。
CREATE FUNCTION pcprod.enforce_member_endpoint_closure() RETURNS trigger
    LANGUAGE plpgsql
    AS $$
DECLARE
    broken INT;
    v_tenant UUID; v_product UUID; v_version UUID;
BEGIN
    v_tenant  := NEW.tenant_id;
    v_product := NEW.product_id;
    v_version := NEW.version_id;

    SELECT count(*) INTO broken
    FROM pcprod.version_relationship_member vrm
    JOIN pcprod.relationship_revision rr
      ON (rr.tenant_id, rr.product_id, rr.relationship_id, rr.id)
       = (vrm.tenant_id, vrm.product_id, vrm.relationship_id, vrm.relationship_revision_id)
    WHERE (vrm.tenant_id, vrm.product_id, vrm.version_id) = (v_tenant, v_product, v_version)
      AND (NOT EXISTS (
                SELECT 1 FROM pcprod.version_object_member m2
                WHERE (m2.tenant_id, m2.product_id, m2.version_id)
                    = (v_tenant, v_product, v_version)
                  AND m2.object_id = rr.source_object_id
                  AND m2.object_revision_id = rr.source_object_revision_id)
        OR NOT EXISTS (
                SELECT 1 FROM pcprod.version_object_member m2
                WHERE (m2.tenant_id, m2.product_id, m2.version_id)
                    = (v_tenant, v_product, v_version)
                  AND m2.object_id = rr.target_object_id
                  AND m2.object_revision_id = rr.target_object_revision_id));

    IF broken > 0 THEN
        RAISE EXCEPTION 'version % has % relationship member(s) with endpoints missing from the version',
            v_version, broken;
    END IF;
    RETURN NULL;
END;
$$;

-- ── 提案成员锚定：提案离开 draft 后成员集冻结（§15.2）。
--    锚行按 TG_OP 取列（FIX-1）：DELETE 时 NEW 为 NULL，必须用 OLD，
--    否则 draft 提案的成员删除也会被误拒；draft 内增/改/删成员均合法。
CREATE FUNCTION pcprod.enforce_proposal_member_anchored() RETURNS trigger
    LANGUAGE plpgsql
    AS $$
DECLARE
    p_status TEXT;
    v_tenant UUID; v_product UUID; v_proposal UUID;
BEGIN
    IF TG_OP = 'DELETE' THEN
        v_tenant := OLD.tenant_id; v_product := OLD.product_id; v_proposal := OLD.proposal_id;
    ELSE
        v_tenant := NEW.tenant_id; v_product := NEW.product_id; v_proposal := NEW.proposal_id;
    END IF;
    SELECT status INTO p_status FROM pcprod.proposal
     WHERE tenant_id = v_tenant AND product_id = v_product
       AND id = v_proposal
    FOR SHARE;  -- F-14：共享锁把读取到的提案状态钉定到本事务提交，关闭
                -- 「读 draft / 并行提交 / 落成员」的提交时序竞态窗口
    IF p_status IS DISTINCT FROM 'draft' THEN
        RAISE EXCEPTION 'proposal % is %; members are anchored by proposal_content_hash',
            v_proposal, p_status;
    END IF;
    RETURN NULL;
END;
$$;

-- ── 提案内容锚冻结：提交后内容锚列不可变（0001:519 同款 + proposer_kind）；
--    创建事实锚（created_by / created_at，F-10）任意状态不可改写；
--    submitted_at 一经写入即冻结（提交时点不可重排 / 抹除，F-10）──
CREATE FUNCTION pcprod.forbid_proposal_content_mutation() RETURNS trigger
    LANGUAGE plpgsql
    AS $$
BEGIN
    IF (OLD.created_by IS DISTINCT FROM NEW.created_by)
       OR (OLD.created_at IS DISTINCT FROM NEW.created_at) THEN
        RAISE EXCEPTION 'pcprod.proposal % creation anchors are immutable', OLD.id;
    END IF;
    IF OLD.submitted_at IS NOT NULL
       AND NEW.submitted_at IS DISTINCT FROM OLD.submitted_at THEN
        RAISE EXCEPTION 'pcprod.proposal % submitted_at anchor is immutable', OLD.id;
    END IF;
    IF OLD.status <> 'draft' THEN
        IF (OLD.title IS DISTINCT FROM NEW.title)
           OR (OLD.rationale IS DISTINCT FROM NEW.rationale)
           OR (OLD.origin_kind IS DISTINCT FROM NEW.origin_kind)
           OR (OLD.governance_level IS DISTINCT FROM NEW.governance_level)
           OR (OLD.expected_version_no IS DISTINCT FROM NEW.expected_version_no)
           OR (OLD.proposal_content_hash IS DISTINCT FROM NEW.proposal_content_hash)
           OR (OLD.source_id IS DISTINCT FROM NEW.source_id)
           OR (OLD.proposer_kind IS DISTINCT FROM NEW.proposer_kind) THEN
            RAISE EXCEPTION 'pcprod.proposal % is %; content anchor columns are immutable',
                OLD.id, OLD.status;
        END IF;
    END IF;
    RETURN NEW;
END;
$$;

-- ── 提案状态机：0034 allowlist 同款（§15.2 单向语义）──
CREATE FUNCTION pcprod.guard_proposal_transition() RETURNS trigger
    LANGUAGE plpgsql
    AS $$
BEGIN
    IF NEW.status = OLD.status THEN
        RETURN NEW;
    END IF;
    IF (OLD.status = 'draft' AND NEW.status IN ('submitted', 'withdrawn'))
       OR (OLD.status = 'submitted' AND NEW.status IN ('approved', 'rejected', 'withdrawn', 'expired'))
       OR (OLD.status = 'approved' AND NEW.status IN ('applied', 'failed'))
    THEN
        IF NEW.status = 'submitted' AND NEW.submitted_at IS NULL THEN
            RAISE EXCEPTION 'submitting proposal % requires submitted_at', NEW.id;
        END IF;
        RETURN NEW;
    END IF;
    RAISE EXCEPTION 'illegal pcprod.proposal status transition % -> %', OLD.status, NEW.status;
END;
$$;

-- ── 提案人/创建者身份一致性：*_kind 必须与 core.principal.kind 权威事实一致
--    （§3.4：调用方供给 flag 不得把 service 身份写成 human）──
CREATE FUNCTION pcprod.enforce_creator_principal_kind() RETURNS trigger
    LANGUAGE plpgsql
    AS $$
DECLARE p_kind TEXT; p_col TEXT; p_val TEXT; p_principal UUID;
BEGIN
    IF TG_TABLE_NAME = 'object_revision' THEN
        p_col := 'creator_kind'; p_val := NEW.creator_kind; p_principal := NEW.created_by;
    ELSIF TG_TABLE_NAME = 'proposal' THEN
        p_col := 'proposer_kind'; p_val := NEW.proposer_kind; p_principal := NEW.created_by;
    ELSE
        RAISE EXCEPTION 'unexpected table %', TG_TABLE_NAME;
    END IF;
    SELECT kind INTO p_kind FROM core.principal WHERE id = p_principal;
    IF p_kind IS DISTINCT FROM p_val THEN
        RAISE EXCEPTION '% ''%'' does not match core.principal.kind ''%'' for principal %',
            p_col, p_val, p_kind, p_principal;
    END IF;
    RETURN NEW;
END;
$$;

-- ── 人类成员资格共享核验（§3.4 / FIX-3）：principal 必须是权威表事实上的
--    active human（core.principal.kind='human' 且 is_active），且为该 Product
--    owning Team 的有效 core.team_member。approval decider 与 version / receipt
--    publisher 共用同一实现，杜绝各门口径漂移；无调用方可写 flag 参与判定。
CREATE FUNCTION pcprod.assert_active_human_team_member(
    p_tenant uuid, p_product uuid, p_principal uuid) RETURNS void
    LANGUAGE plpgsql
    AS $$
DECLARE
    pr_kind TEXT; pr_active BOOLEAN; pr_member BOOLEAN;
BEGIN
    SELECT kind, is_active INTO pr_kind, pr_active
    FROM core.principal WHERE id = p_principal;
    IF pr_kind IS DISTINCT FROM 'human' OR pr_active IS NOT TRUE THEN
        RAISE EXCEPTION 'principal % must be an active human (kind=%, active=%)',
            p_principal, pr_kind, pr_active;
    END IF;
    SELECT EXISTS (
        SELECT 1
        FROM core.product p
        JOIN core.team_member tm
          ON tm.tenant_id = p.tenant_id AND tm.team_id = p.team_id
        WHERE p.tenant_id = p_tenant
          AND p.id = p_product
          AND tm.principal_id = p_principal
    ) INTO pr_member;
    IF NOT pr_member THEN
        RAISE EXCEPTION 'principal % is not an active member of the product owning team',
            p_principal;
    END IF;
END;
$$;

-- ── 审批锚定 + 单向状态 + 人类门（§15.2；覆盖矩阵 Permissions/security）──
CREATE FUNCTION pcprod.enforce_approval_decision() RETURNS trigger
    LANGUAGE plpgsql
    AS $$
DECLARE
    p_hash TEXT; p_proposal_status TEXT; p_expected BIGINT;
BEGIN
    IF TG_OP = 'DELETE' THEN
        RAISE EXCEPTION 'pcprod.approval_decision % is append-only', OLD.id;
    END IF;

    IF TG_OP = 'INSERT' THEN
        -- 审批必须锚定提交态提案的当前哈希与预期版本
        --（不得审批草稿/哈希漂移/expected-version 漂移行，§15.2）
        SELECT proposal_content_hash, status, expected_version_no
          INTO p_hash, p_proposal_status, p_expected
        FROM pcprod.proposal
        WHERE tenant_id = NEW.tenant_id AND product_id = NEW.product_id
          AND id = NEW.proposal_id
        FOR SHARE;  -- F-14：共享锁钉定读取到的提案状态至本事务提交
        IF p_proposal_status IS NULL THEN
            RAISE EXCEPTION 'proposal % not found', NEW.proposal_id;
        END IF;
        IF p_proposal_status NOT IN ('submitted') THEN
            RAISE EXCEPTION 'proposal % is %; approval requires a submitted proposal',
                NEW.proposal_id, p_proposal_status;
        END IF;
        IF NEW.proposal_content_hash IS DISTINCT FROM p_hash THEN
            RAISE EXCEPTION 'approval hash does not match submitted proposal hash';
        END IF;
        IF NEW.expected_version_no IS DISTINCT FROM p_expected THEN
            RAISE EXCEPTION 'approval expected_version_no (%) does not match proposal expected_version_no (%)',
                NEW.expected_version_no, p_expected;
        END IF;
        IF NEW.status <> 'pending' THEN
            RAISE EXCEPTION 'approval_decision must be created pending';
        END IF;
        -- F-08：初始行必须完全未决策——pending 与任何决策字段互斥，
        -- 不允许借 INSERT 预写 decided_by / decided_at / decision_reason。
        IF NEW.decided_by IS NOT NULL
           OR NEW.decided_at IS NOT NULL
           OR NEW.decision_reason IS NOT NULL THEN
            RAISE EXCEPTION 'approval_decision % must be created pending with no decision fields set',
                NEW.id;
        END IF;
        RETURN NEW;
    END IF;

    -- UPDATE：终态（approved/rejected）整行冻结——不得借「保持 status 不变」
    -- 改写 decided_by / decided_at / decision_reason 等任何字段（FIX-2）。
    IF OLD.status IN ('approved', 'rejected') THEN
        RAISE EXCEPTION 'pcprod.approval_decision % is decided (%); the record is immutable',
            OLD.id, OLD.status;
    END IF;

    -- UPDATE：锚列不可变（审批钉定精确提案哈希与预期版本）
    IF (OLD.proposal_id IS DISTINCT FROM NEW.proposal_id)
       OR (OLD.proposal_content_hash IS DISTINCT FROM NEW.proposal_content_hash)
       OR (OLD.expected_version_no IS DISTINCT FROM NEW.expected_version_no)
       OR (OLD.created_at IS DISTINCT FROM NEW.created_at) THEN
        RAISE EXCEPTION 'pcprod.approval_decision % anchor columns are immutable', OLD.id;
    END IF;

    -- UPDATE：pending 行唯一合法去向是终态化（pending → approved|rejected，
    -- §15.2 单向）；保持 pending 的字段改写（如预写 decided_by）同样拒绝。
    IF NEW.status NOT IN ('approved', 'rejected') THEN
        RAISE EXCEPTION 'pcprod.approval_decision % may only move from pending to a terminal status', OLD.id;
    END IF;
    IF NEW.decided_by IS NULL OR NEW.decided_at IS NULL THEN
        RAISE EXCEPTION 'pcprod.approval_decision % terminal status requires decider and time', OLD.id;
    END IF;
    -- F-08：终态化时提案必须仍处于 submitted 且 hash / expected 锚未漂移
    --（不得对 withdrawn / expired / rejected 等非 submitted 提案作出决定；
    -- FOR SHARE 钉定读取状态，杜绝「读 submitted / 并行 withdraw /
    -- 提交 approved 决定」的提交时序窗口）。规范顺序为：审批行在提案处于
    -- submitted 时终态化，提案随后推进到 approved（发布门另核验提案自身状态）。
    SELECT proposal_content_hash, status, expected_version_no
      INTO p_hash, p_proposal_status, p_expected
    FROM pcprod.proposal
    WHERE tenant_id = NEW.tenant_id AND product_id = NEW.product_id
      AND id = NEW.proposal_id
    FOR SHARE;
    IF p_proposal_status IS DISTINCT FROM 'submitted' THEN
        RAISE EXCEPTION 'proposal % is %; a decision requires the proposal to still be submitted',
            NEW.proposal_id, p_proposal_status;
    END IF;
    IF NEW.proposal_content_hash IS DISTINCT FROM p_hash THEN
        RAISE EXCEPTION 'approval hash does not match submitted proposal hash';
    END IF;
    IF NEW.expected_version_no IS DISTINCT FROM p_expected THEN
        RAISE EXCEPTION 'approval expected_version_no (%) does not match proposal expected_version_no (%)',
            NEW.expected_version_no, p_expected;
    END IF;
    -- 人类门：以权威表事实核验（非调用方 flag；与 publisher 门共享实现）
    PERFORM pcprod.assert_active_human_team_member(
        NEW.tenant_id, NEW.product_id, NEW.decided_by);
    RETURN NEW;
END;
$$;

-- ── 发布门（A8 + FIX-3 完整化，§3.4/§15.2/§6.1）：cognition_version 直插必须
--    满足——
--    1) Product lifecycle = normal（§3.2/P1-06）；
--    2) source proposal 处于 approved（提案状态机单向到达：蕴含已提交冻结与
--       submitted_at 锚；draft/submitted/withdrawn/rejected/expired/failed 拒绝）；
--    3) 该 proposal 恰有一条 approved approval decision（§15.2）；
--    4) proposal 冻结 hash 与 approval 冻结 hash 一致（审批行创建时已核验一致，
--       此处对未授权直改/损坏态做纵深防御）；
--    5) expected-version CAS：当前已发布 head（无版本记 0）仍等于 proposal /
--       approval 冻结的 expected_version_no（过期提案不得发布，§6.1 步骤 5）；
--    6) publisher 为 owning Team 的 active human member（§15.1 步骤 7；
--       AI/service principal 不得成为有效 publisher）；
--    7) 版本号连续性（F-13）：NEW.version_no 必须等于当前 head + 1，与 CAS
--       互证，杜绝直插跳号/重排版本序列。
--    触发器内部锁序（F-07/F-14，§15.1 全局锁序的 3→5→6 子序，不发明新锁序）：
--    core.product FOR UPDATE（步骤 3，每 Product 发布互斥锁，head CAS 在锁下
--    求值）→ proposal FOR SHARE（步骤 5 同行锁定，钉定提案状态至本事务提交，
--    并发的提案改写 / withdraw 不可能交错胜出）→ approval FOR SHARE（步骤 6
--    同行锁定，审批与版本创建串行化）。§15.1 步骤 1–2（Owning Team FOR
--    SHARE、Team Member / Principal FOR SHARE）与步骤 4（write-operation /
--    幂等行）属于 WP1-C 应用事务编排，本触发器不实现、不虚称完成——授权
--    写路径之外的裸 SQL 发布在成员资格撤销 / Principal 停用的瞬时窗口上
--    仍可能读到旧值，该剩余风险由 WP1-C 事务屏障关闭（中央设计 §6.2/§15.1）。
CREATE FUNCTION pcprod.enforce_version_product_normal() RETURNS trigger
    LANGUAGE plpgsql
    AS $$
DECLARE
    p_status TEXT;
    pr_status TEXT; pr_hash TEXT; pr_expected BIGINT;
    ap_status TEXT; ap_hash TEXT; ap_expected BIGINT;
    head BIGINT;
BEGIN
    SELECT status INTO p_status FROM core.product
     WHERE tenant_id = NEW.tenant_id AND id = NEW.product_id
     FOR UPDATE;
    IF p_status IS DISTINCT FROM 'normal' THEN
        RAISE EXCEPTION 'product % status is ''%''; publication requires ''normal''',
            NEW.product_id, p_status;
    END IF;

    SELECT status, proposal_content_hash, expected_version_no
      INTO pr_status, pr_hash, pr_expected
    FROM pcprod.proposal
     WHERE tenant_id = NEW.tenant_id AND product_id = NEW.product_id
       AND id = NEW.source_proposal_id
    FOR SHARE;  -- F-07/F-14：§15.1 步骤 5 同行锁定（提案状态钉定至本事务提交）
    IF pr_status IS NULL THEN
        RAISE EXCEPTION 'source proposal % not found', NEW.source_proposal_id;
    END IF;
    IF pr_status IS DISTINCT FROM 'approved' THEN
        RAISE EXCEPTION 'proposal % is ''%''; publication requires an approved proposal',
            NEW.source_proposal_id, pr_status;
    END IF;

    SELECT status, proposal_content_hash, expected_version_no
      INTO ap_status, ap_hash, ap_expected
    FROM pcprod.approval_decision
     WHERE tenant_id = NEW.tenant_id AND product_id = NEW.product_id
       AND proposal_id = NEW.source_proposal_id
    FOR SHARE;  -- F-07/F-14：§15.1 步骤 6 同行锁定（审批与版本创建串行化）
    IF ap_status IS NULL THEN
        RAISE EXCEPTION 'proposal % has no approval decision', NEW.source_proposal_id;
    END IF;
    IF ap_status IS DISTINCT FROM 'approved' THEN
        RAISE EXCEPTION 'approval decision for proposal % is ''%''; publication requires an approved decision',
            NEW.source_proposal_id, ap_status;
    END IF;
    IF ap_hash IS DISTINCT FROM pr_hash THEN
        RAISE EXCEPTION 'approval hash does not match proposal hash for proposal %',
            NEW.source_proposal_id;
    END IF;

    SELECT COALESCE(max(version_no), 0) INTO head
    FROM pcprod.cognition_version
     WHERE tenant_id = NEW.tenant_id AND product_id = NEW.product_id;
    IF head IS DISTINCT FROM pr_expected THEN
        RAISE EXCEPTION 'proposal % expects published head %, but current head is %; stale proposal',
            NEW.source_proposal_id, pr_expected, head;
    END IF;
    IF ap_expected IS DISTINCT FROM pr_expected THEN
        RAISE EXCEPTION 'approval expected_version_no (%) does not match proposal expected_version_no (%)',
            ap_expected, pr_expected;
    END IF;
    -- F-13：版本号连续（head + 1），与 CAS 互证；首版必须为 1。
    IF NEW.version_no IS DISTINCT FROM head + 1 THEN
        RAISE EXCEPTION 'version_no % must be current published head % + 1 (gap-free sequence)',
            NEW.version_no, head;
    END IF;

    PERFORM pcprod.assert_active_human_team_member(
        NEW.tenant_id, NEW.product_id, NEW.published_by);
    RETURN NEW;
END;
$$;

-- ── 发布回执 publisher 人类门（FIX-3 第 7 条同款纵深防御）：回执是成功发布
--    的权威凭证，published_by 不得为 AI/service principal。
CREATE FUNCTION pcprod.enforce_receipt_publisher_human() RETURNS trigger
    LANGUAGE plpgsql
    AS $$
BEGIN
    PERFORM pcprod.assert_active_human_team_member(
        NEW.tenant_id, NEW.product_id, NEW.published_by);
    RETURN NEW;
END;
$$;

-- ── 发布回执关联真实性（F-05/§15.2）：回执必须与它声称的 Version / Proposal
--    逐字段一致，不允许组合不同记录伪造有效凭证——
--    1) 所引 Version 必须存在，且 receipt.proposal_id =
--       version.source_proposal_id（跨提案拼接拒绝）；
--    2) receipt.snapshot_hash = version.snapshot_hash；
--    3) receipt.published_by = version.published_by（发布者身份绑定，
--       与上一触发器的人类门互补：即便同为有效人类成员，也必须与版本
--       实际发布者一致）；
--    4) receipt.proposal_content_hash = proposal 冻结内容哈希；
--    5) 幂等键派生一致性由 ck_receipt_key_derived CHECK 保证。
--    tenant / product 维度由复合 FK 与同行查找双重钉定，跨 Product / 跨租户
--    拼接不可达。回执行本身 append-only（trg_receipt_immutable），关联真实
--    性一经写入即不可改。──
CREATE FUNCTION pcprod.enforce_receipt_consistency() RETURNS trigger
    LANGUAGE plpgsql
    AS $$
DECLARE
    v_version pcprod.cognition_version%ROWTYPE;
    p_hash TEXT;
BEGIN
    SELECT * INTO v_version FROM pcprod.cognition_version
     WHERE tenant_id = NEW.tenant_id AND product_id = NEW.product_id
       AND id = NEW.version_id;
    IF NOT FOUND THEN
        RAISE EXCEPTION 'publication_receipt % references missing version %',
            NEW.id, NEW.version_id;
    END IF;
    IF NEW.proposal_id IS DISTINCT FROM v_version.source_proposal_id THEN
        RAISE EXCEPTION 'publication_receipt proposal % does not match version % source proposal %',
            NEW.proposal_id, NEW.version_id, v_version.source_proposal_id;
    END IF;
    IF NEW.snapshot_hash IS DISTINCT FROM v_version.snapshot_hash THEN
        RAISE EXCEPTION 'publication_receipt snapshot_hash does not match version % snapshot_hash',
            NEW.version_id;
    END IF;
    IF NEW.published_by IS DISTINCT FROM v_version.published_by THEN
        RAISE EXCEPTION 'publication_receipt published_by does not match version % published_by',
            NEW.version_id;
    END IF;
    SELECT proposal_content_hash INTO p_hash FROM pcprod.proposal
     WHERE tenant_id = NEW.tenant_id AND product_id = NEW.product_id
       AND id = NEW.proposal_id;
    IF p_hash IS NULL THEN
        RAISE EXCEPTION 'publication_receipt % references missing proposal %',
            NEW.id, NEW.proposal_id;
    END IF;
    IF NEW.proposal_content_hash IS DISTINCT FROM p_hash THEN
        RAISE EXCEPTION 'publication_receipt proposal_content_hash does not match proposal % frozen hash',
            NEW.proposal_id;
    END IF;
    RETURN NEW;
END;
$$;

-- ── 写账本身份锚不可变（F-06/§15.2/§15.7）：operation_id / command /
--    expected_content_hash / request_fingerprint / created_by 与所有权锚
--    (tenant_id, product_id, id) / 时间锚 created_at 是操作身份、幂等性与
--    请求真实性锚点，任何状态下不可改写（终态整行冻结另由
--    enforce_write_op_state 保证）；仅状态机进度 / 结果列（status /
--    git_commit_sha / retry_count / last_error / object_revision_id /
--    relationship_revision_id / version_id / updated_at）可按状态机演进。
CREATE FUNCTION pcprod.forbid_write_op_identity_mutation() RETURNS trigger
    LANGUAGE plpgsql
    AS $$
BEGIN
    IF (OLD.tenant_id IS DISTINCT FROM NEW.tenant_id)
       OR (OLD.product_id IS DISTINCT FROM NEW.product_id)
       OR (OLD.id IS DISTINCT FROM NEW.id)
       OR (OLD.operation_id IS DISTINCT FROM NEW.operation_id)
       OR (OLD.command IS DISTINCT FROM NEW.command)
       OR (OLD.expected_content_hash IS DISTINCT FROM NEW.expected_content_hash)
       OR (OLD.request_fingerprint IS DISTINCT FROM NEW.request_fingerprint)
       OR (OLD.created_by IS DISTINCT FROM NEW.created_by)
       OR (OLD.created_at IS DISTINCT FROM NEW.created_at) THEN
        RAISE EXCEPTION 'pcprod.write_operation % identity anchors are immutable', OLD.id;
    END IF;
    RETURN NEW;
END;
$$;

-- ── 写账本状态机（§15.7 + FIX-4 完整化）：全路径 allowlist——
--    正路径 pending→git_committed→completed；failed/abandoned 可自 pending 或
--    git_committed 进入；failed/completed/abandoned 三终态整行冻结（含同状态
--    下改字段）；禁止 pending→completed 直达与 git_committed→pending 回退。
--    非终态同状态更新（回填 git_commit_sha / retry_count / last_error / 结果
--    指针列）放行。
CREATE FUNCTION pcprod.enforce_write_op_state() RETURNS trigger
    LANGUAGE plpgsql
    AS $$
BEGIN
    IF OLD.status IN ('completed', 'failed', 'abandoned') THEN
        RAISE EXCEPTION 'pcprod.write_operation % is terminal (%); the record is immutable',
            OLD.id, OLD.status;
    END IF;
    IF (OLD.status = 'pending' AND NEW.status IN ('git_committed', 'failed', 'abandoned'))
       OR (OLD.status = 'git_committed' AND NEW.status IN ('completed', 'failed', 'abandoned'))
       OR (NEW.status = OLD.status)
    THEN
        RETURN NEW;
    END IF;
    RAISE EXCEPTION 'illegal pcprod.write_operation status transition % -> %', OLD.status, NEW.status;
END;
$$;

-- ── 写账本预留门（F-16/§15.7 步骤 1）：账本行只能以 pending 预留状态创建，
--    与审批行「必须建为 pending」（F-08）同一处置口径——禁止直插伪造
--    git_committed / completed / failed / abandoned 行绕过账本状态机
--    （状态机演进与身份锚不可变由 UPDATE 侧 trg_write_op_anchors /
--    trg_write_op_state 保证）。──
CREATE FUNCTION pcprod.enforce_write_op_insert_pending() RETURNS trigger
    LANGUAGE plpgsql
    AS $$
BEGIN
    IF NEW.status IS DISTINCT FROM 'pending' THEN
        RAISE EXCEPTION 'pcprod.write_operation % must be created pending (got %)',
            NEW.id, NEW.status;
    END IF;
    RETURN NEW;
END;
$$;

-- ── 证据主体锚不可变（复核可改判状态/结论，不换主体）──
CREATE FUNCTION pcprod.enforce_evidence_anchors() RETURNS trigger
    LANGUAGE plpgsql
    AS $$
BEGIN
    IF (OLD.subject_type IS DISTINCT FROM NEW.subject_type)
       OR (OLD.subject_object_revision_id IS DISTINCT FROM NEW.subject_object_revision_id)
       OR (OLD.subject_relationship_revision_id IS DISTINCT FROM NEW.subject_relationship_revision_id)
       OR (OLD.source_reference_id IS DISTINCT FROM NEW.source_reference_id) THEN
        RAISE EXCEPTION 'pcprod.evidence_assessment % subject/source anchors are immutable', OLD.id;
    END IF;
    RETURN NEW;
END;
$$;

-- 触发器挂接 ──────────────────────────────────────────────────────────────

CREATE TRIGGER trg_object_revision_immutable
    BEFORE DELETE OR UPDATE ON pcprod.object_revision
    FOR EACH ROW EXECUTE FUNCTION pcprod.forbid_row_update();
CREATE TRIGGER trg_document_revision_immutable
    BEFORE DELETE OR UPDATE ON pcprod.document_revision
    FOR EACH ROW EXECUTE FUNCTION pcprod.forbid_row_update();
CREATE TRIGGER trg_rel_revision_immutable
    BEFORE DELETE OR UPDATE ON pcprod.relationship_revision
    FOR EACH ROW EXECUTE FUNCTION pcprod.forbid_row_update();
CREATE TRIGGER trg_version_immutable
    BEFORE DELETE OR UPDATE ON pcprod.cognition_version
    FOR EACH ROW EXECUTE FUNCTION pcprod.forbid_row_update();
CREATE TRIGGER trg_vom_immutable
    BEFORE DELETE OR UPDATE ON pcprod.version_object_member
    FOR EACH ROW EXECUTE FUNCTION pcprod.forbid_row_update();
CREATE TRIGGER trg_vrm_immutable
    BEFORE DELETE OR UPDATE ON pcprod.version_relationship_member
    FOR EACH ROW EXECUTE FUNCTION pcprod.forbid_row_update();
CREATE TRIGGER trg_receipt_immutable
    BEFORE DELETE OR UPDATE ON pcprod.publication_receipt
    FOR EACH ROW EXECUTE FUNCTION pcprod.forbid_row_update();

CREATE TRIGGER trg_document_identity
    BEFORE UPDATE ON pcprod.document
    FOR EACH ROW EXECUTE FUNCTION pcprod.forbid_document_identity_mutation();

CREATE TRIGGER trg_object_delete
    BEFORE DELETE ON pcprod.cognition_object
    FOR EACH ROW EXECUTE FUNCTION pcprod.forbid_identity_delete();
CREATE TRIGGER trg_object_lifecycle
    BEFORE UPDATE ON pcprod.cognition_object
    FOR EACH ROW EXECUTE FUNCTION pcprod.enforce_object_lifecycle();
CREATE TRIGGER trg_relationship_delete
    BEFORE DELETE ON pcprod.cognition_relationship
    FOR EACH ROW EXECUTE FUNCTION pcprod.forbid_identity_delete();
CREATE TRIGGER trg_relationship_anchors
    BEFORE UPDATE ON pcprod.cognition_relationship
    FOR EACH ROW EXECUTE FUNCTION pcprod.enforce_relationship_anchors();

CREATE TRIGGER trg_rel_revision_endpoint_match
    BEFORE INSERT ON pcprod.relationship_revision
    FOR EACH ROW EXECUTE FUNCTION pcprod.enforce_rel_revision_endpoint_match();

-- 端点闭合：DEFERRED 约束触发器（同事务端点后置补齐合法，提交时不闭合即拒）。
CREATE CONSTRAINT TRIGGER trg_vrm_closure
    AFTER INSERT ON pcprod.version_relationship_member
    DEFERRABLE INITIALLY DEFERRED
    FOR EACH ROW EXECUTE FUNCTION pcprod.enforce_member_endpoint_closure();

-- 提案成员锚定（FIX-1）：draft 内成员可增/改/删；提案离开 draft 后一律冻结
-- （IMMEDIATE；DELETE 锚行取 OLD）。
CREATE CONSTRAINT TRIGGER trg_pom_anchored
    AFTER INSERT OR UPDATE OR DELETE ON pcprod.proposal_object_member
    DEFERRABLE INITIALLY IMMEDIATE
    FOR EACH ROW EXECUTE FUNCTION pcprod.enforce_proposal_member_anchored();
CREATE CONSTRAINT TRIGGER trg_prm_anchored
    AFTER INSERT OR UPDATE OR DELETE ON pcprod.proposal_relationship_member
    DEFERRABLE INITIALLY IMMEDIATE
    FOR EACH ROW EXECUTE FUNCTION pcprod.enforce_proposal_member_anchored();

CREATE TRIGGER trg_proposal_anchors
    BEFORE UPDATE ON pcprod.proposal
    FOR EACH ROW EXECUTE FUNCTION pcprod.forbid_proposal_content_mutation();
CREATE TRIGGER trg_proposal_transition
    BEFORE UPDATE ON pcprod.proposal
    FOR EACH ROW EXECUTE FUNCTION pcprod.guard_proposal_transition();
-- 提案人 kind 一致性（F-09）：INSERT 与 UPDATE 双向核验——draft 阶段改写
-- proposer_kind 冒充人类提案人同样拒绝（object_revision 为 append-only，
-- 仅 INSERT 需覆盖）。
CREATE TRIGGER trg_proposal_proposer_kind
    BEFORE INSERT OR UPDATE ON pcprod.proposal
    FOR EACH ROW EXECUTE FUNCTION pcprod.enforce_creator_principal_kind();
CREATE TRIGGER trg_object_revision_creator_kind
    BEFORE INSERT ON pcprod.object_revision
    FOR EACH ROW EXECUTE FUNCTION pcprod.enforce_creator_principal_kind();

CREATE TRIGGER trg_approval_insert_anchor
    BEFORE INSERT ON pcprod.approval_decision
    FOR EACH ROW EXECUTE FUNCTION pcprod.enforce_approval_decision();
CREATE TRIGGER trg_approval_decision
    BEFORE UPDATE ON pcprod.approval_decision
    FOR EACH ROW EXECUTE FUNCTION pcprod.enforce_approval_decision();
CREATE TRIGGER trg_approval_delete
    BEFORE DELETE ON pcprod.approval_decision
    FOR EACH ROW EXECUTE FUNCTION pcprod.enforce_approval_decision();

CREATE TRIGGER trg_version_product_normal
    BEFORE INSERT ON pcprod.cognition_version
    FOR EACH ROW EXECUTE FUNCTION pcprod.enforce_version_product_normal();

-- 发布回执 publisher 人类门（FIX-3 第 7 条同款，见 enforce_receipt_publisher_human）。
CREATE TRIGGER trg_receipt_publisher_human
    BEFORE INSERT ON pcprod.publication_receipt
    FOR EACH ROW EXECUTE FUNCTION pcprod.enforce_receipt_publisher_human();

-- 发布回执关联真实性（F-05，见 enforce_receipt_consistency；同名事件触发器
-- 按名称序先于 publisher 人类门执行，逐字段绑定核验在前）。
CREATE TRIGGER trg_receipt_consistency
    BEFORE INSERT ON pcprod.publication_receipt
    FOR EACH ROW EXECUTE FUNCTION pcprod.enforce_receipt_consistency();

CREATE TRIGGER trg_write_op_insert_pending
    BEFORE INSERT ON pcprod.write_operation
    FOR EACH ROW EXECUTE FUNCTION pcprod.enforce_write_op_insert_pending();

CREATE TRIGGER trg_write_op_anchors
    BEFORE UPDATE ON pcprod.write_operation
    FOR EACH ROW EXECUTE FUNCTION pcprod.forbid_write_op_identity_mutation();

CREATE TRIGGER trg_write_op_state
    BEFORE UPDATE ON pcprod.write_operation
    FOR EACH ROW EXECUTE FUNCTION pcprod.enforce_write_op_state();

CREATE TRIGGER trg_evidence_anchors
    BEFORE UPDATE ON pcprod.evidence_assessment
    FOR EACH ROW EXECUTE FUNCTION pcprod.enforce_evidence_anchors();

-- ══════════════════════════════════════════════════════════════════════════
-- 表/列注释（权威与边界提示）
-- ══════════════════════════════════════════════════════════════════════════

COMMENT ON SCHEMA pcprod IS
    'Product Cognition（PC = Product Cognition，非 ProjC）Product 级物理 schema（DEV-TASK-066/WP1-A）。所有权锚 (tenant_id, product_id) → core.product(tenant_id,id)；设计权威 dev-ai-om PRODUCT-PC-PHYSICAL-SCHEMA-DESIGN-V1-2026-12-16。';
COMMENT ON TABLE pcprod.cognition_object IS
    'Product PC 认知对象稳定身份：14 语义类型键（P1-05 冻结）+ Product 作用域稳定 object_key；product_profile/product_vision 单例（部分唯一索引）。origin_project_id 仅溯源（可空、不入所有权键）。';
COMMENT ON COLUMN pcprod.cognition_object.current_revision_id IS
    '可变工作指针（当前修订），绝不作为正式发布证明（P-2）；发布历史以 cognition_version 成员为准。';
COMMENT ON COLUMN pcprod.cognition_object.origin_project_id IS
    '可选溯源引用：发现该对象的来源 Project（provenance only，§3.1）；复合 FK 钉同租户，绝非所有权锚。';
COMMENT ON TABLE pcprod.cognition_version IS
    'Product 级已发布完整快照：行级不可变、无 status 列；head = (tenant,product) 内 version_no 最大的已发布行（O-4）。每提案至多一版（§15.2）。';
COMMENT ON TABLE pcprod.approval_decision IS
    '人类审批决定（每提案恰一行，append-only）：终态化时库层核验 decided_by 为 owning Team 有效活跃人类成员（权威表事实，非调用方 flag）。';
COMMENT ON TABLE pcprod.publication_receipt IS
    '成功发布回执（每提案至多一张 + 幂等键唯一，append-only）；失败终态记录于 proposal/write_operation。';
COMMENT ON COLUMN pcprod.write_operation.command IS
    'pcprod 域命令枚举（0032 域前缀惯例）；发布幂等键 = 服务端派生 pcprod-publish:{proposal_id}（§15.2，WP1-C 生成）。';
