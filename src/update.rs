//! Pembaruan otomatis dari GitHub Releases (repo publik `0xAstrophile/AdiPlay`).
//!
//! Alur jujur, tanpa dummy:
//! 1. `check_latest` — GET `releases/latest` GitHub API, bandingkan tag
//!    dengan versi berjalan. Dipanggil dari thread latar (non-blocking).
//! 2. `download_and_verify` — unduh asset Setup (`.exe` berisi "setup"/
//!    "installer") sambil menghitung SHA-256 + MD5, lalu cocokkan dengan
//!    SEMUA sumber checksum yang tersedia: field `digest` asset dari API
//!    GitHub, asset `<setup>.sha256` / `<setup>.md5`, dan file checksum
//!    umum (mis. `SHA256SUMS`). Bila tidak ada satu pun sumber checksum,
//!    unduhan DIBATALKAN sebelum mulai — file tak terverifikasi tidak
//!    pernah dipasang diam-diam. Mismatch = file parsial dihapus + error.
//! 3. `launch_installer` — Windows: jalankan Setup dengan `/S` (NSIS
//!    silent, timpa instalasi lama di folder yang sama); pemanggil lalu
//!    keluar dari app agar file EXE yang sedang jalan bisa ditimpa.
//!    Non-Windows: error jujur, pemanggil menampilkan link halaman rilis.

use md5::Digest as _; // trait Digest yang sama untuk sha2::Sha256 & md5::Md5
use serde_json::Value;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

pub const REPO: &str = "0xAstrophile/AdiPlay";
pub const LATEST_API: &str =
    "https://api.github.com/repos/0xAstrophile/AdiPlay/releases/latest";
pub const RELEASES_PAGE: &str = "https://github.com/0xAstrophile/AdiPlay/releases";

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Asset {
    pub name: String,
    pub url: String, // browser_download_url
    pub size: u64,
    pub digest: Option<String>, // mis. "sha256:<hex>" dari API GitHub
}

#[derive(Clone, Debug, Default)]
pub struct ReleaseInfo {
    pub tag: String,
    pub name: String,
    pub notes: String,
    pub html_url: String,
    pub published_at: String,
    pub setup: Option<Asset>,
    /// Asset checksum pendamping: `<setup>.sha256`, `<setup>.md5`,
    /// atau file umum seperti `SHA256SUMS` / `checksums.txt`.
    pub checksum_assets: Vec<Asset>,
}

#[derive(Clone, Debug)]
pub struct Downloaded {
    pub path: PathBuf,
    pub size: u64,
    pub sha256: String,
    pub md5: String,
    /// Label sumber yang benar-benar cocok, mis. "SHA-256 (digest GitHub)".
    pub verified: Vec<String>,
}

// ---------- versi ----------

/// "v3.1.3-native" / "3.1.3" / "v3.2" -> [3,1,3] / [3,2].
/// Suffix setelah '-' atau '+' dibuang; komponen non-angka = None.
pub fn parse_version(s: &str) -> Option<Vec<u64>> {
    let t = s.trim().trim_start_matches(['v', 'V']);
    let core = t.split(['-', '+']).next().unwrap_or("").trim();
    if core.is_empty() {
        return None;
    }
    let mut out = Vec::new();
    for part in core.split('.') {
        if part.is_empty() || !part.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        out.push(part.parse::<u64>().ok()?);
    }
    if out.is_empty() {
        None
    } else {
        Some(out)
    }
}

/// true bila `candidate` lebih baru dari `current` (banding per komponen,
/// komponen hilang dianggap 0, jadi 3.1.10 > 3.1.9 dan 3.2 == 3.2.0).
pub fn is_newer(current: &str, candidate: &str) -> Option<bool> {
    let cur = parse_version(current)?;
    let cand = parse_version(candidate)?;
    let n = cur.len().max(cand.len());
    for i in 0..n {
        let a = cur.get(i).copied().unwrap_or(0);
        let b = cand.get(i).copied().unwrap_or(0);
        if b != a {
            return Some(b > a);
        }
    }
    Some(false)
}

// ---------- parsing rilis ----------

fn asset_of(v: &Value) -> Option<Asset> {
    let name = v.get("name")?.as_str()?.trim().to_string();
    let url = v
        .get("browser_download_url")?
        .as_str()?
        .trim()
        .to_string();
    if name.is_empty() || url.is_empty() {
        return None;
    }
    Some(Asset {
        name,
        url,
        size: v.get("size").and_then(|x| x.as_u64()).unwrap_or(0),
        digest: v
            .get("digest")
            .and_then(|x| x.as_str())
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty()),
    })
}

/// Skor asset Setup: hanya `.exe` berisi "setup"/"installer" (bukan
/// uninstaller). "native" didahulukan karena app ini AdiPlay-Native.
fn setup_score(name: &str) -> Option<i32> {
    let n = name.to_lowercase();
    if !n.ends_with(".exe") || n.contains("uninstall") {
        return None;
    }
    if !n.contains("setup") && !n.contains("installer") {
        return None;
    }
    let mut score = 0;
    if n.contains("adiplay") {
        score += 2;
    }
    if n.contains("native") {
        score += 4;
    }
    if n.contains("setup") {
        score += 1;
    }
    Some(score)
}

fn is_checksum_asset(name: &str, setup_name: Option<&str>) -> bool {
    let n = name.to_lowercase();
    if let Some(s) = setup_name {
        let s = s.to_lowercase();
        if n == format!("{}.sha256", s)
            || n == format!("{}.md5", s)
            || n == format!("{}.sha256sum", s)
            || n == format!("{}.md5sum", s)
        {
            return true;
        }
        // "AdiPlay-Native-Setup.sha256" (tanpa .exe)
        if let Some(stem) = s.strip_suffix(".exe") {
            if n == format!("{}.sha256", stem) || n == format!("{}.md5", stem) {
                return true;
            }
        }
    }
    // Hanya checksum aset Setup yang sama persis, atau file gabungan
    // bernama umum. Checksum aset lain (Portable/MSI/APK) TIDAK boleh
    // ikut dibandingkan ke Setup.
    matches!(n.as_str(), "sha256sums" | "sha256sums.txt" | "md5sums" | "md5sums.txt"
        | "checksums.txt" | "checksums.sha256" | "checksums.md5")
}

pub fn parse_release_json(v: &Value) -> Result<ReleaseInfo, String> {
    let tag = v
        .get("tag_name")
        .and_then(|x| x.as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    if tag.is_empty() {
        return Err("Respons GitHub tidak berisi tag_name rilis.".into());
    }
    if parse_version(&tag).is_none() {
        return Err(format!(
            "Tag rilis \"{}\" tidak dikenali sebagai nomor versi, pembaruan tidak dilanjutkan.",
            tag
        ));
    }
    let assets: Vec<Asset> = v
        .get("assets")
        .and_then(|a| a.as_array())
        .map(|a| a.iter().filter_map(asset_of).collect())
        .unwrap_or_default();
    let setup = assets
        .iter()
        .filter_map(|a| setup_score(&a.name).map(|s| (s, a.clone())))
        .max_by_key(|(s, _)| *s)
        .map(|(_, a)| a);
    let setup_name = setup.as_ref().map(|a| a.name.as_str());
    let checksum_assets: Vec<Asset> = assets
        .iter()
        .filter(|a| Some(a.name.as_str()) != setup_name && is_checksum_asset(&a.name, setup_name))
        .cloned()
        .collect();
    Ok(ReleaseInfo {
        name: v
            .get("name")
            .and_then(|x| x.as_str())
            .unwrap_or("")
            .trim()
            .to_string(),
        notes: v
            .get("body")
            .and_then(|x| x.as_str())
            .unwrap_or("")
            .trim()
            .to_string(),
        html_url: v
            .get("html_url")
            .and_then(|x| x.as_str())
            .unwrap_or(RELEASES_PAGE)
            .trim()
            .to_string(),
        published_at: v
            .get("published_at")
            .and_then(|x| x.as_str())
            .unwrap_or("")
            .trim()
            .to_string(),
        tag,
        setup,
        checksum_assets,
    })
}

// ---------- jaringan ----------

fn client(timeout_secs: u64) -> Result<reqwest::blocking::Client, String> {
    reqwest::blocking::Client::builder()
        .timeout(std::time::Duration::from_secs(timeout_secs))
        .user_agent(concat!("AdiPlay-Native/", env!("CARGO_PKG_VERSION")))
        .build()
        .map_err(|e| format!("Klien HTTP gagal dibuat: {}", e))
}

fn http_err(context: &str, status: reqwest::StatusCode, body: &str) -> String {
    // pesan GitHub (mis. rate limit) bila ada, dipotong seperlunya
    let msg = serde_json::from_str::<Value>(body)
        .ok()
        .and_then(|v| {
            v.get("message")
                .and_then(|m| m.as_str())
                .map(|s| s.to_string())
        })
        .unwrap_or_default();
    let extra = if msg.is_empty() {
        String::new()
    } else {
        format!(" — {}", msg.chars().take(160).collect::<String>())
    };
    if status.as_u16() == 404 {
        format!("{}: belum ada rilis di GitHub (HTTP 404){}.", context, extra)
    } else if status.as_u16() == 403 || status.as_u16() == 429 {
        format!(
            "{}: GitHub membatasi permintaan (HTTP {}){}. Coba lagi nanti.",
            context, status, extra
        )
    } else {
        format!("{}: HTTP {}{}.", context, status, extra)
    }
}

/// Cek rilis terbaru. Return (rilis, apakah lebih baru dari `current`).
/// Blocking — panggil dari thread latar.
pub fn check_latest(current: &str) -> Result<(ReleaseInfo, bool), String> {
    let c = client(20)?;
    let resp = c
        .get(LATEST_API)
        .header("Accept", "application/vnd.github+json")
        .header("X-GitHub-Api-Version", "2022-11-28")
        .send()
        .map_err(|e| format!("Cek pembaruan gagal (jaringan): {}", e))?;
    let status = resp.status();
    let body = resp
        .text()
        .map_err(|e| format!("Cek pembaruan gagal membaca respons: {}", e))?;
    if !status.is_success() {
        return Err(http_err("Cek pembaruan gagal", status, &body));
    }
    let v: Value = serde_json::from_str(&body)
        .map_err(|e| format!("Respons GitHub tidak valid (JSON): {}", e))?;
    let rel = parse_release_json(&v)?;
    let newer = is_newer(current, &rel.tag).ok_or_else(|| {
        format!(
            "Versi berjalan \"{}\" atau tag \"{}\" tidak bisa dibandingkan.",
            current, rel.tag
        )
    })?;
    Ok((rel, newer))
}

// ---------- checksum ----------

#[derive(Clone, Copy, PartialEq, Debug)]
enum Algo {
    Sha256,
    Md5,
}
impl Algo {
    fn label(self) -> &'static str {
        match self {
            Algo::Sha256 => "SHA-256",
            Algo::Md5 => "MD5",
        }
    }
    fn hex_len(self) -> usize {
        match self {
            Algo::Sha256 => 64,
            Algo::Md5 => 32,
        }
    }
}

fn is_hex_of(s: &str, len: usize) -> bool {
    s.len() == len && s.bytes().all(|b| b.is_ascii_hexdigit())
}

/// Ambil hash untuk `filename` dari isi file checksum.
/// Format yang diterima: "<hex>  nama", "<hex> *nama",
/// "SHA256(nama)= <hex>", "nama: <hex>", atau file berisi satu hash saja.
/// Bila banyak baris dan tidak ada yang menyebut nama file: None
/// (ambigu — tidak menebak).
fn parse_checksum_text(text: &str, filename: &str, algo: Algo) -> Option<String> { parse_checksum_text_strict(text, filename, algo, false) }
fn parse_checksum_text_strict(text: &str, filename: &str, algo: Algo, require_name: bool) -> Option<String> {
    let len = algo.hex_len();
    let mut all: Vec<String> = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let hashes: Vec<String> = line
            .split(|c: char| !c.is_ascii_hexdigit())
            .filter(|t| is_hex_of(t, len))
            .map(|t| t.to_lowercase())
            .collect();
        if hashes.is_empty() {
            continue;
        }
        if line.contains(filename) {
            return hashes.into_iter().next();
        }
        all.extend(hashes);
    }
    if require_name { return None; }
    all.sort();
    all.dedup();
    if all.len() == 1 {
        all.into_iter().next()
    } else {
        None
    }
}

/// "sha256:<hex>" / "md5:<hex>" dari field digest API GitHub.
fn parse_digest(digest: &str) -> Option<(Algo, String)> {
    let (algo_s, hex) = digest.trim().split_once(':')?;
    let algo = match algo_s.trim().to_lowercase().as_str() {
        "sha256" => Algo::Sha256,
        "md5" => Algo::Md5,
        _ => return None,
    };
    let hex = hex.trim().to_lowercase();
    if is_hex_of(&hex, algo.hex_len()) {
        Some((algo, hex))
    } else {
        None
    }
}

fn algo_of_checksum_asset(name: &str) -> Option<Algo> {
    let n = name.to_lowercase();
    if n.contains("sha256") {
        Some(Algo::Sha256)
    } else if n.contains("md5") {
        Some(Algo::Md5)
    } else {
        None // checksums.txt umum: coba dua-duanya di pemanggil
    }
}

fn valid_asset_url(url: &str) -> bool {
    url.starts_with("https://github.com/0xAstrophile/AdiPlay/releases/download/")
}

/// Kumpulkan semua checksum yang diharapkan beserta label sumbernya.
/// Error bila file checksum ada tapi tidak bisa diambil/dibaca — lebih
/// baik batal daripada memasang tanpa verifikasi yang dijanjikan.
fn expected_checksums(
    c: &reqwest::blocking::Client,
    rel: &ReleaseInfo,
    setup: &Asset,
) -> Result<Vec<(Algo, String, String)>, String> {
    let mut out: Vec<(Algo, String, String)> = Vec::new();
    if let Some(d) = &setup.digest {
        if let Some((algo, hex)) = parse_digest(d) {
            out.push((algo, hex, format!("{} (digest GitHub)", algo.label())));
        }
    }
    for a in &rel.checksum_assets {
        if !valid_asset_url(&a.url) {
            return Err(format!(
                "URL file checksum \"{}\" tidak berasal dari rilis repo ini, dibatalkan.",
                a.name
            ));
        }
        let resp = c
            .get(&a.url)
            .header("Accept", "application/octet-stream")
            .send()
            .map_err(|e| format!("Unduh file checksum {} gagal: {}", a.name, e))?;
        let status = resp.status();
        let text = resp
            .text()
            .map_err(|e| format!("Baca file checksum {} gagal: {}", a.name, e))?;
        if !status.is_success() {
            return Err(http_err(
                &format!("Unduh file checksum {} gagal", a.name),
                status,
                &text,
            ));
        }
        if text.len() > 1_000_000 {
            return Err(format!("File checksum {} terlalu besar, dibatalkan.", a.name));
        }
        let algos: Vec<Algo> = match algo_of_checksum_asset(&a.name) {
            Some(algo) => vec![algo],
            None => vec![Algo::Sha256, Algo::Md5],
        };
        let mut found = false;
        for algo in algos {
            let exact_asset = a.name.to_lowercase().starts_with(&setup.name.to_lowercase());
            if let Some(hex) = parse_checksum_text_strict(&text, &setup.name, algo, !exact_asset) {
                out.push((algo, hex, format!("{} ({})", algo.label(), a.name)));
                found = true;
            }
        }
        if !found {
            return Err(format!(
                "File checksum {} tidak berisi {} untuk {}, dibatalkan agar tidak memasang file tak terverifikasi.",
                a.name,
                algo_of_checksum_asset(&a.name)
                    .map(|a| a.label())
                    .unwrap_or("checksum"),
                setup.name
            ));
        }
    }
    Ok(out)
}

fn hex_of(bytes: &[u8]) -> String {
    let mut s = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        s += &format!("{:02x}", b);
    }
    s
}

/// Nama file aman dari nama asset (buang path, karakter aneh).
fn sanitize_filename(name: &str) -> String {
    let base = name.rsplit(['/', '\\']).next().unwrap_or("").trim();
    let clean: String = base
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | ' ') {
                c
            } else {
                '_'
            }
        })
        .collect();
    let clean = clean.trim().trim_start_matches('.').to_string();
    if clean.is_empty() {
        "AdiPlay-Native-Setup.exe".to_string()
    } else {
        clean
    }
}

/// Unduh asset Setup ke `dest_dir`, verifikasi semua checksum yang
/// tersedia. `progress(terunduh, total)` dipanggil tiap potongan;
/// total 0 = tidak diketahui. Blocking — panggil dari thread latar.
pub fn download_and_verify(
    rel: &ReleaseInfo,
    dest_dir: &Path,
    progress: &mut dyn FnMut(u64, u64),
) -> Result<Downloaded, String> {
    let setup = rel.setup.clone().ok_or_else(|| {
        format!(
            "Rilis {} tidak berisi asset Setup (.exe) untuk Windows. Buka halaman rilis untuk unduh manual: {}",
            rel.tag, rel.html_url
        )
    })?;
    if !valid_asset_url(&setup.url) {
        return Err(format!(
            "URL asset \"{}\" tidak berasal dari rilis repo ini, dibatalkan.",
            setup.name
        ));
    }
    let c = client(600)?;
    // Verifikasi dulu ketersediaan checksum SEBELUM mengunduh file besar.
    let expected = expected_checksums(&c, rel, &setup)?;
    if expected.is_empty() {
        return Err(format!(
            "Rilis {} tidak menyediakan checksum SHA-256/MD5 (digest GitHub maupun file .sha256/.md5), jadi unduhan dibatalkan agar tidak memasang file tak terverifikasi. Unduh manual dari {} bila tetap ingin.",
            rel.tag, rel.html_url
        ));
    }

    std::fs::create_dir_all(dest_dir)
        .map_err(|e| format!("Folder unduhan pembaruan tidak bisa dibuat: {}", e))?;
    let filename = sanitize_filename(&setup.name);
    let part_path = dest_dir.join(format!("{}.part", filename));
    let final_path = dest_dir.join(&filename);
    let _ = std::fs::remove_file(&part_path);

    let mut resp = c
        .get(&setup.url)
        .header("Accept", "application/octet-stream")
        .send()
        .map_err(|e| format!("Unduh {} gagal (jaringan): {}", setup.name, e))?;
    let status = resp.status();
    if !status.is_success() {
        let body = resp.text().unwrap_or_default();
        return Err(http_err(
            &format!("Unduh {} gagal", setup.name),
            status,
            &body,
        ));
    }
    let total = resp.content_length().unwrap_or(setup.size);
    progress(0, total);

    let mut file = std::fs::File::create(&part_path)
        .map_err(|e| format!("File unduhan tidak bisa dibuat: {}", e))?;
    let mut sha = sha2::Sha256::new();
    let mut md5h = md5::Md5::new();
    let mut got: u64 = 0;
    let mut buf = [0u8; 64 * 1024];
    let read_result = loop {
        match resp.read(&mut buf) {
            Ok(0) => break Ok(()),
            Ok(n) => {
                if let Err(e) = file.write_all(&buf[..n]) {
                    break Err(format!("Menulis file unduhan gagal: {}", e));
                }
                sha.update(&buf[..n]);
                md5h.update(&buf[..n]);
                got += n as u64;
                progress(got, total);
            }
            Err(e) => break Err(format!("Unduh {} terputus: {}", setup.name, e)),
        }
    };
    if let Err(e) = read_result {
        drop(file);
        let _ = std::fs::remove_file(&part_path);
        return Err(e);
    }
    if let Err(e) = file.sync_all() {
        drop(file);
        let _ = std::fs::remove_file(&part_path);
        return Err(format!("Menyimpan file unduhan gagal: {}", e));
    }
    drop(file);

    if setup.size > 0 && got != setup.size {
        let _ = std::fs::remove_file(&part_path);
        return Err(format!(
            "Ukuran unduhan tidak cocok: dapat {} byte, asset GitHub {} byte. File dibuang, coba lagi.",
            got, setup.size
        ));
    }
    let sha_hex = hex_of(&sha.finalize());
    let md5_hex = hex_of(&md5h.finalize());
    let mut verified: Vec<String> = Vec::new();
    for (algo, want, label) in &expected {
        let have = match algo {
            Algo::Sha256 => &sha_hex,
            Algo::Md5 => &md5_hex,
        };
        if have != want {
            let _ = std::fs::remove_file(&part_path);
            return Err(format!(
                "Checksum {} TIDAK cocok ({}): diharapkan {}, hasil unduhan {}. File dibuang dan TIDAK dipasang.",
                algo.label(),
                label,
                want,
                have
            ));
        }
        if !verified.contains(label) {
            verified.push(label.clone());
        }
    }

    // Timpa file final lama (unduhan terverifikasi sebelumnya) bila ada.
    let _ = std::fs::remove_file(&final_path);
    std::fs::rename(&part_path, &final_path).map_err(|e| {
        format!(
            "File terverifikasi tidak bisa dipindah ke {}: {}",
            final_path.to_string_lossy(),
            e
        )
    })?;
    progress(got, if total > 0 { total } else { got });
    Ok(Downloaded {
        path: final_path,
        size: got,
        sha256: sha_hex,
        md5: md5_hex,
        verified,
    })
}

// ---------- pasang / buka link ----------

/// Windows: jalankan installer NSIS silent (`/S`, timpa folder instalasi
/// yang sama). Pemanggil WAJIB keluar dari app sesudah ini berhasil,
/// agar EXE lama yang sedang jalan bisa ditimpa installer.
/// Non-Windows: error jujur (tidak menjalankan .exe Windows).
// Di non-Windows pemanggil tidak memanggil ini (tampil link/catatan),
// tapi fungsi tetap jujur menolak menjalankan .exe Windows.
#[cfg_attr(not(windows), allow(dead_code))]
pub fn launch_installer(path: &Path) -> Result<(), String> {
    if !path.is_file() {
        return Err(format!(
            "File installer tidak ditemukan: {}",
            path.to_string_lossy()
        ));
    }
    #[cfg(windows)]
    {
        std::process::Command::new(path)
            .arg("/S")
            .spawn()
            .map(|_| ())
            .map_err(|e| format!("Installer gagal dijalankan: {}", e))
    }
    #[cfg(not(windows))]
    {
        Err(format!(
            "Pasang otomatis hanya di Windows. File Setup Windows ada di {} — salin ke PC Windows, atau buka {}",
            path.to_string_lossy(),
            RELEASES_PAGE
        ))
    }
}

/// Buka halaman rilis repo ini di browser bawaan. Hanya URL repo ini
/// yang diterima (bukan URL sembarang dari respons jaringan).
pub fn open_url(url: &str) -> Result<(), String> {
    let ok = url.starts_with("https://github.com/0xAstrophile/AdiPlay")
        && !url.chars().any(|c| c.is_whitespace() || c == '"' || c == '\'');
    if !ok {
        return Err(format!("Link tidak dibuka karena bukan halaman repo AdiPlay: {}", url));
    }
    #[cfg(windows)]
    let mut cmd = {
        let mut c = std::process::Command::new("cmd");
        c.args(["/C", "start", "", url]);
        c
    };
    #[cfg(target_os = "macos")]
    let mut cmd = {
        let mut c = std::process::Command::new("open");
        c.arg(url);
        c
    };
    #[cfg(all(not(windows), not(target_os = "macos")))]
    let mut cmd = {
        let mut c = std::process::Command::new("xdg-open");
        c.arg(url);
        c
    };
    cmd.spawn()
        .map(|_| ())
        .map_err(|e| format!("Browser tidak bisa dibuka: {}. Linknya: {}", e, url))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn version_compare() {
        assert_eq!(parse_version("v3.1.3-native"), Some(vec![3, 1, 3]));
        assert_eq!(parse_version("3.1.3"), Some(vec![3, 1, 3]));
        assert_eq!(parse_version("v3.2"), Some(vec![3, 2]));
        assert_eq!(parse_version("rilis-baru"), None);
        assert_eq!(parse_version("v3..1"), None);
        assert_eq!(is_newer("v3.1.3-native", "v3.1.4-native"), Some(true));
        assert_eq!(is_newer("v3.1.3-native", "v3.1.3-native"), Some(false));
        assert_eq!(is_newer("v3.1.3-native", "v3.1.2"), Some(false));
        assert_eq!(is_newer("v3.1.9", "v3.1.10"), Some(true));
        assert_eq!(is_newer("v3.2.0", "v3.2"), Some(false));
        assert_eq!(is_newer("v3.1.3", "bukan-versi"), None);
    }

    fn sample_release() -> Value {
        json!({
            "tag_name": "v3.1.4-native",
            "name": "AdiPlay v3.1.4-native",
            "body": "Catatan rilis:\n- Pembaruan otomatis\n- Perbaikan lain",
            "html_url": "https://github.com/0xAstrophile/AdiPlay/releases/tag/v3.1.4-native",
            "published_at": "2026-12-26T00:00:00Z",
            "assets": [
                {"name": "AdiPlay-Native-Portable.zip", "size": 100,
                 "browser_download_url": "https://github.com/0xAstrophile/AdiPlay/releases/download/v3.1.4-native/AdiPlay-Native-Portable.zip"},
                {"name": "AdiPlay-Setup.exe", "size": 200,
                 "browser_download_url": "https://github.com/0xAstrophile/AdiPlay/releases/download/v3.1.4-native/AdiPlay-Setup.exe"},
                {"name": "AdiPlay-Native-Setup.exe", "size": 300,
                 "digest": format!("sha256:{}", "a".repeat(64)),
                 "browser_download_url": "https://github.com/0xAstrophile/AdiPlay/releases/download/v3.1.4-native/AdiPlay-Native-Setup.exe"},
                {"name": "AdiPlay-Native-Setup.exe.sha256", "size": 90,
                 "browser_download_url": "https://github.com/0xAstrophile/AdiPlay/releases/download/v3.1.4-native/AdiPlay-Native-Setup.exe.sha256"},
                {"name": "AdiPlay-Native-Setup.exe.md5", "size": 50,
                 "browser_download_url": "https://github.com/0xAstrophile/AdiPlay/releases/download/v3.1.4-native/AdiPlay-Native-Setup.exe.md5"},
                {"name": "AdiPlay-Native-Portable-v3.2.1.zip.md5", "size": 50,
                 "browser_download_url": "https://github.com/0xAstrophile/AdiPlay/releases/download/v3.1.4-native/AdiPlay-Native-Portable-v3.2.1.zip.md5"},
                {"name": "AdiPlay-Native.msi.sha256", "size": 90,
                 "browser_download_url": "https://github.com/0xAstrophile/AdiPlay/releases/download/v3.1.4-native/AdiPlay-Native.msi.sha256"},
                {"name": "Uninstall.exe", "size": 10,
                 "browser_download_url": "https://github.com/0xAstrophile/AdiPlay/releases/download/v3.1.4-native/Uninstall.exe"}
            ]
        })
    }

    #[test]
    fn parse_release_picks_native_setup_and_checksums() {
        let rel = parse_release_json(&sample_release()).unwrap();
        assert_eq!(rel.tag, "v3.1.4-native");
        assert!(rel.notes.contains("Pembaruan otomatis"));
        let setup = rel.setup.clone().unwrap();
        assert_eq!(setup.name, "AdiPlay-Native-Setup.exe");
        assert_eq!(setup.size, 300);
        assert!(setup.digest.is_some());
        let names: Vec<&str> = rel.checksum_assets.iter().map(|a| a.name.as_str()).collect();
        assert_eq!(
            names,
            vec![
                "AdiPlay-Native-Setup.exe.sha256",
                "AdiPlay-Native-Setup.exe.md5"
            ]
        );
        assert_eq!(is_newer("v3.1.3-native", &rel.tag), Some(true));
    }

    #[test]
    fn parse_release_without_setup_is_honest_none() {
        let v = json!({
            "tag_name": "v3.1.4-native",
            "html_url": "https://github.com/0xAstrophile/AdiPlay/releases/tag/v3.1.4-native",
            "assets": [
                {"name": "AdiPlay.apk", "size": 1,
                 "browser_download_url": "https://github.com/0xAstrophile/AdiPlay/releases/download/v3.1.4-native/AdiPlay.apk"}
            ]
        });
        let rel = parse_release_json(&v).unwrap();
        assert!(rel.setup.is_none());
        let dir = std::env::temp_dir().join("adiplay-update-test-nosetup");
        let err = download_and_verify(&rel, &dir, &mut |_, _| {}).unwrap_err();
        assert!(err.contains("tidak berisi asset Setup"), "{}", err);
    }

    #[test]
    fn parse_release_rejects_bad_tag() {
        let v = json!({"tag_name": "latest", "assets": []});
        assert!(parse_release_json(&v).is_err());
    }

    #[test]
    fn checksum_text_formats() {
        let sha = "b".repeat(64);
        let name = "AdiPlay-Native-Setup.exe";
        assert_eq!(
            parse_checksum_text(&format!("{}  {}\n", sha, name), name, Algo::Sha256),
            Some(sha.clone())
        );
        assert_eq!(
            parse_checksum_text(&format!("{} *{}\n", sha.to_uppercase(), name), name, Algo::Sha256),
            Some(sha.clone())
        );
        assert_eq!(
            parse_checksum_text(&format!("SHA256({})= {}\n", name, sha), name, Algo::Sha256),
            Some(sha.clone())
        );
        assert_eq!(
            parse_checksum_text(&format!("{}\n", sha), name, Algo::Sha256),
            Some(sha.clone())
        );
        // baris file lain tidak boleh tertukar
        let other = "c".repeat(64);
        let text = format!("{}  Lain.exe\n{}  {}\n", other, sha, name);
        assert_eq!(parse_checksum_text(&text, name, Algo::Sha256), Some(sha));
        // banyak hash tanpa nama file = ambigu
        let text = format!("{}\n{}\n", other, "d".repeat(64));
        assert_eq!(parse_checksum_text(&text, name, Algo::Sha256), None);
        // md5 32 hex, bukan sha256
        let md5 = "e".repeat(32);
        assert_eq!(
            parse_checksum_text(&format!("{}  {}\n", md5, name), name, Algo::Md5),
            Some(md5)
        );
        assert_eq!(
            parse_checksum_text(&format!("{}  {}\n", "e".repeat(32), name), name, Algo::Sha256),
            None
        );
    }

    #[test]
    fn digest_parse() {
        let sha = "f".repeat(64);
        assert_eq!(
            parse_digest(&format!("sha256:{}", sha)),
            Some((Algo::Sha256, sha))
        );
        assert_eq!(parse_digest("sha256:bukanhex"), None);
        assert_eq!(parse_digest("sha512:abcd"), None);
    }

    #[test]
    fn hash_vectors_abc() {
        // vektor dikenal: sha256("abc"), md5("abc")
        let mut sha = sha2::Sha256::new();
        sha.update(b"abc");
        assert_eq!(
            hex_of(&sha.finalize()),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        let mut m = md5::Md5::new();
        m.update(b"abc");
        assert_eq!(hex_of(&m.finalize()), "900150983cd24fb0d6963f7d28e17f72");
    }

    #[test]
    fn sanitize_and_url_guards() {
        assert_eq!(
            sanitize_filename("../../AdiPlay-Native-Setup.exe"),
            "AdiPlay-Native-Setup.exe"
        );
        assert_eq!(sanitize_filename("..\\jahat.exe"), "jahat.exe");
        assert!(valid_asset_url(
            "https://github.com/0xAstrophile/AdiPlay/releases/download/v1/AdiPlay-Native-Setup.exe"
        ));
        assert!(!valid_asset_url("https://contoh.com/AdiPlay-Native-Setup.exe"));
        assert!(open_url("https://contoh.com/jahat").is_err());
    }

    #[cfg(not(windows))]
    #[test]
    fn launch_installer_non_windows_is_honest_error() {
        let p = std::env::temp_dir().join("adiplay-update-test-setup.exe");
        std::fs::write(&p, b"MZ").unwrap();
        let err = launch_installer(&p).unwrap_err();
        assert!(err.contains("hanya di Windows"), "{}", err);
        let _ = std::fs::remove_file(&p);
    }
}
