#!/usr/bin/env bash
# DEV-TASK-140 cutover 失败恢复：从 backup-db.sh 产物恢复（runbook §6）。
# 用法：PG_CONTAINER=... DATABASE_URL=... RESTORE_FROM=<dir> bash restore-db.sh
set -euo pipefail

: "${PG_CONTAINER:?PG_CONTAINER 未定义}"
: "${DATABASE_URL:?DATABASE_URL 未定义}"
: "${RESTORE_FROM:?RESTORE_FROM 未定义（backup-db.sh 输出目录）}"
DB_NAME="$(sed -E 's|.*/([^/?]+)(\?.*)?$|\1|' <<< "$DATABASE_URL")"

echo "==> 校验备份 sha256"
EXPECTED="$(cat "$RESTORE_FROM/sha256.txt")"
ACTUAL="$(sha256sum "$RESTORE_FROM/db.dump" | awk '{print $1}')"
[ "$EXPECTED" = "$ACTUAL" ] || { echo "sha256 不匹配，拒绝恢复" >&2; exit 1; }

echo "==> 重建空库并恢复（DROP → CREATE template0 → pg_restore）"
docker exec "$PG_CONTAINER" psql -U postgres -d postgres -v ON_ERROR_STOP=1 -q <<SQL
DROP DATABASE IF EXISTS "${DB_NAME}";
CREATE DATABASE "${DB_NAME}" TEMPLATE template0;
SQL
docker exec -i "$PG_CONTAINER" pg_restore -U postgres -d "$DB_NAME" --no-owner < "$RESTORE_FROM/db.dump"
echo "==> 恢复完成：${DB_NAME}；请回滚镜像 tag 并启动验证。"
