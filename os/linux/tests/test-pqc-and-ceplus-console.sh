#!/usr/bin/env bash
# Automated verification of OSmund Linux PQC & Cyber Essentials Plus console
# tooling (`obuntu-crypto`, `osmund-linux audit --pqc/--ce-plus`,
# `obuntu-secureboot status --json`) and zero Google Chrome defaults in
# `os/linux/` package and installer lists.
set -euo pipefail

LINUX_DIR="$(cd "$(dirname "$0")/.." && pwd)"
OVERLAY="$LINUX_DIR/overlay"
CRYPTO_BIN="$OVERLAY/usr/local/bin/obuntu-crypto"
SB_BIN="$OVERLAY/usr/local/bin/obuntu-secureboot"

TMP="$(mktemp -d)"
trap 'rm -rf "$TMP"' EXIT

# Resolve the `osmund-linux` binary (prefer freshly built target, then PATH, else build).
resolve_osmund_linux() {
  if [[ -x "$LINUX_DIR/target/debug/osmund-linux" ]]; then
    echo "$LINUX_DIR/target/debug/osmund-linux"
  elif [[ -x "$LINUX_DIR/target/release/osmund-linux" ]]; then
    echo "$LINUX_DIR/target/release/osmund-linux"
  elif command -v osmund-linux >/dev/null 2>&1; then
    command -v osmund-linux
  else
    cargo build --manifest-path "$LINUX_DIR/Cargo.toml" -p osmund-linux --quiet >&2
    echo "$LINUX_DIR/target/debug/osmund-linux"
  fi
}

OSMUND_LINUX_BIN="$(resolve_osmund_linux)"

# 1. Verify `obuntu-crypto` CLI help and `audit --json` structured output
help_out="$(python3 "$CRYPTO_BIN" --help)"
for sub in keygen encrypt decrypt sign verify audit wg-psk wg-exchange; do
  grep -Fq "$sub" <<<"$help_out" || { echo "FAIL: obuntu-crypto --help missing '$sub'" >&2; exit 1; }
done

crypto_json="$(python3 "$CRYPTO_BIN" audit --json)"
python3 - "$crypto_json" <<'PY'
import json, sys
d = json.loads(sys.argv[1])
for key in ("disk", "kernel", "mode", "ssh", "summary", "tls", "vpn"):
    assert key in d, f"missing key {key!r} in obuntu-crypto audit --json"
assert isinstance(d["summary"], str) and d["summary"].strip(), "empty summary"
for k in ("openssl_version", "ml_kem", "ml_dsa", "slh_dsa", "policy_file"):
    assert k in d["tls"], f"missing tls.{k}"
for k in ("active_kex", "pqc_kex_first", "client_policy_present"):
    assert k in d["ssh"], f"missing ssh.{k}"
assert "luks2_active" in d["disk"], "missing disk.luks2_active"
assert "release" in d["kernel"], "missing kernel.release"
PY

# 2. Verify `osmund-linux audit --pqc --json --synthetic` (fail-closed when PQC configs absent)
set +e
pqc_syn_json="$("$OSMUND_LINUX_BIN" audit --pqc --json --synthetic)"
pqc_syn_rc=$?
set -e
[[ "$pqc_syn_rc" -eq 2 ]] || { echo "FAIL: expected exit 2 for synthetic PQC without PQC files, got $pqc_syn_rc" >&2; exit 1; }
python3 - "$pqc_syn_json" <<'PY'
import json, sys
d = json.loads(sys.argv[1])
assert d["control_id"] == "ce-pqc", d
assert d["pqc_ready"] is False, d
assert d["kem_algorithm"] == "ml-kem-768-x25519", d
assert d["tls_group"] == "X25519MLKEM768", d
assert d["ssh_kex"] == "mlkem768x25519-sha256", d
assert d["sig_algorithm"] == "ML-DSA-65", d
PY

# 2b. Verify `osmund-linux audit --pqc --json --root <staged>` passes with shipped overlay PQC configs
PQC_ROOT="$TMP/pqc-root"
for rel in \
  "etc/ssl/obuntu-pqc.cnf" \
  "etc/ssh/ssh_config.d/99-obuntu-pqc.conf" \
  "etc/ssh/sshd_config.d/99-obuntu-pqc.conf"; do
  mkdir -p "$PQC_ROOT/$(dirname "$rel")"
  cp "$OVERLAY/$rel" "$PQC_ROOT/$rel"
done
mkdir -p "$PQC_ROOT/etc/osmund"
cat > "$PQC_ROOT/etc/osmund/update-manifest.pqc" <<'EOF'
Signature-Algorithm: ML-DSA-65
Payload-SHA256: 0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef
Signature: AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA
EOF

pqc_full_json="$("$OSMUND_LINUX_BIN" audit --pqc --json --root "$PQC_ROOT")"
python3 - "$pqc_full_json" <<'PY'
import json, sys
d = json.loads(sys.argv[1])
assert d["control_id"] == "ce-pqc", d
assert d["pqc_ready"] is True, d
assert d["tls_ml_kem_active"] is True, d
assert d["ssh_ml_kem_active"] is True, d
assert d["console_kex_enforced"] is True, d
assert d["update_ml_dsa_verified"] is True, d
assert d["kem_algorithm"] == "ml-kem-768-x25519", d
assert d["sig_algorithm"] == "ML-DSA-65", d
PY

# 3. Verify `osmund-linux audit --ce-plus --json --synthetic`
ce_json="$("$OSMUND_LINUX_BIN" audit --ce-plus --json --synthetic)"
python3 - "$ce_json" <<'PY'
import json, sys
d = json.loads(sys.argv[1])
assert d["os"] == "linux", d
assert d["standard"] == "Cyber Essentials Plus v3.3.1", d
assert d["passed"] is True, d
controls = {f["control"]: f["status"] for f in d["findings"]}
for required in ("Firewall", "DiskEncryption", "SecurityUpdates", "ZeroTelemetry", "LeastPrivilegeSandbox"):
    assert controls.get(required) == "Pass", f"control {required} not Pass: {controls}"
PY

# 4. Verify `obuntu-secureboot status --json`
sb_json="$(HOME="$TMP/home" XDG_CONFIG_HOME="$TMP/cfg" python3 "$SB_BIN" status --json)"
python3 - "$sb_json" <<'PY'
import json, sys
d = json.loads(sys.argv[1])
assert d["state"] in ("on", "off", "restart"), d
assert isinstance(d["uefi"], bool), d
assert isinstance(d["sb_enabled"], bool), d
assert isinstance(d["checks"], list) and len(d["checks"]) >= 1, d
for item in d["checks"]:
    for field in ("id", "label", "status", "text"):
        assert field in item, f"missing {field} in secureboot check {item}"
PY

# 5. Confirm zero Google Chrome defaults in `os/linux/` package and installer lists
python3 - "$LINUX_DIR" <<'PY'
import pathlib, re, sys

linux = pathlib.Path(sys.argv[1])
pkg_files = [
    "scripts/install-obuntu-overlay.sh",
    "scripts/obuntu-customize.sh",
    "scripts/build-osmund-debs.sh",
    "scripts/obuntu-repair.sh",
    "iso/autoinstall/user-data",
    "iso/installer/obuntu-installer",
]

for rel in pkg_files:
    p = linux / rel
    assert p.is_file(), f"expected file missing: {rel}"
    text = p.read_text(encoding="utf-8")
    # Never ship google-chrome-stable in package or installer lists
    assert "google-chrome-stable" not in text, f"google-chrome-stable found in {rel}"
    # Never default OBI_BROWSER or any default browser assignment to chrome
    assert not re.search(r'^\s*(?:DEFAULT_BROWSER|OBI_BROWSER)\s*=\s*["\']?(?:google-)?chrome["\']?', text, re.M), (
        f"Google Chrome default browser assignment found in {rel}"
    )

# Confirm the installer defaults to a privacy-first browser (not Chrome)
inst = (linux / "iso/installer/obuntu-installer").read_text(encoding="utf-8")
m = re.search(r'choose\s+"Default web browser"\s+\\\n\s+"([^"]+)"', inst)
assert m is not None, "Default web browser prompt not found in obuntu-installer"
assert "chrome" not in m.group(1).lower(), f"First default browser option is Chrome: {m.group(1)}"
PY

echo "PASS: test-pqc-and-ceplus-console.sh"
