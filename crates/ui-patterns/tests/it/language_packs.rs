//! Language packs: index text shown without hidden characters, the consent to downloading, and the missing-pack bar
//! as VectorCraft and WordCraft use it (Install with the size when the list has the pack, Get Language Pack before
//! it, progress while it runs).

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use craft_ui::contract::Role;
use craft_ui::patterns::language_packs::{
    BarOffer, BarResponse, BarState, Consent, LanguagePackWords, MissingPackBar, consent, shown, shown_error, shown_lines,
};
use craft_ui::testing::{Fixture, trial};
use egui::vec2;

const MESSAGE: &str = "Konkani spelling and hyphenation need a Language pack.";

/// A fixture showing `bar()` each pass; what the bar reported is OR-ed into the returned cell.
fn bar_fixture(bar: impl Fn() -> MissingPackBar + 'static) -> (Fixture, Rc<RefCell<BarResponse>>) {
    let seen = Rc::new(RefCell::new(BarResponse::default()));
    let out = seen.clone();
    let mut fixture = Fixture::new(move |ui| {
        let r = bar().show(ui);
        let mut s = out.borrow_mut();
        s.clicked |= r.clicked;
        s.injected |= r.injected;
        s.dismissed |= r.dismissed;
    });
    fixture.room(vec2(700.0, 300.0));
    fixture.settle();
    (fixture, seen)
}

fn painted(fixture: &Fixture) -> Vec<String> {
    fixture.texts().iter().map(|run| run.text.clone()).collect()
}

fn names(fixture: &Fixture) -> Vec<String> {
    let tree = fixture.tree();
    tree.keys().into_iter().filter_map(|key| tree.name_of(key).map(str::to_string)).collect()
}

#[trial]
fn index_text_is_shown_without_hidden_characters() {
    // Bidi overrides, a zero-width space, a tag character and a line separator are dropped; letters stay.
    let name = "Kon\u{202E}kani\u{200B}\u{E0041}\u{2028}";
    assert_eq!(shown(name, 40), "Konkani");
    // Format characters outside the bidi set go too: a hieroglyph joiner, an Arabic number sign.
    assert_eq!(shown("Kon\u{13430}ka\u{0600}ni", 40), "Konkani");
    // No room shows nothing, not an ellipsis.
    assert!(shown("Konkani", 0).is_empty());
    // A cut name is shorter than its source, and says it was cut.
    let long = "a".repeat(100);
    let cut = shown(&long, 10);
    assert!(cut.chars().count() < long.chars().count() && cut.ends_with('…'), "{cut}");
    // A licence keeps its lines; a name doesn't.
    assert!(shown_lines("one\ntwo").contains('\n'));
    assert!(!shown("one\ntwo", 40).contains('\n'));
    // A server's answer is cut too.
    assert!(shown_error(&"e".repeat(5_000)).chars().count() < 5_000);
}

#[trial]
fn only_the_persons_own_click_turns_downloading_on() {
    let asked = Cell::new(0);
    let enable = || {
        asked.set(asked.get() + 1);
        Ok(())
    };
    // On already: nobody is asked.
    assert_eq!(consent(true, true, enable), Consent::On);
    assert_eq!(asked.get(), 0);
    // An injected click never turns it on, and says why.
    let refused = consent(false, true, enable);
    assert_eq!(asked.get(), 0, "the font store was never asked");
    assert!(!refused.is_on());
    assert!(refused.message(&LanguagePackWords::default()).is_some());
    // The person's own click turns it on.
    assert!(consent(false, false, enable).is_on());
    assert_eq!(asked.get(), 1);
    // A store that can't turn it on: the failure is told, without its hidden characters.
    let failed = consent(false, false, || Err("disk\u{202E} full".to_string()));
    let message = failed.message(&LanguagePackWords::default()).unwrap_or_default();
    assert!(!failed.is_on() && message.contains("disk full"), "{message}");
}

/// VectorCraft's and WordCraft's bar once the list has the pack: Install with its size, reported as the person's
/// click.
#[trial]
fn the_bar_installs_a_listed_pack_on_the_persons_click() {
    let (mut fixture, seen) = bar_fixture(|| MissingPackBar::new(MESSAGE, BarOffer::install(1_900_000)));
    let all = names(&fixture);
    assert!(all.iter().any(|n| n.contains(MESSAGE)), "the message is shown: {all:?}");
    let install = all.iter().find(|n| n.starts_with("Install (")).cloned().unwrap_or_default();
    assert!(install.len() > "Install ()".len(), "the action names the size: {all:?}");
    let target = fixture.by_label(&install).unwrap_or_else(|| panic!("the Install action: {all:?}"));
    fixture.click(&target);
    let seen = *seen.borrow();
    assert!(seen.clicked, "the click is reported");
    assert!(!seen.injected, "the fixture's click is the person's");
    assert!(!seen.dismissed);
}

/// Before the list is known the bar gets it; while the work runs it offers nothing and shows its progress.
#[trial]
fn the_bar_gets_the_list_then_shows_the_work_running() {
    let (fixture, _) = bar_fixture(|| MissingPackBar::new(MESSAGE, BarOffer::Get));
    assert!(fixture.by_label("Get Language Pack").is_some(), "{:?}", names(&fixture));

    let (fixture, _) = bar_fixture(|| MissingPackBar::new(MESSAGE, BarOffer::Get).state(BarState::Fetching));
    assert!(fixture.by_label("Get Language Pack").is_none(), "no action while the list is fetched");
    assert!(painted(&fixture).iter().any(|t| t.contains("Getting the list")), "{:?}", painted(&fixture));

    let installing = BarState::installing(29, 100);
    let (fixture, _) = bar_fixture(move || MissingPackBar::new(MESSAGE, BarOffer::install(100)).state(installing));
    let all = names(&fixture);
    assert!(!all.iter().any(|n| n.starts_with("Install (")), "no action while it installs: {all:?}");
    assert!(painted(&fixture).iter().any(|t| t.contains("Installing") && t.contains("29")), "the whole percent done: {:?}", painted(&fixture));
    // A screen reader names the progress bar by the work it shows.
    let bar = fixture.by_role(Role::PROGRESS_INDICATOR).into_iter().next().unwrap_or_else(|| panic!("the progress bar: {all:?}"));
    let name = fixture.tree().name_of(bar.node).unwrap_or_default().to_string();
    assert!(name.contains("Installing") && name.contains("29"), "the progress bar's name: {name:?}");
}

#[trial]
fn closing_the_bar_and_its_error_are_reported() {
    let (mut fixture, seen) =
        bar_fixture(|| MissingPackBar::new(MESSAGE, BarOffer::Get).error(Some("Couldn't get the list of languages: offline".into())));
    let all = names(&fixture);
    assert!(all.iter().any(|n| n.contains("offline")) || painted(&fixture).iter().any(|t| t.contains("offline")), "the error is shown");
    let close = ["Dismiss", "Close"].iter().find_map(|l| fixture.by_label(l)).unwrap_or_else(|| panic!("a close button: {all:?}"));
    fixture.click(&close);
    let seen = *seen.borrow();
    assert!(seen.dismissed && !seen.clicked);
}
