//! The open list of a Select is one gesture: the rows the keys reach are the value until Escape puts it back or Tab
//! chooses it, and typing on the closed field opens the list on the first match. The keys the list takes are its own;
//! a command or app shortcut it leaves runs and closes it.

use craft_host::target::Os;
use craft_host::{AppInfo, Host};
use craft_theme::TypeRole;
use craft_ui::buttons::Button;
use craft_ui::contract::overlay::close_popups;
use craft_ui::contract::{Bind, CommandSet, Entry, Role, Show as _, ShowContainer as _};
use craft_ui::layout_components::Stack;
use craft_ui::list::ListRow;
use craft_ui::pickers::Select;
use craft_ui::runtime::commands::Commands as _;
use craft_ui::testing::focus::key_release;
use craft_ui::testing::input::{key_press, key_repeat, text};
use craft_ui::testing::{Fixture, Story, StoryData, StoryOutput, trial};
use egui::{Event, Key, Modifiers, Ui, Vec2};
use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;

/// A select over One to Four.
fn select(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let entries = [Entry::new(1u8, "One"), Entry::new(2u8, "Two"), Entry::new(3u8, "Three"), Entry::new(4u8, "Four")];
    Select::new("Pick", data.bind("value", 1u8), &entries).show(ui).into()
}

/// The select with a button after it, which Tab reaches next.
fn select_then_button(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let out = select(ui, data);
    Button::new("Next").show(ui);
    out
}

/// A fixture with the select focused and holding One.
fn focused() -> Fixture {
    let mut fixture = Fixture::story(&Story::new("select_list", select));
    fixture.settle();
    fixture.key(Key::Tab, Modifiers::NONE);
    fixture.settle();
    fixture
}

fn value(fixture: &mut Fixture) -> u8 {
    *fixture.data().value("value", 1u8)
}

fn list_open(fixture: &mut Fixture) -> bool {
    !fixture.by_role(Role::LIST_BOX).is_empty()
}

#[trial]
fn clicking_a_select_picture_picks_its_option_but_a_disabled_picture_does_not() {
    use std::cell::RefCell;
    let selected = Rc::new(RefCell::new(1u8));
    let picked_picture = Rc::new(Cell::new(egui::Rect::NOTHING));
    let blocked_picture = Rc::new(Cell::new(egui::Rect::NOTHING));
    let (held, picked, blocked) = (selected.clone(), picked_picture.clone(), blocked_picture.clone());
    let mut fixture = Fixture::new(move |ui| {
        let entries = [Entry::new(1u8, "One"), Entry::new(2u8, "Two"), Entry::new(3u8, "Blocked").enabled(false)];
        let (picked, blocked) = (picked.clone(), blocked.clone());
        Select::new("Pick", Bind::bound(&mut *held.borrow_mut()), &entries)
            .picture(move |value, _, rect| match *value {
                2 => picked.set(rect),
                3 => blocked.set(rect),
                _ => {}
            })
            .show(ui);
    });
    fixture.settle();
    fixture.key(Key::Tab, Modifiers::NONE);
    fixture.key(Key::ArrowDown, Modifiers::ALT);
    fixture.settle();
    assert!(list_open(&mut fixture), "Alt+Down opens the list");
    let blocked = fixture.by_label("Blocked").expect("the disabled option").rect;
    let picture = blocked_picture.get();
    assert!(picture.is_positive() && blocked.contains_rect(picture), "the disabled picture is inside its row");
    fixture.click_at(picture.center()).settle();
    assert_eq!(*selected.borrow(), 1, "the disabled picture cannot be picked");
    assert!(list_open(&mut fixture), "the disabled picture leaves the menu open");

    let row = fixture.by_label("Two").expect("the enabled option").rect;
    let picture = picked_picture.get();
    assert!(picture.is_positive() && row.contains_rect(picture), "the pictured option is inside its row");
    fixture.click_at(picture.center()).settle();
    assert_eq!(*selected.borrow(), 2, "the picture picks its row");
    assert!(!list_open(&mut fixture), "the pick closes the list");
}

#[trial]
fn keys_in_the_open_list_move_the_value_and_escape_puts_it_back() {
    let mut fixture = focused();
    fixture.key(Key::ArrowDown, Modifiers::ALT);
    fixture.settle();
    assert!(list_open(&mut fixture), "Alt+Down opens the list");
    fixture.key(Key::ArrowDown, Modifiers::NONE);
    fixture.settle();
    assert_eq!(value(&mut fixture), 2, "the row Down reaches is the value at once");
    fixture.key(Key::Escape, Modifiers::NONE);
    fixture.settle();
    assert!(!list_open(&mut fixture), "Escape closes the list");
    assert_eq!(value(&mut fixture), 1, "and puts back the value from before the list opened");
}

#[trial]
fn the_held_enter_that_opens_a_select_does_not_pick_its_current_row() {
    let mut fixture = focused();
    fixture.frame(vec![key_press(Key::Enter, Modifiers::NONE)]).settle();
    assert!(list_open(&mut fixture));

    for modifiers in [Modifiers::NONE, Modifiers::SHIFT, Modifiers::ALT] {
        fixture.frame(vec![key_repeat(Key::Enter, modifiers)]).settle();
        assert!(list_open(&mut fixture), "holding the opener key leaves the list open with {modifiers:?}");
    }
    fixture.key(Key::ArrowDown, Modifiers::NONE).settle();
    assert_eq!(value(&mut fixture), 2, "navigation remains available");

    fixture.frame(vec![key_repeat(Key::Enter, Modifiers::NONE), key_release(Key::Enter, Modifiers::NONE)]).settle();
    assert!(list_open(&mut fixture), "a repeat just before key-up still leaves the list open");
    fixture.key(Key::Enter, Modifiers::NONE).settle();
    assert!(!list_open(&mut fixture), "a fresh Enter picks the active option");
    assert_eq!(value(&mut fixture), 2);
}

/// The list that Escape closed is closed for its field's keys while it still fades out: the Enter that follows at once
/// is the field's own and opens the list again, rather than choosing a row of the list that is leaving.
#[trial]
fn enter_on_the_field_right_after_escape_opens_the_list_again_during_its_exit_fade() {
    let mut fixture = focused();
    fixture.key(Key::ArrowDown, Modifiers::ALT);
    fixture.settle();
    assert!(list_open(&mut fixture), "Alt+Down opens the list");
    fixture.key(Key::ArrowDown, Modifiers::NONE);
    fixture.key(Key::Escape, Modifiers::NONE);
    assert_eq!(value(&mut fixture), 1, "Escape puts back the value from before the list opened");
    fixture.key(Key::Enter, Modifiers::NONE);
    fixture.settle();
    assert!(list_open(&mut fixture), "Enter on the focused field opens the list again before the old one has faded out");
    assert_eq!(value(&mut fixture), 1, "and picks no row of the list that was leaving");
}

/// A select over two short options in a field as wide as the room, its list `width` wide.
fn wide_select(ui: &mut Ui, data: &mut StoryData, width: craft_ui::pickers::PickListWidth) -> StoryOutput {
    use craft_ui::contract::Props as _;
    let entries = [Entry::new(1u8, "One"), Entry::new(2u8, "Two")];
    let mut output = StoryOutput::default();
    craft_ui::runtime::env::with_env(
        ui,
        |overrides| {
            overrides.values.set(width);
        },
        |ui| {
            output = Select::new("Pick", data.bind("value", 1u8), &entries).sizing(craft_ui::contract::Sizing::FillWidth).show(ui).into();
        },
    );
    output
}

/// The open list's width beside its field's, for the field of `story`.
fn list_and_field_widths(story: Story) -> (f32, f32) {
    let mut fixture = Fixture::story(&story);
    fixture.settle();
    fixture.key(Key::Tab, Modifiers::NONE);
    fixture.key(Key::ArrowDown, Modifiers::ALT);
    fixture.settle();
    let field = fixture.by_role(Role::COMBO_BOX).first().copied().expect("the select's field");
    let list = fixture.by_role(Role::LIST_BOX).first().copied().expect("Alt+Down opens the list");
    (list.rect.width(), field.rect.width())
}

/// A list of short options under a wide field is as wide as its rows under `PickListWidth::Content`, and at least as
/// wide as its field under the default.
#[trial]
fn a_content_wide_pick_list_is_narrower_than_its_wide_field() {
    use craft_ui::pickers::PickListWidth;
    let (content, field) = list_and_field_widths(Story::new("select_content_wide", |ui, data| wide_select(ui, data, PickListWidth::Content)));
    assert!(content < field / 2.0, "the list ({content}) is far narrower than its field ({field})");
    let (default, _) = list_and_field_widths(Story::new("select_field_wide", |ui, data| wide_select(ui, data, PickListWidth::Field)));
    assert!(default > field / 2.0, "by default the list ({default}) spans its field ({field})");
}

#[trial]
fn typing_on_the_closed_select_opens_the_list_on_the_first_match() {
    let mut fixture = focused();
    fixture.type_text("t");
    fixture.settle();
    assert!(list_open(&mut fixture), "a typed letter opens the list");
    assert_eq!(value(&mut fixture), 2, "on the first entry it begins, after the held one");
}

#[trial]
fn typing_on_the_closed_select_skips_disabled_matches_when_wrapping() {
    let story = Story::new("select_with_disabled_entries", |ui, data| {
        let entries = [Entry::new(2u8, "Beta"), Entry::new(1u8, "Current"), Entry::new(3u8, "Blocked").enabled(false)];
        Select::new("Pick", data.bind("value", 1u8), &entries).show(ui).into()
    });
    let mut fixture = Fixture::story(&story);
    fixture.settle();
    fixture.key(Key::Tab, Modifiers::NONE);
    fixture.settle();
    fixture.type_text("bl");
    fixture.settle();
    assert!(!list_open(&mut fixture), "a disabled-only match leaves the list closed");
    assert_eq!(value(&mut fixture), 1, "and keeps the held value");
    fixture.type_text("b");
    fixture.settle();
    assert!(list_open(&mut fixture), "a disabled match does not stop the search");
    assert_eq!(value(&mut fixture), 2, "the search wraps to the enabled match");
}

#[trial]
fn tab_in_the_open_list_chooses_the_row_the_keys_reached_and_moves_on() {
    let mut fixture = Fixture::story(&Story::new("select_then_button", select_then_button));
    fixture.settle();
    fixture.key(Key::Tab, Modifiers::NONE);
    fixture.settle();
    let on_select = fixture.focused_stop();
    fixture.key(Key::ArrowDown, Modifiers::ALT);
    fixture.settle();
    fixture.key(Key::ArrowDown, Modifiers::NONE);
    fixture.settle();
    fixture.key(Key::Tab, Modifiers::NONE);
    fixture.settle();
    assert!(!list_open(&mut fixture), "Tab closes the list");
    assert_eq!(value(&mut fixture), 2, "and keeps the row the keys reached");
    assert_ne!(fixture.focused_stop(), on_select, "and the focus moved on");
}

/// A select reused for a second object with the same value drops the row the keys reached for the first one when its edit
/// target changes: the list closes, the field keeps the focus and Tab commits nothing. Without an edit target the list
/// stays open and Tab commits the row.
#[trial]
fn changing_a_select_edit_target_closes_its_list_without_a_pick_or_a_move_of_the_focus() {
    use std::cell::RefCell;
    for configured in [true, false] {
        let target = Rc::new(Cell::new(0usize));
        let values = Rc::new(RefCell::new([1u8, 1]));
        let (shown_target, shown_values) = (target.clone(), values.clone());
        let mut fixture = Fixture::new(move |ui| {
            let entries = [Entry::new(1u8, "One"), Entry::new(2u8, "Two")];
            let current = shown_target.get();
            let mut values = shown_values.borrow_mut();
            let field = Select::new("Pick", Bind::given(values[current]), &entries);
            let field = if configured { field.edit_target(current) } else { field };
            if let Some(value) = field.show(ui).events.committed() {
                values[current] = *value;
            }
            // Tab leaves the select for the button.
            Button::new("Next").show(ui);
        });
        fixture.settle();
        fixture.key(Key::Tab, Modifiers::NONE).key(Key::ArrowDown, Modifiers::ALT).settle();
        fixture.key(Key::ArrowDown, Modifiers::NONE).settle();
        let focus = fixture.focused_stop();
        assert!(focus.is_some() && list_open(&mut fixture), "the focused field has its list open");
        target.set(1);
        fixture.settle();
        assert_eq!(fixture.focused_stop(), focus, "the field keeps the focus");
        assert_eq!(list_open(&mut fixture), !configured);
        fixture.key(Key::Tab, Modifiers::NONE).settle();
        assert_eq!(*values.borrow(), if configured { [1, 1] } else { [1, 2] });
        // The next pick is the new target's.
        if configured {
            let field = fixture.by_label("Pick").expect("the select");
            fixture.click(&field).settle();
            fixture.key(Key::ArrowDown, Modifiers::NONE).key(Key::Enter, Modifiers::NONE).settle();
            assert_eq!(*values.borrow(), [1, 2]);
        }
    }
}

/// Regression (L-208): a click on a row of the list closed it with nothing focused, so Enter after the pick never
/// reached the dialog's footer. The pick gives the focus back to the field, by the pointer and by the accessibility
/// action alike.
#[trial]
fn a_click_on_a_row_of_the_list_gives_the_focus_back_to_the_field() {
    let pick = |by_access: bool| {
        let mut fixture = Fixture::story(&Story::new("select", select));
        fixture.settle();
        let field = fixture.by_label("Pick").expect("the select");
        if by_access {
            fixture.access(craft_ui::testing::focus::AccessActionKind::Click, &field).settle();
        } else {
            fixture.click(&field).settle();
        }
        let on_select = fixture.focused_stop();
        assert!(on_select.is_some() && list_open(&mut fixture), "the click focuses the field and opens its list");
        let two = fixture.by_label("Two").expect("the Two row");
        if by_access {
            fixture.access(craft_ui::testing::focus::AccessActionKind::Click, &two).settle();
        } else {
            fixture.click(&two).settle();
        }
        assert!(!list_open(&mut fixture), "the pick closes the list");
        assert_eq!(value(&mut fixture), 2, "and keeps the row clicked");
        fixture.focused_stop() == on_select
    };
    assert!(pick(false), "a pointer pick gives the focus back to the field");
    assert!(pick(true), "an accessibility pick gives the focus back to the field");
}

/// A select over a Latin entry, the two Turkic capital i's and a Greek one.
fn turkic(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let entries = [Entry::new(1u8, "Kitap"), Entry::new(2u8, "IRMAK"), Entry::new(3u8, "İSTANBUL"), Entry::new(4u8, "Ωμέγα")];
    Select::new("Pick", data.bind("value", 1u8), &entries).show(ui).into()
}

/// The value after typing `typed` on the closed, focused select holding `held`, with Azerbaijani as the host's
/// interface language.
fn typed_in_azerbaijani(held: u8, typed: &str) -> u8 {
    let (i18n, _) = craft_i18n::I18n::from_owned([("az".to_owned(), String::new(), String::new())], &["az"]);
    let lang = i18n.from_code("az").expect("Azerbaijani is offered");
    let host = Host::builder(AppInfo { id: "trial", name: "Trial", version: "0" }).i18n(Arc::new(i18n)).lang(lang).build();
    let mut fixture = Fixture::story(&Story::new("select_turkic", turkic));
    fixture.host(Arc::new(host));
    *fixture.data().value("value", 1u8) = held;
    fixture.settle();
    fixture.key(Key::Tab, Modifiers::NONE);
    fixture.settle();
    fixture.type_text(typed);
    fixture.settle();
    assert!(list_open(&mut fixture), "`{typed}` matches an entry and opens the list");
    value(&mut fixture)
}

/// Type-ahead folds the typed letters and the labels in the interface language: in Azerbaijani the dotted and dotless
/// i find both capitals, a decomposed dotted i finds İSTANBUL, and a Greek label matches its letters in either case.
#[trial]
fn type_ahead_folds_case_in_the_interface_language() {
    assert_eq!(typed_in_azerbaijani(1, "ır"), 2, "`ır` finds IRMAK");
    assert_eq!(typed_in_azerbaijani(3, "ı"), 2, "`ı` after İSTANBUL wraps round to IRMAK");
    assert_eq!(typed_in_azerbaijani(2, "i"), 3, "`i` after IRMAK finds İSTANBUL");
    assert_eq!(typed_in_azerbaijani(1, "is"), 3, "`is` finds İSTANBUL, whose capital lowercases to i and a combining dot");
    assert_eq!(typed_in_azerbaijani(1, "i\u{307}s"), 3, "a typed i with a combining dot finds İSTANBUL");
    assert_eq!(typed_in_azerbaijani(1, "ωμ"), 4, "a Greek prefix finds its label");
    assert_eq!(typed_in_azerbaijani(1, "ΩΜ"), 4, "in capitals too");
}

/// A select over two groups under headings: Shapes (One, Two) and Lines (Three).
fn grouped(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let entries = [Entry::heading("Shapes"), Entry::new(1u8, "One"), Entry::new(2u8, "Two"), Entry::heading("Lines"), Entry::new(3u8, "Three")];
    Select::new("Pick", data.bind("value", 1u8), &entries).show(ui).into()
}

#[trial]
fn a_heading_in_the_list_takes_no_pick_and_the_keys_and_type_ahead_pass_over_it() {
    let mut fixture = Fixture::story(&Story::new("select_grouped", grouped));
    fixture.settle();
    fixture.key(Key::Tab, Modifiers::NONE);
    fixture.key(Key::ArrowDown, Modifiers::ALT);
    fixture.settle();
    let heading = fixture.by_label("Lines").expect("the heading shows in the open list");
    fixture.click(&heading);
    fixture.settle();
    assert!(list_open(&mut fixture), "a click on a heading leaves the list open");
    assert_eq!(value(&mut fixture), 1, "and picks nothing");
    fixture.key(Key::ArrowDown, Modifiers::NONE);
    fixture.key(Key::ArrowDown, Modifiers::NONE);
    fixture.settle();
    assert_eq!(value(&mut fixture), 3, "Down from the last row of a group lands on the first row of the next");
    fixture.key(Key::Escape, Modifiers::NONE);
    fixture.settle();
    fixture.type_text("l");
    fixture.settle();
    assert!(!list_open(&mut fixture), "a heading's caption is no type-ahead match");
    assert_eq!(value(&mut fixture), 1, "and the value stays");
}

/// The type roles of the rows of the open grouped list under the root value `heading`.
fn open_list_roles(heading: craft_ui::pickers::PickListHeading) -> Vec<TypeRole> {
    let mut fixture = Fixture::story(&Story::new("select_grouped", grouped));
    fixture.root_value(heading);
    fixture.settle();
    fixture.key(Key::Tab, Modifiers::NONE);
    fixture.key(Key::ArrowDown, Modifiers::ALT);
    fixture.settle();
    assert!(list_open(&mut fixture), "the list opens");
    fixture.styles_of(std::any::type_name::<ListRow<'static>>()).iter().filter_map(|style| style.looks.texts.first().map(|text| text.role)).collect()
}

/// Under `PickListHeading::Caption` (FilmCraft's) a group's heading in the open list is a caption over its options, as
/// a menu heads its groups: its row lays its text out in the caption role, where the options keep the body role.
#[trial]
fn a_heading_in_the_open_list_is_set_as_a_caption_over_its_options() {
    let roles = open_list_roles(craft_ui::pickers::PickListHeading::Caption);
    assert!(roles.contains(&TypeRole::Caption), "a heading row takes the caption role: {roles:?}");
    assert!(roles.iter().any(|role| *role != TypeRole::Caption), "the options keep their own role: {roles:?}");
}

/// By default a group's heading in the open list is a list heading row, in no caption role.
#[trial]
fn a_heading_in_the_open_list_is_a_heading_row_by_default() {
    let roles = open_list_roles(craft_ui::pickers::PickListHeading::Heading);
    assert!(!roles.contains(&TypeRole::Caption), "no row takes the caption role: {roles:?}");
}

/// The select in an app that reads its own shortcuts from egui's input before the select runs, as PhotoCraft does: the
/// keys it reads are noted in `app_read`, and its Cmd+1 shortcut closes the open popups as it runs.
fn select_in_app(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let pressed: Vec<(Key, Modifiers)> = ui.input(|input| {
        input
            .events
            .iter()
            .filter_map(|event| match event {
                Event::Key { key, pressed: true, modifiers, .. } => Some((*key, *modifiers)),
                _ => None,
            })
            .collect()
    });
    if pressed.iter().any(|(key, modifiers)| *key == Key::Num1 && modifiers.command) {
        close_popups(ui.ctx());
    }
    data.note("app_read", Vec::<Key>::new()).extend(pressed.iter().map(|(key, _)| *key));
    select(ui, data)
}

/// The app's select, focused, with its list open.
fn open_in_app() -> Fixture {
    let mut fixture = Fixture::story(&Story::new("select_in_app", select_in_app));
    fixture.settle();
    fixture.key(Key::Tab, Modifiers::NONE);
    fixture.key(Key::ArrowDown, Modifiers::ALT);
    fixture.settle();
    assert!(list_open(&mut fixture), "Alt+Down opens the list");
    fixture
}

fn app_read(fixture: &mut Fixture, key: Key) -> bool {
    fixture.data().note("app_read", Vec::<Key>::new()).contains(&key)
}

#[trial]
fn a_letter_typed_into_the_open_list_is_its_own_and_reaches_no_app_shortcut() {
    let mut fixture = open_in_app();
    fixture.frame(vec![key_press(Key::T, Modifiers::NONE), text("t")]);
    fixture.frame(vec![key_release(Key::T, Modifiers::NONE)]);
    fixture.settle();
    assert_eq!(value(&mut fixture), 2, "the list's type-ahead takes the letter");
    assert!(list_open(&mut fixture), "and the list stays open");
    assert!(!app_read(&mut fixture, Key::T), "the app reads no press of the letter");
}

#[trial]
fn an_app_shortcut_runs_with_the_list_open_and_closes_it_through_the_runtime() {
    let mut fixture = open_in_app();
    fixture.key(Key::Num1, Modifiers::COMMAND);
    fixture.settle();
    assert!(app_read(&mut fixture, Key::Num1), "the chord the list leaves reaches the app");
    assert!(!list_open(&mut fixture), "the app's shortcut closes the list");
    assert_eq!(value(&mut fixture), 1, "and the value stays");
}

/// The commands of the scope around the select.
#[derive(Clone, Copy, Debug, PartialEq, Eq, CommandSet)]
#[command(prefix = "selectList", scope = "trial.selectList")]
#[non_exhaustive]
pub enum SelectListCommand {
    #[command(label = "Mark", default = "Cmd+1")]
    Mark,
}

/// The select in a stack whose command scope binds Cmd+1; the runs of the command are counted in `marks`.
fn select_in_scope(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let marks = Cell::new(0u32);
    let out = Stack::new().command_scope(<SelectListCommand as CommandSet>::SCOPE).show(ui, |ui, cx| {
        while cx.take_command::<SelectListCommand>().is_some() {
            marks.set(marks.get() + 1);
        }
        select(ui, data);
    });
    *data.value("marks", 0u32) += marks.get();
    out.into()
}

#[trial]
fn a_key_command_runs_with_the_list_open_and_closes_it() {
    let mut fixture = Fixture::story(&Story::new("select_in_scope", select_in_scope));
    fixture.settle();
    fixture.key(Key::Tab, Modifiers::NONE);
    fixture.key(Key::ArrowDown, Modifiers::ALT);
    fixture.settle();
    assert!(list_open(&mut fixture), "Alt+Down opens the list");
    fixture.key(Key::Num1, Modifiers::COMMAND);
    fixture.settle();
    assert_eq!(*fixture.data().value("marks", 0u32), 1, "the command the key binds runs");
    assert!(!list_open(&mut fixture), "and closes the list");
    assert_eq!(value(&mut fixture), 1, "and the value stays");
}

/// The name of an edit event's step.
fn step_name<V>(event: &craft_behavior::EditEvent<V>) -> &'static str {
    use craft_behavior::EditEvent;
    match event {
        EditEvent::Begin { .. } => "begin",
        EditEvent::Update { .. } => "update",
        EditEvent::Commit { .. } => "commit",
        EditEvent::Cancel { .. } => "cancel",
        EditEvent::Set { .. } => "set",
        _ => "other",
    }
}

/// The wheel over the field steps the pick with the list open too, one entry per line a turn carries, on from the row
/// the keys previewed. It only previews: the wheel's end leaves the list open and adds no history step, Enter then
/// commits the stepped entry once, and Escape puts the value back.
#[trial]
fn the_wheel_previews_the_open_select_a_line_an_entry_and_leaves_the_commit_to_a_pick() {
    use craft_behavior::GESTURE_GAP;
    use craft_ui::testing::pointer::{moved, wheel_lines};
    use std::cell::RefCell;
    use std::rc::Rc;
    for (close, kept) in [(Key::Enter, true), (Key::Escape, false)] {
        let value = Rc::new(RefCell::new(1u8));
        let steps: Rc<RefCell<Vec<&'static str>>> = Rc::default();
        let (held, seen) = (value.clone(), steps.clone());
        let mut fixture = Fixture::new(move |ui| {
            let entries =
                [Entry::new(1u8, "One"), Entry::new(2u8, "Two"), Entry::new(3u8, "Three"), Entry::new(4u8, "Four"), Entry::new(5u8, "Five")];
            let mut guard = held.borrow_mut();
            let out = Select::new("Pick", Bind::bound(&mut *guard), &entries).show(ui);
            seen.borrow_mut().extend(out.events.iter().map(step_name));
        });
        fixture.settle();
        fixture.key(Key::Tab, Modifiers::NONE);
        fixture.key(Key::ArrowDown, Modifiers::ALT);
        fixture.settle();
        assert!(list_open(&mut fixture), "Alt+Down opens the list");
        let face = fixture.by_role(Role::COMBO_BOX).first().expect("the field").rect;
        fixture.key(Key::ArrowDown, Modifiers::NONE);
        fixture.settle();
        assert_eq!(*value.borrow(), 2, "the keys preview Two");
        fixture.frame(vec![moved(face.center())]);
        fixture.frame(vec![wheel_lines(-2.0)]);
        assert_eq!(*value.borrow(), 4, "a turn of two lines down steps two entries on from the previewed one");
        fixture.advance(GESTURE_GAP * 2.0).idle(3);
        assert!(list_open(&mut fixture), "the wheel's end leaves the list open");
        assert!(!steps.borrow().iter().any(|step| *step == "commit" || *step == "cancel"), "nor ends the preview: {:?}", steps.borrow());
        fixture.key(close, Modifiers::NONE);
        fixture.settle();
        assert!(!list_open(&mut fixture), "{close:?} closes the list");
        let steps = steps.borrow();
        let commits = steps.iter().filter(|step| **step == "commit").count();
        if kept {
            assert_eq!(commits, 1, "Enter commits the stepped entry once: {steps:?}");
            assert_eq!(*value.borrow(), 4);
        } else {
            assert_eq!(commits, 0, "Escape commits nothing: {steps:?}");
            assert_eq!(*value.borrow(), 1, "and puts the value back");
        }
    }
}

/// A wheel turn and an arrow key in one pass over the open list leave one previewed entry: the one the list leads
/// with, so Enter commits the value the field showed.
#[trial]
fn a_wheel_turn_and_an_arrow_in_one_pass_preview_the_entry_enter_picks() {
    use craft_ui::testing::pointer::{moved, wheel_lines};
    use std::cell::RefCell;
    let value = Rc::new(RefCell::new(1u8));
    let held = value.clone();
    let mut fixture = Fixture::new(move |ui| {
        let entries = [Entry::new(1u8, "One"), Entry::new(2u8, "Two"), Entry::new(3u8, "Three"), Entry::new(4u8, "Four"), Entry::new(5u8, "Five")];
        let mut guard = held.borrow_mut();
        Select::new("Pick", Bind::bound(&mut *guard), &entries).show(ui);
    });
    fixture.settle();
    fixture.key(Key::Tab, Modifiers::NONE);
    fixture.key(Key::ArrowDown, Modifiers::ALT);
    fixture.settle();
    assert!(list_open(&mut fixture), "Alt+Down opens the list");
    let face = fixture.by_role(Role::COMBO_BOX).first().expect("the field").rect;
    fixture.key(Key::ArrowDown, Modifiers::NONE);
    fixture.settle();
    fixture.frame(vec![moved(face.center())]);
    fixture.frame(vec![wheel_lines(-2.0), key_press(Key::ArrowDown, Modifiers::NONE)]);
    fixture.frame(vec![key_release(Key::ArrowDown, Modifiers::NONE)]);
    let previewed = *value.borrow();
    assert!(previewed > 2, "the pass steps on from Two: {previewed}");
    fixture.key(Key::Enter, Modifiers::NONE);
    fixture.settle();
    assert!(!list_open(&mut fixture), "Enter closes the list");
    assert_eq!(*value.borrow(), previewed, "Enter picks the entry the field previewed");
}

/// A wheel turn and typed text in one pass over the open list leave one previewed entry, as with an arrow key.
#[trial]
fn a_wheel_turn_and_typed_text_in_one_pass_preview_the_entry_enter_picks() {
    use craft_ui::testing::pointer::{moved, wheel_lines};
    use std::cell::RefCell;
    let value = Rc::new(RefCell::new(1u8));
    let held = value.clone();
    let mut fixture = Fixture::new(move |ui| {
        let entries = [Entry::new(1u8, "One"), Entry::new(2u8, "Two"), Entry::new(3u8, "Three"), Entry::new(4u8, "Four"), Entry::new(5u8, "Five")];
        let mut guard = held.borrow_mut();
        Select::new("Pick", Bind::bound(&mut *guard), &entries).show(ui);
    });
    fixture.settle();
    fixture.key(Key::Tab, Modifiers::NONE);
    fixture.key(Key::ArrowDown, Modifiers::ALT);
    fixture.settle();
    assert!(list_open(&mut fixture), "Alt+Down opens the list");
    let face = fixture.by_role(Role::COMBO_BOX).first().expect("the field").rect;
    fixture.key(Key::ArrowDown, Modifiers::NONE);
    fixture.settle();
    fixture.frame(vec![moved(face.center())]);
    // "o" leads back to One; the wheel steps on from Two.
    fixture.frame(vec![wheel_lines(-2.0), egui::Event::Text("o".into())]);
    fixture.settle();
    let previewed = *value.borrow();
    fixture.key(Key::Enter, Modifiers::NONE);
    fixture.settle();
    assert!(!list_open(&mut fixture), "Enter closes the list");
    assert_eq!(*value.borrow(), previewed, "Enter picks the entry the field previewed");
}

/// The letters typed right behind the key that opens a searchable list in the same window are all in its search field, one in
/// a frame or all in the frame of the key. So is text that arrives without a press of its own.
#[trial]
fn letters_typed_as_a_searchable_list_opens_are_in_its_search_field() {
    use std::cell::RefCell;
    let (enter, f4, down) = ((Key::Enter, Modifiers::NONE), (Key::F4, Modifiers::NONE), (Key::ArrowDown, Modifiers::ALT));
    let cases = [(enter, false, true), (enter, true, true), (enter, true, false), (f4, true, true), (f4, true, false), (down, true, true)];
    for ((opener, mods), together, pressed) in cases {
        let case = format!("{opener:?}, together: {together}, with presses: {pressed}");
        let value = Rc::new(RefCell::new(1u8));
        let held = value.clone();
        let mut fixture = Fixture::new(move |ui| {
            let entries = [Entry::new(1u8, "Bat"), Entry::new(2u8, "Hat"), Entry::new(3u8, "Cat")];
            Select::new("Pick", Bind::bound(&mut *held.borrow_mut()), &entries).searchable().opens_on_f4().show(ui);
        });
        fixture.os(Os::Windows).settle();
        fixture.key(Key::Tab, Modifiers::NONE).settle();
        let mut frames = vec![vec![key_press(opener, mods), key_release(opener, mods), Event::ModifiersChanged(Modifiers::NONE)]];
        for (key, typed) in [(Key::C, "c"), (Key::A, "a"), (Key::T, "t")] {
            let strokes = [key_press(key, Modifiers::NONE), text(typed), key_release(key, Modifiers::NONE)];
            frames.push(if pressed { strokes.to_vec() } else { vec![text(typed)] });
        }
        if together {
            frames = vec![frames.concat()];
        }
        for events in frames {
            fixture.frame(events);
        }
        fixture.settle();
        assert!(list_open(&mut fixture), "{case}: the key opens the list");
        let shown = fixture.texts().iter().filter(|shown| shown.text == "cat").count();
        assert_eq!(shown, 1, "{case}: the search field shows every letter");
        fixture.key(Key::ArrowDown, Modifiers::NONE).key(Key::Enter, Modifiers::NONE).settle();
        assert_eq!(*value.borrow(), 3, "{case}: the list picks the match");
    }
}

/// A paste in the frame of the key that opens a searchable list, or in the next frame, is in its search field, once, also
/// where the platform sends the press of the chord before the clipboard event, as the web does.
#[trial]
fn a_paste_as_a_searchable_list_opens_is_in_its_search_field() {
    use std::cell::RefCell;
    for (opener, mods) in [(Key::Enter, Modifiers::NONE), (Key::F4, Modifiers::NONE), (Key::ArrowDown, Modifiers::ALT)] {
        for (together, pressed) in [(true, false), (true, true), (false, false), (false, true)] {
            let case = format!("{opener:?}, together: {together}, with the press of the chord: {pressed}");
            let value = Rc::new(RefCell::new(1u8));
            let held = value.clone();
            let mut fixture = Fixture::new(move |ui| {
                let entries = [Entry::new(1u8, "Bat"), Entry::new(2u8, "Hat"), Entry::new(3u8, "Cat")];
                Select::new("Pick", Bind::bound(&mut *held.borrow_mut()), &entries).searchable().opens_on_f4().show(ui);
            });
            fixture.os(Os::Windows).settle();
            fixture.key(Key::Tab, Modifiers::NONE).settle();
            let mut events = vec![key_press(opener, mods), key_release(opener, mods)];
            if !together {
                // One pass in this frame: the focus request of the search field is still pending as the next frame begins.
                let max_passes = fixture.ctx().options(|options| options.max_passes);
                fixture.ctx().options_mut(|options| options.max_passes = std::num::NonZeroUsize::MIN);
                events.push(Event::ModifiersChanged(Modifiers::NONE));
                fixture.frame(std::mem::take(&mut events));
                fixture.ctx().options_mut(|options| options.max_passes = max_passes);
            }
            events.push(Event::ModifiersChanged(Modifiers::COMMAND));
            events.extend(pressed.then(|| key_press(Key::V, Modifiers::COMMAND)));
            events.push(Event::Paste("cat".into()));
            events.extend(pressed.then(|| key_release(Key::V, Modifiers::COMMAND)));
            events.push(Event::ModifiersChanged(Modifiers::NONE));
            fixture.frame(events);
            fixture.settle();
            assert!(list_open(&mut fixture), "{case}: the key opens the list");
            let shown = fixture.texts().iter().filter(|shown| shown.text == "cat").count();
            assert_eq!(shown, 1, "{case}: the search field shows the pasted text");
            fixture.key(Key::ArrowDown, Modifiers::NONE).key(Key::Enter, Modifiers::NONE).settle();
            assert_eq!(*value.borrow(), 3, "{case}: the list picks the match");
        }
    }
}

/// Over a list a search query narrows, the wheel steps over the entries the query leaves shown: a notch passes the
/// hidden ones, so the wheel keeps moving, and Enter picks the entry the field shows.
#[trial]
fn the_wheel_over_a_narrowed_list_steps_over_the_entries_the_query_hides() {
    use craft_ui::runtime::env::{WheelScope, with_env};
    use craft_ui::testing::pointer::{moved, wheel_lines};
    use std::cell::RefCell;
    let value = Rc::new(RefCell::new(1u8));
    let held = value.clone();
    let mut fixture = Fixture::new(move |ui| {
        let entries = [Entry::new(1u8, "One"), Entry::new(2u8, "Two"), Entry::new(3u8, "Three"), Entry::new(4u8, "Four"), Entry::new(5u8, "Five")];
        let mut guard = held.borrow_mut();
        let select = Select::new("Pick", Bind::bound(&mut *guard), &entries).searchable();
        // The search field holds focus; a free wheel scope still routes the notches over the field to the select.
        with_env(
            ui,
            |set| set.wheel = Some(WheelScope::Free),
            |ui| {
                let _ = select.show(ui);
            },
        );
    });
    fixture.settle();
    fixture.key(Key::Tab, Modifiers::NONE);
    fixture.key(Key::ArrowDown, Modifiers::ALT);
    fixture.settle();
    assert!(list_open(&mut fixture), "Alt+Down opens the list");
    let face = fixture.by_role(Role::COMBO_BOX).first().expect("the field").rect;
    // "e" leaves One, Three and Five shown and hides Two and Four.
    fixture.frame(vec![egui::Event::Text("e".into())]);
    fixture.settle();
    fixture.key(Key::ArrowDown, Modifiers::NONE);
    fixture.settle();
    assert_eq!(*value.borrow(), 1, "the keys preview One, the first match");
    fixture.frame(vec![moved(face.center())]);
    fixture.frame(vec![wheel_lines(-1.0)]);
    fixture.settle();
    assert_eq!(*value.borrow(), 3, "a notch down passes the hidden Two and previews Three");
    fixture.frame(vec![wheel_lines(-1.0)]);
    fixture.settle();
    let shown = *value.borrow();
    assert_eq!(shown, 5, "the next notch passes the hidden Four too");
    fixture.key(Key::Enter, Modifiers::NONE);
    fixture.settle();
    assert!(!list_open(&mut fixture), "Enter closes the list");
    assert_eq!(*value.borrow(), shown, "Enter picks the entry the field showed");
}

/// A wheel notch on the pass Alt+Down opens the list steps on from the held entry, and the list leads with the
/// entry it reached, so Enter picks it.
#[trial]
fn a_wheel_notch_on_the_pass_that_opens_the_list_previews_the_entry_enter_picks() {
    use craft_ui::testing::pointer::{moved, wheel_lines};
    use std::cell::RefCell;
    let value = Rc::new(RefCell::new(2u8));
    let held = value.clone();
    let mut fixture = Fixture::new(move |ui| {
        let entries = [Entry::new(1u8, "One"), Entry::new(2u8, "Two"), Entry::new(3u8, "Three"), Entry::new(4u8, "Four"), Entry::new(5u8, "Five")];
        let mut guard = held.borrow_mut();
        Select::new("Pick", Bind::bound(&mut *guard), &entries).show(ui);
    });
    fixture.settle();
    fixture.key(Key::Tab, Modifiers::NONE);
    fixture.settle();
    let face = fixture.by_role(Role::COMBO_BOX).first().expect("the field").rect;
    fixture.frame(vec![moved(face.center())]);
    fixture.frame(vec![key_press(Key::ArrowDown, Modifiers::ALT), wheel_lines(-1.0)]);
    fixture.frame(vec![key_release(Key::ArrowDown, Modifiers::ALT)]);
    fixture.settle();
    assert!(list_open(&mut fixture), "Alt+Down opens the list");
    let previewed = *value.borrow();
    assert!(previewed > 2, "the notch steps on from Two: {previewed}");
    fixture.key(Key::Enter, Modifiers::NONE);
    fixture.settle();
    assert!(!list_open(&mut fixture), "Enter closes the list");
    assert_eq!(*value.borrow(), previewed, "Enter picks the entry the field previewed");
}

/// What an open list shows: the window, the select's field, the popup, the list, its option rows and
/// `space.pad.regular`.
struct OpenList {
    window: egui::Rect,
    field: egui::Rect,
    popup: egui::Rect,
    list: egui::Rect,
    rows: Vec<egui::Rect>,
    pad: f32,
}

/// The open list of a long select in a short window, whose list may be wider than the window.
fn opened_long_list(room: Vec2, list_width: Option<f32>) -> OpenList {
    use craft_ui::runtime::env::Env;
    let pad = Rc::new(Cell::new(0.0f32));
    let seen = Rc::clone(&pad);
    let mut fixture = Fixture::new(move |ui| {
        seen.set(Env::of(ui).tokens.tokens().space.pad.regular);
        let entries: Vec<Entry<u8>> = (0..60u8).map(|at| Entry::new(at, format!("Item {at}"))).collect();
        let select = Select::new("Pick", Bind::given(0u8), &entries);
        let _ = match list_width {
            Some(width) => select.list_width(width),
            None => select,
        }
        .show(ui);
    });
    fixture.room(room).settle();
    fixture.key(Key::Tab, Modifiers::NONE);
    fixture.key(Key::ArrowDown, Modifiers::ALT);
    fixture.settle();
    let window = fixture.ctx().content_rect();
    let field = fixture.by_role(Role::COMBO_BOX).first().expect("the select's field").rect;
    let list = fixture.by_role(Role::LIST_BOX).first().expect("Alt+Down opens the list").rect;
    let rows = fixture.by_role(Role::LIST_BOX_OPTION).into_iter().map(|row| row.rect).collect();
    let layers = craft_ui::testing::snapshot::layer_rects(fixture.ctx());
    let popup = layers.into_iter().find(|layer| layer.contains_rect(list)).expect("the list's popup layer");
    OpenList { window, field, popup, list, rows, pad: pad.get() }
}

/// The open list hangs from its field: its popup starts at or below the field's bottom and is at least as wide as the
/// field. The rows keep the framework's popup padding and check column (L-115).
#[trial]
fn the_open_list_hangs_under_its_field_at_least_as_wide() {
    let OpenList { field, popup, .. } = opened_long_list(Vec2::new(900.0, 640.0), None);
    assert!(popup.top() >= field.bottom() - 0.5, "the list's popup {popup:?} hangs under its field {field:?}");
    assert!(popup.width() >= field.width() - 0.5, "the list's popup {popup:?} is at least as wide as its field {field:?}");
}

/// A popup that asks to be as wide as the window or wider keeps `space.pad.regular` off the window's edges, except
/// where its field reaches nearer the edge than that.
#[trial]
fn a_long_list_keeps_a_margin_from_the_window_edges() {
    for (room, wide) in [(Vec2::new(900.0, 640.0), None), (Vec2::new(900.0, 640.0), Some(2000.0)), (Vec2::new(1000.0, 700.0), Some(1000.0))] {
        let OpenList { window, field, popup, pad, .. } = opened_long_list(room, wide);
        assert!(pad > 0.0, "the theme has a regular pad");
        let inside = window.shrink(pad).union(field);
        assert!(inside.expand(0.5).contains_rect(popup), "the popup {popup:?} in a {room:?} window keeps {pad} off its edges {window:?}");
        if wide.is_some() {
            assert!(popup.right() <= window.right() - pad + 0.5, "the wide popup {popup:?} keeps {pad} off the window's end edge {window:?}");
        }
    }
}

/// A list too long for its popup ends on a whole row and scrolls the rest: no row is cut off at its bottom edge.
#[trial]
fn a_long_list_ends_on_a_whole_row() {
    for height in [640.0, 700.0, 733.0, 811.0, 917.0] {
        let OpenList { list, rows, .. } = opened_long_list(Vec2::new(900.0, height), None);
        assert!(rows.len() < 60 || rows.iter().any(|row| row.top() >= list.bottom()), "the list scrolls in a window {height} high");
        for row in rows.iter().filter(|row| row.top() < list.bottom() - 0.5 && row.bottom() > list.top() + 0.5) {
            let whole = row.top() >= list.top() - 0.5 && row.bottom() <= list.bottom() + 0.5;
            assert!(whole, "a row {row:?} is cut off by an end of the list {list:?} in a window {height} high");
        }
    }
}

/// The entry a long select holds.
const HELD: u8 = 40;

/// A select over sixty entries, holding `HELD`.
fn long(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let entries: Vec<Entry<u8>> = (0..60u8).map(|at| Entry::new(at, format!("Item {at}"))).collect();
    Select::new("Pick", data.bind("value", HELD), &entries).show(ui).into()
}

#[trial]
fn a_long_list_in_a_short_window_opens_on_the_roomier_side_with_the_pick_in_view() {
    let mut fixture = Fixture::story(&Story::new("select_long", long));
    fixture.room(Vec2::new(400.0, 240.0)).settle();
    fixture.key(Key::Tab, Modifiers::NONE);
    fixture.key(Key::ArrowDown, Modifiers::ALT);
    fixture.settle();
    let window = fixture.ctx().content_rect();
    let list = fixture.by_role(Role::LIST_BOX).first().expect("Alt+Down opens the list").rect;
    assert!(window.contains_rect(list), "the list {list:?} stays inside the window {window:?}");
    let held = fixture.by_label(&format!("Item {HELD}")).expect("the held entry shows").rect;
    assert!(list.expand(0.5).contains_rect(held), "the held entry {held:?} is in view in the list {list:?}");
    fixture.key(Key::Space, Modifiers::NONE);
    fixture.settle();
    assert!(!list_open(&mut fixture), "Space on the lead picks and closes the list");
    assert_eq!(*fixture.data().value("value", HELD), HELD, "the lead the list opened on is the held entry");
}

/// The pointer over a row of an open list moves the lead only: the held value stays the selected option in every
/// frame, and Enter then chooses the row the pointer is on.
#[trial]
fn hovering_a_row_moves_the_lead_and_leaves_the_selected_option_held() {
    use craft_ui::testing::pointer::moved;
    let mut fixture = focused();
    fixture.key(Key::ArrowDown, Modifiers::ALT);
    fixture.settle();
    assert!(list_open(&mut fixture), "Alt+Down opens the list");
    let options = fixture.by_role(Role::LIST_BOX_OPTION);
    assert_eq!(options.len(), 4, "the list shows its four options");
    let held = options[0].node;
    let under_pointer = options[2].center();
    for step in 0..3 {
        fixture.frame(if step == 0 { vec![moved(under_pointer)] } else { Vec::new() });
        let selected: Vec<_> =
            fixture.by_role(Role::LIST_BOX_OPTION).into_iter().filter(|row| fixture.tree().selected_of(row.node) == Some(true)).collect();
        assert!(selected.len() == 1 && selected[0].node == held, "frame {step}: the held row stays the selected option");
    }
    fixture.key(Key::Enter, Modifiers::NONE);
    fixture.settle();
    assert_eq!(value(&mut fixture), 3, "the lead followed the pointer, so Enter chooses the row under it");
}

/// An entry the app takes out of the open list leaves the value alone, though the pointer was on it last: the entry now in
/// its place is no choice of the user's. An arrow key then moves the value. With `preview` on, and for an entry that the
/// wheel reached, the entry in its place is proposed, and Tab keeps it.
#[trial]
fn an_entry_that_leaves_the_open_list_moves_no_value() {
    use craft_ui::testing::pointer::{moved, wheel_lines};
    fn shrinking(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
        let entries = [Entry::new(1u8, "One"), Entry::new(2u8, "Two"), Entry::new(3u8, "Three"), Entry::new(4u8, "Four")];
        let (count, preview) = (*data.value("count", entries.len()), *data.value("preview", false));
        let select = Select::new("Pick", data.bind("value", 1u8), &entries[..count]);
        if preview { select.preview().show(ui).into() } else { select.show(ui).into() }
    }
    // The open list, which Four left while the pointer was on it last.
    let without_four = |preview: bool| {
        let mut fixture = Fixture::story(&Story::new("select_shrinking", shrinking));
        *fixture.data().value("preview", false) = preview;
        fixture.settle();
        fixture.key(Key::Tab, Modifiers::NONE);
        fixture.key(Key::ArrowDown, Modifiers::ALT);
        fixture.settle();
        let four = fixture.by_role(Role::LIST_BOX_OPTION)[3].center();
        fixture.frame(vec![moved(four)]);
        fixture.frame(vec![Event::PointerGone]);
        fixture.settle();
        assert_eq!(value(&mut fixture), if preview { 4 } else { 1 }, "the preview proposes the entry under the pointer");
        *fixture.data().value("count", 0_usize) = 3;
        fixture.settle();
        assert_eq!(fixture.by_role(Role::LIST_BOX_OPTION).len(), 3, "Four left the open list");
        fixture
    };
    let mut fixture = without_four(true);
    assert_eq!(value(&mut fixture), 3, "the entry in Four's place is proposed");
    fixture.key(Key::Tab, Modifiers::NONE);
    fixture.settle();
    assert_eq!(value(&mut fixture), 3, "Tab keeps the proposed entry");

    let mut fixture = without_four(false);
    assert_eq!(value(&mut fixture), 1, "the value stays");
    fixture.key(Key::ArrowUp, Modifiers::NONE);
    fixture.settle();
    assert_eq!(value(&mut fixture), 2, "the arrow moves the value from the entry in Four's place");
    *fixture.data().value("count", 0_usize) = 1;
    fixture.settle();
    assert_eq!(value(&mut fixture), 1, "the entry an arrow reached gives way to the one in its place");

    let mut fixture = Fixture::story(&Story::new("select_shrinking", shrinking));
    fixture.settle();
    fixture.key(Key::Tab, Modifiers::NONE);
    fixture.key(Key::ArrowDown, Modifiers::ALT);
    fixture.settle();
    let face = fixture.by_role(Role::COMBO_BOX).first().expect("the field").center();
    fixture.frame(vec![moved(face)]);
    fixture.frame(vec![wheel_lines(-3.0)]);
    assert_eq!(value(&mut fixture), 4, "the wheel proposes Four");
    *fixture.data().value("count", 0_usize) = 3;
    fixture.settle();
    assert_eq!(value(&mut fixture), 3, "the entry the wheel reached gives way to the one in its place");
    fixture.key(Key::Tab, Modifiers::NONE);
    fixture.settle();
    assert_eq!(value(&mut fixture), 3, "Tab keeps an entry of the list");
}

/// A wheel over the view beside an open list scrolls that view: the open list does not take it, stays open and keeps
/// the value.
#[trial]
fn the_wheel_beside_an_open_select_reaches_what_is_under_it() {
    use craft_ui::contract::Scroll;
    use craft_ui::testing::layout::Block;
    use craft_ui::testing::pointer::{moved, wheel_lines};
    use std::cell::RefCell;
    let value = Rc::new(RefCell::new(1u8));
    let view = Rc::new(Cell::new(egui::Rect::NOTHING));
    let mark = Rc::new(Cell::new(egui::Rect::NOTHING));
    let (held, seen, marked) = (value.clone(), view.clone(), mark.clone());
    let mut fixture = Fixture::new(move |ui| {
        let entries = [Entry::new(1u8, "One"), Entry::new(2u8, "Two"), Entry::new(3u8, "Three"), Entry::new(4u8, "Four")];
        Stack::new().fill_width().show(ui, |ui, _| {
            Select::new("Pick", Bind::bound(&mut *held.borrow_mut()), &entries).show(ui);
            Stack::new().fill_width().room_height(160.0).show(ui, |ui, _| {
                Stack::new().fill_width().scroll(Scroll::vertical()).show(ui, |ui, cx| {
                    if !ui.is_sizing_pass() {
                        seen.set(cx.rect);
                    }
                    Block::new(Vec2::new(100.0, 40.0)).show(ui);
                    let button = Button::new("Mark").show(ui).response.rect;
                    if !ui.is_sizing_pass() {
                        marked.set(button);
                    }
                    Block::new(Vec2::new(100.0, 600.0)).show(ui);
                });
            });
        });
    });
    fixture.room(Vec2::new(600.0, 400.0)).settle();
    fixture.key(Key::Tab, Modifiers::NONE);
    fixture.key(Key::ArrowDown, Modifiers::ALT);
    fixture.settle();
    assert!(list_open(&mut fixture), "Alt+Down opens the list");
    let field = fixture.by_role(Role::COMBO_BOX).first().expect("the field").rect;
    let list = fixture.by_role(Role::LIST_BOX).first().expect("the open list").rect;
    let view = view.get();
    let beside = egui::Pos2::new((field.right().max(list.right()) + view.right()) / 2.0, view.center().y);
    assert!(view.contains(beside) && !list.contains(beside), "a point {beside:?} in the view {view:?} beside the list {list:?}");
    let before = mark.get();
    fixture.frame(vec![moved(beside)]);
    fixture.frame(vec![wheel_lines(-1.0)]);
    fixture.settle();
    let after = mark.get();
    assert!(after.top() < before.top() - 0.5, "the wheel scrolled the view beside the list: {after:?}, was {before:?}");
    assert!(list_open(&mut fixture), "the list stays open");
    assert_eq!(*value.borrow(), 1, "and the value is unchanged");
}

/// One to Four with a separator between Two and Three.
fn separated(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let entries = [Entry::new(1u8, "One"), Entry::new(2u8, "Two"), Entry::separator(), Entry::new(3u8, "Three"), Entry::new(4u8, "Four")];
    Select::new("Pick", data.bind("value", 1u8), &entries).show(ui).into()
}

/// A separator draws a rule between the rows around it, lower than a row, and the keys pass over it (FW-319: it drew
/// blank room).
#[trial]
fn a_separator_in_the_list_draws_a_rule_and_the_keys_pass_over_it() {
    let mut fixture = Fixture::story(&Story::new("select_separated", separated));
    fixture.settle();
    fixture.key(Key::Tab, Modifiers::NONE);
    fixture.key(Key::ArrowDown, Modifiers::ALT);
    fixture.settle();
    let two = fixture.by_label("Two").expect("the Two row").rect;
    let three = fixture.by_label("Three").expect("the Three row").rect;
    let gap = three.top() - two.bottom();
    assert!(gap > 0.0 && gap < two.height(), "the separator is lower than a row: {gap} between rows {} high", two.height());
    let rule = fixture.shape_bounds().iter().any(|shape| {
        shape.top() >= two.bottom() - 0.5 && shape.bottom() <= three.top() + 0.5 && shape.width() > two.width() / 2.0 && shape.height() < gap
    });
    assert!(rule, "a rule across the list between Two and Three");
    fixture.key(Key::ArrowDown, Modifiers::NONE);
    fixture.key(Key::ArrowDown, Modifiers::NONE);
    fixture.settle();
    assert_eq!(value(&mut fixture), 3, "Down from Two lands on Three");
}

/// Thirteen rates, as FilmCraft's export Frame Rate list holds.
const RATES: [&str; 13] = ["10", "12", "12.5", "15", "23.976", "24", "25", "29.97", "30", "50", "59.94", "60", "120"];

/// A select over the rates, listing every option while the story's `every` is set.
fn rates(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let every = *data.value("every", false);
    let entries: Vec<Entry<u8>> = RATES.iter().enumerate().map(|(at, rate)| Entry::new(at as u8, *rate)).collect();
    let select = Select::new("Frame rate", data.bind("rate", 0u8), &entries);
    let select = if every { select.lists_every_option() } else { select };
    select.show(ui).into()
}

/// How many options of the open list of thirteen show whole in the list, with `every` set or not.
fn shown_options(every: bool) -> usize {
    let mut fixture = Fixture::story(&Story::new("select_rates", rates));
    *fixture.data().value("every", false) = every;
    fixture.room(Vec2::new(480.0, 600.0)).settle();
    let field = *fixture.by_role(Role::COMBO_BOX).first().expect("the select");
    fixture.click(&field).settle();
    let list = fixture.by_role(Role::LIST_BOX).first().copied().expect("the open list").rect;
    fixture.by_role(Role::LIST_BOX_OPTION).iter().filter(|option| list.contains_rect(option.rect)).count()
}

/// A select that lists every option opens past the dropdown's share of the window: all thirteen rates show in a window
/// whose standard dropdown stops short of them.
#[trial]
fn a_select_that_lists_every_option_shows_more_than_the_standard_list() {
    let capped = shown_options(false);
    let every = shown_options(true);
    assert!(capped < RATES.len(), "the standard list stops at its share of the window: {capped} shown");
    assert_eq!(every, RATES.len(), "every option shows: {every} of {}", RATES.len());
}

/// The optional host-submit policy on an otherwise ordinary select, including a disabled first row.
fn select_with_enter_policy(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let submit = *data.value("enter_submits", false);
    let entries = [Entry::new(0u8, "Unavailable").enabled(false), Entry::new(1u8, "One"), Entry::new(2u8, "Two"), Entry::new(3u8, "Three")];
    Select::new("Pick", data.bind("value", 1u8), &entries).enter_submits(submit).show(ui).into()
}

fn focused_enter_policy(submit: bool) -> Fixture {
    let mut fixture = Fixture::story(&Story::new("select_enter_policy", select_with_enter_policy));
    *fixture.data().value("enter_submits", false) = submit;
    fixture.settle();
    fixture.key(Key::Tab, Modifiers::NONE).settle();
    let field = fixture.by_role(Role::COMBO_BOX).first().expect("the select").node;
    assert_eq!(fixture.tree().focused_key(), field, "the select owns real focus");
    fixture
}

#[trial]
fn select_enter_policy_is_opt_in() {
    for submit in [false, true] {
        let mut fixture = focused_enter_policy(submit);
        fixture.key(Key::Enter, Modifiers::NONE).settle();
        assert_eq!(list_open(&mut fixture), !submit, "only the opted-in field leaves closed Enter to its host");
        assert_eq!(value(&mut fixture), 1, "an opening or unhandled Enter changes no value");
    }
}

#[trial]
fn select_enter_policy_preserves_moves_popup_pick_and_cancel() {
    let mut fixture = focused_enter_policy(true);
    fixture.key(Key::ArrowDown, Modifiers::NONE).settle();
    assert_eq!(value(&mut fixture), 2);
    fixture.key(Key::End, Modifiers::NONE).settle();
    assert_eq!(value(&mut fixture), 3);
    fixture.key(Key::Space, Modifiers::NONE).settle();
    assert!(list_open(&mut fixture), "Space still opens the opted-in field");
    fixture.key(Key::ArrowUp, Modifiers::NONE).settle();
    fixture.key(Key::Enter, Modifiers::NONE).settle();
    assert!(!list_open(&mut fixture), "Enter in the popup picks and closes it");
    assert_eq!(value(&mut fixture), 2);
    fixture.key(Key::Enter, Modifiers::NONE).settle();
    assert!(!list_open(&mut fixture), "closed Enter does not reopen the popup");
    assert_eq!(value(&mut fixture), 2);
    fixture.key(Key::ArrowDown, Modifiers::ALT).settle();
    assert!(list_open(&mut fixture), "Alt+Down still opens the opted-in field");
    fixture.key(Key::ArrowDown, Modifiers::NONE).settle();
    assert_eq!(value(&mut fixture), 3);
    fixture.key(Key::Escape, Modifiers::NONE).settle();
    assert!(!list_open(&mut fixture));
    assert_eq!(value(&mut fixture), 2, "Escape restores the opening value");
    fixture.key(Key::ArrowUp, Modifiers::NONE).settle();
    fixture.key(Key::ArrowUp, Modifiers::NONE).settle();
    assert_eq!(value(&mut fixture), 1, "closed navigation still skips the disabled first row");
}

/// The entries of a rack-long select: None, then 1 004 channels, one named far wider than any window.
const RACK: u16 = 1005;
/// The channel whose name is wider than the window.
const WIDE: u16 = 1003;

/// The name of rack entry `at`.
fn rack_name(at: u16) -> String {
    match at {
        0 => "None".to_owned(),
        WIDE => format!("{at} {}", "Very long channel name ".repeat(40).trim_end()),
        _ => format!("{at} Channel"),
    }
}

/// A select over a rack of [`RACK`] entries with None first, holding None.
fn rack(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let entries: Vec<Entry<u16>> = (0..RACK).map(|at| Entry::new(at, rack_name(at))).collect();
    Select::new("Channel", data.bind("value", 0u16), &entries).show(ui).into()
}

/// A single-choice list as long as a big rack lays out only the rows in view, and its keys reach every entry: End the
/// last far out of sight, Up the one wider than the window, Page Up a list's height back, Home None at the top, and
/// Enter picks (LoopCraft #115: the Envelope Controller's channel picker over 1 005 channels).
#[trial]
fn a_rack_long_list_lays_out_the_rows_in_view_and_its_keys_reach_every_entry() {
    let mut fixture = Fixture::story(&Story::new("select_rack", rack));
    fixture.room(Vec2::new(480.0, 400.0)).settle();
    fixture.key(Key::Tab, Modifiers::NONE);
    fixture.key(Key::ArrowDown, Modifiers::ALT).settle();
    let laid_out = fixture.by_role(Role::LIST_BOX_OPTION).len();
    assert!(laid_out > 0 && laid_out < usize::from(RACK), "only the rows in view are laid out: {laid_out} of {RACK}");
    let value = |fixture: &mut Fixture| *fixture.data().value("value", 0u16);

    fixture.key(Key::End, Modifiers::NONE).settle();
    assert_eq!(value(&mut fixture), RACK - 1, "End reaches the last entry");
    fixture.key(Key::ArrowUp, Modifiers::NONE).settle();
    assert_eq!(value(&mut fixture), WIDE, "Up reaches the entry wider than the window");
    let window = fixture.ctx().content_rect();
    let wide = fixture.by_label(&rack_name(WIDE)).expect("the wide row the keys reached is laid out").rect;
    assert!(window.intersects(wide), "the wide row is in view: {wide:?} in {window:?}");
    fixture.key(Key::PageUp, Modifiers::NONE).settle();
    let paged = value(&mut fixture);
    assert!(paged < WIDE - 1 && paged > 0, "Page Up goes back a list's height: {paged}");
    fixture.key(Key::Home, Modifiers::NONE).settle();
    assert_eq!(value(&mut fixture), 0, "Home reaches None at the top");
    fixture.key(Key::End, Modifiers::NONE).key(Key::Enter, Modifiers::NONE).settle();
    assert!(!list_open(&mut fixture), "Enter picks and closes the list");
    assert_eq!(value(&mut fixture), RACK - 1, "the entry Enter picked is the value");
}

/// Folders three levels deep: each name with its depth.
const FOLDERS: [(&str, usize); 3] = [("Clients", 0), ("Northern Lakes and Rivers", 1), ("Sketches of the Shore", 2)];

/// The optional text at the end of every option of a nesting trial.
const NOTE: &str = "Shared";

/// The picker whose open list a nesting trial reads.
#[derive(Clone, Copy, Debug)]
enum Picker {
    Select,
    ComboBox,
}

/// The open list of `picker` over "All" and `folders`, each at its depth, in a window `width` wide.
fn nested_list(picker: Picker, folders: &'static [(&'static str, usize)], width: f32, direction: craft_i18n::Direction) -> Fixture {
    use craft_ui::contract::{Props as _, Sizing};
    use craft_ui::pickers::ComboBox;
    let depth = |name: &str| folders.iter().find(|(folder, _)| *folder == name).map_or(0, |(_, depth)| *depth);
    let mut fixture = Fixture::new(move |ui| {
        let mut held = "All".to_owned();
        let names = std::iter::once("All").chain(folders.iter().map(|(name, _)| *name));
        let entries: Vec<Entry<String>> = names.map(|name| Entry::new(name.to_owned(), name)).collect();
        match picker {
            Picker::Select => {
                let select = Select::new("Show", Bind::given(held), &entries).sizing(Sizing::FillWidth);
                let _ = select.decorate(|name, row| row.depth(depth(name)).optional(NOTE)).show(ui);
            }
            Picker::ComboBox => {
                let combo = ComboBox::new("Show", Bind::bound(&mut held), &entries).sizing(Sizing::FillWidth);
                let _ = combo.decorate(|name, row| row.depth(depth(name)).optional(NOTE)).show(ui);
            }
        }
    });
    fixture.direction(direction).window(Vec2::new(width, 480.0)).settle();
    fixture.key(Key::Tab, Modifiers::NONE);
    fixture.key(Key::ArrowDown, Modifiers::ALT).settle();
    assert!(list_open(&mut fixture), "Alt+Down opens the list of the {picker:?}");
    fixture
}

/// How far each folder of [`FOLDERS`] starts past the one above it in the open list, in reading order, and whether a
/// name is cut.
fn level_steps(picker: Picker, width: f32, direction: craft_i18n::Direction) -> ([f32; 2], bool) {
    let fixture = nested_list(picker, &FOLDERS, width, direction);
    let label = |name: &str| fixture.texts().iter().find(|text| text.text == name).expect("the row paints its name");
    let start = |name: &str| if direction.is_rtl() { -label(name).rect.right() } else { label(name).rect.left() };
    let [top, middle, deep] = FOLDERS.map(|(name, _)| start(name));
    ([middle - top, deep - middle], FOLDERS.iter().any(|(name, _)| label(name).elided))
}

/// Nested options step in by the same amount at every level, in a list with room for every name and in one that cuts
/// the names, in both reading directions.
#[trial]
fn nested_options_step_in_evenly_in_a_wide_and_a_narrow_list() {
    use craft_i18n::Direction;
    for picker in [Picker::Select, Picker::ComboBox] {
        for direction in [Direction::Ltr, Direction::Rtl] {
            let (wide, cut) = level_steps(picker, 900.0, direction);
            assert!(!cut, "{picker:?} {direction:?}: the wide list has room for every name");
            assert!(wide[0] > 0.0 && (wide[0] - wide[1]).abs() < 0.5, "{picker:?} {direction:?}: uneven steps in a wide list: {wide:?}");
            let (narrow, cut) = level_steps(picker, 260.0, direction);
            assert!(cut, "{picker:?} {direction:?}: the narrow list cuts a name");
            assert!((narrow[0] - narrow[1]).abs() < 0.5, "{picker:?} {direction:?}: uneven steps in a narrow list: {narrow:?}");
            assert!((narrow[0] - wide[0]).abs() < 0.5, "{picker:?} {direction:?}: a narrow list keeps the step: {narrow:?}, {wide:?}");
        }
    }
}

/// The indent a nested option keeps comes off its name alone: the optional text at its end still drops out where the
/// name would get narrower than its least width, as it does on the options that are not nested.
#[trial]
fn a_nested_option_drops_its_optional_text_before_its_name_is_cut_short() {
    let notes = |width: f32| {
        let fixture = nested_list(Picker::Select, &FOLDERS, width, craft_i18n::Direction::Ltr);
        fixture.texts().iter().filter(|text| text.text == NOTE).count()
    };
    assert_eq!(notes(900.0), FOLDERS.len() + 1, "a wide list shows the text of every option");
    assert_eq!(notes(260.0), 0, "a narrow list keeps the room for the names");
}

/// An option nested deeper than the list has room for keeps the start of its name inside its row.
#[trial]
fn an_option_nested_past_the_lists_width_stays_in_its_row() {
    const DEEP: [(&str, usize); 2] = [("Clients", 0), ("Shore", 40)];
    let fixture = nested_list(Picker::Select, &DEEP, 260.0, craft_i18n::Direction::Ltr);
    let row = fixture.by_label("Shore").expect("the deep row").rect;
    let label = fixture.texts().iter().find(|text| text.text == "Shore").expect("the deep row paints its name").rect;
    assert!(label.width() > 0.0 && row.expand(0.5).contains_rect(label), "the name {label:?} is inside its row {row:?}");
}
