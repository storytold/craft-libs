//! The audio level meter: its dB scale, zone segments, marks, peak hold and screen-reader node.

use craft_host::target::ShellInfo;
use craft_ui::contract::{Looks, Show as _};
use craft_ui::meter::{
    LevelMeter, LevelMeterStyle, LevelMeterStyleKey, MeterOrientation, MeterScale, MeterZone, PeakHold, amplitude_to_db, db_to_amplitude, mark,
    segments,
};
use craft_ui::runtime::InstallSpec;
use craft_ui::style::StyleCx;
use craft_ui::testing::trial;
use craft_ui::testing::windows::FakeSystem;
use egui::{Color32, Context, FullOutput, Pos2, RawInput, Rect, Response, Stroke, Ui, Vec2, accesskit, pos2, vec2};
use std::sync::Arc;

fn zone(lit: Color32) -> MeterZone {
    MeterZone::new(lit, lit.gamma_multiply(0.2))
}

fn style() -> LevelMeterStyle {
    LevelMeterStyle::new(zone(Color32::GREEN), zone(Color32::YELLOW), zone(Color32::RED))
        .boundaries(-20.0, -9.0)
        .rms(Stroke::new(1.0, Color32::BLACK))
        .hold(Stroke::new(2.0, Color32::WHITE))
}

fn lit_area(segments: &[(Rect, Color32)], style: &LevelMeterStyle) -> f32 {
    let lit = [style.low.lit, style.mid.lit, style.high.lit];
    segments.iter().filter(|(_, c)| lit.contains(c)).map(|(r, _)| r.area()).sum()
}

#[trial]
fn decibels_follow_the_field_level_definition_both_ways() {
    // ISO 80000-3 level of a field quantity: L = 20 lg(F / F0) dB; half amplitude is -6.0206 dB.
    assert!((amplitude_to_db(0.5) + 6.020_6).abs() < 1e-3);
    assert!((amplitude_to_db(0.1) + 20.0).abs() < 1e-4);
    assert!(amplitude_to_db(1.0).abs() < 1e-6);
    assert_eq!(amplitude_to_db(-0.5), amplitude_to_db(0.5));
    assert_eq!(amplitude_to_db(0.0), f32::NEG_INFINITY);
    assert_eq!(db_to_amplitude(f32::NEG_INFINITY), 0.0);
    for amplitude in [1e-6, 0.001, 0.25, 0.707, 1.0, 2.0] {
        assert!((db_to_amplitude(amplitude_to_db(amplitude)) - amplitude).abs() <= amplitude * 1e-5);
    }
}

#[trial]
fn scale_rejects_empty_inverted_and_unbounded_ranges() {
    assert!(MeterScale::new(-60.0, 0.0).is_some());
    assert!(MeterScale::new(0.0, 0.0).is_none());
    assert!(MeterScale::new(0.0, -60.0).is_none());
    assert!(MeterScale::new(f32::NEG_INFINITY, 0.0).is_none());
    assert!(MeterScale::new(-60.0, f32::NAN).is_none());
    assert!(MeterScale::new(-1000.0, 0.0).is_none());
}

#[trial]
fn scale_positions_rise_with_level_and_stay_on_the_bar() {
    let scale = MeterScale::new(-48.0, 6.0).unwrap();
    assert_eq!(scale.position(f32::NEG_INFINITY), 0.0);
    assert_eq!(scale.position(f32::NAN), 0.0);
    assert_eq!(scale.position(-100.0), 0.0);
    assert_eq!(scale.position(f32::INFINITY), 1.0);
    let mut last = 0.0;
    for db in [-40.0, -20.0, -6.0, 0.0, 6.0] {
        let at = scale.position(db);
        assert!(at > last, "{db} dB at {at}");
        last = at;
    }
    assert_eq!(scale.clamp(f32::NAN), -48.0);
}

#[trial]
fn lit_part_grows_with_level_and_zones_cover_the_bar() {
    let style = style();
    let rect = Rect::from_min_size(Pos2::ZERO, vec2(200.0, 10.0));
    let mut last = -1.0;
    for db in [f32::NEG_INFINITY, -50.0, -15.0, -3.0, 0.0] {
        let parts = segments(&style, rect, MeterOrientation::Horizontal, db);
        let total: f32 = parts.iter().map(|(r, _)| r.area()).sum();
        assert!((total - rect.area()).abs() < 1e-2, "zones cover the bar at {db} dB");
        assert!(parts.iter().all(|(r, _)| rect.expand(1e-3).contains_rect(*r)));
        let lit = lit_area(&parts, &style);
        assert!(lit > last, "lit area grows at {db} dB");
        last = lit;
    }
    let loud = segments(&style, rect, MeterOrientation::Horizontal, -3.0);
    assert!(loud.iter().any(|(_, c)| *c == style.high.lit), "a level above high_from_db lights the high zone");
    let quiet = segments(&style, rect, MeterOrientation::Horizontal, -30.0);
    assert!(!quiet.iter().any(|(_, c)| *c == style.mid.lit || *c == style.high.lit));
}

#[trial]
fn vertical_meter_fills_from_the_bottom() {
    let style = style();
    let rect = Rect::from_min_size(Pos2::ZERO, vec2(8.0, 120.0));
    let parts = segments(&style, rect, MeterOrientation::Vertical, -40.0);
    let (lit, _) = parts.iter().find(|(_, c)| *c == style.low.lit).unwrap();
    assert_eq!(lit.bottom(), rect.bottom());
    assert!(lit.top() > rect.center().y);
    assert_eq!(lit.width(), rect.width());
}

#[trial]
fn zone_boundaries_out_of_order_or_off_the_scale_still_cover_the_bar() {
    let mut style = style();
    style.mid_from_db = 10.0;
    style.high_from_db = -200.0;
    let rect = Rect::from_min_size(Pos2::ZERO, vec2(100.0, 6.0));
    let parts = segments(&style, rect, MeterOrientation::Horizontal, -10.0);
    let total: f32 = parts.iter().map(|(r, _)| r.area()).sum();
    assert!((total - rect.area()).abs() < 1e-2);
    assert!(parts.iter().all(|(r, _)| r.width() >= 0.0));
}

#[trial]
fn marks_sit_on_the_bar_and_vanish_at_the_floor() {
    let scale = MeterScale::default();
    let rect = Rect::from_min_size(Pos2::ZERO, vec2(100.0, 10.0));
    assert!(mark(&scale, rect, MeterOrientation::Horizontal, f32::NEG_INFINITY).is_none());
    assert!(mark(&scale, rect, MeterOrientation::Horizontal, -80.0).is_none());
    let [a, b] = mark(&scale, rect, MeterOrientation::Horizontal, -30.0).unwrap();
    assert_eq!(a.x, b.x);
    assert!(a.x > rect.left() && a.x < rect.right());
    let louder = mark(&scale, rect, MeterOrientation::Horizontal, -6.0).unwrap();
    assert!(louder[0].x > a.x);
}

#[trial]
fn peak_holds_then_falls_and_never_drops_below_the_level() {
    let mut hold = PeakHold::new(1.0, 20.0).unwrap();
    assert_eq!(hold.update(-6.0, 0.0), -6.0);
    assert_eq!(hold.update(-30.0, 0.5), -6.0, "held during the hold time");
    assert_eq!(hold.update(-30.0, 1.0), -6.0);
    let falling = hold.update(-30.0, 1.5);
    assert!(falling < -6.0 && falling > -30.0, "falls after the hold time: {falling}");
    assert!(hold.update(-30.0, 2.0) < falling);
    assert_eq!(hold.update(-30.0, 10.0), -30.0, "stops at the current level");
    assert_eq!(hold.update(-3.0, 10.1), -3.0, "a louder level is taken at once");
}

#[trial]
fn peak_hold_handles_silence_bad_input_and_a_clock_that_goes_back() {
    let mut hold = PeakHold::new(0.5, 10.0).unwrap();
    assert_eq!(hold.peak_db(), f32::NEG_INFINITY);
    assert_eq!(hold.update(f32::NAN, 0.0), f32::NEG_INFINITY);
    assert_eq!(hold.update(-12.0, 5.0), -12.0);
    assert_eq!(hold.update(-40.0, f64::NAN), -12.0, "a non-finite time changes nothing");
    assert_eq!(hold.update(-40.0, 1.0), -12.0, "a clock that went back restarts the hold");
    assert_eq!(hold.update(-40.0, 1.4), -12.0);
    assert!(hold.update(-40.0, 2.0) < -12.0);
    hold.reset();
    assert_eq!(hold.peak_db(), f32::NEG_INFINITY);
    assert_eq!(hold.update(-50.0, 2.1), -50.0);
}

#[trial]
fn a_clock_that_goes_back_while_the_peak_falls_does_not_raise_it() {
    let mut hold = PeakHold::new(1.0, 20.0).unwrap();
    hold.update(-6.0, 0.0);
    let fallen = hold.update(-60.0, 3.0);
    assert!(fallen < -6.0 && fallen > -60.0, "the peak is part of the way down");
    assert_eq!(hold.update(-60.0, 2.0), fallen, "the peak stays where it was");
    assert_eq!(hold.update(-60.0, 2.5), fallen, "and the hold time restarts");
    assert!(hold.update(-60.0, 3.5) < fallen);
}

#[trial]
fn a_louder_level_after_the_clock_goes_back_is_taken_at_once() {
    let mut hold = PeakHold::new(0.5, 10.0).unwrap();
    assert_eq!(hold.update(-12.0, 5.0), -12.0);
    assert_eq!(hold.update(-3.0, 1.0), -3.0, "the peak is not left below the level");
    assert_eq!(hold.update(-40.0, 1.4), -3.0, "the hold time runs from the louder level");
    assert!(hold.update(-40.0, 2.0) < -3.0);
}

#[trial]
fn peak_hold_without_fall_keeps_the_peak_until_reset() {
    let mut hold = PeakHold::new(0.0, 0.0).unwrap();
    hold.update(-1.0, 0.0);
    assert_eq!(hold.update(f32::NEG_INFINITY, 1e6), -1.0);
    hold.reset();
    assert_eq!(hold.update(f32::NEG_INFINITY, 1e6 + 1.0), f32::NEG_INFINITY);
}

#[trial]
fn peak_hold_rejects_negative_and_non_finite_settings() {
    assert!(PeakHold::new(0.0, 0.0).is_some());
    for (hold_secs, fall) in [(-1.0, 10.0), (f32::NAN, 10.0), (f32::INFINITY, 10.0), (1.0, -5.0), (1.0, f32::NAN), (1.0, f32::INFINITY)] {
        assert!(PeakHold::new(hold_secs, fall).is_none(), "{hold_secs} s, {fall} dB/s");
    }
}

#[trial]
fn an_infinite_level_does_not_pin_the_held_peak() {
    let mut hold = PeakHold::new(1.0, 20.0).unwrap();
    assert_eq!(hold.update(amplitude_to_db(f32::INFINITY), 0.0), PeakHold::MAX_LEVEL_DB);
    assert_eq!(hold.update(1e30, 0.5), PeakHold::MAX_LEVEL_DB);
    let falling = hold.update(-6.0, 2.5);
    assert!(falling.is_finite() && falling < PeakHold::MAX_LEVEL_DB, "{falling}");
    assert_eq!(hold.update(-6.0, 1000.0), -6.0, "the peak falls back to a finite level");
}

fn run(mut meter: impl FnMut(&mut Ui) -> Response) -> (Response, FullOutput) {
    run_with_style(|_, _| style(), &mut meter)
}

fn run_with_style(
    style: for<'a> fn(&StyleCx<'a>, LevelMeterStyleKey) -> LevelMeterStyle,
    mut meter: impl FnMut(&mut Ui) -> Response,
) -> (Response, FullOutput) {
    let ctx = Context::default();
    let mut looks = Looks::new();
    looks.style::<LevelMeter>(style);
    craft_ui::install(&ctx, InstallSpec::new(ShellInfo::default(), Arc::new(FakeSystem::default())).looks(looks)).unwrap();
    ctx.enable_accesskit();
    let mut response = None;
    let mut output = ctx.run_ui(RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(400.0, 200.0))), ..Default::default() }, |ui| {
        response = Some(meter(ui));
    });
    output.textures_delta.clear();
    (response.unwrap(), output)
}

#[trial]
fn screen_readers_get_a_meter_with_its_range_and_level() {
    let (_, output) = run(|ui| LevelMeter::new("Microphone left", vec2(120.0, 6.0)).level_db(-12.345).hold_db(-3.0).value_text("-12.3 dB").show(ui));
    let tree = output.platform_output.accesskit_update.unwrap();
    let (_, node) = tree.nodes.iter().find(|(_, n)| n.label() == Some("Microphone left")).unwrap();
    assert_eq!(node.role(), accesskit::Role::Meter);
    assert_eq!(node.numeric_value(), Some(-12.3));
    assert_eq!(node.min_numeric_value(), Some(f64::from(MeterScale::default().floor_db())));
    assert_eq!(node.max_numeric_value(), Some(f64::from(MeterScale::default().ceiling_db())));
    assert_eq!(node.value(), Some("-12.3 dB"));
    assert_eq!(node.orientation(), Some(accesskit::Orientation::Horizontal));
}

#[trial]
fn the_rounded_level_stays_within_a_scale_that_is_not_whole_tenths() {
    for (label, level) in [("Loud", 0.0), ("Silent", f32::NEG_INFINITY)] {
        let (_, output) = run_with_style(
            |_, _| style().scale(MeterScale::new(-59.96, -0.04).unwrap()),
            |ui| LevelMeter::new(label, vec2(120.0, 6.0)).level_db(level).show(ui),
        );
        let tree = output.platform_output.accesskit_update.unwrap();
        let (_, node) = tree.nodes.iter().find(|(_, n)| n.label() == Some(label)).unwrap();
        let (value, min, max) = (node.numeric_value().unwrap(), node.min_numeric_value().unwrap(), node.max_numeric_value().unwrap());
        assert!(value >= min && value <= max, "{label}: {value} outside {min}..={max}");
    }
}

#[trial]
fn screen_readers_get_exact_custom_scale_endpoints_and_rounded_interior_levels() {
    let scale = MeterScale::new(-59.94, -0.06).unwrap();
    for (level, expected) in [
        (f32::NEG_INFINITY, f64::from(scale.floor_db())),
        (f32::NAN, f64::from(scale.floor_db())),
        (scale.floor_db(), f64::from(scale.floor_db())),
        (scale.ceiling_db(), f64::from(scale.ceiling_db())),
        (0.0, f64::from(scale.ceiling_db())),
        (f32::INFINITY, f64::from(scale.ceiling_db())),
        (-12.345, -12.3),
    ] {
        let (_, output) = run_with_style(
            |_, _| style().scale(MeterScale::new(-59.94, -0.06).unwrap()),
            |ui| LevelMeter::new("Custom scale", vec2(120.0, 6.0)).level_db(level).show(ui),
        );
        let tree = output.platform_output.accesskit_update.unwrap();
        let (_, node) = tree.nodes.iter().find(|(_, node)| node.label() == Some("Custom scale")).unwrap();
        assert_eq!(node.numeric_value(), Some(expected), "level: {level}");
    }
}

#[trial]
fn a_silent_meter_reports_the_floor_and_a_bad_size_takes_no_space() {
    let (_, output) = run(|ui| LevelMeter::new("Desktop audio", vec2(8.0, 80.0)).orientation(MeterOrientation::Vertical).show(ui));
    let tree = output.platform_output.accesskit_update.unwrap();
    let (_, node) = tree.nodes.iter().find(|(_, n)| n.label() == Some("Desktop audio")).unwrap();
    assert_eq!(node.numeric_value(), Some(f64::from(MeterScale::default().floor_db())));
    assert_eq!(node.orientation(), Some(accesskit::Orientation::Vertical));
    for size in [vec2(f32::NAN, 6.0), vec2(0.0, 6.0), vec2(120.0, -1.0), vec2(5000.0, 6.0)] {
        let (response, _) = run(|ui| LevelMeter::new("Bad", size).level_db(-6.0).show(ui));
        assert_eq!(response.rect.size(), Vec2::ZERO, "{size:?}");
    }
}

#[trial]
fn invalid_meters_register_neither_a_node_nor_a_hover_target() {
    for size in [vec2(0.0, 6.0), vec2(6.0, 0.0), vec2(-1.0, 6.0), vec2(6.0, -1.0), vec2(f32::NAN, 6.0), vec2(6.0, f32::INFINITY), vec2(5000.0, 6.0)] {
        let (response, output) = run(|ui| LevelMeter::new("Invalid meter", size).show(ui));
        let tree = output.platform_output.accesskit_update.unwrap();
        assert!(!tree.nodes.iter().any(|(id, _)| *id == response.id.accesskit_id()), "{size:?}");
        assert!(!response.interact_rect.is_positive(), "{size:?}: {:?}", response.interact_rect);
        assert!(!response.hovered() && !response.contains_pointer(), "{size:?}");
    }
}

#[trial]
fn invalid_constructor_sizes_stay_inert_in_flow_and_at_a_valid_rect() {
    let rect = Rect::from_min_size(pos2(20.0, 20.0), vec2(120.0, 6.0));
    for size in [vec2(0.0, 6.0), vec2(6.0, 0.0), vec2(-1.0, 6.0), vec2(6.0, -1.0), vec2(f32::NAN, 6.0), vec2(6.0, f32::INFINITY), vec2(5000.0, 6.0)] {
        for placed in [false, true] {
            let (response, output) = run(|ui| {
                let meter = LevelMeter::new("Invalid placed meter", size).level_db(-6.0).rms_db(-12.0).hold_db(-3.0);
                if placed { meter.show_at(ui, rect) } else { meter.show(ui) }
            });
            assert_eq!(response.rect.size(), Vec2::ZERO, "{size:?}, placed: {placed}");
            let tree = output.platform_output.accesskit_update.unwrap();
            assert!(!tree.nodes.iter().any(|(id, _)| *id == response.id.accesskit_id()), "{size:?}, placed: {placed}");
            assert!(!response.interact_rect.is_positive(), "{size:?}, placed: {placed}: {:?}", response.interact_rect);
            assert!(!response.hovered() && !response.contains_pointer(), "{size:?}, placed: {placed}");
            assert!(response.ctx.tessellate(output.shapes, output.pixels_per_point).is_empty(), "{size:?}, placed: {placed}");
        }
    }
}

#[trial]
fn an_invalid_meter_does_not_advance_the_grid_cell() {
    use craft_behavior::ColumnWidth;
    use craft_ui::contract::ShowContainer as _;
    use craft_ui::layout_components::Grid;
    use craft_ui::testing::Fixture;
    use std::cell::Cell;
    use std::rc::Rc;

    let sibling_rects = |invalid: Option<Vec2>| {
        let seen = Rc::new(Cell::new([Rect::NOTHING; 2]));
        let out = Rc::clone(&seen);
        let mut fixture = Fixture::new(move |ui| {
            Grid::new(&[ColumnWidth::Content, ColumnWidth::Content]).show(ui, |ui, _| {
                let before = LevelMeter::new("Before", vec2(40.0, 6.0)).show(ui).rect;
                if let Some(size) = invalid {
                    LevelMeter::new("Invalid", size).show(ui);
                }
                let after = LevelMeter::new("After", vec2(60.0, 6.0)).show(ui).rect;
                out.set([before, after]);
            });
        });
        fixture.settle();
        seen.get()
    };
    let expected = sibling_rects(None);
    assert!(expected.iter().all(|rect| rect.is_positive()));
    for size in [vec2(0.0, 6.0), vec2(f32::NAN, 6.0), vec2(5000.0, 6.0)] {
        assert_eq!(sibling_rects(Some(size)), expected, "{size:?}");
    }
}

#[derive(craft_ui::contract::Component)]
struct MeterFace {
    #[common]
    common: craft_ui::contract::Common,
    size: Vec2,
    orientation: MeterOrientation,
}

const METER_FACE: craft_behavior::PartKey = craft_behavior::PartKey::new("meter");

impl craft_ui::contract::Component for MeterFace {
    const ROLE: craft_ui::contract::Role = craft_ui::contract::Role::GROUP;
    type Style = craft_ui_test_kit::contract::PlainStyle;
    type Output = Response;

    fn style(_: &StyleCx<'_>, _: MeterFaceStyleKey) -> Self::Style {
        Self::Style::default()
    }

    fn measure(&mut self, _: &craft_ui::contract::MeasureCx<'_, Self>) -> Vec2 {
        vec2(120.0, 80.0)
    }

    fn parts(&mut self, rect: Rect, cx: &mut craft_ui::contract::PartsCx<'_, Self>) {
        cx.part(METER_FACE, rect);
    }

    fn paint(&mut self, ui: &mut craft_ui::contract::PaintUi<'_>, _: &craft_ui::contract::Cx<'_, Self>) {
        ui.face(METER_FACE, LevelMeter::new("Meter face", self.size).orientation(self.orientation).level_db(-6.0));
    }

    fn finish(self, cx: craft_ui::contract::Cx<'_, Self>) -> Response {
        cx.response.clone()
    }
}

#[trial]
fn invalid_meter_faces_neither_paint_nor_report_a_subnode() {
    for size in [vec2(0.0, 6.0), vec2(f32::NAN, 6.0), vec2(5000.0, 6.0)] {
        let (response, output) =
            run(|ui| MeterFace { common: craft_ui::contract::Common::new(), size, orientation: MeterOrientation::Horizontal }.show(ui));
        let tree = output.platform_output.accesskit_update.unwrap();
        let part = craft_ui::runtime::access::sub_node_id(response.id, METER_FACE.into());
        assert!(!tree.nodes.iter().any(|(id, _)| *id == part.accesskit_id()), "{size:?}");
        assert!(response.ctx.tessellate(output.shapes, output.pixels_per_point).is_empty(), "{size:?}");
    }
}

#[trial]
fn meter_faces_report_their_orientation() {
    for (orientation, expected) in
        [(MeterOrientation::Horizontal, accesskit::Orientation::Horizontal), (MeterOrientation::Vertical, accesskit::Orientation::Vertical)]
    {
        let (response, output) = run(|ui| MeterFace { common: craft_ui::contract::Common::new(), size: vec2(80.0, 8.0), orientation }.show(ui));
        let tree = output.platform_output.accesskit_update.unwrap();
        let part = craft_ui::runtime::access::sub_node_id(response.id, METER_FACE.into());
        let (_, node) = tree.nodes.iter().find(|(id, _)| *id == part.accesskit_id()).unwrap();
        assert_eq!(node.role(), accesskit::Role::Meter);
        assert_eq!(node.orientation(), Some(expected));
    }
}

#[trial]
fn invalid_meters_do_not_drop_siblings_in_a_shrinking_row() {
    use craft_ui::contract::ShowContainer as _;
    use craft_ui::layout_components::Row;
    use craft_ui::testing::Fixture;
    use std::cell::Cell;
    use std::rc::Rc;

    for size in [vec2(0.0, 6.0), vec2(-1.0, 6.0), vec2(f32::NAN, 6.0), vec2(6.0, f32::INFINITY), vec2(5000.0, 6.0)] {
        for width in [100.0, 180.0] {
            let seen = Rc::new(Cell::new([Rect::NOTHING; 3]));
            let out = Rc::clone(&seen);
            let mut fixture = Fixture::new(move |ui| {
                Row::new().fill_width().show(ui, |ui, _| {
                    let before = LevelMeter::new("Before invalid", vec2(60.0, 6.0)).level_db(-6.0).show(ui);
                    let invalid = LevelMeter::new("Invalid in row", size).show(ui);
                    let after =
                        Row::new().fit_rank(1).show(ui, |ui, _| LevelMeter::new("After invalid", vec2(60.0, 6.0)).level_db(-6.0).show(ui).rect);
                    out.set([before.rect, invalid.rect, after.inner.unwrap_or(Rect::NOTHING)]);
                });
            });
            fixture.room(vec2(width, 80.0)).settle();
            let [before, invalid, after] = seen.get();
            assert_eq!(invalid.size(), Vec2::ZERO, "{size:?}, width: {width}");
            assert!(before.is_finite() && before.is_positive(), "{size:?}, width: {width}: {before:?}");
            if width < 120.0 {
                assert!(!after.is_positive(), "{size:?}, width: {width}: {after:?}");
                assert!(fixture.by_label("After invalid").is_none(), "{size:?}, width: {width}");
            } else {
                assert!(after.is_finite() && after.is_positive(), "{size:?}, width: {width}: {after:?}");
                assert!(fixture.by_label("After invalid").is_some(), "{size:?}, width: {width}");
                assert!(after.left() >= before.right(), "{size:?}: {before:?}, {after:?}");
                assert!(after.right() <= width, "{size:?}, width: {width}: {after:?}");
            }
        }
    }
}

fn assert_marker_contrast(theme: &str, style: &LevelMeterStyle) {
    use craft_theme::{Rgba, contrast_ratio};

    let ratio = |ink: Color32, fill: Color32| contrast_ratio(Rgba(ink.to_srgba_unmultiplied()), Rgba(fill.to_srgba_unmultiplied()));
    for (name, zone) in [("low", style.low), ("mid", style.mid), ("high", style.high)] {
        for (state, fill) in [("lit", zone.lit), ("unlit", zone.unlit)] {
            for (marker, stroke) in [("RMS", style.rms), ("hold", style.hold), ("divider", style.divider)] {
                assert!(stroke.width > 0.0, "{theme}: {marker} is hidden");
                let contrast = if style.marker_outline == Color32::TRANSPARENT {
                    ratio(stroke.color, fill)
                } else {
                    ratio(stroke.color, fill).max(ratio(style.marker_outline, fill))
                };
                assert!(contrast >= 3.0, "{theme}: {marker} against {name} {state} contrast is {contrast}");
            }
        }
    }
}

#[trial]
fn default_meter_zones_contrast_in_light_and_dark_themes() {
    use craft_theme::{Contrast, ControlSize, Rgba, Variant, contrast_ratio};
    use craft_ui::contract::{Component as _, Meta as _};
    use craft_ui::testing::style::{themes_at, with_cx};

    let ctx = Context::default();
    for (theme, tokens) in themes_at(Contrast::Standard) {
        with_cx(&ctx, &tokens, Variant::SECONDARY, ControlSize::Md, |cx| {
            let style = LevelMeter::style(cx, LevelMeter::new("Level", vec2(120.0, 6.0)).style_key());
            assert_marker_contrast(&theme, &style);
            for (name, zone) in [("low", style.low), ("mid", style.mid), ("high", style.high)] {
                let ratio = contrast_ratio(Rgba(zone.lit.to_srgba_unmultiplied()), Rgba(zone.unlit.to_srgba_unmultiplied()));
                assert!(ratio >= 3.0, "{theme}: {name} lit/unlit contrast is {ratio}");
            }
        });
    }
}

#[trial]
fn default_meter_markers_contrast_against_every_fill_in_every_theme() {
    use craft_theme::{Contrast, ControlSize, Variant};
    use craft_ui::contract::{Component as _, Meta as _};
    use craft_ui::testing::style::{themes_at, with_cx};

    let ctx = Context::default();
    for contrast in [Contrast::Standard, Contrast::High] {
        for (theme, tokens) in themes_at(contrast) {
            with_cx(&ctx, &tokens, Variant::SECONDARY, ControlSize::Md, |cx| {
                let style = LevelMeter::style(cx, LevelMeter::new("Level", vec2(120.0, 6.0)).style_key());
                assert_marker_contrast(&theme, &style);
            });
        }
    }
}

#[trial]
fn default_rms_and_held_peak_marks_have_distinct_cross_axis_extents() {
    use craft_ui::testing::Frames;

    for orientation in [MeterOrientation::Horizontal, MeterOrientation::Vertical] {
        let mut frames = Frames::new();
        let size = match orientation {
            MeterOrientation::Horizontal => vec2(120.0, 20.0),
            MeterOrientation::Vertical => vec2(20.0, 120.0),
            _ => unreachable!(),
        };
        let mut rect = Rect::NOTHING;
        let shapes = frames.frame_shapes(|ui| {
            // Both marks sit away from the zone dividers at -18 and -6 dB, so each path found is the mark's own.
            rect = LevelMeter::new("Level", size).orientation(orientation).rms_db(-30.0).hold_db(-10.0).show(ui).rect;
        });
        let extent = |db| {
            let expected = mark(&MeterScale::default(), rect, orientation, db).unwrap()[0];
            shapes
                .iter()
                .find_map(|shape| match shape {
                    egui::Shape::Path(path) if !path.closed && path.points.len() == 2 => {
                        let [a, b] = [path.points[0], path.points[1]];
                        assert!(rect.contains(a) && rect.contains(b), "{orientation:?}: {a:?}, {b:?}");
                        match orientation {
                            MeterOrientation::Horizontal => ((a.x - expected.x).abs() < 2.0).then_some((b.y - a.y).abs()),
                            MeterOrientation::Vertical => ((a.y - expected.y).abs() < 2.0).then_some((b.x - a.x).abs()),
                            _ => unreachable!(),
                        }
                    }
                    _ => None,
                })
                .expect("the default marker paints")
        };
        let (rms, held) = (extent(-30.0), extent(-10.0));
        assert!(rms > 0.0 && rms < held, "{orientation:?}: RMS {rms}, held peak {held}");
    }
}

#[trial]
fn default_meters_paint_a_divider_at_each_zone_boundary() {
    use craft_ui::meter::dividers;
    use craft_ui::testing::Frames;

    for orientation in [MeterOrientation::Horizontal, MeterOrientation::Vertical] {
        let mut frames = Frames::new();
        let size = match orientation {
            MeterOrientation::Horizontal => vec2(120.0, 20.0),
            MeterOrientation::Vertical => vec2(20.0, 120.0),
            _ => unreachable!(),
        };
        let mut rect = Rect::NOTHING;
        // The held peak sits on the -6 dB divider.
        let shapes = frames.frame_shapes(|ui| {
            rect = LevelMeter::new("Level", size).orientation(orientation).level_db(-30.0).hold_db(-6.0).show(ui).rect;
        });
        let paths = |db: f32| {
            let across = mark(&MeterScale::default(), rect, orientation, db).unwrap();
            let extents: Vec<f32> = shapes
                .iter()
                .filter_map(|shape| match shape {
                    egui::Shape::Path(path) if !path.closed && path.points.len() == 2 => {
                        let [a, b] = [path.points[0], path.points[1]];
                        let on = match orientation {
                            MeterOrientation::Horizontal => (a.x - across[0].x).abs() < 1.0,
                            MeterOrientation::Vertical => (a.y - across[0].y).abs() < 1.0,
                            _ => unreachable!(),
                        };
                        on.then(|| a.distance(b) / across[0].distance(across[1]))
                    }
                    _ => None,
                })
                .collect();
            extents
        };
        assert!(paths(-18.0).iter().any(|&extent| extent > 0.0 && extent <= 0.5), "{orientation:?}: no divider tick at -18 dB");
        let at_hold = paths(-6.0);
        assert!(at_hold.iter().any(|&extent| extent > 0.0 && extent <= 0.5), "{orientation:?}: no divider tick at -6 dB: {at_hold:?}");
        assert!(at_hold.iter().any(|&extent| extent > 0.9), "{orientation:?}: the held peak on the divider still crosses the bar");
    }

    let hidden = style();
    assert!(dividers(&hidden, Rect::from_min_size(Pos2::ZERO, vec2(120.0, 20.0)), MeterOrientation::Horizontal, 1.0).is_empty());
}

#[trial]
fn themed_meter_outlines_keep_the_same_space_at_each_display_scale() {
    use craft_theme::{Contrast, ControlSize, Mode, Size, Variant};
    use craft_ui::contract::{Component as _, Meta as _};
    use craft_ui::meter::dividers;
    use craft_ui::style::UiTokens;
    use craft_ui::testing::style::{tokens, with_cx};
    use std::sync::Arc;

    let ctx = Context::default();
    let size = vec2(100.0, 16.0);
    let rect = Rect::from_min_size(Pos2::ZERO, size);
    let mut theme = (*tokens(Mode::Light, Contrast::Standard)).clone();
    // The high zone is ten points long. Two outlined lines fit with a thin stroke but not with a heavy one.
    for (width, expected) in [(1.0, 2), (2.0, 1)] {
        theme.stroke.thin = width;
        let tokens = UiTokens::new(Arc::new(theme.clone()), Mode::Light, Contrast::Standard, Size::Compact);
        with_cx(&ctx, &tokens, Variant::SECONDARY, ControlSize::Md, |cx| {
            let mut style = LevelMeter::style(cx, LevelMeter::new("Level", size).style_key());
            for scale in [1.0, 1.5, 2.0] {
                assert_eq!(dividers(&style, rect, MeterOrientation::Horizontal, scale).len(), expected, "stroke {width} at {scale}x");
            }
            style.marker_outline = Color32::TRANSPARENT;
            assert_eq!(dividers(&style, rect, MeterOrientation::Horizontal, 1.0).len(), 2);
        });
    }
}

#[trial]
fn short_meters_leave_out_dividers_that_would_cover_a_zone() {
    use craft_ui::meter::dividers;

    let style = style().divider(Stroke::new(1.0, Color32::WHITE));
    for orientation in [MeterOrientation::Horizontal, MeterOrientation::Vertical] {
        for (length, count) in [(0.5, 0), (2.0, 0), (8.0, 0), (60.0, 2)] {
            let size = match orientation {
                MeterOrientation::Horizontal => vec2(length, 10.0),
                MeterOrientation::Vertical => vec2(10.0, length),
                _ => unreachable!(),
            };
            let found = dividers(&style, Rect::from_min_size(pos2(20.0, 20.0), size), orientation, 1.0);
            assert_eq!(found.len(), count, "{orientation:?}, length {length}");
        }
    }
    // Boundaries on the floor, the ceiling or each other have a zone of no length beside them.
    for (mid, high) in [(-60.0, -6.0), (-18.0, 0.0), (-12.0, -12.0)] {
        let style = style.boundaries(mid, high);
        let found = dividers(&style, Rect::from_min_size(Pos2::ZERO, vec2(120.0, 10.0)), MeterOrientation::Horizontal, 1.0);
        assert_eq!(found.len(), 1 - usize::from(mid == high), "{mid}, {high}");
    }
}

#[trial]
fn coincident_rms_and_held_peak_marks_both_remain_visible() {
    fn color_at(shape: &egui::Shape, point: Pos2, color: &mut Option<Color32>) {
        match shape {
            egui::Shape::Vec(shapes) => {
                for shape in shapes {
                    color_at(shape, point, color);
                }
            }
            egui::Shape::Path(path) if !path.closed && path.points.len() == 2 => {
                if Rect::from_two_pos(path.points[0], path.points[1]).expand(path.stroke.width / 2.0).contains(point)
                    && let egui::epaint::ColorMode::Solid(stroke_color) = &path.stroke.color
                {
                    *color = Some(*stroke_color);
                }
            }
            _ => {}
        }
    }

    for orientation in [MeterOrientation::Horizontal, MeterOrientation::Vertical] {
        for (rms_db, hold_db) in [(-6.0, -6.0), (0.0, 6.0)] {
            let size = match orientation {
                MeterOrientation::Horizontal => vec2(120.0, 20.0),
                MeterOrientation::Vertical => vec2(20.0, 120.0),
                _ => unreachable!(),
            };
            let (response, output) = run_with_style(
                |_, _| {
                    let mut style = style().rms(Stroke::new(2.0, Color32::WHITE)).hold(Stroke::new(2.0, Color32::BLACK));
                    style.marker_outline = Color32::RED;
                    style
                },
                |ui| LevelMeter::new("Coincident marks", size).orientation(orientation).rms_db(rms_db).hold_db(hold_db).show(ui),
            );
            let line = craft_ui::meter::inset_mark(&MeterScale::default(), response.rect, orientation, rms_db, 2.0, output.pixels_per_point).unwrap();
            for (fraction, expected) in [(0.1, Color32::BLACK), (0.5, Color32::WHITE), (0.9, Color32::BLACK)] {
                let point = line[0].lerp(line[1], fraction);
                let mut color = None;
                for shape in &output.shapes {
                    if shape.clip_rect.contains(point) {
                        color_at(&shape.shape, point, &mut color);
                    }
                }
                assert_eq!(color, Some(expected), "{orientation:?}, RMS {rms_db}, held peak {hold_db}, cross-axis {fraction}");
            }
        }
    }
}

#[trial]
fn short_meters_keep_centered_markers_and_paint_them() {
    use craft_ui::meter::inset_mark;

    let scale = MeterScale::default();
    for orientation in [MeterOrientation::Horizontal, MeterOrientation::Vertical] {
        for (origin, length) in [(20.0, 0.25), (20.0, 1.0), (20.0, 2.0), (0.05, 1.25)] {
            let size = match orientation {
                MeterOrientation::Horizontal => vec2(length, 10.0),
                MeterOrientation::Vertical => vec2(10.0, length),
                _ => unreachable!(),
            };
            let rect = Rect::from_min_size(pos2(origin, origin), size);
            for pixels_per_point in [1.0, 2.0] {
                for db in [-59.0, -30.0, 0.0, f32::INFINITY] {
                    let [a, b] = inset_mark(&scale, rect, orientation, db, 2.0, pixels_per_point).expect("a short meter keeps its marker");
                    assert_eq!(a.lerp(b, 0.5), rect.center());
                    assert!(rect.contains(a) && rect.contains(b));
                }
            }
            let (response, output) = run_with_style(
                |_, _| {
                    let zone = MeterZone::new(Color32::TRANSPARENT, Color32::TRANSPARENT);
                    LevelMeterStyle::new(zone, zone, zone).rms(Stroke::new(2.0, Color32::WHITE)).hold(Stroke::new(2.0, Color32::BLACK))
                },
                |ui| LevelMeter::new("Short meter", size).orientation(orientation).rms_db(-30.0).hold_db(0.0).show_at(ui, rect),
            );
            assert!(!response.ctx.tessellate(output.shapes, output.pixels_per_point).is_empty(), "{orientation:?}, {length}");
        }
    }
}

#[trial]
fn a_zero_fall_rate_keeps_the_peak_across_extreme_finite_times() {
    let mut hold = PeakHold::new(0.0, 0.0).unwrap();
    assert_eq!(hold.update(-3.0, -f64::MAX), -3.0);
    assert_eq!(hold.update(-60.0, f64::MAX), -3.0);
}

#[trial]
fn full_scale_peak_strokes_stay_inside_pixel_aligned_bars() {
    use craft_ui::meter::inset_mark;
    let scale = MeterScale::default();
    let rect = Rect::from_min_size(Pos2::ZERO, vec2(100.0, 10.0));
    for orientation in [MeterOrientation::Horizontal, MeterOrientation::Vertical] {
        let line = inset_mark(&scale, rect, orientation, 0.0, 1.0, 1.0).unwrap();
        // A one-pixel stroke snaps its center to a half pixel at 1x.
        let snap = |value: f32| (value - 0.5).round() + 0.5;
        let center = match orientation {
            MeterOrientation::Horizontal => pos2(snap(line[0].x), rect.center().y),
            MeterOrientation::Vertical => pos2(rect.center().x, snap(line[0].y)),
            _ => unreachable!(),
        };
        let bounds = match orientation {
            MeterOrientation::Horizontal => Rect::from_center_size(center, vec2(1.0, rect.height())),
            MeterOrientation::Vertical => Rect::from_center_size(center, vec2(rect.width(), 1.0)),
            _ => unreachable!(),
        };
        assert!(rect.contains_rect(bounds), "{orientation:?}: {bounds:?} outside {rect:?}");
    }
}

#[trial]
fn thin_meters_keep_marks_across_the_full_cross_axis() {
    use craft_ui::meter::inset_mark;

    let scale = MeterScale::default();
    for orientation in [MeterOrientation::Horizontal, MeterOrientation::Vertical] {
        let size = match orientation {
            MeterOrientation::Horizontal => vec2(100.0, 2.0),
            MeterOrientation::Vertical => vec2(2.0, 100.0),
            _ => unreachable!(),
        };
        let rect = Rect::from_min_size(pos2(20.0, 20.0), size);
        for db in [-59.0, -30.0, -1.0, 0.0, f32::INFINITY] {
            for pixels_per_point in [1.0, 2.0] {
                for width in [1.0, 2.0] {
                    let [a, b] = inset_mark(&scale, rect, orientation, db, width, pixels_per_point).expect("a thin meter keeps its marks");
                    match orientation {
                        MeterOrientation::Horizontal => {
                            assert_eq!(a.y, rect.top());
                            assert_eq!(b.y, rect.bottom());
                            assert_eq!(a.x, b.x);
                            assert!(a.x - width / 2.0 >= rect.left() && a.x + width / 2.0 <= rect.right());
                        }
                        MeterOrientation::Vertical => {
                            assert_eq!(a.x, rect.left());
                            assert_eq!(b.x, rect.right());
                            assert_eq!(a.y, b.y);
                            assert!(a.y - width / 2.0 >= rect.top() && a.y + width / 2.0 <= rect.bottom());
                        }
                        _ => unreachable!(),
                    }
                }
            }
        }
    }
}
