# Changelog — Mass USB Flasher (MUF)

All notable changes to this project are documented here. Releases follow
semantic-ish versioning (0.1.x while pre-1.0). Binaries are attached to
[GitHub Releases](https://github.com/u23jd9/mass-usb-flasher/releases); the
repository only keeps source, icons, CI, and documentation.

## [0.1.3] — 2026-12-15

Unified all project versions (main branch, remote documentation updates and
the unpublished macOS port) into a single 0.1.3 release line with clean
repository structure and release-hosted binaries.

### Windows: keep drives offline / protect GPT (default ON)

- Added a new persistent-in-session policy flag `keep_drives_offline`
  (**enabled by default** on all platforms; effective on Windows):
  - After flashing, auto-retry, cancel, or USB benchmark the drive is kept in
    Windows **Offline** state instead of being brought back online.
  - All volumes on the disk are forcefully dismounted
    (`FindFirstVolumeW` + `FSCTL_LOCK_VOLUME` + `FSCTL_DISMOUNT_VOLUME`).
  - Windows automatic mounting of new volumes is disabled while MUF runs via
    `mountvol /n` (wrapped in `AutomountGuard`; the previous
    `NoAutoMount` setting is restored on normal application exit). This
    prevents Windows Mount Manager from mounting Linux image partitions,
    assigning drive letters, and therefore from modifying or "repairing" GPT
    structures.
  - On Windows the utility no longer sends `IOCTL_DISK_UPDATE_PROPERTIES`
    after writing/erasing the partition table, avoiding a Windows partition
    rescan while the disk is intentionally offline.
  - Single-drive retry/rewrite no longer brings the drive online on its own;
    the common batch completion path applies the global policy.
- Added an explicit **Bring drives online** action
  (GUI button `🔌 Bring drives online`, TUI key **U**) for operators who
  intentionally want Windows to see/mount the drives again.
- Added GUI checkbox + tooltip and TUI status badge/help entry for the new
  policy. Disabling it restores the old behavior (drives returned online at
  batch end, Windows automount enabled).
- GUI quit button now closes the window via eframe instead of
  `std::process::exit`, so `AutomountGuard` reliably restores the original
  Windows automount preference.

### macOS universal port (merged from `feat(macos)`)

- Merged the macOS native port and UI/i18n overhaul into main:
  - New macOS device/engine layer: `diskutil list/info -plist external`,
    internal/disk0 safety filtering, raw character device `/dev/rdiskN`,
    `diskutil unmountDisk force` executed through `launchctl asuser` in the
    logged-in Aqua session, full cache sync via `F_FULLFSYNC` /
    `DKIOCSYNCHRONIZECACHE`.
  - Native elevation dialog via `osascript ... with administrator privileges`
    (SecurityAgent / Touch ID) inside the user's Aqua session; launcher hides
    its Dock icon.
  - Async native file dialogs (rfd) fixed on macOS; image selection no longer
    freezes the UI.
  - Per-drive benchmark cancel (cancelling one drive no longer aborts the
    sequential queue); elapsed time frozen when flashing completes.
  - Catppuccin theme + theme-aware accents/status plaques/sparklines, wrapping
    benchmark controls, two-row top bar, scrollable tables, clickable image
    library plaques, uniform tabs.
  - Full RU/EN localization and OS locale auto-detection (including macOS
    `AppleLocale`).
  - One **Universal 2** multi-architecture build (x86_64 + arm64) packaged as
    `Mass USB Flasher.app` plus universal `muf-tui` in a single
    `muf-macos-universal.zip` release archive.

### TUI refactor (`muf-tui`)

- Reorganized `src/bin/tui.rs` into a `TuiRuntime` structure owning the event
  loop, watcher, taskbar integration, window-title/taskbar throttling and the
  Windows automount guard; removed `#![allow(dead_code)]` and the leftover
  `V` verify stub.
- Split tick/draw/title/taskbar/key handling into focused methods; simplified
  file picker navigation and duplicated key handlers; added offline status
  indicator in the header and K/U hotkeys (documented in help).
- Fixed false `mountvol /e — automount enabled` log message on non-Windows
  platforms (Windows-only automount logic now reports meaningful state only on
  Windows).
- Small rendering cleanup in `src/ui.rs` (offline badge, help entries).

### Build, CI and release engineering

- Version bumped to **0.1.3** (Cargo package, Cargo.lock, macOS Info.plist).
- Fixed `build.rs`: the `winres` resource compilation is no longer gated by
  host `#[cfg(windows)]`, so cross-compiled Windows builds correctly embed the
  application icon and UAC `requireAdministrator` manifest.
- Reworked GitHub Actions:
  - builds and tests Linux x86_64, Windows x64, macOS Intel and Apple Silicon;
  - combines macOS binaries with `lipo` into one Universal 2 archive;
  - packs `muf-linux-x86_64.tar.gz` and `muf-windows-x86_64.zip`;
  - on `v*` tags publishes a GitHub Release with all archives plus
    `SHA256SUMS.txt`.
- Cleaned repository: removed tracked build artifacts (`dist/` binaries,
  `build.log`), added `/dist` and AppleDouble (`._*`) files to
  `.gitignore`; all binaries now live in GitHub Releases only.
- Expanded README (English and Russian) with mechanism descriptions
  (broadcast writer, Windows offline/GPT protection, macOS raw disk path,
  benchmark pipeline, release contents) and this detailed changelog.

## [0.1.2-beta] — 2026-11-08

- Added the USB drive **Benchmark & Stability Tester** tab:
  - MBR/primary GPT and backup GPT wipe (first/last 4 MB) with forced volume
    unmounting;
  - SplitMix64 pseudo-random non-compressible write pattern and bitwise
    read verification;
  - Avg/Min/Max/StdDev and Stability % metrics with live sparkline graphs;
  - Sequential (default) and Parallel queue modes;
  - Detailed thermal stress mode with controller reset detection, cool-down
    pauses and automatic resume;
  - per-drive benchmark controls and cancellation.
- GUI improvements: responsive autoscaling, image library sidebar, single-drive
  flashing from the device table, animated beacon mode for failed card readers,
  isolated failed-device auto-retry, log layout fix, asynchronous SHA-256.
- Docs: English README with Russian translation, platform stability notes,
  benchmark explanation and Linux udev race-condition fix (from benchmark
  hardening commits).

## [0.1.1] — 2026-10-26

- First public prebuilt binaries for Windows and Linux (TUI + GUI).
- Split single TUI into TUI and GUI binaries from one codebase.
- Linux support: `/sys/block` discovery, `O_SYNC` raw writes, `umount2`
  unmounting.
- Reset to Ready/Idle after batch, image catalog with work names and manifest
  import, async SHA-256, bilingual EN/RU UI, Windows taskbar integration,
  UAC manifest and offline-disk write bypass.

## [0.1.0] — 2026-10-20 (initial development snapshot)

- Initial Rust implementation: mass parallel USB writing via `bus_writer`,
  Windows raw disk access and Linux support, basic TUI.
