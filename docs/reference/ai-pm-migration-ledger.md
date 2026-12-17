# 迁移台账（Migration Ledger）

> 统一登记迁移号段的预留与占用（评审 P1-1 收编产物，2026-11-02）。
> 规则：① 设计稿预留**不锁定**实施——实施以先到者为准，后到者按台账顺移并回填本表；② 取号前必须先对账本表与 `migrations/` 实况；③ 实施完成后把「状态」置为「已应用」并填文件名。

## 〇、基线合并（2026-11-09，冻结点 squash，编号自此重启）

旧链 0001~0065（64 文件，0029 历史空号）已在全会话冻结点合并为 **`migrations/0001_baseline.sql`**（pg_dump 终态提取，非朴素拼接；新链建库 vs 旧链建库 schema/data 逐行 diff 为零）。约束与影响：

- **后续新迁移自 0002 起编号**，不再受旧链历史与空号约束；
- **存量数据库不兼容**：旧链库的 `_sqlx_migrations` checksum 与新链对不上，`sqlx::migrate!` 会拒迁（pm-api 启动即 migrate，fail-fast）——本机容器与 **.10 服务器栈**升级前须**重锚**（drop 重建；或 pg_dump/restore 后清账重放 0001）；
- 迁移文件文本断言用例（migration_0012/0014 的 `migration_file_is_present_and_forward`）与 `scripts/upgrade-drill-0028-to-0031.sh` 演练随之退役（无迁移链即无升级场景）；migration_0064.rs 的手工建链「收敛路径」用例同样退役，fresh DDL 断言保留；
- 下节历史「已应用」表保留为审计记录，文件名不再对应 `migrations/` 现存文件；
- DK 系列在途迁移（DK-A conversation_discovery_link，取号链 0063→0066）已改取 **0002**，见下表。

### 〇·二、基线后在途迁移（权威 = `migrations/` 目录，编号自 0002 起）

| 号 | 文件 | 任务 | 状态 |
|---|---|---|---|
| 0002 | `0002_conversation_discovery_link.sql` | DK-A 对话编排底座：`ai.conversation.discovery_session_id` 1 列 + 三元组外键 `(tenant_id, project_id, discovery_session_id) → discovery.discovery_session(tenant_id, project_id, id)`（比设计稿 (tenant_id,id) 更严：钉同项目）+ 部分索引；无回填——设计 `docs/product/ai-pm-dialog-orchestration-design-v1.md` §9.2-①（D-DK-2）。**取号史**：设计稿预留 0063 → 并行批依次取走 0063/0064/0065 → 顺移 0066 → **2026-11-09 冻结点基线合并后改取 0002**（§〇） | 已实施（2026-11-09，DK-A 收官；验收 `docs/product/ai-pm-dk-a-acceptance-record-v1.md`，1226/1226 全绿） |
| 0003 | `0003_conversation_context_anchor.sql` | 对话上下文整合 Batch 2：`ai.conversation.context_anchor` jsonb 可空 1 列（线程级上下文锚点，建会话时定格、消息级不收，D-IC-1）+ 三重 CHECK（对象形态 / 键白名单 `project_id, project_name, repository_name, default_branch, repository_role` 减法表达 / 锚点 project_id 与行同项目）；NULL=无锚点，存量零回填——设计 `docs/product/ai-pm-assistant-context-integration-plan-v1.md` §三 Batch 2；服务端配套 `POST /conversations` 锚点校验（`deny_unknown_fields` + 仓库真实性 400）。**取号史**：DK-F 分支台账曾代登在途；0004 已由 DK-F 占用（llm_call_record_metadata），本表 0003 行=占用者就地登记 | 已实施（2026-11-09，整合会话 sess_05e4b2f0；pm-api ai_conversations 10/10 + pm-application 909/909 + pm-ai 154/154 绿） |
| 0004 | `0004_llm_call_record_metadata.sql` | DK-F 真栈联调：`ai.llm_call_record.metadata` JSONB 可空 1 列（无回填、无约束/索引）；编排轮次写 `sections_dropped` 等——设计 §5.3/§8.3-D2（D-DK-7 硬验收）；缺口登记 `docs/product/ai-pm-dk-f-step0-verification-v1.md` G-2。**取号史**：初取 0003 → 并行会话 0003_conversation_context_anchor 先占（其库已应用）→ DK-F 顺移 **0004**（2026-11-09） | 已实施（2026-11-09，DK-F §8.3 全表 30/30 PASS；随 §八合并执行进 master） |
| 0005 | `0005_conversation_interaction.sql` | 对话上下文整合 Batch 3C：`ai.conversation_interaction` 新表（交互终态权威：action/status/reason/option_id/answer/decided_by/reference 列 + UNIQUE(message_id) 一卡一生命周期 + reject 必带 reason / decision 必带 option_id CHECK + conversation/message FK 引主键）+ 同事务信封 `metadata.envelope.status` 终态化回读（A-21）——设计同上 §三 Batch 3C（D-IC-7=A）；REST `POST .../messages/{mid}/interaction`（终态幂等 200 重放 / 换 action 409 / 属主外 404 同形）。**取号史**：计划稿预估 0004 → DK-F 先占 0004（llm_call_record_metadata）→ 顺移 **0005**（2026-11-09，台账纪律 2） | 已实施（2026-11-09，整合会话 sess_05e4b2f0；pm-api ai_interactions 7/7 + 三 crate 1070/1070 绿） |
| 0010 | `0010_design_domain.sql` | S03 设计与技术决策域：新建 `design` schema 九表（design/design_revision 内容不可变守卫/design_requirement 绑需求修订/adr 六态/adr_revision 提交后冻结/adr_design_revision/adr_requirement/review_finding/design_approval 专表三 kind pending 唯一/implementation_baseline 冻结不可变守卫）+ `delivery.task.implementation_baseline_id` 追溯列——总体设计 `docs/scenarios/s03/ui/smark-pm-s03-01-analysis-design-technical-decisions-v1.md` Q1~Q5 裁决 + 核验基线 `docs/scenarios/s03/S03-00-code-facts-report.md` 七缺口 | 已实施（2026-11-10，S03 后端批；验收 `docs/scenarios/s03/S03-01-backend-implementation-report-v1.md`，SC-01~08 集成测试全绿 + 全 workspace 回归） |
| 0011 | `0011_task_plan_domain.sql` | S04 任务计划域：新建 `plan` schema（task_plan 聚合根 draft/in_review/approved/superseded + task_plan_revision 内容不可变守卫）+ `design.design_approval` 增 plan_id/kind 'task_plan'（审批基座复用）+ `delivery.task` 增 plan_revision_id/plan_task_key 追溯列与部分唯一索引（幂等正式化）——设计 `docs/scenarios/s04/ai-pm-s04-backend-design-proposal-v1.md` Q1/Q2/Q3/Q5/Q6 裁决 | 已实施（2026-11-10，S04 后端批；验收 `docs/scenarios/s04/S04-01-backend-implementation-report-v1.md`，全链集成测试 5/5 绿 + 全 workspace 回归） |
| 0012 | `0012_system_embedding_config.sql` | 系统级 embedding 供给配置：新建 `platform` schema 单行表 `platform.embedding_config`（`id smallint PK CHECK(id=1)` 强制单例；endpoint/model/enabled/updated_by/updated_at；种子 `http://192.168.2.10:11434/v1` + `bge-m3`，enabled=false——Vector 通道 G-3 门控，配置先行消费后置）。配套 REST `GET/PUT /v1/admin/embedding-config` + `POST /v1/admin/embedding-config/test`（实调 `/embeddings` 返回 `{ok, dims, latency_ms, error}`，写门 `require_system_admin`）+ 前端系统设置页（`/admin/settings`） | 已实施（2026-11-10，平台管理面批；验收 `crates/pm-application/tests/system_embedding_config.rs` 5/5 绿 + 前端 `AdminSettingsView.test.ts` 4/4 绿 + i18n 命名空间对齐） |
| 0013 | `0013_task_run_event.sql` | S05 执行监控最小事件面（roadmap §9 最小方案）：`delivery.task_run_event` 追加式事件账（幂等键 UNIQUE(run_id,event_type,lease_generation,dedupe_tag) + ON CONFLICT DO NOTHING；event_type 八值 CHECK；禁 UPDATE trigger；tenant/project 维度冗余列、无数据库级 FK）+ `pm-application/src/run_events.rs` 唯一写入入口（与主操作同事务打点：claim/续领/启动/阶段/终态/命令四态/归档取消）+ REST `GET /v1/pm/task-runs/{run_id}/events` 与 `/summary`——现状对照 `docs/scenarios/s05/S05-00-code-facts-and-gap-analysis-v1.md` 缺口 S05-05。**取号史**：0012 被 master 在途工作占用（system_embedding_config）→ 本批取 **0013**（台账纪律 1：max+1）；0012 已于同日合入 master，两号不冲突 | 已实施（2026-11-10，S05 后端批 1；验收 `docs/scenarios/s05/S05-run-events-monitoring-report-v1.md`） |
| 0014 | `0014_task_knowledge_pin.sql` | S05-02 执行上下文注入闭环（批 3）：`delivery.task_knowledge_ref` 增 `pinned_revision_no integer NULL`（CHECK ≥1）——NULL=取该文档最新 published 修订（默认，不落后）；非空=人工确认时钉定的版本（可复现）。配套 `pm-application/src/task_knowledge.rs`（锚点绑定/回填/章节解析）、锚点生产链路（`pm_write::link_task_requirement` 同事务生成 + `requirement_projection::bind_projection` 投影后回填）、`RunContract.knowledge_sections[]`（additive 正文注入，开关 `AI_PM_KNOWLEDGE_SECTION_INJECTION` 默认 off，`contract_version` 不跳）+ `knowledge_refs[].pinned_revision_no`——用户裁决「显式锚点 + 人工确认」；差异说明 `docs/architecture/knowledge-services/kp-s05-knowledge-injection-contract-deviations-v1.md`（D-KP-S05-1）+ D2 §4.2 映射表补行 | 已实施（2026-11-10，S05 后台批 3；验收 `docs/scenarios/s05/S05-batch3-knowledge-injection-report-v1.md`） |
| 0015 | `0015_task_schedule.sql` | 任务调度列（planned_start_at/planned_end_at/estimate_hours）+ 列级注释 | 已实施（2026-11-10；本行 2026-11-12 由 V0-2 批次补登——台账此前漏记 0015~0019，见 0020 行取号说明） |
| 0016 | `0016_docproc_domain.sql` | docproc 域四表（文档处理 TD-01~05） | 已实施（2026-11-10；补登同上） |
| 0017 | `0017_kb_docproc_source_ref.sql` | kb 文档来源引用列 | 已实施（2026-11-10；补登同上） |
| 0018 | `0018_team_llm_catalog.sql` | Team LLM Model Catalog（`ai.team_llm_model` + (tenant_id,id) 组合唯一键） | 已实施（2026-11-10；补登同上） |
| 0019 | `0019_conversation_context_item.sql` | 会话级对象上下文条目（CX1，AI-02） | 已实施（2026-11-10；补登同上） |
| 0020 | `0020_visualization_artifact.sql` | Visualization Engine 基础表：新建 `viz` schema 四表（artifact 状态机+发布不可变守卫触发器 / approval 与 artifact 状态机分离+每槽位 pending 部分唯一索引+裁决锚点不可变守卫 / render_output 按 format 分列 text&#124;bytea / slot_config 保留期与版本上限）+ `viz_artifact_nature_publish_check`（explanatory 不得 published）——设计 `docs/visualization/ai-pm-viz-13-v0-2-data-model-design-v1.md`（并入 ADR V1.0.1 附录 A）。**取号史**：初稿按"必须 > 历史最大 0060"取 0061；**2026-11-12 实测复核推翻该假设**——台账 §〇 明文新链自 0002 起不受旧链约束，且真实环境 `_sqlx_migrations` = max 18 / 18 条**无旧链残留** → 按「当前目录最大 0019 + 1」改为 **0020**（纠错记录留存，便于审计） | 已建档（2026-11-12，V0-2 批；迁移链经 sqlx::test 全量重放验证 7 例绿） |
| 0021 | `0021_ssh_key_key_type.sql` | 放宽 `integration.project_ssh_key.key_type` CHECK：'ed25519'（生成路径 DEFAULT）+ ssh-keygen 推导公钥首 token（ssh-ed25519/ssh-rsa/ecdsa-sha2-nistp256/384/521）——支撑仓库设置页「粘贴自有私钥」导入端点（POST /v1/pm/projects/{id}/ssh-keys/import） | 已实施（2026-11-13，仓库 SSH 私钥导入批；取号 = 目录最大 0020 + 1） |
| 0022 | `0022_ssh_key_multi.sql` | `project_ssh_key` 多行化：加 `id` 改 PK(id)、`is_default`（每项目至多一把，部分唯一索引）、UNIQUE(project_id,label)（同名导入=替换该把）、`project_repository.ssh_key_id` 加 FK RESTRICT——升级为「多把 key + 仓库级绑定」，未绑定仓库回退默认 key（应用层回退解析单一实现） | 已实施（2026-11-13，SSH key 仓库级绑定批；取号 = 目录最大 0021 + 1） |
| 0063 | `0063_team_project_ownership.sql` | TEAM-COLLAB Greenfield：Project 归属唯一 owning Team（`core.project.team_id` NOT NULL + (tenant_id,team_id) 复合外键）+ Team/Product (tenant_id,id) 复合唯一锚 + Product/TeamMember/ProductMember/ProductProjectLink 同租户复合外键 + project(team_id,status) 索引——设计 `dev-ai-om/docs/designs/PROJECT-TEAM-OWNERSHIP-MODEL-V1.md`（物理 SQL 以本仓实际迁移链为准，不照抄设计稿） | 已实施（2026-12-09，TEAM-COLLAB 批；分支 `feat/team-wide-collaboration-greenfield`） |
| 0064 | `0064_drop_approver_grant.sql` | TEAM-COLLAB Greenfield：废止 Project Approver 显式授权模型（正式知识确认统一为 owning Team 有效人类成员；`core.approver_grant` 删表，grant/revoke/list REST 面随批删除） | 已实施（2026-12-09，TEAM-COLLAB 批） |
| 0065 | `0065_system_team_fixture_anchor.sql` | SYSTEM_TENANT 夹具锚扩展：dev-off 人类主体 + System Team（FIXTURE_TEAM=0x7ea1）+ Owner 成员行（幂等种子；仅供集成测试/本地种子，生产租户不受影响） | 已实施（2026-12-09，TEAM-COLLAB 批） |
| 0066 | `0066_fixture_team_lockdown.sql` | TEAM-COLLAB Greenfield-002 / DEV-TASK-030：撤销 `PUBLIC` 对 `core.fixture_team_id(uuid)` 的 EXECUTE 权限，并显式保持 `SECURITY INVOKER`；配套移除 bootstrap 合成路径对 fixture-team 的惰性回退，防止运行时通过夹具函数为任意租户铸造 Team | 已实施（2026-12-09，DEV-TASK-030，经 #57 入分支；2026-12-13 补登台账；`bootstrap_fixture_lockdown.rs` 覆盖权限、函数安全属性及缺失 Team 时 fail-closed） |
| 0067 | `0067_retire_kb_pc_projc.sql` | 旧 PC/KB/ProjC 领域物理退役（架构裁决 2026-12-17：三域由 Idevance/cognition 独立演化，ai-pm 不再拥有其业务逻辑/领域模型/持久化，不留兼容层）：DROP SCHEMA kb（9 表）/pc（18 表）/projc（18 表）+ platform（embedding_config）级联；DROP integration.intake_task/intake_record（类型词汇 100% 旧领域）/repo_analysis_report（旧分析报告生命周期）；DROP ai.baseline_proposal/baseline_item/project_baseline（S01-05 认知→基线面）；DELETE outbox_event 旧领域事件历史行。**保留**（逐对象核实有 AI-PM 消费者）：ai 文档容器族（ADR-06a，守卫 `ai_container_guard.rs`）、ai.cognition_run/cognition_item/project_knowledge（S01-04 + viz + 会话上下文）、integration.inbound_event（ingestion 链共用）、source.source_input + delivery.requirement_source_input（需求溯源）。代码侧同批退役：pc/、projc/、kb_service/、retrieval/、intake/、kb-pc-contracts crate、kb_pc_analysis/kb_pc_handlers、analysis_report、identity-synthesis、pm_baseline、/v1/kb·pc·projc·retrieval·admin 路由 | 已实施（2026-12-17，退役清理批，经 #65 合入 master）。`migration_0067.rs` 覆盖对象删除/保留与 outbox 事件清理边界。撞号结果：#65 先行合入，0067 归属本退役迁移；WP1-A pcprod（PR #64，未合）合入前须将其 pcprod 迁移顺移 0068 并同步改文件名与本表。 |
| 0068 | `0068_product_pc_schema.sql` | Product PC（PC = Product Cognition）WP1-A：新建 `pcprod` schema 19 表（对象/文档/版本/成员/提案/审批/回执/来源/证据/写账本）+ (tenant_id, product_id) → core.product(tenant_id,id) 复合所有权锚 + 精确修订复合 FK + 版本端点闭合 DEFERRED 约束触发器 + 不可变历史守卫 + 发布门（core.product.status='normal'）+ 人类审批门（权威表核验）；Git 为 Markdown 正文唯一权威，document_revision 无正文列；复用既有 audit/outbox 不建平行表——设计权威 dev-ai-om `PRODUCT-PC-PHYSICAL-SCHEMA-DESIGN-V1-2026-12-16`；取号史：Owner 授权钉定基线 f040e941（当时迁移头 0066）原取号 0067 → #65 先行合入占用 0067（`0067_retire_kb_pc_projc.sql`），2026-12-17 PR #64 rebase 至 master `24e1d6b0`（#66 后）时顺移为 0068，文件随号改名，DDL 业务逻辑不变 | 已实施（2026-12-16，DEV-TASK-066 WP1-A，分支 `feat/product-pc-wp1a-schema`；2026-12-17 rebase 至 master 24e1d6b0 并顺移 0068；验收 `crates/pm-infrastructure/tests/migration_0068.rs`）。**2026-12-16 复审定向修正**（PR #64 Owner 授权四项 FIX，同文件原位修订）：FIX-1 成员锚定 DELETE 以 OLD 为锚（draft 可删成员）；FIX-2 approval_decision 终态整行冻结；FIX-3 发布门完整化（approved proposal + approved 审批行 + hash/expected-version 一致 + publisher 人类成员门，cognition_version 与 publication_receipt 双侧，审批行创建即钉定 hash+expected version）；FIX-4 write_operation 完整 allowlist 状态机（三终态整行冻结）。**2026-12-16 全量缺陷修复与最终复验轮**（同文件原位修订，PR #64 Draft）：F-05 publication_receipt 关联真实性触发器（proposal_id=snapshot_hash=published_by=冻结哈希与所引 Version/Proposal 逐字段绑定 + 幂等键派生 CHECK pcprod-publish:{proposal_id}）；F-06 write_operation 身份锚不可变触发器（operation_id/command/expected_content_hash/request_fingerprint/created_by/所有权锚/时间锚）；F-08 补全（审批行 INSERT 决策字段全 NULL；终态化复核提案仍处 submitted 且 hash/expected 锚一致）；F-07 DB 侧锁序（发布门 product FOR UPDATE → proposal/approval FOR SHARE，§15.1 步骤 3→5→6 子序；Team/Member/Principal 屏障与完整事务编排仍属 WP1-C）；F-09 proposer_kind 一致性核验扩展到 UPDATE；F-10 proposal created_at/submitted_at 锚冻结；F-11 对象/关系禁止自我承接；F-12 document 稳定身份冻结；F-13 版本号连续（head+1）入库门；F-14 触发器内提案状态读取 FOR SHARE 钉定并发窗口；同轮独立审计后追加：F-15 对象/关系行 id 与所有权锚冻结 + 自承接比较改 NEW.id（关 id 换写绕过）、F-16 write_operation 预留门（INSERT 仅允许 pending，禁直插伪终态）、显式对账 §15.1 步骤 5/6 设计文本 FOR UPDATE（WP1-C 应用事务）与触发器侧 FOR SHARE 读钉定的分层关系；回归测试扩充至 11 用例（含 F-15/F-16 负例） |

## 一、已应用（历史审计——文件已并入 0001_baseline.sql）

| 号 | 文件 | 任务 | 状态 |
|---|---|---|---|
| 0001–0021 | `migrations/0001_core.sql` … `0021_task_dependency.sql` | 既有 | 已应用 |
| 0041 | `0041_team_llm_provider.sql` | Team LLM Provider Management Phase 1（DEC-LLM-001~004；R-LLM-01/02 修复） | 已应用（2026-11-06） |
| 0042 | `0042_s02_i2_projection.sql` | S02-I2 Markdown 反向投影（并行会话） | 已应用（2026-11-06） |
| 0043 | （预留→本批） | Project AI Model Policy（§10.2 项目指定 Provider） | 实施中（2026-11-06） |
| 0044 | `0044_team_onboarding.sql` | Team Onboarding（Team≡tenant 扩展：slug/description + 邀请三表；feat/team-onboarding 已合入 master） | 已应用（2026-11-06） |
| 0045 | `0045_s02_i3_source_traceability.sql` | S02-I3 来源与追溯（5936105 曾以 0044 提交，与 Team Onboarding 撞 sqlx 版本号 → DEF-01 P0，2026-11-07 顺移） | 已应用（2026-11-06） |
| 0046 | `0046_acp_communication_face.sql` | S03-ACP 通信面切片（ACP-01/02/08，设计稿 docs/scenarios/s03/ui/acp/smark-pm-s03-acp-slice-design-acp01-02-08-v1.md V1.1；R-ACP-6 原裁 0045 起，0045 已被 s02_i3 顺移占用 → 本迁移顺移 0046） | 已应用（2026-11-07） |
| 0047 | `0047_interaction_response.sql` | S03-ACP ACP-03 Human Response（interaction_response 表 + REST 回复入口同事务 continue 下发） | 已应用（2026-11-07） |
| 0048 | `0048_kb_pc_intake.sql` | KB-PC 服务化 Phase 1-3 Intake（intake_record + intake_task；**原 0046_kb_pc_intake，后实施者顺移——0046 已被 ACP 通信面占用，双 0046 撞号修复**；已建专用容器 aipm-kbpc-pg:16447 需重置后复测） | 已应用（2026-11-07，KB-PC 会话） |
| 0049 | `0049_client_registry.sql` | V-05-1 Client Registry 纵切（device 四列+双唯一约束+task_run.lease_client_id 复合外键+回填三分类）——设计 `docs/project-ai-team-v2/ai-pm-v05-client-registry-design-v1.md`（联合裁决通过 + 约束 A/B/C） | 已应用（2026-11-08，WP-B 实施批；真实栈 E2E 待联调批） |
| 0050 | `0050_response_delivery.sql` | ACP-04 Delivery 持久化（一回复一账 UNIQUE(response_id)；重投复用原行 attempt+1；generation 恒 1；continuation_id 前向可空）——契约同上（联合裁决五问通过） | 已应用（2026-11-08，批 2 实施；E2E 待联调批） |
| 0051 | `0051_continuation.sql` | ACP-05 Continuation 正式身份与状态机（UNIQUE(run_id,generation)；open→started→consumed/closed+frozen；身份三件冻结之三=continuation.id）——同上契约（暂定确认→已实施；Recovery 批已先行） | 已应用（2026-11-08，批 4） |
| 0052 | `0052_recovery_foundation.sql` | Recovery Foundation（`worker_command.reacquired_generation` + `task_interaction.previous_chain_id` 链间弱关联）——批 3 实施（联合基线 §4） | 已应用（2026-11-08） |
| 0053 | `0053_checkpoint1_kb_pc_minimal.sql` | Checkpoint-1 最小纵切：KB/PC 目标表最小子集（kb.document/revision + pc.object_type/cognition_object/cognition_revision/source/evidence；正文暂存 PG、关系/版本/提案/冲突面不建——偏差登记在迁移头注）——取号时 0052 尚为 tentative 预留，按台账纪律 max+1 取号（Recovery 批后实施占 0052，双方无撞号） | 已应用（2026-11-08，checkpoint-1 会话） |
| 0054 | `0054_acp06_07.sql` | ACP-06 Checkpoint 登记元数据（正文在 Workspace）+ ACP-07 Deadline 重新授权（独立审计/有效期；T3 不改原 deadline）——联合设计 acp06-07-joint-v1.md（批 5） | 已应用（2026-11-08） |
| 0022 | `0022_delivery_manifest.sql` | T-041（D4） | 已应用（2026-11-02） |
| 0023 | `0023_run_executor_hardening.sql` | T-032 | 已应用 |
| 0024 | `0024_knowledge_section_index.sql` | T-060（知识索引 V2） | 已应用（2026-11-02） |
| 0025 | `0025_discovery.sql` | T-083（Discovery 数据模型） | 已应用（2026-11-02） |
| 0026 | `0026_delivery_review.sql` | T-043（D5） | 已应用（2026-11-02） |

## 二、已预留（设计稿已过稿/提交，未实施）

| 号 | 预留者 | 设计稿 | 内容 | 备注 |
|---|---|---|---|---|
| ~~0024~~ | ~~T-060（知识索引 V2）~~ → **已实施** | `docs/architecture/knowledge-services/ai-pm-t060-knowledge-index-v1.md` §4 | `0024_knowledge_section_index.sql` | 2026-11-02 先到先得，已落「一、已应用」 |
| ~~0025~~ | ~~T-083（Discovery 数据模型）~~ → **已实施** | `docs/reference/ai-pm-project-discovery-v1.md` §附录A | `0025_discovery.sql` | 2026-11-02 已落「一、已应用」；实施时补 `ai.document_proposal` 租户内唯一键（0019 清单遗漏） |
| 0027 | 空闲（缓冲） | — | — | 供下一任务（注：0022–0040 已由各任务就地取号应用，本表「二」仅存历史；新取号以 `ls migrations/` 实况为准） |

## 三、纪律

1. 新设计稿取号：先读本表 → 再 `ls migrations/` 核实 → 预留号 = `migrations/` 最大号 + 1 与本表最大预留号 + 1 的较大者。
   **旧链（0001~0065，已并入 0001_baseline.sql）的历史号不参与取号计算**——§一「已应用（历史审计）」区的号段仅作审计，新号只看 §〇·二 与 `migrations/` 实况。
   若怀疑某环境残留旧链 `_sqlx_migrations` 记录，先查该环境 `SELECT max(version) FROM _sqlx_migrations`（2026-11-12 实测真实环境 = 18，无残留）。
2. 实施撞号：后实施者无条件顺移，不得改已应用迁移；顺移后同步回填本表 + 自己的设计稿。
3. 本表由每个取号/顺移动作的执行任务就地维护（含在对应 `chore(todo)` 或 `feat` 提交内）。
