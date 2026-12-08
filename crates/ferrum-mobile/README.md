# ferrum-mobile

The Ferrum Edge gateway as a library for app shells on iOS and Android. Experimental (ADR-039).

For a developer who embeds Ferrum in an iPhone, iPad or Android app.

**Status: experimental.** Built and tested in CI on the iOS Simulator and as an Android library. No app shell, no physical device run.

## What it does

- Runs the same start-up as the `ferrum-gateway` binary (`ferrum_gateway::server`) on its own thread with its own Tokio runtime. Two worker threads by default (`FERRUM_WORKER_THREADS`).
- Local files only: built without the `s3` feature, so the AWS SDK is not linked.
- Three C functions, declared in [`include/ferrum_mobile.h`](include/ferrum_mobile.h): `ferrum_mobile_start(config_path)`, `ferrum_mobile_stop()` (drains, waits up to 30 s), `ferrum_mobile_is_running()`.

## Limits

- iOS suspends a backgrounded app within seconds; the gateway serves only while the app is in front. Use a `URLSession` background session for uploads.
- No JNI shim for Android yet. Android can also ship the gateway binary as `lib….so` and start it as a process.
- A start right after a stop is fine; a stop requested before `start` has bound its port can be lost.
- The host app writes `[power] status_file` from the platform battery API.

## Build

```bash
# iOS (on macOS), static library for device and simulator
cargo build --profile release-edge -p ferrum-mobile --target aarch64-apple-ios
cargo build --profile release-edge -p ferrum-mobile --target aarch64-apple-ios-sim
# Android (cargo-ndk), shared library
cargo ndk -t arm64-v8a -P 24 build --profile release-edge -p ferrum-mobile
```

The `ios-edge.yml` workflow packages `FerrumMobile.xcframework`.

## Swift sketch

```swift
// Bridging header: #include "ferrum_mobile.h"
let config = FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask)[0]
    .appendingPathComponent("ferrum/config.toml").path
let rc = ferrum_mobile_start(config)          // FERRUM_OK == 0
// … app in use: http://127.0.0.1:<bind port>/ga4gh/drs/v1/…
_ = ferrum_mobile_stop()                      // on scenePhase .background or app exit
```

Config: the edge example in [docs/FIELD-MOBILE.md](../../docs/FIELD-MOBILE.md), with paths inside the app container.
