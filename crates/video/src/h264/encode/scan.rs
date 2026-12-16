//! A cheap whole-clip pre-scan: what each frame of a clip costs, measured before the clip is encoded, for one-pass
//! rate control to plan its bits over the whole clip (see [`FrameScan`]).

use super::lookahead::{self, LowRes};
use super::{EncoderConfig, Error, GopRule, Nv12Frame, P010Frame, YuvFrame, YuvFrame16, ratecontrol, uses_tree};

/// The most entries a scan keeps. Past it, neighbouring entries are merged in pairs (each then covers twice as many
/// frames), so a scan of any length holds at most this many numbers: one entry a frame up to 72 minutes at 30 frames
/// a second, one per two frames up to 2.4 hours, and so on.
const MAX_ENTRIES: usize = 1 << 17;

/// What a whole-clip pre-scan found each frame of a clip costs, for one-pass bitrate-targeted rate control
/// ([`RateControl::Cbr`](super::RateControl::Cbr) and [`RateControl::Vbr`](super::RateControl::Vbr) with
/// [`Pass::Single`](super::Pass::Single)) to plan its bits over the whole clip.
///
/// One pass alone cannot know, when it codes the start of a clip, whether the scenes after it are easier or harder:
/// it spreads its bits about evenly over every few seconds, so a clip that turns hard later is coded too finely at
/// its start and too coarsely at its end, and one that turns easy the other way round. With a scan it keeps bits back
/// for the hard scenes that come later and does not overspend on early hard scenes when easier ones follow, and still
/// lands on its target bitrate. (Two passes do this better still, at about twice the encoding time.)
///
/// Feed every frame of the clip to [`FrameScan::push`] (or the push matching the frame type you encode with) in the
/// order you will encode them, then give the scan to [`Encoder::set_scan`](super::Encoder::set_scan) before the first
/// frame and encode as usual. The scan measures each frame on a half-resolution luma copy (its intra cost and its
/// cost predicted from the frame before), a small fraction of the time encoding takes, and keeps only the copy of the
/// last frame and one number per frame (fewer for very long clips: see the crate README). It places the I frames
/// where the encoder will (every `keyint` frames and, with `scenecut`, at scene cuts), so a scene whose I frames
/// take most of its bits, such as a still picture, is planned their share.
///
/// ```no_run
/// use craft_video::h264::{Encoder, EncoderConfig, FrameScan, RateControl, YuvFrame};
/// # fn frames() -> Vec<(Vec<u8>, Vec<u8>, Vec<u8>)> { Vec::new() }
/// let mut cfg = EncoderConfig::new(1920, 1080, 25, 1);
/// cfg.rate = RateControl::Vbr { target_kbps: 8_000, max_kbps: 12_000 };
/// let mut scan = FrameScan::new(&cfg)?;
/// for (y, u, v) in frames() {
///     scan.push(&YuvFrame { y: &y, u: &u, v: &v, y_stride: 1920, uv_stride: 960 })?;
/// }
/// let mut enc = Encoder::new(cfg)?;
/// enc.set_scan(&scan)?;
/// for (i, (y, u, v)) in frames().into_iter().enumerate() {
///     let _packets = enc.encode(&YuvFrame { y: &y, u: &u, v: &v, y_stride: 1920, uv_stride: 960 }, i as i64)?;
/// }
/// let _rest = enc.flush();
/// # Ok::<(), craft_video::h264::Error>(())
/// ```
#[derive(Clone)]
pub struct FrameScan {
    width: usize,
    height: usize,
    bit_depth: u8,
    /// Where the encoder places its IDR frames.
    gop: GopRule,
    /// Every frame is an I frame.
    intra_only: bool,
    /// The rate model prices an I frame by its content, what the frame after it costs predicted from it (the
    /// macroblock tree's presets).
    by_content: bool,
    /// The half-resolution luma of the frame pushed last.
    prev: Option<LowRes>,
    /// The display number of the last IDR frame.
    last_idr: u64,
    /// An I frame's intra cost, until the frame after it gives its content.
    pending: Option<f64>,
    /// The summed weights of the frames of each entry (`span` frames each), and the open entry's sum and count.
    entries: Vec<f32>,
    span: u64,
    open: (f64, u64),
    frames: u64,
}

impl std::fmt::Debug for FrameScan {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FrameScan")
            .field("width", &self.width)
            .field("height", &self.height)
            .field("bit_depth", &self.bit_depth)
            .field("frames", &self.frames)
            .finish_non_exhaustive()
    }
}

/// The luma plane of one input picture.
#[derive(Clone, Copy)]
enum Luma<'a> {
    /// 8-bit samples.
    Eight(&'a [u8]),
    /// Samples at the bit depth, in the low bits.
    Deep(&'a [u16]),
    /// Samples at the bit depth, in the high bits (P010).
    High(&'a [u16]),
}

impl Luma<'_> {
    fn len(self) -> usize {
        match self {
            Luma::Eight(p) => p.len(),
            Luma::Deep(p) | Luma::High(p) => p.len(),
        }
    }
}

impl FrameScan {
    /// An empty scan for the pictures an encoder built from `cfg` takes (its size and bit depth). The same checks as
    /// [`EncoderConfig::level_idc`]: a configuration an encoder would reject gets its error here too.
    pub fn new(cfg: &EncoderConfig) -> Result<Self, Error> {
        cfg.level_idc()?;
        Ok(FrameScan {
            width: cfg.width as usize,
            height: cfg.height as usize,
            bit_depth: cfg.bit_depth,
            gop: GopRule::of(cfg),
            intra_only: cfg.intra_only,
            by_content: uses_tree(cfg),
            prev: None,
            last_idr: 0,
            pending: None,
            entries: Vec::new(),
            span: 1,
            open: (0.0, 0),
            frames: 0,
        })
    }

    /// The number of frames pushed.
    pub fn len(&self) -> u64 {
        self.frames
    }

    /// No frame has been pushed.
    pub fn is_empty(&self) -> bool {
        self.frames == 0
    }

    /// Measure the next frame of the clip, an 8-bit picture as [`Encoder::encode`](super::Encoder::encode) takes it.
    /// Only the luma plane is read: [`Error::BadFrame`] when it is smaller than the configured size (or its stride
    /// arithmetic would overflow).
    pub fn push(&mut self, frame: &YuvFrame) -> Result<(), Error> {
        self.push_luma(Luma::Eight(frame.y), frame.y_stride)
    }

    /// Measure the next frame, a picture at the configured bit depth as
    /// [`Encoder::encode16`](super::Encoder::encode16) takes it: [`Error::DeepInput`] for a scan of an 8-bit
    /// configuration, and the errors of [`Self::push`].
    pub fn push16(&mut self, frame: &YuvFrame16) -> Result<(), Error> {
        if self.bit_depth <= 8 {
            return Err(Error::DeepInput);
        }
        self.push_luma(Luma::Deep(frame.y), frame.y_stride)
    }

    /// Measure the next frame, an NV12 picture as [`Encoder::encode_nv12`](super::Encoder::encode_nv12) takes it, with
    /// the errors of [`Self::push`].
    pub fn push_nv12(&mut self, frame: &Nv12Frame) -> Result<(), Error> {
        self.push_luma(Luma::Eight(frame.y), frame.y_stride)
    }

    /// Measure the next frame, a P010 picture as [`Encoder::encode_p010`](super::Encoder::encode_p010) takes it, with
    /// the errors of [`Self::push16`].
    pub fn push_p010(&mut self, frame: &P010Frame) -> Result<(), Error> {
        if self.bit_depth <= 8 {
            return Err(Error::DeepInput);
        }
        self.push_luma(Luma::High(frame.y), frame.y_stride)
    }

    fn push_luma(&mut self, luma: Luma, stride: usize) -> Result<(), Error> {
        let cur = self.lowres(luma, stride)?;
        let cplx = lookahead::complexity(&cur, &self.prev.iter().collect::<Vec<_>>());
        self.prev = Some(cur);
        let display = self.frames;
        self.frames = self.frames.saturating_add(1);
        let (intra, inter) = (cplx.intra as f64, cplx.inter as f64);
        // A frame's weight is the term its size follows at one rate factor in the encoder's rate model: an I frame's
        // by its intra cost (and its content), any other's by its cost predicted from the frame before.
        if let Some(i) = self.pending.take() {
            self.record(ratecontrol::i_frame_term(i, Some(inter)));
        }
        let idr = self.gop.is_idr(display, display.saturating_sub(self.last_idr), cplx);
        if idr {
            self.last_idr = display;
        }
        if self.intra_only || (idr && !self.by_content) {
            self.record(ratecontrol::i_frame_term(intra, None));
        } else if idr {
            self.pending = Some(intra);
        } else {
            self.record(ratecontrol::rate_term(inter));
        }
        Ok(())
    }

    /// Add one frame's weight, merging the entries in pairs when there are [`MAX_ENTRIES`].
    fn record(&mut self, weight: f64) {
        self.open.0 += weight;
        self.open.1 += 1;
        if self.open.1 < self.span {
            return;
        }
        self.entries.push(self.open.0 as f32);
        self.open = (0.0, 0);
        if self.entries.len() >= MAX_ENTRIES {
            self.entries = self.entries.chunks(2).map(|p| p.iter().sum()).collect();
            self.span = self.span.saturating_mul(2);
        }
    }

    /// The picture size the scan measures.
    pub(super) fn size(&self) -> (usize, usize) {
        (self.width, self.height)
    }

    /// The summed weights of each entry, the open one last, and how many frames an entry covers (the last one fewer).
    /// A last frame that is an I frame weighs its intra cost alone.
    pub(super) fn weights(&self) -> (Vec<f64>, u64) {
        let mut w: Vec<f64> = self.entries.iter().map(|&e| f64::from(e)).collect();
        let (mut sum, mut n) = self.open;
        if let Some(i) = self.pending {
            sum += ratecontrol::i_frame_term(i, None);
            n += 1;
        }
        if n > 0 {
            w.push(sum);
        }
        (w, self.span)
    }

    /// The half-resolution luma of a picture, as the encoder's lookahead makes it of the macroblock-aligned picture
    /// (the last column and row repeated): each sample the rounded mean of a 2x2 block, scaled to 8 bits.
    fn lowres(&self, luma: Luma, stride: usize) -> Result<LowRes, Error> {
        let (w, h) = (self.width, self.height);
        let fits = w > 0 && h > 0 && stride >= w && stride.checked_mul(h - 1).and_then(|n| n.checked_add(w)).is_some_and(|n| luma.len() >= n);
        if !fits {
            return Err(Error::BadFrame);
        }
        let bits = u32::from(self.bit_depth).clamp(8, 16);
        let shift = match luma {
            Luma::Eight(_) => 0,
            Luma::Deep(_) | Luma::High(_) => bits - 8,
        };
        let max = (1u32 << bits) - 1;
        let sample = |x: usize, y: usize| -> u32 {
            let i = y.min(h - 1) * stride + x.min(w - 1);
            match luma {
                Luma::Eight(p) => p.get(i).map_or(0, |&s| u32::from(s)),
                Luma::Deep(p) => p.get(i).map_or(0, |&s| u32::from(s).min(max)),
                Luma::High(p) => p.get(i).map_or(0, |&s| u32::from(s) >> (16 - bits)),
            }
        };
        let (lw, lh) = (w.div_ceil(16) * 8, h.div_ceil(16) * 8);
        let mut data = vec![0u8; lw * lh];
        let row = |y: usize, out: &mut [u8]| {
            for (x, o) in out.iter_mut().enumerate() {
                let s = sample(2 * x, 2 * y) + sample(2 * x + 1, 2 * y) + sample(2 * x, 2 * y + 1) + sample(2 * x + 1, 2 * y + 1);
                *o = ((s + (2 << shift)) >> (2 + shift)).min(255) as u8;
            }
        };
        #[cfg(feature = "threads")]
        {
            use rayon::prelude::*;
            data.par_chunks_mut(lw).enumerate().for_each(|(y, r)| row(y, r));
        }
        #[cfg(not(feature = "threads"))]
        for (y, r) in data.chunks_mut(lw).enumerate() {
            row(y, r);
        }
        Ok(LowRes { w: lw, h: lh, data })
    }
}

#[cfg(test)]
mod tests {
    use super::ratecontrol::{PlanCap, ScanPlan};
    use super::*;

    /// A scan longer than [`MAX_ENTRIES`] frames keeps at most that many entries and still sums every frame's weight.
    #[test]
    fn a_long_scan_merges_its_entries_and_keeps_their_sum() {
        let cfg = EncoderConfig::new(16, 16, 25, 1);
        let mut scan = FrameScan::new(&cfg).unwrap_or_else(|e| panic!("{e}"));
        let n = 2 * MAX_ENTRIES as u64 + 5;
        for k in 0..n {
            scan.record((k % 7) as f64 + 1.0);
        }
        scan.frames = n;
        let (w, span) = scan.weights();
        assert!(w.len() <= MAX_ENTRIES && span == 4, "{} entries of {span} frames", w.len());
        let want: f64 = (0..n).map(|k| (k % 7) as f64 + 1.0).sum();
        let got: f64 = w.iter().sum();
        assert!((got / want - 1.0).abs() < 1e-4, "{got} against {want}");
        assert_eq!(scan.len(), n);
    }

    /// A costly last frame among the few left over after the entries were merged is planned about the budget it gets
    /// from the plan of every frame's own weight: the last entry counts as the frames it holds, not as a full one.
    /// (The spread over a second falls on whole entries in the one plan and on frames in the other: within a tenth.)
    #[test]
    fn a_merged_scan_plans_a_costly_last_frame_like_an_unmerged_one() {
        const FPS: u32 = 25;
        const CALM: f64 = 1_000.0;
        let mut calm = FrameScan::new(&EncoderConfig::new(16, 16, FPS, 1)).unwrap_or_else(|e| panic!("{e}"));
        let full = 2 * MAX_ENTRIES + 4;
        for _ in 0..full {
            calm.record(CALM);
        }
        for tail in 1..4 {
            let mut each = vec![CALM; full + tail];
            each[full + tail - 1] = 50.0 * CALM;
            let mut scan = calm.clone();
            for &w in &each[full..] {
                scan.record(w);
            }
            let (merged, span) = scan.weights();
            assert!(span == 4 && merged.len() == full / 4 + 1, "{tail} frames over: {} entries of {span} frames", merged.len());
            let frames = each.len() as u64;
            // the buffer of VBR with a maximum of 1.35 times the target: two seconds at that rate
            for cap in [None, Some(PlanCap { rate: 1.35, size: 2.0 * 1.35 * f64::from(FPS) })] {
                let last = |weights: &[f64], span: u64| {
                    let plan = ScanPlan::new(weights, span, frames, f64::from(FPS), cap).unwrap_or_else(|| panic!("no plan"));
                    plan.before(frames as f64) - plan.before((frames - 1) as f64)
                };
                let (got, want) = (last(&merged, span), last(&each, 1));
                assert!((got / want - 1.0).abs() < 0.1, "{tail} frames over, {cap:?}: {got:.3} budgets for the last frame against {want:.3}");
            }
        }
    }

    /// A scan may be read while its last frame is an IDR frame whose content only the next frame gives: reading the
    /// weights changes nothing, and after that frame they are, and the plan is, those of a scan that was never read. With
    /// an entry for each frame, and with entries of two frames that the IDR frame opens or completes.
    #[test]
    fn a_scan_read_at_a_pending_idr_goes_on_as_if_it_had_not_been_read() {
        let mut cfg = EncoderConfig::new(32, 32, 25, 1);
        cfg.keyint = 4;
        cfg.scenecut = false;
        // planned at two frames a second, so that the spread over a second leaves each frame a budget of its own
        let plan = |scan: &FrameScan| {
            let (weights, span) = scan.weights();
            let plan = ScanPlan::new(&weights, span, scan.len(), 2.0, None).unwrap_or_else(|| panic!("no plan at {} frames", scan.len()));
            (weights, span, (0..=4).map(|k| plan.before((scan.len() - k) as f64)).collect::<Vec<f64>>())
        };
        for before in [0, MAX_ENTRIES, MAX_ENTRIES + 1] {
            let scan = |read: bool| {
                let mut scan = FrameScan::new(&cfg).unwrap_or_else(|e| panic!("{e}"));
                for _ in 0..before {
                    scan.record(1_000.0);
                }
                scan.frames = before as u64;
                // an IDR frame, three P frames, the IDR frame read at and the frame after it
                for t in 0..6usize {
                    let y: Vec<u8> = (0..32 * 32).map(|i| ((i % 32) * 7 + (i / 32) * 5 + (i * 31 + t * 17) % 11) as u8).collect();
                    scan.push_luma(Luma::Eight(&y), 32).unwrap_or_else(|e| panic!("{e}"));
                    if read && t == 4 {
                        assert!(scan.pending.is_some(), "{before} frames before: the IDR frame waits for the next one");
                        assert!(plan(&scan) == plan(&scan), "{before} frames before: read twice");
                    }
                }
                plan(&scan)
            };
            let (read, whole) = (scan(true), scan(false));
            assert_eq!((read.1, read.2), (whole.1, whole.2), "{before} frames before: the budgets planned for the last frames");
            assert!(read.0 == whole.0, "{before} frames before: the weights");
        }
    }
}
