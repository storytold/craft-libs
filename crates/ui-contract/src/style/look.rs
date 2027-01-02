//! Style parts: surface, text, icon and focus looks, the two colour types `Draw` accepts, and `ComponentStyle`.

use craft_behavior::Metrics;
use craft_i18n::Direction;
use craft_theme::{Mix, Stateful, TypeRole, Variant};
use egui::{Color32, CornerRadius, Stroke};

/// A colour a style builder picked from tokens. `Draw` accepts only this or `DataColor`. It has no
/// `From<Color32>`: the one constructor is `StyleCx::color`.
#[derive(Clone, Copy, Debug, PartialEq, crate::contract::MemoProps)]
pub struct StyleColor(#[doc(hidden)] pub Color32);

impl StyleColor {
    /// The colour as egui paints it: a domain painter wraps it in `DataColor::new` for a document run, so it never holds
    /// a raw channel array.
    pub fn egui(self) -> Color32 {
        self.0
    }
}

impl Mix for StyleColor {
    fn mix(self, to: StyleColor, t: f32) -> StyleColor {
        StyleColor(self.0.mix(to.0, t))
    }
}

/// A colour from data (a swatch, a layer label dot).
#[derive(Clone, Copy, Debug, PartialEq, crate::contract::MemoProps, crate::contract::PlainData)]
pub struct DataColor(
    #[doc(hidden)]
    #[plain_data(assume = "a colour is four bytes")]
    pub Color32,
);

impl DataColor {
    /// A data colour.
    pub const fn new(color: Color32) -> Self {
        DataColor(color)
    }
}

impl From<Color32> for DataColor {
    fn from(color: Color32) -> Self {
        DataColor(color)
    }
}

/// A name of a data colour in the theme: the one a colour channel is drawn in (`tokens.color.data.*`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, crate::contract::MemoProps)]
#[non_exhaustive]
pub enum DataChannel {
    /// Luminance.
    Luma,
    /// The red channel.
    Red,
    /// The green channel.
    Green,
    /// The blue channel.
    Blue,
    /// Cyan.
    Cyan,
    /// Magenta.
    Magenta,
    /// Yellow.
    Yellow,
}

impl DataChannel {
    /// The channel's colour among the theme's data colours: the one mapping every channel reader (style step, paint,
    /// imaging's plots) goes through, so a theme's data colours apply everywhere alike.
    pub fn token(self, data: &craft_theme::DataColors) -> craft_theme::Rgba {
        match self {
            DataChannel::Luma => data.luma,
            DataChannel::Red => data.red,
            DataChannel::Green => data.green,
            DataChannel::Blue => data.blue,
            DataChannel::Cyan => data.cyan,
            DataChannel::Magenta => data.magenta,
            DataChannel::Yellow => data.yellow,
        }
    }
}

/// A colour that inks a part in place of its tone: a data colour or a named channel colour.
#[derive(Clone, Copy, Debug, PartialEq, crate::contract::MemoProps)]
#[non_exhaustive]
pub enum Hue {
    /// A colour from data.
    Data(DataColor),
    /// A channel colour, resolved per theme.
    Channel(DataChannel),
}

impl From<DataColor> for Hue {
    fn from(color: DataColor) -> Self {
        Hue::Data(color)
    }
}

impl From<DataChannel> for Hue {
    fn from(channel: DataChannel) -> Self {
        Hue::Channel(channel)
    }
}

/// How a text field looks where it sits: one value picks its fill, its edge and its placeholder together, so they
/// cannot come apart.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum FieldLook {
    /// The field's own fill and edge, and the faint placeholder.
    #[default]
    Normal,
    /// A field in a bar (a title bar's search box): [`StyleCx::quiet_field`](crate::style::StyleCx::quiet_field)'s
    /// fill and edge, and the muted placeholder, which reads on the window background (`surface.background`) where
    /// the faint one does not.
    Quiet,
    /// A field set in running text (an outline's titles and paragraphs): [`StyleCx::inline_field`](crate::style::StyleCx::inline_field)'s
    /// look, no fill or edge at rest, and the muted placeholder, which reads on the surface under it.
    Inline,
}

/// What an [`Inline`](FieldLook::Inline) field shows under the pointer before it takes focus. An app sets it once at its
/// root (`RootEnv::values`); the default is `Fill`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, crate::runtime::env::EnvValue, crate::contract::MemoProps)]
#[env(style)]
#[non_exhaustive]
pub enum InlineHover {
    /// The hover fill under the pointer.
    #[default]
    Fill,
    /// No fill until the field takes focus, so it stays text under the pointer; its own ink, cursor and drag still
    /// answer the pointer. FilmCraft's hot numbers.
    Plain,
}

/// What a canvas handle ([`StyleCx::handle`](crate::style::StyleCx::handle): a path's anchors, a transform box's
/// handles) shows under the pointer and while pressed. An app sets it once at its root (`RootEnv::values`); the default
/// is `Tint`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, crate::runtime::env::EnvValue, crate::contract::MemoProps)]
#[env(style)]
#[non_exhaustive]
pub enum HandleHover {
    /// The accent's hover and pressed fills.
    #[default]
    Tint,
    /// The resting fill: the handle keeps its look and the pointer's cursor alone answers it. FilmCraft's mask
    /// vertices and transform handles.
    Plain,
}

/// How a disabled solid button (primary, danger) looks. An app sets it once at its root (`RootEnv::values`); the
/// default is `Dimmed`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, crate::runtime::env::EnvValue, crate::contract::MemoProps)]
#[env(style)]
#[non_exhaustive]
pub enum DisabledSolidLook {
    /// Its solid colour dimmed, so it keeps its tone and stays unlike the enabled button.
    #[default]
    Dimmed,
    /// The disabled filled neutral button's fill and label, as a disabled button beside it: FilmCraft's disabled
    /// primary buttons.
    Neutral,
}

/// The surface a container or part sits on, which picks fill, edge, shadow and ink.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, crate::contract::MemoProps)]
#[non_exhaustive]
pub enum SurfaceKind {
    /// The window behind everything.
    Background,
    /// A canvas pasteboard.
    Canvas,
    /// Window chrome without a colour of its own: a ribbon, a bar or strip that is none of the four below.
    Chrome,
    /// The bar across a window's top: the title bar with its menus. It looks like `Chrome` until a theme gives it a
    /// colour (`surface.menu_bar`), as the three bars below do.
    MenuBar,
    /// The bar of the current tool's settings (`surface.options_bar`).
    OptionsBar,
    /// The bar or column of tools (`surface.tool_bar`).
    ToolBar,
    /// The bar across a window's bottom (`surface.status_bar`).
    StatusBar,
    /// Docked panels.
    Panel,
    /// Raised controls and cards.
    Raised,
    /// A raised surface while pressed.
    Pressed,
    /// Sunken areas.
    Sunken,
    /// Text and value fields.
    Well,
    /// A knob that rides on a track.
    Knob,
    /// Popups and menus.
    Popup,
    /// Dialogs.
    Dialog,
    /// Floating windows and panels.
    Floating,
    /// A square-edged tool palette with a short shadow.
    ToolPalette,
    /// The scrim behind a modal layer.
    Scrim,
    /// An outlined box without fill.
    Frame,
    /// The app's colour as a surface: the accent fill, square corners, no edge.
    Brand,
}

impl SurfaceKind {
    /// Every kind, in the order the gallery shows them.
    pub const ALL: [SurfaceKind; 20] = [
        SurfaceKind::Background,
        SurfaceKind::Canvas,
        SurfaceKind::Chrome,
        SurfaceKind::MenuBar,
        SurfaceKind::OptionsBar,
        SurfaceKind::ToolBar,
        SurfaceKind::StatusBar,
        SurfaceKind::Panel,
        SurfaceKind::Raised,
        SurfaceKind::Pressed,
        SurfaceKind::Sunken,
        SurfaceKind::Well,
        SurfaceKind::Knob,
        SurfaceKind::Popup,
        SurfaceKind::Dialog,
        SurfaceKind::Floating,
        SurfaceKind::ToolPalette,
        SurfaceKind::Scrim,
        SurfaceKind::Frame,
        SurfaceKind::Brand,
    ];

    /// The colour role the surface fills with; `None` for a frame, which has no fill.
    pub const fn fill_token(self) -> Option<craft_theme::ColorToken> {
        use craft_theme::ColorToken as T;
        Some(match self {
            SurfaceKind::Background => T::SurfaceBackground,
            SurfaceKind::Canvas => T::SurfaceCanvas,
            SurfaceKind::Chrome => T::SurfaceChrome,
            SurfaceKind::MenuBar => T::SurfaceMenuBar,
            SurfaceKind::OptionsBar => T::SurfaceOptionsBar,
            SurfaceKind::ToolBar => T::SurfaceToolBar,
            SurfaceKind::StatusBar => T::SurfaceStatusBar,
            SurfaceKind::Panel | SurfaceKind::Popup | SurfaceKind::Dialog | SurfaceKind::Floating | SurfaceKind::ToolPalette => T::SurfacePanel,
            SurfaceKind::Raised => T::SurfaceRaised,
            SurfaceKind::Sunken | SurfaceKind::Well => T::SurfaceSunken,
            SurfaceKind::Pressed => T::StatePressed,
            SurfaceKind::Knob => T::SurfaceKnob,
            SurfaceKind::Scrim => T::SurfaceScrim,
            SurfaceKind::Frame => return None,
            SurfaceKind::Brand => T::AccentFill,
        })
    }

    /// The ink text and icons read on this surface.
    pub const fn ink(self) -> super::Ink {
        match self {
            SurfaceKind::Scrim => super::Ink::OnDark,
            SurfaceKind::Brand => super::Ink::OnAccentFill,
            _ => super::Ink::OnPanel,
        }
    }

    /// The surface content inside a box of kind `own` sits on: `own`, unless it paints no fill of its own (none, a
    /// frame, a scrim), where the content sits on `outer`.
    pub(crate) const fn under(own: Option<SurfaceKind>, outer: SurfaceKind) -> SurfaceKind {
        match own {
            None | Some(SurfaceKind::Frame | SurfaceKind::Scrim) => outer,
            Some(kind) => kind,
        }
    }
}

/// Which corners of a surface are rounded. `Start` and `End` mirror under right-to-left.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
#[non_exhaustive]
pub enum Corners {
    /// All four.
    #[default]
    All,
    /// The top two.
    Top,
    /// The two on the reading start side.
    Start,
    /// The two on the reading end side.
    End,
    /// None.
    None,
}

impl Corners {
    /// `radius` with the corners this value leaves square zeroed.
    pub fn apply(self, radius: CornerRadius, direction: Direction) -> CornerRadius {
        let left = (direction == Direction::Ltr) == (self == Corners::Start);
        match self {
            Corners::All => radius,
            Corners::None => CornerRadius::ZERO,
            Corners::Top => CornerRadius { sw: 0, se: 0, ..radius },
            Corners::Start | Corners::End if left => CornerRadius { ne: 0, se: 0, ..radius },
            Corners::Start | Corners::End => CornerRadius { nw: 0, sw: 0, ..radius },
        }
    }
}

/// A component's or part's surface.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct SurfaceLook {
    /// The surface kind; `None` draws no surface (ghost buttons, list rows).
    pub kind: Option<SurfaceKind>,
    /// The kind while pressed; `None` keeps `kind`.
    pub kind_down: Option<SurfaceKind>,
    /// The kind while on (selected or checked, not mixed) and not pressed; `None` keeps `kind`.
    pub kind_on: Option<SurfaceKind>,
    /// The state fill, which replaces the kind's fill.
    pub fill: Stateful<StyleColor>,
    /// The state border.
    pub border: Option<Stateful<StyleColor>>,
    /// The border width.
    pub border_width: f32,
    /// A line of the border's width just inside the border, which a state can show beside the border's own colour.
    pub inner: Option<Stateful<StyleColor>>,
    /// The corner radius.
    pub radius: CornerRadius,
    /// Which corners are rounded.
    pub corners: Corners,
    /// The border replaces the kind's flat edge instead of drawing over it, so a state whose border is transparent
    /// shows no frame. A bevel stays.
    pub border_replaces_edge: bool,
    /// A ring at the outer edge that frames the rest of the look: in a state where it shows (any colour but clear),
    /// the kind's surface, the border and the inner line stand inside it, so it covers none of a bevel, as Windows
    /// frames its default push button.
    pub ring: Option<Stateful<StyleColor>>,
    /// The ring width.
    pub ring_width: f32,
    /// Whether an adjustment changed a style whose surface told the keyboard focus (`style::focus`): where this one doesn't,
    /// the component gets a ring.
    pub(super) guarded: bool,
    /// The surface casts no shadow, whatever its kind casts; its edge and fill stay the kind's.
    pub shadowless: bool,
}

impl SurfaceLook {
    /// A look with `fill` and no kind, border or radius.
    pub fn new(fill: Stateful<StyleColor>) -> Self {
        SurfaceLook {
            kind: None,
            kind_down: None,
            kind_on: None,
            fill,
            border: None,
            border_width: 0.0,
            inner: None,
            radius: CornerRadius::ZERO,
            corners: Corners::All,
            border_replaces_edge: false,
            ring: None,
            ring_width: 0.0,
            guarded: false,
            shadowless: false,
        }
    }

    /// The surface kind in `state`: `kind_down` while pressed, `kind_on` while on, else `kind`.
    pub fn kind_in(&self, state: &super::StateSet) -> Option<SurfaceKind> {
        use craft_theme::Flags;
        let on = state.flags.intersects(Flags::SELECTED | Flags::CHECKED) && !state.flags.contains(Flags::MIXED);
        let kind = if on { self.kind_on.or(self.kind) } else { self.kind };
        if state.state == craft_theme::State::Pressed { self.kind_down.or(kind) } else { kind }
    }

    /// Sets the surface kind.
    pub fn kind(mut self, kind: SurfaceKind) -> Self {
        self.kind = Some(kind);
        self
    }

    /// Sets the kind used while pressed.
    pub fn kind_down(mut self, kind: SurfaceKind) -> Self {
        self.kind_down = Some(kind);
        self
    }

    /// Sets the kind used while on.
    pub fn kind_on(mut self, kind: SurfaceKind) -> Self {
        self.kind_on = Some(kind);
        self
    }

    /// Sets the corner radius.
    pub fn radius(mut self, radius: CornerRadius) -> Self {
        self.radius = radius;
        self
    }

    /// Sets which corners are rounded.
    pub fn corners(mut self, corners: Corners) -> Self {
        self.corners = corners;
        self
    }

    /// The border replaces the kind's flat edge.
    pub fn border_replaces_edge(mut self) -> Self {
        self.border_replaces_edge = true;
        self
    }

    /// Drops the kind's shadow ([`SurfaceLook::shadowless`]).
    pub fn shadowless(mut self) -> Self {
        self.shadowless = true;
        self
    }

    /// Sets the border colours and width.
    pub fn border(mut self, border: Stateful<StyleColor>, width: f32) -> Self {
        self.border = Some(border);
        self.border_width = width;
        self
    }

    /// Sets the ring colours and width.
    pub fn ring(mut self, ring: Stateful<StyleColor>, width: f32) -> Self {
        self.ring = Some(ring);
        self.ring_width = width;
        self
    }

    /// The rect inside this look's edges over `rect` in `state` at `pixels_per_point`, where content painted over the
    /// surface (a bar's fill) starts so it never covers the edge: inside the ring when it shows, then inside the kind's
    /// edge or the border, whichever reaches further in. [`Draw::surface_look`](crate::primitives::Draw::surface_look)
    /// returns it.
    pub fn content_rect(&self, tokens: &super::UiTokens, state: &super::StateSet, rect: egui::Rect, pixels_per_point: f32) -> egui::Rect {
        use egui::emath::GuiRounding as _;
        let (style, ring, border_width) = self.edges(tokens, state, pixels_per_point);
        let inset = if ring.is_some() { self.ring_width } else { 0.0 };
        let edge = style.map_or(0.0, |style| style.edge.thickness(pixels_per_point));
        let border = if self.border.is_some() { border_width } else { 0.0 };
        // A kind's surface lies on the pixel grid.
        let rect = if style.is_some() { rect.round_to_pixels(pixels_per_point) } else { rect };
        rect.shrink(inset + edge.max(border))
    }

    /// How this look lays its edges in `state`: the kind's surface style, the ring when it shows in `state` (the rest
    /// stands `ring_width` inside it), and the width the border draws at. Under a bevel the border (a state line:
    /// invalid, focus) is a bevel ring wide and covers the outer ring exactly, so the inner ring still shows.
    pub(crate) fn edges(
        &self,
        tokens: &super::UiTokens,
        state: &super::StateSet,
        pixels_per_point: f32,
    ) -> (Option<super::surface::SurfaceStyle>, Option<StyleColor>, f32) {
        let style = self.kind_in(state).map(|kind| self.kind_style(tokens, kind));
        let ring = self.ring.as_ref().map(|ring| state.resolve(ring)).filter(|ring| ring.egui().a() > 0);
        let border_width = match style.map(|style| style.edge) {
            Some(super::surface::SurfaceEdge::Bevel { width, .. }) => super::surface::ring_width(width, pixels_per_point),
            _ => self.border_width,
        };
        (style, ring, border_width)
    }

    /// Whether this look shows an edge in the disabled `state`: the kind's line or bevel, the border, the ring, or the
    /// inner line, which a disabled look draws a hairline wide at high contrast whatever its border's width is.
    pub(crate) fn shows_edge(&self, tokens: &super::UiTokens, state: &super::StateSet, pixels_per_point: f32) -> bool {
        let (style, ring, border_width) = self.edges(tokens, state, pixels_per_point);
        let kind = match style.map(|style| style.edge) {
            Some(super::surface::SurfaceEdge::Border(line)) => !line.is_empty(),
            Some(super::surface::SurfaceEdge::Bevel { .. }) => true,
            _ => false,
        };
        let line = |line: &Option<Stateful<StyleColor>>| line.as_ref().is_some_and(|line| state.resolve(line).egui().a() > 0);
        kind || ring.is_some() || self.disabled_inner(state).is_some() || (border_width > 0.0 && line(&self.border))
    }

    /// The inner line a disabled look shows in `state`, its own line for a control that is on. A mixed value is not on,
    /// and the disabled value of a `Stateful` does not read the flags.
    pub(crate) fn disabled_inner(&self, state: &super::StateSet) -> Option<StyleColor> {
        let inner = self.inner.as_ref().filter(|_| !state.flags.contains(craft_theme::Flags::MIXED))?;
        Some(state.resolve(inner)).filter(|inner| inner.egui().a() > 0)
    }

    /// What the surface kind `kind` draws under this look in `tokens`: the kind's surface with this look's radius when
    /// it names one, no flat edge when the border replaces it, and no shadow when the look casts none. The state fill
    /// replaces the kind's fill.
    pub(crate) fn kind_style(&self, tokens: &super::UiTokens, kind: SurfaceKind) -> super::surface::SurfaceStyle {
        let mut style = super::surface::surface_style(tokens, kind);
        // A look that names its own radius (a capsule button) shapes the kind's fill and edge too, so no plate with the
        // kind's corners shows outside it.
        if self.radius != CornerRadius::ZERO {
            style.radius = self.radius;
        }
        if self.border_replaces_edge && matches!(style.edge, super::surface::SurfaceEdge::Border(_)) {
            style.edge = super::surface::SurfaceEdge::None;
        }
        if self.shadowless {
            style.shadow = None;
        }
        style
    }
}

/// How heavy a text is set.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum TextWeight {
    /// The interface face's regular weight.
    Regular,
    /// Its semibold weight.
    Semibold,
}

/// `scale` as a factor on a text's size, or 1 for one no text can be set at.
#[inline]
pub(crate) fn usable_factor(scale: f32) -> f32 {
    if scale.is_finite() && scale > 0.0 { scale } else { 1.0 }
}

/// Where the lines of a multi-line run sit within the run's width.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum HAlign {
    /// At the start edge: left, right in a right-to-left interface.
    #[default]
    Start,
    /// Centred.
    Center,
    /// At the end edge: right, left in a right-to-left interface.
    End,
}

/// A component's text. The component lays it out and draws it with `TextRun::look`, which applies all of it but the
/// colour.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct TextLook {
    /// The type role.
    pub role: TypeRole,
    /// The text colour per state.
    pub color: Stateful<StyleColor>,
    /// The fill the text is painted on when that is not the component's surface fill.
    pub ground: Option<Stateful<StyleColor>>,
    /// How the letters are set; `None` sets them as the role does. The accessible name stays as written. Text the user edits
    /// or copies (a text or number field's value, a selectable text) takes no capitals from here, as its letters are the
    /// value; a field's placeholder, unit and other fixed text do.
    pub case: Option<craft_theme::LetterCase>,
    /// How heavy the text is set; `None` sets it as the role does. A stretch that a component sets apart in semibold stays
    /// so. A monospace text has one weight and stays as it is.
    pub weight: Option<TextWeight>,
    /// A factor on the role's size. One that is not above zero, or not finite, counts as 1.
    pub scale: f32,
    /// A line through the letters. A text the user edits has none.
    pub strike: bool,
    /// Where the text sits in the room it has; `None` leaves the component's own place. It shows where a text has room
    /// to spare (a list row's label, a menu item, a title, a field's value): a text measured to its own width has none,
    /// and a component that places a text by what it is (a number column) keeps that place.
    pub align: Option<HAlign>,
    /// The family the text is set in, in place of the role's face; `None` takes the role's. A line of it is no higher
    /// than [`line_height`](Self::line_height), so a component keeps the same room for every family: letters taller than
    /// that reach out of the line above and below alike. A family with no face falls back to the role's.
    pub font: Option<crate::fonts::FontRef>,
    /// The height of a line as a multiple of the font's own row height, which counts as no taller than the role's line
    /// height at the look's scale; `None`, and a value that is not finite or not above zero, is one row.
    pub line_spacing: Option<f32>,
}

impl TextLook {
    /// A text look.
    pub fn new(role: TypeRole, color: Stateful<StyleColor>) -> Self {
        TextLook { role, color, ground: None, case: None, weight: None, scale: 1.0, strike: false, align: None, font: None, line_spacing: None }
    }

    /// This look in `role`: its colour, case, weight and factor on the size stay.
    #[must_use]
    pub fn in_role(&self, role: TypeRole) -> Self {
        TextLook { role, ..self.clone() }
    }

    /// This look in the role of `other`, a text it stands beside.
    #[must_use]
    pub fn in_role_of(&self, other: &TextLook) -> Self {
        self.in_role(other.role)
    }

    /// This look for a value the user edits or copies, whose letters are the value: without the capitals the look sets.
    /// The capitals of its role stay.
    #[must_use]
    #[inline]
    pub fn as_written(&self) -> std::borrow::Cow<'_, Self> {
        match self.case {
            Some(craft_theme::LetterCase::Upper) => std::borrow::Cow::Owned(TextLook { case: None, ..self.clone() }),
            _ => std::borrow::Cow::Borrowed(self),
        }
    }

    /// This look for a text that a component shows among a host's own, set in `host`: the host's case, weight, alignment,
    /// family and line spacing where this look names none, its strike, and its size on top of this look's. The role and the
    /// colour stay this look's.
    #[must_use]
    pub fn set_in(&self, host: &TextLook) -> Self {
        TextLook {
            case: self.case.or(host.case),
            weight: self.weight.or(host.weight),
            scale: self.factor() * host.factor(),
            strike: self.strike || host.strike,
            align: self.align.or(host.align),
            font: self.font.clone().or_else(|| host.font.clone()),
            line_spacing: self.line_spacing.or(host.line_spacing),
            ..self.clone()
        }
    }

    /// The factor the text's size takes: [`scale`](Self::scale), or 1 for one no text can be set at.
    #[inline]
    pub fn factor(&self) -> f32 {
        usable_factor(self.scale)
    }

    /// The height to keep for a line of the text: the role's line height at the look's size and line spacing. A line in a
    /// family or at a line spacing of the look's own is no higher, but by what a letter from a taller fallback face adds,
    /// or a monospace part at the monospace size, which takes that size's line.
    #[inline]
    pub fn line_height(&self, sizes: &craft_theme::TypeTokens) -> f32 {
        let spacing = self.line_spacing.and_then(crate::runtime::egui::text_layout::usable_spacing).unwrap_or(1.0);
        sizes.get(self.role).line_height * self.factor() * spacing
    }

    /// The height of a line of the text where a change made it higher than a line of `own`, the role the component sets the
    /// text in, else 0: what a measure that makes no room for the line of `own` takes the largest of ([`grown`](super::grown)).
    #[inline]
    pub fn grown_line(&self, own: TypeRole, sizes: &craft_theme::TypeTokens) -> f32 {
        super::grown(self.line_height(sizes), sizes.get(own).line_height)
    }

    /// The size of the text in points: the role's at the look's scale.
    pub fn size(&self, sizes: &craft_theme::TypeTokens) -> f32 {
        sizes.get(self.role).size * self.factor()
    }

    /// What the size of a laid-out text depends on, as the key of a size a component keeps: all of the look but its
    /// colours.
    pub fn layout_key(&self) -> impl std::hash::Hash + Eq + 'static {
        (self.role, self.case, self.weight, self.factor().to_bits(), self.font.clone(), self.line_spacing.map(f32::to_bits))
    }

    /// How the letters are set: the look's own case, or the role's.
    #[inline]
    pub fn letter_case(&self) -> craft_theme::LetterCase {
        self.case.unwrap_or(self.role.letter_case())
    }

    /// `text` in the look's letter case, for text a component hands on as a string; a run with the look (`TextRun::look`)
    /// needs none of it. `folder` is the interface language's (`cx.env.folder()`): a Turkish `i` keeps its dot in capitals.
    pub fn cased<'t>(&self, text: &'t str, folder: craft_i18n::Folder) -> std::borrow::Cow<'t, str> {
        match self.letter_case() {
            craft_theme::LetterCase::Upper => std::borrow::Cow::Owned(folder.to_upper(text)),
            _ => std::borrow::Cow::Borrowed(text),
        }
    }

    /// Declares the fill the text is painted on, for a text that sits on a part's own fill.
    pub fn on(mut self, ground: Stateful<StyleColor>) -> Self {
        self.ground = Some(ground);
        self
    }
}

/// A component's icon.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct IconLook {
    /// The side of the icon box.
    pub side: f32,
    /// The icon colour per state.
    pub color: Stateful<StyleColor>,
    /// The fill the icon is painted on when that is not the component's surface fill.
    pub ground: Option<Stateful<StyleColor>>,
}

impl IconLook {
    /// An icon look.
    pub fn new(side: f32, color: Stateful<StyleColor>) -> Self {
        IconLook { side, color, ground: None }
    }

    /// Declares the fill the icon is painted on, for an icon that sits on a part's own fill.
    pub fn on(mut self, ground: Stateful<StyleColor>) -> Self {
        self.ground = Some(ground);
        self
    }
}

/// How a value track (`StyleCx::track`) colours its groove and the part a value fills: a slider's and a range
/// slider's. An app sets it once at its root (`RootEnv::values`); the default is the muted fill.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, crate::runtime::env::EnvValue, crate::contract::MemoProps)]
#[env(style)]
#[non_exhaustive]
pub enum TrackFill {
    /// `text.muted` on a `line.control_edge` groove.
    #[default]
    Muted,
    /// `accent.indicator` on a `line.button_edge` groove: VectorCraft's.
    Accent,
    /// The `line.control_edge` groove alone, the thumb the one mark of the value: FilmCraft's.
    Plain,
}

/// What a modal layer with a scrim (`Backdrop::Scrim`) paints over the window behind it. An app sets it once at its
/// root (`RootEnv::values`); the default dims the window. Either way the layer takes the presses below it and the
/// commands the modal rule blocks do not fire there.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, crate::runtime::env::EnvValue, crate::contract::MemoProps)]
#[env(style)]
#[non_exhaustive]
pub enum ModalBackdrop {
    /// The `surface.scrim` colour over the window; the controls whose commands the modal blocks show disabled.
    #[default]
    Dim,
    /// Nothing: the window behind stays as it is, the dialog standing on its own shadow, and its controls keep their
    /// look though the modal blocks them (a current tool stays lit): FilmCraft's.
    Clear,
    /// Black at this alpha (0 to 255) over the window, whatever the theme's scrim: FilmCraft's Preferences, which dimmed
    /// the window as egui's modal did (black at 100). A dialog sets it around itself (`with_env`) over a root
    /// [`Clear`](Self::Clear), so the controls behind keep their look as they do there.
    Shade(u8),
}

/// How a scroll bar whose thumb ends zoom (a `ScrollSpan` with `resize_ends`, as a timeline's zoom bar) shows those
/// ends. An app sets it once at its root (`RootEnv::values`); the default is the plain thumb.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, crate::runtime::env::EnvValue, crate::contract::MemoProps)]
#[env(style)]
#[non_exhaustive]
pub enum ZoomEnds {
    /// The thumb alone: its ends zoom without a mark.
    #[default]
    Plain,
    /// A round grip at each end of the thumb, ringed in the text ink on the track's fill: FilmCraft's zoom bars.
    Grips,
}

/// How a collection whose rows scroll marks an edge past which rows are hidden. An app sets it at its root
/// (`RootEnv::values`) or a panel around itself (`with_env`); the default is the soft fade.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, crate::runtime::env::EnvValue, crate::contract::MemoProps)]
#[env(style)]
#[non_exhaustive]
pub enum ScrollFades {
    /// A long fade into the surface the rows sit on, at half its opacity at the edge.
    #[default]
    Soft,
    /// A thin line in `line.divider` at the edge, and the slightest fade beside it: a timeline's track panes, whose
    /// clips the soft fade would dim.
    Slight,
}

/// How a floating scroll bar ([`ScrollBarKind::Floating`](super::ScrollBarKind)), a scroll area's, shows while the
/// pointer is away from it. An app sets it once at its root (`RootEnv::values`); the default is the thin line.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, crate::runtime::env::EnvValue, crate::contract::MemoProps)]
#[env(style)]
#[non_exhaustive]
pub enum ScrollBarRest {
    /// A thin dim thumb along the track's outer edge on a clear track; the bar takes its whole thickness under the
    /// pointer.
    #[default]
    Thin,
    /// The thumb at the bar's whole thickness on a tinted track in every state, in a colour that shows on the track at
    /// rest: FilmCraft's.
    Solid,
}

/// How thick an app's docked scroll bars ([`ScrollBarKind::Docked`](super::ScrollBarKind)) are. An app sets it once at
/// its root (`RootEnv::values`); the default is the standard size.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, crate::runtime::env::EnvValue, crate::contract::MemoProps)]
#[env(style)]
#[non_exhaustive]
pub enum ScrollBarSize {
    /// As thick as a standard icon.
    #[default]
    Standard,
    /// Between a small and a standard icon: FilmCraft's.
    Slim,
}

/// A value track: a groove with the part a value fills over it, and the marks and ticks along it. A slider, a
/// range slider, a thumb row and a progress bar paint the same track.
#[derive(Clone, Debug, PartialEq)]
pub struct TrackLook {
    /// The groove: the part the value does not fill.
    pub unfilled: Stateful<StyleColor>,
    /// The part of the groove the value fills.
    pub filled: Stateful<StyleColor>,
    /// The thickness of the groove.
    pub thickness: f32,
    /// The thickness of the groove when a gradient ramp is its face.
    pub ramp: f32,
    /// The corner radius of the groove and its fill.
    pub radius: CornerRadius,
    /// The length of a mark or tick below the groove.
    pub mark_length: f32,
    /// The thickness of a mark or tick.
    pub mark_width: f32,
    /// The colour of marks and ticks.
    pub mark_color: Stateful<StyleColor>,
    /// How near a mark, along the track, a drag snaps to it.
    pub snap: f32,
}

impl TrackLook {
    /// The groove across the middle of `rect`.
    pub fn groove(&self, rect: egui::Rect) -> egui::Rect {
        egui::Rect::from_center_size(rect.center(), egui::Vec2::new(rect.width(), self.thickness))
    }
}

/// A component's focus ring.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct FocusLook {
    /// The ring stroke.
    pub stroke: Stroke,
    /// How far the ring sits outside the shape.
    pub offset: f32,
    /// Whether an adjustment changed a style whose ring showed (`style::focus`): where this one doesn't and the surface
    /// doesn't tell the focus, the shared ring is drawn.
    pub(super) guarded: bool,
}

impl FocusLook {
    /// A focus look.
    pub const fn new(stroke: Stroke, offset: f32) -> Self {
        FocusLook { stroke, offset, guarded: false }
    }
}

/// What `#[derive(ComponentStyle)]` writes for a component's `Style` type.
pub trait ComponentStyle: Clone + PartialEq + Send + Sync + 'static {
    /// The variants the component accepts; the first is the default.
    const VARIANTS: &'static [Variant] = &[];

    /// The component's surface, if it has one.
    fn surface(&self) -> Option<&SurfaceLook> {
        None
    }

    /// The component's focus ring, if it shows one.
    fn focus(&self) -> Option<&FocusLook> {
        None
    }

    /// The component's text looks, in field order.
    fn texts(&self) -> Vec<&TextLook> {
        Vec::new()
    }

    /// The component's icon looks, in field order.
    fn icons(&self) -> Vec<&IconLook> {
        Vec::new()
    }

    /// The component's layout metrics.
    fn metrics(&self) -> Metrics;

    /// Keeps the keyboard focus visible after an adjustment changed the style from `was` (`style::focus`).
    #[doc(hidden)]
    fn keep_focus(&mut self, was: &Self, cx: &super::StyleCx<'_>) {
        let _ = (was, cx);
    }

    /// Calls `visit` with the name and the value of each open field, for the suite's check of adjusted looks. A style of
    /// an app lists none.
    #[cfg(feature = "suite")]
    #[doc(hidden)]
    fn open_fields(&mut self, visit: &mut dyn FnMut(&'static str, &mut dyn std::any::Any)) {
        let _ = visit;
    }
}

/// `ComponentStyle::open_fields` of a style of this repository, as its derive writes it; nothing without the suite.
#[doc(hidden)]
#[macro_export]
#[cfg(feature = "suite")]
macro_rules! __open_style_fields {
    ($($field:ident)*) => {
        fn open_fields(&mut self, visit: &mut dyn FnMut(&'static str, &mut dyn ::std::any::Any)) {
            $(visit(stringify!($field), &mut self.$field);)*
        }
    };
}

/// `ComponentStyle::open_fields` of a style of this repository, as its derive writes it; nothing without the suite.
#[doc(hidden)]
#[macro_export]
#[cfg(not(feature = "suite"))]
macro_rules! __open_style_fields {
    ($($field:ident)*) => {};
}

/// The part of a `ComponentStyle` the pipeline reads, as a trait object: the pipeline is compiled once for every
/// component type, so it holds the style behind this view.
pub(crate) trait StyleView: Send + Sync {
    fn surface(&self) -> Option<&SurfaceLook>;
    fn focus(&self) -> Option<&FocusLook>;
    fn texts(&self) -> Vec<&TextLook>;
    fn metrics(&self) -> Metrics;
    fn as_any(&self) -> &dyn std::any::Any;
}

impl<S: ComponentStyle> StyleView for S {
    fn surface(&self) -> Option<&SurfaceLook> {
        ComponentStyle::surface(self)
    }

    fn focus(&self) -> Option<&FocusLook> {
        ComponentStyle::focus(self)
    }

    fn texts(&self) -> Vec<&TextLook> {
        ComponentStyle::texts(self)
    }

    fn metrics(&self) -> Metrics {
        ComponentStyle::metrics(self)
    }

    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
}
