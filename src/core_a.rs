//! AdiPlay bagian A (desktop core): EQ + normalisasi aman, romanisasi lirik,
//! podcast RSS, musik lokal, statistik Wrapped, dan perencana prefetch.
//! Semua logika di sini murni/dapat diuji tanpa UI dan tanpa jaringan,
//! kecuali pemindaian folder lokal (filesystem saja).

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};

// ------------------------------------------------------------------ EQ
pub const EQ_BANDS_HZ: [f32; 5] = [60.0, 230.0, 910.0, 3600.0, 14000.0];
pub const EQ_BAND_LABELS: [&str; 5] = ["60 Hz", "230 Hz", "910 Hz", "3,6 kHz", "14 kHz"];
pub const EQ_GAIN_LIMIT_DB: f32 = 12.0;
/// Ceiling limiter: tidak pernah melewati ini (aman dari clipping).
pub const LIMITER_CEILING: f32 = 0.89;
/// Target RMS normalisasi (~-15 dBFS RMS), konservatif untuk musik.
pub const NORMALIZE_TARGET_RMS: f32 = 0.18;

pub fn clamp_eq_gain(db: f32) -> f32 {
    if db.is_finite() { db.clamp(-EQ_GAIN_LIMIT_DB, EQ_GAIN_LIMIT_DB) } else { 0.0 }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EqPreset { pub name: &'static str, pub gains: [f32; 5] }
pub const EQ_PRESETS: &[EqPreset] = &[
    EqPreset { name: "Datar", gains: [0.0, 0.0, 0.0, 0.0, 0.0] },
    EqPreset { name: "Bass", gains: [6.0, 4.0, 0.0, -1.0, 0.0] },
    EqPreset { name: "Vokal", gains: [-2.0, 0.0, 3.0, 4.0, 1.0] },
    EqPreset { name: "Pop", gains: [3.0, 1.0, -1.0, 2.0, 4.0] },
    EqPreset { name: "Rock", gains: [5.0, 2.0, -2.0, 3.0, 5.0] },
    EqPreset { name: "Jazz", gains: [3.0, 2.0, 0.0, 2.0, 3.0] },
    EqPreset { name: "Klasik", gains: [2.0, 0.0, 0.0, 0.0, 2.0] },
    EqPreset { name: "Akustik", gains: [2.0, 1.0, 2.0, 3.0, 2.0] },
    EqPreset { name: "Podcast", gains: [-4.0, -1.0, 3.0, 5.0, 1.0] },
    EqPreset { name: "Malam", gains: [2.0, 1.0, 0.0, -2.0, -4.0] },
];
pub fn eq_preset(name: &str) -> Option<EqPreset> {
    EQ_PRESETS.iter().find(|p| p.name.eq_ignore_ascii_case(name)).copied()
}

/// Kompensasi preamp: setengah gain positif terbesar diturunkan agar
/// preset agresif tidak langsung clipping sebelum limiter.
pub fn eq_preamp_db(gains: &[f32; 5]) -> f32 {
    let peak = gains.iter().copied().fold(0.0f32, f32::max);
    -0.5 * peak.max(0.0)
}

#[derive(Clone, Copy, Default)]
struct Biquad { b0: f32, b1: f32, b2: f32, a1: f32, a2: f32,
    x1: f32, x2: f32, y1: f32, y2: f32 }
impl Biquad {
    fn peaking(sr: f32, freq: f32, gain_db: f32, q: f32) -> Biquad {
        if gain_db.abs() < 0.01 || sr <= 0.0 || freq >= sr * 0.49 {
            return Biquad { b0: 1.0, ..Default::default() };
        }
        let a = 10f32.powf(gain_db / 40.0);
        let w = 2.0 * std::f32::consts::PI * freq / sr;
        let alpha = w.sin() / (2.0 * q);
        let (cw, a0) = (w.cos(), 1.0 + alpha / a);
        Biquad {
            b0: (1.0 + alpha * a) / a0, b1: -2.0 * cw / a0, b2: (1.0 - alpha * a) / a0,
            a1: -2.0 * cw / a0, a2: (1.0 - alpha / a) / a0,
            ..Default::default()
        }
    }
    fn process(&mut self, x: f32) -> f32 {
        let y = self.b0 * x + self.b1 * self.x1 + self.b2 * self.x2
            - self.a1 * self.y1 - self.a2 * self.y2;
        self.x2 = self.x1; self.x1 = x;
        self.y2 = self.y1; self.y1 = y;
        if y.is_finite() { y } else { 0.0 }
    }
}

/// Prosesor audio stereo: 5-band peaking EQ -> normalisasi RMS lambat ->
/// soft limiter. Default aman: gains datar, normalisasi menyala dengan
/// boost maksimum +4 dB dan ceiling 0,89.
pub struct AudioProcessor {
    sr: f32,
    bands: [[Biquad; 5]; 2],
    gains: [f32; 5],
    pub normalize: bool,
    preamp: f32,
    rms_sq: f32,
    norm_gain: f32,
    frames_seen: u64,
}
impl AudioProcessor {
    pub fn new(sample_rate: u32, gains: [f32; 5], normalize: bool) -> AudioProcessor {
        let mut p = AudioProcessor {
            sr: sample_rate.max(8000) as f32,
            bands: [[Biquad::default(); 5]; 2],
            gains: [0.0; 5], normalize, preamp: 1.0,
            rms_sq: NORMALIZE_TARGET_RMS * NORMALIZE_TARGET_RMS,
            norm_gain: 1.0, frames_seen: 0,
        };
        p.set_gains(gains);
        p
    }
    pub fn set_gains(&mut self, gains: [f32; 5]) {
        self.gains = gains.map(clamp_eq_gain);
        for ch in 0..2 {
            for (i, g) in self.gains.iter().enumerate() {
                let old = self.bands[ch][i];
                let mut b = Biquad::peaking(self.sr, EQ_BANDS_HZ[i], *g, 1.0);
                // pertahankan state agar ganti preset tidak bunyi "klik"
                b.x1 = old.x1; b.x2 = old.x2; b.y1 = old.y1; b.y2 = old.y2;
                self.bands[ch][i] = b;
            }
        }
        self.preamp = 10f32.powf(eq_preamp_db(&self.gains) / 20.0);
    }
    pub fn gains(&self) -> [f32; 5] { self.gains }
    pub fn norm_gain_db(&self) -> f32 { 20.0 * self.norm_gain.max(1e-6).log10() }

    pub fn process_frame(&mut self, frame: [f32; 2]) -> [f32; 2] {
        let mut out = [0.0f32; 2];
        for ch in 0..2 {
            let mut x = frame[ch].clamp(-1.5, 1.5) * self.preamp;
            for b in self.bands[ch].iter_mut() { x = b.process(x); }
            out[ch] = x;
        }
        // normalisasi: ukur RMS sebelum gain, gerak sangat lambat
        // (konstanta ~1,5 dtk) supaya tidak pumping antar ketukan.
        let inst = (out[0] * out[0] + out[1] * out[1]) * 0.5;
        let alpha = 1.0 / (self.sr * 1.5);
        self.rms_sq += alpha * (inst - self.rms_sq);
        self.frames_seen += 1;
        if self.normalize && self.frames_seen > (self.sr * 0.25) as u64 {
            let rms = self.rms_sq.sqrt();
            if rms > 0.004 {
                // turun maks -8 dB, naik maks +4 dB: default aman
                let target = (NORMALIZE_TARGET_RMS / rms).clamp(0.40, 1.58);
                let step = 1.0 / (self.sr * 0.8);
                self.norm_gain += step * (target - self.norm_gain);
            }
        } else if !self.normalize {
            self.norm_gain += (1.0 - self.norm_gain) / (self.sr * 0.2);
        }
        for ch in 0..2 {
            out[ch] = soft_limit(out[ch] * self.norm_gain);
        }
        out
    }
    pub fn process_i16(&mut self, frame: [i16; 2]) -> [i16; 2] {
        let f = [frame[0] as f32 / 32768.0, frame[1] as f32 / 32768.0];
        let o = self.process_frame(f);
        [(o[0] * 32767.0).round().clamp(-32768.0, 32767.0) as i16,
         (o[1] * 32767.0).round().clamp(-32768.0, 32767.0) as i16]
    }
}

/// Soft-knee limiter: linear sampai 0,7 lalu melengkung ke ceiling.
pub fn soft_limit(x: f32) -> f32 {
    if !x.is_finite() { return 0.0; }
    let a = x.abs();
    if a <= 0.7 { return x; }
    let over = a - 0.7;
    let y = 0.7 + (LIMITER_CEILING - 0.7) * (over / (over + (LIMITER_CEILING - 0.7)));
    y.copysign(x).clamp(-LIMITER_CEILING, LIMITER_CEILING)
}

// ---------------------------------------------------------- romanisasi
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RomanizeStatus { Latin, Converted, Partial }

pub fn romanize(text: &str) -> (String, RomanizeStatus) {
    let mut out = String::with_capacity(text.len() * 2);
    let mut converted = false;
    let mut partial = false;
    let chars: Vec<char> = text.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        // kana gabungan (kya, sha, cha, nya, ...)
        if i + 1 < chars.len() {
            if let Some(s) = kana_pair(c, chars[i + 1]) {
                out.push_str(s); converted = true; i += 2; continue;
            }
        }
        if c == 'っ' || c == 'ッ' {
            // sokuon: gandakan konsonan berikutnya
            if let Some(n) = chars.get(i + 1).and_then(|n| kana_single(*n)) {
                if let Some(first) = n.chars().next() {
                    if !"aiueo".contains(first) { out.push(first); }
                }
            }
            converted = true; i += 1; continue;
        }
        if c == 'ー' {
            if let Some(last) = out.chars().last() {
                if "aiueo".contains(last) { out.push(last); }
            }
            converted = true; i += 1; continue;
        }
        if let Some(s) = kana_single(c) { out.push_str(s); converted = true; i += 1; continue; }
        if ('\u{AC00}'..='\u{D7A3}').contains(&c) {
            out.push_str(&hangul_romanize(c)); converted = true; i += 1; continue;
        }
        if let Some(s) = cyrillic(c).or_else(|| greek(c)).or_else(|| arabic(c))
            .or_else(|| hebrew(c)).or_else(|| armenian(c)).or_else(|| georgian(c)) {
            out.push_str(s); converted = true; i += 1; continue;
        }
        if let Some(s) = latin_fold(c) { out.push_str(s); i += 1; continue; }
        if is_cjk(c) { partial = true; out.push(c); i += 1; continue; }
        out.push(c); i += 1;
    }
    let status = if partial { RomanizeStatus::Partial }
        else if converted { RomanizeStatus::Converted } else { RomanizeStatus::Latin };
    (out, status)
}
fn is_cjk(c: char) -> bool {
    ('\u{4E00}'..='\u{9FFF}').contains(&c) || ('\u{3400}'..='\u{4DBF}').contains(&c)
}
pub fn needs_romanization(text: &str) -> bool {
    text.chars().any(|c| !c.is_ascii() && !matches!(c, '’' | '‘' | '“' | '”' | '—' | '–' | '…')
        && latin_fold(c).is_none())
}
fn latin_fold(c: char) -> Option<&'static str> {
    Some(match c {
        'à'|'á'|'â'|'ã'|'ä'|'å'|'ā'|'ă'|'ą'|'ǎ' => "a",
        'À'|'Á'|'Â'|'Ã'|'Ä'|'Å'|'Ā'|'Ă'|'Ą'|'Ǎ' => "A",
        'è'|'é'|'ê'|'ë'|'ē'|'ĕ'|'ė'|'ę'|'ě' => "e",
        'È'|'É'|'Ê'|'Ë'|'Ē'|'Ĕ'|'Ė'|'Ę'|'Ě' => "E",
        'ì'|'í'|'î'|'ï'|'ĩ'|'ī'|'ĭ'|'į'|'ı' => "i",
        'Ì'|'Í'|'Î'|'Ï'|'Ĩ'|'Ī'|'Ĭ'|'Į'|'İ' => "I",
        'ò'|'ó'|'ô'|'õ'|'ö'|'ø'|'ō'|'ŏ'|'ő'|'ǒ' => "o",
        'Ò'|'Ó'|'Ô'|'Õ'|'Ö'|'Ø'|'Ō'|'Ŏ'|'Ő'|'Ǒ' => "O",
        'ù'|'ú'|'û'|'ü'|'ũ'|'ū'|'ŭ'|'ů'|'ű'|'ų'|'ǔ' => "u",
        'Ù'|'Ú'|'Û'|'Ü'|'Ũ'|'Ū'|'Ŭ'|'Ů'|'Ű'|'Ų'|'Ǔ' => "U",
        'ý'|'ÿ'|'ỳ' => "y", 'Ý' => "Y",
        'ñ'|'ń'|'ň' => "n", 'Ñ'|'Ń'|'Ň' => "N",
        'ç'|'ć'|'č'|'ĉ'|'ċ' => "c", 'Ç'|'Ć'|'Č'|'Ĉ'|'Ċ' => "C",
        'ş'|'ś'|'š'|'ŝ'|'ș' => "s", 'Ş'|'Ś'|'Š'|'Ŝ'|'Ș' => "S",
        'ğ'|'ĝ'|'ġ'|'ģ' => "g", 'Ğ'|'Ĝ'|'Ġ'|'Ģ' => "G",
        'ţ'|'ť'|'ț' => "t", 'Ţ'|'Ť'|'Ț' => "T",
        'ř'|'ŕ' => "r", 'Ř'|'Ŕ' => "R",
        'ľ'|'ĺ'|'ļ'|'ł' => "l", 'Ľ'|'Ĺ'|'Ļ'|'Ł' => "L",
        'ž'|'ź'|'ż' => "z", 'Ž'|'Ź'|'Ż' => "Z",
        'ð'|'ď'|'đ' => "d", 'Ð'|'Ď'|'Đ' => "D",
        'þ' => "th", 'Þ' => "Th", 'ß' => "ss",
        'æ' => "ae", 'Æ' => "Ae", 'œ' => "oe", 'Œ' => "Oe",
        _ => return None,
    })
}
fn hangul_romanize(c: char) -> String {
    const CHO: [&str; 19] = ["g","kk","n","d","tt","r","m","b","pp","s","ss","","j","jj","ch","k","t","p","h"];
    const JUNG: [&str; 21] = ["a","ae","ya","yae","eo","e","yeo","ye","o","wa","wae","oe","yo","u","wo","we","wi","yu","eu","ui","i"];
    const JONG: [&str; 28] = ["","k","k","ks","n","nj","nh","t","l","lk","lm","lb","ls","lt","lp","lh","m","p","ps","t","t","ng","t","t","k","t","p","t"];
    let n = c as u32 - 0xAC00;
    let cho = (n / (21 * 28)) as usize;
    let jung = ((n % (21 * 28)) / 28) as usize;
    let jong = (n % 28) as usize;
    format!("{}{}{}", CHO[cho], JUNG[jung], JONG[jong])
}
fn cyrillic(c: char) -> Option<&'static str> {
    Some(match c.to_lowercase().next().unwrap_or(c) {
        'а' => "a", 'б' => "b", 'в' => "v", 'г' => "g", 'д' => "d", 'е' => "e",
        'ё' => "yo", 'ж' => "zh", 'з' => "z", 'и' => "i", 'й' => "y", 'к' => "k",
        'л' => "l", 'м' => "m", 'н' => "n", 'о' => "o", 'п' => "p", 'р' => "r",
        'с' => "s", 'т' => "t", 'у' => "u", 'ф' => "f", 'х' => "kh", 'ц' => "ts",
        'ч' => "ch", 'ш' => "sh", 'щ' => "shch", 'ъ' => "", 'ы' => "y", 'ь' => "",
        'э' => "e", 'ю' => "yu", 'я' => "ya", 'є' => "ye", 'і' => "i", 'ї' => "yi",
        'ґ' => "g", 'ў' => "w", 'џ' => "dzh", 'ђ' => "dj", 'ћ' => "c", 'љ' => "lj",
        'њ' => "nj", 'ќ' => "kj", 'ѓ' => "gj", 'ѕ' => "dz", 'ј' => "j",
        _ => return None,
    })
}
fn greek(c: char) -> Option<&'static str> {
    Some(match c.to_lowercase().next().unwrap_or(c) {
        'α' => "a", 'β' => "v", 'γ' => "g", 'δ' => "d", 'ε' => "e", 'ζ' => "z",
        'η' => "i", 'θ' => "th", 'ι' => "i", 'κ' => "k", 'λ' => "l", 'μ' => "m",
        'ν' => "n", 'ξ' => "x", 'ο' => "o", 'π' => "p", 'ρ' => "r", 'σ'|'ς' => "s",
        'τ' => "t", 'υ' => "y", 'φ' => "f", 'χ' => "ch", 'ψ' => "ps", 'ω' => "o",
        'ά' => "a", 'έ' => "e", 'ή' => "i", 'ί' => "i", 'ό' => "o", 'ύ' => "y", 'ώ' => "o",
        _ => return None,
    })
}
fn arabic(c: char) -> Option<&'static str> {
    Some(match c {
        'ا'|'أ'|'إ'|'آ'|'ٱ' => "a", 'ب' => "b", 'ت' => "t", 'ث' => "th", 'ج' => "j",
        'ح' => "h", 'خ' => "kh", 'د' => "d", 'ذ' => "dh", 'ر' => "r", 'ز' => "z",
        'س' => "s", 'ش' => "sh", 'ص' => "s", 'ض' => "d", 'ط' => "t", 'ظ' => "z",
        'ع' => "'", 'غ' => "gh", 'ف' => "f", 'ق' => "q", 'ك' => "k", 'ل' => "l",
        'م' => "m", 'ن' => "n", 'ه' => "h", 'و' => "w", 'ي'|'ى' => "y", 'ة' => "a",
        'ء'|'ؤ'|'ئ' => "'", 'َ' => "a", 'ِ' => "i", 'ُ' => "u", 'ْ'|'ّ' => "",
        'ً' => "an", 'ٍ' => "in", 'ٌ' => "un", 'ٰ' => "a", 'ـ' => "",
        'پ' => "p", 'چ' => "ch", 'گ' => "g", 'ڤ' => "v",
        _ => return None,
    })
}
fn hebrew(c: char) -> Option<&'static str> {
    Some(match c {
        'א' => "", 'ב' => "v", 'ג' => "g", 'ד' => "d", 'ה' => "h", 'ו' => "v",
        'ז' => "z", 'ח' => "ch", 'ט' => "t", 'י' => "y", 'כ'|'ך' => "kh", 'ל' => "l",
        'מ'|'ם' => "m", 'נ'|'ן' => "n", 'ס' => "s", 'ע' => "", 'פ'|'ף' => "f",
        'צ'|'ץ' => "ts", 'ק' => "k", 'ר' => "r", 'ש' => "sh", 'ת' => "t",
        _ => return None,
    })
}
fn armenian(c: char) -> Option<&'static str> {
    Some(match c.to_lowercase().next().unwrap_or(c) {
        'ա' => "a", 'բ' => "b", 'գ' => "g", 'դ' => "d", 'ե' => "ye", 'զ' => "z",
        'է' => "e", 'ը' => "y", 'թ' => "t", 'ժ' => "zh", 'ի' => "i", 'լ' => "l",
        'խ' => "kh", 'ծ' => "ts", 'կ' => "k", 'հ' => "h", 'ձ' => "dz", 'ղ' => "gh",
        'ճ' => "ch", 'մ' => "m", 'յ' => "y", 'ն' => "n", 'շ' => "sh", 'ո' => "vo",
        'չ' => "ch", 'պ' => "p", 'ջ' => "j", 'ռ' => "r", 'ս' => "s", 'վ' => "v",
        'տ' => "t", 'ր' => "r", 'ց' => "ts", 'ւ' => "v", 'փ' => "p", 'ք' => "k",
        'օ' => "o", 'ֆ' => "f", 'և' => "yev",
        _ => return None,
    })
}
fn georgian(c: char) -> Option<&'static str> {
    Some(match c {
        'ა' => "a", 'ბ' => "b", 'გ' => "g", 'დ' => "d", 'ე' => "e", 'ვ' => "v",
        'ზ' => "z", 'თ' => "t", 'ი' => "i", 'კ' => "k", 'ლ' => "l", 'მ' => "m",
        'ნ' => "n", 'ო' => "o", 'პ' => "p", 'ჟ' => "zh", 'რ' => "r", 'ს' => "s",
        'ტ' => "t", 'უ' => "u", 'ფ' => "p", 'ქ' => "k", 'ღ' => "gh", 'ყ' => "q",
        'შ' => "sh", 'ჩ' => "ch", 'ც' => "ts", 'ძ' => "dz", 'წ' => "ts", 'ჭ' => "ch",
        'ხ' => "kh", 'ჯ' => "j", 'ჰ' => "h",
        _ => return None,
    })
}
fn kana_single(c: char) -> Option<&'static str> {
    Some(match c {
        'あ'|'ア' => "a", 'い'|'イ' => "i", 'う'|'ウ' => "u", 'え'|'エ' => "e", 'お'|'オ' => "o",
        'か'|'カ' => "ka", 'き'|'キ' => "ki", 'く'|'ク' => "ku", 'け'|'ケ' => "ke", 'こ'|'コ' => "ko",
        'が'|'ガ' => "ga", 'ぎ'|'ギ' => "gi", 'ぐ'|'グ' => "gu", 'げ'|'ゲ' => "ge", 'ご'|'ゴ' => "go",
        'さ'|'サ' => "sa", 'し'|'シ' => "shi", 'す'|'ス' => "su", 'せ'|'セ' => "se", 'そ'|'ソ' => "so",
        'ざ'|'ザ' => "za", 'じ'|'ジ' => "ji", 'ず'|'ズ' => "zu", 'ぜ'|'ゼ' => "ze", 'ぞ'|'ゾ' => "zo",
        'た'|'タ' => "ta", 'ち'|'チ' => "chi", 'つ'|'ツ' => "tsu", 'て'|'テ' => "te", 'と'|'ト' => "to",
        'だ'|'ダ' => "da", 'ぢ'|'ヂ' => "ji", 'づ'|'ヅ' => "zu", 'で'|'デ' => "de", 'ど'|'ド' => "do",
        'な'|'ナ' => "na", 'に'|'ニ' => "ni", 'ぬ'|'ヌ' => "nu", 'ね'|'ネ' => "ne", 'の'|'ノ' => "no",
        'は'|'ハ' => "ha", 'ひ'|'ヒ' => "hi", 'ふ'|'フ' => "fu", 'へ'|'ヘ' => "he", 'ほ'|'ホ' => "ho",
        'ば'|'バ' => "ba", 'び'|'ビ' => "bi", 'ぶ'|'ブ' => "bu", 'べ'|'ベ' => "be", 'ぼ'|'ボ' => "bo",
        'ぱ'|'パ' => "pa", 'ぴ'|'ピ' => "pi", 'ぷ'|'プ' => "pu", 'ぺ'|'ペ' => "pe", 'ぽ'|'ポ' => "po",
        'ま'|'マ' => "ma", 'み'|'ミ' => "mi", 'む'|'ム' => "mu", 'め'|'メ' => "me", 'も'|'モ' => "mo",
        'や'|'ヤ' => "ya", 'ゆ'|'ユ' => "yu", 'よ'|'ヨ' => "yo",
        'ら'|'ラ' => "ra", 'り'|'リ' => "ri", 'る'|'ル' => "ru", 'れ'|'レ' => "re", 'ろ'|'ロ' => "ro",
        'わ'|'ワ' => "wa", 'を'|'ヲ' => "wo", 'ん'|'ン' => "n",
        'ぁ'|'ァ' => "a", 'ぃ'|'ィ' => "i", 'ぅ'|'ゥ' => "u", 'ぇ'|'ェ' => "e", 'ぉ'|'ォ' => "o",
        'ゃ'|'ャ' => "ya", 'ゅ'|'ュ' => "yu", 'ょ'|'ョ' => "yo", 'ゎ'|'ヮ' => "wa",
        _ => return None,
    })
}
fn kana_pair(a: char, b: char) -> Option<&'static str> {
    Some(match (a, b) {
        ('き','ゃ')|('キ','ャ') => "kya", ('き','ゅ')|('キ','ュ') => "kyu", ('き','ょ')|('キ','ョ') => "kyo",
        ('ぎ','ゃ')|('ギ','ャ') => "gya", ('ぎ','ゅ')|('ギ','ュ') => "gyu", ('ぎ','ょ')|('ギ','ョ') => "gyo",
        ('し','ゃ')|('シ','ャ') => "sha", ('し','ゅ')|('シ','ュ') => "shu", ('し','ょ')|('シ','ョ') => "sho",
        ('じ','ゃ')|('ジ','ャ') => "ja", ('じ','ゅ')|('ジ','ュ') => "ju", ('じ','ょ')|('ジ','ョ') => "jo",
        ('ち','ゃ')|('チ','ャ') => "cha", ('ち','ゅ')|('チ','ュ') => "chu", ('ち','ょ')|('チ','ョ') => "cho",
        ('に','ゃ')|('ニ','ャ') => "nya", ('に','ゅ')|('ニ','ュ') => "nyu", ('に','ょ')|('ニ','ョ') => "nyo",
        ('ひ','ゃ')|('ヒ','ャ') => "hya", ('ひ','ゅ')|('ヒ','ュ') => "hyu", ('ひ','ょ')|('ヒ','ョ') => "hyo",
        ('び','ゃ')|('ビ','ャ') => "bya", ('び','ゅ')|('ビ','ュ') => "byu", ('び','ょ')|('ビ','ョ') => "byo",
        ('ぴ','ゃ')|('ピ','ャ') => "pya", ('ぴ','ゅ')|('ピ','ュ') => "pyu", ('ぴ','ょ')|('ピ','ョ') => "pyo",
        ('み','ゃ')|('ミ','ャ') => "mya", ('み','ゅ')|('ミ','ュ') => "myu", ('み','ょ')|('ミ','ョ') => "myo",
        ('り','ゃ')|('リ','ャ') => "rya", ('り','ゅ')|('リ','ュ') => "ryu", ('り','ょ')|('リ','ョ') => "ryo",
        ('ふ','ぁ')|('フ','ァ') => "fa", ('ふ','ぃ')|('フ','ィ') => "fi",
        ('ふ','ぇ')|('フ','ェ') => "fe", ('ふ','ぉ')|('フ','ォ') => "fo",
        ('う','ぃ')|('ウ','ィ') => "wi", ('う','ぇ')|('ウ','ェ') => "we",
        ('て','ぃ')|('テ','ィ') => "ti", ('で','ぃ')|('デ','ィ') => "di",
        ('と','ぅ')|('ト','ゥ') => "tu", ('ど','ぅ')|('ド','ゥ') => "du",
        _ => return None,
    })
}

// ------------------------------------------------------------- podcast
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PodcastEpisode {
    pub title: String, pub audio_url: String, pub published: String,
    pub duration_secs: f64, pub description: String, pub guid: String,
}
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PodcastFeed {
    pub title: String, pub description: String, pub image: String,
    pub episodes: Vec<PodcastEpisode>,
}
fn xml_unescape(s: &str) -> String {
    let mut out = s.replace("<![CDATA[", "").replace("]]>", "");
    for (a, b) in [("&lt;", "<"), ("&gt;", ">"), ("&quot;", "\""),
        ("&apos;", "'"), ("&#39;", "'"), ("&nbsp;", " ")] {
        out = out.replace(a, b);
    }
    // entitas numerik desimal/hex sederhana
    loop {
        let Some(start) = out.find("&#") else { break };
        let Some(end_rel) = out[start..].find(';') else { break };
        let end = start + end_rel;
        let body = &out[start + 2..end];
        let code = if let Some(hex) = body.strip_prefix('x').or_else(|| body.strip_prefix('X')) {
            u32::from_str_radix(hex, 16).ok()
        } else { body.parse::<u32>().ok() };
        let rep = code.and_then(char::from_u32).map(|c| c.to_string()).unwrap_or_default();
        out.replace_range(start..=end, &rep);
    }
    out.replace("&amp;", "&").trim().to_string()
}
fn tag_text<'a>(xml: &'a str, tag: &str) -> Option<String> {
    let open = format!("<{}", tag);
    let start = xml.find(&open)?;
    let gt = xml[start..].find('>')? + start;
    if xml[start..=gt].ends_with("/>") { return None; }
    let close = format!("</{}>", tag);
    let end = xml[gt..].find(&close)? + gt;
    Some(xml_unescape(&xml[gt + 1..end]))
}
fn attr_value(tag_xml: &str, attr: &str) -> Option<String> {
    for q in ['"', '\''] {
        let pat = format!("{}={}", attr, q);
        if let Some(s) = tag_xml.find(&pat) {
            let rest = &tag_xml[s + pat.len()..];
            if let Some(e) = rest.find(q) {
                return Some(xml_unescape(&rest[..e]));
            }
        }
    }
    None
}
fn strip_html(s: &str) -> String {
    let mut out = String::new();
    let mut in_tag = false;
    for c in s.chars() {
        match c { '<' => in_tag = true, '>' => in_tag = false,
            _ if !in_tag => out.push(c), _ => {} }
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}
pub fn parse_duration_secs(s: &str) -> f64 {
    let t = s.trim();
    if let Ok(n) = t.parse::<f64>() { return n.max(0.0); }
    let parts: Vec<f64> = t.split(':').filter_map(|p| p.trim().parse().ok()).collect();
    match parts.len() {
        2 => parts[0] * 60.0 + parts[1],
        3 => parts[0] * 3600.0 + parts[1] * 60.0 + parts[2],
        _ => 0.0,
    }
}
/// Parser RSS 2.0 + iTunes (cukup untuk feed podcast umum) dan Atom dasar.
pub fn parse_podcast_rss(xml: &str) -> Result<PodcastFeed, String> {
    if xml.trim().is_empty() { return Err("Feed kosong".into()); }
    let channel_end = xml.find("<item").unwrap_or(xml.len());
    let head = &xml[..channel_end];
    let title = tag_text(head, "title").unwrap_or_default();
    if title.is_empty() && !xml.contains("<item") && !xml.contains("<entry") {
        return Err("Bukan feed RSS podcast yang dikenali".into());
    }
    let description = strip_html(&tag_text(head, "description")
        .or_else(|| tag_text(head, "itunes:summary")).unwrap_or_default());
    let mut image = String::new();
    if let Some(pos) = head.find("<itunes:image") {
        if let Some(gt) = head[pos..].find('>') {
            image = attr_value(&head[pos..pos + gt], "href").unwrap_or_default();
        }
    }
    if image.is_empty() {
        if let Some(img_block) = head.split("<image>").nth(1) {
            image = tag_text(img_block, "url").unwrap_or_default();
        }
    }
    let mut episodes = Vec::new();
    for item in xml.split("<item").skip(1) {
        let block = item.split("</item>").next().unwrap_or("");
        let mut audio_url = String::new();
        if let Some(pos) = block.find("<enclosure") {
            if let Some(gt) = block[pos..].find('>') {
                audio_url = attr_value(&block[pos..pos + gt], "url").unwrap_or_default();
            }
        }
        if audio_url.is_empty() {
            if let Some(pos) = block.find("<media:content") {
                if let Some(gt) = block[pos..].find('>') {
                    audio_url = attr_value(&block[pos..pos + gt], "url").unwrap_or_default();
                }
            }
        }
        if audio_url.is_empty() { continue; }
        episodes.push(PodcastEpisode {
            title: tag_text(block, "title").unwrap_or_else(|| "Episode tanpa judul".into()),
            audio_url,
            published: tag_text(block, "pubDate").unwrap_or_default(),
            duration_secs: tag_text(block, "itunes:duration")
                .map(|d| parse_duration_secs(&d)).unwrap_or(0.0),
            description: strip_html(&tag_text(block, "description")
                .or_else(|| tag_text(block, "itunes:summary")).unwrap_or_default()),
            guid: tag_text(block, "guid").unwrap_or_default(),
        });
        if episodes.len() >= 200 { break; }
    }
    if episodes.is_empty() {
        return Err("Feed tidak punya episode audio (enclosure)".into());
    }
    Ok(PodcastFeed { title, description, image, episodes })
}
pub fn fnv1a_hex(s: &str) -> String {
    let mut h: u64 = 0xcbf29ce484222325;
    for b in s.bytes() { h ^= b as u64; h = h.wrapping_mul(0x100000001b3); }
    format!("{:016x}", h)
}

// ---------------------------------------------------------- musik lokal
pub const LOCAL_AUDIO_EXTS: &[&str] = &["mp3", "m4a", "aac", "flac", "wav", "ogg"];
#[derive(Clone, Debug, PartialEq)]
pub struct LocalTrack {
    pub path: String, pub title: String, pub artist: String, pub album: String,
}
impl LocalTrack {
    pub fn id(&self) -> String { format!("localfile:{}", fnv1a_hex(&self.path)) }
}
pub fn is_local_audio(path: &Path) -> bool {
    path.extension().and_then(|e| e.to_str())
        .map(|e| LOCAL_AUDIO_EXTS.contains(&e.to_ascii_lowercase().as_str()))
        .unwrap_or(false)
}
/// "01 - Artis - Judul" / "Artis - Judul" / "Judul" dari nama file;
/// album = nama folder induk.
pub fn local_track_from_path(path: &Path) -> LocalTrack {
    let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("Tanpa judul");
    let mut name = stem.trim().to_string();
    // buang nomor trek di depan: "01.", "01 -", "1 "
    let trimmed = name.trim_start_matches(|c: char| c.is_ascii_digit());
    if trimmed.len() < name.len() {
        let rest = trimmed.trim_start_matches(['.', '-', '_', ' ']);
        if !rest.is_empty() && rest.len() > 2 { name = rest.to_string(); }
    }
    let (artist, title) = match name.split_once(" - ") {
        Some((a, t)) if !a.trim().is_empty() && !t.trim().is_empty() =>
            (a.trim().replace('_', " "), t.trim().replace('_', " ")),
        _ => ("Musik lokal".to_string(), name.replace('_', " ")),
    };
    let album = path.parent().and_then(|p| p.file_name())
        .and_then(|s| s.to_str()).unwrap_or("").to_string();
    LocalTrack { path: path.to_string_lossy().to_string(), title, artist, album }
}
/// Pindai folder rekursif (kedalaman maks 8, maks 5000 file), urut artis/judul.
pub fn scan_local_music(root: &Path) -> Vec<LocalTrack> {
    let mut out = Vec::new();
    let mut stack: Vec<(PathBuf, usize)> = vec![(root.to_path_buf(), 0)];
    while let Some((dir, depth)) = stack.pop() {
        if out.len() >= 5000 { break; }
        if dir.is_file() {
            if is_local_audio(&dir) { out.push(local_track_from_path(&dir)); }
            continue;
        }
        let Ok(rd) = std::fs::read_dir(&dir) else { continue };
        for entry in rd.flatten() {
            let p = entry.path();
            if p.is_dir() {
                let name = p.file_name().and_then(|s| s.to_str()).unwrap_or("");
                if depth < 8 && !name.starts_with('.') { stack.push((p, depth + 1)); }
            } else if is_local_audio(&p) {
                out.push(local_track_from_path(&p));
                if out.len() >= 5000 { break; }
            }
        }
    }
    out.sort_by(|a, b| a.artist.to_lowercase().cmp(&b.artist.to_lowercase())
        .then(a.title.to_lowercase().cmp(&b.title.to_lowercase())));
    out.dedup_by(|a, b| a.path == b.path);
    out
}
pub fn default_music_dirs() -> Vec<PathBuf> {
    let mut out = Vec::new();
    if let Ok(home) = std::env::var("USERPROFILE").or_else(|_| std::env::var("HOME")) {
        out.push(PathBuf::from(&home).join("Music"));
        out.push(PathBuf::from(&home).join("Musik"));
    }
    out.retain(|p| p.is_dir());
    out
}

// -------------------------------------------------------------- Wrapped
#[derive(Clone, Debug, Default)]
pub struct ListenEvent {
    pub ts: u64, pub id: String, pub title: String, pub artist: String, pub secs: f64,
}
#[derive(Clone, Debug, Default)]
pub struct Wrapped {
    pub total_secs: f64, pub total_plays: usize, pub unique_songs: usize,
    pub unique_artists: usize, pub active_days: usize, pub streak_days: usize,
    pub avg_minutes_per_active_day: f64, pub peak_hour: Option<usize>,
    pub hour_secs: [f64; 24], pub weekday_secs: [f64; 7], // Senin..Minggu
    pub top_songs: Vec<(String, String, String, usize, f64)>, // id,title,artist,plays,secs
    pub top_artists: Vec<(String, usize, f64)>,
    pub repeat_rate: f64, pub discoveries: usize,
    pub longest_session_secs: f64, pub first_ts: u64, pub last_ts: u64,
}
/// `period_days`: None = semua waktu. `tz_offset_secs`: offset zona lokal
/// dari UTC (WIB = 25200) agar jam/hari sesuai jam dinding pengguna.
pub fn compute_wrapped(events: &[ListenEvent], now_ts: u64,
                       period_days: Option<u64>, tz_offset_secs: i64) -> Wrapped {
    let cutoff = period_days.map(|d| now_ts.saturating_sub(d * 86400)).unwrap_or(0);
    let mut ev: Vec<&ListenEvent> = events.iter()
        .filter(|e| e.ts >= cutoff && e.secs > 0.0).collect();
    ev.sort_by_key(|e| e.ts);
    let mut w = Wrapped::default();
    if ev.is_empty() { return w; }
    w.first_ts = ev.first().unwrap().ts;
    w.last_ts = ev.last().unwrap().ts;
    let mut songs: HashMap<&str, (String, String, usize, f64)> = HashMap::new();
    let mut artists: HashMap<String, (usize, f64)> = HashMap::new();
    let mut days: HashSet<i64> = HashSet::new();
    let first_seen: HashMap<&str, u64> = {
        let mut m: HashMap<&str, u64> = HashMap::new();
        for e in events { m.entry(e.id.as_str()).and_modify(|t| *t = (*t).min(e.ts)).or_insert(e.ts); }
        m
    };
    let mut session_secs = 0.0f64;
    let mut prev_end: u64 = 0;
    for e in &ev {
        w.total_secs += e.secs;
        w.total_plays += 1;
        let s = songs.entry(e.id.as_str()).or_insert_with(||
            (e.title.clone(), e.artist.clone(), 0, 0.0));
        s.2 += 1; s.3 += e.secs;
        let artist = e.artist.split(',').next().unwrap_or(&e.artist).trim().to_string();
        let a = artists.entry(artist).or_default();
        a.0 += 1; a.1 += e.secs;
        let local = e.ts as i64 + tz_offset_secs;
        let day = local.div_euclid(86400);
        days.insert(day);
        let hour = (local.rem_euclid(86400) / 3600) as usize;
        w.hour_secs[hour] += e.secs;
        // epoch 1970-01-01 = Kamis; Senin=0
        let weekday = (day + 3).rem_euclid(7) as usize;
        w.weekday_secs[weekday] += e.secs;
        if first_seen.get(e.id.as_str()).copied().unwrap_or(0) >= cutoff && cutoff > 0 {
            // dihitung per lagu unik di bawah
        }
        // sesi: jeda < 30 menit dari akhir lagu sebelumnya = sesi sama
        if prev_end > 0 && e.ts.saturating_sub(prev_end) < 1800 {
            session_secs += e.secs;
        } else { session_secs = e.secs; }
        w.longest_session_secs = w.longest_session_secs.max(session_secs);
        prev_end = e.ts + e.secs as u64;
    }
    w.unique_songs = songs.len();
    w.unique_artists = artists.len();
    w.active_days = days.len();
    w.avg_minutes_per_active_day = if w.active_days > 0 {
        w.total_secs / 60.0 / w.active_days as f64
    } else { 0.0 };
    w.peak_hour = w.hour_secs.iter().enumerate()
        .max_by(|a, b| a.1.partial_cmp(b.1).unwrap_or(std::cmp::Ordering::Equal))
        .filter(|(_, s)| **s > 0.0).map(|(h, _)| h);
    let mut top: Vec<(String, String, String, usize, f64)> = songs.into_iter()
        .map(|(id, (t, a, p, s))| (id.to_string(), t, a, p, s)).collect();
    top.sort_by(|a, b| b.4.partial_cmp(&a.4).unwrap_or(std::cmp::Ordering::Equal)
        .then(b.3.cmp(&a.3)));
    w.discoveries = top.iter()
        .filter(|(id, ..)| first_seen.get(id.as_str()).copied().unwrap_or(0) >= cutoff)
        .count();
    top.truncate(20);
    w.top_songs = top;
    let mut ta: Vec<(String, usize, f64)> = artists.into_iter()
        .map(|(n, (p, s))| (n, p, s)).collect();
    ta.sort_by(|a, b| b.2.partial_cmp(&a.2).unwrap_or(std::cmp::Ordering::Equal));
    ta.truncate(10);
    w.top_artists = ta;
    w.repeat_rate = if w.total_plays > 0 {
        1.0 - (w.unique_songs as f64 / w.total_plays as f64)
    } else { 0.0 };
    // streak: hari beruntun berakhir hari ini / kemarin (lokal)
    let today = (now_ts as i64 + tz_offset_secs).div_euclid(86400);
    let mut streak = 0usize;
    let mut d = if days.contains(&today) { today } else { today - 1 };
    while days.contains(&d) { streak += 1; d -= 1; }
    w.streak_days = streak;
    w
}

// ------------------------------------------------------------- prefetch
#[derive(Clone, Debug)]
pub struct PrefetchCandidate { pub id: String, pub priority: i32, pub reason: &'static str }
/// Gabung kandidat dari banyak sumber: dedupe, buang yang sedang diputar /
/// sudah hangat / lokal-podcast, urut prioritas, batasi jumlah.
/// Hemat data: hanya prioritas >= 90 (antrean berikutnya + hover).
pub fn plan_prefetch(candidates: Vec<PrefetchCandidate>, current_id: &str,
                     warm: &HashSet<String>, data_saver: bool, limit: usize)
                     -> Vec<PrefetchCandidate> {
    let mut best: BTreeMap<String, PrefetchCandidate> = BTreeMap::new();
    for c in candidates {
        if c.id.is_empty() || c.id == current_id || warm.contains(&c.id) { continue; }
        if c.id.starts_with("localfile:") || c.id.starts_with("pod:") { continue; }
        if data_saver && c.priority < 90 { continue; }
        match best.get(&c.id) {
            Some(old) if old.priority >= c.priority => {}
            _ => { best.insert(c.id.clone(), c); }
        }
    }
    let mut out: Vec<PrefetchCandidate> = best.into_values().collect();
    out.sort_by(|a, b| b.priority.cmp(&a.priority).then(a.id.cmp(&b.id)));
    out.truncate(limit);
    out
}
#[derive(Clone, Debug, Default)]
pub struct LatencyStats { pub count: usize, pub last_ms: u64, pub median_ms: u64, pub p95_ms: u64 }
pub fn latency_stats(samples_ms: &[u64]) -> LatencyStats {
    if samples_ms.is_empty() { return LatencyStats::default(); }
    let mut s: Vec<u64> = samples_ms.to_vec();
    s.sort_unstable();
    let median = s[s.len() / 2];
    let p95 = s[((s.len() as f64 * 0.95).ceil() as usize).saturating_sub(1).min(s.len() - 1)];
    LatencyStats { count: s.len(), last_ms: *samples_ms.last().unwrap(),
        median_ms: median, p95_ms: p95 }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn sine_rms(freq: f32, gains: [f32; 5], normalize: bool, secs: f32, amp: f32) -> (f32, f32) {
        let sr = 48000u32;
        let mut p = AudioProcessor::new(sr, gains, normalize);
        let n = (sr as f32 * secs) as usize;
        let (mut sum, mut peak) = (0.0f64, 0.0f32);
        for i in 0..n {
            let x = amp * (2.0 * std::f32::consts::PI * freq * i as f32 / sr as f32).sin();
            let o = p.process_frame([x, x]);
            if i > n / 2 { sum += (o[0] as f64).powi(2); peak = peak.max(o[0].abs()); }
        }
        (((sum / (n / 2) as f64).sqrt()) as f32, peak)
    }
    #[test]
    fn eq_flat_is_transparent_and_limiter_safe() {
        let (rms, peak) = sine_rms(440.0, [0.0; 5], false, 1.0, 0.5);
        assert!((rms - 0.3535).abs() < 0.01, "rms={}", rms);
        assert!(peak <= LIMITER_CEILING);
        let (_, peak) = sine_rms(60.0, [12.0; 5], true, 1.0, 1.0);
        assert!(peak <= LIMITER_CEILING + 1e-6, "peak={}", peak);
    }
    #[test]
    fn eq_bass_boosts_low_and_presets_valid() {
        let (flat, _) = sine_rms(60.0, [0.0; 5], false, 1.0, 0.25);
        let (bass, _) = sine_rms(60.0, eq_preset("Bass").unwrap().gains, false, 1.0, 0.25);
        assert!(bass > flat * 1.15, "flat={} bass={}", flat, bass);
        for p in EQ_PRESETS {
            assert!(p.gains.iter().all(|g| g.abs() <= EQ_GAIN_LIMIT_DB));
        }
        assert_eq!(clamp_eq_gain(99.0), 12.0);
        assert_eq!(clamp_eq_gain(f32::NAN), 0.0);
    }
    #[test]
    fn normalize_tames_loud_and_lifts_quiet_within_safe_bounds() {
        let (loud, peak) = sine_rms(440.0, [0.0; 5], true, 4.0, 0.95);
        assert!(loud < 0.30 && peak <= LIMITER_CEILING, "loud={} peak={}", loud, peak);
        let (quiet, _) = sine_rms(440.0, [0.0; 5], true, 4.0, 0.05);
        assert!(quiet > 0.045, "quiet={}", quiet); // terangkat, maks +4 dB
        assert!(quiet < 0.09, "quiet={}", quiet);
    }
    #[test]
    fn romanize_scripts() {
        assert_eq!(romanize("사랑해").0, "saranghae");
        assert_eq!(romanize("こんにちは").0, "konnichiha");
        assert_eq!(romanize("ありがとう").0, "arigatou");
        assert_eq!(romanize("きょう").0, "kyou");
        assert_eq!(romanize("Привет").0.to_lowercase(), "privet");
        assert_eq!(romanize("αγάπη").0, "agapi");
        assert_eq!(romanize("Café").0, "Cafe");
        assert_eq!(romanize("Halo dunia").1, RomanizeStatus::Latin);
        assert_eq!(romanize("愛してる").1, RomanizeStatus::Partial);
        assert!(needs_romanization("사랑"));
        assert!(!needs_romanization("Halo"));
    }
    #[test]
    fn podcast_rss_parse() {
        let xml = r#"<?xml version="1.0"?><rss xmlns:itunes="http://www.itunes.com/dtds/podcast-1.0.dtd"><channel>
        <title>Podcast &amp; Kopi</title><description><![CDATA[Ngobrol <b>santai</b>]]></description>
        <itunes:image href="https://x/img.jpg"/>
        <item><title>Ep 1</title><pubDate>Mon, 01 Dec 2026</pubDate>
        <enclosure url="https://x/ep1.mp3" type="audio/mpeg"/>
        <itunes:duration>1:02:03</itunes:duration><guid>g1</guid></item>
        <item><title>Tanpa audio</title></item>
        <item><title>Ep 2</title><enclosure url='https://x/ep2.m4a'/>
        <itunes:duration>1830</itunes:duration></item>
        </channel></rss>"#;
        let f = parse_podcast_rss(xml).unwrap();
        assert_eq!(f.title, "Podcast & Kopi");
        assert_eq!(f.image, "https://x/img.jpg");
        assert_eq!(f.episodes.len(), 2);
        assert_eq!(f.episodes[0].duration_secs, 3723.0);
        assert_eq!(f.episodes[1].duration_secs, 1830.0);
        assert!(parse_podcast_rss("<html></html>").is_err());
        assert!(parse_podcast_rss("").is_err());
    }
    #[test]
    fn local_scan_and_names() {
        let dir = std::env::temp_dir().join(format!("adiplay-a-test-{}", std::process::id()));
        let sub = dir.join("Album X");
        std::fs::create_dir_all(&sub).unwrap();
        std::fs::write(sub.join("01 - Diana Sastra - Kembang.mp3"), b"x").unwrap();
        std::fs::write(dir.join("Lagu Polos.flac"), b"x").unwrap();
        std::fs::write(dir.join("catatan.txt"), b"x").unwrap();
        let tracks = scan_local_music(&dir);
        assert_eq!(tracks.len(), 2);
        assert!(tracks.iter().any(|t| t.artist == "Diana Sastra" && t.title == "Kembang"
            && t.album == "Album X"));
        assert!(tracks.iter().any(|t| t.title == "Lagu Polos"));
        std::fs::remove_dir_all(&dir).ok();
    }
    #[test]
    fn wrapped_compute() {
        let day = 86400u64;
        let now = day * 20000 + 12 * 3600; // tengah hari UTC
        let ev = vec![
            ListenEvent { ts: now - 2 * day, id: "a".into(), title: "A".into(), artist: "X, Y".into(), secs: 600.0 },
            ListenEvent { ts: now - day, id: "a".into(), title: "A".into(), artist: "X, Y".into(), secs: 600.0 },
            ListenEvent { ts: now - 3600, id: "b".into(), title: "B".into(), artist: "Z".into(), secs: 300.0 },
            ListenEvent { ts: now - 40 * day, id: "c".into(), title: "C".into(), artist: "Z".into(), secs: 900.0 },
        ];
        let w = compute_wrapped(&ev, now, Some(30), 0);
        assert_eq!(w.total_plays, 3);
        assert_eq!(w.unique_songs, 2);
        assert_eq!(w.active_days, 3);
        assert_eq!(w.streak_days, 3);
        assert_eq!(w.top_songs[0].1, "A");
        assert_eq!(w.discoveries, 2);
        assert!(w.repeat_rate > 0.3);
        let all = compute_wrapped(&ev, now, None, 7 * 3600);
        assert_eq!(all.total_plays, 4);
        assert!(compute_wrapped(&[], now, None, 0).total_plays == 0);
    }
    #[test]
    fn prefetch_plan_and_latency() {
        let warm: HashSet<String> = ["warm1".to_string()].into_iter().collect();
        let plan = plan_prefetch(vec![
            PrefetchCandidate { id: "cur".into(), priority: 100, reason: "queue" },
            PrefetchCandidate { id: "warm1".into(), priority: 100, reason: "queue" },
            PrefetchCandidate { id: "next".into(), priority: 95, reason: "queue" },
            PrefetchCandidate { id: "next".into(), priority: 50, reason: "home" },
            PrefetchCandidate { id: "home1".into(), priority: 40, reason: "home" },
            PrefetchCandidate { id: "localfile:abc".into(), priority: 99, reason: "local" },
        ], "cur", &warm, false, 10);
        assert_eq!(plan.len(), 2);
        assert_eq!(plan[0].id, "next");
        let saver = plan_prefetch(vec![
            PrefetchCandidate { id: "next".into(), priority: 95, reason: "queue" },
            PrefetchCandidate { id: "home1".into(), priority: 40, reason: "home" },
        ], "cur", &HashSet::new(), true, 10);
        assert_eq!(saver.len(), 1);
        let st = latency_stats(&[100, 200, 300, 400, 1000]);
        assert_eq!(st.median_ms, 300);
        assert_eq!(st.last_ms, 1000);
        assert!(st.p95_ms >= 400);
    }
}
