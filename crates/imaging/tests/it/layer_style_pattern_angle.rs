//! photocraft#14973: Pattern Overlay's Angle field takes typed angles from −360 to 360, as the reference application's
//! does, and a full turn is stored as 0; its dial still points within −180..180, and the other effects' Angle fields
//! keep −180..180. Driven through the hosted Layer Style dialog, the way an app shows it.

use std::cell::RefCell;
use std::rc::Rc;

use craft_behavior::{EditEvent, Mixed};
use craft_imaging::layer_style::{EffectId, EffectInstance, EffectKind, LayerStyle, LayerStyleDraft, LayerStylePage, StyleParams, StyleValue};
use craft_imaging::ui::layer_style::{HostedLayerStyle, LayerStyleDialog};
use craft_ui::contract::Role;
use craft_ui::dialog::DialogHost;
use craft_ui::testing::focus::AccessActionKind;
use craft_ui::testing::{Fixture, Target, trial};
use egui::{Key, Modifiers, Vec2};

/// The angle every rig starts from: inside half a turn, and no full turn, so each typed value is a change.
const START: f64 = 45.0;

/// A draft on the page of one `kind` effect whose angle is `angle`.
fn draft(kind: EffectKind, angle: f64) -> LayerStyleDraft {
    let mut params = StyleParams::default();
    params.set("angle", StyleValue::Number(angle));
    let instance = EffectInstance { id: EffectId(1), kind, on: true, params };
    let style = LayerStyle { effects: vec![instance], ..LayerStyle::default() };
    let mut draft = LayerStyleDraft::new(style);
    draft.page = LayerStylePage::Effect(EffectId(1));
    draft
}

/// The hosted dialog on the page of one `kind` effect whose angle is `angle`.
fn rig(kind: EffectKind, angle: f64) -> (Fixture, Rc<RefCell<DialogHost>>) {
    let draft = draft(kind, angle);
    let host = Rc::new(RefCell::new(DialogHost::new()));
    host.borrow_mut().open(HostedLayerStyle::new("Layer Style", draft, ["R", "G", "B"].map(String::from).to_vec()));
    let shown = host.clone();
    let mut fixture = Fixture::new(move |ui| shown.borrow_mut().run(ui));
    fixture.room(Vec2::new(1400.0, 1300.0)).idle(8);
    (fixture, host)
}

/// The only node of `role` named Angle.
fn angle_node(fixture: &Fixture, role: Role) -> Target {
    let found: Vec<Target> = fixture.by_role(role).into_iter().filter(|node| fixture.tree().name_of(node.node) == Some("Angle")).collect();
    let [node] = found.as_slice() else { panic!("one {role:?} named Angle, found {}", found.len()) };
    *node
}

/// Types `text` over the Angle field's text and ends the typing with `key`.
fn type_angle(fixture: &mut Fixture, text: &str, key: Key) {
    let field = angle_node(fixture, Role::SPIN_BUTTON);
    fixture.click(&field).key(Key::A, Modifiers::COMMAND).type_text(text).key(key, Modifiers::NONE).idle(4);
}

/// The angle the draft holds.
fn stored(host: &RefCell<DialogHost>) -> Option<f64> {
    let host = host.borrow();
    host.get::<HostedLayerStyle>()?.draft().style.effect(EffectId(1))?.params.number("angle")
}

/// Done when: typing 270, −270 and 360 stores 270, −270 and 0 (a full turn either way is the same direction as 0).
/// Before this change the field clamped them to ±180.
#[trial]
fn typed_pattern_angles_reach_a_turn_either_way_and_a_full_turn_stores_zero() {
    for (typed, kept) in [("270", 270.0), ("-270", -270.0), ("360", 0.0), ("-360", 0.0)] {
        let (mut fixture, host) = rig(EffectKind::PatternOverlay, START);
        type_angle(&mut fixture, typed, Key::Tab);
        assert_eq!(stored(&host), Some(kept), "typed {typed}");
    }
}

/// Done when: 360 typed and accepted with OK (Enter) leaves the style with angle 0, not 360.
#[trial]
fn a_typed_full_turn_is_accepted_as_zero() {
    let (mut fixture, host) = rig(EffectKind::PatternOverlay, START);
    type_angle(&mut fixture, "360", Key::Enter);
    let answer = host.borrow_mut().take::<HostedLayerStyle>().and_then(|result| result.ok()).expect("Enter accepts an angle of a full turn");
    assert_eq!(answer.style.effect(EffectId(1)).and_then(|effect| effect.params.number("angle")), Some(0.0));
}

/// Done when: a value past a turn either way is clamped to the turn, which is stored as 0 (the range alert for this field
/// is photocraft#14854). Before this change the field clamped it to ±180.
#[trial]
fn pattern_angles_past_a_turn_clamp_to_the_turn() {
    for typed in ["400", "-400"] {
        let (mut fixture, host) = rig(EffectKind::PatternOverlay, START);
        type_angle(&mut fixture, typed, Key::Tab);
        assert_eq!(stored(&host), Some(0.0), "typed {typed} is clamped to the full turn, stored as 0");
    }
}

/// Done when: dragging the dial still gives −180..180. From a stored 270, a drag across the lower half of the face gives
/// angles below zero (counter-clockwise from the right), not the 230..300 a dial over the field's −360..360 would pick
/// as nearest to 270.
#[trial]
fn the_pattern_dial_still_points_within_half_a_turn() {
    let (mut fixture, host) = rig(EffectKind::PatternOverlay, 270.0);
    let dial = angle_node(&fixture, Role::SLIDER);
    let radius = dial.rect.width().min(dial.rect.height()) / 2.0;
    // Lower right to lower left, every point well outside the dead zone and inside the face.
    let from = dial.center() + Vec2::new(0.3 * radius, 0.6 * radius);
    fixture.drag_at(from, Vec2::new(-0.9 * radius, 0.0)).idle(2);
    let angle = stored(&host).expect("the drag stored an angle");
    assert_ne!(angle, 270.0, "the drag moved the dial");
    assert!((-180.0..=180.0).contains(&angle), "the dial gave {angle}");
    assert!(angle < 0.0, "the lower half of the face is below zero: {angle}");
}

/// Done when: the other effects' Angle fields keep −180..180 until their own items change them: Satin's, which no other
/// item widens, still clamps a typed 270 to 180.
#[trial]
fn other_angle_fields_keep_half_a_turn() {
    let (mut fixture, host) = rig(EffectKind::Satin, START);
    type_angle(&mut fixture, "270", Key::Tab);
    assert_eq!(stored(&host), Some(180.0), "Satin clamps 270 to half a turn");
}

/// Done when: from an angle of 0 (the default), typing a full turn either way leaves the angle at 0 and the field shows
/// 0, not the typed turn.
#[trial]
fn a_full_turn_typed_over_zero_leaves_zero() {
    for typed in ["360", "-360"] {
        let (mut fixture, host) = rig(EffectKind::PatternOverlay, 0.0);
        type_angle(&mut fixture, typed, Key::Tab);
        fixture.idle(2);
        assert_eq!(stored(&host), Some(0.0), "typed {typed}");
        let field = angle_node(&fixture, Role::SPIN_BUTTON);
        let shown = fixture.tree().value_of(field.node).unwrap_or_default().to_owned();
        assert!(!shown.contains("360"), "typed {typed}, the field shows {shown:?}");
    }
}

/// The Pattern Overlay angle of an edit's style, if it is a number.
fn angle_of(style: &LayerStyle) -> Option<f64> {
    style.effect(EffectId(1))?.params.number("angle")
}

/// Done when: an imported angle of a full turn is kept as the value the edit started from: typing 90 over a stored 360
/// reports 360 as every edit's before, so the style the host restores (Cancel, undo) is the imported one.
#[trial]
fn an_imported_full_turn_stays_the_edits_before() {
    let edits: Rc<RefCell<(LayerStyleDraft, Vec<EditEvent<LayerStyle>>)>> =
        Rc::new(RefCell::new((draft(EffectKind::PatternOverlay, 360.0), Vec::new())));
    let shown = edits.clone();
    let channels = ["R", "G", "B"].map(String::from).to_vec();
    let mut fixture = Fixture::new(move |ui| {
        let mut guard = shown.borrow_mut();
        let (draft, edits) = &mut *guard;
        let out = LayerStyleDialog::new("Layer Style", draft, &channels).show(ui);
        out.apply_view(draft);
        for event in out.edit {
            if let Some(value) = event.value() {
                draft.style = value.clone();
            }
            edits.push(event);
        }
    });
    fixture.room(Vec2::new(1400.0, 1300.0)).idle(8);
    type_angle(&mut fixture, "90", Key::Tab);

    let (draft, edits) = &*edits.borrow();
    assert_eq!(angle_of(&draft.style), Some(90.0), "the typed 90 is stored");
    let befores: Vec<Option<f64>> = edits
        .iter()
        .filter_map(|event| match event {
            EditEvent::Begin { before, .. } | EditEvent::Commit { before, .. } | EditEvent::Set { before, .. } => Some(before),
            _ => None,
        })
        .map(|before| match before {
            Mixed::Same(style) => angle_of(style),
            Mixed::Mixed => None,
        })
        .collect();
    assert!(!befores.is_empty(), "the typing reached the host as an edit");
    assert!(befores.iter().all(|before| *before == Some(360.0)), "every before is the imported 360: {befores:?}");
}

/// Done when: after 270 is typed, the dial still reports the same direction within its own −180..180 to assistive
/// technology, not a value past the range it declares.
#[trial]
fn the_pattern_dial_reports_a_typed_angle_within_its_range() {
    let (mut fixture, host) = rig(EffectKind::PatternOverlay, START);
    type_angle(&mut fixture, "270", Key::Tab);
    fixture.idle(2);
    assert_eq!(stored(&host), Some(270.0), "the field stores the typed 270");
    let dial = angle_node(&fixture, Role::SLIDER);
    let numeric = fixture.tree().numeric_of(dial.node).expect("the dial reports a number");
    let value = numeric.value.expect("the dial has a value");
    assert!(numeric.range.contains(&value), "the dial reports {value} outside its {:?}", numeric.range);
    assert!(value < 0.0, "270 points the way of -90, below zero: {value}");
}

/// Done when: over an imported angle of a full turn, a one-step change to 0 (assistive technology setting the field) is
/// stored, not dropped as a change to the same direction.
#[trial]
fn a_one_step_zero_over_an_imported_full_turn_is_stored() {
    for imported in [360.0, -360.0] {
        let (mut fixture, host) = rig(EffectKind::PatternOverlay, imported);
        let field = angle_node(&fixture, Role::SPIN_BUTTON);
        fixture.access(AccessActionKind::SetValue(0.0), &field).idle(4);
        assert_eq!(stored(&host), Some(0.0), "set 0 over an imported {imported}");
    }
}

/// Done when: a drag on the dial from a stored 270, cancelled with Escape, puts back the stored 270 (the field shows
/// what it showed before the drag), not the -90 the dial pointed at.
#[trial]
fn a_cancelled_dial_drag_puts_back_the_stored_angle() {
    let (mut fixture, host) = rig(EffectKind::PatternOverlay, 270.0);
    let dial = angle_node(&fixture, Role::SLIDER);
    let radius = dial.rect.width().min(dial.rect.height()) / 2.0;
    let from = dial.center() + Vec2::new(0.3 * radius, 0.6 * radius);
    fixture.drag_at_pausing(from, Vec2::new(-0.9 * radius, 0.0), |fixture| {
        assert_ne!(stored(&host), Some(270.0), "the running drag moved the angle");
        fixture.key(Key::Escape, Modifiers::NONE);
    });
    fixture.idle(2);
    assert_eq!(stored(&host), Some(270.0), "the cancelled drag restores the stored angle");
}
