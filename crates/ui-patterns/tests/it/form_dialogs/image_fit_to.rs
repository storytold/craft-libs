//! #14772: built-in Image Size fitting, choice transitions and the hosted OK path.
use std::{cell::RefCell, rc::Rc};

use craft_behavior::PixelSize;
use craft_ui::contract::{Bind, Role};
use craft_ui::dialog::{DialogHost, DialogResult, StackDialog as _};
use craft_ui::patterns::form_dialogs::{HostedImageSize, ImageSize, ImageSizeValues, Resample};
use craft_ui::runtime::env::UnitKind;
use craft_ui::testing::focus::AccessActionKind;
use craft_ui::testing::{Fixture, trial};
use egui::{Key, Modifiers, vec2};
use serde_json::{Value, json};

const ORIGINAL: PixelSize = PixelSize::new(400, 300);
type Host = Rc<RefCell<DialogHost>>;

fn build(values: Bind<'_, ImageSizeValues>) -> ImageSize<'_> {
    ImageSize::new(values)
}

fn rig(resampling: bool) -> (Fixture, Host) {
    rig_size(ORIGINAL, resampling)
}

fn rig_size(original: PixelSize, resampling: bool) -> (Fixture, Host) {
    let host = Rc::new(RefCell::new(DialogHost::new()));
    host.borrow_mut().open(HostedImageSize::new(ImageSizeValues::new(original).resampling(resampling).method(Resample::Bilinear), build));
    let shown = host.clone();
    let mut fixture = Fixture::new(move |ui| shown.borrow_mut().run(ui));
    fixture.room(vec2(1400.0, 1000.0)).settle();
    (fixture, host)
}

fn fields(host: &Host) -> Value {
    host.borrow().get::<HostedImageSize>().unwrap().json_fields().unwrap()
}

fn set(fixture: &Fixture, host: &Host, field: &str, value: Value) {
    let id = host.borrow().get::<HostedImageSize>().unwrap().id();
    host.borrow_mut().set_json_field(fixture.ctx(), id, field, value).unwrap();
}

struct Case {
    key: &'static str,
    pixels: PixelSize,
    width: f64,
    height: f64,
    unit: UnitKind,
    ppi: f64,
}
const CASES: [Case; 12] = [
    Case { key: "pixels960x640", pixels: PixelSize::new(853, 640), width: 853.0, height: 640.0, unit: UnitKind::Pixels, ppi: 144.0 },
    Case { key: "pixels1024x768", pixels: PixelSize::new(1024, 768), width: 1024.0, height: 768.0, unit: UnitKind::Pixels, ppi: 72.0 },
    Case { key: "pixels1136x640", pixels: PixelSize::new(853, 640), width: 853.0, height: 640.0, unit: UnitKind::Pixels, ppi: 144.0 },
    Case { key: "pixels1366x768", pixels: PixelSize::new(1024, 768), width: 1024.0, height: 768.0, unit: UnitKind::Pixels, ppi: 72.0 },
    Case { key: "a4", pixels: PixelSize::new(2480, 1860), width: 210.0, height: 157.5, unit: UnitKind::Millimetres, ppi: 300.0 },
    Case { key: "a6", pixels: PixelSize::new(1240, 930), width: 105.0, height: 78.75, unit: UnitKind::Millimetres, ppi: 300.0 },
    Case { key: "legal", pixels: PixelSize::new(2550, 1913), width: 8.5, height: 6.375, unit: UnitKind::Inches, ppi: 300.0 },
    Case { key: "letter", pixels: PixelSize::new(2550, 1913), width: 8.5, height: 6.375, unit: UnitKind::Inches, ppi: 300.0 },
    Case { key: "inches4x6", pixels: PixelSize::new(1200, 900), width: 4.0, height: 3.0, unit: UnitKind::Inches, ppi: 300.0 },
    Case { key: "inches5x7", pixels: PixelSize::new(1500, 1125), width: 5.0, height: 3.75, unit: UnitKind::Inches, ppi: 300.0 },
    Case { key: "inches8x10", pixels: PixelSize::new(2400, 1800), width: 8.0, height: 6.0, unit: UnitKind::Inches, ppi: 300.0 },
    Case { key: "inches11x14", pixels: PixelSize::new(3300, 2475), width: 11.0, height: 8.25, unit: UnitKind::Inches, ppi: 300.0 },
];

fn assert_case(fixture: &Fixture, host: &Host, case: &Case) {
    let actual = fields(host);
    assert_eq!(actual["fitTo"], json!(case.key));
    assert!((actual["width"].as_f64().unwrap() - case.width).abs() < 1e-8, "{}: {actual}", case.key);
    assert!((actual["height"].as_f64().unwrap() - case.height).abs() < 1e-8, "{}: {actual}", case.key);
    assert_eq!(actual["unit"], json!(case.unit));
    assert_eq!(actual["resolution"], json!(case.ppi));
    assert_eq!(actual["constrain"], json!(true));
    let mut dialog = host.borrow_mut();
    let result = dialog.get_mut::<HostedImageSize>().unwrap().confirm(fixture.ctx()).unwrap();
    assert_eq!(result.size, case.pixels, "{}", case.key);
}

#[trial]
fn image_fit_to_keyboard_walks_measured_presets_and_skips_unavailable_rows() {
    let (mut fixture, host) = rig(true);
    assert_eq!(fields(&host)["fitTo"], json!("originalSize"));
    let tree = fixture.tree();
    assert_eq!(tree.name_of(tree.focused_key()), Some("Width"), "the established opening focus remains Width");
    let fit = fixture.by_label("Fit To").unwrap();
    let width = fixture.by_label("Width").unwrap();
    let dimensions = fixture.texts().iter().find(|run| run.text.contains('×') && run.text.contains("400")).unwrap().rect;
    assert!(dimensions.bottom() <= fit.rect.top() && fit.rect.bottom() <= width.rect.top(), "Fit To sits between Dimensions and Width");
    fixture.access(AccessActionKind::Focus, &fit).settle();
    for case in &CASES {
        fixture.key(Key::ArrowDown, Modifiers::NONE).settle();
        assert_case(&fixture, &host, case);
        assert!(host.borrow().is_open::<HostedImageSize>(), "stepping the dropdown does not accept the dialog");
    }
    fixture.key(Key::ArrowDown, Modifiers::NONE).settle();
    assert_eq!(fields(&host)["fitTo"], json!("custom"), "unavailable Load/Save/Delete and separators are skipped");
    fixture.key(Key::ArrowUp, Modifiers::NONE).settle();
    assert_case(&fixture, &host, &CASES[11]);
    let ok = fixture.by_label("OK").unwrap();
    fixture.click(&ok).settle();
    let result = host.borrow_mut().take::<HostedImageSize>().and_then(DialogResult::ok).unwrap();
    assert_eq!(result.size, CASES[11].pixels);
    assert_eq!(result.pixels_per_inch, 300.0);
}

#[trial]
fn image_fit_to_open_preview_escape_preserves_the_full_hosted_state() {
    for opening_choice in ["originalSize", "letter"] {
        let (mut fixture, host) = rig(true);
        set(&fixture, &host, "fitTo", json!(opening_choice));
        set(&fixture, &host, "scaleStyles", json!(false));
        fixture.settle();
        let before = fields(&host);
        let result = host.borrow_mut().get_mut::<HostedImageSize>().unwrap().confirm(fixture.ctx()).unwrap();
        let fit = fixture.by_label("Fit To").unwrap();
        fixture.access(AccessActionKind::Focus, &fit).settle();
        assert_eq!(fixture.tree().focused_key(), fit.node, "the real selector holds focus before raw keyboard input");
        fixture.key(Key::ArrowDown, Modifiers::ALT).settle();
        assert!(!fixture.by_role(Role::LIST_BOX).is_empty(), "Alt+Down opens the actual selector list");
        fixture.key(Key::Home, Modifiers::NONE).key(Key::ArrowDown, Modifiers::NONE).settle();
        let preview = fixture.by_label("960 × 640 px 144 ppi").unwrap();
        assert_eq!(fixture.tree().selected_of(preview.node), Some(true), "the open selector really previews the first pixel preset");
        fixture.key(Key::Escape, Modifiers::NONE).settle();
        assert!(fixture.by_role(Role::LIST_BOX).is_empty(), "Escape dismisses the preview list");
        assert!(host.borrow().is_open::<HostedImageSize>(), "the parent dialog stays open");
        assert_eq!(fields(&host), before, "preview cancellation keeps dimensions, resolution, units, method, lock, styles and Fit To choice");
        assert_eq!(host.borrow_mut().get_mut::<HostedImageSize>().unwrap().confirm(fixture.ctx()).unwrap(), result);
    }
}

#[trial]
fn image_fit_to_open_commits_and_named_playback_still_apply_the_selected_preset() {
    for route in ["keyboard", "pointer", "named"] {
        let (mut fixture, host) = rig(true);
        if route == "named" {
            set(&fixture, &host, "fitTo", json!(CASES[0].key));
            fixture.settle();
        } else {
            let fit = fixture.by_label("Fit To").unwrap();
            fixture.access(AccessActionKind::Focus, &fit).settle();
            fixture.key(Key::ArrowDown, Modifiers::ALT).settle();
            assert!(!fixture.by_role(Role::LIST_BOX).is_empty());
            if route == "keyboard" {
                fixture.key(Key::Home, Modifiers::NONE).key(Key::ArrowDown, Modifiers::NONE).key(Key::Enter, Modifiers::NONE).settle();
            } else {
                let choice = fixture.by_label("960 × 640 px 144 ppi").unwrap();
                fixture.click(&choice).settle();
            }
            assert!(fixture.by_role(Role::LIST_BOX).is_empty(), "a committed {route} choice closes the list");
        }
        assert_case(&fixture, &host, &CASES[0]);
        assert!(host.borrow().is_open::<HostedImageSize>(), "choosing by {route} does not accept the parent");
    }
}

#[trial]
fn image_fit_to_manual_and_named_field_edits_become_custom() {
    for field in ["Width", "Height", "Resolution", "method"] {
        let (mut fixture, host) = rig(true);
        set(&fixture, &host, "fitTo", json!("letter"));
        fixture.settle();
        if field == "method" {
            fixture.key(Key::Num7, Modifiers::ALT).settle();
        } else {
            let target = fixture.by_label(field).unwrap();
            fixture.click(&target).key(Key::A, Modifiers::COMMAND).type_text("5").key(Key::Tab, Modifiers::NONE).settle();
        }
        assert_eq!(fields(&host)["fitTo"], json!("custom"), "{field}");
    }
    for (field, value) in
        [("width", json!(8.501)), ("height", json!(6.376)), ("resolution", json!(144)), ("resample", json!(Resample::NearestNeighbor))]
    {
        let (fixture, host) = rig(true);
        set(&fixture, &host, "fitTo", json!("letter"));
        set(&fixture, &host, field, value);
        assert_eq!(fields(&host)["fitTo"], json!("custom"), "named {field}");
    }
}

#[trial]
fn image_fit_to_original_restores_document_and_alt_reset_restores_opening_values() {
    let (mut fixture, host) = rig(true);
    let opening = fields(&host);
    set(&fixture, &host, "fitTo", json!("letter"));
    set(&fixture, &host, "resample", json!(Resample::NearestNeighbor));
    set(&fixture, &host, "fitTo", json!("originalSize"));
    let original = fields(&host);
    assert_eq!(original["fitTo"], json!("originalSize"));
    assert_eq!(original["resolution"], json!(72.0));
    assert_eq!(original["resample"], json!(Resample::NearestNeighbor), "Original does not change an unmeasured method choice");
    let result = host.borrow_mut().get_mut::<HostedImageSize>().unwrap().confirm(fixture.ctx()).unwrap();
    assert_eq!(result.size, ORIGINAL);
    set(&fixture, &host, "fitTo", json!("a4"));
    fixture.settle();
    fixture.hold(Modifiers::ALT).idle(2);
    let reset = fixture.by_label("Reset").unwrap();
    fixture.click(&reset).idle(2);
    fixture.hold(Modifiers::NONE).settle();
    assert_eq!(fields(&host), opening, "Alt+Reset restores the original choice and all opening state");
    assert!(host.borrow().is_open::<HostedImageSize>());
}

#[trial]
fn image_fit_to_preserves_resample_off_and_refuses_unavailable_choices_atomically() {
    let (mut fixture, host) = rig(false);
    let before = fields(&host);
    let id = host.borrow().get::<HostedImageSize>().unwrap().id();
    for key in CASES.iter().map(|case| case.key).chain(["autoResolution", "loadPreset", "savePreset", "deletePreset", "missing"]) {
        assert!(host.borrow_mut().set_json_field(fixture.ctx(), id, "fitTo", json!(key)).is_err(), "{key}");
        assert_eq!(fields(&host), before, "{key}: no partial resolution or unit change");
    }
    let fit = fixture.by_label("Fit To").unwrap();
    fixture.access(AccessActionKind::Focus, &fit).settle();
    fixture.key(Key::ArrowDown, Modifiers::NONE).settle();
    assert_eq!(fields(&host)["fitTo"], json!("custom"));
    let result = host.borrow_mut().get_mut::<HostedImageSize>().unwrap().confirm(fixture.ctx()).unwrap();
    assert_eq!(result.size, ORIGINAL);
    assert_eq!(result.resample, None);
    assert_eq!(result.pixels_per_inch, 72.0);
}

#[trial]
fn image_fit_to_retains_half_pixel_paper_dimensions_through_resolution_changes() {
    for (original, fitted, doubled, width) in [
        (PixelSize::new(117, 200), PixelSize::new(1931, 3300), PixelSize::new(3861, 6600), 6.435),
        (ORIGINAL, PixelSize::new(2550, 1913), PixelSize::new(5100, 3825), 8.5),
    ] {
        let (mut fixture, host) = rig_size(original, true);
        set(&fixture, &host, "fitTo", json!("letter"));
        fixture.settle();
        assert!((fields(&host)["width"].as_f64().unwrap() - width).abs() < 1e-12, "the hosted field retains the fitted paper width");
        assert_eq!(host.borrow_mut().get_mut::<HostedImageSize>().unwrap().confirm(fixture.ctx()).unwrap().size, fitted);
        let resolution = fixture.by_label("Resolution").unwrap();
        fixture.click(&resolution).key(Key::A, Modifiers::COMMAND).type_text("600").key(Key::Tab, Modifiers::NONE).settle();
        assert_eq!(fields(&host)["resolution"], json!(600.0), "real numeric input changes resolution");
        assert_eq!(host.borrow_mut().get_mut::<HostedImageSize>().unwrap().confirm(fixture.ctx()).unwrap().size, doubled);
        assert!((fields(&host)["width"].as_f64().unwrap() - width).abs() < 1e-12);
        set(&fixture, &host, "resolution", json!(300));
        fixture.settle();
        assert_eq!(
            host.borrow_mut().get_mut::<HostedImageSize>().unwrap().confirm(fixture.ctx()).unwrap().size,
            fitted,
            "returning to the fitting ppi keeps the same rounding"
        );
    }
}

#[trial]
fn image_fit_to_genuine_manual_dimensions_discard_the_fitted_paper_anchor() {
    for (unit, width, doubled) in [(UnitKind::Pixels, 1932.0, 3864), (UnitKind::Inches, 6.5, 3900)] {
        let (mut fixture, host) = rig_size(PixelSize::new(117, 200), true);
        set(&fixture, &host, "fitTo", json!("letter"));
        set(&fixture, &host, "unit", json!(unit));
        set(&fixture, &host, "width", json!(width));
        assert_eq!(fields(&host)["fitTo"], json!("custom"));
        set(&fixture, &host, "unit", json!(UnitKind::Inches));
        set(&fixture, &host, "resolution", json!(600));
        fixture.settle();
        let result = host.borrow_mut().get_mut::<HostedImageSize>().unwrap().confirm(fixture.ctx()).unwrap();
        assert_eq!(result.size.width, doubled, "a real {unit:?} edit owns the resulting physical width");
        assert!((fields(&host)["width"].as_f64().unwrap() - 6.435).abs() > 1e-6, "the old paper width must not return");
    }
}

#[trial]
fn image_fit_to_rounding_does_not_relax_ordinary_paper_validation() {
    use craft_ui::patterns::form_dialogs::LinkedSize;
    let mut ordinary = LinkedSize::new(PixelSize::new(1931, 3300)).opening_resolution(300.0).paper(Some([6.435, 11.0]));
    assert!(ordinary.set_unit(UnitKind::Inches));
    assert!((ordinary.width() - 1931.0 / 300.0).abs() < 1e-12, "ordinary paper still requires its exact existing pixel-rounding match");
    ordinary.set_resolution(600.0);
    assert_eq!(ordinary.pixels(), PixelSize::new(3862, 6600), "the Fit To anchor does not change New Document's ordinary paper path");
}

#[trial]
fn image_fit_to_unlinked_edits_preserve_the_other_sides_exact_paper_size() {
    for (original, label, entered, untouched, paper, expected) in [
        (ORIGINAL, "Width", "8.6", "height", 6.375, PixelSize::new(5160, 3825)),
        (PixelSize::new(117, 200), "Height", "11.1", "width", 6.435, PixelSize::new(3861, 6660)),
    ] {
        let (mut fixture, host) = rig_size(original, true);
        set(&fixture, &host, "fitTo", json!("letter"));
        set(&fixture, &host, "constrain", json!(false));
        fixture.settle();
        assert!((fields(&host)[untouched].as_f64().unwrap() - paper).abs() < 1e-12);
        let side = fixture.by_label(label).unwrap();
        fixture.click(&side).key(Key::A, Modifiers::COMMAND).type_text(entered).key(Key::Tab, Modifiers::NONE).settle();
        assert_eq!(fields(&host)["constrain"], json!(false));
        assert!((fields(&host)[untouched].as_f64().unwrap() - paper).abs() < 1e-12, "editing {label} leaves the other physical side untouched");
        let resolution = fixture.by_label("Resolution").unwrap();
        fixture.click(&resolution).key(Key::A, Modifiers::COMMAND).type_text("600").key(Key::Tab, Modifiers::NONE).settle();
        let result = host.borrow_mut().get_mut::<HostedImageSize>().unwrap().confirm(fixture.ctx()).unwrap();
        assert_eq!(result.size, expected, "{label}: resolution uses the retained unrounded pixels only for the untouched side");
        assert!((fields(&host)[untouched].as_f64().unwrap() - paper).abs() < 1e-12);
    }
}

#[trial]
fn image_fit_to_equal_unlinked_edits_keep_both_retained_sides() {
    for (field, value) in [("width", 8.5), ("height", 6.375)] {
        let (mut fixture, host) = rig(true);
        set(&fixture, &host, "fitTo", json!("letter"));
        set(&fixture, &host, "constrain", json!(false));
        set(&fixture, &host, field, json!(value));
        set(&fixture, &host, "resolution", json!(600));
        fixture.settle();
        let result = host.borrow_mut().get_mut::<HostedImageSize>().unwrap().confirm(fixture.ctx()).unwrap();
        assert_eq!(result.size, PixelSize::new(5100, 3825), "equal {field} input invalidates neither fitted side");
        assert_eq!(fields(&host)["width"], json!(8.5));
        assert_eq!(fields(&host)["height"], json!(6.375));
    }
}

#[trial]
fn image_fit_to_relinked_invalidated_axis_uses_ordinary_linked_scaling() {
    for (edited, value, intact, paper, unlinked, linked) in [
        ("width", 8.6, "height", 6.375, PixelSize::new(2580, 1913), PixelSize::new(2580, 1935)),
        ("height", 6.4, "width", 8.5, PixelSize::new(2550, 1920), PixelSize::new(2560, 1920)),
    ] {
        let (mut fixture, host) = rig(true);
        set(&fixture, &host, "fitTo", json!("letter"));
        set(&fixture, &host, "constrain", json!(false));
        set(&fixture, &host, edited, json!(value));
        fixture.settle();
        assert_eq!(host.borrow_mut().get_mut::<HostedImageSize>().unwrap().confirm(fixture.ctx()).unwrap().size, unlinked);
        assert_eq!(fields(&host)[edited], json!(value));
        assert_eq!(fields(&host)[intact], json!(paper), "the other axis retains its exact physical fit");
        set(&fixture, &host, "constrain", json!(true));
        // An equal edit of the intact axis remains a no-op even after relinking.
        set(&fixture, &host, intact, json!(paper));
        assert_eq!(host.borrow_mut().get_mut::<HostedImageSize>().unwrap().confirm(fixture.ctx()).unwrap().size, unlinked);
        // The hosted setter deliberately submits equal values: the invalidated
        // side must now apply the opening ratio to its paired dimension.
        set(&fixture, &host, edited, json!(value));
        fixture.settle();
        assert_eq!(host.borrow_mut().get_mut::<HostedImageSize>().unwrap().confirm(fixture.ctx()).unwrap().size, linked);
        assert_eq!(fields(&host)[edited], json!(value));
        assert_eq!(fields(&host)["constrain"], json!(true));
    }
}

#[trial]
fn image_fit_to_two_manual_sides_return_to_ordinary_linked_edit_behavior() {
    use craft_ui::patterns::form_dialogs::LinkedSize;
    for edits in [[("width", 8.6), ("height", 6.4)], [("height", 6.4), ("width", 8.6)]] {
        let (mut fixture, host) = rig(true);
        set(&fixture, &host, "fitTo", json!("letter"));
        set(&fixture, &host, "constrain", json!(false));
        let mut ordinary = LinkedSize::new(ORIGINAL).opening_resolution(300.0);
        assert!(ordinary.set_unit(UnitKind::Inches));
        ordinary.lock(false);
        for (field, value) in edits {
            set(&fixture, &host, field, json!(value));
            if field == "width" {
                ordinary.set_width(value);
            } else {
                ordinary.set_height(value);
            }
        }
        assert_eq!(host.borrow_mut().get_mut::<HostedImageSize>().unwrap().confirm(fixture.ctx()).unwrap().size, PixelSize::new(2580, 1920));
        set(&fixture, &host, "constrain", json!(true));
        ordinary.lock(true);
        // No fitted axis remains: reapplying the current width follows the ordinary linked size policy.
        set(&fixture, &host, "width", json!(8.6));
        ordinary.set_width(8.6);
        assert_eq!(ordinary.pixels(), PixelSize::new(2580, 1935));
        assert_eq!(host.borrow_mut().get_mut::<HostedImageSize>().unwrap().confirm(fixture.ctx()).unwrap().size, ordinary.pixels());
        set(&fixture, &host, "resolution", json!(600));
        ordinary.set_resolution(600.0);
        fixture.settle();
        assert_eq!(host.borrow_mut().get_mut::<HostedImageSize>().unwrap().confirm(fixture.ctx()).unwrap().size, ordinary.pixels());
    }
}

#[trial]
fn a_committed_fit_starts_new_typed_intent_without_carrying_previous_side_edits() {
    let (fixture, host) = rig(true);
    set(&fixture, &host, "constrain", json!(false));
    set(&fixture, &host, "width", json!(500));
    set(&fixture, &host, "height", json!(350));
    let previous = host.borrow_mut().get_mut::<HostedImageSize>().unwrap().confirm(fixture.ctx()).unwrap();
    assert!(!previous.accepted_typed.unwrap().constrained);

    set(&fixture, &host, "fitTo", json!("a4"));
    let fitted = host.borrow_mut().get_mut::<HostedImageSize>().unwrap().confirm(fixture.ctx()).unwrap();
    assert!(fitted.linked && fitted.typed.is_none() && fitted.accepted_typed.is_none());

    set(&fixture, &host, "width", json!(200.0));
    let edited = host.borrow_mut().get_mut::<HostedImageSize>().unwrap().confirm(fixture.ctx()).unwrap();
    assert!(edited.accepted_typed.unwrap().constrained, "an edit after the fit is not tied to the previous two side edits");
}

#[trial]
fn disabling_resample_after_a_pixel_fit_restores_the_last_physical_fit_unit() {
    let (mut fixture, host) = rig(true);
    set(&fixture, &host, "fitTo", json!("a4"));
    set(&fixture, &host, "fitTo", json!("pixels960x640"));
    fixture.settle();
    assert_eq!(fields(&host)["unit"], json!(UnitKind::Pixels));

    let on = fixture.by_label("Resample").unwrap();
    fixture.click(&on).settle();
    let after = fields(&host);
    assert_eq!(after["unit"], json!(UnitKind::Millimetres));
    assert!(after["resample"].is_null());
    assert_eq!(after["fitTo"], json!("custom"));
}
