//! The style options editor: a row left out of the style takes no input, and its check includes it; as the page of a
//! dialog it leaves the title and the close button to the dialog, and keeps the Enter that ends an edit.

use std::cell::RefCell;
use std::rc::Rc;

use craft_behavior::EditEvent;
use craft_text::ui::character::{
    BaselinePosition, Caps, CharacterChange, CharacterValues, Kerning, Leading, ParagraphChange, ParagraphValues, StyleAttribute, StyleOptionValues,
    StyleOptionsChange, TextStyleOptions,
};
use craft_ui::contract::Bind;
use craft_ui::patterns::form_dialogs::FormDialog;
use craft_ui::testing::{Fixture, trial};
use craft_ui::text::{NumberEnter, RangeAlert};
use egui::{Key, Modifiers, Rect};

use super::character_invalid_entry::region_host;

/// The changes the edits carry, in order.
fn changes(edits: &RefCell<Vec<EditEvent<StyleOptionsChange>>>) -> Vec<StyleOptionsChange> {
    edits.borrow().iter().filter_map(|edit| edit.value().cloned()).collect()
}

#[trial]
fn a_row_left_out_of_the_style_takes_no_input_and_its_check_includes_it() {
    let character = CharacterValues { size: Some(12.0), ..Default::default() };
    let values = StyleOptionValues::new("Emphasis", character);
    let edits = Rc::new(RefCell::new(Vec::new()));
    let sink = edits.clone();
    let mut fixture = Fixture::new(move |ui| {
        let out = TextStyleOptions::new("Style Options", &values, &[StyleAttribute::Size], &[], &[]).show(ui);
        sink.borrow_mut().extend(out.edits);
    });
    fixture.idle(10);

    let size = fixture.by_label("Font size").expect("the Size field is shown");
    fixture.click(&size).idle(2);
    fixture.type_text("20");
    fixture.key(Key::Enter, Modifiers::NONE);
    fixture.idle(4);
    assert!(changes(&edits).is_empty(), "a row that is not included takes no input: {:?}", changes(&edits));

    let include = fixture.by_label("Include Font size").expect("the include check is shown");
    fixture.click(&include).idle(4);
    assert_eq!(changes(&edits), vec![StyleOptionsChange::include(StyleAttribute::Size, true)], "the check of a row that is not included includes it");
}

/// The value of [`dialog`]: a style's name and size.
#[derive(Clone, Debug, Default, PartialEq)]
struct Style {
    name: String,
    size: f32,
}

/// A dialog around the editor, shown as its page or with the editor's own title row; how often its OK answered, and the
/// style it holds.
fn dialog(page: bool) -> (Fixture, Rc<RefCell<(u32, Style)>>) {
    let state = Rc::new(RefCell::new((0, Style { name: "Emphasis".into(), size: 12.0 })));
    let held = state.clone();
    let mut fixture = Fixture::new(move |ui| {
        let (oks, style) = &mut *held.borrow_mut();
        let mut opened = true;
        let shown = FormDialog::new("Style", Bind::bound(style)).opened(Bind::bound(&mut opened)).show(ui, |ui, _, style| {
            let character = CharacterValues { size: Some(style.size), ..Default::default() };
            let mut values = StyleOptionValues::new(style.name.clone(), character);
            values.included = vec![StyleAttribute::Size];
            let editor = TextStyleOptions::new("Style Options", &values, &[StyleAttribute::Size], &[], &[]);
            let out = if page { editor.page("Basic Character Formats") } else { editor }.show(ui);
            for change in out.edits.iter().filter_map(EditEvent::value).cloned().collect::<Vec<_>>() {
                match change {
                    StyleOptionsChange::Rename(name) => style.name = name,
                    StyleOptionsChange::Character(CharacterChange::Size(size)) => style.size = size,
                    _ => {}
                }
            }
            true
        });
        *oks += u32::from(shown.accepted.is_some());
    });
    fixture.idle(10);
    (fixture, state)
}

#[trial]
fn on_a_dialog_page_the_enter_that_ends_an_edit_stays_in_its_field() {
    for (field, typed) in [("Font size", "20"), ("Style name", "Strong")] {
        let (mut fixture, state) = dialog(true);
        let target = fixture.by_label(field).expect(field);
        fixture.click(&target).idle(2);
        fixture.key(Key::A, Modifiers::COMMAND).type_text(typed).key(Key::Enter, Modifiers::NONE).idle(4);
        assert_eq!(state.borrow().0, 0, "{field}: the first Enter only commits");
        let style = state.borrow().1.clone();
        let committed = match field {
            "Style name" => style.name == typed,
            _ => style.size == 20.0,
        };
        assert!(committed, "{field}: the first Enter commits: {style:?}");
        fixture.key(Key::Enter, Modifiers::NONE).idle(4);
        assert_eq!(state.borrow().0, 1, "{field}: the second Enter is OK");
    }
}

#[trial]
fn a_dialog_page_keeps_every_enter_in_a_number_field_of_an_app_that_asks_for_it() {
    let (mut fixture, state) = dialog(true);
    fixture.root_value(NumberEnter::Commits).idle(2);
    let size = fixture.by_label("Font size").expect("Font size");
    fixture.click(&size).idle(2);
    fixture.key(Key::Enter, Modifiers::NONE).idle(4);
    assert_eq!(state.borrow().0, 0, "an Enter with no edit under way stays in the field too");
}

#[trial]
fn on_a_dialog_page_the_field_stands_right_beside_its_check() {
    let gap = |page| {
        let (fixture, _) = dialog(page);
        let rect = |label| fixture.by_label(label).expect(label).rect;
        rect("Font size").left() - rect("Include Font size").right()
    };
    let (page, own) = (gap(true), gap(false));
    assert!(page >= 0.0, "the check does not cover the field: {page}");
    assert!(page < own, "and the field has the room between them: {page}, {own} without a page");
}

#[trial]
fn a_dialog_page_names_itself_and_has_no_close_button_of_its_own() {
    let closes = |page| {
        let (fixture, _) = dialog(page);
        let heading = fixture.texts().iter().any(|text| text.text.contains("Basic Character Formats"));
        let tree = fixture.tree();
        let closes = tree.keys().into_iter().filter(|node| tree.name_of(*node) == Some("Close")).count();
        (heading, closes)
    };
    let (own, page) = (closes(false), closes(true));
    assert!(page.0 && !own.0, "only a page has the heading");
    assert_eq!(page.1 + 1, own.1, "a page has no close button beside the dialog's");
}

/// The rows this editor adds for kerning, case, position and Roman alignment, among their neighbours.
const FORMATS: [StyleAttribute; 7] = [
    StyleAttribute::Size,
    StyleAttribute::Kerning,
    StyleAttribute::Tracking,
    StyleAttribute::Case,
    StyleAttribute::Position,
    StyleAttribute::Color,
    StyleAttribute::UprightRoman,
];

/// The values [`formats`] shows, and the last change made to them.
type Formats = Rc<RefCell<(CharacterValues, Option<CharacterChange>)>>;

/// The [`FORMATS`] of a style that sets them all, kept in step with the edits, and the last change.
fn formats() -> (Fixture, Formats) {
    let mut start = CharacterValues::default();
    (start.size, start.tracking) = (Some(12.0), Some(0.0));
    start.kerning = Some(Kerning::Manual(35.0));
    (start.caps, start.position, start.upright_roman) = (Some(Caps::Normal), Some(BaselinePosition::Normal), Some(false));
    let state = Rc::new(RefCell::new((start, None)));
    let held = state.clone();
    let mut fixture = Fixture::new(move |ui| {
        let (character, last) = &mut *held.borrow_mut();
        let mut values = StyleOptionValues::new("Emphasis", character.clone());
        values.included = FORMATS.to_vec();
        for event in TextStyleOptions::new("Style Options", &values, &FORMATS, &[], &[]).show(ui).edits {
            let (EditEvent::Set { after, .. } | EditEvent::Commit { after, .. }) = event else { continue };
            let StyleOptionsChange::Character(change) = after else { continue };
            match &change {
                CharacterChange::Kerning(kerning) => character.kerning = Some(*kerning),
                CharacterChange::Caps(caps) => character.caps = Some(*caps),
                CharacterChange::Position(position) => character.position = Some(*position),
                CharacterChange::UprightRoman(upright) => character.upright_roman = Some(*upright),
                _ => {}
            }
            *last = Some(change);
        }
    });
    // The typed numbers have a decimal point, whatever the machine's region is.
    fixture.host(region_host("en-US"));
    fixture.idle(10);
    (fixture, state)
}

#[trial]
fn kerning_shares_the_line_of_tracking_below_size_and_the_other_rows_follow() {
    let (fixture, _) = formats();
    let rect = |label: &str| -> Rect { fixture.by_label(label).expect(label).rect };
    let (size, kerning, tracking) = (rect("Font size"), rect("Kerning"), rect("Tracking"));
    assert!(kerning.top() >= size.bottom() && kerning.right() <= tracking.left(), "{size} {kerning} {tracking}");
    assert!(kerning.y_range().contains(tracking.center().y), "one line: {kerning} {tracking}");
    for (row, field) in [("Include Kerning", kerning), ("Include Tracking", tracking)] {
        assert!(rect(row).right() <= field.left(), "the check stands clear of its field: {} {field}", rect(row));
    }
    let below = ["Tracking", "Case", "Position", "Text color", "Standard vertical Roman alignment"].map(rect);
    assert!(below.windows(2).all(|pair| pair[1].top() >= pair[0].bottom()), "{below:?}");
}

#[trial]
fn kerning_takes_a_name_or_a_whole_number_and_stops_at_its_ends() {
    let (mut fixture, state) = formats();
    for (typed, kerning) in [
        ("Optical", Kerning::Optical),
        ("-120", Kerning::Manual(-120.0)),
        ("12.6", Kerning::Manual(13.0)),
        ("12.4999999", Kerning::Manual(12.0)),
        ("20000", Kerning::Manual(10000.0)),
        ("-2000", Kerning::Manual(-1000.0)),
        ("Metrics", Kerning::Metrics),
    ] {
        let field = fixture.by_label("Kerning").expect("the Kerning field");
        fixture.click(&field).idle(2);
        fixture.key(Key::A, Modifiers::COMMAND).type_text(typed).key(Key::Enter, Modifiers::NONE).idle(4);
        assert_eq!(state.borrow().1, Some(CharacterChange::Kerning(kerning)), "{typed}");
    }
}

#[trial]
fn case_position_and_roman_alignment_report_their_choice() {
    let (mut fixture, state) = formats();
    for (field, choice, change) in [
        ("Case", "Small Caps", CharacterChange::Caps(Caps::SmallCaps)),
        ("Case", "Normal", CharacterChange::Caps(Caps::Normal)),
        ("Position", "Subscript", CharacterChange::Position(BaselinePosition::Subscript)),
    ] {
        let select = fixture.by_label(field).expect(field);
        fixture.click(&select).idle(6);
        let row = fixture.by_label(choice).expect(choice);
        fixture.click(&row).idle(6);
        assert_eq!(state.borrow().1, Some(change), "{field}: {choice}");
    }
    for upright in [true, false] {
        let check = fixture.by_label("Standard vertical Roman alignment").expect("the check");
        fixture.click(&check).idle(4);
        assert_eq!(state.borrow().1, Some(CharacterChange::UprightRoman(upright)));
    }
}

/// photocraft#29166: a paragraph style's options have no include checks.
#[trial]
fn unchecked_rows_take_input_without_an_include_check() {
    let mut character = CharacterValues::default();
    (character.size, character.underline, character.vertical_scale) = (Some(12.0), Some(false), Some(100.0));
    character.kerning = Some(Kerning::Manual(50.0));
    let values = StyleOptionValues::new("Heading", character);
    let edits = Rc::new(RefCell::new(Vec::new()));
    let sink = edits.clone();
    let rows = [StyleAttribute::Size, StyleAttribute::Underline, StyleAttribute::VerticalScale, StyleAttribute::Kerning];
    let mut fixture = Fixture::new(move |ui| {
        let out = TextStyleOptions::new("Style Options", &values, &rows, &[], &[]).unchecked().show(ui);
        sink.borrow_mut().extend(out.edits.into_iter().filter(|edit| matches!(edit, EditEvent::Set { .. } | EditEvent::Commit { .. })));
    });
    fixture.idle(10);
    assert!(fixture.by_label("Include Font size").is_none(), "no include check");
    let size = fixture.by_label("Font size").expect("the Size field");
    fixture.click(&size).idle(2);
    fixture.key(Key::A, Modifiers::COMMAND).type_text("20").key(Key::Enter, Modifiers::NONE).idle(4);
    assert_eq!(changes(&edits).last(), Some(&StyleOptionsChange::Character(CharacterChange::Size(20.0))));
    let underline = fixture.by_label("Underline").expect("the Underline checkbox");
    fixture.click(&underline).idle(4);
    assert_eq!(changes(&edits).last(), Some(&StyleOptionsChange::Character(CharacterChange::Underline(true))));
    let before = changes(&edits).len();
    let scale = fixture.by_label("Vertical scale").expect("the scale");
    fixture.click(&scale).idle(2);
    fixture.key(Key::A, Modifiers::COMMAND).type_text("150").key(Key::Enter, Modifiers::NONE).idle(4);
    let scaled = StyleOptionsChange::Character(CharacterChange::VerticalScale(150.0));
    assert_eq!(changes(&edits)[before..], [scaled], "the edit alone includes the scale");
    let kerning = fixture.by_label("Kerning").expect("the Kerning field");
    fixture.click(&kerning).idle(2);
    fixture.key(Key::A, Modifiers::COMMAND).key(Key::Delete, Modifiers::NONE).key(Key::Tab, Modifiers::NONE).idle(4);
    let emptied = StyleOptionsChange::Character(CharacterChange::Kerning(Kerning::Metrics));
    assert_eq!(changes(&edits).last(), Some(&emptied), "an emptied kerning is Metrics");
}

/// photocraft#29170: without include checks a missing language is no mix of several, as in the Character controls.
#[trial]
fn an_unchecked_language_the_text_does_not_have_is_blank() {
    let mut fixture = Fixture::new(|ui| {
        let values = StyleOptionValues::new("Heading", CharacterValues::default());
        let languages = [("en".to_owned(), "English".to_owned())];
        TextStyleOptions::new("Style Options", &values, &[StyleAttribute::Language], &[], &[]).languages(&languages).unchecked().show(ui);
    });
    fixture.host(region_host("en-US"));
    fixture.idle(10);
    let language = fixture.by_label("Language").expect("the Language field is shown");
    let mix = |fixture: &Fixture| fixture.texts().iter().any(|run| ["Mixed", "Multiple"].contains(&run.text.as_str()));
    assert!(fixture.texts().iter().any(|run| run.text == "—"), "the closed field shows the dash");
    assert!(!mix(&fixture), "a blank face");
    fixture.click(&language).idle(10);
    assert!(fixture.by_label("English").is_some(), "the list is open and offers the language");
    assert!(!mix(&fixture), "the open list has no greyed row for a missing language");
}

/// The number fields under test.
const NUMBERS: [StyleAttribute; 5] =
    [StyleAttribute::Size, StyleAttribute::Leading, StyleAttribute::Kerning, StyleAttribute::Tracking, StyleAttribute::BaselineShift];

/// What [`numbers`] keeps: the values as edited, and every report the editor gave.
#[derive(Default)]
struct Numbers {
    values: CharacterValues,
    out_of_range: Vec<RangeAlert>,
    invalid: Vec<RangeAlert>,
}

/// The [`NUMBERS`] of a style of size 21 with automatic leading, kept in step with the edits.
fn numbers(checked: bool) -> (Fixture, Rc<RefCell<Numbers>>) {
    let mut start = Numbers::default();
    let c = &mut start.values;
    (c.size, c.leading, c.kerning) = (Some(21.0), Some(Leading::Auto), Some(Kerning::Manual(0.0)));
    (c.tracking, c.baseline_shift) = (Some(0.0), Some(0.0));
    let state = Rc::new(RefCell::new(start));
    let held = state.clone();
    let mut fixture = Fixture::new(move |ui| {
        let mut state = held.borrow_mut();
        let mut values = StyleOptionValues::new("Emphasis", state.values.clone());
        values.included = NUMBERS.to_vec();
        let editor = TextStyleOptions::new("Style Options", &values, &NUMBERS, &[], &[]);
        let out = if checked { editor.checked_entries() } else { editor }.show(ui);
        for event in out.edits {
            let (EditEvent::Set { after, .. } | EditEvent::Commit { after, .. }) = event else { continue };
            match after {
                StyleOptionsChange::Character(CharacterChange::Size(v)) => state.values.size = Some(v),
                StyleOptionsChange::Character(CharacterChange::Leading(v)) => state.values.leading = Some(v),
                StyleOptionsChange::Character(CharacterChange::Kerning(v)) => state.values.kerning = Some(v),
                StyleOptionsChange::Character(CharacterChange::Tracking(v)) => state.values.tracking = Some(v),
                StyleOptionsChange::Character(CharacterChange::BaselineShift(v)) => state.values.baseline_shift = Some(v),
                _ => {}
            }
        }
        state.out_of_range.extend(out.out_of_range);
        state.invalid.extend(out.invalid_size);
    });
    fixture.host(region_host("en-US"));
    fixture.idle(10);
    (fixture, state)
}

fn enter(fixture: &mut Fixture, field: &str, typed: &str) {
    let target = fixture.by_label(field).expect(field);
    fixture.click(&target).idle(2);
    fixture.key(Key::A, Modifiers::COMMAND).type_text(typed).key(Key::Enter, Modifiers::NONE).idle(4);
}

/// The number the style holds for `field`.
fn held(values: &CharacterValues, field: &str) -> Option<f32> {
    match field {
        "Font size" => values.size,
        "Leading" => values.leading.and_then(|leading| if let Leading::Fixed(points) = leading { Some(points) } else { None }),
        "Kerning" => values.kerning.and_then(|kerning| if let Kerning::Manual(number) = kerning { Some(number) } else { None }),
        "Tracking" => values.tracking,
        _ => values.baseline_shift,
    }
}

#[trial]
fn checked_entries_report_a_clamped_number_once_with_the_range_of_its_field() {
    // Unchecked, size and leading end at 0.1 pt; every other end is the same.
    for (field, typed, (low, high), kept, unchecked) in [
        ("Font size", "2000", (0.01, 1296.0), 1296.0, 1296.0),
        ("Font size", "0", (0.01, 1296.0), 0.01, 0.1),
        ("Leading", "6000", (0.01, 5000.0), 5000.0, 5000.0),
        ("Leading", "0", (0.01, 5000.0), 0.01, 0.1),
        ("Kerning", "20000", (-1000.0, 10000.0), 10000.0, 10000.0),
        ("Tracking", "-2000", (-1000.0, 10000.0), -1000.0, -1000.0),
        ("Baseline shift", "9000", (-1296.0, 1296.0), 1296.0, 1296.0),
    ] {
        for checked in [true, false] {
            let (mut fixture, state) = numbers(checked);
            enter(&mut fixture, field, typed);
            let state = state.borrow();
            let ranges: Vec<(f64, f64)> = state.out_of_range.iter().map(|alert| (*alert.range.start(), *alert.range.end())).collect();
            assert_eq!(ranges.len(), usize::from(checked), "{field} {typed}, checked {checked}: {ranges:?}");
            assert!(ranges.iter().all(|(l, h)| (l - low).abs() < 1e-6 && (h - high).abs() < 1e-6), "{field} {typed}: {ranges:?}");
            assert_eq!(held(&state.values, field), Some(if checked { kept } else { unchecked }), "{field} {typed}, checked {checked}");
            assert!(state.invalid.is_empty(), "{field} {typed}");
        }
    }
}

#[trial]
fn checked_entries_take_fine_points_typed_auto_and_whole_tracking() {
    let (mut fixture, state) = numbers(true);
    let read = |fixture: &Fixture| fixture.texts().iter().any(|text| text.text.contains("(Auto)"));
    assert!(read(&fixture), "automatic leading reads as its name");
    enter(&mut fixture, "Leading", "30");
    assert_eq!(state.borrow().values.leading, Some(Leading::Fixed(30.0)));
    assert!(!read(&fixture));
    enter(&mut fixture, "Leading", "Auto");
    assert_eq!(state.borrow().values.leading, Some(Leading::Auto));
    enter(&mut fixture, "Tracking", "12.5");
    assert_eq!(state.borrow().values.tracking, Some(13.0));
    enter(&mut fixture, "Font size", "0.01");
    assert_eq!(state.borrow().values.size, Some(0.01));
    let state = state.borrow();
    assert!(state.out_of_range.is_empty() && state.invalid.is_empty(), "values in range report nothing");
}

#[trial]
fn checked_entries_report_text_that_is_no_size_and_keep_the_size() {
    // "12abc" has a numeric prefix: the prefix is not committed either.
    for typed in ["abc", "12abc"] {
        for (checked, reports) in [(true, 1), (false, 0)] {
            for leave in [Key::Enter, Key::Tab] {
                let (mut fixture, state) = numbers(checked);
                let target = fixture.by_label("Font size").expect("the size field");
                fixture.click(&target).idle(2);
                fixture.key(Key::A, Modifiers::COMMAND).type_text(typed).key(leave, Modifiers::NONE).idle(4);
                let state = state.borrow();
                assert_eq!((state.values.size, state.invalid.len()), (Some(21.0), reports), "{typed:?}, checked {checked}, {leave:?}");
            }
        }
    }
}

#[trial]
fn checked_entries_step_the_size_by_ten_with_shift() {
    let stepped = |checked: bool, keys: &[Key]| {
        let (mut fixture, state) = numbers(checked);
        let target = fixture.by_label("Font size").expect("the size field");
        fixture.click(&target).idle(2);
        for key in keys {
            fixture.key(*key, Modifiers::SHIFT).idle(4);
        }
        state.borrow().values.size
    };
    assert_eq!(stepped(true, &[Key::ArrowUp]), Some(31.0));
    assert_eq!(stepped(true, &[Key::ArrowDown]), Some(11.0));
    assert_eq!(stepped(true, &[Key::ArrowDown; 3]), Some(0.01), "held at the low end");
    assert_eq!(stepped(false, &[Key::ArrowUp]), Some(30.0), "unchecked, the next multiple of ten");
}

/// The options of a paragraph style over `kept`, its size and paragraph values, with every edit, clamp report and
/// refused text (of the size, of an indent).
#[derive(Default)]
struct Paragraph {
    size: Option<f32>,
    kept: ParagraphValues,
    edits: usize,
    out_of_range: Vec<RangeAlert>,
    invalid: Vec<&'static str>,
}

const PARAGRAPH_ROWS: [StyleAttribute; 6] = [
    StyleAttribute::Size,
    StyleAttribute::StartIndent,
    StyleAttribute::EndIndent,
    StyleAttribute::FirstLineIndent,
    StyleAttribute::SpaceBefore,
    StyleAttribute::SpaceAfter,
];

/// A style of size 21 with 40 pt in every indent and space, kept in step with the edits.
fn paragraph() -> (Fixture, Rc<RefCell<Paragraph>>) {
    let at = Some(40.0);
    let kept =
        ParagraphValues { start_indent: at, end_indent: at, first_line_indent: at, space_before: at, space_after: at, ..ParagraphValues::default() };
    let state = Rc::new(RefCell::new(Paragraph { size: Some(21.0), kept, ..Paragraph::default() }));
    let held = state.clone();
    let mut fixture = Fixture::new(move |ui| {
        let mut state = held.borrow_mut();
        let mut values = StyleOptionValues::new("Body", CharacterValues { size: state.size, ..CharacterValues::default() });
        values.paragraph = Some(state.kept.clone());
        values.included = PARAGRAPH_ROWS.to_vec();
        let out = TextStyleOptions::new("Style Options", &values, &PARAGRAPH_ROWS, &[], &[]).checked_entries().show(ui);
        for event in out.edits {
            let (EditEvent::Set { after, .. } | EditEvent::Commit { after, .. }) = event else { continue };
            state.edits += 1;
            match after {
                StyleOptionsChange::Character(CharacterChange::Size(v)) => state.size = Some(v),
                StyleOptionsChange::Paragraph(ParagraphChange::StartIndent(v)) => state.kept.start_indent = Some(v),
                StyleOptionsChange::Paragraph(ParagraphChange::EndIndent(v)) => state.kept.end_indent = Some(v),
                StyleOptionsChange::Paragraph(ParagraphChange::FirstLineIndent(v)) => state.kept.first_line_indent = Some(v),
                StyleOptionsChange::Paragraph(ParagraphChange::SpaceBefore(v)) => state.kept.space_before = Some(v),
                StyleOptionsChange::Paragraph(ParagraphChange::SpaceAfter(v)) => state.kept.space_after = Some(v),
                _ => {}
            }
        }
        state.out_of_range.extend(out.out_of_range);
        state.invalid.extend(out.invalid_size.map(|_| "size"));
        state.invalid.extend(out.invalid_indent.map(|_| "indent"));
    });
    fixture.host(region_host("en-US"));
    fixture.idle(10);
    (fixture, state)
}

const INDENTS: [&str; 3] = ["Indent left margin", "Indent right margin", "Indent first line"];
const SPACES: [&str; 2] = ["Add space before paragraph", "Add space after paragraph"];

/// The points the style holds for `field`.
fn held_paragraph(state: &Paragraph, field: &str) -> Option<f32> {
    let kept = &state.kept;
    match field {
        "Indent left margin" => kept.start_indent,
        "Indent right margin" => kept.end_indent,
        "Indent first line" => kept.first_line_indent,
        "Add space before paragraph" => kept.space_before,
        _ => kept.space_after,
    }
}

/// storytold/photocraft#29178.
#[trial]
fn a_paragraph_style_reports_refused_entries_of_its_rows() {
    for field in INDENTS.into_iter().chain(SPACES) {
        let (mut fixture, state) = paragraph();
        enter(&mut fixture, field, "2000");
        assert_eq!((state.borrow().out_of_range.len(), held_paragraph(&state.borrow(), field)), (1, Some(1296.0)), "{field}");
        enter(&mut fixture, field, "12");
        let edits = state.borrow().edits;
        enter(&mut fixture, field, "abc");
        let state = state.borrow();
        let reported: &[&str] = if INDENTS.contains(&field) { &["indent"] } else { &[] };
        assert_eq!((state.edits, held_paragraph(&state, field)), (edits, Some(12.0)), "{field}: refused text changes nothing");
        assert_eq!((state.out_of_range.len(), &state.invalid[..]), (1, reported), "{field}");
    }
}

/// storytold/photocraft#29178: only the left indent has steps of its own, and the size keeps a panel's.
#[trial]
fn a_paragraph_style_steps_its_left_indent_finely() {
    let stepped = |start: f32, field: &str, presses: &[(Key, Modifiers)]| {
        let (mut fixture, state) = paragraph();
        state.borrow_mut().kept.start_indent = Some(start);
        fixture.idle(2);
        let target = fixture.by_label(field).expect(field);
        fixture.click(&target).idle(2);
        for (key, modifiers) in presses {
            fixture.key(*key, *modifiers).idle(4);
        }
        let shown = fixture.texts().iter().any(|text| text.text.contains("40.55"));
        let state = state.borrow();
        assert!(state.out_of_range.is_empty(), "a step at the limit is no typed value");
        (if field == "Font size" { state.size } else { held_paragraph(&state, field) }, shown)
    };
    let (none, shift) = (Modifiers::NONE, Modifiers::SHIFT);
    let left = "Indent left margin";
    assert_eq!(stepped(40.0, left, &[(Key::ArrowUp, none)]).0, Some(40.05));
    assert_eq!(stepped(40.0, left, &[(Key::ArrowUp, none), (Key::ArrowUp, shift)]), (Some(40.55), true), "both decimals show");
    assert_eq!(stepped(40.55, left, &[(Key::ArrowDown, shift), (Key::ArrowDown, none)]).0, Some(40.0));
    assert_eq!(stepped(1295.8, left, &[(Key::ArrowUp, shift)]).0, Some(1296.0), "held at the limit");
    assert_eq!(stepped(40.0, "Indent right margin", &[(Key::ArrowUp, none)]).0, Some(41.0));
    assert_eq!(stepped(40.0, "Font size", &[(Key::ArrowUp, shift)]).0, Some(30.0), "the next multiple of ten");
}

/// The rows without an include check, with Baseline shift on the line of the scales.
const ADVANCED: [StyleAttribute; 4] =
    [StyleAttribute::VerticalScale, StyleAttribute::HorizontalScale, StyleAttribute::BaselineShift, StyleAttribute::Language];

/// The [`ADVANCED`] rows of a style that sets none of them, although text without it is at 100 % and in English, and the
/// changes since the last one was taken. A change is not taken over, as in an app that refuses it.
fn advanced(included: Vec<StyleAttribute>) -> (Fixture, Rc<RefCell<Vec<StyleOptionsChange>>>) {
    let last = Rc::new(RefCell::new(Vec::new()));
    let held = last.clone();
    let mut fixture = Fixture::new(move |ui| {
        let mut character = CharacterValues::default();
        (character.vertical_scale, character.horizontal_scale) = (Some(100.0), Some(100.0));
        (character.baseline_shift, character.language) = (Some(0.0), Some("en".to_owned()));
        let mut values = StyleOptionValues::new("Emphasis", character);
        values.included = included.clone();
        let languages = [("ar", "Arabic"), ("en", "English")].map(|(tag, name)| (tag.to_owned(), name.to_owned()));
        let out = TextStyleOptions::new("Style Options", &values, &ADVANCED, &[], &[]).languages(&languages).show(ui);
        for event in out.edits {
            if let EditEvent::Set { after, .. } | EditEvent::Commit { after, .. } = event {
                held.borrow_mut().push(after);
            }
        }
    });
    fixture.host(region_host("en-US"));
    fixture.idle(10);
    (fixture, last)
}

#[trial]
fn the_scales_and_baseline_shift_stand_in_one_line_above_language() {
    let (fixture, _) = advanced(Vec::new());
    let rect = |label: &str| -> Rect { fixture.by_label(label).expect(label).rect };
    let line = ["Vertical scale", "Horizontal scale", "Baseline shift"].map(rect);
    assert!(line.windows(2).all(|pair| pair[0].right() <= pair[1].left() && pair[0].y_range().contains(pair[1].center().y)), "{line:?}");
    assert!(line.iter().all(|field| field.bottom() <= rect("Language").top()), "{line:?}");
    assert!(fixture.by_label("Include Vertical scale").is_none(), "a scale has no check");
    let gaps = [line[1].left() - line[0].right(), line[2].left() - line[1].right()];
    assert!((gaps[0] - gaps[1]).abs() < 1.0, "each field starts after the room of a check, as Baseline shift does: {gaps:?} {line:?}");
}

#[trial]
fn a_scale_the_style_does_not_set_takes_a_whole_percentage() {
    let (mut fixture, last) = advanced(Vec::new());
    for (label, change) in
        [("Vertical scale", CharacterChange::VerticalScale as fn(f32) -> CharacterChange), ("Horizontal scale", CharacterChange::HorizontalScale)]
    {
        for (typed, scale) in [("150.4", 150.0), ("0.5", 1.0), ("0", 0.0), ("5000", 1000.0), ("-5", 0.0)] {
            let field = fixture.by_label(label).expect(label);
            fixture.click(&field).idle(2);
            fixture.key(Key::A, Modifiers::COMMAND).type_text(typed).key(Key::Enter, Modifiers::NONE).idle(4);
            let (attribute, scale) = match label {
                "Vertical scale" => (StyleAttribute::VerticalScale, change(scale)),
                _ => (StyleAttribute::HorizontalScale, change(scale)),
            };
            let expected = vec![StyleOptionsChange::include(attribute, true), StyleOptionsChange::Character(scale)];
            assert_eq!(std::mem::take(&mut *last.borrow_mut()), expected, "{label}: {typed}");
        }
    }
}

#[trial]
fn emptying_a_scale_leaves_it_out_and_passing_a_blank_one_changes_nothing() {
    for (included, change) in
        [(vec![StyleAttribute::VerticalScale], vec![StyleOptionsChange::include(StyleAttribute::VerticalScale, false)]), (Vec::new(), Vec::new())]
    {
        let (mut fixture, last) = advanced(included.clone());
        let field = fixture.by_label("Vertical scale").expect("the field");
        fixture.click(&field).idle(2);
        fixture.key(Key::A, Modifiers::COMMAND).key(Key::Delete, Modifiers::NONE).key(Key::Tab, Modifiers::NONE).idle(4);
        assert_eq!(std::mem::take(&mut *last.borrow_mut()), change, "{included:?}");
    }
}

#[trial]
fn a_language_can_be_picked_while_the_style_sets_none() {
    let (mut fixture, last) = advanced(Vec::new());
    let select = fixture.by_label("Language").expect("the list");
    fixture.click(&select).idle(6);
    let row = fixture.by_label("Arabic").expect("the row");
    fixture.click(&row).idle(6);
    let picked =
        vec![StyleOptionsChange::include(StyleAttribute::Language, true), StyleOptionsChange::Character(CharacterChange::Language("ar".to_owned()))];
    assert_eq!(std::mem::take(&mut *last.borrow_mut()), picked, "the pick includes the attribute first");
}

/// The boxes of the OpenType row, column by column, and their tags (photocraft#28093).
const FEATURES: [[(&str, &str); 5]; 2] = [
    [("Standard Ligatures", "liga"), ("Contextual Alternates", "calt"), ("Discretionary Ligatures", "dlig"), ("Swash", "swsh"), ("Oldstyle", "onum")],
    [("Stylistic Alternates", "salt"), ("Titling Alternates", "titl"), ("Ornaments", "ornm"), ("Ordinals", "ordn"), ("Fractions", "frac")],
];

#[trial]
fn the_opentype_boxes_stand_in_two_columns_and_report_their_tag() {
    let on = Rc::new(RefCell::new(Vec::new()));
    let held = on.clone();
    let mut fixture = Fixture::new(move |ui| {
        let character = CharacterValues { opentype: held.borrow().clone(), ..CharacterValues::default() };
        let values = StyleOptionValues::new("Emphasis", character);
        for event in TextStyleOptions::new("Style Options", &values, &[StyleAttribute::OpenType], &[], &[]).show(ui).edits {
            let (EditEvent::Set { after, .. } | EditEvent::Commit { after, .. }) = event else { continue };
            let StyleOptionsChange::Character(CharacterChange::OpenType { tag, on, .. }) = after else { panic!("{after:?}") };
            held.borrow_mut().retain(|held| *held != tag);
            if on {
                held.borrow_mut().push(tag);
            }
        }
    });
    fixture.idle(10);
    let rects = FEATURES.map(|column| column.map(|(name, _)| fixture.by_label(name).expect(name).rect));
    for column in &rects {
        assert!(column.windows(2).all(|pair| pair[1].top() >= pair[0].bottom()), "{column:?}");
    }
    assert!(rects[0].iter().zip(&rects[1]).all(|(a, b)| a.right() <= b.left() && a.y_range().contains(b.center().y)), "{rects:?}");
    for (name, tag) in FEATURES.into_iter().flatten() {
        for ticked in [vec![tag], Vec::new()] {
            let check = fixture.by_label(name).expect(name);
            fixture.click(&check).idle(4);
            assert_eq!(*on.borrow(), ticked, "{name}");
        }
    }
}
