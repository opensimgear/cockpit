# Mobile Companion qualification

The mobile runners use the actual debug client and an isolated Linux process running `osg-gateway-service`. The process publishes the compiled flight fixture, pairs a fresh installation over authenticated WSS, and reports only the state needed to check the client. A one-use pairing code travels over the fixture's private pipe. Keep debug builds and their WebView endpoints private.

## Linux test host

Use Node 24 and a Docker context pointing at a disposable Linux VM. The example uses a running container named `osg-test`, a checkout mounted read-only at `/src/cockpit`, and writable space at `/test/.research`. Install the native Linux build prerequisites from [the CI workflow](../../.github/workflows/ci-native.yml), Python 3, D-Bus and GNOME Keyring. Use the same source revision for the mobile build, the service binary and the test scripts.

Build the binary in a writable copy of that checkout in the VM with dependencies already installed. No listener port needs publishing.

```sh
docker exec -w /test/.research/cockpit osg-test \
  env CARGO_TARGET_DIR=/test/.research/target cargo build --locked \
  --manifest-path src-tauri/Cargo.toml --bin osg-gateway-service
```

The runner starts an independent D-Bus session, a temporary keyring, and a temporary database under the VM scratch directory. The VM service binds only to loopback with discovery off. The host forwards one ephemeral loopback port using Docker pipes. The profile only reads inputs and has no virtual outputs or game bindings. Apply retires the previous session, so the client must reconnect and present a neutral baseline before inputs can reach the profile.

## Android emulator

Use a private working copy under `.research/` on the build host. The following commands run from that copy's repository root. Start in a fresh directory with unused ports. The tested toolchain used an arm64 macOS host, JDK 21, the Android SDK platform 37.0, Build Tools 36.0.0, NDK 28.2.13676358, and the Android 14 API 34 Google APIs arm64 emulator image. Install these in a test SDK ahead of time. Include the emulator, platform-tools and command-line tools on `PATH`. Use the repository toolchain and the Rust `aarch64-linux-android` target.

```sh
export ANDROID_HOME=/absolute/path/to/test-sdk
export ANDROID_SDK_ROOT="$ANDROID_HOME"
export NDK_HOME="$ANDROID_HOME/ndk/28.2.13676358"
export PATH="$ANDROID_HOME/platform-tools:$ANDROID_HOME/emulator:$ANDROID_HOME/cmdline-tools/latest/bin:$PATH"
export ANDROID_USER_HOME="$PWD/.research/android/user"
export ANDROID_EMULATOR_HOME="$ANDROID_USER_HOME"
export ANDROID_AVD_HOME="$ANDROID_USER_HOME/avd"
export GRADLE_USER_HOME="$PWD/.research/android/gradle"
export CARGO_TARGET_DIR="$PWD/.research/android/target"
export ADB_SERVER_SOCKET=tcp:127.0.0.1:5139
export ANDROID_ADB_SERVER_PORT=5139
mkdir -p "$ANDROID_AVD_HOME"
pnpm install --frozen-lockfile
pnpm --filter @opensimgear/companion android:init
python3 scripts/companion-mobile-build.py android-platform
pnpm --filter @opensimgear/companion android:build:dev \
  --target aarch64 --features mobile-qualification -- --locked
```

Create a new headless AVD with a dedicated ADB server. The runner rejects physical devices, the default ADB port, AVDs outside `.research/`, names without the `osg-` prefix and existing Companion installs. Do not select a personal AVD. The test briefly changes orientation and display power on its test emulator.

```sh
printf 'no\n' | avdmanager create avd --name osg-mobile \
  --package 'system-images;android-34;google_apis;arm64-v8a'
adb -P 5139 start-server
emulator -avd osg-mobile -port 5676 -no-snapshot -no-boot-anim \
  -no-window -no-audio -no-metrics -gpu swiftshader_indirect \
  -camera-front none -camera-back none > .research/android/emulator.log 2>&1 &
adb -P 5139 -s emulator-5676 wait-for-device
until [ "$(adb -P 5139 -s emulator-5676 shell getprop sys.boot_completed)" = 1 ]; do sleep 1; done

node tests/companion-mobile/android-emulator.mjs \
  --serial emulator-5676 --adb-port 5139 \
  --apk apps/companion/src-tauri/gen/android/app/build/outputs/apk/universal/debug/app-universal-debug.apk \
  --container osg-test --vm-source /src/cockpit --vm-scratch /test/.research \
  --service /test/.research/target/debug/osg-gateway-service \
  > .research/android/receipt.json
```

The script uses Android's WebView debugging protocol to drive actual touch events. It reads the live profile to verify that a touch reaches the expected button and axis and that disconnected inputs lose their known values. It checks protected storage, explicit activation, process death, reinstall, offline display and revocation. A successful run writes the APK digest, API level, ABI and passed checks to stdout. The runner removes its test installation and temporary port forwards on exit.

When finished, stop only this AVD and its private server.

```sh
adb -P 5139 -s emulator-5676 emu avd name | tr -d '\r' | grep -qx osg-mobile &&
  adb -P 5139 -s emulator-5676 emu kill
adb -P 5139 kill-server
```

### Android observation on 12 December 2026

The API 34 arm64 emulator passed 14 checks. Two simultaneous cancelled touch contacts left the profile neutral. One completed touch then produced the expected button and axis values in the active Linux profile. Home, rotation, display sleep, a broken WSS connection and process death all removed known input samples. After wake or restart, the client required explicit reconnection and Start. The development-signed APK retained protected pairing on same-build reinstall, reopened the verified cache offline without controls, and disarmed on host revocation.

This evidence is specific to a development-signed build, a virtual device and a loopback listener. The same-build reinstall checks data retention. Device support, hardware-backed key protection, signed release upgrades, LAN discovery and permission changes, address or certificate rotation, and physical game output require independent evidence.

## iOS Simulator

Use Apple Silicon, an iPhone 16 simulator runtime, Xcode, XcodeGen,
CocoaPods, Rust 1.90 with the arm64 simulator target, and the Linux test
host above. Start in a disposable copy of Cockpit under `.research` with
the frontend dependencies installed. Keep the generated Apple project
there. The runner generates a separate Xcode project with an XCUITest target.
It creates a private simulator and deletes that exact simulator on exit.

```sh
pnpm --filter @opensimgear/companion ios:init --ci
pnpm --filter @opensimgear/companion ui:build
(
  cd apps/companion/src-tauri
  SDKROOT="$(xcrun --sdk iphonesimulator --show-sdk-path)" CARGO_PROFILE_DEV_DEBUG=0 \
    cargo build --locked --target aarch64-apple-ios-sim \
      --features mobile-qualification,custom-protocol --lib
)
DOCKER_CONTEXT=colima node tests/companion-mobile/ios-simulator.mjs \
  --apple "$PWD/apps/companion/src-tauri/gen/apple" \
  --runtime com.apple.CoreSimulator.SimRuntime.iOS-18-5 \
  --container osg-1212 --vm-source /test/.research/cockpit \
  --vm-scratch /test/.research --service /test/.research/target/debug/osg-gateway-service
```

Use the container name and service path of the running Linux fixture. The
ordinary Tauri simulator build did not detect the installed SDK on the test
Mac. The separate test target links the simulator static library and uses
ad hoc signing for the simulator Keychain. Turning signing off prevented
protected storage from starting. No distribution or provisioning identity
is involved. Keep the test directory private. Xcode diagnostics may capture
an expired one-use pairing code or the temporary endpoint.

### iOS observation on 12 December 2026

On iOS 18.5 arm64, both the local preview and authenticated WSS XCUITests
passed. Initially, focusing the small pairing fields zoomed the WebView.
After pairing, the first hit region extended past the left edge and a press
did not reach the host. Touch form fields now render at 16 px. The test
checks the hit region's position and the actual profile readings.

Apply retired the prior session. After explicit Connect and Start the
profile received a neutral baseline and a press produced a button and an
axis value of 0.75. WSS loss, rotation and Home each withdrew the readings.
The test waited for host withdrawal while the app was still backgrounded.
The app retained pairing through a cold restart, opened its cache disarmed
and had no hit regions enabled offline. Revoking a newly active client
disarmed it. Forget returned to the pairing screen. The preview remained
disarmed on resume and restart. Physical iPhone and iPad input, provisioning,
network permissions, signed upgrades and real simulator outputs remain open.
