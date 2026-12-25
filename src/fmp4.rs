// Ekstrak frame AAC dari fMP4/DASH (itag 140/139 YouTube) menjadi ADTS.
// symphonia isomp4 tidak bisa membaca fragmented MP4 (moof) -> SeekError,
// jadi frame dikeluarkan sendiri lalu didecode decoder AAC symphonia.

fn u32b(b: &[u8], o: usize) -> u32 {
    u32::from_be_bytes([b[o], b[o + 1], b[o + 2], b[o + 3]])
}
fn u64b(b: &[u8], o: usize) -> u64 {
    u64::from_be_bytes([b[o], b[o + 1], b[o + 2], b[o + 3], b[o + 4], b[o + 5], b[o + 6], b[o + 7]])
}

struct BoxRef<'a> {
    ty: &'a [u8; 4],
    start: usize, // awal header
    body: usize,  // awal isi
    end: usize,
}
fn boxes(b: &[u8], mut start: usize, end: usize) -> Vec<BoxRef<'_>> {
    let mut out = Vec::new();
    while start + 8 <= end && start + 8 <= b.len() {
        let size32 = u32b(b, start) as usize;
        let ty: &[u8; 4] = b[start + 4..start + 8].try_into().unwrap();
        let (size, hdr) = if size32 == 1 {
            if start + 16 > b.len() { break; }
            (u64b(b, start + 8) as usize, 16)
        } else if size32 == 0 {
            (end - start, 8)
        } else { (size32, 8) };
        if size < hdr || start + size > b.len() + 8 { break; }
        let box_end = (start + size).min(b.len()).min(end.max(start + hdr));
        out.push(BoxRef { ty, start, body: start + hdr, end: box_end });
        if size == 0 { break; }
        start += size;
    }
    out
}
fn find<'a>(b: &'a [u8], start: usize, end: usize, path: &[&[u8; 4]]) -> Option<BoxRef<'a>> {
    let mut cur = (start, end);
    let mut found = None;
    for want in path {
        found = Some(boxes(b, cur.0, cur.1).into_iter().find(|x| x.ty == *want)?);
        cur = (found.as_ref().unwrap().body, found.as_ref().unwrap().end);
    }
    found
}

/// Konfigurasi AAC dari esds: (profile, sampling_index, channel_config)
fn aac_config(b: &[u8]) -> (u8, u8, u8) {
    // cari box esds di mana pun (di dalam stsd/mp4a)
    let mut i = 0;
    while i + 8 < b.len() {
        if &b[i + 4..i + 8] == b"esds" {
            let body = i + 8;
            // lewati version/flags 4 byte, lalu descriptor
            let mut p = body + 4;
            let end = (i + u32b(b, i) as usize).min(b.len());
            while p + 2 < end {
                let tag = b[p];
                // panjang descriptor varint 7-bit
                let mut len = 0usize;
                let mut q = p + 1;
                loop {
                    if q >= end { break; }
                    let byte = b[q];
                    q += 1;
                    len = (len << 7) | (byte & 0x7f) as usize;
                    if byte & 0x80 == 0 { break; }
                }
                if tag == 0x05 && len >= 2 && q + 2 <= end {
                    let v = ((b[q] as u16) << 8) | b[q + 1] as u16;
                    let object = (v >> 11) as u8;
                    let sidx = ((v >> 7) & 0xf) as u8;
                    let chan = ((v >> 3) & 0xf) as u8;
                    return (object.saturating_sub(1), sidx, chan);
                }
                if tag == 0x03 {
                    // ES_Descriptor: ES_ID(2) + flags(1) [+ opsional] lalu sub-descriptor
                    p = q + 3;
                    continue;
                }
                if tag == 0x04 {
                    // DecoderConfigDescriptor: 13 byte tetap lalu sub-descriptor
                    p = q + 13;
                    continue;
                }
                p = q + len;
            }
            break;
        }
        i += 1;
    }
    (1, 4, 2) // AAC LC, 44100, stereo
}

fn adts_header(profile: u8, sidx: u8, chan: u8, frame_len: usize) -> [u8; 7] {
    let full = frame_len + 7;
    [
        0xff,
        0xf1,
        ((profile & 3) << 6) | ((sidx & 0xf) << 2) | ((chan >> 2) & 1),
        ((chan & 3) << 6) | ((full >> 11) & 3) as u8,
        ((full >> 3) & 0xff) as u8,
        (((full & 7) << 5) | 0x1f) as u8,
        0xfc,
    ]
}

/// Ubah fMP4 -> ADTS. None bila bukan fMP4 / tidak ada frame.
pub fn fmp4_to_adts(b: &[u8]) -> Option<Vec<u8>> {
    let top = boxes(b, 0, b.len());
    if !top.iter().any(|x| x.ty == b"moof") { return None; }
    let (profile, sidx, chan) = aac_config(b);
    // default sample size dari trex
    let mut trex_size = 0u32;
    if let Some(trex) = find(b, 0, b.len(), &[b"moov", b"mvex", b"trex"]) {
        if trex.body + 24 <= trex.end {
            trex_size = u32b(b, trex.body + 20);
        }
    }
    let mut out = Vec::with_capacity(b.len() + b.len() / 16);
    let mut frames = 0usize;
    for moof in top.iter().filter(|x| x.ty == b"moof") {
        for traf in boxes(b, moof.body, moof.end).into_iter().filter(|x| x.ty == b"traf") {
            let mut base_offset: i64 = moof.start as i64;
            let mut default_size = trex_size;
            let mut data_offset: i64 = 0;
            let mut sample_sizes: Vec<u32> = Vec::new();
            for bx in boxes(b, traf.body, traf.end) {
                match bx.ty {
                    b"tfhd" => {
                        let flags = u32b(b, bx.body) & 0xffffff;
                        let mut p = bx.body + 4 + 4; // ver/flags + track_id
                        if flags & 0x000001 != 0 { // base-data-offset
                            base_offset = u64b(b, p) as i64; p += 8;
                        }
                        if flags & 0x000002 != 0 { p += 4; } // sample-description-index
                        if flags & 0x000008 != 0 { p += 4; } // default-sample-duration
                        if flags & 0x000010 != 0 { // default-sample-size
                            default_size = u32b(b, p); p += 4;
                        }
                        if flags & 0x000020 != 0 { p += 4; } // default-sample-flags
                        if flags & 0x020000 != 0 { base_offset = moof.start as i64; }
                        let _ = p;
                    }
                    b"trun" => {
                        let flags = u32b(b, bx.body) & 0xffffff;
                        let count = u32b(b, bx.body + 4) as usize;
                        let mut p = bx.body + 8;
                        if flags & 0x000001 != 0 { // data-offset
                            data_offset = u32b(b, p) as i32 as i64; p += 4;
                        }
                        if flags & 0x000004 != 0 { p += 4; } // first-sample-flags
                        sample_sizes.clear();
                        for _ in 0..count {
                            if flags & 0x000100 != 0 { p += 4; } // duration
                            let mut sz = default_size;
                            if flags & 0x000200 != 0 { sz = u32b(b, p); p += 4; }
                            if flags & 0x000400 != 0 { p += 4; } // flags
                            if flags & 0x000800 != 0 { p += 4; } // cto
                            sample_sizes.push(sz);
                        }
                    }
                    _ => {}
                }
            }
            let mut pos = (base_offset + data_offset) as usize;
            for sz in sample_sizes {
                let sz = sz as usize;
                if sz == 0 || pos + sz > b.len() { return if frames > 0 { Some(out) } else { None }; }
                out.extend_from_slice(&adts_header(profile, sidx, chan, sz));
                out.extend_from_slice(&b[pos..pos + sz]);
                pos += sz;
                frames += 1;
            }
        }
    }
    if frames == 0 { None } else { Some(out) }
}
