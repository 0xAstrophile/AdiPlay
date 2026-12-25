// Shared HTTP helpers (reqwest blocking; called from worker threads).
// Proxy sistem dari env dihormati reqwest secara bawaan, sama seperti
// Node/Electron; tanpa env proxy koneksi langsung. Sertifikat sistem
// dipakai (rustls-tls-native-roots) agar sama dengan Chromium.
use std::io::Read;
use std::sync::OnceLock;
use std::time::Duration;

pub struct Resp {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}
impl Resp {
    pub fn ok(&self) -> bool { (200..300).contains(&self.status) }
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str())
    }
    pub fn json(&self) -> Result<serde_json::Value, String> {
        serde_json::from_slice(&self.body).map_err(|e| e.to_string())
    }
    #[allow(dead_code)]
    pub fn text(&self) -> String { String::from_utf8_lossy(&self.body).into_owned() }
}

fn client() -> &'static reqwest::blocking::Client {
    static C: OnceLock<reqwest::blocking::Client> = OnceLock::new();
    C.get_or_init(|| reqwest::blocking::Client::builder()
        .connect_timeout(Duration::from_millis(5000))
        .redirect(reqwest::redirect::Policy::limited(5))
        .build().expect("http client"))
}

fn to_resp(r: reqwest::blocking::Response) -> Result<Resp, String> {
    let status = r.status().as_u16();
    let headers = r.headers().iter()
        .map(|(k, v)| (k.to_string(), v.to_str().unwrap_or("").to_string())).collect();
    let body = r.bytes().map_err(|e| e.to_string())?.to_vec();
    Ok(Resp { status, headers, body })
}

pub fn get(url: &str, headers: &[(&str, &str)], timeout_ms: u64) -> Result<Resp, String> {
    let mut req = client().get(url).timeout(Duration::from_millis(timeout_ms));
    for (k, v) in headers { req = req.header(*k, *v); }
    to_resp(req.send().map_err(|e| e.to_string())?)
}

pub fn post_json(url: &str, headers: &[(&str, &str)], body: &serde_json::Value, timeout_ms: u64) -> Result<Resp, String> {
    let mut req = client().post(url).timeout(Duration::from_millis(timeout_ms)).json(body);
    for (k, v) in headers { req = req.header(*k, *v); }
    to_resp(req.send().map_err(|e| e.to_string())?)
}

/// Streaming GET for the audio proxy: returns status, headers, reader.
pub fn get_stream(url: &str, headers: &[(&str, &str)], timeout_ms: u64)
    -> Result<(u16, Vec<(String, String)>, Box<dyn Read + Send>), String> {
    let mut req = client().get(url).timeout(Duration::from_millis(timeout_ms.max(60000)));
    for (k, v) in headers { req = req.header(*k, *v); }
    let r = req.send().map_err(|e| e.to_string())?;
    let status = r.status().as_u16();
    let headers = r.headers().iter()
        .map(|(k, v)| (k.to_string(), v.to_str().unwrap_or("").to_string())).collect();
    Ok((status, headers, Box::new(r)))
}

pub fn enc(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => out.push(b as char),
            _ => out.push_str(&format!("%{:02X}", b)),
        }
    }
    out
}
pub fn dec(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'%' if i + 2 < bytes.len() => {
                let h = std::str::from_utf8(&bytes[i + 1..i + 3]).unwrap_or("");
                if let Ok(v) = u8::from_str_radix(h, 16) { out.push(v); i += 3; continue; }
                out.push(bytes[i]); i += 1;
            }
            b'+' => { out.push(b' '); i += 1; }
            b => { out.push(b); i += 1; }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}
