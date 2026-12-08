#!/usr/bin/env bash
# SPDX-License-Identifier: Apache-2.0
# Run the aarch64-apple-ios-sim edge gateway inside a booted iOS Simulator
# (`xcrun simctl spawn`) and smoke it over HTTP from the host. The simulator
# shares the host network, so 127.0.0.1 reaches the gateway. Not a device run.
#
#   scripts/ios/simulator-e2e.sh <ferrum-gateway (ios-sim)> [embed-test-binary]
set -euo pipefail
BIN="$(cd "$(dirname "$1")" && pwd)/$(basename "$1")"
EMBED_TEST="${2:-}"
PORT=18080
HERE="$(cd "$(dirname "$0")" && pwd)"
W="$(mktemp -d "${RUNNER_TEMP:-/tmp}/ferrum-ios.XXXXXX")"
mkdir -p "$W/home/.ferrum/objects"

UDID="$(xcrun simctl list devices available -j | python3 -c '
import json,sys
d=json.load(sys.stdin)["devices"]
c=[(rt,x) for rt,xs in d.items() if "iOS" in rt for x in xs if x["name"].startswith("iPhone")]
c.sort(key=lambda t: t[0])
print(c[-1][1]["udid"])')"
RUNTIME="$(xcrun simctl list devices available -j | python3 -c "
import json,sys
d=json.load(sys.stdin)['devices']
print([rt for rt,xs in d.items() for x in xs if x['udid']=='$UDID'][0].split('.')[-1])")"
echo "simulator: $UDID ($RUNTIME)"
xcrun simctl boot "$UDID" 2>/dev/null || true
xcrun simctl bootstatus "$UDID" -b >/dev/null

cat > "$W/config.toml" <<CFG
bind = "127.0.0.1:${PORT}"
# NON-PILOT CI smoke only.
[auth]
require_auth = false
[africa]
offline_first = true
sqlite_path = "$W/home/.ferrum/ferrum.db"
objects_path = "$W/home/.ferrum/objects"
[power]
enabled = true
status_file = "$W/battery.json"
CFG
printf '%s\n' '{"percentage": 30, "plugged": "UNPLUGGED", "temperature": 30.0}' > "$W/battery.json"

SIMCTL_CHILD_HOME="$W/home" SIMCTL_CHILD_FERRUM_CONFIG="$W/config.toml" \
SIMCTL_CHILD_RUST_LOG=info \
  xcrun simctl spawn "$UDID" "$BIN" start > "$W/gateway.log" 2>&1 &
SPAWN=$!
trap 'kill $SPAWN 2>/dev/null || true; xcrun simctl shutdown "$UDID" 2>/dev/null || true' EXIT

ok=0
for i in $(seq 1 60); do
  if curl -sf "http://127.0.0.1:${PORT}/health" >/dev/null; then ok=1; break; fi
  if ! kill -0 "$SPAWN" 2>/dev/null; then break; fi
  sleep 1
done
if [ "$ok" -ne 1 ]; then echo "gateway did not answer; log:"; cat "$W/gateway.log"; exit 1; fi

bash "$HERE/../android/edge-e2e-http.sh" "http://127.0.0.1:${PORT}" 20000000
echo "--- gateway log (platform / power)"
sed 's/\x1b\[[0-9;]*m//g' "$W/gateway.log" | grep -E "platform detected|power mode|Edge mode|listening" || true
PID="$(pgrep -f "$BIN start" | head -1 || true)"
[ -n "$PID" ] && echo "gateway RSS: $(ps -o rss= -p "$PID" | tr -d ' ') kB"
kill "$SPAWN" 2>/dev/null || true
sleep 1

if [ -n "$EMBED_TEST" ]; then
  echo "--- ferrum-mobile embed lifecycle test inside the simulator"
  TEST_BIN="$(cd "$(dirname "$EMBED_TEST")" && pwd)/$(basename "$EMBED_TEST")"
  SIMCTL_CHILD_TMPDIR="$W" xcrun simctl spawn "$UDID" "$TEST_BIN" --test-threads=1
fi
echo "IOS_SIM_E2E_OK"
