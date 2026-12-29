#!/usr/bin/env bash
# Offline unit tests for the unified `osmund` CLI & `obuntu` legacy alias against
# `core/cli-spec/commands.json`.
set -euo pipefail

LINUX_DIR="$(cd "$(dirname "$0")/.." && pwd)"
REPO_ROOT="$(cd "$LINUX_DIR/../.." && pwd)"
OSMUND_BIN="$LINUX_DIR/overlay/usr/local/bin/osmund"
OBUNTU_BIN="$LINUX_DIR/overlay/usr/local/bin/obuntu"
SPEC="$REPO_ROOT/core/cli-spec/commands.json"

bash -n "$OSMUND_BIN"
bash -n "$OBUNTU_BIN"

TMP="$(mktemp -d)"
trap 'rm -rf "$TMP"' EXIT
MOCK_BIN="$TMP/bin"
mkdir -p "$MOCK_BIN"
cp "$OSMUND_BIN" "$MOCK_BIN/osmund"
cp "$OBUNTU_BIN" "$MOCK_BIN/obuntu"
chmod +x "$MOCK_BIN/osmund" "$MOCK_BIN/obuntu"

LOG="$TMP/calls.log"
for tool in osmund-doctor obuntu-diag obuntu-theme-set obuntu-mcp obuntu-computer obuntu-ai obuntu-llm obuntu-recovery obuntu-menu obuntu-privacy obuntu-mem obuntu-update; do
  cat > "$MOCK_BIN/$tool" <<EOF
#!/usr/bin/env bash
printf '%s %s\n' "$tool" "\$*" >> "$LOG"
EOF
  chmod +x "$MOCK_BIN/$tool"
done

# 1. Every command declared in core/cli-spec/commands.json is documented in --help
help_out="$("$MOCK_BIN/osmund" --help)"
python3 - "$SPEC" "$help_out" <<'PY'
import json, sys
spec = json.loads(open(sys.argv[1]).read())
help_out = sys.argv[2]
for cmd in spec["commands"]:
    assert cmd in help_out, f"Command {cmd!r} missing from osmund --help"
PY

# 2. Legacy `obuntu` alias forwards identically to `osmund`
ver1="$("$MOCK_BIN/osmund" --version)"
ver2="$("$MOCK_BIN/obuntu" --version)"
[[ "$ver1" == "$ver2" && "$ver1" == *"osmund"* ]]

# 3. `osmund status --json` emits valid JSON with os=linux and https://osmund.uk
st="$(OSMUND_BIN_DIR="$MOCK_BIN" "$MOCK_BIN/osmund" status --json)"
python3 - "$st" <<'PY'
import json, sys
d = json.loads(sys.argv[1])
assert d["os"] == "linux"
assert d["apt_origin"] == "https://osmund.uk"
PY

# 4. All remaining spec commands dispatch cleanly
OSMUND_BIN_DIR="$MOCK_BIN" "$MOCK_BIN/osmund" doctor --fix
OSMUND_BIN_DIR="$MOCK_BIN" "$MOCK_BIN/osmund" audit --ce-plus
OSMUND_BIN_DIR="$MOCK_BIN" "$MOCK_BIN/osmund" theme dark
OSMUND_BIN_DIR="$MOCK_BIN" "$MOCK_BIN/osmund" theme light
OSMUND_BIN_DIR="$MOCK_BIN" "$MOCK_BIN/osmund" theme list
OSMUND_BIN_DIR="$MOCK_BIN" "$MOCK_BIN/osmund" mcp register
OSMUND_BIN_DIR="$MOCK_BIN" "$MOCK_BIN/osmund" computer stop
OSMUND_BIN_DIR="$MOCK_BIN" "$MOCK_BIN/osmund" ai status
OSMUND_BIN_DIR="$MOCK_BIN" "$MOCK_BIN/osmund" ai llm probe
OSMUND_BIN_DIR="$MOCK_BIN" "$MOCK_BIN/osmund" snapshot list

# 4a. Built-in `osmund layout` list / set / current works with zero extra daemons
layouts_out="$(XDG_CONFIG_HOME="$TMP/cfg" OSMUND_LAYOUTS_DIR="$REPO_ROOT/core/layouts" OSMUND_BIN_DIR="$MOCK_BIN" \
  "$MOCK_BIN/osmund" layout list)"
grep -Fqx "windows-11" <<<"$layouts_out"
XDG_CONFIG_HOME="$TMP/cfg" OSMUND_LAYOUTS_DIR="$REPO_ROOT/core/layouts" OSMUND_BIN_DIR="$MOCK_BIN" \
  "$MOCK_BIN/osmund" layout set windows-11 >/dev/null
[[ "$(XDG_CONFIG_HOME="$TMP/cfg" OSMUND_LAYOUTS_DIR="$REPO_ROOT/core/layouts" OSMUND_BIN_DIR="$MOCK_BIN" "$MOCK_BIN/osmund" layout current)" == "windows-11" ]]
[[ -f "$TMP/cfg/osmund/current/layout.json" && -f "$TMP/cfg/obuntu/current/layout.json" ]]

grep -Fqx "osmund-doctor --fix" "$LOG"
grep -Fqx "obuntu-diag " "$LOG"
grep -Fqx "obuntu-theme-set --mode dark" "$LOG"
grep -Fqx "obuntu-theme-set --mode light" "$LOG"
grep -Fqx "obuntu-theme-set --list" "$LOG"
grep -Fqx "obuntu-mcp register" "$LOG"
grep -Fqx "obuntu-computer stop" "$LOG"
grep -Fqx "obuntu-ai status" "$LOG"
grep -Fqx "obuntu-llm probe" "$LOG"
grep -Fqx "obuntu-recovery list" "$LOG"

# 4b. Legacy `obuntu` subcommands still work with zero regression
OSMUND_BIN_DIR="$MOCK_BIN" "$MOCK_BIN/obuntu" menu
OSMUND_BIN_DIR="$MOCK_BIN" "$MOCK_BIN/obuntu" privacy status
OSMUND_BIN_DIR="$MOCK_BIN" "$MOCK_BIN/obuntu" mem status
OSMUND_BIN_DIR="$MOCK_BIN" "$MOCK_BIN/obuntu" update
grep -Fqx "obuntu-menu " "$LOG"
grep -Fqx "obuntu-privacy status" "$LOG"
grep -Fqx "obuntu-mem status" "$LOG"
grep -Fqx "obuntu-update " "$LOG"

# 5. Unknown command fails with exit 2
set +e
OSMUND_BIN_DIR="$MOCK_BIN" "$MOCK_BIN/osmund" bogus-cmd >/dev/null 2>&1
rc=$?
set -e
[[ "$rc" -eq 2 ]]

echo "PASS: test-osmund-cli.sh"
