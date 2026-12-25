#!/usr/bin/env bash
# DEV-TASK-140 cutover 步骤 3：fresh bootstrap——DROP + CREATE（破坏性，二次确认）。
# 前提：backup-db.sh 已完成且 sha256 已记录（runbook §3）。
# 环境：PG_CONTAINER、DATABASE_URL、CONFIRM="I-UNDERSTAND-DATA-LOSS"。
set -euo pipefail

: "${PG_CONTAINER:?PG_CONTAINER 未定义}"
: "${DATABASE_URL:?DATABASE_URL 未定义}"
if [ "${CONFIRM:-}" != "I-UNDERSTAND-DATA-LOSS" ]; then
  echo "拒绝执行：必须显式 CONFIRM=\"I-UNDERSTAND-DATA-LOSS\"（runbook §3）" >&2
  exit 2
fi
DB_NAME="$(sed -E 's|.*/([^/?]+)(\?.*)?$|\1|' <<< "$DATABASE_URL")"
[ -n "$DB_NAME" ] || { echo "无法从 DATABASE_URL 解析库名" >&2; exit 1; }

echo "==> 即将 DROP DATABASE ${DB_NAME} 并从 TEMPLATE template0 重建（全部业务数据丢弃）"
echo "==> 容器：${PG_CONTAINER}；5 秒内 Ctrl-C 取消"
sleep 5

docker exec "$PG_CONTAINER" psql -U postgres -d postgres -v ON_ERROR_STOP=1 -q <<SQL
DROP DATABASE IF EXISTS "${DB_NAME}";
CREATE DATABASE "${DB_NAME}" TEMPLATE template0;
SQL

echo "==> 重建完成：${DB_NAME}（空库；迁移随 pm-api 新镜像启动自动执行）"
echo "==> 下一步：部署新镜像 → verify.sh"
