//! PhotoCraft #14775. Drive Auto Resolution through the hosted Image Size dialog.

use std::cell::RefCell;
use std::rc::Rc;

use craft_behavior::{Mixed, PixelSize};
use craft_ui::contract::{Bind, Role};
use craft_ui::dialog::{DialogHost, DialogResult, StackDialog as _, dialog_id};
use craft_ui::patterns::form_dialogs::{HostedImageSize, ImageSize, ImageSizeValues};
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
