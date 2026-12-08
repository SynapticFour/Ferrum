# Ferrum Edge on Android and iOS phones and tablets (experimental)

Status: **experimental, not a field target.** ADR-039. The supported field board is still the Raspberry Pi 5 (ADR-026). This page records what runs on a phone today, what is checked and what is not.

For an engineer evaluating a phone as a field node, and for a reader checking a claim about one.

## What the phone does in this design

The phone is the field node **after** sequencing. It is not the sequencing host.

```text
MinION ── USB-C ── laptop / Pi 5 (MinKNOW + Dorado, unchanged)
                        │  FASTQ, consensus, QC numbers
                        ▼
                  Android phone: ferrum-gateway (edge)
                  DRS · Beacon · Crypt4GH · sync queue · battery-aware power modes
                        │  mobile network (2G/3G/4G/5G) or USB export
                        ▼
                  hub Ferrum
```

- **MinKNOW does not run on Android.** The MinION Mk1D is powered and controlled by a host running MinKNOW (Linux, macOS, Windows). The MinKNOW mobile app is a remote control for such a host, not a host.
- **Basecalling stays external**, as in [FIELD-ONT-BASECALLING.md](FIELD-ONT-BASECALLING.md). Dorado needs an NVIDIA GPU or Apple Silicon. Phone NPUs are not a Dorado backend.
- What the phone adds over the Pi: its own battery, a mobile modem, GPS and a camera (sample metadata), and a hardware key store (planned, below).

## What is in the code

| Item | State |
|------|-------|
| `aarch64-linux-android` and `x86_64-linux-android` builds of the edge gateway (`--features edge`, `release-edge`) | CI job `Android Edge / build` (NDK on the runner, API 24). Binary must stay under 50 MB. |
| HTTP smoke on Android system images | CI job `Android Edge / emulator-e2e`, Android 10 (API 29) and 14 (API 34), x86_64 emulator, run as the `shell` user under `adb`, not inside an app sandbox. |
| Linux-only code paths also enabled for Android | `/proc` memory cap and RAM detection (`ferrum-embed`), power monitoring default on. |
| `aarch64-apple-ios` and `aarch64-apple-ios-sim` builds | CI job `iOS Edge`: gateway binary (link check, 50 MB budget), `ferrum-mobile` static library for device and simulator, packaged as `FerrumMobile.xcframework` (artifact). |
| Simulator smoke on iOS | Same job: the gateway runs in a booted iPhone Simulator (`xcrun simctl spawn`), HTTP smoke from the host; then the `ferrum-mobile` start/stop/restart test runs inside the simulator. Not a device run, no app bundle, no App Store build. |
| `ferrum-mobile` crate | C ABI for app shells: `ferrum_mobile_start(config_path)`, `ferrum_mobile_stop()`, `ferrum_mobile_is_running()` (`crates/ferrum-mobile/include/ferrum_mobile.h`). The gateway runs on its own thread with its own Tokio runtime (2 workers by default). iOS needs this: an iOS app cannot start a second process. Android can use it through a JNI shim (not written yet) or start the binary from the app's native-library directory. Start-up moved from `main.rs` to `ferrum_gateway::server`, and `ferrum_gateway::request_shutdown()` stops a running gateway without a signal. |
| Local-files build (no S3) | `ferrum-storage` has an `s3` feature (AWS SDK). The gateway enables it in `full` and `edge`, so published binaries are unchanged. `ferrum-mobile` and `--no-default-features` builds leave it out: smaller binary and library, local storage only. Android CI also builds this slim binary and the `libferrum_mobile.so` and reports all sizes. |
| `FERRUM_WORKER_THREADS` | Caps Tokio worker threads in the binary (default one per core). Fewer threads mean fewer wake-ups on a phone or Pi. |
| Battery status file `[power] status_file` | Android blocks `/sys/class/power_supply` for app processes. Ferrum reads a JSON file instead. Accepts `termux-battery-status` output or `{"source","percent","temperature_celsius"}`. Stale file (default 300 s) means unknown battery, as on a machine without one. |
| Thermal LowPower `[power] thermal_low_power_celsius` | Phones throttle when hot. At or above the limit the gateway enters LowPower (4 concurrent requests, background work paused), also on AC. It never softens Emergency. Off when unset. |

```toml
[power]
enabled = true
status_file = "/data/data/com.termux/files/home/.ferrum/battery.json"
status_max_age_secs = 120
thermal_low_power_celsius = 42
```

## Run it on a phone (Termux)

This is the manual check a person records. CI does not do it.

1. Install [Termux](https://termux.dev) (F-Droid or GitHub build), then `pkg install curl`. Optional: `pkg install termux-api` plus the Termux:API app for the battery feed.
2. Download the `ferrum-gateway-aarch64-linux-android` artifact from the `Android Edge` workflow run. Check `SHA256SUMS`.
3. In Termux: `sh termux-edge-smoke.sh ./ferrum-gateway`

The script uses a throwaway directory and `require_auth = false` (non-pilot). It prints the device model, Android version, ABI, the HTTP checks, `EDGE_E2E_OK`, the gateway RSS and the resolved power mode. Record that output with the commit SHA.

The Android build links against bionic, so DNS uses the system resolver. The older `aarch64-unknown-linux-musl` release binary also starts in Termux, but musl looks for `/etc/resolv.conf`, which Android does not have, so `sync push` to a hub by name can fail with it.

## Not done (ordered)

1. **A recorded run on a physical phone.** Until then: "built and smoke-tested on the Android emulator", not "runs on phones".
2. **Android app shell.** A foreground service that embeds the gateway, writes the battery file from `BatteryManager`, and survives Doze. Without it Android may stop a Termux process in the background.
3. **Keys in Android Keystore** for the Crypt4GH node key and the Edge JWT secret.
4. **Ingest on Android.** Wi-Fi receive from the sequencing laptop, USB-C storage through the Storage Access Framework, share-to-app. The watch folder (`ingest watch`) assumes POSIX paths.
5. **Sync on metered networks.** Respect the metered flag, schedule with WorkManager, send metadata and small results before raw data, show the expected data cost.
6. **Field metadata from the phone.** GPS, time with the existing clock check, sample barcode, photo, into the ferrum-meta bundle.
7. **QC numbers computed in Rust** (read count, N50, mean Q). Today Ferrum stores caller-supplied numbers. Useful on the Pi as well.
8. **iOS app.** iOS does not keep a background HTTP server alive: Ferrum serves while the app is in front, and sync must run as scheduled background tasks. The XCFramework is the start; the Swift app shell, an Apple developer account and a device run are not done. Oxford Nanopore names an iPad Pro accessory for the MinION Mk1D ("when released"); MinKNOW on iPadOS is ONT's decision.
9. **Measure before tuning further.** Crypt4GH throughput (`cargo bench`), battery drain over a sequencing day, and SQLite durability settings (`synchronous`) on a real phone. Ferrum keeps SQLite's default durability, because field nodes lose power.

## Related

- [AFRICA-DEPLOYMENT.md](AFRICA-DEPLOYMENT.md)
- [FIELD-OPS.md](FIELD-OPS.md) — power modes
- [FIELD-SYNC-QUEUE.md](FIELD-SYNC-QUEUE.md)
- [FIELD-ONT-BASECALLING.md](FIELD-ONT-BASECALLING.md)
