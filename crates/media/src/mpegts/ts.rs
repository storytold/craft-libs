//! Transport streams (H.222.0 §2.4.3): packets, PSI (PAT/PMT), PES reassembly.

use std::collections::HashMap;

use super::es::Splitter;
use super::pes::{self, PesHeader};
use super::{ByteSource, ClockRange, Codec, Error, File, Format, OpusConfig, Result, Stream, StreamId, Unit, Unwrap, read_some};

/// Byte-wise table for the MSB-first CRC-32 (polynomial 0x04C11DB7): entry `i` is the CRC register
/// after shifting the byte `i` through eight bit steps.
const CRC_TABLE: [u32; 256] = {
    let mut t = [0u32; 256];
    let mut i = 0;
    while i < 256 {
        let mut crc = (i as u32) << 24;
        let mut bit = 0;
        while bit < 8 {
            crc = if crc & 0x8000_0000 != 0 { (crc << 1) ^ 0x04C1_1DB7 } else { crc << 1 };
            bit += 1;
        }
        t[i] = crc;
        i += 1;
    }
    t
};

/// CRC-32 of PSI sections (MSB-first, polynomial 0x04C11DB7, initial value all ones; Annex A).
pub(crate) fn crc32_mpeg(data: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for &b in data {
        crc = (crc << 8) ^ CRC_TABLE[((crc >> 24) as u8 ^ b) as usize];
    }
    crc
}

/// A packet's fields.
struct Packet<'a> {
    pusi: bool,
    pid: u16,
    cc: u8,
    has_payload: bool,
    discontinuity: bool,
    /// random_access_indicator of the adaptation field.
    random_access: bool,
    pcr: Option<i64>,
    payload: &'a [u8],
}

/// Why a packet could not be parsed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Bad {
    /// No sync byte (or too short): the packet grid is lost.
    Sync,
    /// Sync byte present but the adaptation field overruns the packet: the grid is intact, the
    /// packet carries nothing usable.
    Adaptation,
}

fn packet(p: &[u8]) -> std::result::Result<Packet<'_>, Bad> {
    if p.len() < 188 || p[0] != 0x47 {
        return Err(Bad::Sync);
    }
    let pusi = p[1] & 0x40 != 0;
    let pid = (((p[1] & 0x1F) as u16) << 8) | p[2] as u16;
    let afc = (p[3] >> 4) & 3;
    let cc = p[3] & 15;
    let mut start = 4;
    let mut pcr = None;
    let mut discontinuity = false;
    let mut random_access = false;
    if afc & 2 != 0 {
        let al = p[4] as usize;
        start = 5 + al;
        if start > 188 {
            return Err(Bad::Adaptation);
        }
        if al > 0 {
            let flags = p[5];
            discontinuity = flags & 0x80 != 0;
            random_access = flags & 0x40 != 0;
            if flags & 0x10 != 0 && al >= 7 {
                let base = ((p[6] as i64) << 25) | ((p[7] as i64) << 17) | ((p[8] as i64) << 9) | ((p[9] as i64) << 1) | (p[10] as i64 >> 7);
                let ext = (((p[10] & 1) as i64) << 8) | p[11] as i64;
                pcr = Some(base * 300 + ext);
            }
        }
    }
    let has_payload = afc & 1 != 0;
    Ok(Packet { pusi, pid, cc, has_payload, discontinuity, random_access, pcr, payload: if has_payload { &p[start..188] } else { &[] } })
}

/// `(transport_error_indicator, scrambled)` of a packet whose first byte is the sync byte (H.222.0
/// §2.4.3.3). Both are false for anything without a sync byte or too short for the header.
fn skip_flags(p: &[u8]) -> (bool, bool) {
    match (p.first(), p.get(1), p.get(3)) {
        (Some(0x47), Some(b1), Some(b3)) => (b1 & 0x80 != 0, b3 >> 6 != 0),
        _ => (false, false),
    }
}

/// Drops an exact duplicate packet (§2.4.3.3: a packet may be sent twice, same continuity counter
/// and same content). Conservative: only a payload-bearing packet with the previous payload-bearing
/// packet's counter and identical payload bytes counts; a packet that signals a discontinuity
/// starts a new sequence and is never a duplicate; anything else is kept.
struct DupGuard {
    cc: Option<u8>,
    len: usize,
    data: [u8; 188],
}

impl Default for DupGuard {
    fn default() -> Self {
        Self { cc: None, len: 0, data: [0; 188] }
    }
}

impl DupGuard {
    /// Whether `pk` repeats the previous packet of its PID; remembers `pk` as the previous one.
    fn is_dup(&mut self, pk: &Packet<'_>) -> bool {
        if pk.discontinuity {
            // a restart: the saved counter and payload belong to the old sequence, even when
            // this packet carries only an adaptation field
            self.cc = None;
        }
        if !pk.has_payload {
            return false;
        }
        let dup = !pk.discontinuity && self.cc == Some(pk.cc) && self.data.get(..self.len) == Some(pk.payload);
        if !dup {
            self.cc = Some(pk.cc);
            self.len = pk.payload.len().min(self.data.len());
            if let (Some(dst), Some(src)) = (self.data.get_mut(..self.len), pk.payload.get(..self.len)) {
                dst.copy_from_slice(src);
            }
        }
        dup
    }
}

/// Reassembles a PES header that may span packets; yields each packet's elementary-stream bytes.
#[derive(Default)]
pub(crate) struct PesAsm {
    hdr: Vec<u8>,
    waiting: bool,
    /// The packet that started the current unit was not a PES packet: its continuation packets
    /// are dropped until the next unit start.
    dropping: bool,
}

impl PesAsm {
    /// The PES header completed by this packet (if any) and the packet's ES payload bytes.
    pub fn packet<'a>(&mut self, pusi: bool, payload: &'a [u8]) -> (Option<PesHeader>, &'a [u8]) {
        if pusi {
            if payload.is_empty() {
                // an adaptation-field-only packet carries no PES data: it must not cut short
                // the PES packet in progress
                return (None, &[]);
            }
            self.hdr.clear();
            self.waiting = true;
            self.dropping = false;
        } else if self.dropping {
            return (None, &[]);
        } else if !self.waiting {
            return (None, payload);
        }
        let before = self.hdr.len();
        self.hdr.extend_from_slice(payload);
        // `pes::parse` only succeeds once the whole header (`header_len` bytes) is buffered
        if let Some(h) = pes::parse(&self.hdr) {
            self.waiting = false;
            let skip = h.header_len.saturating_sub(before).min(payload.len());
            return (Some(h), &payload[skip..]);
        }
        if self.hdr.len() > 1024 || (self.hdr.len() >= 6 && !(self.hdr[0] == 0 && self.hdr[1] == 0 && self.hdr[2] == 1)) {
            // not a PES packet after all: drop until the next unit start
            self.waiting = false;
            self.dropping = true;
            self.hdr.clear();
            return (None, &[]);
        }
        (None, &[])
    }
}

/// PSI section reassembly for one PID.
#[derive(Default)]
struct Psi {
    buf: Vec<u8>,
}

impl Psi {
    /// Feed a packet payload; returns completed sections.
    fn feed(&mut self, pusi: bool, payload: &[u8]) -> Vec<Vec<u8>> {
        let mut out = Vec::new();
        if pusi {
            let Some(&ptr) = payload.first() else { return out };
            let ptr = ptr as usize;
            if !self.buf.is_empty() {
                self.buf.extend_from_slice(payload.get(1..1 + ptr).unwrap_or(&[]));
                self.drain(&mut out);
            }
            self.buf = payload.get(1 + ptr..).unwrap_or(&[]).to_vec();
        } else if !self.buf.is_empty() {
            self.buf.extend_from_slice(payload);
        }
        self.drain(&mut out);
        out
    }

    fn drain(&mut self, out: &mut Vec<Vec<u8>>) {
        while self.buf.len() >= 3 {
            if self.buf[0] == 0xFF {
                self.buf.clear();
                return;
            }
            let total = 3 + ((((self.buf[1] & 0x0F) as usize) << 8) | self.buf[2] as usize);
            if self.buf.len() < total {
                if total > 4096 {
                    self.buf.clear();
                }
                return;
            }
            out.push(self.buf[..total].to_vec());
            self.buf.drain(..total);
        }
    }
}

/// Elementary stream of the selected program.
struct EsState {
    stream: Stream,
    split: Splitter,
    asm: PesAsm,
    cc: Option<u8>,
    dup: DupGuard,
    /// The packet that started the PES packet being assembled set random_access_indicator.
    random_access: bool,
    /// Bytes of the PES packet being assembled received so far (header bytes included).
    pes_got: usize,
    /// `6 + PES_packet_length` once a bounded PES header was read; `None` while
    /// unbounded or no header yet.
    pes_want: Option<usize>,
}

impl EsState {
    /// Reassemble PES packets from packet `pk` (at file offset `pos`) and pass their payload to
    /// the splitter.
    fn feed(&mut self, pk: &Packet<'_>, pos: u64, unwrap: &mut Unwrap) {
        // `PesAsm` passes over an adaptation-field-only unit start, so its indicator does not
        // belong to the PES packet being assembled
        if pk.pusi && !pk.payload.is_empty() {
            self.random_access = pk.random_access;
            self.pes_got = 0;
            self.pes_want = None;
        }
        self.pes_got = self.pes_got.saturating_add(pk.payload.len());
        let (hdr, bytes) = self.asm.packet(pk.pusi, pk.payload);
        if let Some(h) = hdr {
            if h.packet_len > 0 {
                self.pes_want = Some(6 + h.packet_len);
            }
            self.stream.pes_packets += 1;
            let pts = h.pts.map(|t| unwrap.unwrap(t));
            let dts = h.dts.map(|t| unwrap.unwrap(t));
            self.split.pes_start(pts, dts);
            if std::mem::take(&mut self.random_access) {
                self.split.random_access();
            }
        }
        // a packet that ends a PES header started in an earlier packet: the reader takes this
        // packet's payload as it is, so the header bytes in front of the data are skipped there
        let header = if pk.pusi { 0 } else { pk.payload.len() - bytes.len() };
        self.split.feed_after(pos, header as u32, bytes);
    }

    /// The PES packet being assembled is known to be incomplete at the end of the
    /// file: its bounded length was not reached. An unbounded PES packet cannot be
    /// told from a complete one at the end of the file, so its last unit is closed
    /// as before.
    fn pes_incomplete(&self) -> bool {
        self.pes_want.is_some_and(|want| self.pes_got < want)
    }
}

/// Map a PMT stream_type (and the ES descriptors) to a codec. `hdmv`: a Blu-ray / AVCHD stream
/// (registration descriptor "HDMV", or 192-byte packets).
pub(crate) fn codec_of(stream_type: u8, desc: &[u8], hdmv: bool) -> Codec {
    let mut tags = Vec::new();
    let mut reg = None;
    let mut i = 0;
    while i + 2 <= desc.len() {
        let (tag, len) = (desc[i], desc[i + 1] as usize);
        let body = desc.get(i + 2..i + 2 + len).unwrap_or(&[]);
        tags.push(tag);
        if tag == 5 && body.len() >= 4 {
            reg = Some([body[0], body[1], body[2], body[3]]);
        }
        i += 2 + len;
    }
    match stream_type {
        0x01 => Codec::Mpeg1Video,
        0x02 => Codec::Mpeg2Video,
        0x03 | 0x04 => Codec::MpegAudio,
        0x0F => Codec::AacAdts,
        0x11 => Codec::AacLatm,
        0x10 => Codec::Mpeg4Part2,
        0x1B => Codec::H264,
        0x24 => Codec::Hevc,
        0x80 if hdmv => Codec::LpcmBluray,
        0x80 => Codec::Mpeg2Video,
        0x81 => Codec::Ac3,
        0x82 | 0x85 | 0x86 | 0xA2 if hdmv => Codec::Dts,
        0x83 if hdmv => Codec::TrueHd,
        0x84 | 0xA1 if hdmv => Codec::Eac3,
        0x87 => Codec::Eac3,
        0x90 if hdmv => Codec::Subtitle("PGS subtitles"),
        0x92 if hdmv => Codec::Subtitle("Text subtitles"),
        // the registration descriptors of the Opus transport draft (§4.3) and of Carriage of
        // AV1 in MPEG-2 TS (§2.1)
        0x06 if reg == Some(*b"Opus") => Codec::Opus,
        0x06 if reg == Some(*b"AV01") => Codec::Av1,
        0x06 => {
            if tags.contains(&0x6A) || reg == Some(*b"AC-3") {
                Codec::Ac3
            } else if tags.contains(&0x7A) || reg == Some(*b"EAC3") {
                Codec::Eac3
            } else if tags.contains(&0x7B) || matches!(reg, Some([b'D', b'T', b'S', _])) {
                Codec::Dts
            } else if tags.contains(&0x59) {
                Codec::Subtitle("DVB subtitles")
            } else if tags.contains(&0x56) {
                Codec::Subtitle("Teletext")
            } else {
                Codec::Unknown(6)
            }
        }
        t => Codec::Unknown(t),
    }
}

/// The body of the first descriptor with this tag (and, for tag 0x7F, this extension tag, which
/// the returned body leaves out).
fn descriptor(desc: &[u8], tag: u8, extension: Option<u8>) -> Option<&[u8]> {
    let mut i = 0;
    while i + 2 <= desc.len() {
        let (t, len) = (desc[i], desc[i + 1] as usize);
        let body = desc.get(i + 2..i + 2 + len)?;
        match extension {
            None if t == tag => return Some(body),
            Some(e) if t == tag && body.first() == Some(&e) => return Some(&body[1..]),
            _ => {}
        }
        i += 2 + len;
    }
    None
}

/// Bits needed for the values 0 to `n - 1`: ceil(log2(n)).
fn bits_for(n: u32) -> u32 {
    if n <= 1 { 0 } else { 32 - (n - 1).leading_zeros() }
}

/// The channel configuration of the Opus audio descriptor (Opus transport draft §5.3: tag 0x7F,
/// extension tag 0x80, the value the writer uses): a fixed configuration of table 4-3, or one
/// coded in full (channel_config_code 0x81). `None` for a reserved code or fields out of range.
pub(crate) fn opus_config(desc: &[u8]) -> Option<OpusConfig> {
    let body = descriptor(desc, 0x7F, Some(super::mux::OPUS_DESCRIPTOR_EXTENSION))?;
    let code = *body.first()?;
    let fixed = |channels: u8, family: u8, streams: u8, coupled: u8, mapping: &[u8]| OpusConfig {
        channels,
        family,
        streams,
        coupled,
        mapping: mapping.to_vec(),
        trims: Vec::new(),
    };
    let c = match code {
        // two channels as one coupled stream, or as two mono streams, in no speaker order
        0x00 => fixed(2, 255, 1, 1, &[0, 1]),
        0x80 => fixed(2, 255, 2, 0, &[0, 1]),
        0x01 => fixed(1, 0, 1, 0, &[0]),
        0x02 => fixed(2, 0, 1, 1, &[0, 1]),
        // the RFC 7845 §5.1.1.2 surround orders, with as many coupled streams as fit
        0x03 => fixed(3, 1, 2, 1, &[0, 2, 1]),
        0x04 => fixed(4, 1, 2, 2, &[0, 1, 2, 3]),
        0x05 => fixed(5, 1, 3, 2, &[0, 4, 1, 2, 3]),
        0x06 => fixed(6, 1, 4, 2, &[0, 4, 1, 2, 3, 5]),
        0x07 => fixed(7, 1, 4, 3, &[0, 4, 1, 2, 3, 5, 6]),
        0x08 => fixed(8, 1, 5, 3, &[0, 6, 1, 2, 3, 4, 5, 7]),
        // the same orders with every channel in a mono stream
        0x82..=0x88 => {
            let ch = code - 0x80;
            fixed(ch, 1, ch, 0, &(0..ch).collect::<Vec<u8>>())
        }
        0x81 => opus_explicit(body.get(1..)?)?,
        _ => return None,
    };
    Some(c)
}

/// An explicit Opus channel configuration: channel_count, mapping_family and, for a family above
/// 0, stream_count_minus_one, coupled_stream_count and the channel mapping in as few bits as the
/// draft gives each.
fn opus_explicit(b: &[u8]) -> Option<OpusConfig> {
    let (&channels, &family) = (b.first()?, b.get(1)?);
    if channels == 0 {
        return None;
    }
    if family == 0 {
        // one mono or stereo stream in coded order
        return (channels <= 2).then(|| OpusConfig {
            channels,
            family,
            streams: 1,
            coupled: channels - 1,
            mapping: (0..channels).collect(),
            trims: Vec::new(),
        });
    }
    // family 1 is defined for 1 to 8 channels (RFC 7845 §5.1.1.2)
    if !(family == 255 || family == 1 && channels <= 8) {
        return None;
    }
    let bits = &b[2..];
    let mut at = 0u32;
    let mut take = |n: u32| -> Option<u32> {
        let mut v = 0u32;
        for _ in 0..n {
            let byte = *bits.get((at / 8) as usize)?;
            v = v << 1 | u32::from(byte >> (7 - at % 8) & 1);
            at += 1;
        }
        Some(v)
    };
    let ch = u32::from(channels);
    let streams = take(bits_for(ch))? + 1;
    let coupled = take(bits_for(streams + 1))?;
    // a mapping entry is one byte, 255 meaning silence (RFC 7845 §5.1.1)
    if streams > ch || coupled > streams || streams + coupled > 255 {
        return None;
    }
    let width = bits_for(streams + coupled + 1);
    let silence = (1u32 << width) - 1;
    let mut mapping = Vec::with_capacity(usize::from(channels));
    for _ in 0..channels {
        let m = take(width)?;
        match m {
            m if m == silence => mapping.push(255),
            m if m < streams + coupled => mapping.push(m as u8),
            _ => return None,
        }
    }
    Some(OpusConfig { channels, family, streams: streams as u8, coupled: coupled as u8, mapping, trims: Vec::new() })
}

/// The AV1 video descriptor (Carriage of AV1 in MPEG-2 TS §2.2: tag 0x80, marker and version 1)
/// as the first four bytes of an `av1C` record: the descriptor's fourth byte holds hdr_wcg_idc
/// and a reserved bit where `av1C` has reserved zeros.
pub(crate) fn av1c(desc: &[u8]) -> Option<[u8; 4]> {
    match descriptor(desc, 0x80, None)? {
        &[0x81, b1, b2, b3, ..] => Some([0x81, b1, b2, b3 & 0x1F]),
        _ => None,
    }
}

fn language(desc: &[u8]) -> Option<String> {
    let mut i = 0;
    while i + 2 <= desc.len() {
        let (tag, len) = (desc[i], desc[i + 1] as usize);
        if tag == 0x0A && len >= 3 {
            let b = desc.get(i + 2..i + 5)?;
            // ISO 639-2 codes are three ASCII letters; anything else is garbage
            return b.iter().all(u8::is_ascii_alphabetic).then(|| b.to_ascii_lowercase().iter().map(|&c| c as char).collect());
        }
        i += 2 + len;
    }
    None
}

/// First file offset at which `packet_size`-byte packets line up (sync byte at `sync_offset`).
fn first_sync(head: &[u8], packet_size: usize, sync_offset: usize) -> Option<usize> {
    (0..packet_size.min(head.len())).find(|&s| (0..5).all(|k| head.get(s + sync_offset + k * packet_size) == Some(&0x47)))
}

/// Find where packets line up again, searching `block` from byte `from`: the first packet start
/// `i` whose sync byte and the next four packets' sync bytes are all 0x47. Returns `(i, false)`
/// when found. Returns `(i, true)` when the block ran out first: `i` is where to refill from (a
/// candidate whose five-packet window does not fit yet, or the last place a whole packet fits).
/// At the end of the file (`at_end`) a candidate is accepted with as many sync bytes as exist.
fn resync(block: &[u8], from: usize, packet_size: usize, sync_offset: usize, at_end: bool) -> (usize, bool) {
    let mut i = from;
    while i + packet_size <= block.len() {
        if block.get(i + sync_offset) == Some(&0x47) {
            let mut aligned = true;
            let mut complete = true;
            for k in 1..5 {
                match block.get(i + sync_offset + k * packet_size) {
                    Some(&0x47) => {}
                    Some(_) => {
                        aligned = false;
                        break;
                    }
                    None => {
                        complete = false;
                        break;
                    }
                }
            }
            if aligned {
                return (i, !complete && !at_end);
            }
        }
        i += 1;
    }
    (i, true)
}

/// Register the elementary streams a (CRC-checked) PMT section announces and that are not yet known.
/// For a `later` PMT version, returns whether it changed a known stream's type or left one out.
fn add_pmt_streams(sec: &[u8], packet_size: usize, later: bool, es: &mut HashMap<u16, EsState>, order: &mut Vec<u16>) -> bool {
    let mut changed = false;
    let mut listed: Vec<u16> = Vec::new();
    let pinfo = (((sec[10] & 0x0F) as usize) << 8) | sec[11] as usize;
    let prog_desc = sec.get(12..12 + pinfo).unwrap_or(&[]);
    let hdmv = packet_size == 192 || prog_desc.windows(4).any(|w| w == b"HDMV");
    let mut i = 12 + pinfo;
    let end = sec.len() - 4;
    while i + 5 <= end {
        let st = sec[i];
        let pid = (((sec[i + 1] & 0x1F) as u16) << 8) | sec[i + 2] as u16;
        let ilen = (((sec[i + 3] & 0x0F) as usize) << 8) | sec[i + 4] as usize;
        let desc = sec.get(i + 5..(i + 5 + ilen).min(end)).unwrap_or(&[]);
        i += 5 + ilen;
        listed.push(pid);
        if let Some(old) = es.get(&pid) {
            if later && old.stream.stream_type != st {
                changed = true;
            }
            continue;
        }
        let mut codec = codec_of(st, desc, hdmv);
        if codec == Codec::Unknown(6) && prog_desc.windows(4).any(|w| w == b"AC-3") {
            codec = Codec::Ac3;
        }
        let stream = Stream {
            id: StreamId::Pid(pid),
            stream_type: st,
            codec: codec.clone(),
            language: language(desc),
            units: Vec::new(),
            lpcm: None,
            opus: if codec == Codec::Opus { opus_config(desc) } else { None },
            av1c: if codec == Codec::Av1 { av1c(desc) } else { None },
            pes_packets: 0,
            skipped_bytes: 0,
        };
        es.insert(
            pid,
            EsState {
                stream,
                split: Splitter::new(&codec),
                asm: PesAsm::default(),
                cc: None,
                dup: DupGuard::default(),
                random_access: false,
                pes_got: 0,
                pes_want: None,
            },
        );
        order.push(pid);
    }
    changed || (later && es.keys().any(|p| !listed.contains(p)))
}

/// The PSI state gathered while scanning: the selected program and its PMT, the PMT's PCR_PID
/// and whether a later PMT version added streams mid-stream.
#[derive(Default)]
struct PmtState {
    pmt_pid: Option<u16>,
    program: Option<u16>,
    pmt: Psi,
    pmt_version: Option<u8>,
    pcr_pid: Option<u16>,
    pmt_changed: bool,
}

/// One program clock across every PCR_PID that is active in packet order. Until the first PMT
/// names the clock, each PID carrying a PCR keeps its own candidate (a fixed-size min/max, so at
/// most one per 13-bit PID); the named PID's candidate becomes the clock. Without a PMT, the first
/// PID carrying a PCR stands in.
#[derive(Default)]
struct ProgramClock {
    clock: ClockRange,
    candidates: HashMap<u16, ClockRange>,
    first_pid: Option<u16>,
}

impl ProgramClock {
    /// A PCR on `pid`, with the PMT's PCR_PID so far.
    fn push(&mut self, pcr_pid: Option<u16>, pid: u16, pcr: i64) {
        match pcr_pid {
            Some(p) if p == pid => self.clock.push(pcr),
            Some(_) => {}
            None => {
                self.first_pid.get_or_insert(pid);
                self.candidates.entry(pid).or_default().push(pcr);
            }
        }
    }

    /// The first PMT names `pid`: the PCRs it carried before count, the other candidates go
    /// (0x1fff, "no PCR PID", has none).
    fn named(&mut self, pid: u16) {
        self.clock = self.candidates.remove(&pid).unwrap_or_default();
        self.candidates = HashMap::new();
    }

    fn range(&self, pcr_pid: Option<u16>) -> Option<(i64, i64)> {
        match (pcr_pid, self.first_pid) {
            (None, Some(pid)) => self.candidates.get(&pid).and_then(ClockRange::range),
            _ => self.clock.range(),
        }
    }
}

/// Feed one PAT section stream: the first program's PMT PID is chosen; later PAT repeats
/// cannot change it.
fn feed_pat(pk: &Packet<'_>, pat: &mut Psi, pmt: &mut PmtState, crc_errors: &mut u64) {
    for sec in pat.feed(pk.pusi, pk.payload) {
        if sec.len() < 12 || sec[0] != 0 {
            continue;
        }
        if sec[5] & 1 == 0 {
            // not yet applicable (current_next_indicator 0)
            continue;
        }
        if crc32_mpeg(&sec) != 0 {
            *crc_errors += 1;
            continue;
        }
        let body = &sec[8..sec.len() - 4];
        for e in body.as_chunks::<4>().0 {
            let num = u16::from_be_bytes([e[0], e[1]]);
            let pid = (((e[2] & 0x1F) as u16) << 8) | e[3] as u16;
            if num != 0 && pmt.pmt_pid.is_none() {
                pmt.pmt_pid = Some(pid);
                pmt.program = Some(num);
            }
        }
    }
}

/// Feed one PMT section stream: the PMT's PCR_PID becomes the file clock and new PIDs are
/// registered; a later PMT version may only add PIDs, existing streams are never re-mapped or
/// dropped.
fn feed_pmt<'a>(pk: &Packet<'a>, pmt: &mut PmtState, packet_size: usize, es: &mut HashMap<u16, EsState>, order: &mut Vec<u16>, crc_errors: &mut u64) {
    for sec in pmt.pmt.feed(pk.pusi, pk.payload) {
        if sec.len() < 16 || sec[0] != 2 {
            continue;
        }
        // current_next_indicator 0: not yet applicable; a PMT is one section (0 of 0)
        if sec[5] & 1 == 0 || sec[6] != 0 || sec[7] != 0 {
            continue;
        }
        if Some(u16::from_be_bytes([sec[3], sec[4]])) != pmt.program {
            continue;
        }
        if crc32_mpeg(&sec) != 0 {
            *crc_errors += 1;
            continue;
        }
        let version = (sec[5] >> 1) & 0x1F;
        if pmt.pmt_version == Some(version) {
            // a repeat of the PMT already used: no need to check it again
            continue;
        }
        let later = pmt.pmt_version.is_some();
        pmt.pmt_version = Some(version);
        pmt.pcr_pid = Some((((sec[8] & 0x1F) as u16) << 8) | sec[9] as u16);
        if add_pmt_streams(&sec, packet_size, later, es, order) {
            pmt.pmt_changed = true;
        }
    }
}

/// Close a stream at the end of the scan: a stream whose last PES packet is known to be
/// incomplete (bounded length not reached) drops its trailing unit instead of closing it short.
fn finish_es(e: &mut EsState) {
    if e.pes_incomplete() {
        e.split.finish_truncated();
    } else {
        e.split.finish();
    }
    e.stream.units = std::mem::take(&mut e.split.units);
    e.stream.skipped_bytes = e.split.skipped;
    if let Some(o) = e.stream.opus.as_mut() {
        o.trims = std::mem::take(&mut e.split.trims);
    }
}

pub(crate) fn scan<S: ByteSource + ?Sized>(src: &S, packet_size: usize, sync_offset: usize) -> Result<File> {
    let len = src.len();
    let mut head = vec![0u8; packet_size * 8];
    let n = read_some(src, 0, &mut head)?;
    let mut off = first_sync(&head[..n], packet_size, sync_offset).ok_or(Error::NotMpeg)? as u64;
    let mut warnings: Vec<String> = Vec::new();
    let mut pat = Psi::default();
    let mut pmt = PmtState::default();
    let mut psi_dup: HashMap<u16, DupGuard> = HashMap::new();
    let mut es: HashMap<u16, EsState> = HashMap::new();
    let mut order: Vec<u16> = Vec::new();
    // one timestamp unwrapper for the program: its streams share one clock, so a stream whose
    // first timestamp lies just after the 33-bit wrap stays in step with one just before it
    let mut unwrap = Unwrap::default();
    let mut pcr_clock = ProgramClock::default();
    let (mut lost_sync, mut cc_errors, mut crc_errors) = (0u64, 0u64, 0u64);
    let (mut tei_dropped, mut scrambled, mut duplicates) = (0u64, 0u64, 0u64);
    const BLOCK: usize = 4096;
    let mut block = vec![0u8; BLOCK * packet_size];
    let mut bad_adaptation = 0u64;
    while off + packet_size as u64 <= len {
        let got = read_some(src, off, &mut block)?;
        if got < packet_size {
            break;
        }
        let at_end = off + got as u64 >= len;
        // `p`: byte index of the next packet in `block`. Packets are parsed in place; a lost
        // sync is repaired inside the loaded block, and the block is refilled from the file
        // (at `off + p`) only when it is used up, so the bytes read stay close to the file size.
        let mut p = 0usize;
        while p + packet_size <= got {
            let pos = off + p as u64;
            let raw = &block[p..p + packet_size];
            let (tei, is_scrambled) = skip_flags(&raw[sync_offset..]);
            if tei {
                // transport_error_indicator: the payload (and the header) cannot be trusted
                tei_dropped += 1;
                p += packet_size;
                continue;
            }
            let pk = match packet(&raw[sync_offset..]) {
                Ok(pk) => pk,
                Err(Bad::Adaptation) => {
                    // the packet grid is intact: this packet just has no usable payload
                    bad_adaptation += 1;
                    p += packet_size;
                    continue;
                }
                Err(Bad::Sync) => {
                    lost_sync += 1;
                    let (next, exhausted) = resync(&block[..got], p + 1, packet_size, sync_offset, at_end);
                    p = next;
                    if exhausted {
                        break;
                    }
                    continue;
                }
            };
            p += packet_size;
            if let Some(pcr) = pk.pcr {
                pcr_clock.push(pmt.pcr_pid, pk.pid, pcr);
            }
            if is_scrambled {
                // encrypted payload is noise to the splitter; keep the counter in step
                scrambled += 1;
                if let Some(e) = es.get_mut(&pk.pid)
                    && pk.has_payload
                {
                    e.cc = Some(pk.cc);
                }
                continue;
            }
            if pk.pid == 0 || Some(pk.pid) == pmt.pmt_pid {
                // a repeated packet would append its payload to the section in progress
                if psi_dup.entry(pk.pid).or_default().is_dup(&pk) {
                    duplicates += 1;
                    continue;
                }
            }
            if pk.pid == 0 {
                feed_pat(&pk, &mut pat, &mut pmt, &mut crc_errors);
                continue;
            }
            if Some(pk.pid) == pmt.pmt_pid {
                let had_pcr_pid = pmt.pcr_pid.is_some();
                feed_pmt(&pk, &mut pmt, packet_size, &mut es, &mut order, &mut crc_errors);
                if !had_pcr_pid && let Some(pid) = pmt.pcr_pid {
                    pcr_clock.named(pid);
                }
                continue;
            }
            let Some(e) = es.get_mut(&pk.pid) else { continue };
            if e.dup.is_dup(&pk) {
                duplicates += 1;
                continue;
            }
            if pk.has_payload {
                if let Some(prev) = e.cc
                    && !pk.discontinuity
                    && pk.cc != (prev + 1) & 15
                    && pk.cc != prev
                {
                    cc_errors += 1;
                }
                e.cc = Some(pk.cc);
            }
            e.feed(&pk, pos, &mut unwrap);
        }
        // `p >= 1` here (the loop ran at least once or `resync` moved past the failed packet)
        off += p.max(1) as u64;
    }
    if lost_sync > 0 {
        warnings.push(format!("lost packet sync {lost_sync} time(s)"));
    }
    if bad_adaptation > 0 {
        warnings.push(format!("{bad_adaptation} packet(s) with an invalid adaptation field"));
    }
    if cc_errors > 0 {
        warnings.push(format!("{cc_errors} continuity counter error(s)"));
    }
    if tei_dropped > 0 {
        warnings.push(format!("{tei_dropped} packet(s) with the transport error indicator dropped"));
    }
    if scrambled > 0 {
        warnings.push(format!("{scrambled} scrambled packet(s) skipped"));
    }
    if duplicates > 0 {
        warnings.push(format!("{duplicates} duplicate packet(s) dropped"));
    }
    if pmt.pmt_changed {
        warnings.push("program map table changed mid-stream; new streams were added, changes to or removal of known ones ignored".into());
    }
    if crc_errors > 0 {
        warnings.push(format!("{crc_errors} PSI section(s) with bad CRC"));
    }
    if pmt.pmt_pid.is_none() {
        warnings.push("no program association table".into());
    }
    let mut streams = Vec::new();
    for pid in order {
        let Some(mut e) = es.remove(&pid) else { continue };
        finish_es(&mut e);
        if e.split.truncated {
            warnings.push(format!("PID {pid}: more than {} access units, the rest are not indexed", super::es::MAX_UNITS));
        }
        streams.push(e.stream);
    }
    let pcr_range = pcr_clock.range(pmt.pcr_pid);
    Ok(File { format: Format::Ts { packet_size, sync_offset }, streams, program: pmt.program, pcr_range, warnings })
}

/// Collect unit `u` of stream `st`: from the packet at `u.pos`, the PID's elementary-stream bytes.
pub(crate) fn read<S: ByteSource + ?Sized>(src: &S, packet_size: usize, sync_offset: usize, st: &Stream, u: &Unit, out: &mut Vec<u8>) -> Result<()> {
    let StreamId::Pid(pid) = st.id else { return Err(Error::Invalid("not a TS stream".into())) };
    let need = u.size as usize;
    let mut skip = u.offset as usize;
    let mut off = u.pos;
    let mut asm = PesAsm::default();
    let mut dup = DupGuard::default();
    let mut first = true;
    let mut block = vec![0u8; 512 * packet_size];
    while out.len() < need {
        let got = read_some(src, off, &mut block)?;
        let whole = got / packet_size;
        if whole == 0 {
            break;
        }
        for k in 0..whole {
            let raw = &block[k * packet_size..(k + 1) * packet_size];
            if skip_flags(&raw[sync_offset..]).0 {
                continue;
            }
            let pk = match packet(&raw[sync_offset..]) {
                Ok(pk) => pk,
                Err(Bad::Sync) => return Ok(()),
                Err(Bad::Adaptation) => continue,
            };
            if pk.pid != pid || skip_flags(&raw[sync_offset..]).1 || dup.is_dup(&pk) {
                continue;
            }
            // a unit starting in a PES packet's first packet: the header is skipped
            let (_, bytes) = if first && !pk.pusi { (None, pk.payload) } else { asm.packet(pk.pusi, pk.payload) };
            first = false;
            let bytes = if skip > 0 {
                let s = skip.min(bytes.len());
                skip -= s;
                &bytes[s..]
            } else {
                bytes
            };
            let take = bytes.len().min(need - out.len());
            out.extend_from_slice(&bytes[..take]);
            if out.len() >= need {
                return Ok(());
            }
        }
        off += (whole * packet_size) as u64;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A unit start that never completes a PES header (MPEG-1 syntax, stuffing without end) is
    /// given up after 1024 bytes: the bytes are not kept, and the next unit start is read again.
    #[test]
    fn a_pes_header_that_never_ends_is_not_buffered_past_the_limit() {
        let mut asm = PesAsm::default();
        let mut first = vec![0, 0, 1, 0xC0, 0, 0];
        first.resize(184, 0xFF);
        assert_eq!(asm.packet(true, &first), (None, &[][..]));
        let stuffing = [0xFFu8; 184];
        for k in 0..200 {
            assert_eq!(asm.packet(false, &stuffing), (None, &[][..]), "packet {k}");
            assert!(asm.hdr.len() <= 1024 + 184, "{} header bytes buffered", asm.hdr.len());
        }
        assert!(asm.dropping && asm.hdr.is_empty());
        let (h, es) = asm.packet(true, &[0, 0, 1, 0xC0, 0, 0, 0x80, 0, 0, 0xAA, 0xBB]);
        assert_eq!((h.map(|h| h.header_len), es), (Some(9), &[0xAA, 0xBB][..]));
    }
}

#[cfg(test)]
mod dup_tests {
    use super::*;

    #[test]
    fn a_discontinuity_packet_is_never_a_duplicate() {
        let payload = [7u8; 20];
        let pk = |discontinuity| Packet {
            pusi: true,
            pid: 0x100,
            cc: 3,
            has_payload: true,
            discontinuity,
            random_access: false,
            pcr: None,
            payload: &payload,
        };
        let mut g = DupGuard::default();
        assert!(!g.is_dup(&pk(false)));
        assert!(!g.is_dup(&pk(true)), "same counter and payload, but the stream restarts here");
        assert!(g.is_dup(&pk(false)), "the discontinuity packet is the new reference");
    }

    #[test]
    fn an_adaptation_only_discontinuity_resets_the_duplicate_history() {
        let payload = [7u8; 20];
        let pk = |has_payload, discontinuity| Packet {
            pusi: true,
            pid: 0x100,
            cc: 3,
            has_payload,
            discontinuity,
            random_access: false,
            pcr: None,
            payload: if has_payload { &payload } else { &[] },
        };
        let mut g = DupGuard::default();
        assert!(!g.is_dup(&pk(true, false)));
        assert!(!g.is_dup(&pk(false, true)), "adaptation-only packets are never dropped");
        assert!(!g.is_dup(&pk(true, false)), "payload A with CC=3 after the restart is new");
        assert!(g.is_dup(&pk(true, false)), "a real repeat is still dropped");
    }
}
