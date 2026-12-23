//! The hosted Save PDF dialog on a `DialogHost`: the fields automation lists and sets, Alt-Reset and the Summary text.
//! The unhosted one: what an app adds to it with a `PdfExportHost`.

use craft_behavior::Mixed;
use craft_pdf::settings::{Compatibility, PdfPreset, PdfSettings, ProfileInclusion, Standard};
use craft_ui::choice::Checkbox;
use craft_ui::contract::{Bind, Props as _, Role, Show as _};
use craft_ui::dialog::{DialogHost, DialogId};
use craft_ui::display::Text;
use craft_ui::patterns::form_dialogs::{
    HostedPdfExport, PasswordSwitches, PdfArtboards, PdfExportDialog, PdfExportHost, PdfExportMode, PdfExportResult, PdfExportWords,
    PdfHostDifference, PdfHostSetting, PdfPresetEvent, PdfSection, summary_text,
};
use craft_ui::patterns::presets::PresetError;
use craft_ui::runtime::env::{Env, Label};
use craft_ui::testing::focus::AccessActionKind;
use craft_ui::testing::{Fixture, access, trial};
use egui::{Context, Key, Modifiers, Rect, Ui, Vec2};
use serde_json::{Value, json};
use std::cell::RefCell;
use std::rc::Rc;

/// A saved preset that differs from the defaults in its version and its trim marks.
fn mine() -> PdfPreset {
    let mut settings = PdfSettings { compatibility: Compatibility::Pdf15, ..PdfSettings::default() };
    settings.marks.trim = true;
    PdfPreset { name: "Mine".to_owned(), description: String::new(), settings }
}

/// A dialog that opens on `Mine` with its settings, over four artboards.
fn dialog() -> HostedPdfExport {
    HostedPdfExport::new("VectorCraft", mine().settings).saved_presets(vec![mine()]).preset("Mine").artboard_count(4)
}

/// The listed value of `field` of the open dialog.
fn listed(host: &DialogHost, id: DialogId, field: &str) -> Value {
    let fields = host.open_dialogs().into_iter().find(|open| open.id == id).and_then(|open| open.fields).unwrap_or(Value::Null);
    fields.pointer(&format!("/{}", field.replace('.', "/"))).cloned().unwrap_or(Value::Null)
}

/// Writes `value` to `field` of the open dialog `id`.
fn write_field(host: &mut DialogHost, ctx: &Context, id: DialogId, field: &str, value: Value) -> Result<(), String> {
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

    // The bleed link is read from the values: a non-bool is refused and `true` evens the four sides.
    assert_eq!(set(&mut host, "bleed.useDocument", json!(false)), Ok(()));
    assert_eq!(set(&mut host, "bleed.top", json!(3.0)), Ok(()));
    assert_eq!(listed(&host, id, "bleedLinked"), json!(false));
    assert!(set(&mut host, "bleedLinked", json!("yes")).is_err());
    assert_eq!(set(&mut host, "bleedLinked", json!(true)), Ok(()));
    assert_eq!(listed(&host, id, "bleed.right"), json!(3.0));
    assert_eq!(listed(&host, id, "bleedLinked"), json!(true));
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
    let words = Rc::new(RefCell::new(None));
    let slot = Rc::clone(&words);
    let mut fixture = Fixture::new(move |ui| *slot.borrow_mut() = Some(Env::of(ui).words::<PdfExportWords>()));
    fixture.idle(1);
    let words = words.borrow().clone().expect("a pass ran");
    let mut settings = PdfSettings::default();
    settings.output.output_condition = "first\r\nsecond\rthird".to_owned();
    let text = summary_text(&words, &settings, &PdfSettings::default(), &[]);
    assert!(!text.contains('\r'), "no CR in {text:?}");
    assert!(text.ends_with('\n') && !text.ends_with("\n\n"), "one final LF in {text:?}");
    assert!(text.contains("first\nsecond\nthird"), "{text:?}");
}

const NO_PAGES: &str = "Enter the pages to export.";
const NOT_WRITTEN: &str = "This app doesn't write it.";

/// What an unhosted dialog is given, what it writes, and the app's host.
struct Shown<H> {
    settings: PdfSettings,
    section: PdfSection,
    /// The preset it opens on.
    preset: Option<&'static str>,
    built_in: Option<Vec<PdfPreset>>,
    saved: Vec<PdfPreset>,
    artboards: PdfArtboards,
    mode: PdfExportMode,
    switches: PasswordSwitches,
    host: H,
    /// The preset names the app refuses.
    refused: &'static [&'static str],
    held: Option<PdfExportResult>,
    summary: Option<String>,
    presets: Vec<PdfPresetEvent>,
    closed: bool,
}

impl<H: PdfExportHost + 'static> Shown<H> {
    /// A dialog that opens on `Mine` with its settings.
    fn new(host: H) -> Self {
        Shown {
            settings: mine().settings,
            section: PdfSection::General,
            preset: Some("Mine"),
            built_in: None,
            saved: vec![mine()],
            artboards: PdfArtboards::All,
            mode: PdfExportMode::Save,
            switches: PasswordSwitches::default(),
            host,
            refused: &[],
            held: None,
            summary: None,
            presets: Vec::new(),
            closed: false,
        }
    }

    /// The dialog, open and drawn over four artboards.
    fn open(self) -> (Rc<RefCell<Self>>, Fixture) {
        let shown = Rc::new(RefCell::new(self));
        let drawn = Rc::clone(&shown);
        let mut fixture = Fixture::new(move |ui| {
            let mut shown = drawn.borrow_mut();
            let Shown { settings, section, preset, built_in, saved, artboards, mode, switches, host, refused, held, summary, presets, closed } =
                &mut *shown;
            let mut dialog = PdfExportDialog::new("VectorCraft", Bind::bound(settings))
                .section(Bind::bound(section))
                .saved_presets(saved.as_slice())
                .artboards(artboards.clone())
                .artboard_count(4)
                .mode(*mode)
                .password_switches(Bind::bound(switches))
                .hold_ok(true)
                .host(host);
            if let Some(name) = *preset {
                dialog = dialog.preset(name);
            }
            if let Some(built_in) = built_in.as_ref() {
                dialog = dialog.builtin_presets(built_in.as_slice());
            }
            if !refused.is_empty() {
                let refused = *refused;
                dialog = dialog.check_name(move |name: &str| refused.contains(&name).then_some(PresetError::InvalidName));
            }
            let out = dialog.show(ui);
            presets.extend(out.presets);
            *closed |= out.closed.is_some();
            if out.held.is_some() {
                *held = out.held;
            }
            if out.save_summary.is_some() {
                *summary = out.save_summary;
            }
        });
        fixture.room(Vec2::new(1400.0, 1000.0));
        fixture.idle(10);
        (shown, fixture)
    }
}

fn painted(fixture: &Fixture, text: &str) -> bool {
    fixture.texts().iter().any(|run| run.text == text)
}

fn click(fixture: &mut Fixture, label: &str) {
    let target = fixture.by_label(label).unwrap_or_else(|| panic!("{label} is shown"));
    fixture.click(&target).idle(4);
}

/// Whether the control named `label` takes input.
fn takes_input(fixture: &Fixture, label: &str) -> bool {
    !fixture.tree().is_disabled_key(fixture.by_label(label).unwrap_or_else(|| panic!("{label} is shown")).node)
}

fn show_section<H>(shown: &RefCell<Shown<H>>, fixture: &mut Fixture, section: PdfSection) {
    shown.borrow_mut().section = section;
    fixture.idle(4);
}

/// The text Save Summary… writes.
fn saved_summary<H>(shown: &RefCell<Shown<H>>, fixture: &mut Fixture) -> String {
    show_section(shown, fixture, PdfSection::Summary);
    click(fixture, "Save Summary…");
    shown.borrow_mut().summary.take().expect("the click saves the summary")
}

fn pick_preset(fixture: &mut Fixture, name: &str) {
    let field = fixture.by_role(Role::COMBO_BOX).first().copied().expect("the preset field");
    fixture.click(&field).idle(3);
    click(fixture, name);
}

/// The title is named as the button is.
fn press_ok(fixture: &mut Fixture) {
    let ok = fixture.by_role(Role::BUTTON).into_iter().find(|button| fixture.tree().name_of(button.node) == Some("Save PDF")).expect("OK");
    fixture.click(&ok).idle(2);
}

/// Alt-Reset.
fn reset(fixture: &mut Fixture) {
    fixture.hold(Modifiers::ALT).idle(2);
    click(fixture, "Reset");
    fixture.hold(Modifiers::NONE).idle(2);
}

/// An app with two settings of its own, hyperlinks and pages. The preset `Mine` turns hyperlinks on, every other one off.
struct App {
    hyperlinks: bool,
    pages: &'static str,
    draws: &'static [&'static str],
    leaves_out: &'static [&'static str],
    applied: Vec<String>,
}

/// The app with its settings as `Mine` has them.
fn app() -> App {
    App { hyperlinks: true, pages: "1-2", draws: &[], leaves_out: &[], applied: Vec::new() }
}

impl PdfExportHost for App {
    fn before(&mut self, ui: &mut Ui, section: PdfSection, _: &mut PdfSettings) {
        if section == PdfSection::General {
            let shown = Checkbox::new(Bind::given(self.hyperlinks)).label("Hyperlinks").id_salt("app-hyperlinks").show(ui);
            if let Some(on) = shown.value().cloned() {
                self.hyperlinks = on;
            }
        }
    }

    fn after(&mut self, ui: &mut Ui, section: PdfSection, settings: &mut PdfSettings) {
        if section == PdfSection::General {
            let shown = Checkbox::new(Bind::given(settings.marks.page_info)).label("Page details").id_salt("app-details").show(ui);
            if let Some(on) = shown.value().cloned() {
                settings.marks.page_info = on;
            }
        }
    }

    fn replaces(&self, path: &str) -> bool {
        self.draws.contains(&path)
    }

    fn replacement(&mut self, ui: &mut Ui, path: &str, _: &mut PdfSettings) {
        Text::new(if path == "marks" { "App marks" } else { "App pages" }).show(ui);
    }

    fn shows(&self, path: &str) -> bool {
        !self.leaves_out.contains(&path)
    }

    fn check(&self, _: &PdfSettings) -> Option<Label> {
        self.pages.is_empty().then(|| NO_PAGES.into())
    }

    fn preset_applied(&mut self, name: &str, _: &PdfSettings) {
        self.hyperlinks = name == "Mine";
        self.applied.push(name.to_owned());
    }

    fn differences(&self, preset: Option<&str>) -> Vec<PdfHostDifference> {
        let differs = self.hyperlinks != (preset == Some("Mine"));
        let line = PdfHostDifference::new(PdfSection::General, "Hyperlinks", if self.hyperlinks { "On" } else { "Off" });
        differs.then_some(line).into_iter().collect()
    }

    fn setting_lines(&self, _: &PdfSettings) -> Vec<PdfHostSetting> {
        vec![PdfHostSetting::new("Pages", self.pages)]
    }
}

/// The app's rows stand above and under the section's, write the app's setting and the dialog's, and take the place of
/// the artboards and the marks. The app's difference marks the preset as modified and is a line of the Summary, which
/// Save Summary… writes as shown.
#[trial]
fn an_apps_rows_stand_in_the_sections_and_write() {
    let (shown, mut fixture) = Shown::new(App { draws: &["marks", "artboards"], ..app() }).open();
    let top = |fixture: &Fixture, label: &str| fixture.by_label(label).unwrap_or_else(|| panic!("the {label} row")).rect.min.y;
    assert!(top(&fixture, "Hyperlinks") < top(&fixture, "Embed page thumbnails"));
    assert!(top(&fixture, "Embed page thumbnails") < top(&fixture, "Page details"));
    assert!(painted(&fixture, "App pages") && !painted(&fixture, "Artboards"), "{:?}", fixture.texts());
    assert!(painted(&fixture, "Mine") && !painted(&fixture, "Mine (modified)"), "{:?}", fixture.texts());

    click(&mut fixture, "Hyperlinks");
    assert!(painted(&fixture, "Mine (modified)"), "{:?}", fixture.texts());
    click(&mut fixture, "Page details");
    assert!(!shown.borrow().host.hyperlinks && shown.borrow().settings.marks.page_info);

    show_section(&shown, &mut fixture, PdfSection::Marks);
    assert!(painted(&fixture, "App marks") && !painted(&fixture, "Trim marks"), "{:?}", fixture.texts());

    let saved = saved_summary(&shown, &mut fixture);
    assert!(painted(&fixture, "1-2") && painted(&fixture, "General › Hyperlinks: Off"), "{:?}", fixture.texts());
    assert!(saved.starts_with("Pages: 1-2\n"), "{saved:?}");
    let own = saved.find("General › Hyperlinks: Off\n").expect("the app's difference");
    assert!(saved.find("Marks and Bleeds › ").is_some_and(|marks| own < marks), "in the order of the sections: {saved:?}");
}

/// The app's artboards take the place of a group that is there: not in the preset editor, nor where the artboards are the
/// art's bounds, which the answer then names.
#[trial]
fn an_apps_artboards_need_the_dialogs_group() {
    let own = || App { draws: &["artboards"], ..app() };
    let (_shown, fixture) = Shown { mode: PdfExportMode::PresetEditor, ..Shown::new(own()) }.open();
    assert!(painted(&fixture, "Hyperlinks") && !painted(&fixture, "App pages"), "{:?}", fixture.texts());
    let (shown, mut fixture) = Shown { artboards: PdfArtboards::ArtBounds, ..Shown::new(own()) }.open();
    assert!(painted(&fixture, "Hyperlinks") && !painted(&fixture, "App pages"), "{:?}", fixture.texts());
    press_ok(&mut fixture);
    assert_eq!(shown.borrow().held.as_ref().map(|held| held.artboards.clone()), Some(PdfArtboards::ArtBounds));
}

/// The app's check keeps OK off and says why. A bad artboard range does too, but not while the app draws its own range or
/// leaves it out: the dialog has no row to correct it, and the answer names every artboard.
#[trial]
fn an_apps_check_keeps_ok_off_and_a_range_without_a_row_does_not() {
    let nothing: &[&str] = &[];
    let artboards: &[&str] = &["artboards"];
    for (draws, leaves_out, pages, range, files) in [
        (nothing, nothing, "1", "1-2", true),
        (nothing, nothing, "", "1-2", false),
        (nothing, nothing, "1", "99", false),
        (artboards, artboards, "1", "99", true),
        (artboards, nothing, "1", "99", true),
        (nothing, artboards, "1", "99", true),
    ] {
        let case = format!("draws {draws:?}, leaves out {leaves_out:?}, pages {pages:?}, range {range:?}");
        let own = PdfArtboards::Range(range.to_owned());
        let (shown, mut fixture) = Shown { artboards: own.clone(), ..Shown::new(App { pages, draws, leaves_out, ..app() }) }.open();
        assert_eq!(painted(&fixture, NO_PAGES), pages.is_empty(), "{case}: {:?}", fixture.texts());
        press_ok(&mut fixture);
        let wanted = if draws.is_empty() && leaves_out.is_empty() { own } else { PdfArtboards::All };
        assert_eq!(shown.borrow().held.as_ref().map(|held| held.artboards.clone()), files.then_some(wanted), "{case}");
    }
}

/// Reset is on when only the app's row differs from the preset. The app is told which preset Reset put back and which one
/// the user picked.
#[trial]
fn an_app_follows_the_preset_and_reset() {
    let (shown, mut fixture) = Shown::new(app()).open();
    click(&mut fixture, "Hyperlinks");
    reset(&mut fixture);
    assert!(painted(&fixture, "Mine") && !painted(&fixture, "Mine (modified)"), "{:?}", fixture.texts());
    assert!(shown.borrow().host.hyperlinks);
    pick_preset(&mut fixture, "Press Quality");
    assert!(!shown.borrow().host.hyperlinks);
    assert_eq!(shown.borrow().host.applied, ["Mine", "Press Quality"]);
}

/// The app's own built-in presets stand in place of the shared ones: the first is the one the dialog opens on, and the
/// one the preset editor compares with. Reset goes back to the one picked. Without any, no preset is chosen, the Summary
/// compares with the defaults, Reset changes nothing and OK still works.
#[trial]
fn an_apps_built_in_presets_replace_the_shared_ones() {
    let house = PdfPreset { name: "House".to_owned(), ..mine() };
    let web = PdfPreset { name: "Web".to_owned(), ..PdfPreset::default() };
    let own = || Shown { preset: None, built_in: Some(vec![house.clone(), web.clone()]), ..Shown::new(Own::default()) };
    let (shown, mut fixture) = own().open();
    assert!(painted(&fixture, "House (built-in)"), "{:?}", fixture.texts());
    pick_preset(&mut fixture, "Web");
    assert_eq!(shown.borrow().settings, web.settings);
    click(&mut fixture, "Embed page thumbnails");
    assert_ne!(shown.borrow().settings, web.settings);
    reset(&mut fixture);
    assert_eq!(shown.borrow().settings, web.settings, "Reset");
    let (_, fixture) = Shown { mode: PdfExportMode::PresetEditor, section: PdfSection::Summary, ..own() }.open();
    assert!(painted(&fixture, "Every option matches House."), "{:?}", fixture.texts());

    let mut start = Shown { built_in: Some(Vec::new()), saved: Vec::new(), section: PdfSection::Summary, ..own() };
    start.settings = PdfSettings::default();
    let (shown, mut fixture) = start.open();
    assert!(painted(&fixture, "Every option matches Default."), "{:?}", fixture.texts());
    show_section(&shown, &mut fixture, PdfSection::General);
    click(&mut fixture, "Embed page thumbnails");
    reset(&mut fixture);
    assert!(shown.borrow().settings.thumbnails, "Reset has no preset to go back to");
    press_ok(&mut fixture);
    assert!(shown.borrow().held.is_some());
}

/// An app that draws some of the dialog's rows itself, each a check box, and leaves out or disables others.
#[derive(Default)]
struct Own {
    draws: &'static [&'static str],
    leaves_out: &'static [&'static str],
    disables: &'static [&'static str],
    /// A kind of warning it leaves out besides the subset threshold's.
    quiet: &'static str,
    /// The setting of its flattener row.
    flattens: bool,
}

impl PdfExportHost for Own {
    fn replaces(&self, path: &str) -> bool {
        self.draws.contains(&path)
    }

    fn replacement(&mut self, ui: &mut Ui, path: &str, settings: &mut PdfSettings) {
        let (label, on) = match path {
            "standard" => ("App standard", settings.standard != Standard::None),
            "security.openPassword" => ("App password", !settings.security.open_password.is_empty()),
            _ => ("App flattener", self.flattens),
        };
        let Some(on) = Checkbox::new(Bind::given(on)).label(label).id_salt(label).show(ui).value().cloned() else { return };
        match path {
            "standard" => settings.standard = if on { Standard::PdfX1a } else { Standard::None },
            "security.openPassword" => settings.security.open_password = if on { "open".to_owned() } else { String::new() },
            _ => self.flattens = on,
        }
    }

    fn shows(&self, path: &str) -> bool {
        !self.leaves_out.contains(&path)
    }

    fn shows_warning(&self, id: &str) -> bool {
        id != "fontSubsetThreshold" && id != self.quiet
    }

    fn disabled(&self, path: &str, _: &PdfSettings) -> Option<Label> {
        self.disables.contains(&path).then(|| NOT_WRITTEN.into())
    }
}

/// The app's row stands in the place of the dialog's, also of one it disables. With that alone the setting is still the
/// dialog's in the Summary; left out too, it is not.
#[trial]
fn a_row_an_app_draws_stands_in_its_place_and_keeps_the_setting_unless_it_is_left_out() {
    let nothing: &[&str] = &[];
    for leaves_out in [nothing, &["flattenerPreset"]] {
        let mut start = Shown::new(Own { draws: &["flattenerPreset"], leaves_out, disables: &["flattenerPreset"], ..Own::default() });
        start.section = PdfSection::Advanced;
        start.settings.compatibility = Compatibility::Pdf13;
        start.settings.flattener_preset = "Low Resolution".to_owned();
        let (shown, mut fixture) = start.open();
        let row = fixture.by_label("App flattener").expect("the app's row");
        let above = fixture.by_label("Overprint").expect("the row above");
        assert!(row.rect.min.y > above.rect.max.y, "{:?} under {:?}", row.rect, above.rect);
        assert!(fixture.by_label("Flattener preset").is_none(), "the dialog's row is not drawn");
        click(&mut fixture, "App flattener");
        assert!(shown.borrow().host.flattens);
        let summary = saved_summary(&shown, &mut fixture);
        assert_eq!(summary.contains("Flattener preset"), leaves_out.is_empty(), "{summary:?}");
        assert!(fixture.by_label("Encryption").is_some(), "the passwords are the dialog's");
    }
}

/// What the app's row writes counts as in the dialog's own: a standard brings the version it needs, and a password turns
/// on the rows that need one.
#[trial]
fn a_setting_written_in_an_apps_row_has_its_effects() {
    let (shown, mut fixture) = Shown::new(Own { draws: &["standard", "security.openPassword"], ..Own::default() }).open();
    show_section(&shown, &mut fixture, PdfSection::Security);
    assert!(fixture.by_label("Require a password to open the document").is_none(), "the dialog's row is not drawn");
    assert!(!takes_input(&fixture, "Enable plaintext metadata"));
    click(&mut fixture, "App password");
    assert!(takes_input(&fixture, "Enable plaintext metadata"));

    click(&mut fixture, "App standard");
    let shown = shown.borrow();
    assert_eq!((shown.settings.standard, shown.settings.compatibility), (Standard::PdfX1a, Standard::PdfX1a.version()));
}

/// The artboards an app disables take no input, the choice and its range, and say why.
#[trial]
fn disabled_artboards_are_greyed_with_the_reason() {
    for disables in [&[] as &[&str], &["artboards"]] {
        let mut start = Shown::new(Own { disables, ..Own::default() });
        start.artboards = PdfArtboards::Range("1-2".to_owned());
        let (_shown, fixture) = start.open();
        // Both choices, and the field of the range.
        for role in [Role::RADIO_BUTTON, Role::TEXT_INPUT] {
            let controls = fixture.by_role(role);
            assert!(!controls.is_empty(), "disabled {disables:?}");
            for control in controls {
                assert_eq!(fixture.tree().is_disabled_key(control.node), !disables.is_empty(), "disabled {disables:?}");
            }
        }
        let group = fixture.by_role(Role::RADIO_GROUP).into_iter().next().expect("the choice");
        assert_eq!(fixture.tree().description_of(group.node), (!disables.is_empty()).then_some(NOT_WRITTEN), "disabled {disables:?}");
    }
}

/// A password whose row an app disables stays in effect, so what depends on it takes input, as it does when the app leaves the
/// row out; with a standard no password is.
#[trial]
fn a_password_in_a_disabled_row_stays_in_effect() {
    let rows: &[&str] = &["security.openPassword", "security.permissionsPassword"];
    let nothing: &[&str] = &[];
    for (disables, leaves_out) in [(rows, nothing), (nothing, rows)] {
        for standard in [Standard::None, Standard::PdfX1a] {
            let mut start = Shown::new(Own { disables, leaves_out, ..Own::default() });
            start.section = PdfSection::Security;
            (start.settings.standard, start.settings.compatibility) = (standard, standard.version());
            start.settings.security.open_password = "open".to_owned();
            start.settings.security.permissions_password = "owner".to_owned();
            let (_shown, fixture) = start.open();
            let case = format!("{standard:?}, disabled {disables:?}, left out {leaves_out:?}");
            if !disables.is_empty() {
                assert!(!takes_input(&fixture, "Restrict printing, editing and other tasks"), "{case}");
            }
            for label in ["Enable copying of text, images and other content", "Enable plaintext metadata"] {
                assert_eq!(takes_input(&fixture, label), standard == Standard::None, "{label}, {case}");
            }
        }
    }
}

/// A password box ticked while no password is typed turns on what needs a password only in a row that takes input. One
/// the app disables shows unticked, as it counts.
#[trial]
fn a_ticked_password_box_counts_only_in_a_row_with_input() {
    let nothing: &[&str] = &[];
    let rows: &[&str] = &["security.openPassword", "security.permissionsPassword"];
    for (disables, leaves_out) in [(nothing, nothing), (rows, nothing), (nothing, rows)] {
        let mut start = Shown::new(Own { disables, leaves_out, ..Own::default() });
        start.section = PdfSection::Security;
        let (shown, mut fixture) = start.open();
        // The boxes open unticked: the app ticks them once the dialog is there.
        {
            let mut shown = shown.borrow_mut();
            (shown.switches.open, shown.switches.permissions) = (true, true);
        }
        fixture.idle(4);
        let case = format!("disabled {disables:?}, left out {leaves_out:?}");
        let input = disables.is_empty() && leaves_out.is_empty();
        for label in ["Enable copying of text, images and other content", "Enable plaintext metadata"] {
            assert_eq!(takes_input(&fixture, label), input, "{label}, {case}");
        }
        for label in ["Require a password to open the document", "Restrict printing, editing and other tasks"] {
            let ticked = fixture.by_label(label).and_then(|row| fixture.tree().toggled_of(row.node));
            assert_eq!(ticked, leaves_out.is_empty().then_some(Mixed::Same(input)), "{label}, {case}");
        }
    }
}

/// A kind of warning the app leaves out shows neither beside the passwords nor in the Summary; the others still do.
#[trial]
fn a_warning_left_out_is_not_beside_the_passwords_either() {
    let mut weak = PdfSettings { compatibility: Compatibility::Pdf13, ..PdfSettings::default() };
    weak.security.open_password = "open".to_owned();
    let words = PdfExportWords::default();
    let warning =
        |id: &str| weak.warnings(&()).iter().find(|warning| warning.id == id).map(|warning| words.warning_text(warning)).expect("a warning");
    let (key, metadata) = (warning("weakKey"), warning("plaintextMetadataVersion"));
    for quiet in ["", "weakKey"] {
        let start = Shown { settings: weak.clone(), section: PdfSection::Security, ..Shown::new(Own { quiet, ..Own::default() }) };
        let (shown, mut fixture) = start.open();
        assert_eq!(painted(&fixture, &key), quiet.is_empty(), "without {quiet:?}: {:?}", fixture.texts());
        let summary = saved_summary(&shown, &mut fixture);
        assert_eq!(summary.contains(&key), quiet.is_empty(), "without {quiet:?}: {summary:?}");
        assert!(summary.contains(&metadata), "without {quiet:?}: {summary:?}");
    }
}

/// A disabled row that is no check box, a list, a text field and the four bleed sides, gives assistive technology its
/// reason too.
#[trial]
fn a_disabled_row_of_fields_says_why() {
    let rows: [(&[&str], PdfSection); 3] =
        [(&["standard"], PdfSection::General), (&["output.registry"], PdfSection::Output), (&["bleed.top"], PdfSection::Marks)];
    for (disables, section) in rows {
        let (_shown, fixture) = Shown { section, ..Shown::new(Own { disables, ..Own::default() }) }.open();
        let tree = fixture.tree();
        let said = tree.keys().into_iter().any(|key| tree.description_of(key).is_some_and(|text| text.contains(NOT_WRITTEN)));
        assert!(said, "disabled {disables:?}");
    }
}

/// All printer's marks stands for the marks that take input: one the app leaves out or disables keeps its value, and
/// doesn't keep the box from being on. A disabled row, the bleed sides too, is greyed with the app's reason.
#[trial]
fn all_marks_skips_a_mark_without_input_and_a_disabled_row_says_why() {
    let nothing: &[&str] = &[];
    let mark: &[&str] = &["marks.trim"];
    let mark_and_bleed: &[&str] = &["marks.trim", "bleed.top"];
    for (leaves_out, disables) in [(mark, nothing), (nothing, mark_and_bleed)] {
        for trim in [true, false] {
            let case = format!("without {leaves_out:?}, disabled {disables:?}, trim {trim}");
            let mut start = Shown::new(Own { leaves_out, disables, ..Own::default() });
            start.section = PdfSection::Marks;
            start.settings.marks.trim = trim;
            // Sides that differ show a field each.
            (start.settings.bleed.use_document, start.settings.bleed.top) = (false, 3.0);
            let (shown, mut fixture) = start.open();
            for on in [true, false] {
                click(&mut fixture, "All printer's marks");
                let marks = &shown.borrow().settings.marks;
                assert_eq!([marks.trim, marks.registration, marks.color_bars, marks.page_info], [trim, on, on, on], "{case}");
            }
            assert_eq!(takes_input(&fixture, "Top"), disables.is_empty(), "{case}");
            if !disables.is_empty() {
                assert!(!takes_input(&fixture, "Trim marks"), "{case}");
                let row = fixture.by_label("Trim marks").expect("the row");
                assert_eq!(fixture.tree().description_of(row.node), Some(NOT_WRITTEN), "{case}");
            }
        }
    }
}

/// A setting the app leaves out keeps its value when a preset is picked and at Reset, while the others follow the preset.
/// A standard the preset brings still changes what its files can't have.
#[trial]
fn a_setting_an_app_leaves_out_keeps_its_value_through_presets_and_reset() {
    let mut start = Shown::new(Own { leaves_out: &["marks.trim", "preserveEditing", "bleed.top", "security.openPassword"], ..Own::default() });
    start.settings = PdfSettings { preserve_editing: true, thumbnails: true, ..PdfSettings::default() };
    start.settings.bleed.left = 4.0;
    start.settings.security.open_password = "open".to_owned();
    let kept = start.settings.clone();
    let mut press = PdfPreset { name: "Press".to_owned(), ..mine() };
    (press.settings.standard, press.settings.compatibility) = (Standard::PdfX4, Standard::PdfX4.version());
    start.saved.push(press.clone());
    let (shown, mut fixture) = start.open();

    let mut wanted = mine().settings;
    (wanted.marks.trim, wanted.preserve_editing, wanted.bleed.left) = (kept.marks.trim, true, 4.0);
    wanted.security.open_password = "open".to_owned();
    assert_ne!(wanted.marks.trim, mine().settings.marks.trim, "the preset differs in a setting left out");
    pick_preset(&mut fixture, "Mine");
    assert_eq!(shown.borrow().settings, wanted, "picked");
    assert!(painted(&fixture, "Mine") && !painted(&fixture, "Mine (modified)"), "{:?}", fixture.texts());
    click(&mut fixture, "Embed page thumbnails");
    assert_ne!(shown.borrow().settings, wanted);
    reset(&mut fixture);
    assert_eq!(shown.borrow().settings, wanted, "Reset");

    pick_preset(&mut fixture, "Press");
    let mut wanted = press.settings;
    (wanted.marks.trim, wanted.bleed.left) = (kept.marks.trim, 4.0);
    assert_eq!(shown.borrow().settings, wanted, "with a standard");
}

/// A setting left out changes no row of a preset, whether or not the two agree, also of one with a standard and profiles
/// of its own, which picking the standard in its row puts back to the default. Only a standard left out does: the preset
/// gets the version it allows. Neither marks the preset as modified nor stands in the Summary, and Reset gives the same.
#[trial]
fn a_setting_left_out_changes_no_preset_and_marks_none_as_modified() {
    let mut press = PdfPreset { name: "Press".to_owned(), ..mine() };
    (press.settings.standard, press.settings.compatibility) = (Standard::PdfX4, Standard::PdfX4.version());
    press.settings.output.profiles = Some(ProfileInclusion::All);
    let x1a = |settings: &PdfSettings| PdfSettings { standard: Standard::PdfX1a, compatibility: Standard::PdfX1a.version(), ..settings.clone() };
    let (thumbnails, standard): (&[&str], &[&str]) = (&["thumbnails"], &["standard"]);
    let with_thumbnails = |settings: &PdfSettings| PdfSettings { thumbnails: true, ..settings.clone() };
    for (leaves_out, held, wanted) in [
        (thumbnails, mine().settings, press.settings.clone()),
        (thumbnails, with_thumbnails(&mine().settings), with_thumbnails(&press.settings)),
        (standard, x1a(&mine().settings), x1a(&press.settings)),
    ] {
        let case = format!("without {leaves_out:?}, thumbnails {}", held.thumbnails);
        let mut start = Shown::new(Own { leaves_out, ..Own::default() });
        start.settings = held;
        start.saved.push(press.clone());
        let (shown, mut fixture) = start.open();
        let unmodified = |shown: &RefCell<Shown<Own>>, fixture: &mut Fixture| {
            assert_eq!(shown.borrow().settings, wanted, "{case}");
            assert!(!painted(fixture, "Press (modified)"), "{case}: {:?}", fixture.texts());
            show_section(shown, fixture, PdfSection::Summary);
            assert!(painted(fixture, "Every option matches Press."), "{case}: {:?}", fixture.texts());
            show_section(shown, fixture, PdfSection::General);
        };
        pick_preset(&mut fixture, "Press");
        unmodified(&shown, &mut fixture);
        click(&mut fixture, "Optimize for fast web view");
        assert!(painted(&fixture, "Press (modified)"), "{case}: {:?}", fixture.texts());
        reset(&mut fixture);
        unmodified(&shown, &mut fixture);
    }
}

/// A setting the app leaves out is nowhere in the dialog: not drawn, nor its group when that has no row left, not in the
/// Summary, and no reason to call the preset modified. Without the passwords the Summary has no Encryption. A kind of
/// warning it leaves out is not in the Summary.
#[trial]
fn a_setting_an_app_leaves_out_is_named_nowhere() {
    let leaves_out = &[
        "preserveEditing",
        "longPagesInPoints",
        "advanced.overprint",
        "output.trapped",
        "marks",
        "security.openPassword",
        "security.permissionsPassword",
        "preset.manage",
    ];
    let mut start = Shown::new(Own { leaves_out, disables: &["advanced.overprint"], ..Own::default() });
    start.saved[0].settings.advanced.font_subset_percent = 50.0;
    start.settings = start.saved[0].settings.clone();
    start.settings.output.trapped = true;
    start.settings.long_pages_in_points = !start.settings.long_pages_in_points;
    assert!(start.settings.warnings(&()).iter().any(|warning| warning.id == "fontSubsetThreshold"));
    let (shown, mut fixture) = start.open();
    assert!(painted(&fixture, "Mine") && !painted(&fixture, "Mine (modified)"), "{:?}", fixture.texts());
    assert!(!painted(&fixture, "New…"), "{:?}", fixture.texts());
    for (section, here, gone) in [
        (PdfSection::General, "Embed page thumbnails", "Preserve editing capabilities"),
        (PdfSection::Marks, "Marks and Bleeds", "Bleeds"),
        (PdfSection::Advanced, "Flattener preset", "Overprint"),
        (PdfSection::Output, "Registry name", "Mark as trapped"),
    ] {
        show_section(&shown, &mut fixture, section);
        assert!(fixture.by_label(here).is_some(), "{section:?}: {here}");
        assert!(fixture.by_label(gone).is_none(), "{section:?}: {gone}");
    }
    shown.borrow_mut().settings.output.registry = "http://www.color.org".to_owned();
    let summary = saved_summary(&shown, &mut fixture);
    assert!(summary.contains("Registry name") && !summary.contains("trapped") && !summary.contains("subset threshold"), "{summary:?}");
    assert!(fixture.by_label("Encryption").is_none());
}

/// The name of the control that has the focus.
fn focused_name(fixture: &Fixture) -> Option<String> {
    fixture.tree().name_of(access::focused_key(fixture.tree())).map(str::to_owned)
}

/// Whether the name prompt is open: its OK is the only one, as the dialog's says Save PDF.
fn prompts(fixture: &Fixture) -> bool {
    fixture.by_label("OK").is_some()
}

#[trial]
fn escape_in_the_name_prompt_closes_the_prompt_and_keeps_the_dialog() {
    let (shown, mut fixture) = Shown::new(app()).open();
    click(&mut fixture, "Embed page thumbnails");
    let edited = shown.borrow().settings.clone();
    assert_ne!(edited, mine().settings, "a setting is changed");
    click(&mut fixture, "New…");
    fixture.type_text("Draft").idle(2);
    assert!(prompts(&fixture), "New… opened the prompt");
    fixture.key(Key::Escape, Modifiers::NONE).idle(4);
    assert!(!prompts(&fixture), "Escape closed the prompt");
    assert!(!shown.borrow().closed, "and not the dialog");
    assert_eq!(shown.borrow().settings, edited, "which keeps the settings");
    assert_eq!(shown.borrow().presets, Vec::new(), "no preset is made");
    assert_eq!(focused_name(&fixture).as_deref(), Some("New…"), "the opener has the focus back");
    fixture.key(Key::Escape, Modifiers::NONE).idle(4);
    assert!(shown.borrow().closed, "the next Escape closes the dialog");
}

/// The prompt of New and of Rename asks the app's check after its own for taken names, so a name both refuse is a taken
/// one. Enter on a refused name neither saves nor closes.
#[trial]
fn the_name_prompt_stays_open_on_a_name_the_app_refuses() {
    for renames in [false, true] {
        let saved = vec![mine(), PdfPreset { name: "Second".to_owned(), ..mine() }];
        let (shown, mut fixture) = Shown { refused: &["Reserved", "Second"], saved, ..Shown::new(app()) }.open();
        if renames {
            let picker = fixture.by_role(Role::COMBO_BOX).first().copied().expect("the preset field");
            fixture.access(AccessActionKind::Focus, &picker).idle(3);
            fixture.key(Key::F2, Modifiers::NONE).idle(4);
        } else {
            click(&mut fixture, "New…");
        }
        let (invalid, taken) = ("This name can't be used.", "A preset with this name already exists.");
        for (name, reason) in [("Reserved", invalid), ("Second", taken), ("second", taken)] {
            fixture.key(Key::A, Modifiers::COMMAND).type_text(name).idle(2);
            fixture.key(Key::Enter, Modifiers::NONE).idle(4);
            assert!(prompts(&fixture), "renames {renames}, {name}: the prompt stays open");
            assert!(painted(&fixture, reason), "renames {renames}, {name}: with the reason");
            assert_eq!(shown.borrow().presets, Vec::new(), "renames {renames}, {name}: nothing is saved");
        }
        fixture.key(Key::A, Modifiers::COMMAND).type_text("Fine").idle(2);
        fixture.key(Key::Enter, Modifiers::NONE).idle(4);
        assert!(!prompts(&fixture), "renames {renames}: a free name closes the prompt");
        let shown = shown.borrow();
        let named = match shown.presets.as_slice() {
            [PdfPresetEvent::Saved(preset)] if !renames => &preset.name,
            [PdfPresetEvent::Renamed { to, .. }] if renames => to,
            other => panic!("renames {renames}: {other:?}"),
        };
        assert_eq!(named, "Fine", "renames {renames}");
    }
}

/// An app that names the row to correct, and leaves out or disables rows.
#[derive(Default)]
struct Corrects {
    row: Option<&'static str>,
    leaves_out: &'static [&'static str],
    disables: &'static [&'static str],
}

impl PdfExportHost for Corrects {
    fn focus_row(&self) -> Option<&str> {
        self.row
    }

    fn shows(&self, path: &str) -> bool {
        !self.leaves_out.contains(&path)
    }

    fn disabled(&self, path: &str, _: &PdfSettings) -> Option<Label> {
        self.disables.contains(&path).then(|| NOT_WRITTEN.into())
    }
}

/// Shows Security and names `row` in the same pass, as an answer to OK does, and says what has the focus then.
fn corrected(shown: &RefCell<Shown<Corrects>>, fixture: &mut Fixture, row: &'static str) -> Option<String> {
    shown.borrow_mut().section = PdfSection::Security;
    shown.borrow_mut().host.row = Some(row);
    fixture.idle(1);
    shown.borrow_mut().host.row = None;
    fixture.idle(3);
    focused_name(fixture)
}

#[trial]
fn the_row_an_app_wants_corrected_gets_the_focus() {
    for (row, switch, field) in [
        ("security.openPassword", "Require a password to open the document", "Open password"),
        ("security.permissionsPassword", "Restrict printing, editing and other tasks", "Permissions password"),
    ] {
        let (shown, mut fixture) = Shown::new(Corrects::default()).open();
        assert_eq!(corrected(&shown, &mut fixture, row).as_deref(), Some(switch), "{row}: the field takes no input yet");
        click(&mut fixture, switch);
        assert_eq!(corrected(&shown, &mut fixture, row).as_deref(), Some(field), "{row}: the empty field, not its check box");
        assert_eq!(corrected(&shown, &mut fixture, "standard").as_deref(), Some("Standard"), "any other row by its first control");
    }
}

/// A row that is left out or off under a standard has nothing to focus. One the app disables has the focus on its first
/// control, as any control disabled with a reason can, so that the reason is read.
#[trial]
fn a_row_without_input_gets_the_focus_only_where_it_says_why() {
    const ROW: &str = "security.openPassword";
    const ROWS: &[&str] = &[ROW];
    const NONE: &[&str] = &[];
    let standard = PdfSettings { standard: Standard::PdfX1a, ..mine().settings };
    for (case, leaves_out, disables, settings, focused) in [
        ("left out", ROWS, NONE, mine().settings, "Standard"),
        ("off under the standard", NONE, NONE, standard, "Standard"),
        ("disabled by the app", NONE, ROWS, mine().settings, "Require a password to open the document"),
    ] {
        let (shown, mut fixture) = Shown { settings, ..Shown::new(Corrects { row: None, leaves_out, disables }) }.open();
        assert_eq!(corrected(&shown, &mut fixture, "standard").as_deref(), Some("Standard"), "{case}");
        assert_eq!(corrected(&shown, &mut fixture, ROW).as_deref(), Some(focused), "{case}");
    }
}
