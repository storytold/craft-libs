//! The Color Mixer's All tab in the RAW Develop panel: the hue, saturation and luminance of the eight colours in one
//! view, the rows of each property in a group named after it.
//!
//! Every frame lays out each open row of the panel, so a trial here takes a few seconds in the unoptimized build.

use std::cell::RefCell;
use std::rc::Rc;

use craft_behavior::Mixed;
use craft_imaging::raw::RawDevelopSettings;
use craft_imaging::ui::raw_develop::{RawDevelopPanel, RawDevelopWords};
use craft_ui::contract::Bind;
use craft_ui::runtime::access::Role;
use craft_ui::testing::{Fixture, Target, trial};
use egui::{Key, Modifiers, Vec2};

/// The panel over `settings`, which its rows write through to, with the Color Mixer section open. The room is as wide
/// as a docked panel and high enough for the rows of the All tab.
fn mixer(settings: &Rc<RefCell<RawDevelopSettings>>, words: &RawDevelopWords) -> Fixture {
    let settings = Rc::clone(settings);
    let mut fixture = Fixture::new(move |ui| {
        let mut held = settings.borrow_mut();
        RawDevelopPanel::new(Bind::bound(&mut *held)).show(ui);
    });
    fixture.room(Vec2::new(360.0, 2200.0)).settle();
    let header = named(&fixture, Role::BUTTON, words.section_color_mixer.as_str());
    fixture.click(&header).settle();
    fixture
}

/// The first node of `role` named `name`.
fn named(fixture: &Fixture, role: Role, name: &str) -> Target {
    let tree = fixture.tree();
    let found = fixture.by_role(role).into_iter().find(|target| tree.name_of(target.node) == Some(name));
    found.unwrap_or_else(|| panic!("no {name} {role:?}"))
}

/// The names of the groups around `target` in the access tree, innermost first.
fn groups(fixture: &Fixture, target: &Target) -> Vec<String> {
    let tree = fixture.tree();
    std::iter::successors(tree.parent_of_key(target.node), |node| tree.parent_of_key(*node))
        .filter(|node| tree.role_of(*node) == Some(Role::GROUP))
        .filter_map(|node| tree.name_of(node).map(str::to_owned))
        .collect()
}

/// The value of the slider named `band` inside the group named `group`, and the slider.
fn row(fixture: &Fixture, group: &str, band: &str) -> (Option<f64>, Target) {
    let tree = fixture.tree();
    let inside = |slider: &Target| tree.name_of(slider.node) == Some(band) && groups(fixture, slider).iter().any(|name| name == group);
    let slider = fixture.by_role(Role::SLIDER).into_iter().find(inside).unwrap_or_else(|| panic!("no {band} slider in the {group} group"));
    (tree.numeric_of(slider.node).and_then(|number| number.value), slider)
}

/// A colour's three rows on the All tab are three values: the row in a property's group shows and edits that property
/// of the colour, and the property's own tab shows the edit.
#[trial]
fn each_group_of_the_all_tab_shows_and_edits_its_own_property() {
    let words = RawDevelopWords::default();
    let (section, reds) = (words.section_color_mixer.as_str(), words.band_reds.as_str());
    let (hue, saturation, luminance) = (words.mixer_hue.as_str(), words.mixer_saturation.as_str(), words.mixer_luminance.as_str());
    // Reds starts with another value in each property, so a row that read the wrong property would show it.
    let mut start = RawDevelopSettings::default();
    (start.hsl_hue[0], start.hsl_sat[0], start.hsl_lum[0]) = (-30.0, 10.0, 50.0);
    let settings = Rc::new(RefCell::new(start.clone()));
    let mut fixture = mixer(&settings, &words);
    let all = named(&fixture, Role::RADIO_BUTTON, words.mixer_all.as_str());
    fixture.click(&all).settle();
    let shown = [hue, saturation, luminance].map(|group| row(&fixture, group, reds).0);
    assert_eq!(shown, [Some(-30.0), Some(10.0), Some(50.0)], "the Reds row of each group shows its own property");

    let (_, slider) = row(&fixture, saturation, reds);
    fixture.click_at(slider.center() + Vec2::new(40.0, 0.0)).settle();
    let edited = settings.borrow().clone();
    assert_ne!(edited.hsl_sat[0], start.hsl_sat[0], "a click on the track of the Saturation group's Reds row edits it");
    let mut expected = start;
    expected.hsl_sat[0] = edited.hsl_sat[0];
    assert_eq!(edited, expected, "the click edits the saturation of Reds and nothing else");

    let tab = named(&fixture, Role::RADIO_BUTTON, saturation);
    fixture.click(&tab).settle();
    assert_eq!(row(&fixture, section, reds).0, Some(f64::from(edited.hsl_sat[0])), "the Saturation tab shows the edit made on All");
}

/// The keyboard reaches the All tab on the strip and Tab then enters its first group. In the access tree every row
/// sits in a group named after its property, so the three rows of a colour, which share its name, differ by their
/// group.
#[trial]
fn the_keyboard_picks_the_all_tab_and_a_group_names_the_property_of_each_row() {
    let words = RawDevelopWords::default();
    let section = words.section_color_mixer.as_str();
    let properties = [&words.mixer_hue, &words.mixer_saturation, &words.mixer_luminance].map(|word| word.as_str());
    let bands = [
        &words.band_reds,
        &words.band_oranges,
        &words.band_yellows,
        &words.band_greens,
        &words.band_aquas,
        &words.band_blues,
        &words.band_purples,
        &words.band_magentas,
    ]
    .map(|word| word.as_str());
    let settings = Rc::new(RefCell::new(RawDevelopSettings::default()));
    let mut fixture = mixer(&settings, &words);

    // From the number field of the first row back to the strip, on to its last tab, and pick it.
    let field = named(&fixture, Role::SPIN_BUTTON, bands[0]);
    fixture.click(&field).settle();
    fixture.key(Key::Tab, Modifiers::SHIFT).settle();
    fixture.key(Key::End, Modifiers::NONE).settle();
    fixture.key(Key::Space, Modifiers::NONE).settle();
    let all = named(&fixture, Role::RADIO_BUTTON, words.mixer_all.as_str());
    assert_eq!(fixture.tree().focused_key(), all.node, "End on the strip moves the focus to All, its last tab");
    assert_eq!(fixture.tree().toggled_of(all.node), Some(Mixed::Same(true)), "Space picks the focused tab");

    let tree = fixture.tree();
    let rows: Vec<(String, String)> = fixture
        .by_role(Role::SLIDER)
        .iter()
        .map(|slider| (groups(&fixture, slider), tree.name_of(slider.node).unwrap_or_default().to_owned()))
        .filter(|(around, _)| around.iter().any(|name| name == section))
        .map(|(around, band)| (around.into_iter().find(|name| properties.contains(&name.as_str())).unwrap_or_default(), band))
        .collect();
    let expected: Vec<(String, String)> =
        properties.iter().flat_map(|property| bands.iter().map(|band| ((*property).to_owned(), (*band).to_owned()))).collect();
    assert_eq!(rows, expected, "the group of each property holds the eight colours, the groups and the colours in the order of the tabs");

    fixture.key(Key::Tab, Modifiers::NONE).settle();
    let focused = fixture.target(fixture.tree().focused_key()).expect("Tab moves the focus to a row");
    let around = groups(&fixture, &focused);
    assert_eq!(fixture.tree().name_of(focused.node), Some(bands[0]), "Tab from the strip goes to the first colour");
    assert!(around.iter().any(|name| name == properties[0]), "the row it goes to is in the first property's group: {around:?}");
}
