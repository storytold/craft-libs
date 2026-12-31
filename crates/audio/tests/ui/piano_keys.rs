//! Trials of the piano keys' press: a sliding press in both axes, black keys hit over white ones.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use craft_audio::ui::pads::{Pad, PadGrid, PadSlide};
use craft_audio::ui::piano_keys::{KeyEdge, PianoKeys, PianoKeysAxis};
use craft_behavior::{PartKey, keyed};
use craft_ui::contract::{CollectionEvent, Show as _, ShowCollection as _};
use craft_ui::testing::{Fixture, pointer, trial};
use egui::{Id, Pos2, Rect, pos2, vec2};

/// C, C sharp and D: a white key, the black key over it and the next white key.
const C: u8 = 60;
const C_SHARP: u8 = 61;
const D: u8 = 62;

/// A gutter of one octave from C5 under a host that holds what the keys report, as an app sounds them, with the edges
/// reported (`true` a strike, `false` a release, and the key) and the gutter's id. `rerun` asks for a second pass in the
/// frame of the next report.
struct Keys {
    axis: PianoKeysAxis,
    fixture: Fixture,
    reports: Rc<RefCell<Vec<(bool, u8)>>>,
    id: Rc<Cell<Id>>,
    rerun: Rc<Cell<bool>>,
}

impl Keys {
    fn new(axis: PianoKeysAxis) -> Self {
        let held = Rc::new(RefCell::new(Vec::<u8>::new()));
        let reports = Rc::new(RefCell::new(Vec::new()));
        let id = Rc::new(Cell::new(Id::NULL));
        let rerun = Rc::new(Cell::new(false));
        let (holding, reported, owner, request) = (held.clone(), reports.clone(), id.clone(), rerun.clone());
        let mut fixture = Fixture::new(move |ui| {
            let shown = holding.borrow().clone();
            let out = PianoKeys::new("Keys", C..=71).axis(axis).held(&shown).show(ui);
            owner.set(out.response.id);
            let reporting = !out.edges.is_empty();
            for edge in out.edges {
                // The host releases the key it held and holds the one struck.
                match edge {
                    KeyEdge::Strike { key, .. } => {
                        *holding.borrow_mut() = vec![key];
                        reported.borrow_mut().push((true, key));
                    }
                    KeyEdge::Release { key } => {
                        holding.borrow_mut().clear();
                        reported.borrow_mut().push((false, key));
                    }
                    _ => {}
                }
            }
            if reporting && request.replace(false) {
                ui.ctx().request_discard("the trial runs the reporting pass again");
            }
        });
        let room = match axis {
            PianoKeysAxis::Horizontal => vec2(360.0, 160.0),
            _ => vec2(120.0, 360.0),
        };
        fixture.room(room).settle();
        Keys { axis, fixture, reports, id, rerun }
    }

    /// The rect of `key`'s part.
    fn rect(&self, key: u8) -> Rect {
        self.fixture.part(self.id.get(), PartKey::new("key").at(u64::from(key))).unwrap_or_else(|| panic!("the key {key} has a part")).rect
    }

    /// A point on the white key `key` that no black key covers: its row's middle in a vertical gutter, where each key
    /// is a row of its own; the middle of its front, past the black keys' ends, in a horizontal keyboard.
    fn white_point(&self, key: u8) -> Pos2 {
        let white = self.rect(key);
        let black = self.rect(C_SHARP);
        let point = match self.axis {
            PianoKeysAxis::Horizontal => pos2(white.center().x, (black.bottom() + white.bottom()) / 2.0),
            _ => white.center(),
        };
        assert!(white.contains(point) && !black.contains(point), "the point {point:?} is on {key} alone");
        point
    }

    /// The reports since the last call.
    fn take(&self) -> Vec<(bool, u8)> {
        std::mem::take(&mut *self.reports.borrow_mut())
    }
}

/// A drag that moves onto another key reports the new key, the host releasing the one it held, and the let-go reports
/// a release once, in both axes. A press where a black key stands over a white one strikes the black key, and a pass
/// run again in the press's frame does not strike it twice.
#[trial]
fn a_drag_across_keys_changes_the_key_and_the_let_go_releases_once() {
    for axis in [PianoKeysAxis::Vertical, PianoKeysAxis::Horizontal] {
        let mut keys = Keys::new(axis);

        // The black key first, where it covers a white key in a horizontal keyboard.
        let black = keys.rect(C_SHARP).center();
        if axis == PianoKeysAxis::Horizontal {
            assert!(keys.rect(C).contains(black) || keys.rect(D).contains(black), "{axis:?}: the black key stands over a white key");
        }
        keys.rerun.set(true);
        keys.fixture.frame(vec![pointer::moved(black)]);
        keys.fixture.frame(vec![pointer::press(black)]);
        assert!(keys.fixture.passes() > 1, "{axis:?}: the press frame ran again");
        keys.fixture.release_at(black);
        assert_eq!(
            keys.take(),
            [(true, C_SHARP), (false, C_SHARP)],
            "{axis:?}: the press strikes the black key once and the let-go releases it once"
        );
        keys.fixture.idle(60);

        // A drag from C to D.
        let (from, to) = (keys.white_point(C), keys.white_point(D));
        keys.fixture.drag_hold_at(from, to - from);
        let held = keys.take();
        assert_eq!(held.first(), Some(&(true, C)), "{axis:?}: the press strikes the key under it: {held:?}");
        assert_eq!(held.last(), Some(&(true, D)), "{axis:?}: the drag ends on the key it moved onto, struck: {held:?}");
        let strikes: Vec<u8> = held.iter().filter(|edge| edge.0).map(|edge| edge.1).collect();
        let releases = held.len() - strikes.len();
        assert_eq!(releases + 1, strikes.len(), "{axis:?}: each key moved onto releases the key left, and none else: {held:?}");
        assert!(strikes.windows(2).all(|pair| pair[0] != pair[1]), "{axis:?}: a strike changes the key: {held:?}");

        keys.fixture.release_at(to);
        keys.fixture.idle(2);
        assert_eq!(keys.take(), [(false, D)], "{axis:?}: the let-go releases once");
    }
}

/// A press captured by the keyboard can end on a pad. Rerunning the frame that enters the pad must not play it twice.
#[trial]
fn a_key_can_slide_onto_a_pad_and_release_it_once() {
    let pad = Rc::new(Cell::new(Pos2::ZERO));
    let key = Rc::new(Cell::new(Id::NULL));
    let reports = Rc::new(RefCell::new(Vec::new()));
    let (position, owner, reported) = (pad.clone(), key.clone(), reports.clone());
    let mut fixture = Fixture::new(move |ui| {
        let mut slide = PadSlide::default();
        let notes = [D];
        let pads = PadGrid::new("Pads").slide_with_keys(&mut slide).show_items(ui, &keyed(&notes, |note| *note), &mut |_, _| Pad::new("D"));
        assert!(!pads.events.iter().any(|event| matches!(event, CollectionEvent::Item(..))));
        position.set(pads.shown[0].rect.center());
        let keys = PianoKeys::new("Keys", C..=71).axis(PianoKeysAxis::Horizontal).with_pads(slide, &pads).show(ui);
        owner.set(keys.response.id);
        for edge in keys.edges {
            match edge {
                KeyEdge::Strike { key, .. } => {
                    reported.borrow_mut().push((true, key));
                    if key == D {
                        ui.ctx().request_discard("run the pass entering the pad again");
                    }
                }
                KeyEdge::Release { key } => reported.borrow_mut().push((false, key)),
                _ => {}
            }
        }
    });
    fixture.room(vec2(360.0, 320.0)).settle();
    let from = fixture.part(key.get(), PartKey::new("key").at(u64::from(C_SHARP))).unwrap().rect.center();
    fixture.frame(vec![pointer::moved(from)]);
    fixture.frame(vec![pointer::press(from)]);
    fixture.frame(vec![pointer::moved(pad.get())]);
    assert!(fixture.passes() > 1);
    fixture.release_at(pad.get());
    assert_eq!(*reports.borrow(), [(true, C_SHARP), (false, C_SHARP), (true, D), (false, D)]);
}

/// The key that was struck is the key released, wherever the button comes up: after a short or a long press that drifts
/// onto the next key within slop, and when a drag reaches the next key in the pass of its release.
#[trial]
fn a_release_over_another_key_releases_the_key_that_was_struck() {
    use craft_behavior::press::MAX_CLICK_TIME;
    let mut wrong = Vec::new();
    for axis in [PianoKeysAxis::Vertical, PianoKeysAxis::Horizontal] {
        for (hold, along) in [(0.0, 0.0), (MAX_CLICK_TIME * 2.0, 0.0), (0.0, 15.0)] {
            let case = format!("{axis:?}, held {hold} s, then dragged {along} pt along the key");
            let mut keys = Keys::new(axis);
            let c = keys.rect(C);
            // One point inside the edge of C, then past it, onto C sharp of a gutter and D of a keyboard. A key is long
            // enough to drag along it without leaving it.
            let (at, next, over) = match axis {
                PianoKeysAxis::Horizontal => (pos2(c.right() - 1.0, keys.rect(C_SHARP).bottom() + 2.0), D, vec2(2.5, 0.0)),
                _ => (pos2(c.center().x, c.top() + 1.0), C_SHARP, vec2(0.0, -2.5)),
            };
            let along = if axis == PianoKeysAxis::Horizontal { vec2(0.0, along) } else { vec2(along, 0.0) };
            assert!(c.contains(at + along) && keys.rect(next).contains(at + along + over), "{case}: premise");
            keys.fixture.frame(vec![pointer::moved(at)]);
            keys.fixture.frame(vec![pointer::press(at)]);
            keys.fixture.advance(hold).idle(1);
            if along != egui::Vec2::ZERO {
                keys.fixture.frame(vec![pointer::moved(at + along)]).idle(1);
            }
            let up = at + along + over;
            keys.fixture.frame(vec![pointer::moved(up), pointer::release(up)]).idle(2);
            let edges = keys.take();
            if edges != [(true, C), (false, C)] {
                wrong.push((case, edges));
            }
        }
    }
    assert!(wrong.is_empty(), "the press strikes C and releases it: {wrong:#?}");
}
