use craft_ui::contract::{Bind, tooltip::DELAY};
use craft_ui::patterns::form_dialogs::{DocumentOptions, NewDocumentDialog};
use craft_ui::runtime::access::Role;
use craft_ui::testing::{Fixture, pointer, trial};
use egui::Vec2;

#[trial]
fn hovering_a_preset_repeats_its_title_and_displayed_size() {
    let mut options = DocumentOptions::default();
    let mut fixture = Fixture::new(move |ui| {
        let _ = NewDocumentDialog::new(Bind::bound(&mut options)).show(ui);
    });
    fixture.room(Vec2::new(1400., 1000.)).idle(30);
    let photo = fixture.by_label("Photo").unwrap();
    fixture.click(&photo).idle(10);
    let card = fixture.by_role(Role::LIST_ITEM).into_iter().next().expect("a built-in preset");
    let lines: Vec<_> = fixture.texts().iter().filter(|run| card.rect.contains(run.rect.center())).map(|run| run.text.clone()).collect();
    assert!(lines.len() >= 2, "{lines:?}");
    fixture.frame(vec![pointer::moved(card.center())]);
    fixture.advance(DELAY * 2.).settle();
    let hint = fixture.texts().iter().find(|run| run.text.contains('·')).expect("the preset tooltip");
    for line in &lines {
        assert!(hint.text.contains(line), "{line:?} missing from {:?}", hint.text);
    }
}
