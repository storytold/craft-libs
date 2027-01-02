//! `DockGroup`: a group of panels as a container: a header of the panels' tab strip, the drag band and the panel menu
//! button, over the body of the active panel. The band and the button are the group's own parts.

use super::commands::DockCommands;
use super::dock_column::points_right;
use super::drop::{self, DragUnit, start_group_drag};
use super::panels::{HeaderPlace, HeaderShare};
use super::targets::{DockSizes, DockSpot, DockTargets, ZoneRule};
use super::words::DockWords;
use super::{PanelDrag, PanelKey, PanelTitle, Titles};
use crate::buttons::IconButton;
use crate::contract::overlay::Anchor;
use crate::contract::{
    Access, Bind, BindMut, BodyCx, Common, Component, Container, ContainerProps, ContextMenuRequest, Cx, Focus as _, FooterRegion, Gap, HeaderEdge,
    HeaderParts, HeaderRegion, LeastHeight, ListDrag, MeasureCx, MemoProps, MemoView, Name, Outbox, Outcome, OverlayUi, Overlays as _, Pad, PaintUi,
    PartsCx, Pointer as _, PopupKind, Props as _, Role, RowAlign, Scroll, SetPosition, Show as _, ShowCollection as _, ShowContainer as _, Sizing,
    Styled as _, WordSetCx as _, WrapWidth,
};
use crate::display::{Elide, Shade, Text};
use crate::layout_components::{Row, Stack};
use crate::menu::{GroupItem, Menu, PanelMenu, PanelRow};
use crate::primitives::{IconSpec, PaintShape, RectSide, StrokeWidth, TextRun};
use crate::runtime::commands::{self, CommandSet as _, CommandState, Commands};
use crate::runtime::env::{EnvValue, Label};
use crate::runtime::focus::{self, FocusRequest, FocusTarget};
use crate::runtime::layout_memory;
use crate::runtime::memory::{Remember as _, sub};
use crate::runtime::pointer;
use crate::sections::FooterBar;
use crate::style::{
    ComponentStyle, Corners, FocusLook, GlyphRole, RuleKind, RuleLook, RuleWidth, Stateful, States, StyleColor, StyleCx, SurfaceKind, TypeRole,
};
use crate::tabs::{PanelTabLook, Tab, TabKind, TabStrip, TornOff};
use craft_behavior::dock::DockEdge;
use craft_behavior::{
    Axis, CursorIcon, CursorPriority, HitLevel, HitPriority, IconId, Metrics, PartKey, PointerButton, PressPhase, Proposal, Sense, keyed,
};
use craft_theme::{ControlSize, Tokens};
use egui::{Id, Pos2, Rect, Response, Ui, Vec2};
use std::borrow::Cow;
use std::fmt::Debug;
use std::hash::Hash;
use std::sync::Arc;

/// The style of a group grip: it covers the strip the dock shows it in.
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct GroupGripStyle {
    /// Padding, the least size and the gap between parts.
    #[style(metrics)]
    #[style(closed = "the dock shows the grip over the strip it keeps for it")]
    metrics: Metrics,
    /// The ring the grip shows while it has keyboard focus.
    #[style(focus)]
    pub focus: FocusLook,
    /// The marks a grip with [`ticks`](GroupGrip::ticks) shows.
    pub marks: GripMarks,
}

/// Whether the dock's grips show their marks. An app sets it once at its root (`RootEnv::values`); this is how an app
/// hides the grip marks. Every app that shows them shows the same marks.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, EnvValue, crate::contract::MemoProps)]
#[env(style)]
#[non_exhaustive]
pub enum DockGripMarks {
    /// Each grip shows a row of upright ticks in the theme's `line.grip`.
    #[default]
    Shown,
    /// No marks. The grip strips stay, with their drag, their focus ring and the height they have when the marks are
    /// zero high; a toolbar's grip and a floating panel's edge keep their hit areas.
    Hidden,
}

/// How many ticks a grip's row has, at every display scale.
const GRIP_TICK_COUNT: u16 = 11;
/// How tall a grip tick is, in points.
const GRIP_TICK_LENGTH: f32 = 5.0;
/// How wide a grip tick is, in points.
const GRIP_TICK_WIDTH: f32 = 1.0;
/// The space between two grip ticks, in points.
const GRIP_TICK_GAP: f32 = 1.0;

/// The row of marks a dock grip shows, centred on the grip, in the theme's `line.grip` (photocraft#16406: the
/// references' 0.83 of the panel was almost invisible on our darker panels): upright ticks, [`GRIP_TICK_COUNT`] of
/// them, the same in every app and theme. The marks keep their ink under the pointer. A toolbar's grip under its column
/// bar and the grip above each icon group of a collapsed column paint the same marks, unless the app separates icon
/// groups by a rule (`IconGroupSeparator::Rule`), where the groups have no grip strips, or hides them
/// ([`DockGripMarks::Hidden`]).
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct GripMarks {
    /// The ticks: `line.grip`.
    pub ink: StyleColor,
    /// Whether the ticks show, as the app sets [`DockGripMarks`] at its root.
    pub look: DockGripMarks,
}

impl GripMarks {
    /// The marks in the tokens and environment of `cx`.
    pub(super) fn style(cx: &StyleCx<'_>) -> Self {
        GripMarks { ink: cx.color(cx.tokens.color.line.grip), look: cx.env::<DockGripMarks>() }
    }

    /// Paints the marks down the middle of `strip` at the start of a flat rail, or across a top strip, with
    /// [`GRIP_ABOVE`] more room above the marks than below them.
    pub(super) fn paint_in(&self, ui: &PaintUi<'_>, strip: Rect, ticks_down: bool) {
        if self.look == DockGripMarks::Hidden {
            return;
        }
        let look = RuleLook { color: self.ink.egui(), width: RuleWidth::Points(GRIP_TICK_WIDTH) };
        let (axis, centre) = if ticks_down { (Axis::Y, strip.center()) } else { (Axis::X, strip.center() + Vec2::new(0.0, GRIP_ABOVE / 2.0)) };
        ui.draw().grip_ticks_along(&look, axis, centre, GRIP_TICK_COUNT, GRIP_TICK_GAP, GRIP_TICK_LENGTH);
    }
}

/// How tall a grip's row of marks is, in points; none when they are hidden.
fn marks_height(look: DockGripMarks) -> f32 {
    match look {
        DockGripMarks::Shown => GRIP_TICK_LENGTH,
        DockGripMarks::Hidden => 0.0,
    }
}

/// The room a grip strip keeps above its marks beyond `space.gap.tight`, in points, in every theme: the marks stand a
/// little below the strip's middle, clear of the column bar or icon group above (photocraft#16426).
pub(super) const GRIP_ABOVE: f32 = 2.0;

/// The height of a grip strip (above an icon group, under a tool rail's column bar): at least the least hit size, and
/// tall enough that the marks keep `space.gap.tight` below them and that plus [`GRIP_ABOVE`] above them, so
/// they never touch the strip's edge (photocraft#16426).
pub(crate) fn grip_strip(cx: &StyleCx<'_>) -> f32 {
    let (tokens, marks) = (cx.tokens, marks_height(cx.env::<DockGripMarks>()));
    tokens.size.hit.target.max(marks + 2.0 * tokens.space.gap.tight) + GRIP_ABOVE
}

/// What a group grip reports: its response, the second press of a double click and where the press of a group drag
/// it started this pass went down.
#[derive(Debug)]
#[non_exhaustive]
pub struct GroupGripOutput {
    /// The grip's response.
    pub response: Response,
    /// The second press of a double click went down on the grip this pass. Its first press went down on the grip too: a
    /// click on a control beside it is no first press.
    pub double_pressed: bool,
    /// Enter, Space or an assistive tool activated the grip this pass; an auto-repeat of a held key does not count.
    pub key_pressed: bool,
    /// A drag of the whole group started on the grip this pass.
    pub drag_started: bool,
    /// Where the press that started that drag went down, in the grip's layer space; `None` without a drag start.
    pub drag_origin: Option<Pos2>,
}

impl Outcome for GroupGripOutput {
    type Value = crate::contract::NoValue;

    fn response(&self) -> &Response {
        &self.response
    }
}

/// The handle a group is dragged by: an unmarked band over the empty room of the group's header. A drag starts through [`start_group_drag`] with the grip's unit; a double
/// click is reported for the group to minimize. The drag starts with no extent: a caller whose unit has one sets it on
/// the drag (`GroupDrag::source`, or `strip` for a collapsed column's icons) with `drag::amend` in the pass the grip
/// reports `drag_started`. A grip in a memoized view so holds no size in its props, which a measuring run sees as zero.
#[derive(crate::contract::Component, crate::contract::Props)]
#[component(probe(GroupGrip<usize>))]
pub struct GroupGrip<P: Clone + Send + Sync + 'static> {
    #[common]
    common: Common,
    unit: DragUnit<P>,
    active: PanelKey,
    /// The name the unit's drop region shows.
    #[prop]
    ghost: Option<Label>,
    /// A drag on the grip drags the unit.
    #[prop]
    movable: bool,
    /// The grip shows the dock's row of grip marks in its middle; else it is an unmarked band.
    #[prop]
    ticks: bool,
    /// The marks run down the strip at the start of a flat rail. By default they run across the top strip.
    #[prop]
    ticks_down: bool,
    double: bool,
    started: Option<Pos2>,
}

impl<P: Clone + Send + Sync + 'static> GroupGrip<P> {
    /// The grip of `unit`, whose shown panel is `active`.
    pub fn new(unit: DragUnit<P>, active: PanelKey) -> Self {
        GroupGrip { common: Common::new(), unit, active, ghost: None, movable: true, ticks: false, ticks_down: false, double: false, started: None }
    }
}

impl<P: Clone + Send + Sync + 'static> Component for GroupGrip<P> {
    const ROLE: Role = Role::BUTTON;
    const PARTS: bool = false;
    const SHOWS_LABEL: bool = false;
    const OVERLAYS: bool = false;
    type Style = GroupGripStyle;
    type Output = GroupGripOutput;

    fn style(cx: &StyleCx<'_>, _: GroupGripStyleKey<P>) -> GroupGripStyle {
        GroupGripStyle { metrics: Metrics::new(), focus: cx.focus_look(), marks: GripMarks::style(cx) }
    }

    fn measure(&mut self, cx: &MeasureCx<'_, Self>) -> Vec2 {
        Vec2::new(grip_width(cx.tokens), cx.tokens.size.panel_header)
    }

    fn sense(&self) -> Sense {
        if self.movable { Sense::CLICK | Sense::DRAG | Sense::FOCUS } else { Sense::CLICK | Sense::FOCUS }
    }

    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        self.double = pointer::double_pressed_on(&cx.core.ctx, cx.core.id, cx.press());
        let phase = cx.press().phase;
        if self.movable
            && let PressPhase::DragStart { start, .. } = phase
        {
            start_group_drag(cx, self.unit.clone(), self.active, None, self.ghost.clone());
            self.started = Some(start.origin);
        }
        // A marked grip is a handle: the grab cursor over it and grabbing while it is held or dragged, as the grips of
        // a collapsed column declare (photocraft#16467). A drop target's cursor during the drag still wins.
        if self.ticks && self.movable {
            if phase.button_down() {
                cx.cursor(CursorIcon::Grabbing, CursorPriority::Part);
            } else if cx.hit() {
                cx.cursor(CursorIcon::Grab, CursorPriority::Part);
            }
        }
    }

    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        if self.ticks {
            cx.style.marks.paint_in(ui, cx.rect, self.ticks_down);
        }
    }

    fn finish(self, cx: Cx<'_, Self>) -> GroupGripOutput {
        GroupGripOutput {
            response: cx.response.clone(),
            double_pressed: self.double,
            key_pressed: cx.activation().is_some_and(|activation| activation.by_key && !activation.repeat),
            drag_started: self.started.is_some(),
            drag_origin: self.started,
        }
    }
}

/// The band at the header's end the group is dragged by.
const GRIP: PartKey = PartKey::new("grip");

/// The header's line under a tab strip and the host's items after it ([`HeaderPlace::End`]): it drags the group as the
/// band does, where the items leave their room empty. The tabs and the items keep their presses.
const ITEMS_ROOM: PartKey = PartKey::new("items_room");

/// The width of the band a group is dragged by: an icon's room with the panel padding on each side. The strip keeps it
/// free at its end, so long tab names shrink before the band narrows, as in the old dock headers; beside
/// [`PanelTabLook::Underline`] tabs the band narrows first (`DockGroup::tabs_keep`).
fn grip_width(tokens: &Tokens) -> f32 {
    tokens.size.icon.lg + 2.0 * tokens.space.pad.regular
}

/// The least the drag band narrows to in a header too narrow for it and the shown tab: an icon's room.
fn grip_least(tokens: &Tokens) -> f32 {
    tokens.size.icon.lg
}

/// How many of the shown tab's first letters the header keeps room for before the drag band narrows, as many as a
/// shrunk panel tab shows.
const SHOWN_TAB_LETTERS: usize = 3;
/// Where the header hands forward the width the host's items took before the tab strip, with the gap after them
/// (`layout_memory::emit_width`), keyed under the group's body id.
fn host_items_key(body: Id) -> Id {
    sub(body, "host_items")
}

/// The panel menu button at the header's configured edge.
pub(super) const MENU: PartKey = PartKey::new("panel_menu");
/// The Float button of a group in a flyout, before the panel menu button: [`float_button`](DockGroup::float_button).
const FLOAT: PartKey = PartKey::new("float");
/// The double arrow of a group in a flyout, before the panel menu button:
/// [`collapse_button`](DockGroup::collapse_button).
const COLLAPSE: PartKey = PartKey::new("collapse");
/// The close button at the trailing edge of a centered header.
const CLOSE: PartKey = PartKey::new("close");
/// Where the group menu hangs while a context request on a tab holds it open: the request's point.
const MENU_AT: &str = "menu_at";
/// The corner mark of a group whose tab strip is hidden.
const REVEAL: PartKey = PartKey::new("show_tabs");
/// The side of the corner mark's square, in points; the pointer's hit area grows to the target size around it.
const REVEAL_SIDE: f32 = 10.0;

#[derive(Clone, Copy, Default)]
struct MenuAt(Option<Pos2>);

/// The tab behind the shown one whose menu is open ([`DockGroup::behind_menu`]), else none.
const MENU_BEHIND: &str = "menu_behind";

#[derive(Clone, Copy, Default)]
struct MenuBehind(Option<PanelKey>);

/// Whether the open menu (a group's, or a column bar's) shows the rows the user hid: its Show All Menu Items ran. The
/// menu's next opening hides them again.
pub(super) const SHOW_HIDDEN: &str = "menu_show_hidden";

#[derive(Clone, Copy, Default)]
pub(super) struct ShowHidden(pub(super) bool);

/// The point of a request to open the group menu, a shown slot of the group read once by its next `update`: a context
/// request on a tab in the last pass, with the tab when it is one behind the shown one whose own menu opens, or a
/// host's request ([`ask_menu`]).
#[derive(Clone, Copy, Default)]
struct MenuAsked(Option<Pos2>, Option<PanelKey>);

/// Whether the open press on [`ITEMS_ROOM`] went down where the host's items leave the room empty; false once it ends.
#[derive(Clone, Copy, Default)]
struct RoomPress(bool);

/// The last primary press that landed on a tab, of any group in the app. The pointer counts a second click after a press
/// of another button or beside the tab too, so a tab's double click is one only when the press right before it was on the
/// same tab: `number` tells ([`TakenPress::number`](crate::runtime::pointer::TakenPress::number)). It belongs to no
/// group, as a flyout shows the tab a click picked under another id. It does name the arrangement the tab was in, so a
/// workspace that replaces another starts with no click of the old one.
#[derive(Clone, Copy, Default)]
struct TabPress(Option<PressedTab>);

#[derive(Clone, Copy)]
struct PressedTab {
    tab: PanelKey,
    /// The dock area and workspace generation the group showed; `None` outside a dock area.
    shows: Option<drop::Arrangement>,
    /// Whether the layout had the group minimized at the press. The host restores a minimized group to show a tab from behind, so
    /// the double press aims for the other state from the one the first press found, not from the one it left.
    minimized: bool,
    number: u64,
    /// Its release picked the tab. A press that ended another way (cancelled by Escape, dragged) is no first click.
    picked: bool,
    /// It minimized or restored the group. The pick of its own release is dropped: the first click picked the tab, and
    /// in a flyout that does not show the tab yet a second pick would restore the group.
    toggled: bool,
}

/// Whether the mark that shows a hidden tab strip had key focus in the group's last pass: the tab row takes it when the
/// strip shows again and the mark is gone.
#[derive(Clone, Copy, Default)]
struct RevealHeld(bool);

/// The stop above a group's body that has key focus.
#[derive(Clone, Copy, PartialEq)]
enum HeaderFocus {
    /// The mark that shows a hidden tab strip.
    Mark,
    /// The tab strip, the shown panel's title or Close button, or a part of the header.
    Header,
}

/// The id of the tab strip in the group body `body`.
fn strip_id(body: Id) -> Id {
    body.with("tab strip")
}

/// The id of the shown panel's title in the header of the group body `body`, the group's stop in a titled header.
fn title_id(body: Id) -> Id {
    body.with("shown title")
}

/// The id of the shown panel's Close button after the titles in the header of the group body `body`.
fn title_close_id(body: Id) -> Id {
    body.with("title close")
}

/// Asks the group `group` (its component id, from the dock's group registry) to open its panel menu at `at`: the group
/// reads it in this pass if it has not run yet, else in the next (`open_panel_menu`).
pub(super) fn ask_menu(ctx: &egui::Context, group: Id, at: Pos2) {
    crate::runtime::memory::hand_to(ctx, group, MenuAsked(Some(at), None));
}

/// The tab behind the shown one whose menu the group `group` (its component id) holds open, read from outside the
/// group's pipeline ([`DockTargets::menu_behind`]).
pub(super) fn menu_behind(ctx: &egui::Context, group: Id) -> Option<PanelKey> {
    crate::runtime::memory::with_shown(ctx, group, sub(group, MENU_BEHIND), |behind: &mut MenuBehind| behind.0)
}

type HeaderHookFn<'a> = Box<dyn FnMut(&mut Ui, &mut BodyCx<'_>) + 'a>;
type MenuRowsFn<'a> = Box<dyn FnMut() -> Vec<PanelRow> + 'a>;
/// The host's script name for a source's access node.
type SourceKeyFn<'a, P> = &'a dyn Fn(&super::sources::SourceKind<P>) -> Option<Arc<str>>;

/// The rows of a group's menu, built while the menu is open: the panel menu button and a context request on a tab open
/// it.
pub struct MenuRows<'a>(MenuRowsFn<'a>);

type BehindRowsFn<'a> = Box<dyn FnMut(PanelKey) -> Vec<PanelRow> + 'a>;

/// The rows of the menu of a tab behind the shown one, built for its panel: [`DockGroup::behind_menu`].
pub struct BehindRows<'a>(BehindRowsFn<'a>);

impl<'a> BehindRows<'a> {
    /// Rows that `rows` builds for the tab's panel each pass the menu shows.
    pub fn new(rows: impl FnMut(PanelKey) -> Vec<PanelRow> + 'a) -> Self {
        BehindRows(Box::new(rows))
    }
}

impl<'a> MenuRows<'a> {
    /// Rows that `rows` builds each pass the menu shows.
    pub fn new(rows: impl FnMut() -> Vec<PanelRow> + 'a) -> Self {
        MenuRows(Box::new(rows))
    }

    fn rows(&mut self) -> Vec<PanelRow> {
        (self.0)()
    }
}

/// A closure that adds the host's items to a group's header, before the tab strip or after it
/// ([`DockGroup::header_place`]).
pub struct HeaderHook<'a>(HeaderHookFn<'a>);

impl<'a> HeaderHook<'a> {
    /// A hook that runs `add` in the header's row, with the group's `BodyCx`.
    pub fn new(add: impl FnMut(&mut Ui, &mut BodyCx<'_>) + 'a) -> Self {
        HeaderHook(Box::new(add))
    }

    /// The items are the panel's tools: a pointer press on one leaves the focus in the panel, where their commands and
    /// the keys after them go (`PressKeepsFocus`).
    fn run(&mut self, ui: &mut Ui, cx: &mut BodyCx<'_>) {
        let keeps = |values: &mut crate::runtime::env::AppValues| {
            values.set(crate::contract::PressKeepsFocus::new(true));
        };
        crate::runtime::env::with_values(ui, keeps, |ui| (self.0)(ui, cx));
    }
}

/// What a dock group reports.
#[derive(Debug)]
#[non_exhaustive]
pub struct DockGroupOutput {
    /// The group's response.
    pub response: Response,
    /// The panel whose tab was picked this pass (a click, the overflow menu, or a context request that opens the tab
    /// menu on it, but not one that opens [`behind_menu`](DockGroup::behind_menu)); the app makes it the group's active panel.
    pub picked: Option<PanelKey>,
    /// The panels whose close button or middle click closed their tab this pass.
    pub closed: Vec<PanelKey>,
    /// The panel and document whose tab was picked this pass ([`PanelDocument`](super::PanelDocument)).
    pub picked_document: Option<(PanelKey, u64)>,
    /// The panels and documents whose close button or middle click closed their tab this pass.
    pub closed_documents: Vec<(PanelKey, u64)>,
    /// The panels and documents whose tab was dragged to a new place this pass, with that place among the panel's
    /// documents.
    pub moved_documents: Vec<(PanelKey, u64, usize)>,
    /// A context request on a tab (right click, the Menu key, Shift+F10): the group menu opened at the pointer.
    pub menu: Option<ContextMenuRequest<PanelKey>>,
    /// The dock's item row of the group's open menu that ran this pass, such as a Move Panel To target. The menu's command rows fire their
    /// commands, which come back in `commands`.
    pub item: Option<GroupItem>,
    /// The panel `item` runs on when its menu was that of a tab behind the shown one
    /// ([`behind_menu`](DockGroup::behind_menu)); `None` for the shown panel.
    pub item_panel: Option<PanelKey>,
    /// The panel commands that reached the group's scope this pass, from a menu row, a key or the palette.
    pub commands: Vec<DockCommands>,
    /// The collapse arrow, or a double click on the band, the strip's empty room or, with
    /// [`tab_double_click_minimizes`](DockGroup::tab_double_click_minimizes), a panel's tab, asked to minimize or
    /// expand the group. Both presses of a double click on the band or the empty room go down on the header's empty
    /// room: a click on a tab or a button is not the first of them. A tab's double click whose first click already
    /// restored the group (by showing a tab from behind, which follows the group's `minimized` prop, or its
    /// `layout_minimized` prop where the host gives one) asks nothing more.
    pub toggle_minimized: bool,
    /// The shown panel's title in a titled header received a double click, both presses on that title.
    pub title_double_pressed: bool,
    /// The Float button ([`float_button`](DockGroup::float_button)) was pressed this pass: the host floats the shown
    /// panel where the group is.
    pub float: bool,
    /// The double arrow ([`collapse_button`](DockGroup::collapse_button)) was pressed this pass: the host closes the
    /// flyout the group shows in.
    pub collapse: bool,
    /// A panel tab was dragged out of the dock's windows.
    pub torn_off: Option<TornOff<PanelKey>>,
    /// A drag started on the group this pass: of the whole group on its band or its strip's empty room, or of a tab.
    /// The host may add the size
    /// the dragged unit floats at with `drag::amend` in this pass.
    pub drag_started: bool,
    /// The tabs the strip shows this pass, each with its rect and the id of its accessibility node; none for a
    /// [`titled`](DockGroup::titled) group.
    pub tabs: Vec<(PanelKey, Rect, Id)>,
    /// The band the group is dragged by this pass, with the id of its accessibility node.
    pub grip: Option<(Rect, Id)>,
    /// The corner mark of a group whose tab strip is hidden ([`tabs_hidden`](DockGroup::tabs_hidden)) was clicked:
    /// the host shows the strip again.
    pub show_tabs: bool,
    /// The strip's overflow button, when some tabs do not fit, with the id of its accessibility node.
    pub overflow: Option<(Rect, Id)>,
}

impl Outcome for DockGroupOutput {
    type Value = crate::contract::NoValue;

    fn response(&self) -> &Response {
        &self.response
    }
}

/// The style of a dock group: the header height and the sizes of the spots it registers.
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct DockGroupStyle {
    /// Padding, the least size and the gap between parts.
    #[style(metrics)]
    #[style(closed = "the dock gives it its rect, and its parts are laid out in the whole of it")]
    metrics: Metrics,
    /// The ring around the drag band or the panel menu button while it has keyboard focus.
    #[style(focus)]
    pub focus: FocusLook,
    /// The rule across the top of the body of the dock's current group: `line.focus`.
    pub current: StyleColor,
    /// A rule across an open group under its tabs or title and the host's items beside them, however many lines they take,
    /// and above a caption or strip; `None` by default. A group with no header has none. The current group shows its
    /// `current` rule there in its place.
    pub rule: Option<RuleLook>,
    /// The height of the header with the tabs: `DockSizes::strip`.
    #[style(
        closed = "the dock keeps this height for every header, whatever an `Adjust` gives a tab or a button in it; a `TokenAdjust` changes them all"
    )]
    header: f32,
    /// The docking sizes, which the drop zones at the sides of the group's body take.
    #[style(closed = "the dock lays its columns and windows out from the same tokens; a `TokenAdjust` changes both")]
    sizes: DockSizes,
    /// The corner mark of a group whose tab strip is hidden: `accent.indicator`, and `accent.indicator_hover` under the
    /// pointer.
    pub reveal: Stateful<StyleColor>,
}

#[derive(Default)]
struct Reported {
    picked: Option<PanelKey>,
    closed: Vec<PanelKey>,
    picked_document: Option<(PanelKey, u64)>,
    closed_documents: Vec<(PanelKey, u64)>,
    moved_documents: Vec<(PanelKey, u64, usize)>,
    menu: Option<ContextMenuRequest<PanelKey>>,
    /// `menu` asks for the menu of a tab behind the shown one, which stays there.
    menu_behind: bool,
    /// Where a right click on the header's empty room asked for the shown panel's tab menu.
    empty_menu: Option<Pos2>,
    item: Option<GroupItem>,
    item_panel: Option<PanelKey>,
    commands: Vec<DockCommands>,
    toggle_minimized: bool,
    title_double_pressed: bool,
    float: bool,
    collapse: bool,
    show_tabs: bool,
    torn_off: Option<TornOff<PanelKey>>,
    drag_started: bool,
    /// A drag started on the strip's empty room, which `finish` starts as a drag of the group.
    empty_drag: bool,
    /// A primary press went down on the room of the host's items ([`ITEMS_ROOM`]) and no item took it.
    room_pressed: bool,
    tabs: Vec<(PanelKey, Rect, Id)>,
    overflow: Option<(Rect, Id)>,
}

/// A group of panels: a header of tab strip and panel menu button, dragged by its empty part, over the active panel's
/// body. Show it with `show_at(group_rect)` in the body of a `SplitArea`, with an `IdSource::Id` made from the
/// group's anchor so its state survives a re-dock. Under a `dock` id it registers the spots a drop lands on: the
/// strip, and (while expanded) the middle of the body and the sides its [`zones`](DockGroup::zones) rule gives it. The
/// group is an instance of the `dockGroup` command scope: it publishes the panel command states it is given and reports the commands that reach it.
/// It is a pane of the app: F6 visits each group and lands on its shown tab, never in a hidden one.
#[derive(crate::contract::Component, crate::contract::Props)]
#[component(container, overlay, probe(DockGroup<'static, usize>))]
pub struct DockGroup<'a, P: Clone + Hash + Send + Sync + 'static> {
    #[common]
    common: Common,
    #[container]
    props: ContainerProps,
    anchor: P,
    panels: Titles,
    active: PanelKey,
    /// Only the header shows; the body and its drop spots are left out.
    minimized: bool,
    /// The open state the body step reads: closed while minimized, so no body runs.
    open: Bind<'a, bool>,
    /// The grip drags the group.
    #[prop]
    movable: bool,
    /// Tabs of panels that are closable show a close button and close on a middle click.
    #[prop(flag)]
    closable: bool,
    /// The wheel over the tabs shows the next or previous panel, one per wheel notch.
    #[prop(flag)]
    wheel_selects_tabs: bool,
    /// A double click on a panel's tab minimizes or restores the group, as one on the strip's empty room does, unless
    /// the panel turns it off ([`PanelTitle::tab_double_click_minimizes`]). A document's tab and Enter never do.
    #[prop(flag)]
    tab_double_click_minimizes: bool,
    /// Whether the group is minimized in the layout. A flyout and a maximized frame show a minimized group open, and a
    /// double click on a tab there tells by this state whether its first click restored the group. Without it the
    /// layout has the group as it shows ([`minimized`](DockGroup::minimized)).
    #[prop]
    layout_minimized: Option<bool>,
    /// The tab strip is hidden: no header, the body takes the whole group, and a mark in its top start corner shows
    /// the strip again: [`tabs_hidden`](DockGroup::tabs_hidden).
    tabs_hidden: bool,
    /// The header region while the tab strip shows, `None` for a [`headless`](DockGroup::headless) group: the props'
    /// header comes from it ([`resolve_header`](DockGroup::resolve_header)).
    header_region: Option<HeaderRegion>,
    /// The look of the tabs: [`tab_look`](DockGroup::tab_look).
    tab_look: PanelTabLook,
    /// The header shows the shown panel's title (with its count) and a close button in place of the tab strip, as a
    /// single titled panel does: the panels are shown from a rail, not by tabs.
    titled: bool,
    /// Center the titled heading and place Close at the reading end of the header.
    centered_title: bool,
    /// The tab row takes key focus in this pass: [`take_focus`](DockGroup::take_focus).
    take_focus: bool,
    /// The dock whose drop registry the group's spots go to.
    #[prop]
    dock: Option<Id>,
    /// Which side zones the body has, by where the group is: a docked column's by default.
    #[prop]
    zones: ZoneRule,
    /// The group is the dock's current one (`DockConfig::current_outline`): its body shows the current outline.
    #[prop(flag)]
    current: bool,
    /// The shown panel's body is the app's own egui code (`PanelSpec::host_body`): a press on the body is the app's,
    /// and its widgets take egui focus themselves, so the press does not focus the group's tabs.
    #[prop(flag)]
    host_body: bool,
    /// The rows of the group menu, read while it is open: the panel menu button and a context request on a tab open
    /// it.
    #[prop(func = "FnMut() -> Vec<PanelRow>")]
    menu: Option<MenuRows<'a>>,
    /// The rows a context request on a tab opens instead of the group menu, when it has any: the tab menu, named by
    /// `DockConfig::tab_context_menu` at the dock. A right click on the header's empty room, right of the last tab, opens
    /// them too. The panel menu button still opens the group menu.
    #[prop]
    tab_menu: Vec<PanelRow>,
    /// A right click on the tab of a panel behind the shown one opens the rows `rows` gives for that panel and leaves
    /// the shown panel in front, with or without a tab menu for the shown one. Its command rows still reach the shown
    /// panel's scope, so the rows that act on the panel are item rows, which come back with
    /// [`DockGroupOutput::item_panel`]. Without this, for a request without a pointer (the keyboard, assistive
    /// technology) and on a document's tab, a group with a tab menu shows the panel first and opens that menu.
    #[prop(func = "FnMut(PanelKey) -> Vec<PanelRow>")]
    behind_menu: Option<BehindRows<'a>>,
    /// Whether the panel menu button shows beside the tabs; a context request on a tab opens the menu either way.
    #[prop]
    panel_menu_shown: bool,
    /// Places the menu at the reading start of a centered header.
    #[prop]
    menu_at_start: bool,
    /// The panel menu button's icon: `more` unless the dock gives another (`DockConfig::panel_menu_icon`).
    #[prop]
    panel_menu_icon: IconId,
    /// The header shows a Float button before the panel menu button, which reports [`DockGroupOutput::float`]: the
    /// group shows in an iconic column's flyout, and the button floats its shown panel where the flyout is.
    #[prop(flag)]
    float_button: bool,
    /// The header shows a double arrow before the panel menu button, which reports [`DockGroupOutput::collapse`]: the
    /// group shows in the flyout of an iconic column at this edge, and the arrow points to the column.
    #[prop(optional)]
    collapse_button: Option<DockEdge>,
    /// The size of the panel menu button's glyph (`DockConfig::panel_menu_glyphs`).
    #[prop]
    panel_menu_glyphs: GlyphRole,
    /// The state of each panel command for the shown panel, published in the group's scope every pass.
    #[prop]
    command_states: Vec<(DockCommands, CommandState)>,
    /// The host's items in the header: before the tab strip, or after it with [`header_place`](DockGroup::header_place).
    #[prop(func = "FnMut(&mut egui::Ui, &mut BodyCx<'_>)")]
    extra: Option<HeaderHook<'a>>,
    /// Where the host's items sit in the header line: before the tabs, or after them and before the menu button,
    /// at their own widths when there is room and within the chosen share when the tabs need more.
    #[prop(name = "header_place")]
    place: HeaderPlace,
    /// The shown panel's footer, pinned under the body: [`footer`](DockGroup::footer).
    footer: Option<HeaderHookFn<'a>>,
    /// The shown panel's strip, pinned above the scrolling body: [`strip`](DockGroup::strip).
    strip: Option<HeaderHookFn<'a>>,
    /// The script name the host gives each source's access node; none from the host, no key.
    #[prop]
    source_key: Option<SourceKeyFn<'a, P>>,
    /// The panels the tabs show in tab order, which name the tab sources `source_key` keys. The titles hold only
    /// panel keys, so a group asked to key its tabs needs the panels themselves.
    #[prop]
    members: &'a [P],
    /// The script name the host gives the panel-menu button; `None` leaves the button unkeyed.
    #[prop(optional)]
    menu_key: Option<Arc<str>>,
    /// The key the panel menu's rows are keyed under (`<key>.<row part>`); `None` keys them under `menu_key`.
    #[prop(optional)]
    menu_rows_key: Option<Arc<str>>,
    /// The size of the group this pass, where its drag starts.
    size: Vec2,
    /// The group's rect this pass, which the header registers with the group's layer for `DockTargets::panel_at`.
    rect: Rect,
    /// The measured height of a centered header, including a title on its own line.
    centered_header_height: Option<f32>,
    /// The lower edge of the tabs or the title and the host's items beside them, as the header last laid them out; `None`
    /// without a header.
    tabs_bottom: Option<f32>,
    /// The group's component id this pass, which the header registers so a host's request reaches the group.
    id: Id,
    reported: Reported,
}

impl<P: Clone + Hash + Send + Sync + 'static> DockGroup<'_, P> {
    /// Shows only the header and leaves out the body and its drop spots.
    #[must_use]
    pub fn minimized(mut self) -> Self {
        self.minimized = true;
        self.tabs_hidden = false;
        self.resolve_header()
    }

    /// Uses a bare header for a hidden tab strip with a panel strip.
    fn resolve_header(mut self) -> Self {
        let bare = self.strip.is_some().then(HeaderRegion::new);
        self.props.header = self.header_region.and_then(|region| if self.tabs_hidden { bare } else { Some(region) });
        self
    }
}

impl<'a, P: Clone + Hash + Send + Sync + PartialEq + Debug + 'static> DockGroup<'a, P> {
    /// The group named by `anchor` (one of its panels) with its `panels`, `active` showing. The group is named by the
    /// active panel's title.
    pub fn new(anchor: P, panels: Titles, active: PanelKey) -> Self {
        let header_region = HeaderRegion::new().fill(strip_surface(PanelTabLook::Plain));
        let props =
            ContainerProps::new().sizing(Sizing::Fill).header(header_region).focus(focus::FocusPolicy::PANE).command_scope(DockCommands::SCOPE);
        let title = panels.as_slice().iter().find(|panel| panel.key == active).map(|panel| panel.title.clone()).unwrap_or_default();
        DockGroup {
            common: Common::new(),
            props,
            anchor,
            panels,
            active,
            minimized: false,
            open: Bind::given(true),
            movable: true,
            closable: false,
            wheel_selects_tabs: false,
            tab_double_click_minimizes: false,
            layout_minimized: None,
            tabs_hidden: false,
            header_region: Some(header_region),
            tab_look: PanelTabLook::Plain,
            titled: false,
            centered_title: false,
            take_focus: false,
            dock: None,
            zones: ZoneRule::Column,
            current: false,
            host_body: false,
            menu: None,
            tab_menu: Vec::new(),
            behind_menu: None,
            panel_menu_shown: true,
            menu_at_start: false,
            panel_menu_icon: IconId::new("more"),
            float_button: false,
            collapse_button: None,
            panel_menu_glyphs: GlyphRole::Control,
            command_states: Vec::new(),
            extra: None,
            place: HeaderPlace::Start,
            footer: None,
            strip: None,
            source_key: None,
            members: &[],
            menu_key: None,
            menu_rows_key: None,
            size: Vec2::ZERO,
            rect: Rect::NOTHING,
            centered_header_height: None,
            tabs_bottom: None,
            id: Id::NULL,
            reported: Reported::default(),
        }
        .label(title)
    }

    /// The host's key for each tab whose panel is a member, by the tab's panel key.
    fn tab_keys(&self) -> Vec<(PanelKey, Arc<str>)> {
        let Some(source_key) = self.source_key else { return Vec::new() };
        self.members.iter().filter_map(|panel| Some((PanelKey::of(panel), source_key(&super::sources::SourceKind::Tab(panel.clone()))?))).collect()
    }

    /// Shows the active panel title with the standard panel inset, aligned with the body beneath it.
    #[must_use]
    pub fn titled(mut self) -> Self {
        self.titled = true;
        if let Some(header) = self.header_region.as_mut() {
            header.inset = crate::contract::Pad::Regular;
        }
        self.resolve_header()
    }

    /// Shows no header row: the lone group of a floating window whose title row names its one panel
    /// (`FloatingGroup::titled`), so the window has one band. The window's title row moves it and opens its menu.
    #[must_use]
    pub fn headless(mut self) -> Self {
        self.header_region = None;
        self.tabs_hidden = false;
        self.resolve_header()
    }

    /// Centers the panel title over the whole group and puts Close at the trailing edge. When the host's items or the
    /// panel menu leave the row too little room to center the whole heading, it uses the row that remains, and when
    /// even that is too narrow it takes a line of its own under the controls.
    #[must_use]
    pub fn centered_title(mut self) -> Self {
        self.centered_title = true;
        self.titled()
    }

    /// The shown panel's footer: the closure fills a footer bar pinned under the body, across the group, that stays in
    /// view while the body scrolls. A minimized group shows none.
    #[must_use]
    pub fn footer(mut self, content: impl FnMut(&mut Ui, &mut BodyCx<'_>) + 'a) -> Self {
        self.props = self.props.footer(FooterRegion::new());
        self.footer = Some(Box::new(content));
        self
    }

    /// The shown panel's strip: the closure fills a band across the group under its tabs, on the panel's surface and
    /// outside the scroll view, so it stays put while the body scrolls. The group's body then scrolls vertically, and
    /// the closure's context is the group's, whose scroll a `JumpTabs` strip reads. A minimized group shows none.
    #[must_use]
    pub fn strip(mut self, content: impl FnMut(&mut Ui, &mut BodyCx<'_>) + 'a) -> Self {
        self.props = self.props.scroll(Scroll::vertical());
        self.strip = Some(Box::new(content));
        self.resolve_header()
    }

    /// The group takes key focus in this pass, as a press on its body gives it: its tab row's stop takes it while the
    /// row runs, so the keys of the next pass route through the group; a titled header, which has no tab row, focuses
    /// the shown panel's title. A request of the pass.
    #[must_use]
    pub fn take_focus(self) -> Self {
        DockGroup { take_focus: true, ..self }
    }

    /// The look of the tabs ([`DockConfig::tab_look`](super::DockConfig::tab_look)). [`PanelTabLook::Block`] tabs
    /// lie on a strip of `surface.canvas`, [`PanelTabLook::Underline`] tabs on the panel surface, the others
    /// ([`PanelTabLook::Plain`], [`PanelTabLook::Pill`] and [`PanelTabLook::PillCaption`]) on the window's background.
    #[must_use]
    pub fn tab_look(mut self, look: PanelTabLook) -> Self {
        self.header_region = self.header_region.map(|header| header.fill(strip_surface(look)));
        self.tab_look = look;
        self.resolve_header()
    }

    /// Whether the tab strip is hidden: the group has no header, the shown panel's body takes the whole group, under the
    /// panel's [`strip`](DockGroup::strip) if it has one, and a small mark in its top start corner reports [`show_tabs`](DockGroupOutput::show_tabs) when clicked. The tab strip takes no tab drops
    /// while hidden; the body's zones still do. Minimized and headless groups ignore this setting.
    #[must_use]
    pub fn tabs_hidden(mut self, hidden: bool) -> Self {
        self.tabs_hidden = hidden && !self.minimized && self.header_region.is_some();
        self.resolve_header()
    }

    /// Publishes the panel commands' states and takes the commands the group's menu or keys ran.
    fn run_commands(&mut self, cx: &mut impl Commands) {
        for (command, state) in &self.command_states {
            cx.publish(*command, state.clone());
        }
        while let Some((command, _)) = cx.take_command::<DockCommands>() {
            self.reported.commands.push(command);
        }
    }

    /// The shown panel's strip: on the panel's surface, inset as the body is, under the tabs' band when it shows.
    fn show_strip(&mut self, ui: &mut Ui, cx: &mut BodyCx<'_>) {
        if !self.minimized
            && let Some(strip) = self.strip.as_mut()
        {
            let pad = if self.host_body { Pad::None } else { Pad::Regular };
            let _ = Stack::new().fill_width().surface(SurfaceKind::Panel).pad(pad).show(ui, |ui, _| strip(ui, &mut *cx));
        }
    }

    /// Registers the group on `layer`: `panel_at` answers from it, so a floating group wins over a docked one under it, and
    /// its id and panel keys let `open_panel_menu` reach it. The header registers it, and `update` where the hidden
    /// strip leaves the group no header.
    fn register(&self, ctx: &egui::Context, layer: crate::contract::overlay::LayerKey) {
        if let Some(dock) = self.dock
            && let Some(active) = self
                .members
                .iter()
                .find(|panel| PanelKey::of(*panel) == self.active)
                .or_else(|| (PanelKey::of(&self.anchor) == self.active).then_some(&self.anchor))
        {
            let keys = self.panels.as_slice().iter().map(|panel| panel.key).collect();
            DockTargets::<P>::register_group(ctx, dock, self.id, layer, self.rect, active.clone(), keys);
        }
    }

    /// Which of the group's own stops above its body has key focus now, also one that this pass no longer shows.
    fn header_focus(&self, ctx: &egui::Context) -> Option<HeaderFocus> {
        let stop = focus::focused_rec(ctx)?.stop;
        if stop.id == self.id {
            return stop.part.map(|part| if REVEAL == part.key { HeaderFocus::Mark } else { HeaderFocus::Header });
        }
        let body = sub(self.id, "body");
        let shown = [strip_id(body), title_id(body), title_close_id(body)];
        (shown.contains(&stop.id) || shown.contains(&stop.root)).then_some(HeaderFocus::Header)
    }

    /// Whether the panel menu button shows: it is asked for and the group has a menu.
    fn shows_menu_button(&self) -> bool {
        self.panel_menu_shown && self.menu.is_some()
    }

    /// The panel menu button's face.
    fn menu_face(&self, name: Label) -> IconButton<'static> {
        IconButton::new(self.panel_menu_icon.clone()).size(ControlSize::Sm).glyphs(self.panel_menu_glyphs).popup(PopupKind::Menu).label(name)
    }

    /// Whether a right click on the tab of a panel behind the shown one opens that panel's own menu and leaves the shown
    /// panel in front ([`behind_menu`](Self::behind_menu)).
    fn opens_behind(&self) -> bool {
        self.behind_menu.is_some()
    }

    fn centered_close(&self) -> Option<&PanelTitle> {
        let panels = self.panels.as_slice();
        panels.iter().find(|panel| panel.key == self.active && panel.closable).filter(|_| self.centered_title && self.closable)
    }

    fn close_face(panel: &PanelTitle, words: &DockWords) -> IconButton<'static> {
        let name = Label::from(words.close_panel.fill(&[("name", panel.title.as_str())]));
        IconButton::new(IconId::new("close")).size(ControlSize::Sm).label(name)
    }

    fn close_room(&self, cx: &MeasureCx<'_, Self>) -> f32 {
        self.centered_close().map_or(0.0, |panel| cx.tokens.space.gap.item + cx.face(Self::close_face(panel, &cx.words::<DockWords>())).x)
    }

    fn menu_edge(&self) -> HeaderEdge {
        if self.centered_title && self.menu_at_start { HeaderEdge::Start } else { HeaderEdge::End }
    }

    /// The drag band for an underlined tab strip takes the gap before the menu button.
    /// When the band narrows to that gap alone, a cut title reaches up to the button.
    fn band_takes_gap(&self) -> bool {
        !self.centered_title && self.tab_look == PanelTabLook::Underline && self.shows_menu_button()
    }

    /// The drag band's width, and the least it narrows to.
    fn band_widths(&self, tokens: &Tokens) -> (f32, f32) {
        let gap = tokens.space.gap.item;
        let width = grip_width(tokens);
        if self.band_takes_gap() {
            (width + gap, gap)
        } else if self.centered_title && self.shows_menu_button() {
            // The centered header has separate menu and Close controls beside the title.
            (width.min(tokens.size.control.sm.max(tokens.size.hit.target)), grip_least(tokens))
        } else {
            (width, grip_least(tokens))
        }
    }

    /// The gap before the trailing menu. The start slot and the underlined tab band provide their own gap.
    fn menu_gap(&self, tokens: &Tokens) -> f32 {
        if self.menu_edge() == HeaderEdge::Start || self.band_takes_gap() { 0.0 } else { tokens.space.gap.item }
    }

    /// The menu button's width and any gap it reserves.
    fn menu_room(&self, cx: &MeasureCx<'_, Self>) -> f32 {
        if self.shows_menu_button() { self.menu_gap(cx.tokens) + cx.face(self.menu_face(cx.words::<DockWords>().panel_menu.clone())).x } else { 0.0 }
    }

    /// The Float button's face.
    fn float_face(name: Label) -> IconButton<'static> {
        IconButton::new(IconId::new("float")).size(ControlSize::Sm).label(name)
    }

    /// The room the Float button takes past the drag band, with the gap before it; none when it does not show.
    fn float_room(&self, cx: &MeasureCx<'_, Self>) -> f32 {
        if self.float_button { cx.tokens.space.gap.item + cx.face(Self::float_face(cx.words::<DockWords>().float_panel.clone())).x } else { 0.0 }
    }

    /// The face of the double arrow that collapses the flyout of a column at `edge`.
    fn collapse_face(edge: DockEdge, rtl: bool, name: Label) -> IconButton<'static> {
        IconButton::new(crate::collapse::chevrons(points_right(edge, true, rtl))).size(ControlSize::Sm).label(name)
    }

    /// The room the double arrow takes past the drag band, with the gap before it; none when it does not show.
    fn collapse_room(&self, cx: &MeasureCx<'_, Self>) -> f32 {
        // Both arrows are as wide, so the measure takes the one of a left-to-right layout.
        self.collapse_button.map_or(0.0, |edge| {
            cx.tokens.space.gap.item + cx.face(Self::collapse_face(edge, false, cx.words::<DockWords>().collapse_panel.clone())).x
        })
    }

    /// The least room the strip takes to show the shown tab's first letters: the tab as the strip builds it (icon,
    /// count, mark and close button) with only those letters of its title, and beside other tabs the overflow
    /// button, which is as wide as the tab is high.
    fn shown_tab_least(&self, cx: &MeasureCx<'_, Self>) -> f32 {
        let panels = self.panels.as_slice();
        let tabs = strip_tabs(panels, self.closable);
        let shown = shown_tab(panels, self.active);
        let Some(tab) = tabs.iter().find(|tab| tab.key == shown) else { return 0.0 };
        let letters: String = tab.title.as_str().chars().take(SHOWN_TAB_LETTERS).collect();
        let marked = tab_marks(cx.ui.ctx(), panels).iter().any(|(key, _)| *key == shown);
        let mut face = Tab::new(letters).kind(TabKind::Panel).panel_look(self.tab_look).closable(tab.closes).marked(marked);
        if let Some(count) = tab.count {
            face = face.detail(cx.env.format().integer(u64::try_from(count).unwrap_or(u64::MAX)));
        }
        match tab.swatch {
            Some(Some(color)) => face = face.icon(IconSpec::swatch(color)),
            Some(None) => face = face.icon(IconSpec::empty_swatch()),
            None => {}
        }
        let size = cx.face(face);
        if tabs.len() > 1 { size.x + size.y } else { size.x }
    }

    /// The room the header keeps for the tabs before the drag band narrows. Block and Underline keep every tab's
    /// whole title, so the band is at its least before any title is cut. Other looks keep the shown tab's least
    /// room. Items after the tabs ([`HeaderPlace::End`]) fill the space the tabs leave, so those headers also
    /// use the shown tab's least room to avoid depending on their own leftover width. Items capped at no share
    /// (`HeaderPlace::end_capped(0.0)`) take one control whatever the tabs leave, so there the tabs keep their titles.
    fn tabs_keep(&self, cx: &MeasureCx<'_, Self>) -> f32 {
        let fills = |place| match place {
            HeaderPlace::End { share, when: HeaderShare::Always } => share > 0.0,
            HeaderPlace::End { .. } => true,
            _ => false,
        };
        let items_follow = self.extra.is_some() && fills(self.place);
        if !matches!(self.tab_look, PanelTabLook::Block | PanelTabLook::Underline) || items_follow {
            return self.shown_tab_least(cx);
        }
        let panels = self.panels.as_slice();
        let env = crate::runtime::env::Env::of(cx.ui);
        let (tabs, marks) = (strip_tabs(panels, self.closable), tab_marks(cx.ui.ctx(), panels));
        let strip = panel_strip(&env, self.tab_look).with_changes(cx.ui);
        let whole = strip.ideal_width(cx.ui, tabs.iter().map(|tab| strip_tab(&tab.key, Some(tab), &marks, &[], &env)));
        // A whole point up, so no rounding of the line leaves the strip a hair short of the titles.
        whole.ceil()
    }

    /// The shortest line on which the tabs have the room they keep (`tabs_keep`) beside items placed after them with
    /// `share` of the line. It reads the tabs and the tokens alone, never the line the header got: the items' room
    /// follows that line, so a line kept from their room would change with every pass.
    fn end_items_line(&self, cx: &MeasureCx<'_, Self>, share: f32) -> f32 {
        let env = crate::runtime::env::Env::of(cx.ui);
        let (tabs, gap) = (self.tabs_keep(cx), env.tokens.space.gap.item);
        let control = StyleCx::of_env(cx.ui.ctx(), &env).control().height;
        let beside_control = tabs + gap + control;
        let beside_share = (tabs + gap) / (1.0 - share);
        if beside_share <= beside_control {
            return beside_control;
        }
        // The items give up their share where every tab at its least fits beside one control (`header`), which a
        // shorter line may reach than one with room for the whole share.
        let panels = self.panels.as_slice();
        let (listed, marks) = (strip_tabs(panels, self.closable), tab_marks(cx.ui.ctx(), panels));
        let shown = shown_tab(panels, self.active);
        let shown_at = listed.iter().position(|tab| tab.key == shown);
        let dressed = listed.iter().map(|tab| strip_tab(&tab.key, Some(tab), &marks, &[], &env));
        let least = panel_strip(&env, self.tab_look).with_changes(cx.ui).shrunk_width(cx.ui, dressed, shown_at).ceil();
        // Half a point over, so no rounding of the line leaves the items a hair short of the control. The tabs at their
        // least may need less than `tabs`, which counts the overflow button and the shown tab's count.
        beside_share.min(least.max(tabs) + gap + control + 0.5)
    }

    /// Starts a drag of the whole group: its drop region shows the group's name.
    fn start_drag(&mut self, cx: &mut Cx<'_, Self>) {
        start_group_drag(cx, DragUnit::Group(self.anchor.clone()), self.active, Some(self.size), Some(cx.label()));
        self.reported.drag_started = true;
    }
}

impl<P: Clone + PartialEq + Debug + Hash + Send + Sync + 'static> Component for DockGroup<'_, P> {
    const ROLE: Role = Role::TAB_PANEL;
    type Style = DockGroupStyle;
    type Output = DockGroupOutput;

    fn style(cx: &StyleCx<'_>, _: DockGroupStyleKey<P>) -> DockGroupStyle {
        let sizes = DockSizes::style(cx);
        let accent = &cx.tokens.color.accent;
        let (mark, mark_hover) = (cx.color(accent.indicator), cx.color(accent.indicator_hover));
        DockGroupStyle {
            metrics: Metrics::new(),
            focus: cx.focus_look(),
            current: cx.color(cx.tokens.color.line.focus),
            rule: None,
            header: sizes.strip,
            sizes,
            reveal: Stateful::new(mark).off(States::new(mark, mark_hover, mark_hover, mark)),
        }
    }

    fn sense(&self) -> Sense {
        Sense::SURFACE
    }

    /// The start-slot menu precedes the header. The end slot takes the band, the Float button, the double arrow, the
    /// trailing menu and then Close, the menu last before Close. Centered titles align the buttons to the first line. A
    /// plain tab strip puts the buttons at the strip's top, level with the tab labels' caps, as the "…" of the old tab
    /// strips did; beside [`PanelTabLook::Pill`], [`PanelTabLook::PillCaption`], [`PanelTabLook::Block`] and
    /// [`PanelTabLook::Underline`] tabs, in the strip's middle.
    fn parts(&mut self, rect: Rect, cx: &mut PartsCx<'_, Self>) {
        if self.tabs_hidden {
            let tooltip = cx.words::<DockWords>().show_tabs.clone();
            let _ = cx
                .part(REVEAL, reveal_rect(rect, cx.flow.is_rtl()))
                .sense(Sense::CLICK | Sense::FOCUS)
                .focusable()
                .priority(HitPriority::new(HitLevel::Edge, 0))
                .tooltip(tooltip)
                .over();
            return;
        }
        let Some(mut slot) = cx.header_slot(HeaderEdge::End) else { return };
        let line = cx.tokens.size.panel_header;
        if self.centered_title {
            self.centered_header_height = Some(slot.height().max(line));
            slot.max.y = slot.max.y.min(slot.min.y + line);
        }
        let words = cx.words::<DockWords>();
        let flow = craft_behavior::Flow::new(slot, cx.flow.is_rtl());
        let gap = cx.tokens.space.gap.item;
        let close_room = self.close_room(cx);
        let (close_slot, flow) = flow.take_end(close_room);
        let slot = flow.rect();
        // The band takes what the slot leaves past the trailing buttons, which a narrowed header takes from the band.
        let edge = self.menu_edge();
        let menu_room = if edge == HeaderEdge::End { self.menu_room(cx) } else { 0.0 };
        let float_room = self.float_room(cx);
        let collapse_room = self.collapse_room(cx);
        let width = (slot.width() - menu_room - collapse_room - float_room).clamp(0.0, self.band_widths(cx.tokens).0);
        let (band, rest) = flow.take_start(width);
        let sense = if self.movable { Sense::CLICK | Sense::DRAG } else { Sense::CLICK };
        let grip_sense = if self.tab_menu.is_empty() { sense } else { sense | Sense::CONTEXT_CLICK };
        let grip = cx.header_part(HeaderEdge::End, GRIP, band);
        // A titled header's stop is the shown panel's title (`TitleTab`), a centered heading's too: its band only drags.
        // Its keys are the panel menu's Minimize, Move Group and Float Tab Group rows, or the host's dock commands.
        let _ = if self.titled && self.shows_menu_button() {
            grip.sense(grip_sense).keyboard_via(MENU)
        } else if self.titled {
            grip.sense(grip_sense).pointer_only("the host's dock commands move and minimize a group without a panel menu")
        } else {
            grip.sense(grip_sense | Sense::FOCUS).focusable()
        };
        if !self.titled && self.extra.is_some() && matches!(self.place, HeaderPlace::End { .. }) {
            let rect = cx.flow.rect();
            let line = if cx.flow.is_rtl() { slot.right()..=rect.right() } else { rect.left()..=slot.left() };
            // The tabs' line alone: a caption and the panel's strip under it are in the header too.
            let bottom = slot.bottom().min(slot.top() + cx.tokens.size.panel_header);
            let room = Rect::from_x_y_ranges(line, slot.top()..=bottom);
            if room.is_positive() {
                let part = cx.part(ITEMS_ROOM, room).sense(sense).priority(HitPriority::new(HitLevel::Background, 0));
                let _ = part.exact_hit().keyboard_via(GRIP);
            }
        }
        // An icon button is square: its side is its room past the gap before it, at most the slot's height.
        let plain = !self.centered_title && self.tab_look == PanelTabLook::Plain;
        let square = |end: Rect| {
            let height = end.width().min(slot.height());
            let top = if plain { slot.top() } else { slot.center().y - height / 2.0 };
            Rect::from_min_size(egui::Pos2::new(end.left(), top), Vec2::new(end.width(), height))
        };
        // A trailing panel menu button takes the end, past the gap before it (none where the band takes that gap); the
        // double arrow the room before it, and the Float button the room before that.
        let (menu, rest) = rest.take_end((menu_room - self.menu_gap(cx.tokens)).max(0.0));
        let shows_menu = self.shows_menu_button();
        let menu_part = |cx: &mut PartsCx<'_, Self>, rect: Rect| {
            let _ = cx
                .header_part(edge, MENU, rect)
                .sense(Sense::CLICK | Sense::FOCUS)
                .focusable()
                .toggles("panel_menu")
                .tooltip(words.panel_menu.clone());
        };
        if shows_menu && edge == HeaderEdge::Start {
            let Some(mut start) = cx.header_slot(edge) else { return };
            start.max.y = start.max.y.min(start.min.y + line);
            menu_part(cx, Rect::from_center_size(start.center(), Vec2::new(start.width(), start.width().min(start.height()))));
        }
        let rest = if shows_menu && edge == HeaderEdge::End { rest.take_end(gap).1 } else { rest };
        let (collapse, rest) = rest.take_end((collapse_room - gap).max(0.0));
        let rest = if self.collapse_button.is_some() { rest.take_end(gap).1 } else { rest };
        // Tab visits the parts in the order of these calls, which is their order on screen.
        if self.float_button {
            let float = rest.take_end((float_room - gap).max(0.0)).0;
            let _ = cx
                .header_part(HeaderEdge::End, FLOAT, square(float))
                .sense(Sense::CLICK | Sense::FOCUS)
                .focusable()
                .tooltip(words.float_panel.clone());
        }
        if self.collapse_button.is_some() {
            let _ = cx
                .header_part(HeaderEdge::End, COLLAPSE, square(collapse))
                .sense(Sense::CLICK | Sense::FOCUS)
                .focusable()
                .tooltip(words.collapse_panel.clone());
        }
        if shows_menu && edge == HeaderEdge::End {
            menu_part(cx, square(menu));
        }
        if let Some(panel) = self.centered_close() {
            let width = (close_room - gap).max(0.0);
            let end = craft_behavior::Flow::new(close_slot, cx.flow.is_rtl()).take_end(width).0;
            let button = Rect::from_center_size(end.center(), Vec2::new(end.width(), width.min(end.height())));
            let _ = cx
                .header_part(HeaderEdge::End, CLOSE, button)
                .sense(Sense::CLICK | Sense::FOCUS)
                .focusable()
                .tooltip(Label::from(words.close_panel.fill(&[("name", panel.title.as_str())])));
        }
    }

    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        // Painted here, not as the container's surface, which lies over what `paint` draws. The header's band paints
        // the strip over it.
        ui.draw().surface(cx.rect, SurfaceKind::Panel, Corners::All);
    }

    fn access(&self, access: &mut Access, cx: &Cx<'_, Self>) {
        let words = cx.words::<DockWords>();
        // AccessKit traverses these sibling nodes in emission order.
        let parts = if self.menu_edge() == HeaderEdge::Start { [MENU, GRIP, FLOAT, COLLAPSE, CLOSE] } else { [GRIP, FLOAT, COLLAPSE, MENU, CLOSE] };
        for part in parts.into_iter().filter(|part| cx.part_if_declared(*part).is_some()) {
            match part {
                GRIP => {
                    let node = access.node(GRIP, Role::BUTTON);
                    node.name = Name::Text(words.move_group.fill(&[]));
                    // The band is the group-bar source; it takes the host's full source key.
                    if let Some(key) = self.source_key.and_then(|source_key| source_key(&super::sources::SourceKind::GroupBar(self.anchor.clone()))) {
                        node.full_key(key);
                    }
                }
                MENU => {
                    let node = access.node(MENU, Role::BUTTON);
                    node.name = Name::Text(words.panel_menu.as_str().to_owned());
                    if let Some(key) = &self.menu_key {
                        node.full_key(key.clone());
                    }
                }
                FLOAT => {
                    access.node(FLOAT, Role::BUTTON).name = Name::Text(words.float_panel.as_str().to_owned());
                }
                COLLAPSE => {
                    access.node(COLLAPSE, Role::BUTTON).name = Name::Text(words.collapse_panel.as_str().to_owned());
                }
                CLOSE => {
                    if let Some(panel) = self.centered_close() {
                        access.node(CLOSE, Role::BUTTON).name = Name::Text(words.close_panel.fill(&[("name", panel.title.as_str())]));
                    }
                }
                _ => {}
            }
        }
        if cx.part_if_declared(REVEAL).is_some() {
            access.node(REVEAL, Role::BUTTON).name = Name::Text(words.show_tabs.as_str().to_owned());
        }
    }

    /// The group menu, opened by the panel menu button, under it, or by a context request on a tab, at the request's
    /// point. A right click on a tab behind the shown one opens the rows of `behind_menu` where the dock gave them. Any
    /// other context request opens the tab menu when the dock gave one, and the group menu otherwise; the button always
    /// opens the group menu. Its rows are built only while it is open.
    fn overlay(&mut self, ui: &mut OverlayUi<'_>, cx: &mut Cx<'_, Self>) {
        let behind_id = sub(cx.core.id, MENU_BEHIND);
        if self.menu.is_none() && self.tab_menu.is_empty() && self.behind_menu.is_none() {
            // Every row was withdrawn: the request of a tab behind the shown one ends with them, so rows that come back
            // open no menu for that tab without a new request.
            if cx.core.memory.recall::<MenuBehind>(behind_id).0.is_some() {
                cx.core.memory.shown::<MenuBehind>(behind_id).0 = None;
                cx.popup("panel_menu").close(cx);
            }
            return;
        }
        let popup = cx.popup("panel_menu");
        let at_id = sub(cx.core.id, MENU_AT);
        let hidden_id = sub(cx.core.id, SHOW_HIDDEN);
        if !popup.is_open(cx) {
            cx.core.memory.shown::<MenuAt>(at_id).0 = None;
            cx.core.memory.shown::<MenuBehind>(behind_id).0 = None;
            cx.core.memory.shown::<ShowHidden>(hidden_id).0 = false;
            return;
        }
        let show_hidden = cx.core.memory.shown::<ShowHidden>(hidden_id).0;
        let at = cx.core.memory.shown::<MenuAt>(at_id).0;
        let anchor = match at {
            Some(at) => Anchor::Point(at),
            None if cx.part_if_declared(MENU).is_some() => ui.anchor_part(MENU),
            None => Anchor::Pointer,
        };
        let name = cx.words::<DockWords>().panel_menu.clone();
        let behind = at.and(cx.core.memory.shown::<MenuBehind>(behind_id).0);
        // The panel came to the front, left the group or lost its rows while its menu was open: no other panel's rows
        // take its place under the pointer.
        if behind.is_some_and(|key| !self.opens_behind() || key == self.active || !self.panels.as_slice().iter().any(|panel| panel.key == key)) {
            popup.close(cx);
            return;
        }
        let rows = match (at, behind, self.behind_menu.as_mut()) {
            (Some(_), Some(key), Some(rows)) => (rows.0)(key),
            (Some(_), ..) if !self.tab_menu.is_empty() => self.tab_menu.clone(),
            _ => self.menu.as_mut().map_or_else(Vec::new, |menu| menu.rows()),
        };
        // The rows are keyed under the host's rows key, else the panel-menu button's (`<key>.<row part>`); the menu's own
        // node takes none.
        let rows_key = self.menu_rows_key.clone().or_else(|| self.menu_key.clone());
        let layer = crate::menu::layer(false).anchor(anchor);
        if let Some(Some(shown)) = ui.show(popup, layer, |ui, _| {
            Menu::inline(name.clone())
                .rows_key(rows_key.clone())
                .show(ui, |ui, _| PanelMenu::new(Vec::new(), rows.clone()).show_hidden(show_hidden).show(ui))
                .inner
        }) {
            if shown.picked.is_some() {
                self.reported.item = shown.picked;
                self.reported.item_panel = behind;
            }
            if shown.show_all {
                // The menu stays open and shows every row from the next pass, without Show All Menu Items.
                cx.core.memory.shown::<ShowHidden>(hidden_id).0 = true;
                cx.core.ctx.request_repaint();
            }
        }
    }

    /// The Float button, the double arrow and the panel menu button, over the header's band, and the group's frame,
    /// over the tabs and the body so the strip's tabs meet it. The current group's outline goes over the body, so no
    /// surface the panel paints hides it.
    fn paint_over(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        if cx.part_if_declared(FLOAT).is_some() {
            ui.face(FLOAT, Self::float_face(cx.words::<DockWords>().float_panel.clone()));
        }
        if let Some(edge) = self.collapse_button
            && let Some(collapse) = cx.part_if_declared(COLLAPSE).map(|part| part.rect)
        {
            ui.face(COLLAPSE, Self::collapse_face(edge, cx.flow.is_rtl(), cx.words::<DockWords>().collapse_panel.clone()));
            // A rule in the gap parts the arrow from the panel menu button beside it.
            if self.menu_edge() == HeaderEdge::End
                && let Some(menu) = cx.part_if_declared(MENU).map(|part| part.rect)
            {
                let (left, right) = if collapse.left() < menu.left() { (collapse, menu) } else { (menu, collapse) };
                let x = (left.right() + right.left()) / 2.0;
                ui.draw().rule(RuleKind::Divider, Pos2::new(x, collapse.top()), Pos2::new(x, collapse.bottom()));
            }
        }
        if cx.part_if_declared(MENU).is_some() {
            ui.face(MENU, self.menu_face(cx.words::<DockWords>().panel_menu.clone()));
        }
        if let Some(panel) = self.centered_close().filter(|_| cx.part_if_declared(CLOSE).is_some()) {
            ui.face(CLOSE, Self::close_face(panel, &cx.words::<DockWords>()));
        }
        ui.draw().surface(cx.rect, SurfaceKind::Frame, Corners::None);
        let rule = cx.style.rule.zip(self.tabs_bottom);
        if !self.minimized && (self.current || rule.is_some()) {
            let header = if self.tabs_hidden { 0.0 } else { self.centered_header_height.unwrap_or(cx.style.header) };
            let top = rule.map_or(cx.rect.top() + header, |(_, bottom)| bottom);
            let body = Rect::from_min_max(Pos2::new(cx.rect.left(), top), cx.rect.max);
            // The current group's rule across the body's top edge, as production marked its focused panel, is a band just
            // inside the edge, so it covers whole pixel rows and keeps its full ink, as an inside stroke does (a path on
            // the edge would split it over the two rows the edge runs between, each at half strength).
            if body.is_positive() {
                let draw = ui.draw();
                if self.current {
                    let band = Rect::from_min_max(body.left_top(), Pos2::new(body.right(), body.top() + draw.width(StrokeWidth::Thin)));
                    draw.fill(&PaintShape::Rect(band, egui::CornerRadius::ZERO), cx.style.current);
                } else if let Some((rule, _)) = &rule {
                    draw.edge_rule_with(rule, body, RectSide::Top);
                }
            }
        }
        if cx.part_if_declared(REVEAL).is_some() {
            let ink = cx.resolve_part(REVEAL, &cx.style.reveal);
            ui.draw().fill(&PaintShape::Polygon(reveal_mark(cx.rect, cx.flow.is_rtl()).to_vec()), ink);
        }
    }

    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        self.size = cx.rect.size();
        self.rect = cx.rect;
        self.id = cx.core.id;
        focus::mark_pane_boundary(&cx.core.ctx, self.id);
        // The mark goes when the strip shows again, so the key focus it still has goes to the tab row. A focus request
        // since the last pass has moved the focus already, and keeps it.
        let held = self.tabs_hidden && cx.active_part().is_some_and(|part| REVEAL == part.key);
        let was_held = std::mem::replace(&mut cx.memory::<RevealHeld>().0, held);
        self.take_focus |= was_held && !self.tabs_hidden && self.header_focus(&cx.core.ctx) == Some(HeaderFocus::Mark);
        // The header runs the group's commands. A hidden strip leaves the group none, and its keys and the palette still
        // need them.
        if self.tabs_hidden {
            // The mark takes the key focus of the header that this pass hides.
            self.take_focus |= self.header_focus(&cx.core.ctx) == Some(HeaderFocus::Header);
            self.run_commands(cx);
        }
        if let Some(panel) = self.centered_close().filter(|_| cx.part_activated(CLOSE).is_some()) {
            self.reported.closed.push(panel.key);
        }
        // A context request on a tab in the last pass, or a host's request, opens the group or tab menu at its point.
        // The slot moves out, so a later pass of the frame opens nothing again, and a host's request made while the
        // header or body runs stays for the next pass.
        let MenuAsked(asked, behind) = cx.take::<MenuAsked>().unwrap_or_default();
        if self.menu.is_some() || !self.tab_menu.is_empty() || behind.is_some() {
            let popup = cx.popup("panel_menu");
            if let Some(at) = asked {
                cx.core.memory.shown::<MenuAt>(sub(cx.core.id, MENU_AT)).0 = Some(at);
                cx.core.memory.shown::<MenuBehind>(sub(cx.core.id, MENU_BEHIND)).0 = behind;
                popup.open(cx);
            }
        }
        self.reported.float |= cx.part_activated(FLOAT).is_some();
        self.reported.collapse |= cx.part_activated(COLLAPSE).is_some();
        // A hidden strip has no tab row either: the mark that shows it is the group's stop.
        if self.take_focus && self.tabs_hidden && cx.part_if_declared(REVEAL).is_some() {
            focus::request(&cx.core.ctx, FocusTarget::Part(cx.core.id, REVEAL.into()));
        }
        // The band, the items' room and the tab strip's empty room are one target, the strip: a double click may begin on
        // one of them and end on another.
        let header = strip_id(sub(cx.core.id, "body"));
        for handle in [GRIP, ITEMS_ROOM] {
            let Some(press) = cx.part_if_declared(handle).map(|part| part.press) else { continue };
            if handle == ITEMS_ROOM {
                // The host's items lie over their room: a press on a disabled one, on one that only drags or on an
                // app's own egui widget reaches the room too, and moves no group. The press keeps the answer of the
                // pass it went down in: the focus it gives the panel may change the items under the pointer. An item that
                // clicks and passes its drag (`Sense::PASSES_DRAG`) hands the room a `DragStart` with no `Down` before
                // it, so the answer goes when its press ends.
                let empty = if matches!(press.phase, PressPhase::Down { .. }) {
                    let own = cx.press_is_own(&press);
                    self.reported.room_pressed = own;
                    own && !cx.press_under_hover(&press)
                } else {
                    press.phase.button_down() && cx.memory::<RoomPress>().0
                };
                cx.memory::<RoomPress>().0 = empty;
                if !empty {
                    continue;
                }
            }
            // The band is empty room of the tab row: a right click on it opens the shown panel's tab menu, and only the
            // primary button drags and minimizes the group.
            if press.phase.start().is_some_and(|start| start.button == PointerButton::Secondary) {
                if let PressPhase::Release { pos, click: true, .. } = press.phase {
                    self.reported.empty_menu = Some(pos);
                }
                continue;
            }
            self.reported.toggle_minimized |= pointer::double_pressed_on(&cx.core.ctx, header, &press);
            if self.movable && matches!(press.phase, PressPhase::DragStart { .. }) {
                self.start_drag(cx);
            }
        }
        self.reported.show_tabs |= cx.part_activated(REVEAL).is_some();
        let Some(dock) = self.dock else { return };
        let (rect, rtl) = (cx.rect, cx.flow.is_rtl());
        // A hidden strip has no room: the body starts at the group's top.
        let header = if self.tabs_hidden { 0.0 } else { self.centered_header_height.unwrap_or(cx.style.header) };
        let strip = Rect::from_min_size(rect.min, Vec2::new(rect.width(), header));
        if self.tabs_hidden {
            self.register(&cx.core.ctx, cx.response.layer_id);
        } else {
            DockTargets::<P>::register(&cx.core.ctx, dock, DockSpot::tab(self.anchor.clone(), self.panels.as_slice().len()), strip);
        }
        if self.minimized {
            return;
        }
        let body = Rect::from_min_max(Pos2::new(rect.left(), strip.bottom()), rect.max);
        DockTargets::<P>::register_zones(&cx.core.ctx, dock, self.anchor.clone(), self.zones.zones(body, &cx.style.sizes, rtl), rect);
    }

    /// A drag that started on the strip's empty room in the header starts here, and a context request on a tab or the
    /// empty room is kept for the next pass's `update` to open the group menu: the header runs after `update`.
    fn finish(mut self, mut cx: Cx<'_, Self>) -> DockGroupOutput {
        if self.reported.empty_drag && self.movable {
            self.start_drag(&mut cx);
        }
        // A press on the empty body of a group with a header focuses its tab row there; with the strip hidden the mark
        // that shows it is the group's stop.
        if self.tabs_hidden && !self.host_body && cx.surface_pressed() && cx.part_if_declared(REVEAL).is_some() {
            focus::request(&cx.core.ctx, FocusTarget::Part(cx.core.id, REVEAL.into()));
        }
        let asked = match (&self.reported.menu, self.reported.empty_menu) {
            (Some(request), _) => Some((request.at, self.reported.menu_behind.then_some(request.key))),
            (None, Some(at)) => Some((at, None)),
            (None, None) => None,
        };
        if let Some((at, behind)) = asked {
            *cx.memory::<MenuAsked>() = MenuAsked(Some(at), behind);
            // The next pass must run the group, so its `update` opens the menu: a host whose columns are memoized on
            // their panels' versions would otherwise replay the group and keep the request unread.
            crate::runtime::frame::request_repaint(&cx.core.ctx);
        }
        let grip = cx.part_if_declared(GRIP).map(|grip| (grip.rect, crate::runtime::access::sub_node_id(cx.core.id, GRIP.into())));
        let Reported {
            picked,
            closed,
            picked_document,
            closed_documents,
            moved_documents,
            menu,
            item,
            item_panel,
            commands,
            toggle_minimized,
            title_double_pressed,
            float,
            collapse,
            show_tabs,
            torn_off,
            drag_started,
            tabs,
            overflow,
            ..
        } = self.reported;
        DockGroupOutput {
            response: cx.response.clone(),
            picked,
            closed,
            picked_document,
            closed_documents,
            moved_documents,
            menu,
            item,
            item_panel,
            commands,
            toggle_minimized,
            title_double_pressed,
            float,
            collapse,
            torn_off,
            drag_started,
            tabs,
            grip,
            show_tabs,
            overflow,
        }
    }
}

impl<P: Clone + Hash + Send + Sync + PartialEq + Debug + 'static> Container for DockGroup<'_, P> {
    /// Closed while minimized: the body step runs the header alone, and the body leaves no node, shape or stop.
    fn open(&mut self) -> Option<BindMut<'_, bool>> {
        self.open = Bind::given(!self.minimized);
        Some(self.open.reborrow())
    }

    /// The drag band, then the Float button, the double arrow and the panel menu button when they show, then a centered
    /// header's Close button, at the header's end edge; a menu at the start edge reserves its room there. In a header too narrow for them, the
    /// host's items and the tabs' room (`tabs_keep`), the band narrows to its least (`band_widths`), so the shown tab
    /// stays visible. Items after the tabs count with the room they reserve (`end_items_line`). Items before them count
    /// with the width the header last handed forward for them; before it has, they count as none.
    fn header_parts(&self, cx: &MeasureCx<'_, Self>) -> HeaderParts {
        if self.tabs_hidden {
            return HeaderParts::NONE;
        }
        let menu = self.menu_room(cx);
        let float = self.float_room(cx) + self.collapse_room(cx);
        let close = self.close_room(cx);
        let (band, least) = self.band_widths(cx.tokens);
        if self.menu_edge() == HeaderEdge::Start {
            return HeaderParts::NONE.start(menu).end(band + float + close);
        }
        let button = menu + float + close;
        let parts = HeaderParts::NONE.end(band + button);
        if self.titled {
            return parts;
        }
        let keep = match self.place {
            HeaderPlace::End { share, .. } if self.extra.is_some() => self.end_items_line(cx, share.clamp(0.0, 1.0)),
            _ => {
                let host = self.extra.as_ref().and_then(|_| layout_memory::width(cx.ui.ctx(), host_items_key(sub(cx.id, "body")))).unwrap_or(0.0);
                host + self.tabs_keep(cx)
            }
        };
        parts.end_narrows(least + button, keep)
    }

    fn footer(&mut self, ui: &mut Ui, _: &mut BodyCx<'_>) {
        if let Some(content) = self.footer.as_mut() {
            FooterBar::body().show(ui, |ui, bar| content(ui, bar));
        }
    }

    /// The host's items, then the tab row, on one line, or with [`HeaderPlace::End`] the tab row, then the items in the
    /// room the tabs leave at their ideal widths, held to their share of the line only where the tabs need more; then
    /// the shown panel's caption. The tab row is a memoized view
    /// (`tab_row`): it runs when its tabs, its room or the input on it change, else it replays, and what the user did
    /// on it comes out of its outbox. A titled group shows the shown panel's title and count in place of the tab row,
    /// with its close button after them; a centered header leaves the close button to the header's own part.
    fn header(&mut self, ui: &mut Ui, cx: &mut BodyCx<'_>) {
        if self.tabs_hidden {
            self.show_strip(ui, cx);
            return;
        }
        // A measuring run of the header comes before the real one in some passes: both read the states.
        self.run_commands(cx);
        let started = drop::started(&cx.env);
        // The group's layer is known here, where it paints.
        self.register(ui.ctx(), ui.layer_id());
        let mut extra = self.extra.take();
        let env = crate::runtime::env::Env::of(ui);
        let rtl = env.direction.is_rtl();
        let (line, gap) = (env.tokens.size.panel_header, env.tokens.space.gap.item);
        ui.set_min_height(line);
        let surface_pressed = cx.surface_pressed();
        // A raw egui layout: the host's items and the tab row sit side by side, and the header column's flow facts are
        // not theirs. The tab row takes the rest of the line, so the strip's empty room is its own, and nothing but the
        // memoized tab row runs in it, so a settled header replays.
        let titled = self.titled;
        let cross = if titled { egui::Align::Center } else { egui::Align::Min };
        let layout = if rtl { egui::Layout::right_to_left(cross) } else { egui::Layout::left_to_right(cross) };
        let first_row = ui.available_rect_before_wrap();
        let mut builder = egui::UiBuilder::new().layout(layout);
        if self.centered_title {
            builder = builder.max_rect(Rect::from_min_size(first_row.min, Vec2::new(first_row.width(), line)));
        }
        let shown = self.panels.as_slice().iter().find(|panel| panel.key == self.active);
        let document = shown.and_then(|panel| panel.documents.iter().find(|document| document.shown));
        let count = shown.and_then(|panel| panel.count).map(|count| env.format().integer(u64::try_from(count).unwrap_or(u64::MAX)));
        // A centered heading shows the shown panel alone: its title is the group's stop (L-251), as a titled header's is,
        // the one tab of its set, and it elides with the document's label.
        let (heading_keys, heading_words) = (self.tab_keys(), cx.words::<DockWords>());
        let (group_id, shown_id, close_id) = (cx.id, title_id(cx.id), title_close_id(cx.id));
        let heading_tab = |panel: &PanelTitle| {
            let stop = TitleStop::Shown { id: shown_id, take_focus: self.take_focus };
            title_tab(group_id, panel, stop, SetPosition::new(0).of(1), &heading_keys, &heading_words).elide()
        };
        let heading_document =
            || document.map(|document| Text::new(document.label.clone()).role(TypeRole::Title).shade(Shade::Faint).elide(Elide::End));
        let heading_count = || count.as_ref().map(|count| Text::new(count.clone()).role(TypeRole::Caption).shade(Shade::Faint));
        let title_double_pressed = std::cell::Cell::new(false);
        let title = |ui: &mut Ui, panel: &PanelTitle, sent: &mut Vec<TabEvent>| {
            let out = heading_tab(panel).show(ui);
            title_double_pressed.set(title_double_pressed.get() || out.double_pressed);
            if crate::contract::clicked(&out.response) {
                sent.push(TabEvent::Picked { key: panel.key, press: None });
            }
            for text in heading_document().into_iter().chain(heading_count()) {
                text.show(ui);
            }
        };
        let mut title_below = false;
        let mut sent = Vec::new();
        let strip = ui
            .scope_builder(builder, |ui| {
                ui.spacing_mut().item_spacing.x = gap; // design: allow[style-mutation](the header lays its title cells with an egui layout and sets that layout's gap)
                // Take the borrow for this run only. The header may measure before the real run.
                let mut extra = extra.as_mut();
                // Each member's title is its tab, the shown panel's first, as production's title bars were: a click on
                // one brings its panel forward, and the host's tab key names it. A centered heading shows after the
                // host's items, over the whole group.
                if titled
                    && !self.centered_title
                    && let Some(panel) = shown
                {
                    // The title cells keep the header's first line, centred on it, when the items take more lines.
                    let mut band = ui.available_rect_before_wrap();
                    band.max.y = band.min.y + line;
                    let members = self.panels.as_slice();
                    let others = || members.iter().filter(|other| other.key != panel.key).enumerate();
                    let tab = |member: &PanelTitle, at: usize| {
                        let stop = if at == 0 { TitleStop::Shown { id: shown_id, take_focus: self.take_focus } } else { TitleStop::Behind };
                        title_tab(group_id, member, stop, SetPosition::new(at).of(members.len()), &heading_keys, &heading_words)
                    };
                    // A capped region reserves its share of a crowded header for tools. Cut the title cells
                    // inside the remaining band, keeping their full tab names and hints, and leave short titles alone.
                    let mut tools_before = None;
                    let mut crowded = false;
                    if let HeaderPlace::End { share, when: HeaderShare::Always } | HeaderPlace::StartCapped { share } = self.place
                        && extra.is_some()
                    {
                        let limit = band.width() * (1.0 - share.clamp(0.0, 1.0));
                        let width = |proposal| {
                            let shown = tab(panel, 0).elide().with_changes(ui).measure_in(ui, proposal).x;
                            let document = heading_document().map_or(0.0, |text| gap + text.with_changes(ui).measure_in(ui, proposal).x);
                            let count = heading_count().map_or(0.0, |text| gap + text.with_changes(ui).measure_in(ui, Proposal::Ideal).x);
                            shown
                                + document
                                + count
                                + others()
                                    .map(|(at, other)| gap + tab(other, at + 1).elide().with_changes(ui).measure_in(ui, proposal).x)
                                    .sum::<f32>()
                        };
                        let ideal = width(Proposal::Ideal);
                        crowded = ideal > limit;
                        let kept = if crowded { limit.max(width(Proposal::Min)) } else { ideal };
                        let flow = craft_behavior::Flow::new(band, rtl);
                        if matches!(self.place, HeaderPlace::StartCapped { .. }) && band.width().is_finite() {
                            // Mirror the capped title and tool regions, leaving Close at the trailing edge.
                            let close = if self.closable && panel.closable {
                                gap + Self::close_face(panel, &heading_words).with_changes(ui).measure_in(ui, Proposal::Ideal).x
                            } else {
                                0.0
                            };
                            let (titles, before) = flow.take_end(close).1.take_end(kept);
                            band = titles;
                            tools_before = Some(before.take_end(gap).1.rect());
                        } else if crowded {
                            band = flow.take_start(kept).0;
                        }
                    }
                    ui.scope_builder(egui::UiBuilder::new().max_rect(band).layout(layout), |ui| {
                        let show = |ui: &mut Ui, member, at| {
                            let title = tab(member, at);
                            let title = if crowded { title.elide() } else { title };
                            let out = title.show(ui);
                            if at == 0 && out.double_pressed {
                                title_double_pressed.set(true);
                            }
                            crate::contract::clicked(&out.response)
                        };
                        let mut titles = |ui: &mut Ui| {
                            if show(ui, panel, 0) {
                                sent.push(TabEvent::Picked { key: panel.key, press: None });
                            }
                            if let Some(document) = document {
                                let text = Text::new(document.label.clone()).role(TypeRole::Title).shade(Shade::Faint);
                                let text = if crowded { text.elide(Elide::End) } else { text };
                                text.show(ui);
                            }
                            if let Some(count) = heading_count() {
                                count.show(ui);
                            }
                            for (at, other) in others() {
                                if show(ui, other, at + 1) {
                                    sent.push(TabEvent::Picked { key: other.key, press: None });
                                }
                            }
                        };
                        if crowded {
                            Row::new().gap(Gap::Item).fill_width().show(ui, |ui, _| titles(ui));
                        } else {
                            titles(ui);
                        }
                    });
                    // The active title remains the pane entry for focus cycling. Register tools after the
                    // titles even when their reserved room comes first on the line.
                    if let (Some(room), Some(hook)) = (tools_before, extra.as_mut()) {
                        ui.scope_builder(egui::UiBuilder::new().max_rect(room), |ui| {
                            Row::new()
                                .fill_width()
                                .least_height(LeastHeight::Points(line))
                                .wrap(true)
                                .wrap_width(WrapWidth::Room)
                                .gap(Gap::Item)
                                .show(ui, |ui, _| hook.run(ui, cx));
                        });
                        extra = None;
                    }
                }
                // A titled group has no tab row to follow, so its items stay before the close button. Placed at the end,
                // they take the line the title leaves, less the close button, each line aligned to its end; where they
                // do not fit one line, they continue on more lines in that room, the header grows by them and the body
                // starts below them.
                if titled
                    && !self.centered_title
                    && let (Some(hook), HeaderPlace::End { .. }) = (extra.as_mut(), self.place)
                {
                    let close = shown.filter(|panel| self.closable && panel.closable).map(|panel| {
                        let name = cx.words::<DockWords>().close_panel.fill(&[("name", panel.title.as_str())]);
                        (panel.key, Label::from(name))
                    });
                    let room = ui.available_rect_before_wrap();
                    ui.scope_builder(egui::UiBuilder::new().max_rect(room), |ui| {
                        // As high as its lines, and at least the header's line: the header grows by the lines it wraps.
                        Row::new().fill_width().least_height(LeastHeight::Points(line)).gap(Gap::Item).show(ui, |ui, _| {
                            Row::new()
                                .fill_width()
                                .wrap(true)
                                .wrap_width(WrapWidth::Room)
                                .align(RowAlign::EndEachLine)
                                .gap(Gap::Item)
                                .show(ui, |ui, _| hook.run(ui, cx));
                            if let Some((key, name)) = &close
                                && crate::contract::clicked(
                                    &IconButton::new(IconId::new("close")).size(ControlSize::Sm).label(name.clone()).id(close_id).show(ui),
                                )
                            {
                                sent.push(TabEvent::Closed(*key));
                            }
                        })
                    });
                    return None;
                }
                let end_share = match self.place {
                    HeaderPlace::End { share, when } if !titled => Some((share.clamp(0.0, 1.0), when)),
                    _ => None,
                };
                let line_rect = ui.available_rect_before_wrap();
                let mut items_width = 0.0;
                // Items after the tabs, with their room: they show after the tab row, so Tab reaches them in that order.
                let mut end_items = None;
                // The panels' toggle commands resolve here, outside the memoized row, so the marks are part of its key
                // and a mark that comes or goes repaints the row.
                let marks = if titled { Vec::new() } else { tab_marks(ui.ctx(), self.panels.as_slice()) };
                let keys = self.tab_keys();
                // The host's items keep its order in a row of their own, `space.gap.item` apart.
                let items = || Row::new().gap(Gap::Item);
                match (extra.as_mut(), end_share) {
                    // At the start the items go straight into the header's own layout, `space.gap.item` apart like
                    // the tab row after them: no component runs around them, so a settled header replays.
                    // The cursor moves past each item and the gap after it, so the distance it moves is the room the
                    // items take before the tab row.
                    (Some(hook), None) => {
                        let before = ui.cursor();
                        hook.run(ui, cx);
                        let after = ui.cursor();
                        let took = if rtl { before.max.x - after.max.x } else { after.min.x - before.min.x };
                        layout_memory::emit_width(ui.ctx(), host_items_key(cx.id), took.max(0.0));
                    }
                    // The items run once, at the line's end in the room the tabs leave at their ideal widths, and in
                    // at least `share` of the line where the tabs need more. Their row fills that room, so the room is
                    // what the tab row gives up: the items stand beside the tab row, and what they leave of it is empty
                    // before the end parts. The tabs' width is a measure that runs nothing, so the tab row still runs
                    // once, before the items. The room is not handed forward: it follows the line, and the drag band
                    // narrows by what `end_items_line` works out from the tabs.
                    (Some(hook), Some((share, when))) => {
                        let listed = strip_tabs(self.panels.as_slice(), self.closable);
                        let strip = panel_strip(&env, self.tab_look).with_changes(ui);
                        let dressed = || listed.iter().map(|tab| strip_tab(&tab.key, Some(tab), &marks, &keys, &env));
                        let tabs_ideal = strip.ideal_width(ui, dressed());
                        let shown_key = shown_tab(self.panels.as_slice(), self.active);
                        let shown_at = listed.iter().position(|tab| tab.key == shown_key);
                        // A whole point up, so no rounding of the line leaves the strip a hair short of its least.
                        let tabs_least = strip.shrunk_width(ui, dressed(), shown_at).ceil();
                        let line_width = line_rect.width();
                        // Never less than one control: in less room an icon button reaches under the header's end
                        // parts, which take its presses. On a line shorter than two controls it is half the line.
                        let control = StyleCx::of_env(ui.ctx(), &env).control().height.min(line_width / 2.0);
                        let held = match when {
                            HeaderShare::Always => line_width * share,
                            _ => (line_width - tabs_ideal - gap).max(line_width * share).min(line_width),
                        }
                        .max(control);
                        // The tabs shrink before any overflows: where every tab fits at its least beside one control,
                        // the items give up the room of their share the tabs need. Where a tab overflows even so, the
                        // items keep it.
                        let beside_least = line_width - tabs_least - gap;
                        let width = if beside_least >= control { held.min(beside_least) } else { held };
                        let room = craft_behavior::Flow::new(line_rect, rtl).take_end(width).0;
                        end_items = Some((hook, room));
                        items_width = room.width();
                    }
                    (None, _) => {}
                }
                if self.centered_title
                    && let Some(panel) = shown
                {
                    let mut room = Rect::from_x_y_ranges(ui.available_rect_before_wrap().x_range(), first_row.top()..=first_row.top() + line);
                    // The count keeps its full localized width while the two labels may elide.
                    let count_width = heading_count().map_or(0.0, |count| gap + count.with_changes(ui).measure_in(ui, Proposal::Ideal).x);
                    let heading_width = |proposal| {
                        heading_tab(panel).with_changes(ui).measure_in(ui, proposal).x
                            + heading_document().map_or(0.0, |text| gap + text.with_changes(ui).measure_in(ui, proposal).x)
                            + count_width
                    };
                    title_below = room.width() <= 0.0 || room.width() < heading_width(Proposal::Min);
                    if !title_below {
                        let center = cx.rect.center().x;
                        let half = (center - room.left()).min(room.right() - center);
                        // On a narrow panel, keep the full row for the title, document and count before eliding.
                        if half > 0.0 && half * 2.0 >= heading_width(Proposal::Ideal) {
                            room.min.x = center - half;
                            room.max.x = center + half;
                        }
                        Row::new().gap(Gap::Item).fill_width().align(RowAlign::Center).show_at(ui, room, |ui, _| title(ui, panel, &mut sent));
                    }
                }
                if titled {
                    let close_name = cx.words::<DockWords>().close_panel.clone();
                    if let Some(panel) = shown.filter(|panel| !self.centered_title && self.closable && panel.closable) {
                        let name = Label::from(close_name.fill(&[("name", panel.title.as_str())]));
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if crate::contract::clicked(
                                &IconButton::new(IconId::new("close")).size(ControlSize::Sm).label(name).id(close_id).show(ui),
                            ) {
                                sent.push(TabEvent::Closed(panel.key));
                            }
                        });
                    }
                    return None;
                }
                let row = TabRow {
                    id: cx.id,
                    anchor: self.anchor.clone(),
                    panels: self.panels.clone(),
                    marks,
                    keys,
                    active: self.active,
                    closable: self.closable,
                    wheel_selects: self.wheel_selects_tabs,
                    double_minimizes: self.tab_double_click_minimizes,
                    primary_picks: self.opens_behind(),
                    look: self.tab_look,
                    take_focus: self.take_focus,
                    dock: self.dock,
                    sent: Outbox::new(&mut sent),
                };
                // The env around the tab row holds only values its key follows (the shell, the dock's arrangement, a
                // floating window's layer), no handle or context rebuilt each pass, so it replays at rest.
                let view = MemoView::new(("tabs", cx.id), row, tab_row::<P>);
                if end_share.is_none() {
                    return view.show(ui);
                }
                // The tab row keeps the line minus the items and the gap before them, from the line's start: its room is
                // one of its memo inputs, so it reruns only when the items' width changes.
                let before_items = if items_width > 0.0 { items_width + gap } else { 0.0 };
                let tabs = craft_behavior::Flow::new(line_rect, rtl).take_start((line_rect.width() - before_items).max(0.0)).0;
                let shown = ui.scope_builder(egui::UiBuilder::new().max_rect(tabs).layout(layout), |ui| view.show(ui)).inner;
                if let Some((hook, room)) = end_items {
                    ui.scope_builder(egui::UiBuilder::new().max_rect(room), |ui| {
                        Row::new().fill_width().align(RowAlign::End).show(ui, |ui, _| items().fill_width().show(ui, |ui, _| hook.run(ui, cx)))
                    });
                }
                shown
            })
            .inner;
        if title_below && let Some(panel) = shown {
            // The controls have the first line. Give the title the full inset width on a line beneath them.
            let inset = crate::contract::pad_of(&env.tokens, crate::contract::Pad::Regular).min(cx.rect.width() / 2.0);
            let width = cx.rect.width() - 2.0 * inset;
            let top = ui.min_rect().bottom();
            let room = Rect::from_min_size(Pos2::new(cx.rect.left() + inset, top), Vec2::new(width, line));
            Row::new().gap(Gap::Item).fill_width().align(RowAlign::Center).show_at(ui, room, |ui, _| title(ui, panel, &mut sent));
            ui.set_min_height(room.bottom() - first_row.top());
        }
        self.extra = extra;
        self.tabs_bottom = Some(ui.min_rect().bottom());
        self.reported.title_double_pressed |= title_double_pressed.get();
        // A press on the group's empty body focuses its panel, as in Photoshop; an app's own egui body keeps its presses.
        // A press on the empty room of the header's items focuses it too.
        if (surface_pressed || self.reported.room_pressed)
            && !self.host_body
            && let Some((strip, _, _)) = &strip
        {
            focus::request(ui.ctx(), FocusTarget::Id(*strip));
        }
        if let Some((strip, tabs, overflow)) = &strip {
            self.reported.tabs = tabs.iter().map(|(key, rect)| (*key, *rect, crate::contract::item_node_in(ui.ctx(), *strip, key))).collect();
            self.reported.overflow = *overflow;
        }
        let size = self.size;
        // The tab menu is the shown panel's, as its rows reach the group's command scope: a context request on a tab
        // the group does not show (the Menu key or Shift+F10 on a tab the arrows moved to) shows that tab first. A
        // right click on a panel's tab does not where the dock gave the rows of such a tab (`behind_menu`).
        let (active, behind_opens) = (self.active, self.opens_behind());
        // Without a tab menu, as in a flyout, a request from the keyboard opens the group menu and shows no other tab.
        let picks = !self.tab_menu.is_empty();
        let shown = (picks || behind_opens).then(|| shown_tab(self.panels.as_slice(), self.active));
        let minimized = self.layout_minimized.unwrap_or(self.minimized);
        let last_press = |change: &mut dyn FnMut(&mut TabPress)| {
            let slot = crate::runtime::memory::global("craft_ui_panels.dock.tab_press", ());
            crate::runtime::memory::with_session(ui.ctx(), slot, |last: &mut TabPress| change(last));
        };
        let mut press_before = None;
        let (titles, reported) = (&self.panels, &mut self.reported);
        let pick = |reported: &mut Reported, key: PanelKey| match titles.document_of(key) {
            Some(document) => reported.picked_document = Some(document),
            None => reported.picked = Some(key),
        };
        for event in sent {
            match event {
                TabEvent::Picked { key, press } => {
                    let mut toggled = false;
                    if press.is_some() {
                        last_press(&mut |last| {
                            if let Some(own) = last.0.as_mut().filter(|own| own.tab == key && Some(own.number) == press) {
                                own.picked = true;
                                toggled = own.toggled;
                            }
                        });
                    }
                    if !toggled {
                        pick(reported, key);
                    }
                }
                TabEvent::Closed(key) => match titles.document_of(key) {
                    Some(document) => reported.closed_documents.push(document),
                    None => reported.closed.push(key),
                },
                TabEvent::DocumentMoved(key, index) => {
                    if let Some((panel, document)) = titles.document_of(key) {
                        reported.moved_documents.push((panel, document, index));
                    }
                }
                TabEvent::Menu(request) => {
                    reported.menu_behind =
                        behind_opens && request.pointer.is_some() && request.key != active && titles.document_of(request.key).is_none();
                    let shows = picks || request.pointer.is_some();
                    if !reported.menu_behind && shows && shown.is_some_and(|shown| shown != request.key) {
                        pick(reported, request.key);
                    }
                    reported.menu = Some(request);
                }
                TabEvent::TornOff(torn) => reported.torn_off = Some(torn),
                // The strip's empty room is a handle the group is dragged by; a double click on it minimizes the group.
                TabEvent::EmptyDrag => reported.empty_drag = true,
                TabEvent::EmptyDouble => reported.toggle_minimized = true,
                TabEvent::Pressed(tab, number) => last_press(&mut |last| {
                    let pressed = PressedTab { tab, shows: started, minimized, number, picked: false, toggled: false };
                    press_before = last.0.replace(pressed).filter(|last| last.number + 1 == number && last.shows == started);
                }),
                // The first click already restored the group when it showed a tab from behind: the double click is done.
                TabEvent::TabDouble(key) => {
                    if press_before.is_some_and(|before| before.tab == key && before.picked && before.minimized == minimized) {
                        reported.toggle_minimized = true;
                        last_press(&mut |last| {
                            if let Some(press) = &mut last.0 {
                                press.toggled = true;
                            }
                        });
                    }
                }
                // Only the tab menu opens there: without it the empty room has none.
                TabEvent::EmptyMenu(at) => reported.empty_menu = picks.then_some(at),
                // The tab's drag records the arrangement it started on and the group's size, which only the group reads:
                // the tab row's measuring runs see no size.
                TabEvent::DragStarted => {
                    reported.drag_started = true;
                    crate::runtime::drag::amend::<PanelDrag>(ui.ctx(), |drag| {
                        drag.started = started;
                        drag.source = Some(size);
                    });
                }
            }
        }
        if let Some(caption) = self.panels.as_slice().iter().find(|panel| panel.key == self.active).and_then(|panel| panel.caption.clone()) {
            Text::new(caption).role(TypeRole::Caption).shade(Shade::Faint).show(ui);
        }
        self.show_strip(ui, cx);
    }
}

/// What the user did on a group's tab row, in the order the row reported it.
enum TabEvent {
    /// A tab was picked (a click, the wheel, the overflow menu); the last pick wins. `press` is the number of the press
    /// whose release picked it, only with [`DockGroup::tab_double_click_minimizes`].
    Picked { key: PanelKey, press: Option<u64> },
    /// A tab's close button or a middle click closed it.
    Closed(PanelKey),
    /// A context request on a tab: the group menu opens at its point.
    Menu(ContextMenuRequest<PanelKey>),
    /// A tab was dragged out of the dock's windows.
    TornOff(TornOff<PanelKey>),
    /// A drag started on the strip's empty room: the group's drag.
    EmptyDrag,
    /// A double click on the strip's empty room.
    EmptyDouble,
    /// A primary press went down on a tab, outside its close button, with the press's number
    /// ([`TakenPress::number`](crate::runtime::pointer::TakenPress::number)); only with [`DockGroup::tab_double_click_minimizes`].
    Pressed(PanelKey, u64),
    /// A double click on a panel's tab that minimizes the group ([`DockGroup::tab_double_click_minimizes`]).
    TabDouble(PanelKey),
    /// A right click on the strip's empty room, at this point.
    EmptyMenu(Pos2),
    /// A tab's drag started.
    DragStarted,
    /// A document's tab was dragged to `index` among its panel's documents.
    DocumentMoved(PanelKey, usize),
}

/// The surface a dock's strips lie on with tabs in `look`: its groups' tab strips and its columns' bars.
pub(crate) fn strip_surface(look: PanelTabLook) -> SurfaceKind {
    match look {
        PanelTabLook::Block => SurfaceKind::Canvas,
        PanelTabLook::Underline => SurfaceKind::Panel,
        _ => SurfaceKind::Background,
    }
}

/// The props of a group's tab row: the tabs and how they show, the group's size where a tab's drag starts, and the
/// outbox for what the user did.
#[derive(MemoProps)]
struct TabRow<'a, P> {
    /// The group identity, independent of the scroll owner of the memoized tab row.
    id: Id,
    /// The group's anchor panel, which names its drop spots.
    #[memo_props(hash = "a dock's panels are plain values it keys by their hash")]
    anchor: P,
    #[memo_props(hash = "its Hash is the content key taken when the titles were made")]
    panels: Titles,
    /// The marked tabs, each with the hint that says why: resolved outside the row, so the row's key follows them.
    #[memo_props(hash = "panel keys and hint texts are plain values")]
    marks: Vec<(PanelKey, Option<Arc<str>>)>,
    /// The host's script name of each keyed tab, which the tab's member node carries.
    #[memo_props(hash = "panel keys and key texts are plain values")]
    keys: Vec<(PanelKey, Arc<str>)>,
    active: PanelKey,
    closable: bool,
    wheel_selects: bool,
    /// A double click on a panel's tab asks to minimize or restore the group ([`DockGroup::tab_double_click_minimizes`]).
    double_minimizes: bool,
    /// A secondary press leaves the shown tab in front: the tab under it opens its own menu (`DockGroup::behind_menu`).
    primary_picks: bool,
    look: PanelTabLook,
    /// The strip takes key focus in this pass (`DockGroup::take_focus`): in the key, so the row runs and the strip
    /// takes it while it runs.
    take_focus: bool,
    dock: Option<Id>,
    sent: Outbox<'a, TabEvent>,
}

/// The tabs of `panels` whose toggle command marks them, as it marks the panel's rail button, with the command's hint.
fn tab_marks(ctx: &egui::Context, panels: &[PanelTitle]) -> Vec<(PanelKey, Option<Arc<str>>)> {
    panels
        .iter()
        .filter_map(|panel| {
            let resolved = commands::resolve(ctx, panel.command.clone()?);
            IconButton::shows_marker(&resolved).then(|| (panel.key, resolved.hint.clone()))
        })
        .collect()
}

/// One tab of a group's strip: a panel's, or one of a panel's documents.
struct StripTab<'t> {
    key: PanelKey,
    title: &'t Label,
    swatch: Option<Option<craft_theme::Srgba>>,
    closes: bool,
    count: Option<usize>,
    /// A document's tab: it is dragged only among its panel's documents, to change their order.
    document: bool,
}

/// The tabs of a group's strip: the panels' tabs, less that of a panel alone in its group that hides it, then every
/// panel's documents in panel order.
fn strip_tabs(panels: &[PanelTitle], closable: bool) -> Vec<StripTab<'_>> {
    let documents = panels.iter().flat_map(|panel| {
        panel.documents.iter().map(move |document| StripTab {
            key: panel.document_key(document.id),
            title: &document.label,
            swatch: document.swatch,
            closes: closable && document.closable,
            count: None,
            document: true,
        })
    });
    let alone = panels.len() == 1;
    panels
        .iter()
        .filter(|panel| !(alone && panel.hide_lone_tab))
        .map(|panel| StripTab {
            key: panel.key,
            title: &panel.title,
            swatch: panel.swatch,
            closes: closable && panel.closable,
            count: panel.count,
            document: false,
        })
        .chain(documents)
        .collect()
}

/// The tab the strip shows as selected: the shown document of the `active` panel, else that panel's own tab.
fn shown_tab(panels: &[PanelTitle], active: PanelKey) -> PanelKey {
    panels
        .iter()
        .find(|panel| panel.key == active)
        .and_then(|panel| panel.documents.iter().find(|document| document.shown).map(|document| panel.document_key(document.id)))
        .unwrap_or(active)
}

/// A group's tab strip as its run and its measure (`DockGroup::header`) both take it: panel tabs whether or not they
/// close, which shrink to their first letters, the closable ones with a close button, in the group's `look`.
fn panel_strip<'s>(env: &crate::runtime::env::Env, look: PanelTabLook) -> TabStrip<'s, PanelKey> {
    TabStrip::new(Label::from(env.words::<DockWords>().panels.as_str().to_owned())).kind(TabKind::Panel).panel_look(look)
}

/// The tab the strip shows for `key`, whose strip tab is `tab`: its title, close button, count and swatch, the mark of
/// its panel's toggle command (`marks`) with the hint, and the host's key (`keys`) on its member node.
fn strip_tab<'t>(
    key: &PanelKey,
    tab: Option<&StripTab<'_>>,
    marks: &[(PanelKey, Option<Arc<str>>)],
    keys: &[(PanelKey, Arc<str>)],
    env: &crate::runtime::env::Env,
) -> Tab<'t> {
    let title = tab.map_or_else(Label::default, |tab| tab.title.clone());
    // The panel's toggle command marks its tab as it marks the panel's rail button, with the hint to say why.
    let mark = marks.iter().find(|(marked, _)| marked == key);
    let mut shown = Tab::new(title.clone()).closable(tab.is_some_and(|tab| tab.closes)).marked(mark.is_some());
    // The tab's key goes on its member node, the node the tab source names (`DockGroupOutput::tabs`).
    if let Some((_, name)) = keys.iter().find(|(keyed, _)| keyed == key) {
        shown = shown.automation_key(name.clone());
    }
    if let Some(count) = tab.and_then(|tab| tab.count) {
        shown = shown.detail(env.format().integer(u64::try_from(count).unwrap_or(u64::MAX)));
    }
    // A data colour before the name, in the tab's icon slot; not part of its name.
    match tab.and_then(|tab| tab.swatch) {
        Some(Some(color)) => shown = shown.icon(IconSpec::swatch(color)),
        Some(None) => shown = shown.icon(IconSpec::empty_swatch()),
        None => {}
    }
    // Without the mark's hint the tab says what a click on it does (L-196).
    match mark.and_then(|(_, hint)| hint.clone()) {
        Some(hint) => shown.tooltip(hint),
        None => shown.tooltip(env.words::<DockWords>().panel_tab.fill(&[("panel", title.as_str())])),
    }
}

/// `panel`'s title in the titled header of the group with the body id `group`, as its tab at `position` among the
/// group's titles (the shown panel's first, the group's stop), keyed with the host's tab key (`keys`) and saying what a
/// click does.
fn title_tab(group: Id, panel: &PanelTitle, stop: TitleStop, position: SetPosition, keys: &[(PanelKey, Arc<str>)], words: &DockWords) -> TitleTab {
    let shown = matches!(stop, TitleStop::Shown { .. });
    let title = sub(group, ("panel title", panel.key));
    let tab = TitleTab { common: Common::new(), title, position, stop: shown, elide: false }
        .label(panel.title.clone())
        .selected(shown)
        .tooltip(words.panel_tab.fill(&[("panel", panel.title.as_str())]));
    let tab = match keys.iter().find(|(keyed, _)| *keyed == panel.key) {
        Some((_, key)) => tab.automation_key(key.clone()),
        None => tab,
    };
    match stop {
        TitleStop::Shown { id, take_focus: true } => tab.id(id).request_focus(FocusRequest::Take),
        TitleStop::Shown { id, .. } => tab.id(id),
        TitleStop::Behind => tab,
    }
}

/// Whether a title in a titled header is the group's stop.
#[derive(Clone, Copy)]
enum TitleStop {
    /// The shown panel's title: the group's stop under `id` ([`title_id`]), which takes key focus in this pass when the
    /// group does ([`DockGroup::take_focus`]).
    Shown { id: Id, take_focus: bool },
    /// The title of a panel behind it: a click picks it, and it is no stop.
    Behind,
}

/// The style of a titled header's panel title: the shown panel's ink and the other members'.
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct TitleTabStyle {
    /// Padding around the title and the least size: none.
    #[style(metrics)]
    pub metrics: Metrics,
    /// The focus ring: the shown panel's title is the keyboard stop when cycling between panels.
    #[style(focus)]
    pub focus: FocusLook,
    /// The shown panel's title: `text.normal`.
    pub shown: StyleColor,
    /// The other members' titles: `text.muted`.
    pub other: StyleColor,
}

/// A member panel's title in a titled group's header ([`DockGroup::titled`]): its name in the title type, the shown
/// panel's in the text colour and the others' muted, a tab that a click picks. The shown panel's title is the group's
/// stop, where F6 and Ctrl+F6 land; the others are no stops, and the header's drag band only drags. Shown only by
/// `DockGroup`.
#[derive(crate::contract::Component)]
#[component(unregistered)]
struct TitleTab {
    #[common]
    common: Common,
    /// The title it shows, by its group and its panel: the same one in front and behind the shown panel's title.
    title: Id,
    /// Its place among the group's titles, which it reports as a tab does.
    position: SetPosition,
    /// It is the group's stop: the shown panel's title.
    stop: bool,
    /// It cuts its title with an ellipsis where its room is short, down to its readable least: a centered heading's.
    elide: bool,
}

impl TitleTab {
    /// Cuts the title with an ellipsis where its room is short.
    fn elide(self) -> Self {
        TitleTab { elide: true, ..self }
    }

    /// The title's run: one line in the title type.
    fn run<'t>(&self, title: &'t str) -> TextRun<'t> {
        let run = TextRun::new(title).role(TypeRole::Title);
        if self.elide { run.elide() } else { run }
    }
}

struct TitleTabOutput {
    response: Response,
    double_pressed: bool,
}

impl Outcome for TitleTabOutput {
    type Value = crate::contract::NoValue;

    fn response(&self) -> &Response {
        &self.response
    }
}

impl Component for TitleTab {
    const ROLE: Role = Role::TAB;
    const PARTS: bool = false;
    const OVERLAYS: bool = false;
    type Style = TitleTabStyle;
    type Output = TitleTabOutput;

    fn style(cx: &StyleCx<'_>, _: TitleTabStyleKey) -> TitleTabStyle {
        let text = &cx.tokens.color.text;
        TitleTabStyle { metrics: Metrics::new(), focus: cx.focus_look(), shown: cx.color(text.normal), other: cx.color(text.muted) }
    }

    fn measure(&mut self, cx: &MeasureCx<'_, Self>) -> Vec2 {
        let run = self.run(cx.resolved.label);
        if self.elide && cx.proposal == Proposal::Min { cx.least(&run).size() } else { cx.layout(&run).size() }
    }

    fn sense(&self) -> Sense {
        if self.stop { Sense::CLICK | Sense::FOCUS } else { Sense::CLICK }
    }

    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        let ink = if cx.resolved.selected == Some(true) { cx.style.shown } else { cx.style.other };
        ui.draw().text(cx.content_rect, &self.run(cx.resolved.label).color(ink));
    }

    fn access(&self, access: &mut Access, _: &Cx<'_, Self>) {
        access.position(self.position);
    }

    fn finish(self, cx: Cx<'_, Self>) -> TitleTabOutput {
        // The first click on the title of a panel behind brings it to the front, where it shows under another component
        // id, so both presses are told by the title.
        TitleTabOutput { response: cx.response.clone(), double_pressed: pointer::double_pressed_on(&cx.core.ctx, self.title, cx.press()) }
    }
}

/// The square in the top start corner of `rect` that the corner mark of a hidden strip takes.
fn reveal_rect(rect: Rect, rtl: bool) -> Rect {
    let x = if rtl { rect.right() - REVEAL_SIDE } else { rect.left() };
    Rect::from_min_size(Pos2::new(x, rect.top()), Vec2::splat(REVEAL_SIDE))
}

/// The corner mark of a hidden strip: a right triangle filling the top start corner of `rect`.
fn reveal_mark(rect: Rect, rtl: bool) -> [Pos2; 3] {
    let corner = if rtl { rect.right_top() } else { rect.left_top() };
    let across = if rtl { -REVEAL_SIDE } else { REVEAL_SIDE };
    [corner, corner + Vec2::new(across, 0.0), corner + Vec2::new(0.0, REVEAL_SIDE)]
}

/// What a group's tab row shows: the strip's id, each shown tab's rect and the overflow button with its node id.
type TabRowShown = (Id, Vec<(PanelKey, Rect)>, Option<(Rect, Id)>);

/// A group's tab strip with its tab insertion spots. Returns the strip's id, the rect of each tab it shows and the
/// overflow button with its node id, which a replay returns again, moved with the row. Panel and document tabs share
/// one fit, overflow menu and keyboard order. Documents can reorder inside their panel. Only panel tabs can tear off.
fn tab_row<P: Clone + PartialEq + Debug + Hash + Send + Sync + 'static>(row: &mut TabRow<'_, P>, ui: &mut Ui) -> TabRowShown {
    let env = crate::runtime::env::Env::of(ui);
    let rtl = env.direction.is_rtl();
    let (panels, active, closable) = (row.panels.as_slice(), row.active, row.closable);
    let from = PanelKey::of(&row.anchor);
    let drags = crate::runtime::drag::started(ui.ctx());
    let tabs = strip_tabs(panels, closable);
    let source = keyed(&tabs, |tab: &StripTab<'_>| tab.key).with_text(|tab| Cow::Borrowed(tab.title.as_str()));
    let tabs = &tabs;
    let documents: Vec<PanelKey> = tabs.iter().filter(|tab| tab.document).map(|tab| tab.key).collect();
    // A press on a panel tab leaves key focus where it is, as in Photoshop: the document's keys keep working.
    let mut strip = panel_strip(&env, row.look)
        .id(strip_id(row.id))
        .keeps_focus()
        .shown(shown_tab(panels, active))
        .tear_off()
        .natural_height(true)
        // Group, column and icon drags name what they move inside the drop region; a tab drag does the same.
        .drag_preview(crate::contract::RowPreview::Named)
        .can_close(move |key: &PanelKey| tabs.iter().any(|tab| &tab.key == key && tab.closes))
        .can_drag(move |key: &PanelKey| tabs.iter().any(|tab| &tab.key == key))
        .drag_payload(move |drag: &ListDrag<PanelKey>| {
            (!documents.contains(&drag.grabbed)).then_some(PanelDrag { panel: drag.grabbed, from, source: None, fitted: None, started: None })
        });
    // A panel's document tabs reorder within that panel's documents; the dock reports the move and the host reorders its
    // spec. Panel tabs keep moving through the dock's tab spots.
    if tabs.iter().any(|tab| tab.document) {
        strip = strip
            .reorder(crate::contract::ReorderRule::new())
            .accepts(move |drag: &ListDrag<PanelKey>, _, insert| document_spot(panels, tabs, &drag.keys, insert).is_some());
    }
    if row.wheel_selects {
        strip = strip.wheel_selects();
    }
    if row.primary_picks {
        strip = strip.primary_picks(true);
    }
    // The strip takes the focus while it runs, so it runs focused and the keys of the next pass route through it.
    if row.take_focus {
        strip = strip.request_focus(FocusRequest::Take);
    }
    let marks = &row.marks;
    let keys = &row.keys;
    let strip = strip.show_items(ui, &source, &mut |key, _| strip_tab(key, tabs.iter().find(|tab| &tab.key == key), marks, keys, &env));
    // The press's own modifiers, latched ones included, as the click count compared them.
    let mut plain = false;
    if row.double_minimizes
        && let Some((key, press)) = &strip.response.pressed
        && let Some(taken) = crate::runtime::pointer::taken_press(ui.ctx(), press)
    {
        plain = !(taken.mods.shift || taken.mods.cmd || taken.mods.ctrl || taken.mods.alt);
        row.sent.send(TabEvent::Pressed(*key, taken.number));
    }
    let picked_by = strip.response.picked_by.filter(|_| row.double_minimizes);
    let press = picked_by.and_then(|press| crate::runtime::pointer::taken_press(ui.ctx(), &press)).map(|taken| taken.number);
    // A click on the shown tab picks it too: the strip keeps key focus where it was, so the pick is the host's only
    // word that the user chose the panel.
    for event in strip.response.events {
        match event {
            crate::contract::CollectionEvent::Selection { change: craft_behavior::SelectionChange::Set(keys), .. } => {
                if let Some(key) = keys.last() {
                    row.sent.send(TabEvent::Picked { key: *key, press });
                }
            }
            crate::contract::CollectionEvent::Picked { key, .. } => row.sent.send(TabEvent::Picked { key, press }),
            // The strip activates a tab on Enter as well as on the second press of a double click; only the pointer's
            // double click minimizes, so a key on a tab keeps its meaning. A document's tab is no panel's.
            crate::contract::CollectionEvent::Activate(key)
                if row.double_minimizes
                    && strip.response.activation_clicks == 2
                    && plain
                    && panels.iter().any(|panel| panel.key == key && panel.tab_double_click_minimizes) =>
            {
                row.sent.send(TabEvent::TabDouble(key));
            }
            // The collection calls all room beside its tabs empty, the overflow button and a tab that peeks out too.
            crate::contract::CollectionEvent::EmptyContextMenu { at, .. } => {
                let taken = strip.overflow.iter().map(|(rect, _)| rect).chain(strip.peek.iter().map(|(_, rect)| rect)).any(|rect| rect.contains(at));
                if !taken {
                    row.sent.send(TabEvent::EmptyMenu(at));
                }
            }
            crate::contract::CollectionEvent::Reorder(edit) => {
                let done = matches!(edit, craft_behavior::EditEvent::Set { .. } | craft_behavior::EditEvent::Commit { .. });
                if let (Some(moved), true) = (edit.value(), done) {
                    // `to` counts the strip's tabs left once the moved one is out; the panel's documents start where
                    // they started, as the moved one was among them.
                    if let Some((start, _)) = document_spot(panels, tabs, &moved.keys, moved.to) {
                        row.sent.send(TabEvent::DocumentMoved(moved.key, moved.to.saturating_sub(start)));
                    }
                }
            }
            _ => {}
        }
    }
    if let Some(dock) = row.dock {
        register_insertions(ui.ctx(), dock, &row.anchor, panels, &strip.tab_rects, rtl);
    }
    if crate::runtime::drag::started(ui.ctx()) != drags && crate::runtime::drag::active::<PanelDrag>(ui.ctx()).is_some_and(|drag| drag.from == from) {
        row.sent.send(TabEvent::DragStarted);
    }
    if let Some(key) = strip.picked {
        row.sent.send(TabEvent::Picked { key, press: None });
    }
    for key in strip.closed {
        row.sent.send(TabEvent::Closed(key));
    }
    if let Some(request) = strip.menu {
        row.sent.send(TabEvent::Menu(request));
    }
    let is_panel = |key: &PanelKey| panels.iter().any(|panel| &panel.key == key);
    if let Some(mut torn) = strip.torn_off
        && is_panel(&torn.grabbed)
    {
        torn.keys.retain(is_panel);
        row.sent.send(TabEvent::TornOff(torn));
    }
    if strip.empty_drag {
        row.sent.send(TabEvent::EmptyDrag);
    }
    if strip.empty_double {
        row.sent.send(TabEvent::EmptyDouble);
    }
    (strip.response.response.id, strip.tab_rects, strip.overflow)
}

/// Where a drag of `keys` may land at strip position `insert`: only one panel's document tabs move, and only among
/// that panel's documents. The panel's first document's place in the strip, and its number of documents.
fn document_spot(panels: &[PanelTitle], tabs: &[StripTab<'_>], keys: &[PanelKey], insert: usize) -> Option<(usize, usize)> {
    let first = keys.first()?;
    let owner = panels.iter().find(|panel| panel.documents.iter().any(|document| panel.document_key(document.id) == *first))?;
    let own: Vec<PanelKey> = owner.documents.iter().map(|document| owner.document_key(document.id)).collect();
    if !keys.iter().all(|key| own.contains(key)) {
        return None;
    }
    let start = tabs.iter().position(|tab| own.contains(&tab.key))?;
    (start..=start + own.len()).contains(&insert).then_some((start, own.len()))
}

/// Registers the tab insertion spots of a group: the half of each shown tab nearer the start edge inserts before
/// it, the other half after it, and each spot's mark is the line at the boundary it inserts at.
fn register_insertions<P: Clone + PartialEq + Debug + Hash + Send + Sync + 'static>(
    ctx: &egui::Context,
    dock: Id,
    anchor: &P,
    panels: &[PanelTitle],
    tab_rects: &[(PanelKey, Rect)],
    rtl: bool,
) {
    for (key, tab) in tab_rects {
        let Some(at) = panels.iter().position(|panel| panel.key == *key) else { continue };
        let middle = tab.center().x;
        let (near, far) = if rtl {
            (Rect::from_min_max(Pos2::new(middle, tab.top()), tab.max), Rect::from_min_max(tab.min, Pos2::new(middle, tab.bottom())))
        } else {
            (Rect::from_min_max(tab.min, Pos2::new(middle, tab.bottom())), Rect::from_min_max(Pos2::new(middle, tab.top()), tab.max))
        };
        let (start, end) = if rtl { (tab.right(), tab.left()) } else { (tab.left(), tab.right()) };
        let boundary = |x: f32| Rect::from_min_max(Pos2::new(x, tab.top()), Pos2::new(x, tab.bottom()));
        DockTargets::<P>::register_in(ctx, dock, DockSpot::tab(anchor.clone(), at), near, boundary(start));
        DockTargets::<P>::register_in(ctx, dock, DockSpot::tab(anchor.clone(), at + 1), far, boundary(end));
    }
}
