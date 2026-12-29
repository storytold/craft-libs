//! What a panel takes of a plug-in's answer.
// Unwrapping on failure is fine in tests, unlike in shipped code.
#![allow(clippy::unwrap_used)]

use craft_ui::testing::trial;
use serde_json::{Value, json};

use crate::items::FoldKeys;
use crate::{ItemError, MAX_DEPTH, MAX_ITEMS, PanelEvent, PanelState, check, numeric_slider};

/// The state after each of `answers`, a list of items each.
fn answered(answers: &[Value]) -> PanelState {
    let mut state = PanelState::default();
    for items in answers {
        state.answer(json!({ "items": items })).unwrap();
    }
    state
}

fn values(answers: &[Value]) -> Value {
    Value::Object(answered(answers).values().clone())
}

/// Fields the answer gives no value have the value they show. A dropdown with none picked has none, and so does an `int`
/// whose bounds hold no whole number.
#[trial]
fn fields_without_a_value_have_the_value_they_show() {
    let items = json!([
        { "type": "bool", "id": "outline" },
        { "type": "string", "id": "title" },
        { "type": "number", "id": "size", "min": 4.5, "max": 72 },
        { "type": "int", "id": "count", "min": -9, "max": 9 },
        { "type": "int", "id": "none", "min": 1.2, "max": 1.8 },
        { "type": "int", "id": "beyond", "min": 1e20, "max": 2e20 },
        { "type": "choice", "id": "shape", "options": ["Square", "Circle"] },
        { "type": "string", "label": "No id" },
        { "type": "dial", "id": "unknown", "value": 3 },
    ]);
    assert_eq!(values(&[items]), json!({ "outline": false, "title": "", "size": 4.5, "count": 0 }));
}

/// A value of another type, or a choice that is not offered, counts as none: given or kept.
#[trial]
fn a_value_a_field_cannot_show_is_passed_over() {
    let first = json!([
        { "type": "string", "id": "a", "value": "kept" },
        { "type": "string", "id": "b", "value": "kept" },
        { "type": "choice", "id": "c", "options": ["One", "Two"], "value": "Two" },
    ]);
    let second = json!([
        { "type": "string", "id": "a", "value": 7 },
        { "type": "bool", "id": "b" },
        { "type": "choice", "id": "c", "options": ["One", "Three"], "value": "Four" },
    ]);
    assert_eq!(values(&[first, second]), json!({ "a": "kept", "b": false }));
}

/// A number the answer gives, or one kept from before, is brought within the field's bounds of now; an `int` is whole.
#[trial]
fn numbers_follow_the_bounds_of_the_answer() {
    let given = json!([
        { "type": "number", "id": "given", "max": 10, "value": 12.5 },
        { "type": "number", "id": "kept", "value": 6.75 },
        { "type": "int", "id": "whole", "min": 1.2, "max": 9.8, "value": 9.6 },
    ]);
    assert_eq!(values(std::slice::from_ref(&given)), json!({ "given": 10.0, "kept": 6.75, "whole": 9 }));
    let next = json!([{ "type": "int", "id": "kept", "max": 5 }, { "type": "number", "id": "whole" }]);
    assert_eq!(values(&[given, next]), json!({ "kept": 5, "whole": 9 }));

    // Past 2^53 a field would show a neighbor of the number.
    let past = json!({ "type": "int", "id": "past", "max": 1e17, "value": 9_007_199_254_740_993_i64 });
    assert_eq!(values(&[json!([past])]), json!({ "past": 9_007_199_254_740_992_i64 }));
    let past = json!({ "type": "number", "id": "past", "max": 9_007_199_254_740_992_i64, "value": 9_007_199_254_740_993_i64 });
    assert_eq!(values(&[json!([past])]), json!({ "past": 9_007_199_254_740_992.0 }));
    let exact = json!({ "type": "number", "id": "exact", "max": 1e17, "value": 9_007_199_254_740_994_i64 });
    assert_eq!(values(&[json!([exact])]), json!({ "exact": 9_007_199_254_740_994_i64 }));
}

/// The panel takes the first [`MAX_ITEMS`] items, counted through rows and folded groups, and no item below [`MAX_DEPTH`]
/// rows and groups.
#[trial]
fn items_past_the_limits_have_no_value() {
    let field = |id: &str| json!({ "type": "bool", "id": id });
    let folded = json!({ "type": "group", "label": "Folded", "open": false, "items": [field("folded")] });
    // The group and its field are two, the row is the third.
    let lines: Vec<Value> = (3..MAX_ITEMS).map(|_| json!({ "type": "text", "text": "Line" })).collect();
    let row = |lines: &[Value]| json!({ "type": "row", "items": lines });
    assert_eq!(values(&[json!([folded.clone(), row(&lines), field("past")])]), json!({ "folded": false }));
    assert_eq!(values(&[json!([folded, row(&lines[1..]), field("last")])]), json!({ "folded": false, "last": false }));

    let nested = |deep: usize| (0..deep).fold(field("deep"), |inner, _| json!({ "type": "row", "items": [inner] }));
    assert_eq!(values(&[json!([nested(MAX_DEPTH)])]), json!({ "deep": false }));
    assert_eq!(values(&[json!([nested(MAX_DEPTH + 1)])]), json!({}));
}

/// An answer with a slider that cannot be shown, also inside a group, leaves the panel as it was.
#[trial]
fn a_refused_answer_changes_nothing() {
    let mut state = answered(&[json!([{ "type": "string", "id": "a", "value": "x" }])]);
    state.fail("Before");
    let before = state.clone();
    let slider = json!({ "type": "number", "id": "s", "widget": "slider", "min": 3, "max": 3 });
    let panel = json!({ "items": [{ "type": "group", "label": "G", "open": false, "items": [slider] }] });
    assert_eq!(check(&panel), Err(ItemError::SliderRange));
    assert_eq!(state.answer(panel), Err(ItemError::SliderRange));
    assert_eq!(state, before);
    state.answer(json!({})).unwrap();
    assert_eq!((state.error(), state.values().len()), (None, 0), "an accepted answer clears the error");
}

/// Each rule of a slider, one item a rule.
#[trial]
fn a_slider_needs_a_range_it_can_show() {
    let slider = |changes: Value| {
        let mut item = json!({ "type": "number", "id": "s", "widget": "slider", "min": 0, "max": 10 });
        for (key, value) in changes.as_object().unwrap() {
            item[key] = value.clone();
        }
        numeric_slider(&item)
    };
    for (changes, error) in [
        (json!({ "type": "string" }), ItemError::SliderType),
        (json!({ "id": " " }), ItemError::SliderId),
        (json!({ "id": "é".repeat(33) }), ItemError::SliderId),
        (json!({ "id": "a\nb" }), ItemError::SliderId),
        (json!({ "label": 5 }), ItemError::SliderLabel),
        (json!({ "label": "a\nb" }), ItemError::SliderLabel),
        (json!({ "label": "   " }), ItemError::SliderLabel),
        (json!({ "label": "x".repeat(257) }), ItemError::SliderLabel),
        (json!({ "min": null }), ItemError::SliderBounds),
        (json!({ "type": "int", "max": 1e17 }), ItemError::SliderWholeBounds),
        (json!({ "type": "int", "min": 0.5, "max": 1.5 }), ItemError::SliderRange),
        (json!({ "min": -1.7e308, "max": 1.7e308 }), ItemError::SliderRange),
        (json!({ "step": 0 }), ItemError::SliderStep),
        (json!({ "step": "0.5" }), ItemError::SliderStep),
        (json!({ "step": 5e-324 }), ItemError::SliderStepTooSmall),
        (json!({ "min": 1, "max": 2, "step": 1e-20 }), ItemError::SliderStepTooSmall),
    ] {
        assert_eq!(slider(changes.clone()), Err(error), "{changes}");
    }
    assert!(slider(json!({ "label": "" })).unwrap().is_some(), "an empty label uses the id");
    let lowest = json!({ "type": "int", "min": -9_007_199_254_740_992_i64, "max": -9_007_199_254_740_988_i64 });
    assert!(slider(lowest).unwrap().is_some(), "a step of 1 moves off the lowest bound");
    let whole = slider(json!({ "type": "int", "min": 1.2, "max": 9.8, "step": 0.2 })).unwrap().unwrap();
    assert_eq!((whole.range, whole.step, whole.integer), (2.0..=9.0, Some(1.0), true));
    assert_eq!(slider(json!({ "widget": "field", "min": null })), Ok(None), "an item that asks for no slider is not checked");
}

/// A group that is named by its label does not take over the fold of one that has that name as its id.
#[trial]
fn a_fold_goes_with_its_group() {
    let by_id = json!({ "type": "group", "id": "more", "label": "One", "items": [] });
    let by_label = json!({ "type": "group", "label": "more", "items": [] });
    let mut state = answered(&[json!([by_id.clone(), by_label.clone()])]);
    let mut keys = FoldKeys::default();
    let (first, second) = (keys.next(&by_id).unwrap(), keys.next(&by_label).unwrap());
    state.groups = [(first, false), (second.clone(), true)].into();
    state.answer(json!({ "items": [by_label] })).unwrap();
    assert_eq!(state.groups, [(second, true)].into());
}

/// The wire form of the events.
#[trial]
fn events_are_written_as_plug_ins_read_them() {
    let change = PanelEvent::Change { target: "size".into(), value: json!(2.5) };
    assert_eq!(change.to_json(), json!({ "type": "change", "target": "size", "value": 2.5 }));
    assert_eq!(PanelEvent::Click { target: "go".into() }.to_json(), json!({ "type": "click", "target": "go" }));
}
