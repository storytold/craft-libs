//! `NamedPresetRow`: F2 on the picker renames a user preset and nothing else; New… opens the name prompt; the Icons
//! style's Delete deletes only a user preset and its Save opens the prompt under the row.

use craft_theme::Variant;
use craft_ui::buttons::Button;
use craft_ui::contract::{Bind, Props as _, Role, ShowContainer as _, Sizing};
use craft_ui::dialog::Dialog;
use craft_ui::patterns::presets::{
    BuiltInMark, NameCheck, NamedPresetEvent, NamedPresetRow, NamedPresetStyle, PickerField, PresetError, PresetExport, PresetFileRequest,
    PresetFiles, PresetFns, PresetPicker, PresetRow, PresetSource, PresetState,
};
use craft_ui::popover::Popover;
use craft_ui::runtime::env::{RootEnv, with_env};
use craft_ui::sections::{DialogRole, FooterButton, Panel};
use craft_ui::testing::focus::AccessActionKind;
use craft_ui::testing::input::key_press;
use craft_ui::testing::{Fixture, trial};
use egui::{Event, ImeEvent, Key, Modifiers, Ui};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

const LINEAR: u32 = 1;
const MINE: u32 = 2;

struct Rig {
    fixture: Fixture,
    events: Rc<RefCell<Vec<NamedPresetEvent<u32>>>>,
}

/// A row in `style` on the preset `current`: Linear is built in, Mine is the user's.
fn rig(style: NamedPresetStyle, current: u32) -> Rig {
    let events = Rc::new(RefCell::new(Vec::new()));
    let seen = events.clone();
    let rows = PresetSource::new((), PresetFns::new(|_, _| vec![PresetRow::item(LINEAR, "Linear", 0), PresetRow::item(MINE, "Mine", 0)]));
    let mut value = Some(current);
    let mut state = PresetState::<u32>::new();
    let mut fixture = Fixture::new(move |ui| {
        let picker = PresetPicker::new("Contour", Bind::bound(&mut value), &rows, Bind::bound(&mut state));
        let files = PresetFiles::new("contours", "Contours", &["json"])
            .replace(true)
            .reveal_folder(true)
            .export(|_: Option<&u32>| Some(PresetExport::new("Contour.json", Vec::new())));
        let out = NamedPresetRow::new("Contour preset", picker)
            .style(style)
            .suggest_name("Contour 3")
            .built_in(|key| *key == LINEAR)
            .files(&files)
            .automation_key("contour")
            .show(ui);
        seen.borrow_mut().extend(out.events);
    });
    fixture.settle();
    Rig { fixture, events }
}

impl Rig {
    /// The name prompt's text, when the prompt is open.
    fn prompt(&self) -> Option<String> {
        let field = self.fixture.by_role(Role::TEXT_INPUT).into_iter().next()?;
        Some(self.fixture.tree().value_of(field.node).unwrap_or_default().to_owned())
    }
}

#[trial]
fn f2_on_the_picker_renames_a_user_preset_and_enter_reports_the_name() {
    let mut rig = rig(NamedPresetStyle::Buttons, MINE);
    assert_eq!(rig.prompt(), None, "the row opens without the prompt");
    rig.fixture.key(Key::Tab, Modifiers::NONE).settle();
    rig.fixture.key(Key::F2, Modifiers::NONE).settle();
    assert_eq!(rig.prompt().as_deref(), Some("Mine"), "F2 opened the prompt with the preset's name");
    rig.fixture.type_text("Ridge").settle();
    rig.fixture.key(Key::Enter, Modifiers::NONE).settle();
    let events = rig.events.borrow();
    assert!(
        events.iter().any(|event| matches!(event, NamedPresetEvent::Rename { key: MINE, text, .. } if text == "Ridge")),
        "Enter renamed the preset: {events:?}"
    );
}

/// Every style keys Save and Delete the same way, and the prompt's field and OK appear under the row's key once open.
/// The file entries shown on the row are keyed apart from Save (New…), each once.
#[trial]
fn a_keyed_row_names_save_delete_and_the_prompt_parts_in_every_style() {
    for style in [NamedPresetStyle::Buttons, NamedPresetStyle::Menu, NamedPresetStyle::Icons] {
        let mut rig = rig(style, MINE);
        assert!(rig.fixture.tree().find_key("contour.name").is_empty(), "{style:?}: no prompt before it opens");
        if style == NamedPresetStyle::Icons {
            for key in ["contour.save", "contour.delete"] {
                assert_eq!(rig.fixture.tree().find_key(key).len(), 1, "{style:?}: {key}");
            }
        }
        if style != NamedPresetStyle::Menu {
            for key in ["contour.save", "contour.import", "contour.replace", "contour.export", "contour.folder"] {
                assert_eq!(rig.fixture.tree().find_key(key).len(), 1, "{style:?}: {key} once");
            }
        }
        rig.fixture.key(Key::Tab, Modifiers::NONE).settle();
        rig.fixture.key(Key::F2, Modifiers::NONE).settle();
        for key in ["contour.name", "contour.ok"] {
            assert_eq!(rig.fixture.tree().find_key(key).len(), 1, "{style:?}: {key} once the prompt is open");
        }
    }
}

/// The prompt under an Icons row is a row of the panel: its commit stands plain beside the field. The prompt with
/// Cancel ends in the primary commit, as a dialog's footer does.
#[trial]
fn only_the_prompt_with_cancel_ends_in_a_primary_commit() {
    let primary = |style: NamedPresetStyle| {
        let mut rig = rig(style, MINE);
        rig.fixture.key(Key::Tab, Modifiers::NONE).settle();
        rig.fixture.key(Key::F2, Modifiers::NONE).settle();
        assert!(rig.prompt().is_some(), "{style:?}: F2 opened the prompt");
        rig.fixture.styles_of(std::any::type_name::<Button<'static>>()).iter().any(|style| style.variant == Variant::PRIMARY)
    };
    assert!(primary(NamedPresetStyle::Buttons), "the prompt with Cancel commits with a primary button");
    assert!(!primary(NamedPresetStyle::Icons), "the prompt under an Icons row commits with a plain button");
}

/// A row inside a modal dialog (a settings page) keeps its file entries: the modal gate leaves Load… enabled there,
/// and a click on it asks the host to open a file.
#[trial]
fn the_file_entries_of_a_row_inside_a_modal_dialog_stay_enabled() {
    let rows = PresetSource::new((), PresetFns::new(|_, _| vec![PresetRow::item(MINE, "Mine", 0)]));
    let mut value = Some(MINE);
    let mut state = PresetState::<u32>::new();
    let events: Rc<RefCell<Vec<NamedPresetEvent<u32>>>> = Rc::default();
    let seen = events.clone();
    let mut fixture = Fixture::new(move |ui| {
        let mut open = true;
        let _ = Dialog::new("Settings").opened(Bind::bound(&mut open)).buttons([FooterButton::new("OK", DialogRole::Accept)]).show(ui, |ui, _| {
            let picker = PresetPicker::new("Contour", Bind::bound(&mut value), &rows, Bind::bound(&mut state));
            let files = PresetFiles::new("contours", "Contours", &["json"]);
            let out = NamedPresetRow::new("Contour preset", picker).files(&files).automation_key("contour").show(ui);
            seen.borrow_mut().extend(out.events);
        });
    });
    fixture.room(egui::Vec2::new(900.0, 700.0)).settle();
    let import = fixture
        .tree()
        .find_key("contour.import")
        .into_iter()
        .next()
        .and_then(|node| fixture.target(node))
        .expect("the row's Load… inside the dialog");
    assert!(!fixture.tree().is_disabled_key(import.node), "Load… is enabled inside a modal dialog");
    fixture.click(&import).settle();
    let events = events.borrow();
    assert!(
        events.iter().any(|event| matches!(event, NamedPresetEvent::File(PresetFileRequest::Open { replace: false, .. }))),
        "Load… inside the dialog asks to open a file: {events:?}"
    );
}

/// An untagged scope names a built-in pick as a user preset's name is named, and still keeps it from being deleted;
/// the default scope tags it.
#[trial]
fn an_untagged_scope_names_a_built_in_pick_alone_and_keeps_it() {
    for mark in [BuiltInMark::Tagged, BuiltInMark::Untagged] {
        let rows = PresetSource::new((), PresetFns::new(|_, _| vec![PresetRow::item(LINEAR, "Linear", 0), PresetRow::item(MINE, "Mine", 0)]));
        let mut value = Some(LINEAR);
        let mut state = PresetState::<u32>::new();
        let mut fixture = Fixture::new(move |ui| {
            with_env(
                ui,
                |overrides| {
                    overrides.values.set(mark);
                },
                |ui| {
                    let picker = PresetPicker::new("Contour", Bind::bound(&mut value), &rows, Bind::bound(&mut state));
                    let _ = NamedPresetRow::new("Contour preset", picker).style(NamedPresetStyle::Icons).built_in(|key| *key == LINEAR).show(ui);
                },
            );
        });
        fixture.settle();
        let tagged = fixture.texts().iter().any(|painted| painted.text.contains("Linear") && painted.text.contains("built-in"));
        assert_eq!(tagged, mark == BuiltInMark::Tagged, "{mark:?}: the built-in pick's name");
        assert!(fixture.texts().iter().any(|painted| painted.text.contains("Linear")), "{mark:?}: the pick is named");
        let delete = fixture.by_label("Delete").expect("the Icons style shows Delete");
        assert!(fixture.tree().is_disabled_key(delete.node), "{mark:?}: a built-in preset is not deleted");
    }
}

#[trial]
fn f2_on_a_built_in_preset_opens_nothing() {
    let mut rig = rig(NamedPresetStyle::Menu, LINEAR);
    rig.fixture.key(Key::Tab, Modifiers::NONE).settle();
    rig.fixture.key(Key::F2, Modifiers::NONE).settle();
    assert_eq!(rig.prompt(), None, "a built-in preset has no rename");
}

#[trial]
fn the_new_button_opens_the_prompt_with_the_suggestion() {
    let mut rig = rig(NamedPresetStyle::Buttons, LINEAR);
    let new = rig.fixture.by_label("New…").expect("the Buttons style shows New…");
    rig.fixture.click(&new).settle();
    assert_eq!(rig.prompt().as_deref(), Some("Contour 3"), "New… opened the prompt with the suggested name");
}

#[trial]
fn an_icons_row_deletes_a_user_preset_and_keeps_a_built_in() {
    // A built-in preset, and a value that names no row, leave Delete disabled: a click reports nothing.
    for current in [LINEAR, 99] {
        let mut rig = rig(NamedPresetStyle::Icons, current);
        let delete = rig.fixture.by_label("Delete").expect("the Icons style shows Delete");
        assert!(rig.fixture.tree().is_disabled_key(delete.node), "Delete is disabled on preset {current}");
        rig.fixture.click(&delete).settle();
        let events = rig.events.borrow();
        assert!(!events.iter().any(|event| matches!(event, NamedPresetEvent::Delete(_))), "a disabled Delete deletes nothing: {events:?}");
    }

    let mut rig = rig(NamedPresetStyle::Icons, MINE);
    let delete = rig.fixture.by_label("Delete").expect("the Icons style shows Delete");
    assert!(!rig.fixture.tree().is_disabled_key(delete.node), "Delete is enabled on a user preset");
    rig.fixture.click(&delete).settle();
    {
        let events = rig.events.borrow();
        assert!(events.iter().any(|event| matches!(event, NamedPresetEvent::Delete(MINE))), "Delete reported the user preset: {events:?}");
    }

    assert_eq!(rig.prompt(), None, "the row opens without the prompt");
    let save = rig.fixture.by_label("Save as New Preset…").expect("the Icons style shows Save");
    rig.fixture.click(&save).settle();
    assert_eq!(rig.prompt().as_deref(), Some("Contour 3"), "Save opened the prompt with the suggested name");
    let field = rig.fixture.by_role(Role::TEXT_INPUT).into_iter().next().expect("the prompt's field");
    assert!(field.rect.top() >= save.rect.bottom(), "the prompt sits under the row: {:?} below {:?}", field.rect, save.rect);
}

/// The Icons style's prompt line holds the name field and its Save on one line: the field takes the room Save leaves,
/// not the whole line with Save set under it.
#[trial]
fn the_icons_prompt_keeps_its_field_and_save_on_one_line() {
    let mut rig = rig(NamedPresetStyle::Icons, MINE);
    let open = rig.fixture.by_label("Save as New Preset…").expect("the Icons style shows Save");
    rig.fixture.click(&open).settle();
    let field = rig.fixture.by_role(Role::TEXT_INPUT).into_iter().next().expect("the prompt's field");
    let commit = rig.fixture.by_label("Save").expect("the prompt's Save");
    assert!(
        commit.rect.top() < field.rect.bottom() && field.rect.top() < commit.rect.bottom(),
        "Save shares the field's line: {:?} beside {:?}",
        commit.rect,
        field.rect
    );
    assert!(field.rect.right() <= commit.rect.left(), "the field ends before Save: {:?} then {:?}", field.rect, commit.rect);
}

/// The keyed icons of an Icons row from the start edge, with the app's icon order `order`.
fn icon_order(order: craft_ui::patterns::presets::NamedPresetIconOrder) -> Vec<&'static str> {
    let mut rig = rig(NamedPresetStyle::Icons, MINE);
    rig.fixture.root_value(order).room(egui::Vec2::new(1200.0, 300.0)).settle();
    let mut keyed: Vec<(f32, &'static str)> = ["save", "delete", "import", "replace", "export", "folder"]
        .into_iter()
        .filter_map(|part| {
            let node = rig.fixture.tree().find_key(&format!("contour.{part}")).into_iter().next()?;
            Some((rig.fixture.target(node)?.rect.left(), part))
        })
        .collect();
    keyed.sort_by(|a, b| a.0.total_cmp(&b.0));
    keyed.into_iter().map(|(_, part)| part).collect()
}

/// An Icons row stands Delete after Save by default, and at the end under `NamedPresetIconOrder::DeleteLast`
/// (FilmCraft's Label Color Presets), after the file entries.
#[trial]
fn an_icons_row_can_stand_delete_last() {
    use craft_ui::patterns::presets::NamedPresetIconOrder;
    assert_eq!(icon_order(NamedPresetIconOrder::Standard), ["save", "delete", "import", "replace", "export", "folder"]);
    assert_eq!(icon_order(NamedPresetIconOrder::DeleteLast), ["save", "import", "replace", "export", "folder", "delete"]);
}

/// What a row stands in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Around {
    Panel,
    PanelInDialog,
    Dialog,
    ModelessDialog,
    Popup,
}

/// A row on the user's preset, what is around it and what it reported.
struct Placed {
    fixture: Fixture,
    /// Whether the dialog or the popup is open.
    open: Rc<Cell<bool>>,
    /// The name the host refuses.
    refused: Rc<Cell<Option<&'static str>>>,
    events: Rc<RefCell<Vec<NamedPresetEvent<u32>>>>,
}

fn placed(around: Around, style: NamedPresetStyle) -> Placed {
    let rows = PresetSource::new((), PresetFns::new(|_, _| vec![PresetRow::item(LINEAR, "Linear", 0), PresetRow::item(MINE, "Mine", 0)]));
    let mut value = Some(MINE);
    let mut state = PresetState::<u32>::new();
    let (open, refused, events) = (Rc::new(Cell::new(true)), Rc::new(Cell::new(None)), Rc::new(RefCell::new(Vec::new())));
    let (shown, refuses, seen) = (Rc::clone(&open), Rc::clone(&refused), Rc::clone(&events));
    let mut row = move |ui: &mut Ui| {
        let refused: Option<&'static str> = refuses.get();
        let check = move |typed: &str| (Some(typed) == refused).then_some(PresetError::InvalidName);
        let picker = PresetPicker::new("Contour", Bind::bound(&mut value), &rows, Bind::bound(&mut state)).field(PickerField::Name);
        let out = NamedPresetRow::new("Contour preset", picker)
            .style(style)
            .suggest_name("Contour 3")
            .check_name(NameCheck::of_host(&check))
            .automation_key("contour")
            .show(ui);
        seen.borrow_mut().extend(out.events);
    };
    let mut fixture = Fixture::new(move |ui| {
        let mut open = shown.get();
        if around == Around::Panel {
            let _ = Panel::new("Contours").show(ui, |ui, _| row(ui));
        } else if around == Around::Popup {
            let _ = Popover::new("Contours", Bind::bound(&mut open)).at_point(egui::Pos2::new(40.0, 40.0)).show(ui, |ui, _| row(ui));
        } else {
            let dialog = Dialog::new("Settings").opened(Bind::bound(&mut open)).buttons([FooterButton::new("Done", DialogRole::Accept)]);
            let dialog = if around == Around::ModelessDialog { dialog.modeless() } else { dialog };
            let _ = dialog.show(ui, |ui, _| {
                if around == Around::PanelInDialog {
                    let _ = Panel::new("Contours").sizing(Sizing::Content).show(ui, |ui, _| row(ui));
                } else {
                    row(ui);
                }
            });
        }
        shown.set(open);
    });
    fixture.room(egui::Vec2::new(900.0, 700.0)).settle();
    Placed { fixture, open, refused, events }
}

/// A row in `style` in a modal dialog, and whether the dialog is open.
fn in_dialog(style: NamedPresetStyle) -> (Rc<Cell<bool>>, Fixture) {
    let placed = placed(Around::Dialog, style);
    (placed.open, placed.fixture)
}

/// Gives the focus to the control named `label`.
fn focus(fixture: &mut Fixture, label: &str) {
    let target = fixture.by_label(label).unwrap_or_else(|| panic!("{label} is shown"));
    fixture.access(AccessActionKind::Focus, &target).settle();
}

/// Text fields give up the focus on Escape, or keep it.
fn escape_leaves_fields(fixture: &mut Fixture, leaves: bool) {
    let mut root = RootEnv::new();
    root.escape_leaves_fields = leaves;
    fixture.root(root).settle();
}

/// Whether the prompt is open.
fn prompts(fixture: &Fixture) -> bool {
    !fixture.tree().find_key("contour.name").is_empty()
}

/// In every style, for New and for Rename: Escape closes the prompt alone and the opener has the focus back, and the next
/// Escape closes the dialog.
#[trial]
fn escape_in_the_prompt_leaves_the_dialog_open_and_the_focus_on_the_opener() {
    for style in [NamedPresetStyle::Buttons, NamedPresetStyle::Menu, NamedPresetStyle::Icons] {
        for renames in [false, true] {
            let (open, mut fixture) = in_dialog(style);
            let opener = match style {
                _ if renames => fixture.by_role(Role::COMBO_BOX).first().copied(),
                NamedPresetStyle::Buttons => fixture.by_label("New…"),
                NamedPresetStyle::Menu => fixture.by_label("Manage presets"),
                _ => fixture.by_label("Save as New Preset…"),
            };
            fixture.access(AccessActionKind::Focus, &opener.expect("the opener")).settle();
            let before = fixture.focused_stop();
            assert!(before.is_some(), "{style:?}: the opener has the focus");
            fixture.key(if renames { Key::F2 } else { Key::Enter }, Modifiers::NONE).settle();
            if style == NamedPresetStyle::Menu && !renames {
                let item = fixture.by_label("Save as New Preset…").expect("the menu's row");
                fixture.click(&item).settle();
            }
            assert!(prompts(&fixture), "{style:?}, renames {renames}: the prompt is open");
            assert_ne!(fixture.focused_stop(), before, "{style:?}, renames {renames}: on its field");
            fixture.type_text("Ridge").settle();
            fixture.key(Key::Escape, Modifiers::NONE).settle();
            assert!(!prompts(&fixture), "{style:?}, renames {renames}: Escape closed the prompt");
            assert!(open.get(), "{style:?}, renames {renames}: and not the dialog");
            assert_eq!(fixture.focused_stop(), before, "{style:?}, renames {renames}: the opener has the focus back");
            fixture.key(Key::Escape, Modifiers::NONE).settle();
            assert!(!open.get(), "{style:?}, renames {renames}: the next Escape closes the dialog");
        }
    }
}

/// A popup open over the prompt and an input method composing in its field have the Escape before the prompt, and with
/// the focus outside the prompt the Escape is the dialog's.
#[trial]
fn a_popup_a_composition_and_the_dialog_keep_their_escape_from_the_prompt() {
    let (open, mut fixture) = in_dialog(NamedPresetStyle::Buttons);
    let new = fixture.by_label("New…").expect("New…");
    fixture.click(&new).settle();
    let picker = fixture.by_role(Role::COMBO_BOX).first().copied().expect("the picker");
    fixture.click(&picker).settle();
    assert!(fixture.by_label("Linear").is_some(), "the list is open");
    fixture.key(Key::Escape, Modifiers::NONE).settle();
    assert!(fixture.by_label("Linear").is_none(), "Escape closed the list");
    assert!(prompts(&fixture) && open.get(), "and neither the prompt nor the dialog");

    let field = fixture.by_role(Role::TEXT_INPUT).first().copied().expect("the name field");
    fixture.click(&field).settle();
    fixture.frame(vec![Event::Ime(ImeEvent::Preedit { text: "k".to_owned(), active_range_chars: None })]);
    fixture.key(Key::Escape, Modifiers::NONE).settle();
    assert!(prompts(&fixture) && open.get(), "a composition's Escape leaves both open");

    let picker = fixture.by_role(Role::COMBO_BOX).first().copied().expect("the picker");
    fixture.access(AccessActionKind::Focus, &picker).settle();
    fixture.key(Key::Escape, Modifiers::NONE).settle();
    assert!(!open.get(), "an Escape on the picker closes the dialog");
}

/// Rename… run from the menu of the Menu style gives the focus back to the menu's button, not to the picker F2 is
/// pressed on.
#[trial]
fn escape_after_a_rename_from_the_menu_returns_to_the_menus_button() {
    let (open, mut fixture) = in_dialog(NamedPresetStyle::Menu);
    focus(&mut fixture, "Manage presets");
    let before = fixture.focused_stop();
    fixture.key(Key::Enter, Modifiers::NONE).settle();
    let rename = fixture.by_label("Rename…").expect("the menu's row");
    fixture.click(&rename).settle();
    assert!(prompts(&fixture), "Rename… opened the prompt");
    fixture.key(Key::Escape, Modifiers::NONE).settle();
    assert!(!prompts(&fixture) && open.get(), "Escape closed the prompt alone");
    assert!(before.is_some());
    assert_eq!(fixture.focused_stop(), before, "the menu's button has the focus back");
}

/// Escape on the prompt's field, typed in or not, and on its buttons closes the prompt alone. The opener has the focus
/// back where a dialog or a popup surrounds the row; in a panel nothing has it, so the next keys are the window's. Both
/// hold whether or not Escape takes the focus from text fields (`RootEnv::escape_leaves_fields`).
#[trial]
fn escape_gives_the_focus_back_in_a_dialog_or_a_popup_and_leaves_it_nowhere_in_a_panel() {
    for around in [Around::Panel, Around::PanelInDialog, Around::Dialog, Around::ModelessDialog, Around::Popup] {
        let Placed { mut fixture, open, events, .. } = placed(around, NamedPresetStyle::Buttons);
        for leaves in [false, true] {
            escape_leaves_fields(&mut fixture, leaves);
            for on in ["typed field", "untouched field", "OK", "Cancel"] {
                let case = format!("{around:?}, leaves {leaves}, {on}");
                focus(&mut fixture, "New…");
                let opener = fixture.focused_stop();
                assert!(opener.is_some(), "{case}: New… has the focus");
                fixture.key(Key::Enter, Modifiers::NONE).settle();
                assert!(prompts(&fixture), "{case}: the prompt is open");
                match on {
                    "typed field" => {
                        fixture.type_text("Ridge").settle();
                    }
                    "untouched field" => {}
                    button => focus(&mut fixture, button),
                }
                fixture.key(Key::Escape, Modifiers::NONE).settle();
                assert!(!prompts(&fixture), "{case}: Escape closed the prompt");
                assert!(open.get(), "{case}: and nothing around it");
                assert_eq!(fixture.focused_stop(), opener.filter(|_| around != Around::Panel), "{case}: what has the focus");
            }
        }
        assert!(events.borrow().is_empty(), "{around:?}: an Escape makes nothing: {:?}", events.borrow());
    }
}

/// Enter and Escape in one frame count in the order they were pressed: an Enter that commits closes the prompt before
/// the Escape, which is then the dialog's, and one after the Escape, or on a refused name, makes nothing.
#[trial]
fn enter_and_escape_in_one_frame_count_in_their_order() {
    const ENTER_FIRST: [Key; 2] = [Key::Enter, Key::Escape];
    const ESCAPE_FIRST: [Key; 2] = [Key::Escape, Key::Enter];
    for (around, leaves) in [(Around::Dialog, false), (Around::Panel, false), (Around::Panel, true)] {
        for (typed, on_ok, refused, keys, made) in [
            (None, false, None, ENTER_FIRST, Some("Contour 3")),
            (None, false, None, ESCAPE_FIRST, None),
            (Some("Ridge"), false, None, ENTER_FIRST, Some("Ridge")),
            (Some("Ridge"), false, None, ESCAPE_FIRST, None),
            (Some("Ridge"), false, Some("Ridge"), ENTER_FIRST, None),
            (Some("Ridge"), true, None, ENTER_FIRST, Some("Ridge")),
            (Some("Ridge"), true, None, ESCAPE_FIRST, None),
        ] {
            let case = format!("{around:?}, leaves {leaves}, typed {typed:?}, on OK {on_ok}, refused {refused:?}, {keys:?}");
            let mut row = placed(around, NamedPresetStyle::Buttons);
            escape_leaves_fields(&mut row.fixture, leaves);
            row.refused.set(refused);
            focus(&mut row.fixture, "New…");
            row.fixture.key(Key::Enter, Modifiers::NONE).settle();
            if let Some(typed) = typed {
                row.fixture.type_text(typed).settle();
            }
            if on_ok {
                focus(&mut row.fixture, "OK");
            }
            assert!(prompts(&row.fixture), "{case}: the prompt is open");
            row.fixture.frame(keys.map(|key| key_press(key, Modifiers::NONE)).to_vec()).settle();
            assert_eq!(created(&row.events), made.into_iter().collect::<Vec<_>>(), "{case}: the presets made");
            assert!(!prompts(&row.fixture), "{case}: the prompt is closed");
            assert_eq!(row.open.get(), around == Around::Panel || made.is_none(), "{case}: whether the dialog is open");
        }
    }
}

/// A field that gives up the focus on Escape doesn't read what was typed in the same frame: the Enter between them makes
/// no preset under the name from before the typing.
#[trial]
fn a_name_the_field_has_not_read_makes_no_preset_of_another_name() {
    let mut row = placed(Around::Panel, NamedPresetStyle::Buttons);
    escape_leaves_fields(&mut row.fixture, true);
    focus(&mut row.fixture, "New…");
    row.fixture.key(Key::Enter, Modifiers::NONE).settle();
    let keys = [Key::Enter, Key::Escape].map(|key| key_press(key, Modifiers::NONE));
    row.fixture.frame(std::iter::once(Event::Text("Ridge".to_owned())).chain(keys).collect()).settle();
    assert!(!created(&row.events).iter().any(|name| name == "Contour 3"), "{:?}", row.events.borrow());
}

/// The names of the presets the row asked to make.
fn created(events: &RefCell<Vec<NamedPresetEvent<u32>>>) -> Vec<String> {
    let name = |event: &NamedPresetEvent<u32>| match event {
        NamedPresetEvent::Create { name, .. } => Some(name.clone()),
        _ => None,
    };
    events.borrow().iter().filter_map(name).collect()
}
