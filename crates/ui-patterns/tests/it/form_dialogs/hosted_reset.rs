//! The Reset that a `DialogHost` runs on an open form (`reset_by_id`): it restores what the form's own Reset button
//! restores, at once, and the dialog stays open. `can_reset_by_id` answers whether there is anything to restore.

use super::hosted::{PICTURE, canvas_size, fixture, guide_layout, guide_units, image_size, listed, measured_fixture, new_guide, painted};
use craft_behavior::Axis;
use craft_theme::Srgba;
use craft_ui::buttons::Button;
use craft_ui::contract::{Bind, Remember as _, SaveKey, Show as _, clicked};
use craft_ui::dialog::{DialogHost, DialogId, DialogPlacement, DialogResult, DialogStack, StackDialog, dialog_id};
use craft_ui::display::Text;
use craft_ui::patterns::form_dialogs::{
    BACKGROUND_COLOR_KEY, DialogFields, DocumentOptions, ExportOptions, ExportOptionsKind, FieldValue, FormDialog, FormReset, FormatOptions,
    GUIDE_LAYOUT_COLOR_KEY, HostedExportAs, HostedFormatOptions, HostedImageSize, HostedNewDocument, HostedNewGuideDialog, HostedParamDialog,
    HostedPropertiesDialog, HostedSaveForWeb, ImageSize, ImageSizeValues, JpegOptions, MATTE_COLOR_KEY, NEW_GUIDE_COLOR_KEY, NewDocumentDialog,
    NewGuideDialog, NewGuideValues, Param, ParamDialog, ParamKind, PropertiesDialog, PropertiesTab, PropertyRow, Resample,
};
use craft_ui::runtime::env::RootEnv;
use craft_ui::runtime::requests::PathKind;
use craft_ui::testing::{Fixture, check_host_reset, check_reset_drops_answer, input, trial};
use craft_ui_test_kit::windows::Windows;
use egui::{Context, Event, Key, Modifiers, Pos2, Rect, Ui, ViewportId, ViewportInfo, vec2};
use serde_json::{Value, json};
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

/// Image Size opens with a method of its list, also where the app gave one that the list leaves out.
#[trial]
fn the_host_resets_each_form_to_the_values_it_opened_with() {
    check_host_reset(|_| canvas_size(), &[("width", json!(2000.0)), ("relative", json!(true))]);
    check_host_reset(|_| image_size(), &[("width", json!(800.0)), ("resolution", json!(150.0)), ("constrain", json!(false))]);
    check_host_reset(
        |_| {
            HostedImageSize::new(ImageSizeValues::new(PICTURE).method(Resample::Lanczos), |values| {
                ImageSize::new(values).methods(vec![Resample::Bicubic, Resample::NearestNeighbor])
            })
        },
        &[("width", json!(800.0)), ("resample", json!("nearestNeighbor"))],
    );
    check_host_reset(|_| guide_layout(), &[("preset", json!("twelveColumns")), ("centerColumns", json!(true))]);
    check_host_reset(|_| new_guide(), &[("position", json!(250.0)), ("orientation", json!("vertical"))]);
    check_host_reset(
        |ctx| HostedFormatOptions::new(ctx, ExportOptionsKind::Jpeg).initial(FormatOptions::Jpeg(JpegOptions::new(10))),
        &[("quality", json!(3)), ("format", json!("progressive"))],
    );
    check_host_reset(
        |ctx| HostedNewDocument::new(ctx, DocumentOptions::default(), |options| NewDocumentDialog::new(Bind::bound(options))),
        &[("size", json!({ "width": 800, "height": 600 })), ("name", json!("Poster"))],
    );
    check_host_reset(
        |_| HostedExportAs::new("Poster", PICTURE, ExportOptions::default()),
        &[("format", json!("jpg")), ("transparency", json!(false))],
    );
}

const PICKED: Srgba = Srgba::rgb(1.0, 0.0, 1.0);

#[trial]
fn a_reset_drops_a_guide_layout_color_answer() {
    check_reset_drops_answer(|_| guide_layout(), |dialog| dialog.requests().answer_color(GUIDE_LAYOUT_COLOR_KEY, PICKED));
}

#[trial]
fn a_reset_drops_a_new_guide_color_answer() {
    check_reset_drops_answer(|_| new_guide(), |dialog| dialog.requests().answer_color(NEW_GUIDE_COLOR_KEY, PICKED));
}

#[trial]
fn a_reset_drops_a_new_document_background_answer() {
    check_reset_drops_answer(
        |ctx| HostedNewDocument::new(ctx, DocumentOptions::default(), |values| NewDocumentDialog::new(Bind::bound(values))),
        |dialog| dialog.set_color(BACKGROUND_COLOR_KEY, PICKED),
    );
}

#[trial]
fn a_reset_drops_a_properties_color_answer() {
    check_reset_drops_answer(
        |_| {
            HostedPropertiesDialog::new("properties", DialogFields::new(), |values| {
                let color = PropertyRow::field(Param::new("fill", "Fill", ParamKind::color(Some([1.0; 3]))));
                let tabs = vec![PropertiesTab::new("Appearance", vec![color])];
                PropertiesDialog::new("properties", "Properties", tabs, values)
            })
        },
        |dialog| dialog.answer_color("fill", PICKED),
    );
}

#[trial]
fn a_reset_drops_a_save_for_web_matte_answer() {
    check_reset_drops_answer(
        |_| HostedSaveForWeb::new("poster.psd", PICTURE, egui::load::SizedTexture::new(egui::TextureId::Managed(1), vec2(200.0, 100.0))),
        |dialog| dialog.answer_color(MATTE_COLOR_KEY, PICKED),
    );
}

fn parameter_answers(ctx: &Context) -> HostedParamDialog {
    let fields = DialogFields::from_pairs([
        ("sources.folder", FieldValue::Text("images".into())),
        ("sources.useFolder", FieldValue::Bool(true)),
        ("sources.folderFiles", FieldValue::List(vec![FieldValue::Text("images/opening.png".into())])),
    ]);
    HostedParamDialog::new(ctx, "answers", fields, |values| {
        let rows = vec![
            Param::new("fill", "Fill", ParamKind::color(Some([1.0; 3]))),
            Param::new("path", "Path", ParamKind::text("")).browse(PathKind::Folder),
            Param::files("sources", "Sources").folder_mode(true),
        ];
        ParamDialog::new("answers", "Answers", rows).values(Bind::bound(values))
    })
}

#[trial]
fn a_reset_drops_a_parameter_color_answer() {
    check_reset_drops_answer(parameter_answers, |dialog| dialog.answer_color("fill", PICKED));
}

#[trial]
fn a_reset_drops_a_parameter_path_answer() {
    check_reset_drops_answer(parameter_answers, |dialog| dialog.answer_path("path", "other".into()));
}

#[trial]
fn a_reset_drops_a_parameter_folder_listing() {
    check_reset_drops_answer(parameter_answers, |dialog| dialog.answer_listing("sources", vec!["images/added.png".into()]));
}

/// The Preview box of New Guide Layout is no part of the layout: it is nothing to reset, and a Reset leaves it off.
#[trial]
fn a_reset_of_the_host_leaves_the_preview_box_of_the_guide_layout() {
    let (host, ctx) = (RefCell::new(DialogHost::new()), Context::default());
    let id = host.borrow_mut().open(guide_layout());
    assert_eq!(listed(&host, id)["preview"], json!(true), "the box opens checked");
    assert_eq!(host.borrow_mut().set_json_field(&ctx, id, "preview", json!(false)), Ok(()));
    assert!(!host.borrow().can_reset_by_id(id), "the box alone is nothing to reset");

    assert_eq!(host.borrow_mut().set_json_field(&ctx, id, "centerColumns", json!(true)), Ok(()));
    assert!(host.borrow_mut().reset_by_id(&ctx, id), "the columns are reset");
    let restored = listed(&host, id);
    assert_eq!((&restored["centerColumns"], &restored["preview"]), (&json!(false), &json!(false)));
}

/// Text in a field that the value does not hold goes with a Reset. New Guide's OK waits while its Position says "far", and
/// takes the restored position.
#[trial]
fn a_reset_of_the_host_drops_the_text_typed_into_a_field() {
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let mut fixture = fixture(&host);
    let ctx = fixture.ctx().clone();
    let id = host.borrow_mut().open(new_guide());
    fixture.settle();
    let opened = listed(&host, id);
    assert_eq!(host.borrow_mut().set_json_field(&ctx, id, "orientation", json!("vertical")), Ok(()));
    let position = fixture.by_label("Position").expect("the Position field");
    fixture.click(&position).settle();
    fixture.key(Key::A, Modifiers::COMMAND).type_text("far");
    fixture.settle();
    assert!(!host.borrow_mut().confirm::<HostedNewGuideDialog>(&ctx), "OK waits for a text that is a position");

    assert!(host.borrow_mut().reset_by_id(&ctx, id), "the orientation is reset");
    fixture.settle();
    assert_eq!(listed(&host, id), opened, "the guide is the one the dialog opened with");
    assert!(host.borrow_mut().confirm::<HostedNewGuideDialog>(&ctx), "the field no longer holds the typed text");
    let guide = host.borrow_mut().take::<HostedNewGuideDialog>().and_then(DialogResult::ok).map(|guide| guide.position);
    assert_eq!(guide, Some(0.0), "OK answers the restored position");
}

/// Opens `make()` in a window of its own and types "far" into its first field, the number `label`. The host runs outside
/// the passes of that window. OK waits for the text, also once automation has set `field` to `value`. A Reset drops it.
fn drops_the_text_typed_in_its_window<D: StackDialog>(make: impl Fn(&Context) -> D, label: &str, field: &str, value: Value) {
    let case = std::any::type_name::<D>();
    let windows = Windows::new();
    let place = Rect::from_min_size(Pos2::new(100.0, 100.0), vec2(700.0, 500.0));
    windows.child_info(ViewportInfo { inner_rect: Some(place), outer_rect: Some(place), focused: Some(true), ..ViewportInfo::default() });
    let mut root = RootEnv::default();
    root.values.set(DialogPlacement::Viewport);
    windows.root_env(root);
    let (host, ctx) = (RefCell::new(DialogHost::new()), windows.ctx.clone());
    let id = host.borrow_mut().open(make(&ctx));
    // Sends `events` to the dialog's window and gives what they start time to end.
    let frames = |events: Vec<Event>| {
        let mut out = windows.frame(vec![], events, |ui| host.borrow_mut().run(ui));
        for _ in 0..6 {
            out = windows.frame(vec![], vec![], |ui| host.borrow_mut().run(ui));
        }
        out
    };

    let out = frames(vec![]);
    let (_, tree) = out.trees.iter().find(|(window, _)| *window != ViewportId::ROOT).expect("the dialog opens a window");
    assert_eq!(tree.name_of(tree.focused_key()), Some(label), "{case}: the window's first field has the focus");
    let opened = listed(&host, id);
    frames(vec![input::text("far")]);
    assert!(!host.borrow_mut().confirm_by_id(&ctx, id), "{case}: OK waits for a text that is a number");
    assert_eq!(host.borrow_mut().set_json_field(&ctx, id, field, value), Ok(()), "{case}: {field} is set beside the text");
    assert!(!host.borrow_mut().confirm_by_id(&ctx, id), "{case}: OK waits after the set of {field} too");

    assert!(host.borrow_mut().reset_by_id(&ctx, id), "{case}: {field} is reset");
    frames(vec![]);
    assert_eq!(listed(&host, id), opened, "{case}: the values are the ones the dialog opened with");
    assert!(host.borrow_mut().confirm_by_id(&ctx, id), "{case}: the window's field no longer holds the typed text");
}

/// A dialog in a window of its own has the same Reset, and the same wait for a text that is no value, as one in the
/// window of its host.
#[trial]
fn a_reset_of_the_host_drops_the_text_typed_in_a_window_of_the_dialogs_own() {
    drops_the_text_typed_in_its_window(|_| new_guide(), "Position", "orientation", json!("vertical"));
    let grid = |ctx: &Context| {
        HostedParamDialog::new(ctx, "grid", DialogFields::new(), |fields| {
            let params = vec![Param::number("columns", "Columns", 2.0, 1.0, 0), Param::number("rows", "Rows", 3.0, 1.0, 0)];
            ParamDialog::new("grid", "Grid", params).values(Bind::bound(fields))
        })
    };
    drops_the_text_typed_in_its_window(grid, "Columns", "rows", json!(5.0));
}

/// New Guide opens with the values it remembers in place of the app's, so those are the ones a Reset restores. Before the
/// first pass the dialog has not read them yet, and the set that comes first reads them.
#[trial]
fn a_reset_of_the_host_restores_the_guide_that_new_guide_remembers() {
    let remembering = || {
        HostedNewGuideDialog::new(NewGuideValues::default(), |values| {
            NewGuideDialog::new(guide_units(), values).remember(SaveKey::new("test.guide.reset"))
        })
    };
    for passes in [0, 4] {
        let host = Rc::new(RefCell::new(DialogHost::new()));
        let mut fixture = fixture(&host);
        let ctx = fixture.ctx().clone();
        let id = host.borrow_mut().open(remembering());
        assert_eq!(host.borrow_mut().set_json_field(&ctx, id, "orientation", json!("vertical")), Ok(()));
        assert!(host.borrow_mut().confirm::<HostedNewGuideDialog>(&ctx), "OK remembers the vertical guide");
        let guide = host.borrow_mut().take::<HostedNewGuideDialog>().and_then(DialogResult::ok).expect("OK accepts the guide");
        assert_eq!(guide.along, Axis::Y, "the accepted guide is vertical");

        let id = host.borrow_mut().open(remembering());
        fixture.idle(passes);
        let shown = listed(&host, id);
        assert!(host.borrow_mut().set_json_field(&ctx, id, "position", json!("far")).is_err(), "a text is no position");
        assert_eq!(listed(&host, id), shown, "after {passes} passes: the refused position leaves every field");
        assert_eq!(host.borrow_mut().set_json_field(&ctx, id, "position", json!(40.0)), Ok(()));
        assert!(host.borrow_mut().reset_by_id(&ctx, id), "after {passes} passes the position is reset");
        let restored = listed(&host, id);
        assert_eq!(
            (&restored["orientation"], &restored["position"]),
            (&json!("vertical"), &json!(0.0)),
            "after {passes} passes: the remembered guide, not the horizontal one the app gave"
        );
        fixture.idle(4);
        assert_eq!(listed(&host, id), restored, "after {passes} passes: the next ones keep it");
    }
}

/// Export As opens with the settings it remembers in place of the app's. Those are the ones a Reset of the host restores
/// and OK exports with, before the first pass too. A field set before that pass keeps its value, and a refused one leaves
/// every field as it was.
#[trial]
fn a_reset_of_the_host_restores_the_settings_that_export_as_remembers() {
    for passes in [0, 4] {
        let case = format!("after {passes} passes");
        let host = Rc::new(RefCell::new(DialogHost::new()));
        let mut fixture = fixture(&host);
        let ctx = fixture.ctx().clone();
        let open = || {
            let dialog = HostedExportAs::new("Poster", PICTURE, ExportOptions::default()).remember(SaveKey::new("test.export.reset"));
            host.borrow_mut().open(dialog)
        };
        let set = |id: DialogId, field: &str, value: Value| {
            assert_eq!(host.borrow_mut().set_json_field(&ctx, id, field, value), Ok(()), "{case}: {field} is taken");
        };
        let shown = |id: DialogId| {
            let fields = listed(&host, id);
            (fields["format"].clone(), fields["quality"].clone())
        };
        let export = |id: DialogId| {
            set(id, "path", json!("poster.jpg"));
            assert!(host.borrow_mut().confirm::<HostedExportAs>(&ctx), "{case}: with a path OK exports at once");
            host.borrow_mut().take::<HostedExportAs>().and_then(DialogResult::ok).expect("the exported settings")
        };
        let id = open();
        set(id, "format", json!("jpg"));
        set(id, "quality", json!(40));
        export(id).remember(&ctx);
        let remembered = (json!("jpg"), json!(40));

        let id = open();
        fixture.idle(passes);
        let opened = listed(&host, id);
        assert!(host.borrow_mut().set_json_field(&ctx, id, "format", json!(7)).is_err(), "{case}: a number is no format");
        let list = [("quality".to_owned(), json!(70)), ("format".to_owned(), json!(7))];
        assert!(host.borrow_mut().set_json_fields(&ctx, id, &list).is_err(), "{case}: nor in a list");
        assert_eq!(listed(&host, id), opened, "{case}: both refusals leave every field");
        assert!(host.borrow_mut().reset_by_id(&ctx, id), "{case}: Export As has a Reset");
        assert_eq!(shown(id), remembered, "{case}: the remembered settings, not the app's");
        assert!(!host.borrow().can_reset_by_id(id), "{case}: nothing is left to reset");
        let options = export(id).options;
        assert_eq!((options.format.as_str(), options.quality), ("jpg", 40), "{case}: OK exports with the remembered settings");
        fixture.idle(2);

        let id = open();
        fixture.idle(passes);
        set(id, "quality", json!(70));
        fixture.idle(4);
        assert_eq!(shown(id), (json!("jpg"), json!(70)), "{case}: the next passes keep the set quality over the remembered settings");
        assert!(host.borrow_mut().reset_by_id(&ctx, id), "{case}: the quality is reset");
        assert_eq!(shown(id), remembered, "{case}: the remembered settings are back");
    }
}

/// The host can reset a parameter dialog whose footer offers Reset, even when its values already match the target.
/// A read-only dialog or one with both Reset options off keeps its values.
#[trial]
fn a_reset_of_the_host_runs_on_a_parameter_dialog_that_shows_a_reset() {
    for (read_only, alt_resets, reset_button, target, has_reset, changes, columns) in [
        (false, true, false, 2.0, true, false, 2.0),
        (false, true, false, 5.0, true, true, 5.0),
        (true, true, false, 5.0, false, false, 2.0),
        (false, false, false, 5.0, false, false, 2.0),
        (false, false, true, 5.0, true, true, 5.0),
        (true, false, true, 5.0, false, false, 2.0),
    ] {
        let case = format!("read only {read_only}, Alt Reset {alt_resets}, Reset button {reset_button}, Reset to {target}");
        let (host, ctx) = (RefCell::new(DialogHost::new()), Context::default());
        let id = host.borrow_mut().open(HostedParamDialog::new(&ctx, "grid", DialogFields::new(), move |fields| {
            ParamDialog::new("grid", "Grid", vec![Param::number("columns", "Columns", 2.0, 1.0, 0)])
                .read_only(read_only)
                .alt_resets(alt_resets)
                .reset_button(reset_button)
                .reset_to(DialogFields::from_pairs([("columns", target)]))
                .values(Bind::bound(fields))
        }));
        assert_eq!(listed(&host, id)["columns"], json!(2.0), "{case}: the dialog opens with the default");
        assert_eq!(host.borrow().can_reset_by_id(id), changes, "{case}: whether a Reset changes the value");
        assert_eq!(host.borrow_mut().reset_by_id(&ctx, id), has_reset, "{case}: whether the dialog has a Reset");
        assert_eq!(listed(&host, id)["columns"], json!(columns), "{case}: the value after it");
    }
}

/// The Columns row, and the Added row once `more` is set.
fn growing_rows(more: &AtomicBool) -> (Param, Option<Param>) {
    let added = more.load(Ordering::Relaxed).then(|| Param::number("added", "Added", 7.0, 1.0, 0));
    (Param::number("columns", "Columns", 2.0, 1.0, 0), added)
}

/// Opens a parameter dialog with the rows of [`growing_rows`].
fn open_growing_params(host: &RefCell<DialogHost>, ctx: &Context, more: Arc<AtomicBool>) -> DialogId {
    host.borrow_mut().open(HostedParamDialog::new(ctx, "grid", DialogFields::new(), move |fields| {
        let (columns, added) = growing_rows(&more);
        let rows: Vec<Param> = std::iter::once(columns).chain(added).collect();
        ParamDialog::new("grid", "Grid", rows).values(Bind::bound(fields))
    }))
}

/// Opens a properties dialog with the rows of [`growing_rows`]; the Added row is in a tab that is not shown.
fn open_growing_properties(host: &RefCell<DialogHost>, _: &Context, more: Arc<AtomicBool>) -> DialogId {
    host.borrow_mut().open(HostedPropertiesDialog::new("properties", DialogFields::new(), move |values| {
        let (columns, added) = growing_rows(&more);
        let tabs = vec![
            PropertiesTab::new("Grid", vec![PropertyRow::field(columns)]),
            PropertiesTab::new("More", added.into_iter().map(PropertyRow::field).collect()),
        ];
        PropertiesDialog::new("properties", "Properties", tabs, values)
    }))
}

/// A row that the app adds to an open dialog opens with its default: it is nothing to reset, and a Reset restores the
/// default, also when another value was edited before the row came.
#[trial]
fn a_row_added_to_an_open_dialog_is_nothing_to_reset() {
    for (properties, passes, edited) in [(false, 0, false), (false, 6, true), (true, 0, true), (true, 6, false)] {
        let case = format!("properties {properties}, after {passes} passes, edited {edited}");
        let open = if properties { open_growing_properties } else { open_growing_params };
        let more = Arc::new(AtomicBool::new(false));
        let host = Rc::new(RefCell::new(DialogHost::new()));
        let mut fixture = fixture(&host);
        let ctx = fixture.ctx().clone();
        let id = open(&host, &ctx, Arc::clone(&more));
        fixture.idle(passes);
        let set = |key: &str, value: f64| host.borrow_mut().set_json_field(&ctx, id, key, json!(value));
        if edited {
            assert_eq!(set("columns", 3.0), Ok(()), "{case}: the columns are taken");
        }
        more.store(true, Ordering::Relaxed);
        fixture.idle(4);
        assert_eq!(listed(&host, id)["added"], json!(7.0), "{case}: the new row has its default");
        assert_eq!(host.borrow().can_reset_by_id(id), edited, "{case}: only the edit can be reset");

        assert_eq!(set("added", 9.0), Ok(()), "{case}: the new row is taken");
        assert!(host.borrow().can_reset_by_id(id), "{case}: the new row can be reset");
        assert!(host.borrow_mut().reset_by_id(&ctx, id), "{case}: the dialog has a Reset");
        fixture.idle(4);
        let restored = listed(&host, id);
        assert_eq!((&restored["columns"], &restored["added"]), (&json!(2.0), &json!(7.0)), "{case}: both rows have their defaults");
        assert!(!host.borrow().can_reset_by_id(id), "{case}: nothing is left to reset");
    }
}

/// A form on the host that edits a text. Its body keeps a count in its own memory beside it.
struct Counting {
    open: bool,
    text: String,
    reset: FormReset<String>,
    reset_ran: Arc<AtomicBool>,
    /// Whether the form reports the count as a kept edit.
    tells: bool,
}

/// What the body of [`Counting`] keeps.
#[derive(Clone, Default)]
struct Count(u32);

impl StackDialog for Counting {
    type Result = String;

    fn id(&self) -> DialogId {
        dialog_id("counting")
    }

    fn show(&mut self, ui: &mut Ui, _: &DialogStack) -> Option<DialogResult<String>> {
        let mut form = FormDialog::new("Counting", Bind::bound(&mut self.text))
            .opened(Bind::bound(&mut self.open))
            .hosted_reset(&mut self.reset)
            .on_reset(|cx| {
                *cx.memory::<Count>() = Count::default();
                self.reset_ran.store(true, Ordering::Relaxed);
            });
        if self.tells {
            form = form.kept_edited(|cx| cx.memory::<Count>().0 > 0);
        }
        let shown = form.show(ui, |ui, cx, text| {
            if text.is_empty() {
                text.push_str("Filled in");
            }
            if clicked(&Button::new("Add one").show(ui)) {
                cx.memory::<Count>().0 += 1;
            }
            let count = cx.memory::<Count>().0;
            Text::new(format!("Count {count}")).show(ui);
            true
        });
        match (shown.accepted, shown.closed) {
            (Some(text), _) => Some(DialogResult::Ok(text)),
            (None, Some(_)) => Some(DialogResult::Cancel),
            (None, None) => None,
        }
    }

    fn can_reset(&self) -> bool {
        self.reset.can_reset(&self.text)
    }

    fn reset(&mut self, ctx: &Context) -> bool {
        self.reset.reset(ctx, &mut self.text)
    }
}

/// The host sees the cleared count in the same pass as a footer Reset.
#[trial]
fn the_footer_reset_updates_the_host_in_the_same_pass() {
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let reset_ran = Arc::new(AtomicBool::new(false));
    let id = host.borrow_mut().open(Counting {
        open: true,
        text: String::new(),
        reset: FormReset::default(),
        reset_ran: Arc::clone(&reset_ran),
        tells: true,
    });
    let notes = Rc::new(RefCell::new(Vec::new()));
    let shown = Rc::clone(&host);
    let noted = Rc::clone(&notes);
    let mut fixture = Fixture::new(move |ui| {
        let mut host = shown.borrow_mut();
        host.run(ui);
        if reset_ran.swap(false, Ordering::Relaxed) {
            noted.borrow_mut().push(host.can_reset_by_id(id));
        }
    });
    fixture.room(vec2(1400.0, 1000.0));
    fixture.settle();
    let add = fixture.by_label("Add one").expect("the body's button");
    fixture.click(&add).settle();
    assert!(host.borrow().can_reset_by_id(id), "the count can be reset");
    fixture.hold(Modifiers::ALT).idle(2);
    let reset = fixture.by_label("Reset").expect("Alt turns Cancel into Reset");
    fixture.click(&reset).settle();
    assert_eq!(notes.borrow().as_slice(), [false], "the host has nothing to reset as soon as the footer Reset runs");
}

/// The pass after a Reset of the host clears the count whether or not the form reports it as an edit. A measuring run
/// leaves the Reset to the real run. The value the first pass fills in is the opening one.
#[trial]
fn the_pass_after_a_reset_of_the_host_restores_what_the_body_keeps() {
    for (measured, tells) in [(false, false), (false, true), (true, false), (true, true)] {
        let case = format!("measured {measured}, reports the count {tells}");
        let host = Rc::new(RefCell::new(DialogHost::new()));
        let mut fixture = if measured { measured_fixture(&host) } else { fixture(&host) };
        let ctx = fixture.ctx().clone();
        let id = host.borrow_mut().open(Counting {
            open: true,
            text: String::new(),
            reset: FormReset::default(),
            reset_ran: Arc::new(AtomicBool::new(false)),
            tells,
        });
        assert!(!host.borrow_mut().reset_by_id(&ctx, id), "{case}: before the first pass there is no opening value");
        fixture.settle();
        assert!(!host.borrow().can_reset_by_id(id), "{case}: the text the first pass filled in is the opening one");

        let add = fixture.by_label("Add one").expect("the body's button");
        fixture.click(&add).settle();
        assert!(painted(&fixture, "Count 1"), "{case}: the body keeps the press");
        assert_eq!(host.borrow().can_reset_by_id(id), tells, "{case}: only the reported count enables Reset");
        assert!(host.borrow_mut().reset_by_id(&ctx, id), "{case}: Reset takes it back");
        assert!(!host.borrow().can_reset_by_id(id), "{case}: nothing is left to reset before the next pass");
        fixture.settle();
        assert!(painted(&fixture, "Count 0"), "{case}: the next pass restored the count");
        assert!(!host.borrow().can_reset_by_id(id), "{case}: and nothing is left to reset after it");
        assert_eq!(host.borrow().get_by_id::<Counting>(id).map(|dialog| dialog.text.as_str()), Some("Filled in"));
    }
}
