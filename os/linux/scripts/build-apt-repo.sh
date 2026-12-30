#!/usr/bin/env bash
# Generate a multi-arch (amd64 + arm64) GPG-signed APT repository (Ubuntu 26.04 resolute)
# shipping OSmund's APT packages (osmund-core, osmund-desktop, osmund-security, osmund-ai,
# osmund-phone [optional], osmund-workstation), transitional obuntu-* packages (for zero-breakage
# auto-upgrades from https://obuntu.dev -> https://osmund.uk), plus compiled quickshell & waypilot-core.
# All base OS & security packages stay 100% genuine official Ubuntu 26.04 LTS.
set -euo pipefail

LINUX_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
REPO_ROOT="$(cd "${LINUX_DIR}/../.." && pwd)"
DEBS_DIR="${LINUX_DIR}/build/debs"
REPO_DIR="${LINUX_DIR}/build/apt-repo"
KEY_DIR="${LINUX_DIR}/build/gpg"

mkdir -p "${REPO_DIR}" "${KEY_DIR}" "${DEBS_DIR}" "${LINUX_DIR}/build/security-backports/published"

# Build the 6 signed-ready osmund-* + 6 transitional obuntu-* Debian packages directly from overlay/ + core/
"${LINUX_DIR}/scripts/build-osmund-debs.sh" "${DEBS_DIR}"

OVERLAY_STAGE="${LINUX_DIR}/build/stage/osmund-overlay-tarball"
"${LINUX_DIR}/scripts/stage-overlay.sh" "${OVERLAY_STAGE}"
tar -czf "${REPO_DIR}/osmund-overlay.tar.gz" -C "${OVERLAY_STAGE}" .
cp -f "${REPO_DIR}/osmund-overlay.tar.gz" "${REPO_DIR}/obuntu-overlay.tar.gz"

if [[ -z "${OBUNTU_GPG_PRIVATE_KEY:-}" && "${GITHUB_ACTIONS:-}" == "true" && "${GITHUB_EVENT_NAME:-}" != "pull_request" ]]; then
  echo "ERROR: OBUNTU_GPG_PRIVATE_KEY is not set; refusing to sign the published repo with a throwaway key." >&2
  exit 1
fi
if [[ -n "${OBUNTU_GPG_PRIVATE_KEY:-}" ]]; then
  printf '%s\n' "${OBUNTU_GPG_PRIVATE_KEY}" > "${KEY_DIR}/ci-signing.key"
  chmod 0600 "${KEY_DIR}/ci-signing.key"
fi

BASE_IMAGE="$("${LINUX_DIR}/scripts/base-image.sh")"
docker run --rm \
  -v "${DEBS_DIR}:/debs:ro" \
  -v "${REPO_DIR}:/repo" \
  -v "${REPO_ROOT}/site:/site:ro" \
  -v "${KEY_DIR}:/gpg" \
  -v "${LINUX_DIR}/build/security-backports/published:/secbp:ro" \
  -v "${LINUX_DIR}/scripts/security-backports:/sb:ro" \
  "${BASE_IMAGE}" bash -lc '
    set -euo pipefail
    export DEBIAN_FRONTEND=noninteractive
    for i in 1 2 3 4 5; do apt-get -o Acquire::Retries=3 update -qq && break; echo "apt index retry $i" >&2; sleep 30; done
    apt-get install -y -qq --no-install-recommends apt-utils gnupg >/dev/null

    export GNUPGHOME=/gpg/gnupg
    mkdir -p "$GNUPGHOME"
    chmod 700 "$GNUPGHOME"

    if [[ -s /gpg/ci-signing.key ]]; then
      gpg --batch --import /gpg/ci-signing.key || base64 -d /gpg/ci-signing.key | gpg --batch --import
      rm -f /gpg/ci-signing.key
    fi

    if ! gpg --list-secret-keys "security@obuntu.local" >/dev/null 2>&1; then
      cat > /tmp/gpg-batch <<EOF
%no-protection
Key-Type: RSA
Key-Length: 4096
Name-Real: OSmund APT Release Signing Key
Name-Email: security@obuntu.local
Expire-Date: 2y
%commit
EOF
      gpg --batch --gen-key /tmp/gpg-batch
    fi

    gpg --armor --export "security@obuntu.local" > /repo/obuntu-archive-keyring.asc
    gpg --export "security@obuntu.local" > /repo/obuntu-archive-keyring.gpg
    cp -f /repo/obuntu-archive-keyring.asc /repo/osmund-archive-keyring.asc
    cp -f /repo/obuntu-archive-keyring.gpg /repo/osmund-archive-keyring.gpg
    gpg --batch --yes --default-key "security@obuntu.local" --detach-sign --armor -o /repo/osmund-overlay.tar.gz.asc /repo/osmund-overlay.tar.gz
    cp -f /repo/osmund-overlay.tar.gz.asc /repo/obuntu-overlay.tar.gz.asc

    rm -rf /repo/pool /repo/dists
    mkdir -p /repo/pool/main \
      /repo/dists/resolute/main/binary-amd64 \
      /repo/dists/resolute/main/binary-arm64

    shopt -s nullglob
    qs_debs=(/debs/osmund-shell_*.deb /debs/quickshell_*.deb)
    wp_debs=(/debs/waypilot-core_*.deb)
    os_debs=(/debs/osmund-*.deb)
    ob_debs=(/debs/obuntu-*.deb)
    if [[ ${#qs_debs[@]} -eq 0 ]]; then
      echo "ERROR: no osmund-shell_*.deb or quickshell_*.deb packages found in /debs" >&2
      exit 1
    fi
    if [[ ${#wp_debs[@]} -eq 0 ]]; then
      echo "ERROR: no waypilot-core_*.deb packages found in /debs" >&2
      exit 1
    fi
    doc_debs=(/debs/osmund-doctor_*.deb /debs/obuntu-doctor_*.deb)
    if [[ ${#doc_debs[@]} -eq 0 ]]; then
      echo "ERROR: no osmund-doctor_*.deb or obuntu-doctor_*.deb in /debs (osmund-core depends on it)" >&2
      exit 1
    fi
    if [[ ${#os_debs[@]} -lt 6 ]]; then
      echo "ERROR: expected at least 6 osmund-*.deb packages in /debs, found ${#os_debs[@]}" >&2
      exit 1
    fi
    if [[ ${#ob_debs[@]} -lt 6 ]]; then
      echo "ERROR: expected at least 6 transitional obuntu-*.deb packages in /debs, found ${#ob_debs[@]}" >&2
      exit 1
    fi
    cp -a "${qs_debs[@]}" "${wp_debs[@]}" "${os_debs[@]}" "${ob_debs[@]}" /repo/pool/main/

    cd /repo
    apt-ftparchive --arch amd64 packages pool/main > dists/resolute/main/binary-amd64/Packages
    gzip -9kf dists/resolute/main/binary-amd64/Packages
    apt-ftparchive --arch arm64 packages pool/main > dists/resolute/main/binary-arm64/Packages
    gzip -9kf dists/resolute/main/binary-arm64/Packages

    # Keep Origin/Label as "Obuntu" for the resolute suite so existing installed machines
    # never fail `apt-get update` with "changed its 'Origin' value" (exit 100), and so
    # unattended-upgrades ("Obuntu:${distro_codename}") and o=Obuntu backports pins keep working.
    cat > /tmp/aptftp.conf <<EOF
APT::FTPArchive::Release {
  Origin "Obuntu";
  Label "Obuntu";
  Suite "resolute";
  Codename "resolute";
  Architectures "amd64 arm64";
  Components "main";
  Description "OSmund Multi-Arch Signed Upstream APT Repository (osmund-* workstation packages, transitional obuntu-* packages, Quickshell & waypilot-core for Official Ubuntu 26.04 LTS)";
};
EOF

    apt-ftparchive -c /tmp/aptftp.conf release dists/resolute > dists/resolute/Release
    gpg --batch --yes --default-key "security@obuntu.local" -abs -o dists/resolute/Release.gpg dists/resolute/Release
    gpg --batch --yes --default-key "security@obuntu.local" --clearsign -o dists/resolute/InRelease dists/resolute/Release

    # Optional pinned suite with human-approved security backports (none yet = skipped)
    bash /sb/assemble-suite.sh /repo /secbp "security@obuntu.local"

    # Marketing landing page doubles as the APT repo front page when present
    if [[ -f /site/index.html ]]; then
      cp /site/index.html /repo/index.html
    fi

    echo "[apt-repo] Multi-arch (amd64 + arm64) signed OSmund APT repository generated in /repo"
    ls -la /repo/pool/main/ /repo/dists/resolute/
  '
