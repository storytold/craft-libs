use craft_behavior::EditEvent;
use std::cell::RefCell;
use std::rc::Rc;

use craft_color_ui::ui::Paint;
use craft_draw::ui::{LiveShape, ShapeAppearance, ShapeChange, ShapePanel, StarProperties};
use craft_ui::testing::{Fixture, trial};
use egui::{Key, Modifiers};

fn form(corners: Option<f64>) -> (Fixture, Rc<RefCell<Vec<ShapeChange>>>) {
    let events = Rc::new(RefCell::new(Vec::new()));
    let recorded = Rc::clone(&events);
    let mut linked = false;
    let mut outer_corner = 3.0;
    let mut inner_corner = corners;
    let mut fixture = Fixture::new(move |ui| {
        let mut star = StarProperties::new(180.0, 75.0, 5, outer_corner);
        if let Some(inner) = inner_corner {
            star = star.corner_radii(inner, linked);
        }
        let appearance = ShapeAppearance::new(Paint::None, Paint::None, 0.0);
        let layer = LiveShape::Star(star);
        let out = ShapePanel::new("Shape properties", &layer, &appearance, 72.0).show(ui);
        for edit in out.events {
            if let Some(change) = edit.landed() {
                match change {
                    ShapeChange::StarCornersLinked(value) => linked = *value,
                    ShapeChange::StarCornerRadii { outer, inner, .. } => {
                        outer_corner = *outer;
                        inner_corner = Some(*inner);
                    }
                    ShapeChange::CornerRadius(value) => outer_corner = *value,
                    _ => {}
                }
                if matches!(edit, EditEvent::Commit { .. } | EditEvent::Set { .. }) {
                    recorded.borrow_mut().push(change.clone());
                }
            }
        }
    });
    fixture.settle();
    (fixture, events)
}

fn enter(fixture: &mut Fixture, label: &str, text: &str) {
    let field = fixture.by_label(label).unwrap_or_else(|| panic!("missing {label}"));
    fixture.click(&field).settle();
    fixture.key(Key::A, Modifiers::COMMAND);
    fixture.type_text(text);
    fixture.key(Key::Enter, Modifiers::NONE).settle();
}

#[trial]
fn star_properties_replace_polygon_fields_with_independent_radius_and_point_edits() {
    let (mut fixture, events) = form(None);
    for absent in ["Sides", "Star ratio", "Link corner radii", "Inner corner radius"] {
        assert!(fixture.by_label(absent).is_none(), "without an inner-corner binding, the Star panel omits {absent}");
    }
    enter(&mut fixture, "Outer corner radius", "12");
    enter(&mut fixture, "Outer Radius", "150");
    enter(&mut fixture, "Inner Radius", "62.5");
    enter(&mut fixture, "Number of points", "8");
    assert_eq!(
        *events.borrow(),
        [ShapeChange::CornerRadius(12.0), ShapeChange::StarOuterRadius(150.0), ShapeChange::StarInnerRadius(62.5), ShapeChange::StarPoints(8)],
    );
}

#[trial]
fn star_properties_link_keeps_existing_radii_and_pairs_the_next_corner_edit() {
    let (mut fixture, events) = form(Some(7.0));
    enter(&mut fixture, "Outer corner radius", "12");
    assert_eq!(*events.borrow(), [ShapeChange::StarCornerRadii { outer: 12.0, inner: 7.0 }]);

    let link = fixture.by_label("Link corner radii").expect("the link toggle is accessible");
    fixture.click(&link).settle();
    assert_eq!(events.borrow().last(), Some(&ShapeChange::StarCornersLinked(true)), "toggling the link sends only the link state");
    events.borrow_mut().clear();

    enter(&mut fixture, "Inner corner radius", "10");
    assert_eq!(*events.borrow(), [ShapeChange::StarCornerRadii { outer: 10.0, inner: 10.0 }], "the linked corner edit updates both radii atomically");
}

const START_CORNERS: (f64, f64) = (3.0, 7.0);

struct LinkedCorners {
    pair: (f64, f64),
    events: Vec<EditEvent<ShapeChange>>,
}

fn linked_corners() -> (Fixture, Rc<RefCell<LinkedCorners>>) {
    corners_with_link_mode(true)
}

fn corners_with_link_mode(linked: bool) -> (Fixture, Rc<RefCell<LinkedCorners>>) {
    let host = Rc::new(RefCell::new(LinkedCorners { pair: START_CORNERS, events: Vec::new() }));
    let shown = Rc::clone(&host);
    let mut fixture = Fixture::new(move |ui| {
        let mut host = shown.borrow_mut();
        let (outer, inner) = host.pair;
        let shape = LiveShape::Star(StarProperties::new(180.0, 75.0, 5, outer).corner_radii(inner, linked));
        let appearance = ShapeAppearance::new(Paint::None, Paint::None, 0.0);
        let out = ShapePanel::new("Shape properties", &shape, &appearance, 72.0).show(ui);
        for event in out.events {
            if let Some(ShapeChange::StarCornerRadii { outer, inner }) = event.landed() {
                host.pair = (*outer, *inner);
            }
            host.events.push(event);
        }
    });
    fixture.settle();
    (fixture, host)
}

fn corner_pair(change: &ShapeChange) -> (f64, f64) {
    match change {
        ShapeChange::StarCornerRadii { outer, inner } => (*outer, *inner),
        other => panic!("expected a corner pair, got {other:?}"),
    }
}

#[trial]
fn a_linked_typed_corner_edit_keeps_the_unequal_pair_for_undo() {
    use craft_behavior::Mixed;

    for field in ["Outer corner radius", "Inner corner radius"] {
        let (mut fixture, host) = linked_corners();
        enter(&mut fixture, field, "10");
        let host = host.borrow();
        let [
            EditEvent::Begin { id, before: Mixed::Same(opening), .. },
            EditEvent::Update { id: preview, .. },
            EditEvent::Commit { id: ended, before: Mixed::Same(before), after, .. },
        ] = host.events.as_slice()
        else {
            panic!("{field}: one typed gesture, got {:?}", host.events);
        };
        assert_eq!((preview, ended), (id, id), "{field}: the host gets one undo step");
        assert_eq!(corner_pair(opening), START_CORNERS, "{field}: the typed edit starts with both original radii");
        assert_eq!(corner_pair(before), START_CORNERS, "{field}: undo restores both original radii");
        assert_eq!(corner_pair(after), (10.0, 10.0), "{field}: only the proposal is linked");
        assert_eq!(host.pair, corner_pair(after));
    }
}

#[trial]
fn a_linked_corner_scrub_preserves_the_starting_pair_through_feedback() {
    use craft_behavior::Mixed;

    for field in ["Outer corner radius", "Inner corner radius"] {
        for cancel in [false, true] {
            let (mut fixture, host) = linked_corners();
            let at = fixture.by_label(field).expect("the corner field").center();
            let by = egui::vec2(40.0, 0.0);
            fixture.drag_hold_at(at, by).settle();
            let proposal = host.borrow().pair;
            assert_ne!(proposal, START_CORNERS, "{field}: the host has applied a live proposal");
            assert_eq!(proposal.0, proposal.1, "{field}: linked feedback pairs both corners");

            if cancel {
                fixture.key(Key::Escape, Modifiers::NONE).settle();
            }
            fixture.release_at(at + by).settle();

            let host = host.borrow();
            let [EditEvent::Begin { id, before: Mixed::Same(before), .. }, middle @ .., terminal] = host.events.as_slice() else {
                panic!("{field}: a scrub with a beginning and a terminal event, got {:?}", host.events);
            };
            assert_eq!(corner_pair(before), START_CORNERS, "{field}: the gesture begins with both original radii");
            assert!(!middle.is_empty(), "{field}: the host observed updates");
            assert!(middle.iter().all(|event| matches!(event, EditEvent::Update { id: update, .. } if update == id)));
            if cancel {
                let EditEvent::Cancel { id: ended, before: Some(Mixed::Same(before)), .. } = terminal else {
                    panic!("{field}: Escape cancels once, got {terminal:?}");
                };
                assert_eq!(ended, id);
                assert_eq!(corner_pair(before), START_CORNERS, "{field}: cancellation restores both original radii");
                assert_eq!(host.pair, START_CORNERS, "{field}: the host reapplied the cancellation pair");
            } else {
                let EditEvent::Commit { id: ended, before: Mixed::Same(before), after, .. } = terminal else {
                    panic!("{field}: release commits once, got {terminal:?}");
                };
                assert_eq!(ended, id);
                assert_eq!(corner_pair(before), START_CORNERS, "{field}: commit keeps the same undo pair after feedback");
                assert_eq!(corner_pair(after), proposal, "{field}: commit keeps the linked preview at release");
                assert_eq!(host.pair, proposal);
            }
        }
    }
}

/// The linked corner snapshot is shown memory, not an entry that outlives its panel.
#[trial]
fn linked_star_corner_memory_is_evicted_when_the_panel_unmounts() {
    use craft_ui::testing::memory::slot_records;
    use std::cell::Cell;

    let unmount = |linked| {
        let visible = Rc::new(Cell::new(true));
        let shown = Rc::clone(&visible);
        let mut fixture = Fixture::new(move |ui| {
            if shown.get() {
                let star = StarProperties::new(180.0, 75.0, 5, 3.0).corner_radii(7.0, linked);
                let shape = LiveShape::Star(star);
                let appearance = ShapeAppearance::new(Paint::None, Paint::None, 0.0);
                let _ = ShapePanel::new("Shape properties", &shape, &appearance, 72.0).show(ui);
            }
        });
        fixture.settle();
        assert!(fixture.by_label("Inner corner radius").is_some(), "the two rows mounted");
        let mounted = slot_records(fixture.ctx());
        visible.set(false);
        fixture.advance(1.0);
        for _ in 0..4 {
            fixture.frame(Vec::new());
        }
        assert!(fixture.by_label("Inner corner radius").is_none(), "the panel unmounted");
        let unmounted = slot_records(fixture.ctx());
        assert!(unmounted < mounted, "the ordinary row owners reached their eviction grace");
        unmounted
    };

    assert_eq!(unmount(true), unmount(false), "removing the panel cannot leave orphaned linked-corner state");
}

#[trial]
fn linked_star_unlink_during_scrub_restores_starting_pair() {
    use craft_ui::testing::focus::AccessActionKind;
    use std::cell::Cell;

    for accessible in [true, false] {
        let state = Rc::new(RefCell::new(LinkedCorners { pair: START_CORNERS, events: Vec::new() }));
        let shown = Rc::clone(&state);
        let linked = Rc::new(Cell::new(true));
        let mode = Rc::clone(&linked);
        let mut fixture = Fixture::new(move |ui| {
            let mut host = shown.borrow_mut();
            let (outer, inner) = host.pair;
            let shape = LiveShape::Star(StarProperties::new(180.0, 75.0, 5, outer).corner_radii(inner, mode.get()));
            let appearance = ShapeAppearance::new(Paint::None, Paint::None, 0.0);
            for event in ShapePanel::new("Shape properties", &shape, &appearance, 72.0).show(ui).events {
                match event.landed() {
                    Some(ShapeChange::StarCornerRadii { outer, inner }) => host.pair = (*outer, *inner),
                    Some(ShapeChange::StarCornersLinked(next)) => mode.set(*next),
                    _ => {}
                }
                host.events.push(event);
            }
        });
        fixture.settle();
        let at = fixture.by_label("Outer corner radius").expect("outer caption").center();
        let delta = egui::vec2(40.0, 0.0);
        fixture.drag_hold_at(at, delta).settle();
        let preview = state.borrow().pair;
        assert_eq!(preview.0, preview.1);
        assert_ne!(preview, START_CORNERS, "the held scrub reached a live linked preview");
        let (id, before) = state
            .borrow()
            .events
            .iter()
            .find_map(|event| match event {
                EditEvent::Begin { id, before: craft_behavior::Mixed::Same(before), .. } => Some((*id, corner_pair(before))),
                _ => None,
            })
            .expect("the scrub begins");
        assert_eq!(before, START_CORNERS);
        if accessible {
            let toggle = fixture.by_label("Link corner radii").expect("the toggle is accessible");
            fixture.access(AccessActionKind::Click, &toggle).settle();
            assert!(state.borrow().events.iter().any(|event| matches!(event.landed(), Some(ShapeChange::StarCornersLinked(false)))));
        } else {
            linked.set(false);
            fixture.frame(Vec::new());
        }
        assert!(!linked.get(), "a mode change must actually reach the panel");
        fixture.key(Key::Escape, Modifiers::NONE).settle();
        fixture.release_at(at + delta).settle();

        let host = state.borrow();
        let cancels: Vec<_> = host
            .events
            .iter()
            .filter_map(|event| match event {
                EditEvent::Cancel { id: ended, before: Some(craft_behavior::Mixed::Same(before)), .. } if *ended == id => Some(corner_pair(before)),
                _ => None,
            })
            .collect();
        assert_eq!(cancels, [START_CORNERS], "same gesture must restore the opening pair, accessible={accessible}: {:?}", host.events);
        assert_eq!(host.pair, START_CORNERS);
        drop(host);
        enter(&mut fixture, "Outer corner radius", "10");
        assert_eq!(state.borrow().pair, (10.0, START_CORNERS.1), "link changes apply to the next edit");
    }
}

#[trial]
fn unlinked_star_scrub_cancel_preserves_independent_host_change() {
    check_unlinked_star_scrub(true);
}

#[trial]
fn unlinked_star_scrub_commit_preserves_independent_host_change_in_undo_pair() {
    check_unlinked_star_scrub(false);
}

fn check_unlinked_star_scrub(cancel: bool) {
    use craft_behavior::Mixed;

    for (field, edited) in [("Outer corner radius", 0), ("Inner corner radius", 1)] {
        let (mut fixture, state) = corners_with_link_mode(false);
        let at = fixture.by_label(field).expect("the corner field").center();
        let delta = egui::vec2(40.0, 0.0);
        fixture.drag_hold_at(at, delta).settle();
        let before = [START_CORNERS.0, START_CORNERS.1];
        let preview = state.borrow().pair;
        let preview = [preview.0, preview.1];
        let other = 1 - edited;
        assert_ne!(preview[edited], before[edited], "a real unlinked scrub reached a proposal");
        assert_eq!(preview[other], before[other], "the scrub did not edit the other field");
        let id = state.borrow().events[0].id().expect("a gesture began");
        let mut host_value = preview;
        host_value[other] = 91.0;
        state.borrow_mut().pair = (host_value[0], host_value[1]);
        fixture.frame(Vec::new());

        if cancel {
            fixture.key(Key::Escape, Modifiers::NONE).settle();
        }
        fixture.release_at(at + delta).settle();
        let host = state.borrow();
        let terminal = host.events.last().expect("the gesture ends");
        assert_eq!(terminal.id(), Some(id), "the other field did not replace the edited binding");
        let opening = match (cancel, terminal) {
            (true, EditEvent::Cancel { before: Some(Mixed::Same(before)), .. }) => before,
            (false, EditEvent::Commit { before: Mixed::Same(before), after, .. }) => {
                assert_eq!(corner_pair(after), (host_value[0], host_value[1]));
                before
            }
            _ => panic!("expected a normal terminal event: {terminal:?}"),
        };
        host_value[edited] = before[edited];
        assert_eq!(corner_pair(opening), (host_value[0], host_value[1]), "{field}: rollback only restores the edited corner");
        if cancel {
            assert_eq!(host.pair, corner_pair(opening), "{field}: the host reapplies Cancel without rewinding the independent field");
        }
    }
}
