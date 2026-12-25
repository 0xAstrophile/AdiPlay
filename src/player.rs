// Audio native rodio+symphonia. File hasil proxy diunduh ke cache lalu
// didecode; seek/jeda/volume lewat Sink. Tanpa perangkat audio (sandbox)
// jatuh ke jam dinding agar UI tetap jujur bergerak, ditandai dummy=true.
use rodio::decoder::Mp4Type;
use rodio::{Decoder, OutputStream, Sink, Source};
fn make_decoder(bytes: Vec<u8>) -> Result<Decoder<Cursor<Vec<u8>>>, String> {
    // fMP4/DASH YouTube: ekstrak AAC -> ADTS (symphonia isomp4 SeekError di moof)
    if let Some(adts) = crate::fmp4::fmp4_to_adts(&bytes) {
        return Decoder::new_aac(Cursor::new(adts)).map_err(|e| e.to_string());
    }
    match Decoder::new_mp4(Cursor::new(bytes.clone()), Mp4Type::M4a) {
        Ok(d) => Ok(d),
        Err(_) => Decoder::new(Cursor::new(bytes)).map_err(|e| e.to_string()),
    }
}

/// Decode satu batch ADTS (hasil ekstrak segmen fMP4) ke PCM i16.
/// Dipakai progressive.rs per segmen moof+mdat agar lagu bisa bunyi
/// sebelum unduhan utuh selesai.
pub(crate) fn decode_adts_pcm(adts: Vec<u8>) -> Result<(Vec<i16>, u16, u32), String> {
    let dec = Decoder::new_aac(Cursor::new(adts)).map_err(|e| e.to_string())?;
    let (ch, sr) = (dec.channels(), dec.sample_rate());
    let samples: Vec<i16> = dec.collect();
    if samples.is_empty() { return Err("tidak ada sampel audio".into()); }
    Ok((samples, ch, sr))
}

/// Decode penuh ke PCM i16: seek pasti, durasi pasti. ~40MB utk lagu 4 menit.
pub fn decode_pcm(bytes: Vec<u8>) -> Result<(Vec<i16>, u16, u32, f64), String> {
    let dec = make_decoder(bytes)?;
    let (ch, sr) = (dec.channels(), dec.sample_rate());
    let samples: Vec<i16> = dec.collect();
    if samples.is_empty() { return Err("tidak ada sampel audio".into()); }
    let dur = samples.len() as f64 / (sr as f64 * ch as f64);
    Ok((samples, ch, sr, dur))
}
use std::io::Cursor;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub enum Cmd {
    Play { bytes: Vec<u8>, dur_hint: f64, volume: f32 },
    Pause,
    Resume,
    Seek(f64),
    Volume(f32),
    Stop,
}

#[derive(Clone, Default)]
pub struct PlayState {
    pub pos: f64,
    pub dur: f64,
    pub playing: bool,
    pub ended: bool,
    pub dummy: bool,
    pub error: String,
}

pub struct Player {
    pub tx: Sender<Cmd>,
    pub state: Arc<Mutex<PlayState>>,
}

impl Player {
    pub fn new() -> Player {
        let (tx, rx) = channel::<Cmd>();
        let state = Arc::new(Mutex::new(PlayState::default()));
        let st = state.clone();
        std::thread::spawn(move || run(rx, st));
        Player { tx, state }
    }
    pub fn send(&self, c: Cmd) { let _ = self.tx.send(c); }
    pub fn snapshot(&self) -> PlayState { self.state.lock().unwrap().clone() }
}

fn run(rx: Receiver<Cmd>, state: Arc<Mutex<PlayState>>) {
    let stream = OutputStream::try_default().ok();
    let dummy = stream.is_none();
    {
        let mut s = state.lock().unwrap();
        s.dummy = dummy;
        if dummy { s.error = "perangkat audio tidak ada".into(); }
    }
    let mut sink: Option<Sink> = None;
    let mut clock_start: Option<Instant> = None;
    let mut clock_base = 0f64;
    let mut dur = 0f64;
    let mut playing = false;
    let mut has_track = false;
    let mut ended_sent = false;

    loop {
        match rx.recv_timeout(Duration::from_millis(100)) {
            Ok(Cmd::Play { bytes, dur_hint, volume }) => {
                ended_sent = false;
                has_track = true;
                match decode_pcm(bytes) {
                    Ok((samples, ch, sr, d)) => {
                        dur = if d > 1.0 { d } else { dur_hint };
                        if let Some((_, handle)) = &stream {
                            match Sink::try_new(handle) {
                                Ok(s) => {
                                    s.set_volume(volume);
                                    s.append(rodio::buffer::SamplesBuffer::new(ch, sr, samples));
                                    s.play();
                                    sink = Some(s);
                                    playing = true;
                                }
                                Err(e) => {
                                    let mut st = state.lock().unwrap();
                                    st.error = format!("sink gagal: {}", e);
                                }
                            }
                        } else {
                            playing = true; // dummy clock (sandbox tanpa audio)
                        }
                    }
                    Err(e) => {
                        dur = dur_hint;
                        let mut st = state.lock().unwrap();
                        st.error = format!("decode gagal: {}", e);
                        playing = false;
                    }
                }
                clock_base = 0.0;
                clock_start = Some(Instant::now());
            }
            Ok(Cmd::Pause) => {
                if let Some(s) = &sink { s.pause(); }
                if playing {
                    if let Some(t) = clock_start { clock_base += t.elapsed().as_secs_f64(); }
                    clock_start = None;
                }
                playing = false;
            }
            Ok(Cmd::Resume) => {
                if let Some(s) = &sink { s.play(); }
                if has_track && !playing {
                    clock_start = Some(Instant::now());
                    playing = true;
                }
            }
            Ok(Cmd::Seek(sec)) => {
                let sec = sec.clamp(0.0, if dur > 0.0 { dur } else { sec });
                if let Some(s) = &sink {
                    let _ = s.try_seek(Duration::from_secs_f64(sec));
                }
                clock_base = sec;
                if playing { clock_start = Some(Instant::now()); }
                ended_sent = false;
            }
            Ok(Cmd::Volume(v)) => {
                if let Some(s) = &sink { s.set_volume(v); }
            }
            Ok(Cmd::Stop) => {
                if let Some(s) = &sink { s.stop(); }
                sink = None;
                has_track = false;
                playing = false;
                clock_base = 0.0;
                clock_start = None;
                dur = 0.0;
            }
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
            Err(_) => break,
        }
        // perbarui state
        let pos = if let Some(s) = &sink {
            let p = s.get_pos().as_secs_f64();
            if p > 0.0 || !playing { p } else { clock_base + clock_start.map(|t| t.elapsed().as_secs_f64()).unwrap_or(0.0) }
        } else {
            clock_base + if playing { clock_start.map(|t| t.elapsed().as_secs_f64()).unwrap_or(0.0) } else { 0.0 }
        };
        let sink_done = sink.as_ref().map(|s| s.empty()).unwrap_or(false);
        let clock_done = dur > 0.0 && pos >= dur - 0.05;
        let mut st = state.lock().unwrap();
        st.pos = if dur > 0.0 { pos.min(dur) } else { pos };
        st.dur = dur;
        st.playing = playing && has_track;
        if has_track && playing && (sink_done || (dummy && clock_done)) && !ended_sent {
            // sink kosong sesaat setelah append bisa false-positive; syarat pos>1
            if pos > 1.0 || clock_done {
                st.ended = true;
                ended_sent = true;
                playing = false;
                st.playing = false;
            }
        } else if !ended_sent {
            st.ended = false;
        }
    }
}

/// Tes decode tanpa perangkat: kembalikan (durasi, jumlah sampel, sample_rate, kanal).
pub fn decode_probe(bytes: Vec<u8>) -> Result<(f64, u64, u32, u16), String> {
    let (samples, ch, sr, dur) = decode_pcm(bytes)?;
    Ok((dur, samples.len() as u64, sr, ch))
}
