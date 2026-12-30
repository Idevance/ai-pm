#!/usr/bin/env bash
# 四仓内网内测一次性密钥初始化：生成 infrastructure/full-dev/.env.preview。
#
# 产物（不入库；.gitignore 已排除 .env.preview）：
#   - SEM Ed25519 双向签名对（32 字节裸 seed 与 32 字节裸公钥 Base64，
#     精确匹配 idevance-sem-sdk 与 smark-sem SemState::with_keys）
#   - AI-PM RS256 委托签发私钥（单行 \n 转义 PKCS#8 PEM + kid，
#     artifact_publisher::from_env 自动还原换行；docker compose & bash source 通用）
#   - artifact-service 访问 LMMS file-service 的 bootstrap 凭据
#   - sem / artifact 两个独立 PG 的口令
#   - pc/projc/kb 认知读取服务的 HS256 JWT 共享密钥（各 >= 32 字节）
#
# 用法：
#   bash scripts/init-preview-keys.sh            # 生成 infrastructure/full-dev/.env.preview
#   bash scripts/init-preview-keys.sh --stdout   # 不落盘，仅打印
set -euo pipefail

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
OUT="${REPO_ROOT}/infrastructure/full-dev/.env.preview"
MODE="${1:-}"

hex_random() { openssl rand -hex "$1"; }

# 从 openssl 生成的 Ed25519 PKCS#8 / SubjectPublicKeyInfo DER 末尾精确提取 32 字节裸密钥
# （RFC 8410：PKCS#8 Ed25519 DER 恒为 48 字节、末 32 字节为 seed；SPKI DER 恒为 44 字节、末 32 字节为公钥）。
gen_ed25519_pair() {
  local prefix="$1"
  openssl genpkey -algorithm Ed25519 -out "${prefix}.pem" 2>/dev/null
  openssl pkey -in "${prefix}.pem" -outform DER 2>/dev/null | tail -c 32 | base64 | tr -d '\r\n' > "${prefix}.seed.b64"
  openssl pkey -in "${prefix}.pem" -pubout -outform DER 2>/dev/null | tail -c 32 | base64 | tr -d '\r\n' > "${prefix}.pub.b64"
}

TMPDIR_KEYS="$(mktemp -d)"
trap 'rm -rf "${TMPDIR_KEYS}"' EXIT

# ── 1. SEM Ed25519 双向签名对（32 字节裸密钥 Base64） ────────────────────────
gen_ed25519_pair "${TMPDIR_KEYS}/ai_pm"
gen_ed25519_pair "${TMPDIR_KEYS}/sem"
AI_PM_SIGNING_KEY_B64="$(cat "${TMPDIR_KEYS}/ai_pm.seed.b64")"
AI_PM_PUB_KEY_B64="$(cat "${TMPDIR_KEYS}/ai_pm.pub.b64")"
SEM_SIGNING_KEY_B64="$(cat "${TMPDIR_KEYS}/sem.seed.b64")"
SEM_PUB_KEY_B64="$(cat "${TMPDIR_KEYS}/sem.pub.b64")"

# ── 2. AI-PM RS256 委托签发私钥（PKCS#8，单行 \n 转义，兼容 compose & bash） ─
openssl genpkey -algorithm RSA -pkeyopt rsa_keygen_bits:2048 -out "${TMPDIR_KEYS}/ai_pm_delegation.pem" 2>/dev/null
RS256_PEM_ESCAPED="$(awk 'NF {sub(/\r$/, ""); printf "%s\\n", $0}' "${TMPDIR_KEYS}/ai_pm_delegation.pem" | sed 's/\\n$//')"
RS256_KID="preview-$(hex_random 4)"

# ── 3. 独立 PG 口令与对象面凭据 ───────────────────────────────────────────────
SEM_PG_PASSWORD="$(hex_random 16)"
ARTIFACT_MIGRATOR_PG_PASSWORD="$(hex_random 16)"
ARTIFACT_APP_PG_PASSWORD="$(hex_random 16)"
ARTIFACT_WORKER_PG_PASSWORD="$(hex_random 16)"
ARTIFACT_FILE_BT="abt_$(hex_random 24)"
AI_PC_JWT_SECRET="$(hex_random 32)"
AI_PROJC_JWT_SECRET="$(hex_random 32)"
AI_KB_JWT_SECRET="$(hex_random 32)"

ENV_BODY="# 由 scripts/init-preview-keys.sh 于 $(date '+%Y-%m-%d %H:%M:%S') 生成（机密，勿入库勿外发）
SEM_PG_PASSWORD=${SEM_PG_PASSWORD}
SEM_PLATFORM_KEY_ID=ai-pm-key-v1
SEM_PLATFORM_SIGNING_KEY_B64=${AI_PM_SIGNING_KEY_B64}
SEM_PEER_KEY_B64=${SEM_PUB_KEY_B64}
SEM_PEER_KEY_ID=sem-key-v1
SEM_PLATFORM_PEER_KEY_B64=${AI_PM_PUB_KEY_B64}
SEM_SIGNING_KEY_B64=${SEM_SIGNING_KEY_B64}
SEM_SIGNING_KEY_ID=sem-key-v1
ARTIFACT_MIGRATOR_PG_PASSWORD=${ARTIFACT_MIGRATOR_PG_PASSWORD}
ARTIFACT_APP_PG_PASSWORD=${ARTIFACT_APP_PG_PASSWORD}
ARTIFACT_WORKER_PG_PASSWORD=${ARTIFACT_WORKER_PG_PASSWORD}
ARTIFACT_SERVICE_SIGNING_KID=${RS256_KID}
ARTIFACT_SERVICE_PRIVATE_KEY_PEM='${RS256_PEM_ESCAPED}'
ARTIFACT_FILE_BT=${ARTIFACT_FILE_BT}
AI_PC_JWT_SECRET=${AI_PC_JWT_SECRET}
AI_PROJC_JWT_SECRET=${AI_PROJC_JWT_SECRET}
AI_KB_JWT_SECRET=${AI_KB_JWT_SECRET}"

if [ "${MODE}" = "--stdout" ]; then
  printf '%s\n' "${ENV_BODY}"
else
  umask 177
  printf '%s\n' "${ENV_BODY}" > "${OUT}"
  echo "[init-preview-keys] written ${OUT}"
  echo "[init-preview-keys] 后续步骤："
  echo "  1) 把 ARTIFACT_FILE_BT 登记进 lmms token-service 的 SERVICE_BOOTSTRAP_FILE（owner=artifact-service）"
  echo "  2) 由管理员为 artifact-service 配置 → file-service audience grant"
  echo "  3) 运行 infrastructure/full-dev/start.sh（自动加载 .env 与 .env.preview）"
fi
