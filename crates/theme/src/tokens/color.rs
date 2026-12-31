//! Colour tokens: the per-role colour sets, and the ColorTokens table.

use crate::color::Rgba;

/// One value per status: good, warn, bad, info.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, craft_ui_macros::PlainData)]
pub struct Status<T> {
    /// Success, valid input.
    pub good: T,
    /// Caution, unsaved or risky state.
    pub warn: T,
    /// Errors and destructive actions.
    pub bad: T,
    /// Neutral information.
    pub info: T,
}

impl<T> Status<T> {
    /// The value for `kind`.
    pub fn get(&self, kind: StatusKind) -> &T {
        match kind {
            StatusKind::Good => &self.good,
            StatusKind::Warn => &self.warn,
            StatusKind::Bad => &self.bad,
            StatusKind::Info => &self.info,
        }
    }

    /// Applies `f` to each value.
    pub fn map<U>(&self, mut f: impl FnMut(&T) -> U) -> Status<U> {
        Status { good: f(&self.good), warn: f(&self.warn), bad: f(&self.bad), info: f(&self.info) }
    }
}

/// Names one of the four statuses.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum StatusKind {
    /// Success, valid input.
    Good,
    /// Caution, unsaved or risky state.
    Warn,
    /// Errors and destructive actions.
    Bad,
    /// Neutral information.
    Info,
}

/// Window and container backgrounds.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct SurfaceColors {
    /// The window background.
    pub background: Rgba,
    /// Around the document on a canvas; follows `background` unless pinned.
    pub canvas: Rgba,
    /// The dots or grid an app may draw on the canvas outside the document. Equal to `canvas` (no
    /// pattern) unless the theme sets it.
    pub canvas_pattern: Rgba,
    /// A full-window page with no document open (a start page); follows `canvas` unless pinned.
    pub page: Rgba,
    /// Panels, bars and rails.
    pub panel: Rgba,
    /// Window chrome: title bars, toolbars, option bars, rulers and scrollbar tracks; follows
    /// `panel` unless pinned.
    pub chrome: Rgba,
    /// The bar across a window's top: the title bar with its menus. Follows `chrome` unless pinned, as the three
    /// bars below do.
    pub menu_bar: Rgba,
    /// The bar of the current tool's settings. Follows `chrome` unless pinned.
    pub options_bar: Rgba,
    /// The bar or column of tools. Follows `chrome` unless pinned.
    pub tool_bar: Rgba,
    /// The bar across a window's bottom. Follows `chrome` unless pinned.
    pub status_bar: Rgba,
    /// The backdrop of a time lane, behind the clips and keys laid out along it: a timeline's tracks, the keyframe
    /// lanes beside property rows. Follows `panel` unless pinned.
    pub lane: Rgba,
    /// The strip a dialog's title stands on (a flat dialog header), a step lighter than the dialog's own surface.
    /// Follows `raised` unless pinned.
    pub title: Rgba,
    /// Cards and raised plates on a panel: preference and form cards, revision and comment cards, mixer strips, key
    /// caps, graph nodes, tile cards and raised segments. Popups, menus and dialogs fill with `surface.panel`.
    pub raised: Rgba,
    /// Fields and wells.
    pub sunken: Rgba,
    /// An unlit display or empty media preview. Black in both modes unless pinned.
    pub screen: Rgba,
    /// The resting fill of a filled control (`Emphasis::Filled`): a neutral tile with no edge. Follows
    /// `state.hover` unless pinned.
    pub control: Rgba,
    /// The fill of a primary button (`Emphasis::Primary`), the action a dialog or page leads with, under
    /// `text.on_primary`. Follows `accent.fill`, its pins included, unless pinned.
    pub primary: Rgba,
    /// `surface.primary` under the pointer: moved away from `text.on_primary` as `accent.fill_hover` moves from
    /// `accent.fill`.
    pub primary_hover: Rgba,
    /// `surface.primary` while pressed: moved away from `text.on_primary` as `accent.fill_pressed` moves from
    /// `accent.fill`.
    pub primary_pressed: Rgba,
    /// A disabled primary button's fill: `surface.primary` dimmed towards `state.disabled_fill`, as a disabled solid
    /// variant's fill dims, so the button keeps its shape.
    pub primary_disabled: Rgba,
    /// The face of a knob that rides on a track: slider and switch thumbs. Light in both modes.
    pub knob: Rgba,
    /// Translucent cover behind modal surfaces.
    pub scrim: Rgba,
    /// The surface that stands out from the others by being the opposite of them: light on a dark theme, dark on a
    /// light one. Toasts sit on it, with `text.on_inverse` on top.
    pub inverse: Rgba,
    /// The colour of every cast shadow (popups, menus, dialogs, floating windows, toasts,
    /// tooltips): black at the theme's alpha, as PhotoCraft's `Tokens::shadow`. Each use keeps its
    /// own offset and blur (`elevation.*`).
    pub shadow: Rgba,
}

/// Text and glyph colours.
///
/// Neutral inks (white, black and greys) live here, whatever fill they stand on: `text.on_accent_fill`,
/// `text.on_primary`, `text.on_status`. An ink in a family's own hue lives in that family (`accent.on_soft`,
/// `status.<s>.on_neutral`). Every fill that carries text names its text pair.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct TextColors {
    /// Body text.
    pub normal: Rgba,
    /// Secondary text.
    pub muted: Rgba,
    /// Placeholders and hints; still held to the text minimum.
    pub faint: Rgba,
    /// Disabled text; exempt from contrast minimums at standard contrast, held to 4.5:1 at high contrast.
    pub disabled: Rgba,
    /// The check, dash and dot marks on `accent.indicator`, `accent.indicator_hover` and `accent.indicator_pressed`:
    /// white or black, whichever reads better, unless pinned. No text stands on the indicator accent, so the marks are
    /// held to the non-text minimum (3:1, 4.5:1 in high contrast), and an unpinned hover or pressed shade the pinned
    /// marks miss darkens or lightens until they reach it.
    pub on_accent_indicator: Rgba,
    /// Text on `accent.fill`, `accent.fill_hover` and `accent.fill_pressed`, held to the text minimum: white unless
    /// pinned.
    pub on_accent_fill: Rgba,
    /// Text and marks over a picture, a scrim or a data-coloured body (a timeline clip, a scope): white in every theme
    /// and mode, as what lies under it is the user's content, not the theme's.
    pub on_picture: Rgba,
    /// Text on `surface.primary` and its hover and pressed fills. Follows `text.on_accent_fill`, its pins included, unless
    /// pinned.
    pub on_primary: Rgba,
    /// Text on every `status.<s>.solid`, `solid_hover` and `solid_pressed`.
    pub on_status: Rgba,
    /// Text on `state.selected` and `state.selected_hover`.
    pub on_selected: Rgba,
    /// Text on `surface.inverse`.
    pub on_inverse: Rgba,
}

/// Lines and outlines.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct LineColors {
    /// Decorative separators.
    pub divider: Rgba,
    /// Container borders.
    pub border: Rgba,
    /// The boundary of a control that must be seen to be used: fields and wells, colour swatches, slider grooves and
    /// docked scroll bar thumbs. Check boxes, radio buttons and switches outline in `text.faint`.
    pub control_edge: Rgba,
    /// The edge of a standard button (an outline or soft button); follows `text.muted` unless pinned.
    pub button_edge: Rgba,
    /// The outline of a `surface.knob` face; clear where the face stands out on its own (dark
    /// mode).
    pub knob_edge: Rgba,
    /// The frame around a picture (a layer or channel thumbnail): near black in dark mode, a mid grey in light mode.
    pub frame: Rgba,
    /// Marks that carry meaning and sit on control surfaces: slider marks and ticks, the ring
    /// around a badge dot. Holds the non-text minimum on them.
    pub mark: Rgba,
    /// The marks of a grip a dock part is dragged by (the toolbar's, a panel group's): a little apart from
    /// `surface.panel`, lighter in dark mode and darker in light mode, and quieter than icons and text.
    pub grip: Rgba,
    /// Keyboard focus ring.
    pub focus: Rgba,
    /// A quiet outline in the focus colour that marks a state rather than keyboard focus (a view ganged to another):
    /// `line.focus` at half strength unless pinned.
    pub focus_weak: Rgba,
    /// The ring that marks the push button Enter presses now: a focused push button, else a dialog's default button
    /// (its OK) while the focused part leaves Enter to it. Inside the button's bounds and around its bevel under a
    /// bevel theme. Clear (no ring) unless pinned, as Windows frames its default push button.
    pub default_edge: Rgba,
}

/// The accent family: two fills, each with its own ink.
///
/// - `accent.indicator` is the accent as the theme authors it, for marks and graphics that carry no text: check boxes,
///   radio buttons, switch tracks, slider and progress fills, dial needles, tab underlines, drop marks, handles, rings and
///   scrub marks. Its marks are `text.on_accent_indicator`.
/// - `accent.fill` is every accent fill that carries text: badges, avatars, on states, segmented solid, the lead row of a
///   command menu, the chosen option of a list, menu or filled tab, key tips, the app-icon placeholder and checked
///   slicer tiles. Its text is `text.on_accent_fill`.
///
/// Neutral inks on accent fills live in `text.*`; an ink in the accent's own hue (`accent.on_soft`) lives here.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct AccentColors {
    /// The accent as authored, for marks and graphics that carry no text, and the colour the other accent roles start
    /// from. Holds the non-text minimum on control surfaces.
    pub indicator: Rgba,
    /// `accent.indicator` under the pointer.
    pub indicator_hover: Rgba,
    /// `accent.indicator` while pressed.
    pub indicator_pressed: Rgba,
    /// Every accent fill that carries text, under `text.on_accent_fill`: `accent.indicator` with its lightness moved
    /// away from that text only as far as the text needs to reach its minimum, and `accent.indicator` itself where the
    /// text already does. Primary buttons follow it unless the theme sets `surface.primary`.
    pub fill: Rgba,
    /// `accent.fill` under the pointer: its lightness moved away from `text.on_accent_fill` (darker
    /// under white text) by the distance `accent.indicator_hover` lies from `accent.indicator`, so it always
    /// differs from `accent.fill` and meets the text minimum wherever `accent.fill` does.
    pub fill_hover: Rgba,
    /// `accent.fill` while pressed: its lightness moved away from `text.on_accent_fill` by the
    /// distance `accent.indicator_pressed` lies from `accent.indicator`, further than `accent.fill_hover`.
    pub fill_pressed: Rgba,
    /// Tinted background.
    pub soft: Rgba,
    /// The outline of a selected or on control (a selected icon button, a toggle button that is
    /// on): `accent.indicator` unless pinned. PhotoCraft's is translucent in several themes, so it
    /// reads on the control's own fill; high contrast draws it opaque.
    pub border: Rgba,
    /// Accent-coloured text and links.
    pub text: Rgba,
    /// Text on `accent.soft` (a selected icon button, a toggle button that is on): `accent.text`
    /// moved toward white or black only as far as it needs to reach its minimum there.
    pub on_soft: Rgba,
}

/// Colours of one status.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct StatusColors {
    /// Text and icons.
    pub text: Rgba,
    /// Status text on neutral row surfaces, including hover.
    pub on_neutral: Rgba,
    /// Tinted background.
    pub soft: Rgba,
    /// Border around a `soft` area.
    pub border: Rgba,
    /// Solid fill (badges, destructive buttons).
    pub solid: Rgba,
    /// Solid fill under the pointer.
    pub solid_hover: Rgba,
    /// Solid fill while pressed.
    pub solid_pressed: Rgba,
}

/// Neutral interaction fills, drawn over `surface.panel`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct StateColors {
    /// Under the pointer.
    pub hover: Rgba,
    /// While pressed.
    pub pressed: Rgba,
    /// Selected items (neutral, as in pro apps).
    pub selected: Rgba,
    /// Selected and under the pointer.
    pub selected_hover: Rgba,
    /// Fill of disabled controls.
    pub disabled_fill: Rgba,
    /// Selected text and table cells: `accent.indicator` at 27 %.
    pub text_selection: Rgba,
    /// Selected text drawn on `text_selection`; follows `text.normal` unless pinned.
    pub text_selection_ink: Rgba,
    /// Find results: `data.yellow` at 35 %.
    pub r#match: Rgba,
    /// The current find result: `status.warn.solid` at 43 %.
    pub match_current: Rgba,
    /// Every second row of a striped list or table, under the hover and selected fills: `state.hover` at 25 %.
    pub stripe: Rgba,
}

/// Canvas overlays: selection paths, handles, guides.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct OverlayColors {
    /// Marks drawn over `halo`; handle outlines follow it.
    pub stroke: Rgba,
    /// A painted pointer's marks over `halo`, a tool's icon included (the circle and crosshair keep their own ink);
    /// follows `stroke` unless pinned.
    pub cursor: Rgba,
    /// Bare lines on the canvas: a transform box, path outlines, a pen draft, warp boundaries.
    /// The accent itself, with no halo and no contrast pair, as guides are.
    pub line: Rgba,
    /// A draft the pointer drags before it is committed: a shape being drawn, the outline of layers being moved.
    /// Follows `line` unless pinned, and a theme's pin outlasts a user's accent, as `cursor`'s does.
    pub ghost: Rgba,
    /// The text caret of an editor on the canvas. Follows `stroke` unless pinned, and a theme's pin outlasts a user's
    /// accent, as `cursor`'s does.
    pub caret: Rgba,
    /// The outline drawn under overlays so they read on any image.
    pub halo: Rgba,
    /// Inside of handles.
    pub handle_fill: Rgba,
    /// Outline of handles; follows `stroke` unless pinned.
    pub handle_stroke: Rgba,
    /// Marching ants and selection bands: the light colour.
    pub marquee: Rgba,
    /// Ruler guides, unless the host gives a guide its own colour.
    pub guide: Rgba,
    /// Canvas grid.
    pub grid: Rgba,
    /// The light cells of the transparency checkerboard.
    pub checker_light: Rgba,
    /// The dark cells of the transparency checkerboard.
    pub checker_dark: Rgba,
}

/// Chart and histogram colours.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct DataColors {
    /// Eight categorical series.
    pub series: [Rgba; 8],
    /// Histogram red channel.
    pub red: Rgba,
    /// Histogram green channel.
    pub green: Rgba,
    /// Histogram blue channel.
    pub blue: Rgba,
    /// Histogram luminance.
    pub luma: Rgba,
    /// Curve and histogram cyan channel (CMYK Cyan).
    pub cyan: Rgba,
    /// Curve and histogram magenta channel (CMYK Magenta, Lab a).
    pub magenta: Rgba,
    /// Curve and histogram yellow channel (CMYK Yellow, Lab b).
    pub yellow: Rgba,
    /// The plot behind an RGB histogram: dark in every theme.
    pub scope: Rgba,
    /// A piano's white keys: light in every theme and mode, as a piano's are, whatever the theme's knobs and panels.
    pub key_white: Rgba,
    /// A piano's black keys: dark in every theme and mode, standing over `key_white`.
    pub key_black: Rgba,
    /// A timeline's playhead: its line, its head and its mark in an overview. Follows `accent.indicator` unless pinned.
    pub playhead: Rgba,
}

/// Custom window caption (title bar) colours: the window's close button, a real per-theme value.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct CaptionColors {
    /// Close button under the pointer; pressed, the same red at 90 %.
    pub close_hover: Rgba,
    /// Close glyph on `close_hover`.
    pub close_text: Rgba,
}

/// Bevel colours, used when `shape.edge` is `Edge::Bevel`: the four tones of Windows' 3D edges. A bevel is two
/// rings; each colour's doc names the rings and sides it draws (top-left / bottom-right).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct BevelColors {
    /// The brightest tone (3DHILIGHT): the outer top-left ring of a raised control, the inner top-left ring of a
    /// window, the outer bottom-right ring of a sunken well or a pressed control, and both rings of an etched frame
    /// (outer bottom-right, inner top-left).
    pub light: Rgba,
    /// The tone between the face and `light` (3DLIGHT): the inner top-left ring of a raised control, the outer
    /// top-left ring of a window, and the inner bottom-right ring of a sunken well or a pressed control.
    pub midlight: Rgba,
    /// The tone between the face and `dark` (3DSHADOW): the inner bottom-right ring of a raised control or a window,
    /// the outer top-left ring of a sunken well, the inner top-left ring of a pressed control, and both rings of an
    /// etched frame (outer top-left, inner bottom-right).
    pub shadow: Rgba,
    /// The darkest tone (3DDKSHADOW): the outer bottom-right ring of a raised control or a window, the inner top-left
    /// ring of a sunken well, and the outer top-left ring of a pressed control.
    pub dark: Rgba,
}

/// Every semantic colour.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ColorTokens {
    /// Backgrounds.
    pub surface: SurfaceColors,
    /// Text.
    pub text: TextColors,
    /// Lines.
    pub line: LineColors,
    /// Accent.
    pub accent: AccentColors,
    /// Statuses.
    pub status: Status<StatusColors>,
    /// Interaction fills.
    pub state: StateColors,
    /// Canvas overlays.
    pub overlay: OverlayColors,
    /// Charts and histograms.
    pub data: DataColors,
    /// Window caption.
    pub caption: CaptionColors,
    /// Bevel colours.
    pub bevel: BevelColors,
}

impl ColorTokens {
    /// Every colour set to `c`; the starting point that derivation overwrites.
    pub(crate) const fn splat(c: Rgba) -> ColorTokens {
        let status = StatusColors { text: c, on_neutral: c, soft: c, border: c, solid: c, solid_hover: c, solid_pressed: c };
        ColorTokens {
            surface: SurfaceColors {
                background: c,
                canvas: c,
                canvas_pattern: c,
                page: c,
                panel: c,
                chrome: c,
                menu_bar: c,
                options_bar: c,
                tool_bar: c,
                status_bar: c,
                lane: c,
                title: c,
                raised: c,
                sunken: c,
                screen: c,
                control: c,
                primary: c,
                primary_hover: c,
                primary_pressed: c,
                primary_disabled: c,
                knob: c,
                scrim: c,
                inverse: c,
                shadow: c,
            },
            text: TextColors {
                normal: c,
                muted: c,
                faint: c,
                disabled: c,
                on_accent_indicator: c,
                on_accent_fill: c,
                on_picture: c,
                on_primary: c,
                on_status: c,
                on_selected: c,
                on_inverse: c,
            },
            line: LineColors {
                divider: c,
                border: c,
                control_edge: c,
                button_edge: c,
                knob_edge: c,
                frame: c,
                mark: c,
                grip: c,
                focus: c,
                focus_weak: c,
                default_edge: c,
            },
            accent: AccentColors {
                indicator: c,
                indicator_hover: c,
                indicator_pressed: c,
                fill: c,
                fill_hover: c,
                fill_pressed: c,
                soft: c,
                border: c,
                text: c,
                on_soft: c,
            },
            status: Status { good: status, warn: status, bad: status, info: status },
            state: StateColors {
                hover: c,
                pressed: c,
                selected: c,
                selected_hover: c,
                disabled_fill: c,
                text_selection: c,
                text_selection_ink: c,
                r#match: c,
                match_current: c,
                stripe: c,
            },
            overlay: OverlayColors {
                stroke: c,
                cursor: c,
                line: c,
                ghost: c,
                caret: c,
                halo: c,
                handle_fill: c,
                handle_stroke: c,
                marquee: c,
                guide: c,
                grid: c,
                checker_light: c,
                checker_dark: c,
            },
            data: DataColors {
                series: [c; 8],
                red: c,
                green: c,
                blue: c,
                luma: c,
                cyan: c,
                magenta: c,
                yellow: c,
                scope: c,
                key_black: c,
                key_white: c,
                playhead: c,
            },
            caption: CaptionColors { close_hover: c, close_text: c },
            bevel: BevelColors { light: c, midlight: c, shadow: c, dark: c },
        }
    }
}

/// Defines [`ColorToken`] with its paths and the matching [`ColorTokens`] accessors from one
/// list, so the enum, the paths and the struct fields cannot drift apart.
macro_rules! color_tokens {
    ($( #[doc = $doc:literal] $var:ident = $path:literal => $($field:ident).+ $([$idx:literal])? ;)*) => {
        /// Names one semantic colour. The theme file addresses tokens by [`ColorToken::path`].
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, craft_ui_macros::PlainData)]
        pub enum ColorToken {
            $( #[doc = $doc] $var, )*
        }

        impl ColorToken {
            /// Every colour token, in declaration order.
            pub const ALL: &'static [ColorToken] = &[$(ColorToken::$var),*];

            /// The dotted path, e.g. `"surface.panel"` or `"status.bad.text"`.
            pub const fn path(self) -> &'static str {
                match self { $(ColorToken::$var => $path,)* }
            }

            /// The token whose [`path`](ColorToken::path) is `path`.
            pub fn from_path(path: &str) -> Option<ColorToken> {
                match path { $($path => Some(ColorToken::$var),)* _ => None }
            }
        }

        impl ColorTokens {
            /// The value of one token.
            pub fn get(&self, token: ColorToken) -> Rgba {
                match token { $(ColorToken::$var => self.$($field).+ $([$idx])?,)* }
            }

            /// Replaces the value of one token.
            pub fn set(&mut self, token: ColorToken, value: Rgba) {
                match token { $(ColorToken::$var => self.$($field).+ $([$idx])? = value,)* }
            }
        }
    };
}

color_tokens! {
    /// `surface.background`
    SurfaceBackground = "surface.background" => surface.background;
    /// `surface.canvas`
    SurfaceCanvas = "surface.canvas" => surface.canvas;
    /// `surface.canvas_pattern`
    SurfaceCanvasPattern = "surface.canvas_pattern" => surface.canvas_pattern;
    /// `surface.page`
    SurfacePage = "surface.page" => surface.page;
    /// `surface.panel`
    SurfacePanel = "surface.panel" => surface.panel;
    /// `surface.chrome`
    SurfaceChrome = "surface.chrome" => surface.chrome;
    /// `surface.menu_bar`
    SurfaceMenuBar = "surface.menu_bar" => surface.menu_bar;
    /// `surface.options_bar`
    SurfaceOptionsBar = "surface.options_bar" => surface.options_bar;
    /// `surface.tool_bar`
    SurfaceToolBar = "surface.tool_bar" => surface.tool_bar;
    /// `surface.status_bar`
    SurfaceStatusBar = "surface.status_bar" => surface.status_bar;
    /// `surface.lane`
    SurfaceLane = "surface.lane" => surface.lane;
    /// `surface.title`
    SurfaceTitle = "surface.title" => surface.title;
    /// `surface.raised`
    SurfaceRaised = "surface.raised" => surface.raised;
    /// `surface.sunken`
    SurfaceSunken = "surface.sunken" => surface.sunken;
    /// `surface.screen`
    SurfaceScreen = "surface.screen" => surface.screen;
    /// `surface.control`
    SurfaceControl = "surface.control" => surface.control;
    /// `surface.primary`
    SurfacePrimary = "surface.primary" => surface.primary;
    /// `surface.primary_hover`
    SurfacePrimaryHover = "surface.primary_hover" => surface.primary_hover;
    /// `surface.primary_pressed`
    SurfacePrimaryPressed = "surface.primary_pressed" => surface.primary_pressed;
    /// `surface.primary_disabled`
    SurfacePrimaryDisabled = "surface.primary_disabled" => surface.primary_disabled;
    /// `surface.knob`
    SurfaceKnob = "surface.knob" => surface.knob;
    /// `surface.scrim`
    SurfaceScrim = "surface.scrim" => surface.scrim;
    /// `surface.inverse`
    SurfaceInverse = "surface.inverse" => surface.inverse;
    /// `surface.shadow`
    SurfaceShadow = "surface.shadow" => surface.shadow;
    /// `text.normal`
    TextNormal = "text.normal" => text.normal;
    /// `text.muted`
    TextMuted = "text.muted" => text.muted;
    /// `text.faint`
    TextFaint = "text.faint" => text.faint;
    /// `text.disabled`
    TextDisabled = "text.disabled" => text.disabled;
    /// `text.on_accent_indicator`
    TextOnAccentIndicator = "text.on_accent_indicator" => text.on_accent_indicator;
    /// `text.on_accent_fill`
    TextOnAccentFill = "text.on_accent_fill" => text.on_accent_fill;
    /// `text.on_picture`
    TextOnPicture = "text.on_picture" => text.on_picture;
    /// `text.on_primary`
    TextOnPrimary = "text.on_primary" => text.on_primary;
    /// `text.on_status`
    TextOnStatus = "text.on_status" => text.on_status;
    /// `text.on_selected`
    TextOnSelected = "text.on_selected" => text.on_selected;
    /// `text.on_inverse`
    TextOnInverse = "text.on_inverse" => text.on_inverse;
    /// `line.divider`
    LineDivider = "line.divider" => line.divider;
    /// `line.border`
    LineBorder = "line.border" => line.border;
    /// `line.control_edge`
    LineControlEdge = "line.control_edge" => line.control_edge;
    /// `line.button_edge`
    LineButtonEdge = "line.button_edge" => line.button_edge;
    /// `line.knob_edge`
    LineKnobEdge = "line.knob_edge" => line.knob_edge;
    /// `line.frame`
    LineFrame = "line.frame" => line.frame;
    /// `line.mark`
    LineMark = "line.mark" => line.mark;
    /// `line.grip`
    LineGrip = "line.grip" => line.grip;
    /// `line.focus`
    LineFocus = "line.focus" => line.focus;
    /// `line.focus_weak`
    LineFocusWeak = "line.focus_weak" => line.focus_weak;
    /// `line.default_edge`
    LineDefaultEdge = "line.default_edge" => line.default_edge;
    /// `accent.indicator`
    AccentIndicator = "accent.indicator" => accent.indicator;
    /// `accent.indicator_hover`
    AccentIndicatorHover = "accent.indicator_hover" => accent.indicator_hover;
    /// `accent.indicator_pressed`
    AccentIndicatorPressed = "accent.indicator_pressed" => accent.indicator_pressed;
    /// `accent.fill`
    AccentFill = "accent.fill" => accent.fill;
    /// `accent.fill_hover`
    AccentFillHover = "accent.fill_hover" => accent.fill_hover;
    /// `accent.fill_pressed`
    AccentFillPressed = "accent.fill_pressed" => accent.fill_pressed;
    /// `accent.soft`
    AccentSoft = "accent.soft" => accent.soft;
    /// `accent.border`
    AccentBorder = "accent.border" => accent.border;
    /// `accent.text`
    AccentText = "accent.text" => accent.text;
    /// `accent.on_soft`
    AccentOnSoft = "accent.on_soft" => accent.on_soft;
    /// `status.good.text`
    StatusGoodText = "status.good.text" => status.good.text;
    /// `status.good.on_neutral`
    StatusGoodOnNeutral = "status.good.on_neutral" => status.good.on_neutral;
    /// `status.good.soft`
    StatusGoodSoft = "status.good.soft" => status.good.soft;
    /// `status.good.border`
    StatusGoodBorder = "status.good.border" => status.good.border;
    /// `status.good.solid`
    StatusGoodSolid = "status.good.solid" => status.good.solid;
    /// `status.good.solid_hover`
    StatusGoodSolidHover = "status.good.solid_hover" => status.good.solid_hover;
    /// `status.good.solid_pressed`
    StatusGoodSolidPressed = "status.good.solid_pressed" => status.good.solid_pressed;
    /// `status.warn.text`
    StatusWarnText = "status.warn.text" => status.warn.text;
    /// `status.warn.on_neutral`
    StatusWarnOnNeutral = "status.warn.on_neutral" => status.warn.on_neutral;
    /// `status.warn.soft`
    StatusWarnSoft = "status.warn.soft" => status.warn.soft;
    /// `status.warn.border`
    StatusWarnBorder = "status.warn.border" => status.warn.border;
    /// `status.warn.solid`
    StatusWarnSolid = "status.warn.solid" => status.warn.solid;
    /// `status.warn.solid_hover`
    StatusWarnSolidHover = "status.warn.solid_hover" => status.warn.solid_hover;
    /// `status.warn.solid_pressed`
    StatusWarnSolidPressed = "status.warn.solid_pressed" => status.warn.solid_pressed;
    /// `status.bad.text`
    StatusBadText = "status.bad.text" => status.bad.text;
    /// `status.bad.on_neutral`
    StatusBadOnNeutral = "status.bad.on_neutral" => status.bad.on_neutral;
    /// `status.bad.soft`
    StatusBadSoft = "status.bad.soft" => status.bad.soft;
    /// `status.bad.border`
    StatusBadBorder = "status.bad.border" => status.bad.border;
    /// `status.bad.solid`
    StatusBadSolid = "status.bad.solid" => status.bad.solid;
    /// `status.bad.solid_hover`
    StatusBadSolidHover = "status.bad.solid_hover" => status.bad.solid_hover;
    /// `status.bad.solid_pressed`
    StatusBadSolidPressed = "status.bad.solid_pressed" => status.bad.solid_pressed;
    /// `status.info.text`
    StatusInfoText = "status.info.text" => status.info.text;
    /// `status.info.on_neutral`
    StatusInfoOnNeutral = "status.info.on_neutral" => status.info.on_neutral;
    /// `status.info.soft`
    StatusInfoSoft = "status.info.soft" => status.info.soft;
    /// `status.info.border`
    StatusInfoBorder = "status.info.border" => status.info.border;
    /// `status.info.solid`
    StatusInfoSolid = "status.info.solid" => status.info.solid;
    /// `status.info.solid_hover`
    StatusInfoSolidHover = "status.info.solid_hover" => status.info.solid_hover;
    /// `status.info.solid_pressed`
    StatusInfoSolidPressed = "status.info.solid_pressed" => status.info.solid_pressed;
    /// `state.hover`
    StateHover = "state.hover" => state.hover;
    /// `state.pressed`
    StatePressed = "state.pressed" => state.pressed;
    /// `state.selected`
    StateSelected = "state.selected" => state.selected;
    /// `state.selected_hover`
    StateSelectedHover = "state.selected_hover" => state.selected_hover;
    /// `state.disabled_fill`
    StateDisabledFill = "state.disabled_fill" => state.disabled_fill;
    /// `state.text_selection`
    StateTextSelection = "state.text_selection" => state.text_selection;
    /// `state.text_selection_ink`
    StateTextSelectionInk = "state.text_selection_ink" => state.text_selection_ink;
    /// `state.match`
    StateMatch = "state.match" => state.r#match;
    /// `state.match_current`
    StateMatchCurrent = "state.match_current" => state.match_current;
    /// `state.stripe`
    StateStripe = "state.stripe" => state.stripe;
    /// `overlay.stroke`
    OverlayStroke = "overlay.stroke" => overlay.stroke;
    /// `overlay.cursor`
    OverlayCursor = "overlay.cursor" => overlay.cursor;
    /// `overlay.line`
    OverlayLine = "overlay.line" => overlay.line;
    /// `overlay.ghost`
    OverlayGhost = "overlay.ghost" => overlay.ghost;
    /// `overlay.caret`
    OverlayCaret = "overlay.caret" => overlay.caret;
    /// `overlay.halo`
    OverlayHalo = "overlay.halo" => overlay.halo;
    /// `overlay.handle_fill`
    OverlayHandleFill = "overlay.handle_fill" => overlay.handle_fill;
    /// `overlay.handle_stroke`
    OverlayHandleStroke = "overlay.handle_stroke" => overlay.handle_stroke;
    /// `overlay.marquee`
    OverlayMarquee = "overlay.marquee" => overlay.marquee;
    /// `overlay.guide`
    OverlayGuide = "overlay.guide" => overlay.guide;
    /// `overlay.grid`
    OverlayGrid = "overlay.grid" => overlay.grid;
    /// `overlay.checker_light`
    OverlayCheckerLight = "overlay.checker_light" => overlay.checker_light;
    /// `overlay.checker_dark`
    OverlayCheckerDark = "overlay.checker_dark" => overlay.checker_dark;
    /// `data.series.0`
    DataSeries0 = "data.series.0" => data.series[0];
    /// `data.series.1`
    DataSeries1 = "data.series.1" => data.series[1];
    /// `data.series.2`
    DataSeries2 = "data.series.2" => data.series[2];
    /// `data.series.3`
    DataSeries3 = "data.series.3" => data.series[3];
    /// `data.series.4`
    DataSeries4 = "data.series.4" => data.series[4];
    /// `data.series.5`
    DataSeries5 = "data.series.5" => data.series[5];
    /// `data.series.6`
    DataSeries6 = "data.series.6" => data.series[6];
    /// `data.series.7`
    DataSeries7 = "data.series.7" => data.series[7];
    /// `data.red`
    DataRed = "data.red" => data.red;
    /// `data.green`
    DataGreen = "data.green" => data.green;
    /// `data.blue`
    DataBlue = "data.blue" => data.blue;
    /// `data.luma`
    DataLuma = "data.luma" => data.luma;
    /// `data.cyan`
    DataCyan = "data.cyan" => data.cyan;
    /// `data.magenta`
    DataMagenta = "data.magenta" => data.magenta;
    /// `data.yellow`
    DataYellow = "data.yellow" => data.yellow;
    /// `data.scope`
    DataScope = "data.scope" => data.scope;
    /// `data.key_white`
    DataKeyWhite = "data.key_white" => data.key_white;
    /// `data.key_black`
    DataKeyBlack = "data.key_black" => data.key_black;
    /// `data.playhead`
    DataPlayhead = "data.playhead" => data.playhead;
    /// `caption.close_hover`
    CaptionCloseHover = "caption.close_hover" => caption.close_hover;
    /// `caption.close_text`
    CaptionCloseText = "caption.close_text" => caption.close_text;
    /// `bevel.light`
    BevelLight = "bevel.light" => bevel.light;
    /// `bevel.midlight`
    BevelMidlight = "bevel.midlight" => bevel.midlight;
    /// `bevel.shadow`
    BevelShadow = "bevel.shadow" => bevel.shadow;
    /// `bevel.dark`
    BevelDark = "bevel.dark" => bevel.dark;
}

impl ColorToken {
    /// Whether this is a surface that text and fills sit on, or a knob that covers them
    /// (`surface.*` except `scrim` and `shadow`); those must be opaque.
    pub const fn is_opaque_surface(self) -> bool {
        use ColorToken::{
            SurfaceBackground, SurfaceCanvas, SurfaceCanvasPattern, SurfaceChrome, SurfaceInverse, SurfaceKnob, SurfaceLane, SurfaceMenuBar,
            SurfaceOptionsBar, SurfacePage, SurfacePanel, SurfaceRaised, SurfaceScreen, SurfaceStatusBar, SurfaceSunken, SurfaceToolBar,
        };
        matches!(
            self,
            SurfaceBackground
                | SurfaceCanvas
                | SurfaceCanvasPattern
                | SurfacePage
                | SurfaceChrome
                | SurfaceMenuBar
                | SurfaceOptionsBar
                | SurfaceToolBar
                | SurfaceStatusBar
                | SurfaceLane
                | SurfacePanel
                | SurfaceRaised
                | SurfaceSunken
                | SurfaceScreen
                | SurfaceKnob
                | SurfaceInverse
        )
    }
}
