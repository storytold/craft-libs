//! Layout, focus and editing trials for the Layers panel's blend and lock rows.

use std::cell::RefCell;
use std::rc::Rc;

use craft_behavior::EditEvent;
use craft_layers::ui::mock::FakeLayers;
use craft_layers::ui::panel::LayersPanel;
use craft_layers::ui::rows::{BlendRows, LayerPropertyEdit};
use craft_layers::ui::tree::{LayerInfo, LayerKind, LayerPart, LayerProperties, LayerSelection, LayerTree as _, LockKind};
use craft_ui::contract::tooltip::DELAY;
use craft_ui::contract::{Role, Tracked};
use craft_ui::testing::pointer::moved;
use craft_ui::testing::{Fixture, trial};
use egui::{Key, Modifiers, Rect, vec2};

/// The rect of the run whose text starts with `start`, if the last frame painted one.
fn run(fixture: &Fixture, start: &str) -> Option<Rect> {
    fixture.texts().iter().find(|run| run.text.starts_with(start)).map(|run| run.rect)
}

#[trial]
fn opacity_and_fill_remain_visible_in_a_narrow_dock() {
    for width in [190.0, 320.0] {
        let modes = FakeLayers::sample().blend_modes(false, "normal");
        let mut properties = LayerProperties::new("normal");
        properties.opacity = 73.0;
        properties.fill = 56.0;
        properties.editable = true;
        let mut fixture = Fixture::new(move |ui| {
            ui.set_width(width);
            let mut clip = ui.clip_rect();
            clip.max.x = ui.cursor().left() + width;
            ui.set_clip_rect(clip);
            let _ = BlendRows::new(Some(&properties), &modes).show(ui);
        });
        fixture.settle();

        for value in ["73", "56"] {
            let text = fixture.texts().iter().find(|run| run.text.starts_with(value)).expect(value);
            assert!(!text.elided && text.clip.contains_rect(text.rect), "{width} pt dock clips {value}: {text:?}");
        }
        let opacity = fixture.by_label("Opacity").expect("Opacity spin button").rect;
        let fill = fixture.by_label("Fill").expect("Fill spin button").rect;
        assert!(opacity.bottom() <= fill.top(), "{width} pt dock overlaps the percentage fields");
        assert!((opacity.left() - fill.left()).abs() <= 1.0, "{width} pt dock misaligns the percentage fields");
    }
}

/// The blend select's and Opacity's rects in a dock `width` wide at `density` and `text`.
fn rects_in(width: f32, density: craft_theme::Size, text: craft_theme::TextSize) -> (Rect, Rect) {
    let modes = FakeLayers::sample().blend_modes(false, "normal");
    let mut properties = LayerProperties::new("normal");
    properties.editable = true;
    let mut fixture = Fixture::new(move |ui| {
        ui.set_width(width);
        let _ = BlendRows::new(Some(&properties), &modes).show(ui);
    });
    fixture.density(density).text_size(text).settle();
    let select = fixture.by_role(Role::COMBO_BOX).first().expect("the blend select").rect;
    let opacity = fixture.by_label("Opacity").expect("Opacity spin button").rect;
    (select, opacity)
}

#[trial]
fn opacity_stands_beside_the_blend_select_where_both_fit() {
    use craft_theme::{Size, TextSize};
    // The blend select gives way to the lock strip, so the grid stacks only when the lock strip and the percentage
    // column do not fit beside each other, not when the select asks for a whole field.
    for (width, density, text) in [(300.0, Size::Compact, TextSize::Small), (400.0, Size::Comfortable, TextSize::Medium)] {
        let (select, opacity) = rects_in(width, density, text);
        assert!(opacity.left() >= select.right(), "{width} pt dock: Opacity {opacity:?} stands beside the blend select {select:?}");
    }
}

#[trial]
fn a_field_keeps_its_side_label_while_its_tooltip_shows() {
    let modes = FakeLayers::sample().blend_modes(false, "normal");
    let mut properties = LayerProperties::new("normal");
    properties.opacity = 80.0;
    properties.editable = true;
    let mut fixture = Fixture::new(move |ui| {
        ui.set_width(320.0);
        let _ = BlendRows::new(Some(&properties), &modes).show(ui);
    });
    fixture.settle();
    let label = run(&fixture, "Opacity").expect("the Opacity label shows");
    let value = run(&fixture, "80").expect("the Opacity value shows");
    fixture.frame(vec![moved(value.center())]);
    fixture.advance(DELAY);
    fixture.settle();
    let texts: Vec<_> = fixture.texts().iter().map(|run| (run.text.clone(), run.rect)).collect();
    let shown: Vec<Rect> = fixture.texts().iter().filter(|run| run.text.starts_with("Opacity")).map(|run| run.rect).collect();
    assert!(shown.len() >= 2, "the tooltip shows beside the label: {texts:?}");
    assert!(shown.contains(&label), "the label stays where it was while the tooltip shows: {label:?} in {texts:?}");
}

/// The host needs both the clamped edit and its validation report to show its own alert.
#[trial]
fn opacity_and_fill_report_typed_values_past_their_range() {
    use craft_layers::ui::rows::LayerPropertyEdit;
    use egui::{Key, Modifiers};
    use std::cell::RefCell;
    use std::rc::Rc;

    for caption in ["Opacity", "Fill"] {
        for (typed, kept) in [("150", 100.0), ("-5", 0.0)] {
            let modes = FakeLayers::sample().blend_modes(false, "normal");
            let mut properties = LayerProperties::new("normal");
            properties.opacity = 50.0;
            properties.fill = 50.0;
            properties.editable = true;
            let events = Rc::new(RefCell::new(Vec::new()));
            let seen = Rc::clone(&events);
            let mut fixture = Fixture::new(move |ui| {
                ui.set_width(320.0);
                seen.borrow_mut().extend(BlendRows::new(Some(&properties), &modes).show(ui).events);
            });
            fixture.settle();
            let field = fixture.by_label(caption).expect("the percent field");
            fixture.click(&field).settle();
            fixture.key(Key::A, Modifiers::COMMAND).type_text(typed).key(Key::Enter, Modifiers::NONE).settle();
            let seen = events.borrow();
            let alerts: Vec<_> = seen
                .iter()
                .filter_map(|event| match event {
                    LayerPropertyEdit::OutOfRange(alert) => Some(alert),
                    _ => None,
                })
                .collect();
            assert_eq!(alerts.len(), 1, "{caption} reports the invalid commit once: {seen:?}");
            assert_eq!(alerts[0].typed, typed.parse::<f64>().unwrap());
            assert_eq!(alerts[0].kept, kept);
            assert!(
                seen.iter().any(|event| match event {
                    LayerPropertyEdit::Opacity(edit) if caption == "Opacity" => edit.value() == Some(&kept),
                    LayerPropertyEdit::Fill(edit) if caption == "Fill" => edit.value() == Some(&kept),
                    _ => false,
                }),
                "the clamped value still reaches the host: {seen:?}"
            );
        }
    }
}

/// Whole-percent hosts can reject typing before it reaches History while keeping scrubs live.
#[trial]
fn whole_percentages_refuse_fractional_typing_and_keep_scrub_updates() {
    use craft_behavior::EditEvent;
    use craft_layers::ui::rows::LayerPropertyEdit;
    use craft_ui::runtime::env::Env;
    use egui::{Key, Modifiers, vec2};
    use std::cell::RefCell;
    use std::rc::Rc;

    for caption in ["Opacity", "Fill"] {
        let modes = FakeLayers::sample().blend_modes(false, "normal");
        let mut initial = LayerProperties::new("normal");
        initial.opacity = 50.0;
        initial.fill = 50.0;
        initial.whole_percentages = true;
        let properties = Rc::new(RefCell::new(initial));
        let events = Rc::new(RefCell::new(Vec::new()));
        let decimal = Rc::new(RefCell::new(String::new()));
        let (held, seen, typed) = (Rc::clone(&properties), Rc::clone(&events), Rc::clone(&decimal));
        let mut fixture = Fixture::new(move |ui| {
            *typed.borrow_mut() = Env::of(ui).format().number_ungrouped(33.6, 1);
            let mut properties = held.borrow_mut();
            let out = BlendRows::new(Some(&properties), &modes).show(ui);
            for event in &out.events {
                match event {
                    LayerPropertyEdit::Opacity(edit) => {
                        if let Some(value) = edit.landed() {
                            properties.opacity = *value;
                        }
                    }
                    LayerPropertyEdit::Fill(edit) => {
                        if let Some(value) = edit.landed() {
                            properties.fill = *value;
                        }
                    }
                    _ => {}
                }
            }
            seen.borrow_mut().extend(out.events);
        });
        fixture.settle();
        let amount = || if caption == "Opacity" { properties.borrow().opacity } else { properties.borrow().fill };
        let field = fixture.by_label(caption).expect("the percent field");
        let fractional = decimal.borrow().clone();
        fixture.click(&field).key(Key::A, Modifiers::COMMAND).type_text(&fractional).settle();
        assert_eq!(amount(), 50.0, "fractional typing has no provisional document value");
        fixture.key(Key::Enter, Modifiers::NONE).settle();
        assert_eq!(amount(), 50.0, "the refused fraction keeps the old value");
        assert!(
            !events
                .borrow()
                .iter()
                .any(|event| matches!(event, LayerPropertyEdit::Opacity(edit) | LayerPropertyEdit::Fill(edit) if edit.value().is_some())),
            "a refused fraction sends no value to History"
        );
        assert!(
            events.borrow().iter().any(|event| matches!(event, LayerPropertyEdit::OutOfRange(alert) if alert.typed == 33.6 && alert.kept == 50.0))
        );

        events.borrow_mut().clear();
        fixture.click(&field).key(Key::A, Modifiers::COMMAND).type_text("25").settle();
        assert_eq!(amount(), 50.0, "whole typing also waits for its commit");
        fixture.key(Key::Enter, Modifiers::NONE).settle();
        assert_eq!(amount(), 25.0);
        assert!(!events.borrow().iter().any(|event| matches!(event, LayerPropertyEdit::OutOfRange(_))));

        events.borrow_mut().clear();
        let label = fixture.texts().iter().find(|text| text.text == caption).expect("the scrub caption").rect.center();
        fixture.drag_hold_at(label, vec2(20.0, 0.0));
        assert!(amount() > 25.0, "{caption}: the scrub changes the provisional value before release: {:?}", events.borrow());
        assert!(
            events.borrow().iter().any(|event| matches!(
                event,
                LayerPropertyEdit::Opacity(EditEvent::Update { .. }) | LayerPropertyEdit::Fill(EditEvent::Update { .. })
            ))
        );
        fixture.release_at(label + vec2(20.0, 0.0)).settle();

        properties.borrow_mut().whole_percentages = false;
        events.borrow_mut().clear();
        fixture.settle();
        let before_typing = amount();
        let field = fixture.by_label(caption).expect("the percent field");
        fixture.click(&field).key(Key::A, Modifiers::COMMAND).type_text(&fractional).settle();
        assert_eq!(amount(), before_typing, "the default mode waits for commit");
        fixture.key(Key::Enter, Modifiers::NONE).settle();
        assert_eq!(amount(), 34.0, "the default mode rounds fractional input on commit");
        assert!(!events.borrow().iter().any(|event| matches!(event, LayerPropertyEdit::OutOfRange(_))));
    }
}

/// Leaving a draft through the slider chevron must start its gesture at a value the host accepted.
#[trial]
fn a_popup_scrub_after_a_draft_keeps_the_accepted_start_through_commit_or_cancel() {
    use craft_behavior::{EditEvent, Mixed};
    use craft_layers::ui::rows::LayerPropertyEdit;
    use craft_ui::contract::Role;
    use craft_ui::runtime::env::Env;
    use egui::{Key, Modifiers, vec2};
    use std::cell::RefCell;
    use std::rc::Rc;

    for caption in ["Opacity", "Fill"] {
        for fraction in [true, false] {
            for cancel in [false, true] {
                let modes = FakeLayers::sample().blend_modes(false, "normal");
                let mut initial = LayerProperties::new("normal");
                initial.opacity = 50.0;
                initial.fill = 50.0;
                initial.whole_percentages = true;
                let properties = Rc::new(RefCell::new(initial));
                let events = Rc::new(RefCell::new(Vec::new()));
                let draft = Rc::new(RefCell::new(String::new()));
                let (held, seen, typed) = (Rc::clone(&properties), Rc::clone(&events), Rc::clone(&draft));
                let mut fixture = Fixture::new(move |ui| {
                    *typed.borrow_mut() = Env::of(ui).format().number_ungrouped(if fraction { 33.6 } else { 25.0 }, 1);
                    let mut props = held.borrow_mut();
                    let out = BlendRows::new(Some(&props), &modes).show(ui);
                    for event in out.events {
                        match event {
                            LayerPropertyEdit::Opacity(edit) if caption == "Opacity" => {
                                edit.apply(&mut props.opacity);
                                seen.borrow_mut().push(edit);
                            }
                            LayerPropertyEdit::Fill(edit) if caption == "Fill" => {
                                edit.apply(&mut props.fill);
                                seen.borrow_mut().push(edit);
                            }
                            _ => {}
                        }
                    }
                });
                fixture.settle();
                let field = fixture.by_label(caption).expect("the percent field");
                let typed = draft.borrow().clone();
                fixture.click(&field).key(Key::A, Modifiers::COMMAND).type_text(&typed).settle();
                assert!(events.borrow().is_empty(), "the draft has no provisional application edit");
                let chevron = fixture
                    .by_role(Role::BUTTON)
                    .into_iter()
                    .find(|target| fixture.tree().name_of(target.node) == Some("Slider") && field.rect.y_range().contains(target.center().y))
                    .expect("this field's popup slider chevron")
                    .center();
                let delta = vec2(20.0, 0.0);
                fixture.drag_hold_at(chevron, delta);
                let accepted = if fraction { 50.0 } else { 25.0 };
                assert!(
                    events.borrow().iter().any(|edit| matches!(edit,
                        EditEvent::Begin { before: Mixed::Same(before), .. } if *before == accepted
                    )),
                    "the popup scrub begins at the accepted application value: {:?}",
                    events.borrow()
                );
                assert!(
                    events.borrow().iter().any(|edit| matches!(edit, EditEvent::Update { value, .. } if *value > accepted)),
                    "the scrub remains live: {:?}",
                    events.borrow()
                );
                if cancel {
                    fixture.key(Key::Escape, Modifiers::NONE).settle();
                }
                fixture.release_at(chevron + delta).settle();
                let edits = events.borrow();
                if cancel {
                    assert!(
                        edits.iter().any(|edit| matches!(edit,
                            EditEvent::Cancel { before: Some(Mixed::Same(before)), .. } if *before == accepted
                        )),
                        "cancel retains the accepted start: {edits:?}"
                    );
                    let props = properties.borrow();
                    assert_eq!(if caption == "Opacity" { props.opacity } else { props.fill }, accepted);
                } else {
                    assert!(
                        edits.iter().any(|edit| matches!(edit,
                            EditEvent::Commit { before: Mixed::Same(before), after, .. } if *before == accepted && *after > accepted
                        )),
                        "commit retains the accepted start: {edits:?}"
                    );
                }
                if fraction {
                    assert!(
                        !edits.iter().any(|edit| matches!(edit, EditEvent::Set { .. })
                            || matches!(edit, EditEvent::Commit { before: Mixed::Same(before), .. } if *before == 34.0)),
                        "a rejected fraction creates no typed history or rounded gesture start: {edits:?}"
                    );
                }
            }
        }
    }
}

#[trial]
fn opacity_and_fill_commit_text_once_and_keep_scrub_preview() {
    let modes = FakeLayers::sample().blend_modes(false, "normal");
    let mut properties = LayerProperties::new("normal");
    properties.opacity = 80.0;
    properties.fill = 65.0;
    properties.editable = true;
    let seen = Rc::new(RefCell::new(Vec::new()));
    let events = seen.clone();
    let mut fixture = Fixture::new(move |ui| {
        ui.set_width(320.0);
        events.borrow_mut().extend(BlendRows::new(Some(&properties), &modes).show(ui).events);
    });
    fixture.settle();

    for (value, finish) in [("80", Key::Escape), ("80", Key::Enter), ("65", Key::Tab)] {
        let at = run(&fixture, value).expect("the numeric value is visible").center();
        fixture.click_at(at).key(Key::A, Modifiers::COMMAND).type_text("30");
        assert!(seen.borrow().is_empty(), "typing {value} does not edit the layer");
        fixture.key(finish, Modifiers::NONE).settle();
        let edits = std::mem::take(&mut *seen.borrow_mut());
        match finish {
            Key::Escape => assert!(edits.is_empty()),
            Key::Enter => assert!(matches!(edits.as_slice(), [LayerPropertyEdit::Opacity(EditEvent::Set { after, .. })] if *after == 30.0)),
            Key::Tab => assert!(matches!(edits.as_slice(), [LayerPropertyEdit::Fill(EditEvent::Set { after, .. })] if *after == 30.0)),
            _ => unreachable!(),
        }
    }

    for (value, key) in [("80", Key::ArrowUp), ("65", Key::ArrowDown)] {
        let at = run(&fixture, value).expect("the numeric value is visible").center();
        fixture.click_at(at).key(Key::A, Modifiers::COMMAND).type_text("40");
        assert!(seen.borrow().is_empty(), "typing in {value} still leaves the layer unchanged");
        fixture.key(key, Modifiers::NONE).settle();
        let edits = std::mem::take(&mut *seen.borrow_mut());
        match key {
            Key::ArrowUp => assert!(matches!(edits.last(), Some(LayerPropertyEdit::Opacity(EditEvent::Set { after, .. })) if *after == 41.0)),
            Key::ArrowDown => assert!(matches!(edits.last(), Some(LayerPropertyEdit::Fill(EditEvent::Set { after, .. })) if *after == 39.0)),
            _ => unreachable!(),
        }
    }

    assert!(fixture.by_role(Role::SLIDER).is_empty());
    fixture.key(Key::ArrowDown, Modifiers::ALT).settle();
    assert!(!fixture.by_role(Role::SLIDER).is_empty(), "Alt+Down still opens the popup slider");
    assert!(seen.borrow().is_empty(), "opening the slider does not step the value");
    fixture.key(Key::Escape, Modifiers::NONE).settle();

    let label = run(&fixture, "Opacity").expect("the Opacity scrub label is visible").center();
    fixture.drag_at_pausing(label, vec2(-24.0, 0.0), |_| {
        assert!(seen.borrow().iter().any(|event| matches!(event, LayerPropertyEdit::Opacity(EditEvent::Update { value, .. }) if *value < 80.0)));
    });
    assert!(seen.borrow().iter().any(|event| matches!(event, LayerPropertyEdit::Opacity(EditEvent::Commit { after, .. }) if *after < 80.0)));
}

/// The rows with editable Opacity 80 and Fill 65, recording their edits.
fn editable_rows() -> (Fixture, Rc<RefCell<Vec<LayerPropertyEdit>>>) {
    let modes = FakeLayers::sample().blend_modes(false, "normal");
    let mut properties = LayerProperties::new("normal");
    properties.opacity = 80.0;
    properties.fill = 65.0;
    properties.editable = true;
    let seen = Rc::new(RefCell::new(Vec::new()));
    let events = seen.clone();
    let mut fixture = Fixture::new(move |ui| {
        ui.set_width(320.0);
        events.borrow_mut().extend(BlendRows::new(Some(&properties), &modes).show(ui).events);
    });
    fixture.settle();
    (fixture, seen)
}

/// The focused field's name and whether its whole text is selected.
fn focus_and_selection(fixture: &Fixture) -> (Option<String>, bool) {
    use craft_ui::testing::access::focused_key;
    let node = focused_key(fixture.tree());
    let name = ["Opacity", "Fill"].into_iter().find(|label| fixture.by_label(label).is_some_and(|field| field.node == node));
    let selected = fixture.focused().and_then(|id| fixture.tree().text_selection(id)).is_some_and(|(anchor, focus)| anchor.1.abs_diff(focus.1) >= 2);
    (name.map(str::to_owned), selected)
}

/// photocraft#19889: Tab and Shift+Tab in Opacity or Fill commit and move to the other field with its text selected,
/// never to a Lock button.
#[trial]
fn tab_and_shift_tab_cycle_between_opacity_and_fill() {
    let (mut fixture, seen) = editable_rows();
    let at = run(&fixture, "80").expect("the Opacity value shows").center();
    fixture.click_at(at).key(Key::A, Modifiers::COMMAND).type_text("50");
    fixture.key(Key::Tab, Modifiers::NONE).settle();
    assert!(matches!(seen.borrow().as_slice(), [LayerPropertyEdit::Opacity(EditEvent::Set { after, .. })] if *after == 50.0), "Tab commits Opacity");
    assert_eq!(focus_and_selection(&fixture), (Some("Fill".to_owned()), true), "Tab from Opacity goes to Fill");

    fixture.key(Key::Tab, Modifiers::NONE).settle();
    assert_eq!(focus_and_selection(&fixture), (Some("Opacity".to_owned()), true), "Tab from Fill wraps to Opacity");
    fixture.key(Key::Tab, Modifiers::SHIFT).settle();
    assert_eq!(focus_and_selection(&fixture), (Some("Fill".to_owned()), true), "Shift+Tab from Opacity goes to Fill");
    fixture.key(Key::Tab, Modifiers::SHIFT).settle();
    assert_eq!(focus_and_selection(&fixture), (Some("Opacity".to_owned()), true), "Shift+Tab from Fill goes to Opacity");
    assert_eq!(seen.borrow().len(), 1, "Tab with an unchanged value edits nothing");
}

/// photocraft#19893: a single click in the value puts a caret at the click; a double-click still selects it all.
#[trial]
fn a_click_in_the_value_places_a_caret() {
    for value in ["80", "65"] {
        let (mut fixture, seen) = editable_rows();
        let text = run(&fixture, value).expect("the value shows");
        let at = egui::pos2(text.left() + text.width() * 0.3, text.center().y);
        fixture.click_at(at).settle();
        let focused = fixture.focused().expect("the click focuses the field");
        let (anchor, focus) = fixture.tree().text_selection(focused).expect("the field exposes its caret");
        assert_eq!(anchor, focus, "a click in {value} selects nothing");
        assert!(focus.1 > 0 && focus.1 < 2, "the caret sits between the digits of {value}: {focus:?}");
        fixture.key(Key::Backspace, Modifiers::NONE).key(Key::Enter, Modifiers::NONE).settle();
        // Backspace at the caret takes the digit before it, not the whole value.
        let want: f64 = format!("{}{}", &value[..focus.1 - 1], &value[focus.1..]).parse().unwrap_or_default();
        assert!(
            seen.borrow().iter().any(|edit| matches!(edit, LayerPropertyEdit::Opacity(EditEvent::Set { after, .. }) | LayerPropertyEdit::Fill(EditEvent::Set { after, .. }) if *after == want)),
            "the edit happens at the caret: {want} in {:?}",
            seen.borrow()
        );
    }
}

/// photocraft#19893: a double-click in Opacity or Fill selects the whole value, on its digits or beside them (the unit,
/// the room up to the slider button), so typing replaces it; the fields show and commit whole percents, so a typed
/// fraction commits rounded.
#[trial]
fn a_double_click_selects_the_whole_value_and_fractions_round() {
    let set = |seen: &RefCell<Vec<LayerPropertyEdit>>, want: f64| {
        seen.borrow().iter().any(|edit| {
            matches!(edit, LayerPropertyEdit::Opacity(EditEvent::Set { after, .. }) | LayerPropertyEdit::Fill(EditEvent::Set { after, .. }) if *after == want)
        })
    };
    for (name, value) in [("Opacity", "80"), ("Fill", "65")] {
        for beside in [false, true] {
            let (mut fixture, seen) = editable_rows();
            let text = run(&fixture, value).expect("the value shows");
            let field = fixture.by_label(name).expect("the field").rect;
            // On the value's last digit, where a fraction's digits would sit, or between the digits and the slider button.
            let x = if beside { (text.right() + field.right() - 24.0) / 2.0 } else { text.right() - 1.0 };
            let at = egui::pos2(x, text.center().y);
            fixture.click_at(at).click_at(at).settle();
            fixture.type_text("30").key(Key::Enter, Modifiers::NONE).settle();
            assert!(set(&seen, 30.0), "a double-click (beside the digits: {beside}) selected all of {name}, so 30 replaced it: {:?}", seen.borrow());
        }
        let (mut fixture, seen) = editable_rows();
        let at = run(&fixture, value).expect("the value shows").center();
        fixture.click_at(at).key(Key::A, Modifiers::COMMAND).type_text("42.6").key(Key::Enter, Modifiers::NONE).settle();
        assert!(set(&seen, 43.0), "a fraction typed in {name} commits as the nearest whole percent: {:?}", seen.borrow());
    }
}

/// photocraft#19889 with photocraft#19893: Tab from Opacity while a button held since a press in Opacity's text sits over
/// Fill still selects Fill's whole value, so the next digit replaces it; only a click that brings the focus keeps a caret.
#[trial]
fn tab_with_a_held_button_over_fill_still_selects_its_value() {
    use craft_ui::testing::pointer::{moved, press, release};
    let (mut fixture, seen) = editable_rows();
    let opacity = run(&fixture, "80").expect("the Opacity value shows").center();
    let fill = run(&fixture, "65").expect("the Fill value shows").center();
    fixture.click_at(opacity).key(Key::A, Modifiers::COMMAND).type_text("50");
    fixture.frame(vec![moved(opacity)]).frame(vec![press(opacity)]).frame(vec![moved(fill)]);
    fixture.key(Key::Tab, Modifiers::NONE);
    fixture.frame(vec![release(fill)]).settle();
    assert_eq!(focus_and_selection(&fixture), (Some("Fill".to_owned()), true), "Fill arrives with its value selected");
    fixture.type_text("4").key(Key::Enter, Modifiers::NONE).settle();
    assert!(
        seen.borrow().iter().any(|edit| matches!(edit, LayerPropertyEdit::Fill(EditEvent::Set { after, .. }) if *after == 4.0)),
        "the digit replaced Fill's value: {:?}",
        seen.borrow()
    );
}

/// The lock row's edits after one click on Lock all, with the document taking locks or not.
fn lock_all_click(width: f32, locks_enabled: bool) -> (Vec<LayerPropertyEdit>, bool) {
    let modes = FakeLayers::sample().blend_modes(false, "normal");
    let mut properties = LayerProperties::new("normal");
    properties.locks_enabled = locks_enabled;
    let events = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let seen = std::rc::Rc::clone(&events);
    let mut fixture = Fixture::new(move |ui| {
        ui.set_width(width);
        seen.borrow_mut().extend(BlendRows::new(Some(&properties), &modes).show(ui).events);
    });
    fixture.settle();
    let lock_all = fixture.by_label("Lock all").expect("the Lock all button");
    let fill = fixture.by_label("Fill").expect("the Fill field");
    assert!(lock_all.rect.is_positive(), "{width} pt dock has an empty Lock all hit target: {:?}", lock_all.rect);
    assert!(!lock_all.rect.intersects(fill.rect), "{width} pt dock overlaps Lock all {:?} and Fill {:?}", lock_all.rect, fill.rect);
    let described = fixture.tree().description_of(lock_all.node).is_some_and(|text| text.contains("not available in this color mode"));
    let disabled = fixture.tree().is_disabled_key(lock_all.node) && described;
    fixture.click(&lock_all).settle();
    let edits = events.borrow().clone();
    (edits, disabled)
}

#[trial]
fn locks_grey_out_and_send_nothing_where_the_document_takes_none() {
    for width in [320.0, 190.0] {
        let (edits, disabled) = lock_all_click(width, true);
        assert!(
            !disabled && matches!(edits.as_slice(), [LayerPropertyEdit::Lock { kind: LockKind::All, on: true, .. }]),
            "{width} pt dock: clicking enabled Lock all sends exactly one Lock all request: {edits:?}"
        );
        let (edits, disabled) = lock_all_click(width, false);
        assert!(disabled, "{width} pt dock reports Lock all disabled and describes why");
        assert!(edits.is_empty(), "{width} pt dock sends nothing on a disabled lock: {edits:?}");
    }
}

/// A group, or a layer with a lock on, keeps the panel's Tab order: Tab in Opacity does not jump to Fill
/// (photocraft#19889).
#[trial]
fn tab_in_opacity_keeps_the_panels_order_for_a_group_or_a_locked_layer() {
    for locked in [false, true] {
        let modes = FakeLayers::sample().blend_modes(locked, "normal");
        let mut properties = LayerProperties::new("normal");
        properties.editable = true;
        properties.group = !locked;
        properties.locks.position = locked;
        let mut fixture = Fixture::new(move |ui| {
            ui.set_width(320.0);
            let _ = BlendRows::new(Some(&properties), &modes).show(ui);
        });
        fixture.settle();
        let opacity = fixture.by_label("Opacity").expect("the Opacity field shows");
        fixture.click(&opacity).settle();
        fixture.key(Key::Tab, Modifiers::NONE).settle();
        let fill = fixture.by_label("Fill").expect("the Fill field shows").node;
        assert!(fixture.tree().focused_key() != fill, "Tab in Opacity keeps the panel's order (locked: {locked})");
    }
}

/// photocraft#32061: a type layer takes no pixel locks, so those buttons are greyed and a click asks for nothing; the
/// other locks stay live.
#[trial]
fn only_the_locks_that_do_not_apply_to_the_layer_are_greyed() {
    let modes = FakeLayers::sample().blend_modes(false, "normal");
    let mut properties = LayerProperties::new("normal");
    properties.locks_not_applicable.transparency = true;
    properties.locks_not_applicable.pixels = true;
    let seen = Rc::new(RefCell::new(Vec::new()));
    let edits = Rc::clone(&seen);
    let mut fixture = Fixture::new(move |ui| {
        ui.set_width(320.0);
        edits.borrow_mut().extend(BlendRows::new(Some(&properties), &modes).show(ui).events);
    });
    fixture.settle();
    for (name, live) in [("Lock transparent pixels", false), ("Lock image pixels", false), ("Lock position", true), ("Lock all", true)] {
        let button = fixture.by_label(name).expect("the lock button");
        assert_eq!(fixture.tree().is_disabled_key(button.node), !live, "{name}");
        seen.borrow_mut().clear();
        fixture.click(&button).settle();
        assert_eq!(!seen.borrow().is_empty(), live, "a click on {name}: {:?}", seen.borrow());
    }
}

/// photocraft#19862: a letter typed into Opacity or Fill never reaches the text, as in the reference application; the
/// digits around it still type, and typed arithmetic still reads.
#[trial]
fn a_typed_letter_never_reaches_opacity_or_fill() {
    let set = |seen: &RefCell<Vec<LayerPropertyEdit>>, want: f64| {
        seen.borrow().iter().any(|edit| {
            matches!(edit, LayerPropertyEdit::Opacity(EditEvent::Set { after, .. }) | LayerPropertyEdit::Fill(EditEvent::Set { after, .. }) if *after == want)
        })
    };
    for value in ["80", "65"] {
        let (mut fixture, seen) = editable_rows();
        let at = run(&fixture, value).expect("the value shows").center();
        fixture.click_at(at).key(Key::A, Modifiers::COMMAND).type_text("q").settle();
        assert!(fixture.texts().iter().all(|run| !run.text.contains('q')), "no q in the field over {value}");
        assert!(run(&fixture, value).is_some(), "the selected {value} stays when the letter is refused");
        fixture.key(Key::A, Modifiers::COMMAND).type_text("4q2").key(Key::Enter, Modifiers::NONE).settle();
        assert!(set(&seen, 42.0), "4q2 in {value} commits 42: {:?}", seen.borrow());

        let (mut fixture, seen) = editable_rows();
        let at = run(&fixture, value).expect("the value shows").center();
        fixture.click_at(at).key(Key::A, Modifiers::COMMAND).type_text("100/4").key(Key::Enter, Modifiers::NONE).settle();
        assert!(set(&seen, 25.0), "typed arithmetic in {value} still reads: {:?}", seen.borrow());
    }
}

#[trial]
fn a_layer_with_lock_all_names_the_lock_and_its_greyed_percentages_take_no_focus() {
    let modes = FakeLayers::sample().blend_modes(false, "normal");
    let mut properties = LayerProperties::new("normal");
    properties.opacity = 80.0;
    properties.fill = 65.0;
    properties.editable = false;
    properties.locks.all = true;
    let mut fixture = Fixture::new(move |ui| {
        ui.set_width(320.0);
        let _ = BlendRows::new(Some(&properties), &modes).show(ui);
    });
    fixture.settle();
    for value in ["80", "65"] {
        let at = run(&fixture, value).expect("the numeric value is visible").center();
        fixture.frame(vec![moved(at)]);
        fixture.advance(DELAY);
        fixture.settle();
        assert!(run(&fixture, "Lock all is on").is_some(), "the tooltip of {value} names the lock");
        assert!(run(&fixture, "The Background").is_none(), "the layer is not the Background");
        fixture.click_at(at).settle();
        assert!(fixture.focused().is_none(), "a click on the greyed {value} takes no focus");
    }
}

#[trial]
fn a_background_with_lock_all_keeps_its_own_reason_beside_other_selected_layers() {
    let mut tree = FakeLayers::default();
    tree.add(None, LayerInfo::new("Plain", LayerKind::Pixel), false);
    let mut background = LayerInfo::new("Background", LayerKind::Pixel);
    background.background = true;
    background.locks.all = true;
    tree.add(None, background, false);
    let ids = tree.children(None);
    let (plain, background) = (ids[0], ids[1]);
    for layers in [vec![background], vec![plain, background]] {
        let mut tree = tree.clone();
        tree.selection = LayerSelection::new(layers.clone(), Some(background), LayerPart::Pixels);
        let tree = Tracked::new(tree);
        let mut fixture = Fixture::new(move |ui| {
            let _ = LayersPanel::new(&tree).show(ui);
        });
        fixture.room(vec2(420.0, 560.0)).settle();
        let at = fixture.by_label("Opacity").expect("the Opacity field").rect.center();
        fixture.frame(vec![moved(at)]);
        fixture.advance(DELAY);
        fixture.settle();
        assert!(run(&fixture, "The Background").is_some(), "{} selected: the tooltip names the Background", layers.len());
        assert!(run(&fixture, "Lock all is on").is_none(), "{} selected: Lock all is not the reason", layers.len());
    }
}
