//! PhotoCraft #14775. Drive Auto Resolution through the hosted Image Size dialog.

use std::cell::RefCell;
use std::rc::Rc;

use craft_behavior::{Mixed, PixelSize};
use craft_ui::contract::{Bind, Role};
use craft_ui::dialog::{DialogHost, DialogResult, StackDialog as _, dialog_id};
use craft_ui::patterns::form_dialogs::{HostedImageSize, ImageSize, ImageSizeValues};
use craft_ui::runtime::env::UnitKind;
use craft_ui::testing::{Fixture, Target, trial};
use egui::{Key, Modifiers, vec2};
use serde_json::{Value, json};

const SIZE: PixelSize = PixelSize::new(400, 300);
const OPENING_PPI: f64 = 72.0;
const AUTO: &str = "Auto Resolution…";
const SCREEN: &str = "Screen ruling";
const AUTO_KEY: &str = "sizing.autoResolution";

struct Rig {
    view: Fixture,
    host: Rc<RefCell<DialogHost>>,
}

fn parent(values: Bind<'_, ImageSizeValues>) -> ImageSize<'_> {
    ImageSize::new(values)
}

impl Rig {
    fn new() -> Self {
        let host = Rc::new(RefCell::new(DialogHost::new()));
        let shown = Rc::clone(&host);
        let mut view = Fixture::new(move |ui| shown.borrow_mut().run(ui));
        view.room(vec2(1150.0, 760.0));
        let mut rig = Self { view, host };
        rig.open_parent();
        rig
    }

    fn open_parent(&mut self) {
        self.host.borrow_mut().open(HostedImageSize::new(ImageSizeValues::new(SIZE).pixels_per_inch(OPENING_PPI), parent));
        self.view.settle();
    }

    fn target(&self, label: &str) -> Target {
        self.view.by_label(label).unwrap_or_else(|| panic!("{label} is visible"))
    }

    fn click(&mut self, label: &str) {
        let target = self.target(label);
        self.view.click(&target).settle();
    }

    fn open_auto(&mut self) {
        self.click("Fit To");
        self.click(AUTO);
        assert!(self.auto_is_open());
    }

    fn auto_is_open(&self) -> bool {
        self.view.by_role(Role::DIALOG).iter().any(|node| self.view.tree().name_of(node.node) == Some("Auto Resolution"))
    }

    fn in_inches(&mut self) {
        self.click("Screen ruling unit");
        self.click("Lines per inch");
    }

    fn fields(&self) -> Value {
        self.host.borrow().get::<HostedImageSize>().expect("Image Size is open").json_fields().expect("Image Size fields")
    }

    fn set_image_field(&mut self, field: &str, value: Value) {
        self.host.borrow_mut().set_json_field(self.view.ctx(), dialog_id(HostedImageSize::KEY), field, value).unwrap();
        self.view.settle();
    }

    fn accept_draft_in_inches(&mut self, screen: &str) {
        self.click("Fit To");
        self.view.key(Key::Home, Modifiers::NONE).key(Key::ArrowDown, Modifiers::NONE).key(Key::Enter, Modifiers::NONE).settle();
        assert!(self.auto_is_open(), "the open selector commits the Auto Resolution action");
        self.in_inches();
        self.typed_screen(screen, Key::Tab);
        self.click("Draft");
        self.click("OK");
        assert!(!self.auto_is_open());
    }

    fn is_quality(&self, label: &str) -> bool {
        let option = self.target(label);
        self.view.tree().toggled_of(option.node) == Some(Mixed::Same(true))
    }

    fn typed_screen(&mut self, value: &str, commit: Key) {
        let target = self.target(SCREEN);
        self.view.click(&target).key(Key::A, Modifiers::COMMAND).type_text(value).key(commit, Modifiers::NONE).settle();
    }

    fn screen_text(&self) -> String {
        self.view.tree().value_of(self.target(SCREEN).node).expect("screen field value").replace(',', "")
    }
}

#[trial]
fn auto_resolution_preserves_print_size_and_applies_each_sampling_ratio() {
    let cases = [("Draft", 132.999_f64, 1.0), ("Good", 132.999, 1.5), ("Best", 132.999, 2.0), ("Best", 1.0, 2.0)];
    for (quality, ruling, ratio) in cases {
        let mut rig = Rig::new();
        rig.open_auto();
        assert!(rig.is_quality("Good"));
        assert_eq!(rig.screen_text(), "52.362");
        rig.in_inches();
        assert_eq!(rig.screen_text(), "132.999");
        rig.typed_screen(&ruling.to_string(), Key::Tab);
        rig.click(quality);
        rig.click("OK");

        let ppi = (ruling * ratio).round();
        let pixels = |side| (f64::from(side) * ppi / OPENING_PPI).round() as u32;
        let expected = PixelSize::new(pixels(SIZE.width), pixels(SIZE.height));
        assert_eq!(rig.fields()["fitTo"], json!("autoResolution"));
        assert!(rig.view.texts().iter().any(|text| text.text == AUTO), "Fit To shows the applied choice");
        rig.click("OK");
        let result = rig.host.borrow_mut().take::<HostedImageSize>().and_then(DialogResult::ok).expect("Image Size accepted");
        assert_eq!(result.pixels_per_inch, ppi);
        assert_eq!(result.size, expected);
    }
}

#[trial]
fn auto_resolution_clamps_the_screen_and_returns_focus_without_accepting() {
    for (typed, expected) in [("0", "1.000"), ("40000", "29999.999")] {
        let mut rig = Rig::new();
        let opening = rig.fields();
        rig.click("Fit To");
        rig.view.key(Key::ArrowDown, Modifiers::NONE).settle();
        assert!(!rig.auto_is_open(), "highlighting the action keeps the list open");
        rig.view.key(Key::Enter, Modifiers::NONE).settle();
        assert!(rig.auto_is_open(), "Enter commits the highlighted action");
        let screen = rig.target(SCREEN);
        rig.typed_screen(typed, Key::Enter);
        let alerts = rig.view.by_role(Role::ALERT_DIALOG);
        let [alert] = alerts.as_slice() else { panic!("one screen ruling alert") };
        let message = rig.view.tree().description_of(alert.node).unwrap_or_default().replace(',', "");
        assert!(message.contains("A number between 1.000 and 29999.999 is required. Closest value inserted."), "{message}");
        rig.view.key(Key::Enter, Modifiers::NONE).settle();
        assert!(rig.view.by_role(Role::ALERT_DIALOG).is_empty());
        assert_eq!(rig.view.tree().focused_key(), screen.node);
        assert_eq!(rig.screen_text(), expected);
        rig.click("Cancel");
        assert_eq!(rig.fields(), opening);
    }
}

#[trial]
fn auto_resolution_remembers_accepted_quality_and_rolls_back_cancelled_edits() {
    let mut rig = Rig::new();
    rig.open_auto();
    rig.click("Best");
    rig.click("OK");
    let applied = rig.fields();

    rig.open_auto();
    assert!(rig.is_quality("Best"), "the same Fit To choice opens the dialog again");
    rig.click("Draft");
    rig.in_inches();
    rig.click("Cancel");
    assert_eq!(rig.fields(), applied);

    rig.click("Cancel");
    rig.open_parent();
    let image_size = dialog_id(HostedImageSize::KEY);
    rig.host
        .borrow_mut()
        .set_json_field(rig.view.ctx(), image_size, "fitTo", json!("autoResolution"))
        .expect("the named Fit To choice opens Auto Resolution");
    rig.view.settle();
    assert!(rig.is_quality("Best"), "only acceptance remembers quality, including when Image Size is reopened");
    assert_eq!(rig.screen_text(), "52.362", "the screen opens at its usual default");
    rig.host.borrow_mut().set_json_field(rig.view.ctx(), dialog_id(AUTO_KEY), "screenUnit", json!("linesPerInch")).unwrap();
    rig.view.settle();
    assert_eq!(rig.screen_text(), "132.999");

    let mut host = rig.host.borrow_mut();
    host.set_json_field(rig.view.ctx(), dialog_id(AUTO_KEY), "screen", json!(75.0)).unwrap();
    assert!(host.confirm_by_id(rig.view.ctx(), dialog_id(AUTO_KEY)));
    assert!(host.confirm::<HostedImageSize>(rig.view.ctx()));
    let result = host.take::<HostedImageSize>().and_then(DialogResult::ok).expect("named confirmations accept both dialogs");
    assert_eq!(result.pixels_per_inch, 150.0);
}

#[trial]
fn auto_resolution_requires_a_nonempty_screen_ruling_before_accepting() {
    let mut rig = Rig::new();
    let opening = rig.fields();
    rig.open_auto();
    rig.in_inches();
    rig.click("Draft");
    rig.typed_screen("80", Key::Tab);
    let screen = rig.target(SCREEN);
    rig.view.click(&screen).key(Key::A, Modifiers::COMMAND).key(Key::Backspace, Modifiers::NONE).key(Key::Enter, Modifiers::NONE).settle();
    assert_eq!(rig.fields(), opening, "clearing the field must not apply its previous value");
    assert_eq!(rig.view.by_role(Role::ALERT_DIALOG).len(), 1, "explain why the empty field cannot be accepted");
    rig.view.key(Key::Enter, Modifiers::NONE).settle();
    assert!(rig.auto_is_open(), "dismissing the alert reveals the still-open Auto Resolution dialog");
    assert_eq!(rig.view.tree().focused_key(), screen.node);
    assert_eq!(rig.screen_text(), "80.000", "the field retains its previous valid ruling after the alert");
    rig.typed_screen("73", Key::Tab);
    rig.click("OK");
    assert_eq!(rig.fields()["resolution"], json!(73.0), "acceptance uses the new ruling, not the retained one");
}

#[trial]
fn repeated_auto_resolution_keeps_the_recaptured_unlinked_side() {
    let mut rig = Rig::new();
    rig.set_image_field("fitTo", json!("letter"));
    rig.set_image_field("constrain", json!(false));
    rig.set_image_field("width", json!(8.6));
    assert_eq!(rig.fields()["width"], json!(8.6));
    rig.accept_draft_in_inches("73");
    rig.accept_draft_in_inches("300");
    rig.set_image_field("unit", json!(UnitKind::Pixels));
    let restored = rig.fields();
    assert_eq!(restored["width"], json!((8.6_f64 * 300.0).round()), "Auto should restore the first captured width");
    rig.set_image_field("unit", json!(UnitKind::Inches));
    rig.set_image_field("resolution", json!(600));
    rig.set_image_field("unit", json!(UnitKind::Pixels));
    assert_eq!(rig.fields()["height"], json!(3825.0), "the other axis keeps its original fractional Fit To anchor");
}

#[trial]
fn auto_resolution_does_not_revalidate_an_obsolete_fit_after_a_pixel_resolution_change() {
    let mut rig = Rig::new();
    rig.set_image_field("fitTo", json!("letter"));
    rig.set_image_field("unit", json!(UnitKind::Pixels));
    rig.set_image_field("resolution", json!(600));
    assert_eq!(rig.fields()["width"], json!(2550.0), "editing PPI in Pixels leaves the pixel count unchanged");
    rig.accept_draft_in_inches("300");
    rig.set_image_field("resolution", json!(150));
    let pixels = rig.fields()["width"].as_f64().unwrap();
    assert_eq!(pixels, 1275.0, "Auto uses the size captured at 600 ppi and the next Pixels edit does not resample");
    rig.set_image_field("unit", json!(UnitKind::Inches));
    assert_eq!(rig.fields()["width"], json!(pixels / 150.0), "an obsolete Letter anchor cannot describe the new width");
}
