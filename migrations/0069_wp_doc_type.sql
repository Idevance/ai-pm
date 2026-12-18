-- 0069_wp_doc_type.sql
-- DEV-TASK-075：WorkPackage 修订使用 Markdown+Git 权威（DEV-计划-002 §3.3），
-- 文档身份落在 ai.project_document（ADR-06a 冻结的共享容器）——为新增使用方
-- `work-package` 扩展 doc_type 白名单（应用侧常量 knowledge::DOC_TYPES 同步）。

ALTER TABLE ai.project_document
    DROP CONSTRAINT project_document_doc_type_check;

ALTER TABLE ai.project_document
    ADD CONSTRAINT project_document_doc_type_check CHECK ((
        doc_type = ANY (ARRAY['requirement'::text, 'decision'::text, 'architecture'::text,
                              'knowledge'::text, 'work-package'::text])));

-- 幂等账本的命令白名单同步（DEV-TASK-075：bind_work_package_projection）
ALTER TABLE ai.knowledge_write_operation
    DROP CONSTRAINT knowledge_write_operation_command_check;

ALTER TABLE ai.knowledge_write_operation
    ADD CONSTRAINT knowledge_write_operation_command_check CHECK ((
        command = ANY (ARRAY['create_document'::text, 'submit_proposal'::text,
                             'confirm_redline'::text, 'veto_revision'::text,
                             'bind_requirement_projection'::text,
                             'bind_work_package_projection'::text])));
