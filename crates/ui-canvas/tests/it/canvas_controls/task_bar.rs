//! The contextual task bar (N6): hung centred under its anchor's screen bounds, following the anchor with the offset
//! the grip gave it, reset and pinned from its More menu, and kept inside the canvas area whatever place it is given.
//! A fixed bar neither moves nor has a menu, and an edge bar sits at the canvas view's top edge.

use craft_behavior::CanvasView;
use craft_behavior::kurbo::{Point, Vec2 as DocVec};
use craft_behavior::overlay::{Align, Side};
use craft_ui::bars::BarEdge;
use craft_ui::buttons::Button;
use craft_ui::canvas_controls::{TaskBar, TaskBarDismiss, TaskBarGrip, TaskBarHang, TaskBarPlace};
use craft_ui::contract::{Bind, Entry, Show as _};
use craft_ui::menu::{GroupItem, PanelRow};
use craft_ui::runtime::commands::{CommandRef, EditCommands};
use craft_ui::testing::canvas_story::{StoryDocument, on_canvas, on_canvas_view};
use craft_ui::testing::pointer::{moved, press, release};
use craft_ui::testing::{Fixture, trial};
use egui::{Rect, Vec2};
use std::cell::{Cell, RefCell};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::rc::Rc;

const SLACK: f32 = 1.5;

/// What the trial's canvas shows and what the bar reported in the last pass.
#[derive(Clone)]
struct Scene {
    /// The anchor, in document points: a crop frame's corners.
    anchor: Vec<Point>,
    place: TaskBarPlace,
    /// The anchor's bounds on screen.
    bounds: Rect,
    /// The canvas rect the bar is kept in.
    area: Rect,
    /// The bar's rect.
    rect: Rect,
    /// How many times the host's leading action was selected.
    leading_actions: usize,
    leading_action_indices: Vec<usize>,
}

/// A scene with the frame at its start and no place.
fn scene() -> Rc<RefCell<Scene>> {
    Rc::new(RefCell::new(Scene {
        anchor: frame(DocVec::ZERO),
        place: TaskBarPlace::default(),
        bounds: Rect::NOTHING,
        area: Rect::NOTHING,
        rect: Rect::NOTHING,
        leading_actions: 0,
        leading_action_indices: Vec::new(),
    }))
}

/// A frame of the story document, moved by `by` document points. It lies high on the story canvas (360 points tall),
/// so the bar hangs below it after every move and drop the trial makes.
fn frame(by: DocVec) -> Vec<Point> {
    [(120.0, 40.0), (520.0, 40.0), (520.0, 200.0), (120.0, 200.0)].into_iter().map(|(x, y)| Point::new(x, y) + by).collect()
}

/// A frame low on the story canvas: below it the canvas has no room for a bar.
fn low_frame() -> Vec<Point> {
    [(120.0, 290.0), (520.0, 290.0), (520.0, 390.0), (120.0, 390.0)].into_iter().map(|(x, y)| Point::new(x, y)).collect()
}

/// A frame far larger than the story canvas, as a crop frame on a document zoomed past the view: it leaves no room for
/// a bar above or below it.
fn filling_frame() -> Vec<Point> {
    [(-2000.0, -2000.0), (3000.0, -2000.0), (3000.0, 3000.0), (-2000.0, 3000.0)].into_iter().map(|(x, y)| Point::new(x, y)).collect()
}

/// A canvas that shows the bar for the scene's anchor and place, with the More menu before a Done button: a movable
/// bar, or a `fixed` one, which takes no place.
fn fixture(scene: &Rc<RefCell<Scene>>, fixed: bool) -> Fixture {
    fixture_inner(scene, fixed, |bar| bar)
}

/// A canvas that shows the bar for the scene's anchor and place, set up by `configure`, with the More menu before a
/// Done button.
fn fixture_with(scene: &Rc<RefCell<Scene>>, configure: impl for<'a> Fn(TaskBar<'a>) -> TaskBar<'a> + 'static) -> Fixture {
    fixture_inner(scene, false, configure)
}

fn fixture_inner(scene: &Rc<RefCell<Scene>>, fixed: bool, configure: impl for<'a> Fn(TaskBar<'a>) -> TaskBar<'a> + 'static) -> Fixture {
    let shared = Rc::clone(scene);
    let mut fixture = Fixture::new(move |ui| {
        let _ = on_canvas(ui, |ui, area, view| {
            let mut held = shared.borrow_mut();
            let scene = &mut *held;
            scene.bounds = Rect::from_points(&scene.anchor.iter().map(|point| view.to_screen(*point)).collect::<Vec<_>>());
            scene.area = area;
            let bar = if fixed {
                TaskBar::fixed("Crop", &scene.anchor)
            } else {
                configure(TaskBar::new("Crop", &scene.anchor, Bind::bound(&mut scene.place)))
            };
            let shown = bar.show(ui, area, |ui, cx| {
                cx.more_menu(ui);
                let _ = Button::new("Done").show(ui);
            });
            scene.rect = shown.output.rect;
            scene.leading_actions += usize::from(shown.output.leading_action);
            scene.leading_action_indices.extend(shown.output.leading_action_index);
            shown.output
        });
    });
    fixture.room(Vec2::new(1120.0, 720.0));
    fixture
}

fn seen(scene: &Rc<RefCell<Scene>>) -> Scene {
    scene.borrow().clone()
}

/// What the selection bar trials' canvas shows and what the bar reported.
#[derive(Clone)]
struct Pick {
    /// The anchor in document points; empty once the bar closed, so the caller stops showing it.
    anchor: Vec<Point>,
    /// The anchor sits at the top edge of the canvas area instead of in its middle.
    at_top: bool,
    dismiss: TaskBarDismiss,
    bounds: Rect,
    area: Rect,
    rect: Rect,
    /// The bar reported a close in some pass.
    closed: bool,
}

/// A canvas that shows a selection bar over the pick's anchor, with one button.
fn pick_fixture(pick: &Rc<RefCell<Pick>>) -> Fixture {
    let shared = Rc::clone(pick);
    let mut fixture = Fixture::new(move |ui| {
        let _ = on_canvas(ui, |ui, area, view| {
            let mut held = shared.borrow_mut();
            let pick = &mut *held;
            if pick.at_top && !pick.closed {
                let origin = view.to_screen(Point::ZERO);
                let scale = f64::from(view.to_screen(Point::new(1.0, 0.0)).x - origin.x);
                let y = f64::from(area.min.y + 2.0 - origin.y) / scale;
                pick.anchor = [(120.0, y), (520.0, y), (520.0, y + 30.0), (120.0, y + 30.0)].map(|(x, y)| Point::new(x, y)).to_vec();
            }
            pick.bounds = Rect::from_points(&pick.anchor.iter().map(|point| view.to_screen(*point)).collect::<Vec<_>>());
            pick.area = area;
            let shown = TaskBar::selection("Selection", &pick.anchor).dismiss(pick.dismiss).show(ui, area, |ui, _| {
                let _ = Button::new("Bold").show(ui);
            });
            pick.rect = shown.output.rect;
            if shown.output.closed {
                pick.closed = true;
                pick.anchor.clear();
            }
            shown.output
        });
    });
    fixture.room(Vec2::new(1120.0, 720.0));
    fixture
}

fn picked(pick: &Rc<RefCell<Pick>>) -> Pick {
    pick.borrow().clone()
}

/// A pick over a frame lowered to leave room above it for the bar, so the bar hangs above until `at_top` moves it.
fn new_pick(dismiss: TaskBarDismiss, at_top: bool) -> Rc<RefCell<Pick>> {
    Rc::new(RefCell::new(Pick {
        anchor: frame(DocVec::new(0.0, 80.0)),
        at_top,
        dismiss,
        bounds: Rect::NOTHING,
        area: Rect::NOTHING,
        rect: Rect::NOTHING,
        closed: false,
    }))
}

fn centred_under_anchor(scene: &Scene) -> bool {
    (scene.rect.center().x - scene.bounds.center().x).abs() < SLACK && scene.rect.top() > scene.bounds.bottom()
}

fn inside_area(scene: &Scene) -> bool {
    scene.area.expand(SLACK).contains_rect(scene.rect)
}

#[trial]
fn a_wrapped_task_bar_hides_when_the_canvas_is_too_short() {
    let height = Rc::new(Cell::new(280.0));
    let canvas_height = Rc::clone(&height);
    let mut fixture = Fixture::new(move |ui| {
        let _ = on_canvas(ui, |ui, mut area, _| {
            area.set_width(160.0);
            area.set_height(canvas_height.get());
            TaskBar::at_edge("Test tools", Align::Start).show(ui, area, |ui, _| {
                for label in ["Rotate", "Horizontal flip", "Show overlay", "Finish"] {
                    let _ = Button::new(label).show(ui);
                }
            })
        });
    });
    fixture.room(Vec2::new(1120.0, 720.0));
    fixture.settle();
    let first = fixture.by_label("Rotate").expect("the first action shows");
    let last = fixture.by_label("Finish").expect("the last action shows");
    assert!(last.rect.top() > first.rect.bottom(), "the actions wrap onto another row");

    height.set((last.rect.bottom() - first.rect.top()) / 2.0);
    fixture.settle();
    assert!(fixture.by_label("Finish").is_none(), "the wrapped bar keeps the area below the canvas clear");

    height.set(280.0);
    fixture.settle();
    assert!(fixture.by_label("Finish").is_some(), "the bar returns when its rows fit");
}

/// Opens the More menu and runs its row `row`.
fn pick(fixture: &mut Fixture, row: &str) {
    let more = fixture.by_label("More options").expect("the bar has its More button");
    fixture.click(&more).settle();
    let row = fixture.by_label(row).expect("the More menu lists the row");
    fixture.click(&row).settle();
}

#[trial]
fn a_selection_bar_hangs_above_its_anchor_flips_below_without_room_and_cannot_be_moved() {
    let pick = new_pick(TaskBarDismiss::Close, false);
    let mut fixture = pick_fixture(&pick);
    fixture.settle();
    let above = picked(&pick);
    assert!(above.rect.is_positive(), "the bar shows: {:?}", above.rect);
    assert!(above.rect.bottom() <= above.bounds.top() + SLACK, "above the anchor {:?}: {:?}", above.bounds, above.rect);
    assert!((above.rect.center().x - above.bounds.center().x).abs() < SLACK, "centred on the anchor");

    // A press and drag on the bar's own edge, away from its button, moves nothing: it has no move band.
    fixture.drag_at(above.rect.min + Vec2::new(1.0, 1.0), Vec2::new(-100.0, 60.0)).settle();
    let dragged = picked(&pick);
    assert!((dragged.rect.min - above.rect.min).length() < SLACK, "a drag on the bar leaves it: {:?} then {:?}", above.rect, dragged.rect);

    pick.borrow_mut().at_top = true;
    fixture.settle();
    let flipped = picked(&pick);
    assert!(flipped.rect.top() >= flipped.bounds.bottom() - SLACK, "below the anchor {:?} with no room above: {:?}", flipped.bounds, flipped.rect);
    assert!(flipped.area.expand(SLACK).contains_rect(flipped.rect), "inside the canvas {:?}: {:?}", flipped.area, flipped.rect);

    *pick.borrow_mut() = picked(&new_pick(TaskBarDismiss::Close, false));
    fixture.settle();
    let back = picked(&pick);
    assert!(back.rect.bottom() <= back.bounds.top() + SLACK, "above an anchor {:?} with room there: {:?}", back.bounds, back.rect);
}

/// A bar that stays open while its anchor changes takes its side by the new anchor: above one with no room below it, and
/// under the next one that has the room, also when that one leaves room above it as well. A drag then leaves the bar
/// where it was dropped.
#[trial]
fn an_open_bar_hangs_under_each_anchor_that_has_room_below() {
    for fixed in [false, true] {
        let scene = scene();
        let mut fixture = fixture(&scene, fixed);
        // A frame in the middle of the canvas, with room for the bar on both sides.
        let middle = || frame(DocVec::new(0.0, 80.0));
        for (anchor, below) in [(low_frame(), false), (middle(), true), (low_frame(), false), (middle(), true)] {
            scene.borrow_mut().anchor = anchor;
            fixture.settle();
            let shown = seen(&scene);
            assert!(shown.rect.is_positive(), "fixed {fixed}: the bar shows: {:?}", shown.rect);
            let at = format!("fixed {fixed}: anchor {:?}, bar {:?}", shown.bounds, shown.rect);
            assert_eq!(centred_under_anchor(&shown), below, "{at}");
            assert_eq!(shown.rect.bottom() <= shown.bounds.top() + SLACK, !below, "{at}");
            let above = shown.bounds.top() - shown.area.top();
            assert!(above > 1.5 * shown.rect.height(), "{at}: precondition, the bar also has room above its anchor in {:?}", shown.area);
        }
        if fixed {
            continue;
        }
        let before = seen(&scene);
        let (grip, by) = (fixture.by_label("Move bar").expect("the grip is named"), Vec2::new(-60.0, 20.0));
        fixture.drag(&grip, by).settle();
        let dropped = seen(&scene);
        assert!((dropped.rect.min - (before.rect.min + by)).length() < 2.0 * SLACK, "dropped at {:?} from {:?}", dropped.rect, before.rect);
    }
}

#[trial]
fn an_outside_press_closes_a_selection_bar_and_reports_it_unless_it_keeps() {
    for dismiss in [TaskBarDismiss::Close, TaskBarDismiss::Keep] {
        let pick = new_pick(dismiss, false);
        let mut fixture = pick_fixture(&pick);
        fixture.settle();
        assert!(fixture.by_label("Bold").is_some(), "{dismiss:?}: the bar shows");
        let area = picked(&pick).area;
        fixture.click_at(egui::pos2(area.min.x + 10.0, area.max.y - 10.0)).settle();
        let after = picked(&pick);
        match dismiss {
            TaskBarDismiss::Keep => {
                assert!(!after.closed, "Keep reports no close");
                assert!(fixture.by_label("Bold").is_some(), "Keep stays after an outside press");
            }
            _ => {
                assert!(after.closed, "Close reports the close");
                assert!(fixture.by_label("Bold").is_none(), "Close stops showing the bar");
            }
        }
    }
}

#[trial]
fn the_task_bar_follows_its_anchor_until_moved_and_stays_inside_the_area() {
    let scene = scene();
    let mut fixture = fixture(&scene, false);
    fixture.settle();
    let first = seen(&scene);
    assert!(first.rect.is_positive(), "the bar shows: {:?}", first.rect);
    assert!(centred_under_anchor(&first), "centred below the anchor {:?}: {:?}", first.bounds, first.rect);
    assert!(inside_area(&first), "inside the canvas {:?}: {:?}", first.area, first.rect);

    scene.borrow_mut().anchor = frame(DocVec::new(40.0, 30.0));
    fixture.settle();
    let followed = seen(&scene);
    assert!(centred_under_anchor(&followed), "the bar follows the anchor {:?}: {:?}", followed.bounds, followed.rect);
    assert!(followed.rect.center().x > first.rect.center().x, "it moved with the anchor");

    // A press on the grip that does not drag leaves the bar on its anchor.
    let grip = fixture.by_label("Move bar").expect("the grip is named");
    fixture.click(&grip).settle();
    assert_eq!(seen(&scene).place, TaskBarPlace::default(), "a click moves nothing");

    let by = Vec2::new(-120.0, 60.0);
    fixture.drag(&grip, by).settle();
    let dropped = seen(&scene);
    assert!(dropped.place.offset.is_some() && dropped.place.at.is_none(), "the drag gave the bar an offset: {:?}", dropped.place);
    assert!((dropped.rect.min - (followed.rect.min + by)).length() < 2.0 * SLACK, "the bar sits where it was dropped: {:?}", dropped.rect);

    scene.borrow_mut().anchor = frame(DocVec::new(90.0, 10.0));
    fixture.settle();
    let kept = seen(&scene);
    let shift = kept.bounds.min - dropped.bounds.min;
    assert!(shift.length() > SLACK, "the anchor moved on screen");
    assert!(
        (kept.rect.min - dropped.rect.min - shift).length() < SLACK,
        "a moved bar follows its anchor with its offset: anchor shifted {shift:?}, bar {:?} to {:?}",
        dropped.rect,
        kept.rect
    );

    pick(&mut fixture, "Reset bar position");
    let reset = seen(&scene);
    assert_eq!(reset.place, TaskBarPlace::default(), "Reset clears the place");
    assert!(centred_under_anchor(&reset), "the bar follows its anchor again {:?}: {:?}", reset.bounds, reset.rect);

    pick(&mut fixture, "Pin bar position");
    let pinned = seen(&scene);
    assert!(pinned.place.pinned && pinned.place.at.is_some() && pinned.place.offset.is_none(), "Pin keeps the place: {:?}", pinned.place);
    scene.borrow_mut().anchor = frame(DocVec::new(-60.0, -40.0));
    fixture.settle();
    let held = seen(&scene);
    assert!((held.rect.min - pinned.rect.min).length() < SLACK, "a pinned bar stays while the anchor moves");

    pick(&mut fixture, "Pin bar position");
    let unpinned = seen(&scene);
    assert!(!unpinned.place.pinned && unpinned.place.at.is_none() && unpinned.place.offset.is_some(), "Pin again unpins: {:?}", unpinned.place);
    assert!((unpinned.rect.min - held.rect.min).length() < SLACK, "the bar jumped when it was unpinned: {:?}", unpinned.rect);
    scene.borrow_mut().anchor = frame(DocVec::new(-20.0, -40.0));
    fixture.settle();
    let after = seen(&scene);
    let shift = after.bounds.min - unpinned.bounds.min;
    assert!((after.rect.min - unpinned.rect.min - shift).length() < SLACK, "an unpinned bar follows its anchor again");

    scene.borrow_mut().place = TaskBarPlace::new(false, Some([f32::NAN, 0.0]));
    fixture.settle();
    let unset = seen(&scene);
    assert!(centred_under_anchor(&unset), "a non-finite place counts as unset: {:?}", unset.rect);

    scene.borrow_mut().place = TaskBarPlace::new(false, Some([1.0e30, -1.0e30]));
    fixture.settle();
    let far = seen(&scene);
    assert!(inside_area(&far), "a place far outside comes back inside {:?}: {:?}", far.area, far.rect);
}

/// The More menu lists Hide, Reset and Pin, then the host's rows in the order given; a submenu opens.
#[trial]
fn the_more_menu_lists_the_hosts_rows_after_its_own_and_runs_them() {
    let scene = scene();
    let mut fixture = fixture_with(&scene, |bar| {
        bar.more_rows(vec![
            PanelRow::Command(CommandRef::from(EditCommands::Undo)),
            PanelRow::Submenu("Arrange".into(), vec![PanelRow::Command(CommandRef::from(EditCommands::Cut))]),
        ])
    });
    fixture.settle();
    let more = fixture.by_label("More options").expect("the bar has its More button");
    fixture.click(&more).settle();
    let tops: Vec<f32> = ["Hide bar", "Reset bar position", "Pin bar position", "Undo", "Arrange"]
        .into_iter()
        .map(|label| fixture.by_label(label).unwrap_or_else(|| panic!("the More menu lists {label}")).rect.top())
        .collect();
    assert!(tops.windows(2).all(|pair| pair[0] < pair[1]), "the rows are not in order, the bar's own first: {tops:?}");
    assert!(fixture.by_label("Cut").is_none(), "the submenu is closed");
    let arrange = fixture.by_label("Arrange").expect("the submenu row");
    fixture.click(&arrange).settle();
    assert!(fixture.by_label("Cut").is_some(), "the submenu opens");
}

/// Whether a bar refuses `row` as a row of its More menu, as a debug build does with a dock row.
fn refuses(row: PanelRow) -> bool {
    let anchor = frame(DocVec::ZERO);
    let taken = catch_unwind(AssertUnwindSafe(|| {
        let _ = TaskBar::fixed("Crop", &anchor).more_rows(vec![row]);
    }));
    match taken {
        Ok(()) => false,
        Err(panic) => {
            let text = panic.downcast_ref::<&str>().copied().unwrap_or_default();
            assert!(text.contains("no dock rows"), "another panic than the refusal: {text:?}");
            true
        }
    }
}

/// A debug build refuses a dock row in the More menu however it is wrapped, and takes a command row in the same wraps.
#[trial]
fn the_more_menu_refuses_a_dock_row_in_any_wrap_and_takes_a_command_row() {
    type Wrap = fn(PanelRow) -> PanelRow;
    let wraps: [(&str, Wrap); 8] = [
        ("bare", |row| row),
        ("keyed", |row| PanelRow::keyed("part", row)),
        ("tinted", |row| PanelRow::tinted(craft_theme::Rgba::rgb(190, 60, 60), row)),
        ("hidden", PanelRow::hidden),
        ("keyed, tinted and hidden", |row| PanelRow::keyed("part", PanelRow::tinted(craft_theme::Rgba::rgb(190, 60, 60), PanelRow::hidden(row)))),
        ("keyed in a submenu", |row| PanelRow::Submenu("More".into(), vec![PanelRow::Separator, PanelRow::keyed("part", row)])),
        ("in a keyed submenu", |row| PanelRow::keyed("part", PanelRow::Submenu("More".into(), vec![row]))),
        ("in a hidden disabled submenu", |row| PanelRow::hidden(PanelRow::SubmenuEnabled("More".into(), false, vec![row]))),
    ];
    for (name, wrap) in wraps {
        let dock_row = PanelRow::Item(Entry::new(GroupItem::AutoCollapse, "Auto-Collapse"));
        assert_eq!(refuses(wrap(dock_row)), cfg!(debug_assertions), "a dock row, {name}");
        assert!(!refuses(wrap(PanelRow::Command(CommandRef::from(EditCommands::Undo)))), "a command row, {name}");
    }
}

#[trial]
fn a_leading_more_action_precedes_the_bar_actions_and_reports_the_pick() {
    let scene = scene();
    let mut fixture = fixture_with(&scene, |bar| bar.leading_more_action("More Properties"));
    fixture.settle();
    let more = fixture.by_label("More options").expect("the bar has its More button");
    fixture.click(&more).settle();

    let rows = ["More Properties", "Hide bar", "Reset bar position", "Pin bar position"]
        .map(|name| fixture.by_label(name).unwrap_or_else(|| panic!("the More menu lists {name}")));
    assert!(rows.windows(2).all(|pair| pair[0].rect.top() < pair[1].rect.top()));
    assert_eq!(seen(&scene).leading_actions, 0);
    fixture.click(&rows[0]).settle();
    assert_eq!(seen(&scene).leading_actions, 1);
    assert_eq!(seen(&scene).leading_action_indices, [0]);
    assert!(fixture.by_label("More Properties").is_none(), "the menu has closed");
}

#[trial]
fn leading_more_actions_report_the_selected_index_and_do_not_pick_on_escape() {
    let scene = scene();
    let mut fixture = fixture_with(&scene, |bar| bar.leading_more_actions(vec!["Apply Cutout".into(), "Preview Mask".into()]));
    fixture.settle();

    let more = fixture.by_label("More options").expect("the bar has its More button");
    fixture.click(&more).settle();
    let rows = ["Apply Cutout", "Preview Mask", "Hide bar", "Reset bar position", "Pin bar position"]
        .map(|name| fixture.by_label(name).unwrap_or_else(|| panic!("the More menu lists {name}")));
    assert!(rows.windows(2).all(|pair| pair[0].rect.top() < pair[1].rect.top()));

    fixture.key(egui::Key::Escape, egui::Modifiers::NONE).settle();
    assert!(fixture.by_label("Apply Cutout").is_none(), "Escape dismisses the menu");
    assert!(seen(&scene).leading_action_indices.is_empty());
    assert_eq!(seen(&scene).leading_actions, 0);

    pick(&mut fixture, "Preview Mask");
    assert!(fixture.by_label("Preview Mask").is_none(), "picking an action dismisses the menu");
    pick(&mut fixture, "Apply Cutout");
    assert_eq!(seen(&scene).leading_action_indices, [1, 0]);
    assert_eq!(seen(&scene).leading_actions, 2);
}

/// Beside the anchor near the canvas's right edge the bar flips to the anchor's other side, and a moved bar whose
/// offset place would cover the kept-clear point shows at its unmoved place with its offset kept.
#[trial]
fn a_bar_beside_a_point_flips_and_keeps_clear_of_it() {
    let scene = scene();
    let clear = Rc::new(Cell::new(None));
    let kept = Rc::clone(&clear);
    let mut fixture = fixture_with(&scene, move |bar| {
        let bar = bar.side(Side::End, Align::Start);
        match kept.get() {
            Some(point) => bar.keep_clear(point),
            None => bar,
        }
    });
    fixture.settle();
    let origin = seen(&scene);
    // How far a document point moves on screen, to put the anchor at the canvas's right edge.
    scene.borrow_mut().anchor = frame(DocVec::new(100.0, 0.0));
    fixture.settle();
    let probed = seen(&scene);
    let scale = f64::from(probed.bounds.min.x - origin.bounds.min.x) / 100.0;
    let far = 100.0 + f64::from(probed.area.max.x - probed.bounds.max.x - 8.0) / scale;
    scene.borrow_mut().anchor = frame(DocVec::new(far, 0.0));
    fixture.settle();
    let flipped = seen(&scene);
    assert!(
        flipped.rect.right() <= flipped.bounds.left() + SLACK,
        "the bar flipped to the left of the anchor {:?}: {:?}",
        flipped.bounds,
        flipped.rect
    );

    // A point a little to the bar's right: a bar moved by 60 points would cover it.
    let at = egui::pos2(flipped.rect.max.x + 20.0, flipped.rect.center().y);
    let corner = frame(DocVec::new(far, 0.0))[0];
    clear.set(Some(corner + DocVec::new(f64::from(at.x - flipped.bounds.min.x) / scale, f64::from(at.y - flipped.bounds.min.y) / scale)));
    fixture.settle();
    assert!((seen(&scene).rect.min - flipped.rect.min).length() < SLACK, "the bar stays at its unmoved place until moved");

    let grip = fixture.by_label("Move bar").expect("the grip is named");
    fixture.drag(&grip, Vec2::new(60.0, 0.0)).settle();
    let dropped = seen(&scene);
    let offset = dropped.place.offset.expect("the drag gave the bar an offset");
    assert!((offset[0] - 60.0).abs() < 2.0 * SLACK && offset[1].abs() < 2.0 * SLACK, "the offset is the drag: {offset:?}");
    assert!((dropped.rect.min - flipped.rect.min).length() < SLACK, "the bar covers the point at its offset place: {:?}", dropped.rect);
    fixture.settle();
    assert_eq!(seen(&scene).place.offset, dropped.place.offset, "the offset is kept on the next pass");
}

#[trial]
fn a_fixed_task_bar_ignores_a_drag_shows_no_more_menu_and_opens_above_with_no_room_below() {
    let scene = Rc::new(RefCell::new(Scene {
        anchor: low_frame(),
        place: TaskBarPlace::default(),
        bounds: Rect::NOTHING,
        area: Rect::NOTHING,
        rect: Rect::NOTHING,
        leading_actions: 0,
        leading_action_indices: Vec::new(),
    }));
    let mut fixture = fixture(&scene, true);
    fixture.settle();
    let shown = seen(&scene);
    assert!(shown.rect.is_positive(), "the bar shows: {:?}", shown.rect);
    assert!(fixture.by_label("Move bar").is_none(), "a fixed bar has no grip");
    assert!(fixture.by_label("More options").is_none(), "a fixed bar has no More menu");
    assert!(shown.rect.bottom() < shown.bounds.top(), "with no room below, the bar hangs above {:?}: {:?}", shown.bounds, shown.rect);
    assert!(inside_area(&shown), "inside the canvas {:?}: {:?}", shown.area, shown.rect);

    let free = shown.rect.left_center() + Vec2::new(2.0, 0.0);
    fixture.drag_at(free, Vec2::new(-120.0, -60.0)).settle();
    let dragged = seen(&scene);
    assert!((dragged.rect.min - shown.rect.min).length() < SLACK, "a drag moves nothing: {:?} then {:?}", shown.rect, dragged.rect);
    assert_eq!(dragged.place, TaskBarPlace::default(), "a fixed bar keeps no place");

    // An edge bar takes no anchor: it sits at the view's top edge, at its end, wherever the view scrolls.
    let centre = Rc::new(Cell::new(StoryDocument::STANDARD.centre()));
    let reported = Rc::new(Cell::new((Rect::NOTHING, Rect::NOTHING)));
    let (view_centre, shown_at) = (Rc::clone(&centre), Rc::clone(&reported));
    let mut fixture = Fixture::new(move |ui| {
        let at = view_centre.get();
        let _ = on_canvas_view(
            ui,
            |room, ppp| CanvasView::new(room, at, 1.0 / f64::from(ppp)),
            Some(&StoryDocument::STANDARD),
            |ui, area, _| {
                let bar = TaskBar::at_edge("Find", Align::End).show(ui, area, |ui, _| {
                    let _ = Button::new("Next").show(ui);
                });
                shown_at.set((area, bar.output.rect));
                bar.output
            },
        );
    });
    fixture.room(Vec2::new(1120.0, 720.0));
    fixture.settle();
    let (area, edge) = reported.get();
    assert!(edge.is_positive(), "the edge bar shows with no anchor: {edge:?}");
    assert!(area.expand(SLACK).contains_rect(edge), "inside the canvas {area:?}: {edge:?}");
    assert!(edge.top() - area.top() < edge.height(), "at the top edge of {area:?}: {edge:?}");
    assert!(area.right() - edge.right() < edge.left() - area.left(), "nearer the end edge of {area:?}: {edge:?}");
    centre.set(centre.get() + DocVec::new(80.0, 60.0));
    fixture.settle();
    let (_, scrolled) = reported.get();
    assert!(
        (scrolled.min - edge.min).length() < SLACK && (scrolled.size() - edge.size()).length() < SLACK,
        "the edge bar keeps its rect while the view scrolls: {edge:?} then {scrolled:?}"
    );
}

/// An anchor that fills the canvas leaves no room on either side: the task bar and a fixed bar still show all their
/// members, over the anchor at the area's bottom edge, instead of an empty surface at its top (photocraft#16657).
#[trial]
fn a_bar_whose_anchor_fills_the_area_keeps_its_members_at_the_bottom_edge() {
    for fixed in [false, true] {
        let scene = Rc::new(RefCell::new(Scene {
            anchor: filling_frame(),
            place: TaskBarPlace::default(),
            bounds: Rect::NOTHING,
            area: Rect::NOTHING,
            rect: Rect::NOTHING,
            leading_actions: 0,
            leading_action_indices: Vec::new(),
        }));
        let mut fixture = fixture(&scene, fixed);
        fixture.settle();
        let shown = seen(&scene);
        assert!(shown.bounds.contains_rect(shown.area), "fixed {fixed}: the anchor {:?} covers the canvas {:?}", shown.bounds, shown.area);
        let done = fixture.by_label("Done").unwrap_or_else(|| panic!("fixed {fixed}: the bar shows its members"));
        assert!(done.rect.is_positive(), "fixed {fixed}: Done has a size: {:?}", done.rect);
        assert!(shown.rect.contains_rect(done.rect.shrink(SLACK)), "fixed {fixed}: Done {:?} lies in the bar {:?}", done.rect, shown.rect);
        assert!(inside_area(&shown), "fixed {fixed}: inside the canvas {:?}: {:?}", shown.area, shown.rect);
        assert!(
            (shown.area.bottom() - shown.rect.bottom()).abs() < SLACK,
            "fixed {fixed}: on the canvas's bottom edge {:?}: {:?}",
            shown.area,
            shown.rect
        );
        assert_eq!(fixture.by_label("More options").is_some(), !fixed, "fixed {fixed}: only the task bar has its More menu");
    }
}

/// The grip is one of the bar's members: it sits on the members' line, centred with them, inside the bar's padding,
/// and a drag on it still moves the bar.
#[trial]
fn the_grip_sits_on_the_members_line() {
    let scene = scene();
    let mut fixture = fixture(&scene, false);
    fixture.settle();
    let bar = seen(&scene).rect;
    let grip = fixture.by_label("Move bar").expect("the grip is named");
    let done = fixture.by_label("Done").expect("the bar shows its member");
    assert!(
        (grip.center().y - done.center().y).abs() < SLACK,
        "the grip is centred on the members' line: grip {:?}, member {:?}",
        grip.rect,
        done.rect
    );
    assert!(grip.rect.top() > bar.top() + SLACK, "the grip keeps the bar's padding above it: grip {:?}, bar {bar:?}", grip.rect);
    assert!(grip.rect.left() > bar.left() + SLACK, "the grip keeps the bar's padding before it: grip {:?}, bar {bar:?}", grip.rect);

    let by = Vec2::new(-80.0, 40.0);
    fixture.drag(&grip, by).settle();
    let dropped = seen(&scene);
    assert!((dropped.rect.min - (bar.min + by)).length() < 2.0 * SLACK, "a drag on the grip moves the bar: {:?}", dropped.rect);
}

/// A drag of the grip moves the bar under the pointer in the frame of each step, in one pass, and writes its place
/// once, on the drop: one edit for the whole move.
#[trial]
fn a_dragged_task_bar_stands_under_the_pointer_in_each_frame_and_writes_its_place_on_the_drop() {
    let scene = Rc::new(RefCell::new(Scene {
        anchor: frame(DocVec::ZERO),
        place: TaskBarPlace::default(),
        bounds: Rect::NOTHING,
        area: Rect::NOTHING,
        rect: Rect::NOTHING,
        leading_actions: 0,
        leading_action_indices: Vec::new(),
    }));
    let mut fixture = fixture(&scene, false);
    fixture.settle();
    let start = seen(&scene).rect;
    let from = fixture.by_label("Move bar").expect("the grip is named").center();
    fixture.frame(vec![moved(from)]);
    fixture.frame(vec![press(from)]);
    let step = Vec2::new(-30.0, 15.0);
    for n in 1..=4 {
        let to = start.min + step * n as f32;
        fixture.frame(vec![moved(from + step * n as f32)]);
        let now = seen(&scene);
        assert!((now.rect.min - to).length() < SLACK, "step {n}: the bar stands under the pointer in its frame: {:?}, wanted {to:?}", now.rect);
        assert_eq!(fixture.passes(), 1, "step {n}: the frame runs one pass");
        assert_eq!(now.place, TaskBarPlace::default(), "step {n}: the place is not written while the drag runs");
    }
    let dropped_at = start.min + step * 4.0;
    fixture.frame(vec![release(from + step * 4.0)]);
    let dropped = seen(&scene);
    assert!((dropped.rect.min - dropped_at).length() < SLACK, "the bar stays where it was dropped: {:?}", dropped.rect);
    assert!(dropped.place.offset.is_some(), "the drop writes the place, as an offset from the anchor while the bar follows it: {:?}", dropped.place);
    fixture.settle();
    assert!((seen(&scene).rect.min - dropped_at).length() < SLACK, "the written place keeps the bar there: {:?}", seen(&scene).rect);
}

/// A fixed bar of two icon buttons (production's text box Done and Discard), compact or not: its rect, and each
/// button's rect by name.
fn two_buttons(compact: bool) -> (Rect, Vec<Rect>) {
    use craft_behavior::IconId;
    use craft_ui::buttons::IconButton;
    use craft_ui::contract::Props as _;
    let scene = Rc::new(RefCell::new(Rect::NOTHING));
    let shared = Rc::clone(&scene);
    let mut fixture = Fixture::new(move |ui| {
        let _ = on_canvas(ui, |ui, area, _| {
            let anchor = frame(DocVec::ZERO);
            let shown = TaskBar::fixed("Text box actions", &anchor).compact(compact).show(ui, area, |ui, _| {
                let _ = IconButton::new(IconId::new("check")).label("Done adding text").show(ui);
                let _ = IconButton::new(IconId::new("close")).label("Discard this text").show(ui);
            });
            *shared.borrow_mut() = shown.output.rect;
            shown.output
        });
    });
    fixture.room(Vec2::new(1120.0, 720.0));
    fixture.settle();
    let buttons = ["Done adding text", "Discard this text"].map(|name| fixture.by_label(name).map_or(Rect::NOTHING, |button| button.rect));
    let bar = *scene.borrow();
    (bar, buttons.to_vec())
}

/// A compact bar holds its members at the small control size in a tight frame: smaller than the standard bar, with
/// every member whole inside it.
#[trial]
fn a_compact_task_bar_is_smaller_and_shows_every_member_whole() {
    let (standard, _) = two_buttons(false);
    let (compact, buttons) = two_buttons(true);
    assert!(compact.is_positive() && standard.is_positive(), "both bars show: {standard:?} {compact:?}");
    assert!(compact.height() + 4.0 < standard.height(), "the compact bar is lower: {compact:?} against {standard:?}");
    assert!(compact.width() + 4.0 < standard.width(), "the compact bar is narrower: {compact:?} against {standard:?}");
    for button in buttons {
        assert!(button.is_positive() && compact.expand(SLACK).contains_rect(button), "each member shows whole in {compact:?}: {button:?}");
    }
}

/// The fill of the bar grip painted inside `grip` among `shapes`.
fn grip_ink(shapes: &[egui::Shape], grip: Rect) -> Option<egui::Color32> {
    shapes.iter().find_map(|shape| match shape {
        egui::Shape::Rect(rect) if grip.contains_rect(rect.rect) => Some(rect.fill),
        _ => None,
    })
}

/// The bar grip lights under the pointer and while the bar moves, and goes back to its rest ink after the drop.
#[trial]
fn the_bar_grip_lights_under_the_pointer_and_while_the_bar_moves() {
    let scene = scene();
    let mut fixture = fixture_with(&scene, |bar| bar.grip(TaskBarGrip::Bar));
    fixture.settle();
    let grip = fixture.by_label("Move bar").expect("the grip is named");
    let rest = grip_ink(&fixture.frame_shapes(), grip.rect).expect("the grip paints its bar");

    fixture.frame(vec![moved(grip.center())]).idle(8);
    let hovered = grip_ink(&fixture.frame_shapes(), grip.rect);
    assert!(hovered.is_some_and(|ink| ink != rest), "the grip lights under the pointer: {hovered:?} against {rest:?}");

    let by = Vec2::new(-60.0, 30.0);
    fixture.drag_hold_at(grip.center(), by);
    let moving = grip_ink(&fixture.frame_shapes(), grip.rect.translate(by));
    assert!(moving.is_some_and(|ink| ink != rest), "the grip is lit while the bar moves: {moving:?} against {rest:?}");

    fixture.release_at(grip.center() + by).frame(vec![moved(grip.center() + by + Vec2::new(0.0, 200.0))]).idle(8);
    let dropped = fixture.by_label("Move bar").expect("the grip is named");
    assert_eq!(grip_ink(&fixture.frame_shapes(), dropped.rect), Some(rest), "the grip is back to rest once dropped and left");
}

/// A bar hung clear of the handles hangs farther below its anchor than the default, by the handle ring at least.
#[trial]
fn a_bar_clear_of_the_handles_hangs_farther_below_its_anchor() {
    let below = |configure: fn(TaskBar<'_>) -> TaskBar<'_>| {
        let scene = scene();
        let mut fixture = fixture_with(&scene, configure);
        fixture.settle();
        let seen = seen(&scene);
        seen.rect.top() - seen.bounds.bottom()
    };
    let (default, clear) = (below(|bar| bar), below(|bar| bar.hang_gap(TaskBarHang::ClearOfHandles)));
    assert!(default > 0.0, "the bar hangs below its anchor: {default}");
    assert!(clear > default + 2.0 * SLACK, "the bar clear of the handles hangs farther below: {clear} against {default}");
}

/// storytold/photocraft#16756: a task bar without its More menu (Photoshop's Free Transform bar) shows no More button,
/// even where the body places it, and keeps its grip and its move. The default bar keeps the menu.
#[trial]
fn a_task_bar_without_its_more_menu_keeps_its_grip_and_move() {
    let bare = scene();
    let mut fixture = fixture_with(&bare, |bar| bar.more_menu(false));
    fixture.settle();
    let shown = seen(&bare);
    assert!(shown.rect.is_positive(), "the bar shows: {:?}", shown.rect);
    assert!(fixture.by_label("More options").is_none(), "no More menu");
    assert!(fixture.by_label("Done").is_some(), "the members show");
    let grip = fixture.by_label("Move bar").expect("the grip stays");
    fixture.drag(&grip, Vec2::new(-120.0, 60.0)).settle();
    assert!(seen(&bare).place.offset.is_some(), "the bar still moves: {:?}", seen(&bare).place);

    let mut fixture = fixture_with(&scene(), |bar| bar);
    fixture.settle();
    assert!(fixture.by_label("More options").is_some(), "the default bar has its More menu");
}

/// The outlines painted around `rect` among `shapes`: each one's colour and corners.
fn outlines(shapes: &[egui::Shape], rect: Rect) -> Vec<(egui::Color32, egui::CornerRadius)> {
    shapes
        .iter()
        .filter_map(|shape| match shape {
            egui::Shape::Rect(drawn)
                if drawn.stroke.width > 0.0 && drawn.rect.expand(SLACK).contains_rect(rect) && rect.expand(SLACK).contains_rect(drawn.rect) =>
            {
                Some((drawn.stroke.color, drawn.corner_radius))
            }
            _ => None,
        })
        .collect()
}

/// A task bar with the accent edge is outlined in `accent.border` on the floating surface's rounded corners, in place of
/// the surface's own line border; the default bar shows no accent outline.
#[trial]
fn an_accent_edged_task_bar_is_outlined_in_the_accent_on_its_rounded_corners() {
    use craft_theme::{Contrast, Mode};
    use craft_ui::testing::style::tokens;

    let [r, g, b, a] = tokens(Mode::Dark, Contrast::Standard).color.accent.border.0;
    let accent = egui::Color32::from_rgba_unmultiplied(r, g, b, a);
    let outlined = |configure: fn(TaskBar<'_>) -> TaskBar<'_>| {
        let scene = scene();
        let mut fixture = fixture_with(&scene, configure);
        fixture.theme(Mode::Dark, Contrast::Standard).settle();
        let shapes = fixture.frame_shapes();
        outlines(&shapes, seen(&scene).rect)
    };
    let plain = outlined(|bar| bar);
    assert!(!plain.is_empty(), "the default bar keeps its surface's border: {plain:?}");
    assert!(plain.iter().all(|(color, _)| *color != accent), "the default bar shows no accent outline: {plain:?}");

    let edged = outlined(|bar| bar.edge(BarEdge::Accent));
    assert!(edged.iter().any(|(color, _)| *color == accent), "the edged bar is outlined in the accent: {edged:?}");
    assert!(edged.iter().all(|(color, _)| *color == accent), "the accent replaces the surface's border: {edged:?}");
    let (_, corners) = plain[0];
    assert!(edged.iter().all(|(_, radius)| *radius == corners && radius.nw > 0), "the outline keeps the surface's corners: {edged:?}");
}

/// What a task bar of three buttons and a select showing its short entry beside a long one shows in an area cut to
/// `width` (the whole canvas when `None`): the bar's rect, then the rects of the first button, the select and the More
/// button.
fn type_bar(width: Option<f32>) -> (Rect, [Rect; 3]) {
    use craft_ui::contract::{Entry, Props as _};
    use craft_ui::pickers::Select;
    let scene = scene();
    let shared = Rc::clone(&scene);
    let mut fixture = Fixture::new(move |ui| {
        let _ = on_canvas(ui, |ui, area, view| {
            let mut held = shared.borrow_mut();
            let scene = &mut *held;
            let area = width.map_or(area, |width| Rect::from_min_size(area.min, Vec2::new(width, area.height())));
            scene.bounds = Rect::from_points(&scene.anchor.iter().map(|point| view.to_screen(*point)).collect::<Vec<_>>());
            scene.area = area;
            let entries = [Entry::new(0u8, "Source Sans 3"), Entry::new(1, "Source Sans 3 Semibold Condensed")];
            let shown = TaskBar::new("Type", &scene.anchor, Bind::bound(&mut scene.place)).show(ui, area, |ui, _| {
                let _ = Button::new("Create Outlines").show(ui);
                let _ = Button::new("Convert To Area Type").show(ui);
                let _ = Button::new("Duplicate").show(ui);
                let _ = Select::new("Font family", Bind::given(0u8), &entries).label("Font family").show(ui);
            });
            scene.rect = shown.output.rect;
            shown.output
        });
    });
    fixture.room(Vec2::new(1120.0, 720.0));
    fixture.settle();
    let rect = |label: &str| fixture.by_label(label).unwrap_or_else(|| panic!("the bar shows {label}")).rect;
    let members = [rect("Create Outlines"), rect("Font family"), rect("More options")];
    (seen(&scene).rect, members)
}

/// A task bar a little too wide for its area narrows its select to fit one line before any member goes on a new line:
/// More stays on the members' line, and the bar is no wider than the area.
#[trial]
fn a_task_bar_a_little_too_wide_narrows_its_select_and_keeps_more_on_its_line() {
    let (natural, [_, select, _]) = type_bar(None);
    let width = natural.width() - select.width() / 4.0;
    let (bar, [first, narrowed, more]) = type_bar(Some(width));
    assert!(bar.width() <= width + SLACK, "the bar {bar:?} fits the area {width} wide");
    for (name, member) in [("the select", narrowed), ("More", more)] {
        assert!((member.center().y - first.center().y).abs() < SLACK, "{name} {member:?} sits on the first member's line {first:?}");
    }
    assert!(narrowed.width() + SLACK < select.width(), "the select narrows: {narrowed:?} against {select:?}");
    assert!(more.max.x <= bar.max.x + SLACK, "More {more:?} lies inside the bar {bar:?}");
}

/// The opt-in task-bar marks are six original short bars, centred without changing the move band.
#[trial]
fn the_short_bar_grip_has_six_centered_text_colored_strokes_and_still_drags() {
    let scene = scene();
    let mut fixture = fixture_with(&scene, |bar| bar.grip(TaskBarGrip::Bars));
    fixture.settle();
    let grip = fixture.by_label("Move bar").expect("the grip keeps its accessible name");
    let done = fixture.by_label("Done").unwrap();
    let shapes = fixture.frame_shapes();
    let mut strokes: Vec<_> = shapes
        .iter()
        .filter_map(|shape| match shape {
            egui::Shape::Rect(rect) if grip.rect.contains_rect(rect.rect) => Some(rect),
            _ => None,
        })
        .collect();
    strokes.sort_by(|a, b| a.rect.top().total_cmp(&b.rect.top()));
    assert_eq!(strokes.len(), 6);
    let text_ink = shapes
        .iter()
        .find_map(|shape| match shape {
            egui::Shape::Text(text) if text.galley.text() == "Done" => text.galley.job.sections.first().map(|section| section.format.color),
            _ => None,
        })
        .expect("the member's normal text ink");
    for stroke in &strokes {
        assert!((stroke.rect.width() - 5.0).abs() < 0.01);
        assert!((stroke.rect.height() - 2.0).abs() < 0.01);
        assert!((stroke.rect.center().x - grip.center().x).abs() < 0.01);
        assert_eq!(stroke.fill, text_ink);
    }
    for pair in strokes.windows(2) {
        assert!((pair[1].rect.center().y - pair[0].rect.center().y - 4.0).abs() < 0.01);
    }
    let marks_center = (strokes.first().unwrap().rect.center().y + strokes.last().unwrap().rect.center().y) / 2.0;
    assert!((marks_center - grip.center().y).abs() < 0.01);
    assert!((marks_center - done.center().y).abs() < SLACK);
    let before = seen(&scene);
    let by = Vec2::new(70.0, 25.0);
    fixture.drag(&grip, by).settle();
    let after = seen(&scene);
    assert!((after.rect.min - before.rect.min - by).length() < 2.0 * SLACK);
    assert!(after.place.offset.is_some());
}
