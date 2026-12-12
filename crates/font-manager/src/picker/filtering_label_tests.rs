//! PhotoCraft #17346: the toolbar names its active filters beneath the icon row, and Clear All removes the summary.
use craft_ui::runtime::env::{Label, WordTemplate};
use craft_ui::testing::{Fixture, Room, trial};

use super::{FamilySet, FontCase, FontClass, FontFilters, FontPickerWords, FontProperties, FontScript, Grade};

fn summary(filters: &FontFilters, words: &FontPickerWords) -> Option<String> {
    super::filtering_label(filters, &[], words).map(|label| label.as_str().to_owned())
}

#[trial]
fn active_classes_and_toggles_are_named_in_toolbar_order() {
    let words = FontPickerWords::default();
    let mut filters = FontFilters::default();
    assert_eq!(summary(&filters, &words), None);
    filters.class = Some(FontClass::Serif);
    assert_eq!(summary(&filters, &words).as_deref(), Some("Filtering Serif"));
    filters.class = None;
    filters.favorites = true;
    assert_eq!(summary(&filters, &words).as_deref(), Some("Filtering Favorites"));
    filters.favorites = false;
    filters.variable = true;
    assert_eq!(summary(&filters, &words).as_deref(), Some("Filtering Variable fonts"));
    filters.class = Some(FontClass::Script);
    assert_eq!(summary(&filters, &words).as_deref(), Some("Filtering Script, Variable fonts"));
    filters.favorites = true;
    filters.similar = Some("Inter".into());
    assert_eq!(summary(&filters, &words).as_deref(), Some("Filtering Script, Variable fonts, Favorites, Similar fonts"));
    filters.clear();
    assert_eq!(summary(&filters, &words), None);
}

#[trial]
fn the_summary_uses_translated_names_and_the_filtering_template() {
    let words = FontPickerWords {
        filtering: WordTemplate::new("Filtres actifs : {filters}"),
        serif: Label::from("Avec empattements"),
        filtering_variable: Label::from("Polices variables"),
        filtering_favorites: Label::from("Favoris"),
        ..FontPickerWords::default()
    };
    let filters = FontFilters { class: Some(FontClass::Serif), variable: true, favorites: true, ..FontFilters::default() };
    assert_eq!(summary(&filters, &words).as_deref(), Some("Filtres actifs : Avec empattements, Polices variables, Favoris"));
}

#[trial]
fn chosen_appearance_properties_are_named_after_the_other_filters() {
    let words = FontPickerWords::default();
    let properties =
        FontProperties { weight: Some(Grade::Low), height: Some(Grade::High), case: Some(FontCase::CapsOnly), ..FontProperties::default() };
    let filters = FontFilters { properties: properties.clone(), ..FontFilters::default() };
    assert_eq!(summary(&filters, &words).as_deref(), Some("Filtering Weight: Light, Height: High, Case: Caps Only"));
    let filters = FontFilters { favorites: true, properties, ..FontFilters::default() };
    let named = summary(&filters, &words);
    assert!(named.as_deref().is_some_and(|named| named.starts_with("Filtering Favorites, Weight: Light")), "{named:?}");
}

fn bar(mut filters: FontFilters, mut hidden: bool, host_sets: bool) -> Fixture {
    let words = FontPickerWords::default();
    let mut fixture = Fixture::new(move |ui| {
        let sets = [FamilySet::new("document", "Document", &[]), FamilySet::new("disabled", "Disabled", &[]).enabled(false)];
        super::filter_bar(ui, &mut filters, &mut hidden, "Inter", &[], &words);
        super::filter_summary(ui, &filters, if host_sets { &sets } else { &[] }, (&words, 24.0));
    });
    fixture.in_room(Room::Window).settle();
    fixture
}

fn shown(fixture: &Fixture, text: &str) -> bool {
    fixture.texts().iter().any(|painted| painted.text == text)
}

#[trial]
fn the_rendered_summary_is_below_the_icons_and_clear_all_removes_it() {
    let mut fixture = bar(FontFilters { class: Some(FontClass::Script), variable: true, ..FontFilters::default() }, false, false);
    let summary = fixture.texts().iter().find(|painted| painted.text == "Filtering Script, Variable fonts").map(|painted| painted.rect);
    let clear = fixture.by_label("Clear All");
    assert!(summary.is_some() && clear.is_some(), "the summary and Clear All button are visible");
    let (Some(summary), Some(clear)) = (summary, clear) else { return };
    assert!(summary.top() >= clear.rect.bottom(), "the summary follows the icon row");
    fixture.click(&clear).settle();
    assert!(!fixture.texts().iter().any(|painted| painted.text.starts_with("Filtering ")));
}

#[trial]
fn hiding_classes_keeps_the_active_class_in_the_summary() {
    let mut fixture = bar(FontFilters { class: Some(FontClass::Serif), ..FontFilters::default() }, false, false);
    let collapse = fixture.by_label("Collapse Class and Tag List");
    assert!(collapse.is_some(), "the class column toggle is visible");
    let Some(collapse) = collapse else { return };
    assert_eq!(fixture.tree().toggled_of(collapse.node), Some(craft_behavior::Mixed::Same(false)));
    fixture.click(&collapse).settle();
    assert!(shown(&fixture, "Filtering Serif"));
    let collapse = fixture.by_label("Collapse Class and Tag List");
    assert!(collapse.is_some(), "the collapsed toggle keeps its accessible name");
    let Some(collapse) = collapse else { return };
    assert_eq!(fixture.tree().toggled_of(collapse.node), Some(craft_behavior::Mixed::Same(true)));
}

#[trial]
fn optional_axes_name_only_effective_filters_without_requiring_their_controls() {
    let filters = FontFilters {
        class: Some(FontClass::Serif),
        script: Some(FontScript::Thai),
        sets: vec!["disabled".into(), "missing".into(), "document".into()],
        ..FontFilters::default()
    };
    let fixture = bar(filters, true, true);
    assert!(shown(&fixture, "Filtering Serif, Thai, Document"));
    assert!(fixture.by_label("Script").is_none(), "the host still offers no script control");
    assert!(fixture.by_label("Document").is_none(), "toolbar layout still offers no host-set toggle");
    let fixture = bar(FontFilters { sets: vec!["disabled".into(), "missing".into()], ..FontFilters::default() }, false, true);
    assert!(!fixture.texts().iter().any(|painted| painted.text.starts_with("Filtering ")), "disabled and unknown sets filter nothing");
}
