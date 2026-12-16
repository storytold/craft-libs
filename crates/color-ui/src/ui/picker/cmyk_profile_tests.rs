//! CMYK values remembered under one profile stay visible until a field edit uses the current profile.

use craft_cms::convert::CmykConverter;
use craft_color_ui::ui::{ColorPickerDialog, PickedColor};
use craft_theme::Srgba;
use craft_ui::dialog::DialogResult;
use craft_ui::testing::focus::AccessActionKind;
use craft_ui::testing::trial;

use super::test_rig::Rig;

fn divergent_converters() -> (CmykConverter, CmykConverter) {
    let display = CmykConverter::coated().clone();
    let profile = craft_cms::synth::cmyk_profile(&craft_cms::synth::CmykParams {
        description: "Picker mounted edit profile".into(),
        tvi: [0.26, 0.26, 0.26, 0.3],
        grid_a2b: 5,
        grid_b2a: 9,
        ..Default::default()
    })
    .expect("small synthetic profile builds");
    let edit = CmykConverter::new(std::sync::Arc::new(profile)).expect("profile links to sRGB");
    (display, edit)
}

fn mounted_dialog(display: &CmykConverter, edit: &CmykConverter) -> Rig {
    let inks = [80.0, 20.0, 10.0, 5.0];
    let rgb = display.to_srgb([0.8, 0.2, 0.1, 0.05]);
    let opening = PickedColor::cmyk(Srgba::rgb(rgb[0], rgb[1], rgb[2]), inks);
    let dialog = ColorPickerDialog::new("foreground", "Ink", opening.color)
        .kept(opening.model.unwrap())
        .cmyk(display)
        .cmyk_for_edits(edit)
        .web_colors_remembered(false);
    Rig::open_dialog(dialog)
}

#[trial]
fn unchanged_accept_keeps_remembered_channels_under_display_profile() {
    let (display, edit) = divergent_converters();
    let mut rig = mounted_dialog(&display, &edit);
    assert_eq!(rig.text("Cyan"), "80", "the mounted CMYK field shows the remembered ink channel");
    rig.enter();
    let answer = rig.dialogs.borrow_mut().take::<ColorPickerDialog>().expect("accepted result");
    let DialogResult::Ok(result) = answer else { panic!("the mounted dialog accepts unchanged input") };
    assert!(!result.cmyk_edited);
    assert_eq!(result.picked.model.unwrap().values[0], 80.0);
    let display_rgb = display.to_srgb([0.8, 0.2, 0.1, 0.05]);
    assert_eq!(result.picked.color.to_rgb_array(), display_rgb, "unchanged acceptance retains its opening display colour");
}

#[trial]
fn field_edit_and_edit_back_use_edit_profile_and_cancel_has_no_answer() {
    let (display, edit) = divergent_converters();
    let mut rig = mounted_dialog(&display, &edit);
    assert_eq!(rig.text("Cyan"), "80", "the field starts from the old profile's remembered channel");
    rig.type_tab("Cyan", "30");
    rig.type_tab("Cyan", "80");
    assert!(rig.is_open(), "field edits leave the picker open for confirmation");
    rig.enter();
    let answer = rig.dialogs.borrow_mut().take::<ColorPickerDialog>().expect("accepted result");
    let DialogResult::Ok(result) = answer else { panic!("the mounted dialog accepts edited input") };
    assert!(result.cmyk_edited, "editing back to the opening numbers retains sticky edit intent");
    let edited_rgb = edit.to_srgb([0.8, 0.2, 0.1, 0.05]);
    assert_eq!(result.picked.color.to_rgb_array(), edited_rgb, "edited-back channels convert through the edit profile");

    let mut cancelled = mounted_dialog(&display, &edit);
    cancelled.type_tab("Cyan", "30");
    cancelled.fixture.key(egui::Key::Escape, egui::Modifiers::NONE).settle();
    assert!(matches!(cancelled.dialogs.borrow_mut().take::<ColorPickerDialog>(), Some(DialogResult::Cancel)), "Cancel returns no edited result");
}

#[trial]
fn same_value_accesskit_set_cmyk_edit_uses_the_edit_profile() {
    let (display, edit) = divergent_converters();
    let mut rig = mounted_dialog(&display, &edit);
    assert_eq!(rig.text("Cyan"), "80");
    let cyan = rig.field("Cyan");
    rig.fixture.access(AccessActionKind::SetValue(80.0), &cyan).settle();
    rig.enter();

    let answer = rig.dialogs.borrow_mut().take::<ColorPickerDialog>().expect("accepted result");
    let DialogResult::Ok(result) = answer else { panic!("the mounted dialog accepts the explicit same-value edit") };
    assert!(result.cmyk_edited, "an explicit AccessKit numeric Set is edit intent even when its displayed value is unchanged");
    assert_eq!(result.picked.model.unwrap().values[0], 80.0);
    let edit_rgb = edit.to_srgb([0.8, 0.2, 0.1, 0.05]);
    assert_eq!(result.picked.color.to_rgb_array(), edit_rgb, "the first equal-value AccessKit Set is converted through the edit profile immediately");
    assert_ne!(result.picked.color.to_rgb_array(), display.to_srgb([0.8, 0.2, 0.1, 0.05]));
}

#[trial]
fn typing_the_same_cmyk_value_and_leaving_by_tab_is_not_an_edit() {
    let (display, edit) = divergent_converters();
    let mut rig = mounted_dialog(&display, &edit);
    rig.type_tab("Cyan", "80");
    rig.enter();

    let answer = rig.dialogs.borrow_mut().take::<ColorPickerDialog>().expect("accepted result");
    let DialogResult::Ok(result) = answer else { panic!("the mounted dialog accepts unchanged input") };
    assert!(!result.cmyk_edited, "ordinary unchanged typing does not imply an explicit edit event");
    assert_eq!(result.picked.model.unwrap().values[0], 80.0);
    assert_eq!(result.picked.color.to_rgb_array(), display.to_srgb([0.8, 0.2, 0.1, 0.05]));
    assert_ne!(result.picked.color.to_rgb_array(), edit.to_srgb([0.8, 0.2, 0.1, 0.05]));
}

#[trial]
fn web_color_snapping_keeps_cmyk_field_edit_provenance_after_model_changes() {
    let (display, edit) = divergent_converters();
    let mut rig = mounted_dialog(&display, &edit);
    rig.web_colors(true);
    rig.type_tab("Cyan", "30");
    rig.enter();

    let answer = rig.dialogs.borrow_mut().take::<ColorPickerDialog>().expect("accepted result");
    let DialogResult::Ok(result) = answer else { panic!("the mounted dialog accepts the web-snapped value") };
    assert!(result.cmyk_edited, "the real CMYK field edit survives the later RGB web-safe snap");
    assert!(result.picked.model.as_ref().is_none_or(|model| model.model != "cmyk"), "the final snapped colour need not retain a CMYK model");
    assert_eq!(result.picked.color.to_rgb_array(), crate::web_safe(result.picked.color.to_rgb_array()));
}

#[trial]
fn compare_restore_of_opening_cmyk_is_not_a_cmyk_field_edit() {
    let (display, edit) = divergent_converters();
    let mut rig = mounted_dialog(&display, &edit);
    rig.type_tab("Hex color", "00FF00");
    let restore = rig.fixture.by_label("Restore current color").expect("the mounted compare restore control");
    rig.fixture.click(&restore);
    rig.fixture.settle();
    rig.enter();

    let answer = rig.dialogs.borrow_mut().take::<ColorPickerDialog>().expect("accepted result");
    let DialogResult::Ok(result) = answer else { panic!("the mounted dialog accepts the restored opening colour") };
    assert!(!result.cmyk_edited, "restoring the opening CMYK model does not imply a CMYK field edit");
    assert_eq!(result.picked.model.unwrap().values[0], 80.0);
}
