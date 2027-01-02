//! What a side label is: its kind, glyph, layout, scheme, `SideLabel` and `Scrub`.

use crate::contract::Tooltip;
use crate::primitives::IconSpec;
use crate::runtime::access::scope::FieldLabelRole;
use crate::runtime::env::{EnvView, Label};
use crate::style::Hue;
use craft_behavior::{ColumnWidth, PartKey, PartRef, ValueDrag};
use std::sync::Arc;

/// How a side label is shown.
#[derive(Clone, Debug, Default, PartialEq)]
#[non_exhaustive]
pub enum LabelKind {
    /// The label's text.
    #[default]
    Text,
    /// No visible label: the text still names the control. In a body whose labelled rows share a label column, the
    /// row keeps the column, so its control starts in the control column, unless the app sets
    /// [`UncaptionedRows::Start`]. A label given content
    /// (`BodyCx::labelled_with`) shows the content alone, with the text as its tooltip.
    Hidden,
    /// An icon or a short text shown in place of the label; the text still names the control. Glyph labels share
    /// a column of their own, apart from the text labels'. The label's detail joins the description and is not shown.
    Glyph(GlyphLabel),
    /// A shorter text shown in place of the label ("H" for "Horizontal distortion"), as a text label in every other
    /// way: its column, colon, icon and detail. The label's text still names the control.
    Short(Label),
}

impl LabelKind {
    /// The text a visible text label shows: the short text of `Short`, else `text`.
    pub(super) fn shown<'a>(&'a self, text: &'a Label) -> &'a Label {
        match self {
            LabelKind::Short(short) => short,
            _ => text,
        }
    }
}

/// What a glyph label shows.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Glyph {
    Icon(IconSpec<'static>),
    Text(Label),
}

/// The visible form of a glyph label: an icon, or a short text such as "W" or "H". The accessible name stays the
/// label's `Common.label`.
#[derive(Clone, Debug, PartialEq)]
pub struct GlyphLabel {
    shown: Glyph,
    /// The text stands for a word caption ([`GlyphLabel::caption`]).
    pub(super) caption: bool,
}

impl GlyphLabel {
    /// Shows `icon`, as large as the control's icons.
    pub fn icon(icon: impl Into<IconSpec<'static>>) -> Self {
        GlyphLabel { shown: Glyph::Icon(icon.into()), caption: false }
    }

    /// Shows `text`, resolved in the scope's language.
    pub fn text(text: impl Into<Label>) -> Self {
        GlyphLabel { shown: Glyph::Text(text.into()), caption: false }
    }

    /// Shows `text` that stands for a word caption: X for the horizontal position, W for the width. It is a glyph text
    /// in every way, and under [`GlyphColon::Form`] it takes a form's colon as a word label does ("X:"). A glyph that
    /// is a mark of its own ("#" before a hex value, a colour channel's letter) is [`GlyphLabel::text`].
    pub fn caption(text: impl Into<Label>) -> Self {
        GlyphLabel { caption: true, ..GlyphLabel::text(text) }
    }

    /// What the label leaf draws: the icon, or the text resolved in `env`.
    pub(super) fn resolved(&self, env: EnvView<'_>) -> Glyph {
        match &self.shown {
            Glyph::Icon(icon) => Glyph::Icon(icon.clone()),
            Glyph::Text(text) => Glyph::Text(env.resolve(text)),
        }
    }
}

/// How the labelled rows under a container show their labels: set once on the container (`ContainerProps::labels`),
/// read by every label step under it until another container sets its own.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, crate::contract::MemoProps)]
#[non_exhaustive]
pub enum LabelScheme {
    /// A dialog or a form: a beside label sits against its control and ends with a colon; the control keeps its own
    /// width. In a bar a glyph text takes the colon as well ("X:"), and so does a glyph caption under
    /// [`GlyphColon::Form`].
    #[default]
    Form,
    /// An inspector: a beside label sits at the row's start with no colon, and its control fills the rest of the row.
    Inspector,
    /// A document dialog: a beside label starts at the row's start and ends with a colon, and its control follows it
    /// at once, at the control's own width. Labels share no column, so each row reads as one line.
    Inline,
}

impl crate::runtime::env::EnvValue for LabelScheme {
    fn root() -> Self {
        LabelScheme::Form
    }
}

/// Which glyph labels take the colon of a scheme whose word labels take one. An app sets it once at its root
/// (`RootEnv::values`); the default is [`GlyphColon::Bar`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, crate::contract::MemoProps)]
#[non_exhaustive]
pub enum GlyphColon {
    /// A glyph text takes the colon in a bar only ("X:"), and shows bare elsewhere.
    #[default]
    Bar,
    /// A glyph caption ([`GlyphLabel::caption`]) takes the colon wherever a word label does, so a form's X/Y/W/H read
    /// "X:"; every other glyph text keeps the bar's rule. VectorCraft's panels.
    Form,
}

impl crate::runtime::env::EnvValue for GlyphColon {
    fn root() -> Self {
        GlyphColon::Bar
    }
}

/// Whether a form row's caption that stands over its options (a radio group's caption line) takes the colon a beside
/// caption takes. An app sets it once at its root (`RootEnv::values`); the default is [`HeadCaptionColon::Bare`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, crate::contract::MemoProps)]
#[non_exhaustive]
pub enum HeadCaptionColon {
    /// The caption over the options reads as a heading, with no colon.
    #[default]
    Bare,
    /// The caption over the options takes the language's caption colon ("Override media colour space:"), as an app
    /// whose captions over a group read as field captions writes them.
    Colon,
}

impl crate::runtime::env::EnvValue for HeadCaptionColon {
    fn root() -> Self {
        HeadCaptionColon::Bare
    }
}

/// The ink of a field's label shown as a link ([`SideLabel::link`]), which opens its control's options. An app sets it
/// once at its root (`RootEnv::values`); the default is the link look's accent. [`LinkLabelLook`] says when it is
/// underlined. A free `Link` keeps the accent: one that opens options asks for `Tone::Neutral`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, crate::runtime::env::EnvValue, crate::contract::MemoProps)]
#[env(style)]
#[non_exhaustive]
pub enum LinkLabelInk {
    /// The link look (`StyleCx::link_look`): `accent.text`.
    #[default]
    Accent,
    /// `text.normal`, the ink of a `Link` in `Tone::Neutral`: VectorCraft's "Opacity:" and "Stroke" labels, as
    /// production drew them.
    Neutral,
}

/// Where a one-line link label ([`SideLabel::link`]) draws its underline. An app sets it once at its root
/// (`RootEnv::values`); the default is `Edge`. Neither changes the label's rect.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, crate::runtime::env::EnvValue, crate::contract::MemoProps)]
#[env(style)]
#[non_exhaustive]
pub enum LinkLabelUnderline {
    /// On the name's text box's bottom edge, where egui strokes an underlined span. The label's rect, which clips its
    /// paint, can stand shorter than that box, and then it cuts the underline away.
    #[default]
    Edge,
    /// On the text box's bottom edge or the rect's, whichever is higher, so the rect always holds it: VectorCraft's
    /// "Stroke" and "Opacity:" links, as production drew them.
    Inside,
}

/// When the links that label a control and open its options are underlined: a field's label shown as a link
/// ([`SideLabel::link`]) and a `Link` shown `as_label`. A label that is a glyph ([`LabelKind::Glyph`]) has no underline.
/// An app sets it once at its root (`RootEnv::values`); the default is `Underlined`. Neither changes the size of the
/// label or moves its text.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, crate::runtime::env::EnvValue, crate::contract::MemoProps)]
#[env(style)]
#[non_exhaustive]
pub enum LinkLabelLook {
    /// At rest as well, so the label reads as a link before the pointer is over it.
    #[default]
    Underlined,
    /// Only while the label is hovered, including while it holds a drag that has left its bounds. A `Link` is also
    /// underlined while it shows the focus ring. A field's label takes no keyboard focus. At high contrast an enabled
    /// label stays underlined. An enabled `Link` in a sentence or on the inverse surface also stays underlined.
    Hovered,
}

/// The ink of a side label's name, other than a link's ([`LinkLabelInk`]) and the text after a check box or a radio,
/// which reads at full ink. An app sets it once at its root (`RootEnv::values`); the default is the muted ink of a
/// caption that reads as secondary.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, crate::runtime::env::EnvValue, crate::contract::MemoProps)]
#[env(style)]
#[non_exhaustive]
pub enum CaptionInk {
    /// `text.muted`.
    #[default]
    Muted,
    /// `text.normal`, the ink of the values beside it: VectorCraft's field labels ("X:", "Angle:", "Opacity"), as
    /// production drew them.
    Normal,
    /// `text.faint`, quieter than the muted ink, so a readout's captions stand back from its values: FilmCraft's Info
    /// panel, as production drew it. A theme whose faint ink falls below text contrast on chrome, background, panel,
    /// dialog or popup surfaces keeps `text.muted`.
    Faint,
}

/// The ink of the text after a check box, a radio or a switch. An app sets it for the controls it wraps (`with_env`);
/// the default is the full ink. A disabled control's text stays the disabled ink either way.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, crate::runtime::env::EnvValue, crate::contract::MemoProps)]
#[env(style)]
#[non_exhaustive]
pub enum AfterInk {
    /// `text.normal`.
    #[default]
    Normal,
    /// `text.muted`, the theme's secondary text ink: the label after a control that reads as secondary (an app sets it per control, for example while the control is off).
    /// The label stays clickable, so a theme whose muted ink falls below text contrast on chrome, background, panel,
    /// dialog or popup surfaces keeps `text.normal`.
    Muted,
}

/// Whether the beside captions of a [`LabelScheme::Inline`] form share one column. Off (the default), each caption is
/// as wide as its own text and its control follows it at once. On, the captions keep to the row start in one column as
/// wide as the widest, so the controls after them line up (production's Rotate Pages dialog: Direction:, Pages: and
/// Rotate: in a column). Other schemes always share their column.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, crate::contract::MemoProps)]
pub struct CaptionColumn(bool);

impl CaptionColumn {
    /// The captions share one column.
    pub const SHARED: CaptionColumn = CaptionColumn(true);
    /// Each caption is as wide as its own text (the default).
    pub const OWN: CaptionColumn = CaptionColumn(false);

    /// Whether the captions share one column.
    pub const fn shared(self) -> bool {
        self.0
    }
}

impl crate::runtime::env::EnvValue for CaptionColumn {
    fn root() -> Self {
        CaptionColumn::OWN
    }
}

/// The least width of an inspector's shared label column ([`LabelScheme::Inspector`]), in points: the column is as wide
/// as its widest shown label but no narrower than this, so the values keep one place whatever rows are shown (a
/// section shut takes its labels out of the measure). Zero (the default) leaves the column measured from its labels.
/// An app or a panel sets it in the env above its inspector. The column's cap (half the room) still applies.
#[derive(Clone, Copy, Debug, Default, PartialEq, crate::contract::MemoProps)]
pub struct InspectorLabelColumn(f32);

impl InspectorLabelColumn {
    /// The column measured from its labels alone (the default).
    pub const MEASURED: InspectorLabelColumn = InspectorLabelColumn(0.0);

    /// A column at least `points` wide; a negative or non-finite width is none.
    pub fn at_least(points: f32) -> Self {
        InspectorLabelColumn(if points.is_finite() { points.max(0.0) } else { 0.0 })
    }

    /// The least width in points.
    pub const fn least(self) -> f32 {
        self.0
    }
}

impl crate::runtime::env::EnvValue for InspectorLabelColumn {
    fn root() -> Self {
        InspectorLabelColumn::MEASURED
    }
}

/// The least width of a form's shared caption column ([`LabelScheme::Form`]), in points, as
/// [`InspectorLabelColumn`] is an inspector's: the column is as wide as its widest shown caption but no narrower than
/// this, so a form with short captions keeps its controls where a fixed-column form had them (FilmCraft's export
/// settings). Zero (the default) leaves the column measured from its captions.
#[derive(Clone, Copy, Debug, Default, PartialEq, crate::contract::MemoProps)]
pub struct FormLabelColumn(f32);

impl FormLabelColumn {
    /// The column measured from its captions alone (the default).
    pub const MEASURED: FormLabelColumn = FormLabelColumn(0.0);

    /// A column at least `points` wide; a negative or non-finite width is none.
    pub fn at_least(points: f32) -> Self {
        FormLabelColumn(if points.is_finite() { points.max(0.0) } else { 0.0 })
    }

    /// The least width in points.
    pub const fn least(self) -> f32 {
        self.0
    }
}

impl crate::runtime::env::EnvValue for FormLabelColumn {
    fn root() -> Self {
        FormLabelColumn::MEASURED
    }
}

/// Where a row that shows no caption before its control starts in a form ([`LabelScheme::Form`]) whose labelled rows
/// share a label column: a check box row (its label after its mark) and a row whose label is hidden. An inspector's
/// row whose label is hidden stays in its value column under either. An app sets it once at its root
/// (`RootEnv::values`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, crate::contract::MemoProps)]
#[non_exhaustive]
pub enum UncaptionedRows {
    /// Past the label column, so its control lines up with the labelled rows' controls.
    #[default]
    ControlColumn,
    /// At the row's start, under the captions: FilmCraft's dialogs, as production drew them.
    Start,
}

impl crate::runtime::env::EnvValue for UncaptionedRows {
    fn root() -> Self {
        UncaptionedRows::ControlColumn
    }
}

/// Where a form's beside caption sits in the shared label column ([`LabelScheme::Form`]). A container sets it for what
/// it holds (`with_env`); the default stands each caption against its control.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, crate::contract::MemoProps)]
#[non_exhaustive]
pub enum CaptionAlign {
    /// At the column's end, against the control.
    #[default]
    End,
    /// In the column's middle: FilmCraft's export settings, as production centred them.
    Centre,
    /// At the column's start, the row's start: FilmCraft's AAF and OMF export settings, as production drew them.
    Start,
}

impl crate::runtime::env::EnvValue for CaptionAlign {
    fn root() -> Self {
        CaptionAlign::End
    }
}

/// Whether a form's word captions take the language's colon ([`LabelScheme::Form`]). A container sets it for what it
/// holds (`with_env`); the default takes it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, crate::contract::MemoProps)]
#[non_exhaustive]
pub enum CaptionColon {
    /// "Format:".
    #[default]
    Colon,
    /// "Format": FilmCraft's export settings, as production wrote them.
    Bare,
}

impl crate::runtime::env::EnvValue for CaptionColon {
    fn root() -> Self {
        CaptionColon::Colon
    }
}

/// The gap between a beside label's column and its control, outside a bar (a bar's labels keep `space.gap.item`). A
/// container sets it for what it holds (`with_env`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, crate::contract::MemoProps)]
#[non_exhaustive]
pub enum LabelGap {
    /// `space.gap.inline`: the label reads with its control, as in a panel or a dialog.
    #[default]
    Inline,
    /// `space.gap.section`: a page's property list, whose values stand in their own column apart from the names
    /// (DeckCraft's Info page).
    Section,
}

impl crate::runtime::env::EnvValue for LabelGap {
    fn root() -> Self {
        LabelGap::Inline
    }
}

/// How wide the control beside a form's label is ([`LabelScheme::Form`]). An app sets it once at its root
/// (`RootEnv::values`). An inspector's controls fill their rows whatever it says.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, crate::contract::MemoProps)]
#[non_exhaustive]
pub enum FormControls {
    /// Each control keeps its own width.
    #[default]
    Own,
    /// A select or a text field fills the width its label leaves, so a form's selects and text fields end at one
    /// edge; a number field, a button and every other control keep their own width. FilmCraft's dialogs, as
    /// production drew them.
    Fill,
}

impl crate::runtime::env::EnvValue for FormControls {
    fn root() -> Self {
        FormControls::Own
    }
}

/// Where a side label sits relative to its control.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
#[non_exhaustive]
pub enum FieldLayout {
    /// In a column before the control, above it when the row is too narrow.
    #[default]
    Beside,
    /// Above the control.
    Above,
    /// Above the control, at most this wide.
    Caption(CellWidth),
    /// After the control, as check box and radio labels sit: the control takes its narrowest width and the label
    /// follows it, on the end side under RTL. The row never stacks.
    After,
    /// On one line: the label at the start and the control in a cell of `size.length.number` at the control's size at
    /// the end, as a number field sits over its slider. The label elides before the cell. The row never stacks.
    Line,
    /// In the control's box at its start, in the slot a control that offers one shows it (a number field's leading
    /// adornment); the control takes the whole row. For a glyph label of a body that is one such control: the slot
    /// is the label's, so a drag on it scrubs a scrubbing label at any time. A control that offers no slot shows no
    /// label; the label still names it.
    Inside,
}

/// What a control shows in its slot for a side label with `FieldLayout::Inside` (`EnvView::inside_label`): the
/// glyph, the label's tooltip and whether a drag on the slot scrubs. The control declares the slot with
/// `PartsCx::label_part`.
#[derive(Clone, Debug, PartialEq)]
pub struct InsideLabel {
    glyph: Glyph,
    tooltip: Option<Tooltip>,
    scrubs: bool,
    hue: Option<Hue>,
}

impl InsideLabel {
    /// The part a control declares its slot as (`PartsCx::label_part`).
    pub const PART: PartKey = PartKey::new("inside_label");

    /// The glyph's icon, for an icon glyph.
    pub fn icon(&self) -> Option<&IconSpec<'static>> {
        match &self.glyph {
            Glyph::Icon(icon) => Some(icon),
            Glyph::Text(_) => None,
        }
    }

    /// The glyph's text, resolved in the scope's language, for a text glyph.
    pub fn text(&self) -> Option<&Label> {
        match &self.glyph {
            Glyph::Text(text) => Some(text),
            Glyph::Icon(_) => None,
        }
    }

    /// The label's tooltip, shown over the slot.
    pub fn tooltip(&self) -> Option<&Tooltip> {
        self.tooltip.as_ref()
    }

    /// A drag on the slot scrubs the control's value.
    pub fn scrubs(&self) -> bool {
        self.scrubs
    }

    /// The hue of an inside glyph, for the control that paints the slot.
    pub fn hue(&self) -> Option<Hue> {
        self.hue
    }
}

impl<'a> EnvView<'a> {
    /// The inside label the component shows in its slot, when it is the control of a side label with
    /// `FieldLayout::Inside`.
    pub fn inside_label(&self) -> Option<&'a InsideLabel> {
        self.inside_held().and_then(|held| held.downcast_ref())
    }
}

/// The inside label a control under `side` shows in its slot: `Some` for a glyph label with `FieldLayout::Inside`.
pub(crate) fn inside(env: EnvView<'_>, side: &SideLabel, enabled: bool) -> Option<Arc<InsideLabel>> {
    let LabelKind::Glyph(glyph) = &side.kind else { return None };
    (side.layout == FieldLayout::Inside)
        .then(|| Arc::new(InsideLabel { glyph: glyph.resolved(env), tooltip: side.tooltip.clone(), scrubs: side.scrub && enabled, hue: side.hue }))
}

/// The width of a caption's cell.
pub type CellWidth = ColumnWidth;

/// What a click on a control's side label does.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum LabelPress {
    /// A click focuses the control.
    #[default]
    Focus,
    /// The label shows in the link look, and a click reports to the control's host and leaves focus alone. It is no
    /// Tab stop of its own, and a drag still scrubs when `scrub` is on.
    Link,
}

/// What `ContainerProps.label` holds: how the label is shown and what it does. The text is `Common.label`.
#[derive(Clone, Debug, Default, PartialEq)]
#[non_exhaustive]
pub struct SideLabel {
    /// How the label is shown.
    pub kind: LabelKind,
    /// Where it sits.
    pub layout: FieldLayout,
    /// Whether it names or describes its control.
    pub role: FieldLabelRole,
    /// Dragging the label scrubs the control's value.
    pub scrub: bool,
    /// The label shows a dot at its end while the value differs from its reset value. Off unless a caller asks.
    pub reset_dot: bool,
    /// An icon before the text, as large as the control's icons.
    pub icon: Option<IconSpec<'static>>,
    /// A line after the text in the muted text colour. It joins the control's description, not its name.
    pub detail: Option<Label>,
    /// The label's tooltip, in place of its text: a hint a short or glyph label has no room for.
    pub tooltip: Option<Tooltip>,
    /// What a click on the label does.
    pub press: LabelPress,
    /// The colour the name (and an inside glyph) reads in, in place of the text tone.
    pub hue: Option<Hue>,
    /// The info mark's tooltip at the label's start.
    pub info: Option<Tooltip>,
    /// How many levels the row sits under the row it belongs to (a Hardness row under its culling switch, an option
    /// under its radio): 0 for a row of its own. See [`SideLabel::level`].
    pub level: u8,
    /// The access key the text underlines while Alt is held, never on macOS: the letter, and the character index in
    /// the shown text it sits on. Without an index, or where the character there does not type the letter (a
    /// translated text), the first character that types it takes the underline; a text without one shows none.
    pub access_key: Option<(char, Option<usize>)>,
}

/// The inset of a child row `level` levels deep: one child inset (`space.gap.section`) per level. The one inset role a
/// child field and a nested section or group share, so every nesting steps in by the same amount.
pub fn child_inset(tokens: &crate::style::UiTokens, level: u8) -> f32 {
    tokens.space.gap.section * f32::from(level)
}

impl SideLabel {
    /// The label step shows no label leaf: a hidden label without content, or one the control shows inside its box.
    /// A hidden label with `content` (`BodyCx::labelled_with`) shows the content alone.
    pub(super) fn shows_no_leaf(&self, content: bool) -> bool {
        (self.kind == LabelKind::Hidden && !content) || self.layout == FieldLayout::Inside
    }

    /// The label shows only its content: a hidden label with content. The text still names the control and is the
    /// content's tooltip.
    pub(super) fn content_only(&self, content: bool) -> bool {
        self.kind == LabelKind::Hidden && content
    }

    /// A text label beside its control that names it.
    pub const fn new() -> Self {
        SideLabel {
            kind: LabelKind::Text,
            layout: FieldLayout::Beside,
            role: FieldLabelRole::Names,
            scrub: false,
            reset_dot: false,
            icon: None,
            detail: None,
            tooltip: None,
            press: LabelPress::Focus,
            hue: None,
            info: None,
            level: 0,
            access_key: None,
        }
    }

    /// Makes the row a child `level` levels under the row it belongs to: its label starts [`child_inset`] in from
    /// where its neighbours' labels start, and a label after its control (a check box row) moves the control in with
    /// it. A shared label column grows to hold the inset, so the controls of a group stay in one column. In a form
    /// ([`LabelScheme::Form`]) a beside label at the default [`CaptionAlign::End`] sits against its control, so the
    /// inset does not show; at [`CaptionAlign::Centre`] or [`CaptionAlign::Start`] its text still starts the inset in.
    #[must_use]
    pub const fn level(mut self, level: u8) -> Self {
        self.level = level;
        self
    }

    /// The name (and an inside glyph) reads in `hue`; disabled keeps `text.disabled`.
    #[must_use]
    pub fn hue(mut self, hue: impl Into<Hue>) -> Self {
        self.hue = Some(hue.into());
        self
    }

    /// An info mark at the label's start; hover shows `info` under the row. It joins the description, takes no Tab stop
    /// and counts in the label column.
    #[must_use]
    pub fn info(mut self, info: impl Into<Tooltip>) -> Self {
        self.info = Some(info.into());
        self
    }

    /// How the label is shown.
    #[must_use]
    pub fn kind(mut self, kind: LabelKind) -> Self {
        self.kind = kind;
        self
    }

    /// Where the label sits.
    #[must_use]
    pub const fn layout(mut self, layout: FieldLayout) -> Self {
        self.layout = layout;
        self
    }

    /// Whether the label names or describes its control.
    #[must_use]
    pub const fn role(mut self, role: FieldLabelRole) -> Self {
        self.role = role;
        self
    }

    /// Shows the label as a link: a click reports to the control's host (`Cx::link_activated`) and leaves focus alone.
    #[must_use]
    pub const fn link(mut self) -> Self {
        self.press = LabelPress::Link;
        self
    }

    /// Lets a drag on the label scrub the control's value.
    #[must_use]
    pub const fn scrub(mut self, on: bool) -> Self {
        self.scrub = on;
        self
    }

    /// Shows a dot after the text while the control's value differs from its reset value; a click on it resets the value.
    #[must_use]
    pub const fn reset_dot(mut self, on: bool) -> Self {
        self.reset_dot = on;
        self
    }

    /// Shows `icon` before the text.
    #[must_use]
    pub fn icon(mut self, icon: impl Into<IconSpec<'static>>) -> Self {
        self.icon = Some(icon.into());
        self
    }

    /// Shows `detail` after the text, in the muted text colour, and adds it to the control's description.
    #[must_use]
    pub fn detail(mut self, detail: impl Into<Label>) -> Self {
        self.detail = Some(detail.into());
        self
    }

    /// Shows `tooltip` over the label in place of its text, and adds it to the label's description.
    #[must_use]
    pub fn tooltip(mut self, tooltip: impl Into<Tooltip>) -> Self {
        self.tooltip = Some(tooltip.into());
        self
    }

    /// Underlines the access key `letter` while Alt is held, on the character `at` of the shown text or, without it,
    /// the first that types the letter ([`SideLabel::access_key`]). The label only shows the letter; the host that
    /// owns the form handles the key.
    #[must_use]
    pub const fn access_key(mut self, letter: char, at: Option<usize>) -> Self {
        self.access_key = Some((letter, at));
        self
    }
}

/// How a drag changes a control's value: the drag maths over the control's number, and the sources a drag starts on
/// (`by_label`, `on_field`, `part`). A scrub with no source does nothing.
pub struct Scrub<V> {
    pub(crate) drag: ValueDrag,
    pub(crate) by_label: bool,
    pub(crate) on_field: bool,
    pub(crate) parts: Vec<(PartRef, ValueDrag)>,
    pub(crate) read: Arc<dyn Fn(&V) -> f64 + Send + Sync>,
    /// Makes a value of the number the drag reached, given the number it started from.
    pub(crate) write: Arc<dyn Fn(f64, f64) -> V + Send + Sync>,
    /// `write` for a drag on one of `parts`; `None` uses `write`.
    pub(crate) part_write: Option<Arc<dyn Fn(f64, f64) -> V + Send + Sync>>,
    /// `write` for a drag in steps, whichever source carries it; `None` uses `write`.
    pub(crate) stepped_write: Option<Arc<dyn Fn(f64) -> V + Send + Sync>>,
}

impl<V> Clone for Scrub<V> {
    fn clone(&self) -> Self {
        Scrub {
            drag: self.drag.clone(),
            by_label: self.by_label,
            on_field: self.on_field,
            parts: self.parts.clone(),
            read: Arc::clone(&self.read),
            write: Arc::clone(&self.write),
            part_write: self.part_write.clone(),
            stepped_write: self.stepped_write.clone(),
        }
    }
}

impl<V> Scrub<V> {
    /// A scrub by `drag`, reading the number a value holds with `read` and making a value of a number with `write`.
    /// Both may capture the control's decimals and step, so a scrubbed value is rounded the way the control rounds.
    pub fn new(drag: ValueDrag, read: impl Fn(&V) -> f64 + Send + Sync + 'static, write: impl Fn(f64) -> V + Send + Sync + 'static) -> Self {
        let write = Arc::new(move |_, number| write(number));
        Scrub { drag, by_label: false, on_field: false, parts: Vec::new(), read: Arc::new(read), write, part_write: None, stepped_write: None }
    }

    /// Makes a value of a number with `write`, which also gets the number the drag started from as its first argument,
    /// in place of the `write` given to `new`. For a write that rounds toward where the drag began rather than toward
    /// a fixed point.
    #[must_use]
    pub fn write_from_start(mut self, write: impl Fn(f64, f64) -> V + Send + Sync + 'static) -> Self {
        self.write = Arc::new(write);
        self
    }

    /// A drag on the control's side label scrubs, with or without the focus in the control; the label senses the
    /// drag from the pass after the control first declared it.
    #[must_use]
    pub fn by_label(mut self) -> Self {
        self.by_label = true;
        self
    }

    /// A drag on the part `part` scrubs by `drag`, with or without the focus in the control: a scrub handle, or an
    /// opener whose drag moves the value as far as its popup's control would.
    #[must_use]
    pub fn part(mut self, part: impl Into<PartRef>, drag: ValueDrag) -> Self {
        self.parts.push((part.into(), drag));
        self
    }

    /// Makes a value of a number a drag on a [`part`](Self::part) reached with `write`, which gets the number the drag
    /// started from and the one it reached; the other sources keep the scrub's own write. For a part whose drag has a
    /// narrower range than the control, so that rounding does not take the value past that range.
    #[must_use]
    pub fn part_write(mut self, write: impl Fn(f64, f64) -> V + Send + Sync + 'static) -> Self {
        self.part_write = Some(Arc::new(write));
        self
    }

    /// Makes a value of a number a stepped drag ([`ValueDrag::is_stepped`]) reached with `write`, on the label, the body
    /// and every [`part`](Self::part). Such a drag has rounded its number already, so `write` keeps it as it is, apart
    /// from the noise of a unit conversion; the scrub's other writes may round a number on its way.
    #[must_use]
    pub fn stepped_write(mut self, write: impl Fn(f64) -> V + Send + Sync + 'static) -> Self {
        self.stepped_write = Some(Arc::new(write));
        self
    }

    /// A drag on the control's body scrubs while its text part does not take the pointer: a field that is not in
    /// edit. A click enters edit, and in edit a drag selects text. The control must sense a drag.
    #[must_use]
    pub fn on_field(mut self) -> Self {
        self.on_field = true;
        self
    }
}
