//! Box writers shared by the progressive and fragmented muxers: `ftyp`, `mvhd`, `trak`, `stbl`, `udta`.

use super::{BoxBuf, Brand, Chapter, Edit, Handler, Result, WTrack, pack_language, rescale, too_many_samples, write_chpl};

pub(super) const MATRIX: [i32; 9] = [0x10000, 0, 0, 0, 0x10000, 0, 0, 0, 0x4000_0000];

pub(super) fn write_ftyp(b: &mut BoxBuf, brand: Brand, compatible_brands: &[[u8; 4]]) {
    let m = b.start(b"ftyp");
    let base: &[[u8; 4]] = match brand {
        Brand::Mp4 => {
            b.bytes(b"isom");
            b.u32(0x200);
            &[*b"isom", *b"iso2", *b"avc1", *b"mp41", *b"mp42"]
        }
        Brand::Mov => {
            b.bytes(b"qt  ");
            b.u32(0x200);
            &[*b"qt  "]
        }
    };
    for c in base {
        b.bytes(c);
    }
    for c in compatible_brands {
        if !base.contains(c) {
            b.bytes(c);
        }
    }
    b.end(m);
}

pub(super) fn movie_duration(tracks: &[WTrack], movie_ts: u32) -> u64 {
    tracks.iter().map(|t| presentation_duration(t, movie_ts)).max().unwrap_or(0)
}

pub(super) fn effective_edits(t: &WTrack, movie_ts: u32) -> Vec<Edit> {
    if !t.cfg.edits.is_empty() {
        return t.cfg.edits.clone();
    }
    if let Some(start) = t.cfg.media_start {
        // presentation runs from `start` to the end of the last sample in composition order (with
        // B-frame reordering that is past the end of the decode timeline)
        let rest = t.t.comp_end.max(t.t.media_duration).saturating_sub(start.max(0) as u64);
        return vec![Edit { segment_duration: rescale(rest, t.cfg.timescale, movie_ts), media_time: start, media_rate: 0x10000 }];
    }
    Vec::new()
}

pub(super) fn presentation_duration(t: &WTrack, movie_ts: u32) -> u64 {
    let e = effective_edits(t, movie_ts);
    if e.is_empty() { rescale(t.t.media_duration, t.cfg.timescale, movie_ts) } else { e.iter().map(|e| e.segment_duration).sum() }
}

/// Whether a header box needs version 1, whose times and duration have 64 bits.
fn needs_v1(created: u64, duration: u64) -> bool {
    created.max(duration) > u32::MAX as u64
}

/// The creation and modification times that start `mvhd`, `tkhd` and `mdhd`, both `created`.
fn write_times(b: &mut BoxBuf, v1: bool, created: u64) {
    for _ in 0..2 {
        if v1 {
            b.u64(created);
        } else {
            b.u32(created as u32);
        }
    }
}

pub(super) fn write_mvhd(b: &mut BoxBuf, timescale: u32, created: u64, duration: u64, next_id: u32) {
    let v1 = needs_v1(created, duration);
    let m = b.start_full(b"mvhd", v1 as u8, 0);
    write_times(b, v1, created);
    if v1 {
        b.u32(timescale);
        b.u64(duration);
    } else {
        b.u32(timescale);
        b.u32(duration as u32);
    }
    b.u32(0x10000);
    b.u16(0x100);
    b.zeros(10);
    for v in MATRIX {
        b.i32(v);
    }
    b.zeros(24);
    b.u32(next_id);
    b.end(m);
}

/// QTFF "Base media information header" with a text media information atom (a matrix): the media
/// header of a QuickTime text track (chapters, and timed text in a MOV file).
fn write_gmhd_text(b: &mut BoxBuf) {
    let g = b.start(b"gmhd");
    let m = b.start_full(b"gmin", 0, 0);
    b.u16(0x40);
    b.u16(0x8000);
    b.u16(0x8000);
    b.u16(0x8000);
    b.i16(0);
    b.u16(0);
    b.end(m);
    let tx = b.start(b"text");
    for v in MATRIX {
        b.i32(v);
    }
    b.end(tx);
    b.end(g);
}

pub(super) fn write_trak(b: &mut BoxBuf, t: &WTrack, movie_ts: u32, created: u64, qt: bool, shift: u64, force_co64: bool) -> Result<()> {
    let trak = b.start(b"trak");
    let dur = presentation_duration(t, movie_ts);
    let v1 = needs_v1(created, dur);
    // a chapter track is in the movie but disabled: players list it as chapters, never show it.
    // Any other track follows its `enabled` (a disabled subtitle track is selectable, not shown).
    let tkhd_flags = if t.handler == Handler::Text || !t.enabled { 2 } else { 3 };
    let m = b.start_full(b"tkhd", v1 as u8, tkhd_flags);
    write_times(b, v1, created);
    if v1 {
        b.u32(t.id);
        b.u32(0);
        b.u64(dur);
    } else {
        b.u32(t.id);
        b.u32(0);
        b.u32(dur as u32);
    }
    b.zeros(8);
    b.i16(0);
    b.u16(0);
    b.i16(if t.handler == Handler::Audio { 0x100 } else { 0 });
    b.u16(0);
    for v in MATRIX {
        b.i32(v);
    }
    let (w, h) = match &t.cfg.entry.video {
        Some(v) => {
            let w = match v.pixel_aspect {
                Some((hs, vs)) if hs > 0 && vs > 0 => (v.width as u64 * hs as u64 / vs as u64) as u32,
                _ => v.width as u32,
            };
            (w, v.height as u32)
        }
        None => (0, 0),
    };
    b.u32(w << 16);
    b.u32(h << 16);
    b.end(m);
    let edits = effective_edits(t, movie_ts);
    if !edits.is_empty() {
        let e = b.start(b"edts");
        let v1 = edits.iter().any(|e| e.segment_duration > u32::MAX as u64 || e.media_time > i32::MAX as i64 || e.media_time < i32::MIN as i64);
        let l = b.start_full(b"elst", v1 as u8, 0);
        b.u32(edits.len() as u32);
        for ed in &edits {
            if v1 {
                b.u64(ed.segment_duration);
                b.i64(ed.media_time);
            } else {
                b.u32(ed.segment_duration as u32);
                b.i32(ed.media_time as i32);
            }
            b.i32(ed.media_rate);
        }
        b.end(l);
        b.end(e);
    }
    if t.tmcd_ref.is_some() || t.chap_ref.is_some() {
        let r = b.start(b"tref");
        for (kind, id) in [(b"tmcd", t.tmcd_ref), (b"chap", t.chap_ref)] {
            if let Some(id) = id {
                let m = b.start(kind);
                b.u32(id);
                b.end(m);
            }
        }
        b.end(r);
    }
    let mdia = b.start(b"mdia");
    let mv1 = needs_v1(created, t.t.media_duration);
    let m = b.start_full(b"mdhd", mv1 as u8, 0);
    write_times(b, mv1, created);
    if mv1 {
        b.u32(t.cfg.timescale);
        b.u64(t.t.media_duration);
    } else {
        b.u32(t.cfg.timescale);
        b.u32(t.t.media_duration as u32);
    }
    b.u16(pack_language(&t.cfg.language));
    b.u16(0);
    b.end(m);
    let (htype, default_name) = match t.handler {
        Handler::Video => (b"vide", "VideoHandler"),
        Handler::Audio => (b"soun", "SoundHandler"),
        Handler::Timecode => (b"tmcd", "TimeCodeHandler"),
        Handler::Text => (b"text", "Chapters"),
        // 3GPP TS 26.245 timed-text tracks carry the `text` handler type; the demuxer reads a
        // `text` handler (like `sbtl`/`subt`/`clcp`) as a subtitle track.
        Handler::Subtitle => (b"text", "SubtitleHandler"),
        Handler::Other => (b"meta", "MetaHandler"),
    };
    let name = t.cfg.handler_name.clone().unwrap_or_else(|| default_name.into());
    let m = b.start_full(b"hdlr", 0, 0);
    b.bytes(if qt { b"mhlr" } else { &[0, 0, 0, 0] });
    b.bytes(htype);
    b.zeros(12);
    if qt {
        let n = name.len().min(255);
        b.u8(n as u8);
        b.bytes(&name.as_bytes()[..n]);
    } else {
        b.bytes(name.as_bytes());
        b.u8(0);
    }
    b.end(m);
    let minf = b.start(b"minf");
    match t.handler {
        Handler::Video => {
            let m = b.start_full(b"vmhd", 0, 1);
            b.zeros(8);
            b.end(m);
        }
        Handler::Audio => {
            let m = b.start_full(b"smhd", 0, 0);
            b.zeros(4);
            b.end(m);
        }
        Handler::Timecode => {
            let g = b.start(b"gmhd");
            let m = b.start_full(b"gmin", 0, 0);
            b.u16(0x40);
            b.u16(0x8000);
            b.u16(0x8000);
            b.u16(0x8000);
            b.i16(0);
            b.u16(0);
            b.end(m);
            let tm = b.start(b"tmcd");
            let m = b.start_full(b"tcmi", 0, 0);
            b.u16(0);
            b.u16(0);
            b.u16(12);
            b.u16(0);
            b.bytes(&[0xFF; 6]);
            b.zeros(6);
            b.u8(0);
            b.end(m);
            b.end(tm);
            b.end(g);
        }
        Handler::Text => {
            // QTFF "Base media information header" with a text media information atom (a matrix)
            write_gmhd_text(b);
        }
        Handler::Subtitle => {
            if qt {
                // A timed-text track in a QuickTime file carries the same text media header.
                write_gmhd_text(b);
            } else {
                // ISO timed text has no media information of its own: the null header.
                let m = b.start_full(b"nmhd", 0, 0);
                b.end(m);
            }
        }
        Handler::Other => {
            let m = b.start_full(b"nmhd", 0, 0);
            b.end(m);
        }
    }
    if qt {
        // QuickTime data handler reference.
        let m = b.start_full(b"hdlr", 0, 0);
        b.bytes(b"dhlr");
        b.bytes(b"url ");
        b.zeros(12);
        b.u8(0);
        b.end(m);
    }
    let d = b.start(b"dinf");
    let r = b.start_full(b"dref", 0, 0);
    b.u32(1);
    let u = b.start_full(b"url ", 0, 1);
    b.end(u);
    b.end(r);
    b.end(d);
    write_stbl(b, t, qt, shift, force_co64)?;
    b.end(minf);
    b.end(mdia);
    if let Some(name) = &t.cfg.name {
        const MAX_TRACK_TITLE_BYTES: usize = 255;
        // Control characters (an embedded NUL above all) cannot round-trip through the
        // NUL-terminated reading, so they are dropped here rather than silently truncating.
        // Build the bounded prefix directly so a huge input never allocates past 255 bytes,
        // staying well under the ~8 KiB threshold where a plain payload's first two bytes
        // could be mistaken for a QuickTime length prefix.
        let mut cleaned = String::with_capacity(name.len().min(MAX_TRACK_TITLE_BYTES));
        for c in name.chars().filter(|c| !c.is_control()) {
            if cleaned.len() + c.len_utf8() > MAX_TRACK_TITLE_BYTES {
                break;
            }
            cleaned.push(c);
        }
        if !cleaned.is_empty() {
            let u = b.start(b"udta");
            let n = b.start(b"name");
            b.bytes(cleaned.as_bytes());
            b.end(n);
            b.end(u);
        }
    }
    b.end(trak);
    Ok(())
}

pub(super) fn write_stbl(b: &mut BoxBuf, t: &WTrack, qt: bool, shift: u64, force_co64: bool) -> Result<()> {
    let stbl = b.start(b"stbl");
    let m = b.start_full(b"stsd", 0, 0);
    b.u32(1);
    t.cfg.entry.write(b, qt)?;
    b.end(m);
    let tb = &t.t;
    let m = b.start_full(b"stts", 0, 0);
    b.u32(tb.stts.len() as u32);
    for &(c, d) in &tb.stts {
        b.u32(c);
        b.u32(d);
    }
    b.end(m);
    if tb.ctts.iter().any(|&(_, o)| o != 0) {
        let neg = tb.ctts.iter().any(|&(_, o)| o < 0);
        let m = b.start_full(b"ctts", neg as u8, 0);
        b.u32(tb.ctts.len() as u32);
        for &(c, o) in &tb.ctts {
            b.u32(c);
            b.i32(o);
        }
        b.end(m);
    }
    if !tb.all_sync {
        let m = b.start_full(b"stss", 0, 0);
        b.u32(tb.sync.len() as u32);
        for &s in &tb.sync {
            b.u32(s);
        }
        b.end(m);
    }
    let m = b.start_full(b"stsc", 0, 0);
    let mut runs: Vec<(u32, u32)> = Vec::new();
    for (i, &(_, n)) in tb.chunks.iter().enumerate() {
        if runs.last().is_none_or(|r| r.1 != n) {
            runs.push((i as u32 + 1, n));
        }
    }
    b.u32(runs.len() as u32);
    for (first, n) in runs {
        b.u32(first);
        b.u32(n);
        b.u32(1);
    }
    b.end(m);
    let sample_count = u32::try_from(tb.sample_count).map_err(|_| too_many_samples())?;
    let m = b.start_full(b"stsz", 0, 0);
    match tb.const_size {
        Some(s) => {
            b.u32(s);
            b.u32(sample_count);
        }
        None => {
            let first = tb.sizes.first().copied().unwrap_or(0);
            // A uniform size of 0 would mean "table follows" (ISO/IEC 14496-12 §8.7.3), so
            // all-empty samples must still be written as a table.
            if first != 0 && !tb.sizes.is_empty() && tb.sizes.iter().all(|&s| s == first) {
                b.u32(first);
                b.u32(sample_count);
            } else {
                b.u32(0);
                b.u32(sample_count);
                for &s in &tb.sizes {
                    b.u32(s);
                }
            }
        }
    }
    b.end(m);
    let co64 = force_co64 || tb.chunks.iter().any(|&(o, _)| o + shift > u32::MAX as u64);
    let m = b.start_full(if co64 { b"co64" } else { b"stco" }, 0, 0);
    b.u32(tb.chunks.len() as u32);
    for &(o, _) in &tb.chunks {
        if co64 {
            b.u64(o + shift);
        } else {
            b.u32((o + shift) as u32);
        }
    }
    b.end(m);
    if let Some(distance) = t.cfg.roll_distance
        && sample_count > 0
    {
        // One description, which every sample maps to.
        let m = b.start_full(b"sgpd", 1, 0);
        b.bytes(b"roll");
        b.u32(2);
        b.u32(1);
        b.i16(distance);
        b.end(m);
        let m = b.start_full(b"sbgp", 0, 0);
        b.bytes(b"roll");
        b.u32(1);
        b.u32(sample_count);
        b.u32(1);
        b.end(m);
    }
    b.end(stbl);
    Ok(())
}

pub(super) fn write_udta(b: &mut BoxBuf, md: &[(String, String)], chapters: &[Chapter], movie_ts: u32) {
    let items: Vec<([u8; 4], &str)> = md
        .iter()
        .filter_map(|(k, v)| {
            let mut chars = k.chars();
            if chars.next()? != '©' {
                return None;
            }
            let rest: Vec<u8> = chars.map(|c| c as u32 as u8).collect();
            (rest.len() == 3).then(|| ([0xA9, rest[0], rest[1], rest[2]], v.as_str()))
        })
        .collect();
    if items.is_empty() && chapters.is_empty() {
        return;
    }
    let u = b.start(b"udta");
    for (k, v) in items {
        let m = b.start(&k);
        b.u16(v.len() as u16);
        b.u16(0x55C4);
        b.bytes(v.as_bytes());
        b.end(m);
    }
    if !chapters.is_empty() {
        write_chpl(b, chapters, movie_ts);
    }
    b.end(u);
}
