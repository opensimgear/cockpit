# Nx CI and daily native checks

## Local development

Use `pnpm test:affected` to run affected portable checks, tests with coverage,
and builds. It includes local staged, unstaged, and untracked changes when no
explicit head is supplied. Use `pnpm test:all` for all portable targets, or
`pnpm nx run profiles-fe:test` for the Profiles frontend. `pnpm test:graph`
shows the selected tasks; `pnpm nx graph` shows all projects.

The existing pnpm packages and Rust crates are separate Nx projects. Portable
Cockpit tests are grouped into profiles, devices, games, widgets, companions,
and shell projects. The local plugin records their source and fixture inputs,
including source read by the Svelte/VM test harnesses. Changes to shared helpers
select their consumers. A test that renders several sections can consequently
be affected by more than one feature. File tests run serially within each group
to keep the geometry performance assertions reliable while Nx runs groups in
parallel.

### Mounted desktop and companion tests

Run `pnpm test:mounted` for the `cockpit-ui:test` target. Use Node 24 and install the
workspace with `pnpm install --frozen-lockfile`. By default Playwright launches
the installed Google Chrome in headless mode. To use the Chromium build supplied
by Playwright instead, run these commands from the repository root.

```sh
pnpm exec playwright install chromium
OSG_BROWSER_CHANNEL=chromium pnpm test:mounted
```

The runner starts and closes its own loopback Vite server. Each test gets a
fresh browser context. Native commands, preferences and device observations
use local fixtures. There is no need to run an instance of Cockpit or attach
devices. The target runs without Nx result caching so a change of browser is
tested on the current machine.

Use a focused run during development, for example
`node --test tests/ui/mounted/port-combobox.mjs`. For a new interaction,
import the case in `tests/ui/mounted/suite.test.mjs`. Set up public inputs
and drive the control through a pointer, keyboard, navigation or lifecycle
event. Check what the user sees, payloads leaving the component, and effects
that must be absent. Keep source inspection for separate architecture checks
such as dependencies in a production bundle. The mounted runner does not
rewrite Svelte source or expose component-local methods.

Node coverage reports describe only the source modules selected by each
command. Chrome-run Svelte interactions have their own pass and failure
results. To collect representative reports locally, run `pnpm games:coverage`,
`pnpm profiles:coverage`, `pnpm profile-canvas:coverage` and
`pnpm exec nx run profiles-fe:test`. The latter also checks wire routing and
layout. Preserve a single instance of each measured module when a fixture
combines native TypeScript imports with a VM loader, since Node merges both
instances by source path.

### Native checks by affected area

List native projects with
`pnpm exec nx show projects --affected --withTarget=native --base=origin/main`.
Choose the corresponding local commands for the current host and release scope.
The shared Cargo graph and HID report projects have their own targets,
`pnpm exec nx run native-cargo-projects:native` and
`pnpm exec nx run native-hid-report:native`. Rust coverage requires the
`llvm-tools-preview` component for the toolchain pinned in `rust-toolchain.toml`.
For the DCS-BIOS and integration areas, the native scripts are
`python3 scripts/dcs-bios-coverage.py` and `python3 scripts/integration-coverage.py`.
Both may run a broad host suite. Check the current release scope in
[AGENTS.md](../AGENTS.md) before choosing tests.

The mobile shell requires an Android or iOS target. To type-check the
shell and its Rust tests on an Apple Silicon Mac with Xcode and the
simulator target installed, run
`cargo check --locked --tests --target aarch64-apple-ios-sim --manifest-path apps/companion/src-tauri/Cargo.toml`.
To run them without booting a simulator, choose an installed iPhone simulator
from `xcrun simctl list devices available` and set `IOS_SIMULATOR_UDID` to its UDID.
With Xcode versions that support standalone simulator processes, run

```sh
CARGO_BUILD_TARGET=aarch64-apple-ios-sim \
CARGO_TARGET_AARCH64_APPLE_IOS_SIM_RUNNER="xcrun simctl spawn --standalone $IOS_SIMULATOR_UDID" \
pnpm exec nx run native-mobile:native
```

`pnpm native:affected` invokes the selected native targets locally. A running development
Cockpit with CDP enabled is required for `pnpm nx run native-host:native-smoke`
and `pnpm nx run native-host:native-ui`. These targets always execute and never
reuse cached results. Set `OSG_PLAYWRIGHT_MODULE` to an installed Playwright
package when it is not resolvable from the repository.

## Push and pull request gate

`ci.yml` is the fast required-check workflow. It resolves the last successful `ci.yml` run on `main` as the baseline for pushes, or uses the pull request base SHA. The first run and manual dispatch run every project. Subsequent runs invoke `nx affected --target=check,test,build` between that baseline and the current commit. Project test targets own their coverage thresholds so CI does not run a second coverage-only target.

The baseline is selected from successful GitHub Actions workflow runs, not from an expiring Actions cache. If the API lookup fails, CI falls back to a full run. The workflow uses full Git history because Nx needs the baseline commit to calculate affected projects.

When `NX_CLOUD_ACCESS_TOKEN` is configured as a repository or organization Actions secret, Nx uses Nx Cloud for shared task results. Without it, `NX_NO_CLOUD` is true and Nx still uses its local task cache. Do not set `NX_SKIP_NX_CACHE` in CI; that would disable both local and remote caching.

The committed `nxCloudId` identifies the created workspace. Finish linking
`opensimgear/cockpit` in Nx Cloud after these files are pushed, then create a
workspace-scoped CI access token and save it as the `NX_CLOUD_ACCESS_TOKEN`
Actions secret. Keep credentials out of source control. Use `pnpm nx login`
for a developer's personal authentication.

## Daily native and integration gate

`daily.yml` runs at 02:17 UTC and can also be started manually. It finds the most recent successful `daily.yml` run on `main`. If that run has the current commit SHA, the workflow skips native testing and its aggregate gate accepts the idle run. If there is no successful previous daily run, the selection is full. Otherwise Nx calculates native projects affected since that run's SHA. A failed or cancelled selected workflow fails the aggregate gate, so a later daily run retries from the last successful daily SHA.

The native marker projects are `native-host`, `native-controllers`, `native-profiles`, `native-persistence`, `native-mapping`, `native-logic`, `native-mobile`, `native-esp32`, and `native-windows-package`. Their `native` targets are the selection contract: give each target the inputs that can affect its platform tests, then make it run the corresponding integration suite. Native targets must not be cached. The marker projects are separate from frontend projects so ordinary UI changes do not schedule every native platform job.

The daily workflow calls `ci-native.yml` for host integration, controllers, profiles, persistence, mapping, and logic tests. It calls the companion mobile and Windows package workflows only when their marker projects are affected. Those workflows retain their platform setup and test/build commands. The ESP32 caller and its reusable jobs remain disabled while qualification is deferred; selecting its marker does not re-enable board qualification. Pico has no separate board workflow. The aggregate gate permits the expected skipped ESP32 run, while still failing if that workflow reports a failure or cancellation.

The scheduled workflow checks out and tests the event SHA. It updates its effective baseline only through a successful run, including the final aggregate gate. Failures, cancellations, API lookup failures, and skipped selected jobs therefore do not advance the daily baseline.

## Release workflows

To stage an unsigned Windows candidate locally from a clean checkout, install the locked dependencies with `pnpm install --frozen-lockfile`, then run these commands on native Windows:

```powershell
node ./node_modules/@tauri-apps/cli/tauri.js build --bundles nsis --no-sign --ci -- --locked
./scripts/package-windows-release.ps1
```

Calling Tauri directly preserves the `--` that passes `--locked` to Cargo. Staging creates an installer and portable archive without running the installer, signing, or publishing.

When GitHub Actions is enabled again, `component-release.yml` is tag-triggered for `cockpit-v*` and `mobile-companion-v*`. The `esp32-companion-v*` trigger is paused while ESP32 is deferred. This workflow owns version validation, release packaging, publishing, and announcement; daily CI does not call it.
