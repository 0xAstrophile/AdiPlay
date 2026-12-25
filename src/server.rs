// Server lokal internal AdiPlay-Native: hanya API JSON + proxy stream.
// Logika handle_conn/handle_stream sama persis v2.9.9 (main.rs), tanpa aset web.
use crate::{http, stream, yt};
use std::io::{Read, Write};
use std::net::TcpListener;

pub const VERSION: &str = "3.2.0-native";
pub fn slog(msg: &str) { eprintln!("[adiplay-native] {}", msg); }
fn show_error(msg: &str) { eprintln!("AdiPlay-Native gagal start: {}", msg); }

fn parse_query(qs: &str) -> Vec<(String, String)> {
    qs.split('&').filter(|s| !s.is_empty()).map(|p| {
        let mut it = p.splitn(2, '=');
        (http::dec(it.next().unwrap_or("")), http::dec(it.next().unwrap_or("")))
    }).collect()
}
fn qget<'a>(q: &'a [(String, String)], k: &str) -> &'a str {
    q.iter().find(|(a, _)| a == k).map(|(_, v)| v.as_str()).unwrap_or("")
}
fn respond(w: &mut impl Write, status: u16, ctype: &str, body: &[u8], extra: &[(&str, String)]) {
    let reason = match status { 200 => "OK", 206 => "Partial Content", 304 => "Not Modified",
        400 => "Bad Request", 404 => "Not Found", 500 => "Internal Server Error", 502 => "Bad Gateway", _ => "OK" };
    let mut h = format!("HTTP/1.1 {} {}\r\nContent-Type: {}\r\nContent-Length: {}\r\nConnection: close\r\n",
        status, reason, ctype, body.len());
    for (k, v) in extra { h += &format!("{}: {}\r\n", k, v); }
    h += "\r\n";
    let _ = w.write_all(h.as_bytes());
    let _ = w.write_all(body);
    let _ = w.flush();
}
fn json_resp(w: &mut impl Write, status: u16, v: &serde_json::Value) {
    respond(w, status, "application/json; charset=utf-8", v.to_string().as_bytes(), &[]);
}

fn handle_stream(w: &mut impl Write, vid: &str, q: &[(String, String)], range: Option<String>) {
    let low = matches!(qget(q, "q").to_lowercase().as_str(), "low" | "saver" | "64" | "1");
    let exclude: Vec<String> = qget(q, "x").split(',').map(|s| s.trim().to_uppercase())
        .filter(|s| !s.is_empty()).collect();
    let (title, artist) = (qget(q, "t").to_string(), qget(q, "a").to_string());
    let mut last_status = 0u16;
    for attempt in 0..3 {
        let s = match stream::resolve(vid, low, &exclude, &title, &artist) {
            Ok(s) => s,
            Err(e) => { json_resp(w, 502, &serde_json::json!({"error": e})); return; }
        };
        let mut headers: Vec<(&str, &str)> = vec![
            ("User-Agent", &s.ua), ("Accept", "*/*"), ("Accept-Encoding", "identity")];
        if let Some(r) = &range { headers.push(("Range", r)); }
        match http::get_stream(&s.url, &headers, 20000) {
            Err(e) => {
                stream::invalidate(vid, low, &exclude);
                if attempt == 2 { json_resp(w, 502, &serde_json::json!({"error": e})); return; }
                std::thread::sleep(std::time::Duration::from_millis(250 * (attempt + 1)));
            }
            Ok((status, hdrs, mut reader)) => {
                last_status = status;
                if [403, 404, 410].contains(&status) || status >= 500 {
                    stream::invalidate(vid, low, &exclude);
                    if attempt < 2 { std::thread::sleep(std::time::Duration::from_millis(250 * (attempt + 1))); continue; }
                    json_resp(w, 502, &serde_json::json!({"error": format!("upstream {}", status), "client": s.client}));
                    return;
                }
                if status != 200 && status != 206 {
                    let mut b = Vec::new(); let _ = reader.by_ref().take(200).read_to_end(&mut b);
                    json_resp(w, 502, &serde_json::json!({"error": format!("upstream {}", status),
                        "client": s.client, "body": String::from_utf8_lossy(&b)}));
                    return;
                }
                let get_h = |n: &str| hdrs.iter().find(|(k, _)| k.eq_ignore_ascii_case(n)).map(|(_, v)| v.clone());
                let mut h = format!("HTTP/1.1 {} {}\r\nContent-Type: {}\r\nAccept-Ranges: bytes\r\nCache-Control: private, max-age=60\r\nX-AdiPlay-Stream-Client: {}\r\nX-AdiPlay-Bitrate: {}\r\nX-AdiPlay-Quality: {}\r\nConnection: close\r\n",
                    status, if status == 206 { "Partial Content" } else { "OK" },
                    if s.mime.is_empty() { "audio/mp4" } else { &s.mime }, s.client, s.bitrate,
                    if low { "low" } else { "hi" });
                for n in ["content-length", "content-range"] {
                    if let Some(v) = get_h(n) { h += &format!("{}: {}\r\n", n, v); }
                }
                h += "\r\n";
                if w.write_all(h.as_bytes()).is_err() { return; }
                let mut buf = [0u8; 65536];
                loop {
                    match reader.read(&mut buf) {
                        Ok(0) => break,
                        Ok(n) => if w.write_all(&buf[..n]).is_err() { return; },
                        Err(_) => break,
                    }
                }
                let _ = w.flush();
                return;
            }
        }
    }
    json_resp(w, 502, &serde_json::json!({"error": format!("upstream {}", last_status)}));
}

fn handle_conn(mut sock: std::net::TcpStream) {
    let _ = sock.set_read_timeout(Some(std::time::Duration::from_secs(30)));
    let mut buf = Vec::new();
    let mut chunk = [0u8; 8192];
    loop {
        match sock.read(&mut chunk) {
            Ok(0) => break,
            Ok(n) => { buf.extend_from_slice(&chunk[..n]);
                if buf.windows(4).any(|w| w == b"\r\n\r\n") || buf.len() > 65536 { break; } }
            Err(_) => return,
        }
    }
    let head = String::from_utf8_lossy(&buf).into_owned();
    let mut lines = head.lines();
    let req = lines.next().unwrap_or("");
    let mut parts = req.split_whitespace();
    let _method = parts.next().unwrap_or("GET");
    let target = parts.next().unwrap_or("/").to_string();
    let mut range = None;
    let mut if_none = String::new();
    for l in lines {
        if let Some((k, v)) = l.split_once(':') {
            if k.eq_ignore_ascii_case("range") { range = Some(v.trim().to_string()); }
            if k.eq_ignore_ascii_case("if-none-match") { if_none = v.trim().to_string(); }
        }
    }
    let (path, qs) = match target.split_once('?') {
        Some((p, q)) => (p.to_string(), q.to_string()), None => (target.clone(), String::new()) };
    let path = http::dec(&path);
    let query = parse_query(&qs);

    if path == "/api/health" {
        json_resp(&mut sock, 200, &serde_json::json!({"ok": true, "app": "AdiPlay", "version": VERSION, "engine": "rust-native",
            "endpoints": ["/api/home", "/api/home-personal", "/api/charts", "/api/moods",
                "/api/search", "/api/suggest", "/api/next", "/api/related", "/api/browse",
                "/api/sponsorblock", "/api/lyrics", "/api/resolve", "/api/thumb",
                "/api/stream/<id>", "/api/prefetch/<id>", "/api/stream-debug/<id>"]}));
        return;
    }
    if let Some(vid) = path.strip_prefix("/api/stream/") {
        handle_stream(&mut sock, &vid.to_string(), &query, range);
        return;
    }
    if let Some(vid) = path.strip_prefix("/api/prefetch/") {
        let low = matches!(qget(&query, "q").to_lowercase().as_str(), "low" | "saver" | "64" | "1");
        let (st, v) = stream::handle_prefetch(vid, low, qget(&query, "t"), qget(&query, "a"));
        json_resp(&mut sock, st, &v);
        return;
    }
    if let Some(vid) = path.strip_prefix("/api/stream-debug/") {
        let low = matches!(qget(&query, "q").to_lowercase().as_str(), "low" | "saver" | "64" | "1");
        let exclude: Vec<String> = qget(&query, "x").split(',').map(|s| s.trim().to_uppercase())
            .filter(|s| !s.is_empty()).collect();
        let (st, v) = stream::handle_debug(vid, low, &exclude, qget(&query, "t"), qget(&query, "a"));
        json_resp(&mut sock, st, &v);
        return;
    }
    if path.starts_with("/api/") {
        match yt::handle(&path, &query) {
            Some((st, ctype, body)) => {
                // Canvas PiP butuh ACAO agar tidak tainted, persis server.js.
                let extra: &[(&str, String)] = if path == "/api/thumb" {
                    &[("Access-Control-Allow-Origin", "*".into()),
                      ("Cache-Control", "public, max-age=86400".into())]
                } else { &[] };
                respond(&mut sock, st, &ctype, &body, extra)
            }
            None => json_resp(&mut sock, 404, &serde_json::json!({"error": "not found"})),
        }
        return;
    }
    json_resp(&mut sock, 404, &serde_json::json!({"error": "not found"}));
}

pub fn start_server() -> u16 {
    // Port beda dari Electron (38473) agar berdampingan; fallback port bebas.
    let listener = match TcpListener::bind(("127.0.0.1", 38475))
        .or_else(|e| { slog(&format!("port 38475 gagal ({}), pakai port bebas", e));
            TcpListener::bind(("127.0.0.1", 0)) }) {
        Ok(l) => l,
        Err(e) => { slog(&format!("server lokal gagal bind: {}", e));
            show_error(&format!("Server lokal AdiPlay-Native gagal start: {}", e));
            std::process::exit(1); }
    };
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for conn in listener.incoming() {
            if let Ok(sock) = conn {
                std::thread::spawn(move || handle_conn(sock));
            }
        }
    });
    std::thread::spawn(|| { std::thread::sleep(std::time::Duration::from_millis(500)); stream::warm_visitor(); });
    port
}

