#!/usr/bin/env bash
# stop.sh —— 停止全栈部署单元（infra + observability + lmms services + ai-pm）
# ─────────────────────────────────────────────────────────────────────────────
# 用法：
#   ./stop.sh              # down（保留 named volumes）
#   ./stop.sh --volumes    # 连 named volume 一起删（清库/清监控数据）
#   ./stop.sh --check      # 仅校验 env 加载与 compose 配置解析，不停服务
#   ./stop.sh --help
#
# 定位依据是 project 名，与启动时用的 overlay 片 / --logs 无关
# （compose down 按 com.docker.compose.project 标签清理全部容器，含 --logs
# 叠加的 loki/promtail）。compose 文件链只取顶层聚合 docker-compose.yml
# （其 include 已含 infra / observability / services / ai-pm / cognivance），
# 用于解析 networks / volumes 声明。
# 本单元的 project 名是 superpowers-full（与 docker-deploy 的 superpowers-svc 区分）。
#
# env 加载与 start.sh 完全对齐（保证新开窗口直接跑 stop 也能完成插值）：
#   .env（向上回退两级）→ .env.prod → .env.preview → .image.env，后者覆盖前者。
# ─────────────────────────────────────────────────────────────────────────────
set -uo pipefail

DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
PROJECT="superpowers-full"
CHECK_ONLY=0
DOWN_ARGS=()

for arg in "$@"; do
  case "$arg" in
    --check)   CHECK_ONLY=1 ;;
    --help|-h) grep '^#' "$0" | sed '1d;$d' | sed 's/^# \{0,1\}//'; exit 0 ;;
    *)         DOWN_ARGS+=("$arg") ;;
  esac
done

log() { echo "[stop:$PROJECT] $*"; }
die() { echo "[stop:$PROJECT] FATAL: $*" >&2; exit "${2:-10}"; }

[[ -f "$DIR/docker-compose.yml" ]] || die 'docker-compose.yml not found next to stop.sh'
command -v docker >/dev/null 2>&1  || die 'docker CLI not found in PATH'
docker compose version >/dev/null 2>&1 || die 'docker compose v2 plugin not available'

# ── env 分层加载（与 start.sh 同款安全 dotenv 解析）──────────────────────────
_expand_env_refs() {
  local s="$1" out="" rest ref
  while [[ "$s" == *'${'* ]]; do
    out+="${s%%'${'*}"
    rest="${s#*'${'}"
    if [[ "$rest" =~ ^([A-Za-z_][A-Za-z0-9_]*)\}(.*)$ ]]; then
      ref="${BASH_REMATCH[1]}"
      out+="${!ref:-}"
      s="${BASH_REMATCH[2]}"
    else
      out+='${'
      s="$rest"
    fi
  done
  printf '%s%s' "$out" "$s"
}

load_env() {
  local f="$1" line key val
  [[ -f "$f" ]] || return 0
  [[ -r "$f" ]] || die "env file not readable: $f (check permissions or run as root)"
  while IFS= read -r line || [[ -n "$line" ]]; do
    line="${line%$'\r'}"
    [[ -z "$line" || "$line" =~ ^[[:space:]]*# ]] && continue
    [[ "$line" == *=* ]] || continue
    key="${line%%=*}"
    val="${line#*=}"
    key="${key#"${key%%[![:space:]]*}"}"
    key="${key%"${key##*[![:space:]]}"}"
    [[ "$key" =~ ^[A-Za-z_][A-Za-z0-9_]*$ ]] || continue
    val="${val#"${val%%[![:space:]]*}"}"
    if [[ "$val" =~ ^\'(.*)\'[[:space:]]*$ ]]; then
      val="${BASH_REMATCH[1]}"
    elif [[ "$val" =~ ^\"(.*)\"[[:space:]]*$ ]]; then
      val="$(_expand_env_refs "${BASH_REMATCH[1]}")"
    else
      val="${val%%[[:space:]]#*}"
      val="${val%"${val##*[![:space:]]}"}"
      val="$(_expand_env_refs "$val")"
    fi
    export "$key=$val"
  done < "$f"
  log "env: $f"
}
load_env "$DIR/../../.env"
load_env "$DIR/../.env"
load_env "$DIR/.env"
load_env "$DIR/../../.env.prod"
load_env "$DIR/../.env.prod"
load_env "$DIR/.env.prod"
load_env "$DIR/.env.preview"
load_env "$DIR/../../.image.env"
load_env "$DIR/../.image.env"
load_env "$DIR/.image.env"

# ── compose env 文件（手工执行 compose 时也能复现同一份展开） ────────────────
ENV_ARGS=()
for f in "$DIR/.env" "$DIR/.env.prod" "$DIR/.env.preview" "$DIR/.image.env"; do
  [[ -f "$f" ]] && ENV_ARGS+=(--env-file "$f")
done

# ── 停止 ─────────────────────────────────────────────────────────────────────
cd "$DIR"
if [[ "$CHECK_ONLY" == "1" ]]; then
  log "check: validating compose config..."
  docker compose -p "$PROJECT" "${ENV_ARGS[@]+"${ENV_ARGS[@]}"}" \
    -f docker-compose.yml config --quiet || die 'docker compose config validation failed' 12
  log "check: OK"
  exit 0
fi

log "down..."
docker compose -p "$PROJECT" "${ENV_ARGS[@]+"${ENV_ARGS[@]}"}" \
  -f docker-compose.yml down "${DOWN_ARGS[@]+"${DOWN_ARGS[@]}"}"
exit $?
