//! `InkDecimals`: the CMYK and Grayscale channels with whole percents and with up to two decimals, in the Color panel,
//! the picker's two layouts and the Color Picker dialog.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use craft_cms::convert::CmykConverter;
use craft_color_ui::ui::{
    ChannelRow, ChannelRule, ChannelUnit, ColorPanel, ColorPanelLayout, ColorPanelMode, ColorPanelShown, ColorPanelState, ColorPicker,
    ColorPickerDialog, ColorPickerLayout, InkDecimals, PickedColor,
};
use craft_color_ui::{CmykModel, GrayModel};
use craft_host::{AppInfo, Host};
use craft_theme::{ColorModel, HsbModel, LabModel, ModelValues, RgbModel};
use craft_ui::contract::{Bind, Role};
use craft_ui::dialog::{DialogHost, DialogResult};
use craft_ui::runtime::env::Scale;
use craft_ui::testing::focus::AccessActionKind;
use craft_ui::testing::pointer::{moved, wheel, wheel_lines};
use craft_ui::testing::{Fixture, Target, trial};
use egui::{Key, Modifiers, Vec2, vec2};

/// Inks with two decimals, one of them ending in a zero.
const INKS: [f32; 4] = [74.61, 67.58, 66.8, 90.23];

/// The narrowest room a docked panel gives its body in these tests.
const NARROW: f32 = 200.0;

fn cmyk() -> CmykModel {
    CmykModel::new(CmykConverter::coated().clone())
}

fn picked(model: &dyn ColorModel, values: &[f32]) -> PickedColor {
    let values = ModelValues::new(model.id(), values);
    PickedColor::in_model(model.to_srgb(&values.values), values)
}

/// A host that keeps the colour in the model the last edit gave it.
type Kept = Rc<RefCell<PickedColor>>;

/// A Color panel in `mode` over `start`.
fn panel(decimals: InkDecimals, mode: ColorPanelMode, start: PickedColor) -> (Fixture, Kept) {
    let kept = Rc::new(RefCell::new(start));
    let host = Rc::clone(&kept);
    let mut fixture = Fixture::new(move |ui| {
        let now = *host.borrow();
        let mut state = ColorPanelState { mode, ..Default::default() };
        let out = ColorPanel::new(Bind::bound(&mut state), [now.color; 2])
            .layout(ColorPanelLayout::FillStroke)
            .edited(Some(now))
            .shown(ColorPanelShown::Mode(mode))
            .show(ui);
        for (_, event) in out.edits {
            if let Some(next) = event.landed() {
                *host.borrow_mut() = *next;
            }
        }
    });
    fixture.root_value(decimals).room(vec2(320.0, 600.0)).settle();
    (fixture, kept)
}

/// A picker in `layout` over `start`, with the CMYK, Lab and HSB models.
fn picker(decimals: InkDecimals, layout: ColorPickerLayout, start: PickedColor) -> (Fixture, Kept) {
    let kept = Rc::new(RefCell::new(start));
    let (host, inks) = (Rc::clone(&kept), cmyk());
    let mut fixture = Fixture::new(move |ui| {
        let mut now = *host.borrow();
        // The Compact layout shows its first model.
        let models: [&dyn ColorModel; 3] = [&inks, &LabModel, &HsbModel];
        let _ = ColorPicker::new("Color", Bind::bound(&mut now)).layout(layout).models(models).show(ui);
        *host.borrow_mut() = now;
    });
    fixture.root_value(decimals).room(vec2(900.0, 700.0)).settle();
    (fixture, kept)
}

fn control(fixture: &Fixture, role: Role, name: &str) -> Target {
    let tree = fixture.tree();
    let found = fixture.by_role(role).into_iter().find(|target| tree.name_of(target.node) == Some(name));
    found.unwrap_or_else(|| panic!("a {name} {role:?}"))
}

/// The number the field named `name` paints.
fn number(fixture: &Fixture, name: &str) -> String {
    let field = control(fixture, Role::SPIN_BUTTON, name).rect;
    let run = fixture.texts().iter().find(|run| field.contains(run.rect.center()) && run.text.starts_with(|c: char| c.is_ascii_digit()));
    run.map(|run| run.text.to_string()).unwrap_or_else(|| panic!("the {name} field shows a number"))
}

/// Replaces the text of the field named `name` with `text`, uncommitted.
fn draft(fixture: &mut Fixture, name: &str, text: &str) {
    let field = control(fixture, Role::SPIN_BUTTON, name);
    fixture.click(&field).key(Key::A, Modifiers::COMMAND).type_text(text).settle();
}

fn enter(fixture: &mut Fixture, name: &str, text: &str) {
    draft(fixture, name, text);
    fixture.key(Key::Enter, Modifiers::NONE).settle();
}

fn values(kept: &Kept) -> [f32; 4] {
    kept.borrow().model.expect("the edit keeps its model values").values
}

#[trial]
fn the_color_panel_shows_and_takes_hundredths_of_an_ink() {
    let (mut fixture, kept) = panel(InkDecimals::Hundredths, ColorPanelMode::CmykSliders, picked(&cmyk(), &INKS));
    let shown = ["Cyan", "Magenta", "Yellow", "Black"].map(|name| number(&fixture, name));
    assert_eq!(shown, ["74.61", "67.58", "66.8", "90.23"], "up to two decimals, without trailing zeros");
    draft(&mut fixture, "Magenta", "12.34");
    assert_eq!(values(&kept), INKS, "a typed number waits for the commit");
    fixture.key(Key::Enter, Modifiers::NONE).settle();
    assert_eq!(values(&kept), [INKS[0], 12.34, INKS[2], INKS[3]], "the typed decimals are kept and the other inks stay exact");
    enter(&mut fixture, "Cyan", "50.129");
    assert_eq!(values(&kept)[0], 50.13, "a third decimal is rounded");
    enter(&mut fixture, "Cyan", "75");
    assert_eq!(number(&fixture, "Cyan"), "75", "a whole percent has no decimals");
}

/// Without the choice the inks stay whole: the decimals of the value itself are only hidden, and a typed one is rounded.
#[trial]
fn ink_channels_are_whole_percents_by_default() {
    let (mut fixture, kept) = panel(InkDecimals::default(), ColorPanelMode::CmykSliders, picked(&cmyk(), &INKS));
    assert_eq!(number(&fixture, "Cyan"), "75");
    enter(&mut fixture, "Magenta", "12.34");
    assert_eq!(values(&kept), [INKS[0], 12.0, INKS[2], INKS[3]], "the other inks keep their hidden decimals");
    for layout in [ColorPickerLayout::Full, ColorPickerLayout::Compact] {
        let (mut fixture, kept) = picker(InkDecimals::default(), layout, picked(&cmyk(), &INKS));
        assert_eq!(number(&fixture, "Cyan"), "75", "{layout:?}");
        enter(&mut fixture, "Magenta", "12.34");
        assert_eq!(values(&kept), [INKS[0], 12.0, INKS[2], INKS[3]], "{layout:?}");
    }
}

/// The step stays one percent, ten with Shift, by each control's own rule: from 74.61 an arrow in the number field and one
/// on the slider go to the next whole percent in their direction. With Shift the field goes to the next multiple of ten,
/// and the slider nine more percents. The wheel and a slider drag land on whole percents.
#[trial]
fn keys_the_wheel_and_drags_keep_whole_steps() {
    // Left and Right move the caret of a focused number field, so both controls take Up and Down.
    let keys = [(Key::ArrowUp, Modifiers::NONE), (Key::ArrowDown, Modifiers::NONE), (Key::ArrowUp, Modifiers::SHIFT)];
    for (role, landings) in [(Role::SPIN_BUTTON, [75.0, 74.0, 80.0]), (Role::SLIDER, [75.0, 74.0, 84.0])] {
        for ((key, modifiers), to) in keys.into_iter().zip(landings) {
            let (mut fixture, kept) = panel(InkDecimals::Hundredths, ColorPanelMode::CmykSliders, picked(&cmyk(), &INKS));
            let cyan = control(&fixture, role, "Cyan");
            fixture.access(AccessActionKind::Focus, &cyan).settle();
            fixture.key(key, modifiers).settle();
            assert_eq!(values(&kept), [to, INKS[1], INKS[2], INKS[3]], "{role:?} {key:?} {modifiers:?}");
        }
    }
    // The step starts from the value, not from the two decimals the field shows ("75").
    let (mut fixture, kept) = panel(InkDecimals::Hundredths, ColorPanelMode::CmykSliders, picked(&cmyk(), &[74.998, 0.0, 0.0, 0.0]));
    let cyan = control(&fixture, Role::SPIN_BUTTON, "Cyan");
    fixture.access(AccessActionKind::Focus, &cyan).settle();
    fixture.key(Key::ArrowUp, Modifiers::NONE).settle();
    assert_eq!(values(&kept)[0], 75.0, "the next whole percent above 74.998");
    let (mut fixture, kept) = panel(InkDecimals::Hundredths, ColorPanelMode::CmykSliders, picked(&cmyk(), &INKS));
    let cyan = control(&fixture, Role::SLIDER, "Cyan");
    fixture.access(AccessActionKind::Focus, &cyan).settle();
    fixture.frame(vec![moved(cyan.center()), wheel(-50.0)]).settle();
    let turned = values(&kept)[0];
    assert!(turned != INKS[0] && turned.fract() == 0.0, "the wheel lands on a whole percent: {turned}");
    fixture.drag_at(cyan.center(), vec2(-17.0, 0.0)).settle();
    let dragged = values(&kept)[0];
    assert!(dragged != turned && dragged.fract() == 0.0, "a drag lands on a whole percent: {dragged}");
}

/// The decimals a number field shows give Alt no tenth of a percent: an arrow key and a wheel notch over the field move
/// as they do without Alt, in the panel, the Full picker (whose steps keep the value's decimals) and the Compact one.
#[trial]
fn alt_and_the_wheel_over_a_number_field_keep_whole_steps() {
    type Setup = fn() -> (Fixture, Kept);
    let setups: [(&str, Setup, f32); 3] = [
        ("panel", || panel(InkDecimals::Hundredths, ColorPanelMode::CmykSliders, picked(&cmyk(), &INKS)), 75.0),
        ("Full", || picker(InkDecimals::Hundredths, ColorPickerLayout::Full, picked(&cmyk(), &INKS)), 75.61),
        ("Compact", || picker(InkDecimals::Hundredths, ColorPickerLayout::Compact, picked(&cmyk(), &INKS)), 75.0),
    ];
    for (name, setup, to) in setups {
        for modifiers in [Modifiers::NONE, Modifiers::ALT] {
            let (mut fixture, kept) = setup();
            let cyan = control(&fixture, Role::SPIN_BUTTON, "Cyan");
            fixture.access(AccessActionKind::Focus, &cyan).settle();
            fixture.key(Key::ArrowUp, modifiers).settle();
            assert_eq!(values(&kept), [to, INKS[1], INKS[2], INKS[3]], "{name}: Up with {modifiers:?}");
            let (mut fixture, kept) = setup();
            let cyan = control(&fixture, Role::SPIN_BUTTON, "Cyan");
            fixture.access(AccessActionKind::Focus, &cyan).settle();
            fixture.frame(vec![moved(cyan.center())]);
            // The notch reads its own event's modifiers, not the held ones.
            let mut notch = wheel_lines(1.0);
            if let egui::Event::MouseWheel { modifiers: own, .. } = &mut notch {
                *own = modifiers;
            }
            fixture.hold(modifiers).frame(vec![notch]).settle();
            assert_eq!(values(&kept), [to, INKS[1], INKS[2], INKS[3]], "{name}: a wheel notch with {modifiers:?}");
        }
    }
}

#[trial]
fn full_picker_whole_ink_steps_and_access_values_land_on_integers() {
    for (decimals, stepped, assigned) in [(InkDecimals::Whole, 75.0, 12.0), (InkDecimals::Hundredths, 75.61, 12.34)] {
        let (mut fixture, kept) = picker(decimals, ColorPickerLayout::Full, picked(&cmyk(), &INKS));
        let cyan = control(&fixture, Role::SPIN_BUTTON, "Cyan");
        fixture.access(AccessActionKind::Focus, &cyan).settle();
        fixture.key(Key::ArrowUp, Modifiers::NONE).settle();
        assert_eq!(values(&kept)[0], stepped, "{decimals:?}: keyboard step");

        let (mut fixture, kept) = picker(decimals, ColorPickerLayout::Full, picked(&cmyk(), &INKS));
        let cyan = control(&fixture, Role::SPIN_BUTTON, "Cyan");
        fixture.access(AccessActionKind::Focus, &cyan).settle();
        fixture.frame(vec![moved(cyan.center()), wheel_lines(1.0)]).settle();
        assert_eq!(values(&kept)[0], stepped, "{decimals:?}: wheel notch");
        fixture.access(AccessActionKind::SetValue(12.34), &cyan).settle();
        assert_eq!(values(&kept)[0], assigned, "{decimals:?}: accessibility value");
    }
    let (mut fixture, kept) = picker(InkDecimals::Whole, ColorPickerLayout::Full, picked(&cmyk(), &[74.0, 0.0, 0.0, 0.0]));
    let cyan = control(&fixture, Role::SPIN_BUTTON, "Cyan");
    fixture.access(AccessActionKind::Focus, &cyan).settle();
    fixture.key(Key::ArrowUp, Modifiers::SHIFT).settle();
    assert_eq!(values(&kept)[0], 84.0, "Shift+Up keeps the ten-point step");
}

/// The picker's two layouts take the same decimals, and only for the inks: Lab lightness beside them stays whole. An
/// arrow in the Full layout's field adds one percent to the value as it is, as its other channels do.
#[trial]
fn the_picker_shows_and_takes_hundredths_of_an_ink() {
    for layout in [ColorPickerLayout::Full, ColorPickerLayout::Compact] {
        let (mut fixture, kept) = picker(InkDecimals::Hundredths, layout, picked(&cmyk(), &INKS));
        assert_eq!(number(&fixture, "Cyan"), "74.61", "{layout:?}");
        draft(&mut fixture, "Magenta", "12.34");
        assert_eq!(values(&kept), INKS, "{layout:?}: a typed number waits for the commit");
        fixture.key(Key::Enter, Modifiers::NONE).settle();
        assert_eq!(values(&kept), [INKS[0], 12.34, INKS[2], INKS[3]], "{layout:?}");
        if layout == ColorPickerLayout::Full {
            let cyan = control(&fixture, Role::SPIN_BUTTON, "Cyan");
            fixture.access(AccessActionKind::Focus, &cyan).settle();
            fixture.key(Key::ArrowUp, Modifiers::NONE).settle();
            assert_eq!(number(&fixture, "Cyan"), "75.61");
            enter(&mut fixture, "Lightness", "40.6");
            assert_eq!(values(&kept)[0], 41.0, "Lab stays whole");
        }
    }
}

#[trial]
fn grayscale_takes_hundredths_and_rgb_and_hsb_stay_whole() {
    let cases = [
        (ColorPanelMode::GrayscaleSlider, picked(&GrayModel, &[33.25]), "Gray", 12.6),
        (ColorPanelMode::RgbSliders, picked(&RgbModel, &[10.0, 20.0, 30.0]), "Red", 13.0),
        (ColorPanelMode::HsbSliders, picked(&HsbModel, &[200.0, 40.0, 50.0]), "Saturation", 13.0),
    ];
    for (mode, start, name, typed) in cases {
        let (mut fixture, kept) = panel(InkDecimals::Hundredths, mode, start);
        enter(&mut fixture, name, "12.6");
        assert!(values(&kept).contains(&typed), "{mode:?}: {name} takes {typed}: {:?}", values(&kept));
    }
}

/// The dialog reads the app's choice, shows the stored inks and words the alert for a number, not a whole number.
#[trial]
fn the_color_picker_dialog_takes_hundredths_of_an_ink() {
    let dialogs = Rc::new(RefCell::new(DialogHost::new()));
    let shown = Rc::clone(&dialogs);
    let mut fixture = Fixture::new(move |ui| shown.borrow_mut().run(ui));
    fixture.root_value(InkDecimals::Hundredths).room(vec2(900.0, 700.0));
    let start = picked(&cmyk(), &INKS);
    dialogs.borrow_mut().open(ColorPickerDialog::new("fill", "Fill", start.color).kept(start.model.expect("the inks")));
    fixture.idle(6);
    assert_eq!(number(&fixture, "Cyan"), "74.61");
    let current = || dialogs.borrow().get::<ColorPickerDialog>().and_then(ColorPickerDialog::current).and_then(|now| now.model).map(|m| m.values);
    // Enter would confirm the dialog too, so Tab commits the field.
    draft(&mut fixture, "Cyan", "12.34");
    fixture.key(Key::Tab, Modifiers::NONE).settle();
    assert_eq!(current(), Some([12.34, INKS[1], INKS[2], INKS[3]]));
    enter(&mut fixture, "Cyan", "100.5");
    assert_eq!(current(), Some([100.0, INKS[1], INKS[2], INKS[3]]), "a number past the range takes its end");
    let (_, message) = dialogs.borrow_mut().get_mut::<ColorPickerDialog>().and_then(ColorPickerDialog::take_alert_text).expect("the range alert");
    assert!(message.contains("between 0 and 100") && !message.contains("integer"), "{message}");
}

/// Clicking OK with the pointer (not Enter) on a just-typed out-of-range value: the press commits
/// the field, the release carries the pick a pass later, and that pick must not confirm - the
/// alert is delivered first, and the next OK does. Releasing off the button consumes nothing.
#[trial]
fn an_ok_click_that_commits_a_held_value_does_not_close_the_dialog() {
    let dialogs = Rc::new(RefCell::new(DialogHost::new()));
    let shown = Rc::clone(&dialogs);
    let mut fixture = Fixture::new(move |ui| shown.borrow_mut().run(ui));
    fixture.root_value(InkDecimals::Hundredths).room(vec2(900.0, 700.0));
    let start = picked(&cmyk(), &INKS);
    let open = |dialogs: &Rc<RefCell<DialogHost>>| dialogs.borrow().get::<ColorPickerDialog>().is_some();
    dialogs.borrow_mut().open(ColorPickerDialog::new("fill", "Fill", start.color).kept(start.model.expect("the inks")));
    fixture.idle(6);
    draft(&mut fixture, "Cyan", "100.5");
    let ok = fixture.by_label("OK").expect("the OK button");
    fixture.press(&ok);
    assert!(open(&dialogs), "the press alone does not close");
    fixture.idle(2);
    fixture.release(&ok);
    assert!(open(&dialogs), "the committing click is suppressed");
    let (_, message) = dialogs.borrow_mut().get_mut::<ColorPickerDialog>().and_then(ColorPickerDialog::take_alert_text).expect("the range alert");
    assert!(message.contains("between 0 and 100"), "{message}");
    fixture.idle(2);
    fixture.press(&ok).release(&ok);
    assert!(!open(&dialogs), "the next OK confirms");
    let result = dialogs.borrow_mut().take::<ColorPickerDialog>().and_then(DialogResult::ok).expect("an OK answer");
    assert_eq!(result.picked.model.expect("the inks").values[0], 100.0);

    // Releasing off the button after the committing press eats no confirmation.
    dialogs.borrow_mut().open(ColorPickerDialog::new("fill", "Fill", start.color).kept(start.model.expect("the inks")));
    fixture.idle(6);
    draft(&mut fixture, "Cyan", "100.5");
    let ok = fixture.by_label("OK").expect("the OK button");
    let away = egui::pos2(ok.rect.center().x, ok.rect.center().y - 120.0);
    fixture.press(&ok).release_at(away);
    assert!(open(&dialogs), "released away: still open");
    let ok = fixture.by_label("OK").expect("the OK button");
    fixture.press(&ok).release(&ok);
    assert!(!open(&dialogs), "the next OK confirms first time");

    // Enter right after a suppressed click confirms too (the latch gates pointer passes only).
    dialogs.borrow_mut().open(ColorPickerDialog::new("fill", "Fill", start.color).kept(start.model.expect("the inks")));
    fixture.idle(6);
    draft(&mut fixture, "Cyan", "100.5");
    let ok = fixture.by_label("OK").expect("the OK button");
    fixture.press(&ok).release(&ok);
    assert!(open(&dialogs), "the committing click is suppressed");
    fixture.key(Key::Enter, Modifiers::NONE).settle();
    assert!(!open(&dialogs), "the next Enter confirms");

    // And after a suppressed click, the very next click confirms in one press+release - the
    // latch belongs to the caught press only, not to whatever press comes after it.
    dialogs.borrow_mut().open(ColorPickerDialog::new("fill", "Fill", start.color).kept(start.model.expect("the inks")));
    fixture.idle(6);
    draft(&mut fixture, "Cyan", "100.5");
    let ok = fixture.by_label("OK").expect("the OK button");
    fixture.press(&ok).release(&ok);
    assert!(open(&dialogs), "the committing click is suppressed");
    let ok = fixture.by_label("OK").expect("the OK button");
    fixture.press(&ok).release(&ok);
    assert!(!open(&dialogs), "one more click confirms, not two");
}

/// A row the app builds itself takes the choice through `ChannelRule::in_scope`.
#[trial]
fn a_host_row_takes_the_scopes_decimals() {
    for (decimals, shown) in [(InkDecimals::Whole, "75"), (InkDecimals::Hundredths, "74.61")] {
        let model = cmyk();
        let mut fixture = Fixture::new(move |ui| {
            let rule = ChannelRule::in_scope(ui, &model, &model.channels()[0]);
            let _ = ChannelRow::new("Cyan", Bind::given(f64::from(INKS[0])), rule).unit(ChannelUnit::Percent).show(ui);
        });
        fixture.root_value(decimals).room(vec2(320.0, 60.0)).settle();
        assert_eq!(number(&fixture, "Cyan"), shown);
    }
}

/// A rule's typed decimals round a typed value, up to the twelve a field shows, and never one of an exact-float rule.
#[trial]
fn a_rules_typed_decimals_stop_at_twelve_and_leave_exact_floats() {
    let typed = "12.12345678901234";
    for (decimals, exact, kept) in [(2, false, 12.12), (200, false, 12.123_456_789_012), (2, true, f64::from(12.123_457_f32))] {
        let value = Rc::new(RefCell::new(50.0));
        let held = Rc::clone(&value);
        let mut fixture = Fixture::new(move |ui| {
            let rule = ChannelRule { typed_decimals: Some(decimals), round_trip_f32: exact, ..ChannelRule::ALPHA };
            let _ = ChannelRow::new("Ink", Bind::bound(&mut *held.borrow_mut()), rule).show(ui);
        });
        fixture.room(vec2(320.0, 60.0)).settle();
        draft(&mut fixture, "Ink", typed);
        assert_eq!(*value.borrow(), if exact { kept } else { 50.0 }, "{decimals} decimals: only an exact row applies as typed");
        fixture.key(Key::Enter, Modifiers::NONE).settle();
        assert_eq!(*value.borrow(), kept, "{decimals} decimals, exact {exact}");
    }
}

/// With a comma locale the fields write and read the comma, the slider and the field both read the number the field
/// paints, and it fits the field in a narrow panel.
#[trial]
fn the_decimals_follow_the_locale_and_fit_a_narrow_panel() {
    for scale in [1.0, 2.0] {
        let (mut fixture, kept) = panel(InkDecimals::Hundredths, ColorPanelMode::CmykSliders, picked(&cmyk(), &INKS));
        let i18n = craft_i18n::I18n::from_owned([("de".to_owned(), String::new(), "@id\ttrial.save\tSpeichern\n".to_owned())], &["de"]).0;
        i18n.set_format(craft_i18n::Format::from_tag("de"));
        fixture.host(Arc::new(Host::builder(AppInfo { id: "trial", name: "Trial", version: "0" }).i18n(Arc::new(i18n)).build()));
        fixture.scale(Scale::new(scale)).room(Vec2::new(NARROW * scale, 600.0 * scale)).settle();
        assert_eq!(number(&fixture, "Cyan"), "74,61", "scale {scale}");
        for role in [Role::SLIDER, Role::SPIN_BUTTON] {
            let cyan = control(&fixture, role, "Cyan");
            let read = fixture.tree().value_of(cyan.node).map(str::to_owned);
            assert!(read.as_deref().is_some_and(|read| read.contains("74,61")), "{role:?} reads {read:?}");
        }
        let field = control(&fixture, Role::SPIN_BUTTON, "Cyan").rect;
        let run = fixture.texts().iter().find(|run| run.text == "74,61").expect("the Cyan number");
        assert!(field.contains_rect(run.rect), "scale {scale}: {:?} is inside its field {field:?}", run.rect);
        assert!(field.max.x <= fixture.shown().max.x, "scale {scale}: the field is inside the panel");
        enter(&mut fixture, "Magenta", "12,34");
        assert_eq!(values(&kept)[1], 12.34, "scale {scale}");
    }
}
