# Ferrum Edge on Android and iOS phones and tablets (experimental)

Status: **experimental, not a field target.** ADR-039 (accepted for experimental targets). The supported field board is still the Raspberry Pi 5 (ADR-026). This page records what runs on a phone today, what is checked and what is not.

For an engineer evaluating a phone as a field node, and for a reader checking a claim about one.

## What the phone does in this design

The phone is the field node **after** sequencing. It is not the sequencing host.

```text
MinION ── USB-C ── x86 laptop or Mac (MinKNOW; Dorado on its GPU, or later at the hub)
                        │  FASTQ, consensus, QC numbers (Wi-Fi, USB)
                        ▼
                  Android or iOS phone / tablet: ferrum-gateway (edge)
                  DRS · Beacon · Crypt4GH · sync queue · battery-aware power modes
                        │  mobile network (2G/3G/4G/5G) or USB export
                        ▼
                  hub Ferrum
```

- **MinKNOW does not run on ARM.** The MinION Mk1D is powered and controlled by a host running MinKNOW (Ubuntu, macOS, Windows). Oxford Nanopore lists Snapdragon and other ARM chips as unsupported hosts, so neither a phone nor a Pi can drive the sequencer. The MinKNOW mobile app is a remote control for such a host, not a host. MinKNOW also expects an internet connection for updates and telemetry; offline use is arranged with ONT support.
- **Basecalling stays external**, as in [FIELD-ONT-BASECALLING.md](FIELD-ONT-BASECALLING.md). Dorado runs accelerated on NVIDIA GPUs (including Jetson Orin) and Apple Silicon; on a CPU it is much slower. Phone NPUs are not a Dorado backend.
- What the phone adds over the Pi: its own battery, a mobile modem, GPS and a camera (sample metadata), and a hardware key store (planned, below).

## The field workflow this serves

Design target: targeted sequencing of a known pathogen (tiled amplicons, ARTIC-style), the best-documented field use of the MinION. The published bottlenecks are internet access, sample metadata, and turning results into action, not compute. The phone takes the steps around sequencing; Ferrum gives them storage, sharing rules and an audit trail.

| Step | Device today | Data | Phone + Ferrum |
|------|--------------|------|----------------|
| 1 Sample capture (ID, place, time, host, consent) | paper, spreadsheet, ODK | KB | form, barcode, GPS, photo into a ferrum-meta bundle (`pathogen-profile`, GENEPIO terms) |
| 2 Lab steps (extraction, PCR, library, kit lots) | lab book | KB | checklist, lot numbers |
| 3 Sequencing | MinION + MinKNOW on x86 laptop or Mac | GB | — |
| 4 Basecalling | laptop GPU or hub | GB | — |
| 5 Consensus, mutations, resistance markers | laptop | MB → KB | Ferrum ingests FASTQ/consensus + QC; clade assignment on the phone is possible later (Nextclade is Rust) |
| 6 Interpretation | person | KB | result shown against the sample |
| 7 Sharing (national institute, AGARI, ENA) | e-mail, USB, portals | KB | approval, Crypt4GH, sync over the mobile network |
| 8 Retention, raw data stays in country | disk | GB | encryption, residency audit |

### Demo 1: sample to result

A field officer with only a phone captures the sample. The lab sequences with laptop and MinION. The result returns to the same phone, linked to the sample, and is approved for sharing there.
**In the code:** edge gateway on Android and iOS, `[power] status_file`, sync queue, ferrum-meta pathogen profile. **Missing:** app shell with form and barcode reader, result view, sample-to-DRS-object link in a UI.

### Demo 2: field lab without a network

Laptop and MinION sequence; the phone is the sovereign uplink. It receives consensus, QC and metadata from the laptop over Wi-Fi, encrypts them and sends kilobytes over the mobile network. Raw data stays in the country.
**In the code:** ingest, Crypt4GH, sync queue with resume. **Missing:** receive from the laptop without a command line, small results before raw data in the queue, data-cost display, compressed upload (download already uses zstd; upload does not).

### Platform limits that shape the app

- **Android:** apps targeting API 29+ may not execute files from their writable home directory (W^X). A shipped binary must sit in the APK's native-library directory as `lib….so`; or the app loads `libferrum_mobile.so` in-process. From Android 15, `dataSync` foreground services run at most 6 hours per 24 hours, so a full sequencing day needs another service type or in-process serving while the app is in use.
- **iOS:** a local HTTP server is suspended shortly after the app leaves the foreground, and App Review limits background modes. Ferrum serves while the app is in front; uploads belong in the app's `URLSession` background session, not in Ferrum's own `sync push`.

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

0. **Interviews with field teams** (European Mobile Laboratory / BNITM, ARTIC, two African labs): which pathogen first, how sample data is captured (ODK?), how MinKNOW gets online, where results go. Until then the workflow above is a design target, not an observed requirement.
1. **A recorded run on a physical phone.** Until then: "built and smoke-tested on the Android emulator and in the iOS Simulator", not "runs on phones".
2. **Android app shell.** Loads `libferrum_mobile.so` (JNI shim not written yet) or ships the binary as `lib….so`, writes the battery file from `BatteryManager`, and picks a foreground-service type that fits a full day (not `dataSync`, which Android 15 caps at 6 h per 24 h). Without it Android may stop a Termux process in the background.
3. **Keys in Android Keystore** for the Crypt4GH node key and the Edge JWT secret.
4. **Ingest on Android.** Wi-Fi receive from the sequencing laptop, USB-C storage through the Storage Access Framework, share-to-app. The watch folder (`ingest watch`) assumes POSIX paths.
5. **Sync on metered networks.** Respect the metered flag, schedule with WorkManager, send metadata and small results before raw data, show the expected data cost.
6. **Field metadata from the phone.** GPS, time with the existing clock check, sample barcode, photo, into the ferrum-meta bundle.
7. **QC numbers computed in Rust** (read count, N50, mean Q). Today Ferrum stores caller-supplied numbers. Useful on the Pi as well.
8. **iOS app.** iOS does not keep a background HTTP server alive: Ferrum serves while the app is in front, and uploads go through the app's `URLSession` background session. The XCFramework is the start; the Swift app shell, an Apple developer account and a device run are not done. Oxford Nanopore names an iPad Pro accessory for the MinION Mk1D ("when released"); MinKNOW on iPadOS is ONT's decision.
9. **Measure before tuning further.** Crypt4GH throughput (`cargo bench`), battery drain over a sequencing day, and SQLite durability settings (`synchronous`) on a real phone. Ferrum keeps SQLite's default durability, because field nodes lose power.

## Sources

Checked 2026-12-08.

- Oxford Nanopore, [MinION Mk1D IT requirements](https://nanoporetech.com/document/requirements/minion-mk1d-it-reqs) (hosts, ARM not supported, GPU for basecalling) and [Can I use MinKNOW offline?](https://nanoporetech.com/support/software/MinKNOW/Installation-and-Setup/can-i-use-minknow-offline)
- Quick et al., [Real-time, portable genome sequencing for Ebola surveillance](https://www.nature.com/articles/nature16996), Nature 2016
- Quick et al., [Multiplex PCR method for MinION and Illumina sequencing of Zika and other virus genomes](https://www.doi.org/10.1038/NPROT.2017.066), Nat Protoc 2017 (analysis without internet)
- Gardy & Loman, [challenges to in-field metagenomics](https://pmc.ncbi.nlm.nih.gov/articles/PMC7097748/figure/Fig2), Nat Rev Genet 2018
- PHA4GE, [SARS-CoV-2 contextual data specification](https://pmc.ncbi.nlm.nih.gov/articles/PMC8847733), GigaScience 2022
- Android, [behaviour changes for API 29+](https://developer.android.com/about/versions/10/behavior-changes-10) and [foreground service timeouts](https://developer.android.com/develop/background-work/services/fgs/timeout)
- Nextstrain, [Nextclade developer guide](https://docs.nextstrain.org/projects/nextclade/en/latest/dev/developer-guide.html) (CLI written in Rust)

## Related

- [AFRICA-DEPLOYMENT.md](AFRICA-DEPLOYMENT.md)
- [FIELD-OPS.md](FIELD-OPS.md) — power modes
- [FIELD-SYNC-QUEUE.md](FIELD-SYNC-QUEUE.md)
- [FIELD-ONT-BASECALLING.md](FIELD-ONT-BASECALLING.md)
