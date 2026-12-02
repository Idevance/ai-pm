-- 0061：viz.artifact 挂接 smark-artifact-service 正身引用
--
-- 背景：artifact 自研渲染链下线，产物正身迁往独立部署的 smark-artifact-service
-- （ADR-ART-001 / viz-27 集成边界）。viz.artifact 降级为业务投影行
-- （slot / version_no / 审批状态 / spec_hash / source_hash），正身由服务承载：
--   - service_artifact_id：服务侧 Artifact（幂等锚 = slot_key，每槽位一个）；
--   - service_version_id ：服务侧 pending 版本会话（draft 创建即建，发布 =
--     commitVersion + setCurrentVersion，当前指针切换在服务侧）。
--
-- 两列可空：仅作服务侧引用记录，不做 NOT NULL 约束（服务不可达时写路径在
-- 应用层 fail-closed，本地永不产生无引用行；列上不加 FK——跨服务无外键，
-- 对齐仓库「跨聚合无 FK」惯例）。

ALTER TABLE viz.artifact ADD COLUMN service_artifact_id uuid;
ALTER TABLE viz.artifact ADD COLUMN service_version_id uuid;

COMMENT ON COLUMN viz.artifact.service_artifact_id IS 'smark-artifact-service 侧 Artifact 正身 id（幂等锚 = slot_key）';
COMMENT ON COLUMN viz.artifact.service_version_id IS 'smark-artifact-service 侧版本会话 id（pending→ready→current 由服务承载）';

-- 读侧加速：详情/对账按服务 id 反查本地投影行
CREATE INDEX idx_viz_artifact_service_ref ON viz.artifact (service_artifact_id) WHERE service_artifact_id IS NOT NULL;
