//! Save PDF's Reset, by automation and by the button that Alt shows in place of Cancel, and what the settings do not hold:
//! the password check boxes, the bleed link and custom flattener options.

use super::pdf_export::{dialog, listed, mine, write_field};
use craft_pdf::settings::{Compatibility, PdfPreset, PdfSettings, Standard};
use craft_ui::contract::{Bind, Role, Validity};
use craft_ui::dialog::{DialogHost, DialogId};
use craft_ui::patterns::form_dialogs::{HostedPdfExport, PasswordSwitches, PdfExportDialog, PdfExportMode, PdfExportWords, PdfSection};
use craft_ui::runtime::env::Message;
use craft_ui::testing::focus::AccessActionKind;
use craft_ui::testing::{Fixture, trial};
use egui::{Key, Modifiers, Vec2};
use serde_json::{Value, json};
use std::cell::RefCell;
use std::rc::Rc;

/// A way to run Reset.
#[derive(Clone, Copy, Debug, PartialEq)]
enum By {
    /// Automation, before the dialog is drawn.
    Undrawn,
    /// Automation, with the dialog drawn.
    Automation,
    /// The button, with Alt held.
    Button,
}

/// The host of one dialog, with the fixture that draws it.
struct Shown {
    host: Rc<RefCell<DialogHost>>,
    id: DialogId,
    fixture: Fixture,
}

impl Shown {
    /// `dialog` open, and drawn unless Reset runs before that.
    fn new(dialog: HostedPdfExport, by: By) -> Self {
        let host = Rc::new(RefCell::new(DialogHost::new()));
        let id = host.borrow_mut().open(dialog);
        let shown = Rc::clone(&host);
        let mut fixture = Fixture::new(move |ui| shown.borrow_mut().run(ui));
        fixture.window(Vec2::new(1400.0, 1000.0));
        if by != By::Undrawn {
            fixture.settle();
        }
        Shown { host, id, fixture }
    }

    /// Reads or changes the dialog.
    fn edit<R>(&self, edit: impl FnOnce(&mut HostedPdfExport) -> R) -> R {
        let mut host = self.host.borrow_mut();
        edit(host.get_mut_by_id::<HostedPdfExport>(self.id).expect("the dialog is open"))
    }

    fn settings(&self) -> PdfSettings {
        self.edit(|dialog| dialog.settings().clone())
    }

    fn custom_flattener(&self) -> bool {
        self.edit(|dialog| dialog.custom_flattener())
    }

    /// Sets `field` by automation.
    fn set(&self, field: &str, value: &Value) {
        let set = write_field(&mut self.host.borrow_mut(), self.fixture.ctx(), self.id, field, value.clone());
        assert_eq!(set, Ok(()), "{field}");
    }

    /// Clicks the control named `label`.
    fn click(&mut self, label: &str) {
        let target = self.fixture.by_label(label).unwrap_or_else(|| panic!("{label} is shown: {:?}", self.fixture.texts()));
        self.fixture.click(&target).settle();
    }

    /// Whether the check box named `label` is checked.
    fn checked(&self, label: &str) -> bool {
        let target = self.fixture.by_label(label).unwrap_or_else(|| panic!("{label} is shown: {:?}", self.fixture.texts()));
        self.fixture.tree().toggled_of(target.node) == Some(true.into())
    }

    /// Runs Reset, and draws the dialog when it was drawn before.
    fn reset(&mut self, by: By) {
        if by == By::Button {
            self.fixture.hold(Modifiers::ALT).idle(2);
            self.click("Reset");
            self.fixture.hold(Modifiers::NONE).settle();
            return;
        }
        assert!(self.host.borrow_mut().reset_by_id(self.fixture.ctx(), self.id), "automation runs Reset");
        if by == By::Automation {
            self.fixture.settle();
        }
    }
}

/// Automation runs the Reset of the button, before the first draw too: the chosen preset's settings come back, without
/// passwords and custom flattener options, and the chosen preset, the section and the artboards stay.
#[trial]
fn automation_runs_the_reset_of_the_button() {
    for by in [By::Undrawn, By::Automation, By::Button] {
        for mode in [PdfExportMode::Save, PdfExportMode::PresetEditor] {
            let case = format!("{by:?}, {mode:?}");
            let mut shown = Shown::new(dialog().mode(mode), by);
            for (field, value) in [
                ("marks.trim", json!(false)),
                ("compatibility", json!("1.3")),
                ("security.openPassword", json!("open")),
                ("security.permissionsPassword", json!("own")),
                ("section", json!("security")),
                ("artboards", json!("range")),
                ("range", json!("2")),
            ] {
                shown.set(field, &value);
            }
            shown.edit(|dialog| dialog.set_custom_flattener(true));
            if by != By::Undrawn {
                shown.fixture.settle();
            }
            assert!(shown.host.borrow().can_reset_by_id(shown.id), "{case}: automation reads that there is a Reset");
            shown.reset(by);
            assert_eq!(shown.settings(), mine().settings, "{case}: the preset's settings");
            assert!(!shown.custom_flattener(), "{case}: the preset's flattener preset");
            let kept = ["preset", "section", "artboards", "range"].map(|field| listed(&shown.host.borrow(), shown.id, field));
            assert_eq!(kept, ["Mine", "security", "range", "2"].map(Value::from), "{case}: what Reset keeps");
        }
    }
}

/// Reset unchecks a password check box that was checked with no password typed yet.
#[trial]
fn reset_unchecks_a_password_box() {
    let label = PdfExportWords::default().require_open_password;
    for by in [By::Automation, By::Button] {
        let mut shown = Shown::new(dialog(), by);
        shown.set("section", &json!("security"));
        shown.fixture.settle();
        shown.click(label.as_str());
        assert!(shown.checked(label.as_str()), "{by:?}: the click checks the box");
        shown.reset(by);
        assert!(!shown.checked(label.as_str()), "{by:?}");
    }
}

/// With the chosen preset gone from the list there is nothing to put back: automation has no Reset, and the button leaves
/// the settings, a password check box, the bleed link and custom flattener options as they are.
#[trial]
fn without_its_preset_the_dialog_has_no_reset() {
    let label = PdfExportWords::default().require_open_password;
    let mut shown = Shown::new(dialog(), By::Automation);
    for (field, value) in [("marks.trim", json!(false)), ("bleedLinked", json!(false)), ("section", json!("security"))] {
        shown.set(field, &value);
    }
    shown.edit(|dialog| dialog.set_custom_flattener(true));
    shown.fixture.settle();
    shown.click(label.as_str());
    shown.edit(|dialog| dialog.set_saved_presets(Vec::new()));
    shown.fixture.settle();
    let state = |shown: &Shown| {
        let linked = listed(&shown.host.borrow(), shown.id, "bleedLinked");
        (shown.settings(), shown.custom_flattener(), linked, shown.checked(label.as_str()))
    };
    let before = state(&shown);
    assert_eq!((before.0.marks.trim, before.1, &before.2, before.3), (false, true, &json!(false), true), "the edits");

    assert!(!shown.host.borrow().can_reset_by_id(shown.id));
    assert!(!shown.host.borrow_mut().reset_by_id(shown.fixture.ctx(), shown.id));
    shown.fixture.settle();
    assert_eq!(state(&shown), before, "automation");
    shown.reset(By::Button);
    assert_eq!(state(&shown), before, "the button");
}

/// A number typed in a field and not applied yet goes with Reset by automation: leaving the field does not set it then.
#[trial]
fn a_typed_number_goes_with_reset() {
    for reset in [false, true] {
        let mut shown = Shown::new(dialog(), By::Automation);
        shown.set("section", &json!("advanced"));
        shown.fixture.settle();
        let field = shown.fixture.by_label(PdfExportWords::default().subset_below.as_str()).expect("the subset field");
        shown.fixture.click(&field).key(Key::A, Modifiers::COMMAND).type_text("33").idle(2);
        if reset {
            shown.reset(By::Automation);
        }
        shown.fixture.key(Key::Tab, Modifiers::NONE).settle();
        let expected = if reset { mine().settings.advanced.font_subset_percent } else { 33.0 };
        assert_eq!(shown.settings().advanced.font_subset_percent, expected, "reset: {reset}");
    }
}

/// A range of artboards applies as it is typed, so Reset by automation keeps it while its field still has the focus.
#[trial]
fn reset_keeps_a_range_that_is_being_typed() {
    let mut shown = Shown::new(dialog(), By::Automation);
    for (field, value) in [("artboards", json!("range")), ("marks.trim", json!(false))] {
        shown.set(field, &value);
    }
    shown.fixture.settle();
    let label = PdfExportWords::default().range;
    let fields = shown.fixture.by_role(Role::TEXT_INPUT);
    let field = fields.iter().find(|field| shown.fixture.tree().name_of(field.node) == Some(label.as_str())).expect("the range field");
    shown.fixture.click(field).type_text("2-3").idle(2);
    shown.reset(By::Automation);
    assert_eq!(shown.settings(), mine().settings, "the preset's settings");
    shown.fixture.key(Key::Tab, Modifiers::NONE).settle();
    assert_eq!(listed(&shown.host.borrow(), shown.id, "range"), json!("2-3"));
}

/// A dialog without a host opens with the bleed link that its binding holds, also over four equal sides. It reads the
/// link from the sides while the binding holds none.
#[trial]
fn a_dialog_opens_with_the_bound_bleed_link() {
    for (bound, sides) in [(Some(false), [9.0, 0.0, 0.0, 0.0]), (Some(true), [9.0; 4]), (None, [9.0; 4])] {
        let state = Rc::new(RefCell::new((PdfSettings::default(), bound, PdfSection::Marks)));
        let shown = Rc::clone(&state);
        let mut fixture = Fixture::new(move |ui| {
            let (settings, linked, section) = &mut *shown.borrow_mut();
            let dialog = PdfExportDialog::new("VectorCraft", Bind::bound(settings)).section(Bind::bound(section));
            dialog.bleed_linked(Bind::bound(linked)).show(ui);
        });
        fixture.window(Vec2::new(1400.0, 1000.0));
        fixture.settle();
        let top = fixture.by_label(PdfExportWords::default().top.as_str()).expect("the top side");
        fixture.access(AccessActionKind::Focus, &top).key(Key::A, Modifiers::COMMAND).type_text("9").key(Key::Tab, Modifiers::NONE).settle();
        assert_eq!(state.borrow().0.bleed.values(), sides, "{bound:?}");
    }
}

/// A check of bound settings.
type Check = fn(&PdfSettings) -> Validity<PdfSettings>;

/// What checks do with settings that have trim marks, as only the preset of these tests has, and whether the dialog then takes
/// the preset. One adds registration marks, and one keeps the default settings, which the dialog has, in their place.
fn answers() -> [(&'static str, Check, bool); 4] {
    let takes: Check = |_| Validity::Ok;
    let adds: Check = |settings| {
        let mut more = settings.clone();
        more.marks.registration = settings.marks.trim;
        Validity::Fix(more)
    };
    let keeps: Check = |settings| if settings.marks.trim { Validity::Fix(PdfSettings::default()) } else { Validity::Ok };
    let refuses: Check = |settings| if settings.marks.trim { Validity::Refuse(Message::new("No trim marks")) } else { Validity::Ok };
    [("takes", takes, true), ("adds", adds, true), ("keeps", keeps, false), ("refuses", refuses, false)]
}

/// Reset in a dialog without a host replaces custom flattener options and the bound bleed link when the check of the settings
/// takes the preset, as it is or changed, and also when only those two differ from it. When the check refuses the preset or
/// keeps the settings in its place, both stay and Alt shows Reset disabled.
#[trial]
fn a_refused_pdf_reset_keeps_the_custom_flattener_and_bleed_link() {
    let [takes, ..] = answers();
    let cases = answers().map(|answer| (PdfSettings::default(), answer)).into_iter().chain([(mine().settings, takes)]);
    for (bound, (answer, check, resets)) in cases {
        let what = format!("a check that {answer} it, over settings with trim marks {}", bound.marks.trim);
        let presets = [mine()];
        let state = Rc::new(RefCell::new((bound.clone(), Some(false), false)));
        let shown = Rc::clone(&state);
        let mut fixture = Fixture::new(move |ui| {
            let (settings, linked, replaced) = &mut *shown.borrow_mut();
            let output = PdfExportDialog::new("VectorCraft", Bind::bound(settings).check(check))
                .saved_presets(&presets)
                .preset("Mine")
                .custom_flattener(true)
                .bleed_linked(Bind::bound(linked))
                .show(ui);
            *replaced |= output.custom_flattener_replaced;
        });
        fixture.window(Vec2::new(1400.0, 1000.0));
        fixture.settle().hold(Modifiers::ALT).idle(2);
        let reset = fixture.by_label("Reset").expect("Alt turns Cancel into Reset");
        assert_eq!(!fixture.tree().is_disabled_key(reset.node), resets, "{what}: whether Alt's Reset is enabled");
        fixture.click(&reset).hold(Modifiers::NONE).settle();
        let (settings, linked, replaced) = &*state.borrow();
        assert_eq!(*replaced, resets, "{what}: whether the preset replaces the custom flattener options");
        assert_eq!(*linked, Some(resets), "{what}: the bound bleed link, which equal sides turn on");
        assert_eq!(settings.marks.trim, bound.marks.trim || resets, "{what}: the trim marks of the preset");
        assert_eq!(settings.marks.registration, answer == "adds", "{what}: the marks that the check adds");
    }
}

/// A preset picked in a dialog without a host replaces the custom flattener options when the settings take it, also when
/// they are the settings that the dialog has. When their check refuses it or keeps the settings in its place, the options
/// stay.
#[trial]
fn a_refused_preset_keeps_the_custom_flattener_options() {
    let words = PdfExportWords::default();
    let [takes, _, keeps, refuses] = answers();
    let over_mine = [(takes, true), (keeps, false), (refuses, true)].map(|(answer, trim)| (mine().settings, answer, trim));
    let cases = answers().map(|answer| (PdfSettings::default(), answer, answer.2)).into_iter().chain(over_mine);
    for (bound, (answer, check, taken), trim) in cases {
        let what = format!("a check that {answer} the preset, over settings with trim marks {}", bound.marks.trim);
        let presets = [mine()];
        let state = Rc::new(RefCell::new((bound, false)));
        let shown = Rc::clone(&state);
        let mut fixture = Fixture::new(move |ui| {
            let (settings, replaced) = &mut *shown.borrow_mut();
            let bind = Bind::bound(settings).check(check);
            let output = PdfExportDialog::new("VectorCraft", bind).saved_presets(&presets).custom_flattener(true).show(ui);
            *replaced |= output.custom_flattener_replaced;
        });
        fixture.window(Vec2::new(1400.0, 1000.0));
        fixture.settle();
        for name in [words.preset.as_str(), "Mine"] {
            let target = fixture.by_label(name).unwrap_or_else(|| panic!("{name} is shown: {:?}", fixture.texts()));
            fixture.click(&target).settle();
        }
        let (settings, replaced) = &*state.borrow();
        assert_eq!((settings.marks.trim, *replaced), (trim, taken), "{what}: its trim marks, and whether it replaces the options");
    }
}

/// A preset with the settings that the dialog has is picked after an input of their check changed. When the check now
/// replaces the settings, the dialog writes and reports the replacement once, for settings that it writes and for settings
/// that the app applies. When the check leaves them as they are, nothing is reported.
#[trial]
fn a_picked_preset_with_the_same_settings_takes_the_replacement_of_a_changed_check() {
    let words = PdfExportWords::default();
    for (given, requires, registration, replacements) in [
        (false, true, false, 1),
        (false, true, true, 0),
        (false, false, false, 0),
        (true, true, false, 1),
        (true, true, true, 0),
        (true, false, false, 0),
    ] {
        let what = format!("given {given}, registration marks {registration}, the check requires them: {requires}");
        let mut settings = mine().settings;
        settings.marks.registration = registration;
        let presets = [PdfPreset { settings: settings.clone(), ..mine() }];
        let state = Rc::new(RefCell::new((settings, false, Vec::new())));
        let shown = Rc::clone(&state);
        let mut fixture = Fixture::new(move |ui| {
            let (settings, required, reports) = &mut *shown.borrow_mut();
            let bind = if given { Bind::given(settings.clone()) } else { Bind::bound(settings) };
            let bind = bind.check_with(*required, |required, settings| {
                let mut marked = settings.clone();
                marked.marks.registration |= *required;
                if marked == *settings { Validity::Ok } else { Validity::Fix(marked) }
            });
            let output = PdfExportDialog::new("VectorCraft", bind).saved_presets(&presets).show(ui);
            if let Some(reported) = output.settings {
                reports.push(reported.marks.registration);
                if given {
                    *settings = reported;
                }
            }
        });
        fixture.window(Vec2::new(1400.0, 1000.0));
        fixture.settle();
        {
            let (_, required, reports) = &mut *state.borrow_mut();
            *required = requires;
            reports.clear();
        }
        for name in [words.preset.as_str(), "Mine"] {
            let target = fixture.by_label(name).unwrap_or_else(|| panic!("{name} is shown: {:?}", fixture.texts()));
            fixture.click(&target).settle();
        }
        let (settings, _, reports) = &*state.borrow();
        assert_eq!(*reports, vec![true; replacements], "{what}: the registration marks of each report");
        assert_eq!(settings.marks.registration, registration || requires, "{what}: the registration marks after the pick");
    }
}

/// A preset that the settings do not take leaves the chosen preset, the password check boxes and the bleed link as they
/// were. The row names the preset from before also in a dialog without bindings for these. A preset that the settings
/// take, as it is or changed, replaces all three.
#[trial]
fn a_refused_preset_keeps_what_belongs_to_the_settings() {
    let words = PdfExportWords::default();
    let other = PdfPreset { name: "Other".to_owned(), settings: PdfSettings::default(), ..mine() };
    for (bound, (answer, check, taken)) in [true, false].into_iter().flat_map(|bound| answers().map(|answer| (bound, answer))) {
        let what = format!("a check that {answer} the preset, with bindings {bound}");
        let presets = [mine(), other.clone()];
        let state = Rc::new(RefCell::new((PdfSettings::default(), None, PasswordSwitches::default(), Some(false))));
        let shown = Rc::clone(&state);
        let mut fixture = Fixture::new(move |ui| {
            let (settings, chosen, switches, linked) = &mut *shown.borrow_mut();
            let bind = Bind::bound(settings).check(check);
            let mut dialog = PdfExportDialog::new("VectorCraft", bind).saved_presets(&presets).preset("Other");
            if bound {
                dialog = dialog.chosen_preset(Bind::bound(chosen)).password_switches(Bind::bound(switches)).bleed_linked(Bind::bound(linked));
            }
            dialog.show(ui);
        });
        fixture.window(Vec2::new(1400.0, 1000.0));
        fixture.settle();
        state.borrow_mut().2.open = true;
        for name in [words.preset.as_str(), "Mine"] {
            let target = fixture.by_label(name).unwrap_or_else(|| panic!("{name} is shown: {:?}", fixture.texts()));
            fixture.click(&target).settle();
        }
        // The list, which has both names, closes.
        fixture.advance(1.0).settle();
        let texts: Vec<String> = fixture.texts().iter().map(|run| run.text.clone()).collect();
        let named = texts.iter().filter(|text| *text == "Other").count();
        assert_eq!(named, usize::from(!taken), "{what}: how often the dialog names the preset from before, in {texts:?}");
        if bound {
            let (_, chosen, switches, linked) = &*state.borrow();
            let expected = if taken { (Some("Mine"), false, Some(true)) } else { (Some("Other"), true, Some(false)) };
            assert_eq!((chosen.as_deref(), switches.open, *linked), expected, "{what}: the preset, the open password's box and the link");
        }
    }
}

/// A standard allows no passwords, so picking one clears their check boxes. One that the settings refuse leaves them.
#[trial]
fn a_refused_standard_keeps_the_password_boxes() {
    let words = PdfExportWords::default();
    let takes: Check = |_| Validity::Ok;
    let refuses: Check = |settings| if settings.standard == Standard::None { Validity::Ok } else { Validity::Refuse(Message::new("No standard")) };
    for (check, standard, open) in [(takes, Standard::PdfX3, false), (refuses, Standard::None, true)] {
        let state = Rc::new(RefCell::new((PdfSettings::default(), PasswordSwitches::default())));
        let shown = Rc::clone(&state);
        let mut fixture = Fixture::new(move |ui| {
            let (settings, switches) = &mut *shown.borrow_mut();
            PdfExportDialog::new("VectorCraft", Bind::bound(settings).check(check)).password_switches(Bind::bound(switches)).show(ui);
        });
        fixture.window(Vec2::new(1400.0, 1000.0));
        fixture.settle();
        state.borrow_mut().1.open = true;
        for name in [words.standard.as_str(), Standard::PdfX3.label()] {
            let target = fixture.by_label(name).unwrap_or_else(|| panic!("{name} is shown: {:?}", fixture.texts()));
            fixture.click(&target).settle();
        }
        let (settings, switches) = &*state.borrow();
        assert_eq!((settings.standard, switches.open), (standard, open));
    }
}

/// The link between the bleed sides is on when they are equal and off when they differ, after a write to the bleed, a
/// preset and Reset, and automation can turn it on and off. A size typed for the top then sets every side or the top.
#[trial]
fn the_bleed_link_follows_automation_presets_and_reset() {
    let mut uneven = mine();
    uneven.name = "Uneven".to_owned();
    let bleed = &mut uneven.settings.bleed;
    (bleed.top, bleed.bottom, bleed.left, bleed.right) = (1.0, 2.0, 3.0, 4.0);
    let (automation, button) = (("reset", json!("automation")), ("reset", json!("button")));
    let (off, on) = (("bleedLinked", json!(false)), ("bleedLinked", json!(true)));
    let pick = |name: &str| ("preset", json!(name));
    let cases = [
        (vec![], [9.0; 4]),
        (vec![off.clone()], [9.0, 0.0, 0.0, 0.0]),
        (vec![("bleed.left", json!(5.0))], [9.0, 0.0, 5.0, 0.0]),
        (vec![("bleed.left", json!(5.0)), ("bleed.left", json!(0.0))], [9.0; 4]),
        (vec![off.clone(), pick("Mine")], [9.0; 4]),
        (vec![off.clone(), automation.clone()], [9.0; 4]),
        (vec![off, button.clone()], [9.0; 4]),
        (vec![pick("Uneven")], [9.0, 2.0, 3.0, 4.0]),
        (vec![pick("Uneven"), on.clone()], [9.0; 4]),
        (vec![pick("Uneven"), on.clone(), automation], [9.0, 2.0, 3.0, 4.0]),
        (vec![pick("Uneven"), on, button], [9.0, 2.0, 3.0, 4.0]),
    ];
    for (steps, sides) in cases {
        let mut shown = Shown::new(dialog().saved_presets(vec![mine(), uneven.clone()]), By::Automation);
        shown.set("section", &json!("marks"));
        shown.fixture.settle();
        for (field, value) in &steps {
            match (*field, value.as_str()) {
                ("reset", Some("button")) => shown.reset(By::Button),
                ("reset", _) => shown.reset(By::Automation),
                _ => shown.set(field, value),
            }
            shown.fixture.settle();
        }
        let linked = sides == [9.0; 4];
        assert_eq!(listed(&shown.host.borrow(), shown.id, "bleedLinked"), json!(linked), "{steps:?}");
        let top = shown.fixture.by_label(PdfExportWords::default().top.as_str()).expect("the top side");
        let typed = shown.fixture.access(AccessActionKind::Focus, &top).key(Key::A, Modifiers::COMMAND).type_text("9");
        typed.key(Key::Tab, Modifiers::NONE).settle();
        assert_eq!(shown.settings().bleed.values(), sides, "{steps:?}");
    }
}

/// Alt shows Reset enabled while it would change something, also where the dialog opened with that difference: settings
/// that are not the preset's, custom flattener options, the bleed link turned off, or a checked password box without a
/// password. It is disabled once Reset ran.
#[trial]
fn reset_is_enabled_while_it_would_change_something() {
    let reset_button = |shown: &mut Shown| {
        shown.fixture.hold(Modifiers::ALT).idle(4);
        let button = shown.fixture.by_label("Reset").expect("Alt turns Cancel into Reset");
        (!shown.fixture.tree().is_disabled_key(button.node), button)
    };
    let nothing = |_: &mut Shown| {};
    let unlink = |shown: &mut Shown| shown.set("bleedLinked", &json!(false));
    let check_password = |shown: &mut Shown| {
        shown.set("section", &json!("security"));
        shown.fixture.settle();
        shown.click(PdfExportWords::default().require_open_password.as_str());
    };
    let over = HostedPdfExport::new("VectorCraft", PdfSettings::default()).saved_presets(vec![mine()]).preset("Mine");
    let mut custom = dialog();
    custom.set_custom_flattener(true);
    for (case, dialog, edit, enabled) in [
        ("the preset's settings", dialog(), nothing as fn(&mut Shown), false),
        ("settings over the preset", over, nothing, true),
        ("custom flattener options", custom, nothing, true),
        ("the bleed link off", dialog(), unlink, true),
        ("a password box", dialog(), check_password, true),
    ] {
        let mut shown = Shown::new(dialog, By::Button);
        edit(&mut shown);
        let (on, button) = reset_button(&mut shown);
        assert_eq!(on, enabled, "{case}");
        shown.fixture.click(&button).hold(Modifiers::NONE).settle();
        assert_eq!(shown.settings(), mine().settings, "{case}");
        assert!(!shown.custom_flattener(), "{case}");
        assert_eq!(listed(&shown.host.borrow(), shown.id, "bleedLinked"), json!(true), "{case}");
        assert!(!reset_button(&mut shown).0, "{case}: nothing is left to reset");
    }
}

/// A flattener preset and a PDF preset take the place of custom flattener options, by automation and picked in their
/// lists, also when they are the ones the dialog has. Other edits keep the options.
#[trial]
fn a_picked_preset_replaces_custom_flattener_options() {
    // Only PDF 1.3 files are flattened.
    let mut flat = mine();
    flat.settings.compatibility = Compatibility::Pdf13;
    let dialog = || {
        let mut dialog = HostedPdfExport::new("VectorCraft", flat.settings.clone()).saved_presets(vec![flat.clone()]).preset("Mine");
        dialog.set_custom_flattener(true);
        dialog
    };
    for (field, value, custom) in [
        ("flattenerPreset", json!(flat.settings.flattener_preset), false),
        ("preset", json!("Mine"), false),
        ("marks.trim", json!(false), true),
        ("section", json!("advanced"), true),
    ] {
        let shown = Shown::new(dialog(), By::Undrawn);
        shown.set(field, &value);
        assert_eq!(shown.custom_flattener(), custom, "{field}");
    }

    let words = PdfExportWords::default();
    let painted = |shown: &Shown| shown.fixture.texts().iter().filter(|run| run.text == words.custom_flattener.as_str()).count();
    for (list, row) in [(words.flattener_preset.as_str(), words.flatten_high.as_str()), (words.preset.as_str(), "Mine")] {
        let mut shown = Shown::new(dialog(), By::Automation);
        shown.set("section", &json!("advanced"));
        shown.fixture.settle();
        assert_eq!((shown.custom_flattener(), painted(&shown)), (true, 1), "{list}: the flattener list shows the custom options");
        shown.click(list);
        shown.click(row);
        assert_eq!((shown.custom_flattener(), painted(&shown)), (false, 0), "{list}: {row}");
    }
}

/// A saved flattener preset can have the same label as the active custom flattener options.
#[trial]
fn a_saved_flattener_preset_can_share_the_custom_label() {
    let words = PdfExportWords::default();
    let name = words.custom_flattener.as_str();
    let mut flat = mine();
    flat.settings.compatibility = Compatibility::Pdf13;
    let dialog =
        HostedPdfExport::new("VectorCraft", flat.settings.clone()).saved_presets(vec![flat]).preset("Mine").flattener_presets(vec![name.to_owned()]);
    let mut shown = Shown::new(dialog, By::Automation);
    shown.edit(|dialog| dialog.set_custom_flattener(true));
    shown.set("section", &json!("advanced"));
    shown.fixture.settle();
    assert!(shown.custom_flattener(), "custom flattener options are active before the pick");
    shown.click(words.flattener_preset.as_str());
    // The saved preset comes before the custom state in the list.
    let row = shown
        .fixture
        .by_role(Role::LIST_BOX_OPTION)
        .into_iter()
        .find(|row| shown.fixture.tree().name_of(row.node) == Some(name))
        .expect("the saved flattener preset");
    shown.fixture.click(&row).settle();
    assert!(!shown.custom_flattener());
    assert_eq!(shown.settings().flattener_preset, name);
}

/// The preset list marks the chosen preset as modified while an option differs from it. A preset can hold High Resolution
/// by an empty name, so picking that one in its list again takes the mark off.
#[trial]
fn the_preset_is_marked_as_modified_while_an_option_differs() {
    let words = PdfExportWords::default();
    let mark = words.preset_modified.fill(&[("name", "Mine")]);
    let mut flat = mine();
    flat.settings.compatibility = Compatibility::Pdf13;
    flat.settings.flattener_preset.clear();
    let dialog = HostedPdfExport::new("VectorCraft", flat.settings.clone()).saved_presets(vec![flat]).preset("Mine");
    let mut shown = Shown::new(dialog, By::Automation);
    shown.set("section", &json!("advanced"));
    shown.fixture.settle();
    let marks = |shown: &Shown| shown.fixture.texts().iter().filter(|run| run.text == mark).count();
    assert_eq!(marks(&shown), 0, "the preset's settings");
    for (row, expected) in [(&words.flatten_medium, 1), (&words.flatten_high, 0)] {
        shown.click(words.flattener_preset.as_str());
        shown.click(row.as_str());
        assert_eq!(marks(&shown), expected, "{}", row.as_str());
    }
}

/// What automation sets before the first draw is what the dialog draws with, and Reset puts back the preset it chose.
#[trial]
fn fields_set_before_the_first_draw_stay() {
    let other = PdfPreset { name: "Other".to_owned(), description: String::new(), settings: PdfSettings::default() };
    let mut shown = Shown::new(dialog().saved_presets(vec![mine(), other.clone()]), By::Undrawn);
    let fields = [
        ("preset", json!("Other")),
        ("artboards", json!("range")),
        ("range", json!("2")),
        ("bleedLinked", json!(false)),
        ("marks.trim", json!(true)),
    ];
    for (field, value) in &fields {
        shown.set(field, value);
    }
    shown.fixture.settle();
    for (field, value) in &fields {
        assert_eq!(listed(&shown.host.borrow(), shown.id, field), *value, "{field}");
    }
    shown.reset(By::Button);
    assert_eq!(shown.settings(), other.settings);
}
