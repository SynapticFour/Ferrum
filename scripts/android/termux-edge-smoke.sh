#!/data/data/com.termux/files/usr/bin/sh
# SPDX-License-Identifier: Apache-2.0
# Run Ferrum Edge on a real Android phone inside Termux and smoke-test it.
#
#   pkg install curl            # once
#   pkg install termux-api      # optional: battery feed (plus the Termux:API app)
#   sh termux-edge-smoke.sh ./ferrum-gateway
#
# Uses a throwaway data directory and require_auth = false (NON-PILOT smoke).
# Prints device facts and the gateway RSS so the result can be recorded.
set -eu
BIN="${1:-./ferrum-gateway}"
PORT="${FERRUM_SMOKE_PORT:-18080}"
HERE="$(cd "$(dirname "$0")" && pwd)"
D="$(mktemp -d "${TMPDIR:-$PREFIX/tmp}/ferrum-smoke.XXXXXX")"
chmod +x "$BIN"

cat > "$D/config.toml" <<CFG
bind = "127.0.0.1:${PORT}"
# NON-PILOT smoke only. Production default is require_auth = true.
[auth]
require_auth = false
[africa]
offline_first = true
sqlite_path = "${D}/ferrum.db"
objects_path = "${D}/objects"
[power]
enabled = true
status_file = "${D}/battery.json"
status_max_age_secs = 120
thermal_low_power_celsius = 42
CFG

FEED_PID=""
if command -v termux-battery-status >/dev/null 2>&1; then
  ( while :; do termux-battery-status > "$D/battery.tmp" 2>/dev/null && mv "$D/battery.tmp" "$D/battery.json"; sleep 30; done ) &
  FEED_PID=$!
  echo "battery feed: termux-battery-status every 30 s"
else
  echo "battery feed: none (install termux-api for the power mode test)"
fi

FERRUM_CONFIG="$D/config.toml" HOME="$D" RUST_LOG=info "$BIN" start > "$D/gateway.log" 2>&1 &
GW=$!
cleanup() { kill "$GW" 2>/dev/null || true; [ -n "$FEED_PID" ] && kill "$FEED_PID" 2>/dev/null || true; }
trap 'cleanup; rm -rf "$D"' EXIT INT TERM

i=0; until curl -sf "http://127.0.0.1:${PORT}/health" >/dev/null 2>&1; do
  i=$((i+1)); [ $i -lt 60 ] || { echo "gateway did not start:"; tail -40 "$D/gateway.log"; exit 1; }; sleep 0.5; done

echo "--- device"
echo "model:   $(getprop ro.product.manufacturer 2>/dev/null) $(getprop ro.product.model 2>/dev/null)"
echo "android: $(getprop ro.build.version.release 2>/dev/null) (SDK $(getprop ro.build.version.sdk 2>/dev/null))"
echo "abi:     $(getprop ro.product.cpu.abi 2>/dev/null)  $(uname -m)"
echo "--- e2e"
sh "$HERE/edge-e2e-http.sh" "http://127.0.0.1:${PORT}" "${FERRUM_SMOKE_BYTES:-20000000}"
echo "--- resources"
echo "gateway RSS: $(grep VmRSS /proc/$GW/status 2>/dev/null | awk '{print $2" "$3}')"
echo "health: $(curl -s http://127.0.0.1:${PORT}/health)"
grep -iE "power|battery" "$D/gateway.log" | tail -5 || true
