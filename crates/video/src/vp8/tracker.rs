//! Header-state tracking: the state between frames that decides whether a frame can be left
//! out, kept without decoding any pixels (see [`HeaderTracker`]).

use crate::vp8::boolcoder::{BoolContext, BoolDecoder};
use crate::vp8::error::{Error, Result, ensure};
use crate::vp8::header::{EntropyContext, FrameHeader, FrameTag, LfDeltas, Segmentation, read_header};

/// The frame-header state a [`crate::vp8::Decoder`] carries from frame to frame — segmentation
/// adjustments, loop-filter deltas and the entropy probability context, plus whether a usable
/// last reference frame exists — without the reconstructed pixels.
///
/// The disposable-frame prediction is stateful: [`crate::vp8::Decoder::is_disposable`]
/// boolean-decodes the next frame's first partition against the current segmentation,
/// loop-filter and probability state, so a sample alone is not enough to answer it. A caller
/// that does not decode with this crate (for example hardware-decoder catch-up, which must skip
/// disposable frames before handing them to the hardware) keeps one tracker per stream instead:
///
/// - before decoding a frame, ask [`HeaderTracker::is_disposable`];
/// - after a frame was decoded successfully, call [`HeaderTracker::observe`] with it, in decode
///   order.
///
/// The tracker reads each observed frame's header with the same machinery the decoder uses, and
/// applies the same transitions (key-frame reset, saved-probability restore when
/// `refresh_entropy_probs` is 0, reference refresh), so its answers match the decoder's. It does
/// not track the per-macroblock segment map, the reference-frame sign biases, or the golden /
/// altref buffers: the header parser never reads them, and a disposable frame by construction
/// does not update the segment map.
#[derive(Clone, Debug, Default)]
pub struct HeaderTracker {
    ctx: EntropyContext,
    seg: Segmentation,
    lf: LfDeltas,
    /// Whether a successfully decoded frame has refreshed the last reference frame (a key frame
    /// always does), i.e. the decoder would have a `refs[0]`.
    has_reference: bool,
}

impl HeaderTracker {
    /// A fresh tracker, as `Decoder::new`: no frame observed yet.
    pub fn new() -> HeaderTracker {
        HeaderTracker::default()
    }

    /// Forget everything, back to the fresh state of [`HeaderTracker::new`]. The next frame must
    /// be a key frame before any frame can be observed successfully or judged disposable.
    pub fn reset(&mut self) {
        *self = HeaderTracker::new();
    }

    /// Whether leaving `frame` out, decoded next, would change no other picture — the same
    /// question (and the same answer) as [`crate::vp8::Decoder::is_disposable`] asked at the
    /// same point in the stream. Only the frame header is read, against a copy of the tracked
    /// state: this never mutates the tracker, and a `false` answer leaves the caller free to
    /// decode the frame and then [`observe`](HeaderTracker::observe) it as usual. (A frame
    /// judged disposable leaves the tracked state unchanged whether it is observed or not, so
    /// skipping both the decode and the observe is also correct.)
    pub fn is_disposable(&self, frame: &[u8]) -> bool {
        probe_disposable(&self.seg, &self.lf, &self.ctx, self.has_reference, frame)
    }

    /// Advance the tracked state by one frame, exactly as the decoder does after successfully
    /// decoding that sample: a key frame first resets the probability context and the segment /
    /// loop-filter adjustments, the frame header is read against the tracked state, the saved
    /// probabilities are restored when the frame does not refresh them, and a last-reference
    /// refresh is remembered.
    ///
    /// Call this only for frames that were decoded successfully, in decode order. If it returns
    /// an error (a malformed or truncated header, or an inter frame before any key frame was
    /// observed) the tracked state is unchanged.
    pub fn observe(&mut self, frame: &[u8]) -> Result<()> {
        // Read the header against copies and commit only on success, so an error cannot leave
        // half-updated probabilities or segmentation behind.
        let mut parsed = parse_against(self.seg, self.lf, self.ctx.clone(), self.has_reference, frame)?;
        restore_saved_probs(&mut parsed.ctx, parsed.saved.take());
        self.seg = parsed.seg;
        self.lf = parsed.lf;
        self.ctx = parsed.ctx;
        if parsed.header.refresh_last {
            self.has_reference = true;
        }
        Ok(())
    }
}

/// One frame's parsed header against a tracked state, without committing it: the fields a
/// hardware decoder's picture-parameter and IQ-matrix buffers are filled from, plus the
/// bool-coder state at the end of the header (where macroblock decoding resumes). `ctx` is
/// the probability state this frame's own updates produce — the values in effect while it
/// decodes; a frame that does not refresh the entropy probabilities restores the previous
/// ones only afterwards, in [`HeaderTracker::observe`].
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct HeaderSnapshot {
    pub tag: FrameTag,
    pub header: FrameHeader,
    /// Segmentation adjustments after this frame's header (carried to the next frame).
    pub seg: Segmentation,
    /// Loop-filter deltas after this frame's header.
    pub lf: LfDeltas,
    /// Entropy probabilities in effect for this frame only; [`HeaderTracker::observe`]
    /// restores the carried ones when `refresh_entropy_probs` is 0.
    pub ctx: EntropyContext,
    /// Bool-coder state at the end of the compressed header.
    pub bool_context: BoolContext,
    /// Bits consumed in the first partition, the macroblock data's bit offset.
    pub bit_offset: usize,
}

impl HeaderTracker {
    /// Parse `frame`'s header against the tracked state and return everything a hardware
    /// decoder needs to decode it, without advancing the tracker: the caller hands the
    /// frame to the hardware and calls [`observe`](Self::observe) only after it decoded
    /// successfully (or never, for a frame it skips). Errors exactly where `observe`
    /// errors, and a failed snapshot leaves the tracker unchanged.
    pub fn snapshot(&self, frame: &[u8]) -> Result<HeaderSnapshot> {
        let parsed = parse_against(self.seg, self.lf, self.ctx.clone(), self.has_reference, frame)?;
        Ok(HeaderSnapshot {
            tag: parsed.tag,
            header: parsed.header,
            seg: parsed.seg,
            lf: parsed.lf,
            ctx: parsed.ctx,
            bool_context: parsed.bool_context,
            bit_offset: parsed.bit_offset,
        })
    }
}

/// One header parsed against copies of a tracked state: the tag, the parsed fields, the
/// resulting segmentation/loop-filter/probability state (`ctx` before any saved-probability
/// restore), and the bool-coder state at the end of the header. Shared by `observe` (which
/// restores and commits it) and `snapshot` (which only reads it), so the two can never
/// disagree about what a frame's header says or where it may be rejected.
struct ParsedHeader {
    tag: FrameTag,
    header: FrameHeader,
    seg: Segmentation,
    lf: LfDeltas,
    ctx: EntropyContext,
    saved: Option<EntropyContext>,
    bool_context: BoolContext,
    bit_offset: usize,
}

fn parse_against(seg: Segmentation, lf: LfDeltas, ctx: EntropyContext, has_reference: bool, frame: &[u8]) -> Result<ParsedHeader> {
    let tag = FrameTag::parse(frame)?;
    ensure!(tag.first_part_size > 0, "empty first partition");
    if tag.key_frame {
        ensure!(tag.width > 0 && tag.height > 0, "key frame of size {}x{}", tag.width, tag.height);
    } else if !has_reference {
        return Err(Error::MissingReference("inter frame before the first key frame".into()));
    }
    let first_start = tag.header_len;
    let first_end = first_start.saturating_add(tag.first_part_size);
    ensure!(first_end <= frame.len(), "first partition ({} bytes) runs past the frame ({} bytes)", tag.first_part_size, frame.len());
    let (mut seg, mut lf, mut ctx) = (seg, lf, ctx);
    if tag.key_frame {
        reset_for_key_frame(&mut seg, &mut lf, &mut ctx);
    }
    let mut d = BoolDecoder::new(&frame[first_start..first_end]);
    let mut saved = None;
    let header = read_header(&mut d, tag.key_frame, &mut seg, &mut lf, &mut ctx, &mut saved);
    ensure!(!d.overrun(), "truncated first partition header");
    Ok(ParsedHeader { tag, header, seg, lf, ctx, saved, bool_context: d.context(), bit_offset: d.bit_offset() })
}

/// The disposable-frame question against an explicit header state: an inter frame that refreshes
/// and copies no reference buffer, does not update the segment map, and leaves the probabilities,
/// segment data and loop filter deltas as they are (or keeps its probability updates to itself).
/// Shared by [`HeaderTracker::is_disposable`] and [`crate::vp8::Decoder::is_disposable`], so the
/// two can never disagree about the predicate itself.
pub(crate) fn probe_disposable(seg: &Segmentation, lf: &LfDeltas, ctx: &EntropyContext, has_reference: bool, frame: &[u8]) -> bool {
    let Ok(tag) = FrameTag::parse(frame) else { return false };
    if tag.key_frame || !has_reference {
        return false;
    }
    let Some(first) = frame.get(tag.header_len..tag.header_len.saturating_add(tag.first_part_size)) else { return false };
    let mut d = BoolDecoder::new(first);
    let (mut new_seg, mut new_lf, mut new_ctx, mut saved) = (*seg, *lf, ctx.clone(), None);
    let h = read_header(&mut d, false, &mut new_seg, &mut new_lf, &mut new_ctx, &mut saved);
    let refs_untouched = !h.refresh_golden && !h.refresh_altref && !h.refresh_last && h.copy_to_golden == 0 && h.copy_to_altref == 0;
    let probs_kept = !h.refresh_entropy || new_ctx == *ctx;
    let segments_kept = !new_seg.update_map && new_seg.absolute == seg.absolute && new_seg.quant == seg.quant && new_seg.lf_level == seg.lf_level;
    let deltas_kept = new_lf.ref_deltas == lf.ref_deltas && new_lf.mode_deltas == lf.mode_deltas;
    refs_untouched && probs_kept && segments_kept && deltas_kept
}

/// The persistent header state a key frame restarts from (9.3, 9.4, 13.4): default
/// probabilities, no segment feature updates and no loop-filter deltas. The per-frame fields
/// that every header rewrites (segment / loop-filter `enabled`, the segment map values) are not
/// touched here. Shared by [`HeaderTracker::observe`] and the decoder's key-frame setup.
pub(crate) fn reset_for_key_frame(seg: &mut Segmentation, lf: &mut LfDeltas, ctx: &mut EntropyContext) {
    *ctx = EntropyContext::default();
    seg.absolute = false;
    seg.quant = [0; 4];
    seg.lf_level = [0; 4];
    lf.ref_deltas = [0; 4];
    lf.mode_deltas = [0; 4];
}

/// Put back the probabilities from before a frame whose header did not refresh them
/// (`refresh_entropy_probs` 0): the frame used its own updates, later frames use the old ones.
pub(crate) fn restore_saved_probs(ctx: &mut EntropyContext, saved: Option<EntropyContext>) {
    if let Some(s) = saved {
        *ctx = s;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tag(key_frame: bool, first_part_size: u32) -> [u8; 3] {
        let v = u32::from(!key_frame) | (1 << 4) | (first_part_size << 5);
        [v as u8, (v >> 8) as u8, (v >> 16) as u8]
    }

    #[test]
    fn snapshot_refuses_inter_before_key_and_truncated_partitions() {
        let tracker = HeaderTracker::new();
        // an inter frame with no reference observed yet
        let mut inter = tag(false, 4).to_vec();
        inter.resize(7, 0xFF);
        assert!(tracker.snapshot(&inter).is_err());
        // a key frame whose first partition runs past the frame
        let mut key = tag(true, 100).to_vec();
        key.extend_from_slice(&[0x9d, 0x01, 0x2a, 64, 0, 0, 48, 0]);
        key.resize(20, 0xFF);
        assert!(tracker.snapshot(&key).is_err());
        // a key frame whose partition fits the frame but not its own header: the bool
        // decoder runs past the partition end, and snapshot and observe refuse it alike
        let mut short = tag(true, 4).to_vec();
        short.extend_from_slice(&[0x9d, 0x01, 0x2a, 64, 0, 0, 48, 0]);
        short.resize(14, 0xFF);
        assert!(tracker.snapshot(&short).is_err());
        let mut tracker = HeaderTracker::new();
        assert!(tracker.observe(&short).is_err());
        assert!(tracker.snapshot(&short).is_err());
        // a failed snapshot leaves the tracker untouched: the same answers again
        assert!(tracker.snapshot(&inter).is_err());
        assert!(!tracker.is_disposable(&inter));
    }
}
