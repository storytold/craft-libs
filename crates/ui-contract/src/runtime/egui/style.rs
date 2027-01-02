//! The theme styles' `right_to_left`, colors and font coverage transfer function.

use super::memory;
use crate::style::rgba_color as color;
use craft_theme::{ColorTokens, Contrast, Mode, Rgba, contrast_ratio, ensure_contrast, extreme_ink, over, text_contrast_min};
use egui::epaint::FontColorTransferFunction;
use egui::{Color32, Context, Event, RawInput, SystemTheme, Theme, ThemePreference, Ui, ViewportCommand};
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

/// A disabled host UI normally multiplies its painter opacity by the disabled alpha.
pub(crate) fn fades_disabled(ui: &Ui) -> bool {
    !ui.is_enabled() && ui.visuals().disabled_alpha() < 1.0 && ui.opacity() < 1.0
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
    /// body takes the theme the framework draws in. The framework sets egui's theme preference then, which egui also gives
    /// the native window as its theme: the theme's mode, or `System` while the root's mode choice is `System` on macOS,
    /// and on Windows under a theme with both modes. egui's system theme is the mode the theme shows there.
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
    /// `text.normal`: labels ([`ThemeColors::label`]), and the text and marks of widgets that are not pressed.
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
    /// The contrast setting the tokens were resolved under: how far text has to stand out from what it is drawn on.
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

    /// `ink` where it reaches the text contrast minimum on each of `backgrounds`, else moved to it. Where the move for one
    /// background takes it below the minimum on another, it is white or black if that reaches the minimum on each, and
    /// `None` if neither does. Translucent ink is measured as it shows on each of them, and one that is short of the
    /// minimum there turns opaque before it moves.
    fn moved(&self, ink: Color32, backgrounds: &[Rgba]) -> Option<Color32> {
        let minimum = text_contrast_min(self.contrast);
        let reads = |ink: Rgba| backgrounds.iter().all(|&background| contrast_ratio(over(ink, background), background) >= minimum);
        if reads(ink.into()) {
            return Some(ink);
        }
        let opaque = Rgba::from(ink).with_alpha(u8::MAX);
        let moved = backgrounds.iter().fold(opaque, |ink, &background| ensure_contrast(ink, background, minimum));
        [moved, extreme_ink(backgrounds.iter().copied())].into_iter().find(|&ink| reads(ink)).map(color)
    }

    /// `ink` as it reads on each of `backgrounds` ([`ThemeColors::moved`]). egui has one ink for all of them, so where
    /// none reads on each it is white or black, whichever has the better worst contrast.
    fn reading(&self, ink: Color32, backgrounds: &[Rgba]) -> Color32 {
        self.moved(ink, backgrounds).unwrap_or_else(|| color(extreme_ink(backgrounds.iter().copied())))
    }

    /// `ink` as it reads on each of `backgrounds` and on the fill of a text edit as well. In a theme where no ink reads on
    /// all of them, the text edit gives way.
    fn reading_in_fields(&self, ink: Color32, backgrounds: &[Rgba]) -> Color32 {
        let with_field: Vec<Rgba> = backgrounds.iter().copied().chain([self.field.into()]).collect();
        self.moved(ink, &with_field).unwrap_or_else(|| self.reading(ink, backgrounds))
    }

    /// What a widget with the plates of `widget` draws its text on: both plates, and the panel and window, which a
    /// checkbox's label and a button without a frame stand on.
    fn behind(&self, widget: &egui::style::WidgetVisuals) -> [Rgba; 6] {
        let (panel, window) = (Rgba::from(self.panel), Rgba::from(self.window));
        let (button, plate) = (Rgba::from(widget.weak_bg_fill), Rgba::from(widget.bg_fill));
        // A translucent plate shows the surface under it.
        [panel, window, over(button, panel), over(button, window), over(plate, panel), over(plate, window)]
    }

    /// The color of a plain label, between `weak` and `strong` text. It is `text` where that reads on the panel and the
    /// window and stands apart from both. In a theme whose text is as good as `strong` (egui's own white or black, which
    /// nothing is stronger than) it is halfway to `weak`. Where `weak` had to move to read and comes near the text or
    /// passes it, it is a quarter of the way from `weak` to `strong`.
    fn label(&self, weak: Color32, strong: Color32) -> Color32 {
        /// Two inks with less contrast than this between them look the same.
        const APART: f64 = 1.1;
        let (panel, window) = (Rgba::from(self.panel), Rgba::from(self.window));
        let shown = |ink: Color32| over(ink.into(), panel);
        let loudness = |ink: Color32| contrast_ratio(shown(ink), panel);
        let text = self.reading(self.text, &[panel, window]);
        let label = if contrast_ratio(shown(text), shown(strong)) < APART {
            text.lerp_to_gamma(weak, 0.5)
        } else if weak != self.weak && loudness(text) < APART * loudness(weak) {
            weak.lerp_to_gamma(strong, 0.25)
        } else {
            return text;
        };
        self.reading(label, &[panel, window])
    }

    /// Writes the colors into `visuals`. Stroke widths, widget plates and the selection (a fill and the ink on it)
    /// stay egui's, and so does the pressed widget's ink, which egui also draws strong text in: egui's white or black.
    ///
    /// Each text color is the theme's where that reaches the text contrast minimum on the panel and the window, and is
    /// moved to the minimum where a standard-contrast theme pins it lower. Weak text and the text of a widget at rest
    /// read on the fill of a text edit too, where egui draws the hint and the text in them. A label also keeps apart
    /// from weak and strong text ([`ThemeColors::label`]).
    fn write(&self, visuals: &mut egui::Visuals) {
        let (panel, window) = (Rgba::from(self.panel), Rgba::from(self.window));
        let weak = self.reading_in_fields(self.weak, &[panel, window]);
        let label = self.label(weak, visuals.strong_text_color());
        visuals.panel_fill = self.panel;
        visuals.window_fill = self.window;
        visuals.extreme_bg_color = self.field;
        visuals.weak_text_color = Some(weak);
        visuals.hyperlink_color = self.reading(self.link, &[panel, window]);
        visuals.warn_fg_color = self.reading(self.warn, &[panel, window]);
        visuals.error_fg_color = self.reading(self.error, &[panel, window]);
        visuals.window_stroke.color = self.border;
        let widgets = &mut visuals.widgets;
        widgets.noninteractive.fg_stroke.color = label;
        widgets.inactive.fg_stroke.color = self.reading_in_fields(self.text, &self.behind(&widgets.inactive));
        for widget in [&mut widgets.hovered, &mut widgets.open] {
            widget.fg_stroke.color = self.reading(self.text, &self.behind(widget));
        }
        widgets.noninteractive.bg_stroke.color = self.divider;
        widgets.hovered.bg_stroke.color = self.hover_edge;
        widgets.open.bg_stroke.color = self.border;
    }
}

/// egui's theme of `mode`.
fn egui_theme(mode: Mode) -> Theme {
    match mode {
        Mode::Light => Theme::Light,
        Mode::Dark => Theme::Dark,
    }
}

/// Makes the pass that takes `input` show egui's style of `mode` under `ThemePreference::System`. The mode the root
/// resolved can differ from the one the integration reports, as a theme can have one mode only. An input hook calls it,
/// as egui reads the value when the pass begins.
pub(crate) fn show_mode_under_system(input: &mut RawInput, mode: Mode) {
    input.system_theme = Some(egui_theme(mode));
}

/// How long after the last report of the OS's mode a Windows window gets its theme again, in seconds. Windows can tell a
/// window of one change several times, and each time the window paints its title bar in the OS's mode, but it reports
/// only the first.
const RESTORE_SECS: f64 = 0.3;

/// Keeps the title bar of one viewport's Windows window in the mode the window was given. The window paints the title
/// bar in the OS's mode when that mode changes, whatever theme it was given, and egui sends the window a theme only when
/// that theme changes.
///
/// A Windows window also paints its title bar in the OS's mode on other changes of the system's settings, which it does
/// not report: nothing restores the title bar then.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct WindowTheme {
    /// egui's theme preference in the viewport's latest pass, which egui gives the window as its theme.
    given: Option<ThemePreference>,
    /// The OS's mode the running frame's input reported last.
    reported: Option<Theme>,
    /// The mode the window may have painted its title bar in, and when the last paint of that change is over.
    painted: Option<(Theme, f64)>,
}

impl WindowTheme {
    /// Notes the mode of the OS that `events` report, from the input hook.
    pub(crate) fn note_report(&mut self, events: &[Event]) {
        let last = events.iter().rev().find_map(|event| if let Event::SystemTheme(os) = event { Some(*os) } else { None });
        self.reported = last.or(self.reported);
    }

    /// The step of the pass at `now` under egui's theme `preference` (`System`: the window has no theme of its own),
    /// `opens` where it is the viewport's first one. Returns when the window is due its theme again.
    ///
    /// egui sends the window a theme that changed itself, at the end of the pass. That is enough in a viewport's first
    /// pass, and where the OS's change is over. Shortly after a report the window can still paint its title bar in the
    /// OS's mode over that theme, so the theme is due again then too.
    pub(crate) fn advance(&mut self, preference: ThemePreference, opens: bool, now: f64) -> Option<f64> {
        let changed = self.given.replace(preference) != Some(preference);
        if let Some(os) = self.reported.take().filter(|_| !opens) {
            self.painted = Some((os, now + RESTORE_SECS));
        }
        let (os, over_at) = self.painted?;
        let wrong = preference != ThemePreference::System && preference != os.into();
        if now >= over_at && (changed || !wrong) {
            self.painted = None;
        }
        (wrong && self.painted.is_some()).then_some(over_at)
    }

    /// The window got its theme again.
    pub(crate) fn restored(&mut self) {
        self.painted = None;
    }
}

/// egui's theme preference, which egui gives each window as its theme at the end of its pass.
pub(crate) fn theme_preference(ctx: &Context) -> ThemePreference {
    ctx.options(|options| options.theme_preference)
}

/// Gives the running viewport's window the theme of `mode`, which egui sent it before. An app that turned egui's window
/// theme off (`Options::sync_window_theme`) keeps its own.
pub(crate) fn send_window_theme(ctx: &Context, mode: Mode) {
    if ctx.options(|options| options.sync_window_theme) {
        let theme = match mode {
            Mode::Light => SystemTheme::Light,
            Mode::Dark => SystemTheme::Dark,
        };
        ctx.send_viewport_cmd(ViewportCommand::SetTheme(theme));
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
/// Where the window follows the OS (`follows_os`) the preference is `System` instead. egui gives the window the
/// preference as its theme, and a macOS window with a theme of its own no longer reports the OS's mode.
/// [`show_mode_under_system`] has egui show `mode` under it. On macOS, a host that reads egui's style before the pass, as
/// eframe's glow backend does for its clear color, reads the OS's style where a theme with one mode shows the other one.
///
/// The colors reach egui's style when they or the mode change, not on every pass: an app that sets egui's visuals of its
/// own after that keeps them until the theme changes again, so what the app shows is what its window reports as its
/// background (`windows::hit`).
pub(crate) fn set_theme_visuals(ctx: &Context, root: &mut Ui, mode: Mode, follows_os: bool, colors: ThemeColors) {
    let theme = egui_theme(mode);
    // `root` was copied from the style egui showed when the pass began.
    let shown = ctx.theme() == theme;
    let preference = if follows_os { ThemePreference::System } else { theme.into() };
    if theme_preference(ctx) != preference {
        ctx.set_theme(preference);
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
