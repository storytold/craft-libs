//! `Tab`: one tab of a strip, a label with an optional icon, detail, modified mark, close button and progress bar.
//!
//! Selection, the lead, the focus ring and the drag ghost belong to the collection that shows the tab; the tab draws
//! the look the item step gives it and reports what its own parts do. The strip gives the tab a rect: the tab's
//! measure is its natural width (`Proposal::Min` the room for the first letters of its title beside its icon and close
//! button; a panel tab's close button gives way to the letters, `TabKind::close_gives_way`), and a narrower rect cuts
//! the label first, then the detail, and shows the whole text as a tooltip.

use super::rules::{CloseSide, PanelTabLook, TabCloseLook, TabKind, close_side};
use super::words::TabWords;
use std::borrow::Cow;

/// The width, in digits of the label role, a document tab shows of its name at most.
const MAX_NAME_DIGITS: usize = 22;
use crate::buttons::IconButton;
use crate::buttons::icon_button::{MarkerStyle, paint_marker};
use crate::contract::{
    Access, Common, Component, Cx, ItemOutput, MeasureCx, Name, NoValue, Outcome, PaintUi, PartsCx, Pointer as _, Props as _, Role, SetPosition,
    Styled as _, WordSetCx as _,
};
use crate::display::Progress;
use crate::primitives::{IconSpec, PaintShape, RectSide, StrokeWidth, TextRun, Wrap};
use crate::runtime::env::{EnvView, Label};
use crate::style::{ComponentStyle, Flags, IconLook, RuleKind, Span, StyleColor, StyleCx, SurfaceLook, TextLook, UiTokens, grown};
use craft_behavior::layout_memory::measure_tolerance;
use craft_behavior::{Flow, IconId, Insets, Metrics, PartKey, Proposal, Sense};
use craft_theme::{Contrast, Rgba, Stateful, States, TypeRole};
use egui::{Pos2, Rect, Response, Vec2};

#[cfg(feature = "suite")]
pub(crate) mod stories;

/// The role of a tab in its strip.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum TabRole {
    /// An ordinary tab.
    #[default]
    Standard,
    /// A tab that appears with a selection: it takes the accent text colour, enters with motion and leaves through `Presence`.
    Contextual,
}

/// What a tab shows of its title and icon.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum TabShows {
    /// The title, after the icon where the tab has one.
    #[default]
    Title,
    /// The icon alone as a button. Compact document tabs retain the standard button width. The title stays the tab's
    /// accessible name and tooltip. A tab without an icon shows its title without side padding.
    Icon,
}

/// What a tab's own parts report, besides what the collection reads from the pointer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum TabPartEvent {
    /// The close button was pressed. A middle click is the strip's (`CollectionEvent::MiddleClick`).
    Close,
}

/// What a tab returns.
#[derive(Debug)]
#[non_exhaustive]
pub struct TabOutput {
    /// The tab's response.
    pub response: Response,
    /// What the tab's parts reported this pass.
    pub event: Option<TabPartEvent>,
}

impl Outcome for TabOutput {
    type Value = NoValue;

    fn response(&self) -> &Response {
        &self.response
    }
}

impl ItemOutput<TabPartEvent> for TabOutput {
    fn into_event(self) -> Option<TabPartEvent> {
        self.event
    }
}

const TEXT: PartKey = PartKey::new("text");
const CLOSE: PartKey = PartKey::new("close");
const PROGRESS: PartKey = PartKey::new("progress");

/// How many of a title's first letters a shrunk tab still shows, where its panel look sets none.
const MIN_LETTERS: usize = 3;

/// The modified mark of a tab whose look shows no marker dot for it.
const MARK: &str = "*";
/// [`MARK`] set off from the text before it by a space, for a tab with [`Tab::spaced_mark`].
const SPACED_MARK: &str = " *";
const CLOSE_REASON: &str = "The Close command closes the focused tab";

/// The padding on each side of a ribbon tab's label: the strip insets its sliding underline by it, so the underline
/// runs under the label.
pub(super) fn ribbon_pad(tokens: &UiTokens) -> f32 {
    tokens.space.gap.item + tokens.space.gap.tight
}

/// The type roles a tab's label measures and rests in: `(role, idle_role)`, the second where it differs. `strong` is a semibold document tab,
/// `title_width` the face its title takes, and `semibold_text` a text tab whose `TextTabLook` sets the shown label
/// semibold.
fn label_roles(key: &TabStyleKey, strong: bool, title_width: super::TabTitleWidth, semibold_text: bool) -> (TypeRole, Option<TypeRole>) {
    let (text_only, ribbon, filled) = (key.kind.text_only(), key.kind == TabKind::Ribbon, key.kind == TabKind::Filled);
    // A ribbon tab measures at the shown tab's semibold type, so showing a tab does not move its neighbours. A
    // semibold document tab's title is in the tab-title role (the condensed face where the app embeds it), or in the
    // label role under `TabTitleWidth::Regular`, where `label_text` sets it in the label's semibold face.
    let role = if ribbon {
        TypeRole::BodyStrong
    } else if text_only || filled {
        key.text_role.unwrap_or(if key.large || semibold_text { TypeRole::BodyStrong } else { TypeRole::Body })
    } else if key.large && key.kind != TabKind::Document {
        // A large document tab is only taller: its title keeps the type of a standard-size tab.
        TypeRole::Body
    } else if key.kind == TabKind::Panel && key.panel_look == PanelTabLook::PillCaption {
        TypeRole::SectionCaption
    } else if strong && title_width == super::TabTitleWidth::Condensed {
        TypeRole::TabTitle
    } else {
        TypeRole::Label
    };
    // A ribbon tab, and a semibold-shown text tab without its own role, rest in the regular weight but measure at the
    // semibold one, so showing a tab does not move its neighbours.
    let idle_role = (ribbon || (semibold_text && key.text_role.is_none())).then_some(TypeRole::Body);
    (role, idle_role)
}

/// The padding on each side of a tab's contents: a ribbon tab's, an even text tab's segment pad, none for another
/// text tab, and the control pad twice over for the others.
/// The height of a tab of `key`, its label in `role`; `face_side` is an icon tab's face, a tool button's square.
fn tab_height(cx: &StyleCx<'_>, key: &TabStyleKey, role: TypeRole, face_side: f32) -> f32 {
    let tokens = cx.tokens;
    let (space, size) = (&tokens.space, &tokens.size);
    // A ribbon tab is a bar's tab, its label in the middle of the old ribbon's 28-point strip (compact sizes) and
    // padded by an item and a tight gap on each side (10 points in the compact sizes, as the old ribbon padded them).
    if key.kind == TabKind::Ribbon {
        size.bar.tab + space.gap.tight
    } else if key.kind.text_only() {
        let line = tokens.typography.get(role).line_height + space.gap.tight + tokens.stroke.thick;
        cx.env::<super::TextTabHeight>().resolve(tokens, cx.control().height, line)
    } else if key.kind == TabKind::Filled {
        size.control.sm
    } else if key.kind == TabKind::Icon {
        face_side
    } else if key.large {
        size.bar.tab_large
    } else if key.kind == TabKind::Panel {
        size.panel_header
    } else if key.kind == TabKind::Document {
        cx.env::<super::DocumentTabHeight>().resolve(tokens, cx.env::<super::DocumentTabLook>())
    } else {
        size.bar.tab
    }
}

fn side_pad(tokens: &UiTokens, ribbon: bool, even: bool, text_only: bool) -> f32 {
    if ribbon {
        ribbon_pad(tokens)
    } else if even {
        tokens.space.pad.segment
    } else if text_only {
        0.0
    } else {
        2.0 * tokens.space.pad.control
    }
}

/// The side of the icon of a tab of `kind`.
fn icon_side(tokens: &UiTokens, kind: TabKind) -> f32 {
    if kind == TabKind::Icon { tokens.size.icon.md } else { tokens.size.icon.sm }
}

/// The sizes a tab takes from its kind and the tokens.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct Sizes {
    /// The width of the close button: `size.icon.md`. Under [`TabCloseLook::Glyph`] the button is a square, which stands out
    /// of a tab lower than it.
    pub close_box: f32,
    /// Room after a text tab's contents.
    pub tail: f32,
    /// The type roles of the label and the detail that `label_line` and `detail_line` are for.
    roles: (TypeRole, TypeRole),
    /// The height of the label's line, from the role of `TabStyle::label` (`laid_out`).
    label_line: f32,
    /// The height of the detail's line, from the role of `TabStyle::detail` (`laid_out`).
    detail_line: f32,
    /// The marker dot's diameter by the tokens.
    own_marker: f32,
    /// From the label's line down to the shown tab's underline: `space.gap.tight`.
    pub underline_gap: f32,
    /// How far the shown label's underline runs on past the label's end, into the tail.
    pub underline_run: f32,
    /// The height of the selected tab's indicator bar.
    pub indicator: f32,
    /// Whether the tab's kind shows its label alone, without a tab shape: the label then stands at the tab's top, not in its
    /// middle, unless `middle` is set.
    pub text_only: bool,
    /// Whether the shown tab underlines its own label: a text tab, a panel tab in [`PanelTabLook::Underline`] and a
    /// document tab in [`DocumentTabLook::Underline`](super::DocumentTabLook::Underline).
    pub underlined: bool,
    /// Whether the shown tab's underline lies on the tab's bottom edge under the label and the detail: a text tab taller
    /// than its line ([`TextTabHeight`](super::TextTabHeight)). Else it lies `underline_gap` under the label.
    pub underline_on_edge: bool,
    /// Whether the label stands in the middle of the tab's height: a ribbon tab, whose strip is a bar, and a text tab
    /// taller than its line.
    pub middle: bool,
    /// The label centred across the tab's width and, where the shown tab is underlined, the underline across the whole
    /// tab: an even or fill text tab ([`TabWidth::Even`](super::TabWidth::Even), [`TabWidth::Fill`](super::TabWidth::Fill)),
    /// and an icon tab that has no icon to show. Closed: the strip gives such tabs one width by the same kind and `TabWidth`.
    centred: bool,
}

/// The face an icon tab ([`TabKind::Icon`]) shows its icon on, in the middle of its pitch.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct Face {
    /// The face's side, a tool button's square. A smaller one leaves the tab as high as the style's `metrics` keep it.
    pub side: f32,
    /// The fill: clear at rest, `state.hover` under the pointer.
    pub fill: Stateful<StyleColor>,
    /// The edge around the shown tab's face: `accent.indicator`.
    pub edge: StyleColor,
    /// The corners: `shape.radius.sm`.
    pub radius: egui::CornerRadius,
}

impl TabStyle {
    /// `sizes`, with the lines as high as the type roles of `label` and `detail`, whose line heights `line` gives. They
    /// are the style's own unless an app changed a role.
    fn laid_out(&self, line: impl Fn(TypeRole) -> f32) -> Sizes {
        if (self.label.role, self.detail.role) == self.sizes.roles {
            return self.sizes;
        }
        Sizes { label_line: line(self.label.role), detail_line: line(self.detail.role), ..self.sizes }
    }
}

/// A tab's close glyph: its side and its ink at rest and under the pointer.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct CloseGlyph {
    /// The glyph's side, in a button `Sizes::close_box` wide: `size.icon.sm`.
    pub side: f32,
    /// The glyph at rest: `text.muted`.
    pub rest: StyleColor,
    /// The glyph under the pointer: `text.normal`.
    pub hover: StyleColor,
}

/// The look of a tab.
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct TabStyle {
    /// The fill of the selected tab and of a tab under the pointer; a text tab has none.
    #[style(surface)]
    pub surface: SurfaceLook,
    /// Padding, the least size and the gap between the icon, the label, the detail, the marker dot and the close button. A
    /// dock keeps the height of its own header for its panel tabs, and the shell's document tab bar its own height: set
    /// [`DocumentTabHeight`](super::DocumentTabHeight).
    #[style(metrics)]
    pub metrics: Metrics,
    /// The label: the text colour on the selected tab, muted on the others, also under the pointer. A ribbon tab's
    /// label is in the accent text colour when shown or contextual. Every tab measures in this role, so showing a tab does
    /// not move its neighbours. A ribbon tab, and a text tab without its own role whose [`TextTabLook`](super::TextTabLook)
    /// shows the label semibold, draw it in the body role while they are not shown, whatever the role here; a narrower role
    /// here cuts it.
    #[style(text)]
    pub label: TextLook,
    /// The label's type on a tab that is not shown, where it is not `label`'s: the regular weight of a ribbon tab and of a
    /// text tab whose shown label is semibold.
    #[style(closed = "the tab measures in the role of `label`, so a wider type would be cut")]
    idle_role: Option<TypeRole>,
    /// The detail, which stays readable while the label is cut.
    #[style(text)]
    pub detail: TextLook,
    /// The icon before the label, in the label's ink.
    #[style(icon)]
    pub icon: IconLook,
    /// Under the selected text tab's label: the text colour, the accent under [`TextTabLook::Accent`](super::TextTabLook).
    pub underline: StyleColor,
    /// The bar along the selected tab's top edge: the accent in high contrast and on a document tab in
    /// [`DocumentTabLook::Semibold`](super::DocumentTabLook::Semibold), none otherwise and on text tabs.
    pub indicator: Option<StyleColor>,
    /// A divider at the tab's trailing edge.
    pub divider: bool,
    /// The pill a panel tab in [`PanelTabLook::Pill`] or [`PanelTabLook::PillCaption`] shows under its label in place
    /// of the surface.
    pub pill: Option<Pill>,
    /// The face of an icon tab, in place of the surface: a tab's pitch is wider than its face.
    pub face: Option<Face>,
    /// The side the close button is on: before the title on macOS, after it elsewhere.
    pub close_side: CloseSide,
    /// The close glyph under [`TabCloseLook::Glyph`]; none for the icon button.
    pub close_glyph: Option<CloseGlyph>,
    /// The sizes of the tab's parts, the room between them, and where the label and its underline stand.
    pub sizes: Sizes,
    /// Document tabs in [`DocumentTabLook::Shrinking`](super::DocumentTabLook::Shrinking): a name capped at
    /// `MAX_NAME_DIGITS` digits' width, a readable prefix at their least, and the marker dot for a modified tab.
    #[style(closed = "the strip fits its tabs by the same `DocumentTabLook`, which an app sets")]
    shrinking: bool,
    /// Document tabs in [`DocumentTabLook::Fitting`](super::DocumentTabLook::Fitting): at their least the title's first
    /// `MIN_LETTERS` letters and the ellipsis, and a modified tab's `*` after the whole title, outside the text
    /// the ellipsis cuts.
    #[style(closed = "the strip fits its tabs by the same `DocumentTabLook`, which an app sets")]
    fitting: bool,
    /// A label too long for the tab is clipped at its edge, as panel tabs that shrink to their first letters are
    /// in most looks ([`PanelTabLook::clips_label`]), instead of ending in an ellipsis.
    pub clips: bool,
    /// A tab shrunk to its least letters keeps room for an ellipsis after them ([`PanelTabLook::least_ellipsis`]).
    #[style(closed = "a closable panel tab narrows to letters of its own; an app sets the `PanelTabLook`")]
    least_ellipsis: bool,
    /// How many of the title's first letters the tab shows at its least ([`PanelTabLook::least_letters`]).
    #[style(closed = "a closable panel tab narrows to letters of its own; an app sets the `PanelTabLook`")]
    least_letters: usize,
    /// Document tabs in [`DocumentTabLook::Semibold`](super::DocumentTabLook::Semibold): the label and its `*` in the
    /// role's semibold face, the [`TypeRole::TabTitle`] role unless the app's
    /// [`TabTitleWidth`](super::TabTitleWidth) is `Regular`.
    pub strong: bool,
    /// The marker dot's diameter.
    pub marker: f32,
    /// The marker dot of a marked tab.
    pub marker_color: StyleColor,
    /// The ring around the marker dot.
    pub marker_edge: StyleColor,
}

/// The pill of a panel tab in [`PanelTabLook::Pill`] or [`PanelTabLook::PillCaption`]: its fill in each state, its
/// corners and its height, in the middle of the tab's height.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct Pill {
    /// The fill: clear at rest, `surface.control` on the shown tab and under the pointer.
    pub fill: Stateful<StyleColor>,
    /// The corners: `shape.radius.control`.
    pub radius: egui::CornerRadius,
    /// The height, at most the tab's: `size.control.sm`.
    pub height: f32,
}

/// The least of `label` a shrunk tab shows: its first `least` letters, and the ellipsis after them where the label is
/// longer and `ellipsis` (a panel tab whose look keeps room for one at its least, [`PanelTabLook::least_ellipsis`]).
fn least_prefix(label: &str, least: usize, ellipsis: bool) -> String {
    let mut first: String = label.chars().take(least).collect();
    if ellipsis && label.chars().nth(least).is_some() {
        first.push('…');
    }
    first
}

/// `text` as a run of the label: in the role's semibold face where the look sets the label strong.
fn label_text<'t>(style: &TabStyle, text: impl Into<Cow<'t, str>>) -> TextRun<'t> {
    let span = Span::new(text);
    TextRun::spans(vec![if style.strong { span.strong() } else { span }])
}

/// Where the parts of a tab lie in its content rect.
#[derive(Clone, Copy, Debug)]
struct Placed {
    close: Option<Rect>,
    icon: Option<Rect>,
    label: Rect,
    detail: Option<Rect>,
    /// The modified mark `*`, right after the last text, where the look shows no dot for it.
    mark: Option<Rect>,
    /// The marker dot, after the last text: a modified tab's too where the look shows the dot for it.
    marker: Option<Rect>,
    /// The band the label, detail and marker share.
    band: Rect,
    /// Whether the band cuts the label or the detail.
    cut: bool,
}

/// One tab of a strip.
#[derive(crate::contract::Component, crate::contract::Props)]
pub struct Tab<'a> {
    #[common]
    common: Common,
    /// The kind of strip the tab is in: its height, label type, and whether it has a surface and a close button.
    #[style_key]
    #[prop]
    kind: TabKind,
    /// Whether the tab is a standard one or a contextual one; a contextual ribbon tab takes the accent text colour.
    #[style_key]
    #[prop]
    role: TabRole,
    /// The text-tab label role when the strip shares a row with another control, such as a menu bar.
    #[style_key]
    #[prop]
    text_role: Option<TypeRole>,
    /// Large Tabs: the strip's taller form. A document tab keeps its title's type, a panel tab takes the body type;
    /// text tabs take the strong body type and stand further apart.
    #[style_key]
    #[prop(flag)]
    large: bool,
    /// The look of a panel tab ([`TabKind::Panel`]); the other kinds have their own.
    #[style_key]
    #[prop]
    panel_look: PanelTabLook,
    /// Whether the tab shows its title or its icon alone.
    #[style_key]
    #[prop]
    shows: TabShows,
    /// The room after the label, in a strip of text tabs.
    #[style_key]
    #[prop]
    spacing: super::TabSpacing,
    /// The tab's width rule, in a strip of text tabs.
    #[style_key]
    #[prop]
    width: super::TabWidth,
    /// Secondary text after the label (a colour mode, a zoom).
    #[prop(into)]
    detail: Option<Label>,
    /// An icon before the label; an icon tab ([`TabKind::Icon`]) shows it alone, its label as the tooltip.
    #[prop(into)]
    icon: Option<IconSpec<'a>>,
    /// The accessible status of the document indicated by its leading icon.
    status_description: Option<String>,
    /// Tooltip text kept for document tab access; the collection takes the hover tooltip out of Common.
    document_tooltip: Option<Label>,
    /// Unsaved changes: a `*` after the detail, or after the label without one; the marker dot there under
    /// [`DocumentTabLook::Shrinking`](super::DocumentTabLook::Shrinking).
    #[prop(flag)]
    modified: bool,
    /// The `*` that follows the whole text is set off from it by a space (`Title *`, not `Title*`). The `*` after a
    /// name part and the marker dot are unchanged.
    #[prop(flag)]
    spaced_mark: bool,
    /// The length in bytes of the label's name part (a document's name before its zoom and colour mode): a modified
    /// tab under the `*` look shows the mark right after the name, inside the label; under
    /// [`DocumentTabLook::Fitting`](super::DocumentTabLook::Fitting) the mark follows the whole title, so a title cut
    /// short keeps it.
    #[prop]
    name_len: Option<usize>,
    /// Whether the tab can be closed; by default whether the kind shows a close button.
    #[prop]
    closable: Option<bool>,
    /// A progress bar along the bottom edge (a document opening or saving).
    #[prop(quantity = "fraction")]
    progress: Option<f32>,
    /// The close button's name and tooltip in place of "Close {tab}" (a tab still opening names it "Cancel opening").
    #[prop(into)]
    close_label: Option<Label>,
    /// The close button stands before the title, at the reading start, on every platform
    /// ([`TabCloses::ShownBeforeTitle`](super::TabCloses::ShownBeforeTitle)).
    #[prop(flag)]
    close_before_title: bool,
    /// The marker dot after the last text: the tab's content has something to show.
    #[prop]
    marked: bool,
    /// The tab's place in its set when it is shown alone; inside a strip the item step gives it.
    #[prop]
    position: Option<SetPosition>,
    event: Option<TabPartEvent>,
}

impl<'a> Tab<'a> {
    /// A tab named `label`, which is its text and its accessible name.
    pub fn new(label: impl Into<Label>) -> Self {
        Tab {
            common: Common::new(),
            kind: TabKind::Document,
            role: TabRole::default(),
            text_role: None,
            large: false,
            panel_look: PanelTabLook::Plain,
            shows: TabShows::Title,
            spacing: super::TabSpacing::Standard,
            width: super::TabWidth::Natural,
            detail: None,
            icon: None,
            status_description: None,
            document_tooltip: None,
            modified: false,
            spaced_mark: false,
            name_len: None,
            closable: None,
            progress: None,
            close_label: None,
            close_before_title: false,
            marked: false,
            position: None,
            event: None,
        }
        .label(label)
    }

    pub(super) fn status_icon(mut self, icon: IconSpec<'a>, description: String) -> Self {
        self.status_description = Some(description);
        self.icon(icon)
    }

    pub(super) fn document_tooltip(mut self, tooltip: Label) -> Self {
        self.document_tooltip = Some(tooltip.clone());
        self.tooltip(tooltip)
    }

    /// Whether the tab can be closed.
    fn can_close(&self) -> bool {
        self.closable.unwrap_or(self.kind.closes_by_default())
    }

    /// Whether the tab shows a close button.
    fn shows_close(&self) -> bool {
        self.can_close() && self.kind.shows_close()
    }

    /// Whether the tab shows its icon alone ([`TabShows::Icon`] on a tab that has an icon).
    fn icon_only(&self) -> bool {
        self.shows == TabShows::Icon && self.icon.is_some()
    }

    fn detail_text(&self) -> Option<&str> {
        self.detail.as_ref().map(Label::as_str).filter(|text| !text.is_empty())
    }

    fn label_run<'t>(&self, style: &TabStyle, text: &'t str) -> TextRun<'t> {
        label_text(style, text).role(style.label.role)
    }

    /// The tab's own tooltip: `resolved` where the tab stands alone; in a strip, which takes the tooltip out of the
    /// tab's common props, the copy a document tab keeps.
    fn own_tooltip(&self, resolved: Option<String>, env: &EnvView<'_>) -> Option<String> {
        resolved.or_else(|| self.document_tooltip.as_ref().map(|tooltip| env.resolve(tooltip).as_str().to_owned()))
    }

    /// Whether the marker dot shows: the tab's content has something to show, or the document is modified and the
    /// look marks a modified tab with the dot.
    fn dotted(&self, style: &TabStyle) -> bool {
        self.marked || (self.modified && style.shrinking)
    }

    /// Where in `label` the modified mark `*` goes: after the name part, for a modified tab whose look shows no dot for
    /// it and does not keep the mark after a cut title.
    fn mark_at(&self, style: &TabStyle, label: &str) -> Option<usize> {
        self.name_len.filter(|at| self.modified && !style.shrinking && !style.fitting && label.is_char_boundary(*at))
    }

    /// Whether the modified mark `*` shows after the text: a modified tab whose look shows no dot for it, and whose
    /// label holds no name part for the mark to follow.
    fn starred(&self, style: &TabStyle, label: &str) -> bool {
        self.modified && !style.shrinking && self.mark_at(style, label).is_none()
    }

    /// The text the tab shows for `label`: the label, with the modified mark after its name part where it has one.
    fn shown_label<'t>(&self, style: &TabStyle, label: &'t str) -> Cow<'t, str> {
        match self.mark_at(style, label) {
            Some(at) => Cow::Owned(format!("{}{MARK}{}", &label[..at], &label[at..])),
            None => Cow::Borrowed(label),
        }
    }

    /// The modified mark, in the label's type.
    fn mark_run(&self, style: &TabStyle) -> TextRun<'static> {
        label_text(style, if self.spaced_mark { SPACED_MARK } else { MARK }).role(style.label.role)
    }

    /// The room the close button takes with its gap.
    fn close_room(&self, style: &TabStyle) -> f32 {
        style.metrics.gap + style.sizes.close_box
    }

    /// The least a tab takes beside its close button: the tail, the icon with its gap, and the first
    /// [`MIN_LETTERS`] letters of `label`, with `natural` the unbounded width of a run.
    fn least_beside_close(&self, style: &TabStyle, label: &str, natural: impl Fn(&TextRun<'_>) -> f32) -> f32 {
        let sizes = &style.sizes;
        let icon = if self.icon.is_some() { style.icon.side + style.metrics.gap } else { 0.0 };
        let first: String = label.chars().take(MIN_LETTERS).collect();
        sizes.tail + icon + natural(&self.label_run(style, &first))
    }

    /// Where the parts lie in `content` under `style` and the `sizes` it lays out with, with `natural` the unbounded width of
    /// a run and `tolerance` the width under which a run that misses its room still fits ([`measure_tolerance`]). `parts`
    /// registers its parts here and `paint` paints here, so a tab worn as a face, which runs no `parts`, paints the same.
    fn place(
        &self,
        (style, sizes): (&TabStyle, Sizes),
        content: Rect,
        rtl: bool,
        label: &str,
        tolerance: f32,
        natural: impl Fn(&TextRun<'_>) -> f32,
    ) -> Placed {
        if style.face.is_some() && self.icon.is_some() {
            // An icon tab shows its icon alone in the middle of its pitch. The label shows as the tooltip over the
            // whole tab, as a cut label's does, and stays the tab's name.
            let middle = content.center();
            let side = style.icon.side.min(content.width()).min(content.height()).max(0.0);
            let icon = Rect::from_center_size(middle, Vec2::splat(side));
            let label = Rect::from_center_size(middle, Vec2::ZERO);
            return Placed { close: None, icon: Some(icon), label, detail: None, mark: None, marker: None, band: content, cut: true };
        }
        let gap = style.metrics.gap;
        let mut flow = Flow::new(content, rtl);
        let mut close = None;
        if self.shows_close()
            && (!self.kind.close_gives_way() || content.width() >= self.close_room(style) + self.least_beside_close(style, label, &natural))
        {
            let at_start = self.close_before_title || style.close_side == if rtl { CloseSide::Right } else { CloseSide::Left };
            let (slot, rest) = if at_start { flow.take_start(sizes.close_box) } else { flow.take_end(sizes.close_box) };
            // The glyph takes clicks in a square of the button's width, not the content's whole height.
            close = Some(if style.close_glyph.is_some() { Rect::from_center_size(slot.center(), Vec2::splat(sizes.close_box)) } else { slot });
            flow = if at_start { rest.take_start(gap).1 } else { rest.take_end(gap).1 };
        }
        if sizes.tail > 0.0 {
            // The room after the label, or after an icon alone, gives way before they are cut: the strip's last tab may
            // have less of it.
            let mut parts = 0.0;
            if self.icon_only() {
                parts += style.icon.side;
            } else {
                parts += natural(&self.label_run(style, label));
                if self.icon.is_some() {
                    parts += style.icon.side + gap;
                }
                if let Some(detail) = self.detail_text() {
                    parts += gap + natural(&TextRun::new(detail).role(style.detail.role));
                }
                if self.starred(style, label) {
                    parts += natural(&self.mark_run(style));
                }
                if self.dotted(style) {
                    parts += gap + style.marker;
                }
            }
            flow = flow.take_end((flow.rect().width() - parts).clamp(0.0, sizes.tail)).1;
        }
        if self.icon_only() {
            // The icon stands in the middle of the square; the title is wholly cut, so the text part over the band
            // shows it as the tooltip.
            let band = flow.rect();
            let icon = Rect::from_center_size(band.center(), Vec2::splat(style.icon.side));
            let label = Rect::from_center_size(band.center(), Vec2::ZERO);
            return Placed { close, icon: Some(icon), label, detail: None, mark: None, marker: None, band, cut: true };
        }
        let mut icon = None;
        if self.icon.is_some() {
            let (slot, rest) = flow.take_start(style.icon.side);
            icon = Some(Rect::from_center_size(slot.center(), Vec2::splat(style.icon.side)));
            flow = rest.take_start(gap).1;
        }
        let band = flow.rect();
        let label_natural = natural(&self.label_run(style, label));
        let detail_natural = self.detail_text().map_or(0.0, |text| natural(&TextRun::new(text).role(style.detail.role)));
        // The marks keep their room; the label is cut first, then the detail.
        let mark_width = if self.starred(style, label) { natural(&self.mark_run(style)) } else { 0.0 };
        let marker_width = if self.dotted(style) { gap + style.marker } else { 0.0 };
        let marks = mark_width + marker_width;
        let detail_gap = if detail_natural > 0.0 { gap } else { 0.0 };
        let label_width = label_natural.min((band.width() - marks - detail_gap - detail_natural).max(0.0));
        // A label cut narrower than its least letters and their ellipsis shows nothing, not a fragment of the
        // ellipsis that reads as a stray dot, as production's narrowest tab (FilmCraft's Tools) showed no title.
        let least = least_prefix(label, style.least_letters, style.least_ellipsis);
        let label_width = if label_width < label_natural && label_width < natural(&self.label_run(style, &least)) { 0.0 } else { label_width };
        let detail_width = detail_natural.min((band.width() - marks - label_width - detail_gap).max(0.0));
        let line = |rect: Rect, height: f32| {
            let top = if sizes.text_only && !sizes.middle { content.top() } else { content.center().y - height / 2.0 };
            Rect::from_x_y_ranges(rect.x_range(), top..=top + height)
        };
        // A centred tab centres its label in the room it was given.
        let flow =
            if sizes.centred { flow.take_start(((band.width() - label_width - marks - detail_gap - detail_width) / 2.0).max(0.0)).1 } else { flow };
        let (label, rest) = flow.take_start(label_width);
        let (detail, after) = if detail_width > 0.0 {
            let (detail, after) = rest.take_start(detail_gap).1.take_start(detail_width);
            (Some(line(detail, sizes.detail_line)), after)
        } else {
            (None, rest)
        };
        let (mark, after) = if mark_width > 0.0 {
            let (mark, after) = after.take_start(mark_width);
            (Some(line(mark, sizes.label_line)), after)
        } else {
            (None, after)
        };
        let label = line(label, sizes.label_line);
        let marker = self.dotted(style).then(|| {
            let slot = after.take_start(gap).1.take_start(style.marker).0;
            // A dot an app made higher than a line at the tab's top stays under that top.
            let middle = label.center().y.max(content.top() + grown(style.marker, sizes.own_marker) / 2.0);
            Rect::from_center_size(Pos2::new(slot.center().x, middle), Vec2::splat(style.marker))
        });
        // A label or detail short of its natural width by less than `tolerance` is painted whole, so it is not cut.
        let cut = label_width + tolerance < label_natural || detail_width + tolerance < detail_natural;
        Placed { close, icon, label, detail, mark, marker, band, cut }
    }

    fn name(&self, label: &str, words: &TabWords) -> String {
        let name = match self.detail_text() {
            Some(detail) => format!("{label}, {detail}"),
            None => label.to_owned(),
        };
        if self.modified { words.modified.fill(&[("tab", &name)]) } else { name }
    }
}

/// `full` with the tab's own tooltip on the next line; where one of them begins with the other, the longer one alone.
fn with_own_tooltip(full: String, tip: String) -> String {
    if full.starts_with(&tip) {
        full
    } else if tip.starts_with(&full) {
        tip
    } else {
        format!("{full}\n{tip}")
    }
}

impl Component for Tab<'_> {
    const ROLE: Role = Role::TAB;
    const OVERLAYS: bool = false;
    type Style = TabStyle;
    type Output = TabOutput;

    fn style(cx: &StyleCx<'_>, key: TabStyleKey) -> TabStyle {
        let tokens = cx.tokens;
        let (colors, space, size, stroke) = (&tokens.color, &tokens.space, &tokens.size, &tokens.stroke);
        let text_only = key.kind.text_only();
        let ribbon = key.kind == TabKind::Ribbon;
        let filled = key.kind == TabKind::Filled;
        let icon_tab = key.kind == TabKind::Icon;
        let block = key.kind == TabKind::Panel && key.panel_look == PanelTabLook::Block;
        // An icon tab's face is a tool button's square (`GlyphRole::Tool`).
        let face_side = crate::buttons::row_height(cx, cx.control().height);
        // A filled tab is the chosen one of its categories: the fill and ink of the app's chosen option.
        let chosen = cx.env::<crate::list::ChosenOption>().fill_and_ink(colors);
        let c = |rgba: Rgba| cx.color(rgba);
        let clear = Rgba::TRANSPARENT;
        let strong = key.kind == TabKind::Document && cx.env::<super::DocumentTabLook>() == super::DocumentTabLook::Semibold;
        // Text tabs under `TextTabLook::Accent` or `Strong`: a semibold selected label, over an accent underline
        // under `Accent`.
        let text_look = if key.kind == TabKind::Text { cx.env::<super::TextTabLook>() } else { super::TextTabLook::Plain };
        let accent_text = text_look == super::TextTabLook::Accent;
        let (role, idle_role) = label_roles(&key, strong, cx.env::<super::TabTitleWidth>(), text_look.semibold_shown());
        let line = |role: TypeRole| tokens.typography.get(role).line_height;
        let height = tab_height(cx, &key, role, face_side);
        let tall_text = key.kind == TabKind::Text && cx.env::<super::TextTabHeight>() != super::TextTabHeight::Line;
        let shared_width = text_only && !ribbon && matches!(key.width, super::TabWidth::Even | super::TabWidth::Fill);
        let centred = shared_width || icon_tab;
        // An icon tab's face fills its height and stands in the middle of its pitch, so it takes no side padding.
        let pad_x = if icon_tab { 0.0 } else { side_pad(tokens, ribbon, shared_width, text_only) };
        let panel = colors.surface.panel;
        let hover = c(colors.state.hover);
        // FilmCraft's panel and document tabs: bare labels, the shown one underlined.
        let bare_underlined = (key.kind == TabKind::Panel && key.panel_look == PanelTabLook::Underline)
            || (key.kind == TabKind::Document && cx.env::<super::DocumentTabLook>() == super::DocumentTabLook::Underline);
        let shrinking = key.kind.shrinks_in(cx.env::<super::DocumentTabLook>());
        let fitting = key.kind.peeks_in(cx.env::<super::DocumentTabLook>());
        let fill = if ribbon {
            Stateful::new(c(clear)).off(States::new(c(clear), hover, c(clear), c(clear))).on(States::new(c(clear), c(clear), c(clear), c(clear)))
        } else if filled {
            let selected = c(chosen.0);
            Stateful::new(c(clear)).off(States::new(c(clear), hover, hover, c(clear))).on(States::new(selected, selected, selected, selected))
        } else if text_only || bare_underlined || icon_tab {
            Stateful::new(c(clear))
        } else if block {
            let control = c(colors.surface.control);
            Stateful::new(c(clear)).off(States::new(c(clear), hover, hover, c(clear))).on(States::new(control, control, control, control))
        } else if shrinking || strong {
            // PdfCraft's and VectorCraft's tabs: an inactive tab under the pointer takes the hover fill, a step short of
            // the selected tab's panel fill, so hovering never reads as selecting.
            let pressed = c(colors.state.pressed);
            Stateful::new(c(clear)).off(States::new(c(clear), hover, pressed, c(clear))).on(States::new(c(panel), c(panel), c(panel), c(panel)))
        } else {
            Stateful::new(c(clear)).off(States::new(c(clear), c(panel), c(panel), c(clear))).on(States::new(c(panel), c(panel), c(panel), c(panel)))
        };
        // A pill panel tab shows its fill as the pill instead of the surface.
        let pill = (key.kind == TabKind::Panel && matches!(key.panel_look, PanelTabLook::Pill | PanelTabLook::PillCaption)).then(|| {
            let control = c(colors.surface.control);
            Pill {
                fill: Stateful::new(c(clear))
                    .off(States::new(c(clear), control, control, c(clear)))
                    .on(States::new(control, control, control, control)),
                radius: UiTokens::corner(tokens.shape.radius.control),
                height: size.control.sm,
            }
        });
        let fill = if pill.is_some() { Stateful::new(c(clear)) } else { fill };
        let surface = if ribbon || filled {
            SurfaceLook::new(fill).radius(UiTokens::corner(tokens.shape.radius.sm))
        } else if shrinking {
            // Rounded at the top only: the tab stands on the bar under it.
            let round = UiTokens::corner(tokens.shape.radius.control);
            SurfaceLook::new(fill).radius(egui::CornerRadius { sw: 0, se: 0, ..round })
        } else {
            SurfaceLook::new(fill)
        };
        let disabled = c(colors.text.disabled);
        // A block tab stands on the canvas, and a filled tab's chosen fill covers the panel: the disabled ink reads there too.
        let disabled_off = if block { cx.disabled_ink_on(colors.surface.canvas) } else { disabled };
        let disabled_on = if filled { cx.disabled_ink_on(chosen.0) } else { disabled };
        let ink = |off: Rgba, on: Rgba| {
            Stateful::new(c(off)).off(States::new(c(off), c(off), c(off), disabled_off)).on(States::new(c(on), c(on), c(on), disabled_on))
        };
        let label_ink = match (ribbon, key.role) {
            (true, TabRole::Contextual) => ink(colors.accent.text, colors.accent.text),
            // A ribbon look may rest its tabs in the normal text colour (`RibbonLook::tabs`).
            (true, _) if cx.env::<crate::buttons::RibbonLook>().tab_ink => ink(colors.text.normal, colors.accent.text),
            (true, _) => ink(colors.text.muted, colors.accent.text),
            _ if filled => ink(colors.text.normal, chosen.1),
            // An icon tab's glyph rests muted and brightens under the pointer and on the shown tab.
            _ if icon_tab => {
                let normal = c(colors.text.normal);
                cx.quiet_ink().on(States::new(normal, normal, normal, disabled))
            }
            // With no fill to show it, a tab under the pointer takes the shown tab's ink.
            _ if bare_underlined => {
                let (muted, normal) = (c(colors.text.muted), c(colors.text.normal));
                Stateful::new(muted).off(States::new(muted, normal, normal, disabled)).on(States::new(normal, normal, normal, disabled))
            }
            // The faint text tabs: the other labels a step dimmer, lit to the shown tab's ink under the pointer.
            _ if text_look == super::TextTabLook::Faint => {
                let (faint, normal) = (c(colors.text.faint), c(colors.text.normal));
                Stateful::new(faint).off(States::new(faint, normal, normal, disabled)).on(States::new(normal, normal, normal, disabled))
            }
            _ => ink(colors.text.muted, colors.text.normal),
        };
        let sizes = Sizes {
            close_box: size.icon.md,
            // Large text tabs stand further apart; a wide strip's further still. A centred tab's room is its share.
            tail: match (text_only && !ribbon && !centred, key.spacing) {
                (false, _) => 0.0,
                (true, super::TabSpacing::Wide) => space.gap.wide_tab,
                (true, _) => space.gap.section + if key.large { space.gap.item } else { 0.0 },
            },
            roles: (role, TypeRole::Caption),
            label_line: line(role),
            detail_line: line(TypeRole::Caption),
            own_marker: size.handle.sm,
            underline_gap: space.gap.tight,
            underline_run: if key.spacing == super::TabSpacing::Wide { space.gap.item } else { 0.0 },
            indicator: stroke.thick,
            text_only,
            // A strip that slides its underline paints the one underline itself.
            underlined: (text_only && !key.kind.slides_underline()) || bare_underlined,
            underline_on_edge: tall_text,
            middle: ribbon || tall_text,
            centred,
        };
        let face = icon_tab.then(|| Face {
            side: face_side,
            fill: Stateful::new(c(clear)).off(States::new(c(clear), hover, c(colors.state.pressed), c(clear))),
            edge: c(colors.accent.indicator),
            radius: UiTokens::corner(tokens.shape.radius.sm),
        });
        let marker = MarkerStyle::of(cx);
        TabStyle {
            surface,
            // Compact document tabs keep the standard width for their button.
            metrics: if key.shows == TabShows::Icon {
                let width = if key.kind == TabKind::Document && !key.large { size.bar.tab } else { height };
                Metrics::new().min_size(Vec2::new(width, height)).gap(space.gap.inline)
            } else {
                Metrics::new().padding(Insets::new(pad_x, pad_x, 0.0, 0.0)).min_size(Vec2::new(0.0, height)).gap(space.gap.inline)
            },
            label: TextLook::new(role, label_ink.clone()),
            idle_role,
            // On a filled tab's chosen fill the detail takes that fill's ink.
            detail: TextLook::new(TypeRole::Caption, ink(colors.text.faint, if filled { chosen.1 } else { colors.text.faint })),
            // An icon tab's glyph is a tool button's.
            icon: IconLook::new(icon_side(tokens, key.kind), label_ink),
            underline: c(if accent_text { colors.accent.indicator } else { colors.text.normal }),
            // An icon tab marks the shown one by its face's edge.
            indicator: (!text_only && !icon_tab && (strong || cx.contrast() == Contrast::High)).then(|| c(colors.accent.indicator)),
            divider: key.kind.trailing_divider() && !bare_underlined,
            pill,
            face,
            close_side: close_side(cx.os, cx.direction.is_rtl()),
            close_glyph: (cx.env::<TabCloseLook>() == TabCloseLook::Glyph).then(|| CloseGlyph {
                side: size.icon.sm,
                rest: c(colors.text.muted),
                hover: c(colors.text.normal),
            }),
            sizes,
            shrinking,
            fitting,
            clips: key.kind == TabKind::Panel && key.panel_look.clips_label(),
            least_ellipsis: key.kind == TabKind::Panel && key.panel_look.least_ellipsis(),
            least_letters: if key.kind == TabKind::Panel { key.panel_look.least_letters() } else { MIN_LETTERS },
            strong,
            marker: marker.side,
            marker_color: marker.color,
            marker_edge: marker.edge,
        }
    }

    fn measure(&mut self, cx: &MeasureCx<'_, Self>) -> Vec2 {
        // An icon tab with an icon is its face; one without measures its label as any tab does.
        if let Some(face) = cx.style.face.as_ref().filter(|_| self.icon.is_some()) {
            return Vec2::splat(face.side);
        }
        let sizes = cx.style.laid_out(|role| cx.tokens.typography.get(role).line_height);
        let gap = cx.gap();
        let shown = self.shown_label(cx.style, cx.resolved.label);
        let label: &str = &shown;
        // What `place` takes before the label: the tail, the icon and the close button, each with its gap.
        let mut parts = sizes.tail;
        if self.icon.is_some() {
            parts += cx.style.icon.side + gap;
        }
        if self.shows_close() {
            parts += gap + sizes.close_box;
        }
        // A text tab's underline lies under its label, inside the tab.
        let height =
            if sizes.text_only && sizes.underlined { sizes.label_line + sizes.underline_gap + cx.tokens.stroke.thick } else { sizes.label_line };
        let height = if self.icon.is_some() { height.max(grown(cx.style.icon.side, icon_side(cx.tokens, self.kind))) } else { height };
        // An icon-only tab uses the style's minimum size under every proposal.
        if self.icon_only() {
            return Vec2::new(parts - gap, height);
        }
        // The detail and the marker dot stand on the label's line, which holds them until an app enlarges one.
        let detail = self.detail_text().map_or(0.0, |_| grown(sizes.detail_line, cx.style.sizes.detail_line));
        let height = height.max(detail).max(if self.dotted(cx.style) { grown(cx.style.marker, sizes.own_marker) } else { 0.0 });
        // The first letters of the title: the least a shrunk tab shows, and the ellipsis after them where the panel
        // tab's look keeps room for one.
        let letters = || {
            let first = least_prefix(label, cx.style.least_letters, cx.style.least_ellipsis);
            cx.layout_at(&self.label_run(cx.style, &first), f32::INFINITY).size().x
        };
        let width = |run: &TextRun<'_>| cx.layout_at(run, f32::INFINITY).size().x;
        if cx.proposal == Proposal::Min && !cx.style.shrinking && !cx.style.fitting {
            // A close button that gives way is not part of the least: the letters stay, the button goes.
            if self.shows_close() && self.kind.close_gives_way() {
                return Vec2::new(self.least_beside_close(cx.style, label, width), height);
            }
            return Vec2::new(parts + letters(), height);
        }
        let label_width = width(&self.label_run(cx.style, label));
        // A document tab never takes more than a name of `MAX_NAME_DIGITS` digits' width, as production's tabs cut a long
        // name short so the other tabs and the Open control keep their room; the label is cut with an ellipsis.
        let capped = if cx.style.shrinking { label_width.min(width(&self.label_run(cx.style, &"0".repeat(MAX_NAME_DIGITS)))) } else { label_width };
        let mut natural = parts + capped;
        if let Some(detail) = self.detail_text() {
            natural += gap + width(&TextRun::new(detail).role(cx.style.detail.role));
        }
        if self.starred(cx.style, label) {
            natural += width(&self.mark_run(cx.style));
        }
        if self.dotted(cx.style) {
            natural += gap + cx.style.marker;
        }
        let measured = if cx.proposal == Proposal::Min {
            let prefix = if cx.style.fitting {
                Cow::Owned(least_prefix(label, MIN_LETTERS, true))
            } else {
                let end = label.char_indices().nth(12).map_or(label.len(), |(index, _)| index);
                Cow::Borrowed(label.get(..end).unwrap_or(label))
            };
            let readable = natural - capped + width(&self.label_run(cx.style, &prefix));
            readable.max(parts + letters()).min(natural)
        } else {
            natural
        };
        Vec2::new(measured, height)
    }

    fn sense(&self) -> Sense {
        Sense::CLICK | Sense::FOCUS
    }

    fn parts(&mut self, rect: Rect, cx: &mut PartsCx<'_, Self>) {
        let shown = self.shown_label(cx.style, cx.resolved.label);
        let tolerance = measure_tolerance(cx.ui.ctx().pixels_per_point());
        let sizes = cx.style.laid_out(|role| cx.tokens.typography.get(role).line_height);
        let placed =
            self.place((cx.style, sizes), cx.content_rect, cx.flow.is_rtl(), &shown, tolerance, |run| cx.layout_at(run, f32::INFINITY).size().x);
        if placed.cut {
            let full = match self.detail_text() {
                Some(detail) => format!("{}, {detail}", cx.resolved.label),
                None => cx.resolved.label.to_owned(),
            };
            // The text part's tooltip covers the tab's own over the text, so the tab's tooltip follows the full label
            // there; an uncut tab shows the tab's own tooltip alone.
            let full = match self.own_tooltip(cx.resolved.tooltip_text(&cx.env), &cx.env) {
                Some(tip) => with_own_tooltip(full, tip),
                None => full,
            };
            let _ = cx.part(TEXT, placed.band).tooltip(full);
        }
        if let Some(slot) = placed.close {
            let name = self.close_label.clone();
            let part = cx.part(CLOSE, slot).sense(Sense::CLICK | Sense::PASSES_DRAG).drag_to_root().pointer_only(CLOSE_REASON);
            if let Some(name) = name {
                let _ = part.tooltip(name);
            }
        }
        let gap = cx.style.metrics.gap;
        let progress = self.progress.map(|_| {
            let bar = cx.face(Progress::new(0.0)).y.min(rect.height());
            let bottom = rect.bottom() - cx.style.metrics.padding.bottom.max(0.0);
            Rect::from_min_max(
                Pos2::new(rect.left() + gap.min(rect.width() / 2.0), bottom - bar),
                Pos2::new(rect.right() - gap.min(rect.width() / 2.0), bottom),
            )
        });
        if let Some(bar) = progress {
            let _ = cx.part(PROGRESS, bar);
        }
    }

    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        if self.shows_close() && cx.part_activated(CLOSE).is_some() {
            self.event = Some(TabPartEvent::Close);
        }
    }

    fn access(&self, access: &mut Access, cx: &Cx<'_, Self>) {
        let words = cx.words::<TabWords>();
        let label = cx.resolved.label;
        let name = self.name(label, &words);
        let tooltip = self.document_tooltip.as_ref().map(|label| cx.env.resolve(label));
        let tooltip = tooltip.as_ref().map(Label::as_str).filter(|tip| !tip.is_empty() && *tip != name && *tip != label);
        if let Some(status) = self.status_description.as_deref().filter(|status| !status.is_empty()) {
            if let Some(tip) = tooltip.filter(|tip| *tip != status) {
                access.description(format!("{tip}\n{status}"));
            } else {
                access.description(status);
            }
        } else if let Some(description) = cx.resolved.description.or(tooltip) {
            access.description(description);
        }
        access.name(Name::Text(name));
        if let Some(position) = self.position {
            access.position(position);
        }
        // A close button that gave way to the letters has no node.
        if self.shows_close() && cx.part_if_declared(CLOSE).is_some() {
            let name = match &self.close_label {
                Some(name) => name.as_str().to_owned(),
                None => words.close.fill(&[("tab", label)]),
            };
            let close = access.node(CLOSE, Role::BUTTON);
            close.name = Name::Text(name);
            close.automation_key("close");
        }
    }

    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        let (style, rect) = (cx.style, cx.rect);
        let sizes = style.laid_out(|role| ui.with_style(cx.resolved.variant, |scx| scx.tokens.typography.get(role).line_height));
        let selected = cx.resolved.selected == Some(true) || cx.state().flags.contains(Flags::SELECTED);
        let draw = ui.draw();
        let shown = self.shown_label(style, cx.resolved.label);
        let tolerance = measure_tolerance(cx.response.ctx.pixels_per_point());
        let placed = self.place((style, sizes), cx.content_rect, cx.flow.is_rtl(), &shown, tolerance, |run| draw.layout(run, f32::INFINITY).size().x);
        if style.divider {
            draw.edge_rule(RuleKind::Divider, rect, RectSide::end(cx.flow.is_rtl()));
        }
        if let Some(pill) = &style.pill {
            let band = Rect::from_center_size(rect.center(), Vec2::new(rect.width(), pill.height.min(rect.height())));
            draw.fill(&PaintShape::Rect(band, pill.radius), cx.resolve(&pill.fill));
        }
        if let Some(face) = &style.face {
            // The face in the middle of the pitch: the tool button's square around an icon, the whole pitch around a
            // label, each no larger than the tab.
            let wide = if self.icon.is_some() { face.side } else { rect.width() };
            let square = Rect::from_center_size(rect.center(), Vec2::new(wide.min(rect.width()), face.side.min(rect.height())));
            draw.fill(&PaintShape::Rect(square, face.radius), cx.resolve(&face.fill));
            if selected {
                draw.stroke(&PaintShape::Rect(square, face.radius), StrokeWidth::Thick, face.edge);
            }
        }
        if let (Some(color), true) = (style.indicator, selected) {
            let bar = Rect::from_min_size(rect.min, Vec2::new(rect.width(), sizes.indicator.min(rect.height())));
            draw.fill(&PaintShape::Rect(bar, egui::CornerRadius::ZERO), color);
        }
        if sizes.underlined && selected {
            let y = if sizes.underline_on_edge { rect.bottom() - sizes.indicator / 2.0 } else { placed.label.bottom() + sizes.underline_gap };
            // A wide strip's underline runs on past the label's end, at the reading end.
            let run = sizes.underline_run.min(sizes.tail);
            let (left, right) = if sizes.centred {
                (rect.left(), rect.right())
            } else if let Some(detail) = placed.detail.filter(|_| sizes.underline_on_edge) {
                let both = placed.label.union(detail);
                (both.left(), both.right())
            } else if cx.flow.is_rtl() {
                (placed.label.left() - run, placed.label.right())
            } else {
                (placed.label.left(), placed.label.right() + run)
            };
            let line = PaintShape::Path(vec![Pos2::new(left, y), Pos2::new(right, y)]);
            draw.stroke(&line, StrokeWidth::Thick, style.underline);
        }
        let role = style.idle_role.filter(|_| !selected).unwrap_or(style.label.role);
        let label = label_text(style, &*shown).role(role).color(cx.resolve(&style.label.color));
        // A label given no room shows nothing, an icon-only tab's included: an elided run still paints its ellipsis,
        // which a narrow tab clips to a stray dot.
        if placed.label.width() > 0.0 {
            draw.text(placed.label, &if style.clips { label.wrap(Wrap::Clip) } else { label.elide() });
        }
        if let (Some(at), Some(detail)) = (placed.detail, self.detail_text()) {
            draw.text(at, &TextRun::new(detail).role(style.detail.role).color(cx.resolve(&style.detail.color)).elide());
        }
        if let Some(at) = placed.mark {
            draw.text(at, &self.mark_run(style).color(cx.resolve(&style.label.color)));
        }
        if let Some(at) = placed.marker {
            paint_marker(&draw, at.center(), &MarkerStyle { side: style.marker, color: style.marker_color, edge: style.marker_edge });
        }
        if let (Some(at), Some(icon)) = (placed.icon, &mut self.icon) {
            if icon.color.is_none() {
                icon.color = Some(cx.resolve(&style.icon.color));
            }
            ui.draw().icon(at, icon);
        }
        if let (Some(at), Some(CloseGlyph { side, rest, hover })) = (placed.close, style.close_glyph) {
            let mut glyph = IconSpec::from(IconId::new("close"));
            glyph.color = Some(if cx.part_if_declared(CLOSE).is_some_and(|result| result.hovered) { hover } else { rest });
            ui.draw().icon(Rect::from_center_size(at.center(), Vec2::splat(side)), &glyph);
        } else if placed.close.is_some() {
            let words = cx.words::<TabWords>();
            let name = match &self.close_label {
                Some(name) => name.as_str().to_owned(),
                None => words.close.fill(&[("tab", cx.resolved.label)]),
            };
            ui.face(CLOSE, IconButton::new(IconId::new("close")).label(name));
        }
        if let Some(fraction) = self.progress {
            ui.face(PROGRESS, Progress::new(fraction).label(cx.resolved.label.to_owned()));
        }
    }

    fn finish(self, cx: Cx<'_, Self>) -> TabOutput {
        TabOutput { response: cx.response.clone(), event: self.event }
    }
}
