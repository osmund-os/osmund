#!/usr/bin/env bash
# The lock screen can now move out of the broken part of a screen, which needs the current hyprlock.conf. People who
# never changed theirs have a copy of an older one: let it follow the packaged file from now on. Changed ones are kept.
set -euo pipefail
usr="${XDG_CONFIG_HOME:-$HOME/.config}/hypr/hyprlock.conf" sys="${OSMUND_HYPRLOCK_DEFAULT:-/usr/share/osmund/hypr/hyprlock.conf}"
known="706162373103b0df30e49ff51a8e138eac090e23c45ab451c523c4d1ffb552a7
e9375c99f123f3970a66501f3ab4fc0dd45208d560bc68712304a9c50b1cc535
203933922fe5ec42fa2ebf7e0414dfa73f94a4371761d729bf788d78ea7e71b1
399ee71722379890a58fe3a21a4e9f4d4bcb97b9e64643670a1b4afe05d78bf1"
[[ -f "$usr" && ! -L "$usr" && -f "$sys" ]] || exit 0
sum="$(sha256sum "$usr" | cut -d' ' -f1)"
[[ "$sum" == "$(sha256sum "$sys" | cut -d' ' -f1)" ]] || grep -qx "$sum" <<<"$known" || exit 0
cp -p "$usr" "$usr.bak-$(date +%Y%m%d%H%M%S)"
tmp="$(mktemp "${usr}.XXXXXX")"
printf '# OSmund defaults (kept up to date by OSmund updates). Add your own changes below.\nsource = %s\n' "$sys" > "$tmp"
chmod --reference="$usr" "$tmp"
mv -f "$tmp" "$usr"     # never half a file: this is the lock screen
