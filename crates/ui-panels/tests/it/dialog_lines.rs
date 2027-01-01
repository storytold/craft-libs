//! A dialog sizes its width from its content, and its paragraphs, notes and wrapping rows add at most the line length
//! (`size.dialog.wrap`) to that width: alone they break their lines there. Once other content (a wide table) makes the
//! dialog wider, they keep to the line length by default, and under `ParagraphSpan::Column` lay their lines out across
//! the dialog's width.

use craft_behavior::overlay::MinWidth;
use craft_ui::buttons::Button;
use craft_ui::choice::{Radio, RadioGroup};
use craft_ui::contract::{Bind, FieldLayout, LeastWidth, Props as _, Role, Show as _, ShowContainer as _, SideLabel, WrapWidth};
use craft_ui::dialog::Dialog;
use craft_ui::display::Text;
use craft_ui::layout::ParagraphSpan;
use craft_ui::layout_components::Row;
use craft_ui::runtime::env::Env;
use craft_ui::testing::{Fixture, trial};
use craft_ui::text::SelectableText;
use egui::{Rect, Ui, Vec2};
use std::cell::Cell;
use std::rc::Rc;

/// A paragraph far longer than the line length.
const LONG: &str = "Search a folder for the missing media of the project. Each candidate shows whether its file name, extension, \
                    clip identity, duration, media start and frame size match the clip's, and the preview shows its picture.";

/// Column headings whose unwrapped row is far wider than the line length, as a table's columns are.
const COLUMNS: [&str; 10] =
    ["Clip Name", "File Name", "File Path", "Media Start", "Duration", "Frame Size", "Frame Rate", "Reel Name", "Tape Name", "Clip ID"];

/// Short controls, each far narrower than the line length.
const NARROW: [&str; 2] = ["Name", "Source"];

/// Option labels whose row is far wider than the line length.
const OPTIONS: [&str; 6] = ["No grid", "Lines only", "Lines and characters", "Text snaps to characters", "Left-to-right", "Right-to-left"];

/// What a settled dialog showed: its rect, the rect of the text under test, the first and last other child, and the
/// line length (`size.dialog.wrap`).
#[derive(Clone, Copy)]
struct Shown {
    dialog: Rect,
    text: Rect,
    first: Rect,
    last: Rect,
    line: f32,
}

/// Shows a dialog whose body `body` runs, in a wide room, until it settles. `body` returns the rect of the text under
/// test and of its first and last other child.
fn shown(body: fn(&mut Ui) -> (Rect, Rect, Rect)) -> Shown {
    shown_in(ParagraphSpan::LineLength, body)
}

/// [`shown`] under the root value `span`.
fn shown_in(span: ParagraphSpan, body: fn(&mut Ui) -> (Rect, Rect, Rect)) -> Shown {
    let seen = Rc::new(Cell::new(None));
    let out = Rc::clone(&seen);
    let mut fixture = Fixture::new(move |ui| {
        let line = WrapWidth::Dialog.points(Env::of(ui).tokens.tokens());
        let rects = Cell::new((Rect::NOTHING, Rect::NOTHING, Rect::NOTHING));
        let _ = Dialog::new("Lines").show(ui, |ui, _| rects.set(body(ui)));
        if !ui.is_sizing_pass() {
            let (text, first, last) = rects.get();
            out.set(Some((text, first, last, line)));
        }
    });
    fixture.root_value(span).room(Vec2::new(1600.0, 900.0)).settle();
    let dialog = fixture.by_role(Role::DIALOG).first().expect("the dialog shows").rect;
    let (text, first, last, line) = seen.get().expect("the dialog ran");
    Shown { dialog, text, first, last, line }
}

/// An unwrapped row of `labels`: the rects of its first and last button.
fn row_of(ui: &mut Ui, labels: &[&'static str]) -> (Rect, Rect) {
    let rects = Cell::new((Rect::NOTHING, Rect::NOTHING));
    Row::new().show(ui, |ui, _| {
        for (at, label) in labels.iter().enumerate() {
            let rect = Button::new(*label).id_salt(*label).show(ui).rect;
            let (first, _) = rects.get();
            rects.set((if at == 0 { rect } else { first }, rect));
        }
    });
    rects.get()
}

/// The note row of a form (`form_dialogs` rows' `show_across`): a row that fills the form, its text muted, selectable
/// and wrapping.
fn note(ui: &mut Ui) -> Rect {
    let rect = Cell::new(Rect::NOTHING);
    Row::new().id_salt("note").fill().show(ui, |ui, _| rect.set(SelectableText::new("note", LONG).multiline().show(ui).rect));
    rect.get()
}

/// A paragraph above an unwrapped row of table headings far wider than the line length, under `span`.
fn paragraph_over_a_table(span: ParagraphSpan) -> Shown {
    shown_in(span, |ui| {
        let text = Text::new(LONG).show(ui).rect;
        let (first, last) = row_of(ui, &COLUMNS);
        (text, first, last)
    })
}

/// By default a paragraph in a dialog that a wide table makes wider than the line length keeps its lines to the line
/// length.
#[trial]
fn a_paragraph_keeps_to_the_line_length_in_a_dialog_a_wide_table_widens() {
    let Shown { dialog, text, first, last, line } = paragraph_over_a_table(ParagraphSpan::LineLength);
    let table = first.union(last);
    let dump = format!("dialog {dialog:?}, paragraph {text:?}, table {table:?}, line length {line}");
    assert!(table.width() > line * 1.5, "the table is far wider than the line length: {dump}");
    assert!(text.width() <= line + 0.5, "the paragraph's lines keep to the line length: {dump}");
}

/// Trial A: under `ParagraphSpan::Column` (FilmCraft's) a paragraph in a dialog that a wide table makes wider than the
/// line length lays its lines across the dialog's width, not leaving most of the dialog beside it empty (Link Media).
#[trial]
fn a_paragraph_spans_a_dialog_a_wide_table_widens() {
    let shown = paragraph_over_a_table(ParagraphSpan::Column);
    let Shown { dialog, text, first, last, line } = shown;
    let table = first.union(last);
    let dump = format!("dialog {dialog:?}, paragraph {text:?}, table {table:?}, line length {line}");
    assert!(table.width() > line * 1.5, "the table is far wider than the line length: {dump}");
    assert!(text.width() > line + 0.5, "the paragraph's lines run past the line length: {dump}");
    assert!(text.width() > table.width() * 0.9 && text.right() <= dialog.right(), "the paragraph spans the dialog: {dump}");
}

/// Trial B: a dialog that holds only a long paragraph is as wide as the line length, its padding beside it.
#[trial]
fn a_dialog_of_a_long_paragraph_is_the_line_length_wide() {
    let Shown { dialog, text, line, .. } = shown(|ui| (Text::new(LONG).show(ui).rect, Rect::NOTHING, Rect::NOTHING));
    let dump = format!("dialog {dialog:?}, paragraph {text:?}, line length {line}");
    assert!(text.width() <= line + 0.5 && text.width() > line * 0.75, "the paragraph breaks its lines at the line length: {dump}");
    assert!(dialog.width() < line * 1.5, "the paragraph does not widen the dialog past the line length: {dump}");
}

/// Trial C: a note row in a dialog of narrow controls breaks its lines at the line length, as a paragraph does, and
/// does not widen the dialog to its one-line width. A note row used to measure in no room and widen the dialog to the
/// whole note on one line (Voice-Over Record Settings).
#[trial]
fn a_note_row_breaks_at_the_line_length_and_keeps_the_dialog_narrow() {
    let Shown { dialog, text, first, last, line } = shown(|ui| {
        let (first, last) = row_of(ui, &NARROW);
        (note(ui), first, last)
    });
    let dump = format!("dialog {dialog:?}, note {text:?}, controls {first:?} to {last:?}, line length {line}");
    assert!(first.union(last).width() < line, "the controls are narrower than the line length: {dump}");
    assert!(text.width() <= line + 0.5 && text.height() > first.height(), "the note breaks into lines at the line length: {dump}");
    assert!(dialog.width() < line * 1.5, "the note does not widen the dialog to its one-line width: {dump}");
}

/// Trial D: a row of radio options in a dialog breaks onto further lines at the line length, as a paragraph does,
/// instead of widening the dialog to hold every option on one line.
#[trial]
fn radio_options_in_a_dialog_wrap_at_the_line_length() {
    let Shown { dialog, first, last, line, .. } = shown(|ui| {
        let rects = Cell::new((Rect::NOTHING, Rect::NOTHING));
        let _ = RadioGroup::new("Grid", Bind::given(0u8)).show(ui, |ui, cx| {
            let after = SideLabel::new().layout(FieldLayout::After);
            Row::new().wrap(true).show(ui, |ui, _| {
                for (value, option) in (0u8..).zip(OPTIONS) {
                    let rect = cx.labelled(ui, option, option.into(), after.clone(), Radio::new(value)).rect;
                    let (first, _) = rects.get();
                    rects.set((if value == 0 { rect } else { first }, rect));
                }
            });
        });
        let (first, last) = rects.get();
        (Rect::NOTHING, first, last)
    });
    let dump = format!("dialog {dialog:?}, first option {first:?}, last option {last:?}, line length {line}");
    assert!(last.top() >= first.bottom(), "the options break onto a further line: {dump}");
    assert!(dialog.width() < line * 1.5, "the options do not widen the dialog past the line length: {dump}");
}

/// More column headings, which with [`COLUMNS`] make a row wider than a dialog may grow in the trials' room, as a table
/// of long file names is.
const MORE_COLUMNS: [&str; 14] = [
    "Media End",
    "Clip Identity",
    "Audio Channels",
    "Sample Rate",
    "Colour Space",
    "Pixel Aspect",
    "Status",
    "Camera",
    "Lens",
    "Scene",
    "Take",
    "Shot Date",
    "Comment",
    "Label",
];

/// A row of radio options under a row of table headings that holds the dialog at its most width, under `span`.
fn options_under_a_widest_table(span: ParagraphSpan) -> Shown {
    shown_in(span, |ui| {
        let (table_first, table_last) = row_of(ui, &[COLUMNS.as_slice(), MORE_COLUMNS.as_slice()].concat());
        let rects = Cell::new((Rect::NOTHING, Rect::NOTHING));
        let _ = RadioGroup::new("Grid", Bind::given(0u8)).show(ui, |ui, cx| {
            let after = SideLabel::new().layout(FieldLayout::After);
            Row::new().wrap(true).show(ui, |ui, _| {
                for (value, option) in (0u8..).zip(OPTIONS) {
                    let rect = cx.labelled(ui, option, option.into(), after.clone(), Radio::new(value)).rect;
                    let (first, _) = rects.get();
                    rects.set((if value == 0 { rect } else { first }, rect));
                }
            });
        });
        let (first, last) = rects.get();
        (table_first.union(table_last), first, last)
    })
}

/// By default, in a dialog a table makes as wide as a dialog may grow (its most width), a row of options wider than the
/// line length keeps to the line length.
#[trial]
fn options_in_a_dialog_at_its_most_width_keep_to_the_line_length() {
    let Shown { dialog, text, first, last, line } = options_under_a_widest_table(ParagraphSpan::LineLength);
    let options = first.union(last);
    let dump = format!("dialog {dialog:?}, table {text:?}, first option {first:?}, last option {last:?}, line length {line}");
    assert!(text.width() > line * 1.5, "the table is far wider than the line length: {dump}");
    assert!(options.width() <= line + 0.5, "the options keep to the line length: {dump}");
    assert!(last.top() >= first.bottom(), "the options break onto a second line: {dump}");
}

/// Trial F: under `ParagraphSpan::Column` (FilmCraft's), in a dialog a table makes as wide as a dialog may grow (its
/// most width), a row of options wider than the line length lays its options across the dialog's width, as it does in
/// a dialog the table widens less, not breaking them at the line length and leaving most of the dialog beside them
/// empty (Link Media's long names).
#[trial]
fn options_in_a_dialog_at_its_most_width_wrap_at_the_dialogs_width() {
    let Shown { dialog, text, first, last, line } = options_under_a_widest_table(ParagraphSpan::Column);
    let options = first.union(last);
    let dump = format!("dialog {dialog:?}, table {text:?}, first option {first:?}, last option {last:?}, line length {line}");
    // The room is 1600 wide: a dialog well short of it with its table across its whole inside stopped at its most width.
    assert!(dialog.width() < 1600.0 * 0.9 && text.width() > dialog.width() * 0.95, "the table holds the dialog at its most width: {dump}");
    assert!(options.width() > line + 0.5, "the options run past the line length: {dump}");
    assert!(last.top() < first.bottom(), "the options stay on one line across the dialog: {dump}");
}

/// The width of a dialog of a row wider than any window of the test, in a window `window` points wide, with or without a most width of
/// the line length.
fn filled_dialog(window: f32, most: bool) -> f32 {
    let mut fixture = Fixture::new(move |ui| {
        let dialog = Dialog::prompt("Details").overlay(|overlay| if most { overlay.most_width(LeastWidth::Line) } else { overlay });
        let _ = dialog.show(ui, |ui, _| {
            row_of(ui, &[COLUMNS.as_slice(), MORE_COLUMNS.as_slice()].concat());
        });
    });
    fixture.window(Vec2::new(window, 900.0)).settle();
    fixture.by_role(Role::DIALOG).first().expect("the dialog shows").rect.width()
}

/// A dialog of a wide row grows with the window; one that names its most width stops there, and a narrow
/// window still narrows it.
#[trial]
fn a_dialog_with_a_most_width_does_not_grow_with_the_window() {
    let (wide, wider) = (filled_dialog(1200.0, false), filled_dialog(1600.0, false));
    assert!(wider > wide, "without a most width it follows the window: {wide}, {wider}");
    let (capped, still) = (filled_dialog(1200.0, true), filled_dialog(1600.0, true));
    assert!(capped < wide && (capped - still).abs() <= 1.0, "with one it stays: {capped}, {still}");
    let narrow = filled_dialog(300.0, true);
    assert!(narrow < 300.0 && narrow < capped, "it stays inside a narrow window: {narrow}");
}

/// A most width below a dialog's least width does not narrow the dialog.
#[trial]
fn a_most_width_below_the_least_width_does_not_narrow_a_dialog() {
    let shown = |most: bool| {
        let mut fixture = Fixture::new(move |ui| {
            let dialog = Dialog::prompt("Details").overlay(|overlay| {
                let overlay = overlay.min_width(MinWidth::Points(1000.0));
                if most { overlay.most_width(LeastWidth::Line) } else { overlay }
            });
            let _ = dialog.show(ui, |ui, _| {
                Row::new().wrap(true).fill_width().show(ui, |ui, _| {
                    for name in COLUMNS {
                        Text::new(name).show(ui);
                    }
                });
            });
        });
        fixture.window(Vec2::new(1030.0, 900.0)).settle();
        fixture.by_role(Role::DIALOG).first().expect("the dialog shows").rect.size()
    };
    let (free, held) = (shown(false), shown(true));
    assert!((free - held).length() <= 1.0, "{held:?}, without a most width {free:?}");
}

/// A sentence longer than the paragraph line and shorter than the message line.
const SENTENCE: &str = "FilmCraft quit unexpectedly while the wedding cut had unsaved changes.";

/// Trial E: a message prompt (`PromptLook::Message`) breaks its sentences at the message line (`size.dialog.message`),
/// not at the form dialogs' paragraph line: in an app whose paragraphs wrap short (FilmCraft's 300), a sentence shorter
/// than the message line stays on one line, as production's recovery prompt keeps it. It used to break at the
/// paragraph line.
#[trial]
fn a_message_prompt_keeps_a_sentence_shorter_than_the_message_line_on_one_line() {
    use craft_ui::dialog::{Prompt, PromptLook};
    let (paragraph, message) = (300.0, 520.0);
    let mut sizes = craft_theme::AppSizes::default();
    for (path, value) in [("size.dialog.wrap", paragraph), ("size.dialog.message", message)] {
        sizes.all.insert(path.to_owned(), craft_theme::SizeValue::Number(value));
    }
    let mut root = craft_ui::runtime::env::RootEnv::default();
    root.sizes = std::sync::Arc::new(sizes);
    let mut fixture = Fixture::new(|ui| {
        let _ = Prompt::new("Recover", SENTENCE).show(ui);
    });
    fixture.root(root).root_value(PromptLook::Message).room(Vec2::new(1600.0, 900.0)).settle();
    let sentence = fixture.texts().iter().find(|run| run.text == SENTENCE).expect("the sentence is painted").rect;
    let title = fixture.texts().iter().find(|run| run.text == "Recover").expect("the title is painted").rect;
    let dump = format!("sentence {sentence:?}, title {title:?}, paragraph line {paragraph}, message line {message}");
    assert!(sentence.width() > paragraph + 0.5, "the sentence runs past the paragraph line: {dump}");
    assert!(sentence.width() <= message + 0.5, "the sentence keeps within the message line: {dump}");
    assert!(sentence.height() < title.height() * 1.5, "the sentence stays on one line: {dump}");
}
