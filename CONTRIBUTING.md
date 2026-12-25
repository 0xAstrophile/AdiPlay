# Contributing to AdiPlay

Thanks for your interest in AdiPlay! Bug reports, feature ideas, and pull
requests are all welcome. This document explains how to build the project,
the ground rules that keep it lightweight and reliable, and what to check
before opening a pull request.

## Ways to contribute

- **Report a bug** — open an issue with your AdiPlay version (shown in
  Settings, or run `AdiPlay-Native --version`), your OS, what you did, what
  you expected, and what actually happened. A screenshot helps a lot for UI
  issues.
- **Request a feature** — open an issue describing the problem it solves,
  not just the feature itself.
- **Send a pull request** — for fixes and features. For anything large,
  please open an issue first so we can agree on the approach before you
  invest time in it.

## Development setup

Prerequisites:

- [Rust](https://rustup.rs/) (stable, edition 2021)
- **Windows:** Visual Studio Build Tools with the MSVC toolchain
  (`x86_64-pc-windows-msvc` target); [NSIS](https://nsis.sourceforge.io/)
  only if you build the installer.
- **Linux:** ALSA, X11/Wayland, and OpenGL development libraries, e.g. on
  Debian/Ubuntu:

  ```bash
  sudo apt install build-essential pkg-config libasound2-dev \
    libx11-dev libxkbcommon-dev libwayland-dev libgl1-mesa-dev
  ```

Build and run:

```bash
git clone https://github.com/0xAstrophile/AdiPlay.git
cd AdiPlay
cargo run --release
```

Release builds for Windows use a statically linked CRT so the result is a
single self-contained executable:

```powershell
$env:RUSTFLAGS = "-C target-feature=+crt-static"
cargo build --release --target x86_64-pc-windows-msvc
makensis installer.nsi   # optional: build the Setup installer
```

Cross-compiling from Linux works with
[`cargo-xwin`](https://github.com/rust-cross/cargo-xwin):

```bash
RUSTFLAGS="-C target-feature=+crt-static" \
  cargo xwin build --release --target x86_64-pc-windows-msvc
```

Handy while developing:

| Flag / variable | Purpose |
| --- | --- |
| `AdiPlay-Native --version` | Print the version |
| `ADIPLAY_NATIVE_DATA=<dir>` | Use a throwaway data directory (keeps your real library safe) |
| `ADIPLAY_NATIVE_SHOT=<path.png>:<page>` | Render one page to a PNG without a display (pages: `home`, `search`, `library`, `lyrics`, `settings`, `stats`, `queue`, `mix`, `browse`, `downloads`, `share`) |
| `ADIPLAY_NATIVE_SERVER_ONLY=1` | Run only the internal local API/stream server |

## Project layout

| Path | What it is |
| --- | --- |
| `src/main.rs` | egui UI — pages, player controls, animations |
| `src/yt.rs` | InnerTube metadata (home, search, charts, artist/album) |
| `src/stream.rs` | Layered stream resolution |
| `src/progressive.rs` | Progressive Range streaming, WSOLA speed control |
| `src/player.rs` | rodio playback engine (crossfade/gapless) |
| `src/fmp4.rs` | fMP4/DASH AAC extraction to ADTS |
| `src/server.rs` | Internal localhost JSON API + stream proxy |
| `src/store.rs` | Local library persistence (`store.json`) |
| `src/migrate.rs` | Backup/restore JSON, migration from v2.9.9 |
| `src/sharecard.rs` | Share-card PNG generation |
| `src/http.rs` | Shared HTTP helpers |
| `assets/` | Fonts, logo, icon, UI icons |
| `installer.nsi` | NSIS per-user installer |

## Ground rules

AdiPlay exists to be **light, fast, and honest**. Please keep these in mind:

1. **No WebView, no Electron.** The UI is native egui; audio is native
   rodio/symphonia. Changes that pull in a browser engine won't be merged.
2. **Every button must work.** No placeholder menus, dummy toggles, or
   "coming soon" items. If a control is visible, it does something real.
3. **No ads, no login, no tracking.** AdiPlay must keep working fully
   without an account, and user data stays on the user's machine.
4. **Don't break the stream layers.** The fallback chain in `src/stream.rs`
   (VISIONOS + IOS_PRODUCER first, then the legacy clients, HLS, Invidious,
   alternate upload) is the result of a lot of real-world testing. If you
   change resolution order, client definitions, or probing, explain why in
   the PR and test with several tracks, including seeking near the end.
5. **Keep it small.** Prefer the standard library and existing dependencies
   over adding new crates. If a new dependency is truly needed, justify it
   in the PR description.
6. **Respect existing data.** `store.json` and the backup JSON format must
   stay backward-compatible: new fields need `#[serde(default)]`, and
   existing fields must not be renamed or change type.
7. **Match the existing style.** Run `cargo fmt` and make sure
   `cargo clippy` doesn't introduce new warnings in code you touched.
   Comments in the codebase are a mix of English and Indonesian; either is
   fine, clarity matters more.

## Before opening a pull request

- [ ] `cargo build --release` succeeds (and, if you touched Windows-specific
      code, the `x86_64-pc-windows-msvc` target builds too).
- [ ] `cargo test` passes.
- [ ] `cargo fmt` applied; no new clippy warnings in touched code.
- [ ] You actually ran the app and exercised the changed feature — playback
      changes should be tested with real tracks (play, seek, next/previous,
      queue end), not just compiled.
- [ ] UI changes include a screenshot (the `ADIPLAY_NATIVE_SHOT` variable
      above makes this easy).
- [ ] The PR description explains *what* changed and *why*, and links the
      related issue if there is one.

## Commit messages

Short, imperative summaries work best, optionally with a scope:

```
fix(stream): refresh visitorData before legacy layer retry
feat(library): add sort by recently added
docs: clarify portable install steps
```

## Releases

Releases are published on
[GitHub Releases](https://github.com/0xAstrophile/AdiPlay/releases) with the
Windows Setup installer and portable build attached. AdiPlay's built-in
updater (v3.1.3+) reads from there, so asset names should stay consistent:
`AdiPlay-Native-Setup.exe` and the portable zip/executable.

## License

By contributing, you agree that your contributions will be licensed under
the [MIT License](LICENSE), the same license as the project.
