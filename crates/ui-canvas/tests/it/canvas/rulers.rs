//! The ruler tick rule (`Rulers::ticks`): labelled ticks stay at least `LABEL_STEP_MIN` apart at every zoom.

use craft_behavior::geometry::{SnapOptions, SnapTargets};
use craft_behavior::kurbo::{Point, Rect as DocRect, Size};
use craft_behavior::{CancelReason, CanvasView, GesturePhase, Mixed, RulerUnits, TickLabels, Ticks};
use craft_ui::canvas::{
    CENTIMETRE_LABEL_STEP_MIN, Canvas, CanvasTool, INCH_EIGHTHS, INCH_SIXTEENTHS, LABEL_STEP_MIN, LockedZeroMark, PageFrame, Pasteboard,
    RulerNumbers, RulerStrip, RulerText, Rulers, Snap, StepLadder, TickRule, ToolAction, ToolContext, ToolPath, ToolPointer,
};
use craft_ui::contract::{Bind, Show as _, ShowContainer as _};
use craft_ui::primitives::TickRank;
use craft_ui::primitives::{Draw, PaintShape};
use craft_ui::runtime::env::{RootEnv, UnitKind};
use craft_ui::style::StyleColor;
use craft_ui::testing::{Fixture, ToolFixture, trial};
use egui::{Color32, CornerRadius, Pos2, Rect, Shape, Vec2};
use std::cell::{Cell, RefCell};
use std::collections::BTreeSet;
use std::rc::Rc;

/// Screen points per document unit, from far out to deep in.
const ZOOMS: [f64; 10] = [0.01, 0.0625, 0.25, 1.0 / 3.0, 1.0, 3.7, 16.0, 64.0, 320.0, 3200.0];

/// The least distance in points between two consecutive labelled ticks of `rule` at `zoom`, over a ruler 2000 points
/// long.
fn least_label_gap(units: &RulerUnits, rule: TickRule<'_>, zoom: f64) -> f64 {
    let labelled: Vec<f64> = Rulers::ticks(units, rule, zoom, 0.0..=2000.0 / zoom * units.per_doc)
        .into_iter()
        .filter(|tick| tick.rank == TickRank::Major)
        .map(|tick| tick.value)
        .collect();
    assert!(labelled.len() >= 2, "{rule:?} at zoom {zoom} labels at least two ticks");
    labelled.windows(2).map(|pair| (pair[1] - pair[0]) / units.per_doc * zoom).fold(f64::INFINITY, f64::min)
}

#[trial]
fn labelled_ticks_never_touch_at_any_zoom() {
    let pixels = RulerUnits::pixels();
    let centimetres = RulerUnits::new(2.54 / 72.0, Ticks::decimal(false));
    let inches = RulerUnits::new(1.0 / 72.0, Ticks::decimal(false));
    // Frames at 30 per second, one frame per document unit.
    let frames = RulerUnits::new(1.0, Ticks::decimal(true));
    let ladder = StepLadder::new(30, 48.0, 6.0);
    let least = f64::from(LABEL_STEP_MIN) - 1e-9;
    for zoom in ZOOMS {
        for (units, rule) in [
            (&pixels, TickRule::Metric),
            (&centimetres, TickRule::Metric),
            (&inches, TickRule::Inches(&INCH_SIXTEENTHS)),
            (&inches, TickRule::Inches(&INCH_EIGHTHS)),
        ] {
            let gap = least_label_gap(units, rule, zoom);
            assert!(gap >= least, "{rule:?} at zoom {zoom}: labels {gap} points apart");
        }
        // The ladder's coarsest step is an hour of frames; below that the labels may touch by design.
        if 3600.0 * 30.0 * zoom >= f64::from(ladder.label_gap) {
            let gap = least_label_gap(&frames, TickRule::Steps(ladder), zoom);
            assert!(gap >= f64::from(ladder.label_gap) - 1e-9, "the step ladder at zoom {zoom}: labels {gap} points apart");
        }
    }
}

/// Values too far from the zero point for whole tick numbers give no ticks, on either side of it; far ones still do.
#[trial]
fn values_past_the_whole_tick_numbers_give_no_ticks() {
    let ticks = |from: f64| Rulers::ticks(&RulerUnits::pixels(), TickRule::Metric, 1.0, from..=from + 1000.0);
    for far in [1e20, f64::MAX, f64::NAN] {
        assert!(ticks(far).is_empty() && ticks(-far).is_empty(), "{far}");
    }
    assert!(!ticks(1e9).is_empty() && !ticks(-1e9).is_empty());
}

/// A document ruler labels every whole centimetre at 100% (28.35 points each), and thins the labels out when zoomed
/// out so they never touch.
#[trial]
fn a_centimetre_document_ruler_labels_each_centimetre_and_thins_out_zoomed_out() {
    let centimetres = RulerUnits::new(2.54 / 72.0, Ticks::decimal(false));
    let rule = TickRule::of_unit(UnitKind::Centimetres);
    let at_full = least_label_gap(&centimetres, rule, 1.0);
    assert!(at_full < f64::from(LABEL_STEP_MIN), "labels at 100% are closer than the generic metric step: {at_full}");
    let one_cm = 72.0 / 2.54;
    assert!((at_full - one_cm).abs() < 1e-6, "labels at 100% are one centimetre apart: {at_full}");
    let least = f64::from(CENTIMETRE_LABEL_STEP_MIN) - 1e-9;
    for zoom in ZOOMS {
        let gap = least_label_gap(&centimetres, rule, zoom);
        assert!(gap >= least, "centimetre labels at zoom {zoom}: {gap} points apart");
    }
    assert!(least_label_gap(&centimetres, rule, 0.25) > at_full, "labels thin out when zoomed out");
}

/// A vertical label stacks its characters one label-role size apart; the longest label the metric rule gives at the
/// least step (five characters) and its gap to the tick stay inside that step, so neighbouring labels never touch.
#[trial]
fn a_five_character_vertical_label_fits_the_least_label_step() {
    for mode in [craft_theme::Mode::Light, craft_theme::Mode::Dark] {
        let tokens = craft_ui::testing::style::tokens(mode, craft_theme::Contrast::Standard);
        let pitch = tokens.typography.get(craft_theme::TypeRole::Caption).size;
        assert!(5.0 * pitch + tokens.space.gap.tight < LABEL_STEP_MIN, "{mode:?}: five characters at pitch {pitch}");
    }
}

/// The vertical extents of the tick marks the top strip paints over a canvas whose view is turned by `degrees`.
fn top_tick_extents(degrees: f64) -> BTreeSet<(i32, i32)> {
    let room = Vec2::new(800.0, 600.0);
    let view = CanvasView::new(Rect::from_min_size(Pos2::ZERO, room), Point::new(400.0, 300.0), 1.0).rotation(degrees);
    let text = RulerText::new(RulerUnits::pixels(), UnitKind::Pixels);
    let content = Rc::new(Cell::new(Rect::NOTHING));
    let seen = Rc::clone(&content);
    let mut zero = Point::ZERO;
    let mut fixture = Fixture::new(move |ui| {
        let strips = Rulers::new("Rulers", Bind::bound(&mut zero));
        let shown = Canvas::new("Document").view(view).with_rulers(Some(strips)).rulers(text, text).show(ui, |_, _| {});
        if let Some(rulers) = shown.output.rulers {
            seen.set(rulers.content_rect());
        }
    });
    fixture.room(room);
    fixture.settle();
    let strip_bottom = content.get().min.y;
    fixture
        .frame_shapes()
        .iter()
        .map(|shape| shape.visual_bounding_rect())
        .filter(|bounds| bounds.width() < 3.0 && bounds.height() > 1.0 && bounds.max.y <= strip_bottom + 0.5)
        .map(|bounds| ((bounds.min.y * 10.0).round() as i32, (bounds.max.y * 10.0).round() as i32))
        .collect()
}

#[trial]
fn ticks_stay_level_and_the_zero_label_sits_at_the_zero_point_in_a_turned_view() {
    let level = top_tick_extents(0.0);
    let turned = top_tick_extents(30.0);
    assert!(!turned.is_empty(), "the turned view's top strip has tick marks");
    assert!(turned.is_subset(&level), "tick marks keep the lengths and cross coordinates of the level view: {turned:?} against {level:?}");
}

/// The labels of the top strip, left to right, over an inch ruler written as `labels` whose zero point is the middle of
/// a view at 4 points per document point (72 to the inch), so the step is a fraction of an inch.
fn top_inch_labels(labels: TickLabels) -> Vec<String> {
    let room = Vec2::new(800.0, 600.0);
    let middle = Point::new(400.0, 300.0);
    let view = CanvasView::new(Rect::from_min_size(Pos2::ZERO, room), middle, 4.0);
    let text = RulerText::new(RulerUnits::new(1.0 / 72.0, Ticks::decimal(false)).with_labels(labels), UnitKind::Inches);
    let content = Rc::new(Cell::new(Rect::NOTHING));
    let seen = Rc::clone(&content);
    let mut zero = middle;
    let mut fixture = Fixture::new(move |ui| {
        let strips = Rulers::new("Rulers", Bind::bound(&mut zero));
        let shown = Canvas::new("Document").view(view).with_rulers(Some(strips)).rulers(text, text).show(ui, |_, _| {});
        if let Some(rulers) = shown.output.rulers {
            seen.set(rulers.content_rect());
        }
    });
    fixture.room(room);
    fixture.settle();
    let content = content.get();
    let mut runs: Vec<(f32, String)> = fixture
        .texts()
        .iter()
        .filter(|run| run.rect.max.y <= content.min.y + 0.5 && run.rect.min.x >= content.min.x - 0.5)
        .map(|run| (run.rect.min.x, run.text.clone()))
        .collect();
    runs.sort_by(|a, b| a.0.total_cmp(&b.0));
    runs.into_iter().map(|(_, text)| text).collect()
}

/// VectorCraft's signed labels write the same ticks as the default distance labels, with a minus sign left of the zero
/// point and only the decimals each tick needs; the default keeps PhotoCraft's unsigned, padded form.
#[trial]
fn signed_tick_labels_carry_the_sign_and_drop_trailing_zeros() {
    let distance = top_inch_labels(TickLabels::Distance);
    let signed = top_inch_labels(TickLabels::Signed);
    assert_eq!(distance.len(), signed.len(), "both styles label the same ticks: {distance:?} against {signed:?}");
    let fractional = |labels: &[String]| labels.iter().any(|label| label.contains('.'));
    assert!(fractional(&distance) && fractional(&signed), "the step is a fraction of an inch: {signed:?}");
    assert!(!distance.iter().any(|label| label.starts_with('-')), "distance labels carry no sign: {distance:?}");
    assert!(distance.iter().any(|label| label.contains('.') && label.ends_with('0')), "distance labels pad the decimals: {distance:?}");
    assert!(signed.iter().any(|label| label.starts_with('-')), "labels left of the zero point are negative: {signed:?}");
    assert!(!signed.iter().any(|label| label.contains('.') && label.ends_with('0')), "signed labels drop trailing zeros: {signed:?}");
    for (padded, plain) in distance.iter().zip(&signed) {
        let (padded, plain) = (padded.parse::<f64>(), plain.parse::<f64>().map(f64::abs));
        assert_eq!(padded, plain, "each tick is the same distance from the zero point in both styles");
    }
}

/// The top strip's furthest labelled value over a pixel ruler whose rulers count `scale` of their units per canvas unit
/// along x, and the fixture, its strips keyed `rulers.top` and `rulers.left`.
fn scaled_top_reach(scale: f64) -> (f64, Fixture) {
    let room = Vec2::new(800.0, 600.0);
    let view = CanvasView::new(Rect::from_min_size(Pos2::ZERO, room), Point::new(400.0, 300.0), 1.0);
    let text = RulerText::new(RulerUnits::new(1.0, Ticks::decimal(true)).with_labels(TickLabels::Signed), UnitKind::Pixels);
    let mut zero = Point::ZERO;
    let mut fixture = Fixture::new(move |ui| {
        let strips = Rulers::new("Rulers", Bind::bound(&mut zero)).top_key("rulers.top").left_key("rulers.left").unit_scale((scale, 1.0));
        let _ = Canvas::new("Document").view(view).with_rulers(Some(strips)).rulers(text, text).show(ui, |_, _| {});
    });
    fixture.room(room).settle();
    let top = fixture.tree().find_key("rulers.top");
    let strip = top.first().and_then(|node| fixture.tree().bounds_of(*node)).expect("the keyed top strip");
    let reach =
        fixture.texts().iter().filter(|run| strip.contains_rect(run.rect)).filter_map(|run| run.text.parse::<f64>().ok()).fold(f64::MIN, f64::max);
    (reach, fixture)
}

/// The host's keys name the two strips, and a top ruler that counts two of its units per canvas unit labels twice the
/// reach over the same strip; the left ruler is unchanged.
#[trial]
fn a_scaled_top_ruler_counts_further_over_the_same_strip_and_the_strips_take_the_hosts_keys() {
    let (plain, _) = scaled_top_reach(1.0);
    let (scaled, fixture) = scaled_top_reach(2.0);
    assert!(plain > 0.0, "the plain ruler labels the strip: {plain}");
    assert!(scaled > plain * 1.5, "the scaled ruler reaches further ({scaled}) than the plain one ({plain})");
    let (top, left) = (fixture.tree().find_key("rulers.top"), fixture.tree().find_key("rulers.left"));
    assert!(top.len() == 1 && left.len() == 1 && top != left, "each strip takes its own key");
}

/// A host table that labels every unit, whatever the zoom.
fn every_unit(_: f64) -> (f64, u32) {
    (1.0, 1)
}

/// Where a host's table labels ticks closer than a label is long, the rulers leave the labels out rather than run one
/// into the next: no two label runs in the strips overlap, the vertical strip's stacked characters included.
#[trial]
fn labels_that_do_not_fit_between_labelled_ticks_are_left_out() {
    let room = Vec2::new(800.0, 600.0);
    let view = CanvasView::new(Rect::from_min_size(Pos2::ZERO, room), Point::new(400.0, 300.0), 1.0);
    // A unit every 8 points: two-digit labels are longer than that across and down.
    let text = RulerText::new(RulerUnits::new(1.0 / 8.0, Ticks::Custom(every_unit)), UnitKind::Points);
    let content = Rc::new(Cell::new(Rect::NOTHING));
    let seen = Rc::clone(&content);
    let mut zero = Point::ZERO;
    let mut fixture = Fixture::new(move |ui| {
        let strips = Rulers::new("Rulers", Bind::bound(&mut zero));
        let shown = Canvas::new("Document").view(view).with_rulers(Some(strips)).rulers(text, text).show(ui, |_, _| {});
        if let Some(rulers) = shown.output.rulers {
            seen.set(rulers.content_rect());
        }
    });
    fixture.room(room);
    fixture.settle();
    let content = content.get();
    let runs: Vec<Rect> =
        fixture.texts().iter().map(|run| run.rect).filter(|rect| rect.max.y <= content.min.y + 0.5 || rect.max.x <= content.min.x + 0.5).collect();
    for (at, a) in runs.iter().enumerate() {
        for b in &runs[at + 1..] {
            assert!(!a.shrink(0.5).intersects(b.shrink(0.5)), "ruler labels overlap: {a:?} and {b:?}");
        }
    }
}

/// A host table that labels every unit and ticks its halves.
fn every_unit_halved(_: f64) -> (f64, u32) {
    (1.0, 2)
}

/// A host table that labels every unit and ticks its tenths.
fn every_unit_in_tenths(_: f64) -> (f64, u32) {
    (1.0, 10)
}

/// What the edge face's strips draw.
struct StripsDrawn {
    /// The view inside the strips.
    content: Rect,
    /// The numbers of the top strip, left to right.
    top: Vec<(Rect, String)>,
    /// The numbers of the left strip, top to bottom, each from its stacked characters.
    left: Vec<(Rect, String)>,
    /// The ticks of the left strip.
    left_ticks: Vec<Rect>,
    /// The ticks of the top strip.
    top_ticks: Vec<Rect>,
    /// What the glyphs of each run cover.
    ink: Vec<Rect>,
}

/// The strips around a view of `room` points at `zoom` screen points per document unit, with the document point
/// (`centre`, `centre`) in its middle, so both strips count the same values in `text`.
fn strips_drawn(text: RulerText, zoom: f64, centre: f64, room: Vec2, configure: impl FnOnce(&mut Fixture)) -> StripsDrawn {
    let view = CanvasView::new(Rect::from_min_size(Pos2::ZERO, room), Point::new(centre, centre), zoom);
    let content = Rc::new(Cell::new(Rect::NOTHING));
    let seen = Rc::clone(&content);
    let mut zero = Point::ZERO;
    let mut fixture = Fixture::new(move |ui| {
        let strips = Rulers::new("Rulers", Bind::bound(&mut zero));
        let shown = Canvas::new("Document").view(view).with_rulers(Some(strips)).rulers(text, text).show(ui, |_, _| {});
        if let Some(rulers) = shown.output.rulers {
            seen.set(rulers.content_rect());
        }
    });
    fixture.room(room);
    configure(&mut fixture);
    fixture.settle();
    let content = content.get();
    let caption = craft_ui::testing::style::tokens(craft_theme::Mode::Dark, craft_theme::Contrast::Standard).typography.caption;
    // A run's box without the leading of its line, which a slim strip has no room for.
    let boxed = |run: Rect| run.shrink2(Vec2::new(0.0, (run.height() - caption.size) / 2.0));
    let mut runs: Vec<(Rect, String)> = fixture.texts().iter().map(|run| (boxed(run.rect), run.text.clone())).collect();
    runs.sort_by(|a, b| a.0.min.y.total_cmp(&b.0.min.y));
    let mut left: Vec<(Rect, String)> = Vec::new();
    for (rect, text) in runs.iter().filter(|(rect, _)| rect.max.x <= content.min.x && rect.min.y >= content.min.y) {
        match left.last_mut() {
            // The characters of a number stand closer than two numbers do, whose tick and its pad lie between them.
            Some((number, digits)) if rect.min.y - number.max.y < caption.size / 4.0 => {
                *number = number.union(*rect);
                digits.push_str(text);
            }
            _ => left.push((*rect, text.clone())),
        }
    }
    let mut top: Vec<(Rect, String)> = runs.into_iter().filter(|(rect, _)| rect.max.y <= content.min.y && rect.min.x >= content.min.x).collect();
    top.sort_by(|a, b| a.0.min.x.total_cmp(&b.0.min.x));
    let ticks: Vec<Rect> = fixture
        .frame_shapes()
        .iter()
        .filter_map(|shape| match shape {
            Shape::LineSegment { points, .. } => Some(Rect::from_two_pos(points[0], points[1])),
            _ => None,
        })
        .collect();
    // The painter clips the strips' ticks to them, off the corner box.
    let left_ticks =
        ticks.iter().copied().filter(|tick| tick.max.x <= content.min.x + 0.5 && tick.height() < 0.5 && tick.min.y >= content.min.y).collect();
    let top_ticks = ticks.into_iter().filter(|tick| tick.max.y <= content.min.y + 0.5 && tick.width() < 0.5 && tick.min.x >= content.min.x).collect();
    let ink = fixture.frame_shapes().iter().filter(|shape| matches!(shape, Shape::Text(_))).map(Shape::visual_bounding_rect).collect();
    StripsDrawn { content, top, left, left_ticks, top_ticks, ink }
}

impl StripsDrawn {
    /// Asserts that the glyphs of every number lie inside the strips, clear of the `divider` points along their inner
    /// edges.
    fn assert_ink_inside(&self, case: &str, divider: f32) {
        assert!(!self.ink.is_empty(), "{case}: the strips show numbers");
        let inside = self.content.expand(divider);
        for ink in &self.ink {
            assert!(ink.min.x >= 0.0 && ink.min.y >= 0.0 && !ink.intersects(inside), "{case}: {ink:?} leaves the strips round {inside:?}");
        }
    }

    /// Asserts that the left strip numbers the steps the top one does, each number whole, and that no tick crosses one.
    fn assert_numbered_alike(&self, case: &str) {
        // The first and last number of a strip may be cut by its end.
        let inner = |numbers: &[(Rect, String)]| -> Vec<String> {
            numbers.get(1..numbers.len().saturating_sub(1)).unwrap_or_default().iter().map(|(_, number)| number.clone()).collect()
        };
        let (top, left) = (inner(&self.top), inner(&self.left));
        assert!(top.len() >= 2, "{case}: the top strip numbers its steps: {:?}", self.top);
        assert!(
            top.iter().all(|number| self.left.iter().any(|(_, shown)| shown == number)),
            "{case}: the left strip shows {left:?}, the top {top:?}"
        );
        assert!(
            left.iter().all(|number| self.top.iter().any(|(_, shown)| shown == number)),
            "{case}: the left strip shows {left:?}, the top {top:?}"
        );
        assert!(!self.left_ticks.is_empty(), "{case}: the left strip paints ticks");
        for (number, digits) in &self.left {
            let crossing: Vec<&Rect> = self.left_ticks.iter().filter(|tick| tick.intersects(number.shrink(0.5))).collect();
            assert!(crossing.is_empty(), "{case}: {digits:?} at {number:?} is crossed by {crossing:?}");
        }
    }
}

/// A long top number shortens the tick at its midpoint, keeping all the minor ticks under it. Both the decimal table
/// and a host's table keep the same tick positions as beside shorter numbers.
#[trial]
fn top_ticks_give_way_to_long_numbers_and_keep_the_minor_ticks() {
    for (table, zoom, centre) in [(Ticks::decimal(false), 0.6001, 1000.0), (Ticks::Custom(every_unit_in_tenths), 60.01, 100.0)] {
        let text = RulerText::new(RulerUnits::new(1.0, table).with_labels(TickLabels::Signed), UnitKind::Points);
        for strip in [RulerStrip::Tall, RulerStrip::Slim] {
            for scale in [1.0, 1.25, 2.0] {
                let drawn = |centre| {
                    strips_drawn(text, zoom, centre, Vec2::splat(900.0), |fixture| {
                        fixture.root_value(strip).pixels_per_point(scale);
                    })
                };
                let (short, long) = (drawn(centre), drawn(100_000.0));
                assert!(long.top.iter().any(|(_, digits)| digits.len() == 6), "the top strip shows six-character numbers");
                assert_eq!(short.top_ticks.len(), long.top_ticks.len(), "every tick stays beside the long numbers");
                let mut shortened = false;
                for (before, after) in short.top_ticks.iter().zip(&long.top_ticks) {
                    assert_eq!(before.center().x, after.center().x, "each tick keeps its position");
                    if before.height() == TickRank::Minor.length(0.0) {
                        assert_eq!(before, after, "each minor tick stays");
                    } else if before.height() == TickRank::Mid.length(0.0) && after.height() == TickRank::Minor.length(0.0) {
                        shortened = true;
                    }
                }
                assert!(shortened, "{strip:?}, scale {scale}: a midpoint tick gives way to a long number");
            }
        }
    }
}

/// A midpoint tick just beyond a number's box still gives way where its painted width and snapping could cross it;
/// one further away keeps its length. The same margin applies across top ticks and left ticks.
#[trial]
fn ticks_allow_for_their_painted_width_and_snapping() {
    let tokens = craft_ui::testing::style::tokens(craft_theme::Mode::Dark, craft_theme::Contrast::Standard);
    let pad = tokens.space.gap.tight;
    let text = RulerText::new(RulerUnits::new(1.0, Ticks::Custom(every_unit_halved)), UnitKind::Points);
    for thin in [tokens.stroke.thin, 4.0] {
        let sizes =
            format!(r#"{{ "compact": {{ "stroke.thin": {thin}, "stroke.medium": {thin}, "stroke.thick": {thin}, "stroke.heavy": {thin} }} }}"#);
        let sizes = std::sync::Arc::new(craft_theme::AppSizes::parse(sizes.as_bytes()).expect("the sizes are in range"));
        for scale in [1.0, 1.25, 2.0] {
            for horizontal in [true, false] {
                let (centre, digits) = if horizontal { (100_000.0, "100000") } else { (10.0, "10") };
                let drawn = |zoom| {
                    strips_drawn(text, zoom, centre, Vec2::splat(900.0), |fixture| {
                        let mut root = RootEnv::new();
                        root.density = craft_theme::Size::Compact;
                        root.sizes = std::sync::Arc::clone(&sizes);
                        fixture.root(root).root_value(RulerStrip::Slim).pixels_per_point(scale);
                    })
                };
                let number = |drawn: &StripsDrawn| {
                    let numbers = if horizontal { &drawn.top } else { &drawn.left };
                    numbers.iter().find(|(_, shown)| shown == digits).expect("the strip shows the chosen number").0
                };
                let sample = number(&drawn(100.0));
                let extent = if horizontal { sample.width() } else { sample.height() };
                let margin = (craft_ui::style::RuleWidth::Points(thin).points(scale) + 1.0 / scale) / 2.0;
                for (distance, rank) in [(margin / 2.0, TickRank::Minor), (margin * 1.5, TickRank::Mid)] {
                    let zoom = f64::from(2.0 * (pad + extent + distance));
                    let drawn = drawn(zoom);
                    let number = number(&drawn);
                    let end = if horizontal { number.right() } else { number.bottom() };
                    let ticks = if horizontal { &drawn.top_ticks } else { &drawn.left_ticks };
                    let along = |tick: &Rect| if horizontal { tick.center().x } else { tick.center().y };
                    let tick = ticks
                        .iter()
                        .min_by(|a, b| (along(a) - end - distance).abs().total_cmp(&(along(b) - end - distance).abs()))
                        .expect("the strip paints ticks");
                    let length = if horizontal { tick.height() } else { tick.width() };
                    assert_eq!(length, rank.length(0.0), "thin {thin}, scale {scale}, horizontal {horizontal}, distance {distance}");
                }
            }
        }
    }
}

/// A two-digit number stacked down the vertical strip reaches the half-unit tick, which would cut it in two: the tick
/// gives way to the number, in a tall strip and a slim one.
#[trial]
fn a_tick_that_would_cut_a_stacked_number_gives_way_to_it() {
    let text = RulerText::new(RulerUnits::new(2.54 / 72.0, Ticks::Custom(every_unit_halved)), UnitKind::Centimetres);
    for strip in [RulerStrip::Tall, RulerStrip::Slim] {
        let drawn = strips_drawn(text, 1.0, 500.0, Vec2::splat(900.0), |fixture| {
            fixture.root_value(strip);
        });
        assert!(drawn.left.iter().any(|(_, number)| number.len() == 2), "{strip:?}: the left strip shows two-digit numbers: {:?}", drawn.left);
        drawn.assert_numbered_alike(&format!("{strip:?}"));
    }
}

/// The left strip numbers the steps the top one does where its stacked numbers are three digits long or more: zoomed
/// out, at a zoom whose labelled steps are near their least distance, and zoomed in to fractions left of the zero point.
#[trial]
fn both_strips_number_the_same_steps() {
    let signed = |per_doc: f64, kind| RulerText::new(RulerUnits::new(per_doc, Ticks::decimal(false)).with_labels(TickLabels::Signed), kind);
    let cases = [
        (signed(25.4 / 72.0, UnitKind::Millimetres), 1.3507, 900.0),
        (signed(1.0, UnitKind::Points), 0.1, -20_000.0),
        (signed(1.0, UnitKind::Points), 24.5, -120.0),
    ];
    for strip in [RulerStrip::Tall, RulerStrip::Slim] {
        for (text, zoom, centre) in cases {
            for scale in [1.0, 1.25, 2.0] {
                let drawn = strips_drawn(text, zoom, centre, Vec2::splat(900.0), |fixture| {
                    fixture.root_value(strip).pixels_per_point(scale);
                });
                drawn.assert_numbered_alike(&format!("{strip:?}, zoom {zoom}, {scale} pixels per point"));
            }
        }
    }
}

/// Slim strips are thinner than tall ones and still hold their numbers: each number lies inside its strip, and the
/// strip is at least a press target thick, so a guide is still dragged out of it.
#[trial]
fn slim_strips_are_thinner_and_hold_their_numbers() {
    let text = RulerText::new(RulerUnits::pixels(), UnitKind::Pixels);
    for density in [craft_theme::Size::Compact, craft_theme::Size::Comfortable] {
        let drawn = |strip: RulerStrip| {
            strips_drawn(text, 1.0, 600.0, Vec2::splat(900.0), |fixture| {
                fixture.density(density).root_value(strip);
            })
        };
        let (tall, slim) = (drawn(RulerStrip::Tall), drawn(RulerStrip::Slim));
        assert!(slim.content.min.x < tall.content.min.x, "{density:?}: a slim strip is thinner: {:?} against {:?}", slim.content, tall.content);
        assert_eq!(slim.content.min.x, slim.content.min.y, "{density:?}: the corner stays square");
        let tokens = craft_ui::testing::style::tokens(craft_theme::Mode::Dark, craft_theme::Contrast::Standard);
        assert!(slim.content.min.x >= tokens.size.hit.target, "{density:?}: a slim strip is a press target");
        slim.assert_ink_inside(&format!("{density:?}"), tokens.stroke.thin);
        slim.assert_numbered_alike(&format!("{density:?}"));
    }
}

/// An app's own sizes do not take the numbers out of a slim strip: a label line set taller than its glyphs, and a wide
/// divider, which the strip grows by, so that it covers no number.
#[trial]
fn slim_strips_keep_their_numbers_under_an_apps_sizes() {
    const DIVIDER: f32 = 8.0;
    let sizes = format!(
        r#"{{ "compact": {{ "typography.caption.line_height": 40, "stroke.thin": {DIVIDER}, "stroke.medium": {DIVIDER},
            "stroke.thick": {DIVIDER}, "stroke.heavy": {DIVIDER} }} }}"#
    );
    let sizes = std::sync::Arc::new(craft_theme::AppSizes::parse(sizes.as_bytes()).expect("the sizes are in range"));
    let text = RulerText::new(RulerUnits::pixels(), UnitKind::Pixels);
    let drawn = strips_drawn(text, 1.0, 600.0, Vec2::splat(900.0), |fixture| {
        let mut root = RootEnv::new();
        root.density = craft_theme::Size::Compact;
        root.sizes = sizes;
        fixture.root(root).root_value(RulerStrip::Slim);
    });
    drawn.assert_numbered_alike("an app's sizes");
    drawn.assert_ink_inside("an app's sizes", DIVIDER);
}

/// The shapes a settled frame of rulers draws, their zero point `locked` or not, under the app's `mark`.
fn ruler_shapes(locked: bool, mark: LockedZeroMark) -> usize {
    let room = Vec2::new(800.0, 600.0);
    let view = CanvasView::new(Rect::from_min_size(Pos2::ZERO, room), Point::new(400.0, 300.0), 1.0);
    let text = RulerText::new(RulerUnits::pixels(), UnitKind::Pixels);
    let mut zero = Point::ZERO;
    let mut fixture = Fixture::new(move |ui| {
        let strips = Rulers::new("Rulers", Bind::bound(&mut zero)).origin_locked(locked);
        let _ = Canvas::new("Document").view(view).with_rulers(Some(strips)).rulers(text, text).show(ui, |_, _| {});
    });
    fixture.root_value(mark).room(room).settle();
    fixture.frame_shapes().len()
}

/// The corner of rulers whose zero point is locked keeps its "+" by default; under `LockedZeroMark::Hidden` it shows
/// none, while an unlocked zero point keeps its "+" under either.
#[trial]
fn a_locked_zero_point_keeps_its_corner_mark_unless_the_app_hides_it() {
    let shown = ruler_shapes(true, LockedZeroMark::Shown);
    assert_eq!(shown, ruler_shapes(false, LockedZeroMark::Shown), "by default a locked zero point's corner is drawn as an unlocked one's");
    assert!(ruler_shapes(true, LockedZeroMark::Hidden) < shown, "a hidden mark draws fewer shapes in the corner");
    assert_eq!(ruler_shapes(false, LockedZeroMark::Hidden), shown, "an unlocked zero point keeps its mark");
}

/// Upright numbers read across the left strip, so the strip holds a three-digit number whole: a picture's rows in the
/// hundreds read as written, not cut to their first two digits at the strip's edge.
#[trial]
fn an_upright_left_strip_holds_three_digit_numbers_whole() {
    let room = Vec2::new(800.0, 900.0);
    let view = CanvasView::new(Rect::from_min_size(Pos2::ZERO, room), Point::new(400.0, 450.0), 1.0);
    let text = RulerText::new(RulerUnits::pixels(), UnitKind::Pixels);
    let content = Rc::new(Cell::new(Rect::NOTHING));
    let seen = Rc::clone(&content);
    let mut zero = Point::ZERO;
    let mut fixture = Fixture::new(move |ui| {
        let strips = Rulers::new("Rulers", Bind::bound(&mut zero));
        let shown = Canvas::new("Document").view(view).with_rulers(Some(strips)).rulers(text, text).show(ui, |_, _| {});
        if let Some(rulers) = shown.output.rulers {
            seen.set(rulers.content_rect());
        }
    });
    fixture.root_value(RulerNumbers::Upright).room(room);
    fixture.settle();
    let content = content.get();
    let left: Vec<(Rect, String)> = fixture
        .texts()
        .iter()
        .filter(|run| run.rect.min.x < content.min.x && run.rect.min.y >= content.min.y)
        .map(|run| (run.rect, run.text.clone()))
        .collect();
    assert!(left.iter().any(|(_, label)| label.len() == 3), "the left strip labels rows in the hundreds: {left:?}");
    for (run, label) in left.iter().filter(|(_, label)| label.len() <= 3) {
        assert!(run.max.x <= content.min.x + 0.5, "the upright {label:?} at {run:?} runs past the strip's edge at {}", content.min.x);
    }
}

/// How far past the canvas the tool's fill and the marquee reach.
const PAST: f32 = 60.0;

/// A tool that paints past the canvas's rect.
struct Overpaint;

impl CanvasTool for Overpaint {
    fn press(&mut self, _: &ToolPointer, _: &mut ToolContext<'_>) -> ToolAction {
        ToolAction::Claimed
    }

    fn drag(&mut self, _: &ToolPointer, _: &mut ToolContext<'_>) {}

    fn release(&mut self, _: &ToolPointer, _: &mut ToolContext<'_>) {}

    fn cancel(&mut self, _: CancelReason, _: &mut ToolContext<'_>) {}

    fn paint(&self, draw: &Draw<'_>, cx: &ToolContext<'_>) {
        draw.fill(&PaintShape::Rect(cx.rect.expand(PAST), CornerRadius::ZERO), StyleColor(Color32::RED));
    }

    fn command_form(&self) -> ToolPath {
        ToolPath::Command("the Select Area... command")
    }
}

// With rulers on, what the body shows (the tool's paint and a canvas control) is clipped to the view inside the
// strips; the rulers keep the canvas rect.
#[trial]
fn with_rulers_on_the_tool_and_a_canvas_control_paint_inside_the_view_and_the_rulers_keep_the_canvas() {
    let zero = Rc::new(RefCell::new(Point::ZERO));
    let view = |room: Rect| CanvasView::new(room, Point::new(f64::from(room.center().x), f64::from(room.center().y)), 1.0);
    let snap = Snap::new(std::sync::Arc::new(SnapTargets::new()), SnapOptions::default());
    let mut fixture = ToolFixture::with_rulers("Document", Overpaint, view, snap, zero, |ui, body| {
        let pages = [PageFrame::new(DocRect::new(-f64::from(PAST), -f64::from(PAST), 500.0 + f64::from(PAST), 400.0 + f64::from(PAST)))];
        let _ = Pasteboard::new("Pasteboard", &pages).show_at(ui, body.rect);
    });
    fixture.fixture().room(Vec2::new(500.0, 400.0)).settle();
    let canvas = fixture.canvas().rect;
    let shapes = fixture.fixture().frame_clipped_shapes();
    let past = |shape: &Shape| {
        let bounds = shape.visual_bounding_rect();
        bounds.is_finite() && !canvas.expand(PAST / 2.0).contains_rect(bounds)
    };
    let overflowing: Vec<&(Rect, Shape)> = shapes.iter().filter(|(_, shape)| past(shape)).collect();
    // The tool's fill and the marquee's outline reach past the canvas; the strips and the surface do not.
    assert!(overflowing.len() >= 2, "the tool and the pasteboard paint past the canvas: {overflowing:?}");
    // The view starts where the strips end: the top strip is as thick as the view's clip lies below the canvas's top.
    let thickness = overflowing.iter().map(|(clip, _)| clip.min.y - canvas.min.y).fold(f32::INFINITY, f32::min);
    for (clip, shape) in overflowing {
        assert!(
            clip.min.x > canvas.min.x && clip.min.y > canvas.min.y && canvas.contains_rect(*clip),
            "past the canvas, a shape paints inside the view, past the strips: clip {clip:?} in {canvas:?} for {shape:?}"
        );
    }
    // The canvas's own surface spans the whole rect, so only a shape inside the top strip, under the canvas's rect as
    // its clip, comes from the rulers.
    let strip = Rect::from_min_max(canvas.min, egui::pos2(canvas.max.x, canvas.min.y + thickness));
    let strips_keep_the_canvas = shapes.iter().any(|(clip, shape)| {
        let bounds = shape.visual_bounding_rect();
        bounds.is_finite() && bounds.width() > 0.0 && strip.expand(1.0).contains_rect(bounds) && clip.contains_rect(strip)
    });
    assert!(strips_keep_the_canvas, "the rulers paint inside the top strip under the canvas's rect: {strip:?} in {shapes:?}");
}

/// The units menu names each unit as a list of units does ("Points", "Millimetres"), not by the symbol a number
/// carries ("pt", "mm").
#[trial]
fn the_units_menu_names_each_unit() {
    const UNITS: [UnitKind; 4] = [UnitKind::Points, UnitKind::Picas, UnitKind::Inches, UnitKind::Millimetres];
    let zero = Rc::new(RefCell::new(Point::ZERO));
    let shown_zero = Rc::clone(&zero);
    let room = Rc::new(Cell::new(Rect::NOTHING));
    let shown_room = Rc::clone(&room);
    let mut fixture = Fixture::new(move |ui| {
        let at = ui.available_rect_before_wrap();
        shown_room.set(at);
        let view = CanvasView::new(at, Point::new(f64::from(at.center().x), f64::from(at.center().y)), 1.0);
        let mut zero = shown_zero.borrow_mut();
        let _ =
            Canvas::new("Document").view(view).with_rulers(Some(Rulers::new("Rulers", Bind::bound(&mut *zero)).units(&UNITS))).show(ui, |_, _| {});
    });
    fixture.room(Vec2::new(500.0, 400.0)).settle();
    let at = egui::pos2(room.get().center().x, room.get().min.y + 4.0);
    fixture.frame(vec![craft_ui::testing::pointer::moved(at)]);
    fixture.frame(vec![craft_ui::testing::pointer::secondary(at, true)]);
    fixture.frame(vec![craft_ui::testing::pointer::secondary(at, false)]);
    fixture.settle();
    assert!(fixture.by_label("Reset Zero Point").is_some(), "the units menu is open");
    for (name, symbol) in [("Points", "pt"), ("Picas", "pica"), ("Inches", "in"), ("Millimetres", "mm")] {
        assert!(fixture.by_label(name).is_some(), "the menu lists {name}");
        assert!(fixture.by_label(symbol).is_none(), "no row reads {symbol}");
    }
}

/// A ruler counting Feet & Inches checks the Feet & Inches row of the units menu, not the Feet row beside it, and
/// picking Feet & Inches reports that unit rather than Feet.
#[trial]
fn the_units_menu_tells_feet_and_inches_from_feet() {
    const UNITS: [UnitKind; 3] = [UnitKind::Inches, UnitKind::Feet, UnitKind::FeetInches];
    let text = RulerText::new(RulerUnits::new(1.0 / 864.0, Ticks::decimal(false)), UnitKind::FeetInches);
    let zero = Rc::new(RefCell::new(Point::ZERO));
    let shown_zero = Rc::clone(&zero);
    let room = Rc::new(Cell::new(Rect::NOTHING));
    let shown_room = Rc::clone(&room);
    let picked = Rc::new(Cell::new(None));
    let seen = Rc::clone(&picked);
    let mut fixture = Fixture::new(move |ui| {
        let at = ui.available_rect_before_wrap();
        shown_room.set(at);
        let view = CanvasView::new(at, Point::new(f64::from(at.center().x), f64::from(at.center().y)), 1.0);
        let mut zero = shown_zero.borrow_mut();
        let rulers = Rulers::new("Rulers", Bind::bound(&mut *zero)).units(&UNITS);
        let shown = Canvas::new("Document").view(view).with_rulers(Some(rulers)).rulers(text, text).show(ui, |_, _| {});
        if let Some(kind) = shown.output.rulers.and_then(|rulers| rulers.unit_picked) {
            seen.set(Some(kind));
        }
    });
    fixture.room(Vec2::new(500.0, 400.0)).settle();
    let at = egui::pos2(room.get().center().x, room.get().min.y + 4.0);
    fixture.frame(vec![craft_ui::testing::pointer::moved(at)]);
    fixture.frame(vec![craft_ui::testing::pointer::secondary(at, true)]);
    fixture.frame(vec![craft_ui::testing::pointer::secondary(at, false)]);
    fixture.settle();
    let feet_inches = fixture.by_label("Feet & Inches").expect("the menu lists Feet & Inches");
    let feet = fixture.by_label("Feet").expect("the menu lists Feet");
    assert_eq!(fixture.tree().toggled_of(feet_inches.node), Some(Mixed::Same(true)), "the ruler's unit is checked");
    assert_ne!(fixture.tree().toggled_of(feet.node), Some(Mixed::Same(true)), "Feet is not checked for a Feet & Inches ruler");
    fixture.click(&feet_inches).settle();
    assert_eq!(picked.get(), Some(UnitKind::FeetInches), "the pick names Feet & Inches");
}

/// A drag of the rulers' corner with one move past the drag threshold, released there, moves the zero point to where it
/// was released: the drag proposes its landing at its start and at its release, not only on the moves between.
#[trial]
fn a_corner_drag_of_one_move_lands_the_zero_point() {
    let zero = Rc::new(RefCell::new(Point::ZERO));
    let view = |room: Rect| CanvasView::new(room, Point::new(f64::from(room.center().x), f64::from(room.center().y)), 1.0);
    let snap = Snap::new(std::sync::Arc::new(SnapTargets::new()), SnapOptions::default());
    let mut fixture = ToolFixture::with_rulers("Document", Overpaint, view, snap, zero.clone(), |_, _| {});
    fixture.fixture().room(Vec2::new(500.0, 400.0)).settle();
    let canvas = fixture.canvas().rect;
    let (from, to) = (canvas.min + Vec2::splat(4.0), canvas.center());
    let fixture = fixture.fixture();
    fixture.frame(vec![craft_ui::testing::pointer::moved(from)]);
    fixture.frame(vec![craft_ui::testing::pointer::press(from)]);
    fixture.frame(vec![craft_ui::testing::pointer::moved(to)]);
    fixture.frame(vec![craft_ui::testing::pointer::release(to)]);
    fixture.settle();
    assert_ne!(*zero.borrow(), Point::ZERO, "the zero point lands where the one-move drag released");
}

/// A host that moves the zero point under a corner drag cancels the drag's edit while the press goes on; the release
/// that follows lands nothing, so the host's zero point stays.
#[trial]
fn a_corner_drag_the_host_cancelled_lands_nothing_at_its_release() {
    let zero = Rc::new(RefCell::new(Point::ZERO));
    let view = |room: Rect| CanvasView::new(room, Point::new(f64::from(room.center().x), f64::from(room.center().y)), 1.0);
    let snap = Snap::new(std::sync::Arc::new(SnapTargets::new()), SnapOptions::default());
    let mut fixture = ToolFixture::with_rulers("Document", Overpaint, view, snap, zero.clone(), |_, _| {});
    fixture.fixture().room(Vec2::new(500.0, 400.0)).settle();
    let canvas = fixture.canvas().rect;
    let (from, to) = (canvas.min + Vec2::splat(4.0), canvas.center());
    let fixture = fixture.fixture();
    fixture.frame(vec![craft_ui::testing::pointer::moved(from)]);
    fixture.frame(vec![craft_ui::testing::pointer::press(from)]);
    fixture.frame(vec![craft_ui::testing::pointer::moved(to)]);
    fixture.settle();
    let dragged = *zero.borrow();
    assert_ne!(dragged, Point::ZERO, "the drag moves the zero point");
    let host = Point::new(-dragged.x, -dragged.y);
    *zero.borrow_mut() = host;
    fixture.frame(vec![craft_ui::testing::pointer::moved(to + Vec2::splat(10.0))]);
    fixture.frame(vec![craft_ui::testing::pointer::release(to + Vec2::splat(10.0))]);
    fixture.settle();
    assert_eq!(*zero.borrow(), host, "the release after the host's change leaves the zero point where the host put it");
}

/// How far [`offset_canvas`]'s own snapping moves the zero point, in document units, off the rulers' ticks; the view
/// shows them at 100%.
const SNAPPED_BY: Vec2 = Vec2::new(37.25, 28.75);

/// A canvas whose rulers edit `zero` and snap it [`SNAPPED_BY`] off where it would land, with the canvas's rect and how
/// often that snapping was asked.
fn offset_canvas(zero: &Rc<RefCell<Point>>) -> (Fixture, Rect, Rc<Cell<usize>>) {
    let (rect, asked) = (Rc::new(Cell::new(Rect::NOTHING)), Rc::new(Cell::new(0)));
    let (shown_zero, shown_rect, count) = (Rc::clone(zero), Rc::clone(&rect), Rc::clone(&asked));
    let mut fixture = Fixture::new(move |ui| {
        let room = ui.available_rect_before_wrap();
        shown_rect.set(room);
        let view = CanvasView::new(room, Point::new(f64::from(room.center().x), f64::from(room.center().y)), 1.0);
        let snap = |at: Point, _: &CanvasView| {
            count.set(count.get() + 1);
            Point::new(at.x + f64::from(SNAPPED_BY.x), at.y + f64::from(SNAPPED_BY.y))
        };
        let mut zero = shown_zero.borrow_mut();
        let rulers = Rulers::new("Rulers", Bind::bound(&mut *zero)).origin_snap(&snap);
        Canvas::new("Document").view(view).with_rulers(Some(rulers)).show(ui, |_, _| {});
    });
    fixture.room(Vec2::new(500.0, 400.0)).settle();
    (fixture, rect.get(), asked)
}

/// The app's own snapping moves the cross hairs in the pass that moves the pointer, and the release lands on the point
/// they show. Over the corner the zero point is back at its start and the snapping is not asked.
#[trial]
fn the_apps_origin_snap_moves_the_cross_hairs_and_the_landing() {
    let zero = Rc::new(RefCell::new(Point::ZERO));
    let (mut fixture, canvas, asked) = offset_canvas(&zero);
    let (from, to) = (canvas.min + Vec2::splat(4.0), canvas.center());
    fixture.frame(vec![craft_ui::testing::pointer::moved(from)]);
    fixture.frame(vec![craft_ui::testing::pointer::press(from)]);
    assert_eq!(asked.get(), 0, "a press is no drag");
    let lines: Vec<[Pos2; 2]> = fixture
        .frame_shapes_with(vec![craft_ui::testing::pointer::moved(to)])
        .iter()
        .filter_map(|shape| match shape {
            Shape::LineSegment { points, .. } => Some(*points),
            Shape::Path(path) => <[Pos2; 2]>::try_from(path.points.as_slice()).ok(),
            _ => None,
        })
        .collect();
    let upright = |x: f32| lines.iter().any(|[a, b]| (a.x - x).abs() < 1.0 && (b.x - x).abs() < 1.0 && (a.y - b.y).abs() > canvas.height() / 2.0);
    let level = |y: f32| lines.iter().any(|[a, b]| (a.y - y).abs() < 1.0 && (b.y - y).abs() < 1.0 && (a.x - b.x).abs() > canvas.width() / 2.0);
    let snapped = to + SNAPPED_BY;
    assert!(upright(snapped.x) && level(snapped.y), "the cross hairs meet at the snapped point: {lines:?}");
    assert!(!upright(to.x) && !level(to.y), "none stays at the pointer: {lines:?}");
    let shown = *zero.borrow();

    let before = asked.get();
    fixture.frame(vec![craft_ui::testing::pointer::moved(from)]);
    assert_eq!((*zero.borrow(), asked.get()), (Point::ZERO, before), "over the corner the zero point is back at its start");
    fixture.frame(vec![craft_ui::testing::pointer::moved(to)]);
    fixture.frame(vec![craft_ui::testing::pointer::release(to)]);
    fixture.settle();
    assert_ne!(shown, Point::ZERO);
    assert_eq!(*zero.borrow(), shown, "the release lands where the cross hairs met");
}

/// A snap point whose screen position is infinite leaves the zero point at the same landing as a drag without it.
#[trial]
fn the_apps_origin_snap_is_ignored_when_the_screen_position_is_infinite() {
    let drag_landing = |with_snap: bool| {
        let (zero, rect) = (Rc::new(RefCell::new(Point::ZERO)), Rc::new(Cell::new(Rect::NOTHING)));
        let (shown_zero, shown_rect) = (Rc::clone(&zero), Rc::clone(&rect));
        let mut fixture = Fixture::new(move |ui| {
            let room = ui.available_rect_before_wrap();
            shown_rect.set(room);
            let view = CanvasView::new(room, Point::new(f64::from(room.center().x), f64::from(room.center().y)), 1.0);
            let snap = |_: Point, _: &CanvasView| Point::new(1e40, 0.0);
            let mut zero = shown_zero.borrow_mut();
            let rulers = Rulers::new("Rulers", Bind::bound(&mut *zero));
            let rulers = if with_snap { rulers.origin_snap(&snap) } else { rulers };
            Canvas::new("Document").view(view).with_rulers(Some(rulers)).show(ui, |_, _| {});
        });
        fixture.room(Vec2::new(500.0, 400.0)).settle();
        let canvas = rect.get();
        let (from, to) = (canvas.min + Vec2::splat(4.0), canvas.center());
        fixture.frame(vec![craft_ui::testing::pointer::moved(from)]);
        fixture.frame(vec![craft_ui::testing::pointer::press(from)]);
        fixture.frame(vec![craft_ui::testing::pointer::moved(to)]);
        fixture.frame(vec![craft_ui::testing::pointer::release(to)]);
        fixture.settle();
        *zero.borrow()
    };
    let unsnapped = drag_landing(false);
    assert_ne!(unsnapped, Point::ZERO, "the drag moves the zero point");
    assert_eq!(drag_landing(true), unsnapped, "the release lands where it would without the app's snapping");
}

/// Where a corner drag with Shift held lands the zero point, `by` off the canvas's middle first when given and then
/// released in the middle.
fn shift_drag_landing(by: Option<Vec2>) -> Point {
    let zero = Rc::new(RefCell::new(Point::ZERO));
    let (mut fixture, canvas, _) = offset_canvas(&zero);
    let (from, to) = (canvas.min + Vec2::splat(4.0), canvas.center());
    fixture.hold(egui::Modifiers::SHIFT);
    fixture.frame(vec![craft_ui::testing::pointer::moved(from)]);
    fixture.frame_held(vec![craft_ui::testing::pointer::press(from)]);
    for at in by.map(|by| to + by).into_iter().chain([to]) {
        fixture.frame(vec![craft_ui::testing::pointer::moved(at)]);
    }
    // The release has Shift too: without it the zero point lands at the pointer, whatever the ticks counted from.
    fixture.frame_held(vec![craft_ui::testing::pointer::release(to)]);
    fixture.settle();
    *zero.borrow()
}

/// Shift counts the ticks from where the drag began, so a zero point the app snapped off them on the way does not move
/// the later ones.
#[trial]
fn shift_keeps_its_ticks_after_the_apps_origin_snap_moved_the_zero_point() {
    let straight = shift_drag_landing(None);
    assert_ne!(straight, Point::ZERO);
    assert_eq!(shift_drag_landing(Some(Vec2::new(60.0, 20.0))), straight);
}

/// An arrow key on the focused corner moves one coordinate of the zero point; the other keeps the exact value a snap
/// gave it.
#[trial]
fn an_arrow_key_keeps_the_zero_points_other_coordinate_exact() {
    let zero = Rc::new(RefCell::new(Point::new(10.0, 12.3456)));
    let (mut fixture, canvas, _) = offset_canvas(&zero);
    fixture.click_at(canvas.min + Vec2::splat(4.0)).settle();
    fixture.key(egui::Key::ArrowRight, egui::Modifiers::NONE).settle();
    assert_eq!(*zero.borrow(), Point::new(11.0, 12.3456));
    *zero.borrow_mut() = Point::new(10.0004, 12.0);
    fixture.settle();
    fixture.key(egui::Key::ArrowDown, egui::Modifiers::NONE).settle();
    assert_eq!(*zero.borrow(), Point::new(10.0004, 13.0));
}

/// The app's snapping gets the view on screen: in the pass a pinch zooms during the drag, the zoomed one.
#[trial]
fn the_apps_origin_snap_gets_the_view_a_pinch_zoomed_in_the_same_pass() {
    let view = Rc::new(Cell::new(CanvasView::new(Rect::ZERO, Point::new(1500.0, 1000.0), 1.0)));
    let (zero, asked) = (Rc::new(RefCell::new(Point::ZERO)), Rc::new(RefCell::new(Vec::new())));
    let (shown_view, shown_zero, zooms) = (Rc::clone(&view), Rc::clone(&zero), Rc::clone(&asked));
    let mut fixture = Fixture::new(move |ui| {
        let mut given = shown_view.get();
        given.rect = ui.available_rect_before_wrap();
        let snap = |at: Point, view: &CanvasView| {
            zooms.borrow_mut().push(view.zoom);
            at
        };
        let mut zero = shown_zero.borrow_mut();
        let rulers = Rulers::new("Rulers", Bind::bound(&mut *zero)).origin_snap(&snap);
        let shown = Canvas::new("Document").document(Size::new(3000.0, 2000.0)).view(given).with_rulers(Some(rulers)).show(ui, |_, _| {});
        shown_view.set(shown.output.view.unwrap_or(given));
    });
    fixture.room(Vec2::new(500.0, 400.0)).settle();
    let to = view.get().rect.center();
    // The corner's middle: the view starts inside the rulers, and the room starts at the window's corner.
    let from = (view.get().rect.min.to_vec2() / 2.0).to_pos2();
    fixture.frame(vec![craft_ui::testing::pointer::moved(from)]);
    fixture.frame(vec![craft_ui::testing::pointer::press(from)]);
    fixture.frame(vec![craft_ui::testing::pointer::moved(to)]);
    let before = view.get().zoom;
    assert!(!asked.borrow().is_empty(), "the running drag asked");
    asked.borrow_mut().clear();
    fixture.frame(vec![egui::Event::Zoom(1.5)]);
    let zoomed = view.get().zoom;
    assert!(zoomed > before * 1.4, "the pinch zooms during the drag: {before} -> {zoomed}");
    let asked = asked.borrow();
    assert!(!asked.is_empty() && asked.iter().all(|zoom| (zoom - zoomed).abs() < 1e-9), "{asked:?} instead of {zoomed}");
}

/// A drag whose edit the host cancelled asks the app's snapping no more, so nothing the app shows for it stays.
#[trial]
fn a_cancelled_corner_drag_does_not_ask_the_apps_origin_snap() {
    let zero = Rc::new(RefCell::new(Point::ZERO));
    let (mut fixture, canvas, asked) = offset_canvas(&zero);
    let (from, to) = (canvas.min + Vec2::splat(4.0), canvas.center());
    fixture.frame(vec![craft_ui::testing::pointer::moved(from)]);
    fixture.frame(vec![craft_ui::testing::pointer::press(from)]);
    fixture.frame(vec![craft_ui::testing::pointer::moved(to)]);
    fixture.settle();
    let host = Point::new(-5.0, -5.0);
    *zero.borrow_mut() = host;
    // The pass that finds the host's change cancels the edit.
    fixture.frame(vec![]);
    let before = asked.get();
    assert_ne!(before, 0, "the running drag asked");
    fixture.frame(vec![craft_ui::testing::pointer::moved(to + Vec2::splat(10.0))]);
    fixture.frame(vec![craft_ui::testing::pointer::release(to + Vec2::splat(10.0))]);
    fixture.settle();
    assert_eq!(asked.get(), before, "the cancelled drag does not");
    assert_eq!(*zero.borrow(), host);
}

/// The strokes of the vertical cross hair that a corner drag shows in `mode` and `contrast`, in paint order, and the
/// colour of the pasteboard under them.
fn cross_hair_strokes(mode: craft_theme::Mode, contrast: craft_theme::Contrast) -> (Vec<Color32>, craft_theme::Rgba) {
    let zero = Rc::new(RefCell::new(Point::ZERO));
    let view = |room: Rect| CanvasView::new(room, Point::new(f64::from(room.center().x), f64::from(room.center().y)), 1.0);
    let snap = Snap::new(std::sync::Arc::new(SnapTargets::new()), SnapOptions::default());
    let mut fixture = ToolFixture::with_rulers("Document", Overpaint, view, snap, zero, |_, _| {});
    fixture.fixture().theme(mode, contrast).room(Vec2::new(500.0, 400.0)).settle();
    let canvas = fixture.canvas().rect;
    let (from, to) = (canvas.min + Vec2::splat(4.0), canvas.center());
    let fixture = fixture.fixture();
    fixture.frame(vec![craft_ui::testing::pointer::moved(from)]);
    fixture.frame(vec![craft_ui::testing::pointer::press(from)]);
    fixture.frame(vec![craft_ui::testing::pointer::moved(to)]);
    let shapes = fixture.frame_shapes();
    let vertical = |points: &[Pos2]| {
        points.len() == 2
            && (points[0].x - to.x).abs() < 1.0
            && (points[1].x - to.x).abs() < 1.0
            && (points[0].y - points[1].y).abs() > canvas.height() / 2.0
    };
    let strokes = shapes
        .iter()
        .filter_map(|shape| match shape {
            Shape::LineSegment { points, stroke } if vertical(points) => Some(stroke.color),
            Shape::Path(path) if vertical(&path.points) => match path.stroke.color {
                egui::epaint::ColorMode::Solid(color) => Some(color),
                _ => None,
            },
            _ => None,
        })
        .collect();
    let pasteboard = craft_ui::testing::style::tokens(mode, contrast).color.surface.canvas;
    (strokes, pasteboard)
}

/// The rulers' corner marks the draggable zero point with a "+": a level and an upright line, each centred in the
/// corner and inside it.
#[trial]
fn the_ruler_corner_marks_the_zero_point_with_a_plus() {
    let room = Vec2::new(800.0, 600.0);
    let view = CanvasView::new(Rect::from_min_size(Pos2::ZERO, room), Point::new(400.0, 300.0), 1.0);
    let text = RulerText::new(RulerUnits::pixels(), UnitKind::Pixels);
    let mut zero = Point::ZERO;
    let mut fixture = Fixture::new(move |ui| {
        let strips = Rulers::new("Rulers", Bind::bound(&mut zero));
        let _ = Canvas::new("Document").view(view).with_rulers(Some(strips)).rulers(text, text).show(ui, |_, _| {});
    });
    fixture.room(room);
    fixture.settle();
    let corner = fixture.by_label("Ruler origin").expect("the rulers' corner").rect;
    let lines: Vec<[Pos2; 2]> = fixture
        .frame_shapes()
        .iter()
        .filter_map(|shape| match shape {
            Shape::LineSegment { points, .. } => Some(*points),
            Shape::Path(path) if path.points.len() == 2 => Some([path.points[0], path.points[1]]),
            _ => None,
        })
        .filter(|[a, b]| corner.contains(*a) && corner.contains(*b))
        .collect();
    // The pointer marker crosses the whole corner under its fill; the plus is shorter than the corner's side.
    let mark = |length: f32| length > 1.0 && length < corner.width() * 0.75;
    let centred = |a: Pos2, b: Pos2| ((a + b.to_vec2()) / 2.0 - corner.center()).length() < 1.0;
    let level = lines.iter().any(|[a, b]| (a.y - b.y).abs() < 0.01 && mark((a.x - b.x).abs()) && centred(*a, *b));
    let upright = lines.iter().any(|[a, b]| (a.x - b.x).abs() < 0.01 && mark((a.y - b.y).abs()) && centred(*a, *b));
    assert!(level && upright, "the corner {corner:?} shows a centred plus: lines {lines:?}");
}

/// With artboards hidden the paper fills the canvas, so the zero point's cross hairs cross the paper as well as the
/// pasteboard and dark art. Over each, the top line contrasts with what lies under it (the strokes below it over the
/// backdrop) by the minimum the theme sets for overlay strokes on their halo: 3 to 1, and 4.5 to 1 in high contrast.
#[trial]
fn the_zero_point_cross_hairs_contrast_with_the_paper_and_the_pasteboard() {
    use craft_theme::{Contrast, Mode, Rgba, contrast_ratio, over};
    let rgba = |color: Color32| Rgba(color.to_srgba_unmultiplied());
    for mode in [Mode::Light, Mode::Dark] {
        for contrast in [Contrast::Standard, Contrast::High] {
            let (strokes, pasteboard) = cross_hair_strokes(mode, contrast);
            let Some((line, under)) = strokes.split_last() else {
                panic!("{mode:?} {contrast:?}: a corner drag shows a vertical cross hair");
            };
            let min = if contrast == Contrast::High { 4.5 } else { 3.0 };
            for (name, backdrop) in [("the paper", Rgba::WHITE), ("dark art", Rgba::BLACK), ("the pasteboard", pasteboard)] {
                let below = under.iter().fold(backdrop, |bg, stroke| over(rgba(*stroke), bg));
                let ratio = contrast_ratio(over(rgba(*line), below), below);
                assert!(ratio >= min, "{mode:?} {contrast:?}: the cross hair over {name} contrasts {ratio:.2} to 1, needs {min}");
            }
        }
    }
}

/// A right-click on a ruler strip or on the corner is the rulers': they report the part, for their units menu, and
/// the tool host under them asks for no menu of its own.
#[trial]
fn a_right_click_on_a_ruler_is_the_rulers_not_the_tools() {
    use craft_ui::canvas::{RulerPart, ToolHost, tool_pass};
    let zero = Rc::new(RefCell::new(Point::ZERO));
    let asked: Rc<RefCell<(Option<RulerPart>, bool)>> = Rc::new(RefCell::new((None, false)));
    let (shown_zero, seen) = (Rc::clone(&zero), Rc::clone(&asked));
    let room = Rc::new(Cell::new(Rect::NOTHING));
    let shown_room = Rc::clone(&room);
    let tool = RefCell::new(Overpaint);
    let mut fixture = Fixture::new(move |ui| {
        let at = ui.available_rect_before_wrap();
        shown_room.set(at);
        let view = CanvasView::new(at, Point::new(f64::from(at.center().x), f64::from(at.center().y)), 1.0);
        let mut zero = shown_zero.borrow_mut();
        let mut host_asked = false;
        let canvas = Canvas::new("Document").view(view).with_rulers(Some(Rulers::new("Rulers", Bind::bound(&mut *zero)))).show(ui, |ui, body| {
            if let Some(pass) = tool_pass(&body.env) {
                host_asked = ToolHost::new().run(ui, &pass, &mut *tool.borrow_mut()).context.is_some();
            }
        });
        let mut seen = seen.borrow_mut();
        seen.0 = seen.0.or(canvas.output.rulers.as_ref().and_then(|rulers| rulers.context));
        seen.1 |= host_asked;
    });
    fixture.room(Vec2::new(500.0, 400.0)).settle();
    let mut right_click = |at: Pos2| {
        *asked.borrow_mut() = (None, false);
        fixture.frame(vec![craft_ui::testing::pointer::moved(at)]);
        fixture.frame(vec![craft_ui::testing::pointer::secondary(at, true)]);
        fixture.frame(vec![craft_ui::testing::pointer::secondary(at, false)]);
        fixture.settle();
        *asked.borrow()
    };
    let canvas = room.get();
    assert_eq!(right_click(egui::pos2(canvas.center().x, canvas.min.y + 4.0)), (Some(RulerPart::Horizontal), false), "the top strip");
    assert_eq!(right_click(canvas.min + Vec2::splat(4.0)), (Some(RulerPart::Corner), false), "the corner, its zero point unlocked");
}

use craft_ui::canvas::RulerPart;

/// Rulers on a canvas over a tool, built by `make`. Returns the fixture, the canvas's rect, and what the last right
/// click asked for: the rulers' context part and whether the tool was asked.
type Asked = Rc<RefCell<(Option<RulerPart>, bool)>>;

/// A component to watch, and whether it has made a context request since the watch began: one it leaves for the
/// containers around it to read.
type Watched = Rc<(Cell<Option<egui::Id>>, Cell<bool>)>;

fn rulers_over_a_tool(make: fn(Rulers<'_>) -> Rulers<'_>) -> (Fixture, Rect, Asked, Watched) {
    use craft_ui::canvas::{ToolHost, tool_pass};
    const UNITS: [UnitKind; 2] = [UnitKind::Pixels, UnitKind::Inches];
    let zero = Rc::new(RefCell::new(Point::ZERO));
    let asked: Asked = Rc::new(RefCell::new((None, false)));
    let (shown_zero, seen) = (Rc::clone(&zero), Rc::clone(&asked));
    let watched: Watched = Rc::new((Cell::new(None), Cell::new(false)));
    let watch = Rc::clone(&watched);
    let room = Rc::new(Cell::new(Rect::NOTHING));
    let shown_room = Rc::clone(&room);
    let tool = RefCell::new(Overpaint);
    let mut fixture = Fixture::new(move |ui| {
        let at = ui.available_rect_before_wrap();
        shown_room.set(at);
        let view = CanvasView::new(at, Point::new(f64::from(at.center().x), f64::from(at.center().y)), 1.0);
        let mut zero = shown_zero.borrow_mut();
        let mut host_asked = false;
        let rulers = make(Rulers::new("Rulers", Bind::bound(&mut *zero)).units(&UNITS));
        let canvas = Canvas::new("Document").view(view).with_rulers(Some(rulers)).show(ui, |ui, body| {
            if let Some(pass) = tool_pass(&body.env) {
                host_asked = ToolHost::new().run(ui, &pass, &mut *tool.borrow_mut()).context.is_some();
            }
        });
        let mut seen = seen.borrow_mut();
        seen.0 = seen.0.or(canvas.output.rulers.as_ref().and_then(|rulers| rulers.context));
        seen.1 |= host_asked;
        if let Some(id) = watch.0.get() {
            watch.1.set(watch.1.get() || craft_ui::testing::focus::context_request(ui.ctx(), id).is_some());
        }
    });
    fixture.room(Vec2::new(500.0, 400.0)).settle();
    let rect = room.get();
    (fixture, rect, asked, watched)
}

/// Right-clicks at `at` and reports what it asked for and whether the units menu opened.
fn right_click_at(fixture: &mut Fixture, asked: &Asked, at: Pos2) -> ((Option<RulerPart>, bool), bool) {
    *asked.borrow_mut() = (None, false);
    fixture.frame(vec![craft_ui::testing::pointer::moved(at)]);
    fixture.frame(vec![craft_ui::testing::pointer::secondary(at, true)]);
    fixture.frame(vec![craft_ui::testing::pointer::secondary(at, false)]);
    fixture.settle();
    let opened = fixture.by_label("Reset Zero Point").is_some();
    fixture.key(egui::Key::Escape, egui::Modifiers::NONE).settle();
    (*asked.borrow(), opened)
}

/// With the corner's menu off, a right click on the corner opens nothing and reaches nothing beneath it, and the Menu
/// key or Shift+F10 on the focused corner opens nothing and asks nothing of the containers around it, while a right
/// click on either strip still opens the units menu.
#[trial]
fn without_the_corner_menu_a_right_click_on_the_corner_opens_nothing() {
    let (mut fixture, canvas, asked, watched) = rulers_over_a_tool(|rulers| rulers.corner_menu(false));
    let corner = canvas.min + Vec2::splat(4.0);
    assert_eq!(right_click_at(&mut fixture, &asked, corner), ((None, false), false), "the corner opens no menu and the tool is not asked");
    let top = egui::pos2(canvas.center().x, canvas.min.y + 4.0);
    assert_eq!(right_click_at(&mut fixture, &asked, top), ((Some(RulerPart::Horizontal), false), true), "the top strip keeps its menu");
    let left = egui::pos2(canvas.min.x + 4.0, canvas.center().y);
    assert_eq!(right_click_at(&mut fixture, &asked, left), ((Some(RulerPart::Vertical), false), true), "the left strip keeps its menu");
    for (key, mods) in [(egui::Key::F10, egui::Modifiers::SHIFT), (egui::Key::Menu, egui::Modifiers::NONE)] {
        let keyed = menu_key_at(&mut fixture, &asked, &watched, corner, key, mods);
        assert_eq!(keyed, ((None, false), false, false), "{key:?} on the corner opens nothing and leaves no request");
    }

    let (mut fixture, canvas, asked, watched) = rulers_over_a_tool(|rulers| rulers);
    let corner = canvas.min + Vec2::splat(4.0);
    assert_eq!(right_click_at(&mut fixture, &asked, corner), ((Some(RulerPart::Corner), false), true), "by default the corner opens the menu");
    let keyed = menu_key_at(&mut fixture, &asked, &watched, corner, egui::Key::F10, egui::Modifiers::SHIFT);
    assert_eq!((keyed.0, keyed.1), ((Some(RulerPart::Corner), false), true), "by default Shift+F10 on the corner opens the menu");
    // The strips are pointer-only, so the part to compare with is a guide: a focusable part that opens its own menu
    // from the key in the same way.
    let (mut guided, on_guide, asked, watched) = a_guide_on_a_canvas();
    let guide = menu_key_at(&mut guided, &asked, &watched, on_guide, egui::Key::F10, egui::Modifiers::SHIFT);
    assert_eq!(keyed.2, guide.2, "by default the corner leaves a context request just as a guide does when its menu opens from the key");
}

/// A canvas whose body shows one unlocked guide, a focusable part that opens its own menu, with what `menu_key_at`
/// reads, and a point on the guide.
fn a_guide_on_a_canvas() -> (Fixture, Pos2, Asked, Watched) {
    use craft_ui::canvas::{Guide, GuideKey};
    use craft_ui::canvas_controls::Guides;
    use craft_ui::contract::Props as _;
    use craft_ui::testing::tool_fixture;
    let guides = RefCell::new(vec![Guide::new(GuideKey::new(1), craft_behavior::Axis::Y, 200.0)]);
    let watched: Watched = Rc::new((Cell::new(None), Cell::new(false)));
    let watch = Rc::clone(&watched);
    let mut fixture = Fixture::new(move |ui| {
        let at = ui.available_rect_before_wrap();
        let view = CanvasView::new(at, Point::new(f64::from(at.center().x), f64::from(at.center().y)), 1.0);
        let id = tool_fixture::canvas_id("Document");
        let _ = Canvas::new("Document").id(id).document(tool_fixture::DOCUMENT).view(view).show(ui, |ui, body| {
            let _ = Guides::new("Guides", id, Bind::bound(&mut *guides.borrow_mut())).interactive(true).show_at(ui, body.rect);
        });
        if let Some(id) = watch.0.get() {
            watch.1.set(watch.1.get() || craft_ui::testing::focus::context_request(ui.ctx(), id).is_some());
        }
    });
    fixture.room(Vec2::new(500.0, 400.0)).settle();
    (fixture, egui::pos2(200.0, 300.0), Rc::new(RefCell::new((None, false))), watched)
}

/// Focuses the part of the rulers at `at` with a click, presses `key` with `mods`, and reports what it asked for,
/// whether the units menu opened, and whether the rulers left a context request for the containers around them.
fn menu_key_at(
    fixture: &mut Fixture,
    asked: &Asked,
    watched: &Watched,
    at: Pos2,
    key: egui::Key,
    mods: egui::Modifiers,
) -> ((Option<RulerPart>, bool), bool, bool) {
    fixture.click_at(at).settle();
    let (rulers, part) = fixture.focused_stop().expect("the click focuses the rulers");
    assert!(part.is_some(), "the click focuses a part of the rulers");
    *asked.borrow_mut() = (None, false);
    watched.0.set(Some(rulers));
    watched.1.set(false);
    fixture.key(key, mods).settle();
    watched.0.set(None);
    let opened = fixture.by_label("Reset Zero Point").is_some();
    fixture.key(egui::Key::Escape, egui::Modifiers::NONE).settle();
    (*asked.borrow(), opened, watched.1.get())
}

/// The pointer a hover at `at` settles on.
fn pointer_at(fixture: &mut Fixture, at: Pos2) -> Option<craft_behavior::Cursor> {
    fixture.frame(vec![craft_ui::testing::pointer::moved(at)]);
    fixture.settle();
    craft_ui::runtime::cursor::current(fixture.ctx())
}

/// With the arrow pointer, the pointer over either strip and over the corner is the default arrow; without it, each
/// shows its own pointer.
#[trial]
fn the_arrow_pointer_stays_the_default_arrow_over_the_strips_and_the_corner() {
    let (mut plain, canvas, ..) = rulers_over_a_tool(|rulers| rulers.arrow_pointer(true));
    let (mut shaped, ..) = rulers_over_a_tool(|rulers| rulers);
    let spots = [
        ("the corner", canvas.min + Vec2::splat(4.0)),
        ("the top strip", egui::pos2(canvas.center().x, canvas.min.y + 4.0)),
        ("the left strip", egui::pos2(canvas.min.x + 4.0, canvas.center().y)),
    ];
    for (name, at) in spots {
        assert_eq!(pointer_at(&mut plain, at), None, "{name} keeps the default arrow");
        assert!(pointer_at(&mut shaped, at).is_some(), "by default {name} shows its own pointer");
    }
}

/// With the double press guide off, a double press on a strip reports that strip once and places no guide, also when
/// its second press goes on as a drag; a double press on the corner reports nothing; a single press reports nothing and
/// a drag out of a strip still places a guide. By default a double press places a guide and reports no strip.
#[trial]
fn a_double_press_reports_its_strip_instead_of_a_guide_when_asked_to() {
    type Reported = Rc<RefCell<(Vec<RulerPart>, Vec<GesturePhase>)>>;
    /// `place` is what the app sets, `None` when it sets nothing.
    fn ruled(place: Option<bool>) -> (Fixture, Rect, Reported) {
        let reported: Reported = Rc::default();
        let seen = Rc::clone(&reported);
        let room = Rc::new(Cell::new(Rect::NOTHING));
        let shown_room = Rc::clone(&room);
        let zero = RefCell::new(Point::ZERO);
        let mut fixture = Fixture::new(move |ui| {
            let at = ui.available_rect_before_wrap();
            shown_room.set(at);
            let view = CanvasView::new(at, Point::new(f64::from(at.center().x), f64::from(at.center().y)), 1.0);
            let mut zero = zero.borrow_mut();
            let mut rulers = Rulers::new("Rulers", Bind::bound(&mut *zero));
            if let Some(place) = place {
                rulers = rulers.double_press_guide(place);
            }
            let canvas = Canvas::new("Document").view(view).with_rulers(Some(rulers)).show(ui, |_, _| {});
            if let Some(rulers) = &canvas.output.rulers {
                let mut seen = seen.borrow_mut();
                seen.0.extend(rulers.double_pressed);
                seen.1.extend(rulers.guide.map(|guide| guide.phase));
            }
        });
        fixture.room(Vec2::new(500.0, 400.0)).settle();
        let rect = room.get();
        (fixture, rect, reported)
    }
    let press = |fixture: &mut Fixture, at: Pos2, times: usize| {
        fixture.frame(vec![craft_ui::testing::pointer::moved(at)]);
        for _ in 0..times {
            fixture.frame(vec![craft_ui::testing::pointer::press(at)]);
            fixture.frame(vec![craft_ui::testing::pointer::release(at)]);
        }
        fixture.settle();
    };
    let spots = |canvas: Rect| {
        [
            (egui::pos2(canvas.center().x, canvas.min.y + 4.0), Some(RulerPart::Horizontal)),
            (egui::pos2(canvas.min.x + 4.0, canvas.center().y), Some(RulerPart::Vertical)),
            (canvas.min + Vec2::splat(4.0), None),
        ]
    };
    for index in 0..3 {
        let (mut fixture, canvas, reported) = ruled(Some(false));
        let (at, strip) = spots(canvas)[index];
        press(&mut fixture, at, 1);
        assert_eq!(*reported.borrow(), (vec![], vec![]), "a single press at {at:?} reports nothing");

        let (mut fixture, _, reported) = ruled(Some(false));
        press(&mut fixture, at, 2);
        assert_eq!(*reported.borrow(), (Vec::from_iter(strip), vec![]), "a double press at {at:?}");

        let (mut fixture, _, reported) = ruled(None);
        press(&mut fixture, at, 2);
        let placed = Vec::from_iter(strip.map(|_| GesturePhase::Commit));
        assert_eq!(*reported.borrow(), (vec![], placed), "a double press at {at:?} by default");
    }

    for presses in [1, 2] {
        let (mut fixture, canvas, reported) = ruled(Some(false));
        let (at, _) = spots(canvas)[0];
        fixture.frame(vec![craft_ui::testing::pointer::moved(at)]);
        if presses == 2 {
            fixture.frame(vec![craft_ui::testing::pointer::press(at)]);
            fixture.frame(vec![craft_ui::testing::pointer::release(at)]);
        }
        fixture.frame(vec![craft_ui::testing::pointer::press(at)]);
        for down in [40.0, 80.0] {
            fixture.frame(vec![craft_ui::testing::pointer::moved(at + Vec2::new(0.0, down))]);
        }
        fixture.frame(vec![craft_ui::testing::pointer::release(at + Vec2::new(0.0, 80.0))]);
        fixture.settle();
        let end = reported.borrow().1.last().copied();
        assert_eq!(end, (presses == 1).then_some(GesturePhase::Commit), "a drag from press {presses} places a guide only when it is the first");
    }
}

/// A press keeps the double press guide it began with: turning the option on while the button is down starts no guide
/// from a double press already reported, and turning it off mid-drag still ends the drag's guide, on a release and on
/// a cancel.
#[trial]
fn a_press_keeps_the_double_press_guide_it_began_with() {
    for (place, cancel) in [(false, false), (true, false), (true, true)] {
        let option = Rc::new(Cell::new(place));
        let phases: Rc<RefCell<Vec<GesturePhase>>> = Rc::default();
        let strips: Rc<Cell<usize>> = Rc::default();
        let room = Rc::new(Cell::new(Rect::NOTHING));
        let (asked, seen, reported, shown_room) = (Rc::clone(&option), Rc::clone(&phases), Rc::clone(&strips), Rc::clone(&room));
        let zero = RefCell::new(Point::ZERO);
        let mut fixture = Fixture::new(move |ui| {
            let at = ui.available_rect_before_wrap();
            shown_room.set(at);
            let view = CanvasView::new(at, Point::new(f64::from(at.center().x), f64::from(at.center().y)), 1.0);
            let mut zero = zero.borrow_mut();
            let rulers = Rulers::new("Rulers", Bind::bound(&mut *zero)).double_press_guide(asked.get());
            let canvas = Canvas::new("Document").view(view).with_rulers(Some(rulers)).show(ui, |_, _| {});
            if let Some(rulers) = &canvas.output.rulers {
                seen.borrow_mut().extend(rulers.guide.map(|guide| guide.phase));
                reported.set(reported.get() + usize::from(rulers.double_pressed.is_some()));
            }
        });
        fixture.room(Vec2::new(500.0, 400.0)).settle();
        let at = egui::pos2(room.get().center().x, room.get().min.y + 4.0);
        let down = |by: f32| at + Vec2::new(0.0, by);
        fixture.frame(vec![craft_ui::testing::pointer::moved(at)]);
        fixture.frame(vec![craft_ui::testing::pointer::press(at)]);
        fixture.frame(vec![craft_ui::testing::pointer::release(at)]);
        fixture.frame(vec![craft_ui::testing::pointer::press(at)]);
        if place {
            fixture.frame(vec![craft_ui::testing::pointer::moved(down(40.0))]);
            assert!(phases.borrow().contains(&GesturePhase::Begin), "the drag began");
        }
        phases.borrow_mut().clear();
        option.set(!place);
        for by in [60.0, 80.0] {
            fixture.frame(vec![craft_ui::testing::pointer::moved(down(by))]);
        }
        if cancel {
            fixture.key(egui::Key::Escape, egui::Modifiers::NONE);
        }
        fixture.frame(vec![craft_ui::testing::pointer::release(down(80.0))]);
        fixture.settle();
        let end = phases.borrow().last().copied();
        let expected = place.then_some(if cancel { GesturePhase::Cancel } else { GesturePhase::Commit });
        assert_eq!(end, expected, "begun with {place}, cancelled {cancel}");
        assert_eq!(strips.get(), usize::from(!place), "begun with {place}: the strip is reported by the press, not later");
    }
}
