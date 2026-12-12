//! The bug report form with a simulated delivery outcome for the gallery.

use super::BugReportDialog;
use crate::dialog::stories::hosted_with;
use crate::testing::{Drive, StoryData, StoryOutput, story};
use egui::Ui;

#[story(BugReportDialog, covers = [], drive = Drive::Never)]
fn bug_report(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let offer_details = *data.value("offer system details", true);
    let sent = *data.value("simulate successful delivery", true);
    let ctx = ui.ctx().clone();
    hosted_with(
        ui,
        data,
        offer_details,
        || BugReportDialog::new().offer_system_details(offer_details),
        |host| {
            if let Some(dialog) = host.get_mut::<BugReportDialog>()
                && dialog.take_submission().is_some()
            {
                dialog.answer_submission(&ctx, sent);
            }
        },
    )
}
