//! The OS's appearance as the host's [`SystemReader`] reports it: the one source the root's `System` choices
//! resolve from.

use crate::runtime::egui::memory::Service;
use craft_platform::appearance::{CaretBlink, SystemReader, Theme};
use craft_theme::SystemAppearance;
use egui::{Context, Event};

/// The context's reader, from install on; a context without the runtime reads no answers.
pub(crate) struct Source(SystemReader, Window);

impl Default for Source {
    fn default() -> Self {
        Source(SystemReader::unwatched(), Window::default())
    }
}

/// The root window's scale as the text size it carries leaves it (see [`text_in_window`]).
#[derive(Clone, Copy, Debug, Default)]
struct Window {
    /// The root window is on X11, as the install's shell reports it.
    x11: bool,
    /// What the window's scale is apart from text, learnt when the window's scale and the reader last agreed.
    base: Option<f64>,
    /// Another whole base the window's scale has looked like, and since when (input time, seconds).
    candidate: Option<(f64, f64)>,
}

/// How long the window's scale may disagree with the system's text size before the disagreement is taken for a new
/// display scale, in seconds: well past the time a reader takes to hear of a change of the text size.
const SETTLE_SECS: f64 = 10.0;

/// The interface scale a frame shows under `root`'s choice, and the zoom over the window's native pixels per point
/// that shows it: the zoom leaves out the text size the window's scale already carries (`native`, the window's
/// native pixels per point, at input time `now`), but not under `ScaleChoice::OverWindow`. What the window's scale
/// carries is followed under every choice, so a change of choice shows at once. The reader is read once, here, for
/// the frame.
pub(crate) fn interface_zoom(ctx: &Context, root: &super::RootEnv, native: Option<f32>, now: f64) -> (f32, f32) {
    Service::<Source>::run(ctx, |Source(reader, window)| {
        let reading = reader.text_scale().map(f64::from).filter(|scale| scale.is_finite() && *scale > 0.0);
        // What the window's scale carries, and the text size a following interface shows.
        let (carried, text) = match reading.filter(|_| window.x11 && reader.text_in_window()) {
            Some(reading) => {
                let carried = text_in_window(native, reading, now, window);
                (carried, carried)
            }
            None => {
                window.candidate = None;
                (1.0, reading.unwrap_or(1.0))
            }
        };
        let set = f64::from(root.scale.0);
        let (scale, zoom) = match root.scale_choice {
            super::ScaleChoice::System => {
                let scale = text.clamp(0.5, 2.5);
                (scale, scale / carried)
            }
            super::ScaleChoice::Set => (set, set / carried),
            super::ScaleChoice::OverWindow => (set, set),
        };
        // The settle ends without waiting for input. A scale over the window's own shows nothing of it.
        if let Some((_, since)) = window.candidate.filter(|_| root.scale_choice != super::ScaleChoice::OverWindow) {
            crate::runtime::egui::repaint::request_after(ctx, egui::ViewportId::ROOT, since + SETTLE_SECS - now);
        }
        (scale as f32, zoom as f32)
    })
}

/// The text size the window's own scale carries this frame, where the window system puts it there: `reading` is
/// what the system's settings say, `native` the window's scale and `now` the input time. The two hear of a change
/// apart (the window from the window system at once, the reader later), so the window's scale is what is drawn at:
/// what it has over its scale apart from text. That base is a whole number on these desktops, learnt when the two
/// agree. While they disagree it is kept, even where the window's scale is another whole multiple of the reading (the
/// text size doubled, the reader not told yet), until the disagreement has lasted [`SETTLE_SECS`]: then it is the
/// display's scale that changed.
fn text_in_window(native: Option<f32>, reading: f64, now: f64, window: &mut Window) -> f64 {
    let Some(native) = native.map(f64::from).filter(|native| native.is_finite() && *native > 0.0) else {
        window.candidate = None;
        return reading;
    };
    let whole = native / reading;
    let integral = whole.round() >= 1.0 && (whole - whole.round()).abs() < 0.02;
    match window.base {
        Some(base) if (whole - base).abs() < 0.02 => {
            window.candidate = None;
            reading
        }
        Some(base) if !integral => {
            window.candidate = None;
            native / base
        }
        Some(base) => {
            let candidate = whole.round();
            // Timed from when this base first showed: another one starts the wait again.
            let since = match window.candidate {
                Some((seen, since)) if seen == candidate => since,
                _ => now,
            };
            window.candidate = Some((candidate, since));
            if now - since >= SETTLE_SECS {
                (window.base, window.candidate) = (Some(candidate), None);
                reading
            } else {
                native / base
            }
        }
        None if integral => {
            window.base = Some(whole.round());
            reading
        }
        None => reading,
    }
}

/// The OS's appearance now, and the generation that rises each time it changes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct SystemState {
    /// Light or dark, contrast and reduced motion; `None` where the OS gave no answer.
    pub appearance: SystemAppearance,
    /// Rises on each change of the reading. A resolve made from the reading (a library theme, say) runs again
    /// when it moved.
    pub generation: u64,
}

/// What the OS reports on `ctx` now: the host's reader (`InstallSpec::system`), with the colour scheme egui's
/// integration reports (`Event::SystemTheme`) where the reader's own watcher has none.
pub fn system_appearance(ctx: &Context) -> SystemState {
    Service::<Source>::run(ctx, |source| {
        // Generation first: a change landing between the two reads then shows again at the next read.
        let generation = source.0.generation();
        SystemState { appearance: source.0.read().into(), generation }
    })
}

/// The desktop text scale from the installed [`SystemReader`], `None` where the OS gives none.
pub fn system_text_scale(ctx: &Context) -> Option<f32> {
    Service::<Source>::run(ctx, |source| source.0.text_scale())
}

/// How the installed [`SystemReader`] says a text caret blinks; the default blink where the OS gives none.
pub(crate) fn caret_blink(ctx: &Context) -> CaretBlink {
    Service::<Source>::run(ctx, |source| source.0.caret_blink()).unwrap_or_default()
}

/// Tells the reader whether the app is active. A focus gain after all windows were unfocused triggers a fresh read.
pub(crate) fn set_active(ctx: &Context, active: bool) {
    // PLAN: assumed SystemReader::set_active(&self, bool) (pdf-shell-w3)
    Service::<Source>::run(ctx, |source| source.0.set_active(active));
}

/// Installs `reader`; `x11` is whether the root window is on X11, where the window's scale can carry the text size.
pub(crate) fn install(ctx: &Context, reader: SystemReader, x11: bool) {
    Service::<Source>::run(ctx, |source| *source = Source(reader, Window { x11, ..Window::default() }));
}

/// The input hook's step: the integration's colour scheme reaches the reader before the pass reads it.
pub(crate) fn input_hook(ctx: &Context, events: &[Event]) {
    let mut themes = events.iter().filter_map(|event| if let Event::SystemTheme(theme) = event { Some(*theme) } else { None }).peekable();
    if themes.peek().is_none() {
        return;
    }
    Service::<Source>::run(ctx, |source| {
        for theme in themes {
            source.0.report_theme(if theme == egui::Theme::Dark { Theme::Dark } else { Theme::Light });
        }
    });
}

/// Reports the colour scheme `dark` as the OS's through the host's reader alone, as a desktop source would,
/// without an `Event::SystemTheme` from the integration.
#[cfg(feature = "testing")]
pub(crate) fn report_theme(ctx: &Context, dark: bool) {
    Service::<Source>::run(ctx, |source| source.0.report_theme(if dark { Theme::Dark } else { Theme::Light }));
}

/// Reports `scale` as the OS's text scale (`None`: no scaling), as a desktop source would.
#[cfg(feature = "testing")]
pub(crate) fn report_text_scale(ctx: &Context, scale: Option<f32>) {
    Service::<Source>::run(ctx, |source| source.0.report_text_scale(scale));
}

/// Reports `blink` as the OS's caret blink (`None`: no setting), as a desktop source would.
#[cfg(feature = "testing")]
pub(crate) fn report_caret_blink(ctx: &Context, blink: Option<CaretBlink>) {
    Service::<Source>::run(ctx, |source| source.0.report_caret_blink(blink));
}

#[cfg(feature = "testing")]
pub(crate) fn activation_count(ctx: &Context) -> u64 {
    Service::<Source>::run(ctx, |source| source.0.activation_count())
}

/// Reports whether an X11 window's scale carries the text scale, as GNOME's and Cinnamon's settings daemons do.
#[cfg(feature = "testing")]
pub(crate) fn report_text_in_window(ctx: &Context, carried: bool) {
    Service::<Source>::run(ctx, |source| source.0.report_text_in_window(carried));
}

/// Reports `reduced` as the OS's reduced-motion preference, as a desktop source would.
#[cfg(feature = "testing")]
pub(crate) fn report_reduced_motion(ctx: &Context, reduced: bool) {
    Service::<Source>::run(ctx, |source| source.0.report_reduced_motion(reduced));
}

/// Reports `contrast` as the OS's, as a desktop source would.
#[cfg(feature = "testing")]
pub(crate) fn report_contrast(ctx: &Context, contrast: craft_theme::Contrast) {
    use craft_platform::appearance::Contrast;
    let contrast = if contrast == craft_theme::Contrast::High { Contrast::High } else { Contrast::Standard };
    Service::<Source>::run(ctx, |source| source.0.report_contrast(contrast));
}
