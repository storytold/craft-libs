//! A select whose value is written live (`Live::Recording`): its frame takes the recording edge and its node says so.

use craft_ui::contract::{Bind, Entry, Live, Props as _, Role, Show as _};
use craft_ui::pickers::Select;
use craft_ui::testing::{Fixture, trial};
use egui::{Color32, Shape};

/// The edge colours of the rectangles a select shown as `live` paints over its own rect, and the state its node
/// reports in words.
fn shown(live: Live) -> (Vec<Color32>, Option<String>) {
    let rect = std::rc::Rc::new(std::cell::Cell::new(egui::Rect::NOTHING));
    let seen = rect.clone();
    let mut fixture = Fixture::new(move |ui| {
        let entries = [Entry::new(0u8, "Read"), Entry::new(1u8, "Write")];
        seen.set(Select::new("Automation mode", Bind::given(1u8), &entries).live(live).show(ui).response.rect);
    });
    fixture.settle();
    let select = rect.get();
    let edges = fixture
        .frame_shapes()
        .into_iter()
        .filter_map(|shape| match shape {
            Shape::Rect(frame) if frame.rect.expand(1.0).contains_rect(select) && frame.stroke.width > 0.0 => Some(frame.stroke.color),
            _ => None,
        })
        .collect();
    let field = fixture.by_role(Role::COMBO_BOX).first().copied().expect("the select has a combo box node");
    let state = fixture.tree().state_description_of(field.node).map(str::to_owned);
    (edges, state)
}

/// Production's mixer drew the automation mode's box with a red edge while its lane recorded; without the flag the
/// port's box looked the same idle and recording, and a screen reader heard nothing either.
#[trial]
fn a_recording_select_draws_its_own_edge_and_says_so() {
    let (idle_edges, idle_state) = shown(Live::Idle);
    let (recording_edges, recording_state) = shown(Live::Recording);
    assert!(!recording_edges.is_empty(), "the recording select draws an edge");
    assert!(recording_edges.iter().all(|edge| !idle_edges.contains(edge)), "its edge differs from the idle one: {recording_edges:?} {idle_edges:?}");
    assert!(idle_state.is_none(), "an idle select reports no state in words: {idle_state:?}");
    assert!(recording_state.is_some_and(|state| !state.is_empty()), "a recording select reports its state");
}
