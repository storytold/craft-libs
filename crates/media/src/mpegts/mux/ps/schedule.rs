//! Which packet goes next, and when: the multiplexing model of the program stream writer.
//!
//! Each stream's next PES packet is planned from its queue: it continues the unit in progress and
//! takes the units after it while the packet has room, the stream's buffer can take them, and the
//! rules below allow. A packet may start when every byte in it is within `max_delay` of its
//! decoding time and its stream's buffer has room for it once the units due by then are decoded.
//! Of the packets that can start earliest, the one whose first unit decodes first goes; a packet
//! whose pack would end after that decoding time is an error.

use std::io::Write;

use super::bytes::{self, PADDING_FIXED, PES_FIXED, PSTD_EXTENSION, PesHeader};
use super::{CLOCK_PER_TICK, Codec, Error, MAX_PTS_INTERVAL, MAX_SCR_INTERVAL, Muxer, PackContent, PackInfo, PackSize, Result, StreamState};

/// Most units a packet may start: the frame count of an audio sub-stream header is one byte.
const MAX_STARTS: usize = 255;

/// The next PES packet of a stream.
struct Plan {
    /// Queue index of the last unit with bytes in the packet, and how many bytes it gives.
    last: usize,
    last_take: usize,
    /// Elementary stream bytes in the packet.
    es: usize,
    /// Queue index of the unit whose timestamps the header carries.
    coded: Option<usize>,
    /// Units starting in the packet, and the offset of the first in the elementary stream bytes.
    starts: usize,
    first_start: usize,
    /// The header carries the P-STD buffer size.
    size_field: bool,
    /// The pack carries the system header.
    system_header: bool,
    /// Bytes of the sub-stream header.
    sub: usize,
    /// Earliest SCR (27 MHz): the delay limit of the last unit, and room in the buffer.
    release: i64,
    /// Decoding time (27 MHz) of the first unit: the pack's last byte must be in by then.
    deadline: i64,
}

/// Bytes of the timestamps a unit's packet header carries: PTS, or PTS and DTS.
fn timestamp_len(pts: i64, dts: i64) -> usize {
    if pts == dts { 5 } else { 10 }
}

impl<W: Write> Muxer<W> {
    /// The earliest SCR of the next pack: the last pack has arrived whole.
    pub(super) fn next_scr(&self) -> i64 {
        self.last.map_or(0, |(scr, size)| scr + self.ticks(size))
    }

    /// Writes every pack that later frames cannot change: while finishing, all of them.
    pub(super) fn pump(&mut self) -> Result<()> {
        loop {
            let Some((i, plan, t)) = self.choose()? else { return Ok(()) };
            // a frame still to come has a DTS of at least the largest so far minus max_delay, so
            // it cannot be sent before that minus max_delay, nor compete with this pack
            let horizon = self.max_dts.map_or(i64::MIN, |m| (m - 2 * i64::from(self.max_delay)) * CLOCK_PER_TICK);
            if !self.finishing && t + self.ticks(self.pack_size.bytes() as usize) >= horizon {
                return Ok(());
            }
            self.fill_gap(t)?;
            let t = t.max(self.next_scr());
            let starts_caller_pack = self.streams.get(i).and_then(|s| s.queue.front()).is_some_and(|u| u.sent == 0 && u.pack_before.is_some());
            if starts_caller_pack {
                self.write_caller_pack(i, plan.es, t)?;
            } else {
                self.write_packet(i, &plan, t)?;
            }
        }
    }

    /// The stream whose packet goes next, its plan and its SCR: of the packets that can start
    /// before the earliest one would have arrived, the one that decodes first (then the one that
    /// can start first, then the lowest stream index). A stream with frames whose next bytes
    /// cannot be in its buffer before they are decoded is late.
    fn choose(&self) -> Result<Option<(usize, Plan, i64)>> {
        let system_header = self.last.is_none();
        let floor = self.next_scr();
        let mut plans = Vec::with_capacity(self.streams.len());
        for (i, st) in self.streams.iter().enumerate() {
            let Some(first) = st.queue.front() else { continue };
            let Some(plan) = self.plan(i, system_header, usize::MAX) else { return Err(Error::Late { stream: i, dts: first.dts }) };
            let t = plan.release.max(floor);
            plans.push((i, plan, t));
        }
        let Some(earliest) = plans.iter().map(|p| p.2).min() else { return Ok(None) };
        let soon = earliest + self.ticks(self.pack_size.bytes() as usize);
        Ok(plans.into_iter().filter(|p| p.2 < soon).min_by_key(|p| (p.1.deadline, p.2, p.0)))
    }

    /// The next packet of stream `i`, of at most `limit` elementary stream bytes, in a pack with
    /// or without the system header.
    fn plan(&self, i: usize, system_header: bool, limit: usize) -> Option<Plan> {
        let st = self.streams.get(i)?;
        let first = st.queue.front()?;
        let buf = self.buffers.get(st.buffer)?;
        let size_field = buf.size_due;
        let sub = st.stream.sub_header_len();
        let fixed = PES_FIXED + if size_field { PSTD_EXTENSION } else { 0 } + sub;
        let room = self.room(system_header);
        let group = st.stream.codec.lpcm_sizes().map_or(1, |(_, g)| g);
        // half the buffer at most, so that the next packet finds room while this one is decoded,
        // and never more than fits once everything decoded before the first unit has left
        let deadline = first.dts * CLOCK_PER_TICK;
        let buffer_room = ((buf.size as usize) / 2).max(group).min((buf.size.saturating_sub(buf.held_from(deadline)) as usize).saturating_sub(sub));
        let cap = |ts: usize| {
            let c = room.saturating_sub(fixed + ts).min(buffer_room).min(limit);
            c - c % group
        };
        let mut p =
            Plan { last: 0, last_take: 0, es: 0, coded: None, starts: 0, first_start: 0, size_field, system_header, sub, release: 0, deadline };
        self.fill(st, &mut p, cap);
        if p.es == 0 {
            return None;
        }
        let last_dts = st.queue.get(p.last).map_or(first.dts, |u| u.dts);
        let by_delay = (last_dts - i64::from(self.max_delay)) * CLOCK_PER_TICK;
        let by_buffer = buf.room_at((sub + p.es) as u64)?;
        p.release = by_delay.max(by_buffer);
        Some(p)
    }

    /// Takes the units of `st` into `p` from the first, while there is room (`cap` gives it for
    /// the bytes of timestamps in the header) and the rules allow. A unit's timestamps go in the
    /// header of the packet that holds its anchor (the picture start code of a picture, the first
    /// byte of anything else), and only the first anchor of a packet has them: a unit whose
    /// anchor cannot be the packet's first, or join it, gives the bytes before its anchor only.
    fn fill(&self, st: &StreamState, p: &mut Plan, cap: impl Fn(usize) -> usize) {
        let Some(first_dts) = st.queue.front().map(|u| u.dts) else { return };
        let mut capacity = cap(0);
        for (k, u) in st.queue.iter().enumerate() {
            // a unit decoded much later than the first would hold the packet back
            if k > 0 && (u.pack_before.is_some() || u.dts - first_dts > i64::from(self.max_delay / 2)) {
                break;
            }
            let begin = if k == 0 { u.sent } else { 0 };
            let left = u.data.len() - begin;
            let mut allowed = left;
            if let Some(a) = u.anchor.checked_sub(begin) {
                let starts = match p.coded {
                    None => {
                        let c = cap(timestamp_len(u.pts, u.dts));
                        let fits = p.es + a < c;
                        if fits {
                            p.coded = Some(k);
                            capacity = c;
                        }
                        fits
                    }
                    Some(c) => p.es + a < capacity && p.starts < MAX_STARTS && !st.stream.codec.one_unit_per_packet() && self.may_join(st, k, c),
                };
                if starts {
                    if p.starts == 0 {
                        p.first_start = p.es + a;
                    }
                    p.starts += 1;
                } else {
                    allowed = a;
                }
            }
            let take = allowed.min(capacity.saturating_sub(p.es));
            if take > 0 {
                p.es += take;
                p.last = k;
                p.last_take = take;
            }
            if take < left {
                break;
            }
        }
    }

    /// Whether unit `k` of `st` may start in a packet that already starts unit `c` (whose
    /// timestamps it carries): the next coded PTS stays within 0.7 s of `c`'s.
    fn may_join(&self, st: &StreamState, k: usize, c: usize) -> bool {
        let (Some(u), Some(coded)) = (st.queue.get(k), st.queue.get(c)) else { return false };
        if u.pts.abs_diff(coded.pts) > MAX_PTS_INTERVAL as u64 {
            return false;
        }
        // the unit after `k` starts the next packet with timestamps
        match st.queue.get(k + 1) {
            Some(next) => next.pts.abs_diff(coded.pts) <= MAX_PTS_INTERVAL as u64,
            None => self.finishing,
        }
    }

    /// Padding packs until the SCR can step to `t` within [`MAX_SCR_INTERVAL`].
    fn fill_gap(&mut self, t: i64) -> Result<()> {
        while let Some((scr, _)) = self.last {
            if t - scr <= MAX_SCR_INTERVAL {
                break;
            }
            self.write_padding(scr + MAX_SCR_INTERVAL, false)?;
        }
        Ok(())
    }

    /// Writes a pack of padding at `scr`, with the system header when asked.
    pub(super) fn write_padding(&mut self, scr: i64, system_header: bool) -> Result<()> {
        self.pack.clear();
        bytes::pack_header(&mut self.pack, scr, self.mux_rate);
        if system_header {
            self.pack.extend_from_slice(&self.system_header);
        }
        if let PackSize::Fixed(_) = self.pack_size {
            let room = self.room(system_header);
            bytes::padding(&mut self.pack, room);
        }
        self.stats.padding_packs += 1;
        self.send(scr, PackContent::Padding)
    }

    /// Writes the caller pack of stream `i`'s next unit at `t` (after a pack with the system
    /// header if it is the first and has none), then the unit's first packet right after it,
    /// with at most `es` bytes so that it can go at once.
    fn write_caller_pack(&mut self, i: usize, es: usize, t: i64) -> Result<()> {
        let unit = self.streams.get_mut(i).and_then(|s| s.queue.front_mut());
        let Some((held, frame)) = unit.and_then(|u| Some((u.pack_before.take()?, u.frame))) else { return Err(Error::NoSuchStream(i)) };
        self.queued = self.queued.saturating_sub(held.data.len());
        let mut scr = t;
        if self.last.is_none() && !held.system_header {
            self.write_padding(scr, true)?;
            scr = self.next_scr();
        }
        self.pack.clear();
        bytes::pack_header(&mut self.pack, scr, self.mux_rate);
        if held.system_header {
            self.pack.extend_from_slice(&self.system_header);
        }
        self.pack.extend_from_slice(&held.data);
        self.stats.caller_packs += 1;
        self.send(scr, PackContent::Caller { stream: i, frame })?;
        // each stream's next packet states its buffer size again, so the part of the stream from
        // here on describes itself
        for b in &mut self.buffers {
            b.size_due = true;
        }
        let scr = self.next_scr();
        match self.plan(i, false, es) {
            Some(plan) => self.write_packet(i, &plan, scr.max(plan.release)),
            None => Ok(()),
        }
    }

    /// Writes stream `i`'s planned packet in a pack at `scr`.
    fn write_packet(&mut self, i: usize, p: &Plan, scr: i64) -> Result<()> {
        let missing = Error::NoSuchStream(i);
        let (Some(st), Some(first)) = (self.streams.get(i), self.streams.get(i).and_then(|s| s.queue.front())) else { return Err(missing) };
        let Some(buf) = self.buffers.get(st.buffer) else { return Err(missing) };
        let coded = p.coded.and_then(|c| st.queue.get(c));
        let mut header = PesHeader {
            stream_id: st.stream.stream_id(),
            length: 0,
            aligned: st.stream.sub_stream_id().is_none() && first.sent == 0,
            pts: coded.map(|u| u.pts),
            dts: coded.filter(|u| u.dts != u.pts).map(|u| u.dts),
            pstd: p.size_field.then_some((buf.kilobytes, buf.units)),
            stuffing: 0,
        };
        let pes = PES_FIXED + header.data_length() + p.sub + p.es;
        let used = bytes::PACK_HEADER + if p.system_header { self.system_header.len() } else { 0 } + pes;
        let mut padding = 0;
        if let PackSize::Fixed(size) = self.pack_size {
            let rest = (size as usize).saturating_sub(used);
            if rest >= PADDING_FIXED {
                padding = rest;
            } else {
                header.stuffing = rest.min(bytes::MAX_PES_STUFFING);
            }
        }
        let total = used + header.stuffing + padding;
        // the pack's last byte must be in before the first unit in it is decoded
        if scr + self.ticks(total.saturating_sub(9)) > p.deadline {
            return Err(Error::Late { stream: i, dts: first.dts });
        }
        header.length = u16::try_from(pes - 6 + header.stuffing).unwrap_or(u16::MAX);
        let content = PackContent::Stream {
            stream: i,
            first_frame: first.frame,
            last_frame: st.queue.get(p.last).map_or(first.frame, |u| u.frame),
            starts_with_frame: first.sent == 0 && first.frame_start,
        };
        self.pack.clear();
        bytes::pack_header(&mut self.pack, scr, self.mux_rate);
        if p.system_header {
            self.pack.extend_from_slice(&self.system_header);
        }
        header.write(&mut self.pack);
        let (sub, sub_len) = sub_header(st, p);
        self.pack.extend_from_slice(sub.get(..sub_len).unwrap_or(&[]));
        for (k, u) in st.queue.iter().enumerate().take(p.last + 1) {
            let begin = if k == 0 { u.sent } else { 0 };
            let end = if k == p.last { begin + p.last_take } else { u.data.len() };
            self.pack.extend_from_slice(u.data.get(begin..end).unwrap_or(&[]));
        }
        if padding > 0 {
            bytes::padding(&mut self.pack, padding);
        }
        self.send(scr, content)?;
        self.consume(i, p, scr);
        Ok(())
    }

    /// Moves the queue and the buffer model past a packet written at `scr`.
    fn consume(&mut self, i: usize, p: &Plan, scr: i64) {
        for b in &mut self.buffers {
            b.advance(scr);
        }
        let Some(st) = self.streams.get_mut(i) else { return };
        let Some(buf) = self.buffers.get_mut(st.buffer) else { return };
        if p.size_field {
            buf.size_due = false;
        }
        for k in 0..=p.last {
            let Some(u) = st.queue.get_mut(k) else { break };
            let begin = u.sent;
            let end = if k == p.last { begin + p.last_take } else { u.data.len() };
            let mut bytes = end - begin;
            if k == p.last {
                // the sub-stream header leaves the buffer with the packet's last unit
                bytes += p.sub;
            }
            buf.add(u.dts * CLOCK_PER_TICK, bytes as u64);
            u.sent = end;
        }
        while st.queue.front().is_some_and(|u| u.sent == u.data.len()) {
            if let Some(u) = st.queue.pop_front() {
                self.queued = self.queued.saturating_sub(u.data.len());
            }
        }
    }

    /// Writes the built pack at `scr` and records it.
    fn send(&mut self, scr: i64, content: PackContent) -> Result<()> {
        self.out.write_all(&self.pack)?;
        let size = self.pack.len();
        if self.record_packs {
            self.packs.push(PackInfo { offset: self.stats.bytes, size: size as u32, scr, content });
        }
        self.stats.bytes += size as u64;
        self.stats.packs += 1;
        self.last = Some((scr, size));
        Ok(())
    }
}

/// The private stream 1 sub-stream header of packet `p` of `st`, and its length: the id, and for
/// audio the frame count, the first access unit pointer (counted from its own last byte, 0 when no
/// frame starts) and the LPCM fields (the number of the first frame that starts, or of the next).
fn sub_header(st: &StreamState, p: &Plan) -> ([u8; 7], usize) {
    let mut h = [0u8; 7];
    let Some(id) = st.stream.sub_stream_id() else { return (h, 0) };
    h[0] = id;
    if p.sub < 4 {
        return (h, 1);
    }
    let pointer = if p.starts > 0 { p.first_start + p.sub - 3 } else { 0 };
    h[1] = p.starts as u8;
    h[2..4].copy_from_slice(&(pointer as u16).to_be_bytes());
    if let Codec::Lpcm(f) = st.stream.codec {
        let number = match st.queue.front() {
            Some(u) if p.starts > 0 && u.sent == 0 => u.number,
            Some(u) => u.number + 1,
            None => 0,
        };
        h[4..7].copy_from_slice(&bytes::lpcm_fields(number, f.bits, f.sample_rate, f.channels));
    }
    (h, p.sub)
}
