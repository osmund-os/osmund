#!/bin/bash
# Checks app-env: most apps draw on the processor; Firefox and phone-webapp use with-gpu when enabled.
# SPDX-License-Identifier: MIT
set -euo pipefail
mobile="$(cd "$(dirname "$0")/.." && pwd)"
app_env="$mobile/rootfs-overlay/usr/lib/osmund/app-env"
work="$(mktemp -d)"
trap 'rm -rf "${work:?}"' EXIT
fail() { echo "FAILED: $*" >&2; exit 1; }

mkdir -p "$work/bin"
cat > "$work/with-gpu" <<'S'
#!/bin/sh
echo "WITH_GPU=1 MOZ_ENABLE_WAYLAND=${MOZ_ENABLE_WAYLAND:-} LIBGL_ALWAYS_SOFTWARE=${LIBGL_ALWAYS_SOFTWARE:-} GSK_RENDERER=${GSK_RENDERER:-} VK_DRIVER_FILES=${VK_DRIVER_FILES:-} ARGS=$*"
S
cat > "$work/bin/firefox" <<'S'
#!/bin/sh
echo "WITH_GPU=0 LIBGL_ALWAYS_SOFTWARE=${LIBGL_ALWAYS_SOFTWARE:-} GSK_RENDERER=${GSK_RENDERER:-} VK_DRIVER_FILES=${VK_DRIVER_FILES:-} ARGS=$*"
S
cp "$work/bin/firefox" "$work/bin/phone-webapp"
cp "$work/bin/firefox" "$work/bin/foot"
chmod +x "$work/with-gpu" "$work/bin/"*
export PATH="$work/bin:$PATH"

# 1. Without use-gpu flag: Firefox stays on software
out="$(OSMUND_GPU_FLAG="$work/no-flag" OSMUND_WITH_GPU="$work/with-gpu" "$app_env" firefox --version)"
case "$out" in
  "WITH_GPU=0 LIBGL_ALWAYS_SOFTWARE=1 GSK_RENDERER=cairo VK_DRIVER_FILES=/usr/share/vulkan/icd.d/lvp_icd.json ARGS=--version") ;;
  *) fail "firefox without flag: $out" ;;
esac

# 2. With use-gpu flag: Firefox and phone-webapp use with-gpu over Wayland
touch "$work/use-gpu"
out="$(OSMUND_GPU_FLAG="$work/use-gpu" OSMUND_WITH_GPU="$work/with-gpu" "$app_env" firefox https://example.test)"
case "$out" in
  "WITH_GPU=1 MOZ_ENABLE_WAYLAND=1 LIBGL_ALWAYS_SOFTWARE= GSK_RENDERER= VK_DRIVER_FILES=/usr/share/vulkan/icd.d/lvp_icd.json ARGS=firefox https://example.test") ;;
  *) fail "firefox with flag: $out" ;;
esac

out="$(OSMUND_GPU_FLAG="$work/use-gpu" OSMUND_WITH_GPU="$work/with-gpu" "$app_env" "$work/bin/phone-webapp" x)"
case "$out" in
  "WITH_GPU=1 MOZ_ENABLE_WAYLAND=1 LIBGL_ALWAYS_SOFTWARE= GSK_RENDERER= VK_DRIVER_FILES=/usr/share/vulkan/icd.d/lvp_icd.json ARGS=$work/bin/phone-webapp x") ;;
  *) fail "phone-webapp with flag: $out" ;;
esac

# 3. Other apps stay on software even when use-gpu is set
out="$(OSMUND_GPU_FLAG="$work/use-gpu" OSMUND_WITH_GPU="$work/with-gpu" "$app_env" foot)"
case "$out" in
  "WITH_GPU=0 LIBGL_ALWAYS_SOFTWARE=1 GSK_RENDERER=cairo VK_DRIVER_FILES=/usr/share/vulkan/icd.d/lvp_icd.json ARGS=") ;;
  *) fail "foot with flag: $out" ;;
esac

echo "app-env: good"
