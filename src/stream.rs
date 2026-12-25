// AdiPlay stream berlapis v2.8.0 — porting persis dari
// rich-music-desktop/server.js baris 1048-1521 (bagian stream saja;
// proxy /api/stream ditulis main.rs memakai resolve()+invalidate()).
//
// Urutan lapisan (sama persis JS):
//   1. Baru: VISIONOS + IOS_PRODUCER paralel, newStyle, tanpa probe,
//      utamakan itag 140 (hi) / 139 (low); LOGIN_REQUIRED -> panen
//      visitorData segar lalu ulangi sekali.
//   2. Lama: ANDROID_VR, IOS, ANDROID, TVHTML5, WEB_REMIX stagger
//      0/500/1100/1900/3000/4300ms + probe; VISIONOS last resort saja.
//   3. HLS (hlsManifestUrl yang tertangkap lapisan 1).
//   4. Invidious yt.chocolatemoo53.com latest_version itag 140/139.
//   5. Unggahan resmi lain (search lagu, skor judul+artis >= 5, maks 3,
//      resolve berlapis tanpa alt lagi, client ditambah "|ALT").
// Cache stream 30 menit LRU 120 + dedupe inflight, visitorData dipanen
// dari respons player (cadangan search WEB_REMIX) dan dihangatkan saat
// server hidup, prefetch menghangatkan 64KB pertama.
//
// Penyimpangan terpaksa dari JS (blocking threads, bukan async):
// - Tidak ada AbortController: thread yang kalah lomba dibiarkan selesai
//   sendiri, hasilnya diabaikan (JS membatalkan fetch-nya).
// - Probe/prefetch/invidious membaca lewat get_stream sebatas range yang
//   diminta, bukan mengunduh seluruh body respons.
// - _norm tanpa crate unicode: aksen Latin umum dipetakan ke huruf dasar,
//   karakter non-ASCII lain jadi spasi (JS memakai NFKD).
// - Bila semua client lama dikecualikan, langsung error agar VISIONOS
//   last resort jalan (JS menggantung selamanya pada kasus itu).

use serde_json::{json, Value};
use std::collections::{HashMap, VecDeque};
use std::io::Read;
use std::sync::mpsc;
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crate::http;

const VERSION: &str = "2.8.0";

#[derive(Clone, Debug)]
pub struct StreamInfo {
    pub url: String,
    pub mime: String,
    pub bitrate: i64,
    pub itag: i64,
    pub codecs: String,
    pub ua: String,
    pub client: String,
    pub layer: String,
    pub alt_vid: Option<String>,
    pub low: bool,
    pub t: u128,
}

fn now_ms() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0)
}

/* ---- STREAM_CLIENTS (persis server.js) ---- */
struct Client {
    name: &'static str,
    ver: &'static str,
    id: &'static str,
    ua: &'static str,
    host: &'static str,
}

const STREAM_CLIENTS: &[Client] = &[
    Client { name: "ANDROID_VR", ver: "1.65.10", id: "28", ua: "com.google.android.apps.youtube.vr.oculus/1.65.10 (Linux; U; Android 12L; eureka-user Build/SQ3A.220605.009.A1) gzip", host: "www.youtube.com" },
    Client { name: "IOS", ver: "21.26.4", id: "5", ua: "com.google.ios.youtube/21.26.4 (iPhone16,2; U; CPU iOS 18_3_2 like Mac OS X;)", host: "www.youtube.com" },
    Client { name: "ANDROID", ver: "21.26.364", id: "3", ua: "com.google.android.youtube/21.26.364 (Linux; U; Android 11) gzip", host: "www.youtube.com" },
    Client { name: "TVHTML5", ver: "5.20260707", id: "7", ua: "Mozilla/5.0 (ChromiumStylePlatform) Cobalt/Version", host: "www.youtube.com" },
    Client { name: "WEB_REMIX", ver: "1.20260707.12.00", id: "67", ua: "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 Chrome/124.0 Safari/537.36", host: "music.youtube.com" },
    Client { name: "VISIONOS", ver: "1.02", id: "101", ua: "Mozilla/5.0 (Macintosh; Intel Mac OS X 15_7_3) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/26.0 Safari/605.1.15", host: "www.youtube.com" },
    Client { name: "IOS_PRODUCER", ver: "0.147.945", id: "92", ua: "com.google.ios.youtubeproducer/0.147.945 (iPhone16,2; U; CPU iOS 18_3_2 like Mac OS X;)", host: "www.youtube.com" },
];

fn client_extra(name: &str) -> Value {
    match name {
        "ANDROID_VR" => json!({"deviceMake":"Oculus","deviceModel":"Quest 3","androidSdkVersion":32,"osName":"Android","osVersion":"12L"}),
        "IOS" | "IOS_PRODUCER" => json!({"deviceMake":"Apple","deviceModel":"iPhone16,2","osName":"iPhone","osVersion":"18.3.2.22D82"}),
        "ANDROID" => json!({"androidSdkVersion":30,"osName":"Android","osVersion":"11"}),
        "VISIONOS" => json!({"deviceMake":"Apple","deviceModel":"RealityDevice17,1","osName":"visionOS","osVersion":"26.5.23O471"}),
        _ => json!({}),
    }
}

// NEW_CLIENTS = VISIONOS + IOS_PRODUCER; OLD_CLIENTS = semua kecuali IOS_PRODUCER.
fn new_clients() -> Vec<&'static Client> {
    STREAM_CLIENTS
        .iter()
        .filter(|c| c.name == "VISIONOS" || c.name == "IOS_PRODUCER")
        .collect()
}
fn old_clients() -> Vec<&'static Client> {
    STREAM_CLIENTS
        .iter()
        .filter(|c| c.name != "IOS_PRODUCER")
        .collect()
}
fn find_client(name: &str) -> &'static Client {
    STREAM_CLIENTS.iter().find(|c| c.name == name).unwrap()
}

/* ---- visitorData ---- */
fn visitor_slot() -> &'static Mutex<Option<String>> {
    static V: OnceLock<Mutex<Option<String>>> = OnceLock::new();
    V.get_or_init(|| Mutex::new(None))
}
fn visitor_data() -> Option<String> {
    visitor_slot().lock().unwrap().clone()
}
fn set_visitor_data(v: Option<String>) {
    *visitor_slot().lock().unwrap() = v;
}

fn fetch_visitor_data() -> Option<String> {
    if let Some(v) = visitor_data() {
        return Some(v);
    }
    // Panen dari respons player sendiri dulu (terbukti segar, persis APK);
    // search WEB_REMIX hanya cadangan.
    let cl = find_client("VISIONOS");
    let _ = resolve_with_client(cl, "BLQPNaBklGA", None, false, true, true, None);
    if let Some(v) = visitor_data() {
        return Some(v);
    }
    let body = json!({
        "context": {"client": {"clientName": "WEB_REMIX", "clientVersion": "1.20260707.12.00", "hl": "id", "gl": "ID"}},
        "query": "musik"
    });
    if let Ok(r) = http::post_json(
        "https://music.youtube.com/youtubei/v1/search?prettyPrint=false",
        &[
            ("Content-Type", "application/json"),
            ("User-Agent", "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 Chrome/124.0 Safari/537.36"),
            ("X-YouTube-Client-Name", "67"),
            ("X-YouTube-Client-Version", "1.20260707.12.00"),
        ],
        &body,
        10000,
    ) {
        if let Ok(d) = r.json() {
            if let Some(v) = d
                .get("responseContext")
                .and_then(|c| c.get("visitorData"))
                .and_then(|v| v.as_str())
            {
                if !v.is_empty() {
                    set_visitor_data(Some(v.to_string()));
                }
            }
        }
    }
    visitor_data()
}

/// Hangatkan visitorData sejak server hidup (panen respons player).
/// Non-blocking: jalan di thread sendiri setelah 500ms, persis setTimeout JS.
pub fn warm_visitor() {
    std::thread::spawn(|| {
        std::thread::sleep(Duration::from_millis(500));
        let _ = fetch_visitor_data();
    });
}

/* ---- pilih format ---- */
fn cipher_url(cipher: &str) -> Option<String> {
    let mut url: Option<String> = None;
    let mut sig: Option<String> = None;
    let mut sp: Option<String> = None;
    for pair in cipher.split('&') {
        if let Some((k, v)) = pair.split_once('=') {
            match k {
                "url" => url = Some(http::dec(v)),
                "s" => sig = Some(http::dec(v)),
                "sp" => sp = Some(http::dec(v)),
                _ => {}
            }
        }
    }
    let url = url?;
    if url.is_empty() {
        return None;
    }
    match sig {
        Some(sig) if !sig.is_empty() => {
            let sp = sp.filter(|s| !s.is_empty()).unwrap_or_else(|| "signature".into());
            let sep = if url.contains('?') { "&" } else { "?" };
            Some(format!("{}{}{}={}", url, sep, sp, http::enc(&sig)))
        }
        _ => Some(url),
    }
}

struct Cand {
    url: String,
    mime: String,
    bitrate: i64,
    score: f64,
    itag: i64,
    codecs: String,
}

fn pick_formats(fmts: &[Value], low: bool) -> Vec<Cand> {
    let mut cands = Vec::new();
    for f in fmts {
        let mime_type = f.get("mimeType").and_then(|v| v.as_str()).unwrap_or("");
        if !mime_type.starts_with("audio/") {
            continue;
        }
        if let Some(track) = f.get("audioTrack") {
            if track.get("audioIsDefault").and_then(|v| v.as_bool()) == Some(false) {
                continue;
            }
        }
        let url = match f.get("url").and_then(|v| v.as_str()) {
            Some(u) if !u.is_empty() => Some(u.to_string()),
            _ => f
                .get("signatureCipher")
                .and_then(|v| v.as_str())
                .and_then(cipher_url),
        };
        let url = match url {
            Some(u) => u,
            None => continue,
        };
        let br = f.get("bitrate").and_then(|v| v.as_i64()).unwrap_or(0);
        let mp4 = mime_type.contains("mp4");
        // Chromium <audio> menolak sebagian codec YouTube (xHE-AAC
        // mp4a.40.42, EC-3/AC-3, Opus-in-MP4) dengan code 4 walau URL
        // probe OK. Hanya codec yang bisa diputar browser: AAC-LC/HE-AAC
        // di MP4, Opus/Vorbis di WebM.
        let codecs = mime_type
            .split("codecs=\"")
            .nth(1)
            .and_then(|s| s.split('"').next())
            .unwrap_or("")
            .to_lowercase();
        if mp4 && !codecs.is_empty() {
            let ok = ["mp4a.40.2", "mp4a.40.5"].iter().any(|p| {
                codecs == *p || codecs.starts_with(&format!("{},", p))
            });
            if !ok {
                continue;
            }
        }
        if !mp4 && !codecs.is_empty() {
            let ok = ["opus", "vorbis"].iter().any(|p| {
                codecs == *p || codecs.starts_with(&format!("{},", p))
            });
            if !ok {
                continue;
            }
        }
        let itag = f.get("itag").and_then(|v| v.as_i64()).unwrap_or(0);
        let score = if low {
            // sweet spot 48-80kbps: penalti jarak, penalti keras >96kbps
            let kb = br as f64 / 1000.0;
            -(kb - 64.0).abs()
                - if kb > 96.0 { (kb - 96.0) * 4.0 } else { 0.0 }
                - if kb != 0.0 && kb < 32.0 { 60.0 } else { 0.0 }
                + if mp4 { 6.0 } else { 0.0 }
        } else {
            br as f64
                + if mp4 { 1_000_000.0 } else { 0.0 }
                + if itag == 140 {
                    500_000.0
                } else if itag == 139 {
                    400_000.0
                } else {
                    0.0
                }
        };
        cands.push(Cand {
            url,
            mime: mime_type.split(';').next().unwrap_or("").to_string(),
            bitrate: br,
            score,
            itag,
            codecs,
        });
    }
    cands.sort_by(|a, b| b.score.partial_cmp(&a.score).unwrap_or(std::cmp::Ordering::Equal));
    cands
}

fn probe_url(url: &str, ua: &str) -> bool {
    // googlevideo kadang 403 pada probe range kecil format low/webm;
    // ulangi sekali dengan range lebih besar sebelum menyerah.
    for (range, limit) in [("bytes=0-4095", 4096u64), ("bytes=0-65535", 65536u64)] {
        let (status, headers, mut reader) = match http::get_stream(
            url,
            &[
                ("User-Agent", ua),
                ("Range", range),
                ("Accept-Encoding", "identity"),
            ],
            4000,
        ) {
            Ok(v) => v,
            Err(_) => return false,
        };
        let mut head = Vec::new();
        let _ = reader.by_ref().take(limit).read_to_end(&mut head);
        if status == 200 || status == 206 {
            // Tolak body init-segment saja / bukan audio yang probe OK tapi
            // membuat Chromium gagal code 4: wajib magic MP4 ftyp atau
            // WebM EBML dan total ukuran masuk akal bila Content-Range ada.
            let cr = headers
                .iter()
                .find(|(k, _)| k.eq_ignore_ascii_case("content-range"))
                .map(|(_, v)| v.as_str())
                .unwrap_or("");
            let total: i64 = cr
                .rsplit('/')
                .next()
                .and_then(|s| s.trim().parse().ok())
                .unwrap_or(0);
            if total != 0 && total < 200_000 {
                return false;
            }
            let is_mp4 = head.len() > 8 && &head[4..8] == b"ftyp";
            let is_webm = head.len() > 4
                && head[0] == 0x1a
                && head[1] == 0x45
                && head[2] == 0xdf
                && head[3] == 0xa3;
            if head.len() >= 16 && !is_mp4 && !is_webm {
                return false;
            }
            return true;
        }
        if status != 403 && status != 416 {
            return false;
        }
    }
    false
}

type HlsBox = Arc<Mutex<Option<String>>>;

fn resolve_with_client(
    cl: &Client,
    vid: &str,
    vd: Option<String>,
    low: bool,
    new_style: bool,
    no_probe: bool,
    hls_box: Option<HlsBox>,
) -> Result<StreamInfo, String> {
    let mut client = if new_style {
        json!({"clientName": cl.name, "clientVersion": cl.ver, "hl": "en", "userAgent": cl.ua})
    } else {
        json!({"clientName": cl.name, "clientVersion": cl.ver, "hl": "id", "gl": "ID", "userAgent": cl.ua})
    };
    if let (Some(obj), Some(extra)) = (client.as_object_mut(), client_extra(cl.name).as_object()) {
        for (k, v) in extra {
            obj.insert(k.clone(), v.clone());
        }
    }
    if let Some(vd) = &vd {
        client["visitorData"] = json!(vd);
    }
    let mut headers: Vec<(&str, &str)> = vec![
        ("Content-Type", "application/json"),
        ("User-Agent", cl.ua),
        ("X-YouTube-Client-Name", cl.id),
        ("X-YouTube-Client-Version", cl.ver),
    ];
    if let Some(vd) = &vd {
        headers.push(("X-Goog-Visitor-Id", vd.as_str()));
    }
    if new_style {
        headers.push(("Origin", "https://www.youtube.com"));
    }
    if cl.host.starts_with("music") {
        headers.push(("Origin", "https://music.youtube.com"));
        headers.push(("Referer", "https://music.youtube.com/"));
    }
    let body = if new_style {
        json!({
            "context": {"client": client},
            "videoId": vid,
            "playbackContext": {"contentPlaybackContext": {"html5Preference": "HTML5_PREF_WANTS"}},
            "contentCheckOk": true,
            "racyCheckOk": true
        })
    } else {
        json!({
            "context": {"client": client},
            "videoId": vid,
            "contentCheckOk": true,
            "racyCheckOk": true
        })
    };
    let url = format!("https://{}/youtubei/v1/player?prettyPrint=false", cl.host);
    let r = http::post_json(&url, &headers, &body, 7000)?;
    let d = r.json()?;
    if let Some(v) = d
        .get("responseContext")
        .and_then(|c| c.get("visitorData"))
        .and_then(|v| v.as_str())
    {
        if !v.is_empty() {
            set_visitor_data(Some(v.to_string()));
        }
    }
    let status = d
        .get("playabilityStatus")
        .and_then(|p| p.get("status"))
        .and_then(|v| v.as_str())
        .unwrap_or("");
    let reason = d
        .get("playabilityStatus")
        .and_then(|p| p.get("reason"))
        .and_then(|v| v.as_str())
        .unwrap_or("");
    eprintln!("[stream] {} {} {}", cl.name, status, reason);
    if status != "OK" {
        return Err(if status.is_empty() {
            format!("HTTP {}", r.status)
        } else {
            status.to_string()
        });
    }
    let streaming = d.get("streamingData");
    let fmts: Vec<Value> = streaming
        .and_then(|s| s.get("adaptiveFormats").or_else(|| s.get("formats")))
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    let hls = streaming
        .and_then(|s| s.get("hlsManifestUrl"))
        .and_then(|v| v.as_str())
        .map(|s| s.to_string());
    if let (Some(hls_box), Some(hls)) = (&hls_box, &hls) {
        let mut slot = hls_box.lock().unwrap();
        if slot.is_none() {
            *slot = Some(hls.clone());
        }
    }
    let cands = pick_formats(&fmts, low);
    if cands.is_empty() {
        return Err("no audio format".into());
    }
    let make = |c: &Cand, layer: &str| StreamInfo {
        url: c.url.clone(),
        mime: c.mime.clone(),
        bitrate: c.bitrate,
        itag: c.itag,
        codecs: c.codecs.clone(),
        ua: cl.ua.to_string(),
        client: cl.name.to_string(),
        layer: layer.to_string(),
        alt_vid: None,
        low,
        t: now_ms(),
    };
    if no_probe {
        // Jalur baru terbukti 206 sampai akhir file tanpa probe; probe
        // hanya menambah 0,3-1,4 dtk. Utamakan itag 140/139 persis APK.
        let want = if low { 139 } else { 140 };
        let c = cands.iter().find(|x| x.itag == want).unwrap_or(&cands[0]);
        return Ok(make(c, "baru"));
    }
    // probe terbaik dulu, turun ke format berikutnya dari client yang sama
    for c in cands.iter().take(3) {
        if probe_url(&c.url, cl.ua) {
            return Ok(make(c, ""));
        }
        eprintln!("[stream] {} probe failed {} {}", cl.name, c.mime, c.bitrate);
    }
    Err("probe failed".into())
}

/* ---- lapisan 2: jalur lama stagger + probe, VISIONOS last resort ---- */
fn resolve_stream_fresh_inner(
    vid: &str,
    low: bool,
    exclude: &[String],
) -> Result<StreamInfo, String> {
    // visitorData membantu tapi tidak boleh menahan byte pertama: batasi tunggu.
    let mut vd = visitor_data();
    if vd.is_none() {
        std::thread::spawn(|| {
            let _ = fetch_visitor_data();
        });
        let deadline = std::time::Instant::now() + Duration::from_millis(1200);
        while std::time::Instant::now() < deadline {
            if let Some(v) = visitor_data() {
                vd = Some(v);
                break;
            }
            std::thread::sleep(Duration::from_millis(25));
        }
        if vd.is_none() {
            vd = visitor_data();
        }
    }
    let delays = [0u64, 500, 1100, 1900, 3000, 4300];
    let clients: Vec<&'static Client> = old_clients()
        .into_iter()
        .filter(|c| !exclude.iter().any(|x| x == c.name) && c.name != "VISIONOS")
        .collect();
    if clients.is_empty() {
        return Err("stream tidak ditemukan".into());
    }
    let (tx, rx) = mpsc::channel::<Result<StreamInfo, String>>();
    for (i, cl) in clients.iter().enumerate() {
        let cl: &'static Client = *cl;
        let tx = tx.clone();
        let vid = vid.to_string();
        let vd = vd.clone();
        let delay = delays.get(i).copied().unwrap_or(4300);
        std::thread::spawn(move || {
            if delay > 0 {
                std::thread::sleep(Duration::from_millis(delay));
            }
            // vd || _visitorData pada saat client mulai (persis JS)
            let vd = vd.or_else(visitor_data);
            let out = resolve_with_client(cl, &vid, vd, low, false, false, None);
            let _ = tx.send(out);
        });
    }
    drop(tx);
    let mut remaining = clients.len();
    let mut last_err: Option<String> = None;
    for out in rx {
        match out {
            Ok(info) => return Ok(info),
            Err(e) => {
                if e != "aborted" && e != "superseded" {
                    last_err = Some(e);
                }
                remaining -= 1;
                if remaining == 0 {
                    break;
                }
            }
        }
    }
    Err(last_err.unwrap_or_else(|| "stream tidak ditemukan".into()))
}

fn resolve_old_layer(vid: &str, low: bool, exclude: &[String]) -> Result<StreamInfo, String> {
    match resolve_stream_fresh_inner(vid, low, exclude) {
        Ok(out) => Ok(out),
        Err(e) => {
            if exclude.iter().any(|x| x == "VISIONOS") {
                return Err(e);
            }
            // Last resort saja: stream VISIONOS probe OK tapi Chromium di PC
            // Adi menolaknya (code 4). Jangan sampai menang lomba di atas.
            let vd = visitor_data();
            resolve_with_client(find_client("VISIONOS"), vid, vd, low, false, false, None)
        }
    }
}

/* ---- v2.8.0 lapisan stream ---- */
fn resolve_new_layer(
    vid: &str,
    low: bool,
    exclude: &[String],
    hls_box: &HlsBox,
) -> Result<StreamInfo, String> {
    let clients: Vec<&'static Client> = new_clients()
        .into_iter()
        .filter(|c| !exclude.iter().any(|x| x == c.name))
        .collect();
    if clients.is_empty() {
        return Err("jalur baru dikecualikan".into());
    }
    let mut last_err: Option<String> = None;
    for round in 0..2 {
        let vd = visitor_data();
        let mut login = false;
        let (tx, rx) = mpsc::channel::<Result<StreamInfo, String>>();
        for cl in &clients {
            let cl: &'static Client = *cl;
            let tx = tx.clone();
            let vid = vid.to_string();
            let vd = vd.clone();
            let hls_box = hls_box.clone();
            std::thread::spawn(move || {
                let out =
                    resolve_with_client(cl, &vid, vd, low, true, true, Some(hls_box));
                let _ = tx.send(out);
            });
        }
        drop(tx);
        let mut remaining = clients.len();
        let mut round_err: Option<String> = None;
        let mut winner: Option<StreamInfo> = None;
        for out in rx {
            match out {
                Ok(info) => {
                    winner = Some(info);
                    break;
                }
                Err(e) => {
                    if e.starts_with("LOGIN_REQUIRED") {
                        login = true;
                    }
                    round_err = Some(e);
                    remaining -= 1;
                    if remaining == 0 {
                        break;
                    }
                }
            }
        }
        if let Some(info) = winner {
            return Ok(info);
        }
        let e = round_err.unwrap_or_else(|| "jalur baru gagal".into());
        last_err = Some(e.clone());
        if !login || round == 1 {
            return Err(e);
        }
        // visitorData segar sudah dipanen dari respons; bila sama,
        // buang dan panen baru sekali (persis APK v2.8.0).
        if let Some(cur) = visitor_data() {
            if Some(&cur) == vd.as_ref() {
                set_visitor_data(None);
                let _ = fetch_visitor_data();
            }
        }
        if visitor_data().is_none() {
            return Err(e);
        }
    }
    Err(last_err.unwrap_or_else(|| "jalur baru gagal".into()))
}

fn invidious_layer(vid: &str, low: bool) -> Result<StreamInfo, String> {
    let url = format!(
        "https://yt.chocolatemoo53.com/latest_version?id={}&itag={}&local=true",
        http::enc(vid),
        if low { 139 } else { 140 }
    );
    let ua = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 Chrome/124.0 Safari/537.36";
    let (status, _headers, mut reader) = http::get_stream(
        &url,
        &[
            ("User-Agent", ua),
            ("Range", "bytes=0-8191"),
            ("Accept-Encoding", "identity"),
        ],
        8000,
    )?;
    let mut head = Vec::new();
    let _ = reader.by_ref().take(8192).read_to_end(&mut head);
    if (status != 200 && status != 206) || head.len() < 8 || &head[4..8] != b"ftyp" {
        return Err(format!("invidious {}", status));
    }
    Ok(StreamInfo {
        url,
        mime: "audio/mp4".into(),
        bitrate: if low { 48000 } else { 128000 },
        itag: if low { 139 } else { 140 },
        codecs: "mp4a.40.2".into(),
        ua: ua.into(),
        client: "INVIDIOUS".into(),
        layer: "invidious".into(),
        alt_vid: None,
        low,
        t: now_ms(),
    })
}

fn norm(t: &str) -> String {
    // JS: toLowerCase().normalize('NFKD').replace(/[^a-z0-9]+/g,' ').trim()
    let mut out = String::new();
    for ch in t.to_lowercase().chars() {
        let mapped = match ch {
            'à'..='å' => Some('a'),
            'è'..='ë' => Some('e'),
            'ì'..='ï' => Some('i'),
            'ò'..='ö' => Some('o'),
            'ù'..='ü' => Some('u'),
            'ý' | 'ÿ' => Some('y'),
            'ñ' => Some('n'),
            'ç' => Some('c'),
            c if c.is_ascii_alphanumeric() => Some(c),
            _ => None,
        };
        match mapped {
            Some(c) => out.push(c),
            None => {
                if !out.is_empty() && !out.ends_with(' ') {
                    out.push(' ');
                }
            }
        }
    }
    out.trim().to_string()
}

fn item_str(it: &Value, key: &str) -> String {
    match it.get(key) {
        Some(Value::String(s)) => s.clone(),
        Some(v) => {
            if let Some(s) = v.get("simpleText").and_then(|x| x.as_str()) {
                return s.to_string();
            }
            if let Some(runs) = v.get("runs").and_then(|x| x.as_array()) {
                return runs
                    .iter()
                    .filter_map(|r| r.get("text").and_then(|x| x.as_str()))
                    .collect::<Vec<_>>()
                    .join("");
            }
            String::new()
        }
        None => String::new(),
    }
}

fn alt_upload_layer(
    vid: &str,
    low: bool,
    exclude: &[String],
    title: &str,
    artist: &str,
) -> Result<StreamInfo, String> {
    if title.is_empty() {
        return Err("tanpa metadata".into());
    }
    let q = format!("{} {}", title, artist).trim().to_string();
    let items = crate::yt::yt_search_songs(&q);
    let want_t = norm(title);
    let want_a = norm(artist);
    let mut cands: Vec<(String, String, i64)> = Vec::new(); // (videoId, title, score)
    for it in &items {
        let it_vid = item_str(it, "videoId");
        let it_title = item_str(it, "title");
        if it_vid.is_empty() || it_vid == vid || it_title.is_empty() {
            continue;
        }
        let t = norm(&it_title);
        let a_raw = {
            let a = item_str(it, "artist");
            if a.is_empty() {
                item_str(it, "subtitle")
            } else {
                a
            }
        };
        let a = norm(&a_raw);
        let mut score = 0i64;
        if t == want_t {
            score += 4;
        } else if t.contains(&want_t) || want_t.contains(&t) {
            score += 2;
        }
        if !want_a.is_empty() && !a.is_empty() && (a.contains(&want_a) || want_a.contains(&a)) {
            score += 3;
        }
        if score >= 5 {
            cands.push((it_vid, it_title, score));
        }
    }
    cands.sort_by(|a, b| b.2.cmp(&a.2));
    cands.truncate(3);
    let mut last_err: Option<String> = None;
    for (alt_vid, alt_title, _) in &cands {
        match resolve_layered(alt_vid, low, exclude, "", "", false) {
            Ok(mut out) => {
                eprintln!("[stream] unggahan alternatif {} -> {} {}", vid, alt_vid, alt_title);
                out.client = format!("{}|ALT", out.client);
                out.alt_vid = Some(alt_vid.clone());
                return Ok(out);
            }
            Err(e) => last_err = Some(e),
        }
    }
    Err(last_err.unwrap_or_else(|| "unggahan alternatif tidak ada".into()))
}

fn resolve_layered(
    vid: &str,
    low: bool,
    exclude: &[String],
    title: &str,
    artist: &str,
    allow_alt: bool,
) -> Result<StreamInfo, String> {
    let hls_box: HlsBox = Arc::new(Mutex::new(None));
    let mut last_err: Option<String> = None;
    match resolve_new_layer(vid, low, exclude, &hls_box) {
        Ok(out) => return Ok(out),
        Err(e) => {
            eprintln!("[stream] lapisan baru gagal: {}", e);
            last_err = Some(e);
        }
    }
    match resolve_old_layer(vid, low, exclude) {
        Ok(mut out) => {
            // Persis JS: {...out, layer:'lama'} untuk seluruh lapisan lama,
            // termasuk bila yang menang VISIONOS last resort.
            out.layer = "lama".into();
            return Ok(out);
        }
        Err(e) => {
            eprintln!("[stream] lapisan lama gagal: {}", e);
            last_err = Some(e);
        }
    }
    let hls_url = hls_box.lock().unwrap().clone();
    if let Some(hls_url) = hls_url {
        if !exclude.iter().any(|x| x == "HLS") {
            return Ok(StreamInfo {
                url: hls_url,
                mime: "application/x-mpegURL".into(),
                bitrate: 0,
                itag: 0,
                codecs: String::new(),
                ua: new_clients()[0].ua.to_string(),
                client: "HLS".into(),
                layer: "hls".into(),
                alt_vid: None,
                low,
                t: now_ms(),
            });
        }
    }
    if !exclude.iter().any(|x| x == "INVIDIOUS") {
        match invidious_layer(vid, low) {
            Ok(out) => return Ok(out),
            Err(e) => {
                eprintln!("[stream] invidious gagal: {}", e);
                last_err = Some(e);
            }
        }
    }
    if allow_alt {
        match alt_upload_layer(vid, low, exclude, title, artist) {
            Ok(out) => return Ok(out),
            Err(e) => {
                eprintln!("[stream] unggahan alternatif gagal: {}", e);
                last_err = Some(e);
            }
        }
    }
    Err(last_err.unwrap_or_else(|| "stream tidak ditemukan".into()))
}

/* ---- cache 30m LRU 120 + dedupe inflight ---- */
struct Cache {
    map: HashMap<String, StreamInfo>,
    order: VecDeque<String>,
}
fn cache() -> &'static Mutex<Cache> {
    static C: OnceLock<Mutex<Cache>> = OnceLock::new();
    C.get_or_init(|| {
        Mutex::new(Cache {
            map: HashMap::new(),
            order: VecDeque::new(),
        })
    })
}
type Inflight = Arc<(Mutex<Option<Result<StreamInfo, String>>>, Condvar)>;
fn inflight() -> &'static Mutex<HashMap<String, Inflight>> {
    static I: OnceLock<Mutex<HashMap<String, Inflight>>> = OnceLock::new();
    I.get_or_init(|| Mutex::new(HashMap::new()))
}

fn stream_key(vid: &str, low: bool) -> String {
    format!("{}{}", vid, if low { "|low" } else { "|hi" })
}
fn full_key(vid: &str, low: bool, exclude: &[String]) -> String {
    if exclude.is_empty() {
        stream_key(vid, low)
    } else {
        let mut sorted = exclude.to_vec();
        sorted.sort();
        format!("{}|x:{}", stream_key(vid, low), sorted.join(","))
    }
}
fn norm_exclude(exclude: &[String]) -> Vec<String> {
    exclude
        .iter()
        .map(|v| v.trim().to_uppercase())
        .filter(|v| !v.is_empty())
        .collect()
}

fn cache_get_touch(key: &str) -> Option<StreamInfo> {
    let mut c = cache().lock().unwrap();
    let hit = c.map.get(key)?.clone();
    if now_ms().saturating_sub(hit.t) < 30 * 60 * 1000 {
        c.order.retain(|k| k != key);
        c.order.push_back(key.to_string());
        Some(hit)
    } else {
        None
    }
}
fn cache_has(key: &str) -> bool {
    cache().lock().unwrap().map.contains_key(key)
}
fn cache_put(key: &str, info: &StreamInfo) {
    let mut c = cache().lock().unwrap();
    c.map.insert(key.to_string(), info.clone());
    c.order.retain(|k| k != key);
    c.order.push_back(key.to_string());
    while c.map.len() > 120 {
        match c.order.pop_front() {
            Some(old) => {
                c.map.remove(&old);
            }
            None => break,
        }
    }
}
fn cache_delete(key: &str) {
    let mut c = cache().lock().unwrap();
    c.map.remove(key);
    c.order.retain(|k| k != key);
}

/// Resolve stream (cache + dedupe inflight di dalam, persis resolveStream JS).
pub fn resolve(
    vid: &str,
    low: bool,
    exclude: &[String],
    title: &str,
    artist: &str,
) -> Result<StreamInfo, String> {
    let exclude = norm_exclude(exclude);
    let key = full_key(vid, low, &exclude);
    if let Some(hit) = cache_get_touch(&key) {
        return Ok(hit);
    }
    let (slot, leader) = {
        let mut map = inflight().lock().unwrap();
        match map.get(&key) {
            Some(existing) => (existing.clone(), false),
            None => {
                let slot: Inflight = Arc::new((Mutex::new(None), Condvar::new()));
                map.insert(key.clone(), slot.clone());
                (slot, true)
            }
        }
    };
    if !leader {
        let (lock, cvar) = &*slot;
        let mut guard = lock.lock().unwrap();
        while guard.is_none() {
            guard = cvar.wait(guard).unwrap();
        }
        return guard.clone().unwrap();
    }
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        resolve_layered(vid, low, &exclude, title, artist, true)
    }))
    .unwrap_or_else(|_| Err("stream tidak ditemukan".into()));
    if let Ok(info) = &result {
        cache_put(&key, info);
    }
    {
        let (lock, cvar) = &*slot;
        *lock.lock().unwrap() = Some(result.clone());
        cvar.notify_all();
    }
    inflight().lock().unwrap().remove(&key);
    result
}

/// Buang entri cache untuk kombinasi vid/low/exclude ini (dipakai proxy
/// saat upstream 403/404/410/5xx sebelum re-resolve, dan prefetch).
pub fn invalidate(vid: &str, low: bool, exclude: &[String]) {
    let exclude = norm_exclude(exclude);
    cache_delete(&full_key(vid, low, &exclude));
}

/* ---- /api/prefetch/:vid ---- */
pub fn handle_prefetch(
    vid: &str,
    low: bool,
    title: &str,
    artist: &str,
) -> (u16, Value) {
    let was_cached = cache_has(&stream_key(vid, low));
    let s = match resolve(vid, low, &[], title, artist) {
        Ok(s) => s,
        Err(e) => return (502, json!({"ok": false, "error": e})),
    };
    // Hangatkan CDN dengan 64KB pertama (init fMP4 + segmen awal)
    // agar play/skip mulai seketika tanpa menunggu chunk pertama utuh.
    let warm: String;
    match http::get_stream(
        &s.url,
        &[("User-Agent", s.ua.as_str()), ("Range", "bytes=0-65535")],
        6000,
    ) {
        Ok((status, _headers, mut reader)) => {
            let mut buf = Vec::new();
            let _ = reader.by_ref().take(65536).read_to_end(&mut buf);
            if status == 403 || status == 404 || status == 410 {
                invalidate(vid, low, &[]);
                return match resolve(vid, low, &[], title, artist) {
                    Ok(s2) => (
                        200,
                        json!({"ok": true, "client": s2.client, "mime": s2.mime,
                               "bitrate": s2.bitrate, "low": low, "cached": false,
                               "warm": "re-resolved"}),
                    ),
                    Err(e) => (502, json!({"ok": false, "error": e})),
                };
            }
            warm = status.to_string();
        }
        Err(e) => warm = format!("error:{}", e),
    }
    (
        200,
        json!({"ok": true, "client": s.client, "mime": s.mime,
               "bitrate": s.bitrate, "low": low, "cached": was_cached,
               "warm": warm}),
    )
}

/* ---- /api/stream-debug/:vid ---- */
pub fn handle_debug(
    vid: &str,
    low: bool,
    exclude: &[String],
    title: &str,
    artist: &str,
) -> (u16, Value) {
    match resolve(vid, low, exclude, title, artist) {
        Ok(s) => (
            200,
            json!({"ok": true, "client": s.client, "layer": s.layer,
                   "altVid": s.alt_vid, "mime": s.mime, "bitrate": s.bitrate,
                   "itag": s.itag, "codecs": s.codecs, "low": s.low,
                   "ageMs": now_ms().saturating_sub(s.t) as u64,
                   "version": VERSION}),
        ),
        Err(e) => (502, json!({"ok": false, "error": e})),
    }
}
