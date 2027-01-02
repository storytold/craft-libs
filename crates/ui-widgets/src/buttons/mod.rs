//! `Button`, `IconButton`, `ToggleButton`, `SplitButton`, `Link` and `CommandSearch`.

pub mod button;
pub mod command_search;
pub(crate) mod face;
pub mod icon_button;
pub mod link;
pub mod split_button;
#[cfg(feature = "suite")]
pub(crate) mod stories;
pub mod toggle_button;
mod words;

use crate::contract::MemoProps;
use crate::runtime::env::EnvValue;

pub use button::{Button, ButtonChord, ButtonOutput, ButtonStyle};
pub use command_search::{CommandSearch, CommandSearchStyle};
pub use face::{Arrangement, IconFace, icon_face};
pub use icon_button::{IconButton, IconButtonShape, IconButtonStyle, PopupMark, PressFocus};
pub use link::{Link, LinkStyle};
pub use split_button::{SplitButton, SplitButtonStyle, SplitMenu, SplitMenuEnablement, SplitOutput};
pub use toggle_button::{ToggleButton, ToggleButtonOutput, ToggleButtonStyle};
pub use words::ButtonWords;

/// How much of a ribbon group's content is shown. A group sets it for its content through `Overrides::values`, and
/// styles and measurements keyed on the env follow a change.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, EnvValue, MemoProps)]
#[env(style)]
#[non_exhaustive]
pub enum GroupLevel {
    /// Every control at full size, with its label.
    #[default]
    Full,
    /// Buttons drop their labels.
    Compact,
    /// The group is collapsed into one button.
    Collapsed,
}

/// How a `Link` that stands alone marks itself beside its colour. An app sets it once at its root (`RootEnv::values`);
/// an enabled link in a sentence or on the inverse surface stays underlined. A link shown `as_label` follows the
/// app's `LinkLabelLook` in its place.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, EnvValue, MemoProps)]
#[env(style)]
#[non_exhaustive]
pub enum LinkLook {
    /// Underlined, so colour is not its only cue.
    #[default]
    Underlined,
    /// Underlined only while the pointer is over the link or the link shows the focus ring. It keeps the room of the line
    /// at rest, so nothing moves when the line appears. At high contrast an enabled link stays underlined.
    Hovered,
    /// The link colour alone, as a list of links under its heading on a start page (VectorCraft's).
    Plain,
}

/// Where controls are shown. A ribbon group sets `Ribbon` for its content (and for its collapsed button and the
/// popover that holds its content), and styles keyed on the env follow it:
///
/// - a `Button`, `SplitButton` or `ToggleButton` that asks for no variant (or for the default `Variant::SECONDARY`)
///   draws flat at rest, as the ghost variant: no edge and no fill until the pointer is over it or presses it, and a
///   toggle shows the on plate while on; a flat button's sides take the control's padding (`space.pad.control`), not
///   its corner round;
/// - a `ComboBox` is as wide as its widest option and its chevron, not a field length, and a font picker is a short
///   field (`size.length.short`) whichever family it shows.
///
/// A page's side menu (a File page's list of pages) sets `SideMenu` for its rows: a `Button` there shows its label in
/// the large body role (`TypeRole::BodyLarge`), with `space.pad.segment` above and below it and `space.pad.roomy`
/// at its sides, so the menu reads as a list of places rather than a row of controls. A `List`'s rows there take the
/// same place look (a page's own list of places beside its content: Open's places, Export's tasks): the large body
/// role and icon, roomy sides, and `space.pad.segment` above and below the line.
///
/// A page's call to action (a start page's primary link) sets `CallToAction`: a `Button` there stands
/// `size.page.action` high, its label strong.
///
/// A start page's New and Open stand in `PageAction`: a `Button` there stands at least `size.page.button` high, with at
/// least `size.page.button_side` at each side of its label.
///
/// Controls in `OverPicture` use ghost faces for their default and secondary variants, so picture content remains
/// visible around the controls until interaction reveals their surfaces.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, EnvValue, MemoProps)]
#[env(style)]
#[non_exhaustive]
pub enum ControlPlace {
    /// Anywhere but a ribbon: each control's own look and length.
    #[default]
    Standard,
    /// In a ribbon group.
    Ribbon,
    /// In a page's side menu.
    SideMenu,
    /// A page's call to action.
    CallToAction,
    /// A start page's New and Open.
    PageAction,
    /// Over document pictures, with flat controls that reveal their surface on interaction.
    OverPicture,
    /// In a rack of dense rows, as a mixer strip's effect and send slots: a button is a caption line and
    /// `space.gap.tight` high, its label in the caption role, so a strip shows its slots at a glance.
    Rack,
    /// A page's commit buttons at its foot (FilmCraft's Export page: Send to Queue and Export): a `Button` there stands
    /// a control and the control pad high, with the roomy pad at each side of its strong label.
    PageCommit,
}

/// How an icon button, a toggle button or a segment that is on shows it. A tool rail sets it for its buttons (`ToolRail::active_look`),
/// so the current tool can show the look an app's tools had; an app sets it at its root (`RootEnv::values`) for its
/// segmented pickers as well.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, EnvValue, MemoProps)]
#[env(style)]
#[non_exhaustive]
pub enum ActiveLook {
    /// The accent's soft fill and edge, with the accent's text colour.
    #[default]
    Accent,
    /// The pressed state's fill with no edge, and the glyph in the normal text colour.
    Pressed,
    /// The `surface.control` fill with no edge, and the glyph in the normal text colour: the open panel's icon of a
    /// dock in VectorCraft 0.24's block look (`PanelTabLook::Block`).
    Control,
    /// The `surface.inverse` fill with no edge, and the glyph in `text.on_inverse`: a light tile with a dark glyph on a
    /// dark theme, and the reverse on a light one. It stands apart from the surface by lightness, not by a tint, so
    /// it reads where the selection fill is too faint to: a dock rail's open panel (`DockConfig::rail_active_look`).
    Inverted,
    /// The accent's solid fill with no edge, and the glyph in the text colour that reads on it: a solid accent
    /// button's look: FilmCraft's current tool, a filled accent square with a white glyph. A labelled
    /// [`ToggleButton`] that asks for it is a tile, as tight as a small control with its label centred: a track's
    /// name on its targeting switch. An icon-only switch with a status tone uses that tone for
    /// its glyph at rest and its tile while on.
    Solid,
    /// No plate or edge: the glyph alone, in the accent's text colour while on. A row's own small toggle whose glyph
    /// is the control (a keyframe stopwatch). A segment that is on keeps the pressed fill, so it still reads as chosen.
    /// A labelled toggle with a [`SwitchMeaning`] lit in its tone (`SwitchTones::Status`) keeps its face and its
    /// label's colour and lights only its glyph in the tone (a labelled Record pill's dot).
    Ink,
    /// Keep the button's own fill and edge while lighting its glyph with the theme's accent indicator.
    /// A segment uses its pressed fill so it remains distinguishable.
    Indicator,
    /// No plate or edge: the glyph alone, in its own colour on and off; the toggle's on icon tells the states apart (an
    /// effect's on/off switch, `fx` and a struck-out `fx`). A segment that is on keeps the pressed fill.
    Bare,
}

/// How a toggle button that shows a text label shows that it is on, where an app's labelled toggles had another on
/// look than its icon toggles (FilmCraft's labelled toggles are a solid accent tile, its icon toggles the pressed
/// fill). An app sets it once at its root (`RootEnv::values`); unset, a labelled toggle takes the scope's
/// [`ActiveLook`] as an icon toggle does. A toggle's own `active_look` and a [`SwitchMeaning`]'s tone win over it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, EnvValue, MemoProps)]
#[env(style)]
#[non_exhaustive]
pub struct TextToggleLook {
    /// The labelled toggles' own on look; none takes the scope's [`ActiveLook`].
    pub look: Option<ActiveLook>,
    /// The labelled toggles are flat while off, their label alone with no plate or edge until the pointer is over them,
    /// as a ribbon's are. The default face uses the secondary button outline.
    pub flat: bool,
    /// Use a filled neutral face at rest in standard contrast.
    filled: bool,
}

impl TextToggleLook {
    /// Labelled toggles that show on as `look`.
    pub const fn new(look: ActiveLook) -> Self {
        TextToggleLook { look: Some(look), flat: false, filled: false }
    }

    /// The same look, flat while off.
    #[must_use]
    pub const fn flat(mut self) -> Self {
        self.flat = true;
        self.filled = false;
        self
    }

    /// Separate adjacent labels by a neutral fill in place of a resting outline.
    #[must_use]
    pub const fn filled(mut self) -> Self {
        self.flat = false;
        self.filled = true;
        self
    }
}

/// What a toggle switches, where that has a colour of its own in some apps: a track's or a mixer strip's Mute and Solo,
/// and Record (a strip's record arm, a transport's Record). The host says what the switch is
/// (`ToggleButton::meaning`); whether it shows in a colour of its own is the app's choice ([`SwitchTones`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum SwitchMeaning {
    /// Silences a track or a strip.
    Mute,
    /// Plays a track or a strip alone.
    Solo,
    /// Records, or arms a track for recording.
    Record,
}

impl SwitchMeaning {
    /// The status tone the meaning lights in under [`SwitchTones::Status`]: Mute the good tone, Solo the warning
    /// tone, Record the bad one.
    pub fn tone(self) -> craft_theme::variant::Tone {
        use craft_theme::variant::Tone;
        match self {
            SwitchMeaning::Mute => Tone::Good,
            SwitchMeaning::Solo => Tone::Warn,
            SwitchMeaning::Record => Tone::Bad,
        }
    }
}

/// How a toggle with a [`SwitchMeaning`] shows that it is on. An app sets it once at its root (`RootEnv::values`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, EnvValue, MemoProps)]
#[env(style)]
#[non_exhaustive]
pub enum SwitchTones {
    /// As every other toggle: the on look of the place (`ActiveLook`).
    #[default]
    Accent,
    /// The meaning's status tone ([`SwitchMeaning::tone`]) as a solid fill with its ink, no edge: Mute lights green,
    /// Solo yellow and Record red, as audio and video editors draw them. A labelled switch is a small square tile,
    /// filled neutral with no edge at rest (as `PushButtonLook::Filled`), so a strip's M, S and R sit in a tight row.
    /// The face still shows the state in its access
    /// state and, for a transport's Record, its own glyph, so the colour is not the only signal.
    Status,
    /// Reserve the recording tone for record switches alone. Mute and solo keep the usual on plate.
    RecordOnly,
}

/// The look of a push or split button that asks for no variant. An app sets it once at its root (`RootEnv::values`);
/// the default is the outline. A button that asks for a variant, `Variant::SECONDARY` included, keeps it; a ribbon's
/// flat look (`ControlPlace::Ribbon` or `ControlPlace::OverPicture`) wins over it, and toggles keep the outline.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, EnvValue, MemoProps)]
#[env(style)]
#[non_exhaustive]
pub enum PushButtonLook {
    /// The outline, filled only by state.
    #[default]
    Outline,
    /// The filled neutral tile with no edge at rest (`Emphasis::Filled`): VectorCraft's buttons.
    Filled,
}

/// The frame a push button draws. A button that names what a slot holds and opens the menu that changes it (an
/// effect slot of a mixer strip) reads as a closed dropdown, not as a push button.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum ButtonFrame {
    /// The variant's face.
    #[default]
    Face,
    /// The closed box of a dropdown picker (`StyleCx::dropdown`) in place of the neutral push face: the field's well
    /// and edge, the hover fill under the pointer, and the field's text ink. A button that asks for another variant
    /// (primary, ghost, danger) keeps that variant's face.
    Dropdown,
}

/// When a push button shows the default ring (`line.default_edge`), the mark of the button Enter presses now. A dialog
/// footer sets it on its buttons from the focus; every other button keeps `WhileFocused`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum DefaultRing {
    /// While the button has the focus, which takes Enter. Only a push face in the standard place (`ButtonFrame::Face`,
    /// `ControlPlace::Standard`) shows it: a dropdown's box, a ribbon's or a page's buttons and a side menu's rows are
    /// no dialog push buttons.
    #[default]
    WhileFocused,
    /// Always: the dialog's default button while the focused part leaves Enter untaken, in the disabled ink while
    /// disabled.
    Always,
    /// Never: Enter presses no button of the dialog, the focused one included (a question that holds Enter).
    Never,
}

/// The least size of a dialog's footer buttons, in points, over the size set's (`size.dialog.button` across and
/// `size.dialog.button_height` high): a dialog that keeps its old interface's buttons (FilmCraft's Preferences, 82 by
/// 30). Zero in either axis (the default) keeps the size set's.
#[derive(Clone, Copy, Debug, Default, PartialEq, EnvValue, MemoProps)]
#[env(style)]
pub struct DialogButtonSize(f32, f32);

impl DialogButtonSize {
    /// Buttons at least `width` across and exactly `height` high; zero keeps the size set's in that axis.
    pub const fn new(width: f32, height: f32) -> Self {
        DialogButtonSize(width, height)
    }

    /// The least width, `0` for the size set's.
    pub const fn width(self) -> f32 {
        self.0
    }

    /// The height, `0` for the size set's.
    pub const fn height(self) -> f32 {
        self.1
    }
}

impl std::hash::Hash for DialogButtonSize {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        // (lengths folded into the style key by their bits: `f32` has no `Hash` of its own)
        std::hash::Hash::hash(&self.0.to_bits(), state);
        std::hash::Hash::hash(&self.1.to_bits(), state);
    }
}

/// The filled neutral variant a push button takes under [`PushButtonLook::Filled`]: `surface.control` with no edge at
/// rest.
pub const FILLED: craft_theme::Variant = craft_theme::Variant::look(craft_theme::Emphasis::Filled, craft_theme::variant::Tone::Neutral);

/// A message box's accepting button (`DialogButtonLook::Pill`): the primary look with fully round ends.
pub const PILL_ACCEPT: craft_theme::Variant =
    craft_theme::Variant::Custom(craft_theme::CustomVariant::new::<button::ButtonStyleKey>("craft_ui.pill-accept", pill_accept_look));

/// A message box's other buttons (`DialogButtonLook::Pill`): the neutral outline with fully round ends.
pub const PILL_OUTLINE: craft_theme::Variant =
    craft_theme::Variant::Custom(craft_theme::CustomVariant::new::<button::ButtonStyleKey>("craft_ui.pill-outline", pill_outline_look));

fn pill_accept_look(tokens: &craft_theme::Tokens) -> craft_theme::VariantLook {
    craft_theme::VariantLook::of(craft_theme::Emphasis::Primary, craft_theme::variant::Tone::Accent, tokens).radius(craft_theme::RadiusStep::Full)
}

fn pill_outline_look(tokens: &craft_theme::Tokens) -> craft_theme::VariantLook {
    craft_theme::VariantLook::of(craft_theme::Emphasis::Outline, craft_theme::variant::Tone::Neutral, tokens).radius(craft_theme::RadiusStep::Full)
}

/// The variant a push or split button that asks for none takes in `env` (`Component::default_variant`): the filled one
/// under [`PushButtonLook::Filled`], outside a ribbon or picture overlay.
pub(crate) fn push_default(env: &crate::runtime::env::Env) -> Option<craft_theme::Variant> {
    (env.get::<PushButtonLook>() == PushButtonLook::Filled && !matches!(env.get::<ControlPlace>(), ControlPlace::Ribbon | ControlPlace::OverPicture))
        .then_some(FILLED)
}

/// The style context a push, split or labelled toggle button draws in: in a ribbon the secondary variant becomes the
/// ghost one, so the button is flat at rest; over a picture it is flat as well (`over_picture`); any other variant
/// stays as it is.
pub(crate) fn placed<'a>(cx: &crate::style::StyleCx<'a>) -> crate::style::StyleCx<'a> {
    if cx.variant == craft_theme::Variant::SECONDARY && cx.env::<ControlPlace>() == ControlPlace::Ribbon {
        cx.with_variant(craft_theme::Variant::GHOST)
    } else {
        over_picture(cx)
    }
}

/// The style context a control draws in over a picture (`ControlPlace::OverPicture`): the secondary and ghost
/// variants become the flat over-picture look, whose label and glyph take the `text.on_picture` ink of the picture's scrim
/// where the ghost's would take the panel's.
pub(crate) fn over_picture<'a>(cx: &crate::style::StyleCx<'a>) -> crate::style::StyleCx<'a> {
    let neutral = cx.variant == craft_theme::Variant::SECONDARY || cx.variant == craft_theme::Variant::GHOST;
    if neutral && cx.env::<ControlPlace>() == ControlPlace::OverPicture { cx.with_variant(OVER_PICTURE_FLAT) } else { *cx }
}

/// The flat look of a control over a picture: the ghost's fills and shape, with the label and glyph in `text.on_picture`.
const OVER_PICTURE_FLAT: craft_theme::Variant =
    craft_theme::Variant::Custom(craft_theme::CustomVariant::new::<ControlPlace>("craft_ui.over-picture-flat", over_picture_flat));

fn over_picture_flat(tokens: &craft_theme::Tokens) -> craft_theme::VariantLook {
    let mut look = craft_theme::VariantLook::of(craft_theme::variant::Emphasis::Ghost, craft_theme::variant::Tone::Neutral, tokens);
    let ink = tokens.color.text.on_picture;
    let text = craft_theme::States::new(ink, ink, ink, look.text.disabled);
    (look.text, look.muted) = (text, text);
    look
}

/// The icon sides of the buttons in a ribbon (`ControlPlace::Ribbon`), in points: `large` for a stacked button's
/// leading icon, `small` for every other button's icon and an icon-only button's glyph. A side of 0 keeps the
/// framework's: `size.icon.lg` (or the control's icon, when larger) for a stacked icon, the control's icon or glyph
/// for the rest. An app whose ribbon draws its icons larger than its other controls sets it on the ribbon
/// (`Ribbon::look`); outside a ribbon it changes nothing. Stacked labels use `one_line` as their unbroken character
/// limit (0 keeps the framework's limit). Groups can omit their visible titles with `untitled` while keeping their
/// accessible names, and `body` chooses the group row's surface.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, EnvValue, MemoProps)]
#[env(style)]
#[non_exhaustive]
pub struct RibbonLook {
    /// A stacked button's leading icon.
    pub large: u8,
    /// Every other button's icon and glyph.
    pub small: u8,
    /// The room a menu arrow after a label takes. Set, the ribbon's buttons draw that arrow as the small filled
    /// triangle right after their label, as the old ribbon drew it, in place of the stroked chevron.
    pub arrow: u8,
    /// The height of a one-line control (a non-stacked button, a check box, a field), so three of them, a tight gap
    /// apart, fill the ribbon's body (the old ribbon's 22-point pitch); 0 keeps the control's height.
    pub row: u8,
    /// The top and bottom inset of the group row inside its rules, in points: 0 keeps the framework's edge. The old
    /// ribbon's 4-point inner margin plus its 1-point rule is 5.
    pub row_pad: u8,
    /// The height of a group's title line, in points: 0 uses the caption role's line height. The old ribbon's label
    /// row was 18.
    pub title: u8,
    /// Whether a ribbon strip's tabs rest in the normal text colour, as the old ribbon's did, not the muted one.
    pub tab_ink: bool,
    /// The height of a ribbon strip's underline under the shown tab; 0 keeps the thick stroke.
    pub underline: u8,
    /// The surface behind the ribbon's group row.
    pub body: RibbonBody,
    /// Most characters a stacked ribbon label keeps on one line; 0 keeps 10.
    pub one_line: u8,
    /// Whether the ribbon's groups draw no title line.
    pub untitled: bool,
    /// How the group row fits a room narrower than its groups.
    pub fit: RibbonFit,
}

/// How a ribbon's group row fits a room narrower than its groups.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, MemoProps)]
#[non_exhaustive]
pub enum RibbonFit {
    /// Groups give up their labels, then fold into a button each, from the end, until the row fits; a row that still
    /// does not fit scrolls.
    #[default]
    Reduce,
    /// Every group keeps its full form and labels, and the row scrolls by its edge chevrons, as the old presentation
    /// ribbon did.
    Scroll,
}

/// How the ribbon's group row stands: no fill, a ruled band, or a raised card.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, MemoProps)]
#[non_exhaustive]
pub enum RibbonBody {
    /// No fill.
    #[default]
    Plain,
    /// A lighter ruled fill.
    Band,
    /// A raised, rounded, inset card.
    Card,
}

impl RibbonLook {
    /// Stacked icons `large` points square and the others `small`; 0 keeps the framework's side.
    pub const fn new(large: u8, small: u8) -> Self {
        RibbonLook {
            large,
            small,
            arrow: 0,
            row: 0,
            row_pad: 0,
            title: 0,
            tab_ink: false,
            underline: 0,
            body: RibbonBody::Plain,
            one_line: 0,
            untitled: false,
            fit: RibbonFit::Reduce,
        }
    }

    /// How the group row fits a room narrower than its groups.
    pub const fn fit(mut self, fit: RibbonFit) -> Self {
        self.fit = fit;
        self
    }

    /// The group row `row_pad` points in from its rules at the top and bottom; 0 keeps the framework's edge.
    pub const fn row_pad(mut self, row_pad: u8) -> Self {
        self.row_pad = row_pad;
        self
    }

    /// A group's title line `title` points high; 0 uses the caption role's line height.
    pub const fn title(mut self, title: u8) -> Self {
        self.title = title;
        self
    }

    /// The strip's tabs in the normal text colour at rest, and its underline `underline` points high (0 keeps the
    /// thick stroke).
    pub const fn tabs(mut self, underline: u8) -> Self {
        self.tab_ink = true;
        self.underline = underline;
        self
    }

    /// The surface behind the ribbon's group row.
    pub const fn body(mut self, body: RibbonBody) -> Self {
        self.body = body;
        self
    }

    /// Most characters a stacked ribbon label keeps on one line; 0 keeps 10.
    pub const fn one_line(mut self, chars: u8) -> Self {
        self.one_line = chars;
        self
    }

    /// The ribbon's groups draw no title line.
    pub const fn untitled(mut self) -> Self {
        self.untitled = true;
        self
    }

    /// One-line controls (non-stacked buttons, check boxes, fields) `row` points high; 0 keeps the control's height.
    pub const fn row(mut self, row: u8) -> Self {
        self.row = row;
        self
    }

    /// Menu arrows as filled triangles in `arrow` points of room right after the label; 0 keeps the chevron.
    pub const fn arrow(mut self, arrow: u8) -> Self {
        self.arrow = arrow;
        self
    }
}

/// The height of a one-line control in `cx` (a non-stacked button, a check box, a field): a ribbon look's row height
/// (`RibbonLook::row`) in a ribbon, else `height`.
pub(crate) fn row_height(cx: &crate::style::StyleCx<'_>, height: f32) -> f32 {
    let look = cx.env::<RibbonLook>();
    if look.row > 0 && cx.env::<ControlPlace>() == ControlPlace::Ribbon { f32::from(look.row) } else { height }
}

/// The side of a non-stacked button's icon or glyph in `cx`: the ribbon's small side where one is set, else `side`.
pub(crate) fn small_icon(cx: &crate::style::StyleCx<'_>, side: f32) -> f32 {
    let small = cx.env::<RibbonLook>().small;
    if small > 0 && cx.env::<ControlPlace>() == ControlPlace::Ribbon { f32::from(small) } else { side }
}

/// Whether a button styled in `cx` is a ribbon's flat button: the ghost variant in a ribbon (`ControlPlace::Ribbon`).
pub(crate) fn flat_in_ribbon(cx: &crate::style::StyleCx<'_>) -> bool {
    cx.variant == craft_theme::Variant::GHOST && cx.env::<ControlPlace>() == ControlPlace::Ribbon
}
