//! The styles panel's click rules: a click applies, Alt-click clears overrides, a double click opens Options, except on
//! the character style None (unless the app makes character style 0 a base style); at a bare caret every attempt to
//! apply a character style warns.

use std::cell::RefCell;
use std::rc::Rc;

use craft_behavior::Selection;
use craft_text::ui::style_panel::{TextStyleAction, TextStyleCommand, TextStyleKind, TextStyleRow, TextStylesPanel};
use craft_ui::contract::{Bind, Role};
use craft_ui::runtime::commands::{self, FireSource};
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
