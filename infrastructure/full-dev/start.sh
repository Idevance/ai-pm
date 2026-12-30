#!/usr/bin/env bash
# start.sh —— 全栈部署单元启动（infra + observability + lmms services + ai-pm）
# ─────────────────────────────────────────────────────────────────────────────
# 用法：
#   ./start.sh               # 有仓源码时构建前端 dist + ai-pm 四服务镜像后 up（默认 prod 片）；
#                            # 无源码部署机（如目标服务器仅含 full-dev）自动切换为 --no-build
#   ./start.sh --no-build    # 跳过全部构建，直接 up（沿用现有镜像与 dist）
#   ./start.sh --build       # 强制构建（无源码时报错）
#   ./start.sh --no-fe-build # 跳过 pnpm dist 构建（dist 已是最新时用），仍构建 ai-pm 镜像
#   ./start.sh --remote      # 跨主机分置片（保留业务端口供 consul 回拨）
#   ./start.sh --logs        # 叠加日志栈（loki + promtail）
#   ./start.sh --check       # 仅执行预检 + docker compose config 校验，不构建不启动
#   ./start.sh --force-recreate  # 其余参数透传 docker compose up
#
# 构建口径（与 start.ps1 对齐）：
#   - 仅 ai-pm 四服务本地构建：pm-api / pm-worker / ai-pm-worker / ai-frontend-web，
#     共用仓库根 Dockerfile 按 target 出镜像（见 docker-compose.ai-pm.yml）。
#   - ai-frontend-web 前置：ai-frontend/dist 须先在宿主产出（pnpm build），
#     根 Dockerfile 只装 nginx。默认自动执行；--no-fe-build 或 --no-build 跳过。
#   - 其余 lmms / cognivance 服务一律用 .image.env 的 ${IMAGE_*} 镜像，不构建。
#
# env 加载（后者覆盖前者）：
#   1. .env         —— 环境配置（IP / 口令 / 拓扑）
#                      向上回退：$DIR/../../.env → $DIR/../.env → $DIR/.env
#   2. .env.prod    —— 运维覆盖层（可选；缺失不阻塞）
#   3. .env.preview —— cognivance 内测片密钥/口令（scripts/init-preview-keys.sh 生成）
#   4. .image.env   —— **镜像钉版**，最后加载 → 权威
#
# compose 的 image: 只引用 ${IMAGE_*}，值来自 .image.env；缺变量直接报错。
# ─────────────────────────────────────────────────────────────────────────────
set -uo pipefail

DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "$DIR/../.." && pwd)"
PROJECT="superpowers-full"
OVERLAY="prod"
NO_BUILD=0
FORCE_BUILD=0
NO_FE_BUILD=0
WITH_LOGS=0
CHECK_ONLY=0
UP_ARGS=()
# 仅 ai-pm 自有服务需要本地构建（docker-compose.ai-pm.yml 定义）
AIPM_SERVICES=(pm-api pm-worker ai-pm-worker ai-frontend-web)

# ── 双横线参数归一（与 start.ps1 同款）─────────────────────────────────────
for arg in "$@"; do
  case "$arg" in
    --remote)       OVERLAY="remote" ;;
    --prod)         OVERLAY="prod" ;;
    --logs)         WITH_LOGS=1 ;;
    --no-build)     NO_BUILD=1 ;;
    --build)        FORCE_BUILD=1 ;;
    --no-fe-build)  NO_FE_BUILD=1 ;;
    --check)        CHECK_ONLY=1 ;;
    --help|-h)      grep '^#' "$0" | sed '1d;$d' | sed 's/^# \{0,1\}//'; exit 0 ;;
    *)              UP_ARGS+=("$arg") ;;
  esac
done

log() { echo "[start:$PROJECT] $*"; }
die() { echo "[start:$PROJECT] FATAL: $*" >&2; exit "${2:-10}"; }

# ── 基础文件与 compose 版本校验 ──────────────────────────────────────────────
[[ -f "$DIR/docker-compose.yml" ]]                        || die 'docker-compose.yml not found next to start.sh'
[[ -f "$DIR/docker-compose-services.$OVERLAY.yml" ]]      || die "overlay docker-compose-services.$OVERLAY.yml not found"
[[ -f "$DIR/.image.env" ]]                                || die ".image.env not found in $DIR"

command -v docker >/dev/null 2>&1                         || die 'docker CLI not found in PATH'
docker compose version >/dev/null 2>&1                    || die 'docker compose v2 plugin not available (need v2.20+ for include/!override)'

# 纯部署机无仓源码（缺 Cargo.toml 或 Dockerfile）：未显式 --build 时自动切 --no-build
if [[ "$NO_BUILD" != "1" ]]; then
  if [[ ! -f "$REPO_ROOT/Dockerfile" || ! -f "$REPO_ROOT/Cargo.toml" ]]; then
    if [[ "$FORCE_BUILD" == "1" ]]; then
      die "repo source / Dockerfile not found under $REPO_ROOT (required by --build)"
    fi
    NO_BUILD=1
    log "no repo source detected under $REPO_ROOT — auto-enabling --no-build (image-only mode)"
  fi
fi

# ── env 分层加载（安全 dotenv 解析：支持含空格/反斜杠的值，展开 ${VAR}）────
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

# ── REQUIRED 校验 ────────────────────────────────────────────────────────────
for v in DATABASE_URL RABBITMQ_DEFAULT_PASS POSTGRES_PASSWORD \
         RUSTFS_PUBLIC_ENDPOINT RUSTFS_ACCESS_KEY RUSTFS_SECRET_KEY \
         IAM_DEV_BT TOKEN_DEV_BT NOTIFICATION_DEV_BT AUDIT_DEV_BT \
         GATEWAY_DEV_BT FILE_DEV_BT; do
  [[ -z "${!v:-}" ]] && die "env var $v empty (set in .env)"
  [[ "${!v}" == "__SET_BY_OPS__" ]] && die "env var $v still __SET_BY_OPS__ placeholder"
done
if [[ "${AI_PM_SECRET_KEY:-}" == "__SET_BY_OPS__" ]]; then
  die "env var AI_PM_SECRET_KEY still __SET_BY_OPS__ placeholder (set strong random secret in .env)"
fi
# congition 认知读取服务：三把 HS256 共享密钥（pm-api 出站签发 + 各服务入站验签）
for v in AI_PC_JWT_SECRET AI_PROJC_JWT_SECRET AI_KB_JWT_SECRET; do
  val="${!v:-}"
  [[ -z "$val" ]] && die "env var $v empty (run 'bash scripts/init-preview-keys.sh' to generate .env.preview, or set in .env)"
  [[ "$val" == "__SET_BY_OPS__" ]] && die "env var $v still __SET_BY_OPS__ placeholder (set strong random secret)"
  [[ ${#val} -ge 32 ]] || die "env var $v shorter than 32 bytes (pm-api read client requires >= 32)"
done

# ── 服务身份 seed 预检（WP-LMMS-CONSUMER-BOOTSTRAP-FIX1/2，fail-closed）──────
# token-service / pm-api 以 :ro 挂载 seed 文件（SERVICE_BOOTSTRAP_FILE），
# 缺失即拒绝启动；这里提前拦截并给出明确的首次部署指引。
SEED_FILE="$DIR/config/token-service/service-bootstrap.json"
if [[ ! -f "$SEED_FILE" ]]; then
  die "service bootstrap seed file missing: $SEED_FILE
  -> cp config/token-service/service-bootstrap.json.example config/token-service/service-bootstrap.json
     then replace each token with a strong random value (iam/notification values
     must equal IAM_DEV_BT / NOTIFICATION_DEV_BT in .env)"
fi
[[ -r "$SEED_FILE" ]] || die "service bootstrap seed file not readable: $SEED_FILE (check permissions or run as root)"
if grep -qiE '"token"[[:space:]]*:[[:space:]]*"[^"]*change_me' "$SEED_FILE"; then
  die "service bootstrap seed file still contains a CHANGE_ME placeholder token
  -> replace every token with an independently generated strong random value"
fi
if grep -qi '"token"[[:space:]]*:[[:space:]]*"__SET_BY_OPS__"' "$SEED_FILE"; then
  die "service bootstrap seed file still contains a __SET_BY_OPS__ placeholder token
  -> replace every token with an independently generated strong random value"
fi
DUP_TOKENS="$(grep -oE '"token"[[:space:]]*:[[:space:]]*"[^"]*"' "$SEED_FILE"   | sed -E 's/^.*"([^"]*)"$/\1/' | sort | uniq -d)"
if [[ -n "$DUP_TOKENS" ]]; then
  die "service bootstrap seed file has multiple owners sharing one token
  -> every owner must use its own independently generated secret"
fi

for v in SERVICE_BOOTSTRAP_TOKENS SERVICE_BOOTSTRAP_OWNERS; do
  # 旧 CSV env 已下线：未设置/空串放行；非空拒绝（与 token-service 语义一致）。
  if [[ -n "${!v:-}" ]]; then
    die "legacy env $v is set but no longer read (superseded by SERVICE_BOOTSTRAP_FILE)
  -> migrate the CSV pairs 1:1 into $SEED_FILE and remove both CSV envs from .env"
  fi
done

# ── cognivance 内测片（.env.preview）预检 ────────────────────────────────────
COGNIVANCE_ENABLED=0
if grep -Eq '^[[:space:]]*-[[:space:]]*docker-compose\.cognivance\.yml([[:space:]]|$)' "$DIR/docker-compose.yml"; then
  COGNIVANCE_ENABLED=1
  for v in SEM_PG_PASSWORD SEM_PLATFORM_PEER_KEY_B64 SEM_SIGNING_KEY_B64 \
           ARTIFACT_MIGRATOR_PG_PASSWORD ARTIFACT_APP_PG_PASSWORD \
           ARTIFACT_WORKER_PG_PASSWORD ARTIFACT_FILE_BT; do
    [[ -z "${!v:-}" ]] && die "env var $v empty (run 'bash scripts/init-preview-keys.sh' to generate $DIR/.env.preview, or comment out docker-compose.cognivance.yml in docker-compose.yml)"
  done
fi

for v in IMAGE_API_GATEWAY IMAGE_TOKEN_SERVICE IMAGE_IAM_SERVICE \
         IMAGE_NOTIFICATION_SERVICE IMAGE_FILE_SERVICE IMAGE_AUDIT_SERVICE \
         IMAGE_RUSTFS IMAGE_CONSUL IMAGE_REDIS IMAGE_RABBITMQ IMAGE_POSTGRES \
         IMAGE_PROMETHEUS IMAGE_ALERTMANAGER IMAGE_GRAFANA IMAGE_CONSUL_TEMPLATE \
         IMAGE_OTEL_COLLECTOR IMAGE_JAEGER \
         IMAGE_PM_API IMAGE_PM_WORKER IMAGE_AI_PM_WORKER IMAGE_AI_FRONTEND_WEB \
         IMAGE_PC_SERVICE IMAGE_PROJC_SERVICE IMAGE_KB_SERVICE; do
  [[ -z "${!v:-}" ]] && die "env var $v empty (set in .image.env)"
done
if [[ "$COGNIVANCE_ENABLED" == "1" ]]; then
  for v in IMAGE_SEM_SERVER IMAGE_ARTIFACT_API IMAGE_ARTIFACT_WORKER; do
    [[ -z "${!v:-}" ]] && die "env var $v empty (set in .image.env; needed by docker-compose.cognivance.yml)"
  done
fi
if [[ "$WITH_LOGS" == "1" ]]; then
  for v in IMAGE_LOKI IMAGE_PROMTAIL; do
    [[ -z "${!v:-}" ]] && die "env var $v empty (set in .image.env; needed by --logs)"
  done
fi

# ── compose env 文件（手工执行 compose 时也能复现同一份展开） ────────────────
COMPOSE_ENV_ARGS=()
for f in "$DIR/.env" "$DIR/.env.prod" "$DIR/.env.preview" "$DIR/.image.env"; do
  [[ -f "$f" ]] && COMPOSE_ENV_ARGS+=(--env-file "$f")
done

# ── compose 文件链（与 start.ps1 同款）──────────────────────────────────────
# docker-compose.yml 已 include infra / observability / services / ai-pm（+ cognivance）；
# overlay 叠加在顶层覆盖业务服务端口与拓扑。
COMPOSE_FILES=(-f docker-compose.yml -f "docker-compose-services.$OVERLAY.yml")
[[ "$WITH_LOGS" == "1" ]] && COMPOSE_FILES+=(-f docker-compose-observability.logs.yml)

cd "$DIR"

if [[ "$CHECK_ONLY" == "1" ]]; then
  log "check: validating rendered compose config (overlay: $OVERLAY)..."
  docker compose -p "$PROJECT" "${COMPOSE_ENV_ARGS[@]+"${COMPOSE_ENV_ARGS[@]}"}" \
    "${COMPOSE_FILES[@]}" config --quiet || die 'docker compose config validation failed' 12
  log "check: OK"
  exit 0
fi

# ── 前端 dist 构建（ai-frontend-web 的前置产物） ─────────────────────────────
if [[ "$NO_BUILD" != "1" && "$NO_FE_BUILD" != "1" ]]; then
  FE_DIR="$REPO_ROOT/ai-frontend"
  [[ -f "$FE_DIR/package.json" ]] || die "ai-frontend not found: $FE_DIR"
  command -v pnpm >/dev/null 2>&1 \
    || die 'pnpm not found in PATH（前端构建需要 node>=22 / pnpm>=11；或用 --no-fe-build 跳过）'
  log "frontend dist build (pnpm build)..."
  (cd "$FE_DIR" && pnpm build) || die 'pnpm build failed' 15
fi

# ── ai-pm 镜像构建（仅四服务；其余服务全走 .image.env 镜像） ─────────────────
if [[ "$NO_BUILD" != "1" ]]; then
  log "build ai-pm images: ${AIPM_SERVICES[*]}"
  docker compose -p "$PROJECT" "${COMPOSE_ENV_ARGS[@]+"${COMPOSE_ENV_ARGS[@]}"}" \
    "${COMPOSE_FILES[@]}" build "${AIPM_SERVICES[@]}" || die 'docker compose build failed' 15
else
  log 'build skipped (--no-build)'
fi

# ── 启动 ─────────────────────────────────────────────────────────────────────
docker network create superpowers >/dev/null 2>&1 || true

log "up (overlay: $OVERLAY)..."
docker compose -p "$PROJECT" "${COMPOSE_ENV_ARGS[@]+"${COMPOSE_ENV_ARGS[@]}"}" \
  "${COMPOSE_FILES[@]}" \
  up -d ${UP_ARGS[@]+"${UP_ARGS[@]}"} \
  || { echo "[start:$PROJECT] FATAL: up failed" >&2; exit 20; }

n=$(docker compose -p "$PROJECT" ps --services 2>/dev/null | wc -l)
log "running: $n services — frontend :8092 | gateway :3000 | grafana :3001 | prometheus :9090 | jaeger :16686 | consul :8500"
