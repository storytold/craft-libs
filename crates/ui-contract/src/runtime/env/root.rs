//! RootEnv, the app's root values each frame, and their resolved form.

use super::app_values::AppValues;
use super::values::{AltCodeKeys, AltCodePages, Scale, ScaleChoice, WheelSpeed};
use crate::runtime::egui::memory::Service;
use crate::runtime::focus::{DialogFocus, TabReach};
use crate::style::{AddedIcons, AppIconSets, IconPacks};
use craft_behavior::MotionMode;
use craft_i18n::CalendarDate;
use craft_i18n::Direction;
use craft_theme::{
    AppSizes, Appearance, ComponentSet, Contrast, ContrastChoice, Mode, ModeChoice, MotionChoice, Size, SystemAppearance, TextSize, ThemeDef,
    ThemeId, Variants,
};
use egui::Context;
use std::sync::{Arc, LazyLock};

/// The app's root values each frame.
#[derive(Clone)]
#[non_exhaustive]
pub struct RootEnv {
    /// The app's `sizes.json`.
    pub sizes: Arc<AppSizes>,
    /// The text-size step.
    pub text_size: TextSize,
    /// The layout direction.
    pub direction: Direction,
    /// The motion choice; `System` follows the OS where it reports a preference, else full motion.
    pub motion: MotionChoice,
    /// Optional asymmetric control feedback. Omitting it keeps the theme timings.
    /// With a profile, reduced and off motion skip control feedback, disclosure transitions
    /// and popup fades. Closing tabs and modal nudges still use the theme's motion policy.
    pub control_motion: Option<&'static crate::runtime::motion::ControlMotion>,
    /// Light, dark, or the OS's mode.
    pub mode: ModeChoice,
    /// Standard, high, or the OS's contrast.
    pub contrast: ContrastChoice,
    /// The density preset.
    pub density: Size,
    /// The interface scale over the native pixels per point. Under [`ScaleChoice::System`] the runtime sets it each
    /// frame to the scale it follows, so a pass reads the scale it is drawn at.
    pub scale: Scale,
    /// Whether the interface scale is `scale`, over the display's scale or the window's, or follows the OS's text scale.
    pub scale_choice: ScaleChoice,
    /// Whether Tab reaches every control.
    pub tab_all_controls: bool,
    /// Whether a bare Tab toggles the window's chrome in place of moving focus where the key stage's gate allows it.
    pub tab_toggles_chrome: bool,
    /// Whether Escape in a focused text field also takes the focus from it, with or without typing to revert, so the
    /// next keys go to the window. A clearing field (a search box) still clears its text first. In a dialog whose Escape
    /// closes it, modal or modeless, the field keeps the focus, and an Escape it does not take for its typing closes
    /// the dialog.
    pub escape_leaves_fields: bool,
    /// Whether held shortcuts repeat by default in viewports without a `CommandInput::shortcut_repeats` override.
    ///
    /// When true, a held key can run the command its chord binds again (`FirePhase::Repeat`), as a held Cmd+= keeps
    /// zooming in. The default is false. A non-empty viewport override can enable repeats for its listed commands
    /// even when this is false, and an empty override disables repeats in that viewport. A key with a hold binding,
    /// and a key held down while a modal layer opened or closed, repeat nothing.
    pub shortcuts_repeat: bool,
    /// Which Tab stops a dialog's Tab order visits.
    pub dialog_tab: TabReach,
    /// Where a dialog with the default first focus puts the focus when it opens: its first field, or nothing
    /// ([`DialogFocus`]). A dialog that asks for its field (`Initial::Field`) takes it either way.
    pub dialog_focus: DialogFocus,
    /// Whether the canvas surround shows the theme's pattern.
    pub canvas_pattern: bool,
    /// Whether painted cursor images scale with the interface zoom.
    pub cursor_follows_zoom: bool,
    /// Whether tooltips show.
    pub tooltips: bool,
    /// The theme the tokens resolve from; an id no built-in theme has resolves to the suite default.
    /// Private with `theme_def`, so the two change together.
    pub(super) theme: ThemeId,
    /// The definition of `theme` when it is a library theme: no built-in has its id, so the tokens resolve from this.
    /// Set only with `theme`, by `library_theme`; `theme(id)` clears it.
    pub(super) theme_def: Option<Arc<ThemeDef>>,
    /// The user's accent over the theme (`ThemeDef::with_accents`); `None` keeps the theme's own.
    pub(super) accent: Option<craft_theme::AccentSeeds>,
    /// The library icon packs a theme may name, here and in every theme scope under the root. Private, so it changes
    /// only through its setter, which keeps the held `Arc` the token cache compares by.
    pub(super) icon_packs: Arc<IconPacks>,
    /// The library app-icon sets a theme may name, here and in every theme scope under the root. Private, so it changes
    /// only through its setter, which keeps the held `Arc` the token cache compares by.
    pub(super) app_icon_sets: Arc<AppIconSets>,
    /// The icons the app added while it runs, drawn here and in every theme scope under the root.
    pub(super) added_icons: Arc<AddedIcons>,
    /// Root app values.
    pub values: AppValues,
    /// Today's date in the host's time zone; the runtime reads no wall clock.
    pub today: Option<CalendarDate>,
    /// This frame's wheel speed.
    pub wheel: WheelSpeed,
    /// Sends the wheel to a focused field only while the pointer is over that field.
    pub pointer_scoped_field_wheel: bool,
    /// The code pages that decode Alt+numpad codes.
    pub alt_codes: AltCodePages,
    /// The digits that start an Alt code on Windows and Linux: all of them by default, since egui reports keypad and
    /// top-row digits as the same keys. `AltCodeKeys::Keypad` keeps the top-row Alt+digits for the app's shortcuts.
    pub alt_code_keys: AltCodeKeys,
    /// On Windows and Linux, a Ctrl+wheel in fractions of a notch (a point-unit one on Linux) is a touchpad pinch
    /// and arrives as `egui::Event::Zoom`: Windows hands a precision touchpad's pinch to apps only that way, and some
    /// Wayland stacks do too. On by default. Off, it stays a wheel event with Ctrl held, for an app whose Ctrl+wheel
    /// does something else or zooms at its own rate (Zoom with Trackpad Pinch off). Whole notches stay wheel events
    /// either way; macOS sends a pinch as its own event.
    pub ctrl_wheel_pinch: bool,
}

impl Default for RootEnv {
    fn default() -> Self {
        // The runtime keys token and hit-size caches by the allocation's identity.
        static DEFAULT_SIZES: LazyLock<Arc<AppSizes>> = LazyLock::new(|| Arc::new(AppSizes::default()));

        RootEnv {
            sizes: Arc::clone(&DEFAULT_SIZES),
            text_size: TextSize::default(),
            direction: Direction::Ltr,
            motion: MotionChoice::Full,
            control_motion: None,
            mode: ModeChoice::Light,
            contrast: ContrastChoice::Standard,
            density: Size::default(),
            scale: Scale::default(),
            scale_choice: ScaleChoice::Set,
            tab_all_controls: true,
            tab_toggles_chrome: false,
            escape_leaves_fields: false,
            shortcuts_repeat: false,
            dialog_tab: TabReach::Root,
            dialog_focus: DialogFocus::FirstField,
            canvas_pattern: true,
            cursor_follows_zoom: true,
            tooltips: true,
            theme: ThemeId::suite_default(),
            theme_def: None,
            accent: None,
            icon_packs: Arc::default(),
            app_icon_sets: Arc::default(),
            added_icons: Arc::default(),
            values: AppValues::default(),
            today: None,
            wheel: WheelSpeed::default(),
            pointer_scoped_field_wheel: false,
            alt_codes: AltCodePages::default(),
            alt_code_keys: AltCodeKeys::default(),
            ctrl_wheel_pinch: true,
        }
    }
}

impl RootEnv {
    /// The default root of `ctx`, built once so its sizes keep one identity for the token cache.
    pub(crate) fn fallback(ctx: &Context) -> RootEnv {
        #[derive(Default)]
        struct Fallback(Option<RootEnv>);
        Service::<Fallback>::run(ctx, |fallback| fallback.0.get_or_insert_with(RootEnv::default).clone())
    }

    /// A root with every value at its default.
    pub fn new() -> Self {
        Self::default()
    }

    /// Sets the interface scale ([`ScaleChoice::Set`]).
    pub fn scale(mut self, scale: Scale) -> Self {
        self.scale = scale;
        self.scale_choice = ScaleChoice::Set;
        self
    }

    /// Sets the interface scale over the window's own scale ([`ScaleChoice::OverWindow`]): the zoom is `scale` whatever
    /// the window's scale carries. In an X11 window under GNOME or Cinnamon the interface then grows with the desktop's
    /// text size, as it does under a host with no [`SystemReader`](super::SystemReader), where [`RootEnv::scale`] takes
    /// the text size out. The two agree everywhere else.
    pub fn scale_over_window(mut self, scale: Scale) -> Self {
        self.scale = scale;
        self.scale_choice = ScaleChoice::OverWindow;
        self
    }

    /// Makes the interface scale follow the OS's text scale ([`ScaleChoice::System`]): the desktop's text size within
    /// 50–250%, 100% where the OS gives none.
    ///
    /// This choice and [`RootEnv::scale`] count the text size once where the window's own scale already carries it (an
    /// X11 window under GNOME or Cinnamon, whose settings daemon turns the text size into the window's DPI): the zoom
    /// is what the window's scale lacks, so a set 100% stays 100% of the display while the text size is larger. While
    /// the window's scale and the system's text size disagree, a new display scale is taken only once the disagreement
    /// has lasted ten seconds; before that it is the text size the reader has not heard of yet.
    pub fn system_scale(mut self) -> Self {
        self.scale_choice = ScaleChoice::System;
        self
    }

    /// Sets the layout direction.
    pub fn direction(mut self, direction: Direction) -> Self {
        self.direction = direction;
        self
    }

    /// Sets the motion choice from a motion mode.
    pub fn motion(mut self, motion: MotionMode) -> Self {
        self.motion = match motion {
            MotionMode::Off => MotionChoice::Off,
            MotionMode::Reduced => MotionChoice::Reduced,
            _ => MotionChoice::Full,
        };
        self
    }

    /// Sets the mode choice.
    pub fn mode(mut self, mode: impl Into<ModeChoice>) -> Self {
        self.mode = mode.into();
        self
    }

    /// Sets the theme.
    pub fn theme(mut self, theme: ThemeId) -> Self {
        self.set_theme(theme);
        self
    }

    /// Sets the theme in place.
    pub fn set_theme(&mut self, theme: ThemeId) {
        self.theme = theme;
        self.theme_def = None;
    }

    /// The theme the tokens resolve from.
    pub fn theme_id(&self) -> &ThemeId {
        &self.theme
    }

    /// Sets a library theme: `def` is the theme and its id the root's theme.
    pub fn library_theme(mut self, def: Arc<ThemeDef>) -> Self {
        self.set_library_theme(def);
        self
    }

    /// Sets a library theme in place: `def` is the theme and its id the root's theme. The root keeps its value when
    /// it already holds this very `def`, so a repeat costs its readers nothing.
    pub fn set_library_theme(&mut self, def: Arc<ThemeDef>) {
        if self.theme_def.as_ref().is_some_and(|held| Arc::ptr_eq(held, &def)) {
            return;
        }
        self.theme = def.id.clone();
        self.theme_def = Some(def);
    }

    /// Sets the library icon packs a theme may name ([`IconPacks::follow`] builds them from what the host loaded).
    pub fn icon_packs(mut self, packs: Arc<IconPacks>) -> Self {
        self.icon_packs = packs;
        self
    }

    /// Sets the library icon packs in place. The root keeps its value when it already holds this very `packs`, so a
    /// repeat costs its readers nothing.
    pub fn set_icon_packs(&mut self, packs: &Arc<IconPacks>) {
        if !Arc::ptr_eq(&self.icon_packs, packs) {
            self.icon_packs = Arc::clone(packs);
        }
    }

    /// The library icon packs a theme may name.
    pub fn loaded_icon_packs(&self) -> &Arc<IconPacks> {
        &self.icon_packs
    }

    /// Sets the library app-icon sets a theme may name ([`AppIconSets::follow`] builds them from what the host loaded).
    pub fn app_icon_sets(mut self, sets: Arc<AppIconSets>) -> Self {
        self.app_icon_sets = sets;
        self
    }

    /// Sets the library app-icon sets in place. The root keeps its value when it already holds this very `sets`, so a
    /// repeat costs its readers nothing.
    pub fn set_app_icon_sets(&mut self, sets: &Arc<AppIconSets>) {
        if !Arc::ptr_eq(&self.app_icon_sets, sets) {
            self.app_icon_sets = Arc::clone(sets);
        }
    }

    /// Sets the icons the app added while it runs, such as those its plug-ins bring; see [`AddedIcons`]. A set with other
    /// content resolves the tokens again, so every view that shows an icon draws the new one.
    pub fn added_icons(mut self, icons: Arc<AddedIcons>) -> Self {
        self.added_icons = icons;
        self
    }

    /// Sets the added icons in place. A set of the same content costs its readers nothing.
    pub fn set_added_icons(&mut self, icons: &Arc<AddedIcons>) {
        if !Arc::ptr_eq(&self.added_icons, icons) {
            self.added_icons = Arc::clone(icons);
        }
    }

    /// The icons the app added while it runs.
    pub fn loaded_added_icons(&self) -> &Arc<AddedIcons> {
        &self.added_icons
    }

    /// The library app-icon sets a theme may name.
    pub fn loaded_app_icon_sets(&self) -> &Arc<AppIconSets> {
        &self.app_icon_sets
    }

    /// Overrides `seeds.accent` of whichever theme resolves, built-in or library, in both modes; the accent ramp derives
    /// from the seed, and the theme's fixed accent colours give way to it ([`ThemeDef::with_accent`]). `None` keeps the
    /// theme's own.
    pub fn accent(self, seed: Option<craft_theme::Rgba>) -> Self {
        self.accents(seed.map(craft_theme::AccentSeeds::same))
    }

    /// Overrides the accent of whichever theme resolves with one seed per mode: an accent family with a deeper shade for
    /// light panels and a brighter one for dark ones ([`ThemeDef::with_accents`]). `None` keeps the theme's own.
    pub fn accents(mut self, seeds: Option<craft_theme::AccentSeeds>) -> Self {
        self.accent = seeds;
        self
    }

    /// What the choices resolve to on `ctx`'s pass: the one place `System` is replaced by the OS's answer, as
    /// [`system_appearance`](super::system_appearance) reads it. A value the OS reports none for resolves to light,
    /// standard contrast and full motion.
    pub fn resolved(&self, ctx: &Context) -> ResolvedRoot {
        self.resolved_for(super::system_appearance(ctx).appearance)
    }

    /// The mode the root's theme actually shows on `ctx`: the resolved mode clamped to the theme's supported
    /// variants (for example, `Mode::Light` for a light-only theme even when dark mode is requested).
    pub(crate) fn effective_mode(&self, ctx: &Context) -> Mode {
        self.variants().mode_for(self.resolved(ctx).mode)
    }

    /// Whether the theme shows the OS's mode whichever it is: the mode choice is `System` and the theme has both modes.
    pub(crate) fn shows_system_mode(&self) -> bool {
        self.mode == ModeChoice::System && self.variants() == Variants::Both
    }

    /// The modes the root's theme has.
    fn variants(&self) -> Variants {
        if let Some(def) = &self.theme_def {
            return def.variants;
        }
        let themes = craft_theme::builtins();
        let theme = [self.theme.as_str(), craft_theme::SUITE_DEFAULT]
            .into_iter()
            .find_map(|id| themes.iter().find(|theme| theme.id.as_str() == id))
            .unwrap_or(&themes[0]);
        theme.variants
    }

    /// What the choices resolve to when the OS reports `system`.
    pub fn resolved_for(&self, system: SystemAppearance) -> ResolvedRoot {
        let mode = match self.mode {
            ModeChoice::Light => Mode::Light,
            ModeChoice::Dark => Mode::Dark,
            ModeChoice::System => system.mode.unwrap_or(Mode::Light),
        };
        let contrast = match self.contrast {
            ContrastChoice::Standard => Contrast::Standard,
            ContrastChoice::High => Contrast::High,
            ContrastChoice::System => system.contrast.unwrap_or_default(),
        };
        let motion = match self.motion {
            MotionChoice::Off => MotionMode::Off,
            choice if choice.reduced(system.reduced_motion) => MotionMode::Reduced,
            _ => MotionMode::Full,
        };
        ResolvedRoot { mode, contrast, motion }
    }

    /// The appearance the root's tokens resolve under on `ctx`: the mode, contrast, density and text size.
    pub fn appearance(&self, ctx: &Context) -> Appearance {
        let resolved = self.resolved(ctx);
        Appearance {
            mode: resolved.mode,
            contrast: resolved.contrast,
            size: self.density,
            text_size: self.text_size,
            reduced_motion: resolved.motion != MotionMode::Full,
        }
    }

    /// Sets the contrast choice.
    pub fn contrast(mut self, contrast: impl Into<ContrastChoice>) -> Self {
        self.contrast = contrast.into();
        self
    }

    /// Sets whether painted pointers grow with the interface zoom (the Scale Cursor Proportional to UI preference).
    /// Off, they keep the size they have at zoom 1; a brush tip follows the canvas either way. On by default.
    pub fn cursor_follows_zoom(mut self, on: bool) -> Self {
        self.cursor_follows_zoom = on;
        self
    }

    /// Sets whether tooltips show (the Show Tool Tips preference). On by default.
    pub fn tooltips(mut self, on: bool) -> Self {
        self.tooltips = on;
        self
    }

    /// Sets the density preset.
    pub fn density(mut self, density: Size) -> Self {
        self.density = density;
        self
    }

    /// Sets the component set (`Selection::set`): a root app value, so a container can set another for its subtree.
    pub fn set(mut self, set: ComponentSet) -> Self {
        self.values.set(set);
        self
    }

    /// The component set the root's values carry.
    pub fn component_set(&self) -> ComponentSet {
        self.values.get::<ComponentSet>()
    }

    /// Sets today's date, as the host's clock and time zone give it.
    pub fn today(mut self, date: CalendarDate) -> Self {
        self.today = Some(date);
        self
    }

    /// Sets this frame's wheel speed.
    pub fn wheel_speed(mut self, speed: WheelSpeed) -> Self {
        self.wheel = speed;
        self
    }

    /// Sends the wheel to a focused field only while the pointer is over it when enabled.
    pub fn pointer_scoped_field_wheel(mut self, enabled: bool) -> Self {
        self.pointer_scoped_field_wheel = enabled;
        self
    }

    /// Sets the code pages that decode Alt+numpad codes.
    pub fn alt_code_pages(mut self, pages: AltCodePages) -> Self {
        self.alt_codes = pages;
        self
    }

    /// Sets the digits that start an Alt code (`alt_code_keys`).
    pub fn alt_code_keys(mut self, keys: AltCodeKeys) -> Self {
        self.alt_code_keys = keys;
        self
    }

    /// Sets whether a fractional Ctrl+wheel arrives as a pinch (`ctrl_wheel_pinch`).
    pub fn ctrl_wheel_pinch(mut self, pinch: bool) -> Self {
        self.ctrl_wheel_pinch = pinch;
        self
    }
}

/// The mode, contrast and motion of a pass, with `System` resolved.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct ResolvedRoot {
    /// Light or dark.
    pub mode: Mode,
    /// Standard or high contrast.
    pub contrast: Contrast,
    /// The motion mode, before egui's animation time lowers it.
    pub motion: MotionMode,
}
