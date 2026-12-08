//! Which packet goes next, and when: the multiplexing model of the program stream writer.
//!
//! Each stream's next PES packet is planned from its queue: it continues the unit in progress and
//! takes the units after it while the packet has room, the stream's buffer can take them, and the
//! rules below allow. A packet may start when every byte in it is within `max_delay` of its
//! decoding time and its stream's buffer has room for it once the units due by then are decoded.
//! Of the packets that can start earliest, the one whose first unit decodes first goes, unless the
//! packet that can start first fits before it and leaves the packets that decode before its own in
//! time. A packet with a byte that would arrive after its unit's decoding time is an error.

use std::io::Write;

use super::bytes::{self, PACK_HEADER, PADDING_FIXED, PES_FIXED, PSTD_EXTENSION, PesHeader};
use super::{CLOCK_PER_TICK, Codec, Error, MAX_PTS_INTERVAL, MAX_SCR_INTERVAL, Muxer, PackContent, PackInfo, PackSize, Result, StreamState, Unit};

/// Most units a packet may start: the frame count of an audio sub-stream header is one byte.
const MAX_STARTS: usize = 255;

/// Which units a packet takes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Shape {
    /// As many as fit, in at most half the stream's buffer, so that the next packet finds room
    /// while this one is decoded.
    Packed,
    /// The first unit only, as much of it as the pack and the buffer hold: for when a packed
    /// packet would leave a unit late.
    Alone,
}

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
    /// Earliest SCR (27 MHz): the delay limit of its units, and room in the buffer.
    release: i64,
    /// Decoding time (27 MHz) of the first unit.
    deadline: i64,
    shape: Shape,
}

/// Where a planned packet's bytes go in its pack.
struct Layout {
    header: PesHeader,
    /// Bytes of the padding packet after the PES packet.
    padding: usize,
    /// Bytes in the pack.
    total: usize,
    /// Offset in the pack of the first elementary stream byte.
    es_at: usize,
}

/// A stream index, the plan of its next packet and the packet's SCR.
type Choice = (usize, Plan, i64);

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
            // its pack cannot start before that minus max_delay and a pack's time, nor compete
            // with this pack
            let horizon = self.max_dts.map_or(i64::MIN, |m| (m - 2 * i64::from(self.max_delay)) * CLOCK_PER_TICK);
            if !self.finishing && t + 2 * self.ticks(self.pack_size.bytes() as usize) >= horizon {
                return Ok(());
            }
            if self.starts_caller_pack(i) {
                self.write_caller_pack(i, &plan, t)?;
            } else {
                self.fill_gap(t)?;
                let t = t.max(self.next_scr());
                self.write_packet(i, &plan, t)?;
            }
        }
    }

    /// Stream `i`'s next packet starts a unit that carries a caller pack.
    fn starts_caller_pack(&self, i: usize) -> bool {
        self.streams.get(i).and_then(|s| s.queue.front()).is_some_and(|u| u.sent == 0 && u.pack_before.is_some())
    }

    /// The stream whose packet goes next, its plan and its SCR: of the packets that can start
    /// before the earliest one would have arrived, the one that decodes first (then the one that
    /// can start first, then the lowest stream index), or the one that can start first when it
    /// may go before (`goes_first`). A stream with frames whose next bytes cannot be in
    /// its buffer before they are decoded is late.
    fn choose(&self) -> Result<Option<Choice>> {
        let system_header = self.last.is_none();
        let floor = self.next_scr();
        let mut plans = Vec::with_capacity(self.streams.len());
        for (i, st) in self.streams.iter().enumerate() {
            let Some(first) = st.queue.front() else { continue };
            let Some(plan) = self.best_plan(i, system_header, floor) else { return Err(Error::Late { stream: i, dts: first.dts }) };
            let t = plan.release.max(floor);
            plans.push((i, plan, t));
        }
        let Some(earliest) = plans.iter().map(|p| p.2).min() else { return Ok(None) };
        let soon = earliest + self.ticks(self.pack_size.bytes() as usize);
        let by_deadline = plans.iter().enumerate().filter(|(_, p)| p.2 < soon).min_by_key(|(_, p)| (p.1.deadline, p.2, p.0)).map(|(n, _)| n);
        let by_start = plans.iter().enumerate().min_by_key(|(_, p)| (p.2, p.1.deadline, p.0)).map(|(n, _)| n);
        let pick = match (by_deadline, by_start) {
            (Some(d), Some(s)) if s != d && self.goes_first(&plans, s) => s,
            (Some(d), _) => d,
            _ => return Ok(None),
        };
        Ok(plans.into_iter().nth(pick))
    }

    /// Stream `i`'s next packet: a packed one, or its first unit alone when the packed one would
    /// leave a unit late even at its earliest and the lone one would not.
    fn best_plan(&self, i: usize, system_header: bool, floor: i64) -> Option<Plan> {
        let packed = self.plan(i, system_header, usize::MAX, Shape::Packed, false)?;
        if self.in_time(i, &packed, packed.release.max(floor)).is_some() {
            return Some(packed);
        }
        match self.plan(i, system_header, usize::MAX, Shape::Alone, false) {
            Some(alone) if self.in_time(i, &alone, alone.release.max(floor)).is_some() => Some(alone),
            _ => Some(packed),
        }
    }

    /// Whether the packet that can start first, `plans[s]`, may go before the one that decodes
    /// first: it fills time the link would otherwise leave idle, and every packet that decodes
    /// before it stays in time when they follow it in decoding order. Packets that share a
    /// buffer or start with a caller pack keep their order.
    fn goes_first(&self, plans: &[Choice], s: usize) -> bool {
        let Some((si, sp, st)) = plans.get(s) else { return false };
        let mut ahead: Vec<&Choice> = plans.iter().filter(|p| p.1.deadline < sp.deadline).collect();
        ahead.sort_by_key(|p| (p.1.deadline, p.2, p.0));
        let mut buffers = Vec::with_capacity(ahead.len() + 1);
        for i in std::iter::once(*si).chain(ahead.iter().map(|p| p.0)) {
            let Some(buffer) = self.streams.get(i).map(|x| x.buffer) else { return false };
            if buffers.contains(&buffer) || self.starts_caller_pack(i) {
                return false;
            }
            buffers.push(buffer);
        }
        let Some(mut end) = self.in_time(*si, sp, *st) else { return false };
        for (i, p, _) in ahead {
            // no pack after the first carries the system header
            let Some(next) = self.plan(*i, false, usize::MAX, p.shape, false) else { return false };
            match self.in_time(*i, &next, next.release.max(end)) {
                Some(e) => end = e,
                None => return false,
            }
        }
        true
    }

    /// When the pack of plan `p` of stream `i` at `scr` has arrived, if every unit in it is in
    /// time: no byte arrives after its unit's decoding time, and what the packet leaves of its
    /// first unit can still arrive in time in the next pack.
    fn in_time(&self, i: usize, p: &Plan, scr: i64) -> Option<i64> {
        let st = self.streams.get(i)?;
        let at = self.layout(st, p)?;
        if self.late(st, p, &at, scr).is_some() {
            return None;
        }
        let end = scr + self.ticks(at.total);
        let first = st.queue.front()?;
        let rest = if p.last == 0 { (first.data.len() - first.sent).saturating_sub(p.last_take) } else { 0 };
        // the next pack holds a pack header and a PES header at least
        (rest == 0 || end + self.ticks(PACK_HEADER + PES_FIXED + rest - 9) <= p.deadline).then_some(end)
    }

    /// The next packet of stream `i`, of at most `limit` elementary stream bytes, in a pack with
    /// or without the system header; `restate` gives it the P-STD buffer size.
    fn plan(&self, i: usize, system_header: bool, limit: usize, shape: Shape, restate: bool) -> Option<Plan> {
        let st = self.streams.get(i)?;
        let first = st.queue.front()?;
        let buf = self.buffers.get(st.buffer)?;
        let size_field = buf.size_due || restate;
        let sub = st.stream.sub_header_len();
        let fixed = PES_FIXED + if size_field { PSTD_EXTENSION } else { 0 } + sub;
        let room = self.room(system_header);
        let group = st.stream.codec.lpcm_sizes().map_or(1, |(_, g)| g);
        // never more than fits once everything decoded before the first unit has left, and in a
        // packed packet half the buffer at most
        let deadline = first.dts * CLOCK_PER_TICK;
        let free = (buf.size.saturating_sub(buf.held_from(deadline)) as usize).saturating_sub(sub);
        let buffer_room = match shape {
            Shape::Packed => ((buf.size as usize) / 2).max(group).min(free),
            Shape::Alone => free,
        };
        let cap = |ts: usize| {
            let c = room.saturating_sub(fixed + ts).min(buffer_room).min(limit);
            c - c % group
        };
        let mut p = Plan {
            last: 0,
            last_take: 0,
            es: 0,
            coded: None,
            starts: 0,
            first_start: 0,
            size_field,
            system_header,
            sub,
            release: 0,
            deadline,
            shape,
        };
        self.fill(st, &mut p, cap);
        if p.es == 0 {
            return None;
        }
        let at = self.layout(st, &p)?;
        p.release = self.by_delay(st, &p, &at).max(buf.room_at((sub + p.es) as u64)?);
        Some(p)
    }

    /// The earliest SCR at which no byte of plan `p` of `st` arrives more than `max_delay`
    /// before its unit's decoding time: byte i of a pack arrives i - 8 byte times after the SCR
    /// (H.222.0 equation 2-21), so a unit's first byte in the packet is the one that counts.
    fn by_delay(&self, st: &StreamState, p: &Plan, at: &Layout) -> i64 {
        let mut start = at.es_at;
        let mut release = i64::MIN;
        for (u, _, n) in pieces(st, p) {
            if n > 0 {
                // rounded down, so the byte never arrives early
                let ahead = (start.saturating_sub(8) as u64).saturating_mul(540_000) / u64::from(self.mux_rate);
                release = release.max((u.dts - i64::from(self.max_delay)) * CLOCK_PER_TICK - ahead as i64);
            }
            start += n;
        }
        release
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
            if k > 0 && (p.shape == Shape::Alone || u.pack_before.is_some() || u.dts - first_dts > i64::from(self.max_delay / 2)) {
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
    /// timestamps it carries). A decoder derives its time from `c`'s and the durations of the
    /// units between (H.222.0 §2.5.2.3), so it must follow them without a gap; and the next
    /// coded PTS stays within 0.7 s of `c`'s.
    fn may_join(&self, st: &StreamState, k: usize, c: usize) -> bool {
        let (Some(u), Some(coded)) = (st.queue.get(k), st.queue.get(c)) else { return false };
        if u.pts.abs_diff(coded.pts) > MAX_PTS_INTERVAL as u64 || !follows(st, c, k) {
            return false;
        }
        // the unit after `k` starts the next packet with timestamps
        match st.queue.get(k + 1) {
            Some(next) => next.pts.abs_diff(coded.pts) <= MAX_PTS_INTERVAL as u64,
            None => self.finishing,
        }
    }

    /// Bytes of a padding pack.
    fn padding_size(&self, system_header: bool) -> usize {
        match self.pack_size {
            PackSize::Fixed(n) => n as usize,
            PackSize::Max(_) => PACK_HEADER + if system_header { self.system_header.len() } else { 0 },
        }
    }

    /// Padding packs until the SCR can step to `t` within [`MAX_SCR_INTERVAL`], each one ending
    /// by `t` when the interval from the pack before allows, so that the pack at `t` can go then.
    fn fill_gap(&mut self, t: i64) -> Result<()> {
        let size = self.padding_size(false);
        while let Some((scr, _)) = self.last {
            if t - scr <= MAX_SCR_INTERVAL {
                break;
            }
            let at = (t - self.ticks(size)).min(scr + MAX_SCR_INTERVAL).max(self.next_scr());
            self.write_padding(at, false)?;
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
        self.send(scr, PackContent::Padding)?;
        self.stats.padding_packs += 1;
        Ok(())
    }

    /// Writes the caller pack of stream `i`'s next unit (after a pack with the system header if it
    /// is the first and has none), ending by `t` when the packs before allow, then the unit's first
    /// packet, of at most the bytes of `plan`, at `t` or as soon after as it can go. When that
    /// packet would be late, neither is written.
    fn write_caller_pack(&mut self, i: usize, plan: &Plan, t: i64) -> Result<()> {
        let Some(held) = self.streams.get(i).and_then(|s| s.queue.front()).and_then(|u| u.pack_before.as_ref()) else {
            return Err(Error::NoSuchStream(i));
        };
        let lead = (self.last.is_none() && !held.system_header).then(|| self.ticks(self.padding_size(true)));
        let caller = self.ticks(PACK_HEADER + if held.system_header { self.system_header.len() } else { 0 } + held.data.len());
        let start = (t - caller - lead.unwrap_or(0)).max(self.next_scr());
        self.fill_gap(start)?;
        let start = start.max(self.next_scr());
        // the packet after the caller pack states its buffer size again
        let target = self.plan(i, false, plan.es, plan.shape, true);
        let target_scr = target.as_ref().map(|p| p.release.max(start + lead.unwrap_or(0) + caller));
        if let (Some(p), Some(scr), Some(st)) = (&target, target_scr, self.streams.get(i)) {
            let late = self.layout(st, p).and_then(|at| self.late(st, p, &at, scr));
            if let Some(dts) = late {
                return Err(Error::Late { stream: i, dts });
            }
        }
        let unit = self.streams.get_mut(i).and_then(|s| s.queue.front_mut());
        let Some((held, frame)) = unit.and_then(|u| Some((u.pack_before.take()?, u.frame))) else { return Err(Error::NoSuchStream(i)) };
        self.queued = self.queued.saturating_sub(held.data.len());
        let mut scr = start;
        if lead.is_some() {
            self.write_padding(scr, true)?;
            scr = self.next_scr();
        }
        self.pack.clear();
        bytes::pack_header(&mut self.pack, scr, self.mux_rate);
        if held.system_header {
            self.pack.extend_from_slice(&self.system_header);
        }
        self.pack.extend_from_slice(&held.data);
        self.send(scr, PackContent::Caller { stream: i, frame })?;
        self.stats.caller_packs += 1;
        // each stream's next packet states its buffer size again, so the part of the stream from
        // here on describes itself
        for b in &mut self.buffers {
            b.size_due = true;
        }
        match (target, target_scr) {
            (Some(p), Some(scr)) => self.write_packet(i, &p, scr.max(self.next_scr())),
            _ => Ok(()),
        }
    }

    /// The header, padding and size of the pack of plan `p` of `st`.
    fn layout(&self, st: &StreamState, p: &Plan) -> Option<Layout> {
        let first = st.queue.front()?;
        let buf = self.buffers.get(st.buffer)?;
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
        let used = PACK_HEADER + if p.system_header { self.system_header.len() } else { 0 } + pes;
        let mut padding = 0;
        if let PackSize::Fixed(size) = self.pack_size {
            let rest = (size as usize).saturating_sub(used);
            if rest >= PADDING_FIXED {
                padding = rest;
            } else {
                header.stuffing = rest.min(bytes::MAX_PES_STUFFING);
            }
        }
        header.length = u16::try_from(pes - 6 + header.stuffing).unwrap_or(u16::MAX);
        let total = used + header.stuffing + padding;
        Some(Layout { es_at: used + header.stuffing - p.es, header, padding, total })
    }

    /// The DTS of the first unit of plan `p` of `st` with a byte that would arrive after its
    /// decoding time in a pack at `scr`. Byte i of a pack arrives i - 8 byte times after the SCR,
    /// whose base ends in byte 8 (H.222.0 equation 2-21), so a unit's last byte in the packet is
    /// the one that counts.
    fn late(&self, st: &StreamState, p: &Plan, at: &Layout, scr: i64) -> Option<i64> {
        let mut end = at.es_at;
        for (u, _, n) in pieces(st, p) {
            end += n;
            if n > 0 && scr + self.ticks(end.saturating_sub(9)) > u.dts * CLOCK_PER_TICK {
                return Some(u.dts);
            }
        }
        None
    }

    /// Writes stream `i`'s planned packet in a pack at `scr`.
    fn write_packet(&mut self, i: usize, p: &Plan, scr: i64) -> Result<()> {
        let missing = Error::NoSuchStream(i);
        let Some(st) = self.streams.get(i) else { return Err(missing) };
        let (Some(first), Some(at)) = (st.queue.front(), self.layout(st, p)) else { return Err(missing) };
        // every byte must be in its buffer by its unit's decoding time
        if let Some(dts) = self.late(st, p, &at, scr) {
            return Err(Error::Late { stream: i, dts });
        }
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
        at.header.write(&mut self.pack);
        let (sub, sub_len) = sub_header(st, p);
        self.pack.extend_from_slice(sub.get(..sub_len).unwrap_or(&[]));
        for (u, begin, n) in pieces(st, p) {
            self.pack.extend_from_slice(u.data.get(begin..begin + n).unwrap_or(&[]));
        }
        if at.padding > 0 {
            bytes::padding(&mut self.pack, at.padding);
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

    /// Writes the built pack at `scr` and records it. When the output fails, it may now end
    /// inside the pack, so nothing more is written to it.
    fn send(&mut self, scr: i64, content: PackContent) -> Result<()> {
        if let Err(e) = self.out.write_all(&self.pack) {
            self.failed = true;
            return Err(e.into());
        }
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

/// The units with bytes in plan `p` of `st`: each with the offset of its first byte there and the
/// number of its bytes in the packet.
fn pieces<'a>(st: &'a StreamState, p: &Plan) -> impl Iterator<Item = (&'a Unit, usize, usize)> {
    let (last, last_take) = (p.last, p.last_take);
    st.queue.iter().enumerate().take(last + 1).map(move |(k, u)| {
        let begin = if k == 0 { u.sent } else { 0 };
        (u, begin, if k == last { last_take } else { u.data.len() - begin })
    })
}

/// Whether unit `k` of `st` starts where the units from `c` to it end: their durations, at one
/// sampling rate, add up to the step from `c`'s PTS to `k`'s, within a 90 kHz tick.
fn follows(st: &StreamState, c: usize, k: usize) -> bool {
    let mut samples = 0u64;
    let mut rate = None;
    for u in st.queue.iter().skip(c).take(k.saturating_sub(c)) {
        let Some((n, r)) = u.duration else { return false };
        if rate.is_some_and(|x| x != r) {
            return false;
        }
        rate = Some(r);
        samples += u64::from(n);
    }
    let (Some(r), Some(a), Some(b)) = (rate, st.queue.get(c), st.queue.get(k)) else { return false };
    let r = i128::from(r);
    (i128::from(b.pts - a.pts) * r - i128::from(samples) * 90_000).abs() <= r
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
