//! Export As over the assets of a document (its artboards, storytold/photocraft#18695): a tick box per asset named by
//! the asset's name, Select All, each ticked asset answered at its own size and proportions, and the same list through
//! automation. A dialog without a list keeps its one-file shape.

use craft_behavior::PixelSize;
use craft_ui::contract::Bind;
use craft_ui::dialog::{DialogHost, DialogResult};
use craft_ui::patterns::form_dialogs::{ExportAsDialog, ExportAsResult, ExportAsset, ExportOptions, ExportSize, HostedExportAs};
use craft_ui::runtime::requests::{HostAnswer, PathKind, PathRequest};
use craft_ui::testing::{Fixture, check_host_reset, trial};
use egui::{Modifiers, Vec2};
use serde_json::{Value, json};
use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;

/// The document: two artboards side by side.
const DOCUMENT: PixelSize = PixelSize::new(1600, 900);
/// The first artboard: wider than tall.
const WIDE: PixelSize = PixelSize::new(1200, 800);
/// The second artboard: taller than wide.
const TALL: PixelSize = PixelSize::new(400, 900);

pub(super) fn artboards() -> Vec<ExportAsset> {
    vec![ExportAsset::new("a1", "Artboard 1", WIDE), ExportAsset::new("a2", "Artboard 2", TALL)]
}

/// A fixture that runs `host` every pass, in a room large enough for the dialog and its list.
fn fixture(host: &Rc<RefCell<DialogHost>>) -> Fixture {
    let shown = Rc::clone(host);
    let mut fixture = Fixture::new(move |ui| shown.borrow_mut().run(ui));
    fixture.room(Vec2::new(1400.0, 1000.0));
    fixture
}

/// The ids of the ticked assets of the open dialog, in the list's order.
fn ticked(host: &Rc<RefCell<DialogHost>>) -> Vec<String> {
    let host = host.borrow();
    let dialog = host.get::<HostedExportAs>().expect("Export As is open");
    dialog.asset_list().iter().filter(|asset| asset.export).map(|asset| asset.id.clone()).collect()
}

/// Presses Export, answers the save request it files with a path, and returns the request and the answer.
fn export(host: &Rc<RefCell<DialogHost>>, fixture: &mut Fixture) -> (PathRequest, ExportAsResult) {
    let button = fixture.by_label("Export…").expect("the Export button");
    fixture.click(&button).idle(4);
    let request = host.borrow_mut().get_mut::<HostedExportAs>().and_then(HostedExportAs::pick_path).expect("Export asks where to write");
    if let Some(dialog) = host.borrow_mut().get_mut::<HostedExportAs>() {
        dialog.answer_path(request.key.clone(), PathBuf::from("/tmp/out"));
    }
    fixture.idle(6);
    let result = host.borrow_mut().take::<HostedExportAs>().and_then(DialogResult::ok).expect("the answered path finishes the dialog");
    (request, result)
}

/// The ids and output sizes of the assets an answer writes.
fn written(result: &ExportAsResult) -> Vec<(String, PixelSize)> {
    result.assets.iter().map(|asset| (asset.id.clone(), asset.size)).collect()
}

/// Whether `a` and `b` have the same proportions.
fn same_shape(a: PixelSize, b: PixelSize) -> bool {
    u64::from(a.width) * u64::from(b.height) == u64::from(a.height) * u64::from(b.width)
}

/// Each artboard has a tick box named by its name; with both ticked, Export asks for a folder and answers both, each
/// at its own size and shape rather than the document's.
#[trial]
fn each_artboard_is_listed_by_name_and_answered_at_its_own_size() {
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let mut fixture = fixture(&host);
    host.borrow_mut().open(HostedExportAs::new("Poster", DOCUMENT, ExportOptions::default()).assets(artboards()));
    fixture.idle(10);
    for name in ["Select All", "Artboard 1", "Artboard 2"] {
        assert!(fixture.by_label(name).is_some(), "{name} has a tick box");
    }

    let (request, result) = export(&host, &mut fixture);
    assert!(matches!(request.kind, PathKind::Folder), "two artboards ask for a folder");
    assert_eq!(written(&result), [("a1".to_owned(), WIDE), ("a2".to_owned(), TALL)], "each artboard at its own size");
    for asset in &result.assets {
        assert!(!same_shape(asset.size, DOCUMENT), "{} is not stretched to the document's shape", asset.id);
        let sizes: Vec<PixelSize> = asset.outputs.iter().map(|output| output.size).collect();
        assert_eq!(sizes, [asset.size], "{} writes one file at its size", asset.id);
    }
}

/// An unticked artboard is left out of the answer, and a single ticked artboard asks for a file, not a folder.
#[trial]
fn an_unticked_artboard_is_not_written_and_one_artboard_asks_for_a_file() {
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let mut fixture = fixture(&host);
    host.borrow_mut().open(HostedExportAs::new("Poster", DOCUMENT, ExportOptions::default()).assets(artboards()));
    fixture.idle(10);
    let second = fixture.by_label("Artboard 2").expect("the second artboard's tick box");
    fixture.click(&second).idle(4);
    assert_eq!(ticked(&host), ["a1"], "the click unticks the second artboard only");

    let (request, result) = export(&host, &mut fixture);
    assert!(!matches!(request.kind, PathKind::Folder), "one artboard asks for a file");
    assert_eq!(request.file_name.as_deref(), Some("Poster.png"), "the file is named");
    assert_eq!(written(&result), [("a1".to_owned(), WIDE)], "only the ticked artboard is written");
}

/// With no artboard ticked Export is disabled, says why, and automation's OK is refused; Select All ticks every
/// artboard, a second press unticks them all, and a press while only some are ticked ticks the rest.
#[trial]
fn select_all_ticks_every_artboard_and_export_waits_while_none_is_ticked() {
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let mut fixture = fixture(&host);
    let unticked = artboards().into_iter().map(|asset| asset.export(false)).collect();
    host.borrow_mut().open(HostedExportAs::new("Poster", DOCUMENT, ExportOptions::default()).assets(unticked));
    fixture.idle(10);
    let button = fixture.by_label("Export…").expect("the Export button");
    assert!(fixture.tree().is_disabled_key(button.node), "Export is disabled while no artboard is ticked");
    let texts: Vec<String> = fixture.texts().iter().map(|painted| painted.text.clone()).collect();
    assert!(texts.iter().any(|text| text == "Select at least one asset to export"), "the dialog says why: {texts:?}");
    let ctx = fixture.ctx().clone();
    assert!(!host.borrow_mut().confirm::<HostedExportAs>(&ctx), "automation's OK is refused too");
    assert!(host.borrow_mut().get_mut::<HostedExportAs>().and_then(HostedExportAs::pick_path).is_none(), "no save dialog is asked for");

    let press_all = |fixture: &mut Fixture| {
        let all = fixture.by_label("Select All").expect("the Select All tick box");
        fixture.click(&all).idle(4);
    };
    press_all(&mut fixture);
    assert_eq!(ticked(&host), ["a1", "a2"], "Select All ticks every artboard");
    let button = fixture.by_label("Export…").expect("the Export button");
    assert!(!fixture.tree().is_disabled_key(button.node), "Export is enabled again");
    press_all(&mut fixture);
    assert!(ticked(&host).is_empty(), "a second press unticks every artboard");

    let first = fixture.by_label("Artboard 1").expect("the first artboard's tick box");
    fixture.click(&first).idle(4);
    assert_eq!(ticked(&host), ["a1"]);
    press_all(&mut fixture);
    assert_eq!(ticked(&host), ["a1", "a2"], "a press while only some are ticked ticks the rest");
}

/// A size in pixels made for the document applies to each artboard as the same scale: each keeps its own proportions
/// instead of being written at the typed pixels.
#[trial]
fn a_pixel_size_scales_each_artboard_by_the_same_factor() {
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let mut fixture = fixture(&host);
    let mut options = ExportOptions::default();
    // Half the document's width and height.
    options.size = ExportSize::pixels(800, 450);
    host.borrow_mut().open(HostedExportAs::new("Poster", DOCUMENT, options).assets(artboards()));
    fixture.idle(10);

    let (_, result) = export(&host, &mut fixture);
    assert_eq!(result.size, PixelSize::new(800, 450), "the document's own size is the typed one");
    assert_eq!(written(&result), [("a1".to_owned(), PixelSize::new(600, 400)), ("a2".to_owned(), PixelSize::new(200, 450))], "half of each");
    for (asset, own) in result.assets.iter().zip([WIDE, TALL]) {
        assert!(same_shape(asset.size, own), "{} keeps its proportions", asset.id);
    }
}

/// Automation lists the ticked artboards' ids as `assets`, sets them by id, refuses an id the list does not have or a
/// value that is not a list of ids, refuses OK with none ticked, and answers the ones it set.
#[trial]
fn automation_lists_and_sets_the_ticked_artboards() {
    let ctx = egui::Context::default();
    let mut host = DialogHost::new();
    let id = host.open(HostedExportAs::new("Poster", DOCUMENT, ExportOptions::default()).assets(artboards()));
    let listed = |host: &DialogHost| {
        host.open_dialogs().into_iter().find(|open| open.id == id).and_then(|open| open.fields).and_then(|fields| fields.get("assets").cloned())
    };
    assert_eq!(listed(&host), Some(json!(["a1", "a2"])), "both artboards open ticked");

    assert_eq!(host.set_json_field(&ctx, id, "assets", json!(["a2"])), Ok(()));
    assert_eq!(listed(&host), Some(json!(["a2"])), "the set list is listed");
    for refused in [json!(["a3"]), json!(["a2", "a3"]), json!("a2"), Value::Null] {
        assert!(host.set_json_field(&ctx, id, "assets", refused.clone()).is_err(), "{refused} is refused");
    }
    assert_eq!(listed(&host), Some(json!(["a2"])), "a refused value changes nothing");

    assert_eq!(host.set_json_field(&ctx, id, "path", json!("/tmp/out")), Ok(()));
    assert_eq!(host.set_json_field(&ctx, id, "assets", json!([])), Ok(()));
    assert!(!host.confirm::<HostedExportAs>(&ctx), "OK with no artboard ticked is refused");
    assert_eq!(host.set_json_field(&ctx, id, "assets", json!(["a2"])), Ok(()));
    assert!(host.confirm::<HostedExportAs>(&ctx), "OK with an artboard ticked answers");
    let result = host.take::<HostedExportAs>().and_then(DialogResult::ok).expect("answered");
    assert_eq!(written(&result), [("a2".to_owned(), TALL)], "the artboard automation ticked");
}

/// A list whose last field is refused leaves the ticked artboards, the options and the empty path as they were.
#[trial]
fn a_refused_list_leaves_the_ticked_artboards_and_the_path() {
    let ctx = egui::Context::default();
    let mut host = DialogHost::new();
    let id = host.open(HostedExportAs::new("Poster", DOCUMENT, ExportOptions::default()).assets(artboards()));
    let listed = |host: &DialogHost| host.open_dialogs().into_iter().find(|open| open.id == id).and_then(|open| open.fields).expect("fields");
    let before = listed(&host);
    assert_eq!(before.get("path"), Some(&Value::Null), "the dialog opens without a path");
    let list = [("assets", json!(["a2"])), ("format", json!("jpg")), ("path", json!("/tmp/out")), ("noSuchField", json!(1))];
    let list = list.map(|(field, value)| (field.to_owned(), value));
    assert!(host.set_json_fields(&ctx, id, &list).is_err(), "the unknown field refuses the list");
    assert_eq!(listed(&host), before);
}

/// A dialog given no artboards draws no list, lists no `assets` field and refuses one, and answers no assets: the
/// document's one file, as before.
#[trial]
fn a_dialog_without_artboards_lists_none_and_answers_none() {
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let mut fixture = fixture(&host);
    host.borrow_mut().open(HostedExportAs::new("Poster", DOCUMENT, ExportOptions::default()));
    fixture.idle(10);
    assert!(fixture.by_label("Select All").is_none(), "no list without artboards");
    let ctx = fixture.ctx().clone();
    let id = host.borrow().open_dialogs().first().map(|open| open.id).expect("open");
    let fields = host.borrow().open_dialogs().into_iter().find_map(|open| open.fields).unwrap_or(Value::Null);
    assert!(fields.get("assets").is_none(), "no assets field: {fields}");
    assert!(host.borrow_mut().set_json_field(&ctx, id, "assets", json!(["a1"])).is_err(), "and none to set");

    let (request, result) = export(&host, &mut fixture);
    assert!(!matches!(request.kind, PathKind::Folder), "one file");
    assert!(result.assets.is_empty(), "no assets in the answer");
    let sizes: Vec<PixelSize> = result.outputs.iter().map(|output| output.size).collect();
    assert_eq!(sizes, [DOCUMENT], "the document's file at its size");
}

/// Without a folder to write, several ticked artboards refuse Export as several Scale All rows do, with a note, and one
/// ticked artboard still asks for a file.
#[trial]
fn several_artboards_need_a_folder_the_build_cannot_write() {
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let mut fixture = fixture(&host);
    host.borrow_mut().open(HostedExportAs::new("Poster", DOCUMENT, ExportOptions::default()).assets(artboards()).folder_export(false));
    fixture.idle(10);
    let button = fixture.by_label("Export…").expect("the Export button");
    assert!(fixture.tree().is_disabled_key(button.node), "Export is disabled for two artboards");
    let ctx = fixture.ctx().clone();
    assert!(!host.borrow_mut().confirm::<HostedExportAs>(&ctx), "automation's OK is refused too");
    assert!(host.borrow_mut().get_mut::<HostedExportAs>().and_then(HostedExportAs::pick_path).is_none(), "no save dialog is asked for");

    let second = fixture.by_label("Artboard 2").expect("the second artboard's tick box");
    fixture.click(&second).idle(4);
    let (request, result) = export(&host, &mut fixture);
    assert!(!matches!(request.kind, PathKind::Folder), "one artboard asks for a file");
    assert_eq!(written(&result), [("a1".to_owned(), WIDE)]);
}

/// The ticks stay as they were while the save dialog Export asked for is open: automation's change is refused.
#[trial]
fn the_ticks_cannot_change_while_the_save_dialog_is_open() {
    let ctx = egui::Context::default();
    let mut host = DialogHost::new();
    let id = host.open(HostedExportAs::new("Poster", DOCUMENT, ExportOptions::default()).assets(artboards()));
    assert!(!host.confirm::<HostedExportAs>(&ctx), "Export files the save request and waits");
    assert!(host.set_json_field(&ctx, id, "assets", json!(["a2"])).is_err(), "the ticks stay while the request is out");
    assert_eq!(host.get::<HostedExportAs>().map(|dialog| dialog.asset_list().iter().filter(|asset| asset.export).count()), Some(2));
}

/// Reset is enabled when only the ticks changed, and puts the opening ticks back.
#[trial]
fn reset_restores_the_ticks_when_only_the_ticks_changed() {
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let mut fixture = fixture(&host);
    host.borrow_mut().open(HostedExportAs::new("Poster", DOCUMENT, ExportOptions::default()).assets(artboards()));
    fixture.idle(10);
    let second = fixture.by_label("Artboard 2").expect("the second artboard's tick box");
    fixture.click(&second).idle(4);
    assert_eq!(ticked(&host), ["a1"], "the click unticks the second artboard");

    fixture.hold(Modifiers::ALT).idle(2);
    let reset = fixture.by_label("Reset").expect("Alt turns Cancel into Reset");
    assert!(!fixture.tree().is_disabled_key(reset.node), "Reset is enabled by the changed tick alone");
    fixture.click(&reset).idle(4);
    fixture.hold(Modifiers::NONE).idle(4);
    assert_eq!(ticked(&host), ["a1", "a2"], "Reset ticks the artboard again");
}

/// A scale that fits the document but takes a larger artboard past the pixel limit holds that artboard's side to the
/// limit rather than writing it at 100 percent.
#[trial]
fn a_scale_over_the_limit_for_an_artboard_is_held_to_the_limit() {
    let mut options = ExportOptions::default();
    options.size = ExportSize::Scale(500.0);
    let huge = PixelSize::new(100_000, 10);
    let size = options.asset_output_size(PixelSize::new(1000, 1000), huge);
    assert!(size.width > huge.width, "the chosen scale still enlarges the artboard: {size:?}");
    assert!(size.width <= 300_000, "and is held to the pixel limit: {size:?}");
}

/// Presses Export and takes the save request it files, leaving the save dialog open.
pub(super) fn press_export(host: &Rc<RefCell<DialogHost>>, fixture: &mut Fixture) -> PathRequest {
    let button = fixture.by_label("Export…").expect("the Export button");
    fixture.click(&button).idle(4);
    host.borrow_mut().get_mut::<HostedExportAs>().and_then(HostedExportAs::pick_path).expect("Export asks where to write")
}

/// While the save dialog is open, Alt leaves Cancel in the footer and the ticks stay as the request was filed for: one
/// ticked artboard asked for a file, and the answer writes that one artboard to it, not the two Reset would tick.
#[trial]
fn reset_keeps_the_ticks_while_the_save_dialog_is_open() {
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let mut fixture = fixture(&host);
    host.borrow_mut().open(HostedExportAs::new("Poster", DOCUMENT, ExportOptions::default()).assets(artboards()));
    fixture.idle(10);
    let second = fixture.by_label("Artboard 2").expect("the second artboard's tick box");
    fixture.click(&second).idle(4);
    let request = press_export(&host, &mut fixture);
    assert!(!matches!(request.kind, PathKind::Folder), "one artboard asks for a file");

    fixture.hold(Modifiers::ALT).idle(2);
    assert!(fixture.by_label("Reset").is_none(), "Alt offers no Reset while the save dialog is open");
    assert!(fixture.by_label("Cancel").is_some(), "Alt leaves Cancel in the footer");
    fixture.hold(Modifiers::NONE).idle(4);
    assert_eq!(ticked(&host), ["a1"], "the ticks stay as the request was filed for");

    if let Some(dialog) = host.borrow_mut().get_mut::<HostedExportAs>() {
        dialog.answer_path(request.key.clone(), PathBuf::from("/tmp/out.png"));
    }
    fixture.idle(6);
    let result = host.borrow_mut().take::<HostedExportAs>().and_then(DialogResult::ok).expect("the answered path finishes the dialog");
    assert_eq!(written(&result), [("a1".to_owned(), WIDE)], "the file holds the one artboard it was asked for");
}

/// The host's Reset restores the opening ticks. While the save request is out, and from its answer to the pass that takes
/// it, there is nothing to reset: the ticks stay as the request was filed for. A canceled request ends that.
#[trial]
fn a_reset_of_the_host_leaves_the_ticks_to_the_save_request() {
    let poster = |_: &egui::Context| HostedExportAs::new("Poster", DOCUMENT, ExportOptions::default()).assets(artboards());
    check_host_reset(poster, &[("assets", json!(["a1"]))]);

    let host = Rc::new(RefCell::new(DialogHost::new()));
    let mut fixture = fixture(&host);
    let ctx = fixture.ctx().clone();
    let id = host.borrow_mut().open(poster(&ctx));
    fixture.idle(10);
    assert_eq!(host.borrow_mut().set_json_field(&ctx, id, "assets", json!(["a1"])), Ok(()));
    fixture.idle(4);
    let keeps_the_ticks = |when: &str| {
        assert!(!host.borrow().can_reset_by_id(id), "{when}: there is nothing to reset");
        assert!(!host.borrow_mut().reset_by_id(&ctx, id), "{when}: Reset restores nothing");
        assert_eq!(ticked(&host), ["a1"], "{when}: the ticks stay");
    };
    assert!(!matches!(press_export(&host, &mut fixture).kind, PathKind::Folder), "one artboard asks for a file");
    keeps_the_ticks("while the request is out");
    host.borrow_mut().get_mut::<HostedExportAs>().expect("the dialog is open").cancel_requests();
    fixture.idle(4);
    assert!(host.borrow().can_reset_by_id(id), "the canceled request leaves the tick to reset");

    let request = press_export(&host, &mut fixture);
    host.borrow_mut().get_mut::<HostedExportAs>().expect("the dialog is open").answer_path(request.key.clone(), PathBuf::from("/tmp/out.png"));
    keeps_the_ticks("until a pass takes the answer");
    fixture.idle(6);
    let result = host.borrow_mut().take::<HostedExportAs>().and_then(DialogResult::ok).expect("the answered path finishes the dialog");
    assert_eq!(written(&result), [("a1".to_owned(), WIDE)], "the file holds the one artboard it was asked for");
}

/// Between the host's answer and the pass that takes it, automation cannot change the ticks: the path answers the
/// artboards it was asked for.
#[trial]
fn the_ticks_cannot_change_between_the_answer_and_its_use() {
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let mut fixture = fixture(&host);
    let id = host.borrow_mut().open(HostedExportAs::new("Poster", DOCUMENT, ExportOptions::default()).assets(artboards()));
    fixture.idle(10);
    let second = fixture.by_label("Artboard 2").expect("the second artboard's tick box");
    fixture.click(&second).idle(4);
    let request = press_export(&host, &mut fixture);
    if let Some(dialog) = host.borrow_mut().get_mut::<HostedExportAs>() {
        dialog.answer_path(request.key.clone(), PathBuf::from("/tmp/out.png"));
    }
    let ctx = fixture.ctx().clone();
    assert!(host.borrow_mut().set_json_field(&ctx, id, "assets", json!(["a1", "a2"])).is_err(), "the ticks stay until the answer is used");
    fixture.idle(6);
    let result = host.borrow_mut().take::<HostedExportAs>().and_then(DialogResult::ok).expect("the answered path finishes the dialog");
    assert_eq!(written(&result), [("a1".to_owned(), WIDE)], "the file holds the one artboard it was asked for");
}

/// Automation's OK files the save request for the ticks it set, with no pass in between; the dialog's own pass then
/// uses the host's answer for those ticks instead of dropping it as made for the ticks shown before.
#[trial]
fn automation_ok_answers_the_ticks_it_set() {
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let mut fixture = fixture(&host);
    let id = host.borrow_mut().open(HostedExportAs::new("Poster", DOCUMENT, ExportOptions::default()).assets(artboards()));
    fixture.idle(10);
    let ctx = fixture.ctx().clone();
    assert_eq!(host.borrow_mut().set_json_field(&ctx, id, "assets", json!(["a2"])), Ok(()));
    assert!(!host.borrow_mut().confirm::<HostedExportAs>(&ctx), "OK files the save request and waits");
    let request = host.borrow_mut().get_mut::<HostedExportAs>().and_then(HostedExportAs::pick_path).expect("OK asks where to write");
    if let Some(dialog) = host.borrow_mut().get_mut::<HostedExportAs>() {
        dialog.answer_path(request.key.clone(), PathBuf::from("/tmp/out.png"));
    }
    fixture.idle(6);
    let result = host.borrow_mut().take::<HostedExportAs>().and_then(DialogResult::ok).expect("the answered path finishes the dialog");
    assert_eq!(written(&result), [("a2".to_owned(), TALL)], "the artboard automation ticked");
}

/// What a host of the plain dialog keeps between passes.
#[derive(Default)]
struct Plain {
    options: ExportOptions,
    assets: Vec<ExportAsset>,
    saving: bool,
    answers: Vec<HostAnswer>,
    request: Option<PathRequest>,
    result: Option<ExportAsResult>,
}

/// A host that changes the bound list while its save dialog is open gets its answer dropped: the path was chosen for
/// an artboard, and is not used for the document the empty list now means. The dialog stays open for a fresh Export.
#[trial]
fn an_answer_for_a_list_the_host_changed_is_dropped() {
    let state = Rc::new(RefCell::new(Plain { assets: artboards().into_iter().take(1).collect(), ..Plain::default() }));
    let shown = Rc::clone(&state);
    let mut fixture = Fixture::new(move |ui| {
        let mut state = shown.borrow_mut();
        let state = &mut *state;
        let mut out = ExportAsDialog::new("Poster", DOCUMENT, Bind::bound(&mut state.options))
            .assets(Bind::bound(&mut state.assets))
            .saving(state.saving)
            .answers(std::mem::take(&mut state.answers))
            .show(ui);
        if let Some(request) = out.requests.take_path() {
            state.request = Some(request);
        }
        if out.result.is_some() {
            state.result = out.result;
        }
    });
    fixture.room(Vec2::new(1400.0, 1000.0)).idle(10);
    let button = fixture.by_label("Export…").expect("the Export button");
    fixture.click(&button).idle(4);
    let request = state.borrow_mut().request.take().expect("Export asks where to write");
    assert!(!matches!(request.kind, PathKind::Folder), "one artboard asks for a file");
    state.borrow_mut().saving = true;
    fixture.idle(4);

    {
        let mut state = state.borrow_mut();
        state.assets.clear();
        state.saving = false;
        state.answers.push(HostAnswer::Path { key: request.key.clone(), path: PathBuf::from("/tmp/out.png") });
    }
    fixture.idle(6);
    assert!(state.borrow().result.is_none(), "the path chosen for the artboard is not used for the document");
    assert!(fixture.by_label("Export…").is_some(), "the dialog stays open");
}

/// The format's size limit warns about the ticked artboards, which are written, and not about the document, which is
/// not: a large artboard of a small document warns, a small artboard of a large document does not.
#[trial]
fn the_format_size_limit_warns_about_the_ticked_artboards() {
    let limit_shown = |document: PixelSize, artboard: PixelSize| {
        let host = Rc::new(RefCell::new(DialogHost::new()));
        let mut fixture = fixture(&host);
        let mut options = ExportOptions::default();
        options.format = "ico".to_owned();
        host.borrow_mut().open(HostedExportAs::new("Icon", document, options).assets(vec![ExportAsset::new("a1", "Artboard 1", artboard)]));
        fixture.idle(10);
        fixture.texts().iter().any(|painted| painted.text.starts_with("ICO is limited"))
    };
    assert!(limit_shown(PixelSize::new(100, 100), PixelSize::new(512, 512)), "an artboard past the limit warns");
    assert!(!limit_shown(PixelSize::new(512, 512), PixelSize::new(200, 200)), "a document past the limit with a small artboard does not");
}
