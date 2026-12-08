#!/usr/bin/env bash
# SPDX-License-Identifier: Apache-2.0
# Run inside reactivecircus/android-emulator-runner: push the x86_64 Android
# binary to the emulator, start it under `adb shell`, forward the port and run
# the HTTP smoke from the host. Also exercises the [power] status_file path.
set -euo pipefail
BIN="${1:?path to x86_64-linux-android ferrum-gateway}"
PORT=18080
R=/data/local/tmp/ferrum
adb shell "rm -rf $R && mkdir -p $R/objects"
adb push "$BIN" "$R/ferrum-gateway" >/dev/null
adb shell "chmod 755 $R/ferrum-gateway"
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
adb push /tmp/ferrum-android.toml "$R/config.toml" >/dev/null
adb shell "echo '{\"percentage\": 30, \"plugged\": \"UNPLUGGED\", \"temperature\": 30.0}' > $R/battery.json"
adb shell "cd $R && HOME=$R FERRUM_CONFIG=$R/config.toml RUST_LOG=info nohup ./ferrum-gateway start > $R/gateway.log 2>&1 &"
adb forward tcp:${PORT} tcp:${PORT}
for i in $(seq 1 60); do curl -sf "http://127.0.0.1:${PORT}/health" >/dev/null && break; sleep 1; done
echo "--- android"
adb shell getprop ro.build.version.release; adb shell getprop ro.product.cpu.abi
bash "$(dirname "$0")/edge-e2e-http.sh" "http://127.0.0.1:${PORT}" 20000000
echo "--- gateway log (power / platform)"
adb shell "grep -iE 'platform|power|mode|listening' $R/gateway.log | tail -12" || true
PID="$(adb shell pidof ferrum-gateway | tr -d '\r')"
echo "gateway RSS: $(adb shell grep VmRSS /proc/$PID/status | tr -d '\r')"
