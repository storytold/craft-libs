//! `LayerStyleDialog`: the effect list, the Styles page, the effect pages and the Blending Options page, driven through
//! the dialog the way a host shows it.

use std::borrow::Cow;
use std::cell::RefCell;
use std::rc::Rc;

use craft_behavior::{EditEvent, Mixed};
use craft_imaging::layer_style::{
    ChoiceOption, EffectField, EffectId, EffectInstance, EffectKind, EffectSpec, FieldKind, FieldUnit, LayerStyle, LayerStyleDraft, LayerStylePage,
    StyleParams, StyleValue,
};
use craft_imaging::ui::layer_style::LayerStyleDialog;
use craft_ui::contract::Role;
use craft_ui::patterns::presets::{PresetFns, PresetRow, PresetSource};
use craft_ui::testing::access::{NodeKey, is_interactive, name};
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
    EffectSpec { kind, label: Cow::Borrowed(""), fields: Vec::new(), defaults: StyleParams::default(), show_when: Vec::new(), max_instances: None }
}

fn instance(id: u32, kind: EffectKind, on: bool) -> EffectInstance {
    EffectInstance { id: EffectId(id), kind, on, params: StyleParams::default() }
}

fn host(draft: LayerStyleDraft, specs: Vec<EffectSpec>) -> Host {
    Host { draft, specs, channels: ["R", "G", "B"].map(String::from).to_vec(), edits: Vec::new(), made: Vec::new() }
}

fn rig_of(host: Host) -> (Fixture, Rc<RefCell<Host>>) {
    rig_of_modes(host, Vec::new())
}

fn rig_of_modes(host: Host, modes: Vec<craft_ui::contract::Entry<String>>) -> (Fixture, Rc<RefCell<Host>>) {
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
        let out =
            LayerStyleDialog::new("Layer Style", &host.draft, &host.channels).specs(&host.specs).blend_modes(&modes).style_presets(&presets).show(ui);
        out.apply_view(&mut host.draft);
        for event in out.edit {
            if let Some(value) = event.landed() {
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

#[trial]
fn an_inline_check_shares_the_select_row_and_edits_independently() {
    let overlay = instance(1, EffectKind::GradientOverlay, true);
    let id = overlay.id;
    let mut draft = LayerStyleDraft::new(LayerStyle { effects: vec![overlay], ..LayerStyle::default() });
    draft.page = LayerStylePage::Effect(id);
    let mut spec = EffectSpec::photoshop(EffectKind::GradientOverlay);
    let blend_index = spec.fields.iter().position(|field| field.key == "blend").expect("the Blend Mode field");
    spec.fields.insert(blend_index + 1, EffectField { key: "dither".into(), label: "Dither".into(), kind: FieldKind::InlineCheck });
    spec.defaults.set("dither", StyleValue::Bool(false));

    let (mut fixture, host) = rig_of(host(draft, vec![spec]));
    let blend = one(&fixture, Role::COMBO_BOX, "Blend Mode");
    let dither = one(&fixture, Role::CHECK_BOX, "Dither");
    assert!(blend.rect.right() <= dither.rect.left(), "Dither follows Blend Mode horizontally");
    assert!(blend.rect.y_range().contains(dither.center().y), "Dither shares the Blend Mode row");
    assert_eq!(fixture.tree().toggled_of(dither.node), Some(Mixed::Same(false)));
    assert!(host.borrow().edits.is_empty(), "drawing the default emits no edit");

    fixture.click(&dither);
    {
        let host = host.borrow();
        let params = &host.draft.style.effect(id).unwrap().params;
        assert_eq!(params.bool("dither"), Some(true));
        assert_eq!(params.get("blend"), None);
        assert!(matches!(host.edits.as_slice(), [EditEvent::Set { .. }]));
    }

    focus(&mut fixture, &dither);
    fixture.key(Key::Space, Modifiers::NONE);
    assert_eq!(host.borrow().draft.style.effect(id).unwrap().params.bool("dither"), Some(false));
}

/// A preview that reveals an inline check must leave the select's open list and focus intact.
#[trial]
fn a_blend_preview_keeps_its_list_when_an_inline_check_appears() {
    let overlay = instance(1, EffectKind::GradientOverlay, true);
    let mut draft = LayerStyleDraft::new(LayerStyle { effects: vec![overlay], ..LayerStyle::default() });
    draft.page = LayerStylePage::Effect(EffectId(1));
    let mut spec = spec(EffectKind::GradientOverlay);
    spec.fields = vec![
        EffectField { key: "blend".into(), label: "Blend Mode".into(), kind: FieldKind::Blend },
        EffectField { key: "dither".into(), label: "Dither".into(), kind: FieldKind::InlineCheck },
    ];
    spec.defaults.set("blend", StyleValue::Text("Normal".into()));
    spec.defaults.set("dither", StyleValue::Bool(false));
    spec = spec.show_when("dither", "blend", vec![StyleValue::Text("Multiply".into())]);
    let modes = ["Normal", "Multiply"].map(|mode| craft_ui::contract::Entry::new(mode.to_owned(), mode.to_owned())).to_vec();
    let (mut fixture, host) = rig_of_modes(host(draft, vec![spec]), modes);
    assert!(named(&fixture, Role::CHECK_BOX, "Dither").is_empty());

    let blend = one(&fixture, Role::COMBO_BOX, "Blend Mode");
    fixture.click(&blend).settle();
    fixture.key(Key::ArrowDown, Modifiers::NONE).settle();
    assert!(named(&fixture, Role::CHECK_BOX, "Dither").len() == 1, "the preview reveals Dither");
    assert!(!named(&fixture, Role::LIST_BOX_OPTION, "Multiply").is_empty(), "the list remains open during preview");
    fixture.key(Key::Escape, Modifiers::NONE).settle();
    assert!(named(&fixture, Role::CHECK_BOX, "Dither").is_empty(), "Escape restores the original visibility");
    assert!(named(&fixture, Role::LIST_BOX_OPTION, "Multiply").is_empty(), "Escape closes the list");

    let blend = one(&fixture, Role::COMBO_BOX, "Blend Mode");
    fixture.click(&blend).settle();
    let multiply = one(&fixture, Role::LIST_BOX_OPTION, "Multiply");
    fixture.click(&multiply).settle();
    let dither = one(&fixture, Role::CHECK_BOX, "Dither");
    fixture.click(&dither).settle();
    assert_eq!(host.borrow().draft.style.effect(EffectId(1)).unwrap().params.bool("dither"), Some(true));
    focus(&mut fixture, &dither);
    fixture.key(Key::Space, Modifiers::NONE);
    assert_eq!(host.borrow().draft.style.effect(EffectId(1)).unwrap().params.bool("dither"), Some(false));
}

/// A room narrower than the Blend Mode and Dither row the page shows in [`ROOM`], wide enough for either alone.
const NARROW: Vec2 = Vec2::new(450.0, 1400.0);

/// When the page cannot hold a select and its inline check side by side, the check wraps below the select, whole, and
/// still takes clicks and the keyboard, editing only itself.
#[trial]
fn an_inline_check_wraps_below_its_select_in_a_narrow_page() {
    let rig = |room: Vec2| {
        let overlay = instance(1, EffectKind::GradientOverlay, true);
        let mut draft = LayerStyleDraft::new(LayerStyle { effects: vec![overlay], ..LayerStyle::default() });
        draft.page = LayerStylePage::Effect(EffectId(1));
        let mut spec = spec(EffectKind::GradientOverlay);
        spec.fields = vec![
            EffectField { key: "blend".into(), label: "Blend Mode".into(), kind: FieldKind::Blend },
            EffectField { key: "dither".into(), label: "Dither".into(), kind: FieldKind::InlineCheck },
        ];
        spec.defaults.set("blend", StyleValue::Text("Normal".into()));
        spec.defaults.set("dither", StyleValue::Bool(false));
        let modes = ["Normal", "Multiply"].map(|mode| craft_ui::contract::Entry::new(mode.to_owned(), mode.to_owned())).to_vec();
        let (mut fixture, host) = rig_of_modes(host(draft, vec![spec]), modes);
        fixture.room(room).settle();
        (fixture, host)
    };

    let (wide, _) = rig(ROOM);
    let wide_blend = one(&wide, Role::COMBO_BOX, "Blend Mode");
    let wide_dither = one(&wide, Role::CHECK_BOX, "Dither");
    assert!(wide_blend.rect.y_range().contains(wide_dither.center().y), "in the wide room Dither shares the Blend Mode row");
    let wide_label = painted_after(&wide, &wide_dither, "Dither").expect("Dither's label is painted after its box");
    let pair = wide_label.right() - one(&wide, Role::GROUP, "Gradient Overlay").rect.left();

    let (mut fixture, host) = rig(NARROW);
    let page = one(&fixture, Role::GROUP, "Gradient Overlay").rect;
    assert!(pair > page.width(), "the narrow page cannot hold the pair's row: {pair} in {page:?}");
    let blend = one(&fixture, Role::COMBO_BOX, "Blend Mode");
    assert!(blend.rect.width() >= wide_blend.rect.width() - 0.5 && page.contains_rect(blend.rect), "Blend Mode fits alone: {blend:?} in {page:?}");
    let dither = one(&fixture, Role::CHECK_BOX, "Dither");
    let label = painted_after(&fixture, &dither, "Dither").expect("Dither's label is painted whole after its box");
    assert!(dither.rect.top() >= blend.rect.bottom(), "Dither wraps below Blend Mode: {dither:?} under {blend:?}");
    assert!(page.contains_rect(dither.rect.union(label)), "Dither fits alone: {dither:?} and {label:?} in {page:?}");
    assert!(host.borrow().edits.is_empty(), "drawing the default emits no edit");

    fixture.click(&dither);
    {
        let host = host.borrow();
        let params = &host.draft.style.effect(EffectId(1)).unwrap().params;
        assert_eq!(params.bool("dither"), Some(true), "a click on the wrapped Dither checks it");
        assert_eq!(params.get("blend"), None, "the click leaves Blend Mode alone");
        assert!(matches!(host.edits.as_slice(), [EditEvent::Set { .. }]), "the click is one edit: {:?}", host.edits);
    }

    focus(&mut fixture, &blend);
    fixture.key(Key::Tab, Modifiers::NONE);
    assert!(fixture.focused_stop().is_some_and(|(id, _)| NodeKey::of(id) == dither.node), "Tab from Blend Mode reaches the wrapped Dither");
    fixture.key(Key::Space, Modifiers::NONE);
    let host = host.borrow();
    let params = &host.draft.style.effect(EffectId(1)).unwrap().params;
    assert_eq!(params.bool("dither"), Some(false), "Space toggles the wrapped Dither");
    assert_eq!(params.get("blend"), None, "the key leaves Blend Mode alone");
}

fn size_spec(kind: EffectKind) -> EffectSpec {
    let field = EffectField { key: "size".into(), label: "Size".into(), kind: FieldKind::Slider { min: 0.0, max: 250.0, unit: FieldUnit::Pixels } };
    let mut defaults = StyleParams::default();
    defaults.set("size", StyleValue::Number(5.0));
    EffectSpec { kind, label: Cow::Borrowed(""), fields: vec![field], defaults, show_when: Vec::new(), max_instances: None }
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

/// The Outer Glow page titles its rows in the reference application's three groups (storytold/photocraft#14944): each
/// heading opens a named group holding its own controls and none of another group's, top to bottom.
#[trial]
fn outer_glow_shows_its_rows_in_titled_groups() {
    let (fixture, _host) = page_rig(EffectKind::OuterGlow, None);
    let tree = fixture.tree();
    let within = |child: &Target, group: &Target| {
        std::iter::successors(tree.parent_of_key(child.node), |node| tree.parent_of_key(*node)).any(|node| node == group.node)
    };
    let groups = [
        ("Structure", vec![(Role::COMBO_BOX, "Blend Mode"), (Role::SLIDER, "Opacity"), (Role::SLIDER, "Noise"), (Role::COLOR_WELL, "Color")]),
        ("Elements", vec![(Role::COMBO_BOX, "Technique"), (Role::SLIDER, "Spread"), (Role::SLIDER, "Size")]),
        ("Quality", vec![(Role::SLIDER, "Range")]),
    ];
    let mut above = f32::NEG_INFINITY;
    for (title, _) in &groups {
        let group = one(&fixture, Role::GROUP, title);
        let heading = one(&fixture, Role::HEADING, title);
        assert!(within(&heading, &group), "the {title} heading titles its group");
        assert!(heading.rect.top() > above, "{title} comes below the group before it");
        above = heading.rect.top();
        for (other, other_rows) in &groups {
            for &(role, label) in other_rows {
                let inside = within(&one(&fixture, role, label), &group);
                assert_eq!(inside, other == title, "{label} is {}in the {title} group", if other == title { "" } else { "not " });
            }
        }
    }
}

/// storytold/photocraft#16710: the Gradient Overlay page shows its controls in one group titled Gradient, as the
/// reference application does; the page's Reset to Default and Make Default stay outside it.
#[trial]
fn gradient_overlay_shows_its_controls_in_one_gradient_group() {
    let (fixture, _host) = page_rig(EffectKind::GradientOverlay, None);
    let tree = fixture.tree();
    let within = |child: &Target, group: &Target| {
        std::iter::successors(tree.parent_of_key(child.node), |node| tree.parent_of_key(*node)).any(|node| node == group.node)
    };
    let heading = one(&fixture, Role::HEADING, "Gradient");
    let group = named(&fixture, Role::GROUP, "Gradient").into_iter().find(|group| within(&heading, group)).expect("the Gradient title heads a group");
    let angle = named(&fixture, Role::SPIN_BUTTON, "Angle")
        .into_iter()
        .next()
        .or_else(|| named(&fixture, Role::TEXT_INPUT, "Angle").into_iter().next())
        .expect("the Angle field");
    let rows = [
        one(&fixture, Role::COMBO_BOX, "Blend Mode"),
        one(&fixture, Role::SLIDER, "Opacity"),
        one(&fixture, Role::CHECK_BOX, "Reverse"),
        one(&fixture, Role::COMBO_BOX, "Style"),
        angle,
        one(&fixture, Role::SLIDER, "Scale"),
        one(&fixture, Role::COMBO_BOX, "Method"),
    ];
    for row in &rows {
        let label = name(tree, row.node).unwrap_or_default();
        assert!(within(row, &group), "{label} sits in the Gradient group");
        assert!(heading.rect.bottom() <= row.rect.top(), "the Gradient title heads {label}");
    }
    for label in ["Reset to Default", "Make Default"] {
        let button = fixture.by_label(label).expect(label);
        assert!(!within(&button, &group), "{label} stays outside the Gradient group");
    }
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

/// photocraft#14917: the Inner Glow page draws its rows in three titled sections, Structure, Elements and Quality, top
/// to bottom, with Noise right under Opacity and Source as a Center / Edge radio pair; a click on Center writes it.
#[trial]
fn inner_glow_groups_its_rows_and_offers_source_as_a_radio_pair() {
    let (mut fixture, host) = page_rig(EffectKind::InnerGlow, None);
    let section = |fixture: &Fixture, title: &str| {
        named(fixture, Role::GROUP, title).into_iter().map(|t| t.rect).reduce(|a, b| a.union(b)).unwrap_or_else(|| panic!("a {title} group"))
    };
    let [structure, elements, quality] = ["Structure", "Elements", "Quality"].map(|title| section(&fixture, title));
    assert!(structure.bottom() <= elements.top() && elements.bottom() <= quality.top(), "the groups stack Structure, Elements, Quality");
    let rows: [(&str, Role, &str); 9] = [
        ("Structure", Role::COMBO_BOX, "Blend Mode"),
        ("Structure", Role::SLIDER, "Opacity"),
        ("Structure", Role::SLIDER, "Noise"),
        ("Elements", Role::COMBO_BOX, "Technique"),
        ("Elements", Role::RADIO_BUTTON, "Center"),
        ("Elements", Role::RADIO_BUTTON, "Edge"),
        ("Elements", Role::SLIDER, "Choke"),
        ("Elements", Role::SLIDER, "Size"),
        ("Quality", Role::SLIDER, "Range"),
    ];
    for (title, role, label) in rows {
        let group = section(&fixture, title);
        assert!(group.contains_rect(one(&fixture, role, label).rect), "{label} sits in the {title} group");
    }
    let (opacity, noise) = (one(&fixture, Role::SLIDER, "Opacity"), one(&fixture, Role::SLIDER, "Noise"));
    assert!(opacity.rect.top() < noise.rect.top(), "Noise is under Opacity");
    assert!(named(&fixture, Role::COMBO_BOX, "Source").is_empty(), "Source is no longer a dropdown");

    let picked = |fixture: &Fixture, label: &str| fixture.tree().toggled_of(one(fixture, Role::RADIO_BUTTON, label).node) == Some(Mixed::Same(true));
    assert!(picked(&fixture, "Edge") && !picked(&fixture, "Center"), "Edge, the default, is the selected radio");
    let center = one(&fixture, Role::RADIO_BUTTON, "Center");
    fixture.click(&center).settle();
    assert!(picked(&fixture, "Center") && !picked(&fixture, "Edge"), "a click selects Center");
    let host = host.borrow();
    let written = host.draft.style.effect(EffectId(1)).and_then(|effect| effect.params.get("source").cloned());
    assert_eq!(written, Some(StyleValue::Text("center".into())), "the click writes Center to the instance");
}

/// A Stroke page with a Fill Type choice, as a host builds it: the Color row only for Color, the Gradient and Style
/// rows only for Gradient.
fn fill_type_spec() -> EffectSpec {
    let option = |value: &'static str, label: &'static str| ChoiceOption { value: value.into(), label: label.into() };
    let mut spec = EffectSpec::photoshop(EffectKind::Stroke);
    spec.fields.extend([
        EffectField {
            key: "fillType".into(),
            label: "Fill Type".into(),
            kind: FieldKind::Choice(vec![option("color", "Color"), option("gradient", "Gradient")].into()),
        },
        EffectField { key: "stops".into(), label: "Gradient".into(), kind: FieldKind::Gradient },
        EffectField { key: "style".into(), label: "Style".into(), kind: FieldKind::Choice(vec![option("linear", "Linear")].into()) },
    ]);
    let fill = |value: &str| vec![StyleValue::Text(value.to_owned())];
    spec.show_when("color", "fillType", fill("color")).show_when("stops", "fillType", fill("gradient")).show_when(
        "style",
        "fillType",
        fill("gradient"),
    )
}

/// Picking another Fill Type swaps the rows in the next pass: the page's row list is not fixed when the dialog opens.
#[trial]
fn a_fill_type_choice_shows_only_the_rows_of_the_chosen_type() {
    let effects = vec![EffectInstance { id: EffectId(1), kind: EffectKind::Stroke, on: true, params: StyleParams::default() }];
    let draft = LayerStyleDraft::new(LayerStyle { effects, ..LayerStyle::default() });
    let (mut fixture, host) = rig_of(host(draft, vec![fill_type_spec()]));
    assert!(named(&fixture, Role::COMBO_BOX, "Style").is_empty(), "the gradient rows are hidden while the fill is Color");
    assert!(named(&fixture, Role::GROUP, "Gradient").is_empty(), "the Gradient row is hidden while the fill is Color");
    assert!(fixture.by_label("Color").is_some(), "a missing Fill Type shows its first option's rows");
    assert!(fixture.by_label("Size").is_some(), "a row without a rule always shows");

    let fill = one(&fixture, Role::COMBO_BOX, "Fill Type");
    fixture.click(&fill).settle();
    let gradient = named(&fixture, Role::LIST_BOX_OPTION, "Gradient").into_iter().next().expect("the Gradient option");
    fixture.click(&gradient).settle();
    let chosen = host.borrow().draft.style.effect(EffectId(1)).and_then(|e| e.params.get("fillType").cloned());
    assert_eq!(chosen, Some(StyleValue::Text("gradient".into())));
    assert!(!named(&fixture, Role::COMBO_BOX, "Style").is_empty(), "the gradient rows show once Gradient is picked");
    assert!(!named(&fixture, Role::GROUP, "Gradient").is_empty(), "the Gradient row shows once Gradient is picked");
    assert!(fixture.by_label("Color").is_none(), "the Color row goes");
    assert!(fixture.by_label("Size").is_some());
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

/// Snap to Origin beside Pattern Overlay's pattern moves a moved pattern's origin back to (0, 0), both parts in one edit, and
/// leaves the other values as they are.
#[trial]
fn pattern_overlay_snap_to_origin_sets_the_phase_to_zero() {
    let mut params = EffectSpec::photoshop(EffectKind::PatternOverlay).defaults;
    params.set("phaseX", StyleValue::Number(12.0));
    params.set("phaseY", StyleValue::Number(-7.0));
    params.set("scale", StyleValue::Number(250.0));
    let (mut fixture, host) = page_rig(EffectKind::PatternOverlay, Some(params));
    let snap = one(&fixture, Role::BUTTON, "Snap to Origin");
    fixture.click(&snap);
    fixture.idle(2);
    let host = host.borrow();
    let [edit] = host.edits.as_slice() else { panic!("one edit: {}", host.edits.len()) };
    let written = edit.value().and_then(|style| style.effect(EffectId(1))).map(|e| e.params.clone()).unwrap_or_default();
    assert_eq!(written.number("phaseX"), Some(0.0));
    assert_eq!(written.number("phaseY"), Some(0.0));
    assert_eq!(written.number("scale"), Some(250.0), "the other values stay");
}

/// An instance with no stored phase already shows (0, 0), so Snap to Origin moves nothing and records no edit.
#[trial]
fn snap_to_origin_without_a_stored_phase_records_no_edit() {
    let (mut fixture, host) = page_rig(EffectKind::PatternOverlay, Some(StyleParams::default()));
    let snap = one(&fixture, Role::BUTTON, "Snap to Origin");
    fixture.click(&snap);
    fixture.idle(2);
    assert!(host.borrow().edits.is_empty(), "no edit: {}", host.borrow().edits.len());
}

/// Only Pattern Overlay's page offers Snap to Origin.
#[trial]
fn only_the_pattern_overlay_page_offers_snap_to_origin() {
    for kind in EffectKind::ALL {
        let (fixture, _host) = page_rig(kind, None);
        let shown = !named(&fixture, Role::BUTTON, "Snap to Origin").is_empty();
        assert_eq!(shown, kind == EffectKind::PatternOverlay, "{kind:?}");
    }
}

/// The number of Drop Shadows in the host's draft.
fn drop_shadows(host: &Rc<RefCell<Host>>) -> usize {
    host.borrow().draft.style.instances(EffectKind::DropShadow).count()
}

/// photocraft#14891: eleven clicks on the first Drop Shadow's `+` stop at the spec's ten; at ten every Drop Shadow's
/// `+` is greyed (no button left to press) and the `+` key adds none either. Removing one lets `+` add again.
#[trial]
fn the_plus_stops_at_ten_drop_shadows() {
    let draft = LayerStyleDraft::new(LayerStyle { effects: vec![instance(1, EffectKind::DropShadow, true)], ..LayerStyle::default() });
    let (mut fixture, host) = rig_of(host(draft, vec![EffectSpec::photoshop(EffectKind::DropShadow)]));
    let plus = one(&fixture, Role::BUTTON, "Add another Drop Shadow");
    for _ in 0..11 {
        fixture.click_at(plus.center());
        fixture.idle(2);
    }
    assert_eq!(drop_shadows(&host), 10, "eleven clicks on + give ten Drop Shadows");
    let adders: Vec<_> =
        fixture.by_role(Role::BUTTON).into_iter().filter(|b| name(fixture.tree(), b.node).is_some_and(|n| n.starts_with("Add another"))).collect();
    assert!(adders.iter().all(|b| !is_interactive(fixture.tree(), b.node)), "no + is pressable at ten");

    let row = one(&fixture, Role::LIST_ITEM, "Drop Shadow 1");
    fixture.click(&row);
    fixture.idle(2);
    fixture.type_key(Key::Plus, "+");
    fixture.idle(2);
    assert_eq!(drop_shadows(&host), 10, "the + key adds none at ten");

    fixture.click(&one(&fixture, Role::BUTTON, "Add a layer style"));
    fixture.idle(2);
    let entry = one(&fixture, Role::MENU_ITEM, "Drop Shadow");
    assert!(!is_interactive(fixture.tree(), entry.node), "the fx menu's Drop Shadow is greyed at ten");
    fixture.type_key(Key::Escape, "");
    fixture.idle(2);

    let minus = one(&fixture, Role::BUTTON, "Remove this Drop Shadow 1");
    fixture.click(&minus);
    fixture.idle(2);
    assert_eq!(drop_shadows(&host), 9);
    let plus = one(&fixture, Role::BUTTON, "Add another Drop Shadow 1");
    fixture.click(&plus);
    fixture.idle(2);
    assert_eq!(drop_shadows(&host), 10, "at nine + adds one again");
}

/// A Drop Shadow with its own `size`, so an action that rewrote an effect's values shows up in the tests below.
fn shadow(id: u32, size: f64) -> EffectInstance {
    let mut params = StyleParams::default();
    params.set("size", StyleValue::Number(size));
    EffectInstance { id: EffectId(id), kind: EffectKind::DropShadow, on: true, params }
}

/// A rig over Photoshop's ten tables, with `effects` in the style's order and `page` shown.
fn bar_rig(effects: Vec<EffectInstance>, page: LayerStylePage) -> (Fixture, Rc<RefCell<Host>>) {
    let mut draft = LayerStyleDraft::new(LayerStyle { effects, ..LayerStyle::default() });
    draft.page = page;
    rig_of(host(draft, EffectKind::ALL.into_iter().map(spec).collect()))
}

/// The instance ids of `style`, in the style's order.
fn ids(style: &LayerStyle) -> Vec<u32> {
    style.effects.iter().map(|effect| effect.id.0).collect()
}

/// Every instance of `style` by id, with its kind, its check and its parameters: two styles with the same entries hold
/// the same effects whichever order they are in, so this is what a move must leave untouched.
fn keyed(style: &LayerStyle) -> Vec<(u32, &'static str, bool, StyleParams)> {
    let mut keyed: Vec<(u32, &'static str, bool, StyleParams)> =
        style.effects.iter().map(|effect| (effect.id.0, effect.kind.key(), effect.on, effect.params.clone())).collect();
    keyed.sort_by_key(|entry| entry.0);
    keyed
}

/// The bar under the effect list: the fx button, move up, move down and delete. They stand under the list's rows, inside
/// its column, in that order from the leading edge, and all four are reachable for an effect that can move both ways.
#[trial]
fn the_effect_list_keeps_its_fx_move_and_delete_bar_under_it() {
    let effects = vec![shadow(1, 5.0), shadow(2, 15.0), shadow(3, 25.0)];
    let (fixture, _host) = bar_rig(effects, LayerStylePage::Effect(EffectId(2)));
    let (fx, up) = (one(&fixture, Role::BUTTON, "Add a layer style"), one(&fixture, Role::BUTTON, "Move effect up"));
    let (down, delete) = (one(&fixture, Role::BUTTON, "Move effect down"), one(&fixture, Role::BUTTON, "Delete effect"));
    let list = one(&fixture, Role::LIST, "Effects");
    let lowest = fixture.by_role(Role::LIST_ITEM).into_iter().map(|row| row.rect.bottom()).fold(f32::MIN, f32::max);
    for button in [&fx, &up, &down, &delete] {
        assert!(button.rect.top() >= lowest, "{:?} stands under the list's rows", button.rect);
        assert!(
            button.rect.left() >= list.rect.left() - 1.0 && button.rect.right() <= list.rect.right() + 1.0,
            "{:?} stays in the list's column",
            button.rect
        );
    }
    assert!(
        fx.rect.left() < up.rect.left() && up.rect.left() < down.rect.left() && down.rect.left() < delete.rect.left(),
        "fx, up, down and delete from the leading edge: {:?} {:?} {:?} {:?}",
        fx.rect,
        up.rect,
        down.rect,
        delete.rect
    );
    let tree = fixture.tree();
    assert!(
        [up, down, delete].iter().all(|button| is_interactive(tree, button.node)),
        "the middle one of three effects moves both ways and can be deleted"
    );
}

/// The arrows move the selected effect among the effects of its kind and touch nothing else: the same instances, each
/// with its own kind, check and parameters, in the other order.
#[trial]
fn the_bar_moves_an_effect_up_and_down_among_the_effects_of_its_kind() {
    let effects = vec![shadow(1, 5.0), shadow(2, 15.0), shadow(3, 25.0)];
    let (mut fixture, host) = bar_rig(effects, LayerStylePage::Effect(EffectId(2)));
    let before = host.borrow().draft.style.clone();
    fixture.click(&one(&fixture, Role::BUTTON, "Move effect up"));
    fixture.idle(2);
    {
        let host = host.borrow();
        assert_eq!(ids(&host.draft.style), [2, 1, 3], "the second Drop Shadow took the place of the first");
        assert_eq!(keyed(&host.draft.style), keyed(&before), "every effect kept its own kind, check and parameters");
        assert_eq!(host.draft.page, LayerStylePage::Effect(EffectId(2)), "the moved effect keeps its page");
    }
    fixture.click(&one(&fixture, Role::BUTTON, "Move effect down"));
    fixture.idle(2);
    let host = host.borrow();
    assert_eq!(ids(&host.draft.style), [1, 2, 3], "and it moved back down again");
    assert_eq!(host.draft.style, before, "the style is the one the dialog started with");
}

/// The trash takes the selected effect out of the list; the effects that stay keep their values, and the host is asked
/// for one style edit.
#[trial]
fn the_bar_deletes_the_selected_effect_and_keeps_the_others_as_they_are() {
    let satin = EffectInstance { id: EffectId(3), kind: EffectKind::Satin, on: true, params: StyleParams::default() };
    let effects = vec![shadow(1, 5.0), shadow(2, 15.0), satin];
    let (mut fixture, host) = bar_rig(effects, LayerStylePage::Effect(EffectId(1)));
    fixture.click(&one(&fixture, Role::BUTTON, "Delete effect"));
    fixture.idle(2);
    let host = host.borrow();
    assert_eq!(ids(&host.draft.style), [2, 3], "the selected Drop Shadow is gone from the list");
    let left = host.draft.style.effect(EffectId(2)).map(|effect| (effect.kind.key(), effect.on, effect.params.number("size")));
    assert_eq!(left, Some(("dropShadow", true, Some(15.0))), "the Drop Shadow that stays keeps its values");
    assert_eq!(host.edits.len(), 1, "the delete reaches the host as one style edit");
}

/// An effect with no sibling of its kind moves nowhere: the arrows are not pressable, and a click where they stand leaves
/// the style byte for byte as it was and asks the host for no edit.
#[trial]
fn a_single_effect_greys_the_move_buttons_and_moves_nothing() {
    let (mut fixture, host) = bar_rig(vec![shadow(1, 5.0)], LayerStylePage::Effect(EffectId(1)));
    let before = host.borrow().draft.style.clone();
    let (up, down) = (one(&fixture, Role::BUTTON, "Move effect up"), one(&fixture, Role::BUTTON, "Move effect down"));
    {
        let tree = fixture.tree();
        assert!(!is_interactive(tree, up.node) && !is_interactive(tree, down.node), "one effect of its kind has nowhere to move");
        assert!(is_interactive(tree, one(&fixture, Role::BUTTON, "Delete effect").node), "and the delete still works on it");
    }
    fixture.click_at(up.rect.center());
    fixture.click_at(down.rect.center());
    fixture.idle(2);
    let host = host.borrow();
    assert_eq!(host.draft.style, before, "the style is byte for byte what it was");
    assert!(host.edits.is_empty(), "and the host is asked for no edit");
}

/// With no effect at all there is nothing to move or delete: the three arrows are not pressable, a click on them changes
/// nothing, and the fx button still works.
#[trial]
fn a_dialog_with_no_effect_greys_move_and_delete_and_changes_nothing() {
    let (mut fixture, host) = bar_rig(Vec::new(), LayerStylePage::Blending);
    let before = host.borrow().draft.style.clone();
    {
        let tree = fixture.tree();
        for label in ["Move effect up", "Move effect down", "Delete effect"] {
            assert!(!is_interactive(tree, one(&fixture, Role::BUTTON, label).node), "{label} has no effect to act on");
        }
        assert!(is_interactive(tree, one(&fixture, Role::BUTTON, "Add a layer style").node), "fx still takes a pick");
    }
    for label in ["Move effect up", "Move effect down", "Delete effect"] {
        fixture.click_at(one(&fixture, Role::BUTTON, label).rect.center());
    }
    fixture.idle(2);
    let host = host.borrow();
    assert_eq!(host.draft.style, before, "the style with no effects is unchanged");
    assert!(host.edits.is_empty(), "and nothing is reported to the host");
}

/// The fx button's menu lists every effect the host has: the pick of a kind the layer lacks adds it turned on, and the
/// pick of a kind that takes only one turns on the layer's own effect and shows its page.
#[trial]
fn the_fx_menu_adds_an_effect_and_shows_the_one_the_layer_already_has() {
    let satin = EffectInstance { id: EffectId(2), kind: EffectKind::Satin, on: false, params: StyleParams::default() };
    let (mut fixture, host) = bar_rig(vec![shadow(1, 5.0), satin], LayerStylePage::Effect(EffectId(1)));
    fixture.click(&one(&fixture, Role::BUTTON, "Add a layer style"));
    fixture.idle(2);
    assert_eq!(fixture.by_role(Role::MENU_ITEM).len(), EffectKind::ALL.len(), "the menu lists every effect the host has");
    fixture.click(&one(&fixture, Role::MENU_ITEM, "Inner Glow"));
    fixture.idle(2);
    {
        let host = host.borrow();
        assert_eq!(ids(&host.draft.style), [1, 2, 3], "the picked effect is added after the effects of its kind");
        let added = host.draft.style.effect(EffectId(3)).map(|effect| (effect.kind.key(), effect.on));
        assert_eq!(added, Some(("innerGlow", true)), "the added Inner Glow is turned on");
    }
    fixture.click(&one(&fixture, Role::BUTTON, "Add a layer style"));
    fixture.idle(2);
    fixture.click(&one(&fixture, Role::MENU_ITEM, "Satin"));
    fixture.idle(2);
    let host = host.borrow();
    assert_eq!(ids(&host.draft.style), [1, 2, 3], "Satin takes one, so no second Satin is added");
    assert_eq!(host.draft.style.effect(EffectId(2)).map(|effect| effect.on), Some(true), "the layer's own Satin is turned on");
    assert_eq!(host.draft.page, LayerStylePage::Effect(EffectId(2)), "and its page shows");
}

/// The bar works on the effect the page shows, which is what the app's bar worked on: after the fx menu adds a second
/// Drop Shadow the new one is the page shown, and the trash takes that one out, not the row the list still leads.
#[trial]
fn the_bar_acts_on_the_effect_the_page_shows_after_the_fx_menu_adds_one() {
    let (mut fixture, host) = bar_rig(vec![shadow(1, 5.0)], LayerStylePage::Effect(EffectId(1)));
    fixture.click(&one(&fixture, Role::LIST_ITEM, "Drop Shadow"));
    fixture.idle(2);
    fixture.click(&one(&fixture, Role::BUTTON, "Add a layer style"));
    fixture.idle(2);
    fixture.click(&one(&fixture, Role::MENU_ITEM, "Drop Shadow"));
    fixture.idle(2);
    {
        let host = host.borrow();
        assert_eq!(ids(&host.draft.style), [1, 2], "the menu added a second Drop Shadow");
        assert_eq!(host.draft.page, LayerStylePage::Effect(EffectId(2)), "and the new one is the page shown");
    }
    fixture.click(&one(&fixture, Role::BUTTON, "Delete effect"));
    fixture.idle(2);
    let host = host.borrow();
    assert_eq!(ids(&host.draft.style), [1], "the trash took the effect the page shows, not the one the list leads");
    let left = host.draft.style.effect(EffectId(1)).map(|effect| (effect.kind.key(), effect.on, effect.params.number("size")));
    assert_eq!(left, Some(("dropShadow", true, Some(5.0))), "and the effect that stays keeps its values");
}

/// An effect that is turned off moves among its kind like any other, keeps its off check and its values, and the page
/// rule of a delete holds: the other instance of the kind shows, and with none of its kind left the Styles page does.
#[trial]
fn a_disabled_effect_moves_and_the_page_rule_holds_as_the_effects_of_a_kind_go() {
    let mut off = StyleParams::default();
    off.set("size", StyleValue::Number(15.0));
    let effects = vec![shadow(1, 5.0), EffectInstance { id: EffectId(2), kind: EffectKind::DropShadow, on: false, params: off }];
    let (mut fixture, host) = bar_rig(effects, LayerStylePage::Effect(EffectId(2)));
    fixture.click(&one(&fixture, Role::BUTTON, "Move effect up"));
    fixture.idle(2);
    {
        let host = host.borrow();
        assert_eq!(ids(&host.draft.style), [2, 1], "the off effect moved up among its kind");
        let moved = host.draft.style.effect(EffectId(2)).map(|effect| (effect.on, effect.params.number("size")));
        assert_eq!(moved, Some((false, Some(15.0))), "and it is still off with its own size");
        assert_eq!(host.draft.page, LayerStylePage::Effect(EffectId(2)), "with its page still shown");
    }
    fixture.click(&one(&fixture, Role::BUTTON, "Delete effect"));
    fixture.idle(2);
    {
        let host = host.borrow();
        assert_eq!(ids(&host.draft.style), [1], "the off effect is gone");
        assert_eq!(host.draft.page, LayerStylePage::Effect(EffectId(1)), "and the other instance of its kind shows");
    }
    fixture.click(&one(&fixture, Role::BUTTON, "Delete effect"));
    fixture.idle(2);
    let host = host.borrow();
    assert!(host.draft.style.effects.is_empty(), "the last effect of the kind goes too");
    assert_eq!(host.draft.page, LayerStylePage::Styles, "and the Styles page takes over when its kind has none left");
}

/// The value the Angle field shows.
fn angle_shown(fixture: &Fixture) -> Option<String> {
    let field =
        named(fixture, Role::SPIN_BUTTON, "Angle").into_iter().next().or_else(|| named(fixture, Role::TEXT_INPUT, "Angle").into_iter().next())?;
    fixture.tree().value_of(field.node).map(str::to_owned)
}

/// photocraft#15895: a new Inner Shadow keeps its own angle apart from the shared light. With Use Global Light on it shows
/// the shared angle; unticking shows its own factory angle and leaves the shared light where it was; ticking again
/// shows the shared angle, and unticking once more brings its own angle back.
#[trial]
fn a_new_inner_shadow_shows_its_own_angle_once_use_global_light_is_off() {
    let draft = LayerStyleDraft::new(LayerStyle::default());
    let (mut fixture, host) = rig_of(host(draft, vec![EffectSpec::photoshop(EffectKind::InnerShadow)]));
    let light = host.borrow().draft.style.global_light;
    fixture.click(&one(&fixture, Role::BUTTON, "Add a layer style"));
    fixture.idle(2);
    fixture.click(&one(&fixture, Role::MENU_ITEM, "Inner Shadow"));
    fixture.idle(2);
    let lit = angle_shown(&fixture);
    assert!(lit.as_deref().is_some_and(|text| text.contains(&light.to_string())), "the lit angle {lit:?} is the shared light {light}");

    let check = one(&fixture, Role::CHECK_BOX, "Use Global Light");
    fixture.click(&check);
    fixture.idle(2);
    let own = angle_shown(&fixture);
    assert_ne!(own, lit, "unticking shows the effect's own angle, not the shared one");
    assert_eq!(host.borrow().draft.style.global_light, light, "and the shared light stays");

    fixture.click(&one(&fixture, Role::CHECK_BOX, "Use Global Light"));
    fixture.idle(2);
    assert_eq!(angle_shown(&fixture), lit, "ticking again shows the shared angle");
    fixture.click(&one(&fixture, Role::CHECK_BOX, "Use Global Light"));
    fixture.idle(2);
    assert_eq!(angle_shown(&fixture), own, "and unticking brings the effect's own angle back");
    assert_eq!(host.borrow().draft.style.global_light, light);
}

/// photocraft#15895: the Inner Shadow page groups its rows under Structure (Blend Mode to Size) and Quality (Contour and
/// Noise), as the reference application does.
#[trial]
fn the_inner_shadow_page_groups_its_rows_under_structure_and_quality() {
    let (fixture, _host) = page_rig(EffectKind::InnerShadow, None);
    let structure = one(&fixture, Role::GROUP, "Structure");
    let quality = one(&fixture, Role::GROUP, "Quality");
    assert!(structure.rect.bottom() <= quality.rect.top(), "Structure comes above Quality");
    let (structure_title, quality_title) = (one(&fixture, Role::HEADING, "Structure"), one(&fixture, Role::HEADING, "Quality"));
    assert!(structure_title.rect.bottom() <= one(&fixture, Role::COMBO_BOX, "Blend Mode").rect.top(), "the Structure title heads its rows");
    assert!(
        one(&fixture, Role::SLIDER, "Size").rect.bottom() <= quality_title.rect.top()
            && quality_title.rect.bottom() <= one(&fixture, Role::CHECK_BOX, "Anti-aliased").rect.top(),
        "the Quality title stands between Size and the contour row"
    );
    for (role, label) in [(Role::COMBO_BOX, "Blend Mode"), (Role::CHECK_BOX, "Use Global Light"), (Role::SLIDER, "Distance"), (Role::SLIDER, "Size")]
    {
        let row = one(&fixture, role, label);
        assert!(structure.rect.contains_rect(row.rect), "{label} sits in Structure");
    }
    for (role, label) in [(Role::CHECK_BOX, "Anti-aliased"), (Role::SLIDER, "Noise")] {
        let row = one(&fixture, role, label);
        assert!(quality.rect.contains_rect(row.rect), "{label} sits in Quality");
    }
}

/// The painted run of `text` on the line of the check box `check` and after its start, nearest to it: the label the
/// check box shows after its box. The run is painted whole, inside its clip.
fn painted_after(fixture: &Fixture, check: &Target, text: &str) -> Option<egui::Rect> {
    let mark = check.rect;
    let found = fixture
        .texts()
        .iter()
        .filter(|run| run.text == text)
        .filter(|run| run.rect.left() > mark.left() && run.rect.center().y > mark.top() && run.rect.center().y < mark.bottom())
        .min_by(|a, b| a.rect.left().total_cmp(&b.rect.left()))?;
    assert!(!found.elided && found.clip.contains_rect(found.rect), "{text:?} is painted whole: {found:?}");
    Some(found.rect)
}

/// photocraft#16342: the Channels checks of Blending Options stand side by side on one line, each with its channel's
/// name painted after its box, for RGB, CMYK and Lab documents.
#[trial]
fn blending_channels_stand_in_one_row_each_named_after_its_box() {
    for names in [&["R", "G", "B"][..], &["C", "M", "Y", "K"], &["L", "a", "b"]] {
        let mut model = host(LayerStyleDraft::default(), Vec::new());
        model.channels = names.iter().map(|name| (*name).to_owned()).collect();
        let (fixture, _host) = rig_of(model);
        let mut before: Option<(Target, egui::Rect)> = None;
        for name in names {
            let check = one(&fixture, Role::CHECK_BOX, name);
            let label =
                painted_after(&fixture, &check, name).unwrap_or_else(|| panic!("{names:?}: {name} is painted after its box: {:?}", fixture.texts()));
            if let Some((previous, previous_label)) = &before {
                assert!(check.rect.left() >= previous_label.right() - 0.5, "{names:?}: {name} stands after the name before it");
                assert!(
                    check.rect.top() < previous.rect.bottom() && check.rect.bottom() > previous.rect.top(),
                    "{names:?}: {name} shares the line of the check before it"
                );
            }
            before = Some((check, label));
        }
    }
}

/// photocraft#16342: every Anti-aliased check beside a contour picker paints its label after its box, on each page
/// with a contour, Bevel & Emboss's Gloss Contour and Contour both.
#[trial]
fn each_anti_aliased_check_paints_its_label_after_its_box() {
    for (kind, count) in [
        (EffectKind::BevelEmboss, 2),
        (EffectKind::InnerShadow, 1),
        (EffectKind::InnerGlow, 1),
        (EffectKind::Satin, 1),
        (EffectKind::OuterGlow, 1),
        (EffectKind::DropShadow, 1),
    ] {
        let (fixture, _host) = page_rig(kind, None);
        let checks = named(&fixture, Role::CHECK_BOX, "Anti-aliased");
        assert_eq!(checks.len(), count, "{kind:?}: one Anti-aliased check per contour picker");
        for check in &checks {
            assert!(painted_after(&fixture, check, "Anti-aliased").is_some(), "{kind:?}: Anti-aliased is painted after its box: {check:?}");
        }
    }
}
