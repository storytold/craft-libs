# Docking

Docking has three layers:

| Layer | Holds |
| --- | --- |
| `craft_behavior::dock` (craft-behavior) | The model: `Workspace`, `Layout`, `Node`, `Action`, `Permissions`, `WorkspaceSet`. No egui; this is the saved data. |
| `craft_ui::docking` (craft-ui-panels) | The parts: `SplitArea`, `DockGroup`, `DockColumn`, `IconicColumn`, `Flyout`, `FloatingGroup`, `DockRoot`, `Splitter`; drop resolution; the dock commands. |
| `craft_ui::patterns::dock` (craft-ui-patterns) | The patterns an app shows: `DockArea` over a workspace, `PaneArea` for task panes, `WorkspaceSwitcher`. |

An app with dockable panels shows a `DockArea`. The parts are for patterns that need one piece, such as a two-body split.

## Model

A `Workspace` is a saved arrangement: its `layout()` and the `hidden()` panels with the place each one goes back to. Its fields are private; it changes only through its methods. A `Layout` is a docked tree (`root: Option<Node<P>>`) plus floating windows (`floating: Vec<Floating<P>>`). `P` is the app's panel key. Every panel occurs once.

`Node` has four forms:

- `Split`: two children along an `Axis`, sized by a `SplitSize`.
- `Tabs`: a group of panels with one active tab.
- `Stack`: an accordion; each `StackEntry` keeps its open state and height when other panels move.
- `Dock`: the dock on one window edge (`DockEdge`), with its `Column`s from the edge inwards. At most one per side.

A floating window is one `Column` that floats: its groups stacked top to bottom, nothing beside them. Every column, docked or floating, collapses to icons (`Column::iconic`, `Action::SetIconic`) on its own.

The tree is in reading order: a split's first child is its start (or top) child. Under right-to-left the renderer maps rects with `Flow::to_physical`.

Edits are `Action`s: `Move`, `Float`, `Close`, `Activate`, `Open`, `OpenAt`, `MoveFloating`, `ResizeSplit`, `SetIconic` and the rest. `Workspace::apply` and `Workspace::apply_all` apply them against each panel's `Permissions` and the lock, and refuse what the rules forbid with a `DockError`. `Permissions::ALL` allows everything. `Permissions::PROTECTED` is a document canvas: it stays docked and open, and takes neither tabs nor side splits.

To load a saved workspace:

1. Deserialize it (`Workspace` implements `serde`).
2. Check it with `Workspace::validate`. Keep a file that fails, or that comes from a newer `Workspace::VERSION`, on disk; do not overwrite it.
3. Call `Workspace::reconcile` with the panels the app registers now and a default workspace.

`WorkspaceSet` holds the app's named workspaces (built-in and saved), the current one and Lock Workspace. Its `WorkspaceEdits` (set with `WorkspaceSet::edits`) says how long a workspace keeps its edits: `Kept` (the default) keeps each workspace's edits when it is left, until Reset or Delete; `UntilSaved` keeps only the current workspace's edit and drops it when the workspace is left. `save_changes` saves the live layout as the current workspace's layout: a saved workspace takes it, and a built-in gets an override (`WorkspaceSet::overrides`, stored with the set) that Reset returns to before its code layout. `restore_original(id, live)` drops a built-in's override, and shows its code layout in `live` when it is the current workspace. `rename` renames a saved workspace and keeps its id; a built-in keeps its name (`WorkspaceError::BuiltinKeepsName`). `delete(id, live)` deletes a saved workspace; deleting the current one first makes the first built-in current and shows its layout in `live`.

## DockArea

```rust
let mut panels = Panels { document: &mut state.document };
let mut area = DockArea::new("Dock", Bind::bound(&mut state.workspace), &state.specs, &mut panels, DockConfig::default());
if let Some(panel) = state.maximized {
    area = area.maximized(panel);
}
for event in area.show(ui).events {
    if let DockEvent::ToggleMaximize { panel, .. } = event {
        state.maximized = if state.maximized == Some(panel) { None } else { Some(panel) };
    }
}
```

The host holds the workspace as an `Arc<Workspace<P>>` (`state.workspace`): a pass shares it instead of cloning it, and an edit writes a new one (`Arc::make_mut`). Keep that one `Arc` across frames and clone the `Arc`, not the workspace: a new workspace value is a new revision, so a host that wraps a fresh copy each frame makes the area read every spec each frame.

The host keeps its panels' specs in a plain-data model that implements `PanelSpecs<P>`, held in a `Tracked` (`state.specs`):

| Method | Does |
| --- | --- |
| `spec` | The panel's `PanelSpec`: label, icon, `SizeLimits`, `DockHeights`, `FlyoutHeight`, float size, `allow_native`, `window_kind`, `canvas`, `grid`, `host_body`, `count`, `caption`, `swatch` (a data colour before the tab's name; `Some(None)` is the theme's empty swatch) and `documents`. |
| `permissions` | The panel's `Permissions` (default `ALL`). |

A panel's `documents` (`PanelDocument`: id, label, swatch, `closable`, `shown`) are tabs of its group's strip after the panel tabs, whichever panel the group shows: one fit and one overflow menu for both. The tab of the shown panel's `shown` document is the selected tab. A pick reports `DockEvent::DocumentPicked` and activates the panel; a close button or middle click reports `DockEvent::DocumentClosed`. The host opens, shows and closes documents by editing the spec. Document tabs do not drag and take no tab drop.

The area reads them only when the model's revision, the workspace's revision or the lock changes (`runtime::derived`), and keeps what it read otherwise, so an idle pass reads no spec. A host changes a label or a limit by editing the model. A spec reads no style: a tool rail's grid is `DockGrid::rail(cells)`, which the dock sizes from its own tokens.

The host implements `DockPanels<P>` for the views:

| Method | Does |
| --- | --- |
| `body` | Shows the panel's body in the group's body, which the group insets by the panel padding (`Pad::Regular`). The group is the body's panel, so the body adds no `Panel` or padding of its own. A document panel's body (`WindowKind::Document`) is shown edge to edge. |
| `group_view` | Takes a whole group in place of its tab strip and body, in a `Ui` held to the group's rect; a canvas group draws its document here. Default `None`. |
| `group_header` | The host's controls in a group header, before the tab strip, or after it with `header_place` returning `HeaderPlace::end(share)`. In a crowded header the items keep at most `share` of the line, and never less than one control (`size.control.md`). Beside a tab strip, a drag from the empty part of their room moves the group. |
| `panel_rows` | The host's rows of a panel's menu, before the dock's own. |

A body lays out with the group's spacing, which framework components expect. A panel whose body is the app's own egui code sets `PanelSpec::host_body()`: the dock then hands its `body`, `footer`, `group_header`, `rail_footer` and, while it is the panel its group shows, its group's `group_view` a `Ui` with the style of the `Ui` the area was shown in, so that code lays out as it does outside the dock. Its body also keeps the app's background and room: the dock fills the body with that style's panel fill (`Visuals::panel_fill`) and gives it no body padding, and a press on the body is the app's, so it does not focus the group's tabs. That code runs once per pass, in the pass's real run: where the framework measures a group before it shows it, the code's parts take the size they took when they last ran, and egui sees each of the app's widgets once (`HostStyle::show`). The dock's own parts keep the framework style. An app hosting its old egui panels moves onto the framework panel by panel, clearing `host_body` on each panel it ports.

The binding decides who applies the edits. With `Bind::bound` the area writes every action to the workspace itself. With `Bind::given` it writes nothing, and the host applies `DockAreaOutput::actions` (or `edit`, the same changes as edit events) to its own copy: the actions hold every change of the pass, divider sizes and window moves included. For divider sizes and in-app window moves, a host whose binding has a check applies `edit` to use the values from the check. `DockArea::read_only` shows a workspace locked, keyed by its revision.

With a given binding, use `DockAreaOutput::install_edit` to install the pass's final workspace. To validate first, stage the edit events on a candidate and install it with `DockAreaOutput::install`. The snapshots in the edit events carry the dock's window ID floor, including for a divider or window resize after undo. Save the live floor before restoring an older workspace. If you replay actions or apply body requests without an edit snapshot, call `Workspace::raise_window_floor` with the saved floor before applying them. A host that replays `actions` and supports undo replays them into a candidate and installs it with `DockAreaOutput::install`; staging the candidate acknowledges no native placement report. Installation keeps the floor supplied by the candidate. Installation acknowledges native placement reports so an undo can restore the previous placement before the next dock draw. `DockAreaOutput::install` and `install_edit` acknowledge only that area's reports, so another area that shows a copy of the same workspace keeps its own. `Workspace::install` acknowledges the reports of every area.

A panel body, or code a body calls, changes the workspace during the pass with `docking::request_actions(ctx, actions)`, never by writing the workspace the area shows. The running area takes them unapplied and returns them in `DockAreaOutput::requested`, in order, for the host to apply after `actions` in the same frame. With no area over that panel type running, `request_actions` hands the actions back for the caller to apply. In the same way, `docking::open_panel_menu(ctx, panel, at)` finds the shown group holding `panel` (in any dock; this pass's groups, else last pass's) and hands that group its menu point. The group takes the point once in its own update: in this pass if it has not run yet, else in the next, so a request made from a header item opens in the next pass. A request for a panel no group shows writes nothing. `P` needs `Hash`.

Props: `hide` (`HidePanels::None`, `All` or `Except`), `maximized`, `auto_collapse`, `locked`, `raise` (the floating window holding the panel comes to the front in this pass: an OS window gets the focus, an in-app window goes to the top of the floating windows; a host passes it in the pass after it opens or activates a floating panel), and `flyout`, which binds the open flyout to the host's value (the area keeps it otherwise). A hidden panel keeps its place for restore. Inside an `AppShell`, the shell's hiding wins over `hide`: while it hides the panels and keeps the tools (Shift+Tab, `ShellCx::panels_hidden`), only the panels an `Except` names stay, docked or floating (a toolbar); while it hides the dock (Tab), no panel shows. Under Tab and Shift+Tab, an edge the pointer reveals (`ShellCx::edge_revealed`) shows its `Start` or `End` dock, with the host's `hide` applied to it. Protected panels always show.

A panel in a column collapsed to icons shows in its flyout (`Layout::opens_in_flyout`). The host opens and closes it by writing the `flyout` binding, not the layout: `WindowMenuRows` checks such a panel's row while its flyout is open (`WindowMenuRows::flyout`) and reports a pick in `WindowMenuRowsOutput::flyout`.

`DockAreaOutput` holds the `actions` taken, the bodies' `requested` actions, the `events` for the host, the `focused` and `picked` panels, the `pressed` panel (the shown panel of the group whose body the primary press went down in, whatever took it, so a host whose bodies are its own egui code knows the panel clicked into), the gesture `sources` (a panel tab, a document tab, a group bar, a tab strip's overflow button, window grips, dividers), `edit`, `float_space`, `columns`, the OS `windows` the floating windows showed in (by a panel of each), `window_files` (one `WindowFiles` per drop on a floating OS window: the shown panel of the group under the drop, the first group's for a drop on the title row, and the files), `window_events` (one `WindowEvents` per floating OS window that left any, in the order the windows were drawn: the panel the area names the window by, the modifiers held in that window, and its events), `forwarded_events` and `forwarded_modifiers` (the same events flattened in that order, with the modifiers of the last window that left any, for a host with one floating window), and `error`: an `InvalidGeometry` when the workspace fails `validate`, in which case the area draws nothing.

`window_events` holds the key, text and clipboard events (`Key`, `Text`, `Copy`, `Cut`, `Paste`, `PasteImage`) of the floating windows that show in OS windows of their own and that nothing took this pass, window by window: each batch carries the modifiers held in its own window, because a clipboard event carries none of its own and two floats can leave input in one pass. `forwarded_events` is every window's events flattened in the same order, and `forwarded_modifiers` the modifiers held in the window that left the last of them: a host with one floating window reads those. egui gives each OS window only its own input, so a host that runs shortcuts from its main window's input runs them on these as well, to keep them working while a floating window has the focus. The key stage's own keys (Escape, Tab and focus moves, claimed and edit chords) and what the window's widgets read are not in them, and the key of a command the shortcut dispatcher fired is not forwarded too: neither its press nor, while it is held, its repeats (whether or not the command runs again on them: the viewport's `CommandInput::shortcut_repeats` list decides first, and `RootEnv::shortcuts_repeat` is the fallback when it has none), nor its release. The hold ends at any release of the key, wherever it lands (in a focused field, or in another window), so the window's next press and release of that key are forwarded. A press that starts a hold binding's wait is the dispatcher's in the same way. A press the dispatcher declines, a chord whose commands are all disabled, is forwarded, and its repeats that run nothing are too. A window where a component has keyboard focus forwards nothing: its keys are that component's. Floating windows in the app window forward nothing, as their keys are the app window's. Each floating window reads its events with `runtime::keys::leftover_events` once its content has run; a host that shows content in OS windows of its own reads them the same way.

The host handles these `DockEvent`s:

| Event | Host does |
| --- | --- |
| `ToggleMaximize` | Sets or clears the panel it passes as `maximized`. |
| `ToggleAutoCollapse` | Flips its preference and passes it back. |
| `PanelCommand` | Carries out Move Panel To and Move Group To: asks for a destination and calls `move_actions`. |
| `FlyoutChanged` | Nothing when the area or a write-through binding holds the flyout; applies the request when the binding is given. |
| `DocumentPicked` | Shows the document in the panel (the area has activated the panel). |
| `DocumentClosed` | Closes the document and removes it from the panel's spec. |
| `FloatPlaced` | Reports for a host that anchors its own surfaces to the dock; `DockAreaOutput::columns` gives every column's rect each pass. |

## DockConfig

| Field | Default | Effect |
| --- | --- | --- |
| `side_edge_zones` | off | Picture-frame profile: deep side zones on groups, and the outer start and end edges add full-height columns. |
| `drop_edges` | `DockSides::ALL` | Which outer edges (and sides of a group that takes no tabs) take a drop. |
| `new_dock_zones` | on | The start and end edges of the docked area take a drop as a new dock. |
| `close_others_item`, `maximize_item` | off | Group menu items Close Other Panels in Group and Maximize Frame. |
| `float_on_empty_drop` | on | A release over no drop target floats what the drag carries. Off: it cancels the drag. |
| `title_bar_docks` | on | Dragging a floating window's title bar onto a target docks the whole window. |
| `close_menu_items`, `close_button` | on | Built-in Close items, and the close action on floating windows. |
| `tab_close_buttons` | off | Close buttons on tabs (middle click closes too), for tabs that act as documents. |
| `panel_menu_always` | off | Every group shows its panel menu button, with the dock's own rows when the shown panel has none; a group whose menu would have no rows at all shows no button and opens no menu. Off: only a panel with rows of its own (`DockPanels::panel_rows`) gets the button. |
| `panel_menu_icon` | `more` | The panel menu button's icon; `menu` gives the three-line mark. |
| `native_windows` | on | Floating windows open as OS windows where the window host opens them and reports their positions (not on Wayland) and `PanelSpec::allow_native` allows. |

The theme's docking sizes (`DockSizes`) set the drop bands and zones. `DockWords` holds the words.

## Rules

- A tab drag carries a `PanelDrag`; a group or column drag carries a `GroupDrag`. Groups and columns register `DockSpot`s in `DockTargets`, and `resolve_drop` maps the spot under the pointer to an `Action`.
- A column collapsed to icons takes drops as an expanded column does: its edges (a new column beside it, docked only), the seams between its icon groups, the top of the first group and the bottom of the last (a new group above or below), and each icon group's cells (join its tabs). The column's state wins: a panel dropped into a collapsed column shows as an icon, one dropped into an expanded column shows expanded.
- Nothing goes beside a floating window: its column registers no edge bands, and its groups (`DockGroup::in_window`) take no drop on their start and end sides.
- A collapsed column's flyouts open on the side `IconicColumn::opens` names: away from a dock's window edge, and towards the room of the float area for a floating window. A floating window keeps to its edge of the float area: `Floating::edge`, else the one nearer its rect. A move keeps the edge it began with. A collapsed window's move ends at the edge nearer its strip where it was dropped, with the rect that shows the strip there (`WindowColumn::dropped`), and the area records that edge (`Action::MoveFloating`'s `edge`); a unit dragged out of a collapsed column (`start_icon_drag`) floats collapsed the same way, its strip under the pointer (`Target::Float`'s `edge`). Collapsing a floating column and moving an expanded window clear the edge. A column that neither collapses nor has steps shows no double arrow and offers no collapse in its menu (`ColumnArrow::Fixed`).
- A group's panel menu lists the host's rows (`DockPanels::panel_rows`), then the dock's rows the config shows; that is the default, `DockMenuOrder::HostFirst`. Under `DockMenuOrder::DockFirst` (`DockConfig::menu_order`) the dock's rows come first, led by Close and Close Other Panels in Group (or a host row keyed as either), then the host's other rows. In either order `DockPanels::show_dock_menu_command` hides any of the dock's rows for one panel: a panel whose menu keeps only Close and Close Tab Group besides its own rows answers `true` for `ClosePanel` and `CloseGroup` alone. `DockPanels::dock_command_enabled` greys any of them for one panel while the host's state holds it (a held command also stops the double clicks that would run it on a titled header, a group's grip or its empty tab strip, and a held Float takes the Float button off a flyout's header), and `DockPanels::panel_menu_button` shows the menu button of a panel without host rows (`DockConfig::panel_menu_always` shows it on every group).
- A right click on a collapsed column's icon or its name, or the Menu key or Shift+F10 on a focused icon, opens that icon's menu under it: Close and Close Tab Group for the icon's panel (when `DockConfig::close_menu_items` is on, each where `DockPanels::show_dock_menu_command` shows it; Close enabled when the panel may close, and Close Tab Group enabled when every panel of the group may close), then Expand Panels (Collapse to Icons beside a rail's expanded column) and Auto-Collapse Iconic Panels. `DockPanels::dock_command_enabled` greys any of these rows while the host holds its command. A host of `IconicColumn` puts its own rows at the top with `IconicColumn::icon_menu` and reads the pick, with the icon's panel, from `IconicColumnOutput::icon_picked`.
- A panel that lays its content in a grid (a toolbar) declares it with `PanelSpec::grid` (`DockGrid`: the width at one content column, the width each further column adds, and the most columns; `DockGrid::rail` for a tool rail, sized by the dock). Its column, given steps (`Column::steps`), is a whole number of content columns wide. Docked, it takes the dock's height like any column, its content at the top (the references' docked toolbar keeps its surface down to the dock's foot), and content taller than the dock scrolls inside; floating, it is as tall as the content measures at that width, under the title row, at the window's place. A drag of the column's edge, or of a floating window's side, sets the most steps that fit, and a drag of a floating window's left side keeps its right edge, one of its top its bottom edge; a drag of a floating window's top or bottom sets the fewest whose content fits. When the column's panels do not collapse, its double arrow switches between one and two steps (`ColumnArrow::Steps`), named for the count it switches to and pointing the way the column grows or shrinks. A dock side's total width (`DockSizes::resize_side`) leaves a stepped column's width alone.
- A floating window whose every group is minimized shows its title row and their tab strips, at its rect's place and width (`WindowColumn::minimized`). Its sides resize its width, never its height, and its rect, in the app window and in an OS window's recorded placement, keeps the expanded height, which the window takes back when a group is restored. A window with some groups open keeps its size, and its open groups share the room the strips leave.
- A drag names its panel on a chip inside the region its drop takes. Over a column of icons (`DockTargets::register_icons`: a collapsed column or a tool rail) the chip shows the panel's icon and name beside the column, level with the pointer. A strip that floats collapsed has the chip beside it too. Over an icon group the mark is the group it joins; between two groups it is a line.
- Ctrl or Cmd held at the release floats the drop. A release over the dragged unit's own group leaves it where it is.
- A drag ends without a change when another arrangement replaces the workspace it started on: it records the workspace's generation, which `Workspace::replace` and the `WorkspaceSet` switch, reset, `restore_original` and `delete` change when they replace the live layout; `save_changes` reads the live layout and keeps its generation. The dock's own edits keep the generation, so they keep the drag. Every write moves the workspace's revision (`Workspace::revision`), which keys what the area derives.
- A floating window's id comes from a counter its layout owns (`Layout::fresh_window_id`). It starts above every id the layout is built or loaded with and only grows while the layout lives; `Workspace::replace` gives the incoming windows ids the replaced layout never gave out, and a dock area keeps the windows its actions add above every id it has shown, so a workspace an undo brings back draws no id twice (`Workspace::raise_window_floor`). An OS window never passes to another window.
- A dock column's last open group fills the column: it takes the height the other groups leave and asks for its `DockHeights::fill`. The other groups keep the height the user gave them, or take their `DockHeights::default`, which shrinks towards `compact` before the filling group gets less than its fill. Groups that ask for no heights share the free height with the filling group. A column scrolls its groups when their least heights do not fit: a group's minimum or the height the user gave it, whichever is taller, and the filling group's minimum alone (`stacked_height`). While the pointer drags a divider between two groups of a scrolling column (`DockColumnOutput::dividing`), the column gets no shorter until the release, also when the window is resized meanwhile, and the last open group takes the room the drag frees; when the groups fit at the release, the area saves the shown heights of the groups above it that were never resized and would change, so the release moves nothing. A key that moves the divider and ends the scroll saves them the same way, and so does a drag or a key in a column that does not scroll. A height that would make the column scroll again, as in a window made shorter during the drag, is not saved, and the groups share the room anew. The divider above the last open group also goes down past that group's minimum, which makes a scrolling column longer.
- A flyout is as tall as its group measures, within the room below its top, and at least the `DockHeights::default` of each of its panels whose `PanelSpec::flyout_height` is `FlyoutHeight::Docked`, the default. A panel with `FlyoutHeight::Content` opens a flyout as tall as its body measures, while its `DockHeights` still size its group docked in a column. A group the user sized keeps that height; a drag of the flyout's side edge sets its width alone. A panel whose body uses only so much more height than it measures says how much in `PanelSpec::flyout_growth`: while the group shows it, a taller height the user gave, or one saved, stops there. A panel whose body needs more width than its column of icons takes when expanded says so in `PanelSpec::flyout_width`: until the user sizes it, its flyout opens at least that wide, the ask held to the most width of the panel's limits. Such a flyout is also at least the least width of those limits, both when it opens and after the user sizes it: when that least width is wider, it wins over the ask.
- Split handles are Tab stops, and the arrow keys move them. A pointer press or drag on a handle leaves key focus where it was, so the arrows after a drag still reach the app; only a handle reached by Tab takes them. A divider drag is one gesture in `DockAreaOutput::edit`: the divider of a split, of a column's groups, of a column's or flyout's edge, or of an accordion's sections. Its `Commit` holds the heights the area saves at the release, and its `before` holds the sizes the drag began with and every other edit made meanwhile. A key that moves a divider is one `Set`; for the dividers of a dock column and an accordion, keys pressed while a pointer button is held are one gesture that ends at the release. When another arrangement replaces the workspace during the drag (`Workspace::replace`), or an edit of the host moves panels in or out of the column or its groups, moves the column to another dock or a window, or gives what is dragged another size, the gesture ends with `CancelReason::HostChanged` and nothing to restore, and neither the pointer nor a key sets a size with these dividers until the button is released. When the binding's check refuses the commit, the gesture ends with `CancelReason::Refused` and the sizes go back; a key's `Set` that the check refuses is not reported. A size the check gives in place of another is the one the events report.
- A pointer press on a panel tab (a click, a drag's press, the tab menu's secondary press) leaves key focus where it was, so the document's keys keep working; Tab still reaches the tab row.
- Floating windows stack with the app's own egui windows in egui's area order: the one shown, pressed or raised last (`FloatingGroup::raise`, which the host's `DockArea::focus` request sets on the window holding the panel) is on top, so a dialog the app opens over a floating panel shows above it. A collapsed column's flyout stands in that order too: one opened after a window is over it, and a press on either brings it in front, while the menus opened from a flyout stand above every window.
- A panel command (`DockCommands`) acts on the shown panel of the group that takes it. A menu row, a key and the command palette run the same code: `actions` turns the command into `Action`s.

## Commands and workspaces

| Set | Commands | Run with |
| --- | --- | --- |
| `DockCommands` | Float, move, close, step, minimize, collapse to icons, maximize | The `DockArea` itself. A host that shows its own dock calls `actions` and `Workspace::apply_all`. |
| `WorkspaceCommands` | Reset, Save Changes, New, Delete, Edit, Lock | `run_workspace`, which returns a `WorkspaceAsk` when the host must ask for a name (`Name`), a workspace (`Which`) or show its workspace editor (`Edit`). `WorkspaceSet::select` switches. |
| `ArrangeCommands` | Arranging document windows | `arrange` over `DocumentWindows`. |

`WorkspaceSwitcher` is a select over the set's names, or with `SwitcherKind::Caps` a compact caption-role select, with the workspace commands in its list. `EditWorkspacesDialog` renames, deletes and restores the set's workspaces and reports each action for the host to run on the set.

## Floating and native windows

A floating window is a `Floating` in the layout: its one `column`, its `rect` in logical points, and `native` and `monitor` while it is an OS window. The `rect` is in the app's viewport, except in a dock with `DockConfig::native_windows` off, which keeps it from its float area's top-left corner, so one workspace shows alike in areas at different places (a theme editor's two previews of one app); the area converts at its edges (the layout it draws and hit-tests, the actions it measures, `DockAreaOutput::float_space`). `FloatingGroup` shows it, with the column inside drawn as a dock column is (`ColumnBar::Window`): the window's title row is the column's bar, whose double arrow, at the row's end whichever edge the window keeps to, collapses the column to icons, as a double click on the row does. The title row is one text row high (`HeaderStrength::Bar`). A window in the main window keeps a band above it for its top grip (`contract::grip_band`), so the grip never covers the row; an OS window keeps none, and on macOS AppKit resizes it from its own edges, with no app grips there (`DockSizes::window_chrome`). A collapsed window shows its icons against the edge of the float area it keeps to, under a title row of the band and the double arrow alone (a context request on the band opens the window's menu), and keeps its expanded size for when it expands. Its sides resize its width, and only its width, within the bounds of a docked collapsed column (`DockSizes::iconic_bounds`), on every platform and in the main window alike; names show beside the icons from `IconicSizes::labels`, and the width is the column's `iconic_width` (`Action::ResizeIconic`, `FloatingGroupOutput::collapsed_width`), kept across collapse and expand. With `DockConfig::native_windows` (on by default), every floating window opens in its own OS window (`docking::native`) where the window host opens OS windows and reports where they are (`WindowHost::positions_reported`; not on Wayland); a window never shown native yet opens over its place in the main window. Elsewhere, and for a panel with `allow_native` off, the window stays inside the main window. The OS close of a native window is its Close action: the window closes when every panel in it may close. Dragging a native window by its title row moves the whole window and docks it where it is released over a group of the main window, as a floating window inside the main window does: the app runs that move (`Overlay::moved_by_app`, which the group's mount carries, so the window is opened knowing it). On macOS the row's press hands the move to the OS, the app follows the system pointer and button (`Caps::OS_MOVES_TRACKED`), and a press that ends within the click distance is a click, which docks nothing; elsewhere the app moves the window, and Escape puts it back. The app sends an OS window its place only when the app changes it (an undo, a reloaded layout); the OS's own moves and resizes are recorded and never sent back. `window_kind` says whether an OS window is a document or a tool window. A tool window's title row is its only title bar, whatever frame the main window has (`craft_window::policy::tool_frame`).

A panel or group floated out of the dock (a drag, the Float command, a tab torn out of the window) opens at the width it had docked and at the height its group measures at in a floating window's room (`Proposal::Size`), at most `size.float.height`: content that fills its body opens at that height, other content at its own. A column opens at its docked size, at most that height. The area measures once, where the float starts: for a drag in the pass it starts, which adds the size to the drag's payload (`runtime::drag::amend`). A panel's own `PanelSpec` float size wins, and a window that already floats keeps its size. A toolbar (`PanelSpec::grid`) that leaves a frame or a group it shared, where its column has no steps, opens at its steps instead of all of these: one step wide, or in the main window the fewest steps whose content fits the float area, and as tall as its content. The area reports the steps after the move (`DockSizes::missing_steps`).

## SplitArea on its own

`SplitArea::new(label, layout, rules)` shows the docked tree of a `Layout` with handles between groups; `FrameRules` give each panel's limits. `SplitArea::pair(label, axis, bodies, size, rules)` is a two-body split with one divider; `size` is a `SplitSize`: a `Ratio` share of the room, or the first (`FixedFirst`) or second (`FixedSecond`) body's length in points, clamped by the `FrameRules` limits. Drags and keys keep the unit. The host keeps the size and reads its edits from `SplitAreaOutput::pair_size`; a double click on the divider sets `SplitAreaOutput::reset` to the split's path (`vec![]` for a pair), makes no edit, and the host sets its default back. The timeline's track split works this way.

## PaneArea

`PaneArea` shows task panes around a document, without a dock `Layout`. The app keeps which panes are open, where they are and how big:

- `PaneArea::new(label, panes, content).show(ui, centre)`: `panes` are the open panes in edge order, and `centre` fills what the docked panes leave.
- `PaneContent<P>` gives each pane's `PaneSpec`, its `PaneState` (`None` shows the default), its body and its menu rows.
- `PaneSpec::menu` defaults to `true`; `false` hides a docked pane's header menu while a closable pane keeps Close.
- A second `PaneArea` can fill the first area's `centre`: outer side panes span the full height and inner top or bottom panes span only the centre's width.
- The output lists `PaneRequest`s (`Close`, `Place`, `FloatRect`, `Minimize`, `Resize`, `Focus`, `Before`) in the order they happened. The app applies them in that order.
- `SidePolicy::Columns` shows every pane on an edge side by side. `SidePolicy::OneSlot` shows one closable pane per edge.
- `PaneCommands` (move to an edge, float, close) act on the pane that holds focus.

## What stays in the app

- The panel keys, the panel registry and the panel bodies.
- Workspace files: where they live, their names and their size caps.
- The answers to `DockEvent`s and `WorkspaceAsk`s.
