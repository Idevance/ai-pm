-- 0060：SEM 派发（SEM 自研执行通道切换）。
--
-- 语义（sem_execution port + run_dispatch::sem_dispatch）：
-- - SEM execution 标识 = delivery.task_run 主键（id），不另设映射列；
-- - sem_request_id 是 SEM 提交幂等键（HTTP `Idempotency-Key`）：
--   首提生成并持久化，业务重试必须复用同一值（换键 = SEM 幂等冲突）；
-- - executor_kind='sem' 表示该 Run 已提交 SEM 通道：claim 路径（Model A/B）
--   候选 SQL 排除该标记，runner 不认领 SEM 已提交的 Run。
--   既有约束 chk_delivery_executor_kind 只禁 delivery 走 'platform'，
--   'sem' 天然合法，无需扩展；
-- - executor_session / pid 进程证据列自本迁移起**弃用**（声明保留不删）：
--   本机执行路径（CodexExecutor spawn/terminate）已下线，新值只来自
--   MCP 设备路径（run_context: executor_kind='mcp'）。

ALTER TABLE delivery.task_run ADD COLUMN sem_request_id uuid;
ALTER TABLE delivery.task_run ADD COLUMN sem_released_at timestamptz;

COMMENT ON COLUMN delivery.task_run.sem_request_id IS
    'SEM submit idempotency key (HTTP Idempotency-Key). First submission generates and persists it; retries must reuse the same value. SEM execution_id = delivery.task_run.id.';
COMMENT ON COLUMN delivery.task_run.sem_released_at IS
    'Timestamp when Platform confirmed release (bound/unbound) to SEM for a terminal SEM-dispatched run; NULL means release compensation sweep still owes SEM a release.';

CREATE INDEX idx_task_run_sem_release_pending
    ON delivery.task_run (project_id, id)
    WHERE executor_kind = 'sem'
      AND sem_released_at IS NULL
      AND status IN ('cancelled', 'failed', 'timed_out', 'succeeded');
