# AdiPlay-Native v3.1.2-native

UI native Rust (egui/eframe, renderer glow/OpenGL) TANPA WebView2,
disamakan ke AdiPlay-Rust v2.9.9 (tidak diubah): ikon SVG asli v2.9.9
dirender jadi tekstur, layout sidebar 280 / panel 340 / mini 90,
topbar refresh+aksen+tema+avatar, hero/NP/mini gradasi blur cover,
baris 54 cover 40, toast gelap garis aksen, scrollbar 10px.

Fungsi: stream progresif Range, WSOLA kecepatan 0,5-2x pitch tetap,
crossfade/gapless, preload bisa dibatalkan, antrean lengkap, lirik
karaoke, unduhan, kartu bagikan 1080x1350, PiP, media keys,
notifikasi + cari suara Windows, migrasi LevelDB (termasuk blok
Snappy .ldb) + blob unduhan IndexedDB v2.9.9, backup/restore JSON
format v2.9.9. Share sheet Windows asli butuh MSIX/AUMID; fallback
salin kartu/file + link.

- Server lokal internal port 38475 hanya API JSON + proxy stream.
- Koleksi: `%LOCALAPPDATA%\AdiPlay-Native\store.json`, unduhan di
  subfolder downloads. Font Figtree + ikon di assets (termasuk
  assets/icons/*.png).

Build Windows (MSVC, CRT statis, satu EXE tanpa DLL pendamping):
`RUSTFLAGS="-C target-feature=+crt-static" cargo xwin build --release --target x86_64-pc-windows-msvc`
Setup: `makensis installer.nsi`

Smoke test:
- `--version`
- `ADIPLAY_NATIVE_SERVER_ONLY=1` server saja
- `--decode <file.m4a>` tes decode AAC
- `ADIPLAY_NATIVE_SHOT=path.png:home|search|library|lyrics|settings|stats|queue|mix|browse|downloads|share` screenshot Xvfb
