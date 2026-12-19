//! Stories of the update dialogs.

use super::{UpdateCheckDialog, UpdatePromptDialog};
use crate::distribution::Distribution;
use crate::release::Release;
use crate::updater::Status;
use craft_ui::testing::{Drive, StoryData, StoryOutput, story};
use egui::Ui;

/// An app with a name and an id and no icon, so the head shows `AppIcon`'s placeholder with its initial.
static DEMO: crate::app::App = crate::app::App::new("demoapp", "DemoApp", "A demo app", "example/demoapp");

fn release() -> Release {
    Release { tag: "v2.0.0".into(), html_url: "https://example.org/releases/v2.0.0".into(), ..Release::default() }
}

#[story(UpdatePromptDialog, covers = [], drive = Drive::Never)]
fn prompt_download(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    let mut dialog = UpdatePromptDialog::new(release(), "1.0.0", false);
    dialog.set_app(&DEMO);
    dialog.present(ui).0.into()
}

#[story(UpdatePromptDialog, covers = [], drive = Drive::Never)]
fn prompt_self_update(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    let mut dialog = UpdatePromptDialog::new(release(), "1.0.0", true);
    dialog.set_app(&DEMO);
    dialog.present(ui).0.into()
}

#[story(UpdatePromptDialog, covers = [], drive = Drive::Never)]
fn prompt_installing(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    let mut dialog = UpdatePromptDialog::new(release(), "1.0.0", true);
    dialog.set_app(&DEMO);
    dialog.set_installing(true);
    dialog.present(ui).0.into()
}

#[story(UpdatePromptDialog, covers = [], drive = Drive::Never)]
fn prompt_save_and_update(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    let mut dialog = UpdatePromptDialog::new(release(), "1.0.0", true);
    dialog.set_app(&DEMO);
    dialog.set_offer_save(true);
    dialog.present(ui).0.into()
}

#[story(UpdatePromptDialog, covers = [], drive = Drive::Never)]
fn prompt_saving(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    let mut dialog = UpdatePromptDialog::new(release(), "1.0.0", true);
    dialog.set_app(&DEMO);
    dialog.set_offer_save(true);
    dialog.set_saving(true);
    dialog.present(ui).0.into()
}

#[story(UpdatePromptDialog, covers = [], drive = Drive::Never)]
fn prompt_failed(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    let mut dialog = UpdatePromptDialog::new(release(), "1.0.0", true);
    dialog.set_app(&DEMO);
    dialog.set_status(Some("Not enough disk space to install the update.".into()));
    dialog.present(ui).0.into()
}

#[story(UpdateCheckDialog, covers = [], drive = Drive::Never)]
fn check_checking(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    let mut dialog = UpdateCheckDialog::new("1.0.0");
    dialog.set_app(&DEMO);
    dialog.present(ui).0.into()
}

#[story(UpdateCheckDialog, covers = [], drive = Drive::Never)]
fn check_up_to_date(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    let mut dialog = UpdateCheckDialog::new("1.0.0");
    dialog.set_app(&DEMO);
    dialog.set_status(Status::UpToDate);
    dialog.present(ui).0.into()
}

#[story(UpdateCheckDialog, covers = [], drive = Drive::Never)]
fn check_available(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    let mut dialog = UpdateCheckDialog::new("1.0.0").with_self_updating(true);
    dialog.set_app(&DEMO);
    dialog.set_available(Some(release()));
    dialog.present(ui).0.into()
}

#[story(UpdateCheckDialog, covers = [], drive = Drive::Never)]
fn check_failed(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    let mut dialog = UpdateCheckDialog::new("1.0.0");
    dialog.set_app(&DEMO);
    dialog.set_status(Status::Failed("Could not reach api.github.com: connection timed out.".into()));
    dialog.present(ui).0.into()
}

/// An app with PdfCraft's red accent, as an updater passes it.
static BRANDED: crate::app::App = crate::app::App { accent: Some([0xb7, 0x02, 0x28]), ..crate::suite::PDFCRAFT };

#[story(UpdatePromptDialog, covers = [], drive = Drive::Never)]
fn prompt_branded(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    let mut dialog = UpdatePromptDialog::new(release(), "1.0.0", true);
    dialog.set_app(&BRANDED);
    dialog.present(ui).0.into()
}

fn nix() -> Distribution {
    Distribution::new("Nix", "Update your Nix sources and rebuild to get the new version.")
}

#[story(UpdatePromptDialog, covers = [], drive = Drive::Never)]
fn prompt_package_managed(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    let mut dialog = UpdatePromptDialog::new(release(), "1.0.0", false);
    dialog.set_distribution(Some(nix()));
    dialog.present(ui).0.into()
}

#[story(UpdateCheckDialog, covers = [], drive = Drive::Never)]
fn check_available_package_managed(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    let mut dialog = UpdateCheckDialog::new("1.0.0").with_self_updating(true);
    dialog.set_available(Some(release()));
    dialog.set_distribution(Some(nix()));
    dialog.present(ui).0.into()
}
