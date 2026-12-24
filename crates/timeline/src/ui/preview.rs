//! A decoded frame fitted in a panel, with a status line.

#[cfg(feature = "suite")]
pub(crate) mod stories;

use craft_behavior::{Axis, Metrics, Sense};
use craft_theme::Stateful;
use craft_theme::variant::Tone;
use craft_ui::contract::{Access, Common, Component, Cx, DisabledLook, Input, MeasureCx, Name, PaintUi, Props, Role, Styled as _};
use craft_ui::primitives::{PaintShape, StrokePlace, StrokeWidth, TextRun};
use craft_ui::runtime::env::Label;
use craft_ui::style::{ComponentStyle, DataColor, StyleColor, StyleCx, TextLook, TypeRole};
use egui::{Color32, CornerRadius, Rect, Response, TextureId, Vec2, pos2};

/// How a frame fills its box.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
#[non_exhaustive]
pub enum FrameFit {
    /// Scaled to fit, centred, the rest black (letterbox or pillarbox).
    #[default]
    Letterbox,
    /// The part a crop leaves (left, top, right, bottom fractions, each clamped to 0 to 0.99) stretched over the
    /// whole box, as PowerPoint shows a cropped video.
    Crop([f32; 4]),
}

/// The rect a frame of `size` pixels fills inside `area` and the part of the frame it shows, as texture
/// coordinates. A frame without a size has an empty rect at the centre of `area`. Non-finite crop values count as 0;
/// the visible part keeps at least 1 % of each axis.
pub fn frame_rect(area: Rect, size: Vec2, fit: FrameFit) -> (Rect, Rect) {
    match fit {
        FrameFit::Letterbox => {
            let valid = size.x.is_finite() && size.y.is_finite() && size.x > 0.0 && size.y > 0.0;
            let scale = if valid { (area.width() / size.x).min(area.height() / size.y) } else { 0.0 };
            (Rect::from_center_size(area.center(), size * scale), Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)))
        }
        FrameFit::Crop(crop) => (area, crop_uv(crop)),
    }
}

/// What shows beside a fitted frame in the room its aspect leaves, app-wide. An app sets it once at its root
/// (`RootEnv::values`); the previews read it from the env.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, craft_ui::runtime::env::EnvValue, craft_ui::contract::MemoProps)]
#[env(style)]
#[non_exhaustive]
pub enum Letterbox {
    /// Black bars, which belong to the picture, as a video player shows them.
    #[default]
    Black,
    /// No bars: the frame stands on the surface under the preview, as an editor's monitor panels show it (FilmCraft's).
    Surface,
}

pub(crate) fn fill_letterbox(ui: &mut PaintUi<'_>, rect: Rect) {
    // design: allow[raw-colour/const](the bars belong to the picture, as in a video player, so they are black in every theme)
    ui.draw().data_fill(&PaintShape::Rect(rect, CornerRadius::ZERO), DataColor::new(Color32::BLACK));
}

/// The part of the frame a crop leaves visible, as texture coordinates.
fn crop_uv(crop: [f32; 4]) -> Rect {
    let [left, top, right, bottom] = crop.map(|v| if v.is_finite() { v.clamp(0.0, 0.99) } else { 0.0 });
    Rect::from_min_max(pos2(left, top), pos2((1.0 - right).max(left + 0.01), (1.0 - bottom).max(top + 0.01)))
}

/// What a preview's [`outline`](FramePreview::outline) runs round.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, craft_ui::contract::MemoProps)]
#[non_exhaustive]
pub enum OutlineAround {
    /// The fitted frame, just inside it: the side of a trim that the keys move.
    #[default]
    Picture,
    /// The whole view, just inside its edge, at a hairline in the quiet focus line (`line.focus_weak`) whatever the
    /// tone: a view that follows another (a monitor ganged to the Program monitor), whatever the picture's aspect
    /// leaves round it.
    View,
}

/// The style of the preview: the status line's look.
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct PreviewStyle {
    /// The least size. The frame is fitted in the whole rect: padding only makes it larger, and it has no gap.
    #[style(metrics)]
    pub metrics: Metrics,
    /// The status line under the frame.
    #[style(text)]
    pub status: TextLook,
    /// The colour of the preview's outline, `None` for no outline: its tone, or `line.focus_weak` round the whole view.
    pub outline: Option<StyleColor>,
    /// Whether the outline runs round the fitted frame or round the whole view.
    pub around: OutlineAround,
    /// Whether black bars fill the room round the frame or the surface under the preview shows. A preview with no frame
    /// is the same in both.
    pub letterbox: Letterbox,
}

/// A preview panel: the frame fitted on black (or on the surface under the app's [`Letterbox::Surface`]) and, under it, a status line in the caption role ("Movie.mov \u{b7}
/// 00:01:02:03", "Offline", a decode error). Without a frame it shows the status alone, centred. Not interactive;
/// AccessKit: an image named by the status.
#[derive(craft_ui::contract::Component, Props)]
#[component(content_painter)]
pub struct FramePreview<'a> {
    #[common]
    common: Common,
    frame: Option<(TextureId, Vec2)>,
    /// Asks `provider` for the frame, with the size in points of the area the frame fits in as this pass lays it out,
    /// so the host decodes at the size shown; its answer takes the place of the `frame` given to `new`.
    #[prop(name = "frame_provider", boxed = "FnMut(Vec2) -> Option<(TextureId, Vec2)> + 'a")]
    provider: Option<FrameProvider<'a>>,
    /// How the frame fits its box; letterbox by default.
    #[prop]
    fit: FrameFit,
    /// The status line text; an empty text shows no line.
    #[prop(into)]
    status: Option<Label>,
    /// The size in pixels of a frame that has no picture (a gap in a trim): with no frame the preview fits a black box
    /// of this size, as it fits a frame, with the status centred in it.
    #[prop(quantity = "pixels")]
    blank: Option<Vec2>,
    /// Strokes the outline [`outline_around`](Self::outline_around) gives: round the picture in this tone's ink, round
    /// the view in the quiet focus line.
    #[style_key]
    #[prop]
    outline: Option<Tone>,
    /// What the outline runs round: the fitted frame by default.
    #[style_key]
    #[prop]
    outline_around: OutlineAround,
}

/// A host's frame for a picture laid out at a size in points: the texture and its size in pixels, `None` for none.
pub(crate) type FrameProvider<'a> = Box<dyn FnMut(Vec2) -> Option<(TextureId, Vec2)> + 'a>;

/// A monitor host's frame for its picture `index` laid out at a size in points, as a frame provider gives one.
pub(crate) type PictureProvider<'a> = Box<dyn FnMut(usize, Vec2) -> Option<(TextureId, Vec2)> + 'a>;

impl<'a> FramePreview<'a> {
    /// A preview named `label` of `frame` (texture and size in pixels); `None` shows the status alone.
    pub fn new(label: impl Into<Label>, frame: Option<(TextureId, Vec2)>) -> Self {
        FramePreview {
            common: Common::new(),
            frame,
            provider: None,
            fit: FrameFit::Letterbox,
            status: None,
            blank: None,
            outline: None,
            outline_around: OutlineAround::Picture,
        }
        .label(label)
    }

    fn status_text(&self) -> Option<&str> {
        self.status.as_ref().map(Label::as_str).filter(|text| !text.is_empty())
    }
}

/// The preview's outline round the fitted frame `picture` or round the whole view, inside it, so a frame that spans
/// its box keeps all four sides of its outline in view.
fn paint_outline(ui: &mut PaintUi<'_>, cx: &Cx<'_, FramePreview<'_>>, picture: Rect) {
    let Some(color) = cx.style.outline else { return };
    let (rect, width) = match cx.style.around {
        OutlineAround::Picture => (picture, StrokeWidth::Medium),
        OutlineAround::View => (cx.rect, StrokeWidth::Hairline),
    };
    ui.draw().stroke_placed(&PaintShape::Rect(rect, CornerRadius::ZERO), StrokePlace::Inside, width, color);
}

impl Component for FramePreview<'_> {
    const DISABLED: DisabledLook = DisabledLook::Faded;
    const ROLE: Role = Role::IMAGE;
    const INPUT: Input = Input::Display;
    const PARTS: bool = false;
    const STOPS: bool = false;
    const OVERLAYS: bool = false;
    type Style = PreviewStyle;
    type Output = Response;

    fn style(cx: &StyleCx<'_>, key: FramePreviewStyleKey) -> PreviewStyle {
        PreviewStyle {
            metrics: Metrics::new(),
            status: TextLook::new(TypeRole::Caption, Stateful::new(cx.color(cx.tokens.color.text.muted))),
            outline: key.outline.map(|tone| match key.outline_around {
                OutlineAround::Picture => cx.tone(tone),
                OutlineAround::View => cx.color(cx.tokens.color.line.focus_weak),
            }),
            around: key.outline_around,
            letterbox: cx.env::<Letterbox>(),
        }
    }

    fn fills(&self) -> Option<Axis> {
        Some(Axis::Y)
    }

    fn sense(&self) -> Sense {
        Sense::empty()
    }

    fn measure(&mut self, cx: &MeasureCx<'_, Self>) -> Vec2 {
        Vec2::new(cx.room.unwrap_or(0.0), 0.0)
    }

    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        let rect = cx.rect;
        // Owned, so the provider below may borrow `self` mutably.
        let status = self.status_text().map(str::to_owned);
        let run = status.as_deref().map(|text| TextRun::new(text).role(cx.style.status.role).color(cx.resolve(&cx.style.status.color)).elide());
        let line = run.as_ref().map(|run| ui.draw().layout(run, rect.width()).size());
        let strip = line.map_or(0.0, |line| line.y);
        let area = Rect::from_min_max(rect.min, pos2(rect.max.x, (rect.max.y - strip).max(rect.min.y)));
        let frame = match self.provider.as_mut() {
            Some(provider) => provider(area.size()),
            None => self.frame,
        };
        match (frame, run, line) {
            (Some((texture, size)), run, line) => {
                if cx.style.letterbox == Letterbox::Black {
                    fill_letterbox(ui, area);
                }
                let (target, uv) = frame_rect(area, size, self.fit);
                ui.content_painter(cx).picture(texture, target, uv, 0.0);
                paint_outline(ui, cx, target);
                if let (Some(run), Some(line)) = (run, line) {
                    let at = Rect::from_min_size(pos2(rect.center().x - line.x / 2.0, rect.max.y - line.y), line);
                    ui.draw().text(at, &run);
                }
            }
            (None, run, line) => {
                // A blank frame is a black box at the frame's place; the status names it in its middle.
                let target = match self.blank {
                    Some(size) => {
                        let target = frame_rect(rect, size, self.fit).0.intersect(rect);
                        fill_letterbox(ui, target);
                        target
                    }
                    None => rect,
                };
                paint_outline(ui, cx, target);
                if let (Some(run), Some(line)) = (run, line) {
                    ui.draw().text(Rect::from_center_size(target.center(), line), &run);
                }
            }
        }
    }

    fn access(&self, access: &mut Access, _: &Cx<'_, Self>) {
        if let Some(text) = self.status_text() {
            access.name(Name::Text(text.to_owned()));
        }
    }

    fn finish(self, cx: Cx<'_, Self>) -> Response {
        cx.response.clone()
    }
}
