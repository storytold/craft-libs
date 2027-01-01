//! `FontSample`: text in a font face at the user's sample size, on one line at the reading start of its rect.

use std::borrow::Cow;
use std::sync::Arc;

use craft_behavior::Sense;
use craft_theme::{Rgba, Srgba};
use craft_ui::contract::{Access, Common, Component, Cx, DisabledLook, MeasureCx, PaintUi, Props as _, Role};
use craft_ui::display::{PlaceholderBlock, PlaceholderSize};
use craft_ui::fonts::FontRef;
use craft_ui::list::ChosenOption;
use craft_ui::primitives::TextRun;
use craft_ui::runtime::env::Label;
use craft_ui::style::{ComponentStyle, DataColor, Metrics, StyleColor, StyleCx, TypeRole};
use egui::{Color32, Rect, Vec2};

use crate::Catalog;
use crate::FaceInfo;
use crate::panel::faces::{self, Owner, Sample, Shown};
use crate::panel::subsets::SubsetFont;

#[cfg(feature = "suite")]
pub(crate) mod stories;
#[cfg(feature = "suite")]
pub(crate) mod tests;

/// The band of a sample whose caller sets none, in ems of its size: a usual line height (Inter's line box is 1.21 em).
const LINE_EM: f32 = 1.2;

/// The share of its room the block takes that stands for a sample whose face loads.
const WAITING_SHARE: f32 = 0.7;

/// The ink of a sample.
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct FontSampleStyle {
    /// The padding around the sample and the least size.
    #[style(metrics)]
    pub metrics: Metrics,
    /// The sample in its own face (`text.normal`).
    pub ink: StyleColor,
    /// The sample and the note on the chosen row of a listbox (`FontSample::chosen`): the chosen row's ink
    /// (`ChosenOption`), `text.on_selected` by default.
    pub chosen_ink: StyleColor,
    /// The note on the white paper of `FontSample::on_white`: black, as the sample is there.
    pub paper_note: StyleColor,
    /// The note's line: the caption role's line height, the least height of the band.
    #[style(closed = "the note is set in the caption role, whose line height this is; a `TokenAdjust` changes both")]
    note_line: f32,
    /// The height of the block that stands for a sample whose face loads (`FontSample::shows_wait`).
    #[style(closed = "the block in it is a control high by its own style; a `TokenAdjust` changes both")]
    waiting: f32,
}

/// The face a sample is drawn in.
#[derive(Clone, Copy)]
pub(crate) enum SampleFace<'a> {
    /// A face of `catalog`, which the document-face registry loads when the sample is measured or painted: for a file
    /// larger than `faces::WHOLE_FILE_MAX`, a cut that holds the sample's characters.
    Face { catalog: &'a Arc<Catalog>, owner: Owner, face: &'a FaceInfo },
    /// A subset of a face from the preview service.
    Subset(&'a SubsetFont),
    /// A face the host gives, ready as it is (a host row of the picker).
    Font(&'a FontRef),
    /// No face is here to draw with: the sample keeps its band and shows nothing.
    Missing,
}

/// Why a sample has no font to draw with.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Unready {
    /// The face is loading, or there is no face ([`SampleFace::Missing`]).
    Waiting,
    /// The face can't be drawn here: its file is too large to draw whole where no cut of it is made, or it can't be
    /// read.
    Unavailable,
}

impl SampleFace<'_> {
    /// The font that draws the sample `text` once its face is ready, and the text it draws: `text`, or, while the cut
    /// of a large file for `text` loads, the text last drawn from the face's last ready cut (`faces::shown`). Otherwise
    /// why there is none ([`Unready`]). A sample is laid out and drawn only in this font, never in the interface face,
    /// which may lack the sample's characters.
    pub(crate) fn ready<'t>(&self, at: &impl craft_ui::primitives::FacesCx, text: &'t str) -> Result<(FontRef, Cow<'t, str>), Unready> {
        match self {
            SampleFace::Face { catalog, owner, face } => {
                let (shown, text) = faces::shown(at, catalog, *owner, face, text);
                ready(shown).map(|font| (font, text))
            }
            SampleFace::Subset(subset) => ready(faces::subset(at, subset)).map(|font| (font, Cow::Borrowed(text))),
            SampleFace::Font(font) => Ok(((*font).clone(), Cow::Borrowed(text))),
            SampleFace::Missing => Err(Unready::Waiting),
        }
    }
}

fn ready(shown: Shown) -> Result<FontRef, Unready> {
    match shown {
        Shown::Ready(font) => Ok(font),
        Shown::Unavailable => Err(Unready::Unavailable),
        _ => Err(Unready::Waiting),
    }
}

craft_ui::words! {
    /// The words of a font sample.
    pub(crate) struct FontSampleWords {
        unavailable: "fontSample.unavailable" = "Unavailable";
        preview_unavailable: template "fontSample.previewUnavailable" = "Preview of {family} unavailable";
    }
}

/// The note a sample whose face can't be drawn shows in its band `rect`: "Unavailable" in the caption role, on one line
/// cut with an ellipsis where `rect` is too narrow, in `paper` where the caller gives one (black on a white paper, the
/// chosen row's ink on a listbox's chosen row) and otherwise in the ink of the surface under it.
pub(crate) fn paint_unavailable(ui: &PaintUi<'_>, words: &FontSampleWords, rect: Rect, paper: Option<StyleColor>) {
    let note = TextRun::new(words.unavailable.clone()).role(TypeRole::Caption).elide();
    let note = match paper {
        Some(color) => note.color(color),
        None => note,
    };
    ui.draw().text(rect, &note);
}

/// The face a card or a style row draws its sample in, as the panel holds it.
#[derive(Clone)]
pub(crate) enum HeldFace {
    /// A face of `catalog`.
    Local { owner: Owner, face: Box<FaceInfo>, catalog: Arc<Catalog> },
    /// A subset of a face from the preview service.
    Subset(SubsetFont),
}

impl HeldFace {
    /// `face` of `owner`'s catalog `catalog`.
    pub(crate) fn local(owner: Owner, face: FaceInfo, catalog: &Arc<Catalog>) -> HeldFace {
        HeldFace::Local { owner, face: Box::new(face), catalog: Arc::clone(catalog) }
    }

    /// Whether the face is installed here.
    pub(crate) fn installed(&self) -> bool {
        matches!(self, HeldFace::Local { owner: Owner::Installed, .. })
    }

    /// The face of a sample: `face`, or none.
    pub(crate) fn sample(face: Option<&HeldFace>) -> SampleFace<'_> {
        match face {
            Some(HeldFace::Local { owner, face, catalog }) => SampleFace::Face { catalog, owner: *owner, face },
            Some(HeldFace::Subset(subset)) => SampleFace::Subset(subset),
            None => SampleFace::Missing,
        }
    }
}

/// A sample of `text` in `face`, `points` high. While the face loads the sample shows nothing, or a placeholder block
/// ([`FontSample::shows_wait`]), and keeps its band; a face
/// that can't be drawn ([`Unready::Unavailable`]) shows "Unavailable" in the band instead. While the cut of a
/// large file for a new `text` loads, it shows the text it drew before ([`SampleFace::ready`]). `points` is the user's
/// sample size (data, as `DocRun::size`), not a UI size. The label names the sample for a screen reader (the family and
/// the sample text).
///
/// The sample is as high as its band ([`FontSample::band`], else [`LINE_EM`] of `points`, and at least a caption line so
/// the note fits) whatever its face and whether it is ready, and sits
/// on the band's baseline, smaller than `points` only where its ink would leave the band (`faces::sample_line`): every
/// face's sample in a list of bands sits at one height, and none is clipped. Its width is the sample's layout cut with
/// an ellipsis where the room does not fit it (`faces::sample_text`, the layout `paint` draws), or the room's where it
/// fades out at the cut edge instead (`FontSample::fades`). Without a ready face
/// it reserves the most that layout can take, the room's width, so the face arriving never widens it.
#[derive(craft_ui::contract::Component, craft_ui::contract::Props)]
#[component(content_painter)]
pub(crate) struct FontSample<'a> {
    #[common]
    common: Common,
    text: Cow<'a, str>,
    face: SampleFace<'a>,
    points: f32,
    /// Black type on a white paper over the whole rect, in every theme (`FontPickerSettings::samples_on_white`).
    #[prop]
    on_white: bool,
    /// The sample sits on a selected row of a listbox (the picker's row the list shows selected): the sample and its note
    /// read in the chosen row's ink, as the row's own text does. Black on the white paper of `on_white` still wins.
    #[prop]
    chosen: bool,
    /// The height of the band the sample is set in, from the caller's sizes (a list row's thumbnail side), instead of
    /// [`LINE_EM`] of its size.
    #[prop(quantity = "band height the caller's layout gives, in points")]
    band: Option<f32>,
    /// The variation coordinates (axis tag, value) the face is drawn at, over its own: one registered variable face
    /// draws every named instance and every axis value.
    #[prop]
    coords: &'a [([u8; 4], f32)],
    /// A sample wider than its room runs on to the cut edge and fades out there, instead of ending in an ellipsis.
    #[prop]
    fades: bool,
    /// While the face loads, a placeholder block stands in the band.
    #[prop]
    shows_wait: bool,
    /// The face can't be drawn, as measure and paint found it; `access` reads it without asking for the face again.
    unavailable: bool,
}

impl<'a> FontSample<'a> {
    /// A sample of `text` in `face` at `points`, named `label`.
    pub(crate) fn new(label: impl Into<Label>, text: impl Into<Cow<'a, str>>, face: SampleFace<'a>, points: f32) -> Self {
        FontSample {
            common: Common::new(),
            text: text.into(),
            face,
            points,
            on_white: false,
            chosen: false,
            band: None,
            coords: &[],
            fades: false,
            shows_wait: false,
            unavailable: false,
        }
        .label(label)
    }
}

impl Component for FontSample<'_> {
    const DISABLED: DisabledLook = DisabledLook::Faded;
    const ROLE: Role = Role::LABEL;
    const PARTS: bool = false;
    const INPUT: craft_ui::contract::Input = craft_ui::contract::Input::Display;
    const OVERLAYS: bool = false;
    type Style = FontSampleStyle;
    type Output = egui::Response;

    fn style(cx: &StyleCx<'_>, _: FontSampleStyleKey) -> FontSampleStyle {
        FontSampleStyle {
            metrics: Metrics::new(),
            ink: cx.color(cx.tokens.color.text.normal),
            chosen_ink: cx.color(cx.env::<ChosenOption>().fill_and_ink(&cx.tokens.color).1),
            paper_note: cx.color(Rgba::from(Srgba::BLACK)),
            note_line: cx.tokens.typography.get(TypeRole::Caption).line_height,
            waiting: cx.control().height,
        }
    }

    fn sense(&self) -> Sense {
        Sense::empty()
    }

    fn measure(&mut self, cx: &MeasureCx<'_, Self>) -> Vec2 {
        // At least the note's line in every state, so a face that turns out unavailable does not change the height.
        let band = self.band.unwrap_or(self.points * LINE_EM).max(cx.style.note_line);
        let ready = self.face.ready(cx, &self.text);
        self.unavailable = matches!(ready, Err(Unready::Unavailable));
        let (font, text) = match ready {
            Ok(ready) => ready,
            Err(Unready::Waiting) => return Vec2::new(cx.room.unwrap_or(0.0), band),
            Err(Unready::Unavailable) => {
                let words = cx.env.words::<FontSampleWords>();
                let note = cx.layout(&TextRun::new(words.unavailable.clone()).role(TypeRole::Caption)).size();
                return Vec2::new(cx.room.unwrap_or(note.x), band);
            }
        };
        let ink = DataColor::new(Color32::PLACEHOLDER);
        let sample = Sample::new(&text, &font, self.points, ink).at(self.coords).fades(self.fades);
        let line = faces::sample_line(|doc| cx.layout_doc(doc), sample, band, cx.room);
        let width = line.layout.size().x;
        Vec2::new(cx.room.map_or(width, |room| width.min(room)), band)
    }

    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        let ready = self.face.ready(cx, &self.text);
        self.unavailable = matches!(ready, Err(Unready::Unavailable));
        {
            let painter = ui.content_painter(cx);
            let row_ink = if self.chosen { cx.style.chosen_ink } else { cx.style.ink };
            let ink = faces::sample_ink(&painter, cx.rect, self.on_white, row_ink.egui());
            if let Ok((font, text)) = &ready {
                faces::paint_sample(&painter, cx.content_rect, Sample::new(text, font, self.points, ink).at(self.coords).fades(self.fades));
            }
        }
        if self.shows_wait && matches!(ready, Err(Unready::Waiting)) {
            let block = PlaceholderBlock::new(PlaceholderSize::Control).width(WAITING_SHARE).edgeless();
            let height = cx.style.waiting.min(cx.content_rect.height());
            ui.child("waiting", Rect::from_center_size(cx.content_rect.center(), Vec2::new(cx.content_rect.width(), height)), block);
        }
        if self.unavailable {
            let paper = if self.on_white { Some(cx.style.paper_note) } else { self.chosen.then_some(cx.style.chosen_ink) };
            paint_unavailable(ui, &cx.env.words::<FontSampleWords>(), cx.content_rect, paper);
        }
    }

    /// A sample whose face can't be drawn keeps its name and is described as unavailable, as its band shows.
    fn access(&self, access: &mut Access, cx: &Cx<'_, Self>) {
        if self.unavailable {
            access.description(cx.env.words::<FontSampleWords>().unavailable.as_str());
        }
    }

    fn finish(self, cx: Cx<'_, Self>) -> egui::Response {
        cx.response.clone()
    }
}
