//! Penyimpanan lokal AdiPlay-Native (`store.json` di `data_dir()`).
//!
//! Backward-compatible dengan v3.0.x: semua field lama dipertahankan persis
//! (nama + tipe), field baru v3.1 semuanya `#[serde(default)]`, jadi
//! `store.json` lama tetap terbaca dan file baru tetap terbaca versi lama
//! (field tak dikenal diabaikan serde). `Track`/`Playlist` TIDAK ditambah
//! field supaya struct-literal di main.rs tetap valid.
//!
//! Pemetaan ke localStorage v2.9.9 (app.js, prefix `smw_`):
//! `fav`->favorites, `pls`->playlists(+playlist_ids), `sav`->saved,
//! `hist`->history, `stats`->stats, `qstate`->queue_state, `srec`->
//! search_history, `lib_pins26`->pinned, `lib_sort26`/`lib_sort`->lib_sort,
//! `lib_grid26`->lib_grid, `lib_filter`->lib_filter, `crossfade`->
//! crossfade_secs, `sb_on`->sponsorblock, `notif26`->notifications,
//! `data_saver`->low_quality, `yt_hq`->yt_hq, `vol`/`muted`->volume/muted,
//! `theme`->light, `accent_theme`->accent, `lastQuote`->last_quote,
//! `karaoke`->karaoke, `autoplay`->autoplay. Lihat `migrate.rs`.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::PathBuf;

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct Track {
    pub id: String,
    pub title: String,
    pub artist: String,
    #[serde(default)]
    pub thumb: String,
    #[serde(default)]
    pub dur: f64,
    #[serde(default)]
    pub file: String, // unduhan lokal bila ada
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Playlist {
    pub name: String,
    pub tracks: Vec<Track>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Hist {
    pub track: Track,
    pub count: u32,
    pub last: u64, // detik epoch
}

/// Item tersimpan v2.9.9 `smw_sav`: album/playlist/artis yang di-Save.
/// Bentuk JS: `{type,browseType,browseId,title,subtitle,thumbnail}`.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct SavedItem {
    pub browse_id: String,
    /// "artist" | "album" | "playlist" (sama seperti `type` di app.js)
    #[serde(default = "def_saved_kind")]
    pub kind: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub subtitle: String,
    #[serde(default)]
    pub thumb: String,
}
fn def_saved_kind() -> String { "playlist".into() }

/// Satu baris antrean tersimpan (`smw_qstate.queue[]` + flag `_user`).
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct QueueTrack {
    pub track: Track,
    /// true = ditambah manual user ("Your queue"), false = radio/autoplay.
    #[serde(default)]
    pub user: bool,
}

/// Keadaan antrean untuk dipulihkan saat app dibuka lagi.
/// Persis `smw_qstate` v2.9.9 `{queue,index,shuffle,repeat,speed,context}`
/// ditambah `position_secs` (native bisa lanjut dari posisi terakhir;
/// v2.9.9 cue dari awal).
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct QueueState {
    pub queue: Vec<QueueTrack>,
    #[serde(default)]
    pub index: usize,
    #[serde(default)]
    pub shuffle: bool,
    #[serde(default)]
    pub repeat: u8, // 0 mati 1 semua 2 satu
    #[serde(default = "def_speed")]
    pub speed: f32,
    #[serde(default)]
    pub context: String,
    #[serde(default)]
    pub position_secs: f64,
}

/// Statistik per lagu, persis `smw_stats[videoId]` v2.9.9:
/// `{title,artist,thumbnail,plays,secs,last}` (last = ms epoch di JS).
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct TrackStat {
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub artist: String,
    #[serde(default)]
    pub thumb: String,
    #[serde(default)]
    pub plays: u64,
    #[serde(default)]
    pub secs: f64,
    #[serde(default)]
    pub last_ms: u64,
}

/// Metadata unduhan/progres. Di v2.9.9 unduhan ada di IndexedDB
/// `adiplay-offline` record `{videoId,song,blob,size,at}`; native file-nya
/// di folder downloads + `Track.file`, metadata progresnya di sini.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct DownloadMeta {
    #[serde(default)]
    pub size_bytes: u64,
    /// detik epoch selesai unduh (0 = belum selesai).
    #[serde(default)]
    pub downloaded_at: u64,
    /// 0..=100 saat mengunduh, None bila tidak sedang mengunduh.
    #[serde(default)]
    pub progress_pct: Option<f32>,
    #[serde(default)]
    pub got_bytes: u64,
    #[serde(default)]
    pub total_bytes: u64,
    /// "downloading" | "done" | "failed" | "" (belum diketahui)
    #[serde(default)]
    pub status: String,
}

/// Episode podcast tersimpan (cache feed RSS).
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct PodcastEpisodeStore {
    #[serde(default)] pub title: String,
    #[serde(default)] pub audio_url: String,
    #[serde(default)] pub published: String,
    #[serde(default)] pub duration_secs: f64,
    #[serde(default)] pub description: String,
    #[serde(default)] pub guid: String,
}
/// Langganan podcast RSS.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct PodcastSub {
    #[serde(default)] pub url: String,
    #[serde(default)] pub title: String,
    #[serde(default)] pub image: String,
    #[serde(default)] pub description: String,
    #[serde(default)] pub episodes: Vec<PodcastEpisodeStore>,
}
/// Satu putaran dengar untuk Wrapped (detik terakumulasi saat bunyi).
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct ListenEventStore {
    #[serde(default)] pub ts: u64,
    #[serde(default)] pub id: String,
    #[serde(default)] pub title: String,
    #[serde(default)] pub artist: String,
    #[serde(default)] pub secs: f64,
}

/// Ringkasan profil/statistik seperti kartu di viewStats + profil v2.9.9.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ProfileStats {
    pub total_plays: u64,
    pub total_minutes: u64, // round(total secs / 60), sama seperti app.js
    pub total_secs: f64,
    pub unique_songs: usize,
    pub artist_count: usize,
    pub favorites: usize,
    pub playlists: usize,
    pub downloads: usize,
    pub downloads_bytes: u64,
}

/// Langkah crossfade v2.9.9 (`CROSSFADE_STEPS`), detik; 0 = mati.
pub const CROSSFADE_STEPS: [u8; 4] = [0, 3, 5, 8];
/// Langkah kecepatan v2.9.9 (`SPEEDS`).
pub const SPEEDS: [f32; 7] = [0.5, 0.75, 1.0, 1.25, 1.5, 1.75, 2.0];
/// Batas riwayat pencarian v2.9.9 (`smw_srec` slice 0..8).
pub const SEARCH_HISTORY_MAX: usize = 8;
/// Batas antrean tersimpan v2.9.9 (`persistQueue` slice 0..80).
pub const QUEUE_STATE_MAX: usize = 80;
/// Batas riwayat putar v2.9.9 (`smw_hist` slice 0..100).
pub const HISTORY_MAX: usize = 100;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Store {
    #[serde(default)]
    pub favorites: Vec<Track>,
    #[serde(default)]
    pub playlists: Vec<Playlist>,
    #[serde(default)]
    pub downloads: Vec<Track>,
    #[serde(default)]
    pub history: Vec<Hist>,
    #[serde(default = "def_true")]
    pub autoplay: bool,
    /// = `smw_data_saver` v2.9.9 (stream bitrate rendah).
    #[serde(default)]
    pub low_quality: bool,
    #[serde(default = "def_vol")]
    pub volume: f32,
    #[serde(default)]
    pub profile_name: String,
    #[serde(default)]
    pub accent: String,
    #[serde(default)]
    pub light: bool,
    #[serde(default)]
    pub shuffle: bool,
    #[serde(default)]
    pub repeat: u8, // 0 mati 1 semua 2 satu
    #[serde(default)]
    pub last_quote: i64,

    // ---- v3.1 (semua default, backward-compatible) ----
    /// Album/artis/playlist tersimpan (`smw_sav`), terbaru di depan.
    #[serde(default)]
    pub saved: Vec<SavedItem>,
    /// Id playlist v2.9.9 (`local_<ms>`) sejajar indeks `playlists`;
    /// boleh lebih pendek (playlist buatan native) — ekspor membuatkan id.
    #[serde(default)]
    pub playlist_ids: Vec<String>,
    /// Riwayat pencarian (`smw_srec`), terbaru di depan, maks 8.
    #[serde(default)]
    pub search_history: Vec<String>,
    /// Antrean terakhir untuk dipulihkan (`smw_qstate`).
    #[serde(default)]
    pub queue_state: Option<QueueState>,
    /// Statistik dengar per videoId (`smw_stats`).
    #[serde(default)]
    pub stats: BTreeMap<String, TrackStat>,
    /// Crossfade detik, salah satu CROSSFADE_STEPS (default 5 = v2.9.9).
    #[serde(default = "def_crossfade")]
    pub crossfade_secs: u8,
    /// Kecepatan putar, salah satu SPEEDS (default 1).
    #[serde(default = "def_speed")]
    pub speed: f32,
    /// SponsorBlock (`smw_sb_on`, default nyala seperti v2.9.9).
    #[serde(default = "def_true")]
    pub sponsorblock: bool,
    /// Notifikasi lagu berganti (`smw_notif26`, default mati).
    #[serde(default)]
    pub notifications: bool,
    /// Pilihan timer tidur terakhir dalam menit (0 = mati, maks 240
    /// seperti form v2.9.9). Timer berjalan tetap urusan UI/player.
    #[serde(default)]
    pub sleep_minutes: u32,
    /// Kualitas maksimum YouTube (`smw_yt_hq`).
    #[serde(default)]
    pub yt_hq: bool,
    #[serde(default)]
    pub muted: bool,
    #[serde(default)]
    pub karaoke: bool,
    /// Kunci item Koleksi yang di-pin ke atas (`smw_lib_pins26`),
    /// format kunci sama v2.9.9: "fav", "pl<id>", "sv<browseId>", "dl<videoId>".
    #[serde(default)]
    pub pinned: Vec<String>,
    /// Urutan Koleksi: "recent" | "az" | "za" (`smw_lib_sort26`).
    #[serde(default = "def_lib_sort")]
    pub lib_sort: String,
    /// Tampilan Koleksi grid (true) / daftar (false) (`smw_lib_grid26`).
    #[serde(default)]
    pub lib_grid: bool,
    /// Filter Koleksi: "all" | "playlist" | "artist" | "album" (`smw_lib_filter`).
    #[serde(default = "def_lib_filter")]
    pub lib_filter: String,
    /// Metadata/progres unduhan per videoId.
    #[serde(default)]
    pub download_meta: BTreeMap<String, DownloadMeta>,
    /// Offset lirik global detik (`smw_lyr_off_global`).
    #[serde(default)]
    pub lyric_offset_global: f32,
    /// Offset lirik per lagu detik (`smw_lyr_off_<videoId>`).
    #[serde(default)]
    pub lyric_offsets: BTreeMap<String, f32>,
    /// Sidebar Koleksi diciutkan (`smw_lib_collapsed`).
    #[serde(default)]
    pub lib_collapsed: bool,
    /// Posisi jendela melayang (`smw_fw_pos` {l,t}) bila UI memakainya.
    #[serde(default)]
    pub fw_pos: Option<[f32; 2]>,
    // ---- bagian A: EQ/normalisasi, lirik, podcast, lokal, Wrapped ----
    /// Gain EQ 5 band (dB, -12..12). Default datar = aman.
    #[serde(default)]
    pub eq_gains: [f32; 5],
    #[serde(default = "def_eq_preset")]
    pub eq_preset: String,
    /// Normalisasi volume antar lagu (default NYALA, boost maks +4 dB,
    /// limiter ceiling 0,89 — lihat core_a::AudioProcessor).
    #[serde(default = "def_true")]
    pub normalize: bool,
    #[serde(default)]
    pub lyric_romanize: bool,
    /// "" mati | "id" | "en"
    #[serde(default)]
    pub lyric_translate: String,
    /// Cache terjemahan per "<id>|<lang>".
    #[serde(default)]
    pub lyric_translations: BTreeMap<String, Vec<String>>,
    #[serde(default)]
    pub podcasts: Vec<PodcastSub>,
    /// Posisi lanjut episode podcast per id episode (detik).
    #[serde(default)]
    pub podcast_positions: BTreeMap<String, f64>,
    #[serde(default)]
    pub local_folders: Vec<String>,
    #[serde(default)]
    pub local_tracks: Vec<Track>,
    #[serde(default)]
    pub listen_events: Vec<ListenEventStore>,
    /// Sampel latensi klik->bunyi pertama (ms), maks 50 terakhir.
    #[serde(default)]
    pub click_latency_ms: Vec<u64>,
    /// Prefetch luas (antrean/radio/beranda/cari). Hemat data membatasinya.
    #[serde(default = "def_true")]
    pub prefetch_wide: bool,
    /// Sudah pernah migrasi otomatis dari WebView2 Tauri v2.9.9.
    #[serde(default)]
    pub migrated_from_tauri: bool,
    #[serde(default)]
    pub migrated_at: u64, // detik epoch

    // ---- integrasi (item 8,10-14; rahasia TIDAK di sini, lihat vault) ----
    /// Nama tema JSON deklaratif aktif ("" = bawaan terang/gelap+aksen).
    #[serde(default)]
    pub theme_name: String,
    /// URL relay sinkron milik pengguna (opsional, "" = mati).
    #[serde(default)]
    pub relay_url: String,
    #[serde(default)]
    pub discord_enabled: bool,
    /// Client ID aplikasi Discord milik pengguna (bukan rahasia).
    #[serde(default)]
    pub discord_client_id: String,
    /// Kunci aset gambar besar di aplikasi Discord pengguna (opsional).
    #[serde(default)]
    pub discord_large_image: String,
    #[serde(default)]
    pub lastfm_enabled: bool,
    /// Sidik jari sertifikat Chromecast terakhir (TOFU), per host.
    #[serde(default)]
    pub cast_fingerprints: BTreeMap<String, String>,

    // ---- v3.2.3: kandidat lirik + lirik di PiP ----
    /// Tampilkan baris lirik aktif + berikutnya di jendela melayang
    /// (PiP). Default mati: PiP tetap bersih seperti sebelumnya.
    #[serde(default)]
    pub pip_lyrics: bool,
    /// Pilihan kandidat lirik per videoId: fingerprint kandidat yang
    /// dipilih pengguna lewat "Lirik tidak pas?". Kosong = otomatis.
    #[serde(default)]
    pub lyric_choices: BTreeMap<String, String>,
    /// Offset timing per kandidat, kunci "<videoId>|<fingerprint>".
    /// Terpisah dari `lyric_offsets` (per lagu, warisan lama) supaya
    /// mengganti kandidat tidak mewarisi geseran kandidat lain.
    #[serde(default)]
    pub lyric_candidate_offsets: BTreeMap<String, f32>,
}
fn def_true() -> bool { true }
fn def_vol() -> f32 { 1.0 }
fn def_crossfade() -> u8 { 5 }
fn def_speed() -> f32 { 1.0 }
fn def_lib_sort() -> String { "recent".into() }
fn def_lib_filter() -> String { "all".into() }
fn def_eq_preset() -> String { "Datar".into() }
impl Default for Store {
    fn default() -> Self {
        Store { favorites: vec![], playlists: vec![], downloads: vec![], history: vec![],
            autoplay: true, low_quality: false, volume: 1.0, profile_name: String::new(), accent: "green".into(),
            light: false, shuffle: false, repeat: 0, last_quote: -1,
            saved: vec![], playlist_ids: vec![], search_history: vec![],
            queue_state: None, stats: BTreeMap::new(), crossfade_secs: 5,
            speed: 1.0, sponsorblock: true, notifications: false,
            sleep_minutes: 0, yt_hq: false, muted: false, karaoke: false,
            pinned: vec![], lib_sort: def_lib_sort(), lib_grid: false,
            lib_filter: def_lib_filter(), download_meta: BTreeMap::new(),
            lyric_offset_global: 0.0, lyric_offsets: BTreeMap::new(),
            lib_collapsed: false, fw_pos: None,
            eq_gains: [0.0; 5], eq_preset: def_eq_preset(), normalize: true,
            lyric_romanize: false, lyric_translate: String::new(),
            lyric_translations: BTreeMap::new(), podcasts: vec![],
            podcast_positions: BTreeMap::new(), local_folders: vec![],
            local_tracks: vec![], listen_events: vec![], click_latency_ms: vec![],
            prefetch_wide: true,
            migrated_from_tauri: false, migrated_at: 0,
            theme_name: String::new(), relay_url: String::new(),
            discord_enabled: false, discord_client_id: String::new(),
            discord_large_image: String::new(), lastfm_enabled: false,
            cast_fingerprints: BTreeMap::new(),
            pip_lyrics: false, lyric_choices: BTreeMap::new(),
            lyric_candidate_offsets: BTreeMap::new() }
    }
}

pub fn data_dir() -> PathBuf {
    if let Ok(d) = std::env::var("ADIPLAY_NATIVE_DATA") { return PathBuf::from(d); }
    #[cfg(windows)]
    {
        if let Ok(d) = std::env::var("LOCALAPPDATA") {
            return PathBuf::from(d).join("AdiPlay-Native");
        }
    }
    if let Ok(d) = std::env::var("HOME") {
        return PathBuf::from(d).join(".local/share/adiplay-native");
    }
    std::env::temp_dir().join("adiplay-native")
}

pub fn now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}
pub fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

impl Store {
    pub fn load() -> Store {
        let p = data_dir().join("store.json");
        std::fs::read_to_string(p).ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default()
    }
    pub fn save(&self) {
        let dir = data_dir();
        let _ = std::fs::create_dir_all(&dir);
        if let Ok(s) = serde_json::to_string_pretty(self) {
            // tulis atomik-ish: file sementara lalu rename, supaya
            // store.json tidak korup bila app mati di tengah tulis.
            let tmp = dir.join("store.json.tmp");
            if std::fs::write(&tmp, s).is_ok() {
                let _ = std::fs::rename(&tmp, dir.join("store.json"));
            }
        }
    }
    pub fn is_fav(&self, id: &str) -> bool { self.favorites.iter().any(|t| t.id == id) }
    pub fn toggle_fav(&mut self, t: &Track) -> bool {
        if let Some(i) = self.favorites.iter().position(|x| x.id == t.id) {
            self.favorites.remove(i); false
        } else { self.favorites.insert(0, t.clone()); true }
    }

    /// Catat lagu diputar: riwayat (maks 100, terbaru depan, dedupe —
    /// sama seperti `pushHistory` v2.9.9) SEKALIGUS statistik plays+1.
    /// Pemanggil lama (main.rs) otomatis dapat stats tanpa kode baru;
    /// jangan panggil `record_play` terpisah untuk putaran yang sama.
    pub fn record_history(&mut self, t: &Track) {
        let now = now_secs();
        if let Some(h) = self.history.iter_mut().find(|h| h.track.id == t.id) {
            h.count += 1; h.last = now; h.track = t.clone();
        } else {
            self.history.push(Hist { track: t.clone(), count: 1, last: now });
        }
        self.history.sort_by(|a, b| b.last.cmp(&a.last));
        self.history.truncate(HISTORY_MAX);
        self.bump_stat_play(t);
        if !t.id.is_empty() {
            self.listen_events.push(ListenEventStore {
                ts: now, id: t.id.clone(), title: t.title.clone(),
                artist: t.artist.clone(), secs: 0.0 });
            if self.listen_events.len() > 5000 {
                let drop = self.listen_events.len() - 5000;
                self.listen_events.drain(..drop);
            }
        }
    }
    fn bump_stat_play(&mut self, t: &Track) {
        if t.id.is_empty() { return; }
        let e = self.stats.entry(t.id.clone()).or_default();
        e.plays += 1;
        e.last_ms = now_ms();
        e.title = t.title.clone();
        if !t.artist.is_empty() { e.artist = t.artist.clone(); }
        if !t.thumb.is_empty() { e.thumb = t.thumb.clone(); }
    }
    /// Tambah detik dengar (pengganti `addListenTime`+`flushStats` v2.9.9;
    /// panggil berkala, mis. tiap 10 dtk / saat lagu berganti, lalu save).
    pub fn add_listen_secs(&mut self, t: &Track, secs: f64) {
        if t.id.is_empty() || !secs.is_finite() || secs <= 0.0 { return; }
        let e = self.stats.entry(t.id.clone()).or_insert_with(|| TrackStat {
            title: t.title.clone(), artist: t.artist.clone(), thumb: t.thumb.clone(),
            ..Default::default()
        });
        e.secs += secs;
        let now = now_secs();
        if let Some(ev) = self.listen_events.iter_mut().rev()
            .find(|ev| ev.id == t.id && now.saturating_sub(ev.ts) < 6 * 3600) {
            ev.secs += secs;
            if ev.title.is_empty() { ev.title = t.title.clone(); }
            if ev.artist.is_empty() { ev.artist = t.artist.clone(); }
        } else {
            self.listen_events.push(ListenEventStore {
                ts: now, id: t.id.clone(), title: t.title.clone(),
                artist: t.artist.clone(), secs });
        }
    }
    /// Kejadian dengar untuk Wrapped; store lama tanpa events disintesis
    /// dari stats (satu kejadian per lagu, ts = terakhir diputar).
    pub fn wrapped_events(&self) -> Vec<crate::core_a::ListenEvent> {
        if !self.listen_events.is_empty() {
            return self.listen_events.iter().map(|e| crate::core_a::ListenEvent {
                ts: e.ts, id: e.id.clone(), title: e.title.clone(),
                artist: e.artist.clone(), secs: e.secs }).collect();
        }
        self.stats.iter().filter(|(_, s)| s.secs > 0.0).map(|(id, s)| {
            crate::core_a::ListenEvent {
                ts: if s.last_ms > 0 { s.last_ms / 1000 } else { now_secs() },
                id: id.clone(), title: s.title.clone(), artist: s.artist.clone(),
                secs: s.secs }
        }).collect()
    }
    pub fn record_click_latency(&mut self, ms: u64) {
        if ms == 0 || ms > 120_000 { return; }
        self.click_latency_ms.push(ms);
        if self.click_latency_ms.len() > 50 {
            let drop = self.click_latency_ms.len() - 50;
            self.click_latency_ms.drain(..drop);
        }
    }

    // ---- saved (album/artis/playlist) ----
    pub fn is_saved(&self, browse_id: &str) -> bool {
        self.saved.iter().any(|s| s.browse_id == browse_id)
    }
    /// Sama seperti `toggleSaved` v2.9.9: ada -> hapus, belum -> depan.
    pub fn toggle_saved(&mut self, item: SavedItem) -> bool {
        if let Some(i) = self.saved.iter().position(|s| s.browse_id == item.browse_id) {
            self.saved.remove(i); false
        } else { self.saved.insert(0, item); true }
    }
    pub fn saved_artists(&self) -> Vec<&SavedItem> {
        self.saved.iter().filter(|s| s.kind == "artist").collect()
    }
    pub fn saved_albums(&self) -> Vec<&SavedItem> {
        self.saved.iter().filter(|s| s.kind == "album").collect()
    }
    pub fn saved_playlists(&self) -> Vec<&SavedItem> {
        self.saved.iter().filter(|s| s.kind != "artist" && s.kind != "album").collect()
    }
    /// Id playlist ke-i untuk ekspor/pin; dibuatkan bila belum ada.
    pub fn playlist_id(&self, i: usize) -> String {
        self.playlist_ids.get(i).filter(|s| !s.is_empty()).cloned()
            .unwrap_or_else(|| format!("local_{}", i))
    }

    // ---- riwayat pencarian (smw_srec) ----
    pub fn push_search(&mut self, q: &str) {
        let q = q.trim();
        if q.is_empty() { return; }
        self.search_history.retain(|x| !x.eq_ignore_ascii_case(q));
        self.search_history.insert(0, q.to_string());
        self.search_history.truncate(SEARCH_HISTORY_MAX);
    }
    pub fn remove_search(&mut self, q: &str) {
        self.search_history.retain(|x| x != q);
    }
    pub fn clear_search_history(&mut self) { self.search_history.clear(); }

    // ---- antrean pulih (smw_qstate) ----
    /// Simpan antrean sekarang (maks 80 seperti v2.9.9). Antrean kosong
    /// menghapus state, sama seperti `persistQueue`.
    pub fn save_queue_state(&mut self, queue: &[Track], user_flags: &[bool],
                            index: usize, context: &str, position_secs: f64) {
        if queue.is_empty() { self.queue_state = None; return; }
        let q: Vec<QueueTrack> = queue.iter().take(QUEUE_STATE_MAX).enumerate()
            .map(|(i, t)| QueueTrack { track: t.clone(),
                user: user_flags.get(i).copied().unwrap_or(false) }).collect();
        let idx = index.min(q.len() - 1);
        self.queue_state = Some(QueueState {
            queue: q, index: idx, shuffle: self.shuffle, repeat: self.repeat,
            speed: self.speed, context: context.to_string(),
            position_secs: if position_secs.is_finite() && position_secs > 0.0 { position_secs } else { 0.0 },
        });
    }
    /// Ambil antrean tersimpan yang valid (indeks di-clamp, repeat/speed
    /// divalidasi seperti `restoreQueue` v2.9.9) dan terapkan
    /// shuffle/repeat/speed ke store. None bila tidak ada/kosong.
    pub fn restore_queue_state(&mut self) -> Option<QueueState> {
        let mut st = self.queue_state.clone()?;
        st.queue.retain(|q| !q.track.id.is_empty());
        if st.queue.is_empty() { return None; }
        st.index = st.index.min(st.queue.len() - 1);
        if st.repeat > 2 { st.repeat = 0; }
        if !(st.speed > 0.0) || !st.speed.is_finite() { st.speed = 1.0; }
        self.shuffle = st.shuffle;
        self.repeat = st.repeat;
        self.speed = st.speed;
        Some(st)
    }
    pub fn clear_queue_state(&mut self) { self.queue_state = None; }

    // ---- statistik / profil ----
    /// Total putar profil. Bila stats kosong (store v3.0 lama yang hanya
    /// punya history) jatuh ke jumlah count history supaya tidak nol.
    pub fn total_plays(&self) -> u64 {
        if !self.stats.is_empty() {
            self.stats.values().map(|s| s.plays).sum()
        } else {
            self.history.iter().map(|h| h.count as u64).sum()
        }
    }
    pub fn total_listen_secs(&self) -> f64 {
        self.stats.values().map(|s| s.secs).sum()
    }
    /// Menit dengar, dibulatkan seperti viewStats v2.9.9.
    pub fn total_minutes(&self) -> u64 {
        (self.total_listen_secs() / 60.0).round() as u64
    }
    pub fn profile_stats(&self) -> ProfileStats {
        let mut artists = std::collections::BTreeSet::new();
        for s in self.stats.values() {
            let a = s.artist.split(',').next().unwrap_or("").trim();
            artists.insert(if a.is_empty() { "Unknown" } else { a }.to_string());
        }
        ProfileStats {
            total_plays: self.total_plays(),
            total_minutes: self.total_minutes(),
            total_secs: self.total_listen_secs(),
            unique_songs: if self.stats.is_empty() { self.history.len() } else { self.stats.len() },
            artist_count: artists.len(),
            favorites: self.favorites.len(),
            playlists: self.playlists.len(),
            downloads: self.downloads.len(),
            downloads_bytes: self.downloads_total_bytes(),
        }
    }
    /// Lagu teratas (plays desc, lalu secs desc), maks n (v2.9.9: 20).
    /// Fallback ke history bila stats kosong.
    pub fn top_songs(&self, n: usize) -> Vec<(String, TrackStat)> {
        if self.stats.is_empty() {
            let mut rows: Vec<(String, TrackStat)> = self.history.iter().map(|h| {
                (h.track.id.clone(), TrackStat {
                    title: h.track.title.clone(), artist: h.track.artist.clone(),
                    thumb: h.track.thumb.clone(), plays: h.count as u64,
                    secs: 0.0, last_ms: h.last.saturating_mul(1000),
                })
            }).collect();
            rows.sort_by(|a, b| b.1.plays.cmp(&a.1.plays));
            rows.truncate(n);
            return rows;
        }
        let mut rows: Vec<(String, TrackStat)> =
            self.stats.iter().map(|(k, v)| (k.clone(), v.clone())).collect();
        rows.sort_by(|a, b| b.1.plays.cmp(&a.1.plays)
            .then(b.1.secs.partial_cmp(&a.1.secs).unwrap_or(std::cmp::Ordering::Equal)));
        rows.truncate(n);
        rows
    }
    /// Artis teratas (nama sebelum koma pertama, seperti viewStats), maks n.
    pub fn top_artists(&self, n: usize) -> Vec<(String, u64)> {
        let mut by: BTreeMap<String, u64> = BTreeMap::new();
        if self.stats.is_empty() {
            for h in &self.history {
                let a = h.track.artist.split(',').next().unwrap_or("").trim();
                *by.entry(if a.is_empty() { "Unknown".into() } else { a.into() })
                    .or_default() += h.count as u64;
            }
        } else {
            for s in self.stats.values() {
                let a = s.artist.split(',').next().unwrap_or("").trim();
                *by.entry(if a.is_empty() { "Unknown".into() } else { a.into() })
                    .or_default() += s.plays;
            }
        }
        let mut rows: Vec<(String, u64)> = by.into_iter().collect();
        rows.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
        rows.truncate(n);
        rows
    }

    // ---- pengaturan pemutaran ----
    /// Ganti crossfade ke langkah berikut (mati->3->5->8->mati).
    pub fn cycle_crossfade(&mut self) -> u8 {
        let i = CROSSFADE_STEPS.iter().position(|&x| x == self.crossfade_secs)
            .unwrap_or(2); // nilai aneh dianggap 5, seperti v2.9.9
        self.crossfade_secs = CROSSFADE_STEPS[(i + 1) % CROSSFADE_STEPS.len()];
        self.crossfade_secs
    }
    pub fn set_crossfade(&mut self, secs: u8) -> bool {
        if CROSSFADE_STEPS.contains(&secs) { self.crossfade_secs = secs; true } else { false }
    }
    pub fn cycle_speed(&mut self) -> f32 {
        let i = SPEEDS.iter().position(|&x| (x - self.speed).abs() < 0.001)
            .map(|i| i as i64).unwrap_or(-1);
        self.speed = SPEEDS[((i + 1) as usize) % SPEEDS.len()];
        self.speed
    }
    pub fn set_speed(&mut self, speed: f32) -> bool {
        if SPEEDS.iter().any(|&x| (x - speed).abs() < 0.001) {
            self.speed = speed; true
        } else { false }
    }
    /// Timer tidur menit, di-clamp 0..=240 seperti form v2.9.9.
    pub fn set_sleep_minutes(&mut self, mins: u32) -> u32 {
        self.sleep_minutes = mins.min(240);
        self.sleep_minutes
    }

    // ---- pin + urutan/grid Koleksi ----
    pub fn is_pinned(&self, key: &str) -> bool { self.pinned.iter().any(|k| k == key) }
    pub fn toggle_pin(&mut self, key: &str) -> bool {
        if let Some(i) = self.pinned.iter().position(|k| k == key) {
            self.pinned.remove(i); false
        } else { self.pinned.push(key.to_string()); true }
    }
    /// Urutkan kunci Koleksi: pin di atas (urutan pin dipertahankan),
    /// sisanya urutan semula — sama seperti library26 v2.9.9.
    pub fn sort_pinned_first(&self, keys: &mut Vec<String>) {
        keys.sort_by_key(|k| if self.is_pinned(k) { 0 } else { 1 });
    }
    pub fn set_lib_sort(&mut self, sort: &str) -> bool {
        // terima juga nilai lama smw_lib_sort "recents"
        let s = if sort == "recents" { "recent" } else { sort };
        if ["recent", "az", "za"].contains(&s) { self.lib_sort = s.into(); true } else { false }
    }
    pub fn set_lib_filter(&mut self, filter: &str) -> bool {
        if ["all", "playlist", "artist", "album"].contains(&filter) {
            self.lib_filter = filter.into(); true
        } else { false }
    }

    // ---- metadata/progres unduhan ----
    pub fn set_download_progress(&mut self, id: &str, got: u64, total: u64) {
        let e = self.download_meta.entry(id.to_string()).or_default();
        e.got_bytes = got;
        e.total_bytes = total;
        e.progress_pct = if total > 0 {
            Some(((got as f64 / total as f64) * 100.0).clamp(0.0, 100.0) as f32)
        } else { None };
        e.status = "downloading".into();
    }
    pub fn finish_download(&mut self, id: &str, size_bytes: u64) {
        let e = self.download_meta.entry(id.to_string()).or_default();
        e.size_bytes = size_bytes;
        e.got_bytes = size_bytes;
        if e.total_bytes == 0 { e.total_bytes = size_bytes; }
        e.progress_pct = Some(100.0);
        e.status = "done".into();
        e.downloaded_at = now_secs();
    }
    pub fn fail_download(&mut self, id: &str) {
        let e = self.download_meta.entry(id.to_string()).or_default();
        e.status = "failed".into();
        e.progress_pct = None;
    }
    pub fn remove_download_meta(&mut self, id: &str) { self.download_meta.remove(id); }
    /// Total byte unduhan: metadata bila ada, selain itu ukuran file lokal.
    pub fn downloads_total_bytes(&self) -> u64 {
        self.downloads.iter().map(|t| {
            if let Some(m) = self.download_meta.get(&t.id) {
                if m.size_bytes > 0 { return m.size_bytes; }
            }
            if t.file.is_empty() { 0 }
            else { std::fs::metadata(&t.file).map(|m| m.len()).unwrap_or(0) }
        }).sum()
    }

    /// Offset lirik lagu ini (per-lagu menang atas global, seperti
    /// `lyricOffset()` v2.9.9).
    pub fn lyric_offset(&self, video_id: &str) -> f32 {
        self.lyric_offsets.get(video_id).copied()
            .unwrap_or(self.lyric_offset_global)
    }
    /// Simpan offset lirik (dibulatkan 0,1 dtk seperti v2.9.9),
    /// per-lagu sekaligus global.
    pub fn set_lyric_offset(&mut self, video_id: &str, secs: f32) -> f32 {
        let v = (secs * 10.0).round() / 10.0;
        if !video_id.is_empty() {
            self.lyric_offsets.insert(video_id.to_string(), v);
        }
        self.lyric_offset_global = v;
        v
    }

    // ---- v3.2.3: pilihan kandidat lirik + offset per fingerprint ----
    /// Fingerprint kandidat lirik pilihan pengguna untuk lagu ini.
    pub fn lyric_choice(&self, video_id: &str) -> Option<&str> {
        self.lyric_choices.get(video_id).map(|s| s.as_str())
            .filter(|s| !s.is_empty())
    }
    /// Simpan pilihan kandidat per videoId. Fingerprint kosong =
    /// hapus pilihan (kembali otomatis).
    pub fn set_lyric_choice(&mut self, video_id: &str, fingerprint: &str) {
        if video_id.is_empty() { return; }
        if fingerprint.trim().is_empty() {
            self.lyric_choices.remove(video_id);
        } else {
            self.lyric_choices.insert(video_id.to_string(),
                fingerprint.trim().to_string());
        }
    }
    fn lyric_candidate_offset_key(video_id: &str, fingerprint: &str) -> String {
        format!("{}|{}", video_id, fingerprint)
    }
    /// Offset efektif untuk satu kandidat. Urutan: offset khusus
    /// kandidat itu; bila belum ada dan kandidat ini memang pilihan
    /// tersimpan (atau belum ada pilihan sama sekali, mis. kandidat
    /// bawaan server), offset per-lagu warisan lama berlaku supaya
    /// timing tidak melompat; kandidat lain mulai dari offset global,
    /// bukan mewarisi geseran kandidat sebelumnya.
    pub fn lyric_offset_for(&self, video_id: &str,
                            fingerprint: Option<&str>) -> f32 {
        if let Some(fp) = fingerprint.map(|s| s.trim()).filter(|s| !s.is_empty()) {
            let key = Self::lyric_candidate_offset_key(video_id, fp);
            if let Some(v) = self.lyric_candidate_offsets.get(&key) {
                return *v;
            }
            return match self.lyric_choice(video_id) {
                None => self.lyric_offset(video_id),
                Some(chosen) if chosen == fp => self.lyric_offset(video_id),
                Some(_) => self.lyric_offset_global,
            };
        }
        self.lyric_offset(video_id)
    }
    /// Simpan offset untuk kandidat tertentu (dibulatkan 0,1 dtk,
    /// di-clamp ±30 dtk seperti batas API). Tanpa fingerprint,
    /// perilaku lama persis (`set_lyric_offset`).
    pub fn set_lyric_offset_for(&mut self, video_id: &str,
                                fingerprint: Option<&str>, secs: f32) -> f32 {
        let fp = fingerprint.map(|s| s.trim()).filter(|s| !s.is_empty());
        match fp {
            Some(fp) if !video_id.is_empty() => {
                let v = ((secs * 10.0).round() / 10.0).clamp(-30.0, 30.0);
                let key = Self::lyric_candidate_offset_key(video_id, fp);
                self.lyric_candidate_offsets.insert(key, v);
                v
            }
            _ => self.set_lyric_offset(video_id, secs),
        }
    }

    /// True bila belum ada data user sama sekali (syarat migrasi otomatis).
    pub fn is_empty_library(&self) -> bool {
        self.favorites.is_empty() && self.playlists.is_empty()
            && self.history.is_empty() && self.saved.is_empty()
            && self.stats.is_empty() && self.downloads.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn tr(id: &str, title: &str, artist: &str) -> Track {
        Track { id: id.into(), title: title.into(), artist: artist.into(),
            thumb: "https://x/y.jpg".into(), dur: 200.0, file: String::new() }
    }
    #[test]
    fn old_store_json_still_loads() {
        // persis bentuk store.json v3.0.1
        let old = r#"{"favorites":[],"playlists":[{"name":"A","tracks":[]}],
            "downloads":[],"history":[],"autoplay":true,"low_quality":false,
            "volume":0.8,"accent":"gold","light":false,"shuffle":true,
            "repeat":1,"last_quote":3}"#;
        let s: Store = serde_json::from_str(old).unwrap();
        assert_eq!(s.volume, 0.8);
        assert_eq!(s.crossfade_secs, 5); // default v2.9.9
        assert!(s.sponsorblock);
        assert_eq!(s.speed, 1.0);
        assert_eq!(s.lib_sort, "recent");
        assert!(s.saved.is_empty() && s.stats.is_empty());
        // dan hasil simpan ulang tetap memuat field lama
        let out = serde_json::to_string(&s).unwrap();
        for k in ["favorites", "playlists", "last_quote", "saved", "stats",
                  "queue_state", "search_history", "pinned"] {
            assert!(out.contains(&format!("\"{}\"", k)), "missing {}", k);
        }
    }
    #[test]
    fn history_also_counts_stats_and_profile() {
        let mut s = Store::default();
        s.record_history(&tr("a", "Satu", "Artis A, B"));
        s.record_history(&tr("a", "Satu", "Artis A, B"));
        s.record_history(&tr("b", "Dua", "Artis C"));
        s.add_listen_secs(&tr("a", "Satu", "Artis A"), 130.0);
        s.add_listen_secs(&tr("b", "Dua", "Artis C"), 50.0);
        assert_eq!(s.total_plays(), 3);
        assert_eq!(s.total_minutes(), 3); // round(180/60)
        assert_eq!(s.top_songs(20)[0].0, "a");
        assert_eq!(s.top_artists(10)[0], ("Artis A".to_string(), 2));
        let p = s.profile_stats();
        assert_eq!((p.unique_songs, p.artist_count), (2, 2));
    }
    #[test]
    fn total_plays_falls_back_to_history() {
        let mut s = Store::default();
        s.history.push(Hist { track: tr("x", "X", "Y"), count: 7, last: 1 });
        assert_eq!(s.total_plays(), 7);
        assert_eq!(s.top_songs(5)[0].1.plays, 7);
    }
    #[test]
    fn saved_search_queue_pin_sort() {
        let mut s = Store::default();
        let alb = SavedItem { browse_id: "MPRE1".into(), kind: "album".into(),
            title: "Alb".into(), subtitle: "".into(), thumb: "".into() };
        assert!(s.toggle_saved(alb.clone()));
        assert!(s.is_saved("MPRE1"));
        assert_eq!(s.saved_albums().len(), 1);
        assert!(!s.toggle_saved(alb));
        for i in 0..10 { s.push_search(&format!("q{}", i)); }
        s.push_search("Q9"); // dedupe case-insensitive, naik ke depan
        assert_eq!(s.search_history.len(), 8);
        assert_eq!(s.search_history[0], "Q9");
        let q = vec![tr("a", "A", ""), tr("b", "B", "")];
        s.shuffle = true; s.repeat = 2; s.speed = 1.25;
        s.save_queue_state(&q, &[false, true], 5, "Liked Songs", 42.0);
        let st = s.restore_queue_state().unwrap();
        assert_eq!(st.index, 1); // clamp
        assert!(st.queue[1].user);
        assert_eq!(st.position_secs, 42.0);
        assert!(s.toggle_pin("pllocal_1"));
        let mut keys = vec!["fav".to_string(), "pllocal_1".to_string()];
        s.sort_pinned_first(&mut keys);
        assert_eq!(keys[0], "pllocal_1");
        assert!(s.set_lib_sort("recents") && s.lib_sort == "recent");
        assert!(!s.set_lib_sort("acak"));
    }
    #[test]
    fn settings_cycles_match_v299() {
        let mut s = Store::default();
        assert_eq!(s.crossfade_secs, 5);
        assert_eq!(s.cycle_crossfade(), 8);
        assert_eq!(s.cycle_crossfade(), 0);
        assert_eq!(s.cycle_crossfade(), 3);
        assert!(!s.set_crossfade(4));
        assert_eq!(s.cycle_speed(), 1.25);
        s.speed = 2.0;
        assert_eq!(s.cycle_speed(), 0.5);
        assert_eq!(s.set_sleep_minutes(999), 240);
    }
    #[test]
    fn lyric_choice_and_candidate_offsets_v323() {
        // store lama tanpa field v3.2.3 tetap terbaca, PiP lirik mati
        let old: Store = serde_json::from_str("{}").unwrap();
        assert!(!old.pip_lyrics);
        assert!(old.lyric_choices.is_empty());
        assert!(old.lyric_candidate_offsets.is_empty());

        let mut s = Store::default();
        s.pip_lyrics = true;
        // offset warisan per lagu untuk kandidat bawaan
        s.set_lyric_offset("vid1", 1.2);
        assert_eq!(s.lyric_offset_for("vid1", Some("fp-a")), 1.2);
        // pilih kandidat lain: mulai dari global (1,2 dari set lama),
        // bukan offset khusus kandidat sebelumnya
        s.set_lyric_offset_for("vid1", Some("fp-a"), 2.04);
        assert_eq!(s.lyric_offset_for("vid1", Some("fp-a")), 2.0);
        assert_eq!(s.lyric_offset_for("vid1", Some("fp-b")), 1.2);
        s.set_lyric_choice("vid1", "fp-b");
        assert_eq!(s.lyric_choice("vid1"), Some("fp-b"));
        // offset kandidat b terpisah dan tidak menggeser kandidat a
        s.set_lyric_offset_for("vid1", Some("fp-b"), -0.56);
        assert_eq!(s.lyric_offset_for("vid1", Some("fp-b")), -0.6);
        assert_eq!(s.lyric_offset_for("vid1", Some("fp-a")), 2.0);
        // clamp ±30 dan pilihan kosong = kembali otomatis
        assert_eq!(s.set_lyric_offset_for("vid1", Some("fp-b"), 99.0), 30.0);
        s.set_lyric_choice("vid1", "");
        assert_eq!(s.lyric_choice("vid1"), None);
        // roundtrip JSON memuat field baru persis namanya
        let out = serde_json::to_string(&s).unwrap();
        for k in ["pip_lyrics", "lyric_choices", "lyric_candidate_offsets"] {
            assert!(out.contains(&format!("\"{}\"", k)), "missing {}", k);
        }
        let back: Store = serde_json::from_str(&out).unwrap();
        assert!(back.pip_lyrics);
        assert_eq!(back.lyric_offset_for("vid1", Some("fp-a")), 2.0);
    }
    #[test]
    fn download_progress_meta() {
        let mut s = Store::default();
        s.set_download_progress("a", 50, 200);
        assert_eq!(s.download_meta["a"].progress_pct, Some(25.0));
        s.finish_download("a", 200);
        s.downloads.push(tr("a", "A", ""));
        assert_eq!(s.downloads_total_bytes(), 200);
        assert_eq!(s.download_meta["a"].status, "done");
    }
}
