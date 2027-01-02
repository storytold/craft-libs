//! [`ArtboardOverlay`]: the boards' bodies and the active board's handles, a canvas control (20.6). The boards' frames and
//! names stay the `Pasteboard`'s.

use super::{ArtboardEvent, ArtboardItem, ArtboardRules, ArtboardToolWords, Boards, KeyAct, key_events, label, resized};
use crate::geometry::artboard::drawn_rect;
use crate::geometry::slice::HANDLES;
use crate::ui::add_beside::AddSide;
use crate::ui::slice::{EdgeSnap, Run, handle_point, snapped_handle, snapped_move, whole};
use craft_behavior::geometry::{Directions, SnapKinds, SnapLine, lock_direction};
use craft_behavior::kurbo::{Point, Rect as DocRect, Vec2 as DocVec};
use craft_behavior::press::MULTI_CLICK_TIME;
use craft_behavior::{
    Axis, CancelReason, Cursor, CursorIcon, GestureId, HitLevel, HitPriority, HitShape, Intent, Metrics, NavShape, PartKey, PointerButton,
    PressPhase, Roving, Sense, resize_cursor,
};
use craft_keymap::{Chord, Key, Mods};
use craft_ui::canvas::{CanvasSpace, Pasteboard, Snap, canvas_snap, canvas_space};
use craft_ui::contract::{
    Access, Common, Component, Cx, Focus as _, MeasureCx, Meta as _, Name, NoValue, Outcome, PaintUi, PartsCx, Pointer as _, Props as _,
    Remember as _, Role, Styled as _, WordSetCx as _,
};
use craft_ui::primitives::{HandleShape, PaintShape, Span, StrokeColor, StrokeWidth, TextRun};
use craft_ui::runtime::env::Label;
use craft_ui::runtime::focus::KeyUse;
use craft_ui::style::{ComponentStyle, DataColor, Flags, HandleLook, StyleColor, StyleCx, TypeRole};
use egui::{Pos2, Rect, Response, Vec2};

/// Insert on a focused board adds one beside it, on the right.
const INSERT: Chord = Chord::plain(Key::Insert);

/// The part of one board: `BOARD.at(index)`.
const BOARD: PartKey = PartKey::new("board");

/// The name label of one board under [`ArtboardRules::move_by_label`]: `LABEL.at(index)`, over the `Pasteboard`'s name.
const LABEL: PartKey = PartKey::new("label");

/// The name inside one board's label while a second press there is the `Pasteboard`'s: `RENAMES.at(index)`.
const RENAMES: PartKey = PartKey::new("renames");

/// How far above a board's top edge its label's hit area reaches, in screen points.
const LABEL_BAND: f32 = 21.0;

/// How far from the board's left edge a label's hit area reaches at least, in screen points: past the point 100 from it.
const LABEL_LEAST: f32 = 101.0;

/// One content rect of one board under [`ArtboardRules::move_by_label`]: `CONTENT.at(content_part(index, k))`, over
/// the part of [`ArtboardItem::content`]'s rect `k` inside board `index`.
const CONTENT: PartKey = PartKey::new("content");

/// The edges of one of several selected boards under [`ArtboardRules::move_by_label`]: `EDGE.at(index)`, a press on
/// them moves the selected boards.
const EDGE: PartKey = PartKey::new("edge");

/// How far from a board's edge [`EDGE`] takes a press, in screen points.
const EDGE_REACH: f32 = 3.0;

/// The index of the part over content rect `k` of board `index`.
fn content_part(index: usize, k: usize) -> u64 {
    ((index as u64) << 32) | (k as u64 & 0xffff_ffff)
}

/// The part of one handle of the active board: `HANDLE.at(i)` with `i` an index into [`HANDLES`].
const HANDLE: PartKey = PartKey::new("handle");

/// The style of the artboard overlay.
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct ArtboardOverlayStyle {
    /// The control takes its canvas's rect.
    #[style(metrics, closed = "it is shown over the whole canvas and draws where the view puts the document")]
    metrics: Metrics,
    /// The active board's eight square resize handles.
    pub handle: HandleLook,
    /// Between a board's top edge and its name label, as the `Pasteboard` sets it.
    #[style(closed = "the `Pasteboard` paints the names; an `Adjust` of `PasteboardStyle::name_gap` changes both")]
    name_gap: f32,
    /// The outline of the boards a move lines up, unless the app gives its smart guide colour.
    pub smart: StyleColor,
}

/// What the control reports.
#[derive(Debug)]
#[non_exhaustive]
pub struct ArtboardOverlayOutput {
    /// The overlay's response.
    pub response: Response,
    /// What the pointer and the keys did, in order.
    pub events: Vec<ArtboardEvent>,
    /// A drag runs: the app hides the "+" buttons meanwhile.
    pub dragging: bool,
    /// While boards move, the snap lines of their edges and centre that line up with a target, for the app's smart
    /// guides: hand them to [`ArtboardTool::overlay_snapped`](super::ArtboardTool::overlay_snapped) in the same pass.
    pub snapped: Vec<SnapLine>,
    /// While boards move and line up with something, with View > Show > Smart Guides on: the moving boards' bounds
    /// where they are now, then each other board they line up with. The overlay outlines them.
    pub outlined: Vec<DocRect>,
}

impl Outcome for ArtboardOverlayOutput {
    type Value = NoValue;

    fn response(&self) -> &Response {
        &self.response
    }
}

/// Shift during a label drag: holds the move to the horizontal or the vertical axis, whichever the pointer went further
/// along. Only a Shift that goes down after the press counts; one held at the press does nothing until it is released.
#[derive(Clone, Copy, Debug)]
pub(super) struct ShiftLock {
    /// A Shift that goes down from now on locks.
    pub(super) armed: bool,
    /// The last locked offset: its axis holds near the diagonal, as in the Move tool.
    pub(super) locked: Option<DocVec>,
}

impl ShiftLock {
    /// The move of `rect` for the pointer's offset `by`, in whole pixels: locked while Shift is held, then snapped
    /// through `snap` along the axes it is free on.
    pub(super) fn moved(&mut self, on_label: bool, rect: DocRect, by: DocVec, shift: bool, snap: &EdgeSnap<'_>) -> DocVec {
        self.armed |= on_label && !shift;
        if !(self.armed && shift) {
            self.locked = None;
            return whole(snapped_move(rect, by, snap));
        }
        let locked = lock_direction(by, self.locked, Directions::Four);
        self.locked = Some(locked);
        // The locked axis does not snap: its lookups keep the unsnapped coordinate, so a guide's extent on the free axis
        // is judged where the box really lands, not where a snap on the locked axis would have taken it.
        let held = move |along: Axis| if along == Axis::Y { locked.x == 0.0 } else { locked.y == 0.0 };
        let free = EdgeSnap::new(
            move |along, at, across| if held(along) { at } else { (snap.at)(along, at, across) },
            move |along, at, across, moved| held(along) || (snap.holds)(along, at, across, moved),
        );
        let snapped = whole(snapped_move(rect, locked, &free));
        DocVec::new(if locked.x == 0.0 { 0.0 } else { snapped.x }, if locked.y == 0.0 { 0.0 } else { snapped.y })
    }
}

/// What a press took, kept from its press to its release.
#[derive(Clone, Debug, Default)]
enum Held {
    /// A press on a board that does not move (a locked board, a double click).
    #[default]
    Hold,
    /// The boards `indices` move; a click that stays a click narrows a larger selection to `narrow`, and one on a
    /// selected board's name label reports that board again. `by` is the move shown now. `names` are the
    /// names of all boards as last seen, and `rects` the rect at the press of each of `indices` ([`Held::end_lost`]).
    Move {
        indices: Vec<usize>,
        names: Vec<String>,
        rects: Vec<DocRect>,
        copy: bool,
        narrow: Option<usize>,
        rect: DocRect,
        run: Run<DocVec>,
        start: Point,
        by: Option<DocVec>,
        lock: ShiftLock,
    },
    /// Board `index`, whose rect was `rect` at the press, resized by `handle`; `name` and `count` are its name and the
    /// number of boards then ([`Held::end_lost`]).
    Resize { index: usize, name: String, count: usize, rect: DocRect, handle: [i8; 2], run: Run<DocRect> },
    /// Shift-press inside board `toggle`: a new board when it drags, else the board toggles in the selection.
    New { toggle: usize, run: Run<DocRect>, start: Point },
}

impl Held {
    /// The press rests before it drags: with Shift up on a label, a Shift that goes down from now on locks the move.
    fn rests(&mut self, on_label: bool, shift: bool) {
        if let Self::Move { lock, .. } = self {
            lock.armed |= on_label && !shift;
        }
    }

    /// The press is a resize.
    fn resizes(&self) -> bool {
        matches!(self, Held::Resize { .. })
    }

    /// Ends a resize or a move whose boards can take it no longer: one is locked since the press, or its index may name
    /// another board or none. Returns its `Cancel` when it had begun; the rest of the press does nothing.
    fn end_lost(&mut self, items: &[ArtboardItem]) -> Option<ArtboardEvent> {
        let lost = match self {
            Held::Resize { index, name, count, .. } => {
                items.len() != *count || items.get(*index).is_none_or(|item| item.locked || item.name != *name)
            }
            // A renamed board goes on moving, and so does one the app shows where the drag has it, or both. A board with
            // another name is another board when it stands at neither place, or when its name was that of a board
            // elsewhere that has lost it: the two changed places. The names seen last are kept, so a board renamed once
            // is known by its new name afterwards.
            Held::Move { indices, names, rects, by, .. } => {
                let by = by.unwrap_or(DocVec::ZERO);
                let came_from_elsewhere = |name: &String| names.iter().zip(items).any(|(seen, item)| seen == name && item.name != *name);
                let lost = items.len() != names.len()
                    || indices.iter().zip(rects.iter()).any(|(&index, rect)| {
                        let Some(item) = items.get(index).filter(|item| !item.locked) else { return true };
                        let renamed = names.get(index) != Some(&item.name);
                        renamed && ((item.rect != *rect && item.rect != *rect + by) || came_from_elsewhere(&item.name))
                    });
                if !lost {
                    for (seen, item) in names.iter_mut().zip(items).filter(|(seen, item)| **seen != item.name) {
                        seen.clone_from(&item.name);
                    }
                }
                lost
            }
            Held::Hold | Held::New { .. } => false,
        };
        if !lost {
            return None;
        }
        let reason = CancelReason::HostChanged;
        match std::mem::take(self) {
            Held::Resize { index, run, .. } => run.cancel(reason).map(|event| ArtboardEvent::Resize { index, event }),
            Held::Move { indices, copy, run, .. } => run.cancel(reason).map(|event| ArtboardEvent::Move { indices, event, copy }),
            Held::Hold | Held::New { .. } => None,
        }
    }

    fn began(&self) -> bool {
        match self {
            Held::Move { run, .. } => run.began(),
            Held::Resize { run, .. } | Held::New { run, .. } => run.began(),
            Held::Hold => false,
        }
    }
}

/// The board whose name label (the text itself) the latest press landed on, and when: its second press in a double
/// click is left to the `Pasteboard`'s name beneath.
#[derive(Clone, Debug, Default)]
struct LabelPressed(Option<(usize, f64)>);

/// The boards of a canvas, taken by the pointer and the keyboard.
///
/// - A press in a board selects it; a drag moves it with its contents in whole pixels (the canvas's snapping applies
///   to the boards' edges); a locked board selects and never moves. Under [`ArtboardRules::move_by_label`] a press on
///   a board's name label or on its [`content`](ArtboardItem::content) does the same, and a press inside a board off
///   its content is left to the canvas's tool (the [`ArtboardTool`](super::ArtboardTool) reports `HandOff`). Shift
///   pressed during a drag of the label keeps the move on the horizontal or the vertical axis. The
///   second press of a double click on the label is left to the `Pasteboard`'s name beneath (its rename). A
///   click on a selected board's label reports `Select` as well, on its release (a locked board's on the press): an app
///   may show a board as selected for a layer inside it, and the click picks the board itself. The active board's eight
///   handles resize it (Shift on a corner keeps proportions, also when Shift goes down mid-drag; Alt about the centre).
///   Without [`ArtboardRules::multi_select`], several selected boards move together, also by their edges, and show no handles.
/// - Under [`ArtboardRules`]: Shift-click toggles a board, Shift-drag inside a board draws a new one, Alt-drag moves a
///   copy, a double click reports `OpenOptions`.
/// - The boards, then the active board's handles, are one Tab stop. On a focused part the arrows move the selected
///   boards by the rules' step (Shift ten times), Alt and the arrows resize from the end edges, Delete reports `Delete`,
///   Enter `OpenOptions`, Insert `AddBeside` on the right of the picked board (the active one while a handle is
///   picked).
/// - Cursors: the move arrow over a board, [`resize_cursor`] over the handles.
#[derive(craft_ui::contract::Component, craft_ui::contract::Props)]
#[component(canvas_control)]
pub struct ArtboardOverlay<'a> {
    #[common]
    common: Common,
    items: &'a [ArtboardItem],
    selected: &'a [usize],
    /// Which product's rules the control follows.
    #[prop]
    rules: ArtboardRules,
    /// The outline colour of the boards a move lines up (an app's "Smart Guide Color" preference), in place of the
    /// theme's smart guide colour.
    #[prop]
    smart_guide_color: Option<DataColor>,
    /// Where each board's name shows this pass ([`name_rect`]).
    names: Vec<Option<Rect>>,
    /// Only the boards' name labels take a press and show this cursor: for an app's move tool, which makes the Artboard
    /// tool current when a label reports `Select`. Every press on a label reports it and drags that board alone,
    /// whatever `selected` and the rules say. Show the overlay under the same id with the Artboard tool's own setup from
    /// the next pass on, and the press goes on there as a drag of the board. The boards' bodies, content and handles are
    /// not declared, so every other press stays the canvas tool's.
    #[prop]
    labels_only: Option<Cursor>,
    events: Vec<ArtboardEvent>,
    dragging: bool,
    snapped: Vec<SnapLine>,
    outlined: Vec<DocRect>,
}

impl<'a> ArtboardOverlay<'a> {
    /// The overlay named `label` over `items`, with the boards `selected` (the active board first).
    pub fn new(label: impl Into<Label>, items: &'a [ArtboardItem], selected: &'a [usize]) -> Self {
        ArtboardOverlay {
            common: Common::new(),
            items,
            selected,
            rules: ArtboardRules::PHOTOSHOP,
            smart_guide_color: None,
            names: Vec::new(),
            labels_only: None,
            events: Vec::new(),
            dragging: false,
            snapped: Vec::new(),
            outlined: Vec::new(),
        }
        .label(label)
    }

    /// The boards; under `labels_only` none counts as selected.
    fn boards(&self) -> Boards<'a> {
        Boards { items: self.items, selected: if self.labels_only.is_some() { &[] } else { self.selected } }
    }

    /// Where each board's name shows ([`name_rect`]). Every selected board is taken as one the `Pasteboard` marks
    /// active (its name semibold), also under `labels_only`, which only empties [`Self::boards`]'s selection.
    fn name_rects(&self, cx: &PartsCx<'_, Self>, view: &craft_behavior::CanvasView) -> Vec<Option<Rect>> {
        self.items.iter().enumerate().map(|(index, item)| name_rect(cx, view, item, self.selected.contains(&index))).collect()
    }

    /// What a press follows; under `labels_only` no Shift or double click has a meaning of its own.
    fn press_rules(&self) -> ArtboardRules {
        let own = self.labels_only.is_none();
        ArtboardRules { multi_select: own && self.rules.multi_select, open_on_double_click: own && self.rules.open_on_double_click, ..self.rules }
    }

    /// The board the handles are on: the active one, unless it is locked or, without
    /// [`ArtboardRules::multi_select`], one of several selected ones.
    fn handles_shown(&self) -> Option<usize> {
        self.boards().active().filter(|&i| !self.moves_as_one() && !self.items[i].locked)
    }

    /// Several boards are selected and the rules let none of them be resized alone.
    fn moves_as_one(&self) -> bool {
        !self.rules.multi_select && self.boards().selected.len() > 1
    }

    fn pointer(&mut self, cx: &mut Cx<'_, Self>, space: &CanvasSpace, snap: Option<&Snap>) {
        let words = cx.words::<ArtboardToolWords>();
        let boards = self.boards();
        let rules = self.press_rules();
        let mut held: Held = cx.press_slot::<Held>().clone().unwrap_or_default();
        let mut live = cx.press_slot::<Held>().is_some();
        self.events.extend(held.end_lost(self.items));
        let snapping = |mods: Mods| {
            EdgeSnap::new(
                move |along: Axis, position: f64, across: (f64, f64)| {
                    snap.map_or(position, |snap| snap.apply_at(along, position, across, mods, SnapKinds::ALL))
                },
                move |along: Axis, position: f64, across: (f64, f64), moved: (f64, f64)| {
                    snap.is_none_or(|snap| snap.holds_over(along, position, across, moved, mods, SnapKinds::ALL))
                },
            )
        };
        let items = self.items;
        let pressed = (0..items.len()).flat_map(|index| {
            let contents = (0..items[index].content.len()).map(move |k| (index, CONTENT.at(content_part(index, k))));
            [BOARD, LABEL, EDGE].map(|key| (index, key.at(index as u64))).into_iter().chain(contents)
        });
        for (index, part) in pressed {
            let Some(result) = cx.part_if_declared(part) else { continue };
            let press = result.press;
            let item = &self.items[index];
            match press.phase {
                PressPhase::Down { start, .. } if start.button == PointerButton::Primary => {
                    let at = space.view.to_doc(start.origin);
                    let mods = press.mods;
                    live = true;
                    held = Held::Hold;
                    // Only the name itself is the `Pasteboard`'s to rename; the hit area beside it is the overlay's alone.
                    let on_name = part.key == LABEL && self.names.get(index).copied().flatten().is_some_and(|name| name.contains(start.origin));
                    *cx.memory::<LabelPressed>() = LabelPressed(on_name.then_some((index, start.time)));
                    if on_name {
                        // The pass after the double-click time restores the label.
                        craft_ui::runtime::frame::request_repaint_after(&cx.response.ctx, MULTI_CLICK_TIME + 0.05);
                    }
                    if rules.multi_select && mods.shift {
                        let run = Run::new(mint(cx), label(&words.new_board), DocRect::from_origin_size(at, (0.0, 0.0)));
                        held = Held::New { toggle: index, run, start: at };
                    } else if rules.open_on_double_click && press.double_pressed() {
                        self.events.push(ArtboardEvent::OpenOptions { index });
                    } else if item.locked {
                        // As below, a press on the name picks the board itself; it cannot become a move.
                        if boards.selected != [index] || part.key == LABEL {
                            self.events.push(ArtboardEvent::Select { indices: vec![index], mods });
                        }
                    } else {
                        let mut indices = vec![index];
                        let mut narrow = None;
                        if boards.selected.contains(&index) {
                            if boards.selected.len() > 1 {
                                indices = boards.movable();
                                narrow = Some(index);
                            } else if part.key == LABEL {
                                // The app may show a board as selected for a layer inside it: a click on the name
                                // picks the board itself.
                                narrow = Some(index);
                            }
                        } else {
                            self.events.push(ArtboardEvent::Select { indices: vec![index], mods });
                        }
                        let rect = union(self.items, &indices);
                        let run = Run::new(mint(cx), label(&words.move_board), DocVec::ZERO);
                        let rects = indices.iter().filter_map(|&i| self.items.get(i)).map(|item| item.rect).collect();
                        held = Held::Move {
                            indices,
                            names: self.items.iter().map(|item| item.name.clone()).collect(),
                            rects,
                            copy: rules.alt_copies && mods.alt,
                            narrow,
                            rect,
                            run,
                            start: at,
                            by: None,
                            lock: ShiftLock { armed: part.key == LABEL && !mods.shift, locked: None },
                        };
                    }
                }
                PressPhase::Held { .. } => held.rests(part.key == LABEL, press.mods.shift),
                PressPhase::DragStart { pos, .. } | PressPhase::Drag { pos, .. } => {
                    // A drag is no click: the next press on the label starts no double click.
                    *cx.memory::<LabelPressed>() = LabelPressed::default();
                    let to = space.view.to_doc(pos);
                    match &mut held {
                        Held::Move { indices, copy, rect, run, start, by: shown, lock, .. } => {
                            let by = lock.moved(part.key == LABEL, *rect, to - *start, press.mods.shift, &snapping(press.mods));
                            self.events.extend(run.follow(by).into_iter().map(|event| ArtboardEvent::Move {
                                indices: indices.clone(),
                                event,
                                copy: *copy,
                            }));
                            *shown = run.began().then_some(by);
                        }
                        Held::New { run, start, .. } => {
                            let rect = drawn_rect(*start, to);
                            if rect.width() >= 1.0 && rect.height() >= 1.0 {
                                self.events.extend(run.follow(rect).into_iter().map(ArtboardEvent::Draw));
                            }
                        }
                        _ => {}
                    }
                }
                PressPhase::Release { pos, click, .. } => {
                    let to = space.view.to_doc(pos);
                    let mods = press.mods;
                    match std::mem::take(&mut held) {
                        Held::Move { indices, copy, narrow, rect, run, start, mut lock, .. } => {
                            if run.began() {
                                let by = lock.moved(part.key == LABEL, rect, to - start, mods.shift, &snapping(mods));
                                self.events.extend(run.commit(by).into_iter().map(|event| ArtboardEvent::Move {
                                    indices: indices.clone(),
                                    event,
                                    copy,
                                }));
                            } else if let Some(only) = narrow.filter(|_| click) {
                                self.events.push(ArtboardEvent::Select { indices: vec![only], mods });
                            }
                        }
                        Held::New { toggle, run, start } => {
                            let rect = drawn_rect(start, to);
                            if run.began() && rect.width() >= 1.0 && rect.height() >= 1.0 {
                                self.events.extend(run.commit(rect).into_iter().map(ArtboardEvent::Draw));
                            } else if let Some(event) = run.cancel(CancelReason::Dismissed) {
                                self.events.push(ArtboardEvent::Draw(event));
                            } else {
                                let mut indices = self.selected.to_vec();
                                match indices.iter().position(|&k| k == toggle) {
                                    Some(at) => drop(indices.remove(at)),
                                    None => indices.insert(0, toggle),
                                }
                                self.events.push(ArtboardEvent::Select { indices, mods });
                            }
                        }
                        _ => {}
                    }
                    live = false;
                }
                PressPhase::Cancel { reason, .. } => {
                    match std::mem::take(&mut held) {
                        Held::Move { indices, copy, run, .. } => {
                            if let Some(event) = run.cancel(reason.into()) {
                                self.events.push(ArtboardEvent::Move { indices, event, copy });
                            }
                        }
                        Held::New { run, .. } => self.events.extend(run.cancel(reason.into()).map(ArtboardEvent::Draw)),
                        _ => {}
                    }
                    live = false;
                }
                _ => {}
            }
        }
        // A resize that began stays followed to its release or cancel when the handles are no longer shown (several
        // boards selected since): the press still reads its handle's result.
        let shown = self.handles_shown();
        if shown.is_some() || held.resizes() {
            for (h, handle) in HANDLES.into_iter().enumerate() {
                let Some(result) = cx.part_if_declared(HANDLE.at(h as u64)) else { continue };
                let press = result.press;
                match press.phase {
                    PressPhase::Down { start, .. } if start.button == PointerButton::Primary => {
                        let Some(active) = shown else { continue };
                        let ArtboardItem { ref name, rect, .. } = self.items[active];
                        let run = Run::new(mint(cx), label(&words.resize_board), rect);
                        held = Held::Resize { index: active, name: name.clone(), count: self.items.len(), rect, handle, run };
                        live = true;
                    }
                    PressPhase::DragStart { pos, .. } | PressPhase::Drag { pos, .. } => {
                        if let Held::Resize { index, rect, handle, run, .. } = &mut held {
                            let now = resize_to(&space.view, *rect, *handle, pos, press.mods, &snapping(press.mods));
                            self.events.extend(run.follow(now).into_iter().map(|event| ArtboardEvent::Resize { index: *index, event }));
                        }
                    }
                    PressPhase::Release { pos, .. } => {
                        if let Held::Resize { index, rect, handle, run, .. } = std::mem::take(&mut held)
                            && run.began()
                        {
                            let now = resize_to(&space.view, rect, handle, pos, press.mods, &snapping(press.mods));
                            self.events.extend(run.commit(now).into_iter().map(|event| ArtboardEvent::Resize { index, event }));
                        }
                        live = false;
                    }
                    PressPhase::Cancel { reason, .. } => {
                        if let Held::Resize { index, run, .. } = std::mem::take(&mut held) {
                            self.events.extend(run.cancel(reason.into()).map(|event| ArtboardEvent::Resize { index, event }));
                        }
                        live = false;
                    }
                    _ => {}
                }
            }
        }
        self.dragging = live && held.began();
        if live && let Held::Move { indices, rect, by: Some(by), .. } = &held {
            self.line_up(indices, *rect + *by, snap, craft_ui::runtime::pointer::mods(&cx.response.ctx));
        }
        *cx.press_slot::<Held>() = live.then_some(held);
    }

    /// The smart guides of the boards `indices` moved to `moved`: the snap lines of its edges and centre on a target,
    /// and with Smart Guides on the outlines of the moved boards and of each other board a line runs through.
    fn line_up(&mut self, indices: &[usize], moved: DocRect, snap: Option<&Snap>, mods: Mods) {
        let Some(snap) = snap else { return };
        self.snapped = snap.aligned(moved, mods);
        if self.snapped.is_empty() || !snap.options().smart_guides {
            return;
        }
        self.outlined.push(moved);
        for (index, item) in self.items.iter().enumerate() {
            let rect = item.rect.abs();
            if !indices.contains(&index) && self.snapped.iter().any(|line| lines_up(rect, line)) {
                self.outlined.push(rect);
            }
        }
    }

    fn keys(&mut self, cx: &mut Cx<'_, Self>, space: &CanvasSpace) {
        let words = cx.words::<ArtboardToolWords>();
        let focused = cx.active_part().filter(|part| part.key == BOARD || part.key == HANDLE);
        // Focus arriving on a board by a key or a request selects it; a press selects by its own rule.
        let arrived = cx.focus_arrived_by_key().is_some_and(|part| part.key == BOARD);
        let Some(part) = focused else { return };
        if arrived
            && part.key == BOARD
            && let Some(index) = part.index.map(|i| i as usize).filter(|&i| i < self.items.len())
            && self.selected != [index]
            && self.events.is_empty()
        {
            self.events.push(ArtboardEvent::Select { indices: vec![index], mods: Mods::NONE });
        }
        let boards = self.boards();
        let mut acts = Vec::new();
        if let Some((direction, mods)) = cx.intents().take_nudge() {
            let doc = space.view.unmap_vec(direction);
            let unit = doc / doc.hypot().max(f64::EPSILON);
            acts.push(KeyAct::Nudge { direction: DocVec::new(unit.x.round(), unit.y.round()), mods });
        }
        if cx.intents().take_exact(&Intent::delete(true, craft_behavior::Granularity::Unit))
            || cx.intents().take_exact(&Intent::delete(false, craft_behavior::Granularity::Unit))
        {
            acts.push(KeyAct::Delete);
        }
        if cx.intents().take(Intent::Submit) {
            acts.push(KeyAct::Submit);
        }
        for act in acts {
            self.events.extend(key_events(&boards, &self.rules, act, &words));
        }
        let picked = if part.key == BOARD { part.index.map(|i| i as usize) } else { boards.active() };
        if cx.take_claimed(INSERT)
            && let Some(index) = picked.filter(|&i| i < self.items.len())
        {
            self.events.push(ArtboardEvent::AddBeside { index, side: AddSide::Right, copy: false });
        }
    }
}

/// Where the `Pasteboard` shows board `item`'s name: a caption above the board's top-left corner on screen, as wide
/// as the name (elided to the board's width); `None` while the board is narrower than the name's readable least, when
/// the `Pasteboard` shows no name.
fn name_rect(cx: &PartsCx<'_, ArtboardOverlay<'_>>, view: &craft_behavior::CanvasView, item: &ArtboardItem, active: bool) -> Option<Rect> {
    let rect = item.rect.abs();
    let name = Span::new(&item.name);
    let run = TextRun::spans(vec![if active { name.strong() } else { name }]).role(TypeRole::Caption).elide();
    let quad = view.quad(rect);
    let width = quad.iter().map(|p| p.x).fold(f32::NEG_INFINITY, f32::max) - quad.iter().map(|p| p.x).fold(f32::INFINITY, f32::min);
    if item.name.is_empty() || width < cx.least(&run).width {
        return None;
    }
    let size = cx.layout_at(&run, width).size();
    let corner = view.to_screen(Point::new(rect.x0, rect.y0));
    Some(Rect::from_min_size(Pos2::new(corner.x, corner.y - cx.style.name_gap - size.y), size))
}

/// The hit area of board `item`'s name label, whose name shows at `name`: the band above the board's top edge, from just
/// right of its left edge over a third of its width, at least [`LABEL_LEAST`] and at least the name, never past its right
/// edge. The board's own edges are not in it. In a turned or mirrored view, where the band above the corner can lie on
/// the board, the name alone.
fn label_area(view: &craft_behavior::CanvasView, item: &ArtboardItem, name: Rect) -> Rect {
    let rect = item.rect.abs();
    let corner = view.to_screen(Point::new(rect.x0, rect.y0));
    if view.flip_x || view.rotation.rem_euclid(360.0) != 0.0 {
        return name;
    }
    let width = view.to_screen(Point::new(rect.x1, rect.y0)).x - corner.x;
    let reach = (width / 3.0).max(LABEL_LEAST).max(name.right() - corner.x).min(width);
    Rect::from_min_max(Pos2::new(corner.x + 1.0, corner.y - LABEL_BAND.max(corner.y - name.top())), Pos2::new(corner.x + reach, corner.y))
}

/// `area` as a shape without its right and bottom edges: a press on the board's top row, or on the first point past the
/// reach, is not in it. `hole` is cut out of it: the polygon runs around the area, then around the hole, and is filled
/// even-odd.
fn half_open(area: Rect, hole: Option<Rect>) -> HitShape {
    let around = |rect: Rect| [rect.left_top(), rect.right_top(), rect.right_bottom(), rect.left_bottom(), rect.left_top()];
    let mut points = around(area).to_vec();
    if let Some(hole) = hole.map(|hole| hole.intersect(area)).filter(|hole| hole.is_positive()) {
        points.extend(around(hole));
    }
    HitShape::Polygon(points)
}

/// A gesture id no gesture of this context has had.
fn mint<C: Component>(cx: &Cx<'_, C>) -> GestureId {
    craft_ui::runtime::edit::next_gesture_id(&cx.response.ctx)
}

/// The bounding rect of the boards `indices`.
fn union(items: &[ArtboardItem], indices: &[usize]) -> DocRect {
    indices.iter().filter_map(|&i| items.get(i)).map(|item| item.rect.abs()).reduce(|a, b| a.union(b)).unwrap_or(DocRect::ZERO)
}

/// Whether `line` runs through an edge or the centre of `rect` on its axis and reaches `rect` along its span.
fn lines_up(rect: DocRect, line: &SnapLine) -> bool {
    let ((lo, hi), (a, b)) = if line.along == Axis::Y { ((rect.x0, rect.x1), (rect.y0, rect.y1)) } else { ((rect.y0, rect.y1), (rect.x0, rect.x1)) };
    let reached = line.span.is_none_or(|(from, to)| from <= b && a <= to);
    reached && [lo, hi, (lo + hi) / 2.0].iter().any(|at| (at - line.position).abs() < 1e-6)
}

/// `rect` with `handle` dragged to the pointer at screen position `pos`, measured from the handle's own point.
fn resize_to(view: &craft_behavior::CanvasView, rect: DocRect, handle: [i8; 2], pos: Pos2, mods: Mods, snap: &EdgeSnap<'_>) -> DocRect {
    let doc = view.to_doc(pos);
    let to = snapped_handle(rect, handle, doc, snap);
    resized(rect, handle, to - handle_point(rect, handle), mods)
}

impl Component for ArtboardOverlay<'_> {
    const ROLE: Role = Role::GROUP;
    const OVERLAYS: bool = false;
    const KEYS: KeyUse = KeyUse::CANVAS.with_moves().with_deletes().with_chrome_key(false).with_claims(&[INSERT]);
    type Style = ArtboardOverlayStyle;
    type Output = ArtboardOverlayOutput;

    fn style(cx: &StyleCx<'_>, _: ArtboardOverlayStyleKey) -> ArtboardOverlayStyle {
        let pasteboard = cx.adjusted_style(Pasteboard::style(cx, Pasteboard::new(Label::default(), &[]).style_key()));
        ArtboardOverlayStyle {
            metrics: Metrics::new(),
            handle: cx.handle(),
            name_gap: pasteboard.name_gap,
            smart: cx.color(cx.tokens.color.data.magenta),
        }
    }

    fn measure(&mut self, _: &MeasureCx<'_, Self>) -> Vec2 {
        Vec2::ZERO
    }

    /// The boards, then the active board's handles, in one roving group; the name labels alone under `labels_only`.
    fn parts(&mut self, _rect: Rect, cx: &mut PartsCx<'_, Self>) {
        let Some(space) = canvas_space(&cx.env) else { return };
        let view = space.view;
        if let Some(cursor) = &self.labels_only {
            self.names = self.name_rects(cx, &view);
            for (index, item) in self.items.iter().enumerate() {
                let Some(name) = self.names[index] else { continue };
                cx.part(LABEL.at(index as u64), half_open(label_area(&view, item, name), None))
                    .sense(Sense::DRAG | Sense::CLICK)
                    .exact_hit()
                    .priority(HitPriority::new(HitLevel::Body, 1))
                    .cursor(cursor.clone())
                    .pointer_only("the Artboard tool's own stops select and move the board");
            }
            return;
        }
        // Under `move_by_label` the board itself takes no press: one off its content is the canvas tool's.
        let board_sense = if self.rules.move_by_label { Sense::HOVER } else { Sense::DRAG | Sense::CLICK | Sense::TAKE_FOCUS };
        for (index, item) in self.items.iter().enumerate() {
            let part = cx
                .part(BOARD.at(index as u64), HitShape::Polygon(view.quad(item.rect.abs()).to_vec()))
                .sense(board_sense)
                .priority(HitPriority::new(HitLevel::Body, 0))
                .cursor(if item.locked { CursorIcon::Default } else { CursorIcon::Move })
                .focusable()
                .deletes();
            let part = if self.selected.contains(&index) { part.flags(Flags::SELECTED) } else { part };
            if self.selected.first() == Some(&index) {
                part.selected();
            }
        }
        if self.rules.move_by_label {
            for (index, item) in self.items.iter().enumerate() {
                let board = item.rect.abs();
                for (k, content) in item.content.iter().enumerate() {
                    let inside = content.abs().intersect(board);
                    if inside.width() <= 0.0 || inside.height() <= 0.0 {
                        continue;
                    }
                    // Exact: a thin content rect grown to the pointer's target would take presses off the content.
                    cx.part(CONTENT.at(content_part(index, k)), HitShape::Polygon(view.quad(inside).to_vec()))
                        .sense(Sense::DRAG | Sense::CLICK)
                        .exact_hit()
                        .priority(HitPriority::new(HitLevel::Body, 1))
                        .cursor(if item.locked { CursorIcon::Default } else { CursorIcon::Move })
                        .pointer_only("the board's own stop selects it and the arrows move it");
                }
            }
            // Where one selected board has its handles, several have edges that move them all.
            for &index in self.selected.iter().filter(|_| self.moves_as_one()) {
                let Some(item) = self.items.get(index) else { continue };
                cx.part(EDGE.at(index as u64), HitShape::polyline_within(view.quad(item.rect.abs()).to_vec(), true, EDGE_REACH))
                    .sense(Sense::DRAG | Sense::CLICK)
                    .exact_hit()
                    .priority(HitPriority::new(HitLevel::Body, 1))
                    .cursor(if item.locked { CursorIcon::Default } else { CursorIcon::Move })
                    .pointer_only("the board's own stop selects it and the arrows move it");
            }
            // A label hidden while a press is open (zoomed out, renamed to nothing) stays declared, empty, at the
            // board's corner: the press on it still gets its release or cancel, and no new press lands on it.
            let held = cx.press_slot::<Held>().is_some();
            // The second press of a double click on the label is the `Pasteboard`'s name's beneath (its rename field,
            // its `name_clicked`): a press goes to the shapes of the pass before it, so once the first press of the
            // double click is over, the name is cut out of its label until the double-click time has passed.
            let frame = craft_ui::runtime::pointer::frame(cx.ui.ctx());
            let after_press = !held || frame.release.is_some();
            let again =
                cx.recall::<LabelPressed>().0.filter(|&(_, time)| after_press && frame.time - time <= MULTI_CLICK_TIME).map(|(index, _)| index);
            self.names = self.name_rects(cx, &view);
            for (index, item) in self.items.iter().enumerate() {
                let area = match self.names[index] {
                    Some(name) => label_area(&view, item, name),
                    None if held => Rect::from_min_size(view.to_screen(Point::new(item.rect.abs().x0, item.rect.abs().y0)), Vec2::ZERO),
                    None => continue,
                };
                let cursor = if item.locked { CursorIcon::Default } else { CursorIcon::Move };
                let renames = self.names[index].filter(|_| again == Some(index));
                if let Some(name) = renames {
                    // Only the cursor: the press goes to the `Pasteboard`'s name beneath.
                    cx.part(RENAMES.at(index as u64), name)
                        .sense(Sense::HOVER)
                        .exact_hit()
                        .priority(HitPriority::new(HitLevel::Body, 1))
                        .cursor(cursor)
                        .pointer_only("the `Pasteboard`'s name beneath takes the press");
                }
                // Exact: grown to the pointer's target size it would reach into the board and past its right edge.
                cx.part(LABEL.at(index as u64), half_open(area, renames))
                    .sense(Sense::DRAG | Sense::CLICK)
                    .exact_hit()
                    .priority(HitPriority::new(HitLevel::Body, 1))
                    .cursor(cursor)
                    .pointer_only("the board's own stop selects it and the arrows move it");
            }
        }
        if let Some(active) = self.handles_shown() {
            let radius = cx.style.handle.side / 2.0;
            for (h, handle) in HANDLES.into_iter().enumerate() {
                let at = view.to_screen(handle_point(self.items[active].rect.abs(), handle));
                cx.part(HANDLE.at(h as u64), HitShape::circle(at, radius))
                    .sense(Sense::DRAG | Sense::TAKE_FOCUS)
                    .priority(HitPriority::new(HitLevel::Handle, 0))
                    .cursor(resize_cursor(&view, DocVec::new(f64::from(handle[0]), f64::from(handle[1]))))
                    .focusable()
                    .deletes();
            }
        }
        if !self.items.is_empty() {
            cx.roving(Roving::new(NavShape::Flat).page(Some(1)));
        }
    }

    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        let Some(space) = canvas_space(&cx.env) else { return };
        let snap = canvas_snap(&cx.env);
        self.pointer(cx, &space, snap.as_ref());
        self.keys(cx, &space);
    }

    fn paint(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        let Some(space) = canvas_space(&cx.env) else { return };
        let draw = ui.draw();
        let smart: StrokeColor = match self.smart_guide_color {
            Some(color) => color.into(),
            None => cx.style.smart.into(),
        };
        for rect in &self.outlined {
            draw.stroke(&PaintShape::Polygon(space.view.quad(*rect).to_vec()), StrokeWidth::Thin, smart);
        }
        let Some(active) = self.handles_shown() else { return };
        let look = &cx.style.handle;
        for (h, handle) in HANDLES.into_iter().enumerate() {
            let at = space.view.to_screen(handle_point(self.items[active].rect.abs(), handle));
            let square = look.outline(HandleShape::Square, at, look.side);
            draw.fill(&square, cx.resolve_part(HANDLE.at(h as u64), &look.fill));
            draw.stroke(&square, look.rim(), look.stroke);
        }
    }

    /// One node per board and per handle of the active board.
    fn access(&self, access: &mut Access, cx: &Cx<'_, Self>) {
        if self.labels_only.is_some() {
            return;
        }
        let words = cx.words::<ArtboardToolWords>();
        let format = cx.format();
        let count = |value: f64| format.number_ungrouped(value, 0);
        for (index, item) in self.items.iter().enumerate() {
            let r = item.rect.abs();
            let name = words.board.fill(&[
                ("index", &count((index + 1) as f64)),
                ("width", &count(r.width())),
                ("height", &count(r.height())),
                ("x", &count(r.x0)),
                ("y", &count(r.y0)),
            ]);
            access.node(BOARD.at(index as u64), Role::BUTTON).name = Name::Text(name);
        }
        if let Some(active) = self.handles_shown() {
            for (h, handle) in HANDLES.into_iter().enumerate() {
                let at = handle_point(self.items[active].rect.abs(), handle);
                let name = match handle {
                    [-1, -1] => &words.handle_top_left,
                    [1, -1] => &words.handle_top_right,
                    [-1, 1] => &words.handle_bottom_left,
                    [1, 1] => &words.handle_bottom_right,
                    [0, -1] => &words.handle_top,
                    [0, 1] => &words.handle_bottom,
                    [-1, 0] => &words.handle_left,
                    _ => &words.handle_right,
                };
                let node = access.node(HANDLE.at(h as u64), Role::BUTTON);
                node.name = Name::Text(name.as_str().to_owned());
                node.description = Some(words.handle_at.fill(&[("x", &count(at.x)), ("y", &count(at.y))]));
            }
        }
    }

    fn finish(self, cx: Cx<'_, Self>) -> ArtboardOverlayOutput {
        ArtboardOverlayOutput {
            response: cx.response.clone(),
            events: self.events,
            dragging: self.dragging,
            snapped: self.snapped,
            outlined: self.outlined,
        }
    }
}
