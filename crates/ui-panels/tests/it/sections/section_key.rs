//! A collapsible section's automation key names the one node a click opens and closes it by: its header's disclosure.

use craft_ui::contract::{Bind, Props as _, Show as _, ShowContainer as _};
use craft_ui::runtime::env::with_env;
use craft_ui::sections::{Section, SectionKeyOn};
use craft_ui::testing::{Fixture, trial};

/// Under `SectionKeyOn::Disclosure` (FilmCraft's) a collapsible section's key names its header's disclosure, which a
/// click toggles.
#[trial]
fn a_sections_key_names_the_disclosure_a_click_toggles() {
    let mut open = false;
    let mut fixture = Fixture::new(move |ui| {
        with_env(
            ui,
            |overrides| {
                overrides.values.set(SectionKeyOn::Disclosure);
            },
            |ui| {
                Section::new("Curves").open(Bind::bound(&mut open)).automation_key("lumetri.section.Curves").show(ui, |ui, _| {
                    ui.label("Body");
                });
            },
        );
    });
    fixture.settle();
    let keyed = fixture.tree().find_key("lumetri.section.Curves");
    let [node] = keyed.as_slice() else { panic!("the key names one node, not {}", keyed.len()) };
    let before = fixture.tree().expanded_of(*node);
    let target = fixture.target(*node).expect("the keyed node is on screen");
    fixture.click(&target).settle();
    let keyed = fixture.tree().find_key("lumetri.section.Curves");
    assert_eq!(keyed.len(), 1, "the key still names one node after the click");
    let after = fixture.tree().expanded_of(keyed[0]);
    assert!(before.is_some() && after != before, "a click on the keyed node toggles the section: {before:?} then {after:?}");
}

/// By default a collapsible section's key stays on the section's own node, which holds its open body.
#[trial]
fn a_sections_key_names_the_section_by_default() {
    let mut open = true;
    let mut fixture = Fixture::new(move |ui| {
        Section::new("Curves").open(Bind::bound(&mut open)).automation_key("lumetri.section.Curves").show(ui, |ui, _| {
            craft_ui::display::Text::new("Body").show(ui);
        });
    });
    fixture.settle();
    let keyed = fixture.tree().find_key("lumetri.section.Curves");
    let [node] = keyed.as_slice() else { panic!("the key names one node, not {}", keyed.len()) };
    let target = fixture.target(*node).expect("the keyed node is on screen");
    let body = fixture.by_label("Body").expect("the open body is on screen");
    assert!(target.rect.contains_rect(body.rect), "the keyed node is the section around its body: {:?} {:?}", target.rect, body.rect);
}

/// A component with no node of its own (a drop target around a panel) keeps its key on a plain group node, which holds
/// what it shows, so a script still finds it by its key.
#[trial]
fn a_keyed_component_with_no_node_reports_its_key_around_its_content() {
    let mut fixture = Fixture::new(|ui| {
        let _ = craft_ui::sections::DropAction::new(|_: &u8| true).automation_key("effectControls.dropTarget").show(ui, |ui, _| {
            craft_ui::display::Text::new("Inside").show(ui);
        });
    });
    fixture.settle();
    let keyed = fixture.tree().find_key("effectControls.dropTarget");
    let [node] = keyed.as_slice() else { panic!("the key names one node, not {}", keyed.len()) };
    let target = fixture.target(*node).expect("the keyed node is on screen");
    let inside = fixture.by_label("Inside").expect("the content is on screen");
    assert!(target.rect.contains_rect(inside.rect), "the keyed node holds the content it shows");
}

/// A section's detail stands after its title and is read with it, without the dot a title note has.
#[trial]
fn a_sections_detail_is_shown_and_read_after_its_title() {
    let mut open = true;
    let mut fixture = Fixture::new(move |ui| {
        Section::new("Source").detail("RAW").open(Bind::bound(&mut open)).show(ui, |ui, _| {
            craft_ui::display::Text::new("Body").show(ui);
        });
    });
    fixture.settle();
    assert!(fixture.texts().iter().any(|run| run.text == "RAW"), "{:?}", fixture.texts());
    let described = fixture.tree().keys().into_iter().any(|node| fixture.tree().description_of(node) == Some("RAW"));
    assert!(described, "the detail is read with the header");
}

/// A detail that is a word shows in the scope's language, as the title does.
#[trial]
fn a_sections_detail_word_is_shown_translated() {
    use craft_i18n::{Word, WordRows};
    use craft_ui::runtime::env::{Label, WordsOverride};
    const RAW: Word = Word::keyed("sectionTrial.raw", "Raw");
    let mut open = true;
    let mut fixture = Fixture::new(move |ui| {
        with_env(
            ui,
            |env| env.words = Some(WordsOverride::Overlay(WordRows::new().row(RAW, "Roh"))),
            |ui| {
                Section::new("Source").detail(Label::Word(RAW)).open(Bind::bound(&mut open)).show(ui, |ui, _| {
                    craft_ui::display::Text::new("Body").show(ui);
                });
            },
        );
    });
    fixture.settle();
    assert!(fixture.texts().iter().any(|run| run.text == "Roh"), "{:?}", fixture.texts());
}
