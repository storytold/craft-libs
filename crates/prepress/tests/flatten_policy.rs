//! [`FlattenSettings`]: random scenes flattened under each setting print what a small ink model
//! says they print, plus the cases the scenes can't express.
//!
//! A scene is a few paints on a grid of cells. The model composites each cell by itself, one
//! value per ink, and knows nothing of regions, groups or pictures. A failure prints the seed and
//! the scene.
#![cfg(feature = "flatten")]
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::collections::BTreeMap;

use craft_pdf::write::backend::blend::{BlendMode as KBlend, Overprint as KOverprint};
use craft_pdf::write::backend::configure::PdfVersion;
use craft_pdf::write::backend::geom::PathBuilder;
use craft_pdf::write::backend::num::NormalizedF32;
use craft_pdf::write::backend::page::PageSettings;
use craft_pdf::write::backend::paint::{Stroke, StrokeDash};
use craft_pdf::write::backend::surface::Surface;
use craft_pdf::write::backend::{GroupColorSpace, SerializeSettings};
use craft_pdf::write::{Metadata, Writer};
use craft_plate_test::structure;
use craft_prepress::flatten::kurbo::{Affine, BezPath, Point, Rect, Shape};
use craft_prepress::flatten::write::{WriteError, draw};
use craft_prepress::flatten::{
    BlendMode, FillItem, FillRule, FlattenDocumentError, FlattenDocumentReport, FlattenOptions, FlattenPagesOptions, FlattenSettings,
    GradientGeometry, GroupItem, ImageItem, ImageSpace, Item, Mask, MaskKind, OverLimit, PageRegions, Paint, RegionKind, SpotOverlaps, analyze_pages,
    flatten_pages,
};
use craft_prepress::pdfx1a::flatten_x1a_pages;
use craft_prepress::{Alternate, CmsConversion, Ink, InkColor, InkId, InkSet, Options, Overprint, Process, Spot, plates, to_pdf_color};
use craft_testkit::rng::XorShift64;

pub(super) const CELL: f64 = 10.0;
/// Cells on a side of a scene, and of the place it has on the page: scenes don't touch.
const SCENE: usize = 6;
const PLACE: usize = 8;
/// Scenes on a side of the page.
const ACROSS: usize = 3;
/// Cases on a side of the page of overprinting items.
const ROW: usize = 8;
const PAINTS: usize = 5;

fn alternate(spot: usize) -> [f32; 4] {
    [[0.0, 0.2, 0.8, 0.1], [0.6, 0.1, 0.0, 0.0], [0.0, 0.8, 0.2, 0.0], [0.4, 0.0, 0.6, 0.2], [0.1, 0.5, 0.0, 0.3], [0.7, 0.0, 0.3, 0.0]][spot % 6]
}

pub(super) fn inks(spots: usize) -> InkSet {
    let mut inks = InkSet::new();
    for i in 0..spots {
        inks.add(Ink::Spot(Spot { name: format!("Spot {i}"), alternate: Alternate::Cmyk(alternate(i)), solidity: None })).unwrap();
    }
    inks
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Kind {
    Flat,
    /// A gradient between two equal colors.
    Gradient,
    /// An image of one color, with a half-transparent soft mask when `true`.
    Picture(bool),
    /// A row of cells, every second one when `true`.
    Stroke(bool),
}

#[derive(Clone, Debug)]
struct Painted {
    kind: Kind,
    /// Cells on the page: x0, y0, x1, y1.
    cells: [usize; 4],
    tints: Vec<(InkId, f32)>,
    opacity: f32,
    multiply: bool,
    overprint: bool,
}

impl Painted {
    fn random(rng: &mut XorShift64, at: (usize, usize), inks: &InkSet, most: usize) -> Self {
        let mut span = |from: usize| {
            let a = rng.below(SCENE - 1);
            (from + a, from + a + 1 + rng.below(SCENE - a))
        };
        let ((x0, x1), (y0, y1)) = (span(at.0), span(at.1));
        let kind =
            [Kind::Flat, Kind::Flat, Kind::Flat, Kind::Gradient, Kind::Picture(rng.below(2) == 0), Kind::Stroke(rng.below(2) == 0)][rng.below(6)];
        let mut tints = BTreeMap::new();
        for _ in 0..1 + rng.below(most) {
            let id = inks.iter().nth(rng.below(inks.len())).unwrap().0;
            tints.insert(id.index(), (id, (51 * (1 + rng.below(5))) as f32 / 255.0));
        }
        let mut tints: Vec<_> = tints.into_values().collect();
        let paper = rng.below(10) == 0;
        if paper {
            tints = Process::ALL.map(|p| (InkId::process(p), 0.0)).to_vec();
        }
        let opacity = [1.0, 1.0, 0.6, 0.4][rng.below(4)];
        let multiply = rng.below(4) == 0;
        let overprint = matches!(kind, Kind::Flat | Kind::Stroke(_)) && opacity == 1.0 && !multiply && !paper && rng.below(3) == 0;
        let y1 = if matches!(kind, Kind::Stroke(_)) { y0 + 1 } else { y1 };
        Self { kind, cells: [x0, y0, x1, y1], tints, opacity, multiply, overprint }
    }

    fn covers(&self, x: usize, y: usize) -> bool {
        let [x0, y0, x1, y1] = self.cells;
        (x0..x1).contains(&x) && (y0..y1).contains(&y) && (self.kind != Kind::Stroke(true) || (x - x0).is_multiple_of(2))
    }

    fn alpha(&self) -> f32 {
        self.opacity * if self.kind == Kind::Picture(true) { 128.0 / 255.0 } else { 1.0 }
    }

    fn transparent(&self) -> bool {
        self.alpha() < 1.0 || self.multiply
    }

    fn has_ink(&self) -> bool {
        self.tints.iter().any(|(_, t)| *t > 0.0)
    }

    /// The model: `cell` with this paint on it.
    fn over(&self, cell: &mut [f32]) {
        for (i, c) in cell.iter_mut().enumerate() {
            let named = self.tints.iter().find(|(id, _)| id.index() == i).map(|(_, t)| *t);
            if self.overprint && named.is_none() {
                continue;
            }
            let v = named.unwrap_or(0.0);
            let blended = if self.multiply { 1.0 - (1.0 - *c) * (1.0 - v) } else { v };
            *c += self.alpha() * (blended - *c);
        }
    }

    fn draw(&self, s: &mut Surface<'_>, inks: &InkSet, cms: &CmsConversion) {
        let [x0, y0, x1, y1] = self.cells.map(|v| v as f64 * CELL);
        let r = Rect::new(x0, y0, x1, y1);
        let color = InkColor::Tints(self.tints.clone());
        let overprint = Overprint { fill: self.overprint, stroke: self.overprint, nonzero: false };
        let fill = |paint| Item::Fill(FillItem { path: r.to_path(0.1), rule: FillRule::NonZero, paint, overprint });
        let item = match self.kind {
            Kind::Flat => fill(Paint::Solid(color)),
            Kind::Gradient => fill(Paint::Gradient {
                stops: vec![(0.0, color.clone()), (1.0, color)],
                geometry: GradientGeometry::Axial {
                    start: Point::new(x0, y0),
                    end: Point::new(x1, y0),
                    extend: [true, true],
                    transform: Affine::IDENTITY,
                },
            }),
            Kind::Picture(masked) => Item::Image(ImageItem {
                space: ImageSpace::Inks(self.tints.iter().map(|(id, _)| *id).collect()),
                size: (2, 2),
                samples: self.tints.iter().map(|(_, t)| (t * 255.0).round() as u8).collect::<Vec<_>>().repeat(4).into(),
                transform: Affine::new([r.width(), 0.0, 0.0, r.height(), x0, y0]),
                smask: masked.then(|| vec![128; 4].into()),
                overprint,
                jpeg: None,
            }),
            Kind::Stroke(dashed) => {
                let mut path = PathBuilder::new();
                path.move_to(x0 as f32, (y0 + CELL / 2.0) as f32);
                path.line_to(x1 as f32, (y0 + CELL / 2.0) as f32);
                s.push_blend_mode(if self.multiply { KBlend::Multiply } else { KBlend::Normal });
                s.push_overprint(KOverprint { fill: self.overprint, stroke: self.overprint, nonzero: true });
                s.set_fill(None);
                s.set_stroke(Some(Stroke {
                    paint: to_pdf_color(&color, inks, cms).unwrap().into(),
                    width: CELL as f32,
                    opacity: NormalizedF32::new(self.opacity).unwrap(),
                    dash: dashed.then(|| StrokeDash { array: vec![CELL as f32], offset: 0.0 }),
                    ..Stroke::default()
                }));
                s.draw_path(&path.finish().unwrap());
                s.set_stroke(None);
                s.pop();
                s.pop();
                return;
            }
        };
        let item = if self.opacity < 1.0 || self.multiply { group(self.opacity, self.multiply, vec![item]) } else { item };
        draw(s, inks, &[item], cms, PdfVersion::Pdf17).unwrap();
    }
}

fn group(opacity: f32, multiply: bool, children: Vec<Item>) -> Item {
    Item::Group(GroupItem {
        opacity,
        blend: if multiply { BlendMode::Multiply } else { BlendMode::Normal },
        isolated: false,
        knockout: false,
        clip: None,
        clip_rule: FillRule::NonZero,
        mask: None,
        actual_text: None,
        children,
    })
}

/// A page per list of paints.
fn pdf(size: f32, inks: &InkSet, pages: &[Vec<Painted>]) -> Vec<u8> {
    let cms = CmsConversion::fogra39();
    document(size, pages, |s, paints| paints.iter().for_each(|p| p.draw(s, inks, &cms)))
}

/// A page per element of `pages`, drawn by `draw`.
fn document<P>(size: f32, pages: &[P], draw: impl Fn(&mut Surface<'_>, &P)) -> Vec<u8> {
    let settings = SerializeSettings { no_device_cs: false, group_color_space: GroupColorSpace::Cmyk, ..SerializeSettings::default() };
    let mut writer = Writer::new(settings, Metadata::default());
    for content in pages {
        let mut page = writer.document_mut().start_page_with(PageSettings::from_wh(size, size).unwrap());
        let mut s = page.surface();
        draw(&mut s, content);
        s.finish();
        page.finish();
    }
    writer.finish().unwrap()
}

/// `cell` with its spot inks as process color.
fn converted(cell: &[f32]) -> Vec<f32> {
    let mut out = vec![0.0; cell.len()];
    for (i, o) in out.iter_mut().enumerate().take(4) {
        let spots = cell[4..].iter().enumerate().map(|(s, t)| 1.0 - alternate(s)[i] * t);
        *o = 1.0 - (1.0 - cell[i]) * spots.product::<f32>();
    }
    out
}

fn settings() -> FlattenSettings {
    FlattenSettings { cut: FlattenOptions { raster_dpi: 72.0, ..FlattenOptions::default() }, ..FlattenSettings::default() }
}

/// No transparency is left on any page.
fn assert_opaque(pdf: &[u8]) {
    let left = structure::transparency(&structure::summarize(pdf).unwrap());
    assert!(left.is_empty(), "transparency left: {left:?}");
}

/// Flattens a page of random scenes and checks each cell against the model. A cell's spot inks
/// may only convert where the settings say so, and must where a transparent paint is on top.
fn check(seed: u64, settings: FlattenSettings, version: PdfVersion, spots: usize, most: usize) {
    let inks = inks(spots);
    let mut rng = XorShift64::new(seed).unwrap();
    let scenes: Vec<Vec<Painted>> = (0..ACROSS * ACROSS)
        .map(|i| {
            let at = ((i % ACROSS) * PLACE + 1, (i / ACROSS) * PLACE + 1);
            (0..PAINTS).map(|_| Painted::random(&mut rng, at, &inks, most)).collect()
        })
        .collect();
    let side = ACROSS * PLACE;
    let source = pdf((side as f64 * CELL) as f32, &inks, &[scenes.concat()]);
    let opts = FlattenPagesOptions { settings: settings.clone(), version, ..FlattenPagesOptions::default() };
    let (flat, report) = flatten_pages(&source, &opts, &mut |_, _| {}).unwrap_or_else(|e| panic!("seed {seed}: {e}\n{scenes:#?}"));
    assert_opaque(&flat);
    let analyzed = analyze_pages(&source, &opts, &mut |_, _| {}).unwrap();
    assert_eq!(analyzed.regions, report.regions, "seed {seed}: the analysis lists other regions");
    let regions = &report.regions[0].1.regions;
    let limit = settings.over_limit == OverLimit::ToProcess;
    let overlaps = settings.spot_overlaps == SpotOverlaps::ToProcess;
    let max = craft_prepress::flatten::write::max_colorants(version);

    let films = plates(&flat, 0, 36.0, &Options::default()).unwrap();
    let mut mixed = 0;
    for (scene, x, y) in scenes.iter().flat_map(|s| (0..side * side).map(move |i| (s, i % side, i / side))) {
        let paints: Vec<&Painted> = scene.iter().filter(|p| p.covers(x, y)).collect();
        let Some(top) = paints.last() else { continue };
        let center = Point::new((x as f64 + 0.5) * CELL, (y as f64 + 0.5) * CELL);
        let read: Vec<f32> = inks
            .iter()
            .map(|(_, ink)| films.inks.lookup(ink.name()).and_then(|id| films.tint(id, center.x as u32 / 2, center.y as u32 / 2)).unwrap_or(0))
            .map(f32::from)
            .collect();
        let prints = |cell: &[f32]| read.iter().zip(cell).all(|(got, want)| (got - want * 255.0).abs() <= 4.0);

        // The cell in spot inks, and as it is when the paints up to one of those from the last
        // transparent one on were converted and the others painted over them. What the report
        // lists may print another amount.
        let mut plain = vec![0.0; inks.len()];
        let last = paints.iter().rposition(|p| p.transparent());
        let mut alternatives: Vec<Vec<f32>> = Vec::new();
        for (i, p) in paints.iter().enumerate() {
            let on_top = last.is_none_or(|l| i >= l);
            // Over converted ink it leaves what a spot it names became, or replaces it along with a
            // process ink.
            let spot_under = plain[4..].iter().any(|t| *t > 0.0);
            let wrong = |(id, t): &(InkId, f32)| if id.index() < 4 { *t < 1.0 } else { plain[id.index()] > 0.0 };
            if p.overprint && spot_under && p.tints.iter().any(wrong) {
                alternatives.clear();
            }
            p.over(&mut plain);
            alternatives.iter_mut().for_each(|c| p.over(c));
            if on_top {
                alternatives.push(converted(&plain));
            }
        }
        let hidden = paints.iter().rposition(|p| !p.transparent() && !p.overprint).unwrap_or(0);
        let shown = &paints[hidden..];
        let with_ink = shown.iter().filter(|p| p.has_ink()).count();
        let has_spot = plain[4..].iter().any(|t| *t > 1.0 / 255.0);
        let named = plain.iter().filter(|t| **t > 1.0 / 255.0).count();
        let could: std::collections::BTreeSet<usize> = shown.iter().flat_map(|p| &p.tints).map(|(id, _)| id.index()).collect();
        let picture = |r: &&craft_prepress::flatten::FlatRegion| matches!(r.kind, RegionKind::Raster(_)) && r.rect.contains(center);

        let must = top.transparent() && has_spot && ((overlaps && with_ink > 1) || (limit && named > max));
        let may = must || (overlaps && with_ink > 1) || (limit && could.len() > max) || regions.iter().filter(picture).any(|r| r.to_process);
        let listed = report.regions[0].1.overprints.iter().any(|o| o.rect.contains(center));
        // What an opaque paint hides under itself is no excuse.
        let listed = listed && shown.iter().any(|p| p.overprint);
        let ok = listed || (!must && prints(&plain)) || (may && alternatives.iter().any(|c| prints(c)));
        assert!(
            ok,
            "seed {seed}, cell ({x}, {y}), must convert {must}, may convert {may}: {read:?}\nin spots {:?}\nconverted {:?}\npaints {paints:#?}",
            plain.iter().map(|v| v * 255.0).collect::<Vec<_>>(),
            alternatives.iter().map(|c| c.iter().map(|v| v * 255.0).collect::<Vec<_>>()).collect::<Vec<_>>(),
        );
        mixed += usize::from(must);

        let reaches = |of: fn(&Kind) -> bool| shown.iter().any(|p| of(&p.kind));
        let gradient = reaches(|k| *k == Kind::Gradient);
        if top.transparent() && (gradient || reaches(|k| matches!(k, Kind::Picture(_)))) {
            let found = regions.iter().filter(picture).any(|r| matches!(&r.kind, RegionKind::Raster(p) if p.reach.gradient || !gradient));
            assert!(found, "seed {seed}, cell ({x}, {y}): no picture with its reason is listed\n{paints:#?}");
        }
    }
    let converts = report.regions[0].1.spots.regions;
    assert_eq!(converts, regions.iter().filter(|r| r.to_process).count(), "seed {seed}");
    assert!(!(overlaps || limit) || mixed > 0, "seed {seed}: no cell had to convert");
}

#[test]
fn random_scenes_print_as_the_model_says() {
    check(0x5EED_0001, settings(), PdfVersion::Pdf17, 2, 3);
}

#[test]
fn random_scenes_with_strokes_kept_and_gradients_at_their_own_resolution() {
    check(0x5EED_0002, FlattenSettings { keep_strokes: true, gradient_dpi: Some(36.0), ..settings() }, PdfVersion::Pdf17, 2, 3);
}

#[test]
fn random_scenes_with_pictures_that_fill_their_rectangles() {
    let unclipped = FlattenSettings { clip_regions: false, keep_strokes: true, ..settings() };
    check(0x5EED_0003, FlattenSettings { gradient_dpi: Some(36.0), ..unclipped.clone() }, PdfVersion::Pdf17, 2, 3);
    check(0x5EED_0004, unclipped, PdfVersion::Pdf17, 2, 3);
}

#[test]
fn random_scenes_with_spot_overlaps_in_process_color() {
    check(0x5EED_0005, FlattenSettings { spot_overlaps: SpotOverlaps::ToProcess, ..settings() }, PdfVersion::Pdf17, 2, 3);
}

#[test]
fn random_scenes_with_more_inks_than_pdf_1_4_takes() {
    for seed in [0x5EED_0006, 0x7006, 0x700D] {
        check(seed, FlattenSettings { over_limit: OverLimit::ToProcess, ..settings() }, PdfVersion::Pdf14, 6, 14);
    }
}

#[test]
fn random_scenes_with_converted_overlaps_under_pictures_that_fill_their_rectangles() {
    let both = FlattenSettings { over_limit: OverLimit::ToProcess, spot_overlaps: SpotOverlaps::ToProcess, ..settings() };
    for seed in [0x700B, 0x700F] {
        let settings = FlattenSettings { clip_regions: false, keep_strokes: true, gradient_dpi: Some(36.0), ..both.clone() };
        check(seed, settings, PdfVersion::Pdf14, 6, 14);
    }
}

#[test]
fn random_scenes_with_every_group_a_picture() {
    let cut = FlattenOptions { max_regions: 0, ..settings().cut };
    check(0x5EED_0007, FlattenSettings { cut, clip_regions: false, ..settings() }, PdfVersion::Pdf17, 2, 3);
}

fn paint(kind: Kind, cells: [usize; 4], tints: &[(usize, f32)], opacity: f32, inks: &InkSet) -> Painted {
    let tints = tints.iter().map(|(i, t)| (inks.iter().nth(*i).unwrap().0, *t)).collect();
    Painted { kind, cells, tints, opacity, multiply: false, overprint: false }
}

fn flattened(source: &[u8], settings: FlattenSettings) -> (Vec<u8>, FlattenDocumentReport) {
    flatten_pages(source, &FlattenPagesOptions { settings, ..FlattenPagesOptions::default() }, &mut |_, _| {}).unwrap()
}

/// How often page `page` uses operator `name`.
fn operators(pdf: &[u8], page: usize, name: &[u8]) -> usize {
    let pdf = craft_pdf::open_slice(pdf, None).unwrap();
    let mut ops = pdf.pages().get(page).unwrap().operations();
    let mut n = 0;
    while let Some(op) = ops.next() {
        n += usize::from(&**op.operator == name);
    }
    n
}

#[test]
fn only_strokes_no_region_cuts_stay_strokes() {
    let inks = inks(0);
    let source = pdf(
        200.0,
        &inks,
        &[vec![
            paint(Kind::Stroke(false), [1, 1, 8, 2], &[(3, 1.0)], 1.0, &inks),
            paint(Kind::Flat, [4, 1, 6, 4], &[(0, 1.0)], 0.5, &inks),
            paint(Kind::Stroke(true), [1, 8, 8, 9], &[(3, 1.0)], 1.0, &inks),
        ]],
    );
    let kept = flattened(&source, FlattenSettings { keep_strokes: true, ..settings() }).0;
    assert_eq!((operators(&kept, 0, b"S"), operators(&kept, 0, b"d")), (1, 1), "the dashed stroke, away from the transparency");
    assert_eq!(operators(&flattened(&source, settings()).0, 0, b"S"), 0);
}

/// Two crossing half-transparent bars, one a gradient and one an image, over a flat paint.
fn crossing(inks: &InkSet) -> Vec<Painted> {
    vec![
        paint(Kind::Flat, [1, 1, 9, 9], &[(2, 1.0)], 1.0, inks),
        paint(Kind::Gradient, [1, 1, 9, 4], &[(0, 1.0)], 0.5, inks),
        paint(Kind::Picture(false), [2, 6, 9, 9], &[(1, 1.0)], 0.5, inks),
    ]
}

fn pictures(page: &PageRegions) -> Vec<(bool, f32, bool)> {
    page.regions
        .iter()
        .filter_map(|r| match &r.kind {
            RegionKind::Raster(p) => Some((p.reach.gradient, p.ppi, p.lowered())),
            _ => None,
        })
        .collect()
}

#[test]
fn pages_come_in_list_order_with_their_own_settings() {
    let inks = inks(0);
    let source = pdf(100.0, &inks, &[crossing(&inks), vec![paint(Kind::Flat, [1, 1, 9, 9], &[(3, 1.0)], 1.0, &inks)], crossing(&inks)]);
    let own = FlattenSettings { gradient_dpi: Some(36.0), ..settings() };
    let opts = FlattenPagesOptions {
        settings: settings(),
        per_page: BTreeMap::from([(2, own)]),
        pages: Some(vec![2, 0, 1, 2]),
        ..FlattenPagesOptions::default()
    };
    let (out, report) = flatten_pages(&source, &opts, &mut |_, _| {}).unwrap();
    assert_eq!(report.regions.iter().map(|(p, _)| *p).collect::<Vec<_>>(), [2, 0, 1, 2]);
    let black = |page| plates(&out, page, 36.0, &Options::default()).unwrap().tint(InkId::process(Process::Black), 25, 25).unwrap_or(0);
    assert_eq!((black(0), black(1), black(2), black(3)), (0, 0, 255, 0), "the third page out is the source's second");
    let ppi = |i: usize| pictures(&report.regions[i].1);
    for page in [0, 3] {
        assert!(ppi(page).iter().all(|(gradient, ppi, _)| (*ppi < 72.0) == *gradient), "{:?}", ppi(page));
        assert_eq!(ppi(page).len(), 2);
    }
    assert!(ppi(1).iter().all(|(_, ppi, _)| *ppi == 72.0), "{:?}", ppi(1));
    assert!(report.regions[2].1.regions.is_empty());

    for bad in [vec![], vec![0, 3]] {
        let opts = FlattenPagesOptions { pages: Some(bad), ..opts.clone() };
        assert!(matches!(flatten_pages(&source, &opts, &mut |_, _| {}), Err(FlattenDocumentError::PageRange { .. })));
        assert!(matches!(analyze_pages(&source, &opts, &mut |_, _| {}), Err(FlattenDocumentError::PageRange { .. })));
    }
}

#[test]
fn art_a_soft_mask_fades_gets_the_gradient_resolution() {
    let inks = inks(0);
    let black = |t: f32| InkColor::Tints(vec![(InkId::process(Process::Black), t)]);
    let square = Rect::new(20.0, 20.0, 80.0, 80.0);
    let fill = |r: Rect, paint| Item::Fill(FillItem { path: r.to_path(0.1), rule: FillRule::NonZero, paint, overprint: Overprint::default() });
    let flat = || fill(square, Paint::Solid(black(1.0)));
    let fade = |r: Rect| {
        let geometry =
            GradientGeometry::Axial { start: Point::new(r.x0, r.y0), end: Point::new(r.x1, r.y0), extend: [true, true], transform: Affine::IDENTITY };
        fill(r, Paint::Gradient { stops: vec![(0.0, black(0.0)), (1.0, black(1.0))], geometry })
    };
    let picture = |r: Rect, smask: Option<[u8; 4]>| {
        Item::Image(ImageItem {
            space: ImageSpace::Gray,
            size: (2, 2),
            samples: vec![90; 4].into(),
            transform: Affine::new([r.width(), 0.0, 0.0, r.height(), r.x0, r.y0]),
            smask: smask.map(|a| a.to_vec().into()),
            overprint: Overprint::default(),
            jpeg: None,
        })
    };
    let masked = |kind, mask: Vec<Item>, transfer: Option<Vec<u8>>, child: Item| {
        let Item::Group(content) = group(1.0, false, mask) else { panic!("not a group") };
        let mask = Mask { kind, group: GroupItem { isolated: true, ..content }, backdrop: None, transfer: transfer.map(Into::into) };
        let Item::Group(outer) = group(1.0, false, vec![child]) else { panic!("not a group") };
        Item::Group(GroupItem { mask: Some(Box::new(mask)), ..outer })
    };
    let half = Rect::new(20.0, 20.0, 50.0, 80.0);
    use MaskKind::{Alpha, Luminosity};
    // The page, and the resolutions of its pictures in ascending order.
    let cases: Vec<(&str, Vec<Item>, Vec<f32>)> = vec![
        ("an image that fades", vec![picture(square, Some([0, 90, 180, 255]))], vec![36.0]),
        ("an image at one opacity", vec![picture(square, Some([128; 4]))], vec![72.0]),
        ("an image cut out", vec![picture(square, Some([0, 255, 255, 0]))], vec![72.0]),
        ("an image in a group at one opacity", vec![group(0.5, false, vec![picture(square, None)])], vec![72.0]),
        ("a mask with a gradient", vec![masked(Luminosity, vec![fade(square)], None, flat())], vec![36.0]),
        ("a mask with a gradient, all one value", vec![masked(Luminosity, vec![fade(square)], Some(vec![99; 256]), flat())], vec![72.0]),
        (
            "a mask with a gradient, all on or off",
            vec![masked(Luminosity, vec![fade(square)], Some([[0; 128], [255; 128]].concat()), flat())],
            vec![72.0],
        ),
        ("a mask with a flat shape", vec![masked(Luminosity, vec![fill(half, Paint::Solid(black(0.2)))], None, flat())], vec![72.0]),
        ("the shape of a gradient", vec![masked(Alpha, vec![fade(half)], None, flat())], vec![72.0]),
        ("the shape of an image that fades", vec![masked(Alpha, vec![picture(square, Some([0, 90, 180, 255]))], None, flat())], vec![36.0]),
        ("a mask in a mask", vec![masked(Alpha, vec![masked(Luminosity, vec![fade(square)], None, flat())], None, flat())], vec![36.0]),
        (
            "a shadow beside an image",
            vec![picture(half, Some([0, 90, 180, 255])), group(0.5, false, vec![picture(Rect::new(50.0, 20.0, 80.0, 80.0), None)])],
            vec![36.0, 72.0],
        ),
        (
            "a shadow that an opaque shape hides",
            vec![picture(square, Some([0, 90, 180, 255])), flat(), group(0.5, false, vec![picture(square, None)])],
            vec![72.0],
        ),
    ];
    let cms = CmsConversion::fogra39();
    let pages: Vec<Vec<Item>> = cases.iter().map(|(_, items, _)| items.clone()).collect();
    let source = document(100.0, &pages, |s, items| draw(s, &inks, items, &cms, PdfVersion::Pdf17).unwrap());
    let (_, report) = flattened(&source, FlattenSettings { gradient_dpi: Some(36.0), ..settings() });
    let (_, plain) = flattened(&source, settings());
    let unclipped = FlattenSettings { clip_regions: false, gradient_dpi: Some(36.0), ..settings() };
    let hidden = cases.iter().position(|c| c.0 == "a shadow that an opaque shape hides").unwrap();
    let found = pictures(&flattened(&source, unclipped).1.regions[hidden].1);
    assert!(matches!(found[..], [(_, 72.0, _)]), "a picture that fills its rectangle doesn't show it either: {found:?}");
    for (i, (name, _, want)) in cases.iter().enumerate() {
        let mut found: Vec<f32> = pictures(&report.regions[i].1).into_iter().map(|p| p.1).collect();
        found.sort_by(f32::total_cmp);
        assert_eq!(found, *want, "{name}");
        assert!(pictures(&plain.regions[i].1).iter().all(|p| p.1 == 72.0), "{name}: without a gradient resolution");
    }
}

/// A group that becomes a picture whole, because it has too many regions, goes by what shows of it.
#[test]
fn a_whole_group_counts_only_art_that_shows() {
    let inks = inks(1);
    let all = || square(10.0, 10.0, 90.0, 90.0);
    let veil = || group(0.5, false, vec![fill(square(20.0, 20.0, 40.0, 40.0), solid(&inks, 1, 1.0), false)]);
    let pages = [
        vec![fill(all(), gradient(&inks, 0), false), fill(all(), solid(&inks, 3, 1.0), false), veil()],
        vec![fill(all(), gradient(&inks, 0), false), veil()],
        // The spot is under the black everywhere.
        vec![fill(all(), solid(&inks, 4, 1.0), false), fill(all(), solid(&inks, 3, 1.0), false), veil()],
    ];
    let cut = FlattenOptions { max_regions: 0, ..settings().cut };
    let (_, report) = flattened(&drawn(&inks, &pages), FlattenSettings { cut, gradient_dpi: Some(36.0), ..overlaps_to_process() });
    let ppi = |page: usize| pictures(&report.regions[page].1).iter().map(|p| p.1).collect::<Vec<_>>();
    assert_eq!([ppi(0), ppi(1)], [vec![72.0], vec![36.0]]);
    assert_eq!(report.regions[2].1.spots.regions, 0, "no spot shows");
}

/// Only pictures of gradients have a usable resolution: they fill their rectangles all the same.
#[test]
fn a_picture_fills_its_rectangle_with_the_gradient_resolution_alone() {
    let inks = inks(0);
    let items =
        vec![fill(square(5.0, 5.0, 95.0, 95.0), solid(&inks, 1, 1.0), false), group(0.5, false, vec![fill(corner(), gradient(&inks, 0), false)])];
    let source = drawn(&inks, &[items]);
    let run = |raster_dpi, gradient_dpi| {
        let cut = FlattenOptions { raster_dpi, ..FlattenOptions::default() };
        let (out, report) =
            flattened(&source, FlattenSettings { cut, gradient_dpi: Some(gradient_dpi), clip_regions: false, ..FlattenSettings::default() });
        let clipped: Vec<bool> =
            report.regions[0].1.regions.iter().filter_map(|r| if let RegionKind::Raster(p) = &r.kind { Some(p.clipped) } else { None }).collect();
        (values(&out, 0, &inks, [(30, 40), (60, 40)]), clipped)
    };
    assert_eq!(run(0.0, 72.0), run(72.0, 72.0));
    assert_eq!(run(0.0, 72.0).1, [false]);
}

/// Between its stops a gradient that converts has the process color of the spots there. Nine spots
/// of cyan make that far from a straight line.
#[test]
fn a_converted_gradient_is_right_between_its_stops() {
    let mut inks = InkSet::new();
    let spots: Vec<InkId> = (0..9)
        .map(|i| inks.add(Ink::Spot(Spot { name: format!("Cyan {i}"), alternate: Alternate::Cmyk([1.0, 0.0, 0.0, 0.0]), solidity: None })).unwrap())
        .collect();
    let color = |t: f32| InkColor::Tints(spots.iter().map(|id| (*id, t)).collect());
    let geometry =
        GradientGeometry::Axial { start: Point::new(10.0, 0.0), end: Point::new(90.0, 0.0), extend: [true, true], transform: Affine::IDENTITY };
    let shade = |stops| fill(square(10.0, 10.0, 90.0, 90.0), Paint::Gradient { stops, geometry: geometry.clone() }, false);
    let pages = [
        vec![shade(vec![(0.0, color(0.0)), (1.0, color(0.9))])],
        vec![shade(vec![(0.0, color(0.8)), (0.5, color(0.0)), (0.5, color(0.7)), (1.0, color(0.1))])],
    ];
    let source = drawn(&inks, &pages);
    let plain = flattened(&source, settings()).0;
    let (out, _) = listed(&source, limited(), PdfVersion::Pdf14);
    let points = [14, 18, 24, 32, 40, 46, 54, 60, 68, 76, 84, 88].map(|x| (x, 50));
    let mut worst = 0.0_f32;
    for page in 0..pages.len() {
        for (spots, got) in values(&plain, page, &inks, points).iter().zip(values(&out, page, &inks, points)) {
            let paper: f32 = spots[4..].iter().map(|v| 1.0 - f32::from(*v) / 255.0).product();
            worst = worst.max((f32::from(got[0]) - (1.0 - paper) * 255.0).abs());
            assert!(got[1..].iter().all(|v| *v == 0), "{got:?}");
        }
    }
    // A step of 8 bits in each of the nine spots alone can make about this much.
    assert!(worst <= 8.0, "off by {worst} of 255");
}

/// The same in a picture whose items name more spots than are separated, which is painted in
/// process color: for a gradient that is painted, and for one in a soft mask.
#[test]
fn a_gradient_in_a_picture_painted_in_process_color_is_right_between_its_stops() {
    let mut inks = InkSet::new();
    let spots: Vec<InkId> = (0..36)
        .map(|i| inks.add(Ink::Spot(Spot { name: format!("Cyan {i}"), alternate: Alternate::Cmyk([1.0, 0.0, 0.0, 0.0]), solidity: None })).unwrap())
        .collect();
    let all = || square(10.0, 10.0, 90.0, 90.0);
    let color = |t: f32| InkColor::Tints(spots.iter().take(9).map(|id| (*id, t)).collect());
    let geometry =
        GradientGeometry::Axial { start: Point::new(10.0, 0.0), end: Point::new(90.0, 0.0), extend: [true, true], transform: Affine::IDENTITY };
    // A gradient of nine spots, with all the spots under it on the second page. The first page's
    // picture is separated and converts pixel by pixel. The magenta over it makes it a picture and
    // overprints, so it leaves the cyan as it is.
    let shade = || fill(all(), Paint::Gradient { stops: vec![(0.0, color(0.0)), (1.0, color(0.9))], geometry: geometry.clone() }, false);
    let pages = [(0, false), (36, false), (0, true), (36, true)].map(|(under, in_mask)| {
        // They overprint, so the picture's items keep all of them.
        let mut items: Vec<Item> = (0..under).map(|i| fill(all(), solid(&inks, 4 + i, 1.0), true)).collect();
        if in_mask {
            // The magenta gradient hides the spots, but they stay among the picture's items. The
            // mask fades the black over it.
            items.push(fill(all(), gradient(&inks, 1), false));
            items.push(masked(MaskKind::Luminosity, vec![shade()], fill(all(), solid(&inks, 3, 1.0), false)));
        } else {
            items.push(shade());
            items.push(group(0.5, false, vec![fill(all(), solid(&inks, 1, 1.0), true)]));
        }
        items
    });
    let (out, _) = listed(&drawn(&inks, &pages), limited(), PdfVersion::Pdf14);
    for x in [14, 18, 24, 32, 46, 68] {
        let [[separated], [painted]] = [0, 1].map(|page| values(&out, page, &inks, [(x, 50)]));
        assert!(separated[0].abs_diff(painted[0]) <= 3, "at {x}: {painted:?}, expected {separated:?}");
        assert!(separated[0] > 20 && separated[4..].iter().all(|v| *v == 0), "at {x}: {separated:?}");
        let [[separated], [painted]] = [2, 3].map(|page| values(&out, page, &inks, [(x, 50)]));
        assert!(separated[3].abs_diff(painted[3]) <= 3, "in a mask at {x}: {painted:?}, expected {separated:?}");
        assert!((20..250).contains(&separated[3]), "in a mask at {x}: {separated:?}");
    }
}

#[test]
fn a_region_past_the_pixel_limit_reports_the_resolution_it_gets() {
    let inks = inks(0);
    let source = pdf(4000.0, &inks, &[vec![paint(Kind::Gradient, [0, 0, 400, 400], &[(0, 1.0)], 0.5, &inks)]]);
    let cut = FlattenOptions { raster_dpi: 2400.0, ..FlattenOptions::default() };
    let opts = FlattenPagesOptions { settings: FlattenSettings { cut, ..FlattenSettings::default() }, ..FlattenPagesOptions::default() };
    let report = analyze_pages(&source, &opts, &mut |_, _| {}).unwrap();
    let found = pictures(&report.regions[0].1);
    assert!(matches!(found[..], [(true, ppi, true)] if ppi > 36.0 && ppi < 2400.0), "{found:?}");
}

#[test]
fn a_picture_with_more_spot_inks_than_are_separated_can_become_process_color() {
    let inks = inks(36);
    let half = |from: usize| (from..from + 18).map(|i| (4 + i, 0.2)).collect::<Vec<_>>();
    let source = pdf(
        100.0,
        &inks,
        &[vec![paint(Kind::Gradient, [1, 1, 9, 9], &half(0), 1.0, &inks), paint(Kind::Gradient, [1, 1, 9, 9], &half(18), 0.5, &inks)]],
    );
    let run = |settings| flatten_pages(&source, &FlattenPagesOptions { settings, ..FlattenPagesOptions::default() }, &mut |_, _| {});
    let failed = run(settings());
    assert!(matches!(&failed, Err(FlattenDocumentError::Write { source: WriteError::SpotInks { .. }, .. })), "{failed:?}");
    for settings in
        [FlattenSettings { spot_overlaps: SpotOverlaps::ToProcess, ..settings() }, FlattenSettings { over_limit: OverLimit::ToProcess, ..settings() }]
    {
        let (out, report) = run(settings).unwrap();
        assert_eq!(report.regions[0].1.spots.names.len(), 36);
        let films = plates(&out, 0, 36.0, &Options::default()).unwrap();
        assert_eq!(films.inks.spots().count(), 0);
        assert!(films.tint(InkId::process(Process::Magenta), 25, 25).unwrap_or(0) > 0, "the ink is kept as process color");
    }
}

fn fill(path: BezPath, paint: Paint, overprint: bool) -> Item {
    Item::Fill(FillItem { path, rule: FillRule::NonZero, paint, overprint: Overprint { fill: overprint, stroke: overprint, nonzero: false } })
}

fn solid(inks: &InkSet, ink: usize, tint: f32) -> Paint {
    Paint::Solid(InkColor::Tints(vec![(inks.iter().nth(ink).unwrap().0, tint)]))
}

/// From 100% to 50% of one ink across the page.
fn gradient(inks: &InkSet, ink: usize) -> Paint {
    let color = |t: f32| InkColor::Tints(vec![(inks.iter().nth(ink).unwrap().0, t)]);
    let geometry =
        GradientGeometry::Axial { start: Point::new(10.0, 0.0), end: Point::new(90.0, 0.0), extend: [true, true], transform: Affine::IDENTITY };
    Paint::Gradient { stops: vec![(0.0, color(1.0)), (1.0, color(0.5))], geometry }
}

fn square(x0: f64, y0: f64, x1: f64, y1: f64) -> BezPath {
    Rect::new(x0, y0, x1, y1).to_path(0.1)
}

/// An L whose rectangle also holds what is beside it.
fn corner() -> BezPath {
    let mut l = BezPath::new();
    l.move_to((20.0, 20.0));
    [(40.0, 20.0), (40.0, 60.0), (80.0, 60.0), (80.0, 80.0), (20.0, 80.0)].iter().for_each(|p| l.line_to(*p));
    l.close_path();
    l
}

/// Pages of 100 points.
fn drawn(inks: &InkSet, pages: &[Vec<Item>]) -> Vec<u8> {
    let cms = CmsConversion::fogra39();
    document(100.0, pages, |s, items| draw(s, inks, items, &cms, PdfVersion::Pdf17).unwrap())
}

/// The value of each ink of `inks` at points of a page.
fn values<const N: usize>(pdf: &[u8], page: usize, inks: &InkSet, points: [(u32, u32); N]) -> [Vec<u8>; N] {
    let films = plates(pdf, page, 36.0, &Options::default()).unwrap();
    points.map(|(x, y)| inks.iter().map(|(_, ink)| films.inks.lookup(ink.name()).and_then(|id| films.tint(id, x / 2, y / 2)).unwrap_or(0)).collect())
}

fn overlaps_to_process() -> FlattenSettings {
    FlattenSettings { spot_overlaps: SpotOverlaps::ToProcess, ..settings() }
}

#[test]
fn a_spot_that_hides_the_art_under_it_in_its_group_is_no_overlap() {
    let inks = inks(2);
    let halves = |top| {
        vec![fill(square(10.0, 10.0, 60.0, 90.0), solid(&inks, 4, 1.0), false), fill(square(40.0, 10.0, 90.0, 90.0), solid(&inks, top, 1.0), false)]
    };
    let with = |children, opacity, isolated, knockout| {
        let Item::Group(g) = group(opacity, false, children) else { panic!("not a group") };
        Item::Group(GroupItem { isolated, knockout, ..g })
    };
    let faint_top = vec![halves(4).remove(0), group(0.5, false, vec![halves(5).remove(1)])];
    let pages = [
        vec![with(halves(4), 0.5, true, false)],
        vec![with(halves(5), 0.5, true, false)],
        vec![with(halves(5), 0.5, false, false)],
        vec![with(halves(5), 0.5, true, true)],
        vec![with(faint_top, 1.0, true, true)],
        // The group on top shows nothing.
        vec![halves(5).remove(1), group(0.0, false, vec![halves(4).remove(0)])],
    ];
    let source = drawn(&inks, &pages);
    let (out, report) = flattened(&source, overlaps_to_process());
    for (page, (_, found)) in report.regions.iter().enumerate() {
        // Where both paint, and where only the top one does.
        let [both, top] = values(&out, page, &inks, [(50, 50), (80, 50)]);
        assert_eq!(both, top, "page {page}");
        assert_eq!(found.spots.regions, 0, "page {page}");
    }
}

/// Spot 4 under an isolated group that holds `top`, overprinting.
fn under_isolated(inks: &InkSet, top: Paint, opacity: f32) -> Vec<Item> {
    let Item::Group(g) = group(opacity, false, vec![fill(square(40.0, 10.0, 90.0, 90.0), top, true)]) else { panic!("not a group") };
    vec![fill(square(10.0, 10.0, 60.0, 90.0), solid(inks, 4, 1.0), false), Item::Group(GroupItem { isolated: true, ..g })]
}

#[test]
fn a_region_under_an_isolated_group_of_overprinting_art_is_no_overlap() {
    let inks = inks(2);
    let source = drawn(&inks, &[under_isolated(&inks, solid(&inks, 5, 1.0), 1.0), under_isolated(&inks, solid(&inks, 5, 1.0), 0.5)]);
    let (out, report) = flattened(&source, overlaps_to_process());
    let [both, top] = values(&out, 0, &inks, [(50, 50), (80, 50)]);
    assert_eq!(both, top);
    assert_eq!(both[5], 255, "the spot that shows alone stays a spot");
    let converted: Vec<usize> = report.regions.iter().map(|(_, r)| r.spots.regions).collect();
    assert_eq!(converted, [0, 1], "what is under the group shows only through a faint one");
}

/// Regions that become a picture, and a region fill that a picture beside it covers.
#[test]
fn a_picture_shows_the_art_under_an_isolated_group_of_overprinting_art() {
    let inks = inks(2);
    let Item::Group(g) = group(1.0, false, vec![fill(square(45.0, 25.0, 75.0, 55.0), solid(&inks, 5, 1.0), true)]) else { panic!("not a group") };
    let beside = vec![
        fill(square(45.0, 25.0, 75.0, 55.0), solid(&inks, 4, 1.0), false),
        Item::Group(GroupItem { isolated: true, ..g }),
        group(0.5, false, vec![fill(corner(), gradient(&inks, 0), false)]),
    ];
    let source = drawn(&inks, &[under_isolated(&inks, gradient(&inks, 5), 1.0), beside]);
    for (page, clip_regions, at) in [(0, true, (50, 50)), (0, false, (50, 50)), (1, false, (60, 40))] {
        let (out, _) = flattened(&source, FlattenSettings { clip_regions, ..limited() });
        let [live, flat] = [&source, &out].map(|pdf| values(pdf, page, &inks, [at])[0][4]);
        assert_eq!((live, flat), (255, 255), "page {page}, clipped: {clip_regions}");
        let (_, report) = flattened(&source, FlattenSettings { clip_regions, ..overlaps_to_process() });
        let converted = report.regions[page].1.regions.iter().any(|r| r.to_process && matches!(r.kind, RegionKind::Raster(_)));
        assert!(converted, "page {page}, clipped: {clip_regions}: the picture shows an overlap");
    }
}

/// An image of spot 5 over all of [`square`]`(10, 10, 90, 90)`, that doesn't overprint.
fn picture(inks: &InkSet) -> ImageItem {
    let spot = ImageSpace::Inks(vec![inks.iter().nth(5).unwrap().0]);
    let Item::Image(im) = image(spot, &[255], (10.0, 10.0), (80.0, 80.0)) else { panic!("not an image") };
    ImageItem { overprint: Overprint::default(), ..im }
}

/// A group of `children` that is a knockout group, isolated, or both.
fn special(knockout: bool, isolated: bool, children: Vec<Item>) -> Item {
    let Item::Group(g) = group(1.0, false, children) else { panic!("not a group") };
    Item::Group(GroupItem { knockout, isolated, ..g })
}

/// Every kind of element over other art in a group, with and without a group around it: what the
/// limit leaves out of a picture is no ink that prints.
#[test]
fn a_picture_under_the_ink_limit_loses_no_ink_that_shows() {
    let inks = inks(3);
    let all = || square(10.0, 10.0, 90.0, 90.0);
    let flat = |overprint| fill(all(), solid(&inks, 5, 1.0), overprint);
    // Circles on the line y = 0 of gradient space: the x of the center and the radius of each. The
    // point `edge` is at the middle of the square, where a unit is `scale` points.
    let radial = |[from, to]: [(f64, f64); 2], edge: f64, scale: f64| {
        let Paint::Gradient { stops, .. } = gradient(&inks, 5) else { panic!("not a gradient") };
        let geometry = GradientGeometry::Radial {
            start: Point::new(from.0, 0.0),
            start_radius: from.1,
            end: Point::new(to.0, 0.0),
            end_radius: to.1,
            extend: [true, true],
            transform: Affine::new([scale, 0.0, 0.0, scale, 50.0 - edge * scale, 50.0]),
        };
        fill(all(), Paint::Gradient { stops, geometry }, false)
    };
    let cone = || radial([(60.0, 5.0), (80.0, 15.0)], 50.0, 1.0);
    let overprinting = ImageItem { overprint: Overprint { fill: true, stroke: true, nonzero: false }, ..picture(&inks) };
    // The left half is cut out.
    let cut_out =
        |im: &ImageItem| Item::Image(ImageItem { size: (2, 1), samples: vec![255; 2].into(), smask: Some(vec![0, 255].into()), ..im.clone() });
    // Those marked `true` leave the left half empty.
    let elements = [
        ("fill", false, flat(false)),
        ("overprinting fill", false, flat(true)),
        ("axial gradient", false, fill(all(), gradient(&inks, 5), false)),
        ("overprinting gradient", false, fill(all(), gradient(&inks, 5), true)),
        ("radial gradient", false, radial([(50.0, 0.0), (50.0, 40.0)], 50.0, 1.0)),
        ("cone", true, cone()),
        // In 32-bit numbers the difference of the radii is a little more than the distance. Far out,
        // some plates have the gradient on the left half too.
        ("touching circles", true, radial([(0.46, 0.0), (0.71, 0.25)], 0.46, 100.0)),
        ("small touching circles", true, radial([(0.814, 0.009), (0.824, 0.019)], 0.805, 1000.0)),
        ("touching circles far out", false, radial([(9543.4, 4.9), (9551.3, 12.8)], 9538.5, 1.0)),
        ("large touching circles far out", false, radial([(9787.4, 640.9), (14114.8, 4968.3)], 9146.5, 1.0)),
        ("image", false, Item::Image(picture(&inks))),
        ("overprinting image", false, Item::Image(overprinting.clone())),
        ("cut-out image", true, cut_out(&picture(&inks))),
        ("cut-out overprinting image", true, cut_out(&overprinting)),
        ("cone over an overprinting fill", false, group(1.0, false, vec![flat(true), cone()])),
        ("knockout group", false, special(true, false, vec![flat(true), cut_out(&picture(&inks))])),
    ];
    let right_half = || vec![fill(square(50.0, 10.0, 90.0, 90.0), solid(&inks, 3, 1.0), false)];
    type Wrap<'a> = &'a dyn Fn(Item) -> Item;
    let wraps: [(&str, Wrap<'_>); 3] = [
        ("alone", &|e| e),
        ("faint", &|e| group(0.5, false, vec![e])),
        ("masked in a multiplied group", &|e| group(1.0, true, vec![masked(MaskKind::Alpha, right_half(), e)])),
    ];
    let (mut names, mut cases) = (Vec::new(), Vec::new());
    for (element, half, item) in &elements {
        for (knockout, isolated) in [(true, false), (false, true)] {
            for (wrap, with) in &wraps {
                names.push((format!("{element}, {wrap}, knockout {knockout}, isolated {isolated}"), *half));
                // The gradient under the group makes each case a picture.
                let under = fill(all(), gradient(&inks, 6), false);
                cases.push([under, special(knockout, isolated, vec![fill(all(), solid(&inks, 4, 1.0), false), with(item.clone())])]);
            }
        }
    }
    // Each case is drawn in 20 points, four in a row and 12 on a page: a page takes time to open,
    // and a group takes time for all of its page.
    let corner = |on_page: usize| (20 * (on_page % 4) as u32, 20 * (on_page / 4) as u32);
    let place = |(i, case): (usize, &[Item; 2])| {
        let (x, y) = corner(i);
        case.each_ref().map(|item| moved(item, Affine::translate((f64::from(x), f64::from(y))) * Affine::scale(0.2)))
    };
    let pages: Vec<Vec<Item>> = cases.chunks(12).map(|page| page.iter().enumerate().flat_map(place).collect()).collect();
    let cms = CmsConversion::fogra39();
    let source = document(80.0, &pages, |s, items| draw(s, &inks, items, &cms, PdfVersion::Pdf17).unwrap());
    let read = |pdf: &[u8]| -> Vec<Vec<u8>> {
        let films: Vec<_> = (0..pages.len()).map(|page| plates(pdf, page, 36.0, &Options::default()).unwrap()).collect();
        let value = |case: usize, dx: u32, ink: &Ink| {
            let (films, (x, y)) = (&films[case / 12], corner(case % 12));
            films.inks.lookup(ink.name()).and_then(|id| films.tint(id, (x + dx) / 2, y / 2 + 5)).unwrap_or(0)
        };
        // In the left half, then in the right one.
        (0..cases.len())
            .map(|case| [6, 14].iter().flat_map(|dx| inks.iter().map(move |(_, ink)| (*dx, ink))).map(|(dx, ink)| value(case, dx, ink)).collect())
            .collect()
    };
    let (live, unlimited, limited) = std::thread::scope(|threads| {
        let [unlimited, limited] = [settings(), limited()].map(|s| threads.spawn(|| read(&flattened(&source, s).0)));
        (read(&source), unlimited.join().unwrap(), limited.join().unwrap())
    });
    let mut wrong = Vec::new();
    for (case, (name, half)) in names.iter().enumerate() {
        let (live, unlimited, limited) = (&live[case], &unlimited[case], &limited[case]);
        // A picture can have ink that the live page doesn't, under a faint element. That may go.
        let short = |((live, unlimited), limited): ((&u8, &u8), &u8)| limited.saturating_add(4) < *live.min(unlimited);
        if live.iter().zip(unlimited).zip(limited).any(short) || (*half && live[4] < 251) {
            wrong.push(format!("{name}: live {live:?}, no limit {unlimited:?}, limit {limited:?}"));
        }
    }
    assert!(wrong.is_empty(), "{} of {} cases:\n{}", wrong.len(), names.len(), wrong.join("\n"));
}

#[test]
fn a_spot_under_an_opaque_fill_or_image_in_its_group_makes_no_overlap() {
    let inks = inks(2);
    let all = || square(10.0, 10.0, 90.0, 90.0);
    let tops = [fill(all(), solid(&inks, 5, 1.0), false), Item::Image(picture(&inks))];
    let page = |top: &Item, (knockout, isolated)| {
        let art = vec![fill(all(), solid(&inks, 4, 1.0), false), top.clone()];
        vec![group(0.5, false, vec![special(knockout, isolated, art)])]
    };
    let pages: Vec<Vec<Item>> = tops.iter().flat_map(|top| [(true, false), (true, true), (false, true)].map(|kind| page(top, kind))).collect();
    let (_, report) = flattened(&drawn(&inks, &pages), overlaps_to_process());
    assert_eq!(report.regions.len(), pages.len());
    for (page, (_, found)) in report.regions.iter().enumerate() {
        assert!(!found.regions.is_empty() && found.regions.iter().all(|r| !r.to_process), "page {page}: {:?}", found.regions);
    }
}

#[test]
fn an_overlap_of_process_inks_leaves_the_spot_beside_it_alone() {
    let inks = inks(1);
    let items = vec![
        fill(square(5.0, 5.0, 95.0, 95.0), solid(&inks, 4, 1.0), false),
        fill(corner(), solid(&inks, 1, 1.0), false),
        group(0.5, false, vec![fill(corner(), gradient(&inks, 0), false)]),
    ];
    let source = drawn(&inks, &[items]);
    for clip_regions in [true, false] {
        let (out, _) = flattened(&source, FlattenSettings { clip_regions, ..overlaps_to_process() });
        let [corner, panel] = values(&out, 0, &inks, [(60, 40), (90, 40)]);
        assert_eq!(corner, panel, "clipped: {clip_regions}");
        assert_eq!(panel[4], 255, "clipped: {clip_regions}");
    }
}

/// An image of one color, `size` points wide and high at `at`.
fn image(space: ImageSpace, pixel: &[u8], at: (f64, f64), size: (f64, f64)) -> Item {
    Item::Image(ImageItem {
        space,
        size: (1, 1),
        samples: pixel.to_vec().into(),
        transform: Affine::new([size.0, 0.0, 0.0, size.1, at.0, at.1]),
        smask: None,
        overprint: Overprint { fill: true, stroke: true, nonzero: false },
        jpeg: None,
    })
}

/// Flattens and returns the boxes of the listed overprints of each page too.
fn listed(source: &[u8], settings: FlattenSettings, version: PdfVersion) -> (Vec<u8>, Vec<Vec<Rect>>) {
    let (out, report) = flatten_pages(source, &FlattenPagesOptions { settings, version, ..FlattenPagesOptions::default() }, &mut |_, _| {}).unwrap();
    let boxes = report.regions.iter().map(|(_, r)| r.overprints.iter().map(|o| o.rect).collect()).collect();
    (out, boxes)
}

fn limited() -> FlattenSettings {
    FlattenSettings { over_limit: OverLimit::ToProcess, ..settings() }
}

/// `count` inks from `first` on, each at `tint`.
fn several(inks: &InkSet, first: usize, count: usize, tint: f32) -> Paint {
    Paint::Solid(InkColor::Tints(inks.iter().skip(first).take(count).map(|(id, _)| (id, tint)).collect()))
}

/// A mask whose content is `items`.
fn masked(kind: MaskKind, items: Vec<Item>, child: Item) -> Item {
    let Item::Group(group) = group(1.0, false, items) else { panic!("not a group") };
    let mask = Mask { kind, group: GroupItem { isolated: true, ..group.clone() }, backdrop: None, transfer: None };
    Item::Group(GroupItem { mask: Some(Box::new(mask)), children: vec![child], ..group })
}

/// `item` with `to` applied to where it is.
fn moved(item: &Item, to: Affine) -> Item {
    let list = |items: &[Item]| items.iter().map(|i| moved(i, to)).collect::<Vec<_>>();
    match item {
        Item::Fill(f) => {
            let paint = match f.paint.clone() {
                Paint::Gradient { stops, mut geometry } => {
                    let (GradientGeometry::Axial { transform, .. } | GradientGeometry::Radial { transform, .. }) = &mut geometry;
                    *transform = to * *transform;
                    Paint::Gradient { stops, geometry }
                }
                other => other,
            };
            Item::Fill(FillItem { path: to * f.path.clone(), paint, ..f.clone() })
        }
        Item::Image(im) => Item::Image(ImageItem { transform: to * im.transform, ..im.clone() }),
        Item::Group(g) => {
            let mask = g
                .mask
                .as_ref()
                .map(|m| Box::new(Mask { group: GroupItem { children: list(&m.group.children), ..m.group.clone() }, ..(**m).clone() }));
            Item::Group(GroupItem { clip: g.clip.clone().map(|c| to * c), mask, children: list(&g.children), ..g.clone() })
        }
        Item::Text(_) => panic!("no test moves text"),
    }
}

/// What an overprinting item does over converted art.
#[derive(Clone, Copy, PartialEq)]
enum Over {
    /// It may print a wrong amount and is listed.
    Listed,
    /// It prints right as it is.
    Right,
    /// It is transparent, so it is part of the flattened art and prints right.
    Cut,
}

/// Every kind of overprinting item over each kind of art that converts, beside it, and over
/// nothing: it is in the list or prints the right amounts, and it isn't listed away from that art.
#[test]
fn an_overprinting_item_prints_right_or_is_listed() {
    type Make<'a> = Box<dyn Fn(BezPath) -> Item + Sync + 'a>;
    let inks = inks(6);
    let id = |i: usize| inks.iter().nth(i).unwrap().0;
    let flat = |paint: Paint, nonzero: bool| -> Make<'_> {
        let overprint = Overprint { fill: true, stroke: true, nonzero };
        Box::new(move |path| Item::Fill(FillItem { path, rule: FillRule::NonZero, paint: paint.clone(), overprint }))
    };
    let tint = |ink: usize, tint: f32| flat(solid(&inks, ink, tint), false);
    let picture = |space: ImageSpace, pixel: Vec<u8>| -> Make<'_> {
        Box::new(move |path| {
            let r = path.bounding_box();
            image(space.clone(), &pixel, (r.x0, r.y0), (r.width(), r.height()))
        })
    };
    let black = || InkColor::Tints(Process::ALL.map(|p| (InkId::process(p), if p == Process::Black { 1.0 } else { 0.0 })).to_vec());
    let Paint::Gradient { geometry, .. } = gradient(&inks, 4) else { panic!("not a gradient") };
    let spot = |path| fill(path, solid(&inks, 4, 0.2), true);
    let over: Vec<(&str, Make<'_>, Over)> = vec![
        ("a tint of a process ink", tint(2, 0.2), Over::Listed),
        ("no tint of a process ink", tint(2, 0.0), Over::Listed),
        ("all of a process ink", tint(3, 1.0), Over::Right),
        ("black in DeviceCMYK", flat(Paint::Solid(black()), false), Over::Listed),
        ("black in DeviceCMYK with OPM 1", flat(Paint::Solid(black()), true), Over::Right),
        ("a black gradient with OPM 1", flat(Paint::Gradient { stops: vec![(0.0, black()), (1.0, black())], geometry }, true), Over::Listed),
        ("a tint of the same spot", tint(4, 0.2), Over::Listed),
        ("no tint of the same spot", tint(4, 0.0), Over::Listed),
        ("another spot", tint(9, 0.6), Over::Listed),
        ("no tint of another spot", tint(9, 0.0), Over::Listed),
        ("a gradient of the spot", flat(gradient(&inks, 4), false), Over::Listed),
        ("a CMYK image", picture(ImageSpace::Cmyk, vec![0, 51, 0, 0]), Over::Listed),
        ("a gray image", picture(ImageSpace::Gray, vec![200]), Over::Listed),
        ("an image of the spot", picture(ImageSpace::Inks(vec![id(4)]), vec![51]), Over::Listed),
        ("the spot at an opacity", Box::new(|path| group(0.5, false, vec![spot(path)])), Over::Cut),
        ("the spot in Multiply", Box::new(|path| group(1.0, true, vec![spot(path)])), Over::Cut),
        ("black at an opacity", Box::new(|path| group(0.5, false, vec![fill(path, solid(&inks, 3, 1.0), true)])), Over::Cut),
        ("the spot in groups in Multiply", Box::new(|path| group(1.0, true, vec![group(1.0, false, vec![spot(path)])])), Over::Cut),
        (
            "the spot under a soft mask",
            Box::new(|path| masked(MaskKind::Luminosity, vec![fill(square(0.0, 0.0, 100.0, 100.0), solid(&inks, 3, 0.4), false)], spot(path))),
            Over::Cut,
        ),
    ];
    let panel = || fill(square(10.0, 10.0, 48.0, 70.0), solid(&inks, 4, 1.0), false);
    let right = || square(52.0, 10.0, 90.0, 70.0);
    let below = || fill(right(), solid(&inks, 4, 1.0), false);
    let veil = |paint| group(0.5, false, vec![fill(right(), paint, false)]);
    let Item::Group(difference) = group(1.0, false, vec![fill(right(), solid(&inks, 1, 1.0), false)]) else { panic!("not a group") };
    let difference = Item::Group(GroupItem { blend: BlendMode::Difference, ..difference });
    let shadow = masked(MaskKind::Luminosity, vec![fill(right(), gradient(&inks, 3), false)], fill(right(), solid(&inks, 0, 1.0), false));
    // The right half converts, the panel in the left one doesn't.
    let causes: [(&str, Vec<Item>, FlattenSettings, PdfVersion); 6] = [
        ("an overlap", vec![below(), veil(solid(&inks, 0, 1.0))], overlaps_to_process(), PdfVersion::Pdf17),
        ("a gradient over a spot", vec![below(), veil(gradient(&inks, 0))], overlaps_to_process(), PdfVersion::Pdf17),
        ("a Difference blend", vec![below(), difference], overlaps_to_process(), PdfVersion::Pdf17),
        ("a soft mask", vec![below(), shadow], overlaps_to_process(), PdfVersion::Pdf17),
        ("a region past the limit", vec![fill(right(), several(&inks, 1, 8, 0.3), false), veil(solid(&inks, 0, 1.0))], limited(), PdfVersion::Pdf14),
        ("a kept color past the limit", vec![fill(right(), several(&inks, 0, 9, 0.3), false)], limited(), PdfVersion::Pdf14),
    ];
    // Over converted art, over the panel, and over nothing; a point in each, and one of the art.
    let places = [square(60.0, 30.0, 80.0, 50.0), square(20.0, 30.0, 40.0, 50.0), square(60.0, 78.0, 80.0, 92.0)];
    let points = [(70, 40), (30, 40), (70, 85), (70, 20)];
    let check = |(cause, art, options, version): &(&str, Vec<Item>, FlattenSettings, PdfVersion)| {
        let mut wrong = Vec::new();
        let page = |item: Item| [panel()].into_iter().chain(art.iter().cloned()).chain([item]).collect::<Vec<Item>>();
        // Every case has 100 points of one page.
        let cases: Vec<Vec<Item>> = over.iter().flat_map(|(_, make, _)| places.iter().map(|at| page(make(at.clone())))).collect();
        let corner = |case: usize| (100 * (case % ROW) as u32, 100 * (case / ROW) as u32);
        let items: Vec<Item> = cases
            .iter()
            .enumerate()
            .flat_map(|(case, items)| {
                let (x, y) = corner(case);
                items.iter().map(move |i| moved(i, Affine::translate((f64::from(x), f64::from(y)))))
            })
            .collect();
        let cms = CmsConversion::fogra39();
        let source = document((100 * ROW) as f32, &[items], |s, items| draw(s, &inks, items, &cms, PdfVersion::Pdf17).unwrap());
        let read = |pdf: &[u8]| -> Vec<[Vec<u8>; 4]> {
            let films = plates(pdf, 0, 36.0, &Options::default()).unwrap();
            let tint = |ink: &Ink, x: u32, y: u32| films.inks.lookup(ink.name()).and_then(|id| films.tint(id, x / 2, y / 2)).unwrap_or(0);
            (0..cases.len())
                .map(|case| points.map(|(x, y)| inks.iter().map(|(_, ink)| tint(ink, corner(case).0 + x, corner(case).1 + y)).collect()))
                .collect()
        };
        let plain = read(&flattened(&source, settings()).0);
        for clip_regions in [true, false] {
            let (out, lists) = listed(&source, FlattenSettings { clip_regions, ..options.clone() }, *version);
            for (case, got) in read(&out).iter().enumerate() {
                let ((name, make, kind), place) = (&over[case / 3], case % 3);
                let (x0, y0) = corner(case);
                let area = Rect::new(x0.into(), y0.into(), (x0 + 100).into(), (y0 + 100).into());
                let boxes: Vec<Rect> = lists[0].iter().copied().filter(|b| area.contains(b.center())).collect();
                let at = format!("{name} at place {place}, {cause}, clipped {clip_regions}");
                if boxes.is_empty() == (*kind == Over::Listed && place == 0) {
                    wrong.push(format!("{at}: listed {boxes:?}"));
                }
                let unit = |v: &Vec<u8>| v.iter().map(|v| f32::from(*v) / 255.0).collect::<Vec<f32>>();
                let spots = plain[case].each_ref().map(unit);
                let art = converted(&spots[3]);
                for (i, (got, (x, y))) in got.iter().zip(points).enumerate() {
                    let is = |want: &[f32]| got.iter().zip(want).all(|(got, want)| (f32::from(*got) - want * 255.0).abs() <= 4.0);
                    let right = match (i, kind) {
                        // Transparent art over other art can make it convert.
                        (0..3, Over::Cut) => is(&spots[i]) || is(&converted(&spots[i])),
                        // An item over converted art puts its inks on the plates as they are there.
                        (0, Over::Right) if place == 0 => {
                            let Item::Fill(FillItem { paint: Paint::Solid(InkColor::Tints(named)), .. }) = make(right()) else { panic!("{name}") };
                            let mut want = art.clone();
                            named.iter().filter(|(_, t)| *t > 0.0).for_each(|(id, t)| want[id.index()] = *t);
                            is(&want)
                        }
                        (0 | 3, _) => is(&art),
                        _ => is(&spots[i]),
                    };
                    if !right && !boxes.iter().any(|b| b.contains(Point::new((x0 + x).into(), (y0 + y).into()))) {
                        wrong.push(format!("{at}: {got:?} at ({x}, {y}), in spots {:?}", spots[i]));
                    }
                }
            }
        }
        wrong
    };
    let wrong: Vec<String> = std::thread::scope(|threads| {
        let all: Vec<_> = causes.iter().map(|cause| threads.spawn(|| check(cause))).collect();
        all.into_iter().flat_map(|t| t.join().unwrap()).collect()
    });
    assert!(wrong.is_empty(), "{wrong:#?}");
}

#[test]
fn an_overprinting_stroke_that_only_reaches_converted_art_with_its_width_is_listed() {
    let inks = inks(1);
    let art = || square(10.0, 38.0, 90.0, 90.0);
    let below = [fill(art(), solid(&inks, 4, 1.0), false), group(0.5, false, vec![fill(art(), solid(&inks, 0, 1.0), false)])];
    // From 30 to 40, around a line at 35.
    let line = |y| Painted { overprint: true, ..paint(Kind::Stroke(false), [2, y, 8, y + 1], &[(4, 0.2)], 1.0, &inks) };
    let cms = CmsConversion::fogra39();
    let source = document(100.0, &[line(3), line(1)], |s, line| {
        draw(s, &inks, &below, &cms, PdfVersion::Pdf17).unwrap();
        line.draw(s, &inks, &cms);
    });
    for keep_strokes in [true, false] {
        let lists = listed(&source, FlattenSettings { keep_strokes, ..overlaps_to_process() }, PdfVersion::Pdf17).1;
        assert_eq!(lists.iter().map(Vec::len).collect::<Vec<_>>(), [1, 0], "{lists:?}");
    }
}

/// Art in the same clip, of a color that converts itself, in groups, and in a picture with more
/// spots than are separated.
#[test]
fn overprints_the_plates_cannot_tell_are_listed_wherever_they_are() {
    let inks = inks(36);
    let all = || square(10.0, 10.0, 90.0, 90.0);
    let strip = |paint| fill(square(20.0, 40.0, 80.0, 60.0), paint, true);
    let clipped = |children| {
        let Item::Group(g) = group(1.0, false, children) else { panic!("not a group") };
        Item::Group(GroupItem { clip: Some(square(5.0, 5.0, 95.0, 95.0)), ..g })
    };
    let past = || fill(all(), several(&inks, 0, 9, 0.3), false);
    let overlap = || vec![fill(all(), solid(&inks, 4, 1.0), false), group(0.5, false, vec![fill(all(), solid(&inks, 0, 1.0), false)])];
    let mut many: Vec<Item> = (4..40).map(|i| fill(all(), solid(&inks, i, 0.1), true)).collect();
    many.push(strip(solid(&inks, 4, 0.2)));
    many.push(group(0.5, false, vec![fill(all(), gradient(&inks, 0), false)]));
    // The mask names more spots than are separated, the art names one.
    let spots = (4..40).map(|i| fill(all(), solid(&inks, i, 0.1), false)).collect();
    let shadow = masked(MaskKind::Luminosity, spots, group(1.0, true, vec![fill(all(), solid(&inks, 0, 0.5), false)]));
    let pages = [
        vec![clipped(vec![past(), strip(solid(&inks, 4, 0.1))])],
        vec![past(), clipped(vec![clipped(vec![strip(solid(&inks, 4, 0.1))])])],
        overlap().into_iter().chain([strip(several(&inks, 5, 9, 0.1))]).collect(),
        vec![fill(all(), solid(&inks, 0, 1.0), false), strip(several(&inks, 5, 9, 0.1))],
        many,
        vec![fill(all(), solid(&inks, 4, 0.5), false), strip(solid(&inks, 4, 0.2)), shadow],
        // Nothing converts under the first, and nothing is under the second.
        vec![fill(all(), solid(&inks, 4, 1.0), false), strip(solid(&inks, 4, 0.1))],
        vec![strip(several(&inks, 5, 9, 0.1))],
    ];
    let source = drawn(&inks, &pages);
    let both = FlattenSettings { over_limit: OverLimit::ToProcess, ..overlaps_to_process() };
    let lists = |settings, version| -> Vec<Vec<Rect>> {
        let opts = FlattenPagesOptions { settings, version, ..FlattenPagesOptions::default() };
        let report = analyze_pages(&source, &opts, &mut |_, _| {}).unwrap();
        report.regions.iter().map(|(_, r)| r.overprints.iter().map(|o| o.rect).collect()).collect()
    };
    let kept = lists(settings(), PdfVersion::Pdf17);
    let lists = lists(both, PdfVersion::Pdf14);
    let center = Point::new(50.0, 50.0);
    let found: Vec<bool> = lists.iter().map(|boxes| boxes.iter().any(|b| b.contains(center) && b.height() < 25.0)).collect();
    assert_eq!(found, [true, true, true, true, true, true, false, false], "{lists:?}");
    assert!(lists[6].is_empty() && lists[7].is_empty(), "{lists:?}");
    // The settings that keep spots list nothing.
    assert!(kept.iter().all(Vec::is_empty));
}

#[test]
fn an_overlap_around_a_picture_does_not_convert_it() {
    let inks = inks(1);
    let mut frame = square(8.0, 8.0, 92.0, 92.0);
    frame.extend(square(14.0, 14.0, 86.0, 86.0).reverse_subpaths());
    let items = vec![
        fill(square(5.0, 5.0, 95.0, 95.0), solid(&inks, 4, 1.0), false),
        group(0.5, false, vec![fill(frame, solid(&inks, 0, 1.0), false)]),
        fill(corner(), solid(&inks, 1, 1.0), false),
        group(0.5, false, vec![fill(corner(), gradient(&inks, 0), false)]),
    ];
    let source = drawn(&inks, &[items]);
    for clip_regions in [true, false] {
        let (out, _) = flattened(&source, FlattenSettings { clip_regions, ..overlaps_to_process() });
        let [in_box, panel] = values(&out, 0, &inks, [(60, 40), (83, 40)]);
        assert_eq!(in_box, panel, "clipped: {clip_regions}");
    }
}

#[test]
fn a_picture_does_not_get_the_resolution_of_art_a_kept_shape_hides() {
    let inks = inks(0);
    // The black shape is under no transparency, so it is kept. A corner of it shows in the
    // rectangle of the picture.
    let items = vec![
        fill(square(50.0, 30.0, 70.0, 50.0), gradient(&inks, 1), false),
        fill(square(45.0, 25.0, 95.0, 55.0), solid(&inks, 3, 1.0), false),
        group(0.5, false, vec![image(ImageSpace::Cmyk, &[90, 0, 0, 0], (20.0, 20.0), (20.0, 60.0))]),
        group(0.5, false, vec![image(ImageSpace::Cmyk, &[90, 0, 0, 0], (39.0, 60.0), (41.0, 20.0))]),
    ];
    let source = drawn(&inks, &[items]);
    let (_, report) = flattened(&source, FlattenSettings { clip_regions: false, gradient_dpi: Some(36.0), ..settings() });
    let found = pictures(&report.regions[0].1);
    assert!(matches!(found[..], [(false, 72.0, _)]), "{found:?}");
}

/// A color names it, or an image has a channel for it that is empty.
#[test]
fn a_spot_named_at_no_tint_is_not_one_that_does_not_show() {
    let magenta = [(2, false), (36, false), (2, true), (36, true)].map(|(spots, in_image)| {
        let inks = inks(spots);
        let id = |i: usize| inks.iter().nth(i).unwrap().0;
        let at = || square(10.0, 10.0, 60.0, 60.0);
        let mut items: Vec<Item> = (4..4 + spots).map(|i| fill(at(), solid(&inks, i, 1.0), false)).collect();
        // It hides the spots. In a group they stay part of the picture all the same.
        items.push(fill(at(), gradient(&inks, 1), false));
        items.push(if in_image {
            image(ImageSpace::Inks(vec![id(0), id(4)]), &[128, 0], (10.0, 10.0), (50.0, 50.0))
        } else {
            fill(at(), Paint::Solid(InkColor::Tints(vec![(id(0), 0.5), (id(4), 0.0)])), true)
        });
        let source = drawn(&inks, &[vec![group(0.8, false, items)]]);
        let (out, _) = flattened(&source, FlattenSettings { over_limit: OverLimit::ToProcess, ..settings() });
        let [v] = values(&out, 0, &inks, [(30, 30)]);
        v[1]
    });
    for [few, many] in [[magenta[0], magenta[1]], [magenta[2], magenta[3]]] {
        assert!(few > 40 && few.abs_diff(many) < 4, "with 2 and with 36 spots, by a color and by an image: {magenta:?}");
    }
}

#[test]
fn spots_a_picture_does_not_show_are_not_past_its_limit() {
    let inks = inks(36);
    let at = || square(10.0, 10.0, 60.0, 60.0);
    // They overprint, so the picture's items keep all of them.
    let mut hidden: Vec<Item> = (4..40).map(|i| fill(at(), solid(&inks, i, 1.0), true)).collect();
    hidden.push(fill(at(), gradient(&inks, 1), false));
    hidden.push(group(0.5, false, vec![fill(square(20.0, 20.0, 40.0, 40.0), gradient(&inks, 0), false)]));
    // The picture's one item is a group that has the other spots beside it.
    let mut beside: Vec<Item> = (0..36_u8)
        .map(|i| {
            let (x, y) = (10.0 + 13.0 * f64::from(i % 6), 10.0 + 13.0 * f64::from(i / 6));
            fill(square(x, y, x + 10.0, y + 10.0), solid(&inks, 4 + usize::from(i), 1.0), false)
        })
        .collect();
    beside.push(group(0.5, false, vec![fill(square(12.0, 12.0, 18.0, 18.0), gradient(&inks, 0), false)]));
    let source = drawn(&inks, &[hidden, vec![group(0.8, false, beside)]]);
    for clip_regions in [true, false] {
        let settings = FlattenSettings { over_limit: OverLimit::ToProcess, clip_regions, ..settings() };
        let (out, report) = flattened(&source, settings);
        assert!(report.regions.iter().all(|(_, r)| r.spots.regions == 0), "clipped: {clip_regions}");
        let [veiled] = values(&out, 0, &inks, [(30, 30)]);
        assert!(veiled[0] > 60 && veiled[1] > 60 && veiled[2..].iter().all(|v| *v == 0), "{veiled:?}");
        let [veiled] = values(&out, 1, &inks, [(15, 15)]);
        assert!(veiled[0] > 60 && veiled[4] > 60 && veiled[5..].iter().all(|v| *v == 0), "{veiled:?}");
    }
}

/// An image counts with the inks its samples have: here black, although its space is DeviceCMYK.
#[test]
fn a_picture_with_an_image_of_one_ink_keeps_its_spots() {
    let inks = inks(5);
    let all = || square(10.0, 10.0, 90.0, 90.0);
    let photo = |pixel: [u8; 4]| {
        let Item::Image(im) = image(ImageSpace::Cmyk, &pixel, (10.0, 10.0), (80.0, 80.0)) else { panic!("not an image") };
        Item::Image(ImageItem { overprint: Overprint::default(), ..im })
    };
    let veils = || (4..9).map(|i| group(0.5, false, vec![fill(all(), solid(&inks, i, 0.6), true)]));
    let pages = [[0, 0, 0, 120], [40, 40, 40, 120]].map(|pixel| [photo(pixel)].into_iter().chain(veils()).collect::<Vec<_>>());
    let source = drawn(&inks, &pages);
    let opts = FlattenPagesOptions { settings: limited(), version: PdfVersion::Pdf14, ..FlattenPagesOptions::default() };
    let (out, report) = flatten_pages(&source, &opts, &mut |_, _| {}).unwrap();
    // Six inks fit PDF 1.4, nine don't.
    assert_eq!(report.regions.iter().map(|(_, r)| r.spots.regions).collect::<Vec<_>>(), [0, 1]);
    let plain = flattened(&source, settings()).0;
    assert_eq!(values(&out, 0, &inks, [(50, 50)]), values(&plain, 0, &inks, [(50, 50)]));
}

/// In DeviceGray, no ink is 255.
#[test]
fn a_picture_with_a_white_gray_image_has_no_black() {
    let inks = inks(8);
    let all = || square(10.0, 10.0, 90.0, 90.0);
    let pages = [255, 200].map(|gray| {
        let Item::Image(im) = image(ImageSpace::Gray, &[gray], (10.0, 10.0), (80.0, 80.0)) else { panic!("not an image") };
        let photo = Item::Image(ImageItem { overprint: Overprint::default(), ..im });
        let veils = (4..12).map(|i| group(0.5, false, vec![fill(all(), solid(&inks, i, 0.6), true)]));
        std::iter::once(photo).chain(veils).collect::<Vec<_>>()
    });
    let opts = FlattenPagesOptions { settings: limited(), version: PdfVersion::Pdf14, ..FlattenPagesOptions::default() };
    let report = analyze_pages(&drawn(&inks, &pages), &opts, &mut |_, _| {}).unwrap();
    // Eight spots fit PDF 1.4, black is one too many.
    assert_eq!(report.regions.iter().map(|(_, r)| r.spots.regions).collect::<Vec<_>>(), [0, 1]);
}

/// Difference and Exclusion make ink on every plate of a picture, so nine inks count where their
/// art shows. No other mode makes any, and nor does art that something opaque hides.
#[test]
fn a_picture_counts_the_ink_a_blend_makes_only_where_it_shows() {
    use BlendMode as B;
    let modes = [
        B::Normal,
        B::Multiply,
        B::Screen,
        B::Overlay,
        B::Darken,
        B::Lighten,
        B::ColorDodge,
        B::ColorBurn,
        B::HardLight,
        B::SoftLight,
        B::Difference,
        B::Exclusion,
        B::Hue,
        B::Saturation,
        B::Color,
        B::Luminosity,
    ];
    let inks = inks(5);
    let all = || square(10.0, 10.0, 90.0, 90.0);
    // How far an opaque gradient hides the blended one, which lies over five spots.
    let page = |blend, hidden_to: Option<f64>| {
        let mut items: Vec<Item> = (0..5_u8)
            .map(|i| fill(square(10.0 + 16.0 * f64::from(i), 10.0, 26.0 + 16.0 * f64::from(i), 90.0), solid(&inks, 4 + usize::from(i), 1.0), false))
            .collect();
        let Item::Group(g) = group(1.0, false, vec![fill(all(), gradient(&inks, 0), false)]) else { panic!("not a group") };
        items.push(Item::Group(GroupItem { blend, ..g }));
        items.extend(hidden_to.map(|x| fill(square(10.0, 10.0, x, 90.0), gradient(&inks, 1), false)));
        items.push(group(0.5, false, vec![fill(all(), solid(&inks, 4, 1.0), false)]));
        items
    };
    let cases: Vec<_> = modes.into_iter().flat_map(|m| [None, Some(50.0), Some(90.0)].map(|hidden_to| (m, hidden_to))).collect();
    let pages: Vec<Vec<Item>> = cases.iter().map(|(m, hidden_to)| page(*m, *hidden_to)).collect();
    let opts = FlattenPagesOptions { settings: limited(), version: PdfVersion::Pdf14, ..FlattenPagesOptions::default() };
    let report = analyze_pages(&drawn(&inks, &pages), &opts, &mut |_, _| {}).unwrap();
    for ((mode, hidden_to), (_, page)) in cases.iter().zip(&report.regions) {
        let makes_ink = matches!(mode, B::Difference | B::Exclusion) && *hidden_to != Some(90.0);
        assert_eq!(page.spots.regions, usize::from(makes_ink), "{mode:?}, hidden to {hidden_to:?}");
    }
}

/// Difference and Exclusion make ink on plates no paint names. The limit setting keeps it, also when
/// the picture takes such art in with its rectangle, and doesn't count spots it has no plate of.
#[test]
fn the_limit_keeps_the_ink_a_blend_puts_on_plates_no_paint_names() {
    let inks = inks(5);
    let all = || square(10.0, 10.0, 70.0, 70.0);
    let blended = |blend, child| {
        let Item::Group(g) = group(1.0, false, vec![child]) else { panic!("not a group") };
        Item::Group(GroupItem { blend, ..g })
    };
    // Four spots elsewhere on the page make nine inks, one more than a color takes.
    let beside = || {
        (0..4_u8)
            .map(|i| fill(square(80.0, 10.0 + 20.0 * f64::from(i), 90.0, 20.0 + 20.0 * f64::from(i)), solid(&inks, 5 + usize::from(i), 1.0), false))
    };
    let picture = |blend, under| {
        let items = [fill(all(), solid(&inks, under, 1.0), false), blended(blend, fill(all(), gradient(&inks, 1), false))];
        items.into_iter().chain(beside()).collect::<Vec<_>>()
    };
    let hole = || square(50.0, 25.0, 75.0, 55.0);
    let in_the_rectangle = vec![
        fill(hole(), solid(&inks, 2, 1.0), false),
        blended(BlendMode::Difference, fill(hole(), solid(&inks, 3, 1.0), false)),
        group(0.5, false, vec![fill(corner(), gradient(&inks, 1), false)]),
    ];
    let pages = [picture(BlendMode::Difference, 0), picture(BlendMode::Exclusion, 0), picture(BlendMode::Difference, 4), in_the_rectangle];
    // Of the first and second page no paint names yellow, of the others none names cyan.
    let unnamed = [2, 2, 0, 0];
    let source = drawn(&inks, &pages);
    for clip_regions in [true, false] {
        let run = |settings| {
            let opts = FlattenPagesOptions { settings, version: PdfVersion::Pdf14, ..FlattenPagesOptions::default() };
            flatten_pages(&source, &opts, &mut |_, _| {}).unwrap()
        };
        let plain = run(FlattenSettings { clip_regions, ..settings() }).0;
        let (limit, report) = run(FlattenSettings { clip_regions, ..limited() });
        for (page, unnamed) in unnamed.into_iter().enumerate() {
            let at = [(60, 40), (30, 65)];
            let want = values(&plain, page, &inks, at);
            assert!(want[0][unnamed] > 200, "page {page}, clipped {clip_regions}: {want:?}");
            assert_eq!(values(&limit, page, &inks, at), want, "page {page}, clipped {clip_regions}");
            assert_eq!(report.regions[page].1.spots.regions, 0, "page {page}, clipped {clip_regions}");
        }
    }
}

#[test]
fn an_item_past_the_ink_limit_converts_outside_the_flattened_art_too() {
    let inks = inks(6);
    let all: Vec<(usize, f32)> = (0..10).map(|i| (i, 0.2)).collect();
    let paints = vec![
        paint(Kind::Flat, [1, 1, 3, 3], &all, 1.0, &inks),
        paint(Kind::Gradient, [4, 1, 6, 3], &all, 1.0, &inks),
        paint(Kind::Picture(false), [7, 1, 9, 3], &all, 1.0, &inks),
        paint(Kind::Flat, [1, 6, 3, 8], &[(4, 1.0)], 1.0, &inks),
    ];
    let source = pdf(100.0, &inks, &[paints]);
    let run = |settings| {
        flatten_pages(&source, &FlattenPagesOptions { settings, version: PdfVersion::Pdf14, ..FlattenPagesOptions::default() }, &mut |_, _| {})
    };
    assert!(matches!(run(settings()), Err(FlattenDocumentError::Write { source: WriteError::Colorants { .. }, .. })));
    let (out, report) = run(FlattenSettings { over_limit: OverLimit::ToProcess, ..settings() }).unwrap();
    let spots = &report.regions[0].1.spots;
    assert_eq!((spots.regions, spots.items, spots.names.len()), (0, 3, 6));
    let films = plates(&out, 0, 36.0, &Options::default()).unwrap();
    assert_eq!(films.inks.spots().map(|(_, s)| s.name.clone()).collect::<Vec<_>>(), ["Spot 0"], "the spot alone stays a spot");
    let want = converted(&[0.2; 10]);
    for x in [10, 25, 40] {
        for (id, want) in Process::ALL.map(InkId::process).into_iter().zip(&want) {
            let got = films.tint(id, x, 10).unwrap_or(0);
            assert!((f32::from(got) - want * 255.0).abs() <= 4.0, "{id:?} at {x}: {got}, expected {}", want * 255.0);
        }
    }
}

#[test]
fn a_converted_item_that_overprints_replaces_the_inks_it_names_and_no_others() {
    let inks = inks(6);
    // The process inks and four spots are named with no ink. Spot 2 gives magenta and yellow. Spot 5 is
    // not named.
    let named: Vec<(usize, f32)> = (0..9).map(|i| (i, if i == 6 { 0.5 } else { 0.0 })).collect();
    let under = [(0, 1.0), (4, 1.0), (9, 1.0)];
    let mut paints = Vec::new();
    for (kind, x) in [(Kind::Flat, 1), (Kind::Stroke(false), 5)] {
        paints.push(paint(Kind::Flat, [x, 1, x + 3, 4], &under, 1.0, &inks));
        paints.push(Painted { overprint: true, ..paint(kind, [x, 2, x + 3, 3], &named, 1.0, &inks) });
    }
    let source = pdf(100.0, &inks, &[paints]);
    let settings = FlattenSettings { over_limit: OverLimit::ToProcess, ..settings() };
    let (out, report) =
        flatten_pages(&source, &FlattenPagesOptions { settings, version: PdfVersion::Pdf14, ..FlattenPagesOptions::default() }, &mut |_, _| {})
            .unwrap();
    assert_eq!(report.regions[0].1.spots.items, 2);
    let films = plates(&out, 0, 36.0, &Options::default()).unwrap();
    let read =
        |x: u32| -> Vec<u8> { inks.iter().map(|(_, ink)| films.inks.lookup(ink.name()).and_then(|id| films.tint(id, x, 12)).unwrap_or(0)).collect() };
    for x in [12, 32] {
        let found = read(x);
        assert!(found[1] > 90 && found[2] > 15, "Spot 2 as process color at {x}: {found:?}");
        assert!([0, 3, 4, 5, 6, 7, 8].iter().all(|i| found[*i] == 0), "the inks named at {x}: {found:?}");
        assert_eq!(found[9], 255, "the ink not named at {x}: {found:?}");
    }
}

#[test]
fn pdfx_1a_takes_the_same_settings() {
    let inks = inks(0);
    let source = pdf(100.0, &inks, &[crossing(&inks)]);
    let opts = FlattenPagesOptions { settings: FlattenSettings { gradient_dpi: Some(36.0), ..settings() }, ..FlattenPagesOptions::default() };
    let file = flatten_x1a_pages(&source, &opts, &[], &mut |_, _| {}).unwrap();
    assert!(file.bytes.starts_with(b"%PDF-1.4"));
    assert_opaque(&file.bytes);
    let (_, plain) = flatten_pages(&source, &opts, &mut |_, _| {}).unwrap();
    assert_eq!(file.report.regions, plain.regions);
    // Without a resolution the pictures would be missing from the file.
    let cut = FlattenOptions { raster_dpi: 0.0, ..FlattenOptions::default() };
    let opts = FlattenPagesOptions { settings: FlattenSettings { cut, ..FlattenSettings::default() }, ..FlattenPagesOptions::default() };
    assert!(flatten_x1a_pages(&source, &opts, &[], &mut |_, _| {}).unwrap_err().contains("resolution"));
    // A picture with none is no loss where a later one fills the rectangle around it.
    let photo = image(ImageSpace::Cmyk, &[0, 90, 0, 0], (50.0, 30.0), (20.0, 20.0));
    let items = vec![group(0.5, false, vec![photo]), group(0.5, false, vec![fill(corner(), gradient(&inks, 0), false)])];
    let cut = FlattenOptions { raster_dpi: 0.0, ..FlattenOptions::default() };
    let settings = FlattenSettings { cut, gradient_dpi: Some(72.0), clip_regions: false, ..FlattenSettings::default() };
    let file =
        flatten_x1a_pages(&drawn(&inks, &[items]), &FlattenPagesOptions { settings, ..FlattenPagesOptions::default() }, &[], &mut |_, _| {}).unwrap();
    assert!(values(&file.bytes, 0, &inks, [(60, 40)])[0][1] > 20, "the image shows");
}
