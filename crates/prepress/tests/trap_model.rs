//! `trap` against a direct, slow reading of its rules, over generated pages.
//!
//! `CRAFT_TRAP_CASES` sets how many pages to try and `CRAFT_TRAP_SEED` the first seed; a failure prints both for its page.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::collections::BTreeMap;
use std::f64::consts::PI;

use craft_prepress::trap::{
    EndStyle, ImagePlacement, JoinStyle, TrapArea, TrapInk, TrapInkType, TrapJob, TrapSettings, TrapStats, TrappedRows, Trapper,
};

const QUICK_CASES: u64 = 600;
const FIRST_SEED: u64 = 1;
/// Pages whose traps depend on pixels at the far end of the rows the module holds around a band.
const FAR_LOOKING_SEEDS: [u64; 2] = [7_000_078, 42_002_448];

#[test]
fn generated_pages_get_the_ink_and_counts_the_rules_give() {
    let number = |name: &str| std::env::var(name).ok().map(|v| v.parse::<u64>().expect("a whole number"));
    let cases = number("CRAFT_TRAP_CASES").unwrap_or(QUICK_CASES);
    let first = number("CRAFT_TRAP_SEED").unwrap_or(FIRST_SEED);
    let mut seen = Effects::new();
    for seed in FAR_LOOKING_SEEDS.into_iter().chain((0..cases).map(|n| first.wrapping_add(n))) {
        for (effect, count) in check(&Case::generate(seed)) {
            *seen.entry(effect).or_default() += count;
        }
    }
    if cases >= QUICK_CASES {
        let missing: Vec<_> = EFFECTS.iter().filter(|e| !seen.contains_key(*e)).collect();
        assert!(missing.is_empty(), "no generated page shows {missing:?}; seen: {seen:?}");
    }
}

// ---- Comparison ----

struct Case {
    seed: u64,
    job: TrapJob,
    planes: Vec<Vec<u8>>,
    labels: Option<Vec<u16>>,
    /// Rows per push in the cut runs.
    rows: usize,
}

/// Names the page when a check, or the module itself, panics.
struct NameOnPanic<'a>(&'a Case);

impl Drop for NameOnPanic<'_> {
    fn drop(&mut self) {
        if std::thread::panicking() {
            let Case { seed, job, .. } = self.0;
            eprintln!("page {} x {}, seed {seed}; rerun with CRAFT_TRAP_SEED={seed} CRAFT_TRAP_CASES=1", job.width, job.height);
            eprintln!("{job:#?}");
        }
    }
}

fn check(case: &Case) -> Effects {
    let _name = NameOnPanic(case);
    let expected = model(case);
    let whole = case.job.height as usize;
    for (rows, threads) in [(whole, 1), (case.rows, 1), (whole, 3), (case.rows, 3)] {
        let (planes, stats) = run(case, rows, threads);
        if let Some(difference) = first_difference(case, &planes, &expected.planes) {
            panic!("{rows} rows a push, {threads} threads: {difference}");
        }
        assert_eq!(stats, expected.stats, "{rows} rows a push, {threads} threads: counts per area (left: module, right: rules)");
    }
    expected.effects
}

fn run(case: &Case, rows: usize, threads: usize) -> (Vec<Vec<u8>>, Vec<TrapStats>) {
    let mut job = case.job.clone();
    job.threads = threads;
    let (width, height) = (job.width as usize, job.height as usize);
    let mut out = vec![Vec::new(); case.planes.len()];
    let mut trapper = Trapper::new(job).unwrap();
    for top in (0..height).step_by(rows) {
        let span = top * width..(top + rows).min(height) * width;
        let planes: Vec<&[u8]> = case.planes.iter().map(|p| &p[span.clone()]).collect();
        let labels = case.labels.as_ref().map(|l| &l[span.clone()]);
        append(&mut out, &trapper.push(&planes, labels).unwrap(), width);
    }
    (out, trapper.finish().unwrap())
}

fn append(out: &mut [Vec<u8>], got: &TrappedRows, width: usize) {
    if got.rows == 0 {
        return;
    }
    assert_eq!(got.planes.len(), out.len(), "a plane per ink");
    for (plane, more) in out.iter_mut().zip(&got.planes) {
        assert_eq!((plane.len(), more.len()), (got.top as usize * width, got.rows as usize * width), "rows follow on from those before");
        plane.extend_from_slice(more);
    }
}

fn first_difference(case: &Case, got: &[Vec<u8>], expected: &[Vec<u8>]) -> Option<String> {
    let page = Page::new(case);
    for (ink, (got, expected)) in got.iter().zip(expected).enumerate() {
        assert_eq!(got.len(), expected.len(), "ink {ink}: every row comes back");
    }
    for p in page.pixels() {
        let n = page.at(p);
        for (ink, (got, expected)) in got.iter().zip(expected).enumerate() {
            if got[n] != expected[n] {
                let (was, got, expected) = (case.planes[ink][n], got[n], expected[n]);
                let owner = page.owner(&case.job.areas, p);
                return Some(format!("pixel {p:?} ink {ink}: module {got}, rules {expected}, input {was}; its area and settings: {owner:?}"));
            }
        }
    }
    None
}

// ---- The rules ----

type Px = (i32, i32);
/// How often the rules did each thing, so the test can tell that its pages reach them.
type Effects = BTreeMap<&'static str, u64>;

const STRIP: &str = "a strip on one side";
const CENTRED: &str = "a strip on both sides";
const KEEPAWAY: &str = "a keepaway";
const KEEPAWAY_BLENDED: &str = "a keepaway on a blended pixel of the lighter side";
const THIN: &str = "a thin line skipped";
const IMAGE_EDGE: &str = "an image edge skipped";
const OVERLAP: &str = "ink only an overlapping end gives";
const OWN_INK: &str = "own ink raised in a blended pixel";
const MITER: &str = "a corner pixel only a miter covers";
const BEVEL: &str = "a corner pixel a bevel leaves out";
const SUPPORT: &str = "a rich black's support ink left out of the strip beside it";
const SPECK: &str = "an isolated speck left alone";
const NOT_JOINED: &str = "junction ink held back from a pixel not joined to it";
const EFFECTS: [&str; 13] =
    [STRIP, CENTRED, KEEPAWAY, KEEPAWAY_BLENDED, THIN, IMAGE_EDGE, OVERLAP, OWN_INK, MITER, BEVEL, SUPPORT, SPECK, NOT_JOINED];

const EPS: f64 = 1e-9;
/// One of each pair of opposite neighbours.
const OPPOSITE: [Px; 4] = [(1, 0), (0, 1), (1, 1), (1, -1)];

struct Model {
    planes: Vec<Vec<u8>>,
    stats: Vec<TrapStats>,
    effects: Effects,
}

fn model(case: &Case) -> Model {
    let page = Page::new(case);
    let areas = &case.job.areas;
    let mut out = Model { planes: case.planes.clone(), stats: vec![TrapStats::default(); areas.len()], effects: Effects::new() };
    let mut worked: Vec<(Rules, Vec<Outcome>)> = Vec::new();
    for p in page.pixels() {
        let Some((area, set)) = page.owner(areas, p) else { continue };
        let known = worked.iter().position(|(rules, _)| rules.set == set).unwrap_or_else(|| {
            let rules = Rules::new(&page, set);
            let outcomes = rules.outcomes();
            worked.push((rules, outcomes));
            worked.len() - 1
        });
        let (rules, outcomes) = &worked[known];
        out.take(rules, p, area, &outcomes[page.at(p)]);
    }
    out
}

impl Model {
    fn take(&mut self, rules: &Rules, p: Px, area: usize, outcome: &Outcome) {
        for (plane, tint) in self.planes.iter_mut().zip(&outcome.tints) {
            plane[rules.page.at(p)] = u8::try_from(*tint).unwrap();
        }
        let stats = &mut self.stats[area];
        stats.traps += u64::from(outcome.trapped);
        stats.thin_skipped += u64::from(outcome.thin);
        for effect in &outcome.effects {
            *self.effects.entry(*effect).or_default() += 1;
        }
        for n in [(p.0 + 1, p.1), (p.0, p.1 + 1)] {
            if !rules.page.holds(n) {
                continue;
            }
            stats.edges += u64::from(rules.boundary(p, n));
            if rules.differ(p, n) && !rules.enabled(p, n) {
                stats.image_edges_skipped += 1;
                *self.effects.entry(IMAGE_EDGE).or_default() += 1;
            }
        }
    }
}

struct Page<'a> {
    w: i32,
    h: i32,
    inks: &'a [TrapInk],
    planes: &'a [Vec<u8>],
    labels: Option<&'a [u16]>,
    one_bit: &'a [u16],
}

impl<'a> Page<'a> {
    fn new(case: &'a Case) -> Self {
        let Case { job, planes, labels, .. } = case;
        Self { w: job.width as i32, h: job.height as i32, inks: &job.inks, planes, labels: labels.as_deref(), one_bit: &job.one_bit_labels }
    }

    fn pixels(&self) -> impl Iterator<Item = Px> {
        let (w, h) = (self.w, self.h);
        (0..h).flat_map(move |y| (0..w).map(move |x| (x, y)))
    }

    fn holds(&self, p: Px) -> bool {
        (0..self.w).contains(&p.0) && (0..self.h).contains(&p.1)
    }

    fn at(&self, p: Px) -> usize {
        (p.1 * self.w + p.0) as usize
    }

    fn tint(&self, ink: usize, p: Px) -> i32 {
        i32::from(self.planes[ink][self.at(p)])
    }

    fn tints(&self, p: Px) -> Vec<i32> {
        (0..self.inks.len()).map(|ink| self.tint(ink, p)).collect()
    }

    fn label(&self, p: Px) -> u16 {
        match self.labels.map_or(0, |l| l[self.at(p)]) {
            u16::MAX => 0,
            label => label,
        }
    }

    /// The area whose settings `p` uses; none when it is copied.
    fn owner<'s>(&self, areas: &'s [TrapArea], p: Px) -> Option<(usize, &'s TrapSettings)> {
        let (x, y) = (p.0 as u32, p.1 as u32);
        let (n, area) = areas.iter().enumerate().rfind(|(_, a)| (a.x0..a.x1).contains(&x) && (a.y0..a.y1).contains(&y))?;
        area.settings.as_ref().filter(|s| s.width > 0 || s.black_width > 0).map(|s| (n, s))
    }
}

fn counts(ink: &TrapInk) -> bool {
    matches!(ink.ink_type, TrapInkType::Normal | TrapInkType::Opaque)
}

/// A fraction of full tint as a byte threshold.
fn level(fraction: f32) -> i32 {
    ((f64::from(fraction) * 255.0 - 1e-4).ceil() as i32).max(1)
}

fn step(p: Px, by: Px, times: i32) -> Px {
    (p.0 + by.0 * times, p.1 + by.1 * times)
}

/// The rules over a whole page under one area's settings. The vectors from `mixed` on hold an entry per pixel.
struct Rules<'a> {
    page: &'a Page<'a>,
    set: &'a TrapSettings,
    step: i32,
    black_tint: i32,
    /// Every offset within reach, nearest first, then smallest x, then smallest y.
    offsets: Vec<Px>,
    mixed: Vec<bool>,
    blended: Vec<bool>,
    /// Effective region colours; 0 for the inks that don't count.
    colours: Vec<Vec<i32>>,
    /// Whether there is a boundary towards the right and the lower neighbour.
    right: Vec<bool>,
    below: Vec<bool>,
}

struct Outcome {
    tints: Vec<i32>,
    trapped: bool,
    thin: bool,
    effects: Vec<&'static str>,
}

struct Side<'a> {
    tints: &'a [i32],
    nd: f64,
    black: bool,
    opaque: bool,
}

struct Pair<'a> {
    a: Side<'a>,
    b: Side<'a>,
    into_a: i32,
    into_b: i32,
    a_outranked: bool,
    keepaway: Option<Keepaway>,
}

struct Keepaway {
    a_is_black: bool,
    /// Ink and limit.
    limits: Vec<(usize, i32)>,
}

impl<'a> Rules<'a> {
    fn new(page: &'a Page<'a>, set: &'a TrapSettings) -> Self {
        let mut rules = Self {
            page,
            set,
            step: level(set.step),
            black_tint: level(set.black_color),
            offsets: offsets(set),
            mixed: Vec::new(),
            blended: Vec::new(),
            colours: Vec::new(),
            right: Vec::new(),
            below: Vec::new(),
        };
        rules.mixed = page.pixels().map(|p| rules.between(p)).collect();
        rules.blended = page.pixels().map(|p| rules.mixed[page.at(p)] || rules.isolated(p)).collect();
        let region: Vec<Vec<i32>> = page.pixels().map(|p| rules.region_colour(p)).collect();
        rules.colours = region.iter().map(|c| rules.effective(c)).collect();
        rules.right = page.pixels().map(|p| rules.edge(p, (p.0 + 1, p.1))).collect();
        rules.below = page.pixels().map(|p| rules.edge(p, (p.0, p.1 + 1))).collect();
        rules
    }

    fn counting(&self) -> impl Iterator<Item = usize> {
        self.page.inks.iter().enumerate().filter(|(_, ink)| counts(ink)).map(|(i, _)| i)
    }

    // 1. Blended pixels and region colour

    fn between(&self, p: Px) -> bool {
        OPPOSITE.iter().any(|d| {
            let (a, b) = (step(p, *d, -1), step(p, *d, 1));
            self.page.holds(a) && self.page.holds(b) && self.is_blend_of(p, a, b)
        })
    }

    fn is_blend_of(&self, p: Px, a: Px, b: Px) -> bool {
        let tints = |i: usize| (self.page.tint(i, p), self.page.tint(i, a), self.page.tint(i, b));
        let within = self.counting().all(|i| {
            let (p, a, b) = tints(i);
            3 * a.min(b) <= 4 * (p + 1) && p <= a.max(b) + 1
        });
        let strictly = self.counting().any(|i| {
            let (p, a, b) = tints(i);
            (a - b).abs() >= self.step && a.min(b) < p && p < a.max(b)
        });
        within && strictly && (self.raw_apart(p, a) || self.raw_apart(p, b)) && self.keeps_three_quarters(p, a, b)
    }

    /// Whether `p` holds enough of the inks that change over from `a` to `b`; true when they don't go both ways.
    fn keeps_three_quarters(&self, p: Px, a: Px, b: Px) -> bool {
        // The least share of the inks that `from` has S or more of over `to`.
        let least_share = |from: Px, to: Px| {
            let tints = self.counting().map(|i| (self.page.tint(i, p), self.page.tint(i, from), self.page.tint(i, to)));
            let falling = tints.filter(|(_, from, to)| from - to >= self.step);
            falling.map(|(p, from, to)| f64::from(p - to + 1) / f64::from(from - to)).reduce(f64::min)
        };
        match (least_share(a, b), least_share(b, a)) {
            (Some(falling), Some(rising)) => falling + rising >= 0.75,
            _ => true,
        }
    }

    fn raw_apart(&self, p: Px, q: Px) -> bool {
        self.counting().any(|i| (self.page.tint(i, p) - self.page.tint(i, q)).abs() >= self.step)
    }

    fn isolated(&self, p: Px) -> bool {
        let mut neighbours = square(1).into_iter().map(|d| step(p, d, 1)).filter(|n| *n != p && self.page.holds(*n)).peekable();
        neighbours.peek().is_some() && neighbours.all(|n| self.raw_apart(p, n))
    }

    fn region_colour(&self, p: Px) -> Vec<i32> {
        if !self.blended[self.page.at(p)] {
            return self.page.tints(p);
        }
        let usable = |s: &Px| self.page.holds(*s) && !self.blended[self.page.at(*s)] && self.page.label(*s) == self.page.label(p);
        let distance = |s: &Px| (s.0 - p.0) * (s.0 - p.0) + (s.1 - p.1) * (s.1 - p.1);
        let solid = square(2).into_iter().map(|d| step(p, d, 1)).filter(usable).min_by_key(|s| (distance(s), s.0, s.1));
        self.page.tints(solid.unwrap_or(p))
    }

    fn effective(&self, colour: &[i32]) -> Vec<i32> {
        let covered = self.is_opaque(colour);
        let tint = |(ink, tint): (&TrapInk, &i32)| match ink.ink_type {
            TrapInkType::Opaque => *tint,
            TrapInkType::Normal if !covered => *tint,
            _ => 0,
        };
        self.page.inks.iter().zip(colour).map(tint).collect()
    }

    fn is_opaque(&self, colour: &[i32]) -> bool {
        self.page.inks.iter().zip(colour).any(|(ink, tint)| ink.ink_type == TrapInkType::Opaque && *tint >= self.step)
    }

    // 2. Boundaries

    fn colour(&self, p: Px) -> &[i32] {
        &self.colours[self.page.at(p)]
    }

    fn differ(&self, p: Px, q: Px) -> bool {
        self.colour(p).iter().zip(self.colour(q)).any(|(a, b)| (a - b).abs() >= self.step)
    }

    fn edge(&self, p: Px, n: Px) -> bool {
        if !self.page.holds(n) {
            return false;
        }
        let inside_an_image = self.page.label(p) != 0 && self.page.label(p) == self.page.label(n);
        self.differ(p, n) && (self.set.images_internally || !inside_an_image)
    }

    /// Whether two pixels side by side have a boundary between them.
    fn boundary(&self, p: Px, q: Px) -> bool {
        if !self.page.holds(p) || !self.page.holds(q) {
            return false;
        }
        let first = self.page.at((p.0.min(q.0), p.1.min(q.1)));
        if p.1 == q.1 { self.right[first] } else { self.below[first] }
    }

    // 3. Nearest boundary

    fn near(&self, q: Px) -> Option<Px> {
        self.offsets.iter().map(|d| step(q, *d, 1)).find(|s| self.page.holds(*s) && self.reached(q, *s))
    }

    fn reached(&self, q: Px, s: Px) -> bool {
        let mut at = q;
        while at != s {
            let next = if at.0 == s.0 { (at.0, at.1 + (s.1 - at.1).signum()) } else { (at.0 + (s.0 - at.0).signum(), at.1) };
            if self.boundary(at, next) {
                return next == s;
            }
            at = next;
        }
        false
    }

    // 4. Judging a pair

    fn enabled(&self, q: Px, s: Px) -> bool {
        match (self.page.label(q), self.page.label(s)) {
            (0, 0) => true,
            (0, image) | (image, 0) if self.page.one_bit.contains(&image) => self.set.one_bit_images,
            (0, _) | (_, 0) => self.set.objects_to_images,
            (a, b) if a == b => self.set.images_internally,
            _ => self.set.images_to_images,
        }
    }

    /// Whether `q` is the image, when `placement` decides for the pair.
    fn placed_image(&self, q: Px, s: Px) -> Option<bool> {
        let (a, b) = (self.page.label(q), self.page.label(s));
        let object_to_image = (a == 0) != (b == 0) && !self.page.one_bit.contains(&a.max(b));
        object_to_image.then_some(a != 0)
    }

    fn density(&self, colour: &[i32]) -> f64 {
        let inks = self.page.inks.iter().zip(colour).filter(|(ink, _)| counts(ink));
        inks.map(|(ink, tint)| -(1.0 - f64::from(*tint) / 255.0 * (1.0 - 10f64.powf(-f64::from(ink.density)))).log10()).sum()
    }

    fn is_black_ink(&self, ink: usize, tint: i32) -> bool {
        let ink = &self.page.inks[ink];
        counts(ink) && ink.density >= self.set.black_density && tint >= self.black_tint
    }

    fn side(&self, p: Px) -> Side<'_> {
        let tints = self.colour(p);
        let black = tints.iter().enumerate().any(|(i, tint)| self.is_black_ink(i, *tint));
        Side { tints, nd: self.density(tints), black, opaque: self.is_opaque(tints) }
    }

    /// `a` is the side of `q`, `b` the side of `s`; none when their kind of edge is switched off.
    fn judge(&self, q: Px, s: Px) -> Option<Pair<'_>> {
        if !self.enabled(q, s) {
            return None;
        }
        let (a, b) = (self.side(q), self.side(s));
        let (into_a, into_b) = if self.needed(&a, &b) { self.depths(&a, &b, self.placed_image(q, s)) } else { (0, 0) };
        let a_outranked = into_a > into_b || (into_a == into_b && into_a >= 1 && self.is_dark(&a, &b));
        let keepaway = self.keepaway(&a, &b);
        Some(Pair { a, b, into_a, into_b, a_outranked, keepaway })
    }

    /// The place in the trapping sequence of the first ink in which `a` exceeds `b`.
    fn first_exceeding(&self, a: &Side, b: &Side) -> Option<(u16, usize)> {
        let exceeding = |i: &usize| a.tints[*i] - b.tints[*i] >= self.step;
        (0..a.tints.len()).filter(exceeding).map(|i| (self.page.inks[i].order, i)).min()
    }

    fn needed(&self, a: &Side, b: &Side) -> bool {
        let shared: Vec<i32> = a.tints.iter().zip(b.tints).map(|(a, b)| *a.min(b)).collect();
        self.first_exceeding(a, b).is_some() && self.first_exceeding(b, a).is_some() && self.density(&shared) + EPS < a.nd.min(b.nd) / 2.0
    }

    fn is_dark(&self, a: &Side, b: &Side) -> bool {
        if a.black != b.black {
            a.black
        } else if (a.nd - b.nd).abs() <= EPS {
            self.first_exceeding(b, a) < self.first_exceeding(a, b)
        } else {
            a.nd > b.nd
        }
    }

    /// Depths of a needed trap into `a` and into `b`.
    fn depths(&self, a: &Side, b: &Side, a_is_image: Option<bool>) -> (i32, i32) {
        let width = if a.black || b.black { self.set.black_width } else { self.set.width };
        let w = width as i32;
        match (a.opaque, b.opaque) {
            (true, true) => return (0, 0),
            (true, false) => return (0, w),
            (false, true) => return (w, 0),
            (false, false) => {}
        }
        let a_is_dark = self.is_dark(a, b);
        let (small, large) = (w / 2, w - w / 2);
        let centred = if a_is_dark { (large, small) } else { (small, large) };
        let all_into_a = |yes: bool| if yes { (w, 0) } else { (0, w) };
        if let Some(a_is_image) = a_is_image {
            match self.set.placement {
                ImagePlacement::Center => return centred,
                ImagePlacement::Choke => return all_into_a(a_is_image),
                ImagePlacement::Spread => return all_into_a(!a_is_image),
                ImagePlacement::NeutralDensity => {}
            }
        }
        let (light, dark) = if a_is_dark { (b.nd, a.nd) } else { (a.nd, b.nd) };
        if light.min(dark) <= f64::from(self.set.sliding) * dark + EPS { all_into_a(a_is_dark) } else { centred }
    }

    fn keepaway(&self, a: &Side, b: &Side) -> Option<Keepaway> {
        let applies = |black: &Side, other: &Side| black.black && !black.opaque && !other.black && other.nd + EPS < black.nd;
        let a_is_black = applies(a, b);
        if !a_is_black && !applies(b, a) {
            return None;
        }
        let (black, lighter) = if a_is_black { (a, b) } else { (b, a) };
        let held_back = |i: &usize| {
            let normal = self.page.inks[*i].ink_type == TrapInkType::Normal;
            normal && !self.is_black_ink(*i, black.tints[*i]) && black.tints[*i] > lighter.tints[*i]
        };
        let limits = (0..black.tints.len()).filter(held_back).map(|i| (i, lighter.tints[i])).collect();
        Some(Keepaway { a_is_black, limits })
    }

    // 5. Shape

    fn covered(&self, q: Px, s: Px, n: i32) -> bool {
        let (dx, dy) = ((s.0 - q.0).abs(), (s.1 - q.1).abs());
        match self.set.join {
            JoinStyle::Miter if self.is_corner(q, s) => n >= 1 && dx <= n && dy <= n,
            JoinStyle::Bevel if self.is_corner(q, s) => n >= 1 && dx + dy <= n,
            _ => round_covers(q, s, n),
        }
    }

    fn is_corner(&self, q: Px, s: Px) -> bool {
        let (ux, uy) = ((q.0 - s.0).signum(), (q.1 - s.1).signum());
        ux != 0 && uy != 0 && self.straight(s, (-ux, 0), (0, uy)) && self.straight(s, (0, -uy), (ux, 0))
    }

    /// Whether the three pixels from `s` are one region with a boundary along their side `towards`.
    fn straight(&self, s: Px, along: Px, towards: Px) -> bool {
        (0..3).all(|k| {
            let p = step(s, along, k);
            let joined = k == 0 || !self.boundary(step(s, along, k - 1), p);
            self.page.holds(p) && joined && self.boundary(p, step(p, towards, 1))
        })
    }

    // 6. Half thickness

    fn is_mid(&self, q: Px, s: Px) -> bool {
        let o = (2 * q.0 - s.0, 2 * q.1 - s.1);
        let (ux, uy) = ((s.0 - q.0).signum(), (s.1 - q.1).signum());
        self.page.holds(o) && ((ux != 0 && self.boundary(o, (o.0 + ux, o.1))) || (uy != 0 && self.boundary(o, (o.0, o.1 + uy))))
    }

    // 7. Ink

    fn outcomes(&self) -> Vec<Outcome> {
        let junctions: Vec<Vec<Px>> = match self.set.end {
            EndStyle::Overlap => self.page.pixels().map(|p| self.junction_darks(p)).collect(),
            EndStyle::Miter => Vec::new(),
        };
        self.page.pixels().map(|q| self.outcome(q, &junctions)).collect()
    }

    fn outcome(&self, q: Px, junctions: &[Vec<Px>]) -> Outcome {
        let mut out = Outcome { tints: self.page.tints(q), trapped: false, thin: false, effects: Vec::new() };
        let near = self.near(q);
        let mid = near.is_some_and(|s| self.is_mid(q, s));
        if let Some(s) = near
            && let Some(pair) = self.judge(q, s)
        {
            self.keep_away(q, s, &pair, &mut out);
            self.strip(q, s, &pair, mid, &mut out);
            self.own_ink(q, s, &pair, &mut out);
        }
        if !junctions.is_empty() && !mid {
            self.overlap(q, junctions, &mut out);
        }
        out
    }

    fn mixed(&self, q: Px) -> bool {
        self.mixed[self.page.at(q)]
    }

    fn keep_away(&self, q: Px, s: Px, pair: &Pair, out: &mut Outcome) {
        let Some(Keepaway { a_is_black, limits }) = &pair.keepaway else { return };
        let depth = self.set.black_width as i32;
        let applies = if *a_is_black { self.covered(q, s, depth) } else { depth >= 1 && self.mixed(q) && within_two(q, s) };
        if !applies {
            return;
        }
        for (ink, limit) in limits {
            if out.tints[*ink] > *limit {
                out.tints[*ink] = *limit;
                out.effects.push(if *a_is_black { KEEPAWAY } else { KEEPAWAY_BLENDED });
            }
        }
    }

    /// Adds to `q` the ink of the far side, or with `own` raises the ink of its own side. Keepaway inks never spread.
    /// Returns whether a tint changed.
    fn add_ink(&self, tints: &mut [i32], pair: &Pair, own: bool) -> bool {
        let (from, to) = if own { (pair.b.tints, pair.a.tints) } else { (pair.a.tints, pair.b.tints) };
        let mut changed = false;
        for (ink, tint) in tints.iter_mut().enumerate() {
            let (from, to) = (from[ink], to[ink]);
            if to > from && !pair.keeps_away(ink) {
                let trap = (f64::from(from) + f64::from(self.set.reduction) * f64::from(to - from)).round() as i32;
                changed |= trap > *tint;
                *tint = trap.max(*tint);
            }
        }
        changed
    }

    fn strip(&self, q: Px, s: Px, pair: &Pair, mid: bool, out: &mut Outcome) {
        let n = pair.into_a;
        if n < 1 {
            return;
        }
        if mid {
            out.thin = (s.0 - q.0).abs() + (s.1 - q.1).abs() == 1;
            if out.thin {
                out.effects.push(THIN);
            }
            return;
        }
        let covered = self.covered(q, s, n);
        if covered != round_covers(q, s, n) {
            out.effects.push(if covered { MITER } else { BEVEL });
        }
        if covered {
            out.trapped = true;
            self.add_ink(&mut out.tints, pair, false);
            out.effects.push(if pair.into_b >= 1 { CENTRED } else { STRIP });
            if pair.keepaway.as_ref().is_some_and(|k| !k.a_is_black && !k.limits.is_empty()) {
                out.effects.push(SUPPORT);
            }
        }
    }

    fn own_ink(&self, q: Px, s: Px, pair: &Pair, out: &mut Outcome) {
        let (dx, dy) = (s.0 - q.0, s.1 - q.1);
        let away = if dx.abs() >= dy.abs() { (dx.signum(), 0) } else { (0, dy.signum()) };
        let far_is_deep = !self.boundary(s, step(s, away, 1));
        if !within_two(q, s) || pair.into_b < 1 || !far_is_deep {
            return;
        }
        if self.mixed(q) {
            if self.add_ink(&mut out.tints, pair, true) {
                out.effects.push(OWN_INK);
            }
        } else if self.blended[self.page.at(q)] && self.add_ink(&mut out.tints.clone(), pair, true) {
            out.effects.push(SPECK);
        }
    }

    // 8. EndStyle::Overlap

    /// The junction darks of `l` over the four blocks around it; none when it is no junction pixel.
    fn junction_darks(&self, l: Px) -> Vec<Px> {
        let gives_ink_to = |d: Px| self.judge(l, d).is_some_and(|pair| pair.into_b >= 1);
        let mut darks = Vec::new();
        for (ux, uy) in [(-1, -1), (1, -1), (-1, 1), (1, 1)] {
            let across = (l.0 + ux, l.1 + uy);
            if !self.page.holds(across) {
                continue;
            }
            let (row, column) = ((l.0 + ux, l.1), (l.0, l.1 + uy));
            let outranked = || [row, column, across].into_iter().any(|other| self.judge(l, other).is_some_and(|pair| pair.a_outranked));
            for beside in [row, column] {
                if self.boundary(beside, across) && gives_ink_to(beside) && gives_ink_to(across) && !outranked() {
                    darks.extend([beside, across]);
                }
            }
        }
        darks
    }

    fn overlap(&self, q: Px, junctions: &[Vec<Px>], out: &mut Outcome) {
        let darks_of = |p: Px| &junctions[self.page.at(p)];
        let nearest = self.offsets.iter().map(|d| step(q, *d, 1)).find(|j| self.page.holds(*j) && !darks_of(*j).is_empty());
        let Some(j) = nearest.filter(|j| *j != q) else { return };
        let Some(pair) = self.judge(q, j) else { return };
        if !round_covers(q, j, pair.into_a) {
            return;
        }
        if darks_of(j).iter().any(|d| self.joined(q, *d)) {
            out.trapped = true;
            if self.add_ink(&mut out.tints, &pair, false) {
                out.effects.push(OVERLAP);
            }
        } else if self.add_ink(&mut out.tints.clone(), &pair, false) {
            out.effects.push(NOT_JOINED);
        }
    }

    fn joined(&self, q: Px, d: Px) -> bool {
        [(d.0, q.1), (q.0, d.1)].into_iter().any(|turn| self.is_open(q, turn) && self.is_open(turn, d))
    }

    /// Whether the straight walk from `from` to `to` crosses no boundary.
    fn is_open(&self, from: Px, to: Px) -> bool {
        let by = ((to.0 - from.0).signum(), (to.1 - from.1).signum());
        let mut at = from;
        while at != to {
            let next = step(at, by, 1);
            if self.boundary(at, next) {
                return false;
            }
            at = next;
        }
        true
    }
}

impl Pair<'_> {
    fn keeps_away(&self, ink: usize) -> bool {
        self.keepaway.as_ref().is_some_and(|k| k.limits.iter().any(|(held, _)| *held == ink))
    }
}

fn within_two(q: Px, s: Px) -> bool {
    (s.0 - q.0).abs() <= 2 && (s.1 - q.1).abs() <= 2
}

/// The offsets up to `reach` in x and in y, (0, 0) among them.
fn square(reach: i32) -> Vec<Px> {
    (-reach..=reach).flat_map(|dx| (-reach..=reach).map(move |dy| (dx, dy))).collect()
}

fn offsets(set: &TrapSettings) -> Vec<Px> {
    let w = set.width.max(set.black_width) as i32;
    let reach = if matches!(set.join, JoinStyle::Miter) { 2 * w * w } else { (w + 1) * (w + 1) - 1 }.max(8);
    let mut all = square(2 * w + 2);
    all.retain(|(dx, dy)| dx * dx + dy * dy <= reach);
    all.sort_by_key(|(dx, dy)| (dx * dx + dy * dy, *dx, *dy));
    all
}

fn round_covers(q: Px, s: Px, n: i32) -> bool {
    let twice_less_half = |d: i32| (2 * d.abs() - 1).max(0);
    let (x, y) = (twice_less_half(s.0 - q.0), twice_less_half(s.1 - q.1));
    n >= 1 && x * x + y * y <= 4 * n * n
}

// ---- Generated pages ----

/// Splitmix64.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let z = (self.0 ^ (self.0 >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        let z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// Both ends included.
    fn range(&mut self, low: i32, high: i32) -> i32 {
        low + (self.next() % (high - low + 1) as u64) as i32
    }

    fn chance(&mut self, percent: i32) -> bool {
        self.range(1, 100) <= percent
    }

    fn pick<T: Clone>(&mut self, from: &[T]) -> T {
        from[(self.next() % from.len() as u64) as usize].clone()
    }

    fn fraction(&mut self) -> f32 {
        self.range(0, 1000) as f32 / 1000.0
    }
}

type Colour = Vec<u8>;

struct Canvas {
    w: i32,
    h: i32,
    colours: Vec<Colour>,
}

/// Half open.
#[derive(Clone, Copy)]
struct Block {
    x0: i32,
    y0: i32,
    x1: i32,
    y1: i32,
}

impl Block {
    fn holds(&self, x: i32, y: i32) -> bool {
        (self.x0..self.x1).contains(&x) && (self.y0..self.y1).contains(&y)
    }
}

/// Pages this tall let a push finish enough rows for the module to share them between threads.
const TALL: i32 = 60;

impl Case {
    fn generate(seed: u64) -> Self {
        let mut rng = Rng(seed);
        let (w, h) = match rng.range(0, 23) {
            0 => (rng.range(3, 8), rng.range(TALL, 140)),
            1 | 2 => (rng.range(1, 24), 1),
            3 | 4 => (1, rng.range(1, 24)),
            5 | 6 => (rng.range(1, 4), rng.range(1, 4)),
            _ => (rng.range(4, 24), rng.range(4, 24)),
        };
        let inks = inks(&mut rng);
        let set = settings(&mut rng, h);
        let palette = palette(&mut rng, &inks, &set);
        let mut canvas = Canvas { w, h, colours: vec![palette[0].clone(); (w * h) as usize] };
        let scene = SCENES[(seed % SCENES.len() as u64) as usize];
        scene(&mut rng, &mut canvas, &palette);
        if h >= TALL {
            for _ in 0..4 {
                rectangles(&mut rng, &mut canvas, &palette);
            }
        }
        if rng.chance(12) {
            speckle(&mut rng, &mut canvas, &palette);
        }
        let labels = labels(&mut rng, &mut canvas, &palette);
        let planes = (0..inks.len()).map(|ink| canvas.colours.iter().map(|c| c[ink]).collect()).collect();
        let rows = if rng.chance(35) { 1 } else { rng.range(1, h) };
        let mut job = TrapJob::new(w as u32, h as u32, inks);
        job.areas = areas(&mut rng, w, h, &set);
        job.one_bit_labels = [1, 2, 3].into_iter().filter(|_| rng.chance(30)).collect();
        Self { seed, job, planes, labels, rows: rows as usize }
    }
}

fn inks(rng: &mut Rng) -> Vec<TrapInk> {
    const PROCESS: [f32; 6] = [0.61, 0.76, 0.16, 1.7, 0.3, 1.2];
    const OTHER: [f32; 10] = [0.001, 0.05, 0.16, 0.4, 0.61, 0.76, 1.0, 1.6, 1.7, 10.0];
    let count: usize = rng.pick(&[1, 2, 2, 3, 3, 4, 4, 4, 5, 6]);
    let (kind, equal, plain) = (rng.range(0, 9), rng.pick(&OTHER), rng.chance(60));
    let first = rng.range(0, 5) as usize;
    let ink = |n: usize| TrapInk {
        density: match kind {
            0..=4 => PROCESS[(first + n) % PROCESS.len()],
            5 | 6 => equal,
            _ => rng.pick(&OTHER),
        },
        ink_type: if plain || rng.chance(55) {
            TrapInkType::Normal
        } else {
            rng.pick(&[TrapInkType::Opaque, TrapInkType::Opaque, TrapInkType::Transparent, TrapInkType::OpaqueIgnore])
        },
        order: rng.range(0, 3) as u16,
    };
    (0..count).map(ink).collect()
}

fn settings(rng: &mut Rng, page_height: i32) -> TrapSettings {
    let any = [rng.fraction(), rng.fraction(), rng.fraction(), rng.fraction(), rng.fraction()];
    let (width, black_width) = if page_height >= TALL {
        (rng.range(1, 3), rng.range(1, 3))
    } else {
        (rng.pick(&[0, 1, 1, 2, 2, 3, 3, 4, 5]), rng.pick(&[0, 1, 2, 2, 3, 4, 5, 6]))
    };
    TrapSettings {
        width: width as u32,
        black_width: black_width as u32,
        join: match rng.range(0, 2) {
            0 => JoinStyle::Miter,
            1 => JoinStyle::Round,
            _ => JoinStyle::Bevel,
        },
        end: if rng.chance(50) { EndStyle::Miter } else { EndStyle::Overlap },
        placement: match rng.range(0, 3) {
            0 => ImagePlacement::Center,
            1 => ImagePlacement::Choke,
            2 => ImagePlacement::Spread,
            _ => ImagePlacement::NeutralDensity,
        },
        objects_to_images: rng.chance(75),
        images_to_images: rng.chance(65),
        images_internally: rng.chance(50),
        one_bit_images: rng.chance(65),
        step: rng.pick(&[0.0, 0.02, 0.08, 0.1, 0.1, 0.1, 0.2, 0.5, 1.0, any[0]]),
        black_color: rng.pick(&[0.0, 0.5, 0.7, 1.0, 1.0, 1.0, any[1]]),
        black_density: rng.pick(&[1.6, 1.6, 1.6, 1.6, 0.5, 0.0, 10.0, any[2]]),
        sliding: rng.pick(&[0.0, 0.7, 0.7, 1.0, any[3]]),
        reduction: rng.pick(&[0.0, 0.5, 1.0, 1.0, 1.0, any[4]]),
    }
}

/// Mostly plain tints and those around the thresholds.
fn tint(rng: &mut Rng, set: &TrapSettings) -> u8 {
    let (step, black) = (level(set.step), level(set.black_color));
    let any = rng.range(0, 255);
    let tints = [0, 0, 0, 0, 255, 255, 255, 128, step - 1, step, step + 1, 255 - step, 256 - step, black - 1, black, black + 1, any, any];
    rng.pick(&tints).clamp(0, 255) as u8
}

/// Two to five colours, some of them equal.
fn palette(rng: &mut Rng, inks: &[TrapInk], set: &TrapSettings) -> Vec<Colour> {
    let count = rng.range(2, 5) as usize;
    let mut all: Vec<Colour> = Vec::new();
    if rng.chance(35) {
        let mut by_density: Vec<usize> = (0..inks.len()).collect();
        by_density.sort_by(|a, b| inks[*a].density.total_cmp(&inks[*b].density));
        let (lightest, densest) = (by_density[0], by_density[inks.len() - 1]);
        if inks.len() > 2 && rng.chance(60) {
            // A black over the lightest ink, and the colour of all the other inks: often dense enough for a trap on both sides.
            all.push((0..inks.len()).map(|i| if i == densest || i == lightest { 255 } else { 0 }).collect());
            all.push((0..inks.len()).map(|i| if i == densest || i == lightest { 0 } else { 255 }).collect());
        } else {
            let mut black: Colour = inks.iter().map(|_| tint(rng, set)).collect();
            black[densest] = 255;
            all.push(black);
        }
    }
    while all.len() < count {
        let next = colour(rng, inks.len(), set, &all);
        all.push(next);
    }
    let first = rng.range(0, count as i32 - 1) as usize;
    all.rotate_left(first);
    all
}

fn colour(rng: &mut Rng, inks: usize, set: &TrapSettings, others: &[Colour]) -> Colour {
    let only = rng.range(0, inks as i32 - 1) as usize;
    match rng.range(0, 9) {
        0 => vec![0; inks],
        1..=4 => (0..inks).map(|i| if i == only { 255 } else { 0 }).collect(),
        5 | 6 => (0..inks).map(|_| if rng.chance(45) { tint(rng, set) } else { 0 }).collect(),
        7 if !others.is_empty() => {
            let mut near = rng.pick(others);
            let by = level(set.step) - rng.range(0, 1);
            near[only] = (i32::from(near[only]) + rng.pick(&[-by, by])).clamp(0, 255) as u8;
            near
        }
        _ => (0..inks).map(|_| tint(rng, set)).collect(),
    }
}

fn mix(a: &[u8], b: &[u8], share: f64) -> Colour {
    a.iter().zip(b).map(|(a, b)| (f64::from(*a) + (f64::from(*b) - f64::from(*a)) * share).round() as u8).collect()
}

impl Canvas {
    fn paint(&mut self, colour: &[u8], inside: impl Fn(i32, i32) -> bool) {
        self.paint_with(|x, y, _| inside(x, y).then(|| colour.to_vec()));
    }

    /// `colour` gets x, y and the colour there, and gives the new one, or none to leave the pixel.
    fn paint_with(&mut self, mut colour: impl FnMut(i32, i32, &[u8]) -> Option<Colour>) {
        for y in 0..self.h {
            for x in 0..self.w {
                let n = (y * self.w + x) as usize;
                if let Some(new) = colour(x, y, &self.colours[n]) {
                    self.colours[n] = new;
                }
            }
        }
    }

    /// Paints where `depth` is positive, with an edge `soft` pixels wide in which the tints sag by up to `dip`.
    fn blend(&mut self, colour: &[u8], (soft, dip): (f64, f64), depth: impl Fn(f64, f64) -> f64) {
        self.paint_with(|x, y, old| {
            let cover = (depth(f64::from(x), f64::from(y)) / soft + 0.5).clamp(0.0, 1.0);
            let sag = 1.0 - dip * 4.0 * cover * (1.0 - cover);
            Some(mix(old, colour, cover).iter().map(|t| (f64::from(*t) * sag).round() as u8).collect())
        });
    }

    fn block(&self, rng: &mut Rng) -> Block {
        let (x0, y0) = (rng.range(0, self.w - 1), rng.range(0, self.h - 1));
        Block { x0, y0, x1: rng.range(x0 + 1, self.w), y1: rng.range(y0 + 1, self.h) }
    }
}

type Scene = fn(&mut Rng, &mut Canvas, &[Colour]);
const SCENES: [Scene; 13] =
    [rectangles, thin_lines, meeting, squares, discs, slants, soft_lines, gradient, speckles, noise, crossing, faint_line, specks_near_an_edge];

/// Full tints of one ink each, in random order; white for each ink there isn't.
fn pure(rng: &mut Rng, inks: usize) -> [Colour; 4] {
    let mut order: Vec<usize> = (0..inks.max(4)).collect();
    for n in (1..order.len()).rev() {
        order.swap(n, rng.range(0, n as i32) as usize);
    }
    [0, 1, 2, 3].map(|n: usize| (0..inks).map(|i| if i == order[n] { 255 } else { 0 }).collect())
}

/// Four one-ink colours at a point, now and then with a one-pixel line along or near one of the two seams.
fn crossing(rng: &mut Rng, canvas: &mut Canvas, palette: &[Colour]) {
    let colours = pure(rng, palette[0].len());
    let (cx, cy) = (rng.range(0, canvas.w), rng.range(0, canvas.h));
    canvas.paint_with(|x, y, _| Some(colours[usize::from(x >= cx) + 2 * usize::from(y >= cy)].clone()));
    if rng.chance(60) {
        let (upright, off) = (rng.chance(50), rng.range(-2, 1));
        let colour = if rng.chance(70) { rng.pick(&colours) } else { rng.pick(palette) };
        canvas.paint(&colour, |x, y| if upright { x == cx + off } else { y == cy + off });
    }
}

/// Two shapes to put something small between or beside.
fn two_shapes(rng: &mut Rng, palette: &[Colour]) -> [Colour; 2] {
    if rng.chance(70) {
        let [a, b, ..] = pure(rng, palette[0].len());
        [a, b]
    } else {
        [palette[0].clone(), palette[1].clone()]
    }
}

/// A one-pixel line between two shapes, with a share of each: one of them faintly, or both near the least a blend keeps.
fn faint_line(rng: &mut Rng, canvas: &mut Canvas, palette: &[Colour]) {
    let [a, b] = two_shapes(rng, palette);
    let (seam, kind) = (rng.range(0, canvas.w), rng.range(0, 2));
    let first = f64::from(rng.fraction()) * 0.75;
    let second = if rng.chance(40) { 0.0 } else { 0.7 - first + f64::from(rng.fraction()) * 0.1 };
    let line: Colour = a.iter().zip(&b).map(|(a, b)| (f64::from(*a) * first + f64::from(*b) * second).round() as u8).collect();
    canvas.paint_with(|x, y, _| {
        let colour = match [x, y, x + y][kind as usize] - seam {
            0 => &line,
            1.. => &b,
            _ => &a,
        };
        Some(colour.clone())
    });
}

fn specks_near_an_edge(rng: &mut Rng, canvas: &mut Canvas, palette: &[Colour]) {
    let [a, b] = two_shapes(rng, palette);
    let seam = rng.range(0, canvas.w);
    canvas.paint(&a, |_, _| true);
    canvas.paint(&b, |x, _| x >= seam);
    for row in (rng.range(0, 2)..canvas.h).step_by(3) {
        let column = seam + rng.range(-4, 3);
        let speck = if rng.chance(60) { vec![0; a.len()] } else { rng.pick(palette) };
        canvas.paint(&speck, |x, y| (x, y) == (column, row));
    }
}

fn rectangles(rng: &mut Rng, canvas: &mut Canvas, palette: &[Colour]) {
    for _ in 0..rng.range(1, 5) {
        let (block, colour) = (canvas.block(rng), rng.pick(palette));
        canvas.paint(&colour, |x, y| block.holds(x, y));
    }
}

fn thin_lines(rng: &mut Rng, canvas: &mut Canvas, palette: &[Colour]) {
    let seam = rng.range(0, canvas.w);
    canvas.paint(&palette[1], |x, _| x >= seam);
    for _ in 0..rng.range(1, 2) {
        let (kind, thick, colour) = (rng.range(0, 3), rng.range(1, 5), rng.pick(palette));
        let start = if rng.chance(50) { seam } else { rng.range(0, canvas.w.max(canvas.h)) };
        canvas.paint(&colour, |x, y| {
            let across = [x, y, x + y, x - y + 4][kind as usize];
            (start..start + thick).contains(&across)
        });
    }
}

/// Four colours at a point, or three as a T or a triangle.
fn meeting(rng: &mut Rng, canvas: &mut Canvas, palette: &[Colour]) {
    let (cx, cy) = (rng.range(0, canvas.w), rng.range(0, canvas.h));
    let (kind, slope, turned) = (rng.range(0, 2), rng.range(-2, 2), rng.chance(50));
    let sector = |x: i32, y: i32| match kind {
        0 => usize::from(x >= 0) + 2 * usize::from(y >= 0),
        _ if y < 0 => 0,
        1 => 1 + usize::from(x >= 0),
        _ => 1 + usize::from(x > slope * y),
    };
    canvas.paint_with(|x, y, _| {
        let (x, y) = if turned { (y - cy, x - cx) } else { (x - cx, y - cy) };
        Some(palette[sector(x, y) % palette.len()].clone())
    });
}

fn squares(rng: &mut Rng, canvas: &mut Canvas, palette: &[Colour]) {
    let (x0, y0, side) = (rng.range(0, canvas.w / 2), rng.range(0, canvas.h / 2), rng.range(1, 12));
    let square = |inset: i32| Block { x0: x0 + inset, y0: y0 + inset, x1: x0 + side - inset, y1: y0 + side - inset };
    canvas.paint(&palette[1], |x, y| square(0).holds(x, y));
    if rng.chance(50) {
        let ring = rng.range(1, 4);
        canvas.paint(&palette[2 % palette.len()], |x, y| square(ring).holds(x, y));
    }
}

/// The width of a soft edge, and how far the tints sag in it.
fn softness(rng: &mut Rng) -> (f64, f64) {
    let dip = if rng.chance(50) { 0.0 } else { f64::from(rng.fraction()) * 0.4 };
    (f64::from(rng.range(1, 3)), dip)
}

/// A point of the page, in half pixels.
fn point(rng: &mut Rng, canvas: &Canvas) -> (f64, f64) {
    (f64::from(rng.range(0, 2 * canvas.w)) / 2.0, f64::from(rng.range(0, 2 * canvas.h)) / 2.0)
}

fn direction(rng: &mut Rng) -> (f64, f64) {
    let angle = if rng.chance(40) { f64::from(rng.range(0, 3)) * PI / 2.0 } else { f64::from(rng.fraction()) * 2.0 * PI };
    (angle.cos(), angle.sin())
}

fn discs(rng: &mut Rng, canvas: &mut Canvas, palette: &[Colour]) {
    for _ in 0..rng.range(1, 2) {
        let ((cx, cy), radius) = (point(rng, canvas), f64::from(rng.range(2, 20)) / 2.0);
        let (soft, colour) = (softness(rng), rng.pick(&palette[1..]));
        canvas.blend(&colour, soft, |x, y| radius - (x - cx).hypot(y - cy));
    }
}

fn slants(rng: &mut Rng, canvas: &mut Canvas, palette: &[Colour]) {
    let edges = rng.range(1, 2) as usize;
    for colour in palette.iter().skip(1).take(edges) {
        let ((cx, cy), (dx, dy), soft) = (point(rng, canvas), direction(rng), softness(rng));
        canvas.blend(colour, soft, |x, y| (x - cx) * dx + (y - cy) * dy);
    }
}

fn soft_lines(rng: &mut Rng, canvas: &mut Canvas, palette: &[Colour]) {
    slants(rng, canvas, &palette[..2]);
    let ((cx, cy), (dx, dy), soft) = (point(rng, canvas), direction(rng), softness(rng));
    let (half, colour) = (f64::from(rng.range(1, 5)) / 2.0, rng.pick(palette));
    canvas.blend(&colour, soft, |x, y| half - ((x - cx) * dx + (y - cy) * dy).abs());
}

fn gradient(rng: &mut Rng, canvas: &mut Canvas, palette: &[Colour]) {
    let (sideways, w, h) = (rng.chance(50), canvas.w, canvas.h);
    let end = if rng.chance(50) { palette[1].clone() } else { mix(&palette[0], &palette[1], 0.3) };
    canvas.paint_with(|x, y, old| {
        let (along, length) = if sideways { (x, w) } else { (y, h) };
        Some(mix(old, &end, f64::from(along) / f64::from(length)))
    });
    rectangles(rng, canvas, &palette[1..]);
}

fn speckle(rng: &mut Rng, canvas: &mut Canvas, palette: &[Colour]) {
    let share = rng.range(2, 15);
    canvas.paint_with(|_, _, _| if rng.chance(share) { Some(rng.pick(palette)) } else { None });
}

fn speckles(rng: &mut Rng, canvas: &mut Canvas, palette: &[Colour]) {
    rectangles(rng, canvas, palette);
    speckle(rng, canvas, palette);
}

fn noise(rng: &mut Rng, canvas: &mut Canvas, palette: &[Colour]) {
    let (kind, spread) = (rng.range(0, 2), rng.range(2, 60));
    canvas.paint_with(|_, _, old| {
        Some(match kind {
            0 => rng.pick(palette),
            1 => old.iter().map(|_| rng.range(0, 255) as u8).collect(),
            _ => old.iter().map(|t| (i32::from(*t) + rng.range(-spread, spread)).clamp(0, 255) as u8).collect(),
        })
    });
}

fn labels(rng: &mut Rng, canvas: &mut Canvas, palette: &[Colour]) -> Option<Vec<u16>> {
    const IDS: [u16; 6] = [1, 1, 2, 3, 65534, 65535];
    let (first, second) = (rng.pick(&IDS), rng.pick(&IDS));
    let page = Block { x0: 0, y0: 0, x1: canvas.w, y1: canvas.h };
    let mut labels = vec![0; canvas.colours.len()];
    match rng.range(0, 11) {
        0..=3 => return None,
        // Cuts through whatever the scene drew.
        4 | 5 => mark(&mut labels, canvas.w, canvas.block(rng), first),
        6 | 7 => {
            let block = canvas.block(rng);
            paint_image(rng, canvas, palette, block);
            mark(&mut labels, canvas.w, block, first);
        }
        8 | 9 => {
            let seam = rng.range(0, canvas.w);
            let right = Block { x0: seam, ..page };
            paint_image(rng, canvas, palette, right);
            mark(&mut labels, canvas.w, page, first);
            mark(&mut labels, canvas.w, right, second);
        }
        10 => mark(&mut labels, canvas.w, page, first),
        _ => {
            for label in &mut labels {
                *label = rng.pick(&[0, first, second]);
            }
        }
    }
    Some(labels)
}

fn mark(labels: &mut [u16], page_width: i32, block: Block, id: u16) {
    for (n, label) in labels.iter_mut().enumerate() {
        if block.holds(n as i32 % page_width, n as i32 / page_width) {
            *label = id;
        }
    }
}

fn paint_image(rng: &mut Rng, canvas: &mut Canvas, palette: &[Colour], block: Block) {
    let (kind, from, to) = (rng.range(0, 2), rng.pick(palette), rng.pick(palette));
    canvas.paint_with(|x, y, _| {
        if !block.holds(x, y) {
            return None;
        }
        Some(match kind {
            0 => from.clone(),
            1 => rng.pick(palette),
            _ => mix(&from, &to, f64::from(x - block.x0) / f64::from(block.x1 - block.x0)),
        })
    });
}

fn areas(rng: &mut Rng, w: i32, h: i32, set: &TrapSettings) -> Vec<TrapArea> {
    let mut all = Vec::new();
    if rng.chance(92) {
        let (x1, y1) = if rng.chance(15) { (u32::MAX, u32::MAX) } else { (w as u32, h as u32) };
        all.push(TrapArea { x0: 0, y0: 0, x1, y1, settings: Some(set.clone()) });
    }
    if rng.chance(35) {
        for _ in 0..rng.range(1, 3) {
            let (x0, y0) = (rng.range(0, w), rng.range(0, h));
            let (x1, y1) = (rng.range(x0, w + 5), rng.range(y0, h + 5));
            let settings = match rng.range(0, 9) {
                0 | 1 => None,
                2 | 3 => Some(set.clone()),
                4 => Some(TrapSettings { width: 0, black_width: 0, ..set.clone() }),
                _ => Some(settings(rng, h)),
            };
            all.push(TrapArea { x0: x0 as u32, y0: y0 as u32, x1: x1 as u32, y1: y1 as u32, settings });
        }
    }
    all
}
