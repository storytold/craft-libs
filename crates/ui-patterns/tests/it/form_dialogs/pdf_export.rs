//! The hosted Save PDF dialog on a `DialogHost`: the fields automation lists and sets, Alt-Reset, the Summary text, and
//! what an app adds to it.

use craft_pdf::settings::{ColorConversion, Compatibility, PdfPreset, PdfSettings, ProfileInclusion, Standard};
use craft_ui::choice::Checkbox;
use craft_ui::contract::{Bind, Props as _, Role, Show as _};
use craft_ui::dialog::{DialogHost, DialogId, FieldRefusal};
use craft_ui::display::Text;
use craft_ui::patterns::form_dialogs::{
    HostedPdfExport, NO_FLATTENER, PdfArtboards, PdfExportHost, PdfExportMode, PdfExportPart, PdfExportWords, PdfHostChoice, PdfHostDifference,
    PdfSection, summary_text,
};
use craft_ui::patterns::presets::PresetError;
use craft_ui::runtime::env::{Env, Label};
use craft_ui::testing::{Fixture, trial};
use egui::{Context, Modifiers, Rect, Ui, Vec2};
use serde_json::{Map, Value, json};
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
const NO_PASSWORDS: &str = "Passwords need PDF 1.6 or later.";

/// An app with two settings of its own, hyperlinks and pages. The preset `Mine` turns hyperlinks on, every other one off.
struct App {
    hyperlinks: bool,
    pages: String,
    /// It draws the marks and the pages itself.
    replaces: bool,
    applied: Vec<String>,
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

    fn replaces(&self, _: PdfExportPart) -> bool {
        self.replaces
    }

    fn replacement(&mut self, ui: &mut Ui, part: PdfExportPart, _: &mut PdfSettings) {
        Text::new(if part == PdfExportPart::Marks { "App marks" } else { "App pages" }).show(ui);
    }

    fn disabled(&self, path: &str, settings: &PdfSettings) -> Option<Label> {
        let old = matches!(settings.compatibility, Compatibility::Pdf13 | Compatibility::Pdf14 | Compatibility::Pdf15);
        (old && path.starts_with("security.")).then(|| NO_PASSWORDS.into())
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

    fn setting_lines(&self, _: &PdfSettings) -> Vec<(Label, String)> {
        vec![("Pages".into(), self.pages.clone())]
    }

    // `marks` clashes with the settings' own.
    fn fields(&self) -> Map<String, Value> {
        [("hyperlinks", json!(self.hyperlinks)), ("pages", json!(self.pages)), ("marks", json!("the app's"))]
            .into_iter()
            .map(|(name, value)| (name.to_owned(), value))
            .collect()
    }

    fn set_field(&mut self, field: &str, value: Value, _: &mut PdfSettings) -> Result<(), String> {
        let rejects = || FieldRefusal::Rejects(&value).message(field);
        match field {
            "hyperlinks" => self.hyperlinks = value.as_bool().ok_or_else(rejects)?,
            "pages" => self.pages = value.as_str().ok_or_else(rejects)?.to_owned(),
            _ => panic!("{field} is not the app's to write"),
        }
        Ok(())
    }
}

/// The dialog on `Mine` with the app's settings as that preset has them.
fn app_dialog(replaces: bool) -> HostedPdfExport {
    dialog().host(App { hyperlinks: true, pages: "1-2".to_owned(), replaces, applied: Vec::new() })
}

/// `dialog` open and drawn.
fn open(dialog: HostedPdfExport) -> (Rc<RefCell<DialogHost>>, DialogId, Fixture) {
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let id = host.borrow_mut().open(dialog);
    let shown = Rc::clone(&host);
    let mut fixture = Fixture::new(move |ui| shown.borrow_mut().run(ui));
    fixture.room(Vec2::new(1400.0, 1000.0));
    fixture.idle(10);
    (host, id, fixture)
}

fn painted(fixture: &Fixture, text: &str) -> bool {
    fixture.texts().iter().any(|run| run.text == text)
}

/// The app's rows stand above and under the section's, write the app's setting and the dialog's, and take the place of
/// the artboards and the marks. The app's difference marks the preset as modified and is a line of the Summary, which
/// Save Summary… and `summary_text` write as shown.
#[trial]
fn an_apps_rows_stand_in_the_sections_and_write() {
    let (host, id, mut fixture) = open(app_dialog(true));
    let top = |fixture: &Fixture, label: &str| fixture.by_label(label).unwrap_or_else(|| panic!("the {label} row")).rect.min.y;
    assert!(top(&fixture, "Hyperlinks") < top(&fixture, "Embed page thumbnails"));
    assert!(top(&fixture, "Embed page thumbnails") < top(&fixture, "Page details"));
    assert!(painted(&fixture, "App pages") && !painted(&fixture, "Artboards"), "{:?}", fixture.texts());
    assert!(painted(&fixture, "Mine") && !painted(&fixture, "Mine (modified)"), "{:?}", fixture.texts());

    let row = fixture.by_label("Hyperlinks").expect("the app's row");
    fixture.click(&row).idle(4);
    assert!(painted(&fixture, "Mine (modified)"), "{:?}", fixture.texts());
    let row = fixture.by_label("Page details").expect("the app's row");
    fixture.click(&row).idle(4);
    {
        let host = host.borrow();
        let dialog = host.get_by_id::<HostedPdfExport>(id).expect("open");
        assert!(!dialog.host_ref::<App>().expect("the app's host").hyperlinks);
        assert!(dialog.settings().marks.page_info);
    }

    assert_eq!(write_field(&mut host.borrow_mut(), fixture.ctx(), id, "section", json!("marks")), Ok(()));
    fixture.idle(4);
    assert!(painted(&fixture, "App marks") && !painted(&fixture, "Trim marks"), "{:?}", fixture.texts());

    assert_eq!(write_field(&mut host.borrow_mut(), fixture.ctx(), id, "section", json!("summary")), Ok(()));
    fixture.idle(4);
    assert!(painted(&fixture, "1-2") && painted(&fixture, "General › Hyperlinks: Off"), "{:?}", fixture.texts());
    let button = fixture.by_label("Save Summary…").expect("the button");
    fixture.click(&button).idle(1);
    let mut host = host.borrow_mut();
    let dialog = host.get_mut_by_id::<HostedPdfExport>(id).expect("open");
    let saved = dialog.take_save_summary().expect("the click saves the summary");
    assert_eq!(saved, dialog.summary_text(&PdfExportWords::default()));
    assert!(saved.contains("Pages: 1-2\n") && saved.contains("General › Hyperlinks: Off\n"), "{saved:?}");
}

/// The app's check keeps the button and automation's OK off and says why. A bad artboard range does too, but not while
/// the app draws its own range, and the answer then names every artboard.
#[trial]
fn an_apps_check_keeps_ok_off_and_a_replaced_range_does_not() {
    for (replaces, pages, range, files) in [(false, "1", "1-2", true), (false, "", "1-2", false), (false, "1", "99", false), (true, "1", "99", true)]
    {
        let case = format!("replaces: {replaces}, pages {pages:?}, range {range:?}");
        let (host, id, mut fixture) = open(app_dialog(replaces).artboards(PdfArtboards::Range(range.to_owned())));
        assert_eq!(write_field(&mut host.borrow_mut(), fixture.ctx(), id, "pages", json!(pages)), Ok(()), "{case}");
        fixture.idle(4);
        assert_eq!(painted(&fixture, NO_PAGES), pages.is_empty(), "{case}: {:?}", fixture.texts());
        let tree = fixture.tree();
        let ok = fixture.by_role(Role::BUTTON).into_iter().find(|button| tree.name_of(button.node) == Some("Save PDF")).expect("OK");
        assert_eq!(!tree.is_disabled_key(ok.node), files, "{case}: the button");
        host.borrow_mut().confirm_by_id(fixture.ctx(), id);
        let filed = host.borrow_mut().get_mut_by_id::<HostedPdfExport>(id).expect("open").take_ok();
        assert_eq!(filed.is_some(), files, "{case}: automation's OK");
        if let Some(filed) = filed {
            let own = PdfArtboards::Range(range.to_owned());
            assert_eq!(filed.result.artboards, if replaces { PdfArtboards::All } else { own }, "{case}");
        }
    }
}

/// Reset is on when only the app's row differs from the preset, and tells the app which preset it put back. A preset
/// automation applies is told too.
#[trial]
fn an_app_follows_the_preset_and_reset() {
    let (host, id, mut fixture) = open(app_dialog(false));
    assert_eq!(write_field(&mut host.borrow_mut(), fixture.ctx(), id, "hyperlinks", json!(false)), Ok(()));
    fixture.idle(4);
    fixture.hold(Modifiers::ALT).idle(2);
    let reset = fixture.by_label("Reset").expect("Alt turns Cancel into Reset");
    fixture.click(&reset).idle(4);
    assert!(painted(&fixture, "Mine") && !painted(&fixture, "Mine (modified)"), "{:?}", fixture.texts());
    let seen = |host: &Rc<RefCell<DialogHost>>| {
        let host = host.borrow();
        let app = host.get_by_id::<HostedPdfExport>(id).and_then(|dialog| dialog.host_ref::<App>()).expect("the app's host");
        (app.hyperlinks, app.applied.clone())
    };
    assert_eq!(seen(&host), (true, vec!["Mine".to_owned()]));

    assert_eq!(write_field(&mut host.borrow_mut(), fixture.ctx(), id, "preset", json!("Press Quality")), Ok(()));
    assert_eq!(seen(&host), (false, vec!["Mine".to_owned(), "Press Quality".to_owned()]));
}

/// Automation lists and sets the app's fields. A name the dialog has stays the dialog's, and the artboard fields are gone
/// while the app draws its own. Without an app the fields are the settings' and the dialog's five.
#[trial]
fn automation_takes_an_apps_fields_and_keeps_the_dialogs() {
    let ctx = Context::default();
    let names = |dialog: HostedPdfExport| {
        let mut host = DialogHost::new();
        let id = host.open(dialog);
        let fields = host.open_dialogs().into_iter().find(|open| open.id == id).and_then(|open| open.fields).expect("fields");
        fields.as_object().expect("an object").keys().cloned().collect::<std::collections::BTreeSet<_>>()
    };
    let settings = serde_json::to_value(PdfSettings::default()).expect("the settings serialise");
    let mut own: std::collections::BTreeSet<String> = settings.as_object().expect("an object").keys().cloned().collect();
    own.extend(["section", "preset", "artboards", "range", "bleedLinked"].map(str::to_owned));
    assert_eq!(names(dialog()), own, "without an app");
    let mut with_app = own.clone();
    with_app.extend(["hyperlinks", "pages"].map(str::to_owned));
    assert_eq!(names(app_dialog(false)), with_app);
    with_app.retain(|name| name != "artboards" && name != "range");
    assert_eq!(names(app_dialog(true)), with_app, "with its own artboards");

    let mut host = DialogHost::new();
    let id = host.open(app_dialog(true));
    let set = |host: &mut DialogHost, field: &str, value: Value| write_field(host, &ctx, id, field, value);
    assert_eq!(set(&mut host, "pages", json!("3")), Ok(()));
    assert_eq!(listed(&host, id, "pages"), json!("3"));
    assert!(set(&mut host, "pages", json!(3)).is_err());
    assert_eq!(listed(&host, id, "pages"), json!("3"), "a refused value changes nothing");
    assert!(set(&mut host, "range", json!("1")).is_err());
    // The app lists a `marks` too.
    assert_eq!(listed(&host, id, "marks.trim"), json!(true));
    assert_eq!(set(&mut host, "marks.trim", json!(false)), Ok(()));
    assert_eq!(listed(&host, id, "marks.trim"), json!(false));
}

/// A row the app disables is greyed with the app's reason and refuses automation, by its own path and in a write to its
/// group, until the settings allow it.
#[trial]
fn a_row_an_app_disables_says_why_and_takes_no_input() {
    let (host, id, mut fixture) = open(app_dialog(false));
    let set = |field: &str, value: Value, ctx: &Context| write_field(&mut host.borrow_mut(), ctx, id, field, value);
    assert_eq!(set("section", json!("security"), fixture.ctx()), Ok(()));
    for (compatibility, on) in [("1.5", false), ("1.6", true)] {
        assert_eq!(set("compatibility", json!(compatibility), fixture.ctx()), Ok(()));
        fixture.idle(4);
        let row = fixture.by_label("Require a password to open the document").expect("the row");
        assert_eq!(!fixture.tree().is_disabled_key(row.node), on, "{compatibility}");
        assert_eq!(fixture.tree().description_of(row.node) == Some(NO_PASSWORDS), !on, "{compatibility}");
        assert_eq!(set("security.openPassword", json!("open"), fixture.ctx()).is_ok(), on, "{compatibility}");
        let mut group = listed(&host.borrow(), id, "security");
        group["copy"] = json!(false);
        assert_eq!(set("security", group, fixture.ctx()).is_ok(), on, "{compatibility}: the group");
        assert_eq!(listed(&host.borrow(), id, "security.copy"), json!(!on), "{compatibility}");
    }
}

/// None among the flattener presets and all RGB and tagged CMYK profiles are offered only by an app that turns them on.
#[trial]
fn none_and_the_added_profile_choice_are_offered_only_when_turned_on() {
    let added = "Include all RGB and tagged CMYK profiles";
    for on in [false, true] {
        let (host, id, mut fixture) = open(dialog().flattener_none(on).rgb_and_tagged_cmyk(on));
        let set = |field: &str, value: Value, ctx: &Context| write_field(&mut host.borrow_mut(), ctx, id, field, value);
        assert_eq!(set("section", json!("output"), fixture.ctx()), Ok(()));
        fixture.idle(4);
        let select = fixture.by_label("Profile inclusion").expect("the list");
        fixture.click(&select).idle(4);
        assert!(painted(&fixture, "Include all profiles"), "the list is open: {:?}", fixture.texts());
        assert_eq!(painted(&fixture, added), on);
        fixture.key(egui::Key::Escape, Modifiers::NONE).idle(4);
        assert_eq!(set("output.profiles", json!("rgbAndTaggedCmyk"), fixture.ctx()).is_ok(), on);

        // PDF/X-1a flattens, and its Standard row does not read None.
        for (field, value) in [("standard", "pdfX1a"), ("section", "advanced")] {
            assert_eq!(set(field, json!(value), fixture.ctx()), Ok(()), "{field}");
        }
        fixture.idle(4);
        let select = fixture.by_label("Flattener preset").expect("the list");
        fixture.click(&select).idle(4);
        assert!(painted(&fixture, "Low Resolution"), "the list is open: {:?}", fixture.texts());
        assert_eq!(painted(&fixture, "None"), on, "{:?}", fixture.texts());
    }
}

/// The app's own built-in presets stand in place of the shared ones: the first is the one the dialog opens on, Reset
/// puts back and the preset editor compares with. Without any, no preset is chosen and OK still works.
#[trial]
fn an_apps_built_in_presets_replace_the_shared_ones() {
    let house = PdfPreset { name: "House".to_owned(), ..mine() };
    let web = PdfPreset { name: "Web".to_owned(), ..PdfPreset::default() };
    let own = || HostedPdfExport::new("VectorCraft", house.settings.clone()).builtin_presets(vec![house.clone(), web.clone()]);
    let (host, id, mut fixture) = open(own().saved_presets(vec![mine()]));
    assert_eq!(listed(&host.borrow(), id, "preset"), json!("House"));
    assert!(painted(&fixture, "House (built-in)"), "{:?}", fixture.texts());
    for (name, there) in [("Press Quality", false), ("Mine", true), ("Web", true), ("House", true)] {
        assert_eq!(write_field(&mut host.borrow_mut(), fixture.ctx(), id, "preset", json!(name)).is_ok(), there, "{name}");
    }
    assert_eq!(write_field(&mut host.borrow_mut(), fixture.ctx(), id, "marks.trim", json!(false)), Ok(()));
    fixture.idle(4);
    fixture.hold(Modifiers::ALT).idle(2);
    let reset = fixture.by_label("Reset").expect("Alt turns Cancel into Reset");
    fixture.click(&reset).idle(4);
    assert_eq!(host.borrow().get_by_id::<HostedPdfExport>(id).expect("open").settings(), &house.settings);
    let editor = own().mode(PdfExportMode::PresetEditor);
    assert_eq!(editor.summary_text(&PdfExportWords::default()), "", "the editor compares with the first one");

    let (host, id, fixture) = open(HostedPdfExport::new("VectorCraft", PdfSettings::default()).builtin_presets(Vec::new()));
    assert_eq!(listed(&host.borrow(), id, "preset"), Value::Null);
    assert!(write_field(&mut host.borrow_mut(), fixture.ctx(), id, "preset", json!("Press Quality")).is_err());
    host.borrow_mut().confirm_by_id(fixture.ctx(), id);
    assert!(host.borrow_mut().get_mut_by_id::<HostedPdfExport>(id).expect("open").take_ok().is_some());
}

/// The preset row has New, Rename and Delete unless the app leaves them out.
#[trial]
fn the_preset_commands_can_be_left_out() {
    for on in [true, false] {
        let (_, _, fixture) = open(dialog().manage_presets(on));
        assert!(painted(&fixture, "Mine"));
        assert_eq!(painted(&fixture, "New…"), on, "{:?}", fixture.texts());
    }
}

/// The flattener preset takes input at a later version only in a dialog that says so. The note that the preset flattens
/// the file shows only where the file has no transparency and a preset is picked.
#[trial]
fn the_flattener_preset_can_take_input_at_every_version() {
    let note = "PDF 1.3 files have no transparency: the preset flattens it.";
    for always in [false, true] {
        let (host, id, mut fixture) = open(dialog().flattener_none(true).flattener_always(always));
        let set = |field: &str, value: &str, ctx: &Context| write_field(&mut host.borrow_mut(), ctx, id, field, json!(value));
        assert_eq!(set("section", "advanced", fixture.ctx()), Ok(()));
        for (version, preset, takes, noted) in
            [("1.7", "Low Resolution", always, false), ("1.3", "Low Resolution", true, true), ("1.3", NO_FLATTENER, true, false)]
        {
            assert_eq!(set("compatibility", version, fixture.ctx()), Ok(()));
            assert_eq!(set("flattenerPreset", preset, fixture.ctx()).is_ok(), takes, "{always}, {version}, {preset}");
            fixture.idle(4);
            let row = fixture.by_label("Flattener preset").expect("the row");
            assert_eq!(!fixture.tree().is_disabled_key(row.node), takes, "{always}, {version}, {preset}");
            assert_eq!(painted(&fixture, note), noted, "{always}, {version}, {preset}: {:?}", fixture.texts());
        }
    }
}

const ONE_POLICY: &str = "A converted file carries only the destination profile.";

/// An app that has not every row and entry of the dialog, and writes later editions of two standards.
struct Slim;

impl PdfExportHost for Slim {
    fn shows(&self, path: &str) -> bool {
        !matches!(path, "preserveEditing" | "longPagesInPoints" | "advanced.outlineText" | "advanced.overprint" | "output.trapped")
            && !path.starts_with("marks.")
    }

    fn choice(&self, path: &str, id: &str, settings: &PdfSettings) -> PdfHostChoice {
        match (path, id) {
            ("compatibility", "2.0") | ("compression.color.compression", "jpeg2000") => PdfHostChoice::Hidden,
            ("output.profiles", "all") if settings.output.conversion != ColorConversion::None => PdfHostChoice::Disabled(ONE_POLICY.into()),
            _ => PdfHostChoice::Offered,
        }
    }

    fn standard_label(&self, standard: Standard) -> Option<Label> {
        (standard == Standard::PdfX1a).then(|| "PDF/X-1a:2003".into())
    }

    fn shows_warning(&self, id: &str) -> bool {
        id != "fontSubsetThreshold"
    }
}

/// A setting the app has no row for keeps its value and is nowhere in the dialog: not drawn, nor its group when that has
/// no row left, not in automation or the Summary, and no reason to call the preset modified.
#[trial]
fn a_setting_without_a_row_is_kept_and_named_nowhere() {
    let mut settings = mine().settings;
    settings.output.trapped = true;
    settings.long_pages_in_points = false;
    let kept = settings.clone();
    let (host, id, mut fixture) = open(HostedPdfExport::new("VectorCraft", settings).saved_presets(vec![mine()]).preset("Mine").host(Slim));
    let set = |field: &str, value: Value, ctx: &Context| write_field(&mut host.borrow_mut(), ctx, id, field, value);
    assert!(painted(&fixture, "Mine") && !painted(&fixture, "Mine (modified)"), "{:?}", fixture.texts());
    for (section, here, gone) in [
        ("general", "Embed page thumbnails", "Preserve editing capabilities"),
        ("marks", "Bleeds", "Marks"),
        ("advanced", "Transparency Flattener", "Overprint"),
        ("output", "Registry name", "Mark as trapped"),
    ] {
        assert_eq!(set("section", json!(section), fixture.ctx()), Ok(()));
        fixture.idle(4);
        assert!(fixture.by_label(here).is_some(), "{section}: {here}");
        assert!(fixture.by_label(gone).is_none(), "{section}: {gone}");
    }

    for field in ["preserveEditing", "marks", "marks.trim", "output.trapped"] {
        assert_eq!(listed(&host.borrow(), id, field), Value::Null, "{field} is not listed");
    }
    for (field, value) in [("preserveEditing", json!(true)), ("marks.trim", json!(false)), ("output.trapped", json!(false))] {
        assert!(set(field, value, fixture.ctx()).is_err(), "{field}");
    }
    let mut group = listed(&host.borrow(), id, "output");
    group["registry"] = json!("http://www.color.org");
    assert_eq!(set("output", group.clone(), fixture.ctx()), Ok(()), "a group as it is listed");
    group["trapped"] = json!(false);
    assert!(set("output", group, fixture.ctx()).is_err(), "a group that names the setting");

    let host = host.borrow();
    let dialog = host.get_by_id::<HostedPdfExport>(id).expect("open");
    let mut wanted = kept;
    wanted.output.registry = "http://www.color.org".to_owned();
    assert_eq!(dialog.settings(), &wanted);
    let summary = dialog.summary_text(&PdfExportWords::default());
    assert!(summary.contains("Registry name") && !summary.contains("trapped"), "{summary:?}");
}

/// An entry the app hides or disables is refused to automation, alone and in its group. One the settings already hold
/// stays in the list and is saved as it is.
#[trial]
fn an_entry_an_app_does_not_offer_takes_no_pick_and_keeps_a_held_value() {
    for held in [false, true] {
        let mut settings = PdfSettings::default();
        if held {
            settings.compatibility = Compatibility::Pdf20;
            settings.output.profiles = Some(ProfileInclusion::All);
        }
        let (host, id, mut fixture) = open(HostedPdfExport::new("VectorCraft", settings.clone()).host(Slim));
        let select = fixture.by_label("Compatibility").expect("the list");
        fixture.click(&select).idle(4);
        assert!(painted(&fixture, "PDF 1.6"), "the list is open: {:?}", fixture.texts());
        assert_eq!(painted(&fixture, "PDF 2.0"), held, "{:?}", fixture.texts());
        fixture.key(egui::Key::Escape, Modifiers::NONE).idle(4);
        host.borrow_mut().confirm_by_id(fixture.ctx(), id);
        let filed = host.borrow_mut().get_mut_by_id::<HostedPdfExport>(id).expect("open").take_ok().expect("OK files");
        assert_eq!(filed.result.options, settings, "held: {held}");
    }

    let ctx = Context::default();
    let mut host = DialogHost::new();
    let id = host.open(HostedPdfExport::new("VectorCraft", PdfSettings::default()).host(Slim));
    let set = |host: &mut DialogHost, field: &str, value: Value| write_field(host, &ctx, id, field, value);
    assert!(set(&mut host, "compatibility", json!("2.0")).is_err());
    assert_eq!(set(&mut host, "compatibility", json!("1.6")), Ok(()));
    let mut group = listed(&host, id, "compression");
    group["color"]["compression"] = json!("jpeg2000");
    assert!(set(&mut host, "compression", group).is_err());
    assert_eq!(set(&mut host, "output.profiles", json!("all")), Ok(()), "offered without a conversion");
    assert_eq!(set(&mut host, "output.profiles", json!("none")), Ok(()));
    assert_eq!(set(&mut host, "output.conversion", json!("destination")), Ok(()));
    assert!(set(&mut host, "output.profiles", json!("all")).is_err());
    assert_eq!(listed(&host, id, "output.profiles"), json!("none"));
}

/// The app's name of a standard stands in the row, the Summary and a check's message, and the kind of warning it leaves
/// out is not in the Summary.
#[trial]
fn an_app_names_a_standard_and_leaves_out_a_warning() {
    let words = PdfExportWords::default();
    let settings = |percent: f64| {
        let mut settings = PdfSettings { standard: Standard::PdfX1a, compatibility: Compatibility::Pdf17, ..PdfSettings::default() };
        settings.advanced.font_subset_percent = percent;
        settings
    };
    let warned = |dialog: HostedPdfExport| dialog.summary_text(&words).contains("subset threshold");
    assert!(warned(HostedPdfExport::new("VectorCraft", settings(50.0))));
    assert!(!warned(HostedPdfExport::new("VectorCraft", settings(50.0)).host(Slim)));

    let dialog = HostedPdfExport::new("VectorCraft", settings(100.0)).host(Slim);
    let summary = dialog.summary_text(&words);
    assert!(summary.contains("PDF/X-1a:2003") && !summary.contains("2001"), "{summary:?}");
    let (_, _, fixture) = open(dialog);
    let runs = fixture.texts();
    assert!(painted(&fixture, "PDF/X-1a:2003"), "the row: {runs:?}");
    assert!(runs.iter().any(|run| run.text.starts_with("PDF/X-1a:2003 files can't be")), "the message: {runs:?}");
    assert!(!runs.iter().any(|run| run.text.contains("2001")), "{runs:?}");
}
