//! Stories of `PdfExportDialog`.

use super::{HostedPdfExport, PdfArtboards, PdfExportDialog, PdfExportHost, PdfExportMode, PdfHostDifference, PdfSection, PresetDraft};
use crate::buttons::Button;
use crate::choice::Checkbox;
use crate::contract::{Bind, Props as _, Show as _, clicked};
use crate::dialog::stories::hosted_with;
use crate::runtime::env::Label;
use crate::testing::{Drive, StoryData, StoryOutput, story};
use craft_pdf::settings::{PdfSettings, builtin_preset};
use egui::Ui;

/// The artboards of the story's document.
const ARTBOARDS: usize = 5;

/// The built-in presets by the name `builtin_preset` takes.
const PRESETS: [(&str, &str); 4] =
    [("Default", "default"), ("Press", "Press Quality"), ("PdfX1a", "PDF/X-1a:2001"), ("Smallest", "Smallest File Size")];

#[story(PdfExportDialog<'static>, covers = [], drive = Drive::Never)]
fn pdf_export_dialog(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let preset = *data.choice("preset", "default", &PRESETS);
    let (((settings, applied), pdf_at), (open, open_at)) = data.pair_at(("pdf", (PdfSettings::default(), "default")), ("open", true));
    if *applied != preset {
        if let Some(found) = builtin_preset(preset, "Story") {
            *settings = found.settings;
        }
        *applied = preset;
    }
    PdfExportDialog::new("Story", pdf_at.bind(settings)).opened(open_at.bind(open)).artboard_count(ARTBOARDS).show(ui).into()
}

#[story(PdfExportDialog<'static>, covers = [], drive = Drive::Never)]
fn pdf_export_art_bounds(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let ((settings, open), at) = data.value_at("pdf-art-bounds", (PdfSettings::default(), true));
    PdfExportDialog::new("Story", at.bind(settings)).opened(at.bind(open)).artboards(PdfArtboards::ArtBounds).show(ui).into()
}

#[story(PdfExportDialog<'static>, covers = [], drive = Drive::Never)]
fn pdf_export_preset_editor(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let ((settings, open, draft), at) = data.value_at("pdf-editor", (PdfSettings::default(), true, PresetDraft::default()));
    PdfExportDialog::new("Story", at.bind(settings))
        .opened(at.bind(open))
        .mode(PdfExportMode::PresetEditor)
        .preset_draft(at.bind(draft))
        .show(ui)
        .into()
}

#[story(PdfExportDialog<'static>, covers = [], drive = Drive::Never)]
fn pdf_export_custom_flattener(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let ((settings, open), at) = data.value_at("pdf-custom", (PdfSettings::default(), true));
    PdfExportDialog::new("Story", at.bind(settings)).opened(at.bind(open)).artboard_count(ARTBOARDS).custom_flattener(true).show(ui).into()
}

/// An app with a setting of its own in General, which writes no thumbnails.
#[derive(Clone, Default, PartialEq)]
struct StoryApp {
    hyperlinks: bool,
}

impl PdfExportHost for StoryApp {
    fn before(&mut self, ui: &mut Ui, section: PdfSection, _: &mut PdfSettings) {
        if section != PdfSection::General {
            return;
        }
        let shown = Checkbox::new(Bind::given(self.hyperlinks)).label("Include hyperlinks").id_salt("app-hyperlinks").show(ui);
        if let Some(on) = shown.value().cloned() {
            self.hyperlinks = on;
        }
    }

    fn disabled(&self, path: &str, _: &PdfSettings) -> Option<Label> {
        (path == "thumbnails").then(|| "This app writes no thumbnails.".into())
    }

    fn differences(&self, _: Option<&str>) -> Vec<PdfHostDifference> {
        self.hyperlinks.then(|| PdfHostDifference::new(PdfSection::General, "Include hyperlinks", "On")).into_iter().collect()
    }
}

#[story(PdfExportDialog<'static>, covers = [], drive = Drive::Never)]
fn pdf_export_app_rows(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    let ((settings, open, app), at) = data.value_at("pdf-app-rows", (PdfSettings::default(), true, StoryApp::default()));
    PdfExportDialog::new("Story", at.bind(settings)).opened(at.bind(open)).host(app).artboard_count(ARTBOARDS).show(ui).into()
}

#[story(PdfExportDialog<'static>, covers = [], drive = Drive::Never)]
fn hosted_pdf_export(ui: &mut Ui, data: &mut StoryData) -> StoryOutput {
    // The dialog starts closed; the button opens the real one.
    if clicked(&Button::new("Save PDF…").show(ui)) {
        *data.value("open", false) = true;
    }
    hosted_with(ui, data, (), || HostedPdfExport::new("Story", PdfSettings::default()).artboard_count(ARTBOARDS), |_| {})
}
