<div align="center">

<img src="assets/brand/app-icon-1024.png" alt="Dolphin Download Manager logo" width="128" height="128">

# Dolphin Download Manager

**A fast, open-source, cross-platform download manager and download accelerator, written in Rust.**

Segmented multi-connection downloads · HLS / DASH video capture · Subtitles · Scheduler · Browser extension · CLI

[![Latest release](https://img.shields.io/github/v/release/ynsmrtpc/dolphindownloadmanager?style=flat-square&color=0e7490)](https://github.com/ynsmrtpc/dolphindownloadmanager/releases/latest)
[![Downloads](https://img.shields.io/github/downloads/ynsmrtpc/dolphindownloadmanager/total?style=flat-square&color=0e7490)](https://github.com/ynsmrtpc/dolphindownloadmanager/releases)
[![Release build](https://img.shields.io/github/actions/workflow/status/ynsmrtpc/dolphindownloadmanager/release.yml?style=flat-square&label=build)](https://github.com/ynsmrtpc/dolphindownloadmanager/actions/workflows/release.yml)
[![License: MIT](https://img.shields.io/badge/license-MIT-blue?style=flat-square)](#license)
<br>
![Windows](https://img.shields.io/badge/Windows-0078D6?style=flat-square&logo=windows&logoColor=white)
![macOS](https://img.shields.io/badge/macOS-000000?style=flat-square&logo=apple&logoColor=white)
![Linux](https://img.shields.io/badge/Linux-FCC624?style=flat-square&logo=linux&logoColor=black)
![Rust](https://img.shields.io/badge/Rust-000000?style=flat-square&logo=rust&logoColor=white)
![Tauri](https://img.shields.io/badge/Tauri_v2-24C8DB?style=flat-square&logo=tauri&logoColor=white)
![React](https://img.shields.io/badge/React_19-20232A?style=flat-square&logo=react&logoColor=61DAFB)

**English** · [Türkçe](README.tr.md)

[Download](#download) · [Features](#features) · [Browser extension](#browser-extension) · [CLI](#command-line-ddm) · [Build from source](#build-from-source)

</div>

---

## What is Dolphin?

Dolphin Download Manager (DDM) is a free, open-source alternative to closed download managers such as Internet Download Manager (IDM). It runs natively on **Windows, macOS and Linux**.

It splits each file into up to **32 parallel connections**, writes every piece straight to its final position on disk, and resumes where it left off after a crash or a dropped connection. The browser extension catches downloads and **streaming videos (HLS `.m3u8`, DASH `.mpd`, YouTube)** with their subtitles, and FFmpeg merges them into a single `.mp4`.

The engine is a Rust library (`ddm-core`). The desktop app, the `ddm` command-line tool and the browser bridge all use it, and they share one download database.

## Download

Get the installer for your system from the **[latest release](https://github.com/ynsmrtpc/dolphindownloadmanager/releases/latest)**:

| Platform | File |
|---|---|
| **Windows** 10 / 11 (x64) | `Dolphin.Download.Manager_x.y.z_x64-setup.exe` or `_x64_en-US.msi` |
| **macOS** (Apple Silicon) | `Dolphin.Download.Manager_x.y.z_aarch64.dmg` |
| **Linux** (x64) | `.AppImage` (any distribution) or `.deb` (Debian / Ubuntu) |
| **Browser extension** | `dolphin-browser-extension-chrome.zip` / `-firefox.zip` |
| **CLI + native host** | `ddm-cli-host-<target>.tar.gz` / `.zip` |

> **Tip:** Install [FFmpeg](https://ffmpeg.org/download.html) to merge HLS / DASH videos and embed subtitles into `.mp4`. Without it, Dolphin still saves the raw stream.
> Windows: `winget install Gyan.FFmpeg` · macOS: `brew install ffmpeg` · Linux: `sudo apt install ffmpeg`

After installing, open **Settings → Browser Integration** and click **Install Native Host**. That one click connects the browser extension to the app ([details](#browser-extension)).

## Features

### Speed
- **Segmented, multi-connection downloads.** Up to 32 connections per file. Fast connections take over the remaining work of slow ones (work-stealing), so a download never waits on its slowest part.
- **No merge step at the end.** Each connection writes directly into a pre-allocated file at its own byte offset (`pwrite` / `seek_write`). A large file is ready as soon as the last byte arrives.
- **Pause and resume.** Downloads continue after a restart, a crash or a dropped connection. If a link expires, use **Refresh Download Address** to give it a fresh URL; the download carries on from where it stopped.
- **Speed limits.** Set a global limit, or one per queue or per download, and change it while downloads run.

### Video and streaming
- **HLS (`.m3u8`) and DASH (`.mpd`)** streams, with quality selection, separate audio tracks and multi-language audio.
- **YouTube and other sites through [yt-dlp](https://github.com/yt-dlp/yt-dlp)**, when it is installed.
- **Automatic subtitle capture** (VTT, SRT, HLS subtitle tracks and on-page captions). Subtitles are saved next to the video and embedded into the `.mp4` with FFmpeg.
- Keeps the page's `Referer` / `Origin` for protected players and embedded iframes.

### Organising downloads
- **Queues and scheduler.** Create named queues, each with its own number of simultaneous downloads, speed limit, days of the week and start/stop times.
- **When finished:** open the file, open the folder, run a command, put the computer to sleep, shut it down or quit the app.
- **Batch downloads** from patterns such as `https://example.com/part_[001-050].zip` or `[a-z]`. Import and export lists as `.txt`, `.json` or IDM `.ef2`.
- **Site Grabber.** Crawls a website up to 5 levels deep and collects files by extension (for example all PDFs or ZIPs). Filters by domain and regex, and keeps the folder structure.
- **Integrity and duplicates.** Verifies MD5, SHA-1 or SHA-256 checksums. For existing file names, choose auto-rename, overwrite, skip or ask.

### Connections and protocols
- **HTTP / HTTPS** (rustls), **FTP / FTPS** (with resume)
- HTTP, HTTPS and **SOCKS5 proxies**; Basic and Digest authentication
- Custom headers, cookies, user agent and referer; mirror failover

### Desktop app
- Native app built with Tauri v2: small download, low memory use
- Light and dark themes; separate progress and file-info windows
- **English and Turkish** interface
- System tray icon and clipboard link detection

## Browser extension

The Manifest V3 extension works with **Chrome, Edge, Brave, Chromium and Firefox**.

- Sends browser downloads to Dolphin automatically. Hold `Alt`, `Ctrl` or `Shift` to let the browser download a file itself.
- A floating panel on video pages lists the detected streams, qualities and subtitles.
- Right-click menu: *Download with Dolphin* and *Download all links with Dolphin*. Per-site exclusion list.

**Setup**

1. Download `dolphin-browser-extension-chrome.zip` (or `-firefox.zip`) from the release and unzip it.
2. **Chrome / Edge / Brave:** open `chrome://extensions`, turn on **Developer mode**, click **Load unpacked** and pick the folder.
   **Firefox:** open `about:debugging#/runtime/this-firefox` and click **Load Temporary Add-on**.
3. In Dolphin, open **Settings → Browser Integration** and click **Install Native Host**. The **Show Extension Folder** button there opens the extension files that ship with the app.

The extension talks to the app through native messaging (`com.dolphin.downloadmanager`). If that is unavailable, it falls back to a local bridge at `http://127.0.0.1:17420`, which only listens on your own machine.

<details>
<summary>Installing the native host by hand</summary>

```bash
# macOS / Linux
./ddm-native-host --install
./ddm-native-host --install --browser chrome,firefox --chrome-id <EXTENSION_ID>
./ddm-native-host --uninstall
```

```powershell
# Windows (writes the manifest and HKCU registry keys)
.\ddm-native-host.exe --install
.\ddm-native-host.exe --install --browser chrome,edge,firefox --chrome-id <EXTENSION_ID>
.\ddm-native-host.exe --uninstall
```

Helper scripts: `scripts/install-native-host.sh` and `scripts/install-native-host.ps1`.
</details>

## Command line (`ddm`)

The CLI uses the same engine and the same download list as the desktop app. It suits servers, scripts and automation.

```bash
# Show file name, size, resume support and protocol
ddm probe https://example.com/big-file.iso

# 16 connections, 5 MB/s limit, verify SHA-256
ddm download -n 16 --limit 5120 --checksum sha256:<hex> -o ~/Downloads https://example.com/archive.tar.gz

# List the qualities of an HLS stream, then download 1080p
ddm hls --list https://example.com/master.m3u8
ddm hls -q 1080p -o ~/Videos/stream.mp4 https://example.com/master.m3u8

# Batch download from a pattern or a .txt / .ef2 list
ddm batch "https://example.com/files/part_[001-010].zip" -o ~/Downloads

# Collect every PDF and ZIP from a site, 2 levels deep
ddm grab https://example.com/docs/ --depth 2 --ext pdf,zip --download

# Saved downloads and current activity
ddm list
ddm status
```

Run `ddm help` for every option.

## Build from source

**Requirements:** [Rust](https://rustup.rs) 1.80+, [Bun](https://bun.sh) 1.1+, FFmpeg (recommended), plus the Tauri v2 system packages for your OS:

- **Windows:** Visual Studio Build Tools (*Desktop development with C++*) and WebView2 (included in Windows 10/11)
- **macOS:** `xcode-select --install`
- **Debian / Ubuntu:**
  ```bash
  sudo apt install -y build-essential pkg-config libssl-dev libgtk-3-dev \
    libwebkit2gtk-4.1-dev libayatana-appindicator3-dev librsvg2-dev ffmpeg
  ```

```bash
git clone https://github.com/ynsmrtpc/dolphindownloadmanager.git
cd dolphindownloadmanager

# Development mode (hot reload)
cd apps/desktop && bun install && bunx tauri dev
```

<details>
<summary>Release binaries and installers</summary>

```bash
# 1. Browser extension and desktop interface (both are bundled into the app)
(cd extensions/browser-extension && bun install && bun run build)
(cd apps/desktop && bun install && bun run build)

# 2. CLI, native host and desktop binaries -> target/release/
cargo build --release -p ddm-cli -p ddm-native-host -p ddm-desktop

# 3. Installer for the current OS (.msi/.exe, .dmg/.app, .AppImage/.deb)
cd apps/desktop && bunx tauri build
```

On macOS, `./scripts/build-release.sh` produces the complete package (`.app`, `.dmg`, extension, CLI and setup helper) in `dist-release/`.

Pushing a `v*` tag runs [`.github/workflows/release.yml`](.github/workflows/release.yml), which builds installers for all three platforms and attaches them to a GitHub Release.
</details>

<details>
<summary>Tests</summary>

```bash
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
cd apps/desktop && bun run build
cd extensions/browser-extension && bun test && bun run build
```
</details>

## Project layout

```text
dolphindownloadmanager/
├── crates/
│   ├── ddm-core/          # Download engine: segmenting, HTTP/FTP/HLS/DASH, queues, scheduler, grabber, SQLite
│   ├── ddm-ipc/           # Messages between app, CLI and browser (Unix socket / Named Pipe / HTTP bridge)
│   ├── ddm-native-host/   # Native messaging host and its installer
│   └── ddm-cli/           # The `ddm` command-line tool
├── apps/desktop/          # Tauri v2 desktop app (React 19, Tailwind CSS v4, Zustand)
├── extensions/            # Chrome and Firefox MV3 extension
├── scripts/               # Release packaging and native host scripts
└── .github/workflows/     # Cross-platform release builds
```

**Technology:** Rust · Tokio · reqwest + rustls · SQLite (WAL) · Tauri v2 · React 19 · TypeScript · Tailwind CSS v4 · Zustand · Bun · FFmpeg · yt-dlp

## Contributing

Bug reports, feature requests and pull requests are welcome. For a bug, please include your operating system, the Dolphin version and, if possible, the URL type (direct file, HLS, DASH and so on). Before opening a pull request, run `cargo test --workspace` and `cargo clippy` without warnings.

If Dolphin is useful to you, a ⭐ on the repository helps other people find it.

## Legal

Download only content you have the right to download. Dolphin does not bypass DRM and is not affiliated with any of the websites or products named on this page.

## License

[MIT](LICENSE) © Dolphin Download Manager contributors

<sub>Keywords: download manager, download accelerator, open source IDM alternative, free download manager, Rust download manager, multi-connection downloader, segmented download, resume download, HLS downloader, m3u8 downloader, DASH downloader, video downloader, stream downloader, subtitle downloader, yt-dlp GUI, FFmpeg, batch downloader, download scheduler, site grabber, website downloader, FTP client, browser extension, Chrome extension, Firefox extension, Tauri app, cross-platform, Windows, macOS, Linux, CLI downloader</sub>
