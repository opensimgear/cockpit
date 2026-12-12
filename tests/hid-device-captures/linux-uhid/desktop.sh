#!/usr/bin/env bash
set -euo pipefail
umask 077
root=$1
out=$2
[[ $(hostname) == lima-osghid && $PWD == "$HOME/.research/osg" && -f .dedicated-test-guest && $UID != 0 ]]
[[ $root == "$PWD" && $out == "$root"/qualification-* && -d $out ]]
[[ $OSG_HID_TEST_NODE =~ ^/dev/hidraw[0-9]+$ ]]
export HOME="$out" XDG_RUNTIME_DIR="$out/runtime" OSG_SQLITE_DATABASE="$out/cockpit.sqlite3"
export OSG_DCS_BIOS_CONFIG="$out/dcs-bios.json" OSG_GAMES_CONFIG="$out/games.json"
export OSG_LOCAL_GATEWAYS_ONLY=1 OSG_SIMULATION_NAMESPACE=hid-qualification
case ${3:-hid} in
  hid)
    export OSG_HID_NATIVE=1 OSG_HID_PRIVATE_UHID=1
    binary="$root/osg-cockpit"
    scenario=tests/ui/controller-hid-native.mjs ;;
  profile)
    export OSG_MCP_MOUNTED_PROFILE_NATIVE=1 OSG_MCP_TEST_PROFILE_CONTROLLER=1
    binary="$root/qualification-only"
    scenario=tests/ui/mcp-prepared-profile-discard-native.mjs ;;
  *) exit 2 ;;
esac
export WEBKIT_INSPECTOR_HTTP_SERVER=127.0.0.1:9928 WEBKIT_DISABLE_DMABUF_RENDERER=1
export OSG_MCP_WEBKIT_URL=http://127.0.0.1:9928 TAURI_ENV_PLATFORM=linux
mkdir -m 700 "$XDG_RUNTIME_DIR"
printf %s ephemeral-ci-keyring | gnome-keyring-daemon --unlock --components=secrets > /dev/null
cd "$root/cockpit"
export PATH="$PWD:$PATH"
vite=
app=
cleanup(){
  for child in "$app" "$vite"; do
    if [[ -n $child ]]; then kill "$child" 2>/dev/null || true; wait "$child" || true; fi
  done
}
trap cleanup EXIT
node node_modules/vite/bin/vite.js --host 127.0.0.1 --strictPort >"$out/vite.log" 2>&1 &
vite=$!
for _ in {1..120}; do
  kill -0 "$vite"
  if curl -sf http://127.0.0.1:1420/ >/dev/null; then break; fi
  sleep .25
done
"$binary" >"$out/desktop.log" 2>&1 &
app=$!
for _ in {1..100}; do
  kill -0 "$app"
  if curl -sf http://127.0.0.1:9928/ | grep -q '127.0.0.1:1420'; then break; fi
  sleep .25
done
node --test "$scenario" >"$out/results.log" 2>&1 || {
  grep -E '^ *[A-Za-z].*Error|^ *at |^ *[×✖✔]|^Verified|^Matched|^Exact|^MCP|^UI ' "$out/results.log" | cut -c1-144 | head -18
  exit 1
}
tail -18 "$out/results.log"
