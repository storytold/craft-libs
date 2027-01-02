//! `DockConfig`: how a dock behaves, apart from how it looks (the dock's `ComponentStyle`) and what it says
//! (`DockWords`).

use super::{ColumnCards, IconicMode};
use crate::buttons::ActiveLook;
use crate::style::GlyphRole;
use crate::tabs::PanelTabLook;
use craft_behavior::{DockSide, IconId};

/// A set of the sides of the layout's outer edge or of a group.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct DockSides {
    /// Before the layout or group along the reading direction.
    pub start: bool,
    /// After it along the reading direction.
    pub end: bool,
    /// Above it.
    pub top: bool,
    /// Below it.
    pub bottom: bool,
}

impl DockSides {
    /// All four sides.
    pub const ALL: DockSides = DockSides { start: true, end: true, top: true, bottom: true };
    /// No side.
    pub const NONE: DockSides = DockSides { start: false, end: false, top: false, bottom: false };

    /// Whether `side` is in the set; never `DockSide::Center`.
    pub const fn contains(self, side: DockSide) -> bool {
        match side {
            DockSide::Start => self.start,
            DockSide::End => self.end,
            DockSide::Top => self.top,
            DockSide::Bottom => self.bottom,
            _ => false,
        }
    }
}

/// How a dock marks where a dragged panel would land ([`DockConfig::drop_marks`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum DropMarks {
    /// The area the panel takes, washed and outlined. A drop between two things (two groups of a column, two columns, a dock
    /// and the canvas, the canvas and the row under it) marks the line it goes in at instead, with the panel's name at the
    /// line. With [`DockConfig::side_edge_zones`] no drop marks a line in place of the area: over a group the group's drop
    /// zones show, the one that takes the drop filled, and elsewhere the area.
    #[default]
    Regions,
    /// A line along the edge the panel docks at, as long as the column or row it makes. A tab join marks a frame around
    /// the group and tints its tab strip. A float has no mark. The panel's name shows where it does with `Regions`.
    /// A join of a group of icons, which has no tab strip, marks its area as `Regions` does.
    Lines,
}

/// How a dock behaves. The sizes of its drop bands and zones are `DockSizes`; the
/// look is the dock's style; the words are `DockWords`.
///
/// Two look options are root environment values an app sets once (`RootEnv::values`) rather than fields here, because the
/// dock's styles read them: [`IconGroupSeparator`](super::IconGroupSeparator) and [`DockGripMarks`](super::DockGripMarks),
/// the way an app hides the grip marks.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct DockConfig {
    /// The picture-frame profile: a group of the docked tree has deep side zones on all four sides
    /// ([`ZoneRule::Frame`](super::ZoneRule::Frame)) and the outer edge band also runs along the start and end edges, where
    /// a drop adds a full-height column. Off: the zones are narrow bands ([`ZoneRule::Row`](super::ZoneRule::Row)), and
    /// only the top and bottom edges add a full-width row.
    pub side_edge_zones: bool,
    /// Which sides of the layout's outer edge, and of a group that takes no tabs (a canvas) without
    /// `new_dock_zones`, take a drop. With `new_dock_zones` a canvas body takes no drop, and without
    /// `side_edge_zones` the outer start and end edges are for docks, so only top and bottom apply there. A
    /// dock-column app whose palettes dock only at the start and end sets `DockSides::NONE` with `new_dock_zones`
    /// on. Not used with `side_edge_zones`. Groups that take tabs keep all four sides.
    pub drop_edges: DockSides,
    /// The docking profile: the docked area's start and end edges, where no dock is yet, take a drop as a new dock.
    /// Without `side_edge_zones`, the body of a frame or floating group that takes no tabs takes no drop: a
    /// release there floats as over no target.
    pub new_dock_zones: bool,
    /// The panel menu starts with a Tab Group submenu of the tabs of the panel's group, the active one checked, and a
    /// separator; picking a tab makes it the group's active panel.
    pub tab_group_item: bool,
    /// Group menu item Close Other Panels in Group.
    pub close_others_item: bool,
    /// Group menu item Maximize Frame / Restore Frame Size, for groups of the split tree.
    pub maximize_item: bool,
    /// A drag released where no drop spot takes it floats what it carries over a canvas, over room no panel fills and
    /// outside the dock's room; over panels, floating windows and the boundaries between panels it leaves the unit where it
    /// is. Off: such a release leaves it everywhere in the window; only Ctrl/Cmd held at the release or a release outside
    /// the window floats.
    pub float_on_empty_drop: bool,
    /// How the dock marks where a dragged panel would land.
    pub drop_marks: DropMarks,
    /// Dragging a floating window's title bar onto a drop target docks the whole window there. Off: the title bar
    /// only moves the window; tabs and drag bars dock, and so does a window that took over a panel's drag
    /// (`DockArea::continue_move`).
    pub title_bar_docks: bool,
    /// A double click on a floating single-panel window's titled header runs Dock Panel when
    /// available. A double click on the shown docked panel's title runs Float Panel. The arrow
    /// keeps its normal collapse or expand action.
    pub title_double_docks: bool,
    /// Shows the built-in Close items in tab and group menus for closable panels. A host that draws its own Close
    /// items turns this off.
    pub close_menu_items: bool,
    /// Shows a close action on the title bar of a floating window whose panels are all closable.
    pub close_button: bool,
    /// A floating window's title row is a bare grip (no menu, float or close action, no column arrow): a quick-action
    /// strip's look.
    pub floating_grip: bool,
    /// The surfaces inside a floating window keep to its rounded corners, and its edge shows over them along its
    /// sides ([`FloatingGroup::rounded_body`](super::FloatingGroup)): a floating tool rail reads as one rounded piece.
    /// Off: the panels and rails inside paint their own square surfaces to the window's edge.
    pub floating_rounded_body: bool,
    /// Which docked columns show as cards on the dock's `surface.background` ([`ColumnCards`]), each
    /// painted `surface.panel` with `shape.radius.surface` corners and no frame, inset by `space.gap.stack` on its top
    /// and bottom and, for the column at the window edge, on its outer side; each further column stands
    /// `space.gap.tight` from its outer neighbour's card. A column is wider by its inset, so it keeps its content's
    /// width (a tool rail its steps); its dividers, drop bands and edge handle stay on its outer rect. Off: a column
    /// fills its cell.
    pub column_cards: ColumnCards,
    /// Docks stand flush against the node beside them, with no gap, and their columns collapsed to icons show the
    /// `line.border` frame expanded columns show, so one rule parts a dock from the canvas; the flyouts of those columns
    /// stand square on the panel surface with that frame and no shadow ([`Flyout::docked`](super::Flyout::docked)):
    /// VectorCraft 0.24's dock.
    /// Off: a `size.pane.gap` gap of the window's background parts them.
    pub flush_docks: bool,
    /// A transient side reveal draws over the body while leaving its original dock allocation in place.
    /// During Shift+Tab, the host's `HidePanels::Except` identifies the panels visible before the reveal.
    pub overlay_edge_reveals: bool,
    /// The docks at the start and end edges lie over the canvas, which keeps the whole room, instead of beside it: a
    /// full-screen mode that keeps its panels. In body-only mode they always do.
    pub docks_over_canvas: bool,
    /// Shows a close button on the tabs of closable panels in docked and floating groups, where a middle click also
    /// closes them, for tabs that act as documents. Off: panels close from their menu. Accordion headers and iconic
    /// columns never show it.
    pub tab_close_buttons: bool,
    /// A group's header shows the shown panel's title, its count and a close button in place of a tab strip, as a
    /// single titled panel does; the panels are shown from a rail or a menu instead. Closing follows
    /// `tab_close_buttons`.
    pub titled_headers: bool,
    /// Centers the title and moves Close to the trailing slot of a titled group header.
    pub centered_titled_headers: bool,
    /// The wheel over a tab strip shows the next or previous panel, one per wheel notch.
    pub wheel_selects_tabs: bool,
    /// A plain double click on a panel's tab minimizes its group to its tab row, or restores a minimized group, in dock
    /// columns, their flyouts and floating windows, as one on the strip's empty room does; an accordion section opens or
    /// closes. A flyout keeps showing the body: there the group is minimized or restored in the layout, which shows once
    /// its column is expanded. In the docked tree a row under the canvas with another row below it minimizes, and no other tab group of
    /// the tree does. The second press acts as it goes down, so a double press that turns into a drag also drags the
    /// tab, as on the empty room. The first click shows the tab as any click does. Any other press between the two
    /// clicks, of any button and in any of the app's windows, makes them two single clicks, and so does another
    /// workspace replacing the shown one between them ([`Workspace::replace`](craft_behavior::dock::Workspace::replace)).
    /// A panel turns it off for its own tab with [`PanelSpec::tab_double_click_minimizes`](super::PanelSpec);
    /// a document's tab, Enter on a tab and a title in a titled header ([`titled_headers`](Self::titled_headers)) never
    /// minimize. Off: a double click on a tab only shows it.
    pub tab_double_click_minimizes: bool,
    /// A tab group's panel menu and tab menu offer Hide Tabs, which hides the group's tab strip and gives its room to
    /// the shown panel. A mark in the group's corner shows the strip again, by a click or from the keyboard, and so does
    /// the command (`DockCommands::HideTabs`) from a shortcut or the palette. Off by default.
    pub hide_tabs_item: bool,
    /// A locked workspace holds its sizes too. Lock Workspace
    /// ([`WorkspaceCommands::Lock`](super::WorkspaceCommands::Lock)) refuses moves and closes; with this on, the dividers
    /// between groups and accordion sections, the inner edges of dock columns, the edges of flyouts and the edges of
    /// floating windows inside the main window also stay where they are, for the pointer, the keyboard and assistive
    /// technology. A floating window that is an OS window of its own still resizes. The panels keep working. Off by
    /// default: a locked workspace still resizes.
    pub lock_holds_sizes: bool,
    /// The look of the groups' panel tabs: the shown tab on the panel surface ([`PanelTabLook::Plain`]), on a
    /// filled rounded pill ([`PanelTabLook::Pill`]), on that pill with an upper-case caption label
    /// ([`PanelTabLook::PillCaption`]), a square filled block on a canvas strip ([`PanelTabLook::Block`]), or an
    /// underlined label on a panel-surface strip ([`PanelTabLook::Underline`]).
    pub tab_look: PanelTabLook,
    /// A floating window opens in an OS window of its own where the window host opens OS windows and reports where
    /// they are on the desktop (not on Wayland) and its panels allow it (`PanelSpec::allow_native`). Elsewhere, and
    /// with this off, it shows in the app window. A window that takes over a held press (`DockArea::continue_move`)
    /// opens its OS window once that press ends. With this off, the layout keeps each window's rect from the float
    /// area's top-left corner rather than in the viewport, so one workspace shows alike in areas at different places
    /// (two previews of one app side by side).
    pub native_windows: bool,
    /// Docked groups' menus get Minimize and Move Group Up and Down. Minimize in a flyout leaves its body showing and
    /// takes effect once the column is expanded.
    pub group_order_items: bool,
    /// Right-clicking a docked or floating group's tab opens a tab menu of its own instead of the group's panel menu: the
    /// Close rows `close_menu_items` shows, the Minimize row `group_order_items` shows, the Hide Tabs row
    /// `hide_tabs_item` shows, a separator, and the column's
    /// Collapse to Icons and Auto-Collapse Iconic Panels rows, with the host's [`tab_rows`] rows after them.
    /// A tab group in a row under the canvas gets the same menu without Collapse to Icons.
    /// A right click on the empty room of the group's tab row, right of the last tab, opens the shown tab's menu.
    /// The menu of a collapsed column's icon, docked or in a floating window, gets the host's `tab_rows` rows after its
    /// own too, and so does the menu of a docked column's bar where the column collapses, its first row then named as
    /// in the tab menu. The panel menu button keeps the full menu either way; accordion sections and the shown tab of
    /// an iconic flyout keep the panel menu on a right click. A tab behind the shown one gets the tab menu without the
    /// rows that change the whole group's strip, Minimize and Hide Tabs, and in a flyout without Collapse to Icons.
    ///
    /// [`tab_rows`]: crate::docking::DockPanels::tab_rows
    pub tab_context_menu: bool,
    /// Every group shows its panel menu button, whose menu holds the dock's own rows when the shown panel has none of
    /// its own (`DockPanels::panel_rows`); a group whose menu would have no rows at all shows none. Off: only a group
    /// whose shown panel has rows of its own shows the button.
    pub panel_menu_always: bool,
    /// The panel menu button's icon: `more` (the default), or `menu` for the three-line mark.
    pub panel_menu_icon: IconId,
    /// The size of the panel menu button's glyph: the control's glyph (`GlyphRole::Control`, the default), or
    /// `GlyphRole::Tool` for the icon size, as FilmCraft's three-line mark stood beside its tabs.
    pub panel_menu_glyphs: GlyphRole,
    /// What the icons of a docked column collapsed to icons open: flyouts, or with [`IconicMode::Rail`] the column
    /// itself, whose icons then stay beside it while it is expanded. Floating windows' icons open flyouts.
    pub iconic_mode: IconicMode,
    /// The current group, the one showing the panel the host's commands act on (`DockArea::current_panel`, else the
    /// group that last held key focus), shows a `line.focus` rule across the top of its body, under its tab row and
    /// over the panel's own content.
    pub current_outline: bool,
    /// A pointer that opens an iconic column's flyout leaves the key focus where it was, on the icon, so the flyout
    /// stands beside what the user works on; the keyboard still opens it with the focus in it
    /// ([`Flyout::pointer_keeps_focus`](super::Flyout::pointer_keeps_focus)). Off: every opening focuses the first
    /// control of the flyout's panel.
    pub flyout_pointer_keeps_focus: bool,
    /// The header of an iconic column's flyout shows a Float button before the panel menu button, when the shown panel
    /// may move and float and the host does not hold its Float command
    /// ([`DockPanels::dock_command_enabled`](super::DockPanels::dock_command_enabled)); a press floats the panel in a
    /// window where the flyout stood and closes the flyout. Off: the flyout's header has no Float button.
    pub flyout_float_button: bool,
    /// The header of a docked iconic column's flyout shows a double arrow before the panel menu button, pointing to the
    /// column; a press closes the flyout and focuses the icon of the panel it showed. The layout does not change, so it
    /// works while the dock is locked. With the panel menu at the header's start, the arrow stands at its end. Off: the
    /// flyout's header has no such button. A floating window's flyouts and a group the host draws
    /// ([`DockPanels::group_view`](super::DockPanels::group_view)) never show it.
    pub flyout_collapse_button: bool,
    /// Where a panel menu lists the dock's own rows: after the host's rows ([`DockMenuOrder::HostFirst`]), or before
    /// them, closing first ([`DockMenuOrder::DockFirst`]).
    pub menu_order: DockMenuOrder,
    /// How a docked column's icon shows that its panel is open, when it is not the active look around the dock:
    /// [`ActiveLook::Inverted`] marks it by lightness rather than by a tint. `None` keeps the dock's own look (the
    /// active look around it, or [`ActiveLook::Control`] beside [`PanelTabLook::Block`] tabs). The panels' own
    /// controls keep the look around the dock.
    pub rail_active_look: Option<ActiveLook>,
}

/// Where a group's panel menu lists the dock's rows (Close, Float, Move, Maximize) against the host's own rows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum DockMenuOrder {
    /// The host's rows, a separator, then the dock's rows, floating first.
    #[default]
    HostFirst,
    /// The dock's rows, closing first, then floating and maximizing, a separator, then the host's rows: FilmCraft's
    /// panel menus. A host row keyed `close` or `closeOthers` ([`PanelRow::keyed`](crate::menu::PanelRow::keyed)) is
    /// listed with the closing rows, so a panel that closes its document in place of itself keeps them first.
    DockFirst,
}

impl Default for DockConfig {
    fn default() -> Self {
        DockConfig {
            side_edge_zones: false,
            drop_edges: DockSides::ALL,
            new_dock_zones: true,
            tab_group_item: false,
            close_others_item: false,
            maximize_item: false,
            float_on_empty_drop: true,
            drop_marks: DropMarks::Regions,
            title_bar_docks: true,
            title_double_docks: false,
            close_menu_items: true,
            close_button: true,
            floating_grip: false,
            floating_rounded_body: false,
            column_cards: ColumnCards::None,
            flush_docks: false,
            overlay_edge_reveals: false,
            docks_over_canvas: false,
            tab_close_buttons: false,
            titled_headers: false,
            centered_titled_headers: false,
            wheel_selects_tabs: false,
            tab_double_click_minimizes: false,
            hide_tabs_item: false,
            lock_holds_sizes: false,
            tab_look: PanelTabLook::Plain,
            native_windows: true,
            group_order_items: false,
            tab_context_menu: false,
            panel_menu_always: false,
            panel_menu_icon: IconId::new("more"),
            panel_menu_glyphs: GlyphRole::Control,
            iconic_mode: IconicMode::Flyouts,
            current_outline: false,
            flyout_pointer_keeps_focus: false,
            flyout_float_button: false,
            flyout_collapse_button: false,
            menu_order: DockMenuOrder::HostFirst,
            rail_active_look: None,
        }
    }
}

impl DockConfig {
    /// What the icons of docked iconic columns open.
    #[must_use]
    pub fn iconic_mode(mut self, mode: IconicMode) -> Self {
        self.iconic_mode = mode;
        self
    }

    /// Where panel menus list the dock's rows ([`menu_order`](Self::menu_order)).
    #[must_use]
    pub fn menu_order(mut self, order: DockMenuOrder) -> Self {
        self.menu_order = order;
        self
    }

    /// The current group's outline on or off ([`current_outline`](Self::current_outline)).
    #[must_use]
    pub fn current_outline(mut self, on: bool) -> Self {
        self.current_outline = on;
        self
    }

    /// The Minimize and Move Group Up and Down items of docked groups' menus on or off.
    #[must_use]
    pub fn group_order_items(mut self, on: bool) -> Self {
        self.group_order_items = on;
        self
    }

    /// The tab menu of docked and floating groups, and of the tabs behind the shown one in a flyout, on or off
    /// ([`tab_context_menu`](Self::tab_context_menu)).
    #[must_use]
    pub fn tab_context_menu(mut self, on: bool) -> Self {
        self.tab_context_menu = on;
        self
    }

    /// The panel menu button on every group on or off ([`panel_menu_always`](Self::panel_menu_always)).
    #[must_use]
    pub fn panel_menu_always(mut self, on: bool) -> Self {
        self.panel_menu_always = on;
        self
    }

    /// The panel menu button's icon ([`panel_menu_icon`](Self::panel_menu_icon)).
    #[must_use]
    pub fn panel_menu_icon(mut self, icon: IconId) -> Self {
        self.panel_menu_icon = icon;
        self
    }

    /// Transient side reveals cover the body without taking new layout space.
    #[must_use]
    pub fn overlay_edge_reveals(mut self, on: bool) -> Self {
        self.overlay_edge_reveals = on;
        self
    }

    /// The start and end docks over the canvas or beside it ([`docks_over_canvas`](Self::docks_over_canvas)).
    #[must_use]
    pub fn docks_over_canvas(mut self, on: bool) -> Self {
        self.docks_over_canvas = on;
        self
    }

    /// The size of the panel menu button's glyph ([`panel_menu_glyphs`](Self::panel_menu_glyphs)).
    #[must_use]
    pub fn panel_menu_glyphs(mut self, glyphs: GlyphRole) -> Self {
        self.panel_menu_glyphs = glyphs;
        self
    }

    /// The picture-frame profile on or off.
    #[must_use]
    pub fn side_edge_zones(mut self, on: bool) -> Self {
        self.side_edge_zones = on;
        self
    }

    /// The sides of the outer edge that take a drop.
    #[must_use]
    pub fn drop_edges(mut self, sides: DockSides) -> Self {
        self.drop_edges = sides;
        self
    }

    /// New docks at the start and end edges on or off.
    #[must_use]
    pub fn new_dock_zones(mut self, on: bool) -> Self {
        self.new_dock_zones = on;
        self
    }

    /// The Tab Group submenu at the top of the panel menu on or off.
    #[must_use]
    pub fn tab_group_item(mut self, on: bool) -> Self {
        self.tab_group_item = on;
        self
    }

    /// The Close Other Panels in Group item on or off.
    #[must_use]
    pub fn close_others_item(mut self, on: bool) -> Self {
        self.close_others_item = on;
        self
    }

    /// The Maximize Frame item on or off.
    #[must_use]
    pub fn maximize_item(mut self, on: bool) -> Self {
        self.maximize_item = on;
        self
    }

    /// Whether a release over no target floats.
    #[must_use]
    pub fn float_on_empty_drop(mut self, on: bool) -> Self {
        self.float_on_empty_drop = on;
        self
    }

    /// How the dock marks where a dragged panel would land.
    #[must_use]
    pub fn drop_marks(mut self, marks: DropMarks) -> Self {
        self.drop_marks = marks;
        self
    }

    /// Whether a floating window's title bar docks it.
    #[must_use]
    pub fn title_bar_docks(mut self, on: bool) -> Self {
        self.title_bar_docks = on;
        self
    }

    /// Whether a double click on a [titled header](Self::titled_headers) docks or floats the panel.
    #[must_use]
    pub fn title_double_docks(mut self, on: bool) -> Self {
        self.title_double_docks = on;
        self
    }

    /// The built-in Close items on or off.
    #[must_use]
    pub fn close_menu_items(mut self, on: bool) -> Self {
        self.close_menu_items = on;
        self
    }

    /// The close action on floating windows on or off.
    #[must_use]
    pub fn close_button(mut self, on: bool) -> Self {
        self.close_button = on;
        self
    }

    /// A floating window's title row as a bare grip on or off.
    #[must_use]
    pub fn floating_grip(mut self, on: bool) -> Self {
        self.floating_grip = on;
        self
    }

    /// A floating window's body keeping to its rounded corners on or off ([`floating_rounded_body`](Self::floating_rounded_body)).
    #[must_use]
    pub fn floating_rounded_body(mut self, on: bool) -> Self {
        self.floating_rounded_body = on;
        self
    }

    /// Which docked columns show as cards ([`column_cards`](Self::column_cards)).
    #[must_use]
    pub fn column_cards(mut self, cards: ColumnCards) -> Self {
        self.column_cards = cards;
        self
    }

    /// How a docked column's icon shows its open panel ([`rail_active_look`](Self::rail_active_look)).
    #[must_use]
    pub fn rail_active_look(mut self, look: ActiveLook) -> Self {
        self.rail_active_look = Some(look);
        self
    }

    /// The look of the groups' panel tabs ([`tab_look`](Self::tab_look)).
    #[must_use]
    pub fn tab_look(mut self, look: PanelTabLook) -> Self {
        self.tab_look = look;
        self
    }

    /// Flush docks on or off ([`flush_docks`](Self::flush_docks)).
    #[must_use]
    pub fn flush_docks(mut self, on: bool) -> Self {
        self.flush_docks = on;
        self
    }

    /// Close buttons on tabs on or off.
    #[must_use]
    pub fn tab_close_buttons(mut self, on: bool) -> Self {
        self.tab_close_buttons = on;
        self
    }

    /// Titled group headers on or off.
    #[must_use]
    pub fn titled_headers(mut self, on: bool) -> Self {
        self.titled_headers = on;
        self
    }

    /// Centers the title of a group when titled headers are enabled.
    #[must_use]
    pub fn centered_titled_headers(mut self, on: bool) -> Self {
        self.centered_titled_headers = on;
        self
    }

    /// See [`DockConfig::wheel_selects_tabs`].
    #[must_use]
    pub fn wheel_selects_tabs(mut self, on: bool) -> Self {
        self.wheel_selects_tabs = on;
        self
    }

    /// See [`DockConfig::tab_double_click_minimizes`].
    #[must_use]
    pub fn tab_double_click_minimizes(mut self, on: bool) -> Self {
        self.tab_double_click_minimizes = on;
        self
    }

    /// Whether a pointer that opens a flyout keeps the key focus where it was
    /// ([`flyout_pointer_keeps_focus`](Self::flyout_pointer_keeps_focus)).
    #[must_use]
    pub fn flyout_pointer_keeps_focus(mut self, on: bool) -> Self {
        self.flyout_pointer_keeps_focus = on;
        self
    }

    /// The Float button in iconic flyouts' headers on or off ([`flyout_float_button`](Self::flyout_float_button)).
    #[must_use]
    pub fn flyout_float_button(mut self, on: bool) -> Self {
        self.flyout_float_button = on;
        self
    }

    /// The double arrow in docked iconic flyouts' headers on or off
    /// ([`flyout_collapse_button`](Self::flyout_collapse_button)).
    #[must_use]
    pub fn flyout_collapse_button(mut self, on: bool) -> Self {
        self.flyout_collapse_button = on;
        self
    }

    /// The Hide Tabs item of tab groups' menus on or off ([`hide_tabs_item`](Self::hide_tabs_item)).
    #[must_use]
    pub fn hide_tabs_item(mut self, on: bool) -> Self {
        self.hide_tabs_item = on;
        self
    }

    /// Whether a locked workspace holds its sizes too ([`lock_holds_sizes`](Self::lock_holds_sizes)).
    #[must_use]
    pub fn lock_holds_sizes(mut self, on: bool) -> Self {
        self.lock_holds_sizes = on;
        self
    }

    /// Native floating windows on or off.
    #[must_use]
    pub fn native_windows(mut self, on: bool) -> Self {
        self.native_windows = on;
        self
    }

    /// Whether a drop at the layout's outer edge on `side` makes a frame there: where `drop_edges` allows it, but at the
    /// start and end not in a dock-column app, whose edges there take docks (`new_dock_zones` without `side_edge_zones`).
    pub fn takes_frame_at(&self, side: DockSide) -> bool {
        let docks = self.new_dock_zones && !self.side_edge_zones && matches!(side, DockSide::Start | DockSide::End);
        self.drop_edges.contains(side) && !docks
    }

    /// The sides of a group that takes no tabs that take a drop beside it: all four with `side_edge_zones`, else
    /// `drop_edges`.
    pub fn drop_sides(&self) -> DockSides {
        if self.side_edge_zones { DockSides::ALL } else { self.drop_edges }
    }
}
