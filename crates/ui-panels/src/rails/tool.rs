//! `ToolRail`: the rail of tool slots, with hidden tools, the last-used tool per slot and as many columns as its width
//! holds.

use super::flyout::{FlyoutButton, FlyoutMarks, SlotEdit};
use super::words::RailWords;
use crate::buttons::{ActiveLook, ControlPlace, IconButton};
use crate::contract::{
    Access, Common, Component, Container, ContainerProps, Cx, FooterPlace, FooterRegion, FooterSlot, Gap, LeastWidth, NoValue, Outcome, Pad,
    PanelRules, Pointer as _, Props as _, Role, Scroll, Show as _, ShowContainer as _, Sizing, WordSetCx as _,
};
use crate::contract::{BodyCx, BodyLayout, MemoProps, MemoView, Outbox, PlainData, ThemeScope, Tracked};
use crate::display::{Divider, Elide, Shade, TargetMark, Text};
use crate::docking::divider::EdgeReach;
use crate::docking::{DockGrid, DockSizes};
use crate::layout::RowAlign;
use crate::layout_components::{LayoutStyle, Row, Stack};
use crate::runtime::access::{Name, part_key};
use crate::runtime::commands::{self, ResolvedCommand, resolver_in};
use crate::runtime::env::{AppValues, Env, EnvValue, Label, with_env};
use crate::style::{Adjust, BarRules, ComponentStyle, GlyphRole, StyleCx, SurfaceKind, TypeRole, UiTokens};
use crate::tabs::TornOff;
use craft_behavior::overlay::Side;
use craft_behavior::{IconId, Metrics, NavShape, Proposal, Roving, Sense, Value};
use craft_theme::ControlSize;
use egui::{Id, Rect, Response, Ui, Vec2};
use std::borrow::Cow;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;

mod data;
mod drag;
#[cfg(feature = "suite")]
pub(crate) mod stories;
#[cfg(feature = "suite")]
pub(crate) mod trials;

pub(crate) use data::show_tooltip;
pub use data::{LastUsed, RailTool, SlotId, ToolSlot, ToolTips, remembered, shown_tool, visible_slots};
use data::{row_groups, shown_of};
use drag::RailDrop;
pub(crate) use drag::SlotDrop;
pub use drag::{DropAt, ToolDrag, ToolDropped, drop_in_slot};

/// How tightly a tool rail packs its buttons. A rail publishes its density to its content ([`ToolRail::density`]),
/// and the dock sizes the rail's column from the same density ([`DockGrid::density`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, EnvValue, MemoProps)]
#[env(style)]
#[non_exhaustive]
pub enum RailDensity {
    /// Buttons `size.rail.button` apart: `size.rail.button` less `space.gap.tight` square, so a button and the tight
    /// gap after it take `size.rail.button`.
    #[default]
    Regular,
    /// Buttons a control high (`size.control.md`) square: a denser step than the scope's density gives, for an app
    /// whose compact toolbar packs its tools tighter than its other controls.
    Dense,
    /// The buttons of a regular or dense rail at a larger size, made with [`RailDensity::scaled`].
    #[non_exhaustive]
    Scaled {
        /// Whether the buttons are a [`Dense`](Self::Dense) rail's instead of a [`Regular`](Self::Regular) one's.
        dense: bool,
        /// The button's side as a percentage of the unscaled one.
        percent: u16,
    },
}

impl RailDensity {
    /// The percentages [`scaled`](Self::scaled) takes; one outside them becomes the nearer end.
    pub const PERCENT: std::ops::RangeInclusive<u16> = 100..=300;

    /// This density with its buttons at `percent` of their unscaled side: 100 is the unscaled density. The gaps between
    /// the buttons and the rail's padding keep their size, and the rows of a slot's flyout take their icons at the same
    /// percentage. At 100 those rows keep the icon scale of the scope they are in ([`MenuIconScale`]). The app sizes the
    /// glyph on the buttons itself.
    ///
    /// [`MenuIconScale`]: crate::menu::MenuIconScale
    #[must_use]
    pub fn scaled(self, percent: u16) -> RailDensity {
        let dense = self.is_dense();
        match percent.clamp(*Self::PERCENT.start(), *Self::PERCENT.end()) {
            100 if dense => RailDensity::Dense,
            100 => RailDensity::Regular,
            percent => RailDensity::Scaled { dense, percent },
        }
    }

    /// The percentage of its unscaled side a button has: 100 unless the density is [`scaled`](Self::scaled).
    pub fn percent(self) -> u16 {
        match self {
            RailDensity::Regular | RailDensity::Dense => 100,
            RailDensity::Scaled { percent, .. } => percent,
        }
    }

    /// Whether the buttons pack as a dense rail's, at any percentage.
    pub fn is_dense(self) -> bool {
        matches!(self, RailDensity::Dense | RailDensity::Scaled { dense: true, .. })
    }

    /// The side of a rail button at this density; a scaled side is in whole points, and no less than the unscaled one.
    pub fn button(self, tokens: &UiTokens) -> f32 {
        let side = if self.is_dense() { tokens.size.control.md } else { tokens.size.rail.button - tokens.space.gap.tight };
        self.scale(side)
    }

    /// `side`, an unscaled length of the rail, at this density's percentage.
    pub(crate) fn scale(self, side: f32) -> f32 {
        match self.percent() {
            100 => side,
            percent => (side * f32::from(percent) / 100.0).round().max(side.ceil()),
        }
    }
}

/// What the footer closure of [`ToolRail::show_rail`] is told.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct RailFooter {
    /// The rail's columns: with more than one, the host lays its buttons side by side.
    pub columns: usize,
    /// The footer stands in the rail's one row, after its buttons ([`ToolRail::footer_in_row`]): what the host draws
    /// goes side by side.
    pub in_row: bool,
}

/// The style of a tool rail: it paints its chrome surface and takes its spacing from the body gap its props name.
#[derive(Clone, Debug, Default, PartialEq, ComponentStyle)]
#[style(closed = "the dock sizes the rail's column and its steps from the tokens its buttons read; a `TokenAdjust` changes them all")]
#[non_exhaustive]
pub struct ToolRailStyle {
    /// Padding, the least size and the gap between parts.
    #[style(metrics)]
    metrics: Metrics,
}

/// The rows and stacks of a rail have no padding, whatever an app gives its own: the dock sizes the rail's column from the
/// tokens.
const FLUSH: &Adjust<LayoutStyle> = &Adjust::new("ui-panels.tool-rail", |style, _| style.metrics = Metrics::new());

/// What a tool rail reports.
#[derive(Debug)]
#[non_exhaustive]
pub struct ToolRailOutput<T> {
    /// The rail's response.
    pub response: Response,
    /// The tool the host should make current: the shown tool of a clicked slot, or the tool chosen in a flyout. Its
    /// command has run.
    pub select: Option<T>,
    /// The shown tool of a slot that was double clicked; the host decides what that means.
    pub double_clicked: Option<T>,
    /// The tool whose settings row ran, in the menu a right click opened ([`RailTool::settings`]).
    pub settings: Option<T>,
    /// The Edit Toolbar button's response while the rail shows it: the drawer takes it as its opener
    /// ([`ToolbarDrawer::opened_by`](crate::rails::ToolbarDrawer::opened_by)). While the rail shows the Extra Tools
    /// slot in its place this is `None`.
    pub edit_toolbar: Option<Response>,
    /// A click, Enter or Space ran the Edit Toolbar button: the host opens the drawer. The release that ends a hold on
    /// the button, which opens its flyout, is no click, though the response reports one.
    pub edit_toolbar_clicked: bool,
    /// The Edit Toolbar row of the Extra Tools slot's flyout ran: the host opens the drawer, as for a click on the
    /// Edit Toolbar button.
    pub edit_toolbar_row: bool,
    /// The slot whose flyout is open, in a pass where that slot's button ran: a slot whose view replays reports
    /// nothing.
    pub flyout: Option<SlotId>,
    /// A tool dropped on the rail while the toolbar is edited, and where it goes.
    pub dropped: Option<ToolDropped>,
    /// A group torn off the rail: `keys` and `grabbed` the slot, `pointer` where it tore off.
    pub torn_off: Option<TornOff<SlotId>>,
    /// The last-used tools after this pass, when the current tool moved a slot's remembered tool.
    pub last_used: Option<LastUsed<T>>,
}

impl<T: Value> Outcome for ToolRailOutput<T> {
    type Value = NoValue;

    fn response(&self) -> &Response {
        &self.response
    }
}

/// What the slot grid's view sends out of a run.
enum RailEvent<T> {
    Select(T),
    DoubleClicked(T),
    /// A tool's settings row ran.
    Settings(T),
    Flyout(SlotId),
    Dropped(ToolDropped),
    TornOff(TornOff<SlotId>),
    /// The Edit Toolbar button's response in the run.
    EditToolbar(Response),
    /// A measuring response, used only when no real response is available.
    MeasuredEditToolbar(Response),
    /// The Edit Toolbar row of the Extra Tools flyout ran.
    EditToolbarRow,
    /// A click, Enter or Space ran the Edit Toolbar button.
    EditToolbarClicked,
}

type FooterFn<'a> = Box<dyn FnMut(&mut Ui, RailFooter) + 'a>;

/// The rail of tool slots, laid out in a grid of columns: one `FlyoutButton` per visible slot showing the slot's shown
/// tool, the slot with the current tool toggled on. A click selects the shown tool, a row of the flyout selects that
/// tool. The rail takes as many columns as the width it gets holds, the most whole columns that fit
/// ([`DockGrid::rail`] in the scope's style): it is a button and the control padding wide at one column and a button and the tight gap wider for each further column,
/// and the slots fill the rows in reading order. The control padding surrounds the buttons; a slot that ends a group
/// leaves `space.gap.inline` after its row; slots within a group sit `space.gap.tight` apart. The Edit Toolbar button
/// follows the last slot; the host's footer stays in view under the slots, a divider rule and `space.gap.inline` below
/// them when that footer draws content (with [`footer_scrolls`](ToolRail::footer_scrolls) it scrolls with the slots
/// instead), and the slots scroll when the room is short under
/// an overlay bar in the end padding that shows only under the pointer (`Scroll::overlay`), or at rest too with
/// [`bar_at_rest`](ToolRail::bar_at_rest), and its
/// buttons show the rail's glyphs. The rail is exactly as tall as its rows and footer at the width it gets
/// ([`measure_rail`](ToolRail::measure_rail)). The buttons are one roving group: arrow keys move between them by the
/// grid. While the toolbar is edited the buttons are dragged and the rail takes drops, and reports the drop in the
/// output: on a button by where over it the drop falls ([`drop_in_slot`]), elsewhere on the rail as a slot of its own
/// beside the nearest button, and on a rail with no buttons as the last slot.
///
/// With [`extras`](ToolRail::extras) holding tools, the Edit Toolbar button's cell is the Extra Tools slot instead
/// (outside editing): it shows the edit icon until the current tool is one of the extras, then that tool, selected. A
/// click or a right click selects the slot's shown tool (the current extra tool, else the one used last, else the
/// first); the right click and a hold also open its flyout, which lists the Edit Toolbar row and then every extra tool.
///
/// A host whose footer holds buttons of its own (a toolbar of commands) counts them with
/// [`footer_cells`](ToolRail::footer_cells), so the rail takes columns for them too, and with
/// [`footer_in_row`](ToolRail::footer_in_row) they follow the rail's buttons in the same row where the width holds all
/// of them.
///
/// With `captions` the caption of the first slot of a row group that has one ([`ToolSlot::captioned`]) stands above
/// the group in the caption type, cut at the rail's width; without it a caption takes no room. The grid's width
/// ([`DockGrid::rail`]) does not change for captions, which only add height. With `tear_off` a group
/// torn off its flyout comes out in `torn_off`.
///
/// With an automation key (`Props::automation_key`), a slot's button is `<key>.<tool key>` of the tool it shows and
/// each flyout row `<key>.select.<tool key>` ([`RailTool::key`]); a tool without a key, or a group's tool the button
/// does not show, has no key on the rail.
#[derive(crate::contract::Component, crate::contract::Props)]
#[component(container, probe(ToolRail<'static, u8>))]
pub struct ToolRail<'a, T: Value + MemoProps + PlainData + 'static> {
    #[common]
    common: Common,
    #[container]
    props: ContainerProps,
    slots: &'a Tracked<Vec<ToolSlot<T>>>,
    current: &'a T,
    last_used: &'a Tracked<LastUsed<T>>,
    /// The side of the rail its flyouts and drawer open on: the side of the canvas.
    #[prop]
    opens: Side,
    /// Shows the Edit Toolbar button after the last slot, named by the label.
    #[prop(into)]
    edit_toolbar: Option<Label>,
    /// The icon of the Edit Toolbar button; an ellipsis unless set (a settings gear is production's).
    #[prop(into)]
    edit_icon: Option<IconId>,
    /// The Edit Toolbar button is drawn selected: the host made the button's own tool current (a click on it with no
    /// extra tools selects a tool that does nothing).
    #[prop(flag)]
    edit_toolbar_current: bool,
    /// The toolbar is being edited: the buttons are dragged and take drops, and show no flyouts.
    #[prop(flag)]
    editing: bool,
    /// The tools the user's toolbar settings hide.
    #[prop(into)]
    hidden: Option<&'a Tracked<Vec<T>>>,
    /// The Extra Tools: a slot the toolbar does not show, reached by the Edit Toolbar button's cell while it holds
    /// tools. Its id keys its last-used tool.
    #[prop(into)]
    extras: Option<&'a Tracked<ToolSlot<T>>>,
    /// Whether each flyout shows a tear-off bar along its end edge: tearing a group off by it reports `torn_off`.
    #[prop(flag)]
    tear_off: bool,
    /// Whether the slots' captions show above their row groups.
    #[prop(flag)]
    captions: bool,
    /// The tool whose button, or whose row while that slot's flyout is open, wears the target mark.
    #[prop]
    mark: Option<&'a T>,
    /// A request of the pass: scrolls the tool's slot into view and opens its flyout when the slot shows another tool.
    /// It selects nothing.
    #[prop]
    reveal: Option<&'a T>,
    /// An ordinary double-click on a tool slot's button opens its flyout, a one-row one for a one-tool slot, as in the
    /// reference application; the rail still reports the double click. The Extra Tools slot does not take part.
    #[prop(flag)]
    double_click_flyouts: bool,
    /// The pointer over a tool slot's or the Edit Toolbar button opens its flyout at once, a one-row one for a one-tool
    /// slot, and leaving both closes it ([`FlyoutButton`]'s `hover_opens`).
    #[prop(flag)]
    hover_flyouts: bool,
    /// Which buttons, the Edit Toolbar button's cell included, draw the corner triangle ([`FlyoutButton`]'s `marks`).
    #[prop]
    flyout_marks: FlyoutMarks,
    /// The tips the tools' buttons and flyout rows show in place of the command tooltip, where a tool has one.
    #[prop]
    tips: Option<&'a dyn ToolTips<T>>,
    /// How tightly the rail packs its buttons; its columns follow the rail grid at that density.
    #[prop]
    density: RailDensity,
    /// How the button of the current tool shows it is on.
    #[prop]
    active_look: ActiveLook,
    /// The look of the rules between the rail's parts, on the rail's own surface: the rule above the host's footer and
    /// the dividers the footer holds. Unless set, the rules are the theme's. They do not glow: with
    /// [`PanelRules::AccentGlow`] they look as with [`PanelRules::Accent`]. Layers opened from the rail keep the theme's
    /// divider, and so does every rail with the high contrast setting.
    #[prop]
    rules: PanelRules,
    /// The host's footer stands under the slots inside the scroll region, so in a rail too short for its rows and
    /// footer it scrolls with the slots instead of staying in view. Its controls, unless they are counted
    /// ([`footer_cells`](ToolRail::footer_cells)), join the buttons' roving group: Up and Down go to the nearest member
    /// of the row above or below, whatever its width, and Left and Right step through them all.
    #[prop(flag)]
    footer_scrolls: bool,
    /// How many buttons of a rail button's size the host's footer lays out in the rail's columns; none unless set. The
    /// rail takes up to as many columns as it has buttons of its own and these together, so the grid of its dock column
    /// counts them as well ([`DockGrid::rail`]). The arrow keys that move over the rail's own buttons do not reach
    /// them, wherever the footer stands. For a footer of buttons: with [`footer_scrolls`](ToolRail::footer_scrolls) an
    /// item whose height follows the rail's width (a swatch pair that fills it) is measured as tall as it is in a wide
    /// room, so a footer with one sets no cells.
    #[prop]
    footer_cells: usize,
    /// Where the width holds the rail's own buttons and the [`footer_cells`](ToolRail::footer_cells) in one row, the
    /// footer stands in that row after them, `space.gap.tight` apart and with no rule, and scrolls with them. A narrower
    /// rail, one without footer cells and one that shows a caption keep the footer under the slots. For a footer that
    /// draws nothing but its cells.
    #[prop(flag)]
    footer_in_row: bool,
    footer: Option<FooterFn<'a>>,
    /// The columns the rail lays out in this pass.
    columns: usize,
    /// The footer stands in the row of the rail's buttons in this pass.
    in_row: bool,
    /// The host's index and rect of each button the grid showed in this pass.
    shown: Rc<RefCell<Vec<(usize, Rect)>>>,
}

/// Where the host's footer stands in a pass.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum FooterAt {
    /// In the rail's footer region, in view under the slots.
    Region,
    /// In the body under the slots ([`ToolRail::footer_scrolls`]).
    Body,
    /// Counted cells that scroll: the footer region, at a slot under the grid.
    Under,
    /// Counted cells in the row of the rail's buttons ([`ToolRail::footer_in_row`]): the footer region, at a slot after
    /// them.
    Row,
}

impl<'a, T: Value + MemoProps + PlainData + 'static> ToolRail<'a, T> {
    /// A one-column rail named `label` over `slots`, with `current` the host's tool and `last_used` what the slots
    /// showed last.
    pub fn new(label: impl Into<Label>, slots: &'a Tracked<Vec<ToolSlot<T>>>, current: &'a T, last_used: &'a Tracked<LastUsed<T>>) -> Self {
        let props = ContainerProps::new()
            .surface(SurfaceKind::Chrome)
            .pad(Pad::Control)
            .sizing(Sizing::Content)
            .layout(BodyLayout::stack())
            .child_size(ControlSize::Md)
            .child_glyphs(GlyphRole::ToolRail)
            .scroll(Scroll::vertical().overlay())
            .footer(FooterRegion::new().rule(true).gap(Gap::Inline));
        ToolRail {
            common: Common::new(),
            props,
            slots,
            current,
            last_used,
            opens: Side::End,
            edit_toolbar: None,
            edit_icon: None,
            edit_toolbar_current: false,
            editing: false,
            hidden: None,
            extras: None,
            tear_off: false,
            captions: false,
            mark: None,
            reveal: None,
            double_click_flyouts: false,
            hover_flyouts: false,
            flyout_marks: FlyoutMarks::Groups,
            tips: None,
            density: RailDensity::Regular,
            active_look: ActiveLook::Accent,
            rules: PanelRules::Theme,
            footer_scrolls: false,
            footer_cells: 0,
            footer_in_row: false,
            footer: None,
            columns: 1,
            in_row: false,
            shown: Rc::default(),
        }
        .label(label)
    }

    /// The rail, what it shows and the flyouts it opens resolve their tokens through `scope` (a compact rail's
    /// density), and its columns follow the rail grid in that scope ([`DockGrid::rail`]). A host whose dock is not in
    /// `scope` gives the rail's column that grid resolved there:
    /// `DockGrid::rail(cells).resolved(&StyleCx::with_scoped(ui, &scope, DockSizes::style))`.
    // PLAN: the sheet has `prepare` read the rail's own `ContainerProps::theme`, which no builder of the rail set: a
    // bare `#[container]` does not forward `theme`.
    #[must_use]
    pub fn theme(mut self, scope: ThemeScope) -> Self {
        self.props = std::mem::take(&mut self.props).theme(scope);
        self
    }

    /// The overlay bar of a rail too short for its rows also shows while the pointer is away from the rail
    /// ([`Scroll::at_rest`]).
    #[must_use]
    pub fn bar_at_rest(mut self) -> Self {
        self.props = std::mem::take(&mut self.props).scroll(Scroll::vertical().overlay().at_rest());
        self
    }

    /// The cells the rail has columns for: its visible slots, the Edit Toolbar button and the host's
    /// [`footer_cells`](Self::footer_cells).
    fn cells(&self) -> usize {
        let slots = visible_slots(self.slots, hidden_in(self.hidden)).len();
        slots.saturating_add(usize::from(self.edit_toolbar.is_some())).saturating_add(self.footer_cells)
    }

    /// Whether the host's footer stands in the rail's row at `columns` columns ([`footer_in_row`](Self::footer_in_row)).
    fn joins_row(&self, columns: usize) -> bool {
        let captioned = || self.captions && visible_slots(self.slots, hidden_in(self.hidden)).iter().any(|(at, _)| self.slots[*at].caption.is_some());
        self.footer_in_row && self.footer_cells > 0 && columns >= self.cells() && !captioned()
    }

    /// The rail grid of `cells` cells in the scope `ui` is in, with the rail's own scope (`ContainerProps::theme`) on top,
    /// as the dock column around the rail sizes it.
    fn grid(&self, ui: &Ui, cells: usize) -> DockGrid {
        let sizes = match &self.props.theme {
            Some(scope) => StyleCx::with_scoped(ui, scope, DockSizes::style),
            None => DockSizes::of_scope(ui),
        };
        DockGrid::rail(cells).density(self.density).resolved(&sizes)
    }

    /// Sets up the pass for a rail `width` wide: its columns, its roving grid and its footer. Returns what the body
    /// draws from.
    fn prepare(&mut self, ui: &Ui, width: f32, footer: impl FnMut(&mut Ui, RailFooter) + 'a) -> Draw<'a, T> {
        self.columns = usize::from(self.grid(ui, self.cells()).steps_within(width));
        // Where the divider of the rail's dock column lies over the rail's end padding, the bar stands beside it.
        if let Some(scroll) = &mut self.props.scroll {
            *scroll = scroll.clear(Env::of(ui).get::<EdgeReach>().0);
        }
        let footer: FooterFn<'a> = Box::new(footer);
        self.in_row = self.joins_row(self.columns);
        let place = match (self.in_row, self.footer_scrolls) {
            (true, _) => FooterAt::Row,
            (false, true) if self.footer_cells > 0 => FooterAt::Under,
            (false, true) => FooterAt::Body,
            (false, false) => FooterAt::Region,
        };
        // The controls of a footer in the body join the buttons' roving group, in lines the host lays out, so with more
        // than one column Up and Down go by where the members stand.
        let shape = if place == FooterAt::Body && self.columns > 1 { NavShape::PlacedRows } else { NavShape::wrapped_grid(self.columns) };
        self.props = std::mem::take(&mut self.props).roving(Roving::new(shape));
        // A footer that stays in view is the rail's footer region. One of counted cells is that region wherever it
        // stands: its buttons keep their ids, so the focus, when the footer moves, and the arrow keys of the slots'
        // grid do not count them. Any other footer that scrolls stands in the body.
        if matches!(place, FooterAt::Row | FooterAt::Under) {
            self.props.footer = Some(FooterRegion::new().place(FooterPlace::Body));
        }
        let scrolled = if place == FooterAt::Body {
            self.props.footer = None;
            Some(footer)
        } else {
            self.footer = Some(footer);
            None
        };
        Draw {
            slots: self.slots,
            current: self.current,
            last_used: self.last_used,
            hidden: self.hidden,
            extras: self.extras,
            editing: self.editing,
            edit_label: self.edit_toolbar.clone(),
            edit_icon: self.edit_icon.clone(),
            edit_current: self.edit_toolbar_current,
            opens: self.opens,
            columns: self.columns,
            captions: self.captions,
            tear_off: self.tear_off,
            tips: self.tips,
            mark: self.mark,
            reveal: self.reveal,
            double_click_flyouts: self.double_click_flyouts,
            hover_flyouts: self.hover_flyouts,
            flyout_marks: self.flyout_marks,
            key: self.automation_key_ref().map(Arc::from),
            place,
            counted: self.footer_cells > 0,
            footer: scrolled,
        }
    }
}

/// The tools a rail hides: the host's, or none.
fn hidden_in<T: PlainData>(hidden: Option<&Tracked<Vec<T>>>) -> &[T] {
    hidden.map_or(&[], |hidden| hidden.as_slice())
}

/// What the grid's memoized view reads: the slots and the tool state they show, and an outbox for what the buttons
/// report. The host's footer is not in it: it runs every pass, outside the view.
#[derive(MemoProps)]
struct GridProps<'a, T: PlainData> {
    slots: &'a Tracked<Vec<ToolSlot<T>>>,
    current: &'a T,
    last_used: &'a Tracked<LastUsed<T>>,
    hidden: Option<&'a Tracked<Vec<T>>>,
    extras: Option<&'a Tracked<ToolSlot<T>>>,
    editing: bool,
    edit_label: Option<Label>,
    edit_icon: Option<IconId>,
    edit_current: bool,
    opens: Side,
    columns: usize,
    captions: bool,
    tear_off: bool,
    tips: Option<&'a HostTips<'a, T>>,
    mark: Option<&'a T>,
    reveal: Option<&'a T>,
    double_click_flyouts: bool,
    hover_flyouts: bool,
    flyout_marks: FlyoutMarks,
    /// The rail's automation key, which its slots and flyout rows are keyed under: a new key reruns the grid.
    key: Option<Arc<str>>,
    /// The host's footer follows the buttons in their row, which the rail centres, so the grid is as wide as its buttons.
    in_row: bool,
    /// Counted footer cells stand under the buttons: the grid starts where their lines do, so the columns line up.
    over_cells: bool,
    sent: Outbox<'a, RailEvent<T>>,
}

/// The host's tool tips, keyed by which tools have a tip, how they follow the tooltip preference, how long they wait,
/// and the host's revision of their content.
#[derive(MemoProps)]
struct HostTips<'a, T> {
    #[memo_props(
        covered_by = "has",
        reason = "away from the pointer the grid reads only which tools have a tip; a tip's body shows while the pointer rests on its button, when the view runs in every pass, or while its button holds keyboard focus, when the host's revision covers a changed body"
    )]
    tips: &'a dyn ToolTips<T>,
    /// Whether each tool of the slots, in order, has a tip.
    has: Vec<bool>,
    independent_of_plain_tooltips: bool,
    delay: Option<f64>,
    revision: u64,
}

impl<'a, T> HostTips<'a, T> {
    /// The tips of `tips` for the tools of `slots`.
    fn new<'s>(tips: &'a dyn ToolTips<T>, slots: impl IntoIterator<Item = &'s ToolSlot<T>>) -> Self
    where
        T: 's,
    {
        let has = slots.into_iter().flat_map(|slot| &slot.tools).map(|tool| tips.has(&tool.id)).collect();
        HostTips { tips, has, independent_of_plain_tooltips: tips.independent_of_plain_tooltips(), delay: tips.delay(), revision: tips.revision() }
    }
}

/// What the body of one pass draws from.
struct Draw<'a, T: PlainData> {
    slots: &'a Tracked<Vec<ToolSlot<T>>>,
    current: &'a T,
    last_used: &'a Tracked<LastUsed<T>>,
    hidden: Option<&'a Tracked<Vec<T>>>,
    extras: Option<&'a Tracked<ToolSlot<T>>>,
    editing: bool,
    edit_label: Option<Label>,
    edit_icon: Option<IconId>,
    edit_current: bool,
    opens: Side,
    columns: usize,
    captions: bool,
    tear_off: bool,
    tips: Option<&'a dyn ToolTips<T>>,
    mark: Option<&'a T>,
    reveal: Option<&'a T>,
    double_click_flyouts: bool,
    hover_flyouts: bool,
    flyout_marks: FlyoutMarks,
    key: Option<Arc<str>>,
    /// Where the host's footer stands.
    place: FooterAt,
    /// The host counted the footer's buttons ([`ToolRail::footer_cells`]).
    counted: bool,
    /// The host's footer when it stands in the body ([`FooterAt::Body`]).
    footer: Option<FooterFn<'a>>,
}

impl<T: Value + MemoProps + PlainData> Draw<'_, T> {
    /// The rail's body: the grid, and under it the host's footer when it scrolls with the slots, after a divider rule
    /// and `space.gap.inline` when that footer draws content, as the footer region shows it. A footer in the row of the
    /// buttons follows them there, and the row sits at the centre of the rail as the grid alone does.
    fn body(&mut self, ui: &mut Ui, events: &mut Vec<RailEvent<T>>) -> (Option<Id>, Vec<(usize, Rect)>) {
        let mut ran = None;
        match self.place {
            FooterAt::Row => {
                // An empty grid would still take a gap before the footer's first button.
                let buttons = self.edit_label.is_some() || !visible_slots(self.slots, hidden_in(self.hidden)).is_empty();
                Row::new().adjust(FLUSH).fill_width().align(RowAlign::Center).show(ui, |ui, _| {
                    // The slot fills the row it is in, so a row as wide as its content holds it for the centred one.
                    Row::new().adjust(FLUSH).gap(Gap::Tight).show(ui, |ui, _| {
                        ran = buttons.then(|| self.run(ui, events));
                        let _ = FooterSlot::new().show(ui);
                    });
                });
                return ran.unwrap_or_default();
            }
            FooterAt::Under => {
                Stack::new().adjust(FLUSH).fill_width().gap(Gap::None).show(ui, |ui, _| {
                    ran = Some(self.run(ui, events));
                    Stack::new().adjust(FLUSH).fill_width().gap(Gap::Inline).show(ui, |ui, _| {
                        Divider::horizontal().show(ui);
                        let _ = FooterSlot::new().show(ui);
                    });
                });
                return ran.unwrap_or_default();
            }
            FooterAt::Region | FooterAt::Body => {}
        }
        let Some(mut footer) = self.footer.take() else { return self.run(ui, events) };
        let columns = self.columns;
        Stack::new()
            .adjust(FLUSH)
            .fill_width()
            // A least width makes the rail measure the stack again across the width its slots settle on, so a footer
            // item whose height follows its width (a swatch pair that fills it) is measured as tall as it shows.
            .least_width(LeastWidth::Points(1))
            .footer(|ui, _| footer(ui, RailFooter { columns, in_row: false }))
            .footer_rule()
            .footer_gap(Gap::Inline)
            .show(ui, |ui, _| ran = Some(self.run(ui, events)));
        self.footer = Some(footer);
        ran.unwrap_or_default()
    }

    /// Shows the grid as a memoized view; what the buttons report goes into `events` (nothing on a replay). Returns the
    /// Edit Toolbar button's id while the rail shows it, and the host's index and rect of each slot button.
    fn run(&self, ui: &mut Ui, events: &mut Vec<RailEvent<T>>) -> (Option<Id>, Vec<(usize, Rect)>) {
        // The Extra Tools slot's tools count too: the grid shows their buttons.
        let tips = self.tips.map(|tips| HostTips::new(tips, self.slots.iter().chain(self.extras.map(|extras| &**extras))));
        let props = GridProps {
            slots: self.slots,
            current: self.current,
            last_used: self.last_used,
            hidden: self.hidden,
            extras: self.extras,
            editing: self.editing,
            edit_label: self.edit_label.clone(),
            edit_icon: self.edit_icon.clone(),
            edit_current: self.edit_current,
            opens: self.opens,
            columns: self.columns,
            captions: self.captions,
            tear_off: self.tear_off,
            tips: tips.as_ref(),
            mark: self.mark,
            reveal: self.reveal,
            double_click_flyouts: self.double_click_flyouts,
            hover_flyouts: self.hover_flyouts,
            flyout_marks: self.flyout_marks,
            key: self.key.clone(),
            in_row: self.place == FooterAt::Row,
            over_cells: self.counted && self.place != FooterAt::Row,
            sent: Outbox::new(events),
        };
        // Under a scrolled footer the whole grid can be out of view: its buttons keep their places for the arrow keys.
        MemoView::new("slots", props, grid::<T>).shown_out_of_view().show(ui).unwrap_or_default()
    }
}

/// The grid of buttons in rows of `columns`, each row group under its caption while the rail shows captions. The result
/// is the Edit Toolbar button's id, which the rail's output turns into its response, and the host's index and rect of
/// each slot button, around which the rail takes drops.
fn grid<T: Value + MemoProps + PlainData>(props: &mut GridProps<'_, T>, ui: &mut Ui) -> (Option<Id>, Vec<(usize, Rect)>) {
    let GridProps {
        slots,
        current,
        last_used,
        hidden,
        extras,
        editing,
        edit_current,
        columns,
        opens,
        captions,
        tear_off,
        tips,
        mark,
        reveal,
        double_click_flyouts,
        hover_flyouts,
        flyout_marks,
        ..
    } = *props;
    let tips = tips.map(|tips| tips.tips);
    let visible = visible_slots(slots, hidden_in(hidden));
    let cells = visible.len() + usize::from(props.edit_label.is_some());
    let at: Vec<usize> = visible.iter().map(|(index, _)| *index).collect();
    // The first caption among a group's slots heads the group.
    let caption_of = |group: &[usize]| {
        let first = *group.first()?;
        let end = group.last().map_or(first, |last| (last + columns).min(cells));
        visible.get(first..end.min(visible.len()))?.iter().find_map(|(index, _)| slots[*index].caption.clone())
    };
    let (mut edit_toolbar, mut shown_at) = (None, Vec::with_capacity(visible.len()));
    let rail_key = props.key.clone();
    let row_keys = rail_key.as_deref().map(|rail| part_key(rail, "select"));
    let sent = &mut props.sent;
    // The grid of buttons sits at the centre of the rail's width, unless the rail centres the row it shares or the
    // grid may be short of the rail's columns over the footer's cells.
    let row = match (props.in_row, props.over_cells) {
        (true, _) => Row::new().adjust(FLUSH),
        (false, true) => Row::new().adjust(FLUSH).fill_width(),
        (false, false) => Row::new().adjust(FLUSH).fill_width().align(RowAlign::Center),
    };
    row.show(ui, |ui, _| {
        // The centred row may run its body more than once in a pass (a measuring run first); the last run's buttons
        // are the ones shown.
        (edit_toolbar, shown_at) = (None, Vec::with_capacity(visible.len()));
        Stack::new().adjust(FLUSH).gap(Gap::Inline).show(ui, |ui, _| {
            for group in row_groups(slots, &at, cells, columns) {
                let caption = captions.then(|| caption_of(&group)).flatten();
                Stack::new().adjust(FLUSH).gap(Gap::Tight).show(ui, |ui, _| {
                    if let Some(caption) = caption.clone() {
                        Text::new(caption).id_salt(("caption", group[0])).role(TypeRole::Caption).shade(Shade::Muted).elide(Elide::End).show(ui);
                    }
                    for &first in &group {
                        Row::new().adjust(FLUSH).gap(Gap::Tight).show(ui, |ui, _| {
                            for k in first..(first + columns).min(cells) {
                                match visible.get(k) {
                                    Some((index, tools)) => {
                                        let slot = &slots[*index];
                                        let row_of = |tool: Option<&T>| tool.and_then(|tool| tools.iter().position(|own| own.id == *tool));
                                        let tips = tips.map(|tips| HostTips::new(tips, std::slice::from_ref(slot)));
                                        let mut events = Vec::new();
                                        let props = SlotProps {
                                            slots,
                                            index: *index,
                                            current: slot.tools.iter().any(|tool| tool.id == *current).then_some(current),
                                            last_used: last_used.get(slot.id),
                                            hidden,
                                            editing,
                                            opens,
                                            columns,
                                            tear_off,
                                            tips: tips.as_ref(),
                                            marked: row_of(mark),
                                            reveal: row_of(reveal),
                                            double_click_flyouts,
                                            hover_flyouts,
                                            flyout_marks,
                                            key: rail_key.clone(),
                                            row_keys: row_keys.clone(),
                                            sent: Outbox::new(&mut events),
                                        };
                                        // Each slot is a view of its own: a press held on one button, or its open
                                        // flyout, runs that slot's view while the others replay. A button scrolled out
                                        // of the rail's view stays a focus stop and an accessibility node.
                                        let view = MemoView::new(("slot", slot.id), props, slot_button::<T>).shown_out_of_view();
                                        let shown = view.show(ui).flatten();
                                        if let Some(rect) = shown
                                            && !crate::runtime::measure::active(ui.ctx())
                                        {
                                            shown_at.push((*index, rect));
                                        }
                                        for event in events {
                                            sent.send(event);
                                        }
                                    }
                                    None => {
                                        let label = props.edit_label.clone().unwrap_or(Label::Empty);
                                        let icon = props.edit_icon.clone().unwrap_or_else(|| IconId::new("more"));
                                        match extras.filter(|extras| !editing && !extras.tools.is_empty()) {
                                            Some(extras) => {
                                                let marked = mark.and_then(|mark| extras.tools.iter().position(|tool| tool.id == *mark));
                                                let extra = ExtraSlot {
                                                    slot: extras,
                                                    current,
                                                    last_used,
                                                    opens,
                                                    hover_flyouts,
                                                    flyout_marks,
                                                    label,
                                                    icon,
                                                    tips,
                                                    marked,
                                                };
                                                for event in extra.show(ui) {
                                                    sent.send(event);
                                                }
                                            }
                                            // While the toolbar is edited the cell stays the plain Edit Toolbar button.
                                            None if editing => {
                                                // On a scaled rail it keeps the scaled cell's size, as a slot without a flyout.
                                                let response = if Env::of(ui).get::<RailDensity>().percent() == 100 {
                                                    IconButton::new(icon).id_salt("edit-toolbar").label(label).show(ui).response
                                                } else {
                                                    let more = FlyoutButton::<T>::new(&[], current).id_salt("edit-toolbar");
                                                    more.label(label).idle_icon(icon).show(ui).response
                                                };
                                                edit_toolbar = Some(response.id);
                                                if !crate::runtime::measure::active(ui.ctx()) {
                                                    sent.send(RailEvent::EditToolbar(response));
                                                } else {
                                                    sent.send(RailEvent::MeasuredEditToolbar(response));
                                                }
                                            }
                                            // Without extra tools the cell is a slot of its own (photocraft#17831): a click reports
                                            // `edit_toolbar_clicked`, and a hold, a drag away or a right click opens a flyout of
                                            // the one Edit Toolbar row. It is drawn selected while the host's tool for it is current
                                            // (`edit_toolbar_current`, photocraft#17833).
                                            None => {
                                                let more = FlyoutButton::<T>::new(&[], current)
                                                    .id_salt("edit-toolbar")
                                                    .label(label.clone())
                                                    .opens(opens)
                                                    .hover_opens(hover_flyouts)
                                                    .marks(flyout_marks)
                                                    .lead_row(label)
                                                    .idle_icon(icon);
                                                // Only the host's current tool sets a state; otherwise the cell reports none.
                                                let more = if edit_current { more.selected(true) } else { more }.show(ui);
                                                edit_toolbar = Some(more.response.id);
                                                if more.lead_ran {
                                                    sent.send(RailEvent::EditToolbarRow);
                                                }
                                                if more.activated {
                                                    sent.send(RailEvent::EditToolbarClicked);
                                                }
                                                if !crate::runtime::measure::active(ui.ctx()) {
                                                    sent.send(RailEvent::EditToolbar(more.response));
                                                } else {
                                                    sent.send(RailEvent::MeasuredEditToolbar(more.response));
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        });
                    }
                });
            }
        });
    });
    (edit_toolbar, shown_at)
}

/// Tells `commands::shown` where a slot's tools are: its button shows the tool `shown`, and its flyout holds the rest.
/// `states` are the resolved commands of `tools`, in order. A measuring run shows nothing.
fn note_shown<T>(ui: &Ui, rect: Rect, tools: &[&RailTool<T>], shown: &RailTool<T>, states: &[Option<Arc<ResolvedCommand>>]) {
    if crate::runtime::measure::active(ui.ctx()) {
        return;
    }
    let is_shown = |tool: &RailTool<T>| std::ptr::eq(tool, shown);
    let state = tools.iter().position(|tool| is_shown(tool)).and_then(|at| states.get(at)).and_then(Option::as_ref);
    let label = state.map_or(Label::Empty, |state| Label::Shared(Arc::clone(&state.label)));
    let behind = tools.iter().filter(|tool| !is_shown(tool)).map(|tool| tool.command.clone()).collect();
    commands::shows_group(ui, rect, label, &Arc::new(shown.command.clone()), &behind);
}

/// As [`note_shown`], for a button named `label` that shows none of its `tools`: it holds them all.
fn note_held<T>(ui: &Ui, rect: Rect, tools: &[&RailTool<T>], label: Label) {
    if !crate::runtime::measure::active(ui.ctx()) {
        commands::holds_group(ui, rect, label, &tools.iter().map(|tool| tool.command.clone()).collect());
    }
}

/// The Extra Tools slot in the Edit Toolbar button's cell.
struct ExtraSlot<'a, T> {
    slot: &'a ToolSlot<T>,
    current: &'a T,
    last_used: &'a LastUsed<T>,
    opens: Side,
    hover_flyouts: bool,
    flyout_marks: FlyoutMarks,
    /// The Edit Toolbar row's name, which also names the slot while it shows the edit icon.
    label: Label,
    icon: IconId,
    /// The host's tool tips, as an ordinary slot's button shows them.
    tips: Option<&'a dyn ToolTips<T>>,
    /// The row of the tool that wears the target mark, as for an ordinary slot.
    marked: Option<usize>,
}

impl<T: Value + MemoProps + PlainData> ExtraSlot<'_, T> {
    /// Shows the slot's button; returns what it reported.
    fn show(self, ui: &mut Ui) -> Vec<RailEvent<T>> {
        let ExtraSlot { slot, current, last_used, opens, hover_flyouts, flyout_marks, label, icon, tips, marked } = self;
        let resolve = resolver_in(ui);
        let states: Vec<Option<Arc<ResolvedCommand>>> = slot.tools.iter().map(|tool| resolve(tool.command.clone())).collect();
        let backdrop = crate::runtime::env::Env::of(ui).get::<crate::style::ModalBackdrop>();
        let enabled = |tool: &RailTool<T>| {
            let at = slot.tools.iter().position(|own| std::ptr::eq(own, tool));
            at.and_then(|at| states.get(at)).and_then(Option::as_ref).is_some_and(|resolved| resolved.shows_enabled(backdrop))
        };
        let tools: Vec<&RailTool<T>> = slot.tools.iter().collect();
        let Some(shown) = shown_tool(current, slot.id, &tools, last_used, enabled) else { return Vec::new() };
        let selected = slot.tools.iter().any(|tool| tool.id == *current && enabled(tool));
        let mut button = FlyoutButton::new(&slot.tools, &shown.id)
            .id_salt("extra-tools")
            .label(label.clone())
            .selected(selected)
            .resolved(&states)
            .opens(opens)
            .hover_opens(hover_flyouts)
            .marks(flyout_marks)
            .lead_row(label.clone())
            .idle_icon(icon)
            .context_selects();
        if let Some(tips) = tips {
            button = button.tips(tips);
        }
        if let Some(at) = marked {
            button = button.marked_row(at);
        }
        let out = show_tooltip(button, ui, tips, &shown.id);
        // The idle face is the edit icon, under the slot's own name: the button is then no tool's own.
        if selected {
            note_shown(ui, out.response.rect, &tools, shown, &states);
        } else {
            note_held(ui, out.response.rect, &tools, label);
        }
        // The slot wears the mark; while its flyout is open the tool's row does.
        if marked.is_some() && !out.opened {
            TargetMark::new(out.response.rect).id_salt(("mark", slot.id)).show_mark(ui);
        }
        let mut events = Vec::new();
        if let Some(tool) = out.select {
            events.push(RailEvent::Select(tool));
        }
        if out.double_clicked {
            events.push(RailEvent::DoubleClicked(shown.id.clone()));
        }
        if out.settings_ran {
            events.push(RailEvent::Settings(shown.id.clone()));
        }
        if out.lead_ran {
            events.push(RailEvent::EditToolbarRow);
        }
        if out.opened {
            events.push(RailEvent::Flyout(slot.id));
        }
        events
    }
}

/// What one slot's memoized view reads: the slot (by its index among the host's slots), the tool state its button
/// shows, the rows of its tools that wear the mark or are revealed, and an outbox for what the button reports. The
/// tool state is the slot's own, so a tool switch reruns only the slots it moves.
#[derive(MemoProps)]
struct SlotProps<'a, T: PlainData> {
    slots: &'a Tracked<Vec<ToolSlot<T>>>,
    index: usize,
    /// The host's current tool while the slot holds it.
    current: Option<&'a T>,
    /// The tool the slot remembers.
    last_used: Option<&'a T>,
    hidden: Option<&'a Tracked<Vec<T>>>,
    editing: bool,
    opens: Side,
    columns: usize,
    tear_off: bool,
    tips: Option<&'a HostTips<'a, T>>,
    marked: Option<usize>,
    reveal: Option<usize>,
    double_click_flyouts: bool,
    hover_flyouts: bool,
    flyout_marks: FlyoutMarks,
    /// The rail's automation key, which the slot is keyed under by the tool it shows.
    key: Option<Arc<str>>,
    /// The key the slot's flyout rows are keyed under.
    row_keys: Option<Arc<str>>,
    sent: Outbox<'a, RailEvent<T>>,
}

/// One slot's button, with the mark beside it while the slot wears it. The result is the button's rect, `None` for a
/// slot whose tools are all hidden.
fn slot_button<T: Value + MemoProps + PlainData>(props: &mut SlotProps<'_, T>, ui: &mut Ui) -> Option<Rect> {
    let SlotProps {
        slots,
        index,
        current,
        last_used,
        hidden,
        editing,
        opens,
        columns,
        tear_off,
        tips,
        marked,
        reveal,
        double_click_flyouts,
        hover_flyouts,
        flyout_marks,
        ..
    } = *props;
    let tips = tips.map(|tips| tips.tips);
    let slot = slots.get(index)?;
    let hidden = hidden_in(hidden);
    let tools: Vec<&RailTool<T>> = slot.tools.iter().filter(|tool| !hidden.contains(&tool.id)).collect();
    // The slot's tool commands, resolved once for the run: the button shows these and reads none again.
    let resolve = resolver_in(ui);
    let states: Vec<Option<Arc<ResolvedCommand>>> = tools.iter().map(|tool| resolve(tool.command.clone())).collect();
    // The look: behind a modal under a clear backdrop the tools stay as they are (`ResolvedCommand::shows_enabled`).
    let backdrop = crate::runtime::env::Env::of(ui).get::<crate::style::ModalBackdrop>();
    let on = |at: usize| states.get(at).and_then(Option::as_ref).is_some_and(|resolved| resolved.shows_enabled(backdrop));
    let enabled = |tool: &RailTool<T>| tools.iter().position(|own| std::ptr::eq(*own, tool)).is_some_and(on);
    // The slot's own tools, unless the host hides some of them.
    let owned: Cow<'_, [RailTool<T>]> = if tools.len() == slot.tools.len() {
        Cow::Borrowed(slot.tools.as_slice())
    } else {
        Cow::Owned(tools.iter().map(|tool| (*tool).clone()).collect())
    };
    let shown = shown_of(current, last_used, &tools, enabled)?;
    // A slot shows as selected only while the current tool can be used: a greyed current tool is no choice.
    let selected = current.is_some_and(|current| tools.iter().enumerate().any(|(at, tool)| tool.id == *current && on(at)));
    let mut button = FlyoutButton::new(&owned, &shown.id)
        .double_click_opens(double_click_flyouts)
        .hover_opens(hover_flyouts)
        .marks(flyout_marks)
        .id_salt(("slot", slot.id))
        .selected(selected)
        .enabled((0..tools.len()).any(on))
        // A right click makes the slot's tool current, as a hold does (photocraft#28433).
        .context_selects()
        .resolved(&states)
        .opens(opens);
    if editing {
        button = button.edit(SlotEdit::new(slot.id, index, slot.tools.len(), columns == 1));
    }
    if tear_off {
        button = button.tear_off();
    }
    if let Some(tips) = tips {
        button = button.tips(tips);
    }
    if let Some(at) = marked {
        button = button.marked_row(at);
    }
    if let Some(at) = reveal {
        button = button.reveal_row(at);
    }
    // The slot is keyed by the tool it shows; the group's other tools are reached through their flyout rows.
    if let Some(rail) = props.key.as_deref()
        && let Some(tool) = shown.key.as_deref()
    {
        button = button.automation_key(part_key(rail, tool));
    }
    if let Some(rows) = &props.row_keys {
        button = button.row_keys(rows.clone());
    }
    let out = show_tooltip(button, ui, tips, &shown.id);
    note_shown(ui, out.response.rect, &tools, shown, &states);
    // The slot wears the mark; while its flyout is open the tool's row does.
    if marked.is_some() && !out.opened {
        TargetMark::new(out.response.rect).id_salt(("mark", slot.id)).show_mark(ui);
    }
    let sent = &mut props.sent;
    if let Some(pointer) = out.torn_off {
        sent.send(RailEvent::TornOff(TornOff::new(vec![slot.id], slot.id, pointer)));
    }
    if let Some(tool) = out.select {
        sent.send(RailEvent::Select(tool));
    }
    if out.double_clicked {
        sent.send(RailEvent::DoubleClicked(shown.id.clone()));
    }
    if out.settings_ran {
        sent.send(RailEvent::Settings(shown.id.clone()));
    }
    if out.opened {
        sent.send(RailEvent::Flyout(slot.id));
    }
    if let Some(dropped) = out.dropped {
        sent.send(RailEvent::Dropped(dropped));
    }
    Some(out.response.rect)
}

impl<'a, T: Value + MemoProps + PlainData + 'static> ToolRail<'a, T> {
    /// Shows the rail in the width `ui` has left. `footer` draws under the last slot (colour chips, Quick Mask,
    /// Screen Mode); it stays in view when the room is short, unless it scrolls with the slots
    /// ([`footer_scrolls`](ToolRail::footer_scrolls)).
    pub fn show_rail(mut self, ui: &mut Ui, footer: impl FnMut(&mut Ui, RailFooter) + 'a) -> ToolRailOutput<T> {
        self = self.with_changes(ui);
        let room = ui.available_width();
        self.show_within(ui, room, footer)
    }

    /// Shows the rail one column wide, for a host that lays it at the start of a row (the full-window workspaces'
    /// tool strips): the width `ui` has left belongs to what follows it in the row.
    pub fn show_column(mut self, ui: &mut Ui, footer: impl FnMut(&mut Ui, RailFooter) + 'a) -> ToolRailOutput<T> {
        self = self.with_changes(ui);
        let one = self.grid(ui, 1).width(1);
        self.show_within(ui, one, footer)
    }

    /// Shows the rail laid out `width` wide.
    fn show_within(mut self, ui: &mut Ui, width: f32, footer: impl FnMut(&mut Ui, RailFooter) + 'a) -> ToolRailOutput<T> {
        let mut draw = self.prepare(ui, width, footer);
        let editing = draw.editing;
        // The last-used tools after this pass: derived while the slots, the remembered and hidden tools and the current tool are as they were.
        let key =
            (draw.slots.revision(), draw.last_used.revision(), draw.hidden.map(Tracked::revision), draw.extras.map(Tracked::revision), draw.current);
        let last = crate::runtime::derived::derived(ui.ctx(), ui.scope_id().with("remembered"), &key, || {
            let next = remembered(draw.slots, draw.current, draw.last_used);
            // The Extra Tools slot remembers its current tool like any slot.
            match draw.extras {
                Some(extras) => remembered(std::slice::from_ref(&**extras), draw.current, next.as_ref().unwrap_or(draw.last_used)).or(next),
                None => next,
            }
        });
        let last = last.as_ref().clone();
        let (mut events, mut edit_toolbar, laid) = (Vec::new(), None, Rc::clone(&self.shown));
        let shown = self.show(ui, |ui, _| {
            let (edit, slots) = draw.body(ui, &mut events);
            edit_toolbar = edit;
            *laid.borrow_mut() = slots;
        });
        let (mut select, mut double_clicked, mut flyout, mut dropped, mut torn_off, mut ran, mut measured) =
            (None, None, None, None, None, None, None);
        let (mut edit_toolbar_row, mut edit_toolbar_clicked) = (false, false);
        let mut settings = None;
        for event in events {
            match event {
                RailEvent::Select(tool) => select = Some(tool),
                RailEvent::DoubleClicked(tool) => double_clicked = Some(tool),
                RailEvent::Settings(tool) => settings = Some(tool),
                RailEvent::Flyout(slot) => flyout = Some(slot),
                RailEvent::Dropped(drop) => dropped = Some(drop),
                RailEvent::TornOff(torn) => torn_off = Some(torn),
                RailEvent::EditToolbar(response) => ran = Some(response),
                RailEvent::MeasuredEditToolbar(response) => measured = Some(response),
                RailEvent::EditToolbarRow => edit_toolbar_row = true,
                RailEvent::EditToolbarClicked => edit_toolbar_clicked = true,
            }
        }
        // A replayed grid sends nothing: its button is shown again, and its response is read back.
        let edit_toolbar = ran.or_else(|| edit_toolbar.and_then(|id| crate::contract::response_of(ui, id))).or(measured);
        // While the toolbar is edited the cell is a plain button, whose response's click is its own; otherwise the
        // flyout slot reports its clicks.
        let edit_toolbar_clicked = edit_toolbar_clicked || (editing && edit_toolbar.as_ref().is_some_and(crate::contract::clicked));
        ToolRailOutput {
            select,
            double_clicked,
            settings,
            edit_toolbar,
            edit_toolbar_clicked,
            edit_toolbar_row,
            flyout,
            dropped: dropped.or(shown.output.dropped),
            torn_off,
            last_used: last,
            ..shown.output
        }
    }

    /// The size of the rail laid out `width` wide, with `footer` under its rows: as many columns as `width` holds,
    /// as tall as its rows and footer (at most the room along the axis it scrolls on).
    pub fn measure_rail(mut self, ui: &Ui, width: f32, footer: impl FnMut(&mut Ui, RailFooter) + 'a) -> Vec2 {
        self = self.with_changes(ui);
        let mut draw = self.prepare(ui, width, footer);
        self.measure_in(ui, Proposal::Width(width), |ui, _| {
            draw.body(ui, &mut Vec::new());
        })
    }
}

impl<T: Value + MemoProps + PlainData + 'static> Component for ToolRail<'_, T> {
    const ROLE: Role = Role::TOOLBAR;
    const PARTS: bool = false;
    const STOPS: bool = false;
    const OVERLAYS: bool = false;
    type Style = ToolRailStyle;
    type Output = ToolRailOutput<T>;

    fn style(_: &StyleCx<'_>, _: ToolRailStyleKey<T>) -> ToolRailStyle {
        ToolRailStyle::default()
    }

    fn sense(&self) -> Sense {
        Sense::empty()
    }

    /// A rail the caller did not label is named by the words of the family.
    fn access(&self, access: &mut Access, cx: &Cx<'_, Self>) {
        if cx.resolved.label.is_empty() {
            access.name(Name::Text(cx.words::<RailWords>().tools.as_str().to_owned()));
        }
    }

    /// The rail's density and active look reach its buttons, and the look of its rules the rule above its footer.
    fn content_env(&self, cx: &Cx<'_, Self>, values: &mut AppValues) {
        values.set(self.density);
        values.set(self.active_look);
        // Not the look of a panel around the rail.
        values.set(PanelRules::Theme);
        let surface = self.props.surface.unwrap_or(SurfaceKind::Chrome);
        let framed = surface == SurfaceKind::Frame;
        let on_scrim = framed && cx.env.get::<ControlPlace>() == ControlPlace::OverPicture;
        let rules = if on_scrim { PanelRules::Theme } else { self.rules };
        // A frame has no fill, so its rules stand on what is around the rail.
        let ground = if framed { cx.env.surface() } else { surface };
        values.set(BarRules::new(rules, ground));
    }

    /// While the toolbar is edited the rail takes the drops its buttons do not: a blank toolbar's, and those in the room
    /// around the buttons. It registers after them, and declines over them.
    fn finish(self, mut cx: Cx<'_, Self>) -> ToolRailOutput<T> {
        let dropped = self.editing.then(|| self.rail_drop(cx.rect, cx.flow.is_rtl())).and_then(|target| cx.drop_target::<ToolDrag, _>(&target));
        ToolRailOutput {
            response: cx.response.clone(),
            select: None,
            double_clicked: None,
            settings: None,
            edit_toolbar: None,
            edit_toolbar_clicked: false,
            edit_toolbar_row: false,
            flyout: None,
            dropped,
            torn_off: None,
            last_used: None,
        }
    }
}

impl<T: Value + MemoProps + PlainData + 'static> ToolRail<'_, T> {
    /// The rail `rect` as the target of the drops around the buttons the grid showed in this pass.
    fn rail_drop(&self, rect: Rect, rtl: bool) -> RailDrop {
        let vertical = self.columns == 1;
        let slots = self
            .shown
            .take()
            .into_iter()
            .map(|(index, rect)| {
                let slot = &self.slots[index];
                SlotDrop { rect, slot: slot.id, index, tools: slot.tools.len(), vertical, rtl }
            })
            .collect();
        RailDrop { rect, slots, count: self.slots.len(), beside: Cell::new(None) }
    }
}

impl<T: Value + MemoProps + PlainData + 'static> Container for ToolRail<'_, T> {
    /// The host's footer.
    fn footer(&mut self, ui: &mut Ui, _: &mut BodyCx<'_>) {
        let at = RailFooter { columns: self.columns, in_row: self.in_row };
        let Some(footer) = &mut self.footer else { return };
        if !self.footer_in_row {
            return footer(ui, at);
        }
        // A row nests its children in more scopes than a stack does. The footer runs in a scope named here, so its
        // controls keep their ids, and the focus, when it moves between the two.
        let scope = ui.scope_id().with("footer-cells");
        let mut cells = |ui: &mut Ui| with_env(ui, |overrides| overrides.scope_id = Some(scope), |ui| footer(ui, at));
        if at.in_row {
            Row::new().adjust(FLUSH).gap(Gap::Tight).show(ui, |ui, _| cells(ui));
        } else {
            Stack::new().adjust(FLUSH).fill_width().show(ui, |ui, _| cells(ui));
        }
    }
}
