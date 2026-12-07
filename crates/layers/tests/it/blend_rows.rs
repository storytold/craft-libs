//! `BlendRows`: a percent field keeps its side label while the field's tooltip shows.

use craft_layers::ui::mock::FakeLayers;
use craft_layers::ui::rows::BlendRows;
use craft_layers::ui::tree::{LayerProperties, LayerTree as _};
use craft_ui::contract::tooltip::DELAY;
use craft_ui::testing::pointer::moved;
use craft_ui::testing::{Fixture, trial};
use egui::Rect;

/// The rect of the run whose text starts with `start`, if the last frame painted one.
fn run(fixture: &Fixture, start: &str) -> Option<Rect> {
    fixture.texts().iter().find(|run| run.text.starts_with(start)).map(|run| run.rect)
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
        let field = fixture.by_label(caption).expect("the percent field");
        fixture.click(&field).key(Key::A, Modifiers::COMMAND).type_text(&fractional).settle();
        assert_eq!(amount(), 33.6, "the default mode keeps fractional live typing");
        fixture.key(Key::Enter, Modifiers::NONE).settle();
        assert_eq!(amount(), 33.6);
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

/// The lock row's edits after one click on Lock all, with the document taking locks or not.
fn lock_all_click(locks_enabled: bool) -> (Vec<craft_layers::ui::rows::LayerPropertyEdit>, bool) {
    let modes = FakeLayers::sample().blend_modes(false, "normal");
    let mut properties = LayerProperties::new("normal");
    properties.locks_enabled = locks_enabled;
    let events = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let seen = std::rc::Rc::clone(&events);
    let mut fixture = Fixture::new(move |ui| {
        ui.set_width(320.0);
        seen.borrow_mut().extend(BlendRows::new(Some(&properties), &modes).show(ui).events);
    });
    fixture.settle();
    let lock_all = fixture.by_label("Lock all").expect("the Lock all button");
    let described = fixture.tree().description_of(lock_all.node).is_some_and(|text| text.contains("not available in this color mode"));
    let disabled = fixture.tree().is_disabled_key(lock_all.node) && described;
    fixture.click(&lock_all).settle();
    let edits = events.borrow().clone();
    (edits, disabled)
}

#[trial]
fn locks_grey_out_and_send_nothing_where_the_document_takes_none() {
    let (edits, disabled) = lock_all_click(true);
    assert!(!disabled && !edits.is_empty(), "with locks enabled a click on Lock all asks for it: {edits:?}");
    let (edits, disabled) = lock_all_click(false);
    assert!(disabled, "Lock all is reported disabled, its description saying why");
    assert!(edits.is_empty(), "a click on a disabled lock sends nothing: {edits:?}");
}
