//! The styles panel's click rules: a click applies, Alt-click clears overrides, a double click opens Options, except on
//! the character style None (unless the app makes character style 0 a base style); at a bare caret every attempt to
//! apply a character style warns.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use craft_behavior::Selection;
use craft_text::ui::style_panel::{RedefineUnchanged, TextStyleAction, TextStyleCommand, TextStyleKind, TextStyleRow, TextStylesPanel};
use craft_ui::contract::{Bind, Role, Validity};
use craft_ui::runtime::commands::{self, FireSource};
use craft_ui::runtime::env::Message;
use craft_ui::testing::focus::AccessActionKind;
use craft_ui::testing::{Fixture, pointer, trial};
use egui::{Key, Modifiers};

/// The selection the panel shows, the actions it reported and the warnings it raised.
type PanelState = Rc<RefCell<(Selection<u64>, Vec<TextStyleAction>, usize)>>;

#[trial]
fn a_click_applies_alt_clears_overrides_and_a_double_click_opens_options_except_on_none() {
    let state = Rc::new(RefCell::new((Selection::<u64>::default(), Vec::<TextStyleAction>::new())));
    let shared = state.clone();
    let mut fixture = Fixture::new(move |ui| {
        let rows = [TextStyleRow::new(0, "None"), TextStyleRow::new(1, "Emphasis"), TextStyleRow::new(2, "Strong")];
        let mut guard = shared.borrow_mut();
        let (selection, actions) = &mut *guard;
        let out = TextStylesPanel::new("Character Styles", TextStyleKind::Character, &rows, Bind::bound(selection)).target(true).show(ui);
        actions.extend(out.action);
    });
    fixture.idle(10);
    let taken = |state: &Rc<RefCell<(Selection<u64>, Vec<TextStyleAction>)>>| std::mem::take(&mut state.borrow_mut().1);

    let emphasis = fixture.by_label("Emphasis").expect("the Emphasis row is shown");
    fixture.click(&emphasis).idle(4);
    assert_eq!(taken(&state), vec![TextStyleAction::apply(1, false)], "a click applies the style");

    let strong = fixture.by_label("Strong").expect("the Strong row is shown");
    fixture.hold(Modifiers::ALT);
    fixture.click(&strong).idle(4);
    fixture.hold(Modifiers::NONE);
    assert_eq!(taken(&state), vec![TextStyleAction::apply(2, true)], "an Alt-click applies and clears the overrides");

    fixture.click(&strong).click(&strong).idle(4);
    assert!(taken(&state).contains(&TextStyleAction::Options(2)), "a double click opens Style Options");

    let none = fixture.by_label("None").expect("the None row is shown");
    fixture.click(&none).click(&none).idle(4);
    assert!(!taken(&state).contains(&TextStyleAction::Options(0)), "a double click on None opens nothing");
}

/// How many surfaces are painted behind the row `name`: at least one more than behind a plain row when the row is selected
/// or has the hover look.
fn surfaces(fixture: &mut Fixture, name: &str) -> usize {
    let row = fixture.by_label(name).expect("the row is shown").rect;
    surfaces_on(&fixture.frame_shapes(), row)
}

/// How many of `shapes` are surfaces behind `row`.
fn surfaces_on(shapes: &[egui::Shape], row: egui::Rect) -> usize {
    let on_row = |shape: &egui::Shape| {
        let rect = match shape {
            egui::Shape::Rect(rect) if rect.fill != egui::Color32::TRANSPARENT => rect.rect,
            _ => return false,
        };
        rect.width() > row.width() / 2.0 && row.expand(1.0).contains_rect(rect)
    };
    shapes.iter().filter(|shape| on_row(shape)).count()
}

/// With `one_highlight`, the style in use has a look of its own only while no row is selected; its "+" stays.
#[trial]
fn one_highlight_marks_the_selected_row_and_not_the_style_in_use_beside_it() {
    for one_highlight in [false, true] {
        let state = Rc::new(RefCell::new(Selection::<u64>::default()));
        let shared = state.clone();
        let mut fixture = Fixture::new(move |ui| {
            let rows = [TextStyleRow::new(1, "Emphasis"), TextStyleRow::new(2, "Strong"), TextStyleRow::new(3, "Plain")];
            TextStylesPanel::new("Character Styles", TextStyleKind::Character, &rows, Bind::bound(&mut *shared.borrow_mut()))
                .current(Some(1), true)
                .target(true)
                .one_highlight(one_highlight)
                .show(ui);
        });
        fixture.idle(10);
        let in_use = "Emphasis, overridden";
        assert!(surfaces(&mut fixture, in_use) > surfaces(&mut fixture, "Plain"), "nothing selected: the style in use is marked");

        *state.borrow_mut() = Selection::single(2);
        fixture.idle(10);
        assert!(surfaces(&mut fixture, "Strong") > surfaces(&mut fixture, "Plain"), "the selected row is marked");
        let marked = surfaces(&mut fixture, in_use) > surfaces(&mut fixture, "Plain");
        assert_eq!(marked, !one_highlight, "the style in use beside it, one_highlight {one_highlight}");
    }
}

/// With `one_highlight`, an app that moves the selection off the row clicked last takes the keyboard's row along: the
/// clicked row keeps no mark while the list holds the focus, and the arrows start from the selected row.
#[trial]
fn one_highlight_moves_the_keyboard_row_with_the_selection() {
    let state = Rc::new(RefCell::new(Selection::<u64>::default()));
    let shared = state.clone();
    let mut fixture = Fixture::new(move |ui| {
        let rows = [TextStyleRow::new(1, "Emphasis"), TextStyleRow::new(2, "Strong"), TextStyleRow::new(3, "Plain"), TextStyleRow::new(4, "Quiet")];
        TextStylesPanel::new("Character Styles", TextStyleKind::Character, &rows, Bind::bound(&mut *shared.borrow_mut()))
            .one_highlight(true)
            .show(ui);
    });
    fixture.idle(10);
    let plain = fixture.by_label("Plain").expect("the Plain row is shown");
    fixture.click(&plain).idle(4);
    assert_eq!(state.borrow().items, [3], "a click selects the row");
    // Off the row, so it has no hover look either.
    fixture.frame(vec![pointer::moved(egui::Pos2::new(-50.0, -50.0))]);
    *state.borrow_mut() = Selection::single(1);
    fixture.idle(10);
    assert_eq!(surfaces(&mut fixture, "Plain"), surfaces(&mut fixture, "Quiet"), "the row clicked last has no mark");
    fixture.key(Key::ArrowDown, Modifiers::NONE).idle(4);
    assert_eq!(state.borrow().items, [2], "the arrow starts from the selected row");
}

/// With `one_highlight`, the arrows start from the style in use while no row is selected, also after a second click on
/// the selected row deselects it and after the style in use changes.
#[trial]
fn one_highlight_starts_the_keys_from_the_style_in_use_while_no_row_is_selected() {
    let state = Rc::new(RefCell::new((Selection::<u64>::default(), 1)));
    let shared = state.clone();
    let mut fixture = Fixture::new(move |ui| {
        let rows = [TextStyleRow::new(1, "Emphasis"), TextStyleRow::new(2, "Strong"), TextStyleRow::new(3, "Plain"), TextStyleRow::new(4, "Quiet")];
        let mut guard = shared.borrow_mut();
        let (selection, in_use) = &mut *guard;
        TextStylesPanel::new("Character Styles", TextStyleKind::Character, &rows, Bind::bound(selection))
            .current(Some(*in_use), false)
            .target(true)
            .one_highlight(true)
            .show(ui);
    });
    fixture.idle(10);
    let plain = fixture.by_label("Plain").expect("the Plain row is shown");
    fixture.click(&plain).idle(60);
    assert_eq!(state.borrow().0.items, [3], "a click selects the row");
    fixture.click(&plain).idle(4);
    assert!(state.borrow().0.items.is_empty(), "a second click deselects the row");
    fixture.key(Key::ArrowDown, Modifiers::NONE).idle(4);
    assert_eq!(state.borrow().0.items, [2], "the arrow starts from the style in use");

    state.borrow_mut().0 = Selection::default();
    fixture.idle(10);
    state.borrow_mut().1 = 3;
    fixture.idle(10);
    fixture.key(Key::ArrowDown, Modifiers::NONE).idle(4);
    assert_eq!(state.borrow().0.items, [4], "the arrow starts from the new style in use");
}

/// With `one_highlight`, the frames that take a click never mark the style in use beside the row they select.
#[trial]
fn one_highlight_marks_one_style_in_the_frame_that_takes_a_click() {
    let state = Rc::new(RefCell::new(Selection::<u64>::default()));
    let shared = state.clone();
    let mut fixture = Fixture::new(move |ui| {
        let rows = [TextStyleRow::new(1, "Emphasis"), TextStyleRow::new(2, "Strong"), TextStyleRow::new(3, "Plain")];
        TextStylesPanel::new("Character Styles", TextStyleKind::Character, &rows, Bind::bound(&mut *shared.borrow_mut()))
            .current(Some(1), false)
            .target(true)
            .one_highlight(true)
            .show(ui);
    });
    fixture.idle(10);
    let [in_use, other, clicked] = ["Emphasis", "Strong", "Plain"].map(|name| fixture.by_label(name).expect("the row is shown").rect);
    fixture.frame(vec![pointer::moved(clicked.center())]);
    for event in [pointer::press(clicked.center()), pointer::release(clicked.center())] {
        let shapes = fixture.frame_shapes_with(vec![event]);
        if !state.borrow().items.is_empty() {
            assert_eq!(surfaces_on(&shapes, in_use), surfaces_on(&shapes, other), "the style in use beside the clicked row");
        }
    }
    assert_eq!(state.borrow().items, [3], "a click selects the row");
}

/// With `one_highlight`, a host that takes a click's selection back before the next pass takes the keyboard's row
/// along.
#[trial]
fn one_highlight_follows_a_host_that_takes_a_click_back() {
    let picks = Rc::new(RefCell::new(Vec::<u64>::new()));
    let shared = picks.clone();
    let mut fixture = Fixture::new(move |ui| {
        let rows = [TextStyleRow::new(1, "Emphasis"), TextStyleRow::new(2, "Strong"), TextStyleRow::new(3, "Plain"), TextStyleRow::new(4, "Quiet")];
        // The host keeps the selection on row 1, whatever the panel was asked to select.
        let mut selection = Selection::single(1);
        TextStylesPanel::new("Character Styles", TextStyleKind::Character, &rows, Bind::bound(&mut selection)).one_highlight(true).show(ui);
        if selection.lead != Some(1) {
            shared.borrow_mut().extend(selection.lead);
        }
    });
    fixture.idle(10);
    let plain = fixture.by_label("Plain").expect("the Plain row is shown");
    fixture.click(&plain).idle(4);
    assert!(std::mem::take(&mut *picks.borrow_mut()).contains(&3), "a click selects the row");
    fixture.frame(vec![pointer::moved(egui::Pos2::new(-50.0, -50.0))]);
    fixture.idle(10);
    assert_eq!(surfaces(&mut fixture, "Plain"), surfaces(&mut fixture, "Quiet"), "the row clicked last has no mark");
    fixture.key(Key::ArrowDown, Modifiers::NONE).idle(4);
    assert_eq!(*picks.borrow(), [2], "the arrow starts from the row the host keeps");
}

#[trial]
fn alt_on_new_asks_for_a_name() {
    let state = Rc::new(RefCell::new((Selection::<u64>::default(), Vec::<TextStyleAction>::new())));
    let shared = state.clone();
    let mut fixture = Fixture::new(move |ui| {
        let rows = [TextStyleRow::new(0, "None"), TextStyleRow::new(1, "Emphasis")];
        let mut guard = shared.borrow_mut();
        let (selection, actions) = &mut *guard;
        let out = TextStylesPanel::new("Character Styles", TextStyleKind::Character, &rows, Bind::bound(selection)).target(true).show(ui);
        actions.extend(out.action);
    });
    fixture.idle(10);
    let new = fixture.by_label("Create new style (from the selected type)").expect("the New footer button");
    fixture.click(&new).idle(4);
    assert_eq!(std::mem::take(&mut state.borrow_mut().1), vec![TextStyleAction::new_style(true, false)], "a plain click does not ask");
    fixture.advance(1.0).hold(Modifiers::ALT);
    fixture.click(&new).idle(4);
    fixture.hold(Modifiers::NONE);
    assert_eq!(std::mem::take(&mut state.borrow_mut().1), vec![TextStyleAction::new_style(true, true)], "an Alt-click asks for a name");
}

#[trial]
fn every_attempt_to_apply_a_character_style_at_a_bare_caret_warns_and_applies_nothing() {
    let state = Rc::new(RefCell::new((Selection::<u64>::default(), Vec::<TextStyleAction>::new(), 0usize)));
    let shared = state.clone();
    let mut fixture = Fixture::new(move |ui| {
        let rows = [TextStyleRow::new(0, "None"), TextStyleRow::new(1, "Emphasis")];
        let mut guard = shared.borrow_mut();
        let (selection, actions, warnings) = &mut *guard;
        let out = TextStylesPanel::new("Character Styles", TextStyleKind::Character, &rows, Bind::bound(selection))
            .target(true)
            .text_selected(false)
            .show(ui);
        actions.extend(out.action);
        *warnings += usize::from(out.status.is_some());
    });
    fixture.idle(10);
    let warnings = |state: &PanelState| std::mem::take(&mut state.borrow_mut().2);

    let emphasis = fixture.by_label("Emphasis").expect("the Emphasis row is shown");
    fixture.click(&emphasis).idle(4);
    assert_eq!(warnings(&state), 1, "a click warns");
    fixture.advance(1.0).click(&emphasis).idle(4);
    assert_eq!(warnings(&state), 1, "a click on the row already selected warns again");
    fixture.key(Key::Enter, Modifiers::NONE).idle(4);
    assert_eq!(warnings(&state), 1, "Enter on the row warns");
    assert!(state.borrow().1.is_empty(), "nothing is applied at a bare caret");
}

/// What the item `item` of the menu a right-click on `row` opens reports.
fn menu_ran(fixture: &mut Fixture, state: &Rc<RefCell<(Selection<u64>, Vec<TextStyleAction>)>>, row: &str, item: &str) -> Vec<TextStyleAction> {
    let at = fixture.by_label(row).expect("the row is shown").center();
    fixture.frame(vec![pointer::moved(at)]);
    fixture.frame(vec![pointer::secondary(at, true)]);
    fixture.frame(vec![pointer::secondary(at, false)]);
    fixture.idle(2);
    let rows = fixture.by_role(Role::MENU_ITEM);
    let found = rows.iter().find(|target| fixture.tree().name_of(target.node) == Some(item)).copied();
    fixture.click(&found.unwrap_or_else(|| panic!("the menu has {item:?}"))).idle(4);
    std::mem::take(&mut state.borrow_mut().1)
}

/// A right-click on a row opens its menu: Redefine Style redefines that row's style, not the current one the footer's
/// Redefine takes, Clear Override applies it without the overrides, and on the character style None Redefine Style
/// does nothing.
#[trial]
fn a_rows_menu_redefines_and_clears_the_overrides_of_that_rows_style() {
    let state = Rc::new(RefCell::new((Selection::<u64>::default(), Vec::<TextStyleAction>::new())));
    let shared = state.clone();
    let mut fixture = Fixture::new(move |ui| {
        let rows = [TextStyleRow::new(0, "None"), TextStyleRow::new(1, "Emphasis"), TextStyleRow::new(2, "Strong")];
        let mut guard = shared.borrow_mut();
        let (selection, actions) = &mut *guard;
        let out = TextStylesPanel::new("Character Styles", TextStyleKind::Character, &rows, Bind::bound(selection))
            .current(Some(1), true)
            .target(true)
            .show(ui);
        actions.extend(out.action);
    });
    fixture.idle(10);
    assert_eq!(menu_ran(&mut fixture, &state, "Strong", "Redefine Style"), vec![TextStyleAction::Redefine(2)], "the row's style is redefined");
    assert_eq!(
        menu_ran(&mut fixture, &state, "Strong", "Clear Override"),
        vec![TextStyleAction::apply(2, true)],
        "the row's style applies without overrides"
    );

    let redefine = fixture.by_label("Redefine style by current selection").expect("the footer's Redefine");
    fixture.click(&redefine).idle(4);
    assert_eq!(std::mem::take(&mut state.borrow_mut().1), vec![TextStyleAction::Redefine(1)], "the footer redefines the current style");
    assert_eq!(menu_ran(&mut fixture, &state, "None", "Redefine Style"), vec![], "None is never redefined");
}

/// `redefine_unchanged` greys Redefine on the footer button and in the panel menu while the text has no overrides; with
/// overrides both have it, and a row's own menu always has it.
#[trial]
fn redefine_unchanged_sets_where_text_without_overrides_offers_redefine() {
    for (redefine_unchanged, button, menu) in
        [(RedefineUnchanged::Everywhere, true, true), (RedefineUnchanged::PanelMenu, false, true), (RedefineUnchanged::Nowhere, false, false)]
    {
        for overridden in [false, true] {
            let case = format!("{redefine_unchanged:?}, overridden {overridden}");
            let state = Rc::new(RefCell::new((Selection::<u64>::default(), Vec::<TextStyleAction>::new())));
            let shared = state.clone();
            let mut fixture = Fixture::new(move |ui| {
                let rows = [TextStyleRow::new(0, "None"), TextStyleRow::new(1, "Emphasis"), TextStyleRow::new(2, "Strong")];
                let mut guard = shared.borrow_mut();
                let (selection, actions) = &mut *guard;
                let out = TextStylesPanel::new("Character Styles", TextStyleKind::Character, &rows, Bind::bound(selection))
                    .current(Some(1), overridden)
                    .redefine_unchanged(redefine_unchanged)
                    .target(true)
                    .show(ui);
                actions.extend(out.action);
            });
            fixture.idle(10);
            let redefined = |offered: bool| if offered { vec![TextStyleAction::Redefine(1)] } else { vec![] };
            let footer = fixture.by_label("Redefine style by current selection").expect("the footer's Redefine");
            assert_eq!(fixture.tree().is_disabled_key(footer.node), !(button || overridden), "the footer button is greyed: {case}");
            fixture.click(&footer).idle(4);
            assert_eq!(std::mem::take(&mut state.borrow_mut().1), redefined(button || overridden), "the footer button: {case}");
            let queued = commands::fire(fixture.ctx(), TextStyleCommand::Redefine, FireSource::Menu);
            fixture.idle(4);
            assert_eq!(queued, menu || overridden, "the panel menu's row is enabled: {case}");
            assert_eq!(std::mem::take(&mut state.borrow_mut().1), redefined(menu || overridden), "the panel menu: {case}");
            assert_eq!(menu_ran(&mut fixture, &state, "Strong", "Redefine Style"), vec![TextStyleAction::Redefine(2)], "a row's menu: {case}");
        }
    }
}

/// With `keep_base` nothing in the panel redefines the base style, overridden or not, while its other commands stay and
/// the other styles are redefined as before (storytold/photocraft#31494).
#[trial]
fn a_kept_base_style_is_never_redefined() {
    for (current, overridden) in [(0, false), (0, true), (1, true)] {
        let case = format!("style {current}, overridden {overridden}");
        let state: Actions = Rc::default();
        let shared = state.clone();
        let mut fixture = Fixture::new(move |ui| {
            let rows = [TextStyleRow::new(0, "Base"), TextStyleRow::new(1, "Heading"), TextStyleRow::new(2, "Quote")];
            let mut guard = shared.borrow_mut();
            let (selection, actions) = &mut *guard;
            let out = TextStylesPanel::new("Paragraph Styles", TextStyleKind::Paragraph, &rows, Bind::bound(selection))
                .current(Some(current), overridden)
                .keep_base(true)
                .target(true)
                .show(ui);
            actions.extend(out.action);
        });
        fixture.idle(10);
        let offered = current != 0;
        let footer = fixture.by_label("Redefine style by current selection").expect("the footer's Redefine");
        assert_eq!(fixture.tree().is_disabled_key(footer.node), !offered, "the footer button: {case}");
        assert_eq!(commands::fire(fixture.ctx(), TextStyleCommand::Redefine, FireSource::Menu), offered, "the panel menu: {case}");
        for command in [TextStyleCommand::Options, TextStyleCommand::Duplicate] {
            assert!(commands::fire(fixture.ctx(), command, FireSource::Menu), "{command:?} stays: {case}");
        }
        fixture.idle(4);
        state.borrow_mut().1.clear();
        let base = if overridden && !offered { "Base, overridden" } else { "Base" };
        // The base row last: a click on its greyed item leaves the menu open.
        assert_eq!(menu_ran(&mut fixture, &state, "Quote", "Redefine Style"), vec![TextStyleAction::Redefine(2)], "a row's menu: {case}");
        assert_eq!(menu_ran(&mut fixture, &state, base, "Redefine Style"), vec![], "the base row's menu: {case}");
    }
}

/// The selection the panel shows and the actions it reported.
type Actions = Rc<RefCell<(Selection<u64>, Vec<TextStyleAction>)>>;

/// The tip every editable row describes itself with.
const ROW_TIP: &str = "Click to apply, Alt-click to clear overrides, double-click for Style Options";

/// A Character Styles panel over a style 0 named `zero`, with style 1 current and overridden; `base` turns on
/// [`TextStylesPanel::base_character_style`].
fn character_panel(zero: &'static str, base: bool) -> (Fixture, Actions) {
    let state = Rc::new(RefCell::new((Selection::<u64>::default(), Vec::<TextStyleAction>::new())));
    let shared = state.clone();
    let mut fixture = Fixture::new(move |ui| {
        let rows = [TextStyleRow::new(0, zero), TextStyleRow::new(1, "Emphasis")];
        let mut guard = shared.borrow_mut();
        let (selection, actions) = &mut *guard;
        let out = TextStylesPanel::new("Character Styles", TextStyleKind::Character, &rows, Bind::bound(selection))
            .current(Some(1), true)
            .target(true)
            .base_character_style(base)
            .show(ui);
        actions.extend(out.action);
    });
    fixture.idle(10);
    (fixture, state)
}

/// The description the row named `name` carries.
fn description(fixture: &Fixture, name: &str) -> Option<String> {
    let row = fixture.by_label(name).expect("the row is shown");
    fixture.tree().description_of(row.node).map(str::to_owned)
}

/// By default character style 0 is "No character style": its row says so, and neither its menu, a double click nor the
/// footer opens its options, duplicates it or deletes it.
#[trial]
fn character_style_none_takes_no_options_duplicate_or_delete() {
    let (mut fixture, state) = character_panel("None", false);
    assert_eq!(description(&fixture, "None").as_deref(), Some("No character style"), "the row describes itself as no style");

    let none = fixture.by_label("None").expect("the None row is shown");
    fixture.click(&none).click(&none).idle(4);
    std::mem::take(&mut state.borrow_mut().1);
    let options = fixture.by_label("Style Options…").expect("the footer's Style Options");
    fixture.click(&options).idle(4);
    assert_eq!(std::mem::take(&mut state.borrow_mut().1), vec![], "the footer opens no options for None");
    let duplicate = fixture.by_label("Duplicate style").expect("the footer's Duplicate");
    fixture.click(&duplicate).idle(4);
    assert_eq!(std::mem::take(&mut state.borrow_mut().1), vec![], "the footer does not duplicate None");

    assert_eq!(menu_ran(&mut fixture, &state, "None", "Style Options…"), vec![], "the menu opens no options for None");
}

/// With `base_character_style`, character style 0 is a style like the others: a double click, the footer and its menu
/// open its options, duplicate it and redefine it, and its row carries the editable rows' tip; it is still never deleted.
#[trial]
fn a_base_character_style_takes_options_duplicate_and_redefine_but_not_delete() {
    let (mut fixture, state) = character_panel("Normal", true);
    assert_eq!(description(&fixture, "Normal").as_deref(), Some(ROW_TIP), "the row describes itself as editable");

    let normal = fixture.by_label("Normal").expect("the Normal row is shown");
    fixture.click(&normal).click(&normal).idle(4);
    assert!(std::mem::take(&mut state.borrow_mut().1).contains(&TextStyleAction::Options(0)), "a double click opens Style Options");
    let options = fixture.by_label("Style Options…").expect("the footer's Style Options");
    fixture.click(&options).idle(4);
    assert_eq!(std::mem::take(&mut state.borrow_mut().1), vec![TextStyleAction::Options(0)], "the footer opens its options");
    let duplicate = fixture.by_label("Duplicate style").expect("the footer's Duplicate");
    fixture.click(&duplicate).idle(4);
    assert_eq!(std::mem::take(&mut state.borrow_mut().1), vec![TextStyleAction::Duplicate(0)], "the footer duplicates it");
    let delete = fixture.by_label("Delete style").expect("the footer's Delete");
    fixture.click(&delete).idle(4);
    assert_eq!(std::mem::take(&mut state.borrow_mut().1), vec![], "the footer does not delete it");
    fixture.advance(1.0).click(&normal).idle(4);
    std::mem::take(&mut state.borrow_mut().1);
    fixture.key(Key::Delete, Modifiers::NONE).idle(4);
    assert_eq!(std::mem::take(&mut state.borrow_mut().1), vec![], "the Delete key does not delete it");

    assert_eq!(menu_ran(&mut fixture, &state, "Normal", "Style Options…"), vec![TextStyleAction::Options(0)], "the menu opens its options");
    assert_eq!(menu_ran(&mut fixture, &state, "Normal", "Duplicate Style"), vec![TextStyleAction::Duplicate(0)], "the menu duplicates it");
    assert_eq!(menu_ran(&mut fixture, &state, "Normal", "Redefine Style"), vec![TextStyleAction::Redefine(0)], "the menu redefines it");
    assert_eq!(menu_ran(&mut fixture, &state, "Normal", "Delete Style"), vec![], "the menu does not delete it");
}

/// With `duplicate_none`, the footer, the row's menu and a drag onto New duplicate character style 0, which still takes
/// no Style Options, Delete or Redefine and keeps its description.
#[trial]
fn duplicate_none_enables_only_duplicate_for_character_style_none() {
    let state: Actions = Rc::new(RefCell::new((Selection::<u64>::default(), Vec::new())));
    let shared = state.clone();
    let mut fixture = Fixture::new(move |ui| {
        let rows = [TextStyleRow::new(0, "None"), TextStyleRow::new(1, "Emphasis")];
        let mut guard = shared.borrow_mut();
        let (selection, actions) = &mut *guard;
        let out = TextStylesPanel::new("Character Styles", TextStyleKind::Character, &rows, Bind::bound(selection))
            .current(Some(0), true)
            .target(true)
            .duplicate_none(true)
            .highlighting(true)
            .show(ui);
        actions.extend(out.action);
    });
    fixture.idle(10);
    assert_eq!(description(&fixture, "None, overridden").as_deref(), Some("No character style"));

    let mut press = |label: &str| {
        let button = fixture.by_label(label).expect("the footer button");
        fixture.click(&button).idle(4);
        std::mem::take(&mut state.borrow_mut().1)
    };
    assert_eq!(press("Duplicate style"), vec![TextStyleAction::Duplicate(0)]);
    for label in ["Style Options…", "Delete style", "Redefine style by current selection"] {
        assert_eq!(press(label), vec![], "{label}");
    }
    assert_eq!(menu_ran(&mut fixture, &state, "None, overridden", "Duplicate Style"), vec![TextStyleAction::Duplicate(0)]);
    for item in ["Style Options…", "Delete Style", "Redefine Style"] {
        assert_eq!(menu_ran(&mut fixture, &state, "None, overridden", item), vec![], "{item}");
    }

    // A disabled item leaves its menu open, over the row the drag starts on.
    fixture.key(Key::Escape, Modifiers::NONE).settle();
    let none = fixture.by_label("None, overridden").expect("the None row is shown");
    let new = fixture.by_label("Create new style (from the selected type)").expect("the New footer button");
    fixture.advance(1.0).drag(&none, new.center() - none.center()).idle(4);
    let taken = std::mem::take(&mut state.borrow_mut().1);
    assert!(taken.contains(&TextStyleAction::Duplicate(0)), "a drag onto New duplicates it: {taken:?}");
}

/// A Character Styles panel with [`TextStylesPanel::layer_clicks`] and without the Alt-click tip: None, Emphasis (in use,
/// overridden) and Strong. `alt_keeps` turns [`TextStylesPanel::alt_click_keeps`] on.
fn layer_panel(alt_keeps: bool) -> (Fixture, Actions) {
    let state = Rc::new(RefCell::new((Selection::<u64>::default(), Vec::<TextStyleAction>::new())));
    let shared = state.clone();
    let mut fixture = Fixture::new(move |ui| {
        let rows = [TextStyleRow::new(0, "None"), TextStyleRow::new(1, "Emphasis"), TextStyleRow::new(2, "Strong")];
        let mut guard = shared.borrow_mut();
        let (selection, actions) = &mut *guard;
        let out = TextStylesPanel::new("Character Styles", TextStyleKind::Character, &rows, Bind::bound(selection))
            .current(Some(1), true)
            .target(true)
            .layer_clicks(true)
            .alt_click_keeps(alt_keeps)
            .alt_click_tip(false)
            .show(ui);
        actions.extend(out.action);
    });
    fixture.idle(10);
    (fixture, state)
}

/// With `layer_clicks`, Shift-click applies as a click does and Alt-click neither applies nor selects, whether the row
/// is selected already or not, and also when the click goes down and up in one frame. Other clicks and the keys act as
/// without it.
#[trial]
fn layer_clicks_apply_with_shift_and_ignore_alt() {
    let button = |pos, pressed, modifiers| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers };
    let (mut fixture, state) = layer_panel(false);
    let mut click = |row: &str, held: u64, mods: Modifiers, one_frame: bool| {
        state.borrow_mut().0 = Selection::single(held);
        let target = fixture.by_label(row).expect("the row is shown");
        fixture.advance(1.0).hold(mods);
        if one_frame {
            let at = target.center();
            fixture.frame(vec![pointer::moved(at)]);
            fixture.frame(vec![button(at, true, mods), button(at, false, mods)]);
        } else {
            fixture.click(&target);
        }
        fixture.idle(4).hold(Modifiers::NONE);
        fixture.idle(2);
        let mut state = state.borrow_mut();
        (state.0.items.clone(), std::mem::take(&mut state.1))
    };
    for one_frame in [false, true] {
        assert_eq!(
            click("Strong", 1, Modifiers::SHIFT, one_frame),
            (vec![2], vec![TextStyleAction::apply(2, false)]),
            "Shift, one frame {one_frame}"
        );
        assert_eq!(click("Strong", 1, Modifiers::ALT, one_frame), (vec![1], vec![]), "Alt, one frame {one_frame}");
        assert_eq!(click("Emphasis, overridden", 1, Modifiers::ALT, one_frame), (vec![1], vec![]), "Alt on the selected row, one frame {one_frame}");
        assert_eq!(click("None", 1, Modifiers::ALT, one_frame), (vec![1], vec![]), "Alt on None, one frame {one_frame}");
    }
    assert_eq!(click("Strong", 1, Modifiers::NONE, false), (vec![2], vec![TextStyleAction::apply(2, false)]), "a click applies");
    assert_eq!(click("Strong", 1, Modifiers::SHIFT | Modifiers::ALT, false).1, vec![], "Shift and Alt together apply nothing, as before");

    // Alt goes down after the button came up, in the same frame: still a Shift-click.
    let strong = fixture.by_label("Strong").expect("the row is shown");
    let at = strong.center();
    fixture.advance(1.0).frame(vec![pointer::moved(at)]);
    fixture.frame(vec![button(at, true, Modifiers::SHIFT)]);
    fixture.hold(Modifiers::SHIFT | Modifiers::ALT).frame(vec![button(at, false, Modifiers::SHIFT)]);
    fixture.idle(4).hold(Modifiers::NONE);
    assert_eq!(std::mem::take(&mut state.borrow_mut().1), vec![TextStyleAction::apply(2, false)], "the overrides stay");

    // A window that just took the focus hears of the held key only after the click, whose events name none. The key goes
    // in as its own event, since the fixture would add a key it holds to the click.
    for (held, ran) in [(Modifiers::ALT, vec![]), (Modifiers::SHIFT, vec![TextStyleAction::apply(2, false)])] {
        state.borrow_mut().0 = Selection::single(1);
        fixture.advance(1.0).frame(vec![pointer::moved(at)]);
        fixture.frame(vec![button(at, true, Modifiers::NONE)]);
        fixture.frame(vec![button(at, false, Modifiers::NONE), egui::Event::ModifiersChanged(held)]);
        fixture.idle(4).frame(vec![egui::Event::ModifiersChanged(Modifiers::NONE)]);
        let selected = if ran.is_empty() { 1 } else { 2 };
        assert_eq!(std::mem::take(&mut state.borrow_mut().1), ran, "{held:?} held");
        assert_eq!(state.borrow().0.items, [selected], "{held:?} held");
    }

    // The Alt double click selects the row whose options it opens.
    state.borrow_mut().0 = Selection::single(1);
    fixture.advance(1.0).hold(Modifiers::ALT);
    fixture.click(&strong).click(&strong).idle(4);
    fixture.hold(Modifiers::NONE).idle(2);
    assert_eq!(std::mem::take(&mut state.borrow_mut().1), vec![TextStyleAction::Options(2)]);
    assert_eq!(state.borrow().0.items, [2]);

    fixture.advance(1.0).click(&strong).idle(4);
    std::mem::take(&mut state.borrow_mut().1);
    fixture.hold(Modifiers::ALT).key(Key::Enter, Modifiers::ALT).idle(4);
    fixture.hold(Modifiers::NONE).idle(2);
    assert_eq!(std::mem::take(&mut state.borrow_mut().1), vec![TextStyleAction::apply(2, true)], "Alt+Enter acts as without the switch");

    // AccessKit's click is no pointer click: with Alt held it selects and applies, as without the switch.
    state.borrow_mut().0 = Selection::single(1);
    fixture.advance(1.0).hold(Modifiers::ALT);
    fixture.access(AccessActionKind::Click, &strong).idle(4);
    fixture.hold(Modifiers::NONE).idle(2);
    assert_eq!(std::mem::take(&mut state.borrow_mut().1), vec![TextStyleAction::apply(2, true)], "AccessKit's Alt click");
    assert_eq!(state.borrow().0.items, [2]);
}

/// With `alt_click_keeps` as well, an Alt-click selects and applies as a click does and keeps the overrides, also when the
/// window hears of the held key only after the click.
#[trial]
fn an_alt_click_that_keeps_the_overrides_acts_as_a_click() {
    let button = |pos, pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
    let (mut fixture, state) = layer_panel(true);
    let strong = fixture.by_label("Strong").expect("the row is shown");
    for late in [false, true] {
        state.borrow_mut().0 = Selection::single(1);
        fixture.advance(1.0);
        if late {
            fixture.frame(vec![pointer::moved(strong.center())]);
            fixture.frame(vec![button(strong.center(), true)]);
            fixture.frame(vec![button(strong.center(), false), egui::Event::ModifiersChanged(Modifiers::ALT)]);
            fixture.idle(4).frame(vec![egui::Event::ModifiersChanged(Modifiers::NONE)]);
        } else {
            fixture.hold(Modifiers::ALT).click(&strong).idle(4);
            fixture.hold(Modifiers::NONE).idle(2);
        }
        assert_eq!(std::mem::take(&mut state.borrow_mut().1), vec![TextStyleAction::apply(2, false)], "the key comes late: {late}");
        assert_eq!(state.borrow().0.items, [2], "the key comes late: {late}");
    }

    // The first click of an Alt double click is such a click; the second opens Style Options.
    fixture.advance(1.0).hold(Modifiers::ALT);
    fixture.click(&strong).click(&strong).idle(4);
    fixture.hold(Modifiers::NONE).idle(2);
    assert_eq!(state.borrow().1, [TextStyleAction::apply(2, false), TextStyleAction::Options(2)]);
}

/// AccessKit's click on a row is no pointer click, also when the release of a click on no row shares its pass: it acts by
/// the keys held, so with Alt held it applies and clears the overrides, as without `alt_click_keeps`, and with Alt up it
/// applies and keeps them; it does not take the release's Alt-click for its own.
#[trial]
fn an_access_click_does_not_take_the_alt_release_of_a_click_elsewhere() {
    let button = |pos, pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::ALT };
    for alt_keeps in [true, false] {
        for (held, clears) in [(Modifiers::ALT, true), (Modifiers::NONE, false)] {
            let (mut fixture, state) = layer_panel(alt_keeps);
            let strong = fixture.by_label("Strong").expect("the row is shown");
            let beside = strong.center() + egui::vec2(0.0, strong.rect.height() * 1.5);
            state.borrow_mut().0 = Selection::single(1);
            fixture.advance(1.0).hold(held);
            fixture.frame(vec![pointer::moved(beside)]);
            fixture.frame(vec![button(beside, true)]);
            fixture.frame(vec![craft_ui::testing::focus::access_request_on(AccessActionKind::Click, &strong), button(beside, false)]);
            fixture.idle(4).hold(Modifiers::NONE);
            fixture.idle(2);
            assert_eq!(
                std::mem::take(&mut state.borrow_mut().1),
                vec![TextStyleAction::apply(2, clears)],
                "alt_click_keeps {alt_keeps}, held {held:?}"
            );
            assert_eq!(state.borrow().0.items, [2], "the row it applies is selected: alt_click_keeps {alt_keeps}, held {held:?}");
        }
    }
}

/// A click that comes up a little off the row it went down on, within the click slop, is the click of that row: an
/// Alt-click does nothing without `alt_click_keeps` and keeps the overrides with it, and a Shift-click applies.
#[trial]
fn a_click_released_just_off_its_row_is_still_a_click_of_that_row() {
    let button = |pos, pressed, modifiers| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers };
    for (alt_keeps, mods, ran) in [
        (false, Modifiers::ALT, vec![]),
        (true, Modifiers::ALT, vec![TextStyleAction::apply(2, false)]),
        (false, Modifiers::SHIFT, vec![TextStyleAction::apply(2, false)]),
        (true, Modifiers::SHIFT, vec![TextStyleAction::apply(2, false)]),
    ] {
        let (mut fixture, state) = layer_panel(alt_keeps);
        let strong = fixture.by_label("Strong").expect("the row is shown");
        let (x, edge) = (strong.center().x, strong.rect.max.y);
        let (down, up) = (egui::pos2(x, edge - 1.0), egui::pos2(x, edge + 1.0));
        state.borrow_mut().0 = Selection::single(1);
        fixture.advance(1.0).hold(mods);
        fixture.frame(vec![pointer::moved(down)]);
        fixture.frame(vec![button(down, true, mods)]);
        fixture.frame(vec![pointer::moved(up), button(up, false, mods)]);
        fixture.idle(4).hold(Modifiers::NONE);
        fixture.idle(2);
        assert_eq!(std::mem::take(&mut state.borrow_mut().1), ran, "alt_click_keeps {alt_keeps}, {mods:?}");
    }
}

/// A press of the secondary button while the primary one is held does not end the click of the row the primary one went
/// down on: its Alt-click is still a click, which does nothing without `alt_click_keeps` and keeps the overrides with it.
#[trial]
fn a_secondary_press_during_a_click_leaves_it_a_click_of_its_row() {
    let button = |pos, button, pressed| egui::Event::PointerButton { pos, button, pressed, modifiers: Modifiers::ALT };
    for (alt_keeps, ran) in [(false, vec![]), (true, vec![TextStyleAction::apply(2, false)])] {
        let (mut fixture, state) = layer_panel(alt_keeps);
        let strong = fixture.by_label("Strong").expect("the row is shown");
        let at = strong.center();
        state.borrow_mut().0 = Selection::single(1);
        fixture.advance(1.0).hold(Modifiers::ALT);
        fixture.frame(vec![pointer::moved(at)]);
        fixture.frame(vec![button(at, egui::PointerButton::Primary, true)]);
        fixture.frame(vec![button(at, egui::PointerButton::Secondary, true)]);
        fixture.frame(vec![button(at, egui::PointerButton::Primary, false)]);
        fixture.idle(4).hold(Modifiers::NONE);
        fixture.idle(2);
        let applied = std::mem::take(&mut state.borrow_mut().1);
        assert_eq!(applied, ran, "alt_click_keeps {alt_keeps}");
    }
}

/// Without `alt_click_tip` a row's description leaves Alt-click out; the default keeps it ([`ROW_TIP`]).
#[trial]
fn a_row_does_not_describe_an_alt_click_the_app_turned_off() {
    let (fixture, _state) = layer_panel(false);
    let tip = description(&fixture, "Strong").expect("the row has a description");
    assert!(!tip.contains("Alt") && tip.contains("Style Options"), "{tip}");
    let (fixture, _state) = character_panel("None", false);
    assert_eq!(description(&fixture, "Emphasis, overridden").as_deref(), Some(ROW_TIP));
}

/// A right-click that moves before its release asks for no row's menu; it must not bring back the menu of the row
/// right-clicked before, whose items would act on that style (photocraft#23505).
#[trial]
fn a_moved_right_click_never_opens_the_previous_rows_menu() {
    let state = Rc::new(RefCell::new((Selection::<u64>::default(), Vec::<TextStyleAction>::new())));
    let shared = state.clone();
    let mut fixture = Fixture::new(move |ui| {
        let rows = [TextStyleRow::new(0, "None"), TextStyleRow::new(1, "Emphasis"), TextStyleRow::new(2, "Strong")];
        let mut guard = shared.borrow_mut();
        let (selection, actions) = &mut *guard;
        let out = TextStylesPanel::new("Character Styles", TextStyleKind::Character, &rows, Bind::bound(selection)).target(true).show(ui);
        actions.extend(out.action);
    });
    fixture.idle(10);
    let options = |fixture: &Fixture| {
        let rows = fixture.by_role(Role::MENU_ITEM);
        rows.into_iter().find(|target| fixture.tree().name_of(target.node) == Some("Style Options…"))
    };
    let emphasis = fixture.by_label("Emphasis").expect("the Emphasis row is shown").center();
    fixture.frame(vec![pointer::moved(emphasis)]);
    fixture.frame(vec![pointer::secondary(emphasis, true)]);
    fixture.frame(vec![pointer::secondary(emphasis, false)]);
    fixture.idle(2);
    assert!(options(&fixture).is_some(), "the menu of Emphasis opened");
    fixture.key(Key::Escape, Modifiers::NONE).settle();
    assert!(options(&fixture).is_none(), "Escape closed it");
    state.borrow_mut().1.clear();

    let strong = fixture.by_label("Strong").expect("the Strong row is shown").center();
    let moved = strong + egui::Vec2::new(12.0, 0.0);
    fixture.frame(vec![pointer::moved(strong)]);
    fixture.frame(vec![pointer::secondary(strong, true)]);
    fixture.frame(vec![pointer::moved(moved)]);
    fixture.frame(vec![pointer::secondary(moved, false)]);
    fixture.idle(3);
    // Whatever menu the release opened, its Style Options… must not reach the style right-clicked before.
    if let Some(item) = options(&fixture) {
        fixture.click(&item).idle(4);
    }
    assert!(!state.borrow().1.contains(&TextStyleAction::Options(1)), "the style right-clicked before gets no action");
}

/// A Character Styles panel with [`TextStylesPanel::pick_several`]: None, Emphasis (in use, overridden), Strong and Code.
fn picking_panel() -> (Fixture, Actions) {
    let state = Rc::new(RefCell::new((Selection::<u64>::default(), Vec::<TextStyleAction>::new())));
    let shared = state.clone();
    let mut fixture = Fixture::new(move |ui| {
        let rows = [TextStyleRow::new(0, "None"), TextStyleRow::new(1, "Emphasis"), TextStyleRow::new(2, "Strong"), TextStyleRow::new(3, "Code")];
        let mut guard = shared.borrow_mut();
        let (selection, actions) = &mut *guard;
        let out = TextStylesPanel::new("Character Styles", TextStyleKind::Character, &rows, Bind::bound(selection))
            .current(Some(1), true)
            .target(true)
            .pick_several(true)
            .show(ui);
        actions.extend(out.action);
    });
    fixture.idle(10);
    (fixture, state)
}

/// Clicks the row named `row` with `mods` held, apart from earlier clicks, and returns the actions it reported.
fn click_row(fixture: &mut Fixture, state: &Actions, row: &str, mods: Modifiers) -> Vec<TextStyleAction> {
    let at = fixture.by_label(row).expect("the row is shown");
    fixture.advance(1.0).hold(mods);
    fixture.click(&at).idle(4);
    fixture.hold(Modifiers::NONE);
    std::mem::take(&mut state.borrow_mut().1)
}

/// The selected styles, in ascending order.
fn picked(state: &Actions) -> Vec<u64> {
    let mut ids = state.borrow().0.items.clone();
    ids.sort_unstable();
    ids
}

/// With `pick_several`, a Cmd-click adds and removes rows and applies nothing, Shift selects no range, and a plain
/// click goes back to one row and applies it.
#[trial]
fn picking_several_toggles_rows_without_applying_and_selects_no_range() {
    let (mut fixture, state) = picking_panel();
    assert_eq!(click_row(&mut fixture, &state, "Code", Modifiers::COMMAND), vec![], "a Cmd-click applies nothing");
    assert_eq!(picked(&state), [1, 3], "with nothing picked, the style in use counts as picked");
    click_row(&mut fixture, &state, "Strong", Modifiers::COMMAND);
    assert_eq!(picked(&state), [1, 2, 3]);
    click_row(&mut fixture, &state, "Code", Modifiers::COMMAND);
    assert_eq!(picked(&state), [1, 2], "a Cmd-click on a selected row takes it out");
    fixture.advance(1.0).key(Key::Enter, Modifiers::NONE).idle(4);
    assert_eq!(std::mem::take(&mut state.borrow_mut().1), vec![], "Enter applies no style while several are selected");

    assert_eq!(click_row(&mut fixture, &state, "Strong", Modifiers::NONE), vec![TextStyleAction::apply(2, false)]);
    assert_eq!(picked(&state), [2], "a plain click on one of several leaves that one");
    click_row(&mut fixture, &state, "Strong", Modifiers::COMMAND);
    assert_eq!(picked(&state), [2], "a Cmd-click on the only selected row keeps it");

    for mods in [Modifiers::SHIFT, Modifiers::COMMAND | Modifiers::SHIFT] {
        click_row(&mut fixture, &state, "Strong", Modifiers::NONE);
        state.borrow_mut().0 = Selection::single(1);
        click_row(&mut fixture, &state, "Code", mods);
        assert_eq!(picked(&state), [3], "no range from one row: {mods:?}");
        state.borrow_mut().0 = Selection::new(vec![1, 2], Some(1), Some(1));
        click_row(&mut fixture, &state, "Code", mods);
        assert_eq!(picked(&state), [3], "no range from several rows: {mods:?}");
    }
}

/// A Cmd-click toggles its row and applies nothing however its keys and its button fall into frames: all in one frame, as
/// a quick click on a slow machine does, and with the key let go before the button.
#[trial]
fn a_quick_cmd_click_toggles_and_applies_nothing() {
    let button = |pos, pressed, modifiers| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers };
    for one_frame in [true, false] {
        let (mut fixture, state) = picking_panel();
        click_row(&mut fixture, &state, "Strong", Modifiers::NONE);
        let mut quick = |row: &str| {
            let at = fixture.by_label(row).expect("the row is shown").center();
            fixture.advance(1.0).frame(vec![pointer::moved(at)]);
            if one_frame {
                fixture.frame(vec![button(at, true, Modifiers::COMMAND), button(at, false, Modifiers::COMMAND)]);
            } else {
                fixture.hold(Modifiers::COMMAND);
                fixture.frame(vec![button(at, true, Modifiers::COMMAND)]);
                fixture.hold(Modifiers::NONE);
                fixture.idle(1);
                fixture.frame(vec![button(at, false, Modifiers::NONE)]);
            }
            fixture.idle(4);
            (picked(&state), std::mem::take(&mut state.borrow_mut().1))
        };
        assert_eq!(quick("Code"), (vec![2, 3], vec![]), "one frame {one_frame}");
        assert_eq!(quick("Strong"), (vec![3], vec![]), "one frame {one_frame}");
        assert_eq!(quick("Code"), (vec![3], vec![]), "the only row stays, one frame {one_frame}");
        fixture.key(Key::Enter, Modifiers::NONE).idle(4);
        assert_eq!(std::mem::take(&mut state.borrow_mut().1), vec![TextStyleAction::apply(3, false)], "Enter still applies the row");
    }
}

/// The list shows nothing of a kept selection, so Cmd-click there selects no second row that Delete would take along.
#[trial]
fn a_kept_selection_picks_one_row() {
    let actions = Rc::new(RefCell::new(Vec::<TextStyleAction>::new()));
    let shared = actions.clone();
    let mut fixture = Fixture::new(move |ui| {
        let rows = [TextStyleRow::new(0, "None"), TextStyleRow::new(1, "Emphasis"), TextStyleRow::new(2, "Strong")];
        let out = TextStylesPanel::new("Character Styles", TextStyleKind::Character, &rows, Bind::kept())
            .current(Some(1), false)
            .target(true)
            .pick_several(true)
            .show(ui);
        shared.borrow_mut().extend(out.action);
    });
    fixture.idle(10);
    let row = fixture.by_label("Strong").expect("the row is shown");
    fixture.advance(1.0).hold(Modifiers::COMMAND);
    fixture.click(&row).idle(4);
    fixture.hold(Modifiers::NONE).idle(2);
    let delete = fixture.by_label("Delete style").expect("the footer button is shown");
    fixture.advance(1.0).click(&delete).idle(4);
    let ran = std::mem::take(&mut *actions.borrow_mut());
    assert!(matches!(ran[..], [TextStyleAction::Delete(_)]), "{ran:?}");
}

/// The keyboard picks several rows too: Cmd+arrow moves without picking, Ctrl+Space adds the row. On macOS those are two
/// keys, so Command is up before Control+Space. The list takes the toggle only while Control or Command is held, so Control
/// goes down a frame before Space, as on a keyboard.
#[trial]
fn picking_several_works_from_the_keyboard() {
    use craft_host::target::Os;
    for os in [Os::Mac, Os::Windows, Os::Linux] {
        let (mut fixture, state) = picking_panel();
        fixture.os(os).idle(2);
        click_row(&mut fixture, &state, "Strong", Modifiers::NONE);
        assert_eq!(picked(&state), [2], "{os:?}");
        fixture.key(Key::ArrowDown, Modifiers::COMMAND).idle(2);
        assert_eq!(picked(&state), [2], "the arrow picked nothing, {os:?}");
        let (space, control) = craft_behavior::keys::COLLECTION_TOGGLE_CHORD.to_egui_input(craft_keymap::egui::platform(fixture.ctx()));
        fixture.hold(control).idle(1).key(space, control).hold(Modifiers::NONE).idle(2);
        assert_eq!(picked(&state), [2, 3], "{os:?}");
        assert_eq!(std::mem::take(&mut state.borrow_mut().1), vec![], "and applied nothing, {os:?}");
        fixture.key(Key::Delete, Modifiers::NONE).idle(4);
        assert_eq!(std::mem::take(&mut state.borrow_mut().1), vec![TextStyleAction::DeleteHighlighted], "{os:?}");
    }
}

/// While several rows are selected, Delete is the only footer button and row menu entry on a style that is enabled.
#[trial]
fn several_picked_rows_leave_only_delete() {
    const FOOTER: [&str; 5] =
        ["Clear Override", "Redefine style by current selection", "Create new style (from the selected type)", "Duplicate style", "Style Options…"];
    let (mut fixture, state) = picking_panel();
    let ran = |fixture: &mut Fixture, state: &Actions, name: &str| {
        let button = fixture.by_label(name).expect("the footer button is shown");
        fixture.advance(1.0).click(&button).idle(4);
        std::mem::take(&mut state.borrow_mut().1)
    };
    for several in [false, true] {
        let rows = if several { vec![1, 2] } else { vec![1] };
        state.borrow_mut().0 = Selection::new(rows, Some(1), Some(1));
        fixture.idle(4);
        for name in FOOTER {
            assert_eq!(ran(&mut fixture, &state, name).is_empty(), several, "{name}, several {several}");
        }
    }
    assert_eq!(ran(&mut fixture, &state, "Delete style"), vec![TextStyleAction::DeleteHighlighted]);
    for item in ["Style Options…", "Duplicate Style", "Redefine Style", "Clear Override"] {
        assert_eq!(menu_ran(&mut fixture, &state, "Strong", item), vec![], "{item}");
        fixture.key(Key::Escape, Modifiers::NONE).settle();
        state.borrow_mut().0 = Selection::new(vec![1, 2], Some(1), Some(1));
        fixture.idle(4);
    }
    assert_eq!(menu_ran(&mut fixture, &state, "Strong", "Delete Style"), vec![TextStyleAction::DeleteHighlighted]);
}

/// Delete and Enter act on the styles still selected after a Cmd-click took one out, not on the row the click left the
/// list's keyboard lead on.
#[trial]
fn delete_and_enter_act_on_what_a_cmd_click_left_selected() {
    let (mut fixture, state) = picking_panel();
    click_row(&mut fixture, &state, "Emphasis, overridden", Modifiers::NONE);
    click_row(&mut fixture, &state, "Strong", Modifiers::COMMAND);
    click_row(&mut fixture, &state, "Code", Modifiers::COMMAND);
    assert_eq!(picked(&state), [1, 2, 3]);
    click_row(&mut fixture, &state, "Code", Modifiers::COMMAND);
    assert_eq!(picked(&state), [1, 2], "the click took Code out");
    fixture.advance(1.0).key(Key::Delete, Modifiers::NONE).idle(4);
    assert_eq!(std::mem::take(&mut state.borrow_mut().1), vec![TextStyleAction::DeleteHighlighted], "Delete takes the selected styles");

    click_row(&mut fixture, &state, "Strong", Modifiers::COMMAND);
    assert_eq!(picked(&state), [1], "the click took Strong out");
    fixture.advance(1.0).key(Key::Delete, Modifiers::NONE).idle(4);
    assert_eq!(std::mem::take(&mut state.borrow_mut().1), vec![TextStyleAction::Delete(1)], "Delete takes the style still selected");
    fixture.advance(1.0).key(Key::Enter, Modifiers::NONE).idle(4);
    assert_eq!(std::mem::take(&mut state.borrow_mut().1), vec![TextStyleAction::apply(1, false)], "Enter applies the style still selected");
}

/// With several styles selected, a Shift-click on one of them whose press, release and key-up share one frame leaves that
/// style selected, and a Shift+right-click on one of them keeps the selection for its menu.
#[trial]
fn shift_gestures_on_one_of_several_selected_styles_keep_the_selection_they_act_on() {
    let button = |pos, pressed, modifiers| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers };
    let (mut fixture, state) = picking_panel();
    state.borrow_mut().0 = Selection::new(vec![1, 2, 3], Some(1), Some(1));
    fixture.idle(4);
    let at = fixture.by_label("Strong").expect("the row is shown").center();
    fixture.advance(1.0).frame(vec![pointer::moved(at)]);
    fixture.frame(vec![button(at, true, Modifiers::SHIFT), button(at, false, Modifiers::SHIFT)]);
    fixture.idle(4);
    assert_eq!(picked(&state), [2], "a quick Shift-click leaves the row selected");
    assert_eq!(std::mem::take(&mut state.borrow_mut().1), vec![], "and applies nothing");

    state.borrow_mut().0 = Selection::new(vec![1, 2, 3], Some(1), Some(1));
    fixture.idle(4);
    fixture.advance(1.0).hold(Modifiers::SHIFT);
    fixture.frame(vec![pointer::moved(at)]);
    fixture.frame(vec![pointer::secondary(at, true)]);
    fixture.hold(Modifiers::NONE);
    fixture.frame(vec![pointer::secondary(at, false)]);
    fixture.idle(2);
    assert_eq!(picked(&state), [1, 2, 3], "a Shift+right-click on a selected row keeps the selection");
    let rows = fixture.by_role(Role::MENU_ITEM);
    let delete =
        rows.iter().find(|target| fixture.tree().name_of(target.node) == Some("Delete Style")).copied().expect("the row menu has Delete Style");
    fixture.click(&delete).idle(4);
    assert_eq!(std::mem::take(&mut state.borrow_mut().1), vec![TextStyleAction::DeleteHighlighted], "the row menu deletes all of them");
}

/// A right-click that holds Cmd on a style that is not selected picks that style for its menu, as a right-click does in a
/// single selection: the menu's Delete takes that style alone, not that style and the ones selected before.
#[trial]
fn a_cmd_right_click_on_an_unselected_style_picks_it_alone_for_its_menu() {
    let (mut fixture, state) = picking_panel();
    click_row(&mut fixture, &state, "Strong", Modifiers::NONE);
    assert_eq!(picked(&state), [2]);
    let at = fixture.by_label("Code").expect("the row is shown").center();
    fixture.advance(1.0).hold(Modifiers::COMMAND);
    fixture.frame(vec![pointer::moved(at)]);
    fixture.frame(vec![pointer::secondary(at, true)]);
    fixture.frame(vec![pointer::secondary(at, false)]);
    fixture.hold(Modifiers::NONE);
    fixture.idle(2);
    assert_eq!(picked(&state), [3], "the right-click picked the row alone");
    let rows = fixture.by_role(Role::MENU_ITEM);
    let delete =
        rows.iter().find(|target| fixture.tree().name_of(target.node) == Some("Delete Style")).copied().expect("the row menu has Delete Style");
    fixture.click(&delete).idle(4);
    assert_eq!(std::mem::take(&mut state.borrow_mut().1), vec![TextStyleAction::Delete(3)], "the row menu deletes that style alone");
}

/// A check on the bound selection that refuses a pick leaves the selection as it was: the list wrote the pick without the
/// check, so the panel puts the held rows back and Delete still acts on them.
#[trial]
fn a_check_that_refuses_a_picked_batch_keeps_the_selection() {
    let state = Rc::new(RefCell::new((Selection::<u64>::default(), Vec::<TextStyleAction>::new())));
    let shared = state.clone();
    let mut fixture = Fixture::new(move |ui| {
        let rows = [TextStyleRow::new(0, "None"), TextStyleRow::new(1, "Emphasis"), TextStyleRow::new(2, "Strong"), TextStyleRow::new(3, "Code")];
        let mut guard = shared.borrow_mut();
        let (selection, actions) = &mut *guard;
        let check = |held: &Selection<u64>| {
            if held.items.contains(&2) && held.items.contains(&3) {
                Validity::Refuse(Message::new("Strong and Code cannot be deleted together".to_owned()))
            } else {
                Validity::Ok
            }
        };
        let out = TextStylesPanel::new("Character Styles", TextStyleKind::Character, &rows, Bind::bound(selection).check(check))
            .current(Some(1), true)
            .target(true)
            .pick_several(true)
            .show(ui);
        actions.extend(out.action);
    });
    fixture.idle(10);
    click_row(&mut fixture, &state, "Strong", Modifiers::NONE);
    click_row(&mut fixture, &state, "Code", Modifiers::COMMAND);
    assert_eq!(picked(&state), [2], "the refused batch is not selected");
    fixture.advance(1.0).key(Key::Delete, Modifiers::NONE).idle(4);
    assert_eq!(std::mem::take(&mut state.borrow_mut().1), vec![TextStyleAction::Delete(2)], "Delete acts on the style still selected");
}

/// What the renamable panel holds: the styles, the selection, and the actions and names it reported.
#[derive(Default)]
struct Renaming {
    rows: Vec<TextStyleRow>,
    selection: Selection<u64>,
    actions: Vec<TextStyleAction>,
    names: Vec<(u64, String)>,
    renamable: bool,
}

/// A panel over None, Emphasis (current and overridden) and Strong whose app applies the names it reports.
fn renaming_panel(renamable: bool) -> (Fixture, Rc<RefCell<Renaming>>) {
    let rows = vec![TextStyleRow::new(0, "None"), TextStyleRow::new(1, "Emphasis"), TextStyleRow::new(2, "Strong")];
    let state = Rc::new(RefCell::new(Renaming { rows, renamable, ..Renaming::default() }));
    let shared = state.clone();
    let mut fixture = Fixture::new(move |ui| {
        let state = &mut *shared.borrow_mut();
        let out = TextStylesPanel::new("Character Styles", TextStyleKind::Character, &state.rows, Bind::bound(&mut state.selection))
            .current(Some(1), true)
            .target(true)
            .highlighting(true)
            .renamable(state.renamable)
            .show(ui);
        state.actions.extend(out.action);
        if let Some(renamed) = out.renamed {
            for row in state.rows.iter_mut().filter(|row| row.id == renamed.id) {
                row.name.clone_from(&renamed.name);
            }
            state.names.push((renamed.id, renamed.name));
        }
    });
    fixture.idle(10);
    (fixture, state)
}

/// Selects `ids` and fires Rename as the panel menu does; whether the command was on offer.
fn rename(fixture: &mut Fixture, state: &Rc<RefCell<Renaming>>, ids: &[u64]) -> bool {
    state.borrow_mut().selection = Selection::new(ids.to_vec(), ids.last().copied(), ids.first().copied());
    fixture.idle(2);
    let queued = commands::fire(fixture.ctx(), TextStyleCommand::Rename, FireSource::Menu);
    fixture.idle(6);
    queued
}

/// Whether a name field is open in the list.
fn renaming(fixture: &Fixture) -> bool {
    !fixture.by_role(Role::TEXT_INPUT).is_empty()
}

/// Rename is on offer for one listed style, and only in a panel that is renamable.
#[trial]
fn rename_is_offered_for_one_style_that_is_not_none() {
    for (renamable, ids, offered) in [
        (true, &[2_u64][..], true),
        (true, &[][..], true),
        (true, &[0][..], false),
        (true, &[1, 2][..], false),
        (true, &[9][..], false),
        (false, &[2][..], false),
    ] {
        let (mut fixture, state) = renaming_panel(renamable);
        assert_eq!(rename(&mut fixture, &state, ids), offered, "renamable {renamable}, selected {ids:?}");
        assert_eq!(renaming(&fixture), offered, "the field: renamable {renamable}, selected {ids:?}");
    }
}

/// The field replaces the whole plain name; Enter reports it once and neither applies the style nor opens its options.
#[trial]
fn enter_in_the_row_reports_the_typed_name_of_an_overridden_style() {
    let (mut fixture, state) = renaming_panel(true);
    assert!(rename(&mut fixture, &state, &[1]));
    fixture.type_text("  Loud ").idle(2);
    fixture.key(Key::Enter, Modifiers::NONE).idle(4);
    assert_eq!(state.borrow().names, vec![(1, "Loud".to_owned())], "typing replaced all of the name, and its spaces are cut");
    assert_eq!(state.borrow().actions, vec![], "Enter in the field is no Enter on the row");
    assert!(!renaming(&fixture), "Enter closed the field");
}

/// Enter over an empty field or the name as it was, and Escape after typing, report nothing.
#[trial]
fn an_empty_or_unchanged_name_and_escape_report_nothing() {
    for (typed, erase, end) in
        [("", true, Key::Enter), ("   ", false, Key::Enter), ("", false, Key::Enter), ("Emphasis", false, Key::Enter), ("Loud", false, Key::Escape)]
    {
        let (mut fixture, state) = renaming_panel(true);
        assert!(rename(&mut fixture, &state, &[1]));
        if erase {
            fixture.key(Key::Backspace, Modifiers::NONE).idle(2);
        }
        if !typed.is_empty() {
            fixture.type_text(typed).idle(2);
        }
        fixture.key(end, Modifiers::NONE).idle(4);
        assert_eq!(state.borrow().names, vec![], "{typed:?}, erased {erase}, {end:?}");
        assert!(!renaming(&fixture), "the field closed: {typed:?}, erased {erase}, {end:?}");
    }
}

/// Rename fired with the field open ends that edit with its typed name, reported once, and opens the field again.
#[trial]
fn rename_with_the_field_open_reports_the_typed_name_once() {
    let (mut fixture, state) = renaming_panel(true);
    assert!(rename(&mut fixture, &state, &[2]));
    fixture.type_text("Loud").idle(2);
    assert!(commands::fire(fixture.ctx(), TextStyleCommand::Rename, FireSource::Menu));
    fixture.idle(6);
    assert_eq!(state.borrow().names, vec![(2, "Loud".to_owned())], "the typed name is kept, once");
    assert!(renaming(&fixture), "the field is open again");
    fixture.key(Key::Escape, Modifiers::NONE).idle(4);
    assert_eq!(state.borrow().names, vec![(2, "Loud".to_owned())], "the second edit reports nothing");
    assert!(!renaming(&fixture));
}

/// A double click on a row of a renamable panel opens the options, and F2 starts nothing.
#[trial]
fn neither_a_double_click_nor_f2_starts_a_rename() {
    let (mut fixture, state) = renaming_panel(true);
    let strong = fixture.by_label("Strong").expect("the Strong row is shown");
    fixture.click(&strong).click(&strong).idle(4);
    assert!(state.borrow().actions.contains(&TextStyleAction::Options(2)));
    assert!(!renaming(&fixture), "a double click");
    fixture.key(Key::F2, Modifiers::NONE).idle(4);
    assert!(!renaming(&fixture), "F2");
}

/// An app that turns renaming off while the field is open gets no name from it.
#[trial]
fn turning_renaming_off_closes_the_open_field_without_a_name() {
    // A Rename still queued from the pass before must not keep the field open.
    for queued in [false, true] {
        let (mut fixture, state) = renaming_panel(true);
        assert!(rename(&mut fixture, &state, &[2]));
        fixture.type_text("Loud").idle(2);
        if queued {
            assert!(commands::fire(fixture.ctx(), TextStyleCommand::Rename, FireSource::Menu));
        }
        state.borrow_mut().renamable = false;
        fixture.idle(4);
        assert!(!renaming(&fixture), "the field closed, Rename queued: {queued}");
        fixture.key(Key::Enter, Modifiers::NONE).idle(4);
        assert_eq!(state.borrow().names, vec![], "Rename queued: {queued}");
    }
}

/// An app that closes its document while the field is open gets no name from it, and the field is closed.
#[trial]
fn closing_the_document_closes_the_open_field_without_a_name() {
    for queued in [false, true] {
        let no_document = Rc::new(Cell::new(false));
        let shared_flag = no_document.clone();
        let state = Rc::new(RefCell::new(Renaming {
            rows: vec![TextStyleRow::new(0, "None"), TextStyleRow::new(1, "Emphasis"), TextStyleRow::new(2, "Strong")],
            renamable: true,
            ..Renaming::default()
        }));
        let shared = state.clone();
        let mut fixture = Fixture::new(move |ui| {
            let state = &mut *shared.borrow_mut();
            let out = TextStylesPanel::new("Character Styles", TextStyleKind::Character, &state.rows, Bind::bound(&mut state.selection))
                .current(Some(1), true)
                .target(true)
                .highlighting(true)
                .renamable(state.renamable)
                .no_document(shared_flag.get())
                .show(ui);
            state.actions.extend(out.action);
            if let Some(renamed) = out.renamed {
                state.names.push((renamed.id, renamed.name));
            }
        });
        fixture.idle(10);
        assert!(rename(&mut fixture, &state, &[2]));
        fixture.type_text("Loud").idle(2);
        if queued {
            assert!(commands::fire(fixture.ctx(), TextStyleCommand::Rename, FireSource::Menu));
        }
        no_document.set(true);
        fixture.idle(4);
        assert!(!renaming(&fixture), "the field closed, Rename queued: {queued}");
        fixture.key(Key::Enter, Modifiers::NONE).idle(4);
        assert_eq!(state.borrow().names, vec![], "Rename queued: {queued}");
    }
}

/// A panel of `kind` with the four-button footer over style 0, "Emphasis" (current and overridden) and "Strong", whose
/// rows can be dragged.
fn four_button_panel(kind: TextStyleKind) -> (Fixture, Actions) {
    four_button_panel_with(kind, false)
}

/// [`four_button_panel`] in an app with no document open when `no_document`.
fn four_button_panel_with(kind: TextStyleKind, no_document: bool) -> (Fixture, Actions) {
    let state = Rc::new(RefCell::new((Selection::<u64>::default(), Vec::<TextStyleAction>::new())));
    let shared = state.clone();
    let mut fixture = Fixture::new(move |ui| {
        let rows = [TextStyleRow::new(0, "None"), TextStyleRow::new(1, "Emphasis"), TextStyleRow::new(2, "Strong")];
        let mut guard = shared.borrow_mut();
        let (selection, actions) = &mut *guard;
        let out = TextStylesPanel::new("Styles", kind, &rows, Bind::bound(selection))
            .current(Some(1), true)
            .target(true)
            .highlighting(true)
            .four_button_footer(true)
            .no_document(no_document)
            .show(ui);
        actions.extend(out.action);
    });
    fixture.idle(10);
    (fixture, state)
}

/// The names of the panel's buttons from left to right.
fn button_names(fixture: &Fixture) -> Vec<String> {
    let mut buttons = fixture.by_role(Role::BUTTON);
    buttons.sort_by(|a, b| a.center().x.total_cmp(&b.center().x));
    buttons.iter().map(|button| fixture.tree().name_of(button.node).unwrap_or_default().to_owned()).collect()
}

const FOUR_CHARACTER_BUTTONS: [&str; 4] =
    ["Clear Override", "Update the character style with the text's overrides", "Create a character style", "Delete the character style"];

/// Each button of the four-button footer reports what it reports in the footer of six, and the row menu keeps the two
/// commands the footer lost.
#[trial]
fn the_four_button_footer_names_the_character_style_and_reports_the_same_actions() {
    let (mut fixture, state) = four_button_panel(TextStyleKind::Character);
    assert_eq!(button_names(&fixture), FOUR_CHARACTER_BUTTONS);
    let expected =
        [TextStyleAction::ClearOverride, TextStyleAction::Redefine(1), TextStyleAction::new_style(true, false), TextStyleAction::Delete(1)];
    for (name, action) in FOUR_CHARACTER_BUTTONS.into_iter().zip(expected) {
        let button = fixture.by_label(name).expect("the footer button");
        fixture.advance(1.0).click(&button).idle(4);
        assert_eq!(std::mem::take(&mut state.borrow_mut().1), vec![action], "{name}");
    }
    assert_eq!(menu_ran(&mut fixture, &state, "Strong", "Style Options…"), vec![TextStyleAction::Options(2)]);
    assert_eq!(menu_ran(&mut fixture, &state, "Strong", "Duplicate Style"), vec![TextStyleAction::Duplicate(2)]);
}

/// A row dropped on New is duplicated and one dropped on Delete is deleted, whichever place the footer gives the button.
#[trial]
fn a_row_dropped_on_new_or_delete_of_the_four_button_footer_is_duplicated_or_deleted() {
    let (mut fixture, state) = four_button_panel(TextStyleKind::Character);
    for (name, action) in [(FOUR_CHARACTER_BUTTONS[2], TextStyleAction::Duplicate(2)), (FOUR_CHARACTER_BUTTONS[3], TextStyleAction::Delete(2))] {
        let from = fixture.by_label("Strong").expect("the Strong row is shown").center();
        let to = fixture.by_label(name).expect("the footer button").center();
        state.borrow_mut().1.clear();
        fixture.advance(1.0).drag_at(from, to - from).idle(4);
        assert_eq!(std::mem::take(&mut state.borrow_mut().1), vec![action], "{name}");
    }
}

/// In a Paragraph Styles panel the four-button footer names the paragraph style.
#[trial]
fn the_four_button_footer_of_a_paragraph_panel_names_the_paragraph_style() {
    let (fixture, _) = four_button_panel(TextStyleKind::Paragraph);
    let names = button_names(&fixture);
    assert_eq!(names.len(), 4, "{names:?}");
    assert!(names[1..].iter().all(|name| name.contains("paragraph style")), "{names:?}");
}

/// With `no_document` rows the app still lists report nothing: not for a click, a double click, the Delete key, a drop on
/// a footer button or a row menu entry, each of which reports an action with a document open.
#[trial]
fn no_document_silences_the_rows_the_app_still_lists() {
    for no_document in [false, true] {
        let (mut fixture, state) = four_button_panel_with(TextStyleKind::Paragraph, no_document);
        let check = |what: &str, fixture: &mut Fixture| {
            fixture.idle(4);
            let ran = std::mem::take(&mut state.borrow_mut().1);
            assert_eq!(ran.is_empty(), no_document, "{what}: {ran:?}");
        };
        let row = fixture.by_label("Strong").expect("the Strong row is shown");
        fixture.advance(1.0).click(&row);
        check("a click", &mut fixture);
        fixture.advance(1.0).click(&row).click(&row);
        check("a double click", &mut fixture);
        fixture.advance(1.0).key(Key::Delete, Modifiers::NONE);
        check("the Delete key", &mut fixture);
        for at in [2, 3] {
            let name = button_names(&fixture)[at].clone();
            let to = fixture.by_label(&name).expect("the footer button").center();
            fixture.advance(1.0).drag_at(row.center(), to - row.center());
            check(&name, &mut fixture);
        }
        for item in ["Clear Override", "Delete Style"] {
            let ran = menu_ran(&mut fixture, &state, "Strong", item);
            assert_eq!(ran.is_empty(), no_document, "{item}: {ran:?}");
        }
    }
}

/// With `no_document` every footer button is disabled, also while the app still holds the selection of a closed document.
#[trial]
fn no_document_disables_every_footer_button() {
    for no_document in [false, true] {
        let mut selection = Selection::single(1);
        let mut fixture = Fixture::new(move |ui| {
            let _ = TextStylesPanel::new("Styles", TextStyleKind::Paragraph, &[], Bind::bound(&mut selection))
                .current(Some(1), true)
                .target(true)
                .four_button_footer(true)
                .no_document(no_document)
                .show(ui);
        });
        fixture.idle(10);
        let buttons = fixture.by_role(Role::BUTTON);
        assert_eq!(buttons.len(), 4);
        for button in buttons {
            assert_eq!(fixture.tree().is_disabled_key(button.node), no_document, "{:?}", fixture.tree().name_of(button.node));
        }
    }
}
