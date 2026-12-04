//! The backdrop layering, the layered image and the freeze mask source.

use std::collections::VecDeque;

use craft_behavior::PixelSize;
use craft_ui::canvas::{PixelRect, RasterSource};
use craft_ui::primitives::Revision;
use egui::{Color32, ColorImage};

use crate::ui::liquify::session::BackdropMode;

/// The most a tint's alpha can be: the layer is drawn as it is.
const OPAQUE: u8 = u8::MAX;

/// How the image and the backdrop are drawn for Show Backdrop: the opacity (0..=255) of the image and of the
/// backdrop drawn behind or in front of it.
///
/// | Mode | Image | Backdrop |
/// |---|---|---|
/// | none shown | opaque | — |
/// | In Front | opaque | in front, at the opacity |
/// | Behind | at the opacity | behind, opaque |
/// | Blend | at 1 − opacity | in front, at the opacity |
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct BackdropLayering {
    /// The opacity of the image.
    pub image: u8,
    /// The opacity of the backdrop drawn behind the image, if any.
    pub behind: Option<u8>,
    /// The opacity of the backdrop drawn in front of the image, if any.
    pub front: Option<u8>,
}

impl BackdropLayering {
    /// The layering for a backdrop that is shown (`shown`) in `mode` at `opacity` (0..=100).
    pub fn of(shown: bool, mode: BackdropMode, opacity: f64) -> BackdropLayering {
        // pc: crates/ui-egui/src/dialogs/liquify_ui.rs:876 `backdrop_layering` (Photoshop's modes,
        // measured on its Liquify, #7609).
        let fraction = if opacity.is_finite() { (opacity / 100.0).clamp(0.0, 1.0) } else { 0.0 };
        let alpha = |a: f64| (a.clamp(0.0, 1.0) * f64::from(OPAQUE)).round() as u8;
        if !shown {
            return BackdropLayering { image: OPAQUE, behind: None, front: None };
        }
        match mode {
            BackdropMode::InFront => BackdropLayering { image: OPAQUE, behind: None, front: Some(alpha(fraction)) },
            BackdropMode::Behind => BackdropLayering { image: alpha(fraction), behind: Some(OPAQUE), front: None },
            BackdropMode::Blend => BackdropLayering { image: alpha(1.0 - fraction), behind: None, front: Some(alpha(fraction)) },
        }
    }

    /// Whether the image is drawn as it is, with nothing behind or in front of it.
    pub(crate) fn is_plain(&self) -> bool {
        self.behind.is_none() && self.front.is_none() && self.image == OPAQUE
    }
}

/// How many distinct composite revisions the workspace remembers.
const LAYERED_HISTORY_LIMIT: usize = 64;

#[derive(Clone, Copy)]
struct LayeredRevision {
    combined: Revision,
    picture: Revision,
    backdrop: Revision,
    picture_size: PixelSize,
    backdrop_size: PixelSize,
    layering: BackdropLayering,
    selection: Option<u64>,
}

impl LayeredRevision {
    fn same_compositing(&self, other: &Self) -> bool {
        self.backdrop == other.backdrop
            && self.picture_size == other.picture_size
            && self.backdrop_size == other.backdrop_size
            && self.layering == other.layering
            && self.selection == other.selection
    }
}

/// A bounded history of revisions that a workspace's textures may still show.
#[derive(Clone, Default)]
pub(in crate::ui::liquify) struct LayeredImageHistory {
    revisions: VecDeque<LayeredRevision>,
}

impl LayeredImageHistory {
    fn record(&mut self, current: LayeredRevision) {
        if self.revisions.back().is_some_and(|last| last.combined == current.combined) {
            return;
        }

        self.revisions.retain(|entry| entry.combined != current.combined);
        if self.revisions.len() >= LAYERED_HISTORY_LIMIT {
            self.revisions.pop_front();
        }
        self.revisions.push_back(current);
    }

    fn find(&self, revision: Revision) -> Option<&LayeredRevision> {
        self.revisions.iter().find(|entry| entry.combined == revision)
    }
}

/// The image with the backdrop laid behind and in front of it as a [`BackdropLayering`] says,
/// composited into one picture so the canvas draws it through its one image.
pub struct LayeredImage<'a> {
    image: &'a dyn RasterSource,
    backdrop: &'a dyn RasterSource,
    layering: BackdropLayering,
    history: Option<(&'a LayeredImageHistory, Option<u64>)>,
}

impl<'a> LayeredImage<'a> {
    /// `image` laid out as `layering` says over and under `backdrop`.
    pub fn new(image: &'a dyn RasterSource, backdrop: &'a dyn RasterSource, layering: BackdropLayering) -> Self {
        Self { image, backdrop, layering, history: None }
    }

    /// Retains the revisions a workspace's raster textures may still show.
    pub(in crate::ui::liquify) fn with_history(mut self, history: &'a mut LayeredImageHistory, selection: Option<u64>) -> Self {
        history.record(self.snapshot(selection));
        self.history = Some((history, selection));
        self
    }

    fn snapshot(&self, selection: Option<u64>) -> LayeredRevision {
        let picture = self.image.revision();
        let backdrop = self.backdrop.revision();
        let picture_size = self.image.size();
        let backdrop_size = self.backdrop.size();
        let layering = self.layering;

        let combined = Revision::of(&(
            "liquify-layered",
            picture,
            backdrop,
            (picture_size.width, picture_size.height),
            (backdrop_size.width, backdrop_size.height),
            (layering.image, layering.behind, layering.front),
            selection,
        ));

        LayeredRevision { combined, picture, backdrop, picture_size, backdrop_size, layering, selection }
    }
}

/// `texel` (sRGBA, premultiplied) with its opacity scaled: every channel, so the colour stays
/// premultiplied. Scaling only the alpha would leave the colour channels above the alpha, which
/// draws the layer additively over what is under it instead of blending it.
fn faded(texel: Color32, opacity: u8) -> Color32 {
    let scale = |c: u8| ((u16::from(c) * u16::from(opacity) + 127) / 255) as u8;
    Color32::from_rgba_premultiplied(scale(texel.r()), scale(texel.g()), scale(texel.b()), scale(texel.a()))
}

/// `top` over `bottom`, both sRGBA premultiplied: `top + bottom × (1 − top.a)`, which needs no
/// division and keeps the result premultiplied.
fn over(bottom: Color32, top: Color32) -> Color32 {
    let inverse = 255 - u16::from(top.a());
    let mix = |t: u8, b: u8| (u16::from(t) + (u16::from(b) * inverse + 127) / 255).min(255) as u8;
    Color32::from_rgba_premultiplied(mix(top.r(), bottom.r()), mix(top.g(), bottom.g()), mix(top.b(), bottom.b()), mix(top.a(), bottom.a()))
}

impl RasterSource for LayeredImage<'_> {
    fn size(&self) -> PixelSize {
        self.image.size()
    }

    fn revision(&self) -> Revision {
        if let Some((_, selection)) = self.history {
            return self.snapshot(selection).combined;
        }
        let layering = (self.layering.image, self.layering.behind, self.layering.front);
        Revision::of(&(self.image.revision(), self.backdrop.revision(), layering))
    }

    fn damage(&self, since: Revision) -> Option<PixelRect> {
        let (history, selection) = self.history?;
        let previous = history.find(since)?;
        let current = self.snapshot(selection);

        if !current.same_compositing(previous) {
            return None;
        }
        if current.picture == previous.picture {
            return Some(PixelRect::default());
        }

        self.image.damage(previous.picture)
    }

    fn read(&self, region: PixelRect, factor: u32, out: &mut ColorImage) {
        out.pixels.fill(Color32::TRANSPARENT);
        let backdrop_fits = self.backdrop.size() == self.image.size();
        let mut layer = ColorImage::filled(out.size, Color32::TRANSPARENT);
        let layers = [
            self.layering.behind.filter(|_| backdrop_fits).map(|opacity| (self.backdrop, opacity)),
            Some((self.image, self.layering.image)),
            self.layering.front.filter(|_| backdrop_fits).map(|opacity| (self.backdrop, opacity)),
        ];
        for (source, opacity) in layers.into_iter().flatten() {
            layer.pixels.fill(Color32::TRANSPARENT);
            source.read(region, factor, &mut layer);
            for (below, above) in out.pixels.iter_mut().zip(&layer.pixels) {
                *below = over(*below, faded(*above, opacity));
            }
        }
    }
}

/// The freeze mask at its reduced resolution, answering `read` in document pixels: each mask texel covers `texel`
/// document pixels each way.
pub(crate) struct MaskAtTexel<'a> {
    pub(crate) mask: &'a dyn RasterSource,
    pub(crate) texel: u32,
    pub(crate) document: PixelSize,
}

impl RasterSource for MaskAtTexel<'_> {
    fn size(&self) -> PixelSize {
        self.document
    }

    fn revision(&self) -> Revision {
        Revision::of(&(self.mask.revision(), self.texel))
    }

    fn damage(&self, _: Revision) -> Option<PixelRect> {
        None
    }

    fn read(&self, region: PixelRect, factor: u32, out: &mut ColorImage) {
        out.pixels.fill(Color32::TRANSPARENT);
        let texel = i32::try_from(self.texel.max(1)).unwrap_or(1);
        let mask = PixelRect::of_size(self.mask.size());
        let wanted = PixelRect::new(
            region.x0.div_euclid(texel),
            region.y0.div_euclid(texel),
            (region.x1 + texel - 1).div_euclid(texel),
            (region.y1 + texel - 1).div_euclid(texel),
        )
        .intersect(&mask);
        if wanted.is_empty() {
            return;
        }
        let mut reduced = ColorImage::filled([wanted.width() as usize, wanted.height() as usize], Color32::TRANSPARENT);
        self.mask.read(wanted, 1, &mut reduced);
        let [width, height] = out.size;
        let step = i32::try_from(factor.max(1)).unwrap_or(1);
        for row in 0..height {
            let y = (region.y0 + row as i32 * step).div_euclid(texel) - wanted.y0;
            for column in 0..width {
                let x = (region.x0 + column as i32 * step).div_euclid(texel) - wanted.x0;
                if (0..wanted.width()).contains(&x) && (0..wanted.height()).contains(&y) {
                    out.pixels[row * width + column] = reduced.pixels[y as usize * reduced.size[0] + x as usize];
                }
            }
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use craft_ui::testing::trial;

    struct DamageProbe {
        version: u64,
        size: PixelSize,
    }

    impl RasterSource for DamageProbe {
        fn size(&self) -> PixelSize {
            self.size
        }

        fn revision(&self) -> Revision {
            Revision::new(self.version)
        }

        fn damage(&self, since: Revision) -> Option<PixelRect> {
            if since.get() < self.version {
                Some(PixelRect::new(10, 10, 20, 20))
            } else if since.get() == self.version {
                Some(PixelRect::default())
            } else {
                None
            }
        }

        fn read(&self, _: PixelRect, _: u32, out: &mut ColorImage) {
            out.pixels.fill(Color32::TRANSPARENT);
        }
    }

    #[trial]
    fn liquify_backdrop_history_evicts_old_revisions() {
        let size = PixelSize::new(100, 100);
        let mut picture = DamageProbe { version: 1, size };
        let backdrop = DamageProbe { version: 1, size };
        let layering = BackdropLayering::of(true, BackdropMode::InFront, 50.0);
        let mut history = LayeredImageHistory::default();

        let oldest = LayeredImage::new(&picture, &backdrop, layering).with_history(&mut history, None).revision();

        picture.version = 2;

        let retained = LayeredImage::new(&picture, &backdrop, layering).with_history(&mut history, None).revision();

        for version in 3..=LAYERED_HISTORY_LIMIT as u64 + 1 {
            picture.version = version;
            LayeredImage::new(&picture, &backdrop, layering).with_history(&mut history, None);
        }

        assert_eq!(history.revisions.len(), LAYERED_HISTORY_LIMIT);

        for _ in 0..LAYERED_HISTORY_LIMIT {
            LayeredImage::new(&picture, &backdrop, layering).with_history(&mut history, None);
        }

        assert_eq!(history.revisions.len(), LAYERED_HISTORY_LIMIT);

        let current = LayeredImage::new(&picture, &backdrop, layering).with_history(&mut history, None);

        assert_eq!(current.damage(oldest), None);
        assert_eq!(current.damage(retained), Some(PixelRect::new(10, 10, 20, 20)));
        assert_eq!(current.damage(current.revision()), Some(PixelRect::default()));
    }

    #[trial]
    fn liquify_backdrop_history_invalidates_changed_dimensions() {
        let size = PixelSize::new(100, 100);
        let mut picture = DamageProbe { version: 1, size };
        let mut backdrop = DamageProbe { version: 1, size };
        let layering = BackdropLayering::of(true, BackdropMode::InFront, 50.0);
        let mut history = LayeredImageHistory::default();

        let initial = LayeredImage::new(&picture, &backdrop, layering).with_history(&mut history, None).revision();

        picture.size = PixelSize::new(120, 100);

        let resized = LayeredImage::new(&picture, &backdrop, layering).with_history(&mut history, None);

        assert_ne!(resized.revision(), initial);
        assert_eq!(resized.damage(initial), None);

        let previous = resized.revision();
        backdrop.size = picture.size;

        let matching = LayeredImage::new(&picture, &backdrop, layering).with_history(&mut history, None);

        assert_ne!(matching.revision(), previous);
        assert_eq!(matching.damage(previous), None);
    }
}
