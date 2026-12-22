//! [`Blending::PageGroup`]: random pages blend as ISO 32000-1 has it, on the plates of the live page
//! and of the flattened one, in vector regions and in pictures.
//!
//! The model composites each cell by itself with the formula of 11.3.6. It starts from nothing, not
//! from paper (11.4.7), gives spot inks the source's value in Difference and Exclusion (11.7.4.2)
//! and an ink that an overprinting paint doesn't name the backdrop's (11.7.4.3). A failure prints
//! the seed and what covers the cell. Two cases that a plate render approximates are left out of the
//! pages: an overprinting paint with a blend mode of its own, whose other inks blend with themselves
//! then, and an overprinting picture below full opacity, which is written as a group that isn't
//! isolated.
#![cfg(feature = "flatten")]
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use craft_pdf::write::backend::configure::PdfVersion;
use craft_pdf::write::backend::page::PageSettings;
use craft_pdf::write::backend::{GroupColorSpace, SerializeSettings};
use craft_pdf::write::{Metadata, Writer};
use craft_prepress::flatten::kurbo::{Affine, Point, Rect, Shape};
use craft_prepress::flatten::write::draw;
use craft_prepress::flatten::{
    BlendMode, FillItem, FillRule, FlattenOptions, FlattenPagesOptions, FlattenSettings, GradientGeometry, GroupItem, ImageItem, ImageSpace, Item,
    Paint, flatten_pages,
};
use craft_prepress::{Blending, CmsConversion, InkColor, InkId, InkSet, Options, Overprint, Plates, plates, plates_with};
use craft_testkit::rng::XorShift64;

use super::flatten_policy::{CELL, inks};

/// Cells on a side of the page.
const SIDE: usize = 24;
/// Rounding of nested 8-bit layers, out of 255.
const TOLERANCE: f32 = 6.0;

#[derive(Clone, Copy, Debug)]
enum Kind {
    Flat,
    Gradient,
    Picture,
}

#[derive(Clone, Debug)]
enum What {
    /// One color over cells x0, y0, x1, y1.
    Paint { kind: Kind, cells: [usize; 4], tints: Vec<(InkId, f32)>, overprint: bool },
    /// An isolated group.
    Group(Vec<Element>),
}

#[derive(Clone, Debug)]
struct Element {
    what: What,
    opacity: f32,
    blend: BlendMode,
}

/// Values per ink, 0 for none, and their alpha.
type Px = (Vec<f32>, f32);

impl Element {
    fn random(rng: &mut XorShift64, inks: &InkSet, kinds: &[Kind], depth: usize) -> Self {
        let blends = [BlendMode::Multiply, BlendMode::Screen, BlendMode::Darken, BlendMode::Lighten, BlendMode::Difference, BlendMode::Exclusion];
        let mut blend = if rng.below(2) == 0 { blends[rng.below(blends.len())] } else { BlendMode::Normal };
        let mut opacity = [1.0, 1.0, 0.8, 0.6, 0.4][rng.below(5)];
        if depth == 0 && rng.below(4) == 0 {
            let what = What::Group((0..3).map(|_| Self::random(rng, inks, kinds, depth + 1)).collect());
            return Self { what, opacity, blend };
        }
        let [x0, y0] = [(); 2].map(|()| rng.below(SIDE - 8));
        let [w, h] = [(); 2].map(|()| 3 + rng.below(6));
        let first = rng.below(inks.len());
        let mut tints = vec![(first, (2 + rng.below(4)) as f32 / 5.0)];
        if rng.below(2) == 0 {
            tints.push(((first + 1 + rng.below(inks.len() - 1)) % inks.len(), (2 + rng.below(4)) as f32 / 5.0));
        }
        let tints = tints.into_iter().map(|(i, t)| (inks.iter().nth(i).unwrap().0, t)).collect();
        let overprint = rng.below(3) == 0;
        if overprint {
            blend = BlendMode::Normal;
        }
        let kind = kinds[rng.below(kinds.len())];
        if overprint && matches!(kind, Kind::Picture) {
            opacity = 1.0;
        }
        Self { what: What::Paint { kind, cells: [x0, y0, x0 + w, y0 + h], tints, overprint }, opacity, blend }
    }

    fn item(&self) -> Item {
        let children = match &self.what {
            What::Group(children) => children.iter().map(Element::item).collect(),
            What::Paint { kind, cells, tints, overprint } => {
                let [x0, y0, x1, y1] = cells.map(|v| v as f64 * CELL);
                let color = InkColor::Tints(tints.clone());
                let overprint = Overprint { fill: *overprint, stroke: *overprint, nonzero: false };
                let fill = |paint| Item::Fill(FillItem { path: Rect::new(x0, y0, x1, y1).to_path(0.1), rule: FillRule::NonZero, paint, overprint });
                vec![match kind {
                    Kind::Flat => fill(Paint::Solid(color)),
                    Kind::Gradient => {
                        let (start, end) = (Point::new(x0, y0), Point::new(x1, y0));
                        let geometry = GradientGeometry::Axial { start, end, extend: [true, true], transform: Affine::IDENTITY };
                        fill(Paint::Gradient { stops: vec![(0.0, color.clone()), (1.0, color)], geometry })
                    }
                    Kind::Picture => Item::Image(ImageItem {
                        space: ImageSpace::Inks(tints.iter().map(|(id, _)| *id).collect()),
                        size: (2, 2),
                        samples: tints.iter().map(|(_, t)| (t * 255.0).round() as u8).collect::<Vec<_>>().repeat(4).into(),
                        transform: Affine::new([x1 - x0, 0.0, 0.0, y1 - y0, x0, y0]),
                        smask: None,
                        overprint,
                        jpeg: None,
                    }),
                }]
            }
        };
        let isolated = matches!(self.what, What::Group(_));
        Item::Group(GroupItem {
            opacity: self.opacity,
            blend: self.blend,
            isolated,
            knockout: false,
            clip: None,
            clip_rule: FillRule::NonZero,
            mask: None,
            actual_text: None,
            children,
        })
    }

    /// The model: this element over `(cb, ab)` at a cell.
    fn over(&self, at: (usize, usize), (cb, ab): Px) -> Px {
        let (cs, shape, named): (Vec<f32>, f32, Vec<bool>) = match &self.what {
            What::Group(children) => {
                let (c, a) = page(children, at, cb.len());
                (c, a, vec![true; cb.len()])
            }
            What::Paint { cells: [x0, y0, x1, y1], tints, overprint, .. } => {
                let inside = (*x0..*x1).contains(&at.0) && (*y0..*y1).contains(&at.1);
                let tint = |i: usize| tints.iter().find(|(id, _)| id.index() == i).map(|(_, t)| *t);
                let all = 0..cb.len();
                (
                    all.clone().map(|i| tint(i).unwrap_or(0.0)).collect(),
                    if inside { 1.0 } else { 0.0 },
                    all.map(|i| !overprint || tint(i).is_some()).collect(),
                )
            }
        };
        let a = shape * self.opacity;
        let ar = ab + a - ab * a;
        if a == 0.0 {
            return (cb, ab);
        }
        let mixed = |i: usize, b: f32, s: f32| {
            if !named[i] {
                return b;
            }
            // On light, not ink.
            let (lb, ls) = (1.0 - b, 1.0 - s);
            1.0 - match self.blend {
                BlendMode::Multiply => lb * ls,
                BlendMode::Screen => lb + ls - lb * ls,
                BlendMode::Darken => lb.min(ls),
                BlendMode::Lighten => lb.max(ls),
                BlendMode::Difference if i < 4 => (lb - ls).abs(),
                BlendMode::Exclusion if i < 4 => lb + ls - 2.0 * lb * ls,
                _ => ls,
            }
        };
        let c = cb.iter().zip(&cs).enumerate();
        (c.map(|(i, (b, s))| ((1.0 - a) * ab * b + (1.0 - ab) * a * s + ab * a * mixed(i, *b, *s)) / ar).collect(), ar)
    }
}

/// The elements at a cell as an isolated group of `inks` inks.
fn page(elements: &[Element], at: (usize, usize), inks: usize) -> Px {
    elements.iter().fold((vec![0.0; inks], 0.0), |px, e| e.over(at, px))
}

fn pdf(items: &[Item], inks: &InkSet) -> Vec<u8> {
    let settings = SerializeSettings { no_device_cs: false, group_color_space: GroupColorSpace::Cmyk, ..SerializeSettings::default() };
    let mut writer = Writer::new(settings, Metadata::default());
    let size = (SIDE as f64 * CELL) as f32;
    let mut page = writer.document_mut().start_page_with(PageSettings::from_wh(size, size).unwrap());
    let mut s = page.surface();
    draw(&mut s, inks, items, &CmsConversion::fogra39(), PdfVersion::Pdf17).unwrap();
    s.finish();
    page.finish();
    writer.finish().unwrap()
}

/// The plates at the middle of a cell, 0–255 per ink of `inks`.
fn read(films: &Plates, inks: &InkSet, (x, y): (usize, usize)) -> Vec<f32> {
    let px = |v: usize| ((v as f64 + 0.5) * CELL / 2.0) as u32;
    inks.iter().map(|(_, ink)| f32::from(films.inks.lookup(ink.name()).and_then(|id| films.tint(id, px(x), px(y))).unwrap_or(0))).collect()
}

/// Random pages of `kinds`: the live page's plates and the flattened page's print the model, and
/// blending with the paper prints something else.
fn check(seed: u64, kinds: &[Kind]) {
    let inks = inks(2);
    let mut rng = XorShift64::new(seed).unwrap();
    let mut changed = 0;
    for n in 0..3 {
        let elements: Vec<Element> = (0..9).map(|_| Element::random(&mut rng, &inks, kinds, 0)).collect();
        let source = pdf(&elements.iter().map(Element::item).collect::<Vec<_>>(), &inks);
        let cut = FlattenOptions { raster_dpi: 72.0, ..FlattenOptions::default() };
        let settings = FlattenSettings { cut, blending: Blending::PageGroup, ..FlattenSettings::default() };
        let (flat, _) = flatten_pages(&source, &FlattenPagesOptions { settings, ..FlattenPagesOptions::default() }, &mut |_, _| {}).unwrap();
        let opts = Options::default();
        let live = plates_with(&source, 0, 36.0, &opts, Blending::PageGroup).unwrap();
        let on_paper = plates(&source, 0, 36.0, &opts).unwrap();
        // A flattened page has nothing left to blend.
        let flattened = [Blending::PageGroup, Blending::OnPaper].map(|b| plates_with(&flat, 0, 36.0, &opts, b).unwrap());
        for at in (0..SIDE * SIDE).map(|i| (i % SIDE, i / SIDE)) {
            let (c, a) = page(&elements, at, inks.len());
            let want: Vec<f32> = c.iter().map(|v| v * a * 255.0).collect();
            let prints = |films: &Plates| read(films, &inks, at).iter().zip(&want).all(|(got, want)| (got - want).abs() <= TOLERANCE);
            changed += usize::from(!prints(&on_paper));
            for (name, films) in [("live", &live), ("flattened", &flattened[0]), ("flattened, on paper", &flattened[1])] {
                assert!(
                    prints(films),
                    "seed {seed:#x}, page {n}, cell {at:?}, {name}: {:?}, the model has {want:?}\n{:#?}",
                    read(films, &inks, at),
                    elements.iter().filter(|e| e.over(at, (vec![0.0; inks.len()], 0.0)).1 > 0.0).collect::<Vec<_>>()
                );
            }
        }
    }
    assert!(changed > 0, "seed {seed:#x}: no page tells the two blendings apart");
}

#[test]
fn flat_art_blends_as_the_page_group() {
    check(0xB1E4_D001, &[Kind::Flat]);
}

#[test]
fn pictures_and_gradients_blend_as_the_page_group() {
    check(0xB1E4_D002, &[Kind::Flat, Kind::Gradient, Kind::Picture]);
}

#[test]
fn an_overprinting_picture_at_an_opacity_leaves_the_ink_under_it() {
    let inks = inks(0);
    let id = |i: usize| inks.iter().nth(i).unwrap().0;
    let element = |kind, tint: (usize, f32), overprint, opacity| Element {
        what: What::Paint { kind, cells: [4, 4, 12, 12], tints: vec![(id(tint.0), tint.1)], overprint },
        opacity,
        blend: BlendMode::Normal,
    };
    let source = pdf(&[element(Kind::Flat, (2, 0.8), false, 0.6).item(), element(Kind::Picture, (0, 1.0), true, 0.6).item()], &inks);
    let films = plates_with(&source, 0, 36.0, &Options::default(), Blending::PageGroup).unwrap();
    let got = read(&films, &inks, (8, 8));
    let want = [0.6, 0.0, 0.48, 0.0].map(|v| v * 255.0);
    assert!(got.iter().zip(want).all(|(got, want)| (got - want).abs() <= TOLERANCE), "{got:?}, expected {want:?}");
}
