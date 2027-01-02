//! The palette lists the app's commands as the window under it has them, and runs the one picked: its own modal
//! layer closes before the command runs, so it blocks none of them. A palette without a `recents` binding still
//! remembers what it ran.

use craft_ui::buttons::Button;
use craft_ui::contract::overlay::layer_room;
use craft_ui::contract::{Bind, CommandSet, LeastWidth, Overlay, Role, Show as _, ShowContainer as _, clicked};
use craft_ui::menu::search::{HelpEntry, SearchIndex, SearchWords, Synonyms};
use craft_ui::patterns::panels::{CommandPalette, PaletteFace, PaletteState, PaletteView, SeeAll};
use craft_ui::popover::Popover;
use craft_ui::runtime::commands::{self, CommandRef, CommandState, EditCommands, FireSource};
use craft_ui::runtime::env::{Label, WordTemplate};
use craft_ui::runtime::frame::take_output;
use craft_ui::testing::focus::egui_focused;
use craft_ui::testing::{Fixture, Registry, trial};
use egui::{Key, Modifiers, Pos2, Ui, Vec2};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;

/// App commands with the default modal rule: blocked while a dialog is open.
#[derive(Clone, Copy, Debug, PartialEq, Eq, CommandSet)]
#[command(prefix = "paletteTrial")]
#[non_exhaustive]
enum TrialCommand {
    #[command(label = "Rotate")]
    Rotate,
    #[command(label = "Flip")]
    Flip,
    #[command(label = "Crop")]
    Crop,
    #[command(label = "Zoom", modal = "always")]
    Zoom,
}

type PaletteRig = (Fixture, Rc<Cell<bool>>, Rc<RefCell<Option<CommandRef>>>);

/// A palette over `entries` and what the trial reads of it.
struct Rig {
    fixture: Fixture,
    open: Rc<Cell<bool>>,
    /// The last command picked.
    picked: Rc<RefCell<Option<CommandRef>>>,
    /// The last disabled command Enter was refused on.
    refused: Rc<RefCell<Option<CommandRef>>>,
    /// The bound `recents`, newest first; empty and unused when the rig keeps them in the palette.
    recents: Rc<RefCell<Vec<CommandRef>>>,
}

/// A palette open over `entries`, inside a modal dialog when `in_dialog`, with `beneath` shown before it in the same
/// window. `recents` binds the palette's recent commands to the rig when given; else the palette keeps them.
fn rig(entries: Vec<HelpEntry>, recents: Option<Vec<CommandRef>>, in_dialog: bool, beneath: impl Fn(&mut Ui) + 'static) -> Rig {
    rig_least(entries, recents, in_dialog, None, beneath)
}

/// [`rig`], with the palette's least width `least` when given.
fn rig_least(
    entries: Vec<HelpEntry>,
    recents: Option<Vec<CommandRef>>,
    in_dialog: bool,
    least: Option<LeastWidth>,
    beneath: impl Fn(&mut Ui) + 'static,
) -> Rig {
    let open = Rc::new(Cell::new(true));
    let picked = Rc::new(RefCell::new(None::<CommandRef>));
    let refused = Rc::new(RefCell::new(None::<CommandRef>));
    let bound = recents.is_some();
    let held = Rc::new(RefCell::new(recents.unwrap_or_default()));
    let (shown_open, shown_picked, shown_refused, shown_held) = (open.clone(), picked.clone(), refused.clone(), held.clone());
    let fixture = Fixture::new(move |ui| {
        beneath(ui);
        let show = |ui: &mut Ui| {
            let mut is_open = shown_open.get();
            let env = craft_ui::runtime::env::Env::of(ui);
            let view = env.view();
            let index = SearchIndex::new(&view, &entries, &Synonyms::of(&view.words::<SearchWords>()));
            let palette = CommandPalette::new("Commands", &entries, &index, Bind::bound(&mut is_open));
            let palette = match least {
                Some(least) => palette.least_width(least),
                None => palette,
            };
            let output = if bound {
                let mut recents = shown_held.borrow().clone();
                let output = palette.recents(Bind::bound(&mut recents)).show(ui);
                *shown_held.borrow_mut() = recents;
                output
            } else {
                palette.show(ui)
            };
            shown_open.set(is_open);
            if let Some(command) = output.picked {
                *shown_picked.borrow_mut() = Some(command);
            }
            if let Some(command) = output.refused {
                *shown_refused.borrow_mut() = Some(command);
            }
        };
        if in_dialog {
            Popover::new("Levels", Bind::given(true)).overlay(|_| Overlay::modal()).show(ui, |ui, _| show(ui));
        } else {
            show(ui);
        }
    });
    Rig { fixture, open, picked, refused, recents: held }
}

/// A palette open over `entries`, inside a modal dialog when `in_dialog`; `picked` holds the last pick.
fn palette(entries: Vec<HelpEntry>, in_dialog: bool) -> PaletteRig {
    let rig = rig(entries, None, in_dialog, |_| ());
    (rig.fixture, rig.open, rig.picked)
}

/// An entry for a command the trial makes up, found by `label`.
fn entry(id: &str, label: &str) -> HelpEntry {
    HelpEntry::new(CommandRef::new(format!("paletteTrial.{id}")), label.to_owned())
}

/// The listed rows, by label: whether each is disabled.
fn rows(fixture: &Fixture) -> Vec<(String, bool)> {
    let tree = fixture.tree();
    fixture
        .by_role(Role::LIST_BOX_OPTION)
        .iter()
        .map(|row| (tree.name_of(row.node).unwrap_or_default().to_owned(), tree.is_disabled_key(row.node)))
        .collect()
}

fn disabled(fixture: &Fixture, label: &str) -> bool {
    rows(fixture).into_iter().find(|(name, _)| name.starts_with(label)).unwrap_or_else(|| panic!("no row {label}")).1
}

/// What the dialog face laid out, for a failing assertion: the box's width and those of the rows' list, the field and
/// the rows, so a box wider than everything it holds reads apart from a field left at its measure.
fn laid_out(fixture: &Fixture) -> String {
    let wide = |role: Role| fixture.by_role(role).iter().map(|node| format!("{:.1}", node.rect.width())).collect::<Vec<_>>().join(", ");
    format!(
        "the box {:.1} wide, its rows' list [{}] wide, the field [{}] wide, the rows [{}] wide",
        fixture.by_role(Role::DIALOG).first().map_or(0.0, |node| node.rect.width()),
        wide(Role::LIST_BOX),
        wide(Role::TEXT_INPUT),
        wide(Role::LIST_BOX_OPTION)
    )
}

#[trial]
fn a_picked_command_runs_from_the_palette_and_comes_first_when_it_opens_again() {
    let entries = vec![
        HelpEntry::new(TrialCommand::Rotate, "Rotate").with_path(["Image"]),
        HelpEntry::new(TrialCommand::Flip, "Flip").with_path(["Image"]),
        HelpEntry::new(TrialCommand::Crop, "Crop").with_path(["Image"]),
    ];
    let (mut fixture, open, picked) = palette(entries, false);
    fixture.settle();
    assert!(rows(&fixture).iter().all(|(_, disabled)| !disabled), "the palette's own layer blocks no app command: {:?}", rows(&fixture));
    assert!(rows(&fixture)[0].0.starts_with("Rotate"), "with nothing run, the entries come in their order");
    let _ = take_output(fixture.ctx());

    fixture.type_text("Flip").settle();
    fixture.key(Key::Enter, Modifiers::NONE).settle();
    assert_eq!(*picked.borrow(), Some(CommandRef::from(TrialCommand::Flip)), "Enter picked the match");
    assert!(!open.get(), "picking closed the palette");
    let fired = take_output(fixture.ctx()).fired;
    assert!(
        fired.iter().any(|fired| fired.command == CommandRef::from(TrialCommand::Flip) && fired.source == FireSource::Palette),
        "the palette ran the pick: {fired:?}"
    );

    open.set(true);
    fixture.settle();
    assert!(rows(&fixture)[0].0.starts_with("Flip"), "the command just run leads the empty query");
}

/// The palette story's `commands` function reaches its first frame: Redo lists disabled, a command it does not name
/// lists enabled.
#[trial]
fn the_palette_story_runs_under_its_command_states() {
    let registry = Registry::of(&[craft_ui::testing::register]);
    let entry = registry.stories().iter().find(|entry| entry.story.name == "command_palette").expect("the palette story");
    let mut fixture = Fixture::story(&entry.story);
    fixture.settle();
    assert!(disabled(&fixture, "Redo"), "the story's Redo lists disabled");
    assert!(!disabled(&fixture, "Search"), "a command the story does not name lists enabled");
}

#[trial]
fn a_command_the_app_disables_lists_disabled_and_does_not_run_even_after_typing_into_the_field() {
    let entries = vec![HelpEntry::new(TrialCommand::Rotate, "Rotate"), HelpEntry::new(EditCommands::Undo, "Undo").with_path(["Edit"])];
    let (mut fixture, open, picked) = palette(entries, false);
    fixture.command_state(EditCommands::Undo, CommandState::new().enabled(false));
    fixture.settle();
    assert!(!disabled(&fixture, "Rotate"), "an enabled app command lists enabled");
    assert!(disabled(&fixture, "Undo"), "the app's disabled Undo lists disabled");

    // The typing gives the search field an undo of its own; the row stays the app's.
    fixture.type_text("undo").settle();
    assert!(disabled(&fixture, "Undo"), "the Undo row follows the app, not the search field");
    let _ = take_output(fixture.ctx());
    fixture.key(Key::Enter, Modifiers::NONE).settle();
    assert_eq!(*picked.borrow(), None, "Enter on a disabled row picks nothing");
    assert!(open.get(), "the palette stays open");
    assert!(take_output(fixture.ctx()).fired.is_empty(), "nothing ran");
}

/// A palette of `face` over `entries`, open from the start or not; `picked` and `handed` hold the last pick and the
/// last query the fallback row handed back.
type FacedRig = (Fixture, Rc<Cell<bool>>, Rc<RefCell<Option<CommandRef>>>, Rc<RefCell<Option<String>>>);

fn faced(
    face: PaletteFace,
    entries: Vec<HelpEntry>,
    suggested: Option<(Label, Vec<CommandRef>)>,
    fallback: Option<WordTemplate>,
    start_open: bool,
) -> FacedRig {
    let open = Rc::new(Cell::new(start_open));
    let picked = Rc::new(RefCell::new(None::<CommandRef>));
    let handed = Rc::new(RefCell::new(None::<String>));
    let (shown_open, shown_picked, shown_handed) = (open.clone(), picked.clone(), handed.clone());
    let fixture = Fixture::new(move |ui| {
        let mut is_open = shown_open.get();
        let env = craft_ui::runtime::env::Env::of(ui);
        let view = env.view();
        let index = SearchIndex::new(&view, &entries, &Synonyms::of(&view.words::<SearchWords>()));
        let mut palette = CommandPalette::new("Commands", &entries, &index, Bind::bound(&mut is_open)).face(face).placeholder(Label::from("Search"));
        if let Some(suggested) = suggested.clone() {
            palette = palette.suggested(suggested);
        }
        if let Some(fallback) = fallback.clone() {
            palette = palette.fallback(fallback);
        }
        let output = palette.show(ui);
        shown_open.set(is_open);
        if let Some(command) = output.picked {
            *shown_picked.borrow_mut() = Some(command);
        }
        if let Some(query) = output.fallback {
            *shown_handed.borrow_mut() = Some(query);
        }
    });
    (fixture, open, picked, handed)
}

fn trial_entries() -> Vec<HelpEntry> {
    vec![
        HelpEntry::new(TrialCommand::Rotate, "Rotate").with_path(["Image"]),
        HelpEntry::new(TrialCommand::Flip, "Flip").with_path(["Image"]),
        HelpEntry::new(TrialCommand::Crop, "Crop").with_path(["Image"]),
    ]
}

fn find_template() -> WordTemplate {
    WordTemplate::new("Find “{text}” in the document")
}

struct BoundRig {
    fixture: Fixture,
    open: Rc<Cell<bool>>,
    state: Rc<RefCell<PaletteState>>,
    picked: Rc<RefCell<Option<CommandRef>>>,
    refused: Rc<RefCell<Option<CommandRef>>>,
    handed: Rc<RefCell<Option<String>>>,
    rerun: Rc<Cell<bool>>,
}

/// Host writes and field/list edits share the same binding in the real palette fixture.
fn bound_rig(face: PaletteFace, fallback: bool) -> BoundRig {
    let open = Rc::new(Cell::new(true));
    let state = Rc::new(RefCell::new(PaletteState::default()));
    let picked = Rc::new(RefCell::new(None));
    let refused = Rc::new(RefCell::new(None));
    let handed = Rc::new(RefCell::new(None));
    let rerun = Rc::new(Cell::new(false));
    let (shown_open, shown_state, shown_picked, shown_refused, shown_handed, shown_rerun) =
        (open.clone(), state.clone(), picked.clone(), refused.clone(), handed.clone(), rerun.clone());
    let entries = vec![
        HelpEntry::new(TrialCommand::Rotate, "Action Alpha"),
        HelpEntry::new(TrialCommand::Flip, "Action Bravo"),
        HelpEntry::new(TrialCommand::Crop, "Action Gamma"),
    ];
    let fixture = Fixture::new(move |ui| {
        let mut is_open = shown_open.get();
        let mut state = shown_state.borrow().clone();
        let env = craft_ui::runtime::env::Env::of(ui);
        let view = env.view();
        let index = SearchIndex::new(&view, &entries, &Synonyms::of(&view.words::<SearchWords>()));
        let mut palette = CommandPalette::new("Commands", &entries, &index, Bind::bound(&mut is_open))
            .face(face)
            .state(Bind::bound(&mut state))
            .suggested((Label::from("Suggested"), vec![TrialCommand::Crop.into(), TrialCommand::Flip.into()]));
        if fallback {
            palette = palette.fallback(find_template());
        }
        let out = palette.show(ui);
        *shown_state.borrow_mut() = state;
        shown_open.set(is_open);
        if out.picked.is_some() {
            *shown_picked.borrow_mut() = out.picked;
        }
        if out.refused.is_some() {
            *shown_refused.borrow_mut() = out.refused;
        }
        if out.fallback.is_some() {
            *shown_handed.borrow_mut() = out.fallback;
        }
        if shown_rerun.replace(false) {
            ui.ctx().request_discard("check the palette in a second pass of this frame");
        }
    });
    BoundRig { fixture, open, state, picked, refused, handed, rerun }
}

#[trial]
fn bound_host_indices_count_disabled_entries_and_fallback_but_skip_headings_and_dividers() {
    for face in [PaletteFace::Dialog, PaletteFace::InPlace] {
        let mut rig = bound_rig(face, true);
        rig.fixture.command_state(TrialCommand::Flip, CommandState::new().enabled(false));
        // [Heading, Crop, Flip(disabled)] maps host ordinals 0 and 1 to Crop and Flip, whose entry indices are 2 and 1.
        rig.state.borrow_mut().selected = Some(1);
        rig.fixture.settle();
        rig.fixture.key(Key::Enter, Modifiers::NONE).settle();
        assert_eq!(*rig.refused.borrow(), Some(TrialCommand::Flip.into()));
        assert!(rig.picked.borrow().is_none());
        assert!(rig.open.get());

        // [Rotate, Flip(disabled), Crop, Divider, Fallback] maps 0..=3 to the navigable rows.
        let query = "Action".to_owned();
        rig.state.borrow_mut().query = query.clone();
        rig.state.borrow_mut().selected = Some(usize::MAX);
        rig.fixture.settle();
        let listed = rig.fixture.by_role(Role::LIST_BOX_OPTION);
        assert_eq!(rig.state.borrow().selected, listed.len().checked_sub(1));
        rig.fixture.key(Key::Enter, Modifiers::NONE).settle();
        assert_eq!(*rig.handed.borrow(), Some(query));
        assert!(rig.picked.borrow().is_none());
        assert!(!rig.open.get());

        rig.open.set(true);
        rig.state.borrow_mut().selected = None;
        rig.fixture.settle();
        assert_eq!(rig.state.borrow().selected, Some(0));
        rig.fixture.key(Key::Enter, Modifiers::NONE).settle();
        assert_eq!(*rig.picked.borrow(), Some(TrialCommand::Rotate.into()));
    }
}

#[trial]
fn bound_query_and_selection_edits_apply_once_across_two_passes_and_survive_reopening() {
    for face in [PaletteFace::Dialog, PaletteFace::InPlace] {
        let mut rig = bound_rig(face, false);
        rig.fixture.settle();
        let first = rig.state.borrow().selected.expect("the first suggested command");
        rig.rerun.set(true);
        rig.fixture.key(Key::ArrowDown, Modifiers::NONE).settle();
        assert_eq!(rig.state.borrow().selected, Some(first + 1));

        rig.rerun.set(true);
        let typed = "Action".to_owned();
        rig.fixture.type_text(&typed).settle();
        assert_eq!(rig.state.borrow().query, typed);
        assert_eq!(rig.state.borrow().selected, Some(first));
        rig.fixture.key(Key::ArrowDown, Modifiers::NONE).settle();
        let retained = rig.state.borrow().clone();
        rig.open.set(false);
        rig.fixture.settle();
        rig.open.set(true);
        rig.fixture.settle();
        assert_eq!(*rig.state.borrow(), retained);
        rig.fixture.key(Key::Enter, Modifiers::NONE).settle();
        assert_eq!(*rig.picked.borrow(), Some(TrialCommand::Flip.into()));
    }
}

#[trial]
fn a_bound_empty_result_has_no_selection_and_a_new_host_query_normalizes_it() {
    for face in [PaletteFace::Dialog, PaletteFace::InPlace] {
        let mut rig = bound_rig(face, false);
        rig.state.borrow_mut().query = "no matching operation".into();
        rig.state.borrow_mut().selected = Some(usize::MAX);
        rig.fixture.settle();
        assert!(rig.fixture.by_role(Role::LIST_BOX_OPTION).is_empty());
        assert!(rig.state.borrow().selected.is_none());
        rig.state.borrow_mut().query.clear();
        rig.fixture.settle();
        assert!(!rig.fixture.by_role(Role::LIST_BOX_OPTION).is_empty());
        assert!(rig.state.borrow().selected.is_some());
        rig.fixture.key(Key::Enter, Modifiers::NONE).settle();
        assert_eq!(*rig.picked.borrow(), Some(TrialCommand::Crop.into()));
    }
}

#[trial]
fn changing_the_bound_host_ordinal_without_a_query_edit_moves_the_enter_target() {
    for face in [PaletteFace::Dialog, PaletteFace::InPlace] {
        let mut rig = bound_rig(face, false);
        rig.fixture.settle();
        let before = rig.state.borrow().selected.expect("a suggested row");
        rig.state.borrow_mut().selected = Some(before + 1);
        rig.fixture.settle();
        rig.fixture.key(Key::Enter, Modifiers::NONE).settle();
        assert_eq!(*rig.picked.borrow(), Some(TrialCommand::Flip.into()));

        *rig.picked.borrow_mut() = None;
        rig.open.set(true);
        rig.fixture.settle();
        rig.state.borrow_mut().selected = Some(before);
        rig.fixture.settle();
        rig.fixture.key(Key::ArrowDown, Modifiers::NONE).settle();
        assert_eq!(rig.state.borrow().selected, Some(before + 1));
        rig.fixture.key(Key::Enter, Modifiers::NONE).settle();
        assert_eq!(*rig.picked.borrow(), Some(TrialCommand::Flip.into()));
    }
}

#[trial]
fn unbound_faces_keep_the_active_match_when_only_surrounding_query_whitespace_changes() {
    for face in [PaletteFace::Dialog, PaletteFace::InPlace] {
        let entries = vec![
            HelpEntry::new(TrialCommand::Rotate, "Action Alpha"),
            HelpEntry::new(TrialCommand::Flip, "Action Bravo"),
            HelpEntry::new(TrialCommand::Crop, "Action Gamma"),
        ];
        let (mut fixture, _, picked, _) = faced(face, entries, None, None, true);
        fixture.settle();
        fixture.type_text("Action").settle();
        fixture.key(Key::ArrowDown, Modifiers::NONE).settle();
        let before = names(&fixture);
        fixture.type_text(" ").settle();
        assert_eq!(names(&fixture), before);
        fixture.key(Key::Enter, Modifiers::NONE).settle();
        assert_eq!(*picked.borrow(), Some(TrialCommand::Flip.into()));
    }
}

#[trial]
fn unbound_faces_reset_the_query_and_selected_row_on_an_ordinary_opening() {
    for face in [PaletteFace::Dialog, PaletteFace::InPlace] {
        let (mut fixture, open, picked, _) = faced(face, trial_entries(), None, None, true);
        fixture.settle();
        let all = names(&fixture);
        fixture.key(Key::ArrowDown, Modifiers::NONE).settle();
        fixture.type_text("Crop").settle();
        assert!(names(&fixture).len() < all.len());
        open.set(false);
        fixture.settle();
        open.set(true);
        fixture.settle();
        assert_eq!(names(&fixture), all);
        fixture.key(Key::Enter, Modifiers::NONE).settle();
        assert_eq!(*picked.borrow(), Some(TrialCommand::Rotate.into()));
    }
}

#[trial]
fn clicking_the_closed_field_opens_search_and_runs_the_typed_match() {
    for inside_text in [false, true] {
        let (mut fixture, open, picked, _) = faced(PaletteFace::InPlace, trial_entries(), None, None, false);
        fixture.settle();
        let field = fixture.by_role(Role::TEXT_INPUT).pop().expect("the closed search field").rect;
        let at = if inside_text { field.center() } else { field.left_center() + Vec2::X };
        fixture.click_at(at).settle();
        assert!(open.get(), "a click at {at:?} in {field:?} opens the palette");
        fixture.type_text("flip").settle();
        fixture.key(Key::Enter, Modifiers::NONE).settle();
        assert_eq!(*picked.borrow(), Some(CommandRef::from(TrialCommand::Flip)));
        assert!(!open.get());
    }
}

#[trial]
fn keys_of_the_opening_pass_go_into_the_field_and_enter_is_used_up() {
    let (mut fixture, open, picked, handed) = faced(PaletteFace::InPlace, trial_entries(), None, None, false);
    fixture.settle();
    assert!(rows(&fixture).is_empty(), "the closed face lists nothing");

    // The first typed letter arrives in the pass that opens the face: a letter lost would leave every row listed.
    open.set(true);
    fixture.type_text("f").settle();
    let listed = rows(&fixture);
    assert_eq!(listed.len(), 1, "the letter typed in the opening pass reached the field: {listed:?}");
    assert!(listed[0].0.starts_with("Flip"), "{listed:?}");

    let _ = take_output(fixture.ctx());
    fixture.key(Key::Enter, Modifiers::NONE).settle();
    assert_eq!(*picked.borrow(), Some(CommandRef::from(TrialCommand::Flip)), "Enter picked the first row");
    assert_eq!(*handed.borrow(), None, "no fallback was configured");
    assert!(!open.get(), "picking closed the face");
    let fired = take_output(fixture.ctx()).fired;
    assert_eq!(fired.len(), 1, "Enter was used up by the list and ran nothing else: {fired:?}");
    assert_eq!(fired[0].command, CommandRef::from(TrialCommand::Flip));
}

#[trial]
fn escape_and_a_press_outside_close_the_in_place_face_and_the_fallback_row_carries_the_query() {
    let (mut fixture, open, picked, handed) = faced(PaletteFace::InPlace, trial_entries(), None, Some(find_template()), false);
    fixture.settle();

    open.set(true);
    fixture.settle();
    assert!(open.get(), "the face is open");
    // Escape clears a typed query first and closes only on an empty field.
    fixture.type_text("ro").settle();
    fixture.key(Key::Escape, Modifiers::NONE).settle();
    assert!(open.get(), "Escape on a typed query only clears it");
    assert_eq!(rows(&fixture).len(), 3, "the cleared field lists every entry again: {:?}", rows(&fixture));
    fixture.key(Key::Escape, Modifiers::NONE).settle();
    assert!(!open.get(), "Escape on an empty field closes it");

    open.set(true);
    fixture.settle();
    let below = fixture.by_role(Role::LIST_BOX_OPTION).pop().expect("a listed row").rect;
    fixture.click_at(Pos2::new(below.center().x, below.bottom() + 40.0)).settle();
    assert!(!open.get(), "a press outside closes it");

    // With nothing matching, the fallback row stands alone and Enter takes it.
    open.set(true);
    fixture.settle();
    fixture.type_text("zzz").settle();
    let listed = rows(&fixture);
    assert_eq!(listed.len(), 1, "only the fallback row: {listed:?}");
    assert!(listed[0].0.contains("zzz"), "the fallback row carries the query: {listed:?}");
    let _ = take_output(fixture.ctx());
    fixture.key(Key::Enter, Modifiers::NONE).settle();
    assert_eq!(*handed.borrow(), Some("zzz".to_owned()), "Enter handed the query back");
    assert_eq!(*picked.borrow(), None, "the fallback picks no command");
    assert!(!open.get(), "the fallback closed the face");
    assert!(take_output(fixture.ctx()).fired.is_empty(), "no command ran");

    // With a match, the fallback row is the last one and a click on it hands the query back.
    *handed.borrow_mut() = None;
    open.set(true);
    fixture.settle();
    fixture.type_text("flip").settle();
    let listed = rows(&fixture);
    assert_eq!(listed.len(), 2, "the match and the fallback row: {listed:?}");
    assert!(listed[0].0.starts_with("Flip"), "{listed:?}");
    assert!(listed[1].0.contains("Find “flip” in the document"), "{listed:?}");
    let last = fixture.by_role(Role::LIST_BOX_OPTION).pop().expect("the fallback row");
    fixture.click(&last).settle();
    assert_eq!(*handed.borrow(), Some("flip".to_owned()), "the click handed the query back");
    assert_eq!(*picked.borrow(), None, "the fallback picks no command");
    assert!(!open.get());
}

#[trial]
fn an_empty_query_lists_the_suggested_commands_and_a_query_lists_matches() {
    for face in [PaletteFace::Dialog, PaletteFace::InPlace] {
        let suggested = (Label::from("Suggested"), vec![CommandRef::from(TrialCommand::Crop), CommandRef::from(TrialCommand::Flip)]);
        let (mut fixture, open, ..) = faced(face, trial_entries(), Some(suggested), None, face == PaletteFace::Dialog);
        fixture.settle();
        open.set(true);
        fixture.settle();
        let names: Vec<String> = rows(&fixture).into_iter().map(|(name, _)| name).collect();
        assert_eq!(names.len(), 2, "{face:?}: only the suggested commands list: {names:?}");
        assert!(names[0].starts_with("Crop") && names[1].starts_with("Flip"), "{face:?}: in the suggested order: {names:?}");

        fixture.type_text("rot").settle();
        let names: Vec<String> = rows(&fixture).into_iter().map(|(name, _)| name).collect();
        assert_eq!(names.len(), 1, "{face:?}: a query lists its matches only: {names:?}");
        assert!(names[0].starts_with("Rotate"), "{face:?}: {names:?}");
    }
}

#[trial]
fn a_palette_opened_in_a_modal_dialog_lists_what_the_dialog_blocks_as_disabled() {
    let entries = vec![HelpEntry::new(TrialCommand::Rotate, "Rotate"), HelpEntry::new(TrialCommand::Zoom, "Zoom")];
    let (mut fixture, ..) = palette(entries, true);
    fixture.settle();
    assert!(disabled(&fixture, "Rotate"), "the dialog under the palette blocks a default-rule app command");
    assert!(!disabled(&fixture, "Zoom"), "a command that runs whatever is open stays enabled");
}

/// The in-place face's field is the palette's face in the window (a title-bar search box), so a screen reader names it
/// by the palette's label, closed and open; the generic "Search commands" would drop the app's own name for it.
#[trial]
fn the_in_place_field_is_named_by_the_palettes_label_closed_and_open() {
    let (mut fixture, open, ..) = faced(PaletteFace::InPlace, trial_entries(), None, None, false);
    fixture.settle();
    for state in ["closed", "open"] {
        let tree = fixture.tree();
        let names: Vec<String> =
            fixture.by_role(Role::TEXT_INPUT).iter().map(|field| tree.name_of(field.node).unwrap_or_default().to_owned()).collect();
        assert_eq!(names, vec!["Commands".to_owned()], "{state}: one search field, named by the palette's label");
        open.set(true);
        fixture.settle();
    }
}

/// The names of the listed rows.
fn names(fixture: &Fixture) -> Vec<String> {
    rows(fixture).into_iter().map(|(name, _)| name).collect()
}

/// How many texts equal to `text` the window paints.
fn painted(fixture: &Fixture, text: &str) -> usize {
    fixture.texts().iter().filter(|painted| painted.text == text).count()
}

/// A result shows every shortcut of its command, the first at the end of the row.
#[trial]
fn a_result_shows_every_shortcut_of_its_command() {
    let keys = ["Cmd+Shift+F1", "F2"];
    let mut overrides = craft_keymap::Overrides::new();
    assert!(overrides.insert(CommandRef::from(TrialCommand::Rotate).key(), keys.iter().map(|key| (*key).to_owned()).collect()));
    let (mut fixture, ..) = palette(vec![HelpEntry::new(TrialCommand::Rotate, "Rotate")], false);
    fixture.overrides(Arc::new(overrides)).settle();
    fixture.type_text("rot").settle();
    let platform = craft_keymap::egui::platform(fixture.ctx());
    let chords = keys.map(|key| craft_keymap::Chord::parse(key).expect("a chord"));
    let drawn = chords.map(|chord| chord.display(platform));
    let left = |fixture: &Fixture, text: &str| fixture.texts().iter().find(|run| run.text == text).map(|run| run.rect.left());
    let first = left(&fixture, &drawn[0]).expect("the first shortcut");
    let second = left(&fixture, &drawn[1]).expect("the second shortcut");
    assert!(second < first, "the first shortcut ends the row");
    let row = fixture.by_role(Role::LIST_BOX_OPTION)[0].node;
    let spoken = chords.map(|chord| chord.spoken(platform));
    assert_eq!(fixture.tree().shortcut_of(row), Some(spoken.join(", ").as_str()), "a screen reader hears every shortcut");
}

/// A long name shows whole beside the first shortcut: the further shortcuts drop out before the name is cut.
#[trial]
fn a_long_result_name_shows_whole_before_its_further_shortcuts() {
    let long = "Rotate the selected objects around their centers";
    let keys = ["Cmd+Shift+F1", "Cmd+Shift+F2", "Cmd+Shift+F3", "Cmd+Shift+F4", "Cmd+Shift+F5", "Cmd+Shift+F6"];
    let platform = |fixture: &Fixture| craft_keymap::egui::platform(fixture.ctx());
    // The shortcuts a result with `keys` shows, and the width of its name.
    let shown_with = |keys: &[&str]| {
        let mut overrides = craft_keymap::Overrides::new();
        assert!(overrides.insert(CommandRef::from(TrialCommand::Rotate).key(), keys.iter().map(|key| (*key).to_owned()).collect()));
        let (mut fixture, ..) = palette(vec![HelpEntry::new(TrialCommand::Rotate, long)], false);
        fixture.overrides(Arc::new(overrides)).settle();
        fixture.type_text("rot").settle();
        let shown = keys.iter().filter(|key| painted(&fixture, &craft_keymap::Chord::parse(key).expect("a chord").display(platform(&fixture))) == 1);
        let shown = shown.count();
        let name = fixture.texts().iter().find(|run| run.text == long).expect("the whole name");
        assert!(!name.elided && name.clip.expand(0.5).contains_rect(name.rect), "the name is cut: {name:?}");
        (shown, name.rect.width())
    };
    let (one, whole) = shown_with(&keys[..1]);
    assert_eq!(one, 1);
    let (shown, name) = shown_with(&keys);
    assert!((name - whole).abs() < 0.5, "the name is {name} wide of {whole}");
    assert!((1..keys.len()).contains(&shown), "{shown} shortcuts show");
}

#[trial]
fn a_result_list_is_capped_at_the_limit_and_keeps_the_active_result_in_the_last_row() {
    let entries: Vec<HelpEntry> = (0..60).map(|n| entry(&format!("cap{n}"), &format!("Alpha {n:02}"))).collect();
    let mut rig = rig(entries.clone(), Some(Vec::new()), false, |_| ());
    // Room for every listed row in the capped box: the list builds only the rows in view.
    rig.fixture.room(Vec2::new(800.0, 4000.0)).settle();
    rig.fixture.type_text("alpha").settle();
    assert_eq!(names(&rig.fixture).len(), 50, "sixty matches list fifty");

    // Up wraps to the last row, which is the active result.
    rig.fixture.key(Key::ArrowUp, Modifiers::NONE).settle();
    let before = names(&rig.fixture);
    let active = before.last().expect("a last row").clone();
    let listed = |entry: &HelpEntry| before.iter().any(|name| name.starts_with(entry.label().as_str()));

    // Recent picks rank ahead of equal matches: eight results that were past the cap now rank above the active one.
    let ahead: Vec<&HelpEntry> = entries.iter().filter(|entry| !listed(entry)).take(8).collect();
    *rig.recents.borrow_mut() = ahead.iter().map(|entry| entry.command().clone()).collect();
    rig.fixture.settle();
    let after = names(&rig.fixture);
    assert_eq!(after.len(), 50, "the list stays at the cap: {after:?}");
    assert_eq!(after.last(), Some(&active), "the active result keeps the last row when better matches push it past the cap");
    assert!(ahead.iter().any(|entry| after.iter().any(|name| name.starts_with(entry.label().as_str()))), "the better matches are listed above it");

    rig.fixture.key(Key::Enter, Modifiers::NONE).settle();
    let command = rig.picked.borrow().clone().expect("Enter picked the active result");
    let picked = entries.iter().find(|entry| *entry.command() == command).expect("a listed entry");
    assert!(active.starts_with(picked.label().as_str()), "the pick is the active result: {active} / {}", picked.label().as_str());
}

#[trial]
fn recents_keep_twenty_and_the_empty_query_lists_the_newest_eight_that_have_an_entry() {
    let trees = ["Alder", "Birch", "Cedar", "Dogwood", "Elm", "Fir", "Ginkgo", "Hazel", "Ironwood", "Juniper", "Larch", "Maple"];
    let entries: Vec<HelpEntry> = trees.iter().map(|tree| entry(tree, tree)).collect();
    let ghost = |n: usize| CommandRef::new(format!("paletteTrial.ghost{n}"));
    // A command with no entry first, every entry, then a dozen more commands with none: 25 in all.
    let mut recents = vec![ghost(0)];
    recents.extend(entries.iter().map(|entry| entry.command().clone()));
    recents.extend((1..=12).map(ghost));
    let mut rig = rig(entries.clone(), Some(recents), false, |_| ());
    rig.fixture.settle();

    rig.fixture.type_text("Fir").settle();
    rig.fixture.key(Key::Enter, Modifiers::NONE).settle();
    let fir = entries[5].command().clone();
    assert_eq!(*rig.picked.borrow(), Some(fir.clone()), "Enter picked Fir");
    let kept = rig.recents.borrow().clone();
    assert_eq!(kept.first(), Some(&fir), "a pick goes first");
    assert_eq!(kept.get(1), Some(&ghost(0)), "a command with no entry keeps its place");
    assert_eq!(kept.len(), 20, "twenty are kept");
    assert_eq!(kept.iter().filter(|command| **command == fir).count(), 1, "a pick is in the list once");

    rig.open.set(true);
    rig.fixture.settle();
    let listed = names(&rig.fixture);
    let expected: Vec<&str> = kept
        .iter()
        .filter_map(|command| entries.iter().find(|entry| entry.command() == command))
        .map(|entry| entry.label().as_str())
        .take(8)
        .collect();
    assert_eq!(listed.len(), 8, "the empty query lists eight: {listed:?}");
    assert!(
        listed.iter().zip(&expected).all(|(name, label)| name.starts_with(label)),
        "the newest recents that have an entry, newest first: {listed:?} against {expected:?}"
    );
}

#[trial]
fn a_press_outside_closes_the_palette() {
    let clicks = Rc::new(Cell::new(0));
    let shown = Rc::new(Cell::new(egui::Rect::NOTHING));
    let (counted, placed) = (clicks.clone(), shown.clone());
    let entries = vec![HelpEntry::new(TrialCommand::Rotate, "Rotate")];
    let mut rig = rig(entries, None, false, move |ui| {
        let response = Button::new("Below").show(ui);
        placed.set(response.rect);
        if clicked(&response) {
            counted.set(counted.get() + 1);
        }
    });
    rig.fixture.settle();
    assert!(rig.open.get(), "the palette starts open");
    // What a modal layer covers is hidden from assistive technology, so the press goes where the button is shown.
    let below = shown.get();
    assert!(below.is_positive(), "the button under the palette");
    rig.fixture.click_at(below.center()).settle();
    assert!(!rig.open.get(), "a press outside closed the palette");
    assert_eq!(clicks.get(), 0, "the press that closes the palette presses nothing under it");
    rig.fixture.click_at(below.center()).settle();
    assert_eq!(clicks.get(), 1, "with the palette closed, the same press reaches the window below");
}

#[trial]
fn the_footer_says_why_the_active_row_is_off_or_how_many_results_there_are() {
    let entries = vec![
        HelpEntry::new(TrialCommand::Rotate, "Rotate"),
        HelpEntry::new(TrialCommand::Zoom, "Rotation"),
        HelpEntry::new(TrialCommand::Flip, "Flip"),
        HelpEntry::new(TrialCommand::Crop, "Crop"),
    ];
    let (mut fixture, ..) = palette(entries, false);
    let why = "Needs a selection";
    fixture.command_state(TrialCommand::Crop, CommandState::new().enabled(false).hint(why));
    fixture.settle();

    fixture.type_text("crop").settle();
    assert!(disabled(&fixture, "Crop"), "the active row is off");
    assert_eq!(painted(&fixture, why), 1, "the footer gives the command's hint while the active row is off");

    // The count follows the rows: digits stand in the footer only, as no label has one.
    fixture.key(Key::Escape, Modifiers::NONE).type_text("rotat").settle();
    let many = names(&fixture).len();
    fixture.key(Key::Escape, Modifiers::NONE).type_text("flip").settle();
    let few = names(&fixture).len();
    assert_ne!(many, few, "the two queries match different numbers of commands");
    assert_eq!(painted(&fixture, why), 0, "the hint goes with the off row");
    let counted = |n: usize| fixture.texts().iter().any(|text| text.text.contains(&n.to_string()));
    assert!(counted(few), "the footer counts {few} results: {:?}", fixture.texts());
    assert!(!counted(many), "the count of the earlier query is gone");

    let before: Vec<String> = fixture.texts().iter().map(|text| text.text.clone()).collect();
    fixture.key(Key::Escape, Modifiers::NONE).type_text("qqzx").settle();
    assert!(names(&fixture).is_empty(), "nothing matches");
    let said = fixture.texts().iter().any(|text| text.text != "qqzx" && !before.contains(&text.text));
    assert!(said, "the footer says that nothing matches: {:?}", fixture.texts());
}

#[trial]
fn the_active_row_marks_its_shown_control_and_a_hidden_home_goes_to_the_footer() {
    let entries = vec![
        HelpEntry::new(TrialCommand::Flip, "Flip"),
        HelpEntry::new(TrialCommand::Crop, "Crop").with_home("Toolbox"),
        HelpEntry::new(TrialCommand::Rotate, "Rotate"),
    ];
    // Flip is held by a rect in the corner, the way a menu title holds its commands; Rotate has a bound button.
    let mut rig = rig(entries, Some(vec![TrialCommand::Flip.into()]), false, |ui| {
        let corner = egui::Rect::from_min_size(ui.max_rect().min, Vec2::new(60.0, 20.0));
        commands::holds(ui.ctx(), ui.layer_id(), corner, &Arc::from([CommandRef::from(TrialCommand::Flip)]), Label::from("Rail slot"));
        ui.add_space(24.0);
        Button::command(TrialCommand::Rotate).show(ui);
    });
    rig.fixture.room(Vec2::new(1000.0, 600.0));
    rig.fixture.settle();
    assert_eq!(painted(&rig.fixture, "Rail slot"), 1, "the box beside the control names it");
    assert_eq!(painted(&rig.fixture, "Toolbox"), 0, "a command in view has no home line");

    // Rotate has a button in view: the box shows its label beside it, over the button's own and the row's.
    *rig.recents.borrow_mut() = vec![TrialCommand::Rotate.into()];
    rig.fixture.settle();
    assert_eq!(painted(&rig.fixture, "Rail slot"), 0, "the box follows the active row");
    assert!(painted(&rig.fixture, "Rotate") >= 3, "the button, the row and the box paint the label");

    // Crop is shown nowhere: its home stands in the row and the footer.
    *rig.recents.borrow_mut() = vec![TrialCommand::Crop.into()];
    rig.fixture.settle();
    assert_eq!(painted(&rig.fixture, "Toolbox"), 2, "the footer names the home of a command shown nowhere");
}

/// Enter on a query whose first match is disabled runs nothing, though an enabled match follows it: the first match is
/// the active row, the one the footer explains, and the output names it as refused so an app can close and say why.
/// Guards against an active row that skipped the disabled first match, so Enter ran the match after it.
#[trial]
fn enter_on_a_disabled_first_match_runs_nothing() {
    let entries = vec![HelpEntry::new(EditCommands::Undo, "Undo").with_path(["Edit"]), HelpEntry::new(TrialCommand::Rotate, "Undo Rotation")];
    let Rig { mut fixture, open, picked, refused, .. } = rig(entries, None, false, |_| ());
    fixture.command_state(EditCommands::Undo, CommandState::new().enabled(false));
    fixture.settle();
    fixture.type_text("undo").settle();
    let listed = rows(&fixture);
    assert!(listed.len() == 2 && listed[0].0.starts_with("Undo") && listed[0].1 && !listed[1].1, "the disabled Undo matches first: {listed:?}");
    let _ = take_output(fixture.ctx());
    fixture.key(Key::Enter, Modifiers::NONE).settle();
    assert_eq!(*picked.borrow(), None, "Enter on the disabled first match picks nothing");
    assert_eq!(*refused.borrow(), Some(CommandRef::from(EditCommands::Undo)), "the output names the refused command");
    assert!(open.get(), "the palette stays open");
    assert!(take_output(fixture.ctx()).fired.is_empty(), "nothing ran");
}

/// The dialog face is a steady, readable width: over short labels it opens at least the palette's least width, typing a
/// query that drops the widest rows leaves its width as it was, and in a narrow window it keeps to its share of it,
/// where a least width wider than that share gives way to it. The search field and the rows span the box's inner
/// width at either width. Guards against a box as wide as its widest row, which opened narrow and jumped as the results
/// changed, and against a field and rows left at the widest row's width, in the start half of the wider box.
#[trial]
fn the_dialog_face_keeps_a_readable_width_while_the_query_changes_its_rows() {
    let entries = || vec![entry("cut", "Cut"), entry("copy", "Copy"), entry("paste", "Paste"), entry("pasteInside", "Paste Inside")];
    // A rig whose palette has the least width `role` (the default when `None`), and that width in its tokens.
    let rigged = |role: Option<LeastWidth>| {
        let least = Rc::new(Cell::new(0.0_f32));
        let read = least.clone();
        let points = move |ui: &mut Ui| {
            read.set(role.unwrap_or(LeastWidth::Palette).points(craft_ui::runtime::env::Env::of(ui).tokens.tokens()));
        };
        (rig_least(entries(), None, false, role, points), least)
    };
    let (mut rig, least) = rigged(None);
    let width = |fixture: &Fixture| fixture.by_role(Role::DIALOG).first().expect("the palette's box shows").rect.width();
    // The field and every row run from the box's start, less its padding, to its end, less the same padding.
    let spans = |fixture: &Fixture, when: &str| {
        let frame = fixture.by_role(Role::DIALOG).first().expect("the palette's box shows").rect;
        let field = fixture.by_role(Role::TEXT_INPUT).first().expect("the search field shows").rect;
        let pad = field.left() - frame.left();
        assert!(pad >= 0.0 && pad < frame.width() / 10.0, "{when}: the field starts inside the box's padding: {field:?} in {frame:?}");
        assert!(
            (frame.right() - field.right() - pad).abs() <= 1.0,
            "{when}: the field spans the box's inner width: {field:?} in {frame:?}; {}",
            laid_out(fixture)
        );
        let listed = fixture.by_role(Role::LIST_BOX_OPTION);
        assert!(!listed.is_empty(), "{when}: the box lists rows");
        for row in listed {
            let row = row.rect;
            assert!(
                (row.left() - field.left()).abs() <= 1.0 && (row.right() - field.right()).abs() <= 1.0,
                "{when}: a row spans the box's inner width, as the field does: {row:?} under {field:?} in {frame:?}; {}",
                laid_out(fixture)
            );
        }
    };
    rig.fixture.room(Vec2::new(1400.0, 900.0)).settle();
    let opened = width(&rig.fixture);
    assert!(opened >= least.get(), "short labels open the box at its least width: {opened} against {}", least.get());
    spans(&rig.fixture, "opened");

    rig.fixture.type_text("cut").settle();
    assert_eq!(names(&rig.fixture).len(), 1, "the query lists one short row: {:?}", names(&rig.fixture));
    let typed = width(&rig.fixture);
    assert!((typed - opened).abs() <= 0.5, "the box keeps its width as the rows change: {typed} against {opened}");
    spans(&rig.fixture, "typed");

    // The box's share is of the window, and a fixture's window is never narrower than 800 points, whatever the room
    // (`Frames::screen`): the share is read from the window the layer shows in, not from the room.
    let narrow = Vec2::new(400.0, 900.0);
    rig.fixture.room(narrow).settle();
    let window = rig.fixture.ctx().content_rect().width();
    let kept = width(&rig.fixture);
    assert!(kept <= window * 0.6 + 0.5, "a narrow window keeps the box to its share: {kept} in {window}");

    // That share is wider than the palette's least width, which the box keeps there; a least width wider than the
    // share gives way to it.
    let (mut wide, least) = rigged(Some(LeastWidth::WideDialog));
    wide.fixture.room(narrow).settle();
    let window = wide.fixture.ctx().content_rect().width();
    assert!(least.get() > window * 0.6, "the wide least width {} is wider than the share of {window}", least.get());
    let kept = width(&wide.fixture);
    assert!(kept <= window * 0.6 + 0.5, "a least width wider than the share gives way to it: {kept} in {window}");
}

/// The dialog face's top edge and its field hold still while a query changes how many rows it lists: the box is
/// centered across the window with its top 15% of the window's height down, and only its bottom edge moves. Guards
/// against a box centered on both axes, whose field jumped up and down with each query.
#[trial]
fn the_dialog_face_keeps_its_top_and_field_in_place_while_the_query_changes_its_rows() {
    let entries = ["Cut", "Copy", "Paste", "Paste Inside", "Delete", "Duplicate", "Group", "Ungroup", "Lock", "Unlock", "Hide", "Show"]
        .iter()
        .map(|label| entry(&label.to_lowercase().replace(' ', ""), label))
        .collect();
    let (mut fixture, _open, _picked) = palette(entries, false);
    fixture.room(Vec2::new(1400.0, 900.0)).settle();
    let placed = |fixture: &Fixture| {
        let frame = fixture.by_role(Role::DIALOG).first().expect("the palette's box shows").rect;
        let field = fixture.by_role(Role::TEXT_INPUT).first().expect("the search field shows").rect;
        (frame, field)
    };
    let (opened, opened_field) = placed(&fixture);
    let window = layer_room(fixture.ctx());
    assert!((opened.center().x - window.center().x).abs() <= 1.0, "the box is centered across the window: {opened:?} in {window:?}");
    assert!(
        (opened.top() - (window.top() + window.height() * 0.15)).abs() <= 1.0,
        "the box's top is 15% of the window's height down: {opened:?} in {window:?}"
    );

    fixture.type_text("cut").settle();
    assert_eq!(names(&fixture).len(), 1, "the query lists one row: {:?}", names(&fixture));
    let (typed, typed_field) = placed(&fixture);
    assert!(typed.height() < opened.height() - 1.0, "one row makes a shorter box: {typed:?} against {opened:?}");
    assert!((typed.top() - opened.top()).abs() <= 0.5, "the box's top stays put: {typed:?} against {opened:?}");
    assert!((typed_field.top() - opened_field.top()).abs() <= 0.5, "the field stays put: {typed_field:?} against {opened_field:?}");
}

/// The palette's box takes its width from its own size, `size.palette.width`: an app that shortens its dialogs'
/// paragraph line (`size.dialog.wrap`, FilmCraft's 300) keeps its palette as wide as it was. Guards against the box
/// reading the paragraph line, which narrowed the palette with every app that shortened its paragraphs.
#[trial]
fn the_palette_width_follows_its_own_size_not_the_paragraph_line() {
    let width = |overrides: &[(&str, f32)]| {
        let mut sizes = craft_theme::AppSizes::default();
        for (path, value) in overrides {
            sizes.all.insert((*path).to_owned(), craft_theme::SizeValue::Number(*value));
        }
        let mut root = craft_ui::runtime::env::RootEnv::default();
        root.sizes = Arc::new(sizes);
        let Rig { mut fixture, .. } = rig(vec![entry("cut", "Cut"), entry("copy", "Copy")], None, false, |_| ());
        fixture.root(root).room(Vec2::new(1600.0, 900.0)).settle();
        fixture.by_role(Role::DIALOG).first().expect("the palette's box shows").rect.width()
    };
    let standard = width(&[]);
    let short_paragraphs = width(&[("size.dialog.wrap", 300.0)]);
    let wider = width(&[("size.palette.width", 640.0)]);
    assert!((short_paragraphs - standard).abs() <= 0.5, "a shorter paragraph line leaves the palette's width: {standard} then {short_paragraphs}");
    assert!(wider > standard + 100.0, "a wider palette size widens the box: {standard} then {wider}");
}

/// The docked face leaves the focus with the window and lists nothing until the user types; a pick closes it, takes the
/// focus off the field and runs the command, and the query is there again at the next opening.
#[trial]
fn the_docked_face_takes_no_focus_lists_only_matches_and_keeps_its_query() {
    let (mut fixture, open, picked, _) = faced(PaletteFace::Docked, trial_entries(), None, None, true);
    fixture.settle();
    assert!(fixture.by_role(Role::DIALOG).is_empty(), "no layer opens");
    assert_eq!(egui_focused(fixture.ctx()), None, "opening leaves the focus where it was");
    assert!(rows(&fixture).is_empty(), "an empty query lists nothing");

    let field = fixture.by_role(Role::TEXT_INPUT)[0].rect.center();
    fixture.click_at(field).settle();
    fixture.type_text("Flip").settle();
    assert!(rows(&fixture)[0].0.starts_with("Flip"));
    let _ = take_output(fixture.ctx());
    fixture.key(Key::Enter, Modifiers::NONE).settle();
    assert_eq!(*picked.borrow(), Some(CommandRef::from(TrialCommand::Flip)));
    assert!(!open.get(), "the pick closed the panel");
    assert_eq!(egui_focused(fixture.ctx()), None, "the field gave the focus up");
    let fired = take_output(fixture.ctx()).fired;
    assert_eq!(fired.iter().filter(|fired| fired.command == CommandRef::from(TrialCommand::Flip)).count(), 1, "it ran once: {fired:?}");

    open.set(true);
    fixture.settle();
    assert!(rows(&fixture)[0].0.starts_with("Flip"), "the query came back with its match");
}

/// With the caret in the docked search field, an edit command the user picks reaches the window, not the field: it comes
/// out as the app's command, and the rows follow the app's states rather than the field's selection. Guards against the
/// docked face firing while the field still holds the focus, which gave the command to the search text.
#[trial]
fn the_docked_face_sends_a_picked_edit_command_to_the_window_not_its_search_field() {
    let entries = vec![
        HelpEntry::new(EditCommands::Undo, "Undo").with_path(["Edit"]),
        HelpEntry::new(EditCommands::SelectAll, "Select All").with_path(["Edit"]),
        HelpEntry::new(EditCommands::Copy, "Copy").with_path(["Edit"]),
    ];
    let (mut fixture, open, picked, _) = faced(PaletteFace::Docked, entries, None, None, true);
    for command in [EditCommands::SelectAll, EditCommands::Copy] {
        fixture.command_state(command, CommandState::new());
    }
    fixture.command_state(EditCommands::Undo, CommandState::new().enabled(false));
    fixture.settle();
    let field = fixture.by_role(Role::TEXT_INPUT)[0].rect.center();

    // The field holds the caret and no selection: Copy is the app's to enable. Once the user has typed, the field has an
    // undo step of its own, so an Undo the app disabled lists disabled only when the rows follow the app, not the field.
    fixture.click_at(field).settle();
    fixture.type_text("copy").settle();
    assert!(!disabled(&fixture, "Copy"), "an app-enabled Copy lists enabled while the field has no selection");
    fixture.key(Key::A, Modifiers::COMMAND).settle();
    fixture.type_text("undo").settle();
    assert!(disabled(&fixture, "Undo"), "an app-disabled Undo lists disabled after typing");
    fixture.command_state(EditCommands::Undo, CommandState::new());
    fixture.settle();

    for (query, label, command) in [("undo", "Undo", EditCommands::Undo), ("select all", "Select All", EditCommands::SelectAll)] {
        open.set(true);
        fixture.settle();
        fixture.click_at(field).settle();
        fixture.key(Key::A, Modifiers::COMMAND).settle();
        fixture.type_text(query).settle();
        assert!(rows(&fixture)[0].0.starts_with(label), "the query lists {label} first: {:?}", rows(&fixture));
        let _ = take_output(fixture.ctx());
        fixture.key(Key::Enter, Modifiers::NONE).settle();
        assert_eq!(*picked.borrow(), Some(CommandRef::from(command)));
        assert!(!open.get(), "the pick closed the panel");
        let fired = take_output(fixture.ctx()).fired;
        assert_eq!(fired.iter().filter(|fired| fired.command == CommandRef::from(command)).count(), 1, "{label} reached the window once: {fired:?}");
    }
}

/// A click on a docked result keeps the focus where it was. With another editor holding it, the pick leaves it there:
/// the palette gives up only its own search field's focus. Guards against the pick surrendering whichever widget has it.
#[trial]
fn a_docked_pick_leaves_the_focus_with_another_editor() {
    let open = Rc::new(Cell::new(true));
    let note = Rc::new(RefCell::new(String::new()));
    let (shown_open, shown_note) = (open.clone(), note.clone());
    let entries = trial_entries();
    let mut fixture = Fixture::new(move |ui| {
        craft_ui::text::TextField::new("Note", Bind::bound(&mut *shown_note.borrow_mut())).show(ui);
        let mut is_open = shown_open.get();
        let env = craft_ui::runtime::env::Env::of(ui);
        let view = env.view();
        let index = SearchIndex::new(&view, &entries, &Synonyms::of(&view.words::<SearchWords>()));
        let _ = CommandPalette::new("Commands", &entries, &index, Bind::bound(&mut is_open)).face(PaletteFace::Docked).show(ui);
        shown_open.set(is_open);
    });
    fixture.settle();
    let fields = fixture.by_role(Role::TEXT_INPUT);
    let (editor, search) = (fields[0].rect.center(), fields[1].rect.center());
    fixture.click_at(search).settle();
    fixture.type_text("Flip").settle();
    fixture.click_at(editor).settle();
    let editing = egui_focused(fixture.ctx());
    assert!(editing.is_some(), "the click put the focus in the editor");
    let _ = take_output(fixture.ctx());

    let row = fixture.by_role(Role::LIST_BOX_OPTION)[0].rect.center();
    fixture.click_at(row).settle();
    assert!(!open.get(), "the click picked the result");
    assert_eq!(egui_focused(fixture.ctx()), editing, "the editor kept the focus");
    let fired = take_output(fixture.ctx()).fired;
    assert_eq!(fired.iter().filter(|fired| fired.command == CommandRef::from(TrialCommand::Flip)).count(), 1, "it ran once: {fired:?}");
}

/// A docked palette whose suggestions name no entry lists nothing for an empty query, and an empty query forgets the
/// row the user was on, so the same query typed again starts at its first result. Guards against the usual first-entries
/// list under an empty query, and against Enter picking the previous query's row.
#[trial]
fn the_docked_face_lists_no_unrelated_commands_and_starts_a_repeated_query_at_its_first_result() {
    let unknown = (Label::from("Suggested"), vec![CommandRef::from(EditCommands::Paste)]);
    let (mut fixture, ..) = faced(PaletteFace::Docked, trial_entries(), Some(unknown), None, true);
    fixture.settle();
    assert!(rows(&fixture).is_empty(), "suggestions that name no entry list nothing: {:?}", rows(&fixture));

    let (mut fixture, open, picked, _) = faced(PaletteFace::Docked, trial_entries(), None, None, true);
    fixture.settle();
    let field = fixture.by_role(Role::TEXT_INPUT)[0].rect.center();
    fixture.click_at(field).settle();
    fixture.type_text("r").settle();
    let first = rows(&fixture)[0].0.clone();
    assert!(rows(&fixture).len() >= 2, "the query lists more than one result: {:?}", rows(&fixture));
    fixture.key(Key::ArrowDown, Modifiers::NONE).settle();
    // The first Escape hides the results, the second clears the query.
    fixture.key(Key::Escape, Modifiers::NONE).settle();
    fixture.key(Key::Escape, Modifiers::NONE).settle();
    assert!(rows(&fixture).is_empty(), "the cleared query lists nothing: {:?}", rows(&fixture));
    fixture.type_text("r").settle();
    assert_eq!(rows(&fixture)[0].0, first);
    fixture.key(Key::Enter, Modifiers::NONE).settle();
    assert!(!open.get(), "the pick closed the panel");
    let picked = picked.borrow().clone().expect("Enter picked a command");
    assert!(
        first.starts_with(if picked == CommandRef::from(TrialCommand::Rotate) { "Rotate" } else { "Crop" }),
        "the first result {first} was picked, not {picked:?}"
    );
}

/// Escape in the docked face's field hides the results, then clears the query, then does nothing; the field keeps the
/// focus and each step is announced. Hidden results cannot be run, and Down shows them again (storytold/photocraft#26539).
#[trial]
fn escape_in_the_docked_face_hides_the_results_then_clears_the_query() {
    let BoundRig { mut fixture, open, state, picked, .. } = bound_rig(PaletteFace::Docked, false);
    fixture.settle();
    let field = fixture.by_role(Role::TEXT_INPUT)[0].rect.center();
    fixture.click_at(field).settle();
    let focused = egui_focused(fixture.ctx());
    assert!(focused.is_some());
    let start = rows(&fixture).len();
    fixture.type_text("Bravo").settle();
    let _ = take_output(fixture.ctx());
    // Presses `key` and returns how many rows are listed after it, the query and what was announced.
    let mut press = |key: Key| {
        fixture.key(key, Modifiers::NONE).settle();
        assert_eq!(egui_focused(fixture.ctx()), focused, "{key:?} leaves the focus in the field");
        (rows(&fixture).len(), state.borrow().query.clone(), take_output(fixture.ctx()).announcements)
    };
    let said = |announced: &[String], text: &str| announced.iter().any(|said| said.contains(text));

    let (listed, query, announced) = press(Key::Escape);
    assert_eq!((listed, query.as_str()), (0, "Bravo"));
    assert!(said(&announced, "Results hidden"), "{announced:?}");
    press(Key::Enter);
    assert!(picked.borrow().is_none(), "Enter runs no hidden row");
    let (listed, query, announced) = press(Key::ArrowDown);
    assert_eq!((listed, query.as_str()), (1, "Bravo"));
    assert!(said(&announced, "1 result"), "{announced:?}");

    press(Key::Escape);
    let (listed, query, announced) = press(Key::Escape);
    assert_eq!((listed, query.as_str()), (start, ""), "the start view is back");
    assert!(said(&announced, "Search cleared"), "{announced:?}");
    let (listed, query, announced) = press(Key::Escape);
    assert_eq!((listed, query.as_str(), announced.len()), (start, "", 0), "a further Escape does nothing");
    assert!(open.get(), "Escape never closes the panel");
}

/// Compact rows: at most as many matches as asked for, each with its innermost menu after the label and no chord; the
/// active row alone ends in its action word, and the pointer over another row does not make that one active.
#[trial]
fn compact_rows_name_the_innermost_menu_and_only_the_active_one_its_action() {
    let entries: Vec<HelpEntry> = (0..6)
        .map(|n| entry(&format!("levels{n}"), &format!("Levels {n}")).with_path(["Image", "Adjustments"]).with_action("Open"))
        .chain([entry("levelsTool", "Levels Tool").with_path(["Tool"]).with_home("").with_action("Select").with_tie_order(1)])
        .collect();
    let index = |ui: &Ui, entries: &[HelpEntry]| {
        let env = craft_ui::runtime::env::Env::of(ui);
        let view = env.view();
        SearchIndex::new(&view, entries, &Synonyms::of(&view.words::<SearchWords>()))
    };
    let mut fixture = Fixture::new(move |ui| {
        let index = index(ui, &entries);
        CommandPalette::new("Commands", &entries, &index, Bind::given(true)).compact_rows(4).show(ui);
    });
    fixture.settle();
    fixture.type_text("levels").settle();
    let listed = names(&fixture);
    assert_eq!(listed.len(), 4, "{listed:?}");
    assert_eq!(listed[0], "Levels 0 Adjustments");
    let opens = |fixture: &Fixture| {
        let tree = fixture.tree();
        fixture.by_role(Role::LIST_BOX_OPTION).iter().map(|row| tree.description_of(row.node).map(str::to_owned)).collect::<Vec<_>>()
    };
    let open = Some("Open".to_owned());
    assert_eq!(opens(&fixture), [open.clone(), None, None, None]);
    assert_eq!(painted(&fixture, "Open"), 1);

    let third = fixture.by_role(Role::LIST_BOX_OPTION)[2].rect.center();
    fixture.frame(vec![craft_ui::testing::pointer::moved(third)]).settle();
    assert_eq!(opens(&fixture), [open.clone(), None, None, None], "the pointer leaves the active row");
    fixture.key(Key::ArrowDown, Modifiers::NONE).settle();
    assert_eq!(opens(&fixture), [None, open, None, None]);

    fixture.type_text(" tool").settle();
    assert_eq!(names(&fixture), ["Levels Tool"], "an empty home shows no place");
    assert_eq!(painted(&fixture, "Select"), 1);
}

type Shared<T> = Rc<RefCell<T>>;

/// The docked face over five entries, with the "see all results" row at `place`.
fn see_all_rig(place: SeeAll) -> (Fixture, Shared<PaletteState>, Shared<Option<CommandRef>>) {
    let state = Rc::new(RefCell::new(PaletteState::default()));
    let picked = Rc::new(RefCell::new(None));
    let (shown_state, shown_picked) = (state.clone(), picked.clone());
    let entries: Vec<HelpEntry> = std::iter::once(HelpEntry::new(TrialCommand::Rotate, "Level 1"))
        .chain((2..=5).map(|n| entry(&format!("level{n}"), &format!("Level {n}"))))
        .map(|entry| entry.with_path(["Image", "Adjustments"]))
        .collect();
    let fixture = Fixture::new(move |ui| {
        let mut state = shown_state.borrow().clone();
        let env = craft_ui::runtime::env::Env::of(ui);
        let view = env.view();
        let index = SearchIndex::new(&view, &entries, &Synonyms::of(&view.words::<SearchWords>()));
        let palette = CommandPalette::new("Commands", &entries, &index, Bind::given(true)).face(PaletteFace::Docked).compact_rows(4);
        let out = palette.see_all(place).state(Bind::bound(&mut state)).show(ui);
        *shown_state.borrow_mut() = state;
        if out.picked.is_some() {
            *shown_picked.borrow_mut() = out.picked;
        }
    });
    (fixture, state, picked)
}

/// Enter runs the first row: the results view with the row first, the best match with it last. The view shows three
/// matches, then all of them, and Back goes one step at a time to the kept query without a list.
#[trial]
fn see_all_results_opens_a_view_that_back_leaves_step_by_step() {
    let (mut fixture, state, picked) = see_all_rig(SeeAll::First);
    let keys = ["Cmd+Shift+F1", "F2"];
    let mut overrides = craft_keymap::Overrides::new();
    assert!(overrides.insert(CommandRef::from(TrialCommand::Rotate).key(), keys.iter().map(|key| (*key).to_owned()).collect()));
    fixture.overrides(Arc::new(overrides)).settle();
    let field = fixture.by_role(Role::TEXT_INPUT)[0].rect.center();
    fixture.click_at(field).settle();
    fixture.type_text("level").settle();
    let focused = egui_focused(fixture.ctx());
    let listed = names(&fixture);
    assert_eq!((listed.len(), listed[0].as_str()), (5, "level - see all results"), "{listed:?}");
    fixture.key(Key::Enter, Modifiers::NONE).settle();
    assert!(picked.borrow().is_none(), "the row runs nothing");
    assert_eq!(state.borrow().view, PaletteView::Results);
    let cards = |fixture: &Fixture| fixture.by_role(Role::LIST_ITEM).len();
    assert_eq!(cards(&fixture), 3);
    let tree = fixture.tree();
    let row = fixture
        .by_role(Role::LIST_ITEM)
        .into_iter()
        .find(|row| tree.name_of(row.node).is_some_and(|name| name.starts_with("Level 1")))
        .expect("the Level 1 card")
        .node;
    let platform = craft_keymap::egui::platform(fixture.ctx());
    let spoken = keys.map(|key| craft_keymap::Chord::parse(key).expect("a chord").spoken(platform));
    assert_eq!(tree.shortcut_of(row), Some(spoken.join(", ").as_str()), "the card lists every shortcut");

    let press = |fixture: &mut Fixture, role: Role, name: &str| {
        let tree = fixture.tree();
        let at = fixture.by_role(role).iter().find(|node| tree.name_of(node.node) == Some(name)).unwrap_or_else(|| panic!("no {name}")).rect.center();
        fixture.click_at(at).settle();
    };
    press(&mut fixture, Role::LINK, "View all (5)");
    assert_eq!((state.borrow().view, cards(&fixture)), (PaletteView::AllResults, 5));
    assert!(egui_focused(fixture.ctx()).is_some(), "the focus did not go with the link");
    press(&mut fixture, Role::BUTTON, "Back");
    assert_eq!((state.borrow().view, cards(&fixture)), (PaletteView::Results, 3));
    press(&mut fixture, Role::BUTTON, "Back");
    assert_eq!((state.borrow().query.as_str(), rows(&fixture).len(), cards(&fixture)), ("level", 0, 0));
    assert_eq!(egui_focused(fixture.ctx()), focused, "the field has the focus again");

    let (mut fixture, state, picked) = see_all_rig(SeeAll::Last);
    fixture.settle();
    let field = fixture.by_role(Role::TEXT_INPUT)[0].rect.center();
    fixture.click_at(field).settle();
    fixture.type_text("level").settle();
    assert_eq!(names(&fixture).last().map(String::as_str), Some("level - see all results"));
    fixture.key(Key::Enter, Modifiers::NONE).settle();
    assert_eq!(state.borrow().view, PaletteView::Suggestions);
    assert!(picked.borrow().is_some(), "the best match ran");
}

/// A query that matches nothing says so in the list, without a row for results there are none of, and Enter stays there
/// (storytold/craft-libs#11539).
#[trial]
fn a_query_with_no_matches_lists_no_see_all_results_row() {
    for place in [SeeAll::First, SeeAll::Last] {
        let (mut fixture, state, picked) = see_all_rig(place);
        fixture.settle();
        let field = fixture.by_role(Role::TEXT_INPUT)[0].rect.center();
        fixture.click_at(field).settle();
        fixture.type_text("xyz").settle();
        assert_eq!(names(&fixture), Vec::<String>::new(), "{place:?}");
        assert_eq!(painted(&fixture, "No matching commands"), 1, "{place:?}");
        fixture.key(Key::Enter, Modifiers::NONE).settle();
        assert_eq!((state.borrow().view, picked.borrow().is_none()), (PaletteView::Suggestions, true), "{place:?}");
    }
}

/// The palette names the command under the pointer, a disabled one too, for a host that shows where it lives
/// (storytold/photocraft#26896).
#[trial]
fn the_output_names_the_command_under_the_pointer() {
    let hovered = Rc::new(RefCell::new(None));
    let seen = hovered.clone();
    let mut fixture = Fixture::new(move |ui| {
        let entries = [HelpEntry::new(TrialCommand::Flip, "Turn over"), HelpEntry::new(EditCommands::Undo, "Turn back")];
        let env = craft_ui::runtime::env::Env::of(ui);
        let view = env.view();
        let index = SearchIndex::new(&view, &entries, &Synonyms::of(&view.words::<SearchWords>()));
        let palette = CommandPalette::new("Commands", &entries, &index, Bind::given(true)).face(PaletteFace::Docked);
        *seen.borrow_mut() = palette.show(ui).hovered;
    });
    fixture.command_state(EditCommands::Undo, CommandState::new().enabled(false));
    fixture.settle();
    let field = fixture.by_role(Role::TEXT_INPUT)[0].rect.center();
    fixture.click_at(field).settle();
    fixture.type_text("turn").settle();
    assert_eq!(*hovered.borrow(), None);
    for (label, command) in [("Turn over", CommandRef::from(TrialCommand::Flip)), ("Turn back", EditCommands::Undo.into())] {
        let tree = fixture.tree();
        let row = fixture.by_role(Role::LIST_BOX_OPTION).into_iter().find(|row| tree.name_of(row.node).is_some_and(|name| name.starts_with(label)));
        let at = row.unwrap_or_else(|| panic!("no row {label}")).rect.center();
        fixture.frame(vec![craft_ui::testing::pointer::moved(at)]).settle();
        assert_eq!(*hovered.borrow(), Some(command));
    }
}
