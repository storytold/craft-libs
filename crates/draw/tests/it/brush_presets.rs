//! The Brush Preset picker: Rename Brush… in the gear opens the browser's name field on the current preset; the app
//! opens the picker at a point without its field; a resized picker keeps its size; the head edits angle and
//! roundness; Escape reverts the head's edits; a Size or Hardness typed out of range reports the range alert, and the
//! picker stays open under the alert; a typed Size fraction is cut off; the head's Size slider follows the app's track
//! curve; the recent row under the search row picks its
//! presets and Show Recent Brushes hides it; the Brushes panel's Brush Settings button sits right of Size and picks
//! Open Settings.

use craft_behavior::{IconId, SelectionChange};
use craft_draw::ui::brush_presets::{
    BrushCardParts, BrushPick, BrushPickerSettings, BrushPickerState, BrushPickerValues, BrushPresetPicker, BrushRowPaint, BrushesPanel, RecentBrush,
    RecentTool, brush_row,
};
use craft_draw::ui::brush_settings::TipAngle;
use craft_ui::contract::{Bind, MemoProps, MemoView, Role, SaveKey, Tracked, bind_tracked};
use craft_ui::dialog::{Alert, DialogHost, HostedAlert};
use craft_ui::patterns::presets::{PresetBrowser, PresetEvent, PresetFns, PresetRow, PresetSource, PresetState, PresetView};
use craft_ui::primitives::FacePaint;
use craft_ui::runtime::{env::Env, focus, frame};
use craft_ui::testing::access::{NodeKey, name};
use craft_ui::testing::focus::AccessActionKind;
use craft_ui::testing::pointer::{moved, press, release};
use craft_ui::testing::{Fixture, MemoRun, last_frame_memo_runs, trial};
use craft_ui::text::RangeAlert;
use craft_ui::value_drag::SliderScale;
use egui::{Event, Id, Key, Modifiers, PointerButton, Pos2, Rect, Vec2};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

const HARD: u32 = 2;

/// Two presets, Soft Round and Hard Round, showing `parts`; their tip and stroke paint nothing, each face with a key of
/// its own.
fn two_rows(parts: &BrushCardParts, env: &Env) -> Vec<PresetRow<u32>> {
    let paint = BrushRowPaint::new(FacePaint::new(1, |_, _| {}), FacePaint::new(2, |_, _| {}));
    vec![brush_row(1, "Soft Round", 0, 45.0, *parts, env, &paint), brush_row(HARD, "Hard Round", 0, 12.0, *parts, env, &paint)]
}

fn panel_rows(include_soft: &bool, _: &Env) -> Vec<PresetRow<u32>> {
    let mut rows = vec![PresetRow::group(4, "Brush Library", 0)];
    if *include_soft {
        rows.push(PresetRow::item(1, "Soft Round", 2));
    }
    rows.extend([PresetRow::group(3, "General Brushes", 2), PresetRow::item(HARD, "Hard Round", 4)]);
    rows
}

fn outline_soft_brush(fixture: &mut Fixture) {
    let at = fixture.by_label("Soft Round").expect("the Soft Round preset").center();
    fixture.frame(vec![Event::PointerMoved(at)]);
    for pressed in [true, false] {
        fixture.frame(vec![Event::PointerButton { pos: at, button: PointerButton::Secondary, pressed, modifiers: Modifiers::NONE }]);
    }
    fixture.settle();
    if !fixture.by_role(Role::MENU).is_empty() {
        fixture.key(Key::Escape, Modifiers::NONE).settle();
    }
}

fn brush_is_outlined(fixture: &Fixture, label: &str) -> bool {
    fixture.by_label(label).is_some_and(|target| fixture.tree().selected_of(target.node) == Some(true))
}

fn assert_collection_delete_restores_without_announcement(
    fixture: &mut Fixture,
    include_soft: &Cell<bool>,
    picks: &RefCell<Vec<BrushPick<u32>>>,
    view: PresetView,
) {
    include_soft.set(true);
    fixture.settle();
    outline_soft_brush(fixture);
    assert!(brush_is_outlined(fixture, "Soft Round"), "{view:?}: the restored context target is outlined");
    let collection_role = if view == PresetView::Grid { Role::LIST_BOX } else { Role::LIST };
    let collection = fixture
        .by_role(collection_role)
        .into_iter()
        .find(|target| name(fixture.tree(), target.node) == Some("Brushes"))
        .expect("the brush collection");
    fixture.access(AccessActionKind::Focus, &collection).settle();
    let collection_stop = focus::focused_rec(fixture.ctx()).expect("the collection has a registered focus stop").stop;
    assert_eq!(NodeKey::of(collection_stop.root), collection.node, "{view:?}: the collection owns keyboard focus");
    assert!(collection_stop.role.deletes, "{view:?}: the collection owns Delete");

    let before_delete = picks.borrow().len();
    fixture.key(Key::Delete, Modifiers::NONE);
    let deletes: Vec<_> = picks.borrow()[before_delete..]
        .iter()
        .filter_map(|pick| match pick {
            BrushPick::List(PresetEvent::Delete(key)) => Some(*key),
            _ => None,
        })
        .collect();
    assert_eq!(deletes, [1], "{view:?}: Delete targets the outlined brush");
    let _ = frame::take_output(fixture.ctx());
    include_soft.set(false);
    fixture.frame(Vec::new());
    assert!(fixture.by_label("Soft Round").is_none(), "the deleted brush is gone in {view:?}");
    assert!(brush_is_outlined(fixture, "Hard Round"), "{view:?}: the focused collection restores the loaded brush");
    assert_eq!(fixture.focused(), Some(collection_stop.root), "{view:?}: the collection keeps keyboard focus");
    assert!(frame::take_output(fixture.ctx()).announcements.is_empty(), "{view:?}: collection focus needs no extra announcement");
}

#[trial]
fn brushes_panel_search_and_context_change_the_outline_without_picking_a_brush() {
    for view in [PresetView::Grid, PresetView::List] {
        let mut state = PresetState::new();
        state.view = view;
        let mut diameter = 12.0;
        let picks = Rc::new(RefCell::new(Vec::new()));
        let seen_picks = Rc::clone(&picks);
        let include_soft = Rc::new(Cell::new(true));
        let source_has_soft = Rc::clone(&include_soft);
        let mut fixture = Fixture::new(move |ui| {
            let source = PresetSource::new(source_has_soft.get(), PresetFns::new(panel_rows));
            let out = BrushesPanel::new("Brushes", &source, Bind::bound(&mut state), Bind::bound(&mut diameter), 5000.0).selected(HARD).show(ui);
            seen_picks.borrow_mut().extend(out.picks);
        });
        fixture.room(Vec2::new(480.0, 480.0));
        fixture.settle();

        assert!(brush_is_outlined(&fixture, "Hard Round"), "the loaded brush starts outlined in {view:?}");

        let search = fixture.by_label("Search").expect("the panel has a search field");
        for query in ["Hard", "general", "qzxv"] {
            fixture.click(&search).key(Key::A, Modifiers::COMMAND).type_text(query).settle();
            let clears = picks.borrow().iter().filter(|pick| matches!(pick, BrushPick::List(PresetEvent::Selection(SelectionChange::Clear)))).count();
            assert_eq!(clears, 1, "only the first search edit clears a selection in {view:?}");
            assert!(fixture.by_label("No presets match").is_none(), "{query}: no search notice in {view:?}");
            assert!(fixture.by_label("Soft Round").is_none(), "{query}: no unrelated tile in {view:?}");
            assert_eq!(fixture.by_label("Brush Library").is_some(), query != "qzxv");
            assert_eq!(fixture.by_label("General Brushes").is_some(), query != "qzxv");
            assert_eq!(fixture.by_label("Hard Round").is_some(), query == "Hard");
            assert!(!brush_is_outlined(&fixture, "Hard Round"), "editing clears the outline in {view:?}");
        }

        fixture.click(&search).key(Key::A, Modifiers::COMMAND).key(Key::Backspace, Modifiers::NONE).settle();
        assert!(!brush_is_outlined(&fixture, "Hard Round"), "clearing the search does not reload the selection in {view:?}");
        outline_soft_brush(&mut fixture);
        assert!(brush_is_outlined(&fixture, "Soft Round"), "the menu target has the outline in {view:?}");
        assert!(!brush_is_outlined(&fixture, "Hard Round"));

        let size = fixture
            .by_role(Role::SPIN_BUTTON)
            .into_iter()
            .find(|target| name(fixture.tree(), target.node) == Some("Size"))
            .expect("the brush Size number field");
        fixture.access(AccessActionKind::Focus, &size).settle();
        assert_eq!(fixture.tree().focused_key(), size.node, "{view:?}: the Size number field has accessible focus");
        let size_stop = focus::focused_rec(fixture.ctx()).expect("Size has a registered focus stop").stop;
        assert!(size_stop.text, "{view:?}: Size owns text input");
        assert_eq!(fixture.focused(), Some(size_stop.root), "{view:?}: the Size text widget has keyboard focus");
        assert!(brush_is_outlined(&fixture, "Soft Round"), "focusing Size keeps the temporary outline");
        let _ = frame::take_output(fixture.ctx());

        include_soft.set(false);
        fixture.frame(Vec::new());
        assert!(fixture.by_label("Soft Round").is_none(), "the context target is gone in {view:?}");
        assert!(brush_is_outlined(&fixture, "Hard Round"), "deleting the context target re-outlines the loaded brush in {view:?}");
        assert_eq!(fixture.focused_stop(), Some((size_stop.id, size_stop.part)), "{view:?}: the Size text stop keeps focus");
        assert_eq!(fixture.focused(), Some(size_stop.root), "{view:?}: the Size text widget keeps keyboard focus");
        assert_eq!(fixture.tree().focused_key(), size.node, "{view:?}: the Size field keeps accessible focus");
        let message = "Hard Round selected";
        assert_eq!(
            frame::take_output(fixture.ctx()).announcements,
            [message],
            "{view:?}: widget focus {:?}, registered focus role {:?}, passes {}",
            fixture.focused(),
            fixture.focused_role(),
            fixture.passes()
        );
        let status =
            fixture.tree().with_role(Role::STATUS).into_iter().find(|node| fixture.tree().name_of(*node) == Some(message)).expect("the live status");
        let live = fixture.tree().update().nodes.iter().find(|(id, _)| *id == status.into()).and_then(|(_, node)| node.live());
        assert_eq!(live, Some(egui::accesskit::Live::Polite));
        fixture.frame(Vec::new());
        assert!(frame::take_output(fixture.ctx()).announcements.is_empty(), "an unchanged selection stays silent");

        assert_collection_delete_restores_without_announcement(&mut fixture, &include_soft, &picks, view);
        assert!(!picks.borrow().iter().any(|pick| matches!(pick, BrushPick::Select(_) | BrushPick::Activate(_))));
    }
}

/// A Brushes panel over [`panel_rows`] in `view`, with Hard Round loaded and the picks it reports.
fn brushes_panel(view: PresetView) -> (Fixture, Rc<RefCell<Vec<BrushPick<u32>>>>) {
    let mut state = PresetState::new();
    state.view = view;
    let mut diameter = 12.0;
    let picks = Rc::new(RefCell::new(Vec::new()));
    let seen_picks = Rc::clone(&picks);
    let mut fixture = Fixture::new(move |ui| {
        let source = PresetSource::new(true, PresetFns::new(panel_rows));
        let out = BrushesPanel::new("Brushes", &source, Bind::bound(&mut state), Bind::bound(&mut diameter), 5000.0).selected(HARD).show(ui);
        seen_picks.borrow_mut().extend(out.picks);
    });
    fixture.room(Vec2::new(480.0, 480.0)).settle();
    (fixture, picks)
}

fn click_with(fixture: &mut Fixture, label: &str, modifiers: Modifiers) {
    let at = fixture.by_label(label).expect("the row shows").center();
    fixture.hold(modifiers).click_at(at).settle();
    fixture.hold(Modifiers::NONE).settle();
}

fn loads_a_brush(picks: &RefCell<Vec<BrushPick<u32>>>) -> bool {
    picks.borrow().iter().any(|pick| matches!(pick, BrushPick::Select(_)))
}

/// A brush's stroke takes much of its row in the list, so a modified click on it selects as one on the name does. With
/// no brush selected, a Shift click ranges from the lead the press found, not from the brush clicked.
#[trial]
fn modified_clicks_on_a_stroke_in_the_brushes_panels_list_select_several_brushes() {
    for (modifiers, loaded) in
        [(Modifiers::COMMAND, Some(HARD)), (Modifiers::SHIFT, Some(HARD)), (Modifiers::SHIFT, None), (Modifiers::SHIFT | Modifiers::COMMAND, None)]
    {
        let mut state = PresetState::new();
        state.view = PresetView::List;
        let mut diameter = 12.0;
        let picks = Rc::new(RefCell::new(Vec::new()));
        let seen_picks = Rc::clone(&picks);
        let mut fixture = Fixture::new(move |ui| {
            let source = PresetSource::new(BrushCardParts::default(), PresetFns::new(two_rows));
            let mut panel = BrushesPanel::new("Brushes", &source, Bind::bound(&mut state), Bind::bound(&mut diameter), 5000.0);
            if let Some(key) = loaded {
                panel = panel.selected(key);
            }
            let out = panel.show(ui);
            seen_picks.borrow_mut().extend(out.picks);
        });
        fixture.room(Vec2::new(480.0, 480.0)).settle();
        // With no brush loaded, the second row is the one clicked: the range reaches back to the first.
        let clicked = if loaded.is_some() { "Soft Round, 45 px" } else { "Hard Round, 12 px" };
        let row = fixture.by_label(clicked).expect("the row shows").rect;
        fixture.hold(modifiers).click_at(Pos2::new(row.left() + 50.0, row.center().y)).settle();
        fixture.hold(Modifiers::NONE).settle();
        for name in ["Soft Round, 45 px", "Hard Round, 12 px"] {
            assert!(brush_is_outlined(&fixture, name), "{modifiers:?} {loaded:?}: {name} is selected");
        }
        assert!(!loads_a_brush(&picks), "{modifiers:?} {loaded:?}: no brush is loaded");
    }
}

/// The outline marks the loaded brush until a pick moves it. A primary click on a group's title picks no brush and
/// leaves it there.
#[trial]
fn a_click_on_a_group_in_the_brushes_panel_leaves_the_outline() {
    for view in [PresetView::Grid, PresetView::List] {
        let (mut fixture, picks) = brushes_panel(view);
        // A click on a group's title in the grid closes the group and the next one, too late for a double
        // click, opens it. In the list a click only takes the title.
        for _ in 0..2 {
            click_with(&mut fixture, "General Brushes", Modifiers::NONE);
            fixture.advance(1.0).settle();
        }
        assert!(brush_is_outlined(&fixture, "Hard Round"), "{view:?}: a click on a group's title leaves the outline");
        assert!(!loads_a_brush(&picks), "{view:?}: and loads no brush");

        click_with(&mut fixture, "Soft Round", Modifiers::NONE);
        assert!(brush_is_outlined(&fixture, "Soft Round"), "{view:?}: a plain click moves the outline");
        assert!(picks.borrow().contains(&BrushPick::Select(1)), "{view:?}: and loads the brush");
    }
}

/// Modified clicks select several brushes without loading one; the row menu's Delete and the footer's report each of
/// them.
#[trial]
fn modified_clicks_in_the_brushes_panel_select_several_brushes_that_delete_reports() {
    for view in [PresetView::Grid, PresetView::List] {
        for modifiers in [Modifiers::COMMAND, Modifiers::SHIFT] {
            let (mut fixture, picks) = brushes_panel(view);
            click_with(&mut fixture, "Soft Round", modifiers);
            for name in ["Soft Round", "Hard Round"] {
                assert!(brush_is_outlined(&fixture, name), "{view:?} {modifiers:?}: {name} is selected");
            }
            assert!(!loads_a_brush(&picks), "{view:?} {modifiers:?}: no brush is loaded");

            let deletes = || {
                let found = picks
                    .borrow()
                    .iter()
                    .filter_map(|pick| if let BrushPick::List(PresetEvent::Delete(key)) = pick { Some(*key) } else { None })
                    .collect();
                picks.borrow_mut().clear();
                found
            };
            let button = fixture
                .by_role(Role::BUTTON)
                .into_iter()
                .find(|target| name(fixture.tree(), target.node) == Some("Delete"))
                .expect("the footer's Delete");
            fixture.click(&button).settle();
            let reported: Vec<u32> = deletes();
            assert_eq!(reported, [1, HARD], "{view:?} {modifiers:?}: the footer's Delete");

            let at = fixture.by_label("Hard Round").expect("the row shows").center();
            for pressed in [true, false] {
                fixture.frame(vec![
                    Event::PointerMoved(at),
                    Event::PointerButton { pos: at, button: PointerButton::Secondary, pressed, modifiers: Modifiers::NONE },
                ]);
            }
            fixture.settle();
            let item = fixture
                .by_role(Role::MENU_ITEM)
                .into_iter()
                .find(|target| name(fixture.tree(), target.node) == Some("Delete"))
                .expect("the row menu's Delete");
            fixture.click(&item).settle();
            let reported: Vec<u32> = deletes();
            assert_eq!(reported, [1, HARD], "{view:?} {modifiers:?}: the row menu's Delete");
        }
    }
}

/// Delete on a group, by its row menu or the keys, reports that group alone, though brushes of other groups are
/// selected with it.
#[trial]
fn delete_on_a_selected_group_in_the_brushes_panel_reports_the_group_alone() {
    for view in [PresetView::Grid, PresetView::List] {
        let mut state = PresetState::new();
        state.view = view;
        let mut diameter = 12.0;
        let picks = Rc::new(RefCell::new(Vec::new()));
        let seen = Rc::clone(&picks);
        let mut fixture = Fixture::new(move |ui| {
            let source = PresetSource::new(true, PresetFns::new(panel_rows));
            let panel = BrushesPanel::new("Brushes", &source, Bind::bound(&mut state), Bind::bound(&mut diameter), 5000.0);
            seen.borrow_mut().extend(panel.selected(HARD).select_groups(true).show(ui).picks);
        });
        fixture.room(Vec2::new(480.0, 480.0)).settle();
        click_with(&mut fixture, "Soft Round", Modifiers::COMMAND);
        click_with(&mut fixture, "General Brushes", Modifiers::COMMAND);
        for name in ["Soft Round", "General Brushes", "Hard Round"] {
            assert!(brush_is_outlined(&fixture, name), "{view:?}: {name} is selected");
        }
        let deletes = || {
            let found: Vec<u32> = picks
                .borrow()
                .iter()
                .filter_map(|pick| if let BrushPick::List(PresetEvent::Delete(key)) = pick { Some(*key) } else { None })
                .collect();
            picks.borrow_mut().clear();
            found
        };

        fixture.key(Key::Delete, Modifiers::NONE).settle();
        assert_eq!(deletes(), [3], "{view:?}: the Delete key on the group");

        let at = fixture.by_label("General Brushes").expect("the group's row").center();
        for pressed in [true, false] {
            fixture.frame(vec![
                Event::PointerMoved(at),
                Event::PointerButton { pos: at, button: PointerButton::Secondary, pressed, modifiers: Modifiers::NONE },
            ]);
        }
        fixture.settle();
        let item = fixture
            .by_role(Role::MENU_ITEM)
            .into_iter()
            .find(|target| name(fixture.tree(), target.node) == Some("Delete Group"))
            .expect("the row menu's Delete Group");
        fixture.click(&item).settle();
        assert_eq!(deletes(), [3], "{view:?}: the row menu's Delete Group");

        // With the focus back on a selected brush, the keys act on the selection, the group among it.
        click_with(&mut fixture, "Soft Round", Modifiers::COMMAND);
        click_with(&mut fixture, "Soft Round", Modifiers::COMMAND);
        deletes();
        fixture.key(Key::Delete, Modifiers::NONE).settle();
        assert_eq!(deletes(), [1, 3, HARD], "{view:?}: the Delete key on a selected brush");
    }
}

/// With `select_groups` a click on a group outlines it instead of the loaded brush, loads no brush, and in the grid
/// still closes the group (storytold/photocraft#28236).
#[trial]
fn a_click_selects_a_group_when_the_host_asks_for_it() {
    for view in [PresetView::Grid, PresetView::List] {
        for enabled in [false, true] {
            let mut state = PresetState::new();
            state.view = view;
            let mut diameter = 12.0;
            let picks = Rc::new(RefCell::new(Vec::new()));
            let seen = Rc::clone(&picks);
            let mut fixture = Fixture::new(move |ui| {
                let source = PresetSource::new(true, PresetFns::new(panel_rows));
                let panel = BrushesPanel::new("Brushes", &source, Bind::bound(&mut state), Bind::bound(&mut diameter), 5000.0);
                seen.borrow_mut().extend(panel.selected(HARD).select_groups(enabled).show(ui).picks);
            });
            fixture.room(Vec2::new(480.0, 480.0));
            fixture.settle();
            let group = fixture.by_label("General Brushes").expect("the group's row");
            fixture.click(&group).settle();
            assert_eq!(brush_is_outlined(&fixture, "General Brushes"), enabled, "{view:?}");
            let reported =
                picks.borrow().iter().any(|pick| matches!(pick, BrushPick::List(PresetEvent::Selection(SelectionChange::Set(keys))) if keys == &[3]));
            assert_eq!(reported, enabled, "{view:?}: the host hears of the group");
            let closed = fixture.by_label("Hard Round").is_none();
            assert_eq!(closed, view == PresetView::Grid, "{view:?}: a click opens and closes only the grid's header");
            assert!(!picks.borrow().iter().any(|pick| matches!(pick, BrushPick::Select(_) | BrushPick::Activate(_))), "{view:?}: no brush is loaded");
        }
    }
}

/// Space on the focused brush loads it as a click does, though the panel selects several: it does not toggle the brush
/// in the selection (Ctrl+Space does).
#[trial]
fn space_in_the_brushes_panel_loads_the_brush_the_arrow_keys_moved_to() {
    for view in [PresetView::Grid, PresetView::List] {
        let (mut fixture, picks) = brushes_panel(view);
        // A modified click focuses the panel and takes the lead to Soft Round without loading it; Hard Round is
        // selected with it. The arrow keys move the lead away and back.
        click_with(&mut fixture, "Soft Round", Modifiers::COMMAND);
        for key in [Key::ArrowDown, Key::ArrowDown, Key::ArrowUp, Key::ArrowUp] {
            fixture.key(key, Modifiers::NONE).settle();
        }
        picks.borrow_mut().clear();
        fixture.key(Key::Space, Modifiers::NONE).settle();
        assert!(picks.borrow().contains(&BrushPick::Select(1)), "{view:?}: Space loads the focused brush");
        assert!(brush_is_outlined(&fixture, "Soft Round"), "{view:?}: and outlines it");
        assert!(!brush_is_outlined(&fixture, "Hard Round"), "{view:?}: alone");
    }
}

/// Escape on the panel stays with the app: it does not empty the selection the outline shows.
#[trial]
fn escape_in_the_brushes_panel_leaves_the_outline() {
    for view in [PresetView::Grid, PresetView::List] {
        let (mut fixture, _picks) = brushes_panel(view);
        click_with(&mut fixture, "Soft Round", Modifiers::NONE);
        assert!(brush_is_outlined(&fixture, "Soft Round"), "{view:?}: the brush is outlined");
        fixture.key(Key::Escape, Modifiers::NONE).settle();
        assert!(brush_is_outlined(&fixture, "Soft Round"), "{view:?}: Escape leaves the outline");
    }
}

/// The Delete key follows the row menu's rule: the selected brushes when the focused one is selected, else the focused
/// brush alone, such as one a Ctrl or Cmd click just took out.
#[trial]
fn delete_in_the_brushes_panel_acts_on_the_focused_brush_that_is_not_selected() {
    for view in [PresetView::Grid, PresetView::List] {
        let (mut fixture, picks) = brushes_panel(view);
        let deleted = |fixture: &mut Fixture| {
            picks.borrow_mut().clear();
            fixture.key(Key::Delete, Modifiers::NONE).settle();
            let picks = picks.borrow();
            picks.iter().filter_map(|pick| if let BrushPick::List(PresetEvent::Delete(key)) = pick { Some(*key) } else { None }).collect::<Vec<_>>()
        };
        click_with(&mut fixture, "Soft Round", Modifiers::COMMAND);
        assert_eq!(deleted(&mut fixture), [1, HARD], "{view:?}: the focused brush is selected");
        click_with(&mut fixture, "Soft Round", Modifiers::COMMAND);
        assert_eq!(deleted(&mut fixture), [1], "{view:?}: the brush just taken out of the selection");
        click_with(&mut fixture, "Hard Round", Modifiers::COMMAND);
        assert_eq!(deleted(&mut fixture), [HARD], "{view:?}: nothing is selected, so the focused brush");
    }
}

/// A selected brush in a closed group is not shown, and the footer's Delete leaves it out.
#[trial]
fn delete_in_the_brushes_panel_leaves_a_selected_brush_in_a_closed_group() {
    let (mut fixture, picks) = brushes_panel(PresetView::Grid);
    click_with(&mut fixture, "Soft Round", Modifiers::COMMAND);
    // A click on a group's title in the grid closes the group.
    click_with(&mut fixture, "General Brushes", Modifiers::NONE);
    fixture.advance(1.0).settle();
    assert!(fixture.by_label("Hard Round").is_none(), "the group is closed");
    picks.borrow_mut().clear();
    let button =
        fixture.by_role(Role::BUTTON).into_iter().find(|target| name(fixture.tree(), target.node) == Some("Delete")).expect("the footer's Delete");
    fixture.click(&button).settle();
    let deletes: Vec<u32> =
        picks.borrow().iter().filter_map(|pick| if let BrushPick::List(PresetEvent::Delete(key)) = pick { Some(*key) } else { None }).collect();
    assert_eq!(deletes, [1], "only the brush that is shown");
}

/// The app's keys can count positions. A selection told of the new keys stays on its brushes, the loaded one's outline
/// too, and does not start again at the loaded brush.
#[trial]
fn a_selection_told_of_new_keys_stays_on_its_brushes() {
    // The brushes in list order; a brush's key is its place.
    let order = Rc::new(RefCell::new(vec!["Ink", "Chalk", "Wash", "Rake"]));
    let shown = Rc::clone(&order);
    let browser = Id::unique("the brushes");
    let mut state = PresetState::new();
    state.view = PresetView::List;
    let mut diameter = 12.0;
    let mut fixture = Fixture::new(move |ui| {
        let names = shown.borrow().clone();
        let loaded = names.iter().position(|name| *name == "Ink").and_then(|at| u32::try_from(at).ok());
        let rows =
            |names: &Vec<&'static str>, _: &Env| (0..).zip(names).map(|(key, name)| PresetRow::item(key, *name, 0)).collect::<Vec<PresetRow<u32>>>();
        let source = PresetSource::new(names, PresetFns::new(rows));
        let mut panel = BrushesPanel::new("Brushes", &source, Bind::bound(&mut state), Bind::bound(&mut diameter), 5000.0).browser_id(browser);
        if let Some(loaded) = loaded {
            panel = panel.selected(loaded);
        }
        let _ = panel.show(ui);
    });
    fixture.room(Vec2::new(480.0, 480.0)).settle();
    click_with(&mut fixture, "Chalk", Modifiers::COMMAND);
    let outlined = |fixture: &Fixture| ["Ink", "Chalk", "Wash", "Rake"].map(|name| brush_is_outlined(fixture, name));
    assert_eq!(outlined(&fixture), [true, true, false, false]);

    // Two edits before the next pass: Wash goes to the front, then Rake is deleted and Ink and Chalk swap.
    let ctx = fixture.ctx().clone();
    PresetBrowser::<u32>::rekey_selection(&ctx, browser, vec![(0, Some(1)), (1, Some(2)), (2, Some(0))]);
    PresetBrowser::<u32>::rekey_selection(&ctx, browser, vec![(1, Some(2)), (2, Some(1)), (3, None)]);
    *order.borrow_mut() = vec!["Wash", "Chalk", "Ink"];
    fixture.settle();
    assert_eq!(outlined(&fixture), [true, true, false, false], "the selection follows both edits");
}

struct Host {
    current: Option<u32>,
    state: BrushPickerState<u32>,
    picks: Vec<BrushPick<u32>>,
}

#[trial]
fn rename_brush_opens_the_name_field_on_the_current_preset() {
    let host = Rc::new(RefCell::new(Host { current: Some(HARD), state: BrushPickerState::new(), picks: Vec::new() }));
    let shown = Rc::clone(&host);
    let mut fixture = Fixture::new(move |ui| {
        let mut host = shown.borrow_mut();
        let Host { current, state, picks } = &mut *host;
        let rows = PresetSource::new(state.parts, PresetFns::new(two_rows));
        let values = BrushPickerValues::new(12.0, Some(1.0));
        let out = BrushPresetPicker::new("Brush Preset picker", Bind::bound(current), &rows, Bind::bound(state), values).show(ui);
        picks.extend(out.picks);
    });
    fixture.room(Vec2::new(480.0, 720.0));
    fixture.settle();

    let field = fixture.by_role(Role::COMBO_BOX).first().copied().expect("the closed field shows");
    fixture.click(&field);
    fixture.idle(3);
    let gear = fixture.by_label("Brush Preset Options").expect("the gear sits in the search row");
    fixture.click(&gear);
    fixture.idle(3);
    let rename = fixture.by_label("Rename Brush…").expect("the gear menu shows");
    fixture.click(&rename);
    fixture.idle(4);

    fixture.key(Key::A, Modifiers::COMMAND);
    fixture.type_text("Hard Square");
    fixture.key(Key::Enter, Modifiers::NONE);
    fixture.idle(3);
    let host = host.borrow();
    let renamed = host.picks.iter().any(|pick| matches!(pick, BrushPick::List(PresetEvent::Rename { key: HARD, text, .. }) if text == "Hard Square"));
    assert!(renamed, "the typed name comes back as the browser's rename of the current preset: {:?}", host.picks);
}

/// The app's side of a picker it opens itself: the brush values it applies, the open state and what came back.
struct Opened {
    current: Option<u32>,
    state: BrushPickerState<u32>,
    values: BrushPickerValues,
    open: bool,
    tip_edits: usize,
    /// Where the app opens the picker without its field; `None` shows the field.
    at: Option<Pos2>,
    /// The space above the field.
    offset: f32,
    /// The range alerts the passes reported.
    alerts: Vec<RangeAlert>,
    /// The Size track the app sets; `None` keeps the picker's own.
    size_scale: Option<SliderScale>,
    /// The invalid-entry alerts the passes reported.
    invalid: Vec<RangeAlert>,
    /// The preset Escape put back after a pick, as the last pass reported it.
    reverted_preset: Option<Option<u32>>,
    /// The size a picked preset brings.
    pick_diameter: f64,
    /// The brush held at the first pick, which Escape after a pick puts back before its values.
    held: Option<BrushPickerValues>,
}

const POINT: Pos2 = Pos2::new(160.0, 120.0);
const OPENED: BrushPickerValues = BrushPickerValues::new(12.0, Some(0.5)).with_tip(TipAngle::new(0.0, 1.0));

/// A picker over two presets showing `opened`'s values, opened by the app at [`POINT`] when `at_point`, else from its
/// field; with `remember`, resizable with its size saved. The host applies every edit and Escape's revert.
fn opened_rig(at_point: bool, remember: bool) -> (Fixture, Rc<RefCell<Opened>>) {
    opened_rig_with_options(at_point, remember, false, false)
}

fn opened_rig_with_options(at_point: bool, remember: bool, compact: bool, close_on_enter: bool) -> (Fixture, Rc<RefCell<Opened>>) {
    opened_rig_from(at_point.then_some(POINT), remember, compact, close_on_enter)
}

/// As [`opened_rig_with_options`], with the point the app opens the picker at (`None` shows the field).
fn opened_rig_from(at: Option<Pos2>, remember: bool, compact: bool, close_on_enter: bool) -> (Fixture, Rc<RefCell<Opened>>) {
    let at_point = at.is_some();
    let host = Rc::new(RefCell::new(Opened {
        current: Some(HARD),
        state: BrushPickerState::new(),
        values: OPENED,
        open: at_point,
        tip_edits: 0,
        at,
        offset: 0.0,
        alerts: Vec::new(),
        size_scale: None,
        invalid: Vec::new(),
        reverted_preset: None,
        pick_diameter: 45.0,
        held: None,
    }));
    let shown = Rc::clone(&host);
    let mut fixture = Fixture::new(move |ui| {
        let mut host = shown.borrow_mut();
        let Opened { current, state, values, open, tip_edits, at, offset, alerts, size_scale, invalid, reverted_preset, pick_diameter, held } =
            &mut *host;
        ui.add_space(*offset);
        let rows = PresetSource::new(state.parts, PresetFns::new(two_rows));
        let mut picker = BrushPresetPicker::new("Brush Preset picker", Bind::bound(current), &rows, Bind::bound(state), *values)
            .compact(compact)
            .close_on_enter(close_on_enter);
        if remember {
            picker = picker.resizable(SaveKey::new("craft_draw_tests.brush_picker"));
        }
        if let Some(scale) = *size_scale {
            picker = picker.size_scale(scale);
        }
        if let Some(at) = *at {
            picker = picker.open_at(at, Bind::bound(open));
        }
        let out = picker.show(ui);
        if let Some(diameter) = out.diameter.landed() {
            values.diameter = *diameter;
        }
        if let Some(hardness) = out.hardness.landed() {
            values.hardness = Some(*hardness);
        }
        if let Some(tip) = out.tip.landed() {
            values.tip = Some(*tip);
        }
        *tip_edits += out.tip.len();
        alerts.extend(out.out_of_range);
        invalid.extend(out.invalid_entry);
        if out.first_pick {
            *held = Some(*values);
        }
        // A picked preset brings its own size, as the app's pick does.
        if out.picks.iter().any(|pick| matches!(pick, BrushPick::Select(_) | BrushPick::Activate(_))) {
            values.diameter = *pick_diameter;
        }
        // After a pick the app puts the brush it held back first, then the values over it.
        if let Some(back) = out.reverted_preset {
            *current = back;
            *reverted_preset = Some(back);
            if let Some(brush) = held.take() {
                *values = brush;
            }
        }
        if let Some(back) = out.reverted {
            *values = back;
        }
    });
    fixture.room(Vec2::new(640.0, 760.0));
    fixture.settle();
    (fixture, host)
}

fn popover(fixture: &Fixture) -> Rect {
    fixture.by_role(Role::DIALOG).first().map(|target| target.rect).expect("the popover shows")
}

#[trial]
fn the_app_opens_the_picker_at_a_point_without_its_field() {
    let (mut fixture, host) = opened_rig(true, false);
    let field = fixture.by_role(Role::COMBO_BOX);
    assert!(field.is_empty(), "no field runs: {field:?}");
    let rect = popover(&fixture);
    assert!((rect.min - POINT).length() < 32.0, "the popover hangs from the point: {rect:?}");
    fixture.key(Key::Escape, Modifiers::NONE);
    fixture.idle(3);
    assert!(!host.borrow().open, "Escape writes the closed state back");
    assert!(fixture.by_role(Role::DIALOG).is_empty(), "the popover is gone");
}

/// The picker opened at a point sits just right of it, its top at the point's height; low in the window it moves up
/// only as far as it needs to stay inside, and the point stays beside it, not under it.
#[trial]
fn the_picker_opened_at_a_point_sits_right_of_it_and_moves_up_only_as_needed() {
    let (fixture, _host) = opened_rig_from(Some(POINT), false, false, false);
    let rect = popover(&fixture);
    assert!((rect.min.x - (POINT.x + 8.0)).abs() < 1.0, "its left edge is 8 px right of the point: {rect:?}");
    assert!((rect.min.y - POINT.y).abs() < 1.0, "its top is at the point's height when it fits: {rect:?}");
    let low = Pos2::new(160.0, 600.0);
    let (fixture, _host) = opened_rig_from(Some(low), false, false, false);
    let rect = popover(&fixture);
    assert!((rect.min.x - (low.x + 8.0)).abs() < 1.0, "its left edge is 8 px right of the point: {rect:?}");
    assert!(rect.max.y <= 760.0 + 1.0, "its bottom stays inside the window: {rect:?}");
    assert!(rect.min.y <= low.y && rect.max.y >= low.y, "it moved up, not above the point: {rect:?}");
    assert!(!rect.contains(low), "the point stays beside it: {rect:?}");
}

/// Hung from its field with an opening size, the popover is that size while none is saved and its centre is the
/// field's centre; a size wider than the field shows the centring.
#[trial]
fn a_picker_with_a_centered_size_hangs_centred_under_its_field_at_that_size() {
    let host = Rc::new(RefCell::new(Host { current: Some(HARD), state: BrushPickerState::new(), picks: Vec::new() }));
    let shown = Rc::clone(&host);
    let mut fixture = Fixture::new(move |ui| {
        let mut host = shown.borrow_mut();
        let Host { current, state, picks } = &mut *host;
        ui.horizontal(|ui| {
            ui.add_space(300.0);
            let rows = PresetSource::new(state.parts, PresetFns::new(two_rows));
            let values = BrushPickerValues::new(12.0, Some(1.0));
            let out = BrushPresetPicker::new("Brush Preset picker", Bind::bound(current), &rows, Bind::bound(state), values)
                .resizable(SaveKey::new("craft_draw_tests.brush_picker_centered"))
                .centered_size(Vec2::new(200.0, 360.0))
                .show(ui);
            picks.extend(out.picks);
        });
    });
    fixture.room(Vec2::new(900.0, 720.0));
    fixture.settle();
    let field = fixture.by_role(Role::COMBO_BOX).first().copied().expect("the closed field shows");
    fixture.click(&field);
    fixture.idle(3);
    let rect = popover(&fixture);
    assert!((rect.center().x - field.rect.center().x).abs() < 2.0, "it is centred on the field: {:?} under {:?}", rect, field.rect);
    assert!(rect.min.y >= field.rect.max.y - 1.0, "it hangs below the field: {:?} under {:?}", rect, field.rect);
    assert!((rect.size() - Vec2::new(200.0, 360.0)).length() < 6.0, "it opens at the given size, not the field's dropdown: {rect:?}");
    let grip = rect.center_bottom() - Vec2::new(0.0, 1.0);
    fixture.drag_at(grip, Vec2::new(0.0, 80.0));
    fixture.idle(3);
    let resized = popover(&fixture);
    assert!(resized.height() > rect.height() + 40.0, "the grip resizes the opening size: {rect:?} -> {resized:?}");
}

/// Opened at a size narrower than its content wants, the popover lays its content out at that size: the Size and
/// Hardness rows end inside its padding on the right as the tip starts inside it on the left, and the search row's
/// gear shows (photocraft#26230). The body used to run in the room the field leaves, and the popover clipped it.
#[trial]
fn a_picker_opened_narrower_than_its_content_fits_its_content_inside() {
    let host = Rc::new(RefCell::new(Host { current: Some(HARD), state: BrushPickerState::new(), picks: Vec::new() }));
    let shown = Rc::clone(&host);
    let mut fixture = Fixture::new(move |ui| {
        let mut host = shown.borrow_mut();
        let Host { current, state, .. } = &mut *host;
        ui.horizontal(|ui| {
            ui.add_space(300.0);
            let rows = PresetSource::new(state.parts, PresetFns::new(two_rows));
            let values = BrushPickerValues::new(12.0, Some(1.0)).with_tip(TipAngle::new(0.0, 1.0));
            let _ = BrushPresetPicker::new("Brush Preset picker", Bind::bound(current), &rows, Bind::bound(state), values)
                .resizable(SaveKey::new("craft_draw_tests.brush_picker_narrow"))
                .centered_size(Vec2::new(280.0, 360.0))
                .show(ui);
        });
    });
    fixture.room(Vec2::new(900.0, 720.0));
    fixture.settle();
    let field = fixture.by_role(Role::COMBO_BOX).first().copied().expect("the closed field shows");
    fixture.click(&field);
    fixture.idle(3);
    let rect = popover(&fixture);
    let sliders = fixture.by_role(Role::SLIDER);
    let left = sliders.iter().map(|target| target.rect.min.x).fold(f32::INFINITY, f32::min) - rect.min.x;
    for label in ["Size", "Hardness"] {
        let slider = sliders.iter().find(|target| name(fixture.tree(), target.node) == Some(label)).expect("the slider shows");
        let right = rect.max.x - slider.rect.max.x;
        assert!(left > 0.0 && right >= left - 0.5, "{label} ends inside the padding as the tip starts inside it: {:?} in {rect:?}", slider.rect);
    }
    let buttons = fixture.by_role(Role::BUTTON);
    let gear = buttons.iter().find(|target| name(fixture.tree(), target.node) == Some("Brush Preset Options")).expect("the gear shows");
    assert!(rect.contains_rect(gear.rect) && gear.rect.width() > 1.0, "the gear is inside the popover: {:?} in {rect:?}", gear.rect);
}

/// A resized popover keeps only its size: each opening places it from its field or point at that size. Its grips
/// stand only on the edges its anchor leaves free.
#[trial]
fn a_resized_picker_reopens_at_the_size_its_grip_left() {
    let (mut fixture, host) = opened_rig(false, true);
    let field = fixture.by_role(Role::COMBO_BOX).first().copied().expect("the closed field shows");
    fixture.click(&field);
    fixture.idle(3);
    let first = popover(&fixture);
    fixture.drag_at(first.left_center() + Vec2::new(1.0, 0.0), Vec2::new(-60.0, 0.0));
    fixture.idle(3);
    let held = popover(&fixture);
    assert!((held.width() - first.width()).abs() < 1.0, "the edge at the field's start has no grip: {first:?} -> {held:?}");
    fixture.drag_at(first.right_bottom() - Vec2::splat(1.0), Vec2::new(60.0, 80.0));
    fixture.idle(3);
    let resized = popover(&fixture);
    assert!(resized.width() > first.width() + 30.0 && resized.height() > first.height() + 40.0, "the corner grip resizes: {first:?} -> {resized:?}");
    fixture.key(Key::Escape, Modifiers::NONE);
    fixture.idle(3);
    assert!(fixture.by_role(Role::DIALOG).is_empty(), "Escape closes the popover");

    host.borrow_mut().offset = 120.0;
    fixture.idle(3);
    let moved = fixture.by_role(Role::COMBO_BOX).first().copied().expect("the field shows");
    assert!(moved.rect.min.y > field.rect.min.y + 100.0, "the field moved down: {:?} -> {:?}", field.rect, moved.rect);
    fixture.click(&moved);
    fixture.idle(3);
    let reopened = popover(&fixture);
    assert!((reopened.size() - resized.size()).abs().max_elem() < 1.0, "the reopened popover keeps the size: {resized:?} -> {reopened:?}");
    let under = reopened.min.y - moved.rect.max.y;
    assert!(
        (-1.0..16.0).contains(&under) && (reopened.min.x - moved.rect.min.x).abs() < 16.0,
        "it hangs under the moved field: {:?} / {reopened:?}",
        moved.rect
    );
    fixture.key(Key::Escape, Modifiers::NONE);
    fixture.idle(3);

    let point = Pos2::new(220.0, 60.0);
    {
        let mut host = host.borrow_mut();
        host.at = Some(point);
        host.open = true;
    }
    fixture.idle(3);
    let at_point = popover(&fixture);
    assert!((at_point.size() - resized.size()).abs().max_elem() < 1.0, "opened at a point it keeps the size: {resized:?} -> {at_point:?}");
    assert!((at_point.min - point).length() < 32.0, "it hangs from the new point: {at_point:?}");
}

#[trial]
fn the_head_shows_angle_and_roundness_beside_size() {
    let (mut fixture, host) = opened_rig(true, false);
    let tip = fixture.by_label("Tip angle and roundness").expect("the angle widget shows in the head");
    let size = fixture.by_label("Size").expect("the Size field shows");
    assert!(tip.rect.max.x <= size.rect.min.x + 1.0, "the angle widget comes first: {:?} / {:?}", tip.rect, size.rect);
    fixture.click_at(tip.rect.center() + Vec2::new(tip.rect.width() / 4.0, -tip.rect.height() / 4.0));
    fixture.idle(3);
    let host = host.borrow();
    assert!(host.tip_edits > 0, "the widget edits the tip");
    assert!(host.values.tip.is_some_and(|tip| tip.degrees != 0.0), "a press off the roundness dots turns the angle: {:?}", host.values.tip);
}

/// A sampled tip keeps the Hardness row in place, greyed and empty, and offers Restore to original size left of Size;
/// a press on it sets the tip's own size, and the button rests dim once the size is that.
#[trial]
fn a_sampled_tip_greys_hardness_and_restores_its_own_size() {
    let (mut fixture, host) = opened_rig(true, false);
    let round_rows = fixture.by_label("Brush Preset Options").map(|gear| gear.rect.top());
    assert!(fixture.by_label("Restore to original size").is_none(), "a round tip has no restore button");
    host.borrow_mut().values = BrushPickerValues::new(30.0, None).with_tip(TipAngle::new(0.0, 1.0)).with_sampled(37.0);
    fixture.settle();
    let hardness = fixture.by_role(Role::SPIN_BUTTON).into_iter().find(|target| fixture.tree().name_of(target.node) == Some("Hardness"));
    let hardness = hardness.expect("the Hardness field stays for a sampled tip");
    assert!(fixture.tree().is_disabled_key(hardness.node), "the Hardness field is greyed");
    assert_eq!(fixture.by_label("Brush Preset Options").map(|gear| gear.rect.top()), round_rows, "the rows below do not move");
    let restore = fixture.by_label("Restore to original size").expect("the restore button shows for a sampled tip");
    let size = fixture.by_label("Size").expect("the Size field");
    assert!(restore.rect.max.x <= size.rect.min.x + 1.0, "the button sits left of Size: {:?} / {:?}", restore.rect, size.rect);
    fixture.click(&restore);
    fixture.idle(3);
    assert_eq!(host.borrow().values.diameter, 37.0, "the tip's own size");
    let restore = fixture.by_label("Restore to original size").expect("the button stays");
    assert!(fixture.tree().is_disabled_key(restore.node), "the button rests dim at the tip's own size");
}

#[trial]
fn a_roundness_dot_dragged_to_the_centre_of_the_head_widget_gives_zero() {
    let (mut fixture, host) = opened_rig(true, false);
    host.borrow_mut().values.tip = Some(TipAngle::new(0.0, 0.5));
    fixture.settle();
    let tip = fixture.by_label("Tip angle and roundness").expect("the angle widget shows");
    let quarter = tip.rect.height() / 4.0;
    fixture.drag_at(tip.rect.center() + Vec2::new(0.0, quarter), Vec2::new(0.0, -quarter));
    fixture.idle(3);
    let roundness = host.borrow().values.tip.map(|tip| tip.roundness);
    assert_eq!(roundness, Some(0.0), "the dot at the centre is a roundness of 0, not 1 %");
}

#[trial]
fn escape_reverts_size_hardness_angle_and_roundness() {
    let (mut fixture, host) = opened_rig(true, false);
    let tip = fixture.by_label("Tip angle and roundness").expect("the angle widget shows");
    fixture.click_at(tip.rect.center() + Vec2::new(tip.rect.width() / 4.0, -tip.rect.height() / 4.0));
    fixture.key(Key::ArrowDown, Modifiers::ALT);
    for label in ["Size", "Hardness"] {
        let slider = fixture.by_role(Role::SLIDER).into_iter().find(|target| fixture.tree().name_of(target.node) == Some(label));
        let slider = slider.unwrap_or_else(|| panic!("the {label} slider shows"));
        fixture.click_at(slider.rect.left_center() + Vec2::new(slider.rect.width() * 0.8, 0.0));
    }
    fixture.idle(3);
    let edited = host.borrow().values;
    let tip_now = edited.tip.expect("the tip stays");
    assert!(edited.diameter != OPENED.diameter && edited.hardness != OPENED.hardness, "Size and Hardness changed: {edited:?}");
    assert!(tip_now.degrees != 0.0 && tip_now.roundness < 1.0, "angle and roundness changed: {edited:?}");
    fixture.key(Key::Escape, Modifiers::NONE);
    fixture.idle(3);
    assert_eq!(host.borrow().values, OPENED, "Escape puts all four back");
}

/// Types `text` into the head's number field named `label` and commits it with Enter.
fn type_into(fixture: &mut Fixture, label: &str, text: &str) {
    let field = fixture.by_role(Role::SPIN_BUTTON).into_iter().find(|target| fixture.tree().name_of(target.node) == Some(label));
    let field = field.unwrap_or_else(|| panic!("the {label} field shows"));
    fixture.click(&field);
    fixture.key(Key::A, Modifiers::COMMAND);
    fixture.type_text(text);
    fixture.key(Key::Enter, Modifiers::NONE);
    fixture.idle(3);
}

#[trial]
fn enter_commits_and_closes_both_picker_forms_at_either_anchor() {
    for at_point in [false, true] {
        for compact in [false, true] {
            let (mut fixture, host) = opened_rig_with_options(at_point, false, compact, true);
            if !at_point {
                let field = fixture.by_role(Role::COMBO_BOX).first().copied().expect("the closed field shows");
                fixture.click(&field);
                fixture.settle();
            }
            type_into(&mut fixture, "Size", "9999");
            {
                let host = host.borrow();
                let [alert] = host.alerts.as_slice() else { panic!("the invalid size reports one range alert: {:?}", host.alerts) };
                assert_eq!((alert.typed, alert.kept, host.values.diameter), (9999.0, 5000.0, 5000.0));
            }
            assert!(!fixture.by_role(Role::DIALOG).is_empty(), "the field keeps Enter for the range alert: at_point={at_point}, compact={compact}");

            type_into(&mut fixture, "Size", "40");
            assert_eq!(host.borrow().values.diameter, 40.0, "the valid size lands before the picker closes");
            assert_eq!(host.borrow().alerts.len(), 1);
            assert!(fixture.by_role(Role::DIALOG).is_empty(), "the valid Enter closes the picker");
            if at_point {
                assert!(!host.borrow().open, "closing writes back to the canvas opening binding");
            }
        }
    }
}

#[trial]
fn closing_on_enter_keeps_search_activation_and_escape_reversion() {
    let (mut fixture, host) = opened_rig_with_options(false, false, false, true);
    let field = fixture.by_role(Role::COMBO_BOX).first().copied().expect("the closed field shows");
    fixture.click(&field);
    fixture.settle();
    fixture.type_text("Soft Round");
    fixture.idle(3);
    fixture.key(Key::ArrowDown, Modifiers::NONE);
    fixture.key(Key::Enter, Modifiers::NONE);
    fixture.idle(3);
    assert_eq!(host.borrow().current, Some(1), "Enter still activates the result from the search field");
    assert!(fixture.by_role(Role::DIALOG).is_empty(), "activating the preset closes the picker");

    let (mut fixture, host) = opened_rig_with_options(true, false, false, true);
    let size = fixture.by_role(Role::SLIDER).into_iter().find(|target| fixture.tree().name_of(target.node) == Some("Size"));
    let size = size.expect("the Size slider shows").rect;
    fixture.click_at(size.left_center() + Vec2::new(size.width() * 0.8, 0.0));
    fixture.idle(3);
    assert_ne!(host.borrow().values.diameter, OPENED.diameter, "the slider changes Size before Escape");
    fixture.key(Key::Escape, Modifiers::NONE);
    fixture.idle(3);
    assert_eq!(host.borrow().values, OPENED, "Escape restores the opening values");
    assert!(!host.borrow().open);
}

/// Size and Hardness typed past their ranges keep the closest value and report the range alert once each, with the
/// picker still open; a typed value in range and a slider press report none.
#[trial]
fn size_and_hardness_typed_out_of_range_report_the_range_alert() {
    let (mut fixture, host) = opened_rig(true, false);
    type_into(&mut fixture, "Size", "9999");
    {
        let host = host.borrow();
        assert_eq!(host.values.diameter, 5000.0, "Size keeps the largest diameter");
        let [alert] = host.alerts.as_slice() else { panic!("one alert for Size: {:?}", host.alerts) };
        assert_eq!((alert.typed, alert.kept, alert.range.clone()), (9999.0, 5000.0, 1.0..=5000.0));
        assert!(host.open, "the picker stays open");
    }
    type_into(&mut fixture, "Size", "0");
    assert_eq!(host.borrow().values.diameter, 1.0, "Size keeps the smallest diameter");
    assert_eq!(host.borrow().alerts.len(), 2, "a typed 0 is out of range too");
    type_into(&mut fixture, "Hardness", "150");
    {
        let host = host.borrow();
        assert_eq!(host.values.hardness, Some(1.0), "Hardness keeps 100 %");
        let alert = host.alerts.last().expect("an alert for Hardness");
        assert_eq!((host.alerts.len(), alert.typed, alert.kept, alert.range.clone()), (3, 150.0, 100.0, 0.0..=100.0));
    }
    type_into(&mut fixture, "Size", "40");
    let slider = fixture.by_role(Role::SLIDER).into_iter().find(|target| fixture.tree().name_of(target.node) == Some("Hardness"));
    let slider = slider.expect("the Hardness slider shows").rect;
    fixture.click_at(slider.left_center() + Vec2::new(slider.width() * 0.8, 0.0));
    fixture.idle(3);
    let host = host.borrow();
    assert_eq!(host.values.diameter, 40.0);
    assert_eq!(host.alerts.len(), 3, "a value in range and a slider press alert nothing: {:?}", host.alerts);
}

/// The app's side of a picker that shows the range alert it reports on a dialog host, as an app does.
struct Alerting {
    current: Option<u32>,
    state: BrushPickerState<u32>,
    values: BrushPickerValues,
    open: bool,
    dialogs: DialogHost,
}

/// A picker opened at [`POINT`] whose range alerts open on `dialogs`, drawn after the picker.
fn alerting_rig() -> (Fixture, Rc<RefCell<Alerting>>) {
    let host = Rc::new(RefCell::new(Alerting {
        current: Some(HARD),
        state: BrushPickerState::new(),
        values: OPENED,
        open: true,
        dialogs: DialogHost::new(),
    }));
    let shown = Rc::clone(&host);
    let mut fixture = Fixture::new(move |ui| {
        let mut host = shown.borrow_mut();
        let Alerting { current, state, values, open, dialogs } = &mut *host;
        let rows = PresetSource::new(state.parts, PresetFns::new(two_rows));
        let out = BrushPresetPicker::new("Brush Preset picker", Bind::bound(current), &rows, Bind::bound(state), *values)
            .open_at(POINT, Bind::bound(open))
            .show(ui);
        if let Some(diameter) = out.diameter.landed() {
            values.diameter = *diameter;
        }
        if let Some(alert) = &out.out_of_range {
            let _ = dialogs.open(HostedAlert::new(Alert::range("Alert", alert, &Env::of(ui))));
        }
        dialogs.run(ui);
    });
    fixture.room(Vec2::new(640.0, 760.0));
    fixture.settle();
    (fixture, host)
}

/// The range alert the picker raises opens over it, and the picker stays open under the alert and after its OK, so
/// the next value can be typed; a typed Size fraction is cut off without an alert.
#[trial]
fn the_picker_stays_open_under_its_range_alert_and_after_ok() {
    let (mut fixture, host) = alerting_rig();
    type_into(&mut fixture, "Size", "2.5");
    assert_eq!(host.borrow().values.diameter, 2.0, "a typed fraction is cut off, not rounded");
    assert!(host.borrow().dialogs.is_empty(), "a value in range opens no alert");
    type_into(&mut fixture, "Size", "9999");
    fixture.idle(4);
    assert_eq!(host.borrow().values.diameter, 5000.0);
    assert!(!host.borrow().dialogs.is_empty(), "the alert is open");
    assert!(host.borrow().open, "the picker stays open under the alert");
    let ok = fixture.by_label("OK").expect("the alert's OK shows");
    fixture.click(&ok);
    fixture.idle(4);
    assert!(host.borrow().dialogs.is_empty(), "OK closes the alert");
    assert!(host.borrow().open, "the picker stays open after OK");
    assert_eq!(host.borrow().values.diameter, 5000.0, "OK keeps the closest value");
}

/// The memoized views of `props` that ran in the last frame.
fn views_ran(fixture: &Fixture, props: &str) -> usize {
    last_frame_memo_runs(fixture.ctx()).into_iter().filter(|(name, _, run)| name.contains(props) && *run == MemoRun::Ran).count()
}

/// The memoized views of `props` that replayed in the last frame.
fn views_replayed(fixture: &Fixture, props: &str) -> usize {
    last_frame_memo_runs(fixture.ctx()).into_iter().filter(|(name, _, run)| name.contains(props) && *run == MemoRun::Replayed).count()
}

/// While nothing changes the open picker's head and preset list replay; each move of a Size drag runs the head's view
/// and replays the list.
#[trial]
fn a_size_drag_runs_the_head_and_replays_the_preset_list() {
    let (mut fixture, host) = opened_rig(true, false);
    fixture.frame(vec![]);
    assert_eq!((views_ran(&fixture, "HeadProps"), views_ran(&fixture, "ListProps")), (0, 0), "an idle frame runs neither view");
    let slider = fixture.by_role(Role::SLIDER).into_iter().find(|target| fixture.tree().name_of(target.node) == Some("Size"));
    let slider = slider.expect("the Size slider shows").rect;
    let from = slider.left_center() + Vec2::new(slider.width() * 0.3, 0.0);
    fixture.frame(vec![moved(from)]);
    fixture.frame(vec![press(from)]);
    for step in 1..=4 {
        fixture.frame(vec![moved(from + Vec2::new(8.0 * step as f32, 0.0))]);
        assert!(views_ran(&fixture, "HeadProps") > 0, "move {step} runs the head");
        assert_eq!(views_ran(&fixture, "ListProps"), 0, "move {step} runs no list view");
        assert!(views_replayed(&fixture, "ListProps") > 0, "move {step} replays the list");
    }
    fixture.frame(vec![release(from + Vec2::new(32.0, 0.0))]);
    assert_ne!(host.borrow().values.diameter, OPENED.diameter, "the drag edited the size");
}

fn linear_position(value: f64, min: f64, max: f64) -> f64 {
    (value - min) / (max - min)
}

fn linear_value(position: f64, min: f64, max: f64) -> f64 {
    min + position * (max - min)
}

/// The app's track curve, as the Brushes panel takes it, sets where a click on the head's Size slider lands; without
/// it the slider keeps its log track.
#[trial]
fn the_head_size_slider_follows_the_apps_track_curve() {
    let mut middle = [0.0; 2];
    for (n, scale) in [None, Some(SliderScale::custom(linear_position, linear_value))].into_iter().enumerate() {
        let (mut fixture, host) = opened_rig(true, false);
        host.borrow_mut().size_scale = scale;
        fixture.settle();
        let slider = fixture.by_role(Role::SLIDER).into_iter().find(|target| fixture.tree().name_of(target.node) == Some("Size"));
        fixture.click_at(slider.expect("the Size slider shows").rect.center()).settle();
        middle[n] = host.borrow().values.diameter;
    }
    // The log track has about 70 px at its middle, a linear one about 2500.
    assert!(middle[1] > middle[0] * 10.0, "log {} vs linear {}", middle[0], middle[1]);
}

/// The keys of the recent row's entries, newest first.
fn recent_keys(state: &BrushPickerState<u32>) -> Vec<u32> {
    state.recent.iter().map(|entry| entry.key).collect()
}

/// The current preset goes to the front of the recent row once, a preset picked again moves there, the row keeps at
/// most seven, as the reference application's row, and a preset that no longer exists leaves it.
#[trial]
fn note_recent_keeps_the_newest_seven_that_still_exist() {
    let mut state = BrushPickerState::<u32>::new();
    let all = |_: &u32| true;
    assert!(state.note_recent(Some(RecentBrush::new(1)), all));
    assert!(!state.note_recent(Some(RecentBrush::new(1)), all), "the same preset again changes nothing");
    assert!(state.note_recent(Some(RecentBrush::new(2)), all));
    assert!(state.note_recent(Some(RecentBrush::new(1)), all));
    assert_eq!(recent_keys(&state), vec![1, 2], "a preset picked again moves to the front");
    for key in 3..=12 {
        let _ = state.note_recent(Some(RecentBrush::new(key)), all);
    }
    assert_eq!(recent_keys(&state), (6..=12).rev().collect::<Vec<_>>(), "the row keeps the newest seven");
    assert!(state.note_recent(None, |key| *key != 12));
    assert_eq!(recent_keys(&state).first(), Some(&11), "a deleted preset leaves the row");
    assert!(!state.note_recent(Some(RecentBrush::new(40)), |key| *key != 40), "a preset that does not exist is not noted");
    assert!(!state.release_recent(), "no hold to end");
}

/// Show Recent Brushes is part of the remembered view: it comes back through `restore`, and settings saved before it
/// existed keep the row shown.
#[trial]
fn show_recent_brushes_round_trips_through_the_settings() {
    let mut state = BrushPickerState::<u32>::new();
    assert!(state.recent_row && state.settings().recent_row, "the row shows by default");
    state.recent_row = false;
    let saved = serde_json::to_value(state.settings()).expect("the settings serialise");
    let mut fresh = BrushPickerState::<u32>::new();
    fresh.restore(&serde_json::from_value::<BrushPickerSettings>(saved).expect("the settings read back"));
    assert!(!fresh.recent_row, "the hidden row stays hidden");
    let old: BrushPickerSettings = serde_json::from_value(serde_json::json!({"search": false})).expect("old settings read");
    assert!(old.recent_row, "settings without the key show the row");
}

const NEWEST: u32 = 40;

/// Two groups of 20 brushes, the second holding the newest one last.
fn grouped_rows(_: &(), env: &Env) -> Vec<PresetRow<u32>> {
    let paint = BrushRowPaint::new(FacePaint::new(1, |_, _| {}), FacePaint::new(2, |_, _| {}));
    let brush = |key: u32| brush_row(key, format!("Brush {key}"), 1, 45.0, BrushCardParts::ALL, env, &paint);
    let mut rows = vec![PresetRow::group(100, "First", 0)];
    rows.extend((1..=20).map(brush));
    rows.push(PresetRow::group(101, "Second", 0));
    rows.extend((21..=NEWEST).map(brush));
    rows
}

/// The inputs of an app's memoized view of the picker, opened at [`POINT`].
#[derive(MemoProps)]
struct ViewProps<'a> {
    current: Option<u32>,
    state: &'a mut Tracked<BrushPickerState<u32>>,
    open: bool,
}

fn picker_view(props: &mut ViewProps<'_>, ui: &mut egui::Ui) {
    let rows = PresetSource::new((), PresetFns::new(grouped_rows));
    let values = BrushPickerValues::new(12.0, Some(1.0));
    let _ = BrushPresetPicker::new("Brush Preset picker", Bind::bound(&mut props.current), &rows, bind_tracked!(props.state), values)
        .open_at(POINT, Bind::bound(&mut props.open))
        .show(ui);
}

/// The app's side of [`picker_view`].
struct Viewed {
    current: Option<u32>,
    state: Tracked<BrushPickerState<u32>>,
    open: bool,
}

/// [`picker_view`] in a memoized view, open, with preset 1 current and the second group closed.
fn view_rig() -> (Fixture, Rc<RefCell<Viewed>>) {
    let mut state = BrushPickerState::new();
    state.browser.toggled.insert(101);
    let host = Rc::new(RefCell::new(Viewed { current: Some(1), state: Tracked::new(state), open: true }));
    let shown = Rc::clone(&host);
    let mut fixture = Fixture::new(move |ui| {
        let Viewed { current, state, open } = &mut *shown.borrow_mut();
        let _ = MemoView::new("picker", ViewProps { current: *current, state, open: *open }, picker_view).show(ui);
    });
    fixture.room(Vec2::new(640.0, 720.0));
    fixture.settle();
    (fixture, host)
}

/// The app asks the open picker for a preset in a closed group below the visible rows (storytold/photocraft#28239): its
/// group opens and it scrolls into view once, so the user can scroll away. The memoized view around the picker runs it
/// in a measuring run first, which leaves the request to the real run.
#[trial]
fn an_open_picker_scrolls_to_the_preset_the_app_asks_for_once() {
    let (mut fixture, host) = view_rig();
    let newest = format!("Brush {NEWEST}, 45 px");
    assert!(fixture.by_label(&newest).is_none(), "its group is closed");

    host.borrow_mut().current = Some(NEWEST);
    host.borrow_mut().state.reveal(NEWEST);
    fixture.idle(5);
    let popup = popover(&fixture);
    let tile = fixture.by_label(&newest).expect("the preset shows").rect;
    assert!(popup.contains_rect(tile), "{tile:?} is wholly in the picker {popup:?}");

    fixture.frame(vec![Event::PointerMoved(tile.center())]);
    fixture.frame(vec![Event::MouseWheel {
        source: egui::MouseWheelSource::Unknown,
        unit: egui::MouseWheelUnit::Point,
        delta: Vec2::new(0.0, 5000.0),
        phase: egui::TouchPhase::Move,
        modifiers: Modifiers::NONE,
    }]);
    fixture.idle(30);
    let after = fixture.by_label(&newest).map(|target| target.rect);
    assert!(after.is_none_or(|after| after.min.y > tile.min.y), "the list scrolled away and stays there: {after:?}");
}

/// The app closes the picker and asks it for a preset before the next pass: the closed picker opens no group.
#[trial]
fn a_picker_the_app_closed_opens_no_group_for_a_request() {
    let (mut fixture, host) = view_rig();
    host.borrow_mut().open = false;
    host.borrow_mut().state.reveal(NEWEST);
    fixture.idle(3);
    assert!(host.borrow().state.browser.toggled.contains(&101), "the second group stays closed");
}

/// A picker over two presets with no current preset and the recent row holding Soft Round then Hard Round, opened
/// from its field.
fn recent_rig() -> (Fixture, Rc<RefCell<Host>>) {
    let mut state = BrushPickerState::new();
    state.recent =
        vec![RecentBrush::new(1).size(100.0).tool(RecentTool::new("history", "History Brush Tool", IconId::new("brush"))), RecentBrush::new(HARD)];
    let host = Rc::new(RefCell::new(Host { current: None, state, picks: Vec::new() }));
    let shown = Rc::clone(&host);
    let mut fixture = Fixture::new(move |ui| {
        let mut host = shown.borrow_mut();
        let Host { current, state, picks } = &mut *host;
        let rows = PresetSource::new(state.parts, PresetFns::new(two_rows));
        let values = BrushPickerValues::new(12.0, Some(1.0));
        let out = BrushPresetPicker::new("Brush Preset picker", Bind::bound(current), &rows, Bind::bound(state), values).show(ui);
        picks.extend(out.picks);
    });
    fixture.room(Vec2::new(480.0, 720.0));
    fixture.settle();
    let field = fixture.by_role(Role::COMBO_BOX).first().copied().expect("the closed field shows");
    fixture.click(&field);
    fixture.idle(3);
    (fixture, host)
}

/// The recent row sits under the search row; a click on its first tile picks Soft Round with the entry's size and tool
/// and keeps the picker open.
#[trial]
fn a_click_on_a_recent_tile_picks_that_preset() {
    let (mut fixture, host) = recent_rig();
    let gear = fixture.by_label("Brush Preset Options").expect("the gear sits in the search row");
    let row = fixture.by_label("Recent brushes").expect("the recent row shows");
    assert!(row.rect.min.y >= gear.rect.max.y - 1.0, "the row is under the search row: {:?} / {:?}", gear.rect, row.rect);
    fixture.click_at(row.rect.left_top() + Vec2::splat(12.0));
    fixture.idle(3);
    let host = host.borrow();
    let entry = host.state.recent[0].clone();
    let picked = host.picks.iter().any(|pick| matches!(pick, BrushPick::Recent { entry: e, closes: false, .. } if *e == entry));
    assert!(picked, "the tile's entry is picked: {:?}", host.picks);
    assert_eq!(host.current, Some(1), "the binding holds it");
    assert!(!fixture.by_role(Role::DIALOG).is_empty(), "a click keeps the picker open");
    assert_eq!(recent_keys(&host.state), vec![1, HARD], "the row keeps its order");
}

/// An entry used in a tool names the tool and its own size, which shows under the tip.
#[trial]
fn a_recent_entry_shows_its_tool_and_size() {
    let (fixture, _) = recent_rig();
    let names: Vec<String> = fixture.tree().keys().into_iter().filter_map(|key| name(fixture.tree(), key).map(str::to_owned)).collect();
    assert!(names.iter().any(|name| name.starts_with("Soft Round (History Brush Tool), 100")), "the entry names its tool and size: {names:?}");
}

/// The gear's Show Recent Brushes hides the row and reports the changed view for the app to save.
#[trial]
fn show_recent_brushes_hides_the_row() {
    let (mut fixture, host) = recent_rig();
    assert!(fixture.by_label("Recent brushes").is_some(), "the row shows");
    let gear = fixture.by_label("Brush Preset Options").expect("the gear shows");
    fixture.click(&gear);
    fixture.idle(3);
    let toggle = fixture.by_label("Show Recent Brushes").expect("the gear lists Show Recent Brushes");
    fixture.click(&toggle);
    fixture.idle(3);
    assert!(!host.borrow().state.recent_row, "the box turned the row off");
    assert!(fixture.by_label("Recent brushes").is_none(), "the row is gone");
}

/// App rows belong to the visible compact header, not only its discarded measurement pass.
#[trial]
fn compact_app_rows_replay_measurement_and_commit_visible_values() {
    use craft_ui::contract::Show as _;
    use craft_ui::form::SliderField;

    let host = Rc::new(RefCell::new((None::<u32>, BrushPickerState::new(), 25.0_f64)));
    let calls = Rc::new(RefCell::new(Vec::<Vec<bool>>::new()));
    let (held, seen) = (Rc::clone(&host), Rc::clone(&calls));
    let mut fixture = Fixture::new(move |ui| {
        let mut host = held.borrow_mut();
        let (current, state, tolerance) = &mut *host;
        let trace = Rc::new(RefCell::new(Vec::new()));
        let record = Rc::clone(&trace);
        // A captured owned label stays usable without consuming the callback's environment.
        let label = String::from("Tolerance");
        let rows = PresetSource::new((), PresetFns::new(|_, _| Vec::<PresetRow<u32>>::new()));
        let _ = BrushPresetPicker::new("Compact brush", Bind::bound(current), &rows, Bind::bound(state), OPENED)
            .compact(true)
            .rows(move |ui| {
                record.borrow_mut().push(ui.is_sizing_pass());
                let _ = SliderField::new(label.clone(), Bind::bound(tolerance), 0.0..=100.0).step(1.0).show(ui);
            })
            .show(ui);
        seen.borrow_mut().push(trace.borrow().clone());
    });
    fixture.room(Vec2::new(640.0, 760.0));
    fixture.settle();
    let field = fixture.by_role(Role::COMBO_BOX).first().copied().expect("the compact field shows");
    fixture.click(&field);
    fixture.settle();
    assert!(fixture.by_label("Size").is_some(), "the built-in head is visible");
    assert!(calls.borrow().iter().any(|trace| trace.contains(&true)), "the actual header was measured: {:?}", calls.borrow());
    assert!(fixture.by_label("Tolerance").is_some(), "the custom row survives header measurement: {:?}", calls.borrow());
    assert!(
        calls.borrow().iter().any(|trace| trace
            .iter()
            .position(|&sizing| sizing)
            .zip(trace.iter().rposition(|&sizing| !sizing))
            .is_some_and(|(measure, visible)| measure < visible)),
        "one callback instance runs for measurement and the later visible header: {:?}",
        calls.borrow()
    );
    let slider = fixture
        .by_role(Role::SLIDER)
        .into_iter()
        .find(|target| fixture.tree().name_of(target.node) == Some("Tolerance"))
        .expect("the actual app-row slider is accessible");
    fixture.click_at(slider.rect.left_center() + Vec2::new(slider.rect.width() * 0.8, 0.0));
    fixture.settle();
    assert!(host.borrow().2 > 50.0, "the visible control commits to the app's borrowed value: {}", host.borrow().2);
}

/// A Brushes panel over two presets with or without the Brush Settings button; the host keeps the panel's picks.
fn panel_rig(settings: bool) -> (Fixture, Rc<RefCell<Vec<BrushPick<u32>>>>) {
    use craft_draw::ui::brush_presets::BrushesPanel;
    use craft_ui::patterns::presets::PresetState;
    let picks = Rc::new(RefCell::new(Vec::new()));
    let kept = Rc::clone(&picks);
    let mut state = PresetState::<u32>::new();
    let mut diameter = 12.0;
    let mut fixture = Fixture::new(move |ui| {
        let rows = PresetSource::new(BrushCardParts::default(), PresetFns::new(two_rows));
        let out = BrushesPanel::new("Brushes", &rows, Bind::bound(&mut state), Bind::bound(&mut diameter), 5000.0).settings(settings).show(ui);
        kept.borrow_mut().extend(out.picks);
    });
    fixture.room(Vec2::new(320.0, 480.0));
    fixture.settle();
    (fixture, picks)
}

/// The Brushes panel's Brush Settings button sits right of the Size field, and a click on it picks Open Settings; a
/// panel without it shows no such button.
#[trial]
fn the_brushes_panel_settings_button_sits_right_of_size_and_opens_settings() {
    let (mut fixture, picks) = panel_rig(true);
    let size = fixture.by_label("Size").expect("the Size field shows");
    let button = fixture.by_label("Brush Settings…").expect("the Brush Settings button shows");
    assert!(button.rect.min.x >= size.rect.max.x - 1.0, "the button is right of Size: {:?} / {:?}", size.rect, button.rect);
    assert!(button.rect.min.y < size.rect.max.y && size.rect.min.y < button.rect.max.y, "on Size's line: {:?} / {:?}", size.rect, button.rect);
    fixture.click(&button);
    fixture.idle(3);
    assert!(picks.borrow().contains(&BrushPick::OpenSettings), "the click picks Open Settings: {:?}", picks.borrow());

    let (plain, _) = panel_rig(false);
    assert!(plain.by_label("Size").is_some() && plain.by_label("Brush Settings…").is_none(), "without it the panel has no button");
}

/// A picker opened (again) on Soft Round with the brush values of [`OPENED`], at a point or from its field.
fn reopened_on_soft(at_point: bool) -> (Fixture, Rc<RefCell<Opened>>) {
    let (mut fixture, host) = opened_rig(at_point, false);
    if !at_point {
        let field = fixture.by_role(Role::COMBO_BOX).first().copied().expect("the closed field shows");
        fixture.click(&field);
        fixture.settle();
    }
    fixture.key(Key::Escape, Modifiers::NONE);
    fixture.idle(3);
    host.borrow_mut().current = Some(1);
    // The tiles of the recent row carry the presets' names too; the tests pick from the list.
    host.borrow_mut().state.recent_row = false;
    if at_point {
        host.borrow_mut().open = true;
    } else {
        let field = fixture.by_role(Role::COMBO_BOX).first().copied().expect("the closed field shows");
        fixture.click(&field);
    }
    fixture.idle(3);
    assert!(!fixture.by_role(Role::DIALOG).is_empty(), "the picker is open again");
    (fixture, host)
}

/// A double click on a preset applies it and closes the picker; a single click applies it and keeps the picker open.
#[trial]
fn a_double_click_on_a_preset_applies_it_and_closes_the_picker() {
    for at_point in [true, false] {
        let (mut fixture, host) = reopened_on_soft(at_point);
        let hard = fixture.by_label("Hard Round, 12 px").expect("the presets show");
        fixture.click(&hard);
        fixture.idle(3);
        assert_eq!(host.borrow().current, Some(HARD), "a single click applies the preset");
        assert!(!fixture.by_role(Role::DIALOG).is_empty(), "and keeps the picker open: at_point={at_point}");
        host.borrow_mut().current = Some(1);
        fixture.idle(3);
        let hard = fixture.by_label("Hard Round, 12 px").expect("the presets show");
        fixture.click(&hard);
        fixture.click(&hard);
        fixture.idle(3);
        assert_eq!(host.borrow().current, Some(HARD), "a double click applies the preset");
        assert!(fixture.by_role(Role::DIALOG).is_empty(), "and closes the picker: at_point={at_point}");
    }
}

/// Escape puts back the preset the picker opened with and every value, also after a preset was picked in it.
#[trial]
fn escape_after_a_pick_puts_the_opening_preset_and_values_back() {
    for at_point in [true, false] {
        let (mut fixture, host) = reopened_on_soft(at_point);
        let hard = fixture.by_label("Hard Round, 12 px").expect("the presets show");
        fixture.click(&hard);
        fixture.idle(3);
        assert_eq!((host.borrow().current, host.borrow().values.diameter), (Some(HARD), 45.0), "the pick applies");
        fixture.key(Key::Escape, Modifiers::NONE);
        fixture.idle(3);
        let host = host.borrow();
        assert_eq!(host.values, OPENED, "Escape puts every value back: at_point={at_point}");
        assert_eq!((host.current, host.reverted_preset), (Some(1), Some(Some(1))), "and the preset the picker opened with: at_point={at_point}");
    }
    // A head edit before the pick is in the brush the app puts back; the opening size still wins, also where the
    // picked preset brought that same size.
    let (mut fixture, host) = reopened_on_soft(true);
    host.borrow_mut().pick_diameter = OPENED.diameter;
    type_and_leave(&mut fixture, "Size", "30", Key::Tab);
    assert_eq!(host.borrow().values.diameter, 30.0, "the head sets the size");
    let hard = fixture.by_label("Hard Round, 12 px").expect("the presets show");
    fixture.click(&hard);
    fixture.idle(3);
    fixture.key(Key::Escape, Modifiers::NONE);
    fixture.idle(3);
    assert_eq!(host.borrow().values, OPENED, "Escape after a head edit and a pick puts the opening size back");
    // Several picks: Escape still goes back to the opening, not to the first pick.
    let (mut fixture, host) = reopened_on_soft(true);
    for label in ["Hard Round, 12 px", "Soft Round, 45 px", "Hard Round, 12 px"] {
        let row = fixture.by_label(label).unwrap_or_else(|| panic!("{label} shows"));
        fixture.click(&row);
        fixture.idle(3);
    }
    host.borrow_mut().values.hardness = Some(1.0);
    fixture.key(Key::Escape, Modifiers::NONE);
    fixture.idle(3);
    assert_eq!((host.borrow().values, host.borrow().current), (OPENED, Some(1)), "after several picks Escape goes back to the opening");
    let (mut fixture, host) = reopened_on_soft(true);
    host.borrow_mut().reverted_preset = None;
    fixture.key(Key::Escape, Modifiers::NONE);
    fixture.idle(3);
    assert_eq!(host.borrow().reverted_preset, None, "Escape without a pick sets no preset back");
}

/// Types `text` into the head's number field named `label` and leaves it with `key`.
fn type_and_leave(fixture: &mut Fixture, label: &str, text: &str, key: Key) {
    let field = fixture.by_role(Role::SPIN_BUTTON).into_iter().find(|target| fixture.tree().name_of(target.node) == Some(label));
    let field = field.unwrap_or_else(|| panic!("the {label} field shows"));
    fixture.click(&field);
    fixture.key(Key::A, Modifiers::COMMAND);
    fixture.type_text(text);
    fixture.key(key, Modifiers::NONE);
    fixture.idle(3);
}

/// An entry that is no whole number reports the invalid-entry alert, keeps the value and closes the picker; a number
/// in range is taken as before, and one out of range keeps the picker open under its range alert.
#[trial]
fn text_that_is_no_number_in_size_or_hardness_is_an_invalid_entry_that_closes_the_picker() {
    for (label, text, key) in [
        ("Size", "8 30", Key::Tab),
        ("Size", "8 30", Key::Enter),
        ("Size", "abc", Key::Tab),
        ("Size", "8x", Key::Tab),
        ("Hardness", "abc", Key::Tab),
        ("Hardness", "8x", Key::Enter),
    ] {
        for compact in [false, true] {
            let what = format!("{label} {text:?} then {key:?}, compact={compact}");
            let (mut fixture, host) = opened_rig_with_options(true, false, compact, false);
            type_and_leave(&mut fixture, label, text, key);
            let host = host.borrow();
            assert_eq!(host.values, OPENED, "{what}: the value stays");
            assert_eq!(host.invalid.len(), 1, "{what}: one invalid-entry alert: {:?}", host.invalid);
            assert!(host.alerts.is_empty(), "{what}: and no range alert: {:?}", host.alerts);
            assert!(!host.open, "{what}: the picker closes");
        }
    }
    let (mut fixture, host) = opened_rig(true, false);
    type_and_leave(&mut fixture, "Size", "9999", Key::Tab);
    assert_eq!((host.borrow().invalid.len(), host.borrow().alerts.len(), host.borrow().open), (0, 1, true), "out of range stays a range alert");
    type_and_leave(&mut fixture, "Size", "30", Key::Tab);
    assert_eq!((host.borrow().values.diameter, host.borrow().invalid.len()), (30.0, 0), "a number in range is taken");
}

/// A pick from the recent row starts over from what it brings, as before the picker put back a clicked preset: Escape
/// afterwards keeps it.
#[trial]
fn escape_after_a_recent_row_pick_keeps_the_pick() {
    let (mut fixture, host) = reopened_on_soft(true);
    host.borrow_mut().state.recent_row = true;
    host.borrow_mut().state.recent = vec![RecentBrush::new(HARD), RecentBrush::new(1)];
    fixture.idle(3);
    let row = fixture.by_label("Recent brushes").expect("the recent row shows");
    fixture.click_at(row.rect.left_top() + Vec2::splat(12.0));
    fixture.idle(3);
    assert_eq!(host.borrow().current, Some(HARD), "the recent tile picks Hard Round");
    fixture.key(Key::Escape, Modifiers::NONE);
    fixture.idle(3);
    let host = host.borrow();
    assert_eq!(host.reverted_preset, None, "Escape sets no preset back after a recent-row pick");
    assert_eq!(host.current, Some(HARD), "and the pick stays");
}

/// The keyboard stays on the entry it picked when the row reorders under it: the host notes the pick, which moves it
/// to the front, and Enter then takes that entry, not the one that moved into its old place.
#[trial]
fn the_keyboard_stays_on_its_recent_entry_when_the_row_reorders() {
    let (mut fixture, host) = reopened_on_soft(true);
    host.borrow_mut().state.recent_row = true;
    host.borrow_mut().state.recent = vec![RecentBrush::new(1), RecentBrush::new(HARD)];
    fixture.idle(3);
    let row = fixture
        .by_role(Role::LIST_BOX)
        .into_iter()
        .chain(fixture.by_role(Role::LIST))
        .find(|target| fixture.tree().name_of(target.node) == Some("Recent brushes"))
        .expect("the recent row's collection shows");
    fixture.access(AccessActionKind::Focus, &row).settle();
    fixture.key(Key::ArrowRight, Modifiers::NONE);
    fixture.key(Key::Space, Modifiers::NONE);
    fixture.idle(3);
    assert_eq!(host.borrow().current, Some(HARD), "the keyboard picks Hard Round");
    let _ = host.borrow_mut().state.note_recent(Some(RecentBrush::new(HARD)), |_| true);
    fixture.idle(3);
    assert_eq!(host.borrow().state.recent.first().map(|entry| entry.key), Some(HARD), "the host's note moved it to the front");
    fixture.key(Key::Enter, Modifiers::NONE);
    fixture.idle(3);
    assert_eq!(host.borrow().current, Some(HARD), "Enter takes the entry the keyboard is on");
}

/// A keyboard pick in the recent row, the pointer elsewhere, is a pick of the row too: Escape keeps it.
#[trial]
fn escape_after_a_keyboard_pick_in_the_recent_row_keeps_the_pick() {
    let (mut fixture, host) = reopened_on_soft(true);
    host.borrow_mut().state.recent_row = true;
    host.borrow_mut().state.recent = vec![RecentBrush::new(1), RecentBrush::new(HARD)];
    fixture.idle(3);
    let row = fixture
        .by_role(Role::LIST_BOX)
        .into_iter()
        .chain(fixture.by_role(Role::LIST))
        .find(|target| fixture.tree().name_of(target.node) == Some("Recent brushes"))
        .expect("the recent row's collection shows");
    fixture.access(AccessActionKind::Focus, &row).settle();
    fixture.key(Key::ArrowRight, Modifiers::NONE);
    fixture.key(Key::Space, Modifiers::NONE);
    fixture.idle(3);
    assert_eq!(host.borrow().current, Some(HARD), "the keyboard picks Hard Round from the recent row");
    assert!(!fixture.by_role(Role::DIALOG).is_empty(), "the picker stays open");
    fixture.key(Key::Escape, Modifiers::NONE);
    fixture.idle(3);
    assert_eq!(host.borrow().reverted_preset, None, "Escape sets no preset back after a recent-row pick");
    assert_eq!(host.borrow().current, Some(HARD), "and the pick stays");
}

/// A secondary click below the Brushes panel's last row opens no menu while a preset is selected, in both views.
#[trial]
fn a_secondary_click_below_the_brushes_panels_rows_opens_no_menu() {
    for view in [PresetView::List, PresetView::Grid] {
        let mut state = PresetState::new();
        state.view = view;
        let mut diameter = 12.0;
        let mut fixture = Fixture::new(move |ui| {
            let source = PresetSource::new(true, PresetFns::new(panel_rows));
            let _ = BrushesPanel::new("Brushes", &source, Bind::bound(&mut state), Bind::bound(&mut diameter), 5000.0).selected(HARD).show(ui);
        });
        fixture.room(Vec2::new(480.0, 480.0)).settle();
        assert!(brush_is_outlined(&fixture, "Hard Round"), "{view:?}: a preset is selected");
        let secondary_click = |fixture: &mut Fixture, at: Pos2| {
            fixture.frame(vec![Event::PointerMoved(at)]);
            for pressed in [true, false] {
                fixture.frame(vec![Event::PointerButton { pos: at, button: PointerButton::Secondary, pressed, modifiers: Modifiers::NONE }]);
            }
            fixture.settle();
        };
        let hard = fixture.by_label("Hard Round").expect("the preset shows").rect;
        secondary_click(&mut fixture, Pos2::new(hard.center().x, hard.bottom() + 60.0));
        assert!(fixture.by_role(Role::MENU).is_empty(), "{view:?}: the empty area opens no menu");
        secondary_click(&mut fixture, hard.center());
        assert!(!fixture.by_role(Role::MENU).is_empty(), "{view:?}: the preset opens its menu");
    }
}
