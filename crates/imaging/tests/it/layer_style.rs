//! `LayerStyleDialog`: the effect list, the Styles page, the effect pages and the Blending Options page, driven through
//! the dialog the way a host shows it.

use std::borrow::Cow;
use std::cell::RefCell;
use std::rc::Rc;

use craft_behavior::{EditEvent, Mixed};
use craft_imaging::layer_style::{
    EffectField, EffectId, EffectInstance, EffectKind, EffectSpec, FieldKind, FieldUnit, LayerStyle, LayerStyleDraft, LayerStylePage, StyleParams,
    StyleValue,
};
use craft_imaging::ui::layer_style::LayerStyleDialog;
use craft_ui::contract::Role;
use craft_ui::patterns::presets::{PresetFns, PresetRow, PresetSource};
use craft_ui::testing::access::{NodeKey, name};
use craft_ui::testing::focus::AccessActionKind;
use craft_ui::testing::{Fixture, Target, pointer, trial};
use egui::{Key, Modifiers, Vec2};

/// The room the dialog is shown in: tall enough for the longest effect page.
const ROOM: Vec2 = Vec2::new(900.0, 1400.0);

/// A host that applies every change and records what the dialog reported.
struct Host {
    draft: LayerStyleDraft,
    specs: Vec<EffectSpec>,
    channels: Vec<String>,
    edits: Vec<EditEvent<LayerStyle>>,
    made: Vec<StyleParams>,
}

fn spec(kind: EffectKind) -> EffectSpec {
    EffectSpec { kind, label: Cow::Borrowed(""), fields: Vec::new(), defaults: StyleParams::default() }
}

fn instance(id: u32, kind: EffectKind, on: bool) -> EffectInstance {
    EffectInstance { id: EffectId(id), kind, on, params: StyleParams::default() }
}

fn host(draft: LayerStyleDraft, specs: Vec<EffectSpec>) -> Host {
    Host { draft, specs, channels: ["R", "G", "B"].map(String::from).to_vec(), edits: Vec::new(), made: Vec::new() }
}

fn rig_of(host: Host) -> (Fixture, Rc<RefCell<Host>>) {
    let host = Rc::new(RefCell::new(host));
    let shown = host.clone();
    let rows = |_: &(), _: &_| {
        vec![
            PresetRow::group("g".to_owned(), "Basics", 0),
            PresetRow::item("Soft".to_owned(), "Soft", 1),
            PresetRow::item("Hard".to_owned(), "Hard", 1),
        ]
    };
    let presets = PresetSource::new((), PresetFns::new(rows).thumb(|_, cx, rect, _| cx.checker(rect)));
    let mut fixture = Fixture::new(move |ui| {
        let mut guard = shown.borrow_mut();
        let host = &mut *guard;
        let out = LayerStyleDialog::new("Layer Style", &host.draft, &host.channels).specs(&host.specs).style_presets(&presets).show(ui);
        out.apply_view(&mut host.draft);
        for event in out.edit {
            if let Some(value) = event.value() {
                host.draft.style = value.clone();
            }
            host.edits.push(event);
        }
        host.made.extend(out.make_default.map(|(_, params)| params));
    });
    fixture.room(ROOM).settle();
    (fixture, host)
}

/// The nodes of `role` named `label`, top to bottom.
fn named(fixture: &Fixture, role: Role, label: &str) -> Vec<Target> {
    let mut found: Vec<Target> = fixture.by_role(role).into_iter().filter(|target| name(fixture.tree(), target.node) == Some(label)).collect();
    found.sort_by(|a, b| a.rect.top().total_cmp(&b.rect.top()));
    found
}

fn one(fixture: &Fixture, role: Role, label: &str) -> Target {
    named(fixture, role, label).into_iter().next().unwrap_or_else(|| panic!("a {role:?} named {label}"))
}

/// Gives `target` the focus through its access node's focus action.
fn focus(fixture: &mut Fixture, target: &Target) {
    fixture.access(AccessActionKind::Focus, target);
    fixture.idle(1);
    assert!(fixture.focused_stop().is_some_and(|(id, _)| NodeKey::of(id) == target.node), "{target:?} took the focus");
}

#[trial]
fn pattern_overlay_dial_edits_keep_the_stored_start() {
    let kind = EffectKind::PatternOverlay;
    let rig = |stored| {
        let mut overlay = instance(1, kind, true);
        overlay.params.set("angle", StyleValue::Number(stored));
        let mut draft = LayerStyleDraft::new(LayerStyle { effects: vec![overlay], ..LayerStyle::default() });
        draft.page = LayerStylePage::Effect(EffectId(1));
        rig_of(host(draft, vec![EffectSpec::photoshop(kind)]))
    };
    let angle = |style: &LayerStyle| style.effects[0].params.number("angle");

    let (mut fixture, host) = rig(270.0);
    let dial = one(&fixture, Role::SLIDER, "Angle");
    assert_eq!(fixture.tree().numeric_of(dial.node).and_then(|value| value.value), Some(-90.0));
    focus(&mut fixture, &dial);
    fixture.frame(
        [Key::ArrowRight, Key::ArrowUp]
            .into_iter()
            .map(|key| egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE })
            .collect(),
    );
    let session = host.borrow();
    let steps: Vec<_> = session
        .edits
        .iter()
        .filter_map(|event| match event {
            EditEvent::Set { before: Mixed::Same(before), after, .. } => Some((angle(before), angle(after))),
            _ => None,
        })
        .collect();
    assert_eq!(steps, [(Some(270.0), Some(-89.0)), (Some(-89.0), Some(-88.0))]);

    for (stored, cancel) in [(270.0, false), (-270.0, true)] {
        let (mut fixture, host) = rig(stored);
        let dial = one(&fixture, Role::SLIDER, "Angle");
        let start = dial.rect.center() + Vec2::new(0.0, -10.0);
        let movement = Vec2::new(15.0, 18.0);
        fixture.drag_hold_at(start, movement);
        {
            let session = host.borrow();
            assert_ne!(angle(&session.draft.style), Some(stored), "the host applied the live proposal");
            assert!(
                session.edits.iter().any(|event| matches!(event, EditEvent::Begin { before: Mixed::Same(before), .. }
                if angle(before) == Some(stored))),
                "{:?}",
                session.edits
            );
        }
        if cancel {
            fixture.key(Key::Escape, Modifiers::NONE);
        }
        fixture.release_at(start + movement).idle(2);
        let session = host.borrow();
        if cancel {
            let event = session.edits.iter().find(|event| matches!(event, EditEvent::Cancel { .. })).expect("Escape cancelled the dial");
            let mut restored = session.draft.style.clone();
            event.apply(&mut restored);
            assert_eq!(angle(&restored), Some(stored));
        } else {
            assert!(
                session.edits.iter().any(|event| matches!(event, EditEvent::Commit { before: Mixed::Same(before), .. }
                if angle(before) == Some(stored))),
                "{:?}",
                session.edits
            );
        }
    }

    let (mut fixture, host) = rig(270.0);
    let dial = one(&fixture, Role::SLIDER, "Angle");
    let start = dial.rect.center() + Vec2::new(0.0, -10.0);
    let movement = Vec2::new(15.0, 18.0);
    fixture.drag_hold_at(start, movement);
    let applied = angle(&host.borrow().draft.style).expect("the dial proposed an angle");
    assert_ne!(applied, 270.0);
    let replacement = if applied > 0.0 { applied - 360.0 } else { applied + 360.0 };
    host.borrow_mut().draft.style.effects[0].params.set("angle", StyleValue::Number(replacement));
    fixture.key(Key::Escape, Modifiers::NONE).release_at(start + movement).idle(2);
    let session = host.borrow();
    assert!(session.edits.iter().any(|event| matches!(event, EditEvent::Cancel { before: None, .. })), "{:?}", session.edits);
    assert_eq!(angle(&session.draft.style), Some(replacement), "the host's replacement survived cancellation");
}

#[trial]
fn pattern_overlay_angle_accepts_a_signed_full_turn_and_store_zero_at_360() {
    let kind = EffectKind::PatternOverlay;
    let mut style = LayerStyle::default();
    style.effects.push(instance(1, kind, true));
    let mut draft = LayerStyleDraft::new(style);
    draft.page = LayerStylePage::Effect(EffectId(1));
    let (mut fixture, host) = rig_of(host(draft, vec![EffectSpec::photoshop(kind)]));
    for (typed, expected) in [("-270", -270.0), ("270", 270.0), ("360", 0.0), ("-360", 0.0)] {
        let field = one(&fixture, Role::SPIN_BUTTON, "Angle");
        fixture.click(&field);
        fixture.type_text(typed);
        fixture.key(Key::Tab, Modifiers::NONE);
        fixture.idle(2);
        let actual = host.borrow().draft.style.effects[0].params.number("angle");
        assert_eq!(actual, Some(expected), "{kind:?}, typed {typed}");
    }
}

#[trial]
fn batched_number_steps_undo_through_the_normalized_angle() {
    let kind = EffectKind::PatternOverlay;
    let mut effect = instance(1, kind, true);
    effect.params.set("angle", StyleValue::Number(359.0));
    let mut draft = LayerStyleDraft::new(LayerStyle { effects: vec![effect], ..LayerStyle::default() });
    draft.page = LayerStylePage::Effect(EffectId(1));
    let (mut fixture, host) = rig_of(host(draft, vec![EffectSpec::photoshop(kind)]));
    let field = one(&fixture, Role::SPIN_BUTTON, "Angle");
    focus(&mut fixture, &field);
    fixture.frame(
        [Key::ArrowUp, Key::ArrowDown]
            .into_iter()
            .map(|key| egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE })
            .collect(),
    );
    let session = host.borrow();
    let angle = |style: &LayerStyle| style.effects[0].params.number("angle");
    let steps: Vec<_> = session
        .edits
        .iter()
        .filter_map(|event| match event {
            EditEvent::Set { before: Mixed::Same(before), after, .. } => Some((angle(before), angle(after))),
            _ => None,
        })
        .collect();
    assert_eq!(steps, [(Some(359.0), Some(0.0)), (Some(0.0), Some(359.0))]);
}

#[trial]
fn a_step_undoes_to_the_normalized_angle_from_a_wheel_commit() {
    let kind = EffectKind::PatternOverlay;
    let mut effect = instance(1, kind, true);
    effect.params.set("angle", StyleValue::Number(359.0));
    let mut draft = LayerStyleDraft::new(LayerStyle { effects: vec![effect], ..LayerStyle::default() });
    draft.page = LayerStylePage::Effect(EffectId(1));
    let (mut fixture, host) = rig_of(host(draft, vec![EffectSpec::photoshop(kind)]));
    let field = one(&fixture, Role::SPIN_BUTTON, "Angle");
    focus(&mut fixture, &field);
    fixture.frame(vec![
        pointer::moved(field.center()),
        egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Line,
            delta: Vec2::Y,
            phase: egui::TouchPhase::Move,
            modifiers: Modifiers::NONE,
            source: egui::MouseWheelSource::Wheel,
        },
    ]);
    let angle = |style: &LayerStyle| style.effects[0].params.number("angle");
    assert_eq!(angle(&host.borrow().draft.style), Some(360.0), "the live wheel proposal is untouched");
    fixture.key(Key::ArrowDown, Modifiers::NONE);
    let session = host.borrow();
    let steps: Vec<_> = session
        .edits
        .iter()
        .filter_map(|event| match event {
            EditEvent::Commit { before: Mixed::Same(before), after, .. } | EditEvent::Set { before: Mixed::Same(before), after, .. } => {
                Some((angle(before), angle(after)))
            }
            _ => None,
        })
        .collect();
    assert_eq!(steps, [(Some(359.0), Some(0.0)), (Some(0.0), Some(359.0))]);
}

#[trial]
fn the_selected_stroke_plus_inserts_an_independent_copy_above_its_source() {
    let mut style = LayerStyle::default();
    let mut blue = instance(1, EffectKind::Stroke, true);
    blue.params.set("size", StyleValue::Number(5.0));
    let mut red = instance(2, EffectKind::Stroke, true);
    red.params.set("size", StyleValue::Number(10.0));
    style.effects.extend([blue.clone(), red.clone()]);
    let mut draft = LayerStyleDraft::new(style);
    draft.page = LayerStylePage::Effect(blue.id);
    let (mut fixture, host) = rig_of(host(draft, vec![EffectSpec::photoshop(EffectKind::Stroke)]));
    let add = one(&fixture, Role::BUTTON, "Add another Stroke 1");
    fixture.click(&add);
    fixture.idle(2);
    let mut host = host.borrow_mut();
    let [copy, original, sibling] = host.draft.style.effects.as_slice() else { panic!("two originals and one copy") };
    assert_eq!(original, &blue);
    assert_eq!(sibling, &red);
    assert_ne!(copy.id, blue.id);
    assert_eq!(copy.params, blue.params);
    let copy_id = copy.id;
    assert_eq!(host.draft.page, LayerStylePage::Effect(copy_id));
    host.draft.set_param(copy_id, "size", StyleValue::Number(7.0));
    assert_eq!(host.draft.style.effect(blue.id), Some(&blue));
}

fn size_spec(kind: EffectKind) -> EffectSpec {
    let field = EffectField { key: "size".into(), label: "Size".into(), kind: FieldKind::Slider { min: 0.0, max: 250.0, unit: FieldUnit::Pixels } };
    let mut defaults = StyleParams::default();
    defaults.set("size", StyleValue::Number(5.0));
    EffectSpec { kind, label: Cow::Borrowed(""), fields: vec![field], defaults }
}

/// Typing in Size and then clicking another effect's row commits the typing: the page the click leaves is drawn in the
/// click's pass, so its field sees the focus loss.
#[trial]
fn a_list_click_commits_the_typing_of_the_page_it_leaves() {
    let mut style = LayerStyle::default();
    style.effects.push(instance(1, EffectKind::DropShadow, true));
    style.effects.push(instance(2, EffectKind::Satin, true));
    let mut draft = LayerStyleDraft::new(style);
    draft.page = LayerStylePage::Effect(EffectId(1));
    let (mut fixture, host) = rig_of(host(draft, vec![size_spec(EffectKind::DropShadow), spec(EffectKind::Satin)]));
    let field = one(&fixture, Role::SPIN_BUTTON, "Size");
    fixture.click(&field);
    fixture.type_text("42");
    let row = one(&fixture, Role::LIST_ITEM, "Satin");
    fixture.click(&row);
    fixture.idle(3);
    let typed = host.borrow().draft.style.effect(EffectId(1)).and_then(|e| e.params.number("size"));
    assert_eq!(typed, Some(42.0));
    assert_eq!(host.borrow().draft.page, LayerStylePage::Effect(EffectId(2)), "the chosen page shows once the host applied it");
}

#[trial]
fn a_fast_effect_sweep_applies_each_crossed_checkbox_and_ends_on_release() {
    let kinds = [EffectKind::DropShadow, EffectKind::Satin, EffectKind::OuterGlow, EffectKind::InnerGlow];
    let effects = kinds.into_iter().enumerate().map(|(i, kind)| instance(i as u32 + 1, kind, true)).collect();
    let draft = LayerStyleDraft::new(LayerStyle { effects, ..LayerStyle::default() });
    let (mut fixture, host) = rig_of(host(draft, kinds.into_iter().map(spec).collect()));
    let first = one(&fixture, Role::CHECK_BOX, "Drop Shadow");
    let last = one(&fixture, Role::CHECK_BOX, "Inner Glow");
    fixture.press(&first);
    fixture.release(&last);
    fixture.idle(2);
    assert!(host.borrow().draft.style.effects.iter().all(|effect| !effect.on));
}

#[trial]
fn cancelling_an_effect_sweep_restores_checks_and_removes_an_effect_it_added() {
    let effects = vec![instance(1, EffectKind::DropShadow, false), instance(2, EffectKind::OuterGlow, false)];
    let draft = LayerStyleDraft::new(LayerStyle { effects, ..LayerStyle::default() });
    let (mut fixture, host) = rig_of(host(draft, [EffectKind::DropShadow, EffectKind::Satin, EffectKind::OuterGlow].into_iter().map(spec).collect()));
    let first = one(&fixture, Role::CHECK_BOX, "Drop Shadow");
    let last = one(&fixture, Role::CHECK_BOX, "Outer Glow");
    fixture.press(&first);
    fixture.frame(vec![pointer::moved(last.center())]);
    {
        let host = host.borrow();
        assert_eq!(host.draft.style.effects.len(), 3);
        assert!(host.draft.style.effects.iter().all(|effect| effect.on));
    }
    fixture.key(Key::Escape, Modifiers::NONE);
    fixture.release(&last);
    fixture.idle(2);
    let host = host.borrow();
    assert_eq!(host.draft.style.effects.len(), 2);
    assert!(host.draft.style.effects.iter().all(|effect| !effect.on));
}

/// A rig showing one effect of the Photoshop tables with its defaults, or `params` over them.
fn page_rig(kind: EffectKind, params: Option<StyleParams>) -> (Fixture, Rc<RefCell<Host>>) {
    let spec = EffectSpec::photoshop(kind);
    let params = params.unwrap_or_else(|| spec.defaults.clone());
    let effects = vec![EffectInstance { id: EffectId(1), kind, on: true, params }];
    let draft = LayerStyleDraft::new(LayerStyle { effects, ..LayerStyle::default() });
    rig_of(host(draft, vec![spec]))
}

/// Bevel & Emboss offers the five styles in the reference application's menu order, and a stored Stroke Emboss shows
/// by name rather than as a blank.
#[trial]
fn bevel_style_offers_stroke_emboss_in_menu_order() {
    let spec = EffectSpec::photoshop(EffectKind::BevelEmboss);
    let Some(FieldKind::Choice(choices)) = spec.fields.iter().find(|field| field.key == "style").map(|field| &field.kind) else {
        panic!("Bevel & Emboss has a Style choice")
    };
    let values: Vec<&str> = choices.iter().map(|choice| choice.value.as_ref()).collect();
    assert_eq!(values, ["outer", "inner", "emboss", "pillow", "stroke"]);
    assert_eq!(spec.defaults.get("style"), Some(&StyleValue::Text("inner".into())), "Inner Bevel stays the default");

    let mut params = spec.defaults.clone();
    params.set("style", StyleValue::Text("stroke".into()));
    let (fixture, _host) = page_rig(EffectKind::BevelEmboss, Some(params));
    let style = one(&fixture, Role::COMBO_BOX, "Style");
    assert_eq!(fixture.tree().value_of(style.node), Some("Stroke Emboss"));
}

/// A page shows the spec's defaults for keys the instance lacks without writing them; editing one field writes only
/// that key.
#[trial]
fn page_shows_defaults_under_the_values_and_writes_only_edits() {
    let (mut fixture, host) = page_rig(EffectKind::DropShadow, Some(StyleParams::default()));
    assert!(host.borrow().edits.is_empty());
    let make = fixture.by_label("Make Default").expect("Make Default");
    fixture.click(&make);
    fixture.idle(2);
    assert_eq!(host.borrow().made.len(), 1);
    let defaults = EffectSpec::photoshop(EffectKind::DropShadow).defaults;
    assert_eq!(host.borrow().made[0].number("opacity"), defaults.number("opacity"));

    let distance = one(&fixture, Role::SLIDER, "Distance");
    focus(&mut fixture, &distance);
    fixture.key(Key::ArrowRight, Modifiers::NONE);
    fixture.idle(2);
    let host = host.borrow();
    let [edit] = host.edits.as_slice() else { panic!("one edit: {}", host.edits.len()) };
    let written = edit.value().and_then(|style| style.effect(EffectId(1))).map(|e| e.params.clone()).unwrap_or_default();
    assert!(written.number("distance") > defaults.number("distance"), "the arrow key steps the distance up from its default");
    assert_eq!(written.number("opacity"), None, "only the edited key is written");
}
