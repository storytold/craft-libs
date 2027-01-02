//! AC-3 and E-AC-3 in Matroska. Timestamps locate blocks on a coarse grid.
//! Syncframes, not differences between timestamps, count the samples between them.
use super::{MAX_PACKET_FRAMES, Src, ac3, io_error, matroska, rescale_round};
use crate::{AudioError, Result};
use craft_media::ByteSource;

pub(super) struct Timing {
    pub spans: Vec<Span>,
    pub frames: u64,
    pub has_short_frames: bool,
    pub has_primary: bool,
}

pub(super) struct Span {
    pub start: u64,
    pub front: u32,
    pub back: u32,
}

/// Read only headers, including any bytes restored by header stripping. As for MP4,
/// bound the header walk even for a packet of dependent syncframes alone.
/// `Ok(None)`: the packet cannot be timed by its syncframes. A failed read is an error, not
/// untimeable audio: the source may only not have loaded yet (`WouldBlock`).
fn count(src: &Src<'_>, prefix: &[u8], s: &matroska::Sample, rate: u32, short: &mut bool) -> Result<Option<u64>> {
    let Some(len) = prefix.len().checked_add(s.size as usize) else { return Ok(None) };
    let mut pos = 0;
    let mut frames = 0;
    for _ in 0..4096 {
        let mut bytes = [0; 8];
        if len - pos < bytes.len() {
            return Ok(None);
        }
        let n = prefix.len().saturating_sub(pos).min(bytes.len());
        if n > 0 {
            bytes[..n].copy_from_slice(&prefix[pos..pos + n]);
        }
        if n < bytes.len() {
            let stored = pos + n - prefix.len();
            let Some(at) = s.offset.checked_add(stored as u64) else { return Ok(None) };
            src.read_at(at, &mut bytes[n..]).map_err(io_error)?;
        }
        let Ok(h) = ac3::parse_header(&bytes) else { return Ok(None) };
        if h.sample_rate != rate || h.frame_bytes < bytes.len() || h.frame_bytes > len - pos {
            return Ok(None);
        }
        if h.is_primary() {
            frames += h.samples() as u64;
            *short |= h.blocks < 6;
        }
        pos += h.frame_bytes;
        if pos == len {
            return Ok((frames <= MAX_PACKET_FRAMES).then_some(frames));
        }
    }
    Ok(None)
}

/// The track's syncframe timing, built once at open. `Ok(None)`: its timing is not one this
/// reads (a header that does not parse, packet lengths that do not match), and the caller
/// keeps the timestamp-based reader. Errors reading the source are returned, as for MP4.
pub(super) fn index(src: &Src<'_>, t: &matroska::Track, rate: u32, tag_ns: Option<u64>) -> Result<Option<Timing>> {
    let mut spans = Vec::new();
    spans.try_reserve_exact(t.samples.len()).map_err(|_| AudioError::TooLarge("AC-3 packet index".into()))?;
    let prefix = t.frame_prefix(0);
    let mut has_short_frames = false;
    let mut frames = 0u64;
    let mut decoded = 0u64;
    let mut budget = src.size();
    let rate64 = u64::from(rate);
    for block in t.samples.chunk_by(|a, b| a.block_offset == b.block_offset) {
        let first = spans.len();
        let mut total = 0;
        let mut ticks = 0u64;
        for s in block {
            let Some(rest) = budget.checked_sub(u64::from(s.size).max(prefix.len() as u64)) else { return Ok(None) };
            budget = rest;
            let Some(n) = count(src, &prefix, s, rate, &mut has_short_frames)? else { return Ok(None) };
            total += n;
            ticks = ticks.saturating_add(s.duration);
            // Temporarily store the packet length until the block's end is known.
            spans.push(Span { start: n, front: 0, back: 0 });
        }
        decoded += total;
        let padding = t.block_padding_ns(first).unwrap_or(0);
        let discard = rescale_round(padding.unsigned_abs(), 1_000_000_000, rate64).min(total);
        let base = frames;
        let mut offset = 0;
        for span in &mut spans[first..] {
            let n = span.start;
            span.start = frames;
            // DiscardPadding covers the block once, even if it crosses lace boundaries.
            let distance = if padding < 0 { offset } else { total - offset - n };
            let cut = discard.saturating_sub(distance).min(n);
            if padding < 0 {
                span.front = cut as u32;
            } else {
                span.back = cut as u32;
            }
            frames += n - cut;
            offset += n;
        }
        if spans.len() == t.samples.len() {
            // DiscardPadding is not part of any presented duration (RFC 9559), and
            // `frames` already excludes it. A shorter duration therefore only caps
            // the end, measured from where that duration starts, so padding is
            // never taken off twice. Compare at the duration's own resolution.
            let (num, mut den) = t.timebase;
            let Some(mut scale) = rate64.checked_mul(num) else { return Ok(None) };
            // (samples the duration describes, where in `frames` they start, how many of
            // its first samples come before that start, whether it is a track-level tag
            // that can be stale)
            let (measured, from, lead, tagged) = if ticks == 0
                && let Some(ns) = tag_ns
            {
                // A track DURATION tag is the presentation: from the first sample
                // after CodecDelay, without padding.
                let Some(ns_per_tick) = num.checked_mul(1_000_000_000).and_then(|n| n.checked_div(den)) else { return Ok(None) };
                let delay = rescale_round(t.codec_delay_ns, ns_per_tick, 1);
                let Ok(delay) = i64::try_from(delay) else { return Ok(None) };
                let origin = t.samples[0].pts.saturating_add(delay);
                // Only tick-aligned tags have the same rounding ambiguity as
                // BlockDuration. Keep finer end times in nanoseconds.
                let elapsed = ns.saturating_sub((origin.max(0) as u64).saturating_mul(ns_per_tick));
                if elapsed.is_multiple_of(ns_per_tick) {
                    let Some(whole) = elapsed.checked_div(ns_per_tick) else { return Ok(None) };
                    ticks = whole;
                } else {
                    ticks = elapsed;
                    scale = rate64;
                    den = 1_000_000_000;
                }
                let skip = rescale_round(t.codec_delay_ns, 1_000_000_000, rate64);
                (frames.saturating_sub(skip), skip, 0, true)
            } else {
                // BlockDuration spans this block's stored samples from its first one,
                // so its front padding comes first and is not presented. Either
                // reading of it, with or without the padding, ends no later than the
                // padding-adjusted count.
                let front = if padding < 0 { discard } else { 0 };
                (total, base, front, false)
            };
            let expected = rescale_round(measured, scale, den);
            if ticks > 0 && ticks < expected {
                let end = from.saturating_add(rescale_round(ticks, den, scale).saturating_sub(lead));
                // A tag ending before the final block is stale. A BlockDuration
                // shorter than its front padding leaves nothing of the block.
                if end > base {
                    frames = frames.min(end);
                } else if !tagged {
                    frames = base;
                }
            }
        }
    }
    Ok((!spans.is_empty()).then_some(Timing { spans, frames, has_short_frames, has_primary: decoded != 0 }))
}
