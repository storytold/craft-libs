//! `FontPreviewBanner`: the family the picker previews, named and set in its own face, on a well at the top of the
//! list.

use craft_behavior::Sense;
use craft_theme::{Rgba, Srgba, TypeRole};
use craft_ui::contract::{Access, Accessible as _, Common, Component, Cx, MeasureCx, PaintUi, Politeness, Props as _, Role};
use craft_ui::primitives::{TextRun, Wrap};
use craft_ui::runtime::env::Label;
use craft_ui::style::{ComponentStyle, Corners, Metrics, StyleColor, StyleCx, SurfaceKind};
use egui::{Pos2, Rect, Vec2};

use crate::panel::faces::{self, Sample};
use crate::panel::specimen::{self, FontSampleWords, SampleFace, Unready};

use super::SAMPLE_EM;

#[cfg(feature = "suite")]
pub(crate) mod stories;

/// The style of the banner: the well's padding, the name line and the sample band.
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct FontPreviewBannerStyle {
    /// The least size. The well fills its whole rect; `pad` is the room round the name and the sample.
    #[style(metrics)]
    pub metrics: Metrics,
    /// Around the name and the sample, inside the well: `space.pad.regular`.
    pub pad: f32,
    /// Between the name and the sample: `space.gap.tight`.
    pub gap: f32,
    /// The name's line: the caption role's line height.
    #[style(closed = "the name is set in the caption role, whose line height this is; a `TokenAdjust` changes both")]
    name_line: f32,
    /// The name's ink: `text.faint`.
    pub name: StyleColor,
    /// The height of the sample band, which the sample's size follows: the large thumbnail side (`size.thumb.lg`).
    pub band: f32,
    /// The sample's ink: `text.normal`; black on the white paper of `on_white`.
    pub ink: StyleColor,
    /// The note on the white paper of `on_white`: black, as the sample is there.
    pub paper_note: StyleColor,
}

/// Which face the banner previews, apart from the name it shows (two families can show the same name): the face's
/// catalog family, file and index, or the subset's key.
fn previewed(face: &SampleFace<'_>) -> String {
    match face {
        SampleFace::Face { face, .. } => format!("{}\n{:?}\n{}", face.family, face.path, face.index),
        SampleFace::Subset(subset) => subset.key.clone(),
        SampleFace::Font(_) | SampleFace::Missing => String::new(),
    }
}

/// The preview at the top of the font list: a well (`SurfaceKind::Sunken`) as wide as the list, the family's name in
/// the caption role and under it `text` in the family's face, each one line cut at the end. While the face loads the
/// band stays empty; a face that can't be drawn shows "Unavailable" there instead. The label names it for a
/// screen reader.
#[derive(craft_ui::contract::Component, craft_ui::contract::Props)]
#[component(content_painter)]
pub(crate) struct FontPreviewBanner<'a> {
    #[common]
    common: Common,
    name: &'a str,
    text: &'a str,
    face: SampleFace<'a>,
    /// The face whose unavailable preview the banner announced last ([`previewed`]), while it stays unavailable and
    /// the list open. The picker keeps it between passes and clears it while its list is closed. A pass that does not run
    /// the picker (a `MemoView` around it replays it) leaves it as it is.
    announced: &'a mut Option<String>,
    /// The sample in black on a white paper over its band, in every theme (`FontPickerSettings::samples_on_white`).
    #[prop]
    on_white: bool,
    /// The list the banner tops is open. A closed list (one fading out) announces nothing and forgets what it announced,
    /// so a list opened again announces an unavailable preview again.
    #[prop]
    open: bool,
    /// The face can't be drawn, as paint found it; `access` reads it without asking for the face again.
    unavailable: bool,
    /// Paint found an unavailable preview the list has not announced; `finish` announces it.
    announce: bool,
}

impl<'a> FontPreviewBanner<'a> {
    /// The banner of the family named `name`, setting `text` in `face`, named `label`. `announced` is kept for as long as
    /// the list stays open.
    pub(crate) fn new(label: impl Into<Label>, name: &'a str, text: &'a str, face: SampleFace<'a>, announced: &'a mut Option<String>) -> Self {
        let common = Common::new();
        FontPreviewBanner { common, name, text, face, announced, on_white: false, open: true, unavailable: false, announce: false }.label(label)
    }
}

impl Component for FontPreviewBanner<'_> {
    const ROLE: Role = Role::LABEL;
    const PARTS: bool = false;
    const INPUT: craft_ui::contract::Input = craft_ui::contract::Input::Display;
    const OVERLAYS: bool = false;
    type Style = FontPreviewBannerStyle;
    type Output = egui::Response;

    fn style(cx: &StyleCx<'_>, _: FontPreviewBannerStyleKey) -> FontPreviewBannerStyle {
        let tokens = cx.tokens;
        FontPreviewBannerStyle {
            metrics: Metrics::new(),
            pad: tokens.space.pad.regular,
            gap: tokens.space.gap.tight,
            name_line: tokens.typography.get(TypeRole::Caption).line_height,
            name: cx.color(tokens.color.text.faint),
            band: tokens.size.thumb.lg,
            ink: cx.color(tokens.color.text.normal),
            paper_note: cx.color(Rgba::from(Srgba::BLACK)),
        }
    }

    fn sense(&self) -> Sense {
        Sense::empty()
    }

    /// It asks for its padding alone across and fills the width the flow offers, so the menu around it keeps its width
    /// whichever family's name and sample it shows; as high as the padding, the name line, the gap and the sample band,
    /// which is at least a caption line high so the unavailable note fits it.
    fn measure(&mut self, cx: &MeasureCx<'_, Self>) -> Vec2 {
        let style = cx.style;
        Vec2::new(2.0 * style.pad, 2.0 * style.pad + style.name_line + style.gap + style.band.max(style.name_line))
    }

    fn fills(&self) -> Option<craft_behavior::Axis> {
        Some(craft_behavior::Axis::X)
    }

    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        let style = cx.style;
        ui.draw().surface(cx.rect, SurfaceKind::Sunken, Corners::All);
        let inner = cx.rect.shrink(style.pad);
        let name = Rect::from_min_size(inner.min, Vec2::new(inner.width(), style.name_line));
        ui.draw().text(name, &TextRun::new(self.name).role(TypeRole::Caption).wrap(Wrap::Elide).color(style.name));
        let band = Rect::from_min_max(Pos2::new(inner.left(), name.bottom() + style.gap), inner.max);
        let points = style.band * SAMPLE_EM;
        let ready = self.face.ready(cx, self.text);
        self.unavailable = matches!(ready, Err(Unready::Unavailable));
        {
            let painter = ui.content_painter(cx);
            let ink = faces::sample_ink(&painter, band, self.on_white, style.ink.egui());
            if let Ok((font, text)) = &ready {
                faces::paint_sample(&painter, band, Sample::new(text, font, points, ink));
            }
        }
        if self.unavailable {
            specimen::paint_unavailable(ui, &cx.env.words::<FontSampleWords>(), band, self.on_white.then_some(style.paper_note));
        }
        // Kept here and not in `finish`, which a measuring run reaches without knowing whether the face can be drawn.
        let shown = (self.unavailable && self.open).then(|| previewed(&self.face));
        self.announce = shown.is_some() && shown != *self.announced;
        *self.announced = shown;
    }

    /// A banner whose face can't be drawn keeps its name and is described as unavailable, as its band shows.
    fn access(&self, access: &mut Access, cx: &Cx<'_, Self>) {
        if self.unavailable {
            access.description(cx.env.words::<FontSampleWords>().unavailable.as_str());
        }
    }

    /// Announces that the family's preview is unavailable once for each face that can't be drawn while the list is
    /// open, and again after the list closed and opened: the banner changes while focus stays in the family field.
    fn finish(self, mut cx: Cx<'_, Self>) -> egui::Response {
        if self.announce {
            let text = cx.env.words::<FontSampleWords>().preview_unavailable.fill(&[("family", self.name)]);
            cx.announce(text, Politeness::Polite);
        }
        cx.response.clone()
    }
}
