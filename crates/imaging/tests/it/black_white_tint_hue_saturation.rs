//! Tint rows are a view of the existing encoded-sRGB tint color; synthetic host values only.
use std::cell::{Cell, RefCell};
use std::rc::Rc;

use craft_behavior::{CancelReason, EditEvent, GesturePhase};
use craft_imaging::ui::adjust::{BlackWhite, BlackWhiteEditor};
use craft_theme::Srgba;
use craft_ui::contract::{Bind, Role};
use craft_ui::runtime::requests::ColorRequest;
use craft_ui::testing::access::name;
use craft_ui::testing::{Fixture, Target, trial};
use egui::{Key, Modifiers, vec2};

struct TintHost {
    value: BlackWhite,
    requests: Vec<ColorRequest>,
    phases: Vec<GesturePhase>,
    events: Vec<EditEvent<BlackWhite>>,
}
fn editor(value: BlackWhite) -> (Fixture, Rc<RefCell<TintHost>>) {
    editor_for(value, Rc::new(Cell::new(0)))
}
fn editor_for(value: BlackWhite, identity: Rc<Cell<u64>>) -> (Fixture, Rc<RefCell<TintHost>>) {
    editor_with_policy(value, identity, false)
}
fn editor_with_policy(value: BlackWhite, identity: Rc<Cell<u64>>, commit_only: bool) -> (Fixture, Rc<RefCell<TintHost>>) {
    let host = Rc::new(RefCell::new(TintHost { value, requests: Vec::new(), phases: Vec::new(), events: Vec::new() }));
    let held = host.clone();
    let mut fixture = Fixture::new(move |ui| {
        let mut host = held.borrow_mut();
        ui.push_id(identity.get(), |ui| {
            let binding = if commit_only { Bind::given(host.value) } else { Bind::bound(&mut host.value) };
            let out = BlackWhiteEditor::new("Black & White", binding).show(ui);
            if commit_only {
                for event in &out.edit.events {
                    if matches!(event, EditEvent::Commit { .. } | EditEvent::Set { .. }) {
                        let _ = event.apply(&mut host.value);
                    }
                }
            }
            host.phases.extend(out.edit.events.iter().filter_map(|event| event.phase()));
            host.events.extend(out.edit.events.iter().cloned());
            if let Some(request) = out.pick_color {
                host.requests.push(request);
            }
        });
    });
    fixture.room(vec2(500.0, 800.0)).settle();
    (fixture, host)
}
fn field(fixture: &Fixture, label: &str) -> Target {
    fixture
        .by_role(Role::SPIN_BUTTON)
        .into_iter()
        .find(|target| name(fixture.tree(), target.node) == Some(label))
        .unwrap_or_else(|| panic!("the {label} number field"))
}
fn shown(fixture: &Fixture, label: &str) -> f64 {
    let target = field(fixture, label);
    fixture
        .tree()
        .value_of(target.node)
        .unwrap()
        .chars()
        .filter(|c| c.is_ascii_digit() || *c == '.' || *c == '-')
        .collect::<String>()
        .parse()
        .unwrap()
}
fn type_into(fixture: &mut Fixture, label: &str, text: &str) {
    fixture.click(&field(fixture, label)).settle();
    fixture.key(Key::A, Modifiers::COMMAND).type_text(text);
    fixture.key(Key::Tab, Modifiers::NONE).settle();
}
fn click(fixture: &mut Fixture, label: &str) {
    fixture.click(&fixture.by_label(label).unwrap()).settle();
}

#[trial]
fn default_rows_are_disabled_and_toggling_retains_the_existing_tint() {
    let (mut fixture, host) = editor(BlackWhite::default());
    let color = host.borrow().value.tint_color;
    assert_eq!(color.to_rgba().0, [225, 211, 179, 255]);
    assert_eq!((shown(&fixture, "Hue"), shown(&fixture, "Saturation")), (42.0, 20.0));
    for label in ["Hue", "Saturation"] {
        assert!(fixture.tree().is_disabled_key(field(&fixture, label).node));
    }
    click(&mut fixture, "Tint");
    for label in ["Hue", "Saturation"] {
        assert!(!fixture.tree().is_disabled_key(field(&fixture, label).node));
    }
    click(&mut fixture, "Tint");
    click(&mut fixture, "Tint");
    assert_eq!(host.borrow().value.tint_color, color);
    assert_eq!((shown(&fixture, "Hue"), shown(&fixture, "Saturation")), (42.0, 20.0));
}

#[trial]
fn a_picker_answer_updates_both_rows_and_the_next_picker_request() {
    let default = BlackWhite::default();
    let value = BlackWhite::new(default.weights, true, default.tint_color);
    let (mut fixture, host) = editor(value);
    click(&mut fixture, "Tint Color");
    assert_eq!(host.borrow().requests.last().unwrap().key, "blackWhite.tint");
    // The host writes picker answers to the same tint_color field as before.
    let orange = Srgba::rgb(1.0, 128.0 / 255.0, 0.0);
    host.borrow_mut().value.tint_color = orange;
    fixture.settle();
    assert_eq!((shown(&fixture, "Hue"), shown(&fixture, "Saturation")), (30.0, 100.0));
    click(&mut fixture, "Tint Color");
    assert_eq!(host.borrow().requests.last().unwrap().color, Some(orange));
}

#[trial]
fn typed_components_clamp_on_tab_and_preserve_brightness_alpha_and_weights() {
    let value = BlackWhite::new([5.0; 6], true, Srgba::new(0.7, 0.5, 0.2, 0.4));
    let (mut fixture, host) = editor(value);
    for (input, expected) in [("999", 359.0), ("-999", 0.0)] {
        type_into(&mut fixture, "Hue", input);
        assert_eq!(shown(&fixture, "Hue"), expected);
        let color = host.borrow().value.tint_color;
        assert!((f64::from(color.to_hsb().h) - expected).abs() < 0.001);
        assert!((color.to_hsb().b - 0.7).abs() < 0.00001);
        assert_eq!(color.a, 0.4);
    }
    for (input, expected) in [("999", 100.0), ("-999", 0.0)] {
        type_into(&mut fixture, "Saturation", input);
        assert_eq!(shown(&fixture, "Saturation"), expected);
        let value = host.borrow().value;
        assert!((value.tint_color.to_hsb().b - 0.7).abs() < 0.00001);
        assert_eq!(value.tint_color.a, 0.4);
        assert_eq!(value.weights, [5.0; 6]);
        assert!(value.tint);
    }
    let gray = host.borrow().value.tint_color;
    assert_eq!((gray.r, gray.g, gray.b), (0.7, 0.7, 0.7));
}

#[trial]
fn slider_edits_change_the_bound_tint_and_reopening_uses_its_components() {
    let default = BlackWhite::default();
    let value = BlackWhite::new(default.weights, true, default.tint_color);
    let (mut fixture, host) = editor(value);
    let hue = fixture.by_role(Role::SLIDER).into_iter().find(|target| name(fixture.tree(), target.node) == Some("Hue")).unwrap();
    fixture.drag(&hue, vec2(hue.rect.width() * 0.2, 0.0)).settle();
    let after = host.borrow().value;
    assert_ne!(after.tint_color, value.tint_color);
    assert!((after.tint_color.to_hsb().b - value.tint_color.to_hsb().b).abs() < 0.00001);
    let (reopened, _) = editor(after);
    assert_eq!(shown(&reopened, "Hue"), shown(&fixture, "Hue"));
    assert_eq!(shown(&reopened, "Saturation"), shown(&fixture, "Saturation"));
}

fn gray_tint() -> BlackWhite {
    BlackWhite::new([5.0; 6], true, Srgba::new(0.7, 0.7, 0.7, 0.4))
}

fn blue_with_original_brightness_and_alpha(value: BlackWhite) {
    assert!(value.tint_color.r.abs() < 0.00001 && value.tint_color.g.abs() < 0.00001);
    assert!((value.tint_color.b - 0.7).abs() < 0.00001, "the remembered hue makes a blue tint");
    assert_eq!(value.tint_color.a, 0.4);
}

#[trial]
fn a_gray_tint_keeps_the_chosen_hue_through_weight_edits_and_tint_toggles() {
    let (mut fixture, host) = editor(gray_tint());
    type_into(&mut fixture, "Saturation", "0");
    let gray = host.borrow().value.tint_color;
    type_into(&mut fixture, "Hue", "240");
    fixture.idle(3);
    assert_eq!(shown(&fixture, "Hue"), 240.0);
    assert_eq!(host.borrow().value.tint_color, gray, "an achromatic hue does not alter RGB");
    host.borrow_mut().value.weights[0] = 45.0;
    fixture.settle();
    click(&mut fixture, "Tint");
    assert!(fixture.tree().is_disabled_key(field(&fixture, "Hue").node));
    click(&mut fixture, "Tint");
    assert_eq!(shown(&fixture, "Hue"), 240.0);
    type_into(&mut fixture, "Saturation", "100");
    blue_with_original_brightness_and_alpha(host.borrow().value);
    assert_eq!(host.borrow().value.weights, [45.0, 5.0, 5.0, 5.0, 5.0, 5.0]);
}

#[trial]
fn cancelling_hue_or_saturation_drag_restores_the_achromatic_hue_and_rgb() {
    for label in ["Hue", "Saturation"] {
        let (mut fixture, host) = editor(gray_tint());
        type_into(&mut fixture, "Hue", "240");
        let before = host.borrow().value;
        host.borrow_mut().phases.clear();
        host.borrow_mut().events.clear();
        let slider = fixture.by_role(Role::SLIDER).into_iter().find(|target| name(fixture.tree(), target.node) == Some(label)).unwrap();
        let by = vec2(slider.rect.width() * 0.15, 0.0);
        fixture.drag_hold_at(slider.center(), by).settle();
        assert_ne!(shown(&fixture, label), if label == "Hue" { 240.0 } else { 0.0 });
        fixture.key(Key::Escape, Modifiers::NONE).release_at(slider.center() + by).settle();
        assert_eq!(host.borrow().value, before);
        assert_eq!(shown(&fixture, "Hue"), 240.0);
        let phases = host.borrow().phases.clone();
        assert_eq!(phases.first(), Some(&GesturePhase::Begin));
        assert_eq!(phases.last(), Some(&GesturePhase::Cancel));
        assert!(!phases.contains(&GesturePhase::Commit), "the old gesture actor owns Escape rollback");
        let held = host.borrow();
        let cancels: Vec<_> = held
            .events
            .iter()
            .filter_map(|event| match event {
                EditEvent::Cancel { reason, before, .. } => Some((*reason, before)),
                _ => None,
            })
            .collect();
        assert_eq!(cancels.len(), 1, "Escape alone ends the real pointer gesture exactly once: {:?}", held.events);
        assert_eq!(cancels[0].0, CancelReason::Escape);
        assert!(cancels[0].1.is_some(), "an unchanged host retains its rollback snapshot");
        drop(held);
        type_into(&mut fixture, "Saturation", "100");
        blue_with_original_brightness_and_alpha(host.borrow().value);
    }
}

#[trial]
fn escape_alone_cancels_a_focused_tint_wheel_run_once_with_rollback() {
    for label in ["Hue", "Saturation"] {
        let (mut fixture, host) = editor(gray_tint());
        type_into(&mut fixture, "Hue", "240");
        let before = host.borrow().value;
        let slider = fixture.by_role(Role::SLIDER).into_iter().find(|target| name(fixture.tree(), target.node) == Some(label)).unwrap();
        fixture.access(craft_ui::testing::focus::AccessActionKind::Focus, &slider).settle();
        assert_eq!(fixture.tree().focused_key(), slider.node);
        host.borrow_mut().events.clear();
        fixture.frame(vec![craft_ui::testing::pointer::moved(slider.center())]);
        fixture.frame(vec![craft_ui::testing::pointer::wheel_lines(1.0)]);
        assert!(host.borrow().events.iter().any(|event| matches!(event, EditEvent::Begin { .. })));
        assert!(!host.borrow().events.iter().any(|event| matches!(event, EditEvent::Commit { .. })));
        fixture.key(Key::Escape, Modifiers::NONE).settle();
        fixture.advance(craft_behavior::GESTURE_GAP * 2.0).idle(3);
        assert_eq!(host.borrow().value, before);
        assert_eq!(shown(&fixture, "Hue"), 240.0);
        let held = host.borrow();
        let cancels: Vec<_> = held
            .events
            .iter()
            .filter_map(|event| match event {
                EditEvent::Cancel { reason, before, .. } => Some((*reason, before)),
                _ => None,
            })
            .collect();
        assert_eq!(cancels.len(), 1, "the focused wheel actor ends exactly once: {:?}", held.events);
        assert_eq!(cancels[0].0, CancelReason::Escape);
        assert!(cancels[0].1.is_some());
        assert!(!held.events.iter().any(|event| matches!(event, EditEvent::Commit { .. })));
    }
}

#[trial]
fn an_external_chromatic_tint_refreshes_a_previously_chosen_achromatic_hue() {
    let (mut fixture, host) = editor(gray_tint());
    type_into(&mut fixture, "Hue", "240");
    host.borrow_mut().value.tint_color = Srgba::new(0.1, 0.6, 0.1, 0.4);
    fixture.settle();
    assert_eq!(shown(&fixture, "Hue"), 120.0);
    type_into(&mut fixture, "Saturation", "0");
    assert_eq!(shown(&fixture, "Hue"), 120.0);
    type_into(&mut fixture, "Saturation", "100");
    let color = host.borrow().value.tint_color;
    assert!(color.r.abs() < 0.00001 && color.b.abs() < 0.00001);
    assert!((color.g - 0.6).abs() < 0.00001);
    assert_eq!(color.a, 0.4);
}

#[trial]
fn a_new_editor_target_does_not_inherit_an_equal_gray_targets_chosen_hue() {
    let identity = Rc::new(Cell::new(1));
    let (mut fixture, host) = editor_for(gray_tint(), identity.clone());
    type_into(&mut fixture, "Hue", "240");
    assert_eq!(shown(&fixture, "Hue"), 240.0);
    let gray = host.borrow().value.tint_color;
    // A host's actual target id scopes its editor, as PhotoCraft's document/layer inspector does.
    identity.set(2);
    fixture.settle();
    assert_eq!(host.borrow().value.tint_color, gray);
    assert_eq!(shown(&fixture, "Hue"), 0.0, "equal RGB from a different target carries no selected hue");
    type_into(&mut fixture, "Hue", "120");
    type_into(&mut fixture, "Saturation", "100");
    let color = host.borrow().value.tint_color;
    assert!(color.r.abs() < 0.00001 && color.b.abs() < 0.00001);
    assert!((color.g - 0.7).abs() < 0.00001);
    let (another, _) = editor(gray_tint());
    assert_eq!(shown(&another, "Hue"), 0.0, "another editor instance has independent memory");
}

#[trial]
fn same_target_gray_picker_answers_keep_hue_through_brightness_and_alpha_changes() {
    for (brightness, alpha) in [(0.7, 0.2), (0.3, 0.4), (0.2, 0.8)] {
        let (mut fixture, host) = editor(gray_tint());
        type_into(&mut fixture, "Hue", "240");
        click(&mut fixture, "Tint Color");
        assert_eq!(host.borrow().requests.last().unwrap().key, "blackWhite.tint");
        let answer = Srgba::new(brightness, brightness, brightness, alpha);
        host.borrow_mut().value.tint_color = answer;
        fixture.settle();
        assert_eq!(host.borrow().value.tint_color, answer, "remembering hue never changes the installed picker answer");
        assert_eq!(shown(&fixture, "Hue"), 240.0);
        assert_eq!(shown(&fixture, "Saturation"), 0.0);
        type_into(&mut fixture, "Saturation", "100");
        let color = host.borrow().value.tint_color;
        assert!(color.r.abs() < 0.00001 && color.g.abs() < 0.00001, "the retained hue still resaturates blue: {color:?}");
        assert!((color.b - brightness).abs() < 0.00001, "the picker answer's brightness survives");
        assert_eq!(color.a, alpha, "the picker answer's alpha survives");
    }
}

#[trial]
fn a_gray_host_replacement_during_hue_drag_cancels_once_without_restoring_the_old_value() {
    for weights_only in [false, true] {
        for escape in [false, true] {
            let (mut fixture, host) = editor(gray_tint());
            type_into(&mut fixture, "Hue", "240");
            host.borrow_mut().events.clear();
            let slider = fixture.by_role(Role::SLIDER).into_iter().find(|target| name(fixture.tree(), target.node) == Some("Hue")).unwrap();
            let by = vec2(slider.rect.width() * 0.15, 0.0);
            fixture.drag_hold_at(slider.center(), by).settle();
            let hue = shown(&fixture, "Hue");
            assert_ne!(hue, 240.0, "the real held Hue gesture has a proposal");
            assert!(host.borrow().events.iter().any(|event| matches!(event, EditEvent::Begin { .. })));
            let mut replacement = host.borrow().value;
            if weights_only {
                replacement.weights[0] += 20.0;
            } else {
                replacement.tint_color = Srgba::new(0.3, 0.3, 0.3, 0.8);
            }
            host.borrow_mut().value = replacement;
            fixture.settle();
            assert_eq!(host.borrow().value, replacement);
            assert_eq!(shown(&fixture, "Hue"), hue, "a gray answer keeps the selected hue");
            let next = slider.center() + by + vec2(30.0, 0.0);
            fixture.frame(vec![craft_ui::testing::pointer::moved(next)]).settle();
            if escape {
                fixture.key(Key::Escape, Modifiers::NONE).settle();
            }
            fixture.release_at(next).settle();
            assert_eq!(host.borrow().value, replacement, "neither movement, release nor Escape restores stale brightness, alpha or weights");
            let held = host.borrow();
            let cancels: Vec<_> = held
                .events
                .iter()
                .filter_map(|event| match event {
                    EditEvent::Cancel { reason, before, .. } => Some((*reason, before)),
                    _ => None,
                })
                .collect();
            assert_eq!(cancels.len(), 1, "the old gesture ends exactly once: {:?}", held.events);
            assert_eq!(cancels[0].0, CancelReason::HostChanged);
            assert!(cancels[0].1.is_none(), "a host replacement must carry no stale restore value");
            assert!(!held.events.iter().any(|event| matches!(event, EditEvent::Commit { .. })), "the cancelled old press never commits");
        }
    }
}

#[trial]
fn a_host_replacement_and_escape_in_the_same_pass_keeps_the_whole_tint_value() {
    for label in ["Hue", "Saturation"] {
        for pointer_drag in [true, false] {
            let (mut fixture, host) = editor(gray_tint());
            type_into(&mut fixture, "Hue", "240");
            let slider = fixture.by_role(Role::SLIDER).into_iter().find(|target| name(fixture.tree(), target.node) == Some(label)).unwrap();
            let by = vec2(slider.rect.width() * 0.15, 0.0);
            if pointer_drag {
                host.borrow_mut().events.clear();
                fixture.drag_hold_at(slider.center(), by).settle();
            } else {
                // Exercise a real focused wheel run as well as a captured pointer press.
                fixture.access(craft_ui::testing::focus::AccessActionKind::Focus, &slider).settle();
                assert_eq!(fixture.tree().focused_key(), slider.node, "the actual {label} slider owns keyboard focus");
                host.borrow_mut().events.clear();
                let before_wheel = shown(&fixture, label);
                fixture.frame(vec![craft_ui::testing::pointer::moved(slider.center())]);
                fixture.frame(vec![craft_ui::testing::pointer::wheel_lines(1.0)]);
                // The stacked SliderField paints its number before the slider processes the wheel.
                // One empty frame displays that proposal without settling past the active wheel run.
                fixture.frame(Vec::new());
                assert_eq!(shown(&fixture, label), before_wheel + 1.0, "one real wheel notch advances {label} by its configured unit step");
            }
            let selected_hue = shown(&fixture, "Hue");
            assert!(
                host.borrow().events.iter().any(|event| matches!(event, EditEvent::Begin { .. })),
                "a real {label} edit began (pointer: {pointer_drag})"
            );
            assert!(!host.borrow().events.iter().any(|event| matches!(event, EditEvent::Commit { .. })), "the gesture must still be running");
            assert!(
                !host.borrow().events.iter().any(|event| matches!(event, EditEvent::Cancel { .. })),
                "the proposal is sampled before any cancellation"
            );
            host.borrow_mut().events.clear();
            let mut replacement = host.borrow().value;
            replacement.tint_color = Srgba::new(0.3, 0.3, 0.3, 0.8);
            host.borrow_mut().value = replacement;
            // No intervening settle/frame: replacement and Escape arrive together.
            fixture.frame(vec![craft_ui::testing::input::key_press(Key::Escape, Modifiers::NONE)]);
            assert_eq!(host.borrow().value, replacement, "same-pass Escape must not restore the old {label} snapshot");
            assert_eq!(shown(&fixture, "Hue"), selected_hue, "a replaced gray target keeps the editor's current selected Hue");
            fixture.frame(vec![craft_ui::testing::focus::key_release(Key::Escape, Modifiers::NONE)]);
            if pointer_drag {
                fixture.release_at(slider.center() + by).settle();
            } else {
                fixture.frame(vec![craft_ui::testing::pointer::wheel_lines(1.0)]);
                fixture.advance(craft_behavior::GESTURE_GAP * 2.0).idle(3);
            }
            assert_eq!(host.borrow().value, replacement, "release or the old wheel run must not revive the stale {label} gesture");
            let held = host.borrow();
            let cancels: Vec<_> = held
                .events
                .iter()
                .filter_map(|event| match event {
                    EditEvent::Cancel { reason, before, .. } => Some((*reason, before)),
                    _ => None,
                })
                .collect();
            assert_eq!(cancels.len(), 1, "the original actor cancels exactly once: {:?}", held.events);
            // edit_intents handles any routed Escape/press cancellation before Slider::follow_target.
            // Otherwise follow_target ends this same gesture for HostChanged. The simultaneous
            // inputs do not promise which route wins; the single terminal outcome is identical.
            // The separate Escape-only and replacement-before-Escape trials assert each reason exactly.
            assert!(
                matches!(cancels[0].0, CancelReason::Escape | CancelReason::HostChanged),
                "unexpected cancellation (pointer: {pointer_drag}): {:?}",
                held.events
            );
            assert!(cancels[0].1.is_none(), "a replaced target owns no stale composite restore value");
            assert!(!held.events.iter().any(|event| matches!(event, EditEvent::Commit { .. })));
        }
    }
}

#[trial]
fn a_weight_replacement_on_saturation_release_cannot_be_overwritten_by_commit() {
    for commit_only in [false, true] {
        let (mut fixture, host) = editor_with_policy(gray_tint(), Rc::new(Cell::new(0)), commit_only);
        type_into(&mut fixture, "Hue", "240");
        let slider = fixture.by_role(Role::SLIDER).into_iter().find(|target| name(fixture.tree(), target.node) == Some("Saturation")).unwrap();
        let by = vec2(slider.rect.width() * 0.15, 0.0);
        host.borrow_mut().events.clear();
        fixture.drag_hold_at(slider.center(), by).settle();
        assert!(host.borrow().events.iter().any(|event| matches!(event, EditEvent::Begin { .. })));
        let mut replacement = host.borrow().value;
        replacement.weights[0] += 20.0;
        host.borrow_mut().value = replacement;
        // Only another component changed; the scalar alone cannot notice it.
        // Deliver the actual pointer release without a preceding empty frame.
        fixture.release_at(slider.center() + by).settle();
        assert_eq!(host.borrow().value, replacement, "Saturation must not restore old weights on release");
        assert_eq!(shown(&fixture, "Hue"), 240.0, "Saturation ownership is independent of retained Hue");
        let held = host.borrow();
        let cancels: Vec<_> = held
            .events
            .iter()
            .filter_map(|event| match event {
                EditEvent::Cancel { reason, before, .. } => Some((*reason, before)),
                _ => None,
            })
            .collect();
        assert_eq!(cancels.len(), 1);
        assert_eq!(cancels[0].0, CancelReason::HostChanged);
        assert!(cancels[0].1.is_none());
        assert!(!held.events.iter().any(|event| matches!(event, EditEvent::Commit { .. })));
    }
}

#[trial]
fn ordinary_weight_drag_keeps_its_rollback_with_targeted_tint_rows() {
    let (mut fixture, host) = editor(gray_tint());
    type_into(&mut fixture, "Hue", "240");
    let before = host.borrow().value;
    host.borrow_mut().events.clear();
    let slider = fixture.by_role(Role::SLIDER).into_iter().find(|target| name(fixture.tree(), target.node) == Some("Reds")).unwrap();
    let by = vec2(slider.rect.width() * 0.15, 0.0);
    fixture.drag_hold_at(slider.center(), by).settle();
    assert_ne!(host.borrow().value.weights[0], before.weights[0]);
    fixture.key(Key::Escape, Modifiers::NONE).release_at(slider.center() + by).settle();
    let held = host.borrow();
    assert_eq!(held.value, before, "target memory for Hue/Saturation must not clear ordinary row rollback");
    assert!(held.events.iter().any(|event| matches!(event, EditEvent::Cancel { before: Some(_), .. })));
    assert!(!held.events.iter().any(|event| matches!(event, EditEvent::Commit { .. })));
    assert_eq!(shown(&fixture, "Hue"), 240.0);
}

#[trial]
fn tint_drag_ownership_accepts_normal_preview_echoes_and_commit_only_hosts() {
    for label in ["Hue", "Saturation"] {
        for commit_only in [false, true] {
            for gray in [false, true] {
                let value = if gray { gray_tint() } else { BlackWhite::new([5.0; 6], true, Srgba::new(0.7, 0.2, 0.3, 0.4)) };
                let (mut fixture, host) = editor_with_policy(value, Rc::new(Cell::new(0)), commit_only);
                let slider = fixture.by_role(Role::SLIDER).into_iter().find(|target| name(fixture.tree(), target.node) == Some(label)).unwrap();
                let by = vec2(slider.rect.width() * 0.15, 0.0);
                fixture.drag_hold_at(slider.center(), by).settle();
                if commit_only {
                    assert_eq!(host.borrow().value, value, "the host really waits for Commit");
                }
                let end = slider.center() + by + vec2(15.0, 0.0);
                fixture.frame(vec![craft_ui::testing::pointer::moved(end)]).settle();
                fixture.release_at(end).settle();
                let held = host.borrow();
                assert!(
                    !held.events.iter().any(|event| matches!(event, EditEvent::Cancel { .. })),
                    "own echo/unchanged given value must not cancel: {:?}",
                    held.events
                );
                assert_eq!(held.events.iter().filter(|event| matches!(event, EditEvent::Commit { .. })).count(), 1);
                assert_eq!(held.value.tint_color.a, value.tint_color.a);
                assert_eq!(held.value.weights, value.weights);
                assert!((held.value.tint_color.to_hsb().b - value.tint_color.to_hsb().b).abs() < 0.00001);
                if !gray || label == "Saturation" {
                    assert_ne!(held.value.tint_color, value.tint_color);
                }
            }
        }
    }
}
