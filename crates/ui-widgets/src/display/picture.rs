//! `Picture`: an image from pixels the caller makes, a content painter or an SVG asset, at the icon side or a
//! thumbnail step.

use super::{EmptyFace, display_sense, empty_edge};
use crate::contract::{Access, Common, Component, Cx, DisabledLook, MeasureCx, PaintUi, Props as _, Role};
use crate::list::{ThumbAspect, ThumbSize};
use crate::primitives::{
    CachedTexture, ContentPainterCx, Priority, Revision, TextureStore, TextureStoreOptions, ThumbPaint, ThumbRequest, ThumbSource, Thumbnails,
    average_image, fit_rect, svg_tree, texture_side,
};
use crate::primitives::{HAlign, TextRun};
use crate::runtime::env::Label;
use crate::runtime::memory::{unique, with_session};
use crate::style::{ComponentStyle, StyleColor, StyleCx, TypeRole};
use craft_behavior::{Metrics, Proposal, Sense};
use egui::{ColorImage, Id, Rect, Response, Vec2};
use std::collections::HashMap;

#[cfg(feature = "suite")]
pub(crate) mod stories;

/// How large a picture is: its height, from a token, or the room its parent gives.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum PictureSize {
    /// The icon side of the control size.
    #[default]
    Icon,
    /// A thumbnail step (`size.thumb.*`); `ThumbSize::None` shows no picture.
    Thumb(ThumbSize),
    /// The sample of a thumbnail step in a panel's options dialog (`size.thumb.sample.*`); `ThumbSize::None` shows no
    /// picture.
    Sample(ThumbSize),
    /// The image at its own size in device pixels, one texel to a pixel (a bitmap drawn for the screen's density).
    /// A painter or a picture made off the frame has no own size and takes the icon side.
    DevicePixels,
    /// The full width of the room the parent gives, as high as the picture's `aspect` makes it: for a preview that
    /// fills a dialog's slot. In a column sized by its content it shows across the width the other content gives the
    /// column. With no room offered it takes the icon side as its height.
    Fill,
    /// The largest rect at the picture's aspect inside the room in both axes, at its reading start.
    /// A width-only proposal behaves as `Fill`; otherwise the proposal or parent's height bounds the picture.
    Fit,
    /// The whole room the parent gives, with the picture drawn as `Fit` draws it but in the room's middle: a slide
    /// preview that a window centres in its body. A room unbounded in either axis behaves as `Fit`.
    FitCentred,
    /// The full width of the room at `size.thumb.band` height whatever the aspect; with no finite room, as wide as
    /// high.
    Band,
}

/// The style of a picture.
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct PictureStyle {
    /// Padding and the least size. The gap has no effect.
    #[style(metrics)]
    pub metrics: Metrics,
    /// The picture's height. A picture that takes its size from its room or its pixels (`PictureSize::Fill`, `Fit`,
    /// `FitCentred`, `DevicePixels`) uses it only where the room has no bound, or not at all.
    pub height: f32,
    /// The thin edge of an empty face ([`Picture::empty_face`]), dashed for something not made yet.
    pub empty_edge: StyleColor,
}

/// A content painter that paints into the picture's rect.
type Paint<'a> = Box<dyn Fn(&ContentPainterCx, Rect) + 'a>;

/// Erases the rendered key while keeping its store and source paired by type.
type RenderPaint<'a> = Box<dyn Fn(&egui::Context, &ContentPainterCx, Rect, bool, Priority) + 'a>;

/// Where a picture's content comes from.
enum Source<'a> {
    /// Pixels the caller makes, stored as a texture under `key`.
    Image { key: u64, image: Box<dyn Fn() -> ColorImage + 'a> },
    /// Pixels the caller makes at the side the picture is drawn at, in device pixels, stored under `key` and that side.
    Sized { key: u64, image: Box<dyn Fn(usize) -> ColorImage + 'a> },
    /// A content painter that paints into the picture's rect.
    Painter(Paint<'a>),
    /// A picture rendered off the frame by a thumbnail source, shown pending until it arrives.
    Rendered { paint: RenderPaint<'a> },
    /// An SVG asset, rasterised at the picture's drawn size.
    Svg(&'static [u8]),
}

/// A picture of an image the caller makes (`new`), of what a content painter paints (`painter`) or of an SVG asset
/// (`svg`); all sit in a rect of the same token sizes. `image` runs when the store holds no texture of `key` at the
/// picture's revision that suits the size it is drawn at, so a picture that does not change decodes once. An image larger
/// than the device pixels it is drawn on is averaged down to them, and made again when it is drawn at another size;
/// `PictureSize::DevicePixels` keeps it whole. An SVG rasterises once per drawn pixel size, in its own colours. An image
/// fits inside the picture's rect at its own aspect, and one without pixels draws nothing; a painter gets the whole
/// rect. It is decoration unless labelled: only a labelled picture is in the AccessKit tree, as an
/// image, and its label shows as its tooltip.
#[derive(crate::contract::Component, crate::contract::Props)]
#[component(content_painter)]
pub struct Picture<'a> {
    #[common]
    common: Common,
    /// The version of the key's picture: a new revision makes `image` run again.
    #[prop]
    revision: Revision,
    source: Source<'a>,
    /// The width of the picture's rect as a multiple of its height. Unset, an SVG takes its view box's aspect and any
    /// other source a square.
    #[prop]
    aspect: Option<ThumbAspect>,
    /// The picture's height.
    #[style_key]
    #[prop]
    extent: PictureSize,
    /// Whether a rendered picture shows the transparency grid behind its transparent pixels (default on). Off for
    /// a picture that is a mask on the surface it sits on, such as an equation.
    #[prop]
    checker: bool,
    /// Paints `paint` over the picture's full rect after the picture, for every source, including an SVG that draws
    /// nothing; measure, sense and access are unchanged.
    #[prop(must_use, boxed = "Fn(&ContentPainterCx, Rect) + 'a")]
    over: Option<Paint<'a>>,
    /// Asks for a rendered picture's render at `priority` instead of `Priority::VISIBLE`, so it is made before the
    /// pictures asked for at less: a hover preview over the tiles of its list. Other sources ignore it.
    #[prop(must_use)]
    priority: Priority,
    /// Paints `text` muted, in the body type, centred in the picture's rect, over what the content paints, and gives it to a
    /// screen reader as the image's description: a picture with nothing of its own to show ("Audio only").
    #[prop(into)]
    placeholder: Option<Label>,
    /// The face shown in place of the picture. While it is set the source is neither asked for nor painted, so a render
    /// that failed shows no failure icon; what `over` paints and the `placeholder` text still show on it. A
    /// `PictureSize::DevicePixels` picture, whose size is its image's, has the icon side then.
    #[prop]
    empty_face: EmptyFace,
}

impl<'a> Picture<'a> {
    /// A picture of the image `image` makes, stored under `key`. An image larger than it is drawn is averaged down to the
    /// device pixels it covers, so fine lines stay visible; where the picture's size changes often, [`sized`](Self::sized)
    /// can make each size at less cost. `label` names it for a screen reader; an empty one leaves it decorative.
    pub fn new(label: impl Into<Label>, key: u64, image: impl Fn() -> ColorImage + 'a) -> Self {
        Picture::from_source(label, Source::Image { key, image: Box::new(image) })
    }

    /// A picture of the image `image` makes at the side the picture is drawn at: `image` gets the longer side of the
    /// picture's rect in device pixels, so a render costs what the screen shows and no more, and a picture drawn at
    /// another size makes its image again. Stored under `key` and that side; `label` names it for a screen reader, an
    /// empty one leaves it decorative.
    pub fn sized(label: impl Into<Label>, key: u64, image: impl Fn(usize) -> ColorImage + 'a) -> Self {
        Picture::from_source(label, Source::Sized { key, image: Box::new(image) })
    }

    /// A picture of what `paint` paints into the picture's rect, whose width is `aspect` times its height. `label`
    /// names it for a screen reader; an empty one leaves it decorative.
    pub fn painter(label: impl Into<Label>, aspect: ThumbAspect, paint: impl Fn(&ContentPainterCx, Rect) + 'a) -> Self {
        Picture::from_source(label, Source::Painter(Box::new(paint))).aspect(aspect)
    }

    /// A picture made off the frame by `source` for `key`: pending, with the framework's placeholder, until the
    /// source's picture arrives, then fitted as `new`'s texture is. `label` names it for a screen reader.
    /// The source's picture is asked through [`Thumbnails::state`] at the picture's rect and the screen's density,
    /// so a `ThumbRender::Later` render runs on the loader's lanes and no pass waits for it; its revision is the
    /// source's, not the `revision` prop.
    pub fn rendered<K: crate::primitives::TextureKey>(
        label: impl Into<Label>,
        key: K,
        thumbnails: &'a Thumbnails<K>,
        source: &'a dyn ThumbSource<K>,
    ) -> Self {
        Picture::from_source(
            label,
            Source::Rendered {
                paint: Box::new(move |ctx, painter, rect, checker, priority| {
                    let request = ThumbRequest::for_cell(rect.width().max(rect.height()), ctx.pixels_per_point());
                    let state = thumbnails.state(ctx, source, &key, &request, priority);
                    if priority < Priority::VISIBLE && state.shown().is_some() {
                        thumbnails.cache().keep_for_replay(ctx, &key);
                    }
                    thumbnails.paint(painter, rect, &state, &ThumbPaint::default().checker(checker));
                }),
            },
        )
    }

    /// A picture of the SVG asset `svg`, rasterised through `craft-svg` at the picture's drawn size; a malformed or
    /// oversized SVG draws nothing. `label` names it for a screen reader; an empty one leaves it decorative.
    pub fn svg(label: impl Into<Label>, svg: &'static [u8]) -> Self {
        Picture::from_source(label, Source::Svg(svg))
    }

    fn from_source(label: impl Into<Label>, source: Source<'a>) -> Self {
        Picture {
            common: Common::new(),
            revision: Revision::default(),
            source,
            aspect: None,
            extent: PictureSize::Icon,
            checker: true,
            over: None,
            priority: Priority::VISIBLE,
            placeholder: None,
            empty_face: EmptyFace::None,
        }
        .label(label)
    }

    /// Paints the picture's source into `rect`: a texture fitted at its own aspect, a painter or rendered picture
    /// over the whole rect. An SVG that is refused or too small draws nothing.
    fn paint_source(&self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>, rect: Rect) {
        match &self.source {
            Source::Image { key, image } => {
                let painter = ui.content_painter(cx);
                let density = cx.ctx.pixels_per_point() * painter.layer_step();
                let Some((texture, size)) = self.image_texture(cx, *key, &**image, rect.size() * density) else {
                    return;
                };
                // The image's own size gives the aspect: an averaged side is a whole number of texels.
                let target = fit_rect(rect, size);
                // The store packs, so the texture is the picture's part of a shared page.
                painter.picture(texture.id, target, texture.uv(), 0.0);
            }
            Source::Sized { key, image } => {
                let side = (rect.width().max(rect.height()) * cx.ctx.pixels_per_point()).round();
                if side.is_nan() || side < 1.0 {
                    return;
                }
                // The saturating cast keeps an absurd side finite; the image closure decides what it makes for it.
                let side = side as usize;
                let store = store(&cx.ctx);
                let key = (cx.resolved.id, PictureKey::Sized(*key, side));
                let Some(texture) = store.get_or_put_if(&cx.ctx, key, self.revision, || drawable(image(side))) else {
                    return;
                };
                let target = fit_rect(rect, texture.size_vec2());
                // The store packs, so the texture is the picture's part of a shared page.
                ui.content_painter(cx).picture(texture.id, target, texture.uv(), 0.0);
            }
            Source::Painter(paint) => paint(&ui.content_painter(cx), rect),
            Source::Rendered { paint } => {
                paint(&cx.ctx, &ui.content_painter(cx), rect, self.checker, self.priority);
            }
            Source::Svg(svg) => {
                let ppp = cx.ctx.pixels_per_point();
                let size = rect.size() * ppp;
                let (width, height) = (size.x.round(), size.y.round());
                if !(width >= 1.0 && height >= 1.0) {
                    return;
                }
                // A side past the cap is refused below; the saturating cast keeps that refusal for absurd sizes.
                let (width, height) = (width as u32, height as u32);
                let store = store(&cx.ctx);
                let key = (cx.resolved.id, PictureKey::Svg { at: svg.as_ptr() as usize, bytes: svg.len(), size: [width, height] });
                let texture = store.get_or_put_if(&cx.ctx, key, self.revision, || {
                    let image = svg_tree::rasterise(svg, width, height);
                    if image.is_none() {
                        log::error!("picture {:?}: the SVG is refused or does not draw at {width}x{height}", cx.resolved.id);
                    }
                    image
                });
                let Some(texture) = texture else {
                    return;
                };
                let target = fit_rect(rect, texture.size_vec2());
                // The store packs, so the texture is the picture's part of a shared page.
                ui.content_painter(cx).picture(texture.id, target, texture.uv(), 0.0);
            }
        }
    }

    /// The whole image of `key`, for a `DevicePixels` picture `id`; `None` for an image without pixels.
    fn whole_texture(&self, ctx: &egui::Context, id: Id, key: u64, image: &dyn Fn() -> ColorImage) -> Option<CachedTexture> {
        let make = || drawable(ImageSizes::noted(ctx, (id, key), self.revision, image()));
        store(ctx).get_or_put_if(ctx, (id, PictureKey::Whole(key)), self.revision, make)
    }

    /// The texture of the image `image` makes, drawn on `room` device pixels, and the size whose aspect it is drawn at.
    /// An image larger than `room` is averaged down to it and stored under `key` and its averaged size; any other is
    /// stored whole under `key`, so it is not made again when the picture is drawn at another size. A `DevicePixels`
    /// picture is always whole. `None` for an image without pixels.
    fn image_texture(&self, cx: &Cx<'_, Self>, key: u64, image: &dyn Fn() -> ColorImage, room: Vec2) -> Option<(CachedTexture, Vec2)> {
        let (ctx, id) = (&cx.ctx, cx.resolved.id);
        if self.extent == PictureSize::DevicePixels {
            return self.whole_texture(ctx, id, key, image).map(|texture| (texture, texture.size_vec2()));
        }
        // `max` also turns a NaN side into 1, and the cast saturates an absurd one.
        let most = texture_side(ctx) as f32;
        let room = [room.x, room.y].map(|side| side.round().max(1.0).min(most) as usize);
        let make = || ImageSizes::noted(ctx, (id, key), self.revision, image());
        let mut made = None;
        let size = ImageSizes::of(ctx, (id, key), self.revision).unwrap_or_else(|| made.insert(make()).size);
        let reduced = reduced_size(size, room);
        let stored = reduced.map_or(PictureKey::Whole(key), |size| PictureKey::Averaged(key, size));
        let texture = store(ctx).get_or_put_if(ctx, (id, stored), self.revision, || {
            let image = made.take().unwrap_or_else(make);
            drawable(match reduced {
                Some(size) => average_image(&image, size),
                None => image,
            })
        })?;
        Some((texture, Vec2::new(size[0] as f32, size[1] as f32)))
    }

    /// The width of the picture's rect at `height`: the set aspect, else the SVG's own, else a square.
    fn width(&self, height: f32) -> f32 {
        match (self.aspect, &self.source) {
            (Some(aspect), _) => aspect.of(height),
            (None, Source::Svg(svg)) => svg_ratio(svg).map_or_else(|| ThumbAspect::SQUARE.of(height), |ratio| ratio * height),
            (None, _) => ThumbAspect::SQUARE.of(height),
        }
    }
}

impl Component for Picture<'_> {
    const DISABLED: DisabledLook = DisabledLook::Faded;
    const ROLE: Role = Role::IMAGE;
    const PARTS: bool = false;
    const ALT_ROLES: &'static [Role] = &[Role::None];
    const INPUT: craft_behavior::Input = craft_behavior::Input::Display;
    const SHOWS_LABEL: bool = false;
    const OVERLAYS: bool = false;
    type Style = PictureStyle;
    type Output = Response;

    fn style(cx: &StyleCx<'_>, key: PictureStyleKey) -> PictureStyle {
        let thumbs = &cx.tokens.size.thumb;
        let height = match key.extent {
            PictureSize::Icon | PictureSize::DevicePixels | PictureSize::Fill | PictureSize::Fit | PictureSize::FitCentred => cx.control().icon,
            PictureSize::Thumb(step) => step.pick([thumbs.sm, thumbs.md, thumbs.lg]),
            PictureSize::Sample(step) => step.pick([thumbs.sample.sm, thumbs.sample.md, thumbs.sample.lg]),
            PictureSize::Band => thumbs.band,
        };
        PictureStyle { metrics: Metrics::new(), height, empty_edge: empty_edge(cx) }
    }

    fn measure(&mut self, cx: &MeasureCx<'_, Self>) -> Vec2 {
        if self.extent == PictureSize::Band {
            // A strip across the room at the band's height, whatever the aspect; the pipeline adds the padding, as for
            // `Fill`. An unbounded room gives no width to span, so the band is as wide as high.
            let width = cx.room.filter(|room| room.is_finite()).map_or(cx.style.height, |room| room.max(0.0));
            return Vec2::new(width, cx.style.height);
        }
        if let (PictureSize::DevicePixels, EmptyFace::None, Source::Image { key, image }) = (self.extent, self.empty_face, &self.source) {
            // The texture is the measured content: its size is known only once the image is made, so it is made here
            // and `paint` finds it at this revision and makes nothing.
            let ctx = cx.ui.ctx();
            let texture = self.whole_texture(ctx, cx.resolved.id, *key, &**image);
            return texture.map_or(Vec2::ZERO, |texture| texture.size_vec2() / ctx.pixels_per_point());
        }
        if matches!(self.extent, PictureSize::Fill | PictureSize::Fit | PictureSize::FitCentred) {
            // The room less the padding the pipeline adds, so the picture shrinks to a narrower room and never overflows it.
            // An unbounded room (a horizontal row or scroll) gives no width to fill: the icon side then sets the height.
            // The aspect is the set one, else the SVG's own, else a square (`width` at a unit height).
            let ratio = self.width(1.0);
            let least = self.width(cx.style.height);
            let width = match cx.room {
                Some(room) if room.is_finite() => room.max(0.0),
                Some(_) => least,
                // A column sized by its content offers no room until its width settles: `picture_size` gives `least` and
                // has the column measure the picture again at that width, so the column is as tall as the picture shows.
                None => cx.picture_size(least, f32::INFINITY, |width| width).x,
            };
            let height = match self.aspect {
                Some(aspect) => aspect.high(width),
                None if ratio > 0.0 && ratio.is_finite() => width / ratio,
                None => width,
            };
            if matches!(self.extent, PictureSize::Fit | PictureSize::FitCentred) {
                // A width-only measure asks for the picture's natural height; a bounded room asks it to fit.
                let room = match cx.proposal {
                    Proposal::Size(room) => room,
                    Proposal::Width(_) => return Vec2::new(width, height),
                    _ => cx.ui.available_size(),
                };
                let padding = cx.style.metrics.padding;
                let room = room - Vec2::new(padding.start + padding.end, padding.top + padding.bottom);
                if self.extent == PictureSize::FitCentred && room.is_finite() {
                    // `paint` draws the fitted picture in the middle of the room.
                    return room.max(Vec2::ZERO);
                }
                let width = width.min(room.x.max(0.0));
                let scale = width.min(room.y.max(0.0) * ratio) / ratio;
                return Vec2::new(ratio * scale, scale);
            }
            return Vec2::new(width, height);
        }
        let height = cx.style.height;
        Vec2::new(self.width(height), height)
    }

    fn sense(&self) -> Sense {
        display_sense(&self.common, true)
    }

    fn access(&self, access: &mut Access, cx: &Cx<'_, Self>) {
        if let Some(placeholder) = self.placeholder.as_ref().map(|text| cx.env.resolve(text)).filter(|text| !text.as_str().is_empty()) {
            access.description(placeholder.as_str());
        }
        if cx.resolved.label.is_empty() && self.placeholder.is_none() {
            access.role(Role::None);
        }
    }

    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        if cx.style.height <= 0.0 {
            return;
        }
        self.paint_content(ui, cx);
        if let Some(placeholder) = self.placeholder.as_ref().map(|text| cx.env.resolve(text)).filter(|text| !text.as_str().is_empty()) {
            let draw = ui.draw();
            // The body type, as a centred empty-state notice says what a surface lacks: production set "Audio only" so.
            let run = TextRun::new(placeholder.as_str()).role(TypeRole::Body).color(draw.role(|c| c.text.muted)).align(HAlign::Center);
            draw.text(cx.content_rect, &run);
        }
    }

    fn finish(self, cx: Cx<'_, Self>) -> Response {
        cx.response.clone()
    }
}

impl Picture<'_> {
    /// What the source, or the empty face in its place, paints into the picture's rect.
    fn paint_content(&self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        // A centred picture's rect is its room; it draws at its aspect in the room's middle.
        let aspect = Vec2::new(self.width(cx.style.height), cx.style.height);
        let rect = if self.extent == PictureSize::FitCentred { fit_rect(cx.content_rect, aspect) } else { cx.content_rect };
        match self.empty_face {
            EmptyFace::None => self.paint_source(ui, cx, rect),
            face => face.paint(&ui.draw(), rect, Some(cx.env.surface()), cx.style.empty_edge),
        }
        if let Some(over) = &self.over {
            over(&ui.content_painter(cx), rect);
        }
    }
}

/// The pictures' store of `ctx`: packed, so many small pictures (style tiles, font samples, SVG assets) share a few
/// page textures; a larger picture takes a texture of its own.
fn store(ctx: &egui::Context) -> TextureStore<(Id, PictureKey)> {
    // A single icon at two display scales only needs two small textures. Keep the number
    // of separate textures bounded even in a grid of very small icons.
    TextureStore::in_context(ctx, "picture", TextureStoreOptions::thumbnails().packed_small().pack_after(2))
}

/// The widest and narrowest width-to-height ratio a view box gives a picture.
const SVG_RATIO_LIMITS: (f32, f32) = (1.0 / 16.0, 16.0);

/// The width-to-height ratio of `svg`'s view box, from the same bounded parse `svg_tree::rasterise` does; `None` for an SVG
/// that is refused or has no usable size.
fn svg_ratio(svg: &[u8]) -> Option<f32> {
    let size = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| svg_tree::parse(svg).ok().map(|tree| tree.size()))).ok().flatten()?;
    let ratio = size.width() / size.height();
    ratio.is_finite().then_some(ratio).filter(|ratio| *ratio > 0.0).map(|ratio| ratio.clamp(SVG_RATIO_LIMITS.0, SVG_RATIO_LIMITS.1))
}

/// The size in texels of an image of `size` averaged down to fit `room` device pixels at its own aspect; `None` for one
/// that is no larger than it is drawn.
fn reduced_size(size: [usize; 2], room: [usize; 2]) -> Option<[usize; 2]> {
    let scale = (room[0] as f64 / size[0] as f64).min(room[1] as f64 / size[1] as f64);
    let reduced = size.map(|side| ((side as f64 * scale).round() as usize).max(1));
    (scale < 1.0 && reduced != size).then_some(reduced)
}

/// `image`, or `None` for one without pixels: a texture has at least one texel a side.
fn drawable(image: ColorImage) -> Option<ColorImage> {
    (image.size[0] > 0 && image.size[1] > 0).then_some(image)
}

/// What a texture in the pictures' store shows of a picture.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum PictureKey {
    /// The whole image of the caller's key.
    Whole(u64),
    /// The image of the caller's key averaged down to a size in texels.
    Averaged(u64, [usize; 2]),
    /// The image the caller made under its key for a longer side in device pixels.
    Sized(u64, usize),
    /// An SVG asset, by its address and length, rasterised at a size in device pixels.
    Svg { at: usize, bytes: usize, size: [u32; 2] },
}

/// The sizes of the images pictures made, so a picture finds the texture for its drawn size without making its image
/// again. The sizes used last are kept: a full `recent` becomes `older`, and the former `older` goes.
#[derive(Clone, Default)]
struct ImageSizes {
    recent: HashMap<(Id, u64), (Revision, [usize; 2])>,
    older: HashMap<(Id, u64), (Revision, [usize; 2])>,
}

impl ImageSizes {
    /// The images `recent` holds, many times the textures the store keeps.
    const RECENT: usize = 8192;

    /// The size of the image under `key` at `revision`, when it is known.
    fn of(ctx: &egui::Context, key: (Id, u64), revision: Revision) -> Option<[usize; 2]> {
        Self::with(ctx, |sizes| {
            if !sizes.recent.contains_key(&key) {
                let (revision, size) = sizes.older.remove(&key)?;
                sizes.put(key, revision, size);
            }
            sizes.recent.get(&key).filter(|(made, _)| *made == revision).map(|(_, size)| *size)
        })
    }

    /// `image`, made under `key` at `revision`, with its size noted.
    fn noted(ctx: &egui::Context, key: (Id, u64), revision: Revision, image: ColorImage) -> ColorImage {
        Self::with(ctx, |sizes| sizes.put(key, revision, image.size));
        image
    }

    fn put(&mut self, key: (Id, u64), revision: Revision, size: [usize; 2]) {
        if self.recent.len() >= Self::RECENT && !self.recent.contains_key(&key) {
            self.older = std::mem::take(&mut self.recent);
        }
        self.recent.insert(key, (revision, size));
    }

    fn with<R>(ctx: &egui::Context, f: impl FnOnce(&mut Self) -> R) -> R {
        with_session(ctx, unique("craft-ui picture image sizes"), f)
    }
}
