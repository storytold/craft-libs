//! Every-line composer: a Knuth–Plass style total-fit line breaker.
//!
//! Boxes are the paragraph's glyphs, glue is its spaces, and penalties are break opportunities
//! after hyphens/dashes/CJK and at hyphenation points. The breaks minimise the sum of squared
//! (badness + penalty) demerits over the whole paragraph, plus a demerit when neighbouring lines
//! fall in fitness classes more than one apart (a tight line next to a loose one).
//!
//! - **Justified** lines: word spacing, letter spacing and glyph scaling may stretch and shrink
//!   within the paragraph's Justification options (each glyph's [`Flexibility`]); the badness comes from
//!   the stretch/shrink ratio, so loose lines are traded for evenly spaced ones.
//! - **Ragged** lines (left/centre/right aligned): spaces keep their width, so a line never
//!   shrinks (it must fit). The badness comes from the line's leftover space measured against a
//!   rag zone of a sixth of the line width, so the rag is even rather than full lines followed by
//!   a short one, and hyphenating costs less. The last line costs nothing unless it is shorter
//!   than a third of the width (a word or two left dangling).
//! - **Balanced** ragged lines: the last line is scored like the others, and loose lines aren't
//!   capped. For a number of lines their leftover space adds up to the same, so the breaks that
//!   cost least leave each line about as much: lines of about the same length. A line more leaves
//!   a whole line's width more, so balancing doesn't add lines.

/// Glyph measurements needed by the paragraph composer.
pub trait Glyph {
    /// The glyph's natural width.
    fn advance(&self) -> f64;
    /// Whether the glyph is a space (glue between words).
    fn is_space(&self) -> bool;
    /// Whether the glyph is a soft hyphen (a break opportunity that shows a hyphen when taken).
    fn is_soft_hyphen(&self) -> bool;
    /// Whether justification can vary this space. Tabs and format controls may be spaces without
    /// being adjustable word separators.
    fn is_word_space(&self) -> bool {
        self.is_space()
    }
    /// Whether letter-spacing shrink is limited by this glyph's remaining advance. Return false
    /// when this glyph carries a preceding cluster's or block's gap instead of its own.
    fn limits_letter_shrink(&self, _previous: Option<&Self>) -> bool {
        true
    }
}

/// Stretch and shrink available for a glyph.
pub trait Flexibility {
    /// How much the glyph's width may grow.
    fn stretch(&self) -> f64;
    /// How much the glyph's width may shrink.
    fn shrink(&self) -> f64;
    /// The individual ranges used by the detailed composer. Callers with only aggregate ranges
    /// may keep the default; callers with word, letter and glyph ranges should supply them.
    fn spacing(&self) -> SpacingFlex {
        SpacingFlex { glyph: (self.stretch(), self.shrink()), ..SpacingFlex::default() }
    }
}

/// Each kind of spacing's stretch (.0) and shrink (.1), in points.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct SpacingFlex {
    /// Word spaces.
    pub word: (f64, f64),
    /// Letter spacing.
    pub letter: (f64, f64),
    /// Glyph scaling.
    pub glyph: (f64, f64),
}

const HYPHEN_PENALTY: f64 = 50.0;
const DOUBLE_HYPHEN_DEMERITS: f64 = 3000.0;
const LINE_PENALTY: f64 = 10.0;
/// Demerits for adjacent lines whose fitness classes differ by more than one.
const ADJ_DEMERITS_JUSTIFIED: f64 = 10_000.0;
const ADJ_DEMERITS_RAGGED: f64 = 1_000.0;
/// Ragged lines only gain from hyphenation by filling the rag, so it costs less than in
/// justified text (where it also evens the word spacing).
const HYPHEN_PENALTY_RAGGED: f64 = 25.0;
/// Ragged text: leftover space is measured in units of this fraction of the line width.
const RAG_ZONE: f64 = 1.0 / 6.0;
/// Ragged text: a last line shorter than this fraction of the width is penalised, by how much
/// shorter it is in units of `SHORT_LAST_ZONE` of the width.
const SHORT_LAST: f64 = 1.0 / 3.0;
const SHORT_LAST_ZONE: f64 = 1.0 / 3.0;
/// Give up (fall back to the single-line composer) beyond this many active breakpoints.
const MAX_ACTIVE: usize = 4096;
const EPS: f64 = 1e-6;

/// A place a line may end: glyph index `end` (exclusive), plus the width of the hyphen that is
/// added when breaking there (0 = no hyphen).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Breakpoint {
    /// Index of the glyph the line ends before (exclusive).
    pub end: usize,
    /// Width of the hyphen added when breaking here; 0 when none is added.
    pub hyphen: f64,
}

/// How a paragraph is composed.
#[derive(Clone, Copy, Debug)]
pub struct Params {
    /// The last line is justified too (Justify All).
    pub justify_last: bool,
    /// Left/centre/right aligned text: spaces keep their width and lines are scored by their rag.
    pub ragged: bool,
    /// Maximum stretch ratio (justified) or leftover space in rag zones (ragged) of a line.
    pub tolerance: f64,
    /// Lines from this index on all have the same width, so their line numbers are interchangeable
    /// (keeps the number of active breakpoints small).
    pub uniform_from: usize,
    /// Hyphen Limit: the most consecutive lines that may end with a hyphen before a hyphenation
    /// point is no longer a break; 0 sets no limit. A soft hyphen stays a break and counts.
    pub hyphen_limit: usize,
}

/// A place a line may end: glyph index `end` (exclusive), plus the width of the hyphen that is
/// added when breaking there, and whether a hyphen is drawn.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DetailedBreakpoint {
    /// Index of the glyph the line ends before (exclusive).
    pub end: usize,
    /// Width of the hyphen added at the break.
    pub hyphen: f64,
    /// Whether a hyphen is drawn, including a visible zero-advance hyphen.
    pub drawn: bool,
}

/// How a paragraph is composed.
#[derive(Clone, Copy, Debug)]
pub struct DetailedParams {
    /// The last line is justified too (Justify All).
    pub justify_last: bool,
    /// Left/centre/right aligned text: spaces keep their width and lines are scored by their rag.
    pub ragged: bool,
    /// Maximum stretch ratio (justified) or leftover space in rag zones (ragged) of a line.
    pub tolerance: f64,
    /// Lines from this index on all have the same width, so their line numbers are interchangeable
    /// (keeps the number of active breakpoints small).
    pub uniform_from: usize,
    /// Hyphen Limit: the most consecutive lines that may end with a hyphen before a hyphenation
    /// point is no longer a break; 0 sets no limit. A soft hyphen stays a break and counts.
    pub hyphen_limit: usize,
    /// Ragged lines, the last one too, as close to the same length as they can be (the Balanced
    /// composers).
    pub balance: bool,
}

/// The search gave up: it ran past its budget ([`Measure::line`]).
#[derive(Debug)]
pub struct Exhausted;

/// Where each line of a paragraph goes and how wide it is: the measure a line gets may depend on
/// the lines set above it (their heights move it down a shaped frame, or past a wrap object).
pub trait Measure {
    /// What the measure of the next line depends on; breaks reached with equal states are
    /// interchangeable from there on.
    type State: Clone + PartialEq;
    /// The state of the paragraph's first line.
    fn first(&mut self) -> Self::State;
    /// The width of the line of glyphs `pos..end` set from `state`, and the state of the line
    /// after it; `Ok(None)` when the line can't be set (the frame is full), and [`Exhausted`] when
    /// the search is to stop.
    fn line(&mut self, state: &Self::State, pos: usize, end: usize) -> Result<Option<(f64, Self::State)>, Exhausted>;
    /// Whether a line from `state` longer than `pos..end`, which [`Measure::line`] just measured,
    /// may get more room than it. While it may, a line from `state` that is too long, or that
    /// can't be set, does not end the reach of `state`. Lines from a state are all as wide by
    /// default.
    fn may_widen(&mut self, _state: &Self::State, _pos: usize, _end: usize) -> bool {
        false
    }
}

/// Line widths by line number: `width(k)` for line `k`, lines from `uniform_from` on all as wide.
struct ByLine<'a> {
    width: &'a dyn Fn(usize) -> f64,
    uniform_from: usize,
}

impl Measure for ByLine<'_> {
    type State = usize;
    fn first(&mut self) -> usize {
        0
    }
    fn line(&mut self, &line: &usize, _: usize, _: usize) -> Result<Option<(f64, usize)>, Exhausted> {
        Ok(Some(((self.width)(line), (line + 1).min(self.uniform_from))))
    }
}

struct Node<S> {
    pos: usize,
    /// The measure of the next line (its line number, clamped to `uniform_from`, for [`compose`]).
    state: S,
    fitness: u8,
    demerits: f64,
    /// Lines in a row ending with a hyphen up to this break (at most `hyphen_limit`, or 1 with no
    /// limit); 0 when this break has no hyphen.
    hyphens: usize,
    prev: Option<usize>,
}

/// Fitness class 0 (tight) … 3 (very loose) of a line with adjustment ratio `r`.
fn fitness(r: f64, ragged: bool) -> u8 {
    let bounds = if ragged { [0.15, 0.4, 0.75] } else { [-0.5, 0.5, 1.0] };
    if r < bounds[0] {
        0
    } else if r <= bounds[1] {
        1
    } else if r <= bounds[2] {
        2
    } else {
        3
    }
}

/// Adjustment ratio for a candidate line; `None` means a ragged line is already too long.
fn adjustment_ratio(natural: f64, width: f64, stretch: f64, shrink: f64, last: bool, p: &DetailedParams) -> Option<f64> {
    if p.ragged {
        if natural > width + EPS {
            return None;
        }
        return Some(if last && !p.justify_last && !p.balance {
            ((width * SHORT_LAST - natural) / (width * SHORT_LAST_ZONE).max(1.0)).max(0.0)
        } else {
            (width - natural).max(0.0) / (width * RAG_ZONE).max(1.0)
        });
    }
    Some(if natural < width - EPS {
        if last && !p.justify_last {
            0.0
        } else if stretch > EPS {
            (width - natural) / stretch
        } else {
            f64::INFINITY
        }
    } else if natural > width + EPS {
        let over = natural - width;
        if shrink <= EPS {
            f64::NEG_INFINITY
        } else if over <= shrink + EPS {
            (-over / shrink).max(-1.0)
        } else {
            -over / shrink
        }
    } else {
        0.0
    })
}

/// Adjustment ranges for the glyph's custom internal and boundary gaps.
///
/// Supplying these records selects the custom-spacing layout policy. A line may always shrink
/// its controlled gaps and boundary ranges. Ordinary word, letter and glyph-scaling shrink
/// needs at least one uncontrolled word space, even if every custom record is defaulted. A
/// single word or CJK-only line therefore cannot shrink ordinary ranges to fit, though it may
/// stretch them. This matches the line-setting behavior: a line without uncontrolled word
/// spaces uses ordinary letter/glyph adjustments only to grow, not to close. Pass an empty
/// custom slice for ordinary spacing.
#[derive(Clone, Copy, Debug, Default)]
pub struct CustomSpacing {
    /// The stretch and shrink of the controlled gap after the glyph.
    pub pair: Option<(f64, f64)>,
    /// How far the gap after the glyph also stretches when the line is spread over its CJK gaps.
    pub spread: f64,
    /// Stretch and shrink at the start of a line.
    pub start: (f64, f64),
    /// How much less the gap after the glyph closes on a line that starts with the glyph (negative
    /// when it closes further there).
    pub start_loss: f64,
    /// Stretch and shrink at the end of a line.
    pub end: (f64, f64),
    /// What the line's end takes off the glyph when it is the only one on its line, where it has the
    /// advance that the line's start leaves it, and the range of that space.
    pub alone: f64,
    /// Stretch and shrink at the end of a one-glyph line.
    pub alone_end: (f64, f64),
    /// What a line ending in a hyphen after the glyph takes off its advance.
    pub hyphen: f64,
}

/// Per-glyph spacing inputs for the detailed every-line search.
pub struct Spacing<'a, F> {
    flex: &'a [F],
    custom: &'a [CustomSpacing],
    legacy: bool,
    visit: Option<fn()>,
}

impl<'a, F> Spacing<'a, F> {
    /// Create detailed spacing. Custom spacing is either empty or one record per glyph.
    pub fn new(flex: &'a [F], custom: &'a [CustomSpacing]) -> Self {
        Self { flex, custom, legacy: false, visit: None }
    }

    /// Observe candidate visits, e.g. for a caller's layout work instrumentation.
    pub fn with_candidate_callback(mut self, visit: fn()) -> Self {
        self.visit = Some(visit);
        self
    }

    fn legacy(flex: &'a [F]) -> Self {
        Self { legacy: true, ..Self::new(flex, &[]) }
    }
}

impl From<Breakpoint> for DetailedBreakpoint {
    fn from(breakpoint: Breakpoint) -> Self {
        Self { end: breakpoint.end, hyphen: breakpoint.hyphen, drawn: breakpoint.hyphen > 0.0 }
    }
}

impl From<Params> for DetailedParams {
    fn from(params: Params) -> Self {
        Self {
            justify_last: params.justify_last,
            ragged: params.ragged,
            tolerance: params.tolerance,
            uniform_from: params.uniform_from,
            hyphen_limit: params.hyphen_limit,
            balance: false,
        }
    }
}

/// Compose with aggregate stretch and shrink and the original break/credit semantics.
/// For detailed boundary spacing and balanced paragraphs, use [`compose_detailed`].
pub fn compose<G: Glyph, F: Flexibility>(
    g: &[G],
    width: &dyn Fn(usize) -> f64,
    start_credit: &dyn Fn(usize) -> f64,
    end_credit: &dyn Fn(usize) -> f64,
    cands: &[Breakpoint],
    flex: &[F],
    p: &Params,
) -> Option<Vec<(usize, bool)>> {
    compose_with(g, &mut ByLine { width, uniform_from: p.uniform_from }, start_credit, end_credit, cands, flex, p)
}

/// [`compose`] with each line's width from its measure.
pub fn compose_with<G: Glyph, F: Flexibility, M: Measure>(
    g: &[G],
    measure: &mut M,
    start_credit: &dyn Fn(usize) -> f64,
    end_credit: &dyn Fn(usize) -> f64,
    cands: &[Breakpoint],
    flex: &[F],
    p: &Params,
) -> Option<Vec<(usize, bool)>> {
    let cands: Vec<_> = cands.iter().copied().map(DetailedBreakpoint::from).collect();
    compose_detailed_with(g, measure, start_credit, end_credit, &cands, Spacing::legacy(flex), &DetailedParams::from(*p))
}

/// Compose the paragraph `g` into lines. `width(k)` is the available width of line `k`;
/// `start_credit(i)` is the width a wrapped line starting at glyph `i` gives back (Mojikumi sets
/// an opening bracket there flush with the line's start); `end_credit(t)` is the width a line whose
/// last character is glyph `t - 1` gives back (Mojikumi sets a closing mark there half width), at
/// most that glyph's advance, and nothing at a hyphenation point; `cands` are the break opportunities
/// in increasing order (the paragraph end is added); `flex` holds how far each glyph may stretch
/// and shrink in a justified line. The two credit callbacks apply to the first line too
/// and may provide signed boundary spacing.
/// Returns `(end, hyphen)` per line, or `None` if no set of breaks fits within the tolerance
/// (the caller then falls back to single-line breaking).
pub fn compose_detailed<G: Glyph, F: Flexibility>(
    g: &[G],
    width: &dyn Fn(usize) -> f64,
    start_credit: &dyn Fn(usize) -> f64,
    end_credit: &dyn Fn(usize) -> f64,
    cands: &[DetailedBreakpoint],
    spacing: Spacing<'_, F>,
    p: &DetailedParams,
) -> Option<Vec<(usize, bool)>> {
    compose_detailed_with(g, &mut ByLine { width, uniform_from: p.uniform_from }, start_credit, end_credit, cands, spacing, p)
}

/// Apply boundary ranges to the prefix-summed internal capacities of a candidate.
fn candidate_capacity<F: Flexibility>(
    custom: &[CustomSpacing],
    flex: &[F],
    range: std::ops::Range<usize>,
    (mut stretch, mut shrink, ordinary): (f64, f64, f64),
    has_word_space: bool,
    hyphen: bool,
) -> (f64, f64) {
    if custom.is_empty() {
        return (stretch, shrink + ordinary);
    }
    if range.is_empty() {
        return (stretch, shrink);
    }
    let edge = custom[range.end - 1];
    stretch -= edge.spread;
    if let Some((grow, close)) = edge.pair {
        stretch -= grow;
        shrink -= close;
        let original = flex.get(range.end - 1).map_or_else(SpacingFlex::default, Flexibility::spacing);
        stretch += original.word.0 + original.letter.0;
        if has_word_space {
            // `ordinary` counts the glyph's letter spacing ([`Narrowing::at_end`]).
            shrink += original.word.1;
        }
    }
    if range.len() > 1 {
        shrink -= custom[range.start].start_loss;
    }
    let first = custom[range.start].start;
    let end = if hyphen {
        (0.0, 0.0)
    } else if range.len() == 1 {
        edge.alone_end
    } else {
        edge.end
    };
    stretch += first.0 + end.0;
    shrink += first.1 + end.1;
    // The line setter only closes ordinary ranges when an uncontrolled word space survives.
    if has_word_space {
        shrink += ordinary;
    }
    (stretch, shrink)
}

/// What glyph scaling and letter spacing at their Minimum take off the glyphs `g`. Custom gaps and a
/// line's start and end can leave a glyph less advance than `flex` lets the two take off it.
/// A gap that `custom` controls takes no letter spacing.
struct Narrowing<'a, G, F> {
    g: &'a [G],
    flex: &'a [F],
    custom: &'a [CustomSpacing],
    legacy: bool,
}

/// Cumulative measurements used to score candidate lines without walking their glyphs.
struct PrefixSums {
    w: Vec<f64>,
    st: Vec<f64>,
    sh: Vec<f64>,
    ordinary_shrink: Vec<f64>,
    uncontrolled_spaces: Vec<usize>,
}

impl<G: Glyph, F: Flexibility> Narrowing<'_, G, F> {
    /// Prefix sums of advances and each kind of adjustment capacity.
    fn prefix_sums(&self) -> Option<PrefixSums> {
        let n = self.g.len();
        let mut w = vec![0.0; n + 1];
        let mut st = vec![0.0; n + 1];
        let mut sh = vec![0.0; n + 1];
        let mut ordinary_shrink = vec![0.0; n + 1];
        let mut uncontrolled_spaces = vec![0; n + 1];
        for (i, gl) in self.g.iter().enumerate() {
            let f = self.flex.get(i).map_or_else(SpacingFlex::default, Flexibility::spacing);
            w[i + 1] = w[i] + gl.advance();
            let pair = self.custom.get(i).and_then(|gap| gap.pair);
            let (stretch, shrink) = pair.map_or((f.word.0 + f.letter.0 + f.glyph.0, 0.0), |(grow, close)| (grow + f.glyph.0, close));
            st[i + 1] = st[i] + stretch + self.custom.get(i).map_or(0.0, |gap| gap.spread);
            sh[i + 1] = sh[i] + shrink;
            ordinary_shrink[i + 1] = ordinary_shrink[i] + self.inside(i) + if pair.is_none() && !self.legacy { f.word.1 } else { 0.0 };
            uncontrolled_spaces[i + 1] = uncontrolled_spaces[i] + usize::from(pair.is_none() && gl.is_word_space());
        }
        w[n].is_finite().then_some(PrefixSums { w, st, sh, ordinary_shrink, uncontrolled_spaces })
    }

    /// What they take off glyph `i` where the line's start or end takes `credit` off the glyph too.
    /// `letter`: letter spacing sets the gap after the glyph.
    fn of(&self, i: usize, credit: f64, letter: bool) -> f64 {
        let f = self.flex.get(i);
        if self.legacy {
            return f.map_or(0.0, Flexibility::shrink);
        }
        let mut flex = f.map_or_else(SpacingFlex::default, Flexibility::spacing);
        if (i < self.custom.len() || credit != 0.0)
            && let Some(g) = self.g.get(i)
        {
            let advance = (g.advance() - credit).max(0.0);
            if advance.is_finite() {
                flex.glyph.1 = flex.glyph.1.min(advance);
                let previous = i.checked_sub(1).and_then(|before| self.g.get(before));
                if g.limits_letter_shrink(previous) {
                    flex.letter.1 = flex.letter.1.min(advance - flex.glyph.1.max(0.0));
                }
            }
        }
        flex.glyph.1 + if letter { flex.letter.1 } else { 0.0 }
    }

    /// Whether letter spacing sets the gap after glyph `i` inside a line.
    fn spaces(&self, i: usize) -> bool {
        self.custom.get(i).is_none_or(|gap| gap.pair.is_none())
    }

    /// What they take off glyph `i` inside a line.
    fn inside(&self, i: usize) -> f64 {
        self.of(i, 0.0, self.spaces(i))
    }

    /// How much more they take off glyph `first` at the start of a line, which takes `credit` off it.
    fn at_start(&self, first: usize, credit: f64) -> f64 {
        self.of(first, credit, self.spaces(first)) - self.inside(first)
    }

    /// How much more they take off the last glyph of the line `range` at the line's end, which takes
    /// `end` off it, when the line's start takes `credit` off the first glyph. A controlled gap after
    /// it is not on the line, so its letter spacing counts there.
    fn at_end(&self, range: std::ops::Range<usize>, credit: f64, end: f64) -> f64 {
        let Some(last) = range.end.checked_sub(1).filter(|k| range.contains(k)) else { return 0.0 };
        let before = if last == range.start { credit } else { 0.0 };
        self.of(last, before + end, true) - self.of(last, before, self.spaces(last))
    }
}

/// Clamp a boundary credit to the last advance, allowing signed spacing only for detailed
/// composition. A non-finite callback result provides no credit.
fn bounded_end_credit<G: Glyph>(glyphs: &[G], end: usize, credit: f64, legacy: bool) -> f64 {
    if !credit.is_finite() {
        return 0.0;
    }
    let most = end.checked_sub(1).and_then(|k| glyphs.get(k)).map_or(0.0, |g| g.advance().max(0.0));
    if legacy { credit.clamp(0.0, most) } else { credit.min(most) }
}

/// [`compose_detailed`] with each line's width from `measure`, which follows where the lines above it went.
pub fn compose_detailed_with<G: Glyph, F: Flexibility, M: Measure>(
    g: &[G],
    measure: &mut M,
    start_credit: &dyn Fn(usize) -> f64,
    end_credit: &dyn Fn(usize) -> f64,
    cands: &[DetailedBreakpoint],
    spacing: Spacing<'_, F>,
    p: &DetailedParams,
) -> Option<Vec<(usize, bool)>> {
    let n = g.len();
    let Spacing { flex, custom, legacy, visit } = spacing;
    // The search assumes sorted breaks and full custom spacing when supplied.
    if cands.windows(2).any(|pair| pair[0].end > pair[1].end) || (!custom.is_empty() && custom.len() != n) {
        return None;
    }
    if n == 0 {
        return Some(vec![]);
    }
    let narrowing = Narrowing { g, flex, custom, legacy };
    let PrefixSums { w, st, sh, ordinary_shrink, uncontrolled_spaces } = narrowing.prefix_sums()?;
    // Trailing spaces are dropped at a break.
    let trim = |mut b: usize, a: usize| {
        while b > a && g.get(b - 1).is_some_and(Glyph::is_space) {
            b -= 1;
        }
        b
    };
    let line_end_credit = |t: usize| bounded_end_credit(g, t, end_credit(t), legacy);
    let max_end_shrink = custom.iter().map(|gap| gap.end.1.max(gap.alone_end.1)).fold(0.0, f64::max);
    let mut all: Vec<DetailedBreakpoint> = cands.iter().copied().filter(|c| c.end > 0 && c.end < n).collect();
    all.push(DetailedBreakpoint { end: n, hyphen: 0.0, drawn: false });
    let (adj_demerits, hyphen_penalty) =
        if p.ragged { (ADJ_DEMERITS_RAGGED, HYPHEN_PENALTY_RAGGED) } else { (ADJ_DEMERITS_JUSTIFIED, HYPHEN_PENALTY) };
    let mut nodes = vec![Node { pos: 0, state: measure.first(), fitness: 1, demerits: 0.0, hyphens: 0, prev: None }];
    let mut active: Vec<usize> = vec![0];
    for bp in &all {
        let last = bp.end == n;
        let hyphen = bp.drawn;
        // `automatic` is true for a hyphenation point and false for a soft hyphen typed in the text.
        let automatic = hyphen && !bp.end.checked_sub(1).and_then(|k| g.get(k)).is_some_and(Glyph::is_soft_hyphen);
        let mut best: Vec<(M::State, u8, usize, f64, usize)> = vec![]; // (state, fitness, hyphens, demerits, from)
        let mut keep = Vec::with_capacity(active.len());
        for &ai in &active {
            if let Some(visit) = visit {
                visit();
            }
            let Some(a) = nodes.get(ai) else { continue };
            let t = trim(bp.end, a.pos);
            let credit = if !legacy || a.pos > 0 { start_credit(a.pos) } else { 0.0 };
            // A hyphen ends the line in place of the boundary spacing after its last character. The
            // change a custom set made to the gap the hyphen splits is still taken off.
            let end = match t.checked_sub(1).filter(|&k| k >= a.pos) {
                None => 0.0,
                Some(k) if hyphen => custom.get(k).map_or(0.0, |gap| gap.hyphen),
                Some(k) => custom.get(k).filter(|_| k == a.pos).map_or_else(|| line_end_credit(t), |gap| gap.alone),
            };
            let natural = w[t] - w[a.pos] - credit - end + bp.hyphen;
            // A line that can't be set (no room left in the frame) ends this node's reach, unless a
            // longer line may be placed elsewhere (a taller line steps down the frame by its own
            // leading).
            let Some((lw, next)) = measure.line(&a.state, a.pos, bp.end).ok()? else {
                if measure.may_widen(&a.state, a.pos, bp.end) {
                    keep.push(ai);
                }
                continue;
            };
            // Adjustment ratio, badness and whether the line ends the active node's reach.
            let mut stretch = st[t] - st[a.pos];
            let mut shrink = sh[t] - sh[a.pos];
            // The first glyph, and in this candidate the last one, have another advance than inside a line.
            let ordinary = ordinary_shrink[t] - ordinary_shrink[a.pos] + narrowing.at_start(a.pos, credit);
            let at_end = narrowing.at_end(a.pos..t, credit, end);
            let has_word_space = uncontrolled_spaces[t] > uncontrolled_spaces[a.pos];
            (stretch, shrink) = candidate_capacity(custom, flex, a.pos..t, (stretch, shrink, ordinary + at_end), has_word_space, hyphen);
            let ratio = adjustment_ratio(natural, lw, stretch, shrink, last, p);
            let Some(ratio) = ratio.filter(|&r| r >= -1.0 || r.is_nan()) else {
                // A future break can drop its final advance entirely. Added boundary space
                // and a hyphen count only against this candidate.
                let full = w[t] - w[a.pos] - credit;
                let start = custom.get(a.pos).map_or(0.0, |gap| gap.start.1 + (-gap.start_loss).max(0.0));
                let minimum = full - if p.ragged { 0.0 } else { sh[t] - sh[a.pos] + ordinary + start + max_end_shrink };
                if minimum <= lw + EPS || measure.may_widen(&a.state, a.pos, bp.end) {
                    keep.push(ai);
                }
                continue;
            };
            keep.push(ai);
            if automatic && p.hyphen_limit > 0 && a.hyphens >= p.hyphen_limit {
                continue;
            }
            let free_last = last && !p.balance && (p.ragged || !p.justify_last);
            // A line that can't stretch at all (no word spaces, nor letter spacing or glyph scaling
            // to vary) never fills its measure, however loose the tolerance.
            if (ratio > p.tolerance || ratio == f64::INFINITY) && !(last && (p.ragged || (ratio.is_infinite() && p.justify_last))) {
                continue;
            }
            // Justified and balanced lines aren't capped: past a ratio of 4.6 (only reached in the
            // unbounded pass) a looser line must still score worse than a less loose one.
            let cap = if p.ragged && !p.balance { 10_000.0 } else { f64::INFINITY };
            let badness = if ratio.is_finite() { (100.0 * ratio.abs().powi(3)).min(cap) } else { 10_000.0 };
            let penalty = if hyphen { hyphen_penalty } else { 0.0 };
            let mut d = (LINE_PENALTY + badness).powi(2) + penalty * penalty;
            if hyphen && a.hyphens > 0 {
                d += DOUBLE_HYPHEN_DEMERITS;
            }
            // A ragged last line's length says nothing about the rag: it keeps its neighbour's class.
            let fit = if p.ragged && free_last { a.fitness } else { fitness(ratio, p.ragged) };
            if a.prev.is_some() && fit.abs_diff(a.fitness) > 1 {
                d += adj_demerits;
            }
            let total = a.demerits + d;
            // With a limit, breaks reached with different runs of hyphenated lines stay apart.
            let hyphens = match (hyphen, p.hyphen_limit) {
                (false, _) => 0,
                (true, 0) => 1,
                (true, limit) => (a.hyphens + 1).min(limit),
            };
            match best.iter_mut().find(|b| b.0 == next && b.1 == fit && b.2 == hyphens) {
                Some(b) if b.3 <= total => {}
                Some(b) => *b = (next, fit, hyphens, total, ai),
                None => best.push((next, fit, hyphens, total, ai)),
            }
        }
        active = keep;
        for (state, fitness, hyphens, demerits, from) in best {
            nodes.push(Node { pos: bp.end, state, fitness, demerits, hyphens, prev: Some(from) });
            active.push(nodes.len() - 1);
        }
        if active.is_empty() || active.len() > MAX_ACTIVE {
            return None;
        }
    }
    let end = nodes.iter().enumerate().filter(|(_, nd)| nd.pos == n && nd.prev.is_some()).min_by(|a, b| a.1.demerits.total_cmp(&b.1.demerits))?.0;
    let mut out = vec![];
    let mut cur = Some(end);
    while let Some(i) = cur {
        let nd = nodes.get(i)?;
        if nd.prev.is_some() {
            out.push((nd.pos, nd.hyphens > 0));
        }
        cur = nd.prev;
        if out.len() > n {
            return None;
        }
    }
    out.reverse();
    Some(out)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use craft_ui::testing::trial;

    struct Unit(char);
    impl Glyph for Unit {
        fn advance(&self) -> f64 {
            1.0
        }
        fn is_space(&self) -> bool {
            self.0 == ' '
        }
        fn is_soft_hyphen(&self) -> bool {
            self.0 == '\u{ad}'
        }
    }
    struct Rigid;
    impl Flexibility for Rigid {
        fn stretch(&self) -> f64 {
            0.0
        }
        fn shrink(&self) -> f64 {
            0.0
        }
    }
    #[trial]
    fn rejects_breaks_that_move_backwards() {
        let glyphs: Vec<_> = "abcd".chars().map(Unit).collect();
        let candidates = [Breakpoint { end: 3, hyphen: 0.0 }, Breakpoint { end: 1, hyphen: 0.0 }];
        let params = Params { justify_last: false, ragged: true, tolerance: 100.0, uniform_from: 0, hyphen_limit: 0 };
        assert_eq!(compose(&glyphs, &|_| 3.0, &|_| 0.0, &|_| 0.0, &candidates, &[] as &[Rigid], &params), None);
    }

    #[trial]
    fn composes_ragged_paragraph_and_trims_spaces() {
        let glyphs: Vec<_> = "aa bb cc".chars().map(Unit).collect();
        let candidates = [Breakpoint { end: 3, hyphen: 0.0 }, Breakpoint { end: 6, hyphen: 0.0 }];
        let params = Params { justify_last: false, ragged: true, tolerance: 100.0, uniform_from: 0, hyphen_limit: 0 };
        let result = compose(&glyphs, &|_| 3.0, &|_| 0.0, &|_| 0.0, &candidates, &[] as &[Rigid], &params);
        assert_eq!(result, Some(vec![(3, false), (6, false), (8, false)]));
    }
    struct Flex(f64, f64);
    impl Flexibility for Flex {
        fn stretch(&self) -> f64 {
            self.0
        }
        fn shrink(&self) -> f64 {
            self.1
        }
    }
    struct Wide(f64);
    impl Glyph for Wide {
        fn advance(&self) -> f64 {
            self.0
        }
        fn is_space(&self) -> bool {
            false
        }
        fn is_soft_hyphen(&self) -> bool {
            false
        }
    }
    fn justified() -> Params {
        Params { justify_last: false, ragged: false, tolerance: 10.0, uniform_from: 0, hyphen_limit: 0 }
    }
    fn units(text: &str) -> Vec<Unit> {
        text.chars().map(Unit).collect()
    }
    fn brk(end: usize, hyphen: f64) -> Breakpoint {
        Breakpoint { end, hyphen }
    }

    #[trial]
    fn fitness_classes_and_adjustment_ratios() {
        assert_eq!([-0.6, 0.0, 0.7, 2.0].map(|r| fitness(r, false)), [0, 1, 2, 3]);
        assert_eq!([0.1, 0.3, 0.5, 0.9].map(|r| fitness(r, true)), [0, 1, 2, 3]);
        let j = justified();
        assert_eq!(adjustment_ratio(8.0, 10.0, 4.0, 0.0, false, &DetailedParams::from(j)), Some(0.5));
        assert_eq!(adjustment_ratio(8.0, 10.0, 0.0, 0.0, false, &DetailedParams::from(j)), Some(f64::INFINITY));
        assert_eq!(adjustment_ratio(8.0, 10.0, 4.0, 0.0, true, &DetailedParams::from(j)), Some(0.0));
        assert_eq!(adjustment_ratio(12.0, 10.0, 0.0, 4.0, false, &DetailedParams::from(j)), Some(-0.5));
        assert_eq!(adjustment_ratio(12.0, 10.0, 0.0, 0.0, false, &DetailedParams::from(j)), Some(f64::NEG_INFINITY));
        assert_eq!(adjustment_ratio(10.0, 10.0, 0.0, 0.0, false, &DetailedParams::from(j)), Some(0.0));
        let all = Params { justify_last: true, ..j };
        assert_eq!(adjustment_ratio(8.0, 10.0, 4.0, 0.0, true, &DetailedParams::from(all)), Some(0.5));
        let ragged = Params { ragged: true, ..j };
        assert_eq!(adjustment_ratio(11.0, 10.0, 0.0, 0.0, false, &DetailedParams::from(ragged)), None);
    }

    #[trial]
    fn empty_and_unmeasurable_paragraphs() {
        let none: [Unit; 0] = [];
        assert_eq!(compose(&none, &|_| 3.0, &|_| 0.0, &|_| 0.0, &[], &[] as &[Rigid], &justified()), Some(vec![]));
        let huge = [Wide(f64::INFINITY)];
        assert_eq!(compose(&huge, &|_| 3.0, &|_| 0.0, &|_| 0.0, &[], &[] as &[Rigid], &justified()), None);
    }

    #[trial]
    fn justified_lines_stretch_and_shrink_within_tolerance() {
        let glyphs = units("a a b b");
        let flex: Vec<_> = glyphs.iter().map(|g| if g.0 == ' ' { Flex(1.0, 0.5) } else { Flex(0.0, 0.0) }).collect();
        let cands = [brk(4, 0.0)];
        // "a a" (the trailing space is dropped) stretches its inner space to fill 4 units...
        let lines = compose(&glyphs, &|_| 4.0, &|_| 0.0, &|_| 0.0, &cands, &flex, &justified());
        assert_eq!(lines, Some(vec![(4, false), (7, false)]));
        // ...or shrinks it into 2.75.
        let lines = compose(&glyphs, &|_| 2.75, &|_| 0.0, &|_| 0.0, &cands, &flex, &justified());
        assert_eq!(lines, Some(vec![(4, false), (7, false)]));
        // Rigid glyphs can't fill a wider line except the last, so there is no fit.
        let rigid: Vec<_> = glyphs.iter().map(|_| Rigid).collect();
        assert_eq!(compose(&glyphs, &|_| 4.0, &|_| 0.0, &|_| 0.0, &cands, &rigid, &justified()), None);
        // Justify All lets an unstretchable last line through.
        let all = Params { justify_last: true, ..justified() };
        let word = units("ab");
        assert_eq!(compose(&word, &|_| 4.0, &|_| 0.0, &|_| 0.0, &[], &[Rigid, Rigid], &all), Some(vec![(2, false)]));
    }

    #[trial]
    fn hyphen_limit_and_soft_hyphens() {
        // "ab-cd-ef" with hyphenation points after each pair: every line wants a hyphen.
        let glyphs = units("abcdef");
        let cands = [brk(2, 1.0), brk(4, 1.0)];
        let ragged = Params { justify_last: false, ragged: true, tolerance: 100.0, uniform_from: 0, hyphen_limit: 0 };
        let free = compose(&glyphs, &|_| 3.0, &|_| 0.0, &|_| 0.0, &cands, &[] as &[Rigid], &ragged).unwrap();
        assert_eq!(free, vec![(2, true), (4, true), (6, false)]);
        // A limit of one hyphenated line in a row forbids the second automatic hyphen.
        let limited = Params { hyphen_limit: 1, ..ragged };
        assert_eq!(compose(&glyphs, &|_| 3.0, &|_| 0.0, &|_| 0.0, &cands, &[] as &[Rigid], &limited), None);
        // A typed soft hyphen stays a break regardless of the limit.
        let soft = units("ab\u{ad}cd\u{ad}ef");
        let cands = [brk(3, 1.0), brk(6, 1.0)];
        let out = compose(&soft, &|_| 4.0, &|_| 0.0, &|_| 0.0, &cands, &[] as &[Rigid], &limited).unwrap();
        assert_eq!(out, vec![(3, true), (6, true), (8, false)]);
    }

    #[trial]
    fn credits_are_clamped_to_the_glyph_and_ignored_when_not_finite() {
        let glyphs = units("aa bb");
        let cands = [brk(3, 0.0)];
        let ragged = Params { justify_last: false, ragged: true, tolerance: 100.0, uniform_from: 0, hyphen_limit: 0 };
        for credit in [f64::NAN, 5.0, -1.0] {
            let out = compose(&glyphs, &|_| 2.0, &|_| 0.0, &|_| credit, &cands, &[] as &[Rigid], &ragged);
            assert_eq!(out, Some(vec![(3, false), (5, false)]), "{credit}");
        }
        // A start credit gives a wrapped line room back.
        let out = compose(&units("aa bbb"), &|_| 2.0, &|_| 1.0, &|_| 0.0, &cands, &[] as &[Rigid], &ragged);
        assert_eq!(out, Some(vec![(3, false), (6, false)]));
    }

    /// Two lines of width 2, then the frame is full; a line may widen when the frame says so.
    struct Frame {
        widen: bool,
        calls: usize,
    }
    impl Measure for Frame {
        type State = usize;
        fn first(&mut self) -> usize {
            0
        }
        fn line(&mut self, &k: &usize, _: usize, _: usize) -> Result<Option<(f64, usize)>, Exhausted> {
            self.calls += 1;
            if self.calls > 1_000 {
                return Err(Exhausted);
            }
            Ok((k < 2).then_some((2.0, k + 1)))
        }
        fn may_widen(&mut self, _: &usize, _: usize, _: usize) -> bool {
            self.widen
        }
    }

    #[trial]
    fn measure_can_end_reach_widen_or_exhaust() {
        let ragged = Params { justify_last: false, ragged: true, tolerance: 100.0, uniform_from: 0, hyphen_limit: 0 };
        let two = units("aa bb");
        let cands = [brk(3, 0.0)];
        let mut frame = Frame { widen: false, calls: 0 };
        assert_eq!(compose_with(&two, &mut frame, &|_| 0.0, &|_| 0.0, &cands, &[] as &[Rigid], &ragged), Some(vec![(3, false), (5, false)]));
        // A third line can't be set: no fit, whether or not the frame may widen.
        let three = units("aa bb cc");
        let cands = [brk(3, 0.0), brk(6, 0.0)];
        for widen in [false, true] {
            let mut frame = Frame { widen, calls: 0 };
            assert_eq!(compose_with(&three, &mut frame, &|_| 0.0, &|_| 0.0, &cands, &[] as &[Rigid], &ragged), None);
        }
        // Too long for the line, but the frame may widen: the node stays active.
        let long = units("aaa b");
        let mut frame = Frame { widen: true, calls: 0 };
        assert_eq!(compose_with(&long, &mut frame, &|_| 0.0, &|_| 0.0, &[brk(4, 0.0)], &[] as &[Rigid], &ragged), None);
        // The measure may stop the search.
        let mut frame = Frame { widen: false, calls: 1_000 };
        assert_eq!(compose_with(&two, &mut frame, &|_| 0.0, &|_| 0.0, &[brk(3, 0.0)], &[] as &[Rigid], &ragged), None);
    }
}

#[cfg(test)]
pub(crate) mod detailed_tests {
    use super::*;
    use craft_ui::testing::trial;

    struct MeasuredGlyph(f64, char);
    impl Glyph for MeasuredGlyph {
        fn advance(&self) -> f64 {
            self.0
        }
        fn is_space(&self) -> bool {
            self.1 == ' '
        }
        fn is_soft_hyphen(&self) -> bool {
            self.1 == '\u{ad}'
        }
    }
    impl Flexibility for SpacingFlex {
        fn stretch(&self) -> f64 {
            self.word.0 + self.letter.0 + self.glyph.0
        }
        fn shrink(&self) -> f64 {
            self.word.1 + self.letter.1 + self.glyph.1
        }
        fn spacing(&self) -> SpacingFlex {
            *self
        }
    }
    fn glyphs(text: &str) -> Vec<MeasuredGlyph> {
        text.chars().map(|ch| MeasuredGlyph(1.0, ch)).collect()
    }
    fn brk(end: usize, hyphen: f64, drawn: bool) -> DetailedBreakpoint {
        DetailedBreakpoint { end, hyphen, drawn }
    }
    fn ragged() -> DetailedParams {
        DetailedParams { justify_last: false, ragged: true, tolerance: f64::INFINITY, uniform_from: 0, hyphen_limit: 0, balance: false }
    }
    fn justified() -> DetailedParams {
        DetailedParams { justify_last: true, ragged: false, ..ragged() }
    }
    fn empty_spacing() -> Spacing<'static, SpacingFlex> {
        Spacing::new(&[], &[])
    }
    #[trial]
    fn balances_the_last_line_without_adding_lines() {
        let glyphs = glyphs("aa bb cc dd");
        let cands = [brk(3, 0.0, false), brk(6, 0.0, false), brk(9, 0.0, false)];
        let lines = |p: &DetailedParams| compose_detailed(&glyphs, &|_| 8.0, &|_| 0.0, &|_| 0.0, &cands, empty_spacing(), p);
        assert_eq!(lines(&ragged()), Some(vec![(9, false), (11, false)]));
        assert_eq!(lines(&DetailedParams { balance: true, ..ragged() }), Some(vec![(6, false), (11, false)]));
    }

    // A visible hyphen can have no advance, e.g. a stroke-only glyph.
    #[trial]
    fn zero_advance_drawn_hyphens_count_toward_the_limit() {
        let glyphs = glyphs("abcdef");
        let cands = [brk(2, 0.0, true), brk(4, 0.0, true)];
        let lines = |p: &DetailedParams| compose_detailed(&glyphs, &|_| 2.0, &|_| 0.0, &|_| 0.0, &cands, empty_spacing(), p);
        assert_eq!(lines(&ragged()), Some(vec![(2, true), (4, true), (6, false)]));
        assert_eq!(lines(&DetailedParams { hyphen_limit: 1, ..ragged() }), None);
    }

    #[trial]
    fn a_too_wide_hyphen_does_not_end_the_search() {
        let glyphs = glyphs("ab");
        let cands = [brk(1, 2.0, true)];
        assert_eq!(compose_detailed(&glyphs, &|_| 2.0, &|_| 0.0, &|_| 0.0, &cands, empty_spacing(), &ragged()), Some(vec![(2, false)]));
    }

    #[trial]
    fn first_line_credit_and_signed_end_spacing() {
        let glyphs: Vec<_> = "一二三四".chars().map(|ch| MeasuredGlyph(10.0, ch)).collect();
        let cands = [brk(1, 0.0, false), brk(2, 0.0, false), brk(3, 0.0, false)];
        let end_credit = |t| if t == 2 { -8.0 } else { 0.0 };
        let lines = compose_detailed(&glyphs, &|_| 30.0, &|_| 0.0, &end_credit, &cands, empty_spacing(), &ragged()).unwrap();
        assert!(!lines.iter().any(|&(end, _)| end == 2));
        let start_credit = |i| if i == 0 { -8.0 } else { 0.0 };
        let lines = compose_detailed(&glyphs, &|_| 20.0, &start_credit, &|_| 0.0, &cands, empty_spacing(), &ragged()).unwrap();
        assert_eq!(lines[0].0, 1);
        let positive_credit = |i| if i == 0 { 1.0 } else { 0.0 };
        assert_eq!(compose_detailed(&glyphs[..1], &|_| 9.0, &positive_credit, &|_| 0.0, &[], empty_spacing(), &ragged()), Some(vec![(1, false)]));
    }

    #[trial]
    fn custom_mojikumi_composer_uses_controlled_word_space_capacity() {
        let glyphs = [MeasuredGlyph(10.0, 'A'), MeasuredGlyph(5.0, ' '), MeasuredGlyph(10.0, 'A')];
        let cands = [brk(2, 0.0, false)];
        let flex = [SpacingFlex::default(), SpacingFlex { word: (2.0, 1.0), ..SpacingFlex::default() }, SpacingFlex::default()];
        let custom = [CustomSpacing::default(), CustomSpacing { pair: Some((0.0, 0.0)), ..CustomSpacing::default() }, CustomSpacing::default()];
        let lines =
            |custom: &[CustomSpacing]| compose_detailed(&glyphs, &|_| 24.5, &|_| 0.0, &|_| 0.0, &cands, Spacing::new(&flex, custom), &justified());
        assert_eq!(lines(&[]), Some(vec![(3, false)]));
        assert_ne!(lines(&custom), Some(vec![(3, false)]));
        // Reject a malformed range rather than indexing past its end.
        assert_eq!(lines(&custom[..1]), None);
    }

    /// Custom spacing follows the renderer's closing policy: an uncontrolled word space allows
    /// ordinary letter and glyph shrink, without one only the custom capacities close.
    #[trial]
    fn custom_spacing_only_closes_ordinary_ranges_with_an_uncontrolled_word_space() {
        let glyphs = [MeasuredGlyph(10.0, 'A'), MeasuredGlyph(10.0, 'B')];
        let first = SpacingFlex { glyph: (1.0, 1.0), letter: (1.0, 1.0), ..SpacingFlex::default() };
        let flex = [first, SpacingFlex::default()];
        let custom = [CustomSpacing::default(); 2];
        let p = justified();
        let lines = |width, custom: &[CustomSpacing]| compose_detailed(&glyphs, &|_| width, &|_| 0.0, &|_| 0.0, &[], Spacing::new(&flex, custom), &p);
        assert_eq!(lines(19.0, &[]), Some(vec![(2, false)]));
        assert_eq!(lines(19.0, &custom), None);
        assert_eq!(lines(21.0, &custom), Some(vec![(2, false)]));
        let custom_gap = [CustomSpacing { pair: Some((0.0, 1.0)), ..CustomSpacing::default() }, CustomSpacing::default()];
        assert_eq!(lines(19.0, &custom_gap), Some(vec![(2, false)]));

        let glyphs = [MeasuredGlyph(10.0, 'A'), MeasuredGlyph(2.0, ' '), MeasuredGlyph(10.0, 'B')];
        let flex = [first, SpacingFlex::default(), SpacingFlex::default()];
        let custom = [CustomSpacing::default(); 3];
        let lines = |custom: &[CustomSpacing]| compose_detailed(&glyphs, &|_| 20.0, &|_| 0.0, &|_| 0.0, &[], Spacing::new(&flex, custom), &p);
        assert_eq!(lines(&custom), Some(vec![(3, false)]));
        let controlled = [CustomSpacing::default(), CustomSpacing { pair: Some((0.0, 0.0)), ..CustomSpacing::default() }, CustomSpacing::default()];
        assert_eq!(lines(&controlled), None);
    }

    #[trial]
    fn narrowing_does_not_close_more_than_the_advance_left_by_boundary_spacing() {
        let glyphs = [MeasuredGlyph(10.0, 'A'), MeasuredGlyph(10.0, 'B')];
        let flex = [SpacingFlex { glyph: (0.0, 3.0), letter: (0.0, 4.0), ..SpacingFlex::default() }, SpacingFlex::default()];
        let lines = |width| compose_detailed(&glyphs, &|_| width, &|_| 9.0, &|_| 0.0, &[], Spacing::new(&flex, &[]), &justified());
        // Nine points of start credit leave only one point of the first glyph to narrow.
        assert_eq!(lines(10.0), Some(vec![(2, false)]));
        assert_eq!(lines(5.0), None);
    }

    #[trial]
    fn one_glyph_line_uses_its_own_custom_boundary() {
        let glyphs = [MeasuredGlyph(20.0, 'A'), MeasuredGlyph(5.0, ' '), MeasuredGlyph(3.0, 'A')];
        let cands = [brk(2, 0.0, false)];
        let custom = [CustomSpacing::default(), CustomSpacing::default(), CustomSpacing { alone: 5.0, ..CustomSpacing::default() }];
        let start = |i| if i == 2 { -5.0 } else { 0.0 };
        let end = |t| if t == 3 { 3.0 } else { 0.0 };
        let p = DetailedParams { uniform_from: 1, ..ragged() };
        let lines = |second: f64| {
            compose_detailed(&glyphs, &|k| if k == 0 { 20.0 } else { second }, &start, &end, &cands, Spacing::new(&[] as &[SpacingFlex], &custom), &p)
        };
        assert_eq!(lines(4.0), Some(vec![(2, false), (3, false)]));
        assert_eq!(lines(2.0), None);
        assert_eq!(
            compose_detailed(&glyphs, &|_| 25.0, &start, &end, &cands, Spacing::new(&[] as &[SpacingFlex], &custom), &p),
            Some(vec![(3, false)])
        );
    }

    #[trial]
    fn a_justified_line_fits_within_rounding() {
        let p = DetailedParams { tolerance: 1.0, justify_last: false, ..justified() };
        let ratio = |natural, stretch, shrink| adjustment_ratio(natural, 100.0, stretch, shrink, false, &p);
        assert_eq!(ratio(100.0 + 1e-9, 5.0, 0.0), Some(0.0));
        assert_eq!(ratio(100.0 - 1e-9, 0.0, 0.0), Some(0.0));
        assert_eq!(ratio(110.0 + 1e-9, 0.0, 10.0), Some(-1.0));
        assert_eq!(ratio(105.0, 0.0, 10.0), Some(-0.5));
        assert_eq!(ratio(120.0, 0.0, 10.0), Some(-2.0));
        assert_eq!(ratio(101.0, 5.0, 0.0), Some(f64::NEG_INFINITY));
    }
}
