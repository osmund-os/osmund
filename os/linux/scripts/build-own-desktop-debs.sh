#!/usr/bin/env bash
# Builds osmund-wm_*.deb and osmund-shell_*.deb from the commits in own-desktop.env, in an Ubuntu 26.04 container.
#   build-own-desktop-debs.sh [output folder]
set -euo pipefail
ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
OUT_DIR="${1:-${ROOT_DIR}/build/debs}"
# shellcheck source=/dev/null
source "${ROOT_DIR}/own-desktop.env"
ENGINE="${CONTAINER_ENGINE:-$(command -v docker || command -v podman)}"
mkdir -p "${OUT_DIR}"
OUT_DIR="$(cd "${OUT_DIR}" && pwd)"
BASE_IMAGE="$(CONTAINER_ENGINE="${ENGINE}" "${ROOT_DIR}/scripts/base-image.sh")"
"${ENGINE}" build -t osmund-own-desktop \
  --build-arg "BASE_IMAGE=${BASE_IMAGE}" --build-arg "BLOOD_VERSION=${BLOOD_VERSION}" \
  --build-arg "OSMUND_WM_REF=${OSMUND_WM_REF}" --build-arg "OSMUND_SHELL_REF=${OSMUND_SHELL_REF}" \
  -f "${ROOT_DIR}/docker/Dockerfile.own-desktop" "${ROOT_DIR}/docker"
"${ENGINE}" run --rm -v "${OUT_DIR}:/export" osmund-own-desktop
ls -lh "${OUT_DIR}"/osmund-wm_*.deb "${OUT_DIR}"/osmund-shell_*.deb
