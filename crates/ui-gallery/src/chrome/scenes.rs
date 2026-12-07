//! The theme workspaces' preview: the context bar over the shown scene, the scene once per side (each mode shown, for
//! the document and the compared theme), each side an inspected region under its own theme scope, and the outlines of
//! the places where the highlighted roles show.
//!
//! A side resolves its tokens once per scope: the token cache keeps a scope's tokens while a frame reads them, and the
//! scope's theme is the same `Arc` until the draft changes. Idle frames run no memoized view: the scenes replay, the
//! regions keep their records, and the outlines are drawn again from those records.

use super::compare;
use super::context_bar::ContextBar;
use super::dock::GalleryDock;
use crate::mock::EditorMock;
use crate::viewer::{Preview, PreviewState, Side};
use craft_behavior::dock::SplitSize;
use craft_behavior::{Axis, CanvasTransform};
use craft_theme::ColorToken;
use craft_theme_editor::PickedPart;
use craft_ui::contract::{Bind, Props as _, Show as _, ShowContainer as _, SizeLimits};
use craft_ui::display::{Mark, MarkLine, PlaceMarks, TargetMark};
use craft_ui::docking::tree::FrameRules;
use craft_ui::docking::{SplitArea, SplitFramesCx as _};
use craft_ui::layout_components::Stack;
use craft_ui::runtime::env::Env;
use craft_ui::runtime::inspect::{self, Recorded};
use craft_ui::style::SurfaceKind;
use egui::{Context, Rect, Ui, Vec2};

/// The even split two sides go back to on a double click of their divider.
const EVEN: SplitSize = SplitSize::Ratio(0.5);

/// Shows the Preview panel: the context bar, then the scene on every side.
pub(super) fn show(dock: &mut GalleryDock<'_>, ui: &mut Ui) {
    let sides = dock.preview_state.sides(dock.rows.0.clone(), dock.rows.1.clone());
    let issue = dock.issue;
    let roles: Vec<ColorToken> =
        if dock.preview_state.uses { dock.roles.iter().copied().filter(|role| Some(*role) != issue).collect() } else { Vec::new() };
    let changed = dock.changed.clone();
    let marked = Marked::new(&roles, &changed, issue);
    let scene = *dock.preview;
    Stack::new().fill().show(ui, |ui, _| {
        let places = dock.preview_state.uses.then(|| place_count(ui.ctx(), &sides, &roles));
        let compared = dock.preview_state.other.as_ref().map(|id| id.as_str().to_owned());
        let mut bar = ContextBar::new(&mut *dock.preview, &mut *dock.preview_state, &mut dock.scope_app, &dock.apps);
        bar.variants = dock.rows.0.variants;
        bar.compared = compared;
        bar.places = places;
        bar.show(ui);
        let mut layout = SidesLayout::of(dock.preview_state);
        layout.traced = dock.traced;
        layout.picked = dock.picked;
        show_sides(ui, &mut layout, &sides, &marked, &mut |ui, _| show_scene(dock, ui, scene));
        layout.store(dock.preview_state);
        dock.pick_out = layout.pick_out;
    });
    compare::picker(ui, dock.preview_state, dock.themes, dock.specimens, dock.document.as_ref());
}

/// Whether the preview's regions trace their components' styles: for the outlines (Highlight Uses) or for what the
/// selection's views read from the records (the Used by line), or for the outlines of changed places and of a shown
/// issue (`marked`: Highlight Changes is on or its flash runs, or an Issues row showed a pair).
pub(super) fn traces(state: &PreviewState, selection: &craft_theme_editor::Selection, marked: bool) -> bool {
    state.uses || state.pick || state.changes || marked || craft_theme_editor::traces_for(selection)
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
    /// The regions trace their components' styles (Highlight Uses is on).
    pub traced: bool,
    /// The pick tool is on: the sides take the pointer, outline the element under it and pick it on a click.
    pub pick: bool,
    /// The part the editor has selected, outlined where it shows.
    pub picked: Option<PickedPart>,
    /// The part a click picked in this pass.
    pub pick_out: Option<PickedPart>,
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
            traced: state.uses,
            pick: state.pick,
            picked: None,
            pick_out: None,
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

/// The places the sides outline besides the pick tool's: the roles of Highlight Uses (dashed), the changed roles of
/// Highlight Changes (dotted), and the role of a shown issue (solid, with a target mark on its first place).
#[derive(Clone, Copy)]
#[non_exhaustive]
pub struct Marked<'a> {
    /// The roles Highlight Uses outlines.
    pub roles: &'a [ColorToken],
    /// The roles Highlight Changes outlines.
    pub changed: &'a [ColorToken],
    /// The foreground of the pair an Issues row showed.
    pub issue: Option<ColorToken>,
}

impl<'a> Marked<'a> {
    /// The places of `roles` (dashed), `changed` (dotted) and `issue` (solid, with a target mark).
    pub fn new(roles: &'a [ColorToken], changed: &'a [ColorToken], issue: Option<ColorToken>) -> Self {
        Marked { roles, changed, issue }
    }
}

/// Shows `scene` once per side in the room `ui` has: rows of themes, each a column per mode, with dividers between
/// them. The places where `roles` show get dashed outlines.
pub fn show_sides(ui: &mut Ui, layout: &mut SidesLayout, sides: &[Side], marked: &Marked<'_>, scene: &mut dyn FnMut(&mut Ui, &Side)) {
    let rows = sides.iter().map(|side| side.row + 1).max().unwrap_or(0);
    let SidesLayout { zoom, traced, pick, picked, mut modes_split, mut themes_split, .. } = *layout;
    // Escape ends the tool: the framework's record of this pass's Escape presses.
    let pick = pick && craft_ui::runtime::keys::escape_places(ui.ctx()).is_empty();
    layout.pick = pick;
    let mut io = PickIo { tool: pick, picked, out: None, target_shown: false };
    let io = &mut io;
    Stack::new().fill().show(ui, |ui, _| {
        let rect = ui.max_rect();
        let mut row = |ui: &mut Ui, row: usize, rect: Rect| {
            let in_row: Vec<&Side> = sides.iter().filter(|side| side.row == row).collect();
            match in_row.as_slice() {
                [one] => show_side(ui, rect, one, zoom, traced, marked, io, scene),
                [first, second] => pair(ui, rect, Axis::X, row, &mut modes_split, &mut |ui, at, rect| {
                    show_side(ui, rect, if at == 0 { first } else { second }, zoom, traced, marked, io, scene);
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

/// One side at `rect`: the scene in the side's scope, recorded as the side's region, then the outlines over it. A
/// zoomed side lays the scene out in its room divided by the zoom and shows it scaled to fill the room.
fn show_side(
    ui: &mut Ui,
    rect: Rect,
    side: &Side,
    zoom: f32,
    traced: bool,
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
        let (_, recorded) = if traced { inspect::record_traced(ui, key, run) } else { inspect::record(ui, key, run) };
        let mut marks = recorded.as_ref().map(|recorded| marks(recorded, marked)).unwrap_or_default();
        let mut tag = None;
        let (mut picking, mut clicked_on) = (false, None);
        if let Some(recorded) = &recorded {
            if let Some(part) = io.picked.filter(|part| part.region == key) {
                if let Some(at) = element_at(recorded, part.element) {
                    marks.push(Mark::new(recorded.elements[at].rect, MarkLine::Solid));
                }
            }
            // Cmd/Ctrl picks once without the tool. While picking, the marks' picture takes the pointer.
            if io.tool || ui.input(|input| input.modifiers.command) {
                picking = true;
                let outward = ui.input(|input| input.modifiers.alt);
                let hover = craft_ui::runtime::pointer::hover_point_in(ui.ctx(), recorded.to_screen(ui.ctx(), room));
                let target = hover.and_then(|at| recorded.innermost_at(ui.ctx(), at)).map(|at| if outward { recorded.parent_of(at) } else { at });
                if let Some(at) = target {
                    let element = &recorded.elements[at];
                    marks.push(Mark::new(element.rect, MarkLine::Solid));
                    tag = Some((element.rect, element.component.to_owned()));
                    clicked_on = Some(PickedPart::new(key, side.mode, element.id));
                }
            }
        }
        // The outlines are drawn outside the side's scope: in the editor's accent, whatever theme the side shows.
        let first =
            recorded.as_ref().zip(marked.issue).and_then(|(recorded, role)| places(recorded, &[role]).next().map(|at| recorded.elements[at].rect));
        // One mark in all: on the first side, in drawing order, that has the place.
        if let Some(rect) = first.filter(|_| !io.target_shown) {
            TargetMark::new(rect).show_mark(ui);
            io.target_shown = true;
        }
        if !marks.is_empty() || picking {
            let mut outlines = PlaceMarks::new(marks).zoom(zoom).picking(picking);
            if let Some(tag) = tag {
                outlines = outlines.tag(tag);
            }
            if craft_ui::contract::clicked(&outlines.show_at(ui, room)) {
                io.out = clicked_on.or(io.out);
            }
        }
    };
    let stack = Stack::new().fill().id_salt(key);
    let stack = if zoom == 1.0 { stack } else { stack.transform(CanvasTransform::new(zoom, Vec2::ZERO)) };
    stack.show_at(ui, rect, |ui, _| body(ui));
}

/// What the sides' pick tool reads and writes in one pass.
struct PickIo {
    tool: bool,
    picked: Option<PickedPart>,
    out: Option<PickedPart>,
    /// A side already drew the issue's target mark this pass.
    target_shown: bool,
}

/// The component with id `id` in `recorded`.
fn element_at(recorded: &Recorded, id: egui::Id) -> Option<usize> {
    recorded.elements.iter().position(|element| element.id == id && element.part.is_none())
}

/// The places of `recorded` where one of `roles` shows: every component (not its parts, which carry the same trace)
/// whose style takes a role's colour in any state.
pub fn places<'r>(recorded: &'r Recorded, roles: &'r [ColorToken]) -> impl Iterator<Item = usize> + 'r {
    recorded.elements.iter().enumerate().filter_map(move |(at, element)| {
        let trace = element.trace.as_ref().filter(|_| element.part.is_none())?;
        roles.iter().any(|role| trace.names(*role)).then_some(at)
    })
}

/// The outlines of the places of `marked` in `recorded`.
fn marks(recorded: &Recorded, marked: &Marked<'_>) -> Vec<Mark> {
    let line =
        |roles: &[ColorToken], line: MarkLine| places(recorded, roles).map(move |at| Mark::new(recorded.elements[at].rect, line)).collect::<Vec<_>>();
    let mut marks = line(marked.roles, MarkLine::Dashed);
    marks.extend(line(marked.changed, MarkLine::Dotted));
    if let Some(issue) = marked.issue {
        marks.extend(line(&[issue], MarkLine::Solid));
    }
    marks
}

/// How many places of `roles` the sides' regions showed, read as a value: a bar shown before the sides gets the count
/// of this pass's records.
pub fn place_count(ctx: &Context, sides: &[Side], roles: &[ColorToken]) -> usize {
    sides.iter().filter_map(|side| inspect::recorded(ctx, side.region())).map(|recorded| places(&recorded, roles).count()).sum()
}
