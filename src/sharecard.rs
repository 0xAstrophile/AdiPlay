//! Kartu bagikan AdiPlay 1080x1350 PNG (cover + judul + artis + logo),
//! mengikuti kartu lirik v2.9.9: latar #121212, gradien hijau
//! rgba(29,185,84,.55) di atas memudar ke bawah, teks putih, "AdiPlay"
//! hijau #1db954. Hanya memakai crate `image` yang sudah ada di
//! Cargo.toml; teks digambar dengan font stroke bawaan modul ini
//! (tidak ada crate font baru). Huruf beraksen dilipat ke huruf dasar.
//!
//! Salin gambar ke clipboard Windows tanpa crate baru: PowerShell STA +
//! System.Windows.Forms.Clipboard.SetImage (bawaan Windows). Di luar
//! Windows fungsi itu mengembalikan Err dan file PNG tetap tersimpan
//! sebagai cadangan — sama seperti fallback unduh di v2.9.9.

use crate::store::data_dir;
use image::{ImageBuffer, Rgba, RgbaImage};
use std::path::{Path, PathBuf};

pub const CARD_W: u32 = 1080;
pub const CARD_H: u32 = 1350;
const LOGO_PNG: &[u8] = include_bytes!("../assets/logo-mark.png");

#[derive(Clone, Debug, Default)]
pub struct ShareCard {
    pub title: String,
    pub artist: String,
    /// Byte gambar cover (PNG/JPEG), mis. dari cache thumbnail.
    /// None = panel placeholder + logo.
    pub cover: Option<Vec<u8>>,
    /// Baris lirik pilihan (opsional, maks 4 ditampilkan).
    pub lines: Vec<String>,
}
impl ShareCard {
    pub fn new(title: &str, artist: &str, cover: Option<Vec<u8>>) -> Self {
        ShareCard { title: title.into(), artist: artist.into(), cover, lines: vec![] }
    }
    pub fn with_lines(mut self, lines: Vec<String>) -> Self {
        self.lines = lines; self
    }
}

/// Baca cover dari file lokal (PNG/JPEG) sebagai byte untuk ShareCard.
pub fn cover_from_file(path: &Path) -> Result<Vec<u8>, String> {
    std::fs::read(path).map_err(|e| e.to_string())
}

type Px = [u8; 4];
const BG: Px = [0x12, 0x12, 0x12, 255];
const GREEN: Px = [0x1d, 0xb9, 0x54, 255];
const WHITE: Px = [255, 255, 255, 255];
const GRAY: Px = [0xb3, 0xb3, 0xb3, 255];
const PANEL: Px = [0x24, 0x24, 0x24, 255];

fn blend(dst: &mut Rgba<u8>, src: Px, alpha: f32) {
    let a = alpha.clamp(0.0, 1.0);
    for i in 0..3 {
        dst.0[i] = (src[i] as f32 * a + dst.0[i] as f32 * (1.0 - a)).round() as u8;
    }
    dst.0[3] = 255;
}

// ---------- rasterizer TTF Figtree bawaan (tanpa crate font) ----------
// Font yang sama dengan v2.9.9 (assets/Figtree-*.ttf, glyf + cmap format 4).
// Outline di-flatten lalu diisi scanline nonzero + supersampling 2x2.
// Kerning GPOS tidak dipakai; lebar = advance hmtx.
const FONT_BOLD: &[u8] = include_bytes!("../assets/Figtree-700.ttf");
const FONT_REG: &[u8] = include_bytes!("../assets/Figtree-400.ttf");

struct Ttf {
    data: &'static [u8],
    units: f32,
    ascender: f32,
    loca: usize,
    glyf: usize,
    hmtx: usize,
    num_hmtx: usize,
    cmap4: usize,
}
fn be_u16(d: &[u8], o: usize) -> u16 {
    u16::from_be_bytes([*d.get(o).unwrap_or(&0), *d.get(o + 1).unwrap_or(&0)])
}
fn be_i16(d: &[u8], o: usize) -> i16 { be_u16(d, o) as i16 }
fn be_u32(d: &[u8], o: usize) -> u32 {
    u32::from_be_bytes([*d.get(o).unwrap_or(&0), *d.get(o + 1).unwrap_or(&0),
        *d.get(o + 2).unwrap_or(&0), *d.get(o + 3).unwrap_or(&0)])
}
impl Ttf {
    fn parse(data: &'static [u8]) -> Option<Ttf> {
        let n = be_u16(data, 4) as usize;
        let mut tab = std::collections::HashMap::new();
        for i in 0..n {
            let o = 12 + i * 16;
            let tag = std::str::from_utf8(data.get(o..o + 4)?).ok()?.to_string();
            tab.insert(tag, be_u32(data, o + 8) as usize);
        }
        let head = *tab.get("head")?;
        let hhea = *tab.get("hhea")?;
        let cmap = *tab.get("cmap")?;
        // subtable cmap format 4 pertama
        let nsub = be_u16(data, cmap + 2) as usize;
        let mut cmap4 = None;
        for i in 0..nsub {
            let off = be_u32(data, cmap + 4 + i * 8 + 4) as usize;
            if be_u16(data, cmap + off) == 4 { cmap4 = Some(cmap + off); break; }
        }
        Some(Ttf {
            data,
            units: be_u16(data, head + 18) as f32,
            ascender: be_i16(data, hhea + 4) as f32,
            loca: *tab.get("loca")?,
            glyf: *tab.get("glyf")?,
            hmtx: *tab.get("hmtx")?,
            num_hmtx: be_u16(data, hhea + 34) as usize,
            cmap4: cmap4?,
        })
    }
    fn glyph_id(&self, c: char) -> u16 {
        let cp = c as u32;
        if cp > 0xFFFF { return 0; }
        let d = self.data;
        let o = self.cmap4;
        let seg_x2 = be_u16(d, o + 6) as usize;
        let seg = seg_x2 / 2;
        let end_off = o + 14;
        let start_off = end_off + seg_x2 + 2;
        let delta_off = start_off + seg_x2;
        let range_off = delta_off + seg_x2;
        for i in 0..seg {
            let end = be_u16(d, end_off + i * 2) as u32;
            if cp > end { continue; }
            let start = be_u16(d, start_off + i * 2) as u32;
            if cp < start { return 0; }
            let delta = be_i16(d, delta_off + i * 2) as i32;
            let ro = be_u16(d, range_off + i * 2) as usize;
            if ro == 0 {
                return ((cp as i32 + delta) & 0xFFFF) as u16;
            }
            let gi_off = range_off + i * 2 + ro + (cp - start) as usize * 2;
            let gid = be_u16(d, gi_off);
            if gid == 0 { return 0; }
            return ((gid as i32 + delta) & 0xFFFF) as u16;
        }
        0
    }
    fn advance(&self, gid: u16) -> f32 {
        let idx = (gid as usize).min(self.num_hmtx.saturating_sub(1));
        be_u16(self.data, self.hmtx + idx * 4) as f32
    }
    fn glyph_offset(&self, gid: u16) -> Option<(usize, usize)> {
        // indexToLocFormat 0 (short) pada Figtree assets
        let a = be_u16(self.data, self.loca + gid as usize * 2) as usize * 2;
        let b = be_u16(self.data, self.loca + (gid as usize + 1) * 2) as usize * 2;
        if a == b { None } else { Some((self.glyf + a, self.glyf + b)) }
    }
    /// Kontur glyph sebagai poligon font-unit (y ke atas), kurva sudah di-flatten.
    fn outline(&self, gid: u16, depth: u32) -> Vec<Vec<(f32, f32)>> {
        if depth > 4 { return vec![]; }
        let Some((off, _)) = self.glyph_offset(gid) else { return vec![] };
        let d = self.data;
        let n_contours = be_i16(d, off);
        if n_contours < 0 {
            // composite
            let mut out = Vec::new();
            let mut p = off + 10;
            loop {
                let flags = be_u16(d, p);
                let comp = be_u16(d, p + 2);
                p += 4;
                let (dx, dy);
                if flags & 0x0001 != 0 {
                    dx = be_i16(d, p) as f32; dy = be_i16(d, p + 2) as f32; p += 4;
                } else {
                    dx = *d.get(p).unwrap_or(&0) as i8 as f32;
                    dy = *d.get(p + 1).unwrap_or(&0) as i8 as f32; p += 2;
                }
                let (mut sx, mut sy) = (1.0f32, 1.0f32);
                if flags & 0x0008 != 0 {
                    sx = be_i16(d, p) as f32 / 16384.0; sy = sx; p += 2;
                } else if flags & 0x0040 != 0 {
                    sx = be_i16(d, p) as f32 / 16384.0;
                    sy = be_i16(d, p + 2) as f32 / 16384.0; p += 4;
                } else if flags & 0x0080 != 0 {
                    sx = be_i16(d, p) as f32 / 16384.0;
                    sy = be_i16(d, p + 6) as f32 / 16384.0; p += 8;
                }
                if flags & 0x0002 != 0 { // args are xy offsets
                    for contour in self.outline(comp, depth + 1) {
                        out.push(contour.into_iter()
                            .map(|(x, y)| (x * sx + dx, y * sy + dy)).collect());
                    }
                }
                if flags & 0x0020 == 0 { break; }
            }
            return out;
        }
        let n = n_contours as usize;
        let mut p = off + 10;
        let mut ends: Vec<usize> = Vec::new();
        for _ in 0..n { ends.push(be_u16(d, p) as usize); p += 2; }
        let total = ends.last().map(|e| e + 1).unwrap_or(0);
        let instr_len = be_u16(d, p) as usize;
        p += 2 + instr_len;
        let mut flags: Vec<u8> = Vec::new();
        while flags.len() < total {
            let f = *d.get(p).unwrap_or(&0); p += 1;
            flags.push(f);
            if f & 0x08 != 0 {
                let rep = *d.get(p).unwrap_or(&0); p += 1;
                for _ in 0..rep { flags.push(f); }
            }
        }
        flags.truncate(total);
        let mut xs: Vec<f32> = Vec::with_capacity(total);
        let mut x = 0i32;
        for &f in &flags {
            if f & 0x02 != 0 {
                let v = *d.get(p).unwrap_or(&0) as i32; p += 1;
                x += if f & 0x10 != 0 { v } else { -v };
            } else if f & 0x10 == 0 {
                x += be_i16(d, p) as i32; p += 2;
            }
            xs.push(x as f32);
        }
        let mut ys: Vec<f32> = Vec::with_capacity(total);
        let mut y = 0i32;
        for &f in &flags {
            if f & 0x04 != 0 {
                let v = *d.get(p).unwrap_or(&0) as i32; p += 1;
                y += if f & 0x20 != 0 { v } else { -v };
            } else if f & 0x20 == 0 {
                y += be_i16(d, p) as i32; p += 2;
            }
            ys.push(y as f32);
        }
        // bangun poligon per kontur, sisipkan titik on-curve tersirat
        let mut out = Vec::new();
        let mut start = 0usize;
        for &end in &ends {
            let pts: Vec<((f32, f32), bool)> = (start..=end)
                .map(|i| ((xs[i], ys[i]), flags[i] & 0x01 != 0)).collect();
            start = end + 1;
            if pts.is_empty() { continue; }
            let mut poly: Vec<(f32, f32)> = Vec::new();
            let m = pts.len();
            // titik awal on-curve (atau tengah dua off-curve)
            let (first, mut idx) = if pts[0].1 {
                (pts[0].0, 1usize)
            } else if pts[m - 1].1 {
                (pts[m - 1].0, 0usize)
            } else {
                (((pts[0].0.0 + pts[m - 1].0.0) / 2.0,
                  (pts[0].0.1 + pts[m - 1].0.1) / 2.0), 0usize)
            };
            poly.push(first);
            let mut cur = first;
            let mut consumed = 0usize;
            while consumed < m {
                let (pt, on) = pts[idx % m];
                idx += 1; consumed += 1;
                if on {
                    poly.push(pt); cur = pt;
                } else {
                    let (next_pt, next_on) = pts[idx % m];
                    let end_pt = if next_on { next_pt } else {
                        ((pt.0 + next_pt.0) / 2.0, (pt.1 + next_pt.1) / 2.0)
                    };
                    if next_on { idx += 1; consumed += 1; }
                    for step in 1..=10 {
                        let t = step as f32 / 10.0;
                        let mt = 1.0 - t;
                        poly.push((mt * mt * cur.0 + 2.0 * mt * t * pt.0 + t * t * end_pt.0,
                                   mt * mt * cur.1 + 2.0 * mt * t * pt.1 + t * t * end_pt.1));
                    }
                    cur = end_pt;
                }
            }
            out.push(poly);
        }
        out
    }
}
fn font_for(bold: bool) -> Option<Ttf> {
    Ttf::parse(if bold { FONT_BOLD } else { FONT_REG })
}
/// Lebar teks px pada ukuran font `px` (em = px, seperti CSS).
fn text_width(text: &str, px: f32) -> f32 {
    text_width_b(text, px, true)
}
fn text_width_b(text: &str, px: f32, bold: bool) -> f32 {
    let Some(f) = font_for(bold) else { return text.chars().count() as f32 * px * 0.55 };
    let scale = px / f.units;
    text.chars().map(|c| {
        let gid = if c == ' ' { f.glyph_id(' ') } else {
            let g = f.glyph_id(c);
            if g == 0 { f.glyph_id('?') } else { g }
        };
        f.advance(gid) * scale
    }).sum()
}
fn winding(px: f32, py: f32, polys: &[Vec<(f32, f32)>]) -> i32 {
    let mut wn = 0i32;
    for poly in polys {
        let m = poly.len();
        for i in 0..m {
            let (ax, ay) = poly[i];
            let (bx, by) = poly[(i + 1) % m];
            if ay <= py {
                if by > py && (bx - ax) * (py - ay) - (px - ax) * (by - ay) > 0.0 {
                    wn += 1;
                }
            } else if by <= py
                && (bx - ax) * (py - ay) - (px - ax) * (by - ay) < 0.0
            {
                wn -= 1;
            }
        }
    }
    wn
}
/// Gambar teks Figtree; y = tepi atas em. Kembalikan lebar terpakai.
fn draw_text(img: &mut RgbaImage, text: &str, x: f32, y: f32, px: f32,
             color: Px, bold: bool) -> f32 {
    let Some(f) = font_for(bold) else { return 0.0 };
    let scale = px / f.units;
    let baseline = y + f.ascender * scale;
    let mut cx = x;
    for c in text.chars() {
        let gid = if c == ' ' { f.glyph_id(' ') } else {
            let g = f.glyph_id(c);
            if g == 0 { f.glyph_id('?') } else { g }
        };
        let polys: Vec<Vec<(f32, f32)>> = f.outline(gid, 0).into_iter()
            .map(|contour| contour.into_iter()
                .map(|(gx, gy)| (cx + gx * scale, baseline - gy * scale)).collect())
            .collect();
        if !polys.is_empty() {
            let (mut x0, mut y0, mut x1, mut y1) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
            for poly in &polys {
                for &(gx, gy) in poly {
                    x0 = x0.min(gx); y0 = y0.min(gy);
                    x1 = x1.max(gx); y1 = y1.max(gy);
                }
            }
            for yy in (y0.floor() as i32)..=(y1.ceil() as i32) {
                for xx in (x0.floor() as i32)..=(x1.ceil() as i32) {
                    if xx < 0 || yy < 0
                        || xx >= img.width() as i32 || yy >= img.height() as i32
                    { continue; }
                    let mut hits = 0;
                    for (ox, oy) in [(0.25, 0.25), (0.75, 0.25), (0.25, 0.75), (0.75, 0.75)] {
                        if winding(xx as f32 + ox, yy as f32 + oy, &polys) != 0 {
                            hits += 1;
                        }
                    }
                    if hits > 0 {
                        blend(img.get_pixel_mut(xx as u32, yy as u32),
                              color, hits as f32 / 4.0);
                    }
                }
            }
        }
        cx += f.advance(gid) * scale;
    }
    cx - x
}
/// Pecah teks jadi baris maks `max_w` px, maks `max_lines` (baris terakhir
/// dipotong dengan "…" bila kepanjangan).
fn wrap_text(text: &str, px: f32, max_w: f32, max_lines: usize) -> Vec<String> {
    let mut lines: Vec<String> = Vec::new();
    let mut cur = String::new();
    for word in text.split_whitespace() {
        let trial = if cur.is_empty() { word.to_string() }
            else { format!("{} {}", cur, word) };
        if text_width(&trial, px) <= max_w || cur.is_empty() {
            cur = trial;
        } else {
            lines.push(cur);
            cur = word.to_string();
            if lines.len() == max_lines { break; }
        }
    }
    if lines.len() < max_lines && !cur.is_empty() { lines.push(cur); }
    if lines.is_empty() && !text.trim().is_empty() {
        lines.push(text.trim().to_string());
    }
    // potong baris yang masih kepanjangan (satu kata sangat panjang / sisa)
    for line in lines.iter_mut() {
        while text_width(line, px) > max_w && line.chars().count() > 1 {
            let keep: String = line.chars().take(line.chars().count() - 1).collect();
            *line = format!("{}…", keep.trim_end_matches('…'));
            if text_width(line, px) <= max_w { break; }
            let keep: String = line.chars().take(line.chars().count() - 2).collect();
            *line = format!("{}…", keep);
        }
    }
    lines.truncate(max_lines);
    lines
}
fn rounded_mask(x: u32, y: u32, w: u32, h: u32, rad: u32) -> bool {
    let (x, y, w, h, r) = (x as i32, y as i32, w as i32, h as i32, rad as i32);
    let cx = if x < r { r } else if x >= w - r { w - r - 1 } else { x };
    let cy = if y < r { r } else if y >= h - r { h - r - 1 } else { y };
    (x - cx) * (x - cx) + (y - cy) * (y - cy) <= r * r
}

/// Render kartu jadi gambar RGBA 1080x1350.
pub fn render_card_image(card: &ShareCard) -> RgbaImage {
    let mut img: RgbaImage = ImageBuffer::from_pixel(CARD_W, CARD_H, Rgba(BG));
    // gradien hijau atas -> transparan (sama kartu lirik v2.9.9)
    for y in 0..CARD_H {
        let a = 0.55 * (1.0 - y as f32 / CARD_H as f32);
        for x in 0..CARD_W {
            blend(img.get_pixel_mut(x, y), GREEN, a);
        }
    }
    let has_lines = !card.lines.iter().all(|l| l.trim().is_empty())
        && !card.lines.is_empty();
    let cover_size: u32 = if has_lines { 560 } else { 880 };
    let cover_x = (CARD_W - cover_size) / 2;
    let cover_y: u32 = 80;
    // cover (crop tengah persegi) / placeholder
    let cover_img = card.cover.as_ref()
        .and_then(|b| image::load_from_memory(b).ok())
        .map(|im| {
            let (w, h) = (im.width(), im.height());
            let side = w.min(h).max(1);
            im.crop_imm((w - side) / 2, (h - side) / 2, side, side)
                .resize_exact(cover_size, cover_size, image::imageops::FilterType::Lanczos3)
                .to_rgba8()
        });
    for y in 0..cover_size {
        for x in 0..cover_size {
            if !rounded_mask(x, y, cover_size, cover_size, 28) { continue; }
            let px = match &cover_img {
                Some(c) => c.get_pixel(x, y).0,
                None => PANEL,
            };
            let a = px[3] as f32 / 255.0;
            blend(img.get_pixel_mut(cover_x + x, cover_y + y),
                  [px[0], px[1], px[2], 255], a);
        }
    }
    if cover_img.is_none() {
        if let Ok(logo) = image::load_from_memory(LOGO_PNG) {
            let logo = logo.resize_exact(320, 320, image::imageops::FilterType::Lanczos3)
                .to_rgba8();
            overlay(&mut img, &logo,
                    cover_x + (cover_size - 320) / 2, cover_y + (cover_size - 320) / 2);
        }
    }
    let margin = 100.0f32;
    let max_w = CARD_W as f32 - margin * 2.0;
    let mut y = (cover_y + cover_size) as f32 + 56.0;
    if has_lines {
        for line in card.lines.iter().filter(|l| !l.trim().is_empty()).take(4) {
            for wl in wrap_text(line, 52.0, max_w, 2) {
                draw_text(&mut img, &wl, margin, y, 52.0, WHITE, true);
                y += 68.0;
            }
            y += 14.0;
        }
        y += 10.0;
    }
    let title = if card.title.trim().is_empty() { "AdiPlay" } else { card.title.trim() };
    for line in wrap_text(title, 66.0, max_w, 2) {
        draw_text(&mut img, &line, margin, y, 66.0, WHITE, true);
        y += 82.0;
    }
    if !card.artist.trim().is_empty() {
        for line in wrap_text(card.artist.trim(), 42.0, max_w, 1) {
            draw_text(&mut img, &line, margin, y + 6.0, 42.0, GRAY, false);
        }
    }
    // logo + AdiPlay di bawah (seperti kartu lirik v2.9.9 y=1300)
    let logo_y = CARD_H - 118;
    if let Ok(logo) = image::load_from_memory(LOGO_PNG) {
        let logo = logo.resize_exact(64, 64, image::imageops::FilterType::Lanczos3)
            .to_rgba8();
        overlay(&mut img, &logo, margin as u32, logo_y);
    }
    draw_text(&mut img, "AdiPlay", margin + 82.0, logo_y as f32 + 10.0,
              44.0, GREEN, true);
    img
}
fn overlay(dst: &mut RgbaImage, src: &RgbaImage, ox: u32, oy: u32) {
    for y in 0..src.height() {
        for x in 0..src.width() {
            let (dx, dy) = (ox + x, oy + y);
            if dx >= dst.width() || dy >= dst.height() { continue; }
            let p = src.get_pixel(x, y).0;
            blend(dst.get_pixel_mut(dx, dy), [p[0], p[1], p[2], 255],
                  p[3] as f32 / 255.0);
        }
    }
}

/// Render kartu jadi byte PNG 1080x1350.
pub fn render_card_png(card: &ShareCard) -> Result<Vec<u8>, String> {
    let img = render_card_image(card);
    let mut out: Vec<u8> = Vec::new();
    img.write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png)
        .map_err(|e| e.to_string())?;
    Ok(out)
}
fn sanitize_filename(s: &str) -> String {
    let mut out: String = s.chars()
        .map(|c| if "/\\:*?\"<>|".contains(c) { '_' } else { c })
        .collect();
    out = out.trim().trim_matches('.').to_string();
    if out.chars().count() > 60 { out = out.chars().take(60).collect(); }
    if out.is_empty() { "lagu".into() } else { out }
}
/// Simpan kartu ke path tertentu.
pub fn save_card_to(card: &ShareCard, path: &Path) -> Result<PathBuf, String> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    std::fs::write(path, render_card_png(card)?).map_err(|e| e.to_string())?;
    Ok(path.to_path_buf())
}
/// Simpan kartu ke `data_dir()/share/Kartu-AdiPlay-<judul>.png`.
pub fn save_card(card: &ShareCard) -> Result<PathBuf, String> {
    let path = data_dir().join("share")
        .join(format!("Kartu-AdiPlay-{}.png", sanitize_filename(&card.title)));
    save_card_to(card, &path)
}

/// Salin gambar PNG ke clipboard Windows (PowerShell bawaan, tanpa crate
/// baru). Err di luar Windows / bila PowerShell gagal — file tetap ada.
pub fn copy_image_to_clipboard(path: &Path) -> Result<(), String> {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let p = path.to_string_lossy().replace('\'', "''");
        let script = format!(
            "Add-Type -AssemblyName System.Windows.Forms; \
             Add-Type -AssemblyName System.Drawing; \
             $img = [System.Drawing.Image]::FromFile('{}'); \
             $bmp = New-Object System.Drawing.Bitmap($img); \
             [System.Windows.Forms.Clipboard]::SetImage($bmp); \
             $img.Dispose()",
            p);
        let out = std::process::Command::new("powershell")
            .args(["-NoProfile", "-STA", "-Command", &script])
            .creation_flags(0x0800_0000) // CREATE_NO_WINDOW
            .output()
            .map_err(|e| format!("PowerShell tidak jalan: {}", e))?;
        if out.status.success() {
            Ok(())
        } else {
            Err(format!("Clipboard gagal: {}",
                String::from_utf8_lossy(&out.stderr).trim()))
        }
    }
    #[cfg(not(windows))]
    {
        let _ = path;
        Err("Salin gambar ke clipboard hanya di Windows; file PNG sudah tersimpan".into())
    }
}

/// Simpan kartu + coba salin ke clipboard. Hasil: (path, hasil clipboard).
pub fn save_and_copy(card: &ShareCard) -> Result<(PathBuf, Result<(), String>), String> {
    let path = save_card(card)?;
    let clip = copy_image_to_clipboard(&path);
    Ok((path, clip))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn card_is_1080x1350_png_without_cover() {
        let card = ShareCard::new("Lagu Satu Yang Judulnya Cukup Panjang Sekali",
                                  "Artis A, Artis B", None);
        let png = render_card_png(&card).unwrap();
        assert_eq!(&png[..8], b"\x89PNG\r\n\x1a\n");
        let img = image::load_from_memory(&png).unwrap();
        assert_eq!((img.width(), img.height()), (1080, 1350));
    }
    #[test]
    fn card_with_cover_and_lines_and_save() {
        // cover JPEG/PNG buatan 400x300 merah
        let mut cover: RgbaImage = ImageBuffer::from_pixel(400, 300, Rgba([200, 30, 30, 255]));
        cover.put_pixel(0, 0, Rgba([200, 30, 30, 255]));
        let mut bytes: Vec<u8> = Vec::new();
        cover.write_to(&mut std::io::Cursor::new(&mut bytes), image::ImageFormat::Png)
            .unwrap();
        let card = ShareCard::new("Judul", "Artis", Some(bytes))
            .with_lines(vec!["Baris lirik pertama".into(), "Baris kedua".into()]);
        let img = render_card_image(&card);
        assert_eq!((img.width(), img.height()), (1080, 1350));
        // tengah cover harus kemerahan
        let mid = img.get_pixel(540, 80 + 280).0;
        assert!(mid[0] > 120 && mid[1] < 90, "mid={:?}", mid);
        let dir = std::env::temp_dir()
            .join(format!("adiplay-card-test-{}", crate::store::now_ms()));
        let path = save_card_to(&card, &dir.join("kartu.png")).unwrap();
        assert!(path.exists());
        assert!(std::fs::metadata(&path).unwrap().len() > 1000);
        #[cfg(not(windows))]
        assert!(copy_image_to_clipboard(&path).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }
    #[test]
    fn wrap_and_fold() {
        let lines = wrap_text("satu dua tiga empat lima enam tujuh delapan", 66.0, 880.0, 2);
        assert!(lines.len() <= 2);
        assert!(text_width("é", 44.0) > 0.0);
        assert!(text_width("AdiPlay", 44.0) > 0.0);
    }
}
