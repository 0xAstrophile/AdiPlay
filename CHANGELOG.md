# Changelog

All notable changes to AdiPlay are documented here.
The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project follows [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [3.2.4] - 2026-12-25

### Changed

- **Clean lyrics panel** — the lyrics tab now shows one compact icon
  row (karaoke, full screen, three-dot menu) so the lyrics stay in
  focus. Retry, timing offset, share, romanization, translation,
  source, and the "Lyrics not right?" candidate picker moved into the
  single **Lyrics settings** menu. Every control keeps working; active
  karaoke/romanization/translation states show as a small hint, and the
  empty-lyrics state keeps a direct Retry button.

## [3.2.3] - 2026-12-25

### Added

- **Layered lyrics matching** — the existing LRCLIB / YouTube Music /
  NetEase / Textyl / lyrics.ovh system remains the fallback. Manual
  YouTube captions are layered in only for missing, live/remix/cover/
  sped-up, or duration-risk tracks; filtered automatic captions and
  YouTube Music `lyricsBrowseId` fill remaining gaps.
- **Lyrics not right?** candidate picker with source, version, and
  duration difference; choices and timing offsets are saved per track
  and per candidate.
- **PiP compact lyrics** — a show/hide toggle in the floating window
  displays only the active line plus the next line, never the full
  lyrics view. The choice is remembered.

### Fixed

- LRCLIB normally uses at most two requests, retries rate limits with
  a pause, and never caches a rate-limited empty result as "no lyrics".
- Version-, duration-, and album-aware matching rejects impossible
  candidates while keeping the legacy path available behind a flag.

## [3.2.2] - 2026-12-25

### Added

- **Profile name onboarding** — first launch asks what to call you, saves it
  locally, uses its initial in the avatar, and lets you change it anytime
  from Profile. No fixed profile name.
- **Now Playing show button** — hiding the panel now leaves a clear
  "Sedang Diputar" button to bring it back.

### Fixed

- **Light theme** rebuilt with clean Spotify-style light surfaces and
  readable contrast across sidebar, top bar, hero, Now Playing, mini
  player, menus, dialogs, and toasts.
- **Accent themes** (green, gold, purple, blue) now apply consistently to
  active navigation, buttons, progress, links/highlights, avatar, focus
  rings, and panel controls; the top-bar accent menu is clickable above
  page content.
- **Updater checksum matching** — only the exact Setup asset checksum
  (`AdiPlay-Native-Setup.exe.sha256` / `.md5`) is compared with the Setup
  download. Portable/MSI/APK checksums are never mixed in.
- **Update dialog notes** render as short clean Indonesian bullets instead
  of raw Markdown.
- Sidebar footer shortened to an elegant tagline.

## [3.2.1] - 2026-12-25

### Fixed

- **One search box** — the duplicated search field on the Search page is
  gone. The single top-bar box ("Mau dengar apa?") is now a real input:
  clicking it from Home, Charts, or anywhere opens Search focused, and
  results appear automatically while typing (350 ms debounce, no Enter
  or extra click needed). Voice search and a clear button live in the
  same box.
- **Mix cards open their track list first** — clicking Mix Personal,
  Daily Mix, or daylist now opens a playlist page showing every track,
  with separate Play/Shuffle buttons. The hover play button on the card
  still starts playback immediately. The Mix page also gained a
  "see all tracks" button for the full list.

## [3.2.0] - 2026-12-25

### Added

- **Equalizer + volume normalization** — 5-band EQ with 10 presets and
  custom sliders, applied live; normalization is on by default with a
  conservative +4 dB boost cap and an anti-clipping limiter.
- **Podcasts** — subscribe by RSS URL, stream episodes, resume where you
  left off. **Local music** — scan folders (or drag files in) and play
  MP3/M4A/AAC/FLAC/WAV/OGG from disk.
- **Lyrics romanization + translation** — offline romanization for
  Hangul, kana, Cyrillic, Greek, Arabic and more; optional Indonesian /
  English translation with per-track caching.
- **Wrapped statistics** — period filter, streak, active days, peak hour,
  weekday/hour patterns, discoveries, longest session, repeat rate.
- **Wide prefetch + click latency measurement** — queue/radio/search/home
  tracks are warmed in the background (data-saver aware); Settings shows
  measured click-to-sound last/median/p95.
- **Library sync** — LAN pairing with a one-time code, password-encrypted
  export/import, and an optional self-hosted relay that only ever sees
  the encrypted envelope. Secrets never sync.
- **Declarative JSON themes** — color-only theme files with validation,
  contrast warnings, and no code/CSS/URL keys accepted.
- **Discord Rich Presence** with your own Discord application Client ID,
  and **Last.fm** scrobbling with your own API key (secrets kept in a
  DPAPI-protected vault on Windows).
- **DLNA + Chromecast casting** — real SSDP/mDNS discovery and playback
  control; nothing is listed that did not answer on your network.
- **Song recognition** from the microphone via AudD with your own token.
- **MSI installer** (`AdiPlay-Native.msi`, WiX): per-user install,
  Desktop/Start Menu shortcuts, in-place major upgrades.
- **MSIX package** (`AdiPlay-Native.msix`): full-trust desktop-bridge
  package ready for Microsoft Store submission (unsigned, with
  Partner Center identity values) or signed sideloading.
- Release workflow now also builds and verifies the MSI/MSIX, and can
  be run manually as a dry run that publishes nothing.
- Packaging documentation: [docs/PACKAGING.md](docs/PACKAGING.md)
  (MSI/MSIX builds, Store submission, Actions billing-lock recovery).
- Android companion APK source bumped to v3.2.0 (versionCode 320);
  the signed APK in this release is still v3.1.3 until it is re-signed
  with the original keystore.

### Changed

- Visual tokens aligned to v2.9.9: 12px panel radius, lyric alpha scale
  (past/active/upcoming), card hover shadows.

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
