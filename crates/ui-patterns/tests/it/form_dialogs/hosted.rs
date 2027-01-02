//! The hosted form dialogs on a `DialogHost`: each opens there, its Cancel reaches the app, and it opens again after
//! closing; OK answers with the dialog's own result type.

use craft_behavior::PixelSize;
use craft_ui::contract::{Bind, Role, SaveKey};
use craft_ui::dialog::{Alert, DialogHost, DialogId, DialogResult, HeldOk, HostedAlert, StackDialog};
use craft_ui::patterns::form_dialogs::{
    AboutInfo, AboutLink, CanvasSize, CanvasSizeValues, Credits, DialogFields, ExportOptions, ExportOptionsKind, FormatOptions, GuideGroup,
    GuideLayoutDialog, GuideLayoutPreset, GuideLayoutValues, GuideLength, GuideRect, GuideUnits, HostedAbout, HostedCanvasSize, HostedExportAs,
    HostedFormatOptions, HostedGuideLayoutDialog, HostedImageSize, HostedNewDocument, HostedNewGuideDialog, HostedParamDialog, ImageSize,
    ImageSizeValues, JpegOptions, NewDocumentDialog, NewGuideDialog, NewGuideValues, Param, ParamDialog, ParamKind, TiffOptions,
};
use craft_ui::runtime::env::UnitKind;
use craft_ui::runtime::focus::Initial;
use craft_ui::runtime::measure;
use craft_ui::testing::focus::AccessActionKind;
use craft_ui::testing::{Fixture, trial};
use egui::{Key, Modifiers, Vec2};
use serde_json::{Value, json};
use std::cell::RefCell;
use std::fmt::Debug;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::{Arc, Mutex};

const PICTURE: PixelSize = PixelSize::new(1600, 900);

/// The final live values remain available exactly once, even when cancellation carries no result fields.
#[trial]
fn a_close_observer_keeps_the_last_fields_and_preview_when_the_dialog_closes() {
    for close in ["cancel", "escape", "external cancel", "ok", "external ok"] {
        let host = Rc::new(RefCell::new(DialogHost::new()));
        let shown = host.clone();
        let mut fixture = Fixture::new(move |ui| shown.borrow_mut().run(ui));
        let observed = Arc::new(Mutex::new(Vec::new()));
        let written = observed.clone();
        let id = host.borrow_mut().open(
            HostedParamDialog::new(fixture.ctx(), "observed", DialogFields::new(), |fields| {
                ParamDialog::new("observed", "Observed", vec![Param::new("wide", "Wide", ParamKind::bool(false))])
                    .values(Bind::bound(fields))
                    .previews(true)
            })
            .on_close_values(move |_, fields, preview| written.lock().unwrap().push((fields.bool("wide"), preview))),
        );
        fixture.settle();
        let ctx = fixture.ctx().clone();
        host.borrow_mut().set_json_field(&ctx, id, "wide", json!(true)).unwrap();
        host.borrow_mut().set_json_field(&ctx, id, "preview", json!(false)).unwrap();
        assert!(observed.lock().unwrap().is_empty(), "editing alone does not close");
        match close {
            "cancel" | "ok" => {
                let button = fixture.by_label(if close == "cancel" { "Cancel" } else { "OK" }).unwrap();
                fixture.click(&button).settle();
            }
            "escape" => {
                fixture.key(Key::Escape, Modifiers::NONE).settle();
            }
            "external cancel" => assert!(host.borrow_mut().cancel_by_id(&ctx, id)),
            _ => assert!(host.borrow_mut().confirm_by_id(&ctx, id)),
        }
        assert_eq!(*observed.lock().unwrap(), [(Some(true), false)], "{close}: final live values");
        assert!(host.borrow().get_by_id::<HostedParamDialog>(id).is_none());
        assert!(!host.borrow_mut().cancel_by_id(&ctx, id));
        assert_eq!(observed.lock().unwrap().len(), 1, "a removed dialog cannot notify twice");
    }
}

/// A held or refused acceptance is still an open dialog, not a close observation.
#[trial]
fn a_held_or_refused_ok_waits_until_the_dialog_really_closes() {
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let shown = host.clone();
    let mut fixture = Fixture::new(move |ui| shown.borrow_mut().run(ui));
    let observed = Arc::new(Mutex::new(Vec::new()));
    let written = observed.clone();
    let id = host.borrow_mut().open(
        HostedParamDialog::new(fixture.ctx(), "held observer", DialogFields::new(), |fields| {
            ParamDialog::new("held observer", "Held observer", vec![Param::new("wide", "Wide", ParamKind::bool(false))]).values(Bind::bound(fields))
        })
        .held_ok()
        .on_close_values(move |_, fields, _| written.lock().unwrap().push(fields.bool("wide"))),
    );
    fixture.settle();
    let ctx = fixture.ctx().clone();
    host.borrow_mut().set_json_field(&ctx, id, "wide", json!(true)).unwrap();
    assert!(!host.borrow_mut().confirm_by_id(&ctx, id));
    assert!(host.borrow_mut().get_mut_by_id::<HostedParamDialog>(id).unwrap().take_ok().is_some());
    assert!(observed.lock().unwrap().is_empty());
    host.borrow_mut().get_mut_by_id::<HostedParamDialog>(id).unwrap().answer_ok(Err("Not yet".into()));
    fixture.settle();
    assert!(observed.lock().unwrap().is_empty());
    assert!(host.borrow_mut().cancel_by_id(&ctx, id));
    assert_eq!(*observed.lock().unwrap(), [Some(true)]);
}

/// Successful held acceptance withdraws the pending answer and leaves the form ready for another insertion.
#[trial]
fn an_accept_that_stays_open_keeps_its_values_and_takes_the_next_ok() {
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let shown = host.clone();
    let mut fixture = Fixture::new(move |ui| {
        shown.borrow_mut().run(ui);
        if ui.ctx().current_pass_index() == 0 {
            ui.ctx().request_discard("held acceptance applies each pass's input once");
        }
    });
    let id = host.borrow_mut().open(
        HostedParamDialog::new(fixture.ctx(), "insert", DialogFields::new(), |fields| {
            ParamDialog::new("insert", "Insert", vec![Param::new("wide", "Wide", ParamKind::bool(false))]).values(Bind::bound(fields))
        })
        .accept_stays_open(),
    );
    fixture.settle();
    let wide = fixture.by_label("Wide").expect("the value row");
    fixture.click(&wide).settle();
    fixture.key(Key::Enter, Modifiers::NONE).settle();
    let first = host.borrow_mut().get_mut_by_id::<HostedParamDialog>(id).expect("open").take_ok().expect("first OK filed");
    host.borrow_mut().get_mut_by_id::<HostedParamDialog>(id).expect("open").answer_ok(Ok(()));
    fixture.settle();
    assert!(host.borrow().is_open::<HostedParamDialog>());
    assert_eq!(host.borrow().get_by_id::<HostedParamDialog>(id).expect("open").fields(), &first.fields);
    let ok = fixture.by_label("OK").expect("OK stays available");
    assert!(!fixture.tree().is_disabled_key(ok.node));
    fixture.key(Key::Enter, Modifiers::NONE).settle();
    let second = host.borrow_mut().get_mut_by_id::<HostedParamDialog>(id).expect("open").take_ok().expect("second OK filed");
    assert_eq!(second.fields, first.fields);
    let reason = craft_ui::runtime::env::Label::from("Choose another symbol");
    host.borrow_mut().get_mut_by_id::<HostedParamDialog>(id).expect("open").answer_ok(Err(reason.clone()));
    fixture.settle();
    assert_eq!(host.borrow().held_state(id), Some(HeldOk::Refused(reason.clone())));
    assert!(fixture.by_label(reason.as_str()).is_some(), "refusals still appear under the rows");
    let cancel = fixture.by_label("Cancel").expect("Cancel");
    fixture.click(&cancel).settle();
    assert!(matches!(host.borrow_mut().take_by_id::<HostedParamDialog>(id), Some(DialogResult::Cancel)));
    assert!(host.borrow().is_empty());
}

fn about() -> HostedAbout {
    let info = AboutInfo::new("PhotoCraft", "An image editor.", "1.0").links([AboutLink::new("Website", "https://example.org")]);
    HostedAbout::new(info, Credits::new(Vec::new(), Vec::new(), 0))
}

#[allow(clippy::redundant_closure, reason = "the builder must be generic over the bind's lifetime, which the bare path is not")]
fn canvas_size() -> HostedCanvasSize {
    HostedCanvasSize::new(CanvasSizeValues::new(PICTURE), |values| CanvasSize::new(values))
}

#[allow(clippy::redundant_closure, reason = "the builder must be generic over the bind's lifetime, which the bare path is not")]
fn image_size_of(values: ImageSizeValues) -> HostedImageSize {
    HostedImageSize::new(values, |values| ImageSize::new(values))
}

#[trial]
fn an_ordinary_image_size_focuses_width() {
    let host = Rc::new(RefCell::new(DialogHost::new()));
    host.borrow_mut().open(image_size());
    let mut fixture = fixture(&host);
    fixture.settle();
    let tree = fixture.tree();
    assert_eq!(tree.name_of(tree.focused_key()), Some("Width"));
}

/// Image Size keeps which side was explicitly accepted while exposing whether that edit was constrained.
#[trial]
fn hosted_image_size_reports_constrained_single_side_edits() {
    let ctx = egui::Context::default();
    let mut host = DialogHost::new();
    let id = host.open(image_size());
    assert!(host.confirm_by_id(&ctx, id));
    let answer = host.take::<HostedImageSize>().and_then(DialogResult::ok).expect("the untouched hosted dialog answers");
    assert_eq!(answer.accepted_typed, None, "seeded dimensions do not imply an explicit axis edit");

    for (axis, field, value) in [("width", true, 800.0), ("height", false, 450.0)] {
        let ctx = egui::Context::default();
        let mut host = DialogHost::new();
        let id = host.open(image_size());
        assert_eq!(host.set_json_field(&ctx, id, axis, json!(value)), Ok(()));
        assert!(host.confirm_by_id(&ctx, id));
        let answer = host.take::<HostedImageSize>().and_then(DialogResult::ok).expect("the hosted dialog answers");
        let edit = answer.accepted_typed.expect("the changed dimension is the accepted typed side");
        assert_eq!(edit.width, field);
        assert!(edit.constrained, "the default linked edit is recorded as constrained");
        assert!(answer.linked, "Image Size is still linked at acceptance");
    }

    // Typing while unlocked and relinking afterwards cannot turn two explicit dimensions into a constrained edit.
    let ctx = egui::Context::default();
    let mut host = DialogHost::new();
    let id = host.open(image_size());
    assert_eq!(host.set_json_field(&ctx, id, "constrain", json!(false)), Ok(()));
    assert_eq!(host.set_json_field(&ctx, id, "width", json!(800.0)), Ok(()));
    assert_eq!(host.set_json_field(&ctx, id, "constrain", json!(true)), Ok(()));
    assert!(host.confirm_by_id(&ctx, id));
    let answer = host.take::<HostedImageSize>().and_then(DialogResult::ok).expect("the hosted dialog answers");
    assert!(answer.linked, "the link is on at acceptance");
    assert_eq!(answer.typed, None, "the current link differs from the link at the edit");
    assert_eq!(answer.accepted_typed.map(|edit| edit.constrained), Some(false), "the original unlocked edit stays explicit");

    // An explicit value for each side must preserve both dimensions for recording.
    let ctx = egui::Context::default();
    let mut host = DialogHost::new();
    let id = host.open(image_size());
    assert_eq!(host.set_json_field(&ctx, id, "width", json!(800.0)), Ok(()));
    assert_eq!(host.set_json_field(&ctx, id, "height", json!(500.0)), Ok(()));
    assert!(host.confirm_by_id(&ctx, id));
    let answer = host.take::<HostedImageSize>().and_then(DialogResult::ok).expect("the hosted dialog answers");
    assert_eq!(answer.accepted_typed.map(|edit| edit.constrained), Some(false), "both explicit axes are not a single-axis intent");

    // Seeded values alone carry no edit. A real typed pixel edit still stands after a resolution change, while a
    // unit change that makes it stop describing the shown value removes the recorded intent.
    let ctx = egui::Context::default();
    let mut host = DialogHost::new();
    let id = host.open(image_size());
    assert_eq!(host.set_json_field(&ctx, id, "resolution", json!(144.0)), Ok(()));
    assert_eq!(host.set_json_field(&ctx, id, "width", json!(800.0)), Ok(()));
    assert_eq!(host.set_json_field(&ctx, id, "resolution", json!(288.0)), Ok(()));
    assert!(host.confirm_by_id(&ctx, id));
    let answer = host.take::<HostedImageSize>().and_then(DialogResult::ok).expect("the hosted dialog answers");
    assert_eq!(answer.accepted_typed.map(|edit| edit.constrained), Some(true), "pixels keep their accepted axis across resolution changes");

    let ctx = egui::Context::default();
    let mut host = DialogHost::new();
    let id = host.open(image_size());
    assert_eq!(host.set_json_field(&ctx, id, "width", json!(800.0)), Ok(()));
    assert_eq!(host.set_json_field(&ctx, id, "unit", json!(UnitKind::Inches)), Ok(()));
    assert!(host.confirm_by_id(&ctx, id));
    let answer = host.take::<HostedImageSize>().and_then(DialogResult::ok).expect("the hosted dialog answers");
    assert_eq!(answer.accepted_typed, None, "a different displayed unit no longer represents the accepted input");
}

#[trial]
fn a_hosted_image_size_can_leave_focus_unset_until_tab() {
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let id =
        host.borrow_mut().open(HostedImageSize::new(ImageSizeValues::new(PICTURE), |values| ImageSize::new(values).initial_focus(Initial::Keep)));
    let mut fixture = fixture(&host);
    fixture.settle();
    assert!(fixture.focused_stop().is_none());
    fixture.key(Key::Tab, Modifiers::NONE);
    fixture.idle(1);
    let tree = fixture.tree();
    assert_eq!(tree.name_of(tree.focused_key()), Some("Width"), "the first Tab enters the dimensions");
    assert!(host.borrow_mut().confirm_by_id(fixture.ctx(), id));
    assert!(!host.borrow().is_open::<HostedImageSize>());
}

#[trial]
fn a_held_image_size_focuses_width_and_a_keep_request_does_not_change_the_hold() {
    for initial in [Initial::FirstField, Initial::Keep] {
        let host = Rc::new(RefCell::new(DialogHost::new()));
        let mut dialog = HostedImageSize::new(ImageSizeValues::new(PICTURE), move |values| ImageSize::new(values).initial_focus(initial));
        dialog.hold_ok();
        let id = host.borrow_mut().open(dialog);
        let mut fixture = fixture(&host);
        fixture.settle();
        let tree = fixture.tree();
        match initial {
            Initial::Keep => assert!(fixture.focused_stop().is_none()),
            _ => assert_eq!(tree.name_of(tree.focused_key()), Some("Width")),
        }
        host.borrow_mut().confirm_by_id(fixture.ctx(), id);
        assert!(host.borrow().is_open::<HostedImageSize>(), "a held OK keeps the dialog open for the host's answer");
    }
}

fn image_size() -> HostedImageSize {
    image_size_of(ImageSizeValues::new(PICTURE))
}

/// The document of the guide dialogs: 3000 × 2000 px at 300 ppi, measured in pixels.
fn guide_units() -> GuideUnits {
    GuideUnits::new(UnitKind::Pixels, 3000.0, 2000.0, 300.0)
}

fn guide_layout() -> HostedGuideLayoutDialog {
    HostedGuideLayoutDialog::new(GuideLayoutValues::default(), |values| {
        GuideLayoutDialog::new(guide_units(), GuideRect::new(0.0, 0.0, 3000.0, 2000.0), values)
    })
}

fn new_guide() -> HostedNewGuideDialog {
    HostedNewGuideDialog::new(NewGuideValues::default(), |values| NewGuideDialog::new(guide_units(), values))
}

/// Drives `dialog` as automation does, before any pass: the host lists its fields with `field` among them, an unknown
/// field is refused and changes nothing, `field` takes `value` and is listed with it, and OK answers. Returns the
/// answer.
fn automate<D: StackDialog>(dialog: D, field: &str, value: Value) -> Option<D::Result> {
    let ctx = egui::Context::default();
    let mut host = DialogHost::new();
    let id = host.open(dialog);
    let listed = |host: &DialogHost| host.open_dialogs().into_iter().find(|open| open.id == id).and_then(|open| open.fields);
    let before = listed(&host).unwrap_or(Value::Null);
    assert!(before.get(field).is_some(), "{field} is listed in {before}");
    assert!(host.set_json_field(&ctx, id, "noSuchField", json!(1)).is_err(), "an unknown field is refused");
    assert_eq!(listed(&host).unwrap_or(Value::Null), before, "a refused field changes nothing");
    assert_eq!(host.set_json_field(&ctx, id, field, value.clone()), Ok(()), "{field} takes {value}");
    assert_eq!(listed(&host).and_then(|fields| fields.get(field).cloned()), Some(value), "{field} is listed with the set value");
    assert!(host.confirm::<D>(&ctx), "OK is enabled");
    assert!(host.is_empty(), "OK closes the dialog");
    host.take::<D>().and_then(DialogResult::ok)
}

/// A fixture that runs `host` every pass, in a room large enough for every form.
fn fixture(host: &Rc<RefCell<DialogHost>>) -> Fixture {
    let shown = Rc::clone(host);
    let mut fixture = Fixture::new(move |ui| shown.borrow_mut().run(ui));
    fixture.room(Vec2::new(1400.0, 1000.0));
    fixture
}

/// A fixture that runs `host` in a measuring run, then in the real run, every pass, as a host inside a measured body
/// runs: the measuring run comes first, before the real run takes the pass's input.
pub(crate) fn measured_fixture(host: &Rc<RefCell<DialogHost>>) -> Fixture {
    let shown = Rc::clone(host);
    let mut fixture = Fixture::new(move |ui| {
        let ctx = ui.ctx().clone();
        let builder = egui::UiBuilder::new().sizing_pass().invisible();
        measure::run(&ctx, || ui.scope_builder(builder, |ui| shown.borrow_mut().run(ui)));
        shown.borrow_mut().run(ui);
    });
    fixture.room(Vec2::new(1400.0, 1000.0));
    fixture
}

/// Opens `make()` on a host, then Escape; twice, so a dialog that closed once opens again. `cancel` is what the app
/// takes after Escape.
fn opens_and_cancels<D: StackDialog>(make: fn(&egui::Context) -> D, title: &str, cancel: DialogResult<D::Result>)
where
    D::Result: Clone + Debug + PartialEq,
{
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let mut fixture = fixture(&host);
    for round in ["first", "second"] {
        let made = make(fixture.ctx());
        host.borrow_mut().open(made);
        fixture.idle(10);
        assert!(fixture.by_label(title).is_some(), "{title} shows on the host ({round} open)");
        fixture.key(Key::Escape, Modifiers::NONE).idle(4);
        assert!(host.borrow().is_empty(), "Escape closes {title} ({round} open)");
        assert_eq!(host.borrow_mut().take::<D>(), Some(cancel.clone()), "{title}'s Escape reaches the app ({round} open)");
    }
}

#[trial]
fn each_hosted_form_opens_on_the_host_and_escape_reaches_the_app() {
    opens_and_cancels(|_| canvas_size(), "Canvas Size", DialogResult::Cancel);
    opens_and_cancels(|ctx| HostedFormatOptions::new(ctx, ExportOptionsKind::Jpeg), "JPEG Options", DialogResult::Cancel);
    opens_and_cancels(|_| HostedExportAs::new("Poster", PICTURE, ExportOptions::default()), "Export As", DialogResult::Cancel);
    // Escape closes About like OK: a notice has no Cancel.
    opens_and_cancels(|_| about(), "About PhotoCraft", DialogResult::Ok(()));
}

/// A modeless About (L-194, as production's plain window) leaves the app behind it in the access view, where an agent
/// still finds its controls; the default About is modal and hides them.
#[trial]
fn a_modeless_about_leaves_the_app_behind_it_in_the_access_view() {
    use craft_ui::buttons::Button;
    use craft_ui::contract::Show as _;
    for modeless in [false, true] {
        let host = Rc::new(RefCell::new(DialogHost::new()));
        let shown = Rc::clone(&host);
        let mut fixture = Fixture::new(move |ui| {
            Button::new("Behind").show(ui);
            shown.borrow_mut().run(ui);
        });
        fixture.room(Vec2::new(1400.0, 1000.0));
        host.borrow_mut().open(if modeless { about().modeless() } else { about() });
        fixture.idle(10);
        assert!(fixture.by_label("About PhotoCraft").is_some(), "the About shows (modeless {modeless})");
        assert_eq!(fixture.by_label("Behind").is_some(), modeless, "the app behind is in the access view only under a modeless About");
    }
}

#[trial]
fn hosted_forms_answer_ok_with_their_values() {
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let mut fixture = fixture(&host);

    host.borrow_mut().open(canvas_size());
    fixture.idle(10).key(Key::Enter, Modifiers::NONE).idle(4);
    let size = host.borrow_mut().take::<HostedCanvasSize>().and_then(DialogResult::ok).map(|result| result.size);
    assert_eq!(size, Some(PICTURE), "Enter answers Canvas Size with its size");

    let jpeg = HostedFormatOptions::new(fixture.ctx(), ExportOptionsKind::Jpeg).initial(FormatOptions::Jpeg(JpegOptions::new(10)));
    host.borrow_mut().open(jpeg);
    fixture.idle(10).key(Key::Enter, Modifiers::NONE).idle(4);
    let quality = match host.borrow_mut().take::<HostedFormatOptions>() {
        Some(DialogResult::Ok(FormatOptions::Jpeg(options))) => Some(options.quality),
        _ => None,
    };
    assert_eq!(quality, Some(10), "OK answers with the JPEG options it opened with");

    host.borrow_mut().open(about());
    fixture.idle(10);
    let website = fixture.by_label("Website").expect("About shows its link");
    fixture.click(&website).idle(4);
    let link = host.borrow_mut().get_mut::<HostedAbout>().and_then(HostedAbout::take_link);
    assert_eq!(link.as_deref(), Some("https://example.org"), "the link waits for the app");
    assert!(fixture.opened().is_empty(), "the dialog opens nothing itself");

    // PatternFillDialog and CreateShapeDialog live in craft-draw, which depends on this crate; their automation is
    // driven in craft-draw's tests/it (shape_drag.rs, pattern_fill.rs).
    let image = automate(image_size(), "width", json!(800.0));
    assert_eq!(
        image.as_ref().map(|result| result.size),
        Some(PixelSize::new(800, 450)),
        "Image Size answers the set width, the height following the lock"
    );
    // PhotoCraft #11722: it also says which side was typed, and that the lock linked the other to it.
    let typed = image.as_ref().and_then(|result| result.typed).map(|typed| (typed.width, typed.value, typed.unit));
    assert_eq!(typed, Some((true, 800.0, UnitKind::Pixels)), "the typed width");
    assert_eq!(image.map(|result| result.linked), Some(true), "Constrain Proportions linked the sides");
    let canvas = automate(canvas_size(), "width", json!(2000.0)).map(|result| result.size);
    assert_eq!(canvas, Some(PixelSize::new(2000, 900)), "Canvas Size answers the set width; its sides are not linked");
    let layout = automate(guide_layout(), "centerColumns", json!(true)).map(|result| (result.options.center_columns, result.guides.is_empty()));
    assert_eq!(layout, Some((true, false)), "Guide Layout answers its options and the guides they make");
    let length = json!({ "value": 0.0, "unit": UnitKind::Pixels });
    let mut layout = guide_layout();
    let mut count = |field: &str, number: Value| {
        let group = json!({ "enabled": true, "number": number, "size": null, "gutter": length });
        layout.set_json_field(&egui::Context::default(), field, group).ok()?;
        layout.json_fields().map(|fields| fields[field]["number"].clone())
    };
    for field in ["columns", "rows"] {
        assert_eq!(count(field, json!(3.0)), Some(json!(3)), "{field}: a count written with a zero fraction is taken");
        for refused in [json!(3.5), json!(0.0), json!(1001.0), json!(-1)] {
            assert_eq!(count(field, refused.clone()), None, "{field}: {refused} is refused");
        }
    }
    let guide = automate(new_guide(), "position", json!(250.0)).map(|guide| guide.position);
    assert_eq!(guide, Some(250.0), "New Guide answers the guide at the set position");
}

// The JPEG quality row lists the quality the dialog opened with from the moment it opens, a set made before the first
// pass stays, and the quality automation sets, kept in the form automation gives it, is the one OK answers.
#[trial]
fn the_jpeg_quality_lists_its_opening_value_and_ok_answers_a_set_one() {
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let mut fixture = fixture(&host);
    let ctx = fixture.ctx().clone();
    let id = host.borrow_mut().open(HostedFormatOptions::new(&ctx, ExportOptionsKind::Jpeg).initial(FormatOptions::Jpeg(JpegOptions::new(10))));
    let quality = |host: &Rc<RefCell<DialogHost>>| {
        host.borrow().open_dialogs().into_iter().find(|open| open.id == id).and_then(|open| open.fields).and_then(|fields| fields["quality"].as_u64())
    };
    assert_eq!(quality(&host), Some(10), "the row lists the start quality before the first pass");
    assert_eq!(host.borrow_mut().set_json_field(&ctx, id, "quality", json!(3)), Ok(()));
    fixture.idle(2);
    assert_eq!(quality(&host), Some(3), "the set made before the first pass stays");
    assert!(host.borrow_mut().confirm::<HostedFormatOptions>(&ctx), "OK is enabled");
    let answered = match host.borrow_mut().take::<HostedFormatOptions>() {
        Some(DialogResult::Ok(FormatOptions::Jpeg(options))) => Some(options.quality),
        _ => None,
    };
    assert_eq!(answered, Some(3), "OK answers the set quality");
}

// New Document opened with an image on the clipboard lists the clipboard's size and the default name from the moment
// it opens, and a size automation sets before the first pass is the one the dialog shows and Create answers.
#[trial]
fn new_document_lists_its_clipboard_size_at_once_and_keeps_a_set_made_before_the_first_pass() {
    use craft_ui::contract::Bind;
    use craft_ui::patterns::form_dialogs::{DocumentOptions, NewDocumentResult};

    let host = Rc::new(RefCell::new(DialogHost::new()));
    let mut fixture = fixture(&host);
    let ctx = fixture.ctx().clone();
    let clipboard = PixelSize::new(640, 480);
    let dialog =
        HostedNewDocument::new(&ctx, DocumentOptions::default(), move |options| NewDocumentDialog::new(Bind::bound(options)).clipboard(clipboard));
    let id = host.borrow_mut().open(dialog);
    let fields = |host: &Rc<RefCell<DialogHost>>| host.borrow().open_dialogs().into_iter().find(|open| open.id == id).and_then(|open| open.fields);
    let opened = fields(&host).expect("the dialog lists its settings");
    assert_eq!(
        (opened["size"]["width"].as_u64(), opened["size"]["height"].as_u64()),
        (Some(640), Some(480)),
        "the clipboard's size, before the first pass"
    );
    assert!(opened["name"].as_str().is_some_and(|name| !name.is_empty()), "the default name, before the first pass");
    assert_eq!(host.borrow_mut().set_json_field(&ctx, id, "size", json!({"width": 800, "height": 600})), Ok(()));
    fixture.idle(10);
    let shown = fields(&host).expect("the dialog lists its settings");
    assert_eq!((shown["size"]["width"].as_u64(), shown["size"]["height"].as_u64()), (Some(800), Some(600)), "the first pass keeps the set size");
    assert!(host.borrow_mut().confirm::<HostedNewDocument>(&ctx), "Create is enabled");
    let created = host.borrow_mut().take::<HostedNewDocument>().and_then(DialogResult::ok).map(|result: NewDocumentResult| result.options.size);
    assert_eq!(created, Some(PixelSize::new(800, 600)), "Create answers the set size");
}

// New Guide's OK refuses while the Position field holds text that does not parse, rather than answering the last good
// position; once a parsing text is committed, OK answers it.
#[trial]
fn new_guide_refuses_ok_while_the_position_text_does_not_parse() {
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let mut fixture = fixture(&host);
    host.borrow_mut().open(new_guide());
    fixture.settle();
    let ctx = fixture.ctx().clone();
    let type_position = |fixture: &mut Fixture, text: &str| {
        let position = fixture.by_label("Position").expect("the Position field");
        fixture.click(&position).settle();
        fixture.key(Key::A, Modifiers::COMMAND).type_text(text);
        fixture.settle();
    };
    type_position(&mut fixture, "far");
    assert!(!host.borrow_mut().confirm::<HostedNewGuideDialog>(&ctx), "text that does not parse is refused");
    assert!(!host.borrow().is_empty(), "the dialog stays open");
    type_position(&mut fixture, "40");
    fixture.key(Key::Tab, Modifiers::NONE).settle();
    assert!(host.borrow_mut().confirm::<HostedNewGuideDialog>(&ctx), "text that parses is taken");
    let guide = host.borrow_mut().take::<HostedNewGuideDialog>().and_then(DialogResult::ok).map(|guide| guide.position);
    assert_eq!(guide, Some(40.0));
}

/// The fields automation lists for the open dialog `id`.
fn listed(host: &RefCell<DialogHost>, id: DialogId) -> Value {
    host.borrow().open_dialogs().into_iter().find(|open| open.id == id).and_then(|open| open.fields).unwrap_or(Value::Null)
}

/// Sends `fields` and then one the open dialog `id` does not have as one list; that last field refuses it.
fn refuse_list(host: &RefCell<DialogHost>, ctx: &egui::Context, id: DialogId, fields: &[(&str, Value)]) {
    let mut list: Vec<(String, Value)> = fields.iter().map(|(field, value)| ((*field).to_owned(), value.clone())).collect();
    list.push(("noSuchField".to_owned(), json!(1)));
    let refused = host.borrow_mut().set_json_fields(ctx, id, &list);
    assert!(refused.as_ref().is_err_and(|message| message.contains("noSuchField")), "the unknown field refuses the list: {refused:?}");
}

/// A refused list leaves Canvas Size's sides, unit and Relative box: a side is not put back in the unit of the list or
/// as an amount to add.
#[trial]
fn a_refused_list_leaves_the_canvas_size_its_unit_and_its_relative_box() {
    let (host, ctx) = (RefCell::new(DialogHost::new()), egui::Context::default());
    let id = host.borrow_mut().open(canvas_size());
    let before = listed(&host, id);
    refuse_list(&host, &ctx, id, &[("relative", json!(true)), ("unit", json!("inches")), ("height", json!(2.0))]);
    assert_eq!(listed(&host, id), before);
}

/// Escape in the open Preset list of New Guide Layout puts back the preset and the rows of the user's own, which the
/// preset alone does not set.
#[trial]
fn escape_in_the_guide_layout_preset_list_puts_the_whole_layout_back() {
    let mut values = GuideLayoutValues::default();
    GuideLayoutPreset::EightColumns.apply(&mut values.options);
    values.options.preset = GuideLayoutPreset::EightColumns;
    values.options.rows = GuideGroup::new(true, 4, None, GuideLength::pixels(10.0));
    let dialog =
        HostedGuideLayoutDialog::new(values, |values| GuideLayoutDialog::new(guide_units(), GuideRect::new(0.0, 0.0, 3000.0, 2000.0), values));
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let shown = host.clone();
    let mut fixture = Fixture::new(move |ui| shown.borrow_mut().run(ui));
    let id = host.borrow_mut().open(dialog);
    fixture.settle();
    let before = listed(&host, id);
    let list = fixture.by_role(Role::COMBO_BOX)[0];
    fixture.click(&list).settle();
    fixture.key(Key::ArrowDown, Modifiers::NONE).settle();
    assert_ne!(listed(&host, id), before, "the arrow key applies the next preset");
    fixture.key(Key::Escape, Modifiers::NONE).settle();
    assert_eq!(listed(&host, id), before, "Escape puts the layout back");
}

/// Escape during a typed width or gutter of New Guide Layout puts back the stored percentage, while the fields show
/// pixels.
#[trial]
fn escape_in_a_guide_layout_length_puts_the_percentage_back() {
    for label in ["Width", "Gutter"] {
        let mut values = GuideLayoutValues::default();
        values.options.columns = GuideGroup::new(true, 3, Some(GuideLength::percent(20.0)), GuideLength::percent(1.5));
        let dialog =
            HostedGuideLayoutDialog::new(values, |values| GuideLayoutDialog::new(guide_units(), GuideRect::new(0.0, 0.0, 3000.0, 2000.0), values));
        let host = Rc::new(RefCell::new(DialogHost::new()));
        let shown = host.clone();
        let mut fixture = Fixture::new(move |ui| shown.borrow_mut().run(ui));
        let id = host.borrow_mut().open(dialog);
        fixture.settle();
        let columns = || listed(&host, id)["columns"].clone();
        let before = columns();
        assert!(before.is_object(), "the dialog lists its columns");
        let field = fixture.by_label(label).expect("the length field");
        fixture.click(&field).settle();
        fixture.key(Key::A, Modifiers::COMMAND).type_text("50").settle();
        assert_ne!(columns(), before, "{label}: the typed length applies");
        fixture.key(Key::Escape, Modifiers::NONE).settle();
        assert_eq!(columns(), before, "{label}: Escape puts the percentage back");
    }
}

/// A setting that the app changes while the Preset list of New Guide Layout is open stays after Escape, and the preset
/// whose values it changed reads Custom.
#[trial]
fn a_setting_that_the_app_changes_under_the_guide_layout_preset_list_stays() {
    let mut start = GuideLayoutValues::default();
    GuideLayoutPreset::EightColumns.apply(&mut start.options);
    start.options.preset = GuideLayoutPreset::EightColumns;
    let held = Rc::new(RefCell::new(start));
    let shown = held.clone();
    let mut fixture = Fixture::new(move |ui| {
        let values = &mut *shown.borrow_mut();
        let _ =
            GuideLayoutDialog::new(guide_units(), GuideRect::new(0.0, 0.0, 3000.0, 2000.0), Bind::bound(values)).opened(Bind::given(true)).show(ui);
    });
    fixture.settle();
    let list = fixture.by_role(Role::COMBO_BOX)[0];
    fixture.click(&list).settle();
    fixture.key(Key::ArrowDown, Modifiers::NONE).settle();
    assert_ne!(held.borrow().options, start.options, "the arrow key applies the next preset");
    held.borrow_mut().options.center_columns = true;
    fixture.settle();
    fixture.key(Key::Escape, Modifiers::NONE).settle();
    let mut left = start.options;
    (left.center_columns, left.preset) = (true, GuideLayoutPreset::Custom);
    assert_eq!(held.borrow().options, left);
}

/// Automation sets Center Columns or the rows while the Preset list of New Guide Layout is open, which turns the preset to
/// Custom. Escape then puts back the other fields that the list replaced. A preset that automation picks stays whole.
#[trial]
fn a_field_that_automation_sets_under_the_guide_layout_preset_list_stays() {
    let mut values = GuideLayoutValues::default();
    GuideLayoutPreset::EightColumns.apply(&mut values.options);
    let mut rows = GuideLayoutValues::default();
    rows.options.rows = GuideGroup::new(true, 4, None, GuideLength::pixels(10.0));
    let (_, other, other_id) = open_guide_layout(rows);
    let rows = listed(&other, other_id)["rows"].clone();
    for (field, value) in [("centerColumns", json!(true)), ("rows", rows), ("preset", json!("fiveColumnsThreeRows"))] {
        let (mut fixture, host, id) = open_guide_layout(values);
        let mut left = listed(&host, id);
        let list = fixture.by_role(Role::COMBO_BOX)[0];
        fixture.click(&list).settle();
        fixture.key(Key::ArrowDown, Modifiers::NONE).settle();
        assert_eq!(listed(&host, id)["preset"], json!("twelveColumns"), "{field}: the arrow key applies the next preset");
        host.borrow_mut().set_json_field(fixture.ctx(), id, field, value.clone()).expect("the dialog takes the field");
        fixture.settle();
        if field == "preset" {
            left = listed(&host, id);
        } else {
            (left[field], left["preset"]) = (value, json!("custom"));
        }
        fixture.key(Key::Escape, Modifiers::NONE).settle();
        assert_eq!(listed(&host, id), left, "{field}");
    }
}

/// New Guide Layout on `values`, settled.
fn open_guide_layout(values: GuideLayoutValues) -> (Fixture, Rc<RefCell<DialogHost>>, DialogId) {
    let dialog =
        HostedGuideLayoutDialog::new(values, |values| GuideLayoutDialog::new(guide_units(), GuideRect::new(0.0, 0.0, 3000.0, 2000.0), values));
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let shown = host.clone();
    let mut fixture = Fixture::new(move |ui| shown.borrow_mut().run(ui));
    let id = host.borrow_mut().open(dialog);
    fixture.settle();
    (fixture, host, id)
}

/// A number typed into a field turns the preset to Custom. Escape puts the number and the preset back; Enter keeps both.
#[trial]
fn escape_in_a_field_of_a_guide_layout_preset_puts_the_preset_back() {
    let mut values = GuideLayoutValues::default();
    GuideLayoutPreset::EightColumns.apply(&mut values.options);
    for key in [Key::Escape, Key::Enter] {
        let (mut fixture, host, id) = open_guide_layout(values);
        let before = listed(&host, id);
        let field = fixture.by_label("Gutter").expect("the gutter of the columns");
        fixture.click(&field).settle();
        fixture.key(Key::A, Modifiers::COMMAND).type_text("50").settle();
        let typed = listed(&host, id);
        assert_ne!(typed["preset"], before["preset"], "{key:?}: the typed gutter turns the preset to Custom");
        // Tab ends the edit as Enter does, and leaves the dialog open.
        let key = if key == Key::Enter { Key::Tab } else { key };
        fixture.key(key, Modifiers::NONE).settle();
        assert_eq!(listed(&host, id), if key == Key::Escape { before } else { typed }, "{key:?}");
    }
}

/// Escape leaves a length that the app sets during the typing, also when only its unit differs from the typed one.
#[trial]
fn a_guide_length_that_the_app_sets_in_another_unit_during_the_typing_stays() {
    for label in ["Width", "Gutter"] {
        let layout = |width, gutter| {
            let mut values = GuideLayoutValues::default();
            values.options.columns = GuideGroup::new(true, 3, Some(width), gutter);
            open_guide_layout(values)
        };
        let (_, app, app_id) = layout(GuideLength::pixels(50.0), GuideLength::pixels(50.0));
        let set = listed(&app, app_id)["columns"].clone();
        let (mut fixture, host, id) = layout(GuideLength::percent(20.0), GuideLength::percent(1.5));
        let field = fixture.by_label(label).expect("the length field");
        fixture.click(&field).settle();
        fixture.key(Key::A, Modifiers::COMMAND).type_text("50").settle();
        assert_ne!(listed(&host, id)["columns"], set, "{label}: the typed length keeps the percentage");
        host.borrow_mut().set_json_field(fixture.ctx(), id, "columns", set.clone()).expect("the dialog takes the columns");
        fixture.settle();
        fixture.key(Key::Escape, Modifiers::NONE).settle();
        assert_eq!(listed(&host, id)["columns"], set, "{label}: the lengths of the app stay");
    }
}

/// New Guide Layout opened on a preset with rows of the user's own keeps both after a refused list.
#[trial]
fn a_refused_list_leaves_the_guide_layout_preset_and_its_rows() {
    let mut values = GuideLayoutValues::default();
    GuideLayoutPreset::EightColumns.apply(&mut values.options);
    values.options.rows = GuideGroup::new(true, 4, None, GuideLength::pixels(10.0));
    let dialog =
        HostedGuideLayoutDialog::new(values, |values| GuideLayoutDialog::new(guide_units(), GuideRect::new(0.0, 0.0, 3000.0, 2000.0), values));
    let (host, ctx) = (RefCell::new(DialogHost::new()), egui::Context::default());
    let id = host.borrow_mut().open(dialog);
    let before = listed(&host, id);
    refuse_list(&host, &ctx, id, &[("preset", json!("twelveColumns")), ("preview", json!(false))]);
    assert_eq!(listed(&host, id), before);
}

/// While the Position text does not parse, a refused list that set a position leaves OK refused; without the refused
/// field the set position replaces the text and OK takes it.
#[trial]
fn a_refused_list_leaves_new_guide_refusing_a_text_that_does_not_parse() {
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let mut fixture = fixture(&host);
    let id = host.borrow_mut().open(new_guide());
    fixture.settle();
    let ctx = fixture.ctx().clone();
    let position = fixture.by_label("Position").expect("the Position field");
    fixture.click(&position).settle();
    fixture.key(Key::A, Modifiers::COMMAND).type_text("far").settle();
    refuse_list(&host, &ctx, id, &[("position", json!(40.0))]);
    assert!(!host.borrow_mut().confirm::<HostedNewGuideDialog>(&ctx), "the text is still the one that does not parse");
    assert_eq!(host.borrow_mut().set_json_fields(&ctx, id, &[("position".to_owned(), json!(40.0))]), Ok(()));
    assert!(host.borrow_mut().confirm::<HostedNewGuideDialog>(&ctx), "a taken position is one OK takes");
}

/// Before the first pass an empty list and a refused one leave New Guide on its opening values: neither brings in the
/// remembered ones. The next list the dialog takes still starts from them.
#[trial]
fn an_empty_or_refused_list_leaves_the_remembered_guide_out() {
    let remembering = || {
        HostedNewGuideDialog::new(NewGuideValues::default(), |values| {
            NewGuideDialog::new(guide_units(), values).remember(SaveKey::new("test.guide.remembered"))
        })
    };
    let (host, ctx) = (RefCell::new(DialogHost::new()), egui::Context::default());
    let id = host.borrow_mut().open(remembering());
    let opening = listed(&host, id);
    assert_eq!(host.borrow_mut().set_json_field(&ctx, id, "orientation", json!("vertical")), Ok(()));
    assert!(host.borrow_mut().confirm::<HostedNewGuideDialog>(&ctx), "OK remembers the vertical guide");
    assert!(host.borrow_mut().take::<HostedNewGuideDialog>().is_some());

    let id = host.borrow_mut().open(remembering());
    assert_eq!(host.borrow_mut().set_json_fields(&ctx, id, &[]), Ok(()), "an empty list is taken");
    assert_eq!(listed(&host, id), opening, "the empty list changed nothing");
    // Refused at its first field, and after one it took.
    refuse_list(&host, &ctx, id, &[]);
    assert_eq!(listed(&host, id), opening, "the list refused at once changed nothing");
    refuse_list(&host, &ctx, id, &[("position", json!(40.0))]);
    assert_eq!(listed(&host, id), opening, "the refused list changed nothing");
    assert_eq!(host.borrow_mut().set_json_fields(&ctx, id, &[("position".to_owned(), json!(40.0))]), Ok(()));
    let taken = listed(&host, id);
    assert_eq!((&taken["orientation"], &taken["position"]), (&json!("vertical"), &json!(40.0)), "the position is set over the remembered guide");

    // Once they are in, a refused list does not bring them in again over a set value.
    assert_eq!(host.borrow_mut().set_json_field(&ctx, id, "orientation", json!("horizontal")), Ok(()));
    refuse_list(&host, &ctx, id, &[("position", json!(60.0))]);
    assert_eq!(host.borrow_mut().set_json_field(&ctx, id, "position", json!(50.0)), Ok(()));
    assert_eq!(listed(&host, id)["orientation"], json!("horizontal"), "the set orientation stays");
}

/// The value of a row that is hidden is back after a refused list that showed the row and changed it.
#[trial]
fn a_refused_list_leaves_the_value_of_a_hidden_format_row() {
    let mut options = TiffOptions::default();
    options.discard_layers = true;
    options.dont_show_again = true;
    let (host, ctx) = (RefCell::new(DialogHost::new()), egui::Context::default());
    let dialog = HostedFormatOptions::new(&ctx, ExportOptionsKind::Tiff).initial(FormatOptions::Tiff(options)).tiff_document(true, false, true);
    let id = host.borrow_mut().open(dialog);
    let before = listed(&host, id);
    assert_eq!(before["dontShowAgain"], json!(true), "the hidden row's value is listed");
    refuse_list(&host, &ctx, id, &[("discardLayers", json!(false)), ("dontShowAgain", json!(false))]);
    assert_eq!(listed(&host, id), before);
}

#[trial]
fn hosted_export_as_finishes_when_the_app_answers_its_save_request() {
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let mut fixture = fixture(&host);
    host.borrow_mut().open(HostedExportAs::new("Poster", PICTURE, ExportOptions::default()));
    fixture.idle(10);
    assert!(host.borrow_mut().get_mut::<HostedExportAs>().and_then(HostedExportAs::wanted_preview).is_some(), "the dialog asks for a preview");

    let export = fixture.by_label("Export…").expect("the Export button");
    fixture.click(&export).idle(4);
    let request = host.borrow_mut().get_mut::<HostedExportAs>().and_then(HostedExportAs::pick_path).expect("Export asks for a path");
    assert!(host.borrow().is_open::<HostedExportAs>(), "the dialog waits for the path");
    let id = host.borrow().get::<HostedExportAs>().map(StackDialog::id).expect("open");
    assert_eq!(host.borrow().held_state(id), Some(HeldOk::Waiting), "the OK waits for the save dialog");
    if let Some(dialog) = host.borrow_mut().get_mut::<HostedExportAs>() {
        dialog.cancel_requests();
    }
    let ctx = fixture.ctx().clone();
    assert!(!host.borrow_mut().confirm::<HostedExportAs>(&ctx), "automation's OK without a path waits for one");
    let asked =
        host.borrow_mut().get_mut::<HostedExportAs>().and_then(HostedExportAs::pick_path).expect("automation's OK asks for a path as Export does");
    assert_eq!(asked.key, request.key, "the same save request as the button's");

    let path = PathBuf::from("/tmp/poster.png");
    if let Some(dialog) = host.borrow_mut().get_mut::<HostedExportAs>() {
        dialog.answer_path(request.key.clone(), path.clone());
    }
    fixture.idle(6);
    let answered = host.borrow_mut().take::<HostedExportAs>().and_then(DialogResult::ok).map(|result| result.path);
    assert_eq!(answered, Some(path), "the answered path finishes the dialog with it");
}

/// A path the host answers in a frame whose first run measures Export As still finishes the dialog with it. Guards
/// against a hosted dialog that took its host's answers in the measuring run, whose form drops them.
#[trial]
fn export_as_takes_a_path_answer_in_the_real_run_after_a_measuring_run() {
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let mut fixture = measured_fixture(&host);
    host.borrow_mut().open(HostedExportAs::new("Poster", PICTURE, ExportOptions::default()));
    fixture.idle(10);
    let export = fixture.by_label("Export…").expect("the Export button");
    fixture.click(&export).idle(4);
    let request = host.borrow_mut().get_mut::<HostedExportAs>().and_then(HostedExportAs::pick_path).expect("Export asks for a path");
    let path = PathBuf::from("/tmp/poster.png");
    if let Some(dialog) = host.borrow_mut().get_mut::<HostedExportAs>() {
        dialog.answer_path(request.key, path.clone());
    }
    fixture.idle(6);
    let answered = host.borrow_mut().take::<HostedExportAs>().and_then(DialogResult::ok).map(|result| result.path);
    assert_eq!(answered, Some(path), "the answered path finishes the dialog with it");
}

/// Export As: Enter alone does not export; Convert to sRGB starts on and its box gives the document's profile; + adds
/// 0.5x "@0.5x", then 0.75x, and a row's trash button removes it while more than one is left; two rows ask for a folder
/// and answer one output per row; without folder export, two rows refuse Export.
#[trial]
fn export_as_writes_one_file_per_scale_all_row_and_only_from_its_button() {
    use craft_ui::patterns::form_dialogs::{ExportProfile, ScaleRow, ScaleSize};
    use craft_ui::runtime::requests::PathKind;
    assert_eq!(ExportOptions::default().profile, ExportProfile::Srgb, "Convert to sRGB is on by default");
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let mut fixture = fixture(&host);
    fixture.window(Vec2::new(1400.0, 1400.0));
    host.borrow_mut().open(HostedExportAs::new("Poster", PICTURE, ExportOptions::default()));
    fixture.idle(10);
    let options = |host: &Rc<RefCell<DialogHost>>| host.borrow().get::<HostedExportAs>().map(|dialog| dialog.options().clone()).expect("open");
    let pick = |host: &Rc<RefCell<DialogHost>>| host.borrow_mut().get_mut::<HostedExportAs>().and_then(HostedExportAs::pick_path);

    fixture.key(Key::Enter, Modifiers::NONE).idle(4);
    assert!(pick(&host).is_none() && host.borrow().is_open::<HostedExportAs>(), "Enter does not start the export");

    let srgb = fixture.by_label("Convert to sRGB").expect("the Color Space box");
    fixture.click(&srgb).idle(4);
    assert_eq!(options(&host).profile, ExportProfile::Document, "unticked keeps the document's profile");

    let one = fixture.by_label("Remove size 1").expect("the first row's trash button");
    fixture.click(&one).idle(4);
    assert_eq!(options(&host).scale_rows().len(), 1, "the last row stays");
    let add = fixture.by_label("Add a size").expect("the + button");
    fixture.click(&add).idle(4);
    let add = fixture.by_label("Add a size").expect("the + button");
    fixture.click(&add).idle(4);
    assert_eq!(
        options(&host).scale_all,
        [ScaleRow::default(), ScaleRow::new(ScaleSize::X0_5, "@0.5x"), ScaleRow::new(ScaleSize::X0_75, "@0.75x")],
        "+ adds the next sizes"
    );
    let third = fixture.by_label("Remove size 3").expect("the third row's remove button");
    fixture.access(AccessActionKind::ScrollIntoView, &third).settle();
    let third = fixture.by_label("Remove size 3").expect("the third row's remove button after scrolling");
    let visible_third = fixture.platform_tree().bounds_of(third.node).expect("the third row is in the platform tree");
    assert!(visible_third.width() > 0.0 && visible_third.height() > 0.0, "the third row is visible in the explicit test window: {visible_third:?}");
    fixture.click(&third).idle(4);
    assert_eq!(options(&host).scale_all.len(), 2);

    let export = fixture.by_label("Export…").expect("the Export button");
    fixture.click(&export).idle(4);
    let request = pick(&host).expect("Export asks where to write");
    assert!(matches!(request.kind, PathKind::Folder), "two rows ask for a folder");
    if let Some(dialog) = host.borrow_mut().get_mut::<HostedExportAs>() {
        dialog.answer_path(request.key.clone(), PathBuf::from("/tmp/out"));
    }
    fixture.idle(6);
    let outputs = host.borrow_mut().take::<HostedExportAs>().and_then(DialogResult::ok).map(|result| result.outputs).expect("answered");
    let listed: Vec<(PixelSize, &str)> = outputs.iter().map(|output| (output.size, output.suffix.as_str())).collect();
    assert_eq!(listed, [(PICTURE, ""), (PixelSize::new(800, 450), "@0.5x")], "one output per row");

    let mut two = ExportOptions::default();
    two.scale_all = vec![ScaleRow::default(), ScaleRow::new(ScaleSize::X2, "@2x")];
    host.borrow_mut().open(HostedExportAs::new("Poster", PICTURE, two).folder_export(false));
    fixture.idle(10);
    let export = fixture.by_label("Export…").expect("the Export button");
    fixture.click(&export).idle(4);
    let ctx = fixture.ctx().clone();
    assert!(pick(&host).is_none() && !host.borrow_mut().confirm::<HostedExportAs>(&ctx), "without a folder two rows refuse Export");
}

/// A layer export of several files asks for a folder where the app can write one, the browser's build keeps the save
/// request, and an export of one file asks for that file by name.
#[trial]
fn an_export_of_several_files_asks_for_a_folder() {
    use craft_ui::runtime::requests::PathKind;
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let mut fixture = fixture(&host);
    let pick = |host: &Rc<RefCell<DialogHost>>| host.borrow_mut().get_mut::<HostedExportAs>().and_then(HostedExportAs::pick_path);
    for (files, folder_export, folder) in [(2, true, true), (2, false, false), (1, true, false)] {
        host.borrow_mut().open(HostedExportAs::new("Poster", PICTURE, ExportOptions::default()).files(files).folder_export(folder_export));
        fixture.idle(10);
        let export = fixture.by_label("Export…").expect("the Export button");
        fixture.click(&export).idle(4);
        let request = pick(&host).expect("Export asks where to write");
        let case = format!("{files} files, folder export {folder_export}");
        assert_eq!(matches!(request.kind, PathKind::Folder), folder, "{case}: a folder");
        if !folder {
            assert_eq!(request.file_name.as_deref(), Some("Poster.png"), "{case}: the file is named");
        }
        fixture.key(Key::Escape, Modifiers::NONE).idle(4);
        assert!(host.borrow().is_empty(), "{case}: Escape cancels");
    }
}

/// Enter in a field of Export As commits that field and leaves the dialog open. + adds sizes in their order up to the
/// row limit, then is disabled, and a suffix is cut at its limit.
#[trial]
fn export_as_keeps_scale_all_within_its_limits_and_enter_in_a_field_only_commits_it() {
    use craft_ui::patterns::form_dialogs::{ScaleRow, ScaleSize};
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let mut fixture = fixture(&host);
    host.borrow_mut().open(HostedExportAs::new("Poster", PICTURE, ExportOptions::default()));
    fixture.settle();
    let options = |host: &Rc<RefCell<DialogHost>>| host.borrow().get::<HostedExportAs>().map(|dialog| dialog.options().clone()).expect("open");

    let scale = fixture.by_label("Scale").expect("the Scale field");
    fixture.click(&scale).settle();
    fixture.key(Key::A, Modifiers::COMMAND).type_text("50");
    fixture.key(Key::Enter, Modifiers::NONE).settle();
    assert!(host.borrow().is_open::<HostedExportAs>(), "Enter in the Scale field leaves the dialog open");
    assert_eq!(options(&host).output_size(PICTURE), PixelSize::new(800, 450), "Enter commits the field");

    for _ in 1..ScaleRow::MAX_ROWS {
        let add = fixture.by_label("Add a size").expect("the + button");
        fixture.click(&add).settle();
    }
    let rows = options(&host).scale_rows();
    assert_eq!(rows.len(), ScaleRow::MAX_ROWS, "+ adds rows up to the limit");
    let added: Vec<ScaleSize> = rows.iter().skip(1).map(|row| row.size).collect();
    let order: Vec<ScaleSize> = ScaleSize::ADD_ORDER.iter().copied().filter(|size| *size != rows[0].size).take(added.len()).collect();
    assert_eq!(added, order, "+ adds the sizes in their order");
    let add = fixture.by_label("Add a size").expect("the + button");
    assert!(fixture.tree().is_disabled_key(add.node), "+ is disabled at the limit");

    let suffix = fixture.by_label("Suffix 2").expect("the second row's suffix");
    fixture.click(&suffix).settle();
    fixture.key(Key::A, Modifiers::COMMAND).type_text(&"s".repeat(ScaleRow::MAX_SUFFIX + 10));
    fixture.key(Key::Tab, Modifiers::NONE).settle();
    assert_eq!(options(&host).scale_rows()[1].suffix.chars().count(), ScaleRow::MAX_SUFFIX, "a suffix is cut at its limit");
}

/// Image Size's readout counts the flat image in whole-byte rows (a Bitmap row of 9 pixels takes 2 bytes) and says
/// "(was …)" only once the pixel size differs from the document's.
#[trial]
fn image_size_readout_counts_whole_byte_rows_and_says_was_only_after_a_change() {
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let mut fixture = fixture(&host);
    host.borrow_mut()
        .open(HostedImageSize::new(ImageSizeValues::new(PixelSize::new(9, 8)), |values| ImageSize::new(values).bytes_per_pixel(1.0 / 8.0)));
    fixture.settle();
    let texts = |fixture: &Fixture| fixture.texts().iter().map(|painted| painted.text.clone()).collect::<Vec<_>>();
    assert!(texts(&fixture).iter().any(|text| text == "16 bytes"), "2 bytes a row, 8 rows: {:?}", texts(&fixture));
    assert!(!texts(&fixture).iter().any(|text| text.contains("(was")), "no (was …) at the document's size");
    let width = fixture.by_label("Width").expect("the Width field");
    fixture.click(&width).settle();
    fixture.key(Key::A, Modifiers::COMMAND).type_text("18");
    fixture.key(Key::Tab, Modifiers::NONE).settle();
    assert!(texts(&fixture).iter().any(|text| text.contains("(was 16 bytes)")), "{:?}", texts(&fixture));
}

/// Alt+1..8 pick the Resample method (#15054), each press with the text it typed taken out of the input, so the
/// focused field types nothing; a press that picks nothing takes its text too.
#[trial]
fn image_size_alt_digits_pick_resample_without_typing_into_a_field() {
    use craft_ui::patterns::form_dialogs::Resample;
    use craft_ui::testing::input::{key_press, text};
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let mut fixture = fixture(&host);
    let resample = |host: &Rc<RefCell<DialogHost>>| {
        host.borrow().open_dialogs().into_iter().next().and_then(|open| open.fields).and_then(|fields| fields.get("resample").cloned())
    };
    let field_text = |fixture: &Fixture, label: &str| {
        let field = fixture.by_label(label).expect("the field");
        fixture.tree().value_of(field.node).unwrap_or_default().to_owned()
    };
    let alt_digit = |fixture: &mut Fixture, key: Key, typed: &str, modifiers: Modifiers| {
        fixture.frame(vec![key_press(key, modifiers), text(typed)]).settle();
    };
    let alt = Modifiers::ALT;

    host.borrow_mut().open(image_size());
    fixture.settle();
    let width = fixture.by_label("Width").expect("the Width field");
    fixture.click(&width).settle();
    let before = field_text(&fixture, "Width");
    alt_digit(&mut fixture, Key::Num7, "7", alt);
    assert_eq!(resample(&host), Some(json!("nearestNeighbor")), "Alt+7 picks Nearest Neighbor");
    assert_eq!(field_text(&fixture, "Width"), before, "Alt+7 types nothing into the focused field");
    alt_digit(&mut fixture, Key::Num8, "•", alt);
    assert_eq!(resample(&host), Some(json!("bilinear")), "Alt+8 picks Bilinear");
    alt_digit(&mut fixture, Key::Num3, "3", alt);
    assert_eq!(resample(&host), Some(json!("bilinear")), "Alt+3 picks nothing");
    assert_eq!(field_text(&fixture, "Width"), before, "Alt+3 types nothing either");
    alt_digit(&mut fixture, Key::Num7, "7", alt | Modifiers::CTRL);
    assert_eq!(resample(&host), Some(json!("bilinear")), "Ctrl+Alt+7 (AltGr) leaves the method alone");
    fixture.key(Key::A, Modifiers::COMMAND).type_text("50");
    assert_eq!(field_text(&fixture, "Width"), "50", "plain typing still edits the field");
    let ctx = fixture.ctx().clone();
    assert!(host.borrow_mut().cancel::<HostedImageSize>(&ctx), "the dialog closes");
    host.borrow_mut().take::<HostedImageSize>();
    fixture.settle();

    // Resample off: the keys pick nothing and type nothing into the resolution field.
    host.borrow_mut().open(image_size_of(ImageSizeValues::new(PICTURE).resampling(false)));
    fixture.settle();
    let resolution = fixture.by_label("Resolution").expect("the Resolution field");
    fixture.click(&resolution).settle();
    let before = field_text(&fixture, "Resolution");
    alt_digit(&mut fixture, Key::Num7, "7", alt);
    assert_eq!(resample(&host), Some(Value::Null), "Resample stays off");
    assert_eq!(field_text(&fixture, "Resolution"), before, "the resolution field types nothing");
    let ctx = fixture.ctx().clone();
    assert!(host.borrow_mut().cancel::<HostedImageSize>(&ctx), "the dialog closes");
    host.borrow_mut().take::<HostedImageSize>();
    fixture.settle();

    // A method the dialog does not offer is not picked.
    host.borrow_mut().open(HostedImageSize::new(ImageSizeValues::new(PICTURE), |values| {
        ImageSize::new(values).methods(vec![Resample::Automatic, Resample::NearestNeighbor])
    }));
    fixture.settle();
    alt_digit(&mut fixture, Key::Num5, "5", alt);
    assert_eq!(resample(&host), Some(json!("automatic")), "Alt+5 picks nothing when Bicubic Sharper is not listed");
    alt_digit(&mut fixture, Key::Num7, "7", alt);
    assert_eq!(resample(&host), Some(json!("nearestNeighbor")), "Alt+7 picks a listed method");
}

/// The automation fields of the one open dialog.
fn open_fields(host: &Rc<RefCell<DialogHost>>) -> Value {
    host.borrow().open_dialogs().into_iter().next().and_then(|open| open.fields).unwrap_or(Value::Null)
}

/// Sets `field` of the one open dialog as automation does.
fn set_open_field(fixture: &mut Fixture, host: &Rc<RefCell<DialogHost>>, field: &str, value: Value) {
    let ctx = fixture.ctx().clone();
    let id = host.borrow().open_dialogs().into_iter().next().map(|open| open.id).expect("a dialog is open");
    assert_eq!(host.borrow_mut().set_json_field(&ctx, id, field, value), Ok(()), "{field} is set");
    fixture.settle();
}

/// Clicks the Resample checkbox.
fn click_resample(fixture: &mut Fixture) {
    let resample = fixture.by_label("Resample").expect("the Resample checkbox");
    fixture.click(&resample).settle();
}

/// Cancels and takes the open Image Size.
fn close_image_size(fixture: &mut Fixture, host: &Rc<RefCell<DialogHost>>) {
    let ctx = fixture.ctx().clone();
    assert!(host.borrow_mut().cancel::<HostedImageSize>(&ctx), "the dialog closes");
    host.borrow_mut().take::<HostedImageSize>();
    fixture.settle();
}

/// PhotoCraft #14797 (measured in Photoshop): turning Resample off with the sides in Pixels or Percent switches them to
/// the physical unit shown last, Inches when none was, and they take input; turning it back on keeps that unit.
#[trial]
fn image_size_resample_off_switches_pixels_and_percent_to_the_last_physical_unit() {
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let mut fixture = fixture(&host);
    let units = |host: &Rc<RefCell<DialogHost>>| {
        let fields = open_fields(host);
        (fields["unit"].clone(), fields["widthUnit"].clone())
    };

    // No physical unit shown yet: Inches.
    host.borrow_mut().open(image_size());
    fixture.settle();
    click_resample(&mut fixture);
    assert_eq!(open_fields(&host)["resample"], Value::Null, "Resample is off");
    assert_eq!(units(&host), (json!("inches"), json!("inches")), "Pixels switches to Inches");
    for side in ["Width", "Height"] {
        let field = fixture.by_label(side).expect("the side's field");
        assert!(!fixture.tree().is_disabled_key(field.node), "the {side} field takes input");
    }
    click_resample(&mut fixture);
    assert_eq!(open_fields(&host)["resample"], json!("automatic"), "Resample is on again");
    assert_eq!(units(&host), (json!("inches"), json!("inches")), "back on keeps the physical unit");
    close_image_size(&mut fixture, &host);

    // Centimeters shown last, then Pixels picked: off goes back to Centimeters.
    host.borrow_mut().open(image_size_of(ImageSizeValues::new(PICTURE).unit(UnitKind::Centimetres)));
    fixture.settle();
    set_open_field(&mut fixture, &host, "unit", json!("pixels"));
    click_resample(&mut fixture);
    assert_eq!(units(&host), (json!("centimetres"), json!("centimetres")), "Pixels switches to the unit shown last");
    close_image_size(&mut fixture, &host);

    // The unit the app keeps from an earlier dialog seeds it; a kind that is not a physical length does not.
    host.borrow_mut().open(image_size_of(ImageSizeValues::new(PICTURE).physical_unit(UnitKind::Points)));
    fixture.settle();
    click_resample(&mut fixture);
    assert_eq!(units(&host), (json!("points"), json!("points")), "the seeded unit");
    close_image_size(&mut fixture, &host);
    host.borrow_mut().open(image_size_of(ImageSizeValues::new(PICTURE).physical_unit(UnitKind::Columns)));
    fixture.settle();
    click_resample(&mut fixture);
    assert_eq!(units(&host), (json!("inches"), json!("inches")), "Columns does not seed it");
    close_image_size(&mut fixture, &host);

    // Percent switches as Pixels does.
    host.borrow_mut().open(image_size_of(ImageSizeValues::new(PICTURE).unit(UnitKind::Percent)));
    fixture.settle();
    click_resample(&mut fixture);
    assert_eq!(units(&host), (json!("inches"), json!("inches")), "Percent switches to Inches");
    close_image_size(&mut fixture, &host);

    // A physical unit already shown stays.
    host.borrow_mut().open(image_size_of(ImageSizeValues::new(PICTURE).unit(UnitKind::Millimetres)));
    fixture.settle();
    click_resample(&mut fixture);
    assert_eq!(units(&host), (json!("millimetres"), json!("millimetres")), "a physical unit stays");
}

/// PhotoCraft #14797 (measured in Photoshop): while Resample is off, Pixels is a disabled row in the Width and Height
/// unit menus and Percent stays pickable; the method list and the Dimensions line stay shown, greyed, and back on the
/// method is the one it had.
#[trial]
fn image_size_resample_off_greys_pixels_the_method_and_the_dimensions() {
    use craft_ui::contract::overlay::close_popups;
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let mut fixture = fixture(&host);
    let disabled = |fixture: &Fixture, label: &str| {
        let node = fixture.by_label(label).unwrap_or_else(|| panic!("{label} is shown"));
        fixture.tree().is_disabled_key(node.node)
    };
    // Opens the unit menu `menu` (as assistive technology activates it) and reads whether its Pixels and Percent rows are disabled.
    let menu_rows = |fixture: &mut Fixture, menu: &str| {
        let select = fixture.by_label(menu).unwrap_or_else(|| panic!("the {menu} select"));
        fixture.access(AccessActionKind::Click, &select).idle(4);
        let rows = (disabled(fixture, "Pixels"), disabled(fixture, "Percent"));
        close_popups(&fixture.ctx().clone());
        fixture.settle();
        rows
    };

    host.borrow_mut().open(image_size());
    fixture.settle();
    set_open_field(&mut fixture, &host, "resample", json!("bilinear"));
    assert!(!disabled(&fixture, "Resample method"), "the method list takes a pick while resampling");
    assert!(!disabled(&fixture, "Dimensions"), "the Dimensions line is at full strength while resampling");
    assert_eq!(menu_rows(&mut fixture, "Width unit"), (false, false), "Pixels is pickable while resampling");

    click_resample(&mut fixture);
    assert!(disabled(&fixture, "Resample method"), "the method list is shown, greyed");
    assert!(disabled(&fixture, "Dimensions"), "the Dimensions line is greyed");
    assert_eq!(menu_rows(&mut fixture, "Width unit"), (true, false), "the Width menu greys Pixels, not Percent");
    assert_eq!(menu_rows(&mut fixture, "Height unit"), (true, false), "the Height menu greys Pixels, not Percent");

    click_resample(&mut fixture);
    assert_eq!(open_fields(&host)["resample"], json!("bilinear"), "back on, the method is the one it had");
    assert!(!disabled(&fixture, "Resample method"));
    assert!(!disabled(&fixture, "Dimensions"));
    assert_eq!(menu_rows(&mut fixture, "Width unit"), (false, false), "Pixels is pickable again");
}

/// The physical unit picked in the Width menu stays remembered when Reset puts back the opening values: the memory is
/// not a shown value, and no copy of the values the dialog makes (here the opening copy Reset restores) loses it.
/// Resample off then switches to it.
#[trial]
fn image_size_remembers_a_picked_physical_unit_through_reset() {
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let mut fixture = fixture(&host);
    host.borrow_mut().open(image_size());
    fixture.settle();
    let select = fixture.by_label("Width unit").expect("the Width unit select");
    fixture.access(AccessActionKind::Click, &select).idle(4);
    let centimetres = fixture.by_label("Centimetres").expect("the Centimetres row");
    fixture.access(AccessActionKind::Click, &centimetres).settle();
    assert_eq!(open_fields(&host)["unit"], json!("centimetres"), "the pick shows Centimetres");
    fixture.hold(Modifiers::ALT).idle(2);
    let reset = fixture.by_label("Reset").expect("Alt turns Cancel into Reset");
    fixture.click(&reset).idle(2);
    fixture.hold(Modifiers::NONE).settle();
    assert_eq!(open_fields(&host)["unit"], json!("pixels"), "Reset puts back Pixels");
    click_resample(&mut fixture);
    assert_eq!(open_fields(&host)["unit"], json!("centimetres"), "Resample off switches to the unit picked last");
}

/// PhotoCraft #14797 (measured in Photoshop): 400 x 300 px at 72 ppi, Centimeters used last, Resample off, Width
/// 28.22 cm keeps 400 x 300 px and gives 36.0028 px/in and a height of 21.165 cm.
#[trial]
fn image_size_resample_off_width_in_centimetres_changes_only_the_resolution() {
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let mut fixture = fixture(&host);
    let values = ImageSizeValues::new(PixelSize::new(400, 300)).pixels_per_inch(72.0).unit(UnitKind::Centimetres);
    host.borrow_mut().open(image_size_of(values));
    fixture.settle();
    set_open_field(&mut fixture, &host, "unit", json!("pixels"));
    click_resample(&mut fixture);
    // Through the row's setter: typed text would read the decimal separator of the test machine's locale.
    set_open_field(&mut fixture, &host, "width", json!(28.22));
    let fields = open_fields(&host);
    assert_eq!(fields["unit"], json!("centimetres"));
    let number = |key: &str| fields[key].as_f64().unwrap_or(f64::NAN);
    assert!((number("resolution") - 36.0028).abs() < 1e-3, "the resolution: {fields}");
    assert!((number("height") - 21.165).abs() < 1e-3, "the height in cm: {}", number("height"));
    let ctx = fixture.ctx().clone();
    assert!(host.borrow_mut().confirm::<HostedImageSize>(&ctx), "OK is enabled");
    let answered = host.borrow_mut().take::<HostedImageSize>().and_then(DialogResult::ok).expect("OK answers");
    assert_eq!(answered.size, PixelSize::new(400, 300), "the pixels stay");
    assert_eq!(answered.resample, None);
    assert!((answered.pixels_per_inch - 36.0028).abs() < 1e-3);
}

/// Image Size in inches with Resample and the link on. Automation sets the width while a resolution is typed, or the
/// resolution while a width is typed. Escape puts back the typed number and keeps the one that automation set, so the
/// pixels are the ones that give both.
#[trial]
fn a_size_that_automation_sets_during_an_edit_of_the_resolution_keeps_its_length() {
    for (label, typed, field, value, [width, resolution], side) in [
        ("Resolution", "200", "width", 2.0, [2.0, 100.0], 200),
        // 200.98 and 100.49 pixels: the pixels come from the length and not from the pixels that it gave before.
        ("Resolution", "200", "width", 1.0049, [1.0049, 100.0], 100),
        // At 20 pixels per inch the new width has the 20 pixels of the old one.
        ("Resolution", "20", "width", 1.02, [1.02, 100.0], 102),
        ("Width", "2", "resolution", 200.0, [1.0, 200.0], 200),
    ] {
        let case = format!("{label} {typed}, then {field} {value}");
        let host = Rc::new(RefCell::new(DialogHost::new()));
        let mut fixture = fixture(&host);
        let values = ImageSizeValues::new(PixelSize::new(100, 100)).pixels_per_inch(100.0).unit(UnitKind::Inches);
        host.borrow_mut().open(image_size_of(values));
        fixture.settle();
        let number = |key: &str| open_fields(&host)[key].as_f64().unwrap_or(f64::NAN);
        assert!((number("width") - 1.0).abs() < 1e-9 && (number("resolution") - 100.0).abs() < 1e-9, "{case}: the start");
        let target = fixture.by_label(label).expect("the edited field");
        fixture.click(&target).settle();
        fixture.key(Key::A, Modifiers::COMMAND).type_text(typed).settle();
        set_open_field(&mut fixture, &host, field, json!(value));
        assert!((number(field) - value).abs() < 1e-9, "{case}: the number of automation applies");
        fixture.key(Key::Escape, Modifiers::NONE).settle();
        assert!((number("width") - width).abs() < 1e-9, "{case}: the width is {}", number("width"));
        assert!((number("resolution") - resolution).abs() < 1e-9, "{case}: the resolution is {}", number("resolution"));
        let ctx = fixture.ctx().clone();
        assert!(host.borrow_mut().confirm::<HostedImageSize>(&ctx), "{case}: OK is enabled");
        let answered = host.borrow_mut().take::<HostedImageSize>().and_then(DialogResult::ok).expect("OK answers");
        assert_eq!(answered.size, PixelSize::new(side, side), "{case}");
    }
}

/// Not measured, so today's behaviour stays: Resample off reached without the checkbox (automation's `"resample":
/// null`, or a dialog opened with it off) keeps Pixels with the sides greyed, and a Columns width beside a Pixels
/// height keeps the shared unit. Canvas Size always resamples, so its menus keep Pixels pickable.
#[trial]
fn image_size_resample_off_without_the_checkbox_or_with_columns_keeps_the_units() {
    use craft_ui::contract::overlay::close_popups;
    use craft_ui::runtime::env::ColumnSize;
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let mut fixture = fixture(&host);
    let side_disabled = |fixture: &Fixture, label: &str| {
        let node = fixture.by_label(label).unwrap_or_else(|| panic!("{label} is shown"));
        fixture.tree().is_disabled_key(node.node)
    };

    host.borrow_mut().open(image_size());
    fixture.settle();
    set_open_field(&mut fixture, &host, "resample", Value::Null);
    assert_eq!(open_fields(&host)["unit"], json!("pixels"), "automation's Resample off keeps Pixels");
    assert!(side_disabled(&fixture, "Width"), "and the width stays greyed");
    close_image_size(&mut fixture, &host);

    host.borrow_mut().open(image_size_of(ImageSizeValues::new(PICTURE).resampling(false)));
    fixture.settle();
    assert_eq!(open_fields(&host)["unit"], json!("pixels"), "a dialog opened with Resample off keeps Pixels");
    close_image_size(&mut fixture, &host);

    host.borrow_mut().open(image_size_of(ImageSizeValues::new(PICTURE).column_size(ColumnSize::new(180.0, 12.0))));
    fixture.settle();
    set_open_field(&mut fixture, &host, "widthUnit", json!("columns"));
    click_resample(&mut fixture);
    let fields = open_fields(&host);
    assert_eq!((fields["widthUnit"].clone(), fields["unit"].clone()), (json!("columns"), json!("pixels")), "Columns keeps the shared unit");
    close_image_size(&mut fixture, &host);

    host.borrow_mut().open(canvas_size());
    fixture.settle();
    let select = fixture.by_label("Width unit").expect("the Width unit select");
    fixture.access(AccessActionKind::Click, &select).idle(4);
    assert!(!side_disabled(&fixture, "Pixels"), "Canvas Size keeps Pixels pickable");
    close_popups(&fixture.ctx().clone());
}
/// A dialog with one colour row whose dropper opens armed.
fn dropper(fields: &mut DialogFields) -> ParamDialog<'_> {
    let tint = Param::new("tint", "Tint", ParamKind::color(Some([0.0, 0.0, 1.0]))).eyedropper().armed(true);
    ParamDialog::new("dropper", "Dropper", vec![tint]).values(Bind::bound(fields))
}

// While a colour row samples, Escape ends the sampling and the dialog stays open with its edit; the next Escape cancels.
#[trial]
fn escape_ends_a_sampling_row_before_it_cancels_the_dialog() {
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let mut fixture = fixture(&host);
    host.borrow_mut().open(HostedParamDialog::new(fixture.ctx(), "dropper", DialogFields::new(), dropper));
    fixture.idle(10);
    let ended = || host.borrow_mut().get_mut::<HostedParamDialog>().is_some_and(HostedParamDialog::take_sampling_ended);
    assert!(!ended(), "nothing ended yet");

    fixture.key(Key::Escape, Modifiers::NONE).idle(4);
    assert!(host.borrow().is_open::<HostedParamDialog>(), "the first Escape leaves the dialog open");
    assert!(ended(), "and ends the sampling");
    assert!(!ended(), "once");

    fixture.key(Key::Escape, Modifiers::NONE).idle(4);
    assert!(host.borrow().is_empty(), "the next Escape cancels the dialog");
}

/// Opens a dialog on a host.
type Opener = fn(&mut DialogHost);

/// Image Size's and Canvas Size's Width and Height rows (a stack of fields beside the link) show as they measured, at
/// 1x and 1.25x (#15483, #15538): each label sits beside its field, each field and unit select is as tall as a direct
/// row's control (`reference`), and Height's label starts under Width's controls.
#[trial]
fn sizing_dialogs_show_width_and_height_beside_their_labels_at_full_height() {
    for scale in [1.0, 1.25] {
        let opens: [(Opener, &str); 2] = [
            (
                |host| {
                    host.open(image_size());
                },
                "Resolution",
            ),
            (
                |host| {
                    host.open(canvas_size());
                },
                "Canvas extension color",
            ),
        ];
        for (open, reference) in opens {
            let host = Rc::new(RefCell::new(DialogHost::new()));
            let mut fixture = fixture(&host);
            fixture.pixels_per_point(scale);
            open(&mut host.borrow_mut());
            fixture.settle();
            let rect = |name: &str| fixture.by_label(name).unwrap_or_else(|| panic!("{name} is shown")).rect;
            let label_of = |name: &str| {
                // The field's label names the unit select's group, the number field's parent.
                let tree = fixture.tree();
                let mut node = fixture.by_label(name).unwrap_or_else(|| panic!("{name} is shown")).node;
                let label = loop {
                    if let Some(label) = tree.labelled_by_key(node).into_iter().next() {
                        break label;
                    }
                    node = tree.parent_of_key(node).unwrap_or_else(|| panic!("{name} is labelled"));
                };
                tree.bounds_of(label).unwrap_or_else(|| panic!("{name}'s label is shown"))
            };
            let full = rect(reference).height();
            for name in ["Width", "Height"] {
                let (label, field) = (label_of(name), rect(name));
                for part in [field, rect(&format!("{name} unit"))] {
                    assert!(part.height() >= full - 0.5, "{name}'s controls are a full row tall at {scale}x ({reference}): {part:?} {full}");
                }
                assert!(label.max.x <= field.min.x + 0.5, "{name}'s label sits before its field at {scale}x ({reference}): {label:?} {field:?}");
                assert!(
                    label.min.y < field.max.y && label.max.y > field.min.y,
                    "{name}'s label is on its field's line at {scale}x: {label:?} {field:?}"
                );
            }
            let (width, height) = (rect("Width").union(rect("Width unit")), label_of("Height"));
            assert!(height.min.y >= width.max.y - 0.5, "Height's row starts under Width's at {scale}x ({reference}): {height:?} {width:?}");
        }
    }
}

/// The horizontal line segments one frame of `fixture` paints, as (y, from x, to x).
fn horizontal_lines(fixture: &mut Fixture) -> Vec<(f32, f32, f32)> {
    fixture
        .frame_shapes()
        .into_iter()
        .filter_map(|shape| match shape {
            egui::Shape::LineSegment { points: [a, b], .. } if (a.y - b.y).abs() < 0.5 => Some((a.y, a.x.min(b.x), a.x.max(b.x))),
            _ => None,
        })
        .collect()
}

/// Image Size as 0.23.1 lays it out: the chain sits halfway between Width's and Height's controls with the bracket
/// drawn from each control to it, and Resample starts in the control column with the method on its line.
#[trial]
fn image_size_brackets_width_and_height_and_starts_resample_in_the_control_column() {
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let mut fixture = fixture(&host);
    host.borrow_mut().open(image_size());
    fixture.settle();
    let rect = |fixture: &Fixture, name: &str| fixture.by_label(name).unwrap_or_else(|| panic!("{name} is shown")).rect;
    let (width, height, link) = (rect(&fixture, "Width unit"), rect(&fixture, "Height unit"), rect(&fixture, "Maintain aspect ratio"));
    let middle = (width.center().y + height.center().y) / 2.0;
    assert!((link.center().y - middle).abs() <= 0.5, "the chain sits halfway between Width and Height: {link:?} {middle}");
    let lines = horizontal_lines(&mut fixture);
    for (name, row) in [("Width", width), ("Height", height)] {
        assert!(
            lines.iter().any(|(y, from, to)| (y - row.center().y).abs() <= 1.0 && *from >= row.max.x && *to >= link.center().x - 1.0),
            "a tick runs from {name}'s control to the chain: {lines:?}"
        );
    }
    let (number, check, method) = (rect(&fixture, "Width"), rect(&fixture, "Resample"), rect(&fixture, "Resample method"));
    assert!((check.min.x - number.min.x).abs() <= 0.5, "Resample starts at the control column: {check:?} {number:?}");
    assert!(
        method.min.x >= check.max.x - 0.5 && method.min.y < check.max.y && method.max.y > check.min.y,
        "the method follows Resample on its line: {method:?} {check:?}"
    );
}

/// Canvas Size draws one rule between its title and Current Size, the title's: the first section's rule above would
/// stand right under it. The rule between the two sections stays.
#[trial]
fn canvas_size_draws_one_rule_under_its_title() {
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let mut fixture = fixture(&host);
    host.borrow_mut().open(canvas_size());
    fixture.settle();
    let text = |fixture: &Fixture, text: &str| {
        fixture.texts().iter().find(|run| run.text == text).map(|run| run.rect).unwrap_or_else(|| panic!("{text} is painted"))
    };
    let (title, current, new) = (text(&fixture, "Canvas Size"), text(&fixture, "Current Size"), text(&fixture, "New Size"));
    let lines = horizontal_lines(&mut fixture);
    let across = |top: f32, bottom: f32| lines.iter().filter(|(y, from, to)| *y > top && *y < bottom && to - from > current.width()).count();
    assert_eq!(across(title.max.y, current.min.y), 1, "one rule between the title and Current Size: {lines:?}");
    assert_eq!(across(current.max.y, new.min.y), 1, "a rule between Current Size and New Size: {lines:?}");
}

/// A form titled `title` with one check box, holding its OK.
fn held_form(ctx: &egui::Context, key: &'static str, title: &'static str) -> HostedParamDialog {
    HostedParamDialog::new(ctx, key, DialogFields::new(), move |fields| {
        ParamDialog::new(key, title, vec![Param::new("wide", "Wide", ParamKind::bool(false))]).values(Bind::bound(fields))
    })
    .held_ok()
}

/// Opens the dialog titled Rectangle: an alert, or a second held form.
fn open_rectangle(host: &Rc<RefCell<DialogHost>>, fixture: &Fixture, alert: bool) {
    if alert {
        host.borrow_mut().open(HostedAlert::new(Alert::new("Rectangle", "The size is out of range.")));
    } else {
        host.borrow_mut().open(held_form(fixture.ctx(), "rectangle", "Rectangle"));
    }
}

/// Whether the Move form is open.
fn move_open(host: &Rc<RefCell<DialogHost>>) -> bool {
    host.borrow().open_dialogs().iter().any(|open| open.key.as_deref() == Some("move"))
}

/// Opens the held Move form on a settled host and has the app accept its OK, as a command that ran does: the form
/// finishes in the next pass.
fn accepted_move(host: &Rc<RefCell<DialogHost>>, fixture: &mut Fixture) {
    let id = host.borrow_mut().open(held_form(fixture.ctx(), "move", "Move"));
    fixture.settle();
    assert!(fixture.by_label("Move").is_some(), "the Move form shows");
    let ctx = fixture.ctx().clone();
    assert!(!host.borrow_mut().confirm_by_id(&ctx, id), "OK files the answer and the form stays");
    let mut host = host.borrow_mut();
    let form = host.get_mut_by_id::<HostedParamDialog>(id).expect("the form is open");
    assert!(form.take_ok().is_some(), "OK filed an answer");
    form.answer_ok(Ok(()));
}

/// A dialog opened after the dialog at its place on the stack finished shows in the next frame's one pass: it takes
/// none of the finished dialog's ids, so nothing of that dialog's closing reaches it.
#[trial]
fn a_dialog_opened_where_a_finished_one_stood_shows_in_the_next_frame() {
    for alert in [true, false] {
        let host = Rc::new(RefCell::new(DialogHost::new()));
        let mut fixture = fixture(&host);
        fixture.settle();
        accepted_move(&host, &mut fixture);
        fixture.frame(Vec::new());
        assert!(!move_open(&host), "the accepted Move form finished (alert: {alert})");
        open_rectangle(&host, &fixture, alert);
        fixture.frame(Vec::new());
        assert!(fixture.by_label("Rectangle").is_some(), "the new dialog shows in the frame after its open (alert: {alert})");
        assert_eq!(fixture.passes(), 1, "that frame ran one pass (alert: {alert})");
    }
}

/// A dialog opened while the dialog under it waits to finish follows it: the frame the dialog under it finishes in shows
/// one of the two, and the next frame shows the new dialog in one pass.
#[trial]
fn a_dialog_opened_as_the_one_under_it_finishes_follows_it_without_an_empty_frame() {
    for alert in [true, false] {
        let host = Rc::new(RefCell::new(DialogHost::new()));
        let mut fixture = fixture(&host);
        fixture.settle();
        accepted_move(&host, &mut fixture);
        open_rectangle(&host, &fixture, alert);
        fixture.frame(Vec::new());
        assert!(!move_open(&host), "the accepted Move form finished (alert: {alert})");
        assert!(fixture.by_label("Move").is_some() || fixture.by_label("Rectangle").is_some(), "a dialog shows (alert: {alert})");
        fixture.frame(Vec::new());
        assert!(fixture.by_label("Rectangle").is_some(), "the new dialog shows in the next frame (alert: {alert})");
        assert_eq!(fixture.passes(), 1, "that frame ran one pass (alert: {alert})");
    }
}

/// A dialog keeps the ids of its components when a dialog under it closes: its fields stay the same nodes.
#[trial]
fn a_dialog_keeps_its_ids_when_the_one_under_it_closes() {
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let mut fixture = fixture(&host);
    fixture.settle();
    let under = host.borrow_mut().open(held_form(fixture.ctx(), "move", "Move"));
    fixture.settle();
    host.borrow_mut().open(HostedParamDialog::new(fixture.ctx(), "rectangle", DialogFields::new(), |fields| {
        let params = vec![Param::new("width", "Width", ParamKind::int(Some(1), None, 10)), Param::new("tall", "Tall", ParamKind::bool(false))];
        ParamDialog::new("rectangle", "Rectangle", params).values(Bind::bound(fields))
    }));
    fixture.settle();
    let before = rectangle_nodes(&fixture);
    assert!(before.iter().any(|(_, _, name)| name.as_deref() == Some("Tall")), "the Rectangle form's nodes include its fields: {before:?}");
    let ctx = fixture.ctx().clone();
    assert!(host.borrow_mut().cancel_by_id(&ctx, under), "the Move form under it closes");
    fixture.settle();
    assert!(!move_open(&host), "the Move form closed");
    assert_eq!(rectangle_nodes(&fixture), before, "each node of the Rectangle form keeps its own id");
}

/// The nodes of the dialog that holds the Width field, in tree order: each one's id, role and name.
fn rectangle_nodes(fixture: &Fixture) -> Vec<(u64, Option<Role>, Option<String>)> {
    let tree = fixture.tree();
    let mut dialog = fixture.by_label("Width").expect("the Rectangle form shows").node;
    while tree.role_of(dialog) != Some(Role::DIALOG) {
        dialog = tree.parent_of_key(dialog).expect("the Width field is inside a dialog");
    }
    let mut nodes = Vec::new();
    let mut pending = vec![dialog];
    while let Some(key) = pending.pop() {
        nodes.push((key.raw(), tree.role_of(key), tree.name_of(key).map(str::to_owned)));
        pending.extend(tree.children_of(key).into_iter().rev());
    }
    nodes
}

/// Whether the latest frame painted the text `text`.
fn painted(fixture: &Fixture, text: &str) -> bool {
    fixture.texts().iter().any(|painted| painted.text == text)
}

/// A dialog opened while the held dialog under it waits to finish is in the access tree in the frame that dialog
/// finishes in, as it is painted there, and the finished dialog under it is not.
#[trial]
fn a_dialog_opened_as_the_one_under_it_finishes_is_in_the_tree_in_that_frame() {
    for alert in [true, false] {
        let host = Rc::new(RefCell::new(DialogHost::new()));
        let mut fixture = fixture(&host);
        fixture.settle();
        accepted_move(&host, &mut fixture);
        open_rectangle(&host, &fixture, alert);
        fixture.frame(Vec::new());
        assert!(!move_open(&host), "the accepted Move form finished (alert: {alert})");
        assert!(painted(&fixture, "Rectangle"), "the frame painted the new dialog (alert: {alert})");
        assert!(fixture.by_label("Rectangle").is_some(), "the new dialog is in that frame's tree (alert: {alert})");
        assert!(fixture.by_label("Move").is_none(), "the finished form under it is hidden there (alert: {alert})");
    }
}

/// A dialog opened over a modal dialog that stays open is in the access tree in its first frame, and the dialog under
/// it is hidden there.
#[trial]
fn a_dialog_opened_over_an_open_dialog_is_in_the_tree_in_its_first_frame() {
    for alert in [true, false] {
        let host = Rc::new(RefCell::new(DialogHost::new()));
        let mut fixture = fixture(&host);
        fixture.settle();
        host.borrow_mut().open(held_form(fixture.ctx(), "move", "Move"));
        fixture.settle();
        assert!(fixture.by_label("Move").is_some(), "the Move form shows");
        open_rectangle(&host, &fixture, alert);
        fixture.frame(Vec::new());
        assert!(move_open(&host), "the Move form stays open (alert: {alert})");
        assert!(painted(&fixture, "Rectangle"), "the frame painted the new dialog (alert: {alert})");
        assert!(fixture.by_label("Rectangle").is_some(), "the new dialog is in its first frame's tree (alert: {alert})");
        assert!(fixture.by_label("Move").is_none(), "the form under it is hidden there (alert: {alert})");
    }
}
