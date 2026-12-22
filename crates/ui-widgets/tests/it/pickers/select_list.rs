//! The open list of a Select is one gesture: the rows the keys reach are the value until Escape puts it back or Tab
//! chooses it, and typing on the closed field opens the list on the first match. The keys the list takes are its own;
//! a command or app shortcut it leaves runs and closes it.

use craft_host::{AppInfo, Host};
use craft_theme::TypeRole;
use craft_ui::buttons::Button;
use craft_ui::contract::overlay::{PopupRegion, close_popups};
use craft_ui::contract::{Bind, CommandSet, Entry, Role, Show as _, ShowContainer as _};
use craft_ui::layout_components::Stack;
use craft_ui::list::ListRow;
use craft_ui::pickers::Select;
use craft_ui::runtime::commands::Commands as _;
use craft_ui::runtime::env::with_env;
use craft_ui::testing::focus::key_release;
use craft_ui::testing::input::{key_press, text};
use craft_ui::testing::{Fixture, Story, StoryData, StoryOutput, trial};
use egui::epaint::RectShape;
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

/// Under `PickListHeading::ItalicCaption` (TextureCraft's) a group's heading reads in its options' own size, starts left
/// of their labels and stands lower than a row of theirs.
#[trial]
fn an_italic_heading_reads_in_its_options_size_and_stands_apart_from_them() {
    let roles = open_list_roles(craft_ui::pickers::PickListHeading::ItalicCaption);
    assert!(!roles.contains(&TypeRole::Caption), "the heading keeps the options' role: {roles:?}");

    let mut fixture = Fixture::story(&Story::new("select_grouped", grouped));
    fixture.root_value(craft_ui::pickers::PickListHeading::ItalicCaption);
    fixture.settle();
    fixture.key(Key::Tab, Modifiers::NONE);
    fixture.key(Key::ArrowDown, Modifiers::ALT);
    fixture.settle();
    let mut text_left = |text: &str| {
        let shapes = fixture.frame_shapes();
        let left = shapes.iter().find_map(|shape| match shape {
            egui::Shape::Text(run) if run.galley.text() == text => Some(run.pos.x),
            _ => None,
        });
        left.expect("the text is painted")
    };
    assert!(text_left("Lines") < text_left("Three"), "the heading starts left of its options");
    let (heading, option) = (fixture.by_label("Lines").expect("the heading"), fixture.by_label("Three").expect("the option"));
    assert!(heading.rect.height() < option.rect.height(), "{:?} against {:?}", heading.rect, option.rect);
}

/// The colours the rows of the open list paint under the root value `chosen`, and the list's options' states.
fn chosen_row_paint(chosen: craft_ui::list::ChosenOption) -> (Vec<egui::Color32>, Vec<egui::Color32>) {
    let mut fixture = Fixture::story(&Story::new("select_list", select));
    fixture.root_value(chosen);
    fixture.settle();
    let field = *fixture.by_role(Role::COMBO_BOX).first().expect("the select");
    fixture.click(&field).settle();
    let row = fixture.by_role(Role::LIST_BOX_OPTION).first().expect("the chosen row").rect;
    let (mut fills, mut edges) = (Vec::new(), Vec::new());
    for shape in fixture.frame_shapes() {
        if let egui::Shape::Rect(rect) = shape
            && (rect.rect.center() - row.center()).length() < 1.0
            && (rect.rect.height() - row.height()).abs() < 2.0
        {
            if rect.fill.a() > 0 {
                fills.push(rect.fill);
            }
            if rect.stroke.width > 0.0 && rect.stroke.color.a() > 0 {
                edges.push(rect.stroke.color);
            }
        }
    }
    (fills, edges)
}

/// Under `ChosenOption::Tint` (TextureCraft's) the chosen row of an open list has a fill of its own inside a quiet
/// hairline, not the default's outline in the accent.
#[trial]
fn a_tinted_chosen_option_has_a_fill_and_an_edge_of_its_own() {
    let (fills, edges) = chosen_row_paint(craft_ui::list::ChosenOption::Selected);
    assert!(!fills.is_empty() && !edges.is_empty(), "by default the chosen row has a fill and an outline: {fills:?} {edges:?}");
    let (tinted, outlined) = chosen_row_paint(craft_ui::list::ChosenOption::Tint);
    assert!(!tinted.is_empty() && tinted != fills, "the tint is a fill of its own: {tinted:?} against {fills:?}");
    assert!(!outlined.is_empty() && outlined != edges, "the tint's edge is not the accent outline: {outlined:?} against {edges:?}");
}

/// The select's field, the surface of its open list and the first row's height, with `joined` the looks of a list joined
/// to its field at the root.
fn field_and_list(joined: bool) -> (RectShape, RectShape, f32) {
    let mut fixture = Fixture::story(&Story::new("select_list", select));
    if joined {
        fixture.root_value(craft_ui::style::PopupLook::Joined);
        fixture.root_value(craft_ui::list::ChosenOption::Sunken);
    }
    fixture.settle();
    let field = *fixture.by_role(Role::COMBO_BOX).first().expect("the select");
    fixture.click(&field).settle();
    let list = fixture.by_role(Role::LIST_BOX).first().expect("the list is open").rect;
    let row = fixture.by_role(Role::LIST_BOX_OPTION).first().expect("an option").rect.height();
    let shapes = fixture.frame_shapes();
    let around = |inner: egui::Rect| {
        let edged = shapes.iter().filter_map(|shape| match shape {
            egui::Shape::Rect(rect) if rect.stroke.width > 0.0 && rect.stroke.color.a() > 0 => Some(rect),
            _ => None,
        });
        let holding = edged.filter(|rect| rect.rect.expand(1.0).contains_rect(inner));
        holding.min_by(|a, b| a.rect.area().total_cmp(&b.rect.area())).cloned()
    };
    (around(field.rect).expect("the field's box"), around(list).expect("the list's box"), row)
}

/// Under `PopupLook::Joined` an open list and its field are two boxes of one look that touch, and the options are lower
/// than another list's.
#[trial]
fn a_joined_list_stands_under_its_field_in_the_same_box() {
    let (field, list, row) = field_and_list(true);
    let (other_field, other_list, other_row) = field_and_list(false);
    assert_eq!(field.stroke.color, list.stroke.color, "one edge");
    assert_eq!(field.corner_radius, list.corner_radius, "one corner");
    assert!((list.rect.top() - field.rect.bottom()).abs() < 1.0, "{:?} under {:?}", list.rect, field.rect);
    assert!((list.rect.width() - field.rect.width()).abs() < 1.0, "{:?} as wide as {:?}", list.rect, field.rect);
    assert_ne!(other_field.stroke.color, other_list.stroke.color, "by default the open field has an edge of its own");
    assert!(row < other_row, "{row} against {other_row}");
}

/// A `ChosenOption::Sunken` row is marked by a fill alone, another than the tint's.
#[trial]
fn a_sunken_chosen_option_has_a_fill_and_no_edge() {
    let (fills, edges) = chosen_row_paint(craft_ui::list::ChosenOption::Sunken);
    let (tinted, _) = chosen_row_paint(craft_ui::list::ChosenOption::Tint);
    assert!(!fills.is_empty() && fills != tinted, "{fills:?} against {tinted:?}");
    assert!(edges.is_empty(), "{edges:?}");
}

/// `Select::snug_rows` starts the labels of a tinted list nearer the edge of their fills than its other lists do.
#[trial]
fn snug_rows_start_their_labels_nearer_the_edge() {
    fn gap(story: fn(&mut Ui, &mut StoryData) -> StoryOutput) -> f32 {
        let mut fixture = Fixture::story(&Story::new("select_rows", story));
        fixture.root_value(craft_ui::list::ChosenOption::Tint);
        fixture.settle();
        fixture.key(Key::Tab, Modifiers::NONE);
        fixture.key(Key::ArrowDown, Modifiers::ALT);
        fixture.settle();
        let row = fixture.by_role(Role::LIST_BOX_OPTION).first().expect("an option").rect;
        let shapes = fixture.frame_shapes();
        let label = shapes.iter().find_map(|shape| match shape {
            egui::Shape::Text(run) if row.contains(run.visual_bounding_rect().center()) => Some(run.pos.x),
            _ => None,
        });
        label.expect("the option's label") - row.left()
    }
    let plain =
        gap(|ui, data| Select::new("Mode", data.bind("chosen", 1u8), &[Entry::new(1u8, "One"), Entry::new(2, "Two")]).menu_rows().show(ui).into());
    let snug = gap(|ui, data| {
        Select::new("Mode", data.bind("chosen", 1u8), &[Entry::new(1u8, "One"), Entry::new(2, "Two")]).menu_rows().snug_rows().show(ui).into()
    });
    assert!(snug < plain, "{snug} against {plain}");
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

/// The open list of the thirteen rates, and its field, with the field in the middle of a window too low to hold the list
/// on either side of it.
fn centred_rates(over: bool) -> (egui::Rect, egui::Rect) {
    let mut fixture = Fixture::new(move |ui| {
        ui.add_space(200.0);
        let entries: Vec<Entry<u8>> = RATES.iter().enumerate().map(|(at, rate)| Entry::new(at as u8, *rate)).collect();
        let select = Select::new("Frame rate", Bind::given(0u8), &entries).lists_every_option();
        let _ = if over { select.list_over_field().show(ui) } else { select.show(ui) };
    });
    fixture.window(Vec2::new(480.0, 420.0)).settle();
    let field = *fixture.by_role(Role::COMBO_BOX).first().expect("the select");
    fixture.click(&field).settle();
    (fixture.by_role(Role::LIST_BOX).first().copied().expect("the open list").rect, field.rect)
}

/// A list too tall for either side of its field slides over the field with `list_over_field`, and is taller for it; by
/// default it stays clear of the field.
#[trial]
fn a_list_over_its_field_uses_more_of_the_window() {
    let (beside, field) = centred_rates(false);
    assert!(!beside.shrink(1.0).intersects(field), "by default the list stays clear of its field: {beside:?} {field:?}");
    let (over, _) = centred_rates(true);
    assert!(over.height() > beside.height() + 1.0, "over the field the list is taller: {over:?} against {beside:?}");
}

/// The height of the open list of the thirteen rates where popups are kept to a band of the window, as an app's shell
/// keeps them between its bars.
fn list_height_between_bars(over: bool) -> f32 {
    let mut fixture = Fixture::new(move |ui| {
        let band = egui::Rect::from_min_max(egui::pos2(0.0, 80.0), egui::pos2(480.0, 340.0));
        with_env(
            ui,
            |scope| {
                scope.values.set(PopupRegion::new(Some(band)));
            },
            |ui| {
                ui.add_space(200.0);
                let entries: Vec<Entry<u8>> = RATES.iter().enumerate().map(|(at, rate)| Entry::new(at as u8, *rate)).collect();
                let select = Select::new("Frame rate", Bind::given(0u8), &entries).lists_every_option();
                let _ = if over { select.list_over_field().show(ui) } else { select.show(ui) };
            },
        );
    });
    fixture.window(Vec2::new(480.0, 420.0)).settle();
    let field = *fixture.by_role(Role::COMBO_BOX).first().expect("the select");
    fixture.click(&field).settle();
    fixture.by_role(Role::LIST_BOX).first().expect("the open list").rect.height()
}

/// A list over its field may cover the bars of the app's shell; another list stays between them.
#[trial]
fn a_list_over_its_field_reaches_past_the_shells_bars() {
    const BETWEEN_BARS: f32 = 260.0;
    assert!(list_height_between_bars(false) <= BETWEEN_BARS, "by default the list stays between the bars");
    assert!(list_height_between_bars(true) > BETWEEN_BARS, "over the field it takes more than the room between them");
}

/// The height of an option of the open list, as a menu's row or not, in an app whose menu rows are taller than its items.
fn option_height(menu_rows: bool) -> f32 {
    let mut fixture = Fixture::new(move |ui| {
        let entries = [Entry::new(1u8, "One"), Entry::new(2u8, "Two")];
        let select = Select::new("Pick", Bind::given(1u8), &entries);
        let _ = if menu_rows { select.menu_rows().show(ui) } else { select.show(ui) };
    });
    let mut sizes = craft_theme::AppSizes::default();
    sizes.all.insert("size.row.menu".to_owned(), craft_theme::SizeValue::Number(44.0));
    let mut root = craft_ui::runtime::env::RootEnv::default();
    root.sizes = Arc::new(sizes);
    fixture.root(root).settle();
    let field = *fixture.by_role(Role::COMBO_BOX).first().expect("the select");
    fixture.click(&field).settle();
    fixture.by_role(Role::LIST_BOX_OPTION).first().expect("an option").rect.height()
}

/// A select with `menu_rows` opens a list whose options stand as high as the app's menu rows; another select's options
/// keep the height of a list item.
#[trial]
fn a_select_with_menu_rows_lists_its_options_a_menu_row_high() {
    let (item, menu) = (option_height(false), option_height(true));
    assert!(menu > item + 10.0, "a menu row is taller than an item: {menu} against {item}");
}

/// The width of the closed box under `look` for a short pick among longer entries.
fn closed_width(look: craft_ui::pickers::SelectLook) -> f32 {
    let mut fixture = Fixture::new(move |ui| {
        let entries = [Entry::new(1u8, "One"), Entry::new(2u8, "A much longer entry than that")];
        let _ = Select::new("Pick", Bind::given(1u8), &entries).look(look).show(ui);
    });
    fixture.room(Vec2::new(600.0, 400.0)).settle();
    fixture.by_role(Role::COMBO_BOX).first().expect("the select").rect.width()
}

/// The plain text and the button looks fit the pick they show, where a field keeps its widest entry's width, and a
/// button keeps a least width over plain text.
#[trial]
fn plain_text_and_button_selects_fit_their_pick() {
    use craft_ui::pickers::SelectLook;
    let (field, button, plain) = (closed_width(SelectLook::Field), closed_width(SelectLook::Button), closed_width(SelectLook::PlainText));
    assert!(plain < button && button < field, "plain text {plain}, a button {button}, a field {field}");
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
