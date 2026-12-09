#!/usr/bin/env bash
# SPDX-License-Identifier: Apache-2.0
# Run inside reactivecircus/android-emulator-runner: push the x86_64 Android
# binary to the emulator, start it under `adb shell`, forward the port and run
# the HTTP smoke from the host. Also exercises the [power] status_file path.
set -euo pipefail
BIN="${1:?path to x86_64-linux-android ferrum-gateway}"
PORT=18080
R=/data/local/tmp/ferrum
HERE="$(cd "$(dirname "$0")" && pwd)"

# adb can drop the connection for a moment right after boot (exit 255): retry.
a() {
  local n
  for n in 1 2 3 4 5; do
    if adb "$@"; then return 0; fi
    echo "adb $1 failed (attempt $n), waiting for device" >&2
    sleep 3
    adb wait-for-device
  done
  return 1
}

adb wait-for-device
until [ "$(adb shell getprop sys.boot_completed 2>/dev/null | tr -d '\r')" = "1" ]; do sleep 2; done
sleep 5

a shell "rm -rf $R; mkdir -p $R/objects"
a push "$BIN" "$R/ferrum-gateway" >/dev/null
a shell "chmod 755 $R/ferrum-gateway"
cat > /tmp/ferrum-android.toml <<CFG
bind = "127.0.0.1:${PORT}"
# NON-PILOT CI smoke only.
[auth]
require_auth = false
[africa]
offline_first = true
sqlite_path = "$R/ferrum.db"
objects_path = "$R/objects"
[power]
enabled = true
status_file = "$R/battery.json"
CFG
printf '%s\n' '{"percentage": 30, "plugged": "UNPLUGGED", "status": "DISCHARGING", "temperature": 30.0}' > /tmp/battery.json
a push /tmp/ferrum-android.toml "$R/config.toml" >/dev/null
a push /tmp/battery.json "$R/battery.json" >/dev/null
cat > /tmp/start.sh <<SH
cd $R
HOME=$R FERRUM_CONFIG=$R/config.toml RUST_LOG=info ./ferrum-gateway start > $R/gateway.log 2>&1 < /dev/null &
SH
a push /tmp/start.sh "$R/start.sh" >/dev/null
a shell "sh $R/start.sh"
a forward tcp:${PORT} tcp:${PORT}

ok=0
for i in $(seq 1 60); do
  if curl -sf "http://127.0.0.1:${PORT}/health" >/dev/null; then ok=1; break; fi
  sleep 1
done
if [ "$ok" -ne 1 ]; then
  echo "gateway did not answer /health; log:"
  a shell "cat $R/gateway.log" || true
  exit 1
fi

echo "--- android"
echo "release: $(adb shell getprop ro.build.version.release | tr -d '\r')  sdk: $(adb shell getprop ro.build.version.sdk | tr -d '\r')  abi: $(adb shell getprop ro.product.cpu.abi | tr -d '\r')"
bash "$HERE/edge-e2e-http.sh" "http://127.0.0.1:${PORT}" 20000000
echo "--- gateway log (platform / power)"
a shell "grep -E 'platform detected|power mode|Edge mode|listening' $R/gateway.log" | sed 's/\x1b\[[0-9;]*m//g' || true
PID="$(adb shell pidof ferrum-gateway | tr -d '\r')"
echo "gateway RSS: $(adb shell grep VmRSS /proc/$PID/status | tr -d '\r')"
