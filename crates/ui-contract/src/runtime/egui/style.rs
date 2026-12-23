//! The theme styles' `right_to_left`, colors and font coverage transfer function.

use super::memory;
use crate::style::rgba_color as color;
use craft_theme::{ColorTokens, Contrast, Mode, Rgba, contrast_ratio, ensure_contrast, extreme_ink, over, text_contrast_min};
use egui::epaint::FontColorTransferFunction;
use egui::{Color32, Context, Theme, Ui};
use std::sync::Arc;

/// Turns off egui's own caret blink in `ui`, and hides the caret stroke unless `visible`: the runtime blinks it.
pub(crate) fn set_text_cursor(ui: &mut Ui, visible: bool) {
    ui.visuals_mut().text_cursor.blink = false;
    if !visible {
        ui.visuals_mut().text_cursor.stroke.color = egui::Color32::TRANSPARENT;
    }
}

/// The width of the caret an editable text draws past its last letter: the one value measuring and styling both read.
pub(crate) fn caret_width(ctx: &Context) -> f32 {
    ctx.global_style().visuals.text_cursor.stroke.width
}

/// Paints the selected text of `ui`'s text edits in `ink` on `fill`.
pub(crate) fn set_text_selection(ui: &mut Ui, fill: egui::Color32, ink: egui::Color32) {
    let selection = &mut ui.visuals_mut().selection;
    selection.bg_fill = fill;
    selection.stroke.color = ink;
}

/// Paints the hint of `ui`'s text edits in `color`: egui draws it in the visuals' weak text colour.
pub(crate) fn set_hint_color(ui: &mut Ui, color: egui::Color32) {
    ui.visuals_mut().weak_text_color = Some(color);
}

/// Lets the rect `ui` was given set the height of its text edits: egui raises a text edit to the host's
/// `interact_size` and adds its extra line spacing, which an app's own egui theme sets for its egui widgets.
pub(crate) fn set_text_edit_unfloored(ui: &mut Ui) {
    let spacing = ui.spacing_mut();
    spacing.interact_size.y = 0.0;
    spacing.extra_text_line_spacing = 0.0;
}

/// Disables `ui` without fading it: the contract already inks a disabled part in its disabled colour, so egui's own
/// disabled alpha would dim it a second time.
pub(crate) fn disable_without_fade(ui: &mut Ui) {
    ui.visuals_mut().disabled_alpha = 1.0;
    ui.disable();
}

/// Whether egui considers `ui` enabled.
pub(crate) fn is_enabled(ui: &Ui) -> bool {
    ui.is_enabled()
}

/// Writes the direction into both theme styles and into `root`, whose style was copied before the begin hook ran.
pub(crate) fn set_theme_direction(ctx: &Context, root: &mut Ui, right_to_left: bool) {
    ctx.all_styles_mut(|style| {
        if style.right_to_left != right_to_left {
            style.right_to_left = right_to_left;
        }
    });
    if root.style().right_to_left != right_to_left {
        root.style_mut().right_to_left = right_to_left;
    }
}

/// Whether the framework writes the theme into egui's own style. An app sets it once at its root (`RootEnv::values`);
/// the default leaves egui's style to the app.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, crate::runtime::env::EnvValue, crate::contract::MemoProps)]
#[non_exhaustive]
pub enum EguiStyle {
    /// egui's style is the app's: the framework leaves its theme preference, visuals and fills as the app set them.
    #[default]
    App,
    /// egui's style follows the pass's theme (`set_theme_visuals`): egui shows its style of the theme's mode in every
    /// OS mode, with the theme's panel, window and well fills and its text and outline colors, so an app's own egui
    /// body takes the theme the framework draws in.
    Theme,
}

/// The theme colors egui's own style takes ([`set_theme_visuals`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct ThemeColors {
    /// `surface.panel`: egui's panel fill, which an egui panel and a host's panel background paint.
    panel: Color32,
    /// `surface.raised`: egui's window fill.
    window: Color32,
    /// `surface.sunken`: egui's fill behind text edits and other wells.
    field: Color32,
    /// `text.normal`: labels, and the text and marks of widgets that are not pressed ([`ThemeColors::ink_on`]).
    text: Color32,
    /// `text.muted`: weak text and the hints of text edits.
    weak: Color32,
    /// `accent.text`: links.
    link: Color32,
    /// `status.warn.text`: warnings.
    warn: Color32,
    /// `status.bad.text`: errors.
    error: Color32,
    /// `line.divider`: separators and indentation lines.
    divider: Color32,
    /// `line.border`: the outline of windows and of an open widget.
    border: Color32,
    /// `line.button_edge`: the outline of a widget under the pointer.
    hover_edge: Color32,
    /// The contrast setting the tokens were resolved under: how far `text` has to stand out from a widget's plate.
    contrast: Contrast,
}

impl ThemeColors {
    /// The colors egui's style takes from `tokens`, which were resolved under `contrast`.
    pub(crate) fn new(tokens: &ColorTokens, contrast: Contrast) -> Self {
        ThemeColors {
            panel: color(tokens.surface.panel),
            window: color(tokens.surface.raised),
            field: color(tokens.surface.sunken),
            text: color(tokens.text.normal),
            weak: color(tokens.text.muted),
            link: color(tokens.accent.text),
            warn: color(tokens.status.warn.text),
            error: color(tokens.status.bad.text),
            divider: color(tokens.line.divider),
            border: color(tokens.line.border),
            hover_edge: color(tokens.line.button_edge),
            contrast,
        }
    }

    /// `text` as a widget with the plates of `widget` draws it: moved to the text contrast minimum where it is short of
    /// it on a plate or on the panel or window, which a checkbox's label and a button without a frame stand on. egui has
    /// one ink for all of them, so where no lightness of `text` reaches the minimum on each it is white or black, whichever
    /// has the better worst contrast. Translucent text is measured as it shows on each of them, and one that is short of
    /// the minimum there turns opaque before it moves.
    fn ink_on(&self, widget: &egui::style::WidgetVisuals) -> Color32 {
        let (panel, window) = (Rgba::from(self.panel), Rgba::from(self.window));
        let (button, plate) = (Rgba::from(widget.weak_bg_fill), Rgba::from(widget.bg_fill));
        // A translucent plate shows the surface under it.
        let backgrounds = [panel, window, over(button, panel), over(button, window), over(plate, panel), over(plate, window)];
        let minimum = text_contrast_min(self.contrast);
        let reads = |ink: Rgba| backgrounds.into_iter().all(|background| contrast_ratio(over(ink, background), background) >= minimum);
        let text = Rgba::from(self.text);
        if reads(text) {
            return self.text;
        }
        let ink = backgrounds.into_iter().fold(text.with_alpha(u8::MAX), |ink, background| ensure_contrast(ink, background, minimum));
        color(if reads(ink) { ink } else { extreme_ink(backgrounds) })
    }

    /// Writes the colors into `visuals`. Stroke widths, widget plates and the selection (a fill and the ink on it)
    /// stay egui's, and so does the pressed widget's ink, which egui also draws strong text in: egui's white or black
    /// stands out from `text.normal`, except in a theme whose text is that white or black itself.
    ///
    /// The colors egui draws on the theme's own surfaces are the theme's as they are, also where a standard-contrast
    /// theme pins one below the text minimum. Only the text of [`ThemeColors::ink_on`] moves, for plates the theme does
    /// not set.
    fn write(&self, visuals: &mut egui::Visuals) {
        visuals.panel_fill = self.panel;
        visuals.window_fill = self.window;
        visuals.extreme_bg_color = self.field;
        visuals.weak_text_color = Some(self.weak);
        visuals.hyperlink_color = self.link;
        visuals.warn_fg_color = self.warn;
        visuals.error_fg_color = self.error;
        visuals.window_stroke.color = self.border;
        let widgets = &mut visuals.widgets;
        widgets.noninteractive.fg_stroke.color = self.text;
        for widget in [&mut widgets.inactive, &mut widgets.hovered, &mut widgets.open] {
            widget.fg_stroke.color = self.ink_on(widget);
        }
        widgets.noninteractive.bg_stroke.color = self.divider;
        widgets.hovered.bg_stroke.color = self.hover_edge;
        widgets.open.bg_stroke.color = self.border;
    }
}

/// Makes egui's style follow the pass's theme: egui shows its style of `mode`, and that style's fills, text and outlines
/// are the theme's ([`ThemeColors`]). An app's own egui code and a host's panel background
/// (`primitives::HostStyle::paint_panel`) then take the theme the framework's parts draw in, not egui's dark default.
/// `root`, whose style was copied before the begin hook ran, takes the same visuals.
///
/// egui's theme preference is `mode` on every pass, also where egui shows that mode already: a preference left at
/// `System` would show the other style once the OS changes its mode.
///
/// The colors reach egui's style when they or the mode change, not on every pass: an app that sets egui's visuals of its
/// own after that keeps them until the theme changes again, so what the app shows is what its window reports as its
/// background (`windows::hit`).
pub(crate) fn set_theme_visuals(ctx: &Context, root: &mut Ui, mode: Mode, colors: ThemeColors) {
    let theme = match mode {
        Mode::Light => Theme::Light,
        Mode::Dark => Theme::Dark,
    };
    // `root` was copied from the style egui showed when the pass began.
    let shown = ctx.theme() == theme;
    if ctx.options(|options| options.theme_preference) != theme.into() {
        ctx.set_theme(theme);
    }
    let key = super::memory::unique("craft.theme_visuals");
    let changed = super::memory::peek_copy::<(Theme, ThemeColors)>(ctx, key) != Some((theme, colors));
    if changed {
        super::memory::put(ctx, key, (theme, colors));
        ctx.style_mut_of(theme, |style| colors.write(&mut style.visuals));
    }
    if changed || !shown {
        root.style_mut().visuals = ctx.style_of(theme).visuals.clone();
    }
}

/// Sets the spacing between the children `ui` lays out.
pub(crate) fn set_item_spacing(ui: &mut Ui, gap: egui::Vec2) {
    ui.spacing_mut().item_spacing = gap;
}

/// The egui style `ui` has now, for a framework part that shows an app's own egui code in a `Ui` of its own
/// (`primitives::HostStyle`).
pub(crate) fn style_of(ui: &Ui) -> Arc<egui::Style> {
    Arc::clone(ui.style())
}

/// Gives `ui` the style `style`: an app's own egui style kept by `primitives::HostStyle`, or `ui`'s own back after it.
pub(crate) fn set_style(ui: &mut Ui, style: &Arc<egui::Style>) {
    ui.set_style(Arc::clone(style));
}

/// Each egui theme style's own font coverage transfer function, and the one [`set_text_color_transfer`] last wrote.
#[derive(Clone, Copy)]
struct TextCurves {
    light: FontColorTransferFunction,
    dark: FontColorTransferFunction,
    written: FontColorTransferFunction,
}

/// Matches egui's font coverage transfer function to `mode` across both egui theme styles, so dark-on-light text
/// never renders with the dark-mode curve (or vice versa) when the app's mode differs from the OS's.
///
/// The curve for `mode` is the one the app set on that mode's egui style (egui's default until it sets one): a
/// style whose curve is not the one written here last has been set by the app since, and that curve becomes the
/// style's own.
pub(crate) fn set_text_color_transfer(ctx: &Context, mode: Mode) {
    let id = memory::unique("craft-ui-contract text color transfer");
    let held = |theme: Theme| ctx.style_of(theme).visuals.text_options.color_transfer_function;
    let (light, dark) = (held(Theme::Light), held(Theme::Dark));
    let (own_light, own_dark) = match memory::peek_copy::<TextCurves>(ctx, id) {
        Some(last) => (if light == last.written { last.light } else { light }, if dark == last.written { last.dark } else { dark }),
        None => (light, dark),
    };
    let transfer = match mode {
        Mode::Light => own_light,
        Mode::Dark => own_dark,
    };
    if light != transfer || dark != transfer {
        ctx.all_styles_mut(|style| {
            style.visuals.text_options.color_transfer_function = transfer;
        });
    }
    memory::put(ctx, id, TextCurves { light: own_light, dark: own_dark, written: transfer });
}
