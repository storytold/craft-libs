//! Frame-level rate control: constant QP, constant quality (CRF-like), 1-pass ABR with VBV, and 2-pass VBR.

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

/// What the lookahead found a frame costs, as rate control plans the frame and learns from its size by it.
#[derive(Clone, Copy, Debug)]
pub struct FrameCosts {
    /// Coded intra.
    pub intra: f64,
    /// Predicted from the frames it is predicted from (an I frame's against the frame before it).
    pub inter: f64,
    /// An I frame's content cost, when the lookahead found it (see [`RateControl::curve_and_term`]).
    pub content: Option<f64>,
}

impl FrameCosts {
    /// The complexity the rate model follows for a frame of type `t`: the intra one for an I frame, the inter one
    /// otherwise.
    pub fn of(&self, t: SliceType) -> f64 {
        if t == SliceType::I { self.intra } else { self.inter }
    }
}

/// The qscale of each frame type relative to a P frame's: [`TYPE_FACTOR`], or with the macroblock tree, which lowers
/// the quantiser of each block by how much later frames take from it, one quantiser for all (the tree codes the
/// reference frames finer, by as much as their content is taken over). On natural 1080p footage at 8 and 25 Mbit/s,
/// the tree with these factors measured 0.2 to 0.35 dB more luma PSNR than the tree with [`TYPE_FACTOR`], which coded
/// the B-frames too coarse.
#[derive(Clone, Copy, Debug)]
pub struct TypeFactors([f64; 3]);

impl TypeFactors {
    pub fn new(tree: bool) -> Self {
        TypeFactors(if tree { [1.0; 3] } else { TYPE_FACTOR })
    }

    fn of(self, t: SliceType) -> f64 {
        self.0[type_idx(t)]
    }

    /// [`Self::of`] in QP: how much coarser than a P frame a frame of type `t` is coded.
    fn offset(self, t: SliceType) -> f64 {
        6.0 * self.of(t).log2()
    }
}

/// The second pass's curve compression: a frame's quantiser follows its complexity to the power `1 - QCOMP2`. The busy
/// frames are coded coarser than the rest, as with [`QCOMP`], but less so: an even quantiser gives the lowest mean
/// squared error over a stream. On natural 1080p footage at 8 Mbit/s, 0.8 measured more luma PSNR than 0.6 at about the
/// same SSIM; 1.0 a little more PSNR still, but a lower SSIM.
const QCOMP2: f64 = 0.8;

/// The first pass's correction horizon once it has settled (its first second converges like a single pass), and how far
/// its quantiser may move from one segment to the next, in QP.
const FIRST_PASS_HORIZON: f64 = 2.0;

/// One-pass B-frames are measured against the two references around them, which makes them look cheaper than against
/// the frame shown before them (as `TYPE_FACTOR` was set for): their quantiser is a tenth coarser for it.
const ABR_B_FACTOR: f64 = 1.1;

/// A B-frame whose inter complexity is below this share of its intra complexity nearly repeats one of its references.
const NEAR_REPEAT: f64 = 0.1;

const FIRST_PASS_STEP: f64 = 2.0;

/// How many times what the frames in the lookahead are expected to leave unspent one-pass rate control spends ahead of
/// them (see [`RateControl::set_lookahead`]). On 1080p (busy, then calm) at 8 Mbit/s, 1 measured 0.26 dB and 0.6 VMAF
/// more than none, 2 a further 0.13 dB, but at 25 Mbit/s 0.35 VMAF less than none (1: 0.12 less), and with pictures
/// shown twice 0.1 dB less: the calm frames at the end of a clip pay back what was spent ahead of them.
const LOOKAHEAD_CREDIT: f64 = 1.0;

/// At most how many times what the frames since it started over cost one-pass rate control prices its virtual history
/// at for busier frames in its lookahead (see [`RateControl::busier_ahead`]). At 2, a 2 s fade from black at
/// 800 kbit/s CBR overran a buffer like the encoder's (a second at the rate, 90% full at the start) at three pictures,
/// at 3 at four, and neither coded the fade better on average; at 1.5 at none.
const BUSIER_AHEAD_MAX: f64 = 1.5;

/// The term a frame's size follows at a given rate factor: its complexity to the power [`QCOMP`].
pub fn rate_term(cplx: f64) -> f64 {
    cplx.max(1.0).powf(QCOMP)
}

/// The term a one-pass I frame's size follows at a given rate factor, from its intra complexity and, with the
/// macroblock tree, its `content` (see [`RateControl::curve_and_term`]).
pub fn i_frame_term(intra: f64, content: Option<f64>) -> f64 {
    match content {
        Some(c) => intra.max(1.0) / c.max(1.0).powf(1.0 - QCOMP),
        None => rate_term(intra),
    }
}

/// The share of the VBV's maximum rate a whole-clip plan may give any second of frames: the buffer absorbs what single
/// frames take beyond it, not a scene that takes the maximum throughout.
const SCAN_VBV_SHARE: f64 = 0.9;

/// The highest of `v[e - half..=e + half]` (within `v`) for every `e`.
fn window_max(v: &[f64], half: usize) -> Vec<f64> {
    let mut out = Vec::with_capacity(v.len());
    // indices whose values fall from front to back: the front is the window's highest
    let mut queue = std::collections::VecDeque::new();
    let mut next = 0;
    for e in 0..v.len() {
        while next < v.len() && next <= e.saturating_add(half) {
            while queue.back().is_some_and(|&b: &usize| v[b] <= v[next]) {
                queue.pop_back();
            }
            queue.push_back(next);
            next += 1;
        }
        while queue.front().is_some_and(|&f| f + half < e) {
            queue.pop_front();
        }
        out.push(queue.front().map_or(0.0, |&f| v[f]));
    }
    out
}

/// One-pass rate control's plan of a whole clip from a pre-scan ([`super::FrameScan`]): how many frames' budgets at the
/// target bitrate the frames before each frame are to take, so that every frame is coded at about one rate factor, as
/// the scan's complexities predict its size there (its term in the rate model: [`i_frame_term`] for the frames the
/// encoder will code as I frames, [`rate_term`] for the others), and the clip lands on its target.
#[derive(Clone, Debug)]
pub struct ScanPlan {
    /// `before[e]`: the budgets of the frames before entry `e` (of `span` frames each, the last one fewer); the last
    /// element holds all the scanned frames'.
    before: Vec<f64>,
    /// The budget of a frame of each entry, averaged over about a second around it.
    local: Vec<f64>,
    span: f64,
    frames: f64,
}

impl ScanPlan {
    /// The plan of `frames` frames whose weights, summed per entry of `span` frames, are `weights`, at `fps`. `cap`
    /// bounds the budget of a frame, averaged over about a second, in budgets (the VBV's maximum rate over the target).
    /// `None` when the weights do not describe that many frames.
    pub fn new(weights: &[f64], span: u64, frames: u64, fps: f64, cap: Option<f64>) -> Option<ScanPlan> {
        let n = weights.len();
        let full = (n as u64).checked_sub(1)?.checked_mul(span)?;
        if span == 0 || frames <= full || frames - full > span || !fps.is_finite() || fps <= 0.0 {
            return None;
        }
        let count = |e: usize| if e + 1 == n { (frames - full) as f64 } else { span as f64 };
        // each entry's weight per frame
        let per: Vec<f64> = (0..n).map(|e| weights[e] / count(e)).map(|w| if w.is_finite() { w.max(1.0) } else { 1.0 }).collect();
        // averaged over about a second, by frames
        let half = ((fps / 2.0 / span as f64).round() as usize).max(1);
        let smooth = |v: &[f64]| -> Vec<f64> {
            let mut sum = vec![0.0; n + 1];
            let mut cnt = vec![0.0; n + 1];
            for e in 0..n {
                sum[e + 1] = sum[e] + v[e] * count(e);
                cnt[e + 1] = cnt[e] + count(e);
            }
            (0..n)
                .map(|e| {
                    let (a, b) = (e.saturating_sub(half), (e + half + 1).min(n));
                    (sum[b] - sum[a]) / (cnt[b] - cnt[a]).max(1.0)
                })
                .collect()
        };
        // A frame's budget is capped by its weight over the highest mean weight of the seconds it lies in: no second of
        // frames then averages above the cap, not even one that a calm scene shares with a busy one.
        let around = window_max(&smooth(&per), half);
        let total = frames as f64;
        let budgets = |lambda: f64| -> Vec<f64> {
            per.iter()
                .zip(&around)
                .map(|(&w, &a)| match cap {
                    Some(c) => (lambda * w).min(c * w / a.max(1.0)),
                    None => lambda * w,
                })
                .collect()
        };
        let sum = |b: &[f64]| -> f64 { b.iter().enumerate().map(|(e, &x)| x * count(e)).sum() };
        let lambda0 = total / sum(&per).max(1.0);
        let mut share = budgets(lambda0);
        if cap.is_some() && sum(&share) < total {
            // the rate factor at which the capped budgets add up to the clip's (or as near as the cap allows)
            let (mut lo, mut hi) = (lambda0, lambda0);
            for _ in 0..64 {
                hi *= 2.0;
                if sum(&budgets(hi)) >= total {
                    break;
                }
            }
            for _ in 0..64 {
                let mid = 0.5 * (lo + hi);
                if sum(&budgets(mid)) < total {
                    lo = mid;
                } else {
                    hi = mid;
                }
            }
            share = budgets(hi);
        }
        // Spread over about a second: the scan predicts the cost of a scene well, of a single frame less so. (Planned
        // frame by frame, single scenes measured up to 0.1 VMAF lower than without a scan, and mixed ones 0.1 lower.)
        let share = smooth(&share);
        let got = sum(&share);
        if !(got.is_finite() && got > 0.0) {
            return None;
        }
        let share: Vec<f64> = share.iter().map(|&b| b * total / got).collect();
        let mut before = vec![0.0; n + 1];
        for e in 0..n {
            before[e + 1] = before[e] + share[e] * count(e);
        }
        Some(ScanPlan { before, local: smooth(&share), span: span as f64, frames: total })
    }

    /// The budgets the first `k` frames are to take (the frames past the scan one each).
    pub fn before(&self, k: f64) -> f64 {
        if k.is_nan() || k <= 0.0 {
            return 0.0;
        }
        let all = self.before.last().copied().unwrap_or(0.0);
        if k >= self.frames {
            return all + (k - self.frames);
        }
        let e = (k / self.span).floor();
        let (Some(&a), Some(&b)) = (self.before.get(e as usize), self.before.get(e as usize + 1)) else { return all };
        let len = (self.frames - e * self.span).min(self.span).max(1.0);
        a + (b - a) * ((k - e * self.span) / len).clamp(0.0, 1.0)
    }

    /// The budget of frame `k`, averaged over about a second around it (one past the scan).
    fn local(&self, k: f64) -> f64 {
        if k.is_nan() || k < 0.0 || k >= self.frames {
            return 1.0;
        }
        self.local.get((k / self.span) as usize).copied().unwrap_or(1.0)
    }
}

/// The rate model's coefficients (bits ≈ coef · cplx / qscale) per frame type before a frame of the type is coded,
/// and the proportions kept between them while a type is unobserved. Measured on natural 1080p footage and
/// synthetic sources at 4 to 25 Mbit/s: I and P frames come out near 1 (0.6 to 1.8), B frames far below
/// (0.02 to 0.5 on natural footage, up to 1.1 on synthetic sources).
///
/// A B-frame kept as a reference for the other B-frames of its group has a model of its own (the fourth): it is coded
/// finer than the others and costs, for its complexity, between a P frame and a B-frame; with pictures shown twice,
/// the other B-frames of its group repeat it at next to no cost, and a model shared with them priced it many times too
/// high.
const INITIAL_COEF: [f64; 4] = [1.0, 1.0, 0.3, 0.6];

/// The rate model of a frame of type `t`, a B reference for `bref` (see [`INITIAL_COEF`]).
fn model_idx(t: SliceType, bref: bool) -> usize {
    if bref && t == SliceType::B { 3 } else { type_idx(t) }
}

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

/// How many reference frames on each side of a reference frame its second-pass complexity is averaged over, and the
/// weight of each step away: the first-pass size of a frame depends on how well its reference was coded, so the size of
/// one frame alone swings with the quantisers the first pass happened to choose.
const BLUR_REFS: usize = 3;
const BLUR_WEIGHT: f64 = 0.5;

/// The second pass's quantiser (qscale) of every frame at rate factor 1 (see [`RateControl::plan_two_pass`]); `c` is
/// each frame's first-pass complexity.
fn two_pass_base(frames: &[FrameStat], c: &[f64], tf: TypeFactors) -> Vec<f64> {
    let refs: Vec<usize> = (0..frames.len()).filter(|&i| frames[i].slice_type != SliceType::B).collect();
    // A reference frame's own complexity: a P frame's, or for an I frame that of the first P frame of its GOP, which
    // codes the same content (an I frame's own counts the cost of intra coding).
    let own: Vec<f64> = refs
        .iter()
        .enumerate()
        .map(|(k, &i)| match frames[i].slice_type {
            SliceType::I => refs[k + 1..].first().filter(|&&j| frames[j].slice_type == SliceType::P).map_or(c[i], |&j| c[j]),
            _ => c[i],
        })
        .collect();
    let peq: Vec<f64> = (0..refs.len())
        .map(|k| {
            let (mut sum, mut weight) = (0.0, 0.0);
            for j in k.saturating_sub(BLUR_REFS)..(k + BLUR_REFS + 1).min(refs.len()) {
                let w = BLUR_WEIGHT.powi(j.abs_diff(k) as i32);
                sum += w * own[j];
                weight += w;
            }
            (sum / weight).powf(1.0 - QCOMP2)
        })
        .collect();
    let mut base: Vec<f64> = c.iter().zip(frames).map(|(&ci, f)| ci.powf(1.0 - QCOMP2) * tf.of(f.slice_type)).collect();
    for (k, &i) in refs.iter().enumerate() {
        base[i] = peq[k] * tf.of(frames[i].slice_type);
    }
    // A B-frame lies between the last reference coded before it and the one before that: the mean of their QPs.
    let mut coded = 0usize;
    for (i, f) in frames.iter().enumerate() {
        if f.slice_type != SliceType::B {
            coded += 1;
            continue;
        }
        let around = &peq[coded.saturating_sub(2)..coded];
        if !around.is_empty() {
            let mean = around.iter().map(|q| q.ln()).sum::<f64>() / around.len() as f64;
            base[i] = mean.exp() * tf.of(SliceType::B);
        }
    }
    base
}

#[derive(Clone, Debug)]
pub enum RcKind {
    Qp(u8),
    Crf(f32),
    Abr { kbps: u32 },
    TwoPass(Box<TwoPass>),
}

/// The exponents the second pass's size model may take (sizes follow qscale^-alpha), at which the first-pass sizes
/// of the frames still to code are summed ahead.
const ALPHAS: [f64; 7] = [0.5, 0.75, 1.0, 1.5, 2.0, 3.0, 4.0];

/// The second pass: its plan, and what it has learnt of how frame sizes follow the quantiser.
///
/// A frame's first-pass size at another quantiser is `bits1 · e^a · (qscale1 / qscale)^alpha`. With `alpha` 1 (size
/// inversely proportional to qscale), which holds for busy pictures, pictures with fine still detail came out several
/// times off: they cost little once their quantiser is above their frame-to-frame differences and a lot below. `a` and
/// `alpha` are fitted, by least squares weighted by frame size and with recent frames counting most, to the frames
/// coded so far; the quantiser of the frames still to code is then scaled so that their predicted size fits what is
/// left of the budget.
#[derive(Clone, Debug)]
pub struct TwoPass {
    kbps: u32,
    /// The planned qscale, first-pass size and first-pass qscale of every frame, in coding order.
    plan: Vec<f64>,
    bits1: Vec<f64>,
    q1: Vec<f64>,
    /// The mean first-pass frame size (the unit of the fit's weights).
    mean_bits1: f64,
    /// `suffix[g][i]`: the sum over the frames from `i` on of `bits1 · (qscale1 / plan)^ALPHAS[g]`.
    suffix: Vec<Vec<f64>>,
    /// Decaying weighted sums of the fit of y = ln(bits / bits1) to x = ln(qscale1 / qscale): w, wx, wy, wxx, wxy.
    fit: [f64; 5],
    /// Frames planned and not yet coded: index and predicted size at the quantiser they will be coded at.
    inflight: std::collections::VecDeque<(usize, f64)>,
}

/// How much each coded frame's weight in the size fit decays per frame (a memory of about ten frames), and the weights,
/// in mean frames, of the prior a = 0 and alpha = 1 (scaled with the memory: the same share of it as with fifty
/// frames). With a memory of two seconds (0.98), the fit learnt from a busy scene kept pricing the calm, finely detailed
/// scene after it, which costs several times more for each step of the quantiser below its first-pass one, at half of
/// what it took for a second and more.
const FIT_DECAY: f64 = 0.9;
const PRIOR_A: f64 = 0.2;
const PRIOR_ALPHA: f64 = 0.1;

impl TwoPass {
    /// The fitted size model (a, alpha).
    fn model(&self) -> (f64, f64) {
        let [w, wx, wy, wxx, wxy] = self.fit;
        let (m00, m01, m11) = (w + PRIOR_A, wx, wxx + PRIOR_ALPHA);
        let (r0, r1) = (wy, wxy + PRIOR_ALPHA);
        let det = m00 * m11 - m01 * m01;
        if det.is_nan() || det <= 1e-9 {
            return (0.0, 1.0);
        }
        let a = (r0 * m11 - m01 * r1) / det;
        let alpha = (m00 * r1 - m01 * r0) / det;
        (a.clamp(-2.0, 2.0), alpha.clamp(ALPHAS[0], ALPHAS[ALPHAS.len() - 1]))
    }

    /// The sum over the frames from `i` on of `bits1 · (qscale1 / plan)^alpha`, interpolated between the exponents
    /// summed ahead.
    fn suffix_at(&self, i: usize, alpha: f64) -> f64 {
        let g = ALPHAS.iter().position(|&x| x >= alpha).unwrap_or(ALPHAS.len() - 1).max(1);
        let (lo, hi) = (ALPHAS[g - 1], ALPHAS[g]);
        let t = ((alpha - lo) / (hi - lo)).clamp(0.0, 1.0);
        let (a, b) = (self.suffix[g - 1].get(i).copied().unwrap_or(0.0), self.suffix[g].get(i).copied().unwrap_or(0.0));
        if a > 0.0 && b > 0.0 { (a.ln() * (1.0 - t) + b.ln() * t).exp() } else { a * (1.0 - t) + b * t }
    }

    /// The size the fitted model expects frame `i` to take at qscale `q`.
    fn predicted(&self, i: usize, q: f64) -> f64 {
        let (a, alpha) = self.model();
        self.bits1.get(i).zip(self.q1.get(i)).map_or(0.0, |(b1, q1)| a.exp() * b1 * (q1 / q).powf(alpha))
    }

    /// Learn from frame `i`, coded at qscale `q` in `bits`. A frame weighs as much as the larger of its two sizes: the
    /// frames that cost little in the first pass and much in this one are the ones the model must not miss.
    fn learn(&mut self, i: usize, q: f64, bits: f64) {
        let (Some(&b1), Some(&q1)) = (self.bits1.get(i), self.q1.get(i)) else { return };
        let w = bits.max(b1) / self.mean_bits1.max(1.0);
        let x = (q1 / q).ln();
        let y = (bits.max(8.0) / b1.max(8.0)).ln().clamp(-4.0, 4.0);
        for (s, v) in self.fit.iter_mut().zip([w, w * x, w * y, w * x * x, w * x * y]) {
            *s = *s * FIT_DECAY + v;
        }
    }
}

pub struct RateControl {
    kind: RcKind,
    fps: f64,
    /// bits ≈ coef * cplx / qscale per frame type.
    coef: [f64; 4],
    coef_n: [u32; 4],
    total_bits: f64,
    frames: u64,
    sum_s: f64,
    // VBV
    vbv_max_bits_per_frame: f64,
    vbv_size: f64,
    vbv_fill: f64,
    pub pass1: Vec<FrameStat>,
    last_q: f64,
    /// Virtual history for 1-pass ABR: (frame count, complexity of one virtual frame), fixed at the first frame
    /// the rate model started with, and that frame's place in coding order (see `start_over`).
    prior: Option<(f64, f64)>,
    model_from: u64,
    /// Frames planned by `frame_qp`: ahead of `frames` while the B-frames of a mini-GOP, planned together, are coded.
    planned: u64,
    /// 1-pass ABR: the rate-model terms (`coef · cplx^QCOMP / type_factor`) of the recently coded P and B frames,
    /// averaged per type, and how many frames of each type have been coded (indexed like `coef`; I unused).
    type_s: [f64; 4],
    type_n: [u32; 4],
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
    /// A first pass: the frames of a segment (from an I frame, at most about a second) share one quantiser, an I
    /// frame's and the B-frames' by `TYPE_FACTOR` apart from the P frames'. Its statistics then measure what each frame's
    /// content costs: under a quantiser that moves from frame to frame, a frame coded finer than its reference costs
    /// several times more and one coded coarser next to nothing.
    pub first_pass: bool,
    /// The first pass's P-frame QP for the current segment, and how many more reference frames it covers.
    seg_qp: Option<f64>,
    seg_left: u32,
    /// The QPs of the last two reference frames (older first) as P-frame QPs (an I frame's by the I/P ratio coarser),
    /// and how many reference frames have been coded.
    ref_peq: [f64; 2],
    refs_n: u32,
    /// The QP of the B reference of the group being coded, as a P-frame QP.
    bref_peq: Option<f64>,
    /// The qscale of each frame type relative to a P frame's.
    tf: TypeFactors,
    /// 1-pass ABR: how many frames' budgets may be spent ahead of an even spread for what the frames in the lookahead
    /// are expected to leave unspent (negative: to take beyond their budgets); see [`Self::set_lookahead`].
    credit: f64,
    /// 1-pass ABR: the summed terms and count of the frames before the lookahead, as given for the last two frames
    /// planned (the later last), and those of the frames before the one the rate model started over with.
    past: [(f64, f64); 2],
    past_from: (f64, f64),
    /// 1-pass ABR: the summed terms and count of the frames in the lookahead, and of the frames shown before the frame,
    /// as given for the last frame planned.
    ahead: (f64, f64),
    shown_before: (f64, f64),
    /// 1-pass ABR: `shown_before` of the frame the rate model started over with.
    restart_from: (f64, f64),
    /// 1-pass ABR: the plan of the whole clip from a pre-scan, when the application made one ([`Self::set_scan`]).
    plan: Option<ScanPlan>,
}

impl RateControl {
    /// `keyint` is the distance between IDR frames and `bframes` the number of B-frames coded before each P frame.
    pub fn new(kind: RcKind, fps: f64, vbv_maxrate_kbps: Option<u32>, vbv_buf_kbits: Option<u32>, keyint: u32, bframes: u8, tf: TypeFactors) -> Self {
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
            coef_n: [0; 4],
            total_bits: 0.0,
            frames: 0,
            sum_s: 0.0,
            vbv_max_bits_per_frame: max,
            vbv_size: size,
            vbv_fill: size * 0.9,
            pass1: Vec::new(),
            last_q: 0.0,
            prior: None,
            model_from: 0,
            planned: 0,
            type_s: [0.0; 4],
            type_n: [0; 4],
            b_per_p,
            keyint: f64::from(keyint.max(1)),
            payback: f64::from(inter).min(fps),
            i_excess: 0.0,
            p_excess: 0.0,
            gop_inter: 0.0,
            gop_i: (0.0, 0.0),
            qp_min: 0.0,
            first_pass: false,
            seg_qp: None,
            seg_left: 0,
            ref_peq: [0.0; 2],
            refs_n: 0,
            bref_peq: None,
            tf,
            credit: 0.0,
            past: [(0.0, 0.0); 2],
            past_from: (0.0, 0.0),
            ahead: (0.0, 0.0),
            shown_before: (0.0, 0.0),
            restart_from: (0.0, 0.0),
            plan: None,
        }
    }

    /// The average rate-model term of a frame of type index `k`; before the first of that type, the model's
    /// guess for a frame of complexity `c0`.
    fn type_term(&self, k: usize, c0: f64) -> f64 {
        if self.type_n[k] > 0 { self.type_s[k] } else { self.coef[k] * c0.powf(QCOMP) / self.tf.0[k.min(2)] }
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

    /// Plan a second pass from first-pass statistics (in coding order).
    ///
    /// Only the reference frames' quantisers follow their content: a P frame's from its first-pass complexity
    /// (bits · qscale), averaged with the reference frames around it, and an I frame's from the P frames after it
    /// (`TYPE_FACTOR` finer). A B-frame takes the mean quantiser of the two references around it, `TYPE_FACTOR`
    /// coarser. Planning every frame from its own complexity gave B-frames, which cost few bits because they are
    /// predicted from both sides, finer quantisers than the P frames they are predicted from.
    pub fn plan_two_pass(stats: &PassStats, kbps: u32, tf: TypeFactors) -> RcKind {
        let n = stats.frames.len().max(1);
        let target = kbps as f64 * 1000.0 * n as f64 / stats.fps;
        let c: Vec<f64> = stats.frames.iter().map(|f| (f.bits as f64 * f.qscale).max(1.0)).collect();
        let base = two_pass_base(&stats.frames, &c, tf);
        let qs = |rf: f64| -> Vec<f64> { base.iter().map(|&b| (rf * b).clamp(qp2qscale(0.0), qp2qscale(51.0))).collect() };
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
        let bits1: Vec<f64> = stats.frames.iter().map(|f| f.bits as f64).collect();
        let q1: Vec<f64> = stats.frames.iter().map(|f| f.qscale).collect();
        let suffix = ALPHAS
            .iter()
            .map(|&alpha| {
                // `suffix[i]` covers frames i.. (an empty suffix at the end, so that any index reads)
                let mut sum = vec![0.0; plan.len() + 1];
                for i in (0..plan.len()).rev() {
                    sum[i] = sum[i + 1] + bits1[i] * (q1[i] / plan[i]).powf(alpha);
                }
                sum
            })
            .collect();
        let mean_bits1 = bits1.iter().sum::<f64>() / n as f64;
        RcKind::TwoPass(Box::new(TwoPass { kbps, plan, bits1, q1, mean_bits1, suffix, fit: [0.0; 5], inflight: std::collections::VecDeque::new() }))
    }

    /// The complexity a one-pass frame's quantiser follows at a rate factor, to the power `1 - QCOMP` (its curve), and the
    /// rate-model term its size follows there, its complexity `cplx` over that curve (`cplx^QCOMP`, [`rate_term`], when
    /// the curve follows `cplx`).
    ///
    /// An I frame's curve follows `content`, when the lookahead found it: what the I frame's content costs coded as the
    /// P frame after it codes it, predicted from the I frame. By its intra complexity, many times its content's cost as
    /// the P frames of its GOP code it, an I frame was coded 1.5 to 6.5 QP coarser than those P frames (most in still
    /// pictures, which every frame of the GOP takes over from it), and the P frames after it spent their bits making up
    /// for it. A first pass keeps its segments' quantisers.
    fn curve_and_term(&self, t: SliceType, cplx: f64, content: Option<f64>) -> (f64, f64) {
        match content {
            Some(c) if t == SliceType::I && !self.first_pass => {
                let curve = c.max(1.0).powf(1.0 - QCOMP);
                (curve, cplx / curve)
            }
            _ => (cplx.powf(1.0 - QCOMP), cplx.powf(QCOMP)),
        }
    }

    /// 1-pass ABR: forget what the frames coded so far taught the rate model, and let the next frame set the virtual
    /// history as the first one did. After an opening that is all but empty (black, a plain card) they say nothing
    /// about the picture that follows: their sizes are headers and skipped macroblocks, so the model took that
    /// picture, often a whole IDR, for nearly free as well, and planned several seconds' bits for it. The bits
    /// spent so far, and those left unspent, still count in the overflow correction, as do those of the B-frames
    /// planned before that picture and not yet coded.
    fn start_over(&mut self) {
        self.coef = INITIAL_COEF;
        self.coef_n = [0; 4];
        self.type_n = [0; 4];
        self.sum_s = 0.0;
        self.prior = None;
        self.model_from = self.planned;
        self.past_from = self.past[0];
        self.restart_from = self.shown_before;
        self.credit = 0.0;
    }

    /// Choose the frame QP (fractional) for frame `index` (coding order) of `t` with lookahead `costs`. The rate model
    /// follows the intra complexity for an I frame and the inter one otherwise ([`FrameCosts::of`]); a first-pass
    /// segment's quantiser the inter one, and a one-pass I frame's quantiser its content cost (see
    /// [`Self::curve_and_term`]). `boost` is how many times its size at the frame quantiser the macroblock quantiser
    /// offsets make the frame, and `bref` says a B-frame is a reference.
    pub fn frame_qp(&mut self, t: SliceType, bref: bool, costs: FrameCosts, index_in_coding_order: usize, boost: f64) -> f64 {
        let boost = if boost.is_finite() && boost > 0.0 { boost } else { 1.0 };
        let ti = model_idx(t, bref);
        let (intra, inter) = (costs.intra, costs.inter);
        let cplx = costs.of(t).max(1.0);
        let (curve, term) = self.curve_and_term(t, cplx, costs.content);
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
                let s_here = boost * self.coef[ti] * term / self.tf.of(t);
                // Virtual history of one second of inter frames so the first I frame gets a realistic share of the
                // budget instead of a single frame's worth. A virtual frame costs what the P and B frames cost on
                // average, mixed as the GOP structure codes them: the frames of each type coded so far, or before the
                // first of a type, a frame of half the first frame's complexity under the current model. Re-estimated
                // every frame: the initial guess of `coef` can be several times off, and a history frozen at that
                // guess starves the opening second of bits. Pricing every virtual frame as a P frame did that too:
                // with B-frames, most inter frames cost a fraction of a P frame. After the model started over, until
                // the lookahead's credit takes over, busier frames in the lookahead raise the price (`busier_ahead`).
                let fps = self.fps;
                let (pn0, c0) = *self.prior.get_or_insert_with(|| (fps.max(1.0), if t == SliceType::I { 0.5 * cplx } else { cplx }));
                let per_frame = self.inter_term(c0);
                let coded = self.frames.saturating_sub(self.model_from) as f64;
                let fade = (1.0 - coded / pn0).max(0.0);
                let (pn, ps) = (pn0 * fade, pn0 * fade * per_frame * self.busier_ahead());
                let s = self.sum_s + s_here + ps;
                // With a plan of the whole clip, the frames so far (those since the model started over, after a flat
                // opening) are to take their planned budgets (and the virtual frames, like the first second's, the
                // budgets of those), not one budget each.
                let plan = self.plan.as_ref().filter(|_| !self.first_pass);
                let (from, k) = (self.model_from as f64, self.frames as f64);
                let wanted = match plan {
                    Some(p) => bpf * (p.before(from + coded + 1.0) - p.before(from) + pn * p.local(from)),
                    None => bpf * (coded + 1.0 + pn),
                };
                let mut rf = s / wanted;
                // A quarter second of bits: with a longer horizon the correction is so weak that a short clip
                // that starts over target never pays the excess back (+10..14% on 2 s of high motion at 1 s).
                // Never shorter than one frame's budget: at a low frame rate the horizon would be a fraction of a
                // frame and the correction would overshoot in the other direction every frame.
                // A first pass converges within its first second, also the one after the model started over: held to small
                // steps from the quantiser of a black opening, it coded the picture after it for seconds at next to none.
                let settled = self.first_pass && coded >= self.fps;
                let horizon = if settled { FIRST_PASS_HORIZON } else { 0.25 };
                // a frame's budget where the plan puts it: the horizon and the frames' excesses count in it
                let local = plan.map_or(bpf, |p| bpf * p.local(k));
                let abr_buffer = (local * self.fps.max(1.0) * horizon).max(local);
                // Measured against a spread that follows the GOP, not an even one: an I frame takes several frames'
                // budgets and the inter frames after it pay that back over its GOP (at most a second), and a P frame
                // takes more than the B-frames coded after it. Against an even spread, the I frame's share read as
                // overspending and starved the frames right after it, and the P frame's did the same to its B-frames.
                // A first pass codes segments at one quantiser and measures what the content costs: it takes no credit.
                // A plan covers what the lookahead would credit.
                let credit = if self.first_pass { 0.0 } else { self.credit };
                let expected = match plan {
                    Some(p) => bpf * p.before(k) + local * self.lead(t),
                    None => bpf * (self.frames as f64 + self.lead(t) + credit),
                };
                let overflow = (1.0 + (self.total_bits - expected) / abr_buffer).clamp(0.5, 2.0);
                rf *= overflow;
                if !self.first_pass {
                    let qp = qscale2qp(rf * curve * self.tf.of(t) * if t == SliceType::B { ABR_B_FACTOR } else { 1.0 });
                    // A B-frame that nearly repeats a reference costs next to nothing coded no finer than its references,
                    // but by its complexity was coded up to 13 QP finer, at many times its share of bits correcting
                    // them: it is held to the QP of the coarsest of the references it may repeat (the two around it,
                    // and its group's B reference), the P/B ratio coarser. Held to the mean of the two around it, a
                    // B-frame repeating a reference coded coarser than the other was coded finer than the picture it
                    // repeats, and with a B reference repeated by the other B-frame of its group, at up to a hundred
                    // times its share.
                    let near_repeat = t == SliceType::B && self.refs_n >= 2 && inter < NEAR_REPEAT * intra;
                    let coarsest = self.ref_peq[0].max(self.ref_peq[1]).max(if bref { f64::MIN } else { self.bref_peq.unwrap_or(f64::MIN) });
                    if near_repeat { qp.max(coarsest + self.tf.offset(t)) } else { qp }
                } else {
                    let seg = match self.seg_qp {
                        Some(qp) if t == SliceType::B || (t == SliceType::P && self.seg_left > 0 && settled) => {
                            self.seg_left -= u32::from(t == SliceType::P);
                            qp
                        }
                        // a new segment: the P-frame quantiser of the frame's content, as the rate factor has it
                        _ => {
                            let mut qp = qscale2qp(rf * inter.max(1.0).powf(1.0 - QCOMP));
                            if let (Some(last), true) = (self.seg_qp, settled) {
                                qp = qp.clamp(last - FIRST_PASS_STEP, last + FIRST_PASS_STEP);
                            }
                            self.seg_left = (self.fps / (self.b_per_p + 1.0)).round().max(1.0) as u32;
                            *self.seg_qp.insert(qp)
                        }
                    };
                    seg + self.tf.offset(t)
                }
            }
            RcKind::TwoPass(tp) => {
                let i = index_in_coding_order.min(tp.plan.len().saturating_sub(1));
                let bpf = f64::from(tp.kbps) * 1000.0 / self.fps;
                let target_total = bpf * tp.plan.len() as f64;
                let (a, alpha) = tp.model();
                let inflight: f64 = tp.inflight.iter().map(|f| f.1).sum();
                let remaining = a.exp() * tp.suffix_at(i, alpha);
                let budget = (target_total - self.total_bits - inflight).max(0.05 * remaining.max(1.0));
                // A tenth of a second of bits (at least a frame's) on both sides keeps the last frames from taking
                // whatever the stream is under or over its budget, coded far finer or coarser than the rest.
                // No more than half of what the frames still to code are expected to take, though: a constant pad
                // took over from the budget as the stream ran out and let its last frames spend what was not left
                // (on a clip that turns calm, 1.6% over its target).
                let pad = (bpf * (self.fps * 0.1).max(1.0)).min(0.5 * remaining);
                let f = ((remaining + pad) / (budget + pad)).powf(1.0 / alpha).clamp(0.25, 4.0);
                let q = tp.plan.get(i).map_or(1.0, |p| p * f);
                qscale2qp(q)
            }
        };
        let mut qp = qp.clamp(1.0, 51.0);
        // VBV: make sure the predicted frame size fits in the buffer.
        if self.vbv_size > 0.0 {
            let fill = self.vbv_fill;
            for _ in 0..60 {
                let pred = boost * self.coef[ti] * cplx / qp2qscale(qp);
                if pred <= fill * 0.8 || qp >= 51.0 {
                    break;
                }
                qp += 0.5;
            }
        }
        // The second pass sets aside what the frame is expected to take until it is coded: at the quantiser it is coded at,
        // which the buffer (and the quantiser's range) may have moved away from the plan's. Reserved at the plan's, a frame
        // the buffer made coarser kept bits from the frames planned with it that it would not take.
        if let RcKind::TwoPass(tp) = &mut self.kind {
            let i = index_in_coding_order.min(tp.plan.len().saturating_sub(1));
            let predicted = tp.predicted(i, qp2qscale(qp));
            tp.inflight.push_back((i, predicted));
        }
        self.last_q = qp;
        qp
    }

    /// 1-pass ABR: how many frames since the rate model started over the lookahead's credit waits for (see
    /// [`Self::set_lookahead`]).
    fn min_past(&self) -> f64 {
        (self.fps * 0.5).max(4.0)
    }

    /// 1-pass ABR: how many times what the frames since the rate model started over cost the virtual history is priced
    /// at after it started over, until the lookahead's credit takes over or half a second of frames (at least
    /// [`Self::min_past`]) has been shown from the frame it started over with on: how many times busier the frames in
    /// the lookahead are on average than that frame and those shown after it, at least 1 and at most
    /// [`BUSIER_AHEAD_MAX`]. Only the frames shown from that frame on count, in whatever order they are planned: the
    /// B-frames shown before a P frame it started over with, planned after it, may still be black.
    ///
    /// In a fade from black, the model starts over with one of the first, dim pictures, and the virtual history took
    /// every frame to come for as cheap as that one. The bits the opening left unspent then went to the first pictures
    /// of the fade at the finest quantisers, and its brighter pictures were coded coarser to pay for them (on a 2 s fade
    /// at 800 kbit/s, its first half second took 2.2 times the bytes per picture of the next second and a half; 1.4
    /// times priced by the lookahead). Frames ahead no busier than those since change nothing: after a cut from black
    /// to a scene they are alike, after a cut to a still calmer. Nor does anything change without a flat opening, with
    /// a plan of the whole clip (which covers what the lookahead finds), or in a first pass.
    fn busier_ahead(&self) -> f64 {
        let since = (self.past[1].0 - self.restart_from.0, self.past[1].1 - self.restart_from.1);
        let ahead = self.ahead;
        let started_over = self.model_from > 0;
        let measured = since.1 >= 1.0 && since.0 > 0.0 && ahead.1 >= 1.0 && ahead.0 > 0.0;
        let credited = self.past[1].1 - self.past_from.1 >= self.min_past();
        if !started_over || !measured || since.1 >= self.min_past() || credited || self.first_pass || self.plan.is_some() {
            return 1.0;
        }
        ((ahead.0 / ahead.1) / (since.0 / since.1)).clamp(1.0, BUSIER_AHEAD_MAX)
    }

    /// Before a one-pass frame is planned: the summed [`rate_term`]s and the count of the frames before the lookahead
    /// (`past`: coded or being coded) and of the frames in it (`ahead`), each by its complexity against the frame shown
    /// before it, and those of the frames shown before the frame to plan (`shown_before`, all of them in `past`).
    ///
    /// At the rate factor the frames so far were coded at, a frame's size follows its term, so the frames in the
    /// lookahead are expected to leave unspent `1 - ahead mean / past mean` of their budgets. [`LOOKAHEAD_CREDIT`] times
    /// that is spent ahead of them (or, when they are busier, kept back for them): a clip that turns from busy to
    /// calm codes the end of its busy part finer, instead of the calm part, where the bits buy less, at a quantiser
    /// far below. After the model started over, only the frames since count as those so far: measured against a black
    /// opening, every picture ahead looked busier, and the first seconds after it were coded far too coarsely to keep
    /// bits for them. Until there are enough of them, busier frames ahead price the virtual history instead
    /// ([`Self::busier_ahead`]).
    pub fn set_lookahead(&mut self, past: (f64, f64), ahead: (f64, f64), shown_before: (f64, f64)) {
        self.past = [self.past[1], past];
        self.ahead = ahead;
        self.shown_before = shown_before;
        let past = (past.0 - self.past_from.0, past.1 - self.past_from.1);
        self.credit = if ahead.1 >= 1.0 && past.1 >= self.min_past() && past.0 > 0.0 && ahead.0 > 0.0 {
            let ratio = (ahead.0 / ahead.1) / (past.0 / past.1);
            LOOKAHEAD_CREDIT * ahead.1 * (1.0 - ratio).clamp(-1.0, 1.0)
        } else {
            0.0
        };
    }

    /// One-pass ABR: plan the whole clip from a pre-scan's weights (summed per entry of `span` frames) of its `frames`
    /// frames (see [`ScanPlan`]). Other rate controls, and a first pass, keep no plan.
    pub fn set_scan(&mut self, weights: &[f64], span: u64, frames: u64) {
        let RcKind::Abr { kbps } = self.kind else { return };
        if self.first_pass {
            return;
        }
        let bpf = f64::from(kbps) * 1000.0 / self.fps;
        let cap = (self.vbv_size > 0.0 && bpf > 0.0).then(|| SCAN_VBV_SHARE * self.vbv_max_bits_per_frame / bpf);
        self.plan = ScanPlan::new(weights, span, frames, self.fps, cap);
    }

    /// Re-estimate the rate model from a coded frame; the arguments are those of [`Self::update`].
    fn learn(&mut self, t: SliceType, bref: bool, qp: f64, costs: FrameCosts, bits: u64, boost: f64) {
        let boost = if boost.is_finite() && boost > 0.0 { boost } else { 1.0 };
        let ti = model_idx(t, bref);
        let cplx = costs.of(t).max(1.0);
        // 1-pass ABR: what the model expected a frame of this type to cost before this one was measured
        let c0 = self.prior.map_or(cplx, |p| p.1);
        let guess = self.type_term(ti, c0);
        let q = qp2qscale(qp);
        let c = bits as f64 * q / cplx / boost;
        let n = self.coef_n[ti];
        let w = if n == 0 { 1.0 } else { 0.35f64.max(1.0 / (n + 1) as f64) };
        self.coef[ti] = self.coef[ti] * (1.0 - w) + c * w;
        self.coef_n[ti] += 1;
        // Until a frame of a type is coded, its coefficient follows the I frame's in the proportions of
        // `INITIAL_COEF`. A P frame's does not move the B-frames' guess: the first P frame refers to a fresh I frame
        // and says little about what a B-frame costs.
        if t == SliceType::I {
            for k in 1..INITIAL_COEF.len() {
                if self.coef_n[k] == 0 {
                    self.coef[k] = self.coef[0] * INITIAL_COEF[k] / INITIAL_COEF[0];
                }
            }
        }
        let s_frame = boost * self.coef[ti] * self.curve_and_term(t, cplx, costs.content).1 / self.tf.of(t);
        self.sum_s += s_frame;
        if let RcKind::Abr { kbps } = self.kind {
            // what this frame took beyond one frame's budget (where a plan puts it), in budgets
            let bpf = f64::from(kbps) * 1000.0 / self.fps;
            let budget = match self.plan.as_ref().filter(|_| !self.first_pass) {
                Some(p) => bpf * p.local(self.frames as f64),
                None => bpf,
            };
            let over = bits as f64 / budget - 1.0;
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
    }

    /// Update after coding a frame with actual `bits`; `costs` and `boost` as in [`Self::frame_qp`].
    pub fn update(&mut self, t: SliceType, bref: bool, qp: f64, costs: FrameCosts, bits: u64, boost: f64) {
        if t != SliceType::B {
            self.ref_peq = [self.ref_peq[1], qp - self.tf.offset(t)];
            self.refs_n = self.refs_n.saturating_add(1);
            self.bref_peq = None;
        } else if bref {
            self.bref_peq = Some(qp - self.tf.offset(t));
        }
        // not from a frame planned before the one the model started over with
        if self.frames >= self.model_from {
            self.learn(t, bref, qp, costs, bits, boost);
        }
        self.gop_inter = if t == SliceType::I { 0.0 } else { self.gop_inter + 1.0 };
        self.total_bits += bits as f64;
        if let RcKind::TwoPass(tp) = &mut self.kind
            && let Some((i, _)) = tp.inflight.pop_front()
        {
            tp.learn(i, qp2qscale(qp), bits as f64);
        }
        self.frames += 1;
        if self.vbv_size > 0.0 {
            self.vbv_fill = (self.vbv_fill - bits as f64 + self.vbv_max_bits_per_frame).min(self.vbv_size);
            if self.vbv_fill < 0.0 {
                self.vbv_fill = 0.0;
            }
        }
    }

    pub fn record_pass1(&mut self, t: SliceType, qp: f64, cplx: f64, bits: u64) {
        self.pass1.push(FrameStat { slice_type: t, qscale: qp2qscale(qp), bits, cplx });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Lookahead costs without an I frame's content cost.
    fn costs(intra: f64, inter: f64) -> FrameCosts {
        FrameCosts { intra, inter, content: None }
    }

    /// A second pass over `n` frames of a busy scene and then `n` of a calm one whose sizes follow the quantiser as
    /// `size ∝ qscale^-alpha`, alpha 1 and 2.5 (fine still detail), from first-pass statistics at one quantiser: the
    /// bits it spends against its budget.
    fn second_pass_spend(n: usize) -> f64 {
        let fps = 24.0;
        let kind = |i: usize| match i % 24 {
            0 => SliceType::I,
            k if k % 3 == 0 => SliceType::P,
            _ => SliceType::B,
        };
        let q1 = qp2qscale(34.0);
        let bits1 = |i: usize| -> f64 {
            let busy = i < n;
            match kind(i) {
                SliceType::I => 900_000.0,
                SliceType::P if busy => 500_000.0,
                SliceType::P => 150_000.0,
                _ if busy => 150_000.0,
                _ => 20_000.0,
            }
        };
        let frames: Vec<FrameStat> =
            (0..2 * n).map(|i| FrameStat { slice_type: kind(i), qscale: q1, bits: bits1(i) as u64, cplx: bits1(i) * q1 / 1000.0 }).collect();
        let first: f64 = (0..2 * n).map(bits1).sum();
        // aim at a third more than the first pass took: the calm scene comes out finer than in the first pass
        let kbps = (first * 4.0 / 3.0 * fps / (2 * n) as f64 / 1000.0) as u32;
        let stats = PassStats { fps, frames };
        let kind_rc = RateControl::plan_two_pass(&stats, kbps, TypeFactors::new(true));
        let mut rc = RateControl::new(kind_rc, fps, None, None, 24, 2, TypeFactors::new(true));
        for i in 0..2 * n {
            let qp = rc.frame_qp(kind(i), false, costs(1.0, 1.0), i, 1.0);
            let alpha = if i < n { 1.0 } else { 2.5 };
            let bits = bits1(i) * (q1 / qp2qscale(qp)).powf(alpha);
            rc.update(kind(i), false, qp, costs(1.0, 1.0), bits as u64, 1.0);
        }
        rc.total_bits / (f64::from(kbps) * 1000.0 * (2 * n) as f64 / fps)
    }

    /// A second pass lands on its target when a scene after the first costs more for each step of the quantiser than
    /// the scenes before taught its size model: the model learns the new scene's sizes within a few frames, and the
    /// last frames do not spend what is not left.
    #[test]
    fn second_pass_lands_on_target_when_a_calm_scene_follows_a_busy_one() {
        for n in [48, 72] {
            let spend = second_pass_spend(n);
            assert!((spend - 1.0).abs() < 0.01, "{n} + {n} frames: {spend:.4} of the budget");
        }
    }

    /// A one-pass VBR after a second of like I, P and B frames coded at their budgets, with like frames in its lookahead.
    fn one_pass_after_a_second() -> RateControl {
        let fps = 24.0;
        let mut rc = RateControl::new(RcKind::Abr { kbps: 8_000 }, fps, Some(11_000), Some(22_000), 24, 2, TypeFactors::new(true));
        let budget = 8_000_000.0 / fps;
        let past_term = rate_term(1e6);
        for n in 0..24usize {
            let t = match n % 3 {
                _ if n == 0 => SliceType::I,
                1 => SliceType::P,
                _ => SliceType::B,
            };
            let past = (past_term * n as f64, n as f64);
            rc.set_lookahead(past, (past_term * 24.0, 24.0), past);
            let qp = rc.frame_qp(t, false, costs(2e6, 1e6), n, 1.0);
            let bits = match t {
                SliceType::I => 4.0 * budget,
                SliceType::P => 1.5 * budget,
                SliceType::B => 0.6 * budget,
            };
            rc.update(t, false, qp, costs(1e6, 1e6), bits as u64, 1.0);
        }
        rc.set_lookahead((past_term * 24.0, 24.0), (past_term * 24.0, 24.0), (past_term * 24.0, 24.0));
        rc
    }

    /// The QP a one-pass VBR plans for a P frame after a second of like I, P and B frames coded at their budgets, with
    /// the lookahead's frames `ahead` times as complex (against the frame before them) as those.
    fn p_qp_with_lookahead(ahead: f64) -> f64 {
        let mut rc = one_pass_after_a_second();
        let past_term = rate_term(1e6);
        rc.set_lookahead((past_term * 24.0, 24.0), (rate_term(1e6 * ahead) * 24.0, 24.0), (past_term * 24.0, 24.0));
        rc.frame_qp(SliceType::P, false, costs(2e6, 1e6), 24, 1.0)
    }

    /// One pass plans an I frame by its content cost when the lookahead found it: an I frame whose content the P frame
    /// after it codes for an eighth of the I frame's intra cost (a still picture the GOP takes over) is coded finer than
    /// by its intra cost, and one whose content costs as much as its intra cost as by its intra cost.
    #[test]
    fn one_pass_plans_an_i_frame_by_what_the_p_frame_after_it_costs() {
        let i_qp = |content| one_pass_after_a_second().frame_qp(SliceType::I, false, FrameCosts { intra: 8e6, inter: 1e6, content }, 24, 1.0);
        let (by_intra, still, busy) = (i_qp(None), i_qp(Some(1e6)), i_qp(Some(8e6)));
        assert!(still < by_intra - 2.0, "QP {still:.2} by a still picture's content cost, {by_intra:.2} by the intra cost");
        assert!((busy - by_intra).abs() < 1e-9, "QP {busy:.2} by a content cost as high as the intra cost, {by_intra:.2} by the intra cost");
    }

    /// After a second of black, the pictures ahead are not busier than the one being planned because the black was empty:
    /// no bits are kept back for them, and the first seconds of the picture are coded as without the lookahead.
    #[test]
    fn one_pass_keeps_nothing_back_for_like_frames_after_black() {
        let (black, picture) = (costs(1_000.0, 500.0), costs(8e6, 1e6));
        let qps = |lookahead: bool| {
            let mut rc = RateControl::new(RcKind::Abr { kbps: 8_000 }, 24.0, None, None, 250, 2, TypeFactors::new(true));
            let mut seen = (0.0, 0.0);
            (0..72usize)
                .map(|n| {
                    let (t, c) = match n {
                        0 | 24 => (SliceType::I, if n == 0 { black } else { picture }),
                        _ => (if n % 3 == 1 { SliceType::P } else { SliceType::B }, if n < 24 { black } else { picture }),
                    };
                    let shown_before = seen;
                    seen = (seen.0 + rate_term(c.inter), seen.1 + 1.0);
                    // two seconds of the picture ahead
                    let ahead = if lookahead { (rate_term(picture.inter) * 48.0, 48.0) } else { (0.0, 0.0) };
                    rc.set_lookahead(seen, ahead, shown_before);
                    let qp = rc.frame_qp(t, false, c, n, 1.0);
                    rc.update(t, false, qp, c, (0.5 * c.of(t) / qp2qscale(qp)) as u64, 1.0);
                    qp
                })
                .skip(24)
                .collect::<Vec<f64>>()
        };
        let (with, without) = (qps(true), qps(false));
        let apart = with.iter().zip(&without).map(|(a, b)| (a - b).abs()).fold(0.0, f64::max);
        assert!(apart < 0.1, "up to {apart:.2} QP from the plan without a lookahead: {with:.1?} and {without:.1?}");
    }

    /// The display number of the frame coded at `k`: an I frame, then groups of a P frame and the two B-frames shown
    /// before it, coded after it.
    fn shown_at(k: usize) -> usize {
        match k {
            0 => 0,
            _ if k % 3 == 1 => k + 2,
            _ => k - 1,
        }
    }

    /// A one-pass VBR at 8 Mbit/s over `n` frames coded as [`shown_at`] orders them: the frame coded at `k` costs
    /// `coded(k)`, the frame shown at `d` has the term `shown(d)` against the frame before it, and a P frame's group
    /// leaves the lookahead with it. With `lookahead`, two seconds of frames of the term `ahead` are in it. For each
    /// frame, its QP, how many times the virtual history is priced at, and the lookahead's credit.
    fn plan_groups(n: usize, coded: impl Fn(usize) -> FrameCosts, shown: impl Fn(usize) -> f64, ahead: f64, lookahead: bool) -> Vec<(f64, f64, f64)> {
        let mut rc = RateControl::new(RcKind::Abr { kbps: 8_000 }, 24.0, None, None, 250, 2, TypeFactors::new(true));
        let prefix = |d: usize| ((0..d).map(&shown).sum::<f64>(), d as f64);
        let ahead = if lookahead { (ahead * 48.0, 48.0) } else { (0.0, 0.0) };
        (0..n)
            .map(|k| {
                let t = match k {
                    0 => SliceType::I,
                    _ if k % 3 == 1 => SliceType::P,
                    _ => SliceType::B,
                };
                let left = if k == 0 { 1 } else { 3 * ((k - 1) / 3) + 4 };
                rc.set_lookahead(prefix(left), ahead, prefix(shown_at(k)));
                let c = coded(k);
                let qp = rc.frame_qp(t, false, c, k, 1.0);
                let planned = (qp, rc.busier_ahead(), rc.credit);
                rc.update(t, false, qp, c, (0.5 * c.of(t) / qp2qscale(qp)) as u64, 1.0);
                planned
            })
            .collect()
    }

    /// After about a second of black, with the picture starting at a P frame (coded at 25, shown at 27), which is planned
    /// before the two B-frames shown before it, still black, that leave the lookahead with it: they are not counted
    /// among the frames since the model started over, so the frames ahead, like the picture, are not taken for busier,
    /// and the half second before the lookahead's credit takes over is coded as without the lookahead.
    #[test]
    fn one_pass_does_not_count_black_b_frames_shown_before_the_picture_it_starts_over_with() {
        let (black, picture) = (costs(1_000.0, 500.0), costs(8e6, 1e6));
        let coded = |k: usize| if shown_at(k) < 27 { black } else { picture };
        let shown = |d: usize| rate_term(if d < 27 { black.inter } else { picture.inter });
        let qps = |lookahead: bool| {
            plan_groups(37, coded, shown, rate_term(picture.inter), lookahead).into_iter().skip(25).map(|f| f.0).collect::<Vec<f64>>()
        };
        let (with, without) = (qps(true), qps(false));
        let apart = with.iter().zip(&without).map(|(a, b)| (a - b).abs()).fold(0.0, f64::max);
        assert!(apart < 0.1, "up to {apart:.2} QP from the plan without a lookahead: {with:.1?} and {without:.1?}");
    }

    /// The model starts over with a B-frame (coded at 26, shown at 25), planned after the P frame shown after it (coded
    /// at 25, not busy enough to): that P frame and the other B-frame, shown after it, count among the frames since.
    /// They are busier than the frames ahead, so those are not taken for busier, and until the lookahead's credit takes
    /// over the frames are coded as without the lookahead.
    #[test]
    fn one_pass_counts_the_frames_shown_after_a_b_frame_it_starts_over_with() {
        let (black, picture) = (costs(1_000.0, 500.0), costs(8e6, 1e6));
        let coded = |k: usize| if k < 26 { black } else { picture };
        let shown = |d: usize| {
            rate_term(match d {
                _ if d < 25 => black.inter,
                25 => 0.25e6,
                26 | 27 => 4e6,
                _ => picture.inter,
            })
        };
        // the credit takes over at 37, once 12 frames shown after those three have left the lookahead
        let qps = |lookahead: bool| {
            plan_groups(37, coded, shown, rate_term(picture.inter), lookahead).into_iter().skip(26).map(|f| f.0).collect::<Vec<f64>>()
        };
        let (with, without) = (qps(true), qps(false));
        let apart = with.iter().zip(&without).map(|(a, b)| (a - b).abs()).fold(0.0, f64::max);
        assert!(apart < 0.1, "up to {apart:.2} QP from the plan without a lookahead: {with:.1?} and {without:.1?}");
    }

    /// Busier frames ahead price the virtual history after the model started over until the lookahead's credit takes
    /// over, not beside it: with the picture starting at a P frame after two black B-frames shown before it, the credit
    /// counts those two too, and takes over before half a second of frames has been shown from the P frame on.
    #[test]
    fn one_pass_prices_busier_frames_ahead_until_the_credit_takes_over() {
        let (black, picture) = (costs(1_000.0, 500.0), costs(8e6, 1e6));
        let coded = |k: usize| if shown_at(k) < 27 { black } else { picture };
        let shown = |d: usize| rate_term(if d < 27 { black.inter } else { picture.inter });
        let planned = plan_groups(48, coded, shown, rate_term(4e6), true);
        assert!(planned[25].1 > 1.0 && planned[25].2 == 0.0, "after the model started over: {:?}", planned[25]);
        assert!(planned[34].2 != 0.0, "no credit 12 frames after the model started over: {:?}", planned[34]);
        let both: Vec<usize> = (0..48).filter(|&k| planned[k].1 != 1.0 && planned[k].2 != 0.0).collect();
        assert!(both.is_empty(), "frames priced by the frames ahead and credited: {both:?}");
    }

    /// One pass codes a frame finer when calmer frames are coming (the bits they leave are spent ahead of them) and
    /// coarser when busier ones are, than when the frames ahead are like the frames before.
    #[test]
    fn one_pass_spends_ahead_of_calm_frames_and_saves_for_busy_ones() {
        let (calm, like, busy) = (p_qp_with_lookahead(0.3), p_qp_with_lookahead(1.0), p_qp_with_lookahead(3.0));
        assert!(calm < like - 0.5 && busy > like + 0.5, "QP {calm:.2} with calm frames ahead, {like:.2} with like ones, {busy:.2} with busy ones");
    }

    /// A scan's plan gives frames budgets by their weights, the busy ones more, every frame's together the clip's; with
    /// a VBV cap, no second of frames more than the cap, and the calm frames what the busy ones cannot take.
    #[test]
    fn a_scan_plan_shares_the_clip_by_weight_within_the_cap() {
        let weights: Vec<f64> = (0..96).map(|k| if k < 48 { 1_000.0 } else { 8_000.0 }).collect();
        for cap in [None, Some(1.35)] {
            let Some(p) = ScanPlan::new(&weights, 1, 96, 24.0, cap) else { panic!("no plan for {cap:?}") };
            let (calm, busy) = (p.before(48.0), p.before(96.0) - p.before(48.0));
            assert!((p.before(96.0) - 96.0).abs() < 1e-6, "{cap:?}: {} budgets in all", p.before(96.0));
            assert!(calm < 48.0 && busy > 48.0, "{cap:?}: calm {calm:.1}, busy {busy:.1} budgets");
            match cap {
                // within a hundredth: the spread over a second takes in fewer frames at the ends of the clip
                Some(c) => {
                    let most = (0..96).map(|k| p.local(f64::from(k))).fold(0.0, f64::max);
                    assert!(busy <= 1.01 * c * 48.0 && most <= 1.01 * c, "busy {busy:.1} budgets, at most {most:.2} a frame");
                }
                None => assert!(calm < 0.5 * 48.0, "calm {calm:.1} budgets"),
            }
            // past the scan, a budget a frame
            assert!((p.before(100.0) - 100.0).abs() < 1e-6 && p.local(100.0) == 1.0);
        }
        // weights that do not describe the frames make no plan
        assert!(ScanPlan::new(&weights, 1, 97, 24.0, None).is_none() && ScanPlan::new(&[], 1, 0, 24.0, None).is_none());
    }

    #[test]
    fn two_pass_plan_caches_inclusive_suffixes() {
        let stats = PassStats {
            fps: 24.0,
            frames: vec![
                FrameStat { slice_type: SliceType::I, qscale: 1.0, bits: 2_000, cplx: 20.0 },
                FrameStat { slice_type: SliceType::P, qscale: 1.5, bits: 1_000, cplx: 10.0 },
                FrameStat { slice_type: SliceType::B, qscale: 2.0, bits: 500, cplx: 5.0 },
            ],
        };

        let RcKind::TwoPass(tp) = RateControl::plan_two_pass(&stats, 1_000, TypeFactors::new(false)) else {
            panic!("two-pass planning must return a two-pass rate-control plan");
        };

        let n = tp.plan.len();
        for (g, &alpha) in ALPHAS.iter().enumerate() {
            assert_eq!(tp.suffix[g].len(), n + 1);
            for i in 0..n {
                let want: f64 = (i..n).map(|k| tp.bits1[k] * (tp.q1[k] / tp.plan[k]).powf(alpha)).sum();
                assert!((tp.suffix[g][i] - want).abs() <= want * 1e-12);
            }
            assert_eq!(tp.suffix[g][n], 0.0);
        }
    }

    /// First-pass statistics of `gops` GOPs of an I frame and three P frames with two B-frames before each (coding
    /// order), all at qscale 10: the B-frames cost a tenth of a P frame, the I frame four P frames.
    fn gop_stats(gops: usize) -> PassStats {
        let mut frames = Vec::new();
        for _ in 0..gops {
            frames.push(FrameStat { slice_type: SliceType::I, qscale: 10.0, bits: 400_000, cplx: 1.0 });
            for _ in 0..3 {
                frames.push(FrameStat { slice_type: SliceType::P, qscale: 10.0, bits: 100_000, cplx: 1.0 });
                frames.extend([FrameStat { slice_type: SliceType::B, qscale: 10.0, bits: 10_000, cplx: 1.0 }; 2]);
            }
        }
        PassStats { frames, fps: 24.0 }
    }

    #[test]
    fn second_pass_codes_b_frames_coarser_and_i_frames_finer_than_p_frames() {
        let stats = gop_stats(4);
        let RcKind::TwoPass(tp) = RateControl::plan_two_pass(&stats, 2_000, TypeFactors::new(false)) else { panic!("two-pass plan expected") };
        for (i, f) in stats.frames.iter().enumerate() {
            // the reference coded last before a B-frame follows it in display order, the one before that precedes it
            let refs: Vec<f64> = (0..i).rev().filter(|&j| stats.frames[j].slice_type != SliceType::B).take(2).map(|j| tp.plan[j]).collect();
            match f.slice_type {
                SliceType::B => assert!(refs.iter().all(|&r| tp.plan[i] > r), "B-frame {i}: {} against references {refs:?}", tp.plan[i]),
                SliceType::I => assert!(tp.plan[i] < tp.plan[i + 1], "I frame {i}: {} against the P frame after it {}", tp.plan[i], tp.plan[i + 1]),
                SliceType::P => {}
            }
        }
    }

    #[test]
    fn second_pass_learns_how_sizes_follow_the_quantiser() {
        let stats = gop_stats(20);
        let RcKind::TwoPass(mut tp) = RateControl::plan_two_pass(&stats, 2_000, TypeFactors::new(false)) else { panic!("two-pass plan expected") };
        // frames that cost (qscale1 / qscale)^3 times their first-pass size, coded a little finer or coarser each
        for i in 0..stats.frames.len() {
            let q = 10.0 * [0.7, 1.0, 1.4][i % 3];
            tp.learn(i, q, tp.bits1[i] * (10.0 / q).powi(3));
        }
        let (a, alpha) = tp.model();
        assert!((alpha - 3.0).abs() < 0.3 && a.abs() < 0.1, "a {a:.3} alpha {alpha:.3}");
    }

    /// Frames planned together, before the first is coded, get the quantisers they would get one after the other, each
    /// coded at the size expected of it: what is set aside for a frame still to be coded is its size at the quantiser it
    /// is coded at, also when the buffer made that one coarser than its plan.
    #[test]
    fn a_frame_queued_behind_one_the_buffer_made_coarser_is_planned_as_if_that_one_were_coded() {
        // a B-frame of half the clip's bits and seven small ones, at about the target rate
        let frame = |bits: u64| FrameStat { slice_type: SliceType::B, qscale: 10.0, bits, cplx: 1.0 };
        let stats = PassStats { fps: 24.0, frames: [vec![frame(700_000)], vec![frame(100_000); 7]].concat() };
        let plan = || RateControl::plan_two_pass(&stats, 4_200, TypeFactors::new(true));
        // the complexity whose size, as the rate model prices it, is the frame's first-pass one
        let cplx = |i: usize| stats.frames[i].bits as f64 * stats.frames[i].qscale / INITIAL_COEF[2];
        let qps = |vbv_kbits: Option<u32>, queued: bool| {
            let mut rc = RateControl::new(plan(), stats.fps, vbv_kbits.map(|_| 8_000), vbv_kbits, 24, 2, TypeFactors::new(true));
            let first = rc.frame_qp(SliceType::B, false, costs(1.0, cplx(0)), 0, 1.0);
            if !queued {
                let bits = stats.frames[0].bits as f64 * stats.frames[0].qscale / qp2qscale(first);
                rc.update(SliceType::B, false, first, costs(1.0, cplx(0)), bits as u64, 1.0);
            }
            (first, rc.frame_qp(SliceType::B, false, costs(1.0, cplx(1)), 1, 1.0))
        };
        let planned = qps(None, true);
        let (held, queued) = qps(Some(500), true);
        let (_, coded) = qps(Some(500), false);
        assert!(held > planned.0 + 3.0, "the buffer makes the first frame coarser: QP {held:.2}, planned {:.2}", planned.0);
        assert!((queued - coded).abs() < 0.1, "QP {queued:.2} behind the queued first frame, {coded:.2} once it is coded");
        assert!(queued < planned.1 - 1.0, "QP {queued:.2} with what the first frame left, {:.2} when it took its plan", planned.1);
    }

    /// The QPs one-pass ABR plans for frames of `types` (coding order), each of which comes out at the size a fixed
    /// per-type coefficient gives at its QP.
    fn abr_qps(keyint: u32, bframes: u8, types: &[SliceType]) -> Vec<f64> {
        let mut rc = RateControl::new(RcKind::Abr { kbps: 1_000 }, 24.0, None, None, keyint, bframes, TypeFactors::new(false));
        types
            .iter()
            .map(|&t| {
                let (cplx, coef) = match t {
                    SliceType::I => (400_000.0, 0.6),
                    SliceType::P => (150_000.0, 0.8),
                    SliceType::B => (100_000.0, 0.1),
                };
                let qp = rc.frame_qp(t, false, costs(cplx, cplx), 0, 1.0);
                rc.update(t, false, qp, costs(cplx, cplx), (coef * cplx / qp2qscale(qp)) as u64, 1.0);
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
        let mut rc = RateControl::new(RcKind::Abr { kbps: 1_000 }, 24.0, None, None, 250, 2, TypeFactors::new(false));
        let budget = 1_000_000.0 / 24.0;
        let mut code = |t, cplx, bits: f64| {
            let qp = rc.frame_qp(t, false, costs(cplx, cplx), 0, 1.0);
            rc.update(t, false, qp, costs(cplx, cplx), bits as u64, 1.0);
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
        let (black, detailed) = (costs(7_000.0, 7_000.0), costs(100_000.0, 100_000.0));
        let mut rc = RateControl::new(RcKind::Abr { kbps: 1_000 }, 24.0, Some(1_000), Some(4_000), 250, 2, TypeFactors::new(false));
        for (t, bits) in [(I, 500), (P, 60_000)] {
            let qp = rc.frame_qp(t, false, black, 0, 1.0);
            rc.update(t, false, qp, black, bits, 1.0);
        }
        let vbv_fill = rc.vbv_fill;
        let qps = [black, detailed].map(|c| rc.frame_qp(B, false, c, 0, 1.0));
        assert_eq!(rc.coef, INITIAL_COEF, "the detailed B-frame starts the model over");
        rc.update(B, false, qps[0], black, 200, 1.0);
        assert_eq!((rc.coef, rc.coef_n, rc.type_n, rc.sum_s), (INITIAL_COEF, [0; 4], [0; 4], 0.0), "the black one teaches it nothing");
        rc.update(B, false, qps[1], detailed, 30_000, 1.0);
        assert_eq!((rc.coef_n, rc.type_n), ([0, 0, 1, 0], [0, 0, 1, 0]));
        assert!(
            (rc.coef[2] * detailed.inter / qp2qscale(qps[1]) - 30_000.0).abs() < 1e-6,
            "the detailed one is its first measurement: {}",
            rc.coef[2]
        );
        // the bits of both still count
        assert_eq!((rc.frames, rc.total_bits), (4, 90_700.0));
        assert!((rc.vbv_fill - (vbv_fill - 30_200.0 + 2.0 * 1_000_000.0 / 24.0)).abs() < 1e-6);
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
