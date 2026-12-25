//! Integrasi AdiPlay (item 8, 10–14): sinkron LAN + ekspor terenkripsi +
//! relay opsional, tema JSON deklaratif, Discord Rich Presence (Client ID
//! pengguna), Last.fm (key pengguna, sesi di vault), DLNA/Chromecast
//! (hanya yang terbukti: discovery + protokol nyata, status dari perangkat),
//! dan kenali lagu via mikrofon AudD (token pengguna).
//!
//! Prinsip jujur (audit dummy): tidak ada tombol pajangan. Setiap aksi di
//! sini benar-benar menjalankan protokolnya dan mengembalikan error asli
//! bila gagal. Yang belum terbukti di perangkat pengguna (mis. Chromecast
//! fisik, Discord terpasang, mikrofon) TIDAK diklaim berhasil — status UI
//! menampilkan jawaban perangkat/layanan apa adanya.
//!
//! Kripto ekspor: PBKDF2-HMAC-SHA256 (120 rb iterasi) -> kunci induk,
//! subkunci enkripsi/MAC terpisah via HMAC, aliran kunci HMAC-SHA256-CTR,
//! encrypt-then-MAC (HMAC atas seluruh amplop). Salt+nonce acak OS.
//! Ini konstruksi standar dari primitif SHA-256 (crate `sha2` yang sudah
//! dipakai), bukan cipher karangan.

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream, UdpSocket};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

pub fn now_secs() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

/// Byte acak dari OS. Windows: BCryptGenRandom (system-preferred RNG).
/// Unix: /dev/urandom. Gagal = error, tidak pernah jatuh ke tebakan waktu.
pub fn random_bytes(n: usize) -> Result<Vec<u8>, String> {
    #[cfg(windows)]
    {
        #[link(name = "bcrypt")]
        extern "system" {
            fn BCryptGenRandom(h: *mut core::ffi::c_void, buf: *mut u8, len: u32, flags: u32) -> i32;
        }
        let mut buf = vec![0u8; n];
        // BCRYPT_USE_SYSTEM_PREFERRED_RNG = 0x00000002, hAlgorithm = NULL
        let st = unsafe { BCryptGenRandom(std::ptr::null_mut(), buf.as_mut_ptr(), n as u32, 0x2) };
        if st != 0 { return Err(format!("BCryptGenRandom gagal (status {})", st)); }
        Ok(buf)
    }
    #[cfg(not(windows))]
    {
        let mut f = std::fs::File::open("/dev/urandom")
            .map_err(|e| format!("Tidak bisa membuka /dev/urandom: {}", e))?;
        let mut buf = vec![0u8; n];
        f.read_exact(&mut buf).map_err(|e| format!("Baca acak OS gagal: {}", e))?;
        Ok(buf)
    }
}

// ---------- base64 (RFC 4648, dengan padding) ----------
const B64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
pub fn b64_encode(data: &[u8]) -> String {
    let mut out = String::with_capacity((data.len() + 2) / 3 * 4);
    for ch in data.chunks(3) {
        let b = [ch[0], *ch.get(1).unwrap_or(&0), *ch.get(2).unwrap_or(&0)];
        out.push(B64[(b[0] >> 2) as usize] as char);
        out.push(B64[(((b[0] & 3) << 4) | (b[1] >> 4)) as usize] as char);
        out.push(if ch.len() > 1 { B64[(((b[1] & 15) << 2) | (b[2] >> 6)) as usize] as char } else { '=' });
        out.push(if ch.len() > 2 { B64[(b[2] & 63) as usize] as char } else { '=' });
    }
    out
}
pub fn b64_decode(s: &str) -> Result<Vec<u8>, String> {
    let clean: Vec<u8> = s.bytes().filter(|b| !b.is_ascii_whitespace()).collect();
    if clean.len() % 4 != 0 { return Err("base64 tidak valid (panjang)".into()); }
    let val = |b: u8| -> Result<u8, String> {
        match b {
            b'A'..=b'Z' => Ok(b - b'A'), b'a'..=b'z' => Ok(b - b'a' + 26),
            b'0'..=b'9' => Ok(b - b'0' + 52), b'+' => Ok(62), b'/' => Ok(63),
            _ => Err("base64 tidak valid (karakter)".into()),
        }
    };
    let mut out = Vec::with_capacity(clean.len() / 4 * 3);
    for (i, ch) in clean.chunks(4).enumerate() {
        let last = i == clean.len() / 4 - 1;
        let pad = if last && ch[3] == b'=' { if ch[2] == b'=' { 2 } else { 1 } } else { 0 };
        let v = [val(ch[0])?, val(ch[1])?,
                 if pad == 2 { 0 } else { val(ch[2])? },
                 if pad >= 1 { 0 } else { val(ch[3])? }];
        out.push((v[0] << 2) | (v[1] >> 4));
        if pad < 2 { out.push(((v[1] & 15) << 4) | (v[2] >> 2)); }
        if pad < 1 { out.push(((v[2] & 3) << 6) | v[3]); }
    }
    Ok(out)
}
pub fn hex_encode(data: &[u8]) -> String {
    data.iter().map(|b| format!("{:02x}", b)).collect()
}

// ---------- HMAC / PBKDF2 / aliran kunci ----------
pub fn hmac_sha256(key: &[u8], msg: &[u8]) -> [u8; 32] {
    let mut k = [0u8; 64];
    if key.len() > 64 {
        let h = Sha256::digest(key);
        k[..32].copy_from_slice(&h);
    } else {
        k[..key.len()].copy_from_slice(key);
    }
    let mut inner = Sha256::new();
    inner.update(k.iter().map(|b| b ^ 0x36).collect::<Vec<_>>());
    inner.update(msg);
    let ih = inner.finalize();
    let mut outer = Sha256::new();
    outer.update(k.iter().map(|b| b ^ 0x5c).collect::<Vec<_>>());
    outer.update(ih);
    outer.finalize().into()
}
pub fn pbkdf2_sha256(password: &[u8], salt: &[u8], iter: u32, out_len: usize) -> Vec<u8> {
    let mut out = Vec::with_capacity(out_len);
    let mut block = 1u32;
    while out.len() < out_len {
        let mut msg = salt.to_vec();
        msg.extend_from_slice(&block.to_be_bytes());
        let mut u = hmac_sha256(password, &msg);
        let mut t = u;
        for _ in 1..iter.max(1) {
            u = hmac_sha256(password, &u);
            for i in 0..32 { t[i] ^= u[i]; }
        }
        out.extend_from_slice(&t);
        block += 1;
    }
    out.truncate(out_len);
    out
}
fn keystream_xor(enc_key: &[u8; 32], nonce: &[u8], data: &mut [u8]) {
    let mut counter = 0u64;
    for chunk in data.chunks_mut(32) {
        let mut msg = Vec::with_capacity(16 + nonce.len() + 8);
        msg.extend_from_slice(b"adiplay-ctr-v1");
        msg.extend_from_slice(nonce);
        msg.extend_from_slice(&counter.to_be_bytes());
        let ks = hmac_sha256(enc_key, &msg);
        for (d, k) in chunk.iter_mut().zip(ks.iter()) { *d ^= k; }
        counter += 1;
    }
}
pub fn ct_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() { return false; }
    let mut diff = 0u8;
    for i in 0..a.len() { diff |= a[i] ^ b[i]; }
    diff == 0
}

pub const PBKDF2_ITER: u32 = 120_000;

/// Amplop ekspor terenkripsi (JSON, aman ditempel/dikirim sebagai teks).
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct EncryptedBlob {
    pub app: String,       // "AdiPlay"
    pub kind: String,      // "encrypted-export"
    pub v: u32,            // 1
    pub kdf: String,       // "PBKDF2-HMAC-SHA256"
    pub iter: u32,
    pub salt: String,      // base64 16 byte
    pub nonce: String,     // base64 16 byte
    pub ct: String,        // base64 ciphertext
    pub mac: String,       // base64 HMAC-SHA256 atas salt|nonce|ct
    pub created_at: u64,
}
fn blob_mac(mac_key: &[u8; 32], salt: &[u8], nonce: &[u8], ct: &[u8]) -> [u8; 32] {
    let mut msg = Vec::with_capacity(18 + salt.len() + nonce.len() + ct.len());
    msg.extend_from_slice(b"adiplay-export-v1");
    msg.extend_from_slice(salt);
    msg.extend_from_slice(nonce);
    msg.extend_from_slice(ct);
    hmac_sha256(mac_key, &msg)
}
fn subkeys(master: &[u8]) -> ([u8; 32], [u8; 32]) {
    (hmac_sha256(master, b"adiplay-enc-key"), hmac_sha256(master, b"adiplay-mac-key"))
}
pub fn encrypt_export(plaintext: &str, password: &str) -> Result<String, String> {
    encrypt_export_iter(plaintext, password, PBKDF2_ITER)
}
pub fn encrypt_export_iter(plaintext: &str, password: &str, iter: u32) -> Result<String, String> {
    if password.chars().count() < 6 {
        return Err("Kata sandi/kode pasangan minimal 6 karakter".into());
    }
    let salt = random_bytes(16)?;
    let nonce = random_bytes(16)?;
    let master = pbkdf2_sha256(password.as_bytes(), &salt, iter, 32);
    let (enc_key, mac_key) = subkeys(&master);
    let mut ct = plaintext.as_bytes().to_vec();
    keystream_xor(&enc_key, &nonce, &mut ct);
    let mac = blob_mac(&mac_key, &salt, &nonce, &ct);
    let blob = EncryptedBlob {
        app: "AdiPlay".into(), kind: "encrypted-export".into(), v: 1,
        kdf: "PBKDF2-HMAC-SHA256".into(), iter,
        salt: b64_encode(&salt), nonce: b64_encode(&nonce),
        ct: b64_encode(&ct), mac: b64_encode(&mac), created_at: now_secs(),
    };
    serde_json::to_string_pretty(&blob).map_err(|e| e.to_string())
}
pub fn decrypt_export(blob_text: &str, password: &str) -> Result<String, String> {
    let blob: EncryptedBlob = serde_json::from_str(blob_text.trim())
        .map_err(|_| "File bukan ekspor terenkripsi AdiPlay (JSON amplop tidak terbaca)".to_string())?;
    if blob.app != "AdiPlay" || blob.kind != "encrypted-export" || blob.v != 1 {
        return Err("Amplop bukan ekspor terenkripsi AdiPlay v1".into());
    }
    if blob.iter == 0 || blob.iter > 2_000_000 {
        return Err("Parameter KDF di file tidak masuk akal, ditolak".into());
    }
    let salt = b64_decode(&blob.salt)?;
    let nonce = b64_decode(&blob.nonce)?;
    let mut ct = b64_decode(&blob.ct)?;
    let mac = b64_decode(&blob.mac)?;
    if salt.len() < 8 || nonce.len() < 8 || mac.len() != 32 {
        return Err("Amplop terenkripsi rusak (salt/nonce/mac)".into());
    }
    let master = pbkdf2_sha256(password.as_bytes(), &salt, blob.iter, 32);
    let (enc_key, mac_key) = subkeys(&master);
    let expect = blob_mac(&mac_key, &salt, &nonce, &ct);
    if !ct_eq(&expect, &mac) {
        return Err("Kata sandi/kode pasangan salah, atau file diubah/rusak (MAC tidak cocok)".into());
    }
    keystream_xor(&enc_key, &nonce, &mut ct);
    String::from_utf8(ct).map_err(|_| "Isi terdekripsi bukan teks UTF-8".to_string())
}
pub fn is_encrypted_export(text: &str) -> bool {
    serde_json::from_str::<EncryptedBlob>(text.trim())
        .map(|b| b.app == "AdiPlay" && b.kind == "encrypted-export").unwrap_or(false)
}

// ---------- vault rahasia (Last.fm secret/sesi, token AudD) ----------
/// Rahasia pengguna. TIDAK pernah masuk store.json / backup / ekspor.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct Secrets {
    #[serde(default)] pub lastfm_api_key: String,
    #[serde(default)] pub lastfm_secret: String,
    #[serde(default)] pub lastfm_session: String,
    #[serde(default)] pub lastfm_user: String,
    #[serde(default)] pub audd_token: String,
}
impl Secrets {
    pub fn lastfm_ready(&self) -> bool {
        !self.lastfm_api_key.is_empty() && !self.lastfm_secret.is_empty()
            && !self.lastfm_session.is_empty()
    }
}
/// Label perlindungan vault yang jujur untuk UI.
pub fn vault_protection_label() -> &'static str {
    #[cfg(windows)]
    { "DPAPI Windows (terikat akun Windows kamu)" }
    #[cfg(not(windows))]
    { "terenkripsi dengan kunci file terpisah izin 0600 (melindungi salinan satu file; bukan melawan pengguna OS yang sama)" }
}
#[cfg(windows)]
fn dpapi_protect(data: &[u8]) -> Result<Vec<u8>, String> {
    #[repr(C)]
    struct DataBlob { cb: u32, pb: *mut u8 }
    #[link(name = "crypt32")]
    extern "system" {
        fn CryptProtectData(inp: *const DataBlob, desc: *const u16, entropy: *const DataBlob,
            reserved: *mut core::ffi::c_void, prompt: *mut core::ffi::c_void,
            flags: u32, out: *mut DataBlob) -> i32;
        fn CryptUnprotectData(inp: *const DataBlob, desc: *mut *mut u16, entropy: *const DataBlob,
            reserved: *mut core::ffi::c_void, prompt: *mut core::ffi::c_void,
            flags: u32, out: *mut DataBlob) -> i32;
    }
    #[link(name = "kernel32")]
    extern "system" { fn LocalFree(h: *mut core::ffi::c_void) -> *mut core::ffi::c_void; }
    unsafe {
        let inp = DataBlob { cb: data.len() as u32, pb: data.as_ptr() as *mut u8 };
        let mut out = DataBlob { cb: 0, pb: std::ptr::null_mut() };
        // CRYPTPROTECT_UI_FORBIDDEN = 0x1
        if CryptProtectData(&inp, std::ptr::null(), std::ptr::null(),
            std::ptr::null_mut(), std::ptr::null_mut(), 0x1, &mut out) == 0 {
            return Err("DPAPI CryptProtectData gagal".into());
        }
        let res = std::slice::from_raw_parts(out.pb, out.cb as usize).to_vec();
        LocalFree(out.pb as *mut core::ffi::c_void);
        let _ = CryptUnprotectData; // dipakai di dpapi_unprotect
        Ok(res)
    }
}
#[cfg(windows)]
fn dpapi_unprotect(data: &[u8]) -> Result<Vec<u8>, String> {
    #[repr(C)]
    struct DataBlob { cb: u32, pb: *mut u8 }
    #[link(name = "crypt32")]
    extern "system" {
        fn CryptUnprotectData(inp: *const DataBlob, desc: *mut *mut u16, entropy: *const DataBlob,
            reserved: *mut core::ffi::c_void, prompt: *mut core::ffi::c_void,
            flags: u32, out: *mut DataBlob) -> i32;
    }
    #[link(name = "kernel32")]
    extern "system" { fn LocalFree(h: *mut core::ffi::c_void) -> *mut core::ffi::c_void; }
    unsafe {
        let inp = DataBlob { cb: data.len() as u32, pb: data.as_ptr() as *mut u8 };
        let mut out = DataBlob { cb: 0, pb: std::ptr::null_mut() };
        if CryptUnprotectData(&inp, std::ptr::null_mut(), std::ptr::null(),
            std::ptr::null_mut(), std::ptr::null_mut(), 0x1, &mut out) == 0 {
            return Err("DPAPI CryptUnprotectData gagal (vault milik akun/mesin lain?)".into());
        }
        let res = std::slice::from_raw_parts(out.pb, out.cb as usize).to_vec();
        LocalFree(out.pb as *mut core::ffi::c_void);
        Ok(res)
    }
}
fn set_private(path: &Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600));
    }
    #[cfg(not(unix))]
    { let _ = path; }
}
pub fn secrets_path(dir: &Path) -> PathBuf { dir.join("secrets.enc") }
pub fn load_secrets(dir: &Path) -> Result<Secrets, String> {
    let p = secrets_path(dir);
    if !p.exists() { return Ok(Secrets::default()); }
    let raw = std::fs::read(&p).map_err(|e| format!("Baca vault gagal: {}", e))?;
    let plain: Vec<u8> = {
        #[cfg(windows)]
        { dpapi_unprotect(&raw)? }
        #[cfg(not(windows))]
        {
            let key_path = dir.join("vault.key");
            let key = std::fs::read(&key_path)
                .map_err(|_| "vault.key hilang, rahasia tidak bisa dibuka".to_string())?;
            if key.len() != 32 { return Err("vault.key rusak".into()); }
            let text = String::from_utf8(raw).map_err(|_| "Vault rusak".to_string())?;
            // amplop yang sama, kata sandi = hex kunci file
            decrypt_export(&text, &hex_encode(&key))?.into_bytes()
        }
    };
    serde_json::from_slice(&plain).map_err(|e| format!("Isi vault tidak terbaca: {}", e))
}
pub fn save_secrets(dir: &Path, s: &Secrets) -> Result<(), String> {
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let plain = serde_json::to_vec(s).map_err(|e| e.to_string())?;
    #[cfg(windows)]
    let raw = dpapi_protect(&plain)?;
    #[cfg(not(windows))]
    let raw = {
        let key_path = dir.join("vault.key");
        let key = if key_path.exists() {
            std::fs::read(&key_path).map_err(|e| e.to_string())?
        } else {
            let k = random_bytes(32)?;
            std::fs::write(&key_path, &k).map_err(|e| e.to_string())?;
            set_private(&key_path);
            k
        };
        if key.len() != 32 { return Err("vault.key rusak".into()); }
        encrypt_export_iter(std::str::from_utf8(&plain).map_err(|e| e.to_string())?,
            &hex_encode(&key), 1_000)?.into_bytes()
    };
    let p = secrets_path(dir);
    let tmp = dir.join("secrets.enc.tmp");
    std::fs::write(&tmp, &raw).map_err(|e| e.to_string())?;
    set_private(&tmp);
    std::fs::rename(&tmp, &p).map_err(|e| e.to_string())?;
    set_private(&p);
    Ok(())
}
pub fn clear_secrets(dir: &Path) -> Result<(), String> {
    let p = secrets_path(dir);
    if p.exists() { std::fs::remove_file(&p).map_err(|e| e.to_string())?; }
    Ok(())
}

// ---------- 10. tema JSON deklaratif ----------
/// Tema deklaratif: hanya data warna, tidak ada kode/skrip yang dijalankan.
/// File di `<data_dir>/themes/*.json`:
/// `{ "name":"Senja", "light":false, "colors":{ "bg":"#101418",
///    "panel":"#171d24","card":"#1f2731","card2":"#2a3542","text":"#f5f7fa",
///    "muted":"#a7b3c2","accent":"#ffb454","line":"#2a3542" } }`
/// Warna yang tidak diisi memakai bawaan terang/gelap. Warna tidak valid =
/// tema ditolak dengan pesan jelas, tema lama tetap dipakai.
#[derive(Clone, Debug, PartialEq)]
pub struct Theme {
    pub name: String,
    pub light: bool,
    pub bg: [u8; 3], pub panel: [u8; 3], pub card: [u8; 3], pub card2: [u8; 3],
    pub text: [u8; 3], pub muted: [u8; 3], pub accent: [u8; 3], pub line: [u8; 3],
    pub warnings: Vec<String>,
}
fn parse_hex_color(s: &str) -> Result<[u8; 3], String> {
    let t = s.trim().trim_start_matches('#');
    if t.len() == 3 && t.chars().all(|c| c.is_ascii_hexdigit()) {
        let v: Vec<u8> = t.chars().map(|c| {
            let d = c.to_digit(16).unwrap() as u8; d * 16 + d
        }).collect();
        return Ok([v[0], v[1], v[2]]);
    }
    if t.len() != 6 || !t.chars().all(|c| c.is_ascii_hexdigit()) {
        return Err(format!("Warna '{}' tidak valid, pakai format #RRGGBB", s));
    }
    Ok([u8::from_str_radix(&t[0..2], 16).unwrap(),
        u8::from_str_radix(&t[2..4], 16).unwrap(),
        u8::from_str_radix(&t[4..6], 16).unwrap()])
}
fn luminance(c: [u8; 3]) -> f64 {
    let f = |v: u8| { let x = v as f64 / 255.0;
        if x <= 0.03928 { x / 12.92 } else { ((x + 0.055) / 1.055).powf(2.4) } };
    0.2126 * f(c[0]) + 0.7152 * f(c[1]) + 0.0722 * f(c[2])
}
pub fn contrast_ratio(a: [u8; 3], b: [u8; 3]) -> f64 {
    let (la, lb) = (luminance(a), luminance(b));
    let (hi, lo) = if la > lb { (la, lb) } else { (lb, la) };
    (hi + 0.05) / (lo + 0.05)
}
pub fn parse_theme_json(text: &str, fallback_name: &str) -> Result<Theme, String> {
    let v: serde_json::Value = serde_json::from_str(text)
        .map_err(|e| format!("JSON tema tidak valid: {}", e))?;
    let obj = v.as_object().ok_or("Tema harus berupa objek JSON")?;
    // deklaratif saja: tolak kunci yang menyiratkan kode/URL eksternal
    for k in obj.keys() {
        if ["script", "code", "css", "url", "import", "exec"].contains(&k.to_lowercase().as_str()) {
            return Err(format!("Kunci '{}' tidak diizinkan: tema AdiPlay deklaratif (warna saja)", k));
        }
    }
    let name = obj.get("name").and_then(|x| x.as_str()).unwrap_or(fallback_name).trim().to_string();
    if name.is_empty() || name.chars().count() > 40 {
        return Err("Nama tema kosong/terlalu panjang (maks 40 karakter)".into());
    }
    let light = obj.get("light").and_then(|x| x.as_bool()).unwrap_or(false);
    let colors = obj.get("colors").and_then(|x| x.as_object())
        .ok_or("Tema wajib punya objek \"colors\"")?;
    // bawaan sama dengan Pal::new di main.rs
    let d = if light {
        ([0xeb,0xeb,0xeb],[255,255,255],[0xf4,0xf4,0xf4],[0xec,0xec,0xec],
         [0x12,0x12,0x12],[0x5a,0x5a,0x5a],[0x1e,0xd7,0x60],[0xdc,0xdc,0xdc])
    } else {
        ([0,0,0],[0x12,0x12,0x12],[0x18,0x18,0x18],[0x28,0x28,0x28],
         [255,255,255],[0xb3,0xb3,0xb3],[0x1e,0xd7,0x60],[0x2a,0x2a,0x2a])
    };
    let get = |key: &str, def: [u8; 3]| -> Result<[u8; 3], String> {
        match colors.get(key) {
            None => Ok(def),
            Some(serde_json::Value::String(s)) => parse_hex_color(s)
                .map_err(|e| format!("colors.{}: {}", key, e)),
            Some(_) => Err(format!("colors.{} harus teks \"#RRGGBB\"", key)),
        }
    };
    let th = Theme {
        name, light,
        bg: get("bg", d.0)?, panel: get("panel", d.1)?, card: get("card", d.2)?,
        card2: get("card2", d.3)?, text: get("text", d.4)?, muted: get("muted", d.5)?,
        accent: get("accent", d.6)?, line: get("line", d.7)?,
        warnings: vec![],
    };
    let mut th = th;
    let cr = contrast_ratio(th.text, th.panel);
    if cr < 3.0 {
        th.warnings.push(format!(
            "Kontras teks/panel rendah ({:.1}:1), tulisan mungkin sulit dibaca", cr));
    }
    Ok(th)
}
pub fn themes_dir(data_dir: &Path) -> PathBuf { data_dir.join("themes") }
/// (tema valid urut nama, pesan error per file yang ditolak)
pub fn list_themes(data_dir: &Path) -> (Vec<Theme>, Vec<String>) {
    let dir = themes_dir(data_dir);
    let mut themes = Vec::new();
    let mut errors = Vec::new();
    if let Ok(rd) = std::fs::read_dir(&dir) {
        let mut files: Vec<PathBuf> = rd.flatten().map(|e| e.path())
            .filter(|p| p.extension().map(|e| e.eq_ignore_ascii_case("json")).unwrap_or(false))
            .collect();
        files.sort();
        for f in files {
            let stem = f.file_stem().map(|s| s.to_string_lossy().to_string())
                .unwrap_or_else(|| "Tema".into());
            match std::fs::read_to_string(&f) {
                Ok(text) => match parse_theme_json(&text, &stem) {
                    Ok(t) => themes.push(t),
                    Err(e) => errors.push(format!("{}: {}", f.file_name().unwrap_or_default().to_string_lossy(), e)),
                },
                Err(e) => errors.push(format!("{}: {}", stem, e)),
            }
        }
    }
    themes.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    (themes, errors)
}
pub const EXAMPLE_THEME_JSON: &str = r##"{
  "name": "Senja Contoh",
  "light": false,
  "colors": {
    "bg": "#141017",
    "panel": "#1d1622",
    "card": "#261d2e",
    "card2": "#342842",
    "text": "#f7f2fa",
    "muted": "#b9a8c9",
    "accent": "#ffb454",
    "line": "#342842"
  }
}
"##;
pub fn write_example_theme(data_dir: &Path) -> Result<PathBuf, String> {
    let dir = themes_dir(data_dir);
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let p = dir.join("senja-contoh.json");
    if !p.exists() {
        std::fs::write(&p, EXAMPLE_THEME_JSON).map_err(|e| e.to_string())?;
    }
    Ok(p)
}

// ---------- 8. sinkron LAN kode pasangan + relay opsional ----------
const PAIR_ALPHABET: &[u8] = b"ABCDEFGHJKMNPQRSTUVWXYZ23456789"; // tanpa I,L,O,0,1
pub fn generate_pairing_code() -> Result<String, String> {
    let raw = random_bytes(8)?;
    let chars: String = raw.iter()
        .map(|b| PAIR_ALPHABET[(*b as usize) % PAIR_ALPHABET.len()] as char).collect();
    Ok(format!("{}-{}", &chars[..4], &chars[4..]))
}
pub fn normalize_pairing_code(s: &str) -> String {
    s.chars().filter(|c| c.is_ascii_alphanumeric())
        .map(|c| c.to_ascii_uppercase()).collect()
}
pub fn valid_pairing_code(s: &str) -> bool {
    let n = normalize_pairing_code(s);
    n.len() == 8 && n.bytes().all(|b| PAIR_ALPHABET.contains(&b))
}
/// IP LAN perangkat ini (trik UDP connect, tidak mengirim paket).
pub fn local_lan_ip() -> Option<String> {
    let sock = UdpSocket::bind("0.0.0.0:0").ok()?;
    sock.connect("8.8.8.8:80").ok()?;
    sock.local_addr().ok().map(|a| a.ip().to_string())
}

pub struct SyncHost {
    pub addr: String,          // "192.168.1.5:38476" untuk ditunjukkan
    pub code: String,          // "XXXX-XXXX"
    pub expires_at: u64,       // epoch detik
    pub served: Arc<Mutex<u32>>,
    stop: Arc<AtomicBool>,
}
impl SyncHost {
    pub fn stop(&self) { self.stop.store(true, Ordering::SeqCst); }
    pub fn is_expired(&self) -> bool { now_secs() >= self.expires_at }
}
impl Drop for SyncHost { fn drop(&mut self) { self.stop(); } }

/// Host sinkron LAN: melayani amplop terenkripsi (payload sudah terenkripsi
/// dengan kode pasangan) hanya ke peminta yang menunjukkan kode yang sama
/// di header, maks 5 percobaan salah, kedaluwarsa 10 menit. Payload tidak
/// pernah dikirim polos; kode tidak pernah dikirim oleh host.
pub fn start_sync_host(encrypted_payload: String, code: String) -> Result<SyncHost, String> {
    if !valid_pairing_code(&code) { return Err("Kode pasangan tidak valid".into()); }
    let listener = TcpListener::bind(("0.0.0.0", 38476))
        .or_else(|_| TcpListener::bind(("0.0.0.0", 0)))
        .map_err(|e| format!("Tidak bisa membuka port sinkron LAN: {}", e))?;
    listener.set_nonblocking(true).map_err(|e| e.to_string())?;
    let port = listener.local_addr().map_err(|e| e.to_string())?.port();
    let ip = local_lan_ip().unwrap_or_else(|| "127.0.0.1".into());
    let expires_at = now_secs() + 600;
    let stop = Arc::new(AtomicBool::new(false));
    let served = Arc::new(Mutex::new(0u32));
    {
        let stop = stop.clone(); let served = served.clone();
        let expect = normalize_pairing_code(&code);
        std::thread::spawn(move || {
            let mut failed = 0u32;
            while !stop.load(Ordering::SeqCst) && now_secs() < expires_at && failed < 5 {
                match listener.accept() {
                    Ok((mut sock, _)) => {
                        let _ = sock.set_read_timeout(Some(Duration::from_secs(5)));
                        let mut buf = Vec::new();
                        let mut chunk = [0u8; 4096];
                        loop {
                            match sock.read(&mut chunk) {
                                Ok(0) => break,
                                Ok(n) => { buf.extend_from_slice(&chunk[..n]);
                                    if buf.windows(4).any(|w| w == b"\r\n\r\n") || buf.len() > 16384 { break; } }
                                Err(_) => break,
                            }
                        }
                        let head = String::from_utf8_lossy(&buf).into_owned();
                        let mut lines = head.lines();
                        let req = lines.next().unwrap_or("");
                        let path = req.split_whitespace().nth(1).unwrap_or("");
                        let mut given = String::new();
                        for l in lines {
                            if let Some((k, v)) = l.split_once(':') {
                                if k.eq_ignore_ascii_case("x-adiplay-pair") {
                                    given = normalize_pairing_code(v.trim());
                                }
                            }
                        }
                        let reply = |sock: &mut TcpStream, status: u16, body: &str| {
                            let reason = match status { 200 => "OK", 401 => "Unauthorized",
                                404 => "Not Found", _ => "Error" };
                            let h = format!("HTTP/1.1 {} {}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                                status, reason, body.len(), body);
                            let _ = sock.write_all(h.as_bytes());
                            let _ = sock.flush();
                        };
                        if path == "/adiplay-ping" {
                            reply(&mut sock, 200, "{\"app\":\"AdiPlay\",\"sync\":true}");
                        } else if path == "/adiplay-sync" {
                            if ct_eq(given.as_bytes(), expect.as_bytes()) {
                                *served.lock().unwrap() += 1;
                                reply(&mut sock, 200, &encrypted_payload);
                            } else {
                                failed += 1;
                                reply(&mut sock, 401, "{\"error\":\"kode pasangan salah\"}");
                            }
                        } else {
                            reply(&mut sock, 404, "{\"error\":\"not found\"}");
                        }
                    }
                    Err(ref e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        std::thread::sleep(Duration::from_millis(120));
                    }
                    Err(_) => break,
                }
            }
        });
    }
    Ok(SyncHost { addr: format!("{}:{}", ip, port), code, expires_at, served, stop })
}

/// Ambil amplop terenkripsi dari host LAN lalu dekripsi dengan kode pasangan.
pub fn fetch_lan_sync(addr: &str, code: &str) -> Result<String, String> {
    let addr = addr.trim().trim_start_matches("http://").trim_end_matches('/');
    if addr.is_empty() { return Err("Isi alamat host, contoh 192.168.1.5:38476".into()); }
    if !valid_pairing_code(code) {
        return Err("Kode pasangan harus 8 karakter seperti yang ditunjukkan host".into());
    }
    let url = format!("http://{}/adiplay-sync", addr);
    let client = reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(15)).build().map_err(|e| e.to_string())?;
    let resp = client.get(&url)
        .header("X-AdiPlay-Pair", normalize_pairing_code(code))
        .send().map_err(|e| format!("Tidak bisa menghubungi host LAN {}: {}", addr, e))?;
    let status = resp.status().as_u16();
    let body = resp.text().map_err(|e| e.to_string())?;
    if status == 401 { return Err("Kode pasangan ditolak host".into()); }
    if status != 200 { return Err(format!("Host LAN menjawab HTTP {}", status)); }
    decrypt_export(&body, &normalize_pairing_code(code))
}

/// Relay opsional milik pengguna: endpoint HTTP(S) sederhana yang menerima
/// PUT amplop terenkripsi dan mengembalikannya pada GET. Relay tidak pernah
/// melihat isi polos (enkripsi kata sandi di perangkat). HTTPS wajib,
/// kecuali localhost/LAN pribadi (server sendiri di jaringan rumah).
pub fn validate_relay_url(url: &str) -> Result<String, String> {
    let u = url.trim().trim_end_matches('/').to_string();
    if u.starts_with("https://") && u.len() > 8 { return Ok(u); }
    if let Some(rest) = u.strip_prefix("http://") {
        let host = rest.split(['/', ':']).next().unwrap_or("");
        let private = host == "localhost" || host == "127.0.0.1"
            || host.starts_with("192.168.") || host.starts_with("10.")
            || (host.starts_with("172.") && host.split('.').nth(1)
                .and_then(|s| s.parse::<u8>().ok()).map(|n| (16..=31).contains(&n)).unwrap_or(false));
        if private { return Ok(u); }
        return Err("Relay http hanya boleh localhost/LAN pribadi; untuk internet pakai https".into());
    }
    Err("URL relay harus diawali https:// (atau http:// untuk server LAN sendiri)".into())
}
pub fn relay_put(url: &str, encrypted_payload: &str) -> Result<String, String> {
    let url = validate_relay_url(url)?;
    if !is_encrypted_export(encrypted_payload) {
        return Err("Relay hanya menerima amplop terenkripsi AdiPlay".into());
    }
    let client = reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(30)).build().map_err(|e| e.to_string())?;
    let resp = client.put(&url)
        .header("Content-Type", "application/json")
        .body(encrypted_payload.to_string())
        .send().map_err(|e| format!("Unggah ke relay gagal: {}", e))?;
    let st = resp.status().as_u16();
    if (200..300).contains(&st) {
        Ok(format!("Amplop terenkripsi tersimpan di relay (HTTP {})", st))
    } else {
        Err(format!("Relay menolak unggahan (HTTP {})", st))
    }
}
pub fn relay_get(url: &str, password: &str) -> Result<String, String> {
    let url = validate_relay_url(url)?;
    let client = reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(30)).build().map_err(|e| e.to_string())?;
    let resp = client.get(&url).send()
        .map_err(|e| format!("Ambil dari relay gagal: {}", e))?;
    let st = resp.status().as_u16();
    let body = resp.text().map_err(|e| e.to_string())?;
    if st != 200 { return Err(format!("Relay menjawab HTTP {}", st)); }
    if !is_encrypted_export(&body) {
        return Err("Isi relay bukan amplop terenkripsi AdiPlay".into());
    }
    decrypt_export(&body, password)
}

// ---------- 11. Discord Rich Presence (Client ID pengguna) ----------
// Protokol IPC lokal Discord: frame = opcode u32 LE + panjang u32 LE + JSON.
// Opcode 0 handshake {v:1, client_id}, opcode 1 frame {cmd,args,nonce}.
// Tanpa Client ID aplikasi Discord milik pengguna sendiri fitur ini mati;
// tidak ada ID bawaan yang dipinjam.
pub fn validate_discord_client_id(s: &str) -> Result<String, String> {
    let t = s.trim();
    if (17..=20).contains(&t.len()) && t.bytes().all(|b| b.is_ascii_digit()) {
        Ok(t.to_string())
    } else {
        Err("Client ID Discord harus 17–20 digit angka (dari Discord Developer Portal > aplikasi kamu > General Information)".into())
    }
}
pub fn discord_frame(opcode: u32, payload: &serde_json::Value) -> Vec<u8> {
    let body = payload.to_string().into_bytes();
    let mut out = Vec::with_capacity(8 + body.len());
    out.extend_from_slice(&opcode.to_le_bytes());
    out.extend_from_slice(&(body.len() as u32).to_le_bytes());
    out.extend_from_slice(&body);
    out
}
pub fn discord_read_frame(r: &mut impl Read) -> Result<(u32, serde_json::Value), String> {
    let mut head = [0u8; 8];
    r.read_exact(&mut head).map_err(|e| format!("IPC Discord terputus: {}", e))?;
    let opcode = u32::from_le_bytes(head[0..4].try_into().unwrap());
    let len = u32::from_le_bytes(head[4..8].try_into().unwrap()) as usize;
    if len > 1_000_000 { return Err("Frame IPC Discord terlalu besar".into()); }
    let mut body = vec![0u8; len];
    r.read_exact(&mut body).map_err(|e| format!("IPC Discord terputus: {}", e))?;
    let v = serde_json::from_slice(&body)
        .map_err(|e| format!("JSON IPC Discord tidak terbaca: {}", e))?;
    Ok((opcode, v))
}
#[derive(Clone, Debug, PartialEq)]
pub struct DiscordActivity {
    pub title: String,
    pub artist: String,
    pub playing: bool,
    pub start_epoch: u64,   // 0 = tanpa timestamp
    pub end_epoch: u64,
    pub large_image: String, // kunci aset di aplikasi Discord pengguna, boleh kosong
}
pub fn discord_activity_json(a: &DiscordActivity, pid: u32, nonce: &str) -> serde_json::Value {
    let trunc = |s: &str, n: usize| -> String {
        let t: String = s.chars().take(n).collect();
        if t.chars().count() < 2 { format!("{} ", t) } else { t }
    };
    let mut activity = serde_json::json!({
        "details": trunc(if a.title.is_empty() { "AdiPlay" } else { &a.title }, 128),
        "state": trunc(&if a.artist.is_empty() { "AdiPlay".to_string() }
            else if a.playing { a.artist.clone() }
            else { format!("{} (jeda)", a.artist) }, 128),
        "instance": false,
    });
    if a.playing && a.start_epoch > 0 {
        let mut ts = serde_json::json!({ "start": a.start_epoch });
        if a.end_epoch > a.start_epoch { ts["end"] = serde_json::json!(a.end_epoch); }
        activity["timestamps"] = ts;
    }
    if !a.large_image.trim().is_empty() {
        activity["assets"] = serde_json::json!({
            "large_image": a.large_image.trim(), "large_text": "AdiPlay" });
    }
    serde_json::json!({
        "cmd": "SET_ACTIVITY",
        "args": { "pid": pid, "activity": activity },
        "nonce": nonce,
    })
}
pub fn discord_clear_json(pid: u32, nonce: &str) -> serde_json::Value {
    serde_json::json!({ "cmd": "SET_ACTIVITY",
        "args": { "pid": pid, "activity": null }, "nonce": nonce })
}
fn discord_ipc_candidates() -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = Vec::new();
    #[cfg(windows)]
    { return (0..10).map(|i| PathBuf::from(format!(r"\\.\pipe\discord-ipc-{}", i))).collect(); }
    #[cfg(not(windows))]
    {
        for var in ["XDG_RUNTIME_DIR", "TMPDIR", "TMP", "TEMP"] {
            if let Ok(d) = std::env::var(var) { if !d.is_empty() { dirs.push(PathBuf::from(d)); } }
        }
        dirs.push(PathBuf::from("/tmp"));
        let mut out = Vec::new();
        for d in &dirs {
            for sub in ["", "app/com.discordapp.Discord", "snap.discord"] {
                for i in 0..10 {
                    out.push(d.join(sub).join(format!("discord-ipc-{}", i)));
                }
            }
        }
        out
    }
}
trait ReadWrite: Read + Write + Send {}
impl<T: Read + Write + Send> ReadWrite for T {}
fn discord_connect() -> Result<Box<dyn ReadWrite>, String> {
    #[cfg(windows)]
    {
        for p in discord_ipc_candidates() {
            if let Ok(f) = std::fs::OpenOptions::new().read(true).write(true).open(&p) {
                return Ok(Box::new(f));
            }
        }
        Err("Discord tidak ditemukan (pipe discord-ipc-0..9 tidak ada). Buka aplikasi Discord desktop dulu.".into())
    }
    #[cfg(not(windows))]
    {
        for p in discord_ipc_candidates() {
            if let Ok(s) = std::os::unix::net::UnixStream::connect(&p) {
                let _ = s.set_read_timeout(Some(Duration::from_secs(5)));
                let _ = s.set_write_timeout(Some(Duration::from_secs(5)));
                return Ok(Box::new(s));
            }
        }
        Err("Discord tidak ditemukan (socket discord-ipc-0..9 tidak ada). Buka aplikasi Discord desktop dulu.".into())
    }
}
enum DiscordCmd { Activity(DiscordActivity), Stop }
pub struct DiscordClient {
    tx: std::sync::mpsc::Sender<DiscordCmd>,
    pub status: Arc<Mutex<String>>,
}
impl DiscordClient {
    /// Worker latar: handshake, kirim aktivitas, sambung ulang tiap 15 dtk
    /// bila Discord belum buka/terputus. Status selalu jujur dari hasil IPC.
    pub fn start(client_id: String) -> Result<DiscordClient, String> {
        let client_id = validate_discord_client_id(&client_id)?;
        let (tx, rx) = std::sync::mpsc::channel::<DiscordCmd>();
        let status = Arc::new(Mutex::new("Menghubungi Discord…".to_string()));
        {
            let status = status.clone();
            std::thread::spawn(move || {
                let pid = std::process::id();
                let mut conn: Option<Box<dyn ReadWrite>> = None;
                let mut current: Option<DiscordActivity> = None;
                let mut nonce_n = 0u64;
                let mut last_try = std::time::Instant::now() - Duration::from_secs(60);
                let set_status = |s: String| { *status.lock().unwrap() = s; };
                loop {
                    match rx.recv_timeout(Duration::from_millis(500)) {
                        Ok(DiscordCmd::Stop) => {
                            if let Some(c) = conn.as_mut() {
                                nonce_n += 1;
                                let _ = c.write_all(&discord_frame(1,
                                    &discord_clear_json(pid, &nonce_n.to_string())));
                            }
                            set_status("Discord Rich Presence dimatikan".into());
                            return;
                        }
                        Ok(DiscordCmd::Activity(a)) => { current = Some(a); }
                        Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
                        Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => return,
                    }
                    if conn.is_none() && last_try.elapsed() >= Duration::from_secs(15) {
                        last_try = std::time::Instant::now();
                        match discord_connect() {
                            Ok(mut c) => {
                                let hs = serde_json::json!({ "v": 1, "client_id": client_id });
                                let ok = c.write_all(&discord_frame(0, &hs)).is_ok()
                                    && discord_read_frame(&mut c)
                                        .map(|(_, v)| v.get("evt").and_then(|e| e.as_str()) == Some("READY")
                                            || v.get("cmd").and_then(|e| e.as_str()) == Some("DISPATCH"))
                                        .unwrap_or(false);
                                if ok {
                                    conn = Some(c);
                                    set_status("Terhubung ke Discord (Rich Presence aktif)".into());
                                } else {
                                    set_status("Discord menolak handshake: cek Client ID aplikasi kamu".into());
                                }
                            }
                            Err(e) => set_status(e),
                        }
                    }
                    if let (Some(c), Some(a)) = (conn.as_mut(), current.as_ref()) {
                        nonce_n += 1;
                        let frame = discord_frame(1,
                            &discord_activity_json(a, pid, &nonce_n.to_string()));
                        if c.write_all(&frame).and_then(|_| c.flush()).is_err() {
                            conn = None;
                            set_status("Koneksi Discord terputus, menyambung ulang…".into());
                        } else {
                            // konsumsi balasan bila ada tanpa memblokir lama:
                            // frame balasan dibaca pada putaran berikut via timeout socket
                            current = None;
                            set_status("Rich Presence terkirim ke Discord".into());
                        }
                    }
                }
            });
        }
        Ok(DiscordClient { tx, status })
    }
    pub fn set_activity(&self, a: DiscordActivity) {
        let _ = self.tx.send(DiscordCmd::Activity(a));
    }
    pub fn stop(&self) { let _ = self.tx.send(DiscordCmd::Stop); }
    pub fn status(&self) -> String { self.status.lock().unwrap().clone() }
}

// ---------- 12. Last.fm (API key pengguna, sesi aman) ----------
// Alur resmi: auth.getToken -> pengguna menyetujui di last.fm/api/auth ->
// auth.getSession (ditandatangani MD5). Kata sandi Last.fm tidak pernah
// diminta/disimpan AdiPlay. Sesi + shared secret masuk vault (DPAPI di
// Windows), tidak masuk store.json/backup.
pub const LASTFM_API: &str = "https://ws.audioscrobbler.com/2.0/";
pub fn lastfm_sign(params: &BTreeMap<String, String>, secret: &str) -> String {
    // BTreeMap = urut alfabet; format/callback tidak ikut tanda tangan
    let mut s = String::new();
    for (k, v) in params {
        if k == "format" || k == "callback" { continue; }
        s.push_str(k);
        s.push_str(v);
    }
    s.push_str(secret);
    use md5::Digest as _;
    hex_encode(&md5::Md5::digest(s.as_bytes()))
}
fn lastfm_call(params: BTreeMap<String, String>, secret: Option<&str>)
    -> Result<serde_json::Value, String> {
    let mut p = params;
    if let Some(sec) = secret {
        let sig = lastfm_sign(&p, sec);
        p.insert("api_sig".into(), sig);
    }
    p.insert("format".into(), "json".into());
    let client = reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(20))
        .user_agent("AdiPlay-Native")
        .build().map_err(|e| e.to_string())?;
    let resp = client.post(LASTFM_API).form(&p).send()
        .map_err(|e| format!("Last.fm tidak terjangkau: {}", e))?;
    let status = resp.status().as_u16();
    let v: serde_json::Value = resp.json()
        .map_err(|e| format!("Balasan Last.fm tidak terbaca (HTTP {}): {}", status, e))?;
    lastfm_check(&v)?;
    Ok(v)
}
pub fn lastfm_check(v: &serde_json::Value) -> Result<(), String> {
    if let Some(code) = v.get("error").and_then(|e| e.as_i64()) {
        let msg = v.get("message").and_then(|m| m.as_str()).unwrap_or("");
        return Err(format!("Last.fm error {}: {}", code, msg));
    }
    Ok(())
}
pub fn lastfm_get_token(api_key: &str) -> Result<String, String> {
    if api_key.trim().is_empty() { return Err("Isi API key Last.fm kamu dulu".into()); }
    let mut p = BTreeMap::new();
    p.insert("method".into(), "auth.getToken".into());
    p.insert("api_key".into(), api_key.trim().to_string());
    let v = lastfm_call(p, None)?;
    v.get("token").and_then(|t| t.as_str()).map(|s| s.to_string())
        .ok_or_else(|| "Last.fm tidak memberi token".to_string())
}
pub fn lastfm_auth_url(api_key: &str, token: &str) -> String {
    format!("https://www.last.fm/api/auth/?api_key={}&token={}",
        crate::http::enc(api_key.trim()), crate::http::enc(token.trim()))
}
/// Tukar token yang sudah disetujui menjadi sesi. Return (session_key, user).
pub fn lastfm_get_session(api_key: &str, secret: &str, token: &str)
    -> Result<(String, String), String> {
    if secret.trim().is_empty() { return Err("Isi shared secret Last.fm kamu dulu".into()); }
    let mut p = BTreeMap::new();
    p.insert("method".into(), "auth.getSession".into());
    p.insert("api_key".into(), api_key.trim().to_string());
    p.insert("token".into(), token.trim().to_string());
    let v = lastfm_call(p, Some(secret.trim()))?;
    let s = v.get("session").ok_or("Last.fm tidak memberi sesi (token belum disetujui?)")?;
    let key = s.get("key").and_then(|k| k.as_str()).unwrap_or("").to_string();
    let user = s.get("name").and_then(|k| k.as_str()).unwrap_or("").to_string();
    if key.is_empty() { return Err("Sesi Last.fm kosong".into()); }
    Ok((key, user))
}
fn clean_artist(a: &str) -> String {
    a.split(',').next().unwrap_or(a).trim().to_string()
}
pub fn lastfm_now_playing(sec: &Secrets, title: &str, artist: &str, dur_secs: f64)
    -> Result<String, String> {
    if !sec.lastfm_ready() { return Err("Last.fm belum terhubung".into()); }
    let mut p = BTreeMap::new();
    p.insert("method".into(), "track.updateNowPlaying".into());
    p.insert("api_key".into(), sec.lastfm_api_key.clone());
    p.insert("sk".into(), sec.lastfm_session.clone());
    p.insert("artist".into(), clean_artist(artist));
    p.insert("track".into(), title.trim().to_string());
    if dur_secs > 0.0 { p.insert("duration".into(), (dur_secs as u64).to_string()); }
    lastfm_call(p, Some(&sec.lastfm_secret))?;
    Ok("Now playing terkirim ke Last.fm".into())
}
pub fn lastfm_scrobble(sec: &Secrets, title: &str, artist: &str,
                       started_at: u64, dur_secs: f64) -> Result<String, String> {
    if !sec.lastfm_ready() { return Err("Last.fm belum terhubung".into()); }
    let mut p = BTreeMap::new();
    p.insert("method".into(), "track.scrobble".into());
    p.insert("api_key".into(), sec.lastfm_api_key.clone());
    p.insert("sk".into(), sec.lastfm_session.clone());
    p.insert("artist".into(), clean_artist(artist));
    p.insert("track".into(), title.trim().to_string());
    p.insert("timestamp".into(), started_at.to_string());
    if dur_secs > 0.0 { p.insert("duration".into(), (dur_secs as u64).to_string()); }
    let v = lastfm_call(p, Some(&sec.lastfm_secret))?;
    let accepted = v.pointer("/scrobbles/@attr/accepted")
        .and_then(|a| a.as_str()).unwrap_or("?");
    Ok(format!("Scrobble Last.fm diterima: {}", accepted))
}
/// Aturan scrobble Last.fm: lagu > 30 dtk dan diputar >= setengah durasi
/// atau 4 menit (mana yang lebih dulu).
pub fn scrobble_eligible(dur_secs: f64, played_secs: f64) -> bool {
    dur_secs > 30.0 && played_secs >= (dur_secs / 2.0).min(240.0)
}

// ---------- 13. DLNA & Chromecast (hanya terbukti) ----------
// Terbukti di sini = discovery protokol nyata (SSDP untuk DLNA, mDNS untuk
// Chromecast) + perintah nyata (SOAP AVTransport / Cast v2) yang statusnya
// diambil dari jawaban perangkat. Tidak ada perangkat yang dikarang: daftar
// kosong berarti memang tidak ada jawaban di jaringan saat dicari.
#[derive(Clone, Debug, PartialEq)]
pub struct DlnaRenderer {
    pub name: String,
    pub location: String,     // URL deskripsi perangkat
    pub control_url: String,  // URL kontrol AVTransport
    pub udn: String,
}
#[derive(Clone, Debug, PartialEq)]
pub struct CastDevice {
    pub name: String,
    pub host: String,
    pub port: u16,
    pub model: String,
}
#[derive(Clone, Debug, PartialEq)]
pub enum CastTarget {
    Dlna(DlnaRenderer),
    Chromecast(CastDevice),
}
impl CastTarget {
    pub fn name(&self) -> &str {
        match self { CastTarget::Dlna(r) => &r.name, CastTarget::Chromecast(d) => &d.name }
    }
    pub fn kind_label(&self) -> &'static str {
        match self { CastTarget::Dlna(_) => "DLNA", CastTarget::Chromecast(_) => "Chromecast" }
    }
}
pub fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
        .replace('"', "&quot;").replace('\'', "&apos;")
}
pub fn xml_unescape(s: &str) -> String {
    s.replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"")
        .replace("&apos;", "'").replace("&amp;", "&")
}
fn xml_tag<'a>(xml: &'a str, tag: &str) -> Option<String> {
    // cocokkan <tag>...</tag> dan <prefix:tag>...</prefix:tag>
    let mut search = 0usize;
    while let Some(pos) = xml[search..].find('<') {
        let start = search + pos;
        let Some(end) = xml[start..].find('>') else { return None };
        let inner = &xml[start + 1..start + end];
        let name = inner.trim().trim_end_matches('/');
        let local = name.rsplit(':').next().unwrap_or(name);
        let local = local.split_whitespace().next().unwrap_or(local);
        if local.eq_ignore_ascii_case(tag) && !inner.starts_with('/') {
            let content_start = start + end + 1;
            if inner.trim_end().ends_with('/') { return Some(String::new()); }
            // cari penutup dengan nama lokal sama
            let mut s2 = content_start;
            while let Some(p2) = xml[s2..].find("</") {
                let cs = s2 + p2;
                if let Some(ce) = xml[cs..].find('>') {
                    let cname = xml[cs + 2..cs + ce].trim();
                    let clocal = cname.rsplit(':').next().unwrap_or(cname);
                    if clocal.eq_ignore_ascii_case(tag) {
                        return Some(xml_unescape(xml[content_start..cs].trim()));
                    }
                    s2 = cs + ce + 1;
                } else { return None; }
            }
            return None;
        }
        search = start + end + 1;
    }
    None
}
fn resolve_url(base: &str, rel: &str) -> String {
    let rel = rel.trim();
    if rel.starts_with("http://") || rel.starts_with("https://") { return rel.to_string(); }
    // base http://host:port/path...
    let Some(scheme_end) = base.find("://") else { return rel.to_string() };
    let after = &base[scheme_end + 3..];
    let host_end = after.find('/').unwrap_or(after.len());
    let origin = &base[..scheme_end + 3 + host_end];
    if let Some(stripped) = rel.strip_prefix('/') {
        format!("{}/{}", origin, stripped)
    } else {
        let dir = base.rfind('/').map(|i| &base[..=i]).unwrap_or(base);
        format!("{}{}", dir, rel)
    }
}
/// Parse deskripsi perangkat UPnP -> renderer bila ada AVTransport.
pub fn parse_dlna_description(xml: &str, location: &str) -> Option<DlnaRenderer> {
    let name = xml_tag(xml, "friendlyName").filter(|s| !s.is_empty())
        .unwrap_or_else(|| "Perangkat DLNA".into());
    let udn = xml_tag(xml, "UDN").unwrap_or_default();
    // cari blok service AVTransport
    let mut idx = 0usize;
    while let Some(pos) = xml[idx..].to_lowercase().find("avtransport") {
        let at = idx + pos;
        // controlURL terdekat sesudahnya dalam blok service yang sama
        let window_end = xml[at..].to_lowercase().find("</service>")
            .map(|e| at + e).unwrap_or(xml.len());
        if let Some(ctrl) = xml_tag(&xml[at..window_end], "controlURL") {
            if !ctrl.is_empty() {
                let base = xml_tag(xml, "URLBase").filter(|s| !s.is_empty())
                    .unwrap_or_else(|| location.to_string());
                return Some(DlnaRenderer {
                    name, location: location.to_string(),
                    control_url: resolve_url(&base, &ctrl), udn,
                });
            }
        }
        idx = at + 11;
    }
    None
}
pub fn parse_ssdp_location(resp: &str) -> Option<String> {
    for line in resp.lines() {
        if let Some((k, v)) = line.split_once(':') {
            if k.trim().eq_ignore_ascii_case("location") {
                let u = v.trim().to_string();
                if u.starts_with("http") { return Some(u); }
            }
        }
    }
    None
}
/// Discovery DLNA via SSDP M-SEARCH (multicast 239.255.255.250:1900).
pub fn discover_dlna(timeout: Duration) -> Result<Vec<DlnaRenderer>, String> {
    let sock = UdpSocket::bind("0.0.0.0:0")
        .map_err(|e| format!("Socket SSDP gagal: {}", e))?;
    sock.set_read_timeout(Some(Duration::from_millis(400))).ok();
    let req = "M-SEARCH * HTTP/1.1\r\nHOST: 239.255.255.250:1900\r\n\
        MAN: \"ssdp:discover\"\r\nMX: 2\r\n\
        ST: urn:schemas-upnp-org:device:MediaRenderer:1\r\n\r\n";
    sock.send_to(req.as_bytes(), "239.255.255.250:1900")
        .map_err(|e| format!("Kirim SSDP gagal (jaringan/firewall?): {}", e))?;
    let deadline = std::time::Instant::now() + timeout;
    let mut locations: Vec<String> = Vec::new();
    let mut buf = [0u8; 4096];
    while std::time::Instant::now() < deadline {
        match sock.recv_from(&mut buf) {
            Ok((n, _)) => {
                let text = String::from_utf8_lossy(&buf[..n]).into_owned();
                if let Some(loc) = parse_ssdp_location(&text) {
                    if !locations.contains(&loc) { locations.push(loc); }
                }
            }
            Err(ref e) if e.kind() == std::io::ErrorKind::WouldBlock
                || e.kind() == std::io::ErrorKind::TimedOut => continue,
            Err(_) => break,
        }
    }
    let client = reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(4)).build().map_err(|e| e.to_string())?;
    let mut out: Vec<DlnaRenderer> = Vec::new();
    for loc in locations {
        if let Ok(resp) = client.get(&loc).send() {
            if let Ok(xml) = resp.text() {
                if let Some(r) = parse_dlna_description(&xml, &loc) {
                    if !out.iter().any(|x| x.control_url == r.control_url) { out.push(r); }
                }
            }
        }
    }
    Ok(out)
}
fn soap_call(control_url: &str, action: &str, inner: &str) -> Result<String, String> {
    let body = format!(
        "<?xml version=\"1.0\" encoding=\"utf-8\"?>\
         <s:Envelope xmlns:s=\"http://schemas.xmlsoap.org/soap/envelope/\" \
         s:encodingStyle=\"http://schemas.xmlsoap.org/soap/encoding/\">\
         <s:Body><u:{a} xmlns:u=\"urn:schemas-upnp-org:service:AVTransport:1\">\
         <InstanceID>0</InstanceID>{inner}</u:{a}></s:Body></s:Envelope>",
        a = action, inner = inner);
    let client = reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(10)).build().map_err(|e| e.to_string())?;
    let resp = client.post(control_url)
        .header("Content-Type", "text/xml; charset=\"utf-8\"")
        .header("SOAPACTION",
            format!("\"urn:schemas-upnp-org:service:AVTransport:1#{}\"", action))
        .body(body).send()
        .map_err(|e| format!("DLNA {} tidak terjangkau: {}", action, e))?;
    let status = resp.status().as_u16();
    let text = resp.text().map_err(|e| e.to_string())?;
    if status != 200 {
        let fault = xml_tag(&text, "errorDescription")
            .unwrap_or_else(|| format!("HTTP {}", status));
        return Err(format!("DLNA {} ditolak perangkat: {}", action, fault));
    }
    Ok(text)
}
pub fn dlna_didl(stream_url: &str, title: &str, artist: &str, thumb: &str, mime: &str) -> String {
    let art = if thumb.is_empty() { String::new() } else {
        format!("<upnp:albumArtURI>{}</upnp:albumArtURI>", xml_escape(thumb))
    };
    format!("<DIDL-Lite xmlns=\"urn:schemas-upnp-org:metadata-1-0/DIDL-Lite/\" \
        xmlns:dc=\"http://purl.org/dc/elements/1.1/\" \
        xmlns:upnp=\"urn:schemas-upnp-org:metadata-1-0/upnp/\">\
        <item id=\"adiplay-1\" parentID=\"0\" restricted=\"1\">\
        <dc:title>{}</dc:title><upnp:artist>{}</upnp:artist>{}\
        <upnp:class>object.item.audioItem.musicTrack</upnp:class>\
        <res protocolInfo=\"http-get:*:{m}:*\">{u}</res></item></DIDL-Lite>",
        xml_escape(title), xml_escape(artist), art,
        m = xml_escape(mime), u = xml_escape(stream_url))
}
pub fn dlna_play(r: &DlnaRenderer, stream_url: &str, title: &str,
                 artist: &str, thumb: &str, mime: &str) -> Result<String, String> {
    let didl = dlna_didl(stream_url, title, artist, thumb, mime);
    soap_call(&r.control_url, "SetAVTransportURI", &format!(
        "<CurrentURI>{}</CurrentURI><CurrentURIMetaData>{}</CurrentURIMetaData>",
        xml_escape(stream_url), xml_escape(&didl)))?;
    soap_call(&r.control_url, "Play", "<Speed>1</Speed>")?;
    Ok(format!("DLNA {} menerima SetAVTransportURI + Play", r.name))
}
pub fn dlna_pause(r: &DlnaRenderer) -> Result<String, String> {
    soap_call(&r.control_url, "Pause", "")?;
    Ok(format!("DLNA {} dijeda", r.name))
}
pub fn dlna_resume(r: &DlnaRenderer) -> Result<String, String> {
    soap_call(&r.control_url, "Play", "<Speed>1</Speed>")?;
    Ok(format!("DLNA {} dilanjutkan", r.name))
}
pub fn dlna_stop(r: &DlnaRenderer) -> Result<String, String> {
    soap_call(&r.control_url, "Stop", "")?;
    Ok(format!("DLNA {} dihentikan", r.name))
}
pub fn dlna_transport_state(r: &DlnaRenderer) -> Result<String, String> {
    let xml = soap_call(&r.control_url, "GetTransportInfo", "")?;
    Ok(xml_tag(&xml, "CurrentTransportState")
        .unwrap_or_else(|| "tidak diketahui".into()))
}

// --- mDNS discovery Chromecast (_googlecast._tcp.local) ---
fn dns_name(packet: &[u8], mut off: usize) -> Result<(String, usize), String> {
    let mut labels = Vec::new();
    let mut jumped = false;
    let mut end_off = off;
    for _ in 0..32 {
        let len = *packet.get(off).ok_or("DNS terpotong")? as usize;
        if len == 0 {
            if !jumped { end_off = off + 1; }
            break;
        }
        if len & 0xC0 == 0xC0 {
            let b2 = *packet.get(off + 1).ok_or("DNS terpotong")? as usize;
            if !jumped { end_off = off + 2; }
            off = ((len & 0x3F) << 8) | b2;
            jumped = true;
            continue;
        }
        if len > 63 || off + 1 + len > packet.len() { return Err("Label DNS tidak valid".into()); }
        labels.push(String::from_utf8_lossy(&packet[off + 1..off + 1 + len]).into_owned());
        off += 1 + len;
    }
    Ok((labels.join("."), end_off))
}
fn dns_encode_name(name: &str) -> Vec<u8> {
    let mut out = Vec::new();
    for label in name.trim_end_matches('.').split('.') {
        out.push(label.len() as u8);
        out.extend_from_slice(label.as_bytes());
    }
    out.push(0);
    out
}
pub fn mdns_query_googlecast() -> Vec<u8> {
    let mut q = Vec::new();
    q.extend_from_slice(&[0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0]); // id, flags, qd=1
    q.extend_from_slice(&dns_encode_name("_googlecast._tcp.local"));
    q.extend_from_slice(&[0, 12, 0, 1]); // PTR, IN
    q
}
/// Parse jawaban mDNS -> perangkat Chromecast (PTR+SRV+TXT+A digabung).
pub fn parse_mdns_googlecast(packet: &[u8]) -> Vec<CastDevice> {
    let mut devices: BTreeMap<String, CastDevice> = BTreeMap::new();
    let mut srv: BTreeMap<String, (String, u16)> = BTreeMap::new(); // instance -> (target, port)
    let mut txt: BTreeMap<String, BTreeMap<String, String>> = BTreeMap::new();
    let mut addrs: BTreeMap<String, String> = BTreeMap::new();       // host -> ip
    let mut parse = |packet: &[u8]| -> Result<(), String> {
        if packet.len() < 12 { return Err("pendek".into()); }
        let qd = u16::from_be_bytes([packet[4], packet[5]]) as usize;
        let an = u16::from_be_bytes([packet[6], packet[7]]) as usize;
        let ns = u16::from_be_bytes([packet[8], packet[9]]) as usize;
        let ar = u16::from_be_bytes([packet[10], packet[11]]) as usize;
        let mut off = 12usize;
        for _ in 0..qd {
            let (_, next) = dns_name(packet, off)?;
            off = next + 4;
        }
        for _ in 0..(an + ns + ar) {
            let (name, next) = dns_name(packet, off)?;
            off = next;
            if off + 10 > packet.len() { return Err("rr terpotong".into()); }
            let rtype = u16::from_be_bytes([packet[off], packet[off + 1]]);
            let rdlen = u16::from_be_bytes([packet[off + 8], packet[off + 9]]) as usize;
            let rdata = off + 10;
            if rdata + rdlen > packet.len() { return Err("rdata terpotong".into()); }
            match rtype {
                12 => { // PTR: instance googlecast
                    let (instance, _) = dns_name(packet, rdata)?;
                    devices.entry(instance.clone()).or_insert(CastDevice {
                        name: instance.split('.').next().unwrap_or("Chromecast").to_string(),
                        host: String::new(), port: 8009, model: String::new(),
                    });
                }
                33 => { // SRV
                    if rdlen >= 7 {
                        let port = u16::from_be_bytes([packet[rdata + 4], packet[rdata + 5]]);
                        let (target, _) = dns_name(packet, rdata + 6)?;
                        srv.insert(name.clone(), (target, port));
                    }
                }
                16 => { // TXT
                    let mut map = BTreeMap::new();
                    let mut i = rdata;
                    while i < rdata + rdlen {
                        let l = packet[i] as usize;
                        if i + 1 + l > rdata + rdlen { break; }
                        let s = String::from_utf8_lossy(&packet[i + 1..i + 1 + l]).into_owned();
                        if let Some((k, v)) = s.split_once('=') {
                            map.insert(k.to_string(), v.to_string());
                        }
                        i += 1 + l;
                    }
                    txt.insert(name.clone(), map);
                }
                1 => { // A
                    if rdlen == 4 {
                        addrs.insert(name.clone(), format!("{}.{}.{}.{}",
                            packet[rdata], packet[rdata + 1], packet[rdata + 2], packet[rdata + 3]));
                    }
                }
                _ => {}
            }
            off = rdata + rdlen;
        }
        Ok(())
    };
    let _ = parse(packet);
    // gabung: SRV/TXT bisa datang tanpa PTR di paket yang sama
    for (instance, (target, port)) in &srv {
        if !instance.contains("_googlecast") { continue; }
        let d = devices.entry(instance.clone()).or_insert(CastDevice {
            name: instance.split('.').next().unwrap_or("Chromecast").to_string(),
            host: String::new(), port: *port, model: String::new(),
        });
        d.port = *port;
        if let Some(ip) = addrs.get(target) { d.host = ip.clone(); }
        else if d.host.is_empty() { d.host = target.clone(); }
    }
    for (instance, map) in &txt {
        if let Some(d) = devices.get_mut(instance) {
            if let Some(fn_) = map.get("fn") { if !fn_.is_empty() { d.name = fn_.clone(); } }
            if let Some(md) = map.get("md") { d.model = md.clone(); }
        }
    }
    devices.into_values().filter(|d| !d.host.is_empty()).collect()
}
pub fn discover_chromecast(timeout: Duration) -> Result<Vec<CastDevice>, String> {
    let sock = UdpSocket::bind("0.0.0.0:0")
        .map_err(|e| format!("Socket mDNS gagal: {}", e))?;
    sock.set_read_timeout(Some(Duration::from_millis(400))).ok();
    let q = mdns_query_googlecast();
    sock.send_to(&q, "224.0.0.251:5353")
        .map_err(|e| format!("Kirim mDNS gagal (jaringan/firewall?): {}", e))?;
    let deadline = std::time::Instant::now() + timeout;
    let mut found: BTreeMap<String, CastDevice> = BTreeMap::new();
    let mut buf = [0u8; 8192];
    while std::time::Instant::now() < deadline {
        match sock.recv_from(&mut buf) {
            Ok((n, _)) => {
                for d in parse_mdns_googlecast(&buf[..n]) {
                    found.insert(format!("{}:{}", d.host, d.port), d);
                }
            }
            Err(ref e) if e.kind() == std::io::ErrorKind::WouldBlock
                || e.kind() == std::io::ErrorKind::TimedOut => continue,
            Err(_) => break,
        }
    }
    Ok(found.into_values().collect())
}
pub fn discover_cast_targets(timeout: Duration) -> Result<Vec<CastTarget>, String> {
    // DLNA + Chromecast paralel, error satu jalur tidak membatalkan jalur lain
    let t2 = timeout;
    let dlna_thread = std::thread::spawn(move || discover_dlna(t2));
    let chromecast = discover_chromecast(timeout);
    let dlna = dlna_thread.join().unwrap_or_else(|_| Err("thread DLNA gagal".into()));
    let mut out = Vec::new();
    let mut errors = Vec::new();
    match dlna { Ok(v) => out.extend(v.into_iter().map(CastTarget::Dlna)),
                  Err(e) => errors.push(e) }
    match chromecast { Ok(v) => out.extend(v.into_iter().map(CastTarget::Chromecast)),
                       Err(e) => errors.push(e) }
    if out.is_empty() && errors.len() == 2 {
        return Err(errors.join(" • "));
    }
    Ok(out)
}

// --- server stream LAN bertoken untuk perangkat cast ---
pub struct CastStreamServer {
    pub url: String,
    stop: Arc<AtomicBool>,
}
impl CastStreamServer {
    pub fn stop(&self) { self.stop.store(true, Ordering::SeqCst); }
}
impl Drop for CastStreamServer { fn drop(&mut self) { self.stop(); } }
/// Sajikan satu lagu ke LAN di URL bertoken acak (hanya selama cast aktif).
/// Proxy ke server lokal AdiPlay (127.0.0.1:local_port/api/stream/<id>),
/// Range diteruskan supaya perangkat bisa seek/buffer.
pub fn start_cast_stream_server(local_port: u16, track_id: &str, title: &str,
                                artist: &str, low: bool)
    -> Result<CastStreamServer, String> {
    let token = hex_encode(&random_bytes(12)?);
    let listener = TcpListener::bind(("0.0.0.0", 0))
        .map_err(|e| format!("Server stream LAN gagal bind: {}", e))?;
    listener.set_nonblocking(true).map_err(|e| e.to_string())?;
    let port = listener.local_addr().map_err(|e| e.to_string())?.port();
    let ip = local_lan_ip().ok_or("IP LAN tidak ditemukan; perangkat cast tidak akan bisa menjangkau AdiPlay")?;
    let path = format!("/cast/{}/stream", token);
    let url = format!("http://{}:{}{}", ip, port, path);
    let stop = Arc::new(AtomicBool::new(false));
    {
        let stop = stop.clone();
        let (tid, title, artist) = (track_id.to_string(), title.to_string(), artist.to_string());
        std::thread::spawn(move || {
            while !stop.load(Ordering::SeqCst) {
                match listener.accept() {
                    Ok((mut sock, _)) => {
                        let (path, tid, title, artist) =
                            (path.clone(), tid.clone(), title.clone(), artist.clone());
                        std::thread::spawn(move || {
                            let _ = sock.set_read_timeout(Some(Duration::from_secs(10)));
                            let mut buf = Vec::new();
                            let mut chunk = [0u8; 4096];
                            loop {
                                match sock.read(&mut chunk) {
                                    Ok(0) => break,
                                    Ok(n) => { buf.extend_from_slice(&chunk[..n]);
                                        if buf.windows(4).any(|w| w == b"\r\n\r\n") || buf.len() > 16384 { break; } }
                                    Err(_) => return,
                                }
                            }
                            let head = String::from_utf8_lossy(&buf).into_owned();
                            let mut lines = head.lines();
                            let req = lines.next().unwrap_or("");
                            let req_path = req.split_whitespace().nth(1).unwrap_or("")
                                .split('?').next().unwrap_or("");
                            let mut range = String::new();
                            for l in lines {
                                if let Some((k, v)) = l.split_once(':') {
                                    if k.eq_ignore_ascii_case("range") { range = v.trim().to_string(); }
                                }
                            }
                            if !ct_eq(req_path.as_bytes(), path.as_bytes()) {
                                let _ = sock.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
                                return;
                            }
                            // proxy ke server lokal
                            let upstream = format!(
                                "http://127.0.0.1:{}/api/stream/{}?q={}&t={}&a={}",
                                local_port, crate::http::enc(&tid),
                                if low { "low" } else { "hi" },
                                crate::http::enc(&title), crate::http::enc(&artist));
                            let client = match reqwest::blocking::Client::builder()
                                .timeout(Duration::from_secs(120)).build() {
                                Ok(c) => c, Err(_) => return,
                            };
                            let mut rb = client.get(&upstream);
                            if !range.is_empty() { rb = rb.header("Range", &range); }
                            match rb.send() {
                                Ok(mut resp) => {
                                    let status = resp.status().as_u16();
                                    let mut h = format!(
                                        "HTTP/1.1 {} {}\r\nAccept-Ranges: bytes\r\nConnection: close\r\n",
                                        status, if status == 206 { "Partial Content" } else { "OK" });
                                    for name in ["content-type", "content-length", "content-range"] {
                                        if let Some(v) = resp.headers().get(name)
                                            .and_then(|v| v.to_str().ok()) {
                                            h += &format!("{}: {}\r\n", name, v);
                                        }
                                    }
                                    h += "\r\n";
                                    if sock.write_all(h.as_bytes()).is_err() { return; }
                                    let mut b = [0u8; 65536];
                                    loop {
                                        match resp.read(&mut b) {
                                            Ok(0) => break,
                                            Ok(n) => if sock.write_all(&b[..n]).is_err() { return; },
                                            Err(_) => break,
                                        }
                                    }
                                    let _ = sock.flush();
                                }
                                Err(_) => {
                                    let _ = sock.write_all(b"HTTP/1.1 502 Bad Gateway\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
                                }
                            }
                        });
                    }
                    Err(ref e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        std::thread::sleep(Duration::from_millis(100));
                    }
                    Err(_) => break,
                }
            }
        });
    }
    Ok(CastStreamServer { url, stop })
}

// --- klien Chromecast Cast v2 ---
// TLS ke perangkat (sertifikat self-signed bawaan Chromecast): sidik jari
// SHA-256 sertifikat dicatat saat pertama terhubung (TOFU) dan dicek pada
// koneksi berikutnya; berubah = ditolak. Protokol: CastMessage protobuf
// berawalan panjang u32 BE, namespace connection/heartbeat/receiver/media.
pub fn cast_proto_encode(source: &str, dest: &str, namespace: &str, payload: &str) -> Vec<u8> {
    fn varint(mut v: u64, out: &mut Vec<u8>) {
        loop {
            let b = (v & 0x7f) as u8;
            v >>= 7;
            if v == 0 { out.push(b); break; }
            out.push(b | 0x80);
        }
    }
    fn field_str(num: u64, s: &str, out: &mut Vec<u8>) {
        varint((num << 3) | 2, out);
        varint(s.len() as u64, out);
        out.extend_from_slice(s.as_bytes());
    }
    fn field_var(num: u64, v: u64, out: &mut Vec<u8>) {
        varint(num << 3, out);
        varint(v, out);
    }
    let mut msg = Vec::new();
    field_var(1, 0, &mut msg);              // protocol_version = CASTV2_1_0
    field_str(2, source, &mut msg);         // source_id
    field_str(3, dest, &mut msg);           // destination_id
    field_str(4, namespace, &mut msg);      // namespace
    field_var(5, 0, &mut msg);              // payload_type = STRING
    field_str(6, payload, &mut msg);        // payload_utf8
    let mut out = Vec::with_capacity(4 + msg.len());
    out.extend_from_slice(&(msg.len() as u32).to_be_bytes());
    out.extend_from_slice(&msg);
    out
}
pub fn cast_proto_decode(msg: &[u8]) -> Result<(String, String, String, String), String> {
    // return (source, dest, namespace, payload)
    let mut fields: BTreeMap<u64, String> = BTreeMap::new();
    let mut i = 0usize;
    let read_varint = |msg: &[u8], i: &mut usize| -> Result<u64, String> {
        let mut v = 0u64; let mut shift = 0;
        loop {
            let b = *msg.get(*i).ok_or("protobuf terpotong")?;
            *i += 1;
            v |= ((b & 0x7f) as u64) << shift;
            if b & 0x80 == 0 { break; }
            shift += 7;
            if shift > 63 { return Err("varint protobuf tidak valid".into()); }
        }
        Ok(v)
    };
    while i < msg.len() {
        let tag = read_varint(msg, &mut i)?;
        let (num, wire) = (tag >> 3, tag & 7);
        match wire {
            0 => { read_varint(msg, &mut i)?; }
            2 => {
                let len = read_varint(msg, &mut i)? as usize;
                if i + len > msg.len() { return Err("protobuf terpotong".into()); }
                fields.insert(num, String::from_utf8_lossy(&msg[i..i + len]).into_owned());
                i += len;
            }
            1 => { i += 8; }
            5 => { i += 4; }
            _ => return Err(format!("wire type protobuf {} tidak dikenal", wire)),
        }
    }
    Ok((fields.get(&2).cloned().unwrap_or_default(),
        fields.get(&3).cloned().unwrap_or_default(),
        fields.get(&4).cloned().unwrap_or_default(),
        fields.get(&6).cloned().unwrap_or_default()))
}
pub fn cast_load_payload(stream_url: &str, title: &str, artist: &str,
                         thumb: &str, mime: &str, request_id: u64) -> String {
    let mut metadata = serde_json::json!({
        "type": 3, "metadataType": 3, "title": title, "artist": artist,
    });
    if !thumb.is_empty() {
        metadata["images"] = serde_json::json!([{ "url": thumb }]);
    }
    serde_json::json!({
        "type": "LOAD", "requestId": request_id,
        "media": {
            "contentId": stream_url, "streamType": "BUFFERED",
            "contentType": mime, "metadata": metadata,
        },
        "autoplay": true, "currentTime": 0,
    }).to_string()
}

#[derive(Debug)]
struct TofuVerifier {
    fingerprint: Arc<Mutex<String>>,
    provider: rustls::crypto::CryptoProvider,
}
impl rustls::client::danger::ServerCertVerifier for TofuVerifier {
    fn verify_server_cert(&self,
        end_entity: &rustls::pki_types::CertificateDer<'_>,
        _intermediates: &[rustls::pki_types::CertificateDer<'_>],
        _server_name: &rustls::pki_types::ServerName<'_>,
        _ocsp: &[u8],
        _now: rustls::pki_types::UnixTime,
    ) -> Result<rustls::client::danger::ServerCertVerified, rustls::Error> {
        // Chromecast memakai sertifikat self-signed; kepercayaan via TOFU:
        // sidik jari dicatat & dibandingkan pemanggil, bukan diabaikan.
        let fp = hex_encode(&Sha256::digest(end_entity.as_ref()));
        *self.fingerprint.lock().unwrap() = fp;
        Ok(rustls::client::danger::ServerCertVerified::assertion())
    }
    fn verify_tls12_signature(&self, message: &[u8],
        cert: &rustls::pki_types::CertificateDer<'_>,
        dss: &rustls::DigitallySignedStruct,
    ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls12_signature(message, cert, dss,
            &self.provider.signature_verification_algorithms)
    }
    fn verify_tls13_signature(&self, message: &[u8],
        cert: &rustls::pki_types::CertificateDer<'_>,
        dss: &rustls::DigitallySignedStruct,
    ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls13_signature(message, cert, dss,
            &self.provider.signature_verification_algorithms)
    }
    fn supported_verify_schemes(&self) -> Vec<rustls::SignatureScheme> {
        self.provider.signature_verification_algorithms.supported_schemes()
    }
}

enum CastCmd { Pause, Resume, Stop }
pub struct ChromecastSession {
    tx: std::sync::mpsc::Sender<CastCmd>,
    pub status: Arc<Mutex<String>>,
    pub fingerprint: String,
}
impl ChromecastSession {
    pub fn pause(&self) { let _ = self.tx.send(CastCmd::Pause); }
    pub fn resume(&self) { let _ = self.tx.send(CastCmd::Resume); }
    pub fn stop(&self) { let _ = self.tx.send(CastCmd::Stop); }
    pub fn status(&self) -> String { self.status.lock().unwrap().clone() }
}

struct CastConn {
    stream: rustls::StreamOwned<rustls::ClientConnection, TcpStream>,
    buf: Vec<u8>,
}
impl CastConn {
    fn send(&mut self, dest: &str, ns: &str, payload: &str) -> Result<(), String> {
        let frame = cast_proto_encode("sender-0", dest, ns, payload);
        self.stream.write_all(&frame).and_then(|_| self.stream.flush())
            .map_err(|e| format!("Kirim ke Chromecast gagal: {}", e))
    }
    /// Baca satu pesan (namespace, payload JSON) sebelum deadline.
    fn recv_until(&mut self, deadline: std::time::Instant)
        -> Result<Option<(String, serde_json::Value)>, String> {
        loop {
            if self.buf.len() >= 4 {
                let len = u32::from_be_bytes(self.buf[0..4].try_into().unwrap()) as usize;
                if len > 1_000_000 { return Err("Pesan Cast terlalu besar".into()); }
                if self.buf.len() >= 4 + len {
                    let msg: Vec<u8> = self.buf.drain(..4 + len).collect();
                    let (_, _, ns, payload) = cast_proto_decode(&msg[4..])?;
                    let v: serde_json::Value = serde_json::from_str(&payload)
                        .unwrap_or(serde_json::Value::Null);
                    return Ok(Some((ns, v)));
                }
            }
            if std::time::Instant::now() >= deadline { return Ok(None); }
            let mut chunk = [0u8; 8192];
            match self.stream.read(&mut chunk) {
                Ok(0) => return Err("Chromecast menutup koneksi".into()),
                Ok(n) => self.buf.extend_from_slice(&chunk[..n]),
                Err(ref e) if e.kind() == std::io::ErrorKind::WouldBlock
                    || e.kind() == std::io::ErrorKind::TimedOut => continue,
                Err(e) => return Err(format!("Baca dari Chromecast gagal: {}", e)),
            }
        }
    }
    fn wait_for(&mut self, secs: u64, mut pred: impl FnMut(&str, &serde_json::Value) -> bool)
        -> Result<serde_json::Value, String> {
        let deadline = std::time::Instant::now() + Duration::from_secs(secs);
        loop {
            match self.recv_until(deadline)? {
                Some((ns, v)) => {
                    if ns == "urn:x-cast:com.google.cast.tp.heartbeat"
                        && v.get("type").and_then(|t| t.as_str()) == Some("PING") {
                        let _ = self.send("receiver-0",
                            "urn:x-cast:com.google.cast.tp.heartbeat",
                            "{\"type\":\"PONG\"}");
                        continue;
                    }
                    if pred(&ns, &v) { return Ok(v); }
                }
                None => return Err("Chromecast tidak menjawab dalam batas waktu".into()),
            }
        }
    }
}

/// Putar di Chromecast. `expected_fingerprint` dari koneksi sebelumnya
/// (TOFU); kosong = pertama kali, sidik jari baru dikembalikan di sesi
/// untuk disimpan pemanggil. Status hanya "terkirim/diterima" sesuai
/// jawaban MEDIA_STATUS perangkat — bukan klaim bunyi.
pub fn chromecast_play(device: &CastDevice, stream_url: &str, title: &str,
                       artist: &str, thumb: &str, mime: &str,
                       expected_fingerprint: &str)
    -> Result<ChromecastSession, String> {
    let addr = format!("{}:{}", device.host, device.port);
    let sock = TcpStream::connect_timeout(
        &addr.parse().map_err(|_| format!("Alamat Chromecast tidak valid: {}", addr))?,
        Duration::from_secs(8))
        .map_err(|e| format!("Tidak bisa menghubungi Chromecast {} ({}): {}", device.name, addr, e))?;
    sock.set_read_timeout(Some(Duration::from_millis(700))).ok();
    sock.set_write_timeout(Some(Duration::from_secs(8))).ok();
    let fingerprint = Arc::new(Mutex::new(String::new()));
    // ring cukup untuk TLS LAN Chromecast; algoritma pasca-kuantum tidak
    // relevan di sini dan aws-lc menambah dependensi build baru.
    #[allow(deprecated)]
    let provider = rustls::crypto::ring::default_provider();
    let config = rustls::ClientConfig::builder_with_provider(Arc::new(provider.clone()))
        .with_safe_default_protocol_versions().map_err(|e| e.to_string())?
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(TofuVerifier {
            fingerprint: fingerprint.clone(), provider }))
        .with_no_client_auth();
    let server_name = rustls::pki_types::ServerName::try_from(device.host.clone())
        .map_err(|_| format!("Host Chromecast tidak valid: {}", device.host))?;
    let conn = rustls::ClientConnection::new(Arc::new(config), server_name)
        .map_err(|e| format!("TLS Chromecast gagal: {}", e))?;
    let mut cc = CastConn { stream: rustls::StreamOwned::new(conn, sock), buf: Vec::new() };
    // paksa handshake agar sidik jari diketahui sebelum perintah apa pun
    cc.send("receiver-0", "urn:x-cast:com.google.cast.tp.connection",
        "{\"type\":\"CONNECT\"}")?;
    let fp = fingerprint.lock().unwrap().clone();
    if fp.is_empty() {
        return Err("Sertifikat Chromecast tidak terbaca saat handshake".into());
    }
    if !expected_fingerprint.is_empty() && !ct_eq(fp.as_bytes(), expected_fingerprint.as_bytes()) {
        return Err(format!(
            "Sidik jari sertifikat Chromecast {} BERUBAH dari yang tercatat; koneksi ditolak demi keamanan. Bila perangkat memang diganti/reset, hapus catatan sidik jari di Pengaturan lalu coba lagi.",
            device.name));
    }
    cc.send("receiver-0", "urn:x-cast:com.google.cast.receiver",
        "{\"type\":\"LAUNCH\",\"appId\":\"CC1AD845\",\"requestId\":1}")?;
    let status = cc.wait_for(15, |ns, v| {
        ns == "urn:x-cast:com.google.cast.receiver"
            && v.get("type").and_then(|t| t.as_str()) == Some("RECEIVER_STATUS")
            && v.pointer("/status/applications/0/transportId").is_some()
    }).map_err(|e| format!("Chromecast {} tidak membuka Default Media Receiver: {}", device.name, e))?;
    let transport = status.pointer("/status/applications/0/transportId")
        .and_then(|t| t.as_str()).unwrap_or("").to_string();
    let session_id = status.pointer("/status/applications/0/sessionId")
        .and_then(|t| t.as_str()).unwrap_or("").to_string();
    if transport.is_empty() { return Err("Chromecast tidak memberi transportId".into()); }
    cc.send(&transport, "urn:x-cast:com.google.cast.tp.connection",
        "{\"type\":\"CONNECT\"}")?;
    let load = cast_load_payload(stream_url, title, artist, thumb, mime, 2);
    cc.send(&transport, "urn:x-cast:com.google.cast.media", &load)?;
    let media = cc.wait_for(15, |ns, v| {
        ns == "urn:x-cast:com.google.cast.media"
            && matches!(v.get("type").and_then(|t| t.as_str()),
                Some("MEDIA_STATUS") | Some("LOAD_FAILED") | Some("LOAD_CANCELLED"))
    })?;
    if media.get("type").and_then(|t| t.as_str()) != Some("MEDIA_STATUS") {
        return Err(format!("Chromecast menolak LOAD ({}): perangkat mungkin tidak bisa menjangkau URL stream LAN, atau format {} tidak didukung",
            media.get("type").and_then(|t| t.as_str()).unwrap_or("?"), mime));
    }
    let mut media_session = media.pointer("/status/0/mediaSessionId")
        .and_then(|t| t.as_i64()).unwrap_or(0);
    let player_state = media.pointer("/status/0/playerState")
        .and_then(|t| t.as_str()).unwrap_or("").to_string();
    let (tx, rx) = std::sync::mpsc::channel::<CastCmd>();
    let status_arc = Arc::new(Mutex::new(format!(
        "Chromecast {} menerima lagu (playerState: {})", device.name,
        if player_state.is_empty() { "?" } else { &player_state })));
    {
        let status_arc = status_arc.clone();
        let name = device.name.clone();
        std::thread::spawn(move || {
            let mut req = 10u64;
            loop {
                match rx.recv_timeout(Duration::from_millis(400)) {
                    Ok(CastCmd::Stop) => {
                        req += 1;
                        let _ = cc.send(&transport, "urn:x-cast:com.google.cast.media",
                            &serde_json::json!({ "type": "STOP", "requestId": req,
                                "mediaSessionId": media_session }).to_string());
                        let _ = cc.send("receiver-0", "urn:x-cast:com.google.cast.receiver",
                            &serde_json::json!({ "type": "STOP", "requestId": req + 1,
                                "sessionId": session_id }).to_string());
                        *status_arc.lock().unwrap() =
                            format!("Cast ke {} dihentikan", name);
                        return;
                    }
                    Ok(CastCmd::Pause) => {
                        req += 1;
                        let _ = cc.send(&transport, "urn:x-cast:com.google.cast.media",
                            &serde_json::json!({ "type": "PAUSE", "requestId": req,
                                "mediaSessionId": media_session }).to_string());
                    }
                    Ok(CastCmd::Resume) => {
                        req += 1;
                        let _ = cc.send(&transport, "urn:x-cast:com.google.cast.media",
                            &serde_json::json!({ "type": "PLAY", "requestId": req,
                                "mediaSessionId": media_session }).to_string());
                    }
                    Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => return,
                    Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
                }
                // baca status/heartbeat tanpa memblokir lama
                let deadline = std::time::Instant::now() + Duration::from_millis(50);
                match cc.recv_until(deadline) {
                    Ok(Some((ns, v))) => {
                        if ns == "urn:x-cast:com.google.cast.tp.heartbeat"
                            && v.get("type").and_then(|t| t.as_str()) == Some("PING") {
                            let _ = cc.send("receiver-0",
                                "urn:x-cast:com.google.cast.tp.heartbeat",
                                "{\"type\":\"PONG\"}");
                        } else if v.get("type").and_then(|t| t.as_str()) == Some("MEDIA_STATUS") {
                            if let Some(id) = v.pointer("/status/0/mediaSessionId")
                                .and_then(|t| t.as_i64()) { media_session = id; }
                            if let Some(st) = v.pointer("/status/0/playerState")
                                .and_then(|t| t.as_str()) {
                                *status_arc.lock().unwrap() = format!(
                                    "Chromecast {}: {}", name, st);
                            }
                        }
                    }
                    Ok(None) => {}
                    Err(e) => {
                        *status_arc.lock().unwrap() =
                            format!("Koneksi Chromecast {} terputus: {}", name, e);
                        return;
                    }
                }
            }
        });
    }
    Ok(ChromecastSession { tx, status: status_arc, fingerprint: fp })
}

// ---------- 14. kenali lagu via mikrofon (AudD, token pengguna) ----------
// Rekam mikrofon bawaan (cpal, sama dengan jalur audio rodio) -> WAV mono
// 44,1 kHz -> POST multipart ke https://api.audd.io/ dengan api_token
// MILIK PENGGUNA (vault). Tanpa token fitur mati; tidak ada token bawaan.
#[derive(Clone, Debug, PartialEq)]
pub struct AuddResult {
    pub artist: String,
    pub title: String,
    pub album: String,
    pub timecode: String,
    pub song_link: String,
}
pub fn wav_encode_mono16(samples: &[f32], sample_rate: u32) -> Vec<u8> {
    let data_len = (samples.len() * 2) as u32;
    let mut out = Vec::with_capacity(44 + data_len as usize);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + data_len).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());           // PCM
    out.extend_from_slice(&1u16.to_le_bytes());           // mono
    out.extend_from_slice(&sample_rate.to_le_bytes());
    out.extend_from_slice(&(sample_rate * 2).to_le_bytes());
    out.extend_from_slice(&2u16.to_le_bytes());
    out.extend_from_slice(&16u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data_len.to_le_bytes());
    for s in samples {
        let v = (s.clamp(-1.0, 1.0) * 32767.0) as i16;
        out.extend_from_slice(&v.to_le_bytes());
    }
    out
}
/// Downmix interleaved -> mono + resample linear ke target_rate.
pub fn downmix_resample(interleaved: &[f32], channels: usize,
                        from_rate: u32, to_rate: u32) -> Vec<f32> {
    if channels == 0 || interleaved.is_empty() || from_rate == 0 { return Vec::new(); }
    let frames = interleaved.len() / channels;
    let mono: Vec<f32> = (0..frames).map(|i| {
        interleaved[i * channels..(i + 1) * channels].iter().sum::<f32>() / channels as f32
    }).collect();
    if from_rate == to_rate { return mono; }
    let out_len = (frames as u64 * to_rate as u64 / from_rate as u64) as usize;
    (0..out_len).map(|i| {
        let pos = i as f64 * from_rate as f64 / to_rate as f64;
        let lo = pos.floor() as usize;
        let hi = (lo + 1).min(frames.saturating_sub(1));
        let frac = (pos - lo as f64) as f32;
        mono[lo.min(frames - 1)] * (1.0 - frac) + mono[hi] * frac
    }).collect()
}
/// Rekam mikrofon selama `secs` detik (blocking; panggil dari thread latar).
pub fn record_mic_wav(secs: u32) -> Result<Vec<u8>, String> {
    use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
    let host = cpal::default_host();
    let device = host.default_input_device()
        .ok_or("Mikrofon tidak ditemukan. Cek perangkat input & izin privasi mikrofon.")?;
    let supported = device.default_input_config()
        .map_err(|e| format!("Konfigurasi mikrofon tidak terbaca: {}", e))?;
    let sample_rate = supported.sample_rate().0;
    let channels = supported.channels() as usize;
    let format = supported.sample_format();
    let config: cpal::StreamConfig = supported.into();
    let samples: Arc<Mutex<Vec<f32>>> = Arc::new(Mutex::new(Vec::new()));
    let err_slot: Arc<Mutex<String>> = Arc::new(Mutex::new(String::new()));
    macro_rules! build {
        ($t:ty, $conv:expr) => {{
            let samples = samples.clone();
            let err_slot = err_slot.clone();
            device.build_input_stream(&config,
                move |data: &[$t], _: &cpal::InputCallbackInfo| {
                    let conv: fn(&$t) -> f32 = $conv;
                    samples.lock().unwrap().extend(data.iter().map(conv));
                },
                move |e| { *err_slot.lock().unwrap() = e.to_string(); },
                None)
        }};
    }
    let stream = match format {
        cpal::SampleFormat::F32 => build!(f32, |s: &f32| *s),
        cpal::SampleFormat::I16 => build!(i16, |s: &i16| *s as f32 / 32768.0),
        cpal::SampleFormat::U16 => build!(u16, |s: &u16| (*s as f32 - 32768.0) / 32768.0),
        other => return Err(format!("Format sampel mikrofon {:?} tidak didukung", other)),
    }.map_err(|e| format!("Tidak bisa membuka mikrofon: {}", e))?;
    stream.play().map_err(|e| format!("Mikrofon tidak mau merekam: {}", e))?;
    std::thread::sleep(Duration::from_secs(secs.max(1) as u64));
    drop(stream);
    let err = err_slot.lock().unwrap().clone();
    let raw = samples.lock().unwrap().clone();
    if raw.is_empty() {
        return Err(if err.is_empty() {
            "Tidak ada sampel suara terekam. Cek izin mikrofon.".into()
        } else { format!("Rekam mikrofon gagal: {}", err) });
    }
    let mono = downmix_resample(&raw, channels, sample_rate, 44100);
    let peak = mono.iter().fold(0f32, |a, s| a.max(s.abs()));
    if peak < 0.002 {
        return Err("Rekaman nyaris senyap. Dekatkan mikrofon ke sumber suara lalu coba lagi.".into());
    }
    Ok(wav_encode_mono16(&mono, 44100))
}
pub fn audd_multipart(token: &str, wav: &[u8], boundary: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity(wav.len() + 512);
    let mut field = |name: &str, value: &str| {
        out.extend_from_slice(format!(
            "--{}\r\nContent-Disposition: form-data; name=\"{}\"\r\n\r\n{}\r\n",
            boundary, name, value).as_bytes());
    };
    field("api_token", token);
    field("return", "apple_music,spotify");
    out.extend_from_slice(format!(
        "--{}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"adiplay-mic.wav\"\r\n\
         Content-Type: audio/wav\r\n\r\n", boundary).as_bytes());
    out.extend_from_slice(wav);
    out.extend_from_slice(format!("\r\n--{}--\r\n", boundary).as_bytes());
    out
}
pub fn parse_audd_response(v: &serde_json::Value) -> Result<Option<AuddResult>, String> {
    if v.get("status").and_then(|s| s.as_str()) == Some("error") {
        let code = v.pointer("/error/error_code").and_then(|c| c.as_i64()).unwrap_or(0);
        let msg = v.pointer("/error/error_message").and_then(|c| c.as_str())
            .unwrap_or("error tidak diketahui");
        return Err(format!("AudD error {}: {}", code, msg));
    }
    match v.get("result") {
        None | Some(serde_json::Value::Null) => Ok(None),
        Some(r) => {
            let title = r.get("title").and_then(|t| t.as_str()).unwrap_or("").to_string();
            let artist = r.get("artist").and_then(|t| t.as_str()).unwrap_or("").to_string();
            if title.is_empty() && artist.is_empty() { return Ok(None); }
            Ok(Some(AuddResult {
                artist, title,
                album: r.get("album").and_then(|t| t.as_str()).unwrap_or("").to_string(),
                timecode: r.get("timecode").and_then(|t| t.as_str()).unwrap_or("").to_string(),
                song_link: r.get("song_link").and_then(|t| t.as_str()).unwrap_or("").to_string(),
            }))
        }
    }
}
pub fn audd_recognize(token: &str, wav: &[u8]) -> Result<Option<AuddResult>, String> {
    if token.trim().is_empty() {
        return Err("Isi token AudD kamu dulu (audd.io > API token)".into());
    }
    let boundary = format!("adiplay-{}", hex_encode(&random_bytes(8)?));
    let body = audd_multipart(token.trim(), wav, &boundary);
    let client = reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(60)).build().map_err(|e| e.to_string())?;
    let resp = client.post("https://api.audd.io/")
        .header("Content-Type", format!("multipart/form-data; boundary={}", boundary))
        .body(body).send()
        .map_err(|e| format!("AudD tidak terjangkau: {}", e))?;
    let status = resp.status().as_u16();
    let v: serde_json::Value = resp.json()
        .map_err(|e| format!("Balasan AudD tidak terbaca (HTTP {}): {}", status, e))?;
    parse_audd_response(&v)
}
/// Rekam + kenali sekaligus (thread latar).
pub fn audd_listen(token: &str, secs: u32) -> Result<Option<AuddResult>, String> {
    let wav = record_mic_wav(secs)?;
    audd_recognize(token, &wav)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn b64_rfc4648() {
        assert_eq!(b64_encode(b""), "");
        assert_eq!(b64_encode(b"f"), "Zg==");
        assert_eq!(b64_encode(b"fo"), "Zm8=");
        assert_eq!(b64_encode(b"foo"), "Zm9v");
        assert_eq!(b64_encode(b"foobar"), "Zm9vYmFy");
        assert_eq!(b64_decode("Zm9vYmFy").unwrap(), b"foobar");
        assert!(b64_decode("!!").is_err());
    }
    #[test]
    fn hmac_and_pbkdf2_vectors() {
        // RFC 4231 kasus 1
        let mac = hmac_sha256(&[0x0b; 20], b"Hi There");
        assert_eq!(hex_encode(&mac),
            "b0344c61d8db38535ca8afceaf0bf12b881dc200c9833da726e9376c2e32cff7");
        // PBKDF2-HMAC-SHA256 vektor umum: password/salt, 1 iterasi
        let dk = pbkdf2_sha256(b"password", b"salt", 1, 32);
        assert_eq!(hex_encode(&dk),
            "120fb6cffcf8b32c43e7225256c4f837a86548c92ccc35480805987cb70be17b");
        let dk2 = pbkdf2_sha256(b"password", b"salt", 2, 32);
        assert_eq!(hex_encode(&dk2),
            "ae4d0c95af6b46d32d0adff928f06dd02a303f8ef3c251dfd6e2d85a95474c43");
    }
    #[test]
    fn encrypted_export_roundtrip_tamper_wrong_password() {
        let plain = "{\"favorites\":[{\"id\":\"abc\",\"title\":\"Lagu é\"}]}";
        let blob = encrypt_export_iter(plain, "kata-sandi-kuat", 1_000).unwrap();
        assert!(is_encrypted_export(&blob));
        assert!(!blob.contains("Lagu"));
        assert_eq!(decrypt_export(&blob, "kata-sandi-kuat").unwrap(), plain);
        assert!(decrypt_export(&blob, "salah-sandi").is_err());
        // ubah satu karakter ciphertext -> MAC gagal
        let mut v: serde_json::Value = serde_json::from_str(&blob).unwrap();
        let ct = v["ct"].as_str().unwrap().to_string();
        let mut bytes = ct.into_bytes();
        bytes[0] = if bytes[0] == b'A' { b'B' } else { b'A' };
        v["ct"] = serde_json::json!(String::from_utf8(bytes).unwrap());
        assert!(decrypt_export(&v.to_string(), "kata-sandi-kuat").is_err());
        assert!(encrypt_export_iter(plain, "abc", 10).is_err()); // terlalu pendek
        assert!(decrypt_export("{\"app\":\"Lain\"}", "kata-sandi").is_err());
    }
    #[test]
    fn pairing_code_shape() {
        for _ in 0..20 {
            let c = generate_pairing_code().unwrap();
            assert!(valid_pairing_code(&c), "{}", c);
            assert_eq!(normalize_pairing_code(&c.to_lowercase()).len(), 8);
        }
        assert!(!valid_pairing_code("ABCD-EFG"));   // 7
        assert!(!valid_pairing_code("ABCD-EFG0"));  // 0 tidak di alfabet
        assert!(!valid_pairing_code(""));
    }
    #[test]
    fn lan_sync_host_client_and_wrong_code() {
        let code = generate_pairing_code().unwrap();
        let payload = encrypt_export_iter("{\"isi\":\"rahasia-lagu\"}",
            &normalize_pairing_code(&code), 1_000).unwrap();
        let host = start_sync_host(payload, code.clone()).unwrap();
        // paksa 127.0.0.1 dengan port host yang sama
        let port = host.addr.rsplit(':').next().unwrap().to_string();
        let addr = format!("127.0.0.1:{}", port);
        assert_eq!(fetch_lan_sync(&addr, &code).unwrap(), "{\"isi\":\"rahasia-lagu\"}");
        assert_eq!(*host.served.lock().unwrap(), 1);
        let wrong = if normalize_pairing_code(&code).starts_with('A') {
            "BBBB-BBBB".to_string()
        } else { "AAAA-AAAA".to_string() };
        assert!(fetch_lan_sync(&addr, &wrong).is_err());
        host.stop();
    }
    #[test]
    fn relay_url_rules_and_roundtrip_mock() {
        assert!(validate_relay_url("https://relay.contoh.id/adiplay").is_ok());
        assert!(validate_relay_url("http://192.168.1.10:8080/relay").is_ok());
        assert!(validate_relay_url("http://relay.contoh.id/x").is_err());
        assert!(validate_relay_url("ftp://x").is_err());
        // mock relay: simpan PUT, kembalikan pada GET
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let stored: Arc<Mutex<String>> = Arc::new(Mutex::new(String::new()));
        {
            let stored = stored.clone();
            std::thread::spawn(move || {
                for _ in 0..2 {
                    let (mut sock, _) = listener.accept().unwrap();
                    let _ = sock.set_read_timeout(Some(Duration::from_secs(5)));
                    let mut buf = Vec::new();
                    let mut chunk = [0u8; 8192];
                    // baca header lalu body sesuai Content-Length
                    let mut header_end = None;
                    let mut content_len = 0usize;
                    loop {
                        match sock.read(&mut chunk) {
                            Ok(0) => break,
                            Ok(n) => {
                                buf.extend_from_slice(&chunk[..n]);
                                if header_end.is_none() {
                                    if let Some(p) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                                        header_end = Some(p + 4);
                                        let head = String::from_utf8_lossy(&buf[..p]).into_owned();
                                        for l in head.lines() {
                                            if let Some((k, v)) = l.split_once(':') {
                                                if k.eq_ignore_ascii_case("content-length") {
                                                    content_len = v.trim().parse().unwrap_or(0);
                                                }
                                            }
                                        }
                                    }
                                }
                                if let Some(he) = header_end {
                                    if buf.len() >= he + content_len { break; }
                                }
                            }
                            Err(_) => break,
                        }
                    }
                    let head = String::from_utf8_lossy(&buf).into_owned();
                    if head.starts_with("PUT") {
                        let he = header_end.unwrap_or(buf.len());
                        *stored.lock().unwrap() =
                            String::from_utf8_lossy(&buf[he..]).into_owned();
                        let _ = sock.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok");
                    } else {
                        let body = stored.lock().unwrap().clone();
                        let _ = sock.write_all(format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                            body.len(), body).as_bytes());
                    }
                }
            });
        }
        let url = format!("http://127.0.0.1:{}/relay", port);
        let blob = encrypt_export_iter("{\"relay\":true}", "sandi-relay-1", 1_000).unwrap();
        relay_put(&url, &blob).unwrap();
        assert!(!stored.lock().unwrap().contains("\"relay\":true"));
        assert_eq!(relay_get(&url, "sandi-relay-1").unwrap(), "{\"relay\":true}");
    }
    #[test]
    fn theme_parse_validate_contrast() {
        let t = parse_theme_json(EXAMPLE_THEME_JSON, "x").unwrap();
        assert_eq!(t.name, "Senja Contoh");
        assert_eq!(t.accent, [0xff, 0xb4, 0x54]);
        assert!(t.warnings.is_empty());
        // warna sebagian: sisanya bawaan gelap
        let t2 = parse_theme_json(
            r##"{"name":"Minimal","colors":{"accent":"#0f0"}}"##, "x").unwrap();
        assert_eq!(t2.accent, [0, 255, 0]);
        assert_eq!(t2.bg, [0, 0, 0]);
        assert!(parse_theme_json(r#"{"name":"X","colors":{"bg":"merah"}}"#, "x").is_err());
        assert!(parse_theme_json(r#"{"name":"X","script":"jahat","colors":{}}"#, "x").is_err());
        assert!(parse_theme_json("bukan json", "x").is_err());
        // kontras rendah diberi peringatan, bukan ditolak diam-diam
        let t3 = parse_theme_json(
            r##"{"name":"Pucat","colors":{"panel":"#777777","text":"#888888"}}"##, "x").unwrap();
        assert_eq!(t3.warnings.len(), 1);
        assert!(contrast_ratio([255, 255, 255], [0, 0, 0]) > 20.0);
    }
    #[test]
    fn theme_list_and_example_file() {
        let dir = std::env::temp_dir().join(format!("adiplay-theme-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let p = write_example_theme(&dir).unwrap();
        assert!(p.exists());
        std::fs::write(themes_dir(&dir).join("rusak.json"), "{oops").unwrap();
        let (themes, errors) = list_themes(&dir);
        assert_eq!(themes.len(), 1);
        assert_eq!(errors.len(), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }
    #[test]
    fn secrets_vault_roundtrip_not_plaintext() {
        let dir = std::env::temp_dir().join(format!("adiplay-vault-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let s = Secrets {
            lastfm_api_key: "key123".into(), lastfm_secret: "secret-xyz".into(),
            lastfm_session: "session-abc".into(), lastfm_user: "adi".into(),
            audd_token: "audd-token-1".into(),
        };
        save_secrets(&dir, &s).unwrap();
        let raw = std::fs::read(secrets_path(&dir)).unwrap();
        let raw_text = String::from_utf8_lossy(&raw);
        assert!(!raw_text.contains("secret-xyz"));
        assert!(!raw_text.contains("session-abc"));
        assert!(!raw_text.contains("audd-token-1"));
        assert_eq!(load_secrets(&dir).unwrap(), s);
        clear_secrets(&dir).unwrap();
        assert_eq!(load_secrets(&dir).unwrap(), Secrets::default());
        let _ = std::fs::remove_dir_all(&dir);
    }
    #[test]
    fn discord_validate_frame_activity() {
        assert!(validate_discord_client_id("123456789012345678").is_ok());
        assert!(validate_discord_client_id("123").is_err());
        assert!(validate_discord_client_id("12345678901234567a").is_err());
        let a = DiscordActivity {
            title: "Lagu Uji".into(), artist: "Artis Uji".into(), playing: true,
            start_epoch: 1000, end_epoch: 1200, large_image: "logo".into(),
        };
        let v = discord_activity_json(&a, 42, "7");
        assert_eq!(v["cmd"], "SET_ACTIVITY");
        assert_eq!(v["args"]["activity"]["details"], "Lagu Uji");
        assert_eq!(v["args"]["activity"]["timestamps"]["end"], 1200);
        let frame = discord_frame(1, &v);
        let (op, back) = discord_read_frame(&mut &frame[..]).unwrap();
        assert_eq!(op, 1);
        assert_eq!(back["args"]["pid"], 42);
        let paused = DiscordActivity { playing: false, ..a.clone() };
        let v2 = discord_activity_json(&paused, 42, "8");
        assert!(v2["args"]["activity"].get("timestamps").is_none());
        assert!(v2["args"]["activity"]["state"].as_str().unwrap().contains("jeda"));
    }
    #[cfg(unix)]
    #[test]
    fn discord_ipc_mock_handshake_and_activity() {
        // mock Discord: unix socket discord-ipc-0 di XDG_RUNTIME_DIR sementara
        let dir = std::env::temp_dir().join(format!("adiplay-discord-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let sock_path = dir.join("discord-ipc-0");
        let listener = std::os::unix::net::UnixListener::bind(&sock_path).unwrap();
        let seen: Arc<Mutex<Vec<serde_json::Value>>> = Arc::new(Mutex::new(Vec::new()));
        {
            let seen = seen.clone();
            std::thread::spawn(move || {
                if let Ok((mut s, _)) = listener.accept() {
                    let _ = s.set_read_timeout(Some(Duration::from_secs(5)));
                    // handshake
                    let (op, v) = discord_read_frame(&mut s).unwrap();
                    assert_eq!(op, 0);
                    seen.lock().unwrap().push(v);
                    let ready = serde_json::json!({ "cmd": "DISPATCH", "evt": "READY",
                        "data": { "user": { "username": "uji" } } });
                    s.write_all(&discord_frame(1, &ready)).unwrap();
                    // aktivitas
                    if let Ok((op2, v2)) = discord_read_frame(&mut s) {
                        assert_eq!(op2, 1);
                        seen.lock().unwrap().push(v2);
                    }
                }
            });
        }
        std::env::set_var("XDG_RUNTIME_DIR", &dir);
        let client = DiscordClient::start("123456789012345678".into()).unwrap();
        client.set_activity(DiscordActivity {
            title: "Lagu Mock".into(), artist: "Artis Mock".into(), playing: true,
            start_epoch: 1000, end_epoch: 0, large_image: String::new(),
        });
        let deadline = std::time::Instant::now() + Duration::from_secs(6);
        while std::time::Instant::now() < deadline && seen.lock().unwrap().len() < 2 {
            std::thread::sleep(Duration::from_millis(100));
        }
        let got = seen.lock().unwrap().clone();
        assert_eq!(got.len(), 2, "status: {}", client.status());
        assert_eq!(got[0]["client_id"], "123456789012345678");
        assert_eq!(got[1]["args"]["activity"]["details"], "Lagu Mock");
        client.stop();
        std::env::remove_var("XDG_RUNTIME_DIR");
        let _ = std::fs::remove_dir_all(&dir);
    }
    #[test]
    fn lastfm_sign_and_eligibility_and_errors() {
        // contoh tanda tangan: urut alfabet k+v lalu secret, MD5
        let mut p = BTreeMap::new();
        p.insert("method".into(), "auth.getSession".into());
        p.insert("api_key".into(), "KEY".into());
        p.insert("token".into(), "TOK".into());
        p.insert("format".into(), "json".into()); // tidak ikut
        use md5::Digest as _;
        let expect = hex_encode(&md5::Md5::digest(
            b"api_keyKEYmethodauth.getSessiontokenTOKSECRET"));
        assert_eq!(lastfm_sign(&p, "SECRET"), expect);
        assert!(lastfm_auth_url("K E Y", "T").contains("api_key=K%20E%20Y"));
        assert!(!scrobble_eligible(30.0, 30.0));
        assert!(scrobble_eligible(200.0, 100.0));
        assert!(!scrobble_eligible(200.0, 99.0));
        assert!(scrobble_eligible(1000.0, 240.0));
        assert!(lastfm_check(&serde_json::json!({"error": 9, "message": "Invalid session"})).is_err());
        assert!(lastfm_check(&serde_json::json!({"session": {}})).is_ok());
    }
    #[test]
    fn dlna_parse_description_and_ssdp() {
        let xml = r#"<?xml version="1.0"?>
        <root xmlns="urn:schemas-upnp-org:device-1-0">
          <URLBase>http://192.168.1.20:49152/</URLBase>
          <device><friendlyName>TV Ruang Tamu</friendlyName>
          <UDN>uuid:abc-123</UDN>
          <serviceList>
            <service><serviceType>urn:schemas-upnp-org:service:RenderingControl:1</serviceType>
              <controlURL>/rc</controlURL></service>
            <service><serviceType>urn:schemas-upnp-org:service:AVTransport:1</serviceType>
              <controlURL>/avt/control</controlURL></service>
          </serviceList></device></root>"#;
        let r = parse_dlna_description(xml, "http://192.168.1.20:49152/desc.xml").unwrap();
        assert_eq!(r.name, "TV Ruang Tamu");
        assert_eq!(r.control_url, "http://192.168.1.20:49152/avt/control");
        assert_eq!(r.udn, "uuid:abc-123");
        // tanpa AVTransport -> bukan renderer yang bisa diputar
        assert!(parse_dlna_description(
            "<root><device><friendlyName>X</friendlyName></device></root>",
            "http://x/d.xml").is_none());
        let ssdp = "HTTP/1.1 200 OK\r\nLOCATION: http://192.168.1.20/desc.xml\r\nST: x\r\n\r\n";
        assert_eq!(parse_ssdp_location(ssdp).unwrap(), "http://192.168.1.20/desc.xml");
        let didl = dlna_didl("http://192.168.1.5:9/cast/t/stream",
            "Lagu <Uji> & Co", "Artis", "", "audio/mp4");
        assert!(didl.contains("Lagu &lt;Uji&gt; &amp; Co"));
        assert!(didl.contains("http-get:*:audio/mp4:*"));
    }
    #[test]
    fn dlna_soap_mock_renderer() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let actions: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
        {
            let actions = actions.clone();
            std::thread::spawn(move || {
                for _ in 0..3 {
                    let (mut sock, _) = listener.accept().unwrap();
                    let _ = sock.set_read_timeout(Some(Duration::from_secs(5)));
                    let mut buf = Vec::new();
                    let mut chunk = [0u8; 8192];
                    let mut he = None; let mut cl = 0usize;
                    loop {
                        match sock.read(&mut chunk) {
                            Ok(0) => break,
                            Ok(n) => {
                                buf.extend_from_slice(&chunk[..n]);
                                if he.is_none() {
                                    if let Some(p) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                                        he = Some(p + 4);
                                        for l in String::from_utf8_lossy(&buf[..p]).lines() {
                                            if let Some((k, v)) = l.split_once(':') {
                                                if k.eq_ignore_ascii_case("content-length") {
                                                    cl = v.trim().parse().unwrap_or(0);
                                                }
                                            }
                                        }
                                    }
                                }
                                if let Some(h) = he { if buf.len() >= h + cl { break; } }
                            }
                            Err(_) => break,
                        }
                    }
                    let text = String::from_utf8_lossy(&buf).into_owned();
                    for a in ["SetAVTransportURI", "Play", "Stop"] {
                        if text.contains(&format!("#{}", a)) {
                            actions.lock().unwrap().push(a.to_string());
                        }
                    }
                    let body = "<s:Envelope><s:Body><u:Response/></s:Body></s:Envelope>";
                    let _ = sock.write_all(format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: text/xml\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        body.len(), body).as_bytes());
                }
            });
        }
        let r = DlnaRenderer {
            name: "Mock TV".into(), location: String::new(),
            control_url: format!("http://127.0.0.1:{}/avt", port), udn: String::new(),
        };
        let msg = dlna_play(&r, "http://192.168.1.5:9/cast/t/stream",
            "Lagu", "Artis", "", "audio/mp4").unwrap();
        assert!(msg.contains("Mock TV"));
        dlna_stop(&r).unwrap();
        assert_eq!(*actions.lock().unwrap(),
            vec!["SetAVTransportURI".to_string(), "Play".into(), "Stop".into()]);
    }
    #[test]
    fn mdns_googlecast_parse() {
        // bangun paket jawaban: PTR + SRV + TXT + A dengan kompresi nama
        let instance = "Chromecast-Uji._googlecast._tcp.local";
        let host = "Chromecast-Uji.local";
        let mut pkt = Vec::new();
        pkt.extend_from_slice(&[0, 0, 0x84, 0x00, 0, 0, 0, 4, 0, 0, 0, 0]);
        let rr = |pkt: &mut Vec<u8>, name: &str, rtype: u16, rdata: &[u8]| {
            pkt.extend_from_slice(&dns_encode_name(name));
            pkt.extend_from_slice(&rtype.to_be_bytes());
            pkt.extend_from_slice(&1u16.to_be_bytes());      // IN
            pkt.extend_from_slice(&120u32.to_be_bytes());    // TTL
            pkt.extend_from_slice(&(rdata.len() as u16).to_be_bytes());
            pkt.extend_from_slice(rdata);
        };
        rr(&mut pkt, "_googlecast._tcp.local", 12, &dns_encode_name(instance));
        let mut srv = Vec::new();
        srv.extend_from_slice(&[0, 0, 0, 0]);                  // priority, weight
        srv.extend_from_slice(&8009u16.to_be_bytes());
        srv.extend_from_slice(&dns_encode_name(host));
        rr(&mut pkt, instance, 33, &srv);
        let mut txt = Vec::new();
        for s in ["fn=TV Kamar", "md=Chromecast", "id=abc"] {
            txt.push(s.len() as u8);
            txt.extend_from_slice(s.as_bytes());
        }
        rr(&mut pkt, instance, 16, &txt);
        rr(&mut pkt, host, 1, &[192, 168, 1, 33]);
        let devices = parse_mdns_googlecast(&pkt);
        assert_eq!(devices.len(), 1);
        assert_eq!(devices[0].name, "TV Kamar");
        assert_eq!(devices[0].host, "192.168.1.33");
        assert_eq!(devices[0].port, 8009);
        assert_eq!(devices[0].model, "Chromecast");
        assert!(parse_mdns_googlecast(&[0u8; 4]).is_empty());
    }
    #[test]
    fn cast_proto_roundtrip_and_load() {
        let frame = cast_proto_encode("sender-0", "receiver-0",
            "urn:x-cast:com.google.cast.receiver",
            "{\"type\":\"LAUNCH\",\"appId\":\"CC1AD845\",\"requestId\":1}");
        let len = u32::from_be_bytes(frame[0..4].try_into().unwrap()) as usize;
        assert_eq!(len, frame.len() - 4);
        let (src, dst, ns, payload) = cast_proto_decode(&frame[4..]).unwrap();
        assert_eq!(src, "sender-0");
        assert_eq!(dst, "receiver-0");
        assert_eq!(ns, "urn:x-cast:com.google.cast.receiver");
        assert!(payload.contains("CC1AD845"));
        let load: serde_json::Value = serde_json::from_str(&cast_load_payload(
            "http://192.168.1.5:9/cast/t/stream", "Lagu", "Artis",
            "https://x/y.jpg", "audio/mp4", 2)).unwrap();
        assert_eq!(load["type"], "LOAD");
        assert_eq!(load["media"]["contentType"], "audio/mp4");
        assert_eq!(load["media"]["metadata"]["title"], "Lagu");
    }
    #[test]
    fn audd_wav_downmix_multipart_parse() {
        let wav = wav_encode_mono16(&[0.0, 0.5, -0.5, 1.0], 44100);
        assert_eq!(&wav[0..4], b"RIFF");
        assert_eq!(&wav[8..12], b"WAVE");
        assert_eq!(wav.len(), 44 + 8);
        // stereo 48k -> mono 44,1k
        let stereo: Vec<f32> = (0..4800).flat_map(|_| [0.4f32, 0.6]).collect();
        let mono = downmix_resample(&stereo, 2, 48000, 44100);
        assert_eq!(mono.len(), 4410);
        assert!((mono[100] - 0.5).abs() < 0.01);
        let body = audd_multipart("TOKEN-UJI", &wav, "batas123");
        let text = String::from_utf8_lossy(&body);
        assert!(text.contains("name=\"api_token\""));
        assert!(text.contains("TOKEN-UJI"));
        assert!(text.contains("filename=\"adiplay-mic.wav\""));
        assert!(text.ends_with("--batas123--\r\n"));
        let ok = serde_json::json!({ "status": "success", "result": {
            "artist": "Artis", "title": "Judul", "album": "Alb",
            "timecode": "00:42", "song_link": "https://lis.tn/x" } });
        let r = parse_audd_response(&ok).unwrap().unwrap();
        assert_eq!((r.artist.as_str(), r.title.as_str()), ("Artis", "Judul"));
        assert!(parse_audd_response(
            &serde_json::json!({ "status": "success", "result": null }))
            .unwrap().is_none());
        assert!(parse_audd_response(&serde_json::json!({
            "status": "error",
            "error": { "error_code": 900, "error_message": "token salah" } })).is_err());
    }
}
