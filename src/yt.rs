// AdiPlay metadata backend: port of rich-music-desktop/server.js lines 46-1074
// (InnerTube WEB_REMIX hl=id gl=ID). JSON response shapes match server.js
// exactly: fields that are `undefined` in JS are omitted, `null` stays null.
use crate::http::{enc, get, post_json};
use serde_json::{json, Map, Value};
use std::collections::{HashMap, HashSet};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const YTM: &str = "https://music.youtube.com/youtubei/v1";
const UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/124.0 Safari/537.36";
const JSON_CT: &str = "application/json; charset=utf-8";

fn context() -> Value {
    json!({"client": {
        "clientName": "WEB_REMIX",
        "clientVersion": "1.20240101.00.00",
        "hl": "id",
        "gl": "ID",
    }})
}

/* ---------------- small JS-semantics helpers ---------------- */
fn truthy(v: Option<&Value>) -> bool {
    match v {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(Value::Number(n)) => n.as_f64().map(|f| f != 0.0 && !f.is_nan()).unwrap_or(false),
        Some(Value::String(s)) => !s.is_empty(),
        Some(_) => true,
    }
}
fn s_of<'a>(v: Option<&'a Value>) -> Option<&'a str> {
    v.and_then(|x| x.as_str())
}
fn js_string(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Bool(b) => b.to_string(),
        Value::Number(n) => num_str(n.as_f64().unwrap_or(0.0)),
        Value::Null => "null".into(),
        Value::Array(a) => a
            .iter()
            .map(|x| if x.is_null() { String::new() } else { js_string(x) })
            .collect::<Vec<_>>()
            .join(","),
        Value::Object(_) => "[object Object]".into(),
    }
}
fn num_str(f: f64) -> String {
    if f == f.trunc() && f.abs() < 1e15 {
        format!("{}", f as i64)
    } else {
        format!("{}", f)
    }
}
fn num_value(f: f64) -> Value {
    if f == f.trunc() && f.abs() < 9.007_199_254_740_992e15 {
        json!(f as i64)
    } else {
        serde_json::Number::from_f64(f).map(Value::Number).unwrap_or(json!(0))
    }
}
/// Number(x) || 0
fn js_number(v: Option<&Value>) -> f64 {
    let f = match v {
        Some(Value::Number(n)) => n.as_f64().unwrap_or(f64::NAN),
        Some(Value::String(s)) => {
            let t = s.trim();
            if t.is_empty() { 0.0 } else { t.parse::<f64>().unwrap_or(f64::NAN) }
        }
        Some(Value::Bool(b)) => if *b { 1.0 } else { 0.0 },
        Some(Value::Null) => 0.0,
        _ => f64::NAN,
    };
    if f.is_nan() { 0.0 } else { f }
}
fn insert_str(m: &mut Map<String, Value>, k: &str, v: Option<&str>) {
    if let Some(s) = v {
        m.insert(k.to_string(), Value::String(s.to_string()));
    }
}

/* ---------------- caches (Mutex + HashMap, oldest-first eviction) ---------------- */
struct Entry<V> {
    t: Instant,
    ttl: Duration,
    seq: u64,
    v: V,
}
struct Cache<V> {
    map: HashMap<String, Entry<V>>,
    seq: u64,
}
impl<V: Clone> Cache<V> {
    fn new() -> Self {
        Cache { map: HashMap::new(), seq: 0 }
    }
    fn fresh(&self, key: &str) -> Option<V> {
        self.map.get(key).and_then(|e| {
            if e.t.elapsed() < e.ttl { Some(e.v.clone()) } else { None }
        })
    }
    fn any(&self, key: &str) -> Option<V> {
        self.map.get(key).map(|e| e.v.clone())
    }
    fn put(&mut self, key: &str, v: V, ttl: Duration, cap: usize) {
        self.seq += 1;
        let seq = self.seq;
        self.map.insert(key.to_string(), Entry { t: Instant::now(), ttl, seq, v });
        while self.map.len() > cap {
            let oldest = self.map.iter().min_by_key(|(_, e)| e.seq).map(|(k, _)| k.clone());
            match oldest {
                Some(k) => { self.map.remove(&k); }
                None => break,
            }
        }
    }
    fn touch(&mut self, key: &str) {
        self.seq += 1;
        let seq = self.seq;
        if let Some(e) = self.map.get_mut(key) {
            e.seq = seq;
        }
    }
}

fn main_cache() -> &'static Mutex<Cache<Value>> {
    static C: OnceLock<Mutex<Cache<Value>>> = OnceLock::new();
    C.get_or_init(|| Mutex::new(Cache::new()))
}
fn resp_cache() -> &'static Mutex<Cache<Value>> {
    static C: OnceLock<Mutex<Cache<Value>>> = OnceLock::new();
    C.get_or_init(|| Mutex::new(Cache::new()))
}
fn lyrics_cache() -> &'static Mutex<Cache<Value>> {
    static C: OnceLock<Mutex<Cache<Value>>> = OnceLock::new();
    C.get_or_init(|| Mutex::new(Cache::new()))
}
fn thumb_cache() -> &'static Mutex<Cache<(String, Vec<u8>)>> {
    static C: OnceLock<Mutex<Cache<(String, Vec<u8>)>>> = OnceLock::new();
    C.get_or_init(|| Mutex::new(Cache::new()))
}

/// server.js cached(): TTL hit, stale value beats an error, cap 200.
/// (In-flight dedupe is not reproduced; concurrent misses may both fetch.)
fn cached<F>(key: &str, ttl_ms: u64, f: F) -> Result<Value, String>
where
    F: FnOnce() -> Result<Value, String>,
{
    if let Some(v) = main_cache().lock().unwrap().fresh(key) {
        return Ok(v);
    }
    match f() {
        Ok(v) => {
            main_cache().lock().unwrap().put(key, v.clone(), Duration::from_millis(ttl_ms), 200);
            Ok(v)
        }
        Err(e) => match main_cache().lock().unwrap().any(key) {
            Some(stale) => Ok(stale),
            None => Err(e),
        },
    }
}

/* ---------------- InnerTube call with retry (server.js yt()) ---------------- */
fn yt(endpoint: &str, body: Value) -> Result<Value, String> {
    let mut full = Map::new();
    full.insert("context".into(), context());
    if let Value::Object(m) = body {
        for (k, v) in m {
            full.insert(k, v);
        }
    }
    let full = Value::Object(full);
    let url = format!("{}/{}?prettyPrint=false", YTM, endpoint);
    let headers: [(&str, &str); 4] = [
        ("Content-Type", "application/json"),
        ("Origin", "https://music.youtube.com"),
        ("Referer", "https://music.youtube.com/"),
        ("User-Agent", UA),
    ];
    let mut last_err = String::new();
    for attempt in 0..3u64 {
        match post_json(&url, &headers, &full, 9000) {
            Ok(r) if r.ok() => match r.json() {
                Ok(v) => return Ok(v),
                Err(e) => last_err = e,
            },
            Ok(r) => {
                last_err = format!("YTM {} -> {}", endpoint, r.status);
                if r.status != 429 && r.status < 500 {
                    return Err(last_err); // 4xx: no retry
                }
            }
            Err(e) => last_err = e,
        }
        if attempt < 2 {
            let jitter = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| (d.subsec_nanos() % 200) as u64)
                .unwrap_or(0);
            std::thread::sleep(Duration::from_millis(300 * (attempt + 1) + jitter));
        }
    }
    Err(last_err)
}

/* ---------------- deep helpers ---------------- */
fn find_all<'a>(obj: &'a Value, key: &str, out: &mut Vec<&'a Value>) {
    match obj {
        Value::Array(a) => {
            for v in a {
                find_all(v, key, out);
            }
        }
        Value::Object(m) => {
            for (k, v) in m {
                if k == key {
                    out.push(v);
                }
                find_all(v, key, out);
            }
        }
        _ => {}
    }
}
fn find_first<'a>(obj: &'a Value, key: &str) -> Option<&'a Value> {
    let mut out = Vec::new();
    find_all(obj, key, &mut out);
    out.into_iter().next()
}
fn all_of<'a>(obj: &'a Value, key: &str) -> Vec<&'a Value> {
    let mut out = Vec::new();
    find_all(obj, key, &mut out);
    out
}

fn text(o: Option<&Value>) -> String {
    if let Some(runs) = o.and_then(|v| v.get("runs")).and_then(|r| r.as_array()) {
        return runs.iter().map(|r| s_of(r.get("text")).unwrap_or("")).collect();
    }
    s_of(o.and_then(|v| v.get("simpleText"))).unwrap_or("").to_string()
}

fn normalize_duration(s: &str) -> String {
    let t = s.trim();
    // ^\d{1,2}(\.\d{2}){1,2}$
    let parts: Vec<&str> = t.split('.').collect();
    let ok = (parts.len() == 2 || parts.len() == 3)
        && !parts[0].is_empty()
        && parts[0].len() <= 2
        && parts[0].bytes().all(|b| b.is_ascii_digit())
        && parts[1..].iter().all(|p| p.len() == 2 && p.bytes().all(|b| b.is_ascii_digit()));
    if ok {
        t.replace('.', ":")
    } else {
        t.to_string()
    }
}

fn runs_info(o: Option<&Value>) -> Vec<Value> {
    let mut out = Vec::new();
    if let Some(runs) = o.and_then(|v| v.get("runs")).and_then(|r| r.as_array()) {
        for r in runs {
            if let Some(be) = r.get("navigationEndpoint").and_then(|n| n.get("browseEndpoint")) {
                let mut m = Map::new();
                insert_str(&mut m, "name", s_of(r.get("text")));
                insert_str(&mut m, "browseId", s_of(be.get("browseId")));
                out.push(Value::Object(m));
            }
        }
    }
    out
}

fn upscale(url: &str) -> String {
    if url.contains("googleusercontent.com") {
        // replace /=w\d+-h\d+.*$/ with =w544-h544-l90-rj
        let b = url.as_bytes();
        let mut i = 0;
        while i + 1 < b.len() {
            if b[i] == b'=' && b[i + 1] == b'w' {
                let mut j = i + 2;
                while j < b.len() && b[j].is_ascii_digit() { j += 1; }
                if j > i + 2 && j + 1 < b.len() && b[j] == b'-' && b[j + 1] == b'h' {
                    let mut k = j + 2;
                    while k < b.len() && b[k].is_ascii_digit() { k += 1; }
                    if k > j + 2 {
                        return format!("{}=w544-h544-l90-rj", &url[..i]);
                    }
                }
            }
            i += 1;
        }
    }
    url.to_string()
}

fn thumbs(o: Option<&Value>) -> Option<String> {
    let o = o?;
    let mut best: Option<(&str, f64)> = None;
    for t in all_of(o, "thumbnails") {
        if let Some(arr) = t.as_array() {
            for x in arr {
                if let Some(url) = s_of(x.get("url")).filter(|u| !u.is_empty()) {
                    let w = js_number(x.get("width"));
                    if best.map(|(_, bw)| w >= bw).unwrap_or(true) {
                        best = Some((url, w));
                    }
                }
            }
        }
    }
    best.map(|(u, _)| upscale(u))
}

fn endpoint_info(nav: Option<&Value>) -> Map<String, Value> {
    let mut m = Map::new();
    let nav = match nav {
        Some(v) if v.is_object() => v,
        _ => return m,
    };
    if let Some(we) = nav.get("watchEndpoint").filter(|v| truthy(Some(v))) {
        insert_str(&mut m, "videoId", s_of(we.get("videoId")));
        insert_str(&mut m, "playlistId", s_of(we.get("playlistId")));
        return m;
    }
    if let Some(wpe) = nav.get("watchPlaylistEndpoint").filter(|v| truthy(Some(v))) {
        insert_str(&mut m, "playlistId", s_of(wpe.get("playlistId")));
        m.insert("watchPlaylist".into(), json!(true));
        return m;
    }
    if let Some(be) = nav.get("browseEndpoint").filter(|v| truthy(Some(v))) {
        let id = s_of(be.get("browseId")).unwrap_or("");
        let ty = if id.starts_with("MPRE") {
            "album"
        } else if id.starts_with("UC") || id.starts_with("MPLA") {
            "artist"
        } else if id.starts_with("VL") || id.starts_with("PL") || id.starts_with("RDCLAK") {
            "playlist"
        } else {
            "browse"
        };
        insert_str(&mut m, "browseId", s_of(be.get("browseId")));
        m.insert("browseType".into(), json!(ty));
    }
    m
}

/* ---------------- item parsers ---------------- */
fn parse_two_row(r: &Value) -> Value {
    let mut info = endpoint_info(r.get("navigationEndpoint"));
    if !info.contains_key("browseId") {
        if let Some(runs) = r.get("title").and_then(|t| t.get("runs")).and_then(|x| x.as_array()) {
            let tnav = runs.first().and_then(|x| x.get("navigationEndpoint"));
            let extra = endpoint_info(tnav);
            if extra.contains_key("browseId") {
                for (k, v) in extra {
                    info.insert(k, v);
                }
            }
        }
    }
    let browse_type = s_of(info.get("browseType")).unwrap_or("");
    let mut ty = if matches!(browse_type, "album" | "playlist" | "artist") {
        browse_type.to_string()
    } else if info.contains_key("videoId") {
        "song".into()
    } else if info.contains_key("playlistId") || info.contains_key("watchPlaylist") {
        "playlist".into()
    } else {
        "song".into()
    };
    if r.get("thumbnailRenderer").map(|v| truthy(Some(v))).unwrap_or(false) {
        if let Some(mtr) = find_first(r, "musicThumbnailRenderer") {
            if s_of(mtr.get("thumbnailCrop")) == Some("MUSIC_THUMBNAIL_CROP_CIRCLE") {
                ty = "artist".into();
            }
        }
    }
    let mut m = Map::new();
    m.insert("type".into(), json!(ty));
    m.insert("title".into(), json!(text(r.get("title"))));
    m.insert("subtitle".into(), json!(text(r.get("subtitle"))));
    m.insert("thumbnail".into(), thumbs(r.get("thumbnailRenderer")).map(Value::String).unwrap_or(Value::Null));
    m.insert("artists".into(), Value::Array(runs_info(r.get("subtitle"))));
    for (k, v) in info {
        m.insert(k, v);
    }
    Value::Object(m)
}

fn parse_list_item(r: &Value) -> Value {
    let cols: Vec<Option<&Value>> = r
        .get("flexColumns")
        .and_then(|c| c.as_array())
        .map(|arr| {
            arr.iter()
                .map(|c| c.get("musicResponsiveListItemFlexColumnRenderer").and_then(|x| x.get("text")))
                .collect()
        })
        .unwrap_or_default();
    let title = cols.first().copied().flatten().map(|c| text(Some(c))).unwrap_or_default();
    let subtitle = cols
        .iter()
        .skip(1)
        .map(|c| text(*c))
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(" • ");
    let mut video_id: Option<String> = s_of(
        r.get("playlistItemData").and_then(|p| p.get("videoId")),
    )
    .map(|s| s.to_string());
    if video_id.is_none() {
        if let Some(runs) = cols.first().copied().flatten().and_then(|c| c.get("runs")).and_then(|x| x.as_array()) {
            let we = runs
                .first()
                .and_then(|x| x.get("navigationEndpoint"))
                .and_then(|n| n.get("watchEndpoint"));
            video_id = s_of(we.and_then(|w| w.get("videoId"))).map(|s| s.to_string());
        }
    }
    if video_id.is_none() {
        if let Some(overlay) = r.get("overlay") {
            if let Some(we) = find_first(overlay, "watchEndpoint") {
                video_id = s_of(we.get("videoId")).map(|s| s.to_string());
            }
        }
    }
    let nav_info = endpoint_info(r.get("navigationEndpoint"));
    let mut artists: Vec<Value> = Vec::new();
    let mut albums: Vec<Value> = Vec::new();
    for c in cols.iter().skip(1) {
        for e in runs_info(*c) {
            if s_of(e.get("browseId")).map(|b| b.starts_with("MPRE")).unwrap_or(false) {
                albums.push(e);
            } else {
                artists.push(e);
            }
        }
    }
    let ty = if video_id.is_some() {
        "song".to_string()
    } else {
        s_of(nav_info.get("browseType")).unwrap_or("song").to_string()
    };
    let mut m = Map::new();
    m.insert("type".into(), json!(ty));
    m.insert("title".into(), json!(title));
    m.insert("subtitle".into(), json!(subtitle));
    m.insert("videoId".into(), video_id.map(Value::String).unwrap_or(Value::Null));
    m.insert("thumbnail".into(), thumbs(r.get("thumbnail")).map(Value::String).unwrap_or(Value::Null));
    m.insert("artists".into(), Value::Array(artists));
    m.insert("album".into(), albums.into_iter().next().unwrap_or(Value::Null));
    for (k, v) in nav_info {
        m.insert(k, v);
    }
    if let Some(fixed) = find_first(r, "musicResponsiveListItemFixedColumnRenderer") {
        m.insert("duration".into(), json!(normalize_duration(&text(fixed.get("text")))));
    }
    Value::Object(m)
}

fn has_title(v: &Value) -> bool {
    s_of(v.get("title")).map(|t| !t.is_empty()).unwrap_or(false)
}

fn parse_sections(contents: Option<&Vec<Value>>) -> Vec<Value> {
    let mut sections = Vec::new();
    for s in contents.map(|c| c.as_slice()).unwrap_or(&[]) {
        if let Some(car) = s.get("musicCarouselShelfRenderer") {
            let header = car.get("header").and_then(|h| find_first(h, "title"));
            let items: Vec<Value> = car
                .get("contents")
                .and_then(|c| c.as_array())
                .map(|arr| {
                    arr.iter()
                        .filter_map(|c| {
                            if let Some(x) = c.get("musicTwoRowItemRenderer") {
                                Some(parse_two_row(x))
                            } else if let Some(x) = c.get("musicResponsiveListItemRenderer") {
                                Some(parse_list_item(x))
                            } else {
                                None
                            }
                        })
                        .filter(has_title)
                        .collect()
                })
                .unwrap_or_default();
            if !items.is_empty() {
                sections.push(json!({"title": text(header), "items": items}));
            }
        } else if let Some(shelf) = s.get("musicShelfRenderer") {
            let items: Vec<Value> = shelf
                .get("contents")
                .and_then(|c| c.as_array())
                .map(|arr| {
                    arr.iter()
                        .filter_map(|c| c.get("musicResponsiveListItemRenderer").map(parse_list_item))
                        .filter(has_title)
                        .collect()
                })
                .unwrap_or_default();
            if !items.is_empty() {
                sections.push(json!({"title": text(shelf.get("title")), "items": items, "list": true}));
            }
        }
    }
    sections
}

/* ---------------- continuation helpers ---------------- */
fn continuation_command_token(item: Option<&Value>) -> Option<String> {
    s_of(
        item.and_then(|i| i.get("continuationEndpoint"))
            .and_then(|e| e.get("continuationCommand"))
            .and_then(|c| c.get("token")),
    )
    .filter(|t| !t.is_empty())
    .map(|s| s.to_string())
}
fn continuation_token(d: &Value) -> Option<String> {
    if let Some(sl) = find_first(d, "sectionListRenderer") {
        if let Some(contents) = sl.get("contents").and_then(|c| c.as_array()) {
            for item in contents {
                if let Some(t) = continuation_command_token(item.get("continuationItemRenderer")) {
                    return Some(t);
                }
            }
        }
    }
    for item in all_of(d, "continuationItemRenderer") {
        if let Some(t) = continuation_command_token(Some(item)) {
            return Some(t);
        }
    }
    if let Some(legacy) = find_first(d, "nextContinuationData") {
        if let Some(t) = s_of(legacy.get("continuation")).filter(|t| !t.is_empty()) {
            return Some(t.to_string());
        }
    }
    None
}
fn continuation_contents(d: &Value) -> Vec<Value> {
    if let Some(append) = find_first(d, "appendContinuationItemsAction") {
        if let Some(items) = append.get("continuationItems").and_then(|c| c.as_array()) {
            return items.clone();
        }
    }
    if let Some(legacy) = find_first(d, "sectionListContinuation") {
        if let Some(contents) = legacy.get("contents").and_then(|c| c.as_array()) {
            return contents.clone();
        }
    }
    if let Some(any) = find_first(d, "continuationItems").and_then(|c| c.as_array()) {
        return any.clone();
    }
    Vec::new()
}

/* ---------------- title cleaning (manual regex equivalents) ---------------- */
fn lower_chars(s: &str) -> Vec<char> {
    s.chars().flat_map(|c| c.to_lowercase()).collect()
}
fn starts_word(chars: &[char], pos: usize, word: &str) -> bool {
    let w: Vec<char> = word.chars().collect();
    pos + w.len() <= chars.len() && chars[pos..pos + w.len()] == w[..]
}
fn skip_ws(chars: &[char], mut pos: usize) -> usize {
    while pos < chars.len() && chars[pos].is_whitespace() {
        pos += 1;
    }
    pos
}

/// Token sequence matcher for the displayTitle bracket patterns, e.g.
/// [\s*official\s*(hd\s*)?(4k\s*)?(music\s*)?(lyrics?\s*)?(audio|video|visualizer|mv)]
/// Tokens are tried present-first with backtracking, like the regex.
enum Tok {
    Req(&'static str),
    Opt(&'static str),
    OptLyric,
    ReqAlt(&'static [&'static str]),
}
fn match_toks(chars: &[char], pos: usize, toks: &[Tok]) -> Option<usize> {
    if toks.is_empty() {
        return Some(pos);
    }
    match &toks[0] {
        Tok::Req(w) => {
            if starts_word(chars, pos, w) {
                match_toks(chars, skip_ws(chars, pos + w.chars().count()), &toks[1..])
            } else {
                None
            }
        }
        Tok::Opt(w) => {
            if starts_word(chars, pos, w) {
                if let Some(e) = match_toks(chars, skip_ws(chars, pos + w.chars().count()), &toks[1..]) {
                    return Some(e);
                }
            }
            match_toks(chars, pos, &toks[1..])
        }
        Tok::OptLyric => {
            if starts_word(chars, pos, "lyric") {
                // lyric(s)?\s* : try with s, then without, then absent
                for extra in [1usize, 0] {
                    let p = pos + 5 + extra;
                    if extra == 1 && !(p <= chars.len() && chars.get(pos + 5) == Some(&'s')) {
                        continue;
                    }
                    if let Some(e) = match_toks(chars, skip_ws(chars, p), &toks[1..]) {
                        return Some(e);
                    }
                }
            }
            match_toks(chars, pos, &toks[1..])
        }
        Tok::ReqAlt(alts) => {
            for w in *alts {
                if starts_word(chars, pos, w) {
                    if let Some(e) = match_toks(chars, pos + w.chars().count(), &toks[1..]) {
                        return Some(e);
                    }
                }
            }
            None
        }
    }
}

/// Scan `s`; when a '(' or '[' at position i satisfies `matcher`
/// (called with lowercased chars + bracket index, returns end index just past
/// the closing bracket), drop that span. `eat_leading_ws` also drops the
/// whitespace run before the bracket (the \s* in displayTitle patterns).
fn strip_brackets<F>(s: &str, eat_leading_ws: bool, matcher: F) -> String
where
    F: Fn(&[char], usize) -> Option<usize>,
{
    let orig: Vec<char> = s.chars().collect();
    let lower = lower_chars(s);
    // lowercasing can change char count for exotic chars; only trust the
    // parallel scan when lengths agree (titles are effectively always fine).
    if lower.len() != orig.len() {
        return s.to_string();
    }
    let mut out: Vec<char> = Vec::new();
    let mut i = 0;
    while i < orig.len() {
        if orig[i] == '(' || orig[i] == '[' {
            if let Some(end) = matcher(&lower, i) {
                if eat_leading_ws {
                    while out.last().map(|c| c.is_whitespace()).unwrap_or(false) {
                        out.pop();
                    }
                }
                i = end;
                continue;
            }
        }
        out.push(orig[i]);
        i += 1;
    }
    out.into_iter().collect()
}

/// [^\)\]]*[\)\]] starting at pos -> index just past the closing bracket.
fn close_any(chars: &[char], mut pos: usize) -> Option<usize> {
    while pos < chars.len() {
        if chars[pos] == ')' || chars[pos] == ']' {
            return Some(pos + 1);
        }
        pos += 1;
    }
    None
}

fn display_av_matcher(require_official: bool) -> impl Fn(&[char], usize) -> Option<usize> {
    move |chars: &[char], bracket: usize| {
        let pos = skip_ws(chars, bracket + 1);
        let toks: &[Tok] = if require_official {
            &[
                Tok::Req("official"),
                Tok::Opt("hd"),
                Tok::Opt("4k"),
                Tok::Opt("music"),
                Tok::OptLyric,
                Tok::ReqAlt(&["audio", "video", "visualizer", "mv"]),
            ]
        } else {
            &[
                Tok::Opt("official"),
                Tok::Opt("hd"),
                Tok::Opt("music"),
                Tok::OptLyric,
                Tok::ReqAlt(&["audio", "video", "visualizer", "mv"]),
            ]
        };
        let end = match_toks(chars, pos, toks)?;
        close_any(chars, end)
    }
}

fn quality_matcher(allow_official: bool, eight_d_space_only: bool) -> impl Fn(&[char], usize) -> Option<usize> {
    move |chars: &[char], bracket: usize| {
        let mut pos = skip_ws(chars, bracket + 1);
        if allow_official && starts_word(chars, pos, "official") {
            // (official\s*)? with backtracking: try with, fall through without
            let after = skip_ws(chars, pos + 8);
            if let Some(e) = quality_alt(chars, after, eight_d_space_only) {
                return Some(e);
            }
        }
        if allow_official {
            // official absent: pos unchanged
        } else {
            pos = skip_ws(chars, bracket + 1);
        }
        quality_alt(chars, pos, eight_d_space_only)
    }
}
fn quality_alt(chars: &[char], pos: usize, eight_d_space_only: bool) -> Option<usize> {
    // (4k|hd|hq|8d(\s*audio)?|1080p|720p)\s*[\)\]]
    for w in ["4k", "hd", "hq", "1080p", "720p"] {
        if starts_word(chars, pos, w) {
            let p = skip_ws(chars, pos + w.len());
            if p < chars.len() && (chars[p] == ')' || chars[p] == ']') {
                return Some(p + 1);
            }
        }
    }
    if starts_word(chars, pos, "8d") {
        // try 8d + audio first, then bare 8d
        let after = pos + 2;
        let audio_at = if eight_d_space_only {
            // cleanTitle: 8d( audio)? — exactly one space
            if chars.get(after) == Some(&' ') && starts_word(chars, after + 1, "audio") {
                Some(after + 6)
            } else {
                None
            }
        } else {
            // displayTitle: 8d(\s*audio)?
            let p = skip_ws(chars, after);
            if starts_word(chars, p, "audio") { Some(p + 5) } else { None }
        };
        for cand in [audio_at, Some(after)] {
            if let Some(c) = cand {
                let p = skip_ws(chars, c);
                if p < chars.len() && (chars[p] == ')' || chars[p] == ']') {
                    return Some(p + 1);
                }
            }
        }
    }
    None
}

/// \s*-\s*(official|lyrics?|audio|video|visualizer|topic).*$  (truncate)
fn strip_dash_tail(s: &str) -> String {
    let orig: Vec<char> = s.chars().collect();
    let lower = lower_chars(s);
    if lower.len() != orig.len() {
        return s.to_string();
    }
    for i in 0..orig.len() {
        if orig[i] != '-' {
            continue;
        }
        let pos = skip_ws(&lower, i + 1);
        let hit = ["official", "lyrics", "lyric", "audio", "video", "visualizer", "topic"]
            .iter()
            .any(|w| starts_word(&lower, pos, w));
        if hit {
            let mut end = i;
            while end > 0 && orig[end - 1].is_whitespace() {
                end -= 1;
            }
            return orig[..end].iter().collect();
        }
    }
    s.to_string()
}

fn collapse_ws(s: &str, min_run: usize) -> String {
    // replace(/\s{min_run,}/g, ' '); shorter runs pass through unchanged
    let mut out = String::new();
    let mut run: Vec<char> = Vec::new();
    for c in s.chars() {
        if c.is_whitespace() {
            run.push(c);
        } else {
            if run.len() >= min_run {
                out.push(' ');
            } else {
                out.extend(run.iter());
            }
            run.clear();
            out.push(c);
        }
    }
    if run.len() >= min_run {
        out.push(' ');
    } else {
        out.extend(run.iter());
    }
    out
}

pub fn display_title(t: &str) -> String {
    let raw = t.trim();
    if raw.is_empty() {
        return String::new();
    }
    let s = strip_brackets(raw, true, display_av_matcher(true));
    let s = strip_brackets(&s, true, display_av_matcher(false));
    let s = strip_brackets(&s, true, quality_matcher(true, false));
    let s = strip_dash_tail(&s);
    let cleaned = collapse_ws(&s, 2).trim().to_string();
    if cleaned.is_empty() {
        raw.to_string()
    } else {
        cleaned
    }
}

fn clean_paren_matcher(alts: &'static [&'static str], open: char, close: char) -> impl Fn(&[char], usize) -> Option<usize> {
    move |chars: &[char], bracket: usize| {
        if chars[bracket] != open {
            return None;
        }
        let pos = bracket + 1;
        if !alts.iter().any(|w| starts_word(chars, pos, w)) {
            return None;
        }
        // [^close]*close
        let mut p = pos;
        while p < chars.len() {
            if chars[p] == close {
                return Some(p + 1);
            }
            p += 1;
        }
        None
    }
}

fn clean_title(t: &str) -> String {
    // \((feat|ft|with|prod)[^)]*\) and \[...\]
    let s = strip_brackets(t, false, clean_paren_matcher(&["feat", "ft", "with", "prod"], '(', ')'));
    let s = strip_brackets(&s, false, clean_paren_matcher(&["feat", "ft", "with", "prod"], '[', ']'));
    // \((official|lyric|audio|video|visualizer|music video|mv|hd|4k|remaster|live|acoustic|explicit|clean)[^)]*\)
    // (lyrics/remastered variants are covered by the lyric/remaster prefixes,
    //  since [^)]* consumes the rest either way)
    let s = strip_brackets(
        &s,
        false,
        clean_paren_matcher(
            &[
                "official", "lyric", "audio", "video", "visualizer", "music video", "mv", "hd",
                "4k", "remaster", "live", "acoustic", "explicit", "clean",
            ],
            '(',
            ')',
        ),
    );
    // \[[^\]]*(official|lyric|audio|video|remaster|visualizer|live|mv)[^\]]*\]
    let s = strip_brackets(&s, false, |chars: &[char], bracket: usize| {
        if chars[bracket] != '[' {
            return None;
        }
        let mut p = bracket + 1;
        while p < chars.len() && chars[p] != ']' {
            p += 1;
        }
        if p >= chars.len() {
            return None;
        }
        let inner: String = chars[bracket + 1..p].iter().collect();
        let hit = ["official", "lyric", "audio", "video", "remaster", "visualizer", "live", "mv"]
            .iter()
            .any(|w| inner.contains(w));
        if hit {
            Some(p + 1)
        } else {
            None
        }
    });
    // [\(\[]\s*(4k|hd|hq|8d( audio)?|1080p|720p)\s*[\)\]]
    let s = strip_brackets(&s, false, quality_matcher(false, true));
    let s = strip_dash_tail(&s);
    collapse_ws(&s, 1).trim().to_string()
}

fn primary_artist(a: &str) -> String {
    let orig: Vec<char> = a.chars().collect();
    let lower = lower_chars(a);
    let mut cut: Option<usize> = None;
    if lower.len() == orig.len() {
        for i in 0..orig.len() {
            // \s*[,&•·]\s*
            if matches!(orig[i], ',' | '&' | '•' | '·') {
                cut = Some(i);
                break;
            }
            // \s+(feat\.?|ft\.?|with|x|vs\.?)\s+
            if orig[i].is_whitespace() {
                let pos = skip_ws(&lower, i);
                for w in ["feat", "ft", "with", "vs", "x"] {
                    if starts_word(&lower, pos, w) {
                        let mut after = pos + w.len();
                        if (w == "feat" || w == "ft" || w == "vs") && lower.get(after) == Some(&'.') {
                            after += 1;
                        }
                        if after < lower.len() && lower[after].is_whitespace() {
                            cut = Some(i);
                            break;
                        }
                    }
                }
                if cut.is_some() {
                    break;
                }
            }
        }
    }
    let first: String = match cut {
        Some(i) => orig[..i].iter().collect(),
        None => a.to_string(),
    };
    // .replace(/\s*-\s*topic$/i, '').trim()
    let fchars: Vec<char> = first.chars().collect();
    let flower = lower_chars(&first);
    let mut end = fchars.len();
    if flower.len() == fchars.len() && end >= 5 && starts_word(&flower, end - 5, "topic") {
        let mut p = end - 5;
        while p > 0 && fchars[p - 1].is_whitespace() {
            p -= 1;
        }
        if p > 0 && fchars[p - 1] == '-' {
            p -= 1;
            while p > 0 && fchars[p - 1].is_whitespace() {
                p -= 1;
            }
            end = p;
        }
    }
    fchars[..end].iter().collect::<String>().trim().to_string()
}

/// NFKD + strip combining marks + keep [a-z0-9 CJK kana hangul], rest -> space.
/// Without a unicode-normalization crate, accented Latin letters are mapped to
/// their base letter via the table below (covers Latin-1 + common Extended-A).
fn base_letter(c: char) -> Option<char> {
    Some(match c {
        'à'..='å' | 'ā' | 'ă' | 'ą' | 'ǎ' | 'ȁ' | 'ȃ' | 'ạ' | 'ả' | 'ấ' | 'ầ' | 'ẩ' | 'ẫ' | 'ậ'
        | 'ắ' | 'ằ' | 'ẳ' | 'ẵ' | 'ặ' => 'a',
        'ç' | 'ć' | 'ĉ' | 'ċ' | 'č' => 'c',
        'ď' => 'd',
        'è'..='ë' | 'ē' | 'ĕ' | 'ė' | 'ę' | 'ě' | 'ȅ' | 'ȇ' | 'ẹ' | 'ẻ' | 'ẽ' | 'ế' | 'ề' | 'ể'
        | 'ễ' | 'ệ' => 'e',
        'ĝ' | 'ğ' | 'ġ' | 'ģ' => 'g',
        'ĥ' => 'h',
        'ì'..='ï' | 'ĩ' | 'ī' | 'ĭ' | 'į' | 'ǐ' | 'ȉ' | 'ȋ' | 'ị' | 'ỉ' => 'i',
        'ĵ' => 'j',
        'ķ' => 'k',
        'ĺ' | 'ļ' | 'ľ' => 'l',
        'ñ' | 'ń' | 'ņ' | 'ň' => 'n',
        'ò'..='ö' | 'ō' | 'ŏ' | 'ő' | 'ǒ' | 'ȍ' | 'ȏ' | 'ọ' | 'ỏ' | 'ố' | 'ồ' | 'ổ' | 'ỗ' | 'ộ'
        | 'ớ' | 'ờ' | 'ở' | 'ỡ' | 'ợ' => 'o',
        'ŕ' | 'ŗ' | 'ř' | 'ȑ' | 'ȓ' => 'r',
        'ś' | 'ŝ' | 'ş' | 'š' | 'ș' => 's',
        'ţ' | 'ť' | 'ț' => 't',
        'ù'..='ü' | 'ũ' | 'ū' | 'ŭ' | 'ů' | 'ű' | 'ų' | 'ǔ' | 'ȕ' | 'ȗ' | 'ụ' | 'ủ' | 'ứ' | 'ừ'
        | 'ử' | 'ữ' | 'ự' => 'u',
        'ý' | 'ÿ' | 'ŷ' | 'ỳ' | 'ỵ' | 'ỷ' | 'ỹ' => 'y',
        'ź' | 'ż' | 'ž' => 'z',
        _ => return None,
    })
}

fn norm(x: &str) -> String {
    let mut out = String::new();
    let mut pending_space = false;
    for c in x.chars().flat_map(|c| c.to_lowercase()) {
        if ('\u{0300}'..='\u{036f}').contains(&c) {
            continue; // combining mark: removed, not a separator
        }
        let c = base_letter(c).unwrap_or(c);
        let keep = c.is_ascii_lowercase()
            || c.is_ascii_digit()
            || ('\u{4e00}'..='\u{9fff}').contains(&c)
            || ('\u{3040}'..='\u{30ff}').contains(&c)
            || ('\u{ac00}'..='\u{d7af}').contains(&c);
        if keep {
            if pending_space && !out.is_empty() {
                out.push(' ');
            }
            pending_space = false;
            out.push(c);
        } else {
            pending_space = true;
        }
    }
    out
}

fn sim_score(a: &str, b: &str) -> f64 {
    let a = norm(a);
    let b = norm(b);
    if a.is_empty() || b.is_empty() {
        return 0.0;
    }
    if a == b {
        return 1.0;
    }
    if a.contains(&b) || b.contains(&a) {
        return 0.85;
    }
    let aw: HashSet<&str> = a.split(' ').collect();
    let bw: HashSet<&str> = b.split(' ').collect();
    let hit = aw.iter().filter(|w| bw.contains(*w)).count();
    hit as f64 / aw.len().max(bw.len()) as f64
}

/* ---------------- routes: home / charts / sponsorblock / moods ---------------- */
fn qget<'a>(query: &'a [(String, String)], name: &str) -> Option<&'a str> {
    query.iter().find(|(k, _)| k == name).map(|(_, v)| v.as_str())
}

fn route_home(query: &[(String, String)]) -> Result<Value, String> {
    // Personal bila UI mengirim seed lagu/artis dari riwayat lokal:
    // /api/home?seeds=<videoId>,<videoId>&artists=<nama>|<nama>
    let seeds: Vec<String> = qget(query, "seeds")
        .unwrap_or("")
        .split(',')
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .take(2)
        .collect();
    let mut artists: Vec<String> = query
        .iter()
        .filter(|(k, _)| k == "artist")
        .map(|(_, v)| v.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect();
    if let Some(a) = qget(query, "artists") {
        artists.extend(
            a.split('|')
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty()),
        );
    }
    artists.truncate(3);
    if !seeds.is_empty() || !artists.is_empty() {
        return route_home_personal(&seeds, &artists);
    }
    route_home_generic()
}

/// Home personal: radio dari lagu terakhir + lagu teratas artis favorit,
/// lalu section home umum di bawahnya. Tanpa login, murni dari seed lokal.
fn route_home_personal(seeds: &[String], artists: &[String]) -> Result<Value, String> {
    let mut sections: Vec<Value> = Vec::new();
    for seed in seeds {
        if let Ok(next) = route_next(&[("videoId".into(), seed.clone())]) {
            let items: Vec<Value> = next
                .get("queue")
                .and_then(|q| q.as_array())
                .map(|a| {
                    a.iter()
                        .filter(|i| s_of(i.get("videoId")) != Some(seed.as_str()))
                        .take(20)
                        .cloned()
                        .collect()
                })
                .unwrap_or_default();
            if !items.is_empty() {
                sections.push(json!({
                    "title": "Karena kamu mendengar",
                    "seed": seed,
                    "items": items,
                }));
            }
        }
    }
    for artist in artists {
        let items: Vec<Value> = yt_search_songs(artist).into_iter().take(12).collect();
        if !items.is_empty() {
            sections.push(json!({
                "title": format!("{} untukmu", artist),
                "artist": artist,
                "items": items,
            }));
        }
    }
    let personal = !sections.is_empty();
    if let Ok(generic) = route_home_generic() {
        if let Some(gs) = generic.get("sections").and_then(|s| s.as_array()) {
            let have: HashSet<String> = sections
                .iter()
                .filter_map(|s| s_of(s.get("title")).map(|t| t.to_string()))
                .collect();
            for s in gs {
                if !have.contains(s_of(s.get("title")).unwrap_or("")) {
                    sections.push(s.clone());
                }
            }
        }
    }
    Ok(json!({"sections": sections, "personal": personal}))
}

fn route_home_generic() -> Result<Value, String> {
    cached("home_ID", 10 * 60 * 1000, || {
        let d = yt("browse", json!({"browseId": "FEmusic_home"}))?;
        let sl = find_first(&d, "sectionListRenderer").cloned();
        let mut sections = match &sl {
            Some(sl) => parse_sections(sl.get("contents").and_then(|c| c.as_array())),
            None => Vec::new(),
        };
        let mut token = continuation_token(&d).or_else(|| {
            sl.as_ref()
                .and_then(|sl| sl.get("continuations"))
                .and_then(|c| c.as_array())
                .and_then(|a| a.first())
                .and_then(|c| c.get("nextContinuationData"))
                .and_then(|n| s_of(n.get("continuation")))
                .filter(|t| !t.is_empty())
                .map(|s| s.to_string())
        });
        let mut n = 0;
        while let Some(tok) = token.clone() {
            if n >= 3 {
                break;
            }
            let d2 = yt("browse", json!({"continuation": tok}))?;
            let added = continuation_contents(&d2);
            if added.is_empty() {
                break;
            }
            sections.extend(parse_sections(Some(&added)));
            token = continuation_token(&d2);
            n += 1;
        }
        Ok(json!({"sections": sections}))
    })
}

fn route_charts() -> Result<Value, String> {
    cached("charts", 30 * 60 * 1000, || {
        let d = yt("browse", json!({"browseId": "FEmusic_charts"}))?;
        let sections = match find_first(&d, "sectionListRenderer") {
            Some(sl) => parse_sections(sl.get("contents").and_then(|c| c.as_array())),
            None => Vec::new(),
        };
        Ok(json!({"sections": sections}))
    })
}

fn route_sponsorblock(query: &[(String, String)]) -> Value {
    let vid = qget(query, "videoId").unwrap_or("");
    // ?categories=sponsor,intro untuk mempersempit; default persis v2.9.9.
    const ALLOWED: [&str; 9] = [
        "sponsor", "selfpromo", "interaction", "intro", "outro", "preview",
        "music_offtopic", "poi_highlight", "filler",
    ];
    let mut cat_list: Vec<String> = qget(query, "categories")
        .unwrap_or("")
        .split(',')
        .map(|s| s.trim().to_lowercase())
        .filter(|s| ALLOWED.contains(&s.as_str()))
        .collect();
    if cat_list.is_empty() {
        cat_list = ["sponsor", "selfpromo", "interaction", "intro", "outro", "music_offtopic"]
            .iter()
            .map(|s| s.to_string())
            .collect();
    }
    let cats = enc(&serde_json::to_string(&cat_list).unwrap_or_else(|_| "[]".into()));
    let url = format!(
        "https://sponsor.ajay.app/api/skipSegments?videoID={}&categories={}",
        enc(vid),
        cats
    );
    let arr = match get(&url, &[], 10000) {
        Ok(r) if r.ok() => match r.json() {
            Ok(Value::Array(a)) => a,
            _ => return json!({"segments": []}),
        },
        _ => return json!({"segments": []}),
    };
    let mut segments: Vec<Value> = Vec::new();
    for s in &arr {
        if s_of(s.get("actionType")) != Some("skip") {
            continue;
        }
        let seg = match s.get("segment").and_then(|x| x.as_array()) {
            Some(a) => a,
            None => continue,
        };
        let locked = s.get("locked");
        let votes_ok = match s.get("votes") {
            Some(Value::Number(n)) => n.as_f64().map(|v| v >= 0.0).unwrap_or(false),
            _ => true,
        };
        let trusted = locked == Some(&json!(1)) || locked == Some(&Value::Bool(true)) || votes_ok;
        if !trusted {
            continue;
        }
        let start = js_number(seg.first());
        let end = js_number(seg.get(1));
        if !(start.is_finite() && end.is_finite() && end > start && start >= 0.0) {
            continue;
        }
        let mut m = Map::new();
        if let Some(c) = s.get("category") {
            m.insert("category".into(), c.clone());
        }
        m.insert("start".into(), num_value(start));
        m.insert("end".into(), num_value(end));
        m.insert("dur".into(), num_value(((end - start) * 1000.0).round() / 1000.0));
        segments.push(Value::Object(m));
    }
    segments.sort_by(|a, b| {
        js_number(a.get("start"))
            .partial_cmp(&js_number(b.get("start")))
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    json!({"segments": segments, "videoId": vid, "categories": cat_list})
}

fn mood_category(b: &Value) -> Option<Value> {
    let be = b.get("clickCommand").and_then(|c| c.get("browseEndpoint"));
    let browse_id = s_of(be.and_then(|x| x.get("browseId")));
    if browse_id.map(|s| s.is_empty()).unwrap_or(true) {
        return None; // filter((c) => c.browseId)
    }
    let color = match b.get("solid").filter(|v| truthy(Some(v))) {
        Some(solid) => {
            let v = js_number(solid.get("leftStripeColor")) as i64 as u32;
            Some(format!("#{:06x}", v & 0x00ff_ffff))
        }
        None => None,
    };
    let mut m = Map::new();
    m.insert("title".into(), json!(text(b.get("buttonText"))));
    m.insert("color".into(), color.map(Value::String).unwrap_or(Value::Null));
    insert_str(&mut m, "browseId", browse_id);
    insert_str(&mut m, "params", s_of(be.and_then(|x| x.get("params"))));
    Some(Value::Object(m))
}

fn route_moods() -> Result<Value, String> {
    cached("moods", 60 * 60 * 1000, || {
        let d = yt("browse", json!({"browseId": "FEmusic_moods_and_genres"}))?;
        // "Browse all" v2.9.9 = grid datar `categories`; `groups` aditif
        // mempertahankan judul grid aslinya (mis. "Mood & momen", "Genre").
        let mut groups = Vec::new();
        for g in all_of(&d, "gridRenderer") {
            let cats: Vec<Value> = all_of(g, "musicNavigationButtonRenderer")
                .iter()
                .filter_map(|b| mood_category(b))
                .collect();
            if !cats.is_empty() {
                let title = g.get("header").and_then(|h| find_first(h, "title"));
                groups.push(json!({"title": text(title), "categories": cats}));
            }
        }
        let cats: Vec<Value> = all_of(&d, "musicNavigationButtonRenderer")
            .iter()
            .filter_map(|b| mood_category(b))
            .collect();
        Ok(json!({"categories": cats, "groups": groups}))
    })
}

/* ---------------- search / suggest / next / related ---------------- */
fn search_params(filter: &str) -> Option<&'static str> {
    Some(match filter {
        "songs" | "song" | "lagu" => "EgWKAQIIAWoMEA4QChADEAQQCRAF",
        "videos" | "video" => "EgWKAQIQAWoMEA4QChADEAQQCRAF",
        "albums" | "album" => "EgWKAQIYAWoMEA4QChADEAQQCRAF",
        "artists" | "artist" | "artis" => "EgWKAQIgAWoMEA4QChADEAQQCRAF",
        "playlists" | "playlist" => "EgeKAQQoAEABagwQDhAKEAMQBBAJEAU=",
        _ => return None,
    })
}

fn normalize_filter(f: Option<&str>) -> &'static str {
    match f.unwrap_or("all").to_lowercase().as_str() {
        "songs" | "song" | "lagu" => "songs",
        "videos" | "video" => "videos",
        "albums" | "album" => "albums",
        "artists" | "artist" | "artis" => "artists",
        "playlists" | "playlist" => "playlists",
        _ => "all",
    }
}

fn search_sections(d: &Value) -> Vec<Value> {
    let mut sections = Vec::new();
    for shelf in all_of(d, "musicShelfRenderer") {
        let items: Vec<Value> = shelf
            .get("contents")
            .and_then(|c| c.as_array())
            .map(|arr| {
                arr.iter()
                    .filter_map(|c| c.get("musicResponsiveListItemRenderer").map(parse_list_item))
                    .filter(has_title)
                    .collect()
            })
            .unwrap_or_default();
        if !items.is_empty() {
            sections.push(json!({"title": text(shelf.get("title")), "items": items}));
        }
    }
    if sections.is_empty() {
        let mut flat = Vec::new();
        let mut seen: HashSet<String> = HashSet::new();
        for sec in all_of(d, "itemSectionRenderer") {
            if let Some(contents) = sec.get("contents").and_then(|c| c.as_array()) {
                for c in contents {
                    if let Some(r) = c.get("musicResponsiveListItemRenderer") {
                        let it = parse_list_item(r);
                        let key = s_of(it.get("videoId"))
                            .filter(|s| !s.is_empty())
                            .or_else(|| s_of(it.get("browseId")).filter(|s| !s.is_empty()))
                            .or_else(|| s_of(it.get("title")))
                            .unwrap_or("")
                            .to_string();
                        if has_title(&it) && seen.insert(key) {
                            flat.push(it);
                        }
                    }
                }
            }
        }
        if !flat.is_empty() {
            sections.push(json!({"title": "Results", "items": flat}));
        }
    }
    sections
}

fn route_search(query: &[(String, String)]) -> Result<Value, String> {
    let q = qget(query, "q").unwrap_or("").trim().to_string();
    let filter = normalize_filter(qget(query, "filter"));
    if q.is_empty() {
        return Ok(json!({"sections": [], "query": q, "filter": filter,
                          "topResult": null, "correctedQuery": null, "didYouMean": null}));
    }
    let mut body = json!({"query": q});
    if let Some(p) = search_params(filter) {
        body["params"] = json!(p);
    }
    let d = yt("search", body)?;
    let mut sections = search_sections(&d);
    let mut top_result = Value::Null;
    if let Some(top) = find_first(&d, "musicCardShelfRenderer") {
        let nav = top
            .get("title")
            .and_then(|t| find_first(t, "navigationEndpoint").cloned())
            .or_else(|| {
                top.get("title")
                    .and_then(|t| t.get("runs"))
                    .and_then(|r| r.as_array())
                    .and_then(|a| a.first())
                    .and_then(|r| r.get("navigationEndpoint"))
                    .cloned()
            });
        let info = endpoint_info(nav.as_ref());
        let ty = if info.contains_key("videoId") {
            "song".to_string()
        } else {
            s_of(info.get("browseType")).unwrap_or("song").to_string()
        };
        let mut m = Map::new();
        m.insert("type".into(), json!(ty));
        m.insert("title".into(), json!(text(top.get("title"))));
        m.insert("subtitle".into(), json!(text(top.get("subtitle"))));
        m.insert(
            "thumbnail".into(),
            thumbs(top.get("thumbnail")).map(Value::String).unwrap_or(Value::Null),
        );
        for (k, v) in info {
            m.insert(k, v);
        }
        top_result = Value::Object(m);
        sections.insert(0, json!({"title": "Top result", "items": [top_result.clone()]}));
    }
    // Koreksi typo dari InnerTube: "Menampilkan hasil untuk ..." /
    // "Maksud Anda ..." — v2.9.9 tidak menampilkannya, aditif untuk v3.1.
    let corrected = find_first(&d, "showingResultsForRenderer")
        .map(|r| text(r.get("correctedQuery")))
        .filter(|t| !t.is_empty() && norm(t) != norm(&q));
    let did_you_mean = find_first(&d, "didYouMeanRenderer")
        .map(|r| text(r.get("didYouMean")))
        .filter(|t| !t.is_empty() && norm(t) != norm(&q));
    Ok(json!({
        "sections": sections,
        "query": q,
        "filter": filter,
        "topResult": top_result,
        "correctedQuery": corrected,
        "didYouMean": did_you_mean,
    }))
}

/// parseListItem items from a songs-filtered search (stream.rs alternative upload).
pub fn yt_search_songs(q: &str) -> Vec<Value> {
    let body = json!({"query": q, "params": search_params("songs").unwrap()});
    match yt("search", body) {
        Ok(d) => search_sections(&d)
            .into_iter()
            .filter_map(|s| s.get("items").and_then(|i| i.as_array()).cloned())
            .flatten()
            .collect(),
        Err(_) => Vec::new(),
    }
}

fn route_suggest(query: &[(String, String)]) -> Result<Value, String> {
    let d = yt(
        "music/get_search_suggestions",
        json!({"input": qget(query, "q").unwrap_or("")}),
    )?;
    let renderers = all_of(&d, "searchSuggestionRenderer");
    let sugg: Vec<Value> = renderers
        .iter()
        .map(|s| json!(text(s.get("suggestion"))))
        .collect();
    // Aditif: saran yang menunjuk entitas/lagu langsung (bukan teks saja).
    let items: Vec<Value> = renderers
        .iter()
        .map(|s| {
            let mut m = Map::new();
            m.insert("text".into(), json!(text(s.get("suggestion"))));
            let info = endpoint_info(s.get("navigationEndpoint"));
            for (k, v) in info {
                m.insert(k, v);
            }
            Value::Object(m)
        })
        .collect();
    Ok(json!({"suggestions": sugg, "items": items}))
}

fn route_next(query: &[(String, String)]) -> Result<Value, String> {
    let mut body = json!({"isAudioOnly": true, "tunerSettingValue": "AUTOMIX_SETTING_NORMAL"});
    if let Some(vid) = qget(query, "videoId").filter(|s| !s.is_empty()) {
        body["videoId"] = json!(vid);
        body["playlistId"] = json!(qget(query, "playlistId")
            .filter(|s| !s.is_empty())
            .map(|s| s.to_string())
            .unwrap_or_else(|| format!("RDAMVM{}", vid)));
        body["watchEndpointMusicSupportedConfigs"] =
            json!({"watchEndpointMusicConfig": {"musicVideoType": "MUSIC_VIDEO_TYPE_ATV"}});
    } else if let Some(pid) = qget(query, "playlistId").filter(|s| !s.is_empty()) {
        body["playlistId"] = json!(pid);
    }
    if let Some(p) = qget(query, "params").filter(|s| !s.is_empty()) {
        body["params"] = json!(p);
    }
    let d = yt("next", body)?;
    let mut queue = Vec::new();
    for p in all_of(&d, "playlistPanelVideoRenderer") {
        let byline = match p.get("shortBylineText").filter(|v| truthy(Some(v))) {
            Some(v) => Some(v),
            None => p.get("longBylineText"),
        };
        let mut m = Map::new();
        insert_str(&mut m, "videoId", s_of(p.get("videoId")));
        m.insert("title".into(), json!(display_title(&text(p.get("title")))));
        m.insert("artist".into(), json!(text(byline)));
        m.insert("artists".into(), Value::Array(runs_info(p.get("longBylineText"))));
        m.insert("duration".into(), json!(text(p.get("lengthText"))));
        m.insert(
            "thumbnail".into(),
            thumbs(p.get("thumbnail")).map(Value::String).unwrap_or(Value::Null),
        );
        m.insert("selected".into(), json!(truthy(p.get("selected"))));
        queue.push(Value::Object(m));
    }
    let mut lyrics_browse_id: Option<String> = None;
    let mut related_browse_id: Option<String> = None;
    for tab in all_of(&d, "tabRenderer") {
        let id = s_of(
            tab.get("endpoint")
                .and_then(|e| e.get("browseEndpoint"))
                .and_then(|b| b.get("browseId")),
        );
        if let Some(id) = id.filter(|s| !s.is_empty()) {
            if id.starts_with("MPLYt") {
                lyrics_browse_id = Some(id.to_string());
            }
            if id.starts_with("MPTRt") {
                related_browse_id = Some(id.to_string());
            }
        }
    }
    Ok(json!({
        "queue": queue,
        "lyricsBrowseId": lyrics_browse_id,
        "relatedBrowseId": related_browse_id,
    }))
}

fn grid_items(g: &Value, title_required: bool, two_row_only: bool) -> Vec<Value> {
    g.get("items")
        .and_then(|i| i.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|c| {
                    if let Some(x) = c.get("musicTwoRowItemRenderer") {
                        Some(parse_two_row(x))
                    } else if !two_row_only {
                        c.get("musicResponsiveListItemRenderer").map(parse_list_item)
                    } else {
                        None
                    }
                })
                .filter(|x| !title_required || has_title(x))
                .collect()
        })
        .unwrap_or_default()
}

fn route_related(query: &[(String, String)]) -> Result<Value, String> {
    let mut body = json!({});
    if let Some(id) = qget(query, "browseId") {
        body["browseId"] = json!(id);
    }
    let d = yt("browse", body)?;
    let mut sections = match find_first(&d, "sectionListRenderer") {
        Some(sl) => parse_sections(sl.get("contents").and_then(|c| c.as_array())),
        None => Vec::new(),
    };
    for g in all_of(&d, "gridRenderer") {
        let items = grid_items(g, true, false);
        if !items.is_empty() {
            let title = g.get("header").and_then(|h| find_first(h, "title"));
            sections.push(json!({"title": text(title), "items": items}));
        }
    }
    sections.retain(|s| {
        s.get("items").and_then(|i| i.as_array()).map(|a| !a.is_empty()).unwrap_or(false)
    });
    Ok(json!({"sections": sections}))
}

/* ---------------- browse page (album / playlist / artist / mood) ---------------- */
fn kind_of_id(id: &str, params: Option<&str>) -> &'static str {
    if id.starts_with("MPRE") {
        "album"
    } else if id.starts_with("UC") || id.starts_with("MPLA") {
        "artist"
    } else if id.starts_with("VL")
        || id.starts_with("PL")
        || id.starts_with("RDCLAK")
        || id.starts_with("OLAK")
        || id.starts_with("RD")
    {
        "playlist"
    } else if params.map(|p| !p.is_empty()).unwrap_or(false)
        || id.starts_with("FEmusic_moods")
    {
        "mood"
    } else {
        "browse"
    }
}

fn browse_page(raw_id: &str, params: Option<&str>) -> Result<Value, String> {
    let mut id = raw_id.to_string();
    if (id.starts_with("PL") || id.starts_with("RDCLAK") || id.starts_with("VLPL") || id.starts_with("OLAK"))
        && !id.starts_with("VL")
    {
        id = format!("VL{}", id);
    }
    let mut body = json!({"browseId": id});
    if let Some(p) = params.filter(|s| !s.is_empty()) {
        body["params"] = json!(p);
    }
    let d = yt("browse", body)?;

    // header
    let h_resp = [
        "musicResponsiveHeaderRenderer",
        "musicDetailHeaderRenderer",
        "musicImmersiveHeaderRenderer",
        "musicVisualHeaderRenderer",
        "musicEditablePlaylistDetailHeaderRenderer",
    ]
    .iter()
    .find_map(|k| find_first(&d, k));
    let mut header: Option<Value> = None;
    if let Some(h) = h_resp {
        let subtitle = [text(h.get("subtitle")), text(h.get("secondSubtitle"))]
            .into_iter()
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join(" • ");
        let desc = {
            let a = text(h.get("description"));
            if !a.is_empty() {
                a
            } else {
                text(find_first(h, "description"))
            }
        };
        let thumb_src = match h.get("thumbnail").filter(|v| truthy(Some(v))) {
            Some(v) => Some(v),
            None => h.get("foregroundThumbnail"),
        };
        let mut thumbnail = thumbs(thumb_src);
        if thumbnail.is_none() {
            thumbnail = thumbs(Some(h));
        }
        let mut artists = runs_info(h.get("subtitle"));
        artists.extend(runs_info(h.get("straplineTextOne")));
        header = Some(json!({
            "title": text(h.get("title")),
            "subtitle": subtitle,
            "description": desc,
            "thumbnail": thumbnail,
            "artists": artists,
            "strapline": text(h.get("straplineTextOne")),
        }));
    }

    // shuffle/radio playlist id
    let playlist_id = find_first(&d, "watchPlaylistEndpoint")
        .and_then(|w| s_of(w.get("playlistId")))
        .map(|s| s.to_string());

    // track list
    let mut tracks: Vec<Value> = Vec::new();
    let mut shelves = all_of(&d, "musicShelfRenderer");
    shelves.extend(all_of(&d, "musicPlaylistShelfRenderer"));
    for shelf in shelves {
        let items: Vec<Value> = shelf
            .get("contents")
            .and_then(|c| c.as_array())
            .map(|arr| {
                arr.iter()
                    .filter_map(|c| c.get("musicResponsiveListItemRenderer").map(parse_list_item))
                    .filter(has_title)
                    .collect()
            })
            .unwrap_or_default();
        let with_vid = items.iter().filter(|i| truthy(i.get("videoId"))).count();
        if !items.is_empty() && (with_vid as f64) >= (items.len() as f64) / 2.0 && tracks.is_empty() {
            tracks = items;
        }
    }

    // other sections
    let mut sections: Vec<Value> = Vec::new();
    if let Some(sl) = find_first(&d, "sectionListRenderer") {
        sections = parse_sections(sl.get("contents").and_then(|c| c.as_array()))
            .into_iter()
            .filter(|s| s.get("list") != Some(&Value::Bool(true)) || tracks.is_empty())
            .collect();
    }
    if !tracks.is_empty() {
        let first_vid = tracks[0].get("videoId").cloned();
        sections.retain(|s| {
            !(s.get("list") == Some(&Value::Bool(true))
                && s.get("items")
                    .and_then(|i| i.as_array())
                    .and_then(|a| a.first())
                    .and_then(|i| i.get("videoId"))
                    .cloned()
                    == first_vid
                && first_vid.is_some())
        });
    }
    for g in all_of(&d, "gridRenderer") {
        let items = grid_items(g, false, true);
        if !items.is_empty() {
            let title = g.get("header").and_then(|h| find_first(h, "title"));
            sections.push(json!({"title": text(title), "items": items}));
        }
    }

    // fallback thumbnail from first track
    if let Some(h) = header.as_mut() {
        if !truthy(h.get("thumbnail")) {
            if let Some(t0) = tracks.first() {
                h["thumbnail"] = t0.get("thumbnail").cloned().unwrap_or(Value::Null);
            }
        }
    }
    // album pages often omit per-track artist; copy from header
    if let Some(h) = &header {
        if !tracks.is_empty() {
            let ha: Option<Value> = h
                .get("artists")
                .and_then(|a| a.as_array())
                .and_then(|a| a.first())
                .cloned()
                .or_else(|| {
                    s_of(h.get("strapline"))
                        .filter(|s| !s.is_empty())
                        .map(|s| json!({"name": s}))
                });
            if let Some(ha) = ha {
                if let Some(name) = s_of(ha.get("name")).filter(|s| !s.is_empty()).map(|s| s.to_string()) {
                    for t in tracks.iter_mut() {
                        let has_artist = truthy(t.get("artist"))
                            || t.get("artists")
                                .and_then(|a| a.as_array())
                                .map(|a| !a.is_empty())
                                .unwrap_or(false);
                        if has_artist {
                            continue;
                        }
                        t["artist"] = json!(name);
                        t["artists"] = json!([ha.clone()]);
                        if let Some(bid) = s_of(ha.get("browseId")).filter(|s| !s.is_empty()) {
                            t["artistBrowseId"] = json!(bid);
                        }
                    }
                }
            }
        }
    }

    // Playlist/album panjang: ikuti continuation shelf sampai habis
    // (maks 4 halaman tambahan / 1000 lagu) agar daftar lagu penuh.
    let kind = kind_of_id(&id, params);
    if (kind == "playlist" || kind == "album") && !tracks.is_empty() {
        let mut token = continuation_token(&d);
        let mut pages = 0;
        while let Some(tok) = token.clone() {
            if pages >= 4 || tracks.len() >= 1000 {
                break;
            }
            let d2 = match yt("browse", json!({"continuation": tok})) {
                Ok(v) => v,
                Err(_) => break,
            };
            let contents = continuation_contents(&d2);
            let mut added = 0usize;
            let collect = |arr: &[Value], tracks: &mut Vec<Value>, added: &mut usize| {
                for c in arr {
                    if let Some(r) = c.get("musicResponsiveListItemRenderer") {
                        let it = parse_list_item(r);
                        if has_title(&it) {
                            tracks.push(it);
                            *added += 1;
                        }
                    }
                }
            };
            collect(&contents, &mut tracks, &mut added);
            if added == 0 {
                for shelf in all_of(&d2, "musicPlaylistShelfRenderer")
                    .into_iter()
                    .chain(all_of(&d2, "musicShelfRenderer"))
                {
                    if let Some(arr) = shelf.get("contents").and_then(|c| c.as_array()) {
                        collect(arr, &mut tracks, &mut added);
                    }
                }
            }
            if added == 0 {
                break;
            }
            token = continuation_token(&d2);
            pages += 1;
        }
    }

    if let Some(hthumb) = header
        .as_ref()
        .and_then(|h| h.get("thumbnail").cloned())
        .filter(|t| truthy(Some(t)))
    {
        for t in tracks.iter_mut() {
            if !truthy(t.get("thumbnail")) {
                t["thumbnail"] = hthumb.clone();
            }
        }
    }
    let total_dur: f64 = tracks
        .iter()
        .map(|t| parse_dur_sec(s_of(t.get("duration")).unwrap_or("")))
        .sum();
    let entity = json!({
        "kind": kind,
        "browseId": id,
        "title": header.as_ref().and_then(|h| s_of(h.get("title"))).unwrap_or(""),
        "subtitle": header.as_ref().and_then(|h| s_of(h.get("subtitle"))).unwrap_or(""),
        "thumb": header.as_ref().and_then(|h| h.get("thumbnail").cloned()).unwrap_or(Value::Null),
        "params": params.filter(|p| !p.is_empty()),
    });
    if let Some(h) = header.as_mut() {
        h["kind"] = json!(kind);
        h["browseId"] = json!(id);
    }
    let track_count = tracks.len();
    Ok(json!({
        "header": header,
        "tracks": tracks,
        "sections": sections,
        "playlistId": playlist_id,
        "kind": kind,
        "browseId": id,
        "entity": entity,
        "saveable": matches!(kind, "album" | "playlist" | "artist"),
        "trackCount": track_count,
        "totalDurationSec": num_value(total_dur),
    }))
}

fn route_browse(query: &[(String, String)]) -> Result<Value, String> {
    let id = qget(query, "id")
        .filter(|s| !s.is_empty())
        .or_else(|| qget(query, "browseId"))
        .unwrap_or("");
    browse_page(id, qget(query, "params"))
}

/* ---------------- minimal URL parsing (no url crate) ---------------- */
struct ParsedUrl {
    scheme: String,
    host: String,
    path: String,
    query: String,
}
fn parse_url(raw: &str) -> Option<ParsedUrl> {
    let (scheme, rest) = raw.split_once("://")?;
    if scheme.is_empty()
        || !scheme.chars().next().map(|c| c.is_ascii_alphabetic()).unwrap_or(false)
        || !scheme.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
    {
        return None;
    }
    let (authority, tail) = match rest.find(|c| c == '/' || c == '?' || c == '#') {
        Some(i) => (&rest[..i], &rest[i..]),
        None => (rest, ""),
    };
    let hostport = authority.rsplit('@').next().unwrap_or("");
    let host = if let Some(stripped) = hostport.strip_prefix('[') {
        stripped.split(']').next().unwrap_or("").to_string()
    } else {
        hostport.split(':').next().unwrap_or("").to_string()
    };
    if host.is_empty() || host.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return None;
    }
    let tail = tail.split('#').next().unwrap_or("");
    let (path, query) = match tail.split_once('?') {
        Some((p, q)) => (p.to_string(), q.to_string()),
        None => (tail.to_string(), String::new()),
    };
    Some(ParsedUrl {
        scheme: scheme.to_lowercase(),
        host: host.to_lowercase(),
        path: if path.is_empty() { "/".into() } else { path },
        query,
    })
}
fn url_param(query: &str, name: &str) -> Option<String> {
    for pair in query.split('&') {
        if pair.is_empty() {
            continue;
        }
        let (k, v) = match pair.split_once('=') {
            Some((k, v)) => (k, v),
            None => (pair, ""),
        };
        if crate::http::dec(k) == name {
            return Some(crate::http::dec(v));
        }
    }
    None
}

/* ---------------- music download via loader.to ---------------- */
const LOADER_API: &str = "https://loader.to/ajax/download.php";

fn route_download_start(query: &[(String, String)]) -> (u16, Value) {
    let video_id = qget(query, "videoId").unwrap_or("");
    // ^[\w-]{6,20}$
    let valid = (6..=20).contains(&video_id.len())
        && video_id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-');
    if !valid {
        return (400, json!({"error": "bad id"}));
    }
    let key = std::env::var("LOADER_API_KEY").unwrap_or_default();
    let target = enc(&format!("https://www.youtube.com/watch?v={}", video_id));
    let mut url = format!("{}?format=mp3&url={}", LOADER_API, target);
    if !key.is_empty() {
        url.push_str(&format!("&apikey={}", enc(&key)));
    }
    let r = match get(&url, &[("User-Agent", UA), ("Referer", "https://loader.to/")], 30000) {
        Ok(r) => r,
        Err(e) => return (502, json!({"error": e})),
    };
    if !r.ok() {
        return (
            502,
            json!({"error": format!("converter responded {}", r.status), "upstreamStatus": r.status}),
        );
    }
    let d = match r.json() {
        Ok(v) => v,
        Err(_) => {
            return (
                502,
                json!({"error": "converter returned a non-JSON response (likely blocked or rate-limited)"}),
            )
        }
    };
    if !truthy(d.get("success")) || !truthy(d.get("id")) {
        let reason = ["text", "message", "error"]
            .iter()
            .find_map(|k| d.get(k).filter(|v| truthy(Some(v))))
            .map(js_string)
            .unwrap_or_else(|| "converter refused this song".into());
        return (502, json!({"error": reason}));
    }
    let mut m = Map::new();
    m.insert("jobId".into(), d.get("id").cloned().unwrap_or(Value::Null));
    if let Some(p) = d.get("progress_url") {
        m.insert("progressUrl".into(), p.clone());
    }
    m.insert(
        "title".into(),
        d.get("title").filter(|v| truthy(Some(v))).cloned().unwrap_or(Value::Null),
    );
    (200, Value::Object(m))
}

fn route_download_progress(query: &[(String, String)]) -> (u16, Value) {
    let purl = qget(query, "progressUrl").unwrap_or("");
    let pu = match parse_url(purl) {
        Some(u) => u,
        None => return (502, json!({"error": "Invalid URL"})),
    };
    const PROGRESS_HOSTS: [&str; 4] = ["loader.to", "savenow.to", "affadaffa.com", "oceansaver.in"];
    let ok_host = pu.scheme == "https"
        && PROGRESS_HOSTS
            .iter()
            .any(|h| pu.host == *h || pu.host.ends_with(&format!(".{}", h)));
    if !ok_host {
        return (400, json!({"error": "bad progress url"}));
    }
    let r = match get(purl, &[("User-Agent", UA)], 30000) {
        Ok(r) => r,
        Err(e) => return (502, json!({"error": e})),
    };
    if !r.ok() {
        return (502, json!({"error": format!("progress -> {}", r.status)}));
    }
    let d = match r.json() {
        Ok(v) => v,
        Err(e) => return (502, json!({"error": e})),
    };
    let progress = js_number(d.get("progress"));
    let url = d.get("download_url").filter(|v| truthy(Some(v))).cloned();
    let done = (d.get("success") == Some(&json!(1)) || d.get("success") == Some(&Value::Bool(true)))
        && url.is_some();
    let failed = !done
        && (progress >= 1000.0
            || d.get("success") == Some(&Value::Bool(false))
            || truthy(d.get("error"))
            || s_of(d.get("status")) == Some("error"));
    let text = ["text", "message", "error"]
        .iter()
        .find_map(|k| d.get(k).filter(|v| truthy(Some(v))).cloned())
        .unwrap_or_else(|| json!(""));
    (
        200,
        json!({
            "progress": num_value(progress),
            "done": done,
            "failed": failed,
            "url": url,
            "text": text,
        }),
    )
}

/* ---------------- resolve a pasted YT Music / YouTube URL ---------------- */
fn route_resolve(query: &[(String, String)]) -> (u16, Value) {
    let raw = qget(query, "url").unwrap_or("").trim();
    let with_scheme = if raw.contains("://") {
        raw.to_string()
    } else {
        format!("https://{}", raw)
    };
    let u = match parse_url(&with_scheme) {
        Some(u) => u,
        None => return (400, json!({"error": "Invalid URL"})),
    };
    const HOSTS: [&str; 6] = [
        "music.youtube.com", "www.youtube.com", "youtube.com", "m.youtube.com",
        "youtu.be", "www.youtube-nocookie.com",
    ];
    if !HOSTS.contains(&u.host.as_str()) {
        return (400, json!({"error": "Bukan link YouTube / YouTube Music."}));
    }
    let list = url_param(&u.query, "list").filter(|s| !s.is_empty());
    let v = url_param(&u.query, "v").filter(|s| !s.is_empty());
    let segs: Vec<&str> = u.path.split('/').filter(|x| !x.is_empty()).collect();
    // youtu.be/<id>, /shorts/<id>, /live/<id>, /embed/<id>, /v/<id>
    let path_vid = if u.host == "youtu.be" {
        segs.first().map(|x| x.to_string())
    } else if matches!(segs.first(), Some(&"shorts") | Some(&"live") | Some(&"embed") | Some(&"v")) {
        segs.get(1).map(|x| x.to_string())
    } else {
        None
    }
    .filter(|x| !x.is_empty());
    if let Some(vid) = v.or(path_vid) {
        return (200, json!({"kind": "song", "id": vid, "videoId": vid, "playlistId": list}));
    }
    if let Some(list) = &list {
        return (200, json!({"kind": "playlist", "id": list, "browseId": list}));
    }
    if segs.len() >= 2 {
        match segs[0] {
            "channel" => {
                return (200, json!({"kind": "artist", "id": segs[1], "browseId": segs[1]}));
            }
            "browse" => {
                let kind = kind_of_id(segs[1], None);
                return (200, json!({"kind": kind, "id": segs[1], "browseId": segs[1]}));
            }
            "playlist" => {
                return (200, json!({"kind": "playlist", "id": segs[1], "browseId": segs[1]}));
            }
            _ => {}
        }
    }
    // @handle dan bentuk lain: tanya InnerTube resolve_url client WEB
    // (WEB_REMIX hanya mengembalikan urlEndpoint untuk @handle).
    let resolved = post_json(
        "https://www.youtube.com/youtubei/v1/navigation/resolve_url?prettyPrint=false",
        &[("Content-Type", "application/json"), ("User-Agent", UA)],
        &json!({
            "context": {"client": {"clientName": "WEB",
                        "clientVersion": "2.20240101.00.00", "hl": "id", "gl": "ID"}},
            "url": with_scheme,
        }),
        9000,
    )
    .ok()
    .filter(|r| r.ok())
    .and_then(|r| r.json().ok());
    if let Some(d) = resolved {
        if let Some(be) = find_first(&d, "browseEndpoint") {
            if let Some(bid) = s_of(be.get("browseId")).filter(|x| !x.is_empty()) {
                let kind = kind_of_id(bid, s_of(be.get("params")));
                return (200, json!({"kind": kind, "id": bid, "browseId": bid,
                                     "params": s_of(be.get("params"))}));
            }
        }
        if let Some(we) = find_first(&d, "watchEndpoint") {
            if let Some(vid) = s_of(we.get("videoId")).filter(|x| !x.is_empty()) {
                return (200, json!({"kind": "song", "id": vid, "videoId": vid,
                                     "playlistId": s_of(we.get("playlistId"))}));
            }
        }
    }
    (
        400,
        json!({"error": "Could not recognize this link. Paste a YouTube Music playlist/album/song link."}),
    )
}

/* ---------------- lyrics: multi-strategy matcher ----------------
   LRCLIB (synced) -> LRCLIB fuzzy -> YouTube Music (plain)
   -> NetEase (synced/plain) -> lyrics.ovh (plain). Parallel groups run on
   scoped threads, mirroring the Promise.all races in server.js. */

fn lyrics_ovh(title: &str, artist: &str) -> Option<String> {
    if title.is_empty() || artist.is_empty() {
        return None;
    }
    let url = format!("https://api.lyrics.ovh/v1/{}/{}", enc(artist), enc(title));
    let r = get(&url, &[], 4500).ok()?;
    if !r.ok() {
        return None;
    }
    let j = r.json().ok()?;
    let lyr = s_of(j.get("lyrics")).unwrap_or("").replace("\r\n", "\n").trim().to_string();
    if lyr.chars().count() > 24 {
        Some(lyr)
    } else {
        None
    }
}

/// replace(/\[[^\]]+\]/g, '')
fn strip_bracket_tags(s: &str) -> String {
    let chars: Vec<char> = s.chars().collect();
    let mut out = String::new();
    let mut i = 0;
    while i < chars.len() {
        if chars[i] == '[' {
            let mut j = i + 1;
            while j < chars.len() && chars[j] != ']' {
                j += 1;
            }
            if j < chars.len() && j > i + 1 {
                i = j + 1;
                continue;
            }
        }
        out.push(chars[i]);
        i += 1;
    }
    out
}
fn collapse_newlines(s: &str) -> String {
    // replace(/\n{3,}/g, '\n\n')
    let mut out = String::new();
    let mut run = 0usize;
    for c in s.chars() {
        if c == '\n' {
            run += 1;
            if run <= 2 {
                out.push(c);
            }
        } else {
            run = 0;
            out.push(c);
        }
    }
    out
}

fn netease_lyrics(title: &str, artist: &str) -> Option<(Option<String>, Option<String>)> {
    let q = format!("{} {}", title, artist).trim().to_string();
    if q.is_empty() {
        return None;
    }
    let headers: [(&str, &str); 2] = [("User-Agent", "Mozilla/5.0"), ("Referer", "https://music.163.com/")];
    let url = format!(
        "https://music.163.com/api/search/get/web?s={}&type=1&limit=8",
        enc(&q)
    );
    let r = get(&url, &headers, 4500).ok()?;
    if !r.ok() {
        return None;
    }
    let j = r.json().ok()?;
    let songs = j
        .get("result")
        .and_then(|x| x.get("songs"))
        .and_then(|x| x.as_array())
        .cloned()
        .unwrap_or_default();
    let mut best: Option<Value> = None;
    let mut best_score = 0.0f64;
    for song in &songs {
        let an = song
            .get("artists")
            .and_then(|a| a.as_array())
            .map(|arr| {
                arr.iter()
                    .map(|a| s_of(a.get("name")).unwrap_or(""))
                    .collect::<Vec<_>>()
                    .join(" ")
            })
            .unwrap_or_default();
        let score = sim_score(s_of(song.get("name")).unwrap_or(""), title) * 2.0
            + sim_score(&an, artist);
        if score > best_score {
            best_score = score;
            best = Some(song.clone());
        }
    }
    let best = best?;
    if best_score < 1.4 {
        return None;
    }
    let id = best.get("id").map(js_string).unwrap_or_default();
    let url = format!("https://music.163.com/api/song/lyric?id={}&lv=1&kv=1&tv=-1", enc(&id));
    let lr = get(&url, &headers, 4500).ok()?;
    if !lr.ok() {
        return None;
    }
    let l = lr.json().ok()?;
    let synced = s_of(l.get("lrc").and_then(|x| x.get("lyric"))).unwrap_or("").to_string();
    // /\[[0-9]+:[0-9]/
    let has_time = {
        let b = synced.as_bytes();
        let mut found = false;
        'outer: for i in 0..b.len() {
            if b[i] == b'[' {
                let mut j = i + 1;
                let start = j;
                while j < b.len() && b[j].is_ascii_digit() {
                    j += 1;
                }
                if j > start && j + 1 < b.len() && b[j] == b':' && b[j + 1].is_ascii_digit() {
                    found = true;
                    break 'outer;
                }
            }
        }
        found
    };
    if has_time && synced.chars().count() > 40 {
        let plain = collapse_newlines(&strip_bracket_tags(&synced)).trim().to_string();
        return Some((Some(synced), if plain.is_empty() { None } else { Some(plain) }));
    }
    let plain = strip_bracket_tags(&synced).trim().to_string();
    if plain.chars().count() > 24 {
        return Some((None, Some(plain)));
    }
    None
}

fn lrclib_get(title: &str, artist: &str, duration: f64) -> Option<Value> {
    let mut url = format!(
        "https://lrclib.net/api/get?track_name={}&artist_name={}",
        enc(title),
        enc(artist)
    );
    if duration != 0.0 {
        url.push_str(&format!("&duration={}", duration.round() as i64));
    }
    let r = get(&url, &[("User-Agent", "AdiPlay/1.0")], 4000).ok()?;
    if !r.ok() {
        return None;
    }
    let j = r.json().ok()?;
    if truthy(j.get("instrumental")) {
        return None;
    }
    if truthy(j.get("syncedLyrics")) || truthy(j.get("plainLyrics")) {
        Some(j)
    } else {
        None
    }
}

fn lrclib_search(params: &[(&str, &str)]) -> Vec<Value> {
    let qs = params
        .iter()
        .map(|(k, v)| format!("{}={}", enc(k), enc(v)))
        .collect::<Vec<_>>()
        .join("&");
    let url = format!("https://lrclib.net/api/search?{}", qs);
    match get(&url, &[("User-Agent", "AdiPlay/1.0")], 4000) {
        Ok(r) if r.ok() => match r.json() {
            Ok(Value::Array(a)) => a,
            Ok(v) if truthy(Some(&v)) => vec![v],
            _ => Vec::new(),
        },
        _ => Vec::new(),
    }
}

fn pick_best(cands: &[Value], title: &str, artist: &str, duration: f64) -> Option<Value> {
    let dur = duration;
    let mut best: Option<Value> = None;
    let mut best_score = 0.0f64;
    for c in cands {
        if truthy(c.get("instrumental"))
            || (!truthy(c.get("syncedLyrics")) && !truthy(c.get("plainLyrics")))
        {
            continue;
        }
        let ctitle = s_of(c.get("trackName"))
            .filter(|s| !s.is_empty())
            .or_else(|| s_of(c.get("name")))
            .unwrap_or("");
        let t_score = sim_score(ctitle, title);
        let mut score = t_score * 2.0 + sim_score(s_of(c.get("artistName")).unwrap_or(""), artist);
        let c_dur = js_number(c.get("duration"));
        if dur != 0.0 && c_dur != 0.0 {
            let diff = (c_dur - dur).abs();
            if diff <= 2.0 {
                score += 1.2;
            } else if diff <= 5.0 {
                score += 0.6;
            } else if diff > 20.0 {
                score -= 1.0;
            }
        }
        if truthy(c.get("syncedLyrics")) {
            score += 0.8;
        }
        if score > best_score {
            best_score = score;
            best = Some(c.clone());
        }
    }
    let best = best?;
    if best_score >= 1.4 {
        return Some(best);
    }
    let btitle = s_of(best.get("trackName"))
        .filter(|s| !s.is_empty())
        .or_else(|| s_of(best.get("name")))
        .unwrap_or("");
    if sim_score(btitle, title) >= 0.85 && best_score >= 0.95 {
        return Some(best);
    }
    None
}

fn textyl_lyrics(title: &str, artist: &str) -> Option<String> {
    let q = format!("{} {}", artist, title).trim().to_string();
    if q.is_empty() {
        return None;
    }
    let url = format!("https://api.textyl.co/api/lyrics?q={}", enc(&q));
    let r = get(&url, &[], 4500).ok()?;
    if !r.ok() {
        return None;
    }
    let arr = match r.json().ok()? {
        Value::Array(a) => a,
        _ => return None,
    };
    if arr.len() < 4 {
        return None;
    }
    let synced = arr
        .iter()
        .map(|x| {
            let sec = js_number(x.get("seconds"));
            let m = (sec / 60.0).floor() as i64;
            let s = format!("{:.2}", sec % 60.0);
            let s = format!("{:0>5}", s);
            format!("[{}:{}]{}", m, s, s_of(x.get("lyrics")).unwrap_or(""))
        })
        .collect::<Vec<_>>()
        .join("\n");
    if synced.chars().count() > 40 {
        Some(synced)
    } else {
        None
    }
}

fn extract_ytm_lyrics(d: &Value) -> Option<String> {
    for shelf in all_of(d, "musicDescriptionShelfRenderer") {
        let lyr = text(shelf.get("description"));
        if lyr.chars().count() > 20 {
            return Some(lyr);
        }
    }
    for block in all_of(d, "formattedDescription") {
        let lyr = text(Some(block));
        if lyr.chars().count() > 40 && lyr.split('\n').count() > 4 {
            return Some(lyr);
        }
    }
    None
}

/// /^(.{2,48}?)\s*[-–—]\s+(.+)$/ simulated directly.
fn dash_split(t: &str) -> Option<(String, String)> {
    let chars: Vec<char> = t.chars().collect();
    if chars.iter().any(|c| *c == '\n') {
        return None; // '.' does not cross lines
    }
    for end in 2..=48usize.min(chars.len()) {
        let mut pos = end;
        while pos < chars.len() && chars[pos].is_whitespace() {
            pos += 1;
        }
        if pos >= chars.len() || !matches!(chars[pos], '-' | '–' | '—') {
            continue;
        }
        let after_dash = pos + 1;
        let mut rest = after_dash;
        while rest < chars.len() && chars[rest].is_whitespace() {
            rest += 1;
        }
        if rest == after_dash {
            continue; // \s+ required
        }
        if rest >= chars.len() {
            // \s+ backtracks one char so (.+) can match a trailing space
            if rest - after_dash >= 2 {
                let g1: String = chars[..end].iter().collect();
                return Some((g1, " ".to_string()));
            }
            continue;
        }
        let g1: String = chars[..end].iter().collect();
        let g2: String = chars[rest..].iter().collect();
        return Some((g1, g2));
    }
    None
}

fn fetch_lyrics_payload(title: &str, artist: &str, duration: f64, browse_id: &str) -> Value {
    let ct = clean_title(title);
    let pa = primary_artist(artist);
    let mut t_use = if ct.is_empty() { title.to_string() } else { ct };
    let mut a_use = if pa.is_empty() { artist.to_string() } else { pa.clone() };
    if let Some((d1, d2)) = dash_split(&t_use.clone()) {
        if a_use.is_empty() || sim_score(&d1, &a_use) >= 0.45 {
            if a_use.is_empty() {
                a_use = d1;
            }
            t_use = d2;
        }
    }

    let mut synced: Option<String> = None;
    let mut plain: Option<String> = None;
    let mut source: Option<String> = None;

    // 1+2) YTM lyrics and LRCLIB exact race in parallel.
    let third = !title.is_empty() && title != t_use;
    let (ytm_plain, hit1, hit2, hit3) = std::thread::scope(|scope| {
        let ytm_h = scope.spawn(|| {
            if browse_id.is_empty() {
                return None;
            }
            let url = format!("{}/browse?prettyPrint=false", YTM);
            let body = json!({"context": context(), "browseId": browse_id});
            let headers: [(&str, &str); 4] = [
                ("Content-Type", "application/json"),
                ("Origin", "https://music.youtube.com"),
                ("Referer", "https://music.youtube.com/"),
                ("User-Agent", UA),
            ];
            match post_json(&url, &headers, &body, 4500) {
                Ok(r) if r.ok() => r.json().ok().and_then(|d| extract_ytm_lyrics(&d)),
                _ => None,
            }
        });
        let h1 = scope.spawn(|| lrclib_get(&t_use, &a_use, duration));
        let h2 = scope.spawn(|| lrclib_get(&t_use, &a_use, 0.0));
        let h3 = scope.spawn(|| {
            if third {
                lrclib_get(&clean_title(title), &pa, 0.0)
            } else {
                None
            }
        });
        (
            ytm_h.join().unwrap_or(None),
            h1.join().unwrap_or(None),
            h2.join().unwrap_or(None),
            h3.join().unwrap_or(None),
        )
    });
    if let Some(p) = ytm_plain {
        plain = Some(p);
        source = Some("YouTube Music".into());
    }
    for hit in [hit1, hit2, hit3].into_iter().flatten() {
        if synced.is_none() {
            synced = s_of(hit.get("syncedLyrics")).filter(|s| !s.is_empty()).map(|s| s.to_string());
        }
        if plain.is_none() {
            plain = s_of(hit.get("plainLyrics")).filter(|s| !s.is_empty()).map(|s| s.to_string());
        }
        source = if synced.is_some() {
            Some("LRCLIB".into())
        } else if source.is_none() {
            Some("LRCLIB".into())
        } else {
            source
        };
        if synced.is_some() {
            break;
        }
    }

    // 3) Fuzzy LRCLIB + other catalogs in parallel when still no synced.
    if synced.is_none() {
        let want_ovh = plain.is_none();
        let q = format!("{} {}", t_use, a_use).trim().to_string();
        let (s1, s2, s3, ne, ovh, tx) = std::thread::scope(|scope| {
            let h1 = scope.spawn(|| {
                lrclib_search(&[("track_name", t_use.as_str()), ("artist_name", a_use.as_str())])
            });
            let h2 = scope.spawn(|| lrclib_search(&[("q", q.as_str())]));
            let h3 = scope.spawn(|| lrclib_search(&[("track_name", t_use.as_str())]));
            let h4 = scope.spawn(|| netease_lyrics(&t_use, &a_use));
            let h5 = scope.spawn(|| if want_ovh { lyrics_ovh(&t_use, &a_use) } else { None });
            let h6 = scope.spawn(|| textyl_lyrics(&t_use, &a_use));
            (
                h1.join().unwrap_or_default(),
                h2.join().unwrap_or_default(),
                h3.join().unwrap_or_default(),
                h4.join().unwrap_or(None),
                h5.join().unwrap_or(None),
                h6.join().unwrap_or(None),
            )
        });
        let mut cands = s1;
        cands.extend(s2);
        cands.extend(s3);
        if let Some(best) = pick_best(&cands, &t_use, &a_use, duration) {
            let b_synced = s_of(best.get("syncedLyrics")).filter(|s| !s.is_empty()).map(|s| s.to_string());
            if synced.is_none() {
                synced = b_synced.clone();
            }
            if plain.is_none() {
                plain = s_of(best.get("plainLyrics")).filter(|s| !s.is_empty()).map(|s| s.to_string());
            }
            source = if b_synced.is_some() {
                Some("LRCLIB".into())
            } else if source.is_none() {
                Some("LRCLIB".into())
            } else {
                source
            };
        }
        if let Some((ne_synced, ne_plain)) = ne {
            if synced.is_none() && ne_synced.is_some() {
                synced = ne_synced;
                if plain.is_none() {
                    plain = ne_plain;
                }
                source = Some("NetEase".into());
            } else if plain.is_none() && ne_plain.is_some() {
                plain = ne_plain;
                if source.is_none() {
                    source = Some("NetEase".into());
                }
            }
        }
        if synced.is_none() {
            if let Some(tx) = tx {
                synced = Some(tx);
                source = Some("Textyl".into());
            }
        }
        if synced.is_none() && plain.is_none() {
            if let Some(ovh) = ovh {
                plain = Some(ovh);
                source = Some("lyrics.ovh".into());
            }
        }
    }

    json!({"synced": synced, "plain": plain, "source": source})
}

fn route_lyrics(query: &[(String, String)]) -> Value {
    let title = qget(query, "title").unwrap_or("");
    let artist = qget(query, "artist").unwrap_or("");
    let duration = js_number(qget(query, "duration").map(|s| Value::String(s.to_string())).as_ref());
    let browse_id = qget(query, "browseId").unwrap_or("");
    let key = format!(
        "{}|{}|{}|{}",
        norm(title),
        norm(artist),
        duration.round() as i64,
        browse_id
    );
    let cached_base = { lyrics_cache().lock().unwrap().fresh(&key) };
    let base = match cached_base {
        Some(v) => v,
        None => {
            let v = fetch_lyrics_payload(title, artist, duration, browse_id);
            let ttl = if truthy(v.get("synced")) || truthy(v.get("plain")) {
                Duration::from_millis(6 * 3600 * 1000)
            } else {
                Duration::from_millis(10 * 60 * 1000)
            };
            lyrics_cache().lock().unwrap().put(&key, v.clone(), ttl, 200);
            v
        }
    };
    // Aditif v3.1: ?offset=<detik> menggeser timing; `lines` siap render
    // ({t,text}, t sudah termasuk [offset:] LRC + offset permintaan).
    // `synced`/`plain`/`source` persis v2.9.9 tidak diubah.
    let offset = js_number(
        qget(query, "offset").map(|x| Value::String(x.to_string())).as_ref(),
    )
    .clamp(-30.0, 30.0);
    let mut out = base;
    if let Value::Object(m) = &mut out {
        m.insert("offset".into(), num_value(offset));
        if let Some(vid) = qget(query, "videoId").filter(|x| !x.is_empty()) {
            m.insert("videoId".into(), json!(vid));
        }
        let lines = match m.get("synced").and_then(|x| x.as_str()) {
            Some(synced) => parse_lrc_lines(synced, offset),
            None => Vec::new(),
        };
        m.insert("lines".into(), Value::Array(lines));
    }
    out
}

/// Parse LRC -> [{t, text}] terurut; t = stamp + [offset:] + offset param.
fn parse_lrc_lines(lrc: &str, offset: f64) -> Vec<Value> {
    let mut tag_offset = 0.0f64;
    for line in lrc.lines() {
        let t = line.trim();
        if t.to_lowercase().starts_with("[offset:") {
            if let Some(inner) = t[8..].split(']').next() {
                tag_offset = inner.trim().parse::<f64>().unwrap_or(0.0) / 1000.0;
            }
        }
    }
    let mut out: Vec<(f64, String)> = Vec::new();
    for raw in lrc.lines() {
        let mut stamps: Vec<f64> = Vec::new();
        let mut rest = raw;
        loop {
            let r = rest.trim_start();
            if !r.starts_with('[') {
                break;
            }
            let Some(close) = r.find(']') else { break };
            let inner = &r[1..close];
            let mut it = inner.splitn(2, ':');
            let (mm, ss) = (it.next().unwrap_or(""), it.next().unwrap_or(""));
            let parsed = match (mm.trim().parse::<f64>(), ss.trim().replace(',', ".").parse::<f64>()) {
                (Ok(m), Ok(sec)) if mm.trim().bytes().all(|b| b.is_ascii_digit()) => {
                    Some(m * 60.0 + sec)
                }
                _ => None,
            };
            match parsed {
                Some(t) => {
                    stamps.push(t);
                    rest = &r[close + 1..];
                }
                None => break,
            }
        }
        if stamps.is_empty() {
            continue;
        }
        let text = rest.trim().to_string();
        for t in stamps {
            out.push(((t + tag_offset + offset).max(0.0), text.clone()));
        }
    }
    out.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
    out.into_iter()
        .map(|(t, text)| json!({"t": num_value((t * 1000.0).round() / 1000.0), "text": text}))
        .collect()
}

/* ---------------- thumbnail proxy ---------------- */
fn route_thumb(query: &[(String, String)]) -> (u16, String, Vec<u8>) {
    let raw = qget(query, "url").unwrap_or("");
    let u = match parse_url(raw) {
        Some(u) => u,
        None => return (500, "text/plain".into(), Vec::new()),
    };
    let ok = u.host.ends_with("ytimg.com")
        || u.host.ends_with("ggpht.com")
        || u.host.ends_with("googleusercontent.com");
    if !ok {
        return (400, "text/plain".into(), Vec::new());
    }
    {
        let mut cache = thumb_cache().lock().unwrap();
        if let Some(hit) = cache.any(raw) {
            cache.touch(raw);
            return (200, hit.0, hit.1);
        }
    }
    let r = match get(
        raw,
        &[("User-Agent", "Mozilla/5.0 AdiPlayThumb/1.0"), ("Accept", "image/*")],
        6000,
    ) {
        Ok(r) => r,
        Err(_) => return (500, "text/plain".into(), Vec::new()),
    };
    if !r.ok() {
        return (502, "text/plain".into(), Vec::new());
    }
    let ty = r.header("content-type").unwrap_or("image/jpeg").to_string();
    if r.body.len() < 2 * 1024 * 1024 {
        thumb_cache()
            .lock()
            .unwrap()
            .put(raw, (ty.clone(), r.body.clone()), Duration::from_secs(86400 * 365), 80);
    }
    (200, ty, r.body)
}


/* ---------------- bentuk konsisten v3.1 (aditif) ----------------
   Field lama v2.9.9 (videoId/type/thumbnail/duration/subtitle/...) tetap
   persis; setiap item lagu ditambah `track {id,title,artist,thumb,dur}`
   dan setiap item yang bisa dibuka ditambah
   `entity {kind,browseId,title,subtitle,thumb}`. */
fn parse_dur_sec(s: &str) -> f64 {
    let parts: Vec<f64> = s
        .trim()
        .split(':')
        .map(|x| x.trim().parse::<f64>().unwrap_or(f64::NAN))
        .collect();
    if parts.iter().any(|x| x.is_nan()) {
        return 0.0;
    }
    match parts.len() {
        2 => parts[0] * 60.0 + parts[1],
        3 => parts[0] * 3600.0 + parts[1] * 60.0 + parts[2],
        _ => 0.0,
    }
}

fn artist_of_item(m: &Map<String, Value>) -> String {
    if let Some(a) = s_of(m.get("artist")).filter(|x| !x.is_empty()) {
        return a.to_string();
    }
    if let Some(a) = m
        .get("artists")
        .and_then(|x| x.as_array())
        .and_then(|a| a.first())
        .and_then(|a| s_of(a.get("name")))
        .filter(|x| !x.is_empty())
    {
        return a.to_string();
    }
    // subtitle: "Lagu • Diana Sastra • 3:45" / "Diana Sastra • Album"
    let sub = s_of(m.get("subtitle")).unwrap_or("");
    for part in sub.split('•').map(|x| x.trim()).filter(|x| !x.is_empty()) {
        let low = part.to_lowercase();
        if matches!(
            low.as_str(),
            "lagu" | "song" | "video" | "album" | "single" | "ep" | "artis"
                | "artist" | "playlist"
        ) || parse_dur_sec(part) > 0.0
            || (part.len() == 4 && part.bytes().all(|b| b.is_ascii_digit()))
        {
            continue;
        }
        return part.to_string();
    }
    String::new()
}

fn normalize_shapes(v: &mut Value) {
    match v {
        Value::Array(a) => {
            for x in a {
                normalize_shapes(x);
            }
        }
        Value::Object(m) => {
            for (_, x) in m.iter_mut() {
                normalize_shapes(x);
            }
            let title = s_of(m.get("title")).unwrap_or("").to_string();
            if title.is_empty() || (m.contains_key("kind") && m.contains_key("thumb")) {
                return; // sudah entity {kind,browseId,title,subtitle,thumb}
            }
            let thumb = m
                .get("thumbnail")
                .cloned()
                .filter(|t| !t.is_null())
                .or_else(|| m.get("thumb").cloned())
                .unwrap_or(Value::Null);
            if let Some(vid) = s_of(m.get("videoId")).filter(|x| !x.is_empty()).map(|x| x.to_string()) {
                if !m.contains_key("track") {
                    let mut dur = parse_dur_sec(&normalize_duration(s_of(m.get("duration")).unwrap_or("")));
                    if dur == 0.0 {
                        for part in s_of(m.get("subtitle")).unwrap_or("").split('•') {
                            let d = parse_dur_sec(&normalize_duration(part.trim()));
                            if d > 0.0 {
                                dur = d;
                                break;
                            }
                        }
                    }
                    m.insert(
                        "track".into(),
                        json!({
                            "id": vid,
                            "title": title,
                            "artist": artist_of_item(m),
                            "thumb": thumb.clone(),
                            "dur": num_value(dur),
                        }),
                    );
                }
            }
            if let Some(bid) = s_of(m.get("browseId")).filter(|x| !x.is_empty()).map(|x| x.to_string()) {
                if !m.contains_key("entity") {
                    let kind = match s_of(m.get("type")) {
                        Some(k @ ("album" | "artist" | "playlist")) => k.to_string(),
                        _ => {
                            let k = kind_of_id(&bid, s_of(m.get("params")));
                            if k == "browse" && m.contains_key("color") {
                                "mood".to_string()
                            } else {
                                k.to_string()
                            }
                        }
                    };
                    let mut e = Map::new();
                    e.insert("kind".into(), json!(kind));
                    e.insert("browseId".into(), json!(bid));
                    e.insert("title".into(), json!(title));
                    e.insert(
                        "subtitle".into(),
                        json!(s_of(m.get("subtitle")).unwrap_or("")),
                    );
                    e.insert("thumb".into(), thumb);
                    if let Some(params) = s_of(m.get("params")).filter(|x| !x.is_empty()) {
                        e.insert("params".into(), json!(params));
                    }
                    m.insert("entity".into(), Value::Object(e));
                }
            }
        }
        _ => {}
    }
}

/* ---------------- dispatcher ---------------- */
fn json_resp(status: u16, v: &Value) -> (u16, String, Vec<u8>) {
    (
        status,
        JSON_CT.to_string(),
        serde_json::to_vec(v).unwrap_or_else(|_| b"{}".to_vec()),
    )
}
fn result_resp(r: Result<Value, String>) -> (u16, String, Vec<u8>) {
    match r {
        Ok(v) => json_resp(200, &v),
        Err(e) => json_resp(500, &json!({"error": e})),
    }
}

/// Short response cache for idempotent metadata GETs (server.js RESP_TTL).
/// Only 200 responses without an `error` field are stored; cap 300.
fn resp_ttl(path: &str) -> Option<u64> {
    Some(match path {
        "/api/search" => 120_000,
        "/api/suggest" => 60_000,
        "/api/next" => 180_000,
        "/api/browse" => 600_000,
        "/api/related" => 600_000,
        "/api/sponsorblock" => 3_600_000,
        "/api/home" => 120_000,
        "/api/home-personal" => 120_000,
        "/api/moods" => 120_000,
        "/api/charts" => 120_000,
        _ => return None,
    })
}

pub fn handle(path: &str, query: &[(String, String)]) -> Option<(u16, String, Vec<u8>)> {
    let ttl = resp_ttl(path);
    let cache_key = ttl.map(|_| {
        let qs = query
            .iter()
            .map(|(k, v)| format!("{}={}", enc(k), enc(v)))
            .collect::<Vec<_>>()
            .join("&");
        if qs.is_empty() {
            path.to_string()
        } else {
            format!("{}?{}", path, qs)
        }
    });
    if let Some(key) = &cache_key {
        if let Some(v) = resp_cache().lock().unwrap().fresh(key) {
            return Some(json_resp(200, &v));
        }
    }

    let (status, ct, mut body) = match path {
        "/api/home" => result_resp(route_home(query)),
        "/api/home-personal" => result_resp(route_home(query)),
        "/api/charts" => result_resp(route_charts()),
        "/api/sponsorblock" => json_resp(200, &route_sponsorblock(query)),
        "/api/moods" => result_resp(route_moods()),
        "/api/search" => result_resp(route_search(query)),
        "/api/suggest" => result_resp(route_suggest(query)),
        "/api/next" => result_resp(route_next(query)),
        "/api/related" => result_resp(route_related(query)),
        "/api/browse" => result_resp(route_browse(query)),
        "/api/download-start" => {
            let (s, v) = route_download_start(query);
            json_resp(s, &v)
        }
        "/api/download-progress" => {
            let (s, v) = route_download_progress(query);
            json_resp(s, &v)
        }
        "/api/resolve" => {
            let (s, v) = route_resolve(query);
            json_resp(s, &v)
        }
        "/api/lyrics" => json_resp(200, &route_lyrics(query)),
        "/api/thumb" => route_thumb(query),
        _ => return None,
    };

    if status == 200 && ct.starts_with("application/json") {
        if let Ok(mut v) = serde_json::from_slice::<Value>(&body) {
            normalize_shapes(&mut v);
            body = serde_json::to_vec(&v).unwrap_or(body);
        }
    }
    if let (Some(ttl), Some(key)) = (ttl, &cache_key) {
        if status == 200 {
            if let Ok(v) = serde_json::from_slice::<Value>(&body) {
                if !truthy(v.get("error")) {
                    resp_cache()
                        .lock()
                        .unwrap()
                        .put(key, v, Duration::from_millis(ttl), 300);
                }
            }
        }
    }
    Some((status, ct, body))
}
