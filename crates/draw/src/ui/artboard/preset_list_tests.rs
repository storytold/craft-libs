//! The Size preset list of the Artboard bar and the Properties section (storytold/photocraft#25790): a separator before
//! each preset that starts a group, the stored preset shown when two presets share a size, and the bar reporting which
//! preset was picked so the app can store its name.

use super::{ArtboardBackground, ArtboardBar, ArtboardBarTarget, ArtboardItem, ArtboardPreset, ArtboardProperties, current_preset, preset_entries};
use craft_behavior::kurbo::{Rect, Size};
use craft_ui::bars::{Bar, BarKind};
use craft_ui::contract::ShowContainer as _;
use craft_ui::testing::{Fixture, trial};
use std::cell::RefCell;
use std::rc::Rc;

const TALL: Size = Size::new(300.0, 500.0);

/// Two groups; the first preset of each starts a group, and the first two presets share a size.
fn presets() -> Vec<ArtboardPreset> {
    vec![
        ArtboardPreset::new("Alpha", TALL).separated(),
        ArtboardPreset::new("Beta", TALL),
        ArtboardPreset::new("Gamma", Size::new(100.0, 100.0)).separated(),
    ]
}

#[trial]
fn the_size_list_puts_a_separator_before_each_group_and_keeps_every_preset() {
    let entries = preset_entries("Custom".into(), &presets());
    let rows: Vec<String> = entries.iter().map(|e| if e.is_separator() { "---".to_string() } else { e.label().as_str().to_string() }).collect();
    assert_eq!(rows, ["Custom", "---", "Alpha", "Beta", "---", "Gamma"], "Custom, then a separator before each group");
    let picks: Vec<Option<usize>> = entries.iter().filter(|e| !e.is_separator()).filter_map(|e| e.value().copied()).collect();
    assert_eq!(picks, [None, Some(0), Some(1), Some(2)], "separators take no index: each preset still reports its own");

    let plain = [ArtboardPreset::new("Alpha", TALL), ArtboardPreset::new("Gamma", Size::new(100.0, 100.0))];
    assert!(preset_entries("Custom".into(), &plain).iter().all(|e| !e.is_separator()), "a list without groups draws no separator");
}

#[trial]
fn the_shown_preset_follows_the_stored_name_when_two_presets_share_a_size() {
    let presets = presets();
    assert_eq!(current_preset(&presets, TALL, Some("Beta")), Some(1), "the stored name picks the second preset of the size");
    assert_eq!(current_preset(&presets, TALL, None), Some(0), "with no stored name, the first preset of the size");
    assert_eq!(current_preset(&presets, TALL, Some("Gamma")), Some(0), "a stored name of another size is not shown");
    assert_eq!(current_preset(&presets, TALL, Some("Retired")), Some(0), "a stored name no longer listed falls back to the size");
    assert_eq!(current_preset(&presets, Size::new(7.0, 9.0), Some("Beta")), None, "a size no preset has is Custom");
}

struct Host {
    name: Option<&'static str>,
    picked: Vec<usize>,
}

/// The bar for the next board, of the two presets' shared size, with the stored preset `name`.
fn bar(name: Option<&'static str>) -> (Fixture, Rc<RefCell<Host>>) {
    let host = Rc::new(RefCell::new(Host { name, picked: Vec::new() }));
    let shown = Rc::clone(&host);
    let presets = presets();
    let mut fixture = Fixture::new(move |ui| {
        let mut held = shown.borrow_mut();
        let name = held.name;
        let mut members = None;
        Bar::new("Options", BarKind::Options).show(ui, |ui, _| {
            let target = ArtboardBarTarget::next(TALL, ArtboardBackground::White);
            members = Some(ArtboardBar::new(target, &presets).preset(name).show(ui));
        });
        if let Some(picked) = members.and_then(|members| members.preset) {
            held.picked.push(picked);
        }
    });
    fixture.room(egui::vec2(1600.0, 80.0)).settle();
    (fixture, host)
}

fn painted(fixture: &Fixture, text: &str) -> bool {
    fixture.texts().iter().any(|run| run.text == text)
}

#[trial]
fn the_bar_shows_the_stored_preset_and_reports_the_one_picked() {
    let (fixture, _) = bar(None);
    assert!(painted(&fixture, "Alpha") && !painted(&fixture, "Beta"), "with no stored name Size shows the first preset of the size");

    let (mut fixture, host) = bar(Some("Beta"));
    assert!(painted(&fixture, "Beta") && !painted(&fixture, "Alpha"), "Size shows the stored preset, not the first of its size");
    assert!(host.borrow().picked.is_empty(), "showing the bar picks nothing");

    let size = fixture.by_label("Size").expect("the Size select");
    fixture.click(&size).settle();
    let alpha = fixture.by_label("Alpha").expect("the open list's first preset");
    fixture.click(&alpha).settle();
    assert_eq!(host.borrow().picked, [0], "picking a preset reports its index once");
}

/// The Properties section of a board of the two presets' shared size, with the stored preset `name`.
fn section(name: Option<&'static str>) -> Fixture {
    let presets = presets();
    let board = ArtboardItem::new("Board", Rect::from_origin_size((0.0, 0.0), TALL));
    let mut fixture = Fixture::new(move |ui| {
        ArtboardProperties::new(&board, &presets).preset(name).show(ui);
    });
    fixture.settle();
    fixture
}

#[trial]
fn the_properties_section_shows_the_stored_preset() {
    let fixture = section(None);
    assert!(painted(&fixture, "Alpha") && !painted(&fixture, "Beta"), "with no stored name Size shows the first preset of the size");
    let fixture = section(Some("Beta"));
    assert!(painted(&fixture, "Beta") && !painted(&fixture, "Alpha"), "Size shows the stored preset, not the first of its size");
}
