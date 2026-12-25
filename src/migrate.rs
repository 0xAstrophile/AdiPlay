//! Migrasi/backup/impor AdiPlay-Native v3.1.
//!
//! 1. Backup JSON **persis format v2.9.9** (`backupLibrary()` di app.js):
//!    `{app:"rich-music",version:2,exportedAt,favorites,playlists,history,
//!    saved,stats,settings:{theme,vol,sb_on,yt_hq,crossfade,data_saver,
//!    autoplay}}` — file hasil ekspor native bisa di-restore di v2.9.9 dan
//!    sebaliknya. Data khusus native (search_history, pinned, queue_state,
//!    download_meta, pengaturan ekstra) ikut di kunci tambahan `"native"`
//!    yang diabaikan restore v2.9.9.
//!    Lagu: `{videoId,title,artist,thumbnail,duration:"m:ss"}` (+`playedAt`
//!    ms di history). Playlist: `{id:"local_<ms>",name,tracks:[...]}`.
//!    Saved: `{type,browseType,browseId,title,subtitle,thumbnail}`.
//!    Stats: `{videoId:{title,artist,thumbnail,plays,secs,last}}`.
//! 2. Migrasi otomatis dari WebView2 Tauri v2.9.9: localStorage Chromium di
//!    `%LOCALAPPDATA%\<identifier>\EBWebView\Default\Local Storage\leveldb`
//!    (identifier asli `id.adiplay.rust`; `dev.adiplay.rust` juga dicoba).
//!    LevelDB dibaca dengan string-scan `smw_<key>` (UTF-8 & UTF-16LE),
//!    tanpa crate baru. Ini best-effort: nilai yang sudah tertimpa/terhapus
//!    bisa ikut terbaca, yang diambil kemunculan terakhir yang valid JSON
//!    per key (file diurut mtime lama->baru). Snappy-compressed block di
//!    file .ldb TIDAK bisa dibaca scan ini — .log (belum terkompresi)
//!    biasanya memuat data terbaru; bila gagal, jalur resmi tetap
//!    Backup JSON dari v2.9.9 lalu Restore di native.
//! 3. Parse link YT Music/YouTube (superset `/api/resolve` v2.9.9):
//!    song/playlist/album/artist.

use crate::store::*;
use serde_json::{json, Map, Value};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

// ============================ backup JSON ============================

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ImportMode {
    /// Sama seperti restore v2.9.9: array yang ada di file menggantikan.
    Replace,
    /// Gabung tanpa menghapus yang sudah ada (dedupe per id/nama).
    Merge,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ImportReport {
    pub favorites: usize,
    pub playlists: usize,
    pub playlist_tracks: usize,
    pub history: usize,
    pub saved: usize,
    pub stats: usize,
    pub downloads: usize,
    pub settings_applied: bool,
    pub native_applied: bool,
}

fn fmt_duration(secs: f64) -> String {
    if !secs.is_finite() || secs <= 0.0 { return String::new(); }
    let s = secs.round() as u64;
    if s >= 3600 { format!("{}:{:02}:{:02}", s / 3600, (s % 3600) / 60, s % 60) }
    else { format!("{}:{:02}", s / 60, s % 60) }
}
fn parse_duration(v: Option<&Value>) -> f64 {
    match v {
        Some(Value::Number(n)) => n.as_f64().unwrap_or(0.0).max(0.0),
        Some(Value::String(s)) => {
            let p: Vec<f64> = s.split(':').filter_map(|x| x.trim().parse().ok()).collect();
            match p.len() {
                2 => p[0] * 60.0 + p[1],
                3 => p[0] * 3600.0 + p[1] * 60.0 + p[2],
                1 => p[0],
                _ => 0.0,
            }
        }
        _ => 0.0,
    }
}
fn s_of(v: Option<&Value>) -> String {
    v.and_then(|x| x.as_str()).unwrap_or("").to_string()
}

/// Lagu -> JSON persis bentuk song v2.9.9 (`songFromItem`).
pub fn track_to_json(t: &Track) -> Value {
    json!({
        "videoId": t.id,
        "title": t.title,
        "artist": t.artist,
        "thumbnail": t.thumb,
        "duration": fmt_duration(t.dur),
    })
}
/// JSON lagu v2.9.9 -> Track. None bila videoId kosong.
pub fn track_from_json(v: &Value) -> Option<Track> {
    let id = s_of(v.get("videoId"));
    if id.is_empty() { return None; }
    let mut artist = s_of(v.get("artist"));
    if artist.is_empty() {
        if let Some(a) = v.get("artists").and_then(|a| a.as_array()) {
            let names: Vec<String> = a.iter()
                .map(|x| s_of(x.get("name"))).filter(|n| !n.is_empty()).collect();
            artist = names.join(", ");
        }
    }
    if artist.is_empty() { artist = s_of(v.get("subtitle")); }
    Some(Track {
        id,
        title: s_of(v.get("title")),
        artist,
        thumb: s_of(v.get("thumbnail")),
        dur: parse_duration(v.get("duration")),
        file: String::new(),
    })
}
fn tracks_from_json(v: Option<&Value>) -> Vec<Track> {
    v.and_then(|x| x.as_array())
        .map(|a| a.iter().filter_map(track_from_json).collect())
        .unwrap_or_default()
}

/// ISO-8601 UTC seperti `new Date().toISOString()` tanpa crate chrono.
pub fn iso_now() -> String {
    let ms = now_ms();
    let (secs, millis) = ((ms / 1000) as i64, ms % 1000);
    let days = secs.div_euclid(86400);
    let tod = secs.rem_euclid(86400);
    // civil-from-days (Howard Hinnant)
    let z = days + 719468;
    let era = z.div_euclid(146097);
    let doe = z.rem_euclid(146097);
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    format!("{:04}-{:02}-{:02}T{:02}:{:02}:{:02}.{:03}Z",
        y, m, d, tod / 3600, (tod % 3600) / 60, tod % 60, millis)
}
/// Nama file backup sama seperti v2.9.9: `rich-music-backup-YYYY-MM-DD.json`.
pub fn backup_filename() -> String {
    format!("rich-music-backup-{}.json", &iso_now()[..10])
}

/// Ekspor backup JSON persis format v2.9.9 (+ kunci "native" ekstra).
pub fn export_backup(store: &Store) -> String {
    let favorites: Vec<Value> = store.favorites.iter().map(track_to_json).collect();
    let playlists: Vec<Value> = store.playlists.iter().enumerate().map(|(i, p)| json!({
        "id": store.playlist_id(i),
        "name": p.name,
        "tracks": p.tracks.iter().map(track_to_json).collect::<Vec<_>>(),
    })).collect();
    let history: Vec<Value> = store.history.iter().map(|h| {
        let mut v = track_to_json(&h.track);
        v["playedAt"] = json!(h.last.saturating_mul(1000));
        v
    }).collect();
    let saved: Vec<Value> = store.saved.iter().map(|s| json!({
        "type": s.kind,
        "browseType": s.kind,
        "browseId": s.browse_id,
        "title": s.title,
        "subtitle": s.subtitle,
        "thumbnail": s.thumb,
    })).collect();
    let mut stats = Map::new();
    for (id, st) in &store.stats {
        stats.insert(id.clone(), json!({
            "title": st.title, "artist": st.artist, "thumbnail": st.thumb,
            "plays": st.plays, "secs": st.secs, "last": st.last_ms,
        }));
    }
    let data = json!({
        "app": "rich-music",
        "version": 2,
        "exportedAt": iso_now(),
        "favorites": favorites,
        "playlists": playlists,
        "history": history,
        "saved": saved,
        "stats": Value::Object(stats),
        "settings": {
            "theme": if store.light { "light" } else { "dark" },
            "vol": (store.volume.clamp(0.0, 1.0) * 100.0).round() as i64,
            "sb_on": store.sponsorblock,
            "yt_hq": store.yt_hq,
            "crossfade": store.crossfade_secs,
            "data_saver": store.low_quality,
            "autoplay": store.autoplay,
        },
        // Ekstra native; restore v2.9.9 mengabaikan kunci tak dikenal.
        "native": {
            "search_history": store.search_history,
            "pinned": store.pinned,
            "lib_sort": store.lib_sort,
            "lib_grid": store.lib_grid,
            "lib_filter": store.lib_filter,
            "accent": store.accent,
            "speed": store.speed,
            "notifications": store.notifications,
            "sleep_minutes": store.sleep_minutes,
            "muted": store.muted,
            "karaoke": store.karaoke,
            "shuffle": store.shuffle,
            "repeat": store.repeat,
            "queue_state": store.queue_state,
            "download_meta": store.download_meta,
            "downloads": store.downloads,
            "lyric_offset_global": store.lyric_offset_global,
            "lyric_offsets": store.lyric_offsets,
            "lib_collapsed": store.lib_collapsed,
            "fw_pos": store.fw_pos,
        },
    });
    serde_json::to_string_pretty(&data).unwrap_or_default()
}

/// Tulis backup ke file; kembalikan path-nya.
pub fn export_backup_to_file(store: &Store, path: &Path) -> Result<PathBuf, String> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    std::fs::write(path, export_backup(store)).map_err(|e| e.to_string())?;
    Ok(path.to_path_buf())
}

fn saved_from_json(v: &Value) -> Option<SavedItem> {
    let browse_id = s_of(v.get("browseId"));
    if browse_id.is_empty() { return None; }
    let kind_raw = s_of(v.get("type"));
    let kind = match kind_raw.as_str() {
        "artist" => "artist",
        "album" => "album",
        _ => "playlist",
    }.to_string();
    Some(SavedItem {
        browse_id, kind,
        title: s_of(v.get("title")),
        subtitle: s_of(v.get("subtitle")),
        thumb: s_of(v.get("thumbnail")),
    })
}
fn stats_from_json(v: &Value) -> BTreeMap<String, TrackStat> {
    let mut out = BTreeMap::new();
    if let Some(obj) = v.as_object() {
        for (id, st) in obj {
            if id.is_empty() || !st.is_object() { continue; }
            out.insert(id.clone(), TrackStat {
                title: s_of(st.get("title")),
                artist: s_of(st.get("artist")),
                thumb: s_of(st.get("thumbnail")),
                plays: st.get("plays").and_then(|x| x.as_u64()).unwrap_or(0),
                secs: st.get("secs").and_then(|x| x.as_f64()).unwrap_or(0.0).max(0.0),
                last_ms: st.get("last").and_then(|x| x.as_u64()).unwrap_or(0),
            });
        }
    }
    out
}

/// Impor backup JSON v2.9.9 ke store. Validasi sama seperti
/// `restoreLibrary()`: `app` harus "rich-music"/"smw" dan minimal satu
/// dari favorites/playlists/saved/history berupa array.
pub fn import_backup(store: &mut Store, text: &str, mode: ImportMode)
    -> Result<ImportReport, String>
{
    let d: Value = serde_json::from_str(text)
        .map_err(|_| "File backup bukan JSON yang valid".to_string())?;
    let app = s_of(d.get("app"));
    if app != "rich-music" && app != "smw" {
        return Err("Bukan file backup AdiPlay".into());
    }
    let has_lib = ["favorites", "playlists", "saved", "history"].iter()
        .any(|k| d.get(k).map(|v| v.is_array()).unwrap_or(false));
    if !has_lib { return Err("File backup kosong atau tidak valid".into()); }

    let mut rep = ImportReport::default();
    let merge = mode == ImportMode::Merge;

    if d.get("favorites").map(|v| v.is_array()).unwrap_or(false) {
        let favs = tracks_from_json(d.get("favorites"));
        rep.favorites = favs.len();
        if merge {
            for t in favs.into_iter().rev() {
                if !store.is_fav(&t.id) { store.favorites.insert(0, t); }
            }
        } else { store.favorites = favs; }
    }
    if let Some(pls) = d.get("playlists").and_then(|v| v.as_array()) {
        let mut new_pls: Vec<Playlist> = Vec::new();
        let mut new_ids: Vec<String> = Vec::new();
        for p in pls {
            let tracks = tracks_from_json(p.get("tracks"));
            rep.playlist_tracks += tracks.len();
            new_pls.push(Playlist { name: s_of(p.get("name")), tracks });
            new_ids.push(s_of(p.get("id")));
        }
        rep.playlists = new_pls.len();
        if merge {
            for (p, id) in new_pls.into_iter().zip(new_ids) {
                let exists = store.playlists.iter().enumerate().any(|(i, x)| {
                    (!id.is_empty() && store.playlist_id(i) == id) || x.name == p.name
                });
                if !exists {
                    store.playlists.push(p);
                    // jaga playlist_ids sejajar
                    while store.playlist_ids.len() < store.playlists.len() - 1 {
                        store.playlist_ids.push(String::new());
                    }
                    store.playlist_ids.push(id);
                }
            }
        } else {
            store.playlists = new_pls;
            store.playlist_ids = new_ids;
        }
    }
    if d.get("history").map(|v| v.is_array()).unwrap_or(false) {
        let stats_hint = d.get("stats").map(stats_from_json).unwrap_or_default();
        let mut hist: Vec<Hist> = Vec::new();
        if let Some(arr) = d.get("history").and_then(|v| v.as_array()) {
            for item in arr {
                if let Some(t) = track_from_json(item) {
                    if hist.iter().any(|h: &Hist| h.track.id == t.id) { continue; }
                    let played_ms = item.get("playedAt")
                        .and_then(|x| x.as_u64()).unwrap_or(0);
                    let count = stats_hint.get(&t.id).map(|s| s.plays as u32)
                        .filter(|&c| c > 0).unwrap_or(1);
                    hist.push(Hist { track: t, count, last: played_ms / 1000 });
                }
            }
        }
        hist.truncate(HISTORY_MAX);
        rep.history = hist.len();
        if merge {
            for h in hist {
                if let Some(e) = store.history.iter_mut().find(|x| x.track.id == h.track.id) {
                    e.count = e.count.max(h.count);
                    e.last = e.last.max(h.last);
                } else { store.history.push(h); }
            }
            store.history.sort_by(|a, b| b.last.cmp(&a.last));
            store.history.truncate(HISTORY_MAX);
        } else { store.history = hist; }
    }
    if d.get("saved").map(|v| v.is_array()).unwrap_or(false) {
        let items: Vec<SavedItem> = d.get("saved").and_then(|v| v.as_array())
            .map(|a| a.iter().filter_map(saved_from_json).collect())
            .unwrap_or_default();
        rep.saved = items.len();
        if merge {
            for it in items.into_iter().rev() {
                if !store.is_saved(&it.browse_id) { store.saved.insert(0, it); }
            }
        } else { store.saved = items; }
    }
    if let Some(st) = d.get("stats").filter(|v| v.is_object()) {
        let stats = stats_from_json(st);
        rep.stats = stats.len();
        if merge {
            for (id, s) in stats {
                match store.stats.get_mut(&id) {
                    Some(e) => {
                        e.plays = e.plays.max(s.plays);
                        e.secs = e.secs.max(s.secs);
                        e.last_ms = e.last_ms.max(s.last_ms);
                        if e.title.is_empty() { e.title = s.title; }
                        if e.artist.is_empty() { e.artist = s.artist; }
                        if e.thumb.is_empty() { e.thumb = s.thumb; }
                    }
                    None => { store.stats.insert(id, s); }
                }
            }
        } else { store.stats = stats; }
    }
    if let Some(set) = d.get("settings").filter(|v| v.is_object()) {
        rep.settings_applied = true;
        match s_of(set.get("theme")).as_str() {
            "light" => store.light = true,
            "dark" => store.light = false,
            _ => {}
        }
        if let Some(vol) = set.get("vol").and_then(|v| v.as_f64()) {
            store.volume = (vol / 100.0).clamp(0.0, 1.0) as f32;
            if vol > 0.0 { store.muted = false; }
        }
        if let Some(b) = set.get("sb_on").and_then(|v| v.as_bool()) { store.sponsorblock = b; }
        if let Some(b) = set.get("yt_hq").and_then(|v| v.as_bool()) { store.yt_hq = b; }
        if let Some(b) = set.get("data_saver").and_then(|v| v.as_bool()) { store.low_quality = b; }
        if let Some(b) = set.get("autoplay").and_then(|v| v.as_bool()) { store.autoplay = b; }
        if let Some(cf) = set.get("crossfade").and_then(|v| v.as_u64()) {
            store.set_crossfade(cf as u8); // nilai di luar [0,3,5,8] diabaikan
        }
    }
    if let Some(n) = d.get("native").filter(|v| v.is_object()) {
        rep.native_applied = true;
        if let Some(a) = n.get("search_history").and_then(|v| v.as_array()) {
            store.search_history = a.iter().filter_map(|x| x.as_str())
                .map(|s| s.to_string()).take(SEARCH_HISTORY_MAX).collect();
        }
        if let Some(a) = n.get("pinned").and_then(|v| v.as_array()) {
            store.pinned = a.iter().filter_map(|x| x.as_str())
                .map(|s| s.to_string()).collect();
        }
        if let Some(s) = n.get("lib_sort").and_then(|v| v.as_str()) { store.set_lib_sort(s); }
        if let Some(b) = n.get("lib_grid").and_then(|v| v.as_bool()) { store.lib_grid = b; }
        if let Some(s) = n.get("lib_filter").and_then(|v| v.as_str()) { store.set_lib_filter(s); }
        if let Some(s) = n.get("accent").and_then(|v| v.as_str()) {
            if !s.is_empty() { store.accent = s.to_string(); }
        }
        if let Some(f) = n.get("speed").and_then(|v| v.as_f64()) { store.set_speed(f as f32); }
        if let Some(b) = n.get("notifications").and_then(|v| v.as_bool()) { store.notifications = b; }
        if let Some(m) = n.get("sleep_minutes").and_then(|v| v.as_u64()) {
            store.set_sleep_minutes(m as u32);
        }
        if let Some(b) = n.get("muted").and_then(|v| v.as_bool()) { store.muted = b; }
        if let Some(b) = n.get("karaoke").and_then(|v| v.as_bool()) { store.karaoke = b; }
        if let Some(b) = n.get("shuffle").and_then(|v| v.as_bool()) { store.shuffle = b; }
        if let Some(r) = n.get("repeat").and_then(|v| v.as_u64()) {
            if r <= 2 { store.repeat = r as u8; }
        }
        if let Some(q) = n.get("queue_state") {
            if q.is_null() { store.queue_state = None; }
            else if let Ok(qs) = serde_json::from_value::<QueueState>(q.clone()) {
                store.queue_state = Some(qs);
            }
        }
        if let Some(m) = n.get("download_meta") {
            if let Ok(meta) = serde_json::from_value::<BTreeMap<String, DownloadMeta>>(m.clone()) {
                store.download_meta = meta;
            }
        }
        if let Some(f) = n.get("lyric_offset_global").and_then(|v| v.as_f64()) {
            store.lyric_offset_global = f as f32;
        }
        if let Some(m) = n.get("lyric_offsets") {
            if let Ok(off) = serde_json::from_value::<BTreeMap<String, f32>>(m.clone()) {
                store.lyric_offsets = off;
            }
        }
        if let Some(b) = n.get("lib_collapsed").and_then(|v| v.as_bool()) {
            store.lib_collapsed = b;
        }
        if let Some(a) = n.get("fw_pos").and_then(|v| v.as_array()) {
            if a.len() == 2 {
                if let (Some(l), Some(t)) = (a[0].as_f64(), a[1].as_f64()) {
                    store.fw_pos = Some([l as f32, t as f32]);
                }
            }
        }
        if let Some(a) = n.get("downloads").and_then(|v| v.as_array()) {
            let dls: Vec<Track> = a.iter()
                .filter_map(|x| serde_json::from_value::<Track>(x.clone()).ok())
                .filter(|t| !t.id.is_empty()).collect();
            if merge {
                for t in dls {
                    if !store.downloads.iter().any(|x| x.id == t.id) {
                        store.downloads.push(t);
                    }
                }
            } else if !dls.is_empty() { store.downloads = dls; }
        }
    }
    Ok(rep)
}

/// Impor dari file backup.
pub fn import_backup_file(store: &mut Store, path: &Path, mode: ImportMode)
    -> Result<ImportReport, String>
{
    let text = std::fs::read_to_string(path)
        .map_err(|e| format!("Tidak bisa membaca file backup: {}", e))?;
    import_backup(store, &text, mode)
}

// ===================== migrasi WebView2 / LevelDB =====================

#[derive(Clone, Debug, Default, PartialEq)]
pub struct MigrationReport {
    pub source_dir: Option<PathBuf>,
    pub keys_found: Vec<String>,
    pub favorites: usize,
    pub playlists: usize,
    pub history: usize,
    pub saved: usize,
    pub stats: usize,
    pub downloads: usize,
    pub skipped_reason: String,
}

/// Folder LevelDB localStorage WebView2 yang mungkin, urut prioritas.
/// Identifier asli v2.9.9 = `id.adiplay.rust` (tauri.conf.json);
/// `dev.adiplay.rust` ikut dicoba. Env `ADIPLAY_TAURI_DATA` menimpa semua
/// (untuk tes / lokasi manual).
pub fn webview_leveldb_candidates() -> Vec<PathBuf> {
    if let Ok(d) = std::env::var("ADIPLAY_TAURI_DATA") {
        return vec![PathBuf::from(d)];
    }
    let mut roots: Vec<PathBuf> = Vec::new();
    for var in ["LOCALAPPDATA", "APPDATA"] {
        if let Ok(d) = std::env::var(var) { roots.push(PathBuf::from(d)); }
    }
    if roots.is_empty() {
        if let Ok(h) = std::env::var("HOME") {
            roots.push(PathBuf::from(h).join(".local/share"));
        }
    }
    let mut out = Vec::new();
    for root in roots {
        for id in ["id.adiplay.rust", "dev.adiplay.rust"] {
            for rel in [
                "EBWebView/Default/Local Storage/leveldb",
                "EBWebView/Local Storage/leveldb",
                "Local Storage/leveldb",
            ] {
                out.push(root.join(id).join(rel));
            }
        }
    }
    out
}

/// Ekstrak JSON seimbang mulai di byte `start` (harus `[`/`{`/`"`),
/// menghormati string+escape. Kembalikan (teks, panjang byte).
fn extract_json_at(bytes: &[u8], start: usize) -> Option<(String, usize)> {
    let first = *bytes.get(start)?;
    if first == b'"' {
        let mut i = start + 1;
        while i < bytes.len() {
            match bytes[i] {
                b'\\' => i += 2,
                b'"' => {
                    let s = std::str::from_utf8(&bytes[start..=i]).ok()?;
                    return Some((s.to_string(), i + 1 - start));
                }
                _ => i += 1,
            }
        }
        return None;
    }
    if first != b'[' && first != b'{' { return None; }
    let mut depth = 0i64;
    let mut in_str = false;
    let mut i = start;
    while i < bytes.len() {
        let c = bytes[i];
        if in_str {
            match c {
                b'\\' => i += 1,
                b'"' => in_str = false,
                _ => {}
            }
        } else {
            match c {
                b'"' => in_str = true,
                b'[' | b'{' => depth += 1,
                b']' | b'}' => {
                    depth -= 1;
                    if depth == 0 {
                        let s = std::str::from_utf8(&bytes[start..=i]).ok()?;
                        return Some((s.to_string(), i + 1 - start));
                    }
                    if depth < 0 { return None; }
                }
                _ => {}
            }
        }
        i += 1;
    }
    None
}

/// Cari nilai JSON untuk key `smw_<name>` di satu blob LevelDB (UTF-8).
/// Format Chromium: key `_<origin>\0\x01smw_<name>`, lalu value diawali
/// byte encoding (\x00 UTF-8 / \x01 UTF-16) + isi JSON.stringify.
fn scan_key_utf8(bytes: &[u8], name: &str) -> Option<Value> {
    let needle = format!("smw_{}", name);
    let nb = needle.as_bytes();
    let mut found: Option<Value> = None;
    let mut pos = 0usize;
    while pos + nb.len() <= bytes.len() {
        let Some(rel) = find_subslice(&bytes[pos..], nb) else { break };
        let at = pos + rel;
        // key harus persis: byte sesudah nama bukan [A-Za-z0-9_]
        // (supaya smw_lib_sort tidak tertukar smw_lib_sort26)
        let after = bytes.get(at + nb.len()).copied();
        let exact = after.map(|c| !(c.is_ascii_alphanumeric() || c == b'_'))
            .unwrap_or(true);
        if exact {
            // nilai ada tidak jauh sesudah key (length-prefix LevelDB);
            // cari awal JSON dalam 256 byte berikutnya
            let win_end = (at + nb.len() + 256).min(bytes.len());
            let mut i = at + nb.len();
            // hanya token sesuai tipe key ini yang diterima, supaya
            // byte length-prefix LevelDB tidak tertangkap sebagai nilai
            let want_json = matches!(name, "fav" | "pls" | "sav" | "hist"
                | "srec" | "lib_pins26" | "stats" | "qstate" | "lib_sort26"
                | "lib_sort" | "lib_filter" | "theme" | "accent_theme" | "fw_pos");
            let want_bool = !want_json
                && !matches!(name, "crossfade" | "vol" | "lastQuote" | "lyr_off_global");
            let want_num = matches!(name, "crossfade" | "vol" | "lastQuote" | "lyr_off_global");
            'win: while i < win_end {
                let c = bytes[i];
                if want_json && (c == b'[' || c == b'{' || c == b'"') {
                    if let Some((txt, _)) = extract_json_at(bytes, i) {
                        if let Ok(v) = serde_json::from_str::<Value>(&txt) {
                            // validasi tipe per-key dilakukan pemanggil
                            found = Some(v);
                            break 'win;
                        }
                    }
                }
                // literal true/false untuk key boolean
                for lit in if want_bool { [&b"true"[..], &b"false"[..]] } else { [&b""[..], &b""[..]] } {
                    if !lit.is_empty() && bytes[i..].starts_with(lit) {
                        if let Ok(v) = serde_json::from_slice::<Value>(lit) {
                            found = Some(v);
                            break 'win;
                        }
                    }
                }
                // angka untuk key skalar (crossfade/vol/lastQuote)
                if want_num && (c.is_ascii_digit() || (c == b'-' && bytes.get(i + 1)
                    .map(|d| d.is_ascii_digit()).unwrap_or(false)))
                {
                    let mut j = i + 1;
                    while j < bytes.len()
                        && (bytes[j].is_ascii_digit() || bytes[j] == b'.')
                    { j += 1; }
                    if let Ok(v) = serde_json::from_slice::<Value>(&bytes[i..j]) {
                        if v.is_number() { found = Some(v); break 'win; }
                    }
                }
                i += 1;
            }
        }
        pos = at + nb.len();
    }
    found
}
fn find_subslice(hay: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || hay.len() < needle.len() { return None; }
    hay.windows(needle.len()).position(|w| w == needle)
}

/// Varian UTF-16LE: Chromium menyimpan string non-ASCII sebagai UTF-16
/// (byte encoding \x01). Scan pola `s\0m\0w\0_\0...`, decode jendela
/// sesudahnya sebagai UTF-16LE lalu ekstrak JSON-nya.
fn scan_key_utf16(bytes: &[u8], name: &str) -> Option<Value> {
    let needle: Vec<u8> = format!("smw_{}", name).encode_utf16()
        .flat_map(|u| u.to_le_bytes()).collect();
    let mut found: Option<Value> = None;
    let mut pos = 0usize;
    while pos + needle.len() <= bytes.len() {
        let Some(rel) = find_subslice(&bytes[pos..], &needle) else { break };
        let at = pos + rel;
        // decode sampai 2MB sesudah key sebagai UTF-16LE (paritas genap
        // dari awal key); JSON diambil dari kemunculan [/{/" pertama
        // yang valid. Key & value bisa beda encoding, jadi ini cadangan.
        for parity in [0usize, 1] {
            let start = at + needle.len() + parity;
            let end = (start + 2_000_000).min(bytes.len());
            if end <= start { continue; }
            let units: Vec<u16> = bytes[start..end].chunks_exact(2)
                .map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
            let text = String::from_utf16_lossy(&units);
            for (idx, ch) in text.char_indices().take(512) {
                if ch == '[' || ch == '{' || ch == '"' {
                    if let Some((txt, _)) = extract_json_at(text.as_bytes(), idx) {
                        if let Ok(v) = serde_json::from_str::<Value>(&txt) {
                            found = Some(v);
                        }
                    }
                    break;
                }
            }
            if found.is_some() { break; }
        }
        pos = at + needle.len();
    }
    found
}

/// Semua key smw_* yang dikenal dari app.js v2.9.9.
pub const SMW_KEYS: &[&str] = &[
    "fav", "pls", "sav", "hist", "stats", "qstate", "srec",
    "lib_pins26", "lib_sort26", "lib_grid26", "lib_sort", "lib_filter",
    "lib_collapsed", "crossfade", "sb_on", "autoplay", "data_saver",
    "yt_hq", "vol", "muted", "theme", "accent_theme", "notif26",
    "lastQuote", "karaoke", "lib_collapsed", "fw_pos", "lyr_off_global",
];


// ================= Snappy + blok tabel LevelDB =================
/// Dekompresi blok Snappy mentah (format Google: varint panjang asli,
/// lalu tag literal/copy). None bila korup.
pub fn snappy_decompress(input: &[u8]) -> Option<Vec<u8>> {
    fn varint(b: &[u8], i: &mut usize) -> Option<u64> {
        let mut v = 0u64; let mut shift = 0;
        loop {
            let c = *b.get(*i)?; *i += 1;
            v |= ((c & 0x7f) as u64) << shift;
            if c & 0x80 == 0 { return Some(v); }
            shift += 7;
            if shift > 63 { return None; }
        }
    }
    let mut i = 0usize;
    let total = varint(input, &mut i)? as usize;
    if total > 64 * 1024 * 1024 { return None; }
    let mut out: Vec<u8> = Vec::with_capacity(total);
    while i < input.len() {
        let tag = input[i]; i += 1;
        match tag & 0x03 {
            0 => { // literal
                let mut len = (tag >> 2) as usize;
                if len >= 60 {
                    let n = len - 59;
                    if i + n > input.len() { return None; }
                    len = 0;
                    for k in 0..n { len |= (input[i + k] as usize) << (8 * k); }
                    i += n;
                }
                len += 1;
                if i + len > input.len() { return None; }
                out.extend_from_slice(&input[i..i + len]);
                i += len;
            }
            1 => { // copy 1-byte offset
                let len = 4 + ((tag >> 2) & 0x7) as usize;
                let off = (((tag >> 5) as usize) << 8) | *input.get(i)? as usize;
                i += 1;
                if off == 0 || off > out.len() { return None; }
                for _ in 0..len { let b = out[out.len() - off]; out.push(b); }
            }
            2 => { // copy 2-byte offset
                let len = 1 + (tag >> 2) as usize;
                if i + 2 > input.len() { return None; }
                let off = u16::from_le_bytes([input[i], input[i + 1]]) as usize;
                i += 2;
                if off == 0 || off > out.len() { return None; }
                for _ in 0..len { let b = out[out.len() - off]; out.push(b); }
            }
            _ => { // copy 4-byte offset
                let len = 1 + (tag >> 2) as usize;
                if i + 4 > input.len() { return None; }
                let off = u32::from_le_bytes([input[i], input[i+1], input[i+2], input[i+3]]) as usize;
                i += 4;
                if off == 0 || off > out.len() { return None; }
                for _ in 0..len { let b = out[out.len() - off]; out.push(b); }
            }
        }
        if out.len() > total { return None; }
    }
    if out.len() == total { Some(out) } else { None }
}

fn ldb_varint(b: &[u8], i: &mut usize) -> Option<u64> {
    let mut v = 0u64; let mut shift = 0;
    loop {
        let c = *b.get(*i)?; *i += 1;
        v |= ((c & 0x7f) as u64) << shift;
        if c & 0x80 == 0 { return Some(v); }
        shift += 7;
        if shift > 63 { return None; }
    }
}
fn ldb_block(bytes: &[u8], off: u64, size: u64) -> Option<Vec<u8>> {
    let (off, size) = (off as usize, size as usize);
    let data = bytes.get(off..off.checked_add(size)?)?;
    let kind = *bytes.get(off + size)?; // trailer: 1 byte tipe + 4 crc
    match kind {
        0 => Some(data.to_vec()),
        1 => snappy_decompress(data),
        _ => None,
    }
}
/// Semua blok data terdekompresi dari file tabel LevelDB (.ldb/.sst):
/// footer -> index block -> handle blok data.
pub fn leveldb_table_blocks(bytes: &[u8]) -> Vec<Vec<u8>> {
    let mut out = Vec::new();
    if bytes.len() < 48 { return out; }
    let footer = &bytes[bytes.len() - 48..];
    // magic LevelDB 0xdb4775248b80fb57 little-endian di 8 byte terakhir
    if footer[40..48] != [0x57, 0xfb, 0x80, 0x8b, 0x24, 0x75, 0x47, 0xdb] {
        return out;
    }
    let mut i = 0usize;
    // metaindex handle (lewati), lalu index handle
    let _ = ldb_varint(footer, &mut i);
    let _ = ldb_varint(footer, &mut i);
    let (Some(idx_off), Some(idx_size)) = (ldb_varint(footer, &mut i), ldb_varint(footer, &mut i))
        else { return out };
    let Some(index) = ldb_block(bytes, idx_off, idx_size) else { return out };
    // entri index: shared/nonshared/vlen varint, key delta, value=handle;
    // 4 byte terakhir blok = jumlah restart
    if index.len() < 4 { return out; }
    let entries_end = index.len() - 4;
    let mut j = 0usize;
    let mut guard = 0;
    while j < entries_end && guard < 100_000 {
        guard += 1;
        let (Some(_shared), Some(nonshared), Some(vlen)) =
            (ldb_varint(&index, &mut j), ldb_varint(&index, &mut j), ldb_varint(&index, &mut j))
            else { break };
        j += nonshared as usize;
        if j + vlen as usize > entries_end { break; }
        let value = &index[j..j + vlen as usize];
        j += vlen as usize;
        let mut k = 0usize;
        if let (Some(off), Some(size)) = (ldb_varint(value, &mut k), ldb_varint(value, &mut k)) {
            if let Some(block) = ldb_block(bytes, off, size) { out.push(block); }
        }
    }
    out
}

/// Scan satu folder LevelDB -> peta key (tanpa prefix smw_) -> nilai JSON.
/// File .log/.ldb diurut mtime lama->baru, kemunculan valid terakhir menang.
pub fn scan_leveldb_dir(dir: &Path) -> BTreeMap<String, Value> {
    let mut files: Vec<(std::time::SystemTime, PathBuf)> = Vec::new();
    if let Ok(rd) = std::fs::read_dir(dir) {
        for e in rd.flatten() {
            let p = e.path();
            let ext = p.extension().and_then(|x| x.to_str()).unwrap_or("");
            if ext == "log" || ext == "ldb" || ext == "sst" {
                let mt = e.metadata().and_then(|m| m.modified())
                    .unwrap_or(std::time::SystemTime::UNIX_EPOCH);
                files.push((mt, p));
            }
        }
    }
    files.sort();
    let mut out: BTreeMap<String, Value> = BTreeMap::new();
    let mut lyr_off: BTreeMap<String, Value> = BTreeMap::new();
    for (_, p) in files {
        let Ok(raw) = std::fs::read(&p) else { continue };
        // gabung blok Snappy terdekompresi sesudah byte mentah supaya
        // scan string yang sama menemukannya (kemunculan terakhir menang)
        let mut bytes = raw.clone();
        for block in leveldb_table_blocks(&raw) {
            bytes.extend_from_slice(&[0xff; 8]);
            bytes.extend_from_slice(&block);
        }
        // offset lirik per lagu: smw_lyr_off_<videoId> = angka
        {
            let needle = b"smw_lyr_off_";
            let mut pos = 0usize;
            while pos + needle.len() <= bytes.len() {
                let Some(rel) = find_subslice(&bytes[pos..], needle) else { break };
                let at = pos + rel + needle.len();
                let mut end = at;
                while end < bytes.len()
                    && (bytes[end].is_ascii_alphanumeric()
                        || bytes[end] == b'-' || bytes[end] == b'_')
                { end += 1; }
                if end > at {
                    if let Ok(id) = std::str::from_utf8(&bytes[at..end]) {
                        if id != "global" {
                            // angka dalam 64 byte sesudah id
                            let win = (end + 64).min(bytes.len());
                            let mut i = end;
                            while i < win {
                                let c = bytes[i];
                                if c.is_ascii_digit()
                                    || (c == b'-' && bytes.get(i + 1)
                                        .map(|d| d.is_ascii_digit()).unwrap_or(false))
                                {
                                    let mut j = i + 1;
                                    while j < bytes.len()
                                        && (bytes[j].is_ascii_digit() || bytes[j] == b'.')
                                    { j += 1; }
                                    if let Ok(v) = serde_json::from_slice::<Value>(&bytes[i..j]) {
                                        if v.is_number() {
                                            lyr_off.insert(
                                                format!("lyr_off_{}", id), v);
                                        }
                                    }
                                    break;
                                }
                                i += 1;
                            }
                        }
                    }
                }
                pos = end.max(at);
            }
        }
        for key in SMW_KEYS {
            if let Some(v) = scan_key_utf8(&bytes, key)
                .or_else(|| scan_key_utf16(&bytes, key))
            {
                if value_type_ok(key, &v) {
                    out.insert(key.to_string(), v);
                }
            }
        }
    }
    out.extend(lyr_off);
    out
}
/// Tipe nilai yang masuk akal per key (menolak tangkapan scan yang salah).
fn value_type_ok(key: &str, v: &Value) -> bool {
    match key {
        "fav" | "pls" | "sav" | "hist" | "srec" | "lib_pins26" => v.is_array(),
        "stats" | "qstate" => v.is_object(),
        "lib_sort26" | "lib_sort" | "lib_filter" | "theme" | "accent_theme" => {
            v.as_str().map(|s| s.len() <= 32).unwrap_or(false)
        }
        "crossfade" | "vol" | "lastQuote" | "lyr_off_global" => v.is_number(),
        "fw_pos" => v.is_object(),
        _ => v.is_boolean(),
    }
}

/// Terapkan peta smw_* hasil scan ke store (mode Merge untuk library,
/// pengaturan ditimpa nilai v2.9.9). Mengembalikan laporan hitungan.
pub fn apply_smw_map(store: &mut Store, map: &BTreeMap<String, Value>)
    -> MigrationReport
{
    let mut rep = MigrationReport {
        keys_found: map.keys().cloned().collect(), ..Default::default()
    };
    // susun backup sintetis lalu pakai jalur impor yang sama (Merge)
    let mut backup = json!({ "app": "rich-music", "version": 2 });
    if let Some(v) = map.get("fav") { backup["favorites"] = v.clone(); }
    if let Some(v) = map.get("pls") { backup["playlists"] = v.clone(); }
    if let Some(v) = map.get("hist") { backup["history"] = v.clone(); }
    if let Some(v) = map.get("sav") { backup["saved"] = v.clone(); }
    if let Some(v) = map.get("stats") { backup["stats"] = v.clone(); }
    let mut settings = Map::new();
    if let Some(v) = map.get("theme") { settings.insert("theme".into(), v.clone()); }
    if let Some(v) = map.get("vol") { settings.insert("vol".into(), v.clone()); }
    if let Some(v) = map.get("sb_on") { settings.insert("sb_on".into(), v.clone()); }
    if let Some(v) = map.get("yt_hq") { settings.insert("yt_hq".into(), v.clone()); }
    if let Some(v) = map.get("crossfade") { settings.insert("crossfade".into(), v.clone()); }
    if let Some(v) = map.get("data_saver") { settings.insert("data_saver".into(), v.clone()); }
    if let Some(v) = map.get("autoplay") { settings.insert("autoplay".into(), v.clone()); }
    backup["settings"] = Value::Object(settings);
    if let Ok(r) = import_backup(store, &backup.to_string(), ImportMode::Merge) {
        rep.favorites = r.favorites;
        rep.playlists = r.playlists;
        rep.history = r.history;
        rep.saved = r.saved;
        rep.stats = r.stats;
    }
    // key di luar format backup
    if let Some(a) = map.get("srec").and_then(|v| v.as_array()) {
        store.search_history = a.iter().filter_map(|x| x.as_str())
            .map(|s| s.to_string()).take(SEARCH_HISTORY_MAX).collect();
    }
    if let Some(a) = map.get("lib_pins26").and_then(|v| v.as_array()) {
        store.pinned = a.iter().filter_map(|x| x.as_str())
            .map(|s| s.to_string()).collect();
    }
    if let Some(s) = map.get("lib_sort26").and_then(|v| v.as_str()) { store.set_lib_sort(s); }
    else if let Some(s) = map.get("lib_sort").and_then(|v| v.as_str()) { store.set_lib_sort(s); }
    if let Some(b) = map.get("lib_grid26").and_then(|v| v.as_bool()) { store.lib_grid = b; }
    if let Some(s) = map.get("lib_filter").and_then(|v| v.as_str()) { store.set_lib_filter(s); }
    if let Some(s) = map.get("accent_theme").and_then(|v| v.as_str()) {
        if !s.is_empty() { store.accent = s.to_string(); }
    }
    if let Some(b) = map.get("notif26").and_then(|v| v.as_bool()) { store.notifications = b; }
    if let Some(b) = map.get("muted").and_then(|v| v.as_bool()) { store.muted = b; }
    if let Some(b) = map.get("karaoke").and_then(|v| v.as_bool()) { store.karaoke = b; }
    if let Some(n) = map.get("lastQuote").and_then(|v| v.as_i64()) { store.last_quote = n; }
    if let Some(b) = map.get("lib_collapsed").and_then(|v| v.as_bool()) {
        store.lib_collapsed = b;
    }
    if let Some(f) = map.get("lyr_off_global").and_then(|v| v.as_f64()) {
        store.lyric_offset_global = f as f32;
    }
    for (k, v) in map {
        if let Some(id) = k.strip_prefix("lyr_off_") {
            if id != "global" {
                if let Some(f) = v.as_f64() {
                    store.lyric_offsets.insert(id.to_string(), f as f32);
                }
            }
        }
    }
    if let Some(o) = map.get("fw_pos").filter(|v| v.is_object()) {
        let l = o.get("l").and_then(|x| x.as_f64());
        let t = o.get("t").and_then(|x| x.as_f64());
        if let (Some(l), Some(t)) = (l, t) {
            store.fw_pos = Some([l as f32, t as f32]);
        }
    }
    if let Some(q) = map.get("qstate").filter(|v| v.is_object()) {
        if let Some(qs) = queue_state_from_smw(q) {
            store.shuffle = qs.shuffle;
            store.repeat = qs.repeat;
            store.speed = qs.speed;
            store.queue_state = Some(qs);
        }
    }
    rep
}

/// `smw_qstate` v2.9.9 -> QueueState native.
pub fn queue_state_from_smw(v: &Value) -> Option<QueueState> {
    let arr = v.get("queue")?.as_array()?;
    let queue: Vec<QueueTrack> = arr.iter().filter_map(|item| {
        track_from_json(item).map(|t| QueueTrack {
            track: t,
            user: item.get("_user").and_then(|x| x.as_bool()).unwrap_or(false),
        })
    }).take(QUEUE_STATE_MAX).collect();
    if queue.is_empty() { return None; }
    let index = v.get("index").and_then(|x| x.as_u64()).unwrap_or(0) as usize;
    Some(QueueState {
        index: index.min(queue.len() - 1),
        queue,
        shuffle: v.get("shuffle").and_then(|x| x.as_bool()).unwrap_or(false),
        repeat: match v.get("repeat").and_then(|x| x.as_u64()) {
            Some(1) => 1, Some(2) => 2, _ => 0,
        },
        speed: v.get("speed").and_then(|x| x.as_f64())
            .filter(|s| *s > 0.0).unwrap_or(1.0) as f32,
        context: s_of(v.get("context")),
        position_secs: 0.0,
    })
}

/// Migrasi paksa dari folder LevelDB tertentu (merge ke store).
pub fn migrate_from_leveldb(store: &mut Store, dir: &Path) -> MigrationReport {
    let map = scan_leveldb_dir(dir);
    if map.is_empty() {
        return MigrationReport {
            source_dir: Some(dir.to_path_buf()),
            skipped_reason: "Tidak ada data smw_* terbaca di folder LevelDB itu \
                (folder salah / data kosong). Pakai Backup JSON \
                dari v2.9.9 lalu Restore.".into(),
            ..Default::default()
        };
    }
    let mut rep = apply_smw_map(store, &map);
    rep.downloads = migrate_indexeddb_downloads(store);
    rep.source_dir = Some(dir.to_path_buf());
    store.migrated_from_tauri = true;
    store.migrated_at = now_secs();
    rep
}

/// Migrasi otomatis sekali jalan: hanya bila belum pernah migrasi DAN
/// library native masih kosong (supaya data native tidak tertimpa).
/// Panggil saat startup sebelum UI tampil, lalu `store.save()` bila
/// `report.keys_found` tidak kosong. Kegagalan = laporan skipped, bukan error.
pub fn auto_migrate_if_needed(store: &mut Store) -> MigrationReport {
    if store.migrated_from_tauri {
        return MigrationReport { skipped_reason: "Sudah pernah migrasi".into(),
            ..Default::default() };
    }
    if !store.is_empty_library() {
        return MigrationReport {
            skipped_reason: "Library native sudah berisi; migrasi otomatis dilewati \
                (pakai migrate_from_leveldb / Restore untuk gabung manual)".into(),
            ..Default::default() };
    }
    for dir in webview_leveldb_candidates() {
        if dir.is_dir() {
            let rep = migrate_from_leveldb(store, &dir);
            if !rep.keys_found.is_empty() { return rep; }
        }
    }
    MigrationReport {
        skipped_reason: "Folder WebView2 v2.9.9 tidak ditemukan / tidak terbaca".into(),
        ..Default::default()
    }
}


// ================= migrasi unduhan IndexedDB v2.9.9 =================
/// Folder blob IndexedDB WebView2 yang mungkin (turunan kandidat LevelDB).
pub fn indexeddb_blob_candidates() -> Vec<PathBuf> {
    let mut out = Vec::new();
    for dir in webview_leveldb_candidates() {
        // .../EBWebView/Default/Local Storage/leveldb -> .../EBWebView/Default/IndexedDB
        let mut anc = dir.as_path();
        for _ in 0..3 { anc = match anc.parent() { Some(p) => p, None => break }; }
        out.push(anc.join("IndexedDB"));
        out.push(dir.join("../IndexedDB"));
    }
    out.sort(); out.dedup(); out
}
fn collect_files(dir: &Path, depth: usize, out: &mut Vec<PathBuf>) {
    if depth > 6 || out.len() > 5000 { return; }
    if let Ok(rd) = std::fs::read_dir(dir) {
        for e in rd.flatten() {
            let p = e.path();
            if p.is_dir() { collect_files(&p, depth + 1, out); }
            else { out.push(p); }
        }
    }
}
fn mp4_atom_text(bytes: &[u8], atom: &[u8; 4]) -> Option<String> {
    // cari atom ©nam/©ART lalu data atom di dalamnya (header 16 byte)
    let mut i = 0usize;
    while i + 8 < bytes.len().min(2_000_000) {
        if &bytes[i + 4..i + 8] == atom {
            let size = u32::from_be_bytes([bytes[i], bytes[i+1], bytes[i+2], bytes[i+3]]) as usize;
            let end = (i + size).min(bytes.len());
            // data atom: size(4) 'data'(4) type(4) locale(4) teks
            let mut j = i + 8;
            while j + 16 <= end {
                if &bytes[j + 4..j + 8] == b"data" {
                    let txt = String::from_utf8_lossy(&bytes[j + 16..end]).trim().to_string();
                    if !txt.is_empty() && txt.chars().all(|c| !c.is_control()) {
                        return Some(txt.chars().take(120).collect());
                    }
                }
                j += 1;
            }
            return None;
        }
        i += 1;
    }
    None
}
fn fnv_hash(bytes: &[u8]) -> u64 {
    let mut h = 0xcbf29ce484222325u64;
    for b in bytes.iter().step_by(997) {
        h ^= *b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    h ^ bytes.len() as u64
}
/// Salin blob audio IndexedDB v2.9.9 (ftyp m4a/mp4) ke folder unduhan
/// native + daftarkan di store.downloads. Idempoten via hash isi.
/// Metadata judul/artis dari atom ©nam/©ART bila ada; bila tidak,
/// judul jujur "Unduhan v2.9.9" (pemetaan videoId IndexedDB tidak
/// bisa dipastikan tanpa parser V8 serializer Chromium).
pub fn migrate_indexeddb_downloads(store: &mut Store) -> usize {
    let dest_dir = crate::store::data_dir().join("downloads");
    let mut files = Vec::new();
    for root in indexeddb_blob_candidates() {
        if root.is_dir() { collect_files(&root, 0, &mut files); }
    }
    let mut added = 0usize;
    let mut n = 0usize;
    for f in files {
        let Ok(bytes) = std::fs::read(&f) else { continue };
        if bytes.len() < 100_000 || bytes.len() > 200_000_000 { continue; }
        if bytes.get(4..8) != Some(b"ftyp".as_slice()) { continue; }
        n += 1;
        let id = format!("idb-{:016x}", fnv_hash(&bytes));
        if store.downloads.iter().any(|t| t.id == id) { continue; }
        if std::fs::create_dir_all(&dest_dir).is_err() { break; }
        let dest = dest_dir.join(format!("migrasi-{}.m4a", &id[4..]));
        if !dest.exists() && std::fs::write(&dest, &bytes).is_err() { continue; }
        let title = mp4_atom_text(&bytes, b"\xa9nam")
            .unwrap_or_else(|| format!("Unduhan v2.9.9 {}", n));
        let artist = mp4_atom_text(&bytes, b"\xa9ART")
            .unwrap_or_else(|| "Dari IndexedDB v2.9.9".into());
        store.downloads.push(Track {
            id: id.clone(), title, artist, thumb: String::new(), dur: 0.0,
            file: dest.to_string_lossy().to_string(),
        });
        store.finish_download(&id, bytes.len() as u64);
        added += 1;
    }
    added
}

// ======================= parse link YT Music =======================

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum YtLink {
    Song { video_id: String, playlist_id: Option<String> },
    Playlist { id: String },
    /// id bisa browseId album `MPRE...` atau playlist album `OLAK5uy_...`.
    Album { id: String },
    Artist { browse_id: String },
}
impl YtLink {
    /// Label Indonesia untuk UI/toast.
    pub fn kind_label(&self) -> &'static str {
        match self {
            YtLink::Song { .. } => "lagu",
            YtLink::Playlist { .. } => "playlist",
            YtLink::Album { .. } => "album",
            YtLink::Artist { .. } => "artis",
        }
    }
}

fn pct_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            let hex = std::str::from_utf8(&b[i + 1..i + 3]).unwrap_or("");
            if let Ok(n) = u8::from_str_radix(hex, 16) {
                out.push(n); i += 3; continue;
            }
        }
        out.push(if b[i] == b'+' { b' ' } else { b[i] });
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}
fn query_param(query: &str, key: &str) -> Option<String> {
    for pair in query.split('&') {
        let mut it = pair.splitn(2, '=');
        if it.next() == Some(key) {
            let v = pct_decode(it.next().unwrap_or(""));
            if !v.is_empty() { return Some(v); }
        }
    }
    None
}
fn is_id_charset(s: &str) -> bool {
    !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}
fn classify_bare_id(id: &str) -> Option<YtLink> {
    if !is_id_charset(id) { return None; }
    if id.starts_with("MPRE") { return Some(YtLink::Album { id: id.into() }); }
    if id.starts_with("OLAK") { return Some(YtLink::Album { id: id.into() }); }
    if id.starts_with("UC") && id.len() >= 20 {
        return Some(YtLink::Artist { browse_id: id.into() });
    }
    if id.starts_with("PL") || id.starts_with("VL") || id.starts_with("RD")
        || id.starts_with("UU") || id.starts_with("LL") || id.starts_with("FL")
    {
        return Some(YtLink::Playlist { id: id.into() });
    }
    if id.len() == 11 {
        return Some(YtLink::Song { video_id: id.into(), playlist_id: None });
    }
    None
}

/// Parse link YT Music/YouTube jadi id yang bisa diimpor/dibuka.
/// Superset `/api/resolve` v2.9.9 (tambah youtu.be, /shorts/, /live/,
/// /embed/, id polos, album OLAK). Urutan sama seperti v2.9.9:
/// ada `v=` -> lagu (playlistId ikut), `list=` saja -> playlist/album.
pub fn parse_yt_link(raw: &str) -> Result<YtLink, String> {
    let raw = raw.trim();
    if raw.is_empty() { return Err("Link kosong".into()); }
    if let Some(l) = classify_bare_id(raw) { return Ok(l); }
    let with_scheme = if raw.contains("://") { raw.to_string() }
        else { format!("https://{}", raw) };
    let after_scheme = with_scheme.splitn(2, "://").nth(1).unwrap_or("");
    let (host_path, query) = match after_scheme.split_once('?') {
        Some((h, q)) => (h, q.split('#').next().unwrap_or("")),
        None => (after_scheme.split('#').next().unwrap_or(""), ""),
    };
    let mut parts = host_path.splitn(2, '/');
    let host = parts.next().unwrap_or("").to_ascii_lowercase();
    let path = parts.next().unwrap_or("");
    let segs: Vec<String> = path.split('/').filter(|s| !s.is_empty())
        .map(pct_decode).collect();
    let list = query_param(query, "list");
    let v = query_param(query, "v");

    if host == "youtu.be" || host.ends_with(".youtu.be") {
        if let Some(id) = segs.first().filter(|s| is_id_charset(s)) {
            return Ok(YtLink::Song { video_id: id.clone(), playlist_id: list });
        }
    }
    if let Some(vid) = v.filter(|s| is_id_charset(s)) {
        return Ok(YtLink::Song { video_id: vid, playlist_id: list });
    }
    // /shorts/<id> /live/<id> /embed/<id> /watch/<id>
    if segs.len() >= 2 && ["shorts", "live", "embed", "watch", "v"].contains(&segs[0].as_str())
        && is_id_charset(&segs[1])
    {
        return Ok(YtLink::Song { video_id: segs[1].clone(), playlist_id: list });
    }
    if let Some(list_id) = list {
        if list_id.starts_with("OLAK") {
            return Ok(YtLink::Album { id: list_id });
        }
        return Ok(YtLink::Playlist { id: list_id });
    }
    if segs.len() >= 2 {
        match segs[0].as_str() {
            "channel" if is_id_charset(&segs[1]) => {
                return Ok(YtLink::Artist { browse_id: segs[1].clone() });
            }
            "browse" if is_id_charset(&segs[1]) => {
                if segs[1].starts_with("MPRE") {
                    return Ok(YtLink::Album { id: segs[1].clone() });
                }
                if segs[1].starts_with("UC") {
                    return Ok(YtLink::Artist { browse_id: segs[1].clone() });
                }
                return Ok(YtLink::Playlist { id: segs[1].clone() });
            }
            "playlist" => {
                if let Some(id) = query_param(query, "list") {
                    return Ok(YtLink::Playlist { id });
                }
            }
            _ => {}
        }
    }
    Err("Link tidak dikenali. Tempel link playlist/album/artis/lagu YouTube Music.".into())
}

#[cfg(test)]
mod snappy_tests {
    use super::*;
    #[test]
    fn snappy_literal_and_copy() {
        // "abcabcabc" : varint 9, literal 3 "abc", copy2 len6 off3
        let data = [9u8, 8, b'a', b'b', b'c', (5 << 2) | 2, 3, 0];
        assert_eq!(snappy_decompress(&data).unwrap(), b"abcabcabc");
        assert!(snappy_decompress(&[9, 8, b'a']).is_none());
    }
    #[test]
    fn snappy_long_literal() {
        let mut data = vec![200u8, 1, 240, 199];
        data.extend(std::iter::repeat(b'x').take(200));
        assert_eq!(snappy_decompress(&data).unwrap().len(), 200);
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    fn tr(id: &str, title: &str, artist: &str) -> Track {
        Track { id: id.into(), title: title.into(), artist: artist.into(),
            thumb: "https://i.ytimg.com/vi/x/hq.jpg".into(), dur: 225.0, file: String::new() }
    }
    /// Contoh backup persis keluaran backupLibrary() v2.9.9.
    const V299_BACKUP: &str = r#"{
      "app": "rich-music", "version": 2, "exportedAt": "2026-12-24T15:00:00.000Z",
      "favorites": [{"videoId":"abc12345678","title":"Lagu Satu","artist":"Artis A",
        "artistBrowseId":"UCaaaaaaaaaaaaaaaaaaaaaa","thumbnail":"https://x/1.jpg",
        "duration":"3:45","playlistId":""}],
      "playlists": [{"id":"local_1735000000000","name":"Favoritku","tracks":[
        {"videoId":"def12345678","title":"Lagu Dua","artist":"Artis B",
         "thumbnail":"https://x/2.jpg","duration":"1:02:03"}]}],
      "history": [{"videoId":"abc12345678","title":"Lagu Satu","artist":"Artis A",
        "thumbnail":"https://x/1.jpg","duration":"3:45","playedAt":1735000000000}],
      "saved": [{"type":"album","browseType":"album","browseId":"MPREb_123",
        "title":"Album X","subtitle":"Artis A","thumbnail":"https://x/a.jpg"},
        {"type":"artist","browseType":"artist","browseId":"UCaaaaaaaaaaaaaaaaaaaaaa",
        "title":"Artis A","subtitle":"","thumbnail":"https://x/b.jpg"}],
      "stats": {"abc12345678":{"title":"Lagu Satu","artist":"Artis A",
        "thumbnail":"https://x/1.jpg","plays":5,"secs":900.5,"last":1735000000000}},
      "settings": {"theme":"dark","vol":80,"sb_on":true,"yt_hq":false,
        "crossfade":5,"data_saver":true,"autoplay":true}
    }"#;

    #[test]
    fn import_v299_backup_exact() {
        let mut s = Store::default();
        let rep = import_backup(&mut s, V299_BACKUP, ImportMode::Replace).unwrap();
        assert_eq!((rep.favorites, rep.playlists, rep.history, rep.saved, rep.stats),
                   (1, 1, 1, 2, 1));
        assert_eq!(s.favorites[0].dur, 225.0);
        assert_eq!(s.playlists[0].tracks[0].dur, 3723.0);
        assert_eq!(s.playlist_id(0), "local_1735000000000");
        assert_eq!(s.history[0].count, 5); // dari stats.plays
        assert_eq!(s.history[0].last, 1735000000);
        assert_eq!(s.saved_albums().len(), 1);
        assert_eq!(s.saved_artists().len(), 1);
        assert_eq!(s.total_plays(), 5);
        assert_eq!(s.volume, 0.8);
        assert!(s.low_quality && s.sponsorblock && !s.light);
        assert_eq!(s.crossfade_secs, 5);
    }
    #[test]
    fn export_then_import_roundtrip_and_shape() {
        let mut s = Store::default();
        import_backup(&mut s, V299_BACKUP, ImportMode::Replace).unwrap();
        s.push_search("lagu satu");
        s.toggle_pin("fav");
        let out = export_backup(&s);
        let v: Value = serde_json::from_str(&out).unwrap();
        // kunci persis backup v2.9.9 (+native)
        for k in ["app", "version", "exportedAt", "favorites", "playlists",
                  "history", "saved", "stats", "settings"] {
            assert!(v.get(k).is_some(), "missing {}", k);
        }
        assert_eq!(v["app"], "rich-music");
        assert_eq!(v["version"], 2);
        assert_eq!(v["favorites"][0]["videoId"], "abc12345678");
        assert_eq!(v["favorites"][0]["duration"], "3:45");
        assert_eq!(v["playlists"][0]["id"], "local_1735000000000");
        assert_eq!(v["saved"][0]["browseId"], "MPREb_123");
        assert_eq!(v["stats"]["abc12345678"]["plays"], 5);
        assert_eq!(v["settings"]["vol"], 80);
        assert_eq!(v["settings"]["data_saver"], true);
        let mut s2 = Store::default();
        import_backup(&mut s2, &out, ImportMode::Replace).unwrap();
        assert_eq!(s2.favorites, s.favorites);
        assert_eq!(s2.playlists[0].name, "Favoritku");
        assert_eq!(s2.search_history, vec!["lagu satu".to_string()]);
        assert!(s2.is_pinned("fav"));
        assert_eq!(s2.total_plays(), 5);
    }
    #[test]
    fn import_rejects_foreign_and_merge_dedupes() {
        let mut s = Store::default();
        assert!(import_backup(&mut s, r#"{"app":"lain","favorites":[]}"#,
            ImportMode::Replace).is_err());
        assert!(import_backup(&mut s, r#"{"app":"rich-music"}"#,
            ImportMode::Replace).is_err());
        assert!(import_backup(&mut s, "bukan json", ImportMode::Replace).is_err());
        import_backup(&mut s, V299_BACKUP, ImportMode::Merge).unwrap();
        import_backup(&mut s, V299_BACKUP, ImportMode::Merge).unwrap();
        assert_eq!(s.favorites.len(), 1);
        assert_eq!(s.playlists.len(), 1);
        assert_eq!(s.saved.len(), 2);
        assert_eq!(s.total_plays(), 5); // merge stats = max, bukan jumlah
    }
    #[test]
    fn leveldb_string_scan_utf8_and_utf16() {
        // tiruan potongan .log Chromium: _<origin>\0\x01smw_fav + \x00<json>
        let mut blob: Vec<u8> = Vec::new();
        blob.extend_from_slice(b"_\x01http://localhost\x00\x01smw_fav\x00");
        blob.extend_from_slice(br#"[{"videoId":"abc12345678","title":"Satu","artist":"A","thumbnail":"","duration":"3:45"}]"#);
        blob.extend_from_slice(b"\x00\x01smw_crossfade\x00" );
        blob.extend_from_slice(b"8");
        blob.extend_from_slice(b"\x00\x01smw_lib_sort\x00\"az\"");
        blob.extend_from_slice(b"\x00\x01smw_lib_sort26\x00\"za\"");
        blob.extend_from_slice(b"\x00\x01smw_srec\x00[\"halo\"]");
        let dir = std::env::temp_dir().join(format!("adiplay-ldb-test-{}", now_ms()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("000003.log"), &blob).unwrap();
        // UTF-16LE untuk smw_theme
        let mut blob16: Vec<u8> = Vec::new();
        for u in "smw_theme".encode_utf16() { blob16.extend_from_slice(&u.to_le_bytes()); }
        blob16.extend_from_slice(&[0, 1]);
        for u in "\"light\"".encode_utf16() { blob16.extend_from_slice(&u.to_le_bytes()); }
        std::fs::write(dir.join("000005.log"), &blob16).unwrap();

        let map = scan_leveldb_dir(&dir);
        assert!(map.contains_key("fav"), "keys: {:?}", map.keys().collect::<Vec<_>>());
        assert_eq!(map["lib_sort"], json!("az"));   // tidak tertukar sort26
        assert_eq!(map["lib_sort26"], json!("za"));
        assert_eq!(map["srec"], json!(["halo"]));
        let mut s = Store::default();
        let rep = migrate_from_leveldb(&mut s, &dir);
        assert_eq!(rep.favorites, 1);
        assert_eq!(s.favorites[0].title, "Satu");
        assert_eq!(s.search_history, vec!["halo".to_string()]);
        assert_eq!(s.lib_sort, "za"); // sort26 menang atas sort lama
        assert!(s.migrated_from_tauri);
        let _ = std::fs::remove_dir_all(&dir);
    }
    #[test]
    fn parse_yt_links() {
        assert_eq!(parse_yt_link("https://music.youtube.com/watch?v=abc12345678&list=PLxyz").unwrap(),
            YtLink::Song { video_id: "abc12345678".into(), playlist_id: Some("PLxyz".into()) });
        assert_eq!(parse_yt_link("https://music.youtube.com/playlist?list=PLabc123").unwrap(),
            YtLink::Playlist { id: "PLabc123".into() });
        assert_eq!(parse_yt_link("https://music.youtube.com/playlist?list=OLAK5uy_abc").unwrap(),
            YtLink::Album { id: "OLAK5uy_abc".into() });
        assert_eq!(parse_yt_link("https://music.youtube.com/browse/MPREb_xyz").unwrap(),
            YtLink::Album { id: "MPREb_xyz".into() });
        assert_eq!(parse_yt_link("https://music.youtube.com/channel/UCaaaaaaaaaaaaaaaaaaaaaa").unwrap(),
            YtLink::Artist { browse_id: "UCaaaaaaaaaaaaaaaaaaaaaa".into() });
        assert_eq!(parse_yt_link("https://youtu.be/abc12345678?t=10").unwrap(),
            YtLink::Song { video_id: "abc12345678".into(), playlist_id: None });
        assert_eq!(parse_yt_link("music.youtube.com/watch?v=abc12345678").unwrap(),
            YtLink::Song { video_id: "abc12345678".into(), playlist_id: None });
        assert_eq!(parse_yt_link("https://www.youtube.com/shorts/abc12345678").unwrap(),
            YtLink::Song { video_id: "abc12345678".into(), playlist_id: None });
        assert!(parse_yt_link("https://example.com/foo").is_err());
        assert!(parse_yt_link("").is_err());
    }
    #[test]
    fn iso_and_filename_shape() {
        let iso = iso_now();
        assert_eq!(iso.len(), 24, "{}", iso); // YYYY-MM-DDTHH:MM:SS.mmmZ
        assert!(backup_filename().starts_with("rich-music-backup-"));
        assert!(backup_filename().ends_with(".json"));
        let _ = tr("x", "y", "z");
    }
}
