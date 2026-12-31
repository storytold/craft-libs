//! The drag session (8.4): one per context. It holds the payload, the preview, the held modifiers, the operation and the
//! mark of the drop target that would take the payload, as data. The drop-target registrations of a pass resolve in the
//! next pass, like the press arena's shapes. The ghost layer paints from this data (`contract::ghost`).

use crate::runtime::egui::areas::{self, Layer};
use crate::runtime::egui::{files, pass, viewports};
use crate::runtime::env::{Env, EnvView, Label};
use crate::runtime::frame::PerViewport;
use crate::runtime::overlay::{self, LayerKeys};
use crate::runtime::pass_state;
use crate::runtime::windows::{self, DesktopPoint, WindowHost, WindowPlace};
use crate::runtime::{cursor, frame, pointer};
use crate::style::UiTokens;
use craft_behavior::dock::Zones;
use craft_behavior::keys::drop_operation;
use craft_behavior::{Buttons, CancelReason, CopyKeys, Cursor, CursorIcon, CursorPriority, DockSide, DropOperation, PointerButton, PressCancel};
use craft_keymap::Mods;
use egui::{Context, Id, Pos2, Rect, Vec2, ViewportId};
use std::any::{Any, TypeId};
use std::collections::VecDeque;
use std::marker::PhantomData;
use std::path::PathBuf;
use std::sync::Arc;

/// What the ghost layer paints beside the pointer during a drag.
#[derive(Clone, Debug, Default, PartialEq)]
#[non_exhaustive]
pub enum DragPreview {
    /// Nothing.
    #[default]
    None,
    /// A badge with a short text ("3 files").
    Badge(Label),
    /// The payload's name, on a solid chip inside the area of a region mark, as a panel or group being moved names the
    /// place it would take. An area too small for the name shows the chip beside it, and a target that names an area
    /// to keep clear ([`DropTarget::name_beside`]) shows it beside that. With no mark, nothing shows.
    Named(Label),
    /// An outline of `size` centred on the pointer, with an optional label inside its top corner: the ghost of a part
    /// dragged out of a row (a thumbnail).
    #[non_exhaustive]
    Frame {
        /// The size of the frame, in points.
        size: Vec2,
        /// A name shown inside the frame.
        label: Option<Label>,
    },
    /// The item ghost: the picture at the thumbnail size (or a name chip when there is none) by the pointer, with a
    /// verdict mark that always agrees with the cursor. Nothing paints after the release.
    #[non_exhaustive]
    Item {
        /// The picture of the dragged item.
        picture: Option<egui::TextureId>,
        /// The item's name.
        label: Label,
    },
}

impl DragPreview {
    /// The item ghost for `picture` and `label`.
    pub fn item(picture: Option<egui::TextureId>, label: Label) -> Self {
        DragPreview::Item { picture, label }
    }

    /// A frame of `size` with an optional `label`.
    pub fn frame(size: Vec2, label: Option<Label>) -> Self {
        DragPreview::Frame { size, label }
    }
}

/// The look of the drag badge, an app-wide choice at the root.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, crate::runtime::env::EnvValue, crate::contract::MemoProps)]
#[env(style)]
#[non_exhaustive]
pub enum DragBadgeLook {
    /// The badge as it is.
    #[default]
    Plain,
    /// The badge's edge shows whether the drag would land: accent edge while a target wins, the popup surface's own
    /// edge otherwise.
    Status,
}

/// A source that draws its own target outline and insertion lines for one payload type.
/// Only marks in the source window are replaced. The ghost draws the standard outline
/// in other windows because the source paints in its own window's coordinates.
/// The ghost keeps region fills, tab tints and the payload preview. The target's mark
/// remains available for hit testing, accessibility and [`mark`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, crate::runtime::env::EnvValue, crate::contract::MemoProps)]
#[env(style)]
pub struct CustomDropMark(#[memo_props(hash = "the primary drag payload type")] Option<TypeId>);

impl CustomDropMark {
    /// Use the source's own feedback when the primary payload is `P`.
    pub fn for_payload<P: Send + Sync + 'static>() -> Self {
        Self(Some(TypeId::of::<P>()))
    }
}

/// Where a drop would land, as geometry in the target's egui layer space.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub enum DropMark {
    /// An insertion line.
    #[non_exhaustive]
    Line {
        /// One end.
        from: Pos2,
        /// The other end.
        to: Pos2,
    },
    /// The payload goes into this rect.
    Into(Rect),
    /// The payload will occupy this area once dropped, such as the rect a docked panel takes beside a group.
    #[non_exhaustive]
    Region {
        /// The rect the payload takes.
        area: Rect,
        /// Where in it the payload goes in, such as the tab position of a panel joining a group.
        line: Option<[Pos2; 2]>,
    },
    /// The payload will occupy this area once dropped, as with [`DropMark::Region`], but the area itself is not painted:
    /// only the line is. Without a line nothing is marked, such as for a panel that will float; the payload's name
    /// still shows in the area.
    #[non_exhaustive]
    Slot {
        /// Where the payload's name shows: the rect the payload takes, the same size at the line for a payload that goes in
        /// between two things, or the room of the target where the payload's own rect is not known before the drop.
        area: Rect,
        /// The edge the payload goes in at, such as the side of the window a panel docks to.
        line: Option<[Pos2; 2]>,
    },
    /// The payload joins the tabs of a group: a frame around the group and a tint over its tab strip.
    #[non_exhaustive]
    Tabs {
        /// The rect of the group.
        area: Rect,
        /// The group's tab strip.
        strip: Rect,
        /// Where in the strip the payload's tab goes in.
        line: Option<[Pos2; 2]>,
    },
    /// The payload goes into one of the zones a target divides into, such as the side of a frame a panel splits. The zones
    /// show, each outlined and the one that takes the drop filled, and the payload's name at the top of the target, in the
    /// same place for every zone.
    #[non_exhaustive]
    Zones {
        /// The zones of the target under the pointer.
        zones: DropZones,
        /// The rect the payload takes, which is not painted: the mark's node has its bounds. `None` for a payload that
        /// stays in its place in the target, such as a tab that moves among the tabs of its own group; its name does not
        /// show.
        area: Option<Rect>,
        /// Where in the area the payload goes in, such as the tab position of a panel joining a group.
        line: Option<[Pos2; 2]>,
    },
    /// No mark: the target takes the drop but the ghost layer draws nothing and reports no mark node, as a window
    /// that takes OS files where the app shows no veil (L-92).
    None,
}

/// The zones of a drop target as its mark shows them ([`DropMark::Zones`]), from the value the target tests a drop with.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DropZones {
    zones: Zones,
    /// The zones that take the payload, by the order of [`ZONES`].
    takes: [bool; ZONES.len()],
    hit: DockSide,
    strip: Option<Rect>,
    view: Option<Rect>,
}

/// Every zone a target can have, the middle last.
const ZONES: [DockSide; 5] = [DockSide::Start, DockSide::End, DockSide::Top, DockSide::Bottom, DockSide::Center];

/// One shape of a [`DropZones`].
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct ZoneShape {
    /// The zone it belongs to.
    pub side: DockSide,
    /// Its corners, going around it.
    pub corners: [Pos2; 4],
    /// The drop goes into its zone.
    pub hit: bool,
}

impl DropZones {
    /// The zones of `zones` that `takes` says take the payload; the drop goes into the one at `hit`.
    pub fn new(zones: Zones, hit: DockSide, takes: impl Fn(DockSide) -> bool) -> Self {
        DropZones { zones, takes: ZONES.map(takes), hit, strip: None, view: None }
    }

    /// `strip`, the target's tab strip, takes what the middle does and shows as a part of it.
    #[must_use]
    pub fn strip(mut self, strip: Option<Rect>) -> Self {
        self.strip = strip;
        self
    }

    /// The zones show only inside `view`, such as the view of the column the target scrolls in.
    #[must_use]
    pub fn view(mut self, view: Option<Rect>) -> Self {
        self.view = view;
        self
    }

    /// The shapes of the zones that take the payload, which [`shown_in`](Self::shown_in) cuts.
    pub fn shapes(&self) -> impl Iterator<Item = ZoneShape> + '_ {
        let strip = self
            .strip
            .filter(|strip| strip.is_positive())
            .map(|strip| [strip.left_top(), strip.right_top(), strip.right_bottom(), strip.left_bottom()]);
        ZONES.into_iter().zip(self.takes).filter(|(_, takes)| *takes).flat_map(move |(side, _)| {
            let strip = strip.filter(|_| side == DockSide::Center);
            self.zones.shape(side).into_iter().chain(strip).map(move |corners| ZoneShape { side, corners, hit: side == self.hit })
        })
    }

    /// The part of the target that shows: the body its zones divide, with its tab strip.
    pub(crate) fn target(&self) -> Rect {
        let [body, _] = self.zones.rects();
        let whole = self.strip.filter(|strip| strip.is_positive()).map_or(body, |strip| body.union(strip));
        self.view.map_or(whole, |view| whole.intersect(view))
    }

    /// The view the shapes show in; `None` where all of each shows.
    pub fn shown_in(&self) -> Option<Rect> {
        self.view
    }

    /// The zones with each of their rects passed through `map`, with the same rect of `to`.
    fn moved(self, to: &Self, map: impl Fn(Rect, Rect) -> Rect) -> Self {
        let ([body, inner], [to_body, to_inner]) = (self.zones.rects(), to.zones.rects());
        let some = |rect: Option<Rect>, to: Option<Rect>| rect.map(|rect| to.map_or(rect, |to| map(rect, to)));
        DropZones {
            zones: self.zones.with_rects([map(body, to_body), map(inner, to_inner)]),
            strip: some(self.strip, to.strip),
            view: some(self.view, to.view),
            ..self
        }
    }
}

crate::stays!(Arc<crate::style::UiTokens>, DropOperation, TargetReach);

impl crate::runtime::Shift for DropMark {
    fn shifted(&self, by: &egui::RecordShift) -> Self {
        self.mapped(|point| by.pos(point))
    }

    fn snapped(&self, to: &Self, within: f32) -> Self {
        let pos = |value: Pos2, to: Pos2| crate::runtime::Shift::snapped(&value, &to, within);
        let rect = |value: Rect, to: Rect| Rect::from_min_max(pos(value.min, to.min), pos(value.max, to.max));
        let line = |value: Option<[Pos2; 2]>, to: Option<[Pos2; 2]>| match (value, to) {
            (Some([a, b]), Some([to_a, to_b])) => Some([pos(a, to_a), pos(b, to_b)]),
            _ => value,
        };
        match (self, to) {
            (DropMark::Line { from, to: end }, DropMark::Line { from: to_from, to: to_end }) => {
                DropMark::Line { from: pos(*from, *to_from), to: pos(*end, *to_end) }
            }
            (DropMark::Into(target), DropMark::Into(to_target)) => DropMark::Into(rect(*target, *to_target)),
            (DropMark::Region { area, line: at }, DropMark::Region { area: to_area, line: to_at }) => {
                DropMark::Region { area: rect(*area, *to_area), line: line(*at, *to_at) }
            }
            (DropMark::Slot { area, line: at }, DropMark::Slot { area: to_area, line: to_at }) => {
                DropMark::Slot { area: rect(*area, *to_area), line: line(*at, *to_at) }
            }
            (DropMark::Tabs { area, strip, line: at }, DropMark::Tabs { area: to_area, strip: to_strip, line: to_at }) => {
                DropMark::Tabs { area: rect(*area, *to_area), strip: rect(*strip, *to_strip), line: line(*at, *to_at) }
            }
            (DropMark::Zones { zones, area, line: at }, DropMark::Zones { zones: to_zones, area: to_area, line: to_at }) => DropMark::Zones {
                zones: zones.moved(to_zones, rect),
                area: area.map(|area| to_area.map_or(area, |to| rect(area, to))),
                line: line(*at, *to_at),
            },
            _ => *self,
        }
    }
}

impl DropMark {
    /// An insertion line from `from` to `to`.
    pub const fn line(from: Pos2, to: Pos2) -> Self {
        DropMark::Line { from, to }
    }

    /// The payload will occupy `area`.
    pub const fn region(area: Rect) -> Self {
        DropMark::Region { area, line: None }
    }

    /// The payload will occupy `area` and goes in at the line from `from` to `to`.
    pub const fn region_at(area: Rect, from: Pos2, to: Pos2) -> Self {
        DropMark::Region { area, line: Some([from, to]) }
    }

    /// The payload will occupy `area`, of which only `line` is painted.
    pub const fn slot(area: Rect, line: Option<[Pos2; 2]>) -> Self {
        DropMark::Slot { area, line }
    }

    /// The payload joins the tabs of the group at `area`, whose tab strip is `strip`, at `line`.
    pub const fn tabs(area: Rect, strip: Rect, line: Option<[Pos2; 2]>) -> Self {
        DropMark::Tabs { area, strip, line }
    }

    /// The payload goes into one of `zones` and takes `area`, at `line`.
    pub const fn zones(zones: DropZones, area: Option<Rect>, line: Option<[Pos2; 2]>) -> Self {
        DropMark::Zones { zones, area, line }
    }

    /// The mark with every point passed through `map`.
    pub(crate) fn mapped(self, map: impl Fn(Pos2) -> Pos2) -> Self {
        let rect = |rect: Rect| Rect::from_two_pos(map(rect.min), map(rect.max));
        match self {
            DropMark::Line { from, to } => DropMark::Line { from: map(from), to: map(to) },
            DropMark::Into(target) => DropMark::Into(rect(target)),
            DropMark::Region { area, line } => DropMark::Region { area: rect(area), line: line.map(|line| line.map(&map)) },
            DropMark::Slot { area, line } => DropMark::Slot { area: rect(area), line: line.map(|line| line.map(&map)) },
            DropMark::Tabs { area, strip, line } => DropMark::Tabs { area: rect(area), strip: rect(strip), line: line.map(|line| line.map(&map)) },
            DropMark::Zones { zones, area, line } => {
                DropMark::Zones { zones: zones.moved(&zones, |of, _| rect(of)), area: area.map(rect), line: line.map(|line| line.map(&map)) }
            }
            DropMark::None => DropMark::None,
        }
    }
}

/// Where a target shows the name of a [`DragPreview::Named`] payload instead of inside its mark: on a chip beside an
/// area that shows something of its own, such as a strip of icons.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct NameBeside {
    /// The area the chip stays off, in the target's egui layer space.
    pub clear: Rect,
    /// The icon before the name, which `NameBeside::icon` sets; `None` shows the name alone.
    pub(crate) icon: Option<ChipIcon>,
}

impl NameBeside {
    /// The name beside `clear`, without an icon.
    pub const fn new(clear: Rect) -> Self {
        NameBeside { clear, icon: None }
    }
}

/// The icon a [`NameBeside`] shows before the name. The drag session keeps it as a value of a type from a higher layer
/// (`primitives::IconSpec`), which the ghost layer reads back.
#[derive(Clone)]
pub(crate) struct ChipIcon {
    icon: Arc<dyn Any + Send + Sync>,
    eq: fn(&(dyn Any + Send + Sync), &(dyn Any + Send + Sync)) -> bool,
    debug: fn(&(dyn Any + Send + Sync), &mut std::fmt::Formatter<'_>) -> std::fmt::Result,
}

impl ChipIcon {
    /// `icon`, kept for the ghost layer.
    pub(crate) fn new<T: Any + Send + Sync + PartialEq + std::fmt::Debug>(icon: T) -> Self {
        fn eq<T: Any + PartialEq>(a: &(dyn Any + Send + Sync), b: &(dyn Any + Send + Sync)) -> bool {
            matches!((a.downcast_ref::<T>(), b.downcast_ref::<T>()), (Some(a), Some(b)) if a == b)
        }
        fn debug<T: Any + std::fmt::Debug>(icon: &(dyn Any + Send + Sync), f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            match icon.downcast_ref::<T>() {
                Some(icon) => icon.fmt(f),
                None => f.write_str("ChipIcon"),
            }
        }
        ChipIcon { icon: Arc::new(icon), eq: eq::<T>, debug: debug::<T> }
    }

    /// The icon, when it is a `T`.
    pub(crate) fn get<T: Any>(&self) -> Option<&T> {
        self.icon.downcast_ref::<T>()
    }
}

impl PartialEq for ChipIcon {
    fn eq(&self, other: &Self) -> bool {
        (self.eq)(&*self.icon, &*other.icon)
    }
}

impl std::fmt::Debug for ChipIcon {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        (self.debug)(&*self.icon, f)
    }
}

/// What the ghost layer paints for a target that would take the drop: its mark, and where the payload's name shows
/// when that is not inside the mark.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Marked {
    pub(crate) mark: DropMark,
    pub(crate) beside: Option<NameBeside>,
    /// The place in the target the drop lands on ([`DropTarget::place`]).
    pub(crate) place: Option<Id>,
}

impl Marked {
    /// What `target` shows for `drop`.
    pub(crate) fn of<P: ?Sized, T: DropTarget<P>>(target: &T, drop: &T::Drop) -> Self {
        Marked { mark: target.mark(drop), beside: target.name_beside(drop), place: target.place(drop) }
    }

    /// The mark and the area the name stays off with every point passed through `map`.
    fn mapped(self, map: impl Fn(Pos2) -> Pos2) -> Self {
        let beside = self.beside.map(|beside| NameBeside { clear: Rect::from_two_pos(map(beside.clear.min), map(beside.clear.max)), ..beside });
        Marked { mark: self.mark.mapped(map), beside, place: self.place }
    }
}

impl crate::runtime::Shift for NameBeside {
    fn shifted(&self, by: &egui::RecordShift) -> Self {
        NameBeside { clear: by.rect(self.clear), icon: self.icon.clone() }
    }

    fn snapped(&self, to: &Self, within: f32) -> Self {
        NameBeside { clear: self.clear.snapped(&to.clear, within), icon: self.icon.clone() }
    }
}

impl crate::runtime::Shift for Marked {
    fn shifted(&self, by: &egui::RecordShift) -> Self {
        Marked { mark: self.mark.shifted(by), beside: self.beside.shifted(by), place: self.place }
    }

    fn snapped(&self, to: &Self, within: f32) -> Self {
        Marked { mark: self.mark.snapped(&to.mark, within), beside: self.beside.snapped(&to.beside, within), place: self.place }
    }
}

/// A file the OS drags over the window or drops on it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct OsFile {
    /// The file's name; empty while the OS tells only a hovered file's type.
    pub name: String,
    /// Where the file is, on platforms that give a path.
    pub path: Option<PathBuf>,
    /// The file's media type, as far as the OS knows it.
    pub mime: String,
    /// The file's content, on platforms that give no path; read only for a dropped file.
    pub bytes: Option<Arc<[u8]>>,
    /// A dropped file the page holds by reference (`InstallSpec::drops_by_reference`, wasm32): no path and no bytes
    /// until the app resolves the handle. `None` for every native drop.
    pub handle: Option<craft_host::FileHandle>,
}

/// The payload of a drag that comes from the OS: files held over the window, then the files dropped. Targets take it
/// like any payload, with `Pointer::drop_target` or `Pointer::window_drop_target`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct OsFiles {
    /// The files, in the order the OS lists them.
    pub files: Vec<OsFile>,
}

/// What a component registers with `Pointer::drop_target`.
pub trait DropTarget<P: ?Sized> {
    /// What a drop on this target carries to the component's caller.
    type Drop;

    /// `None` rejects. `at` is the pointer in the component's egui layer space, so a target picks its sub-area (a port,
    /// a split side) from it; `op` is the operation the held modifiers pick, which a target may refuse. It is also asked
    /// while another window of the app covers the target, so it only answers: what it would show goes in
    /// [`mark`](Self::mark), or shows only while `Pointer::dragging` gives the payload.
    fn accept(&self, payload: &P, at: Pos2, op: DropOperation) -> Option<Self::Drop>;

    /// Where `drop` would land, a value the ghost layer paints.
    fn mark(&self, drop: &Self::Drop) -> DropMark;

    /// Where the name of a [`DragPreview::Named`] payload shows for `drop`, when it must stay off what the target
    /// shows at its mark (a strip of icons). `None`, the default, shows it inside a region mark.
    fn name_beside(&self, _drop: &Self::Drop) -> Option<NameBeside> {
        None
    }

    /// The place in the target that `drop` lands on, for a target of several places: while the target would take the drop,
    /// [`held_place`] gives it back, so `accept` can keep that place until the pointer is clear of its border. `None`,
    /// the default, for a target that is one place.
    fn place(&self, _drop: &Self::Drop) -> Option<Id> {
        None
    }

    /// The script key and the name of the mark of `drop` as an access node: a target registered with [`zone_target`]
    /// reports the mark it shows as a read-only node keyed so at the mark's rect, so automation reads where the drop
    /// would land in the access tree. `None`, the default, reports no node.
    fn mark_node(&self, _drop: &Self::Drop) -> Option<(Arc<str>, Label)> {
        None
    }

    /// Whether the target takes OS file drops (`OsFiles`) while a modal layer above it holds input, as an app whose
    /// alerts let files through (VectorCraft placed files dropped under its alert). By default a modal refuses them.
    fn under_modal(&self) -> bool {
        false
    }

    /// The held key that makes a drop on this target a copy: the `op` that [`accept`](Self::accept) gets, and the
    /// pointer over the target, follow it.
    fn copy_keys(&self) -> CopyKeys {
        CopyKeys::Alt
    }

    /// What this target found under `at` that made [`accept`](Self::accept) refuse `payload` (a port whose direction
    /// does not pair). A target that names a value keeps the drop from every target over a whole window
    /// ([`WindowDropTarget`]), in its own window and in the others, but not from another component's target that accepts.
    /// When the topmost target under a release no target takes refuses, the source reads this value as `DragEnd::refused`.
    /// It is asked in every pass in which `accept` refuses, so it only answers. By default a target names nothing.
    fn refusal(&self, _payload: &P, _at: Pos2) -> Option<Arc<dyn Any + Send + Sync>> {
        None
    }
}

/// What a component registers with `Pointer::window_drop_target`: a target over the whole window, optionally waiting
/// for a pointer position before it accepts.
pub trait WindowDropTarget<P> {
    /// What a drop on this target carries to the component's caller.
    type Drop;

    /// Whether this target waits for a pointer position before taking a drop.
    fn requires_pointer(&self) -> bool {
        false
    }

    /// `None` rejects. `op` is the operation the held modifiers pick, which a target may refuse. As with
    /// [`DropTarget::accept`], it is also asked while another window covers the target, and only answers.
    fn accept(&self, payload: &P, op: DropOperation) -> Option<Self::Drop>;

    /// Where `drop` would land, a value the ghost layer paints.
    fn mark(&self, drop: &Self::Drop) -> DropMark;

    /// Whether the target takes OS file drops (`OsFiles`) while a modal layer holds input, as
    /// [`DropTarget::under_modal`] says.
    fn under_modal(&self) -> bool {
        false
    }
}

/// Where a drop target lies: a rect on an egui layer, in that layer's space. A component's own target lies over its
/// visible rect on its layer; a component that takes drops over an area it does not draw (a preset browser's canvas)
/// names the area with [`DropZone::new`] and registers with [`zone_target`].
#[derive(Clone, Copy, Debug, PartialEq, crate::contract::MemoProps)]
pub struct DropZone {
    layer: Layer,
    rect: Rect,
}

impl DropZone {
    /// The zone `rect` on `layer` (the `layer_id` of the `Ui` that draws the area), in that layer's space.
    pub const fn new(layer: crate::runtime::egui::areas::Layer, rect: Rect) -> Self {
        DropZone { layer, rect }
    }

    /// The zone's rect, in its layer's space.
    pub const fn rect(&self) -> Rect {
        self.rect
    }
}

/// The window a drag moves along with the pointer when its source is a container that opens one. Targets never see
/// the pointer inside the window, so the targets under the moving unit take the drop; the container's layer is looked
/// through the same way ([`moving_layer`]).
#[derive(Clone, Copy, Default)]
struct Moving {
    viewport: Option<ViewportId>,
}

struct Session {
    source: Id,
    /// The unit the source moves.
    moving: Moving,
    /// The viewport whose pass started the session and the button whose press it follows: only that viewport's end
    /// hook reads the button, so another window repainting mid-drag does not end the session. Its release ends the
    /// session, and its window loss cancels it.
    viewport: ViewportId,
    button: PointerButton,
    payload: Arc<dyn Any + Send + Sync>,
    /// More payloads of the same drag, one per type, which targets of their types take: a collection's row drag maps
    /// to them.
    also: Vec<Arc<dyn Any + Send + Sync>>,
    preview: DragPreview,
    /// The pointer over a target stays the closed hand whatever keys are held ([`keep_hand`]).
    keeps_hand: bool,
    /// The env of the region the drag started in, which its preview paints with; `None` for files from the OS.
    env: Option<Env>,
    /// The mark of the target that would take a drop now, in screen space of the viewport that registered it.
    mark: Option<ShownMark>,
    /// The root frame in which the source viewport saw the release while a target in another window held the
    /// drop: the session lives until that window's pass takes it.
    released: Option<u64>,
    /// A same-window release, adjudicated against the layers shown in its pass, then delivered in the next.
    /// The pointer and modifiers are those of the release even if the pointer moves on before delivery.
    local_release: Option<(Option<Pos2>, Mods)>,
    /// A release that a target in another window holds: the pointer as a desktop point (`None` where the source window
    /// reported no place on the desktop) and the modifiers of the release, which that window's delivery pass reads even
    /// if the pointer, the keys or the source window moved since.
    foreign_release: Option<(Option<DesktopPoint>, Mods)>,
    /// The release of a drag whose button went up while it still waited for the last drop ([`Board::queued`]).
    let_go: Option<LetGo>,
    /// The windows other than the source's that the place of the release lay in as the button went up
    /// ([`windows_under`]). Empty until the release is kept in `foreign_release` or `let_go`.
    under_release: Vec<UnderRelease>,
    /// A target took the drop.
    taken: bool,

    /// The verdict the cursor shows: a drop here would be taken (by a target in this window or one in another). Written
    /// only where the end hook chooses the cursor, so the item ghost's mark always agrees with it.
    would_take: bool,
    /// The session carries files from the OS: no button holds it, and the OS ends it by dropping the files or
    /// taking them out of the window.
    os: bool,
    /// The root frame in which the OS dropped the files.
    dropped: Option<u64>,
    /// A file drop has arrived but no pointer position is available yet.
    waiting_for_pointer: bool,
    /// Where the OS dropped the files: the pass that takes a drop after the frame of its arrival places it there, not
    /// at a pointer that has moved on (files hovering again for a drag of their own).
    dropped_at: Option<Pos2>,
    /// Files the OS holds over the window in the pass that takes this session's drop: a drag of their own, which
    /// starts when the drop ends this session (`end_pass`).
    hovering_next: Vec<OsFile>,
    /// The root frame the session started in, the only one in which [`amend`] changes its payload.
    began: u64,
    /// The last pointer position the source viewport saw up to the release, where the release is placed (outside
    /// that window, its last position there).
    last_pointer: Option<Pos2>,
    /// Where the source window lay on the desktop when it saw `last_pointer`, so another window places the release
    /// even when the source window moves before the session ends.
    last_origin: Option<WindowPlace>,
    /// What the topmost target under the release refused, which a release no target took reports.
    refused: Option<Arc<dyn Any + Send + Sync>>,
    /// Whether only the frontmost window under the pointer takes the drop ([`front_window_only`]).
    front_window: bool,
    /// For such a session, what lay in front under the release, once the release is resolved: a window that comes to the
    /// front before the drop is delivered does not refuse it.
    released_over: Option<Front>,
}

impl Session {
    /// Whether the end of a pass of its window saw its button up: the drag is over for the user, and only its drop is on
    /// its way.
    fn is_let_go(&self) -> bool {
        self.let_go.is_some() || self.released.is_some()
    }

    /// The desktop point of a release kept for a target in another window. The outer `None` while no release is kept; the
    /// inner one where the source window reported no place on the desktop.
    fn released_at(&self) -> Option<Option<DesktopPoint>> {
        self.foreign_release.map(|(desktop, _)| desktop).or(self.let_go.map(|up| up.desktop))
    }
}

/// A window that the place of a release lay in as the button went up.
#[derive(Clone)]
struct UnderRelease {
    window: ViewportId,
    /// The place lay in the window's content, not on its frame.
    inside: bool,
    /// The windows that lay over this one there.
    over_it: Vec<ViewportId>,
}

/// What lies in front under the pointer of a session for the front window only ([`front_window_only`]).
#[derive(Clone, Copy)]
enum Front {
    /// The pointer has no known place on the desktop (Wayland tells no window position).
    Unknown,
    /// No window of the app lies there.
    NoWindow,
    Window(ViewportId),
}

impl Front {
    /// A `point` of `None` counts as outside every window while the window of the drag's `source` has a place: its
    /// pointer is not noted yet.
    fn under(ctx: &Context, source: Option<ViewportId>, point: Option<DesktopPoint>) -> Self {
        let host = WindowHost::of(ctx);
        match point {
            Some(point) => host.front_at(point).map_or(Self::NoWindow, Self::Window),
            None if source.and_then(|source| host.place(source)).is_some() => Self::NoWindow,
            None => Self::Unknown,
        }
    }

    /// Whether the running viewport takes a drop there; the source's takes one outside every window. Where the pointer has
    /// no known place, any does, as in a session for every window.
    fn takes(self, ctx: &Context) -> bool {
        let viewport = pass::current_viewport(ctx);
        match self {
            Self::Unknown => true,
            Self::NoWindow => !runs_elsewhere(ctx, viewport),
            Self::Window(front) => front == viewport,
        }
    }
}

/// The mark of the target that would take a drop, with the viewport that registered it and the tokens of the region
/// the target lies in, which the mark paints with.
#[derive(Clone)]
struct ShownMark {
    viewport: ViewportId,
    shown: Marked,
    tokens: Arc<UiTokens>,
}

/// How a session ended at a release, a drop a target took or a release no target took: the source's `drag_ended`
/// reads it in the next frame. A cancel records none.
struct Ended {
    source: Id,
    /// The payloads a reader of their type sees: the one the target took, or every payload of a drag nobody took.
    values: Vec<Arc<dyn Any + Send + Sync>>,
    /// `None` when no target took the drop.
    op: Option<DropOperation>,
    /// The release point, in screen space of `viewport`'s window.
    at: Pos2,
    /// The session's window, whose space `at` lies in.
    viewport: ViewportId,
    /// Where `viewport`'s window lay on the desktop: at the release for a release no target took or a drop taken in the
    /// source's own window or after the source's window closed, at the delivery for another drop taken in another window.
    /// Another window places `at` with it even after the source moved.
    origin: Option<WindowPlace>,
    /// What the topmost target under a release no target took refused.
    refused: Option<Arc<dyn Any + Send + Sync>>,
    /// The root frame before the one the end is read in ([`Board::record_end`]).
    frame: u64,
}

#[derive(Default)]
pub(crate) struct Board {
    session: Option<Session>,
    /// The drags that started while the drop of `session` still waited for its target, oldest first: each becomes the
    /// session once the one before it ends. Only the last one can still be held.
    queued: VecDeque<Session>,
    /// The ends still to be read or read in this frame, oldest first, no two with the same frame.
    ended: Vec<Ended>,
    /// The sessions started on this context. [`end_detached`] compares it, so a later session is not ended for an
    /// earlier one.
    started: u64,
    /// The modifiers of the stacking key whose move is being judged ([`with_key_modifiers`]).
    key_mods: Option<Mods>,
}

impl Board {
    /// The drag the user holds now: the last one waiting for the drops before it, else the session.
    fn newest(&mut self) -> Option<&mut Session> {
        self.queued.back_mut().or(self.session.as_mut())
    }

    /// Takes out [`newest`](Self::newest).
    fn take_newest(&mut self) -> Option<Session> {
        self.queued.pop_back().or_else(|| self.session.take())
    }

    /// Takes out the newest drag that `source` started.
    fn take_of(&mut self, source: Id) -> Option<Session> {
        match self.queued.iter().rposition(|drag| drag.source == source) {
            Some(at) => self.queued.remove(at),
            None => self.session.take_if(|drag| drag.source == source),
        }
    }

    /// Records how a session ended, to be read in the next frame. Two sessions can end in one frame (a drop is taken in
    /// one window, and a drag starts and ends in another): the later end is then read a frame after the earlier one, so a
    /// reader by payload type sees both.
    fn record_end(&mut self, mut ended: Ended) {
        if let Some(last) = self.ended.last() {
            ended.frame = ended.frame.max(last.frame.saturating_add(1));
        }
        self.ended.push(ended);
    }

    /// The end that is read in `frame`.
    fn end_read_in(&self, frame: u64) -> Option<&Ended> {
        self.ended.iter().find(|ended| ended.frame.saturating_add(1) == frame)
    }
}

/// A target that accepted in one pass, or refused and named what ([`TargetReach::refuses`]).
struct Registration {
    owner: Id,
    ordinal: u32,
    layer: Layer,
    /// The overlay layer whose body registered the target; `None` for the window's own content.
    scope: Option<Id>,
    shown: Marked,
    /// What a drop on the target does with the keys held now; the pointer shows it while the target wins.
    op: DropOperation,
    /// The tokens of the target's region.
    tokens: Arc<UiTokens>,
    reach: TargetReach,
}

impl Registration {
    /// What a target over a component does with the drop; `None` for one over the whole window.
    fn holds(&self) -> Option<Holds> {
        (!self.reach.window).then_some(if self.reach.refuses { Holds::Refuses } else { Holds::Takes })
    }
}

/// Where a drop target takes drops beyond its own mark, or keeps them.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct TargetReach {
    /// The target covers the whole window: any target over a component beats it.
    pub(crate) window: bool,
    /// The target takes OS files under a modal layer (`DropTarget::under_modal`).
    pub(crate) under_modal: bool,
    /// Another window of the app lies over the target's at the pointer ([`covered`]), so the target neither wins nor takes
    /// the drop. It only tells the source, which cannot know yet where the button goes up, to wait
    /// ([`waits_for_covered`]).
    pub(crate) covered: bool,
    /// The target takes no drop and keeps it from the window-wide targets ([`DropTarget::refusal`]).
    pub(crate) refuses: bool,
}

impl TargetReach {
    /// Which of the targets under the pointer has the drop: one over a component that accepts, then one that refuses, then
    /// one over the whole window.
    fn rank(self) -> u8 {
        match (self.window, self.refuses) {
            (false, false) => 2,
            (_, true) => 1,
            (true, false) => 0,
        }
    }
}

/// What a component's target does with the drop at the pointer.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Holds {
    /// It keeps the drop from the window-wide targets ([`TargetReach::refuses`]).
    Refuses,
    /// It takes the drop.
    Takes,
}

/// A viewport's registrations: this pass's, and the target that won last pass.
#[derive(Default)]
pub(crate) struct Targets {
    this: Vec<Registration>,
    /// How many targets each owner has had in this pass, accepting or not: a target's ordinal is its place among its
    /// owner's targets, so a target that stops accepting leaves the later ones their ordinals.
    asked: egui::IdMap<u32>,
    winner: Option<(Id, u32)>,
    /// What a target over a component did with the drop in that pass; `None` while only a window-wide target or none had it.
    component: Option<Holds>,
    winner_window: bool,
    /// Whether a covered target of a component, and a covered one of the whole window, would have accepted in the pass that
    /// found the winner ([`TargetReach::covered`]).
    covered: CoveredTargets,
    pointer: Option<Pos2>,
    /// The pointer of a drag from another window as the pass began, whether or not a window lies over this one there.
    under_cover: Option<Pos2>,
    /// What this pass's targets of a drag from another window were asked for as the pass began.
    asked_at: Option<Aim>,
    /// What every target was asked for in the pass that found the winner. `None` when that changed within the pass: the
    /// source window's release came between two targets.
    won_at: Option<Aim>,
    /// The targets of this pass that refused at the release, in order, with their layer position, the overlay scope they
    /// draw in and what they refused: the end hook keeps the topmost one a modal does not hold, and a later target on the
    /// same layer lies over an earlier one.
    refused: Vec<Refused>,
}

/// The kinds of covered targets that accept in a window ([`TargetReach::covered`]).
#[derive(Clone, Copy, Default)]
struct CoveredTargets {
    component: bool,
    window: bool,
}

impl CoveredTargets {
    fn among<'a>(registrations: impl IntoIterator<Item = &'a Registration>) -> Self {
        let mut kinds = Self::default();
        for registration in registrations.into_iter().filter(|registration| registration.reach.covered) {
            kinds.component |= !registration.reach.window;
            kinds.window |= registration.reach.window;
        }
        kinds
    }
}

impl Targets {
    /// Whether the winner is the target under `aim`.
    fn won_for(&self, aim: Aim) -> bool {
        self.won_at.is_some_and(|won| won.matches(aim))
    }
}

/// A target that refused at the release: its layer position, the overlay scope it draws in (`None` for one a modal
/// never holds) and what it refused.
type Refused = (usize, Option<Option<Id>>, Option<Arc<dyn Any + Send + Sync>>);

/// The pointer and the modifiers a target is asked with: those of the release once the source window saw it.
#[derive(Clone, Copy)]
struct Aim {
    /// The pointer on the desktop, which stays when the target's window moves.
    desktop: Option<DesktopPoint>,
    /// The pointer in the target's window.
    local: Option<Pos2>,
    mods: Mods,
}

impl Aim {
    /// The aim of a drag from another window in the running viewport; `None` in the source's window and without a drag.
    fn foreign(ctx: &Context) -> Option<Self> {
        let viewport = pass::current_viewport(ctx);
        let released = board(ctx, |board| {
            let session = board.session.as_ref().filter(|session| session.viewport != viewport)?;
            Some(session.released_at())
        })?;
        let desktop = released.unwrap_or_else(|| WindowHost::of(ctx).drag_point());
        Some(Aim { desktop, local: session_pointer(ctx), mods: release_mods(ctx, &pointer::frame_raw(ctx)) })
    }

    /// Whether both ask for the same place with the same keys. The place on the desktop is enough: a target found under
    /// the release keeps the drop when its window moves before the delivery.
    fn matches(self, other: Self) -> bool {
        self.mods == other.mods && (self.local == other.local || (self.desktop.is_some() && self.desktop == other.desktop))
    }
}

/// How the button of a drag that still waits for the last drop went up: every window reads it from here once the drag
/// runs, since by then the events of the release are over and the pointer, the keys and the windows may have moved on.
#[derive(Clone, Copy)]
struct LetGo {
    at: Option<Pos2>,
    /// `at` on the desktop.
    desktop: Option<DesktopPoint>,
    /// Where the window lay on the desktop at the release.
    origin: Option<WindowPlace>,
    /// What lay in front there at the release, for a drag for the front window only ([`front_window_only`]).
    front: Front,
    mods: Mods,
    /// The root frame the drag runs from, the one of the release while it still waits. Its window resolves the release in
    /// a later frame, once every other window had a pass to find the target under it.
    runs_from: u64,
}

impl LetGo {
    /// The release of `button` in the pass of its window, which lies at `origin`. `moved` is where the pointer let go of a
    /// move of that window ([`windows::note_let_go`]).
    fn of(ctx: &Context, raw: &pointer::PointerFrame, button: PointerButton, origin: Option<WindowPlace>, moved: Option<DesktopPoint>) -> Self {
        let released = raw.releases.iter().rev().find(|released| released.button == button);
        // The primary button drags a window by its title row.
        let moved = moved.filter(|_| button == PointerButton::Primary);
        let desktop = if released.is_some_and(|released| released.synthesized) {
            windows::system_point(ctx).or(moved)
        } else if moved.is_some() {
            moved
        } else {
            released.map(|released| released.pos).or(raw.pos).zip(origin).map(|(at, origin)| origin.to_desktop(at))
        };
        LetGo {
            at: release_of(ctx, raw, Some(button)).0,
            desktop,
            origin,
            front: Front::under(ctx, Some(pass::current_viewport(ctx)), desktop),
            mods: released.map_or(raw.mods, |released| released.mods),
            runs_from: pass::root_frame_nr(ctx),
        }
    }
}

fn board<R>(ctx: &Context, f: impl FnOnce(&mut Board) -> R) -> R {
    pass_state::with::<Board, _>(ctx, f)
}

/// Starts the context's drag session for `source` with `payload`, which also carries the payloads `also`, one per
/// type; `env` is the source's, which `preview` paints with beside the pointer. This is the one way code outside a
/// contract component (a plain egui widget) starts a framework drag; a component calls `Cx::start_drag`, which
/// comes here.
///
/// The session follows the pointer until the button that held it goes up. The drop target under the release that
/// accepts the payload's type (`Cx::drop_target`, a collection's drop kinds, a window-wide target) takes it; with
/// none, the drag ends with no operation. Escape cancels it. A running session stays: one per context. A container
/// shown in an OS window of its own runs in its parent's pass, but the press that starts its drag is its window's:
/// the session follows that window's pointer.
///
/// ```no_run
/// # extern crate craft_ui_contract as craft_ui;
/// use craft_ui::runtime::drag::{self, DragPreview};
/// use craft_ui::runtime::env::Env;
/// use std::sync::Arc;
///
/// /// What a library tile drags: the asset it shows.
/// struct Asset(u32);
///
/// fn tile(ui: &mut egui::Ui, rect: egui::Rect, asset: u32) {
///     let response = ui.interact(rect, ui.id().with(asset), egui::Sense::drag());
///     if response.drag_started() {
///         drag::start(ui.ctx(), response.id, &Env::of(ui).view(), Arc::new(Asset(asset)), Vec::new(), DragPreview::None);
///     }
/// }
/// ```
pub fn start(
    ctx: &Context,
    source: Id,
    env: &EnvView<'_>,
    payload: Arc<dyn Any + Send + Sync>,
    also: Vec<Arc<dyn Any + Send + Sync>>,
    preview: DragPreview,
) {
    let viewport = WindowHost::of(ctx).viewport_of(source).unwrap_or_else(|| pass::current_viewport(ctx));
    let began = pass::root_frame_nr(ctx);
    board(ctx, |board| {
        // A drop on its way to its target ends within the next frames; the new drag runs from then on, after the drags
        // that wait already.
        let waits = match board.queued.back() {
            Some(last) => last.is_let_go(),
            None => board.session.as_ref().is_some_and(|session| !session.taken && !session.os && session.is_let_go()),
        };
        if waits || (board.queued.is_empty() && board.session.as_ref().is_none_or(|session| session.taken)) {
            let buttons = pointer::buttons_of(ctx, viewport);
            let button = [PointerButton::Primary, PointerButton::Secondary, PointerButton::Middle, PointerButton::Extra1, PointerButton::Extra2]
                .into_iter()
                .find(|button| buttons.contains(Buttons::of(*button)))
                .unwrap_or(PointerButton::Primary);
            let drag = Session {
                source,
                moving: Moving { viewport: Some(viewports::viewport_id(source)) },
                viewport,
                button,
                payload,
                also,
                preview,
                keeps_hand: false,
                env: Some(env.to_env()),
                mark: None,
                released: None,
                local_release: None,
                foreign_release: None,
                let_go: None,
                under_release: Vec::new(),
                taken: false,
                would_take: false,
                os: false,
                dropped: None,
                waiting_for_pointer: false,
                dropped_at: None,
                hovering_next: Vec::new(),
                began,
                last_pointer: None,
                last_origin: None,
                refused: None,
                front_window: false,
                released_over: None,
            };
            if waits {
                board.queued.push_back(drag);
            } else {
                board.session = Some(drag);
            }
            board.started += 1;
        }
    });
    crate::runtime::egui::repaint::request(ctx);
}

/// Has the running session drop only in the frontmost window under the pointer: a target whose window is minimized, or
/// lies behind another window of the app there ([`WindowHost::covered_at`]), takes nothing, and no tab there is
/// selected by the drag resting on it. A window-wide target (`Pointer::window_drop_target`) takes a drop anywhere on its
/// window, its frame included, and the one in the source's window also takes a drop outside every window of the app. Where
/// the platform tells no window position (Wayland), targets take drops as they do without it. A root over the desktop
/// ([`WindowHost::set_root_over_desktop`]) counts as behind every other window, so its targets, those on its bars
/// included, take nothing where another window of the app lies. A source whose payload has targets in windows that
/// overlap calls it once the session started.
pub fn front_window_only(ctx: &Context) {
    board(ctx, |board| {
        if let Some(session) = board.newest() {
            session.front_window = true;
        }
    });
}

/// Whether the running session reaches the point `at` of the running viewport: always, unless it is for the front
/// window only ([`front_window_only`]) and the point is covered, or was at the release.
pub(crate) fn reaches(ctx: &Context, at: Pos2) -> bool {
    match front_window_session(ctx) {
        None => true,
        Some(None) => !WindowHost::of(ctx).covered_at(pass::current_viewport(ctx), at),
        Some(Some(front)) => front.takes(ctx),
    }
}

/// Whether the running session reaches the window-wide targets of the running viewport: always, unless it is for the
/// front window only ([`front_window_only`]) and the pointer has a known place on the desktop. Then the viewport's window
/// must be the frontmost one under the pointer, or the source's window with the pointer outside every window of the app.
pub(crate) fn reaches_window(ctx: &Context) -> bool {
    let front = match front_window_session(ctx) {
        None => return true,
        Some(Some(front)) => front,
        Some(None) => {
            let (viewport, host) = (pass::current_viewport(ctx), WindowHost::of(ctx));
            let own = if runs_elsewhere(ctx, viewport) { None } else { host.place(viewport).zip(session_pointer(ctx)) };
            Front::under(ctx, source_viewport(ctx), own.map(|(place, at)| place.to_desktop(at)).or_else(|| host.drag_point()))
        }
    };
    front.takes(ctx)
}

/// For a running session for the front window only ([`front_window_only`]), what lay in front under its release once that
/// is resolved ([`Session::released_over`]), or from the start for a drag let go before it ran ([`LetGo::front`]). `None`
/// for any other session and without one.
fn front_window_session(ctx: &Context) -> Option<Option<Front>> {
    board(ctx, |board| {
        let session = board.session.as_ref().filter(|session| session.front_window)?;
        Some(session.released_over.or(session.let_go.map(|up| up.front)))
    })
}

/// Keeps the frontmost window under the release that the source's end hook resolved in this pass, for a session for the
/// front window only. `origin` is where the source's window lies. A drag let go before it ran has its own
/// ([`LetGo::front`]): the windows may have moved since.
fn note_released_over(ctx: &Context, origin: Option<WindowPlace>) {
    let frame = pass::root_frame_nr(ctx);
    let released = board(ctx, |board| {
        let session = board.session.as_ref().filter(|session| session.let_go.is_none())?;
        (session.front_window && session.released == Some(frame) && session.released_over.is_none())
            .then_some((session.local_release, session.foreign_release))
    });
    let Some((local, foreign)) = released else { return };
    let point = match foreign {
        Some((desktop, _)) => desktop,
        None => local.and_then(|(at, _)| at).zip(origin).map(|(at, origin)| origin.to_desktop(at)),
    };
    let front = Front::under(ctx, source_viewport(ctx), point.or_else(|| WindowHost::of(ctx).drag_point()));
    board(ctx, |board| {
        if let Some(session) = &mut board.session {
            session.released_over = Some(front);
        }
    });
}

fn operation(ctx: &Context, mods: Mods, copy: CopyKeys) -> DropOperation {
    drop_operation(windows::os_of(ctx), mods, copy)
}

/// Changes the running session's payload of type `P` (or its further payload of that type) with `change`, in the frame
/// the session started only: a host completes what a drag its component started carries with what only the host knows
/// (a dock measures the panel a tab drag floats). Returns whether a payload changed; from the next frame on, the
/// payload is fixed and nothing changes.
pub fn amend<P: Clone + Send + Sync + 'static>(ctx: &Context, change: impl FnOnce(&mut P)) -> bool {
    let frame = pass::root_frame_nr(ctx);
    board(ctx, |board| {
        let Some(session) = board.newest().filter(|session| session.began == frame) else { return false };
        let slot = if session.payload.is::<P>() { Some(&mut session.payload) } else { session.also.iter_mut().find(|also| also.is::<P>()) };
        let Some(slot) = slot else { return false };
        let Some(mut payload) = slot.downcast_ref::<P>().cloned() else { return false };
        change(&mut payload);
        *slot = Arc::new(payload);
        true
    })
}

/// The pointer over a target that takes the running drag stays the closed hand, without the system's copy or link sign,
/// whatever keys are held: for a drag whose targets copy with no key and read Alt or Ctrl another way (a video editor's
/// sound alone or picture alone). Only the pointer changes, not the operation a target gets. It holds until the drag
/// ends; with no drag running nothing happens.
pub fn keep_hand(ctx: &Context) {
    board(ctx, |board| {
        if let Some(session) = board.newest() {
            session.keeps_hand = true;
        }
    });
}

/// The active drag payload of type `P`, from any viewport. For code without a `Cx`.
pub fn active<P: Send + Sync + 'static>(ctx: &Context) -> Option<Arc<P>> {
    crate::runtime::replay::note_input(ctx, crate::runtime::inputs::Input::Drag);
    active_of(ctx, TypeId::of::<P>())?.downcast::<P>().ok()
}

/// The typed payload of the running drag with the session pointer, which is right across windows and for OS drags,
/// where egui's pointer is not. A tracked input (`Input::Drag`), as [`active`] is.
pub fn dragging<P: Send + Sync + 'static>(ctx: &Context) -> Option<(Arc<P>, Pos2)> {
    // `dragging_of` notes the input through `active_of`.
    let (payload, at) = dragging_of(ctx, TypeId::of::<P>())?;
    Some((payload.downcast::<P>().ok()?, at))
}

/// The active drag payload whose type is `payload`: the session's own payload, else the one of its `also`. For a
/// target that picks the payload types it takes at run time.
pub(crate) fn active_of(ctx: &Context, payload: TypeId) -> Option<Arc<dyn Any + Send + Sync>> {
    crate::runtime::replay::note_input(ctx, crate::runtime::inputs::Input::Drag);
    let (own, also) = board(ctx, |board| board.session.as_ref().map(|session| (session.payload.clone(), session.also.clone())))?;
    if Any::type_id(&*own) == payload {
        return Some(own);
    }
    also.into_iter().find(|also| Any::type_id(&**also) == payload)
}

/// How many sessions have started on this context: the count a host records to end its own session later with
/// [`end_detached`].
pub fn started(ctx: &Context) -> u64 {
    crate::runtime::replay::note_input(ctx, crate::runtime::inputs::Input::Drag);
    board(ctx, |board| board.started)
}

type DragState = (u64, Option<(usize, Vec<usize>, Option<u64>, bool)>, Option<u64>, [bool; 3]);

/// What a drag reader sees of the session, as the tracked input `Drag` compares it: the sessions started,
/// the payloads of the running one, the state of any deferred delivery, the frame of the last end while
/// [`ended_with`] still reads it, so a view that read the end runs again once it no longer does, and three facts of the
/// running viewport. The first two decide whether its window-wide targets take the drag, also under a still pointer as the
/// windows change: whether the session reaches them, with no window over this one ([`window_covered`]), and whether a target
/// in another window holds the pointer ([`held_elsewhere`]). The third is whether the viewport found its target for what a
/// drag from another window asks now, so a view with that target runs again to take the drop.
pub(crate) fn state(ctx: &Context) -> DragState {
    let frame = pass::root_frame_nr(ctx);
    let aim = Aim::foreign(ctx);
    let found = PerViewport::<Targets>::with(ctx, pass::current_viewport(ctx), |targets| aim.is_some_and(|aim| targets.won_for(aim)));
    let reaches = [reaches_window(ctx) && !window_covered(ctx), held_elsewhere(ctx).is_some(), found];
    board(ctx, |board| {
        let ended = board.end_read_in(frame).map(|ended| ended.frame);
        let payloads = board.session.as_ref().map(|session| {
            (
                Arc::as_ptr(&session.payload) as *const () as usize,
                session.also.iter().map(|also| Arc::as_ptr(also) as *const () as usize).collect(),
                session.released,
                session.dropped == Some(frame),
            )
        });
        (board.started, payloads, ended, reaches)
    })
}

/// The mark of the target that would take a drop now, in the target window's screen space. Returns `None`
/// when no target accepts the payload or when the release has been seen and delivery is pending.
pub fn mark(ctx: &Context) -> Option<DropMark> {
    if delivering(ctx) {
        return None;
    }
    board(ctx, |board| board.session.as_ref().and_then(|session| session.mark.as_ref().map(|mark| mark.shown.mark)))
}

/// The running drag's identity and whether its drop has begun: the OS has delivered the files of a native file drag, or
/// the button of any other drag went up in this pass or was seen up. `None` once a target took the drop.
pub(crate) fn drop_phase(ctx: &Context) -> Option<(u64, bool)> {
    let release = pointer::frame_raw(ctx).release;
    board(ctx, |board| {
        let session = board.session.as_ref().filter(|session| !session.taken)?;
        let dropped = if session.os {
            session.dropped.is_some() || session.waiting_for_pointer
        } else {
            session.is_let_go() || release == Some(session.button)
        };
        Some((session.began, dropped))
    })
}

/// Whether the running session carries files from the OS.
fn carries_os_files(ctx: &Context) -> bool {
    board(ctx, |board| board.session.as_ref().is_some_and(|session| session.os))
}

/// Whether a session runs.
pub(crate) fn running(ctx: &Context) -> bool {
    board(ctx, |board| board.session.is_some())
}

/// Whether a session runs whose drop goes to the window of the app that the desktop shows in front at the pointer. The OS
/// itself places the files it drags ([`covered`]).
pub(crate) fn crosses_windows(ctx: &Context) -> bool {
    board(ctx, |board| board.session.as_ref().is_some_and(|session| !session.os))
}

/// Whether the running session's release has been seen and its drop only waits to be delivered: the drag is over for
/// the user, so an Escape no longer cancels it and its ghost and mark no longer paint.
pub(crate) fn delivering(ctx: &Context) -> bool {
    board(ctx, |board| board.session.as_ref().is_some_and(Session::is_let_go))
}

/// Whether a released drag's drop is still on its way: the session's button went up in this pass or its release was
/// seen, and no target has taken the drop yet, or a drag let go meanwhile waits for the last drop. A drop is delivered
/// in a pass after its release, so input that released a drag has not been processed until then; a release no target
/// takes ends the session in the pass that resolves it.
pub(crate) fn awaiting_delivery(ctx: &Context) -> bool {
    let release = pointer::frame_raw(ctx).release;
    board(ctx, |board| {
        board.queued.iter().any(Session::is_let_go)
            || board.session.as_ref().is_some_and(|session| !session.os && !session.taken && (session.is_let_go() || release == Some(session.button)))
    })
}

/// Whether an Escape cancels a drag: the newest one, which runs or waits for the last drop, was not seen let go.
pub(crate) fn cancellable(ctx: &Context) -> bool {
    board(ctx, |board| board.newest().is_some_and(|session| !session.is_let_go()))
}

/// Ends the session without a drop; the source's press ends with it, in the window the session started in, so nobody
/// gets a drop. A pass of another window may call it.
pub fn cancel(ctx: &Context, reason: CancelReason) {
    if let Some(session) = board(ctx, Board::take_newest) {
        end_press_of(ctx, &session, reason);
    }
}

/// Ends the press of the cancelled `session` in the window it started in.
fn end_press_of(ctx: &Context, session: &Session, reason: CancelReason) {
    let press = match reason {
        CancelReason::Escape => PressCancel::Escape,
        CancelReason::Removed => PressCancel::Removed,
        _ => PressCancel::FocusLost,
    };
    // A pass of the source's window waiting under an immediate child's pass may have run the source's press already,
    // or may run it after this: the source's arena ends the press at its next lifecycle run, whichever pass that is.
    let outer = crate::runtime::pass_state::outer_running(ctx, session.viewport);
    if !(outer && pointer::cancel_open_press_of(ctx, session.viewport, session.source, press)) {
        pointer::cancel_press_in(ctx, session.viewport, press);
    }
    frame::note_cancelled_press_in(ctx, session.viewport);
}

/// Ends the running session without a drop as [`cancel`] does, when `source` started it, and asks for the end of every
/// captured press of the running pass's viewport as [`cancel`] does. A session another source started runs on, and no
/// press ends then. Returns whether a session ended.
pub fn cancel_from(ctx: &Context, source: Id, reason: CancelReason) -> bool {
    let Some(session) = board(ctx, |board| board.take_of(source)) else { return false };
    end_press_of(ctx, &session, reason);
    true
}

/// Ends the session `source` started as the session counted `started` by [`started`], without a drop, for a host whose
/// press already ended while the session ran on. No press ends: a press open now belongs to another gesture. A later
/// session, or one another source started, runs on. Returns whether a session ended.
pub fn end_detached(ctx: &Context, source: Id, started: u64) -> bool {
    // The session drops outside the board, so a payload's destructor may read the drag state.
    let ended = board(ctx, |board| {
        let ends = board.started == started && board.newest().is_some_and(|session| session.source == source);
        if ends { board.take_newest() } else { None }
    });
    // The ghost and the drop mark leave at the next pass, also in a window with no input.
    if ended.is_some() {
        crate::runtime::egui::repaint::request(ctx);
    }
    ended.is_some()
}

/// Ends the session `source` started without a drop, for a host that ends `source`'s press
/// (`primitives::cancel_press_of`); a session another source started runs on.
pub(crate) fn cancel_of(ctx: &Context, source: Id) {
    // The session drops outside the board, so a payload's destructor may read the drag state.
    drop(board(ctx, |board| board.take_of(source)));
}

/// Ends a session whose window closed under its held button, without a drop: `live` are the windows open as the root's
/// frame begins, and a closed one has no pass left to resolve the release. A session whose release was resolved runs on to
/// its delivery, and files the OS drags end by their own rule ([`os_files`]). A drag let go before it ran is resolved here
/// in its closed window's place: a target of another window under its release still takes the drop.
pub(crate) fn end_closed(ctx: &Context, live: &[ViewportId]) {
    let frame = pass::root_frame_nr(ctx);
    // The session drops outside the board, so a payload's destructor may read the drag state.
    let ended = board(ctx, |board| {
        let closed = |session: &Session| {
            !session.os && session.released.is_none() && session.viewport != ViewportId::ROOT && !live.contains(&session.viewport)
        };
        if let Some(session) = board.session.as_mut().filter(|session| closed(session))
            && let Some(up) = session.let_go
        {
            session.last_pointer = up.at;
            session.last_origin = up.origin;
            session.released = Some(frame);
            session.foreign_release = Some((up.desktop, up.mods));
        }
        let held = |session: &Session| closed(session) && session.let_go.is_none();
        // A drag that waits behind another one was let go.
        let queued = if board.queued.back().is_some_and(held) { board.queued.pop_back() } else { None };
        [queued, board.session.take_if(|session| held(session))]
    });
    if ended.iter().any(Option::is_some) {
        windows::clear_source_pointer(ctx);
    }
}

/// The begin hook: retire drag results after their reporting frame, run the next drag that waited for a drop and cancel
/// sessions whose window lost focus.
pub(crate) fn begin(ctx: &Context) {
    let frame = pass::root_frame_nr(ctx);
    let (source, expired, waits) = board(ctx, |board| {
        let read = board.ended.partition_point(|ended| frame > ended.frame.saturating_add(1));
        let expired: Vec<Ended> = board.ended.drain(..read).collect();
        if board.session.is_none() {
            board.session = board.queued.pop_front();
            if let Some(up) = board.session.as_mut().and_then(|session| session.let_go.as_mut()) {
                up.runs_from = frame;
            }
        }
        // A drop on its way needs the next frame also where its window closed and no longer asks for one.
        let on_its_way = board.session.as_ref().is_some_and(Session::is_let_go);
        let waits = on_its_way || !board.queued.is_empty() || board.ended.last().is_some_and(|ended| ended.frame >= frame);
        // Once the button is seen up, a window that comes to the front no longer cancels the drop.
        let held = board.newest().filter(|session| !session.is_let_go());
        (held.map(|session| session.viewport), expired, waits)
    });
    // A payload destructor may read drag state again.
    drop(expired);
    if waits {
        crate::runtime::egui::repaint::request_of(ctx, ViewportId::ROOT);
    }
    let aim = Aim::foreign(ctx);
    let viewport = pass::current_viewport(ctx);
    let under_cover = pointer_whatever_covers(ctx, viewport);
    PerViewport::<Targets>::with(ctx, viewport, |targets| (targets.asked_at, targets.under_cover) = (aim, under_cover));
    if source == Some(pass::current_viewport(ctx)) && pointer::with_pass_raw(ctx, |pointer| pointer.focus_lost) {
        cancel(ctx, CancelReason::Blur);
    }
    os_files(ctx);
}

/// The session of files the OS drags over the window (8.4): files held over the window start one, the dropped files
/// replace its payload in the frame of the drop, and files that leave without a drop end it. The OS sends the files
/// only to the window under the pointer, so the session runs in that window: a window the files move to takes it, and
/// only a pass of its own window, which no longer sees them, ends it. A drop whose files are still being read
/// (`Seen::reading`) keeps the session, and its targets, until the pass that receives the files: that pass is the
/// drop's.
fn os_files(ctx: &Context) {
    let frame = pass::root_frame_nr(ctx);
    let viewport = pass::current_viewport(ctx);
    let pointer = os_files_pointer(ctx, viewport, pointer::frame_raw(ctx).pos);
    let can_take = board(ctx, |board| {
        board.session.as_ref().is_none_or(|session| session.taken || (session.os && session.dropped.is_none() && !session.waiting_for_pointer))
    });
    let seen = files::seen(ctx, pointer, can_take);
    let hovering = !seen.hovered.is_empty();
    // A session whose window closed has no pass left to end it.
    let closed = source_viewport(ctx).is_some_and(|window| !pass::live_viewports(ctx).contains(&window));
    let position = seen.dropped_at.or(pointer);
    let positioned = position.is_some();
    // A window target can take the drop immediately only if the pointer has not moved since resolution.
    let window_winner = PerViewport::<Targets>::with(ctx, viewport, |targets| targets.winner_window && targets.pointer == position);
    let mut repaint = false;
    board(ctx, |board| match &mut board.session {
        session if session.as_ref().is_none_or(|session| session.taken) && (hovering || !seen.dropped.is_empty()) => {
            let has_drop = !seen.dropped.is_empty();
            if has_drop {
                repaint = true;
            }
            let mut session = os_session(if has_drop { seen.dropped } else { seen.hovered }, viewport, frame);
            session.dropped = (has_drop && positioned).then_some(frame.saturating_add(1));
            session.dropped_at = position.filter(|_| has_drop);
            session.waiting_for_pointer = has_drop && !positioned;
            board.session = Some(session);
            board.started += 1;
        }
        Some(session) if session.os => {
            if !seen.dropped.is_empty() {
                let hovered = session.payload.downcast_ref::<OsFiles>();
                let files = seen.dropped.into_iter().map(|file| with_hovered_type(file, hovered)).collect();
                session.payload = Arc::new(OsFiles { files });
                session.viewport = viewport;
                session.dropped_at = position;
                if positioned || window_winner {
                    // Resolve all targets against the layers shown in the drop pass, including a newly opened modal.
                    session.dropped = Some(frame.saturating_add(1));
                    repaint = true;
                } else {
                    session.waiting_for_pointer = true;
                }
            } else if session.waiting_for_pointer && (positioned || window_winner) {
                // Targets register this pass and take the drop in the next, after their winner is resolved.
                session.waiting_for_pointer = false;
                session.dropped = Some(frame.saturating_add(1));
                session.dropped_at = position;
                repaint = true;
            } else if hovering {
                session.viewport = viewport;
                if session.dropped == Some(frame) {
                    session.hovering_next = seen.hovered;
                }
            } else if (session.viewport == viewport || closed)
                && !seen.reading
                && !session.waiting_for_pointer
                && session.dropped.is_none_or(|drop| drop < frame)
            {
                board.session = None;
            }
        }
        _ => {}
    });
    // The OS sends the window no pointer events while it drags files over it (winit 0.30), so nothing else asks for
    // the passes that follow the pointer to the target under it.
    if hovering || repaint || seen.pending {
        crate::runtime::egui::repaint::request(ctx);
    }
}

/// A session of `files` the OS holds over `viewport`, started in root frame `frame`.
fn os_session(files: Vec<OsFile>, viewport: ViewportId, frame: u64) -> Session {
    Session {
        source: Id::NULL.with("craft_ui::os_files"),
        moving: Moving::default(),
        viewport,
        button: PointerButton::Primary,
        payload: Arc::new(OsFiles { files }),
        also: Vec::new(),
        preview: DragPreview::None,
        keeps_hand: false,
        env: None,
        mark: None,
        released: None,
        local_release: None,
        foreign_release: None,
        let_go: None,
        under_release: Vec::new(),
        taken: false,
        would_take: false,
        os: true,
        dropped: None,
        waiting_for_pointer: false,
        dropped_at: None,
        hovering_next: Vec::new(),
        began: frame,
        last_pointer: None,
        last_origin: None,
        refused: None,
        front_window: false,
        released_over: None,
    }
}

/// `file` with the media type the OS gave the hovered file at the same path, which egui does not repeat on a drop.
fn with_hovered_type(mut file: OsFile, hovered: Option<&OsFiles>) -> OsFile {
    let held = hovered.and_then(|hovered| hovered.files.iter().find(|held| held.path.is_some() && held.path == file.path));
    if let Some(held) = held {
        file.mime.clone_from(&held.mime);
    }
    file
}

/// The viewport the running session started in.
fn source_viewport(ctx: &Context) -> Option<ViewportId> {
    board(ctx, |board| board.session.as_ref().map(|session| session.viewport))
}

/// Whether the running session started in a window other than `viewport`. That window holds the pointer while its
/// button is down, so `viewport` gets no pointer events of its own and still holds the place it saw the pointer last.
pub(crate) fn runs_elsewhere(ctx: &Context, viewport: ViewportId) -> bool {
    source_viewport(ctx).is_some_and(|source| source != viewport)
}

/// The pointer in `viewport` for a drag that started in another window: the desktop pointer mapped into this
/// window, when it lies inside and, for a drag other than OS files, no other window of the app covers this one there
/// ([`covered`]). Once the drag is let go, only a window its release reaches ([`release_reaches`]) has it. `None` without a
/// session, in the source window, outside this window, where it is covered, or in a window that only shows the drop mark of
/// another one.
#[doc(hidden)]
pub fn cross_window_pointer(ctx: &Context, viewport: ViewportId) -> Option<Pos2> {
    if !runs_elsewhere(ctx, viewport) || windows::shows_mark(ctx, viewport) {
        return None;
    }
    let host = WindowHost::of(ctx);
    let at = host.pointer_in(viewport)?;
    let live = || host.drag_point().is_none_or(|point| !covered(ctx, viewport, point));
    release_reaches(ctx, viewport).unwrap_or_else(live).then_some(at)
}

/// Whether another window of the app, such as a palette, lies over `viewport`'s at `point` for the running drag
/// ([`WindowHost::covering_for_drag`]): the one the drag started in too, but not the one it moves. Every window maps
/// the same desktop pointer and their targets have no order between windows, so a covered window would take the drop the
/// person aimed at the window over it (a main window that floats a release no spot takes, under a palette's tab row).
/// Never for files the OS drags: their targets find the pointer through the system pointer ([`os_files_pointer`]), which
/// no window over them filters, and the drop must reach the window whose target showed the mark. The source's own window
/// is asked only in a session for the front window ([`front_window_only`]).
fn covered(ctx: &Context, viewport: ViewportId, point: DesktopPoint) -> bool {
    crosses_windows(ctx) && !WindowHost::of(ctx).covering_for_drag(viewport, point, moving_window(ctx)).is_empty()
}

/// The pointer in `viewport` as [`cross_window_pointer`] maps it, though another window of the app may lie over this one
/// there: where a view that shows a drop target runs, since a covered target still makes the source wait
/// ([`waits_for_covered`]).
pub(crate) fn pointer_whatever_covers(ctx: &Context, viewport: ViewportId) -> Option<Pos2> {
    (runs_elsewhere(ctx, viewport) && !windows::shows_mark(ctx, viewport)).then(|| WindowHost::of(ctx).pointer_in(viewport)).flatten()
}

/// The session's pointer for the targets of a component in the running window while another window of the app keeps it from
/// them ([`TargetReach::covered`]). `None` for files the OS drags and in the source's window.
fn covered_pointer(ctx: &Context) -> Option<Pos2> {
    let viewport = pass::current_viewport(ctx);
    if !crosses_windows(ctx) || !runs_elsewhere(ctx, viewport) {
        return None;
    }
    match board(ctx, |board| board.session.as_ref().and_then(Session::released_at)) {
        Some(released) => WindowHost::of(ctx).place(viewport)?.inside(released?),
        None => PerViewport::<Targets>::with(ctx, viewport, |targets| targets.under_cover),
    }
}

/// The running session's payload whose type is `payload` and the pointer in screen space while another window of the app
/// keeps it from the running window's targets ([`covered_pointer`]); `None` where [`dragging_of`] has it.
pub(crate) fn covered_drag_of(ctx: &Context, payload: TypeId) -> Option<(Arc<dyn Any + Send + Sync>, Pos2)> {
    let payload = active_of(ctx, payload)?;
    Some((payload, covered_pointer(ctx).filter(|_| session_pointer(ctx).is_none())?))
}

/// The release kept for a target in another window than the source's: its point, and `viewport`'s window as it lay under it.
/// `None` while no release is kept.
fn kept_release(ctx: &Context, viewport: ViewportId) -> Option<(Option<DesktopPoint>, Option<UnderRelease>)> {
    board(ctx, |board| {
        let session = board.session.as_ref()?;
        Some((session.released_at()?, session.under_release.iter().find(|under| under.window == viewport).cloned()))
    })
}

/// Whether one of the windows that lay over `under` at the release at `point` still does.
fn still_covered(ctx: &Context, under: &UnderRelease, point: DesktopPoint) -> bool {
    let now = || WindowHost::of(ctx).covering_for_drag(under.window, point, moving_window(ctx));
    !under.over_it.is_empty() && now().iter().any(|window| under.over_it.contains(window))
}

/// Whether a component's target in `viewport`'s window can take the release kept for another window than the source's;
/// `None` while no release is kept. The window must have lain under the release as the button went up, and it is covered
/// there while a window that lay over it then still does. So a window that comes to the place later neither takes the drop
/// nor blocks it. One that leaves no longer blocks it, if the window under it knows that by its first pass after the
/// release: the drop waits no longer for it than for any other target.
fn release_reaches(ctx: &Context, viewport: ViewportId) -> Option<bool> {
    let (point, under) = kept_release(ctx, viewport)?;
    Some(point.zip(under).is_some_and(|(point, under)| under.inside && !still_covered(ctx, &under, point)))
}

/// Whether the drag's pointer, or its release, is kept from the window-wide targets of the running window, which take a
/// drop anywhere: another window of the app lies over this one there ([`covered`]). A release is judged as
/// [`release_reaches`] judges it. A place beside this window is not covered. `false` in the source's window, whose
/// window-wide targets take what is let go away from it, and for files the OS drags.
pub(crate) fn window_covered(ctx: &Context) -> bool {
    let viewport = pass::current_viewport(ctx);
    if !crosses_windows(ctx) || !runs_elsewhere(ctx, viewport) {
        return false;
    }
    let host = WindowHost::of(ctx);
    match kept_release(ctx, viewport) {
        Some((Some(point), Some(under))) => still_covered(ctx, &under, point),
        // The window came to the place after the release.
        Some((Some(point), None)) => host.lies_at(viewport, point),
        Some((None, _)) => false,
        None => host.drag_point().is_some_and(|point| host.lies_at(viewport, point) && covered(ctx, viewport, point)),
    }
}

/// The windows other than `source`'s that a release at `point` lies in. `moved` is the window the drag moves.
fn windows_under(ctx: &Context, source: ViewportId, point: Option<DesktopPoint>, moved: Option<ViewportId>) -> Vec<UnderRelease> {
    let Some(point) = point else { return Vec::new() };
    let host = WindowHost::of(ctx);
    let under = |window: ViewportId| {
        let inside = host.place(window).is_some_and(|place| place.inside(point).is_some());
        let lies_there = window != source && !windows::shows_mark(ctx, window) && (inside || host.lies_at(window, point));
        lies_there.then(|| UnderRelease { window, inside, over_it: host.covering_for_drag(window, point, moved) })
    };
    pass::live_viewports(ctx).into_iter().filter_map(under).collect()
}

/// Whether the source waits for a target that another window kept from the pointer until the release, which the source sees
/// first: the pointer may have left the covering window with the release, and the target's window looks for the target there
/// in its next pass. `under` are the windows under the release at `point`. While a target of the source's own window has
/// the release (`own`), only a window that nothing covers there is waited for, as the own target would take the drop else.
fn waits_for_covered(ctx: &Context, source: ViewportId, point: Option<DesktopPoint>, under: &[UnderRelease], own: bool) -> bool {
    pass::live_viewports(ctx).into_iter().filter(|other| *other != source).any(|other| {
        let covered = PerViewport::<Targets>::with(ctx, other, |targets| {
            let this = CoveredTargets::among(&targets.this);
            CoveredTargets { component: targets.covered.component || this.component, window: targets.covered.window }
        });
        let open = match under.iter().find(|under| under.window == other) {
            Some(under) => under.over_it.is_empty() && (covered.window || (covered.component && under.inside)),
            None => covered.window && point.is_some(),
        };
        (covered.component || covered.window) && (!own || open)
    })
}

/// The pointer of the running session in screen space, whatever its payload: the pointer `dragging_of` pairs with a
/// payload, where the button went up in the pass of its release (`PointerFrame::pick_pos`); for an OS drop, where the
/// files were dropped in the pass that takes it; for a release a target in another window holds, and for a drag let go
/// before it ran, where the button went up, mapped into the running window (`None` when it lies outside, or the release does
/// not reach the window: [`release_reaches`]). `None` without a session or a pointer.
pub(crate) fn session_pointer(ctx: &Context) -> Option<Pos2> {
    let frame = pass::root_frame_nr(ctx);
    let viewport = pass::current_viewport(ctx);
    let (os, button, dropped_at, local_release, foreign_release) = board(ctx, |board| {
        board.session.as_ref().map(|session| {
            (
                session.os,
                session.button,
                session
                    .dropped_at
                    .filter(|_| session.viewport == viewport && session.dropped.is_some_and(|drop| drop == frame || drop == frame.saturating_add(1))),
                session.local_release.map(|(at, _)| at).or(session.let_go.map(|up| up.at)).filter(|_| session.viewport == viewport),
                session.released_at().filter(|_| session.viewport != viewport),
            )
        })
    })?;
    if let Some(at) = local_release {
        return at;
    }
    if let Some(desktop) = foreign_release {
        let desktop = desktop.filter(|_| release_reaches(ctx, viewport) == Some(true))?;
        return WindowHost::of(ctx).place(viewport)?.inside(desktop);
    }
    // An OS file drag has no button of its own.
    let own = release_of(ctx, &pointer::frame_raw(ctx), (!os).then_some(button)).0;
    if os { dropped_at.or_else(|| os_files_pointer(ctx, pass::current_viewport(ctx), own)) } else { own }
}

/// Where `button` went up in the pass and the modifiers its release carried: its last release in the pass, so a release
/// of another button in the same pass does not move or change a drop. When `button` is down again at the end of the
/// pass, the drag runs on: the pass's pointer and modifiers. Without a release, or without a button, the pass's pick
/// place and modifiers (`PointerFrame::pick_pos`, `PointerFrame::pick_mods`).
fn release_of(ctx: &Context, raw: &pointer::PointerFrame, button: Option<PointerButton>) -> (Option<Pos2>, Mods) {
    if button.is_some_and(|button| button_held(ctx, button)) {
        return (raw.pos, raw.mods);
    }
    match raw.releases.iter().rev().find(|released| Some(released.button) == button) {
        Some(released) => (Some(released.pos), released.mods),
        None => (raw.pick_pos, raw.pick_mods),
    }
}

/// The pointer of OS files over `viewport`: the system pointer where the platform tells one, since the OS sends the
/// window no pointer events while it drags files over it; else `own`, the pass's own pointer. A drag's noted source
/// pointer (`windows::note_source_pointer`) is from the pass before, for the other windows, so it never stands in for
/// the pass's own.
fn os_files_pointer(ctx: &Context, viewport: ViewportId, own: Option<Pos2>) -> Option<Pos2> {
    let host = WindowHost::of(ctx);
    if host.has_system_pointer() { host.system_pointer_in(viewport) } else { own }
}

/// The running session's payload whose type is `payload` and the pointer in screen space. For files the OS drags, the
/// pointer is the platform's desktop pointer in this window when it tells one (outside this window means no
/// pointer), else the frame's: the OS sends the window no pointer events while it drags files over it (winit 0.30).
pub(crate) fn dragging_of(ctx: &Context, payload: TypeId) -> Option<(Arc<dyn Any + Send + Sync>, Pos2)> {
    let payload = active_of(ctx, payload)?;
    Some((payload, session_pointer(ctx)?))
}

/// The layer the running session's source moves with the pointer when the source is a container, which hit tests for
/// drop targets look through. Read from the layers shown last frame at each hit test, not when the session starts: a
/// container shown first in the pass its drag starts (a window floated to continue a press) has its layer recorded
/// only after its body ran (`overlay::record`).
pub(crate) fn moving_layer(ctx: &Context) -> Option<Layer> {
    let source = board(ctx, |board| board.session.as_ref().map(|session| session.source))?;
    overlay::entry(ctx, source).map(|entry| entry.layer)
}

/// Whether the running session's source is the window of the running viewport: its targets take no drop of the
/// window's own move.
pub(crate) fn moves_viewport(ctx: &Context) -> bool {
    let viewport = pass::current_viewport(ctx);
    board(ctx, |board| board.session.as_ref().is_some_and(|session| session.moving.viewport == Some(viewport)))
}

/// The point `at` where the running window takes a drop of a drag that started in it, in its points of now: the window
/// can have moved between the release, which `at` is the place of, and this pass, which delivers the drop. `at` itself for
/// a drag from another window, whose release is placed by the desktop, and while no drop is on its way.
#[doc(hidden)]
pub fn since_release(ctx: &Context, at: Pos2) -> Pos2 {
    let viewport = pass::current_viewport(ctx);
    let then = board(ctx, |board| {
        let session = board.session.as_ref().filter(|session| session.viewport == viewport && session.local_release.is_some())?;
        session.last_origin
    });
    then.zip(WindowHost::of(ctx).place(viewport)).map_or(at, |(then, now)| now.local(then.to_desktop(at)))
}

/// Whether the running session's source is the window of `viewport`.
#[doc(hidden)]
pub fn moves(ctx: &Context, viewport: ViewportId) -> bool {
    board(ctx, |board| board.session.as_ref().is_some_and(|session| session.moving.viewport == Some(viewport)))
}

/// The window the running drag moves, if it moves one.
pub(crate) fn moving_window(ctx: &Context) -> Option<ViewportId> {
    board(ctx, |board| board.session.as_ref().and_then(|session| session.moving.viewport))
}

/// While the running drag moves the window `moving`: the root frame the drag began in, and the other window, if any,
/// whose target marks where a drop would land. `None` once the drag is over, its release included.
pub(crate) fn marked_window(ctx: &Context, moving: ViewportId) -> Option<(u64, Option<ViewportId>)> {
    if delivering(ctx) {
        return None;
    }
    board(ctx, |board| {
        let session = board.session.as_ref().filter(|session| session.moving.viewport == Some(moving))?;
        let mark = session.mark.as_ref().filter(|mark| mark.viewport != moving && mark.shown.mark != DropMark::None);
        Some((session.began, mark.map(|mark| mark.viewport)))
    })
}

/// Whether `source` started the running session, which after its release lives until a target in another window has
/// taken the drop.
#[doc(hidden)]
pub fn sourced_by(ctx: &Context, source: Id) -> bool {
    board(ctx, |board| board.queued.iter().chain(&board.session).any(|session| session.source == source))
}

/// Starts a session whose source is the container `source`, as the title row of a dock window does, with no payload
/// of its own. For trials.
#[cfg(feature = "testing")]
pub(crate) fn begin_window_drag(ctx: &Context, source: Id) {
    start(ctx, source, &Env::of_root(ctx).view(), Arc::new(()), Vec::new(), DragPreview::None);
}

/// Sets the mark of the target that would take a drop, as one in another window would. For trials.
#[cfg(feature = "testing")]
pub(crate) fn show_mark(ctx: &Context, mark: Option<DropMark>) {
    board(ctx, |board| {
        if let Some(session) = &mut board.session {
            let tokens = Env::of_root(ctx).tokens.clone();
            session.mark = mark.map(|mark| ShownMark {
                viewport: ViewportId::from_hash_of("testing.mark"),
                shown: Marked { mark, beside: None, place: None },
                tokens,
            });
        }
    });
}

/// Records that `owner`'s `ordinal`th target on `layer` accepts at the pointer a drop doing `op`, or keeps it
/// ([`TargetReach::refuses`]), with its mark and the place of the payload's name in layer space, the tokens of the
/// target's region and its `reach`. A replay registers under the ordinal its target's replayed [`take_ordinal`] just gave
/// it in this pass.
pub(crate) fn register(ctx: &Context, key: (Id, u32), layer: Layer, shown: Marked, op: DropOperation, tokens: Arc<UiTokens>, reach: TargetReach) {
    crate::runtime::replay::journal(
        ctx,
        || (key.0, layer, shown.clone(), op, tokens.clone(), reach),
        |ctx, (owner, layer, shown, op, tokens, reach)| {
            let key = (*owner, next_ordinal(ctx, *owner).saturating_sub(1));
            register(ctx, key, *layer, shown.clone(), *op, tokens.clone(), *reach);
        },
    );
    let (owner, ordinal) = key;
    let shown = match areas::layer_map(ctx, layer) {
        Some(map) => shown.mapped(|point| map.to_screen(point)),
        None => shown,
    };
    let scope = overlay::drawing_parent(ctx);
    PerViewport::<Targets>::with(ctx, pass::current_viewport(ctx), |targets| {
        targets.this.push(Registration { owner, ordinal, layer, scope, shown, op, tokens, reach });
    });
}

/// Whether `owner`'s `ordinal`th target was the one that would take a drop at the pointer in the last pass.
#[doc(hidden)]
pub fn winning(ctx: &Context, owner: Id, ordinal: u32) -> bool {
    PerViewport::<Targets>::with(ctx, pass::current_viewport(ctx), |targets| targets.winner == Some((owner, ordinal)))
}

/// The ordinal the next target of `owner` gets in this pass, whether or not it accepts.
#[doc(hidden)]
pub fn next_ordinal(ctx: &Context, owner: Id) -> u32 {
    PerViewport::<Targets>::with(ctx, pass::current_viewport(ctx), |targets| targets.asked.get(&owner).copied().unwrap_or(0))
}

/// Gives the next target of `owner` in this pass its ordinal, before the target decides whether it accepts. A replayed
/// view takes its targets' ordinals again, refusing ones included.
pub(crate) fn take_ordinal(ctx: &Context, owner: Id) -> u32 {
    crate::runtime::replay::journal(
        ctx,
        || owner,
        |ctx, owner| {
            take_ordinal(ctx, *owner);
        },
    );
    PerViewport::<Targets>::with(ctx, pass::current_viewport(ctx), |targets| {
        let count = targets.asked.entry(owner).or_insert(0);
        *count += 1;
        *count - 1
    })
}

/// The release's modifiers for a drop being delivered; on a running drag, the current pick
/// modifiers. Unlike a plain pointer pick, a deferred drop may be delivered after the keys changed. While a collection
/// asks whether it takes a stacking key's move, the key's own modifiers, also in a pass that delivers a drop.
pub fn drop_modifiers(ctx: &Context) -> Mods {
    crate::runtime::replay::note_input(ctx, crate::runtime::inputs::Input::Drag);
    if let Some(mods) = board(ctx, |board| board.key_mods) {
        return mods;
    }
    match held_mods(ctx) {
        Some(mods) => mods,
        None => release_mods(ctx, &pointer::frame(ctx)),
    }
}

/// The modifiers kept from the session's release, once it is seen.
fn held_mods(ctx: &Context) -> Option<Mods> {
    board(ctx, |board| {
        let session = board.session.as_ref()?;
        let kept = session.local_release.map(|(_, mods)| mods).or(session.foreign_release.map(|(_, mods)| mods));
        kept.or(session.let_go.map(|up| up.mods))
    })
}

/// The release's modifiers in the pass of `frame`, also while a stacking key is judged, for a caller that reads them for
/// no view.
fn release_mods(ctx: &Context, frame: &pointer::PointerFrame) -> Mods {
    let button = board(ctx, |board| board.session.as_ref().map(|session| (!session.os).then_some(session.button)));
    held_mods(ctx).unwrap_or_else(|| button.map_or(frame.pick_mods, |button| release_of(ctx, frame, button).1))
}

/// Whether a collection is asking whether it takes a stacking key's move, not a drop: what `accepts_move` reads to rule
/// on the two differently.
pub fn judges_key(ctx: &Context) -> bool {
    board(ctx, |board| board.key_mods.is_some())
}

/// Runs `judge`, the acceptance of a stacking key's move, with [`drop_modifiers`] giving the key's modifiers `mods`.
pub(crate) fn with_key_modifiers<R>(ctx: &Context, mods: Mods, judge: impl FnOnce() -> R) -> R {
    struct Judging<'a>(&'a Context);
    impl Drop for Judging<'_> {
        fn drop(&mut self) {
            board(self.0, |board| board.key_mods = None);
        }
    }
    board(ctx, |board| board.key_mods = Some(mods));
    let _judging = Judging(ctx);
    judge()
}

/// The operation the release's modifiers pick over a target that copies with `copy`.
pub(crate) fn current_operation(ctx: &Context, copy: CopyKeys) -> DropOperation {
    operation(ctx, drop_modifiers(ctx), copy)
}

/// A release must have passed the end hook that resolves its target against the current layers.
fn ready_to_deliver(session: &Session, viewport: ViewportId, frame: u64) -> bool {
    if session.os {
        return session.dropped == Some(frame);
    }
    session.released.is_some_and(|released| {
        frame > released && if session.local_release.is_some() { session.viewport == viewport } else { session.viewport != viewport }
    })
}

/// Whether `button` is down at the end of the pass, so a drag on it goes on.
fn button_held(ctx: &Context, button: PointerButton) -> bool {
    match button {
        PointerButton::Primary => pointer::with_pass_raw(ctx, |pointer| pointer.primary_down),
        _ => pointer::frame_raw(ctx).buttons.contains(Buttons::of(button)),
    }
}

/// Whether the session's button was released in this pass or a release is being delivered.
fn released(ctx: &Context) -> bool {
    let viewport = pass::current_viewport(ctx);
    let frame = pass::root_frame_nr(ctx);
    // A release of another button later in the pass does not hide the session button's own release.
    let releases = pointer::frame_raw(ctx).releases;
    let session = board(ctx, |board| {
        board.session.as_ref().map(|session| (session.os, session.button, session.let_go.is_some() || ready_to_deliver(session, viewport, frame)))
    });
    session
        .is_some_and(|(os, button, ready)| (!os && !button_held(ctx, button) && releases.iter().any(|released| released.button == button)) || ready)
}

/// Takes the drop of the payload whose type is `payload` for `owner`'s `ordinal`th target when it won last pass and the
/// session's release has been resolved: the drop ends the session's chance of another target taking it, and the
/// source reads `op` in the next frame. A drop from another window waits until the winner is the one at its release, not
/// at the place the pointer had before.
pub(crate) fn take_drop(ctx: &Context, owner: Id, ordinal: u32, op: DropOperation, payload: TypeId) -> bool {
    let frame = pass::root_frame_nr(ctx);
    let viewport = pass::current_viewport(ctx);
    let aim = Aim::foreign(ctx);
    let won =
        PerViewport::<Targets>::with(ctx, viewport, |targets| targets.winner == Some((owner, ordinal)) && aim.is_none_or(|aim| targets.won_for(aim)));
    // Internal pointer releases first resolve all current-pass registrations. A target cannot
    // mutate the app before a modal shown later in the same pass has had its say.
    if !won || !board(ctx, |board| board.session.as_ref().is_some_and(|session| ready_to_deliver(session, viewport, frame))) {
        return false;
    }
    let source = source_viewport(ctx);
    let host = WindowHost::of(ctx);
    // A source window that closed since lay where it was at the release.
    let placed = source.and_then(|source| host.place(source));
    let origin = placed.or_else(|| board(ctx, |board| board.session.as_ref().and_then(|session| session.last_origin)));
    let local = board(ctx, |board| board.session.as_ref().is_some_and(|session| session.local_release.is_some() && session.viewport == viewport));
    // A drop taken in another window lies in that window's space; the source reads it in its own. A window-wide target
    // also takes a release beside its window's content, which only the desktop places.
    let released = board(ctx, |board| {
        let session = board.session.as_ref().filter(|session| session.viewport != viewport)?;
        session.released_at().flatten()
    });
    let pointer = released.zip(origin).map(|(released, origin)| origin.local(released)).or_else(|| {
        session_pointer(ctx).map(|pos| match source {
            Some(source) if source != viewport => origin.zip(host.place(viewport)).map_or(pos, |(origin, here)| origin.local(here.to_desktop(pos))),
            _ => pos,
        })
    });
    board(ctx, |board| {
        let Some(session) = board.session.as_mut() else { return false };
        if session.taken {
            return false;
        }
        session.taken = true;
        let values = std::iter::once(&session.payload).chain(&session.also).filter(|value| (***value).type_id() == payload).cloned().collect();
        let at = session.dropped_at.or(pointer);
        // A same-window release lies where the source window lay at the release; a drop from another window was placed
        // in the source's space where it lies now, or where it lay at the release when it closed since. No other window
        // can place a release whose point is not known.
        let origin = if local { session.last_origin } else { origin.filter(|_| at.is_some()) };
        let at = at.unwrap_or_default();
        let ended = Ended { source: session.source, values, op: Some(op), at, viewport: session.viewport, origin, refused: None, frame };
        board.record_end(ended);
        true
    })
}

/// The topmost layer at the screen place `at` for a target on `zone`'s layer. The layer the drag moves is not over
/// anything. `through` is a target that takes OS files under a modal.
///
/// Targets outside the last pass's modal see through its body and scrim, as it may not show in this pass. The end hook
/// drops the registrations a modal shown in this pass holds: all below it, or those under its body for `through`.
fn top_layer_for(ctx: &Context, zone: Layer, at: Pos2, through: bool) -> Option<Layer> {
    match (moving_layer(ctx).filter(|_| !through), overlay::top_modal_in(ctx, pass::current_viewport(ctx))) {
        (Some(moving), _) => areas::layer_at_without(ctx, at, moving),
        (None, Some(modal)) => match overlay::entry(ctx, modal.id).filter(|entry| !areas::within_layer(ctx, zone, entry.layer)) {
            Some(entry) => through.then(|| crate::runtime::sampler::layer_at(ctx, at)).flatten().or_else(|| {
                areas::interactive_layers(ctx, modal.cover)
                    .into_iter()
                    .rev()
                    .find(|(layer, rect)| rect.contains(at) && !areas::within_layer(ctx, *layer, entry.layer))
                    .map(|(layer, _)| layer)
            }),
            None => areas::layer_at_under_modal(ctx, at, modal.cover),
        },
        (None, None) if through => areas::layer_at_under_modal(ctx, at, None),
        (None, None) => areas::layer_at(ctx, at),
    }
}

/// `target` of `owner` over `zone`, for the payload whose type is `payload_type`: it accepts only where the pointer
/// lies in the zone and no layer lies over the zone's layer there (the layer a dragged container moves is not over
/// anything), and returns the drop in the delivery pass after release resolution. Its mark paints with
/// `tokens`, the target's region's.
pub(crate) fn target_of<T: DropTarget<dyn Any + Send + Sync>>(
    ctx: &Context,
    owner: Id,
    zone: DropZone,
    tokens: Arc<UiTokens>,
    payload_type: TypeId,
    target: &T,
) -> Option<T::Drop> {
    let ordinal = take_ordinal(ctx, owner);
    let dragged = dragging_of(ctx, payload_type);
    let covered = dragged.is_none();
    let (payload, screen) = dragged.or_else(|| covered_drag_of(ctx, payload_type))?;
    let at = areas::layer_map(ctx, zone.layer).map_or(screen, |map| map.to_layer(screen));
    let top = top_layer_for(ctx, zone.layer, screen, carries_os_files(ctx) && target.under_modal());
    // The owner's own transformed body over the zone is the zone's.
    let own = top.is_some_and(|top| top == zone.layer || crate::runtime::pointer::is_body_of(ctx, top, owner, zone.layer));
    if moves_viewport(ctx) || !zone.rect.contains(at) || !own {
        return None;
    }
    if !reaches(ctx, screen) {
        return None;
    }
    let op = current_operation(ctx, target.copy_keys());
    let reach = TargetReach { window: false, under_modal: target.under_modal(), covered, refuses: false };
    let Some(drop) = target.accept(&*payload, at, op) else {
        let refused = target.refusal(&*payload, at);
        if refused.is_some() {
            let shown = Marked { mark: DropMark::None, beside: None, place: None };
            register(ctx, (owner, ordinal), zone.layer, shown, op, tokens, TargetReach { refuses: true, ..reach });
        }
        if !covered && released(ctx) {
            let position = areas::layer_position(ctx, zone.layer);
            // Like a registration, a refusal under a modal counts only for OS files on a target that takes them there.
            let scope = (!(carries_os_files(ctx) && target.under_modal())).then(|| overlay::drawing_parent(ctx));
            PerViewport::<Targets>::with(ctx, pass::current_viewport(ctx), |targets| targets.refused.push((position, scope, refused)));
        }
        return None;
    };
    register(ctx, (owner, ordinal), zone.layer, Marked::of(target, &drop), op, tokens, reach);
    (!covered && take_drop(ctx, owner, ordinal, op, payload_type)).then_some(drop)
}

/// `Pointer::drop_target` over a zone the caller names instead of its own visible rect: the drop of a payload of type
/// `P` released over `zone`, with the same layer order, operation and mark as a component's own target. `owner` is the
/// caller's stable id; it registers in every pass a drag may reach the zone. The mark paints in the tokens of `ui`, the
/// `Ui` that draws the zone. While the target's mark shows (it won the pass before and accepts in this one), a
/// [`DropTarget::mark_node`] of the drop is reported as a read-only access node at the mark's rect, under `ui`.
/// A sizing run of `ui` registers nothing: only the real run's registration takes the owner's place among its zones,
/// however many sizing runs draw the zone first.
pub fn zone_target<P: Send + Sync + 'static, T: DropTarget<P>>(ui: &egui::Ui, owner: Id, zone: DropZone, target: &T) -> Option<T::Drop> {
    if ui.is_sizing_pass() {
        return None;
    }
    let noted = Noted { target: Typed::new(target), seen: std::cell::RefCell::new(None) };
    let ordinal = next_ordinal(ui.ctx(), owner);
    let drop = target_of(ui.ctx(), owner, zone, Env::of(ui).tokens.clone(), TypeId::of::<P>(), &noted);
    if let Some(((key, label), mark)) = noted.seen.into_inner()
        && winning(ui.ctx(), owner, ordinal)
    {
        report_mark_node(ui, owner, zone.layer, mark, key, &label);
    }
    drop
}

/// The part of a zone target's mark node: `MARK_NODE.at(<key's salt>)`.
const MARK_NODE: craft_behavior::PartKey = craft_behavior::PartKey::new("drop mark");

/// Reports the mark `mark` (in the space of `layer`) of `owner`'s target as a read-only node keyed `key`, named
/// `label`, under the node of `ui`.
fn report_mark_node(ui: &egui::Ui, owner: Id, layer: Layer, mark: DropMark, key: Arc<str>, label: &Label) {
    use crate::runtime::access::{self, Name, Role, SubDecl, SubNode};
    let ctx = ui.ctx();
    let mark = areas::layer_map(ctx, layer).map_or(mark, |map| mark.mapped(|point| map.to_screen(point)));
    let rect = match mark {
        DropMark::Line { from, to } => Rect::from_two_pos(from, to),
        DropMark::Into(rect) | DropMark::Region { area: rect, .. } | DropMark::Slot { area: rect, .. } | DropMark::Tabs { area: rect, .. } => rect,
        DropMark::Zones { area, line, .. } => match area.or(line.map(|[from, to]| Rect::from_two_pos(from, to))) {
            Some(rect) => rect,
            None => return,
        },
        DropMark::None => return,
    };
    let mut node = SubNode::new(MARK_NODE.at(crate::runtime::memory::key_salt(&key)), Role::GRAPHICS_OBJECT);
    let env = Env::of(ui);
    node.name = Name::Text(env.view().resolve(label).as_str().to_owned());
    node.flags |= craft_theme::Flags::READ_ONLY;
    node.full_key(key);
    let decl = SubDecl {
        owner,
        component: "",
        node: &node,
        rect,
        // The mark is drawn over the target wherever the drag is: no clip cuts it.
        clip: Rect::EVERYTHING,
        enabled: true,
        focusable: false,
        clickable: false,
        context_menu: false,
        active: false,
        face: None,
        label: "",
        parent: ui.scope_id(),
    };
    access::report_sub(ctx, &decl);
}

/// The mark node a drop target names for an accepted drop (its key and name), with the mark it draws.
type NotedMark = ((Arc<str>, Label), DropMark);

/// A zone target that notes the mark node and the mark of the drop it accepted this pass.
struct Noted<'t, P, T: DropTarget<P>> {
    target: Typed<'t, P, T>,
    seen: std::cell::RefCell<Option<NotedMark>>,
}

impl<P: 'static, T: DropTarget<P>> DropTarget<dyn Any + Send + Sync> for Noted<'_, P, T> {
    type Drop = T::Drop;

    fn accept(&self, payload: &(dyn Any + Send + Sync), at: Pos2, op: DropOperation) -> Option<T::Drop> {
        let drop = self.target.accept(payload, at, op)?;
        *self.seen.borrow_mut() = self.target.mark_node(&drop).map(|node| (node, self.target.mark(&drop)));
        Some(drop)
    }

    fn mark(&self, drop: &T::Drop) -> DropMark {
        self.target.mark(drop)
    }

    fn name_beside(&self, drop: &T::Drop) -> Option<NameBeside> {
        self.target.name_beside(drop)
    }

    fn under_modal(&self) -> bool {
        self.target.under_modal()
    }

    fn copy_keys(&self) -> CopyKeys {
        self.target.copy_keys()
    }

    fn place(&self, drop: &T::Drop) -> Option<Id> {
        self.target.place(drop)
    }

    fn refusal(&self, payload: &(dyn Any + Send + Sync), at: Pos2) -> Option<Arc<dyn Any + Send + Sync>> {
        self.target.refusal(payload, at)
    }
}

/// A target of payload type `P` seen through the payload's erased type.
pub(crate) struct Typed<'t, P, T>(&'t T, PhantomData<fn(&P)>);

impl<'t, P, T> Typed<'t, P, T> {
    pub(crate) fn new(target: &'t T) -> Self {
        Typed(target, PhantomData)
    }
}

impl<P: 'static, T: DropTarget<P>> DropTarget<dyn Any + Send + Sync> for Typed<'_, P, T> {
    type Drop = T::Drop;

    fn accept(&self, payload: &(dyn Any + Send + Sync), at: Pos2, op: DropOperation) -> Option<T::Drop> {
        self.0.accept(payload.downcast_ref::<P>()?, at, op)
    }

    fn mark(&self, drop: &T::Drop) -> DropMark {
        self.0.mark(drop)
    }

    fn name_beside(&self, drop: &T::Drop) -> Option<NameBeside> {
        self.0.name_beside(drop)
    }

    fn mark_node(&self, drop: &T::Drop) -> Option<(Arc<str>, Label)> {
        self.0.mark_node(drop)
    }

    fn under_modal(&self) -> bool {
        self.0.under_modal()
    }

    fn copy_keys(&self) -> CopyKeys {
        self.0.copy_keys()
    }

    fn place(&self, drop: &T::Drop) -> Option<Id> {
        self.0.place(drop)
    }

    fn refusal(&self, payload: &(dyn Any + Send + Sync), at: Pos2) -> Option<Arc<dyn Any + Send + Sync>> {
        self.0.refusal(payload.downcast_ref::<P>()?, at)
    }
}

/// A finished drag: the drop's operation (`None` when no target took it), the release point in screen space, the
/// payload, and what the topmost target under a release no target took refused.
pub(crate) type Finished<P> = (Option<DropOperation>, Pos2, P, Option<Arc<dyn Any + Send + Sync>>);

/// How a drag ended, read in the pass the release is reported: by the component that started it
/// (`Pointer::drag_ended`) or by any code that knows its payload type ([`ended_with`]).
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct DragEnd<P> {
    /// What the drop did; `None` when the drag was released with no taker.
    pub op: Option<DropOperation>,
    /// Where the pointer was released, in the reader's layer space.
    pub at: Pos2,
    /// The payload the drag carried.
    pub payload: P,
    /// What the topmost target under a release with no taker refused, as its `DropTarget::refusal` named it.
    pub refused: Option<Arc<dyn Any + Send + Sync>>,
}

impl<P> DragEnd<P> {
    /// The refusal, when it is an `R`.
    pub fn refused_by<R: 'static>(&self) -> Option<&R> {
        self.refused.as_deref()?.downcast_ref()
    }
}

/// Two ends are equal when they carry the same refusal value, not merely equal ones.
impl<P: PartialEq> PartialEq for DragEnd<P> {
    fn eq(&self, other: &Self) -> bool {
        let refused = match (&self.refused, &other.refused) {
            (Some(a), Some(b)) => Arc::ptr_eq(a, b),
            (a, b) => a.is_none() && b.is_none(),
        };
        self.op == other.op && self.at == other.at && self.payload == other.payload && refused
    }
}

/// How the drag of `source`'s payload of type `P` ended at a release in the previous frame: the operation of the drop
/// (`None` when no target took it), the release point in screen space, the payload and what the topmost target under a
/// release no target took refused. `None` after a cancel.
pub(crate) fn ended<P: Clone + 'static>(ctx: &Context, source: Id) -> Option<Finished<P>> {
    crate::runtime::replay::note_input(ctx, crate::runtime::inputs::Input::Drag);
    let frame = pass::root_frame_nr(ctx);
    board(ctx, |board| {
        let ended = board.end_read_in(frame).filter(|ended| ended.source == source)?;
        let payload = ended.values.iter().find_map(|value| value.downcast_ref::<P>().cloned())?;
        Some((ended.op, ended.at, payload, ended.refused.clone()))
    })
}

/// How the drag that carried a payload of type `P` ended at a release in the previous frame, whatever component started
/// it: the drop's operation (`None` when no target took it), the release point in the space of `layer`, the payload and
/// what the topmost target under a release no target took refused, as [`Cx::drag_ended`](crate::contract::Pointer::drag_ended)
/// reads them. `None` after a cancel, and in another window when the release point cannot be placed in it. For code
/// without the source's `Cx`, which tells its own drags apart by what the payload carries.
pub fn ended_with<P: Clone + 'static>(ctx: &Context, layer: Layer) -> Option<DragEnd<P>> {
    crate::runtime::replay::note_input(ctx, crate::runtime::inputs::Input::Drag);
    let frame = pass::root_frame_nr(ctx);
    let (op, at, from, origin, payload, refused) = board(ctx, |board| {
        let ended = board.end_read_in(frame)?;
        let payload = ended.values.iter().find_map(|value| value.downcast_ref::<P>().cloned())?;
        Some((ended.op, ended.at, ended.viewport, ended.origin, payload, ended.refused.clone()))
    })?;
    // A drag that ended in another window lies in that window's space, where it lay at the release; the reader reads it
    // in its own, or not at all when either window has no place on the desktop.
    let viewport = pass::current_viewport(ctx);
    let at = if from == viewport { at } else { WindowHost::of(ctx).place(viewport)?.local(origin?.to_desktop(at)) };
    let at = areas::layer_map(ctx, layer).map_or(at, |map| map.to_layer(at));
    Some(DragEnd { op, at, payload, refused })
}

/// The end hook: resolves this pass's registrations for the next pass, records the mark, requests the cursor,
/// and ends the session once its button is up. The session ends in the source window; when a target in another
/// window holds the drop, it waits there for two more frames: one in which that window finds the target under the
/// release, and one in which the target takes the drop.
pub(crate) fn end_pass(ctx: &Context) {
    let viewport = pass::current_viewport(ctx);
    let position = os_files_pointer(ctx, viewport, pointer::frame_raw(ctx).pos);
    // A modal this pass showed holds input: targets on layers below it, and on the window, never accept, except OS
    // files on a target that takes them there. A component's target takes them beside the modal's body, not under it.
    let os = carries_os_files(ctx);
    let scopes: Vec<(Option<Id>, Layer, Option<TargetReach>)> = PerViewport::<Targets>::with(ctx, viewport, |targets| {
        let through = |reach: TargetReach| Some(reach).filter(|reach| os && reach.under_modal);
        targets.this.iter().map(|registration| (registration.scope, registration.layer, through(registration.reach))).collect()
    });
    let at = if os { session_pointer(ctx) } else { None };
    let under_body = |layer: Layer| at.is_some_and(|at| overlay::modal_body_at_end(ctx, layer, at));
    let open: Vec<bool> = scopes
        .iter()
        .map(|(scope, layer, through)| {
            overlay::key_layer_at_end(ctx, scope.as_slice()) != LayerKeys::Blocked || through.is_some_and(|reach| reach.window || !under_body(*layer))
        })
        .collect();
    let aim = Aim::foreign(ctx);
    let refusals = PerViewport::<Targets>::with(ctx, viewport, |targets| std::mem::take(&mut targets.refused));
    // The topmost refusing target a modal this pass showed does not hold; on one layer, the one shown last.
    let refused = refusals
        .into_iter()
        .enumerate()
        .filter(|(_, (_, scope, _))| scope.is_none_or(|scope| overlay::key_layer_at_end(ctx, scope.as_slice()) != LayerKeys::Blocked))
        .max_by_key(|(at, (position, _, _))| (*position, *at))
        .map(|(_, (_, _, refused))| refused);
    let winner = PerViewport::<Targets>::with(ctx, viewport, |targets| {
        // Among targets of one rank the topmost layer in the order the overlay host handed egui wins, then the target
        // registered last: a target shown later lies over an enclosing one.
        let best = targets
            .this
            .iter()
            .enumerate()
            .filter(|(at, registration)| open[*at] && !registration.reach.covered)
            .max_by_key(|(at, registration)| (registration.reach.rank(), areas::layer_position(ctx, registration.layer), *at))
            .map(|(_, registration)| registration);
        targets.component = best.and_then(Registration::holds);
        // A target that keeps the drop takes none.
        let best = best.filter(|registration| !registration.reach.refuses);
        targets.winner_window = best.is_some_and(|registration| registration.reach.window);
        targets.pointer = position;
        targets.covered = CoveredTargets::among(targets.this.iter().zip(&open).filter(|(_, open)| **open).map(|(registration, _)| registration));
        let best = best.map(|registration| {
            ((registration.owner, registration.ordinal), (registration.shown.clone(), registration.op, registration.tokens.clone()))
        });
        targets.winner = best.as_ref().map(|(key, _)| *key);
        targets.won_at = aim.filter(|aim| targets.asked_at.is_some_and(|asked| asked.matches(*aim)));
        targets.this.clear();
        targets.asked.clear();
        best.map(|(_, won)| won)
    });
    let over_this_window = pointer::frame_raw(ctx).pos.is_some();
    let frame = pass::root_frame_nr(ctx);
    let let_go = board(ctx, |board| board.session.as_ref().and_then(|session| session.let_go));
    // A drag let go before it ran counts as held in its first frame: no other window has looked for its target yet.
    let held = board(ctx, |board| board.session.as_ref().map(|session| (session.os, session.button, session.dropped))).is_none_or(
        |(os, button, dropped)| {
            if os { dropped != Some(frame) } else { let_go.map_or_else(|| button_held(ctx, button), |up| frame <= up.runs_from) }
        },
    );
    let source = source_viewport(ctx);
    let is_source = source == Some(viewport);
    let origin = source.and_then(|source| WindowHost::of(ctx).place(source));
    if is_source {
        windows::note_source_pointer(ctx, viewport, pointer::frame_raw(ctx).pos);
    }
    let elsewhere = if is_source { held_elsewhere(ctx) } else { None };
    let raw = pointer::frame_raw(ctx);
    let button = board(ctx, |board| board.session.as_ref().and_then(|session| (!session.os).then_some(session.button)));
    let moved = windows::take_let_go(ctx, viewport);
    note_queued_release(ctx, viewport, &raw, moved);
    let (release_pos, release_mods) = let_go.map_or_else(|| release_of(ctx, &raw, button), |up| (up.at, up.mods));
    let ended_here = is_source && !held && board(ctx, |board| board.session.as_ref().is_some_and(|session| session.released.is_none()));
    let up = button.filter(|_| ended_here).map(|button| let_go.unwrap_or_else(|| LetGo::of(ctx, &raw, button, origin, moved)));
    // A drag let go before it ran keeps the windows that lay under its release then.
    let under_release = match (let_go, up) {
        (None, Some(up)) => windows_under(ctx, viewport, up.desktop, moving_window(ctx)),
        _ => board(ctx, |board| board.session.as_ref().map(|session| session.under_release.clone())).unwrap_or_default(),
    };
    let foreign_target = is_source
        && !held
        && (elsewhere.is_some()
            || foreign_winner(ctx, viewport)
            || up.is_some_and(|up| waits_for_covered(ctx, viewport, up.desktop, &under_release, winner.is_some())));
    let foreign_release = up.filter(|_| foreign_target);
    let release = if held && let_go.is_none() { raw.pos } else { release_pos.or(raw.pos) };
    let take_local = is_source && !held && !foreign_target && !os && winner.is_some();
    let local_delivery = is_source
        && board(ctx, |board| {
            board.session.as_ref().is_some_and(|session| session.local_release.is_some() && session.released.is_some_and(|released| frame > released))
        });
    let running = board(ctx, |board| {
        let mut untaken = None;
        if let Some(session) = &mut board.session {
            // Kept from the release on: a session a target in another window holds reports where it was let go.
            if is_source && session.released.is_none() && release.is_some() {
                session.last_pointer = release;
                // A queued drag's button went up in an earlier pass: its point lies where the window lay then.
                session.last_origin = let_go.filter(|up| up.at.is_some()).map_or(origin, |up| up.origin);
            }
            if let Some(refused) = refused {
                session.refused = refused;
            }
            // A drop a target took ends the session at the source's end hook in the frame it was taken, so a drag started
            // in the next frame runs.
            let expired = session.released.is_some_and(|released| {
                frame > released + 2 || (is_source && frame > released && (session.taken || session.local_release.is_some()))
            });
            if expired || (ended_here && !foreign_target && !take_local) {
                // A release no target took: the source reads it as a drag that ended where it was let go.
                if !session.taken && !session.os {
                    let values = std::iter::once(&session.payload).chain(&session.also).cloned().collect();
                    let at = session.last_pointer.unwrap_or_default();
                    untaken = Some(Ended {
                        source: session.source,
                        values,
                        op: None,
                        at,
                        viewport: session.viewport,
                        origin: session.last_origin,
                        refused: session.refused.clone(),
                        frame,
                    });
                }
                let next = std::mem::take(&mut session.hovering_next);
                board.session = (!next.is_empty()).then(|| os_session(next, viewport, frame));
                board.started += u64::from(board.session.is_some());
            } else if ended_here {
                session.released = Some(frame);
                session.foreign_release = foreign_release.map(|up| (up.desktop, up.mods));
                if foreign_target {
                    session.under_release = under_release;
                }
                if take_local {
                    session.local_release = Some((release, release_mods));
                }
            }
        }
        if let Some(ended) = untaken {
            board.record_end(ended);
        }
        if let Some(session) = &mut board.session {
            match &winner {
                Some((shown, _, tokens)) => session.mark = Some(ShownMark { viewport, shown: shown.clone(), tokens: tokens.clone() }),
                None if session.mark.as_ref().is_some_and(|shown| shown.viewport == viewport) => session.mark = None,
                None => {}
            }
        }
        board.session.is_some()
    });
    if !running {
        windows::clear_source_pointer(ctx);
    } else if is_source {
        note_released_over(ctx, origin);
    }
    if local_delivery {
        // The source reads the completed drop in the frame after delivery, even if the pointer is now idle.
        crate::runtime::egui::repaint::request(ctx);
    }
    if running && is_source {
        // Each of a release's passes until its delivery needs another one, also with the pointer idle.
        if delivering(ctx) {
            crate::runtime::egui::repaint::request(ctx);
        }
        // The windows the pointer may be over resolve their targets again.
        for other in pass::live_viewports(ctx).into_iter().filter(|other| *other != viewport) {
            crate::runtime::egui::repaint::request_of(ctx, other);
        }
    }
    if running && over_this_window {
        // The verdict the cursor below shows, kept for the item ghost's mark: the same two facts choose both.
        let taken_elsewhere = elsewhere == Some(Holds::Takes);
        let would_take = winner.is_some() || taken_elsewhere;
        board(ctx, |board| {
            if let Some(session) = &mut board.session {
                session.would_take = would_take;
            }
        });
        let keeps_hand = board(ctx, |board| board.session.as_ref().is_some_and(|session| session.keeps_hand));
        let taken = winner.map(|(_, op, _)| op).or_else(|| taken_elsewhere.then(|| current_operation(ctx, CopyKeys::Alt)));
        if let Some(op) = taken {
            let icon = match op {
                DropOperation::Copy if !keeps_hand => CursorIcon::Copy,
                DropOperation::Link if !keeps_hand => CursorIcon::Alias,
                _ => CursorIcon::Grabbing,
            };
            cursor::request(ctx, Cursor::System(icon), CursorPriority::DropTarget);
        } else {
            cursor::request(ctx, Cursor::System(CursorIcon::NotAllowed), CursorPriority::Drag);
        }
    }
}

/// Keeps the release of the drag that waits for the last drop when its button is up at the end of a pass of its window.
/// `moved` is where the pointer let go of a move the app ran of that window.
fn note_queued_release(ctx: &Context, viewport: ViewportId, raw: &pointer::PointerFrame, moved: Option<DesktopPoint>) {
    let waiting = board(ctx, |board| {
        let drag = board.queued.back().filter(|drag| drag.viewport == viewport && drag.let_go.is_none())?;
        Some((drag.button, drag.moving.viewport))
    });
    if let Some((button, moving)) = waiting.filter(|(button, _)| !button_held(ctx, *button)) {
        let up = LetGo::of(ctx, raw, button, WindowHost::of(ctx).place(viewport), moved);
        let under_release = windows_under(ctx, viewport, up.desktop, moving);
        board(ctx, |board| {
            if let Some(drag) = board.queued.back_mut() {
                drag.let_go = Some(up);
                drag.under_release = under_release;
            }
        });
    }
}

/// Where the running drag's pointer is on the desktop: at its release once one is kept or the running pass of the source window
/// has it, else where the windows know the pointer ([`WindowHost::drag_point`]). `None` where the desktop tells no places.
fn desktop_pointer(ctx: &Context) -> Option<DesktopPoint> {
    let viewport = pass::current_viewport(ctx);
    let (released, button) = board(ctx, |board| {
        let session = board.session.as_ref()?;
        Some((session.released_at(), (session.viewport == viewport && !session.os).then_some(session.button)))
    })?;
    let host = WindowHost::of(ctx);
    let raw = pointer::frame_raw(ctx);
    let own = raw.releases.iter().rev().find(|released| Some(released.button) == button && !released.synthesized);
    let own = own.zip(host.place(viewport)).map(|(released, place)| place.to_desktop(released.pos));
    released.unwrap_or_else(|| own.or_else(|| host.drag_point()))
}

/// What a component's target in another viewport than the running one, under the pointer, does with the drop: one that had
/// it in that viewport's last pass, or one its running pass registered. The main window's pass runs around the passes of
/// its OS windows, so what it registered in this frame, at the pointer the source window saw last, comes before their end
/// hooks: a release in an OS window right as the pointer reaches the main window's target still drops there. A refusal of the
/// last pass ends as the pointer leaves that window, so a release beside it in the same frame reaches the window-wide targets.
pub(crate) fn held_elsewhere(ctx: &Context) -> Option<Holds> {
    let viewport = pass::current_viewport(ctx);
    let at = desktop_pointer(ctx);
    let left = |window: ViewportId| {
        let host = WindowHost::of(ctx);
        at.zip(host.place(window)).is_some_and(|(at, place)| place.inside(at).is_none() && !host.lies_at(window, at))
    };
    let others = pass::live_viewports(ctx).into_iter().filter(|other| *other != viewport);
    others
        .filter_map(|other| {
            let (running, last) = PerViewport::<Targets>::with(ctx, other, |targets| {
                let running = targets.this.iter().filter(|registration| !registration.reach.covered).filter_map(Registration::holds);
                (running.max(), targets.component)
            });
            running.max(last.filter(|holds| *holds == Holds::Takes || !left(other)))
        })
        .max()
}

/// The place ([`DropTarget::place`]) of the drop a target of the running window would take, as the last pass left it, for
/// the target's `accept`: the drag keeps it, and it ends with the drag. `None` while no target of the window would take
/// the drop.
pub fn held_place(ctx: &Context) -> Option<Id> {
    let viewport = pass::current_viewport(ctx);
    board(ctx, |board| board.session.as_ref()?.mark.as_ref().filter(|mark| mark.viewport == viewport)?.shown.place)
}

/// Whether a viewport other than `viewport` has a target that took the pointer in its last pass.
fn foreign_winner(ctx: &Context, viewport: ViewportId) -> bool {
    pass::live_viewports(ctx)
        .into_iter()
        .filter(|other| *other != viewport)
        .any(|other| PerViewport::<Targets>::with(ctx, other, |targets| targets.winner.is_some()))
}

/// What the ghost layer paints: the session's preview and the mark of the target that would take a drop.
pub(crate) struct Ghost {
    pub preview: DragPreview,
    /// The env of the region the drag started in.
    pub env: Option<Env>,
    /// What the target that would take a drop shows, and the tokens of the target's region.
    pub mark: Option<(Marked, Arc<UiTokens>)>,
    /// Whether this window paints `mark`: not while a window above it shows the whole mark ([`windows::mark_is_lifted`]).
    pub paints_mark: bool,
    /// The source paints the outline of `mark`, which lies in its own window, while the ghost still needs the target for
    /// its preview.
    pub custom_outline: bool,
    /// A drop here would be taken: the verdict the cursor shows, which the item ghost's mark shows too.
    pub would_take: bool,
}

/// The running session's ghost data for the running viewport. The window the session moves lies over the mark of a
/// target in another window, so a window above both shows the mark, which stays in place while the drag goes on
/// ([`windows::lift_drop_mark`]). The target's own window paints it until that one is on the screen
/// ([`windows::mark_is_lifted`]). Where that one shows only the mark's opaque lines, the target's paints the rest
/// ([`windows::takes_lines`]).
pub(crate) fn ghost(ctx: &Context) -> Option<Ghost> {
    if delivering(ctx) {
        return None;
    }
    let viewport = pass::current_viewport(ctx);
    let (preview, env, mark, would_take, source, payload) = board(ctx, |board| {
        board.session.as_ref().map(|session| {
            let payload = Any::type_id(&*session.payload);
            (session.preview.clone(), session.env.clone(), session.mark.clone(), session.would_take, session.viewport, payload)
        })
    })?;
    let custom_outline = mark.as_ref().is_some_and(|mark| mark.viewport == source)
        && env.as_ref().is_some_and(|env| env.view().get::<CustomDropMark>().0 == Some(payload));
    let mark = mark.and_then(|mark| {
        let scale = if mark.viewport == viewport { 1.0 } else { windows::shows_mark_of(ctx, viewport, mark.viewport)? };
        Some((mark.shown.mapped(|point| point * scale), mark.tokens))
    });
    Some(Ghost { preview, env, mark, paints_mark: !windows::mark_is_lifted(ctx, viewport), custom_outline, would_take })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A drag started while the last drop is still on its way waits behind it, and the setting is for that one.
    #[test]
    fn keeping_the_hand_is_for_the_newest_drag() {
        let ctx = Context::default();
        let begin = |id: &'static str| {
            let env = Env::of_root(&ctx);
            start(&ctx, Id::unique(id), &env.view(), Arc::new(()), Vec::new(), DragPreview::None);
        };
        begin("first");
        board(&ctx, |board| {
            if let Some(session) = &mut board.session {
                session.released = Some(0);
            }
        });
        begin("second");
        keep_hand(&ctx);
        let kept = board(&ctx, |board| (board.session.as_ref().map(|drag| drag.keeps_hand), board.queued.back().map(|drag| drag.keeps_hand)));
        assert_eq!(kept, (Some(false), Some(true)));
    }
}
