# Mass USB Flasher (MUF) ⚡

A high-performance, lightweight cross-platform utility written in **Rust** for concurrent raw disk flashing and hardware stress-testing / benchmarking of USB flash drives (`.img`, `.iso`, `.raw`).

**English** • [Русская версия](README.ru.md) • [Changelog](CHANGELOG.md)

---

Designed for commercial and industrial deployment workflows: replicating batches of USB drives (5+ devices simultaneously) with guaranteed integrity, blazing-fast speeds, built-in drive health/thermal diagnostics, and an intuitive UI.

**Current version: 0.1.3** — all prebuilt binaries are published as assets on [GitHub Releases](https://github.com/u23jd9/mass-usb-flasher/releases); the repository contains source only (no build junk).

---

## 🚀 Features & Highlights

* **Dual Interface from a Single Codebase:**
  * **GUI (`muf-gui`):** Modern graphical interface built with `eframe`/`egui`. Standalone native application with HiDPI adaptive scaling, Dark/Light/Catppuccin themes, and responsive layout.
  * **TUI (`muf-tui`):** Fast terminal dashboard built with `ratatui`.
* **Parallel Broadcast Writing without Disk Bottlenecks:**
  Powered by System76's lock-free `bus_writer`. The source image is read once into an 8 MB buffer and broadcast concurrently to every opened flash drive.
* **Windows Drive Protection (default ON in 0.1.3):**
  * After flashing or benchmarking, drives stay **Offline** and unmounted, and Windows automatic mounting is temporarily disabled (`AutomountGuard` → `mountvol /n`, restored on exit). Windows cannot mount Linux image partitions or modify/“repair” GPT structures.
  * Solves `ACCESS_DENIED` on live drives by dismounting all hidden/EFI volumes (`FindFirstVolumeW` + `FSCTL_LOCK_VOLUME` / `FSCTL_DISMOUNT_VOLUME`) and taking disks offline via `IOCTL_DISK_SET_DISK_ATTRIBUTES`.
  * Explicit **Bring drives online** action in GUI/TUI when you intentionally want Windows to see the drives again.
  * Maximum I/O throughput with `FILE_FLAG_NO_BUFFERING` (without slow `WRITE_THROUGH`).
  * Native Windows Taskbar progress integration via COM `ITaskbarList3`.
  * Embedded UAC manifest requesting Administrator privileges automatically (including cross-compiled builds).
* **⚡ Built-in Hardware Stress Benchmark & Stability Tester:**
  A dedicated tab to weed out counterfeit, slow, or thermally unstable flash drives before mass production:
  * **Partition Table Wipe (MBR/GPT):** wipes first and last 4 MB of each drive (MBR, primary and backup GPT headers) and releases OS volume locks.
  * **Sequential Write & Read Tests:** deterministic pseudo-random non-compressible blocks (SplitMix64) to defeat controller compression, with bitwise verification on read.
  * **Real-time Stability Metrics & Sparklines:** Avg, Min, Max, standard deviation (StdDev), Stability %, live polyline graph.
  * **Queue Scheduling:** **Sequential** (default, safer for USB hubs/power rails) or **Parallel**.
  * **Detailed Thermal Diagnostics:** detects controller resets/dropouts, pads cooling pauses, resumes automatically without false failures; per-drive cancellation.
* **First-class Linux Support:**
  * Device discovery and hotplug via `/sys/block` and `sysfs`; removable + USB checks.
  * Raw synchronous writes via `O_SYNC` to `/dev/sdX`, clean partition unmounting with `umount2`, `BLKRRPART` re-read and retry logic to avoid `systemd-udevd` races.
* **Native macOS Support (Universal 2):**
  * External USB disk discovery via `diskutil list/info -plist external`; internal disk / `disk0` hard-excluded.
  * Raw unbuffered character device `/dev/rdiskN` for full hardware throughput; `diskutil unmountDisk force` via `launchctl asuser` in the logged-in Aqua session; cache flush with `F_FULLFSYNC` / `DKIOCSYNCHRONIZECACHE`.
  * Native SecurityAgent/Touch ID elevation (`osascript ... with administrator privileges`).
  * Single **x86_64 + arm64 Universal 2** binary in `Mass USB Flasher.app` plus universal `muf-tui`.
* **One-Click Batch Reset (Ready / Idle):**
  Instantly prepare for the next batch with GUI button `[ 🔄 Ready for Next Batch ]` or TUI key `[R] / [Enter]` without restarting.
* **Image Catalog & Background SHA-256:**
  * Image library (`%USERPROFILE%\.muf\catalog.json` / `~/.muf/catalog.json`) with custom work names.
  * Batch folder import via `.muf-images.json` metadata manifests.
  * Non-blocking background SHA-256 calculation with live progress/throughput.
* **Bilingual UI:**
  Instant toggle between **English** and **Russian** (`L` key / 🌐 button); initial language follows OS locale (including macOS `AppleLocale`).

---

## 🔧 How the Key Mechanisms Work

### Parallel raw writer

1. The image file is opened once and wrapped in an 8 MB `BufReader`.
2. Each target drive is prepared separately: volumes are unmounted, page/OS locks are released, and on Windows the disk is switched **Offline**.
3. `bus_writer` reads each chunk once and fans it out without locks or per-drive read amplification to all target file descriptors simultaneously.
4. Progress events are throttled to one per 512 KB per device to keep the UI responsive; failures are isolated per drive (with auto-retry and a “beacon” LED mode for failed readers).

### Windows: write access and keep-offline / GPT protection

Windows blocks raw writes to disks that have mounted volumes, and after a Linux image is flashed Windows would normally mount recognized partitions and may write metadata or rescan/reinitialize the GPT.

MUF handles this in layers:

* **Volume release:** `FindFirstVolumeW` enumerates every volume (including hidden/EFI), `IOCTL_STORAGE_GET_DEVICE_NUMBER` matches it to the target disk, then `FSCTL_LOCK_VOLUME` / `FSCTL_DISMOUNT_VOLUME` are attempted with retries.
* **Offline bypass:** `IOCTL_DISK_SET_DISK_ATTRIBUTES` with `DISK_ATTRIBUTE_OFFLINE` (`Persist = false`) takes the disk offline so `\\.\PhysicalDriveN` can be opened for raw `FILE_FLAG_NO_BUFFERING` writes.
* **Keep offline (default `ON`):** `keep_drives_offline` leaves each drive offline and all volumes unmounted after flashing/benchmarking/cancelling. `IOCTL_DISK_UPDATE_PROPERTIES` is not sent on Windows, so the OS does not rescan the partition table.
* **Automount guard:** while MUF runs with the option enabled, `mountvol /n` disables automatic mounting of new basic volumes; the previous `NoAutoMount` registry state is read and restored on normal exit. This prevents Windows from mounting partitions of a freshly flashed Linux image and touching its GPT/filesystem metadata.
* **Explicit opt-out:** uncheck the GUI checkbox (or press `K` in TUI) to return to old behaviour (drives online after batch, automount enabled). Use **Bring drives online** / TUI `U` to return the current drives online without changing the preference.

### macOS raw disk path

* Only external disks from `diskutil list -plist external` are considered; `Internal`/APFS system disks and `disk0` are never eligible.
* All I/O uses the raw character device `/dev/rdiskN` (unbuffered DMA) rather than the buffered block device `/dev/diskN`.
* Before opening, `diskutil unmountDisk force /dev/diskN` is executed through `launchctl asuser <console_uid>` when root, because a root process launched from SecurityAgent otherwise lacks the user's DiskArbitration session. Flushes use `F_FULLFSYNC` plus `DKIOCSYNCHRONIZECACHE`.
* Elevation uses the native macOS administrator dialog; the non-elevated launcher hides its Dock icon and re-executes the app inside the user's Aqua session.

### Benchmark pipeline

1. **Wipe (MBR + GPT):** zero first 4 MB (MBR/protective MBR/primary GPT) and last 4 MB (backup GPT) after unmount/offline.
2. **Sequential write:** writes SplitMix64 pseudo-random blocks in 1 MB chunks (1 GB default sample size, 256 MB–Full Disk selectable); samples speed every 250 ms.
3. **Buffer flush + settle:** flushes controller caches and pauses 1.5 s to stabilize power rails.
4. **Sequential read + verification:** reads back at full speed and compares every 64-bit word against the regenerated SplitMix64 sequence to detect bit flips/counterfeit capacity.
5. **Verdict:** computes Avg/Min/Max, StdDev and Stability %, plus thermal/controller reset counters in Detailed mode.

---

## 📦 Releases & Binaries

All binaries are attached to [GitHub Releases](https://github.com/u23jd9/mass-usb-flasher/releases) (not committed to the repo). Version **v0.1.3** assets:

| Release asset | Platform | Contents |
|---|---|---|
| `muf-linux-x86_64.tar.gz` | Linux x86_64 | `muf-gui`, `muf-tui` (requires Wayland/X11 + xkbcommon system runtime libraries) |
| `muf-windows-x86_64.zip` | Windows x64 | `muf-gui.exe` (embedded icon + UAC manifest), `muf-tui.exe` |
| `muf-macos-universal.zip` | macOS (Intel + Apple Silicon) | `Mass USB Flasher.app` (Universal 2 GUI bundle), universal `muf-tui` |
| `SHA256SUMS.txt` | — | Checksums of all release assets |

> [!NOTE]
> **Platform validation:** Linux is the primary runtime-validated platform. Windows and macOS builds are produced by the CI matrix; hardware-specific verification (especially USB controllers and Secure Boot/Gatekeeper prompts) is recommended on target machines. See [CHANGELOG.md](CHANGELOG.md) for what changed in 0.1.3.

---

## 🛠 Building from Source

Requires the **Rust** toolchain (1.80+).

```bash
# Clone the repository
git clone https://github.com/u23jd9/mass-usb-flasher.git
cd mass-usb-flasher

# Linux: install runtime/build libs once (Ubuntu/Debian)
sudo apt-get install -y libwayland-dev libx11-dev libxkbcommon-dev

# Build both TUI and GUI in release mode
cargo build --release
```

Binaries appear in `target/release/`: `muf-gui` and `muf-tui` (`.exe` on Windows).

* **Windows cross-compilation from Linux:** `cargo build --release --target x86_64-pc-windows-gnu` (needs MinGW `windres` for the icon/UAC resource); official Windows releases are built on MSVC in CI.
* **macOS universal build:** build `x86_64-apple-darwin` and `aarch64-apple-darwin`, then `lipo -create` them; CI (`.github/workflows/ci.yml`) does this automatically and publishes the release archive on `v*` tags.

### Command-line flags

| Flag | Description |
|---|---|
| `--image <path>` / `-i <path>` | Load an image at startup |
| `--target <n>` / `-t <n>` | Set target drive count (autotarget disabled for this value) |

---

## ⌨ Hotkeys (TUI)

| Key | Action |
|---|---|
| `I` | Open Image Catalog |
| `S` | Start concurrent flashing (when Ready) |
| `R` / `Enter` | Reset status to Ready / Waiting for next batch |
| `+ / -` | Adjust Target drive count |
| `K` | Toggle “Keep drives offline” (Windows GPT/automount protection) |
| `U` | Bring drives online explicitly |
| `L` | Toggle language (English / Russian) |
| `H` | Help overlay |
| `Q` / `Ctrl+C` | Quit |

---

## 📄 License & Author

Crafted by: **Telegram: [@delyoself](https://t.me/delyoself)**  
License: MIT / Apache-2.0
