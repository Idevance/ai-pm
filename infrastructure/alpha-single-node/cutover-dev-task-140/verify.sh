#!/usr/bin/env bash
# DEV-TASK-140 cutover 步骤 5：切换后验证（runbook §5）。
# 环境：PG_CONTAINER、DATABASE_URL；可选 REPO_MIGRATIONS（默认仓库 migrations/）。
set -euo pipefail

: "${PG_CONTAINER:?PG_CONTAINER 未定义}"
: "${DATABASE_URL:?DATABASE_URL 未定义}"
DB_NAME="$(sed -E 's|.*/([^/?]+)(\?.*)?$|\1|' <<< "$DATABASE_URL")"
REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../../.." && pwd)"
MIG_DIR="${REPO_MIGRATIONS:-$REPO_ROOT/migrations}"

fail=0

echo "==> [1/3] _sqlx_migrations 计数 == 仓库迁移链文件数"
REMOTE_COUNT="$(docker exec "$PG_CONTAINER" psql -U postgres -d "$DB_NAME" -t -A -c \
  "SELECT count(*) FROM _sqlx_migrations")"
LOCAL_COUNT="$(ls "$MIG_DIR"/*.sql | wc -l)"
if [ "$REMOTE_COUNT" -eq "$LOCAL_COUNT" ]; then
  echo "    OK：${REMOTE_COUNT} 个迁移全部应用"
else
  echo "    FAILED：库内 ${REMOTE_COUNT} != 仓库 ${LOCAL_COUNT}（迁移未跑完或链不一致）"
  fail=1
fi

echo "==> [2/3] schema 负例：无 Owner 的 Task 插入必须被约束拒绝"
if docker exec -i "$PG_CONTAINER" psql -U postgres -d "$DB_NAME" -v ON_ERROR_STOP=1 -q <<'SQL'
DO $$
BEGIN
    INSERT INTO delivery.task (id, project_id, title, tenant_id)
    VALUES (gen_random_uuid(), gen_random_uuid(), 'xor-negative-probe', gen_random_uuid());
    RAISE EXCEPTION 'XOR-NOT-ENFORCED';
EXCEPTION WHEN check_violation OR foreign_key_violation THEN
    NULL;  -- 任一约束拒绝即满足「无 Owner 任务不可存在」
END $$;
SQL
then
  echo "    OK：无 Owner 插入被拒（预期行为）"
else
  echo "    FAILED：无 Owner 插入未被拒"
  fail=1
fi

echo "==> [3/3] 关键约束存在性"
ok=1
for obj in "delivery.task|ck_task_owner_xor" \
           "delivery.task|ck_task_project_owned_context" \
           "delivery.task_revision|uq_task_revision_tenant_task" \
           "delivery.task_product_acceptance|uq_tpa_revision_product" \
           "delivery.work_package_task|work_package_task_pkey" \
           "ai.project_document|ck_project_document_scope"; do
  T="${obj%%|*}"; C="${obj##*|}"
  N="$(docker exec "$PG_CONTAINER" psql -U postgres -d "$DB_NAME" -t -A -c \
    "SELECT count(*) FROM pg_constraint WHERE conrelid='$T'::regclass AND conname='$C'")"
  if [ "$N" = "1" ]; then echo "    OK：$T.$C"; else echo "    MISSING：$T.$C"; ok=0; fi
done
[ "$ok" -eq 1 ] || fail=1

if [ $fail -eq 0 ]; then
  echo "==> 自动验证通过；请继续 runbook §5 人工冒烟链（首次登录/跨域链/acceptance 门禁）"
else
  echo "==> 自动验证失败，中止"
  exit 1
fi
