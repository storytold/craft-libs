//! A mixed well with `ring(true)` stays a ring, in a `SwatchPair` and as a `PaintChip`: a mixed Fill and a mixed Stroke
//! are told apart by the open middle, which holds the mixed mark.

use craft_behavior::Mixed;
use craft_color_ui::ui::{Paint, PaintChip, PaintChipSize, PairWell, SwatchPair, Well};
use craft_theme::{Contrast, Mode, Rgba, Srgba, contrast_ratio};
use craft_ui::contract::{Bind, Props as _, Show as _, ShowContainer as _};
use craft_ui::layout_components::Stack;
use craft_ui::primitives::MixedMark;
use craft_ui::style::SurfaceKind;
use craft_ui::testing::style::tokens;
use craft_ui::testing::{Fixture, trial};
use egui::{Color32, Rect, Shape, vec2};

/// The wells of [`mixed_wells`]: each component's plain well beside its ring well.
const WELLS: [[&str; 2]; 3] = [["Fill", "Stroke"], ["Chip fill", "Chip stroke"], ["Compact fill", "Compact stroke"]];

/// A pair, two regular chips and two compact chips, all mixed and showing `mark`; the second of each is a ring.
fn mixed_wells(mark: MixedMark) -> Fixture {
    Fixture::new(move |ui| {
        let [fill, stroke] = WELLS[0];
        let well = |label: &'static str| PairWell::new(label, Mixed::<Srgba>::Mixed).mixed_mark(mark);
        SwatchPair::<()>::new("Fill and Stroke", [well(fill), well(stroke).ring(true)], Bind::given(Well::Secondary)).popover(false).show(ui);
        for (labels, size) in [(WELLS[1], PaintChipSize::Regular), (WELLS[2], PaintChipSize::Compact)] {
            for (label, ring) in labels.into_iter().zip([false, true]) {
                PaintChip::new(label, Bind::given(Mixed::<Paint>::Mixed), Srgba::BLACK).chip_size(size).ring(ring).mixed_mark(mark).show(ui);
            }
        }
    })
}

/// The open middle of the well in the control at `control`: inside the innermost outline round its center, when that
/// outline leaves a band between it and the outermost one.
fn hole(shapes: &[Shape], control: Rect) -> Option<Rect> {
    let outlines: Vec<_> = shapes
        .iter()
        .filter_map(|shape| match shape {
            Shape::Rect(rect) if rect.stroke.width > 0.0 && rect.stroke.color.a() > 0 && rect.rect.center().distance(control.center()) < 1.0 => {
                Some(rect)
            }
            _ => None,
        })
        .collect();
    let well = outlines.iter().map(|outline| outline.rect.height()).fold(0.0, f32::max);
    let inside = outlines.iter().map(|outline| outline.rect.shrink(outline.stroke.width)).min_by(|a, b| a.area().total_cmp(&b.area()))?;
    (inside.height() < well * 0.7).then_some(inside)
}

/// The bounds and color of each mixed mark drawn over the center of `well`: a level line, or the ink of a question mark.
fn marks(shapes: &[Shape], well: Rect) -> Vec<(Rect, Color32)> {
    all_marks(shapes).into_iter().filter(|(bounds, _)| bounds.center().distance(well.center()) < 1.5).collect()
}

/// The bounds and color of every mixed mark in `shapes`, in the order they are drawn.
pub(crate) fn all_marks(shapes: &[Shape]) -> Vec<(Rect, Color32)> {
    let marks = shapes.iter().filter_map(|shape| match shape {
        Shape::Text(text) if text.galley.text() == "?" => {
            // The glyph's own vertices: a fade changes them and not the layout's color.
            let color = text.galley.rows.first()?.row.visuals.mesh.vertices.first()?.color;
            Some((text.galley.mesh_bounds.translate(text.pos.to_vec2()), color))
        }
        Shape::Path(path) if path.points.len() == 2 && path.points[0].y == path.points[1].y => {
            let egui::epaint::ColorMode::Solid(color) = path.stroke.color else { return None };
            Some((Rect::from_points(&path.points).expand2(vec2(0.0, path.stroke.width / 2.0)), color))
        }
        _ => None,
    });
    marks.collect()
}

/// With every well mixed, only the ring wells have an open middle, and each one's mark lies inside it, for the dash and
/// both question marks, at whole and fractional display scales.
#[trial]
fn a_mixed_ring_well_keeps_its_open_middle_with_the_mark_inside() {
    for mark in [MixedMark::Dash, MixedMark::Question, MixedMark::QuestionOnWhite] {
        for scale in [1.0, 1.25, 2.0] {
            let mut fixture = mixed_wells(mark);
            fixture.pixels_per_point(scale).settle();
            let shapes = fixture.frame_shapes();
            for [plain, ring] in WELLS {
                let case = format!("{ring}, {mark:?} at scale {scale}");
                let rect = |label: &str| fixture.by_label(label).unwrap_or_else(|| panic!("{case}: the {label} well")).rect;
                assert_eq!(hole(&shapes, rect(plain)), None, "{case}: the {plain} well is filled");
                let hole = hole(&shapes, rect(ring)).unwrap_or_else(|| panic!("{case}: the ring well has an open middle"));
                let marks = marks(&shapes, rect(ring));
                assert_eq!(marks.len(), 1, "{case}: one mark: {marks:?}");
                assert!(hole.expand(0.01).contains_rect(marks[0].0), "{case}: the mark {:?} lies inside the open middle {hole:?}", marks[0].0);
            }
        }
    }
}

/// On a brand surface the mark of a mixed ring takes the ink that reads on the accent fill, which shows through the open
/// middle, in place of the panel's text color.
#[trial]
fn a_mixed_rings_mark_takes_the_ink_of_a_brand_surface() {
    let text = tokens(Mode::Light, Contrast::Standard).color.text;
    assert_ne!(text.on_accent_fill, text.normal, "the theme tells the two inks apart");
    for mark in [MixedMark::Dash, MixedMark::Question] {
        let mut fixture = Fixture::new(move |ui| {
            Stack::new().surface(SurfaceKind::Brand).show(ui, |ui, _| {
                PaintChip::new("Stroke", Bind::given(Mixed::<Paint>::Mixed), Srgba::BLACK).ring(true).mixed_mark(mark).show(ui);
            });
        });
        fixture.theme(Mode::Light, Contrast::Standard).settle();
        let well = fixture.by_label("Stroke").expect("the ring chip").rect;
        let colors: Vec<Color32> = marks(&fixture.frame_shapes(), well).into_iter().map(|(_, color)| color).collect();
        let [r, g, b, a] = text.on_accent_fill.0;
        assert_eq!(colors, [Color32::from_rgba_unmultiplied(r, g, b, a)], "{mark:?}: the mark is in the brand surface's ink");
    }
}

/// A disabled pair dims the mark of its mixed ring well, as it dims the colors of its other wells.
#[trial]
fn a_disabled_pair_dims_the_mark_of_its_mixed_ring() {
    for mark in [MixedMark::Dash, MixedMark::Question, MixedMark::QuestionOnWhite] {
        let alpha = |enabled: bool| {
            let mut fixture = Fixture::new(move |ui| {
                let well = |label: &'static str| PairWell::new(label, Mixed::<Srgba>::Mixed).mixed_mark(mark);
                SwatchPair::<()>::new("Fill and Stroke", [well("Fill"), well("Stroke").ring(true)], Bind::given(Well::Secondary))
                    .popover(false)
                    .enabled(enabled)
                    .show(ui);
            });
            fixture.settle();
            let well = fixture.by_label("Stroke").expect("the ring well").rect;
            let marks = marks(&fixture.frame_shapes(), well);
            marks.first().unwrap_or_else(|| panic!("{mark:?}, enabled {enabled}: the mark")).1.a()
        };
        assert_eq!(alpha(true), 255, "{mark:?}: the mark of an enabled pair is opaque");
        assert!(alpha(false) < 200, "{mark:?}: the mark of a disabled pair is dimmed");
    }
}

/// The mark of a mixed ring can be read on the panel behind its open middle in a light and a dark theme, in the small
/// compact chip as well: it has the 3:1 a graphic needs and takes at least half of the middle's length.
#[trial]
fn a_mixed_rings_mark_reads_against_the_panel_in_light_and_dark() {
    for mode in [Mode::Light, Mode::Dark] {
        let panel = tokens(mode, Contrast::Standard).color.surface.panel;
        for mark in [MixedMark::Dash, MixedMark::Question, MixedMark::QuestionOnWhite] {
            let mut fixture = mixed_wells(mark);
            fixture.theme(mode, Contrast::Standard).settle();
            let shapes = fixture.frame_shapes();
            for [_, ring] in WELLS {
                let case = format!("{ring}, {mark:?}, {mode:?}");
                let well = fixture.by_label(ring).unwrap_or_else(|| panic!("{case}: the well")).rect;
                let hole = hole(&shapes, well).unwrap_or_else(|| panic!("{case}: the open middle"));
                let marks = marks(&shapes, well);
                let (bounds, color) = *marks.first().unwrap_or_else(|| panic!("{case}: the mark"));
                let ratio = contrast_ratio(Rgba::from(color), panel);
                assert!(ratio >= 3.0, "{case}: the mark has {ratio}:1 on the panel");
                assert!(bounds.size().max_elem() >= hole.height() * 0.5, "{case}: the mark {bounds:?} is large enough in {hole:?}");
            }
        }
    }
}
