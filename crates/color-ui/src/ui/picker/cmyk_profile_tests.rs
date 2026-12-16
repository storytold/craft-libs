//! CMYK values remembered under one profile stay visible until a field edit uses the current profile.

use craft_cms::convert::CmykConverter;
use craft_color_ui::ui::{ColorPickerDialog, PickedColor};
use craft_theme::Srgba;
use craft_ui::dialog::DialogResult;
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
    let dialog = ColorPickerDialog::new("ink", "Ink", opening.color)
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
