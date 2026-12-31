//! `Adjust` on the timeline's styles: a value an app sets alone gives the whole look.

use craft_behavior::Selection;
use craft_timeline::ui::graph::GraphEditorStyle;
use craft_timeline::ui::keyframes::KeyframeLaneStyle;
use craft_timeline::ui::markers::MarkerStripStyle;
use craft_timeline::ui::property_rows::RowItemStyle;
use craft_timeline::ui::transition::TransitionLaneStyle;
use craft_timeline::ui::{
    ClipLane, ClipLaneStyle, GraphCurve, GraphEditor, GraphKey, GraphLayout, GraphMode, GraphRange, GraphScale, KeyframeId, KeyframeInterpolation,
    KeyframeLane, KeyframeMark, MarkerPlacement, MarkerStrip, PropertyRowInfo, PropertyRows, RowKey, RowKind, RulerWithMarkers, TimelineLook,
    TimelineRuler, TimelineRulerStyle, TimelineView, TransitionInfo, TransitionLane,
};
use craft_timeline::{ClipId, ClipInfo, FrameRate, Marker, MarkerId, Tick, TimeFormat, TimeRange, TimeView, TrackId};
use craft_ui::contract::{Bind, Props as _, Show as _, ShowContainer as _};
use craft_ui::runtime::env::{Env, Overrides, with_env};
use craft_ui::style::{Adjust, Stateful};
use craft_ui::testing::{Fixture, trial};
use egui::{Color32, Rect, vec2};
use std::cell::Cell;
use std::rc::Rc;

/// Higher than a flag.
const LARGE: f32 = 40.0;

static TALL_ROWS: Adjust<TransitionLaneStyle> = Adjust::new("test.tall-rows", |style, _| style.row_height *= 2.0);
static TALL_BAND: Adjust<TimelineRulerStyle> = Adjust::new("test.tall-band", |style, _| style.band = LARGE);
static TALL_FLAGS: Adjust<MarkerStripStyle> = Adjust::new("test.tall-flags", |style, _| style.height = LARGE);

fn seconds(at: f64) -> Tick {
    Tick::from_seconds_f64(at)
}

fn format() -> TimeFormat {
    TimeFormat::timecode(FrameRate::FPS_24)
}

/// A transition lane, a keyframe lane, an inline graph and a ruler with its markers, one under the other.
fn lanes(change: fn(&mut Overrides)) -> Fixture {
    let clip = |id, start, end| ClipInfo {
        id: ClipId(id),
        track: TrackId(1),
        range: TimeRange::from_bounds(seconds(start), seconds(end)),
        name: "Clip",
        enabled: true,
        ..Default::default()
    };
    let transition = TransitionInfo::new(1, TimeRange::from_bounds(seconds(4.0), seconds(6.0)), seconds(5.0)).name("Dissolve");
    let mut fixture = Fixture::new(move |ui| {
        let mut view = TimeView::new(Tick::ZERO, 80.0);
        let mut playhead = Tick::ZERO;
        let key = KeyframeId::new;
        let marks = [KeyframeMark::new(key(5), seconds(3.0), KeyframeInterpolation::Linear)];
        let points = [0.0, 3.0, 6.0].map(|at| GraphKey::new(key(at as u64), seconds(at), at, KeyframeInterpolation::Linear));
        let curves = [GraphCurve::new(1, "X", points.iter().map(|point| (point.time, point.value)).collect(), points.to_vec())];
        let markers = [Marker { id: MarkerId(7), start: seconds(3.0), name: "Review".into(), ..Marker::default() }];
        let selection = Selection::default();
        TimelineView::new("Time", Bind::bound(&mut view), format(), seconds(10.0)).strip().show(ui, |ui, _| {
            with_env(
                ui,
                |scope| {
                    scope.values.set(MarkerPlacement::InRuler);
                    change(scope);
                },
                |ui| {
                    let (a, b) = (clip(1, 1.0, 5.0), clip(2, 5.0, 9.0));
                    let _ = TransitionLane::new("Transition", &transition, Some(&a), Some(&b)).automation_key("transition").show(ui);
                    let _ = KeyframeLane::new("Keys", &marks, &selection).automation_key("keys").show(ui);
                    let _ = GraphEditor::new("Graph", Bind::given(GraphRange::default()), &curves, &selection)
                        .layout(GraphLayout::Inline)
                        .automation_key("graph")
                        .show(ui);
                    let strip = MarkerStrip::new("Markers", &markers).automation_key("markers");
                    let ruler = TimelineRuler::new("Ruler", Bind::bound(&mut playhead)).automation_key("ruler");
                    let _ = RulerWithMarkers::new(strip, ruler).show(ui);
                },
            );
        });
    });
    fixture.room(vec2(900.0, 700.0)).settle();
    fixture
}

fn bounds(fixture: &Fixture, key: &str) -> Rect {
    let tree = fixture.tree();
    let node = *tree.find_key(key).first().unwrap_or_else(|| panic!("no node {key}"));
    tree.bounds_of(node).unwrap_or_else(|| panic!("{key} has no bounds"))
}

#[trial]
fn a_height_set_alone_moves_the_rows_with_it() {
    let (plain, adjusted) = (lanes(|_| {}), lanes(|scope| _ = scope.adjust(&TALL_ROWS).adjust(&TALL_FLAGS)));
    // Taller rows stand further apart.
    let [a, span, b] = ["transition.a", "transition.span", "transition.b"].map(|key| bounds(&adjusted, key));
    assert!(a.height() > bounds(&plain, "transition.a").height() * 1.5, "taller rows: {a:?}");
    assert!(a.bottom() <= span.top() + 0.5 && span.bottom() <= b.top() + 0.5, "no row over another: {a:?}, {span:?}, {b:?}");
    let next = bounds(&adjusted, "keys");
    assert!(b.bottom() <= next.top() + 0.5, "the lane is as tall as its rows: {b:?} over {next:?}");
    // The ruler's marker row is as high as the strip shown in it.
    let (before, after, ruler) = (bounds(&plain, "markers.marker.7"), bounds(&adjusted, "markers.marker.7"), bounds(&adjusted, "ruler"));
    assert!(after.height() > before.height() + 8.0, "taller flags: {before:?} then {after:?}");
    assert!(ruler.contains_rect(after), "the flag stands in the ruler: {after:?} in {ruler:?}");
    // A work-area band higher than the marker row leaves the flags their room.
    let under_band = bounds(&lanes(|scope| _ = scope.adjust(&TALL_BAND)), "markers.marker.7");
    assert!((under_band.height() - before.height()).abs() < 0.5, "the flag's room: {before:?} then {under_band:?}");
}

static LARGE_MARKS: Adjust<KeyframeLaneStyle> = Adjust::new("test.large-marks", |style, _| style.mark *= 2.0);

/// A key takes the pointer over the whole mark an app enlarged.
#[trial]
fn an_enlarged_keyframe_mark_is_pressed_to_its_edge() {
    // The key's place, and whether a press halfway from the shared mark's edge to the enlarged one's clicks it.
    let key = |adjusted: bool, shared: Option<Rect>| {
        let (place, clicked) = (Rc::new(Cell::new(Rect::NOTHING)), Rc::new(Cell::new(false)));
        let (at, hit) = (place.clone(), clicked.clone());
        let mut fixture = Fixture::new(move |ui| {
            let mut view = TimeView::new(Tick::ZERO, 80.0);
            let marks = [KeyframeMark::new(KeyframeId::new(5), seconds(3.0), KeyframeInterpolation::Linear)];
            let selection = Selection::default();
            TimelineView::new("Time", Bind::bound(&mut view), format(), seconds(10.0)).strip().show(ui, |ui, _| {
                let change = |scope: &mut Overrides| {
                    if adjusted {
                        scope.adjust(&LARGE_MARKS);
                    }
                };
                let out = with_env(ui, change, |ui| KeyframeLane::new("Keys", &marks, &selection).show(ui));
                at.set(out.places.first().map_or(Rect::NOTHING, |(_, rect)| *rect));
                hit.set(hit.get() || out.clicked.is_some());
            });
        });
        fixture.settle();
        if let Some(shared) = shared {
            let centre = place.get().center();
            fixture.click_at(centre - vec2(shared.width() * 0.75, 0.0));
        }
        (place.get(), clicked.get())
    };
    let (shared, _) = key(false, None);
    assert!(!key(false, Some(shared)).1, "past the shared mark the lane has the press");
    let (large, clicked) = key(true, Some(shared));
    assert!(clicked, "the enlarged mark takes the press: {large:?} from {shared:?}");
}

static BAD_NAMES: Adjust<RowItemStyle> =
    Adjust::new("test.bad-names", |style, cx| style.name.color = Stateful::new(cx.color(cx.tokens.color.status.bad.solid)));
static BAD_CLIP_NAMES: Adjust<ClipLaneStyle> =
    Adjust::new("test.bad-clip-names", |style, cx| style.clip.name = Stateful::new(cx.color(cx.tokens.color.status.bad.solid)));
static BAD_CURVE: Adjust<GraphEditorStyle> =
    Adjust::new("test.bad-curve", |style, cx| style.dimensions[0] = cx.color(cx.tokens.color.status.bad.solid));

/// The colour the text run `label` is painted in.
fn label_ink(shapes: &[egui::Shape], label: &str) -> Option<Color32> {
    shapes.iter().find_map(|shape| match shape {
        egui::Shape::Vec(inner) => label_ink(inner, label),
        egui::Shape::Text(text) if text.galley.job.text == label => {
            text.galley.rows.iter().flat_map(|row| row.row.visuals.mesh.vertices.iter()).map(|vertex| vertex.color).next()
        }
        _ => None,
    })
}

#[trial]
fn an_ink_set_alone_reaches_every_name_it_is_for() {
    let inks = |adjusted: bool| {
        let expected = Rc::new(Cell::new(Color32::PLACEHOLDER));
        let seen = expected.clone();
        let mut fixture = Fixture::new(move |ui| {
            seen.set(craft_ui::style::rgba_color(Env::of(ui).tokens.color.status.bad.solid));
            with_env(
                ui,
                |scope| {
                    if adjusted {
                        scope.adjust(&BAD_NAMES).adjust(&BAD_CURVE).adjust(&BAD_CLIP_NAMES);
                    }
                },
                |ui| {
                    let _ = GraphScale::new("Value", GraphMode::Value, "100").legend(["X", "Y"]).show(ui);
                    let clips = [ClipInfo {
                        id: ClipId(1),
                        range: TimeRange::from_bounds(Tick::ZERO, seconds(6.0)),
                        name: "Verse",
                        enabled: true,
                        ..Default::default()
                    }];
                    let mut time = TimeView::new(Tick::ZERO, 50.0);
                    with_env(
                        ui,
                        |scope| _ = scope.values.set(TimelineLook::Music),
                        |ui| {
                            let view = TimelineView::new("Time", Bind::bound(&mut time), format(), seconds(10.0)).strip();
                            view.show(ui, |ui, _| _ = ClipLane::new(&clips).show(ui))
                        },
                    );
                    let rows = [PropertyRowInfo::new(RowKey::new(1), RowKind::property(None, None, None, false), "Scale")];
                    let (selection, mut dragged) = (Selection::default(), Tick::ZERO);
                    let mut view = TimeView::new(Tick::ZERO, 50.0);
                    let _ = PropertyRows::new("Rows", &rows, &selection, Bind::bound(&mut dragged), Bind::bound(&mut view), format(), seconds(10.0))
                        .list_width(220.0)
                        .show(ui, |_, _, _| {});
                },
            );
        });
        fixture.room(vec2(900.0, 420.0)).settle();
        let shapes = fixture.frame_shapes();
        (["Scale", "X", "Verse"].map(|label| label_ink(&shapes, label).unwrap_or_else(|| panic!("{label} is painted"))), expected.get())
    };
    let ((plain, _), (adjusted, expected)) = (inks(false), inks(true));
    for (at, label) in ["a row's name", "the legend of the first curve", "a music clip's name"].into_iter().enumerate() {
        assert_ne!(plain[at], expected, "{label} at the shared look");
        assert_eq!(adjusted[at], expected, "{label} takes the ink the app set");
    }
}
