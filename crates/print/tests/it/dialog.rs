//! The print dialog: the image box drag, the held Print and a sheet of pages.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::mpsc::channel;

use craft_behavior::EditEvent;
use craft_print::ui::{
    Destination, DriverControls, HostedPrint, PrintDialog, PrintFinish, PrintLayout, PrintMode, PrintPreview, PrintPreviewView, PrintSection,
    PrintSheet, Printer, Settings, SheetPage, State,
};
use craft_ui::contract::{Bind, Role, Show as _};
use craft_ui::dialog::{DialogHost, DialogResult, HeldOk, StackDialog as _, dialog_id};
use craft_ui::patterns::form_dialogs::{DialogFields, FieldValue, NumberUnit, PanePager, Param, ParamKind};
use craft_ui::patterns::presets::{NamedPresetEvent, PresetError, PresetRow};
use craft_ui::primitives::TextureCache;
use craft_ui::runtime::env::{Direction, Label, Scale, UnitKind};
use craft_ui::runtime::overlay::{self, CloseReason};
use craft_ui::testing::focus::AccessActionKind;
use craft_ui::testing::input::key_press;
use craft_ui::testing::{Fixture, pointer, trial};
use egui::load::SizedTexture;
use egui::{Color32, ColorImage, Key, Modifiers, Pos2, Rect, Shape, TextureId, Ui, Vec2, pos2, vec2};

/// The image box's size in paper points.
const IMAGE_SIZE: Vec2 = Vec2::new(200.0, 300.0);

/// Where the sheet puts the image box, in paper points.
const IMAGE_AT: Pos2 = Pos2::new(72.0, 72.0);

type Log = Rc<RefCell<Vec<EditEvent<Pos2>>>>;

fn picture(ui: &Ui) -> SizedTexture {
    let id = TextureCache::texture(ui.ctx(), "print-dialog-trial", || ColorImage::filled([20, 30], Color32::from_rgb(0x4a, 0x7f, 0xc1)));
    SizedTexture::new(id, Vec2::new(20.0, 30.0))
}

/// A print dialog over a fixed sheet of `paper` points; the events of the image box drag land in the log.
fn rig(paper: Vec2, color: Option<Color32>) -> (Fixture, Log) {
    let log: Log = Rc::default();
    let seen = log.clone();
    let mut settings = Settings::default();
    let mut fields = DialogFields::default();
    let printers = vec![Printer::new("Office")];
    let mut fixture = Fixture::new(move |ui| {
        let image = Rect::from_min_size(IMAGE_AT, IMAGE_SIZE);
        let mut sheet = PrintSheet::new(paper, image, picture(ui), "200 × 300 pt".into());
        if let Some(color) = color {
            sheet = sheet.paper_color(color);
        }
        let out = PrintDialog::new(Bind::bound(&mut settings), &printers, Bind::bound(&mut fields)).sheet(&sheet).ready(true).show(ui);
        seen.borrow_mut().extend(out.moved);
        // Every frame runs twice; the second pass has no new input, and a repeated move would show in the log.
        if ui.ctx().current_pass_index() == 0 {
            ui.ctx().request_discard("the frame runs twice");
        }
    });
    fixture.room(Vec2::new(1400.0, 1000.0));
    fixture.settle();
    (fixture, log)
}

/// One drag gesture on a sheet of `paper` points: the preview scale differs with the paper.
fn check(paper: Vec2) {
    let (mut fixture, log) = rig(paper, None);
    assert!(fixture.by_label("Print preview image").is_some(), "the preview is named as production names it");
    let image = fixture.by_label("Image box").expect("the image box is in the access tree");
    let scale = image.rect.width() / IMAGE_SIZE.x;
    let from = image.center();
    let by = vec2(40.0, 20.0);

    // A click with no drag begins nothing, and neither does a press beside the image box.
    fixture.click_at(from);
    assert!(log.borrow().is_empty(), "a click moves nothing: {:?}", log.borrow());
    fixture.drag_at(pos2(image.rect.min.x - 4.0, image.center().y), by);
    assert!(log.borrow().is_empty(), "a press outside the image box moves nothing: {:?}", log.borrow());

    fixture.drag_hold_at(from, by);
    {
        let log = log.borrow();
        assert!(matches!(log.first(), Some(EditEvent::Begin { .. })), "the drag begins a gesture: {log:?}");
        let Some(EditEvent::Update { value, .. }) = log.last() else { panic!("the drag updates: {log:?}") };
        let expected = IMAGE_AT + by / scale;
        assert!((*value - expected).length() < 0.01, "position {value:?} should be {expected:?} at scale {scale}");
        let shown: Vec<String> = log.iter().map(|event| format!("{event:?}")).collect();
        assert!(shown.windows(2).all(|pair| pair[0] != pair[1]), "a rerun pass repeated an event: {log:?}");
    }
    fixture.release_at(from + by);
    let log = log.borrow();
    let Some(EditEvent::Commit { after, .. }) = log.last() else { panic!("the release commits: {log:?}") };
    assert!((*after - (IMAGE_AT + by / scale)).length() < 0.01, "committed position {after:?} should be {:?}", IMAGE_AT + by / scale);
}

/// The image box drag reports the box's new position on the paper in paper points, where the sheet put it plus the
/// travel from the press, at two preview scales (screen points are divided by the scale); a click and a press outside
/// the box report nothing.
#[trial]
fn the_image_box_drag_reports_the_new_position() {
    check(vec2(612.0, 792.0));
    check(vec2(306.0, 396.0));
}

#[trial]
fn dark_paper_stays_put_while_the_picture_moves() {
    let (mut fixture, log) = rig(LETTER, Some(Color32::BLACK));
    let preview = fixture.by_label("Print preview image").expect("the preview is in the access tree").rect;
    let image = fixture.by_label("Image box").expect("the picture can be dragged").center();
    let paper = |fixture: &mut Fixture| {
        fixture
            .frame_shapes()
            .iter()
            .find_map(|shape| match shape {
                Shape::Rect(rect) if preview.contains_rect(rect.rect) && rect.fill == Color32::BLACK && rect.rect.contains(image) => Some(rect.rect),
                _ => None,
            })
            .expect("the preview paints its black paper behind the artwork")
    };
    let first = paper(&mut fixture);
    fixture.drag_hold_at(image, vec2(31.0, 17.0));
    assert!(matches!(log.borrow().last(), Some(EditEvent::Update { .. })), "the picture moved");
    assert_eq!(paper(&mut fixture), first, "the paper stays put");
}

/// The drag keeps reporting while the pointer is far outside the sheet: the position follows the pointer's travel from
/// the press wherever it goes, so a box dragged off the page keeps its capture, and the release commits it there.
#[trial]
fn the_image_box_drag_keeps_its_capture_off_the_sheet() {
    let (mut fixture, log) = rig(vec2(612.0, 792.0), None);
    let image = fixture.by_label("Image box").expect("the image box is in the access tree");
    let scale = image.rect.width() / IMAGE_SIZE.x;
    let from = image.center();
    let away = vec2(-400.0, 0.0);
    fixture.drag_hold_at(from, away);
    let expected = IMAGE_AT + away / scale;
    {
        let log = log.borrow();
        let Some(EditEvent::Update { value, .. }) = log.last() else { panic!("the drag updates: {log:?}") };
        assert!((*value - expected).length() < 0.01, "the position follows a pointer outside the sheet: {value:?} should be {expected:?}");
        assert!(value.x < IMAGE_AT.x - 100.0, "the box left the sheet's left edge: {value:?}");
    }
    fixture.release_at(from + away);
    let log = log.borrow();
    let Some(EditEvent::Commit { after, .. }) = log.last() else { panic!("the release commits: {log:?}") };
    assert!((*after - expected).length() < 0.01, "committed {after:?} should be {expected:?}");
}

/// The listing of the dialog's values carries what the app's `json_form` adds, over the settings keys.
#[trial]
fn the_json_form_adds_to_the_listing() {
    let fields = DialogFields::from_pairs([("paper", FieldValue::Text("custom".into())), ("paperWidth", FieldValue::Number(432.0))]);
    let dialog = HostedPrint::new(State::default(), fields, Vec::new()).json_form(|fields, map| {
        if fields.text("paper") == Some("custom") {
            map.insert("paper".to_owned(), serde_json::json!([fields.number("paperWidth"), 792.0]));
        }
    });
    let listed = dialog.json_fields().expect("a listing");
    assert_eq!(listed["paper"], serde_json::json!([432.0, 792.0]));
    assert!(listed.get("copies").is_some(), "the settings keys stay");
}

/// A hosted print dialog on a three-sheet document, run through a `DialogHost`.
fn hosted() -> (Fixture, Rc<RefCell<DialogHost>>) {
    hosted_dialog(HostedPrint::new(State::default(), DialogFields::default(), Vec::new()))
}

/// `dialog` on a three-sheet document, run through a `DialogHost`.
fn hosted_dialog(dialog: HostedPrint) -> (Fixture, Rc<RefCell<DialogHost>>) {
    let host = Rc::new(RefCell::new(DialogHost::new()));
    host.borrow_mut().open(dialog);
    let shared = host.clone();
    let mut fixture = Fixture::new(move |ui| {
        let image = Rect::from_min_size(IMAGE_AT, IMAGE_SIZE);
        let sheet = PrintSheet::new(vec2(612.0, 792.0), image, picture(ui), "200 × 300 pt".into()).count(3);
        let mut host = shared.borrow_mut();
        if let Some(dialog) = host.get_mut::<HostedPrint>() {
            dialog.set_sheet(Some(sheet));
        }
        host.run(ui);
    });
    fixture.room(Vec2::new(1400.0, 1000.0));
    fixture.settle();
    (fixture, host)
}

fn shown_sheet(host: &Rc<RefCell<DialogHost>>) -> usize {
    host.borrow().get::<HostedPrint>().expect("the dialog is open").sheet_index()
}

/// The host's title replaces "Print Settings"; without one the dialog keeps it.
#[trial]
fn the_host_titles_the_dialog() {
    let painted = |fixture: &Fixture, text: &str| fixture.texts().iter().any(|run| run.text == text);
    let (fixture, _host) = hosted_dialog(HostedPrint::new(State::default(), DialogFields::default(), Vec::new()).title("Print Artwork"));
    assert!(painted(&fixture, "Print Artwork"), "the host's title is shown");
    assert!(!painted(&fixture, "Print Settings"), "the default title is replaced");

    let (fixture, _host) = hosted();
    assert!(painted(&fixture, "Print Settings"), "without a title from the host the default stays");
}

/// `choice: "done"` makes the next `confirm` answer Done once, any other choice is refused, and the sheet step moves the
/// shown sheet by its buttons and by the `sheet` field, which clamps to the last sheet.
#[trial]
fn done_by_automation_and_the_sheet_step() {
    let (mut fixture, host) = hosted();
    let ctx = egui::Context::default();
    assert_eq!(shown_sheet(&host), 0);
    for expected in [1, 2, 2] {
        let next = fixture.by_label("Next").expect("the step row has Next");
        fixture.click(&next);
        assert_eq!(shown_sheet(&host), expected, "Next steps to the next sheet and stops at the last");
    }
    let previous = fixture.by_label("Previous").expect("the step row has Previous");
    fixture.click(&previous);
    assert_eq!(shown_sheet(&host), 1);

    let mut host = host.borrow_mut();
    let dialog = host.get_mut::<HostedPrint>().expect("the dialog is open");
    dialog.set_json_field(&ctx, "sheet", serde_json::json!(9)).expect("an index past the end is clamped");
    assert_eq!(dialog.sheet_index(), 2);
    assert!(dialog.set_json_field(&ctx, "sheet", serde_json::json!("two")).is_err());

    assert!(dialog.set_json_field(&ctx, "choice", serde_json::json!("print")).is_err(), "only done is a choice");
    let ready = State::default().ready();
    dialog.set_json_field(&ctx, "choice", serde_json::json!("done")).expect("done is a choice");
    assert_eq!(dialog.confirm(&ctx).map(|answer| answer.finish), Some(PrintFinish::Done), "Done answers even while a job cannot start");
    assert_eq!(dialog.confirm(&ctx).map(|answer| answer.finish), ready.then_some(PrintFinish::Print), "the choice is used up");
}

/// A refused held OK keeps the dialog open with the reason, and a preset the row does not list is refused by name. A
/// preset is named by its key or by its name in any case, and applies by its key.
#[trial]
fn a_refused_print_keeps_the_dialog_open_and_presets_are_named() {
    let ctx = egui::Context::default();
    let mut dialog = HostedPrint::new(State::default(), DialogFields::default(), Vec::new()).held_ok();
    dialog.set_json_field(&ctx, "choice", serde_json::json!("done")).expect("done is a choice");
    assert!(dialog.confirm(&ctx).is_none(), "a held OK files its answer");
    assert!(matches!(dialog.held_state(), Some(HeldOk::Waiting)));
    assert!(dialog.take_ok().is_some());
    dialog.answer_ok(Err("No printer".into()));
    assert!(matches!(dialog.held_state(), Some(HeldOk::Refused(_))), "the refusal keeps the dialog open");

    dialog.set_presets(vec![PresetRow::item("proof".to_owned(), "Proof", 0)], None, Vec::new());
    assert!(dialog.set_json_field(&ctx, "preset", serde_json::json!("missing")).is_err());
    dialog.set_json_field(&ctx, "preset", serde_json::json!("proof")).expect("a listed preset applies");
    assert_eq!(dialog.take_preset_events(), vec![NamedPresetEvent::Apply("proof".to_owned())]);
    dialog.set_presets(vec![PresetRow::item("saved-7".to_owned(), "Proofs", 0)], None, Vec::new());
    dialog.set_json_field(&ctx, "preset", serde_json::json!("proofs")).expect("a preset named in another case applies");
    assert_eq!(dialog.take_preset_events(), vec![NamedPresetEvent::Apply("saved-7".to_owned())], "by its row's key");
}

/// The sections layout of a hosted print dialog shows its list of sections beside the shown section, and a click on
/// another section shows that one. The list sat inside the dialog's scrolling body, where a collection may not.
#[trial]
fn the_sections_layout_shows_the_picked_section() {
    use craft_print::ui::{PrintLayout, PrintSection};
    use craft_ui::patterns::form_dialogs::{Param, ParamKind};
    let options = || vec![("all".to_owned(), "All".into()), ("range".to_owned(), "Range".into())];
    let general = vec![
        Param::new("copies", "Copies", ParamKind::int(Some(1), Some(99), 1)),
        Param::new("artboards", "Artboards", ParamKind::radio(options(), None)),
        Param::section("Media"),
        Param::new("size", "Size", ParamKind::choice(options(), None)),
    ];
    let sections = vec![
        PrintSection::new("General", general),
        PrintSection::new("Printing Marks", vec![Param::number("markWeight", "Mark weight", 0.25, 0.25, 2)]),
    ];
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let header = vec![Param::number("pagesPerSheet", "Pages per sheet", 1.0, 1.0, 0)];
    host.borrow_mut().open(HostedPrint::new(State::default(), DialogFields::default(), sections).layout(PrintLayout::Sections).header(header));
    let shared = host.clone();
    let mut fixture = Fixture::new(move |ui| shared.borrow_mut().run(ui));
    fixture.room(Vec2::new(900.0, 600.0)).settle();
    assert!(fixture.by_label("Copies").is_some(), "the first section shows");
    let marks = fixture.by_label("Printing Marks").expect("the list names the other section");
    fixture.click(&marks).settle();
    assert!(fixture.by_label("Mark weight").is_some(), "the picked section shows");
    assert!(fixture.by_label("Copies").is_none(), "in place of the first");
}

/// In the sections layout the preset row, the printer row and the app's header rows share one label column: their
/// captions end at one edge, where the controls start.
#[trial]
fn the_rows_above_the_sections_share_one_label_column() {
    let header = vec![Param::number("pagesPerSheet", "Pages per sheet of paper", 1.0, 1.0, 0)];
    let mut dialog =
        HostedPrint::new(State::default(), DialogFields::default(), vec![PrintSection::new("Marks", vec![Param::number("w", "W", 0.25, 0.25, 2)])])
            .layout(PrintLayout::Sections)
            .header(header);
    dialog.set_presets(vec![PresetRow::item("proof".to_owned(), "Proof", 0)], None, Vec::new());
    let host = Rc::new(RefCell::new(DialogHost::new()));
    host.borrow_mut().open(dialog);
    let mut fixture = Fixture::new(move |ui| host.borrow_mut().run(ui));
    fixture.room(Vec2::new(1400.0, 1000.0)).settle();
    let end = |name: &str| {
        let run = fixture.texts().iter().find(|run| run.text.trim_end_matches(':') == name).map(|run| run.rect.max.x);
        run.unwrap_or_else(|| panic!("the caption {name:?} is painted: {:?}", fixture.texts()))
    };
    let (preset, printer, header) = (end("Print Preset"), end("Printer"), end("Pages per sheet of paper"));
    assert!((preset - header).abs() <= 1.0 && (printer - header).abs() <= 1.0, "preset {preset}, printer {printer}, header {header}");
}

/// In the sections layout the printer panel shows only the printer, so the app's own Copies row is the one automation
/// sets and lists; the dialog's hidden copies setting keeps its value.
#[trial]
fn a_section_row_takes_a_printer_setting_set_by_automation_in_the_sections_layout() {
    use craft_print::ui::{PrintLayout, PrintSection};
    use craft_ui::patterns::form_dialogs::{Param, ParamKind};
    let ctx = egui::Context::default();
    let general = vec![Param::new("copies", "Copies", ParamKind::int(Some(1), Some(99), 1))];
    let mut dialog =
        HostedPrint::new(State::default(), DialogFields::default(), vec![PrintSection::new("General", general)]).layout(PrintLayout::Sections);
    dialog.set_json_field(&ctx, "copies", serde_json::json!(4)).expect("the row takes the copies");
    assert_eq!(dialog.fields().number("copies"), Some(4.0), "the app's row holds the value");
    let listed = dialog.json_fields().expect("a listing");
    assert_eq!(listed["copies"].as_f64(), Some(4.0), "the listing reports the row: {listed}");
}

/// The listing carries the preview pager's sheet and count, and the keys of the note rows the values show: a note
/// whose row is hidden is not listed.
#[trial]
fn the_listing_carries_the_pager_and_the_shown_notes() {
    let notes = vec![
        Param::read_only_text("note.shown", Label::default(), "Printed as asked."),
        Param::read_only_text("note.hidden", Label::default(), "Two-sided is off.").visible_when("two_sided", FieldValue::Bool(true)),
        Param::parse_list(r#"{"range":1..9=1}"#).remove(0),
    ];
    let mut dialog = HostedPrint::new(State::default(), DialogFields::default(), vec![PrintSection::new("Paper", notes)]);
    dialog.set_preview_pager(Some(PanePager { shown: 2, count: 3, ..PanePager::default() }));
    let listed = dialog.json_fields().expect("a listing");
    assert_eq!((listed["sheet"].as_u64(), listed["sheets"].as_u64()), (Some(2), Some(3)));
    assert_eq!(listed["notes"], serde_json::json!(["note.shown"]), "only the shown note rows, and no other row");

    dialog.fields_mut().set("two_sided", FieldValue::Bool(true));
    assert_eq!(dialog.json_fields().expect("a listing")["notes"], serde_json::json!(["note.shown", "note.hidden"]));
}

/// A section value set through automation is recorded as an edit of its row, as the user's edit is, so the app's pass
/// that writes its own values back leaves it; a settings key is no row.
#[trial]
fn a_section_value_set_through_automation_is_an_edit() {
    let rows = PrintSection::new("Pages", Param::parse_list(r#"{"range":1..9=1}"#));
    let mut dialog = HostedPrint::new(State::default(), DialogFields::default(), vec![rows]);
    let ctx = egui::Context::default();
    dialog.set_json_field(&ctx, "range", serde_json::json!(4)).expect("the range row takes a number");
    dialog.set_json_field(&ctx, "copies", serde_json::json!(2)).expect("copies takes a count");
    assert_eq!(dialog.requests_mut().take_edited(), ["range"]);
    assert_eq!(dialog.fields_mut().number("range"), Some(4.0));
}

/// A held print dialog over the printer "Office", in a `DialogHost` run every pass. While `twice` is on, egui runs each
/// frame twice and gives the frame's input to its first pass only.
fn held_print(twice: &Rc<Cell<bool>>) -> (Fixture, Rc<RefCell<DialogHost>>) {
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let (shown, again) = (Rc::clone(&host), Rc::clone(twice));
    let mut fixture = Fixture::new(move |ui| {
        shown.borrow_mut().run(ui);
        if again.get() && ui.ctx().current_pass_index() == 0 {
            ui.ctx().request_discard("the frame runs twice");
        }
    });
    fixture.room(Vec2::new(1400.0, 1000.0));
    let mut state = State::default();
    state.settings.destination = Destination::Printer("Office".into());
    let mut dialog = HostedPrint::new(state, DialogFields::default(), Vec::new()).held_ok();
    let picture = SizedTexture::new(TextureId::default(), IMAGE_SIZE);
    dialog.set_sheet(PrintSheet::new(vec2(612.0, 792.0), Rect::from_min_size(IMAGE_AT, IMAGE_SIZE), picture, "200 × 300 pt".into()));
    let (send, printers) = channel();
    send.send(vec![Printer::new("Office")]).expect("the list is sent");
    assert!(dialog.listen(printers), "no discovery runs before the dialog opens");
    host.borrow_mut().open(dialog);
    fixture.idle(10);
    (fixture, host)
}

/// `act` on the open `HostedPrint`; `None` when none is open.
fn on_print<T>(host: &Rc<RefCell<DialogHost>>, act: impl FnOnce(&mut HostedPrint) -> T) -> Option<T> {
    host.borrow_mut().get_mut::<HostedPrint>().map(act)
}

/// Whether the Print button is disabled.
fn print_disabled(fixture: &Fixture) -> bool {
    let print = fixture.by_label("Print").expect("the Print button");
    fixture.tree().is_disabled_key(print.node)
}

/// Whether the Done button is disabled.
fn done_disabled(fixture: &Fixture) -> bool {
    let done = fixture.by_label("Done").expect("the Done button");
    fixture.tree().is_disabled_key(done.node)
}

/// Why the app refuses the held Print.
const REFUSED: &str = "The printer cannot take this paper size.";

/// Print on a held dialog files its answer once, in a frame that runs twice too, and waits disabled; the app's refusal
/// shows under the rows with Print enabled again until a value changes; an accepted Print closes the dialog with the
/// held answer.
#[trial]
fn a_refused_print_keeps_a_held_dialog_open_until_a_value_changes() {
    let twice = Rc::new(Cell::new(false));
    let (mut fixture, host) = held_print(&twice);
    let id = dialog_id("print");
    let print = fixture.by_label("Print").expect("the Print button");
    twice.set(true);
    fixture.click(&print);
    assert_eq!(fixture.passes(), 2, "the frame ran a second pass");
    twice.set(false);
    fixture.idle(4);
    let filed = on_print(&host, HostedPrint::take_ok).flatten().expect("Print files the held answer");
    assert_eq!(filed.settings.destination, Destination::Printer("Office".into()));
    assert!(on_print(&host, HostedPrint::take_ok).flatten().is_none(), "the answer is filed once");
    assert!(host.borrow().is_open::<HostedPrint>(), "a held Print keeps the dialog open");
    assert!(print_disabled(&fixture), "Print waits disabled for the app's answer");
    assert_eq!(host.borrow().held_state(id), Some(HeldOk::Waiting));

    let (_, warnings) = craft_testkit::log::warnings(|| {
        on_print(&host, |dialog| dialog.answer_ok(Err(Label::from(REFUSED))));
        // A late worker reply after the refusal has already been shown must not log a second error.
        on_print(&host, |dialog| dialog.answer_ok(Err(Label::from("late reply"))));
    })
    .expect("capture print dialog warnings");
    assert_eq!(warnings, [format!("Print dialog refused the request: {REFUSED}")]);
    assert_eq!(host.borrow().held_state(id), Some(HeldOk::Refused(Label::from(REFUSED))));
    fixture.idle(4);
    assert!(host.borrow().is_open::<HostedPrint>(), "a refusal keeps the dialog open");
    assert!(fixture.by_label(REFUSED).is_some(), "the refusal shows under the rows");
    assert!(!print_disabled(&fixture), "a refusal enables Print again");
    let grayscale = fixture.by_label("Grayscale").expect("the Grayscale check box");
    fixture.click(&grayscale).idle(4);
    assert!(fixture.by_label(REFUSED).is_none(), "a changed value ends the refusal");
    assert_eq!(host.borrow().held_state(id), None, "nothing is held once the refusal ended");

    let print = fixture.by_label("Print").expect("the Print button");
    fixture.click(&print).idle(4);
    let filed = on_print(&host, HostedPrint::take_ok).flatten().expect("Print files again");
    assert!(filed.settings.grayscale, "the held answer has the changed value");
    on_print(&host, |dialog| dialog.answer_ok(Ok(())));
    assert_eq!(host.borrow().held_state(id), Some(HeldOk::Accepted), "the accepted Print closes at the next pass");
    fixture.idle(4);
    let answered = host.borrow_mut().take::<HostedPrint>().and_then(DialogResult::ok).expect("the accepted Print closes the dialog");
    assert_eq!(answered.finish, PrintFinish::Print);
    assert!(answered.settings.grayscale, "the dialog closes with the held answer");
}

/// The app can mark the settings it owns invalid (an empty page range): Print is disabled until they are valid again.
#[trial]
fn print_is_disabled_while_the_app_calls_the_settings_invalid() {
    let twice = Rc::new(Cell::new(false));
    let (mut fixture, host) = held_print(&twice);
    assert!(!print_disabled(&fixture), "the settings are valid until the app says otherwise");
    on_print(&host, |dialog| dialog.set_settings_valid(false));
    fixture.idle(4);
    assert!(print_disabled(&fixture), "Print is disabled on invalid settings");
    assert!(!done_disabled(&fixture), "Done is enabled on invalid settings");
    on_print(&host, |dialog| dialog.set_settings_valid(true));
    fixture.idle(4);
    assert!(!print_disabled(&fixture), "valid again, Print is enabled");
}

/// Taking back a held Print, as the app does when its Save as PDF picker is cancelled, enables Print again with the
/// values kept and no refusal, and the next Print files again.
#[trial]
fn a_withdrawn_print_enables_print_again_with_the_values_kept() {
    let twice = Rc::new(Cell::new(false));
    let (mut fixture, host) = held_print(&twice);
    let grayscale = fixture.by_label("Grayscale").expect("the Grayscale check box");
    fixture.click(&grayscale).idle(4);
    let print = fixture.by_label("Print").expect("the Print button");
    fixture.click(&print).idle(4);
    assert!(on_print(&host, HostedPrint::take_ok).flatten().is_some(), "Print files the held answer");
    assert!(print_disabled(&fixture), "Print waits disabled for the app's answer");
    assert!(done_disabled(&fixture), "Done is disabled while Print waits");

    on_print(&host, HostedPrint::release_ok);
    assert_eq!(host.borrow().held_state(dialog_id("print")), None, "nothing is held and no refusal stands");
    fixture.idle(4);
    assert!(host.borrow().is_open::<HostedPrint>(), "the dialog stays open");
    assert!(!print_disabled(&fixture), "Print is enabled again");
    assert!(!done_disabled(&fixture), "Done is enabled again");
    assert_eq!(on_print(&host, |dialog| dialog.state().settings.grayscale), Some(true), "the values stay");
    let print = fixture.by_label("Print").expect("the Print button");
    fixture.click(&print).idle(4);
    assert!(on_print(&host, HostedPrint::take_ok).flatten().is_some(), "the next Print files again");
}

/// Done on a held dialog files its answer once, as `choice: "done"` does. Done is disabled while the answer waits.
/// A refusal enables Done again. An accepted Done closes the dialog with the settings it showed.
#[trial]
fn done_on_a_held_dialog_files_its_answer_for_the_app() {
    let twice = Rc::new(Cell::new(false));
    let (mut fixture, host) = held_print(&twice);
    let grayscale = fixture.by_label("Grayscale").expect("the Grayscale check box");
    fixture.click(&grayscale).idle(4);
    let done = fixture.by_label("Done").expect("the Done button");
    twice.set(true);
    fixture.click(&done);
    twice.set(false);
    fixture.idle(4);
    let filed = on_print(&host, HostedPrint::take_ok).flatten().expect("Done files the held answer");
    assert_eq!(filed.finish, PrintFinish::Done);
    assert!(filed.settings.grayscale, "the held answer has the shown settings");
    assert!(on_print(&host, HostedPrint::take_ok).flatten().is_none(), "the answer is filed once");
    assert!(host.borrow().is_open::<HostedPrint>(), "a held Done keeps the dialog open until the app answers");
    assert_eq!(host.borrow().held_state(dialog_id("print")), Some(HeldOk::Waiting));
    assert!(done_disabled(&fixture), "Done is disabled while its answer waits");

    on_print(&host, |dialog| dialog.answer_ok(Err(Label::from(REFUSED))));
    fixture.idle(4);
    assert!(!done_disabled(&fixture), "a refusal enables Done again");
    let done = fixture.by_label("Done").expect("the Done button");
    fixture.click(&done).idle(4);

    on_print(&host, |dialog| dialog.answer_ok(Ok(())));
    fixture.idle(4);
    let answered = host.borrow_mut().take::<HostedPrint>().and_then(DialogResult::ok).expect("the accepted Done closes the dialog");
    assert_eq!(answered.finish, PrintFinish::Done);
    assert!(answered.settings.grayscale, "the dialog closes with the held answer");
}

/// An accepted Print closes the dialog with Print when Done is released in the same pass.
#[trial]
fn done_in_the_pass_that_accepts_a_held_print_closes_with_print() {
    let twice = Rc::new(Cell::new(false));
    let (mut fixture, host) = held_print(&twice);
    let done = fixture.by_label("Done").expect("the Done button");
    fixture.press(&done);
    on_print(&host, |dialog| {
        assert!(dialog.confirm(&egui::Context::default()).is_none(), "confirm files Print for the app");
        dialog.answer_ok(Ok(()));
    });
    fixture.release(&done);
    let answered = host.borrow_mut().take::<HostedPrint>().and_then(DialogResult::ok).expect("the accepted Print closes the dialog");
    assert_eq!(answered.finish, PrintFinish::Print);
}

/// Escape in the pass that releases Done cancels a held dialog and files no answer.
#[trial]
fn escape_in_the_pass_that_releases_done_cancels_held_print() {
    let twice = Rc::new(Cell::new(false));
    let (mut fixture, host) = held_print(&twice);
    let done = fixture.by_label("Done").expect("the Done button");
    fixture.press(&done);

    let layer = overlay::top(fixture.ctx()).expect("the print dialog is the top layer");
    overlay::request_close_when_shown(fixture.ctx(), layer, CloseReason::Escape);
    fixture.frame(vec![pointer::release(done.center()), key_press(Key::Escape, Modifiers::NONE)]);

    assert!(on_print(&host, HostedPrint::take_ok).flatten().is_none(), "Done files no answer on cancel");
    assert!(matches!(host.borrow_mut().take::<HostedPrint>(), Some(DialogResult::Cancel)), "Escape cancels the held print in the release frame");
}

/// Letter paper in points.
const LETTER: Vec2 = Vec2::new(612.0, 792.0);

/// A sheet of two pages: a picture turned a quarter counter-clockwise, and a page with no picture yet that hangs over
/// the paper's right edge. The turned page's picture keeps its top edge up the cell's left side, the stand-in shows its
/// number, and both are cut at the paper's edge.
#[trial]
fn a_sheet_of_pages_places_each_page_inside_the_paper() {
    // The cell x 72..312, y 72..432: the picture's top-left is the cell's bottom-left, its top-right the cell's top-left.
    let turned = [pos2(72.0, 432.0), pos2(72.0, 72.0), pos2(312.0, 72.0), pos2(312.0, 432.0)];
    // x 400..700 on paper 612 wide; the centre (550, 600) stays on the paper.
    let overhanging = [pos2(400.0, 500.0), pos2(700.0, 500.0), pos2(700.0, 700.0), pos2(400.0, 700.0)];
    let made = Rc::new(Cell::new(None::<TextureId>));
    let seen = Rc::clone(&made);
    let mut settings = Settings::default();
    let mut fields = DialogFields::default();
    let printers = vec![Printer::new("Office")];
    let mut fixture = Fixture::new(move |ui| {
        let texture = picture(ui).id;
        seen.set(Some(texture));
        let whole = Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0));
        let pages = vec![SheetPage::new(turned, "1").picture(texture, whole), SheetPage::new(overhanging, "2")];
        let sheet = PrintSheet::pages(LETTER, pages, "Letter, 2 pages".into());
        let _ =
            PrintDialog::new(Bind::bound(&mut settings), &printers, Bind::bound(&mut fields)).sheet(&sheet).layout(PrintLayout::Document).show(ui);
    });
    fixture.room(Vec2::new(1400.0, 1000.0));
    fixture.settle();
    assert!(fixture.by_label("Image box").is_none(), "a sheet of pages has no image box to drag");
    let well = fixture.by_label("Print preview image").expect("the preview is in the access tree").rect;
    // The paper stands inset in the well by 4% of its width.
    let room = well.shrink(well.width() * 0.04);
    let scale = (room.width() / LETTER.x).min(room.height() / LETTER.y);
    let origin = room.center() - LETTER * scale / 2.0;
    let screen = |at: Pos2| origin + at.to_vec2() * scale;
    let paper = Rect::from_min_size(origin, LETTER * scale);

    let shapes = fixture.frame_shapes();
    let texture = made.get().expect("the page picture was made");
    let quad = shapes
        .iter()
        .find_map(|shape| match shape {
            Shape::Mesh(mesh) if mesh.texture_id == texture => Some(mesh.clone()),
            _ => None,
        })
        .expect("the first page is painted as a textured quad");
    let corners: Vec<Pos2> = quad.vertices.iter().map(|vertex| vertex.pos).collect();
    let expected: Vec<Pos2> = turned.iter().map(|corner| screen(*corner)).collect();
    assert_eq!(corners.len(), 4, "one quad: {corners:?}");
    assert!(corners.iter().zip(&expected).all(|(at, want)| (*at - *want).length() < 0.01), "the quad's corners {corners:?} are {expected:?}");
    let uvs: Vec<Pos2> = quad.vertices.iter().map(|vertex| vertex.uv).collect();
    assert_eq!(uvs, vec![pos2(0.0, 0.0), pos2(1.0, 0.0), pos2(1.0, 1.0), pos2(0.0, 1.0)], "the picture's corners pair with the page's in order");

    let reach = screen(pos2(700.0, 700.0));
    let stand_in = shapes.iter().any(|shape| match shape {
        Shape::Mesh(mesh) => mesh.texture_id != texture && mesh.vertices.iter().any(|vertex| (vertex.pos - reach).length() < 0.5),
        _ => false,
    });
    assert!(stand_in, "the page with no picture is painted as a stand-in");
    let number = fixture.texts().iter().find(|run| run.text == "2").expect("the stand-in shows its number");
    assert!((number.rect.center() - screen(pos2(550.0, 600.0))).length() < 1.0, "the number is centred on the page: {:?}", number.rect);
    assert!(paper.expand(0.5).contains_rect(number.clip), "the page is cut at the paper's edge: clip {:?}, paper {paper:?}", number.clip);
    assert!(!number.clip.contains(reach), "the overhang past the paper is not shown");
}

/// The paper of a sheet of pages is one white sheet in every theme, so the gaps between its pages are paper, not the
/// dark of a dark theme.
#[trial]
fn the_paper_of_a_sheet_is_white_in_a_dark_theme() {
    use craft_theme::{Contrast, Mode};
    let mut settings = Settings::default();
    let mut fields = DialogFields::default();
    let printers = vec![Printer::new("Office")];
    let page = |at: f32| SheetPage::new([pos2(at, 100.0), pos2(at + 200.0, 100.0), pos2(at + 200.0, 400.0), pos2(at, 400.0)], "1");
    let mut fixture = Fixture::new(move |ui| {
        let sheet = PrintSheet::pages(LETTER, vec![page(50.0), page(300.0)], "Letter".into());
        let _ =
            PrintDialog::new(Bind::bound(&mut settings), &printers, Bind::bound(&mut fields)).sheet(&sheet).layout(PrintLayout::Document).show(ui);
    });
    fixture.room(Vec2::new(1400.0, 1000.0));
    fixture.theme(Mode::Dark, Contrast::Standard).settle();
    let room = fixture.by_label("Print preview image").expect("the preview is in the access tree").rect;
    let scale = (room.width() / LETTER.x).min(room.height() / LETTER.y);
    let origin = room.center() - LETTER * scale / 2.0;
    let gap = origin + vec2(275.0, 250.0) * scale;
    let shapes = fixture.frame_shapes();
    let fill_at_gap = shapes.iter().rev().find_map(|shape| match shape {
        Shape::Rect(rect) if rect.rect.contains(gap) && rect.fill != Color32::TRANSPARENT => Some(rect.fill),
        Shape::Mesh(mesh) if mesh.calc_bounds().contains(gap) && mesh.texture_id == TextureId::default() => mesh.vertices.first().map(|v| v.color),
        _ => None,
    });
    assert_eq!(fill_at_gap, Some(Color32::WHITE), "the gap between two pages is white paper");
}

/// Long options and a compact parent window must not push the paper outside the print dialog.
#[trial]
fn a_document_print_preview_stays_visible_beside_tall_controls() {
    let mut settings = Settings::default();
    let mut fields = DialogFields::default();
    let printers = vec![Printer::new("A long network printer destination name")];
    let mut controls: Vec<_> = (0..16)
        .map(|i| Param::read_only_text(format!("option-{i}"), Label::default(), "Ein umfassender lokalisierter Einstellungsname für den Druckdialog"))
        .collect();
    controls.insert(
        0,
        Param::custom("paper-actions", Label::default(), |ui, _, _| {
            use craft_ui::buttons::Button;
            use craft_ui::contract::{Show as _, ShowContainer as _};
            craft_ui::layout_components::Row::new()
                .show(ui, |ui, _| {
                    for word in ["Eigenes Papierformat", "Seiteneinrichtung", "Papier passend zur Seite (100 %)"] {
                        Button::new(word).show(ui);
                    }
                })
                .output
        })
        .full_width(),
    );
    let sections = vec![PrintSection::new("More settings", controls)];
    let mut fixture = Fixture::new(move |ui| {
        let sheet = PrintSheet::new(LETTER, Rect::from_min_size(IMAGE_AT, IMAGE_SIZE), picture(ui), "Letter".into());
        let _ = PrintDialog::new(Bind::bound(&mut settings), &printers, Bind::bound(&mut fields))
            .sheet(&sheet)
            .layout(PrintLayout::Document)
            .sections(&sections)
            .show(ui);
    });
    use craft_ui::runtime::env::Direction;
    for direction in [Direction::Ltr, Direction::Rtl] {
        for width in [700.0, 1000.0, 1400.0] {
            fixture.direction(direction).room(Vec2::new(width, 600.0)).settle();
            let parent = fixture.by_role(craft_ui::contract::Role::DIALOG)[0].rect;
            let preview = fixture.by_label("Print preview image").expect("paper preview").rect;
            let options = fixture.by_label("Eigenes Papierformat").expect("paper format button").rect;
            assert_eq!(preview.center().x < options.center().x, direction.is_rtl(), "{direction:?} at {width}");
            assert!(preview.width() >= 200.0, "preview too narrow at {width}: {preview:?}");
            assert!(preview.top() >= parent.top() && preview.bottom() <= parent.bottom() + 1.0, "{width}: {preview:?} in {parent:?}");
            assert!(preview.left() >= parent.left() && preview.right() <= parent.right() + 1.0, "{width}: {preview:?} in {parent:?}");
        }
    }
}

/// A message standing in for the sheet is read out as text where it is painted, inside the preview.
#[trial]
fn a_message_in_place_of_the_sheet_is_in_the_access_tree() {
    const WHY: &str = "The page range selects no pages.";
    let mut settings = Settings::default();
    let mut fields = DialogFields::default();
    let printers = vec![Printer::new("Office")];
    let mut fixture = Fixture::new(move |ui| {
        let sheet = PrintSheet::message(LETTER, WHY.into(), "No pages".into());
        let _ =
            PrintDialog::new(Bind::bound(&mut settings), &printers, Bind::bound(&mut fields)).sheet(&sheet).layout(PrintLayout::Document).show(ui);
    });
    fixture.room(Vec2::new(1400.0, 1000.0));
    fixture.settle();
    let room = fixture.by_label("Print preview image").expect("the preview is in the access tree").rect;
    let message = fixture.by_label(WHY).expect("the message is in the access tree");
    assert!(room.expand(0.5).contains_rect(message.rect), "the message {:?} is read where the preview {room:?} paints it", message.rect);
}

/// The slanted lines `fixture` paints: the lines of a hatch.
fn hatch(fixture: &mut Fixture) -> Vec<[Pos2; 2]> {
    let slanted = |[a, b]: &[Pos2; 2]| (a.x - b.x).abs() > 0.5 && (a.y - b.y).abs() > 0.5;
    let shapes = fixture.frame_shapes();
    let lines = shapes.iter().filter_map(|shape| match shape {
        Shape::Path(path) => <[Pos2; 2]>::try_from(path.points.as_slice()).ok(),
        Shape::LineSegment { points, .. } => Some(*points),
        _ => None,
    });
    lines.filter(slanted).collect()
}

/// What does not fit is hatched on the paper only, and is said in text under the preview and to assistive technology. A
/// sheet that fits has none of it.
#[trial]
fn content_that_does_not_fit_is_hatched_on_the_paper_and_said_in_text() {
    const WHY: &str = "Does not fit the paper";
    const UNPRINTABLE: &str = "Outside the printable area";
    let show = |overflow: Vec<Rect>| {
        let mut settings = Settings::default();
        let mut fields = DialogFields::default();
        let printers = vec![Printer::new("Office")];
        let mut fixture = Fixture::new(move |ui| {
            let sheet = PrintSheet::pages(LETTER, Vec::new(), "Letter".into()).overflow(overflow.clone());
            let _ = PrintDialog::new(Bind::bound(&mut settings), &printers, Bind::bound(&mut fields)).sheet(&sheet).show(ui);
        });
        fixture.room(Vec2::new(1400.0, 1000.0));
        fixture.settle();
        fixture
    };
    let said = |fixture: &Fixture| {
        let preview = fixture.by_label("Print preview image").expect("the preview is in the access tree");
        fixture.tree().description_of(preview.node).map(str::to_owned)
    };

    let mut fits = show(Vec::new());
    assert!(hatch(&mut fits).is_empty(), "nothing is hatched on a sheet that fits");
    assert!(fits.by_label(WHY).is_none() && said(&fits).is_none(), "and nothing is said");

    // Past the right edge, so the paper cuts the area.
    let mut cut = show(vec![Rect::from_min_max(pos2(500.0, 100.0), pos2(900.0, 300.0))]);
    let room = cut.by_label("Print preview image").expect("the preview").rect;
    let lines = hatch(&mut cut);
    assert!(!lines.is_empty(), "the area is hatched");
    // The paper stands inset in the preview, so a line at the preview's edge has left it.
    assert!(lines.iter().flatten().all(|point| point.x < room.right() - 1.0), "the paper cuts the hatch: {lines:?} in {room:?}");
    assert!(cut.by_label(WHY).is_some(), "the text stands under the preview");
    assert_eq!(said(&cut).as_deref(), Some(WHY));

    // On the paper, up to its very edge, only the printer's reach is missed.
    let mut on_paper = show(vec![Rect::from_min_max(pos2(0.0, 774.0), pos2(612.0, 792.0))]);
    assert!(!hatch(&mut on_paper).is_empty(), "the area is hatched");
    assert!(on_paper.by_label(WHY).is_none(), "the content fits the paper");
    assert!(on_paper.by_label(UNPRINTABLE).is_some());
    assert_eq!(said(&on_paper).as_deref(), Some(UNPRINTABLE));
    // One area off the paper decides, whatever the others do.
    let both = show(vec![Rect::from_min_max(pos2(0.0, 774.0), pos2(612.0, 792.0)), Rect::from_min_max(pos2(600.0, 0.0), pos2(620.0, 9.0))]);
    assert!(both.by_label(WHY).is_some() && both.by_label(UNPRINTABLE).is_none());

    // Wholly beyond the paper there is nothing to hatch, and the text still says it.
    let mut beyond = show(vec![Rect::from_min_max(pos2(700.0, 100.0), pos2(900.0, 300.0))]);
    assert!(hatch(&mut beyond).is_empty(), "nothing is hatched beyond the paper");
    assert!(beyond.by_label(WHY).is_some());
}

/// A sheet's name is the drawing's accessible name in every view, by itself; the description still says what does not fit.
/// Without one the drawing keeps the dialog's name for it.
#[trial]
fn a_sheet_names_its_drawing_in_every_view() {
    const PLAIN: &str = "Print preview image";
    const NAMED: &str = "Preview: sheet 2 of 5";
    for view in [PrintPreviewView::Standard, PrintPreviewView::Text, PrintPreviewView::Paper] {
        for (name, shown, absent) in [(None, PLAIN, NAMED), (Some(NAMED), NAMED, PLAIN)] {
            let mut settings = Settings::default();
            let mut fields = DialogFields::default();
            let mut fixture = Fixture::new(move |ui| {
                let sheet = PrintSheet::pages(LETTER, Vec::new(), "Letter".into());
                let sheet = sheet.overflow(vec![Rect::from_min_max(pos2(500.0, 100.0), pos2(900.0, 300.0))]);
                let sheet = if let Some(name) = name { sheet.name(name) } else { sheet };
                let dialog = PrintDialog::new(Bind::bound(&mut settings), &[], Bind::bound(&mut fields));
                let _ = dialog.sheet(&sheet).preview_view(Bind::given(view)).show(ui);
            });
            fixture.room(Vec2::new(1400.0, 1000.0));
            fixture.settle();
            let drawing = fixture.by_label(shown).unwrap_or_else(|| panic!("{view:?}: the drawing is named {shown}"));
            assert!(fixture.by_label(absent).is_none(), "{view:?}: and not {absent}");
            assert_eq!(fixture.tree().description_of(drawing.node), Some("Does not fit the paper"), "{view:?}, {shown}");
        }
    }
}

/// The lists of the Text and Paper views read from the right in a right-to-left interface; the drawing of the paper does
/// not turn: its height stands at the left either way.
#[trial]
fn the_views_lists_follow_the_reading_direction_and_the_paper_does_not() {
    let painted = |fixture: &Fixture, text: &str| {
        let run = fixture.texts().iter().find(|run| run.text == text).map(|run| run.rect);
        run.unwrap_or_else(|| panic!("{text} is painted: {:?}", fixture.texts()))
    };
    for direction in [Direction::Ltr, Direction::Rtl] {
        for (view, label, value) in [(PrintPreviewView::Text, "Stock", "Cream"), (PrintPreviewView::Paper, "Largest size", "Tabloid")] {
            let (mut fixture, _host) = viewed(Some(view));
            fixture.direction(direction).settle();
            let (label, value) = (painted(&fixture, label), painted(&fixture, value));
            let (first, second) = if direction == Direction::Ltr { (label, value) } else { (value, label) };
            assert!(first.right() <= second.left(), "{view:?} {direction:?}: label {label:?}, value {value:?}");
            let preview = fixture.by_label("Print preview image").expect("the preview").rect.expand(0.5);
            assert!(preview.contains_rect(label) && preview.contains_rect(value), "{view:?} {direction:?}: inside {preview:?}");
            if view == PrintPreviewView::Paper {
                let (height, width) = (painted(&fixture, "792 pt"), painted(&fixture, "612 pt"));
                assert!(height.center().x < width.center().x, "{direction:?}: height {height:?}, width {width:?}");
            }
        }
    }
}

/// An area with a coordinate that is no number is no area, wherever the sheet has it: nothing of it is painted or said. An
/// infinite one reaches past every edge.
#[trial]
fn an_area_without_a_place_is_skipped_and_an_infinite_one_is_cut() {
    const NAN: f32 = f32::NAN;
    const FAR: f32 = f32::INFINITY;
    let area = |x0: f32, y0: f32, x1: f32, y1: f32| Rect::from_min_max(pos2(x0, y0), pos2(x1, y1));
    let sheet = |paper: Vec2| PrintSheet::pages(paper, Vec::new(), "Letter".into());
    let mut cases = Vec::new();
    // One coordinate at a time, on every input that takes an area.
    for broken in [area(NAN, 0.0, 90.0, 90.0), area(0.0, NAN, 90.0, 90.0), area(0.0, 0.0, NAN, 90.0), area(0.0, 0.0, 90.0, NAN)] {
        cases.push((format!("overflow {broken:?}"), sheet(LETTER).overflow(vec![broken]), false, false));
        cases.push((format!("slug {broken:?}"), sheet(LETTER).slugs(vec![broken]), false, false));
        cases.push((format!("border {broken:?}"), sheet(LETTER).borders(vec![broken]), false, false));
        cases.push((format!("outline {broken:?}"), sheet(LETTER).outlines(vec![broken]), false, false));
        cases.push((format!("printable {broken:?}"), sheet(LETTER).printable(broken).hatch_unprintable(true), false, false));
        let known = area(0.0, 0.0, 90.0, 90.0);
        cases.push((format!("overflow {broken:?} beside a known one"), sheet(LETTER).overflow(vec![broken, known]), true, false));
    }
    cases.push(("paper".to_owned(), sheet(vec2(NAN, 792.0)).printable(area(9.0, 9.0, 90.0, 90.0)).hatch_unprintable(true), false, false));
    let whole = area(-FAR, -FAR, FAR, FAR);
    cases.push(("infinite overflow".to_owned(), sheet(LETTER).overflow(vec![whole]), true, true));
    cases.push(("half infinite overflow".to_owned(), sheet(LETTER).overflow(vec![area(300.0, 300.0, FAR, FAR)]), true, true));
    for (kind, area) in [("infinite", whole), ("half infinite", area(300.0, 300.0, FAR, FAR)), ("no", Rect::NOTHING)] {
        cases.push((format!("{kind} border"), sheet(LETTER).borders(vec![area]), false, false));
        cases.push((format!("{kind} outline"), sheet(LETTER).outlines(vec![area]), false, false));
        cases.push((format!("{kind} slug"), sheet(LETTER).slugs(vec![area]), false, false));
        cases.push((format!("{kind} printable area"), sheet(LETTER).printable(area), false, false));
    }
    cases.push(("no overflow".to_owned(), sheet(LETTER).overflow(vec![Rect::NOTHING]), false, false));
    cases.push(("infinite printable area, hatched outside".to_owned(), sheet(LETTER).printable(whole).hatch_unprintable(true), false, false));

    let case = Rc::new(RefCell::new((sheet(LETTER), PrintPreviewView::Standard)));
    let shown = Rc::clone(&case);
    let mut settings = Settings::default();
    let mut fields = DialogFields::default();
    let mut fixture = Fixture::new(move |ui| {
        let (sheet, view) = &*shown.borrow();
        let dialog = PrintDialog::new(Bind::bound(&mut settings), &[], Bind::bound(&mut fields));
        let _ = dialog.sheet(sheet).preview_view(Bind::given(*view)).show(ui);
    });
    fixture.room(Vec2::new(1400.0, 1000.0));
    for view in [PrintPreviewView::Standard, PrintPreviewView::Paper] {
        for (name, sheet, hatched, off_paper) in cases.clone() {
            *case.borrow_mut() = (sheet, view);
            fixture.settle();
            let lines = hatch(&mut fixture);
            // The Paper view marks no overflow.
            assert_eq!(!lines.is_empty(), hatched && view == PrintPreviewView::Standard, "{name} in {view:?}: {lines:?}");
            assert_eq!(fixture.by_label("Does not fit the paper").is_some(), off_paper, "{name} in {view:?}");
            let finite = |points: &[Pos2]| points.iter().all(|point| point.is_finite());
            for shape in fixture.frame_shapes() {
                let painted = match &shape {
                    Shape::Path(path) => finite(&path.points),
                    Shape::LineSegment { points, .. } => finite(points),
                    Shape::Rect(rect) => !rect.rect.any_nan(),
                    Shape::Mesh(mesh) => mesh.vertices.iter().all(|vertex| vertex.pos.is_finite()),
                    _ => true,
                };
                assert!(painted, "{name} in {view:?} paints {shape:?}");
            }
        }
    }
}

/// The hosted dialog on a sheet with an image box, a printable area and one detail, with the control over the views when
/// `view` names the first.
fn viewed(view: Option<PrintPreviewView>) -> (Fixture, Rc<RefCell<DialogHost>>) {
    let dialog = HostedPrint::new(State::default(), DialogFields::default(), Vec::new());
    let dialog = match view {
        Some(view) => dialog.preview_view(view),
        None => dialog,
    };
    let host = Rc::new(RefCell::new(DialogHost::new()));
    host.borrow_mut().open(dialog);
    let shown = Rc::clone(&host);
    let mut fixture = Fixture::new(move |ui| {
        let sheet = PrintSheet::new(LETTER, Rect::from_min_size(IMAGE_AT, IMAGE_SIZE), picture(ui), "Letter".into())
            .printable(Rect::from_min_max(pos2(18.0, 27.0), pos2(576.0, 747.0)))
            .rows(vec![("Stock".into(), "Cream".into())])
            .paper_rows(vec![("Largest size".into(), "Tabloid".into())]);
        on_print(&shown, |print| print.set_sheet(sheet));
        shown.borrow_mut().run(ui);
    });
    fixture.room(Vec2::new(1400.0, 1000.0));
    fixture.settle();
    (fixture, host)
}

/// The view the hosted dialog shows.
fn shown_view(host: &Rc<RefCell<DialogHost>>) -> Option<PrintPreviewView> {
    on_print(host, |print| print.shown_preview_view()).flatten()
}

/// The control over the preview's views is there only when the host asks for it. A click on the drawing shows the next
/// view and the first after the last, wherever it lands, the image box included, and the control picks one with the
/// keyboard.
#[trial]
fn the_preview_view_steps_by_a_click_and_by_the_keyboard() {
    let (mut fixture, host) = viewed(None);
    assert!(fixture.by_role(Role::RADIO_GROUP).is_empty(), "no control without a view");
    let image = fixture.by_label("Image box").expect("the image box");
    fixture.click(&image).settle();
    assert!(fixture.by_label("Image box").is_some(), "a click steps nothing");
    assert_eq!(shown_view(&host), None);

    let (mut fixture, host) = viewed(Some(PrintPreviewView::Standard));
    assert_eq!(fixture.by_role(Role::RADIO_BUTTON).len(), 3, "a button for each view");
    let image = fixture.by_label("Image box").expect("the image box");
    fixture.click(&image).settle();
    assert_eq!(shown_view(&host), Some(PrintPreviewView::Text), "a click on the image box steps the view");
    assert!(fixture.by_label("Image box").is_none(), "the Text view has nothing to drag");
    assert!(fixture.by_label("Stock: Cream").is_some(), "it lists the sheet's details");
    assert!(fixture.by_label("Largest size: Tabloid").is_none(), "and not the Paper view's rows");
    for next in [PrintPreviewView::Paper, PrintPreviewView::Standard] {
        let preview = fixture.by_label("Print preview image").expect("the preview");
        fixture.click(&preview).settle();
        assert_eq!(shown_view(&host), Some(next));
    }

    // A click on a segment leaves the keyboard focus where it was.
    let standard = fixture.by_label("Standard").expect("the view's button");
    fixture.access(AccessActionKind::Focus, &standard).settle();
    fixture.key(Key::ArrowRight, Modifiers::NONE).settle();
    fixture.key(Key::Space, Modifiers::NONE).settle();
    assert_eq!(shown_view(&host), Some(PrintPreviewView::Text), "the arrow keys and Space pick a view");
}

/// The Paper view reads out the paper's sides and each margin, in points until the host names a unit. The four margins
/// of the sheet differ, so a swapped pair shows.
#[trial]
fn the_paper_view_reads_out_the_paper_and_its_margins() {
    let (fixture, _host) = viewed(Some(PrintPreviewView::Paper));
    for text in ["Paper width: 612 pt", "Paper height: 792 pt", "Left margin: 18 pt", "Top margin: 27 pt", "Right margin: 36 pt"] {
        assert!(fixture.by_label(text).is_some(), "{text} is read out");
    }
    let bottom = fixture.by_label("Bottom margin: 45 pt").expect("the bottom margin").rect;
    let top = fixture.by_label("Top margin: 27 pt").expect("the top margin").rect;
    assert!(top.bottom() < bottom.top(), "each number stands at its own edge");
    let more = fixture.by_label("Largest size: Tabloid").expect("the paper's own rows are listed").rect;
    let preview = fixture.by_label("Print preview image").expect("the preview").rect;
    assert!(
        more.top() >= bottom.bottom() && preview.expand(0.5).contains_rect(more),
        "under the drawing, in the preview: {more:?} {bottom:?} {preview:?}"
    );
    assert!(fixture.texts().iter().any(|run| run.text == "Tabloid"), "and painted");
    assert!(fixture.by_label("Stock: Cream").is_none(), "the Text view's rows stay there");
}

/// The views that draw the image box put it where the value says, also where that is not the sheet's own corner.
#[trial]
fn the_image_box_stands_at_the_value_in_every_view_that_draws_it() {
    const PAPER: Color32 = Color32::from_rgb(0x21, 0x43, 0x65);
    for view in [PrintPreviewView::Standard, PrintPreviewView::Paper] {
        for at in [IMAGE_AT, pos2(250.0, 400.0)] {
            let mut fixture = Fixture::new(move |ui| {
                let sheet = PrintSheet::new(LETTER, Rect::from_min_size(IMAGE_AT, IMAGE_SIZE), picture(ui), "Letter".into()).paper_color(PAPER);
                let _ = PrintPreview::new("Preview", &sheet, Bind::given(at)).view(view).show(ui);
            });
            fixture.settle();
            let shapes = fixture.frame_shapes();
            let paper = shapes.iter().find_map(|shape| match shape {
                Shape::Rect(rect) if rect.fill == PAPER => Some(rect.rect),
                _ => None,
            });
            let image = shapes.iter().find_map(|shape| match shape {
                Shape::Mesh(mesh) if view == PrintPreviewView::Standard && mesh.texture_id != TextureId::default() => Some(mesh.calc_bounds()),
                // The outline: the four corners, and the first again.
                Shape::Path(path) if view == PrintPreviewView::Paper && path.points.len() == 5 => Some(Rect::from_points(&path.points)),
                _ => None,
            });
            let (paper, image) = (paper.expect("the paper"), image.expect("the image box"));
            let shown = Pos2::ZERO + (image.min - paper.min) * LETTER.x / paper.width();
            assert!((shown - at).length() < 2.0, "{view:?}: the box stands at {shown:?}, the value is {at:?}");
        }
    }
}

/// Automation lists and sets the view while the dialog has the control over it, and refuses the key otherwise.
#[trial]
fn automation_sets_the_preview_view() {
    let ctx = egui::Context::default();
    let print = || HostedPrint::new(State::default(), DialogFields::default(), Vec::new());
    let mut dialog = print().preview_view(PrintPreviewView::Standard);
    dialog.set_json_field(&ctx, "previewView", serde_json::json!("paper")).expect("a view is named");
    assert_eq!(dialog.json_fields().expect("a listing")["previewView"], "paper");
    assert!(dialog.set_json_field(&ctx, "previewView", serde_json::json!("sideways")).is_err());
    assert_eq!(dialog.shown_preview_view(), Some(PrintPreviewView::Paper), "a refused name changes nothing");
    let mut plain = print();
    assert!(plain.set_json_field(&ctx, "previewView", serde_json::json!("paper")).is_err());
    assert!(plain.json_fields().expect("a listing").get("previewView").is_none());
}

/// The settings alone take no key of what they don't show, and list none, whatever the app gave the dialog; a row of the
/// app's own with such a key is a row. The preset editor has no view either.
#[trial]
fn automation_leaves_out_what_a_mode_does_not_show() {
    let ctx = egui::Context::default();
    let dialog = |mode: PrintMode, sections: Vec<PrintSection>| {
        let mut dialog = HostedPrint::new(State::default(), DialogFields::default(), sections).layout(PrintLayout::Sections).mode(mode);
        dialog.set_presets(vec![PresetRow::item("proof".to_owned(), "Proof", 0)], Some("proof".to_owned()), Vec::new());
        dialog.set_sheet(PrintSheet::pages(LETTER, Vec::new(), "Letter".into()).count(3));
        dialog.preview_view(PrintPreviewView::Standard)
    };
    let values = [
        ("printer", serde_json::Value::Null),
        ("copies", 2.into()),
        ("duplex", "off".into()),
        ("grayscale", true.into()),
        ("collate", true.into()),
        ("sheet", 1.into()),
        ("preset", "proof".into()),
        ("previewView", "paper".into()),
    ];
    let mut settings = dialog(PrintMode::Settings, Vec::new());
    for (key, value) in values {
        let refused = settings.set_json_field(&ctx, key, value).expect_err(key);
        assert!(refused.contains("takes no input now"), "{key}: {refused}");
        assert!(settings.json_fields().expect("a listing").get(key).is_none(), "{key} is not listed");
    }
    assert!(settings.take_preset_events().is_empty(), "no preset is applied");
    assert_eq!(settings.shown_preview_view(), Some(PrintPreviewView::Standard));

    let row = |key: &str| vec![Param::new(key, "Number", ParamKind::int(Some(1), Some(9), 1))];
    for key in ["sheet", "copies", "preset", "name", "quality"] {
        let in_section = dialog(PrintMode::Settings, vec![PrintSection::new("General", row(key))]);
        let in_header = dialog(PrintMode::Settings, Vec::new()).header(row(key));
        for mut settings in [in_section, in_header] {
            settings.set_json_field(&ctx, key, serde_json::json!(4)).expect("the app's row takes the key");
            assert_eq!(settings.json_fields().expect("a listing")[key].as_f64(), Some(4.0), "{key}");
        }
        // Another layout shows no header.
        let mut hidden = dialog(PrintMode::Settings, Vec::new()).header(row(key)).layout(PrintLayout::Document);
        assert!(hidden.set_json_field(&ctx, key, serde_json::json!(4)).is_err(), "{key} has no row");
    }

    let mut editor = dialog(PrintMode::PresetEditor, Vec::new());
    assert!(editor.set_json_field(&ctx, "previewView", serde_json::json!("paper")).is_err());
    let listed = editor.json_fields().expect("a listing");
    assert!(listed.get("previewView").is_none() && listed.get("copies").is_some(), "the editor's other keys stay: {listed}");
}

/// The row with the key takes the value before a row of another section that has that key as a companion, and read-only
/// text lists none.
#[trial]
fn the_settings_mode_prefers_a_rows_own_key_and_lists_no_value_of_a_text_row() {
    let ctx = egui::Context::default();
    let look = Param::custom("lut", "Look", |ui, _, _| ui.allocate_response(vec2(20.0, 20.0), egui::Sense::hover())).companions(["file"]);
    let sections = |file: Param| vec![PrintSection::new("Look", vec![look.clone()]), PrintSection::new("File", vec![file])];
    let copies = Param::new("file", "Files", ParamKind::int(Some(1), Some(9), 1));
    let mut dialog = HostedPrint::new(State::default(), DialogFields::default(), sections(copies)).mode(PrintMode::Settings);
    assert!(dialog.set_json_field(&ctx, "file", serde_json::json!("warm.cube")).is_err(), "the row with the key checks the value");
    dialog.set_json_field(&ctx, "file", serde_json::json!(3)).expect("a number the row takes");

    dialog.set_sections(vec![PrintSection::new("File", vec![Param::read_only_text("file", "Files", "Three")])]);
    let listed = dialog.json_fields().expect("a listing");
    assert!(listed.get("file").is_none(), "read-only text has no value: {listed}");
}

/// The row with the key takes the value also when a row before it in the same list has that key as a companion, and what
/// the set changed in the rows beside it is reported. A row its conditions hide is refused and stays listed.
#[trial]
fn the_settings_mode_sets_the_row_with_the_key_within_one_list() {
    let ctx = egui::Context::default();
    let int = |key: &str| Param::new(key, "Count", ParamKind::int(Some(1), Some(9), 1));
    let rows = vec![
        Param::custom("lut", "Look", |ui, _, _| ui.allocate_response(vec2(20.0, 20.0), egui::Sense::hover())).companions(["file"]),
        int("file").on_change(|fields| fields.set("copies", FieldValue::Int(7))),
        int("copies").visible_when("file", FieldValue::Int(1)),
    ];
    let sections = vec![PrintSection::new("Look", rows)];
    let mut dialog = HostedPrint::new(State::default(), DialogFields::default(), sections).mode(PrintMode::Settings);
    assert!(dialog.set_json_field(&ctx, "file", serde_json::json!("warm.cube")).is_err(), "the row with the key checks the value");
    dialog.set_json_field(&ctx, "file", serde_json::json!(3)).expect("a number the row takes");
    assert_eq!(dialog.requests_mut().take_named(), ["file"]);
    assert!(dialog.requests_mut().take_edited().contains(&"copies".to_owned()), "the rule changed the row beside it");

    assert!(dialog.set_json_field(&ctx, "copies", serde_json::json!(2)).is_err(), "the row is hidden");
    let listed = dialog.json_fields().expect("a listing");
    assert_eq!(listed.get("copies"), Some(&serde_json::json!(7)), "its value stays listed");
}

/// The settings alone take every field a row shown there owns, not its key only, and report each to the app as named by
/// automation, rows with a printer setting's key included. They list what those rows keep, and a row that is gone takes
/// its values out of the listing.
#[trial]
fn the_settings_mode_sets_and_lists_what_its_rows_keep() {
    let ctx = egui::Context::default();
    let rows = || {
        let tones = ParamKind::choice(vec![("plain".into(), "Plain".into()), ("other".into(), "Other…".into())], None);
        vec![
            Param::custom("lut", "Look", |ui, _, _| ui.allocate_response(vec2(20.0, 20.0), egui::Sense::hover())).companions(["file"]),
            Param::new("tone", "Tone", tones).option_picks_color("other", "toneColor", "Tone"),
            Param::number_with_units("width", "Width", 1.0, 1.0, 0, vec![NumberUnit::new("in", UnitKind::Inches, "Inches", 72.0)]),
            Param::files("pictures", "Pictures"),
            Param::new("copies", "Copies", ParamKind::int(Some(1), Some(9), 1)),
            Param::new("duplex", "Duplex", ParamKind::text("")),
            Param::new("grayscale", "Grayscale", ParamKind::bool(false)),
        ]
    };
    let sets = [
        ("lut", serde_json::json!("warm")),
        ("file", serde_json::json!("warm.cube")),
        ("tone", serde_json::json!("other")),
        ("toneColor", serde_json::json!([1.0, 0.0, 0.0])),
        ("width", serde_json::json!(4.0)),
        ("width.unit", serde_json::json!("in")),
        ("pictures", serde_json::json!({ "files": [], "folder": "/pictures", "useFolder": true })),
        ("copies", serde_json::json!(2)),
        ("duplex", serde_json::json!("booklet")),
        ("grayscale", serde_json::json!(true)),
    ];
    for in_header in [false, true] {
        let mut dialog =
            HostedPrint::new(State::default(), DialogFields::default(), Vec::new()).layout(PrintLayout::Sections).mode(PrintMode::Settings);
        let show = |dialog: &mut HostedPrint, rows: Vec<Param>| {
            if in_header { dialog.set_header(rows) } else { dialog.set_sections(vec![PrintSection::new("General", rows)]) }
        };
        show(&mut dialog, rows());
        for (field, value) in sets.clone() {
            dialog.set_json_field(&ctx, field, value).unwrap_or_else(|refused| panic!("{field}, header {in_header}: {refused}"));
        }
        assert_eq!(dialog.requests_mut().take_named(), sets.clone().map(|(field, _)| field), "header {in_header}");
        let kept = sets.iter().map(|(field, _)| *field).chain(["pictures.folder", "pictures.useFolder"]);
        let listed = dialog.json_fields().expect("a listing");
        for key in kept.clone() {
            assert!(listed.get(key).is_some(), "{key} is listed, header {in_header}: {listed}");
        }

        show(&mut dialog, Vec::new());
        let listed = dialog.json_fields().expect("a listing");
        for key in kept {
            assert!(listed.get(key).is_none(), "{key} has no row, header {in_header}: {listed}");
        }
        assert_eq!(dialog.fields().text("tone"), Some("other"), "the app's answer keeps the value");
        assert!(dialog.set_json_field(&ctx, "file", serde_json::json!("cool.cube")).is_err());
    }
}

/// Of several rows that own a field, the one the user could set it in takes the value, whatever their order and whether
/// they stand in one list or two.
#[trial]
fn the_settings_mode_sets_the_row_that_takes_input() {
    let ctx = egui::Context::default();
    let count = || Param::new("file", "Count", ParamKind::int(Some(1), Some(9), 1));
    let look = || Param::custom("lut", "Look", |ui, _, _| ui.allocate_response(vec2(20.0, 20.0), egui::Sense::hover())).companions(["file"]);
    let never = || FieldValue::Bool(true);
    // The rows, a value that only the expected row takes and one that it refuses.
    let (number, name) = (serde_json::json!(3), serde_json::json!("warm.cube"));
    let cases = [
        ("read-only text", Param::read_only_text("file", "File", "Three"), look(), &name, None),
        ("a hidden row with the key", count().visible_when("off", never()), look(), &name, None),
        ("a disabled row with the key", count().enabled_when("off", never()), look(), &name, None),
        ("a hidden row before a shown one", count().visible_when("off", never()), count(), &number, Some(&name)),
        ("a hidden companion", look().visible_when("off", never()), count(), &number, Some(&name)),
        ("a companion", look(), count(), &number, Some(&name)),
    ];
    for (case, one, other, taken, refused) in cases {
        for swapped in [false, true] {
            for two_lists in [false, true] {
                let (first, second) = if swapped { (other.clone(), one.clone()) } else { (one.clone(), other.clone()) };
                let sections = if two_lists {
                    vec![PrintSection::new("A", vec![first]), PrintSection::new("B", vec![second])]
                } else {
                    vec![PrintSection::new("A", vec![first, second])]
                };
                let mut dialog = HostedPrint::new(State::default(), DialogFields::default(), sections).mode(PrintMode::Settings);
                let place = format!("{case}, swapped {swapped}, two lists {two_lists}");
                if let Some(refused) = refused {
                    assert!(dialog.set_json_field(&ctx, "file", refused.clone()).is_err(), "{place}: the other row's value");
                }
                dialog.set_json_field(&ctx, "file", taken.clone()).unwrap_or_else(|error| panic!("{place}: {error}"));
                assert_eq!(dialog.json_fields().expect("a listing").get("file"), Some(taken), "{place}");
            }
        }
    }
    let rows = vec![Param::read_only_text("file", "File", "Three"), count().visible_when("off", never())];
    let mut dialog = HostedPrint::new(State::default(), DialogFields::default(), vec![PrintSection::new("A", rows)]).mode(PrintMode::Settings);
    let refused = dialog.set_json_field(&ctx, "file", number).expect_err("no row takes input");
    assert!(refused.contains("hidden or disabled"), "the refusal names the hidden row's state: {refused}");
}

/// What a sheet asks to read out is said once while the sheet keeps it, and again only after a different text.
#[trial]
fn a_sheet_announces_a_change_once() {
    let text = Rc::new(Cell::new("The page does not fit the paper"));
    let said = Rc::clone(&text);
    let mut settings = Settings::default();
    let mut fields = DialogFields::default();
    let mut fixture = Fixture::new(move |ui| {
        let sheet = PrintSheet::pages(LETTER, Vec::new(), "Letter".into()).announce(said.get());
        let _ = PrintDialog::new(Bind::bound(&mut settings), &[], Bind::bound(&mut fields)).sheet(&sheet).show(ui);
    });
    fixture.room(Vec2::new(1400.0, 1000.0));
    let heard = |fixture: &Fixture, text: &str| {
        let output = craft_ui::runtime::frame::take_output(fixture.ctx());
        output.announcements.iter().filter(|said| said.trim_end_matches('\u{200b}') == text).count()
    };
    fixture.idle(6);
    assert_eq!(heard(&fixture, "The page does not fit the paper"), 1);
    fixture.idle(6);
    assert_eq!(heard(&fixture, "The page does not fit the paper"), 0, "the same text is not repeated");
    text.set("The page fits");
    fixture.idle(6);
    assert_eq!(heard(&fixture, "The page fits"), 1);
}

/// The preset row has a Define… button only when the host asks for one, and its press is an action of the dialog's, taken
/// once.
#[trial]
fn the_define_button_files_its_action() {
    let open = |define: bool| {
        let sections = vec![PrintSection::new("Marks", vec![Param::number("w", "W", 0.25, 0.25, 2)])];
        let dialog = HostedPrint::new(State::default(), DialogFields::default(), sections).layout(PrintLayout::Sections).define_presets(define);
        let (fixture, host) = hosted_dialog(dialog);
        on_print(&host, |print| print.set_presets(vec![PresetRow::item("proof".to_owned(), "Proof", 0)], None, Vec::new()));
        (fixture, host)
    };
    let (mut fixture, _host) = open(false);
    fixture.settle();
    assert!(fixture.by_label("New…").is_some() && fixture.by_label("Define…").is_none(), "the row alone by default");

    let (mut fixture, host) = open(true);
    fixture.settle();
    let define = fixture.by_label("Define…").expect("the Define… button");
    fixture.click(&define).settle();
    assert_eq!(on_print(&host, HostedPrint::take_action).flatten().as_deref(), Some("presetsDefine"));
    assert_eq!(on_print(&host, HostedPrint::take_action), Some(None), "the press is taken once");
}

/// A name the host's check calls taken makes a preset only when the host lists it as one a preset of the user's may take.
#[trial]
fn a_typed_name_may_take_an_overridable_built_in_name_only() {
    let built_in = || vec!["[Default]".to_owned(), "[Proof]".to_owned()];
    for (typed, made) in [("[proof]", false), ("[default]", true)] {
        let sections = vec![PrintSection::new("Marks", vec![Param::number("w", "W", 0.25, 0.25, 2)])];
        let dialog = HostedPrint::new(State::default(), DialogFields::default(), sections)
            .layout(PrintLayout::Sections)
            .check_name(move |name| built_in().iter().any(|taken| taken.eq_ignore_ascii_case(name)).then_some(PresetError::NameTaken))
            .overridable_presets(vec!["[Default]".to_owned()]);
        let (mut fixture, host) = hosted_dialog(dialog);
        on_print(&host, |print| print.set_presets(vec![PresetRow::item("[Default]".to_owned(), "[Default]", 0)], None, built_in()));
        fixture.settle();
        let new = fixture.by_label("New…").expect("the New… button");
        fixture.click(&new).settle();
        fixture.type_text(typed).key(Key::Enter, Modifiers::NONE).settle();
        let events = on_print(&host, HostedPrint::take_preset_events).unwrap_or_default();
        let created = events.iter().any(|event| matches!(event, NamedPresetEvent::Create { name, .. } if name == typed));
        assert_eq!(created, made, "{typed}: {events:?}");
    }
}

/// The settings alone: the sections with OK and Cancel, and no printer, presets, name or preview. OK is enabled without a
/// printer and answers the values as the user left them, as kept and not as a print; Cancel answers nothing.
#[trial]
fn the_settings_mode_answers_ok_with_the_values() {
    let open = || {
        let sections = vec![PrintSection::new("Marks", vec![Param::new("crop", "Crop marks", ParamKind::bool(false))])];
        let mut dialog =
            HostedPrint::new(State::default(), DialogFields::default(), sections).layout(PrintLayout::Sections).mode(PrintMode::Settings);
        // What the mode leaves out stays out when the app gave it all the same, the sheet of `hosted_dialog` included.
        dialog.set_presets(vec![PresetRow::item("proof".to_owned(), "Proof", 0)], None, Vec::new());
        hosted_dialog(dialog)
    };
    let (mut fixture, host) = open();
    for absent in ["Printer", "Print Preset", "Preset name", "Print preview image", "Print", "Done"] {
        assert!(fixture.by_label(absent).is_none(), "{absent} is not shown");
    }
    let crop = fixture.by_label("Crop marks").expect("the section's row");
    fixture.click(&crop).settle();
    let ok = fixture.by_label("OK").expect("the OK button");
    fixture.click(&ok).settle();
    let answer = host.borrow_mut().take::<HostedPrint>().and_then(DialogResult::ok).expect("OK answers");
    assert_eq!(answer.finish, PrintFinish::Done, "nothing prints");
    assert_eq!(answer.fields.bool("crop"), Some(true), "the answer has the values");

    let (mut fixture, host) = open();
    let cancel = fixture.by_label("Cancel").expect("the Cancel button");
    fixture.click(&cancel).settle();
    assert!(matches!(host.borrow_mut().take::<HostedPrint>(), Some(DialogResult::Cancel)), "Cancel answers nothing");
}

/// The host points at a refused row: its control takes the focus once, reads invalid and shows the reason until the host
/// withdraws it. A key no shown row has moves nothing.
#[trial]
fn the_host_focuses_and_marks_a_refused_row() {
    const WHY: &str = "The scale is out of range.";
    let rows = vec![Param::number("copies", "Copies", 1.0, 1.0, 0), Param::number("scale", "Scale", 100.0, 1.0, 0)];
    let other = PrintSection::new("Marks", vec![Param::number("weight", "Mark weight", 0.25, 0.25, 2)]);
    let sections = vec![PrintSection::new("General", rows), other];
    let (mut fixture, host) = hosted_dialog(HostedPrint::new(State::default(), DialogFields::default(), sections).layout(PrintLayout::Sections));
    let focused = |fixture: &Fixture| fixture.tree().name_of(fixture.tree().focused_key()).map(str::to_owned);

    on_print(&host, |print| {
        print.refuse_field("scale", Some(WHY.into()));
        print.focus_field("scale");
    });
    fixture.settle();
    assert_eq!(focused(&fixture).as_deref(), Some("Scale"), "the refused row has the focus");
    assert!(fixture.by_label(WHY).is_some(), "its reason shows");

    let copies = fixture.by_label("Copies").expect("the other row");
    fixture.click(&copies).settle();
    assert_eq!(focused(&fixture).as_deref(), Some("Copies"), "the focus is asked for once");
    for key in ["weight", "missing"] {
        on_print(&host, |print| print.focus_field(key));
        fixture.settle();
        assert_eq!(focused(&fixture).as_deref(), Some("Copies"), "{key} has no row here");
    }
    on_print(&host, |print| print.refuse_field("scale", None));
    fixture.settle();
    assert!(fixture.by_label(WHY).is_none(), "the refusal ends with the host's word");
}

/// A row asked for before the dialog opens is where it opens, in place of its first field; a key no shown row has leaves
/// the first field. A row asked for later than the opening still takes the focus.
#[trial]
fn a_row_asked_for_before_the_dialog_opens_wins_over_the_initial_focus() {
    let rows = || vec![Param::number("copies", "Copies", 1.0, 1.0, 0), Param::number("scale", "Scale", 100.0, 1.0, 0)];
    let focused = |fixture: &Fixture| fixture.tree().name_of(fixture.tree().focused_key()).map(str::to_owned);
    for (key, opens_on) in [("scale", "Scale"), ("copies", "Copies"), ("missing", "Copies")] {
        let sections = vec![PrintSection::new("General", rows())];
        let mut dialog = HostedPrint::new(State::default(), DialogFields::default(), sections).layout(PrintLayout::Sections);
        dialog.focus_field(key);
        let (mut fixture, host) = hosted_dialog(dialog);
        assert_eq!(focused(&fixture).as_deref(), Some(opens_on), "asked for {key}");
        // The request is spent, whether or not a row took it.
        let other = if opens_on == "Scale" { "Copies" } else { "Scale" };
        let row = fixture.by_label(other).expect("the other row");
        fixture.click(&row).settle();
        assert_eq!(focused(&fixture).as_deref(), Some(other), "after {key}");
        on_print(&host, |print| print.focus_field("copies"));
        fixture.settle();
        assert_eq!(focused(&fixture).as_deref(), Some("Copies"), "asked again after {key}");
    }
}

/// The row asked for before the dialog opens has the focus when every frame, the opening one included, runs two passes,
/// and a later frame does not take the focus back from the user.
#[trial]
fn a_row_asked_for_keeps_the_focus_when_the_opening_frame_runs_twice() {
    let sections =
        vec![PrintSection::new("General", vec![Param::number("copies", "Copies", 1.0, 1.0, 0), Param::number("scale", "Scale", 100.0, 1.0, 0)])];
    let mut dialog = HostedPrint::new(State::default(), DialogFields::default(), sections).layout(PrintLayout::Sections);
    dialog.focus_field("scale");
    let host = Rc::new(RefCell::new(DialogHost::new()));
    host.borrow_mut().open(dialog);
    let mut fixture = Fixture::new(move |ui| {
        host.borrow_mut().run(ui);
        if ui.ctx().current_pass_index() == 0 {
            ui.ctx().request_discard("the frame runs twice");
        }
    });
    fixture.room(Vec2::new(1400.0, 1000.0));
    fixture.idle(6);
    assert_eq!(fixture.passes(), 2, "premise: the frames run twice");
    let focused = |fixture: &Fixture| fixture.tree().name_of(fixture.tree().focused_key()).map(str::to_owned);
    assert_eq!(focused(&fixture).as_deref(), Some("Scale"));
    let copies = fixture.by_label("Copies").expect("the first row");
    fixture.click(&copies).idle(4);
    assert_eq!(focused(&fixture).as_deref(), Some("Copies"));
}

/// The dialog opens on its first field, or on the printer list when the host asks for it.
#[trial]
fn the_dialog_opens_on_the_printer_list_when_asked() {
    let opened_on = |printer: bool| {
        let sections = vec![PrintSection::new("General", vec![Param::number("copies", "Copies", 1.0, 1.0, 0)])];
        let mut state = State::default();
        state.settings.destination = Destination::Printer("Office".into());
        state.printers = vec![Printer::new("Office")];
        let dialog = HostedPrint::new(state, DialogFields::default(), sections).layout(PrintLayout::Sections).opens_on_printer(printer);
        let (fixture, _host) = hosted_dialog(dialog);
        fixture.tree().name_of(fixture.tree().focused_key()).map(str::to_owned)
    };
    assert_eq!(opened_on(false).as_deref(), Some("Copies"));
    assert_eq!(opened_on(true).as_deref(), Some("Printer"));
}

/// A settings-only dialog with one text row, run through a `DialogHost`; `held` holds its OK.
fn settings_only(held: bool) -> (Fixture, Rc<RefCell<DialogHost>>) {
    let sections = vec![PrintSection::new("General", vec![Param::new("note", "Note", ParamKind::text(""))])];
    let dialog = HostedPrint::new(State::default(), DialogFields::default(), sections).layout(PrintLayout::Sections).mode(PrintMode::Settings);
    hosted_dialog(if held { dialog.held_ok() } else { dialog })
}

/// Whether the OK button is disabled.
fn ok_disabled(fixture: &Fixture) -> bool {
    let ok = fixture.by_label("OK").expect("the OK button");
    fixture.tree().is_disabled_key(ok.node)
}

/// Enter in a row is OK and answers the typed value as kept; while the app calls the settings invalid neither it, the
/// button nor automation answers; Escape cancels.
#[trial]
fn the_settings_mode_answers_enter_and_escape_and_refuses_invalid_settings() {
    let ctx = egui::Context::default();
    let note = |fixture: &mut Fixture| {
        let row = fixture.by_label("Note").expect("the row");
        fixture.click(&row).settle();
        fixture.type_text("draft").key(Key::Enter, Modifiers::NONE).settle();
    };
    let (mut fixture, host) = settings_only(false);
    on_print(&host, |print| print.set_settings_valid(false));
    fixture.settle();
    assert!(ok_disabled(&fixture), "OK is off on invalid settings");
    note(&mut fixture);
    assert!(host.borrow().is_open::<HostedPrint>(), "Enter answers nothing then");
    assert!(on_print(&host, |print| print.confirm(&ctx)).flatten().is_none(), "nor does automation");
    on_print(&host, |print| print.set_settings_valid(true));
    fixture.settle();
    assert!(!ok_disabled(&fixture), "valid again, OK is on");

    let (mut fixture, host) = settings_only(false);
    note(&mut fixture);
    let answer = host.borrow_mut().take::<HostedPrint>().and_then(DialogResult::ok).expect("Enter answers");
    assert_eq!((answer.finish, answer.fields.text("note")), (PrintFinish::Done, Some("draft")));

    let (mut fixture, host) = settings_only(false);
    // The focused row may take the first Escape for its typing.
    for _ in 0..2 {
        if host.borrow().is_open::<HostedPrint>() {
            fixture.key(Key::Escape, Modifiers::NONE).settle();
        }
    }
    assert!(matches!(host.borrow_mut().take::<HostedPrint>(), Some(DialogResult::Cancel)), "Escape cancels");
}

/// A held OK of the settings-only dialog files the answer as kept, waits, shows a refusal, and closes with the answer the
/// app accepts.
#[trial]
fn the_settings_mode_holds_its_ok_for_the_app() {
    let (mut fixture, host) = settings_only(true);
    let press = |fixture: &mut Fixture| {
        let ok = fixture.by_label("OK").expect("the OK button");
        fixture.click(&ok).settle();
    };
    press(&mut fixture);
    let filed = on_print(&host, HostedPrint::take_ok).flatten().expect("OK files the held answer");
    assert_eq!(filed.finish, PrintFinish::Done, "nothing prints");
    assert!(ok_disabled(&fixture), "OK waits for the app");
    on_print(&host, |print| print.answer_ok(Err(REFUSED.into())));
    fixture.settle();
    assert!(fixture.by_label(REFUSED).is_some(), "the refusal shows under the rows");
    press(&mut fixture);
    assert!(on_print(&host, HostedPrint::take_ok).flatten().is_some(), "OK files again");
    on_print(&host, |print| print.answer_ok(Ok(())));
    fixture.settle();
    let answer = host.borrow_mut().take::<HostedPrint>().and_then(DialogResult::ok).expect("the accepted OK closes the dialog");
    assert_eq!(answer.finish, PrintFinish::Done);
}

/// A printable area that misses the paper leaves all of it unprintable: the whole paper is hatched, and the Paper view has
/// no margin to measure and outlines no area on the paper.
#[trial]
fn a_printable_area_off_the_paper_leaves_none_on_it() {
    let beside = Rect::from_min_max(pos2(700.0, 100.0), pos2(900.0, 300.0));
    let show = |printable: Option<Rect>| {
        let mut settings = Settings::default();
        let mut fields = DialogFields::default();
        let mut fixture = Fixture::new(move |ui| {
            let sheet = PrintSheet::pages(LETTER, Vec::new(), "Letter".into()).hatch_unprintable(true);
            let sheet = if let Some(area) = printable { sheet.printable(area) } else { sheet };
            let dialog = PrintDialog::new(Bind::bound(&mut settings), &[], Bind::bound(&mut fields));
            let _ = dialog.sheet(&sheet).preview_view(Bind::given(PrintPreviewView::Paper)).show(ui);
        });
        fixture.room(Vec2::new(1400.0, 1000.0));
        fixture.settle();
        fixture
    };
    // The hatch aside, the view paints what it paints with no printable area at all.
    let unhatched = |fixture: &mut Fixture| {
        let (all, hatch) = (fixture.frame_shapes().len(), hatch(fixture).len());
        (all - hatch, hatch)
    };
    let (plain, none) = unhatched(&mut show(None));
    assert_eq!(none, 0, "nothing is hatched without a printable area");
    for area in [Rect::NOTHING, beside] {
        let mut fixture = show(Some(area));
        let (rest, hatched) = unhatched(&mut fixture);
        assert!(hatched > 0, "{area:?}: the paper is hatched");
        assert_eq!(rest, plain, "{area:?}: and no area is outlined on it");
        for margin in ["Left", "Right", "Top", "Bottom"] {
            let named = fixture.tree().keys().into_iter().any(|key| fixture.tree().name_of(key).is_some_and(|name| name.starts_with(margin)));
            assert!(!named, "{area:?}: no {margin} margin is read out");
        }
    }
}

/// A paper with a side that is zero, below zero, infinite or no number has no known size: the Paper view says so, and
/// nothing is said to miss it, whatever the areas are.
#[trial]
fn a_paper_of_unknown_size_is_said_to_be_unknown_and_judges_nothing() {
    const UNKNOWN: &str = "The paper size is not known";
    let shown = Rc::new(Cell::new((LETTER, PrintPreviewView::Standard)));
    let rig = Rc::clone(&shown);
    let mut settings = Settings::default();
    let mut fields = DialogFields::default();
    let mut fixture = Fixture::new(move |ui| {
        let (paper, view) = rig.get();
        let sheet = PrintSheet::pages(paper, Vec::new(), "Custom".into());
        let sheet = sheet.overflow(vec![Rect::from_min_max(pos2(-9.0, -9.0), pos2(9.0, 9.0)), Rect::EVERYTHING]);
        let dialog = PrintDialog::new(Bind::bound(&mut settings), &[], Bind::bound(&mut fields));
        let _ = dialog.sheet(&sheet).preview_view(Bind::given(view)).show(ui);
    });
    fixture.room(Vec2::new(1400.0, 1000.0));
    let mut papers = vec![(LETTER, true)];
    for side in [0.0, -612.0, f32::INFINITY, f32::NAN] {
        papers.extend([(vec2(side, 792.0), false), (vec2(612.0, side), false), (vec2(side, side), false)]);
    }
    for (paper, known) in papers {
        for view in [PrintPreviewView::Standard, PrintPreviewView::Text, PrintPreviewView::Paper] {
            shown.set((paper, view));
            fixture.settle();
            let drawing = fixture.by_label("Print preview image").expect("the preview");
            assert!(drawing.rect.is_finite() && drawing.rect.is_positive(), "{paper:?} in {view:?}: {:?}", drawing.rect);
            assert_eq!(fixture.by_label("Does not fit the paper").is_some(), known, "{paper:?} in {view:?}");
            assert_eq!(fixture.tree().description_of(drawing.node).is_some(), known, "{paper:?} in {view:?}");
            let said = fixture.by_label(UNKNOWN).is_some();
            assert_eq!(said, !known && view == PrintPreviewView::Paper, "{paper:?} in {view:?}");
        }
    }
}

/// Properties… on a hosted print dialog is filed in the pass that receives the press and taken once, in a frame that
/// runs twice too: a press taken again, or lost to the second pass, leaves the app opening the driver's options twice
/// or never.
#[trial]
fn a_properties_press_is_taken_once() {
    let twice = Rc::new(Cell::new(true));
    let (mut fixture, host) = held_print(&twice);
    on_print(&host, |dialog| dialog.set_driver(DriverControls::Properties));
    fixture.idle(4);
    assert_eq!(on_print(&host, HostedPrint::take_settings_clicked), Some(false), "nothing is pressed yet");
    let properties = fixture.by_label("Properties…").expect("the Properties… button");
    fixture.click(&properties);
    assert_eq!(fixture.passes(), 2, "the frame ran a second pass");
    fixture.idle(4);
    assert_eq!(on_print(&host, HostedPrint::take_settings_clicked), Some(true), "the press is filed for the app");
    assert_eq!(on_print(&host, HostedPrint::take_settings_clicked), Some(false), "the press is taken once");
    fixture.idle(4);
    assert_eq!(on_print(&host, HostedPrint::take_settings_clicked), Some(false), "later passes file no press");
}

/// The page box the hosted dialog drew at `scale` pixels per point, taken from the dialog.
fn paper_px_at(scale: f32) -> [u32; 2] {
    let twice = Rc::new(Cell::new(false));
    let (mut fixture, host) = held_print(&twice);
    fixture.scale(Scale::new(scale));
    fixture.idle(4);
    on_print(&host, HostedPrint::take_paper_px).flatten().expect("the page box is reported once drawn")
}

/// The preview reports the page box it drew, in physical pixels, so the app renders previews at that size. The preview's
/// width is fixed in points, so the same dialog at twice the scale has a box twice as large, within a pixel. A constant,
/// or a box in points, would not follow the scale.
#[trial]
fn the_paper_box_follows_the_scale() {
    let [one_w, one_h] = paper_px_at(1.0);
    let [two_w, two_h] = paper_px_at(2.0);
    assert!(one_w > 0 && one_h > 0, "a box at scale 1: {one_w}×{one_h}");
    assert!(two_w.abs_diff(one_w * 2) <= 1 && two_h.abs_diff(one_h * 2) <= 1, "{one_w}×{one_h} at 1.0, {two_w}×{two_h} at 2.0");
}

/// The page box is filed in the pass that draws it and taken once: `None` after, until the next pass that draws it.
#[trial]
fn the_paper_box_is_taken_once() {
    let twice = Rc::new(Cell::new(false));
    let (mut fixture, host) = held_print(&twice);
    let first = on_print(&host, HostedPrint::take_paper_px).flatten();
    assert!(first.is_some(), "the box is filed once the dialog is drawn");
    assert_eq!(on_print(&host, HostedPrint::take_paper_px), Some(None), "the box is taken once");
    fixture.idle(2);
    assert_eq!(on_print(&host, HostedPrint::take_paper_px).flatten(), first, "the next drawn pass files it again");
}

/// The page quads of a one-page sheet shown over `settings`.
fn page_tint(settings: Settings) -> Color32 {
    let made = Rc::new(Cell::new(None::<TextureId>));
    let seen = Rc::clone(&made);
    let mut settings = settings;
    let mut fields = DialogFields::default();
    let printers = vec![Printer::new("Office")];
    let mut fixture = Fixture::new(move |ui| {
        let texture = picture(ui).id;
        seen.set(Some(texture));
        let whole = Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0));
        let page = SheetPage::new([pos2(72.0, 72.0), pos2(300.0, 72.0), pos2(300.0, 400.0), pos2(72.0, 400.0)], "1").picture(texture, whole);
        let sheet = PrintSheet::pages(LETTER, vec![page], "Letter".into());
        let _ =
            PrintDialog::new(Bind::bound(&mut settings), &printers, Bind::bound(&mut fields)).sheet(&sheet).layout(PrintLayout::Document).show(ui);
    });
    fixture.room(Vec2::new(1400.0, 1000.0));
    fixture.settle();
    let texture = made.get().expect("the page picture was made");
    fixture
        .frame_shapes()
        .iter()
        .find_map(|shape| match shape {
            Shape::Mesh(mesh) if mesh.texture_id == texture => mesh.vertices.first().map(|vertex| vertex.color),
            _ => None,
        })
        .expect("the page is painted as a textured quad")
}

/// The preview of a job set to print in grayscale tints the page pictures grey, as production's does; a colour job
/// leaves the pictures' own colours.
#[trial]
fn the_preview_tints_the_pages_of_a_grayscale_job() {
    assert_eq!(page_tint(Settings::default()), Color32::WHITE, "a colour job shows the pictures as they are");
    let tint = page_tint(Settings { grayscale: true, ..Settings::default() });
    assert!(tint.r() == tint.g() && tint.g() == tint.b() && tint.r() < 250 && tint.r() > 150, "a grayscale job tints the pictures grey: {tint:?}");
}

/// A document print dialog over a Pages to Print section holding a radio of the same name.
fn document_dialog() -> Fixture {
    let mut settings = Settings::default();
    let mut fields = DialogFields::default();
    let printers = vec![Printer::new("Office")];
    let options = |names: [&'static str; 2]| names.into_iter().map(|name| (name.to_owned(), Label::from(name))).collect::<Vec<_>>();
    let sections = vec![PrintSection::new(
        "Pages to Print",
        vec![Param::new("which", "Pages to Print", ParamKind::radio(options(["All pages", "Current page"]), Some("All pages".into())))],
    )];
    let mut fixture = Fixture::new(move |ui| {
        let page = SheetPage::new([pos2(72.0, 72.0), pos2(300.0, 72.0), pos2(300.0, 400.0), pos2(72.0, 400.0)], "1");
        let sheet = PrintSheet::pages(LETTER, vec![page], "Letter".into());
        let _ = PrintDialog::new(Bind::bound(&mut settings), &printers, Bind::bound(&mut fields))
            .sheet(&sheet)
            .layout(PrintLayout::Document)
            .sections(&sections)
            .ready(true)
            .show(ui);
    });
    fixture.room(Vec2::new(1400.0, 900.0));
    fixture.settle();
    fixture
}

/// A document print dialog is compact, as production's: the printer rows head it with no "Printer Setup" heading and no
/// Refresh button, a section's radio group does not repeat the section's heading, and its options stand on one line.
#[trial]
fn a_document_print_dialog_has_compact_inline_rows() {
    let fixture = document_dialog();
    let texts = fixture.texts();
    let count = |text: &str| texts.iter().filter(|run| run.text == text).count();
    assert_eq!(count("Printer Setup"), 0, "the printer rows carry no heading");
    assert!(fixture.by_label("Refresh").is_none(), "the printers are found as the dialog opens: no Refresh");
    // The heading is an overline, in capitals (production's "PAGES TO PRINT"); the radio's caption is not repeated.
    assert_eq!(count("PAGES TO PRINT") + count("Pages to Print"), 1, "the heading is shown once, not again as the radio's caption");
    assert_eq!(count("PAGES TO PRINT"), 1, "the heading is an overline in capitals");
    let all = texts.iter().find(|run| run.text == "All pages").expect("the first option is painted");
    let current = texts.iter().find(|run| run.text == "Current page").expect("the second option is painted");
    assert!((all.rect.center().y - current.rect.center().y).abs() < 2.0, "the options stand on one line: {:?} {:?}", all.rect, current.rect);
}

/// The paper of the preview stands inset in its well, as production's does: the well shows round the sheet on every side.
#[trial]
fn the_paper_stands_inset_in_the_preview_well() {
    let mut settings = Settings::default();
    let mut fields = DialogFields::default();
    let printers = vec![Printer::new("Office")];
    let mut fixture = Fixture::new(move |ui| {
        let page = SheetPage::new([pos2(50.0, 100.0), pos2(250.0, 100.0), pos2(250.0, 400.0), pos2(50.0, 400.0)], "1");
        let sheet = PrintSheet::pages(LETTER, vec![page], "Letter".into());
        let _ =
            PrintDialog::new(Bind::bound(&mut settings), &printers, Bind::bound(&mut fields)).sheet(&sheet).layout(PrintLayout::Document).show(ui);
    });
    fixture.room(Vec2::new(1400.0, 1000.0));
    fixture.theme(craft_theme::Mode::Dark, craft_theme::Contrast::Standard).settle();
    let room = fixture.by_label("Print preview image").expect("the preview is in the access tree").rect;
    let shapes = fixture.frame_shapes();
    let paper = shapes
        .iter()
        .filter_map(|shape| match shape {
            Shape::Rect(rect) if rect.fill == Color32::WHITE && rect.rect.intersects(room) => Some(rect.rect),
            _ => None,
        })
        .max_by(|a, b| a.area().total_cmp(&b.area()))
        .expect("a white sheet is painted");
    assert!(paper.left() > room.left() + 2.0 && room.right() > paper.right() + 2.0, "the well shows beside the sheet: {room:?} {paper:?}");
    assert!(paper.top() > room.top() + 2.0 && room.bottom() > paper.bottom() + 2.0, "the well shows above and below the sheet: {room:?} {paper:?}");
}

/// In the sectioned dialog the two native actions share a single host event.
/// Properties must not also render a second button for the same action.
#[trial]
fn sectioned_print_offers_a_single_properties_action() {
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let mut state = State::default();
    state.settings.destination = Destination::Printer("Office".into());
    state.printers = vec![Printer::new("Office")];
    let dialog = HostedPrint::new(state, DialogFields::default(), Vec::new()).layout(PrintLayout::Sections).driver(DriverControls::Properties);
    host.borrow_mut().open(dialog);
    let shown = Rc::clone(&host);
    let mut fixture = Fixture::new(move |ui| shown.borrow_mut().run(ui));
    fixture.room(Vec2::new(1400.0, 1000.0));
    fixture.idle(4);
    let properties = fixture.by_label("Properties…").expect("the Properties… button");
    assert!(fixture.by_label("Setup…").is_none());
    fixture.click(&properties);
    fixture.idle(4);
    assert_eq!(on_print(&host, HostedPrint::take_setup), Some(true));
    assert_eq!(on_print(&host, HostedPrint::take_setup), Some(false));
}

/// The panes dialog: the preview fills the start half, a section marked for Printer Setup stands under the Printer row
/// with no heading of its own, Refresh and Properties… share a column at the end, the fixed sections come before the
/// folding ones, and a folding section that starts closed hides its rows until it is opened.
#[trial]
fn the_panes_layout_puts_the_host_rows_in_printer_setup_and_folds_the_lower_sections() {
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let mut state = State::default();
    state.settings.destination = Destination::Printer("Office".into());
    state.printers = vec![Printer::new("Office")];
    let mark = |key: &str| Param::new(key, key.to_owned(), ParamKind::bool(false));
    let sections = vec![
        PrintSection::new("Paper", vec![Param::new("paper", "Paper", ParamKind::text("Letter"))]).in_printer_setup(),
        PrintSection::new("Position", vec![mark("Center")]),
        PrintSection::new("Open section", vec![mark("Shown mark")]).folded(true),
        PrintSection::new("Closed section", vec![mark("Hidden mark")]).folded(false),
    ];
    let dialog = HostedPrint::new(state, DialogFields::default(), sections).layout(PrintLayout::Panes).driver(DriverControls::Properties);
    host.borrow_mut().open(dialog);
    let shown = Rc::clone(&host);
    let mut fixture = Fixture::new(move |ui| {
        let sheet = PrintSheet::new(LETTER, Rect::from_min_size(IMAGE_AT, IMAGE_SIZE), picture(ui), "Letter".into());
        on_print(&shown, |print| print.set_sheet(sheet));
        shown.borrow_mut().run(ui);
    });
    fixture.room(Vec2::new(1400.0, 1000.0));
    fixture.idle(4);
    let y = |label: &str| fixture.by_label(label).unwrap_or_else(|| panic!("{label} is shown")).rect.center().y;
    let x = |label: &str| fixture.by_label(label).unwrap_or_else(|| panic!("{label} is shown")).rect.center().x;
    assert!(y("Printer") < y("Paper") && y("Paper") < y("Copies"), "the host's rows stand between Printer and Copies");
    assert_eq!(fixture.texts().iter().filter(|run| run.text == "Paper").count(), 1, "the Paper section shows no heading of its own");
    assert!(x("Refresh") > x("Collate") && x("Properties…") > x("Collate"), "Refresh and Properties… stand at the end");
    assert!((x("Refresh") - x("Properties…")).abs() < 2.0, "Refresh and Properties… share a column");
    assert!(y("Center") < y("Shown mark"), "the fixed section comes before the folding ones");
    assert!(fixture.by_label("Hidden mark").is_none(), "a section that starts closed hides its rows");
    let preview = fixture.by_label("Print preview image").expect("the preview").rect;
    let dialog = fixture.by_role(craft_ui::contract::Role::DIALOG)[0].rect;
    assert!(preview.width() > dialog.width() / 3.0, "the preview fills its half of the dialog: {preview:?} in {dialog:?}");
    let closed = fixture.by_label("Closed section").expect("the closed section's header");
    fixture.click(&closed);
    fixture.idle(4);
    assert!(fixture.by_label("Hidden mark").is_some(), "opening the section shows its rows");
}

#[trial]
fn the_panes_folding_sections_scroll_under_a_printer_setup_that_stays() {
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let mut state = State::default();
    state.settings.destination = Destination::Printer("Office".into());
    state.printers = vec![Printer::new("Office")];
    let marks = (0..40).map(|at| Param::new(format!("mark{at}"), format!("Mark {at}"), ParamKind::bool(false))).collect();
    let sections = vec![PrintSection::new("Marks", marks).folded(true)];
    host.borrow_mut().open(HostedPrint::new(state, DialogFields::default(), sections).layout(PrintLayout::Panes));
    let shown = Rc::clone(&host);
    let mut fixture = Fixture::new(move |ui| {
        let sheet = PrintSheet::new(LETTER, Rect::from_min_size(IMAGE_AT, IMAGE_SIZE), picture(ui), "Letter".into());
        on_print(&shown, |print| print.set_sheet(sheet));
        shown.borrow_mut().run(ui);
    });
    fixture.room(Vec2::new(1400.0, 1000.0));
    fixture.idle(4);
    let at = |fixture: &Fixture, label: &str| fixture.by_label(label).unwrap_or_else(|| panic!("{label} is shown")).rect;
    let (printer, first) = (at(&fixture, "Printer"), at(&fixture, "Mark 0"));
    let first_mark = fixture.by_label("Mark 0").expect("the first mark");
    fixture.click(&first_mark);
    for _ in 0..30 {
        fixture.key(egui::Key::Tab, egui::Modifiers::NONE);
    }
    fixture.settle();
    let (printer_after, first_after) = (at(&fixture, "Printer"), at(&fixture, "Mark 0"));
    assert!(
        first_after.top() - printer_after.top() < first.top() - printer.top(),
        "moving the focus down scrolls the folding sections under Printer Setup"
    );
    assert!((printer_after.top() - printer.top()).abs() < 1.0, "Printer Setup stays where it was");
}

/// With the driver's page controls, a Landscape press in the panes layout reaches the app.
#[trial]
fn a_landscape_press_in_the_panes_layout_reaches_the_app() {
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let mut state = State::default();
    state.settings.destination = Destination::Printer("Office".into());
    state.printers = vec![Printer::new("Office")];
    let mut dialog = HostedPrint::new(state, DialogFields::default(), Vec::new()).layout(PrintLayout::Panes).driver(DriverControls::Page);
    dialog.set_page(Some(LETTER));
    host.borrow_mut().open(dialog);
    let shown = Rc::clone(&host);
    let mut fixture = Fixture::new(move |ui| {
        let sheet = PrintSheet::new(LETTER, Rect::from_min_size(IMAGE_AT, IMAGE_SIZE), picture(ui), "Letter".into());
        on_print(&shown, |print| print.set_sheet(sheet));
        shown.borrow_mut().run(ui);
    });
    fixture.room(Vec2::new(1400.0, 1000.0));
    fixture.idle(4);
    let landscape = fixture.by_label("Landscape").expect("the Landscape button");
    assert!(!fixture.tree().is_disabled_key(landscape.node), "a portrait page can turn to landscape");
    fixture.click(&landscape);
    fixture.idle(2);
    assert_eq!(on_print(&host, HostedPrint::take_turned), Some(Some(true)), "the press reaches the app");
}
