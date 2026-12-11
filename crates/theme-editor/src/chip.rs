//! The specimens the theme panels draw in a row's thumbnail: a colour, and a foreground colour beside its
//! background.

use crate::subject::SuiteApp;
use craft_theme::{AppId, Rgba};
use craft_ui::contract::{MemoProps, Show as _};
use craft_ui::display::{AppIcon, AppIconSize};
use craft_ui::primitives::ContentPainterCx;
use craft_ui::style::AppIconArt;
use egui::{Color32, Rect, pos2};
use std::sync::Arc;

pub(crate) fn color_of(color: Rgba) -> Color32 {
    let [r, g, b, a] = color.0;
    Color32::from_rgba_unmultiplied(r, g, b, a)
}

/// Fills `rect` with `color` over the transparency checker, which a translucent colour shows through.
fn fill(cx: &ContentPainterCx, rect: Rect, color: Rgba) {
    if color.0[3] < u8::MAX {
        cx.checker(rect);
    }
    cx.painter.rect_filled(rect, 0.0, color_of(color));
}

/// A thumbnail painter that fills the thumbnail with `color`, over the transparency checker where it is translucent.
pub(crate) fn chip(color: Rgba) -> impl FnOnce(&ContentPainterCx, Rect) + 'static {
    move |cx, rect| fill(cx, rect, color)
}

/// A thumbnail painter that shows `foreground` beside `background`: the background on the left half, the
/// foreground on the right half.
pub(crate) fn pair(foreground: Rgba, background: Rgba) -> impl FnOnce(&ContentPainterCx, Rect) + 'static {
    move |cx, rect| {
        let middle = rect.center().x;
        fill(cx, Rect::from_min_max(rect.min, pos2(middle, rect.max.y)), background);
        fill(cx, Rect::from_min_max(pos2(middle, rect.min.y), rect.max), foreground);
    }
}

/// An app's icon, the mark of a value that only that app sets: what it draws, as props of the view it is shown in.
#[derive(MemoProps)]
pub(crate) struct Badge {
    #[memo_props(hash = "an id: a string")]
    id: AppId,
    name: String,
    /// The content key of the icon the app ships.
    art: Option<u64>,
    #[memo_props(covered_by = "art", reason = "the icon's content key covers every drawing")]
    shipped: Option<Arc<AppIconArt>>,
}

impl Badge {
    pub(crate) fn of(app: &SuiteApp) -> Badge {
        Badge { id: app.id.clone(), name: app.name.clone(), art: app.shipped.as_ref().map(|art| art.key()), shipped: app.shipped.clone() }
    }

    pub(crate) fn show(&self, ui: &mut egui::Ui) {
        AppIcon::of(self.name.clone(), self.id.as_str(), self.shipped.clone()).extent(AppIconSize::Icon).show(ui);
    }
}
