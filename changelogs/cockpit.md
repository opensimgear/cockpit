# Cockpit changelog

## 0.1.1-alpha - 2026-11-30

### Added
- None.

### Modified
- Desktop and gateway development builds now keep their database beside the executable in the build folder.

### Fixed
- The Windows portable ZIP now creates `cockpit.sqlite3` beside `osg-cockpit.exe`. Extract the entire ZIP into a writable folder and keep the included `cockpit.portable` marker. A fresh extraction starts with zero saved games and only the built-in Default profile. Existing installed data stays in its original location.
- Connecting to the gateway and loading the first workspace and profile snapshots no longer trigger red startup alerts. Connection failures still appear.
- The sidebar now displays the packaged Cockpit version, including its prerelease suffix.

## 0.1.0-alpha - 2026-11-29

### Added
- This first cross-platform Cockpit alpha includes a Windows x64 installer and portable ZIP, a Linux x64 AppImage and Debian package, and separate macOS disk images for Apple Silicon and Intel. Windows builds are unsigned. macOS builds are ad-hoc signed and unnotarized.
- Build a rig in Profiles by connecting controller inputs, companion panels, game commands and telemetry. Apply a saved revision to activate it, then use Stop to release it.
- Enable local MCP access from Settings to inspect a running Cockpit or prepare configuration changes with a scoped credential.

### Modified
- Cockpit stores settings and profiles in SQLite and provides snapshot backup and restore in Settings. Start this alpha with a fresh database when moving from an older development build.

### Fixed
- Concurrent activity writes now preserve a retryable error when SQLite is busy. Activity history and its search index are checked together under contention.
