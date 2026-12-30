//! `DockPanels`: what a dock asks of the host for each panel, and the requests its bodies send the running pass.

use super::PanelKey;
use super::flyout::GroupAt;
use super::spec::PanelSpec;
use super::targets::DockTargets;
use crate::contract::{BodyCx, PlainData, Revision, Tracked};
use crate::menu::PanelRow;
use crate::runtime::memory;
use craft_behavior::dock::{Action, Permissions};
use egui::{Context, Id, Pos2, Ui};
use std::hash::Hash;

/// What a dock reads of the host's panels: each panel's spec and permissions. The host keeps an implementation in a
/// [`Tracked`] and gives the dock a reference to it; the dock reads it only when the `Tracked`'s revision, the
/// workspace, the lock or a least width it measured ([`PanelSpec::least_width_from_content`]) changed, and keeps what
/// it read otherwise. A host changes a label or a limit by editing its spec model,
/// which moves the revision. The model is plain data, so nothing it answers can change without that edit; a spec
/// needs no style either (a tool rail's grid is [`DockGrid::rail`](super::DockGrid::rail), which the dock sizes).
pub trait PanelSpecs<P>: PlainData {
    /// What the dock reads of `panel`.
    fn spec(&self, panel: &P) -> PanelSpec;

    /// What may happen to `panel`: whether it moves, floats, closes and takes tabs and splits (the default allows
    /// everything). A canvas is `Permissions::PROTECTED`. A locked workspace narrows these itself.
    fn permissions(&self, _panel: &P) -> Permissions {
        Permissions::ALL
    }
}

/// A host's [`PanelSpecs`] in its [`Tracked`], as a dock holds it: the revision keys what the dock derives from the
/// specs. Implemented for `Tracked<S>` of every `S: PanelSpecs<P>`.
pub trait SpecSource<P> {
    /// The revision of the spec model.
    fn revision(&self) -> Revision;

    /// What the dock reads of `panel` ([`PanelSpecs::spec`]).
    fn spec(&self, panel: &P) -> PanelSpec;

    /// What may happen to `panel` ([`PanelSpecs::permissions`]).
    fn permissions(&self, panel: &P) -> Permissions;
}

impl<P, S: PanelSpecs<P>> SpecSource<P> for Tracked<S> {
    fn revision(&self) -> Revision {
        Tracked::revision(self)
    }

    fn spec(&self, panel: &P) -> PanelSpec {
        PanelSpecs::spec(&**self, panel)
    }

    fn permissions(&self, panel: &P) -> Permissions {
        PanelSpecs::permissions(&**self, panel)
    }
}

/// The host's panel views. A dock calls, in one pass and for each group it shows:
///
/// 1. `group_view`, with the group's panels and where the group goes. When it returns a height the host took the group
///    itself: the dock shows no tab strip and no panel body for that group, and calls neither `group_header` nor `body`
///    for it. A flyout measures its group before it shows it, so a host view runs at `GroupAt::Measure` too.
/// 2. Otherwise `group_header` once, inside the group's header before its tab strip, or after it where `header_place`
///    says `End`, then `body` for the panels whose bodies are shown, `strip` above the body of a shown panel whose spec
///    has `PanelSpec::strip`, and `footer` under the body of a shown panel whose spec has `PanelSpec::footer`.
///
/// Each of these runs every pass the group runs. Where every shown panel of a column has a version
/// ([`content`](Self::content)), and, with `DockConfig::tab_context_menu`, its first panel has one too (its bar's menu
/// reads that panel's rows and holds), the column runs only when one of them (or the version of a panel behind whose
/// tab menu is open), the arrangement, the specs or its place changed, or input reached it. A host memoizes inside
/// them: a body or view shown through a [`MemoView`](crate::contract::MemoView) runs only when its props changed or
/// input reached it, and otherwise repaints its last run. The dock's own chrome (each group's tab row, each column's
/// bar) is memoized on what it shows: the
/// panels' specs ([`PanelSpecs`]), the arrangement and the look.
///
/// `panel_rows` is read while the group's menu is open. The dock's actions name a group by one of its panels.
pub trait DockPanels<P> {
    /// Shows `panel`'s body in `ui`: the group's body, inset from its edges by the panel padding. The group is the
    /// body's panel and its tab the body's title, so the body shows no framework `Panel` or padding of its own; content
    /// taller than the group scrolls in the body's own scrolling container, or, for a panel whose spec has
    /// `PanelSpec::strip`, in the group's body, which scrolls itself. A document panel's body
    /// (`PanelSpec::window_kind` `Document`) gets the group's body edge to edge. The body lays out with the group's
    /// spacing, or with the style of the `Ui` the dock was shown in where the panel's body is the app's own egui code
    /// (`PanelSpec::host_body`).
    fn body(&mut self, panel: &P, ui: &mut Ui, cx: &mut BodyCx<'_>);

    /// Shows the fixed trailing controls of the rail containing `panel`, in top-to-bottom order. The dock calls this
    /// only when the area names a panel with `DockArea::rail_footer`; the controls remain in view while icons scroll.
    fn rail_footer(&mut self, _panel: &P, _ui: &mut Ui, _cx: &mut BodyCx<'_>) {}

    /// Shows `panel`'s footer in `ui`: a footer bar pinned under the body, across the group, that stays in view while
    /// the body scrolls (a panel's actions on everything its body lists). The dock calls it only for a panel whose
    /// spec has `PanelSpec::footer` (the default shows nothing).
    fn footer(&mut self, _panel: &P, _ui: &mut Ui, _cx: &mut BodyCx<'_>) {}

    /// Shows `panel`'s strip in `ui`: a band pinned above the body, across the group under its tabs, on the panel's
    /// surface, that stays in view while the body scrolls (a strip of jump tabs over the body's sections). `cx` is the
    /// group's context, whose scroll is the body's: a `JumpTabs` strip reads it. The dock calls it only for a panel whose
    /// spec has `PanelSpec::strip` (the default shows nothing).
    fn strip(&mut self, _panel: &P, _ui: &mut Ui, _cx: &mut BodyCx<'_>) {}

    /// The version of the app data the host shows for `panel` that the framework does not track (a document's
    /// revision, a job's progress): everything its `body`, `strip` and `footer` show, and the `group_header`, `group_view` and
    /// `rail_footer` of a group or rail whose shown panel it is.
    ///
    /// The dock shows each column, and its docked tree, as a memoized view keyed by the versions of the panels shown
    /// in it (and, while the tab menu of a panel behind is open, of that panel), the arrangement, the specs and the
    /// place: while those hold and no input reaches it, the column repaints its last run and calls none of these
    /// methods. A column or tree that shows a panel without a version (`None`, the default) runs every pass. The host memoizes inside its bodies itself, for the passes a column runs.
    fn content(&self, _panel: &P) -> Option<u64> {
        None
    }

    /// Takes the group holding `panels`, whose tab `active` is selected, in place of its tab strip and body: at
    /// `GroupAt::Show(rect)` it shows its view in `ui`, which the dock holds to `rect` and clips to it; at
    /// `GroupAt::Measure(width)` it measures that view at `width` the way it shows it. It returns the height the view
    /// takes (at `Show`, the rect's). `None` (the default) leaves the group to the dock, at both. A canvas group uses
    /// the panels to tell which document it holds and draws it in the room `ui` has.
    fn group_view(&mut self, _panels: &[P], _active: usize, _ui: &mut Ui, _at: GroupAt, _cx: &mut BodyCx<'_>) -> Option<f32> {
        None
    }

    /// Whether the host's view of the docked group holding `panels`, with tab `active` selected
    /// ([`group_view`](Self::group_view)), shows apart from the docked tree: the tree reserves the group's rect and
    /// reports it, and the area shows the view there after the tree, outside the tree's memoized view. A view whose
    /// content follows the pointer or reads the pointer frame (a canvas: its tool cursor, rulers and readouts) then runs
    /// on its own on a pointer move, while the tree and every column, tab row and body in it replay; shown in the tree,
    /// its pointer facts are the tree's too, and a move over it runs the whole tree. The tree's key and its columns'
    /// keys leave the versions of such a group's panels out: they show nothing of them. A group in a floating window
    /// shows in its window either way. Answer `true` only where `group_view` supplies the view for these panels and
    /// this tab (returns `Some`): the tree shows neither the group's tabs nor its bodies for a group shown apart, so a
    /// `None` there leaves the group empty. The default, `false`, shows the view in the tree.
    fn group_view_apart(&self, _panels: &[P], _active: usize) -> bool {
        false
    }

    /// Shows the host's controls in the header of the group holding `panels`, whose tab `active` is selected,
    /// before its tab strip for [`HeaderPlace::Start`] and after it for [`HeaderPlace::End`] (`header_place`); the
    /// default shows none. It does not run for a group whose `group_view` took it. Where the shown panel's spec names a
    /// command scope, the controls are an instance of it, as its body is: the scope's bindings match while one of them
    /// has key focus, and the commands they fire reach `cx` (`take_command`), not the body's instance.
    fn group_header(&mut self, _panels: &[P], _active: usize, _ui: &mut Ui, _cx: &mut BodyCx<'_>) {}

    /// The script name the host gives the access node of `source` (a tab, a group bar, a grip, a divider); the default
    /// has none.
    fn source_key(&self, _source: &super::sources::SourceKind<P>) -> Option<std::sync::Arc<str>> {
        None
    }

    /// The hint the host gives a divider `source` (between docked groups, a column's edge, a split's handle), shown
    /// as its tooltip and read as its access description; the default has none.
    fn source_hint(&self, _source: &super::sources::SourceKind<P>) -> Option<crate::runtime::env::Label> {
        None
    }

    /// The script name the host gives the panel-menu button of the group whose active panel is `panel`; the default has
    /// none.
    fn menu_key(&self, _panel: &P) -> Option<std::sync::Arc<str>> {
        None
    }

    /// The key the rows of that group's panel menu are keyed under (`<key>.<row part>`), for a host whose panel keys
    /// its menu's rows apart from the button; the default is the button's [`menu_key`](Self::menu_key).
    fn menu_rows_key(&self, panel: &P) -> Option<std::sync::Arc<str>> {
        self.menu_key(panel)
    }

    /// The script name the host gives the access node of the group whose shown panel is `panel` (a docked group or
    /// a floating window's), so a script finds the panel while it is in front; the default has none.
    fn panel_key(&self, _panel: &P) -> Option<std::sync::Arc<str>> {
        None
    }

    /// Where the host's `group_header` items sit in the header of the group holding `panels`, whose tab `active` is
    /// selected: `Start` (the default) before the tab strip, `End` after it.
    fn header_place(&self, _panels: &[P], _active: usize) -> HeaderPlace {
        HeaderPlace::Start
    }

    /// The host's rows of `panel`'s menu, shown before the dock's own rows (the default has none): command rows,
    /// which run by themselves. Read while the menu of `panel`'s group is open, and once per pass for whether the
    /// group shows its panel menu button.
    fn panel_rows(&mut self, _panel: &P) -> Vec<PanelRow> {
        Vec::new()
    }

    /// The host's rows of `panel`'s tab menu, shown after the dock's own tab rows (the default has none): the menu a
    /// right click opens on `panel`'s tab in a docked or floating group, or behind the shown tab of a flyout, with
    /// [`DockConfig::tab_context_menu`](super::DockConfig::tab_context_menu) on, and the rows a collapsed column's icon
    /// menu ends with. The menu of a collapsible docked column's bar ends with those of the column's first panel. Command
    /// rows run by themselves, except a dock command ([`DockCommands`](super::DockCommands)) in the bar's menu, which
    /// reads the first panel's state and runs on it, whichever group has the focus; on a tab behind the shown one of a
    /// docked or floating group or a flyout they run with the shown panel in front, so a command there that acts on
    /// `panel` names it itself.
    fn tab_rows(&mut self, _panel: &P) -> Vec<PanelRow> {
        Vec::new()
    }

    /// Whether the dock includes the row of `command` in `panel`'s menu (the default includes every row the dock's
    /// config shows). It is asked for each of the dock's rows: Float, Dock Panel, Move Panel To (`MovePanelTo`),
    /// Close, Close Tab Group, Minimize, Move Group Up and Down, Float Tab Group, Close Other Panels in Group and
    /// Maximize Frame (`ToggleMaximize`), for Close and Close Tab Group in a collapsed column's icon menu, and, of the
    /// shown panel, for Close in the window menu of a floating window's title bar. A host
    /// that supplies its own equivalent row can suppress the dock's row for that panel, and a panel whose menu ends
    /// with only its closing rows answers `true` for `ClosePanel` and `CloseGroup` alone.
    fn show_dock_menu_command(&self, _panel: &P, _command: super::DockCommands) -> bool {
        true
    }

    /// Whether `command` may run on `panel` now, besides what the panel's permissions and place allow (the default lets
    /// every command run): `false` greys the command's row in the panel's menu, its tab menu and its docked icon's menu,
    /// and turns its shortcut off, while the panel is the shown one. The answer may change from pass to pass with the
    /// host's state (a modal edit that holds the panel open), so a host that versions its panels
    /// ([`content`](Self::content)) counts it in the version.
    ///
    /// It stops the command, whatever asks for it: a menu row, a shortcut, a double click on a titled header that
    /// floats or docks the panel, a double click on a group's grip or empty tab strip that minimizes it, or a flyout's
    /// Float button, which does not show while `FloatPanel` is held. It does not stop what runs no command of this
    /// panel: close buttons, drags, the arrow and double click of a column's own bar and the own rows of its menu (the
    /// host's rows there are the first panel's, and obey its hold), and the commands of the group's other panels, whose
    /// Close Tab Group closes this one too. A floating window's title row is that bar, so while `DockPanel` is held a
    /// double click there collapses or expands the column instead. A host that holds a whole group answers `false` for
    /// each of its panels, and what the panel may do in the workspace stays its permissions'.
    fn dock_command_enabled(&self, _panel: &P, _command: super::DockCommands) -> bool {
        true
    }

    /// Whether the group that shows `panel` shows its panel menu button though the host gives `panel` no rows
    /// ([`panel_rows`](Self::panel_rows)): its menu then holds the dock's own rows. The default is `false`;
    /// [`DockConfig::panel_menu_always`](super::DockConfig::panel_menu_always) shows the button on every group. A menu
    /// that would have no rows at all shows no button either way. A host that versions its panels
    /// ([`content`](Self::content)) counts the answer in the version.
    fn panel_menu_button(&self, _panel: &P) -> bool {
        false
    }
}

/// Where the host's header items sit in a group's header.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
#[non_exhaustive]
pub enum HeaderPlace {
    /// Before the tab strip.
    #[default]
    Start,
    /// Before a titled group's row of titles, reserving room for the tools when the titles need to elide.
    /// An ordinary tab strip or a centered heading treats this as [`Start`](Self::Start).
    #[non_exhaustive]
    StartCapped {
        /// The share to leave for the items in a crowded header, between 0 and 1.
        share: f32,
    },
    /// After the tab strip and before the panel-menu button, at their own widths where the tabs at their ideal widths
    /// leave the room, else in at most `share` of the header's line. Beside a tab strip the items keep at least the
    /// room of one control (`size.control.md`), so an icon button stays whole and the tabs that no longer fit overflow.
    /// A header whose `group_header` shows nothing reserves the same room, so the tabs of a group keep their places
    /// when only some of its panels have items; answer [`Start`](Self::Start) for a group none of whose panels has any.
    /// Beside a tab strip, a drag where the items leave their room empty moves the group and a double press there
    /// minimizes it, as in the tab strip's empty room.
    #[non_exhaustive]
    End {
        /// The most of the line the items take when the tabs need the room, between 0 and 1. At 0 the items keep one
        /// control beside a tab strip.
        share: f32,
        /// When `share` holds the items.
        when: HeaderShare,
    },
}

/// When an end-placed header's items are held to their share of the line.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum HeaderShare {
    /// Only where the tabs at their ideal widths need the room: else the items take the room the tabs leave.
    #[default]
    WhenNeeded,
    /// Always: the items never take more than their share (or one control beside a tab strip, where that is wider), so
    /// wide items overflow within it and the tabs keep the rest.
    Always,
}

impl HeaderPlace {
    /// Places the items before a titled group's titles. The titles keep the same room as with
    /// [`end_capped`](Self::end_capped), down to their readable least. Other headers use [`Start`](Self::Start).
    pub const fn start_capped(share: f32) -> Self {
        Self::StartCapped { share }
    }

    /// Places the host's items after the tabs, within `share` of a crowded header.
    pub const fn end(share: f32) -> Self {
        Self::End { share, when: HeaderShare::WhenNeeded }
    }

    /// Places the host's items after the tabs, never in more than `share` of the header's line. The tab strip has the
    /// rest, where a drag moves the group. At 0 the items take one control at every width.
    /// In a titled header, long titles elide to leave this share for the items, down to their readable least.
    pub const fn end_capped(share: f32) -> Self {
        Self::End { share, when: HeaderShare::Always }
    }
}

/// Opens the panel menu of the group holding `panel` at `at`, once, as a context request on one of its tabs does.
///
/// The group is found in the dock's registry of shown groups: among those shown so far in this pass, else among the
/// previous pass's. A request made before the group runs in the pass (a key handler, a body shown before it) opens the
/// menu in that pass; one made while the group's own header or body runs (a button among the host's header items)
/// opens it in the next pass. A request for a panel no group shows does nothing.
pub fn open_panel_menu<P: Clone + Hash + Send + Sync + 'static>(ctx: &Context, panel: P, at: Pos2) {
    if let Some(group) = DockTargets::<P>::group_holding(ctx, PanelKey::of(&panel)) {
        super::group::ask_menu(ctx, group, at);
    }
}

/// The request lists of the dock areas over panels `P` whose pass runs on a context, the innermost last.
type Running<P> = Vec<Vec<Action<P>>>;

fn running_id() -> Id {
    memory::unique("dock area requests")
}

/// Hands `actions` to the dock area over panels `P` whose pass is running on `ctx`: a panel body, or code a body
/// calls, changes the workspace the area is showing through the area, never by writing the workspace itself. The
/// area applies none of them; it returns them in `DockAreaOutput::requested`, in the order they came, for the host to
/// apply when the pass ends, in the same frame. Where areas over `P` nest, the innermost takes them.
///
/// With no such pass running, the actions come back for the caller to apply.
pub fn request_actions<P: Clone + Send + Sync + 'static>(ctx: &Context, actions: Vec<Action<P>>) -> Result<(), Vec<Action<P>>> {
    memory::with_session(ctx, running_id(), |running: &mut Running<P>| match running.last_mut() {
        Some(open) => {
            open.extend(actions);
            Ok(())
        }
        None => Err(actions),
    })
}

/// Opens the request list of a dock area's pass on `ctx`. The area calls it before its bodies run.
#[doc(hidden)]
pub fn open_requests<P: Clone + Send + Sync + 'static>(ctx: &Context) {
    memory::with_session(ctx, running_id(), |running: &mut Running<P>| running.push(Vec::new()));
}

/// Closes the innermost request list on `ctx` and returns what it took. The area calls it when its bodies have run.
#[doc(hidden)]
pub fn close_requests<P: Clone + Send + Sync + 'static>(ctx: &Context) -> Vec<Action<P>> {
    memory::with_session(ctx, running_id(), |running: &mut Running<P>| running.pop().unwrap_or_default())
}
