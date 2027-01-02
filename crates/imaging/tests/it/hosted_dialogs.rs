//! The Layer Style and adjustment dialogs on a `DialogHost`: they open there, answer with their value at OK and
//! Cancel at Escape, and hand the app what they ask for.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::{Arc, Mutex};

use craft_imaging::layer_style::{
    Contour, ContourPoint, EffectId, EffectInstance, EffectKind, LayerStyle, LayerStyleDraft, LayerStylePage, StyleParams,
};
use craft_imaging::ui::adjust::{BrightnessContrast, BrightnessContrastEditor, CurvesPanel, HostedAdjustDialog, ToneChannels, ToneCurves, ToneSpace};
use craft_imaging::ui::color_range::{ColorRangeValue, HostedColorRange};
use craft_imaging::ui::curve::Curve;
use craft_imaging::ui::layer_style::{ContourEditorDialog, ContourRequest, HostedLayerStyle, LayerStyleAsk};
use craft_ui::contract::Role;
use craft_ui::dialog::{DialogHost, DialogResult, HeldOk, StackDialog, dialog_id};
use craft_ui::runtime::env::Label;
use craft_ui::runtime::measure;
use craft_ui::testing::{Fixture, check_host_reset, trial};
use egui::{Key, Modifiers, Vec2};

/// A fixture that runs `host` every pass.
fn fixture(host: &Rc<RefCell<DialogHost>>) -> Fixture {
    let shown = Rc::clone(host);
    let mut fixture = Fixture::new(move |ui| shown.borrow_mut().run(ui));
    fixture.room(Vec2::new(1400.0, 1000.0));
    fixture
}

fn layer_style() -> HostedLayerStyle {
    let mut draft = LayerStyleDraft::new(LayerStyle::default());
    draft.page = LayerStylePage::Styles;
    HostedLayerStyle::new("Layer Style", draft, vec!["R".to_owned(), "G".to_owned(), "B".to_owned()])
}

#[trial]
fn hosted_layer_style_queues_its_asks_and_answers_with_its_style() {
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let mut fixture = fixture(&host);
    host.borrow_mut().open(layer_style());
    fixture.idle(10);
    let new_style = fixture.by_label("New Style…").expect("the Styles page offers New Style…");
    fixture.click(&new_style).idle(4);
    let asks = host.borrow_mut().get_mut::<HostedLayerStyle>().map(HostedLayerStyle::take_asks);
    assert_eq!(asks, Some(vec![LayerStyleAsk::NewStyle]), "New Style… waits for the app");

    let shadow = EffectInstance { id: EffectId(1), kind: EffectKind::DropShadow, on: true, params: StyleParams::default() };
    if let Some(dialog) = host.borrow_mut().get_mut::<HostedLayerStyle>() {
        dialog.draft_mut().style.effects.push(shadow.clone());
    }
    let ok = fixture.by_label("OK").expect("the OK button");
    fixture.click(&ok).idle(4);
    let effects = host.borrow_mut().take::<HostedLayerStyle>().and_then(DialogResult::ok).map(|answer| answer.style.effects);
    assert_eq!(effects, Some(vec![shadow]), "OK answers with the draft's style, the app's answers included");

    host.borrow_mut().open(layer_style());
    fixture.idle(10).key(Key::Escape, Modifiers::NONE).idle(4);
    assert_eq!(host.borrow_mut().take::<HostedLayerStyle>(), Some(DialogResult::Cancel), "a reopened dialog cancels at Escape");
}

/// What the app changes in the draft before the first pass is an edit: a Reset restores the draft that the dialog was made
/// with, and its name.
#[trial]
fn a_reset_takes_back_what_the_app_changed_in_the_layer_style_before_the_first_pass() {
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let mut fixture = fixture(&host);
    let ctx = fixture.ctx().clone();
    let mut dialog = layer_style().name("Sky");
    let shadow = EffectInstance { id: EffectId(1), kind: EffectKind::DropShadow, on: true, params: StyleParams::default() };
    dialog.draft_mut().style.effects.push(shadow);
    dialog.draft_mut().name = Some("Clouds".to_owned());
    let id = host.borrow_mut().open(dialog);
    fixture.idle(6);
    let held = || {
        let host = host.borrow();
        let draft = host.get_by_id::<HostedLayerStyle>(id).expect("the dialog is open").draft();
        (draft.name.clone(), draft.style.effects.len(), host.can_reset_by_id(id))
    };
    assert_eq!(held(), (Some("Clouds".to_owned()), 1, true), "the first pass keeps the changes as edits");
    assert!(host.borrow_mut().reset_by_id(&ctx, id), "the dialog has a Reset");
    fixture.idle(4);
    assert_eq!(held(), (Some("Sky".to_owned()), 0, false), "the name and the style are the given ones");
}

/// The name that the app gives after it changed the draft is the only part of the draft that it adds to what Reset restores.
#[trial]
fn a_name_given_after_a_change_of_the_draft_leaves_the_change_an_edit() {
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let mut fixture = fixture(&host);
    let ctx = fixture.ctx().clone();
    let mut dialog = layer_style();
    let opening_preview = dialog.draft().preview;
    let shadow = EffectInstance { id: EffectId(1), kind: EffectKind::DropShadow, on: true, params: StyleParams::default() };
    dialog.draft_mut().style.effects.push(shadow);
    dialog.draft_mut().preview = !opening_preview;
    let id = host.borrow_mut().open(dialog.name("Sky"));
    let held = || {
        let host = host.borrow();
        let draft = host.get_by_id::<HostedLayerStyle>(id).expect("the dialog is open").draft();
        (draft.name.clone(), draft.style.effects.len(), draft.preview, host.can_reset_by_id(id))
    };
    fixture.idle(6);
    assert_eq!(held(), (Some("Sky".to_owned()), 1, !opening_preview, true), "the changes are edits");
    assert!(host.borrow_mut().reset_by_id(&ctx, id), "the dialog has a Reset");
    fixture.idle(4);
    assert_eq!(held(), (Some("Sky".to_owned()), 0, opening_preview, false), "the draft is the given one, with the name");
}

/// A refused list leaves the style without the effect one of its pages added, and asks the app for nothing.
#[trial]
fn a_refused_list_leaves_the_layer_style_and_asks_nothing() {
    let ctx = egui::Context::default();
    let mut dialog = layer_style();
    let shadow = EffectInstance { id: EffectId(1), kind: EffectKind::DropShadow, on: true, params: StyleParams::default() };
    dialog.draft_mut().style.effects.push(shadow);
    let before = dialog.draft().clone();
    let contour = serde_json::json!({ "effect": EffectId(1).key(), "key": "contour" });
    let list = [("page", serde_json::json!("innerShadow")), ("editContour", contour), ("noSuchField", serde_json::json!(1))]
        .map(|(field, value)| (field.to_owned(), value));
    let refused = dialog.set_json_fields(&ctx, &list);
    assert!(refused.as_ref().is_err_and(|message| message.contains("noSuchField")), "the unknown field refuses the list: {refused:?}");
    assert_eq!(*dialog.draft(), before, "the effect and the page are gone");
    assert_eq!(dialog.take_asks(), Vec::new(), "the contour editor is not asked for");
}

type Adjust = HostedAdjustDialog<BrightnessContrast, &'static str>;

/// A dialog the user has not edited is still unedited after a refused list; without the refused field it is edited.
#[trial]
fn a_refused_list_leaves_an_adjustment_dialog_unedited() {
    let ctx = egui::Context::default();
    let mut dialog = brightness_contrast();
    let before = *dialog.value();
    let list = [("contrast", 0.0), ("noSuchField", 1.0)].map(|(field, value)| (field.to_owned(), serde_json::json!(value)));
    let refused = dialog.set_json_fields(&ctx, &list);
    assert!(refused.as_ref().is_err_and(|message| message.contains("noSuchField")), "the unknown field refuses the list: {refused:?}");
    assert_eq!((*dialog.value(), dialog.edited()), (before, false));
    assert_eq!(dialog.set_json_fields(&ctx, &list[..1]), Ok(()));
    assert!(dialog.edited(), "a taken list is an edit");
}

fn brightness_contrast() -> Adjust {
    let value = BrightnessContrast { brightness: 20.0, contrast: -10.0, legacy: false };
    HostedAdjustDialog::new("image.adjustments.brightnessContrast", "Brightness/Contrast", value, |ui, value, cx| {
        BrightnessContrastEditor::new("Brightness/Contrast", craft_ui::contract::Bind::bound(value)).context(cx.context).show(ui);
        Some("shown")
    })
}

#[trial]
fn a_hosted_adjustment_dialog_previews_and_answers_with_its_value() {
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let mut fixture = fixture(&host);
    host.borrow_mut().open(brightness_contrast());
    fixture.idle(10);
    assert!(fixture.by_label("Brightness/Contrast").is_some(), "the dialog shows on the host");
    let asks = host.borrow_mut().get_mut::<Adjust>().map(Adjust::take_asks).unwrap_or_default();
    assert!(!asks.is_empty() && asks.iter().all(|ask| *ask == "shown"), "the editor's asks wait for the app");

    let preview = fixture.by_label("Preview").expect("the Preview box");
    fixture.click(&preview).idle(4);
    assert_eq!(host.borrow().get::<Adjust>().map(Adjust::is_previewing), Some(false), "the Preview box turns preview off");

    // The automation path: the value's serde fields, then a refused unknown field.
    let id = dialog_id("image.adjustments.brightnessContrast");
    let ctx = fixture.ctx().clone();
    let set = host.borrow_mut().set_json_field(&ctx, id, "contrast", serde_json::json!(35.0));
    assert_eq!(set, Ok(()), "the value's field takes a number");
    let refused = host.borrow_mut().set_json_field(&ctx, id, "noSuchField", serde_json::json!(1));
    assert!(refused.is_err(), "an unknown field is refused");
    // The view fields the dialog keeps beside its value take the same path and read back.
    let set = host.borrow_mut().set_json_field(&ctx, id, "channel", serde_json::json!(2.0));
    let read = host.borrow().get::<Adjust>().and_then(|dialog| dialog.json_fields()).map(|fields| fields["channel"].clone());
    assert_eq!((set, read), (Ok(()), Some(serde_json::json!(2))), "a channel written with a zero fraction");
    for (field, value) in [("channel", serde_json::json!(1)), ("picker", serde_json::json!("gray")), ("preview", serde_json::json!(false))] {
        let set = host.borrow_mut().set_json_field(&ctx, id, field, value.clone());
        assert_eq!(set, Ok(()), "{field} is a field of the dialog");
        let read = host.borrow().get::<Adjust>().and_then(|dialog| dialog.json_fields()).map(|fields| fields[field].clone());
        assert_eq!(read, Some(value), "{field} reads back");
    }
    fixture.idle(4);
    let ok = fixture.by_label("OK").expect("the OK button");
    fixture.click(&ok).idle(4);
    let contrast = host.borrow_mut().take::<Adjust>().and_then(DialogResult::ok).map(|value| value.contrast);
    assert_eq!(contrast, Some(35.0), "OK answers with the value");

    host.borrow_mut().open(brightness_contrast());
    fixture.idle(10).key(Key::Escape, Modifiers::NONE).idle(4);
    assert_eq!(host.borrow_mut().take::<Adjust>(), Some(DialogResult::Cancel), "Escape cancels a reopened dialog");
}

// The dialog's own edited signal: false at open, after a preview toggle and after a seed; true after an editor change,
// and after a field set of the value.
#[trial]
fn an_adjustment_dialog_counts_editor_changes_and_sets_as_edits_but_not_seeds_or_preview() {
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let mut fixture = fixture(&host);
    let id = host.borrow_mut().open(brightness_contrast());
    fixture.idle(10);
    let edited = |host: &Rc<RefCell<DialogHost>>| host.borrow().get::<Adjust>().map(Adjust::edited);
    assert_eq!(edited(&host), Some(false), "a dialog opens unedited");
    let preview = fixture.by_label("Preview").expect("the Preview box");
    fixture.click(&preview).idle(4);
    if let Some(dialog) = host.borrow_mut().get_mut::<Adjust>() {
        dialog.seed(BrightnessContrast { brightness: 0.0, contrast: 0.0, legacy: false });
    }
    fixture.idle(4);
    assert_eq!(edited(&host), Some(false), "a preview toggle and a seed are not edits");
    let slider = fixture.by_role(craft_ui::contract::Role::SLIDER).first().cloned().expect("the Brightness slider");
    fixture.drag(&slider, Vec2::new(slider.rect.width() / 4.0, 0.0)).settle();
    assert_eq!(edited(&host), Some(true), "an editor change is an edit");

    let host = Rc::new(RefCell::new(DialogHost::new()));
    let mut again = self::fixture(&host);
    host.borrow_mut().open(brightness_contrast());
    again.idle(10);
    let ctx = again.ctx().clone();
    assert_eq!(host.borrow_mut().set_json_field(&ctx, id, "contrast", serde_json::json!(0.0)), Ok(()));
    assert_eq!(edited(&host), Some(true), "a field set of the value is an edit");
}

// A seed after the open moves the Reset baseline: Reset stays disabled after the seed, and after an edit it returns
// the value to the seed, not to the value the dialog opened with.
#[trial]
fn a_seed_moves_the_reset_baseline() {
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let mut fixture = fixture(&host);
    host.borrow_mut().open(brightness_contrast());
    fixture.idle(10);
    let seeded = BrightnessContrast { brightness: 5.0, contrast: 5.0, legacy: false };
    if let Some(dialog) = host.borrow_mut().get_mut::<Adjust>() {
        dialog.seed(seeded);
    }
    fixture.idle(4).hold(Modifiers::ALT).idle(2);
    let reset = fixture.by_label("Reset").expect("Alt turns Cancel into Reset");
    assert!(fixture.tree().is_disabled_key(reset.node), "a seed is the baseline: nothing to reset");
    fixture.hold(Modifiers::NONE).idle(2);

    let slider = fixture.by_role(craft_ui::contract::Role::SLIDER).first().cloned().expect("the Brightness slider");
    fixture.drag(&slider, Vec2::new(slider.rect.width() / 4.0, 0.0)).settle();
    let value = |host: &Rc<RefCell<DialogHost>>| host.borrow().get::<Adjust>().map(|dialog| *dialog.value());
    assert_ne!(value(&host), Some(seeded), "the drag edits the value");
    fixture.hold(Modifiers::ALT).idle(2);
    let reset = fixture.by_label("Reset").expect("Alt turns Cancel into Reset");
    assert!(!fixture.tree().is_disabled_key(reset.node), "an edit enables Reset");
    fixture.click(&reset).idle(2);
    fixture.hold(Modifiers::NONE).settle();
    assert_eq!(value(&host), Some(seeded), "Reset returns to the seed");
}

/// Layer Style's page is a part of what it resets: a page that adds an effect goes, and its effect with it.
#[trial]
fn the_host_resets_each_dialog_to_the_values_it_opened_with() {
    check_host_reset(
        |_| brightness_contrast(),
        &[("contrast", serde_json::json!(35.0)), ("brightness", serde_json::json!(5.0)), ("legacy", serde_json::json!(true))],
    );
    check_host_reset(
        |_| HostedColorRange::new("Color Range", ColorRangeValue::default(), [200, 100]),
        &[("invert", serde_json::json!(true)), ("fuzziness", serde_json::json!(90.0))],
    );
    check_host_reset(|_| layer_style(), &[("page", serde_json::json!("blendingOptions")), ("page", serde_json::json!("innerShadow"))]);
}

/// An adjustment whose Reset sets its own values (`reset_with`) gets those from the host's Reset too, from the opening value
/// as well, and the Reset is an edit. A seed is the value that the next Reset restores.
#[trial]
fn a_reset_of_the_host_sets_the_adjustments_own_target_or_its_seed() {
    let (neutral, seeded) =
        (BrightnessContrast { brightness: 0.0, contrast: 0.0, legacy: false }, BrightnessContrast { brightness: 5.0, contrast: 5.0, legacy: false });
    for (dialog, target) in [(brightness_contrast().reset_with(move |_, _| neutral), neutral), (brightness_contrast(), seeded)] {
        let host = Rc::new(RefCell::new(DialogHost::new()));
        let mut fixture = fixture(&host);
        let ctx = fixture.ctx().clone();
        let id = host.borrow_mut().open(dialog);
        fixture.idle(10);
        let held = || host.borrow().get::<Adjust>().map(|dialog| (*dialog.value(), dialog.edited()));
        if target == seeded {
            host.borrow_mut().get_mut::<Adjust>().expect("the dialog is open").seed(seeded);
            assert!(!host.borrow().can_reset_by_id(id), "a seed leaves nothing to reset");
            assert_eq!(host.borrow_mut().set_json_field(&ctx, id, "contrast", serde_json::json!(35.0)), Ok(()));
        }
        assert!(host.borrow().can_reset_by_id(id), "the value is not {target:?}");
        assert!(host.borrow_mut().reset_by_id(&ctx, id), "the dialog has a Reset");
        assert_eq!(held(), Some((target, true)), "the Reset sets the value and is an edit");
        fixture.idle(4);
        assert_eq!(held(), Some((target, true)), "the next passes keep it");
        assert!(!host.borrow().can_reset_by_id(id), "nothing is left to reset");
    }
}

/// A Reset of the host ends the drag of a slider. The opening value stays, also at the release, when an earlier edit had
/// changed the value that the drag began with.
#[trial]
fn a_reset_of_the_host_during_a_slider_drag_leaves_the_opening_adjustment() {
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let mut fixture = fixture(&host);
    let ctx = fixture.ctx().clone();
    let dialog = brightness_contrast();
    let opening = *dialog.value();
    let id = host.borrow_mut().open(dialog);
    fixture.idle(10);
    assert_eq!(host.borrow_mut().set_json_field(&ctx, id, "contrast", serde_json::json!(35.0)), Ok(()));
    fixture.idle(4);
    let value = || host.borrow().get::<Adjust>().map(|dialog| *dialog.value()).expect("the dialog is open");
    let tree = fixture.tree();
    let slider = fixture.by_role(Role::SLIDER).into_iter().find(|seen| tree.name_of(seen.node) == Some("Brightness")).expect("the Brightness slider");
    let (from, by) = (slider.center(), Vec2::new(slider.rect.width() * 0.25, 0.0));
    fixture.drag_hold_at(from, by);
    let dragged = value();
    assert_eq!(dragged.contrast, 35.0, "the drag keeps the earlier edit");
    assert_ne!(dragged.brightness, opening.brightness, "the drag moves Brightness");

    assert!(host.borrow_mut().reset_by_id(&ctx, id), "the dialog has a Reset");
    fixture.idle(4);
    assert_eq!(value(), opening, "the opening value stays while the button is held");
    fixture.release_at(from + by).idle(2);
    assert_eq!(value(), opening, "the release changes nothing");
    assert!(!host.borrow().can_reset_by_id(id), "nothing is left to reset");
}

/// A fixture that shows `host` every pass, after a measuring run when it is `measured`, as a host inside a measured body
/// shows. The list holds what the contour editor said of a change in each pass once the host had shown it.
fn contour_fixture(host: &Rc<RefCell<DialogHost>>, measured: bool) -> (Fixture, Rc<RefCell<Vec<bool>>>) {
    let told = Rc::new(RefCell::new(Vec::new()));
    let (shown, asked) = (Rc::clone(host), Rc::clone(&told));
    let mut fixture = Fixture::new(move |ui| {
        if measured {
            let ctx = ui.ctx().clone();
            let builder = egui::UiBuilder::new().sizing_pass().invisible();
            measure::run(&ctx, || ui.scope_builder(builder, |ui| shown.borrow_mut().run(ui)));
        }
        shown.borrow_mut().run(ui);
        asked.borrow_mut().extend(shown.borrow().get::<ContourEditorDialog>().map(ContourEditorDialog::changed));
    });
    fixture.room(Vec2::new(1400.0, 1000.0));
    (fixture, told)
}

/// The contour editor's Reset through the host gives the contour it opened with back. The editor says that the contour
/// changed, at once and in the next pass, as it does for an edit. A Reset that finds nothing to restore is no change.
#[trial]
fn a_reset_of_the_host_restores_the_contour() {
    let point = |input: f32, output: f32| ContourPoint { input, output, corner: true };
    let contour = Contour { name: "Custom".into(), points: vec![point(0.0, 0.0), point(0.5, 0.5), point(1.0, 1.0)] };
    for measured in [false, true] {
        let host = Rc::new(RefCell::new(DialogHost::new()));
        let (mut fixture, told) = contour_fixture(&host, measured);
        let ctx = fixture.ctx().clone();
        let id = host.borrow_mut().open(ContourEditorDialog::new(ContourRequest::new("contour", contour.clone())));
        fixture.idle(10).settle();
        let middle = fixture.by_label("Point 2 of 3").expect("the middle point");
        fixture.drag(&middle, Vec2::new(0.0, middle.rect.height())).settle();
        let held =
            || host.borrow().get::<ContourEditorDialog>().map(|dialog| (dialog.current().clone(), dialog.changed())).expect("the editor is open");
        let (edited, changed) = held();
        assert!(edited.points[1].output < 0.5, "measured {measured}: the drag lowers the middle point: {edited:?}");
        assert!(!changed, "measured {measured}: the passes after the drag change nothing");

        for restores in [true, false] {
            let case = format!("measured {measured}, an edited contour {restores}");
            told.borrow_mut().clear();
            assert_eq!(host.borrow().can_reset_by_id(id), restores, "{case}: whether there is something to reset");
            assert!(host.borrow_mut().reset_by_id(&ctx, id), "{case}: the editor has a Reset");
            assert_eq!(held(), (contour.clone(), restores), "{case}: the contour is the opening one before the next pass");
            fixture.idle(3);
            let told = told.borrow();
            assert_eq!(told.first(), Some(&restores), "{case}: whether the next pass tells a change");
            assert!(told.len() > 1 && !told[1..].contains(&true), "{case}: the passes after it tell none: {told:?}");
        }
    }
}

/// New puts the focus into the field of the name it asks for, also in a host that is measured before it shows.
#[trial]
fn new_in_the_contour_editor_focuses_the_name() {
    for measured in [false, true] {
        let host = Rc::new(RefCell::new(DialogHost::new()));
        let (mut fixture, _) = contour_fixture(&host, measured);
        host.borrow_mut().open(ContourEditorDialog::new(ContourRequest::new("contour", Contour::linear())));
        fixture.idle(10).settle();
        let focused = |fixture: &Fixture| fixture.tree().name_of(fixture.tree().focused_key()).map(str::to_owned);
        assert_ne!(focused(&fixture).as_deref(), Some("Name"), "measured {measured}: the editor opens without a name field");
        let new = fixture.by_label("New…").expect("the New button");
        fixture.click(&new).settle();
        assert_eq!(focused(&fixture).as_deref(), Some("Name"), "measured {measured}: the name field has the focus");
    }
}

// A dialog given a JSON form lists the form's keys for its value, with the dialog's own fields beside them, and the
// form sees the edited signal.
#[trial]
fn an_adjustment_dialog_with_a_json_form_lists_the_forms_keys() {
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let mut fixture = fixture(&host);
    let form = |value: &BrightnessContrast, edited: bool| {
        let mut params = serde_json::Map::new();
        params.insert("b".to_owned(), serde_json::json!(value.brightness));
        params.insert("edited".to_owned(), serde_json::json!(edited));
        params
    };
    let id = host.borrow_mut().open(brightness_contrast().json_form(form));
    fixture.idle(10);
    let fields = || host.borrow().get::<Adjust>().and_then(|dialog| dialog.json_fields()).unwrap_or_default();
    let listed = fields();
    assert_eq!((listed["b"].clone(), listed["edited"].clone()), (serde_json::json!(20.0), serde_json::json!(false)));
    assert!(listed.get("brightness").is_none(), "the serde form does not list beside the app's");
    assert_eq!(listed["preview"], serde_json::json!(true), "the dialog's own fields list beside the form");
    let ctx = fixture.ctx().clone();
    assert_eq!(host.borrow_mut().set_json_field(&ctx, id, "brightness", serde_json::json!(5.0)), Ok(()));
    let listed = fields();
    assert_eq!((listed["b"].clone(), listed["edited"].clone()), (serde_json::json!(5.0), serde_json::json!(true)));
}

/// Why the app refuses the held OK.
const REFUSED: &str = "The layer is locked.";

// OK of a held adjustment dialog files its value and waits with OK disabled; a refusal keeps the dialog open with OK
// enabled and the reason shown until the value changes; an accepted OK closes it with the value.
#[trial]
fn a_held_adjustment_ok_refused_stays_open_and_an_accepted_one_closes() {
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let mut fixture = fixture(&host);
    let id = host.borrow_mut().open(brightness_contrast().held_ok());
    fixture.idle(10);
    let on_dialog = |act: &mut dyn FnMut(&mut Adjust)| host.borrow_mut().get_mut::<Adjust>().map(act);

    let ok = fixture.by_label("OK").expect("the OK button");
    fixture.click(&ok).idle(4);
    let mut filed = None;
    on_dialog(&mut |dialog| filed = dialog.take_ok());
    assert_eq!(filed.map(|value| value.brightness), Some(20.0), "OK files the value");
    assert_eq!(host.borrow().held_state(id), Some(HeldOk::Waiting), "the filed OK waits for the app");
    let ok = fixture.by_label("OK").expect("the OK button");
    assert!(fixture.tree().is_disabled_key(ok.node), "OK waits disabled for the app's answer");

    on_dialog(&mut |dialog| dialog.answer_ok(Err(Label::from(REFUSED))));
    fixture.idle(4);
    assert!(host.borrow().is_open::<Adjust>(), "a refused OK keeps the dialog open");
    assert_eq!(host.borrow().held_state(id), Some(HeldOk::Refused(Label::from(REFUSED))));
    assert!(fixture.by_label(REFUSED).is_some(), "the refusal shows in the dialog");
    let ok = fixture.by_label("OK").expect("the OK button");
    assert!(!fixture.tree().is_disabled_key(ok.node), "a refusal enables OK again");
    on_dialog(&mut |dialog| dialog.value_mut().brightness = 5.0);
    fixture.idle(4);
    assert!(fixture.by_label(REFUSED).is_none(), "a changed value clears the refusal");

    let ctx = fixture.ctx().clone();
    assert!(!host.borrow_mut().confirm_by_id(&ctx, id), "confirm on a held dialog files the value and answers nothing yet");
    on_dialog(&mut |dialog| filed = dialog.take_ok());
    assert_eq!(filed.map(|value| value.brightness), Some(5.0), "confirm files the value as the button does");
    on_dialog(&mut |dialog| dialog.answer_ok(Ok(())));
    fixture.idle(4);
    let answered = host.borrow_mut().take_keyed::<Adjust>().and_then(|(result, _)| result.ok()).map(|value| value.brightness);
    assert_eq!(answered, Some(5.0), "the accepted OK closes the dialog with the held value");
}

/// The Curves value of the dialog trial: three points on the composite curve.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
struct Curves(ToneCurves);

impl Default for Curves {
    fn default() -> Self {
        let mut curves = ToneCurves::identity(&ToneChannels::of(ToneSpace::Rgb, false));
        curves.curves[0] = Curve::smooth(vec![[0.0, 0.0], [128.0, 160.0], [255.0, 255.0]]);
        Curves(curves)
    }
}

type CurvesDialog = HostedAdjustDialog<Curves, &'static str>;

// The dialog sizes its content column from what the editor takes, and the graph is a square picture that shows across
// that column: everything under it (its tone bar, the selected point's Input and Output, the hint) lies inside the
// dialog, not pushed past its edge.
#[trial]
fn the_curves_dialog_shows_the_tone_bar_the_point_fields_and_the_hint() {
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let mut fixture = fixture(&host);
    host.borrow_mut().open(CurvesDialog::new("image.adjustments.curves", "Curves", Curves::default(), |ui, value, cx| {
        let mut panel =
            CurvesPanel::new("Curves", craft_ui::contract::Bind::bound(&mut value.0), ToneChannels::of(ToneSpace::Rgb, false)).context(cx.context);
        if let Some(point) = cx.select_point {
            panel = panel.select(point);
        }
        let _ = panel.show(ui);
        None
    }));
    fixture.idle(10);
    if let Some(dialog) = host.borrow_mut().get_mut::<CurvesDialog>() {
        dialog.select_point(1);
    }
    fixture.settle();
    let dialog = fixture.by_role(Role::DIALOG).first().map(|dialog| dialog.rect).expect("the Curves dialog shows");
    let point = fixture.by_label("Point 2 of 3").expect("the middle point");
    let tree = fixture.tree();
    let graph = tree.parent_of_key(point.node).and_then(|graph| tree.bounds_of(graph)).expect("the graph holds its points");
    let input = fixture.by_label("Input").expect("the Input field").rect;
    let output = fixture.by_label("Output").expect("the Output field").rect;
    let hint = fixture.texts().iter().find(|text| text.text.starts_with("Click to add a point")).expect("the hint is painted").rect;
    for (part, rect) in [("the graph and its tone bar", graph), ("Input", input), ("Output", output), ("the hint", hint)] {
        assert!(dialog.contains_rect(rect), "{part} {rect:?} lies inside the dialog {dialog:?}");
    }
    assert!(input.top() >= graph.bottom() && hint.top() >= input.bottom(), "graph, fields, hint top to bottom: {graph:?} {input:?} {hint:?}");

    // The fields read the selected point, and Input moves it.
    let field = |fixture: &Fixture, name: &str| {
        let target = fixture.by_label(name).unwrap_or_else(|| panic!("the {name} field"));
        fixture.tree().value_of(target.node).map(str::to_owned)
    };
    assert_eq!(field(&fixture, "Input").as_deref(), Some("128"), "Input reads the selected point's input");
    assert_eq!(field(&fixture, "Output").as_deref(), Some("160"), "Output reads the selected point's output");
    let input = fixture.by_label("Input").expect("the Input field");
    fixture.click(&input).settle();
    // Tab commits the field; Enter would answer the dialog.
    fixture.key(Key::A, Modifiers::COMMAND).type_text("96");
    fixture.key(Key::Tab, Modifiers::NONE).settle();
    let point = host.borrow().get::<CurvesDialog>().and_then(|dialog| dialog.value().0.curves[0].points().map(|points| points[1]));
    assert_eq!(point, Some([96.0, 160.0]), "setting Input moves the point");
}

// In the Curves dialog Smooth is a worded footer button beside OK and Cancel, as Photoshop's dialog places it, not the
// mode row's icon (#9220): disabled while the curve has points, and in pencil mode a press smooths the drawn curve.
#[trial]
fn the_curves_dialog_smooths_from_a_footer_button() {
    use craft_imaging::ui::adjust::CurvesMode;
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let mut fixture = fixture(&host);
    host.borrow_mut().open(curves_with_smooth(Curves::default()));
    fixture.idle(10);
    let smooth = fixture.by_label("Smooth").expect("the footer's Smooth button");
    let ok = fixture.by_label("OK").expect("the OK button").rect;
    assert!((smooth.rect.center().y - ok.center().y).abs() < 1.0, "Smooth sits in the footer row with OK: {:?} {ok:?}", smooth.rect);
    assert!(fixture.texts().iter().any(|text| text.text == "Smooth"), "the footer's Smooth is a worded button");
    assert!(fixture.tree().is_disabled_key(smooth.node), "Smooth waits for a drawn curve");

    let bumpy: Vec<f32> = (0..=255).map(|level| (level as f32 + if level % 2 == 0 { 12.0 } else { -12.0 }).clamp(0.0, 255.0)).collect();
    if let Some(dialog) = host.borrow_mut().get_mut::<CurvesDialog>() {
        let value = &mut dialog.value_mut().0;
        value.mode = CurvesMode::Pencil;
        value.curves[0] = Curve::Map(bumpy.clone());
    }
    fixture.settle();
    let tree = fixture.tree();
    let buttons: Vec<_> = tree.with_role(Role::BUTTON).into_iter().filter_map(|key| tree.name_of(key)).collect();
    assert_eq!(buttons.iter().filter(|name| **name == "Smooth").count(), 1, "the dialog has one Smooth, in its footer: {buttons:?}");
    let smooth = fixture.by_label("Smooth").expect("the footer's Smooth button");
    assert!(!fixture.tree().is_disabled_key(smooth.node), "a drawn curve enables Smooth");
    fixture.click(&smooth).settle();
    let roughness = |map: &[f32]| map.windows(2).map(|pair| (pair[1] - pair[0]).abs()).sum::<f32>();
    let smoothed = host.borrow().get::<CurvesDialog>().and_then(|dialog| match &dialog.value().0.curves[0] {
        Curve::Map(map) => Some(roughness(map)),
        _ => None,
    });
    assert!(smoothed.is_some_and(|after| after < roughness(&bumpy)), "a press on Smooth smooths the drawn curve");
}

fn curves_with_smooth(opening: Curves) -> CurvesDialog {
    CurvesDialog::new("image.adjustments.curves", "Curves", opening, |ui, value, cx| {
        let _ = CurvesPanel::new("Curves", craft_ui::contract::Bind::bound(&mut value.0), ToneChannels::of(ToneSpace::Rgb, false))
            .context(cx.context)
            .footer_smooth(cx.pressed == Some(0))
            .show(ui);
        None
    })
    .footer_button(|ui, value, channel| CurvesPanel::smooth_button(ui, &value.0, channel))
}

#[trial]
fn a_reset_drops_a_waiting_curves_smooth_press() {
    use craft_imaging::ui::adjust::CurvesMode;

    let host = Rc::new(RefCell::new(DialogHost::new()));
    let mut fixture = fixture(&host);
    let mut opening = Curves::default();
    opening.0.mode = CurvesMode::Pencil;
    let bumpy: Vec<f32> = (0..=255).map(|level| (level as f32 + if level % 2 == 0 { 12.0 } else { -12.0 }).clamp(0.0, 255.0)).collect();
    opening.0.curves[0] = Curve::Map(bumpy);
    let id = host.borrow_mut().open(curves_with_smooth(opening.clone()));
    fixture.idle(6);
    let value = || host.borrow().get::<CurvesDialog>().map(|dialog| dialog.value().clone());
    let smooth = fixture.by_label("Smooth").expect("the footer's Smooth button");
    assert!(!fixture.tree().is_disabled_key(smooth.node), "the opening pencil curve enables Smooth");
    fixture.press(&smooth).release(&smooth);
    assert_eq!(value().as_ref(), Some(&opening), "Smooth waits for the next pass");

    assert!(host.borrow_mut().reset_by_id(fixture.ctx(), id), "Curves has a Reset");
    fixture.idle(4);
    assert_eq!(value().as_ref(), Some(&opening), "Reset keeps the opening pencil curve");
    assert!(!host.borrow().can_reset_by_id(id), "nothing is left to reset");
}

/// A Reset of the host while a value is typed into the Output field of a point leaves the opening curve, when an earlier
/// edit had changed the curve that the typing began with.
#[trial]
fn a_reset_of_the_host_while_an_output_is_typed_leaves_the_opening_curve() {
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let mut fixture = fixture(&host);
    let ctx = fixture.ctx().clone();
    let id = host.borrow_mut().open(curves_with_smooth(Curves::default()));
    fixture.idle(10).settle();
    let point = || host.borrow().get::<CurvesDialog>().and_then(|dialog| dialog.value().0.curves[0].points().map(|points| points[1]));
    let opening = point();
    let middle = fixture.by_label("Point 2 of 3").expect("the middle point");
    fixture.drag(&middle, Vec2::new(0.0, middle.rect.height())).settle();
    assert_ne!(point(), opening, "the drag moves the point, which stays selected");
    let output = fixture.by_label("Output").expect("the Output field of the selected point");
    fixture.click(&output).settle();
    fixture.key(Key::A, Modifiers::COMMAND).type_text("20");
    assert_eq!(point().map(|[_, output]| output), Some(20.0), "the typed output applies to the point");

    assert!(host.borrow_mut().reset_by_id(&ctx, id), "Curves has a Reset");
    fixture.idle(4);
    assert_eq!(point(), opening, "the opening curve stays");
    assert!(!host.borrow().can_reset_by_id(id), "nothing is left to reset");
}

// An editor's footer button reports its press to the editor and keeps the dialog open, whatever role it was built with.
#[trial]
fn an_editor_footer_button_keeps_the_dialog_open() {
    use craft_ui::sections::{DialogRole, FooterButton};
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let mut fixture = fixture(&host);
    let dialog = CurvesDialog::new("image.adjustments.curves", "Curves", Curves::default(), |ui, value, cx| {
        let _ = CurvesPanel::new("Curves", craft_ui::contract::Bind::bound(&mut value.0), ToneChannels::of(ToneSpace::Rgb, false))
            .context(cx.context)
            .footer_smooth(cx.pressed == Some(0))
            .show(ui);
        None
    })
    .footer_button(|_, _, _| FooterButton::new("Apply", DialogRole::Alternative));
    host.borrow_mut().open(dialog);
    fixture.idle(10);
    let apply = fixture.by_label("Apply").expect("the editor's footer button");
    fixture.click(&apply).settle();
    assert!(host.borrow().is_open::<CurvesDialog>(), "a footer button the editor added keeps the dialog open");
}

// A point at 100% sits on the plot's top edge, right under the Preset row. A press above it, inside its grab radius,
// takes the point rather than the dialog around the graph (storytold/photocraft#11530).
#[trial]
fn the_contour_editor_grabs_a_point_on_the_top_edge_from_above() {
    let point = |input: f32, output: f32| ContourPoint { input, output, corner: true };
    let contour = Contour { name: "Custom".into(), points: vec![point(0.0, 0.0), point(0.5, 1.0), point(1.0, 1.0)] };
    for (index, label) in [(1, "Point 2 of 3"), (2, "Point 3 of 3")] {
        let host = Rc::new(RefCell::new(DialogHost::new()));
        let mut fixture = fixture(&host);
        host.borrow_mut().open(ContourEditorDialog::new(ContourRequest::new("contour", contour.clone())));
        fixture.idle(10);
        fixture.settle();
        // The point's node covers its grab area: its grab radius each way from the point.
        let target = fixture.by_label(label).unwrap_or_else(|| panic!("{label} shows"));
        let above = target.center() - egui::vec2(0.0, target.rect.height() * 0.375);
        fixture.drag_at(above, egui::vec2(0.0, target.rect.height())).settle();
        let output = host.borrow().get::<ContourEditorDialog>().map(|dialog| dialog.current().points[index].output);
        assert!(output.is_some_and(|output| output < 1.0), "{label} pressed above and dragged down comes off the top: {output:?}");
    }
}

#[trial]
fn the_layer_style_preview_spans_the_button_column() {
    for scale in [1.0, 1.25, 1.5, 2.0] {
        let host = Rc::new(RefCell::new(DialogHost::new()));
        let mut fixture = fixture(&host);
        fixture.pixels_per_point(scale);
        let painted = Arc::new(Mutex::new(None));
        let capture = Arc::clone(&painted);
        host.borrow_mut().open(layer_style().preview_thumb(move |cx, rect, _| {
            *capture.lock().unwrap() = Some((rect, cx.painter.clip_rect()));
            cx.checker(rect);
        }));
        fixture.idle(10);
        let ok = fixture.by_label("OK").expect("the OK button");
        let preview = fixture.by_label("Preview").expect("the Preview checkbox");
        let swatch = fixture
            .by_role(Role::IMAGE)
            .into_iter()
            .find(|node| fixture.tree().name_of(node.node) == Some("Layer Style"))
            .expect("the preview swatch");
        assert!(swatch.rect.top() > ok.rect.bottom(), "the preview stands under the buttons");
        assert!(swatch.rect.top() >= preview.rect.bottom(), "the preview sits below its checkbox");
        assert!(swatch.rect.width() >= ok.rect.width() - 1.0, "the preview is as wide as the button column");
        assert!(swatch.rect.width() > 2.0 * ok.rect.height(), "the preview is larger than a colour swatch");
        assert!((swatch.rect.height() - swatch.rect.width()).abs() <= 1.0, "the preview stays square");

        let (image, clip) = painted.lock().unwrap().expect("the dialog paints the preview");
        assert!(image.width() >= 48.0, "the preview is only {:.1} points wide at {scale}x", image.width());
        assert!(clip.contains_rect(image), "the whole thumbnail is visible at {scale}x: image {image:?}, clip {clip:?}");
        assert!(clip.contains_rect(swatch.rect), "the whole frame is visible at {scale}x: frame {:?}, clip {clip:?}", swatch.rect);
        assert!(swatch.rect.contains_rect(image), "the accessible image covers the thumbnail");
        assert!(image.width() < swatch.rect.width() && image.height() < swatch.rect.height(), "the thumbnail leaves room for its frame");
    }
}
