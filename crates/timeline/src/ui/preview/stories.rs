//! Stories of the frame preview.

use super::{FrameFit, FramePreview, Letterbox, OutlineAround};
use craft_theme::variant::Tone;
use craft_ui::contract::Show as _;
use craft_ui::primitives::TextureCache;
use craft_ui::runtime::env::with_env;
use craft_ui::testing::pictures::{TEST_CARD_SIZE, test_card};
use craft_ui::testing::{Drive, StoryData, StoryOutput, stage_fitting, story};
use egui::{TextureId, Ui, Vec2, vec2};

/// The test card, uploaded once.
fn card(ui: &Ui) -> (TextureId, Vec2) {
    let [width, height] = TEST_CARD_SIZE;
    (TextureCache::texture(ui.ctx(), "timeline-preview-card", test_card), vec2(width as f32, height as f32))
}

/// The preview box's height over its width: a 16:9 monitor.
const BOX_ASPECT: f32 = 9.0 / 16.0;

/// `preview` over a 16:9 stage: the preview fills the height its panel gives it, and a story gives it a monitor's.
fn staged(ui: &mut Ui, preview: FramePreview<'_>) -> StoryOutput {
    let stage = stage_fitting(ui, |width| width * BOX_ASPECT);
    preview.show_at(ui, stage).into()
}

fn shown(ui: &mut Ui, fit: FrameFit, status: &str) -> StoryOutput {
    let frame = Some(card(ui));
    staged(ui, FramePreview::new("Program frame", frame).fit(fit).status(status.to_owned()))
}

#[story(FramePreview<'static>, covers = [Default], drive = Drive::Never)]
fn frame_preview_letterboxed(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    shown(ui, FrameFit::Letterbox, "Test card \u{b7} 00:00:01:00")
}

#[story(FramePreview<'static>, covers = [], drive = Drive::Never)]
fn frame_preview_cropped(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    shown(ui, FrameFit::Crop([0.1, 0.1, 0.1, 0.1]), "Test card \u{b7} cropped")
}

#[story(FramePreview<'static>, covers = [Empty], drive = Drive::Never)]
fn frame_preview_offline(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    staged(ui, FramePreview::new("Program frame", None).status("Offline"))
}

#[story(FramePreview<'static>, covers = [], drive = Drive::Never)]
fn frame_preview_outlined(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    let frame = Some(card(ui));
    staged(ui, FramePreview::new("Program frame", frame).outline(Tone::Warn))
}

/// [`OutlineAround::View`]: a view ganged to another, outlined round the whole view at a hairline, not round the
/// picture.
#[story(FramePreview<'static>, covers = [], drive = Drive::Never, title = "Outlined round the view")]
fn frame_preview_outlined_view(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    let frame = Some(card(ui));
    let preview = FramePreview::new("Reference frame", frame).fit(FrameFit::Letterbox).outline(Tone::Accent).outline_around(OutlineAround::View);
    let stage = stage_fitting(ui, |width| width * 3.0 / 4.0);
    preview.show_at(ui, stage).into()
}

/// The app-wide [`Letterbox::Surface`]: no bars beside the frame, which stands on the surface under the preview, its
/// outline whole inside the frame.
#[story(FramePreview<'static>, covers = [], drive = Drive::Never, title = "On the surface")]
fn frame_preview_on_surface(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    let frame = Some(card(ui));
    with_env(
        ui,
        |overrides| {
            overrides.values.set(Letterbox::Surface);
        },
        |ui| staged(ui, FramePreview::new("Program frame", frame).outline(Tone::Accent)),
    )
}

/// A host's frame provider, asked with the laid-out area, gives the frame.
#[story(FramePreview<'static>, covers = [], drive = Drive::Never)]
fn frame_preview_provided(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    let frame = card(ui);
    staged(ui, FramePreview::new("Program frame", None).frame_provider(move |_| Some(frame)).status("Test card \u{b7} provided"))
}
