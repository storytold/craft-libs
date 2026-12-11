//! Style parts: surface, text, icon and focus looks, the two colour types `Draw` accepts, `ComponentStyle`, and
//! `StyleColors`, the walk over every colour a style holds.

use std::fmt;

use craft_behavior::Metrics;
use craft_i18n::Direction;
use craft_theme::{Flags, Mix, State, Stateful, States, TypeRole, Variant};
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
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum SurfaceKind {
    /// The window behind everything.
    Background,
    /// A canvas pasteboard.
    Canvas,
    /// Bars, title bars and rails.
    Chrome,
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
    /// The app's colour as a surface: the strong accent, square corners, no edge.
    Brand,
}

impl SurfaceKind {
    /// Every kind, in the order the gallery shows them.
    pub const ALL: [SurfaceKind; 16] = [
        SurfaceKind::Background,
        SurfaceKind::Canvas,
        SurfaceKind::Chrome,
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
            SurfaceKind::Panel | SurfaceKind::Popup | SurfaceKind::Dialog | SurfaceKind::Floating | SurfaceKind::ToolPalette => T::SurfacePanel,
            SurfaceKind::Raised => T::SurfaceRaised,
            SurfaceKind::Sunken | SurfaceKind::Well => T::SurfaceSunken,
            SurfaceKind::Pressed => T::StatePressed,
            SurfaceKind::Knob => T::SurfaceKnob,
            SurfaceKind::Scrim => T::SurfaceScrim,
            SurfaceKind::Frame => return None,
            SurfaceKind::Brand => T::AccentStrong,
        })
    }

    /// The ink text and icons read on this surface.
    pub const fn ink(self) -> super::Ink {
        match self {
            SurfaceKind::Scrim | SurfaceKind::Brand => super::Ink::OnDark,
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

    /// Sets the border colours and width.
    pub fn border(mut self, border: Stateful<StyleColor>, width: f32) -> Self {
        self.border = Some(border);
        self.border_width = width;
        self
    }

    /// What the surface kind `kind` draws under this look in `tokens`: the kind's surface with this look's radius when
    /// it names one, and no flat edge when the border replaces it. The state fill replaces the kind's fill.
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
        style
    }
}

/// The state colours, then the edge each surface kind draws in the walk's tokens (its fill is the state fill's): the
/// kind at `kind_edge`, the pressed kind at `kind_down_edge` and the on kind at `kind_on_edge`.
impl StyleColors for SurfaceLook {
    fn visit_colors_at(&self, at: &SlotPath<'_>, state: SlotState, walk: &mut ColorWalk<'_>) {
        self.fill.visit_colors_at(&at.field("fill"), state, walk);
        self.border.visit_colors_at(&at.field("border"), state, walk);
        self.inner.visit_colors_at(&at.field("inner"), state, walk);
        let kinds = [
            (self.kind, "kind_edge", state),
            (self.kind_down, "kind_down_edge", SlotState::Off(State::Pressed)),
            (self.kind_on, "kind_on_edge", SlotState::On(State::Rest)),
        ];
        for (kind, name, state) in kinds {
            if let Some(kind) = kind {
                self.kind_style(walk.tokens(), kind).edge.visit_colors_at(&at.field(name), state, walk);
            }
        }
    }
}

/// A component's text.
#[derive(Clone, Debug, PartialEq, crate::style::StyleColors)]
#[non_exhaustive]
pub struct TextLook {
    /// The type role.
    pub role: TypeRole,
    /// The text colour per state.
    pub color: Stateful<StyleColor>,
    /// The fill the text is painted on when that is not the component's surface fill.
    pub ground: Option<Stateful<StyleColor>>,
}

impl TextLook {
    /// A text look.
    pub fn new(role: TypeRole, color: Stateful<StyleColor>) -> Self {
        TextLook { role, color, ground: None }
    }

    /// Declares the fill the text is painted on, for a text that sits on a part's own fill.
    pub fn on(mut self, ground: Stateful<StyleColor>) -> Self {
        self.ground = Some(ground);
        self
    }
}

/// A component's icon.
#[derive(Clone, Debug, PartialEq, crate::style::StyleColors)]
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
    /// `accent.solid` on a `line.outline` groove: VectorCraft's.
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
    /// The thumb at the bar's whole thickness on a tinted track in every state: FilmCraft's.
    Solid,
}

/// A value track: a groove with the part a value fills over it, and the marks and ticks along it. A slider, a
/// range slider, a thumb row and a progress bar paint the same track.
#[derive(Clone, Debug, PartialEq, crate::style::StyleColors)]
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
#[derive(Clone, Copy, Debug, PartialEq, crate::style::StyleColors)]
#[non_exhaustive]
pub struct FocusLook {
    /// The ring stroke.
    pub stroke: Stroke,
    /// How far the ring sits outside the shape.
    pub offset: f32,
}

impl FocusLook {
    /// A focus look.
    pub const fn new(stroke: Stroke, offset: f32) -> Self {
        FocusLook { stroke, offset }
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

    /// Every colour the style holds, by slot and state, in field order. The derive walks each field that holds
    /// colours ([`StyleColors`]); a hand-written style visits nothing.
    fn visit_colors(&self, walk: &mut ColorWalk<'_>) {
        let _ = walk;
    }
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

/// Where a colour sits in a style: the field path from the style down to the colour, as a chain of steps that lives
/// on the stack while a walk runs. It reads `surface.fill`, `face.muted`, `fills[2]`.
#[derive(Clone, Copy, Debug)]
pub struct SlotPath<'a> {
    parent: Option<&'a SlotPath<'a>>,
    step: SlotStep,
}

#[derive(Clone, Copy, Debug)]
enum SlotStep {
    Root,
    Field(&'static str),
    Index(usize),
}

impl<'a> SlotPath<'a> {
    /// The style itself.
    pub const ROOT: SlotPath<'static> = SlotPath { parent: None, step: SlotStep::Root };

    /// The field `name` under this path.
    pub fn field(&'a self, name: &'static str) -> SlotPath<'a> {
        SlotPath { parent: Some(self), step: SlotStep::Field(name) }
    }

    /// The item `index` of the array or tuple at this path.
    pub fn index(&'a self, index: usize) -> SlotPath<'a> {
        SlotPath { parent: Some(self), step: SlotStep::Index(index) }
    }

    fn is_root(&self) -> bool {
        matches!(self.step, SlotStep::Root)
    }
}

impl fmt::Display for SlotPath<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if let Some(parent) = self.parent {
            fmt::Display::fmt(parent, f)?;
        }
        match self.step {
            SlotStep::Root => Ok(()),
            SlotStep::Field(name) if self.parent.is_some_and(|parent| !parent.is_root()) => write!(f, ".{name}"),
            SlotStep::Field(name) => f.write_str(name),
            SlotStep::Index(index) => write!(f, "[{index}]"),
        }
    }
}

impl PartialEq<str> for SlotPath<'_> {
    fn eq(&self, other: &str) -> bool {
        /// Takes each piece written off the front of `rest`, failing at the first piece that differs.
        struct Rest<'s>(&'s str);
        impl fmt::Write for Rest<'_> {
            fn write_str(&mut self, piece: &str) -> fmt::Result {
                self.0 = self.0.strip_prefix(piece).ok_or(fmt::Error)?;
                Ok(())
            }
        }
        let mut rest = Rest(other);
        fmt::write(&mut rest, format_args!("{self}")).is_ok() && rest.0.is_empty()
    }
}

impl PartialEq<&str> for SlotPath<'_> {
    fn eq(&self, other: &&str) -> bool {
        <Self as PartialEq<str>>::eq(self, other)
    }
}

/// The state a colour of a style belongs to.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum SlotState {
    /// A plain colour, the same in every state.
    Any,
    /// A state of a `Stateful`'s off looks.
    Off(State),
    /// A state of a `Stateful`'s on looks (selected or checked).
    On(State),
    /// A `Stateful`'s flag look, shown while every one of the flags is set.
    When(Flags),
}

impl SlotState {
    /// The state in short words: `hover`, `on`, `on hover`, or flag names joined by `+` (`selected`, `focus visible`);
    /// none for a plain colour and the off rest look.
    pub fn words(self) -> Option<String> {
        match self {
            SlotState::Any | SlotState::Off(State::Rest) => None,
            SlotState::Off(state) => Some(state.name().to_owned()),
            SlotState::On(State::Rest) => Some("on".to_owned()),
            SlotState::On(state) => Some(format!("on {}", state.name())),
            SlotState::When(flags) => Some(flags.iter_names().map(|(name, _)| name.to_lowercase().replace('_', " ")).collect::<Vec<_>>().join("+")),
        }
    }
}

/// One colour of a style: where it sits, the state it belongs to, and its value.
#[derive(Clone, Copy, Debug)]
#[non_exhaustive]
pub struct ColorSlot<'a> {
    /// The field path, `surface.fill`.
    pub slot: &'a SlotPath<'a>,
    /// The state.
    pub state: SlotState,
    /// The colour.
    pub color: StyleColor,
}

/// A walk over the colours of a style made under the token set `tokens`: a look that names a part the paint resolves
/// from tokens (a [`SurfaceLook`]'s surface kinds) resolves it in `tokens` and gives its colours too.
pub struct ColorWalk<'w> {
    tokens: &'w super::UiTokens,
    out: &'w mut dyn FnMut(ColorSlot<'_>),
}

impl<'w> ColorWalk<'w> {
    /// A walk over a style made under `tokens` that calls `out` with each colour.
    pub fn new(tokens: &'w super::UiTokens, out: &'w mut dyn FnMut(ColorSlot<'_>)) -> Self {
        ColorWalk { tokens, out }
    }

    /// The token set the walked style was made under.
    pub fn tokens(&self) -> &'w super::UiTokens {
        self.tokens
    }

    /// Gives one colour.
    pub fn color(&mut self, slot: ColorSlot<'_>) {
        (self.out)(slot);
    }
}

/// A type that holds style colours, walked by `ComponentStyle::visit_colors`. `#[derive(ComponentStyle)]` and
/// `#[derive(StyleColors)]` write it from the fields; a field holding a nested look that implements it is marked
/// `#[style(colors)]`.
#[diagnostic::on_unimplemented(
    message = "`{Self}` does not list its style colours",
    note = "derive `StyleColors` on the nested look, or leave the field unmarked if it holds no colour"
)]
pub trait StyleColors {
    /// Gives `walk` every colour under `at`; `state` is the state of the enclosing `Stateful`, `SlotState::Any`
    /// outside one.
    fn visit_colors_at(&self, at: &SlotPath<'_>, state: SlotState, walk: &mut ColorWalk<'_>);
}

impl StyleColors for StyleColor {
    fn visit_colors_at(&self, at: &SlotPath<'_>, state: SlotState, walk: &mut ColorWalk<'_>) {
        walk.color(ColorSlot { slot: at, state, color: *self });
    }
}

/// A raw colour in a style; a token's colour traces like a `StyleColor`.
impl StyleColors for Color32 {
    fn visit_colors_at(&self, at: &SlotPath<'_>, state: SlotState, walk: &mut ColorWalk<'_>) {
        walk.color(ColorSlot { slot: at, state, color: StyleColor(*self) });
    }
}

/// The stroke's colour, at the stroke's own path.
impl StyleColors for Stroke {
    fn visit_colors_at(&self, at: &SlotPath<'_>, state: SlotState, walk: &mut ColorWalk<'_>) {
        walk.color(ColorSlot { slot: at, state, color: StyleColor(self.color) });
    }
}

/// The shadow's colour, at the shadow's own path.
impl StyleColors for egui::Shadow {
    fn visit_colors_at(&self, at: &SlotPath<'_>, state: SlotState, walk: &mut ColorWalk<'_>) {
        walk.color(ColorSlot { slot: at, state, color: StyleColor(self.color) });
    }
}

impl<T: StyleColors> StyleColors for Option<T> {
    fn visit_colors_at(&self, at: &SlotPath<'_>, state: SlotState, walk: &mut ColorWalk<'_>) {
        if let Some(value) = self {
            value.visit_colors_at(at, state, walk);
        }
    }
}

impl<T: StyleColors, const N: usize> StyleColors for [T; N] {
    fn visit_colors_at(&self, at: &SlotPath<'_>, state: SlotState, walk: &mut ColorWalk<'_>) {
        for (index, value) in self.iter().enumerate() {
            value.visit_colors_at(&at.index(index), state, walk);
        }
    }
}

impl<A: StyleColors, B: StyleColors> StyleColors for (A, B) {
    fn visit_colors_at(&self, at: &SlotPath<'_>, state: SlotState, walk: &mut ColorWalk<'_>) {
        self.0.visit_colors_at(&at.index(0), state, walk);
        self.1.visit_colors_at(&at.index(1), state, walk);
    }
}

impl<A: StyleColors, B: StyleColors, C: StyleColors> StyleColors for (A, B, C) {
    fn visit_colors_at(&self, at: &SlotPath<'_>, state: SlotState, walk: &mut ColorWalk<'_>) {
        self.0.visit_colors_at(&at.index(0), state, walk);
        self.1.visit_colors_at(&at.index(1), state, walk);
        self.2.visit_colors_at(&at.index(2), state, walk);
    }
}

/// A size beside colours in a tuple (a ring's width) holds none.
impl StyleColors for f32 {
    fn visit_colors_at(&self, _: &SlotPath<'_>, _: SlotState, _: &mut ColorWalk<'_>) {}
}

/// Every state the value holds: the off looks, the on looks when there are any, then the flag looks in order. The
/// enclosing state is replaced, since a style holds one level of `Stateful`.
impl<T: StyleColors> StyleColors for Stateful<T> {
    fn visit_colors_at(&self, at: &SlotPath<'_>, _state: SlotState, walk: &mut ColorWalk<'_>) {
        let mut states = |looks: &States<T>, of: fn(State) -> SlotState| {
            for (state, value) in
                [(State::Rest, &looks.rest), (State::Hover, &looks.hover), (State::Pressed, &looks.pressed), (State::Disabled, &looks.disabled)]
            {
                value.visit_colors_at(at, of(state), walk);
            }
        };
        states(&self.off, SlotState::Off);
        if let Some(on) = &self.on {
            states(on, SlotState::On);
        }
        for (mask, value) in &self.when {
            value.visit_colors_at(at, SlotState::When(mask.0), walk);
        }
    }
}
