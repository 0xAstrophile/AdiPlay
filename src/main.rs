#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
mod core_a;
mod fmp4;
mod http;
mod integrations;
mod integrations_ui;
mod migrate;
mod player;
mod progressive;
mod server;
mod sharecard;
mod store;
mod stream;
mod update;
mod yt;

use eframe::egui;
use egui::{Color32, FontFamily, FontId, Pos2, Rect, Sense, Stroke, Vec2};
use serde_json::Value;
use std::collections::HashMap;
use std::sync::mpsc::{channel, Receiver, Sender};
use store::{SavedItem, Store, Track};

const VERSION: &str = "v3.2.4-native";
const QUOTES: &[&str] = &[
    "“Sesungguhnya bersama kesulitan ada kemudahan.” — QS Asy-Syarh 94:6",
    "“Allah tidak membebani seseorang melainkan sesuai kesanggupannya.” — QS Al-Baqarah 2:286",
    "“Barang siapa bertawakal kepada Allah, niscaya Allah akan mencukupkan keperluannya.” — QS At-Talaq 65:3",
    "“Ingatlah kepada-Ku, niscaya Aku ingat kepadamu.” — QS Al-Baqarah 2:152",
    "“Janganlah kamu berputus asa dari rahmat Allah.” — QS Az-Zumar 39:53",
    "“Dan Dia bersamamu di mana saja kamu berada.” — QS Al-Hadid 57:4",
    "“Sesungguhnya Allah beserta orang-orang yang sabar.” — QS Al-Baqarah 2:153",
    "“Maka nikmat Tuhanmu yang manakah yang kamu dustakan?” — QS Ar-Rahman 55:13",
    "“Ya Tuhanku, tambahkanlah kepadaku ilmu.” — QS Ta-Ha 20:114",
    "“Sesungguhnya Allah menyukai orang-orang yang berbuat baik.” — QS Al-Baqarah 2:195",
    "“Dan tolong-menolonglah kamu dalam kebajikan dan takwa.” — QS Al-Ma’idah 5:2",
    "Pagi ini nggak harus sempurna, yang penting mulai dulu.",
    "Kopi boleh pahit, semangat jangan ikut pahit.",
    "Pelan-pelan juga sampai, yang penting nggak berhenti.",
    "Kalau capek, istirahat. Bukan menyerah, cuma jeda.",
    "Satu langkah kecil hari ini tetap langkah maju.",
    "Guru hebat juga manusia, boleh tarik napas dulu.",
    "Senyum pagi ini gratis, efeknya bisa seharian.",
    "Kerja ikhlas itu capeknya beda, pulangnya lebih ringan.",
    "Semangat itu kadang cuma soal berani mulai lagi.",
    "Ngajar itu menanam, hasilnya nggak selalu langsung kelihatan.",
    "Sabar hari ini, panennya bisa bertahun-tahun lagi.",
    "Lelah boleh, mengeluh sebentar boleh, berhenti jangan.",
    "Hidup nggak selalu mudah, tapi selalu ada yang bisa disyukuri.",
    "Semoga langkah hari ini diringankan dan diberkahi.",
    "Awali dengan Bismillah, jalani dengan sabar, akhiri dengan syukur.",
    "Rezeki paling tenang itu hati yang merasa cukup.",
    "Kebaikan kecil di kelas bisa tinggal lama di ingatan anak.",
    "Jangan tunggu mood bagus buat mulai, mulai dulu mood nyusul.",
    "Tetap jadi guru yang anak-anak ingat dengan senyum.",
];

fn enc(s: &str) -> String {
    let mut o = String::new();
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => o.push(b as char),
            _ => o += &format!("%{:02X}", b),
        }
    }
    o
}
fn fmt_t(sec: f64) -> String {
    if !sec.is_finite() || sec < 0.0 { return "0:00".into(); }
    let s = sec as u64;
    if s >= 3600 { format!("{}:{:02}:{:02}", s / 3600, (s % 3600) / 60, s % 60) }
    else { format!("{}:{:02}", s / 60, s % 60) }
}
fn parse_dur(s: &str) -> f64 {
    let t = s.trim().replace('.', ":");
    let p: Vec<f64> = t.split(':').filter_map(|x| x.trim().parse().ok()).collect();
    match p.len() { 2 => p[0] * 60.0 + p[1], 3 => p[0] * 3600.0 + p[1] * 60.0 + p[2], _ => 0.0 }
}
fn dur_of_value(v: &Value) -> f64 {
    let mut d = v.get("dur").and_then(|x| x.as_f64()).unwrap_or(0.0);
    if d <= 0.0 { d = v.get("duration").and_then(|x| x.as_f64()).unwrap_or(0.0); }
    if d <= 0.0 {
        d = v.get("duration").and_then(|x| x.as_str()).map(parse_dur).unwrap_or(0.0);
    }
    if d <= 0.0 { d = v.get("lengthSeconds").and_then(|x| x.as_f64()).unwrap_or(0.0); }
    if d <= 0.0 {
        if let Some(sub) = v.get("subtitle").and_then(|x| x.as_str()) {
            for part in sub.split('•') {
                let dd = parse_dur(part.trim());
                if dd > 0.0 { d = dd; break; }
            }
        }
    }
    d
}
fn track_of(v: &Value) -> Option<Track> {
    if let Some(t) = v.get("track") {
        let id = t.get("id").and_then(|x| x.as_str()).unwrap_or("").to_string();
        let title = t.get("title").and_then(|x| x.as_str()).unwrap_or("").to_string();
        if !id.is_empty() && !title.is_empty() {
            return Some(Track { id, title,
                artist: t.get("artist").and_then(|x| x.as_str()).unwrap_or("").to_string(),
                thumb: t.get("thumb").and_then(|x| x.as_str()).unwrap_or("").to_string(),
                dur: { let d = dur_of_value(t); if d > 0.0 { d } else { dur_of_value(v) } },
                file: String::new() });
        }
    }
    let id = v.get("videoId")?.as_str()?.to_string();
    if id.is_empty() { return None; }
    let title = v.get("title")?.as_str()?.to_string();
    if title.is_empty() { return None; }
    let artist = v.get("artist").and_then(|a| a.as_str()).map(|s| s.to_string())
        .or_else(|| v.get("artists").and_then(|a| a.as_array())
            .and_then(|a| a.first()).and_then(|a| a.get("name")).and_then(|n| n.as_str()).map(|s| s.to_string()))
        .or_else(|| v.get("subtitle").and_then(|s| s.as_str())
            .map(|s| s.split('•').next().unwrap_or(s).trim().to_string()))
        .unwrap_or_default();
    Some(Track {
        id, title, artist,
        thumb: v.get("thumbnail").and_then(|t| t.as_str()).unwrap_or("").to_string(),
        dur: dur_of_value(v),
        file: String::new(),
    })
}
fn sections_of(v: &Value) -> Vec<(String, Vec<Track>)> {
    let mut out = Vec::new();
    if let Some(secs) = v.get("sections").and_then(|s| s.as_array()) {
        for s in secs {
            let title = s.get("title").and_then(|t| t.as_str()).unwrap_or("").to_string();
            let items: Vec<Track> = s.get("items").and_then(|i| i.as_array())
                .map(|a| a.iter().filter_map(track_of).collect()).unwrap_or_default();
            if !items.is_empty() { out.push((title, items)); }
        }
    }
    if let Some(tracks) = v.get("tracks").and_then(|t| t.as_array()) {
        let items: Vec<Track> = tracks.iter().filter_map(track_of).collect();
        if !items.is_empty() { out.push((String::new(), items)); }
    }
    out
}
fn first_playlist_browse(v: &Value) -> Option<String> {
    for sec in v.get("sections")?.as_array()? {
        for it in sec.get("items")?.as_array()? {
            if let Some(b) = it.get("browseId").and_then(|x| x.as_str()) {
                if b.starts_with("VL") { return Some(b.to_string()); }
            }
        }
    }
    None
}


// ---------- metadata lirik per lagu + kandidat lirik (v3.2.3) ----------
// Track (store.rs) sengaja tidak ditambah field agar struct-literal di
// file lain tetap valid; metadata lirik disimpan terpisah di App,
// ditangkap dari respons API (album dari item daftar, lyricsBrowseId
// dari /api/next, versi dari field API atau judul lagu).
#[derive(Clone, Debug, Default)]
struct TrackLyricMeta {
    lyrics_browse_id: String,
    album: String,
    version: String,
}
impl TrackLyricMeta {
    fn merge(&mut self, other: &TrackLyricMeta) {
        if !other.lyrics_browse_id.is_empty() {
            self.lyrics_browse_id = other.lyrics_browse_id.clone();
        }
        if self.album.is_empty() { self.album = other.album.clone(); }
        if self.version.is_empty() { self.version = other.version.clone(); }
    }
}

/// Satu kandidat lirik dari /api/lyrics (`candidates[]`). Parsernya
/// toleran: nama field alternatif diterima, fingerprint dihitung
/// sendiri bila server tidak memberikannya, dan lirik tertanam
/// (synced/plain/lines) dipakai untuk ganti kandidat tanpa menunggu
/// jaringan bila tersedia.
#[derive(Clone, Debug, Default)]
struct LyricCandidate {
    fingerprint: String,
    source: String,
    title: String,
    artist: String,
    album: String,
    version: String,
    duration: f64,
    duration_diff: Option<f64>,
    synced: String,
    plain: String,
    lines: Vec<(f64, String)>,
    selected: bool,
    instrumental: bool,
    // bentuk backend v3.2.3: synced/plain boolean + status penolakan
    has_synced: bool,
    has_plain: bool,
    rejected: String,
    note: String,
}
impl LyricCandidate {
    fn has_embedded(&self) -> bool {
        !self.lines.is_empty() || !self.synced.trim().is_empty()
            || !self.plain.trim().is_empty()
    }
    /// Selisih durasi kandidat terhadap lagu (detik, bertanda).
    fn diff(&self, track_dur: f64) -> Option<f64> {
        self.duration_diff.or_else(|| {
            if self.duration > 0.0 && track_dur > 0.0 {
                Some(self.duration - track_dur)
            } else { None }
        })
    }
}
fn value_str(v: &Value, keys: &[&str]) -> String {
    for k in keys {
        match v.get(k) {
            Some(Value::String(s)) if !s.trim().is_empty() => {
                return s.trim().to_string();
            }
            Some(Value::Number(n)) => return n.to_string(),
            _ => {}
        }
    }
    String::new()
}
fn value_f64(v: &Value, keys: &[&str]) -> f64 {
    for k in keys {
        match v.get(k) {
            Some(Value::Number(n)) => {
                if let Some(x) = n.as_f64() { if x != 0.0 { return x; } }
            }
            Some(Value::String(s)) => {
                let s = s.trim();
                if let Ok(x) = s.parse::<f64>() { if x != 0.0 { return x; } }
                let d = parse_dur(s);
                if d > 0.0 { return d; }
            }
            _ => {}
        }
    }
    0.0
}
fn album_of_value(v: &Value) -> String {
    let direct = value_str(v, &["albumName", "album_name"]);
    if !direct.is_empty() { return direct; }
    match v.get("album") {
        Some(Value::String(s)) => s.trim().to_string(),
        Some(o) if o.is_object() => value_str(o, &["name", "title"]),
        _ => String::new(),
    }
}
/// Label versi dari field API; musicVideoType dipetakan seperlunya
/// (ATV = trek audio biasa, tidak perlu label versi).
fn version_label(raw: &str) -> String {
    match raw.trim() {
        "" | "MUSIC_VIDEO_TYPE_ATV" => String::new(),
        "MUSIC_VIDEO_TYPE_OMV" => "music video".into(),
        "MUSIC_VIDEO_TYPE_UGC" => "user video".into(),
        other => other.to_string(),
    }
}
/// Versi lagu dari judul, mis. "… (Live)", "… - Remix", "… (Akustik)".
/// Kata tunggal dicocokkan per token agar "Alive" tidak terbaca live.
fn version_of_title(title: &str) -> String {
    let lower = title.to_lowercase();
    for phrase in ["sped up", "slowed", "radio edit", "music video",
                   "official video"] {
        if lower.contains(phrase) { return phrase.to_string(); }
    }
    let tokens: Vec<&str> = lower
        .split(|c: char| !c.is_alphanumeric()).filter(|t| !t.is_empty())
        .collect();
    for (token, label) in [("nightcore", "nightcore"), ("karaoke", "karaoke"),
        ("instrumental", "instrumental"), ("acoustic", "acoustic"),
        ("akustik", "acoustic"), ("unplugged", "acoustic"),
        ("live", "live"), ("remix", "remix"), ("cover", "cover"),
        ("demo", "demo"), ("extended", "extended"),
        ("remaster", "remaster"), ("remastered", "remaster")] {
        if tokens.contains(&token) { return label.to_string(); }
    }
    String::new()
}
fn lyric_meta_of_value(v: &Value) -> TrackLyricMeta {
    let mut browse = value_str(v, &["lyricsBrowseId", "lyrics_browse_id"]);
    if browse.is_empty() {
        // browseId umum hanya diterima bila memang tab lirik YTM
        // (MPLYt…), bukan browseId album/artis/playlist.
        let b = value_str(v, &["browseId"]);
        if b.starts_with("MPLYt") { browse = b; }
    }
    let mut version = version_label(&value_str(v,
        &["version", "versionLabel", "version_label"]));
    if version.is_empty() {
        version = version_label(&value_str(v, &["musicVideoType", "videoType"]));
    }
    if version.is_empty() {
        version = version_of_title(&value_str(v, &["title"]));
    }
    TrackLyricMeta { lyrics_browse_id: browse,
        album: album_of_value(v), version }
}
/// Tangkap metadata lirik semua lagu di satu respons API (rekursif,
/// dibatasi jumlah node). Kunci: videoId item atau track.id.
fn collect_track_metas(v: &Value, out: &mut HashMap<String, TrackLyricMeta>) {
    fn walk(v: &Value, out: &mut HashMap<String, TrackLyricMeta>,
            budget: &mut usize) {
        if *budget == 0 { return; }
        *budget -= 1;
        match v {
            Value::Object(map) => {
                let id = value_str(v, &["videoId"]);
                let id = if !id.is_empty() { id } else {
                    v.get("track").map(|t| value_str(t, &["id"]))
                        .unwrap_or_default()
                };
                if !id.is_empty() {
                    let mut meta = lyric_meta_of_value(v);
                    if let Some(t) = v.get("track") {
                        meta.merge(&lyric_meta_of_value(t));
                    }
                    if !meta.lyrics_browse_id.is_empty()
                        || !meta.album.is_empty() || !meta.version.is_empty() {
                        out.entry(id).or_default().merge(&meta);
                    }
                }
                for child in map.values() { walk(child, out, budget); }
            }
            Value::Array(items) => {
                for child in items { walk(child, out, budget); }
            }
            _ => {}
        }
    }
    let mut budget = 30_000usize;
    walk(v, out, &mut budget);
}
fn lyric_candidate_of(v: &Value) -> Option<LyricCandidate> {
    if !v.is_object() { return None; }
    let title = value_str(v, &["title", "trackName", "track_name", "name", "song"]);
    let mut artist = value_str(v, &["artist", "artistName", "artist_name"]);
    if artist.is_empty() {
        artist = v.get("artists").and_then(|a| a.as_array())
            .and_then(|a| a.first())
            .map(|a| value_str(a, &["name", "title"])).unwrap_or_default();
    }
    let synced = value_str(v, &["synced", "syncedLyrics", "synced_lyrics", "lrc"]);
    let plain = value_str(v, &["plain", "plainLyrics", "plain_lyrics", "lyrics"]);
    let lines: Vec<(f64, String)> = v.get("lines").and_then(|x| x.as_array())
        .map(|a| a.iter().filter_map(|l| {
            let t = value_f64(l, &["t", "time", "start", "startTime"]);
            let text = value_str(l, &["text", "line", "words"]);
            if text.is_empty() && t == 0.0 { None } else { Some((t, text)) }
        }).collect()).unwrap_or_default();
    let source = value_str(v, &["source", "provider", "origin"]);
    if source.is_empty() && title.is_empty() && synced.is_empty()
        && plain.is_empty() && lines.is_empty() {
        return None;
    }
    let album = album_of_value(v);
    let mut version = version_label(&value_str(v,
        &["version", "versionLabel", "version_label"]));
    if version.is_empty() { version = version_of_title(&title); }
    let duration = value_f64(v, &["duration", "durationSecs",
        "durationSeconds", "dur", "lengthSeconds", "length"]);
    let duration_diff = ["durationDiff", "duration_diff", "durationDelta",
        "diff", "delta"].iter().find_map(|k| match v.get(k) {
            Some(Value::Number(n)) => n.as_f64(),
            Some(Value::String(s)) => s.trim().parse::<f64>().ok(),
            _ => None,
        });
    let mut fingerprint = value_str(v, &["fingerprint", "candidateId",
        "candidate_id", "id", "key", "hash"]);
    if fingerprint.is_empty() {
        // fingerprint stabil dari identitas kandidat + ukuran liriknya,
        // supaya pilihan & offset tetap menempel ke kandidat yang sama.
        fingerprint = format!("fp-{}", core_a::fnv1a_hex(&format!(
            "{}|{}|{}|{}|{}|{}|{}|{}", source.to_lowercase(),
            title.to_lowercase(), artist.to_lowercase(),
            album.to_lowercase(), duration.round() as i64,
            version.to_lowercase(), synced.len(), plain.len())));
    }
    Some(LyricCandidate {
        has_synced: !synced.is_empty() || !lines.is_empty()
            || v.get("synced").and_then(|x| x.as_bool()).unwrap_or(false),
        has_plain: !plain.is_empty()
            || v.get("plain").and_then(|x| x.as_bool()).unwrap_or(false),
        rejected: value_str(v, &["rejected", "rejectReason", "rejectedReason"]),
        note: value_str(v, &["note", "reason"]),
        fingerprint, source, title, artist, album, version, duration,
        duration_diff, synced, plain, lines,
        selected: ["selected", "isSelected", "chosen", "active"].iter()
            .any(|k| v.get(k).and_then(|x| x.as_bool()).unwrap_or(false)),
        instrumental: v.get("instrumental").and_then(|x| x.as_bool())
            .unwrap_or(false),
    })
}
fn lyric_candidates_of(v: &Value) -> Vec<LyricCandidate> {
    let mut out: Vec<LyricCandidate> = Vec::new();
    for key in ["candidates", "lyricCandidates", "lyric_candidates",
                "alternatives", "options"] {
        if let Some(items) = v.get(key).and_then(|x| x.as_array()) {
            for item in items {
                if let Some(c) = lyric_candidate_of(item) {
                    if !out.iter().any(|x| x.fingerprint == c.fingerprint) {
                        out.push(c);
                    }
                }
            }
            if !out.is_empty() { break; }
        }
    }
    out.truncate(12);
    out
}
/// Indeks kandidat yang sedang dipakai menurut respons server:
/// flag selected, id terpilih di level atas, indeks, kecocokan sumber,
/// terakhir kandidat pertama (urutan server = terbaik dulu).
fn selected_candidate_idx(cands: &[LyricCandidate], v: &Value,
                          source: &str) -> Option<usize> {
    if cands.is_empty() { return None; }
    if let Some(i) = cands.iter().position(|c| c.selected) { return Some(i); }
    let mut chosen = value_str(v, &["selectedCandidateId",
        "selectedFingerprint", "candidateId", "fingerprint", "choice"]);
    if chosen.is_empty() {
        if let Some(sel) = v.get("selectedCandidate").or_else(|| v.get("selected")) {
            chosen = value_str(sel, &["fingerprint", "candidateId", "id", "key"]);
        }
    }
    if !chosen.is_empty() {
        if let Some(i) = cands.iter().position(|c| c.fingerprint == chosen) {
            return Some(i);
        }
    }
    if let Some(i) = v.get("selectedIndex")
        .or_else(|| v.get("selected_index"))
        .and_then(|x| x.as_u64()).map(|x| x as usize) {
        if i < cands.len() { return Some(i); }
    }
    if !source.is_empty() {
        let matches: Vec<usize> = cands.iter().enumerate()
            .filter(|(_, c)| c.source.eq_ignore_ascii_case(source))
            .map(|(i, _)| i).collect();
        if matches.len() == 1 { return Some(matches[0]); }
    }
    Some(0)
}
/// "+2,0 dtk" / "−1,5 dtk" / "durasi sama" (koma desimal Indonesia).
fn fmt_dur_diff(diff: f64) -> String {
    if diff.abs() < 0.05 { return "durasi sama".into(); }
    let sign = if diff > 0.0 { "+" } else { "−" };
    format!("{}{} dtk", sign,
        format!("{:.1}", diff.abs()).replace('.', ","))
}
/// Baris aktif + baris berikut untuk strip lirik PiP (ringkas, bukan
/// lirik penuh). Lirik polos tanpa timing: dua baris pertama.
fn pip_lyric_lines(lyrics: &[(f64, String)], plain: &[String],
                   pos: f64) -> (String, String) {
    let synced: Vec<&str> = lyrics.iter()
        .map(|(_, l)| l.trim()).filter(|l| !l.is_empty()).collect();
    if !synced.is_empty() {
        let timed: Vec<(f64, &str)> = lyrics.iter()
            .map(|(t, l)| (*t, l.trim())).filter(|(_, l)| !l.is_empty())
            .collect();
        let active = timed.iter().rposition(|(t, _)| *t <= pos).unwrap_or(0);
        let next = timed.get(active + 1).map(|(_, l)| l.to_string())
            .unwrap_or_default();
        return (timed[active].1.to_string(), next);
    }
    let plain: Vec<&str> = plain.iter()
        .map(|l| l.trim()).filter(|l| !l.is_empty()).collect();
    (plain.first().map(|s| s.to_string()).unwrap_or_default(),
     plain.get(1).map(|s| s.to_string()).unwrap_or_default())
}
/// Path /api/lyrics lengkap: metadata (lyricsBrowseId/album/version)
/// dan pilihan kandidat hanya dikirim bila tersedia. Alias browseId
/// (nama lama backend) dan candidateId/fingerprint (alias pilihan)
/// ikut dikirim agar backend lama/baru sama-sama paham.
fn lyrics_path(title: &str, artist: &str, duration: f64, video_id: &str,
               meta: &TrackLyricMeta, choice: Option<&str>, offset: f32,
               candidate_offsets: &[(String, f32)],
               retry_ms: Option<u64>) -> String {
    let mut p = format!(
        "/api/lyrics?title={}&artist={}&duration={}&videoId={}&offset={}",
        enc(title), enc(artist), duration.round() as i64,
        enc(video_id), offset);
    if !meta.lyrics_browse_id.is_empty() {
        p += &format!("&lyricsBrowseId={}&browseId={}",
            enc(&meta.lyrics_browse_id), enc(&meta.lyrics_browse_id));
    }
    if !meta.album.is_empty() {
        p += &format!("&album={}", enc(&meta.album));
    }
    let version = if meta.version.is_empty() {
        version_of_title(title)
    } else { meta.version.clone() };
    if !version.is_empty() {
        p += &format!("&version={}", enc(&version));
    }
    if let Some(choice) = choice.map(|s| s.trim()).filter(|s| !s.is_empty()) {
        p += &format!("&candidate={}&candidateId={}&fingerprint={}",
            enc(choice), enc(choice), enc(choice));
    }
    // offset per kandidat: backend memakai offset fingerprint yang
    // akhirnya terpilih, bukan offset generik kandidat lain.
    if !candidate_offsets.is_empty() {
        let map = candidate_offsets.iter()
            .map(|(fp, off)| format!("{}:{}", fp, off))
            .collect::<Vec<_>>().join(",");
        p += &format!("&candidateOffsets={}", enc(&map));
    }
    if let Some(ms) = retry_ms {
        p += &format!("&retry={}", ms);
    }
    p
}

// ---------- entitas (album/artis/playlist/mood) ----------
#[derive(Clone, Debug, Default)]
struct Entity {
    kind: String, // song|video|album|artist|playlist|mood|browse
    title: String,
    subtitle: String,
    thumb: String,
    browse_id: String,
    params: String,
    track: Option<Track>,
}
impl Entity {
    fn kind_label(&self) -> &'static str {
        match self.kind.as_str() {
            "album" => "Album", "artist" => "Artis", "playlist" => "Playlist",
            "mood" => "Mood & genre", "video" => "Video", _ => "Lagu",
        }
    }
    fn as_track(&self) -> Track {
        self.track.clone().unwrap_or(Track { id: String::new(), title: self.title.clone(),
            artist: self.subtitle.clone(), thumb: self.thumb.clone(), dur: 0.0, file: String::new() })
    }
    fn saved_item(&self) -> SavedItem {
        SavedItem { browse_id: self.browse_id.clone(),
            kind: if ["album","artist","playlist"].contains(&self.kind.as_str()) { self.kind.clone() } else { "playlist".into() },
            title: self.title.clone(), subtitle: self.subtitle.clone(), thumb: self.thumb.clone() }
    }
}
fn entity_of(v: &Value) -> Option<Entity> {
    let title = v.get("title").and_then(|x| x.as_str()).unwrap_or("").to_string();
    if title.is_empty() { return None; }
    let ent = v.get("entity");
    let browse_id = ent.and_then(|e| e.get("browseId")).and_then(|x| x.as_str())
        .or_else(|| v.get("browseId").and_then(|x| x.as_str())).unwrap_or("").to_string();
    let mut kind = ent.and_then(|e| e.get("kind")).and_then(|x| x.as_str())
        .or_else(|| v.get("type").and_then(|x| x.as_str()))
        .or_else(|| v.get("browseType").and_then(|x| x.as_str())).unwrap_or("").to_string();
    if kind.is_empty() || kind == "browse" {
        kind = if browse_id.starts_with("MPRE") { "album".into() }
            else if browse_id.starts_with("UC") || browse_id.starts_with("MPLA") { "artist".into() }
            else if !browse_id.is_empty() { "playlist".into() } else { "song".into() };
    }
    if v.get("color").is_some() && !browse_id.is_empty() { kind = "mood".into(); }
    let track = track_of(v);
    if track.is_none() && browse_id.is_empty() { return None; }
    Some(Entity { kind, title,
        subtitle: v.get("subtitle").and_then(|x| x.as_str()).unwrap_or("").to_string(),
        thumb: v.get("thumbnail").and_then(|x| x.as_str())
            .or_else(|| v.get("thumb").and_then(|x| x.as_str())).unwrap_or("").to_string(),
        browse_id,
        params: ent.and_then(|e| e.get("params")).and_then(|x| x.as_str())
            .or_else(|| v.get("params").and_then(|x| x.as_str())).unwrap_or("").to_string(),
        track })
}
fn entity_sections_of(v: &Value) -> Vec<(String, Vec<Entity>)> {
    let mut out = Vec::new();
    if let Some(secs) = v.get("sections").and_then(|x| x.as_array()) {
        for sec in secs {
            let title = sec.get("title").and_then(|t| t.as_str()).unwrap_or("").to_string();
            let items: Vec<Entity> = sec.get("items").and_then(|i| i.as_array())
                .map(|a| a.iter().filter_map(entity_of).collect()).unwrap_or_default();
            if !items.is_empty() { out.push((title, items)); }
        }
    }
    out
}
#[derive(Clone, Debug, Default)]
struct SuggestItem { text: String, entity: Option<Entity> }
#[derive(Clone, Debug, Default)]
struct BrowsePage {
    browse_id: String, kind: String, title: String, subtitle: String,
    desc: String, thumb: String, params: String,
    tracks: Vec<Track>, sections: Vec<(String, Vec<Entity>)>, saveable: bool,
}
#[derive(Clone)]
struct MenuState { track: Track, pos: Pos2, queue_idx: Option<usize>, playlist_idx: Option<usize> }
#[derive(Clone)]
struct ShareState { track: Track, lines: Vec<String>, path: String, status: String, ready: bool }

fn display_subtitle(kind: &str, subtitle: &str) -> String {
    if subtitle.trim().is_empty() { return kind.to_string(); }
    let clean = dedupe_subtitle(subtitle);
    let first = clean.split('•').next().unwrap_or("").trim();
    if first.eq_ignore_ascii_case(kind)
        || ["album","single","ep","playlist","artis","artist","lagu","song","video"]
            .iter().any(|k| first.eq_ignore_ascii_case(k)) {
        clean
    } else { format!("{} • {}", kind, clean) }
}
fn dedupe_subtitle(s: &str) -> String {
    let mut parts: Vec<&str> = Vec::new();
    for part in s.split(['•', '·', '|']) {
        let part = part.trim();
        if !part.is_empty() && !parts.iter().any(|x| x.eq_ignore_ascii_case(part)) {
            parts.push(part);
        }
    }
    if parts.is_empty() { s.trim().to_string() } else { parts.join(" • ") }
}
fn fmt_bytes(n: u64) -> String {
    if n >= 1_000_000_000 { format!("{:.2} GB", n as f64 / 1e9) }
    else if n >= 1_000_000 { format!("{:.1} MB", n as f64 / 1e6) }
    else if n >= 1_000 { format!("{:.0} KB", n as f64 / 1e3) }
    else { format!("{} B", n) }
}
fn fmt_num(n: u64) -> String {
    let s = n.to_string(); let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i) % 3 == 0 { out.push('.'); }
        out.push(c);
    }
    out
}
fn ease_out_cubic(t: f32) -> f32 { let t = t.clamp(0.0, 1.0); 1.0 - (1.0 - t).powi(3) }
fn ease_out_back(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0); let c = 1.70158f32;
    1.0 + (c + 1.0) * (t - 1.0).powi(3) + c * (t - 1.0).powi(2)
}
fn reduced_motion_load() -> bool {
    std::fs::read_to_string(store::data_dir().join("reduced-motion.txt"))
        .map(|s| s.trim() == "1").unwrap_or(false)
}
fn reduced_motion_save(on: bool) {
    let dir = store::data_dir();
    let _ = std::fs::create_dir_all(&dir);
    let _ = std::fs::write(dir.join("reduced-motion.txt"), if on { "1" } else { "0" });
}
fn ps_escape(s: &str) -> String { s.replace('\'', "''") }
/// Notifikasi Windows (balloon NotifyIcon via PowerShell bawaan).
/// Di luar Windows: tidak ada notifikasi sistem (toast dalam app saja).
fn notify_windows(title: &str, body: &str) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let script = format!(
            "Add-Type -AssemblyName System.Windows.Forms; Add-Type -AssemblyName System.Drawing; \
             $n = New-Object System.Windows.Forms.NotifyIcon; \
             $n.Icon = [System.Drawing.SystemIcons]::Information; $n.Visible = $true; \
             $n.ShowBalloonTip(4000, '{}', '{}', [System.Windows.Forms.ToolTipIcon]::None); \
             Start-Sleep -Milliseconds 4200; $n.Dispose()",
            ps_escape(title), ps_escape(body));
        let _ = std::process::Command::new("powershell")
            .args(["-NoProfile", "-STA", "-Command", &script])
            .creation_flags(0x0800_0000).spawn();
    }
    #[cfg(not(windows))]
    { let _ = (title, body); }
}
/// Salin file ke clipboard Windows sebagai file-drop (tempel di WA/Explorer).
fn copy_file_clipboard_windows(path: &str) -> Result<(), String> {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let script = format!(
            "Add-Type -AssemblyName System.Windows.Forms; \
             $col = New-Object System.Collections.Specialized.StringCollection; \
             [void]$col.Add('{}'); [System.Windows.Forms.Clipboard]::SetFileDropList($col)",
            ps_escape(path));
        let out = std::process::Command::new("powershell")
            .args(["-NoProfile", "-STA", "-Command", &script])
            .creation_flags(0x0800_0000).output()
            .map_err(|e| format!("PowerShell tidak jalan: {}", e))?;
        if out.status.success() { Ok(()) }
        else { Err(format!("Clipboard file gagal: {}", String::from_utf8_lossy(&out.stderr).trim())) }
    }
    #[cfg(not(windows))]
    { let _ = path; Err("Salin file ke clipboard hanya di Windows".into()) }
}
/// Cari suara Windows: System.Speech (dikte) via PowerShell. Jujur bila gagal.
fn voice_recognize() -> Result<String, String> {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let script = "Add-Type -AssemblyName System.Speech; \
            $r = New-Object System.Speech.Recognition.SpeechRecognitionEngine; \
            $r.LoadGrammar((New-Object System.Speech.Recognition.DictationGrammar)); \
            try { $r.SetInputToDefaultAudioDevice() } catch { Write-Error 'Mikrofon tidak ditemukan'; exit 2 }; \
            $res = $r.Recognize([TimeSpan]::FromSeconds(8)); \
            if ($res) { Write-Output $res.Text } else { Write-Error 'Tidak ada suara terdengar'; exit 3 }";
        let out = std::process::Command::new("powershell")
            .args(["-NoProfile", "-Command", script])
            .creation_flags(0x0800_0000).output()
            .map_err(|e| format!("PowerShell tidak jalan: {}", e))?;
        let text = String::from_utf8_lossy(&out.stdout).trim().to_string();
        if out.status.success() && !text.is_empty() { Ok(text) }
        else {
            let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
            Err(if err.is_empty() { "Cari suara gagal: tidak ada hasil. Cek mikrofon & izin privasi Windows.".into() }
                else { format!("Cari suara gagal: {}", err.lines().next().unwrap_or("")) })
        }
    }
    #[cfg(not(windows))]
    { Err("Cari suara hanya tersedia di Windows (System.Speech). Ketik saja ya.".into()) }
}
/// Media keys global Windows via GetAsyncKeyState (polling, edge-detect).
/// Return daftar aksi yang baru ditekan: play/next/prev/stop.
fn media_keys_poll(prev: &mut [bool; 4]) -> Vec<&'static str> {
    #[cfg(windows)]
    {
        extern "system" { fn GetAsyncKeyState(vk: i32) -> i16; }
        let keys = [(0xB3i32, "play"), (0xB0, "next"), (0xB1, "prev"), (0xB2, "stop")];
        let mut out = Vec::new();
        for (i, (vk, name)) in keys.iter().enumerate() {
            let down = unsafe { GetAsyncKeyState(*vk) } & (0x8000u16 as i16) != 0;
            if down && !prev[i] { out.push(*name); }
            prev[i] = down;
        }
        out
    }
    #[cfg(not(windows))]
    { let _ = prev; Vec::new() }
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Page { Home, Search, Charts, Queue, Library, Settings, Profile, Playlist(usize), Artist, Browse, Stats, Mix }
#[derive(Clone, Copy, PartialEq)]
enum NpTab { Lagu, Lirik, Antrean, Terkait }

enum Msg {
    Home(Value), Charts(Value), HomeFill(Value), ChartsFill(Value),
    Search(String, String, Value), Suggest(Vec<SuggestItem>),
    Next(String, Value), Related(Value), Lyrics(String, u64, Value), Artist(String, Value),
    Browse(String, Value), Moods(Value), Sponsor(String, Vec<(f64, f64)>),
    Thumb(String, Vec<u8>), Prefetch(String), Dur(String, f64),
    Download(String, Result<(String, u64), String>), DownloadProgress(String, u64, u64),
    Voice(Result<String, String>), Toast(String),
    ShareReady(String, Result<(String, Vec<u8>), String>),
    ImportText(Result<String, String>, bool), Err(String),
    // pembaruan GitHub Releases: (manual?, hasil cek), progres unduh,
    // hasil unduh+verifikasi (path, ukuran, label checksum yang cocok)
    UpdateChecked(bool, Result<(update::ReleaseInfo, bool), String>),
    UpdateProgress(u64, u64),
    UpdateDownloaded(Result<(String, u64, String, String, String), String>),
    // bagian A
    // (videoId, kunci cache terjemahan, bahasa, hasil)
    LyricsTranslated(String, String, String, Result<Vec<String>, String>),
    PodcastFeed(String, Result<core_a::PodcastFeed, String>),
    LocalScanned(Vec<Track>, String),
    // integrasi item 8,10-14
    IntegStatus(String),
    SyncPlain(Result<String, String>),
    CastTargets(Result<Vec<integrations::CastTarget>, String>),
    CastStarted(Result<CastStarted, String>),
    AuddHeard(Result<Option<integrations::AuddResult>, String>),
    LastfmToken(Result<String, String>),
    LastfmSession(Result<(String, String), String>),
}
struct CastStarted {
    label: String,
    session: Option<integrations::ChromecastSession>,
    dlna: Option<integrations::DlnaRenderer>,
    server: integrations::CastStreamServer,
    fingerprint_host: String,
}

struct Pal {
    bg: Color32, panel: Color32, card: Color32, card2: Color32,
    text: Color32, muted: Color32, accent: Color32, line: Color32, light: bool,
}
impl Pal {
    fn fg(&self) -> Color32 { self.text }
    fn fg_a(&self, a: u8) -> Color32 { Color32::from_rgba_unmultiplied(self.text.r(), self.text.g(), self.text.b(), a) }
    fn chip(&self) -> Color32 { if self.light { Color32::from_rgba_unmultiplied(0,0,0,18) } else { Color32::from_rgba_unmultiplied(255,255,255,36) } }
    fn on_accent(&self) -> Color32 { Color32::BLACK }
}
fn accent_of(name: &str) -> Color32 {
    match name {
        "gold" => Color32::from_rgb(0xf5, 0xc5, 0x18),
        "purple" => Color32::from_rgb(0xa8, 0x55, 0xf7),
        "blue" => Color32::from_rgb(0x38, 0xbd, 0xf8),
        _ => Color32::from_rgb(0x1e, 0xd7, 0x60),
    }
}
impl Pal {
    fn new(light: bool, accent: &str) -> Pal {
        if light {
            Pal { bg: Color32::from_rgb(0xf2, 0xf2, 0xf2), panel: Color32::WHITE,
                card: Color32::from_rgb(0xf7, 0xf7, 0xf7), card2: Color32::from_rgb(0xe9, 0xe9, 0xe9),
                text: Color32::from_rgb(0x12, 0x12, 0x12), muted: Color32::from_rgb(0x5c, 0x5c, 0x5c),
                accent: accent_of(accent), line: Color32::from_rgb(0xdd, 0xdd, 0xdd), light: true }
        } else {
            Pal { bg: Color32::BLACK, panel: Color32::from_rgb(0x12, 0x12, 0x12),
                card: Color32::from_rgb(0x18, 0x18, 0x18), card2: Color32::from_rgb(0x28, 0x28, 0x28),
                text: Color32::WHITE, muted: Color32::from_rgb(0xb3, 0xb3, 0xb3),
                accent: accent_of(accent), line: Color32::from_rgb(0x2a, 0x2a, 0x2a), light: false }
        }
    }
}

fn fid(size: f32, w: u16) -> FontId {
    let name = match w { 400 => "fig", 600 => "fig6", 700 => "fig7", 800 => "fig8", _ => "fig9" };
    FontId::new(size, FontFamily::Name(name.into()))
}

struct App {
    port: u16,
    store: Store,
    player: progressive::ProgPlayer,
    tx: Sender<Msg>,
    rx: Receiver<Msg>,
    page: Page,
    back_stack: Vec<Page>,
    fwd_stack: Vec<Page>,
    np_tab: NpTab,
    np_open: bool,
    focus: bool,
    home: Vec<(String, Vec<Track>)>,
    home_loading: bool,
    charts: Vec<(String, Vec<Track>)>,
    charts_loading: bool,
    chip: usize,
    search_q: String,
    search_focus: bool,
    search_dirty_at: Option<std::time::Instant>,
    search_last_key: String,
    suggest: Vec<String>,
    search_res: Vec<(String, Vec<Track>)>,
    search_loading: bool,
    last_suggest: std::time::Instant,
    current: Option<Track>,
    queue: Vec<Track>,
    q_user: Vec<bool>,
    q_context: String,
    qidx: usize,
    player_started: bool,
    restore_pos: f64,
    last_generation: u64,
    manual_play_id: String,
    preloaded_id: String,
    preloaded_idx: Option<usize>,
    preloaded_radio: bool,
    pending_transition_idx: Option<usize>,
    shuffle_next: Option<usize>,
    pending_segments: Option<(String, Vec<(f64, f64)>)>,
    home_entities: Vec<(String, Vec<Entity>)>,
    moods: Vec<(String, Vec<Entity>)>,
    moods_loading: bool,
    search_filter: String,
    search_entities: Vec<(String, Vec<Entity>)>,
    search_top: Option<Entity>,
    search_corrected: Option<String>,
    search_did: Option<String>,
    suggest_items: Vec<SuggestItem>,
    voice_listening: bool,
    voice_status: String,
    browse: Option<BrowsePage>,
    browse_loading: bool,
    lib_q: String,
    playlist_rename: String,
    playlist_rename_for: Option<usize>,
    lyrics_source: String,
    lyrics_for: String,
    // v3.2.3: kandidat lirik + metadata per lagu
    lyrics_candidates: Vec<LyricCandidate>,
    lyrics_selected: Option<usize>,
    lyrics_candidates_open: bool,
    lyrics_menu: bool,
    lyrics_applied_offset: f32,
    lyrics_req_seq: u64,
    lyrics_choice_pending: bool,
    lyrics_browse_refetched_for: String,
    track_lyric_meta: HashMap<String, TrackLyricMeta>,
    thumb_bytes: HashMap<String, Vec<u8>>,
    share_state: Option<ShareState>,
    pip_open: bool,
    accent_menu: bool,
    profile_input: String,
    profile_prompt: bool,
    reduced_motion: bool,
    sleep_input: String,
    backup_path: String,
    import_path: String,
    yt_link_input: String,
    settings_status: String,
    migrate_status: String,
    listen_pending: f64,
    listen_last: std::time::Instant,
    persist_last: std::time::Instant,
    track_change_at: std::time::Instant,
    heart_pop: Option<(String, std::time::Instant)>,
    menu_open_at: std::time::Instant,
    press_state: Option<(String, std::time::Instant, Pos2)>,
    drag_queue_from: Option<usize>,
    media_prev: [bool; 4],
    hover_prefetch_id: String,
    pending_resolve_song: Option<String>,
    download_tracks: HashMap<String, Track>,
    demo_browse_opened: bool,
    lyric_active_seen: Option<usize>,
    pip_was_open: bool,
    text_typing: bool,
    dur_known: HashMap<String, f64>,
    radio: Vec<Track>,
    related: Vec<Track>,
    lyrics: Vec<(f64, String)>,
    lyrics_plain: Vec<String>,
    lyrics_loading: bool,
    loading_track: bool,
    load_error: String,
    textures: HashMap<String, egui::TextureHandle>,
    thumb_pending: std::collections::HashSet<String>,
    cover_avg: HashMap<String, Color32>,
    quote: String,
    toast: String,
    toast_until: std::time::Instant,
    menu: Option<MenuState>,
    artist_name: String,
    artist_tracks: Vec<Track>,
    artist_loading: bool,
    lib_tab: usize,
    new_playlist: String,
    sleep_min: u32,
    sleep_until: Option<std::time::Instant>,
    shot: Option<(String, String, u32)>, // path, page, frames left
    shot_sent: bool,
    frame: u64,
    demo_played: bool,
    ended_handled_for: String,
    pending_download: Option<Track>,
    last_page: Page,
    page_since: std::time::Instant,
    // pembaruan GitHub Releases (src/update.rs)
    update_status: String,
    update_checking: bool,
    update_downloading: bool,
    update_progress: Option<(u64, u64)>,
    update_release: Option<update::ReleaseInfo>,
    update_is_newer: bool,
    update_dialog_open: bool,
    update_downloaded: Option<String>,
    // bagian A
    lyrics_translated: Vec<String>,
    lyrics_roman: Vec<String>,
    lyrics_translate_loading: bool,
    podcast_url_input: String,
    podcast_loading: bool,
    podcast_open: Option<usize>,
    local_folder_input: String,
    local_scanning: bool,
    stats_period: usize, // 0=30 hari 1=1 tahun 2=semua
    prefetch_warm: HashMap<String, std::time::Instant>,
    prefetch_inflight: std::collections::HashSet<String>,
    prefetch_last: std::time::Instant,
    click_at: Option<(String, std::time::Instant)>,
    // integrasi item 8,10-14
    secrets: integrations::Secrets,
    custom_theme: Option<integrations::Theme>,
    themes: Vec<integrations::Theme>,
    theme_errors: Vec<String>,
    theme_status: String,
    sync_password: String,
    sync_addr_input: String,
    sync_code_input: String,
    sync_host: Option<integrations::SyncHost>,
    sync_status: String,
    relay_input: String,
    discord_input: String,
    discord_image_input: String,
    discord_client: Option<integrations::DiscordClient>,
    lastfm_key_input: String,
    lastfm_secret_input: String,
    lastfm_token: String,
    lastfm_status: String,
    audd_token_input: String,
    audd_status: String,
    audd_result: Option<integrations::AuddResult>,
    audd_busy: bool,
    cast_targets: Vec<integrations::CastTarget>,
    cast_status: String,
    cast_busy: bool,
    cast_session: Option<integrations::ChromecastSession>,
    cast_dlna: Option<integrations::DlnaRenderer>,
    cast_server: Option<integrations::CastStreamServer>,
    scrobble_id: String,
    scrobble_started_at: u64,
    scrobble_played: f64,
    scrobble_done: bool,
    integ_playing_state: Option<(String, bool)>,
    shot_integrations: String,
}


/// Unduh stream per potongan Range 512KB, 4 paralel (untuk unduhan offline;
/// pemutaran memakai progressive::ProgPlayer yang langsung bunyi).
/// `progress` menerima (terunduh, total) tiap potongan selesai.
fn fetch_stream_bytes_progress(port: u16, id: &str, title: &str, artist: &str, low: bool,
    progress: Option<&(Sender<Msg>, String)>) -> Result<Vec<u8>, String> {
    let url = format!("http://127.0.0.1:{}/api/stream/{}?q={}&t={}&a={}",
        port, id, if low { "low" } else { "hi" }, enc(title), enc(artist));
    let client = reqwest::blocking::Client::builder()
        .timeout(std::time::Duration::from_secs(90)).build().map_err(|e| e.to_string())?;
    let chunk = 512 * 1024usize;
    let fetch_range = |client: &reqwest::blocking::Client, start: usize, end: usize|
        -> Result<(Vec<u8>, Option<usize>), String> {
        let mut last = String::new();
        for _ in 0..3 {
            match client.get(&url).header("Range", format!("bytes={}-{}", start, end)).send() {
                Ok(r) => {
                    if r.status().as_u16() == 206 || r.status().is_success() {
                        let total = r.headers().get("content-range")
                            .and_then(|v| v.to_str().ok())
                            .and_then(|v| v.split('/').nth(1))
                            .and_then(|v| v.parse::<usize>().ok());
                        match r.bytes() {
                            Ok(b) => return Ok((b.to_vec(), total)),
                            Err(e) => last = e.to_string(),
                        }
                    } else { last = format!("HTTP {}", r.status()); }
                }
                Err(e) => last = e.to_string(),
            }
            std::thread::sleep(std::time::Duration::from_millis(300));
        }
        Err(last)
    };
    let (first, total) = fetch_range(&client, 0, chunk - 1)?;
    let total = match total {
        Some(t) if t > first.len() => t,
        _ => {
            if let Some((tx, tid)) = progress {
                let _ = tx.send(Msg::DownloadProgress(tid.clone(), first.len() as u64, first.len() as u64));
            }
            return Ok(first);
        }
    };
    let got = std::sync::atomic::AtomicUsize::new(first.len());
    if let Some((tx, tid)) = progress {
        let _ = tx.send(Msg::DownloadProgress(tid.clone(), first.len() as u64, total as u64));
    }
    let n_chunks = (total + chunk - 1) / chunk;
    let mut parts: Vec<Option<Vec<u8>>> = vec![None; n_chunks];
    parts[0] = Some(first);
    let next = std::sync::atomic::AtomicUsize::new(1);
    let err: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);
    let parts_m: std::sync::Mutex<Vec<Option<Vec<u8>>>> = std::sync::Mutex::new(parts);
    std::thread::scope(|scope| {
        for _ in 0..4 {
            let client = &client; let next = &next; let err = &err;
            let parts_m = &parts_m; let fetch_range = &fetch_range; let got = &got;
            scope.spawn(move || loop {
                let i = next.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                if i >= n_chunks { break; }
                let start = i * chunk;
                let end = ((i + 1) * chunk - 1).min(total - 1);
                match fetch_range(client, start, end) {
                    Ok((b, _)) => {
                        let g = got.fetch_add(b.len(), std::sync::atomic::Ordering::SeqCst) + b.len();
                        parts_m.lock().unwrap()[i] = Some(b);
                        if let Some((tx, tid)) = progress {
                            let _ = tx.send(Msg::DownloadProgress(tid.clone(), g as u64, total as u64));
                        }
                    }
                    Err(e) => {
                        let mut g = err.lock().unwrap();
                        if g.is_none() { *g = Some(e); }
                        break;
                    }
                }
            });
        }
    });
    if let Some(e) = err.into_inner().unwrap() { return Err(e); }
    let parts = parts_m.into_inner().unwrap();
    let mut out = Vec::with_capacity(total);
    for p in parts { out.extend_from_slice(&p.ok_or("potongan stream hilang")?); }
    out.truncate(total);
    Ok(out)
}


/// Terjemahkan baris lirik via MyMemory (gratis, kuota anonim terbatas).
/// Baris digabung per potongan <=450 karakter agar jumlah baris terjaga.
fn translate_lines(lines: &[String], lang: &str) -> Result<Vec<String>, String> {
    let client = reqwest::blocking::Client::builder()
        .timeout(std::time::Duration::from_secs(20))
        .user_agent("AdiPlay/3.2")
        .build().map_err(|e| e.to_string())?;
    let mut out: Vec<String> = Vec::with_capacity(lines.len());
    let mut i = 0;
    while i < lines.len() {
        let mut chunk: Vec<String> = Vec::new();
        let mut len = 0usize;
        while i < lines.len() && (chunk.is_empty() || len + lines[i].len() + 1 <= 450) {
            len += lines[i].len() + 1;
            chunk.push(lines[i].clone());
            i += 1;
        }
        if chunk.iter().all(|l| l.trim().is_empty()) {
            out.extend(chunk);
            continue;
        }
        let q = chunk.join("\n");
        let url = format!("https://api.mymemory.translated.net/get?q={}&langpair=autodetect|{}",
            enc(&q), lang);
        let v: Value = client.get(&url).send().map_err(|e| e.to_string())?
            .json().map_err(|e| e.to_string())?;
        let status = v.get("responseStatus").and_then(|x| x.as_i64()).unwrap_or(0);
        let text = v.get("responseData").and_then(|d| d.get("translatedText"))
            .and_then(|x| x.as_str()).unwrap_or("").to_string();
        if status != 200 || text.is_empty() || text.to_uppercase().contains("MYMEMORY WARNING") {
            let detail = v.get("responseDetails").and_then(|x| x.as_str()).unwrap_or("");
            return Err(if detail.is_empty() {
                "Layanan terjemahan sedang tidak tersedia / kuota habis".into()
            } else { format!("Terjemahan gagal: {}", detail) });
        }
        let mut got: Vec<String> = text.lines().map(|l| l.to_string()).collect();
        got.resize(chunk.len(), String::new());
        out.extend(got.into_iter().take(chunk.len()));
    }
    Ok(out)
}

impl App {
    fn new(port: u16, go: Option<String>) -> App {
        let (tx, rx) = channel();
        let mut store = Store::load();
        // 2. migrasi otomatis dari v2.9.9 (WebView2 LevelDB) bila library kosong
        let mig = migrate::auto_migrate_if_needed(&mut store);
        let mut migrate_status = String::new();
        if !mig.keys_found.is_empty() {
            migrate_status = format!("Migrasi dari AdiPlay v2.9.9: {} favorit, {} playlist, {} riwayat, {} tersimpan, {} unduhan.",
                mig.favorites, mig.playlists, mig.history, mig.saved, mig.downloads);
            store.save();
        }
        // quotes acak, tidak sama dengan terakhir (sama seperti v2.9.9)
        let mut qi = (std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos()).unwrap_or(0) % QUOTES.len() as u128) as usize;
        if qi as i64 == store.last_quote { qi = (qi + 1) % QUOTES.len(); }
        store.last_quote = qi as i64;
        store.save();
        let shot = std::env::var("ADIPLAY_NATIVE_SHOT").ok().and_then(|s| {
            let mut p = s.splitn(2, ':');
            Some((p.next()?.to_string(), p.next().unwrap_or("home").to_string(), 0))
        });
        let reduced_motion = reduced_motion_load();
        if std::env::var("ADIPLAY_NATIVE_SHOT").is_ok() {
            if let Ok(v) = std::env::var("ADIPLAY_SHOT_LIGHT") { store.light = v == "1"; }
            if let Ok(v) = std::env::var("ADIPLAY_SHOT_ACCENT") { store.accent = v; store.theme_name.clear(); }
            if let Ok(v) = std::env::var("ADIPLAY_SHOT_NAME") { store.profile_name = v; }
            if std::env::var("ADIPLAY_SHOT_NP").ok().as_deref() == Some("0") { /* handled below */ }
        }
        let data = store::data_dir();
        let sleep_input = if store.sleep_minutes > 0 { store.sleep_minutes.to_string() } else { String::new() };
        let sleep_min = store.sleep_minutes;
        // integrasi: vault rahasia + tema JSON + input non-rahasia
        let (secrets, vault_err) = match integrations::load_secrets(&data) {
            Ok(v) => (v, String::new()),
            Err(e) => (integrations::Secrets::default(), e),
        };
        let (themes, theme_errors) = integrations::list_themes(&data);
        let custom_theme = if store.theme_name.is_empty() { None } else {
            themes.iter().find(|t| t.name == store.theme_name).cloned()
        };
        let theme_status = if !store.theme_name.is_empty() && custom_theme.is_none() {
            format!("Tema '{}' tidak ditemukan di folder themes, memakai tema bawaan", store.theme_name)
        } else { String::new() };
        let relay_input = store.relay_url.clone();
        let discord_input = store.discord_client_id.clone();
        let discord_image_input = store.discord_large_image.clone();
        let lastfm_status = if !vault_err.is_empty() {
            format!("Vault rahasia gagal dibuka: {}", vault_err)
        } else if secrets.lastfm_ready() {
            format!("Terhubung sebagai {} (sesi tersimpan di vault)", secrets.lastfm_user)
        } else { String::new() };
        let profile_input0 = store.profile_name.clone();
        let profile_prompt0 = store.profile_name.trim().is_empty();
        let mut app = App {
            port, store, player: progressive::ProgPlayer::new(), tx, rx,
            page: Page::Home, back_stack: vec![], fwd_stack: vec![],
            np_tab: NpTab::Lagu, np_open: std::env::var("ADIPLAY_SHOT_NP").ok().as_deref() != Some("0"), focus: false,
            home: vec![], home_loading: true, charts: vec![], charts_loading: false,
            chip: 0, search_q: String::new(), search_focus: false,
            search_dirty_at: None, search_last_key: String::new(), suggest: vec![],
            search_res: vec![], search_loading: false,
            last_suggest: std::time::Instant::now(),
            current: None, queue: vec![], q_user: vec![], q_context: String::new(), qidx: 0,
            player_started: false, restore_pos: 0.0, last_generation: 0, manual_play_id: String::new(),
            preloaded_id: String::new(), preloaded_idx: None, preloaded_radio: false,
            pending_transition_idx: None, shuffle_next: None, pending_segments: None,
            home_entities: vec![], moods: vec![], moods_loading: false,
            search_filter: "all".into(), search_entities: vec![], search_top: None,
            search_corrected: None, search_did: None, suggest_items: vec![],
            voice_listening: false, voice_status: String::new(),
            browse: None, browse_loading: false,
            lib_q: String::new(), playlist_rename: String::new(), playlist_rename_for: None,
            lyrics_source: String::new(), lyrics_for: String::new(),
            lyrics_candidates: vec![], lyrics_selected: None,
            lyrics_candidates_open: false, lyrics_menu: false, lyrics_applied_offset: 0.0,
            lyrics_req_seq: 0, lyrics_choice_pending: false,
            lyrics_browse_refetched_for: String::new(),
            track_lyric_meta: HashMap::new(),
            thumb_bytes: HashMap::new(), share_state: None, pip_open: false, accent_menu: false, profile_input: profile_input0, profile_prompt: profile_prompt0,
            reduced_motion, sleep_input,
            backup_path: data.join(migrate::backup_filename()).to_string_lossy().to_string(),
            import_path: data.join(migrate::backup_filename()).to_string_lossy().to_string(),
            yt_link_input: String::new(), settings_status: String::new(),
            migrate_status,
            listen_pending: 0.0, listen_last: std::time::Instant::now(),
            persist_last: std::time::Instant::now(), track_change_at: std::time::Instant::now(),
            heart_pop: None, menu_open_at: std::time::Instant::now(),
            press_state: None, drag_queue_from: None, media_prev: [false; 4],
            hover_prefetch_id: String::new(), pending_resolve_song: None,
            download_tracks: HashMap::new(), demo_browse_opened: false, lyric_active_seen: None, pip_was_open: false, text_typing: false, dur_known: HashMap::new(),
            radio: vec![], related: vec![],
            lyrics: vec![], lyrics_plain: vec![], lyrics_loading: false,
            loading_track: false, load_error: String::new(),
            textures: HashMap::new(), thumb_pending: Default::default(),
            cover_avg: HashMap::new(),
            quote: QUOTES[qi].to_string(), toast: String::new(),
            toast_until: std::time::Instant::now(), menu: None,
            artist_name: String::new(), artist_tracks: vec![], artist_loading: false,
            lib_tab: 0, new_playlist: String::new(), sleep_min, sleep_until: None,
            shot, shot_sent: false, frame: 0, demo_played: false,
            ended_handled_for: String::new(), pending_download: None,
            last_page: Page::Home, page_since: std::time::Instant::now(),
            update_status: String::new(), update_checking: false,
            update_downloading: false, update_progress: None,
            update_release: None, update_is_newer: false,
            update_dialog_open: false, update_downloaded: None,
            lyrics_translated: vec![], lyrics_roman: vec![],
            lyrics_translate_loading: false,
            podcast_url_input: String::new(), podcast_loading: false,
            podcast_open: None, local_folder_input: String::new(),
            local_scanning: false, stats_period: 2,
            prefetch_warm: HashMap::new(), prefetch_inflight: Default::default(),
            prefetch_last: std::time::Instant::now(), click_at: None,
            secrets, custom_theme, themes, theme_errors, theme_status,
            sync_password: String::new(), sync_addr_input: String::new(),
            sync_code_input: String::new(), sync_host: None,
            sync_status: String::new(), relay_input,
            discord_input, discord_image_input, discord_client: None,
            lastfm_key_input: String::new(), lastfm_secret_input: String::new(),
            lastfm_token: String::new(), lastfm_status,
            audd_token_input: String::new(), audd_status: String::new(),
            audd_result: None, audd_busy: false,
            cast_targets: vec![], cast_status: String::new(), cast_busy: false,
            cast_session: None, cast_dlna: None, cast_server: None,
            scrobble_id: String::new(), scrobble_started_at: 0,
            scrobble_played: 0.0, scrobble_done: false,
            integ_playing_state: None, shot_integrations: String::new(),
        };
        if app.store.discord_enabled && !app.store.discord_client_id.is_empty() {
            app.start_discord();
        }
        app.apply_player_settings();
        // 2. pulihkan antrean terakhir (cue, tidak langsung bunyi)
        if let Some(st) = app.store.restore_queue_state() {
            app.queue = st.queue.iter().map(|q| q.track.clone()).collect();
            app.q_user = st.queue.iter().map(|q| q.user).collect();
            app.qidx = st.index;
            app.q_context = st.context.clone();
            app.restore_pos = st.position_secs;
            if let Some(cur) = app.queue.get(app.qidx).cloned() {
                app.current = Some(cur.clone());
                app.fetch_lyrics(&cur, false);
                let id = cur.id.clone();
                app.api(format!("/api/next?videoId={}", enc(&cur.id)), move |v| Msg::Next(id, v));
            }
        }
        if !app.migrate_status.is_empty() {
            let m = app.migrate_status.clone();
            app.toast(m);
        }
        // deep link --go=...
        if let Some(g) = &go { app.apply_go(g); }
        if let Some((_, pg, _)) = &app.shot.clone() {
            match pg.as_str() {
                "search" => { app.page = Page::Search; app.search_q = "Diana Sastra".into(); app.do_search(); }
                "library" => { app.page = Page::Library; }
                "downloads" => { app.page = Page::Library; app.lib_tab = 2; }
                "saved" => { app.page = Page::Library; app.lib_tab = 3; }
                "lyrics" => { app.np_tab = NpTab::Lirik; app.store.karaoke = true; }
                "lyrics-candidates" => {
                    app.np_tab = NpTab::Lirik; app.store.karaoke = true;
                    app.lyrics_candidates_open = true;
                }
                "lyrics-clean" => { app.np_tab = NpTab::Lirik; }
                "lyrics-menu" => {
                    app.np_tab = NpTab::Lirik; app.lyrics_menu = true;
                }
                "pip-lyrics-on" => { app.pip_open = true; app.store.pip_lyrics = true; }
                "pip-lyrics-off" => { app.pip_open = true; app.store.pip_lyrics = false; }
                "charts" => { app.page = Page::Charts; app.load_charts(); }
                "settings" => { app.page = Page::Settings; }
                "integrations" => { app.page = Page::Settings; app.shot_integrations = "all".into(); }
                x if x.starts_with("integrations-") => {
                    app.page = Page::Settings;
                    app.shot_integrations = x.trim_start_matches("integrations-").to_string();
                }
                "profile" => { app.page = Page::Profile; }
                "stats" => { app.page = Page::Stats; }
                "podcast" => { app.page = Page::Library; app.lib_tab = 5; }
                "local" => { app.page = Page::Library; app.lib_tab = 6; }
                "eq" => { app.page = Page::Settings; }
                "queue" => { app.page = Page::Queue; }
                "mix" => { app.page = Page::Mix; }
                "mixdetail" => { app.page = Page::Mix; }
                "browse" => { app.page = Page::Browse; app.browse_loading = true; }
                "artist" => { app.open_artist("Chrisye".into()); }
                "share" => { app.page = Page::Home; }
                "pip" => { app.pip_open = true; }
                _ => {}
            }
        }
        if app.shot.is_some() { app.seed_shot_demo(); }
        app.fetch_home();
        app.fetch_moods();
        // cek pembaruan saat buka: thread latar, tidak memblokir UI;
        // mode screenshot dilewati agar smoke test tidak kena dialog
        if app.shot.is_none() {
            app.check_update(false);
        } else {
            app.update_status = "Cek pembaruan dilewati di mode screenshot.".into();
        }
        app
    }

    /// Lirik + kandidat contoh HANYA mode screenshot v3.2.3
    /// (lyrics-candidates / pip / pip-lyrics-on / pip-lyrics-off).
    fn seed_demo_candidates(&mut self) {
        self.lyrics_loading = false;
        self.lyrics = vec![
            (0.0, "Di bawah langit senja kita berjanji".into()),
            (4.0, "Menjaga cerita yang takkan pergi".into()),
            (8.0, "Walau waktu terus berlari".into()),
            (12.0, "Namamu tetap di hati ini".into()),
        ];
        self.lyrics_source = "LRCLIB".into();
        let cand = |fp: &str, source: &str, version: &str, album: &str,
                    dur: f64, selected: bool| LyricCandidate {
            fingerprint: fp.into(), source: source.into(),
            title: "사랑해 (Saranghae)".into(), artist: "Contoh Artis".into(),
            album: album.into(), version: version.into(), duration: dur,
            duration_diff: None, synced: String::new(), plain: String::new(),
            lines: vec![], selected, instrumental: false,
            has_synced: true, has_plain: true,
            rejected: String::new(), note: String::new(),
        };
        self.lyrics_candidates = vec![
            cand("demo-lrclib", "LRCLIB", "original", "Album Senja", 214.0, true),
            cand("demo-ytm", "YouTube Music", "original", "Album Senja", 214.0, false),
            cand("demo-netease-live", "NetEase", "live", "", 226.0, false),
            cand("demo-textyl", "Textyl", "acoustic", "", 209.0, false),
        ];
        self.lyrics_selected = Some(0);
    }

    /// Data contoh HANYA mode screenshot (ADIPLAY_NATIVE_SHOT) agar halaman
    /// baru bisa difoto tanpa akun/jaringan. Tidak dipakai di mode normal.
    fn seed_shot_demo(&mut self) {
        let pg = self.shot.as_ref().map(|x| x.1.clone()).unwrap_or_default();
        let demo = Track { id: "demo-shot".into(), title: "사랑해 (Saranghae)".into(),
            artist: "Contoh Artis".into(), thumb: "logo://mark".into(),
            dur: 214.0, file: String::new() };
        self.current = Some(demo.clone());
        self.queue = vec![demo];
        self.q_user = vec![false];
        self.demo_played = true;
        match pg.as_str() {
            "lyrics" => {
                self.lyrics_loading = false;
                self.store.lyric_romanize = true;
                self.store.lyric_translate = "id".into();
                self.lyrics = vec![
                    (0.0, "사랑해 너를 사랑해".into()),
                    (4.0, "こんにちは 世界".into()),
                    (8.0, "Привет, мой друг".into()),
                    (12.0, "αγάπη μου".into()),
                ];
                self.lyrics_source = "contoh screenshot".into();
                self.lyrics_translated = vec![
                    "Aku mencintaimu, aku mencintaimu".into(),
                    "Halo, dunia".into(), "Halo, temanku".into(), "Cintaku".into(),
                ];
                self.refresh_lyric_roman();
            }
            "lyrics-candidates" | "lyrics-clean" | "lyrics-menu"
            | "pip" | "pip-lyrics-on" | "pip-lyrics-off" => {
                self.seed_demo_candidates();
            }
            "podcast" => {
                self.store.podcasts = vec![store::PodcastSub {
                    url: "https://contoh.id/feed.xml".into(),
                    title: "Podcast Kopi Pagi".into(), image: String::new(),
                    description: "Ngobrol santai soal hidup, kerja, dan kopi.".into(),
                    episodes: (1..=4).map(|i| store::PodcastEpisodeStore {
                        title: format!("Episode {}: Cerita minggu ini", i),
                        audio_url: format!("https://contoh.id/ep{}.mp3", i),
                        published: String::new(), duration_secs: 1800.0 + i as f64 * 137.0,
                        description: String::new(), guid: format!("g{}", i),
                    }).collect(),
                }];
                self.podcast_open = Some(0);
            }
            "local" => {
                let dir = store::data_dir().join("demo-music");
                let _ = std::fs::create_dir_all(&dir);
                let names = [("Diana Sastra", "Kembang Kenangan"),
                    ("Chrisye", "Kala Cinta Menggoda"), ("Didi Kempot", "Sewu Kutho"),
                    ("Iwan Fals", "Bento")];
                self.store.local_folders = vec![dir.to_string_lossy().to_string()];
                self.store.local_tracks = names.iter().map(|(a, t)| {
                    let path = dir.join(format!("{} - {}.mp3", a, t));
                    let _ = std::fs::write(&path, b"demo");
                    Track { id: format!("localfile:{}", core_a::fnv1a_hex(&path.to_string_lossy())),
                        title: t.to_string(), artist: a.to_string(), thumb: String::new(),
                        dur: 0.0, file: path.to_string_lossy().to_string() }
                }).collect();
            }
            "stats" => {
                let now = store::now_secs();
                let songs = [("a1", "Kembang Kenangan", "Diana Sastra"),
                    ("a2", "Sewu Kutho", "Didi Kempot"), ("a3", "Bento", "Iwan Fals"),
                    ("a4", "Kala Cinta Menggoda", "Chrisye")];
                self.store.listen_events = (0..42).map(|i| {
                    let (id, title, artist) = songs[i % songs.len()];
                    store::ListenEventStore {
                        ts: now - (i as u64 % 14) * 86400 - (i as u64 * 977) % 43200,
                        id: id.into(), title: title.into(), artist: artist.into(),
                        secs: 210.0 + (i % 5) as f64 * 37.0,
                    }
                }).collect();
            }
            "eq" => {
                self.store.eq_preset = "Bass".into();
                self.store.eq_gains = core_a::eq_preset("Bass").unwrap().gains;
                self.store.normalize = true;
                self.store.click_latency_ms = vec![820, 640, 510, 430, 390];
                self.apply_player_settings();
            }
            "mixdetail" => {
                let names = [("Kembang Kenangan", "Diana Sastra"), ("Sewu Kutho", "Didi Kempot"),
                    ("Bento", "Iwan Fals"), ("Kala Cinta Menggoda", "Chrisye"),
                    ("Negoro Angin", "Denny Caknan"), ("Teh Hijau", "Tulus"),
                    ("Balonku", "Lagu Anak"), ("Jeger", "Diana Sastra")];
                let tracks: Vec<Track> = names.iter().enumerate().map(|(i, (t, a))| Track {
                    id: format!("demo-mix-{}", i), title: t.to_string(), artist: a.to_string(),
                    thumb: "logo://mark".into(), dur: 214.0 + i as f64 * 17.0,
                    file: String::new() }).collect();
                self.open_mix_detail("Mix Personal",
                    "Dari favorit & yang sering kamu putar", &tracks);
            }
            _ => {}
        }
    }
    /// Cek rilis terbaru GitHub di thread latar. `manual` = dari tombol
    /// Pengaturan (hasil selalu di-toast); cek saat buka hanya membuka
    /// dialog + toast bila ada versi baru, error cukup di status.
    fn check_update(&mut self, manual: bool) {
        if self.update_checking {
            if manual { self.toast("Sedang mengecek pembaruan…"); }
            return;
        }
        if self.update_downloading {
            if manual { self.toast("Unduhan pembaruan sedang jalan, tunggu selesai ya"); }
            return;
        }
        self.update_checking = true;
        self.update_status = "Mengecek pembaruan dari GitHub Releases…".into();
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            let res = update::check_latest(VERSION);
            let _ = tx.send(Msg::UpdateChecked(manual, res));
        });
    }

    /// Unduh + verifikasi asset Setup di thread latar (progres via Msg).
    /// Di Windows, sesudah terverifikasi installer /S dijalankan lalu
    /// app keluar (lihat Msg::UpdateDownloaded).
    fn start_update_download(&mut self) {
        if self.update_downloading {
            self.toast("Unduhan pembaruan sedang jalan…");
            return;
        }
        if self.update_checking {
            self.toast("Sedang mengecek pembaruan, tunggu sebentar ya");
            return;
        }
        let Some(rel) = self.update_release.clone() else {
            self.update_status = "Belum ada hasil cek pembaruan. Ketuk Cek pembaruan dulu.".into();
            self.toast("Cek pembaruan dulu ya");
            return;
        };
        if !self.update_is_newer {
            self.toast(format!("Sudah versi terbaru ({})", VERSION));
            return;
        }
        let Some(setup) = rel.setup.clone() else {
            self.update_status = format!(
                "Rilis {} tidak berisi asset Setup (.exe) untuk Windows. Buka halaman rilis untuk unduh manual.",
                rel.tag);
            self.toast("Rilis ini tidak berisi asset Setup Windows");
            return;
        };
        self.update_downloading = true;
        self.update_progress = Some((0, setup.size));
        self.update_status = format!("Mengunduh {} ({})…", setup.name, fmt_bytes(setup.size));
        let dest = store::data_dir().join("updates");
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            let tx2 = tx.clone();
            let mut progress = move |got: u64, total: u64| {
                let _ = tx2.send(Msg::UpdateProgress(got, total));
            };
            let res = update::download_and_verify(&rel, &dest, &mut progress)
                .map(|d| (d.path.to_string_lossy().to_string(), d.size, d.verified.join(", "), d.sha256, d.md5));
            let _ = tx.send(Msg::UpdateDownloaded(res));
        });
    }

    fn open_release_page(&mut self) {
        let url = self.update_release.as_ref().map(|r| r.html_url.clone())
            .unwrap_or_else(|| update::RELEASES_PAGE.to_string());
        match update::open_url(&url) {
            Ok(()) => self.toast("Halaman rilis dibuka di browser"),
            Err(e) => { self.update_status = e.clone(); self.toast(e); }
        }
    }

    fn apply_go(&mut self, g: &str) {
        match g.trim().to_lowercase().as_str() {
            "favorit" | "favorites" => { self.lib_tab = 0; self.page = Page::Library; }
            "mix" => { self.page = Page::Mix; }
            "cari" | "search" => { self.page = Page::Search; self.search_focus = true; }
            "unduhan" | "downloads" => { self.lib_tab = 2; self.page = Page::Library; }
            "koleksi" | "library" => { self.page = Page::Library; }
            "pengaturan" | "settings" => { self.page = Page::Settings; }
            "statistik" | "stats" | "wrapped" => { self.page = Page::Stats; }
            "antrean" | "queue" => { self.page = Page::Queue; }
            "tangga" | "charts" => { self.page = Page::Charts; self.load_charts(); }
            _ => { self.page = Page::Home; }
        }
    }

    fn api(&self, path: String, f: impl FnOnce(Value) -> Msg + Send + 'static) {
        self.api_inner(path, f, false);
    }
    fn api_quiet(&self, path: String, f: impl FnOnce(Value) -> Msg + Send + 'static) {
        self.api_inner(path, f, true);
    }
    fn api_inner(&self, path: String, f: impl FnOnce(Value) -> Msg + Send + 'static, quiet: bool) {
        let tx = self.tx.clone();
        let port = self.port;
        std::thread::spawn(move || {
            let url = format!("http://127.0.0.1:{}{}", port, path);
            let client = reqwest::blocking::Client::builder()
                .timeout(std::time::Duration::from_secs(60)).build();
            let res = client.and_then(|c| c.get(&url).send())
                .and_then(|r| r.json::<Value>());
            match res {
                Ok(v) => { let _ = tx.send(f(v)); }
                Err(e) => {
                    if quiet { let _ = tx.send(Msg::Prefetch(String::new())); }
                    else { let _ = tx.send(Msg::Err(format!("{}", e))); }
                }
            }
        });
    }
    fn fetch_home(&mut self) {
        self.home_loading = true;
        // 6. home-personal: seed lagu terakhir + artis teratas dari data lokal
        let seeds: Vec<String> = self.store.history.iter().take(2).map(|h| h.track.id.clone()).collect();
        let artists: Vec<String> = self.store.top_artists(3).into_iter().map(|(a, _)| a)
            .filter(|a| a != "Unknown").collect();
        if seeds.is_empty() && artists.is_empty() {
            self.api("/api/home".into(), Msg::Home);
        } else {
            self.api(format!("/api/home-personal?seeds={}&artists={}",
                enc(&seeds.join(",")), enc(&artists.join("|"))), Msg::Home);
        }
    }
    fn fetch_moods(&mut self) {
        if self.moods_loading || !self.moods.is_empty() { return; }
        self.moods_loading = true;
        self.api_quiet("/api/moods".into(), |v| Msg::Moods(v));
    }
    fn load_charts(&mut self) {
        if self.charts_loading || !self.charts.is_empty() { return; }
        self.charts_loading = true;
        self.api("/api/charts".into(), Msg::Charts);
    }
    fn do_search(&mut self) {
        let q = self.search_q.trim().to_string();
        if q.is_empty() { return; }
        self.search_dirty_at = None;
        self.search_last_key = format!("{}|{}", q, self.search_filter);
        self.search_loading = true;
        self.suggest.clear();
        self.suggest_items.clear();
        self.store.push_search(&q);
        self.store.save();
        let (q2, f) = (q.clone(), self.search_filter.clone());
        self.api(format!("/api/search?q={}&filter={}", enc(&q), enc(&self.search_filter)),
            move |v| Msg::Search(q2, f, v));
    }

    /// Mengetik di satu-satunya kotak cari (topbar): pindah ke menu Cari,
    /// saran langsung, hasil otomatis setelah jeda singkat (debounce).
    fn on_search_typed(&mut self) {
        if self.page != Page::Search { self.go(Page::Search); }
        self.last_suggest = std::time::Instant::now();
        let q = self.search_q.trim().to_string();
        if q.is_empty() {
            self.search_dirty_at = None;
            self.search_loading = false;
            self.suggest.clear(); self.suggest_items.clear();
            self.search_entities.clear(); self.search_res.clear();
            self.search_top = None; self.search_corrected = None; self.search_did = None;
            return;
        }
        self.search_dirty_at = Some(std::time::Instant::now());
        if q.len() >= 2 {
            self.api_quiet(format!("/api/suggest?q={}", enc(&q)), |v| {
                let mut items: Vec<SuggestItem> = Vec::new();
                if let Some(arr) = v.get("items").and_then(|x| x.as_array()) {
                    for it in arr {
                        let text = it.get("text").and_then(|x| x.as_str()).unwrap_or("").to_string();
                        if text.is_empty() { continue; }
                        let mut ent = entity_of(it);
                        if ent.is_none() {
                            if let Some(bid) = it.get("browseId").and_then(|x| x.as_str())
                                .filter(|x| !x.is_empty()) {
                                ent = Some(Entity {
                                    kind: it.get("browseType").and_then(|x| x.as_str())
                                        .unwrap_or("playlist").to_string(),
                                    title: text.clone(), subtitle: String::new(),
                                    thumb: String::new(), browse_id: bid.to_string(),
                                    params: String::new(), track: None });
                            } else if let Some(vid) = it.get("videoId").and_then(|x| x.as_str())
                                .filter(|x| !x.is_empty()) {
                                let t = Track { id: vid.to_string(), title: text.clone(),
                                    artist: String::new(),
                                    thumb: format!("https://i.ytimg.com/vi/{}/hqdefault.jpg", vid),
                                    dur: 0.0, file: String::new() };
                                ent = Some(Entity { kind: "song".into(), title: text.clone(),
                                    subtitle: String::new(), thumb: t.thumb.clone(),
                                    browse_id: String::new(), params: String::new(), track: Some(t) });
                            }
                        }
                        items.push(SuggestItem { text, entity: ent });
                    }
                }
                if items.is_empty() {
                    if let Some(arr) = v.get("suggestions").and_then(|x| x.as_array()) {
                        items = arr.iter().filter_map(|x| x.as_str())
                            .map(|t| SuggestItem { text: t.to_string(), entity: None }).collect();
                    }
                }
                Msg::Suggest(items)
            });
        } else { self.suggest.clear(); self.suggest_items.clear(); }
    }
    /// Debounce pencarian otomatis: jalan sendiri 350ms setelah berhenti
    /// mengetik, tanpa Enter/klik. Dipanggil tiap frame dari update().
    fn tick_search_debounce(&mut self, ctx: &egui::Context) {
        if let Some(at) = self.search_dirty_at {
            let key = format!("{}|{}", self.search_q.trim(), self.search_filter);
            if key == self.search_last_key { self.search_dirty_at = None; return; }
            let wait = std::time::Duration::from_millis(350);
            if at.elapsed() >= wait { self.do_search(); }
            else { ctx.request_repaint_after(wait - at.elapsed()); }
        }
    }
    /// Klik kartu Mix membuka daftar lagunya dulu (halaman playlist);
    /// lagu baru bunyi dari tombol play terpisah di halaman itu.
    fn open_mix_detail(&mut self, title: &str, sub: &str, tracks: &[Track]) {
        self.browse = Some(BrowsePage {
            browse_id: format!("mix:{}", title), kind: "mix".into(),
            title: title.to_string(), subtitle: sub.to_string(), desc: String::new(),
            thumb: tracks.first().map(|t| t.thumb.clone()).unwrap_or_default(),
            params: String::new(), tracks: tracks.to_vec(), sections: vec![],
            saveable: false,
        });
        self.browse_loading = false;
        self.go(Page::Browse);
    }
    fn toast(&mut self, s: impl Into<String>) {
        self.toast = s.into();
        self.toast_until = std::time::Instant::now() + std::time::Duration::from_secs(3);
    }
    fn go(&mut self, p: Page) {
        if p != self.page {
            self.back_stack.push(self.page);
            self.fwd_stack.clear();
            self.page = p;
            if p == Page::Charts { self.load_charts(); }
        }
    }

    fn open_artist(&mut self, name: String) {
        if name.trim().is_empty() { return; }
        self.artist_name = name.clone();
        self.artist_tracks.clear();
        self.artist_loading = true;
        self.go(Page::Artist);
        self.api(format!("/api/search?q={}&filter=songs", enc(&name)),
            move |v| Msg::Artist(name, v));
    }
    /// 5. Buka halaman Browse album/playlist/artis/mood penuh.
    fn open_browse(&mut self, e: &Entity) {
        if e.browse_id.is_empty() { return; }
        self.browse = Some(BrowsePage {
            browse_id: e.browse_id.clone(), kind: e.kind.clone(),
            title: e.title.clone(), subtitle: e.subtitle.clone(), desc: String::new(),
            thumb: e.thumb.clone(), params: e.params.clone(),
            tracks: vec![], sections: vec![],
            saveable: ["album", "playlist", "artist"].contains(&e.kind.as_str()),
        });
        self.browse_loading = true;
        self.go(Page::Browse);
        let id = e.browse_id.clone();
        let params = if e.params.is_empty() { String::new() }
            else { format!("&params={}", enc(&e.params)) };
        self.api(format!("/api/browse?id={}{}", enc(&e.browse_id), params),
            move |v| Msg::Browse(id, v));
    }
    fn open_entity(&mut self, e: &Entity, ctx_tracks: &[Track]) {
        if let Some(t) = &e.track {
            if e.kind == "song" || e.kind == "video" || e.browse_id.is_empty() {
                self.play_track_ctx(t.clone(), ctx_tracks.to_vec());
                return;
            }
        }
        if !e.browse_id.is_empty() { self.open_browse(e); }
        else if let Some(t) = &e.track { self.play_track_ctx(t.clone(), ctx_tracks.to_vec()); }
    }

    // ---------- pemutaran (ProgPlayer) ----------
    fn effective_low(&self) -> bool { self.store.low_quality && !self.store.yt_hq }
    /// Durasi terbaik yang diketahui untuk lagu (track/pool/cache next).
    fn dur_hint_for(&self, t: &Track) -> f64 {
        let mut d = t.dur;
        if let Some(k) = self.dur_known.get(&t.id) { d = d.max(*k); }
        if d <= 0.0 {
            for pool in [&self.queue, &self.radio, &self.related] {
                if let Some(x) = pool.iter().find(|x| x.id == t.id && x.dur > 0.0) {
                    d = x.dur; break;
                }
            }
        }
        if d <= 0.0 {
            if let Some(h) = self.store.history.iter().find(|h| h.track.id == t.id && h.track.dur > 0.0) {
                d = h.track.dur;
            } else if let Some(f) = self.store.favorites.iter().find(|f| f.id == t.id && f.dur > 0.0) {
                d = f.dur;
            }
        }
        d
    }
    /// Durasi tampil panel/mini/PiP: ProgState.dur vs track.dur vs cache, jangan 0.
    fn current_dur(&self, st: &progressive::ProgState) -> f64 {
        let mut d = st.dur;
        if let Some(c) = &self.current { d = d.max(self.dur_hint_for(c)); }
        d
    }
    /// Catat durasi yang baru diketahui ke current/antrean/radio/store.
    fn learn_dur(&mut self, id: &str, dur: f64) {
        if dur <= 0.0 || id.is_empty() { return; }
        let prev = self.dur_known.get(id).copied().unwrap_or(0.0);
        if (prev - dur).abs() < 0.5 && prev > 0.0 { return; }
        self.dur_known.insert(id.to_string(), dur);
        if let Some(c) = &mut self.current { if c.id == id { c.dur = dur; } }
        for pool in [&mut self.queue, &mut self.radio, &mut self.related] {
            for x in pool.iter_mut() { if x.id == id { x.dur = dur; } }
        }
        let mut dirty = false;
        for h in &mut self.store.history {
            if h.track.id == id && (h.track.dur - dur).abs() > 0.5 { h.track.dur = dur; dirty = true; }
        }
        for f in &mut self.store.favorites {
            if f.id == id && (f.dur - dur).abs() > 0.5 { f.dur = dur; dirty = true; }
        }
        for dl in &mut self.store.downloads {
            if dl.id == id && (dl.dur - dur).abs() > 0.5 { dl.dur = dur; dirty = true; }
        }
        for pl in &mut self.store.playlists {
            for x in &mut pl.tracks {
                if x.id == id && (x.dur - dur).abs() > 0.5 { x.dur = dur; dirty = true; }
            }
        }
        if dirty { self.store.save(); }
    }
    fn req_for(&self, t: &Track) -> progressive::ProgRequest {
        let low = self.effective_low();
        let hint = self.dur_hint_for(t);
        let mut req = if t.file.starts_with("http://") || t.file.starts_with("https://") {
            // episode podcast: stream langsung dari enclosure RSS
            let mut r = progressive::ProgRequest::url(t.file.clone(), t.id.clone(), hint);
            r.title = t.title.clone(); r.artist = t.artist.clone(); r
        } else if !t.file.is_empty() && std::path::Path::new(&t.file).exists() {
            progressive::ProgRequest::file(t.file.clone(), t.id.clone(), hint)
        } else {
            progressive::ProgRequest::stream(self.port, &t.id, &t.title, &t.artist, low, hint)
        };
        req.title = t.title.clone();
        req.artist = t.artist.clone();
        req.low = low;
        req
    }
    fn apply_player_settings(&self) {
        self.player.set_volume(if self.store.muted { 0.0 } else { self.store.volume });
        self.player.set_speed(self.store.speed);
        self.player.set_crossfade_secs(self.store.crossfade_secs as f32);
        self.player.set_eq(self.store.eq_gains, self.store.normalize);
    }
    fn persist_queue(&mut self) {
        let pos = if self.player_started { self.player.snapshot().pos } else { self.restore_pos };
        let q = self.queue.clone();
        let flags = self.q_user.clone();
        let ctx = self.q_context.clone();
        self.store.save_queue_state(&q, &flags, self.qidx, &ctx, pos);
        self.store.save();
        self.persist_last = std::time::Instant::now();
    }
    /// Metadata lirik lagu ini: yang tertangkap dari API, ditambah
    /// album lagu lokal (tersimpan sebagai "artis • album") dan versi
    /// dari judul bila belum ada.
    fn lyric_meta_for(&self, t: &Track) -> TrackLyricMeta {
        let mut meta = self.track_lyric_meta.get(&t.id).cloned()
            .unwrap_or_default();
        if meta.album.is_empty() && t.id.starts_with("localfile:") {
            if let Some((_, album)) = t.artist.rsplit_once(" • ") {
                meta.album = album.trim().to_string();
            }
        }
        if meta.version.is_empty() {
            meta.version = version_of_title(&t.title);
        }
        meta
    }
    fn note_track_metas(&mut self, v: &Value) {
        collect_track_metas(v, &mut self.track_lyric_meta);
        // jangan membengkak: pertahankan lagu yang relevan saja
        if self.track_lyric_meta.len() > 800 {
            let mut keep: std::collections::HashSet<String> =
                self.queue.iter().map(|t| t.id.clone()).collect();
            if let Some(c) = &self.current { keep.insert(c.id.clone()); }
            keep.extend(self.store.favorites.iter().map(|t| t.id.clone()));
            self.track_lyric_meta.retain(|id, _| keep.contains(id));
        }
    }
    fn selected_lyric_fingerprint(&self) -> Option<String> {
        self.lyrics_selected
            .and_then(|i| self.lyrics_candidates.get(i))
            .map(|c| c.fingerprint.clone())
    }
    fn fetch_lyrics(&mut self, t: &Track, retry: bool) {
        self.lyrics_loading = true;
        self.lyrics_for = t.id.clone();
        self.lyrics_req_seq += 1;
        let seq = self.lyrics_req_seq;
        let id = t.id.clone();
        let meta = self.lyric_meta_for(t);
        let choice = self.store.lyric_choice(&t.id).map(|s| s.to_string());
        // offset milik kandidat pilihan (bukan kandidat lain)
        let offset = self.store.lyric_offset_for(&t.id, choice.as_deref());
        self.lyrics_applied_offset = offset;
        // peta offset semua kandidat lagu ini (pilihan di depan, maks 24)
        let prefix = format!("{}|", t.id);
        let mut cand_offsets: Vec<(String, f32)> = Vec::new();
        if let Some(ch) = &choice {
            cand_offsets.push((ch.clone(), offset));
        }
        for (key, off) in &self.store.lyric_candidate_offsets {
            if let Some(fp) = key.strip_prefix(&prefix) {
                if !cand_offsets.iter().any(|(f, _)| f == fp) {
                    cand_offsets.push((fp.to_string(), *off));
                }
            }
            if cand_offsets.len() >= 24 { break; }
        }
        let path = lyrics_path(&t.title, &t.artist, self.dur_hint_for(t),
            &t.id, &meta, choice.as_deref(), offset, &cand_offsets,
            if retry { Some(store::now_ms()) } else { None });
        self.api(path, move |v| Msg::Lyrics(id, seq, v));
    }
    /// Terapkan lirik tertanam satu kandidat secara lokal (tanpa
    /// jaringan), dengan offset khusus kandidat itu.
    fn apply_candidate_local(&mut self, cand: &LyricCandidate, video_id: &str) {
        let offset = self.store.lyric_offset_for(video_id,
            Some(&cand.fingerprint));
        if !cand.lines.is_empty() {
            // lines tertanam dianggap sudah termasuk offset permintaan
            // terakhir; geser ke offset kandidat ini.
            let delta = (offset - self.lyrics_applied_offset) as f64;
            self.lyrics = cand.lines.iter()
                .map(|(t, l)| ((t + delta).max(0.0), l.clone())).collect();
            self.lyrics_plain.clear();
        } else if !cand.synced.trim().is_empty() {
            self.lyrics = parse_lrc(&cand.synced).into_iter()
                .map(|(t, l)| ((t + offset as f64).max(0.0), l)).collect();
            self.lyrics_plain.clear();
        } else {
            self.lyrics.clear();
            self.lyrics_plain = cand.plain.lines()
                .map(|l| l.to_string()).collect();
        }
        self.lyrics_source = if cand.source.is_empty() {
            "Kandidat lirik".into()
        } else { cand.source.clone() };
        self.lyrics_applied_offset = offset;
        self.lyrics_loading = false;
        self.lyrics_translated.clear();
        self.refresh_lyric_roman();
        if !self.store.lyric_translate.is_empty() {
            self.fetch_lyric_translation();
        }
    }
    /// Pengguna memilih kandidat lewat "Lirik tidak pas?": pilihan
    /// disimpan per videoId, offset efektif kandidat itu distabilkan
    /// ke map per-fingerprint, lalu lirik diganti (lokal bila tertanam,
    /// selain itu minta ulang ke /api/lyrics dengan pilihan tersebut).
    fn choose_lyric_candidate(&mut self, idx: usize) {
        let Some(cur) = self.current.clone() else { return };
        let Some(cand) = self.lyrics_candidates.get(idx).cloned() else {
            return;
        };
        if self.lyrics_selected == Some(idx)
            && self.store.lyric_choice(&cur.id) == Some(cand.fingerprint.as_str()) {
            self.lyrics_candidates_open = false;
            return;
        }
        // hitung offset SEBELUM pilihan diganti: kandidat baru tidak
        // mewarisi geseran kandidat sebelumnya.
        let eff = self.store.lyric_offset_for(&cur.id, Some(&cand.fingerprint));
        self.store.set_lyric_choice(&cur.id, &cand.fingerprint);
        self.store.set_lyric_offset_for(&cur.id, Some(&cand.fingerprint), eff);
        self.store.save();
        self.lyrics_selected = Some(idx);
        self.lyrics_candidates_open = false;
        if cand.has_embedded() {
            self.apply_candidate_local(&cand, &cur.id);
            self.toast(format!("Lirik diganti: {}",
                if cand.source.is_empty() { "kandidat pilihan" } else { &cand.source }));
        } else {
            self.lyrics_choice_pending = true;
            self.fetch_lyrics(&cur, false);
            self.toast("Mengganti lirik ke kandidat pilihan…");
        }
    }
    /// Kembali ke kandidat otomatis pilihan server.
    fn clear_lyric_choice(&mut self) {
        let Some(cur) = self.current.clone() else { return };
        self.store.set_lyric_choice(&cur.id, "");
        self.store.save();
        self.lyrics_candidates_open = false;
        self.fetch_lyrics(&cur, false);
        self.toast("Lirik kembali otomatis (pilihan server)");
    }
    fn fetch_sponsor(&mut self, id: &str) {
        if !self.store.sponsorblock { return; }
        let id2 = id.to_string();
        self.api_quiet(format!("/api/sponsorblock?videoId={}", enc(id)), move |v| {
            let segs = v.get("segments").and_then(|x| x.as_array()).map(|a| {
                a.iter().filter_map(|seg| {
                    let st = seg.get("start")?.as_f64()?;
                    let en = seg.get("end")?.as_f64()?;
                    if en > st { Some((st, en)) } else { None }
                }).collect()
            }).unwrap_or_default();
            Msg::Sponsor(id2, segs)
        });
    }
    fn hover_prefetch(&mut self, t: &Track) {
        if self.hover_prefetch_id == t.id || t.id.is_empty() { return; }
        if !t.file.is_empty() || t.id.starts_with("localfile:") || t.id.starts_with("pod:") { return; }
        if self.prefetch_warm.contains_key(&t.id) { return; }
        self.hover_prefetch_id = t.id.clone();
        self.prefetch_inflight.insert(t.id.clone());
        let id = t.id.clone();
        self.api_quiet(format!("/api/prefetch/{}?q={}&t={}&a={}", enc(&t.id),
            if self.effective_low() { "low" } else { "hi" }, enc(&t.title), enc(&t.artist)),
            move |_| Msg::Prefetch(id));
        // durasi hasil cari/home sering 0: ambil dari antrean next saat hover
        if self.dur_hint_for(t) <= 0.0 && !self.dur_known.contains_key(&t.id) {
            self.dur_known.insert(t.id.clone(), 0.0); // penanda sedang diambil
            let id2 = t.id.clone();
            self.api_quiet(format!("/api/next?videoId={}", enc(&t.id)), move |v| {
                let d = v.get("queue").and_then(|q| q.as_array())
                    .and_then(|a| a.iter().filter_map(track_of).find(|x| x.id == id2))
                    .map(|x| x.dur).unwrap_or(0.0);
                Msg::Dur(id2, d)
            });
        }
    }
    /// Prefetch luas: antrean berikutnya, radio, terkait, hasil cari,
    /// beranda, favorit, riwayat — direncanakan core_a::plan_prefetch,
    /// maks 2 per siklus / 3 bersamaan, hemat data hanya antrean+hover.
    fn maybe_prefetch_wide(&mut self) {
        if !self.store.prefetch_wide || self.shot.is_some() { return; }
        if self.prefetch_last.elapsed().as_secs_f64() < 2.5 { return; }
        if self.prefetch_inflight.len() >= 3 { return; }
        self.prefetch_last = std::time::Instant::now();
        // buang tanda hangat >25 menit (cache stream 30 menit)
        self.prefetch_warm.retain(|_, at| at.elapsed().as_secs() < 25 * 60);
        let mut cand: Vec<core_a::PrefetchCandidate> = Vec::new();
        let mut push = |t: &Track, prio: i32, reason: &'static str,
                        cand: &mut Vec<core_a::PrefetchCandidate>| {
            if t.file.is_empty() {
                cand.push(core_a::PrefetchCandidate { id: t.id.clone(), priority: prio, reason });
            }
        };
        for (i, t) in self.queue.iter().skip(self.qidx + 1).take(5).enumerate() {
            push(t, 96 - i as i32 * 2, "antrean", &mut cand);
        }
        for (i, t) in self.radio.iter().take(5).enumerate() { push(t, 72 - i as i32, "radio", &mut cand); }
        for (i, t) in self.related.iter().take(5).enumerate() { push(t, 68 - i as i32, "terkait", &mut cand); }
        for (_, items) in self.search_res.iter().take(2) {
            for (i, t) in items.iter().take(6).enumerate() { push(t, 62 - i as i32, "cari", &mut cand); }
        }
        for (i, t) in self.home_songs().iter().take(8).enumerate() { push(t, 52 - i as i32, "beranda", &mut cand); }
        for (i, t) in self.store.favorites.iter().take(6).enumerate() { push(t, 46 - i as i32, "favorit", &mut cand); }
        for (i, h) in self.store.history.iter().take(6).enumerate() { push(&h.track, 42 - i as i32, "riwayat", &mut cand); }
        let warm: std::collections::HashSet<String> = self.prefetch_warm.keys().cloned()
            .chain(self.prefetch_inflight.iter().cloned()).collect();
        let cur = self.current.as_ref().map(|c| c.id.clone()).unwrap_or_default();
        let plan = core_a::plan_prefetch(cand, &cur, &warm, self.effective_low(), 2);
        // peta id -> track untuk judul/artis prefetch
        let pools: Vec<Track> = self.queue.iter().cloned()
            .chain(self.radio.iter().cloned()).chain(self.related.iter().cloned())
            .chain(self.home_songs()).chain(self.store.favorites.iter().cloned())
            .chain(self.search_res.iter().flat_map(|(_, v)| v.iter().cloned()))
            .collect();
        for c in plan {
            if let Some(t) = pools.iter().find(|t| t.id == c.id).cloned() {
                self.prefetch_inflight.insert(t.id.clone());
                let id = t.id.clone();
                self.api_quiet(format!("/api/prefetch/{}?q={}&t={}&a={}", enc(&t.id),
                    if self.effective_low() { "low" } else { "hi" },
                    enc(&t.title), enc(&t.artist)),
                    move |_| Msg::Prefetch(id));
            }
        }
    }
    /// Terjemahan lirik (MyMemory, hanya bila pengguna menyalakan;
    /// teks lirik dikirim ke layanan itu). Hasil di-cache di store.
    fn fetch_lyric_translation(&mut self) {
        let lang = self.store.lyric_translate.clone();
        if lang.is_empty() { self.lyrics_translated.clear(); return; }
        let Some(cur) = self.current.clone() else { return };
        // cache per kandidat: ganti kandidat = teks lain, terjemahan
        // kandidat sebelumnya tidak boleh dipakai lagi.
        let fp = self.selected_lyric_fingerprint().unwrap_or_default();
        let key = format!("{}|{}|{}", cur.id, fp, lang);
        if let Some(cached) = self.store.lyric_translations.get(&key).cloned() {
            self.lyrics_translated = cached;
            return;
        }
        let lines: Vec<String> = if !self.lyrics.is_empty() {
            self.lyrics.iter().map(|(_, l)| l.clone()).collect()
        } else { self.lyrics_plain.clone() };
        if lines.iter().all(|l| l.trim().is_empty()) { return; }
        self.lyrics_translate_loading = true;
        let tx = self.tx.clone();
        let id = cur.id.clone();
        std::thread::spawn(move || {
            let res = translate_lines(&lines, &lang);
            let _ = tx.send(Msg::LyricsTranslated(id, key, lang, res));
        });
    }
    fn refresh_lyric_roman(&mut self) {
        let lines: Vec<String> = if !self.lyrics.is_empty() {
            self.lyrics.iter().map(|(_, l)| l.clone()).collect()
        } else { self.lyrics_plain.clone() };
        self.lyrics_roman = lines.iter().map(|l| core_a::romanize(l).0).collect();
    }
    fn fetch_podcast(&mut self, url: String) {
        let url = url.trim().to_string();
        if !(url.starts_with("http://") || url.starts_with("https://")) {
            self.toast("Tempel URL RSS podcast (https://…)");
            return;
        }
        self.podcast_loading = true;
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            let res = (|| -> Result<core_a::PodcastFeed, String> {
                let client = reqwest::blocking::Client::builder()
                    .timeout(std::time::Duration::from_secs(20))
                    .user_agent("AdiPlay/3.2 (+podcast RSS)")
                    .build().map_err(|e| e.to_string())?;
                let body = client.get(&url).send().map_err(|e| e.to_string())?
                    .error_for_status().map_err(|e| e.to_string())?
                    .text().map_err(|e| e.to_string())?;
                core_a::parse_podcast_rss(&body)
            })();
            let _ = tx.send(Msg::PodcastFeed(url, res));
        });
    }
    fn scan_local_folder(&mut self, folder: String) {
        let folder = folder.trim().trim_matches('"').to_string();
        if folder.is_empty() { self.toast("Isi path folder musik dulu"); return; }
        self.local_scanning = true;
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            let found = core_a::scan_local_music(std::path::Path::new(&folder));
            let tracks: Vec<Track> = found.iter().map(|t| Track {
                id: t.id(), title: t.title.clone(),
                artist: if t.album.is_empty() { t.artist.clone() }
                    else { format!("{} • {}", t.artist, t.album) },
                thumb: String::new(), dur: 0.0, file: t.path.clone(),
            }).collect();
            let _ = tx.send(Msg::LocalScanned(tracks, folder));
        });
    }
    /// Indeks lagu berikutnya menurut aturan antrean user/shuffle/repeat.
    fn next_index(&mut self) -> Option<usize> {
        if self.queue.is_empty() { return None; }
        let nxt = self.qidx + 1;
        if nxt < self.queue.len() && self.q_user.get(nxt).copied().unwrap_or(false) {
            return Some(nxt); // antrean user selalu prioritas, shuffle tidak melompatinya
        }
        if self.store.shuffle && self.queue.len() > 1 {
            if let Some(i) = self.shuffle_next {
                if i < self.queue.len() && i != self.qidx { return Some(i); }
            }
            let mut n = (std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos()).unwrap_or(0) % self.queue.len() as u128) as usize;
            if n == self.qidx { n = (n + 1) % self.queue.len(); }
            self.shuffle_next = Some(n);
            return Some(n);
        }
        if nxt < self.queue.len() { return Some(nxt); }
        if self.store.repeat == 1 { return Some(0); }
        None
    }
    /// 1. Preload deck cadangan: crossfade/gapless otomatis oleh engine.
    fn refresh_preload(&mut self) {
        if self.current.is_none() || !self.player_started { return; }
        if self.store.repeat == 2 { self.preloaded_id.clear(); self.preloaded_idx = None; self.player.cancel_preload(); return; }
        let target: Option<(Track, Option<usize>, bool)> = match self.next_index() {
            Some(i) => self.queue.get(i).cloned().map(|t| (t, Some(i), false)),
            None => {
                if self.store.autoplay {
                    let cur = self.current.as_ref().map(|c| c.id.clone()).unwrap_or_default();
                    self.radio.iter().find(|t| t.id != cur).cloned().map(|t| (t, None, true))
                } else { None }
            }
        };
        let Some((t, idx, is_radio)) = target else {
            self.preloaded_id.clear(); self.preloaded_idx = None; self.preloaded_radio = false;
            self.player.cancel_preload();
            return;
        };
        if self.preloaded_id == t.id && self.player.snapshot().next_id == t.id {
            self.preloaded_idx = idx; self.preloaded_radio = is_radio;
            return;
        }
        self.preloaded_id = t.id.clone();
        self.preloaded_idx = idx;
        self.preloaded_radio = is_radio;
        let req = self.req_for(&t);
        self.player.preload_next(req);
        self.fetch_sponsor(&t.id);
    }
    fn queue_changed(&mut self) {
        self.shuffle_next = None;
        self.persist_queue();
        self.refresh_preload();
    }
    fn play_at(&mut self, queue: Vec<Track>, idx: usize) {
        self.play_at_ctx(queue, idx, "");
    }
    fn play_at_ctx(&mut self, queue: Vec<Track>, idx: usize, context: &str) {
        if idx >= queue.len() { return; }
        let t = queue[idx].clone();
        self.q_user = vec![false; queue.len()];
        self.queue = queue;
        self.qidx = idx;
        if !context.is_empty() { self.q_context = context.to_string(); }
        self.shuffle_next = None;
        self.start_track(t, 0.0);
    }
    fn play_track_ctx(&mut self, t: Track, ctx: Vec<Track>) {
        let idx = ctx.iter().position(|x| x.id == t.id).unwrap_or(0);
        let q = if ctx.is_empty() { vec![t] } else { ctx };
        self.play_at(q, idx);
    }
    fn start_track(&mut self, t: Track, start_pos: f64) {
        self.click_at = Some((t.id.clone(), std::time::Instant::now()));
        // episode podcast: lanjut dari posisi terakhir
        let start_pos = if start_pos <= 0.0 && t.id.starts_with("pod:") {
            let saved = self.store.podcast_positions.get(&t.id).copied().unwrap_or(0.0);
            if saved > 10.0 && (t.dur <= 0.0 || saved < t.dur - 15.0) { saved } else { 0.0 }
        } else { start_pos };
        // segmen SponsorBlock lagu lama tidak boleh mengenai lagu baru
        self.player.clear_segments();
        self.manual_play_id = t.id.clone();
        self.player_started = true;
        self.restore_pos = 0.0;
        let req = self.req_for(&t).at(start_pos);
        self.player.play(req);
        self.on_track_started(t, true);
    }
    /// UI/state untuk lagu yang mulai bunyi (manual maupun crossfade otomatis).
    fn on_track_started(&mut self, t: Track, record: bool) {
        self.flush_listen();
        self.current = Some(t.clone());
        self.loading_track = true;
        self.load_error.clear();
        self.lyrics.clear();
        self.lyrics_plain.clear();
        self.lyrics_source.clear();
        self.lyrics_candidates.clear();
        self.lyrics_selected = None;
        self.lyrics_candidates_open = false;
        self.lyrics_applied_offset = 0.0;
        self.lyrics_browse_refetched_for.clear();
        self.ended_handled_for.clear();
        self.track_change_at = std::time::Instant::now();
        if record {
            self.store.record_history(&t);
            self.store.save();
        }
        // segmen SponsorBlock yang sudah ter-fetch saat preload
        if let Some((id, segs)) = self.pending_segments.clone() {
            if id == t.id && self.store.sponsorblock {
                self.player.set_segments(segs);
                self.pending_segments = None;
            }
        }
        self.lyrics_translated.clear();
        self.lyrics_roman.clear();
        if t.id.starts_with("localfile:") || t.id.starts_with("pod:") {
            self.radio.clear();
            self.related.clear();
        } else {
            self.fetch_sponsor(&t.id);
            let id = t.id.clone();
            self.api(format!("/api/next?videoId={}", enc(&t.id)), move |v| Msg::Next(id, v));
            self.fetch_lyrics(&t, false);
        }
        if self.store.notifications && self.shot.is_none() {
            notify_windows(&format!("AdiPlay — {}", t.title), &t.artist);
        }
        self.integ_on_track_started(&t);
        self.persist_queue();
        self.refresh_preload();
    }
    fn flush_listen(&mut self) {
        if self.listen_pending >= 1.0 {
            if let Some(cur) = self.current.clone() {
                self.store.add_listen_secs(&cur, self.listen_pending);
            }
            self.listen_pending = 0.0;
        }
    }
    fn toggle_play(&mut self) {
        let Some(cur) = self.current.clone() else { return; };
        if !self.player_started {
            let pos = self.restore_pos;
            self.start_track(cur, pos);
            return;
        }
        let st = self.player.snapshot();
        if st.playing { self.player.pause(); } else { self.player.resume(); }
    }
    fn next_track(&mut self, auto: bool) {
        if self.queue.is_empty() && self.current.is_none() { return; }
        if auto && self.store.repeat == 2 {
            self.player.seek(0.0);
            self.player.resume();
            self.ended_handled_for.clear();
            return;
        }
        if let Some(idx) = self.next_index() {
            let t = self.queue[idx].clone();
            // manual Next saat bunyi: crossfade halus ke lagu itu
            let st = self.player.snapshot();
            if !auto && st.playing && self.store.crossfade_secs > 0 && self.current.is_some() {
                self.pending_transition_idx = Some(idx);
                self.shuffle_next = None;
                let req = self.req_for(&t);
                self.player.crossfade_to(req, self.store.crossfade_secs as f32);
                self.toast(format!("Berikutnya: {}", t.title));
                return;
            }
            let q = self.queue.clone();
            let flags = self.q_user.clone();
            self.play_at(q, idx);
            self.q_user = flags;
            self.persist_queue();
            return;
        }
        if self.store.autoplay && !self.radio.is_empty() {
            let cur = self.current.clone().map(|c| c.id).unwrap_or_default();
            let radio: Vec<Track> = self.radio.iter().filter(|t| t.id != cur).cloned().collect();
            if !radio.is_empty() {
                self.toast("Autoplay radio: lagu setipe");
                self.play_at_ctx(radio, 0, "Autoplay radio");
                return;
            }
        }
        self.player.pause();
        if auto { self.toast("Antrean habis"); }
    }
    fn prev_track(&mut self) {
        let st = self.player.snapshot();
        if st.pos > 3.0 || self.qidx == 0 {
            self.player.seek(0.0);
            return;
        }
        let q = self.queue.clone();
        let flags = self.q_user.clone();
        self.play_at(q, self.qidx - 1);
        self.q_user = flags;
        self.persist_queue();
    }
    // ---------- antrean user ----------
    fn play_next(&mut self, t: Track) {
        if self.current.is_none() { self.play_at(vec![t], 0); return; }
        let at = (self.qidx + 1).min(self.queue.len());
        self.queue.insert(at, t.clone());
        self.q_user.insert(at, true);
        self.toast(format!("Diputar berikutnya: {}", t.title));
        self.queue_changed();
    }
    fn add_queue(&mut self, t: Track) {
        if self.current.is_none() { self.play_at(vec![t], 0); return; }
        // masuk blok "Antrean kamu" setelah lagu user yang sudah ada,
        // sebelum sisa konteks (prioritas user, sama seperti v2.9.9)
        let mut at = self.qidx + 1;
        while at < self.queue.len() && self.q_user.get(at).copied().unwrap_or(false) { at += 1; }
        self.queue.insert(at, t);
        self.q_user.insert(at, true);
        self.toast("Ditambahkan ke antrean");
        self.queue_changed();
    }
    fn queue_remove(&mut self, idx: usize) {
        if idx >= self.queue.len() || idx == self.qidx { return; }
        let t = self.queue.remove(idx);
        if idx < self.q_user.len() { self.q_user.remove(idx); }
        if idx < self.qidx { self.qidx -= 1; }
        self.toast(format!("Dihapus dari antrean: {}", t.title));
        self.queue_changed();
    }
    fn queue_move(&mut self, from: usize, to: usize) {
        if from >= self.queue.len() || to >= self.queue.len() || from == to { return; }
        let t = self.queue.remove(from);
        let f = if from < self.q_user.len() { self.q_user.remove(from) } else { false };
        self.queue.insert(to, t);
        self.q_user.insert(to, f);
        if self.qidx == from { self.qidx = to; }
        else if from < self.qidx && to >= self.qidx { self.qidx -= 1; }
        else if from > self.qidx && to <= self.qidx { self.qidx += 1; }
        self.queue_changed();
    }
    fn queue_clear(&mut self) {
        let cur = self.current.clone();
        self.queue = cur.into_iter().collect();
        self.q_user = vec![false; self.queue.len()];
        self.qidx = 0;
        self.toast("Antrean dibersihkan");
        self.queue_changed();
    }
    fn toggle_fav_pop(&mut self, t: &Track) {
        let on = self.store.toggle_fav(t);
        self.store.save();
        self.heart_pop = Some((t.id.clone(), std::time::Instant::now()));
        self.toast(if on { "Ditambahkan ke Favorit" } else { "Dihapus dari Favorit" });
    }
    fn set_volume(&mut self, v: f32) {
        self.store.volume = v.clamp(0.0, 1.0);
        if self.store.volume > 0.01 { self.store.muted = false; }
        self.apply_player_settings();
        self.store.save();
    }
    fn toggle_mute(&mut self) {
        self.store.muted = !self.store.muted;
        self.apply_player_settings();
        self.store.save();
        self.toast(if self.store.muted { "Suara dimatikan" } else { "Suara dinyalakan" });
    }
    fn switch_quality_now(&mut self) {
        if let (Some(cur), true) = (self.current.clone(), self.player_started) {
            let req = self.req_for(&cur);
            self.player.switch_quality(req);
            self.preloaded_id.clear();
            self.refresh_preload();
        }
    }
    fn download(&mut self, t: Track) {
        if self.download_tracks.contains_key(&t.id) {
            self.toast("Lagu ini sedang diunduh");
            return;
        }
        self.toast(format!("Mengunduh {}…", t.title));
        self.pending_download = Some(t.clone());
        self.download_tracks.insert(t.id.clone(), t.clone());
        self.store.set_download_progress(&t.id, 0, 0);
        self.store.save();
        let tx = self.tx.clone();
        let (port, low) = (self.port, self.effective_low());
        std::thread::spawn(move || {
            let dir = store::data_dir().join("downloads");
            let _ = std::fs::create_dir_all(&dir);
            let safe: String = format!("{} - {}", t.artist, t.title).chars()
                .map(|c| if "/\\:*?\"<>|".contains(c) { '_' } else { c }).collect();
            let path = dir.join(format!("{}.m4a", safe.trim()));
            let prog = (tx.clone(), t.id.clone());
            let res = (|| -> Result<(String, u64), String> {
                let b = fetch_stream_bytes_progress(port, &t.id, &t.title, &t.artist, low, Some(&prog))?;
                std::fs::write(&path, &b).map_err(|e| e.to_string())?;
                Ok((path.to_string_lossy().to_string(), b.len() as u64))
            })();
            let _ = tx.send(Msg::Download(t.id.clone(), res));
        });
    }
    /// 10. Dialog bagikan kartu gambar.
    fn share_open(&mut self, t: Track, lines: Vec<String>) {
        self.share_state = Some(ShareState { track: t.clone(), lines: lines.clone(),
            path: String::new(), status: "Membuat kartu…".into(), ready: false });
        let tx = self.tx.clone();
        let cover = self.thumb_bytes.get(&t.thumb).cloned();
        std::thread::spawn(move || {
            let cover = cover.or_else(|| {
                if t.thumb.is_empty() { None } else {
                    reqwest::blocking::Client::builder()
                        .timeout(std::time::Duration::from_secs(15)).build().ok()
                        .and_then(|c| c.get(&t.thumb).send().ok())
                        .and_then(|r| r.bytes().ok()).map(|b| b.to_vec())
                }
            });
            let card = sharecard::ShareCard::new(&t.title, &t.artist, cover).with_lines(lines);
            let res = sharecard::save_card(&card).and_then(|path| {
                let bytes = std::fs::read(&path).map_err(|e| e.to_string())?;
                Ok((path.to_string_lossy().to_string(), bytes))
            });
            let _ = tx.send(Msg::ShareReady(t.id.clone(), res));
        });
    }
    fn share(&mut self, _ctx: &egui::Context, t: &Track) {
        self.share_open(t.clone(), vec![]);
    }
}

// ---------- gambar / ikon vektor ----------
fn rrect(p: &egui::Painter, r: Rect, rad: f32, fill: Color32) {
    p.rect_filled(r, egui::CornerRadius::same(rad as u8), fill);
}
fn rrect_stroke(p: &egui::Painter, r: Rect, rad: f32, stroke: Stroke) {
    p.rect_stroke(r, egui::CornerRadius::same(rad as u8), stroke, egui::StrokeKind::Inside);
}
fn grad(p: &egui::Painter, r: Rect, rad: f32, top: Color32, bot: Color32) {
    // gradien radial halus dari tengah-atas (warna cover) ke dasar panel
    rrect(p, r, rad, bot);
    let inset = r.shrink(1.0);
    let (nx, ny) = (14usize, 10usize);
    let mut mesh = egui::Mesh::default();
    for j in 0..=ny {
        for i in 0..=nx {
            let fx = i as f32 / nx as f32;
            let fy = j as f32 / ny as f32;
            let dx = (fx - 0.5) * 1.25;
            let d = ((dx * dx + fy * fy * 1.35).sqrt()).clamp(0.0, 1.0);
            let t = (d * d * (3.0 - 2.0 * d)).clamp(0.0, 1.0);
            mesh.colored_vertex(
                Pos2::new(inset.left() + fx * inset.width(), inset.top() + fy * inset.height()),
                mix(top, bot, t));
        }
    }
    for j in 0..ny {
        for i in 0..nx {
            let a = (j * (nx + 1) + i) as u32;
            let b = a + 1;
            let c = a + (nx + 1) as u32;
            mesh.add_triangle(a, b, c);
            mesh.add_triangle(b, c + 1, c);
        }
    }
    p.add(egui::Shape::mesh(mesh));
}
fn grad_v(p: &egui::Painter, r: Rect, rad: f32, top: Color32, bot: Color32) {
    rrect(p, r, rad, bot);
    let inset = r.shrink(1.0);
    let ny = 24usize;
    let mut mesh = egui::Mesh::default();
    for j in 0..=ny {
        let fy = j as f32 / ny as f32;
        let col = mix(top, bot, fy * fy * (3.0 - 2.0 * fy));
        // inset mengikuti lengkung sudut supaya mesh tidak kotak
        let dy = (fy * inset.height()).min((1.0 - fy) * inset.height());
        let corner = if dy < rad {
            rad - (rad * rad - (rad - dy) * (rad - dy)).max(0.0).sqrt()
        } else { 0.0 };
        mesh.colored_vertex(Pos2::new(inset.left() + corner, inset.top() + fy * inset.height()), col);
        mesh.colored_vertex(Pos2::new(inset.right() - corner, inset.top() + fy * inset.height()), col);
    }
    for j in 0..ny {
        let a = (j * 2) as u32;
        mesh.add_triangle(a, a + 1, a + 2);
        mesh.add_triangle(a + 1, a + 3, a + 2);
    }
    p.add(egui::Shape::mesh(mesh));
}
fn mix(a: Color32, b: Color32, t: f32) -> Color32 {
    let l = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t) as u8;
    Color32::from_rgba_unmultiplied(l(a.r(), b.r()), l(a.g(), b.g()), l(a.b(), b.b()), l(a.a(), b.a()))
}
fn darken(c: Color32, t: f32) -> Color32 { mix(c, Color32::BLACK, t) }

fn text_w(p: &egui::Painter, s: &str, f: FontId) -> f32 {
    p.layout_no_wrap(s.to_string(), f, Color32::WHITE).size().x
}
fn draw_text(p: &egui::Painter, pos: Pos2, s: &str, f: FontId, col: Color32) {
    p.text(pos, egui::Align2::LEFT_TOP, s, f, col);
}
fn trunc(p: &egui::Painter, s: &str, f: FontId, max_w: f32) -> String {
    if text_w(p, s, f.clone()) <= max_w { return s.to_string(); }
    let mut out = String::new();
    for ch in s.chars() {
        if text_w(p, &format!("{}…", out), f.clone()) > max_w { break; }
        out.push(ch);
    }
    format!("{}…", out.trim_end())
}
fn wrap2(p: &egui::Painter, s: &str, f: FontId, max_w: f32) -> Vec<String> {
    let mut lines = Vec::new();
    let mut cur = String::new();
    for w in s.split_whitespace() {
        let cand = if cur.is_empty() { w.to_string() } else { format!("{} {}", cur, w) };
        if text_w(p, &cand, f.clone()) > max_w && !cur.is_empty() {
            lines.push(cur);
            cur = w.to_string();
            if lines.len() == 2 { break; }
        } else { cur = cand; }
    }
    if lines.len() < 2 && !cur.is_empty() { lines.push(cur); }
    if lines.len() == 2 { lines[1] = trunc(p, &lines[1].clone(), f, max_w); }
    lines
}

/// Bungkus teks multi-paragraf (catatan rilis/status panjang) per baris,
/// baris kosong dipertahankan. Beda dengan wrap2 yang memotong 2 baris.
fn wrap_lines(p: &egui::Painter, s: &str, f: FontId, max_w: f32) -> Vec<String> {
    let mut lines = Vec::new();
    for para in s.lines() {
        if para.trim().is_empty() { lines.push(String::new()); continue; }
        let mut cur = String::new();
        for w in para.split_whitespace() {
            let cand = if cur.is_empty() { w.to_string() } else { format!("{} {}", cur, w) };
            if text_w(p, &cand, f.clone()) > max_w && !cur.is_empty() {
                lines.push(cur);
                cur = trunc(p, w, f.clone(), max_w);
            } else { cur = cand; }
        }
        if !cur.is_empty() { lines.push(cur); }
    }
    if lines.is_empty() { lines.push(String::new()); }
    lines
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Ic { Home, Search, Chart, Queue, Library, Heart, HeartFill, Play, Pause, Prev, Next,
    Shuffle, Repeat, Plus, Dots, Download, Share, Mic, Expand, Clock, ChevD, ChevL, ChevR,
    Sun, Moon, Vol, Radio, X, Note, Pip, Check, Gear, Pin, Trash, Edit, Up, Down, Drag,
    Bookmark, Stats, Grid, List, Mute }

fn icon_file(kind: Ic) -> &'static [u8] {
    match kind {
        Ic::Home => include_bytes!("../assets/icons/home.png"),
        Ic::Search => include_bytes!("../assets/icons/search.png"),
        Ic::Chart => include_bytes!("../assets/icons/chart.png"),
        Ic::Queue => include_bytes!("../assets/icons/queue.png"),
        Ic::Library => include_bytes!("../assets/icons/library.png"),
        Ic::Heart => include_bytes!("../assets/icons/heart-o.png"),
        Ic::HeartFill => include_bytes!("../assets/icons/heart-f.png"),
        Ic::Play => include_bytes!("../assets/icons/play.png"),
        Ic::Pause => include_bytes!("../assets/icons/pause.png"),
        Ic::Prev => include_bytes!("../assets/icons/prev.png"),
        Ic::Next => include_bytes!("../assets/icons/next.png"),
        Ic::Shuffle => include_bytes!("../assets/icons/shuffle.png"),
        Ic::Repeat => include_bytes!("../assets/icons/repeat.png"),
        Ic::Plus => include_bytes!("../assets/icons/plus.png"),
        Ic::Dots => include_bytes!("../assets/icons/more.png"),
        Ic::Download => include_bytes!("../assets/icons/download.png"),
        Ic::Share => include_bytes!("../assets/icons/share.png"),
        Ic::Mic => include_bytes!("../assets/icons/mic.png"),
        Ic::Expand => include_bytes!("../assets/icons/expand.png"),
        Ic::Clock => include_bytes!("../assets/icons/clock.png"),
        Ic::ChevD | Ic::Down => include_bytes!("../assets/icons/chev-down.png"),
        Ic::ChevL => include_bytes!("../assets/icons/back.png"),
        Ic::ChevR => include_bytes!("../assets/icons/fwd.png"),
        Ic::Sun => include_bytes!("../assets/icons/sun.png"),
        Ic::Moon => include_bytes!("../assets/icons/moon.png"),
        Ic::Vol => include_bytes!("../assets/icons/volume.png"),
        Ic::Radio => include_bytes!("../assets/icons/radio.png"),
        Ic::X => include_bytes!("../assets/icons/x.png"),
        Ic::Note => include_bytes!("../assets/icons/note.png"),
        Ic::Pip => include_bytes!("../assets/icons/pip.png"),
        Ic::Check => include_bytes!("../assets/icons/check.png"),
        Ic::Gear => include_bytes!("../assets/icons/gear.png"),
        Ic::Pin => include_bytes!("../assets/icons/pin.png"),
        Ic::Trash => include_bytes!("../assets/icons/trash.png"),
        Ic::Edit => include_bytes!("../assets/icons/edit.png"),
        Ic::Up => include_bytes!("../assets/icons/chev-up.png"),
        Ic::Drag => include_bytes!("../assets/icons/drag.png"),
        Ic::Bookmark => include_bytes!("../assets/icons/save.png"),
        Ic::Stats => include_bytes!("../assets/icons/stats.png"),
        Ic::Grid => include_bytes!("../assets/icons/grid.png"),
        Ic::List => include_bytes!("../assets/icons/list.png"),
        Ic::Mute => include_bytes!("../assets/icons/volume-mute.png"),
    }
}
thread_local! {
    static ICON_TEX: std::cell::RefCell<std::collections::HashMap<Ic, egui::TextureId>> =
        std::cell::RefCell::new(std::collections::HashMap::new());
}
fn ensure_icons(ctx: &egui::Context) {
    ICON_TEX.with(|m| {
        if !m.borrow().is_empty() { return; }
        let kinds = [Ic::Home,Ic::Search,Ic::Chart,Ic::Queue,Ic::Library,Ic::Heart,Ic::HeartFill,
            Ic::Play,Ic::Pause,Ic::Prev,Ic::Next,Ic::Shuffle,Ic::Repeat,Ic::Plus,Ic::Dots,
            Ic::Download,Ic::Share,Ic::Mic,Ic::Expand,Ic::Clock,Ic::ChevD,Ic::ChevL,Ic::ChevR,
            Ic::Sun,Ic::Moon,Ic::Vol,Ic::Radio,Ic::X,Ic::Note,Ic::Pip,Ic::Check,Ic::Gear,
            Ic::Pin,Ic::Trash,Ic::Edit,Ic::Up,Ic::Down,Ic::Drag,Ic::Bookmark,Ic::Stats,
            Ic::Grid,Ic::List,Ic::Mute];
        for kind in kinds {
            if let Ok(img) = image::load_from_memory(icon_file(kind)) {
                let rgba = img.to_rgba8();
                let ci = egui::ColorImage::from_rgba_unmultiplied(
                    [rgba.width() as usize, rgba.height() as usize], rgba.as_raw());
                let tex = ctx.load_texture(format!("icon-{:?}", kind as u8), ci,
                    egui::TextureOptions::LINEAR);
                m.borrow_mut().insert(kind, tex.id());
                std::mem::forget(tex);
            }
        }
    });
}
fn icon(p: &egui::Painter, kind: Ic, c: Pos2, s: f32, col: Color32) {
    let tex = ICON_TEX.with(|m| m.borrow().get(&kind).copied());
    if let Some(id) = tex {
        p.image(id, Rect::from_center_size(c, Vec2::splat(s)),
            Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)), col);
        return;
    }
    let u = s / 24.0;
    let pt = |x: f32, y: f32| Pos2::new(c.x + (x - 12.0) * u, c.y + (y - 12.0) * u);
    let st = Stroke::new((1.75 * u).max(1.15), col);
    match kind {
        Ic::Play => { p.add(egui::Shape::convex_polygon(
            vec![pt(8.0, 5.0), pt(19.0, 12.0), pt(8.0, 19.0)], col, Stroke::NONE)); }
        Ic::Pause => {
            rrect(p, Rect::from_two_pos(pt(6.5, 5.0), pt(10.0, 19.0)), 1.0, col);
            rrect(p, Rect::from_two_pos(pt(14.0, 5.0), pt(17.5, 19.0)), 1.0, col);
        }
        Ic::Prev => {
            rrect(p, Rect::from_two_pos(pt(5.5, 5.0), pt(8.0, 19.0)), 1.0, col);
            p.add(egui::Shape::convex_polygon(vec![pt(19.0, 5.5), pt(9.5, 12.0), pt(19.0, 18.5)], col, Stroke::NONE));
        }
        Ic::Next => {
            rrect(p, Rect::from_two_pos(pt(16.0, 5.0), pt(18.5, 19.0)), 1.0, col);
            p.add(egui::Shape::convex_polygon(vec![pt(5.0, 5.5), pt(14.5, 12.0), pt(5.0, 18.5)], col, Stroke::NONE));
        }
        Ic::Home => {
            p.add(egui::Shape::convex_polygon(vec![pt(12.0, 3.5), pt(21.0, 11.0), pt(18.5, 11.0),
                pt(18.5, 20.5), pt(14.5, 20.5), pt(14.5, 14.5), pt(9.5, 14.5), pt(9.5, 20.5),
                pt(5.5, 20.5), pt(5.5, 11.0), pt(3.0, 11.0)], col, Stroke::NONE));
        }
        Ic::Search => {
            p.circle_stroke(pt(10.5, 10.5), 6.5 * u, Stroke::new(2.2 * u, col));
            p.line_segment([pt(15.5, 15.5), pt(21.0, 21.0)], Stroke::new(2.2 * u, col));
        }
        Ic::Chart => {
            for (x, h) in [(4.0, 10.0), (10.0, 16.0), (16.0, 7.0)] {
                rrect(p, Rect::from_two_pos(pt(x, 21.0 - h), pt(x + 3.6, 21.0)), 1.0, col);
            }
        }
        Ic::Queue => {
            for y in [6.0, 11.0, 16.0] { p.line_segment([pt(3.0, y), pt(14.0, y)], st); }
            p.add(egui::Shape::convex_polygon(vec![pt(16.0, 13.0), pt(22.0, 16.5), pt(16.0, 20.0)], col, Stroke::NONE));
        }
        Ic::Library => {
            for x in [4.5, 9.0] { p.line_segment([pt(x, 3.0), pt(x, 21.0)], Stroke::new(2.4 * u, col)); }
            p.line_segment([pt(14.0, 4.0), pt(19.5, 20.0)], Stroke::new(2.4 * u, col));
        }
        Ic::Heart | Ic::HeartFill => {
            let mut pts = Vec::new();
            for i in 0..=40 {
                let t = i as f32 / 40.0 * std::f32::consts::TAU;
                let x = 16.0 * t.sin().powi(3);
                let y = 13.0 * t.cos() - 5.0 * (2.0 * t).cos() - 2.0 * (3.0 * t).cos() - (4.0 * t).cos();
                pts.push(pt(12.0 + x * 0.55, 12.5 - y * 0.55));
            }
            if kind == Ic::HeartFill {
                p.add(egui::Shape::convex_polygon(pts, col, Stroke::NONE));
            } else {
                p.add(egui::Shape::closed_line(pts, Stroke::new(1.8 * u, col)));
            }
        }
        Ic::Shuffle => {
            for (y1, y2) in [(6.0, 18.0), (18.0, 6.0)] {
                let pts: Vec<Pos2> = (0..=16).map(|i| {
                    let t = i as f32 / 16.0;
                    let x = 3.0 + t * 15.0;
                    let y = y1 + (y2 - y1) * (t * t * (3.0 - 2.0 * t));
                    pt(x, y)
                }).collect();
                p.add(egui::Shape::line(pts, st));
                p.add(egui::Shape::convex_polygon(
                    vec![pt(18.0, y2 - 2.6), pt(21.5, y2), pt(18.0, y2 + 2.6)], col, Stroke::NONE));
            }
        }
        Ic::Repeat => {
            p.add(egui::Shape::line(vec![pt(17.0, 6.0), pt(7.0, 6.0), pt(5.0, 8.0), pt(5.0, 13.0)], st));
            p.add(egui::Shape::line(vec![pt(7.0, 18.0), pt(17.0, 18.0), pt(19.0, 16.0), pt(19.0, 11.0)], st));
            p.add(egui::Shape::convex_polygon(vec![pt(16.0, 3.2), pt(20.5, 6.0), pt(16.0, 8.8)], col, Stroke::NONE));
            p.add(egui::Shape::convex_polygon(vec![pt(8.0, 15.2), pt(3.5, 18.0), pt(8.0, 20.8)], col, Stroke::NONE));
        }
        Ic::Plus => {
            p.line_segment([pt(12.0, 5.0), pt(12.0, 19.0)], Stroke::new(2.2 * u, col));
            p.line_segment([pt(5.0, 12.0), pt(19.0, 12.0)], Stroke::new(2.2 * u, col));
        }
        Ic::Dots => { for y in [5.5, 12.0, 18.5] { p.circle_filled(pt(12.0, y), 1.9 * u, col); } }
        Ic::Download => {
            p.line_segment([pt(12.0, 4.0), pt(12.0, 15.0)], Stroke::new(2.2 * u, col));
            p.add(egui::Shape::line(vec![pt(6.5, 10.5), pt(12.0, 16.0), pt(17.5, 10.5)], Stroke::new(2.2 * u, col)));
            p.line_segment([pt(5.0, 20.0), pt(19.0, 20.0)], Stroke::new(2.2 * u, col));
        }
        Ic::Share => {
            p.add(egui::Shape::line(vec![pt(14.0, 4.0), pt(20.0, 4.0), pt(20.0, 10.0)], st));
            p.line_segment([pt(19.5, 4.5), pt(11.0, 13.0)], st);
            p.add(egui::Shape::line(vec![pt(10.0, 6.0), pt(5.0, 6.0), pt(5.0, 19.0), pt(18.0, 19.0), pt(18.0, 14.0)], st));
        }
        Ic::Mic => {
            rrect(p, Rect::from_two_pos(pt(9.0, 3.0), pt(15.0, 14.0)), 3.0 * u, col);
            p.add(egui::Shape::line(vec![pt(5.5, 11.0), pt(5.5, 13.0), pt(8.0, 17.5), pt(12.0, 18.5),
                pt(16.0, 17.5), pt(18.5, 13.0), pt(18.5, 11.0)], st));
            p.line_segment([pt(12.0, 18.5), pt(12.0, 21.5)], st);
        }
        Ic::Expand => {
            for (x, y, dx, dy) in [(4.0, 4.0, 1.0, 1.0), (20.0, 4.0, -1.0, 1.0), (4.0, 20.0, 1.0, -1.0), (20.0, 20.0, -1.0, -1.0)] {
                p.add(egui::Shape::line(vec![pt(x + dx * 6.0, y), pt(x, y), pt(x, y + dy * 6.0)], st));
            }
        }
        Ic::Clock => {
            p.circle_stroke(pt(12.0, 12.0), 8.5 * u, st);
            p.add(egui::Shape::line(vec![pt(12.0, 7.0), pt(12.0, 12.0), pt(16.0, 14.5)], st));
        }
        Ic::ChevD => { p.add(egui::Shape::line(vec![pt(6.0, 9.0), pt(12.0, 15.0), pt(18.0, 9.0)], Stroke::new(2.2 * u, col))); }
        Ic::ChevL => { p.add(egui::Shape::line(vec![pt(15.0, 5.0), pt(8.0, 12.0), pt(15.0, 19.0)], Stroke::new(2.2 * u, col))); }
        Ic::ChevR => { p.add(egui::Shape::line(vec![pt(9.0, 5.0), pt(16.0, 12.0), pt(9.0, 19.0)], Stroke::new(2.2 * u, col))); }
        Ic::Sun => {
            p.circle_stroke(pt(12.0, 12.0), 4.2 * u, st);
            for i in 0..8 {
                let a = i as f32 * std::f32::consts::TAU / 8.0;
                p.line_segment([pt(12.0 + a.cos() * 7.0, 12.0 + a.sin() * 7.0),
                    pt(12.0 + a.cos() * 9.5, 12.0 + a.sin() * 9.5)], st);
            }
        }
        Ic::Moon => {
            p.add(egui::Shape::line((0..=20).map(|i| {
                let a = -1.1 + i as f32 / 20.0 * 4.4;
                pt(12.0 + a.cos() * 8.5, 12.0 + a.sin() * 8.5)
            }).collect(), st));
            p.add(egui::Shape::line((0..=20).map(|i| {
                let a = -1.1 + i as f32 / 20.0 * 4.4;
                pt(15.5 + a.cos() * 7.0, 10.0 + a.sin() * 7.0)
            }).collect(), st));
        }
        Ic::Vol => {
            p.add(egui::Shape::convex_polygon(vec![pt(4.0, 9.5), pt(8.0, 9.5), pt(14.0, 4.5),
                pt(14.0, 19.5), pt(8.0, 14.5), pt(4.0, 14.5)], col, Stroke::NONE));
            p.add(egui::Shape::line((0..=12).map(|i| {
                let a = -0.9 + i as f32 / 12.0 * 1.8;
                pt(15.0 + a.cos() * 4.5, 12.0 + a.sin() * 4.5)
            }).collect(), st));
        }
        Ic::Radio => {
            p.circle_filled(pt(12.0, 12.0), 2.0 * u, col);
            for r in [5.5, 9.0] {
                for sgn in [-1.0f32, 1.0] {
                    p.add(egui::Shape::line((0..=12).map(|i| {
                        let a = -0.8 + i as f32 / 12.0 * 1.6;
                        pt(12.0 + sgn * a.cos() * r, 12.0 + a.sin() * r)
                    }).collect(), st));
                }
            }
        }
        Ic::X => {
            p.line_segment([pt(6.0, 6.0), pt(18.0, 18.0)], Stroke::new(2.2 * u, col));
            p.line_segment([pt(18.0, 6.0), pt(6.0, 18.0)], Stroke::new(2.2 * u, col));
        }
        Ic::Note => {
            p.circle_filled(pt(8.0, 18.0), 3.4 * u, col);
            p.line_segment([pt(11.2, 18.0), pt(11.2, 5.0)], Stroke::new(2.2 * u, col));
            p.add(egui::Shape::convex_polygon(vec![pt(11.2, 5.0), pt(19.0, 7.0), pt(19.0, 11.0), pt(11.2, 9.0)], col, Stroke::NONE));
        }
        Ic::Pip => {
            rrect_stroke(p, Rect::from_two_pos(pt(3.5, 5.0), pt(20.5, 19.0)), 2.0, st);
            rrect(p, Rect::from_two_pos(pt(12.0, 11.5), pt(18.0, 16.5)), 1.0, col);
        }
        Ic::Check => { p.add(egui::Shape::line(vec![pt(4.5, 12.5), pt(9.5, 17.5), pt(19.5, 6.5)], Stroke::new(2.4 * u, col))); }
        Ic::Gear => {
            p.circle_stroke(c, 3.4 * u, Stroke::new(2.0 * u, col));
            for i in 0..8 {
                let a = i as f32 * std::f32::consts::TAU / 8.0;
                p.line_segment([pt(12.0 + a.cos() * 6.2, 12.0 + a.sin() * 6.2),
                    pt(12.0 + a.cos() * 9.2, 12.0 + a.sin() * 9.2)], Stroke::new(2.4 * u, col));
            }
        }
        Ic::Pin => {
            p.add(egui::Shape::line(vec![pt(9.0, 4.0), pt(15.0, 4.0), pt(14.0, 10.0),
                pt(18.0, 14.0), pt(6.0, 14.0), pt(10.0, 10.0), pt(9.0, 4.0)], st));
            p.line_segment([pt(12.0, 14.0), pt(12.0, 21.0)], st);
        }
        Ic::Trash => {
            p.add(egui::Shape::line(vec![pt(5.0, 7.0), pt(19.0, 7.0)], Stroke::new(2.2 * u, col)));
            p.add(egui::Shape::line(vec![pt(7.0, 7.0), pt(8.0, 20.0), pt(16.0, 20.0), pt(17.0, 7.0)], st));
            p.add(egui::Shape::line(vec![pt(9.5, 7.0), pt(9.5, 4.0), pt(14.5, 4.0), pt(14.5, 7.0)], st));
            for x in [10.5, 13.5] { p.line_segment([pt(x, 10.5), pt(x, 16.5)], st); }
        }
        Ic::Edit => {
            p.add(egui::Shape::line(vec![pt(4.0, 20.0), pt(5.0, 15.5), pt(16.5, 4.0),
                pt(20.0, 7.5), pt(8.5, 19.0), pt(4.0, 20.0)], st));
        }
        Ic::Up => { p.add(egui::Shape::line(vec![pt(6.0, 15.0), pt(12.0, 9.0), pt(18.0, 15.0)], Stroke::new(2.2 * u, col))); }
        Ic::Down => { p.add(egui::Shape::line(vec![pt(6.0, 9.0), pt(12.0, 15.0), pt(18.0, 9.0)], Stroke::new(2.2 * u, col))); }
        Ic::Drag => {
            for x in [9.0, 15.0] { for y in [6.0, 12.0, 18.0] { p.circle_filled(pt(x, y), 1.7 * u, col); } }
        }
        Ic::Bookmark => {
            p.add(egui::Shape::line(vec![pt(7.0, 4.0), pt(17.0, 4.0), pt(17.0, 20.0),
                pt(12.0, 15.5), pt(7.0, 20.0), pt(7.0, 4.0)], st));
        }
        Ic::Stats => {
            p.add(egui::Shape::line(vec![pt(4.0, 20.0), pt(20.0, 20.0)], st));
            for (x, h) in [(6.5, 7.0), (11.0, 12.0), (15.5, 16.0)] {
                rrect(p, Rect::from_two_pos(pt(x, 20.0 - h), pt(x + 3.0, 20.0)), 1.0, col);
            }
        }
        Ic::Grid => {
            for x in [4.5, 13.5] { for y in [4.5, 13.5] {
                rrect_stroke(p, Rect::from_two_pos(pt(x, y), pt(x + 6.0, y + 6.0)), 1.5, st);
            } }
        }
        Ic::List => {
            for y in [6.0, 12.0, 18.0] {
                p.circle_filled(pt(5.0, y), 1.6 * u, col);
                p.line_segment([pt(9.0, y), pt(20.0, y)], st);
            }
        }
        Ic::Mute => {
            p.add(egui::Shape::convex_polygon(vec![pt(4.0, 9.5), pt(8.0, 9.5), pt(14.0, 4.5),
                pt(14.0, 19.5), pt(8.0, 14.5), pt(4.0, 14.5)], col, Stroke::NONE));
            p.line_segment([pt(16.5, 9.5), pt(21.0, 14.5)], Stroke::new(2.0 * u, col));
            p.line_segment([pt(21.0, 9.5), pt(16.5, 14.5)], Stroke::new(2.0 * u, col));
        }
    }
}

impl App {
    fn handle_msgs(&mut self, ctx: &egui::Context) {
        while let Ok(m) = self.rx.try_recv() {
            // v3.2.3: tangkap album/versi/lyricsBrowseId dari respons
            // API mana pun sebelum isinya dipakai halaman.
            match &m {
                Msg::Home(v) | Msg::HomeFill(v) | Msg::Charts(v)
                | Msg::ChartsFill(v) | Msg::Search(_, _, v)
                | Msg::Next(_, v) | Msg::Related(v) | Msg::Artist(_, v)
                | Msg::Browse(_, v) => self.note_track_metas(v),
                _ => {}
            }
            match m {
                Msg::Home(v) => {
                    self.home_entities = entity_sections_of(&v);
                    self.home = sections_of(&v);
                    self.home_loading = false;
                    if self.home_songs().len() < 12 {
                        if let Some(b) = first_playlist_browse(&v) {
                            self.api(format!("/api/browse?id={}", enc(&b)), Msg::HomeFill);
                        }
                    }
                    // screenshot browse: buka entitas pertama yang bisa dibuka
                    if self.shot.as_ref().map(|x| x.1.as_str()) == Some("browse")
                        && !self.demo_browse_opened {
                        let ent = self.home_entities.iter().flat_map(|(_, i)| i.iter())
                            .find(|e| !e.browse_id.is_empty()).cloned();
                        if let Some(e) = ent {
                            self.demo_browse_opened = true;
                            self.open_browse(&e);
                        }
                    }
                }
                Msg::HomeFill(v) => {
                    let secs = sections_of(&v);
                    let title = v.get("header").and_then(|h| h.get("title"))
                        .and_then(|t| t.as_str()).unwrap_or("Pilihan untukmu").to_string();
                    for (_, items) in secs {
                        self.home.insert(0, (title.clone(), items));
                    }
                }
                Msg::Charts(v) => {
                    self.charts = sections_of(&v);
                    self.charts_loading = false;
                    let songs: usize = self.charts.iter().map(|(_, i)| i.len()).sum();
                    if songs < 10 {
                        if let Some(b) = first_playlist_browse(&v) {
                            self.charts_loading = true;
                            self.api(format!("/api/browse?id={}", enc(&b)), Msg::ChartsFill);
                        }
                    }
                }
                Msg::ChartsFill(v) => {
                    self.charts_loading = false;
                    let secs = sections_of(&v);
                    if !secs.is_empty() { self.charts = secs; }
                }
                Msg::Moods(v) => {
                    self.moods_loading = false;
                    let mut groups: Vec<(String, Vec<Entity>)> = Vec::new();
                    if let Some(gs) = v.get("groups").and_then(|x| x.as_array()) {
                        for g in gs {
                            let title = g.get("title").and_then(|t| t.as_str()).unwrap_or("").to_string();
                            let items: Vec<Entity> = g.get("categories").and_then(|c| c.as_array())
                                .map(|a| a.iter().filter_map(entity_of).collect()).unwrap_or_default();
                            if !items.is_empty() { groups.push((title, items)); }
                        }
                    }
                    if groups.is_empty() {
                        let items: Vec<Entity> = v.get("categories").and_then(|c| c.as_array())
                            .map(|a| a.iter().filter_map(entity_of).collect()).unwrap_or_default();
                        if !items.is_empty() { groups.push(("Browse all".into(), items)); }
                    }
                    self.moods = groups;
                }
                Msg::Search(_, _, v) => {
                    self.search_loading = false;
                    self.search_entities = entity_sections_of(&v);
                    self.search_res = sections_of(&v);
                    self.search_top = v.get("topResult").and_then(entity_of);
                    self.search_corrected = v.get("correctedQuery").and_then(|x| x.as_str())
                        .filter(|x| !x.is_empty()).map(|x| x.to_string());
                    self.search_did = v.get("didYouMean").and_then(|x| x.as_str())
                        .filter(|x| !x.is_empty()).map(|x| x.to_string());
                }
                Msg::Suggest(items) => {
                    self.suggest = items.iter().map(|i| i.text.clone()).collect();
                    self.suggest_items = items;
                }
                Msg::Artist(name, v) => {
                    if self.artist_name == name {
                        self.artist_loading = false;
                        let mut seen = std::collections::HashSet::new();
                        self.artist_tracks = sections_of(&v).into_iter()
                            .flat_map(|(_, i)| i)
                            .filter(|t| seen.insert(t.id.clone())).take(30).collect();
                    }
                }
                Msg::Browse(id, v) => {
                    if self.browse.as_ref().map(|b| b.browse_id.clone()) == Some(id.clone()) {
                        self.browse_loading = false;
                        let header = v.get("header").cloned().unwrap_or(Value::Null);
                        let kind = v.get("kind").and_then(|x| x.as_str()).unwrap_or("browse").to_string();
                        let tracks: Vec<Track> = v.get("tracks").and_then(|t| t.as_array())
                            .map(|a| a.iter().filter_map(track_of).collect()).unwrap_or_default();
                        let mut bp = self.browse.take().unwrap_or_default();
                        bp.kind = kind;
                        let htitle = header.get("title").and_then(|x| x.as_str()).unwrap_or("");
                        if !htitle.is_empty() { bp.title = htitle.to_string(); }
                        let hsub = header.get("subtitle").and_then(|x| x.as_str()).unwrap_or("");
                        if !hsub.is_empty() { bp.subtitle = dedupe_subtitle(hsub); }
                        bp.desc = header.get("description").and_then(|x| x.as_str()).unwrap_or("").to_string();
                        if let Some(th) = header.get("thumbnail").and_then(|x| x.as_str()) {
                            if !th.is_empty() { bp.thumb = th.to_string(); }
                        }
                        bp.tracks = tracks;
                        bp.sections = entity_sections_of(&v);
                        bp.saveable = v.get("saveable").and_then(|x| x.as_bool())
                            .unwrap_or(["album", "playlist", "artist"].contains(&bp.kind.as_str()));
                        // halaman album: judul halaman = album semua lagunya
                        if bp.kind == "album" && !bp.title.is_empty() {
                            let album = bp.title.clone();
                            for t in &bp.tracks {
                                let meta = self.track_lyric_meta
                                    .entry(t.id.clone()).or_default();
                                if meta.album.is_empty() {
                                    meta.album = album.clone();
                                }
                            }
                        }
                        self.browse = Some(bp);
                    }
                }
                Msg::Dur(id, d) => {
                    if d > 0.0 { self.learn_dur(&id, d); }
                    else { self.dur_known.remove(&id); }
                }
                Msg::Next(id, v) => {
                    let q: Vec<Track> = v.get("queue").and_then(|q| q.as_array())
                        .map(|a| a.iter().filter_map(track_of).collect()).unwrap_or_default();
                    // impor link lagu: putar lagu hasil resolve
                    if self.pending_resolve_song.as_deref() == Some(id.as_str()) {
                        self.pending_resolve_song = None;
                        if let Some(t) = q.iter().find(|t| t.id == id).cloned()
                            .or_else(|| q.first().cloned()) {
                            let ctxq = if q.is_empty() { vec![t.clone()] } else { q.clone() };
                            let idx = ctxq.iter().position(|x| x.id == t.id).unwrap_or(0);
                            self.play_at_ctx(ctxq, idx, "Link YouTube Music");
                            continue;
                        }
                    }
                    if self.current.as_ref().map(|c| &c.id) == Some(&id) {
                        // lyricsBrowseId tab lirik YTM baru diketahui dari
                        // /api/next: simpan, lalu minta lirik sekali lagi
                        // dengannya (permintaan pertama jalan paralel).
                        let mut browse_new = false;
                        if let Some(lb) = v.get("lyricsBrowseId")
                            .and_then(|x| x.as_str()).filter(|s| !s.is_empty()) {
                            let meta = self.track_lyric_meta
                                .entry(id.clone()).or_default();
                            if meta.lyrics_browse_id != lb {
                                meta.lyrics_browse_id = lb.to_string();
                                browse_new = true;
                            }
                        }
                        // durasi asli dari antrean next (hasil cari sering tanpa durasi)
                        if let Some(sel) = q.iter().find(|t| t.id == id) {
                            if sel.dur > 0.0 { self.learn_dur(&id, sel.dur); }
                        }
                        for x in &q { if x.dur > 0.0 { self.dur_known.insert(x.id.clone(), x.dur); } }
                        self.radio = q.clone();
                        self.related = q.into_iter().filter(|t| t.id != id).take(20).collect();
                        if let Some(rb) = v.get("relatedBrowseId").and_then(|x| x.as_str()) {
                            if !rb.is_empty() {
                                self.api(format!("/api/related?browseId={}", enc(rb)), Msg::Related);
                            }
                        }
                        self.refresh_preload();
                        if browse_new
                            && self.lyrics_browse_refetched_for != id {
                            self.lyrics_browse_refetched_for = id.clone();
                            if let Some(cur) = self.current.clone() {
                                self.fetch_lyrics(&cur, false);
                            }
                        }
                    }
                }
                Msg::Related(v) => {
                    let secs = sections_of(&v);
                    let mut rel: Vec<Track> = secs.into_iter().flat_map(|(_, i)| i).collect();
                    if !rel.is_empty() {
                        rel.retain(|t| Some(&t.id) != self.current.as_ref().map(|c| &c.id));
                        rel.truncate(20);
                        if !rel.is_empty() { self.related = rel; }
                    }
                }
                Msg::Lyrics(id, seq, v) => {
                    // respons basi (permintaan lebih baru sudah jalan,
                    // mis. refetch setelah lyricsBrowseId diketahui)
                    // tidak boleh menimpa hasil terbaru.
                    if seq == self.lyrics_req_seq
                        && self.current.as_ref().map(|c| &c.id) == Some(&id) {
                        self.lyrics_loading = false;
                        let source = v.get("source").and_then(|x| x.as_str())
                            .unwrap_or("").to_string();
                        let candidates = lyric_candidates_of(&v);
                        let mut selected = selected_candidate_idx(
                            &candidates, &v, &source);
                        self.lyrics_candidates = candidates;
                        self.lyrics_selected = selected;
                        // offset yang benar-benar diterapkan server
                        // (candidateOffsets bisa menang atas offset=)
                        if let Some(off) = v.get("offset")
                            .and_then(|x| x.as_f64()) {
                            self.lyrics_applied_offset = off as f32;
                        }
                        // pilihan tersimpan yang belum dihormati server
                        // tetap diterapkan bila liriknya tertanam.
                        let mut applied_local = false;
                        if let Some(choice) = self.store.lyric_choice(&id)
                            .map(|s| s.to_string()) {
                            if let Some(ci) = self.lyrics_candidates.iter()
                                .position(|c| c.fingerprint == choice) {
                                if selected != Some(ci)
                                    && self.lyrics_candidates[ci].has_embedded() {
                                    let cand = self.lyrics_candidates[ci].clone();
                                    self.lyrics_selected = Some(ci);
                                    selected = Some(ci);
                                    self.apply_candidate_local(&cand, &id);
                                    applied_local = true;
                                }
                            }
                        }
                        if !applied_local {
                            self.lyrics_source = source;
                            // lines[] dari API (timing + offset permintaan
                            // sudah diterapkan server)
                            let mut lines: Vec<(f64, String)> = v.get("lines")
                                .and_then(|x| x.as_array()).map(|a| {
                                    a.iter().filter_map(|l| {
                                        Some((l.get("t")?.as_f64()?,
                                              l.get("text")?.as_str()?.to_string()))
                                    }).collect()
                                }).unwrap_or_default();
                            if lines.is_empty() {
                                if let Some(syn) = v.get("synced")
                                    .and_then(|x| x.as_str()) {
                                    let off = self.lyrics_applied_offset as f64;
                                    lines = parse_lrc(syn).into_iter()
                                        .map(|(t, l)| ((t + off).max(0.0), l))
                                        .collect();
                                }
                            }
                            // server memilih kandidat lain dari yang
                            // diminta: geser ke offset kandidat itu.
                            if let Some(si) = selected {
                                if let Some(cand) =
                                    self.lyrics_candidates.get(si) {
                                    let eff = self.store.lyric_offset_for(
                                        &id, Some(&cand.fingerprint));
                                    let delta = (eff
                                        - self.lyrics_applied_offset) as f64;
                                    if delta.abs() > 0.001 {
                                        for (t, _) in lines.iter_mut() {
                                            *t = (*t + delta).max(0.0);
                                        }
                                    }
                                    self.lyrics_applied_offset = eff;
                                }
                            }
                            self.lyrics = lines;
                            self.lyrics_plain.clear();
                            if self.lyrics.is_empty() {
                                if let Some(p) = v.get("plain")
                                    .and_then(|x| x.as_str()) {
                                    self.lyrics_plain = p.lines()
                                        .map(|l| l.to_string()).collect();
                                }
                            }
                            self.lyrics_translated.clear();
                            self.refresh_lyric_roman();
                            if !self.store.lyric_translate.is_empty() {
                                self.fetch_lyric_translation();
                            }
                        }
                        if self.lyrics_choice_pending {
                            self.lyrics_choice_pending = false;
                            let choice = self.store.lyric_choice(&id)
                                .map(|s| s.to_string());
                            let honored = choice.as_ref().map(|ch| {
                                self.lyrics_selected.map(|si| {
                                    self.lyrics_candidates.get(si)
                                        .map(|c| &c.fingerprint) == Some(ch)
                                }).unwrap_or(false)
                            }).unwrap_or(false);
                            if honored {
                                let src = if self.lyrics_source.is_empty() {
                                    "kandidat pilihan".to_string()
                                } else { self.lyrics_source.clone() };
                                self.toast(format!("Lirik diganti: {}", src));
                            } else if choice.is_some() {
                                // jangan pura-pura berhasil: pilihan
                                // tersimpan, server belum memakainya.
                                self.toast("Server belum memakai kandidat itu; pilihanmu tetap disimpan");
                            }
                        }
                    }
                }
                Msg::Sponsor(id, segs) => {
                    if !self.store.sponsorblock {
                        // abaikan
                    } else if self.current.as_ref().map(|c| &c.id) == Some(&id) {
                        self.player.set_segments(segs);
                    } else if self.preloaded_id == id {
                        self.pending_segments = Some((id, segs));
                    }
                }
                Msg::Prefetch(id) => {
                    self.prefetch_inflight.remove(&id);
                    if !id.is_empty() {
                        self.prefetch_warm.insert(id, std::time::Instant::now());
                    }
                }
                Msg::LyricsTranslated(id, key, lang, res) => {
                    self.lyrics_translate_loading = false;
                    if self.current.as_ref().map(|c| &c.id) == Some(&id)
                        && self.store.lyric_translate == lang {
                        match res {
                            Ok(lines) => {
                                self.store.lyric_translations
                                    .insert(key, lines.clone());
                                // cache jangan membengkak
                                while self.store.lyric_translations.len() > 60 {
                                    if let Some(k) = self.store.lyric_translations.keys().next().cloned() {
                                        self.store.lyric_translations.remove(&k);
                                    } else { break; }
                                }
                                self.store.save();
                                self.lyrics_translated = lines;
                            }
                            Err(e) => self.toast(e),
                        }
                    }
                }
                Msg::PodcastFeed(url, res) => {
                    self.podcast_loading = false;
                    match res {
                        Ok(feed) => {
                            let sub = store::PodcastSub {
                                url: url.clone(), title: feed.title.clone(),
                                image: feed.image.clone(),
                                description: feed.description.clone(),
                                episodes: feed.episodes.iter().map(|e| store::PodcastEpisodeStore {
                                    title: e.title.clone(), audio_url: e.audio_url.clone(),
                                    published: e.published.clone(),
                                    duration_secs: e.duration_secs,
                                    description: e.description.clone(),
                                    guid: e.guid.clone(),
                                }).collect(),
                            };
                            if let Some(old) = self.store.podcasts.iter_mut().find(|x| x.url == url) {
                                *old = sub;
                                self.toast(format!("Podcast diperbarui: {} ({} episode)",
                                    feed.title, feed.episodes.len()));
                            } else {
                                self.store.podcasts.insert(0, sub);
                                self.toast(format!("Berlangganan {} ({} episode)",
                                    feed.title, feed.episodes.len()));
                            }
                            self.podcast_open = Some(0);
                            self.podcast_url_input.clear();
                            self.store.save();
                        }
                        Err(e) => self.toast(format!("Podcast gagal: {}", e)),
                    }
                }
                Msg::LocalScanned(tracks, folder) => {
                    self.local_scanning = false;
                    let n = tracks.len();
                    for t in tracks {
                        if let Some(old) = self.store.local_tracks.iter_mut().find(|x| x.id == t.id) {
                            *old = t;
                        } else {
                            self.store.local_tracks.push(t);
                        }
                    }
                    if !folder.is_empty() && !self.store.local_folders.contains(&folder) {
                        self.store.local_folders.push(folder.clone());
                    }
                    self.store.local_tracks.sort_by(|a, b|
                        a.artist.to_lowercase().cmp(&b.artist.to_lowercase())
                            .then(a.title.to_lowercase().cmp(&b.title.to_lowercase())));
                    self.store.save();
                    self.toast(if n > 0 {
                        format!("{} lagu lokal ditemukan di {}", n, folder)
                    } else {
                        format!("Tidak ada file audio di {}", folder)
                    });
                }
                Msg::Thumb(url, bytes) => {
                    self.thumb_pending.remove(&url);
                    if !bytes.is_empty() && self.thumb_bytes.len() < 60 {
                        self.thumb_bytes.insert(url.clone(), bytes.clone());
                    }
                    if let Ok(img) = image::load_from_memory(&bytes) {
                        let rgba = img.to_rgba8();
                        let (w, h) = rgba.dimensions();
                        let side = w.min(h);
                        let x0 = (w - side) / 2; let y0 = (h - side) / 2;
                        let mut crop = image::imageops::crop_imm(&rgba, x0, y0, side, side).to_image();
                        if side > 320 {
                            crop = image::imageops::resize(&crop, 320, 320, image::imageops::FilterType::Triangle);
                        }
                        let (mut r, mut g, mut b, mut n) = (0u64, 0u64, 0u64, 0u64);
                        for px in crop.pixels().step_by(37) {
                            r += px[0] as u64; g += px[1] as u64; b += px[2] as u64; n += 1;
                        }
                        if n > 0 {
                            self.cover_avg.insert(url.clone(),
                                Color32::from_rgb((r / n) as u8, (g / n) as u8, (b / n) as u8));
                        }
                        let ci = egui::ColorImage::from_rgba_unmultiplied(
                            [crop.width() as usize, crop.height() as usize], crop.as_raw());
                        let tex = ctx.load_texture(url.clone(), ci, egui::TextureOptions::LINEAR);
                        self.textures.insert(url, tex);
                    }
                }
                Msg::DownloadProgress(id, got, total) => {
                    self.store.set_download_progress(&id, got, total);
                }
                Msg::Download(id, res) => {
                    let track = self.download_tracks.remove(&id)
                        .or_else(|| self.pending_download.take());
                    match res {
                        Ok((path, size)) => {
                            if let Some(mut t) = track {
                                t.file = path;
                                self.store.downloads.retain(|x| x.id != id);
                                self.store.downloads.insert(0, t);
                            }
                            self.store.finish_download(&id, size);
                            self.store.save();
                            self.toast(format!("Unduhan selesai ({})", fmt_bytes(size)));
                        }
                        Err(e) => {
                            self.store.fail_download(&id);
                            self.store.save();
                            self.toast(format!("Unduh gagal: {}", e));
                        }
                    }
                }
                Msg::Voice(res) => {
                    self.voice_listening = false;
                    match res {
                        Ok(text) => {
                            self.voice_status = format!("Terdengar: \"{}\"", text);
                            self.search_q = text;
                            self.page = Page::Search;
                            self.do_search();
                        }
                        Err(e) => { self.voice_status = e.clone(); self.toast(e); }
                    }
                }
                Msg::Toast(s) => self.toast(s),
                Msg::ShareReady(id, res) => {
                    if let Some(sh) = &mut self.share_state {
                        if sh.track.id == id {
                            match res {
                                Ok((path, bytes)) => {
                                    sh.path = path;
                                    sh.ready = true;
                                    sh.status = "Kartu siap dibagikan".into();
                                    if let Ok(img) = image::load_from_memory(&bytes) {
                                        let rgba = img.to_rgba8();
                                        let small = image::imageops::resize(&rgba, 360, 450,
                                            image::imageops::FilterType::Triangle);
                                        let ci = egui::ColorImage::from_rgba_unmultiplied(
                                            [small.width() as usize, small.height() as usize],
                                            small.as_raw());
                                        let tex = ctx.load_texture(format!("sharecard://{}", id),
                                            ci, egui::TextureOptions::LINEAR);
                                        self.textures.insert(format!("sharecard://{}", id), tex);
                                    }
                                }
                                Err(e) => { sh.status = format!("Kartu gagal dibuat: {}", e); }
                            }
                        }
                    }
                }
                Msg::ImportText(res, merge) => {
                    match res {
                        Ok(text) => {
                            let mode = if merge { migrate::ImportMode::Merge }
                                else { migrate::ImportMode::Replace };
                            match migrate::import_backup(&mut self.store, &text, mode) {
                                Ok(rep) => {
                                    self.store.save();
                                    self.apply_player_settings();
                                    self.settings_status = format!(
                                        "Backup diimpor: {} favorit, {} playlist ({} lagu), {} riwayat, {} tersimpan, {} statistik.",
                                        rep.favorites, rep.playlists, rep.playlist_tracks,
                                        rep.history, rep.saved, rep.stats);
                                    self.toast("Backup berhasil diimpor");
                                    self.fetch_home();
                                }
                                Err(e) => { self.settings_status = format!("Impor gagal: {}", e); }
                            }
                        }
                        Err(e) => { self.settings_status = e; }
                    }
                }
                Msg::IntegStatus(_) | Msg::SyncPlain(_) | Msg::CastTargets(_)
                | Msg::CastStarted(_) | Msg::AuddHeard(_) | Msg::LastfmToken(_)
                | Msg::LastfmSession(_) => {
                    let _ = self.integ_handle_msg(m);
                }
                Msg::UpdateChecked(manual, res) => {
                    self.update_checking = false;
                    match res {
                        Ok((rel, newer)) => {
                            let tag = rel.tag.clone();
                            self.update_release = Some(rel);
                            self.update_is_newer = newer;
                            if newer {
                                self.update_status = format!(
                                    "Versi baru {} tersedia (sekarang {}).", tag, VERSION);
                                self.update_dialog_open = true;
                                self.toast(format!("Pembaruan {} tersedia", tag));
                                if self.store.notifications {
                                    notify_windows("AdiPlay — pembaruan tersedia",
                                        &format!("Versi {} sudah rilis. Buka AdiPlay untuk memasang.", tag));
                                }
                            } else {
                                self.update_status = format!(
                                    "Sudah versi terbaru: {} (rilis terbaru GitHub {}).",
                                    VERSION, tag);
                                if manual { self.toast("Sudah versi terbaru"); }
                            }
                        }
                        Err(e) => {
                            self.update_status = e.clone();
                            if manual { self.toast(e); }
                        }
                    }
                }
                Msg::UpdateProgress(got, total) => {
                    self.update_progress = Some((got, total));
                    self.update_status = if total > 0 {
                        format!("Mengunduh pembaruan… {} / {} ({}%)",
                            fmt_bytes(got), fmt_bytes(total),
                            (got as f64 * 100.0 / total as f64) as u64)
                    } else {
                        format!("Mengunduh pembaruan… {}", fmt_bytes(got))
                    };
                }
                Msg::UpdateDownloaded(res) => {
                    self.update_downloading = false;
                    self.update_progress = None;
                    match res {
                        Ok((path, size, verified, sha256, md5)) => {
                            self.update_downloaded = Some(path.clone());
                            #[cfg(windows)]
                            {
                                self.update_status = format!(
                                    "Unduhan terverifikasi ({}, {}). SHA-256 {}… • MD5 {}… Memasang pembaruan, AdiPlay akan tertutup…",
                                    verified, fmt_bytes(size),
                                    &sha256[..16.min(sha256.len())], &md5[..16.min(md5.len())]);
                                self.toast("Pembaruan terverifikasi, memasang…");
                                self.store.save();
                                self.persist_queue();
                                match update::launch_installer(std::path::Path::new(&path)) {
                                    // installer /S menimpa instalasi; keluar
                                    // agar EXE lama bisa diganti
                                    Ok(()) => std::process::exit(0),
                                    Err(e) => {
                                        self.update_status = format!(
                                            "Unduhan terverifikasi ({}) tapi installer gagal dijalankan: {} File ada di {}",
                                            verified, e, path);
                                        self.toast(e);
                                    }
                                }
                            }
                            #[cfg(not(windows))]
                            {
                                self.update_status = format!(
                                    "Unduhan terverifikasi ({}, {}): {}. SHA-256 {}… • MD5 {}… Pasang otomatis hanya di Windows — salin file Setup ini ke PC Windows atau buka halaman rilis.",
                                    verified, fmt_bytes(size), path,
                                    &sha256[..16.min(sha256.len())], &md5[..16.min(md5.len())]);
                                self.toast("Pembaruan terunduh & terverifikasi (pasang manual di Windows)");
                            }
                        }
                        Err(e) => {
                            self.update_status = e.clone();
                            self.toast(e);
                        }
                    }
                }
                Msg::Err(e) => {
                    self.home_loading = false;
                    self.charts_loading = false;
                    self.search_loading = false;
                    self.browse_loading = false;
                    self.artist_loading = false;
                    self.toast(format!("Koneksi bermasalah: {}", e));
                }
            }
        }
    }

    fn ensure_thumb(&mut self, url: &str) {
        if url.is_empty() || self.textures.contains_key(url) || self.thumb_pending.contains(url) { return; }
        self.thumb_pending.insert(url.to_string());
        let tx = self.tx.clone();
        let (port, u) = (self.port, url.to_string());
        std::thread::spawn(move || {
            let proxy = format!("http://127.0.0.1:{}/api/thumb?url={}", port, enc(&u));
            let client = reqwest::blocking::Client::builder()
                .timeout(std::time::Duration::from_secs(15)).build();
            if let Ok(c) = client {
                for target in [proxy, u.clone()] {
                    if let Ok(r) = c.get(&target).send() {
                        if r.status().is_success() {
                            if let Ok(b) = r.bytes() {
                                let _ = tx.send(Msg::Thumb(u.clone(), b.to_vec()));
                                return;
                            }
                        }
                    }
                }
            }
            let _ = tx.send(Msg::Thumb(u, Vec::new()));
        });
    }

    fn cover(&mut self, ui: &egui::Ui, rect: Rect, t: &Track, pal: &Pal) {
        self.cover_fx(ui, rect, t, pal, 1.0, 1.0);
    }
    /// Cover dengan skala+alpha untuk transisi lagu / animasi klik.
    fn cover_fx(&mut self, ui: &egui::Ui, rect: Rect, t: &Track, pal: &Pal, scale: f32, alpha: f32) {
        let rect = if (scale - 1.0).abs() > 0.001 {
            Rect::from_center_size(rect.center(), rect.size() * scale)
        } else { rect };
        let alpha = alpha.clamp(0.0, 1.0);
        let p = ui.painter();
        let rad = if rect.width() >= 72.0 { 8.0 } else { 4.0 };
        if rect.width() >= 72.0 {
            // bayangan lembut berlapis di bawah cover besar
            for (dy, a) in [(10.0, 42u8), (6.0, 58), (3.0, 72)] {
                rrect(p, rect.translate(Vec2::new(0.0, dy)), rad,
                    Color32::from_rgba_unmultiplied(0, 0, 0, a));
            }
        }
        rrect(p, rect, rad, pal.card2);
        if !t.thumb.is_empty() {
            self.ensure_thumb(&t.thumb);
            if let Some(tex) = self.textures.get(&t.thumb) {
                // gambar cover dengan sudut membulat (mesh tekstur kipas)
                let mut mesh = egui::Mesh::with_texture(tex.id());
                let c = rect.center();
                mesh.vertices.push(egui::epaint::Vertex {
                    pos: c, uv: Pos2::new(0.5, 0.5), color: Color32::from_white_alpha((255.0 * alpha) as u8) });
                let corners = [
                    (rect.left() + rad, rect.top() + rad, std::f32::consts::PI, 1.5 * std::f32::consts::PI),
                    (rect.right() - rad, rect.top() + rad, 1.5 * std::f32::consts::PI, 2.0 * std::f32::consts::PI),
                    (rect.right() - rad, rect.bottom() - rad, 0.0, 0.5 * std::f32::consts::PI),
                    (rect.left() + rad, rect.bottom() - rad, 0.5 * std::f32::consts::PI, std::f32::consts::PI),
                ];
                let mut perim: Vec<Pos2> = Vec::new();
                for (cx, cy, a0, a1) in corners {
                    for i in 0..=6 {
                        let a = a0 + (a1 - a0) * i as f32 / 6.0;
                        perim.push(Pos2::new(cx + a.cos() * rad, cy + a.sin() * rad));
                    }
                }
                for pos in &perim {
                    mesh.vertices.push(egui::epaint::Vertex {
                        pos: *pos,
                        uv: Pos2::new((pos.x - rect.left()) / rect.width(),
                                      (pos.y - rect.top()) / rect.height()),
                        color: Color32::from_white_alpha((255.0 * alpha) as u8) });
                }
                let n = perim.len() as u32;
                for i in 0..n {
                    mesh.add_triangle(0, 1 + i, 1 + (i + 1) % n);
                }
                p.add(egui::Shape::mesh(mesh));
                return;
            }
        }
        icon(p, Ic::Note, rect.center(), rect.width() * 0.45, pal.muted);
    }

    /// Latar cover blur semu (lapisan offset alpha rendah) seperti blur(56px) v2.9.9.
    fn cover_blur_bg(&mut self, ui: &egui::Ui, rect: Rect, rad: f32, alpha: u8) {
        if self.current_pal().light { return; }
        let Some(cur) = self.current.clone() else { return; };
        if cur.thumb.is_empty() { return; }
        self.ensure_thumb(&cur.thumb);
        let Some(tex) = self.textures.get(&cur.thumb) else { return; };
        let p = ui.painter();
        let clip = p.with_clip_rect(rect.shrink((rad * 0.45).min(8.0)));
        let side = (rect.width() * 1.25).max(rect.height() * 1.6);
        let big = Rect::from_center_size(
            Pos2::new(rect.center().x, rect.top() + rect.height() * 0.32),
            Vec2::new(side, side));
        for (dx, dy) in [(0.0,0.0),(-18.0,0.0),(18.0,0.0),(0.0,-18.0),(0.0,18.0),
                         (-12.0,-12.0),(12.0,12.0),(-12.0,12.0),(12.0,-12.0)] {
            clip.image(tex.id(), big.translate(Vec2::new(dx, dy)),
                Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0,1.0)),
                Color32::from_white_alpha(if self.current_pal().light { (alpha / 6).max(1) } else { (alpha / 2).max(1) }));
        }
        let _ = rad;
    }
    fn anim(&self, ui: &egui::Ui, id: String, target: f32, secs: f32) -> f32 {
        if self.reduced_motion { return target; }
        ui.ctx().animate_value_with_time(egui::Id::new(id), target, secs)
    }
    /// Skala membal saat ditekan (klik kartu/baris/tombol), 1 bila reduced motion.
    fn press_scale(&self, ui: &egui::Ui, id: &str, down: bool) -> f32 {
        if self.reduced_motion { return 1.0; }
        let v = ui.ctx().animate_value_with_time(
            egui::Id::new(format!("press-{}", id)), if down { 1.0 } else { 0.0 }, 0.16);
        1.0 - 0.045 * ease_out_back(v)
    }
    fn hit(&self, ui: &egui::Ui, rect: Rect, id: String) -> egui::Response {
        // baris/kartu/entitas punya label hover rinci sendiri
        let label = if id.starts_with("row-") || id.starts_with("entity-")
            || id.starts_with("card-") { String::new() } else { hover_label(&id) };
        let resp = ui.interact(rect, egui::Id::new(id), Sense::click());
        if resp.has_focus() {
            // ring fokus di layer depan agar tidak tertutup latar kontrol
            let layer = egui::LayerId::new(egui::Order::Foreground, egui::Id::new("adiplay-focus"));
            let fp = ui.ctx().layer_painter(layer);
            fp.rect_stroke(rect.shrink(1.0), egui::CornerRadius::same(8),
                Stroke::new(2.0, self.current_pal().accent), egui::StrokeKind::Inside);
        }
        if label.is_empty() { resp } else { resp.on_hover_text(label) }
    }
    fn icon_btn(&self, ui: &egui::Ui, c: Pos2, r: f32, ic: Ic, col: Color32,
                bg: Option<Color32>, id: String) -> bool {
        let rect = Rect::from_center_size(c, Vec2::splat(r * 2.0));
        let resp = self.hit(ui, rect, id.clone());
        let p = ui.painter();
        let hov = self.anim(ui, format!("hov-{}", id), if resp.hovered() { 1.0 } else { 0.0 }, 0.15);
        let press = self.press_scale(ui, &id, resp.is_pointer_button_down_on());
        // hati meletup setelah toggle favorit
        let mut pop = 1.0f32;
        if (ic == Ic::Heart || ic == Ic::HeartFill) && !self.reduced_motion {
            if let Some((hid, at)) = &self.heart_pop {
                if id.contains(hid.as_str()) || id.contains("fav") {
                    let t = at.elapsed().as_secs_f32() / 0.38;
                    if t < 1.0 { pop = 1.0 + 0.5 * (t * std::f32::consts::PI).sin() * (1.0 - t * 0.4); }
                }
            }
        }
        if let Some(b) = bg {
            let b = mix(b, Color32::WHITE, 0.12 * hov);
            p.circle_filled(c, r * press * (1.0 + 0.05 * hov), b);
        }
        let col = if resp.hovered() && bg.is_none() { self.current_pal().text } else { col };
        icon(p, ic, c, r * 1.15 * press * pop * (1.0 + 0.06 * hov), col);
        if resp.has_focus() {
            p.circle_stroke(c, r + 2.0, Stroke::new(2.0, self.current_pal().accent));
        }
        resp.clicked()
    }
    /// Tombol play/jeda dengan morph halus (segitiga <-> dua bar).
    fn play_pause_icon(&self, ui: &egui::Ui, c: Pos2, s: f32, playing: bool, col: Color32, id: &str) {
        let t = self.anim(ui, format!("morph-{}", id), if playing { 1.0 } else { 0.0 }, 0.22);
        let p = ui.painter();
        if t <= 0.02 { icon(p, Ic::Play, c, s, col); return; }
        if t >= 0.98 { icon(p, Ic::Pause, c, s, col); return; }
        // interpolasi: bar kiri/kanan tumbuh dari segitiga
        let u = s / 24.0;
        let e = ease_out_cubic(t);
        let bw = (3.5 * e).max(0.6) * u;
        let bh = s * (0.58 * e + 0.42);
        let gap = s * 0.16 * e;
        let a = (255.0 * (0.35 + 0.65 * e)) as u8;
        let col2 = Color32::from_rgba_unmultiplied(col.r(), col.g(), col.b(), a);
        rrect(p, Rect::from_center_size(Pos2::new(c.x - gap - bw / 2.0, c.y), Vec2::new(bw, bh)), 1.0, col2);
        rrect(p, Rect::from_center_size(Pos2::new(c.x + gap + bw / 2.0, c.y), Vec2::new(bw, bh * (1.0 - 0.25 * (1.0 - e)))), 1.0, col2);
        // sisa segitiga memudar
        let tri_a = (255.0 * (1.0 - e)) as u8;
        if tri_a > 8 {
            let pt = |x: f32, y: f32| Pos2::new(c.x + (x - 12.0) * u, c.y + (y - 12.0) * u);
            p.add(egui::Shape::convex_polygon(vec![pt(8.0, 5.0), pt(19.0, 12.0), pt(8.0, 19.0)],
                Color32::from_rgba_unmultiplied(col.r(), col.g(), col.b(), tri_a), Stroke::NONE));
        }
    }
    fn pill(&self, ui: &egui::Ui, rect: Rect, label: &str, fill: Color32, col: Color32,
            font: FontId, id: String) -> bool {
        let resp = self.hit(ui, rect, id.clone());
        let p = ui.painter();
        let hov = self.anim(ui, format!("hov-{}", id), if resp.hovered() { 1.0 } else { 0.0 }, 0.15);
        let f = mix(fill, Color32::WHITE, 0.10 * hov);
        let scale = self.press_scale(ui, &id, resp.is_pointer_button_down_on());
        let rect = Rect::from_center_size(rect.center(), rect.size() * scale);
        rrect(p, rect, rect.height() / 2.0, f);
        let tw = text_w(p, label, font.clone());
        draw_text(p, Pos2::new(rect.center().x - tw / 2.0, rect.center().y - font.size * 0.62),
            label, font, col);
        resp.clicked()
    }


    fn open_menu(&mut self, t: Track, pos: Pos2, queue_idx: Option<usize>, playlist_idx: Option<usize>) {
        self.menu = Some(MenuState { track: t, pos, queue_idx, playlist_idx });
        self.menu_open_at = std::time::Instant::now();
    }
    /// Long-press: tahan >0,55 dtk tanpa geser -> menu lagu.
    fn long_press_menu(&mut self, ui: &egui::Ui, resp: &egui::Response, t: &Track,
                       queue_idx: Option<usize>, playlist_idx: Option<usize>) -> bool {
        let key = format!("lp-{}-{:?}-{:?}", t.id, queue_idx, playlist_idx); // dibedakan di pemanggil
        if resp.is_pointer_button_down_on() {
            let pos = resp.interact_pointer_pos().unwrap_or(resp.rect.center());
            match &self.press_state {
                Some((k, at, start)) if *k == key => {
                    if at.elapsed().as_secs_f32() > 0.55 && pos.distance(*start) < 10.0 {
                        self.press_state = None;
                        self.open_menu(t.clone(), pos, queue_idx, playlist_idx);
                        return true;
                    }
                }
                _ => { self.press_state = Some((key, std::time::Instant::now(), pos)); }
            }
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(60));
        } else if self.press_state.as_ref().map(|(k, _, _)| k == &key).unwrap_or(false) {
            self.press_state = None;
        }
        false
    }
    fn track_row(&mut self, ui: &mut egui::Ui, t: &Track, ctx_tracks: &[Track],
                 num: Option<usize>, right: &str, pal: &Pal, salt: &str) {
        self.track_row_ex(ui, t, ctx_tracks, num, right, pal, salt, None, None);
    }
    fn track_row_ex(&mut self, ui: &mut egui::Ui, t: &Track, ctx_tracks: &[Track],
                 num: Option<usize>, right: &str, pal: &Pal, salt: &str,
                 queue_idx: Option<usize>, playlist_idx: Option<usize>) {
        let w = ui.available_width();
        let (rect, _) = ui.allocate_exact_size(Vec2::new(w, 54.0), Sense::hover());
        let resp = self.hit(ui, rect, format!("row-{}-{}-{}", salt, rect.top() as i32, t.id))
            .on_hover_text(format!("Putar {} — {} (klik kanan / tahan: menu)", t.title, t.artist));
        let p = ui.painter().clone();
        let active = self.current.as_ref().map(|c| &c.id) == Some(&t.id);
        let hov = self.anim(ui, format!("rowhov-{}-{}-{}", salt, rect.top() as i32, t.id),
            if resp.hovered() { 1.0 } else { 0.0 }, 0.16);
        if hov > 0.02 || active {
            let a = if active { 20.0 } else { 14.0 * hov };
            rrect(&p, rect, 6.0, if pal.bg == Color32::BLACK {
                Color32::from_rgba_unmultiplied(255, 255, 255, a as u8)
            } else { pal.card });
        }
        if resp.hovered() { self.hover_prefetch(t); }
        let mut x = rect.left() + 14.0;
        if let Some(n) = num {
            let s = format!("{}", n);
            draw_text(&p, Pos2::new(x + 8.0 - text_w(&p, &s, fid(14.0, 600)) / 2.0, rect.center().y - 9.0),
                &s, fid(14.0, 600), if active { pal.accent } else { pal.muted });
            x += 28.0;
        }
        let scale = self.press_scale(ui, &format!("row-{}-{}-{}", salt, rect.top() as i32, t.id), resp.is_pointer_button_down_on());
        let cov = Rect::from_min_size(Pos2::new(x, rect.top() + 7.0), Vec2::splat(40.0));
        self.cover_fx(ui, cov, t, pal, scale * (1.0 + 0.03 * hov), 1.0);
        if active && self.player.snapshot().playing {
            for i in 0..3 {
                let h = if self.reduced_motion { 10.0 }
                    else { 6.0 + ((self.frame as f32 * 0.15 + i as f32 * 1.7).sin().abs()) * 10.0 };
                rrect(&p, Rect::from_min_size(Pos2::new(cov.left() + 14.0 + i as f32 * 7.0,
                    cov.bottom() - 8.0 - h), Vec2::new(4.0, h)), 2.0, pal.accent);
            }
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(120));
        } else if hov > 0.05 {
            // hover: tombol play muncul membal di atas cover
            let c = cov.center();
            let r = 16.0 * ease_out_back(hov);
            p.circle_filled(c, r, Color32::from_rgba_unmultiplied(0, 0, 0, (170.0 * hov) as u8));
            if hov > 0.45 { icon(&p, Ic::Play, c, 17.0, Color32::WHITE); }
        }
        let tx = cov.right() + 14.0;
        let maxw = rect.right() - tx - 130.0;
        let tcol = if active { pal.accent } else { pal.text };
        draw_text(&p, Pos2::new(tx, rect.top() + 8.0),
            &trunc(&p, &t.title, fid(15.0, 600), maxw), fid(15.0, 600), tcol);
        draw_text(&p, Pos2::new(tx, rect.top() + 30.0),
            &trunc(&p, &t.artist, fid(13.0, 400), maxw), fid(13.0, 400), pal.muted);
        if !right.is_empty() && right != "0:00" {
            let rw = text_w(&p, right, fid(13.0, 400));
            draw_text(&p, Pos2::new(rect.right() - 96.0 - rw, rect.center().y - 8.0),
                right, fid(13.0, 400), pal.muted);
        }
        let fav = self.store.is_fav(&t.id);
        let hc = Pos2::new(rect.right() - 62.0, rect.center().y);
        let dc = Pos2::new(rect.right() - 26.0, rect.center().y);
        let show_btns = resp.hovered() || fav;
        let mut fav_click = false;
        let mut dots_click = false;
        if show_btns {
            fav_click = self.icon_btn(ui, hc, 16.0,
                if fav { Ic::HeartFill } else { Ic::Heart },
                if fav { pal.accent } else { pal.muted }, None,
                format!("fav-{}-{}-{}", salt, rect.top() as i32, t.id));
            dots_click = self.icon_btn(ui, dc, 16.0, Ic::Dots, pal.muted, None,
                format!("dots-{}-{}-{}", salt, rect.top() as i32, t.id));
        }
        let long = self.long_press_menu(ui, &resp, t, queue_idx, playlist_idx);
        if fav_click {
            self.toggle_fav_pop(t);
        } else if dots_click {
            self.open_menu(t.clone(), Pos2::new(dc.x - 220.0, dc.y + 18.0), queue_idx, playlist_idx);
        } else if resp.secondary_clicked() {
            let pos = resp.interact_pointer_pos().unwrap_or(dc);
            self.open_menu(t.clone(), pos, queue_idx, playlist_idx);
        } else if resp.clicked() && !long {
            if active && self.player_started { self.toggle_play(); }
            else { self.play_track_ctx(t.clone(), ctx_tracks.to_vec()); }
        }
    }
    /// Baris entitas album/artis/playlist/mood (bisa dibuka + simpan).
    fn entity_row(&mut self, ui: &mut egui::Ui, e: &Entity, pal: &Pal, salt: &str) {
        let w = ui.available_width();
        let (rect, _) = ui.allocate_exact_size(Vec2::new(w, 54.0), Sense::hover());
        let resp = self.hit(ui, rect, format!("entity-{}-{}-{}", salt, rect.top() as i32, e.browse_id))
            .on_hover_text(format!("Buka {} {}", e.kind_label(), e.title));
        let p = ui.painter().clone();
        let hov = self.anim(ui, format!("enthov-{}-{}-{}", salt, rect.top() as i32, e.browse_id),
            if resp.hovered() { 1.0 } else { 0.0 }, 0.16);
        if hov > 0.02 {
            rrect(&p, rect, 6.0, if pal.bg == Color32::BLACK {
                Color32::from_rgba_unmultiplied(255, 255, 255, (14.0 * hov) as u8)
            } else { pal.card });
        }
        let scale = self.press_scale(ui, &format!("entity-{}-{}-{}", salt, rect.top() as i32, e.browse_id),
            resp.is_pointer_button_down_on());
        let cov = Rect::from_min_size(Pos2::new(rect.left() + 14.0, rect.top() + 7.0), Vec2::splat(40.0));
        let t = e.as_track();
        if e.kind == "artist" {
            // cover artis bulat
            self.ensure_thumb(&e.thumb);
            if let Some(tex) = self.textures.get(&e.thumb) {
                let c = cov.center();
                let mut mesh = egui::Mesh::with_texture(tex.id());
                mesh.vertices.push(egui::epaint::Vertex { pos: c, uv: Pos2::new(0.5, 0.5), color: Color32::WHITE });
                for i in 0..=28 {
                    let a = i as f32 / 28.0 * std::f32::consts::TAU;
                    let pos = Pos2::new(c.x + a.cos() * 20.0 * scale, c.y + a.sin() * 20.0 * scale);
                    mesh.vertices.push(egui::epaint::Vertex { pos,
                        uv: Pos2::new(0.5 + a.cos() * 0.5, 0.5 + a.sin() * 0.5), color: Color32::WHITE });
                }
                for i in 0..28 { mesh.add_triangle(0, 1 + i, 2 + i); }
                p.add(egui::Shape::mesh(mesh));
            } else {
                p.circle_filled(cov.center(), 20.0 * scale, pal.card2);
                icon(&p, Ic::Note, cov.center(), 22.0, pal.muted);
            }
        } else {
            self.cover_fx(ui, cov, &t, pal, scale * (1.0 + 0.03 * hov), 1.0);
        }
        let tx = cov.right() + 14.0;
        let maxw = rect.right() - tx - 110.0;
        draw_text(&p, Pos2::new(tx, rect.top() + 8.0),
            &trunc(&p, &e.title, fid(15.0, 600), maxw), fid(15.0, 600), pal.text);
        let sub = display_subtitle(e.kind_label(), &e.subtitle);
        draw_text(&p, Pos2::new(tx, rect.top() + 30.0),
            &trunc(&p, &sub, fid(13.0, 400), maxw), fid(13.0, 400), pal.muted);
        let saveable = ["album", "playlist", "artist"].contains(&e.kind.as_str());
        let mut save_click = false;
        if saveable && (resp.hovered() || self.store.is_saved(&e.browse_id)) {
            let saved = self.store.is_saved(&e.browse_id);
            save_click = self.icon_btn(ui, Pos2::new(rect.right() - 62.0, rect.center().y), 16.0,
                Ic::Bookmark, if saved { pal.accent } else { pal.muted }, None,
                format!("browse-save-{}-{}", rect.top() as i32, e.browse_id));
        }
        if self.store.is_saved(&e.browse_id) {
            let key = format!("sv{}", e.browse_id);
            self.pin_btn(ui, Pos2::new(rect.right() - 98.0, rect.center().y), &key, pal);
        }
        if hov > 0.05 {
            icon(&p, Ic::ChevR, Pos2::new(rect.right() - 26.0, rect.center().y), 18.0, pal.muted);
        }
        if save_click {
            let on = self.store.toggle_saved(e.saved_item());
            self.store.save();
            self.toast(if on { format!("{} disimpan ke Koleksi", e.kind_label()) }
                else { "Dihapus dari Koleksi".into() });
        } else if resp.clicked() {
            self.open_entity(e, &[]);
        }
    }
    /// Kartu vertikal (grid Koleksi / Mix / mood).
    fn entity_card(&mut self, ui: &mut egui::Ui, rect: Rect, e: &Entity, pal: &Pal, salt: &str) {
        let resp = self.hit(ui, rect, format!("card-{}-{}-{}", salt, rect.top() as i32, e.browse_id))
            .on_hover_text(format!("Buka {} {}", e.kind_label(), e.title));
        let p = ui.painter().clone();
        let hov = self.anim(ui, format!("cardhov-{}-{}-{}", salt, rect.top() as i32, e.browse_id),
            if resp.hovered() { 1.0 } else { 0.0 }, 0.18);
        let lift = if self.reduced_motion { 0.0 } else { 4.0 * hov };
        let scale = self.press_scale(ui, &format!("card-{}-{}-{}", salt, rect.top() as i32, e.browse_id),
            resp.is_pointer_button_down_on());
        let r = Rect::from_center_size(
            Pos2::new(rect.center().x, rect.center().y - lift), rect.size() * scale);
        if hov > 0.02 {
            rrect(&p, r.translate(Vec2::new(0.0, 6.0 * hov)), 8.0,
                Color32::from_rgba_unmultiplied(0, 0, 0, (110.0 * hov) as u8));
        }
        rrect(&p, r, 8.0, mix(pal.card, pal.card2, hov));
        let cov = Rect::from_min_size(Pos2::new(r.left() + 12.0, r.top() + 12.0),
            Vec2::splat(r.width() - 24.0));
        let t = e.as_track();
        self.cover_fx(ui, cov, &t, pal, 1.0 + 0.02 * hov, 1.0);
        if hov > 0.05 {
            let c = Pos2::new(cov.right() - 24.0, cov.bottom() - 24.0 + (1.0 - ease_out_back(hov)) * 12.0);
            p.circle_filled(c, 24.0 * ease_out_back(hov), pal.accent);
            if hov > 0.5 { icon(&p, Ic::Play, c, 20.0, Color32::BLACK); }
        }
        let lines = wrap2(&p, &e.title, fid(14.5, 700), r.width() - 24.0);
        let mut y = cov.bottom() + 10.0;
        for l in &lines {
            draw_text(&p, Pos2::new(r.left() + 12.0, y), l, fid(14.5, 700), pal.text);
            y += 19.0;
        }
        let sub = display_subtitle(e.kind_label(), &e.subtitle);
        draw_text(&p, Pos2::new(r.left() + 12.0, y + 2.0),
            &trunc(&p, &sub, fid(12.5, 400), r.width() - 24.0), fid(12.5, 400), pal.muted);
        if resp.clicked() { self.open_entity(e, &[]); }
    }
    fn track_card(&mut self, ui: &mut egui::Ui, rect: Rect, t: &Track, ctx_tracks: &[Track],
                  pal: &Pal, salt: &str) {
        let e = Entity { kind: "song".into(), title: t.title.clone(), subtitle: t.artist.clone(),
            thumb: t.thumb.clone(), browse_id: t.id.clone(), params: String::new(),
            track: Some(t.clone()) };
        let resp = self.hit(ui, rect, format!("card-{}-{}-{}", salt, rect.top() as i32, t.id))
            .on_hover_text(format!("Putar {} — {}", t.title, t.artist));
        let p = ui.painter().clone();
        let hov = self.anim(ui, format!("cardhov-{}-{}-{}", salt, rect.top() as i32, t.id),
            if resp.hovered() { 1.0 } else { 0.0 }, 0.18);
        if resp.hovered() { self.hover_prefetch(t); }
        let lift = if self.reduced_motion { 0.0 } else { 4.0 * hov };
        let scale = self.press_scale(ui, &format!("card-{}-{}-{}", salt, rect.top() as i32, t.id),
            resp.is_pointer_button_down_on());
        let r = Rect::from_center_size(
            Pos2::new(rect.center().x, rect.center().y - lift), rect.size() * scale);
        let active = self.current.as_ref().map(|c| &c.id) == Some(&t.id);
        if hov > 0.02 {
            rrect(&p, r.translate(Vec2::new(0.0, 6.0 * hov)), 8.0,
                Color32::from_rgba_unmultiplied(0, 0, 0, (110.0 * hov) as u8));
        }
        rrect(&p, r, 8.0, mix(pal.card, pal.card2, hov));
        let cov = Rect::from_min_size(Pos2::new(r.left() + 12.0, r.top() + 12.0),
            Vec2::splat(r.width() - 24.0));
        self.cover_fx(ui, cov, t, pal, 1.0 + 0.02 * hov, 1.0);
        if hov > 0.05 || active {
            let c = Pos2::new(cov.right() - 24.0, cov.bottom() - 24.0 + (1.0 - ease_out_back(hov.max(0.6))) * 12.0);
            p.circle_filled(c, 20.0 * ease_out_back(hov.max(if active { 0.7 } else { 0.0 })), pal.accent);
            self.play_pause_icon(ui, c, 19.0, active && self.player.snapshot().playing,
                Color32::BLACK, &format!("card-{}-{}", rect.top() as i32, t.id));
        }
        let lines = wrap2(&p, &t.title, fid(14.5, 700), r.width() - 24.0);
        let mut y = cov.bottom() + 10.0;
        for l in &lines {
            draw_text(&p, Pos2::new(r.left() + 12.0, y), l, fid(14.5, 700),
                if active { pal.accent } else { pal.text });
            y += 19.0;
        }
        draw_text(&p, Pos2::new(r.left() + 12.0, y + 2.0),
            &trunc(&p, &t.artist, fid(12.5, 400), r.width() - 24.0), fid(12.5, 400), pal.muted);
        let _ = e;
        let long = self.long_press_menu(ui, &resp, t, None, None);
        if resp.secondary_clicked() {
            let pos = resp.interact_pointer_pos().unwrap_or(rect.center());
            self.open_menu(t.clone(), pos, None, None);
        } else if resp.clicked() && !long {
            if active && self.player_started { self.toggle_play(); }
            else { self.play_track_ctx(t.clone(), ctx_tracks.to_vec()); }
        }
    }
}

fn hover_label(id: &str) -> String {
    let base = id.split('-').next().unwrap_or(id);
    let known: &[(&str, &str)] = &[
        ("np-play", "Putar / jeda (Spasi)"), ("mini-play", "Putar / jeda (Spasi)"),
        ("np-next", "Lagu berikutnya (Shift+→)"), ("mini-next", "Lagu berikutnya (Shift+→)"),
        ("np-prev", "Lagu sebelumnya (Shift+←)"), ("mini-prev", "Lagu sebelumnya (Shift+←)"),
        ("np-shuffle", "Acak"), ("mini-shuffle", "Acak"),
        ("np-repeat", "Ulangi"), ("mini-repeat", "Ulangi"),
        ("np-fav", "Sukai lagu ini"), ("mini-fav", "Sukai lagu ini"),
        ("np-add", "Tambah ke antrean"), ("np-dots", "Menu lagu"),
        ("np-dl", "Unduh lagu"), ("np-share", "Bagikan"), ("mini-share", "Bagikan"),
        ("np-sleep", "Sleep timer"), ("np-focus", "Layar penuh / fokus"),
        ("np-pip", "Jendela melayang (PiP)"), ("mini-pip", "Jendela melayang (PiP)"),
        ("np-close", "Tutup panel"), ("mini-cover", "Buka Sedang Diputar"),
        ("mini-mute", "Matikan / nyalakan suara (M)"), ("mini-volume", "Volume"),
        ("mini-expand", "Layar penuh"), ("mini-queue", "Antrean"), ("mini-lyrics", "Lirik"),
        ("tb-back", "Kembali"), ("tb-fwd", "Maju"), ("tb-search", "Cari lagu, artis, album"),
        ("tb-avatar", "Profil & pengaturan"), ("tb-accent", "Tema warna"), ("tb-theme", "Ganti tema"), ("tb-refresh", "Muat ulang"),
        ("fav", "Sukai lagu ini"), ("dots", "Menu lagu"), ("row", "Putar lagu"),
        ("grid", "Putar lagu"), ("card", "Buka / putar"), ("entity", "Buka"),
        ("nav", "Navigasi"), ("chip", "Filter"), ("lib", "Koleksi"),
        ("mix", "Mix untukmu"), ("mood", "Jelajahi mood & genre"),
        ("q", "Antrean"), ("pl", "Playlist"), ("upd", "Pembaruan"), ("set", "Pengaturan"),
        ("voice", "Cari dengan suara"), ("pip", "Jendela melayang"),
        ("lyr-karaoke", "Karaoke"), ("lyr-fullscreen", "Layar penuh"),
        ("lyr-menu", "Pengaturan lirik"), ("lyr-retry", "Coba lagi"),
        ("lyr-share", "Bagikan lirik"), ("lyr-romanize", "Romanisasi"),
        ("lyr-translate", "Terjemahan lirik"),
        ("lyr-offset-minus", "Timing lirik −0,1 detik"),
        ("lyr-offset-plus", "Timing lirik +0,1 detik"),
        ("lyr-not-fit", "Lirik tidak pas? Pilih kandidat lain"),
        ("lyr-cand-auto", "Kembali ke lirik otomatis pilihan server"),
        ("lyr-cand", "Pakai lirik kandidat ini"),
        ("lyr", "Lompat ke baris lirik ini"), ("menu", "Menu lagu"),
        ("share", "Bagikan"), ("dl", "Unduhan"), ("browse", "Halaman album/artis/playlist"),
        ("stats", "Statistik dengar"), ("acc", "Tema warna"),
    ];
    for (k, v) in known {
        if id == *k || id.starts_with(&format!("{}-", k)) { return v.to_string(); }
    }
    let _ = base;
    String::new()
}

fn profile_initial(name: &str) -> String {
    name.trim().chars().next().map(|c| c.to_uppercase().collect()).unwrap_or_else(|| "?".into())
}
fn clean_release_notes(md: &str) -> String {
    let mut out: Vec<String> = Vec::new();
    for raw in md.lines() {
        let mut l = raw.trim().to_string();
        if l.is_empty() || l.starts_with("![") || l.starts_with('|') || l.starts_with("---") { continue; }
        if l.starts_with('#') {
            l = l.trim_start_matches('#').trim().to_string();
            if l.to_lowercase().contains("adiplay") && out.is_empty() { continue; }
        }
        l = l.trim_start_matches(['-', '*', ' ']).trim().to_string();
        l = l.replace("**", "").replace('`', "");
        // buang link markdown, sisakan teksnya
        while let Some(a) = l.find('[') {
            if let Some(b) = l[a..].find("](") {
                if let Some(c) = l[a+b..].find(')') {
                    let text = l[a+1..a+b].to_string();
                    l = format!("{}{}{}", &l[..a], text, &l[a+b+c+1..]);
                    continue;
                }
            }
            break;
        }
        if l.starts_with("http") || l.len() < 3 { continue; }
        if !out.contains(&l) { out.push(format!("• {}", l)); }
        if out.len() >= 8 { break; }
    }
    if out.is_empty() { "Perbaikan dan peningkatan untuk AdiPlay.".into() } else { out.join("\n") }
}
fn parse_lrc(s: &str) -> Vec<(f64, String)> {
    let mut out = Vec::new();
    for line in s.lines() {
        let line = line.trim();
        if !line.starts_with('[') { continue; }
        if let Some(end) = line.find(']') {
            let tag = &line[1..end];
            let txt = line[end + 1..].trim().to_string();
            let parts: Vec<&str> = tag.split(':').collect();
            if parts.len() == 2 {
                if let (Ok(m), Ok(sec)) = (parts[0].parse::<f64>(), parts[1].parse::<f64>()) {
                    out.push((m * 60.0 + sec, txt));
                }
            }
        }
    }
    out.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap());
    out
}

impl App {
    fn nav_item(&mut self, ui: &egui::Ui, rect: Rect, ic: Ic, label: &str, page: Page, pal: &Pal) {
        let active = self.page == page;
        let resp = self.hit(ui, rect, format!("nav-{}", label));
        let p = ui.painter();
        if active {
            // hijau gelap seperti screenshot
            grad(p, rect, 6.0, mix(pal.accent, pal.panel, 0.78), mix(pal.accent, pal.panel, 0.92));
            rrect_stroke(p, rect, 6.0, Stroke::new(1.0, mix(pal.accent, pal.panel, 0.75)));
        } else if resp.hovered() {
            rrect(p, rect, 6.0, pal.card2);
        }
        let col = if active { pal.text } else { pal.muted };
        icon(p, ic, Pos2::new(rect.left() + 24.0, rect.center().y), 24.0, col);
        draw_text(p, Pos2::new(rect.left() + 54.0, rect.center().y - 10.5), label, fid(15.5, 700), col);
        if resp.clicked() { self.go(page); if page == Page::Search { self.search_focus = true; } }
    }

    fn sidebar(&mut self, ui: &mut egui::Ui, rect: Rect, pal: &Pal) {
        let p = ui.painter().clone();
        let x = rect.left();
        let w = rect.width();
        // kotak nav
        let nav_h = 218.0;
        let nav = Rect::from_min_size(rect.min, Vec2::new(w, nav_h));
        rrect(&p, nav, 12.0, pal.panel);
        rrect_stroke(&p, nav, 12.0, Stroke::new(1.0, pal.line));
        // logo
        let logo_rect = Rect::from_min_size(Pos2::new(x + 24.0, rect.top() + 20.0), Vec2::splat(40.0));
        self.ensure_thumb("logo://mark");
        if let Some(tex) = self.textures.get("logo://mark") {
            p.image(tex.id(), logo_rect, Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)), Color32::WHITE);
        } else {
            p.circle_filled(logo_rect.center(), 19.0, pal.accent);
            draw_text(&p, Pos2::new(logo_rect.center().x - 6.0, logo_rect.center().y - 11.0),
                "A", fid(20.0, 900), Color32::BLACK);
        }
        let items = [(Ic::Home, "Beranda", Page::Home), (Ic::Search, "Cari", Page::Search),
            (Ic::Chart, "Tangga Lagu", Page::Charts)];
        for (i, (ic, label, page)) in items.iter().enumerate() {
            let r = Rect::from_min_size(Pos2::new(x + 12.0, rect.top() + 76.0 + i as f32 * 44.0),
                Vec2::new(w - 24.0, 42.0));
            self.nav_item(ui, r, *ic, label, *page, pal);
        }
        // kotak antrean
        let q_top = rect.top() + nav_h + 8.0;
        let q_h = ((rect.height() - nav_h - 16.0) * 0.46).max(150.0);
        let qbox = Rect::from_min_size(Pos2::new(x, q_top), Vec2::new(w, q_h));
        rrect(&p, qbox, 12.0, pal.panel);
        rrect_stroke(&p, qbox, 12.0, Stroke::new(1.0, pal.line));
        icon(&p, Ic::Queue, Pos2::new(x + 32.0, q_top + 26.0), 24.0, pal.muted);
        draw_text(&p, Pos2::new(x + 58.0, q_top + 16.0), "Antrean", fid(15.5, 700), pal.muted);
        if self.hit(ui, Rect::from_min_size(Pos2::new(x + 8.0, q_top + 6.0), Vec2::new(150.0, 36.0)),
            "side-queue-title".into()).clicked() { self.go(Page::Queue); }
        if !self.queue.is_empty() {
            if self.icon_btn(ui, Pos2::new(qbox.right() - 24.0, q_top + 24.0), 14.0, Ic::X,
                pal.muted, None, "side-q-clear".into()) {
                self.queue_clear();
            }
        }
        let mut cy = q_top + 52.0;
        if let Some(cur) = self.current.clone() {
            draw_text(&p, Pos2::new(x + 16.0, cy), "SEDANG DIPUTAR", fid(11.0, 700), pal.muted);
            cy += 20.0;
            let cov = Rect::from_min_size(Pos2::new(x + 16.0, cy), Vec2::splat(40.0));
            self.cover(ui, cov, &cur, pal);
            draw_text(&p, Pos2::new(x + 64.0, cy + 2.0),
                &trunc(&p, &cur.title, fid(14.0, 700), w - 84.0), fid(14.0, 700), pal.accent);
            draw_text(&p, Pos2::new(x + 64.0, cy + 22.0),
                &trunc(&p, &cur.artist, fid(12.5, 400), w - 84.0), fid(12.5, 400), pal.muted);
            cy += 52.0;
            let upcoming: Vec<(Track, bool)> = self.queue.iter().enumerate()
                .skip(self.qidx + 1).take(3)
                .map(|(i, t)| (t.clone(), self.q_user.get(i).copied().unwrap_or(false))).collect();
            if upcoming.is_empty() {
                draw_text(&p, Pos2::new(x + 16.0, cy), "Antrean kamu kosong. Ketuk", fid(13.0, 400), pal.muted);
                icon(&p, Ic::Queue, Pos2::new(x + 24.0, cy + 26.0), 16.0, pal.muted);
                draw_text(&p, Pos2::new(x + 16.0, cy + 40.0), "di lagu.", fid(13.0, 400), pal.muted);
            } else {
                draw_text(&p, Pos2::new(x + 16.0, cy), "BERIKUTNYA", fid(11.0, 700), pal.muted);
                cy += 18.0;
                for (qi, (t, is_user)) in upcoming.iter().enumerate() {
                    if cy + 34.0 > qbox.bottom() - 6.0 { break; }
                    let cov = Rect::from_min_size(Pos2::new(x + 16.0, cy), Vec2::splat(32.0));
                    self.cover(ui, cov, t, pal);
                    draw_text(&p, Pos2::new(x + 56.0, cy),
                        &trunc(&p, &t.title, fid(13.5, 600), w - 76.0), fid(13.5, 600), pal.text);
                    let sub = if *is_user { format!("Antrean kamu • {}", t.artist) } else { t.artist.clone() };
                    draw_text(&p, Pos2::new(x + 56.0, cy + 17.0),
                        &trunc(&p, &sub, fid(12.0, 400), w - 76.0), fid(12.0, 400),
                        if *is_user { pal.accent } else { pal.muted });
                    if self.hit(ui, Rect::from_min_size(Pos2::new(x + 8.0, cy - 2.0),
                        Vec2::new(w - 16.0, 36.0)), format!("side-q-{}-{}", qi, t.id)).clicked() {
                        let idx = self.queue.iter().position(|q| q.id == t.id).unwrap_or(0);
                        let q = self.queue.clone();
                        self.play_at(q, idx);
                    }
                    cy += 38.0;
                }
            }
        } else {
            draw_text(&p, Pos2::new(x + 16.0, cy), "Belum ada lagu diputar.", fid(13.0, 400), pal.muted);
            draw_text(&p, Pos2::new(x + 16.0, cy + 20.0), "Pilih lagu di Beranda atau Cari.", fid(13.0, 400), pal.muted);
        }
        // kotak koleksi
        let l_top = qbox.bottom() + 8.0;
        let lbox = Rect::from_min_max(Pos2::new(x, l_top), rect.max);
        rrect(&p, lbox, 12.0, pal.panel);
        rrect_stroke(&p, lbox, 12.0, Stroke::new(1.0, pal.line));
        icon(&p, Ic::Library, Pos2::new(x + 32.0, l_top + 26.0), 24.0, pal.muted);
        draw_text(&p, Pos2::new(x + 58.0, l_top + 16.0), "Koleksi Kamu", fid(15.5, 700), pal.muted);
        if self.hit(ui, Rect::from_min_size(Pos2::new(x + 8.0, l_top + 6.0), Vec2::new(170.0, 36.0)),
            "side-lib-title".into()).clicked() { self.go(Page::Library); }
        if self.icon_btn(ui, Pos2::new(lbox.right() - 24.0, l_top + 24.0), 14.0, Ic::Expand,
            pal.muted, None, "side-lib-expand".into()) { self.go(Page::Library); }
        let mut ly = l_top + 56.0;
        let favs = self.store.favorites.clone();
        let pls = self.store.playlists.clone();
        if favs.is_empty() && pls.is_empty() && self.store.downloads.is_empty() && self.store.saved.is_empty() {
            draw_text(&p, Pos2::new(x + 16.0, ly), "Koleksi Kamu kosong", fid(14.0, 700), pal.text);
            ly += 24.0;
            for line in ["Sukai lagu, simpan album & artis, atau", "buka Koleksi Kamu untuk membuat", "playlist"] {
                draw_text(&p, Pos2::new(x + 16.0, ly), line, fid(13.0, 400), pal.muted);
                ly += 19.0;
            }
        } else {
            if !favs.is_empty() {
                let cov = Rect::from_min_size(Pos2::new(x + 20.0, ly), Vec2::splat(48.0));
                rrect(&p, cov, 4.0, mix(pal.accent, Color32::from_rgb(0x30, 0x10, 0x60), 0.45));
                icon(&p, Ic::HeartFill, cov.center(), 20.0, Color32::WHITE);
                draw_text(&p, Pos2::new(x + 80.0, ly + 6.0), "Lagu yang Disukai", fid(14.5, 600), pal.text);
                draw_text(&p, Pos2::new(x + 80.0, ly + 28.0),
                    &format!("Playlist • {} lagu", favs.len()), fid(12.5, 400), pal.muted);
                if self.hit(ui, Rect::from_min_size(Pos2::new(x + 8.0, ly - 2.0),
                    Vec2::new(w - 16.0, 56.0)), "side-favs".into()).clicked() {
                    self.lib_tab = 0; self.go(Page::Library);
                }
                ly += 62.0;
            }
            for (i, pl) in pls.iter().enumerate() {
                if ly + 44.0 > lbox.bottom() - 34.0 { break; }
                let cov = Rect::from_min_size(Pos2::new(x + 20.0, ly), Vec2::splat(48.0));
                if let Some(t0) = pl.tracks.first() { self.cover(ui, cov, t0, pal); }
                else {
                    rrect(&p, cov, 4.0, pal.card2);
                    icon(&p, Ic::Note, cov.center(), 20.0, pal.muted);
                }
                draw_text(&p, Pos2::new(x + 80.0, ly + 6.0),
                    &trunc(&p, &pl.name, fid(14.5, 600), w - 100.0), fid(14.5, 600), pal.text);
                draw_text(&p, Pos2::new(x + 80.0, ly + 28.0),
                    &format!("Playlist • {} lagu", pl.tracks.len()), fid(12.5, 400), pal.muted);
                if self.hit(ui, Rect::from_min_size(Pos2::new(x + 8.0, ly - 2.0),
                    Vec2::new(w - 16.0, 44.0)), format!("side-pl-{}", i)).clicked() {
                    self.go(Page::Playlist(i));
                }
                ly += 62.0;
            }
        }
        // tersimpan (album/artis/playlist) di sidebar
        let saved = self.store.saved.clone();
        for (svi, sv) in saved.iter().take(4).enumerate() {
            if ly + 44.0 > lbox.bottom() - 34.0 { break; }
            let cov = Rect::from_min_size(Pos2::new(x + 20.0, ly), Vec2::splat(48.0));
            let t = Track { id: String::new(), title: sv.title.clone(), artist: sv.subtitle.clone(),
                thumb: sv.thumb.clone(), dur: 0.0, file: String::new() };
            self.cover(ui, cov, &t, pal);
            draw_text(&p, Pos2::new(x + 80.0, ly + 6.0),
                &trunc(&p, &sv.title, fid(14.5, 600), w - 100.0), fid(14.5, 600), pal.text);
            let kind = match sv.kind.as_str() { "album" => "Album", "artist" => "Artis", _ => "Playlist" };
            draw_text(&p, Pos2::new(x + 80.0, ly + 28.0),
                &format!("{} • Tersimpan", kind), fid(12.5, 400), pal.muted);
            if self.hit(ui, Rect::from_min_size(Pos2::new(x + 8.0, ly - 2.0),
                Vec2::new(w - 16.0, 44.0)), format!("side-sv-{}-{}", svi, sv.browse_id)).clicked() {
                let e = Entity { kind: sv.kind.clone(), title: sv.title.clone(),
                    subtitle: sv.subtitle.clone(), thumb: sv.thumb.clone(),
                    browse_id: sv.browse_id.clone(), params: String::new(), track: None };
                self.open_browse(&e);
            }
            ly += 62.0;
        }
        draw_text(&p, Pos2::new(x + 20.0, lbox.bottom() - 26.0),
            "Musikmu, tanpa jeda.", fid(11.5, 600), pal.muted);
    }

    fn topbar(&mut self, ui: &mut egui::Ui, rect: Rect, pal: &Pal, ctx: &egui::Context) {
        let p = ui.painter().clone();
        let cy = rect.center().y;
        let back_en = !self.back_stack.is_empty();
        let fwd_en = !self.fwd_stack.is_empty();
        if self.icon_btn(ui, Pos2::new(rect.left() + 16.0, cy), 16.0, Ic::ChevL,
            if back_en { pal.text } else { pal.muted },
            Some(pal.card2), "tb-back".into()) && back_en {
            let cur = self.page;
            self.page = self.back_stack.pop().unwrap();
            self.fwd_stack.push(cur);
            if self.page == Page::Charts { self.load_charts(); }
        }
        if self.icon_btn(ui, Pos2::new(rect.left() + 56.0, cy), 16.0, Ic::ChevR,
            if fwd_en { pal.text } else { pal.muted },
            Some(pal.card2), "tb-fwd".into()) && fwd_en {
            let cur = self.page;
            self.page = self.fwd_stack.pop().unwrap();
            self.back_stack.push(cur);
        }
        // SATU-SATUNYA kotak cari (topbar, gaya Spotify): klik "Mau dengar
        // apa?" dari halaman mana pun langsung ke menu Cari + fokus ketik,
        // hasil muncul otomatis saat mengetik (debounce, tanpa Enter).
        // lebar dibatasi agar tidak tertutup tombol kanan (refresh/aksen/
        // tema/avatar) saat panel Sedang Diputar terbuka
        let sw = 420.0f32.min((rect.width() - 254.0).max(160.0));
        let search_r = Rect::from_min_size(
            Pos2::new(rect.left() + 84.0, cy - 21.0), Vec2::new(sw, 42.0));
        let hov = self.anim(ui, "tb-search-hov".into(),
            if ui.rect_contains_pointer(search_r) { 1.0 } else { 0.0 }, 0.15);
        rrect(&p, search_r, 21.0, mix(pal.card, pal.card2, hov));
        if hov > 0.02 || self.page == Page::Search {
            rrect_stroke(&p, search_r, 21.0, Stroke::new(1.0,
                pal.fg_a(if self.page == Page::Search { 90 } else { (70.0*hov) as u8 })));
        }
        icon(&p, Ic::Search, Pos2::new(search_r.left() + 26.0, cy), 20.0,
            if hov > 0.5 { pal.text } else { pal.muted });
        let has_q = !self.search_q.is_empty();
        let edit_rect = Rect::from_min_max(
            Pos2::new(search_r.left() + 44.0, search_r.top() + 7.0),
            Pos2::new(search_r.right() - if has_q { 78.0 } else { 48.0 }, search_r.bottom() - 7.0));
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(edit_rect));
        let resp = child.add(egui::TextEdit::singleline(&mut self.search_q)
            .id(egui::Id::new("tb-search-input"))
            .hint_text("Mau dengar apa?")
            .font(fid(14.5, 600)).text_color(pal.text).frame(false));
        if resp.has_focus() { self.text_typing = true; }
        if self.search_focus { resp.request_focus(); self.search_focus = false; }
        if (resp.clicked() || resp.gained_focus()) && self.page != Page::Search {
            self.go(Page::Search);
            resp.request_focus();
        }
        if resp.changed() { self.on_search_typed(); }
        if resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
            self.do_search();
        }
        if has_q {
            let x_c = Pos2::new(search_r.right() - 58.0, cy);
            if self.icon_btn(ui, x_c, 13.0, Ic::X, pal.muted, None, "tb-search-clear".into()) {
                self.search_q.clear();
                self.on_search_typed();
                self.search_focus = true;
            }
        }
        // cari suara di kotak yang sama (nyata: System.Speech di Windows)
        let mic_c = Pos2::new(search_r.right() - 24.0, cy);
        let mic_col = if self.voice_listening { pal.accent } else { pal.muted };
        if self.icon_btn(ui, mic_c, 15.0, Ic::Mic, mic_col, None, "voice-search".into())
            && !self.voice_listening {
            self.voice_listening = true;
            self.voice_status = "Mendengarkan… ucapkan nama lagu/artis".into();
            if self.page != Page::Search { self.go(Page::Search); }
            let tx = self.tx.clone();
            std::thread::spawn(move || {
                let _ = tx.send(Msg::Voice(voice_recognize()));
            });
        }
        if self.voice_listening {
            let a = if self.reduced_motion { 0.6 }
                else { 0.5 + 0.5 * (self.frame as f32 * 0.18).sin().abs() };
            p.circle_stroke(mic_c, 19.0, Stroke::new(2.0,
                Color32::from_rgba_unmultiplied(pal.accent.r(), pal.accent.g(), pal.accent.b(), (200.0 * a) as u8)));
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(80));
        }
        // kanan persis v2.9.9: titik aksen, tema, avatar A
        let av = Pos2::new(rect.right() - 17.0, cy);
        let theme_c = Pos2::new(av.x - 47.0, cy);
        let accent_c = Pos2::new(theme_c.x - 40.0, cy);
        let refresh_c = Pos2::new(accent_c.x - 40.0, cy);
        if self.icon_btn(ui, refresh_c, 16.0, Ic::Repeat, pal.text,
            Some(pal.card2), "tb-refresh".into()) {
            self.charts.clear(); self.charts_loading = false;
            self.fetch_home();
            if self.page == Page::Charts { self.load_charts(); }
            self.toast("Dimuat ulang");
        }
        let resp = self.hit(ui, Rect::from_center_size(accent_c, Vec2::splat(32.0)), "tb-accent".into());
        p.circle_filled(accent_c, 16.0, pal.card2);
        p.circle_filled(accent_c, 8.0, pal.accent);
        p.circle_stroke(accent_c, 9.0, Stroke::new(2.0, pal.line));
        if resp.clicked() { self.accent_menu = !self.accent_menu; }
        if self.accent_menu {
            let menu = Rect::from_min_size(Pos2::new(accent_c.x - 118.0, rect.bottom() + 8.0),
                Vec2::new(168.0, 188.0));
            let layer = egui::LayerId::new(egui::Order::Foreground, egui::Id::new("accent-menu"));
            let mp = ui.ctx().layer_painter(layer);
            rrect(&mp, menu, 10.0, pal.panel);
            rrect_stroke(&mp, menu, 10.0, Stroke::new(1.0, pal.line));
            draw_text(&mp, Pos2::new(menu.left() + 14.0, menu.top() + 12.0),
                "Tema warna", fid(12.5, 700), pal.muted);
            let opts = [("green","Hijau",Color32::from_rgb(0x1e,0xd7,0x60)),
                ("gold","Emas",Color32::from_rgb(0xf5,0xc5,0x18)),
                ("purple","Ungu",Color32::from_rgb(0xa8,0x55,0xf7)),
                ("blue","Biru",Color32::from_rgb(0x38,0xbd,0xf8))];
            if ui.ctx().input(|i| i.pointer.any_click())
                && !ui.ctx().input(|i| i.pointer.hover_pos().map(|pos| menu.contains(pos)).unwrap_or(false))
                && !resp.hovered() {
                self.accent_menu = false;
            }
            for (i,(key,label,col)) in opts.iter().enumerate() {
                let r = Rect::from_min_size(Pos2::new(menu.left() + 8.0,
                    menu.top() + 40.0 + i as f32 * 36.0), Vec2::new(menu.width() - 16.0, 34.0));
                let mut layer_ui = ui.new_child(egui::UiBuilder::new().layer_id(layer).max_rect(r));
                let rresp = self.hit(&layer_ui, r, format!("accent-opt-{}", key));
                if rresp.hovered() || self.store.accent == *key {
                    rrect(&mp, r, 7.0, pal.card2);
                }
                mp.circle_filled(Pos2::new(r.left() + 18.0, r.center().y), 8.0, *col);
                draw_text(&mp, Pos2::new(r.left() + 36.0, r.center().y - 9.0),
                    label, fid(13.5, 600), pal.text);
                if rresp.clicked() {
                    self.store.accent = key.to_string();
                    self.clear_custom_theme();
                    self.store.save();
                    self.accent_menu = false;
                }
            }
        }
        if self.icon_btn(ui, theme_c, 16.0, if self.store.light { Ic::Moon } else { Ic::Sun },
            pal.text, Some(pal.card2), "tb-theme".into()) {
            self.store.light = !self.store.light;
            self.clear_custom_theme();
            self.store.save();
            self.toast(if self.store.light { "Tema terang" } else { "Tema gelap" });
        }
        let resp = self.hit(ui, Rect::from_center_size(av, Vec2::splat(34.0)), "tb-avatar".into());
        p.circle_filled(av, 17.0, pal.accent);
        let ini = profile_initial(&self.store.profile_name);
        draw_text(&p, Pos2::new(av.x - text_w(&p, &ini, fid(15.0, 800)) / 2.0, av.y - 10.0), &ini, fid(15.0, 800), Color32::BLACK);
        if resp.clicked() { self.go(Page::Profile); }
        let _ = ctx;
    }
}

impl App {
    fn home_songs(&self) -> Vec<Track> {
        let mut out = Vec::new();
        for (_, items) in &self.home {
            for t in items {
                if !out.iter().any(|x: &Track| x.id == t.id) { out.push(t.clone()); }
            }
        }
        out
    }
    fn recent_tracks(&self) -> Vec<(Track, u32)> {
        if !self.store.history.is_empty() {
            return self.store.history.iter().map(|h| (h.track.clone(), h.count)).collect();
        }
        self.home_songs().into_iter().take(12).map(|t| (t, 0)).collect()
    }
    fn cover_base(&self) -> Color32 {
        if let Some(c) = &self.current {
            if let Some(col) = self.cover_avg.get(&c.thumb) { return *col; }
        }
        Color32::from_rgb(0x6b, 0x34, 0x2c)
    }

    fn dedupe_tracks(&self, pools: Vec<Vec<Track>>) -> Vec<Track> {
        let mut out: Vec<Track> = Vec::new();
        for pool in pools {
            for t in pool {
                if !t.id.is_empty() && !out.iter().any(|x| x.id == t.id) { out.push(t); }
            }
        }
        out
    }
    fn seeded_shuffle(&self, mut v: Vec<Track>, seed: u64) -> Vec<Track> {
        // xorshift deterministik: Daily Mix sama sepanjang hari
        let mut x = seed | 1;
        for i in (1..v.len()).rev() {
            x ^= x << 13; x ^= x >> 7; x ^= x << 17;
            let j = (x % (i as u64 + 1)) as usize;
            v.swap(i, j);
        }
        v
    }
    fn top_song_tracks(&self, n: usize) -> Vec<(Track, u64)> {
        self.store.top_songs(n).into_iter().map(|(id, st)| {
            (Track { id, title: st.title, artist: st.artist, thumb: st.thumb, dur: 0.0, file: String::new() },
             st.plays)
        }).collect()
    }
    /// 6. Mix personal / Daily Mix / daylist dari stats+history+favorit+home.
    fn mixes(&self) -> Vec<(String, String, Vec<Track>)> {
        use chrono::{Datelike, Timelike};
        let now = chrono::Local::now();
        let day_seed = (now.year() as u64) * 10000 + (now.month() as u64) * 100 + now.day() as u64;
        let top: Vec<Track> = self.top_song_tracks(30).into_iter().map(|(t, _)| t).collect();
        let hist: Vec<Track> = self.store.history.iter().map(|h| h.track.clone()).collect();
        let personal_pool = self.dedupe_tracks(vec![
            self.store.favorites.clone(), top.clone(), hist.clone()]);
        let daily_pool = self.dedupe_tracks(vec![
            top, hist.clone(), self.store.favorites.clone(), self.home_songs()]);
        let daypart = match now.hour() {
            0..=10 => "pagi ini", 11..=14 => "siang ini",
            15..=18 => "sore ini", _ => "malam ini",
        };
        let daylist_pool = self.dedupe_tracks(vec![hist, self.home_songs(), self.store.downloads.clone()]);
        vec![
            ("Mix Personal".into(), "Dari favorit & yang sering kamu putar".into(),
             personal_pool.into_iter().take(30).collect()),
            ("Daily Mix".into(), "Diracik ulang tiap hari untukmu".into(),
             self.seeded_shuffle(daily_pool, day_seed).into_iter().take(30).collect()),
            (format!("daylist — {}", daypart), "Suasana yang pas untuk sekarang".into(),
             self.seeded_shuffle(daylist_pool, day_seed * 7 + now.hour() as u64 / 4)
                 .into_iter().take(30).collect()),
        ]
    }
    fn mix_card(&mut self, ui: &mut egui::Ui, rect: Rect, title: &str, sub: &str,
                tracks: &[Track], pal: &Pal, salt: &str) {
        let p = ui.painter().clone();
        let resp = self.hit(ui, rect, format!("mix-{}", salt))
            .on_hover_text(format!("Buka daftar lagu {}", title));
        let hov = self.anim(ui, format!("mixhov-{}", salt), if resp.hovered() { 1.0 } else { 0.0 }, 0.18);
        let lift = if self.reduced_motion { 0.0 } else { 4.0 * hov };
        let scale = self.press_scale(ui, &format!("mix-{}", salt), resp.is_pointer_button_down_on());
        let r = Rect::from_center_size(Pos2::new(rect.center().x, rect.center().y - lift),
            rect.size() * scale);
        let base = tracks.first().and_then(|t| self.cover_avg.get(&t.thumb).copied())
            .unwrap_or(Color32::from_rgb(0x2a, 0x4a, 0x35));
        grad(&p, r, 10.0, darken(base, 0.25), pal.card);
        // kolase cover 2x2 kecil di kiri atas
        let cs = 34.0;
        for (i, t) in tracks.iter().take(4).enumerate() {
            let cov = Rect::from_min_size(
                Pos2::new(r.left() + 14.0 + (i % 2) as f32 * (cs + 3.0),
                          r.top() + 14.0 + (i / 2) as f32 * (cs + 3.0)), Vec2::splat(cs));
            self.cover(ui, cov, t, pal);
        }
        if tracks.is_empty() {
            icon(&p, Ic::Note, Pos2::new(r.left() + 50.0, r.top() + 50.0), 36.0, pal.muted);
        }
        let ty = r.top() + 14.0 + cs * 2.0 + 14.0;
        draw_text(&p, Pos2::new(r.left() + 14.0, ty),
            &trunc(&p, title, fid(17.0, 800), r.width() - 28.0), fid(17.0, 800), Color32::WHITE);
        draw_text(&p, Pos2::new(r.left() + 14.0, ty + 25.0),
            &trunc(&p, sub, fid(12.5, 400), r.width() - 28.0), fid(12.5, 400),
            Color32::from_rgba_unmultiplied(255, 255, 255, 190));
        draw_text(&p, Pos2::new(r.left() + 14.0, r.bottom() - 24.0),
            &format!("{} lagu", tracks.len()), fid(12.0, 600),
            Color32::from_rgba_unmultiplied(255, 255, 255, 170));
        // tombol play terpisah di pojok kartu: ini yang langsung memutar;
        // klik badan kartu membuka daftar lagunya dulu.
        let mut play_clicked = false;
        if !tracks.is_empty() {
            let c = Pos2::new(r.right() - 30.0, r.bottom() - 30.0
                + if hov > 0.05 { (1.0 - ease_out_back(hov)) * 14.0 } else { 0.0 });
            let pr = Rect::from_center_size(c, Vec2::splat(48.0));
            let presp = self.hit(ui, pr, format!("mix-card-play-{}", salt))
                .on_hover_text(format!("Putar {}", title));
            let show = hov.max(if presp.hovered() { 1.0 } else { 0.0 });
            if show > 0.05 {
                p.circle_filled(c, 22.0 * ease_out_back(show), pal.accent);
                if show > 0.5 { icon(&p, Ic::Play, c, 21.0, Color32::BLACK); }
            }
            play_clicked = presp.clicked();
        }
        if play_clicked {
            self.play_at_ctx(tracks.to_vec(), 0, title);
        } else if resp.clicked() {
            self.open_mix_detail(title, sub, tracks);
        }
    }
    fn section_head(&self, ui: &mut egui::Ui, title: &str, sub: &str, pal: &Pal) {
        let w = ui.available_width();
        let p = ui.painter().clone();
        let h = if sub.is_empty() { 36.0 } else { 56.0 };
        let (hr, _) = ui.allocate_exact_size(Vec2::new(w, h), Sense::hover());
        draw_text(&p, Pos2::new(hr.left(), hr.top()),
            &trunc(&p, title, fid(22.0, 800), w), fid(22.0, 800), pal.text);
        if !sub.is_empty() {
            draw_text(&p, Pos2::new(hr.left(), hr.top() + 31.0), sub, fid(13.5, 400), pal.muted);
        }
    }
    fn page_mix(&mut self, ui: &mut egui::Ui, pal: &Pal) {
        let w = ui.available_width();
        let p = ui.painter().clone();
        let (hr, _) = ui.allocate_exact_size(Vec2::new(w, 56.0), Sense::hover());
        draw_text(&p, Pos2::new(hr.left(), hr.top()), "Mix untukmu", fid(28.0, 900), pal.text);
        draw_text(&p, Pos2::new(hr.left(), hr.top() + 36.0),
            "Mix Personal, Daily Mix, dan daylist dari kebiasaan dengarmu",
            fid(13.5, 400), pal.muted);
        ui.add_space(14.0);
        let mixes = self.mixes();
        for (title, sub, tracks) in &mixes {
            ui.add_space(18.0);
            let (head, _) = ui.allocate_exact_size(Vec2::new(w, 52.0), Sense::hover());
            draw_text(&p, Pos2::new(head.left(), head.top()), title, fid(21.0, 800), pal.text);
            draw_text(&p, Pos2::new(head.left(), head.top() + 29.0),
                &format!("{} • {} lagu", sub, tracks.len()), fid(13.0, 400), pal.muted);
            if !tracks.is_empty() {
                let pr = Rect::from_min_size(Pos2::new(head.right() - 52.0, head.top()), Vec2::splat(48.0));
                let resp = self.hit(ui, pr, format!("mix-play-{}", title));
                p.circle_filled(pr.center(), if resp.hovered() { 25.0 } else { 24.0 }, pal.accent);
                icon(&p, Ic::Play, pr.center(), 22.0, Color32::BLACK);
                if resp.clicked() { self.play_at_ctx(tracks.clone(), 0, title); }
                let sr = Rect::from_min_size(Pos2::new(head.right() - 112.0, head.top()), Vec2::splat(48.0));
                let resp = self.hit(ui, sr, format!("mix-shuffle-{}", title));
                p.circle_stroke(sr.center(), 23.0, Stroke::new(1.2, pal.muted));
                icon(&p, Ic::Shuffle, sr.center(), 20.0, pal.text);
                if resp.clicked() {
                    self.store.shuffle = true;
                    self.store.save();
                    self.play_at_ctx(tracks.clone(), 0, title);
                }
            }
            if tracks.is_empty() {
                let (r, _) = ui.allocate_exact_size(Vec2::new(w, 28.0), Sense::hover());
                draw_text(&p, Pos2::new(r.left(), r.top()),
                    "Putar beberapa lagu dulu, mix akan terbentuk dari seleramu.",
                    fid(13.5, 400), pal.muted);
            }
            for t in tracks.iter().take(10) {
                self.track_row(ui, t, tracks, None, &fmt_t(t.dur), pal, "mix-page");
            }
            if tracks.len() > 10 {
                let (mr, _) = ui.allocate_exact_size(Vec2::new(w, 44.0), Sense::hover());
                let see = Rect::from_min_size(Pos2::new(mr.left(), mr.top() + 4.0), Vec2::new(190.0, 36.0));
                if self.pill(ui, see, &format!("Lihat semua {} lagu", tracks.len()),
                    pal.card2, pal.text, fid(13.5, 700), format!("mix-see-{}", title)) {
                    let (t2, s2, tr2) = (title.clone(), sub.clone(), tracks.clone());
                    self.open_mix_detail(&t2, &s2, &tr2);
                }
            }
        }
        ui.add_space(24.0);
    }
    fn page_home(&mut self, ui: &mut egui::Ui, pal: &Pal) {
        let w = ui.available_width();
        let p = ui.painter().clone();
        // hero
        let qlines0 = wrap2(&p, &self.quote.clone(), fid(16.0, 600), w - 48.0);
        let hero_h = 26.0 + 17.0 + 4.0 + 40.0 + 8.0 + qlines0.len() as f32 * 23.0 + 22.0;
        let (hero, _) = ui.allocate_exact_size(Vec2::new(w, hero_h), Sense::hover());
        let base = self.cover_base();
        grad_v(&p, hero, 12.0, if pal.light { mix(base, pal.panel, 0.96) } else { mix(darken(base, 0.05), pal.panel, 0.22) }, pal.panel);
        self.cover_blur_bg(ui, hero, 12.0, 110);
        if pal.light { grad_v(&p, hero, 12.0, Color32::from_rgba_unmultiplied(255,255,255,235), Color32::from_rgba_unmultiplied(255,255,255,250)); }
        else { grad_v(&p, hero, 12.0, Color32::from_rgba_unmultiplied(18,18,18,34), Color32::from_rgba_unmultiplied(18,18,18,150)); }
        let now = chrono::Local::now();
        let days = ["Senin", "Selasa", "Rabu", "Kamis", "Jumat", "Sabtu", "Minggu"];
        let months = ["Januari", "Februari", "Maret", "April", "Mei", "Juni", "Juli",
            "Agustus", "September", "Oktober", "November", "Desember"];
        use chrono::Datelike;
        use chrono::Timelike;
        let date = format!("{}, {} {}", days[now.weekday().num_days_from_monday() as usize],
            now.day(), months[(now.month() - 1) as usize]);
        let greet = match now.hour() {
            0..=10 => "Selamat pagi", 11..=14 => "Selamat siang",
            15..=18 => "Selamat sore", _ => "Selamat malam",
        };
        draw_text(&p, Pos2::new(hero.left() + 24.0, hero.top() + 26.0), &date, fid(13.0, 600),
            pal.muted);
        draw_text(&p, Pos2::new(hero.left() + 24.0, hero.top() + 47.0), greet, fid(34.0, 800), pal.text);
        for (i, l) in qlines0.iter().enumerate() {
            draw_text(&p, Pos2::new(hero.left() + 24.0, hero.top() + 95.0 + i as f32 * 23.0),
                l, fid(16.0, 600), pal.muted);
        }
        ui.add_space(20.0);
        // chips
        let (chip_row, _) = ui.allocate_exact_size(Vec2::new(w, 32.0), Sense::hover());
        let chips = ["Semua", "Favorit", "Playlist", "Unduhan"];
        let mut cx = chip_row.left();
        for (i, c) in chips.iter().enumerate() {
            let cw = text_w(&p, c, fid(13.0, 600)) + 28.0;
            let r = Rect::from_min_size(Pos2::new(cx, chip_row.top()), Vec2::new(cw, 32.0));
            let active = self.chip == i;
            if self.pill(ui, r, c,
                if active { pal.text } else { pal.card2 },
                if active { pal.panel } else { pal.text },
                fid(13.0, 600), format!("chip-{}", i)) {
                self.chip = i;
            }
            cx += cw + 8.0;
        }
        ui.add_space(22.0);
        // grid 6
        let grid: Vec<Track> = match self.chip {
            1 => self.store.favorites.iter().take(6).cloned().collect(),
            2 => self.store.playlists.iter().flat_map(|pl| pl.tracks.clone()).take(6).collect(),
            3 => self.store.downloads.iter().take(6).cloned().collect(),
            _ => {
                let mut g: Vec<Track> = self.recent_tracks().into_iter().map(|(t, _)| t).take(6).collect();
                if g.len() < 6 {
                    for t in self.home_songs() {
                        if g.len() >= 6 { break; }
                        if !g.iter().any(|x| x.id == t.id) { g.push(t); }
                    }
                }
                g
            }
        };
        if self.home_loading && grid.is_empty() {
            ui.add_space(30.0);
            let (r, _) = ui.allocate_exact_size(Vec2::new(w, 30.0), Sense::hover());
            draw_text(&p, Pos2::new(r.left(), r.top()), "Memuat lagu untukmu…", fid(15.0, 600), pal.muted);
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(200));
        } else if grid.is_empty() {
            let msg = match self.chip {
                1 => "Belum ada favorit. Ketuk hati di lagu untuk menyukai.",
                2 => "Belum ada playlist. Buat di Koleksi Kamu.",
                3 => "Belum ada unduhan. Ketuk ikon unduh di lagu.",
                _ => "Belum ada lagu. Coba Cari.",
            };
            let (r, _) = ui.allocate_exact_size(Vec2::new(w, 30.0), Sense::hover());
            draw_text(&p, Pos2::new(r.left(), r.top()), msg, fid(14.0, 400), pal.muted);
        } else {
            let cols = 3usize;
            let gap = 8.0;
            let cw = (w - gap * (cols as f32 - 1.0)) / cols as f32;
            let rows = (grid.len() + cols - 1) / cols;
            let (grid_rect, _) = ui.allocate_exact_size(
                Vec2::new(w, rows as f32 * 56.0 + (rows - 1) as f32 * gap), Sense::hover());
            for (i, t) in grid.iter().enumerate() {
                let col = (i % cols) as f32;
                let row = (i / cols) as f32;
                let r = Rect::from_min_size(
                    Pos2::new(grid_rect.left() + col * (cw + gap), grid_rect.top() + row * (56.0 + gap)),
                    Vec2::new(cw, 56.0));
                let resp = self.hit(ui, r, format!("grid-{}-{}", i, t.id));
                let bg = if resp.hovered() { pal.card2 } else { pal.card };
                rrect(&p, r, 6.0, bg);
                let cov = Rect::from_min_size(r.min, Vec2::splat(56.0));
                self.cover(ui, cov, t, pal);
                let active = self.current.as_ref().map(|c| &c.id) == Some(&t.id);
                let lines = wrap2(&p, &t.title, fid(14.0, 600), cw - 56.0 - 24.0);
                let ty = r.center().y - lines.len() as f32 * 9.0;
                for (li, l) in lines.iter().enumerate() {
                    draw_text(&p, Pos2::new(r.left() + 68.0, ty + li as f32 * 18.0), l,
                        fid(14.0, 600), pal.text);
                }
                if resp.hovered() { self.hover_prefetch(t); }
                let anim = self.anim(ui, format!("grid-play-{}-{}", i, t.id),
                    if resp.hovered() { 1.0 } else { 0.0 }, 0.18);
                if anim > 0.02 {
                    let c = Pos2::new(r.right() - 26.0, r.center().y + (1.0 - ease_out_back(anim)) * 10.0);
                    p.circle_filled(c, 18.0 * ease_out_back(anim), pal.accent);
                    if anim > 0.45 {
                        self.play_pause_icon(ui, c, 18.0,
                            active && self.player.snapshot().playing, Color32::BLACK,
                            &format!("grid-{}-{}", i, t.id));
                    }
                }
                if resp.clicked() {
                    if active { self.toggle_play(); }
                    else { self.play_track_ctx(t.clone(), grid.clone()); }
                }
            }
        }
        ui.add_space(28.0);
        // Baru diputar + Mix
        let recent = self.recent_tracks();
        let recent_tracks: Vec<Track> = recent.iter().map(|(t, _)| t.clone()).collect();
        let (head, _) = ui.allocate_exact_size(Vec2::new(w, 56.0), Sense::hover());
        draw_text(&p, Pos2::new(head.left(), head.top()), "Baru diputar", fid(23.0, 800), pal.text);
        draw_text(&p, Pos2::new(head.left(), head.top() + 32.0),
            "Lanjut dari terakhir kamu dengar", fid(13.5, 400), pal.muted);
        let acak_r = Rect::from_min_size(Pos2::new(head.right() - 108.0, head.top() + 2.0), Vec2::new(108.0, 48.0));
        let putar_r = Rect::from_min_size(Pos2::new(head.right() - 108.0 - 12.0 - 168.0, head.top() + 2.0),
            Vec2::new(168.0, 48.0));
        let resp = self.hit(ui, putar_r, "mix-play".into());
        rrect(&p, putar_r, 24.0, if resp.hovered() { mix(pal.accent, Color32::WHITE, 0.1) } else { pal.accent });
        icon(&p, Ic::Play, Pos2::new(putar_r.left() + 34.0, putar_r.center().y), 18.0, Color32::BLACK);
        draw_text(&p, Pos2::new(putar_r.left() + 50.0, putar_r.center().y - 10.0),
            "Putar semua", fid(15.0, 800), Color32::BLACK);
        if resp.clicked() && !recent_tracks.is_empty() {
            self.play_at(recent_tracks.clone(), 0);
        }
        let resp = self.hit(ui, acak_r, "mix-shuffle".into());
        rrect_stroke(&p, acak_r, 24.0, Stroke::new(1.2, pal.muted));
        icon(&p, Ic::Shuffle, Pos2::new(acak_r.left() + 26.0, acak_r.center().y), 18.0, pal.text);
        draw_text(&p, Pos2::new(acak_r.left() + 42.0, acak_r.center().y - 10.0), "Acak", fid(15.0, 700), pal.text);
        if resp.clicked() && !recent_tracks.is_empty() {
            self.store.shuffle = true;
            self.store.save();
            let idx = (std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos()).unwrap_or(0) % recent_tracks.len() as u128) as usize;
            self.play_at(recent_tracks.clone(), idx);
        }
        ui.add_space(6.0);
        for (t, count) in recent.iter().take(10) {
            let right = if *count > 0 { format!("{}×", count) } else { fmt_t(t.dur) };
            self.track_row(ui, t, &recent_tracks, None, &right, pal, "recent");
        }
        // Mix personal / Daily Mix / daylist
        ui.add_space(26.0);
        self.section_head(ui, "Mix untukmu", "Mix Personal, Daily Mix & daylist dari seleramu", pal);
        let mixes = self.mixes();
        let (mix_rect, _) = ui.allocate_exact_size(Vec2::new(w, 196.0), Sense::hover());
        let gap = 12.0;
        let cw = (w - gap * 2.0) / 3.0;
        for (i, (title, sub, tracks)) in mixes.iter().enumerate() {
            let r = Rect::from_min_size(
                Pos2::new(mix_rect.left() + i as f32 * (cw + gap), mix_rect.top()),
                Vec2::new(cw, 196.0));
            self.mix_card(ui, r, title, sub, tracks, pal, &format!("home-{}", i));
        }
        let (mr, _) = ui.allocate_exact_size(Vec2::new(w, 40.0), Sense::hover());
        let see = Rect::from_min_size(Pos2::new(mr.left(), mr.top() + 4.0), Vec2::new(170.0, 36.0));
        if self.pill(ui, see, "Lihat semua mix", pal.card2, pal.text, fid(13.5, 700), "mix-see-all".into()) {
            self.go(Page::Mix);
        }
        // Sering diputar (statistik)
        let top = self.top_song_tracks(8);
        if !top.is_empty() {
            ui.add_space(20.0);
            self.section_head(ui, "Sering diputar", "Yang paling sering kamu dengar", pal);
            let top_tracks: Vec<Track> = top.iter().map(|(t, _)| t.clone()).collect();
            for (t, plays) in &top {
                self.track_row(ui, t, &top_tracks, None, &format!("{}×", plays), pal, "home-top");
            }
        }
        // Jump back in: tersimpan + terakhir diputar
        let saved = self.store.saved.clone();
        if !saved.is_empty() || !recent_tracks.is_empty() {
            ui.add_space(20.0);
            self.section_head(ui, "Jump back in", "Lanjut ke yang terakhir kamu buka", pal);
            for sv in saved.iter().take(4) {
                let e = Entity { kind: sv.kind.clone(), title: sv.title.clone(),
                    subtitle: sv.subtitle.clone(), thumb: sv.thumb.clone(),
                    browse_id: sv.browse_id.clone(), params: String::new(), track: None };
                self.entity_row(ui, &e, pal, "jump-saved");
            }
            for t in recent_tracks.iter().take(4) {
                self.track_row(ui, t, &recent_tracks, None, &fmt_t(t.dur), pal, "jump-recent");
            }
        }
        // Mood & kategori (Browse all)
        if !self.moods.is_empty() {
            ui.add_space(20.0);
            self.section_head(ui, "Jelajahi mood & genre", "Browse all kategori untukmu", pal);
            let moods = self.moods.clone();
            for (gtitle, cats) in &moods {
                if !gtitle.is_empty() {
                    let (hr, _) = ui.allocate_exact_size(Vec2::new(w, 30.0), Sense::hover());
                    draw_text(&p, Pos2::new(hr.left(), hr.top()), gtitle, fid(16.0, 800), pal.text);
                }
                // pill kategori membungkus (wrap)
                let mut cx = 0.0f32;
                let mut row_top: Option<f32> = None;
                for cat in cats.iter().take(24) {
                    let cw2 = text_w(&p, &cat.title, fid(13.5, 700)) + 30.0;
                    if cx > 0.0 && cx + cw2 > w { cx = 0.0; row_top = None; }
                    if row_top.is_none() {
                        let (r, _) = ui.allocate_exact_size(Vec2::new(w, 44.0), Sense::hover());
                        row_top = Some(r.top());
                    }
                    let r = Rect::from_min_size(Pos2::new(ui.min_rect().left() + cx, row_top.unwrap()),
                        Vec2::new(cw2, 36.0));
                    // warna kategori bila ada di subtitle? pakai card2 + aksen hover
                    if self.pill(ui, r, &cat.title.clone(), pal.card2, pal.text,
                        fid(13.5, 700), format!("mood-{}-{}-{}", r.top() as i32, r.left() as i32, cat.browse_id)) {
                        self.open_browse(cat);
                    }
                    cx += cw2 + 10.0;
                }
                ui.add_space(8.0);
            }
        }
        // bagian home lain
        let home = self.home.clone();
        let home_ent = self.home_entities.clone();
        if !home_ent.is_empty() {
            for (title, items) in home_ent.iter().take(4) {
                if title.is_empty() { continue; }
                ui.add_space(22.0);
                let (hr, _) = ui.allocate_exact_size(Vec2::new(w, 34.0), Sense::hover());
                draw_text(&p, Pos2::new(hr.left(), hr.top()),
                    &trunc(&p, title, fid(21.0, 800), w), fid(21.0, 800), pal.text);
                let ctx_tracks: Vec<Track> = items.iter().filter_map(|e| e.track.clone()).collect();
                for e in items.iter().take(6) {
                    match &e.track {
                        Some(t) if e.kind == "song" || e.kind == "video" => {
                            self.track_row(ui, t, &ctx_tracks, None, &fmt_t(t.dur), pal, "home-sec");
                        }
                        _ => self.entity_row(ui, e, pal, "home-sec"),
                    }
                }
            }
        } else {
            for (title, items) in home.iter().take(4) {
                if title.is_empty() { continue; }
                ui.add_space(22.0);
                let (hr, _) = ui.allocate_exact_size(Vec2::new(w, 34.0), Sense::hover());
                draw_text(&p, Pos2::new(hr.left(), hr.top()),
                    &trunc(&p, title, fid(21.0, 800), w), fid(21.0, 800), pal.text);
                for t in items.iter().take(6) {
                    let right = fmt_t(t.dur);
                    self.track_row(ui, t, items, None, &right, pal, "home-sec");
                }
            }
        }
        ui.add_space(24.0);
    }

    fn page_search(&mut self, ui: &mut egui::Ui, pal: &Pal) {
        let w = ui.available_width();
        let p = ui.painter().clone();
        let (hr, _) = ui.allocate_exact_size(Vec2::new(w, 40.0), Sense::hover());
        draw_text(&p, Pos2::new(hr.left(), hr.top()), "Cari", fid(28.0, 900), pal.text);
        // tidak ada kotak cari kedua di sini: satu-satunya kotak cari ada
        // di topbar ("Mau dengar apa?"), hasil muncul otomatis saat mengetik.
        if !self.voice_status.is_empty() {
            ui.add_space(2.0);
            let (r, _) = ui.allocate_exact_size(Vec2::new(w, 22.0), Sense::hover());
            draw_text(&p, Pos2::new(r.left() + 4.0, r.top()),
                &trunc(&p, &self.voice_status.clone(), fid(13.0, 600), w - 8.0),
                fid(13.0, 600), pal.muted);
        }
        ui.add_space(12.0);
        // filter chips
        let filters = [("all", "Semua"), ("songs", "Lagu"), ("videos", "Video"),
            ("albums", "Album"), ("artists", "Artis"), ("playlists", "Playlist")];
        let (chip_row, _) = ui.allocate_exact_size(Vec2::new(w, 36.0), Sense::hover());
        let mut cx = chip_row.left();
        for (key, label) in filters {
            let cw = text_w(&p, label, fid(13.5, 700)) + 28.0;
            if cx + cw > chip_row.right() { break; }
            let r = Rect::from_min_size(Pos2::new(cx, chip_row.top()), Vec2::new(cw, 34.0));
            let active = self.search_filter == key;
            if self.pill(ui, r, label,
                if active { Color32::WHITE } else { pal.card2 },
                if active { pal.panel } else { pal.text },
                fid(13.5, 700), format!("chip-search-{}", key)) {
                self.search_filter = key.to_string();
                if !self.search_q.trim().is_empty() { self.do_search(); }
            }
            cx += cw + 8.0;
        }
        ui.add_space(12.0);
        if self.search_loading {
            let (r, _) = ui.allocate_exact_size(Vec2::new(w, 28.0), Sense::hover());
            draw_text(&p, Pos2::new(r.left(), r.top()), "Mencari…", fid(14.5, 600), pal.muted);
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(200));
        }
        // koreksi typo
        if let Some(c) = self.search_corrected.clone() {
            let (r, _) = ui.allocate_exact_size(Vec2::new(w, 30.0), Sense::hover());
            draw_text(&p, Pos2::new(r.left(), r.top()),
                &format!("Menampilkan hasil untuk \"{}\"", c), fid(14.0, 600), pal.muted);
        }
        if let Some(d) = self.search_did.clone() {
            let (r, _) = ui.allocate_exact_size(Vec2::new(w, 36.0), Sense::hover());
            draw_text(&p, Pos2::new(r.left(), r.top() + 6.0), "Maksud kamu:", fid(14.0, 600), pal.muted);
            let bw = text_w(&p, &d, fid(14.0, 700)) + 28.0;
            let br = Rect::from_min_size(Pos2::new(r.left() + 104.0, r.top()), Vec2::new(bw, 34.0));
            if self.pill(ui, br, &d.clone(), pal.card2, pal.accent, fid(14.0, 700), "search-didyoumean".into()) {
                self.search_q = d;
                self.search_did = None;
                self.do_search();
            }
        }
        // saran (teks + entitas langsung)
        if self.search_dirty_at.is_some() && !self.suggest_items.is_empty() {
            for (sugi, item) in self.suggest_items.clone().into_iter().enumerate() {
                if let Some(e) = &item.entity {
                    if e.track.is_some() || !e.browse_id.is_empty() {
                        match &e.track {
                            Some(t) if e.kind == "song" || e.kind == "video" => {
                                self.track_row(ui, t, std::slice::from_ref(t), None,
                                    &fmt_t(t.dur), pal, "suggest");
                            }
                            _ => self.entity_row(ui, e, pal, "suggest"),
                        }
                        continue;
                    }
                }
                let (r, _) = ui.allocate_exact_size(Vec2::new(w, 44.0), Sense::hover());
                let resp = self.hit(ui, r, format!("sug-{}-{}", sugi, item.text));
                if resp.hovered() { rrect(&p, r, 6.0, pal.card); }
                icon(&p, Ic::Search, Pos2::new(r.left() + 20.0, r.center().y), 18.0, pal.muted);
                draw_text(&p, Pos2::new(r.left() + 44.0, r.center().y - 10.0),
                    &trunc(&p, &item.text, fid(15.0, 600), w - 60.0), fid(15.0, 600), pal.text);
                if resp.clicked() {
                    self.search_q = item.text.clone();
                    self.suggest.clear();
                    self.suggest_items.clear();
                    self.do_search();
                }
            }
        }
        // hasil teratas (kartu besar)
        if let Some(top) = self.search_top.clone() {
            ui.add_space(8.0);
            self.section_head(ui, "Hasil teratas", "", pal);
            let (r, _) = ui.allocate_exact_size(Vec2::new(w, 104.0), Sense::hover());
            let resp = self.hit(ui, r, format!("entity-top-{}", top.browse_id))
                .on_hover_text(format!("Buka {} {}", top.kind_label(), top.title));
            let hov = self.anim(ui, "top-hov".into(), if resp.hovered() { 1.0 } else { 0.0 }, 0.18);
            rrect(&p, r, 10.0, mix(pal.card, pal.card2, 0.4 + 0.5 * hov));
            let cov = Rect::from_min_size(Pos2::new(r.left() + 14.0, r.top() + 14.0), Vec2::splat(76.0));
            let tt = top.as_track();
            self.cover_fx(ui, cov, &tt, pal, 1.0 + 0.03 * hov, 1.0);
            draw_text(&p, Pos2::new(r.left() + 106.0, r.top() + 18.0),
                &trunc(&p, &top.title, fid(20.0, 800), w - 220.0), fid(20.0, 800), pal.text);
            let sub = display_subtitle(top.kind_label(), &top.subtitle);
            draw_text(&p, Pos2::new(r.left() + 106.0, r.top() + 50.0),
                &trunc(&p, &sub, fid(13.5, 400), w - 220.0), fid(13.5, 400), pal.muted);
            if hov > 0.05 {
                let c = Pos2::new(r.right() - 40.0, r.center().y + (1.0 - ease_out_back(hov)) * 12.0);
                p.circle_filled(c, 24.0 * ease_out_back(hov), pal.accent);
                if hov > 0.5 { icon(&p, Ic::Play, c, 22.0, Color32::BLACK); }
            }
            if resp.clicked() {
                let ctx_tracks: Vec<Track> = self.search_entities.iter()
                    .flat_map(|(_, i)| i.iter().filter_map(|e| e.track.clone())).collect();
                self.open_entity(&top, &ctx_tracks);
            }
        }
        // hasil per bagian (lagu + entitas)
        let res = self.search_entities.clone();
        for (title, items) in &res {
            if title == "Top result" { continue; }
            ui.add_space(16.0);
            let label = if title == "Results" { "Lagu".to_string() } else { title.clone() };
            self.section_head(ui, &label, "", pal);
            let ctx_tracks: Vec<Track> = items.iter().filter_map(|e| e.track.clone()).collect();
            for e in items.iter().take(20) {
                match &e.track {
                    Some(t) if e.kind == "song" || e.kind == "video" || e.browse_id.is_empty() => {
                        self.track_row(ui, t, &ctx_tracks, None, &fmt_t(t.dur), pal, "search");
                    }
                    _ => self.entity_row(ui, e, pal, "search"),
                }
            }
        }
        // riwayat pencarian + kosong
        if res.is_empty() && self.suggest_items.is_empty() && !self.search_loading {
            let hist = self.store.search_history.clone();
            if !hist.is_empty() && self.search_q.trim().is_empty() {
                ui.add_space(6.0);
                let (hr, _) = ui.allocate_exact_size(Vec2::new(w, 36.0), Sense::hover());
                draw_text(&p, Pos2::new(hr.left(), hr.top()), "Pencarian terakhir", fid(18.0, 800), pal.text);
                let clear_r = Rect::from_min_size(Pos2::new(hr.right() - 150.0, hr.top()), Vec2::new(150.0, 34.0));
                if self.pill(ui, clear_r, "Hapus semua", pal.card2, pal.text,
                    fid(13.0, 700), "search-hist-clear".into()) {
                    self.store.clear_search_history();
                    self.store.save();
                }
                for (hi, q) in hist.iter().enumerate() {
                    let (r, _) = ui.allocate_exact_size(Vec2::new(w, 46.0), Sense::hover());
                    let resp = self.hit(ui, r, format!("sug-hist-{}-{}", hi, q));
                    if resp.hovered() { rrect(&p, r, 6.0, pal.card); }
                    icon(&p, Ic::Clock, Pos2::new(r.left() + 20.0, r.center().y), 18.0, pal.muted);
                    draw_text(&p, Pos2::new(r.left() + 44.0, r.center().y - 10.0),
                        &trunc(&p, q, fid(15.0, 600), w - 110.0), fid(15.0, 600), pal.text);
                    let mut del = false;
                    if resp.hovered() {
                        del = self.icon_btn(ui, Pos2::new(r.right() - 24.0, r.center().y), 15.0,
                            Ic::X, pal.muted, None, format!("search-hist-del-{}-{}", hi, q));
                    }
                    if del {
                        self.store.remove_search(q);
                        self.store.save();
                    } else if resp.clicked() {
                        self.search_q = q.clone();
                        self.do_search();
                    }
                }
            } else {
                ui.add_space(10.0);
                let (r, _) = ui.allocate_exact_size(Vec2::new(w, 60.0), Sense::hover());
                draw_text(&p, Pos2::new(r.left(), r.top()),
                    "Ketik nama lagu atau artis di kotak cari di atas.", fid(14.5, 400), pal.muted);
                draw_text(&p, Pos2::new(r.left(), r.top() + 24.0),
                    "Hasilnya muncul otomatis. Contoh: Diana Sastra, Negoro Angin.", fid(14.5, 400), pal.muted);
            }
        }
        ui.add_space(24.0);
    }

    fn page_charts(&mut self, ui: &mut egui::Ui, pal: &Pal) {
        let w = ui.available_width();
        let p = ui.painter().clone();
        let (hr, _) = ui.allocate_exact_size(Vec2::new(w, 44.0), Sense::hover());
        draw_text(&p, Pos2::new(hr.left(), hr.top()), "Tangga Lagu", fid(28.0, 900), pal.text);
        draw_text(&p, Pos2::new(hr.left(), hr.top() + 36.0), "Lagu teratas saat ini",
            fid(13.5, 400), pal.muted);
        let all: Vec<Track> = self.charts.iter().flat_map(|(_, i)| i.clone()).collect();
        if !all.is_empty() {
            let pr = Rect::from_min_size(Pos2::new(hr.right() - 52.0, hr.top()), Vec2::splat(48.0));
            let resp = self.hit(ui, pr, "charts-play-all".into());
            p.circle_filled(pr.center(), if resp.hovered() { 25.0 } else { 24.0 }, pal.accent);
            icon(&p, Ic::Play, pr.center(), 22.0, Color32::BLACK);
            if resp.clicked() { self.play_at_ctx(all.clone(), 0, "Tangga Lagu"); }
        }
        ui.add_space(18.0);
        if self.charts_loading {
            let (r, _) = ui.allocate_exact_size(Vec2::new(w, 28.0), Sense::hover());
            draw_text(&p, Pos2::new(r.left(), r.top()), "Memuat tangga lagu…", fid(14.5, 600), pal.muted);
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(200));
        }
        let charts = self.charts.clone();
        for (title, items) in &charts {
            if !title.is_empty() {
                ui.add_space(14.0);
                let (hr, _) = ui.allocate_exact_size(Vec2::new(w, 32.0), Sense::hover());
                draw_text(&p, Pos2::new(hr.left(), hr.top()),
                    &trunc(&p, title, fid(20.0, 800), w), fid(20.0, 800), pal.text);
            }
            for (i, t) in items.iter().enumerate() {
                let right = fmt_t(t.dur);
                self.track_row(ui, t, items, Some(i + 1), &right, pal, "charts");
            }
        }
        ui.add_space(24.0);
    }

    /// Satu baris antrean: drag untuk urut, naik/turun, hapus, badge user.
    fn queue_row(&mut self, ui: &mut egui::Ui, idx: usize, pal: &Pal, salt: &str) {
        let Some(t) = self.queue.get(idx).cloned() else { return; };
        let is_user = self.q_user.get(idx).copied().unwrap_or(false);
        let w = ui.available_width();
        let (rect, _) = ui.allocate_exact_size(Vec2::new(w, 64.0), Sense::hover());
        let p = ui.painter().clone();
        let dragging = self.drag_queue_from == Some(idx);
        if dragging {
            rrect(&p, rect, 8.0, pal.card2);
            rrect_stroke(&p, rect, 8.0, Stroke::new(1.2, pal.accent));
        }
        // area drag di kiri (handle) + klik baris untuk putar
        let handle = Rect::from_min_size(rect.min, Vec2::new(30.0, 64.0));
        let hresp = ui.interact(handle, egui::Id::new(format!("qdrag-{}-{}", salt, idx)),
            Sense::click_and_drag()).on_hover_text("Seret untuk mengubah urutan");
        icon(&p, Ic::Drag, handle.center(), 18.0, if hresp.hovered() || dragging { pal.text } else { pal.muted });
        if hresp.drag_started() { self.drag_queue_from = Some(idx); }
        if hresp.dragged() {
            if let Some(pos) = hresp.interact_pointer_pos() {
                let dy = pos.y - rect.center().y;
                let steps = (dy / 64.0).round() as i64;
                if steps != 0 {
                    let from = self.drag_queue_from.unwrap_or(idx);
                    let to = (from as i64 + steps).clamp((self.qidx + 1) as i64,
                        (self.queue.len() - 1) as i64) as usize;
                    if to != from {
                        self.queue_move(from, to);
                        self.drag_queue_from = Some(to);
                    }
                }
            }
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(30));
        }
        if hresp.drag_stopped() { self.drag_queue_from = None; }
        let body = Rect::from_min_max(Pos2::new(rect.left() + 30.0, rect.top()), rect.max);
        let resp = self.hit(ui, body, format!("row-{}-{}-{}", salt, rect.top() as i32, t.id))
            .on_hover_text(format!("Putar {} — {}", t.title, t.artist));
        if resp.hovered() && !dragging {
            rrect(&p, body, 6.0, if pal.bg == Color32::BLACK {
                Color32::from_rgba_unmultiplied(255, 255, 255, 12)
            } else { pal.card });
            self.hover_prefetch(&t);
        }
        let cov = Rect::from_min_size(Pos2::new(rect.left() + 38.0, rect.top() + 8.0), Vec2::splat(48.0));
        self.cover(ui, cov, &t, pal);
        let tx = cov.right() + 12.0;
        let maxw = rect.right() - tx - 190.0;
        draw_text(&p, Pos2::new(tx, rect.top() + 9.0),
            &trunc(&p, &t.title, fid(15.0, 600), maxw), fid(15.0, 600), pal.text);
        let sub = if is_user { format!("Antrean kamu • {}", t.artist) } else { t.artist.clone() };
        draw_text(&p, Pos2::new(tx, rect.top() + 32.0),
            &trunc(&p, &sub, fid(13.0, 400), maxw), fid(13.0, 400),
            if is_user { pal.accent } else { pal.muted });
        let dur = fmt_t(t.dur);
        if dur != "0:00" {
            draw_text(&p, Pos2::new(rect.right() - 168.0 - text_w(&p, &dur, fid(13.0, 400)),
                rect.center().y - 8.0), &dur, fid(13.0, 400), pal.muted);
        }
        let cy = rect.center().y;
        let mut act: Option<&str> = None;
        if self.icon_btn(ui, Pos2::new(rect.right() - 132.0, cy), 15.0, Ic::Up, pal.muted, None,
            format!("q-up-{}-{}", salt, idx)) { act = Some("up"); }
        if self.icon_btn(ui, Pos2::new(rect.right() - 98.0, cy), 15.0, Ic::Down, pal.muted, None,
            format!("q-down-{}-{}", salt, idx)) { act = Some("down"); }
        if self.icon_btn(ui, Pos2::new(rect.right() - 64.0, cy), 15.0, Ic::Trash, pal.muted, None,
            format!("q-del-{}-{}", salt, idx)) { act = Some("del"); }
        if self.icon_btn(ui, Pos2::new(rect.right() - 28.0, cy), 15.0, Ic::Dots, pal.muted, None,
            format!("dots-{}-{}-{}", salt, rect.top() as i32, t.id)) { act = Some("menu"); }
        let long = self.long_press_menu(ui, &resp, &t, Some(idx), None);
        match act {
            Some("up") => { if idx > self.qidx + 1 { self.queue_move(idx, idx - 1); } }
            Some("down") => { if idx + 1 < self.queue.len() { self.queue_move(idx, idx + 1); } }
            Some("del") => self.queue_remove(idx),
            Some("menu") => self.open_menu(t.clone(), Pos2::new(rect.right() - 250.0, cy + 18.0),
                Some(idx), None),
            _ => {
                if resp.secondary_clicked() {
                    let pos = resp.interact_pointer_pos().unwrap_or(rect.center());
                    self.open_menu(t.clone(), pos, Some(idx), None);
                } else if resp.clicked() && !long {
                    let q = self.queue.clone();
                    let flags = self.q_user.clone();
                    self.play_at(q, idx);
                    self.q_user = flags;
                    self.persist_queue();
                }
            }
        }
    }
    fn queue_list(&mut self, ui: &mut egui::Ui, pal: &Pal, salt: &str) {
        let w = ui.available_width();
        let p = ui.painter().clone();
        if let Some(cur) = self.current.clone() {
            let (hr, _) = ui.allocate_exact_size(Vec2::new(w, 26.0), Sense::hover());
            draw_text(&p, Pos2::new(hr.left(), hr.top()),
                &format!("SEDANG DIPUTAR{}", if self.q_context.is_empty() { String::new() }
                    else { format!(" • {}", self.q_context) }),
                fid(11.5, 700), pal.muted);
            let q = self.queue.clone();
            self.track_row(ui, &cur, &q, None, &fmt_t(cur.dur), pal, salt);
            ui.add_space(12.0);
            let upcoming: Vec<usize> = (self.qidx + 1..self.queue.len()).collect();
            let user_count = upcoming.iter()
                .filter(|&&i| self.q_user.get(i).copied().unwrap_or(false)).count();
            let (hr, _) = ui.allocate_exact_size(Vec2::new(w, 26.0), Sense::hover());
            draw_text(&p, Pos2::new(hr.left(), hr.top()),
                &format!("BERIKUTNYA{}", if user_count > 0 {
                    format!(" • {} dari antrean kamu", user_count) } else { String::new() }),
                fid(11.5, 700), pal.muted);
            if upcoming.is_empty() {
                let (r, _) = ui.allocate_exact_size(Vec2::new(w, 44.0), Sense::hover());
                draw_text(&p, Pos2::new(r.left(), r.top()),
                    "Antrean kosong.", fid(14.0, 400), pal.muted);
                draw_text(&p, Pos2::new(r.left(), r.top() + 21.0),
                    if self.store.autoplay { "Autoplay radio nyala: lagu setipe akan lanjut." }
                    else { "Nyalakan Autoplay radio agar lagu setipe lanjut." },
                    fid(13.0, 400), pal.muted);
            }
            for idx in upcoming {
                self.queue_row(ui, idx, pal, salt);
            }
            if self.qidx > 0 {
                ui.add_space(14.0);
                let (hr, _) = ui.allocate_exact_size(Vec2::new(w, 26.0), Sense::hover());
                draw_text(&p, Pos2::new(hr.left(), hr.top()), "SUDAH DIPUTAR", fid(11.5, 700), pal.muted);
                let prev: Vec<Track> = self.queue.iter().take(self.qidx).cloned().collect();
                for t in &prev {
                    self.track_row(ui, t, &q, None, &fmt_t(t.dur), pal, salt);
                }
            }
        } else {
            let (r, _) = ui.allocate_exact_size(Vec2::new(w, 30.0), Sense::hover());
            draw_text(&p, Pos2::new(r.left(), r.top()), "Belum ada lagu diputar.", fid(14.5, 400), pal.muted);
        }
    }

    fn page_queue(&mut self, ui: &mut egui::Ui, pal: &Pal) {
        let w = ui.available_width();
        let p = ui.painter().clone();
        let (hr, _) = ui.allocate_exact_size(Vec2::new(w, 56.0), Sense::hover());
        draw_text(&p, Pos2::new(hr.left(), hr.top()), "Antrean", fid(28.0, 900), pal.text);
        draw_text(&p, Pos2::new(hr.left(), hr.top() + 36.0),
            "Seret gagang untuk urut • antrean kamu diputar lebih dulu", fid(13.0, 400), pal.muted);
        if self.queue.len() > 1 {
            let r = Rect::from_min_size(Pos2::new(hr.right() - 150.0, hr.top() + 2.0), Vec2::new(150.0, 40.0));
            if self.pill(ui, r, "Bersihkan antrean", pal.card2, pal.text, fid(13.5, 700), "q-clear-page".into()) {
                self.queue_clear();
            }
        }
        ui.add_space(10.0);
        self.queue_list(ui, pal, "queue-page");
        ui.add_space(24.0);
    }

    fn lib_match(&self, title: &str, sub: &str) -> bool {
        let q = self.lib_q.trim().to_lowercase();
        q.is_empty() || title.to_lowercase().contains(&q) || sub.to_lowercase().contains(&q)
    }
    fn sort_tracks_lib(&self, tracks: &mut Vec<Track>) {
        match self.store.lib_sort.as_str() {
            "az" => tracks.sort_by(|a, b| a.title.to_lowercase().cmp(&b.title.to_lowercase())),
            "za" => tracks.sort_by(|a, b| b.title.to_lowercase().cmp(&a.title.to_lowercase())),
            _ => {}
        }
    }
    fn grid_tracks(&mut self, ui: &mut egui::Ui, tracks: &[Track], pal: &Pal, salt: &str) {
        let w = ui.available_width();
        let cols = if w > 760.0 { 4 } else { 3 };
        let gap = 12.0;
        let cw = (w - gap * (cols as f32 - 1.0)) / cols as f32;
        let ch = cw + 74.0;
        let rows = (tracks.len() + cols - 1) / cols;
        let (gr, _) = ui.allocate_exact_size(
            Vec2::new(w, rows as f32 * ch + rows.saturating_sub(1) as f32 * gap), Sense::hover());
        for (i, t) in tracks.iter().enumerate() {
            let r = Rect::from_min_size(
                Pos2::new(gr.left() + (i % cols) as f32 * (cw + gap),
                          gr.top() + (i / cols) as f32 * (ch + gap)),
                Vec2::new(cw, ch));
            self.track_card(ui, r, t, tracks, pal, salt);
        }
    }
    fn grid_entities(&mut self, ui: &mut egui::Ui, items: &[Entity], pal: &Pal, salt: &str) {
        let w = ui.available_width();
        let cols = if w > 760.0 { 4 } else { 3 };
        let gap = 12.0;
        let cw = (w - gap * (cols as f32 - 1.0)) / cols as f32;
        let ch = cw + 74.0;
        let rows = (items.len() + cols - 1) / cols;
        let (gr, _) = ui.allocate_exact_size(
            Vec2::new(w, rows as f32 * ch + rows.saturating_sub(1) as f32 * gap), Sense::hover());
        for (i, e) in items.iter().enumerate() {
            let r = Rect::from_min_size(
                Pos2::new(gr.left() + (i % cols) as f32 * (cw + gap),
                          gr.top() + (i / cols) as f32 * (ch + gap)),
                Vec2::new(cw, ch));
            self.entity_card(ui, r, e, pal, salt);
        }
    }
    fn pin_btn(&mut self, ui: &egui::Ui, c: Pos2, key: &str, pal: &Pal) {
        let pinned = self.store.is_pinned(key);
        if self.icon_btn(ui, c, 15.0, Ic::Pin,
            if pinned { pal.accent } else { pal.muted }, None, format!("lib-pin-{}-{}", c.y as i32, key)) {
            let on = self.store.toggle_pin(key);
            self.store.save();
            self.toast(if on { "Disematkan di atas Koleksi" } else { "Sematan dilepas" });
        }
    }
    fn play_shuffle_btns(&mut self, ui: &egui::Ui, right: f32, top: f32,
                         tracks: &[Track], context: &str, pal: &Pal, salt: &str) {
        let p = ui.painter().clone();
        if tracks.is_empty() { return; }
        let pr = Rect::from_min_size(Pos2::new(right - 52.0, top), Vec2::splat(48.0));
        let resp = self.hit(ui, pr, format!("{}-play-all", salt));
        p.circle_filled(pr.center(), if resp.hovered() { 25.0 } else { 24.0 }, pal.accent);
        icon(&p, Ic::Play, pr.center(), 22.0, Color32::BLACK);
        if resp.clicked() { self.play_at_ctx(tracks.to_vec(), 0, context); }
        let sr = Rect::from_min_size(Pos2::new(right - 112.0, top), Vec2::splat(48.0));
        let resp = self.hit(ui, sr, format!("{}-shuffle", salt));
        p.circle_stroke(sr.center(), 23.0, Stroke::new(1.2, pal.muted));
        icon(&p, Ic::Shuffle, sr.center(), 20.0, pal.text);
        if resp.clicked() {
            self.store.shuffle = true;
            self.store.save();
            self.play_at_ctx(tracks.to_vec(), 0, context);
        }
    }
    fn page_library(&mut self, ui: &mut egui::Ui, pal: &Pal) {
        let w = ui.available_width();
        let p = ui.painter().clone();
        let (hr, _) = ui.allocate_exact_size(Vec2::new(w, 44.0), Sense::hover());
        draw_text(&p, Pos2::new(hr.left(), hr.top()), "Koleksi Kamu", fid(28.0, 900), pal.text);
        ui.add_space(10.0);
        let labels = ["Favorit", "Playlist", "Unduhan", "Tersimpan", "Riwayat", "Podcast", "Lokal"];
        let tab_rows = {
            let total: f32 = labels.iter().map(|l| text_w(&p, l, fid(14.0, 700)) + 36.0).sum();
            if total > w { 2.0 } else { 1.0 }
        };
        let (tabs, _) = ui.allocate_exact_size(Vec2::new(w, 36.0 * tab_rows), Sense::hover());
        let mut cx = tabs.left();
        let mut cy = tabs.top();
        for (i, l) in labels.iter().enumerate() {
            let cw = text_w(&p, l, fid(14.0, 700)) + 28.0;
            if cx + cw > tabs.right() { cx = tabs.left(); cy += 38.0; }
            let r = Rect::from_min_size(Pos2::new(cx, cy), Vec2::new(cw, 34.0));
            let active = self.lib_tab == i;
            if self.pill(ui, r, l, if active { Color32::WHITE } else { pal.card2 },
                if active { pal.panel } else { pal.text }, fid(14.0, 700),
                format!("lib-tab-{}", i)) { self.lib_tab = i; }
            cx += cw + 8.0;
        }
        ui.add_space(12.0);
        // toolbar: cari + urut + grid/daftar + filter
        let (tb, _) = ui.allocate_exact_size(Vec2::new(w, 44.0), Sense::hover());
        let search_w = (w * 0.42).min(340.0);
        let srect = Rect::from_min_size(tb.min, Vec2::new(search_w, 42.0));
        rrect(&p, srect, 21.0, pal.card);
        icon(&p, Ic::Search, Pos2::new(srect.left() + 20.0, srect.center().y), 18.0, pal.muted);
        let edit_rect = Rect::from_min_max(Pos2::new(srect.left() + 40.0, srect.top() + 6.0),
            Pos2::new(srect.right() - 12.0, srect.bottom() - 6.0));
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(edit_rect));
        { let r = child.add(egui::TextEdit::singleline(&mut self.lib_q)
            .hint_text("Cari di Koleksi").font(fid(14.5, 400))
            .text_color(pal.text).frame(false));
        if r.has_focus() { self.text_typing = true; } }
        let sort_label = match self.store.lib_sort.as_str() {
            "az" => "Urut: A–Z", "za" => "Urut: Z–A", _ => "Urut: Terbaru",
        };
        let sort_r = Rect::from_min_size(Pos2::new(tb.right() - 300.0, tb.top()), Vec2::new(150.0, 42.0));
        if self.pill(ui, sort_r, sort_label, pal.card2, pal.text, fid(13.5, 700), "lib-sort".into()) {
            let next = match self.store.lib_sort.as_str() {
                "recent" => "az", "az" => "za", _ => "recent",
            };
            self.store.set_lib_sort(next);
            self.store.save();
        }
        let grid_r = Rect::from_min_size(Pos2::new(tb.right() - 138.0, tb.top()), Vec2::new(64.0, 42.0));
        let resp = self.hit(ui, grid_r, "lib-grid".into()).on_hover_text("Tampilan grid");
        rrect(&p, grid_r, 21.0, if self.store.lib_grid { Color32::WHITE } else { pal.card2 });
        icon(&p, Ic::Grid, grid_r.center(), 19.0,
            if self.store.lib_grid { Color32::BLACK } else { pal.text });
        if resp.clicked() { self.store.lib_grid = true; self.store.save(); }
        let list_r = Rect::from_min_size(Pos2::new(tb.right() - 66.0, tb.top()), Vec2::new(64.0, 42.0));
        let resp = self.hit(ui, list_r, "lib-list".into()).on_hover_text("Tampilan daftar");
        rrect(&p, list_r, 21.0, if !self.store.lib_grid { Color32::WHITE } else { pal.card2 });
        icon(&p, Ic::List, list_r.center(), 19.0,
            if !self.store.lib_grid { Color32::BLACK } else { pal.text });
        if resp.clicked() { self.store.lib_grid = false; self.store.save(); }
        ui.add_space(10.0);
        // filter jenis (Tersimpan/Playlist)
        if self.lib_tab == 1 || self.lib_tab == 3 {
            let filters = [("all", "Semua"), ("playlist", "Playlist"), ("artist", "Artis"), ("album", "Album")];
            let (fr, _) = ui.allocate_exact_size(Vec2::new(w, 36.0), Sense::hover());
            let mut fx = fr.left();
            for (key, label) in filters {
                let cw = text_w(&p, label, fid(13.5, 700)) + 28.0;
                let r = Rect::from_min_size(Pos2::new(fx, fr.top()), Vec2::new(cw, 34.0));
                let active = self.store.lib_filter == key;
                if self.pill(ui, r, label, if active { Color32::WHITE } else { pal.card2 },
                    if active { pal.panel } else { pal.text }, fid(13.5, 700),
                    format!("lib-filter-{}", key)) {
                    self.store.set_lib_filter(key);
                    self.store.save();
                }
                fx += cw + 8.0;
            }
            ui.add_space(10.0);
        }
        match self.lib_tab {
            0 => {
                let mut favs: Vec<Track> = self.store.favorites.iter()
                    .filter(|t| self.lib_match(&t.title, &t.artist)).cloned().collect();
                self.sort_tracks_lib(&mut favs);
                if favs.is_empty() {
                    let (r, _) = ui.allocate_exact_size(Vec2::new(w, 30.0), Sense::hover());
                    draw_text(&p, Pos2::new(r.left(), r.top()),
                        "Belum ada lagu disukai. Ketuk hati di lagu mana pun.", fid(14.5, 400), pal.muted);
                } else {
                    let (hr, _) = ui.allocate_exact_size(Vec2::new(w, 56.0), Sense::hover());
                    let cov = Rect::from_min_size(hr.min, Vec2::splat(48.0));
                    rrect(&p, cov, 4.0, mix(pal.accent, Color32::from_rgb(0x30, 0x10, 0x60), 0.45));
                    icon(&p, Ic::HeartFill, cov.center(), 24.0, Color32::WHITE);
                    draw_text(&p, Pos2::new(hr.left() + 62.0, hr.top() + 2.0),
                        "Lagu yang Disukai", fid(18.0, 800), pal.text);
                    draw_text(&p, Pos2::new(hr.left() + 62.0, hr.top() + 28.0),
                        &format!("{} lagu", favs.len()), fid(13.0, 400), pal.muted);
                    self.pin_btn(ui, Pos2::new(hr.right() - 132.0, hr.center().y), "fav", pal);
                    self.play_shuffle_btns(ui, hr.right(), hr.top(), &favs, "Lagu yang Disukai", pal, "fav");
                    ui.add_space(8.0);
                    if self.store.lib_grid {
                        self.grid_tracks(ui, &favs, pal, "favs");
                    } else {
                        for (i, t) in favs.iter().enumerate() {
                            self.track_row(ui, t, &favs, Some(i + 1), &fmt_t(t.dur), pal, "favs");
                        }
                    }
                }
            }
            1 => {
                let (row, _) = ui.allocate_exact_size(Vec2::new(w, 48.0), Sense::hover());
                rrect(&p, Rect::from_min_max(row.min, Pos2::new(row.right() - 170.0, row.bottom())),
                    24.0, pal.card);
                let edit_rect = Rect::from_min_max(Pos2::new(row.left() + 18.0, row.top() + 8.0),
                    Pos2::new(row.right() - 186.0, row.bottom() - 8.0));
                let mut child = ui.new_child(egui::UiBuilder::new().max_rect(edit_rect));
                { let r = child.add(egui::TextEdit::singleline(&mut self.new_playlist)
                    .hint_text("Nama playlist baru").font(fid(15.0, 400))
                    .text_color(pal.text).frame(false));
                if r.has_focus() { self.text_typing = true; } }
                let br = Rect::from_min_size(Pos2::new(row.right() - 158.0, row.top()), Vec2::new(158.0, 48.0));
                if self.pill(ui, br, "+ Buat playlist", pal.accent, Color32::BLACK,
                    fid(14.5, 800), "pl-create".into()) {
                    let name = self.new_playlist.trim().to_string();
                    let name = if name.is_empty() {
                        format!("Playlist Saya #{}", self.store.playlists.len() + 1)
                    } else { name };
                    self.store.playlists.push(store::Playlist { name: name.clone(), tracks: vec![] });
                    self.store.playlist_ids.push(format!("local_{}", store::now_ms()));
                    self.store.save();
                    self.new_playlist.clear();
                    self.toast(format!("Playlist \"{}\" dibuat", name));
                }
                ui.add_space(16.0);
                let mut idxs: Vec<usize> = (0..self.store.playlists.len())
                    .filter(|&i| self.lib_match(&self.store.playlists[i].name, "Playlist"))
                    .collect();
                match self.store.lib_sort.as_str() {
                    "az" => idxs.sort_by(|&a, &b| self.store.playlists[a].name.to_lowercase()
                        .cmp(&self.store.playlists[b].name.to_lowercase())),
                    "za" => idxs.sort_by(|&a, &b| self.store.playlists[b].name.to_lowercase()
                        .cmp(&self.store.playlists[a].name.to_lowercase())),
                    _ => {}
                }
                // pin di atas
                idxs.sort_by_key(|&i| if self.store.is_pinned(&format!("pl{}", self.store.playlist_id(i))) { 0 } else { 1 });
                if idxs.is_empty() {
                    let (r, _) = ui.allocate_exact_size(Vec2::new(w, 30.0), Sense::hover());
                    draw_text(&p, Pos2::new(r.left(), r.top()),
                        "Belum ada playlist. Buat yang pertama di atas.", fid(14.5, 400), pal.muted);
                }
                if self.store.lib_grid && !idxs.is_empty() {
                    let ents: Vec<Entity> = idxs.iter().map(|&i| {
                        let pl = &self.store.playlists[i];
                        Entity { kind: "playlist".into(), title: pl.name.clone(),
                            subtitle: format!("{} lagu", pl.tracks.len()),
                            thumb: pl.tracks.first().map(|t| t.thumb.clone()).unwrap_or_default(),
                            browse_id: format!("local:{}", i), params: String::new(), track: None }
                    }).collect();
                    // grid manual agar klik membuka playlist lokal
                    let cols = if w > 760.0 { 4 } else { 3 };
                    let gap = 12.0;
                    let cw = (w - gap * (cols as f32 - 1.0)) / cols as f32;
                    let ch = cw + 74.0;
                    let rows = (ents.len() + cols - 1) / cols;
                    let (gr, _) = ui.allocate_exact_size(
                        Vec2::new(w, rows as f32 * ch + rows.saturating_sub(1) as f32 * gap), Sense::hover());
                    for (n, e) in ents.iter().enumerate() {
                        let r = Rect::from_min_size(
                            Pos2::new(gr.left() + (n % cols) as f32 * (cw + gap),
                                      gr.top() + (n / cols) as f32 * (ch + gap)),
                            Vec2::new(cw, ch));
                        let resp = self.hit(ui, r, format!("card-pl-{}", idxs[n]));
                        let hov = self.anim(ui, format!("plcardhov-{}", idxs[n]),
                            if resp.hovered() { 1.0 } else { 0.0 }, 0.18);
                        rrect(&p, r, 8.0, mix(pal.card, pal.card2, hov));
                        let cov = Rect::from_min_size(Pos2::new(r.left() + 12.0, r.top() + 12.0),
                            Vec2::splat(cw - 24.0));
                        let t = e.as_track();
                        if t.thumb.is_empty() {
                            rrect(&p, cov, 6.0, pal.card2);
                            icon(&p, Ic::Note, cov.center(), 36.0, pal.muted);
                        } else { self.cover(ui, cov, &t, pal); }
                        draw_text(&p, Pos2::new(r.left() + 12.0, cov.bottom() + 10.0),
                            &trunc(&p, &e.title, fid(14.5, 700), cw - 24.0), fid(14.5, 700), pal.text);
                        draw_text(&p, Pos2::new(r.left() + 12.0, cov.bottom() + 32.0),
                            &format!("Playlist • {}", e.subtitle), fid(12.5, 400), pal.muted);
                        if resp.clicked() { self.go(Page::Playlist(idxs[n])); }
                    }
                } else {
                    for &i in &idxs {
                        let pl = self.store.playlists[i].clone();
                        let (r, _) = ui.allocate_exact_size(Vec2::new(w, 68.0), Sense::hover());
                        let resp = self.hit(ui, r, format!("pl-row-{}", i));
                        if resp.hovered() { rrect(&p, r, 6.0, pal.card); }
                        let cov = Rect::from_min_size(Pos2::new(r.left() + 8.0, r.top() + 8.0), Vec2::splat(52.0));
                        if let Some(t0) = pl.tracks.first() { self.cover(ui, cov, t0, pal); }
                        else {
                            rrect(&p, cov, 4.0, pal.card2);
                            icon(&p, Ic::Note, cov.center(), 24.0, pal.muted);
                        }
                        draw_text(&p, Pos2::new(r.left() + 74.0, r.top() + 12.0), &pl.name, fid(16.0, 700), pal.text);
                        draw_text(&p, Pos2::new(r.left() + 74.0, r.top() + 36.0),
                            &format!("Playlist • {} lagu", pl.tracks.len()), fid(13.0, 400), pal.muted);
                        let key = format!("pl{}", self.store.playlist_id(i));
                        self.pin_btn(ui, Pos2::new(r.right() - 28.0, r.center().y), &key, pal);
                        if resp.clicked() { self.go(Page::Playlist(i)); }
                    }
                }
                // playlist tersimpan dari YouTube Music
                let saved_pl: Vec<Entity> = self.store.saved_playlists().iter()
                    .filter(|sv| self.lib_match(&sv.title, &sv.subtitle))
                    .map(|sv| Entity { kind: sv.kind.clone(), title: sv.title.clone(),
                        subtitle: sv.subtitle.clone(), thumb: sv.thumb.clone(),
                        browse_id: sv.browse_id.clone(), params: String::new(), track: None })
                    .collect();
                if !saved_pl.is_empty() && (self.store.lib_filter == "all" || self.store.lib_filter == "playlist") {
                    ui.add_space(18.0);
                    self.section_head(ui, "Playlist tersimpan", "", pal);
                    for e in &saved_pl { self.entity_row(ui, e, pal, "lib-saved-pl"); }
                }
            }
            2 => {
                // unduhan: progres + total + putar semua/acak + hapus file+meta
                let mut dls: Vec<Track> = self.store.downloads.iter()
                    .filter(|t| self.lib_match(&t.title, &t.artist)).cloned().collect();
                self.sort_tracks_lib(&mut dls);
                dls.sort_by_key(|t| if self.store.is_pinned(&format!("dl{}", t.id)) { 0 } else { 1 });
                let total = self.store.downloads_total_bytes();
                let (hr, _) = ui.allocate_exact_size(Vec2::new(w, 56.0), Sense::hover());
                draw_text(&p, Pos2::new(hr.left(), hr.top()), "Unduhan offline", fid(18.0, 800), pal.text);
                draw_text(&p, Pos2::new(hr.left(), hr.top() + 28.0),
                    &format!("{} lagu • total {}", self.store.downloads.len(), fmt_bytes(total)),
                    fid(13.0, 400), pal.muted);
                self.play_shuffle_btns(ui, hr.right(), hr.top(), &dls, "Unduhan", pal, "dl");
                // sedang mengunduh
                let downloading: Vec<Track> = self.download_tracks.values().cloned().collect();
                for t in &downloading {
                    let (r, _) = ui.allocate_exact_size(Vec2::new(w, 64.0), Sense::hover());
                    rrect(&p, r, 8.0, pal.card);
                    let cov = Rect::from_min_size(Pos2::new(r.left() + 8.0, r.top() + 8.0), Vec2::splat(48.0));
                    self.cover(ui, cov, t, pal);
                    draw_text(&p, Pos2::new(r.left() + 68.0, r.top() + 9.0),
                        &trunc(&p, &t.title, fid(15.0, 600), w - 220.0), fid(15.0, 600), pal.text);
                    let meta = self.store.download_meta.get(&t.id).cloned().unwrap_or_default();
                    let pct = meta.progress_pct.unwrap_or(0.0);
                    draw_text(&p, Pos2::new(r.left() + 68.0, r.top() + 32.0),
                        &format!("Mengunduh {:.0}% • {} / {}", pct,
                            fmt_bytes(meta.got_bytes), fmt_bytes(meta.total_bytes)),
                        fid(13.0, 400), pal.accent);
                    let bar = Rect::from_min_size(Pos2::new(r.left() + 68.0, r.bottom() - 10.0),
                        Vec2::new(w - 84.0, 4.0));
                    rrect(&p, bar, 2.0, pal.card2);
                    rrect(&p, Rect::from_min_size(bar.min, Vec2::new(bar.width() * pct / 100.0, 4.0)),
                        2.0, pal.accent);
                    ui.ctx().request_repaint_after(std::time::Duration::from_millis(250));
                }
                if dls.is_empty() && downloading.is_empty() {
                    let (r, _) = ui.allocate_exact_size(Vec2::new(w, 52.0), Sense::hover());
                    draw_text(&p, Pos2::new(r.left(), r.top()),
                        "Belum ada unduhan.", fid(14.5, 600), pal.text);
                    draw_text(&p, Pos2::new(r.left(), r.top() + 24.0),
                        "Ketuk ikon unduh di lagu untuk menyimpan offline.", fid(13.5, 400), pal.muted);
                }
                if self.store.lib_grid && !dls.is_empty() {
                    self.grid_tracks(ui, &dls, pal, "downloads");
                } else {
                    for (dli, t) in dls.iter().enumerate() {
                        let (r, _) = ui.allocate_exact_size(Vec2::new(w, 64.0), Sense::hover());
                        let resp = self.hit(ui, r, format!("row-downloads-{}-{}", dli, t.id))
                            .on_hover_text(format!("Putar {} (offline)", t.title));
                        if resp.hovered() { rrect(&p, r, 6.0, pal.card); }
                        let cov = Rect::from_min_size(Pos2::new(r.left() + 8.0, r.top() + 8.0), Vec2::splat(48.0));
                        self.cover(ui, cov, t, pal);
                        let meta = self.store.download_meta.get(&t.id).cloned().unwrap_or_default();
                        let size = if meta.size_bytes > 0 { meta.size_bytes }
                            else { std::fs::metadata(&t.file).map(|m| m.len()).unwrap_or(0) };
                        draw_text(&p, Pos2::new(r.left() + 68.0, r.top() + 9.0),
                            &trunc(&p, &t.title, fid(15.0, 600), w - 260.0), fid(15.0, 600), pal.text);
                        draw_text(&p, Pos2::new(r.left() + 68.0, r.top() + 32.0),
                            &trunc(&p, &format!("{} • {}", t.artist, fmt_bytes(size)),
                                fid(13.0, 400), w - 260.0), fid(13.0, 400), pal.muted);
                        let key = format!("dl{}", t.id);
                        self.pin_btn(ui, Pos2::new(r.right() - 64.0, r.center().y), &key, pal);
                        let mut del = false;
                        if self.icon_btn(ui, Pos2::new(r.right() - 28.0, r.center().y), 15.0,
                            Ic::Trash, pal.muted, None, format!("dl-del-{}-{}", dli, t.id)) { del = true; }
                        if del {
                            if !t.file.is_empty() { let _ = std::fs::remove_file(&t.file); }
                            self.store.downloads.retain(|x| x.id != t.id);
                            self.store.remove_download_meta(&t.id);
                            self.store.save();
                            self.toast(format!("Unduhan dihapus: {}", t.title));
                        } else if resp.clicked() {
                            self.play_track_ctx(t.clone(), dls.clone());
                        }
                    }
                }
            }
            3 => {
                let mut items: Vec<Entity> = self.store.saved.iter()
                    .filter(|sv| self.store.lib_filter == "all" || sv.kind == self.store.lib_filter)
                    .filter(|sv| self.lib_match(&sv.title, &sv.subtitle))
                    .map(|sv| Entity { kind: sv.kind.clone(), title: sv.title.clone(),
                        subtitle: sv.subtitle.clone(), thumb: sv.thumb.clone(),
                        browse_id: sv.browse_id.clone(), params: String::new(), track: None })
                    .collect();
                match self.store.lib_sort.as_str() {
                    "az" => items.sort_by(|a, b| a.title.to_lowercase().cmp(&b.title.to_lowercase())),
                    "za" => items.sort_by(|a, b| b.title.to_lowercase().cmp(&a.title.to_lowercase())),
                    _ => {}
                }
                items.sort_by_key(|e| if self.store.is_pinned(&format!("sv{}", e.browse_id)) { 0 } else { 1 });
                if items.is_empty() {
                    let (r, _) = ui.allocate_exact_size(Vec2::new(w, 52.0), Sense::hover());
                    draw_text(&p, Pos2::new(r.left(), r.top()),
                        "Belum ada album/artis/playlist tersimpan.", fid(14.5, 600), pal.text);
                    draw_text(&p, Pos2::new(r.left(), r.top() + 24.0),
                        "Buka album atau artis lalu ketuk Simpan.", fid(13.5, 400), pal.muted);
                } else if self.store.lib_grid {
                    self.grid_entities(ui, &items, pal, "saved");
                } else {
                    for e in &items {
                        // baris + pin di kanan (entity_row sudah punya simpan)
                        self.entity_row(ui, e, pal, "saved");
                    }
                }
            }
            5 => { self.page_library_podcast(ui, pal); }
            6 => { self.page_library_local(ui, pal); }
            _ => {
                let mut hist: Vec<(Track, u32)> = self.store.history.iter()
                    .filter(|h| self.lib_match(&h.track.title, &h.track.artist))
                    .map(|h| (h.track.clone(), h.count)).collect();
                match self.store.lib_sort.as_str() {
                    "az" => hist.sort_by(|a, b| a.0.title.to_lowercase().cmp(&b.0.title.to_lowercase())),
                    "za" => hist.sort_by(|a, b| b.0.title.to_lowercase().cmp(&a.0.title.to_lowercase())),
                    _ => {}
                }
                let (hr, _) = ui.allocate_exact_size(Vec2::new(w, 48.0), Sense::hover());
                draw_text(&p, Pos2::new(hr.left(), hr.top()), "Terakhir diputar", fid(18.0, 800), pal.text);
                if !hist.is_empty() {
                    let clear_r = Rect::from_min_size(Pos2::new(hr.right() - 150.0, hr.top()), Vec2::new(150.0, 38.0));
                    if self.pill(ui, clear_r, "Hapus riwayat", pal.card2, pal.text,
                        fid(13.0, 700), "lib-hist-clear".into()) {
                        self.store.history.clear();
                        self.store.save();
                        self.toast("Riwayat diputar dihapus");
                    }
                }
                if hist.is_empty() {
                    let (r, _) = ui.allocate_exact_size(Vec2::new(w, 30.0), Sense::hover());
                    draw_text(&p, Pos2::new(r.left(), r.top()),
                        "Belum ada riwayat. Putar lagu pertamamu.", fid(14.5, 400), pal.muted);
                } else if self.store.lib_grid {
                    let tracks: Vec<Track> = hist.iter().map(|(t, _)| t.clone()).collect();
                    self.grid_tracks(ui, &tracks, pal, "history");
                } else {
                    let tracks: Vec<Track> = hist.iter().map(|(t, _)| t.clone()).collect();
                    for (t, count) in &hist {
                        self.track_row(ui, t, &tracks, None, &format!("{}×", count), pal, "history");
                    }
                }
            }
        }
        ui.add_space(24.0);
    }

    fn podcast_episode_tracks(&self, sub: &store::PodcastSub) -> Vec<Track> {
        sub.episodes.iter().map(|e| Track {
            id: format!("pod:{}", core_a::fnv1a_hex(&e.audio_url)),
            title: e.title.clone(), artist: sub.title.clone(),
            thumb: sub.image.clone(), dur: e.duration_secs, file: e.audio_url.clone(),
        }).collect()
    }
    fn page_library_podcast(&mut self, ui: &mut egui::Ui, pal: &Pal) {
        let w = ui.available_width();
        let p = ui.painter().clone();
        let (hr, _) = ui.allocate_exact_size(Vec2::new(w, 52.0), Sense::hover());
        draw_text(&p, Pos2::new(hr.left(), hr.top()), "Podcast", fid(20.0, 800), pal.text);
        draw_text(&p, Pos2::new(hr.left(), hr.top() + 28.0),
            "Langganan lewat RSS — tanpa akun, posisi episode tersimpan otomatis",
            fid(13.0, 400), pal.muted);
        let mut input = self.podcast_url_input.clone();
        let btn = if self.podcast_loading { "Memuat feed…" } else { "Berlangganan" };
        if self.input_row(ui, &mut input, "Tempel URL RSS podcast, contoh https://feeds.example.com/podcast.xml",
            btn, pal, "pod-subscribe") && !self.podcast_loading {
            self.fetch_podcast(input.clone());
        }
        self.podcast_url_input = input;
        ui.add_space(14.0);
        if self.store.podcasts.is_empty() {
            let (r, _) = ui.allocate_exact_size(Vec2::new(w, 52.0), Sense::hover());
            draw_text(&p, Pos2::new(r.left(), r.top()),
                "Belum ada langganan podcast.", fid(14.5, 600), pal.text);
            draw_text(&p, Pos2::new(r.left(), r.top() + 24.0),
                "Tempel URL RSS di atas, episode langsung bisa diputar & dilanjutkan.",
                fid(13.5, 400), pal.muted);
            return;
        }
        let subs = self.store.podcasts.clone();
        for (si, sub) in subs.iter().enumerate() {
            let (r, _) = ui.allocate_exact_size(Vec2::new(w, 64.0), Sense::hover());
            let resp = self.hit(ui, r, format!("pod-row-{}", si))
                .on_hover_text(format!("Buka episode {}", sub.title));
            if resp.hovered() { rrect(&p, r, 8.0, pal.card); }
            let cov = Rect::from_min_size(Pos2::new(r.left() + 8.0, r.top() + 8.0), Vec2::splat(48.0));
            let cover_track = Track { id: format!("podsub:{}", si), title: sub.title.clone(),
                artist: String::new(), thumb: sub.image.clone(), dur: 0.0, file: String::new() };
            self.cover(ui, cov, &cover_track, pal);
            draw_text(&p, Pos2::new(r.left() + 68.0, r.top() + 9.0),
                &trunc(&p, &sub.title, fid(15.5, 700), w - 300.0), fid(15.5, 700), pal.text);
            draw_text(&p, Pos2::new(r.left() + 68.0, r.top() + 33.0),
                &format!("{} episode", sub.episodes.len()), fid(13.0, 400), pal.muted);
            let mut action: Option<&str> = None;
            let refresh_r = Rect::from_min_size(Pos2::new(r.right() - 196.0, r.top() + 12.0), Vec2::new(92.0, 40.0));
            if self.pill(ui, refresh_r, "Perbarui", pal.card2, pal.text, fid(13.0, 700),
                format!("pod-refresh-{}", si)) { action = Some("refresh"); }
            let del_r = Rect::from_min_size(Pos2::new(r.right() - 96.0, r.top() + 12.0), Vec2::new(88.0, 40.0));
            if self.pill(ui, del_r, "Berhenti", pal.card2, pal.text, fid(13.0, 700),
                format!("pod-unsub-{}", si)) { action = Some("unsub"); }
            match action {
                Some("refresh") => { let u = sub.url.clone(); self.fetch_podcast(u); }
                Some("unsub") => {
                    self.store.podcasts.retain(|x| x.url != sub.url);
                    self.podcast_open = None;
                    self.store.save();
                    self.toast(format!("Berhenti berlangganan {}", sub.title));
                }
                _ => if resp.clicked() {
                    self.podcast_open = if self.podcast_open == Some(si) { None } else { Some(si) };
                },
            }
            if self.podcast_open == Some(si) {
                if !sub.description.is_empty() {
                    let lines = wrap2(&p, &sub.description, fid(13.0, 400), w - 16.0);
                    let shown = lines.len().min(3);
                    let (dr, _) = ui.allocate_exact_size(Vec2::new(w, shown as f32 * 19.0 + 6.0), Sense::hover());
                    for (i, l) in lines.iter().take(shown).enumerate() {
                        draw_text(&p, Pos2::new(dr.left() + 8.0, dr.top() + i as f32 * 19.0),
                            l, fid(13.0, 400), pal.muted);
                    }
                }
                let tracks = self.podcast_episode_tracks(sub);
                for (ei, t) in tracks.iter().enumerate() {
                    let saved = self.store.podcast_positions.get(&t.id).copied().unwrap_or(0.0);
                    let right = if saved > 10.0 {
                        format!("lanjut {}", fmt_t(saved))
                    } else { fmt_t(t.dur) };
                    self.track_row(ui, t, &tracks, Some(ei + 1), &right, pal, "podcast");
                }
            }
        }
    }
    fn page_library_local(&mut self, ui: &mut egui::Ui, pal: &Pal) {
        let w = ui.available_width();
        let p = ui.painter().clone();
        let (hr, _) = ui.allocate_exact_size(Vec2::new(w, 52.0), Sense::hover());
        draw_text(&p, Pos2::new(hr.left(), hr.top()), "Musik lokal", fid(20.0, 800), pal.text);
        draw_text(&p, Pos2::new(hr.left(), hr.top() + 28.0),
            "MP3, M4A, AAC, FLAC, WAV, OGG — atau seret file/folder ke jendela ini",
            fid(13.0, 400), pal.muted);
        let mut input = self.local_folder_input.clone();
        let btn = if self.local_scanning { "Memindai…" } else { "Pindai folder" };
        if self.input_row(ui, &mut input, "Path folder musik, contoh C:\\Users\\Adi\\Music",
            btn, pal, "local-scan") && !self.local_scanning {
            self.scan_local_folder(input.clone());
        }
        self.local_folder_input = input;
        ui.add_space(10.0);
        let (row, _) = ui.allocate_exact_size(Vec2::new(w, 44.0), Sense::hover());
        let mut bx = row.left();
        let music_dirs = core_a::default_music_dirs();
        if !music_dirs.is_empty() {
            let bw = 196.0;
            let br = Rect::from_min_size(Pos2::new(bx, row.top()), Vec2::new(bw, 42.0));
            if self.pill(ui, br, "Pindai folder Musik", pal.card2, pal.text,
                fid(13.5, 700), "local-scan-music".into()) && !self.local_scanning {
                for d in &music_dirs { self.scan_local_folder(d.to_string_lossy().to_string()); }
            }
            bx += bw + 8.0;
        }
        if !self.store.local_folders.is_empty() {
            let bw = 170.0;
            let br = Rect::from_min_size(Pos2::new(bx, row.top()), Vec2::new(bw, 42.0));
            if self.pill(ui, br, "Pindai ulang semua", pal.card2, pal.text,
                fid(13.5, 700), "local-rescan".into()) && !self.local_scanning {
                for f in self.store.local_folders.clone() { self.scan_local_folder(f); }
            }
            bx += bw + 8.0;
        }
        if !self.store.local_tracks.is_empty() {
            let bw = 150.0;
            let br = Rect::from_min_size(Pos2::new(bx, row.top()), Vec2::new(bw, 42.0));
            if self.pill(ui, br, "Kosongkan daftar", pal.card2, pal.text,
                fid(13.5, 700), "local-clear".into()) {
                self.store.local_tracks.clear();
                self.store.local_folders.clear();
                self.store.save();
                self.toast("Daftar musik lokal dikosongkan (file tidak dihapus)");
            }
        }
        ui.add_space(8.0);
        let tracks: Vec<Track> = self.store.local_tracks.iter()
            .filter(|t| self.lib_match(&t.title, &t.artist))
            .filter(|t| std::path::Path::new(&t.file).exists())
            .cloned().collect();
        if tracks.is_empty() {
            let (r, _) = ui.allocate_exact_size(Vec2::new(w, 52.0), Sense::hover());
            draw_text(&p, Pos2::new(r.left(), r.top()),
                "Belum ada musik lokal.", fid(14.5, 600), pal.text);
            draw_text(&p, Pos2::new(r.left(), r.top() + 24.0),
                "Pindai folder di atas atau seret file musik ke jendela AdiPlay.",
                fid(13.5, 400), pal.muted);
            return;
        }
        let (hr2, _) = ui.allocate_exact_size(Vec2::new(w, 56.0), Sense::hover());
        draw_text(&p, Pos2::new(hr2.left(), hr2.top()),
            &format!("{} lagu lokal", tracks.len()), fid(16.0, 800), pal.text);
        draw_text(&p, Pos2::new(hr2.left(), hr2.top() + 26.0),
            &self.store.local_folders.join("  •  "), fid(12.0, 400), pal.muted);
        self.play_shuffle_btns(ui, hr2.right(), hr2.top(), &tracks, "Musik lokal", pal, "local");
        for (i, t) in tracks.iter().enumerate() {
            self.track_row(ui, t, &tracks, Some(i + 1), &fmt_t(t.dur), pal, "local");
        }
    }
    fn page_playlist(&mut self, ui: &mut egui::Ui, idx: usize, pal: &Pal) {
        let w = ui.available_width();
        let p = ui.painter().clone();
        let Some(pl) = self.store.playlists.get(idx).cloned() else {
            self.page = Page::Library;
            return;
        };
        if self.playlist_rename_for != Some(idx) {
            self.playlist_rename = pl.name.clone();
            self.playlist_rename_for = Some(idx);
        }
        let (hr, _) = ui.allocate_exact_size(Vec2::new(w, 120.0), Sense::hover());
        let base = pl.tracks.first()
            .and_then(|t| self.cover_avg.get(&t.thumb).copied())
            .unwrap_or(Color32::from_rgb(0x3a, 0x3a, 0x3a));
        grad(&p, hr, 8.0, darken(base, 0.2), pal.panel);
        let cov = Rect::from_min_size(Pos2::new(hr.left() + 20.0, hr.top() + 20.0), Vec2::splat(80.0));
        if let Some(t0) = pl.tracks.first() { self.cover(ui, cov, t0, pal); }
        else {
            rrect(&p, cov, 4.0, pal.card2);
            icon(&p, Ic::Note, cov.center(), 36.0, pal.muted);
        }
        draw_text(&p, Pos2::new(hr.left() + 118.0, hr.top() + 26.0), "Playlist", fid(13.0, 700),
            pal.muted);
        draw_text(&p, Pos2::new(hr.left() + 118.0, hr.top() + 46.0),
            &trunc(&p, &pl.name, fid(30.0, 900), w - 260.0), fid(30.0, 900), Color32::WHITE);
        draw_text(&p, Pos2::new(hr.left() + 118.0, hr.top() + 88.0),
            &format!("{} lagu", pl.tracks.len()), fid(13.5, 400),
            Color32::from_rgba_unmultiplied(255, 255, 255, 200));
        ui.add_space(16.0);
        let (row, _) = ui.allocate_exact_size(Vec2::new(w, 56.0), Sense::hover());
        self.play_shuffle_btns(ui, row.left() + 112.0, row.top(), &pl.tracks, &pl.name, pal, "pl-detail");
        let key = format!("pl{}", self.store.playlist_id(idx));
        self.pin_btn(ui, Pos2::new(row.left() + 140.0, row.center().y), &key, pal);
        let del = Rect::from_min_size(Pos2::new(row.right() - 170.0, row.top() + 6.0), Vec2::new(170.0, 42.0));
        if self.pill(ui, del, "Hapus playlist", pal.card2, pal.text, fid(13.5, 700), "pl-del".into()) {
            self.store.playlists.remove(idx);
            if idx < self.store.playlist_ids.len() { self.store.playlist_ids.remove(idx); }
            self.store.save();
            self.toast("Playlist dihapus");
            self.page = Page::Library;
            self.lib_tab = 1;
            return;
        }
        // ganti nama
        ui.add_space(8.0);
        let (row, _) = ui.allocate_exact_size(Vec2::new(w, 48.0), Sense::hover());
        rrect(&p, Rect::from_min_max(row.min, Pos2::new(row.right() - 170.0, row.bottom())), 24.0, pal.card);
        icon(&p, Ic::Edit, Pos2::new(row.left() + 22.0, row.center().y), 18.0, pal.muted);
        let edit_rect = Rect::from_min_max(Pos2::new(row.left() + 44.0, row.top() + 8.0),
            Pos2::new(row.right() - 186.0, row.bottom() - 8.0));
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(edit_rect));
        { let r = child.add(egui::TextEdit::singleline(&mut self.playlist_rename)
            .hint_text("Nama playlist").font(fid(15.0, 400))
            .text_color(pal.text).frame(false));
        if r.has_focus() { self.text_typing = true; } }
        let br = Rect::from_min_size(Pos2::new(row.right() - 158.0, row.top()), Vec2::new(158.0, 48.0));
        if self.pill(ui, br, "Simpan nama", pal.card2, pal.text, fid(14.0, 700), "pl-rename".into()) {
            let name = self.playlist_rename.trim().to_string();
            if !name.is_empty() {
                if let Some(pl2) = self.store.playlists.get_mut(idx) { pl2.name = name.clone(); }
                self.store.save();
                self.toast(format!("Playlist diganti nama: {}", name));
            }
        }
        ui.add_space(12.0);
        if pl.tracks.is_empty() {
            let (r, _) = ui.allocate_exact_size(Vec2::new(w, 52.0), Sense::hover());
            draw_text(&p, Pos2::new(r.left(), r.top()), "Playlist ini masih kosong.", fid(15.0, 700), pal.text);
            draw_text(&p, Pos2::new(r.left(), r.top() + 24.0),
                "Ketuk ⋮ di lagu lalu \"Tambah ke playlist\".", fid(13.5, 400), pal.muted);
        }
        for (i, t) in pl.tracks.iter().enumerate() {
            self.track_row_ex(ui, t, &pl.tracks, Some(i + 1), &fmt_t(t.dur), pal,
                "pl-detail", None, Some(idx));
            // kontrol urut/hapus lagu playlist
            let (cr, _) = ui.allocate_exact_size(Vec2::new(w, 30.0), Sense::hover());
            let mut act: Option<&str> = None;
            let up_r = Rect::from_min_size(Pos2::new(cr.left() + 44.0, cr.top()), Vec2::new(76.0, 28.0));
            if self.pill(ui, up_r, "↑ Naik", pal.card2, pal.text, fid(12.5, 700),
                format!("pl-up-{}", i)) { act = Some("up"); }
            let dn_r = Rect::from_min_size(Pos2::new(cr.left() + 128.0, cr.top()), Vec2::new(84.0, 28.0));
            if self.pill(ui, dn_r, "↓ Turun", pal.card2, pal.text, fid(12.5, 700),
                format!("pl-down-{}", i)) { act = Some("down"); }
            let rm_r = Rect::from_min_size(Pos2::new(cr.left() + 220.0, cr.top()), Vec2::new(104.0, 28.0));
            if self.pill(ui, rm_r, "Hapus lagu", pal.card2, pal.text, fid(12.5, 700),
                format!("pl-rm-{}", i)) { act = Some("rm"); }
            match act {
                Some("up") if i > 0 => {
                    if let Some(pl2) = self.store.playlists.get_mut(idx) { pl2.tracks.swap(i, i - 1); }
                    self.store.save();
                }
                Some("down") if i + 1 < pl.tracks.len() => {
                    if let Some(pl2) = self.store.playlists.get_mut(idx) { pl2.tracks.swap(i, i + 1); }
                    self.store.save();
                }
                Some("rm") => {
                    if let Some(pl2) = self.store.playlists.get_mut(idx) { pl2.tracks.remove(i); }
                    self.store.save();
                    self.toast(format!("Dihapus dari playlist: {}", t.title));
                }
                _ => {}
            }
        }
        ui.add_space(24.0);
    }

    fn toggle_row(&mut self, ui: &mut egui::Ui, title: &str, sub: &str, on: bool,
                  on_label: &str, off_label: &str, pal: &Pal, id: &str) -> Option<bool> {
        let w = ui.available_width();
        let (r, _) = ui.allocate_exact_size(Vec2::new(w, 64.0), Sense::hover());
        let p = ui.painter().clone();
        draw_text(&p, Pos2::new(r.left(), r.top() + 8.0), title, fid(15.5, 700), pal.text);
        draw_text(&p, Pos2::new(r.left(), r.top() + 32.0), sub, fid(13.0, 400), pal.muted);
        let label = if on { on_label } else { off_label };
        let bw = text_w(&p, label, fid(13.5, 800)) + 34.0;
        let br = Rect::from_min_size(Pos2::new(r.right() - bw, r.top() + 12.0), Vec2::new(bw, 40.0));
        if self.pill(ui, br, label,
            if on { pal.accent } else { pal.card2 },
            if on { Color32::BLACK } else { pal.text },
            fid(13.5, 800), id.to_string()) {
            return Some(!on);
        }
        None
    }

    fn page_browse(&mut self, ui: &mut egui::Ui, pal: &Pal) {
        let w = ui.available_width();
        let p = ui.painter().clone();
        let Some(bp) = self.browse.clone() else {
            let (r, _) = ui.allocate_exact_size(Vec2::new(w, 60.0), Sense::hover());
            draw_text(&p, Pos2::new(r.left(), r.top()), "Belum ada album/artis/playlist dibuka.",
                fid(16.0, 700), pal.text);
            draw_text(&p, Pos2::new(r.left(), r.top() + 28.0),
                "Cari album atau artis, lalu ketuk hasilnya.", fid(13.5, 400), pal.muted);
            return;
        };
        let kind_label = match bp.kind.as_str() {
            "album" => "Album", "artist" => "Artis", "playlist" => "Playlist",
            "mood" => "Mood & genre", "mix" => "Mix untukmu", _ => "Jelajahi",
        };
        let (hr, _) = ui.allocate_exact_size(Vec2::new(w, 168.0), Sense::hover());
        let base = self.cover_avg.get(&bp.thumb).copied()
            .unwrap_or(Color32::from_rgb(0x3a, 0x3a, 0x3a));
        grad(&p, hr, 8.0, darken(base, 0.15), pal.panel);
        let cov = Rect::from_min_size(Pos2::new(hr.left() + 20.0, hr.top() + 20.0), Vec2::splat(128.0));
        let header_track = Track { id: String::new(), title: bp.title.clone(),
            artist: bp.subtitle.clone(), thumb: bp.thumb.clone(), dur: 0.0, file: String::new() };
        self.cover(ui, cov, &header_track, pal);
        draw_text(&p, Pos2::new(hr.left() + 166.0, hr.top() + 26.0), kind_label, fid(13.0, 700),
            Color32::from_rgba_unmultiplied(255, 255, 255, 200));
        let title_lines = wrap2(&p, &bp.title, fid(32.0, 900), w - 200.0);
        let mut ty = hr.top() + 48.0;
        for l in &title_lines {
            draw_text(&p, Pos2::new(hr.left() + 166.0, ty), l, fid(32.0, 900), Color32::WHITE);
            ty += 38.0;
        }
        if !bp.subtitle.is_empty() {
            draw_text(&p, Pos2::new(hr.left() + 166.0, ty + 2.0),
                &trunc(&p, &bp.subtitle, fid(13.5, 400), w - 200.0), fid(13.5, 400),
                Color32::from_rgba_unmultiplied(255, 255, 255, 200));
            ty += 24.0;
        }
        if !bp.tracks.is_empty() {
            let total: f64 = bp.tracks.iter().map(|t| t.dur).sum();
            draw_text(&p, Pos2::new(hr.left() + 166.0, ty + 2.0),
                &format!("{} lagu{}", bp.tracks.len(),
                    if total > 0.0 { format!(" • {}", fmt_t(total)) } else { String::new() }),
                fid(13.0, 400), Color32::from_rgba_unmultiplied(255, 255, 255, 180));
        }
        ui.add_space(16.0);
        // aksi: putar/acak/simpan
        let (row, _) = ui.allocate_exact_size(Vec2::new(w, 56.0), Sense::hover());
        self.play_shuffle_btns(ui, row.left() + 112.0, row.top(), &bp.tracks, &bp.title, pal, "browse");
        if bp.saveable {
            let saved = self.store.is_saved(&bp.browse_id);
            let label = if saved { "✓ Tersimpan" } else { "Simpan ke Koleksi" };
            let bw = text_w(&p, label, fid(14.0, 800)) + 36.0;
            let br = Rect::from_min_size(Pos2::new(row.left() + 128.0, row.top() + 4.0), Vec2::new(bw, 44.0));
            if self.pill(ui, br, label,
                if saved { pal.accent } else { pal.card2 },
                if saved { Color32::BLACK } else { pal.text },
                fid(14.0, 800), format!("browse-save-{}", bp.browse_id)) {
                let item = SavedItem { browse_id: bp.browse_id.clone(),
                    kind: bp.kind.clone(), title: bp.title.clone(),
                    subtitle: bp.subtitle.clone(), thumb: bp.thumb.clone() };
                let on = self.store.toggle_saved(item);
                self.store.save();
                self.toast(if on { format!("{} disimpan ke Koleksi", kind_label) }
                    else { "Dihapus dari Koleksi".into() });
            }
        }
        if self.browse_loading {
            ui.add_space(10.0);
            let (r, _) = ui.allocate_exact_size(Vec2::new(w, 30.0), Sense::hover());
            draw_text(&p, Pos2::new(r.left(), r.top()),
                &format!("Memuat {}…", kind_label.to_lowercase()), fid(14.5, 600), pal.muted);
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(200));
        }
        if !bp.desc.trim().is_empty() {
            ui.add_space(12.0);
            let lines = wrap2(&p, bp.desc.trim(), fid(13.5, 400), w - 8.0);
            let (r, _) = ui.allocate_exact_size(Vec2::new(w, lines.len() as f32 * 20.0 + 6.0), Sense::hover());
            for (i, l) in lines.iter().enumerate() {
                draw_text(&p, Pos2::new(r.left(), r.top() + i as f32 * 20.0), l, fid(13.5, 400), pal.muted);
            }
        }
        if !bp.tracks.is_empty() {
            ui.add_space(14.0);
            self.section_head(ui, if bp.kind == "artist" { "Lagu teratas" } else { "Daftar lagu" }, "", pal);
            for (i, t) in bp.tracks.iter().enumerate() {
                self.track_row(ui, t, &bp.tracks, Some(i + 1), &fmt_t(t.dur), pal, "browse");
            }
        }
        // section terkait (album lain, artis terkait, playlist terkait, dst)
        for (title, items) in &bp.sections {
            if items.is_empty() { continue; }
            ui.add_space(20.0);
            self.section_head(ui, if title.is_empty() { "Terkait" } else { title }, "", pal);
            let ctx_tracks: Vec<Track> = items.iter().filter_map(|e| e.track.clone()).collect();
            for e in items.iter().take(12) {
                match &e.track {
                    Some(t) if e.kind == "song" || e.kind == "video" => {
                        self.track_row(ui, t, &ctx_tracks, None, &fmt_t(t.dur), pal, "browse-sec");
                    }
                    _ => self.entity_row(ui, e, pal, "browse-sec"),
                }
            }
        }
        if !self.browse_loading && bp.tracks.is_empty() && bp.sections.is_empty() {
            ui.add_space(16.0);
            let (r, _) = ui.allocate_exact_size(Vec2::new(w, 30.0), Sense::hover());
            draw_text(&p, Pos2::new(r.left(), r.top()),
                if bp.kind == "mix" { "Putar beberapa lagu dulu, mix akan terbentuk dari seleramu." }
                else { "Isi halaman ini belum bisa dimuat. Coba kembali lalu buka lagi." },
                fid(14.0, 400), pal.muted);
        }
        ui.add_space(24.0);
    }
    fn page_stats(&mut self, ui: &mut egui::Ui, pal: &Pal) {
        let w = ui.available_width();
        let p = ui.painter().clone();
        let prof = self.store.profile_stats();
        let period_days = match self.stats_period { 0 => Some(30), 1 => Some(365), _ => None };
        let period_label = match self.stats_period {
            0 => "30 hari terakhir", 1 => "1 tahun terakhir", _ => "semua waktu",
        };
        // offset zona lokal dari chrono (detik dari UTC)
        let tz = { use chrono::Offset; chrono::Local::now().offset().fix().local_minus_utc() as i64 };
        let wrapped = core_a::compute_wrapped(
            &self.store.wrapped_events(), store::now_secs(), period_days, tz);
        let has_events = wrapped.total_plays > 0;
        let (hr, _) = ui.allocate_exact_size(Vec2::new(w, 150.0), Sense::hover());
        grad(&p, hr, 12.0, darken(pal.accent, 0.45), pal.panel);
        draw_text(&p, Pos2::new(hr.left() + 20.0, hr.top() + 18.0), "ADI PLAY WRAPPED",
            fid(12.0, 800), Color32::from_rgba_unmultiplied(255, 255, 255, 200));
        draw_text(&p, Pos2::new(hr.left() + 20.0, hr.top() + 40.0), "Statistik dengarmu",
            fid(30.0, 900), Color32::WHITE);
        let total_min = if has_events {
            (wrapped.total_secs / 60.0).round() as u64
        } else { prof.total_minutes };
        let total_plays = if has_events { wrapped.total_plays as u64 } else { prof.total_plays };
        draw_text(&p, Pos2::new(hr.left() + 20.0, hr.top() + 84.0),
            &format!("{}× diputar • {} menit mendengar • {}",
                fmt_num(total_plays), fmt_num(total_min), period_label),
            fid(15.0, 700), Color32::from_rgba_unmultiplied(255, 255, 255, 225));
        draw_text(&p, Pos2::new(hr.left() + 20.0, hr.top() + 110.0),
            &format!("{} lagu unik • {} artis • {} favorit • {} unduhan ({})",
                if has_events { wrapped.unique_songs } else { prof.unique_songs },
                if has_events { wrapped.unique_artists } else { prof.artist_count },
                prof.favorites, prof.downloads, fmt_bytes(prof.downloads_bytes)),
            fid(13.5, 400), Color32::from_rgba_unmultiplied(255, 255, 255, 190));
        ui.add_space(14.0);
        // pilihan periode
        {
            let (row, _) = ui.allocate_exact_size(Vec2::new(w, 38.0), Sense::hover());
            let mut cx = row.left();
            for (i, label) in ["30 hari", "1 tahun", "Semua"].iter().enumerate() {
                let bw = text_w(&p, label, fid(13.5, 700)) + 30.0;
                let br = Rect::from_min_size(Pos2::new(cx, row.top()), Vec2::new(bw, 36.0));
                let active = self.stats_period == i;
                if self.pill(ui, br, label,
                    if active { Color32::WHITE } else { pal.card2 },
                    if active { pal.panel } else { pal.text },
                    fid(13.5, 700), format!("stats-period-{}", i)) {
                    self.stats_period = i;
                }
                cx += bw + 8.0;
            }
        }
        ui.add_space(14.0);
        let peak_txt = wrapped.peak_hour
            .map(|h| format!("{:02}.00", h)).unwrap_or_else(|| "–".into());
        let cards: Vec<(String, String)> = vec![
            (fmt_num(total_plays), "total putar".into()),
            (fmt_num(total_min), "menit dengar".into()),
            (format!("{}", if has_events { wrapped.unique_songs } else { prof.unique_songs }), "lagu unik".into()),
            (format!("{}", if has_events { wrapped.unique_artists } else { prof.artist_count }), "artis".into()),
            (format!("{}", wrapped.active_days), "hari aktif".into()),
            (format!("{} hari", wrapped.streak_days), "streak sekarang".into()),
            (format!("{:.0} mnt", wrapped.avg_minutes_per_active_day), "rata-rata / hari aktif".into()),
            (peak_txt, "jam paling sering".into()),
            (format!("{:.0}%", wrapped.repeat_rate * 100.0), "putar ulang lagu sama".into()),
            (format!("{}", wrapped.discoveries), "lagu baru ditemukan".into()),
            (fmt_t(wrapped.longest_session_secs), "sesi terpanjang".into()),
            (fmt_bytes(prof.downloads_bytes), "unduhan offline".into()),
        ];
        let cols = 3usize;
        let gap = 12.0;
        let cw = (w - gap * (cols as f32 - 1.0)) / cols as f32;
        let rows = (cards.len() + cols - 1) / cols;
        let (gr, _) = ui.allocate_exact_size(
            Vec2::new(w, rows as f32 * 92.0 + rows.saturating_sub(1) as f32 * gap), Sense::hover());
        for (i, (num, label)) in cards.iter().enumerate() {
            let r = Rect::from_min_size(
                Pos2::new(gr.left() + (i % cols) as f32 * (cw + gap),
                          gr.top() + (i / cols) as f32 * (92.0 + gap)),
                Vec2::new(cw, 92.0));
            rrect(&p, r, 10.0, pal.card);
            draw_text(&p, Pos2::new(r.left() + 16.0, r.top() + 14.0),
                &trunc(&p, num, fid(26.0, 900), cw - 28.0), fid(26.0, 900), pal.accent);
            draw_text(&p, Pos2::new(r.left() + 16.0, r.top() + 52.0), label, fid(13.0, 600), pal.muted);
        }
        // bagikan Wrapped
        ui.add_space(14.0);
        let (row, _) = ui.allocate_exact_size(Vec2::new(w, 48.0), Sense::hover());
        let br = Rect::from_min_size(row.min, Vec2::new(220.0, 46.0));
        if self.pill(ui, br, "Bagikan Wrapped", pal.accent, Color32::BLACK,
            fid(14.5, 800), "stats-share".into()) {
            let top = wrapped.top_songs.first().cloned()
                .or_else(|| self.top_song_tracks(1).into_iter().next()
                    .map(|(t, n)| (t.id, t.title, t.artist, n as usize, 0.0)));
            let (track, lines) = match top {
                Some((id, title, artist, plays, _)) => {
                    let thumb = self.store.stats.get(&id).map(|s| s.thumb.clone()).unwrap_or_default();
                    (Track { id, title: title.clone(), artist, thumb, dur: 0.0, file: String::new() },
                     vec![
                        format!("{}× diputar • {} menit • {}", fmt_num(total_plays), fmt_num(total_min), period_label),
                        format!("Lagu teratas: {} ({}×)", title, plays),
                        format!("Streak {} hari • jam favorit {}", wrapped.streak_days,
                            wrapped.peak_hour.map(|h| format!("{:02}.00", h)).unwrap_or_else(|| "–".into())),
                     ])
                }
                None => (Track { id: String::new(), title: "AdiPlay Wrapped".into(),
                    artist: "Adi".into(), thumb: String::new(), dur: 0.0, file: String::new() },
                    vec![format!("{}× diputar", fmt_num(total_plays))]),
            };
            self.share_open(track, lines);
        }
        if !has_events && prof.total_plays == 0 {
            ui.add_space(16.0);
            let (r, _) = ui.allocate_exact_size(Vec2::new(w, 52.0), Sense::hover());
            draw_text(&p, Pos2::new(r.left(), r.top()),
                "Belum ada statistik. Putar lagu, nanti Wrapped-mu terbentuk di sini.",
                fid(14.5, 400), pal.muted);
            ui.add_space(24.0);
            return;
        }
        // pola dengar: hari + jam
        if has_events {
            ui.add_space(20.0);
            self.section_head(ui, "Pola dengar", "Kapan kamu paling sering mendengar", pal);
            let days = ["Sen", "Sel", "Rab", "Kam", "Jum", "Sab", "Min"];
            let max_day = wrapped.weekday_secs.iter().copied().fold(1.0f64, f64::max);
            let (dr, _) = ui.allocate_exact_size(Vec2::new(w, 96.0), Sense::hover());
            let col_w = w / 7.0;
            for i in 0..7 {
                let frac = (wrapped.weekday_secs[i] / max_day) as f32;
                let bh = 8.0 + frac * 52.0;
                let bar = Rect::from_min_size(
                    Pos2::new(dr.left() + i as f32 * col_w + col_w * 0.22, dr.top() + 62.0 - bh),
                    Vec2::new(col_w * 0.56, bh));
                rrect(&p, bar, 4.0, if frac > 0.95 { pal.accent } else { pal.card2 });
                draw_text(&p, Pos2::new(dr.left() + i as f32 * col_w + col_w * 0.22, dr.top() + 70.0),
                    days[i], fid(12.0, 700), pal.muted);
            }
            let max_hour = wrapped.hour_secs.iter().copied().fold(1.0f64, f64::max);
            let (hr2, _) = ui.allocate_exact_size(Vec2::new(w, 84.0), Sense::hover());
            let col_w = w / 24.0;
            for h in 0..24 {
                let frac = (wrapped.hour_secs[h] / max_hour) as f32;
                let bh = 4.0 + frac * 44.0;
                let bar = Rect::from_min_size(
                    Pos2::new(hr2.left() + h as f32 * col_w + 1.0, hr2.top() + 52.0 - bh),
                    Vec2::new((col_w - 3.0).max(2.0), bh));
                rrect(&p, bar, 2.0,
                    if Some(h) == wrapped.peak_hour { pal.accent } else { pal.card2 });
                if h % 6 == 0 {
                    draw_text(&p, Pos2::new(hr2.left() + h as f32 * col_w, hr2.top() + 60.0),
                        &format!("{:02}", h), fid(11.0, 600), pal.muted);
                }
            }
        }
        // lagu teratas (Wrapped periode ini; fallback stats lama)
        let top_tracks: Vec<(Track, usize)> = if has_events {
            wrapped.top_songs.iter().map(|(id, title, artist, plays, _)| {
                let thumb = self.store.stats.get(id).map(|s| s.thumb.clone()).unwrap_or_default();
                (Track { id: id.clone(), title: title.clone(), artist: artist.clone(),
                    thumb, dur: 0.0, file: String::new() }, *plays)
            }).collect()
        } else {
            self.top_song_tracks(20).into_iter().map(|(t, n)| (t, n as usize)).collect()
        };
        if !top_tracks.is_empty() {
            ui.add_space(20.0);
            self.section_head(ui, "Lagu teratas", "Paling sering kamu putar", pal);
            let tracks: Vec<Track> = top_tracks.iter().map(|(t, _)| t.clone()).collect();
            let max_plays = top_tracks.first().map(|(_, n)| *n).unwrap_or(1).max(1);
            for (i, (t, plays)) in top_tracks.iter().enumerate() {
                self.track_row(ui, t, &tracks, Some(i + 1), &format!("{}×", plays), pal, "stats-top");
                let (bar_r, _) = ui.allocate_exact_size(Vec2::new(w, 10.0), Sense::hover());
                let bar = Rect::from_min_size(Pos2::new(bar_r.left() + 44.0, bar_r.top()),
                    Vec2::new((w - 120.0) * (*plays as f32 / max_plays as f32), 4.0));
                rrect(&p, bar, 2.0, pal.accent);
            }
        }
        // artis teratas
        let artists: Vec<(String, usize)> = if has_events {
            wrapped.top_artists.iter().map(|(n, plays, _)| (n.clone(), *plays)).collect()
        } else {
            self.store.top_artists(10).into_iter().map(|(n, c)| (n, c as usize)).collect()
        };
        if !artists.is_empty() {
            ui.add_space(20.0);
            self.section_head(ui, "Artis teratas", "", pal);
            let max_n = artists.first().map(|(_, n)| *n).unwrap_or(1).max(1);
            for (i, (name, n)) in artists.iter().enumerate() {
                let (r, _) = ui.allocate_exact_size(Vec2::new(w, 52.0), Sense::hover());
                let resp = self.hit(ui, r, format!("stats-artist-{}", name))
                    .on_hover_text(format!("Lihat artis {}", name));
                if resp.hovered() { rrect(&p, r, 6.0, pal.card); }
                let av = Pos2::new(r.left() + 26.0, r.center().y);
                p.circle_filled(av, 20.0, mix(pal.accent, Color32::BLACK, 0.35));
                let initial = name.chars().next().unwrap_or('A').to_uppercase().to_string();
                draw_text(&p, Pos2::new(av.x - 6.0, av.y - 10.0), &initial, fid(16.0, 800), Color32::WHITE);
                draw_text(&p, Pos2::new(r.left() + 58.0, r.top() + 6.0),
                    &format!("{}. {}", i + 1, name), fid(15.5, 700), pal.text);
                draw_text(&p, Pos2::new(r.left() + 58.0, r.top() + 29.0),
                    &format!("{}× diputar", n), fid(12.5, 400), pal.muted);
                let bar = Rect::from_min_size(Pos2::new(r.right() - 220.0, r.center().y - 3.0),
                    Vec2::new(180.0 * (*n as f32 / max_n as f32), 6.0));
                rrect(&p, Rect::from_min_size(Pos2::new(r.right() - 220.0, r.center().y - 3.0),
                    Vec2::new(180.0, 6.0)), 3.0, pal.card2);
                rrect(&p, bar, 3.0, pal.accent);
                if resp.clicked() { self.open_artist(name.clone()); }
            }
        }
        ui.add_space(24.0);
    }
    fn page_artist(&mut self, ui: &mut egui::Ui, pal: &Pal) {
        let w = ui.available_width();
        let p = ui.painter().clone();
        let tracks = self.artist_tracks.clone();
        let (hr, _) = ui.allocate_exact_size(Vec2::new(w, 150.0), Sense::hover());
        let base = tracks.first()
            .and_then(|t| self.cover_avg.get(&t.thumb).copied())
            .unwrap_or(Color32::from_rgb(0x3a, 0x3a, 0x3a));
        grad(&p, hr, 8.0, darken(base, 0.15), pal.panel);
        if let Some(t0) = tracks.first() {
            let cov = Rect::from_min_size(Pos2::new(hr.left() + 20.0, hr.top() + 20.0), Vec2::splat(110.0));
            self.cover(ui, cov, t0, pal);
        }
        draw_text(&p, Pos2::new(hr.left() + 150.0, hr.top() + 34.0), "Artis", fid(13.0, 700),
            Color32::from_rgba_unmultiplied(255, 255, 255, 200));
        draw_text(&p, Pos2::new(hr.left() + 150.0, hr.top() + 54.0),
            &trunc(&p, &self.artist_name.clone(), fid(34.0, 900), w - 180.0),
            fid(34.0, 900), Color32::WHITE);
        draw_text(&p, Pos2::new(hr.left() + 150.0, hr.top() + 104.0),
            &format!("{} lagu teratas", tracks.len()), fid(13.5, 400),
            Color32::from_rgba_unmultiplied(255, 255, 255, 200));
        ui.add_space(16.0);
        if self.artist_loading {
            let (r, _) = ui.allocate_exact_size(Vec2::new(w, 30.0), Sense::hover());
            draw_text(&p, Pos2::new(r.left(), r.top()), "Memuat lagu artis…", fid(14.5, 600), pal.muted);
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(200));
        } else if tracks.is_empty() {
            let (r, _) = ui.allocate_exact_size(Vec2::new(w, 30.0), Sense::hover());
            draw_text(&p, Pos2::new(r.left(), r.top()), "Lagu artis belum ditemukan.", fid(14.5, 400), pal.muted);
        } else {
            let (row, _) = ui.allocate_exact_size(Vec2::new(w, 56.0), Sense::hover());
            self.play_shuffle_btns(ui, row.left() + 112.0, row.top(), &tracks,
                &self.artist_name.clone(), pal, "artist");
            let br = Rect::from_min_size(Pos2::new(row.left() + 128.0, row.top() + 4.0), Vec2::new(196.0, 44.0));
            if self.pill(ui, br, "Buka halaman artis", pal.card2, pal.text,
                fid(14.0, 700), "artist-open-page".into()) {
                self.search_q = self.artist_name.clone();
                self.search_filter = "artists".into();
                self.go(Page::Search);
                self.do_search();
            }
            ui.add_space(10.0);
            for (i, t) in tracks.iter().enumerate() {
                self.track_row(ui, t, &tracks, Some(i + 1), &fmt_t(t.dur), pal, "artist");
            }
        }
        ui.add_space(24.0);
    }

    fn settings_section(&self, ui: &mut egui::Ui, title: &str, pal: &Pal) {
        let w = ui.available_width();
        let p = ui.painter().clone();
        ui.add_space(18.0);
        let (r, _) = ui.allocate_exact_size(Vec2::new(w, 32.0), Sense::hover());
        draw_text(&p, Pos2::new(r.left(), r.top()), title, fid(18.0, 800), pal.text);
    }
    fn cycle_row(&mut self, ui: &mut egui::Ui, title: &str, sub: &str, label: &str,
                 pal: &Pal, id: &str) -> bool {
        let w = ui.available_width();
        let (r, _) = ui.allocate_exact_size(Vec2::new(w, 64.0), Sense::hover());
        let p = ui.painter().clone();
        draw_text(&p, Pos2::new(r.left(), r.top() + 8.0), title, fid(15.5, 700), pal.text);
        draw_text(&p, Pos2::new(r.left(), r.top() + 32.0),
            &trunc(&p, sub, fid(13.0, 400), w - 220.0), fid(13.0, 400), pal.muted);
        let bw = text_w(&p, label, fid(13.5, 800)) + 34.0;
        let br = Rect::from_min_size(Pos2::new(r.right() - bw, r.top() + 12.0), Vec2::new(bw, 40.0));
        self.pill(ui, br, label, pal.card2, pal.text, fid(13.5, 800), id.to_string())
    }
    fn input_row(&mut self, ui: &mut egui::Ui, value: &mut String, hint: &str,
                 btn: &str, pal: &Pal, id: &str) -> bool {
        let w = ui.available_width();
        let p = ui.painter().clone();
        let (row, _) = ui.allocate_exact_size(Vec2::new(w, 48.0), Sense::hover());
        rrect(&p, Rect::from_min_max(row.min, Pos2::new(row.right() - 190.0, row.bottom())), 24.0, pal.card);
        let edit_rect = Rect::from_min_max(Pos2::new(row.left() + 18.0, row.top() + 8.0),
            Pos2::new(row.right() - 206.0, row.bottom() - 8.0));
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(edit_rect));
        let r = child.add(egui::TextEdit::singleline(value).hint_text(hint)
            .font(fid(14.0, 400)).text_color(pal.text).frame(false));
        if r.has_focus() { self.text_typing = true; }
        let br = Rect::from_min_size(Pos2::new(row.right() - 178.0, row.top()), Vec2::new(178.0, 48.0));
        self.pill(ui, br, btn, pal.accent, Color32::BLACK, fid(14.0, 800), id.to_string())
    }
    fn page_settings(&mut self, ui: &mut egui::Ui, pal: &Pal) {
        let w = ui.available_width();
        let p = ui.painter().clone();
        let (hr, _) = ui.allocate_exact_size(Vec2::new(w, 56.0), Sense::hover());
        draw_text(&p, Pos2::new(hr.left(), hr.top()), "Pengaturan", fid(28.0, 900), pal.text);
        draw_text(&p, Pos2::new(hr.left(), hr.top() + 36.0),
            &format!("AdiPlay {} · Musikmu, tanpa jeda.", VERSION), fid(13.0, 400), pal.muted);
        ui.add_space(6.0);
        if !self.shot_integrations.is_empty() {
            match self.shot_integrations.as_str() {
                "theme" => self.settings_theme_json(ui, pal),
                "discord" => self.settings_discord(ui, pal),
                "lastfm" => self.settings_lastfm(ui, pal),
                "cast" => self.settings_cast(ui, pal),
                "audd" => self.settings_audd(ui, pal),
                _ => self.settings_integrations(ui, pal),
            }
            ui.add_space(24.0);
            return;
        }

        self.settings_section(ui, "Profil", pal);
        {
            let mut name = self.profile_input.clone();
            if self.input_row(ui, &mut name, "Nama profil kamu", "Simpan nama", pal, "set-profile-name") {
                self.profile_input = name;
                self.save_profile_name();
            } else {
                self.profile_input = name;
            }
        }
        self.settings_section(ui, "Pemutaran", pal);
        if let Some(v) = self.toggle_row(ui, "Kualitas audio",
            "Tinggi untuk suara terbaik, Hemat untuk kuota irit (ganti mulus saat bunyi)",
            !self.store.low_quality, "TINGGI", "HEMAT", pal, "set-quality") {
            self.store.low_quality = !v;
            self.store.save();
            self.switch_quality_now();
            self.toast(if v { "Kualitas Tinggi" } else { "Kualitas Hemat" });
        }
        if let Some(v) = self.toggle_row(ui, "Kualitas maksimum YouTube",
            "Paksa stream kualitas tertinggi, mengabaikan mode Hemat",
            self.store.yt_hq, "MAKSIMUM", "STANDAR", pal, "set-yt-hq") {
            self.store.yt_hq = v;
            self.store.save();
            self.switch_quality_now();
        }
        if let Some(v) = self.toggle_row(ui, "Autoplay radio",
            "Lagu habis, lanjut lagu setipe", self.store.autoplay, "NYALA", "MATI", pal, "set-autoplay") {
            self.store.autoplay = v;
            self.store.save();
            self.refresh_preload();
        }
        let cf_label = if self.store.crossfade_secs == 0 { "MATI (gapless)".to_string() }
            else { format!("{} DETIK", self.store.crossfade_secs) };
        if self.cycle_row(ui, "Crossfade antar lagu",
            "Lagu berikutnya masuk halus sebelum lagu ini habis", &cf_label, pal, "set-crossfade") {
            let v = self.store.cycle_crossfade();
            self.store.save();
            self.apply_player_settings();
            self.toast(if v == 0 { "Crossfade mati (gapless)".into() }
                else { format!("Crossfade {} detik", v) });
        }
        let speed_label = format!("{}×", format!("{:.2}", self.store.speed).trim_end_matches('0').trim_end_matches('.'));
        if self.cycle_row(ui, "Kecepatan putar",
            "0,5× sampai 2× (nada tetap, WSOLA)", &speed_label, pal, "set-speed") {
            let v = self.store.cycle_speed();
            self.store.save();
            self.apply_player_settings();
            self.toast(format!("Kecepatan {}×", v));
        }
        if let Some(v) = self.toggle_row(ui, "SponsorBlock",
            "Lewati sponsor/intro/outro otomatis", self.store.sponsorblock,
            "NYALA", "MATI", pal, "set-sponsorblock") {
            self.store.sponsorblock = v;
            self.store.save();
            if v {
                if let Some(cur) = self.current.clone() { self.fetch_sponsor(&cur.id); }
            } else {
                self.player.clear_segments();
                self.pending_segments = None;
            }
        }
        if let Some(v) = self.toggle_row(ui, "Notifikasi lagu berganti",
            "Notifikasi Windows saat lagu baru mulai", self.store.notifications,
            "NYALA", "MATI", pal, "set-notifications") {
            self.store.notifications = v;
            self.store.save();
            if v { notify_windows("AdiPlay", "Notifikasi lagu berganti dinyalakan"); }
        }
        if let Some(v) = self.toggle_row(ui, "Mode karaoke lirik",
            "Lirik besar, baris aktif menonjol", self.store.karaoke,
            "NYALA", "MATI", pal, "set-karaoke") {
            self.store.karaoke = v;
            self.store.save();
        }
        if let Some(v) = self.toggle_row(ui, "Kurangi animasi",
            "Gerakan halus dimatikan (reduced motion)", self.reduced_motion,
            "DIKURANGI", "HALUS", pal, "set-reduced-motion") {
            self.reduced_motion = v;
            reduced_motion_save(v);
            self.toast(if v { "Animasi dikurangi" } else { "Animasi halus dinyalakan" });
        }

        self.settings_section(ui, "Tampilan & suara", pal);
        if let Some(v) = self.toggle_row(ui, "Tema terang",
            "Tampilan terang atau gelap", self.store.light, "TERANG", "GELAP", pal, "set-theme") {
            self.store.light = v;
            self.clear_custom_theme();
            self.store.save();
        }
        let (r, _) = ui.allocate_exact_size(Vec2::new(w, 64.0), Sense::hover());
        draw_text(&p, Pos2::new(r.left(), r.top() + 8.0), "Volume", fid(15.5, 700), pal.text);
        draw_text(&p, Pos2::new(r.left(), r.top() + 32.0),
            &if self.store.muted { "Dimatikan (M)".to_string() }
             else { format!("{}%", (self.store.volume * 100.0) as i32) },
            fid(13.0, 400), pal.muted);
        if self.icon_btn(ui, Pos2::new(r.right() - 292.0, r.center().y), 16.0,
            if self.store.muted { Ic::Mute } else { Ic::Vol }, pal.text, None, "set-mute".into()) {
            self.toggle_mute();
        }
        let bar = Rect::from_min_size(Pos2::new(r.right() - 260.0, r.top() + 26.0), Vec2::new(260.0, 6.0));
        if let Some(v) = self.slider(ui, bar, self.store.volume, pal, "set-volume") {
            self.set_volume(v);
        }
        let (r, _) = ui.allocate_exact_size(Vec2::new(w, 76.0), Sense::hover());
        draw_text(&p, Pos2::new(r.left(), r.top() + 8.0), "Tema warna", fid(15.5, 700), pal.text);
        let accents = [("green", "Hijau"), ("gold", "Emas"), ("purple", "Ungu"), ("blue", "Biru")];
        let mut cx = r.left();
        for (name, label) in accents {
            let c = Pos2::new(cx + 22.0, r.top() + 52.0);
            let resp = self.hit(ui, Rect::from_center_size(c, Vec2::splat(44.0)), format!("acc-{}", name))
                .on_hover_text(format!("Aksen {}", label));
            let hov = self.anim(ui, format!("acchov-{}", name), if resp.hovered() { 1.0 } else { 0.0 }, 0.15);
            p.circle_filled(c, 17.0 + 2.0 * hov, accent_of(name));
            if self.store.accent == name {
                p.circle_stroke(c, 21.0, Stroke::new(2.0, pal.text));
                icon(&p, Ic::Check, c, 18.0, Color32::BLACK);
            }
            draw_text(&p, Pos2::new(c.x + 26.0, c.y - 9.0), label, fid(13.5, 600), pal.muted);
            if resp.clicked() {
                self.store.accent = name.to_string();
                self.clear_custom_theme();
                self.store.save();
            }
            cx += 118.0;
        }

        self.settings_section(ui, "Equalizer & normalisasi", pal);
        if let Some(v) = self.toggle_row(ui, "Normalisasi volume",
            "Samakan keras antar lagu (maks +4 dB, limiter aman anti-clipping)",
            self.store.normalize, "NYALA", "MATI", pal, "set-normalize") {
            self.store.normalize = v;
            self.store.save();
            self.apply_player_settings();
            self.toast(if v { "Normalisasi nyala (default aman)" } else { "Normalisasi mati" });
        }
        // preset EQ (bungkus baris)
        {
            let (r0, _) = ui.allocate_exact_size(Vec2::new(w, 26.0), Sense::hover());
            draw_text(&p, Pos2::new(r0.left(), r0.top() + 4.0),
                &format!("Preset EQ: {}", self.store.eq_preset), fid(15.5, 700), pal.text);
            let mut cx = r0.left();
            let mut cy = r0.bottom() + 4.0;
            let (prow, _) = ui.allocate_exact_size(Vec2::new(w, 92.0), Sense::hover());
            cy = prow.top();
            for preset in core_a::EQ_PRESETS {
                let bw = text_w(&p, preset.name, fid(13.0, 700)) + 26.0;
                if cx + bw > prow.right() { cx = prow.left(); cy += 44.0; }
                let br = Rect::from_min_size(Pos2::new(cx, cy), Vec2::new(bw, 38.0));
                let active = self.store.eq_preset == preset.name;
                if self.pill(ui, br, preset.name,
                    if active { pal.accent } else { pal.card2 },
                    if active { pal.panel } else { pal.text },
                    fid(13.0, 700), format!("eq-preset-{}", preset.name)) {
                    self.store.eq_preset = preset.name.to_string();
                    self.store.eq_gains = preset.gains;
                    self.store.save();
                    self.apply_player_settings();
                    self.toast(format!("EQ {}", preset.name));
                }
                cx += bw + 8.0;
            }
        }
        // slider 5 band
        for i in 0..5 {
            let (r, _) = ui.allocate_exact_size(Vec2::new(w, 44.0), Sense::hover());
            draw_text(&p, Pos2::new(r.left(), r.top() + 10.0),
                core_a::EQ_BAND_LABELS[i], fid(14.0, 700), pal.text);
            let gain = self.store.eq_gains[i];
            let bar = Rect::from_min_size(Pos2::new(r.left() + 92.0, r.top() + 19.0),
                Vec2::new((w - 92.0 - 86.0).max(120.0), 6.0));
            // garis tengah 0 dB
            p.line_segment([Pos2::new(bar.center().x, bar.top() - 6.0),
                Pos2::new(bar.center().x, bar.bottom() + 6.0)],
                Stroke::new(1.0, pal.muted));
            let val = (gain + 12.0) / 24.0;
            if let Some(v) = self.slider(ui, bar, val, pal, &format!("eq-band-{}", i)) {
                let db = (v * 24.0 - 12.0).round();
                if (db - gain).abs() >= 0.5 {
                    self.store.eq_gains[i] = core_a::clamp_eq_gain(db);
                    self.store.eq_preset = "Kustom".into();
                    self.store.save();
                    self.apply_player_settings();
                }
            }
            draw_text(&p, Pos2::new(r.right() - 72.0, r.top() + 10.0),
                &format!("{:+.0} dB", gain), fid(13.5, 700),
                if gain == 0.0 { pal.muted } else { pal.accent });
        }
        {
            let (row, _) = ui.allocate_exact_size(Vec2::new(w, 46.0), Sense::hover());
            let br = Rect::from_min_size(row.min, Vec2::new(150.0, 42.0));
            if self.pill(ui, br, "Reset EQ datar", pal.card2, pal.text,
                fid(13.5, 700), "eq-reset".into()) {
                self.store.eq_gains = [0.0; 5];
                self.store.eq_preset = "Datar".into();
                self.store.save();
                self.apply_player_settings();
                self.toast("EQ datar");
            }
            draw_text(&p, Pos2::new(row.left() + 164.0, row.top() + 12.0),
                "Preamp otomatis + limiter 0,89 menjaga preset agresif tetap aman.",
                fid(12.5, 400), pal.muted);
        }
        if let Some(v) = self.toggle_row(ui, "Prefetch luas (klik cepat)",
            "Hangatkan antrean/radio/beranda/cari di latar; mode Hemat hanya antrean",
            self.store.prefetch_wide, "NYALA", "MATI", pal, "set-prefetch-wide") {
            self.store.prefetch_wide = v;
            self.store.save();
        }
        {
            let lat = core_a::latency_stats(&self.store.click_latency_ms);
            let (r, _) = ui.allocate_exact_size(Vec2::new(w, 30.0), Sense::hover());
            let txt = if lat.count == 0 {
                "Latensi klik → bunyi: belum ada sampel (putar lagu, nanti terukur di sini)".to_string()
            } else {
                format!("Latensi klik → bunyi: terakhir {} ms • median {} ms • p95 {} ms ({} sampel)",
                    lat.last_ms, lat.median_ms, lat.p95_ms, lat.count)
            };
            draw_text(&p, Pos2::new(r.left(), r.top() + 4.0), &txt, fid(13.0, 600), pal.muted);
        }

        self.settings_section(ui, "Sleep timer", pal);
        let sleep_status = match self.sleep_until {
            Some(until) => {
                let secs = until.saturating_duration_since(std::time::Instant::now()).as_secs();
                format!("Musik dijeda dalam {}:{:02}", secs / 60, secs % 60)
            }
            None => "Isi menit bebas (1–240), lalu ketuk Mulai".to_string(),
        };
        let (r, _) = ui.allocate_exact_size(Vec2::new(w, 30.0), Sense::hover());
        draw_text(&p, Pos2::new(r.left(), r.top()), &sleep_status, fid(13.5, 600), pal.muted);
        ui.ctx().request_repaint_after(std::time::Duration::from_millis(500));
        let mut sleep_input = self.sleep_input.clone();
        if self.input_row(ui, &mut sleep_input, "Menit, contoh: 45", "Mulai sleep timer", pal, "set-sleep-start") {
            if let Ok(mins) = sleep_input.trim().parse::<u32>() {
                let mins = self.store.set_sleep_minutes(mins);
                self.store.save();
                if mins > 0 {
                    self.sleep_min = mins;
                    self.sleep_until = Some(std::time::Instant::now()
                        + std::time::Duration::from_secs(mins as u64 * 60));
                    self.toast(format!("Sleep timer {} menit", mins));
                }
            } else {
                self.toast("Isi sleep timer dengan angka menit ya");
            }
        }
        self.sleep_input = sleep_input;
        let (row, _) = ui.allocate_exact_size(Vec2::new(w, 44.0), Sense::hover());
        let mut px = row.left();
        for mins in [15u32, 30, 45, 60, 90] {
            let label = format!("{} mnt", mins);
            let bw = text_w(&p, &label, fid(13.0, 700)) + 26.0;
            let br = Rect::from_min_size(Pos2::new(px, row.top() + 4.0), Vec2::new(bw, 36.0));
            if self.pill(ui, br, &label, pal.card2, pal.text, fid(13.0, 700),
                format!("set-sleep-{}", mins)) {
                self.store.set_sleep_minutes(mins);
                self.store.save();
                self.sleep_min = mins;
                self.sleep_input = mins.to_string();
                self.sleep_until = Some(std::time::Instant::now()
                    + std::time::Duration::from_secs(mins as u64 * 60));
                self.toast(format!("Sleep timer {} menit", mins));
            }
            px += bw + 8.0;
        }
        if self.sleep_until.is_some() {
            let br = Rect::from_min_size(Pos2::new(px, row.top() + 4.0), Vec2::new(110.0, 36.0));
            if self.pill(ui, br, "Batalkan", pal.card2, pal.text, fid(13.0, 700), "set-sleep-cancel".into()) {
                self.sleep_until = None;
                self.sleep_min = 0;
                self.toast("Sleep timer dibatalkan");
            }
        }

        self.settings_section(ui, "Data & backup", pal);
        let prof = self.store.profile_stats();
        let (r, _) = ui.allocate_exact_size(Vec2::new(w, 30.0), Sense::hover());
        draw_text(&p, Pos2::new(r.left(), r.top()),
            &format!("Profil: {}× diputar • {} menit • {} favorit • {} playlist • {} unduhan ({})",
                fmt_num(prof.total_plays), fmt_num(prof.total_minutes), prof.favorites,
                prof.playlists, prof.downloads, fmt_bytes(prof.downloads_bytes)),
            fid(13.5, 600), pal.muted);
        let (row, _) = ui.allocate_exact_size(Vec2::new(w, 48.0), Sense::hover());
        let br = Rect::from_min_size(row.min, Vec2::new(230.0, 46.0));
        if self.pill(ui, br, "Lihat Statistik / Wrapped", pal.card2, pal.text,
            fid(14.0, 700), "set-stats".into()) {
            self.go(Page::Stats);
        }
        ui.add_space(8.0);
        let mut backup_path = self.backup_path.clone();
        if self.input_row(ui, &mut backup_path, "Path file backup .json",
            "Ekspor backup", pal, "set-backup-export") {
            let path = backup_path.trim().to_string();
            let store = self.store.clone();
            let tx = self.tx.clone();
            std::thread::spawn(move || {
                let msg = match migrate::export_backup_to_file(&store, std::path::Path::new(&path)) {
                    Ok(p) => format!("Backup tersimpan: {}", p.to_string_lossy()),
                    Err(e) => format!("Ekspor backup gagal: {}", e),
                };
                let _ = tx.send(Msg::Toast(msg));
            });
            self.settings_status = "Mengekspor backup…".into();
        }
        self.backup_path = backup_path;
        ui.add_space(8.0);
        let mut import_path = self.import_path.clone();
        let (row, _) = ui.allocate_exact_size(Vec2::new(w, 48.0), Sense::hover());
        rrect(&p, Rect::from_min_max(row.min, Pos2::new(row.right() - 330.0, row.bottom())), 24.0, pal.card);
        let edit_rect = Rect::from_min_max(Pos2::new(row.left() + 18.0, row.top() + 8.0),
            Pos2::new(row.right() - 346.0, row.bottom() - 8.0));
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(edit_rect));
        { let r = child.add(egui::TextEdit::singleline(&mut import_path)
            .hint_text("Path backup v2.9.9 / native .json").font(fid(14.0, 400))
            .text_color(pal.text).frame(false));
        if r.has_focus() { self.text_typing = true; } }
        let mut import_mode: Option<bool> = None; // Some(true)=gabung
        let br = Rect::from_min_size(Pos2::new(row.right() - 318.0, row.top()), Vec2::new(152.0, 48.0));
        if self.pill(ui, br, "Impor (ganti)", pal.accent, Color32::BLACK,
            fid(13.5, 800), "set-backup-import-replace".into()) { import_mode = Some(false); }
        let br = Rect::from_min_size(Pos2::new(row.right() - 158.0, row.top()), Vec2::new(158.0, 48.0));
        if self.pill(ui, br, "Impor (gabung)", pal.card2, pal.text,
            fid(13.5, 800), "set-backup-import-merge".into()) { import_mode = Some(true); }
        if let Some(merge) = import_mode {
            let path = import_path.trim().to_string();
            let tx = self.tx.clone();
            std::thread::spawn(move || {
                let res = std::fs::read_to_string(&path)
                    .map_err(|e| format!("Tidak bisa membaca file backup: {}", e));
                let _ = tx.send(Msg::ImportText(res, merge));
            });
            self.settings_status = "Mengimpor backup…".into();
        }
        self.import_path = import_path;
        ui.add_space(8.0);
        let mut yt_link = self.yt_link_input.clone();
        if self.input_row(ui, &mut yt_link, "Tempel link lagu/playlist/album/artis YouTube Music",
            "Impor link", pal, "set-yt-link") {
            self.import_yt_link(&yt_link);
        }
        self.yt_link_input = yt_link;
        ui.add_space(8.0);
        let (row, _) = ui.allocate_exact_size(Vec2::new(w, 48.0), Sense::hover());
        let br = Rect::from_min_size(row.min, Vec2::new(280.0, 46.0));
        if self.pill(ui, br, "Migrasi manual dari v2.9.9", pal.card2, pal.text,
            fid(14.0, 700), "set-migrate-manual".into()) {
            let mut found = false;
            for dir in migrate::webview_leveldb_candidates() {
                if dir.is_dir() {
                    let rep = migrate::migrate_from_leveldb(&mut self.store, &dir);
                    if !rep.keys_found.is_empty() {
                        found = true;
                        self.store.save();
                        self.migrate_status = format!(
                            "Migrasi manual: {} favorit, {} playlist, {} riwayat, {} tersimpan, {} statistik, {} unduhan IndexedDB.",
                            rep.favorites, rep.playlists, rep.history, rep.saved, rep.stats, rep.downloads);
                        break;
                    } else if !rep.skipped_reason.is_empty() {
                        self.migrate_status = rep.skipped_reason;
                    }
                }
            }
            if !found && self.migrate_status.is_empty() {
                self.migrate_status = "Data v2.9.9 (WebView2) tidak ditemukan. Pakai Ekspor backup di v2.9.9 lalu Impor di sini.".into();
            }
            let m = self.migrate_status.clone();
            self.toast(m);
            self.fetch_home();
        }
        if !self.migrate_status.is_empty() {
            ui.add_space(6.0);
            let lines = wrap2(&p, &self.migrate_status.clone(), fid(13.0, 400), w - 8.0);
            let (r, _) = ui.allocate_exact_size(Vec2::new(w, lines.len() as f32 * 19.0), Sense::hover());
            for (i, l) in lines.iter().enumerate() {
                draw_text(&p, Pos2::new(r.left(), r.top() + i as f32 * 19.0), l, fid(13.0, 400), pal.muted);
            }
        }
        if !self.settings_status.is_empty() {
            ui.add_space(6.0);
            let lines = wrap2(&p, &self.settings_status.clone(), fid(13.0, 600), w - 8.0);
            let (r, _) = ui.allocate_exact_size(Vec2::new(w, lines.len() as f32 * 19.0), Sense::hover());
            for (i, l) in lines.iter().enumerate() {
                draw_text(&p, Pos2::new(r.left(), r.top() + i as f32 * 19.0), l, fid(13.0, 600), pal.accent);
            }
        }

        self.settings_integrations(ui, pal);

        self.settings_section(ui, "Pembaruan", pal);
        {
            let (r, _) = ui.allocate_exact_size(Vec2::new(w, 30.0), Sense::hover());
            draw_text(&p, Pos2::new(r.left(), r.top()),
                &format!("Versi sekarang {} • GitHub Releases {}", VERSION, update::REPO),
                fid(13.5, 600), pal.muted);
            let status = if self.update_status.is_empty() {
                "Belum dicek di sesi ini.".to_string()
            } else { self.update_status.clone() };
            let lines = wrap_lines(&p, &status, fid(13.0, 600), w - 8.0);
            let shown = lines.len().min(4);
            let (r, _) = ui.allocate_exact_size(Vec2::new(w, shown as f32 * 19.0 + 4.0), Sense::hover());
            for (i, l) in lines.iter().take(shown).enumerate() {
                draw_text(&p, Pos2::new(r.left(), r.top() + i as f32 * 19.0), l, fid(13.0, 600),
                    if self.update_is_newer { pal.accent } else { pal.muted });
            }
            if self.update_downloading {
                if let Some((got, total)) = self.update_progress {
                    let (r, _) = ui.allocate_exact_size(Vec2::new(w, 22.0), Sense::hover());
                    let bar = Rect::from_min_size(Pos2::new(r.left(), r.top() + 6.0),
                        Vec2::new(w, 8.0));
                    rrect(&p, bar, 4.0, pal.card2);
                    let frac = if total > 0 {
                        (got as f32 / total as f32).clamp(0.0, 1.0)
                    } else { 0.0 };
                    if frac > 0.0 {
                        rrect(&p, Rect::from_min_size(bar.min,
                            Vec2::new(bar.width() * frac, bar.height())), 4.0, pal.accent);
                    }
                }
                ui.ctx().request_repaint_after(std::time::Duration::from_millis(250));
            }
            #[cfg(not(windows))]
            {
                let note = "Pasang otomatis hanya di Windows; di sistem ini pembaruan ditampilkan sebagai link/catatan dan file Setup bisa diunduh untuk dipasang manual di Windows.";
                let lines = wrap_lines(&p, note, fid(12.5, 400), w - 8.0);
                let (r, _) = ui.allocate_exact_size(
                    Vec2::new(w, lines.len() as f32 * 18.0 + 4.0), Sense::hover());
                for (i, l) in lines.iter().enumerate() {
                    draw_text(&p, Pos2::new(r.left(), r.top() + i as f32 * 18.0), l,
                        fid(12.5, 400), pal.muted);
                }
            }
            // baris tombol 1: cek + (lihat pembaruan | halaman rilis)
            let (row, _) = ui.allocate_exact_size(Vec2::new(w, 48.0), Sense::hover());
            let check_label = if self.update_checking { "Mengecek…" } else { "Cek pembaruan" };
            let bw = text_w(&p, check_label, fid(14.0, 700)) + 36.0;
            let br = Rect::from_min_size(row.min, Vec2::new(bw, 46.0));
            if self.pill(ui, br, check_label, pal.accent, Color32::BLACK,
                fid(14.0, 700), "upd-check".into()) {
                self.check_update(true);
            }
            let mut bx = row.left() + bw + 10.0;
            if self.update_is_newer {
                if let Some(rel) = self.update_release.clone() {
                    let label = format!("Lihat pembaruan {}", rel.tag);
                    let bw2 = text_w(&p, &label, fid(14.0, 700)) + 36.0;
                    let br = Rect::from_min_size(Pos2::new(bx, row.top()), Vec2::new(bw2, 46.0));
                    if self.pill(ui, br, &label, pal.card2, pal.text,
                        fid(14.0, 700), "upd-view".into()) {
                        self.update_dialog_open = true;
                    }
                    bx += bw2 + 10.0;
                }
            }
            let label = "Buka halaman rilis";
            let bw3 = text_w(&p, label, fid(14.0, 700)) + 36.0;
            if bx + bw3 <= row.right() {
                let br = Rect::from_min_size(Pos2::new(bx, row.top()), Vec2::new(bw3, 46.0));
                if self.pill(ui, br, label, pal.card2, pal.text,
                    fid(14.0, 700), "upd-open-release-set".into()) {
                    self.open_release_page();
                }
            } else {
                // layar sempit: tombol halaman rilis turun ke baris sendiri
                let (row2, _) = ui.allocate_exact_size(Vec2::new(w, 48.0), Sense::hover());
                let br = Rect::from_min_size(row2.min, Vec2::new(bw3, 46.0));
                if self.pill(ui, br, label, pal.card2, pal.text,
                    fid(14.0, 700), "upd-open-release-set".into()) {
                    self.open_release_page();
                }
            }
            if self.update_checking {
                ui.ctx().request_repaint_after(std::time::Duration::from_millis(250));
            }
        }

        self.settings_section(ui, "Pintasan keyboard", pal);
        let shortcuts = [
            "Spasi — putar / jeda",
            "Shift + → / ← — lagu berikutnya / sebelumnya",
            "→ / ← — maju / mundur 10 detik",
            "M — matikan / nyalakan suara",
            "↑ / ↓ — volume naik / turun",
            "Esc — tutup menu / dialog / layar penuh",
        ];
        for line in shortcuts {
            let (r, _) = ui.allocate_exact_size(Vec2::new(w, 24.0), Sense::hover());
            draw_text(&p, Pos2::new(r.left(), r.top()), line, fid(13.5, 400), pal.muted);
        }
        ui.add_space(18.0);
        let (r, _) = ui.allocate_exact_size(Vec2::new(w, 90.0), Sense::hover());
        rrect(&p, r, 8.0, pal.card);
        draw_text(&p, Pos2::new(r.left() + 18.0, r.top() + 14.0),
            &format!("AdiPlay {} (native, tanpa WebView2)", VERSION), fid(15.0, 700), pal.text);
        draw_text(&p, Pos2::new(r.left() + 18.0, r.top() + 40.0),
            "Tanpa iklan, tanpa login. Data koleksi tersimpan di perangkat ini.",
            fid(13.0, 400), pal.muted);
        draw_text(&p, Pos2::new(r.left() + 18.0, r.top() + 62.0),
            &format!("Folder data: {}", store::data_dir().to_string_lossy()),
            fid(12.0, 400), pal.muted);
        ui.add_space(24.0);
    }
    fn import_yt_link(&mut self, raw: &str) {
        match migrate::parse_yt_link(raw) {
            Ok(migrate::YtLink::Song { video_id, .. }) => {
                self.pending_resolve_song = Some(video_id.clone());
                self.toast("Membuka lagu dari link…");
                let id = video_id.clone();
                self.api(format!("/api/next?videoId={}", enc(&video_id)),
                    move |v| Msg::Next(id, v));
            }
            Ok(migrate::YtLink::Playlist { id }) => {
                let e = Entity { kind: "playlist".into(), title: "Playlist dari link".into(),
                    subtitle: String::new(), thumb: String::new(), browse_id: id,
                    params: String::new(), track: None };
                self.open_browse(&e);
            }
            Ok(migrate::YtLink::Album { id }) => {
                let e = Entity { kind: "album".into(), title: "Album dari link".into(),
                    subtitle: String::new(), thumb: String::new(), browse_id: id,
                    params: String::new(), track: None };
                self.open_browse(&e);
            }
            Ok(migrate::YtLink::Artist { browse_id }) => {
                let e = Entity { kind: "artist".into(), title: "Artis dari link".into(),
                    subtitle: String::new(), thumb: String::new(), browse_id,
                    params: String::new(), track: None };
                self.open_browse(&e);
            }
            Err(e) => {
                self.settings_status = e.clone();
                self.toast(e);
            }
        }
    }

    fn page_profile(&mut self, ui: &mut egui::Ui, pal: &Pal) {
        let w = ui.available_width();
        let p = ui.painter().clone();
        let prof = self.store.profile_stats();
        let (hr, _) = ui.allocate_exact_size(Vec2::new(w, 150.0), Sense::hover());
        grad(&p, hr, 8.0, darken(pal.accent, 0.55), pal.panel);
        let av = Pos2::new(hr.left() + 70.0, hr.center().y);
        p.circle_filled(av, 46.0, pal.accent);
        let ini = profile_initial(&self.store.profile_name);
        draw_text(&p, Pos2::new(av.x - text_w(&p, &ini, fid(40.0, 900)) / 2.0, av.y - 24.0), &ini, fid(40.0, 900), Color32::BLACK);
        draw_text(&p, Pos2::new(hr.left() + 138.0, hr.top() + 34.0), "Profil", fid(13.0, 700),
            Color32::from_rgba_unmultiplied(255, 255, 255, 200));
        draw_text(&p, Pos2::new(hr.left() + 138.0, hr.top() + 54.0), &self.store.profile_name.clone(), fid(34.0, 900), pal.text);
        draw_text(&p, Pos2::new(hr.left() + 138.0, hr.top() + 102.0),
            &format!("{}× diputar • {} menit mendengar", fmt_num(prof.total_plays), fmt_num(prof.total_minutes)),
            fid(13.5, 600), pal.muted);
        ui.add_space(16.0);
        let (r, _) = ui.allocate_exact_size(Vec2::new(w, 30.0), Sense::hover());
        draw_text(&p, Pos2::new(r.left(), r.top()),
            &format!("{} lagu disukai • {} playlist • {} tersimpan • {} unduhan ({})",
                prof.favorites, prof.playlists, self.store.saved.len(), prof.downloads,
                fmt_bytes(prof.downloads_bytes)),
            fid(14.0, 600), pal.text);
        if let Some((artist, n)) = self.store.top_artists(1).into_iter().next() {
            let (r, _) = ui.allocate_exact_size(Vec2::new(w, 28.0), Sense::hover());
            draw_text(&p, Pos2::new(r.left(), r.top()),
                &format!("Artis teratas: {} ({}×)", artist, n), fid(13.5, 400), pal.muted);
        }
        ui.add_space(14.0);
        let (er, _) = ui.allocate_exact_size(Vec2::new(w.min(560.0), 54.0), Sense::hover());
        draw_text(&p, Pos2::new(er.left(), er.top()), "Nama profil", fid(13.0, 700), pal.muted);
        let input_r = Rect::from_min_size(Pos2::new(er.left(), er.top() + 22.0), Vec2::new((er.width() - 116.0).max(180.0), 42.0));
        rrect(&p, input_r, 10.0, pal.card2);
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(input_r.shrink2(Vec2::new(14.0, 8.0))));
        let resp = child.add(egui::TextEdit::singleline(&mut self.profile_input)
            .id(egui::Id::new("profile-name-edit")).hint_text("Nama kamu")
            .font(fid(15.0, 700)).text_color(pal.text).frame(false));
        if resp.has_focus() { self.text_typing = true; }
        let br = Rect::from_min_size(Pos2::new(input_r.right() + 10.0, input_r.top()), Vec2::new(106.0, 42.0));
        if self.pill(ui, br, "Simpan", pal.accent, Color32::BLACK, fid(14.0, 800), "profile-edit-save".into()) {
            self.save_profile_name();
        }
        ui.add_space(14.0);
        let (row, _) = ui.allocate_exact_size(Vec2::new(w, 52.0), Sense::hover());
        let mut bx = row.left();
        for (label, page, id) in [("Statistik / Wrapped", Page::Stats, "prof-stats"),
            ("Koleksi Kamu", Page::Library, "prof-library"),
            ("Pengaturan", Page::Settings, "prof-settings")] {
            let bw = text_w(&p, label, fid(14.0, 700)) + 34.0;
            let br = Rect::from_min_size(Pos2::new(bx, row.top()), Vec2::new(bw, 46.0));
            if self.pill(ui, br, label, pal.card2, pal.text, fid(14.0, 700), id.into()) {
                self.go(page);
            }
            bx += bw + 10.0;
        }
        ui.add_space(24.0);
    }

    fn slider(&self, ui: &egui::Ui, bar: Rect, val: f32, pal: &Pal, id: &str) -> Option<f32> {
        let hit = Rect::from_min_max(Pos2::new(bar.left(), bar.top() - 10.0),
            Pos2::new(bar.right(), bar.bottom() + 10.0));
        let resp = ui.interact(hit, egui::Id::new(id.to_string()), Sense::click_and_drag());
        let p = ui.painter();
        rrect(p, bar, 3.0, Color32::from_rgba_unmultiplied(255, 255, 255, 70));
        let fill_w = bar.width() * val.clamp(0.0, 1.0);
        rrect(p, Rect::from_min_size(bar.min, Vec2::new(fill_w, bar.height())), 3.0,
            if resp.hovered() || resp.dragged() { pal.accent } else { pal.fg() });
        p.circle_filled(Pos2::new(bar.left() + fill_w, bar.center().y),
            if resp.hovered() || resp.dragged() { 7.0 } else { 5.5 }, Color32::WHITE);
        if resp.clicked() || resp.dragged() {
            if let Some(pos) = resp.interact_pointer_pos() {
                return Some(((pos.x - bar.left()) / bar.width()).clamp(0.0, 1.0));
            }
        }
        None
    }
}

impl App {
    fn progress_bar(&mut self, ui: &egui::Ui, rect: Rect, pal: &Pal, id: &str, on_dark: bool) {
        let st = self.player.snapshot();
        let dur = self.current_dur(&st);
        let disp_pos = if self.player_started { st.pos } else { self.restore_pos };
        let frac = if dur > 0.0 { (disp_pos / dur) as f32 } else { 0.0 };
        let buf_frac = if dur > 0.0 { (st.buffered_end / dur) as f32 } else { 0.0 };
        let p = ui.painter().clone();
        let hit = Rect::from_min_max(Pos2::new(rect.left(), rect.top() - 9.0),
            Pos2::new(rect.right(), rect.bottom() + 9.0));
        let resp = ui.interact(hit, egui::Id::new(id.to_string()), Sense::click_and_drag())
            .on_hover_text("Geser untuk melompat (←/→ 10 detik)");
        let hov = self.anim(ui, format!("prog-hov-{}", id),
            if resp.hovered() || resp.dragged() { 1.0 } else { 0.0 }, 0.15);
        let track_col = if on_dark { Color32::from_rgba_unmultiplied(255, 255, 255, 60) } else { pal.card2 };
        let h = rect.height() + 2.0 * hov;
        let bar = Rect::from_center_size(rect.center(), Vec2::new(rect.width(), h));
        rrect(&p, bar, h / 2.0, track_col);
        // bagian ter-buffer
        let bw = rect.width() * buf_frac.clamp(0.0, 1.0);
        if bw > 2.0 {
            rrect(&p, Rect::from_min_size(bar.min, Vec2::new(bw, h)), h / 2.0,
                Color32::from_rgba_unmultiplied(255, 255, 255, 110));
        }
        let fw = rect.width() * frac.clamp(0.0, 1.0);
        if fw > 2.0 {
            rrect(&p, Rect::from_min_size(bar.min, Vec2::new(fw, h)),
                h / 2.0, mix(pal.fg(), pal.accent, hov));
        }
        if hov > 0.05 {
            p.circle_filled(Pos2::new(rect.left() + fw, rect.center().y),
                4.0 + 3.0 * ease_out_back(hov), Color32::WHITE);
        }
        if st.buffering && self.current.is_some() {
            // titik buffering berdenyut di ujung progres
            let a = if self.reduced_motion { 160 }
                else { (140.0 + 100.0 * (self.frame as f32 * 0.2).sin().abs()) as u8 };
            p.circle_filled(Pos2::new(rect.left() + fw, rect.center().y), 5.0,
                Color32::from_rgba_unmultiplied(pal.accent.r(), pal.accent.g(), pal.accent.b(), a));
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(80));
        }
        if (resp.clicked() || resp.dragged()) && dur > 0.0 {
            if let Some(pos) = resp.interact_pointer_pos() {
                let f = ((pos.x - rect.left()) / rect.width()).clamp(0.0, 1.0) as f64;
                if self.player_started { self.player.seek(f * dur); }
                else { self.restore_pos = f * dur; }
            }
        }
    }

    fn np_panel(&mut self, ui: &mut egui::Ui, rect: Rect, pal: &Pal, ctx: &egui::Context) {
        let p = ui.painter().clone();
        let base = self.cover_base();
        grad_v(&p, rect, 12.0, if pal.light { mix(base, pal.panel, 0.97) } else { mix(darken(base, 0.08), pal.panel, 0.30) }, pal.panel);
        self.cover_blur_bg(ui, rect, 12.0, 105);
        if pal.light { grad_v(&p, rect, 12.0, Color32::from_rgba_unmultiplied(255,255,255,238), Color32::from_rgba_unmultiplied(255,255,255,252)); }
        else { grad_v(&p, rect, 12.0, Color32::from_rgba_unmultiplied(18,18,18,52), Color32::from_rgba_unmultiplied(18,18,18,205)); }
        let x = rect.left() + 14.0;
        let w = rect.width() - 28.0;
        let mut y = rect.top() + 10.0;
        // header
        if self.icon_btn(ui, Pos2::new(x + 18.0, y + 18.0), 18.0, Ic::ChevD, pal.fg(),
            Some(pal.chip()), "np-close".into()) {
            self.np_open = false;
            self.focus = false;
        }
        draw_text(&p, Pos2::new(x + 52.0, y + 12.0), "S E D A N G   D I P U T A R", fid(10.0, 700),
            pal.fg_a(190));
        let mut rx = rect.right() - 14.0 - 18.0;
        // sleep timer
        let sleep_col = if self.sleep_min > 0 { pal.accent } else { pal.fg() };
        if self.icon_btn(ui, Pos2::new(rx, y + 18.0), 18.0, Ic::Clock, sleep_col,
            Some(pal.chip()), "np-sleep".into()) {
            self.sleep_min = match self.sleep_min { 0 => 15, 15 => 30, 30 => 45, 45 => 60, _ => 0 };
            self.store.set_sleep_minutes(self.sleep_min);
            self.store.save();
            self.sleep_input = if self.sleep_min > 0 { self.sleep_min.to_string() } else { String::new() };
            self.sleep_until = if self.sleep_min > 0 {
                Some(std::time::Instant::now() + std::time::Duration::from_secs(self.sleep_min as u64 * 60))
            } else { None };
            self.toast(if self.sleep_min > 0 {
                format!("Sleep timer {} menit", self.sleep_min)
            } else { "Sleep timer mati".into() });
        }
        rx -= 46.0;
        if self.icon_btn(ui, Pos2::new(rx, y + 18.0), 18.0, Ic::Pip,
            if self.pip_open { pal.accent } else { pal.fg() },
            Some(pal.chip()), "np-pip".into()) {
            self.pip_open = !self.pip_open;
        }
        rx -= 46.0;
        if self.icon_btn(ui, Pos2::new(rx, y + 18.0), 18.0, Ic::Expand,
            if self.focus { pal.accent } else { pal.fg() },
            Some(pal.chip()), "np-focus".into()) {
            self.focus = !self.focus;
        }
        y += 44.0;
        // tabs
        let tabs = [(NpTab::Lagu, "Lagu"), (NpTab::Lirik, "Lirik"),
            (NpTab::Antrean, "Antrean"), (NpTab::Terkait, "Terkait")];
        let mut cx = x;
        for (tab, label) in tabs {
            let cw = text_w(&p, label, fid(11.5, 700)) + 18.0;
            let r = Rect::from_min_size(Pos2::new(cx, y), Vec2::new(cw, 26.0));
            let active = self.np_tab == tab;
            if self.pill(ui, r, label,
                if active { pal.fg() } else { pal.fg_a(38) },
                if active { pal.panel } else { pal.fg() },
                fid(11.5, 700), format!("np-tab-{}", label)) {
                self.np_tab = tab;
            }
            cx += cw + 4.0;
        }
        y += 34.0;
        p.line_segment([Pos2::new(x, y), Pos2::new(x + w, y)],
            Stroke::new(1.0, pal.fg_a(40)));
        y += 14.0;
        let content = Rect::from_min_max(Pos2::new(x, y), Pos2::new(x + w, rect.bottom() - 14.0));
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(content));
        child.set_clip_rect(content);
        match self.np_tab {
            NpTab::Lagu => {
                // cover besar + kontrol lebih tinggi dari panel: bisa di-scroll
                let vh = content.width() + 860.0;
                egui::ScrollArea::vertical().id_salt("np-lagu-scroll")
                    .show(&mut child, |ui| {
                        let (r, _) = ui.allocate_exact_size(
                            Vec2::new(content.width() - 12.0, vh), Sense::hover());
                        self.np_lagu(ui, r, pal, ctx);
                    });
            }
            NpTab::Lirik => self.np_lirik(&mut child, content, pal),
            NpTab::Antrean => {
                egui::ScrollArea::vertical().id_salt("np-queue-scroll")
                    .show(&mut child, |ui| { self.queue_list(ui, pal, "np-queue"); });
            }
            NpTab::Terkait => {
                let rel = self.related.clone();
                egui::ScrollArea::vertical().id_salt("np-rel-scroll").show(&mut child, |ui| {
                    let w2 = ui.available_width();
                    let p2 = ui.painter().clone();
                    if rel.is_empty() {
                        let (r, _) = ui.allocate_exact_size(Vec2::new(w2, 30.0), Sense::hover());
                        draw_text(&p2, Pos2::new(r.left(), r.top()),
                            "Lagu terkait muncul setelah lagu diputar.", fid(13.5, 400), pal.muted);
                    }
                    for t in &rel {
                        self.track_row(ui, t, &rel, None, &fmt_t(t.dur), pal, "related");
                    }
                });
            }
        }
    }

    fn np_lagu(&mut self, ui: &mut egui::Ui, rect: Rect, pal: &Pal, ctx: &egui::Context) {
        let p = ui.painter().clone();
        let x = rect.left();
        let w = rect.width();
        let mut y = rect.top() + 6.0;
        let Some(cur) = self.current.clone() else {
            draw_text(&p, Pos2::new(x, y), "Belum ada lagu diputar", fid(17.0, 800), pal.fg());
            draw_text(&p, Pos2::new(x, y + 28.0), "Pilih lagu di Beranda atau Cari.",
                fid(14.0, 400), pal.fg_a(180));
            return;
        };
        let st = self.player.snapshot();
        // cover besar persegi full-width di atas judul, sama seperti v2.9.9
        let cov = Rect::from_min_size(Pos2::new(x, y), Vec2::splat(w));
        // transisi cover saat lagu berganti: membesar + memudar masuk
        let ct = if self.reduced_motion { 1.0 }
            else { (self.track_change_at.elapsed().as_secs_f32() / 0.45).clamp(0.0, 1.0) };
        if ct < 1.0 { ui.ctx().request_repaint_after(std::time::Duration::from_millis(16)); }
        self.cover_fx(ui, cov, &cur, pal,
            0.94 + 0.06 * ease_out_back(ct), 0.35 + 0.65 * ease_out_cubic(ct));
        y += w + 18.0;
        // judul + artis
        let lines = wrap2(&p, &cur.title, fid(22.0, 800), w);
        for l in &lines {
            draw_text(&p, Pos2::new(x, y), l, fid(22.0, 800), pal.fg());
            y += 27.0;
        }
        draw_text(&p, Pos2::new(x, y + 2.0),
            &trunc(&p, &cur.artist, fid(15.0, 600), w), fid(15.0, 600),
            pal.fg_a(185));
        y += 44.0;
        // progres
        let dur = self.current_dur(&st);
        let disp_pos = if self.player_started { st.pos } else { self.restore_pos };
        draw_text(&p, Pos2::new(x, y - 7.0), &fmt_t(disp_pos), fid(12.0, 400),
            pal.fg_a(180));
        let dt = if dur > 0.0 { fmt_t(dur) } else { "–:––".to_string() };
        draw_text(&p, Pos2::new(x + w - text_w(&p, &dt, fid(12.0, 400)), y - 7.0), &dt,
            fid(12.0, 400), pal.fg_a(180));
        self.progress_bar(ui, Rect::from_min_size(Pos2::new(x + 42.0, y - 2.0),
            Vec2::new(w - 84.0, 4.0)), pal, "np-progress", true);
        y += 26.0;
        if st.buffering || (self.loading_track && self.player_started) {
            draw_text(&p, Pos2::new(x, y - 16.0), "Memuat stream…",
                fid(11.5, 600), pal.fg_a(170));
        } else if st.first_sound_ms > 0 && self.track_change_at.elapsed().as_secs() < 6 {
            draw_text(&p, Pos2::new(x, y - 16.0),
                &format!("Bunyi dalam {:.1} dtk", st.first_sound_ms as f32 / 1000.0),
                fid(11.5, 600), pal.fg_a(140));
        }
        // kontrol besar
        let cy = y + 36.0;
        let cx = x + w / 2.0;
        if self.loading_track || st.buffering {
            p.circle_filled(Pos2::new(cx, cy), 28.0, pal.fg());
            let a = self.frame as f32 * 0.12;
            p.circle_stroke(Pos2::new(cx, cy), 15.0,
                Stroke::new(3.5, Color32::from_rgba_unmultiplied(0, 0, 0, 60)));
            p.add(egui::Shape::line((0..=10).map(|i| {
                let t = a + i as f32 / 10.0 * 2.2;
                Pos2::new(cx + t.cos() * 15.0, cy + t.sin() * 15.0)
            }).collect(), Stroke::new(3.5, Color32::BLACK)));
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(50));
        } else {
            // glow hijau halus seperti screenshot
            p.circle_filled(Pos2::new(cx, cy + 5.0), 32.0,
                Color32::from_rgba_unmultiplied(pal.accent.r(), pal.accent.g(), pal.accent.b(), 34));
            let resp = self.hit(ui, Rect::from_center_size(Pos2::new(cx, cy), Vec2::splat(56.0)),
                "np-play".into());
            let hov = self.anim(ui, "np-play-hov".into(), if resp.hovered() { 1.0 } else { 0.0 }, 0.15);
            let press = self.press_scale(ui, "np-play", resp.is_pointer_button_down_on());
            p.circle_filled(Pos2::new(cx, cy), (28.0 + 1.4 * hov) * press, pal.fg());
            self.play_pause_icon(ui, Pos2::new(cx, cy), 24.0 * press, st.playing, pal.panel, "np");
            if resp.clicked() { self.toggle_play(); }
        }
        if self.icon_btn(ui, Pos2::new(cx - 104.0, cy), 16.0, Ic::Shuffle,
            if self.store.shuffle { pal.accent } else { pal.fg_a(200) },
            None, "np-shuffle".into()) {
            self.store.shuffle = !self.store.shuffle;
            self.store.save();
            self.toast(if self.store.shuffle { "Acak nyala" } else { "Acak mati" });
        }
        if self.icon_btn(ui, Pos2::new(cx - 62.0, cy), 17.0, Ic::Prev, pal.fg(), None, "np-prev".into()) {
            self.prev_track();
        }
        if self.icon_btn(ui, Pos2::new(cx + 62.0, cy), 17.0, Ic::Next, pal.fg(), None, "np-next".into()) {
            self.next_track(false);
        }
        let rep_col = if self.store.repeat > 0 { pal.accent }
            else { pal.fg_a(200) };
        if self.icon_btn(ui, Pos2::new(cx + 104.0, cy), 16.0, Ic::Repeat, rep_col, None, "np-repeat".into()) {
            self.store.repeat = (self.store.repeat + 1) % 3;
            self.store.save();
            self.toast(match self.store.repeat {
                1 => "Ulangi semua", 2 => "Ulangi lagu ini", _ => "Ulangi mati",
            });
        }
        if self.store.repeat == 2 {
            draw_text(&p, Pos2::new(cx + 114.0, cy - 18.0), "1", fid(11.0, 800), pal.accent);
        }
        y = cy + 46.0;
        // aksi: hati + ⋮ unduh
        let fav = self.store.is_fav(&cur.id);
        let bg = Some(pal.fg_a(20));
        if self.icon_btn(ui, Pos2::new(x + 18.0, y + 18.0), 18.0,
            if fav { Ic::HeartFill } else { Ic::Heart },
            if fav { pal.accent } else { pal.fg() }, bg, "np-fav".into()) {
            self.toggle_fav_pop(&cur);
        }
        if self.icon_btn(ui, Pos2::new(x + 62.0, y + 18.0), 18.0, Ic::Plus, pal.fg(), bg, "np-add".into()) {
            // + langsung tambah ke antrean (beda dari ⋮ yang membuka menu)
            self.add_queue(cur.clone());
        }
        if self.icon_btn(ui, Pos2::new(x + 106.0, y + 18.0), 18.0, Ic::Dots,
            if fav { pal.accent } else { pal.fg() }, bg, "np-dots".into()) {
            self.open_menu(cur.clone(), Pos2::new(x + 86.0, y + 44.0), None, None);
        }
        if self.icon_btn(ui, Pos2::new(x + 150.0, y + 18.0), 18.0, Ic::Download, pal.fg(), bg, "np-dl".into()) {
            self.download(cur.clone());
        }
        y += 56.0;
        // kartu autoplay
        let card = Rect::from_min_size(Pos2::new(x, y), Vec2::new(w, 72.0));
        rrect(&p, card, 12.0, pal.fg_a(26));
        rrect_stroke(&p, card, 12.0, Stroke::new(1.0, pal.fg_a(60)));
        draw_text(&p, Pos2::new(x + 16.0, y + 13.0), "Autoplay radio", fid(15.5, 800), pal.fg());
        draw_text(&p, Pos2::new(x + 16.0, y + 38.0), "Lagu habis, lanjut lagu setipe",
            fid(12.5, 400), pal.fg_a(180));
        let label = if self.store.autoplay { "NYALA" } else { "MATI" };
        let bw = text_w(&p, label, fid(13.0, 800)) + 30.0;
        let br = Rect::from_min_size(Pos2::new(card.right() - bw - 14.0, y + 17.0), Vec2::new(bw, 38.0));
        if self.pill(ui, br, label,
            if self.store.autoplay { pal.accent } else { pal.fg_a(50) },
            if self.store.autoplay { Color32::BLACK } else { pal.fg() },
            fid(13.0, 800), "np-autoplay".into()) {
            self.store.autoplay = !self.store.autoplay;
            self.store.save();
        }
        y += 86.0;
        // kecepatan + crossfade (ketuk untuk ganti)
        {
            let half = (w - 10.0) / 2.0;
            let sr = Rect::from_min_size(Pos2::new(x, y), Vec2::new(half, 40.0));
            let speed_label = format!("Kecepatan {}×", self.store.speed);
            if self.pill(ui, sr, &speed_label,
                pal.fg_a(30), pal.fg(),
                fid(13.0, 700), "np-speed".into()) {
                let v = self.store.cycle_speed();
                self.store.save();
                self.apply_player_settings();
                self.toast(format!("Kecepatan {}×", v));
            }
            let cr = Rect::from_min_size(Pos2::new(x + half + 10.0, y), Vec2::new(half, 40.0));
            let cf_label = if self.store.crossfade_secs == 0 { "Crossfade mati".to_string() }
                else { format!("Crossfade {} dtk", self.store.crossfade_secs) };
            if self.pill(ui, cr, &cf_label,
                pal.fg_a(30), pal.fg(),
                fid(13.0, 700), "np-crossfade".into()) {
                let v = self.store.cycle_crossfade();
                self.store.save();
                self.apply_player_settings();
                self.toast(if v == 0 { "Crossfade mati (gapless)".into() }
                    else { format!("Crossfade {} detik", v) });
            }
            y += 52.0;
        }
        // pill berikutnya (bar kosong di screenshot -> isi info berikutnya)
        let bar = Rect::from_min_size(Pos2::new(x, y), Vec2::new(w, 42.0));
        rrect(&p, bar, 21.0, pal.fg_a(30));
        rrect_stroke(&p, bar, 21.0, Stroke::new(1.0, pal.fg_a(45)));
        let next_label = self.queue.get(self.qidx + 1)
            .map(|t| format!("Berikutnya: {} — {}", t.title, t.artist))
            .unwrap_or_else(|| if self.store.autoplay {
                "Berikutnya: radio lagu setipe".into()
            } else { "Berikutnya: —".into() });
        draw_text(&p, Pos2::new(x + 18.0, y + 12.0),
            &trunc(&p, &next_label, fid(12.5, 600), w - 36.0), fid(12.5, 600),
            pal.fg_a(190));
        if self.hit(ui, bar, "np-next-bar".into()).clicked() { self.np_tab = NpTab::Antrean; }
        y += 58.0;
        // Bagikan / Antrean (pill Radio dihapus: dobel dengan kartu Autoplay di atas)
        let share_w = 112.0;
        let total = share_w + 10.0 + 118.0;
        let bx = x + (w - total) / 2.0;
        let sr = Rect::from_min_size(Pos2::new(bx, y), Vec2::new(share_w, 38.0));
        let resp = self.hit(ui, sr, "np-share".into());
        rrect(&p, sr, 19.0, pal.fg_a(40));
        icon(&p, Ic::Share, Pos2::new(sr.left() + 24.0, sr.center().y), 16.0, pal.fg());
        draw_text(&p, Pos2::new(sr.left() + 40.0, sr.center().y - 9.0), "Bagikan", fid(13.5, 700), pal.fg());
        if resp.clicked() { self.share(ctx, &cur); }
        let ar = Rect::from_min_size(Pos2::new(bx + share_w + 10.0, y), Vec2::new(118.0, 38.0));
        let resp = self.hit(ui, ar, "np-queue-btn".into());
        rrect(&p, ar, 19.0, pal.fg_a(40));
        icon(&p, Ic::Queue, Pos2::new(ar.left() + 28.0, ar.center().y), 17.0, pal.fg());
        draw_text(&p, Pos2::new(ar.left() + 46.0, ar.center().y - 9.0), "Antrean", fid(13.5, 700), pal.fg());
        if resp.clicked() { self.np_tab = NpTab::Antrean; }
        y += 54.0;
        // kartu lirik
        if y + 76.0 <= rect.bottom() {
            let card = Rect::from_min_size(Pos2::new(x, y), Vec2::new(w, 76.0));
            let resp = self.hit(ui, card, "np-lyric-card".into());
            rrect(&p, card, 10.0, Color32::from_rgba_unmultiplied(0, 0, 0, 70));
            draw_text(&p, Pos2::new(x + 16.0, y + 12.0), "Lirik", fid(14.5, 800), pal.fg());
            let line = self.active_lyric_line(st.pos)
                .unwrap_or_else(|| if self.lyrics_loading { "Memuat lirik…".into() }
                    else { "Ketuk untuk lihat lirik".into() });
            draw_text(&p, Pos2::new(x + 16.0, y + 38.0),
                &trunc(&p, &line, fid(14.0, 400), w - 32.0), fid(14.0, 400),
                pal.fg_a(200));
            if resp.clicked() { self.np_tab = NpTab::Lirik; }
        }
        if !self.load_error.is_empty() {
            draw_text(&p, Pos2::new(x, rect.bottom() - 20.0),
                &trunc(&p, &self.load_error.clone(), fid(12.0, 600), w), fid(12.0, 600),
                Color32::from_rgb(0xff, 0x8a, 0x80));
        }
    }

    fn active_lyric_line(&self, pos: f64) -> Option<String> {
        let mut cur: Option<String> = None;
        for (t, line) in &self.lyrics {
            if *t <= pos && !line.is_empty() { cur = Some(line.clone()); }
            if *t > pos { break; }
        }
        cur.or_else(|| self.lyrics.iter().find(|(_, l)| !l.is_empty()).map(|(_, l)| l.clone()))
    }

    fn np_lirik(&mut self, ui: &mut egui::Ui, rect: Rect, pal: &Pal) {
        let st = self.player.snapshot();
        let lyrics = self.lyrics.clone();
        let plain = self.lyrics_plain.clone();
        let loading = self.lyrics_loading;
        let karaoke = self.store.karaoke;
        let active = lyrics.iter().rposition(|(t, _)| *t <= st.pos);
        let p = ui.painter().clone();
        let w = rect.width();
        // kontrol lirik: karaoke, layar penuh, offset, sumber, coba lagi, bagikan
        let mut y = rect.top();
        let cur = self.current.clone();
        // offset milik kandidat yang sedang dipakai (per fingerprint)
        let sel_fp = self.selected_lyric_fingerprint();
        let offset = cur.as_ref().map(|c| {
            self.store.lyric_offset_for(&c.id, sel_fp.as_deref())
        }).unwrap_or(0.0);
        let mut act: Option<&str> = None;
        let mut cand_act: Option<usize> = None;
        let mut cand_auto_act = false;
        // v3.2.4: panel lirik bersih — satu baris ikon ringkas saja.
        // Karaoke + Layar penuh tetap terlihat; kontrol sekunder
        // (Coba lagi, Timing, Bagikan, Romanisasi, Terjemahan, Sumber,
        // Lirik tidak pas) masuk menu titik tiga "Pengaturan lirik".
        {
            let cy = y + 17.0;
            let dots_c = Pos2::new(rect.right() - 17.0, cy);
            let full_c = Pos2::new(dots_c.x - 40.0, cy);
            let kar_c = Pos2::new(full_c.x - 40.0, cy);
            // status ringkas di kiri hanya bila ada yang menyala,
            // agar pengguna tahu tanpa membuka menu.
            let mut hints: Vec<&str> = Vec::new();
            if karaoke { hints.push("Karaoke"); }
            if self.store.lyric_romanize { hints.push("Romanisasi"); }
            match self.store.lyric_translate.as_str() {
                "id" => hints.push("Terjemahan ID"),
                "en" => hints.push("Terjemahan EN"),
                _ => {}
            }
            if !hints.is_empty() {
                draw_text(&p, Pos2::new(rect.left(), cy - 8.0),
                    &trunc(&p, &hints.join(" • "), fid(11.5, 600),
                        kar_c.x - rect.left() - 26.0),
                    fid(11.5, 600), pal.fg_a(150));
            }
            if self.icon_btn(ui, kar_c, 16.0, Ic::Mic,
                if karaoke { Color32::BLACK } else { pal.fg() },
                Some(if karaoke { pal.accent } else { pal.fg_a(36) }),
                "lyr-karaoke".into()) { act = Some("karaoke"); }
            if self.icon_btn(ui, full_c, 16.0, Ic::Expand, pal.fg(),
                Some(pal.fg_a(36)), "lyr-fullscreen".into()) {
                act = Some("fullscreen");
            }
            let dots_resp = self.hit(ui,
                Rect::from_center_size(dots_c, Vec2::splat(34.0)),
                "lyr-menu".into());
            let dp = ui.painter().clone();
            dp.circle_filled(dots_c, 16.0,
                if self.lyrics_menu { pal.accent } else { pal.fg_a(36) });
            icon(&dp, Ic::Dots, dots_c, 18.0,
                if self.lyrics_menu { Color32::BLACK } else { pal.fg() });
            if dots_resp.clicked() { self.lyrics_menu = !self.lyrics_menu; }
            if self.lyrics_menu {
                // menu Pengaturan lirik (layer depan, pola menu aksen)
                let menu_w = w.min(292.0);
                let row_h = 40.0;
                let menu_h = 44.0 + row_h * 6.0 + 30.0 + 10.0;
                let menu = Rect::from_min_size(
                    Pos2::new(rect.right() - menu_w, y + 40.0),
                    Vec2::new(menu_w, menu_h));
                let layer = egui::LayerId::new(egui::Order::Foreground,
                    egui::Id::new("lyrics-menu"));
                let mp = ui.ctx().layer_painter(layer);
                // bayangan halus + kartu menu
                rrect(&mp, menu.translate(Vec2::new(0.0, 4.0)), 14.0,
                    Color32::from_rgba_unmultiplied(0, 0, 0, 90));
                rrect(&mp, menu, 14.0, pal.panel);
                rrect_stroke(&mp, menu, 14.0, Stroke::new(1.0, pal.line));
                draw_text(&mp, Pos2::new(menu.left() + 16.0, menu.top() + 14.0),
                    "Pengaturan lirik", fid(13.0, 800), pal.fg());
                if ui.ctx().input(|i| i.pointer.any_click())
                    && !ui.ctx().input(|i| i.pointer.hover_pos()
                        .map(|pos| menu.contains(pos)).unwrap_or(false))
                    && !dots_resp.hovered() {
                    self.lyrics_menu = false;
                }
                let mut my = menu.top() + 44.0;
                // baris menu generik: ikon + label + nilai kanan
                macro_rules! menu_row {
                    ($id:expr, $ic:expr, $label:expr, $value:expr, $on:expr) => {{
                        let r = Rect::from_min_size(
                            Pos2::new(menu.left() + 8.0, my),
                            Vec2::new(menu.width() - 16.0, row_h - 4.0));
                        let mut lui = ui.new_child(egui::UiBuilder::new()
                            .layer_id(layer).max_rect(r));
                        let resp = self.hit(&lui, r, $id.into());
                        if resp.hovered() { rrect(&mp, r, 9.0, pal.card2); }
                        icon(&mp, $ic, Pos2::new(r.left() + 20.0, r.center().y),
                            17.0, if $on { pal.accent } else { pal.fg_a(210) });
                        draw_text(&mp, Pos2::new(r.left() + 40.0, r.center().y - 9.0),
                            $label, fid(13.5, 600), pal.fg());
                        let val: &str = $value;
                        if !val.is_empty() {
                            let vw = text_w(&mp, val, fid(12.5, 700));
                            draw_text(&mp,
                                Pos2::new(r.right() - 14.0 - vw, r.center().y - 8.0),
                                val, fid(12.5, 700),
                                if $on { pal.accent } else { pal.fg_a(170) });
                        }
                        my += row_h;
                        resp.clicked()
                    }};
                }
                if menu_row!("lyr-retry", Ic::Repeat, "Coba lagi", "", false) {
                    act = Some("retry");
                    self.lyrics_menu = false;
                }
                // Timing: stepper −0,1 / nilai / +0,1 (menu tetap terbuka)
                {
                    let r = Rect::from_min_size(
                        Pos2::new(menu.left() + 8.0, my),
                        Vec2::new(menu.width() - 16.0, row_h - 4.0));
                    icon(&mp, Ic::Clock, Pos2::new(r.left() + 20.0, r.center().y),
                        17.0, pal.fg_a(210));
                    draw_text(&mp, Pos2::new(r.left() + 40.0, r.center().y - 9.0),
                        "Timing", fid(13.5, 600), pal.fg());
                    let val = format!("{:+.1} dtk", offset);
                    let vw = text_w(&mp, &val, fid(12.5, 700));
                    let plus_r = Rect::from_min_size(
                        Pos2::new(r.right() - 48.0, r.center().y - 14.0),
                        Vec2::new(40.0, 28.0));
                    let val_x = plus_r.left() - 8.0 - vw;
                    let minus_r = Rect::from_min_size(
                        Pos2::new(val_x - 48.0, r.center().y - 14.0),
                        Vec2::new(40.0, 28.0));
                    draw_text(&mp, Pos2::new(val_x, r.center().y - 8.0),
                        &val, fid(12.5, 700), pal.fg_a(190));
                    let mut lui = ui.new_child(egui::UiBuilder::new()
                        .layer_id(layer).max_rect(minus_r));
                    if self.pill(&lui, minus_r, "−0,1", pal.fg_a(36), pal.fg(),
                        fid(12.0, 800), "lyr-offset-minus".into()) {
                        act = Some("offset-");
                    }
                    let mut lui = ui.new_child(egui::UiBuilder::new()
                        .layer_id(layer).max_rect(plus_r));
                    if self.pill(&lui, plus_r, "+0,1", pal.fg_a(36), pal.fg(),
                        fid(12.0, 800), "lyr-offset-plus".into()) {
                        act = Some("offset+");
                    }
                    my += row_h;
                }
                if menu_row!("lyr-share", Ic::Share, "Bagikan lirik", "", false) {
                    act = Some("share");
                    self.lyrics_menu = false;
                }
                let roman_on = self.store.lyric_romanize;
                if menu_row!("lyr-romanize", Ic::Note, "Romanisasi",
                    if roman_on { "NYALA" } else { "mati" }, roman_on) {
                    act = Some("romanize");
                }
                let tr_val = match self.store.lyric_translate.as_str() {
                    "id" => if self.lyrics_translate_loading {
                        "Indonesia…"
                    } else { "Indonesia" },
                    "en" => if self.lyrics_translate_loading {
                        "English…"
                    } else { "English" },
                    _ => "mati",
                };
                let tr_on = !self.store.lyric_translate.is_empty();
                if menu_row!("lyr-translate", Ic::Library, "Terjemahan",
                    tr_val, tr_on) {
                    act = Some("translate");
                }
                let cand_label = if self.lyrics_candidates.len() > 1 {
                    format!("{} kandidat", self.lyrics_candidates.len() - 1)
                } else { String::new() };
                if menu_row!("lyr-not-fit", Ic::Search, "Lirik tidak pas?",
                    &cand_label, self.lyrics_candidates_open) {
                    self.lyrics_candidates_open =
                        !self.lyrics_candidates_open;
                    self.lyrics_menu = false;
                }
                // sumber lirik: info kecil di kaki menu
                if !self.lyrics_source.is_empty() {
                    draw_text(&mp,
                        Pos2::new(menu.left() + 16.0, my + 6.0),
                        &trunc(&mp,
                            &format!("Sumber lirik: {}", self.lyrics_source),
                            fid(11.5, 400), menu.width() - 32.0),
                        fid(11.5, 400), pal.fg_a(150));
                }
            }
        }
        y += 42.0;
        // panel kandidat (dibuka dari menu titik tiga)
        {
            if self.lyrics_candidates_open {
                // kepala panel ringkas + tombol tutup
                draw_text(&p, Pos2::new(rect.left(), y + 5.0),
                    "Pilih lirik lain", fid(13.0, 800), pal.fg());
                if self.icon_btn(ui, Pos2::new(rect.right() - 14.0, y + 14.0),
                    13.0, Ic::X, pal.fg_a(210), Some(pal.fg_a(36)),
                    "lyr-cand-close".into()) {
                    self.lyrics_candidates_open = false;
                }
                y += 34.0;
                let cands = self.lyrics_candidates.clone();
                let selected = self.lyrics_selected;
                let chosen = cur.as_ref()
                    .and_then(|c| self.store.lyric_choice(&c.id))
                    .map(|s| s.to_string());
                let track_dur = cur.as_ref()
                    .map(|c| self.dur_hint_for(c)).unwrap_or(0.0);
                // baris "Otomatis" + kandidat; panel dibatasi tingginya
                // dan bisa digeser bila kandidatnya banyak.
                let rows = cands.len() + 1;
                let panel_h = (rows as f32 * 54.0 + 8.0).min(248.0)
                    .min((rect.bottom() - y - 60.0).max(70.0));
                let panel = Rect::from_min_size(
                    Pos2::new(rect.left(), y), Vec2::new(w, panel_h));
                rrect(&p, panel, 12.0, pal.fg_a(22));
                rrect_stroke(&p, panel, 12.0, Stroke::new(1.0, pal.fg_a(40)));
                let mut child = ui.new_child(
                    egui::UiBuilder::new().max_rect(panel.shrink(6.0)));
                child.set_clip_rect(panel);
                egui::ScrollArea::vertical()
                    .id_salt("lyr-candidates-scroll")
                    .show(&mut child, |ui| {
                        let cw = ui.available_width();
                        let p = ui.painter().clone();
                        // otomatis (pilihan server)
                        let (r, _) = ui.allocate_exact_size(
                            Vec2::new(cw, 48.0), Sense::hover());
                        if chosen.is_none() {
                            rrect(&p, r, 10.0, Color32::from_rgba_unmultiplied(
                                pal.accent.r(), pal.accent.g(),
                                pal.accent.b(), 36));
                        }
                        draw_text(&p, Pos2::new(r.left() + 12.0, r.top() + 7.0),
                            "Otomatis", fid(13.5, 800), pal.fg());
                        draw_text(&p, Pos2::new(r.left() + 12.0, r.top() + 27.0),
                            if chosen.is_none() {
                                "Pilihan server • sedang dipakai"
                            } else { "Pilihan server" },
                            fid(11.5, 400), pal.fg_a(170));
                        if self.hit(ui, r, "lyr-cand-auto".into()).clicked() {
                            cand_auto_act = true;
                        }
                        if cands.is_empty() {
                            let (r, _) = ui.allocate_exact_size(
                                Vec2::new(cw, 48.0), Sense::hover());
                            draw_text(&p, Pos2::new(r.left() + 12.0, r.top() + 7.0),
                                if loading { "Memuat kandidat…" }
                                else { "Belum ada kandidat lain" },
                                fid(13.5, 700), pal.fg_a(200));
                            draw_text(&p, Pos2::new(r.left() + 12.0, r.top() + 27.0),
                                "Server belum memberi kandidat lain untuk lagu ini.",
                                fid(11.5, 400), pal.fg_a(150));
                        }
                        for (i, cand) in cands.iter().enumerate() {
                            let (r, _) = ui.allocate_exact_size(
                                Vec2::new(cw, 54.0), Sense::hover());
                            let is_sel = selected == Some(i);
                            if is_sel {
                                rrect(&p, r, 10.0,
                                    Color32::from_rgba_unmultiplied(
                                        pal.accent.r(), pal.accent.g(),
                                        pal.accent.b(), 44));
                                rrect_stroke(&p, r, 10.0,
                                    Stroke::new(1.0, pal.accent));
                            }
                            let source = if cand.source.is_empty() {
                                "Sumber lain".to_string()
                            } else { cand.source.clone() };
                            let mut head = source.clone();
                            if cand.version == "original" {
                                head += " • versi asli";
                            } else if !cand.version.is_empty() {
                                head += &format!(" • {}", cand.version);
                            }
                            if cand.instrumental {
                                head += " • instrumental";
                            }
                            if is_sel { head += " • Dipakai"; }
                            // kanan: durasi kandidat + selisih vs lagu
                            // (backend bisa hanya memberi selisihnya)
                            let dur_label = if cand.duration > 0.0 {
                                match cand.diff(track_dur) {
                                    Some(d) if d.abs() < 0.05 => format!(
                                        "{} • sama", fmt_t(cand.duration)),
                                    Some(d) => format!("{} ({})",
                                        fmt_t(cand.duration), fmt_dur_diff(d)),
                                    None => fmt_t(cand.duration),
                                }
                            } else {
                                match cand.diff(track_dur) {
                                    Some(d) => fmt_dur_diff(d),
                                    None => "durasi —".to_string(),
                                }
                            };
                            let dur_w = text_w(&p, &dur_label, fid(11.5, 700));
                            draw_text(&p,
                                Pos2::new(r.right() - 12.0 - dur_w, r.top() + 8.0),
                                &dur_label, fid(11.5, 700),
                                if is_sel { pal.accent } else { pal.fg_a(190) });
                            draw_text(&p, Pos2::new(r.left() + 12.0, r.top() + 7.0),
                                &trunc(&p, &head, fid(13.5, 800),
                                    cw - dur_w - 36.0),
                                fid(13.5, 800), pal.fg());
                            let mut sub = if !cand.title.is_empty()
                                || !cand.artist.is_empty() {
                                let mut s = cand.title.clone();
                                if !cand.artist.is_empty() {
                                    if !s.is_empty() { s += " — "; }
                                    s += &cand.artist;
                                }
                                if !cand.album.is_empty() {
                                    s += &format!(" • {}", cand.album);
                                }
                                s
                            } else if !cand.album.is_empty() {
                                cand.album.clone()
                            } else if cand.has_synced {
                                "Lirik timing".to_string()
                            } else if cand.has_plain {
                                "Lirik teks (tanpa timing)".to_string()
                            } else {
                                "Ketuk untuk memakai lirik ini".to_string()
                            };
                            if !cand.rejected.is_empty() {
                                sub = format!("Ditolak: {}", cand.rejected);
                            } else if !cand.note.is_empty()
                                && !sub.contains(&cand.note) {
                                sub += &format!(" • {}", cand.note);
                            }
                            draw_text(&p, Pos2::new(r.left() + 12.0, r.top() + 29.0),
                                &trunc(&p, &sub, fid(11.5, 400), cw - 24.0),
                                fid(11.5, 400),
                                if cand.rejected.is_empty() {
                                    pal.fg_a(170)
                                } else { pal.fg_a(120) });
                            // kandidat ditolak server tidak bisa dipilih
                            if cand.rejected.is_empty()
                                && self.hit(ui, r, format!("lyr-cand-{}", i))
                                    .clicked() {
                                cand_act = Some(i);
                            }
                        }
                    });
                y += panel_h + 10.0;
            }
        }
        match act {
            Some("karaoke") => {
                self.store.karaoke = !self.store.karaoke;
                self.store.save();
            }
            Some("fullscreen") => {
                self.focus = true;
                self.np_open = true;
                self.np_tab = NpTab::Lirik;
                ui.ctx().send_viewport_cmd(egui::ViewportCommand::Fullscreen(true));
            }
            Some("retry") => {
                if let Some(c) = cur.clone() { self.fetch_lyrics(&c, true); }
            }
            Some("romanize") => {
                self.store.lyric_romanize = !self.store.lyric_romanize;
                self.store.save();
                if self.store.lyric_romanize { self.refresh_lyric_roman(); }
                self.toast(if self.store.lyric_romanize {
                    "Romanisasi nyala (Hangul/kana/Siril/Yunani/Arab → Latin)"
                } else { "Romanisasi mati" });
            }
            Some("translate") => {
                self.store.lyric_translate = match self.store.lyric_translate.as_str() {
                    "" => "id".into(), "id" => "en".into(), _ => String::new(),
                };
                self.store.save();
                if self.store.lyric_translate.is_empty() {
                    self.lyrics_translated.clear();
                    self.toast("Terjemahan lirik mati");
                } else {
                    self.toast("Menerjemahkan lirik (teks dikirim ke MyMemory)…");
                    self.fetch_lyric_translation();
                }
            }
            Some("offset-") | Some("offset+") => {
                if let Some(c) = cur.clone() {
                    let delta = if act == Some("offset+") { 0.1 } else { -0.1 };
                    // disimpan per fingerprint kandidat yang dipakai
                    let new_off = self.store.set_lyric_offset_for(
                        &c.id, sel_fp.as_deref(), offset + delta);
                    self.store.save();
                    self.lyrics_applied_offset = new_off;
                    for (t, _) in self.lyrics.iter_mut() {
                        *t = (*t + delta as f64).max(0.0);
                    }
                    self.toast(format!("Timing lirik {:+.1} detik", new_off));
                }
            }
            Some("share") => {
                if let Some(c) = cur.clone() {
                    let mut lines: Vec<String> = Vec::new();
                    if let Some(i) = active {
                        for j in i.saturating_sub(1)..=(i + 2).min(lyrics.len().saturating_sub(1)) {
                            if let Some((_, l)) = lyrics.get(j) {
                                if !l.trim().is_empty() { lines.push(l.clone()); }
                            }
                        }
                    }
                    if lines.is_empty() {
                        lines = plain.iter().filter(|l| !l.trim().is_empty()).take(4).cloned().collect();
                    }
                    self.share_open(c, lines);
                }
            }
            _ => {}
        }
        if cand_auto_act {
            if cur.as_ref().and_then(|c| self.store.lyric_choice(&c.id))
                .is_some() {
                self.clear_lyric_choice();
            } else {
                self.lyrics_candidates_open = false;
            }
        }
        if let Some(i) = cand_act {
            self.choose_lyric_candidate(i);
        }
        let cur_retry = cur.clone();
        let content = Rect::from_min_max(Pos2::new(rect.left(), y), rect.max);
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(content));
        child.set_clip_rect(content);
        let scroll_to_active = active.is_some() && active != self.lyric_active_seen;
        if scroll_to_active { self.lyric_active_seen = active; }
        egui::ScrollArea::vertical().id_salt("np-lyrics-scroll").show(&mut child, |ui| {
            let w = ui.available_width();
            let p = ui.painter().clone();
            ui.add_space(10.0);
            if loading {
                let (r, _) = ui.allocate_exact_size(Vec2::new(w, 30.0), Sense::hover());
                draw_text(&p, Pos2::new(r.left(), r.top()), "Memuat lirik…", fid(14.5, 600),
                    pal.fg_a(190));
            } else if !lyrics.is_empty() {
                for (i, (t, line)) in lyrics.iter().enumerate() {
                    if line.is_empty() { ui.add_space(14.0); continue; }
                    let is_active = Some(i) == active;
                    // animasi baris aktif: membesar halus (karaoke lebih besar)
                    let av = self.anim(ui, format!("lyr-active-{}", i),
                        if is_active { 1.0 } else { 0.0 }, 0.28);
                    let (base, big) = if karaoke { (24.0, 34.0) } else { (21.0, 27.0) };
                    let fsize = base + (big - base) * ease_out_cubic(av);
                    let weight = if av > 0.4 { 800 } else { 700 };
                    let lines = wrap2(&p, line, fid(fsize, weight), w - 8.0);
                    let lh = fsize * 1.32;
                    let roman = if self.store.lyric_romanize {
                        self.lyrics_roman.get(i).cloned().unwrap_or_default()
                    } else { String::new() };
                    let roman = if roman == *line { String::new() } else { roman };
                    let trans = self.lyrics_translated.get(i).cloned().unwrap_or_default();
                    let trans = if trans == *line { String::new() } else { trans };
                    let sub_h = (if roman.is_empty() { 0.0 } else { 21.0 })
                        + (if trans.is_empty() { 0.0 } else { 21.0 });
                    let h = lines.len() as f32 * lh + 12.0 + sub_h;
                    let (r, _) = ui.allocate_exact_size(Vec2::new(w, h), Sense::hover());
                    if is_active && scroll_to_active {
                        ui.scroll_to_rect(r, Some(egui::Align::Center));
                    }
                    // v2.9.9: masa lalu 0,72 / aktif 1,0 / mendatang 0,38
                    let base_alpha = match active {
                        Some(a) if i < a => 184.0,
                        Some(a) if i == a => 255.0,
                        _ => 97.0,
                    };
                    let alpha = (base_alpha + (255.0 - base_alpha) * ease_out_cubic(av)) as u8;
                    let col = pal.fg_a(alpha);
                    for (li, l) in lines.iter().enumerate() {
                        draw_text(&p, Pos2::new(r.left(), r.top() + li as f32 * lh), l,
                            fid(fsize, weight), col);
                    }
                    let mut sy = r.top() + lines.len() as f32 * lh + 2.0;
                    if !roman.is_empty() {
                        draw_text(&p, Pos2::new(r.left(), sy),
                            &trunc(&p, &roman, fid(14.5, 600), w - 8.0), fid(14.5, 600),
                            pal.fg_a(165));
                        sy += 21.0;
                    }
                    if !trans.is_empty() {
                        draw_text(&p, Pos2::new(r.left(), sy),
                            &trunc(&p, &trans, fid(14.5, 600), w - 8.0), fid(14.5, 600),
                            Color32::from_rgba_unmultiplied(
                                pal.accent.r(), pal.accent.g(), pal.accent.b(), 225));
                    }
                    if self.hit(ui, r, format!("lyr-{}", i)).clicked() {
                        if self.player_started { self.player.seek(*t); }
                    }
                }
            } else if !plain.is_empty() {
                let fsize = if karaoke { 24.0 } else { 20.0 };
                for (idx, line) in plain.iter().enumerate() {
                    if line.trim().is_empty() { ui.add_space(12.0); continue; }
                    let lines = wrap2(&p, line, fid(fsize, 600), w - 8.0);
                    let roman = if self.store.lyric_romanize {
                        self.lyrics_roman.get(idx).cloned().unwrap_or_default()
                    } else { String::new() };
                    let roman = if roman == *line { String::new() } else { roman };
                    let trans = self.lyrics_translated.get(idx).cloned().unwrap_or_default();
                    let trans = if trans == *line { String::new() } else { trans };
                    let sub_h = (if roman.is_empty() { 0.0 } else { 21.0 })
                        + (if trans.is_empty() { 0.0 } else { 21.0 });
                    let h = lines.len() as f32 * (fsize * 1.4) + 6.0 + sub_h;
                    let (r, _) = ui.allocate_exact_size(Vec2::new(w, h), Sense::hover());
                    for (li, l) in lines.iter().enumerate() {
                        draw_text(&p, Pos2::new(r.left(), r.top() + li as f32 * fsize * 1.4), l,
                            fid(fsize, 600), pal.fg_a(215));
                    }
                    let mut sy = r.top() + lines.len() as f32 * fsize * 1.4;
                    if !roman.is_empty() {
                        draw_text(&p, Pos2::new(r.left(), sy),
                            &trunc(&p, &roman, fid(14.5, 600), w - 8.0), fid(14.5, 600),
                            pal.fg_a(165));
                        sy += 21.0;
                    }
                    if !trans.is_empty() {
                        draw_text(&p, Pos2::new(r.left(), sy),
                            &trunc(&p, &trans, fid(14.5, 600), w - 8.0), fid(14.5, 600),
                            Color32::from_rgba_unmultiplied(
                                pal.accent.r(), pal.accent.g(), pal.accent.b(), 225));
                    }
                }
            } else {
                let (r, _) = ui.allocate_exact_size(Vec2::new(w, 96.0), Sense::hover());
                draw_text(&p, Pos2::new(r.left(), r.top()), "Lirik belum ditemukan untuk lagu ini.",
                    fid(14.5, 600), pal.fg_a(190));
                let br = Rect::from_min_size(Pos2::new(r.left(), r.top() + 34.0),
                    Vec2::new(116.0, 36.0));
                if self.pill(ui, br, "Coba lagi", pal.accent, Color32::BLACK,
                    fid(13.0, 800), "lyr-retry-empty".into()) {
                    if let Some(c) = cur_retry.clone() {
                        self.fetch_lyrics(&c, true);
                    }
                }
            }
            ui.add_space(40.0);
        });
        let _ = (w, pal);
    }
}

impl App {
    fn mini_player(&mut self, ui: &mut egui::Ui, rect: Rect, pal: &Pal, ctx: &egui::Context) {
        let p = ui.painter().clone();
        let base = self.cover_base();
        rrect(&p, rect, 12.0, pal.panel);
        self.cover_blur_bg(ui, rect, 12.0, 88);
        grad_v(&p, rect, 12.0, Color32::from_rgba_unmultiplied(base.r(), base.g(), base.b(), if pal.light { 10 } else { 96 }),
            Color32::from_rgba_unmultiplied(pal.panel.r(),pal.panel.g(),pal.panel.b(),150));
        p.line_segment([Pos2::new(rect.left(), rect.top()), Pos2::new(rect.right(), rect.top())],
            Stroke::new(1.0, pal.line));
        let Some(cur) = self.current.clone() else { return; };
        let st = self.player.snapshot();
        let cy = rect.center().y;
        // kiri
        let cov = Rect::from_min_size(Pos2::new(rect.left() + 16.0, cy - 28.0), Vec2::splat(56.0));
        self.cover(ui, cov, &cur, pal);
        if self.hit(ui, cov, "mini-cover".into()).clicked() { self.np_open = true; }
        let tx = cov.right() + 12.0;
        draw_text(&p, Pos2::new(tx, cy - 20.0),
            &trunc(&p, &cur.title, fid(13.5, 600), 210.0), fid(13.5, 600), pal.fg());
        draw_text(&p, Pos2::new(tx, cy + 2.0),
            &trunc(&p, &cur.artist, fid(11.5, 400), 210.0), fid(11.5, 400),
            pal.fg_a(185));
        let fav = self.store.is_fav(&cur.id);
        if self.icon_btn(ui, Pos2::new(rect.left() + 322.0, cy), 16.0,
            if fav { Ic::HeartFill } else { Ic::Heart },
            if fav { pal.accent } else { pal.fg_a(200) },
            None, "mini-fav".into()) {
            self.toggle_fav_pop(&cur);
        }
        // tengah
        let cx = rect.center().x + 30.0;
        let by = rect.top() + 30.0;
        if self.icon_btn(ui, Pos2::new(cx - 104.0, by), 15.0, Ic::Shuffle,
            if self.store.shuffle { pal.accent } else { pal.fg_a(200) },
            None, "mini-shuffle".into()) {
            self.store.shuffle = !self.store.shuffle;
            self.store.save();
        }
        if self.icon_btn(ui, Pos2::new(cx - 62.0, by), 16.0, Ic::Prev, pal.fg(), None, "mini-prev".into()) {
            self.prev_track();
        }
        if self.loading_track || st.buffering {
            p.circle_filled(Pos2::new(cx, by), 18.0, pal.fg());
            let a = self.frame as f32 * 0.12;
            p.add(egui::Shape::line((0..=10).map(|i| {
                let t = a + i as f32 / 10.0 * 2.2;
                Pos2::new(cx + t.cos() * 11.0, by + t.sin() * 11.0)
            }).collect(), Stroke::new(2.5, Color32::BLACK)));
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(50));
        } else {
            let resp = self.hit(ui, Rect::from_center_size(Pos2::new(cx, by), Vec2::splat(36.0)),
                "mini-play".into());
            let hov = self.anim(ui, "mini-play-hov".into(), if resp.hovered() { 1.0 } else { 0.0 }, 0.15);
            let press = self.press_scale(ui, "mini-play", resp.is_pointer_button_down_on());
            p.circle_filled(Pos2::new(cx, by), (18.0 + 1.4 * hov) * press, pal.fg());
            self.play_pause_icon(ui, Pos2::new(cx, by), 17.0 * press, st.playing, pal.panel, "mini");
            if resp.clicked() { self.toggle_play(); }
        }
        if self.icon_btn(ui, Pos2::new(cx + 62.0, by), 16.0, Ic::Next, pal.fg(), None, "mini-next".into()) {
            self.next_track(false);
        }
        if self.icon_btn(ui, Pos2::new(cx + 104.0, by), 15.0, Ic::Repeat,
            if self.store.repeat > 0 { pal.accent } else { pal.fg_a(200) },
            None, "mini-repeat".into()) {
            self.store.repeat = (self.store.repeat + 1) % 3;
            self.store.save();
            self.toast(match self.store.repeat {
                1 => "Ulangi semua", 2 => "Ulangi lagu ini", _ => "Ulangi mati",
            });
        }
        // progres tengah bawah
        let dur = self.current_dur(&st);
        let pw = (rect.width() * 0.42).min(560.0);
        let px = cx - pw / 2.0;
        let py = rect.bottom() - 22.0;
        let disp_pos = if self.player_started { st.pos } else { self.restore_pos };
        draw_text(&p, Pos2::new(px - 40.0, py - 7.0), &fmt_t(disp_pos), fid(11.5, 400),
            pal.fg_a(185));
        draw_text(&p, Pos2::new(px + pw + 10.0, py - 7.0),
            &(if dur > 0.0 { fmt_t(dur) } else { "–:––".to_string() }), fid(11.5, 400),
            pal.fg_a(185));
        self.progress_bar(ui, Rect::from_min_size(Pos2::new(px, py - 2.0), Vec2::new(pw, 4.0)),
            pal, "mini-progress", true);
        // kanan
        let mut rx = rect.right() - 18.0;
        let vol_bar = Rect::from_min_size(Pos2::new(rx - 104.0, cy - 3.0), Vec2::new(104.0, 5.0));
        if let Some(v) = self.slider(ui, vol_bar, self.store.volume, pal, "mini-volume") {
            self.set_volume(v);
        }
        rx -= 128.0;
        if self.icon_btn(ui, Pos2::new(rx, cy), 15.0,
            if self.store.muted { Ic::Mute } else { Ic::Vol },
            pal.fg(), None, "mini-mute".into()) {
            self.toggle_mute();
        }
        rx -= 40.0;
        if self.icon_btn(ui, Pos2::new(rx, cy), 15.0, Ic::Expand,
            pal.fg_a(200), None, "mini-expand".into()) {
            self.np_open = true;
            self.focus = !self.focus;
        }
        rx -= 40.0;
        if self.icon_btn(ui, Pos2::new(rx, cy), 15.0, Ic::Queue,
            pal.fg_a(200), None, "mini-queue".into()) {
            self.np_open = true;
            self.np_tab = NpTab::Antrean;
        }
        rx -= 40.0;
        if self.icon_btn(ui, Pos2::new(rx, cy), 15.0, Ic::Mic,
            pal.fg_a(200), None, "mini-lyrics".into()) {
            self.np_open = true;
            self.np_tab = NpTab::Lirik;
        }
        rx -= 40.0;
        if self.icon_btn(ui, Pos2::new(rx, cy), 15.0, Ic::Share,
            pal.fg_a(200), None, "mini-share".into()) {
            self.share(ctx, &cur);
        }
        rx -= 40.0;
        if self.icon_btn(ui, Pos2::new(rx, cy), 15.0, Ic::Pip,
            if self.pip_open { pal.accent } else { pal.fg_a(200) },
            None, "mini-pip".into()) {
            self.pip_open = !self.pip_open;
        }
    }

    fn save_profile_name(&mut self) {
        let name = self.profile_input.trim().chars().take(40).collect::<String>();
        if name.is_empty() { self.toast("Isi nama dulu ya"); return; }
        self.store.profile_name = name.clone();
        self.profile_input = name.clone();
        self.store.save();
        self.profile_prompt = false;
        self.toast(format!("Halo, {}!", name));
    }
    fn profile_prompt_dialog(&mut self, ui: &mut egui::Ui, full: Rect, pal: &Pal, ctx: &egui::Context) {
        if !self.profile_prompt { return; }
        let p = ui.painter().clone();
        p.rect_filled(full, egui::CornerRadius::ZERO, Color32::from_rgba_unmultiplied(0,0,0,165));
        let dw = 430.0f32.min(full.width() - 32.0);
        let rect = Rect::from_center_size(full.center(), Vec2::new(dw, 300.0));
        rrect(&p, rect, 18.0, pal.panel);
        rrect_stroke(&p, rect, 18.0, Stroke::new(1.0, pal.line));
        p.circle_filled(Pos2::new(rect.left() + 52.0, rect.top() + 52.0), 26.0, pal.accent);
        let ini = profile_initial(&self.profile_input);
        draw_text(&p, Pos2::new(rect.left() + 52.0 - text_w(&p, &ini, fid(24.0, 900)) / 2.0, rect.top() + 37.0), &ini, fid(24.0, 900), Color32::BLACK);
        draw_text(&p, Pos2::new(rect.left() + 92.0, rect.top() + 30.0), "Halo, selamat datang", fid(24.0, 900), pal.text);
        draw_text(&p, Pos2::new(rect.left() + 92.0, rect.top() + 62.0), "Mau dipanggil apa di AdiPlay?", fid(14.0, 600), pal.muted);
        let input_r = Rect::from_min_size(Pos2::new(rect.left() + 28.0, rect.top() + 118.0), Vec2::new(dw - 56.0, 52.0));
        rrect(&p, input_r, 12.0, pal.card2);
        rrect_stroke(&p, input_r, 12.0, Stroke::new(1.5, pal.accent));
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(input_r.shrink2(Vec2::new(16.0, 10.0))));
        let resp = child.add(egui::TextEdit::singleline(&mut self.profile_input)
            .id(egui::Id::new("profile-name-input")).hint_text("Nama kamu")
            .font(fid(17.0, 700)).text_color(pal.text).frame(false));
        resp.request_focus();
        if resp.has_focus() { self.text_typing = true; }
        let enter = ctx.input(|i| i.key_pressed(egui::Key::Enter));
        let br = Rect::from_min_size(Pos2::new(rect.left() + 28.0, rect.bottom() - 76.0), Vec2::new(dw - 56.0, 48.0));
        if self.pill(ui, br, "Mulai dengar", pal.accent, Color32::BLACK, fid(15.0, 800), "profile-save".into()) || enter {
            self.save_profile_name();
        }
        draw_text(&p, Pos2::new(rect.left() + 28.0, rect.bottom() - 22.0), "Bisa diganti kapan saja di Profil & Pengaturan.", fid(12.0, 400), pal.muted);
    }
    fn menu_popup(&mut self, ui: &mut egui::Ui, full: Rect, pal: &Pal, ctx: &egui::Context) {
        let Some(menu) = self.menu.clone() else { return; };
        let t = menu.track.clone();
        let pos = menu.pos;
        let p = ui.painter().clone();
        let pls = self.store.playlists.clone();
        let base_items = 7usize
            + if menu.queue_idx.is_some() { 1 } else { 0 }
            + if menu.playlist_idx.is_some() { 1 } else { 0 };
        let mw = 272.0;
        let pl_h = if pls.is_empty() { 40.0 } else { 26.0 + (pls.len().min(6) as f32) * 40.0 };
        let mh = (base_items as f32 * 40.0 + 16.0 + pl_h).min(full.height() - 24.0);
        // animasi pegas masuk (menu sheet)
        let mt = if self.reduced_motion { 1.0 }
            else { (self.menu_open_at.elapsed().as_secs_f32() / 0.28).clamp(0.0, 1.0) };
        if mt < 1.0 { ui.ctx().request_repaint_after(std::time::Duration::from_millis(16)); }
        let scale = 0.92 + 0.08 * ease_out_back(mt);
        let target = Rect::from_min_size(Pos2::new(
            pos.x.clamp(full.left() + 8.0, full.right() - mw - 8.0),
            pos.y.clamp(full.top() + 8.0, full.bottom() - mh - 8.0)),
            Vec2::new(mw, mh));
        let rect = Rect::from_center_size(
            Pos2::new(target.center().x, target.center().y + (1.0 - ease_out_cubic(mt)) * 14.0),
            target.size() * scale);
        // latar redup
        p.rect_filled(full, egui::CornerRadius::ZERO,
            Color32::from_rgba_unmultiplied(0, 0, 0, (90.0 * mt) as u8));
        let pressed = ui.input(|i| i.pointer.primary_pressed());
        let ppos = ui.input(|i| i.pointer.interact_pos());
        // bayangan + panel
        for (dy, a) in [(8.0, 50u8), (4.0, 70)] {
            p.rect_filled(rect.translate(Vec2::new(0.0, dy)), egui::CornerRadius::same(12),
                Color32::from_rgba_unmultiplied(0, 0, 0, a));
        }
        p.rect_filled(rect, egui::CornerRadius::same(12),
            if pal.bg == Color32::BLACK { Color32::from_rgb(0x28, 0x28, 0x28) } else { Color32::WHITE });
        rrect_stroke(&p, rect, 12.0, Stroke::new(1.0, pal.line));
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(rect.shrink(6.0)));
        child.set_clip_rect(rect);
        let fav = self.store.is_fav(&t.id);
        let mut action: Option<String> = None;
        egui::ScrollArea::vertical().id_salt("menu-scroll").show(&mut child, |ui| {
            let w = ui.available_width();
            let mut row = |ui: &mut egui::Ui, label: &str, ic: Ic, key: &str,
                           action: &mut Option<String>| {
                let (r, _) = ui.allocate_exact_size(Vec2::new(w, 40.0), Sense::hover());
                let resp = self.hit(ui, r, format!("menu-{}", key));
                if resp.hovered() { rrect(&p, r, 6.0, pal.card2); }
                icon(&p, ic, Pos2::new(r.left() + 22.0, r.center().y), 18.0, pal.muted);
                draw_text(&p, Pos2::new(r.left() + 44.0, r.center().y - 9.5),
                    &trunc(&p, label, fid(14.0, 600), w - 56.0), fid(14.0, 600), pal.text);
                if resp.clicked() { *action = Some(key.to_string()); }
            };
            row(ui, "Putar berikutnya", Ic::Next, "play-next", &mut action);
            row(ui, "Tambah ke antrean", Ic::Queue, "queue", &mut action);
            row(ui, if fav { "Hapus dari Favorit" } else { "Sukai lagu ini" },
                if fav { Ic::HeartFill } else { Ic::Heart }, "fav", &mut action);
            row(ui, "Putar sekarang", Ic::Play, "play", &mut action);
            row(ui, "Unduh", Ic::Download, "download", &mut action);
            row(ui, "Bagikan…", Ic::Share, "share", &mut action);
            row(ui, "Lihat artis", Ic::Note, "artist", &mut action);
            if menu.queue_idx.is_some() {
                row(ui, "Hapus dari antrean", Ic::Trash, "queue-remove", &mut action);
            }
            if menu.playlist_idx.is_some() {
                row(ui, "Hapus dari playlist ini", Ic::Trash, "playlist-remove", &mut action);
            }
            if self.store.downloads.iter().any(|x| x.id == t.id) {
                row(ui, "Hapus unduhan", Ic::Trash, "download-remove", &mut action);
            }
            ui.add_space(6.0);
            let (hr, _) = ui.allocate_exact_size(Vec2::new(w, 24.0), Sense::hover());
            draw_text(&p, Pos2::new(hr.left() + 10.0, hr.top() + 2.0), "TAMBAH KE PLAYLIST",
                fid(10.5, 700), pal.muted);
            if pls.is_empty() {
                row(ui, "Buat playlist baru", Ic::Plus, "pl-new", &mut action);
            } else {
                for (i, pl) in pls.iter().enumerate() {
                    row(ui, &pl.name.clone(), Ic::Note, &format!("pl{}", i), &mut action);
                }
                row(ui, "Buat playlist baru", Ic::Plus, "pl-new", &mut action);
            }
        });
        if let Some(a) = action {
            self.menu = None;
            match a.as_str() {
                "play-next" => self.play_next(t),
                "queue" => self.add_queue(t),
                "fav" => self.toggle_fav_pop(&t),
                "play" => self.play_at(vec![t], 0),
                "download" => self.download(t),
                "share" => self.share(ctx, &t),
                "artist" => self.open_artist(t.artist.clone()),
                "queue-remove" => {
                    if let Some(i) = menu.queue_idx { self.queue_remove(i); }
                }
                "playlist-remove" => {
                    if let Some(pi) = menu.playlist_idx {
                        if let Some(pl) = self.store.playlists.get_mut(pi) {
                            pl.tracks.retain(|x| x.id != t.id);
                        }
                        self.store.save();
                        self.toast(format!("Dihapus dari playlist: {}", t.title));
                    }
                }
                "download-remove" => {
                    if let Some(dl) = self.store.downloads.iter().find(|x| x.id == t.id).cloned() {
                        if !dl.file.is_empty() { let _ = std::fs::remove_file(&dl.file); }
                    }
                    self.store.downloads.retain(|x| x.id != t.id);
                    self.store.remove_download_meta(&t.id);
                    self.store.save();
                    self.toast(format!("Unduhan dihapus: {}", t.title));
                }
                "pl-new" => {
                    let name = format!("Playlist Saya #{}", self.store.playlists.len() + 1);
                    self.store.playlists.push(store::Playlist { name: name.clone(), tracks: vec![t] });
                    self.store.playlist_ids.push(format!("local_{}", store::now_ms()));
                    self.store.save();
                    self.toast(format!("Ditambahkan ke \"{}\"", name));
                }
                other => {
                    if let Some(i) = other.strip_prefix("pl").and_then(|x| x.parse::<usize>().ok()) {
                        if let Some(pl) = self.store.playlists.get_mut(i) {
                            if pl.tracks.iter().any(|x| x.id == t.id) {
                                self.toast("Sudah ada di playlist itu");
                            } else {
                                pl.tracks.push(t);
                                let name = pl.name.clone();
                                self.store.save();
                                self.toast(format!("Ditambahkan ke \"{}\"", name));
                            }
                        }
                    }
                }
            }
        } else if pressed {
            if let Some(pp) = ppos {
                if !rect.contains(pp) { self.menu = None; }
            }
        }
    }

    /// 10. Dialog bagikan: pratinjau kartu 1080x1350, simpan/salin/link/native.
    fn share_dialog(&mut self, ui: &egui::Ui, full: Rect, pal: &Pal, ctx: &egui::Context) {
        let Some(sh) = self.share_state.clone() else { return; };
        let p = ui.painter().clone();
        p.rect_filled(full, egui::CornerRadius::ZERO, Color32::from_rgba_unmultiplied(0, 0, 0, 150));
        let dw = 560.0f32.min(full.width() - 32.0);
        let dh = 560.0f32.min(full.height() - 32.0);
        let rect = Rect::from_center_size(full.center(), Vec2::new(dw, dh));
        p.rect_filled(rect, egui::CornerRadius::same(14), pal.panel);
        rrect_stroke(&p, rect, 14.0, Stroke::new(1.0, pal.line));
        draw_text(&p, Pos2::new(rect.left() + 20.0, rect.top() + 16.0), "Bagikan",
            fid(20.0, 800), pal.text);
        draw_text(&p, Pos2::new(rect.left() + 20.0, rect.top() + 44.0),
            &trunc(&p, &format!("{} — {}", sh.track.title, sh.track.artist), fid(13.5, 400), dw - 90.0),
            fid(13.5, 400), pal.muted);
        if self.icon_btn(ui, Pos2::new(rect.right() - 28.0, rect.top() + 28.0), 16.0,
            Ic::X, pal.muted, Some(pal.card2), "share-close".into()) {
            self.share_state = None;
            return;
        }
        // pratinjau kartu
        let card_h = dh - 210.0;
        let card_w = card_h * 1080.0 / 1350.0;
        let card_r = Rect::from_center_size(
            Pos2::new(rect.center().x, rect.top() + 76.0 + card_h / 2.0), Vec2::new(card_w, card_h));
        rrect(&p, card_r, 10.0, pal.card);
        if let Some(tex) = self.textures.get(&format!("sharecard://{}", sh.track.id)) {
            p.image(tex.id(), card_r, Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)), Color32::WHITE);
        } else {
            draw_text(&p, Pos2::new(card_r.center().x - 70.0, card_r.center().y - 10.0),
                "Membuat kartu…", fid(14.0, 600), pal.muted);
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(150));
        }
        let mut y = rect.bottom() - 118.0;
        if !sh.status.is_empty() {
            draw_text(&p, Pos2::new(rect.left() + 20.0, y),
                &trunc(&p, &sh.status, fid(12.5, 600), dw - 40.0), fid(12.5, 600), pal.muted);
            y += 26.0;
        }
        let link = format!("https://music.youtube.com/watch?v={}", sh.track.id);
        let bw = (dw - 40.0 - 24.0) / 4.0;
        let mut bx = rect.left() + 20.0;
        let mut act: Option<&str> = None;
        for (label, key) in [("Simpan kartu", "save"), ("Salin gambar", "copy-img"),
            ("Salin link", "copy-link"), ("Salin file kartu", "native")] {
            let br = Rect::from_min_size(Pos2::new(bx, y), Vec2::new(bw, 44.0));
            let primary = key == "native";
            if self.pill(ui, br, label,
                if primary { pal.accent } else { pal.card2 },
                if primary { Color32::BLACK } else { pal.text },
                fid(13.0, 800), format!("share-{}", key)) { act = Some(key); }
            bx += bw + 8.0;
        }
        match act {
            Some("save") => {
                if sh.ready {
                    self.toast(format!("Kartu tersimpan: {}", sh.path));
                    if let Some(s2) = &mut self.share_state {
                        s2.status = format!("Tersimpan di {}", sh.path);
                    }
                } else { self.toast("Kartu masih dibuat, tunggu sebentar"); }
            }
            Some("copy-img") => {
                if sh.ready {
                    match sharecard::copy_image_to_clipboard(std::path::Path::new(&sh.path)) {
                        Ok(()) => self.toast("Gambar kartu disalin — tempel di aplikasi tujuan"),
                        Err(e) => {
                            ctx.copy_text(sh.path.clone());
                            self.toast(format!("{} Path kartu disalin.", e));
                        }
                    }
                } else { self.toast("Kartu masih dibuat, tunggu sebentar"); }
            }
            Some("copy-link") => {
                ctx.copy_text(link);
                self.toast("Link lagu disalin");
            }
            Some("native") => {
                // Share UI Windows tidak bisa dipanggil dari app native ini tanpa
                // paket MSIX/AUMID; jujur: salin file kartu ke clipboard untuk ditempel.
                if sh.ready {
                    match copy_file_clipboard_windows(&sh.path) {
                        Ok(()) => self.toast("File kartu disalin — tempel (Ctrl+V) di WA/aplikasi tujuan"),
                        Err(_) => {
                            ctx.copy_text(link);
                            self.toast("Share langsung tidak tersedia di sini; link lagu disalin");
                        }
                    }
                } else {
                    ctx.copy_text(link);
                    self.toast("Link lagu disalin");
                }
            }
            _ => {}
        }
        // klik luar menutup
        let pressed = ui.input(|i| i.pointer.primary_pressed());
        if pressed {
            if let Some(pp) = ui.input(|i| i.pointer.interact_pos()) {
                if !rect.contains(pp) { self.share_state = None; }
            }
        }
    }

    /// Dialog versi baru: catatan rilis, status/progres jujur, tombol
    /// unduh+pasang (Windows) / unduh saja + link (non-Windows).
    fn update_dialog(&mut self, ui: &mut egui::Ui, full: Rect, pal: &Pal, ctx: &egui::Context) {
        if !self.update_dialog_open { return; }
        let Some(rel) = self.update_release.clone() else {
            self.update_dialog_open = false;
            return;
        };
        let p = ui.painter().clone();
        p.rect_filled(full, egui::CornerRadius::ZERO, Color32::from_rgba_unmultiplied(0, 0, 0, 150));
        let dw = 620.0f32.min(full.width() - 32.0);
        let dh = 600.0f32.min(full.height() - 32.0);
        let rect = Rect::from_center_size(full.center(), Vec2::new(dw, dh));
        p.rect_filled(rect, egui::CornerRadius::same(14), pal.panel);
        rrect_stroke(&p, rect, 14.0, Stroke::new(1.0, pal.line));
        draw_text(&p, Pos2::new(rect.left() + 20.0, rect.top() + 16.0),
            if self.update_is_newer { "Pembaruan tersedia" } else { "Pembaruan" },
            fid(20.0, 800), pal.text);
        let date: String = rel.published_at.chars().take(10).collect();
        draw_text(&p, Pos2::new(rect.left() + 20.0, rect.top() + 46.0),
            &trunc(&p, &format!("{} → {}{}{}", VERSION, rel.tag,
                if date.is_empty() { String::new() } else { format!(" • {}", date) },
                if rel.name.is_empty() || rel.name == rel.tag { String::new() }
                else { format!(" • {}", rel.name) }),
                fid(13.5, 600), dw - 90.0),
            fid(13.5, 600), pal.muted);
        if self.icon_btn(ui, Pos2::new(rect.right() - 28.0, rect.top() + 28.0), 16.0,
            Ic::X, pal.muted, Some(pal.card2), "upd-close-x".into()) {
            self.update_dialog_open = false;
            return;
        }
        // info file Setup
        let setup_line = match &rel.setup {
            Some(a) => format!("File: {} ({})", a.name, fmt_bytes(a.size)),
            None => "Rilis ini tidak berisi asset Setup (.exe) untuk Windows.".to_string(),
        };
        draw_text(&p, Pos2::new(rect.left() + 20.0, rect.top() + 70.0),
            &trunc(&p, &setup_line, fid(13.0, 400), dw - 40.0), fid(13.0, 400), pal.muted);
        #[cfg(not(windows))]
        draw_text(&p, Pos2::new(rect.left() + 20.0, rect.top() + 90.0),
            "Pasang otomatis hanya di Windows; di sini unduh saja / buka halaman rilis.",
            fid(12.5, 400), pal.muted);
        // catatan rilis (bisa di-scroll)
        draw_text(&p, Pos2::new(rect.left() + 20.0, rect.top() + 112.0),
            "Catatan rilis", fid(14.0, 800), pal.text);
        let notes = if rel.notes.is_empty() {
            "(Tidak ada catatan rilis dari GitHub.)".to_string()
        } else { clean_release_notes(&rel.notes) };
        let note_lines = wrap_lines(&p, &notes, fid(13.0, 400), dw - 64.0);
        let notes_rect = Rect::from_min_max(
            Pos2::new(rect.left() + 20.0, rect.top() + 136.0),
            Pos2::new(rect.right() - 20.0, rect.bottom() - 176.0));
        rrect(&p, notes_rect, 10.0, pal.card);
        {
            let mut child = ui.new_child(egui::UiBuilder::new().max_rect(notes_rect));
            child.set_clip_rect(notes_rect);
            egui::ScrollArea::vertical().id_salt("upd-notes")
                .show(&mut child, |ui| {
                    ui.set_width(notes_rect.width());
                    let shown = note_lines.len().min(300);
                    let (r, _) = ui.allocate_exact_size(
                        Vec2::new(notes_rect.width(), shown as f32 * 19.0 + 20.0),
                        Sense::hover());
                    let cp = ui.painter().clone();
                    for (i, l) in note_lines.iter().take(shown).enumerate() {
                        draw_text(&cp, Pos2::new(r.left() + 14.0, r.top() + 10.0 + i as f32 * 19.0),
                            l, fid(13.0, 400), pal.text);
                    }
                    if note_lines.len() > shown {
                        draw_text(&cp, Pos2::new(r.left() + 14.0, r.bottom() - 18.0),
                            "… catatan lengkap di halaman rilis", fid(12.5, 600), pal.muted);
                    }
                });
        }
        // status + progres
        let mut y = rect.bottom() - 164.0;
        if !self.update_status.is_empty() {
            let lines = wrap_lines(&p, &self.update_status.clone(), fid(12.5, 600), dw - 40.0);
            for l in lines.iter().take(3) {
                draw_text(&p, Pos2::new(rect.left() + 20.0, y),
                    &trunc(&p, l, fid(12.5, 600), dw - 40.0), fid(12.5, 600), pal.muted);
                y += 18.0;
            }
        }
        if self.update_downloading {
            if let Some((got, total)) = self.update_progress {
                let bar = Rect::from_min_size(Pos2::new(rect.left() + 20.0, rect.bottom() - 104.0),
                    Vec2::new(dw - 40.0, 8.0));
                rrect(&p, bar, 4.0, pal.card2);
                let frac = if total > 0 {
                    (got as f32 / total as f32).clamp(0.0, 1.0)
                } else { 0.0 };
                if frac > 0.0 {
                    rrect(&p, Rect::from_min_size(bar.min,
                        Vec2::new(bar.width() * frac, bar.height())), 4.0, pal.accent);
                }
            }
            ctx.request_repaint_after(std::time::Duration::from_millis(200));
        }
        // tombol bawah
        let by = rect.bottom() - 72.0;
        let mut bx = rect.left() + 20.0;
        let mut act: Option<&str> = None;
        if self.update_is_newer && rel.setup.is_some() {
            let label = if self.update_downloading {
                "Mengunduh…"
            } else if self.update_downloaded.is_some() {
                #[cfg(windows)] { "Pasang sekarang" }
                #[cfg(not(windows))] { "Unduh lagi" }
            } else {
                #[cfg(windows)] { "Unduh & pasang" }
                #[cfg(not(windows))] { "Unduh saja" } // catatan di atas dialog: tanpa pasang otomatis
            };
            let bw = text_w(&p, label, fid(13.5, 800)) + 36.0;
            let br = Rect::from_min_size(Pos2::new(bx, by), Vec2::new(bw, 48.0));
            if self.pill(ui, br, label, pal.accent, Color32::BLACK,
                fid(13.5, 800), "upd-download".into()) { act = Some("download"); }
            bx += bw + 10.0;
        }
        let close_label = if self.update_is_newer { "Nanti" } else { "Tutup" };
        let close_bw = text_w(&p, close_label, fid(13.5, 800)) + 32.0;
        for (label, key) in [("Halaman rilis", "open"), ("Salin link", "copy")] {
            let bw = text_w(&p, label, fid(13.5, 800)) + 32.0;
            // sisakan ruang tombol Nanti/Tutup di kanan agar tidak tumpang tindih
            if bx + bw > rect.right() - 20.0 - close_bw - 10.0 { break; }
            let br = Rect::from_min_size(Pos2::new(bx, by), Vec2::new(bw, 48.0));
            if self.pill(ui, br, label, pal.card2, pal.text,
                fid(13.5, 800), format!("upd-{}", key)) { act = Some(key); }
            bx += bw + 10.0;
        }
        let br = Rect::from_min_size(Pos2::new(rect.right() - 20.0 - close_bw, by), Vec2::new(close_bw, 48.0));
        if self.pill(ui, br, close_label, pal.card2, pal.text,
            fid(13.5, 800), "upd-close".into()) { act = Some("close"); }
        match act {
            Some("download") => {
                if self.update_downloading {
                    self.toast("Unduhan pembaruan sedang jalan…");
                } else if let Some(path) = self.update_downloaded.clone() {
                    #[cfg(windows)]
                    {
                        self.store.save();
                        self.persist_queue();
                        match update::launch_installer(std::path::Path::new(&path)) {
                            Ok(()) => std::process::exit(0),
                            Err(e) => {
                                self.update_status = format!(
                                    "Installer gagal dijalankan: {} File ada di {}", e, path);
                                self.toast(e);
                            }
                        }
                    }
                    #[cfg(not(windows))]
                    {
                        let _ = path;
                        self.start_update_download();
                    }
                } else {
                    self.start_update_download();
                }
            }
            Some("open") => self.open_release_page(),
            Some("copy") => {
                ctx.copy_text(rel.html_url.clone());
                self.toast("Link halaman rilis disalin");
            }
            Some("close") => { self.update_dialog_open = false; }
            _ => {}
        }
        // klik luar menutup (unduhan tetap jalan di latar bila sedang jalan)
        let pressed = ui.input(|i| i.pointer.primary_pressed());
        if pressed {
            if let Some(pp) = ui.input(|i| i.pointer.interact_pos()) {
                if !rect.contains(pp) { self.update_dialog_open = false; }
            }
        }
    }

    /// 11. PiP / widget melayang: viewport egui always-on-top, bisa di-drag.
    fn pip_viewport(&mut self, ctx: &egui::Context, pal: &Pal) {
        if !self.pip_open { self.pip_was_open = false; return; }
        let cur = self.current.clone();
        let st = self.player.snapshot();
        // v3.2.3: strip lirik ringkas (baris aktif + berikutnya) hanya
        // bila dinyalakan; mati = PiP bersih persis seperti sebelumnya.
        let pip_lyrics = self.store.pip_lyrics;
        let disp_pos = if self.player_started { st.pos } else { self.restore_pos };
        let (pip_active, pip_next) = if pip_lyrics {
            pip_lyric_lines(&self.lyrics, &self.lyrics_plain, disp_pos)
        } else { (String::new(), String::new()) };
        let pip_loading = self.lyrics_loading;
        let pip_h = if pip_lyrics { 204.0 } else { 124.0 };
        let mut builder = egui::ViewportBuilder::default()
            .with_title("AdiPlay PiP")
            .with_inner_size([372.0, pip_h])
            .with_min_inner_size([300.0, if pip_lyrics { 184.0 } else { 104.0 }])
            .with_always_on_top()
            .with_decorations(false)
            .with_resizable(true);
        if !self.pip_was_open {
            if self.shot.is_some() {
                builder = builder.with_position(Pos2::new(1320.0, 620.0));
            } else if let Some(pos) = self.store.fw_pos {
                builder = builder.with_position(Pos2::new(pos[0], pos[1]));
            }
            self.pip_was_open = true;
        }
        let mut action: Option<&str> = None;
        let mut new_pos: Option<[f32; 2]> = None;
        let pal2 = self.current_pal();
        let textures = &self.textures;
        ctx.show_viewport_immediate(
            egui::ViewportId::from_hash_of("adiplay-pip"), builder, |ctx, _class| {
                let full = ctx.screen_rect();
                if let Some(outer) = ctx.input(|i| i.viewport().outer_rect) {
                    new_pos = Some([outer.left(), outer.top()]);
                }
                if ctx.input(|i| i.viewport().close_requested()) { action = Some("close"); }
                egui::CentralPanel::default()
                    .frame(egui::Frame::NONE.fill(pal2.panel))
                    .show(ctx, |ui| {
                        let p = ui.painter().clone();
                        rrect(&p, full, 12.0, pal2.panel);
                        rrect_stroke(&p, full, 12.0, Stroke::new(1.0, pal2.line));
                        // drag dari latar
                        let drag = ui.interact(full, egui::Id::new("pip-drag"), Sense::click_and_drag());
                        if drag.drag_started() {
                            ctx.send_viewport_cmd(egui::ViewportCommand::StartDrag);
                        }
                        if let Some(cur) = &cur {
                            let cov = Rect::from_min_size(
                                Pos2::new(full.left() + 14.0, full.top() + 14.0), Vec2::splat(72.0));
                            rrect(&p, cov, 8.0, pal2.card2);
                            if let Some(tex) = textures.get(&cur.thumb) {
                                p.image(tex.id(), cov,
                                    Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)), Color32::WHITE);
                            } else {
                                icon(&p, Ic::Note, cov.center(), 32.0, pal2.muted);
                            }
                            let tx = cov.right() + 14.0;
                            draw_text(&p, Pos2::new(tx, full.top() + 18.0),
                                &trunc(&p, &cur.title, fid(15.5, 800), full.width() - 176.0),
                                fid(15.5, 800), pal2.text);
                            draw_text(&p, Pos2::new(tx, full.top() + 42.0),
                                &trunc(&p, &cur.artist, fid(13.0, 400), full.width() - 176.0),
                                fid(13.0, 400), pal2.muted);
                            // strip lirik ringkas: HANYA baris aktif +
                            // baris berikut kecil, bukan lirik penuh.
                            if pip_lyrics {
                                let strip = Rect::from_min_size(
                                    Pos2::new(full.left() + 14.0, full.top() + 94.0),
                                    Vec2::new(full.width() - 28.0, 46.0));
                                rrect(&p, strip, 10.0, pal2.card2);
                                rrect(&p, Rect::from_min_size(
                                    Pos2::new(strip.left() + 10.0, strip.top() + 9.0),
                                    Vec2::new(4.0, strip.height() - 18.0)),
                                    2.0, pal2.accent);
                                let active_label = if !pip_active.is_empty() {
                                    pip_active.clone()
                                } else if pip_loading {
                                    "Memuat lirik…".to_string()
                                } else {
                                    "Lirik belum ditemukan".to_string()
                                };
                                draw_text(&p,
                                    Pos2::new(strip.left() + 24.0, strip.top() + 6.0),
                                    &trunc(&p, &active_label, fid(14.5, 700),
                                        strip.width() - 38.0),
                                    fid(14.5, 700), pal2.text);
                                if !pip_next.is_empty() {
                                    draw_text(&p,
                                        Pos2::new(strip.left() + 24.0, strip.top() + 27.0),
                                        &trunc(&p, &pip_next, fid(12.0, 400),
                                            strip.width() - 38.0),
                                        fid(12.0, 400), pal2.muted);
                                }
                            }
                            // progres tipis
                            let dur = self.current_dur(&st);
                            let frac = if dur > 0.0 { (st.pos / dur) as f32 } else { 0.0 };
                            let bar = Rect::from_min_size(Pos2::new(full.left() + 14.0, full.bottom() - 16.0),
                                Vec2::new(full.width() - 28.0, 4.0));
                            rrect(&p, bar, 2.0, pal2.card2);
                            rrect(&p, Rect::from_min_size(bar.min, Vec2::new(bar.width() * frac.clamp(0.0, 1.0), 4.0)),
                                2.0, pal2.accent);
                        } else {
                            draw_text(&p, Pos2::new(full.left() + 16.0, full.top() + 20.0),
                                "Belum ada lagu diputar", fid(15.0, 700), pal2.text);
                            if pip_lyrics {
                                draw_text(&p, Pos2::new(full.left() + 16.0, full.top() + 100.0),
                                    "Lirik tampil di sini saat lagu diputar",
                                    fid(12.5, 400), pal2.muted);
                            }
                        }
                        // tombol: prev/play/next/tutup (interact manual, tanpa &mut self)
                        let cy = full.bottom() - 44.0;
                        let cx = full.center().x + 40.0;
                        let mut btn = |ui: &egui::Ui, c: Pos2, ic: Ic, name: &'static str,
                                       col: Color32,
                                       action: &mut Option<&str>| {
                            let resp = ui.interact(Rect::from_center_size(c, Vec2::splat(40.0)),
                                egui::Id::new(format!("pip-{}", name)), Sense::click())
                                .on_hover_text(match name {
                                    "play" => "Putar / jeda", "next" => "Berikutnya",
                                    "prev" => "Sebelumnya",
                                    "lyrics" => if pip_lyrics {
                                        "Sembunyikan lirik"
                                    } else { "Tampilkan lirik" },
                                    _ => "Tutup PiP",
                                });
                            if resp.hovered() { p.circle_filled(c, 19.0, pal2.card2); }
                            icon(&p, ic, c, 20.0, col);
                            if resp.clicked() { *action = Some(name); }
                        };
                        btn(ui, Pos2::new(cx - 52.0, cy), Ic::Prev, "prev", pal2.text, &mut action);
                        // play/pause morph sederhana di PiP
                        let resp = ui.interact(Rect::from_center_size(Pos2::new(cx, cy), Vec2::splat(44.0)),
                            egui::Id::new("pip-play"), Sense::click()).on_hover_text("Putar / jeda");
                        p.circle_filled(Pos2::new(cx, cy), if resp.hovered() { 21.0 } else { 20.0 }, pal2.accent);
                        icon(&p, if st.playing { Ic::Pause } else { Ic::Play },
                            Pos2::new(cx, cy), 20.0, Color32::BLACK);
                        if resp.clicked() { action = Some("play"); }
                        btn(ui, Pos2::new(cx + 52.0, cy), Ic::Next, "next", pal2.text, &mut action);
                        // tampil/sembunyi lirik (pilihan disimpan di store)
                        let lyr_c = Pos2::new(full.right() - 62.0, full.top() + 26.0);
                        if pip_lyrics {
                            p.circle_filled(lyr_c, 19.0,
                                Color32::from_rgba_unmultiplied(
                                    pal2.accent.r(), pal2.accent.g(),
                                    pal2.accent.b(), 48));
                        }
                        btn(ui, lyr_c, Ic::Mic, "lyrics",
                            if pip_lyrics { pal2.accent } else { pal2.muted },
                            &mut action);
                        btn(ui, Pos2::new(full.right() - 26.0, full.top() + 26.0), Ic::X, "close", pal2.text, &mut action);
                    });
            });
        if let Some(pos) = new_pos {
            if self.store.fw_pos != Some(pos) {
                self.store.fw_pos = Some(pos);
                // simpan berkala saja agar tidak menulis tiap frame
                if self.persist_last.elapsed().as_secs() > 5 { self.store.save(); }
            }
        }
        match action {
            Some("play") => self.toggle_play(),
            Some("next") => self.next_track(false),
            Some("prev") => self.prev_track(),
            Some("lyrics") => {
                self.store.pip_lyrics = !self.store.pip_lyrics;
                self.store.save();
            }
            Some("close") => { self.pip_open = false; self.store.save(); }
            _ => {}
        }
        let _ = pal;
    }

}

impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        ensure_icons(ctx);
        self.frame += 1;
        self.handle_msgs(ctx);
        self.tick_search_debounce(ctx);
        self.maybe_prefetch_wide();
        // seret file/folder musik lokal ke jendela
        {
            let dropped: Vec<std::path::PathBuf> = ctx.input(|i| {
                i.raw.dropped_files.iter().filter_map(|f| f.path.clone()).collect()
            });
            if !dropped.is_empty() {
                for path in dropped {
                    self.scan_local_folder(path.to_string_lossy().to_string());
                }
                self.page = Page::Library;
                self.lib_tab = 6;
                self.toast("Memindai file/folder yang diseret…");
            }
        }
        // logo tertanam
        if !self.textures.contains_key("logo://mark") && !self.thumb_pending.contains("logo://mark") {
            self.thumb_pending.insert("logo://mark".into());
            let _ = self.tx.send(Msg::Thumb("logo://mark".into(),
                include_bytes!("../assets/logo-mark.png").to_vec()));
        }
        let st = self.player.snapshot();
        // 1. sinkron crossfade/gapless otomatis: generation berubah = deck berganti
        if st.generation != self.last_generation {
            let first = self.last_generation == 0 && self.manual_play_id.is_empty();
            self.last_generation = st.generation;
            if !first && !st.current_id.is_empty()
                && self.current.as_ref().map(|c| c.id.as_str()) != Some(st.current_id.as_str()) {
                // peralihan otomatis (preload) atau crossfade manual
                if self.manual_play_id == st.current_id {
                    self.manual_play_id.clear();
                } else if let Some(idx) = self.pending_transition_idx.take()
                    .filter(|&i| self.queue.get(i).map(|t| t.id.as_str()) == Some(st.current_id.as_str()))
                    .or_else(|| self.preloaded_idx
                        .filter(|&i| self.queue.get(i).map(|t| t.id.as_str()) == Some(st.current_id.as_str())))
                    .or_else(|| self.queue.iter().position(|t| t.id == st.current_id))
                {
                    self.qidx = idx;
                    self.shuffle_next = None;
                    self.preloaded_id.clear();
                    self.preloaded_idx = None;
                    self.preloaded_radio = false;
                    let t = self.queue[idx].clone();
                    self.player.clear_segments();
                    self.on_track_started(t, true);
                } else if self.preloaded_radio
                    || self.radio.iter().any(|t| t.id == st.current_id) {
                    // autoplay radio mengambil alih
                    let cur_id = st.current_id.clone();
                    let mut radio = self.radio.clone();
                    if let Some(pos) = radio.iter().position(|t| t.id == cur_id) {
                        radio.drain(..pos);
                    }
                    if radio.is_empty() {
                        radio = vec![Track { id: cur_id.clone(), title: "Radio".into(),
                            artist: String::new(), thumb: String::new(), dur: st.dur, file: String::new() }];
                    }
                    self.queue = radio;
                    self.q_user = vec![false; self.queue.len()];
                    self.qidx = 0;
                    self.q_context = "Autoplay radio".into();
                    self.preloaded_id.clear();
                    self.preloaded_radio = false;
                    let t = self.queue[0].clone();
                    self.player.clear_segments();
                    self.toast("Autoplay radio: lagu setipe");
                    self.on_track_started(t, true);
                }
            } else if self.manual_play_id == st.current_id {
                self.manual_play_id.clear();
            }
        }
        let st = self.player.snapshot();
        // status loading/buffering/error jujur dari ProgState
        if self.current.is_some() && self.player_started {
            if st.first_sound_ms > 0 || st.buffered > 0.4 {
                self.loading_track = false;
            } else if st.buffering {
                self.loading_track = true;
            }
            if !st.error.is_empty() && st.pos < 0.5 && st.first_sound_ms == 0
                && self.track_change_at.elapsed().as_secs() > 2 {
                self.load_error = format!("Gagal memutar: {}", st.error);
                self.loading_track = false;
            } else if st.first_sound_ms > 0 {
                self.load_error.clear();
            }
        }
        // lagu selesai tanpa deck cadangan (repeat/autoplay/manual)
        if st.ended && self.player_started {
            if let Some(cur) = self.current.clone() {
                let key = format!("{}:{}", cur.id, st.generation);
                if self.ended_handled_for != key {
                    self.ended_handled_for = key;
                    self.next_track(true);
                }
            }
        }
        // 2. statistik dengar berkala + simpan posisi antrean
        {
            let dt = self.listen_last.elapsed().as_secs_f64().min(2.0);
            self.listen_last = std::time::Instant::now();
            if st.playing && !st.buffering && self.current.is_some() {
                self.listen_pending += dt * self.store.speed as f64;
            }
            self.integ_tick(st.playing && !st.buffering, dt);
            if self.listen_pending >= 10.0 {
                self.flush_listen();
                self.store.save();
            }
            if self.player_started && self.persist_last.elapsed().as_secs() >= 10 {
                // posisi episode podcast untuk lanjut nanti
                if let Some(cur) = self.current.clone() {
                    if cur.id.starts_with("pod:") && st.pos > 5.0 {
                        self.store.podcast_positions.insert(cur.id.clone(), st.pos);
                    }
                }
                self.persist_queue();
            }
            // ukur latensi klik -> bunyi pertama
            if let Some((cid, at)) = self.click_at.clone() {
                if st.current_id == cid && st.first_sound_ms > 0 {
                    let wall = at.elapsed().as_millis() as u64;
                    self.store.record_click_latency(wall.max(st.first_sound_ms));
                    self.store.save();
                    self.click_at = None;
                } else if at.elapsed().as_secs() > 30 {
                    self.click_at = None;
                }
            }
        }
        // sleep timer
        if let Some(until) = self.sleep_until {
            if std::time::Instant::now() >= until {
                self.sleep_until = None;
                self.sleep_min = 0;
                self.player.pause();
                self.toast("Sleep timer: musik dijeda");
            }
        }
        // 11. media keys global Windows
        for act in media_keys_poll(&mut self.media_prev) {
            match act {
                "play" => self.toggle_play(),
                "next" => self.next_track(false),
                "prev" => self.prev_track(),
                "stop" => self.player.pause(),
                _ => {}
            }
        }
        // demo screenshot: putar lagu pertama agar panel+mini terisi
        if self.shot.is_some() && !self.demo_played {
            let g: Vec<Track> = self.recent_tracks().into_iter().map(|(t, _)| t).collect();
            let g = if g.len() >= 3 { g } else { self.home_songs() };
            if g.len() >= 3 {
                self.demo_played = true;
                self.play_at(g.into_iter().take(8).collect(), 0);
                if self.shot.as_ref().map(|x| x.1.as_str()) == Some("share") {
                    if let Some(cur) = self.current.clone() { self.share_open(cur, vec![]); }
                }
            }
        }
        // durasi dari engine (hint diperhalus) dicatat agar panel tidak 0:00
        {
            let st = self.player.snapshot();
            if st.dur > 0.0 {
                if let Some(c) = self.current.clone() {
                    if (c.dur - st.dur).abs() > 1.0 { self.learn_dur(&c.id, st.dur); }
                }
            }
        }
        // 11/13. shortcut lengkap
        // shortcut mati hanya saat mengetik di kotak teks (bukan saat tombol fokus)
        let typing = self.text_typing;
        self.text_typing = false;
        if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            if self.update_dialog_open { self.update_dialog_open = false; }
            else if self.share_state.is_some() { self.share_state = None; }
            else if self.menu.is_some() { self.menu = None; }
            else if self.pip_open { self.pip_open = false; }
            else if self.focus {
                self.focus = false;
                ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(false));
            }
            else if self.np_open && self.page != Page::Home { self.np_open = false; }
        }
        if !typing {
            let shift = ctx.input(|i| i.modifiers.shift);
            if ctx.input(|i| i.key_pressed(egui::Key::Space)) { self.toggle_play(); }
            if shift && ctx.input(|i| i.key_pressed(egui::Key::ArrowRight)) {
                self.next_track(false);
            } else if shift && ctx.input(|i| i.key_pressed(egui::Key::ArrowLeft)) {
                self.prev_track();
            } else if ctx.input(|i| i.key_pressed(egui::Key::ArrowRight)) {
                let s = self.player.snapshot();
                if self.player_started { self.player.seek(s.pos + 10.0); }
            } else if ctx.input(|i| i.key_pressed(egui::Key::ArrowLeft)) {
                let s = self.player.snapshot();
                if self.player_started { self.player.seek((s.pos - 10.0).max(0.0)); }
            }
            if ctx.input(|i| i.key_pressed(egui::Key::M)) { self.toggle_mute(); }
            if ctx.input(|i| i.key_pressed(egui::Key::ArrowUp)) {
                let v = self.store.volume + 0.05;
                self.set_volume(v);
                self.toast(format!("Volume {}%", (self.store.volume * 100.0) as i32));
            }
            if ctx.input(|i| i.key_pressed(egui::Key::ArrowDown)) {
                let v = self.store.volume - 0.05;
                self.set_volume(v);
                self.toast(format!("Volume {}%", (self.store.volume * 100.0) as i32));
            }
        }
        // selalu bangun berkala bila ada lagu: media keys tetap hidup
        // saat pause/minimize (polling di update)
        if st.playing || self.loading_track || st.buffering || self.pip_open
            || self.current.is_some() {
            ctx.request_repaint_after(std::time::Duration::from_millis(120));
        }
        if self.update_checking || self.update_downloading {
            ctx.request_repaint_after(std::time::Duration::from_millis(250));
        }

        let pal = self.current_pal();
        {
            let mut vis = if pal.light { egui::Visuals::light() } else { egui::Visuals::dark() };
            vis.override_text_color = Some(pal.text);
            vis.panel_fill = pal.panel;
            vis.window_fill = pal.panel;
            vis.extreme_bg_color = pal.card2;
            vis.selection.bg_fill = pal.accent;
            vis.selection.stroke.color = Color32::BLACK;
            ctx.set_visuals(vis);
        }
        let full = ctx.screen_rect();
        egui::CentralPanel::default()
            .frame(egui::Frame::NONE.fill(pal.bg))
            .show(ctx, |ui| {
                let p = ui.painter().clone();
                p.rect_filled(full, egui::CornerRadius::ZERO, pal.bg);
                let margin = 12.0;
                let gap = 12.0;
                let mini_h = if self.current.is_some() { 90.0 } else { 0.0 };
                let body = Rect::from_min_max(
                    Pos2::new(full.left() + margin, full.top() + margin),
                    Pos2::new(full.right() - margin,
                        full.bottom() - margin - if mini_h > 0.0 { mini_h + gap } else { 0.0 }));
                let show_sidebar = !self.focus && body.width() > 980.0;
                let show_np = self.np_open && body.width() > 760.0;
                let side_w = if show_sidebar { 280.0 } else { 0.0 };
                // panel Sedang Diputar geser masuk/keluar halus
                let np_anim = self.anim(ui, "np-panel-anim".into(),
                    if show_np { 1.0 } else { 0.0 }, 0.32);
                let np_target = if self.focus { (body.width() * 0.55).min(560.0) } else { 340.0 };
                let np_w = if np_anim > 0.02 { np_target * ease_out_cubic(np_anim) } else { 0.0 };
                let show_np = np_w > 60.0;
                let center_w = body.width() - side_w - np_w
                    - gap * ((show_sidebar as u8 + show_np as u8) as f32);
                let mut cx = body.left();
                if show_sidebar {
                    let r = Rect::from_min_size(Pos2::new(cx, body.top()), Vec2::new(side_w, body.height()));
                    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(r));
                    self.sidebar(&mut child, r, &pal);
                    cx += side_w + gap;
                }
                // tengah
                let center = Rect::from_min_size(Pos2::new(cx, body.top()),
                    Vec2::new(center_w.max(320.0), body.height()));
                rrect(&p, center.translate(Vec2::new(0.0,4.0)), 12.0, Color32::from_rgba_unmultiplied(0,0,0,90));
                rrect(&p, center, 12.0, pal.panel);
                rrect_stroke(&p, center, 12.0, Stroke::new(1.0, pal.line));
                let mut child = ui.new_child(egui::UiBuilder::new().max_rect(center));
                child.set_clip_rect(center);
                let tb = Rect::from_min_size(Pos2::new(center.left() + 24.0, center.top() + 12.0),
                    Vec2::new(center.width() - 48.0, 42.0));
                self.topbar(&mut child, tb, &pal, ctx);
                if self.last_page != self.page {
                    self.last_page = self.page;
                    self.page_since = std::time::Instant::now();
                }
                let pt = if self.reduced_motion { 1.0 }
                    else { (self.page_since.elapsed().as_secs_f32() / 0.26).clamp(0.0, 1.0) };
                let pe = ease_out_cubic(pt);
                if pt < 1.0 { ctx.request_repaint_after(std::time::Duration::from_millis(16)); }
                let content = Rect::from_min_max(
                    Pos2::new(center.left() + 24.0, center.top() + 74.0 + (1.0 - pe) * 10.0),
                    Pos2::new(center.right() - 24.0, center.bottom() - 8.0));
                let mut page_ui = ui.new_child(egui::UiBuilder::new().max_rect(content));
                page_ui.set_clip_rect(content);
                let mut scroll = egui::ScrollArea::vertical()
                    .id_salt(format!("page-{:?}", self.page));
                if self.shot.as_ref().map(|x| x.1.as_str()) == Some("eq") {
                    scroll = scroll.vertical_scroll_offset(980.0);
                }
                scroll.show(&mut page_ui, |ui| {
                        ui.set_width(content.width());
                        match self.page {
                            Page::Home => self.page_home(ui, &pal),
                            Page::Search => self.page_search(ui, &pal),
                            Page::Charts => self.page_charts(ui, &pal),
                            Page::Queue => self.page_queue(ui, &pal),
                            Page::Library => self.page_library(ui, &pal),
                            Page::Settings => self.page_settings(ui, &pal),
                            Page::Profile => self.page_profile(ui, &pal),
                            Page::Playlist(i) => self.page_playlist(ui, i, &pal),
                            Page::Artist => self.page_artist(ui, &pal),
                            Page::Browse => self.page_browse(ui, &pal),
                            Page::Stats => self.page_stats(ui, &pal),
                            Page::Mix => self.page_mix(ui, &pal),
                        }
                    });
                // halaman fade naik: selubung panel memudar
                if pe < 1.0 {
                    p.rect_filled(content, egui::CornerRadius::ZERO,
                        Color32::from_rgba_unmultiplied(pal.panel.r(), pal.panel.g(), pal.panel.b(),
                            ((1.0 - pe) * 200.0) as u8));
                }
                cx += center_w + gap;
                if show_np {
                    let r = Rect::from_min_size(Pos2::new(cx, body.top()), Vec2::new(np_w, body.height()));
                    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(r));
                    child.set_clip_rect(r);
                    self.np_panel(&mut child, r, &pal, ctx);
                }
                if mini_h > 0.0 {
                    // mini player naik halus saat pertama muncul
                    let mini_anim = self.anim(ui, "mini-anim".into(), 1.0, 0.35);
                    let slide = (1.0 - ease_out_back(mini_anim)) * 30.0;
                    let r = Rect::from_min_size(
                        Pos2::new(full.left() + margin, full.bottom() - margin - mini_h + slide),
                        Vec2::new(full.width() - margin * 2.0, mini_h));
                    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(r));
                    child.set_clip_rect(r);
                    self.mini_player(&mut child, r, &pal, ctx);
                }
                // toast (naik halus)
                if std::time::Instant::now() < self.toast_until && !self.toast.is_empty() {
                    let tw = (text_w(&p, &self.toast.clone(), fid(14.0, 600)) + 36.0)
                        .min(full.width() - 40.0);
                    let remain = self.toast_until.duration_since(std::time::Instant::now())
                        .as_secs_f32();
                    let tin = ((3.0 - remain) / 0.25).clamp(0.0, 1.0);
                    let slide = if self.reduced_motion { 0.0 }
                        else { (1.0 - ease_out_back(tin)) * 18.0 };
                    let r = Rect::from_center_size(
                        Pos2::new(full.center().x, full.bottom() - mini_h - 44.0 + slide),
                        Vec2::new(tw, 44.0));
                    rrect(&p, r.translate(Vec2::new(0.0, 4.0)), 10.0,
                        Color32::from_rgba_unmultiplied(0,0,0,110));
                    rrect(&p, r, 10.0, pal.card2);
                    rrect(&p, Rect::from_min_size(Pos2::new(r.left() + 10.0, r.top() + 8.0),
                        Vec2::new(4.0, r.height() - 16.0)), 2.0, pal.accent);
                    draw_text(&p, Pos2::new(r.left() + 24.0, r.center().y - 10.0),
                        &trunc(&p, &self.toast.clone(), fid(14.0, 600), tw - 42.0),
                        fid(14.0, 600), pal.text);
                    ctx.request_repaint_after(std::time::Duration::from_millis(300));
                }
                if !self.np_open && self.current.is_some() && !self.focus {
                    let br = Rect::from_min_size(Pos2::new(body.right() - 196.0, body.top() + 12.0), Vec2::new(184.0, 42.0));
                    let resp = self.hit(ui, br, "np-show".into()).on_hover_text("Tampilkan panel Sedang Diputar");
                    rrect(&p, br, 21.0, pal.accent);
                    icon(&p, Ic::ChevL, Pos2::new(br.left() + 24.0, br.center().y), 18.0, Color32::BLACK);
                    draw_text(&p, Pos2::new(br.left() + 42.0, br.center().y - 9.0), "Sedang Diputar", fid(13.5, 800), Color32::BLACK);
                    if resp.clicked() { self.np_open = true; }
                }
                self.profile_prompt_dialog(ui, full, &pal, ctx);
                self.menu_popup(ui, full, &pal, ctx);
                self.share_dialog(ui, full, &pal, ctx);
                self.update_dialog(ui, full, &pal, ctx);
            });
        self.pip_viewport(ctx, &pal);

        // screenshot smoke test
        if let Some((path, pg, frames)) = &mut self.shot {
            let page_ready = match pg.as_str() {
                "browse" => !self.browse_loading && self.demo_browse_opened
                    && (self.browse.as_ref().map(|b| !b.tracks.is_empty() || !b.sections.is_empty())
                        .unwrap_or(false) || self.frame > 700),
                "lyrics" | "lyrics-candidates" | "pip" | "pip-lyrics-on"
                | "pip-lyrics-off" => !self.lyrics_loading,
                "search" => !self.search_loading && !self.search_entities.is_empty(),
                "share" => self.share_state.as_ref().map(|x| x.ready).unwrap_or(false),
                _ => true,
            };
            let ready = (self.demo_played && !self.loading_track && self.current.is_some()
                && page_ready
                && self.current.as_ref().map(|c| self.textures.contains_key(&c.thumb)).unwrap_or(false))
                || self.frame > 1500;
            if ready { *frames += 1; }
            if *frames > 120 && !self.shot_sent {
                self.shot_sent = true;
                ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(Default::default()));
            }
            let events = ctx.input(|i| i.events.clone());
            for e in events {
                if let egui::Event::Screenshot { image, .. } = e {
                    let (w, h) = (image.width(), image.height());
                    let mut buf = Vec::with_capacity(w * h * 4);
                    for px in &image.pixels { buf.extend_from_slice(&px.to_array()); }
                    if let Some(img) = image::RgbaImage::from_raw(w as u32, h as u32, buf) {
                        let _ = img.save(path.clone());
                        eprintln!("[shot] tersimpan {} {}x{}", path, w, h);
                    }
                    std::process::exit(0);
                }
            }
            ctx.request_repaint_after(std::time::Duration::from_millis(50));
            if self.frame > 60 * 90 {
                eprintln!("[shot] timeout");
                std::process::exit(2);
            }
        }
    }
}

fn setup_fonts(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();
    let mut add = |name: &str, bytes: &'static [u8]| {
        fonts.font_data.insert(name.to_string(),
            std::sync::Arc::new(egui::FontData::from_static(bytes)));
        fonts.families.insert(FontFamily::Name(name.into()),
            vec![name.to_string(), "Ubuntu-Light".to_string()]);
    };
    add("fig", include_bytes!("../assets/Figtree-400.ttf"));
    add("fig6", include_bytes!("../assets/Figtree-600.ttf"));
    add("fig7", include_bytes!("../assets/Figtree-700.ttf"));
    add("fig8", include_bytes!("../assets/Figtree-800.ttf"));
    add("fig9", include_bytes!("../assets/Figtree-900.ttf"));
    // Fallback aksara non-Latin dari font sistem (Hangul/kana/hanzi/
    // Siril/Yunani/Arab/Ibrani): Figtree tidak punya glyph-nya, tanpa ini
    // lirik Korea/Jepang tampil "???". Windows: Malgun/Yu Gothic/YaHei/
    // Segoe UI; Linux: Noto Sans CJK + Noto Sans.
    let mut fallbacks: Vec<String> = Vec::new();
    let candidates: &[&str] = &[
        "C:\\Windows\\Fonts\\malgun.ttf", "C:\\Windows\\Fonts\\YuGothM.ttc",
        "C:\\Windows\\Fonts\\msgothic.ttc", "C:\\Windows\\Fonts\\msyh.ttc",
        "C:\\Windows\\Fonts\\segoeui.ttf", "C:\\Windows\\Fonts\\arial.ttf",
        "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc",
        "/usr/share/fonts/truetype/noto/NotoSans-Regular.ttf",
        "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
        "/System/Library/Fonts/AppleSDGothicNeo.ttc",
        "/System/Library/Fonts/Hiragino Sans GB.ttc",
    ];
    for (i, path) in candidates.iter().enumerate() {
        if fallbacks.len() >= 4 { break; }
        if let Ok(bytes) = std::fs::read(path) {
            if bytes.len() > 64 * 1024 * 1024 { continue; }
            let name = format!("sys-fallback-{}", i);
            fonts.font_data.insert(name.clone(),
                std::sync::Arc::new(egui::FontData::from_owned(bytes)));
            fallbacks.push(name);
        }
    }
    if !fallbacks.is_empty() {
        for fam in ["fig", "fig6", "fig7", "fig8", "fig9"] {
            if let Some(list) = fonts.families.get_mut(&FontFamily::Name(fam.into())) {
                for fb in &fallbacks { list.push(fb.clone()); }
            }
        }
    }
    let mut proportional = vec!["fig".to_string(), "Ubuntu-Light".to_string()];
    proportional.extend(fallbacks);
    fonts.families.insert(FontFamily::Proportional, proportional);
    ctx.set_fonts(fonts);
    let mut style = (*ctx.style()).clone();
    style.visuals.dark_mode = true;
    style.visuals.override_text_color = Some(Color32::WHITE);
    style.spacing.scroll.bar_width = 10.0;
    style.spacing.scroll.floating = true;
    style.spacing.scroll.bar_outer_margin = 0.0;
    style.visuals.widgets.inactive.bg_fill = Color32::from_rgba_unmultiplied(255,255,255,71);
    style.visuals.widgets.hovered.bg_fill = Color32::from_rgba_unmultiplied(255,255,255,115);
    ctx.set_style(style);
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    // mode server saja untuk smoke test API
    if std::env::var("ADIPLAY_NATIVE_SERVER_ONLY").is_ok() {
        let port = server::start_server();
        println!("AdiPlay Native server http://127.0.0.1:{}", port);
        loop { std::thread::sleep(std::time::Duration::from_secs(3600)); }
    }
    // tes decode: --decode <file>
    if let Some(i) = args.iter().position(|a| a == "--decode") {
        let path = args.get(i + 1).cloned().unwrap_or_default();
        match std::fs::read(&path) {
            Ok(bytes) => match player::decode_probe(bytes) {
                Ok((dur, n, sr, ch)) => {
                    println!("decode OK durasi={:.2}s sampel={} rate={} kanal={}", dur, n, sr, ch);
                }
                Err(e) => { println!("decode GAGAL: {}", e); std::process::exit(1); }
            },
            Err(e) => { println!("baca file gagal: {}", e); std::process::exit(1); }
        }
        return;
    }
    if args.iter().any(|a| a == "--version" || a == "-V") {
        println!("AdiPlay-Native {}", VERSION);
        return;
    }
    // deep link: --go=favorit|mix|cari|unduhan|koleksi|pengaturan
    let go = args.iter().find_map(|a| a.strip_prefix("--go=").map(|s| s.to_string()))
        .or_else(|| {
            let i = args.iter().position(|a| a == "--go")?;
            args.get(i + 1).cloned()
        });
    let port = server::start_server();
    server::slog(&format!("AdiPlay-Native {} server lokal port {}", VERSION, port));
    let icon = image::load_from_memory(include_bytes!("../assets/logo-mark.png"))
        .map(|img| {
            let rgba = img.to_rgba8();
            egui::IconData { rgba: rgba.as_raw().clone(),
                width: rgba.width(), height: rgba.height() }
        }).ok();
    let mut viewport = egui::ViewportBuilder::default()
        .with_title(format!("AdiPlay {}", VERSION))
        .with_inner_size([1280.0, 820.0])
        .with_min_inner_size([900.0, 600.0]);
    if let Some(ic) = icon { viewport = viewport.with_icon(ic); }
    let options = eframe::NativeOptions {
        viewport,
        renderer: eframe::Renderer::Glow,
        ..Default::default()
    };
    let result = eframe::run_native("AdiPlay-Native", options, Box::new(move |cc| {
        setup_fonts(&cc.egui_ctx);
        Ok(Box::new(App::new(port, go)))
    }));
    if let Err(e) = result {
        eprintln!("AdiPlay-Native gagal start: {}", e);
        std::process::exit(1);
    }
}

#[cfg(test)]
mod tests_v323 {
    use super::*;
    use serde_json::json;

    #[test]
    fn version_dari_judul_dan_meta() {
        assert_eq!(version_of_title("Saranghae (Live)"), "live");
        assert_eq!(version_of_title("Sewu Kutho - Remix"), "remix");
        assert_eq!(version_of_title("Bento (Versi Akustik)"), "acoustic");
        assert_eq!(version_of_title("Alive and Well"), "");
        assert_eq!(version_of_title("Kembang Kenangan"), "");
        let meta = lyric_meta_of_value(&json!({
            "videoId": "abc", "title": "Lagu (Live)",
            "album": {"name": "Album Senja", "browseId": "MPRE1"},
            "lyricsBrowseId": "MPLYt-xyz"
        }));
        assert_eq!(meta.lyrics_browse_id, "MPLYt-xyz");
        assert_eq!(meta.album, "Album Senja");
        assert_eq!(meta.version, "live");
        // browseId album bukan lyricsBrowseId
        let meta2 = lyric_meta_of_value(&json!({"browseId": "MPRE1"}));
        assert!(meta2.lyrics_browse_id.is_empty());
    }

    #[test]
    fn collect_meta_dari_respons_api() {
        let v = json!({"sections": [{"items": [
            {"videoId": "v1", "title": "Satu",
             "album": {"name": "Alb A", "browseId": "MPRE1"}},
            {"track": {"id": "v2", "title": "Dua (Remix)"},
             "album": "Alb B"}
        ]}]});
        let mut out = HashMap::new();
        collect_track_metas(&v, &mut out);
        assert_eq!(out["v1"].album, "Alb A");
        assert_eq!(out["v2"].album, "Alb B");
        assert_eq!(out["v2"].version, "remix");
    }

    #[test]
    fn kandidat_parse_terpilih_dan_selisih() {
        let v = json!({
            "source": "LRCLIB",
            "candidates": [
                {"fingerprint": "fp1", "source": "LRCLIB", "title": "Satu",
                 "artist": "Artis", "album": "Alb", "duration": 214,
                 "syncedLyrics": "[00:01.00]halo"},
                {"source": "NetEase", "title": "Satu (Live)",
                 "artist": "Artis", "duration": "3:46",
                 "plainLyrics": "halo live"},
                {"fingerprint": "fp1", "source": "LRCLIB", "title": "Satu",
                 "duration": 214},
                {"fingerprint": "fp3", "source": "Textyl",
                 "version": "original", "durationDiff": -40.0,
                 "synced": true, "plain": false, "selected": false,
                 "rejected": "durasi mustahil", "note": "selisih besar"}
            ]
        });
        let cands = lyric_candidates_of(&v);
        assert_eq!(cands.len(), 3); // dedupe fingerprint
        assert_eq!(cands[0].fingerprint, "fp1");
        assert!(cands[0].has_embedded());
        assert_eq!(cands[1].version, "live");
        assert!(cands[1].fingerprint.starts_with("fp-"));
        assert_eq!(cands[1].diff(214.0), Some(12.0));
        assert_eq!(fmt_dur_diff(12.0), "+12,0 dtk");
        assert_eq!(fmt_dur_diff(-5.0), "−5,0 dtk");
        assert_eq!(fmt_dur_diff(0.0), "durasi sama");
        // terpilih dari kecocokan sumber, lalu flag/id eksplisit menang
        assert!(cands[2].has_synced && !cands[2].has_plain);
        assert_eq!(cands[2].rejected, "durasi mustahil");
        assert_eq!(cands[2].diff(214.0), Some(-40.0));
        assert_eq!(selected_candidate_idx(&cands, &v, "LRCLIB"), Some(0));
        let v2 = json!({"selectedCandidateId": cands[1].fingerprint});
        assert_eq!(selected_candidate_idx(&cands, &v2, "LRCLIB"), Some(1));
    }

    #[test]
    fn lyrics_path_kirim_meta_dan_pilihan() {
        let meta = TrackLyricMeta {
            lyrics_browse_id: "MPLYt-1".into(),
            album: "Album Senja".into(), version: "live".into(),
        };
        let p = lyrics_path("Satu (Live)", "Artis", 214.0, "vid1",
            &meta, Some("fp1"), -0.5,
            &[("fp1".to_string(), -0.5), ("fp2".to_string(), 1.2)], None);
        for part in ["lyricsBrowseId=MPLYt-1", "browseId=MPLYt-1",
                     "album=Album%20Senja", "version=live",
                     "candidate=fp1", "candidateId=fp1",
                     "fingerprint=fp1", "offset=-0.5", "duration=214",
                     "candidateOffsets=fp1%3A-0.5%2Cfp2%3A1.2"] {
            assert!(p.contains(part), "missing {} in {}", part, p);
        }
        // tanpa metadata/pilihan: tidak ada parameter kosong
        let p2 = lyrics_path("Satu", "Artis", 200.0, "vid2",
            &TrackLyricMeta::default(), None, 0.0, &[], Some(123));
        assert!(!p2.contains("lyricsBrowseId"));
        assert!(!p2.contains("album="));
        assert!(!p2.contains("candidate="));
        assert!(p2.contains("retry=123"));
    }

    #[test]
    fn pip_hanya_baris_aktif_dan_berikutnya() {
        let lyrics = vec![
            (0.0, "baris satu".to_string()),
            (4.0, "".to_string()),
            (8.0, "baris dua".to_string()),
            (12.0, "baris tiga".to_string()),
        ];
        assert_eq!(pip_lyric_lines(&lyrics, &[], 9.0),
            ("baris dua".to_string(), "baris tiga".to_string()));
        assert_eq!(pip_lyric_lines(&lyrics, &[], 99.0),
            ("baris tiga".to_string(), String::new()));
        let plain = vec!["polos satu".to_string(), "polos dua".to_string(),
                         "polos tiga".to_string()];
        assert_eq!(pip_lyric_lines(&[], &plain, 0.0),
            ("polos satu".to_string(), "polos dua".to_string()));
        assert_eq!(pip_lyric_lines(&[], &[], 0.0),
            (String::new(), String::new()));
    }
}
