//! Gradient Overlay's Reset Alignment (storytold/photocraft#14904): a button right of the Angle field, on its row and
//! always enabled, that puts a gradient dragged on the image back in the centre and leaves every other value as it was.

use std::cell::RefCell;
use std::rc::Rc;

use craft_behavior::EditEvent;
use craft_color_ui::gradient::{ColorStop, GradientStops};
use craft_imaging::layer_style::{EffectId, EffectInstance, EffectKind, EffectSpec, LayerStyle, LayerStyleDraft, StyleParams, StyleValue};
use craft_imaging::ui::layer_style::{HostedLayerStyle, LayerStyleDialog};
use craft_theme::Srgba;
use craft_ui::contract::Role;
use craft_ui::dialog::DialogHost;
use craft_ui::testing::access::{is_interactive, name};
use craft_ui::testing::{Fixture, Target, trial};
use egui::Vec2;

const CENTRE: StyleValue = StyleValue::Point([0.0, 0.0]);

/// What the host saw: the draft it keeps, and the style edits the dialog reported since `edits` was last cleared.
struct Host {
    draft: LayerStyleDraft,
    edits: Vec<EditEvent<LayerStyle>>,
}

/// A dialog over one instance of `kind` holding `params`, whose host applies every edit as the app does.
fn rig(kind: EffectKind, params: StyleParams) -> (Fixture, Rc<RefCell<Host>>) {
    let spec = EffectSpec::photoshop(kind);
    let effects = vec![EffectInstance { id: EffectId(1), kind, on: true, params }];
    let host = Rc::new(RefCell::new(Host { draft: LayerStyleDraft::new(LayerStyle { effects, ..LayerStyle::default() }), edits: Vec::new() }));
    let shown = host.clone();
    let (specs, channels) = (vec![spec], ["R", "G", "B"].map(String::from).to_vec());
    let mut fixture = Fixture::new(move |ui| {
        let mut guard = shown.borrow_mut();
        let host = &mut *guard;
        let out = LayerStyleDialog::new("Layer Style", &host.draft, &channels).specs(&specs).show(ui);
        out.apply_view(&mut host.draft);
        for event in out.edit {
            if let Some(style) = event.value() {
                host.draft.style = style.clone();
            }
            host.edits.push(event);
        }
    });
    fixture.room(Vec2::new(900.0, 1400.0)).settle();
    (fixture, host)
}

/// A Gradient Overlay that is not at its factory values in anything a reset must keep: angle, scale, style, reverse,
/// method, colours and opacity.
fn edited_overlay() -> StyleParams {
    let mut params = EffectSpec::photoshop(EffectKind::GradientOverlay).defaults;
    params.set("angle", StyleValue::Number(-90.0));
    params.set("scale", StyleValue::Number(150.0));
    params.set("style", StyleValue::Text("radial".to_owned()));
    params.set("reverse", StyleValue::Bool(true));
    params.set("method", StyleValue::Text("linear".to_owned()));
    params.set("opacity", StyleValue::Number(60.0));
    let stop = |at, hex: &str| ColorStop::new(at, Srgba::from_hex(hex).unwrap_or(Srgba::BLACK));
    params.set("stops", StyleValue::Gradient(GradientStops::new(vec![stop(0.0, "#ff0000"), stop(1.0, "#0000ff")])));
    params
}

/// The drag on the image the app passes to the draft: +50, +30 px on a 200 x 150 layer, pressed and released.
fn drag_on_canvas(draft: &mut LayerStyleDraft) {
    assert!(draft.drags_gradient(), "the Gradient Overlay page takes the drag on the image");
    draft.drag_gradient(true, [0.0, 0.0], [200.0, 150.0]);
    draft.drag_gradient(false, [50.0, 30.0], [200.0, 150.0]);
    draft.end_drag();
}

fn instance_params(draft: &LayerStyleDraft) -> StyleParams {
    draft.style.effect(EffectId(1)).map(|effect| effect.params.clone()).unwrap_or_default()
}

fn find(fixture: &Fixture, role: Role, label: &str) -> Option<Target> {
    fixture.by_role(role).into_iter().find(|target| name(fixture.tree(), target.node) == Some(label))
}

fn reset_button(fixture: &Fixture) -> Target {
    find(fixture, Role::BUTTON, "Reset Alignment").unwrap_or_else(|| panic!("a Reset Alignment button"))
}

#[trial]
fn reset_alignment_sits_right_of_the_angle_field_on_its_row_and_is_enabled() {
    let (mut fixture, host) = rig(EffectKind::GradientOverlay, edited_overlay());
    // Enabled with the gradient centred and after a drag alike.
    for dragged in [false, true] {
        if dragged {
            drag_on_canvas(&mut host.borrow_mut().draft);
            fixture.idle(2);
        }
        let button = reset_button(&fixture);
        let angle = find(&fixture, Role::SPIN_BUTTON, "Angle").unwrap_or_else(|| panic!("the Angle field"));
        assert!(button.rect.left() >= angle.rect.right(), "right of the Angle field: {:?} {:?}", button.rect, angle.rect);
        assert!(button.rect.top() < angle.rect.bottom() && angle.rect.top() < button.rect.bottom(), "on the Angle row");
        assert!(is_interactive(fixture.tree(), button.node) && !fixture.tree().is_disabled_key(button.node), "enabled, dragged {dragged}");
    }
}

#[trial]
fn reset_alignment_after_a_canvas_drag_centres_the_offset_and_keeps_everything_else() {
    let (mut fixture, host) = rig(EffectKind::GradientOverlay, edited_overlay());
    drag_on_canvas(&mut host.borrow_mut().draft);
    fixture.idle(2);
    let before = instance_params(&host.borrow().draft);
    assert!(before.get("offset").is_some_and(|offset| *offset != CENTRE), "the drag moved the gradient off the centre: {before:?}");
    host.borrow_mut().edits.clear();

    let button = reset_button(&fixture);
    fixture.click(&button).idle(2);

    let after = instance_params(&host.borrow().draft);
    assert_eq!(after.get("offset"), Some(&CENTRE), "the gradient is back in the centre");
    let mut kept = before;
    kept.set("offset", CENTRE);
    assert_eq!(after, kept, "angle, scale, style, reverse, method, colours and opacity stay as they were");
    let host = host.borrow();
    assert_eq!(host.edits.len(), 1, "one edit: {:?}", host.edits);
    assert!(host.edits.iter().all(|event| matches!(event, EditEvent::Set { .. })), "a one-step edit, not a gesture");
}

#[trial]
fn reset_alignment_with_the_gradient_centred_makes_no_edit() {
    // Stored at the centre, not stored at all (an instance shown over the centred default), and stored as no finite
    // point (shown as that default).
    let stored = edited_overlay();
    let mut sparse = edited_overlay();
    sparse.0.remove("offset");
    let mut infinite = edited_overlay();
    infinite.set("offset", StyleValue::Point([f64::INFINITY, 0.0]));
    let mut no_point = edited_overlay();
    no_point.set("offset", StyleValue::Number(1.0));
    for params in [stored, sparse, infinite, no_point] {
        let (mut fixture, host) = rig(EffectKind::GradientOverlay, params.clone());
        let button = reset_button(&fixture);
        fixture.click(&button).idle(2);
        let host = host.borrow();
        assert!(host.edits.is_empty(), "no edit: {:?}", host.edits);
        assert_eq!(instance_params(&host.draft), params, "the parameters stay as they were");
    }
}

#[trial]
fn the_other_angle_pages_have_no_reset_alignment() {
    for kind in [EffectKind::DropShadow, EffectKind::InnerShadow, EffectKind::Satin, EffectKind::BevelEmboss, EffectKind::PatternOverlay] {
        let (fixture, _host) = rig(kind, EffectSpec::photoshop(kind).defaults);
        assert!(find(&fixture, Role::SPIN_BUTTON, "Angle").is_some(), "{kind:?} shows its Angle field");
        assert!(find(&fixture, Role::BUTTON, "Reset Alignment").is_none(), "{kind:?}");
    }
}

/// The dialog as the app hosts it: a drag on the image passed to the hosted draft, then a click on Reset Alignment.
#[trial]
fn the_hosted_dialog_puts_a_dragged_gradient_back_in_the_centre() {
    let effects = vec![EffectInstance { id: EffectId(1), kind: EffectKind::GradientOverlay, on: true, params: edited_overlay() }];
    let draft = LayerStyleDraft::new(LayerStyle { effects, ..LayerStyle::default() });
    let host = Rc::new(RefCell::new(DialogHost::new()));
    host.borrow_mut().open(HostedLayerStyle::new("Layer Style", draft, ["R", "G", "B"].map(String::from).to_vec()));
    let shown = host.clone();
    let mut fixture = Fixture::new(move |ui| shown.borrow_mut().run(ui));
    fixture.room(Vec2::new(1400.0, 1300.0)).idle(8);
    let hosted_params = |host: &RefCell<DialogHost>| host.borrow().get::<HostedLayerStyle>().map(|dialog| instance_params(dialog.draft()));

    if let Some(dialog) = host.borrow_mut().get_mut::<HostedLayerStyle>() {
        drag_on_canvas(dialog.draft_mut());
    }
    fixture.idle(2);
    let before = hosted_params(&host).unwrap_or_else(|| panic!("the hosted Layer Style dialog"));
    assert!(before.get("offset").is_some_and(|offset| *offset != CENTRE), "the drag moved the gradient off the centre: {before:?}");

    let button = reset_button(&fixture);
    fixture.click(&button).idle(4);
    let after = hosted_params(&host).unwrap_or_else(|| panic!("the dialog stays open"));
    let mut kept = before;
    kept.set("offset", CENTRE);
    assert_eq!(after, kept, "only the offset changed, back to the centre");
}
