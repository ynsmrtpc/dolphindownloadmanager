# Dolphin Download Manager (DDM)

A fast, cross-platform download manager built in Rust, Tauri v2, React 19, and TypeScript. Designed for high-throughput segmented downloads, adaptive HLS/DASH media streams, scheduled queues, recursive site grabbing, and seamless browser integration on **macOS**, **Linux**, and **Windows**.

---

## Key Features

- **Dynamic Work-Stealing Segmentation**: Probes `Content-Length` and `Accept-Ranges`, splits files into concurrent byte-range segments (up to 32 connections), and dynamically steals the largest remaining unstarted tail when faster workers finish early. Gracefully falls back to single-stream download when range requests are unsupported.
- **Zero-Merge `pwrite` Positional I/O**: Workers write directly to their byte offsets inside a pre-allocated `.ddm.part` file using positional I/O (`pwrite` on Unix, `seek_write` on Windows) with atomic rename on completion—eliminating post-download merge pauses and extra disk copies.
- **Multi-Protocol & Streaming + FFmpeg**:
  - **HTTP / HTTPS** (`reqwest` + `rustls`), Basic/Digest auth, HTTP/HTTPS/SOCKS5 proxies, custom headers, cookies, referers, mirror failover, and live expired-URL refresh (`refresh_download_url`).
  - **FTP / FTPS** with `EPSV`/`PASV` support and `REST` byte-offset resume.
  - **HLS (`.m3u8`) & DASH (`.mpd`)** concurrent segment/track downloading with **FFmpeg** remuxing/merging into `.mp4` (and clean binary fallback when FFmpeg is absent).
- **Queues, Scheduler & Post-Actions**:
  - Named download queues (`Main Queue`, `Nightly Sync`, custom queues) with per-queue concurrency caps, bandwidth limits, ISO weekday + time-window scheduling (`start_time` / `stop_time` / `start_on_launch`), and periodic sync.
  - Global and per-task live token-bucket speed limiting, sliding-window speed/ETA tracking, MD5/SHA-1/SHA-256 checksum verification, duplicate filename policies (`auto_rename`, `overwrite`, `skip`, `prompt`), and post-completion actions (`open_file`, `open_folder`, `run_command`, `sleep_system`, `shutdown_system`, `exit_app`).
- **Batch Downloads & Site Grabber**:
  - Wildcard pattern expansion (e.g. `https://example.com/part_[001-050:1].zip`, `[a-z]`), `.txt` / IDM `.ef2` / `.json` import & export.
  - Recursive BFS HTML **Site Grabber** with depth control (`0–5`), same-domain / subdomain filtering, extension presets, regex exclusions, and directory structure preservation.
- **Browser Extension + Native Messaging Host**:
  - MV3 extension (`extensions/browser-extension`) for Chrome/Chromium/Brave/Edge and Firefox with automatic download interception, `Alt`/`Ctrl`/`Shift` bypass key, domain exclusions, right-click context menus, and a floating video/HLS/DASH media panel.
  - Communicates via `ddm-native-host` (`com.dolphin.downloadmanager` over 4-byte LE stdio -> Unix socket / Windows Named Pipe) with automatic fallback to the localhost HTTP bridge (`http://127.0.0.1:17420`).
- **Tauri v2 Desktop App & `ddm` CLI**:
  - Desktop UI (`apps/desktop`) with React 19, Tailwind CSS v4, Zustand, live multi-segment progress bar, throughput sparklines, Dark/Light themes, Turkish (`tr`) / English (`en`) localization, system tray, and clipboard URL monitoring.
  - Full-featured CLI (`ddm`) sharing the same SQLite WAL database and `ddm-core` engine.

---

## Workspace Architecture

```text
dolphindownloadmanager/
├── crates/
│   ├── ddm-core/          # Engine, work-stealing segmenter, positional I/O, HTTP/FTP/HLS/DASH, SQLite WAL, scheduler, grabber
│   ├── ddm-ipc/           # Shared IPC contract, 4-byte LE framing, Unix socket / Named Pipe server & client, HTTP bridge
│   ├── ddm-native-host/   # Browser Native Messaging stdio host & manifest installer (--install / --uninstall)
│   └── ddm-cli/           # Standalone `ddm` CLI binary
├── apps/
│   └── desktop/           # Tauri v2 desktop app (React 19 + Vite + Tailwind CSS v4 frontend & `src-tauri` backend)
├── extensions/
│   └── browser-extension/ # Chrome & Firefox MV3 browser extension + Bun build/test suite
└── scripts/               # Native Messaging installer helpers (macOS/Linux .sh & Windows .ps1)
```

---

## Prerequisites

Install the shared toolchain first:

- **Rust** (`1.80+`, tested with `1.100.1`): [rustup.rs](https://rustup.rs)
- **Bun** (`1.1+`): [bun.sh](https://bun.sh)
- **FFmpeg** (recommended for HLS/DASH `.mp4` muxing)

### OS-Specific Desktop (Tauri v2) Dependencies

- **macOS**:
  - Xcode Command Line Tools: `xcode-select --install`
  - FFmpeg: `brew install ffmpeg`
- **Linux (Debian / Ubuntu)**:
  ```bash
  sudo apt update
  sudo apt install -y build-essential pkg-config libssl-dev libgtk-3-dev \
    libwebkit2gtk-4.1-dev libayatana-appindicator3-dev librsvg2-dev ffmpeg
  ```
- **Windows**:
  - Visual Studio Build Tools (Desktop development with C++)
  - WebView2 Runtime (pre-installed on Windows 10/11)
  - FFmpeg (e.g. `winget install Gyan.FFmpeg`)

---

## Quickstart & Build

### 1. Build Frontend & Native Release Binaries

#### macOS / Linux

```bash
# 1. Build Desktop frontend assets
cd apps/desktop
bun install
bun run build
cd ../..

# 2. Build optimized release binaries (ddm CLI, ddm-native-host, ddm-desktop)
cargo build --release -p ddm-cli -p ddm-native-host -p ddm-desktop
```

Release binaries are written to:
- `target/release/ddm`
- `target/release/ddm-native-host`
- `target/release/ddm-desktop`

To launch the desktop app in development mode (Vite HMR + Tauri):
```bash
cd apps/desktop
cargo tauri dev
# Or build an OS installer bundle (.dmg/.app on macOS, .deb/.AppImage on Linux):
cargo tauri build
```

#### Windows (PowerShell)

```powershell
# 1. Build Desktop frontend assets
Set-Location apps\desktop
bun install
bun run build
Set-Location ..\..

# 2. Build optimized release binaries
cargo build --release -p ddm-cli -p ddm-native-host -p ddm-desktop
```

Release binaries are written to:
- `target\release\ddm.exe`
- `target\release\ddm-native-host.exe`
- `target\release\ddm-desktop.exe`

For an `.msi` / NSIS installer bundle:
```powershell
Set-Location apps\desktop
cargo tauri build
```

---

### 2. Using the `ddm` CLI

Run `target/release/ddm` (or install it with `cargo install --path crates/ddm-cli`):

```bash
# Probe URL metadata (filename, size, range support, protocol)
ddm probe https://releases.ubuntu.com/24.04/ubuntu-24.04.2-desktop-amd64.iso

# Download with 16 segments, 5 MB/s limit, and SHA-256 verification
ddm download -n 16 --limit 5120 --checksum sha256:<hex> -o ~/Downloads https://example.com/archive.tar.gz

# Download HLS stream (or inspect available qualities with --list)
ddm hls --list https://example.com/master.m3u8
ddm hls -q 1080p -o ~/Videos/stream.mp4 https://example.com/master.m3u8

# Batch download from wildcard pattern or .txt / .ef2 file
ddm batch "https://example.com/files/part_[001-010].zip" -o ~/Downloads

# Crawl a site for matching assets
ddm grab https://example.com/docs/ --depth 2 --ext pdf,zip --download

# Inspect saved tasks or active status
ddm list
ddm status
```

---

### 3. Build & Load the Browser Extension

Build both Chrome and Firefox MV3 bundles:

```bash
cd extensions/browser-extension
bun install
bun run build
```

This generates:
- `extensions/browser-extension/dist/chrome/`
- `extensions/browser-extension/dist/firefox/`

#### Load Unpacked Extension
- **Chrome / Chromium / Brave / Edge**:
  1. Open `chrome://extensions` (or `edge://extensions`, `brave://extensions`).
  2. Enable **Developer mode**.
  3. Click **Load unpacked** and select `extensions/browser-extension/dist/chrome`.
  4. Copy the generated Extension ID if you want to restrict the Native Messaging manifest (`--chrome-id`).
- **Firefox**:
  1. Open `about:debugging#/runtime/this-firefox`.
  2. Click **Load Temporary Add-on...** and select `extensions/browser-extension/dist/firefox/manifest.json`.

---

### 4. Install the Native Messaging Host

Installing the Native Messaging manifest registers `com.dolphin.downloadmanager` with your installed browsers so the extension can communicate directly with DDM over stdio -> local IPC socket (falling back automatically to `http://127.0.0.1:17420` whenever the Desktop app is running).

#### macOS / Linux

```bash
# Using the release binary directly:
./target/release/ddm-native-host --install
# Or target specific browsers / extension IDs:
./target/release/ddm-native-host --install --browser chrome,firefox --chrome-id <EXT_ID>

# Or use the helper script (auto-builds release binary if needed):
./scripts/install-native-host.sh
```

To uninstall:
```bash
./target/release/ddm-native-host --uninstall
```

#### Windows (PowerShell)

```powershell
# Using the release binary directly (writes manifests + HKCU registry keys):
.\target\release\ddm-native-host.exe --install
# Or with an explicit Chrome/Edge extension ID:
.\target\release\ddm-native-host.exe --install --browser chrome,edge,firefox --chrome-id <EXT_ID>

# Or use the helper script:
.\scripts\install-native-host.ps1
```

To uninstall:
```powershell
.\target\release\ddm-native-host.exe --uninstall
```

---

## Verification & Testing

```bash
# Run all Rust unit & integration tests across the workspace
cargo test --workspace

# Run Clippy static analysis with warnings denied
cargo clippy --workspace --all-targets -- -D warnings

# Type-check & build the Desktop frontend
cd apps/desktop && bun run build

# Run browser extension unit tests & build Chrome/Firefox bundles
cd extensions/browser-extension && bun test && bun run build
```

## License

MIT
