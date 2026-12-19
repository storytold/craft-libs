//! A row's trailing items: texts, pressable parts and hosted components.

use super::ListRow;
use crate::contract::Hosted as HostedLeaf;
use crate::primitives::{IconSpec, Span, TextRun};
use crate::runtime::env::Label;
use craft_theme::TypeRole;
use egui::Vec2;

/// The key of a pressable trailing item, chosen by the caller: a row's parts are told apart by it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct TrailingPart(pub(super) u16);

impl TrailingPart {
    /// The row's own menu button (`ListRow::row_menu`).
    pub const MENU: TrailingPart = TrailingPart(u16::MAX);

    /// The part numbered `n`.
    pub const fn new(n: u16) -> Self {
        TrailingPart(n)
    }

    /// The row part this item is: a drag handle has no access node, so a test finds its place by this part.
    pub fn part(self) -> craft_behavior::PartRef {
        super::show::TRAILING.at(u64::from(self.0))
    }
}

/// How a trailing part looks.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum TrailingFace {
    /// An icon button face.
    Icon(IconSpec<'static>),
    /// The disclosure triangle of what the row unfolds under it (a layer's effects), as its group disclosure shows.
    #[non_exhaustive]
    Disclosure {
        /// Whether what it unfolds is open.
        open: bool,
    },
    /// A short text in the caption role's semibold face, as wide as it measures (a layer's `fx`).
    Strong(Label),
    /// A toggle in `ToggleButton`'s icon face: `icon` while off and `on_icon` (else `icon`) while `on`. A press reports
    /// `RowEvent::Trailing` and the part reads as a toggle to a screen reader.
    #[non_exhaustive]
    Toggle {
        /// The icon while off, and while on when `on_icon` is `None`.
        icon: IconSpec<'static>,
        /// The icon while on.
        on_icon: Option<IconSpec<'static>>,
        /// Whether the toggle is on.
        on: bool,
    },
}

impl TrailingFace {
    /// A toggle face showing `icon`, `on` or not.
    pub const fn toggle(icon: IconSpec<'static>, on: bool) -> Self {
        TrailingFace::Toggle { icon, on_icon: None, on }
    }

    /// A toggle face showing `off` while off and `on` while `is_on`.
    pub fn toggle_icons(off: IconSpec<'static>, on: IconSpec<'static>, is_on: bool) -> Self {
        TrailingFace::Toggle { icon: off, on_icon: Some(on), on: is_on }
    }

    /// A disclosure face of `open`.
    pub const fn disclosure(open: bool) -> Self {
        TrailingFace::Disclosure { open }
    }
}

/// The key a hosted trailing component of item `at` is measured and shown under.
pub(in crate::list) const fn field_key(at: usize) -> (&'static str, usize) {
    ("field", at)
}

/// The key the hosted component `at` under a row's label (`ListRow::below`) is measured and shown under; its own name
/// keeps it apart from every trailing item's key.
pub(in crate::list) const fn below_key(at: usize) -> (&'static str, usize) {
    ("below", at)
}

/// The key the hosted component `at` in a column's cell (`ListRow::cell_field`) is measured and shown under; its own
/// name keeps it apart from the trailing and `below` keys.
pub(in crate::list) const fn cell_key(at: usize) -> (&'static str, usize) {
    ("cell", at)
}

/// The key of a hosted line in the leading column.
pub(in crate::list) const fn lead_key(at: usize) -> (&'static str, usize) {
    ("lead", at)
}

/// The key of the hosted label field.
pub(in crate::list) const fn label_key() -> (&'static str, usize) {
    ("label", 0)
}

/// A hosted component's size where the row has room, and the least width it narrows to where it has not.
#[derive(Clone, Copy)]
pub(in crate::list) struct HostedSize {
    pub ideal: Vec2,
    pub least: f32,
}

/// A hosted item: the component until it is shown, and its size once measured in this pass.
pub(in crate::list) struct Hosted<'a> {
    pub item: Option<Box<dyn for<'r> HostedLeaf<ListRow<'r>> + 'a>>,
    pub size: Option<HostedSize>,
}

/// What a trailing item is.
pub(in crate::list) enum TrailingItem<'a> {
    /// A caption-role text as wide as it measures, semibold when `strong`, in the accent's text ink when `accent`; a
    /// short mark carries the `name` it stands for, its tooltip. With a `short` icon the row shows that icon, of the
    /// row's icon size, instead when the label would get narrower than its least width with the full text.
    Text { text: Label, name: Option<Label>, strong: bool, short: Option<IconSpec<'static>>, accent: bool },
    /// An icon of the row's icon size, named for the screen reader and the tooltip.
    Icon { icon: IconSpec<'static>, name: Label },
    /// A pressable face of the row's icon size; a `revealed` one shows only on a hovered or selected row, while it has
    /// focus or while the menu it opens is open; an `on` one shows a state that holds, in the row's full ink.
    Part { part: TrailingPart, face: TrailingFace, name: Label, enabled: bool, revealed: bool, on: bool },
    /// A component of its own, in a slot as wide as it measures; its stop joins the row's group and it takes its own
    /// keys.
    Hosted(Hosted<'a>),
}

/// A trailing item and whether it drops out for room.
pub(in crate::list) struct Trailing<'a> {
    pub item: TrailingItem<'a>,
    pub optional: bool,
}

/// The run of a trailing text.
pub(super) fn trailing_run(text: &Label, strong: bool) -> TextRun<'_> {
    let span = Span::new(text.as_str()).muted();
    TextRun::spans(vec![if strong { span.strong() } else { span }]).role(TypeRole::Caption)
}

/// The run of an accent trailing text: `trailing_run`'s face without the muted shade, so the accent ink shows.
pub(super) fn accent_run(text: &Label, strong: bool) -> TextRun<'_> {
    let span = Span::new(text.as_str());
    TextRun::spans(vec![if strong { span.strong() } else { span }]).role(TypeRole::Caption)
}

/// The run of a disabled strong trailing part: `trailing_run`'s face without the muted shade, so the caller's disabled
/// ink shows.
pub(super) fn disabled_run(text: &Label) -> TextRun<'_> {
    TextRun::spans(vec![Span::new(text.as_str()).strong()]).role(TypeRole::Caption)
}
