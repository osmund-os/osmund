#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
PORTAL_VERSION="${PORTAL_VERSION:-0.1.0}"
OUT_DIR="${1:-${ROOT_DIR}/build/debs}"
mkdir -p "${OUT_DIR}"
OUT_DIR="$(cd "${OUT_DIR}" && pwd)"

ENGINE="${CONTAINER_ENGINE:-$(command -v docker || command -v podman)}"
echo "[osmund] Building xdg-desktop-portal-osmund ${PORTAL_VERSION} .deb on official ubuntu:26.04..."
BASE_IMAGE="$(CONTAINER_ENGINE="${ENGINE}" "${ROOT_DIR}/scripts/base-image.sh")"
"${ENGINE}" build \
  --build-arg "BASE_IMAGE=${BASE_IMAGE}" \
  --build-arg "PORTAL_VERSION=${PORTAL_VERSION}" \
  -f "${ROOT_DIR}/docker/Dockerfile.portal" \
  -t "osmund-portal-builder:${PORTAL_VERSION}" \
  "${ROOT_DIR}/rust/xdg-desktop-portal-osmund"

"${ENGINE}" run --rm \
  -v "${OUT_DIR}:/export" \
  "osmund-portal-builder:${PORTAL_VERSION}"

ls -lh "${OUT_DIR}"/xdg-desktop-portal-osmund_*.deb
