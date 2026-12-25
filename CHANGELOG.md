# Changelog

All notable changes to AdiPlay are documented here.
The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project follows [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [3.1.3] - 2026-12-25

### Added

- **Automatic updates via GitHub Releases** — AdiPlay checks the latest
  release of `0xAstrophile/AdiPlay`, notifies you in-app when a newer
  version is available, downloads the new build, and restarts into it.
  Your library, downloads, and settings are preserved; a failed check
  never blocks startup or playback.
- Public repository documentation: full English README with screenshots,
  contributing guide, changelog, and MIT license.

## [3.1.2] - 2026-12-25

### Fixed

- **App icon now embedded in the executable** — the Windows resource was
  being dropped by the linker (`lld-link` discarded the misnamed resource
  file), so the app showed a generic icon in the taskbar, Start Menu, and
  installer. The icon resource is now compiled to a proper `.res` and
  linked explicitly.

## [3.1.1] - 2026-12-25

### Changed

- Pixel-level visual audit against the v2.9.9 reference: original SVG icons
  rendered as textures, sidebar/panel/mini-player dimensions, top bar,
  cover-art gradient blur on hero/now-playing/mini player, 54px rows with
  40px covers, dark toast with accent line, and 10px scrollbars.

### Added

- Home, lyrics, library, downloads, and settings screenshots for the
  documentation.

## [3.1.0] - 2026-12-25

The native app reaches feature parity with AdiPlay v2.9.9 (the last
WebView-based release), as far as a native UI allows.

### Added

- **Progressive streaming** — playback starts from the first Range chunk
  while the rest buffers in parallel, replacing download-whole-track-first.
- **Crossfade and gapless playback** with cancellable preload of the next
  track.
- **Playback speed 0.5×–2× with pitch preserved** (WSOLA).
- **Full queue** management, autoplay radio, shuffle/repeat, sleep timer.
- **Search** with filters, typo tolerance, history, and Windows voice
  search; **artist, album, and playlist pages**; charts; mood & genre
  browsing.
- **Mix Personal, Daily Mix, and daylist** generated locally.
- **Library**: favorites, playlists, saved items, history, pins, sorting —
  plus **offline downloads** with progress.
- **Synced karaoke lyrics** with click-to-seek and full-screen view.
- **Share cards** (1080×1350 PNG) for tracks and lyrics, copy/save/link.
- **Picture-in-picture** floating player, focus mode, media keys, Windows
  notifications.
- **Statistics / Wrapped** with a shareable summary card.
- **SponsorBlock** segment skipping.
- **Migration from v2.9.9** — reads the old LevelDB store (including Snappy
  `.ldb` blocks) and IndexedDB download blobs; **backup/restore JSON** in
  the exact v2.9.9 format, readable in both directions.
- Animations throughout (click feedback, cover transitions, play/pause
  morph, heart burst, sliding panels, spring menus) with a reduce-motion
  setting. No visualizer, by design.

### Known limitations

- Sharing uses copy-card/copy-link fallback; the native Windows share sheet
  requires MSIX packaging.
- Media keys, notifications, and voice search are Windows-only.

## [3.0.1] - 2026-12-25

### Added

- Embedded green "A" app icon.
- Artist page.
- Ten visual improvements toward the v2.9.9 look.

## [3.0.0] - 2026-12-24

First native release. AdiPlay rewritten from scratch in Rust — egui/eframe
UI (glow/OpenGL), rodio + symphonia audio, **no WebView2**, single
self-contained Windows executable with static CRT, plus a per-user NSIS
Setup installer.

### Added

- Home feed with greeting and rotating quotes, search, charts, library,
  favorites, playlists, queue, now-playing panel, and mini player in a
  Spotify-inspired layout with cover-art colors.
- Layered stream resolution ported from the proven v2.8.0 system:
  VISIONOS + IOS_PRODUCER in parallel first, then ANDROID_VR / IOS /
  ANDROID / TVHTML5 / WEB_REMIX staggered with probing, then HLS,
  Invidious, and alternate official upload fallbacks.
- Synced lyrics, autoplay radio, offline downloads, light/dark themes and
  accent colors, local-only library storage (`store.json`).
- Internal localhost server (port 38475) exposing only the JSON API and
  stream proxy — no web UI.

### Known limitations

- Tracks were downloaded in full before playback started (fixed in 3.1.0).
- Library data from v2.9.9 was not migrated yet (added in 3.1.0).

[3.1.3]: https://github.com/0xAstrophile/AdiPlay/releases/tag/v3.1.3
[3.1.2]: https://github.com/0xAstrophile/AdiPlay/releases/tag/v3.1.2
[3.1.1]: https://github.com/0xAstrophile/AdiPlay/releases/tag/v3.1.1
[3.1.0]: https://github.com/0xAstrophile/AdiPlay/releases/tag/v3.1.0
[3.0.1]: https://github.com/0xAstrophile/AdiPlay/releases/tag/v3.0.1
[3.0.0]: https://github.com/0xAstrophile/AdiPlay/releases/tag/v3.0.0
