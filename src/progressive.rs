// AdiPlay-Native v3.1 — streaming progresif (pengganti unduh-utuh-dulu).
//
// Masalah lama (main.rs fetch_stream_bytes + player.rs decode_pcm): lagu
// baru bunyi setelah SELURUH file terunduh (Range 512KB x4 paralel) lalu
// didecode penuh. Modul ini membalik urutannya:
//
//   Range chunk pertama (512KB) dibaca sebagai aliran (sub-read 32KB),
//   setiap pasangan box moof+mdat fMP4 yang lengkap langsung diekstrak
//   jadi ADTS (crate::fmp4) dan didecode AAC -> PCM. Sink rodio mulai
//   begitu ~0,3 dtk PCM tersedia (target bunyi <2 dtk sejak play),
//   sementara chunk berikutnya (512KB, 4 pekerja paralel, diserahkan ke
//   parser berurutan) terus mengisi buffer di belakangnya.
//
// PCM disimpan di PcmStore bersama (append-only, frame absolut) dan
// diputar lewat RingSource (rodio Source custom): bila buffer kosong
// tapi belum EOF, source mengeluarkan sunyi TANPA memajukan kursor,
// jadi posisi tidak pernah lari mendahului data. Seek di dalam buffer
// = pindah kursor + sink baru; seek keluar buffer = loader baru dari
// offset byte perkiraan (peta segmen tfdt bila sudah dikenal, kalau
// tidak proporsi total/durasi), parser memindai moof berikutnya dan
// membuang PCM sebelum target.
//
// Dua deck: deck aktif + deck cadangan (preload lagu berikutnya) untuk
// crossfade 0/3/5/8 dtk dan gapless, plus deck pending untuk ganti
// kualitas mulus (posisi dipertahankan). Kecepatan 0,5–2x lewat
// WSOLA time-stretch: kecepatan tanpa mengubah pitch.
// Segmen SponsorBlock dilewati otomatis oleh engine.
//
// Bukan fMP4 (WebM/Opus, MP3, M4A biasa tanpa mvex): jatuh ke unduh
// utuh Range paralel + decode_pcm lama, tetap lewat PcmStore yang sama
// agar API/state seragam. Jalur utama itag 140/139 selalu fMP4.
//
// Integrasi parent (main.rs): tambah `mod progressive;`, ganti
// player::Player dengan progressive::ProgPlayer. Lihat API publik di
// bawah; tidak ada perubahan main.rs/store.rs/Cargo.toml dari modul ini
// (reqwest/rodio sudah dependensi yang ada).

use rodio::{OutputStream, Sink, Source};
use std::collections::HashMap;
use std::io::{Read, Seek, SeekFrom};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub const CHUNK_BYTES: u64 = 512 * 1024;
const PARALLEL: usize = 4;
const HEAD_BYTES: u64 = 128 * 1024; // cukup utk ftyp+moov (init) itag 140
const START_BUFFER_SECS: f64 = 0.3; // PCM minimum sebelum sink dibuat
const READY_BUFFER_SECS: f64 = 0.6; // deck cadangan/pending siap tukar
const AHEAD_CAP_SECS: f64 = 90.0; // backpressure loader: maks buffer di depan posisi
const HISTORY_KEEP_SECS: f64 = 120.0; // PCM belakang posisi yang dipertahankan utk seek mundur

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

// ---------------------------------------------------------------- request

#[derive(Clone)]
pub enum ProgSource {
    /// URL HTTP yang mendukung Range (proxy lokal /api/stream/:id).
    Http(String),
    /// File lokal (unduhan/cache di disk).
    File(String),
    /// Byte yang sudah ada di memori (byte_cache lama).
    Memory(Arc<Vec<u8>>),
}

#[derive(Clone)]
pub struct ProgRequest {
    pub source: ProgSource,
    pub id: String,
    pub title: String,
    pub artist: String,
    pub dur_hint: f64,
    pub low: bool,
    pub start_pos: f64,
}

impl ProgRequest {
    pub fn url(url: impl Into<String>, id: impl Into<String>, dur_hint: f64) -> Self {
        ProgRequest { source: ProgSource::Http(url.into()), id: id.into(),
            title: String::new(), artist: String::new(), dur_hint, low: false, start_pos: 0.0 }
    }
    /// URL proxy lokal persis fetch_stream_bytes lama:
    /// http://127.0.0.1:{port}/api/stream/{id}?q=hi|low&t=..&a=..
    pub fn stream(port: u16, id: &str, title: &str, artist: &str, low: bool, dur_hint: f64) -> Self {
        let url = format!("http://127.0.0.1:{}/api/stream/{}?q={}&t={}&a={}",
            port, id, if low { "low" } else { "hi" }, enc(title), enc(artist));
        ProgRequest { source: ProgSource::Http(url), id: id.to_string(),
            title: title.to_string(), artist: artist.to_string(), dur_hint, low, start_pos: 0.0 }
    }
    pub fn file(path: impl Into<String>, id: impl Into<String>, dur_hint: f64) -> Self {
        ProgRequest { source: ProgSource::File(path.into()), id: id.into(),
            title: String::new(), artist: String::new(), dur_hint, low: false, start_pos: 0.0 }
    }
    pub fn bytes(bytes: Vec<u8>, id: impl Into<String>, dur_hint: f64) -> Self {
        ProgRequest { source: ProgSource::Memory(Arc::new(bytes)), id: id.into(),
            title: String::new(), artist: String::new(), dur_hint, low: false, start_pos: 0.0 }
    }
    pub fn at(mut self, start_pos: f64) -> Self { self.start_pos = start_pos.max(0.0); self }
}

// ------------------------------------------------------------------ state

#[derive(Clone, Default)]
pub struct ProgState {
    pub pos: f64,           // detik media saat ini
    pub dur: f64,           // durasi (hint, diperhalus saat EOF)
    pub buffered: f64,      // detik PCM tersedia di depan pos
    pub buffered_end: f64,  // posisi absolut ujung buffer PCM
    pub playing: bool,      // sedang bunyi (atau dummy-clock jalan)
    pub buffering: bool,    // mau bunyi tapi PCM belum cukup / underrun
    pub ended: bool,        // lagu aktif habis & tidak ada deck cadangan yang mengambil alih
    pub dummy: bool,        // tidak ada perangkat audio (sandbox): posisi jam dinding
    pub error: String,
    pub current_id: String,
    pub next_id: String,    // deck cadangan/pending bila ada
    pub next_ready: bool,
    pub generation: u64,    // naik tiap deck aktif berganti lagu (crossfade/gapless/manual)
    pub volume: f32,
    pub speed: f32,
    pub crossfade_secs: f32,
    pub low: bool,          // kualitas deck aktif
    pub bytes_total: u64,
    pub bytes_fetched: u64,
    pub first_sound_ms: u64, // ms play->PCM pertama siap bunyi (0 = belum)
}

// --------------------------------------------------------------- PcmStore

struct PcmInner {
    samples: Vec<i16>,
    base_frame: u64, // frame absolut dari samples[0]
    channels: u16,
    sample_rate: u32,
    eof: bool,
    error: String,
    bytes_total: u64,
    bytes_fetched: u64,
    header_len: u64,
    init: Vec<u8>,                    // ftyp+moov utk seek re-fetch
    segments: Vec<(f64, u64)>,        // (waktu mulai segmen, offset byte moof)
    dur_known: f64,
    gen: u64,                         // generasi loader yang boleh menulis
}

impl PcmInner {
    fn end_frame(&self) -> u64 {
        if self.channels == 0 { return self.base_frame; }
        self.base_frame + (self.samples.len() / self.channels as usize) as u64
    }
    fn frame_time(&self, f: u64) -> f64 {
        if self.sample_rate == 0 { 0.0 } else { f as f64 / self.sample_rate as f64 }
    }
    fn end_time(&self) -> f64 { self.frame_time(self.end_frame()) }
    fn base_time(&self) -> f64 { self.frame_time(self.base_frame) }
}

pub struct PcmStore { inner: Mutex<PcmInner> }

impl PcmStore {
    fn new(dur_hint: f64) -> Arc<PcmStore> {
        Arc::new(PcmStore { inner: Mutex::new(PcmInner {
            samples: Vec::new(), base_frame: 0, channels: 0, sample_rate: 0,
            eof: false, error: String::new(), bytes_total: 0, bytes_fetched: 0,
            header_len: 0, init: Vec::new(), segments: Vec::new(),
            dur_known: dur_hint, gen: 0,
        }) })
    }
    fn lock(&self) -> std::sync::MutexGuard<'_, PcmInner> { self.inner.lock().unwrap() }

    /// Tempel PCM hasil decode satu segmen pada waktu absolutnya.
    /// PCM sebelum `discard_before` dibuang (seek), celah kecil diisi
    /// sunyi, tumpang-tindih dipotong. Return false bila generasi basi.
    fn append_at(&self, gen: u64, start_time: Option<f64>, pcm: Vec<i16>,
                 ch: u16, sr: u32, discard_before: f64) -> bool {
        if pcm.is_empty() || ch == 0 || sr == 0 { return true; }
        let mut g = self.lock();
        if g.gen != gen { return false; }
        if g.channels == 0 { g.channels = ch; g.sample_rate = sr; }
        if g.channels != ch || g.sample_rate != sr { return true; } // format berubah: abaikan segmen
        let frames = (pcm.len() / ch as usize) as u64;
        let mut start_frame = match start_time {
            Some(t) => (t * sr as f64).round() as u64,
            None => g.end_frame(),
        };
        let mut skip_frames = 0u64;
        if discard_before > 0.0 {
            let keep_from = (discard_before * sr as f64).round() as u64;
            if start_frame + frames <= keep_from { return true; }
            if start_frame < keep_from {
                skip_frames = keep_from - start_frame;
                start_frame = keep_from;
            }
        }
        if g.samples.is_empty() && g.end_frame() <= start_frame {
            g.base_frame = start_frame;
        }
        let end = g.end_frame();
        if start_frame > end {
            let gap = start_frame - end;
            if gap > sr as u64 * 3 && g.samples.is_empty() {
                g.base_frame = start_frame;
            } else {
                // celah <=3 dtk: isi sunyi agar garis waktu utuh
                let pad = (gap.min(sr as u64 * 3) as usize) * ch as usize;
                let new_len = g.samples.len() + pad;
                g.samples.resize(new_len, 0);
                if gap > sr as u64 * 3 { /* sisa celah: posisi melompat, diterima */ }
            }
        } else if start_frame < end {
            skip_frames += end - start_frame;
        }
        if skip_frames >= frames { return true; }
        let from = (skip_frames as usize) * ch as usize;
        let to = (frames as usize) * ch as usize;
        g.samples.extend_from_slice(&pcm[from..to.min(pcm.len())]);
        true
    }

    fn set_eof(&self, gen: u64) {
        let mut g = self.lock();
        if g.gen != gen { return; }
        g.eof = true;
        let end = g.end_time();
        if end > 1.0 && (g.dur_known <= 0.0 || (end - g.dur_known).abs() < 5.0) {
            g.dur_known = end;
        }
    }
    fn set_error(&self, gen: u64, e: String) {
        let mut g = self.lock();
        if g.gen != gen { return; }
        if g.error.is_empty() { g.error = e; }
        g.eof = true;
    }
    /// Buang PCM jauh di belakang posisi (hemat memori lagu panjang).
    fn compact(&self, pos: f64) {
        let mut g = self.lock();
        if g.sample_rate == 0 || g.channels == 0 { return; }
        let keep_from_time = pos - HISTORY_KEEP_SECS;
        if keep_from_time <= g.base_time() + 30.0 { return; }
        let keep_frame = (keep_from_time * g.sample_rate as f64) as u64;
        if keep_frame <= g.base_frame { return; }
        let drop_frames = (keep_frame - g.base_frame).min(
            (g.samples.len() / g.channels as usize) as u64);
        let drop_samples = drop_frames as usize * g.channels as usize;
        g.samples.drain(..drop_samples);
        g.base_frame += drop_frames;
    }
}

// ------------------------------------------- EQ + normalisasi (core_a)
/// Pengaturan audio bersama semua deck; diubah dari UI tanpa restart sink.
pub struct AudioSettings {
    gains_bits: [AtomicU32; 5],
    normalize: AtomicBool,
    version: AtomicU64,
}
impl AudioSettings {
    fn new() -> Arc<AudioSettings> {
        Arc::new(AudioSettings {
            gains_bits: Default::default(),
            normalize: AtomicBool::new(true),
            version: AtomicU64::new(1),
        })
    }
    fn set(&self, gains: [f32; 5], normalize: bool) {
        for (i, g) in gains.iter().enumerate() {
            self.gains_bits[i].store(crate::core_a::clamp_eq_gain(*g).to_bits(), Ordering::Relaxed);
        }
        self.normalize.store(normalize, Ordering::Relaxed);
        self.version.fetch_add(1, Ordering::Relaxed);
    }
    fn gains(&self) -> [f32; 5] {
        let mut g = [0.0f32; 5];
        for i in 0..5 { g[i] = f32::from_bits(self.gains_bits[i].load(Ordering::Relaxed)); }
        g
    }
}

// ------------------------------------------------------------- RingSource

/// rodio Source yang membaca PCM dari PcmStore mengikuti kursor frame
/// absolut. Buffer kosong tapi belum EOF -> sunyi tanpa maju (posisi
/// jujur, sink tetap hidup). EOF + kursor di ujung -> None (selesai).
struct RingSource {
    store: Arc<PcmStore>,
    cursor: Arc<AtomicU64>, // frame absolut berikutnya yang dibaca mixer
    chan_idx: usize,
    channels: u16,
    sample_rate: u32,
}

impl Iterator for RingSource {
    type Item = i16;
    fn next(&mut self) -> Option<i16> {
        let g = self.store.lock();
        let frame = self.cursor.load(Ordering::Relaxed);
        if frame < g.base_frame {
            // kursor tertinggal di belakang hasil compact: lompat ke base
            self.cursor.store(g.base_frame, Ordering::Relaxed);
            self.chan_idx = 0;
            return Some(0);
        }
        let idx = ((frame - g.base_frame) as usize) * g.channels as usize + self.chan_idx;
        if idx < g.samples.len() {
            let s = g.samples[idx];
            self.chan_idx += 1;
            if self.chan_idx >= g.channels as usize {
                self.chan_idx = 0;
                self.cursor.store(frame + 1, Ordering::Relaxed);
            }
            Some(s)
        } else if g.eof {
            None
        } else {
            Some(0) // underrun: sunyi, kursor diam
        }
    }
}
impl Source for RingSource {
    fn current_frame_len(&self) -> Option<usize> { Some(2048) }
    fn channels(&self) -> u16 { self.channels }
    fn sample_rate(&self) -> u32 { self.sample_rate }
    fn total_duration(&self) -> Option<Duration> { None }
}
// ---------------------------------------------------------- WSOLA stretch
/// Time-stretch WSOLA: kecepatan 0,5–2x tanpa mengubah pitch.
/// Window 1024 frame, hop sintesis 256, hop analisis 256*speed,
/// pencarian korelasi ±128 frame pada campuran mono.
struct WsolaSource {
    inner: RingSource,
    speed: Arc<std::sync::atomic::AtomicU32>,
    audio: Arc<AudioSettings>,
    processor: crate::core_a::AudioProcessor,
    audio_version: u64,
    in_buf: std::collections::VecDeque<[i16; 2]>,
    out_buf: std::collections::VecDeque<i16>,
    prev_tail: Vec<[f32; 2]>,
    analysis_pos: f64,
    input_eof: bool,
    flushed: bool,
}
impl WsolaSource {
    fn new(inner: RingSource, speed: Arc<std::sync::atomic::AtomicU32>) -> Self {
        Self::with_audio(inner, speed, AudioSettings::new())
    }
    fn with_audio(inner: RingSource, speed: Arc<std::sync::atomic::AtomicU32>,
                  audio: Arc<AudioSettings>) -> Self {
        let processor = crate::core_a::AudioProcessor::new(
            inner.sample_rate, audio.gains(), audio.normalize.load(Ordering::Relaxed));
        let audio_version = audio.version.load(Ordering::Relaxed);
        WsolaSource { inner, speed, audio, processor, audio_version,
            in_buf: Default::default(), out_buf: Default::default(),
            prev_tail: Vec::new(), analysis_pos: 0.0, input_eof: false, flushed: false }
    }
    fn refresh_audio(&mut self) {
        let v = self.audio.version.load(Ordering::Relaxed);
        if v != self.audio_version {
            self.audio_version = v;
            self.processor.set_gains(self.audio.gains());
            self.processor.normalize = self.audio.normalize.load(Ordering::Relaxed);
        }
    }
    fn cur_speed(&self) -> f32 {
        f32::from_bits(self.speed.load(Ordering::Relaxed)).clamp(0.5, 2.0)
    }
    fn pull_frame(&mut self) -> Option<[i16; 2]> {
        let ch = self.inner.channels.max(1) as usize;
        let a = self.inner.next()?;
        let frame = if ch == 1 { [a, a] } else {
            let b = self.inner.next().unwrap_or(a);
            [a, b]
        };
        // EQ + normalisasi + limiter (core_a) sebelum time-stretch
        self.refresh_audio();
        Some(self.processor.process_i16(frame))
    }
    fn fill_input(&mut self, need: usize) {
        while self.in_buf.len() < need && !self.input_eof {
            match self.pull_frame() {
                Some(f) => self.in_buf.push_back(f),
                None => self.input_eof = true,
            }
        }
    }
    fn produce(&mut self) {
        const WIN: usize = 1024;
        const HOP: usize = 256;
        const TOL: i64 = 128;
        let speed = self.cur_speed();
        if (speed - 1.0).abs() < 0.01 {
            // bypass: salin langsung
            for _ in 0..512 {
                match self.pull_frame() {
                    Some(f) => {
                        self.out_buf.push_back(f[0]);
                        if self.inner.channels > 1 { self.out_buf.push_back(f[1]); }
                    }
                    None => { self.input_eof = true; self.flushed = true; break; }
                }
            }
            self.prev_tail.clear();
            self.analysis_pos = 0.0;
            self.in_buf.clear();
            return;
        }
        self.fill_input(WIN + TOL as usize + HOP * 2);
        if self.in_buf.len() < WIN {
            if self.input_eof && !self.flushed {
                for f in self.in_buf.drain(..) {
                    self.out_buf.push_back(f[0]);
                    if self.inner.channels > 1 { self.out_buf.push_back(f[1]); }
                }
                self.flushed = true;
            }
            return;
        }
        // cari offset terbaik korelasi dengan ekor sebelumnya
        let mut best_off = 0i64;
        if !self.prev_tail.is_empty() {
            let mut best = f64::MIN;
            let overlap = WIN - HOP;
            for off in -TOL..=TOL {
                let start = off.max(0) as usize;
                if start + overlap > self.in_buf.len() { continue; }
                let mut score = 0.0f64;
                let mut norm = 0.0f64;
                for i in (0..overlap).step_by(4) {
                    let a = self.prev_tail.get(i).copied().unwrap_or([0.0, 0.0]);
                    let b = self.in_buf[start + i];
                    let am = (a[0] + a[1]) as f64 * 0.5;
                    let bm = (b[0] as f64 + b[1] as f64) * 0.5;
                    score += am * bm;
                    norm += bm * bm;
                }
                let s = score / (norm.sqrt() + 1.0);
                if s > best { best = s; best_off = off; }
            }
        }
        let start = best_off.max(0) as usize;
        // overlap-add window Hann
        let mut frame_out = vec![[0f32; 2]; WIN];
        for i in 0..WIN {
            let w = 0.5 - 0.5 * ((2.0 * std::f32::consts::PI * i as f32) / (WIN as f32 - 1.0)).cos();
            let src = self.in_buf.get(start + i).copied().unwrap_or([0, 0]);
            // Hann hop 256/win 1024: jumlah window ~2, skala 0,5 anti clipping
            frame_out[i] = [src[0] as f32 * w * 0.5, src[1] as f32 * w * 0.5];
            if i < self.prev_tail.len() {
                frame_out[i][0] += self.prev_tail[i][0];
                frame_out[i][1] += self.prev_tail[i][1];
            }
        }
        for i in 0..HOP {
            self.out_buf.push_back(frame_out[i][0].clamp(-32768.0, 32767.0) as i16);
            if self.inner.channels > 1 {
                self.out_buf.push_back(frame_out[i][1].clamp(-32768.0, 32767.0) as i16);
            }
        }
        self.prev_tail = frame_out[HOP..].to_vec();
        // majukan analisis tepat HOP*speed (akumulator pecahan)
        self.analysis_pos += HOP as f64 * speed as f64;
        let advance = self.analysis_pos.floor() as usize;
        self.analysis_pos -= advance as f64;
        let drop = advance.min(self.in_buf.len());
        self.in_buf.drain(..drop);
    }
}
impl Iterator for WsolaSource {
    type Item = i16;
    fn next(&mut self) -> Option<i16> {
        while self.out_buf.is_empty() {
            if self.flushed { return None; }
            self.produce();
            if self.out_buf.is_empty() {
                if self.input_eof { self.flushed = true; return None; }
                // underrun: sunyi satu frame utuh (kanal tidak tertukar)
                for _ in 0..self.inner.channels.max(1) { self.out_buf.push_back(0); }
            }
        }
        self.out_buf.pop_front()
    }
}
impl Source for WsolaSource {
    fn current_frame_len(&self) -> Option<usize> { Some(2048) }
    fn channels(&self) -> u16 { self.inner.channels }
    fn sample_rate(&self) -> u32 { self.inner.sample_rate }
    fn total_duration(&self) -> Option<Duration> { None }
}


// ------------------------------------------------------------ fMP4 parser

fn u32b(b: &[u8], o: usize) -> u32 { u32::from_be_bytes([b[o], b[o + 1], b[o + 2], b[o + 3]]) }
fn u64b(b: &[u8], o: usize) -> u64 {
    u64::from_be_bytes([b[o], b[o + 1], b[o + 2], b[o + 3], b[o + 4], b[o + 5], b[o + 6], b[o + 7]])
}

/// timescale mdhd dari init segment (moov>trak>mdia>mdhd).
fn mdhd_timescale(init: &[u8]) -> u32 {
    let mut i = 0;
    while i + 8 < init.len() {
        if &init[i + 4..i + 8] == b"mdhd" {
            let body = i + 8;
            if body + 24 <= init.len() {
                let ver = init[body];
                let off = if ver == 1 { body + 20 } else { body + 12 };
                if off + 4 <= init.len() { return u32b(init, off); }
            }
            break;
        }
        i += 1;
    }
    44100
}

/// baseMediaDecodeTime tfdt di dalam moof -> detik (perlu timescale).
fn tfdt_time(moof: &[u8], timescale: u32) -> Option<f64> {
    let mut i = 0;
    while i + 8 < moof.len() {
        if &moof[i + 4..i + 8] == b"tfdt" {
            let body = i + 8;
            if body + 12 <= moof.len() {
                let ver = moof[body];
                let v = if ver == 1 { u64b(moof, body + 4) } else { u32b(moof, body + 4) as u64 };
                if timescale > 0 { return Some(v as f64 / timescale as f64); }
            }
            return None;
        }
        i += 1;
    }
    None
}

#[derive(PartialEq)]
enum Feed { Continue, InitReady, NeedWhole }

struct Fmp4Parser {
    buf: Vec<u8>,
    buf_abs: u64, // offset absolut buf[0] di file
    init: Vec<u8>,
    have_init: bool,
    head_only: bool, // hanya kumpulkan init, jangan decode segmen
    scanning: bool,  // mulai di tengah file: cari moof berikutnya
    pending_moof: Option<(Vec<u8>, u64)>, // (byte moof, offset absolut)
    timescale: u32,
    prev_frame: Vec<u8>, // frame AAC terakhir segmen sebelumnya (priming decoder)
    next_time: f64,  // perkiraan waktu segmen berikut bila tfdt absen
    saw_any_box: bool,
}

/// Frame ADTS terakhir dalam satu batch (utk priming segmen berikut).
fn adts_last_frame(b: &[u8]) -> Vec<u8> {
    let mut i = 0usize;
    let mut last = Vec::new();
    while i + 7 <= b.len() {
        let len = (((b[i + 3] & 3) as usize) << 11)
            | ((b[i + 4] as usize) << 3) | ((b[i + 5] >> 5) as usize);
        if len < 7 || i + len > b.len() { break; }
        last = b[i..i + len].to_vec();
        i += len;
    }
    last
}

impl Fmp4Parser {
    fn new(init: Vec<u8>, scanning: bool, head_only: bool) -> Self {
        let have_init = !init.is_empty();
        let timescale = if have_init { mdhd_timescale(&init) } else { 44100 };
        Fmp4Parser { buf: Vec::new(), buf_abs: 0, init, have_init, head_only,
            scanning, pending_moof: None, timescale, prev_frame: Vec::new(),
            next_time: 0.0, saw_any_box: false }
    }

    fn feed(&mut self, data: &[u8], abs_start: u64, store: &PcmStore, gen: u64,
            discard_before: f64) -> Feed {
        if self.buf.is_empty() { self.buf_abs = abs_start; }
        self.buf.extend_from_slice(data);
        loop {
            if self.scanning {
                match self.scan_to_moof() {
                    true => { self.scanning = false; }
                    false => return Feed::Continue, // butuh byte lagi
                }
            }
            if self.buf.len() < 8 { return Feed::Continue; }
            let size32 = u32b(&self.buf, 0);
            let ty: [u8; 4] = self.buf[4..8].try_into().unwrap();
            let (size, _hdr) = if size32 == 1 {
                if self.buf.len() < 16 { return Feed::Continue; }
                (u64b(&self.buf, 8) as usize, 16)
            } else if size32 == 0 {
                // box sampai EOF: hanya masuk akal utk mdat terakhir
                if &ty == b"mdat" && self.pending_moof.is_some() {
                    return Feed::Continue; // tunggu flush EOF
                }
                return Feed::NeedWhole;
            } else { (size32 as usize, 8) };
            if size < 8 || size > 96 * 1024 * 1024 {
                // bukan box valid: belum ada init & belum pernah lihat box
                // = bukan fMP4; selain itu sinkron ulang (hasil scan seek
                // bisa mendarat di pola moof palsu di dalam data AAC)
                if !self.saw_any_box && !self.have_init { return Feed::NeedWhole; }
                // di tengah aliran: coba sinkron ulang ke moof berikut
                self.scanning = true;
                continue;
            }
            if !self.saw_any_box && !self.have_init && &ty != b"ftyp" && &ty != b"styp" {
                return Feed::NeedWhole; // WebM/MP3/dll
            }
            if self.have_init && !self.saw_any_box && &ty != b"moof" && &ty != b"styp" {
                self.scanning = true; // mendarat bukan di moof: cari lagi
                continue;
            }
            if self.buf.len() < size { return Feed::Continue; } // box belum lengkap
            let box_bytes: Vec<u8> = self.buf.drain(..size).collect();
            let box_abs = self.buf_abs;
            self.buf_abs += size as u64;
            self.saw_any_box = true;
            match &ty {
                b"ftyp" | b"moov" => {
                    if &ty == b"moov" && !box_bytes.windows(4).any(|w| w == b"mvex") {
                        return Feed::NeedWhole; // M4A biasa, bukan fragmented
                    }
                    if !self.have_init {
                        self.init.extend_from_slice(&box_bytes);
                        if &ty == b"moov" {
                            self.have_init = true;
                            self.timescale = mdhd_timescale(&self.init);
                            let mut g = store.lock();
                            if g.gen == gen {
                                g.init = self.init.clone();
                                g.header_len = self.buf_abs;
                            }
                            if self.head_only { return Feed::InitReady; }
                        }
                    }
                }
                b"moof" => { self.pending_moof = Some((box_bytes, box_abs)); }
                b"mdat" => {
                    if let Some((moof, moof_abs)) = self.pending_moof.take() {
                        if !self.head_only {
                            self.decode_segment(&moof, moof_abs, &box_bytes, store, gen, discard_before);
                        }
                    } else if !self.have_init {
                        return Feed::NeedWhole; // mdat sebelum moov: non-faststart
                    }
                }
                _ => {} // free/sidx/styp/mfra/dll: lewati
            }
        }
    }

    /// Maju sampai awal box moof valid berikutnya. false = butuh byte lagi.
    fn scan_to_moof(&mut self) -> bool {
        let mut i = 4usize;
        while i + 4 <= self.buf.len() {
            if &self.buf[i..i + 4] == b"moof" {
                let start = i - 4;
                let size = u32b(&self.buf, start) as usize;
                // validasi: ukuran wajar + box anak pertama mfhd
                let child_ok = self.buf.len() >= start + 16
                    && &self.buf[start + 12..start + 16] == b"mfhd";
                if (16..=1024 * 1024).contains(&size) && child_ok {
                    self.buf.drain(..start);
                    self.buf_abs += start as u64;
                    return true;
                }
                if self.buf.len() < start + 16 && (16..=1024 * 1024).contains(&size) {
                    return false; // tunggu byte utk validasi
                }
            }
            i += 1;
        }
        // buang yang sudah pasti bukan awal moof, sisakan ekor utk pola terpotong
        if self.buf.len() > 64 * 1024 {
            let drop = self.buf.len() - 8;
            self.buf.drain(..drop);
            self.buf_abs += drop as u64;
        }
        false
    }

    fn decode_segment(&mut self, moof: &[u8], moof_abs: u64, mdat: &[u8],
                      store: &PcmStore, gen: u64, discard_before: f64) {
        let seg_time = tfdt_time(moof, self.timescale).unwrap_or(self.next_time);
        {
            let mut g = store.lock();
            if g.gen == gen && !g.segments.iter().any(|(t, _)| (t - seg_time).abs() < 0.01) {
                g.segments.push((seg_time, moof_abs));
                g.segments.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap());
            }
        }
        // fmp4_to_adts butuh init (aac_config + trex) + moof + mdat utuh
        let mut joined = Vec::with_capacity(self.init.len() + moof.len() + mdat.len());
        joined.extend_from_slice(&self.init);
        joined.extend_from_slice(moof);
        joined.extend_from_slice(mdat);
        let Some(adts) = crate::fmp4::fmp4_to_adts(&joined) else { return };
        // Priming: decoder AAC baru per segmen kehilangan overlap IMDCT
        // frame sebelumnya (klik di batas segmen). Umpankan frame AAC
        // terakhir segmen lalu, buang 1024 frame PCM pertamanya:
        // hasil terukur identik bit-per-bit dengan decode utuh.
        let last_frame = adts_last_frame(&adts);
        let mut input = std::mem::take(&mut self.prev_frame);
        let primed = !input.is_empty();
        input.extend_from_slice(&adts);
        match crate::player::decode_adts_pcm(input) {
            Ok((mut pcm, ch, sr)) => {
                if primed {
                    let drop = (1024 * ch as usize).min(pcm.len());
                    pcm.drain(..drop);
                }
                self.prev_frame = last_frame;
                let dur = pcm.len() as f64 / (sr as f64 * ch as f64);
                self.next_time = seg_time + dur;
                store.append_at(gen, Some(seg_time), pcm, ch, sr, discard_before);
            }
            Err(_) => { /* segmen rusak: lewati, segmen berikut tetap jalan */ }
        }
    }

    fn flush_eof(&mut self, store: &PcmStore, gen: u64, discard_before: f64) {
        // mdat terakhir berukuran 0 (sampai EOF) atau sisa buf = mdat utuh
        if let Some((moof, moof_abs)) = self.pending_moof.take() {
            if self.buf.len() >= 8 && &self.buf[4..8] == b"mdat" && !self.head_only {
                let mdat = std::mem::take(&mut self.buf);
                self.decode_segment(&moof, moof_abs, &mdat, store, gen, discard_before);
            }
        }
    }
}

// ------------------------------------------------------------------ fetch

enum FetchEvent<'a> {
    Headers { total: Option<u64> },
    Data(&'a [u8]),
}
struct FetchInfo {
    total: Option<u64>,
    delivered: u64,
    delivered_all: bool, // server mengabaikan Range & mengirim seluruh file (start=0)
}

/// Ambil rentang [start, end] inklusif (end None = sampai EOF), serahkan
/// per sub-read ke callback; callback false = berhenti (batal/init siap).
/// HTTP: Range diteruskan ke proxy; 200 utk start>0 ditangani dgn
/// melewati byte awal. Putus di tengah: lanjutkan dari offset terakhir
/// (maks 3x) agar parser tidak menerima byte ganda.
fn fetch_range(source: &ProgSource, client: &reqwest::blocking::Client,
               start: u64, end: Option<u64>, cancel: &AtomicBool,
               cb: &mut dyn FnMut(FetchEvent) -> bool) -> Result<FetchInfo, String> {
    match source {
        ProgSource::Memory(bytes) => {
            let total = bytes.len() as u64;
            if !cb(FetchEvent::Headers { total: Some(total) }) {
                return Ok(FetchInfo { total: Some(total), delivered: 0, delivered_all: false });
            }
            let s = (start as usize).min(bytes.len());
            let e = end.map(|v| ((v + 1) as usize).min(bytes.len())).unwrap_or(bytes.len());
            let mut delivered = 0u64;
            let mut i = s;
            while i < e {
                if cancel.load(Ordering::Relaxed) { break; }
                let j = (i + 65536).min(e);
                delivered += (j - i) as u64;
                if !cb(FetchEvent::Data(&bytes[i..j])) { break; }
                i = j;
            }
            Ok(FetchInfo { total: Some(total), delivered,
                delivered_all: start == 0 && e == bytes.len() })
        }
        ProgSource::File(path) => {
            let mut f = std::fs::File::open(path).map_err(|e| e.to_string())?;
            let total = f.metadata().map(|m| m.len()).unwrap_or(0);
            if !cb(FetchEvent::Headers { total: Some(total) }) {
                return Ok(FetchInfo { total: Some(total), delivered: 0, delivered_all: false });
            }
            f.seek(SeekFrom::Start(start)).map_err(|e| e.to_string())?;
            let want = end.map(|v| v + 1 - start).unwrap_or(total.saturating_sub(start));
            let mut delivered = 0u64;
            let mut buf = [0u8; 65536];
            while delivered < want {
                if cancel.load(Ordering::Relaxed) { break; }
                let n = f.read(&mut buf).map_err(|e| e.to_string())?;
                if n == 0 { break; }
                let take = ((want - delivered) as usize).min(n);
                delivered += take as u64;
                if !cb(FetchEvent::Data(&buf[..take])) { break; }
            }
            Ok(FetchInfo { total: Some(total), delivered,
                delivered_all: start == 0 && delivered >= total })
        }
        ProgSource::Http(url) => {
            let mut pos = start;
            let mut delivered = 0u64;
            let mut total: Option<u64> = None;
            let mut last_err = String::new();
            for attempt in 0..3 {
                if cancel.load(Ordering::Relaxed) { break; }
                let range = match end {
                    Some(e) => format!("bytes={}-{}", pos, e),
                    None => format!("bytes={}-", pos),
                };
                let resp = client.get(url).header("Range", range).send();
                let mut resp = match resp {
                    Ok(r) => r,
                    Err(e) => { last_err = e.to_string();
                        std::thread::sleep(Duration::from_millis(300 * (attempt + 1))); continue; }
                };
                let status = resp.status().as_u16();
                if status == 416 && delivered > 0 {
                    // rentang mulai tepat di EOF: file sudah utuh diterima
                    return Ok(FetchInfo { total, delivered, delivered_all: false });
                }
                if status != 200 && status != 206 {
                    last_err = format!("HTTP {}", status);
                    std::thread::sleep(Duration::from_millis(300 * (attempt + 1)));
                    continue;
                }
                if status == 206 {
                    if let Some(cr) = resp.headers().get("content-range")
                        .and_then(|v| v.to_str().ok()) {
                        if let Some(t) = cr.rsplit('/').next().and_then(|s| s.trim().parse::<u64>().ok()) {
                            total = Some(t);
                        }
                    }
                } else if let Some(cl) = resp.headers().get("content-length")
                    .and_then(|v| v.to_str().ok()).and_then(|s| s.parse::<u64>().ok()) {
                    total = Some(if pos == 0 { cl } else { cl });
                }
                if attempt == 0 && !cb(FetchEvent::Headers { total }) {
                    return Ok(FetchInfo { total, delivered, delivered_all: false });
                }
                // 200 padahal minta mulai pos>0: lewati pos byte pertama
                let mut skip: u64 = if status == 200 { pos } else { 0 };
                let want: Option<u64> = end.map(|e| e + 1 - start);
                let mut buf = [0u8; 32768];
                let mut read_err: Option<String> = None;
                loop {
                    if cancel.load(Ordering::Relaxed) { break; }
                    if let Some(w) = want { if delivered >= w { break; } }
                    match resp.read(&mut buf) {
                        Ok(0) => break,
                        Ok(n) => {
                            let mut slice = &buf[..n];
                            if skip > 0 {
                                let s = (skip as usize).min(slice.len());
                                skip -= s as u64;
                                slice = &slice[s..];
                                if slice.is_empty() { continue; }
                            }
                            if let Some(w) = want {
                                let room = (w - delivered) as usize;
                                if slice.len() > room { slice = &slice[..room]; }
                            }
                            delivered += slice.len() as u64;
                            pos += slice.len() as u64;
                            if !cb(FetchEvent::Data(slice)) {
                                return Ok(FetchInfo { total, delivered, delivered_all: false });
                            }
                        }
                        Err(e) => { read_err = Some(e.to_string()); break; }
                    }
                }
                let done = match want {
                    Some(w) => delivered >= w
                        || total.map(|t| start + delivered >= t).unwrap_or(false),
                    None => read_err.is_none(),
                };
                if done || cancel.load(Ordering::Relaxed) {
                    let all = status == 200 && start == 0
                        && total.map(|t| delivered >= t).unwrap_or(end.is_none());
                    return Ok(FetchInfo { total, delivered, delivered_all: all });
                }
                if let Some(e) = read_err { last_err = e; }
                else if delivered == 0 { last_err = "stream kosong".into(); }
                // putus di tengah: ulangi dari pos terakhir (bukan dari awal)
                std::thread::sleep(Duration::from_millis(300 * (attempt + 1)));
            }
            if delivered > 0 && end.is_none() {
                return Ok(FetchInfo { total, delivered, delivered_all: false });
            }
            Err(if last_err.is_empty() { "stream gagal".into() } else { last_err })
        }
    }
}

fn http_client() -> Result<reqwest::blocking::Client, String> {
    reqwest::blocking::Client::builder()
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(60))
        .build().map_err(|e| e.to_string())
}

/// Perkiraan offset byte utk waktu `sec`. Peta segmen dikenal = persis;
/// selain itu proporsi total/durasi, cadangan bitrate nominal itag.
fn estimate_offset(sec: f64, total: u64, dur: f64, header_len: u64, low: bool,
                   segments: &[(f64, u64)]) -> u64 {
    if sec <= 0.0 { return 0; }
    let mut best: Option<(f64, u64)> = None;
    for (t, off) in segments {
        if *t <= sec && best.map(|(bt, _)| *t > bt).unwrap_or(true) { best = Some((*t, *off)); }
    }
    if let Some((t, off)) = best {
        if sec - t < 12.0 { return off; } // segmen dikenal dekat target
    }
    let est = if total > header_len && dur > 1.0 {
        header_len as f64 + (sec / dur) * (total - header_len) as f64
    } else {
        sec * (if low { 48_000.0 } else { 128_000.0 }) / 8.0
    };
    // mundur 192KB agar moof sebelum target ikut tertangkap pemindaian
    (est as u64).saturating_sub(192 * 1024).max(header_len)
}

// ----------------------------------------------------------------- loader

struct LoaderJob {
    req: ProgRequest,
    store: Arc<PcmStore>,
    cursor: Arc<AtomicU64>,
    cancel: Arc<AtomicBool>,
    gen: u64,
    start_pos: f64, // posisi media yang diminta (0 = dari awal)
}

/// Unduh utuh (fallback non-fMP4): Range 512KB 4 paralel persis cara
/// lama, lalu decode_pcm. PCM tetap masuk PcmStore yang sama.
fn load_whole(job: &LoaderJob, client: &reqwest::blocking::Client) -> Result<(), String> {
    let first_end = CHUNK_BYTES - 1;
    let mut first: Vec<u8> = Vec::new();
    let info = fetch_range(&job.req.source, client, 0, Some(first_end), &job.cancel,
        &mut |ev| { if let FetchEvent::Data(d) = ev { first.extend_from_slice(d); } true })?;
    if info.delivered_all || info.total.map(|t| t <= first.len() as u64).unwrap_or(false) {
        return finish_whole(job, first);
    }
    let total = match info.total {
        Some(t) if t > first.len() as u64 => t,
        _ => {
            // total tak diketahui: lanjutkan aliran sampai EOF
            let mut all = first;
            let from = all.len() as u64;
            fetch_range(&job.req.source, client, from, None, &job.cancel,
                &mut |ev| { if let FetchEvent::Data(d) = ev { all.extend_from_slice(d); } true })?;
            return finish_whole(job, all);
        }
    };
    let n_chunks = ((total + CHUNK_BYTES - 1) / CHUNK_BYTES) as usize;
    let parts: Arc<Mutex<Vec<Option<Vec<u8>>>>> =
        Arc::new(Mutex::new((0..n_chunks).map(|_| None).collect()));
    parts.lock().unwrap()[0] = Some(first);
    let next = Arc::new(AtomicUsize::new(1));
    let err: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));
    let mut handles = Vec::new();
    for _ in 0..PARALLEL {
        let (source, client, cancel, parts, next, err) = (
            job.req.source.clone(), client.clone(), job.cancel.clone(),
            parts.clone(), next.clone(), err.clone());
        handles.push(std::thread::spawn(move || loop {
            if cancel.load(Ordering::Relaxed) { break; }
            let i = next.fetch_add(1, Ordering::SeqCst);
            if i >= n_chunks { break; }
            let start = i as u64 * CHUNK_BYTES;
            let end = ((i as u64 + 1) * CHUNK_BYTES - 1).min(total - 1);
            let mut data: Vec<u8> = Vec::new();
            match fetch_range(&source, &client, start, Some(end), &cancel,
                &mut |ev| { if let FetchEvent::Data(d) = ev { data.extend_from_slice(d); } true }) {
                Ok(_) => { parts.lock().unwrap()[i] = Some(data); }
                Err(e) => {
                    let mut g = err.lock().unwrap();
                    if g.is_none() { *g = Some(e); }
                    break;
                }
            }
        }));
    }
    for h in handles { let _ = h.join(); }
    if job.cancel.load(Ordering::Relaxed) { return Ok(()); }
    if let Some(e) = err.lock().unwrap().clone() { return Err(e); }
    let parts = parts.lock().unwrap();
    let mut all = Vec::with_capacity(total as usize);
    for p in parts.iter() {
        all.extend_from_slice(p.as_ref().ok_or("potongan stream hilang")?);
    }
    all.truncate(total as usize);
    finish_whole(job, all)
}

fn finish_whole(job: &LoaderJob, bytes: Vec<u8>) -> Result<(), String> {
    {
        let mut g = job.store.lock();
        if g.gen == job.gen { g.bytes_fetched = bytes.len() as u64; g.bytes_total = bytes.len() as u64; }
    }
    let (pcm, ch, sr, _dur) = crate::player::decode_pcm(bytes)?;
    job.store.append_at(job.gen, Some(0.0), pcm, ch, sr, 0.0);
    job.store.set_eof(job.gen);
    Ok(())
}

fn buffered_ahead(job: &LoaderJob) -> f64 {
    let g = job.store.lock();
    if g.sample_rate == 0 { return 0.0; }
    let pos = job.cursor.load(Ordering::Relaxed) as f64 / g.sample_rate as f64;
    (g.end_time() - pos).max(0.0)
}

fn run_loader(job: LoaderJob) {
    let client = match http_client() {
        Ok(c) => c,
        Err(e) => { job.store.set_error(job.gen, e); return; }
    };
    match run_loader_inner(&job, &client) {
        Ok(()) => {}
        Err(e) => {
            if !job.cancel.load(Ordering::Relaxed) {
                // sudah ada PCM? tandai EOF agar yang terbuffer tetap bunyi habis
                let has_pcm = { let g = job.store.lock(); !g.samples.is_empty() };
                if has_pcm { job.store.set_eof(job.gen); }
                job.store.set_error(job.gen, e);
            }
        }
    }
}

fn run_loader_inner(job: &LoaderJob, client: &reqwest::blocking::Client) -> Result<(), String> {
    let (known_init, known_total, known_header, segments) = {
        let g = job.store.lock();
        (g.init.clone(), g.bytes_total, g.header_len, g.segments.clone())
    };
    let discard = job.start_pos;
    let mut parser: Fmp4Parser;
    let start_byte: u64;
    let mut total: u64 = known_total;

    if job.start_pos > 0.5 && known_init.is_empty() {
        // Perlu init dulu sebelum bisa lompat: ambil kepala file saja.
        parser = Fmp4Parser::new(Vec::new(), false, true);
        let mut feed = Feed::Continue;
        let mut abs = 0u64;
        let info = {
            let parser = &mut parser;
            let feed = &mut feed;
            let abs = &mut abs;
            fetch_range(&job.req.source, client, 0, Some(HEAD_BYTES - 1), &job.cancel,
                &mut |ev| match ev {
                    FetchEvent::Headers { .. } => true,
                    FetchEvent::Data(d) => {
                        let r = parser.feed(d, *abs, &job.store, job.gen, discard);
                        *abs += d.len() as u64;
                        let cont = r == Feed::Continue;
                        *feed = r;
                        cont
                    }
                })?
        };
        if let Some(t) = info.total { total = t; }
        if feed == Feed::NeedWhole { return load_whole(job, client); }
        if !parser.have_init {
            // init lebih besar dari HEAD: lanjutkan berurutan dari awal
            // (parser decode sekalian, PCM sebelum target dibuang)
            parser.head_only = false;
            return stream_from(job, client, parser, abs, total, discard, false);
        }
        parser.head_only = false;
        parser.scanning = true;
        parser.buf.clear();
        let header = { job.store.lock().header_len };
        start_byte = estimate_offset(job.start_pos, total, job.req.dur_hint,
            header, job.req.low, &segments);
        if start_byte <= HEAD_BYTES {
            // target masih di kepala file: putar dari awal saja
            let p2 = Fmp4Parser::new(parser.init.clone(), false, false);
            return stream_from(job, client, p2, 0, total, discard, true);
        }
    } else if job.start_pos > 0.5 {
        parser = Fmp4Parser::new(known_init, true, false);
        start_byte = estimate_offset(job.start_pos, total, job.req.dur_hint,
            known_header, job.req.low, &segments);
    } else {
        parser = Fmp4Parser::new(known_init, false, false);
        start_byte = 0;
    }
    stream_from(job, client, parser, start_byte, total, discard, start_byte > 0)
}

/// Alirkan dari start_byte: chunk pertama dibaca sub-read (bunyi cepat),
/// chunk berikutnya 512KB x4 paralel diserahkan berurutan ke parser.
fn stream_from(job: &LoaderJob, client: &reqwest::blocking::Client,
               mut parser: Fmp4Parser, start_byte: u64, mut total: u64,
               discard: f64, scanning: bool) -> Result<(), String> {
    parser.scanning = scanning;
    let first_end = start_byte + CHUNK_BYTES - 1;
    let (wtx, wrx) = channel::<(u64, Result<Vec<u8>, String>)>();
    let workers_started = Arc::new(AtomicBool::new(false));
    let window = Arc::new(AtomicU64::new(start_byte + CHUNK_BYTES));
    let mut feed_state = Feed::Continue;
    let mut abs = start_byte;
    let info = {
        let parser = &mut parser;
        let feed_state = &mut feed_state;
        let abs = &mut abs;
        let total_ref = &mut total;
        let wtx = &wtx;
        let workers_started = &workers_started;
        let window = &window;
        fetch_range(&job.req.source, client, start_byte, Some(first_end), &job.cancel,
            &mut |ev| match ev {
                FetchEvent::Headers { total: t, .. } => {
                    if let Some(t) = t {
                        *total_ref = t;
                        let mut g = job.store.lock();
                        if g.gen == job.gen { g.bytes_total = t; }
                        // mulai pekerja paralel utk chunk setelah yang pertama
                        if t > first_end + 1 && !workers_started.swap(true, Ordering::SeqCst) {
                            spawn_chunk_workers(job, client, start_byte + CHUNK_BYTES, t, wtx.clone(), window.clone());
                        }
                    }
                    true
                }
                FetchEvent::Data(d) => {
                    {
                        let mut g = job.store.lock();
                        if g.gen == job.gen { g.bytes_fetched += d.len() as u64; }
                    }
                    let r = parser.feed(d, *abs, &job.store, job.gen, discard);
                    *abs += d.len() as u64;
                    let cont = r == Feed::Continue;
                    *feed_state = r;
                    cont
                }
            })?
    };
    if job.cancel.load(Ordering::Relaxed) { return Ok(()); }
    if feed_state == Feed::NeedWhole {
        return load_whole(job, client);
    }
    if info.delivered_all || (total > 0 && start_byte + info.delivered >= total) {
        parser.flush_eof(&job.store, job.gen, discard);
        job.store.set_eof(job.gen);
        return Ok(());
    }
    if total == 0 {
        // total tak diketahui: lanjutkan berurutan sampai EOF/short read
        let mut pos = start_byte + info.delivered;
        loop {
            if job.cancel.load(Ordering::Relaxed) { return Ok(()); }
            while buffered_ahead(job) > AHEAD_CAP_SECS
                && !job.cancel.load(Ordering::Relaxed) {
                std::thread::sleep(Duration::from_millis(100));
            }
            let mut got = 0u64;
            let mut fs = Feed::Continue;
            let r = {
                let parser = &mut parser;
                let fs = &mut fs;
                let got = &mut got;
                let mut a = pos;
                fetch_range(&job.req.source, client, pos, Some(pos + CHUNK_BYTES - 1),
                    &job.cancel, &mut |ev| match ev {
                        FetchEvent::Headers { .. } => true,
                        FetchEvent::Data(d) => {
                            *got += d.len() as u64;
                            let r = parser.feed(d, a, &job.store, job.gen, discard);
                            a += d.len() as u64;
                            let cont = r == Feed::Continue;
                            *fs = r;
                            cont
                        }
                    })
            };
            match r {
                Ok(_) => {
                    pos += got;
                    if fs == Feed::NeedWhole { return load_whole(job, client); }
                    if got < CHUNK_BYTES {
                        parser.flush_eof(&job.store, job.gen, discard);
                        job.store.set_eof(job.gen);
                        return Ok(());
                    }
                }
                Err(e) => return Err(e),
            }
        }
    }
    // serahkan hasil pekerja ke parser berurutan
    let mut expect = start_byte + CHUNK_BYTES;
    let mut pending: HashMap<u64, Vec<u8>> = HashMap::new();
    let mut worker_err: Option<String> = None;
    while expect < total {
        if job.cancel.load(Ordering::Relaxed) { return Ok(()); }
        if let Some(data) = pending.remove(&expect) {
            {
                let mut g = job.store.lock();
                if g.gen == job.gen { g.bytes_fetched += data.len() as u64; }
            }
            let r = parser.feed(&data, expect, &job.store, job.gen, discard);
            if r == Feed::NeedWhole { return load_whole(job, client); }
            expect += CHUNK_BYTES;
            window.store(expect, Ordering::Relaxed);
            continue;
        }
        match wrx.recv_timeout(Duration::from_millis(200)) {
            Ok((off, Ok(data))) => { pending.insert(off, data); }
            Ok((_, Err(e))) => { worker_err = Some(e); break; }
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                if workers_started.load(Ordering::Relaxed) { continue; }
                // pekerja belum mulai (total dikenal dari seek, bukan header)
                spawn_chunk_workers(job, client, expect, total, wtx.clone(), window.clone());
                workers_started.store(true, Ordering::SeqCst);
            }
            Err(_) => break,
        }
    }
    if let Some(e) = worker_err { return Err(e); }
    if job.cancel.load(Ordering::Relaxed) { return Ok(()); }
    parser.flush_eof(&job.store, job.gen, discard);
    job.store.set_eof(job.gen);
    Ok(())
}

fn spawn_chunk_workers(job: &LoaderJob, client: &reqwest::blocking::Client,
                       from: u64, total: u64,
                       tx: Sender<(u64, Result<Vec<u8>, String>)>,
                       window: Arc<AtomicU64>) {
    let next = Arc::new(AtomicU64::new(from));
    for _ in 0..PARALLEL {
        let (source, client, cancel, next, tx) = (
            job.req.source.clone(), client.clone(), job.cancel.clone(),
            next.clone(), tx.clone());
        let store = job.store.clone();
        let cursor = job.cursor.clone();
        let window = window.clone();
        let gen = job.gen;
        std::thread::spawn(move || loop {
            if cancel.load(Ordering::Relaxed) { break; }
            // backpressure: jangan unduh jauh mendahului posisi putar
            loop {
                if cancel.load(Ordering::Relaxed) { return; }
                let ahead = {
                    let g = store.lock();
                    if g.sample_rate == 0 { 0.0 } else {
                        let pos = cursor.load(Ordering::Relaxed) as f64 / g.sample_rate as f64;
                        (g.end_time() - pos).max(0.0)
                    }
                };
                if ahead <= AHEAD_CAP_SECS { break; }
                std::thread::sleep(Duration::from_millis(120));
            }
            let start = next.fetch_add(CHUNK_BYTES, Ordering::SeqCst);
            if start >= total { break; }
            // jangan menumpuk chunk jauh di depan yang ditunggu parser
            while start >= window.load(Ordering::Relaxed) + 8 * CHUNK_BYTES {
                if cancel.load(Ordering::Relaxed) { return; }
                std::thread::sleep(Duration::from_millis(80));
            }
            let end = (start + CHUNK_BYTES - 1).min(total - 1);
            let mut data: Vec<u8> = Vec::with_capacity((end - start + 1) as usize);
            let r = fetch_range(&source, &client, start, Some(end), &cancel,
                &mut |ev| { if let FetchEvent::Data(d) = ev { data.extend_from_slice(d); } true });
            let _ = gen;
            match r {
                Ok(_) => { if tx.send((start, Ok(data))).is_err() { break; } }
                Err(e) => { let _ = tx.send((start, Err(e))); break; }
            }
        });
    }
}

// ------------------------------------------------------------------- deck

struct Deck {
    req: ProgRequest,
    store: Arc<PcmStore>,
    cursor: Arc<AtomicU64>,
    cancel: Arc<AtomicBool>,
    sink: Option<Sink>,
    want_play: bool,
    gain: f32, // gain fade (0..1), di luar volume pengguna
    seek_target: f64,
    load_started: Instant,
    first_sound_ms: u64,
    end_since: Option<Instant>,
}

impl Deck {
    fn new(req: ProgRequest, want_play: bool) -> Deck {
        let store = PcmStore::new(req.dur_hint);
        let cursor = Arc::new(AtomicU64::new(0));
        let cancel = Arc::new(AtomicBool::new(false));
        let deck = Deck { seek_target: req.start_pos, req, store, cursor, cancel,
            sink: None, want_play, gain: 1.0, load_started: Instant::now(),
            first_sound_ms: 0, end_since: None };
        deck.spawn_loader(deck.req.start_pos);
        deck
    }
    fn spawn_loader(&self, start_pos: f64) {
        let gen = { let mut g = self.store.lock(); g.gen += 1; g.gen };
        let job = LoaderJob { req: self.req.clone(), store: self.store.clone(),
            cursor: self.cursor.clone(), cancel: self.cancel.clone(), gen, start_pos };
        std::thread::spawn(move || run_loader(job));
    }
    fn pos(&self) -> f64 {
        let g = self.store.lock();
        if g.sample_rate == 0 { return self.seek_target; }
        let cur = self.cursor.load(Ordering::Relaxed);
        if cur < g.base_frame {
            // loader mulai di tengah lagu, kursor belum dinormalisasi engine
            return if g.samples.is_empty() { self.seek_target } else { g.base_time() };
        }
        cur as f64 / g.sample_rate as f64
    }
    fn normalize_cursor(&self) {
        let g = self.store.lock();
        if self.cursor.load(Ordering::Relaxed) < g.base_frame {
            self.cursor.store(g.base_frame, Ordering::Relaxed);
        }
    }
    fn dur(&self) -> f64 { self.store.lock().dur_known }
    fn buffered_end(&self) -> f64 { self.store.lock().end_time() }
    fn is_eof(&self) -> bool { self.store.lock().eof }
    fn error(&self) -> String { self.store.lock().error.clone() }
    fn ready(&self) -> bool {
        // cukup PCM utk mulai bunyi dari posisi kursor saat ini
        let g = self.store.lock();
        if g.sample_rate == 0 { return false; }
        let pos = self.cursor.load(Ordering::Relaxed) as f64 / g.sample_rate as f64;
        let ahead = g.end_time() - pos.max(self.seek_target.min(g.end_time()));
        ahead >= READY_BUFFER_SECS || (g.eof && ahead > 0.05)
    }
    fn finished(&self) -> bool {
        let g = self.store.lock();
        g.eof && g.sample_rate > 0
            && self.cursor.load(Ordering::Relaxed) >= g.end_frame()
            && !g.samples.is_empty()
    }
    fn kill(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
        if let Some(s) = self.sink.take() { s.stop(); }
    }
}
impl Drop for Deck {
    fn drop(&mut self) { self.cancel.store(true, Ordering::Relaxed); }
}

// ----------------------------------------------------------------- engine

enum Cmd {
    Play(ProgRequest),
    Pause,
    Resume,
    Seek(f64),
    Volume(f32),
    Speed(f32),
    CrossfadeSecs(f32),
    Segments(Vec<(f64, f64)>),
    Preload(ProgRequest),
    CancelPreload,
    CrossfadeTo(ProgRequest, f32),
    SwitchQuality(ProgRequest),
    Eq([f32; 5], bool),
    Stop,
}

struct Fade {
    started: Instant,
    dur: f32,
}

struct Engine {
    stream: Option<(OutputStream, rodio::OutputStreamHandle)>,
    dummy: bool,
    active: Option<Deck>,
    standby: Option<Deck>,     // preload berikutnya (auto crossfade/gapless)
    pending: Option<Deck>,     // crossfade manual / ganti kualitas menunggu siap
    pending_fade: f32,
    pending_is_quality: bool,
    fading_out: Option<Deck>,
    fade: Option<Fade>,
    volume: f32,
    speed: f32,
    speed_bits: Arc<std::sync::atomic::AtomicU32>,
    crossfade_secs: f32,
    segments: Vec<(f64, f64)>,
    audio: Arc<AudioSettings>,
    generation: u64,
    ended: bool,
    notice_error: String,
    last_tick: Instant,
}

impl Engine {
    fn ensure_sink(&mut self, which: u8) {
        // which: 0 active, 1 fading_out
        if self.dummy { return; }
        let Some((_, handle)) = &self.stream else { return };
        let deck = match which { 0 => &mut self.active, _ => &mut self.fading_out };
        let Some(deck) = deck else { return };
        if deck.sink.is_some() { return; }
        let (ch, sr, ahead, eof) = {
            let g = deck.store.lock();
            let pos = if g.sample_rate > 0 {
                deck.cursor.load(Ordering::Relaxed) as f64 / g.sample_rate as f64
            } else { 0.0 };
            (g.channels, g.sample_rate, g.end_time() - pos, g.eof)
        };
        if ch == 0 || sr == 0 { return; }
        if ahead < START_BUFFER_SECS && !(eof && ahead > 0.0) { return; }
        if deck.first_sound_ms == 0 {
            deck.first_sound_ms = deck.load_started.elapsed().as_millis() as u64;
        }
        match Sink::try_new(handle) {
            Ok(s) => {
                s.set_volume(self.volume * deck.gain);
                s.set_speed(1.0);
                s.append(WsolaSource::with_audio(RingSource { store: deck.store.clone(),
                    cursor: deck.cursor.clone(), chan_idx: 0, channels: ch, sample_rate: sr },
                    self.speed_bits.clone(), self.audio.clone()));
                if deck.want_play { s.play(); } else { s.pause(); }
                deck.sink = Some(s);
            }
            Err(_) => { self.dummy = true; }
        }
    }

    fn apply_levels(&self) {
        for deck in [&self.active, &self.fading_out, &self.standby, &self.pending] {
            if let Some(d) = deck {
                if let Some(s) = &d.sink {
                    s.set_volume(self.volume * d.gain);
                    s.set_speed(1.0);
                }
            }
        }
    }

    fn begin_fade(&mut self, incoming: Deck, fade_secs: f32, count_generation: bool) {
        let mut incoming = incoming;
        incoming.want_play = true;
        incoming.gain = if fade_secs <= 0.01 { 1.0 } else { 0.0 };
        if let Some(mut old) = self.active.take() {
            if fade_secs <= 0.01 {
                old.kill();
            } else {
                if let Some(mut prev) = self.fading_out.take() { prev.kill(); }
                self.fading_out = Some(old);
                self.fade = Some(Fade { started: Instant::now(), dur: fade_secs });
            }
        }
        if count_generation { self.generation += 1; }
        self.active = Some(incoming);
        self.ended = false;
        self.ensure_sink(0);
        self.ensure_sink(1);
        self.apply_levels();
    }

    fn seek_active(&mut self, sec: f64) {
        // SponsorBlock: target di dalam segmen -> lompat ke ujungnya
        let sec = adjust_for_segments(sec, &self.segments);
        if let Some(mut old) = self.fading_out.take() { old.kill(); }
        self.fade = None;
        let Some(deck) = &mut self.active else { return };
        let dur = deck.dur();
        let sec = if dur > 0.0 { sec.clamp(0.0, (dur - 0.05).max(0.0)) } else { sec.max(0.0) };
        deck.seek_target = sec;
        deck.end_since = None;
        self.ended = false;
        let (base, end, sr, eof) = {
            let g = deck.store.lock();
            (g.base_time(), g.end_time(), g.sample_rate, g.eof)
        };
        let in_buffer = sr > 0 && sec >= base && (sec <= end - 0.2 || (eof && sec <= end));
        if in_buffer {
            if let Some(s) = deck.sink.take() { s.stop(); }
            deck.cursor.store((sec * sr as f64) as u64, Ordering::Relaxed);
            deck.gain = 1.0;
            self.ensure_sink(0);
            self.apply_levels();
        } else {
            // keluar buffer: loader baru dari offset perkiraan/peta segmen
            if let Some(s) = deck.sink.take() { s.stop(); }
            deck.cancel.store(true, Ordering::Relaxed);
            deck.cancel = Arc::new(AtomicBool::new(false));
            {
                let mut g = deck.store.lock();
                g.samples.clear();
                g.eof = false;
                g.error.clear();
                g.bytes_fetched = 0;
                if g.sample_rate > 0 {
                    g.base_frame = (sec * g.sample_rate as f64) as u64;
                    deck.cursor.store(g.base_frame, Ordering::Relaxed);
                }
            }
            deck.load_started = Instant::now();
            deck.first_sound_ms = 0;
            deck.gain = 1.0;
            deck.spawn_loader(sec);
        }
    }

    fn tick(&mut self) {
        let now = Instant::now();
        let dt = now.duration_since(self.last_tick).as_secs_f64().min(0.25);
        self.last_tick = now;

        for deck in [&self.active, &self.standby, &self.pending, &self.fading_out] {
            if let Some(d) = deck { d.normalize_cursor(); }
        }
        // dummy clock: majukan kursor deck yang mau bunyi
        if self.dummy {
            for deck in [&mut self.active, &mut self.fading_out] {
                if let Some(d) = deck {
                    if !d.want_play { continue; }
                    let g = d.store.lock();
                    if g.sample_rate == 0 { continue; }
                    let cur_pos = d.cursor.load(Ordering::Relaxed) as f64 / g.sample_rate as f64;
                    if d.first_sound_ms == 0 && g.end_time() - cur_pos >= START_BUFFER_SECS {
                        d.first_sound_ms = d.load_started.elapsed().as_millis() as u64;
                    }
                    let cur = d.cursor.load(Ordering::Relaxed);
                    let adv = (dt * self.speed as f64 * g.sample_rate as f64) as u64;
                    let target = (cur + adv).min(g.end_frame());
                    // jangan majukan melewati data yang belum ada
                    d.cursor.store(target, Ordering::Relaxed);
                }
            }
        }

        // deck cadangan/pending gagal total: buang agar ended/auto tidak macet
        if let Some(d) = &self.pending {
            if !d.error().is_empty() && !d.ready() {
                self.notice_error = d.error();
                if let Some(mut d) = self.pending.take() { d.kill(); }
            }
        }
        if let Some(d) = &self.standby {
            if !d.error().is_empty() && !d.ready() {
                self.notice_error = d.error();
                if let Some(mut d) = self.standby.take() { d.kill(); }
            }
        }
        self.ensure_sink(0);
        self.ensure_sink(1);

        // ramp crossfade (equal-power)
        if let Some(fade) = &self.fade {
            let t = (fade.started.elapsed().as_secs_f32() / fade.dur).clamp(0.0, 1.0);
            if let Some(d) = &mut self.active { d.gain = (t * std::f32::consts::FRAC_PI_2).sin(); }
            if let Some(d) = &mut self.fading_out { d.gain = (t * std::f32::consts::FRAC_PI_2).cos(); }
            self.apply_levels();
            if t >= 1.0 {
                if let Some(mut old) = self.fading_out.take() { old.kill(); }
                if let Some(d) = &mut self.active { d.gain = 1.0; }
                self.fade = None;
                self.apply_levels();
            }
        }

        // pending (crossfade manual / ganti kualitas) siap -> tukar
        if self.pending_is_quality {
            let stale = match (&self.active, &self.pending) {
                (Some(a), Some(p)) => p.is_eof() && a.pos() > p.buffered_end() + 0.5,
                _ => false,
            };
            if stale { if let Some(mut d) = self.pending.take() { d.kill(); } }
        }
        let pending_ready = self.pending.as_ref().map(|d| d.ready()).unwrap_or(false);
        if pending_ready {
            let mut incoming = self.pending.take().unwrap();
            if self.pending_is_quality {
                // samakan posisi dengan deck aktif saat ini juga
                if let Some(active) = &self.active {
                    let pos = active.pos();
                    let (sr, base, end) = {
                        let g = incoming.store.lock();
                        (g.sample_rate, g.base_time(), g.end_time())
                    };
                    if sr > 0 && pos >= base && pos <= end {
                        incoming.cursor.store((pos * sr as f64) as u64, Ordering::Relaxed);
                        incoming.seek_target = pos;
                    }
                }
                let fade = self.pending_fade;
                self.begin_fade(incoming, fade, false);
            } else {
                let fade = self.pending_fade;
                self.begin_fade(incoming, fade, true);
            }
        }

        // SponsorBlock skip
        if let Some(deck) = &self.active {
            if deck.want_play && self.fade.is_none() {
                let pos = deck.pos();
                if let Some(end) = segment_at(pos, &self.segments) {
                    if end - pos > 0.05 { self.seek_active(end + 0.01); }
                }
            }
        }

        // auto crossfade/gapless ke deck cadangan
        if self.pending.is_none() && self.fade.is_none() {
            let should_switch = match (&self.active, &self.standby) {
                (Some(active), Some(next)) => {
                    if !next.ready() && !active.finished() { false }
                    else if active.finished() { next.ready() || next.is_eof() }
                    else {
                        let remaining = active.dur() - active.pos();
                        active.dur() > 0.0 && remaining <= (self.crossfade_secs.max(0.05) * self.speed) as f64
                            && next.ready()
                    }
                }
                _ => false,
            };
            if should_switch {
                let next = self.standby.take().unwrap();
                let fade = self.crossfade_secs;
                self.begin_fade(next, fade, true);
            }
        }

        // ended
        if let Some(deck) = &mut self.active {
            if deck.finished() && self.fading_out.is_none() {
                let sink_empty = deck.sink.as_ref().map(|s| s.empty()).unwrap_or(true);
                if sink_empty || self.dummy {
                    if self.standby.is_none() && self.pending.is_none() {
                        self.ended = true;
                        deck.want_play = false;
                    }
                } else if deck.end_since.is_none() {
                    deck.end_since = Some(now);
                }
            }
            let pos = deck.pos();
            deck.store.compact(pos);
        }
    }

    fn snapshot(&self) -> ProgState {
        let mut st = ProgState {
            dummy: self.dummy, ended: self.ended, generation: self.generation,
            volume: self.volume, speed: self.speed, crossfade_secs: self.crossfade_secs,
            ..Default::default()
        };
        if let Some(deck) = &self.active {
            st.pos = deck.pos();
            st.dur = deck.dur();
            st.buffered_end = deck.buffered_end();
            st.buffered = (st.buffered_end - st.pos).max(0.0);
            st.current_id = deck.req.id.clone();
            st.low = deck.req.low;
            st.error = deck.error();
            if st.error.is_empty() { st.error = self.notice_error.clone(); }
            st.first_sound_ms = deck.first_sound_ms;
            let (bt, bf) = { let g = deck.store.lock(); (g.bytes_total, g.bytes_fetched) };
            st.bytes_total = bt;
            st.bytes_fetched = bf;
            // playing = niat putar (ikon pause tetap), buffering = PCM kering
            st.playing = deck.want_play && !self.ended;
            st.buffering = deck.want_play && st.buffered <= 0.05
                && !deck.is_eof() && st.error.is_empty() && !self.ended;
        }
        if let Some(next) = self.pending.as_ref().or(self.standby.as_ref()) {
            st.next_id = next.req.id.clone();
            st.next_ready = next.ready();
        }
        st
    }
}

fn segment_at(pos: f64, segments: &[(f64, f64)]) -> Option<f64> {
    segments.iter().find(|(s, e)| pos >= *s + 0.05 && pos < *e - 0.05).map(|(_, e)| *e)
}
fn adjust_for_segments(sec: f64, segments: &[(f64, f64)]) -> f64 {
    let mut sec = sec;
    for (s, e) in segments {
        if sec >= *s && sec < *e { sec = *e + 0.01; }
    }
    sec
}

// -------------------------------------------------------------- ProgPlayer

/// Pemutar streaming progresif. Semua metode non-blocking (kirim perintah
/// ke thread engine); baca keadaan lewat snapshot() tiap frame UI.
pub struct ProgPlayer {
    tx: Sender<Cmd>,
    state: Arc<Mutex<ProgState>>,
}

impl ProgPlayer {
    pub fn new() -> ProgPlayer {
        let (tx, rx) = channel::<Cmd>();
        let state = Arc::new(Mutex::new(ProgState::default()));
        let st = state.clone();
        std::thread::spawn(move || run_engine(rx, st));
        ProgPlayer { tx, state }
    }
    fn send(&self, c: Cmd) { let _ = self.tx.send(c); }
    pub fn snapshot(&self) -> ProgState { self.state.lock().unwrap().clone() }

    /// Putar lagu baru sekarang (deck lama dibuang). Bunyi mulai setelah
    /// chunk awal terdecode, bukan setelah unduhan utuh.
    pub fn play(&self, req: ProgRequest) { self.send(Cmd::Play(req)); }
    pub fn play_stream(&self, port: u16, id: &str, title: &str, artist: &str, low: bool, dur_hint: f64) {
        self.play(ProgRequest::stream(port, id, title, artist, low, dur_hint));
    }
    pub fn pause(&self) { self.send(Cmd::Pause); }
    pub fn resume(&self) { self.send(Cmd::Resume); }
    pub fn seek(&self, sec: f64) { self.send(Cmd::Seek(sec)); }
    pub fn set_volume(&self, v: f32) { self.send(Cmd::Volume(v.clamp(0.0, 1.0))); }
    /// Kecepatan 0,5–2x WSOLA, pitch tetap.
    pub fn set_speed(&self, x: f32) { self.send(Cmd::Speed(x.clamp(0.5, 2.0))); }
    /// Durasi crossfade otomatis antar lagu: 0 (gapless), 3, 5, atau 8.
    pub fn set_crossfade_secs(&self, secs: f32) { self.send(Cmd::CrossfadeSecs(secs.clamp(0.0, 12.0))); }
    /// Segmen SponsorBlock lagu aktif [(mulai, selesai), ...] detik.
    pub fn set_segments(&self, segments: Vec<(f64, f64)>) { self.send(Cmd::Segments(segments)); }
    pub fn clear_segments(&self) { self.send(Cmd::Segments(Vec::new())); }
    /// Muat lagu berikutnya di deck cadangan (tanpa bunyi). Bila
    /// crossfade >0, mulai fade saat sisa lagu <= crossfade; bila 0,
    /// mulai persis saat lagu aktif habis (gapless). Generation naik
    /// dan current_id berganti saat peralihan terjadi.
    pub fn preload_next(&self, req: ProgRequest) { self.send(Cmd::Preload(req)); }
    /// Batalkan deck cadangan (antrean dibersihkan / repeat satu / tak ada berikutnya).
    pub fn cancel_preload(&self) { self.send(Cmd::CancelPreload); }
    /// Crossfade manual ke lagu ini sekarang (menunggu deck siap dulu,
    /// lagu lama tetap bunyi selama menunggu).
    pub fn crossfade_to(&self, req: ProgRequest, fade_secs: f32) {
        self.send(Cmd::CrossfadeTo(req, fade_secs.clamp(0.0, 12.0)));
    }
    /// Ganti kualitas lagu yang sama (req.id sama, url/low beda):
    /// deck baru dimuat dari posisi sekarang, ditukar mulus saat siap,
    /// posisi dipertahankan. Generation tidak naik.
    pub fn switch_quality(&self, req: ProgRequest) { self.send(Cmd::SwitchQuality(req)); }
    pub fn stop(&self) { self.send(Cmd::Stop); }
    /// EQ 5 band (dB -12..12) + normalisasi aman; berlaku langsung
    /// pada deck yang sedang bunyi tanpa restart sink.
    pub fn set_eq(&self, gains: [f32; 5], normalize: bool) {
        self.send(Cmd::Eq(gains, normalize));
    }
}

impl Default for ProgPlayer { fn default() -> Self { Self::new() } }

fn run_engine(rx: Receiver<Cmd>, state: Arc<Mutex<ProgState>>) {
    let stream = OutputStream::try_default().ok();
    let dummy = stream.is_none();
    let mut eng = Engine {
        stream, dummy, active: None, standby: None, pending: None,
        pending_fade: 0.0, pending_is_quality: false, fading_out: None, fade: None,
        volume: 1.0, speed: 1.0, speed_bits: Arc::new(std::sync::atomic::AtomicU32::new(1.0f32.to_bits())), crossfade_secs: 0.0, segments: Vec::new(), audio: AudioSettings::new(),
        generation: 0, ended: false, notice_error: String::new(), last_tick: Instant::now(),
    };
    loop {
        match rx.recv_timeout(Duration::from_millis(30)) {
            Ok(Cmd::Play(req)) => {
                if let Some(mut d) = eng.active.take() { d.kill(); }
                if let Some(mut d) = eng.fading_out.take() { d.kill(); }
                if let Some(mut d) = eng.pending.take() { d.kill(); }
                if let Some(mut d) = eng.standby.take() { d.kill(); }
                eng.fade = None;
                eng.ended = false;
                eng.notice_error.clear();
                eng.generation += 1;
                let start = adjust_for_segments(req.start_pos, &eng.segments);
                let mut req = req;
                req.start_pos = start;
                eng.active = Some(Deck::new(req, true));
            }
            Ok(Cmd::Pause) => {
                if let Some(d) = &mut eng.active {
                    d.want_play = false;
                    if let Some(s) = &d.sink { s.pause(); }
                }
                if let Some(d) = &mut eng.fading_out {
                    d.want_play = false;
                    if let Some(s) = &d.sink { s.pause(); }
                }
            }
            Ok(Cmd::Resume) => {
                if eng.ended {
                    eng.seek_active(0.0);
                }
                if let Some(d) = &mut eng.active {
                    d.want_play = true;
                    if let Some(s) = &d.sink { s.play(); }
                }
                if let Some(d) = &mut eng.fading_out {
                    d.want_play = true;
                    if let Some(s) = &d.sink { s.play(); }
                }
                eng.ended = false;
            }
            Ok(Cmd::Seek(sec)) => eng.seek_active(sec),
            Ok(Cmd::Volume(v)) => { eng.volume = v; eng.apply_levels(); }
            Ok(Cmd::Speed(x)) => { eng.speed = x; eng.speed_bits.store(x.to_bits(), Ordering::Relaxed); eng.apply_levels(); }
            Ok(Cmd::CrossfadeSecs(s)) => { eng.crossfade_secs = s; }
            Ok(Cmd::Segments(mut segs)) => {
                segs.retain(|(s, e)| e > s && *e > 0.0);
                segs.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap());
                eng.segments = segs;
            }
            Ok(Cmd::Preload(req)) => {
                if let Some(mut d) = eng.standby.take() { d.kill(); }
                eng.standby = Some(Deck::new(req, false));
            }
            Ok(Cmd::CancelPreload) => {
                if let Some(mut d) = eng.standby.take() { d.kill(); }
            }
            Ok(Cmd::CrossfadeTo(req, fade)) => {
                if eng.active.is_none() {
                    eng.generation += 1;
                    eng.active = Some(Deck::new(req, true));
                } else {
                    if let Some(mut d) = eng.pending.take() { d.kill(); }
                    eng.pending = Some(Deck::new(req, false));
                    eng.pending_fade = fade;
                    eng.pending_is_quality = false;
                }
            }
            Ok(Cmd::SwitchQuality(req)) => {
                let pos = eng.active.as_ref().map(|d| d.pos()).unwrap_or(0.0);
                if let Some(mut d) = eng.pending.take() { d.kill(); }
                let mut req = req;
                req.start_pos = pos;
                eng.pending = Some(Deck::new(req, false));
                eng.pending_fade = 0.15;
                eng.pending_is_quality = true;
            }
            Ok(Cmd::Eq(gains, normalize)) => eng.audio.set(gains, normalize),
            Ok(Cmd::Stop) => {
                if let Some(mut d) = eng.active.take() { d.kill(); }
                if let Some(mut d) = eng.standby.take() { d.kill(); }
                if let Some(mut d) = eng.pending.take() { d.kill(); }
                if let Some(mut d) = eng.fading_out.take() { d.kill(); }
                eng.fade = None;
                eng.ended = false;
            }
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
            Err(_) => break,
        }
        eng.tick();
        *state.lock().unwrap() = eng.snapshot();
    }
}

// ------------------------------------------------------------------- tes

#[cfg(test)]
mod wsola_tests {
    use super::*;
    fn sine_store(secs: f64, freq: f64) -> (Arc<PcmStore>, Arc<AtomicU64>) {
        let store = PcmStore::new(secs);
        let sr = 44100u32;
        let n = (secs * sr as f64) as usize;
        let mut pcm = Vec::with_capacity(n * 2);
        for i in 0..n {
            let v = (2.0 * std::f64::consts::PI * freq * i as f64 / sr as f64).sin() * 12000.0;
            pcm.push(v as i16); pcm.push(v as i16);
        }
        store.append_at(0, Some(0.0), pcm, 2, sr, 0.0);
        store.set_eof(0);
        (store, Arc::new(AtomicU64::new(0)))
    }
    #[test]
    fn wsola_speed2_half_duration_same_pitch() {
        let (store, cursor) = sine_store(2.0, 440.0);
        let bits = Arc::new(std::sync::atomic::AtomicU32::new(2.0f32.to_bits()));
        let mut src = WsolaSource::new(RingSource { store, cursor, chan_idx: 0,
            channels: 2, sample_rate: 44100 }, bits);
        let out: Vec<i16> = src.by_ref().take(44100 * 4).collect();
        let frames = out.len() / 2;
        assert!(frames > 38000 && frames < 52000, "frames={}", frames);
        // zero crossing kanal kiri per detik ~ 880 (440Hz)
        let mut zc = 0;
        for w in out.iter().step_by(2).collect::<Vec<_>>().windows(2) {
            if (*w[0] < 0) != (*w[1] < 0) { zc += 1; }
        }
        let per_sec = zc as f64 / (frames as f64 / 44100.0);
        assert!(per_sec > 700.0 && per_sec < 1100.0, "zc/s={}", per_sec);
    }
    #[test]
    fn wsola_no_gain_clipping() {
        let (store, cursor) = sine_store(2.0, 440.0);
        let bits = Arc::new(std::sync::atomic::AtomicU32::new(1.5f32.to_bits()));
        let mut src = WsolaSource::new(RingSource { store, cursor, chan_idx: 0,
            channels: 2, sample_rate: 44100 }, bits);
        let out: Vec<i16> = src.by_ref().take(44100 * 4).collect();
        let peak = out.iter().map(|x| x.unsigned_abs()).max().unwrap_or(0);
        assert!(peak <= 13000, "peak={}", peak);
    }
    #[test]
    fn wsola_speed_half_double_duration() {
        let (store, cursor) = sine_store(1.0, 440.0);
        let bits = Arc::new(std::sync::atomic::AtomicU32::new(0.5f32.to_bits()));
        let mut src = WsolaSource::new(RingSource { store, cursor, chan_idx: 0,
            channels: 2, sample_rate: 44100 }, bits);
        let out: Vec<i16> = src.by_ref().take(44100 * 6).collect();
        let frames = out.len() / 2;
        assert!(frames > 74000 && frames < 104000, "frames={}", frames);
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stream_url_persis_proxy_lama() {
        let r = ProgRequest::stream(38475, "abc123", "Judul Lagu", "Artis & Co", false, 200.0);
        match r.source {
            ProgSource::Http(u) => assert_eq!(u,
                "http://127.0.0.1:38475/api/stream/abc123?q=hi&t=Judul%20Lagu&a=Artis%20%26%20Co"),
            _ => panic!("bukan http"),
        }
    }

    #[test]
    fn estimate_offset_peta_segmen_dan_proporsi() {
        let segs = vec![(0.0, 709), (5.0, 82484), (10.0, 163216)];
        assert_eq!(estimate_offset(7.0, 487905, 30.0, 709, false, &segs), 82484);
        // jauh dari segmen dikenal: proporsi total/durasi - margin 192KB
        let est = estimate_offset(25.0, 4_000_000, 30.0, 709, false, &segs);
        let want = 709 + (25.0 / 30.0 * (4_000_000.0 - 709.0)) as u64 - 192 * 1024;
        assert_eq!(est, want);
        assert_eq!(estimate_offset(0.0, 1000, 30.0, 709, false, &[]), 0);
    }

    #[test]
    fn segmen_sponsorblock() {
        let segs = vec![(10.0, 25.0), (100.0, 110.0)];
        assert_eq!(segment_at(15.0, &segs), Some(25.0));
        assert_eq!(segment_at(30.0, &segs), None);
        assert!((adjust_for_segments(12.0, &segs) - 25.01).abs() < 1e-9);
        assert_eq!(adjust_for_segments(50.0, &segs), 50.0);
    }

    #[test]
    fn scan_moof_validasi_mfhd() {
        let mut p = Fmp4Parser::new(vec![0u8; 8], true, false);
        let mut data = vec![0xAAu8; 100];
        // moof palsu tanpa mfhd harus dilewati
        data.extend_from_slice(&[0, 0, 1, 0]);
        data.extend_from_slice(b"moof");
        data.extend_from_slice(&[0u8; 32]);
        // moof asli
        let real_at = data.len();
        data.extend_from_slice(&[0, 0, 0, 40]);
        data.extend_from_slice(b"moof");
        data.extend_from_slice(&[0, 0, 0, 16]);
        data.extend_from_slice(b"mfhd");
        data.extend_from_slice(&[0u8; 24]);
        p.buf = data;
        assert!(p.scan_to_moof());
        assert_eq!(p.buf_abs as usize, real_at);
        assert_eq!(&p.buf[4..8], b"moof");
    }
}
