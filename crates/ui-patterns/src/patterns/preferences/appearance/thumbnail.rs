//! A theme's thumbnail: a small window drawn in the theme's colours, one half per mode the theme has (sun at the start,
//! moon at the end). The Appearance group's theme list, ThemeCraft's Library and its New Theme dialog show it.
//!
//! The colours are resolved once per theme definition ([`ThemeThumbnail::of`]) and kept in [`ThemeThumbnails`], which
//! reuses an entry while its theme's definition is equal, so painting a thumbnail resolves nothing.

use crate::primitives::ContentPainterCx;
use craft_theme::{Appearance, ColorToken, Contrast, Mode, Rgba, ThemeDef, Variants, resolve};
use egui::{Color32, Rect, pos2, vec2};
use std::sync::Arc;

/// The share of a half's width the side panel takes.
const PANEL_WIDTH: f32 = 0.3;
/// The share of a half's height the title strip takes.
const TITLE_HEIGHT: f32 = 0.16;
/// The share of the content's width and height around the text lines and the button.
const INSET: f32 = 0.12;
/// The height of a text line, as a share of the half's height.
const LINE_HEIGHT: f32 = 0.07;

fn color_of(color: Rgba) -> Color32 {
    let [r, g, b, a] = color.0;
    Color32::from_rgba_unmultiplied(r, g, b, a)
}

/// The colours of one mode a thumbnail paints.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Swatches {
    window: Rgba,
    chrome: Rgba,
    panel: Rgba,
    divider: Rgba,
    text: Rgba,
    muted: Rgba,
    accent: Rgba,
}

impl Swatches {
    fn of(theme: &ThemeDef, mode: Mode) -> Swatches {
        let appearance =
            Appearance { mode, contrast: Contrast::Standard, size: Default::default(), text_size: Default::default(), reduced_motion: false };
        let tokens = resolve(theme, appearance, None).tokens;
        Swatches {
            window: tokens.color(ColorToken::SurfaceBackground),
            chrome: tokens.color(ColorToken::SurfaceChrome),
            panel: tokens.color(ColorToken::SurfacePanel),
            divider: tokens.color(ColorToken::LineDivider),
            text: tokens.color(ColorToken::TextNormal),
            muted: tokens.color(ColorToken::TextMuted),
            accent: tokens.color(ColorToken::AccentIndicator),
        }
    }

    /// The window in these colours, filling `rect`.
    fn paint(&self, cx: &ContentPainterCx<'_>, rect: Rect) {
        let painter = &cx.painter;
        painter.rect_filled(rect, 0.0, color_of(self.window));
        let title = Rect::from_min_size(rect.min, vec2(rect.width(), rect.height() * TITLE_HEIGHT));
        painter.rect_filled(title, 0.0, color_of(self.chrome));
        let body = Rect::from_min_max(pos2(rect.min.x, title.max.y), rect.max);
        let panel = Rect::from_min_size(body.min, vec2(body.width() * PANEL_WIDTH, body.height()));
        painter.rect_filled(panel, 0.0, color_of(self.panel));
        let divider = Rect::from_min_max(pos2(panel.max.x, body.min.y), pos2(panel.max.x + 1.0, body.max.y));
        painter.rect_filled(divider, 0.0, color_of(self.divider));
        let content = Rect::from_min_max(pos2(divider.max.x, body.min.y), body.max);
        let (inset_x, inset_y, line) = (content.width() * INSET, content.height() * INSET, rect.height() * LINE_HEIGHT);
        let left = content.min.x + inset_x;
        let width = content.width() - 2.0 * inset_x;
        let mut y = content.min.y + inset_y;
        for (share, color) in [(0.8, self.text), (0.55, self.muted), (0.7, self.muted)] {
            painter.rect_filled(Rect::from_min_size(pos2(left, y), vec2(width * share, line)), 0.0, color_of(color));
            y += line * 2.0;
        }
        let button = Rect::from_min_size(pos2(left, content.max.y - inset_y - line * 2.0), vec2(width * 0.45, line * 2.0));
        painter.rect_filled(button, line, color_of(self.accent));
    }
}

/// The resolved colours a theme's thumbnail paints: one set per mode the theme has, light first.
#[derive(Clone, Debug, PartialEq)]
pub struct ThemeThumbnail {
    modes: Vec<Swatches>,
}

impl ThemeThumbnail {
    /// The thumbnail of `theme`: its colours in each mode its variants have, in standard contrast, for all apps.
    pub fn of(theme: &ThemeDef) -> ThemeThumbnail {
        let modes = match theme.variants {
            Variants::Both => vec![Mode::Light, Mode::Dark],
            Variants::LightOnly => vec![Mode::Light],
            Variants::DarkOnly => vec![Mode::Dark],
        };
        ThemeThumbnail { modes: modes.into_iter().map(|mode| Swatches::of(theme, mode)).collect() }
    }

    /// Paints the thumbnail into `rect`: one window per mode, side by side, light at the start.
    pub fn paint(&self, cx: &ContentPainterCx<'_>, rect: Rect) {
        let count = self.modes.len().max(1) as f32;
        let width = rect.width() / count;
        for (at, swatches) in self.modes.iter().enumerate() {
            let min = pos2(rect.min.x + width * at as f32, rect.min.y);
            swatches.paint(cx, Rect::from_min_size(min, vec2(width, rect.height())));
        }
    }
}

/// The thumbnails of a list of themes, each kept while its theme's definition is equal.
#[derive(Clone, Debug, Default)]
pub struct ThemeThumbnails {
    entries: Vec<(ThemeDef, Arc<ThemeThumbnail>)>,
}

impl ThemeThumbnails {
    /// The thumbnails of `themes`; an entry of `previous` whose definition is equal is reused, so only new or changed
    /// themes are resolved.
    pub fn of<'t>(themes: impl IntoIterator<Item = &'t ThemeDef>, previous: &ThemeThumbnails) -> ThemeThumbnails {
        let entries = themes
            .into_iter()
            .map(|theme| {
                let kept = previous.entries.iter().find(|(held, _)| held.id == theme.id && held == theme).map(|(_, thumbnail)| Arc::clone(thumbnail));
                (theme.clone(), kept.unwrap_or_else(|| Arc::new(ThemeThumbnail::of(theme))))
            })
            .collect();
        ThemeThumbnails { entries }
    }

    /// The thumbnail of the theme `id`.
    pub fn get(&self, id: &str) -> Option<&Arc<ThemeThumbnail>> {
        self.entries.iter().find(|(theme, _)| theme.id.as_str() == id).map(|(_, thumbnail)| thumbnail)
    }
}
