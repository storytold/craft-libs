//! The collapse bar of a dock column: the chevron, a part of the column's run that collapses or expands it, and the
//! band beside it that moves the column and opens its menu.

use crate::buttons::IconButton;
use crate::buttons::icon_button::IconButtonStyleKey;
use crate::contract::overlay::{Anchor, Trigger};
use crate::contract::{Access, MemoProps, MemoView, Name, Outbox, PaintUi, Props as _, Role, Show as _, ShowContainer as _};
use crate::docking::commands::DockCommands;
use crate::docking::group::{GroupGrip, SHOW_HIDDEN, ShowHidden};
use crate::docking::{ColumnArrow, DockWords, DragUnit, GroupDrag, PanelKey, PanelSpec};
use crate::menu::{GroupItem, Menu, MenuWords, PanelMenu, PanelRow, entry_rows};
use crate::runtime::commands::{CommandChain, CommandSet as _, CommandState, Commands as _, take_around};
use crate::runtime::env::Label;
use crate::runtime::memory::{sub, with_shown};
use craft_behavior::PartKey;
use craft_behavior::dock::{Column, DockEdge};
use craft_theme::variant::Tone;
use craft_theme::{ControlSize, CustomVariant, Emphasis, States, Tokens, Variant, VariantLook};
use egui::{Id, Pos2, Rect, Ui, UiBuilder, Vec2};
use std::hash::Hash;

/// The chevron of a column's bar: a click collapses an expanded column to icons and expands an iconic one.
pub(in crate::docking) const CHEVRON: PartKey = PartKey::new("chevron");

/// The rows a host adds to the end of the column menu.
pub(in crate::docking) type ColumnRowsFn<'a> = &'a dyn Fn() -> Vec<PanelRow>;

/// The states of the dock commands among a host's rows of the column menu.
pub(in crate::docking) type ColumnStatesFn<'a> = &'a dyn Fn() -> Vec<(DockCommands, CommandState)>;

/// What a host adds to the column menu: its rows, and the states of the dock commands among them.
#[derive(Clone, Copy)]
pub(in crate::docking) struct HostRows<'a> {
    pub(in crate::docking) rows: ColumnRowsFn<'a>,
    pub(in crate::docking) states: Option<ColumnStatesFn<'a>>,
}

/// A context request made outside a column's bar that opens the bar's menu: the point the menu hangs from, and the frame
/// of the request, so a second request at the same point runs the bar's view again.
pub(in crate::docking) type MenuAsk = (Pos2, u64);

/// What the user did on a column bar this pass, for the container to read when it finishes.
#[derive(Default)]
pub(in crate::docking) struct BarRecord {
    /// The user asked to collapse (`true`) or expand (`false`) the column.
    pub(in crate::docking) iconic: Option<bool>,
    /// The bar's own dock row picked in the column menu.
    pub(in crate::docking) picked: Option<GroupItem>,
    /// The dock row of the host's picked in the column menu.
    pub(in crate::docking) after_picked: Option<GroupItem>,
    /// The dock commands run from the host's rows of the column menu.
    pub(in crate::docking) after_commands: Vec<DockCommands>,
    /// The opener of the column menu, in a pass that ran the bar's view: the container opens the menu from elsewhere in
    /// the column through it (`overlay::Popup`).
    pub(in crate::docking) menu: Option<Id>,
}

/// What the user did on a column bar, as its view sends it.
enum BarEvent {
    /// A double click on the band: collapse (`true`) or expand (`false`) the column.
    Iconic(bool),
    /// A dock row of the column menu that is the bar's own.
    Picked(GroupItem),
    /// A dock row of the column menu that is one of the host's.
    AfterPicked(GroupItem),
    /// A dock command run from one of the host's rows of the column menu.
    AfterCommand(DockCommands),
    /// A drag of the column started on the band.
    DragStarted,
    /// The opener of the column menu.
    Menu(Id),
}

/// The grip of a column bar's band: what a drag on it moves and shows.
pub(in crate::docking) struct ColumnGrip<P> {
    pub(in crate::docking) unit: DragUnit<P>,
    pub(in crate::docking) active: PanelKey,
    /// The column's extent where the drag starts and the name its drop region shows.
    pub(in crate::docking) ghost: (Vec2, Label),
    /// The band's name.
    pub(in crate::docking) name: Label,
}

/// The look of the collapse control: ghost, with the muted text until the pointer is over it, and no fill under the
/// pointer.
fn collapse_look(tokens: &Tokens) -> VariantLook {
    let ghost = VariantLook::of(Emphasis::Ghost, Tone::Neutral, tokens);
    let mut text = ghost.text;
    text.rest = tokens.color.text.muted;
    VariantLook::new(States::new(ghost.fill.rest, ghost.fill.rest, ghost.fill.rest, ghost.fill.rest), text)
}

const COLLAPSE: CustomVariant = CustomVariant::new::<IconButtonStyleKey>("craft_ui.dock-collapse", collapse_look);

/// Whether the column's double arrow points to the right of the screen: towards the edge it keeps to when a click sends
/// the column there (`towards_edge`), else away from it.
pub(in crate::docking) fn points_right(edge: DockEdge, towards_edge: bool, rtl: bool) -> bool {
    let at_left = (edge == DockEdge::Start) != rtl;
    at_left != towards_edge
}

/// The chevron's slot at the bar's outer end, the window edge the dock is on, as high and wide as the bar is high; and
/// the band in the rest of the bar.
pub(in crate::docking) fn bar_slots(bar: Rect, edge: DockEdge, rtl: bool) -> (Rect, Rect) {
    let side = bar.height().min(bar.width());
    if (edge == DockEdge::End) != rtl {
        let split = bar.right() - side;
        (Rect::from_x_y_ranges(split..=bar.right(), bar.y_range()), Rect::from_x_y_ranges(bar.left()..=split, bar.y_range()))
    } else {
        let split = bar.left() + side;
        (Rect::from_x_y_ranges(bar.left()..=split, bar.y_range()), Rect::from_x_y_ranges(split..=bar.right(), bar.y_range()))
    }
}

/// Paints the chevron part of the `expanded` or collapsed column whose double arrow is `arrow`: a small ghost button
/// with the double chevron pointing where the column goes, named for what a click does.
pub(in crate::docking) fn paint_chevron(ui: &mut PaintUi<'_>, edge: DockEdge, arrow: ColumnArrow, expanded: bool, rtl: bool, words: &DockWords) {
    let chevrons = crate::collapse::chevrons(points_right(edge, arrow.towards_edge(expanded), rtl));
    ui.face(CHEVRON, IconButton::new(chevrons).size(ControlSize::Sm).variant(Variant::Custom(COLLAPSE)).label(arrow.name(words, expanded)));
}

/// The chevron's node.
pub(in crate::docking) fn describe_chevron(access: &mut Access, name: &Label) {
    access.node(CHEVRON, Role::BUTTON).name = Name::Text(name.as_str().to_owned());
}

/// The band of the column bar `bar` of a column that keeps to `edge`: the bar beside the chevron's slot.
pub(in crate::docking) fn bar_band(ui: &Ui, bar: Rect, edge: DockEdge) -> Rect {
    bar_slots(bar, edge, crate::runtime::env::Env::of(ui).direction.is_rtl()).1
}

/// Shows a column's bar in `band`: the band of a column bar ([`bar_band`]) and the column menu, as a memoized view
/// ([`column_bar`]) held to the band. A drag on the band moves the column, a double click collapses or expands it, and a
/// context request opens the column menu, which offers the collapse only where the column's double arrow (`arrow`)
/// collapses it, and there ends with the host's rows (`after`). With those rows the menu is an instance of the dock
/// commands' scope, so a dock command among them is reported here and not run by the group that has the focus. The
/// chevron at the bar's outer end is the column's own part. `icons` is a collapsed column's bar.
/// The menu hangs from `asked` where the container opened it for a request elsewhere in the column.
/// Returns what the user did.
#[allow(clippy::too_many_arguments, reason = "one argument per input of the bar's view")]
pub(in crate::docking) fn show_bar<P: Clone + Hash + Send + Sync + 'static>(
    ui: &mut Ui,
    band: Rect,
    expanded: bool,
    auto_collapse: bool,
    arrow: ColumnArrow,
    icons: bool,
    after: Option<HostRows<'_>>,
    asked: Option<MenuAsk>,
    grip: Option<ColumnGrip<P>>,
) -> BarRecord {
    let mut record = BarRecord::default();
    let Some(ColumnGrip { unit, active, ghost, name }) = grip.filter(|_| band.is_positive()) else { return record };
    let mut sent = Vec::new();
    ui.scope_builder(UiBuilder::new().max_rect(band), |ui| {
        let props = BarProps { expanded, auto_collapse, arrow, after, asked, unit, active, ghost: ghost.1, name, sent: Outbox::new(&mut sent) };
        // Keyed by its column's scope id: unique among the bars of a scroll area's columns. As for the tab row, the env
        // around it holds only values its key follows, so it replays at rest.
        let _ = MemoView::new(ui.scope_id(), props, column_bar::<P>).show(ui);
    });
    for event in sent {
        match event {
            BarEvent::Iconic(iconic) => record.iconic = Some(iconic),
            BarEvent::Picked(item) => record.picked = Some(item),
            BarEvent::AfterPicked(item) => record.after_picked = Some(item),
            BarEvent::AfterCommand(command) => record.after_commands.push(command),
            BarEvent::Menu(opener) => record.menu = Some(opener),
            // The column's extent goes on the drag here, outside the view, whose measuring runs see no extent: a
            // collapsed column's drag floats it collapsed with its icons under the pointer.
            BarEvent::DragStarted => {
                crate::runtime::drag::amend::<GroupDrag<P>>(ui.ctx(), |drag| {
                    if icons {
                        drag.strip = Some(ghost.0);
                    } else {
                        drag.source = Some(ghost.0);
                    }
                });
            }
        }
    }
    record
}

/// The panel the open column menu's host rows were last built for, a shown slot of the bar's grip: a command from those
/// rows reaches the bar a pass after the click and runs only if the column's first panel is still that one.
const ROWS_FOR: &str = "menu_rows_for";

#[derive(Clone, Copy, Default)]
struct RowsFor(Option<PanelKey>);

/// The props of a column bar's view.
#[derive(MemoProps)]
struct BarProps<'a, P> {
    expanded: bool,
    auto_collapse: bool,
    arrow: ColumnArrow,
    /// The host's rows and their commands' states, built only while the column menu is open.
    #[memo_props(
        covered_by = "unit",
        reason = "the rows show only in the open column menu, and what opens it runs the view: a context request on the bar, or `asked`"
    )]
    after: Option<HostRows<'a>>,
    /// Where the menu hangs when the container opened it.
    asked: Option<MenuAsk>,
    #[memo_props(hash = "a dock's panels are plain values it keys by their hash")]
    unit: DragUnit<P>,
    active: PanelKey,
    /// The name the column's drop region shows.
    ghost: Label,
    name: Label,
    sent: Outbox<'a, BarEvent>,
}

/// A column bar's band, held to the view's room, and the column menu.
fn column_bar<P: Clone + Hash + Send + Sync + 'static>(props: &mut BarProps<'_, P>, ui: &mut Ui) {
    let band = ui.max_rect();
    let env = crate::runtime::env::Env::of(ui);
    let (words, menu_words) = (env.words::<DockWords>(), env.words::<MenuWords>());
    // A column that does not collapse, as a toolbar's, keeps its menu without the host's rows.
    let after = props.after.filter(|_| props.arrow == ColumnArrow::Collapse);
    // Beside the host's rows the first row has the name it has in the tab and icon menus that hold them too.
    let toggle = match (after, props.expanded) {
        (None, expanded) => ColumnArrow::Collapse.name(&words, expanded),
        (Some(_), true) => Label::from(menu_words.panel_collapse_to_icons.as_str().to_owned()),
        (Some(_), false) => Label::from(menu_words.panel_expand_panels.as_str().to_owned()),
    };
    let grip = GroupGrip::new(props.unit.clone(), props.active).ghost(props.ghost.clone()).label(props.name.clone());
    let held = grip.show_at(ui, band);
    if held.drag_started {
        props.sent.send(BarEvent::DragStarted);
    }
    if held.double_pressed {
        props.sent.send(BarEvent::Iconic(props.expanded));
    }
    let collapse = (props.arrow == ColumnArrow::Collapse).then(|| crate::contract::Entry::new(GroupItem::CollapseToIcons, toggle));
    let auto = crate::contract::Entry::new(GroupItem::AutoCollapse, Label::from(menu_words.panel_auto_collapse.as_str().to_owned()))
        .checked(props.auto_collapse);
    let own: Vec<_> = collapse.into_iter().chain([auto]).collect();
    let (ctx, owner) = (ui.ctx().clone(), held.response.id);
    let hidden_id = sub(owner, SHOW_HIDDEN);
    let show_hidden = with_shown(&ctx, owner, hidden_id, |shown: &mut ShowHidden| shown.0);
    props.sent.send(BarEvent::Menu(owner));
    // The container opens the menu for a right click on a grip of the column; the menu then hangs from that grip.
    let mut menu = Menu::new(Label::from(words.panels.as_str().to_owned())).opened_by(&held.response, Trigger::Manual);
    if let Some((at, _)) = props.asked {
        menu = menu.anchor(Anchor::Point(at));
    }
    let mut menu = menu.opened_by(&held.response, Trigger::Context);
    // A dock command of the host's resolves in the menu, not in the group that has the focus.
    if after.is_some() {
        menu = menu.command_scope(DockCommands::SCOPE);
    }
    // The panel the host's rows are built for: the column's first.
    let first = PanelKey::of(&props.unit);
    let rows_id = sub(owner, ROWS_FOR);
    let menu = menu.show(ui, |ui, cx| {
        if after.is_some() {
            with_shown(&ctx, owner, rows_id, |rows: &mut RowsFor| rows.0 = Some(first));
        }
        // The states come before the rows that read them.
        for (command, state) in after.and_then(|after| after.states).into_iter().flat_map(|states| states()) {
            cx.publish(command, state);
        }
        // The bar's own rows and the host's report apart: only the bar's own are no panel's.
        let own_picked = entry_rows(ui, &own).and_then(|at| own.get(at)).and_then(crate::contract::Entry::value).copied();
        let rows = after.into_iter().flat_map(|after| (after.rows)()).collect();
        // The host's rows follow the bar's own, so a separator they start with shows between the two.
        (own_picked, PanelMenu::new(rows, Vec::new()).follows_rows(true).show_hidden(show_hidden).show(ui))
    });
    // A command reaches the menu the pass after its row ran, when the menu has closed: taken here, not in its body. It
    // is for the panel the row was built for: where the column's first panel has changed since, the command is dropped
    // and not run on the panel that is first now.
    if after.is_some() {
        let built_for = with_shown(&ctx, owner, rows_id, |rows: &mut RowsFor| rows.0);
        while let Some((command, _)) = take_around::<DockCommands>(&ctx, menu.output.response.id, &CommandChain::default()) {
            if built_for.is_none_or(|built_for| built_for == first) {
                props.sent.send(BarEvent::AfterCommand(command));
            }
        }
    }
    // Show All Menu Items keeps the menu open, with every row from the next pass on; a closed menu hides them again.
    let open = menu.output.closed.is_none();
    let show_all = menu.inner.is_some_and(|(_, shown)| open && (show_hidden || shown.show_all));
    if show_all != show_hidden {
        with_shown(&ctx, owner, hidden_id, |shown: &mut ShowHidden| shown.0 = show_all);
        crate::runtime::frame::request_repaint(&ctx);
    }
    if let Some((own_picked, shown)) = menu.inner {
        if let Some(item) = own_picked {
            props.sent.send(BarEvent::Picked(item));
        }
        if let Some(item) = shown.picked {
            props.sent.send(BarEvent::AfterPicked(item));
        }
    }
    // The grip takes no room in flow; the run covers the band, so the pointer over it runs it again.
    ui.expand_to_include_rect(band);
}

/// The name of a column's bar: the labels of its panels.
pub(in crate::docking) fn bar_name<P>(column: &Column<P>, spec: &dyn Fn(&P) -> PanelSpec, template: &crate::runtime::env::WordTemplate) -> String {
    template.fill(&[("name", panel_names(column, spec).as_str())])
}

/// The labels of a column's panels, in order.
pub(super) fn panel_names<P>(column: &Column<P>, spec: &dyn Fn(&P) -> PanelSpec) -> String {
    let names: Vec<String> = column.groups.iter().flat_map(|group| group.panels.iter()).map(|panel| spec(panel).label.as_str().to_owned()).collect();
    names.join(", ")
}
