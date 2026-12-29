//! The HUD Color Picker with a hue ring round its square: where the ring stands, the hue its band picks, and what its
//! hole and the area outside it leave alone.

use std::cell::Cell;
use std::rc::Rc;

use craft_behavior::EditEvent;
use craft_color_ui::AreaMode;
use craft_color_ui::ui::{ColorHud, HudGeometry};
use craft_theme::{ColorModel, HsbModel, Srgba};
use craft_ui::contract::Bind;
use craft_ui::contract::overlay::PopupRegion;
use craft_ui::runtime::env::with_env;
use craft_ui::testing::access::Declared;
use craft_ui::testing::{Fixture, trial};
use egui::emath::TSTransform;
use egui::{Event, Pos2, Rect, Vec2, pos2, vec2};

const AT: Pos2 = Pos2::new(300.0, 200.0);
/// Hue 210, saturation 50, brightness 80: its spot is away from the square's middle.
const START: Srgba = Srgba::rgb(0.4, 0.6, 0.8);
const SQUARE: Vec2 = Vec2::new(103.0, 102.0);
const DIAMETER: f32 = 308.0;
const BAND: f32 = 60.0;

struct Rig {
    fixture: Fixture,
    color: Rc<Cell<Srgba>>,
    frozen: Rc<Cell<bool>>,
}

impl Rig {
    fn new(edge_crossing: bool) -> Self {
        Self::sized(edge_crossing, SQUARE, DIAMETER, None)
    }

    fn sized(edge_crossing: bool, square: Vec2, diameter: f32, region: Option<Rect>) -> Self {
        Self::shifted(edge_crossing, square, diameter, region, Vec2::ZERO)
    }

    /// The HUD opened in a layer that is moved by `shift` on screen.
    fn shifted(edge_crossing: bool, square: Vec2, diameter: f32, region: Option<Rect>, shift: Vec2) -> Self {
        let (color, frozen) = (Rc::new(Cell::new(START)), Rc::new(Cell::new(false)));
        let (c, f) = (color.clone(), frozen.clone());
        let mut fixture = Fixture::new(move |ui| {
            ui.ctx().set_transform_layer(ui.layer_id(), TSTransform::from_translation(shift));
            let out = with_env(
                ui,
                |set| {
                    set.read_only = Some(f.get());
                    set.values.set(PopupRegion::new(region));
                },
                |ui| {
                    let hud = ColorHud::new("Color HUD", AT, Bind::given(c.get()));
                    let hud = hud.start(START).geometry(HudGeometry::ring(square, diameter, BAND)).unframed();
                    if edge_crossing { hud.with_edge_crossing() } else { hud }.show(ui)
                },
            );
            for event in out.events {
                if let EditEvent::Update { value, .. } | EditEvent::Commit { after: value, .. } = &event {
                    c.set(*value);
                }
            }
        });
        fixture.room(vec2(600.0, 400.0));
        fixture.settle();
        Rig { fixture, color, frozen }
    }

    fn area(&self) -> Rect {
        self.fixture.by_label(AreaMode::Hue.name()).expect("the square").rect
    }

    fn ring(&self) -> Rect {
        self.fixture.by_label("Hue").expect("the ring").rect
    }

    /// The point `radius` from the ring's centre, `degrees` clockwise from the top.
    fn polar(&self, degrees: f32, radius: f32) -> Pos2 {
        let (sin, cos) = degrees.to_radians().sin_cos();
        self.ring().center() + vec2(sin, -cos) * radius
    }

    fn band(&self, degrees: f32) -> Pos2 {
        self.polar(degrees, (DIAMETER - BAND) / 2.0)
    }

    fn move_to(&mut self, to: Pos2) {
        self.fixture.frame(vec![Event::PointerMoved(to)]);
        self.fixture.idle(2);
    }

    fn hsb(&self) -> [f32; 3] {
        let values = HsbModel.from_srgb(self.color.get()).values;
        [values[0], values[1], values[2]]
    }
}

/// The HUD has no keys and follows the pointer alone, so its ring reports the hue and offers assistive technology no
/// value to set and no step.
#[trial]
fn the_ring_reports_its_hue_and_offers_no_edit() {
    let rig = Rig::new(true);
    let ring = rig.fixture.by_label("Hue").expect("the ring");
    let tree = rig.fixture.tree();
    assert!(close(tree.numeric_of(ring.node).and_then(|number| number.value).expect("the ring's hue") as f32, 210.0));
    for action in [Declared::SetValue, Declared::Increment, Declared::Decrement] {
        assert!(!tree.declares_key(ring.node, action), "{action:?}");
    }
}

fn close(a: f32, b: f32) -> bool {
    (a - b).abs() <= 1.5
}

/// The ring has the square's centre and leaves a hole round it, and the start colour's spot in the square is under the
/// host's pointer.
#[trial]
fn the_ring_stands_round_the_square_with_the_start_colour_under_the_pointer() {
    let rig = Rig::new(true);
    let (area, ring) = (rig.area(), rig.ring());
    assert!(ring.center().distance(area.center()) <= 1.0, "{ring:?} round {area:?}");
    assert!(area.size().length() / 2.0 < ring.width() / 2.0 - BAND, "the square stands in the hole");
    let spot = pos2(area.left() + 0.5 * area.width(), area.top() + 0.2 * area.height());
    assert!(spot.distance(AT) <= 2.0, "the start colour's spot {spot:?} is under {AT:?}");
}

/// The hue is the clockwise angle from the top, and the picked hue is the one painted there.
#[trial]
fn the_band_picks_the_hue_painted_at_its_clockwise_angle_from_the_top() {
    for edge_crossing in [true, false] {
        let mut rig = Rig::new(edge_crossing);
        for (degrees, hue) in [(90.0, 90.0), (180.0, 180.0), (200.6, 201.0), (270.0, 270.0)] {
            let at = rig.band(degrees);
            rig.move_to(at);
            assert!(close(rig.hsb()[0], hue), "at {degrees}: hue {}", rig.hsb()[0]);
            let edge = rig.polar(degrees, DIAMETER / 2.0);
            let painted = rig.fixture.frame_shapes().iter().find_map(|shape| match shape {
                egui::Shape::Mesh(mesh) => mesh.vertices.iter().find(|vertex| vertex.pos.distance(edge) < 6.0).map(|vertex| vertex.color),
                _ => None,
            });
            let painted = HsbModel.from_srgb(Srgba::from(painted.expect("the ring is painted there"))).values[0];
            assert!((painted - hue).abs() < 5.0, "at {degrees}: painted {painted}");
        }
    }
}

/// From the square onto the band the hue and the crossed edge are picked; from the band, the hole and the outside
/// change nothing, and the square picks again.
#[trial]
fn the_hole_and_the_outside_of_the_ring_pick_no_hue() {
    let mut rig = Rig::new(true);
    let (center, hole, outside) = (rig.area().center(), rig.polar(90.0, 80.0), rig.polar(90.0, 200.0));
    rig.move_to(center);
    for off in [hole, outside] {
        rig.move_to(off);
        let [hue, saturation, brightness] = rig.hsb();
        assert!(close(hue, 210.0), "a jump off the square keeps the hue: {hue}");
        assert!(close(saturation, 100.0) && close(brightness, 50.0), "and clips at the square's edge: {saturation}/{brightness}");
        rig.move_to(center);
    }

    let band = rig.band(90.0);
    rig.move_to(band);
    let [hue, saturation, brightness] = rig.hsb();
    assert!(close(hue, 90.0) && close(saturation, 100.0) && close(brightness, 50.0), "{hue} {saturation}/{brightness}");

    let picked = rig.color.get();
    for off in [hole, outside] {
        rig.move_to(off);
        assert_eq!(rig.color.get(), picked, "{off:?} changes nothing after the band");
        rig.move_to(band);
    }
    rig.move_to(center);
    let [hue, saturation, brightness] = rig.hsb();
    assert!(close(hue, 90.0) && close(saturation, 50.0) && close(brightness, 50.0), "back in the square: {hue} {saturation}/{brightness}");
}

/// A ring larger than the window, or than the region the host keeps popovers in, is cut off at the edges: it keeps its place under the pointer, and no scroll
/// bar stands beside it.
#[trial]
fn a_ring_larger_than_the_window_stays_under_the_pointer_and_does_not_scroll() {
    for region in
        [None, Some(Rect::from_min_max(pos2(0.0, 50.3), pos2(600.0, 350.7))), Some(Rect::from_min_max(pos2(200.0, 150.0), pos2(420.0, 230.0)))]
    {
        let mut rig = Rig::sized(true, Vec2::splat(200.0), 560.0, region);
        let (area, ring) = (rig.area(), rig.ring());
        assert!(ring.top() < 0.0 && ring.bottom() > 400.0, "the ring is taller than the window: {ring:?}");
        let spot = pos2(area.left() + 0.5 * area.width(), area.top() + 0.2 * area.height());
        assert!(spot.distance(AT) <= 2.0, "the start colour's spot {spot:?} is under {AT:?}");
        let bar = rig
            .fixture
            .frame_shapes()
            .into_iter()
            .map(|shape| shape.visual_bounding_rect())
            .find(|bounds| bounds.is_positive() && bounds.left() > ring.right());
        assert_eq!(bar, None, "{region:?}: nothing is painted beside the ring");
    }
}

/// Close to the bottom of its room, with more room above the pointer than the HUD's visible part needs, the HUD is still
/// cut off there instead of opening above the pointer.
#[trial]
fn a_ring_at_the_bottom_of_its_room_does_not_open_above_the_pointer() {
    for below in [30.0, 30.3, 30.5, 61.7] {
        let region = Rect::from_min_max(Pos2::ZERO, pos2(600.0, AT.y + below));
        let mut rig = Rig::sized(true, Vec2::splat(100.0), 200.0, Some(region));
        let (area, ring) = (rig.area(), rig.ring());
        assert!(ring.bottom() > region.bottom(), "{below}: the room cuts the ring off: {ring:?}");
        // The ring's layout rect reaches past the room; what is painted does not (a physical pixel of rounding aside).
        for (clip, shape) in rig.fixture.frame_clipped_shapes() {
            let shown = shape.visual_bounding_rect().intersect(clip);
            assert!(!shown.is_positive() || shown.bottom() <= region.bottom() + 1.0, "{below}: {shown:?} is painted below the room {region:?}");
        }
        let spot = pos2(area.left() + 0.5 * area.width(), area.top() + 0.2 * area.height());
        assert!(spot.distance(AT) <= 2.0, "{below}: the start colour's spot {spot:?} is under {AT:?}");
    }
}

/// Past the edge of its host's region the pointer is still in the window: what the region cuts off picks no hue and no
/// value of the square, and what shows still picks.
#[trial]
fn what_the_room_cuts_off_picks_nothing() {
    for edge_crossing in [true, false] {
        // The room ends half way down the square and above the ring's lower band.
        let region = Rect::from_min_max(Pos2::ZERO, pos2(600.0, AT.y + 30.0));
        let mut rig = Rig::sized(edge_crossing, Vec2::splat(100.0), 300.0, Some(region));
        let area = rig.area();
        let (band, square) = (rig.polar(180.0, 120.0), pos2(area.center().x, area.bottom() - 10.0));
        assert!(band.y > region.bottom() && square.y > region.bottom(), "{band:?} and {square:?} are cut off");

        // From the press in the square to the band that does not show: with edge crossing the square is left at the
        // room's edge, half way down it.
        rig.move_to(band);
        let [hue, saturation, brightness] = rig.hsb();
        assert!(close(hue, 210.0), "{edge_crossing}: the band that does not show: {hue}");
        if edge_crossing {
            assert!(close(saturation, 50.0) && close(brightness, 50.0), "{saturation}/{brightness}");
        } else {
            assert_eq!(rig.color.get(), START);
        }

        let picked = rig.color.get();
        rig.move_to(square);
        assert_eq!(rig.color.get(), picked, "{edge_crossing}: the square that does not show");

        let shown = rig.polar(60.0, 120.0);
        rig.move_to(shown);
        assert!(close(rig.hsb()[0], 60.0), "{edge_crossing}: the band that shows: {}", rig.hsb()[0]);
    }
}

/// In a layer moved on screen, the screen's edge cuts the HUD off, not the layer's own.
#[trial]
fn a_ring_in_a_moved_layer_is_cut_off_at_the_screens_edge() {
    let shift = vec2(60.0, 0.0);
    let rig = Rig::shifted(true, Vec2::splat(200.0), 700.0, None, shift);
    let (area, ring) = (rig.area(), rig.ring());
    let spot = pos2(area.left() + 0.5 * area.width(), area.top() + 0.2 * area.height());
    assert!(spot.distance(AT + shift) <= 2.0, "the start colour's spot {spot:?} is under the press");
    let shown = rig.fixture.by_label("Color HUD").expect("the HUD").rect;
    assert!(ring.left() > 0.0 && (shown.left() - ring.left()).abs() <= 1.0, "the ring's left {ring:?} shows whole: {shown:?}");
}

/// Where a ring lies over a square too large for its hole, the band picks the hue it paints there, and the square the
/// rest, with and without edge crossing.
#[trial]
fn a_band_over_the_square_picks_its_hue_and_the_squares_values() {
    for edge_crossing in [true, false] {
        let mut rig = Rig::sized(edge_crossing, Vec2::splat(150.0), 200.0, None);
        let at = rig.polar(90.0, 60.0);
        rig.move_to(at);
        let [hue, saturation, brightness] = rig.hsb();
        assert!(close(hue, 90.0), "{edge_crossing}: the band's hue: {hue}");
        assert!(close(saturation, 90.0) && close(brightness, 50.0), "{edge_crossing}: the square's values: {saturation}/{brightness}");
    }
}

/// A read-only HUD follows no move, and picks at the pointer once it takes edits again, without a move of its own.
#[trial]
fn a_ring_that_was_read_only_picks_at_the_pointer_when_it_takes_edits_again() {
    let mut rig = Rig::new(true);
    let center = rig.area().center();
    rig.move_to(center);
    let before = rig.color.get();
    rig.frozen.set(true);
    rig.fixture.idle(1);
    let band = rig.band(180.0);
    rig.move_to(band);
    assert_eq!(rig.color.get(), before, "read-only");
    rig.frozen.set(false);
    rig.fixture.idle(2);
    let [hue, saturation, brightness] = rig.hsb();
    assert!(close(hue, 180.0), "the pointer's hue: {hue}");
    assert!(close(saturation, 50.0) && close(brightness, 50.0), "no edge was seen crossed: {saturation}/{brightness}");
}
