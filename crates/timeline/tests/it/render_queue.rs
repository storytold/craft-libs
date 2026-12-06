//! The queue's row actions retain their item and the Jobs variant filters finished work.

use std::cell::RefCell;
use std::rc::Rc;

use craft_behavior::{EditEvent, Mixed, Selection};
use craft_timeline::ui::{RenderItemId, RenderQueueEvent, RenderQueueItem, RenderQueueList, RenderQueueStyle, RenderStatus};
use craft_ui::contract::Bind;
use craft_ui::testing::{Fixture, Target, trial};
use egui::vec2;

#[derive(Default)]
struct Seen {
    selection: Selection<RenderItemId>,
    finished: bool,
    events: Vec<RenderQueueEvent>,
}

fn item(id: u64, status: RenderStatus) -> RenderQueueItem {
    RenderQueueItem::new(RenderItemId::new(id), format!("Job {id}"), "out.mp4", "Preset", status)
}

fn fixture(items: Vec<RenderQueueItem>, style: RenderQueueStyle) -> (Fixture, Rc<RefCell<Seen>>) {
    let seen = Rc::new(RefCell::new(Seen::default()));
    let state = seen.clone();
    let mut fixture = Fixture::new(move |ui| {
        if ui.ctx().current_pass_index() == 0 {
            ui.ctx().request_discard("the trial reruns each input frame");
        }
        let mut state = state.borrow_mut();
        let Seen { selection, finished, events } = &mut *state;
        let out = RenderQueueList::new("Queue", &items, Bind::bound(selection))
            .style(style)
            .show_finished(Bind::bound(finished))
            .automation_key("k")
            .show(ui);
        events.extend(out.events);
    });
    fixture.room(vec2(1200.0, 800.0));
    fixture.settle();
    (fixture, seen)
}

fn target(fixture: &Fixture, key: &str) -> Target {
    let nodes = fixture.tree().find_key(key);
    assert_eq!(nodes.len(), 1, "one node for {key}");
    fixture.target(nodes[0]).expect("keyed node has bounds")
}

fn click(fixture: &mut Fixture, key: &str) {
    let node = target(fixture, key);
    fixture.click(&node);
}

#[trial]
fn queue_row_buttons_report_their_item_in_order() {
    let (mut fixture, seen) = fixture(
        vec![item(1, RenderStatus::Ready), item(2, RenderStatus::encoding(0.4, None)), item(3, RenderStatus::failed("error", None))],
        RenderQueueStyle::Queue,
    );
    for key in ["k.item.1.up", "k.item.2.up", "k.item.3.down", "k.item.2.remove"] {
        assert!(fixture.tree().is_disabled_key(target(&fixture, key).node), "{key} is disabled");
    }
    let positions: Vec<_> =
        ["up", "down", "retry", "remove"].iter().map(|part| target(&fixture, &format!("k.item.3.{part}")).rect.center().x).collect();
    assert!(positions.windows(2).all(|pair| pair[0] < pair[1]), "row actions follow their reading order");
    for key in ["k.item.3.up", "k.item.1.down", "k.item.2.cancel", "k.item.3.retry", "k.item.1.remove"] {
        click(&mut fixture, key);
    }
    let seen = seen.borrow();
    let actions: Vec<_> = seen.events.iter().filter(|event| !matches!(event, RenderQueueEvent::Selection(_))).collect();
    assert_eq!(actions.len(), 5);
    for (event, id, from, to) in [(actions[0], 3, 2, 1), (actions[1], 1, 0, 1)] {
        match event {
            RenderQueueEvent::Reorder(EditEvent::Set { before: Mixed::Same(before), after, .. }) => {
                assert_eq!(before.key, RenderItemId::new(id));
                assert_eq!(before.to, from);
                assert_eq!(after.to, to);
                assert_eq!(after.keys, vec![RenderItemId::new(id)]);
            }
            _ => panic!("expected a reorder"),
        }
    }
    assert!(matches!(actions[2], RenderQueueEvent::Cancel(id) if *id == RenderItemId::new(2)));
    assert!(matches!(actions[3], RenderQueueEvent::Retry(id) if *id == RenderItemId::new(3)));
    assert!(matches!(actions[4], RenderQueueEvent::Remove(id) if *id == RenderItemId::new(1)));
}

/// A queue started from its Start button whose items then finish settles: every frame after runs one pass. A row's
/// Cancel turns to Retry, whose least is not the one the queue's body kept for that button; the body once never
/// dropped it (the button is hosted behind the row's boundary), so each frame asked egui to run its pass again.
#[trial]
fn a_queue_whose_items_finish_settles() {
    let items = Rc::new(RefCell::new(vec![item(1, RenderStatus::Ready), item(2, RenderStatus::Ready)]));
    let (shown, running) = (items.clone(), Rc::new(RefCell::new(false)));
    let shown_running = running.clone();
    let mut selection = Selection::default();
    let mut fixture = Fixture::new(move |ui| {
        let items = shown.borrow();
        let out = RenderQueueList::new("Queue", &items, Bind::bound(&mut selection)).running(*shown_running.borrow()).automation_key("k").show(ui);
        if out.events.iter().any(|event| matches!(event, RenderQueueEvent::Start)) {
            *shown_running.borrow_mut() = true;
        }
    });
    fixture.room(vec2(340.0, 800.0)).settle();
    click(&mut fixture, "k.start");
    fixture.settle();
    assert!(*running.borrow(), "Start started the queue");
    *items.borrow_mut() = vec![item(1, RenderStatus::encoding(0.5, None)), item(2, RenderStatus::Ready)];
    fixture.settle();
    *items.borrow_mut() = vec![item(1, RenderStatus::Done), item(2, RenderStatus::failed("I/O: /dev/null/fail.wav: Not a directory", None))];
    *running.borrow_mut() = false;
    fixture.settle();
    let passes: Vec<usize> = (0..4).map(|_| fixture.frame(Vec::new()).passes()).collect();
    assert!(passes.iter().all(|&passes| passes == 1), "each settled frame runs one pass: {passes:?}");
}

#[trial]
fn the_jobs_variant_hides_finished_rows_and_cancels_only_running_ones() {
    let (mut fixture, seen) = fixture(
        vec![
            item(1, RenderStatus::Ready),
            item(2, RenderStatus::working(None, "Working")),
            item(3, RenderStatus::encoding(0.5, None)),
            item(4, RenderStatus::Done),
            item(5, RenderStatus::failed("error", None)),
            item(6, RenderStatus::cancelled(None)),
        ],
        RenderQueueStyle::Jobs,
    );
    for id in 1..=3 {
        target(&fixture, &format!("k.item.{id}.cancel"));
        for part in ["up", "down", "retry", "remove"] {
            assert!(fixture.tree().find_key(&format!("k.item.{id}.{part}")).is_empty());
        }
    }
    for id in 4..=6 {
        assert!(fixture.tree().find_key(&format!("k.item.{id}")).is_empty());
    }
    for part in ["start", "stop", "clear"] {
        assert!(fixture.tree().find_key(&format!("k.{part}")).is_empty());
    }
    click(&mut fixture, "k.item.2.cancel");
    assert!(seen.borrow().events.iter().any(|event| matches!(event, RenderQueueEvent::Cancel(id) if *id == RenderItemId::new(2))));
    click(&mut fixture, "k.showFinished");
    fixture.settle();
    assert!(seen.borrow().finished);
    for id in 4..=6 {
        target(&fixture, &format!("k.item.{id}"));
        for part in ["cancel", "retry", "remove", "up", "down"] {
            assert!(fixture.tree().find_key(&format!("k.item.{id}.{part}")).is_empty());
        }
    }
}
