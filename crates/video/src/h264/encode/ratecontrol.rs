//! Frame-level rate control: constant QP, constant quality (CRF-like), 1-pass ABR with VBV, and 2-pass VBR.

use crate::h264::encode::buffer::Costs;
use crate::h264::encode::lookahead::Complexity;
use crate::h264::encode::nal::SliceType;

pub fn qp2qscale(qp: f64) -> f64 {
    0.85 * 2f64.powf((qp - 12.0) / 6.0)
}
pub fn qscale2qp(q: f64) -> f64 {
    12.0 + 6.0 * (q / 0.85).log2()
}

const QCOMP: f64 = 0.6;

fn type_idx(t: SliceType) -> usize {
    match t {
        SliceType::I => 0,
        SliceType::P => 1,
        SliceType::B => 2,
    }
}

/// Relative qscale factor per frame type index (I frames finer, B frames coarser).
const TYPE_FACTOR: [f64; 3] = [1.0 / 1.4, 1.0, 1.3];

fn type_factor(t: SliceType) -> f64 {
    TYPE_FACTOR[type_idx(t)]
}

/// The rate model's coefficients (bits ≈ coef · cplx / qscale) per frame type before a frame of the type is coded,
/// and the proportions kept between them while a type is unobserved. Measured on natural 1080p footage and
/// synthetic sources at 4 to 25 Mbit/s: I and P frames come out near 1 (0.6 to 1.8), B frames far below
/// (0.02 to 0.5 on natural footage, up to 1.1 on synthetic sources).
const INITIAL_COEF: [f64; 3] = [1.0, 1.0, 0.3];

/// 1-pass ABR: how many times the complexity of the virtual history's frames a frame must have for the rate model
/// to start over with it. Black and plain cards are this far below any picture, and of two scenes only one with
/// hardly any detail is this far below the other.
const START_OVER_RATIO: f64 = 8.0;

/// Statistics of one frame from the first pass.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FrameStat {
    pub slice_type: SliceType,
    pub qscale: f64,
    pub bits: u64,
    pub cplx: f64,
}

/// First-pass statistics, serialisable as text.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PassStats {
    pub frames: Vec<FrameStat>,
    pub fps: f64,
}

impl PassStats {
    pub fn to_text(&self) -> String {
        let mut s = format!("h264enc-pass1 fps={}\n", self.fps);
        for f in &self.frames {
            let t = match f.slice_type {
                SliceType::I => 'I',
                SliceType::P => 'P',
                SliceType::B => 'B',
            };
            s.push_str(&format!("{t} {} {} {}\n", f.qscale, f.bits, f.cplx));
        }
        s
    }
    pub fn from_text(text: &str) -> Option<PassStats> {
        let mut lines = text.lines();
        let head = lines.next()?;
        let fps: f64 = head.strip_prefix("h264enc-pass1 fps=")?.trim().parse().ok()?;
        if !fps.is_finite() || fps <= 0.0 {
            return None;
        }
        let mut frames = Vec::new();
        for l in lines {
            let mut it = l.split_whitespace();
            let t = match it.next()? {
                "I" => SliceType::I,
                "P" => SliceType::P,
                "B" => SliceType::B,
                _ => return None,
            };
            let qscale: f64 = it.next()?.parse().ok()?;
            if !qscale.is_finite() || qscale <= 0.0 {
                return None;
            }
            frames.push(FrameStat { slice_type: t, qscale, bits: it.next()?.parse().ok()?, cplx: it.next()?.parse().ok()? });
        }
        Some(PassStats { frames, fps })
    }
}

#[derive(Clone, Debug)]
pub enum RcKind {
    Qp(u8),
    Crf(f32),
    Abr { kbps: u32 },
    TwoPass { kbps: u32, plan: Vec<f64>, planned_bits: Vec<f64>, planned_total: f64, remaining_bits: Vec<f64> },
}

pub struct RateControl {
    kind: RcKind,
    fps: f64,
    /// bits ≈ coef * cplx / qscale per frame type.
    coef: [f64; 3],
    coef_n: [u32; 3],
    total_bits: f64,
    frames: u64,
    sum_s: f64,
    // VBV
    vbv_max_bits_per_frame: f64,
    vbv_size: f64,
    vbv_fill: f64,
    pub pass1: Vec<FrameStat>,
    model_done: f64,
    inflight: std::collections::VecDeque<f64>,
    last_q: f64,
    /// Virtual history for 1-pass ABR: (frame count, complexity of one virtual frame), fixed at the first frame
    /// the rate model started with, and that frame's place in coding order (see `start_over`).
    prior: Option<(f64, f64)>,
    model_from: u64,
    /// Frames planned by `frame_qp`: ahead of `frames` while the B-frames of a mini-GOP, planned together, are coded.
    planned: u64,
    /// 1-pass ABR: the rate-model terms (`coef · cplx^QCOMP / type_factor`) of the recently coded P and B frames,
    /// averaged per type, and how many frames of each type have been coded (indexed like `coef`; I unused).
    type_s: [f64; 3],
    type_n: [u32; 3],
    /// 1-pass ABR: B-frames per P frame among the inter frames of a GOP, the distance between IDR frames, and how
    /// many inter frames pay back what an I frame takes beyond an even share (its GOP, at most a second of frames).
    b_per_p: f64,
    keyint: f64,
    payback: f64,
    /// 1-pass ABR: how many frames' budgets the last I frame and the last P frame took beyond an even share, as
    /// far as the rate model expects a frame of their type to; the inter frames coded since that I frame; and the
    /// I frame's rate-model term and real excess, to re-estimate its expected share once P and B frames are measured.
    i_excess: f64,
    p_excess: f64,
    gop_inter: f64,
    gop_i: (f64, f64),
    /// Lowest QPY constant quality may reach: 0, or -QpBdOffset above 8 bits.
    pub qp_min: f64,
    /// Average rate-model term of the frames coded in about the last second (all types).
    recent_s: f64,
    recent_n: f64,
    /// Type and measured `bits · qscale / cplx` of the frame coded last.
    last_c: Option<(usize, f64)>,
    /// Predicted sizes of the frames that have a QP and are not coded yet (the rest of a batch of B-frames).
    vbv_pending: std::collections::VecDeque<f64>,
    /// Complexity of the frame each type's coefficient was last measured on.
    coef_cplx: [f64; 3],
}

/// Conservative VBV coefficients (I, P, B) for the first frames of a busier picture.
const STALE_FLOOR_COEF: [f64; 3] = [1.6, 1.4, 1.2];

impl RateControl {
    /// Use the last measured complexity for this frame type, including across `start_over`.
    fn stale(&self, ti: usize, cplx: f64) -> bool {
        let last_cplx = self.coef_cplx[ti];
        last_cplx > 0.0 && cplx > 4.0 * last_cplx
    }

    /// `keyint` is the distance between IDR frames and `bframes` the number of B-frames coded before each P frame.
    pub fn new(kind: RcKind, fps: f64, vbv_maxrate_kbps: Option<u32>, vbv_buf_kbits: Option<u32>, keyint: u32, bframes: u8) -> Self {
        let max = vbv_maxrate_kbps.map_or(0.0, |k| k as f64 * 1000.0 / fps);
        let size = vbv_buf_kbits.map_or(0.0, |k| k as f64 * 1000.0);
        // The `keyint - 1` inter frames of a GOP are coded as runs of `bframes` B-frames and a P frame, and the next
        // IDR ends the last run early with a P frame too: a GOP that is not a whole number of runs holds fewer
        // B-frames per P frame than `bframes`, and a GOP of 2 frames holds none.
        let inter = keyint.max(1) - 1;
        let p = inter.div_ceil(u32::from(bframes) + 1);
        let b_per_p = if p > 0 { f64::from(inter - p) / f64::from(p) } else { 0.0 };
        RateControl {
            kind,
            fps,
            coef: INITIAL_COEF,
            coef_n: [0; 3],
            total_bits: 0.0,
            frames: 0,
            sum_s: 0.0,
            vbv_max_bits_per_frame: max,
            vbv_size: size,
            vbv_fill: size * 0.9,
            pass1: Vec::new(),
            model_done: 0.0,
            inflight: std::collections::VecDeque::new(),
            last_q: 0.0,
            prior: None,
            model_from: 0,
            planned: 0,
            type_s: [0.0; 3],
            type_n: [0; 3],
            b_per_p,
            keyint: f64::from(keyint.max(1)),
            payback: f64::from(inter).min(fps),
            i_excess: 0.0,
            p_excess: 0.0,
            gop_inter: 0.0,
            gop_i: (0.0, 0.0),
            qp_min: 0.0,
            recent_s: 0.0,
            recent_n: 0.0,
            last_c: None,
            vbv_pending: std::collections::VecDeque::new(),
            coef_cplx: [0.0; 3],
        }
    }

    /// The average rate-model term of a frame of type index `k`; before the first of that type, the model's
    /// guess for a frame of complexity `c0`.
    fn type_term(&self, k: usize, c0: f64) -> f64 {
        if self.type_n[k] > 0 { self.type_s[k] } else { self.coef[k] * c0.powf(QCOMP) / TYPE_FACTOR[k] }
    }

    /// The average rate-model term of an inter frame: P and B frames in the proportion a GOP codes them.
    fn inter_term(&self, c0: f64) -> f64 {
        (self.type_term(1, c0) + self.b_per_p * self.type_term(2, c0)) / (self.b_per_p + 1.0)
    }

    /// The current GOP's I frame's excess, in frames' budgets: as the rate model expects it, its term against
    /// the average frame of a GOP (the I frame and `keyint - 1` inter frames of the average P/B mix), but no more
    /// than the frame really took. A share it left unspent is not handed to the frames after it: the model's share
    /// is only as good as its guess of what each frame type costs. Nor is it more than the frames that pay it back
    /// have: next to inter frames that cost almost nothing (black, a still) the model expects nearly the whole
    /// GOP's bits of the I frame, and what `payback` frames' budgets do not cover counts as spent.
    fn excess_of_i(&self, c0: f64) -> f64 {
        let (term, over) = self.gop_i;
        let mean = (term + (self.keyint - 1.0) * self.inter_term(c0)) / self.keyint;
        let model = if mean > 0.0 && mean.is_finite() { term / mean - 1.0 } else { 0.0 };
        model.min(over).min(self.payback).max(0.0)
    }

    /// How many frames' budgets the bits spent so far may be ahead of an even spread when a frame of type `t` is
    /// planned: what the inter frames have not yet paid back of their I frame's excess, and before a B-frame,
    /// the excess of the P frame coded just before it. A new I or P frame comes after the frames that pay back the
    /// last one, so what they did not pay back counts as spent.
    fn lead(&self, t: SliceType) -> f64 {
        let i = if self.payback >= 1.0 { self.i_excess * (1.0 - self.gop_inter / self.payback).max(0.0) } else { 0.0 };
        match t {
            SliceType::I => 0.0,
            SliceType::P => i,
            SliceType::B => i + self.p_excess,
        }
    }

    /// Plan a second pass from first-pass statistics.
    pub fn plan_two_pass(stats: &PassStats, kbps: u32) -> RcKind {
        let n = stats.frames.len().max(1);
        let target = kbps as f64 * 1000.0 * n as f64 / stats.fps;
        let c: Vec<f64> = stats.frames.iter().map(|f| (f.bits as f64 * f.qscale).max(1.0)).collect();
        let qs = |rf: f64| -> Vec<f64> {
            stats
                .frames
                .iter()
                .zip(&c)
                .map(|(f, &ci)| (rf * ci.powf(1.0 - QCOMP) * type_factor(f.slice_type)).clamp(qp2qscale(0.0), qp2qscale(51.0)))
                .collect()
        };
        let bits_for = |q: &[f64]| -> f64 { stats.frames.iter().zip(q).map(|(f, &qi)| f.bits as f64 * f.qscale / qi).sum() };
        // bisection on log(rf)
        let (mut lo, mut hi) = (-30.0f64, 30.0f64);
        for _ in 0..100 {
            let mid = 0.5 * (lo + hi);
            if bits_for(&qs(mid.exp())) > target {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        let plan = qs((0.5 * (lo + hi)).exp());
        let planned_bits: Vec<f64> = stats.frames.iter().zip(&plan).map(|(f, &q)| f.bits as f64 * f.qscale / q).collect();
        let planned_total = planned_bits.iter().sum();
        // `remaining_bits[i]` is the inclusive suffix for frame `i`; retain an
        // empty suffix so callers can index it without a special case.
        let mut remaining_bits = vec![0.0; planned_bits.len() + 1];
        for i in (0..planned_bits.len()).rev() {
            remaining_bits[i] = remaining_bits[i + 1] + planned_bits[i];
        }
        RcKind::TwoPass { kbps, plan, planned_bits, planned_total, remaining_bits }
    }

    /// 1-pass ABR: forget what the frames coded so far taught the rate model, and let the next frame set the virtual
    /// history as the first one did. After an opening that is all but empty (black, a plain card) they say nothing
    /// about the picture that follows: their sizes are headers and skipped macroblocks, so the model took that
    /// picture, often a whole IDR, for nearly free as well, and planned several seconds' bits for it. The bits
    /// spent so far, and those left unspent, still count in the overflow correction, as do those of the B-frames
    /// planned before that picture and not yet coded.
    fn start_over(&mut self) {
        self.coef = INITIAL_COEF;
        self.coef_n = [0; 3];
        self.type_n = [0; 3];
        self.sum_s = 0.0;
        self.prior = None;
        self.model_from = self.planned;
    }

    /// Choose the frame QP (fractional) for frame `index` (display order) of `t` with lookahead complexity `cplx`.
    pub fn frame_qp(&mut self, t: SliceType, cplx: f64, index_in_coding_order: usize) -> f64 {
        let ti = type_idx(t);
        let cplx = cplx.max(1.0);
        if self.prior.is_some_and(|(_, c0)| cplx > START_OVER_RATIO * c0) {
            self.start_over();
        }
        self.planned += 1;
        let qp = match &self.kind {
            RcKind::Qp(q) => {
                let q = *q as f64;
                return if t == SliceType::B { (q + 2.0).min(51.0) } else { q };
            }
            RcKind::Crf(c) => {
                let c = *c as f64;
                return (c + match t {
                    SliceType::I => -2.0,
                    SliceType::P => 0.0,
                    SliceType::B => 1.5,
                })
                .clamp(self.qp_min, 51.0);
            }
            RcKind::Abr { kbps } => {
                let bpf = *kbps as f64 * 1000.0 / self.fps;
                // rate factor so that past frames at this rf would have hit the target
                let s_here = self.coef[ti] * cplx.powf(QCOMP) / type_factor(t);
                // Virtual history of one second of inter frames so the first I frame gets a realistic share of the
                // budget instead of a single frame's worth. A virtual frame costs what the P and B frames cost on
                // average, mixed as the GOP structure codes them: the frames of each type coded so far, or before the
                // first of a type, a frame of half the first frame's complexity under the current model. Re-estimated
                // every frame: the initial guess of `coef` can be several times off, and a history frozen at that
                // guess starves the opening second of bits. Pricing every virtual frame as a P frame did that too:
                // with B-frames, most inter frames cost a fraction of a P frame.
                let fps = self.fps;
                let (pn0, c0) = *self.prior.get_or_insert_with(|| (fps.max(1.0), if t == SliceType::I { 0.5 * cplx } else { cplx }));
                let per_frame = self.inter_term(c0);
                let coded = self.frames.saturating_sub(self.model_from) as f64;
                let fade = (1.0 - coded / pn0).max(0.0);
                let (pn, ps) = (pn0 * fade, pn0 * fade * per_frame);
                let s = self.sum_s + s_here + ps;
                let wanted = bpf * (coded + 1.0 + pn);
                let mut rf = s / wanted;
                // A quarter second of bits: with a longer horizon the correction is so weak that a short clip
                // that starts over target never pays the excess back (+10..14% on 2 s of high motion at 1 s).
                // Never shorter than one frame's budget: at a low frame rate the horizon would be a fraction of a
                // frame and the correction would overshoot in the other direction every frame.
                let abr_buffer = (bpf * self.fps.max(1.0) * 0.25).max(bpf);
                // Measured against a spread that follows the GOP, not an even one: an I frame takes several frames'
                // budgets and the inter frames after it pay that back over its GOP (at most a second), and a P frame
                // takes more than the B-frames coded after it. Against an even spread, the I frame's share read as
                // overspending and starved the frames right after it, and the P frame's did the same to its B-frames.
                let expected = bpf * (self.frames as f64 + self.lead(t));
                let overflow = (1.0 + (self.total_bits - expected) / abr_buffer).clamp(0.5, 2.0);
                rf *= overflow;
                // With a maximum rate the average may not be chased past it: far under the average (after a long
                // stretch of empty picture) the terms above ask for many times the maximum, the VBV buffer runs
                // empty and stays empty, and every frame gets whatever one frame interval refills, an I frame no
                // more than a B frame. So a frame like the recent ones costs at most the maximum rate's share while
                // the buffer is half full or fuller, and down to half of that as it empties, which settles the
                // buffer at half full with the stream at the maximum rate. This holds for CBR (whose maximum is its
                // target, with a one-second buffer) as well as VBR. Not before a full second is coded: until
                // then the first I frame dominates the recent average, which would hold every clip's opening back.
                if self.vbv_max_bits_per_frame > 0.0 && self.vbv_size > 0.0 && self.recent_n >= self.fps.max(1.0) {
                    let share = (0.5 + self.vbv_fill / self.vbv_size).min(1.0);
                    rf = rf.max(self.recent_s / (self.vbv_max_bits_per_frame * share));
                }
                let q = rf * cplx.powf(1.0 - QCOMP) * type_factor(t);
                qscale2qp(q)
            }
            RcKind::TwoPass { kbps, plan, planned_bits, planned_total, remaining_bits } => {
                // Closed-loop second pass: `m` measures how far real frame sizes deviate from the first-pass model
                // (bits ∝ 1/qscale) at the qscales actually used; the remaining plan is rescaled so its predicted
                // size fits the remaining budget.
                let i = index_in_coding_order.min(plan.len().saturating_sub(1));
                let bpf = *kbps as f64 * 1000.0 / self.fps;
                let target_total = *planned_total;
                let smooth = 0.5 * bpf * self.fps.max(1.0);
                let m = ((self.total_bits + smooth) / (self.model_done + smooth)).clamp(0.3, 3.0);
                let inflight: f64 = self.inflight.iter().sum();
                let remaining_plan = remaining_bits[i];
                let remaining_budget = (target_total - self.total_bits - m * inflight).max(0.05 * remaining_plan.max(1.0));
                let f = (m * remaining_plan / remaining_budget).clamp(0.25, 4.0);
                let q = plan[i] * f;
                self.inflight.push_back(planned_bits[i] * plan[i] / q);
                qscale2qp(q)
            }
        };
        let mut qp = qp.clamp(1.0, 51.0);
        // VBV: make sure the predicted frame size fits in the buffer.
        if self.vbv_size > 0.0 {
            // What the frames of this batch that already have a QP will take is not in `vbv_fill` yet.
            let fill = (self.vbv_fill - self.vbv_pending.iter().sum::<f64>()).max(0.0);
            // Use a conservative floor until a busier picture has supplied a measurement for this frame type.
            let stale = self.stale(ti, cplx);
            // When the coefficient is stale, use the last frame's measurement, scaled by the ratio between the two
            // frame types, if that is higher. Keep fresh coefficients: I frames use intra complexity and P and B
            // frames use inter complexity, so on a still picture the last P frame's coefficient overprices a keyframe.
            const TYPE_RATIO: [f64; 3] = [1.2, 1.0, 0.85];
            let borrowed = self.last_c.filter(|_| stale).map(|(last, c)| c * TYPE_RATIO[ti] / TYPE_RATIO[last]).filter(|c| *c > self.coef[ti]);
            let mut coef = borrowed.unwrap_or(self.coef[ti]);
            if stale {
                coef = coef.max(STALE_FLOOR_COEF[ti]);
            }
            // A borrowed or starting coefficient is a rougher guess (it was measured on another frame type at
            // another QP, or not at all), so the frame may plan on half of the buffer instead of 80% of it.
            let mut room = fill * if borrowed.is_some() || stale { 0.5 } else { 0.8 };
            // A P or B frame is one of many: let it take what a quarter second of them would share, so a full
            // buffer is spent over several frames at a QP that rises with each, and not in a handful of frames at
            // the lowest QP followed by frames at the highest. The coefficient follows the QP (a frame costs more
            // than `1 / qscale` says as the QP rises), so a slow rise is also what keeps the predictions right.
            // The share is of at least 1.25 frames, so below 5 fps (where a quarter second is less than that) a
            // frame may still take up to 80% of the buffer, as a fresh coefficient allows.
            if ti != 0 {
                room = room.min(fill / (self.fps * 0.25).max(1.25));
            }
            // Up to QP 51 from wherever the rate model put it: a limit on the number of steps stops short of the QP
            // that fits when the model asks for the lowest one.
            while qp < 51.0 && coef * cplx / qp2qscale(qp) > room {
                qp = (qp + 0.5).min(51.0);
            }
            self.vbv_pending.push_back(coef * cplx / qp2qscale(qp));
        }
        self.last_q = qp;
        qp
    }

    /// Re-estimate the rate model from a coded frame.
    fn learn(&mut self, t: SliceType, qp: f64, cplx: f64, bits: u64) {
        let ti = type_idx(t);
        let cplx = cplx.max(1.0);
        // 1-pass ABR: what the model expected a frame of this type to cost before this one was measured
        let c0 = self.prior.map_or(cplx, |p| p.1);
        let guess = self.type_term(ti, c0);
        let q = qp2qscale(qp);
        let c = bits as f64 * q / cplx;
        let n = self.coef_n[ti];
        // The first measurement on a far busier picture replaces the coefficient: averaged with the one from the
        // empty picture it would predict a fraction of the next frame's size. This holds only with a VBV buffer
        // (the first of two passes has none and keeps the averaging), but the rate model reads the coefficient
        // too, so a cut from a still or dark shot to a busy one changes its QPs as well, not only the VBV step's.
        let w = if n == 0 || (self.vbv_size > 0.0 && self.stale(ti, cplx)) { 1.0 } else { 0.35f64.max(1.0 / (n + 1) as f64) };
        self.coef_cplx[ti] = cplx;
        self.coef[ti] = self.coef[ti] * (1.0 - w) + c * w;
        self.coef_n[ti] += 1;
        // Until a frame of a type is coded, its coefficient follows the I frame's in the proportions of
        // `INITIAL_COEF`. A P frame's does not move the B-frames' guess: the first P frame refers to a fresh I frame
        // and says little about what a B-frame costs.
        if t == SliceType::I {
            for k in 1..3 {
                if self.coef_n[k] == 0 {
                    self.coef[k] = self.coef[0] * INITIAL_COEF[k] / INITIAL_COEF[0];
                }
            }
        }
        let s_frame = self.coef[ti] * cplx.powf(QCOMP) / type_factor(t);
        self.sum_s += s_frame;
        if let RcKind::Abr { kbps } = self.kind {
            // what this frame took beyond one frame's budget, in budgets
            let over = bits as f64 / (f64::from(kbps) * 1000.0 / self.fps) - 1.0;
            if t == SliceType::I {
                self.gop_i = (s_frame, over);
                self.p_excess = 0.0;
                self.i_excess = self.excess_of_i(c0);
            } else {
                // The guess counts as one earlier frame of the type, so that the first one, which may be untypical,
                // does not reprice the whole virtual history on its own.
                let n = self.type_n[ti];
                if n == 0 {
                    self.type_s[ti] = guess;
                }
                self.type_s[ti] += (s_frame - self.type_s[ti]) * 0.2f64.max(1.0 / (f64::from(n) + 2.0));
                self.type_n[ti] = n.saturating_add(1);
                if t == SliceType::P {
                    let inter = self.inter_term(c0);
                    let model = if inter > 0.0 { self.type_s[1] / inter - 1.0 } else { 0.0 };
                    self.p_excess = model.min(over).max(0.0);
                }
                if n == 0 {
                    // the I frame's expected share rested on a guess of what this frame type costs
                    self.i_excess = self.excess_of_i(c0);
                }
            }
        }
        let window = self.fps.max(1.0);
        self.recent_n = (self.recent_n + 1.0).min(window);
        self.recent_s += (s_frame - self.recent_s) / self.recent_n;
        self.last_c = Some((ti, c));
    }

    /// Update after coding a frame with actual `bits`.
    pub fn update(&mut self, t: SliceType, qp: f64, cplx: f64, bits: u64) {
        // not from a frame planned before the one the model started over with
        if self.frames >= self.model_from {
            self.learn(t, qp, cplx, bits);
        }
        self.gop_inter = if t == SliceType::I { 0.0 } else { self.gop_inter + 1.0 };
        self.vbv_pending.pop_front();
        self.total_bits += bits as f64;
        if let Some(p) = self.inflight.pop_front() {
            self.model_done += p;
        }
        self.frames += 1;
        if self.vbv_size > 0.0 {
            self.vbv_fill = (self.vbv_fill - bits as f64 + self.vbv_max_bits_per_frame).min(self.vbv_size);
            if self.vbv_fill < 0.0 {
                self.vbv_fill = 0.0;
            }
        }
    }

    /// Forget the coefficients measured on pictures far simpler than the next one (black, a still), of complexity
    /// `cplx`: they say nothing about it. `seen` is the complexity of the last picture of each type.
    pub fn forget_simpler(&mut self, cplx: Complexity, seen: &[f64; 3]) {
        for t in [SliceType::I, SliceType::P, SliceType::B] {
            let (k, c) = (type_idx(t), if t == SliceType::I { cplx.intra } else { cplx.inter });
            if self.coef_n[k] > 0 && c as f64 > 4.0 * seen[t as usize].max(1.0) {
                (self.coef[k], self.coef_n[k]) = (INITIAL_COEF[k], 0);
            }
        }
    }

    /// What the model expects the next picture, of type `t`, to take, and the pictures after it if they are like it
    /// (see [`Costs`]).
    pub fn costs(&self, t: SliceType, cplx: Complexity) -> Costs {
        let cost = |t: SliceType, cplx: f64| self.coef[type_idx(t)] * cplx.max(1.0) / type_factor(t);
        let (intra, inter) = (cplx.intra as f64, cplx.inter as f64);
        // Before an I frame there may be another scene, or nothing, which the inter complexity is measured against.
        let after = if t == SliceType::I { inter.min(0.5 * intra) } else { inter };
        Costs {
            next: cost(t, if t == SliceType::I { intra } else { inter }),
            inter: (cost(SliceType::P, after) + self.b_per_p * cost(SliceType::B, after)) / (self.b_per_p + 1.0),
            intra: cost(SliceType::I, intra),
        }
    }

    /// The qscale of the P frames that go with a frame of type `t` at `qp` (the scale of [`Costs`]).
    pub fn p_qscale(t: SliceType, qp: f64) -> f64 {
        qp2qscale(qp) / type_factor(t)
    }

    /// The picture planned `ago` pictures after the oldest one not coded yet gets the QP `to` for its `from`: what the
    /// second pass takes for spent on it goes with that.
    pub fn requantise(&mut self, ago: usize, from: f64, to: f64) {
        if let Some(bits) = self.inflight.get_mut(ago) {
            *bits *= qp2qscale(from) / qp2qscale(to);
        }
    }

    pub fn record_pass1(&mut self, t: SliceType, qp: f64, cplx: f64, bits: u64) {
        self.pass1.push(FrameStat { slice_type: t, qscale: qp2qscale(qp), bits, cplx });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn two_pass_plan_caches_total_and_inclusive_suffixes() {
        let stats = PassStats {
            fps: 24.0,
            frames: vec![
                FrameStat { slice_type: SliceType::I, qscale: 1.0, bits: 2_000, cplx: 20.0 },
                FrameStat { slice_type: SliceType::P, qscale: 1.5, bits: 1_000, cplx: 10.0 },
                FrameStat { slice_type: SliceType::B, qscale: 2.0, bits: 500, cplx: 5.0 },
            ],
        };

        let RcKind::TwoPass { planned_bits, planned_total, remaining_bits, .. } = RateControl::plan_two_pass(&stats, 1_000) else {
            panic!("two-pass planning must return a two-pass rate-control plan");
        };

        assert_eq!(remaining_bits.len(), planned_bits.len() + 1);
        assert!((planned_total - planned_bits.iter().sum::<f64>()).abs() < f64::EPSILON);
        for i in 0..planned_bits.len() {
            assert!((remaining_bits[i] - planned_bits[i..].iter().sum::<f64>()).abs() < f64::EPSILON);
        }
        assert_eq!(remaining_bits[planned_bits.len()], 0.0);
    }

    /// The QPs one-pass ABR plans for frames of `types` (coding order), each of which comes out at the size a fixed
    /// per-type coefficient gives at its QP.
    fn abr_qps(keyint: u32, bframes: u8, types: &[SliceType]) -> Vec<f64> {
        let mut rc = RateControl::new(RcKind::Abr { kbps: 1_000 }, 24.0, None, None, keyint, bframes);
        types
            .iter()
            .map(|&t| {
                let (cplx, coef) = match t {
                    SliceType::I => (400_000.0, 0.6),
                    SliceType::P => (150_000.0, 0.8),
                    SliceType::B => (100_000.0, 0.1),
                };
                let qp = rc.frame_qp(t, cplx, 0);
                rc.update(t, qp, cplx, (coef * cplx / qp2qscale(qp)) as u64);
                qp
            })
            .collect()
    }

    #[test]
    fn one_pass_abr_plans_for_the_frame_types_the_gop_codes() {
        use SliceType::{B, I, P};
        // A GOP of 2 frames codes I P whatever the B-frame setting: none fits before the next IDR.
        let ip: Vec<SliceType> = [I, P].into_iter().cycle().take(72).collect();
        assert_eq!(abr_qps(2, 2, &ip), abr_qps(2, 0, &ip));
        // A GOP of 4 frames codes I B B P (I P B B in coding order) with 2 or 3 B-frames.
        let ipbb: Vec<SliceType> = [I, P, B, B].into_iter().cycle().take(72).collect();
        assert_eq!(abr_qps(4, 3, &ipbb), abr_qps(4, 2, &ipbb));
    }

    #[test]
    fn an_i_frame_is_not_forgiven_more_than_the_frames_after_it_can_pay_back() {
        use SliceType::{B, I, P};
        // A second of a still, whose inter frames cost next to nothing, then a cut to an I frame that takes 100
        // budgets. The model expects that much of it, with 249 nearly free inter frames to come, but only a second
        // of them (24) pays it back.
        let mut rc = RateControl::new(RcKind::Abr { kbps: 1_000 }, 24.0, None, None, 250, 2);
        let budget = 1_000_000.0 / 24.0;
        let mut code = |t, cplx, bits: f64| {
            let qp = rc.frame_qp(t, cplx, 0);
            rc.update(t, qp, cplx, bits as u64);
            rc.lead(P)
        };
        code(I, 400_000.0, budget);
        for i in 0..24 {
            code(if i % 3 == 0 { P } else { B }, 1.0, 100.0);
        }
        let lead = code(I, 400_000.0, 100.0 * budget);
        assert!(lead > 12.0 && lead <= 24.0, "{lead:.1} budgets forgiven, 24 frames to pay them back");
    }

    #[test]
    fn a_b_frame_planned_before_the_restart_does_not_teach_the_new_model() {
        use SliceType::{B, I, P};
        // Display order: black I, black B, detailed B, and a P that repeats the detailed picture, so that its own
        // complexity is low. Both B-frames are planned before either is coded, and the second starts the model over.
        let (black, detailed) = (7_000.0, 100_000.0);
        let mut rc = RateControl::new(RcKind::Abr { kbps: 1_000 }, 24.0, Some(1_000), Some(4_000), 250, 2);
        for (t, bits) in [(I, 500), (P, 60_000)] {
            let qp = rc.frame_qp(t, black, 0);
            rc.update(t, qp, black, bits);
        }
        let vbv_fill = rc.vbv_fill;
        let qps = [rc.frame_qp(B, black, 0), rc.frame_qp(B, detailed, 0)];
        assert_eq!(rc.coef, INITIAL_COEF, "the detailed B-frame starts the model over");
        rc.update(B, qps[0], black, 200);
        assert_eq!((rc.coef, rc.coef_n, rc.type_n, rc.sum_s), (INITIAL_COEF, [0; 3], [0; 3], 0.0), "the black one teaches it nothing");
        rc.update(B, qps[1], detailed, 30_000);
        assert_eq!((rc.coef_n, rc.type_n), ([0, 0, 1], [0, 0, 1]));
        assert!((rc.coef[2] * detailed / qp2qscale(qps[1]) - 30_000.0).abs() < 1e-6, "the detailed one is its first measurement: {}", rc.coef[2]);
        // the bits of both still count
        assert_eq!((rc.frames, rc.total_bits), (4, 90_700.0));
        assert!((rc.vbv_fill - (vbv_fill - 30_200.0 + 2.0 * 1_000_000.0 / 24.0)).abs() < 1e-6);
    }

    #[test]
    fn busy_picture_after_empty_picture_does_not_underflow_the_vbv_buffer() {
        // Ten seconds of empty picture teach the model a coefficient a hundredth of what the busy picture after
        // it costs. The busy frames cost `cplx / qscale` bits here, less than the model's own starting guess.
        let (fps, max_kbps, buf_kbits) = (24.0, 20_000u32, 40_000u32);
        let mut rc = RateControl::new(RcKind::Abr { kbps: 16_000 }, fps, Some(max_kbps), Some(buf_kbits), 48, 0);
        let kind = |i: usize| if i.is_multiple_of(48) { SliceType::I } else { SliceType::P };
        let (empty, busy) = (65_280.0, 35_000_000.0);
        for i in 0..240 {
            let qp = rc.frame_qp(kind(i), empty, i);
            rc.update(kind(i), qp, empty, (0.01 * empty / qp2qscale(qp)) as u64);
        }
        // The decoder's buffer, full after the empty stretch, tracked here and not by the encoder.
        let (size, refill) = (f64::from(buf_kbits) * 1000.0, f64::from(max_kbps) * 1000.0 / fps);
        let mut fill = size;
        for i in 240..264 {
            let qp = rc.frame_qp(kind(i), busy, i);
            let bits = busy / qp2qscale(qp);
            assert!(bits <= fill, "busy frame {} takes {:.1} Mbit of the {:.1} Mbit in the buffer", i - 240, bits / 1e6, fill / 1e6);
            rc.update(kind(i), qp, busy, bits as u64);
            fill = (fill - bits + refill).min(size);
        }
    }

    #[test]
    fn keyframe_in_a_still_picture_does_not_borrow_the_coefficient_of_a_cheap_p_frame() {
        // On a still picture the P frames are measured against inter complexity and cost almost nothing, so their
        // coefficient is several times the keyframe's. The buffer is full, and the keyframe takes what its own
        // coefficient says, not what the last P frame's would.
        let (fps, max_kbps, buf_kbits) = (24.0, 1_000u32, 2_000u32);
        let mut rc = RateControl::new(RcKind::Abr { kbps: 800 }, fps, Some(max_kbps), Some(buf_kbits), 48, 0);
        let (intra, inter) = (400_000.0, 100.0);
        let mut key_qps = Vec::new();
        for i in 0..97usize {
            let (t, cplx, coef) = if i.is_multiple_of(48) { (SliceType::I, intra, 2.0) } else { (SliceType::P, inter, 12.8) };
            let qp = rc.frame_qp(t, cplx, i);
            if t == SliceType::I {
                key_qps.push(qp);
            }
            rc.update(t, qp, cplx, (coef * cplx / qp2qscale(qp)) as u64);
        }
        assert_eq!(key_qps.len(), 3);
        assert!(key_qps[2] <= 24.0, "the keyframe in the full buffer was coded at QP {} (first ones: {key_qps:?})", key_qps[2]);
    }

    #[test]
    fn pass_stats_from_text_rejects_invalid_values() {
        assert!(PassStats::from_text("h264enc-pass1 fps=0\nI 1.0 1000 10.0\n").is_none());
        assert!(PassStats::from_text("h264enc-pass1 fps=-30\nI 1.0 1000 10.0\n").is_none());
        assert!(PassStats::from_text("h264enc-pass1 fps=NaN\nI 1.0 1000 10.0\n").is_none());
        assert!(PassStats::from_text("h264enc-pass1 fps=30\nI 0 1000 10.0\n").is_none());
        assert!(PassStats::from_text("h264enc-pass1 fps=30\nI -1.5 1000 10.0\n").is_none());
        assert!(PassStats::from_text("h264enc-pass1 fps=30\nI NaN 1000 10.0\n").is_none());
        assert!(PassStats::from_text("h264enc-pass1 fps=30\nI 1.0 1000 10.0\n").is_some());
    }
}
