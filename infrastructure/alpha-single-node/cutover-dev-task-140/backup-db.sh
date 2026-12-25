#!/usr/bin/env bash
# DEV-TASK-140 cutover 步骤 2：全库备份（运维恢复用途，非业务数据保留义务）。
# 产物：./cutover-backups/<ts>/db.dump + sha256.txt
# 环境变量：PG_CONTAINER（必填，LMMS postgres 容器名）；DATABASE_URL（解析库名）。
set -euo pipefail

: "${PG_CONTAINER:?PG_CONTAINER 未定义（LMMS postgres 容器名）}"
: "${DATABASE_URL:?DATABASE_URL 未定义}"
DB_NAME="$(sed -E 's|.*/([^/?]+)(\?.*)?$|\1|' <<< "$DATABASE_URL")"
[ -n "$DB_NAME" ] || { echo "无法从 DATABASE_URL 解析库名" >&2; exit 1; }

TS="$(date -u +%Y%m%dT%H%M%SZ)"
OUT_DIR="$(mktemp -d "./cutover-backups-${TS}-XXXX")"
mkdir -p "$OUT_DIR"

echo "==> 目标库：${DB_NAME}（容器 ${PG_CONTAINER}）——环境身份确认后再继续"
echo "==> pg_dump（custom format）..."
docker exec "$PG_CONTAINER" pg_dump -U postgres -Fc -d "$DB_NAME" > "$OUT_DIR/db.dump"
sha256sum "$OUT_DIR/db.dump" | awk '{print $1}' > "$OUT_DIR/sha256.txt"
echo "==> 备份完成：$OUT_DIR/db.dump"
echo "==> sha256: $(cat "$OUT_DIR/sha256.txt")"
echo "==> 大小: $(du -h "$OUT_DIR/db.dump" | cut -f1)"
echo "请在 runbook §3 勾选备份项并抄录 sha256。"
