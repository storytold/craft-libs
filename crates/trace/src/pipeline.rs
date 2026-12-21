use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use super::layers::{Layers, parallel_map_at_most};
use super::params::{Method, Mode, TraceParams};
use super::raster::{Raster, TraceError};
use super::{AtomicUsize, PathData, Quantized, TRANSPARENT, TracedGradient, TracedShape, deblock, gradient, group, logo, quantize, smooth};

/// One traced shape: an outer contour plus its holes, filled with `color`, or (with `stroke`)
/// lines stroked with it.
#[derive(Clone, Debug, PartialEq)]
pub struct TracedPath {
    /// In pixel coordinates (x right, y down; the image spans `0..width × 0..height`).
    pub path: PathData,
    pub color: [u8; 3],
    /// Filled pixel count of the component the path came from.
    pub pixels: usize,
    /// Create Strokes: the path is stroked this wide (px), not filled (centre lines, or the
    /// outlines of wider areas without Fills).
    pub stroke: Option<f64>,
    /// Shapes: the shape the path is, exactly (`path` is that shape's outline).
    pub shape: Option<TracedShape>,
    /// Gradients: the linear gradient the path is filled with (`color` is its middle colour).
    pub gradient: Option<TracedGradient>,
    /// Create Strokes: the stroke's ends are square (a cap that goes half the width past the
    /// path's end, cut straight), as the line's ink is; otherwise round.
    pub square_caps: bool,
}

/// The traced result, bottom-most path first.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TraceResult {
    pub paths: Vec<TracedPath>,
    /// Colours actually used.
    pub palette: Vec<[u8; 3]>,
    /// Auto Grouping: for each of `paths`, the path it lies inside, if any (empty without the
    /// option). Each path drawn together with those inside it, in the order they have here, paints
    /// what `paths` paints in its order.
    pub parents: Vec<Option<usize>>,
    /// Keep Colors: the colors listed in [`TraceParams::keep_colors`] (as written) that no color
    /// the trace found matches, so that nothing of them is traced. (Flat Logo mode: empty.)
    pub keep_unmatched: Vec<String>,
    /// Keep Colors: whether Ignore Color left out every color the trace found that a listed color
    /// matches, so that none of them was traced. (Flat Logo mode: false.)
    pub keep_ignored: bool,
    /// Flat Logo: the size in pixels the image was traced at when it was averaged down first;
    /// `None` when it was traced at its own size.
    pub worked_at: Option<(u32, u32)>,
}

impl TraceResult {
    pub fn anchor_count(&self) -> usize {
        self.paths.iter().map(|p| p.path.anchor_count()).sum()
    }
}

fn is_white(c: [u8; 3]) -> bool {
    c.iter().all(|&v| v >= 245)
}

/// Whether Ignore Color leaves palette colour `c` out: `target` is the colour picked (`None`: white).
pub(crate) fn is_ignored(c: [u8; 3], target: Option<[u8; 3]>) -> bool {
    match target {
        None => is_white(c),
        Some(t) => (0..3).map(|k| (f64::from(c[k]) - f64::from(t[k])).powi(2)).sum::<f64>() <= 30.0 * 30.0 || (is_white(t) && is_white(c)),
    }
}

/// Whether Keep Colors traces palette color `c`: every color when `keep` is empty, else those
/// Ignore Color would match to one of `keep`.
fn is_kept(c: [u8; 3], keep: &[[u8; 3]]) -> bool {
    keep.is_empty() || keep.iter().any(|&k| is_ignored(c, Some(k)))
}

/// For each color of `palette`, whether it is left out of every area: Ignore Color's when it
/// leaves out the whole color (`ignore`, `None` for white) and those Keep Colors does not list
/// (`keep`).
pub(crate) fn left_out(palette: &[[u8; 3]], params: &TraceParams, ignore: Option<[u8; 3]>, keep: &[[u8; 3]]) -> Vec<bool> {
    palette.iter().map(|&c| (drops_color(params) && is_ignored(c, ignore)) || !is_kept(c, keep)).collect()
}

/// Whether Ignore Color leaves out every area of its color (not only the background).
pub(crate) fn drops_color(params: &TraceParams) -> bool {
    params.ignore_white && !params.ignore_background
}

/// Ignore Color, background only: clears to [`TRANSPARENT`] every area of a label `ignored` leaves
/// out that reaches the image's edge, through neighbors above, below and to either side. It fills
/// one run of a row at a time, and fills from one edge pixel at a time.
pub(crate) fn clear_background(labels: &mut [u16], w: usize, h: usize, ignored: &[bool]) {
    let (last_row, last_col) = (h.saturating_sub(1) * w, w.saturating_sub(1));
    let mut seeds = Vec::new();
    for edge in (0..w).flat_map(|x| [x, last_row + x]).chain((0..h).flat_map(|y| [y * w, y * w + last_col])) {
        seeds.push(edge);
        fill_left_out(labels, w, h, ignored, &mut seeds);
    }
}

/// Clears to [`TRANSPARENT`] the left-out areas that `seeds` reach, and empties `seeds`.
fn fill_left_out(labels: &mut [u16], w: usize, h: usize, ignored: &[bool], seeds: &mut Vec<usize>) {
    let left_out = |labels: &[u16], i: usize| labels.get(i).is_some_and(|&l| ignored.get(l as usize).copied().unwrap_or(false));
    while let Some(i) = seeds.pop() {
        if !left_out(labels, i) {
            continue;
        }
        // The run of left-out pixels along the row through `i`.
        let row = i - i % w;
        let (mut a, mut b) = (i, i + 1);
        while a > row && left_out(labels, a - 1) {
            a -= 1;
        }
        while b < row + w && left_out(labels, b) {
            b += 1;
        }
        if let Some(run) = labels.get_mut(a..b) {
            run.fill(TRANSPARENT);
        }
        // A seed at the start of each run of left-out pixels next to it in the rows above and below.
        for next in [row.checked_sub(w), Some(row + w).filter(|&r| r < w * h)].into_iter().flatten() {
            let mut inside = false;
            for x in a - row..b - row {
                let here = left_out(labels, next + x);
                if here && !inside {
                    seeds.push(next + x);
                }
                inside = here;
            }
        }
    }
}

/// A box of pixels: `(x0, y0, x1, y1)`, the far sides excluded.
type PixelBox = (usize, usize, usize, usize);

/// Each of `n` palette entries' pixel count in `labels`, and the box its pixels lie in within
/// `traced` (`labels` with Ignore Color's background [`TRANSPARENT`]). A layer is traced within its
/// box, so a color whose background is left out is traced within the box of its remaining areas.
pub(crate) fn label_extents(labels: &[u16], traced: &[u16], w: usize, n: usize) -> (Vec<usize>, Vec<Option<PixelBox>>) {
    let same_labels = std::ptr::eq(labels, traced);
    let mut counts = vec![0usize; n];
    if !same_labels {
        for &l in labels {
            if let Some(c) = counts.get_mut(l as usize) {
                *c += 1;
            }
        }
    }
    let mut boxes: Vec<Option<PixelBox>> = vec![None; n];
    for (i, &l) in traced.iter().enumerate() {
        if let Some(b) = boxes.get_mut(l as usize) {
            // Without a separate cleared image, this same pass also counts the original labels.
            if same_labels {
                counts[l as usize] += 1;
            }
            let (x, y) = (i % w, i / w);
            *b = Some(b.map_or((x, y, x + 1, y + 1), |b| (b.0.min(x), b.1.min(y), b.2.max(x + 1), b.3.max(y + 1))));
        }
    }
    (counts, boxes)
}

/// Trace `img` with `params`. Failures (an image Logo mode refuses, say) give an empty result: use
/// [`trace_within`] to see why.
pub fn trace(img: &Raster, params: &TraceParams) -> TraceResult {
    // No trace has more than `usize::MAX` anchors.
    trace_within(img, params, usize::MAX).unwrap_or_default()
}

/// Trace `img` with `params`, giving up with [`TraceError::TooComplex`] once the paths have more
/// than `max_anchors` anchor points (a photo traced at high fidelity can make millions). The
/// colour layers are traced in parallel where threads are available.
pub fn trace_within(img: &Raster, params: &TraceParams, max_anchors: usize) -> Result<TraceResult, TraceError> {
    trace_watched(img, params, max_anchors, &|_, _| true)
}

/// [`trace_within`], telling `steps` how far it has got: `steps(done, total)` after each stage
/// that prepares the colour layers (`total` 0 while they aren't known yet) and after each colour
/// layer, from whichever thread traced it. Overlapping with Fills (without Create Strokes) counts
/// in finer units instead: a share of `total` after each pass of each layer, in every round of
/// enclosed areas (see `Layers::stacked`). Once `steps` answers `false` the trace stops at the
/// next stage or layer with [`TraceError::Cancelled`].
pub fn trace_watched(
    img: &Raster,
    params: &TraceParams,
    max_anchors: usize,
    steps: &(dyn Fn(u64, u64) -> bool + Sync),
) -> Result<TraceResult, TraceError> {
    if !traceable(img) {
        return Ok(TraceResult::default());
    }
    let out = trace_paths(img, params, max_anchors, steps)?;
    Ok(grouped(out, img, params))
}

/// Whether `img` has pixels, as many as its size says.
fn traceable(img: &Raster) -> bool {
    let (w, h) = (img.width as usize, img.height as usize);
    w > 0 && h > 0 && w.checked_mul(h).and_then(|n| n.checked_mul(4)) == Some(img.rgba.len())
}

/// `out` with Auto Grouping's parents (see [`TraceResult::parents`]) when `params` asks for them.
fn grouped(mut out: TraceResult, img: &Raster, params: &TraceParams) -> TraceResult {
    if params.auto_grouping {
        // Abutting areas cannot overlap; stacked layers, Logo's shapes and stroked lines can.
        let stacked = params.method == Method::Overlapping || params.mode == Mode::Logo || params.strokes;
        out.parents = group::parents(&out.paths, img.width as usize, img.height as usize, stacked);
    }
    out
}

/// How far a trace has got: see [`trace_watched`].
type Steps<'s> = &'s (dyn Fn(u64, u64) -> bool + Sync);

fn trace_paths(img: &Raster, params: &TraceParams, max_anchors: usize, steps: Steps) -> Result<TraceResult, TraceError> {
    let p = match prepare(Source::Borrowed(img), params, max_anchors, steps)? {
        Begun::Done(out) => return Ok(out),
        Begun::Layers(p) => p,
    };
    if p.stacks() {
        let paths = p.job(0).stacked(&p.layers, p.largest(), steps)?;
        return Ok((*p).finish_stacked(paths));
    }
    let traced = {
        let job = p.job(0);
        // A layer takes about ten bytes a pixel of its box while it is traced (its mask, the labels
        // of its components, the stack that fills them, its edges): as many layers at a time as fit
        // in half a gigabyte, so that a large image is not traced at the cost of gigabytes.
        let at_a_time = ((512 << 20) / (p.largest() * 10)).max(1);
        let total = p.layers.len() as u64;
        if !steps(0, total) {
            return Err(TraceError::Cancelled);
        }
        // Once stopped, the layers not started yet are skipped.
        let (done, stopped) = (AtomicU64::new(0), AtomicBool::new(false));
        let traced = parallel_map_at_most(at_a_time, &p.layers, |&(r, ci)| {
            if stopped.load(Ordering::Relaxed) {
                return None;
            }
            let paths = job.layer(r, ci);
            if !steps(done.fetch_add(1, Ordering::Relaxed) + 1, total) {
                stopped.store(true, Ordering::Relaxed);
            }
            paths
        });
        if stopped.load(Ordering::Relaxed) {
            return Err(TraceError::Cancelled);
        }
        traced
    };
    (*p).finish(traced)
}

/// The image a trace works from: borrowed for the length of one call, or shared, for a trace
/// made a part at a time ([`TraceSteps`]).
enum Source<'a> {
    Borrowed(&'a Raster),
    Shared(Arc<Raster>),
}

impl std::ops::Deref for Source<'_> {
    type Target = Raster;
    fn deref(&self) -> &Raster {
        match self {
            Source::Borrowed(img) => img,
            Source::Shared(img) => img,
        }
    }
}

/// A trace with its color layers found and ordered, none of them traced yet.
struct Prepared<'a> {
    src: Source<'a>,
    /// A copy with a JPEG's block edges (see `deblock`) or a photo's noise (see `smooth`) smoothed
    /// away, traced in its place.
    smoothed: Option<Raster>,
    params: TraceParams,
    q: Quantized,
    /// Ignore Color, background only: `q.labels` with the background [`TRANSPARENT`].
    cleared: Option<Vec<u16>>,
    rank: Vec<usize>,
    left_out: Vec<bool>,
    boxes: Vec<Option<PixelBox>>,
    gradients: Vec<Option<TracedGradient>>,
    bw_tones: [f64; 2],
    /// The layers to trace, bottom first: `(rank, palette entry)`.
    layers: Vec<(usize, usize)>,
    keep_unmatched: Vec<String>,
    keep_ignored: bool,
    max_anchors: usize,
}

/// What preparing a trace gives: the whole result (Logo mode), or its layers to trace.
enum Begun<'a> {
    Done(TraceResult),
    Layers(Box<Prepared<'a>>),
}

impl Prepared<'_> {
    /// What tracing one of the layers needs, with `anchors` anchor points made so far.
    fn job(&self, anchors: usize) -> Layers<'_> {
        Layers {
            q: &self.q,
            traced: self.cleared.as_deref().unwrap_or(&self.q.labels),
            rank: &self.rank,
            params: &self.params,
            img: self.smoothed.as_ref().unwrap_or(&*self.src),
            left_out: self.left_out.clone(),
            boxes: self.boxes.clone(),
            gradients: &self.gradients,
            bw_tones: self.bw_tones,
            style: self.params.outline_style(),
            w: self.src.width as usize,
            h: self.src.height as usize,
            anchors: AtomicUsize::new(anchors),
            max_anchors: self.max_anchors,
        }
    }

    /// Whether the layers are traced together: Overlapping with Fills fills each shape whole and
    /// traces what it encloses again above it (see `Layers::stacked`). Lines (Create Strokes) and
    /// outlines (no Fills) are traced a layer at a time.
    fn stacks(&self) -> bool {
        self.params.method == Method::Overlapping && self.params.fills && !self.params.strokes
    }

    /// The largest mask allocation in pixels (at least 1).
    fn largest(&self) -> usize {
        // An overlapping layer's mask spans its own pixels and those of every
        // retained layer above it. The bottom layer's extent bounds all the
        // others, including the masks restricted to an area in a stacked trace.
        if self.params.method == Method::Overlapping {
            let mut extent: Option<PixelBox> = None;
            for (&b, &excluded) in self.boxes.iter().zip(&self.left_out) {
                if !excluded && let Some(b) = b {
                    extent = Some(extent.map_or(b, |e| (e.0.min(b.0), e.1.min(b.1), e.2.max(b.2), e.3.max(b.3))));
                }
            }
            return extent.map_or(1, |b| (b.2 - b.0) * (b.3 - b.1)).max(1);
        }
        self.boxes.iter().flatten().map(|b| (b.2 - b.0) * (b.3 - b.1)).max().unwrap_or(1).max(1)
    }

    /// The result of `paths`, the layers traced together ([`Prepared::stacks`]).
    fn finish_stacked(self, paths: Vec<TracedPath>) -> TraceResult {
        let mut out = TraceResult { paths, keep_unmatched: self.keep_unmatched, keep_ignored: self.keep_ignored, ..TraceResult::default() };
        // The colors used, bottom layer first.
        for &(_, ci) in &self.layers {
            if let Some(&color) = self.q.palette.get(ci)
                && !out.palette.contains(&color)
                && out.paths.iter().any(|p| p.color == color)
            {
                out.palette.push(color);
            }
        }
        out
    }

    /// The result of `traced`, the paths of each of [`Prepared::layers`] in order (`None` for a
    /// layer that passed the anchor maximum).
    fn finish(self, traced: Vec<Option<Vec<TracedPath>>>) -> Result<TraceResult, TraceError> {
        let mut out = TraceResult { keep_unmatched: self.keep_unmatched, keep_ignored: self.keep_ignored, ..TraceResult::default() };
        for (paths, &(_, ci)) in traced.into_iter().zip(&self.layers) {
            let paths = paths.ok_or(TraceError::TooComplex { max: self.max_anchors })?;
            // A layer with no paths adds no color to the palette.
            if paths.is_empty() {
                continue;
            }
            out.paths.extend(paths);
            let color = self.q.palette[ci];
            if !out.palette.contains(&color) {
                out.palette.push(color);
            }
        }
        Ok(out)
    }
}

/// A trace made a part at a time, for a caller with no thread to trace on that must let other
/// work run between the parts (the web build). The first [`TraceSteps::step`] finds the color
/// layers and each later one traces one layer, bottom first, one at a time (Overlapping with
/// Fills, without Create Strokes, traces all of them in the second step, as its layers are traced
/// together); the result is the one [`trace_within`] gives.
pub struct TraceSteps {
    img: Arc<Raster>,
    params: TraceParams,
    max_anchors: usize,
    state: StepState,
}

enum StepState {
    Start,
    /// The layers found, the paths of those traced so far, and their anchor points.
    Layers(Box<Prepared<'static>>, Vec<Option<Vec<TracedPath>>>, usize),
    Finished,
}

impl TraceSteps {
    /// A trace of `img` with `params` that gives up with [`TraceError::TooComplex`] once the paths
    /// have more than `max_anchors` anchor points; nothing is done until [`TraceSteps::step`].
    pub fn new(img: Arc<Raster>, params: TraceParams, max_anchors: usize) -> Self {
        Self { img, params, max_anchors, state: StepState::Start }
    }

    /// Does the next part → the result once the last part is done, `None` before it. After the
    /// result or an error, each call gives `None`.
    pub fn step(&mut self) -> Result<Option<TraceResult>, TraceError> {
        let (prepared, mut traced, anchors) = match std::mem::replace(&mut self.state, StepState::Finished) {
            StepState::Finished => return Ok(None),
            StepState::Start => {
                if !traceable(&self.img) {
                    return Ok(Some(TraceResult::default()));
                }
                match prepare(Source::Shared(Arc::clone(&self.img)), &self.params, self.max_anchors, &|_, _| true)? {
                    Begun::Done(out) => return Ok(Some(grouped(out, &self.img, &self.params))),
                    Begun::Layers(p) if p.layers.is_empty() => return (*p).finish(vec![]).map(|out| Some(grouped(out, &self.img, &self.params))),
                    Begun::Layers(p) => {
                        let traced = Vec::with_capacity(p.layers.len());
                        self.state = StepState::Layers(p, traced, 0);
                        return Ok(None);
                    }
                }
            }
            StepState::Layers(p, traced, anchors) => (p, traced, anchors),
        };
        if prepared.stacks() {
            let paths = prepared.job(0).stacked(&prepared.layers, prepared.largest(), &|_, _| true)?;
            return Ok(Some(grouped((*prepared).finish_stacked(paths), &self.img, &self.params)));
        }
        // With every layer traced already the result is finished below.
        let mut anchors = anchors;
        if let Some(&(r, ci)) = prepared.layers.get(traced.len()) {
            let job = prepared.job(anchors);
            let paths = job.layer(r, ci);
            anchors = job.anchors.load(Ordering::Relaxed);
            traced.push(Some(paths.ok_or(TraceError::TooComplex { max: self.max_anchors })?));
        }
        if traced.len() < prepared.layers.len() {
            self.state = StepState::Layers(prepared, traced, anchors);
            return Ok(None);
        }
        (*prepared).finish(traced).map(|out| Some(grouped(out, &self.img, &self.params)))
    }
}

/// Finds the color layers of `src` traced with `params` and the order they stack in, telling
/// `steps(0, 0)` after each stage; Logo mode traces the whole image at once.
fn prepare<'a>(src: Source<'a>, params: &TraceParams, max_anchors: usize, steps: Steps) -> Result<Begun<'a>, TraceError> {
    let (w, h) = (src.width as usize, src.height as usize);
    // The colors Keep Colors traces (checked in every mode).
    let listed = params
        .keep_colors
        .iter()
        .map(|name| logo::parse_hex(name).ok_or_else(|| TraceError::BadPalette(name.clone())))
        .collect::<Result<Vec<_>, _>>()?;
    // After each stage before the colour layers, whose number isn't known yet.
    let go_on = || if steps(0, 0) { Ok(()) } else { Err(TraceError::Cancelled) };
    if params.mode == Mode::Logo {
        go_on()?;
        return logo::trace_logo(&src, params, max_anchors, steps).map(Begun::Done);
    }
    // The colour Ignore Color leaves out, if not white.
    let ignore = match &params.ignore_color {
        Some(name) if params.ignore_white => Some(logo::parse_hex(name).ok_or_else(|| TraceError::BadPalette(name.clone()))?),
        _ => None,
    };
    // A JPEG's 8 x 8 block edges are smoothed away first (see `deblock`).
    let strength = match params.mode {
        Mode::BlackAndWhite => deblock::BLACK_AND_WHITE,
        _ if params.colors > 16 => deblock::MANY_COLORS,
        _ => deblock::FEW_COLORS,
    };
    // A photo is traced from a copy with its noise smoothed away (see `smooth`); the deblocked copy is
    // dropped once it is smoothed.
    let photo = |img: &Raster| params.mode != Mode::BlackAndWhite && quantize::continuous_tone(img);
    let smoothed = match deblock::deblocked(&src, strength) {
        Some(deblocked) if photo(&deblocked) => Some(smooth::smoothed(&deblocked)),
        Some(deblocked) => Some(deblocked),
        None => photo(&src).then(|| smooth::smoothed(&src)),
    };
    let img = smoothed.as_ref().unwrap_or(&*src);
    go_on()?;
    // Gradients are found first and kept out of the palette: no colour is spent on bands of them.
    // Grayscale finds them in the image's grays (as its flat colours are), so their stops are gray.
    let grays = (params.gradients && params.mode == Mode::Grayscale).then(|| {
        let mut grays = img.clone();
        for p in grays.rgba.as_chunks_mut::<4>().0 {
            let g = quantize::luma(*p);
            p[..3].fill(g);
        }
        grays
    });
    let traced_as = grays.as_ref().unwrap_or(img);
    let found = (params.gradients && params.mode != Mode::BlackAndWhite).then(|| gradient::detect(traced_as)).filter(|f| !f.1.is_empty());
    go_on()?;
    let without = found.as_ref().map(|(of, _)| {
        let mut rest = img.clone();
        for (p, &g) in rest.rgba.as_chunks_mut::<4>().0.iter_mut().zip(of) {
            if g != u32::MAX {
                p[3] = 0;
            }
        }
        rest
    });
    let (mut q, rare) = quantize::quantize_keeping(without.as_ref().unwrap_or(img), params);
    go_on()?;
    // The semi-transparent edge of a cut-out image traces as the color beside it.
    let blended = if matches!(params.mode, Mode::Color | Mode::Grayscale) {
        quantize::settle_cut_edges(&mut q, img, params.mode == Mode::Grayscale)
    } else {
        Vec::new()
    };
    drop(without);
    // Each gradient is a palette entry of its own (its colour: the gradient's middle).
    let mut gradients: Vec<Option<TracedGradient>> = vec![None; q.palette.len()];
    if let Some((mut of, found)) = found {
        gradient::settle_edges(traced_as, &mut of, &found, &mut q.labels);
        let first = q.palette.len();
        for (l, &g) in q.labels.iter_mut().zip(&of) {
            if g != u32::MAX {
                *l = u16::try_from(first + g as usize).unwrap_or(TRANSPARENT);
            }
        }
        q.palette.extend(found.iter().map(|g| g.color_at(g.start.midpoint(g.end)).map(|v| v.round().clamp(0.0, 255.0) as u8)));
        gradients.extend(found.into_iter().map(Some));
    }
    drop(grays);
    // Noise clears specks, not the regions of a rare colour Automatic kept on purpose.
    let keep: Vec<bool> = q.palette.iter().map(|c| rare.contains(c)).collect();
    // A speck far from the color around it joins the color beside it nearest its own pixels.
    let labs = quantize::palette_labs(&q.palette);
    let source =
        quantize::Source { labs: &labs, rgba: &img.rgba, blended: &blended, gray: matches!(params.mode, Mode::Grayscale | Mode::BlackAndWhite) };
    quantize::denoise_nearest(&mut q.labels, w, h, params.noise as usize, &keep, Some(&source));
    drop(blended);
    go_on()?;
    // Ignore Color, background only: the labels traced, with the ignored color's areas that reach
    // the edge left out. Its other areas are traced with the rest. Edges are still placed by
    // `q.labels`, as when the whole color is left out.
    let cleared = (params.ignore_white && params.ignore_background).then(|| {
        let ignored: Vec<bool> = q.palette.iter().map(|&c| is_ignored(c, ignore)).collect();
        let mut labels = q.labels.clone();
        clear_background(&mut labels, w, h, &ignored);
        labels
    });
    let (counts, boxes) = label_extents(&q.labels, cleared.as_deref().unwrap_or(&q.labels), w, q.palette.len());
    // Layers bottom → top: largest area first.
    let mut order: Vec<usize> = (0..q.palette.len()).filter(|&i| counts[i] > 0).collect();
    order.sort_by(|a, b| counts[*b].cmp(&counts[*a]).then(a.cmp(b)));
    if params.method == Method::Overlapping {
        // Stacked layers go by lightness instead, from the largest colour's end of the scale: each
        // layer reaches under those above it in the areas that hold its own color, so where two
        // colours meet, every layer between them in the stack that has a pixel in that area ends
        // on that same edge and shows through its anti-aliasing. Neighbours in a picture are
        // mostly neighbours in tone, and in this order they are neighbours in the stack too (by
        // area, an unrelated colour's edge would shine through as a hairline).
        let light = |i: usize| q.palette.get(i).map_or(0, |c| u32::from(c[0]) * 299 + u32::from(c[1]) * 587 + u32::from(c[2]) * 114);
        let first = order.first().copied();
        order.sort_by(|a, b| light(*a).cmp(&light(*b)).then(a.cmp(b)));
        if first.is_some_and(|f| order.iter().position(|&i| i == f).is_some_and(|at| at * 2 >= order.len())) {
            order.reverse();
        }
    }
    let mut rank = vec![usize::MAX; q.palette.len()];
    for (r, &i) in order.iter().enumerate() {
        rank[i] = r;
    }
    // Layers left out: Ignore Color's (all of a color's areas, unless only its background is left
    // out and some area remains), and those Keep Colors does not list. Abutting, the others are
    // traced as they are in the trace of every color; stacked, they do not reach under the colors
    // left out (see `Layers::ignored`).
    let left_out = left_out(&q.palette, params, ignore, &listed);
    let dropped = |ci: usize| {
        // The traced box is present exactly when some pixels of this color remain after clearing.
        let remains = cleared.is_some() && boxes.get(ci).is_some_and(Option::is_some);
        (params.ignore_white && is_ignored(q.palette[ci], ignore) && !remains) || left_out.get(ci).copied().unwrap_or(false)
    };
    let layers: Vec<(usize, usize)> = order.iter().copied().enumerate().filter(|&(_, ci)| !dropped(ci)).collect();
    // The listed colors that match none of the colors found.
    let keep_unmatched = params
        .keep_colors
        .iter()
        .zip(&listed)
        .filter(|&(_, &k)| !order.iter().any(|&ci| is_kept(q.palette[ci], &[k])))
        .map(|(name, _)| name.clone())
        .collect();
    // Every layer is left out although a listed color matches one: Ignore Color left those out.
    let keep_ignored = !listed.is_empty() && layers.is_empty() && order.iter().any(|&ci| is_kept(q.palette[ci], &listed));
    // Only Black and White traces read the paper and ink tones. Color and grayscale use their palette.
    let tones = if params.mode == Mode::BlackAndWhite { bw_tones(img, &q) } else { [255.0, 0.0] };
    let params = params.clone();
    Ok(Begun::Layers(Box::new(Prepared {
        src,
        smoothed,
        params,
        q,
        cleared,
        rank,
        left_out,
        boxes,
        gradients,
        bw_tones: tones,
        layers,
        keep_unmatched,
        keep_ignored,
        max_anchors,
    })))
}

/// The luminance of white and of black in a Black and White quantisation: what its lightest
/// white pixels and its darkest black ones have (the 98th and 2nd percentiles; pure white and
/// black where a side has no pixel). Not the means: where the black is thin lines, blurred or
/// scanned, most black pixels are part paper, their mean is a gray, and read against it the middle
/// of every line would count as more than all ink, now more and now less as the line crosses the
/// pixel rows, which put a ripple on its edges.
pub(crate) fn bw_tones(img: &Raster, q: &Quantized) -> [f64; 2] {
    let mut hist = [[0u64; 256]; 2];
    for (p, &l) in img.rgba.as_chunks::<4>().0.iter().zip(&q.labels) {
        if let Some(h) = hist.get_mut(l as usize) {
            h[((u32::from(p[0]) * 299 + u32::from(p[1]) * 587 + u32::from(p[2]) * 114 + 500) / 1000).min(255) as usize] += 1;
        }
    }
    // The luminance a share `at` of the side's pixels are darker than.
    let percentile = |h: &[u64; 256], at: f64, none: f64| {
        let total: u64 = h.iter().sum();
        let mut seen = 0;
        for (v, n) in h.iter().enumerate() {
            seen += n;
            if total > 0 && seen as f64 >= at * total as f64 {
                return v as f64;
            }
        }
        none
    };
    [percentile(&hist[0], 0.98, 255.0), percentile(&hist[1], 0.02, 0.0)]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn overlapping_mask_budget_spans_separated_colors() {
        let label = |x, y| {
            if (4..8).contains(&x) && (4..8).contains(&y) {
                0
            } else if (60..64).contains(&x) && (40..44).contains(&y) {
                1
            } else if (90..94).contains(&x) && (70..74).contains(&y) {
                2
            } else {
                TRANSPARENT
            }
        };
        let palette = vec![[0, 0, 0], [120, 120, 120], [255, 255, 255]];
        let img = Raster::from_fn(100, 80, |x, y| palette.get(label(x, y) as usize).map_or([0; 4], |&[r, g, b]| [r, g, b, 255]));
        let labels = (0..80).flat_map(|y| (0..100).map(move |x| label(x, y))).collect::<Vec<_>>();
        let (_, boxes) = label_extents(&labels, &labels, 100, palette.len());
        let mut prepared = Prepared {
            src: Source::Borrowed(&img),
            smoothed: None,
            params: TraceParams { method: Method::Overlapping, ..TraceParams::default() },
            q: Quantized { palette, labels },
            cleared: None,
            rank: vec![0, 1, 2],
            left_out: vec![false, false, true],
            boxes,
            gradients: vec![None; 3],
            bw_tones: [255.0, 0.0],
            layers: vec![(0, 0), (1, 1)],
            keep_unmatched: vec![],
            keep_ignored: false,
            max_anchors: usize::MAX,
        };

        // The lower layer's mask spans both retained colors. The excluded white
        // region does not contribute to its allocation.
        assert_eq!(prepared.largest(), (64 - 4) * (44 - 4));
        prepared.params.method = Method::Abutting;
        assert_eq!(prepared.largest(), 4 * 4);

        prepared.params.method = Method::Overlapping;
        prepared.left_out[1] = true;
        prepared.layers.pop();
        assert_eq!(prepared.largest(), 4 * 4);
    }
}
