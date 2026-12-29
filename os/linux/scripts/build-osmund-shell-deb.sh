#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
OSMUND_SHELL_REF="${OSMUND_SHELL_REF:-main}"
OSMUND_SHELL_VERSION="${OSMUND_SHELL_VERSION:-0.1.0}"
OUT_DIR="${ROOT_DIR}/build/debs"
mkdir -p "${OUT_DIR}"

echo "[osmund] Building osmund-shell ${OSMUND_SHELL_VERSION} (${OSMUND_SHELL_REF}) .deb on official ubuntu:26.04..."
BASE_IMAGE="$("${ROOT_DIR}/scripts/base-image.sh")"
docker build \
  --load \
  --build-arg "BASE_IMAGE=${BASE_IMAGE}" \
  --build-arg "OSMUND_SHELL_REF=${OSMUND_SHELL_REF}" \
  --build-arg "OSMUND_SHELL_VERSION=${OSMUND_SHELL_VERSION}" \
  -f "${ROOT_DIR}/docker/Dockerfile.osmund-shell" \
  -t "osmund-shell-builder:${OSMUND_SHELL_VERSION}" \
  "${ROOT_DIR}/docker"

docker run --rm \
  -v "${OUT_DIR}:/export" \
  "osmund-shell-builder:${OSMUND_SHELL_VERSION}"

ls -lh "${OUT_DIR}"/osmund-shell_*.deb
