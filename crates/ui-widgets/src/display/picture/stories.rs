//! Stories of `Picture`.

use super::{Picture, PictureSize};
use crate::contract::{Props as _, Show as _, ShowContainer as _};
use crate::display::EmptyFace;
use crate::layout_components::Row;
use crate::list::{ThumbAspect, ThumbSize};
use crate::primitives::Priority;
use crate::primitives::textures::{FakeThumbSource, ThumbnailOptions, Thumbnails};
use crate::testing::{Drive, StoryData, StoryOutput, story};
use egui::{Color32, ColorImage, Ui, Vec2, vec2};

/// A diagonal gradient, so a fitted or stretched picture shows.
fn gradient() -> ColorImage {
    const SIDE: usize = 32;
    let pixels = (0..SIDE * SIDE).map(|at| Color32::from_rgb((at % SIDE * 255 / SIDE) as u8, (at / SIDE * 255 / SIDE) as u8, 160)).collect();
    ColorImage::new([SIDE, SIDE], pixels)
}

#[story(Picture<'static>, covers = [Default], drive = Drive::Never)]
fn picture(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    Picture::new("Gradient", 1, gradient).show(ui).into()
}

#[story(Picture<'static>, covers = [], drive = Drive::Never)]
fn picture_thumbnail(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    ui.horizontal(|ui| {
        for (key, step) in [(2, ThumbSize::Small), (3, ThumbSize::Medium), (4, ThumbSize::Large)] {
            Picture::new("Gradient", key, gradient).extent(PictureSize::Thumb(step)).show(ui);
        }
        Picture::new("Gradient", 5, gradient).extent(PictureSize::Icon).show(ui)
    })
    .inner
    .into()
}

/// A picture made off the frame: its source renders as a `Later` job, so the picture shows the placeholder until the
/// job lands on the loader's lanes, then the picture.
#[story(Picture<'static>, covers = [], drive = Drive::Never)]
fn picture_rendered(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    let options = ThumbnailOptions::new();
    let thumbnails = Thumbnails::<u64>::in_context(ui.ctx(), "craft_ui::stories::picture_rendered", options);
    let source = FakeThumbSource::<u64>::new().later(true).opaque(true);
    Picture::rendered("Rendered", 1, &thumbnails, &source).extent(PictureSize::Thumb(ThumbSize::Large)).show(ui).into()
}

/// The faces of a picture with nothing to show: one that is not made yet and one that is waited for.
#[story(Picture<'static>, covers = [], drive = Drive::Never)]
fn picture_empty_faces(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    let shown = Row::new().show(ui, |ui, _| {
        for (at, (name, face)) in [("Not made", EmptyFace::Unmade), ("Waiting", EmptyFace::Waiting)].into_iter().enumerate() {
            let picture = Picture::painter(name, ThumbAspect::SQUARE, |_, _| {});
            picture.empty_face(face).extent(PictureSize::Thumb(ThumbSize::Large)).id_salt(at).show(ui);
        }
    });
    shown.into()
}

/// A rendered picture asked for ahead of the tiles around it, as a hover preview is.
#[story(Picture<'static>, covers = [], drive = Drive::Never)]
fn picture_rendered_urgent(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    let options = ThumbnailOptions::new();
    let thumbnails = Thumbnails::<u64>::in_context(ui.ctx(), "craft_ui::stories::picture_rendered_urgent", options);
    let source = FakeThumbSource::<u64>::new().later(true).opaque(true);
    Picture::rendered("Urgent", 1, &thumbnails, &source)
        .priority(Priority(Priority::VISIBLE.0 + 50))
        .extent(PictureSize::Thumb(ThumbSize::Large))
        .show(ui)
        .into()
}

/// A key keeps both parts of its identity without packing them into an integer.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct PreviewKey {
    document: &'static str,
    page: usize,
}

/// Typed keys use the same rendered-picture path as integer keys.
#[story(Picture<'static>, covers = [], drive = Drive::Never)]
fn picture_rendered_typed_key(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    let thumbnails = Thumbnails::<PreviewKey>::in_context(ui.ctx(), "craft_ui::stories::picture_rendered_typed_key", ThumbnailOptions::new());
    let source = FakeThumbSource::<PreviewKey>::new().later(true).opaque(true);
    Picture::rendered("Document preview", PreviewKey { document: "Sample", page: 1 }, &thumbnails, &source)
        .extent(PictureSize::Thumb(ThumbSize::Large))
        .show(ui)
        .into()
}

/// An original mark: a teal disc with an amber diamond, so the SVG's own colours and its fit show.
const MARK: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><circle cx="12" cy="12" r="11" fill="#1f8a8a"/><path d="M12 4 L19 12 L12 20 L5 12 Z" fill="#f2b233"/></svg>"##;

/// An original 4:1 drawing: a wordmark-shaped bar with two dots.
const WIDE: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 80 20"><rect x="1" y="1" width="78" height="18" rx="9" fill="#3b5fc0"/><circle cx="12" cy="10" r="5" fill="#ffffff"/><circle cx="68" cy="10" r="5" fill="#f2b233"/></svg>"##;

/// Bytes that are not an SVG document.
const NOT_SVG: &[u8] = b"<svg xmlns=\"http://www.w3.org/2000/svg\"><circle";

#[story(Picture<'static>, covers = [], drive = Drive::Never)]
fn picture_svg(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    ui.horizontal(|ui| {
        Picture::svg("Mark", MARK).extent(PictureSize::Icon).show(ui);
        Picture::svg("Mark", MARK).extent(PictureSize::Thumb(ThumbSize::Small)).show(ui);
        Picture::svg("Mark", MARK).extent(PictureSize::Thumb(ThumbSize::Large)).show(ui)
    })
    .inner
    .into()
}

/// A 4:1 SVG with no aspect set is shown four times wider than tall.
#[story(Picture<'static>, covers = [], drive = Drive::Never)]
fn picture_wide_svg(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    Picture::svg("Wide mark", WIDE).extent(PictureSize::Thumb(ThumbSize::Small)).show(ui).into()
}

#[story(Picture<'static>, covers = [], drive = Drive::Never)]
fn picture_svg_invalid(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    Picture::svg("Broken", NOT_SVG).extent(PictureSize::Thumb(ThumbSize::Small)).show(ui).into()
}

#[story(Picture<'static>, covers = [], drive = Drive::Never)]
fn picture_painter(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    Picture::painter("Swatch", ThumbAspect::new(4, 1), |cx, rect| {
        cx.checker(rect);
        cx.clipped(rect, |cx| {
            cx.with_draw(|draw| {
                let shape = crate::primitives::PaintShape::Rect(rect, egui::CornerRadius::ZERO);
                draw.stroke(&shape, crate::primitives::StrokeWidth::Thin, draw.role(|colors| colors.overlay.handle_stroke));
                draw.text(rect, &crate::primitives::TextRun::new("Preview"));
            });
        });
    })
    .extent(PictureSize::Thumb(ThumbSize::Large))
    .show(ui)
    .into()
}

/// A painter preview that fills the room its parent gives, 4 wide to 1 high.
#[story(Picture<'static>, covers = [], drive = Drive::Never)]
fn picture_fill(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    Picture::painter("Preview", ThumbAspect::new(4, 1), |cx, rect| cx.checker(rect)).extent(PictureSize::Fill).show(ui).into()
}

/// A picture with the caller's outline and dot painted over it, as a preview marks what it shows.
#[story(Picture<'static>, covers = [], drive = Drive::Never)]
fn picture_with_overlay(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    Picture::new("Gradient", 1, gradient)
        .extent(PictureSize::Thumb(ThumbSize::Large))
        .over(|cx, rect| {
            cx.with_draw(|draw| {
                let ink = draw.role(|colors| colors.overlay.handle_stroke);
                let outline = crate::primitives::PaintShape::Rect(rect, egui::CornerRadius::ZERO);
                draw.stroke(&outline, crate::primitives::StrokeWidth::Thin, ink);
                // The dot scales with the picture, so it reads at every thumbnail step.
                draw.fill(&crate::primitives::PaintShape::Circle(rect.center(), rect.height() / 8.0), ink);
            });
        })
        .show(ui)
        .into()
}

/// A painter preview band across the width of its room at the band's height, whatever its aspect.
#[story(Picture<'static>, covers = [], drive = Drive::Never)]
fn picture_band(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    crate::testing::memory::scoped(ui, |ui| {
        ui.set_max_size(FIT_ROOM);
        Picture::painter("Brush preview", ThumbAspect::SQUARE, |cx, rect| cx.checker(rect)).extent(PictureSize::Band).show(ui)
    })
    .into()
}

/// The short, wide room the fitted portrait previews stand in.
const FIT_ROOM: Vec2 = vec2(300.0, 120.0);

/// A portrait preview remains inside a short, wide room at its own aspect, aligned at its start.
#[story(Picture<'static>, covers = [], drive = Drive::Never)]
fn picture_fit(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    crate::testing::memory::scoped(ui, |ui| {
        ui.set_max_size(FIT_ROOM);
        Picture::painter("Fitted preview", ThumbAspect::new(3, 4), |cx, rect| cx.checker(rect)).extent(PictureSize::Fit).show(ui)
    })
    .into()
}

/// A portrait preview in the middle of a short, wide room at its own aspect: a slide a window centres in its body.
#[story(Picture<'static>, covers = [], drive = Drive::Never)]
fn picture_fit_centred(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    crate::testing::memory::scoped(ui, |ui| {
        ui.set_max_size(FIT_ROOM);
        Picture::painter("Centred preview", ThumbAspect::new(3, 4), |cx, rect| cx.checker(rect)).extent(PictureSize::FitCentred).show(ui)
    })
    .into()
}

/// A rendered picture without the transparency grid, for a mask that sits on the surface.
#[story(Picture<'static>, covers = [], drive = Drive::Never)]
fn picture_rendered_without_checker(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    let options = ThumbnailOptions::new();
    let thumbnails = Thumbnails::<u64>::in_context(ui.ctx(), "craft_ui::stories::picture_rendered_without_checker", options);
    let source = FakeThumbSource::<u64>::new().later(true);
    Picture::rendered("Mask", 1, &thumbnails, &source).extent(PictureSize::Thumb(ThumbSize::Large)).checker(false).show(ui).into()
}

/// A picture whose image is made at the side it is drawn at: each thumbnail size renders its own checker of one-pixel
/// squares, so every size stays sharp.
#[story(Picture<'static>, covers = [], drive = Drive::Never)]
fn picture_sized(ui: &mut Ui, _: &mut StoryData) -> StoryOutput {
    let checker = |side: usize| {
        let pixels = (0..side * side)
            .map(|at| if (at % side + at / side).is_multiple_of(2) { Color32::from_gray(255) } else { Color32::from_gray(96) })
            .collect();
        ColorImage::new([side, side], pixels)
    };
    ui.horizontal(|ui| {
        for step in [ThumbSize::Small, ThumbSize::Medium] {
            Picture::sized("Checker", 6, checker).extent(PictureSize::Thumb(step)).show(ui);
        }
        Picture::sized("Checker", 6, checker).extent(PictureSize::Thumb(ThumbSize::Large)).show(ui)
    })
    .inner
    .into()
}
