//! The queue's row actions retain their item and the Jobs variant filters finished work.

use std::cell::RefCell;
use std::rc::Rc;

use craft_behavior::{EditEvent, Mixed, Selection};
use craft_timeline::ui::{RenderItemId, RenderQueueEvent, RenderQueueItem, RenderQueueList, RenderQueueLook, RenderQueueStyle, RenderStatus};
use craft_ui::contract::Bind;
use craft_ui::testing::{Fixture, Target, trial};
use egui::{Rect, pos2, vec2};

#[derive(Default)]
struct Seen {
    selection: Selection<RenderItemId>,
    finished: bool,
    events: Vec<RenderQueueEvent>,
}

fn item(id: u64, status: RenderStatus) -> RenderQueueItem {
    RenderQueueItem::new(RenderItemId::new(id), format!("Job {id}"), "out.mp4", "Preset", status)
}

fn fixture(items: Vec<RenderQueueItem>, style: RenderQueueStyle, look: RenderQueueLook) -> (Fixture, Rc<RefCell<Seen>>) {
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
    fixture.root_value(look);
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

/// The standard queue row keeps its buttons at its end, Cancel or Retry then Remove outermost, with no Up or Down: an
/// item moves by a drag.
#[trial]
fn a_standard_queue_row_ends_with_cancel_or_retry_then_remove() {
    let (mut fixture, seen) = fixture(
        vec![item(1, RenderStatus::Ready), item(2, RenderStatus::encoding(0.4, None)), item(3, RenderStatus::failed("error", None))],
        RenderQueueStyle::Queue,
        RenderQueueLook::Standard,
    );
    for id in 1..=3 {
        for part in ["up", "down"] {
            assert!(fixture.tree().find_key(&format!("k.item.{id}.{part}")).is_empty(), "no {part} on item {id}");
        }
    }
    assert!(fixture.tree().is_disabled_key(target(&fixture, "k.item.2.remove").node), "an encoding item's Remove is disabled");
    let (remove, retry) = (target(&fixture, "k.item.3.remove").rect.center().x, target(&fixture, "k.item.3.retry").rect.center().x);
    assert!(retry < remove, "Retry comes before Remove, which ends the row");
    click(&mut fixture, "k.item.2.cancel");
    click(&mut fixture, "k.item.3.retry");
    let seen = seen.borrow();
    let actions: Vec<_> = seen.events.iter().filter(|event| !matches!(event, RenderQueueEvent::Selection(_))).collect();
    assert!(
        matches!(actions.as_slice(), [RenderQueueEvent::Cancel(a), RenderQueueEvent::Retry(b)] if *a == RenderItemId::new(2) && *b == RenderItemId::new(3))
    );
}

#[trial]
fn a_stacked_queue_rows_buttons_report_their_item_in_order() {
    let (mut fixture, seen) = fixture(
        vec![item(1, RenderStatus::Ready), item(2, RenderStatus::encoding(0.4, None)), item(3, RenderStatus::failed("error", None))],
        RenderQueueStyle::Queue,
        RenderQueueLook::Stacked,
    );
    for key in ["k.item.1.up", "k.item.2.up", "k.item.2.down", "k.item.3.down", "k.item.2.remove"] {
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

/// An ended row says what the app says of it, in either look, and one that made a file has the button for it.
#[trial]
fn an_ended_row_says_its_result_and_reveals_its_file() {
    for look in [RenderQueueLook::Stacked, RenderQueueLook::Standard] {
        let (mut fixture, seen) = fixture(
            vec![
                item(1, RenderStatus::Done).with_result("Check the file").needing_attention(true).revealable(true),
                item(2, RenderStatus::failed("error", None)),
                item(3, RenderStatus::Ready).with_result("Not yet").revealable(true),
            ],
            RenderQueueStyle::Queue,
            look,
        );
        let painted: String = fixture.texts().iter().map(|run| run.text.clone()).collect::<Vec<_>>().join(" | ");
        assert!(painted.contains("Check the file"), "{look:?}: {painted}");
        assert!(!painted.contains("Not yet"), "a waiting item has no result: {painted}");
        for key in ["k.item.2.reveal", "k.item.3.reveal"] {
            assert!(fixture.tree().find_key(key).is_empty(), "{look:?}: no file, no {key}");
        }
        click(&mut fixture, "k.item.1.reveal");
        let moves = fixture.tree().find_key("k.item.1.up").len() + fixture.tree().find_key("k.item.1.down").len();
        assert_eq!(moves, 0, "{look:?}: the row's room goes to its file");
        assert!(seen.borrow().events.iter().any(|event| matches!(event, RenderQueueEvent::Reveal(id) if *id == RenderItemId::new(1))), "{look:?}");
    }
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
        RenderQueueLook::Standard,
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

/// The strip shows each job's own actions under the item's key: a running job's Cancel, a result's Show in file manager
/// (only when the app can open it) and Dismiss, a failed job's Dismiss. A cancelled job leaves the strip, finished rows
/// stay with no checkbox, and each button reports its item in click order.
#[trial]
fn the_strip_variant_shows_results_and_reports_each_rows_actions() {
    let keyed = |id: u64, status: RenderStatus, key: &str| item(id, status).automation_key(key);
    let (mut fixture, seen) = fixture(
        vec![
            keyed(1, RenderStatus::working(Some(0.4), "Rendering 40%"), "jobs.1"),
            keyed(2, RenderStatus::Done, "jobs.done.2").revealable(true),
            keyed(3, RenderStatus::Done, "jobs.done.3"),
            keyed(4, RenderStatus::failed("error", None), "jobs.done.4"),
            keyed(5, RenderStatus::cancelled(None), "jobs.done.5"),
        ],
        RenderQueueStyle::Strip,
        RenderQueueLook::Standard,
    );
    let absent = |fixture: &Fixture, key: &str| fixture.tree().find_key(key).is_empty();
    // The trial's shell is a native one, which has a file manager.
    // PLAN: the fixture has no hook to run on a shell without `Caps::FILE_SYSTEM` (a web build), so the trial cannot
    // drive the gate's other side; owner: craft-ui-contract testing (unowned).
    for (key, present, missing) in [
        ("jobs.1", &["cancel"][..], &["reveal", "dismiss"][..]),
        ("jobs.done.2", &["reveal", "dismiss"][..], &["cancel"][..]),
        ("jobs.done.3", &["dismiss"][..], &["cancel", "reveal"][..]),
        ("jobs.done.4", &["dismiss"][..], &["cancel", "reveal"][..]),
    ] {
        target(&fixture, key);
        for part in present {
            target(&fixture, &format!("{key}.{part}"));
        }
        for part in missing {
            assert!(absent(&fixture, &format!("{key}.{part}")), "{key} has no {part}");
        }
    }
    assert!(absent(&fixture, "jobs.done.5") && absent(&fixture, "jobs.done.5.dismiss"), "a cancelled job is not shown");
    for key in ["k.showFinished", "k.start", "k.item.1", "k.item.2"] {
        assert!(absent(&fixture, key), "{key} is not in the strip");
    }
    for key in ["jobs.1.cancel", "jobs.done.2.reveal", "jobs.done.2.dismiss", "jobs.done.4.dismiss"] {
        click(&mut fixture, key);
    }
    let id = RenderItemId::new;
    assert_eq!(
        seen.borrow().events,
        vec![RenderQueueEvent::Cancel(id(1)), RenderQueueEvent::Reveal(id(2)), RenderQueueEvent::Remove(id(2)), RenderQueueEvent::Remove(id(4))]
    );
    // Given a body, the strip is a layer at the body's end-bottom corner, inside it.
    let body = Rect::from_min_max(pos2(100.0, 100.0), pos2(700.0, 500.0));
    let shown = vec![keyed(1, RenderStatus::working(Some(0.4), "Rendering 40%"), "jobs.1")];
    let mut cornered = Fixture::new(move |ui| {
        let _ = RenderQueueList::new("Queue", &shown, Bind::kept()).style(RenderQueueStyle::Strip).corner(body).show(ui);
    });
    cornered.room(vec2(1200.0, 800.0)).settle();
    let rect = target(&cornered, "jobs.1").rect;
    assert!(body.contains_rect(rect), "the strip stands inside the body: {rect:?} in {body:?}");
    assert!(rect.center().x > body.center().x && rect.center().y > body.center().y, "at its end-bottom corner: {rect:?}");
}

/// The job strip (L-220, K50) reads as production's: a running job's name with its state on one line and its Cancel on
/// the bar's line under them; a failed job is titled "‹name› failed" over its reason, which is no longer "Failed: …";
/// and the strip is a toast card wide (`size.card.width`), so an app that sets the card wider widens the strip.
#[trial]
fn the_strip_puts_cancel_beside_the_bar_titles_a_failure_and_is_a_card_wide() {
    use craft_theme::{AppSizes, SizeValue};
    use craft_ui::runtime::env::RootEnv;
    use std::sync::Arc;
    let keyed = |id: u64, status: RenderStatus, key: &str| item(id, status).automation_key(key);
    let (fixture, _) = fixture(
        vec![keyed(1, RenderStatus::working(Some(0.4), "Rendering 40%"), "jobs.1"), keyed(4, RenderStatus::failed("disk full", None), "jobs.done.4")],
        RenderQueueStyle::Strip,
        RenderQueueLook::Standard,
    );
    let text = |run: &str| fixture.texts().iter().find(|painted| painted.text == run).map(|painted| painted.rect);
    let name = text("Job 1").expect("the running job's name is painted");
    let state = text("Rendering 40%").expect("the running job's state is painted");
    assert!(state.y_range().contains(name.center().y), "the state stands on the name's line: {state:?} by {name:?}");
    let cancel = target(&fixture, "jobs.1.cancel").rect;
    assert!(cancel.top() >= name.bottom() - 0.5, "Cancel stands on the bar's line under the name: {cancel:?} under {name:?}");
    let title = text("Job 4 failed").expect("the failed job is titled as failed");
    let reason = text("disk full").expect("the reason is painted");
    assert!(reason.top() >= title.bottom() - 0.5, "the reason stands under the title: {reason:?} under {title:?}");
    assert!(fixture.texts().iter().all(|painted| !painted.text.starts_with("Failed:")), "no \"Failed:\" reason line");

    let width = |card: Option<f32>| {
        let body = Rect::from_min_max(pos2(0.0, 0.0), pos2(1100.0, 700.0));
        let shown = vec![keyed(1, RenderStatus::working(Some(0.4), "Rendering 40%"), "jobs.1")];
        let mut cornered = Fixture::new(move |ui| {
            let _ = RenderQueueList::new("Queue", &shown, Bind::kept()).style(RenderQueueStyle::Strip).corner(body).show(ui);
        });
        let mut root = RootEnv::default();
        if let Some(card) = card {
            let mut sizes = AppSizes::default();
            sizes.all.insert("size.card.width".to_owned(), SizeValue::Number(card));
            root.sizes = Arc::new(sizes);
        }
        cornered.root(root).room(vec2(1200.0, 800.0)).settle();
        target(&cornered, "jobs.1").rect.width()
    };
    let built_in = width(None);
    let wider = width(Some(built_in * 1.5));
    assert!(wider > built_in + 1.0, "a wider card widens the strip: {wider} against {built_in}");
}

/// In the stacked look each queue item is a card lifted off the column, the first item too, where rows that only
/// alternate their fill leave the first one bare.
#[trial]
fn a_stacked_queue_shows_its_first_item_as_a_card() {
    let (mut fixture, _) =
        fixture(vec![item(1, RenderStatus::Ready), item(2, RenderStatus::Ready)], RenderQueueStyle::Queue, RenderQueueLook::Stacked);
    let up = target(&fixture, "k.item.1.up").rect.center();
    fn flat(shape: egui::Shape, out: &mut Vec<egui::Shape>) {
        match shape {
            egui::Shape::Vec(shapes) => shapes.into_iter().for_each(|shape| flat(shape, out)),
            shape => out.push(shape),
        }
    }
    let mut shapes = Vec::new();
    fixture.frame_shapes().into_iter().for_each(|shape| flat(shape, &mut shapes));
    let card = shapes.iter().any(|shape| match shape {
        // The card: a fill round the item's lines and buttons, shorter than the list.
        egui::Shape::Rect(rect) => rect.fill.a() > 0 && rect.rect.contains(up) && (30.0..200.0).contains(&rect.rect.height()),
        egui::Shape::Path(path) => {
            path.fill.a() > 0 && path.visual_bounding_rect().contains(up) && (30.0..200.0).contains(&path.visual_bounding_rect().height())
        }
        _ => false,
    });
    assert!(card, "a filled card stands under the first item's buttons");
}

/// The largest glyph side the icon buttons of a running job's row resolve to under `glyph`.
fn cancel_glyph_side(glyph: craft_timeline::ui::JobCancelGlyph) -> f32 {
    let (mut fixture, _) = fixture(vec![item(1, RenderStatus::encoding(0.4, None))], RenderQueueStyle::Jobs, RenderQueueLook::Standard);
    fixture.root_value(glyph).settle();
    target(&fixture, "k.item.1.cancel");
    fixture
        .styles_of(std::any::type_name::<craft_ui::buttons::IconButton<'static>>())
        .iter()
        .filter_map(|seen| seen.looks.icons.first().map(|icon| icon.side))
        .fold(0.0, f32::max)
}

/// A running job's cancel cross is a control's glyph by default and a tool rail's, larger, under
/// `JobCancelGlyph::Large` (FilmCraft's Progress panel).
#[trial]
fn a_large_job_cancel_glyph_is_larger_than_the_controls() {
    use craft_timeline::ui::JobCancelGlyph;
    let (control, large) = (cancel_glyph_side(JobCancelGlyph::Control), cancel_glyph_side(JobCancelGlyph::Large));
    assert!(large > control, "the large cross ({large}) is larger than the control glyph ({control})");
}

fn why(fixture: &Fixture, key: &str) -> (bool, String) {
    let node = target(fixture, key).node;
    let tree = fixture.tree();
    (tree.is_disabled_key(node), tree.description_of(node).unwrap_or_default().to_owned())
}

/// A button that is off says why.
#[trial]
fn a_queue_button_that_is_off_says_why() {
    let (fixture, _) = fixture(
        vec![item(1, RenderStatus::encoding(0.4, None)), item(2, RenderStatus::cancelled(None))],
        RenderQueueStyle::Queue,
        RenderQueueLook::Stacked,
    );
    for (key, reason) in [
        ("k.item.1.up", "Not while it is running."),
        ("k.item.1.down", "Not while it is running."),
        ("k.item.1.remove", "Not while it is running."),
        ("k.item.2.down", "Already last."),
        ("k.start", "Nothing is waiting."),
        ("k.stop", "The queue is not running."),
    ] {
        assert_eq!(why(&fixture, key), (true, reason.to_owned()), "{key}");
    }
    let (fixture, _) = self::fixture(vec![item(1, RenderStatus::Ready)], RenderQueueStyle::Queue, RenderQueueLook::Stacked);
    assert_eq!(why(&fixture, "k.item.1.up"), (true, "Already first.".to_owned()));
    assert_eq!(why(&fixture, "k.clear"), (true, "Nothing has finished.".to_owned()));
}

/// While the app says why nothing can start, Start Queue and Retry are off and say it.
#[trial]
fn a_blocked_queue_starts_nothing_and_says_why() {
    let items = vec![item(1, RenderStatus::Ready), item(2, RenderStatus::cancelled(None))];
    let mut selection = Selection::default();
    let mut fixture = Fixture::new(move |ui| {
        let _ = RenderQueueList::new("Queue", &items, Bind::bound(&mut selection)).blocked("An export is running.").automation_key("k").show(ui);
    });
    fixture.root_value(RenderQueueLook::Stacked);
    fixture.room(vec2(400.0, 800.0)).settle();
    for key in ["k.start", "k.item.2.retry"] {
        assert_eq!(why(&fixture, key), (true, "An export is running.".to_owned()), "{key}");
    }
}

/// In the narrow stacked column the state is read first, and a failure's reason is not cut off.
#[trial]
fn a_narrow_row_keeps_its_state_and_its_failure() {
    let long = "The disk that holds the folder ran out of room";
    let (mut fixture, _) = fixture(
        vec![item(1, RenderStatus::encoding(0.4, Some(std::time::Duration::from_secs(15)))), item(2, RenderStatus::failed(long, None))],
        RenderQueueStyle::Queue,
        RenderQueueLook::Stacked,
    );
    fixture.room(vec2(300.0, 800.0)).settle();
    let texts = fixture.texts();
    let run = |start: &str| texts.iter().find(|run| run.text.starts_with(start)).unwrap_or_else(|| panic!("no {start}: {texts:?}"));
    let state = run("Encoding 40%");
    assert!(!state.elided && state.text.contains("15 s left"), "{texts:?}");
    let failed = run("Failed: ");
    assert!(!failed.elided && failed.text.contains(long), "{texts:?}");
}

/// A column too narrow for the three queue buttons puts them on further lines; none loses its words.
#[trial]
fn a_narrow_queue_keeps_its_buttons_words() {
    let (mut fixture, _) = fixture(vec![item(1, RenderStatus::encoding(0.4, None))], RenderQueueStyle::Queue, RenderQueueLook::Stacked);
    fixture.room(vec2(170.0, 500.0)).settle();
    let texts = fixture.texts();
    for words in ["Start Queue", "Stop", "Clear Finished"] {
        let run = texts.iter().find(|run| run.text == words).unwrap_or_else(|| panic!("no {words}: {texts:?}"));
        assert!(!run.elided, "{texts:?}");
    }
}

/// A queue told to stop keeps Stop off while its export is still being written, and says so.
#[trial]
fn a_stopping_queue_has_stop_off_and_says_why() {
    let items = vec![item(1, RenderStatus::encoding(0.4, None))];
    let mut selection = Selection::default();
    let mut fixture = Fixture::new(move |ui| {
        let _ = RenderQueueList::new("Queue", &items, Bind::bound(&mut selection)).running(true).stopping(true).automation_key("k").show(ui);
    });
    fixture.root_value(RenderQueueLook::Stacked);
    fixture.room(vec2(400.0, 800.0)).settle();
    assert_eq!(why(&fixture, "k.stop"), (true, "The queue is already stopping.".to_owned()));
}

/// An item that wants a look has its status in another ink, in the standard rows and in a job list as in the narrow ones.
#[trial]
fn an_item_that_wants_a_look_is_toned_in_every_layout() {
    for style in [RenderQueueStyle::Queue, RenderQueueStyle::Jobs] {
        let ink = |attention: bool| {
            let items = vec![item(1, RenderStatus::Done).with_result("Check the file").needing_attention(attention)];
            let (mut selection, mut finished) = (Selection::default(), true);
            let mut fixture = Fixture::new(move |ui| {
                let _ = RenderQueueList::new("Queue", &items, Bind::bound(&mut selection))
                    .style(style)
                    .show_finished(Bind::bound(&mut finished))
                    .show(ui);
            });
            fixture.root_value(RenderQueueLook::Standard);
            fixture.room(vec2(1200.0, 800.0)).settle();
            fixture
                .frame_shapes()
                .iter()
                .find_map(|shape| match shape {
                    egui::Shape::Text(run) if run.galley.text().contains("Check the file") => {
                        let ink = run.override_text_color.or_else(|| run.galley.job.sections.first().map(|s| s.format.color));
                        Some(ink.filter(|color| *color != egui::Color32::PLACEHOLDER).unwrap_or(run.fallback_color))
                    }
                    _ => None,
                })
                .expect("the result is painted")
        };
        assert_ne!(ink(true), ink(false), "{style:?}");
    }
}
