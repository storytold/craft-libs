//! The theme workspaces' preview: the open documents' tabs and the context bar over the shown scene, the scene once per
//! side (each mode shown, for the document and the compared theme), each side an inspected region under its own theme
//! scope, and the outlines of the places where the highlighted roles show.
//!
//! A side resolves its tokens once per scope: the token cache keeps a scope's tokens while a frame reads them, and the
//! scope's theme is the same `Arc` until the draft changes. Idle frames run no memoized view: the scenes replay, the
//! regions keep their records, and each side's outlines are a memoized view that reads its record and replays.

use super::compare;
use super::context_bar::ContextBar;
use super::dock::GalleryDock;
use crate::mock::EditorMock;
use crate::viewer::{Preview, PreviewState, Side};
use craft_behavior::dock::SplitSize;
use craft_behavior::{Axis, CanvasTransform, Cursor, IconId, PaintedCursor};
use craft_theme::ColorToken;
use craft_theme_editor::{PickedPart, RoleFacts, RoleMenu, SessionKey, ThemeCommands, UseGroup, copy_role, role_rows_with, show_menu};
use craft_ui::contract::{Bind, MemoProps, MemoView, Outbox, Props as _, ShowContainer as _, SizeLimits};
use craft_ui::display::{Mark, MarkLine, PlaceMarks, TargetMark};
use craft_ui::docking::tree::FrameRules;
use craft_ui::docking::{SplitArea, SplitFramesCx as _};
use craft_ui::layout_components::Stack;
use craft_ui::menu::MenuRow;
use craft_ui::runtime::commands::{self, FireSource};
use craft_ui::runtime::env::Env;
use craft_ui::runtime::inspect::{self, Recorded};
use craft_ui::style::SurfaceKind;
use craft_ui::tabs::{DocumentTab, DocumentTabs, DocumentTabsEvent};
use egui::{Rect, Ui, Vec2};

/// The even split two sides go back to on a double click of their divider.
const EVEN: SplitSize = SplitSize::Ratio(0.5);

/// Shows the Preview panel: the context bar, then the scene on every side.
pub(super) fn show(dock: &mut GalleryDock<'_>, ui: &mut Ui) {
    let sides = dock.preview_state.sides(dock.rows.0.clone(), dock.rows.1.clone());
    let issue = dock.issue;
    let roles: Vec<ColorToken> = dock.outlined.iter().map(|outlined| outlined.token).filter(|role| Some(*role) != issue).collect();
    let changed = dock.changed.clone();
    let group = dock.outlined.as_ref().and_then(|outlined| outlined.group.clone()).filter(|group| roles.contains(&group.token));
    let mut marked = Marked::new(&roles, &changed, issue);
    marked.group = group.as_ref();
    let scene = *dock.preview;
    let legend = dock.legend.clone();
    Stack::new().fill().show(ui, |ui, _| {
        dock.document_out = document_tabs(ui, &dock.documents, &dock.shown_document);
        let compared = dock.preview_state.other.as_ref().map(|id| id.as_str().to_owned());
        let picking = dock.preview_state.pick;
        let mut bar = ContextBar::new(&mut *dock.preview, &mut *dock.preview_state, &mut dock.scope_app, &dock.apps);
        bar.suite = &dock.suite;
        bar.app_roles = dock.app_roles;
        bar.variants = dock.rows.0.variants;
        bar.compared = compared;
        bar.legend = legend.clone();
        bar.pick = picking;
        let cleared = bar.show(ui);
        let mut layout = SidesLayout::of(dock.preview_state);
        layout.traced = dock.traced;
        layout.picked = dock.picked;
        show_sides(ui, &mut layout, &sides, &marked, &mut |ui, _| show_scene(dock, ui, scene));
        layout.store(dock.preview_state);
        dock.outlines_cleared = cleared || layout.escaped;
        dock.pick_out = layout.pick_out;
        dock.role_out = layout.role_out;
    });
    compare::picker(ui, dock.preview_state, dock.themes, dock.specimens, dock.document.as_ref());
}

/// The open documents' `tabs` over the Preview, `shown` selected. A tab's close fires Close on its document, as File ›
/// Close runs on the shown one; the other events are returned for the shell (a tab picked, tabs moved).
pub fn document_tabs(ui: &mut Ui, tabs: &[DocumentTab<SessionKey>], shown: &SessionKey) -> Vec<DocumentTabsEvent<SessionKey>> {
    let out = DocumentTabs::new("Documents", tabs).selected(shown.clone()).reorderable(true).show(ui);
    out.events
        .into_iter()
        .filter(|event| match event {
            DocumentTabsEvent::CloseRequested(document) => {
                let _ = commands::fire(ui.ctx(), ThemeCommands::close(document), FireSource::Pointer);
                false
            }
            _ => true,
        })
        .collect()
}

/// Whether the preview's regions trace their components' styles: for the outlines (Show Uses) or for what the
/// selection's views read from the records (the Used by line), or for the outlines of changed places and of a shown
/// issue (`marked`: Highlight Changes is on or its flash runs, or an Issues row showed a pair).
pub(super) fn traces(state: &PreviewState, selection: &craft_theme_editor::Selection, outlined: bool, marked: bool) -> bool {
    outlined || state.pick || state.changes || marked || craft_theme_editor::traces_for(selection)
}

/// The scene `scene` shows, under whatever scope its side set.
fn show_scene(dock: &mut GalleryDock<'_>, ui: &mut Ui, scene: Preview) {
    match scene {
        Preview::CanvasApp => {
            EditorMock::new("Preview", &mut *dock.app).screen_mode(Bind::bound(&mut *dock.scene_mode)).show(ui);
        }
        Preview::Components => super::sampler::show_components(ui),
        Preview::States => super::sampler::show_states(ui),
        Preview::Timeline => crate::mock_apps::timeline::show(ui),
        Preview::Ribbon => crate::mock_apps::ribbon::show(ui),
        Preview::Browse => crate::mock_apps::browse::show(ui),
        Preview::NodeGraph => crate::mock_apps::node_graph::show(ui),
        Preview::Reader => crate::mock_apps::reader::show(ui),
        Preview::Launcher => crate::mock_apps::launcher::show(ui, dock.theme.apps()),
        Preview::Icons => dock.theme.icon_sheet(ui),
        Preview::AppIcons => dock.theme.app_icon_sheet(ui),
    }
}

/// How the sides are laid out: the zoom, whether their regions trace styles, and the shares of their dividers.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct SidesLayout {
    /// The zoom every side shows at.
    pub zoom: f32,
    /// The regions trace their components' styles (Show Uses is on).
    pub traced: bool,
    /// The pick tool is on: the sides take the pointer, outline the element under it and pick it on a click.
    pub pick: bool,
    /// Escape was pressed while the pick tool was off: it ends the outlines Show Uses asked for.
    pub escaped: bool,
    /// The part the editor has selected, outlined where it shows.
    pub picked: Option<PickedPart>,
    /// The part a click picked in this pass.
    pub pick_out: Option<PickedPart>,
    /// The role a row of the picked part's menu chose, and whether it turns Show Uses on.
    pub role_out: Option<(ColorToken, bool)>,
    /// The light side's share when both modes show.
    pub modes_split: SplitSize,
    /// The document row's share when another theme shows.
    pub themes_split: SplitSize,
}

impl SidesLayout {
    /// The layout `state` asks for.
    pub fn of(state: &PreviewState) -> Self {
        SidesLayout {
            zoom: state.zoom(),
            traced: false,
            pick: state.pick,
            escaped: false,
            picked: None,
            pick_out: None,
            role_out: None,
            modes_split: state.modes_split,
            themes_split: state.themes_split,
        }
    }

    /// Keeps the dividers' shares in `state`.
    pub fn store(self, state: &mut PreviewState) {
        state.pick = self.pick;
        state.modes_split = self.modes_split;
        state.themes_split = self.themes_split;
    }
}

/// The places the sides outline besides the pick tool's: the roles of Show Uses (dashed), the changed roles of
/// Highlight Changes (dotted), and the role of a shown issue (solid, with a target mark on its first place).
#[derive(Clone, Copy)]
#[non_exhaustive]
pub struct Marked<'a> {
    /// The roles Show Uses outlines.
    pub roles: &'a [ColorToken],
    /// The one Used by row Show Uses outlines in place of every place of `roles`.
    pub group: Option<&'a UseGroup>,
    /// The roles Highlight Changes outlines.
    pub changed: &'a [ColorToken],
    /// The foreground of the pair an Issues row showed.
    pub issue: Option<ColorToken>,
}

impl<'a> Marked<'a> {
    /// The places of `roles` (dashed), `changed` (dotted) and `issue` (solid, with a target mark).
    pub fn new(roles: &'a [ColorToken], changed: &'a [ColorToken], issue: Option<ColorToken>) -> Self {
        Marked { roles, group: None, changed, issue }
    }
}

/// Shows `scene` once per side in the room `ui` has: rows of themes, each a column per mode, with dividers between
/// them. The places where `roles` show get dashed outlines.
pub fn show_sides(ui: &mut Ui, layout: &mut SidesLayout, sides: &[Side], marked: &Marked<'_>, scene: &mut dyn FnMut(&mut Ui, &Side)) {
    let rows = sides.iter().map(|side| side.row + 1).max().unwrap_or(0);
    let SidesLayout { zoom, traced, pick, picked, mut modes_split, mut themes_split, .. } = *layout;
    // Escape ends the tool: the framework's record of this pass's Escape presses.
    let escape = !craft_ui::runtime::keys::escape_places(ui.ctx()).is_empty();
    layout.escaped = escape && !pick;
    let pick = pick && !escape;
    layout.pick = pick;
    let mut io = PickIo { tool: pick, picked, out: None, target_shown: false, role: None };
    let io = &mut io;
    let shown = SideShown { zoom, traced };
    Stack::new().fill().show(ui, |ui, _| {
        let rect = ui.max_rect();
        let mut row = |ui: &mut Ui, row: usize, rect: Rect| {
            let in_row: Vec<&Side> = sides.iter().filter(|side| side.row == row).collect();
            match in_row.as_slice() {
                [one] => show_side(ui, rect, one, shown, marked, io, scene),
                [first, second] => pair(ui, rect, Axis::X, row, &mut modes_split, &mut |ui, at, rect| {
                    show_side(ui, rect, if at == 0 { first } else { second }, shown, marked, io, scene);
                }),
                _ => {}
            }
        };
        if rows == 2 {
            pair(ui, rect, Axis::Y, rows, &mut themes_split, &mut |ui, at, rect| row(ui, at, rect));
        } else {
            row(ui, 0, rect);
        }
    });
    layout.modes_split = modes_split;
    layout.themes_split = themes_split;
    layout.pick_out = io.out;
    // One pick, then the tool is off; Cmd/Ctrl-click picks once without it.
    if io.out.is_some() {
        layout.pick = false;
    }
    layout.role_out = io.role;
}

/// Two bodies along `axis` in `rect` with a divider between them, sized by `share`, which a drag of the divider moves.
fn pair(ui: &mut Ui, rect: Rect, axis: Axis, salt: usize, share: &mut SplitSize, body: &mut dyn FnMut(&mut Ui, usize, Rect)) {
    let least = Env::of(ui).tokens.size.control.md;
    let limits = move |_: &usize| SizeLimits::at_least(Vec2::splat(least));
    // The rules read only `least`: it is their revision.
    let area = SplitArea::pair("Preview sides", axis, (0usize, 1usize), *share, FrameRules::new(&limits), u128::from(least.to_bits()))
        .id_salt(("preview.sides", salt))
        .show_at(ui, rect, |ui, frames| {
            for (at, rect) in frames.group_frames::<usize>() {
                body(ui, at, rect);
            }
        });
    for event in area.output.pair_size() {
        if let Some(next) = event.value() {
            *share = *next;
        }
    }
    if area.output.reset.is_some() {
        *share = EVEN;
    }
}

/// How the sides are shown: the zoom their scene is scaled by, and whether the scene's records keep their trace.
#[derive(Clone, Copy)]
struct SideShown {
    zoom: f32,
    traced: bool,
}

/// One side at `rect`: the scene in the side's scope, recorded as the side's region, then the outlines over it. A
/// zoomed side lays the scene out in its room divided by the zoom and shows it scaled to fill the room.
fn show_side(
    ui: &mut Ui,
    rect: Rect,
    side: &Side,
    SideShown { zoom, traced }: SideShown,
    marked: &Marked<'_>,
    io: &mut PickIo,
    scene: &mut dyn FnMut(&mut Ui, &Side),
) {
    let key = side.region();
    let mut body = |ui: &mut Ui| {
        let room = ui.max_rect();
        let run = |ui: &mut Ui| {
            Stack::new().fill().theme(side.scope.clone()).surface(SurfaceKind::Background).show_at(ui, room, |ui, _| scene(ui, side));
        };
        let _ = if traced { inspect::record_traced(ui, key, run) } else { inspect::record(ui, key, run) };
        // The outlines are drawn outside the side's scope: in the editor's accent, whatever theme the side shows.
        let mut clicked = Vec::new();
        let mut chosen = Vec::new();
        let (picked, tool) = (io.picked.filter(|part| part.region == key).map(|part| part.element), io.tool);
        // Nothing to outline and no pick possible: no marks view at all, so an idle side has none to run. Cmd or Ctrl
        // held picks once without the tool.
        let marking = !marked.roles.is_empty()
            || !marked.changed.is_empty()
            || marked.issue.is_some()
            || picked.is_some()
            || tool
            || craft_ui::runtime::pointer::mods(ui.ctx()).cmd;
        if marking {
            Stack::new().fill().id_salt((key, "marks")).show_at(ui, room, |ui, _| {
                let props = MarksProps {
                    region: key,
                    mode: side.mode,
                    roles: marked.roles,
                    group: marked.group,
                    changed: marked.changed,
                    issue: marked.issue,
                    picked,
                    tool,
                    target: !io.target_shown,
                    zoom,
                    clicked: Outbox::new(&mut clicked),
                    menu: Outbox::new(&mut chosen),
                };
                let _ = MemoView::new("preview.marks", props, marks_view).show(ui);
            });
        }
        io.target_shown = true;
        io.out = clicked.pop().or(io.out);
        io.role = chosen.pop().or(io.role);
    };
    let stack = Stack::new().fill().id_salt(key);
    let stack = if zoom == 1.0 { stack } else { stack.transform(CanvasTransform::new(zoom, Vec2::ZERO)) };
    stack.show_at(ui, rect, |ui, _| body(ui));
}

/// What a side's outlines read: its region, whose record the view reads, the roles to outline, the picked part and the
/// pick tool.
#[derive(MemoProps)]
struct MarksProps<'a> {
    region: egui::Id,
    #[memo_props(hash = "a plain enum")]
    mode: craft_theme::Mode,
    #[memo_props(hash = "plain enums")]
    roles: &'a [ColorToken],
    #[memo_props(hash = "plain data")]
    group: Option<&'a UseGroup>,
    #[memo_props(hash = "plain enums")]
    changed: &'a [ColorToken],
    #[memo_props(hash = "a plain enum")]
    issue: Option<ColorToken>,
    picked: Option<egui::Id>,
    tool: bool,
    /// This side draws the issue's target mark: one mark in all, on the first side in drawing order.
    target: bool,
    zoom: f32,
    clicked: Outbox<'a, PickedPart>,
    /// The role a row of the picked part's menu chose, and whether it turns Show Uses on.
    menu: Outbox<'a, (ColorToken, bool)>,
}

/// The eyedropper cursor's hot spot: the icon's lower left tip, in its 24-unit box (the colour picker's dropper uses the same).
const EYEDROPPER_HOTSPOT: [f32; 2] = [2.0, 22.0];

/// The outlines of a side over its scene: the places of the marked roles, the picked part, and while picking the
/// element under the pointer with its tag; a target mark on the first place of a shown issue. It reads the side's
/// record as a value, so a new record runs it and an idle frame replays it. The outlines of places on the side's own
/// layer are drawn there; those of places on a floating window or popup of the scene are drawn on a layer kept right
/// above it, so they show over it. While picking, the pointer passes through the scene's other layers to the outlines,
/// so a click on a floating window's control picks it.
fn marks_view(props: &mut MarksProps<'_>, ui: &mut Ui) {
    let ctx = ui.ctx().clone();
    let room = ui.max_rect();
    let Some(recorded) = inspect::recorded(&ctx, props.region) else { return };
    let mut marked = Marked::new(props.roles, props.changed, props.issue);
    marked.group = props.group;
    let mut marks = marks(&recorded, &marked);
    if let Some(at) = props.picked.and_then(|id| element_at(&recorded, id)) {
        marks.push(mark_of(&recorded, at, MarkLine::Solid));
    }
    // Cmd/Ctrl picks once without the tool. While picking, the marks' picture takes the pointer.
    let mods = craft_ui::runtime::pointer::mods(&ctx);
    let picking = props.tool || mods.cmd;
    let mut tag = None;
    let mut clicked_on = None;
    if picking {
        let hover = craft_ui::runtime::pointer::hover_point_in(&ctx, recorded.to_screen(&ctx, room));
        let target = hover.and_then(|at| recorded.innermost_at(&ctx, at)).map(|at| if mods.alt { recorded.parent_of(at) } else { at });
        if let Some(at) = target {
            let element = &recorded.elements[at];
            marks.push(mark_of(&recorded, at, MarkLine::Solid));
            tag = Some((at, element.rect, element.component.to_owned()));
            clicked_on = Some(PickedPart::new(props.region, props.mode, element.id));
        }
    }
    let first = props.issue.and_then(|role| places(&recorded, &[role]).next().map(|at| recorded.elements[at].rect));
    if let Some(rect) = first.filter(|_| props.target) {
        TargetMark::new(rect).show_mark(ui);
    }
    let over = recorded.layers();
    let on = |at: usize| recorded.elements[at].layer;
    let (own, raised): (Vec<_>, Vec<_>) = marks.into_iter().partition(|(at, _)| on(*at) == recorded.layer);
    let own_tag = tag.as_ref().filter(|(at, ..)| on(*at) == recorded.layer).map(|(_, rect, text)| (*rect, text.clone()));
    if !own.is_empty() || picking {
        let mut outlines = PlaceMarks::new(own.into_iter().map(|(_, mark)| mark).collect())
            .zoom(props.zoom)
            .picking(picking)
            .over(over.clone())
            .cursor(Cursor::from(PaintedCursor::tool(IconId::new("eyedropper"), Vec2::from(EYEDROPPER_HOTSPOT), None)));
        if let Some(tag) = own_tag {
            outlines = outlines.tag(tag);
        }
        let response = outlines.show_over(ui, room);
        if craft_ui::contract::clicked(&response)
            && let Some(part) = clicked_on
        {
            props.clicked.send(part);
        }
        if let Some(at) = props.picked.and_then(|id| element_at(&recorded, id))
            && let Some(chosen) = picked_menu(ui, &response, &recorded, at)
        {
            props.menu.send(chosen);
        }
    }
    // The outlines on each floating window or popup, in screen points on a layer kept right above it.
    for layer in over {
        let on_layer: Vec<Mark> =
            raised.iter().filter(|(at, _)| on(*at) == layer).map(|(_, mark)| Mark::new(recorded.to_screen(&ctx, mark.rect), mark.line)).collect();
        let layer_tag = tag.as_ref().filter(|(at, ..)| on(*at) == layer).map(|(_, rect, text)| (recorded.to_screen(&ctx, *rect), text.clone()));
        if on_layer.is_empty() && layer_tag.is_none() {
            continue;
        }
        let mut outlines = PlaceMarks::new(on_layer).above(layer).id_salt(("preview.marks.above", layer.id));
        if let Some(tag) = layer_tag {
            outlines = outlines.tag(tag);
        }
        let _ = outlines.show_over(ui, room);
    }
}

/// The context menu of the picked part: one submenu per colour slot that takes a role, labelled with the slot and the
/// role's code, each holding the rows every role menu has. The role a row chose, and whether it also turns Show Uses
/// on.
fn picked_menu(ui: &mut Ui, opener: &egui::Response, recorded: &Recorded, at: usize) -> Option<(ColorToken, bool)> {
    let element = &recorded.elements[at];
    let (trace, colors) = element.trace.as_ref().zip(element.colors.as_ref())?;
    let mut rows: Vec<MenuRow<(ColorToken, RoleMenu)>> = Vec::new();
    let mut hexes: Vec<(ColorToken, craft_theme::Rgba)> = Vec::new();
    let mut seen: Vec<&str> = Vec::new();
    for (slot, color) in trace.slots.iter().zip(colors.iter()) {
        let Some(token) = slot.source.role() else { continue };
        if seen.contains(&slot.slot.as_str()) {
            continue;
        }
        seen.push(slot.slot.as_str());
        hexes.push((token, craft_theme::Rgba(color.egui().to_srgba_unmultiplied())));
        let facts = RoleFacts::new(None, None, false, false);
        rows.push(MenuRow::Submenu(format!("{} \u{b7} {}", slot.slot, token.path()).into(), role_rows_with(facts, move |item| (token, item))));
    }
    if rows.is_empty() {
        return None;
    }
    let (token, item) = show_menu(ui, "Picked part", opener, &rows)?;
    match item {
        RoleMenu::ShowUses => Some((token, true)),
        RoleMenu::SetForApp | RoleMenu::Toggle | RoleMenu::RemoveAppValue => Some((token, false)),
        copy => {
            if let Some((_, color)) = hexes.iter().find(|(role, _)| *role == token) {
                copy_role(ui.ctx(), copy, *color, token.path());
            }
            None
        }
    }
}

/// What the sides' pick tool reads and writes in one pass.
struct PickIo {
    tool: bool,
    picked: Option<PickedPart>,
    out: Option<PickedPart>,
    /// A side earlier in drawing order owns the issue's target mark this pass.
    target_shown: bool,
    role: Option<(ColorToken, bool)>,
}

/// The component with id `id` in `recorded`.
fn element_at(recorded: &Recorded, id: egui::Id) -> Option<usize> {
    recorded.elements.iter().position(|element| element.id == id && element.part.is_none())
}

/// The places of `recorded` where one of `roles` shows: every component (not its parts, which carry the same trace)
/// that paints a role's colour in the state it is drawn in (`StyleTrace::shows`), as `RoleUses` counts them.
pub fn places<'r>(recorded: &'r Recorded, roles: &'r [ColorToken]) -> impl Iterator<Item = usize> + 'r {
    recorded.elements.iter().enumerate().filter_map(move |(at, element)| {
        let trace = element.trace.as_ref().filter(|_| element.part.is_none())?;
        let drawn = element.drawn.unwrap_or_default();
        roles.iter().any(|role| trace.shows(*role, drawn)).then_some(at)
    })
}

/// The places of `recorded` of one Used by row: the components of its type that paint its slot in its state.
pub fn group_places<'r>(recorded: &'r Recorded, group: &'r UseGroup) -> impl Iterator<Item = usize> + 'r {
    recorded.elements.iter().enumerate().filter_map(move |(at, element)| {
        let trace = element.trace.as_ref().filter(|_| element.part.is_none())?;
        group.shown_by(element.component, trace, element.drawn.unwrap_or_default()).then_some(at)
    })
}

/// The outline of the element at `at` in `recorded` in `line`, with `at`: the element names the layer it shows on.
fn mark_of(recorded: &Recorded, at: usize, line: MarkLine) -> (usize, Mark) {
    (at, Mark::new(recorded.elements[at].rect, line))
}

/// The outlines of the places of `marked` in `recorded`, each with its element's index.
fn marks(recorded: &Recorded, marked: &Marked<'_>) -> Vec<(usize, Mark)> {
    let line = |roles: &[ColorToken], line: MarkLine| places(recorded, roles).map(move |at| mark_of(recorded, at, line)).collect::<Vec<_>>();
    let mut marks = match marked.group {
        Some(group) => group_places(recorded, group).map(|at| mark_of(recorded, at, MarkLine::Dashed)).collect(),
        None => line(marked.roles, MarkLine::Dashed),
    };
    marks.extend(line(marked.changed, MarkLine::Dotted));
    if let Some(issue) = marked.issue {
        marks.extend(line(&[issue], MarkLine::Solid));
    }
    marks
}
