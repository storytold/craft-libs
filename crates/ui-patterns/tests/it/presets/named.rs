//! `NamedPresetRow`: F2 on the picker renames a user preset and nothing else; New… opens the name prompt; the Icons
//! style's Delete deletes only a user preset and its Save opens the prompt under the row.

use craft_theme::Variant;
use craft_ui::buttons::Button;
use craft_ui::contract::{Bind, FieldLayout, Role, Show as _, ShowContainer as _};
use craft_ui::dialog::Dialog;
use craft_ui::layout_components::{Row, Stack};
use craft_ui::patterns::presets::{
    BuiltInMark, NameCheck, NamedPresetEvent, NamedPresetRow, NamedPresetStyle, PickerField, PresetError, PresetExport, PresetFileRequest,
    PresetFiles, PresetFns, PresetPicker, PresetRow, PresetSource, PresetState,
};
use craft_ui::runtime::env::{Scale, with_env};
use craft_ui::sections::{DialogRole, FooterButton};
use craft_ui::testing::input::key_press;
use craft_ui::testing::{Fixture, trial};
use egui::{Key, Modifiers, Rect, Vec2};
use std::cell::RefCell;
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

/// The rename prompt takes another case of the preset's own name unless another preset has it or the host refuses it for
/// another reason.
#[trial]
fn the_rename_prompt_checks_another_case_of_the_presets_own_name() {
    for (typed, other, renames) in [("MINE", "Ridge", true), ("MINE", "mine", false), ("mine", "mine", false), ("mINE", "Ridge", false)] {
        let events = Rc::new(RefCell::new(Vec::new()));
        let seen = events.clone();
        let (mut value, mut state) = (Some(MINE), PresetState::<u32>::new());
        let rows = PresetSource::new(other, PresetFns::new(|other: &&str, _| vec![PresetRow::item(MINE, "Mine", 0), PresetRow::item(3, *other, 0)]));
        let mut fixture = Fixture::new(move |ui| {
            let picker = PresetPicker::new("Contour", Bind::bound(&mut value), &rows, Bind::bound(&mut state));
            let check = NameCheck::new((), |_, name| match name {
                "mINE" => Some(PresetError::InvalidName),
                name => name.eq_ignore_ascii_case("mine").then_some(PresetError::NameTaken),
            });
            seen.borrow_mut().extend(NamedPresetRow::new("Contour preset", picker).check_name(check).show(ui).events);
        });
        fixture.settle();
        fixture.key(Key::Tab, Modifiers::NONE).settle();
        fixture.key(Key::F2, Modifiers::NONE).settle();
        fixture.type_text(typed).settle();
        fixture.key(Key::Enter, Modifiers::NONE).settle();
        let events = events.borrow();
        let renamed = matches!(events.as_slice(), [NamedPresetEvent::Rename { key: MINE, text, .. }] if text == typed);
        assert_eq!((renamed, events.len()), (renames, usize::from(renames)), "{typed} beside {other}: {events:?}");
    }
}

/// A rename prompt closes once its preset left the list, so it cannot rename a preset deleted from outside the row.
#[trial]
fn a_rename_prompt_closes_when_its_preset_leaves_the_list() {
    let gone = Rc::new(std::cell::Cell::new(false));
    let leaves = gone.clone();
    let mut value = Some(MINE);
    let mut state = PresetState::<u32>::new();
    let mut fixture = Fixture::new(move |ui| {
        let rows = PresetSource::new(
            leaves.get(),
            PresetFns::new(|gone: &bool, _| {
                let mut rows = vec![PresetRow::item(LINEAR, "Linear", 0)];
                if !gone {
                    rows.push(PresetRow::item(MINE, "Mine", 0));
                }
                rows
            }),
        );
        let picker = PresetPicker::new("Contour", Bind::bound(&mut value), &rows, Bind::bound(&mut state));
        let _ = NamedPresetRow::new("Contour preset", picker).built_in(|key| *key == LINEAR).show(ui);
    });
    fixture.settle();
    fixture.key(Key::Tab, Modifiers::NONE).settle();
    fixture.key(Key::F2, Modifiers::NONE).settle();
    assert_eq!(fixture.by_role(Role::TEXT_INPUT).len(), 1, "F2 opened the prompt");
    gone.set(true);
    fixture.idle(4);
    assert!(fixture.by_role(Role::TEXT_INPUT).is_empty(), "the prompt of the deleted preset closed");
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

const LONG_NAME: &str = "High Fidelity Photo of the Harbor";

/// A row in `style`, its label placed by `layout`, on a user preset with a long name, in the fixture's default room.
/// `files` adds the file entries.
fn long_named(style: NamedPresetStyle, layout: FieldLayout, files: bool) -> Fixture {
    let rows = PresetSource::new((), PresetFns::new(|_, _| vec![PresetRow::item(LINEAR, "Linear", 0), PresetRow::item(MINE, LONG_NAME, 0)]));
    let mut value = Some(MINE);
    let mut state = PresetState::<u32>::new();
    let mut fixture = Fixture::new(move |ui| {
        let picker = PresetPicker::new("Trace", Bind::bound(&mut value), &rows, Bind::bound(&mut state)).field(PickerField::Name);
        let entries = PresetFiles::new("trace", "Trace presets", &["json"])
            .replace(true)
            .reveal_folder(true)
            .export(|_: Option<&u32>| Some(PresetExport::new("Trace.json", Vec::new())));
        let row = NamedPresetRow::new("Preset", picker).style(style).layout(layout).built_in(|key| *key == LINEAR).automation_key("trace");
        let row = if files { row.files(&entries) } else { row };
        let _ = row.show(ui);
    });
    fixture.settle();
    fixture
}

/// The picker's rect and the rects of the nodes named `names`.
fn picker_and(fixture: &Fixture, names: &[&str]) -> (Rect, Vec<Rect>) {
    let picker = fixture.by_role(Role::COMBO_BOX).into_iter().next().expect("the picker").rect;
    let rects = names.iter().map(|name| fixture.by_label(name).unwrap_or_else(|| panic!("{name} shows")).rect).collect();
    (picker, rects)
}

/// Whether `a` and `b` stand on one line.
fn share_a_line(a: Rect, b: Rect) -> bool {
    a.top() < b.bottom() && b.top() < a.bottom()
}

/// In a room too narrow for the widest preset name and the row's own icon buttons, the picker narrows and the buttons
/// stay beside it, inside the room.
#[trial]
fn a_narrow_row_narrows_its_picker_and_keeps_its_icon_buttons_beside_it() {
    let menu: &[&str] = &["Manage presets"];
    let icons: &[&str] = &["Save as New Preset…", "Delete"];
    for (style, names) in [(NamedPresetStyle::Menu, menu), (NamedPresetStyle::Icons, icons)] {
        for layout in [FieldLayout::Beside, FieldLayout::Above] {
            for scale in [1.0, 2.0] {
                let at = format!("{style:?} {layout:?} at {scale}");
                let mut fixture = long_named(style, layout, false);
                fixture.scale(Scale::new(scale)).room(Vec2::new(1600.0, 600.0)).settle();
                let (natural, buttons) = picker_and(&fixture, names);
                let width = buttons.last().expect("a button").right() - natural.width() / 4.0;
                fixture.room(Vec2::new(width, 600.0)).settle();
                let (picker, buttons) = picker_and(&fixture, names);
                assert!(picker.width() < natural.width(), "{at}: the picker narrows: {picker:?} from {natural:?}");
                let mut end = picker.right();
                for button in buttons {
                    assert!(share_a_line(picker, button), "{at}: the button is on the picker's line: {picker:?} {button:?}");
                    assert!(button.left() >= end, "{at}: nothing overlaps: {button:?} after {end}");
                    end = button.right();
                }
                assert!(end <= width + 0.5, "{at}: the row ends inside its room of {width}: {end}");
            }
        }
    }
}

/// The icon buttons stay beside the picker down to the room that holds the picker at its least and the buttons, where a
/// label beside the row goes above it. In a narrower room they wrap under the picker, inside the room.
#[trial]
fn the_icon_buttons_wrap_only_where_the_picker_at_its_least_leaves_them_no_room() {
    let menu: &[&str] = &["Manage presets"];
    let icons: &[&str] = &["Save as New Preset…", "Delete"];
    for (style, names) in [(NamedPresetStyle::Menu, menu), (NamedPresetStyle::Icons, icons)] {
        for layout in [FieldLayout::Beside, FieldLayout::Above] {
            let at = format!("{style:?} {layout:?}");
            let mut fixture = long_named(style, layout, false);
            fixture.room(Vec2::new(1600.0, 600.0)).settle();
            let (natural, buttons) = picker_and(&fixture, names);
            let after = buttons.last().expect("a button").right() - natural.right();
            // In a room with no width the picker shows at its least.
            fixture.room(Vec2::new(1.0, 600.0)).settle();
            let least = picker_and(&fixture, names).0.width();
            assert!(least < natural.width(), "{at}: the picker has a least width under its own: {least} of {natural:?}");
            for (width, beside) in [(least + after + 1.0, true), (least + after / 2.0, false)] {
                fixture.room(Vec2::new(width, 600.0)).settle();
                let (picker, buttons) = picker_and(&fixture, names);
                let last = *buttons.last().expect("a button");
                assert_eq!(share_a_line(picker, last), beside, "{at}: the last button beside the picker in {width}: {picker:?} {last:?}");
                assert!(last.right() <= width + 0.5, "{at}: the last button ends inside its room of {width}: {last:?}");
            }
        }
    }
}

/// As the room of a row with its label beside it narrows, the options button stays beside the picker the whole way to
/// the room that holds the two alone: the label goes above the row before the button wraps.
#[trial]
fn a_label_beside_the_row_goes_above_it_before_the_options_button_wraps() {
    const STEPS: u8 = 12;
    let names: &[&str] = &["Manage presets"];
    let mut fixture = long_named(NamedPresetStyle::Menu, FieldLayout::Beside, false);
    fixture.room(Vec2::new(1600.0, 600.0)).settle();
    let (natural, buttons) = picker_and(&fixture, names);
    assert!(natural.left() > buttons[0].width(), "the label stands beside the picker in a wide room: {natural:?}");
    let (widest, after) = (buttons[0].right(), buttons[0].right() - natural.right());
    fixture.room(Vec2::new(1.0, 600.0)).settle();
    let narrowest = picker_and(&fixture, names).0.width() + after + 1.0;
    for step in 0..=STEPS {
        let width = widest + (narrowest - widest) * f32::from(step) / f32::from(STEPS);
        fixture.room(Vec2::new(width, 600.0)).settle();
        let (picker, buttons) = picker_and(&fixture, names);
        assert!(share_a_line(picker, buttons[0]), "the button is beside the picker in {width}: {picker:?} {:?}", buttons[0]);
        assert!(buttons[0].right() <= width + 0.5, "the button ends inside its room of {width}: {:?}", buttons[0]);
    }
}

/// In a column sized from its content beside another control, the preset row's least is its widest control's: both stay
/// inside a room that holds the picker and the other control but not the preset row's buttons on the picker's line.
#[trial]
fn a_preset_row_beside_another_control_wraps_its_buttons_to_leave_it_room() {
    let names: &[&str] = &["Manage presets"];
    let mut value = Some(MINE);
    let mut state = PresetState::<u32>::new();
    let rows = PresetSource::new((), PresetFns::new(|_, _| vec![PresetRow::item(LINEAR, "Linear", 0), PresetRow::item(MINE, LONG_NAME, 0)]));
    let mut fixture = Fixture::new(move |ui| {
        Row::new().show(ui, |ui, _| {
            Stack::new().show(ui, |ui, _| {
                let picker = PresetPicker::new("Trace", Bind::bound(&mut value), &rows, Bind::bound(&mut state)).field(PickerField::Name);
                let _ = NamedPresetRow::new("Preset", picker).style(NamedPresetStyle::Menu).layout(FieldLayout::Above).show(ui);
            });
            let _ = Button::new("Trace").show(ui);
        });
    });
    fixture.room(Vec2::new(1.0, 600.0)).settle();
    let least = picker_and(&fixture, names).0.width();
    fixture.room(Vec2::new(1600.0, 600.0)).settle();
    let (natural, buttons) = picker_and(&fixture, names);
    let other = |fixture: &Fixture| {
        let tree = fixture.tree();
        let key = tree.keys().into_iter().find(|key| tree.role_of(*key) == Some(Role::BUTTON) && tree.name_of(*key) == Some("Trace"));
        key.and_then(|key| tree.bounds_of(key)).expect("the other control shows")
    };
    let after = other(&fixture).right() - buttons[0].right();
    let width = least + after + (buttons[0].right() - natural.right()) / 2.0;
    fixture.room(Vec2::new(width, 600.0)).settle();
    let (picker, buttons) = picker_and(&fixture, names);
    assert!(buttons[0].top() >= picker.bottom(), "the button wraps under the picker: {picker:?} {:?}", buttons[0]);
    assert!(other(&fixture).right() <= width + 0.5, "the other control ends inside the room of {width}: {:?}", other(&fixture));
}

/// An Icons row with file entries keeps Save and Delete beside the narrowed picker and wraps the file entries under
/// it, inside the room.
#[trial]
fn a_narrow_icons_row_wraps_only_its_file_entries() {
    let own = ["Save as New Preset…", "Delete"];
    let mut fixture = long_named(NamedPresetStyle::Icons, FieldLayout::Above, true);
    fixture.room(Vec2::new(1600.0, 600.0)).settle();
    let (natural, buttons) = picker_and(&fixture, &own);
    let width = buttons[1].right() - natural.width() / 4.0;
    fixture.room(Vec2::new(width, 600.0)).settle();
    let (picker, buttons) = picker_and(&fixture, &own);
    assert!(buttons.iter().all(|button| share_a_line(picker, *button)), "Save and Delete stay beside the picker: {picker:?} {buttons:?}");
    for key in ["trace.import", "trace.replace", "trace.export", "trace.folder"] {
        let node = fixture.tree().find_key(key).into_iter().next().expect("the file entry shows");
        let entry = fixture.target(node).expect("the file entry has a place").rect;
        assert!(entry.top() >= picker.bottom(), "{key} wraps under the picker: {entry:?} under {picker:?}");
        assert!(entry.right() <= width + 0.5, "{key} ends inside the room of {width}: {entry:?}");
    }
}

/// The name prompt of a narrow Menu row opens after the menu's button, which stays beside the picker.
#[trial]
fn a_menu_rows_prompt_leaves_its_button_beside_the_picker() {
    let mut fixture = long_named(NamedPresetStyle::Menu, FieldLayout::Above, false);
    fixture.room(Vec2::new(1600.0, 600.0)).settle();
    let (_, buttons) = picker_and(&fixture, &["Manage presets"]);
    fixture.room(Vec2::new(buttons[0].right(), 600.0)).settle();
    fixture.key(Key::Tab, Modifiers::NONE).settle();
    fixture.key(Key::F2, Modifiers::NONE).settle();
    let (picker, buttons) = picker_and(&fixture, &["Manage presets"]);
    let name = fixture.by_role(Role::TEXT_INPUT).into_iter().next().expect("F2 opened the prompt").rect;
    assert!(share_a_line(picker, buttons[0]), "the button stays beside the picker: {picker:?} {:?}", buttons[0]);
    assert!(name.top() >= picker.bottom(), "the prompt wraps under them: {name:?} under {picker:?}");
}

/// New… is off while the name prompt is open, and on again in the frame of the key that closes it: the Enter that
/// commits the name, or the Escape that drops what was typed.
#[trial]
fn new_is_enabled_in_the_frame_that_closes_the_prompt() {
    let disabled = |rig: &Rig| {
        let new = rig.fixture.tree().find_key("contour.save").into_iter().next().expect("New… shows");
        rig.fixture.tree().is_disabled_key(new)
    };
    for (key, renames) in [(Key::Enter, true), (Key::Escape, false)] {
        let mut rig = rig(NamedPresetStyle::Buttons, MINE);
        rig.fixture.key(Key::Tab, Modifiers::NONE).settle();
        rig.fixture.key(Key::F2, Modifiers::NONE).settle();
        rig.fixture.type_text("Ridge").settle();
        assert_eq!(rig.prompt().as_deref(), Some("Ridge"), "{key:?}: the prompt holds the typed name");
        assert!(disabled(&rig), "{key:?}: New… is off while the prompt is open");
        rig.fixture.frame(vec![key_press(key, Modifiers::NONE)]);
        assert!(!disabled(&rig), "New… is on in the frame of the {key:?}");
        let renamed = rig.events.borrow().iter().any(|event| matches!(event, NamedPresetEvent::Rename { .. }));
        assert_eq!(renamed, renames, "{key:?}: {:?}", rig.events);
        rig.fixture.settle();
        assert!(rig.prompt().is_none(), "{key:?} closed the prompt");
    }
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
