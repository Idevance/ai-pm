-- 0067_retire_kb_pc_projc.sql — 旧 PC / KB / ProjC 领域物理退役。
--
-- 架构裁决（2026-12-17）：PC（Product Cognition）/ KB（Knowledge Base）/
-- ProjC（Project Cognition）由独立仓库 Idevance/cognition 全新演化；ai-pm
-- 不再拥有这三个领域的业务逻辑、领域模型、持久化实现与领域规则，且不为其
-- 保留兼容层。随代码退役（pc/、projc/、kb_service/、retrieval/、intake/、
-- kb_pc_analysis/kb_pc_handlers、analysis_report、identity-synthesis、
-- S01-05 baseline 等），本迁移物理删除仅服务旧领域的数据库对象。
--
-- Greenfield 政策（AGENTS.md §1/§7）：不迁移数据、不写兼容视图、不留过渡层。
--
-- 已逐一核实（2026-12-17，66 迁移全链重放实测 + 全仓引用扫描）后**保留**的
-- 近邻对象（有 AI-PM 消费者，非旧领域专属）：
--   * ai schema 文档容器族（ADR-06a 冻结共享容器，守卫测试
--     pm-infrastructure/tests/ai_container_guard.rs）：Git 知识空间、需求投影、
--     Goal、Discovery 提案、Task Contract、会话上下文共用；
--   * ai.cognition_run / ai.cognition_item / ai.project_knowledge：S01-04
--     认知 Run/条目/项目知识（AI-PM 上下文管理；viz 投影与会话上下文候选读取）；
--   * integration.inbound_event：AI-PM ingestion 链共用（ai.agent_feedback、
--     ai.analysis_run、integration.job 有外键指向它；旧 intake 链仅是历史写入方）；
--   * source.source_input + delivery.requirement_source_input：S02-I3 需求溯源
--     （AI-PM 需求业务，与旧 KB 无关）；
--   * integration.outbox_event 及其余 integration/delivery/ai/core 表：共享
--     管道与 AI-PM 业务。
--
-- 删除清单（依赖序）：
--   * ai.baseline_item / ai.project_baseline / ai.baseline_proposal
--     （S01-05 认知→基线面；仅集合内部互引用）；
--   * integration.intake_task → integration.intake_record
--     （intake_task 类型 CHECK 词汇 100% 旧领域：kb_analyze/pc_analyze/
--     pc_decide/kb_archive/kb_supply；无外部引用方）；
--   * integration.repo_analysis_report（旧仓库快照分析报告生命周期；
--     kb_revision_id/pc_source_id 指向本批删除的 schema，无外键约束）；
--   * schema kb（9 表）/ pc（18 表）/ projc（18 表）级联删除，含各自的守卫
--     函数、触发器、索引与 pc.v_revision_versioned 视图；
--   * schema platform（platform.embedding_config：KB/PC 向量检索通道的
--     bge-m3/Ollama 供给配置；消费者 Vector 通道已随检索栈退役；
--     REST 面 /v1/admin/embedding-config 已删）；
--   * outbox_event 中旧领域事件类型的历史行（DDL 无 event_type 约束，
--     纯数据清理；含已删目录行的 KnowledgeBaseWriteRequested）。

BEGIN;

DROP TABLE IF EXISTS ai.baseline_item;
DROP TABLE IF EXISTS ai.project_baseline;
DROP TABLE IF EXISTS ai.baseline_proposal;

DROP TABLE IF EXISTS integration.intake_task;
DROP TABLE IF EXISTS integration.intake_record;
DROP TABLE IF EXISTS integration.repo_analysis_report;

DROP SCHEMA IF EXISTS kb CASCADE;
DROP SCHEMA IF EXISTS pc CASCADE;
DROP SCHEMA IF EXISTS projc CASCADE;
DROP SCHEMA IF EXISTS platform CASCADE;

DELETE FROM integration.outbox_event
WHERE event_type IN (
    'intake.received',
    'kb.analysis.requested',
    'kb.analysis.completed',
    'kb.cognition_signal.emitted',
    'kb.memory.approved',
    'kb.document_revision.published',
    'pc.analyze.requested',
    'pc.decision.submitted',
    'pc.analysis.completed',
    'pc.change_proposed',
    'pc.conflict.detected',
    'pc.cognition.version_published',
    'pc.evidence_requested',
    'projc.change_proposed',
    'projc.cognition.version_published',
    'processing.failed',
    'KnowledgeBaseWriteRequested'
);

COMMIT;
