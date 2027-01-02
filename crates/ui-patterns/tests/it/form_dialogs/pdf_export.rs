//! The hosted Save PDF dialog on a `DialogHost`: the fields automation lists and sets, Alt-Reset, and the Summary text.

use craft_pdf::settings::{Compatibility, PdfPreset, PdfSettings, Standard, builtin_preset, default_preset_name};
use craft_ui::contract::Role;
use craft_ui::dialog::{DialogHost, DialogId};
use craft_ui::patterns::form_dialogs::{HostedPdfExport, PdfExportAnswer, PdfExportMode, PdfExportWords, PdfPresetEvent, PdfSection, differences};
use craft_ui::patterns::presets::{PresetError, PresetWords};
use craft_ui::runtime::env::Label;
use craft_ui::testing::focus::AccessActionKind;
use craft_ui::testing::{Fixture, trial};
use egui::{Context, Key, Modifiers, Rect, Vec2};
use serde_json::{Value, json};
use std::cell::RefCell;
use std::rc::Rc;

/// A saved preset that differs from the defaults in its version and its trim marks.
pub(super) fn mine() -> PdfPreset {
    let mut settings = PdfSettings { compatibility: Compatibility::Pdf15, ..PdfSettings::default() };
    settings.marks.trim = true;
    PdfPreset { name: "Mine".to_owned(), description: String::new(), settings }
}

/// A saved preset `name` with the settings of [`mine`].
fn named(name: &str) -> PdfPreset {
    PdfPreset { name: name.to_owned(), ..mine() }
}

/// A dialog that opens on `Mine` with its settings, over four artboards.
pub(super) fn dialog() -> HostedPdfExport {
    HostedPdfExport::new("VectorCraft", mine().settings).saved_presets(vec![mine()]).preset("Mine").artboard_count(4)
}

#[trial]
fn the_narrow_export_dialog_shows_its_sections_in_a_select() {
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let shown = Rc::clone(&host);
    let mut fixture = Fixture::new(move |ui| shown.borrow_mut().run(ui));
    fixture.window(Vec2::new(420.0, 900.0));
    host.borrow_mut().open(dialog());
    fixture.settle();

    let words = PdfExportWords::default();
    let select = fixture.by_label(words.sections.as_str()).expect("the section picker shows");
    assert_eq!(fixture.tree().role_of(select.node), Some(Role::COMBO_BOX));
    for section in PdfSection::ALL.into_iter().filter(|section| *section != PdfSection::General) {
        let title = section.title(&words).as_str();
        assert!(fixture.by_label(title).is_none(), "{title} waits in the select's menu");
    }
    assert!(fixture.by_label(words.require_open_password.as_str()).is_none(), "the Security controls are hidden");

    fixture.click(&select).settle();
    let security = fixture.by_label(words.section_security.as_str()).expect("the menu shows Security");
    fixture.click(&security).settle();
    assert!(fixture.by_label(words.require_open_password.as_str()).is_some(), "the Security controls show after the pick");
}

/// The listed value of `field` of the open dialog.
pub(super) fn listed(host: &DialogHost, id: DialogId, field: &str) -> Value {
    let fields = host.open_dialogs().into_iter().find(|open| open.id == id).and_then(|open| open.fields).unwrap_or(Value::Null);
    fields.pointer(&format!("/{}", field.replace('.', "/"))).cloned().unwrap_or(Value::Null)
}

/// Writes `value` to `field` of the open dialog `id`.
pub(super) fn write_field(host: &mut DialogHost, ctx: &Context, id: DialogId, field: &str, value: Value) -> Result<(), String> {
    host.set_json_field(ctx, id, field, value)
}

#[trial]
fn the_hosted_dialog_takes_the_automation_fields() {
    let ctx = Context::default();
    let mut host = DialogHost::new();
    let id = host.open(dialog());
    for name in ["section", "preset", "artboards", "range", "bleedLinked", "marks", "compression"] {
        assert_ne!(listed(&host, id, name), Value::Null, "{name} is listed");
    }
    let set = |host: &mut DialogHost, field: &str, value: Value| write_field(host, &ctx, id, field, value);

    // The preset applies a listed name and refuses an unknown one.
    assert!(set(&mut host, "preset", json!("No such preset")).is_err());
    assert_eq!(listed(&host, id, "preset"), json!("Mine"));
    assert_eq!(set(&mut host, "marks.trim", json!(false)), Ok(()));
    assert_eq!(listed(&host, id, "marks.trim"), json!(false));
    assert_eq!(set(&mut host, "preset", json!("Mine")), Ok(()));
    assert_eq!(listed(&host, id, "marks.trim"), json!(true), "the preset's settings are back");

    // A nested write reaches the setting; an unknown step is refused.
    assert_eq!(set(&mut host, "marks.weight", json!(2.5)), Ok(()));
    assert_eq!(listed(&host, id, "marks.weight"), json!(2.5));
    assert!(set(&mut host, "marks.noSuchSetting", json!(1)).is_err());

    // A write to the bleed reads the link from the sides: a non-bool is refused and `true` evens the four sides.
    assert_eq!(set(&mut host, "bleed.useDocument", json!(false)), Ok(()));
    assert_eq!(set(&mut host, "bleed.top", json!(3.0)), Ok(()));
    assert_eq!(listed(&host, id, "bleedLinked"), json!(false));
    assert!(set(&mut host, "bleedLinked", json!("yes")).is_err());
    assert_eq!(set(&mut host, "bleedLinked", json!(true)), Ok(()));
    assert_eq!(listed(&host, id, "bleed.right"), json!(3.0));
    assert_eq!(listed(&host, id, "bleedLinked"), json!(true));
}

/// Automation names a preset in any letter case, with spaces around it, and the app's default preset as `default`. The
/// dialog then has the preset's listed name and its settings. An exact name finds its own preset, with and without spaces
/// around it, also beside one whose name differs only in its letter case or in such spaces, and when the preset is named
/// `Default`.
#[trial]
fn automation_names_a_preset_in_any_letter_case() {
    let mut twin = named("mine");
    twin.settings.marks.trim = false;
    let default = builtin_preset("default", "VectorCraft").expect("the app's default preset");
    let cases = [
        ("Mine", mine()),
        ("mine", twin.clone()),
        (" mine ", twin.clone()),
        (" MINE ", mine()),
        ("épreuve", named("Épreuve")),
        ("Épreuve ", named("Épreuve ")),
        (" Épreuve", named("Épreuve")),
        ("Default", named("Default")),
        (" Default ", named("Default")),
        ("default", default.clone()),
        (" default ", default.clone()),
        (default.name.as_str(), default.clone()),
    ];
    for (typed, expected) in cases {
        let ctx = Context::default();
        let mut host = DialogHost::new();
        let id = host.open(dialog().saved_presets(vec![mine(), twin.clone(), named("Épreuve"), named("Épreuve "), named("Default")]));
        assert_eq!(write_field(&mut host, &ctx, id, "compatibility", json!("1.3")), Ok(()), "{typed:?}");
        assert_eq!(write_field(&mut host, &ctx, id, "preset", json!(typed)), Ok(()), "{typed:?}");
        assert_eq!(listed(&host, id, "preset"), json!(expected.name), "{typed:?}");
        let pdf = host.get_mut_by_id::<HostedPdfExport>(id).expect("open");
        assert_eq!(pdf.settings(), &expected.settings, "{typed:?}");
    }
}

#[trial]
fn the_hosted_dialog_takes_the_artboards_and_refuses_what_a_standard_disables() {
    let ctx = Context::default();
    let mut host = DialogHost::new();
    let id = host.open(dialog());
    let set = |host: &mut DialogHost, field: &str, value: Value| write_field(host, &ctx, id, field, value);

    // The artboards and the range.
    assert!(set(&mut host, "artboards", json!("everything")).is_err());
    assert_eq!(set(&mut host, "artboards", json!("range")), Ok(()));
    assert_eq!(set(&mut host, "range", json!("1-2")), Ok(()));
    assert_eq!(listed(&host, id, "artboards"), json!("range"));
    assert_eq!(listed(&host, id, "range"), json!("1-2"));
    assert_eq!(set(&mut host, "section", json!("security")), Ok(()));
    assert_eq!(listed(&host, id, "section"), json!("security"));

    // A write to a setting a standard disables is inactive and changes nothing; the standard moves the version.
    assert_eq!(set(&mut host, "standard", json!("pdfX3")), Ok(()));
    assert_eq!(listed(&host, id, "compatibility"), json!(Standard::PdfX3.version().id()));
    for field in ["longPagesInPoints", "output.profiles"] {
        let before = listed(&host, id, field);
        let refused = set(&mut host, field, json!(false)).expect_err(field);
        assert!(refused.contains("takes no input"), "{field}: {refused}");
        assert_eq!(listed(&host, id, field), before, "{field} is unchanged");
    }
}

/// Automation sets the two passwords the settings never serialise, as typing them does, never lists them, keeps them
/// through writes to the other settings, and is refused them under a standard, as the rows are.
#[trial]
fn the_hosted_dialog_takes_the_passwords_and_never_lists_them() {
    let ctx = Context::default();
    let mut host = DialogHost::new();
    let id = host.open(dialog());
    let set = |host: &mut DialogHost, field: &str, value: Value| write_field(host, &ctx, id, field, value);
    assert_eq!(set(&mut host, "security.openPassword", json!("open")), Ok(()));
    assert_eq!(set(&mut host, "security.permissionsPassword", json!("own")), Ok(()));
    assert!(set(&mut host, "security.openPassword", json!(7)).is_err(), "a password is text");
    assert_eq!(set(&mut host, "security.copy", json!(false)), Ok(()));
    let security = host.get_mut_by_id::<HostedPdfExport>(id).expect("open").settings().security.clone();
    assert_eq!((security.open_password.as_str(), security.permissions_password.as_str()), ("open", "own"), "kept through another write");
    assert_eq!(listed(&host, id, "security.openPassword"), Value::Null, "a password is never listed");
    assert_eq!(set(&mut host, "standard", json!("pdfX3")), Ok(()));
    assert!(set(&mut host, "security.openPassword", json!("other")).is_err(), "a standard takes no password");
}

/// An app that writes tagged PDFs gets a check box for them, which OK's answer follows. A version or standard whose files
/// have no tags turns it off and takes no input for it, and a later version offers it again.
#[trial]
fn an_app_that_writes_tags_offers_them_where_the_file_can_have_them() {
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let id = host.borrow_mut().open(dialog().tagging(true));
    let shown = Rc::clone(&host);
    let mut fixture = Fixture::new(move |ui| shown.borrow_mut().run(ui));
    fixture.room(Vec2::new(1400.0, 1000.0));
    fixture.idle(10);
    let label = PdfExportWords::default().tagged;
    let row = fixture.by_label(label.as_str()).expect("the check box");
    fixture.click(&row).idle(2);
    assert_eq!(listed(&host.borrow(), id, "tagged"), json!(true), "a click asks for tags");
    assert!(host.borrow_mut().get_mut::<HostedPdfExport>().expect("open").settings().tagged);

    let set = |field: &str, value: Value| write_field(&mut host.borrow_mut(), fixture.ctx(), id, field, value);
    for (field, without, with) in [("compatibility", "1.3", "1.4"), ("standard", "pdfX1a", "pdfX4"), ("standard", "pdfX3", "none")] {
        assert_eq!(set("tagged", json!(true)), Ok(()), "before {without}");
        assert_eq!(set(field, json!(without)), Ok(()));
        assert_eq!(listed(&host.borrow(), id, "tagged"), json!(false), "{without} turns the tags off");
        assert!(set("tagged", json!(true)).is_err(), "{without} takes no tags");
        assert_eq!(set(field, json!(with)), Ok(()));
        if with == "none" {
            // The version stays the 1.3 that PDF/X-3 set.
            assert_eq!(set("compatibility", json!("1.7")), Ok(()));
        }
        assert_eq!(set("tagged", json!(true)), Ok(()), "{with} takes tags");
    }
}

/// An app that doesn't write tags has no check box for them, and automation neither lists nor sets them.
#[trial]
fn an_app_that_writes_no_tags_offers_none() {
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let id = host.borrow_mut().open(dialog());
    let shown = Rc::clone(&host);
    let mut fixture = Fixture::new(move |ui| shown.borrow_mut().run(ui));
    fixture.room(Vec2::new(1400.0, 1000.0));
    fixture.idle(10);
    assert!(fixture.by_label(PdfExportWords::default().tagged.as_str()).is_none());
    assert_eq!(listed(&host.borrow(), id, "tagged"), Value::Null);
    assert!(write_field(&mut host.borrow_mut(), fixture.ctx(), id, "tagged", json!(true)).is_err());
}

/// The fields of a list, in the order they are set.
fn batch(fields: &[(&str, Value)]) -> Vec<(String, Value)> {
    fields.iter().map(|(field, value)| ((*field).to_owned(), value.clone())).collect()
}

/// A list whose last field is refused leaves the settings edited over the preset, the passwords, the chosen preset, the
/// bleed link, the custom flattener options, the artboards, the section and the editor's draft as they were; the same list
/// without that field applies.
#[trial]
fn a_refused_list_leaves_the_settings_edited_over_the_preset() {
    let ctx = Context::default();
    let mut host = DialogHost::new();
    let other = PdfPreset { name: "Other".to_owned(), description: String::new(), settings: PdfSettings::default() };
    let id = host.open(dialog().saved_presets(vec![mine(), other]).mode(PdfExportMode::PresetEditor));
    let edits = [
        ("marks.weight", json!(2.5)),
        ("security.openPassword", json!("open")),
        ("security.permissionsPassword", json!("own")),
        ("bleedLinked", json!(false)),
    ];
    assert_eq!(host.set_json_fields(&ctx, id, &batch(&edits)), Ok(()));
    host.get_mut_by_id::<HostedPdfExport>(id).expect("open").set_custom_flattener(true);
    let state = |host: &mut DialogHost| {
        let dialog = host.get_mut_by_id::<HostedPdfExport>(id).expect("open");
        let filled = (dialog.settings().clone(), dialog.custom_flattener());
        (filled, ["bleedLinked", "preset", "section", "artboards", "range", "name", "description"].map(|field| listed(host, id, field)))
    };
    let before = state(&mut host);

    let mut list = batch(&[
        ("preset", json!("Other")),
        ("section", json!("security")),
        ("artboards", json!("range")),
        ("range", json!("2")),
        ("name", json!("Fresh")),
        ("description", json!("New")),
        ("noSuchField", json!(1)),
    ]);
    assert!(host.set_json_fields(&ctx, id, &list).is_err(), "the unknown field refuses the list");
    assert_eq!(state(&mut host), before, "the refused list changes nothing");

    list.pop();
    assert_eq!(host.set_json_fields(&ctx, id, &list), Ok(()), "every other field is taken");
    for (field, value) in &list {
        assert_eq!(listed(&host, id, field), *value, "{field}");
    }
    assert_eq!(host.get_mut_by_id::<HostedPdfExport>(id).expect("open").settings(), &PdfSettings::default(), "the preset's settings");
}

/// A preset the list no longer has stays the chosen one after a refused list, though no value could choose it again.
#[trial]
fn a_refused_list_keeps_a_chosen_preset_that_is_no_longer_listed() {
    let ctx = Context::default();
    let mut host = DialogHost::new();
    let id = host.open(dialog().preset("Gone"));
    assert!(host.set_json_fields(&ctx, id, &batch(&[("preset", json!("Mine")), ("noSuchField", json!(1))])).is_err());
    assert_eq!(listed(&host, id, "preset"), json!("Gone"));
}

/// A password check box checked with no password typed yet stays checked through a refused list that sets a preset,
/// which clears the boxes.
#[trial]
fn a_refused_list_keeps_a_password_box_checked() {
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let id = host.borrow_mut().open(dialog());
    let shown = Rc::clone(&host);
    let mut fixture = Fixture::new(move |ui| shown.borrow_mut().run(ui));
    fixture.room(Vec2::new(1400.0, 1000.0));
    let ctx = fixture.ctx().clone();
    assert_eq!(write_field(&mut host.borrow_mut(), &ctx, id, "section", json!("security")), Ok(()));
    fixture.idle(10);
    let label = PdfExportWords::default().require_open_password;
    let checked = |fixture: &Fixture| {
        let target = fixture.by_label(label.as_str()).expect("the Security section shows the box");
        fixture.tree().toggled_of(target.node)
    };
    let target = fixture.by_label(label.as_str()).expect("the Security section shows the box");
    fixture.click(&target).idle(4);
    let on = checked(&fixture);
    assert_eq!(on, Some(true.into()), "the click checks the box");

    let mut list = batch(&[("preset", json!("Mine")), ("noSuchField", json!(1))]);
    assert!(host.borrow_mut().set_json_fields(&ctx, id, &list).is_err());
    fixture.idle(4);
    assert_eq!(checked(&fixture), on, "the refused list leaves the box checked");

    list.pop();
    assert_eq!(host.borrow_mut().set_json_fields(&ctx, id, &list), Ok(()));
    fixture.idle(4);
    assert_eq!(checked(&fixture), Some(false.into()), "the preset clears it");
}

/// OK files the settings for the app, which takes them once while the dialog waits for its answer.
#[trial]
fn ok_files_the_settings_once_for_the_app() {
    let ctx = Context::default();
    let mut host = DialogHost::new();
    let id = host.open(dialog());
    host.confirm_by_id(&ctx, id);
    let pdf = host.get_mut_by_id::<HostedPdfExport>(id).expect("the dialog stays open for the app's answer");
    let filed = pdf.take_ok().expect("OK filed an answer");
    assert_eq!(filed.result.options, mine().settings, "with the dialog's settings");
    assert!(pdf.take_ok().is_none(), "handed out once");
}

/// In the preset editor, OK by automation files nothing for an empty name or one the app's check refuses, as the
/// footer's OK is off then.
#[trial]
fn ok_in_the_preset_editor_files_nothing_for_a_refused_name() {
    let ctx = Context::default();
    let mut host = DialogHost::new();
    let editor = dialog().mode(PdfExportMode::PresetEditor).check_name(|name| (name == "Mine").then_some(PresetError::NameTaken));
    let id = host.open(editor);
    for (name, files) in [("", false), ("Mine", false), ("Fresh", true)] {
        assert_eq!(write_field(&mut host, &ctx, id, "name", json!(name)), Ok(()), "{name}");
        host.confirm_by_id(&ctx, id);
        let filed = host.get_mut_by_id::<HostedPdfExport>(id).expect("open").take_ok();
        assert_eq!(filed.is_some(), files, "{name:?}");
    }
}

/// New… and Rename… of the preset row refuse a name that finds a preset already: a listed preset's, and `default`, which
/// names the app's default preset, in any letter case. The prompt shows why, no event is filed and the chosen preset
/// stays. Another name is filed and becomes the chosen one.
#[trial]
fn the_preset_row_refuses_a_name_that_finds_a_preset() {
    let words = PresetWords::default();
    let (taken, invalid) = (words.name_taken.as_str(), words.name_invalid.as_str());
    let cases =
        [("press quality", Some(taken)), ("vectorcraft default", Some(taken)), ("épreuve", Some(taken)), ("Default", Some(invalid)), ("Fresh", None)];
    for rename in [false, true] {
        for (typed, refusal) in cases {
            let case = format!("{typed:?}, rename: {rename}");
            let host = Rc::new(RefCell::new(DialogHost::new()));
            let id = host.borrow_mut().open(dialog().saved_presets(vec![mine(), named("Épreuve")]));
            let shown = Rc::clone(&host);
            let mut fixture = Fixture::new(move |ui| shown.borrow_mut().run(ui));
            fixture.window(Vec2::new(1400.0, 1000.0));
            fixture.settle();
            if rename {
                let picker = fixture.by_label(PdfExportWords::default().preset.as_str()).expect("the preset list");
                fixture.access(AccessActionKind::Focus, &picker).settle();
                fixture.key(Key::F2, Modifiers::NONE).settle();
            } else {
                let new = fixture.by_label("New…").expect("the button after the preset list");
                fixture.click(&new).settle();
            }
            fixture.type_text(typed).settle();
            fixture.key(Key::Enter, Modifiers::NONE).settle();

            let painted: Vec<_> = [taken, invalid].into_iter().filter(|why| fixture.texts().iter().any(|run| run.text == *why)).collect();
            assert_eq!(painted, Vec::from_iter(refusal), "{case}");
            let events = host.borrow_mut().get_mut_by_id::<HostedPdfExport>(id).expect("open").take_preset_events();
            let filed = match events.as_slice() {
                [PdfPresetEvent::Saved(preset)] if !rename => Some(preset.name.as_str()),
                [PdfPresetEvent::Renamed { from, to, .. }] if rename && from == "Mine" => Some(to.as_str()),
                [] => None,
                other => panic!("{case}: {other:?}"),
            };
            assert_eq!(filed, refusal.is_none().then_some(typed), "{case}");
            assert_eq!(listed(&host.borrow(), id, "preset"), json!(filed.unwrap_or("Mine")), "{case}");
        }
    }
}

#[trial]
fn reset_restores_the_chosen_preset_and_keeps_the_artboards() {
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let id = host.borrow_mut().open(dialog());
    let shown = Rc::clone(&host);
    let mut fixture = Fixture::new(move |ui| shown.borrow_mut().run(ui));
    fixture.room(Vec2::new(1400.0, 1000.0));
    fixture.idle(10);
    let edit = |host: &Rc<RefCell<DialogHost>>, ctx: &Context| {
        let mut host = host.borrow_mut();
        for (field, value) in [("marks.trim", json!(false)), ("range", json!("2")), ("artboards", json!("range")), ("section", json!("security"))] {
            assert_eq!(host.set_json_field(ctx, id, field, value), Ok(()), "{field}");
        }
    };
    edit(&host, fixture.ctx());
    fixture.idle(4);
    assert!(!host.borrow_mut().get_mut::<HostedPdfExport>().expect("open").settings().marks.trim);

    fixture.hold(Modifiers::ALT).idle(2);
    let reset = fixture.by_label("Reset").expect("Alt turns Cancel into Reset");
    fixture.click(&reset).idle(4);
    {
        let mut host = host.borrow_mut();
        let dialog = host.get_mut::<HostedPdfExport>().expect("Reset keeps the dialog open");
        assert_eq!(dialog.settings(), &mine().settings, "the chosen preset's settings are back");
    }
    assert_eq!(listed(&host.borrow(), id, "artboards"), json!("range"));
    assert_eq!(listed(&host.borrow(), id, "range"), json!("2"));
    assert_eq!(listed(&host.borrow(), id, "section"), json!("security"));

    // With the chosen preset gone from the list, Reset leaves the settings as they are.
    host.borrow_mut().get_mut::<HostedPdfExport>().expect("open").set_saved_presets(Vec::new());
    edit(&host, fixture.ctx());
    fixture.idle(4);
    let reset = fixture.by_label("Reset").expect("Reset while Alt is held");
    fixture.click(&reset).idle(4);
    let mut host = host.borrow_mut();
    assert!(!host.get_mut::<HostedPdfExport>().expect("open").settings().marks.trim, "an unlisted preset restores nothing");
}

/// Custom flattener options mark the chosen preset as modified, as a changed setting does, and turning them off shows
/// the preset's name again.
#[trial]
fn custom_flattener_options_mark_the_preset_as_modified() {
    let host = Rc::new(RefCell::new(DialogHost::new()));
    host.borrow_mut().open(dialog());
    let shown = Rc::clone(&host);
    let mut fixture = Fixture::new(move |ui| shown.borrow_mut().run(ui));
    fixture.room(Vec2::new(1400.0, 1000.0));
    fixture.idle(10);
    let painted = |fixture: &Fixture, text: &str| fixture.texts().iter().any(|run| run.text == text);
    assert!(painted(&fixture, "Mine") && !painted(&fixture, "Mine (modified)"), "the preset as it opens: {:?}", fixture.texts());

    let custom = |host: &Rc<RefCell<DialogHost>>, on: bool| host.borrow_mut().get_mut::<HostedPdfExport>().expect("open").set_custom_flattener(on);
    custom(&host, true);
    fixture.idle(4);
    assert!(painted(&fixture, "Mine (modified)"), "custom flattener options: {:?}", fixture.texts());
    custom(&host, false);
    fixture.idle(4);
    assert!(painted(&fixture, "Mine") && !painted(&fixture, "Mine (modified)"), "without them: {:?}", fixture.texts());
}

/// Advanced's note that the preset flattens transparency shows where the file has none (PDF 1.3, PDF/X-1a, PDF/X-3)
/// and the Flattener preset takes input, not where the file keeps transparency.
#[trial]
fn the_flattener_note_shows_only_where_the_file_is_flattened() {
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let id = host.borrow_mut().open(dialog());
    let shown = Rc::clone(&host);
    let mut fixture = Fixture::new(move |ui| shown.borrow_mut().run(ui));
    fixture.room(Vec2::new(1400.0, 1000.0));
    fixture.idle(10);
    assert_eq!(write_field(&mut host.borrow_mut(), fixture.ctx(), id, "section", json!("advanced")), Ok(()));
    let note = "PDF 1.3 files have no transparency: the preset flattens it.";
    for (standard, compatibility) in [("none", "1.7"), ("pdfX4", "1.6"), ("none", "1.3"), ("pdfX1a", "1.3"), ("pdfX3", "1.3")] {
        for (field, value) in [("standard", standard), ("compatibility", compatibility)] {
            assert_eq!(write_field(&mut host.borrow_mut(), fixture.ctx(), id, field, json!(value)), Ok(()), "{field} {value}");
        }
        fixture.idle(4);
        let flattens = host.borrow_mut().get_mut::<HostedPdfExport>().expect("open").settings().pdf13();
        let noted = fixture.texts().iter().any(|run| run.text == note);
        assert_eq!(noted, flattens, "{standard} at {compatibility}: {:?}", fixture.texts());
    }
}

/// Security warns, beside the passwords, that PDF 1.3's 40-bit encryption does not protect the file: once a password
/// is set at PDF 1.3, with the same words as the Summary's warning, and not without a password or at a later version.
#[trial]
fn security_warns_beside_the_passwords_that_pdf_1_3_encryption_is_weak() {
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let id = host.borrow_mut().open(dialog());
    let shown = Rc::clone(&host);
    let mut fixture = Fixture::new(move |ui| shown.borrow_mut().run(ui));
    fixture.room(Vec2::new(1400.0, 1000.0));
    fixture.idle(10);
    assert_eq!(write_field(&mut host.borrow_mut(), fixture.ctx(), id, "section", json!("security")), Ok(()));
    // The Summary's wording of craft-pdf's warning for a password at PDF 1.3.
    let mut weak = PdfSettings { compatibility: Compatibility::Pdf13, ..PdfSettings::default() };
    weak.security.open_password = "open".to_owned();
    let words = PdfExportWords::default();
    let line = weak.warnings(&()).iter().find(|warning| warning.id == "weakKey").map(|warning| words.warning_text(warning)).expect("craft-pdf warns");
    for (compatibility, password, warned) in [("1.3", "", false), ("1.3", "open", true), ("1.6", "open", false), ("1.7", "open", false)] {
        for (field, value) in [("compatibility", compatibility), ("security.openPassword", password)] {
            assert_eq!(write_field(&mut host.borrow_mut(), fixture.ctx(), id, field, json!(value)), Ok(()), "{field} {value}");
        }
        fixture.idle(4);
        let texts = fixture.texts();
        let noted = texts.iter().any(|run| run.text == line);
        assert_eq!(noted, warned, "{compatibility} with {password:?}: {texts:?}");
    }
}

/// The rows over the section list share one label column, and so do a section's rows in all its groups: the captions
/// end at one edge, where the controls start.
#[trial]
fn the_rows_of_a_section_share_one_label_column() {
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let id = host.borrow_mut().open(dialog());
    let shown = Rc::clone(&host);
    let mut fixture = Fixture::new(move |ui| shown.borrow_mut().run(ui));
    fixture.room(Vec2::new(1400.0, 1000.0));
    fixture.idle(10);
    let sections: [(&str, &[&str]); 4] = [
        ("general", &["Preset", "Standard", "Compatibility"]),
        ("output", &["Color conversion", "Destination", "Output intent profile", "Registry name"]),
        ("advanced", &["Subset fonts below", "Overprint", "Flattener preset"]),
        ("security", &["Open password", "Permissions password", "Printing allowed"]),
    ];
    for (section, captions) in sections {
        assert_eq!(write_field(&mut host.borrow_mut(), fixture.ctx(), id, "section", json!(section)), Ok(()));
        fixture.idle(6);
        let end = |name: &str| {
            let run = fixture.texts().iter().find(|run| run.text.trim_end_matches(':') == name).map(|run| run.rect.max.x);
            run.unwrap_or_else(|| panic!("{section}: the caption {name:?} is painted: {:?}", fixture.texts()))
        };
        let first = end(captions[0]);
        for name in &captions[1..] {
            assert!((end(name) - first).abs() <= 1.0, "{section}: {name:?} ends at {}, {:?} at {first}", end(name), captions[0]);
        }
    }
}

/// The same dialog frame and footer remain in place while its pages change.
#[trial]
fn the_pdf_dialog_keeps_its_size_across_sections() {
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let id = host.borrow_mut().open(dialog());
    let shown = Rc::clone(&host);
    let mut fixture = Fixture::new(move |ui| shown.borrow_mut().run(ui));
    for room in [Vec2::new(1400.0, 1000.0), Vec2::new(960.0, 460.0)] {
        fixture.window(room).idle(10);
        let rect = |fixture: &Fixture| {
            craft_ui::testing::snapshot::layer_rects(fixture.ctx())
                .into_iter()
                .max_by(|a, b| a.area().total_cmp(&b.area()))
                .expect("the dialog is shown")
        };
        let initial = rect(&fixture);
        for section in ["compression", "marks", "output", "advanced", "security", "summary", "general"] {
            assert_eq!(write_field(&mut host.borrow_mut(), fixture.ctx(), id, "section", json!(section)), Ok(()));
            fixture.idle(8);
            assert_eq!(rect(&fixture), initial, "{section} in a {room:?} viewport");
            let screen = Rect::from_min_size(egui::Pos2::ZERO, room);
            for label in ["Save PDF", "Cancel"] {
                let button = fixture.by_label(label).unwrap_or_else(|| panic!("{label} is present"));
                assert!(screen.contains_rect(button.rect), "{section}: {label} at {:?} is reachable in {room:?}", button.rect);
            }
        }
    }
}

/// "of characters used" reads on from the subset field, on its line.
#[trial]
fn the_subset_fields_suffix_stands_after_the_field() {
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let id = host.borrow_mut().open(dialog());
    let shown = Rc::clone(&host);
    let mut fixture = Fixture::new(move |ui| shown.borrow_mut().run(ui));
    fixture.room(Vec2::new(1400.0, 1000.0));
    fixture.idle(10);
    assert_eq!(write_field(&mut host.borrow_mut(), fixture.ctx(), id, "section", json!("advanced")), Ok(()));
    fixture.idle(6);
    let field = fixture.by_label("Subset fonts below").expect("the subset field").rect;
    let suffix = fixture.texts().iter().find(|run| run.text == "of characters used").map(|run| run.rect).expect("the suffix is painted");
    assert!(suffix.min.x >= field.max.x, "the suffix starts after the field: {suffix:?} {field:?}");
    assert!((suffix.center().y - field.center().y).abs() <= 3.0, "on its line: {suffix:?} {field:?}");
}

/// Save Summary… stays where it is when the host's warnings change, and a press held while they change still saves the
/// Summary, with the warnings it then shows.
#[trial]
fn save_summary_keeps_its_place_when_the_warnings_change() {
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let id = host.borrow_mut().open(dialog());
    let shown = Rc::clone(&host);
    let mut fixture = Fixture::new(move |ui| shown.borrow_mut().run(ui));
    fixture.room(Vec2::new(1400.0, 1000.0));
    fixture.idle(10);
    assert_eq!(write_field(&mut host.borrow_mut(), fixture.ctx(), id, "section", json!("summary")), Ok(()));
    let warn = |warnings: &[String]| host.borrow_mut().get_mut::<HostedPdfExport>().expect("open").set_host_warnings(warnings.to_vec());
    let saved = || host.borrow_mut().get_mut::<HostedPdfExport>().expect("open").take_save_summary();

    let checking = vec!["Checking the document".to_owned()];
    let several: Vec<String> = (1..=3).map(|at| format!("Image {at} has a low resolution")).collect();
    // More than the section has room for, so it scrolls.
    let many: Vec<String> = (1..=60).map(|at| format!("Image {at} has a low resolution")).collect();
    let none = Vec::new();
    for (before, after) in [(&checking, &several), (&checking, &many), (&many, &checking), (&several, &none), (&none, &several)] {
        let change = format!("{} warnings, then {}", before.len(), after.len());
        warn(before);
        fixture.idle(6);
        let button = fixture.by_label("Save Summary…").expect("the button");
        fixture.press(&button);
        warn(after);
        fixture.idle(6);
        let now = fixture.by_label("Save Summary…").expect("the button");
        assert_eq!(now.rect, button.rect, "{change}");
        assert_eq!(saved(), None, "{change}: nothing is saved before the release");
        fixture.release(&button).idle(1);
        let text = saved().unwrap_or_else(|| panic!("{change}: the click saves the summary"));
        let warned: Vec<&str> = text.lines().filter(|line| before.iter().chain(after).any(|warning| warning == line)).collect();
        assert_eq!(warned, *after, "{change}: the saved warnings are the shown ones");
    }
}

#[trial]
fn summary_text_writes_lf_whatever_the_values_hold() {
    let mut settings = PdfSettings::default();
    settings.output.output_condition = "first\r\nsecond\rthird".to_owned();
    let text = HostedPdfExport::new("VectorCraft", settings).summary_text(&PdfExportWords::default());
    assert!(!text.contains('\r'), "no CR in {text:?}");
    assert!(text.ends_with('\n') && !text.ends_with("\n\n"), "one final LF in {text:?}");
    assert!(text.contains("first\nsecond\nthird"), "{text:?}");
}

/// Dialogs over the saved preset `Mine`, each with the lines its Summary has under "Differences from the preset".
fn summary_cases(words: &PdfExportWords) -> Vec<(&'static str, HostedPdfExport, Vec<String>)> {
    const APP: &str = "VectorCraft";
    let over = |settings: &PdfSettings| HostedPdfExport::new(APP, settings.clone()).saved_presets(vec![mine()]).preset("Mine");
    let matches = |preset: &str| vec![words.summary_matches.fill(&[("preset", preset)])];
    let preset = mine().settings;
    let default = builtin_preset(&default_preset_name(APP), APP).expect("the app's default preset").settings;
    let mut edited = preset.clone();
    edited.marks.trim = false;
    edited.long_pages_in_points = !edited.long_pages_in_points;
    let mut locked = preset.clone();
    locked.security.open_password = "open".to_owned();
    let mut custom = over(&preset);
    custom.set_custom_flattener(true);
    // The line of another flattener preset, with the custom options in its place.
    let named = PdfSettings { flattener_preset: "Named".to_owned(), ..preset.clone() };
    let custom_lines = differences(words, &named, &preset).iter().map(|line| line.replace("Named", words.custom_flattener.as_str())).collect();
    vec![
        ("the preset's settings", over(&preset), matches("Mine")),
        ("two changed options", over(&edited), differences(words, &edited, &preset)),
        ("a password, which no preset holds", over(&locked), matches("Mine")),
        ("custom flattener options", custom, custom_lines),
        ("a preset that is not listed", over(&default).preset("Gone"), matches(&words.preset_default.fill(&[("app", APP)]))),
        ("the preset editor", over(&preset).mode(PdfExportMode::PresetEditor), differences(words, &preset, &default)),
    ]
}

/// The Summary's text has the section's three headings, in its order, with their lines under them and an empty line
/// between two groups. A group with nothing to list says so.
#[trial]
fn the_summary_text_has_a_heading_over_each_group() {
    let words = PdfExportWords::default();
    let low = ["Image 1 has a low resolution".to_owned(), "Image 2 has a low resolution".to_owned()];
    for (case, mut dialog, changed) in summary_cases(&words) {
        for host_warnings in [Vec::new(), low.to_vec()] {
            dialog.set_host_warnings(host_warnings.clone());
            let settings = dialog.settings();
            let encryption = settings.encryption().map_or(words.no_encryption.as_str(), |encryption| encryption.label());
            let options =
                [(&words.standard, words.none.as_str()), (&words.compatibility, settings.compatibility.label()), (&words.encryption, encryption)]
                    .map(|(setting, value)| words.difference.fill(&[("setting", setting.as_str()), ("value", value)]));
            let mut warnings: Vec<String> = settings.warnings(&()).iter().map(|warning| words.warning_text(warning)).collect();
            warnings.extend(host_warnings);
            if warnings.is_empty() {
                warnings.push(words.no_warnings.as_str().to_owned());
            }
            let expected = format!(
                "{}\n{}\n\n{}\n{}\n\n{}\n{}\n",
                words.options.as_str(),
                options.join("\n"),
                words.summary_changes.as_str(),
                changed.join("\n"),
                words.summary_warnings.as_str(),
                warnings.join("\n")
            );
            assert_eq!(dialog.summary_text(&words), expected, "{case}");
        }
    }
}

/// Save Summary… saves the text that automation reads, and the section shows its headings and its differences.
#[trial]
fn the_button_saves_the_summary_that_the_section_shows() {
    let words = PdfExportWords::default();
    for (case, dialog, changed) in summary_cases(&words) {
        let host = Rc::new(RefCell::new(DialogHost::new()));
        let id = host.borrow_mut().open(dialog);
        let shown = Rc::clone(&host);
        let mut fixture = Fixture::new(move |ui| shown.borrow_mut().run(ui));
        fixture.window(Vec2::new(1400.0, 1000.0));
        assert_eq!(write_field(&mut host.borrow_mut(), fixture.ctx(), id, "section", json!("summary")), Ok(()), "{case}");
        fixture.settle();
        let painted: Vec<&str> = fixture.texts().iter().map(|run| run.text.as_str()).collect();
        let headings = [&words.options, &words.summary_changes, &words.summary_warnings].map(|heading| heading.as_str());
        for line in headings.into_iter().chain(changed.iter().map(String::as_str)) {
            assert!(painted.contains(&line), "{case}: {line:?} is shown: {painted:?}");
        }
        let button = fixture.by_label(words.save_summary.as_str()).expect("the button");
        fixture.click(&button).settle();
        let mut host = host.borrow_mut();
        let dialog = host.get_mut_by_id::<HostedPdfExport>(id).expect("the dialog stays open");
        let saved = dialog.take_save_summary();
        assert_eq!(saved, Some(dialog.summary_text(&words)), "{case}");
    }
}

/// The names of one flattener preset are one option: its id, its listed name in any letter case, and for High Resolution
/// an empty name. Another one is listed in the section that has its row, in the words of the list.
#[trial]
fn the_summary_compares_flattener_presets_by_what_they_name() {
    let words = PdfExportWords { flatten_medium: Label::from("Middle"), ..PdfExportWords::default() };
    let named = |name: &str| PdfSettings { flattener_preset: name.to_owned(), ..PdfSettings::default() };
    for (preset, name) in [("", "High Resolution"), ("High Resolution", "high"), ("medium", "medium resolution"), ("LOW", "Low Resolution")] {
        assert_eq!(differences(&words, &named(name), &named(preset)), Vec::<String>::new(), "{preset:?} and {name:?}");
    }
    let setting = [&words.section_advanced, &words.path_separator, &words.flattener_preset].map(|word| word.as_str()).concat();
    for (name, value) in [("medium", "Middle"), ("Mine", "Mine")] {
        let line = words.difference.fill(&[("setting", setting.as_str()), ("value", value)]);
        assert_eq!(differences(&words, &named(name), &named("")), [line], "{name}");
    }
}

/// The JSON pointers of the values in `fields`, without the groups that hold them.
fn value_paths(fields: &Value, at: &str, paths: &mut Vec<String>) {
    match fields {
        Value::Object(group) => group.iter().for_each(|(name, value)| value_paths(value, &format!("{at}/{name}"), paths)),
        _ => paths.push(at.to_owned()),
    }
}

/// Each setting changed alone is one line of the differences, so the Summary never says that every option matches the
/// preset while the preset list shows the preset as modified.
#[trial]
fn each_changed_setting_is_one_line_of_the_summary() {
    let words = PdfExportWords::default();
    let base = PdfSettings::default();
    let fields = serde_json::to_value(&base).expect("the settings as JSON");
    let mut paths = Vec::new();
    value_paths(&fields, "", &mut paths);
    assert!(paths.len() > 1, "the settings list their values: {paths:?}");
    for path in paths {
        let mut fields = fields.clone();
        let value = fields.pointer_mut(&path).expect("the pointer of a value");
        let changed = match &*value {
            Value::Bool(on) => json!(!on),
            Value::Number(number) => json!(number.as_f64().unwrap_or_default() + 1.0),
            _ => json!("Other"),
        };
        let text = changed.is_string();
        *value = changed;
        match serde_json::from_value::<PdfSettings>(fields) {
            Ok(settings) if settings != base => {
                let lines = differences(&words, &settings, &base);
                assert_eq!(lines.len(), 1, "{path}: {lines:?}");
            }
            // A closed list has no entry with that name.
            read => assert!(text, "{path} takes another value: {read:?}"),
        }
    }
}

/// The ids of what an answer says it left out.
fn left_out(answer: &PdfExportAnswer) -> Vec<&'static str> {
    answer.result.left_out.iter().map(|warning| warning.id).collect()
}

/// A headless caller confirms a dialog it never drew and whose Summary it never read: the answer itself says that the
/// tags are left out, with words, and the saved preset keeps them. With nothing to leave out it says nothing.
#[trial]
fn a_direct_confirmation_says_what_it_leaves_out() {
    let ctx = Context::default();
    let mut tagged = mine();
    tagged.settings.tagged = true;
    for (asks, tagging, picks) in [(true, false, false), (true, false, true), (true, true, false), (true, true, true), (false, false, false)] {
        let case = format!("asks {asks}, tagging {tagging}, picks the preset {picks}");
        let opening = if asks && !picks { tagged.settings.clone() } else { mine().settings };
        let mut host = DialogHost::new();
        let id = host.open(HostedPdfExport::new("VectorCraft", opening).saved_presets(vec![tagged.clone()]).tagging(tagging));
        if picks {
            assert_eq!(write_field(&mut host, &ctx, id, "preset", json!("Mine")), Ok(()), "{case}");
        }
        host.confirm_by_id(&ctx, id);
        let dialog = host.get_mut::<HostedPdfExport>().expect("OK waits for the app");
        let answer = dialog.take_ok().expect("OK answers");
        let drops = asks && !tagging;
        assert_eq!(answer.result.options.tagged, asks && tagging, "{case}");
        assert_eq!(left_out(&answer), if drops { vec!["tagsLeftOut"] } else { vec![] }, "{case}");
        let words = PdfExportWords::default();
        for warning in &answer.result.left_out {
            assert_eq!(words.warning_text(warning), words.warn_tags_left_out.as_str(), "{case}");
        }
        assert_eq!(dialog.settings().tagged, asks, "{case}: the dialog keeps the choice");
        if picks {
            // The dialog's own list still has the tags: picking the preset again asks for them again.
            assert_eq!(write_field(&mut host, &ctx, id, "preset", json!("Mine")), Ok(()), "{case}");
            assert!(host.get_mut::<HostedPdfExport>().expect("open").settings().tagged, "{case}: the saved preset keeps them");
        }
    }
}

/// Where the settings that ask for tags come from.
#[derive(Clone, Copy, Debug)]
enum TagsFrom {
    /// The settings the dialog opens with.
    Opening,
    /// A saved preset that automation picks.
    Automation,
    /// A saved preset picked in the preset list.
    Picker,
}

/// The dialog of an app that does (`tagging`) or doesn't write tags, drawn, with settings that ask for them.
fn asking_for_tags(tagging: bool, from: TagsFrom) -> (Rc<RefCell<DialogHost>>, DialogId, Fixture) {
    let mut tagged = mine();
    tagged.settings.tagged = true;
    let opening = if matches!(from, TagsFrom::Opening) { tagged.settings.clone() } else { PdfSettings::default() };
    let mut dialog = HostedPdfExport::new("VectorCraft", opening).saved_presets(vec![tagged]).tagging(tagging);
    if matches!(from, TagsFrom::Opening) {
        dialog = dialog.preset("Mine");
    }
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let id = host.borrow_mut().open(dialog);
    let shown = Rc::clone(&host);
    let mut fixture = Fixture::new(move |ui| shown.borrow_mut().run(ui));
    fixture.window(Vec2::new(1400.0, 1000.0));
    fixture.settle();
    match from {
        TagsFrom::Opening => {}
        TagsFrom::Automation => assert_eq!(write_field(&mut host.borrow_mut(), fixture.ctx(), id, "preset", json!("Mine")), Ok(())),
        TagsFrom::Picker => {
            let picker = fixture.by_label(PdfExportWords::default().preset.as_str()).expect("the preset list");
            fixture.click(&picker).settle();
            let row = fixture.by_label("Mine").expect("the saved preset is listed");
            fixture.click(&row).settle();
        }
    }
    fixture.settle();
    assert_eq!(listed(&host.borrow(), id, "preset"), json!("Mine"), "{from:?}");
    (host, id, fixture)
}

/// Opening settings, or a saved preset picked in the list or by automation, that ask for tags: an app that writes them
/// gets them. One that doesn't gets a save without them, and the dialog and its Summary say so before OK. The dialog's
/// settings keep the choice.
#[trial]
fn tags_an_app_cannot_write_are_left_out_with_a_warning() {
    let words = PdfExportWords::default();
    let warning = words.warn_tags_left_out.as_str();
    for from in [TagsFrom::Opening, TagsFrom::Automation, TagsFrom::Picker] {
        for tagging in [false, true] {
            let case = format!("{from:?}, tagging {tagging}");
            let (host, id, fixture) = asking_for_tags(tagging, from);
            assert_eq!(fixture.by_label(warning).is_some(), !tagging, "{case}: the notice");
            {
                let mut host = host.borrow_mut();
                let dialog = host.get_mut::<HostedPdfExport>().expect("open");
                assert_eq!(dialog.summary_text(&words).contains(warning), !tagging, "{case}: the Summary");
                assert!(dialog.settings().tagged, "{case}: the choice is kept");
            }
            host.borrow_mut().confirm_by_id(fixture.ctx(), id);
            let answer = host.borrow_mut().get_mut::<HostedPdfExport>().expect("OK waits for the app").take_ok().expect("OK answers");
            assert_eq!(answer.result.options.tagged, tagging, "{case}: what the writer gets");
            assert_eq!(left_out(&answer).is_empty(), tagging, "{case}: the answer says so");
            assert!(answer.result.options.marks.trim, "{case}: the rest of the settings");
        }
    }
}

/// Opening settings that ask for tags in a PDF 1.3 file, which can't have them. An app that writes no tags leaves them
/// out before the checks, so OK takes the rest; one that writes tags is refused. Both hold before the first draw too.
#[trial]
fn tags_left_out_do_not_fail_the_version_check() {
    for (tagging, drawn) in [(false, false), (false, true), (true, false), (true, true)] {
        let case = format!("tagging {tagging}, drawn {drawn}");
        let settings = PdfSettings { compatibility: Compatibility::Pdf13, tagged: true, ..PdfSettings::default() };
        let host = Rc::new(RefCell::new(DialogHost::new()));
        let id = host.borrow_mut().open(HostedPdfExport::new("VectorCraft", settings).tagging(tagging));
        let shown = Rc::clone(&host);
        let mut fixture = Fixture::new(move |ui| shown.borrow_mut().run(ui));
        if drawn {
            fixture.window(Vec2::new(1400.0, 1000.0));
            fixture.settle();
        }
        host.borrow_mut().confirm_by_id(fixture.ctx(), id);
        let answer = host.borrow_mut().get_mut::<HostedPdfExport>().expect("the dialog stays open").take_ok();
        let options = answer.map(|answer| (answer.result.options.compatibility, answer.result.options.tagged));
        assert_eq!(options, (!tagging).then_some((Compatibility::Pdf13, false)), "{case}");
    }
}

/// An app that writes no tags edits another option of a shared preset that has them and stores the editor's answer: the
/// stored preset keeps its tags, which an app that writes them then gets.
#[trial]
fn editing_a_tagged_preset_keeps_its_tags_in_the_stored_preset() {
    let words = PdfExportWords::default();
    for drawn in [false, true] {
        let mut stored = mine();
        stored.settings.tagged = true;
        let editor = HostedPdfExport::new("VectorCraft", stored.settings.clone()).saved_presets(vec![stored.clone()]);
        let host = Rc::new(RefCell::new(DialogHost::new()));
        let id = host.borrow_mut().open(editor.mode(PdfExportMode::PresetEditor));
        let shown = Rc::clone(&host);
        let mut fixture = Fixture::new(move |ui| shown.borrow_mut().run(ui));
        fixture.window(Vec2::new(1400.0, 1000.0));
        if drawn {
            fixture.settle();
        }
        for (field, value) in [("name", json!("Mine")), ("marks.trim", json!(false))] {
            assert_eq!(write_field(&mut host.borrow_mut(), fixture.ctx(), id, field, value), Ok(()), "{field}");
        }
        if drawn {
            fixture.settle();
            assert!(fixture.by_label(words.warn_tags_left_out.as_str()).is_none(), "the editor leaves nothing out");
        }
        host.borrow_mut().confirm_by_id(fixture.ctx(), id);
        let answer = host.borrow_mut().get_mut::<HostedPdfExport>().expect("OK waits for the app").take_ok().expect("OK answers");
        assert!(left_out(&answer).is_empty(), "drawn {drawn}: the editor leaves nothing out");
        stored.settings = answer.result.options;
        assert!(!stored.settings.marks.trim, "drawn {drawn}: the edit is stored");
        assert!(stored.settings.tagged, "drawn {drawn}: the tags are kept");

        let ctx = Context::default();
        let mut host = DialogHost::new();
        let id = host.open(HostedPdfExport::new("VectorCraft", PdfSettings::default()).saved_presets(vec![stored]).tagging(true));
        assert_eq!(write_field(&mut host, &ctx, id, "preset", json!("Mine")), Ok(()));
        host.confirm_by_id(&ctx, id);
        let answer = host.get_mut::<HostedPdfExport>().expect("OK waits for the app").take_ok().expect("OK answers");
        assert!(answer.result.options.tagged, "drawn {drawn}: an app that writes tags gets them");
    }
}
