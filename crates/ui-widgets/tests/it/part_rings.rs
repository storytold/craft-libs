//! The focus ring of focusable parts: Tab to each part of a story and the paint step rings it, as it rings a button.
//! A collection rings its focused parts, and rings itself while no part is active, empty or not.

use craft_behavior::PartKey;
use craft_ui::testing::{Fixture, Registry, trial};
use egui::{Key, Modifiers, Rect, Shape};

/// The story named `name`, settled.
fn story(name: &str) -> Fixture {
    let registry = Registry::of(&[crate::register, craft_ui::testing::register]);
    let _ = registry.install_story_sets();
    let entry = registry.stories().iter().find(|entry| entry.story.name == name).unwrap_or_else(|| panic!("a story named {name}"));
    let mut fixture = Fixture::story(&entry.story);
    fixture.settle();
    fixture
}

/// Presses Tab until the stop `part` (`None` for a component's own stop) holds the focus, and returns its rect.
fn tab_to(fixture: &mut Fixture, part: Option<&'static str>) -> Option<Rect> {
    let wanted = part.map(PartKey::new);
    for _ in 0..24 {
        fixture.key(Key::Tab, Modifiers::NONE).settle();
        let Some((owner, focused)) = fixture.focused_stop() else { continue };
        if focused.map(|focused| focused.key) != wanted {
            continue;
        }
        return match focused {
            Some(focused) => fixture.part_rect(owner, focused),
            None => fixture.node_of(owner).map(|target| target.rect),
        };
    }
    None
}

/// Whether the latest frame paints a focus ring (a rectangle stroke at least two points wide) around `target`.
fn ringed(fixture: &mut Fixture, target: Rect) -> bool {
    fixture.frame_shapes().iter().any(|shape| match shape {
        Shape::Rect(rect) if rect.stroke.width >= 2.0 => rect.rect.expand(1.0).contains_rect(target),
        _ => false,
    })
}

/// Each focusable part, and each control that is its own stop, is ringed when Tab reaches it.
#[trial]
fn focused_parts_show_the_focus_ring() {
    const STOPS: &[(&str, Option<&str>)] = &[
        ("notice", Some("action")),
        ("toast_stack", Some("dismiss")),
        ("bar_items", Some("item")),
        ("list_row", None),
        ("list_row_trailing_items", Some("trailing")),
        ("list_row_status_cell", Some("status-action")),
        ("list_row_thumbnails_only", Some("link")),
        ("chip_field", Some("chip")),
        ("alt_text_field", Some("decorative")),
        ("tile", None),
        ("tile_actions", Some("action")),
        ("tile_grid_insert_gaps", Some("insert_gap")),
        ("thumbnail_slider", Some("out")),
        ("tab_strip_ribbon_end_items", Some("end")),
        ("table_one", Some("header")),
        ("table_editable_grid", Some("header_remove")),
    ];
    let mut unringed = Vec::new();
    for &(name, part) in STOPS {
        let mut fixture = story(name);
        let rect = tab_to(&mut fixture, part).unwrap_or_else(|| panic!("Tab reaches {part:?} in {name}"));
        if !ringed(&mut fixture, rect) {
            unringed.push(format!("{name} {part:?}"));
        }
    }
    assert!(unringed.is_empty(), "these focused stops show no ring: {unringed:?}");
}

/// A focused collection with no active part is ringed around itself, an empty one included.
#[trial]
fn a_focused_collection_rings_itself() {
    const COLLECTIONS: &[&str] = &[
        "list_empty",
        "table_empty",
        "table_one",
        "tab_strip_empty",
        "tile_grid_insert_gaps",
        "tile_grid_empty",
        "swatch_table",
        "swatch_table_empty",
        "undo_list_empty",
        "event_list_empty",
        "findings_empty",
    ];
    let mut unringed = Vec::new();
    for &name in COLLECTIONS {
        let mut fixture = story(name);
        let rect = tab_to(&mut fixture, None).unwrap_or_else(|| panic!("Tab reaches the collection in {name}"));
        if !ringed(&mut fixture, rect) {
            unringed.push(name);
        }
    }
    assert!(unringed.is_empty(), "these focused collections show no ring: {unringed:?}");
}

/// A focused collection whose arrows move its lead while it keeps the focus stays ringed around itself.
#[trial]
fn a_focused_collection_stays_ringed_with_a_lead() {
    let mut fixture = story("swatch_table");
    let rect = tab_to(&mut fixture, None).unwrap_or_else(|| panic!("Tab reaches the swatch table"));
    fixture.key(Key::ArrowRight, Modifiers::NONE).settle();
    let (_, part) = fixture.focused_stop().unwrap_or_else(|| panic!("the swatch table keeps the focus"));
    assert!(part.is_none(), "the arrows move the lead, not the focus stop");
    assert!(ringed(&mut fixture, rect), "the swatch table is ringed around itself with a lead");
}
