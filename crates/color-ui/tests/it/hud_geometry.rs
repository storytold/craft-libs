//! The HUD Color Picker's host sizes and unframed look: the square and strip take the sizes the host gives, and an
//! unframed HUD paints nothing between them while it keeps the placement, focus, Escape and name of the framed one.
//! The HUD with nothing set is covered by the HUD trials in `color_parts.rs`.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use craft_behavior::EditEvent;
use craft_color_ui::AreaMode;
use craft_color_ui::ui::{ColorHud, HudGeometry};
use craft_theme::{ColorModel, HsbModel, Srgba};
use craft_ui::contract::{Bind, Role};
use craft_ui::runtime::overlay::CloseReason;
use craft_ui::testing::{Fixture, trial};
use egui::{Key, Modifiers, Pos2, Rect, Shape, Vec2, pos2, vec2};

/// Where the host's press began.
const AT: Pos2 = Pos2::new(300.0, 200.0);

/// The start colour: its spot is away from the square's middle on both axes.
const START: Srgba = Srgba::rgb(0.4, 0.6, 0.8);

/// The sizes PhotoCraft gives its HUD: a square that is not square, a strip wider than the tokens' and a wide gap.
const SQUARE: Vec2 = Vec2::new(153.0, 154.0);
const STRIP_WIDTH: f32 = 42.0;
const GAP: f32 = 20.0;

fn photocraft() -> HudGeometry {
    HudGeometry::new(SQUARE, STRIP_WIDTH, GAP)
}

/// A held HUD at [`AT`] over [`START`], with the host's sizes when given and unframed when asked; it records its edits
/// and closes.
struct Rig {
    fixture: Fixture,
    events: Rc<RefCell<Vec<EditEvent<Srgba>>>>,
    closed: Rc<RefCell<Vec<CloseReason>>>,
}

impl Rig {
    fn new(geometry: Option<HudGeometry>, unframed: bool) -> Self {
        let (events, closed) = (Rc::new(RefCell::new(Vec::new())), Rc::new(RefCell::new(Vec::new())));
        let (e, x) = (events.clone(), closed.clone());
        let color = Rc::new(Cell::new(START));
        let mut fixture = Fixture::new(move |ui| {
            let mut hud = ColorHud::new("Color HUD", AT, Bind::given(color.get())).start(START);
            if let Some(geometry) = geometry {
                hud = hud.geometry(geometry);
            }
            if unframed {
                hud = hud.unframed();
            }
            let out = hud.show(ui);
            for event in out.events {
                if let EditEvent::Update { value, .. } | EditEvent::Commit { after: value, .. } = &event {
                    color.set(*value);
                }
                e.borrow_mut().push(event);
            }
            x.borrow_mut().extend(out.closed);
        });
        fixture.room(vec2(600.0, 400.0));
        fixture.settle();
        Rig { fixture, events, closed }
    }

    fn area(&self) -> Rect {
        self.fixture.by_label(AreaMode::Hue.name()).expect("the square").rect
    }

    fn strip(&self) -> Rect {
        self.fixture.by_label("Hue").expect("the strip").rect
    }

    /// The bounds of the shapes painted over `at`.
    fn painted_over(&mut self, at: Pos2) -> Vec<Rect> {
        fn walk(shape: &Shape, at: Pos2, out: &mut Vec<Rect>) {
            match shape {
                Shape::Vec(shapes) => shapes.iter().for_each(|shape| walk(shape, at, out)),
                Shape::Noop => {}
                shape => {
                    let bounds = shape.visual_bounding_rect();
                    if bounds.contains(at) {
                        out.push(bounds);
                    }
                }
            }
        }
        let mut out = Vec::new();
        for (clip, shape) in self.fixture.frame_clipped_shapes() {
            if clip.contains(at) {
                walk(&shape, at, &mut out);
            }
        }
        out
    }
}

fn near(a: f32, b: f32) -> bool {
    (a - b).abs() <= 1.0
}

/// With the host's sizes, the square and the strip have them (within a point), the strip is as tall as the square and
/// the gap separates them.
#[trial]
fn color_hud_takes_the_hosts_sizes() {
    for unframed in [false, true] {
        let rig = Rig::new(Some(photocraft()), unframed);
        let (area, strip) = (rig.area(), rig.strip());
        assert!(near(area.width(), SQUARE.x) && near(area.height(), SQUARE.y), "unframed {unframed}: the square is {:?}", area.size());
        assert!(near(strip.width(), STRIP_WIDTH), "unframed {unframed}: the strip is {} wide", strip.width());
        assert!(near(strip.height(), area.height()) && near(strip.top(), area.top()), "unframed {unframed}: the strip stands beside the square");
        assert!(near(strip.left() - area.right(), GAP), "unframed {unframed}: the gap is {}", strip.left() - area.right());
    }
}

/// The square's points where the start colour's saturation and brightness lie.
fn start_spot(area: Rect) -> Pos2 {
    let [_, saturation, brightness, ..] = HsbModel.from_srgb(START).values;
    pos2(area.left() + area.width() * saturation / 100.0, area.bottom() - area.height() * brightness / 100.0)
}

/// An unframed HUD paints nothing between the square and the strip, where the framed one paints its plate, and the
/// start colour's spot in the square is still under the host's pointer.
#[trial]
fn an_unframed_color_hud_paints_nothing_between_square_and_strip() {
    for unframed in [false, true] {
        let mut rig = Rig::new(Some(photocraft()), unframed);
        let (area, strip) = (rig.area(), rig.strip());
        assert!(strip.left() > area.right(), "a gap separates the square and the strip");
        let spot = start_spot(area);
        assert!(spot.distance(AT) <= 1.0, "unframed {unframed}: the start colour's spot {spot:?} is under the pointer at {AT:?}");
        let x = 0.5 * (area.right() + strip.left());
        let in_gap = [area.top() + 1.0, area.center().y, area.bottom() - 1.0].map(|y| pos2(x, y));
        let painted: Vec<Rect> = in_gap.into_iter().flat_map(|at| rig.painted_over(at)).collect();
        if unframed {
            assert!(painted.is_empty(), "nothing is painted in the gap: {painted:?}");
        } else {
            assert!(!painted.is_empty(), "the framed HUD's plate fills the gap");
        }
    }
}

/// Unframed, the HUD is still a dialog named as the host names it, takes the focus when it opens, and closes on Escape
/// with the picked colour committed, reported as the framed HUD reports it.
#[trial]
fn an_unframed_color_hud_takes_the_focus_and_closes_on_escape_as_the_framed_one() {
    let seen = [false, true].map(|unframed| {
        let mut rig = Rig::new(Some(photocraft()), unframed);
        let tree = rig.fixture.tree();
        let dialog = rig.fixture.by_role(Role::DIALOG).iter().any(|dialog| tree.name_of(dialog.node) == Some("Color HUD"));
        let focused = rig.fixture.focused_stop().is_some();
        rig.fixture.key(Key::Escape, Modifiers::NONE);
        rig.fixture.idle(2);
        let commits = rig.events.borrow().iter().filter(|event| matches!(event, EditEvent::Commit { .. })).count();
        let closed = rig.closed.borrow().clone();
        (dialog, focused, commits, closed)
    });
    let [framed, unframed] = &seen;
    assert!(framed.0 && framed.1, "the framed HUD is a named dialog with the focus");
    assert_eq!(framed.3, [CloseReason::Escape], "Escape closes the framed HUD");
    assert_eq!(unframed, framed, "unframed: (dialog, focused, commits, closed) as framed");
}
