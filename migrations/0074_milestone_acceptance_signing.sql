-- 0074_milestone_acceptance_signing.sql
-- DEV-TASK-081 增量 2：SignAcceptance 单事务扩展（DEV-计划-005 v0.5 §6.3 契约；
-- DEV-计划-006 §8）。验收证据补判据映射列（§8：验收事务冻结自己的判据-证据
-- 映射）；验收记录补命令载荷哈希（§6.3 第 2 条：approval_id/幂等键绑定确切
-- 命令载荷，重复投递先查已完成结果再校验 expected revision）。

ALTER TABLE delivery.milestone_acceptance_evidence
    ADD COLUMN criterion_key text;

COMMENT ON COLUMN delivery.milestone_acceptance_evidence.criterion_key IS
    '该证据支撑的验收判据键（DEV-计划-006 §8 判据-证据映射；可空 = 一般性引用）';

ALTER TABLE delivery.milestone_acceptance
    ADD COLUMN command_payload_hash text;

COMMENT ON COLUMN delivery.milestone_acceptance.command_payload_hash IS
    'SignAcceptance 命令载荷哈希（DEV-计划-005 §6.3 第 2 条幂等绑定）';
