//! The print dialog: the image box drag, the held Print and a sheet of pages.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::mpsc::channel;

use craft_behavior::EditEvent;
use craft_print::ui::{
    Destination, DriverControls, HostedPrint, PrintDialog, PrintFinish, PrintLayout, PrintSection, PrintSheet, Printer, Settings, SheetPage, State,
};
use craft_ui::contract::Bind;
use craft_ui::dialog::{DialogHost, DialogResult, HeldOk, StackDialog as _, dialog_id};
use craft_ui::patterns::form_dialogs::{DialogFields, FieldValue, PanePager, Param, ParamKind};
use craft_ui::patterns::presets::{NamedPresetEvent, PresetRow};
use craft_ui::primitives::TextureCache;
use craft_ui::runtime::env::{Label, Scale};
use craft_ui::runtime::overlay::{self, CloseReason};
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

/// A refused list leaves the settings and the rows, and records nothing for the app: no chosen printer, no preset to
/// apply, no edited row and no Done.
#[trial]
fn a_refused_list_leaves_the_print_settings_and_records_nothing() {
    let ctx = egui::Context::default();
    let mut state = State::default();
    state.printers.push(Printer::new("Office"));
    let rows = PrintSection::new("Pages", Param::parse_list(r#"{"range":1..9=1}"#));
    let mut dialog = HostedPrint::new(state, DialogFields::default(), vec![rows]);
    dialog.set_presets(vec![PresetRow::item("proof".to_owned(), "Proof", 0)], None, Vec::new());
    let before = dialog.json_fields();
    let list = [
        ("printer", serde_json::json!("Office")),
        ("copies", serde_json::json!(3)),
        ("range", serde_json::json!(4)),
        ("preset", serde_json::json!("proof")),
        ("choice", serde_json::json!("done")),
        ("noSuchField", serde_json::json!(1)),
    ]
    .map(|(field, value)| (field.to_owned(), value));
    let refused = dialog.set_json_fields(&ctx, &list);
    assert!(refused.as_ref().is_err_and(|message| message.contains("noSuchField")), "the unknown field refuses the list: {refused:?}");
    assert_eq!(dialog.json_fields(), before);
    assert_eq!(dialog.take_printer_chosen(), None, "no printer is chosen");
    assert_eq!(dialog.take_preset_events(), Vec::new(), "no preset is to be applied");
    assert_eq!(dialog.requests_mut().take_edited(), Vec::<String>::new(), "no row is edited");
    assert_ne!(dialog.confirm(&ctx).map(|answer| answer.finish), Some(PrintFinish::Done), "OK does not answer Done");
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

// Current-control descriptions: synthetic labels and sentences, independent of any printer driver.
// An original long host-supplied German label exercises localization growth and wrapping.
const HOVER_SCALE: &str = "Passe die Druckgröße an, ohne die Bilddaten zu verändern, und verwende dabei die Maßeinheiten, die im Druckdialog für dieses Dokument ausgewählt sind.";
const HOVER_OFFSET: &str = "Move the image away from the paper edge.";
const HOVER_MARK: &str = "Add a registration target to the printed page.";

fn description_rig(descriptions: bool) -> Fixture {
    let mut settings = Settings::default();
    let mut fields = DialogFields::default();
    let printers = vec![Printer::new("Office")];
    let color = PrintSection::new(
        "Color Management",
        vec![
            Param::new("showExtra", "Show extra", ParamKind::bool(true)),
            Param::new("extra", "Extra setting", ParamKind::text("unchanged"))
                .tooltip("Explain the currently visible extra setting.")
                .visible_when("showExtra", true),
            Param::new("scale", "Scale", ParamKind::number(Some(0.0), Some(200.0), 100.0, 1.0, 0)).tooltip(HOVER_SCALE),
            Param::new("offset", "Offset", ParamKind::number(Some(0.0), Some(100.0), 0.0, 1.0, 0)).tooltip(HOVER_OFFSET).beside().disabled(),
        ],
    )
    .folded(true);
    let color = if descriptions { color.description() } else { color };
    let sections = vec![
        color,
        PrintSection::new("Printing Marks", vec![Param::new("mark", "Registration target", ParamKind::bool(false)).tooltip(HOVER_MARK)]).folded(true),
    ];
    let mut fixture = Fixture::new(move |ui| {
        let sheet = PrintSheet::new(LETTER, Rect::from_min_size(IMAGE_AT, IMAGE_SIZE), picture(ui), "Letter".into());
        let _ = PrintDialog::new(Bind::bound(&mut settings), &printers, Bind::bound(&mut fields))
            .sections(&sections)
            .layout(PrintLayout::Panes)
            .sheet(&sheet)
            .driver(DriverControls::Properties)
            .show(ui);
    });
    fixture.room(vec2(1600.0, 1400.0));
    fixture.settle();
    fixture
}

fn description_paints(fixture: &Fixture, text: &str) -> bool {
    fixture.texts().iter().any(|run| run.text == text)
}

#[trial]
fn print_hover_description_is_opt_in_and_tracks_later_rows_then_clears() {
    let ordinary = description_rig(false);
    assert!(ordinary.by_label("Description").is_none());
    let mut fixture = description_rig(true);
    let description = fixture.by_label("Description").expect("description subsection");
    let scale = fixture.by_label("Scale").expect("scale field");
    assert!(description.rect.top() > scale.rect.bottom(), "description follows color controls");
    // Keep this a hover-only trial: the dialog opens with Copies focused, which now supplies
    // its own keyboard help after the pointer leaves. Focus an unrelated control without help.
    let unrelated = fixture.by_label("Show extra").expect("unrelated focus target");
    fixture.access(craft_ui::testing::focus::AccessActionKind::Focus, &unrelated).settle();
    assert_eq!(fixture.tree().focused_key(), unrelated.node);
    for (label, sentence) in
        [("Copies", "Set how many copies of the document to print."), ("Scale", HOVER_SCALE), ("Registration target", HOVER_MARK)]
    {
        let target = fixture.by_label(label).expect("the source control");
        fixture.frame(vec![pointer::moved(target.center())]);
        assert!(description_paints(&fixture, sentence), "current help for {label}");
        if label == "Scale" {
            let paragraph = fixture.texts().iter().find(|run| run.text == sentence).expect("the whole localized paragraph");
            assert!(paragraph.rect.height() > target.rect.height(), "long help wraps onto several lines");
            assert!(paragraph.clip.contains_rect(paragraph.rect), "wrapped help fits the reserved area");
        }
        assert!(fixture.tree().description_of(target.node).is_some_and(|text| text.contains(sentence)), "accessible help for {label}");
        fixture.frame(vec![pointer::moved(pos2(2.0, 2.0))]);
        assert!(!description_paints(&fixture, sentence), "pointer leave clears {label}");
    }
}

#[trial]
fn print_hover_description_keeps_disabled_help_and_drops_collapsed_targets() {
    let mut fixture = description_rig(true);
    let offset = fixture.by_label("Offset").expect("disabled field");
    fixture.frame(vec![pointer::moved(offset.center())]);
    assert!(description_paints(&fixture, HOVER_OFFSET), "disabled rows keep an explanation");
    let target = fixture.by_label("Registration target").expect("later mark");
    fixture.frame(vec![pointer::moved(target.center())]);
    assert!(description_paints(&fixture, HOVER_MARK));
    let tree = fixture.tree();
    let disclosure = fixture
        .by_role(craft_ui::contract::Role::BUTTON)
        .into_iter()
        .find(|node| tree.name_of(node.node) == Some("Printing Marks"))
        .expect("the real disclosure");
    assert_eq!(tree.expanded_of(disclosure.node), Some(true));
    let heading = fixture
        .by_role(craft_ui::contract::Role::HEADING)
        .into_iter()
        .find(|node| tree.name_of(node.node) == Some("Printing Marks"))
        .expect("the disclosure's heading");
    fixture.click(&heading).settle();
    assert_eq!(fixture.tree().expanded_of(disclosure.node), Some(false), "heading click really collapses the section");
    // Closing keeps the body visible through its normal animation; settle alone advances only four frames.
    fixture.advance(1.0).settle();
    assert!(fixture.by_label("Registration target").is_none());
    fixture.frame(vec![pointer::moved(target.center())]);
    assert!(!description_paints(&fixture, HOVER_MARK), "collapsed source leaves no stale help");
    assert!(!description_paints(&fixture, HOVER_OFFSET), "neither does the old disabled source");
}

#[trial]
fn print_hover_description_does_not_retain_a_hidden_source() {
    let mut fixture = description_rig(true);
    let extra = fixture.by_label("Extra setting").expect("visible conditional row");
    fixture.frame(vec![pointer::moved(extra.center())]);
    assert!(description_paints(&fixture, "Explain the currently visible extra setting."));
    let show = fixture.by_label("Show extra").expect("visibility control");
    fixture.click(&show).settle();
    assert!(fixture.by_label("Extra setting").is_none());
    fixture.frame(vec![pointer::moved(extra.center())]);
    assert!(!description_paints(&fixture, "Explain the currently visible extra setting."));
}

fn description_layout_rig(layout: PrintLayout, sections: Vec<PrintSection>) -> Fixture {
    let mut settings = Settings { destination: Destination::Printer("Office".into()), ..Settings::default() };
    let mut fields = DialogFields::default();
    let printers = vec![Printer::new("Office")];
    let mut fixture = Fixture::new(move |ui| {
        let sheet = PrintSheet::new(LETTER, Rect::from_min_size(IMAGE_AT, IMAGE_SIZE), picture(ui), "Letter".into());
        let _ = PrintDialog::new(Bind::bound(&mut settings), &printers, Bind::bound(&mut fields))
            .sections(&sections)
            .layout(layout)
            .sheet(&sheet)
            .driver(DriverControls::Properties)
            .show(ui);
    });
    fixture.room(vec2(1600.0, 1400.0)).settle();
    fixture
}

#[trial]
fn print_hover_description_can_stand_only_in_printer_setup() {
    let section =
        PrintSection::new("Placement", vec![Param::number("scale", "Scale", 100.0, 1.0, 0).tooltip(HOVER_SCALE)]).in_printer_setup().description();
    let mut fixture = description_layout_rig(PrintLayout::Panes, vec![section]);
    assert!(fixture.by_label("Description").is_some(), "an in-setup-only section still has its Description area");
    let scale = fixture
        .by_role(craft_ui::contract::Role::SPIN_BUTTON)
        .into_iter()
        .find(|target| fixture.tree().name_of(target.node) == Some("Scale"))
        .unwrap();
    fixture.frame(vec![pointer::moved(scale.center())]);
    assert!(description_paints(&fixture, HOVER_SCALE));
    fixture.frame(vec![pointer::moved(egui::Pos2::ZERO)]);
    assert!(!description_paints(&fixture, HOVER_SCALE));
}

#[trial]
fn print_hover_description_reports_the_sections_printer_controls() {
    let section = PrintSection::new("Placement", vec![Param::number("scale", "Scale", 100.0, 1.0, 0)]).description();
    let mut fixture = description_layout_rig(PrintLayout::Sections, vec![section]);
    for (label, help) in [
        ("Printer", "Choose the printer that receives this job."),
        ("Refresh", "Look for available printers again."),
        ("Properties…", "Open the selected printer's own settings."),
    ] {
        let role = if label == "Printer" { craft_ui::contract::Role::COMBO_BOX } else { craft_ui::contract::Role::BUTTON };
        let target = fixture
            .by_role(role)
            .into_iter()
            .find(|target| fixture.tree().name_of(target.node) == Some(label))
            .expect("the Sections printer control");
        fixture.frame(vec![pointer::moved(target.center())]);
        assert!(description_paints(&fixture, help), "Sections reports {label}");
        fixture.frame(vec![pointer::moved(egui::Pos2::ZERO)]);
        assert!(!description_paints(&fixture, help), "leaving {label} clears its help");
    }
}

#[trial]
fn print_hover_description_prefers_a_nested_number_then_the_next_independent_row() {
    let parent = "Choose the sizing method for this sheet.";
    let child = "Set the custom sizing amount.";
    let later = "Include a separate page marker.";
    let section = PrintSection::new(
        "Placement",
        vec![
            Param::new("method", "Sizing method", ParamKind::radio(vec![("custom".into(), "Custom sizing".into())], Some("custom".into())))
                .tooltip(parent),
            Param::number("amount", "Custom amount", 10.0, 1.0, 0).under_option("custom").tooltip(child),
            Param::new("marker", "Separate marker", ParamKind::bool(false)).tooltip(later),
        ],
    )
    .description();
    let mut fixture = description_layout_rig(PrintLayout::Panes, vec![section]);
    let amount = fixture
        .by_role(craft_ui::contract::Role::SPIN_BUTTON)
        .into_iter()
        .find(|target| fixture.tree().name_of(target.node) == Some("Custom amount"))
        .unwrap();
    fixture.frame(vec![pointer::moved(amount.center())]);
    assert!(description_paints(&fixture, child), "the nested number owns its current help");
    assert!(!description_paints(&fixture, parent), "the enclosing radio row cannot replace the descendant");
    let marker = fixture.by_label("Separate marker").unwrap();
    fixture.frame(vec![pointer::moved(marker.center())]);
    assert!(description_paints(&fixture, later), "a later independent hover still replaces the earlier report");
    assert!(!description_paints(&fixture, child));
    fixture.frame(vec![pointer::moved(egui::Pos2::ZERO)]);
    assert!(!description_paints(&fixture, later));
}

#[trial]
fn print_hover_description_reports_plain_and_described_document_radio_options() {
    let help = "Choose how this sheet fits the document.";
    let section = PrintSection::new(
        "Placement",
        vec![
            Param::new(
                "fit",
                "Fit method",
                ParamKind::radio(vec![("plain".into(), "Natural size".into()), ("detail".into(), "Fit page".into())], Some("plain".into())),
            )
            .option_description("detail", "Keep the image inside the paper edges.")
            .tooltip(help),
        ],
    )
    .description();
    let mut fixture = description_layout_rig(PrintLayout::Document, vec![section]);
    for label in ["Natural size", "Fit page"] {
        let option = fixture
            .by_role(craft_ui::contract::Role::RADIO_BUTTON)
            .into_iter()
            .find(|target| fixture.tree().name_of(target.node) == Some(label))
            .unwrap();
        let focus_before = fixture.focused_stop();
        fixture.frame(vec![pointer::moved(option.center())]);
        assert_eq!(fixture.focused_stop(), focus_before, "hover changes no focus");
        assert!(description_paints(&fixture, help), "the inline {label} option reports its row's help");
        fixture.frame(vec![pointer::moved(egui::Pos2::ZERO)]);
        assert!(!description_paints(&fixture, help));
    }
    // After both original hover-only/leave cases, independently identify each actual option owner.
    for label in ["Natural size", "Fit page"] {
        let option = fixture
            .by_role(craft_ui::contract::Role::RADIO_BUTTON)
            .into_iter()
            .find(|target| fixture.tree().name_of(target.node) == Some(label))
            .unwrap();
        fixture.access(craft_ui::testing::focus::AccessActionKind::Focus, &option).settle();
        let (owner, _) = fixture.focused_stop().expect("the real radio option takes focus");
        assert_eq!(craft_ui::runtime::egui::access::NodeKey::of(owner), option.node, "the owner belongs to the option, not its caption");
        fixture.frame(vec![pointer::moved(option.center())]);
        assert!(craft_ui::runtime::pointer::hovers(fixture.ctx(), owner), "the current pointer really targets the {label} option");
        fixture.frame(vec![pointer::moved(egui::Pos2::ZERO)]);
    }
}

#[trial]
fn print_hover_description_keeps_range_help_over_the_actual_field_and_track_then_clears() {
    let range_help = "Adjust the image scale without changing the source pixels.";
    let plain_help = "Include a separate page marker.";
    let section = PrintSection::new(
        "Placement",
        vec![
            Param::new("scale", "Image scale", ParamKind::range(0.0, 200.0, 100.0, craft_ui::value_drag::SliderScale::Linear)).tooltip(range_help),
            Param::new("marker", "Separate marker", ParamKind::bool(false)).tooltip(plain_help),
        ],
    )
    .description();
    let mut fixture = description_layout_rig(PrintLayout::Panes, vec![section]);
    for role in [craft_ui::contract::Role::SPIN_BUTTON, craft_ui::contract::Role::SLIDER] {
        let target = fixture
            .by_role(role)
            .into_iter()
            .find(|target| fixture.tree().name_of(target.node) == Some("Image scale"))
            .expect("the actual range child");
        let before = fixture.tree().value_of(target.node).map(str::to_owned);
        fixture.frame(vec![pointer::moved(target.center())]);
        fixture.idle(3);
        assert!(description_paints(&fixture, range_help), "hover help remains over the actual {role:?} child");
        assert_eq!(fixture.tree().value_of(target.node), before.as_deref(), "hover does not edit the range");
        fixture.frame(vec![pointer::moved(egui::Pos2::ZERO)]);
        assert!(!description_paints(&fixture, range_help), "leaving the child clears its help");
    }
    let marker = fixture.by_label("Separate marker").unwrap();
    fixture.frame(vec![pointer::moved(marker.center())]);
    assert!(description_paints(&fixture, plain_help), "plain rows keep their current help matching");
    assert!(!description_paints(&fixture, range_help));
}

#[trial]
fn print_hover_descriptions_in_printer_setup_fold_independently() {
    use craft_ui::contract::Role;
    let sections = vec![
        PrintSection::new("Unrelated", vec![Param::new("mark", "Unrelated mark", ParamKind::bool(false))]),
        PrintSection::new("Placement", vec![Param::number("scale", "Scale", 100.0, 1.0, 0).tooltip(HOVER_SCALE)]).in_printer_setup().description(),
        PrintSection::new("Marks", vec![Param::new("target", "Target", ParamKind::bool(false)).tooltip(HOVER_MARK)]).in_printer_setup().description(),
    ];
    let mut fixture = description_layout_rig(PrintLayout::Panes, sections);
    let disclosures =
        fixture.by_role(Role::BUTTON).into_iter().filter(|target| fixture.tree().name_of(target.node) == Some("Description")).collect::<Vec<_>>();
    assert_eq!(disclosures.len(), 2, "separate descriptions expose separate disclosure controls");
    assert_ne!(disclosures[0].node, disclosures[1].node);
    let headings =
        fixture.by_role(Role::HEADING).into_iter().filter(|target| fixture.tree().name_of(target.node) == Some("Description")).collect::<Vec<_>>();
    assert_eq!(headings.len(), 2);
    fixture.click(&headings[0]).settle();
    assert_eq!(fixture.tree().expanded_of(disclosures[0].node), Some(false));
    assert_eq!(fixture.tree().expanded_of(disclosures[1].node), Some(true), "closing the first leaves the second expanded");
    fixture.advance(1.0).settle();
    let second =
        fixture.by_role(Role::HEADING).into_iter().filter(|target| fixture.tree().name_of(target.node) == Some("Description")).nth(1).unwrap();
    fixture.click(&second).settle();
    assert_eq!(fixture.tree().expanded_of(disclosures[0].node), Some(false));
    assert_eq!(fixture.tree().expanded_of(disclosures[1].node), Some(false));
    let first = fixture.by_role(Role::HEADING).into_iter().find(|target| fixture.tree().name_of(target.node) == Some("Description")).unwrap();
    fixture.click(&first).settle();
    assert_eq!(fixture.tree().expanded_of(disclosures[0].node), Some(true));
    assert_eq!(fixture.tree().expanded_of(disclosures[1].node), Some(false), "reopening the first leaves the second collapsed");
}

#[trial]
fn print_hover_description_tracks_unit_and_path_children_then_clears() {
    use craft_ui::contract::Role;
    use craft_ui::patterns::form_dialogs::NumberUnit;
    use craft_ui::runtime::{env::UnitKind, requests::PathKind};
    let unit_help = "Choose the physical scale and its unit.";
    let path_help = "Choose the folder used for this output.";
    let section = PrintSection::new(
        "Placement",
        vec![
            Param::number_with_units(
                "scale",
                "Physical scale",
                72.0,
                1.0,
                2,
                vec![
                    NumberUnit::new("in", UnitKind::Inches, "Inches", 72.0),
                    NumberUnit::new("cm", UnitKind::Centimetres, "Centimeters", 72.0 / 2.54),
                ],
            )
            .tooltip(unit_help),
            Param::new("folder", "Output folder", ParamKind::text("unchanged")).browse(PathKind::Folder).tooltip(path_help),
            Param::new("mark", "Separate marker", ParamKind::bool(false)).tooltip(HOVER_MARK),
        ],
    )
    .description();
    let mut fixture = description_layout_rig(PrintLayout::Panes, vec![section]);
    for (role, label, help) in [
        (Role::SPIN_BUTTON, "Physical scale", unit_help),
        (Role::COMBO_BOX, "Unit", unit_help),
        (Role::TEXT_INPUT, "Output folder", path_help),
        (Role::BUTTON, "Browse…", path_help),
    ] {
        let target =
            fixture.by_role(role).into_iter().find(|target| fixture.tree().name_of(target.node) == Some(label)).expect("the actual composite child");
        let before = fixture.tree().value_of(target.node).map(str::to_owned);
        let expected_help = if role == Role::COMBO_BOX { format!("{help}. Inches") } else { help.to_owned() };
        assert_eq!(fixture.tree().description_of(target.node), Some(expected_help.as_str()), "{label}: the actual accessible child exposes its help");
        fixture.frame(vec![pointer::moved(target.center())]).idle(3);
        assert!(description_paints(&fixture, help), "{label}: current help survives over the winning child");
        assert_eq!(fixture.tree().value_of(target.node), before.as_deref(), "hover edits no value");
        fixture.frame(vec![pointer::moved(Pos2::ZERO)]);
        assert!(!description_paints(&fixture, help), "{label}: leaving clears help");
    }
    let marker = fixture.by_label("Separate marker").unwrap();
    fixture.frame(vec![pointer::moved(marker.center())]);
    assert!(description_paints(&fixture, HOVER_MARK), "unrelated leaf rows retain their current help");
    assert!(!description_paints(&fixture, unit_help) && !description_paints(&fixture, path_help));
}

#[trial]
fn print_hover_description_prefers_a_disabled_radio_reason_to_parent_help() {
    use craft_ui::contract::Role;
    let parent = "Choose the sheet placement method.";
    let reason = "The selected printer cannot use this placement.";
    for parent_help in [false, true] {
        let option = Param::new(
            "method",
            "Placement method",
            ParamKind::radio(
                vec![("normal".into(), "Normal placement".into()), ("locked".into(), "Unavailable placement".into())],
                Some("normal".into()),
            ),
        )
        .disabled_option("locked", reason);
        let option = if parent_help { option.tooltip(parent) } else { option };
        let section = PrintSection::new("Placement", vec![option]).description();
        let mut fixture = description_layout_rig(PrintLayout::Panes, vec![section]);
        let locked = fixture
            .by_role(Role::RADIO_BUTTON)
            .into_iter()
            .find(|target| fixture.tree().name_of(target.node) == Some("Unavailable placement"))
            .unwrap();
        assert!(fixture.tree().is_disabled_key(locked.node));
        fixture.frame(vec![pointer::moved(locked.center())]).idle(3);
        assert!(description_paints(&fixture, reason), "the disabled child's own explanation wins, with or without parent help");
        assert!(!description_paints(&fixture, parent));
        let normal =
            fixture.by_role(Role::RADIO_BUTTON).into_iter().find(|target| fixture.tree().name_of(target.node) == Some("Normal placement")).unwrap();
        fixture.frame(vec![pointer::moved(normal.center())]).idle(3);
        assert!(!description_paints(&fixture, reason), "enabled siblings never retain the disabled reason");
        assert_eq!(description_paints(&fixture, parent), parent_help, "enabled options keep their parent fallback");
        fixture.frame(vec![pointer::moved(Pos2::ZERO)]);
        assert!(!description_paints(&fixture, reason) && !description_paints(&fixture, parent));
    }
}

#[trial]
fn print_hover_help_child_descriptions_respect_opt_in_and_disabled_reasons() {
    use craft_ui::contract::{Role, TooltipSpec};
    use craft_ui::patterns::form_dialogs::NumberUnit;
    use craft_ui::runtime::{env::UnitKind, requests::PathKind};
    let normal = "Set this row's physical amount.";
    let disabled = "This row cannot be changed for the selected printer.";
    for reporting in [false, true] {
        for enabled in [false, true] {
            let unit =
                Param::number_with_units("scale", "Physical amount", 72.0, 1.0, 2, vec![NumberUnit::new("in", UnitKind::Inches, "Inches", 72.0)])
                    .tooltip(TooltipSpec::new(normal).disabled_text(disabled));
            let path = Param::new("folder", "Output folder", ParamKind::text("unchanged"))
                .browse(PathKind::Folder)
                .browse_enabled(false)
                .tooltip(TooltipSpec::new(normal).disabled_text(disabled));
            let params = if enabled { vec![unit, path] } else { vec![unit.disabled(), path.disabled()] };
            let section = PrintSection::new("Placement", params);
            let section = if reporting { section.description() } else { section };
            let mut fixture = description_layout_rig(PrintLayout::Panes, vec![section]);
            assert_eq!(fixture.by_label("Description").is_some(), reporting, "only opting-in Print hosts show the Description area");
            if !reporting {
                fixture.frame(vec![pointer::moved(Pos2::ZERO)]).settle();
                assert!(!description_paints(&fixture, normal) && !description_paints(&fixture, disabled), "no Print Description text is painted");
            }
            // The shared Field contract now gives a control with no tooltip of its own
            // the field's normal tooltip as its intrinsic accessible hint. Only the
            // reporting host replaces it with the disabled row reason.
            let expected = if reporting && !enabled { disabled } else { normal };
            for (role, label) in [(Role::SPIN_BUTTON, "Physical amount"), (Role::COMBO_BOX, "Unit"), (Role::TEXT_INPUT, "Output folder")] {
                let target = fixture
                    .by_role(role)
                    .into_iter()
                    .find(|target| fixture.tree().name_of(target.node) == Some(label))
                    .expect("the actual accessible leaf");
                assert_eq!(fixture.tree().is_disabled_key(target.node), !enabled, "the child retains its enabled state");
                let description = fixture.tree().description_of(target.node);
                let expected = if role == Role::COMBO_BOX {
                    // Without reporting the Select describes its chosen value, not its enclosing Field.
                    if reporting { format!("{expected}. Inches") } else { "Inches".to_owned() }
                } else {
                    expected.to_owned()
                };
                assert_eq!(
                    description,
                    Some(expected.as_str()),
                    "{label}: the intrinsic Field hint is preserved without reporting, and the reporting host exposes its enabled/disabled row help"
                );
            }
            let browse = fixture.by_role(Role::BUTTON).into_iter().find(|target| fixture.tree().name_of(target.node) == Some("Browse…")).unwrap();
            assert!(fixture.tree().is_disabled_key(browse.node));
            assert_eq!(
                fixture.tree().description_of(browse.node),
                reporting.then_some("No file picker is available here."),
                "the reporting host exposes the child's own reason while default hosts retain their baseline"
            );
        }
    }
}
#[trial]
fn print_description_falls_back_to_keyboard_focused_printer_controls() {
    let mut fixture = description_rig(true);
    fixture.frame(vec![pointer::moved(pos2(2.0, 2.0))]);
    let mut seen = [false; 3];
    for _ in 0..30 {
        fixture.key(Key::Tab, Modifiers::NONE).settle();
        let tree = fixture.tree();
        let help = match tree.name_of(tree.focused_key()) {
            Some("Copies") => Some((0, "Set how many copies of the document to print.")),
            Some("Collate") => Some((1, "Keep the pages of each copy together.")),
            Some("Two-sided") => Some((2, "Choose whether and how the sheet is printed on both sides.")),
            _ => None,
        };
        if let Some((at, text)) = help {
            assert!(description_paints(&fixture, text), "the focused printer control supplies help without a hovered control");
            seen[at] = true;
        }
        if seen.into_iter().all(|seen| seen) {
            break;
        }
    }
    assert_eq!(seen, [true; 3], "Tab reaches Copies, Collate and Two-sided");
    let collate = fixture.by_label("Collate").expect("Collate control");
    fixture.access(craft_ui::testing::focus::AccessActionKind::Focus, &collate).settle();
    assert_eq!(fixture.tree().focused_key(), collate.node);
    let copies = fixture.by_label("Copies").expect("Copies input");
    fixture.frame(vec![pointer::moved(copies.center())]);
    assert!(description_paints(&fixture, "Set how many copies of the document to print."), "hover takes precedence over keyboard focus");
    fixture.frame(vec![pointer::moved(pos2(2.0, 2.0))]).settle();
    assert!(description_paints(&fixture, "Keep the pages of each copy together."), "leaving hover resumes help for the actual focused control");
}

#[trial]
fn print_description_reports_a_sections_header_row() {
    let hint = "Explain the custom Print header control.";
    let header = [Param::number("headerRange", "Header control", 5.0, 1.0, 0).tooltip(hint)];
    let sections = [PrintSection::new("Layout", vec![Param::new("example", "Example", ParamKind::bool(false))]).description()];
    let mut settings = Settings::default();
    let mut fields = DialogFields::default();
    let printers = [Printer::new("Office")];
    let mut fixture = Fixture::new(move |ui| {
        let _ = PrintDialog::new(Bind::bound(&mut settings), &printers, Bind::bound(&mut fields))
            .layout(PrintLayout::Sections)
            .header(&header)
            .sections(&sections)
            .show(ui);
    });
    fixture.room(vec2(1600.0, 1400.0)).settle();
    let control = fixture.by_label("Header control").expect("the real header row");
    fixture.frame(vec![pointer::moved(control.center())]);
    assert!(description_paints(&fixture, hint), "header hover contributes to the description");
    fixture.frame(vec![pointer::moved(pos2(2.0, 2.0))]);
    assert!(!description_paints(&fixture, hint), "moving away clears the header's help");
}
