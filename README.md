<div align="center">

<img src="assets/logo-mark.png" width="112" alt="AdiPlay logo">

# AdiPlay

**A lightweight native music player for Windows and Android — no ads, no login, no WebView.**

Built in Rust with egui, rodio, and symphonia. One small executable,
streaming playback that starts fast, synced lyrics, offline downloads,
and a Spotify-inspired interface that stays smooth on modest hardware.

[![License: MIT](https://img.shields.io/badge/license-MIT-green.svg)](LICENSE)
[![Rust](https://img.shields.io/badge/Rust-native-orange.svg)](https://www.rust-lang.org/)
[![Platform](https://img.shields.io/badge/platform-Windows%20%7C%20Android%20%7C%20Linux-blue.svg)](#installation)

[Download](#installation) · [Features](#features) · [Screenshots](#screenshots) ·
[Build from source](#building-from-source) · [Changelog](CHANGELOG.md) ·
[Contributing](CONTRIBUTING.md)

</div>

---

## About

AdiPlay is a native music player for Windows and Linux, with a companion
Android APK that shares the same layered streaming core. It plays
music streamed from YouTube Music's public catalog **without an account and
without ads**, and wraps it in a familiar, modern player interface: home
feed, search, charts, library, queue, full-screen synced lyrics, and a
now-playing panel with cover-art-driven colors.

Unlike Electron or Tauri/WebView-based players, AdiPlay's interface is drawn
natively with [egui](https://github.com/emilk/egui) (glow/OpenGL renderer)
and audio is decoded and played natively with
[rodio](https://github.com/RustAudio/rodio) +
[symphonia](https://github.com/pdeljanov/Symphonia). There is no embedded
browser, no WebView2 runtime to install, and no companion DLLs — the Windows
build is a single self-contained `.exe` with a statically linked CRT.

Your library lives entirely on your machine: favorites, playlists, history,
statistics, settings, and offline downloads are stored locally. Nothing is
uploaded anywhere, and there is no account to create.

## Features

### Playback

- **Fast-start progressive streaming** — playback begins from the first
  downloaded chunk (Range requests, parallel workers) instead of waiting for
  the whole track; the rest buffers in the background.
- **Layered stream resolution** with multiple fallbacks, so a track keeps
  playing even when one source is unavailable (see
  [How streaming works](#how-streaming-works)).
- **Crossfade and gapless playback** — the next track is preloaded and can
  fade in (configurable duration) or start seamlessly.
- **Autoplay radio** — when the queue ends, similar songs keep playing
  (toggleable).
- **Playback speed 0.5×–2× with pitch preserved** (WSOLA time-stretching).
- **SponsorBlock** integration to skip non-music segments.
- **Sleep timer**, shuffle, repeat (all / one), and a full queue you can
  reorder, clear, and jump around in.
- **Media keys** and Windows notifications on track change.
- **5-band equalizer** with presets and custom sliders, plus conservative
  **volume normalization** with an anti-clipping limiter (on by default).
- **Podcasts** (subscribe by RSS URL, resume episodes) and **local music**
  (scan folders or drag files in: MP3/M4A/AAC/FLAC/WAV/OGG).
- **Wide prefetch** warms queue/radio/search tracks in the background
  (data-saver aware); Settings shows measured click-to-sound latency.
- **Picture-in-picture** floating mini player and a full-screen focus mode.

### Discovery

- **Home feed** with a greeting, a rotating quote, recently played, top
  songs, mood & genre browsing, and personalized mixes.
- **Mix Personal, Daily Mix, and daylist** generated locally from your
  favorites, history, and listening statistics — no account required.
  Clicking a mix opens its full track list first, with separate
  Play/Shuffle buttons (the card's hover play button plays at once).
- **Search** from the single top-bar box — results appear automatically
  while typing, with filters (songs, albums, artists, playlists), typo
  tolerance, search history, and voice search on Windows.
- **Charts**, plus full **artist, album, and playlist pages** you can save
  to your library.

### Library & offline

- Favorites, your own playlists, saved albums/artists/playlists, history,
  and pinned items — all persisted locally.
- **Offline downloads** with progress, playable without a connection.
- **Statistics / Wrapped** — play counts, minutes listened, top tracks and
  artists, with a shareable summary card.
- **Backup & restore** as JSON, compatible with earlier AdiPlay versions,
  plus automatic migration of library data from AdiPlay v2.9.9.
- **Library sync** — LAN pairing with a one-time code, password-encrypted
  export/import, and an optional self-hosted relay that only ever sees the
  encrypted envelope.

### Lyrics & sharing

- **Synced lyrics** with karaoke highlighting, click-to-seek on any line,
  and a full-screen lyrics view.
- **Share cards** — generate a 1080×1350 PNG card (cover, title, artist) or
  a lyrics card, copy it to the clipboard, save it, or share the track link.
- **Lyrics romanization** (offline: Hangul, kana, Cyrillic, Greek, Arabic
  and more) and optional **translation** to Indonesian or English.

### Interface

- Spotify-inspired layout: sidebar, now-playing panel, and mini player,
  with gradients and colors derived from the current cover art.
- Light and dark themes, accent color choices, and **declarative JSON
  themes** (color-only files, validated, with contrast warnings).
- Optional integrations with **your own** credentials: **Discord Rich
  Presence**, **Last.fm** scrobbling, **DLNA/Chromecast** casting, and
  **AudD** song recognition from the microphone. See
  [docs/INTEGRATIONS.md](docs/INTEGRATIONS.md).
- Smooth animations throughout (click feedback, cover transitions,
  play/pause morph, panel slides), with a **reduce-motion** setting.
- Every button and menu is functional — no placeholders.

## Screenshots

Fresh screenshots from **v3.2.4-native** (desktop) and the Android companion.

| Home (dark) | Light theme |
| --- | --- |
| ![Home, dark theme](docs/screenshots/home.png) | ![Home, light theme](docs/screenshots/light.png) |
| **First-launch profile name** | **Search — one box, results as you type** |
| ![First launch asks for your profile name](docs/screenshots/profile-prompt.png) | ![Search with a single search box](docs/screenshots/search.png) |
| **Mix track list** | **Now Playing hidden — clear show button** |
| ![Mix opens its track list first](docs/screenshots/mix-detail.png) | ![Hidden Now Playing panel with show button](docs/screenshots/panel-hidden.png) |
| **Synced lyrics, romanization + translation** | **Your Library** |
| ![Lyrics with romanization and translation](docs/screenshots/lyrics.png) | ![Your Library](docs/screenshots/library.png) |
| **Downloads** | **Settings** |
| ![Downloads](docs/screenshots/downloads.png) | ![Settings](docs/screenshots/settings.png) |
| **Clean lyrics panel** | **Lyrics settings menu** |
| ![Lyrics panel with one compact icon row](docs/screenshots/lyrics-clean.png) | ![Lyrics settings in one three-dot menu](docs/screenshots/lyrics-menu.png) |
| **Lyrics candidate picker** | **Floating PiP compact lyrics** |
| ![Lyrics candidate picker](docs/screenshots/lyrics-candidates.png) | ![Floating PiP with compact lyrics](docs/screenshots/pip-lyrics.png) |

**Accent themes — green, gold, purple, blue recolor the whole app:**

![Four accent themes](docs/screenshots/accent-4-colors.png)

<p align="center">
  <img src="docs/screenshots/sharecard.png" width="320" alt="Share card example"><br>
  <em>Share card (1080×1350 PNG)</em>
</p>

### Android companion (APK v3.1.3)

| Home | Search | Library |
| --- | --- | --- |
| ![Android Home](docs/screenshots/android/home.png) | ![Android Search](docs/screenshots/android/search.png) | ![Android Library](docs/screenshots/android/library.png) |
| **Now Playing** | **Lyrics** | |
| ![Android Now Playing](docs/screenshots/android/now-playing.png) | ![Android Lyrics](docs/screenshots/android/lyrics.png) | |

## Installation

Download the latest build from
[GitHub Releases](https://github.com/0xAstrophile/AdiPlay/releases).

### Windows — Setup (recommended)

1. Download `AdiPlay-Native-Setup.exe` from the latest release.
2. Run it. The installer is **per-user** (installs to
   `%LOCALAPPDATA%\AdiPlay-Native`), needs no administrator rights, and
   creates Desktop and Start Menu shortcuts plus a standard uninstaller
   (Settings → Apps).
3. Launch AdiPlay from the shortcut.

> The executable is not code-signed yet, so Windows SmartScreen may warn on
> first run. Choose **More info → Run anyway** if you trust the download
> source (this repository's Releases page).

### Windows — MSI / MSIX

Prefer MSI? Download `AdiPlay-Native.msi` instead — same app, per-user
install, no administrator rights, silent install supported
(`msiexec /i AdiPlay-Native.msi /quiet`). Pick **one** installer
(Setup.exe or MSI), not both.

`AdiPlay-Native.msix` is the Microsoft Store package form. The release
asset is unsigned (that is the form the Store accepts and re-signs), so
Windows will not install it directly; sideloading needs a signed copy.
Details: [docs/PACKAGING.md](docs/PACKAGING.md).

### Windows — Portable

Download the portable `.zip` (or the single `AdiPlay-Native.exe`) from the
latest release, extract it anywhere, and run `AdiPlay-Native.exe`. No
installation and no WebView2 runtime required. Your library is still stored
under `%LOCALAPPDATA%\AdiPlay-Native` so it survives moving the executable.

### Android

Download `AdiPlay-v3.1.3.apk` from the latest release and install it
(allow installs from your browser/file manager when Android asks). The APK
is the companion Android build: home, search, library, now playing, synced
lyrics, queue, downloads, favorites, playlists, sleep timer, voice search,
and a home-screen widget, with the same layered stream resolver as the
desktop app. It installs over earlier AdiPlay APKs without removing your
library.

### Linux

Build from source (see [Building from source](#building-from-source)) or use
a Linux build from Releases if one is published. AdiPlay supports both X11
and Wayland.

### Where your data lives

| Platform | Location |
| --- | --- |
| Windows | `%LOCALAPPDATA%\AdiPlay-Native\store.json`, downloads in the `downloads` subfolder |
| Linux | `~/.local/share/adiplay-native/store.json`, downloads in the `downloads` subfolder |

Set the `ADIPLAY_NATIVE_DATA` environment variable to override the data
directory. Uninstalling the app does not delete your library; remove that
folder manually if you want a clean slate.

## Automatic updates

Starting with **v3.1.3**, AdiPlay checks
[GitHub Releases](https://github.com/0xAstrophile/AdiPlay/releases) for a
newer version and can update itself:

- On startup (and on demand from Settings), the app queries the latest
  release of `0xAstrophile/AdiPlay` and compares its version tag with the
  running version.
- If a newer release exists, you are notified in-app and can download the
  new build directly from the release assets.
- The downloaded build replaces the current installation (Setup installs)
  or executable (portable), then AdiPlay restarts into the new version.
  Your library, downloads, and settings are untouched.
- If the check fails (offline, rate-limited, etc.), AdiPlay simply starts
  normally — updating never blocks playback.

You can always update manually instead by downloading the newest Setup or
portable build from the
[Releases page](https://github.com/0xAstrophile/AdiPlay/releases) and
installing it over the old one.

## How streaming works

AdiPlay resolves an audio stream for each track through a **layered
fallback chain**. Layers are tried in order; the first one that yields a
playable stream wins, and results are cached (30-minute LRU cache with
in-flight deduplication) so replays and prefetching are instant.

1. **Primary clients — `VISIONOS` + `IOS_PRODUCER` in parallel.**
   Both InnerTube clients are raced at the same time, preferring itag 140
   (high quality) or 139 (data-saver). If YouTube answers
   `LOGIN_REQUIRED`, AdiPlay harvests a fresh `visitorData` token and
   retries once.
2. **Legacy client chain — `ANDROID_VR`, `IOS`, `ANDROID`, `TVHTML5`,
   `WEB_REMIX`.** These are started with a stagger
   (0 / 500 / 1100 / 1900 / 3000 / 4300 ms) and each candidate stream is
   probed before it is accepted. `VISIONOS` is kept as a last resort in
   this layer.
3. **HLS** — the `hlsManifestUrl` captured during layer 1, if available.
4. **Invidious** — an alternative frontend instance serving itag 140/139.
5. **Alternate official upload** — search for another official upload of
   the same song (title + artist match score), then resolve it through the
   same layers.

Metadata (home feed, search, charts, artist/album pages) comes from the
InnerTube `WEB_REMIX` client (`hl=id`, `gl=ID`). The resolved audio is
fetched with HTTP Range requests and decoded progressively: fragmented MP4
(fMP4/DASH) frames are extracted to ADTS and decoded with symphonia's AAC
decoder, so playback starts after roughly the first chunk instead of the
full download.

An internal local server (port `38475`, bound to localhost) exposes only a
JSON API and the stream proxy used by the player engine; it serves no web
UI and is not reachable from other devices.

## Building from source

### Prerequisites

- [Rust](https://rustup.rs/) (stable, edition 2021)
- **Windows:** Visual Studio Build Tools with the MSVC toolchain
  (the `x86_64-pc-windows-msvc` target), and
  [NSIS](https://nsis.sourceforge.io/) if you want to build the installer.
- **Linux:** a C compiler and linker, ALSA development files (for rodio's
  audio backend), and X11/Wayland + OpenGL libraries, e.g. on Debian/Ubuntu:

  ```bash
  sudo apt install build-essential pkg-config libasound2-dev \
    libx11-dev libxkbcommon-dev libwayland-dev libgl1-mesa-dev
  ```

### Linux

```bash
git clone https://github.com/0xAstrophile/AdiPlay.git
cd AdiPlay
cargo build --release
./target/release/AdiPlay-Native
```

### Windows (native, MSVC)

```powershell
git clone https://github.com/0xAstrophile/AdiPlay.git
cd AdiPlay
rustup target add x86_64-pc-windows-msvc
$env:RUSTFLAGS = "-C target-feature=+crt-static"
cargo build --release --target x86_64-pc-windows-msvc
```

The static CRT flag produces a single self-contained
`target\x86_64-pc-windows-msvc\release\AdiPlay-Native.exe` with no companion
DLLs. To build the installer (requires NSIS):

```powershell
makensis installer.nsi   # produces AdiPlay-Native-Setup.exe
```

### Windows (cross-compile from Linux)

With [`cargo-xwin`](https://github.com/rust-cross/cargo-xwin) installed:

```bash
RUSTFLAGS="-C target-feature=+crt-static" \
  cargo xwin build --release --target x86_64-pc-windows-msvc
makensis installer.nsi
```

### Useful flags & environment variables

| Flag / variable | Purpose |
| --- | --- |
| `--version` / `-V` | Print the version and exit |
| `--decode <file.m4a>` | Test-decode an AAC/M4A file and exit |
| `ADIPLAY_NATIVE_DATA=<dir>` | Override the data directory |
| `ADIPLAY_NATIVE_SERVER_ONLY=1` | Run only the internal local API/stream server |
| `ADIPLAY_NATIVE_SHOT=<path.png>:<page>` | Render one page to a PNG (headless screenshots; pages: `home`, `search`, `library`, `lyrics`, `settings`, `stats`, `queue`, `mix`, `browse`, `downloads`, `share`) |

## Tech stack

| Area | Technology |
| --- | --- |
| Language | Rust (edition 2021) |
| UI | [egui](https://github.com/emilk/egui) / eframe 0.32, glow (OpenGL) renderer, X11 + Wayland on Linux |
| Audio playback | [rodio](https://github.com/RustAudio/rodio) 0.20 |
| Audio decoding | [symphonia](https://github.com/pdeljanov/Symphonia) (AAC, MP3, FLAC, Vorbis, WAV, ISO-MP4) + custom fMP4→ADTS extraction |
| HTTP | reqwest 0.12 (blocking, rustls with native roots, SOCKS proxy support) |
| Images | image 0.25 (PNG/JPEG) — cover art and share cards |
| Serialization | serde / serde_json |
| Dates | chrono |
| Installer | NSIS (per-user, no admin) |
| Font | Figtree (bundled in `assets/`) |

Release profile: `opt-level = 3`, LTO, single codegen unit, stripped,
`panic = "abort"` — small binary, fast startup, low memory use.

## Project structure

```
AdiPlay/
├── Cargo.toml            # package + dependencies + release profile
├── build.rs              # embeds the Windows icon resource
├── installer.nsi         # NSIS per-user installer script
├── assets/               # Figtree fonts, logo, icon, UI icons (PNG)
├── docs/
│   └── screenshots/      # README screenshots
└── src/
    ├── main.rs           # egui UI: pages, player controls, animations
    ├── yt.rs             # InnerTube metadata (home, search, charts, …)
    ├── stream.rs         # layered stream resolution (VISIONOS, IOS_PRODUCER, …)
    ├── progressive.rs    # progressive Range streaming + WSOLA speed control
    ├── player.rs         # rodio playback engine (crossfade/gapless decks)
    ├── fmp4.rs           # fMP4/DASH AAC frame extraction to ADTS
    ├── server.rs         # internal localhost JSON API + stream proxy
    ├── store.rs          # local library persistence (store.json)
    ├── migrate.rs        # backup/restore JSON + migration from v2.9.9
    ├── sharecard.rs      # 1080×1350 share-card PNG generation
    └── http.rs           # shared HTTP helpers
```

## Contributing

Bug reports, feature requests, and pull requests are welcome — see
[CONTRIBUTING.md](CONTRIBUTING.md) for how to set up a dev build, the
project's ground rules, and what to check before opening a PR.

## Disclaimer

AdiPlay is an independent, unofficial client. It is **not affiliated with,
endorsed by, or connected to YouTube, YouTube Music, or Google** in any way.
"YouTube" and "YouTube Music" are trademarks of Google LLC.

AdiPlay does not host, store, or redistribute any music. It streams audio
from YouTube's publicly accessible catalog for personal listening, similar
to opening the track in a browser. All content remains the property of its
respective owners. Use of this software is at your own risk; please respect
the terms of service of the platforms it connects to and the rights of
artists and labels. If you are a rights holder and have a concern, please
open an issue on this repository.

## Credits

- **Adi Abdilah** — creator and maintainer.
- Inspired by **Rich Music** ([ramax100/YT-Music-Mod](https://github.com/ramax100/YT-Music-Mod)),
  the project AdiPlay's metadata and stream layers were originally ported
  from.
- Lyrics from [LRCLIB](https://lrclib.net/), segment data from
  [SponsorBlock](https://sponsor.ajay.app/).
- Built with egui/eframe, rodio, symphonia, reqwest, and the Figtree font.

## License

[MIT](LICENSE) © 2026 Adi Abdilah
