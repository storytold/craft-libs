//! `AppIcon`: an app's icon, as the theme's app-icon set or the app's shipped icon draws it, for brand tiles,
//! start-page tiles and the dialogs that name the app.

use super::display_sense;
use crate::contract::{Access, Common, Component, Cx, DisabledLook, MeasureCx, PaintUi, Props as _, Role};
use crate::list::ThumbSize;
use crate::primitives::{LoadedPicture, LoaderOptions, Priority, Revision, TextureLoader, TextureState, TextureStoreOptions, fit_rect};
use crate::runtime::env::{EnvView, Label};
use crate::style::{AppIconArt, ComponentStyle, StyleCx};
use craft_behavior::{Metrics, Sense};
use egui::{Id, Response, Vec2};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::Arc;

#[cfg(feature = "suite")]
pub(crate) mod stories;

/// How large an app icon is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum AppIconSize {
    /// The icon side of the control size: an icon in a row of controls or a dialog's head.
    #[default]
    Icon,
    /// A thumbnail step (`size.thumb.*`): a brand tile or a start-page tile. `ThumbSize::None` shows no icon.
    Thumb(ThumbSize),
    /// Exactly this many points, whatever the theme and density: only for places that show an icon at the size an OS
    /// shows it (a real-size preview, a mock of a Dock, taskbar or title bar), where the size is the content.
    Real(u16),
}

/// The style of an app icon.
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct AppIconStyle {
    #[style(metrics)]
    metrics: Metrics,
    /// The icon's side.
    side: f32,
}

/// Whose icon an `AppIcon` shows.
enum Whose {
    /// The running app's.
    App,
    /// Another app's: its id and its shipped icon.
    Other { app: String, shipped: Option<Arc<AppIconArt>> },
}

/// An app's icon: the entry for the app in the app-icon set the scope's theme names, else the icon the app ships
/// (`craft_host::Host::app_icon`). At a side of 16, 24 or 32 points it draws the icon's own drawing for that size
/// when it has one, and the master at every other side ([`AppIconArt::drawing_at`]); either is rasterised at the
/// physical pixel size, once per icon and size. An app with no icon draws nothing. It is decoration unless labelled:
/// only a labelled icon is in the AccessKit tree, as an image, and its label shows as its tooltip.
#[derive(crate::contract::Component, crate::contract::Props)]
#[component(content_painter)]
pub struct AppIcon {
    #[common]
    common: Common,
    whose: Whose,
    /// The icon's side.
    #[style_key]
    #[prop]
    extent: AppIconSize,
}

impl AppIcon {
    /// The running app's icon. `label` names it for a screen reader; an empty one leaves it decorative.
    pub fn app(label: impl Into<Label>) -> Self {
        AppIcon::from_whose(label, Whose::App)
    }

    /// The icon of the app `app` (its `AppInfo::id`), whose shipped icon is `shipped`: a launcher's tile, or an
    /// installer's. `label` names it for a screen reader; an empty one leaves it decorative.
    pub fn of(label: impl Into<Label>, app: impl Into<String>, shipped: Option<Arc<AppIconArt>>) -> Self {
        AppIcon::from_whose(label, Whose::Other { app: app.into(), shipped })
    }

    fn from_whose(label: impl Into<Label>, whose: Whose) -> Self {
        AppIcon { common: Common::new(), whose, extent: AppIconSize::Icon }.label(label)
    }

    /// The icon this instance draws under `env`.
    fn art(&self, env: &EnvView<'_>) -> Option<Arc<AppIconArt>> {
        match &self.whose {
            Whose::App => env.app_icon(),
            Whose::Other { app, shipped } => env.app_icon_of(app).or_else(|| shipped.clone()),
        }
    }
}

impl Component for AppIcon {
    const DISABLED: DisabledLook = DisabledLook::Faded;
    const ROLE: Role = Role::IMAGE;
    const PARTS: bool = false;
    const ALT_ROLES: &'static [Role] = &[Role::None];
    const INPUT: craft_behavior::Input = craft_behavior::Input::Display;
    const SHOWS_LABEL: bool = false;
    const OVERLAYS: bool = false;
    type Style = AppIconStyle;
    type Output = Response;

    fn style(cx: &StyleCx<'_>, key: AppIconStyleKey) -> AppIconStyle {
        let thumbs = &cx.tokens.size.thumb;
        let side = match key.extent {
            AppIconSize::Icon => cx.control().icon,
            AppIconSize::Thumb(step) => step.pick([thumbs.sm, thumbs.md, thumbs.lg]),
            AppIconSize::Real(points) => f32::from(points),
        };
        AppIconStyle { metrics: Metrics::new(), side }
    }

    fn measure(&mut self, cx: &MeasureCx<'_, Self>) -> Vec2 {
        Vec2::splat(cx.style.side)
    }

    fn sense(&self) -> Sense {
        display_sense(&self.common, true)
    }

    fn access(&self, access: &mut Access, cx: &Cx<'_, Self>) {
        if cx.resolved.label.is_empty() {
            access.role(Role::None);
        }
    }

    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        let side = cx.style.side;
        let Some(art) = self.art(&cx.env).filter(|_| side > 0.0) else { return };
        let pixels = (side * cx.ctx.pixels_per_point()).round();
        if !(pixels >= 1.0) {
            return;
        }
        // A side past the raster cap is refused when rasterising; the saturating cast keeps that refusal.
        let pixels = pixels as u32;
        let drawing = art.drawing_at(side);
        let mut hasher = DefaultHasher::new();
        (art.key(), drawing, pixels).hash(&mut hasher);
        // Keyed by content, not by instance: every place that shows this icon at this size shares one raster.
        let key = (Id::NULL, hasher.finish());
        let job = || {
            let id = cx.resolved.id.clone();
            move |_: &_| match art.rasterise(drawing, pixels) {
                Some(image) => Ok(LoadedPicture::Image(image)),
                None => {
                    log::error!("app icon {id:?}: the {drawing:?} drawing does not draw at {pixels} px");
                    Ok(LoadedPicture::Blank)
                }
            }
        };
        // Until the raster lands the icon draws nothing, as for a drawing that does not draw.
        let TextureState::Ready(texture) = loader(&cx.ctx).request(&cx.ctx, &key, Revision::default(), Priority::VISIBLE, job) else { return };
        let target = fit_rect(cx.content_rect, texture.size_vec2());
        // The store packs, so the texture is the icon's part of a shared page.
        ui.content_painter(cx).picture(texture.id, target, texture.uv(), 0.0);
    }

    fn finish(self, cx: Cx<'_, Self>) -> Response {
        cx.response.clone()
    }
}

/// The app icons' rasters of `ctx`, made on the loader's lanes so a large master never decodes in a frame: packed,
/// so the many small icons share a few page textures.
fn loader(ctx: &egui::Context) -> TextureLoader<(Id, u64)> {
    TextureLoader::in_context(ctx, "app-icon", LoaderOptions::new().store(TextureStoreOptions::thumbnails().packed_small()))
}
