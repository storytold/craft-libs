//! #14392: PhotoCraft's tone samples and signed controls, with opt-in hosted keyboard policy.
use craft_imaging::ui::adjust::{ColorBalance, ColorBalanceEditor, HostedAdjustDialog};
use craft_ui::testing::access::name;
use craft_ui::{
    contract::{Bind, Role, Show as _},
    dialog::{ButtonPlace, DialogHost, DialogResult},
    runtime::focus::Initial,
    testing::{Fixture, Target, trial},
};
use egui::{Key, Modifiers, Vec2};
use std::{cell::RefCell, rc::Rc};

type Dialog = HostedAdjustDialog<ColorBalance>;
fn start(opt_in: bool) -> (Fixture, Rc<RefCell<DialogHost>>) {
    start_with_key(opt_in.then_some('p'))
}

fn start_with_key(key: Option<char>) -> (Fixture, Rc<RefCell<DialogHost>>) {
    start_config(key, false)
}

fn start_config(key: Option<char>, with_side: bool) -> (Fixture, Rc<RefCell<DialogHost>>) {
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let shown = host.clone();
    let mut fixture = Fixture::new(move |ui| shown.borrow_mut().run(ui));
    fixture.room(Vec2::new(1200.0, 900.0));
    let value = ColorBalance { midtones: [31.0, -24.0, 0.0], ..Default::default() };
    let dialog = Dialog::new("balance-layout", "Color Balance", value, |ui, value, cx| {
        ColorBalanceEditor::new("Color Balance", Bind::bound(value)).context(cx.context).show(ui);
        None
    });
    let dialog = if let Some(key) = key { dialog.button_place(ButtonPlace::Side).initial_focus(Initial::Field).preview_key(key) } else { dialog };
    let dialog = if with_side {
        dialog.side_controls(|ui, _| {
            craft_ui::buttons::Button::new("Side setting").show(ui);
        })
    } else {
        dialog
    };
    host.borrow_mut().open(dialog);
    fixture.idle(10);
    (fixture, host)
}
fn field(f: &Fixture, label: &str) -> Target {
    f.by_role(Role::SPIN_BUTTON).into_iter().find(|node| name(f.tree(), node.node) == Some(label)).expect("the translated number field")
}
fn value(host: &Rc<RefCell<DialogHost>>) -> ColorBalance {
    *host.borrow().get::<Dialog>().unwrap().value()
}

#[trial]
fn color_balance_signed_fields_and_initial_selection_replace_the_opening_value() {
    let (mut f, host) = start(true);
    let first = field(&f, "Cyan · Red");
    assert_eq!(f.tree().focused_key(), first.node, "the actual editable field owns opening focus");
    assert_eq!(f.tree().value_of(first.node), Some("+31"));
    assert_eq!(f.tree().value_of(field(&f, "Magenta · Green").node), Some("-24"));
    assert_eq!(f.tree().value_of(field(&f, "Yellow · Blue").node), Some("0"));
    f.type_text("7").key(Key::Tab, Modifiers::NONE).settle();
    assert_eq!(value(&host).midtones[0], 7.0, "typing replaces the selected opening number");
    assert_eq!(f.tree().value_of(field(&f, "Cyan · Red").node), Some("+7"));
}

#[trial]
fn moving_a_balance_slider_focuses_its_number_for_a_precise_correction() {
    let (mut f, host) = start(true);
    let slider = f.by_role(Role::SLIDER).into_iter().find(|target| name(f.tree(), target.node) == Some("Cyan · Red")).unwrap();
    f.drag(&slider, Vec2::new(-35.0, 0.0)).settle();
    assert_ne!(value(&host).midtones[0], 31.0);
    assert_eq!(f.tree().focused_key(), field(&f, "Cyan · Red").node);
    f.type_text("8").key(Key::Tab, Modifiers::NONE).settle();
    assert_eq!(value(&host).midtones[0], 8.0);
}

#[trial]
fn color_balance_text_and_sample_hit_areas_select_tones_and_arrows_still_work() {
    let (mut f, host) = start(true);
    let shadow = f.by_label("Shadows").unwrap();
    f.click_at(egui::pos2(shadow.rect.right() - shadow.rect.height() / 3.0, shadow.rect.center().y)).settle();
    assert_eq!(f.tree().value_of(field(&f, "Cyan · Red").node), Some("0"));
    let field = field(&f, "Cyan · Red");
    f.click(&field).type_text("-9").key(Key::Tab, Modifiers::NONE).settle();
    assert_eq!(value(&host).shadows[0], -9.0, "label selection edits shadows only");
    assert_eq!(value(&host).midtones[0], 31.0);
    let highlights = f.by_label("Highlights").unwrap();
    f.click_at(egui::pos2(highlights.rect.left() + highlights.rect.height() * 1.5, highlights.rect.center().y)).settle();
    assert_eq!(f.tree().toggled_of(f.by_label("Highlights").unwrap().node), Some(craft_behavior::Mixed::Same(true)));
    // Pointer activation chooses the tone; it is not a request for keyboard focus.
    let indicator = f.by_label("Highlights").unwrap();
    f.click(&indicator).settle();
    assert_eq!(f.tree().toggled_of(indicator.node), Some(craft_behavior::Mixed::Same(true)), "the indicator selects its tone");
    // Use the documented native Tab path, not a synthetic request_focus: a stacked SliderField
    // visits its editable field then its slider, and the preceding RadioGroup is one Tab stop.
    let numeric = self::field(&f, "Cyan · Red");
    f.click(&numeric).settle();
    assert_eq!(f.tree().focused_key(), numeric.node, "the real editable field owns focus");
    f.key(Key::Tab, Modifiers::NONE).settle();
    let slider =
        f.by_role(Role::SLIDER).into_iter().find(|target| name(f.tree(), target.node) == Some("Cyan · Red")).expect("the first row's slider");
    assert_eq!(f.tree().focused_key(), slider.node, "Tab reaches the slider from its field");
    f.key(Key::Tab, Modifiers::SHIFT).settle();
    assert_eq!(f.tree().focused_key(), numeric.node, "Shift+Tab returns to its numeric field");
    f.key(Key::Tab, Modifiers::SHIFT).settle();
    assert_eq!(f.tree().focused_key(), indicator.node, "normal reverse Tab enters the selected tone group");
    f.key(Key::ArrowLeft, Modifiers::NONE).settle();
    let midtones = f.by_label("Midtones").unwrap();
    assert_eq!(f.tree().focused_key(), midtones.node, "the grouped arrow moves real focus before selection");
    // RadioGroup's native contract is focus with arrows, select with Space/Enter.
    f.key(Key::Space, Modifiers::NONE).settle();
    assert_eq!(f.tree().toggled_of(f.by_label("Midtones").unwrap().node), Some(craft_behavior::Mixed::Same(true)));

    // In addition to the original row-coordinate checks above, activate the actual painted sample.
    // This distinguishes hitting the white swatch from coincidentally hitting nearby label text.
    let shapes = f.frame_shapes();
    let highlights = f.by_label("Highlights").unwrap();
    let text = f.texts().iter().find(|text| text.text == "Highlights").expect("the actually painted Highlights label").rect;
    // AccessKit bounds describe the indicator, not its label's decorative sample. Find the sample
    // in the painted gap between that indicator and its text, instead of guessing an x offset.
    let between =
        egui::Rect::from_min_max(egui::pos2(highlights.rect.right(), highlights.rect.top()), egui::pos2(text.left(), highlights.rect.bottom()));
    let sample = shapes
        .into_iter()
        .find_map(|shape| match shape {
            egui::Shape::Rect(rect)
                if rect.fill == egui::Color32::WHITE && rect.corner_radius == egui::CornerRadius::ZERO && between.contains_rect(rect.rect) =>
            {
                Some(rect.rect)
            }
            _ => None,
        })
        .expect("the actual painted white sample between the Highlights indicator and text");
    f.click_at(sample.center()).settle();
    assert_eq!(
        f.tree().toggled_of(f.by_label("Highlights").unwrap().node),
        Some(craft_behavior::Mixed::Same(true)),
        "the sample itself selects its tone"
    );
    let _ = f.frame_shapes();
    let text = f.texts().iter().find(|text| text.text == "Shadows").expect("the actually painted Shadows label").rect;
    f.click_at(text.center()).settle();
    assert_eq!(
        f.tree().toggled_of(f.by_label("Shadows").unwrap().node),
        Some(craft_behavior::Mixed::Same(true)),
        "the text label itself selects its tone"
    );
    assert_eq!(f.tree().value_of(self::field(&f, "Cyan · Red").node), Some("-9"));
}

#[trial]
fn color_balance_side_actions_follow_the_editor_and_preview_is_a_scoped_access_key() {
    let (mut f, host) = start(true);
    f.os(craft_host::target::Os::Windows).idle(2);
    let _ = f.frame_shapes();
    let hint = f.texts().iter().find(|text| text.text == "Alt+P").expect("the painted platform-formatted shortcut hint").rect;
    let preview_bounds = f.by_label("Preview").unwrap().rect;
    assert!(hint.left() > preview_bounds.right(), "the visible chord sits beside Preview");
    assert!(hint.y_range().intersects(preview_bounds.y_range()), "the chord shares the Preview row");
    let first = field(&f, "Cyan · Red");
    let ok = f.by_label("OK").unwrap();
    let cancel = f.by_label("Cancel").unwrap();
    let preview = f.by_label("Preview").unwrap();
    assert!(ok.rect.left() > first.rect.right(), "actions occupy their own side column");
    assert!(cancel.rect.center().y > ok.rect.center().y && preview.rect.center().y > cancel.rect.center().y);
    assert_eq!(f.tree().access_key_of(preview.node), Some('P'));
    f.key(Key::P, Modifiers::ALT).settle();
    assert!(!host.borrow().get::<Dialog>().unwrap().is_previewing());
    assert!(craft_ui::runtime::frame::take_output(f.ctx()).announcements.iter().any(|text| text.trim_end_matches('\u{200b}') == "Preview off"));
    assert_eq!(value(&host).midtones[0], 31.0, "the preview key doesn't edit the selected number");
    f.key(Key::P, Modifiers::ALT).settle();
    assert!(host.borrow().get::<Dialog>().unwrap().is_previewing());
    assert!(craft_ui::runtime::frame::take_output(f.ctx()).announcements.iter().any(|text| text.trim_end_matches('\u{200b}') == "Preview on"));
}

#[trial]
fn side_controls_keep_the_shared_preview_shortcut_hint_and_announcement() {
    let (mut f, host) = start_config(Some('p'), true);
    f.os(craft_host::target::Os::Windows).idle(2);
    let side = f.by_label("Side setting").expect("side control");
    let cancel = f.by_label("Cancel").unwrap();
    let preview = f.by_label("Preview").unwrap();
    assert!(cancel.rect.center().y < side.rect.center().y && side.rect.center().y < preview.rect.center().y);
    assert_eq!(f.tree().access_key_of(preview.node), Some('P'));
    let _ = f.frame_shapes();
    assert!(f.texts().iter().any(|text| text.text == "Alt+P"), "the shortcut is visible with side controls");
    for _ in 0..20 {
        if f.tree().focused_key() == side.node {
            break;
        }
        f.key(Key::Tab, Modifiers::NONE).settle();
    }
    assert_eq!(f.tree().focused_key(), side.node, "the added control remains keyboard-reachable");
    f.key(Key::P, Modifiers::ALT).settle();
    assert_eq!(f.tree().focused_key(), side.node, "the Preview access key does not steal focus from the editor controls");
    assert!(!host.borrow().get::<Dialog>().unwrap().is_previewing());
    assert_eq!(f.tree().toggled_of(f.by_label("Preview").unwrap().node), Some(craft_behavior::Mixed::Same(false)));
    assert!(craft_ui::runtime::frame::take_output(f.ctx()).announcements.iter().any(|text| text.trim_end_matches('\u{200b}') == "Preview off"));
    assert_eq!(value(&host).midtones, [31.0, -24.0, 0.0], "Preview is display state, not an adjustment");
    f.key(Key::P, Modifiers::ALT).settle();
    assert!(host.borrow().get::<Dialog>().unwrap().is_previewing());
}

#[trial]
fn a_modeless_tool_in_the_same_host_does_not_veto_modal_preview() {
    use craft_ui::patterns::form_dialogs::{DialogFields, HostedParamDialog, Param, ParamDialog, ParamKind};
    let (mut f, host) = start(true);
    let tool = HostedParamDialog::new(f.ctx(), "preview-tool", DialogFields::new(), |fields| {
        ParamDialog::new("preview-tool", "Tool window", vec![Param::new("tool", "Tool option", ParamKind::bool(false))]).values(Bind::bound(fields))
    })
    .modeless();
    host.borrow_mut().open(tool);
    f.settle();
    assert_eq!(host.borrow().open_dialogs().len(), 2);
    f.key(Key::P, Modifiers::ALT).settle();
    assert!(!host.borrow().get::<Dialog>().unwrap().is_previewing(), "the modal still owns Alt+P");
    f.key(Key::P, Modifiers::ALT).settle();
    assert!(host.borrow().get::<Dialog>().unwrap().is_previewing());
}

#[trial]
fn color_balance_unsupported_preview_key_has_no_hint_capture_or_access_key() {
    let (mut f, host) = start_with_key(Some('\u{2603}'));
    f.os(craft_host::target::Os::Windows).idle(2);
    let _ = f.frame_shapes();
    assert!(!f.texts().iter().any(|text| text.text.starts_with("Alt+")));
    let preview = f.by_label("Preview").unwrap();
    assert_eq!(f.tree().access_key_of(preview.node), None);
    f.key(Key::P, Modifiers::ALT).settle();
    assert!(host.borrow().get::<Dialog>().unwrap().is_previewing());
    f.click(&preview).settle();
    assert!(!host.borrow().get::<Dialog>().unwrap().is_previewing());
}

#[trial]
fn color_balance_ok_escape_and_alt_reset_keep_the_normal_form_contract() {
    let (mut f, host) = start(true);
    f.type_text("8").key(Key::Tab, Modifiers::NONE).settle();
    f.hold(Modifiers::ALT).idle(2);
    let reset = f.by_label("Reset").unwrap();
    f.click(&reset).hold(Modifiers::NONE).settle();
    assert_eq!(value(&host).midtones, [31.0, -24.0, 0.0], "generic hosted Reset restores its opening value");
    f.key(Key::Enter, Modifiers::NONE).settle();
    assert!(matches!(host.borrow_mut().take::<Dialog>(), Some(DialogResult::Ok(_))));
    let (mut f, host) = start(true);
    f.key(Key::Escape, Modifiers::NONE).settle();
    assert_eq!(host.borrow_mut().take::<Dialog>(), Some(DialogResult::Cancel));
}

#[trial]
fn a_host_without_the_preview_key_opt_in_keeps_its_existing_footer_and_keys() {
    let (mut f, host) = start(false);
    let _ = f.frame_shapes();
    assert!(!f.texts().iter().any(|text| text.text == "Alt+P"), "the default host adds no shortcut hint");
    let ok = f.by_label("OK").unwrap();
    let first = field(&f, "Cyan · Red");
    assert!(ok.rect.top() > first.rect.bottom(), "the default keeps footer actions");
    f.key(Key::P, Modifiers::ALT).settle();
    assert!(host.borrow().get::<Dialog>().unwrap().is_previewing());
}

#[trial]
fn color_balance_preview_shortcut_does_not_reach_under_a_child_dialog() {
    use craft_imaging::ui::adjust::{BrightnessContrast, BrightnessContrastEditor};
    let (mut f, host) = start(true);
    let parent = host.borrow().open_dialogs().first().expect("the modal").id;
    host.borrow_mut().open_child(
        HostedAdjustDialog::new("child-balance-test", "Other adjustment", BrightnessContrast::default(), |ui, value, cx| {
            BrightnessContrastEditor::new("Other adjustment", Bind::bound(value)).context(cx.context).show(ui);
            None::<()>
        }),
        parent,
    );
    // The child is on the host stack now, but the previous overlay pass still names the parent.
    f.key(Key::P, Modifiers::ALT).settle();
    assert!(host.borrow().get::<Dialog>().unwrap().is_previewing(), "the parent ignores the handoff key");
    f.idle(8).key(Key::P, Modifiers::ALT).settle();
    assert!(host.borrow().get::<Dialog>().unwrap().is_previewing(), "the lower Color Balance ignores keys in the child modal");
    f.key(Key::Escape, Modifiers::NONE).settle();
    f.key(Key::P, Modifiers::ALT).settle();
    assert!(!host.borrow().get::<Dialog>().unwrap().is_previewing(), "its key works again after the child closes");
    let first = field(&f, "Cyan · Red");
    f.click(&first).key(Key::F10, Modifiers::SHIFT).settle();
    assert!(!craft_ui::runtime::overlay::open_popups(f.ctx()).is_empty(), "the field's ordinary edit popup is open");
    f.key(Key::P, Modifiers::ALT).settle();
    assert!(!host.borrow().get::<Dialog>().unwrap().is_previewing(), "a popup retains its keys instead of toggling the covered dialog");
}
