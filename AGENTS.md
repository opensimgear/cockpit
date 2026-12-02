# Cockpit repository guidance

## Current desktop release scope

ESP32 companions and Raspberry Pi Pico (Pico Debug/RP2040) are deferred for now. Do not start board-specific development, firmware builds, flashing, or qualification for either target, and do not treat either target as a desktop release gate unless the maintainer explicitly brings it back into scope. Preserve the existing implementation and documentation for later use. Keep shared desktop, browser, native, and host-side regression checks enabled.

## Local verification during development

Run every test suite affected by your change locally before handing it off. Do not wait for, trigger, or rely on GitHub Actions for routine development verification while the release pipelines are paused. Do not run unrelated suites or the full repository matrix by default.

1. Review the diff against the intended integration base, including local uncommitted changes. Use `pnpm exec nx show projects --affected --base=origin/main` to identify affected projects and reverse dependencies (substitute the actual base when it differs). Omit `--head` while testing a working tree so local edits are included. For a committed revision, give Nx both the intended base and head. Check the diff as well rather than assuming Nx sees every native or integration dependency.
2. Run `pnpm test:affected --base=origin/main` for the affected Nx checks, tests, and builds. For native changes, use `pnpm exec nx show projects --affected --withTarget=native --base=origin/main` to identify the native areas, then run the corresponding Cargo suites, integration fixtures, and coverage checks directly using the repository's existing commands. Include affected dependents and contracts, but leave unrelated platforms and suites alone.
3. Run platform-specific checks on the relevant local host: Windows for Windows-specific behavior, macOS for Mac behavior, and Linux or WSL2 for portable Linux tests. WSL2 does not substitute for native Linux hardware qualification. For UI behavior, use the relevant local browser or native fixture. Do not start ESP32 or Pico tests under the current deferral.
4. Add or update a focused regression test when behavior changes. In your handoff, record the exact commands, platform, results, and any affected checks you could not run. For documentation-only changes, review the diff and relevant links instead of running unrelated application tests.
