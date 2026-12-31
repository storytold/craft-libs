//! Photo Filter's checkbox in the dialog (storytold/photocraft#25855): "Preserve luminosity", while the Properties
//! panel keeps "Preserve Luminosity".

use craft_imaging::ui::adjust::{AdjustContext, PhotoFilter, PhotoFilterEditor};
use craft_ui::contract::Bind;
use craft_ui::testing::{Fixture, trial};

fn editor(context: AdjustContext) -> Fixture {
    let mut value = PhotoFilter::default();
    let mut fixture = Fixture::new(move |ui| {
        PhotoFilterEditor::new("Photo Filter", Bind::bound(&mut value)).context(context).show(ui);
    });
    fixture.settle();
    fixture
}

#[trial]
fn the_dialog_checkbox_reads_in_sentence_case_and_the_panel_keeps_title_case() {
    let dialog = editor(AdjustContext::dialog(true));
    assert!(dialog.by_label("Preserve luminosity").is_some());
    assert!(dialog.by_label("Preserve Luminosity").is_none());
    let panel = editor(AdjustContext::properties(true));
    assert!(panel.by_label("Preserve Luminosity").is_some());
    assert!(panel.by_label("Preserve luminosity").is_none());
}
