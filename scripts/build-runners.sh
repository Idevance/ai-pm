#!/usr/bin/env bash
# scripts/build-runners.sh
# 独立构建预编译 ai-pm-runner 二进制并输出到 dist/runners/（带 SHA256SUMS），
# 可供宿主直接分发或挂载到 pm-api 容器的 AI_PM_RUNNER_DIST_DIR（默认 /app/dist/runners）。
#
# 用法：
#   bash scripts/build-runners.sh                # 仅构建当前宿主平台
#   bash scripts/build-runners.sh --docker       # 从 Dockerfile runtime-pm-api 提取 Linux + Windows x86_64
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
OUT_DIR="${OUT_DIR:-$ROOT_DIR/dist/runners}"
mkdir -p "$OUT_DIR"

if [[ "${1:-}" == "--docker" ]]; then
  IMAGE_TAG="${IMAGE_TAG:-aipm/pm-api-runners-extract:local}"
  echo "[build-runners] building runtime-pm-api ($IMAGE_TAG)..."
  docker build --target runtime-pm-api -t "$IMAGE_TAG" "$ROOT_DIR"
  cid="$(docker create "$IMAGE_TAG")"
  trap 'docker rm -f "$cid" >/dev/null 2>&1 || true' EXIT
  docker cp "$cid:/app/dist/runners/." "$OUT_DIR/"
else
  UNAME_S="$(uname -s)"
  UNAME_M="$(uname -m)"
  case "$UNAME_M" in
    x86_64|amd64|AMD64) ARCH="x86_64" ;;
    arm64|aarch64)      ARCH="aarch64" ;;
    *)                  ARCH="$UNAME_M" ;;
  esac
  case "$UNAME_S" in
    Linux*)                 OS="linux";   EXT="" ;;
    Darwin*)                OS="darwin";  EXT="" ;;
    MINGW*|MSYS*|CYGWIN*)   OS="windows"; EXT=".exe" ;;
    *)                      echo "Unsupported OS: $UNAME_S" >&2; exit 1 ;;
  esac
  OUT_NAME="ai-pm-runner-${OS}-${ARCH}${EXT}"
  echo "[build-runners] building native target -> $OUT_NAME"
  (cd "$ROOT_DIR" && CARGO_BUILD_JOBS="${CARGO_BUILD_JOBS:-4}" CARGO_BUILD_RUSTC_WRAPPER="" cargo build --release -p ai-pm-runner)
  cp "$ROOT_DIR/target/release/ai-pm-runner${EXT}" "$OUT_DIR/$OUT_NAME"
fi

echo "[build-runners] artifacts in $OUT_DIR:"
(cd "$OUT_DIR" && sha256sum ai-pm-runner-* | tee SHA256SUMS)
