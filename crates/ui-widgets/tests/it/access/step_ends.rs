//! A step that cannot move a value is not offered: a value at the end of its range declares no step past it, and a
//! value that wraps declares both steps at either end.

use craft_ui::choice::Rating;
use craft_ui::contract::{Bind, Entry, Props as _, Role, Show as _};
use craft_ui::display::Lamp;
use craft_ui::meter::LevelMeter;
use craft_ui::pickers::Select;
use craft_ui::testing::access::Declared;
use craft_ui::testing::{Fixture, Story, StoryData, StoryOutput, trial};
use craft_ui::value_drag::AngleDial;
use egui::{Ui, vec2};

fn top_rating(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    Rating::new(data.bind("stars", 5u8), 5).label("Rating").show(ui).into()
}

fn dial_at_start(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    AngleDial::new(data.bind("angle", 0.0)).range(0.0..=360.0).label("Angle").show(ui).into()
}

/// Whether the one node of `role` declares Increment and Decrement.
fn steps(show: fn(&mut Ui, &mut StoryData) -> StoryOutput, role: Role) -> (bool, bool) {
    let mut fixture = Fixture::story(&Story::new("steps", show));
    fixture.settle();
    let node = fixture.by_role(role).first().expect("the node").node;
    let tree = fixture.tree();
    (tree.declares_key(node, Declared::Increment), tree.declares_key(node, Declared::Decrement))
}

/// A lamp and a level meter only show their number, so they offer no `SetValue` even when an app makes them editable.
#[trial]
fn a_display_offers_no_set_value_when_it_is_not_read_only() {
    let mut fixture = Fixture::new(|ui| {
        Lamp::new("Lamp", 0.5).read_only(false).show(ui);
        LevelMeter::new("Meter", vec2(120.0, 12.0)).read_only(false).show(ui);
    });
    fixture.settle();
    for name in ["Lamp", "Meter"] {
        let node = fixture.by_label(name).expect("the display's node").node;
        let tree = fixture.tree();
        assert!(tree.numeric_of(node).is_some(), "{name} reports a number");
        let data = &tree.update().nodes.iter().find(|(id, _)| id.0 == node.raw()).expect("the node").1;
        assert!(!data.is_read_only(), "{name} is editable here");
        assert!(!tree.declares_key(node, Declared::SetValue), "{name} offers no SetValue");
    }
}

/// A select offers its value actions while it has an entry to pick, and none of them without one.
#[trial]
fn a_select_with_no_entry_to_pick_offers_no_value_action() {
    for (entries, offers) in [(vec![], false), (vec![Entry::new(1u8, "One"), Entry::new(2u8, "Two")], true)] {
        let mut fixture = Fixture::new(move |ui| {
            let _ = Select::new("Style", Bind::given(7u8), &entries).show(ui);
        });
        fixture.settle();
        let node = fixture.by_label("Style").expect("the select's node").node;
        for action in [Declared::Increment, Declared::Decrement, Declared::SetValue] {
            assert_eq!(fixture.tree().declares_key(node, action), offers, "{action:?} with entries: {offers}");
        }
    }
}

#[trial]
fn a_value_at_its_range_end_offers_no_step_past_it_unless_it_wraps() {
    assert_eq!(steps(top_rating, Role::RADIO_GROUP), (false, true), "a full rating offers Decrement only");
    assert_eq!(steps(dial_at_start, Role::SLIDER), (true, true), "a one-turn dial at its start wraps, so it offers both");
}
