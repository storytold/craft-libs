//! `SplitArea`, `Splitter` and `DockGroup`.
//!
//! `SplitArea` shows the docked tree of a `Layout` (craft-behavior's dock model): its body shows one `DockGroup`
//! per group at the rects `tree::frames` gives, and its handles resize the splits. A panel dragged from a group's
//! tab carries a `PanelDrag`; `SplitArea` is the drop target that says which group and side it lands on.

mod config;
pub mod divider;
mod drop;
mod event;
pub mod frame;
pub(crate) mod group;

pub(crate) mod floating;
mod panels;
mod placed;
pub(crate) mod root;
mod sources;
mod spec;
pub(crate) mod splitter;
pub mod stack;
#[cfg(feature = "suite")]
pub(crate) mod stories;
pub mod targets;
pub mod tree;
pub(crate) mod window_menu;
mod words;

mod commands;
#[doc(hidden)]
pub mod cross_window;
pub mod native;

pub use config::{DockConfig, DockMenuOrder, DockSides, DropMarks};
#[doc(hidden)]
pub use drop::{Arrangement, end_replaced_drags, float_follow_ups, released_in_place};
pub use drop::{DockDrag, DockDropTarget, DockDropped, DragUnit, float_drop, resolve_drop, start_group_drag, start_icon_drag};
pub use event::{DockEvent, FloatSpace, HidePanels};
pub use group::{
    BehindRows, DockGripMarks, DockGroup, DockGroupOutput, DockGroupStyle, GroupGrip, GroupGripOutput, GroupGripStyle, HeaderHook, MenuRows,
};

pub use floating::{FloatingGroup, FloatingGroupLook, FloatingGroupOutput, FloatingGroupStyle, WindowColumn};
pub use panels::{DockPanels, HeaderPlace, HeaderShare, PanelSpecs, SpecSource, open_panel_menu, request_actions};
#[doc(hidden)]
pub use panels::{close_requests, open_requests};
pub use placed::{Placing, placed_rect, with_area_rules};
pub use root::{DockRoot, DockRootOutput, DockRootStyle};
pub use sources::{DividerKind, DockSource, SourceKind};
pub use spec::{DockGrid, DockHeights, FlyoutHeight, PanelDocument, PanelSpec};
pub use splitter::{Splitter, SplitterRest, SplitterStyle};
pub use targets::{CardInset, ColumnCards, DockSizes, DockSpot, DockTargets, GroupDrag, ZoneRule};
pub use words::DockWords;

pub use commands::{
    ArrangeCommands, ArrangeSpace, Arranged, DockCommandNames, DockCommandWords, DockCommands, DockScene, DockTo, WorkspaceAsk, WorkspaceCommands,
    actions, arrange, arrange_states, dock_states, move_actions, run_workspace, workspace_states,
};

pub(crate) mod dock_column;
mod flyout;
pub(crate) mod iconic;

pub use dock_column::{
    ColumnArrow, ColumnBar, DockColumn, DockColumnOutput, DockColumnStyle, GroupSize, GroupView, column_cells, column_scrolls, fit_widths,
    group_heights, group_rects, scale_widths, stacked, stacked_height, stacked_saved_height, width_bounds,
};
pub use flyout::{Flyout, FlyoutOutput, FlyoutShown, FlyoutStyle, GroupAt};
#[doc(hidden)]
pub use iconic::place_flyouts;
pub use iconic::{
    FlyoutResize, IconGroupSeparator, IconicColumn, IconicColumnOutput, IconicColumnStyle, IconicMode, IconicSizes, forget_column_flyouts,
    forget_flyouts,
};
pub use window_menu::{WindowMenuRows, WindowMenuRowsOutput};

use crate::contract::{
    Access, Bind, BindMut, BodyCx, Common, Component, Container, ContainerProps, Cx, Edit as _, EditResponse, Focus as _, MemoKey, MemoProps as _,
    Name, Outcome, Pad, PaintUi, PartsCx, Pointer as _, Props as _, Role, Sizing, WordSetCx as _,
};
use crate::controls::disclosure::{Disclosure, DisclosureTurn};
use crate::runtime::commands::CommandRef;
use crate::runtime::derived::derived;
use crate::runtime::env::{AppValues, EnvValue, Label};
use crate::runtime::focus::{ActivateKeys, KeyUse};
use crate::runtime::memory::sub;
use crate::style::{ComponentStyle, FocusLook, StyleCx};
use craft_behavior::dock::{DockEdge, Layout, Node, SplitSize};
use craft_behavior::{Axis, EditEvents, Flow, GesturePhase, HitLevel, HitPriority, Metrics, PartKey, Sense};
use divider::{Divider, Drag};
use egui::{Pos2, Rect, Response, Vec2};
use std::fmt::Debug;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::Arc;
use tree::{FrameRules, SplitHandle};

/// The host's script name for a source's access node.
type SourceKeyFn<'a, P> = &'a dyn Fn(&SourceKind<P>) -> Option<Arc<str>>;
pub(crate) type SourceHintFn<'a, P> = &'a dyn Fn(&SourceKind<P>) -> Option<Label>;

const HANDLE: PartKey = PartKey::new("handle");
/// The fold button at the centre of a pair's handle (`SplitArea::fold_second`).
const FOLD: PartKey = PartKey::new("fold");

/// Where a divider's pointer drag started. Each move of the drag is measured from it, so a pane a move pushed gets its
/// room back when the pointer returns. The divider's place is not kept: each move takes it from where `layout` puts the
/// divider now, as the area's rect, the fold and the rules can change during the drag. When `alone` changes, the layout
/// shown is another one, so the drag starts over from it. A layout the host changes cancels the drag's gesture, and a
/// release in that pass moves nothing.
#[derive(Clone)]
struct DragStart<P> {
    /// Whether the first body showed alone.
    alone: bool,
    /// The layout as shown.
    layout: Layout<P>,
}

/// The memory slot of a handle's [`DragStart`] under the area's id.
const DRAG_START: &str = "divider_drag_start";

/// The stable key of a panel.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, crate::contract::MemoProps, crate::contract::PlainData)]
#[non_exhaustive]
pub struct PanelKey(pub u64);

impl PanelKey {
    /// The panel keyed `key`.
    pub const fn new(key: u64) -> Self {
        PanelKey(key)
    }

    /// The key of the panel `panel`, from its hash. Equal panels have equal keys.
    pub fn of<P: Hash + ?Sized>(panel: &P) -> Self {
        let mut hasher = DefaultHasher::new();
        panel.hash(&mut hasher);
        PanelKey(hasher.finish())
    }
}

/// A key names a panel: it has no place, so a replay at another place keeps it.
impl crate::runtime::Shift for PanelKey {
    fn shifted(&self, _: &egui::RecordShift) -> Self {
        *self
    }

    fn snapped(&self, _: &Self, _: f32) -> Self {
        *self
    }
}

/// A panel as its group's strip shows it.
#[derive(Clone, Debug, PartialEq, crate::contract::MemoProps)]
#[non_exhaustive]
pub struct PanelTitle {
    /// The panel.
    pub key: PanelKey,
    /// The tab's text.
    pub title: Label,
    /// Whether the panel's tab shows a close button, where the group's tabs close.
    pub closable: bool,
    /// The panel's toggle command: the tab resolves it for its marker and its hint.
    pub command: Option<CommandRef>,
    /// The number the tab shows after the title ([`PanelSpec::count`]).
    pub count: Option<usize>,
    /// The line under the header row while the panel is shown ([`PanelSpec::caption`]).
    pub caption: Option<Label>,
    /// The data colour before the tab's text ([`PanelSpec::swatch`]).
    pub swatch: Option<Option<craft_theme::Srgba>>,
    /// The panel's documents, as tabs after the group's panel tabs ([`PanelSpec::documents`]).
    pub documents: Vec<PanelDocument>,
    /// The panel shows no tab while it is alone in its group ([`PanelSpec::hide_lone_tab`]).
    pub hide_lone_tab: bool,
}

/// The tab titles of one group with their content key, taken once when they are made: a memoized view that holds them
/// feeds that key, not the titles. A host keeps a group's titles in a derived value so the key is taken only when they
/// are rebuilt.
#[derive(Clone, Debug)]
pub struct Titles {
    list: Arc<Vec<PanelTitle>>,
    key: u128,
}

impl Titles {
    /// The titles `list`, keyed by their content: this call walks them.
    pub fn from_content(list: Vec<PanelTitle>) -> Self {
        Titles { key: crate::contract::MemoKey::of(&list), list: Arc::new(list) }
    }

    /// The titles in tab order.
    pub fn as_slice(&self) -> &[PanelTitle] {
        &self.list
    }

    /// The panel and the document whose tab `key` is ([`PanelTitle::document_key`]); `None` for a panel's tab.
    pub fn document_of(&self, key: PanelKey) -> Option<(PanelKey, u64)> {
        self.list
            .iter()
            .find_map(|panel| panel.documents.iter().find(|document| panel.document_key(document.id) == key).map(|document| (panel.key, document.id)))
    }
}

/// Feeds the content key taken when the titles were made, not the titles.
impl Hash for Titles {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.key.hash(state);
    }
}

impl PanelTitle {
    /// A panel `key` titled `title`, not closable from its tab.
    pub fn new(key: PanelKey, title: impl Into<Label>) -> Self {
        PanelTitle {
            key,
            title: title.into(),
            closable: false,
            command: None,
            count: None,
            caption: None,
            swatch: None,
            documents: Vec::new(),
            hide_lone_tab: false,
        }
    }

    /// The key of the tab of the panel's document `id`.
    pub fn document_key(&self, id: u64) -> PanelKey {
        PanelKey::of(&(self.key, "document", id))
    }

    /// The data colour before the tab's text; `Some(None)` is the theme's empty swatch.
    #[must_use]
    pub fn swatch(mut self, swatch: Option<Option<craft_theme::Srgba>>) -> Self {
        self.swatch = swatch;
        self
    }

    /// The panel's documents.
    #[must_use]
    pub fn documents(mut self, documents: Vec<PanelDocument>) -> Self {
        self.documents = documents;
        self
    }

    /// Whether the panel shows no tab while it is alone in its group.
    #[must_use]
    pub fn hide_lone_tab(mut self, hide: bool) -> Self {
        self.hide_lone_tab = hide;
        self
    }

    /// The number the tab shows after the title.
    #[must_use]
    pub fn count(mut self, count: Option<usize>) -> Self {
        self.count = count;
        self
    }

    /// The line under the header row while the panel is shown.
    #[must_use]
    pub fn caption(mut self, caption: Option<Label>) -> Self {
        self.caption = caption;
        self
    }

    /// The panel's toggle command.
    #[must_use]
    pub fn command(mut self, command: Option<CommandRef>) -> Self {
        self.command = command;
        self
    }

    /// Whether the panel's tab shows a close button.
    pub fn closable(mut self, closable: bool) -> Self {
        self.closable = closable;
        self
    }
}

/// What a dragged tab carries.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct PanelDrag {
    /// The dragged panel.
    pub panel: PanelKey,
    /// The group the tab was in, named by its anchor panel.
    pub from: PanelKey,
    /// The size of that group where the drag started: a float of the panel takes it.
    pub source: Option<Vec2>,
    /// The size under its chrome of the window a float of a toolbar opens ([`FloatSpace::fitted`]), which it takes
    /// instead of `source` and of the panel's own float size; `None` for a panel whose window takes the size it is given.
    pub fitted: Option<Vec2>,
    /// The arrangement the drag started on, when it started in a dock area.
    pub(crate) started: Option<drop::Arrangement>,
}

/// The style of a split area: the docking sizes its frames, handles and keys read.
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct SplitAreaStyle {
    #[style(metrics)]
    metrics: Metrics,
    /// The ring around the handle that has keyboard focus.
    #[style(focus)]
    focus: FocusLook,
    /// The docking sizes: the dividers' gap, reach and key steps, and the groups' least extent and strip.
    sizes: DockSizes,
    /// The side of the fold button, as its disclosure face measures ([`Disclosure::side`]): a pair with a fold lays its
    /// handle out this thick.
    fold: f32,
}

/// What a split area reports: the layout's edits.
#[derive(Debug)]
#[non_exhaustive]
pub struct SplitAreaOutput<P> {
    /// The resize edits of the layout and the area's response.
    pub edit: EditResponse<Layout<P>>,
    /// The dividers drawn this pass: each split's path from the root (`false` for the first child), the rect of its
    /// handle and the id of the handle's accessibility node.
    pub dividers: Vec<(Vec<bool>, Rect, egui::Id)>,
    /// The path of the split whose divider was double-clicked this pass (`vec![]` for a pair); the host sets the
    /// default back. No layout edit is made.
    pub reset: Option<Vec<bool>>,
    /// The state the divider's fold button asked for this pass (`fold_second`): `Some(true)` folds the second body,
    /// `Some(false)` unfolds it; the host hands it back in the next pass.
    pub fold: Option<bool>,
}

/// The first body's share of a pair's room when its layout holds none: an even split.
const EVEN_SHARE: f32 = 0.5;

impl<P: Clone + PartialEq + Send + Sync + 'static> SplitAreaOutput<P> {
    /// The edits of a pair's size, in the unit the pair was given; an even `Ratio` when the root is not a split.
    pub fn pair_size(&self) -> EditEvents<SplitSize> {
        let size = |layout: Layout<P>| match layout.root {
            Some(Node::Split { size, .. }) => size,
            _ => SplitSize::Ratio(EVEN_SHARE),
        };
        self.edit.events.clone().map(size)
    }
}

impl<P: Clone + PartialEq + Send + Sync + 'static> Outcome for SplitAreaOutput<P> {
    type Value = Layout<P>;

    fn response(&self) -> &Response {
        &self.edit.response
    }

    #[cfg(feature = "testing")]
    fn story_facts(&self) -> crate::testing::StoryOutput {
        self.edit.story_facts()
    }
}

/// The docked tree of a layout, with a handle between neighbouring groups. Its body shows the groups, each at its
/// frame (`tree::frames` with the same rules). The frames are built again only when the caller's revision of the layout
/// and rules, the room, the sizes or the direction change, and in a pass whose divider drag or keys edit the layout.
#[derive(crate::contract::Component, crate::contract::Props)]
#[component(container, probe(SplitArea<'static, usize>))]
pub struct SplitArea<'a, P: Clone + Eq + Hash + Debug + Send + Sync + 'static> {
    #[common]
    common: Common,
    #[container]
    props: ContainerProps,
    layout: Bind<'a, Layout<P>>,
    rules: FrameRules<'a, P>,
    revision: u128,
    /// The accessibility name of the area's dividers, for a split whose dividers are not "Resize panels": "Resize
    /// preview", "Resize timeline".
    #[prop(into)]
    divider_label: Option<Label>,
    /// The script name the host gives each source's access node; none from the host, no key.
    #[prop]
    source_key: Option<SourceKeyFn<'a, P>>,
    /// The hint the host gives each handle ([`DockPanels::source_hint`]); none from
    /// the host, no hint.
    #[prop]
    source_hint: Option<SourceHintFn<'a, P>>,
    /// The paths of the splits whose handles `parts` declared this pass, by handle index.
    declared: Vec<Vec<bool>>,
    /// The path of the split whose handle was double-clicked this pass.
    reset: Option<Vec<bool>>,
    /// The frames of this run: the ones its revision keys, or those of the layout its own edit set.
    frames: Option<Arc<SplitFrames<P>>>,
    /// The fold option of a pair ([`SplitArea::fold_second`]): whether the second body is folded, and the name of the
    /// pane it folds.
    fold: Option<(bool, Label)>,
    /// The fold state the fold button asked for this pass.
    asked: Option<bool>,
    /// Whether the root split shows only its first body when both bodies' least sizes do not fit
    /// ([`Self::first_alone_when_tight`]).
    first_alone: bool,
    /// The area shows no divider ([`Self::without_dividers`]).
    bare: bool,
}

impl<'a, P: Clone + Eq + Hash + Debug + Send + Sync + 'static> SplitArea<'a, P> {
    /// A split area named `label` over `layout`, sized by `rules`. `revision` is the caller's revision of the layout
    /// and of everything the rules read: it moves whenever either changes. A mixed layout shows no handles.
    pub fn new(label: impl Into<Label>, layout: Bind<'a, Layout<P>>, rules: FrameRules<'a, P>, revision: u128) -> Self {
        let props = ContainerProps::new().arena(true).sizing(Sizing::Fill).pad(Pad::None);
        SplitArea {
            common: Common::new(),
            props,
            layout,
            rules,
            revision,
            divider_label: None,
            source_key: None,
            source_hint: None,
            declared: Vec::new(),
            reset: None,
            frames: None,
            fold: None,
            asked: None,
            first_alone: false,
            bare: false,
        }
        .label(label)
    }

    /// A two-body area: `bodies.0` first along `axis` and `bodies.1` after it, with one divider between them. The first
    /// body's size is a share of the room left after the divider (`SplitSize::Ratio`) or a length in points
    /// (`FixedFirst`, `FixedSecond`), clamped by `rules`; drags and keys keep the unit. The area reports them as
    /// [`SplitAreaOutput::pair_size`] and a double click on the divider as [`SplitAreaOutput::reset`]; the host hands
    /// the size back in the next pass. The body reads each body's rect with [`SplitFramesCx::group_frames`].
    /// `revision` is the caller's revision of everything the rules read.
    pub fn pair(label: impl Into<Label>, axis: Axis, bodies: (P, P), size: SplitSize, rules: FrameRules<'a, P>, revision: u128) -> Self {
        let mut key = MemoKey::new();
        revision.key(&mut key);
        (axis == Axis::X).key(&mut key);
        // `SplitSize` is foreign and non-exhaustive; its `Debug` names the unit and the value's shortest exact digits.
        format!("{size:?}").key(&mut key);
        key.feed_hash(&bodies);
        let root = Node::split(axis, size, Node::tabs(vec![bodies.0], 0), Node::tabs(vec![bodies.1], 0));
        Self::new(label, Bind::given(Layout::new(Some(root), Vec::new())), rules, key.finish())
    }

    /// A named option on the two-body [`pair`](SplitArea::pair): the divider handle carries a fold button named for
    /// `pane` that folds or unfolds the second body. `folded` is the state the host holds; the area reports the state
    /// asked for in [`SplitAreaOutput::fold`]. Folded, the second body takes no room and the divider stays as the handle.
    /// The handle is as thick as the fold button, shown or folded, so the button never paints over a body.
    #[must_use]
    pub fn fold_second(mut self, folded: bool, pane: impl Into<Label>) -> Self {
        self.fold = Some((folded, pane.into()));
        self
    }

    /// Whether the second body is folded.
    fn folded(&self) -> bool {
        matches!(self.fold, Some((true, _)))
    }

    /// The docking sizes this area lays out with: a pair with a fold lays its handle out as thick as the fold button.
    fn sizes_of(&self, style: &SplitAreaStyle) -> DockSizes {
        match self.fold {
            Some(_) => DockSizes { gap: style.fold, ..style.sizes },
            None => style.sizes,
        }
    }

    /// The fold button's name, which follows the state: "Show <pane>" while folded, "Hide <pane>" while shown.
    fn fold_name(cx: &Cx<'_, Self>, folded: bool, pane: &Label) -> String {
        let words = cx.words::<DockWords>();
        let template = if folded { &words.show_pane } else { &words.hide_pane };
        template.fill(&[("pane", cx.env.resolve(pane).as_str())])
    }

    /// Shows only the first body, over the whole area and with no divider, in a pass where the bodies' least sizes
    /// do not fit: along the axis both with the divider between them, across it the second body's. The frames take
    /// their least sizes from the rules' limits, which the host builds from its content's measured sizes and size
    /// tokens. The share is kept, and the pair comes back once there is room.
    #[must_use]
    pub fn first_alone_when_tight(mut self) -> Self {
        self.first_alone = true;
        self
    }

    /// Shows no divider, for a host that shows its groups after this area: a second area over the same layout, shown
    /// after them with an empty body, has the dividers. `revision` moves with this, too.
    #[must_use]
    pub fn without_dividers(mut self) -> Self {
        self.bare = true;
        self
    }

    /// The layout as shown in `rect`: with [`Self::first_alone_when_tight`] and a root split whose bodies do not fit,
    /// the layout with only the root's first child; else `None`, the layout itself. A folded pair keeps its fold
    /// handle, so its fold button stays to unfold it.
    fn alone(&self, layout: &Layout<P>, rect: Rect, sizes: &DockSizes) -> Option<Layout<P>> {
        let root = layout.root.as_ref().filter(|_| self.first_alone && !self.folded())?;
        let Node::Split { first, .. } = root else { return None };
        if tree::pair_fits(root, rect, sizes, &self.rules) {
            return None;
        }
        let mut shown = layout.clone();
        shown.root = Some((**first).clone());
        Some(shown)
    }

    /// The frames of this run (`SplitArea::frames`), else the ones derived for the caller's revision of `layout` and its
    /// split sizes in `rect`: a drag whose host takes only the commit shows sizes that no revision of the caller tells.
    fn frames_of(&self, ctx: &egui::Context, id: egui::Id, layout: &Layout<P>, rect: Rect, sizes: &DockSizes, rtl: bool) -> Arc<SplitFrames<P>> {
        if let Some(frames) = &self.frames {
            return Arc::clone(frames);
        }
        let mut splits = MemoKey::new();
        if let Some(root) = &layout.root {
            key_splits(root, &mut splits);
        }
        let key = FramesKey {
            revision: self.revision,
            splits: splits.finish(),
            rect,
            sizes: *sizes,
            rtl,
            folded: self.folded(),
            first_alone: self.first_alone,
        };
        derived(ctx, id.with("frames"), &key, || self.laid_out(layout, rect, sizes, rtl))
    }

    /// The frames of `layout` in `rect` as shown: folded where the pair's second body is, else the first body alone
    /// where [`Self::alone`] says so.
    fn laid_out(&self, layout: &Layout<P>, rect: Rect, sizes: &DockSizes, rtl: bool) -> SplitFrames<P> {
        let alone = self.alone(layout, rect, sizes);
        let mut frames = SplitFrames::of(alone.as_ref().unwrap_or(layout), rect, sizes, &self.rules, rtl, self.folded());
        if self.bare {
            frames.handles.clear();
        }
        frames
    }
}

/// Adds the sizes of the splits from `node` down to `key`.
fn key_splits<P>(node: &Node<P>, key: &mut MemoKey) {
    if let Node::Split { size, first, second, .. } = node {
        // As in `SplitArea::pair`.
        format!("{size:?}").key(key);
        key_splits(first, key);
        key_splits(second, key);
    }
}

/// What a split area's frames are built from: the caller's revision of the layout and rules, the sizes of the shown
/// splits, the room, the sizes, the direction, whether a pair's second body is folded and whether the first body may
/// show alone.
#[derive(crate::contract::MemoProps)]
struct FramesKey {
    revision: u128,
    splits: u128,
    rect: Rect,
    sizes: DockSizes,
    rtl: bool,
    folded: bool,
    first_alone: bool,
}

/// A split area's layout laid out in its rect: each group as its anchor panel and rect, each dock as its window edge
/// and rect, and each handle with the range its divider can travel.
struct SplitFrames<P: Send + Sync> {
    groups: SplitGroups<P>,
    docks: SplitDocks,
    handles: Vec<(SplitHandle, (f32, f32))>,
    /// The rect the first body of a folded pair lays out in; its dividers move within it. `None` unless folded.
    folded_body: Option<Rect>,
}

impl<P: Clone + Send + Sync> SplitFrames<P> {
    /// `layout` laid out in `rect`; `folded` folds the second body of a pair.
    fn of(layout: &Layout<P>, rect: Rect, sizes: &DockSizes, rules: &FrameRules<'_, P>, rtl: bool, folded: bool) -> Self {
        let Some(root) = layout.root.as_ref() else { return Self::none() };
        if folded && let Node::Split { axis, first, .. } = root {
            return Self::folded(first, *axis, rect, sizes, rules, rtl);
        }
        let mut frames = tree::frames(root, rect, sizes, rules, rtl);
        let handles = std::mem::take(&mut frames.handles)
            .into_iter()
            .map(|handle| {
                let range = tree::drag_range(root, rect, sizes, rules, &handle.path);
                (handle, range)
            })
            .collect();
        Self::with_handles(&frames, handles)
    }

    /// A pair with its second body folded: the first body fills the room but a strip `sizes.gap` thick at the end
    /// edge, which keeps the pair's handle. The handle travels nowhere, as the folded body has no size to give.
    fn folded(first: &Node<P>, axis: Axis, rect: Rect, sizes: &DockSizes, rules: &FrameRules<'_, P>, rtl: bool) -> Self {
        let (body, strip) = match axis {
            Axis::X => {
                let edge = (rect.max.x - sizes.gap).max(rect.min.x);
                (Rect::from_min_max(rect.min, Pos2::new(edge, rect.max.y)), Rect::from_min_max(Pos2::new(edge, rect.min.y), rect.max))
            }
            _ => {
                let edge = (rect.max.y - sizes.gap).max(rect.min.y);
                (Rect::from_min_max(rect.min, Pos2::new(rect.max.x, edge)), Rect::from_min_max(Pos2::new(rect.min.x, edge), rect.max))
            }
        };
        // `body` and `strip` are in reading order; the frames and the handle are mirrored for right-to-left.
        let flow = Flow::new(rect, rtl);
        let body = flow.to_physical(body);
        let mut frames = tree::frames(first, body, sizes, rules, rtl);
        let handle = SplitHandle { path: Vec::new(), axis, divider: flow.to_physical(strip), split: rect };
        // The pair's handle first, so the fold button stays on it; the first body's own dividers after it, each with its
        // path from the root (through the pair's first child) and its travel within the body.
        let inner = std::mem::take(&mut frames.handles).into_iter().map(|mut inner| {
            let range = tree::drag_range(first, body, sizes, rules, &inner.path);
            inner.path.insert(0, false);
            (inner, range)
        });
        let handles = std::iter::once((handle, (0.0, 0.0))).chain(inner).collect();
        Self { folded_body: Some(body), ..Self::with_handles(&frames, handles) }
    }

    /// The layout with the divider of `handle` moved by `delta` points in reading order, as these frames show `layout`:
    /// a divider inside a folded pair's first body moves within that body; the pair's own handle has no travel there.
    fn moved(
        &self,
        layout: &Layout<P>,
        rect: Rect,
        sizes: &DockSizes,
        rules: &FrameRules<'_, P>,
        handle: &SplitHandle,
        delta: f32,
    ) -> Option<Layout<P>> {
        let Some(body) = self.folded_body else { return moved(layout, rect, sizes, rules, handle, delta) };
        let (Some(Node::Split { first, .. }), [false, inner @ ..]) = (layout.root.as_ref(), handle.path.as_slice()) else { return None };
        let edits: Vec<_> = tree::drag_sizes(first, body, sizes, rules, inner, delta)
            .into_iter()
            .map(|(mut path, size)| {
                path.insert(0, false);
                (path, size)
            })
            .collect();
        if edits.is_empty() {
            return None;
        }
        let mut next = layout.clone();
        tree::apply_sizes(next.root.as_mut()?, &edits);
        Some(next)
    }

    /// The groups and docks of `frames`, with `handles`.
    fn with_handles(frames: &tree::Frames<'_, P>, handles: Vec<(SplitHandle, (f32, f32))>) -> Self {
        let (anchors, rects): (Vec<P>, Vec<Rect>) = frames.groups.iter().filter_map(|group| Some((group.anchor()?.clone(), group.rect))).unzip();
        let (edges, dock_rects): (Vec<DockEdge>, Vec<Rect>) = frames
            .groups
            .iter()
            .filter_map(|group| match group.node {
                Node::Dock { side, .. } => Some((*side, group.rect)),
                _ => None,
            })
            .unzip();
        SplitFrames {
            groups: SplitGroups { owner: None, anchors: Arc::from(anchors), rects: Arc::from(rects) },
            docks: SplitDocks { owner: None, edges: Arc::from(edges), rects: Arc::from(dock_rects) },
            handles,
            folded_body: None,
        }
    }

    fn none() -> Self {
        SplitFrames { groups: SplitGroups::empty(), docks: SplitDocks::root(), handles: Vec::new(), folded_body: None }
    }
}

/// The groups of the split area that published them, each anchor panel with its rect, as the area lays them out in the
/// run its body runs in: at the measuring run's rect, or at the real run's after its divider edits. Only that area's
/// own body reads them; `owner` is the area's id.
#[derive(Clone, PartialEq, crate::contract::MemoProps)]
struct SplitGroups<P: Send + Sync> {
    owner: Option<egui::Id>,
    #[memo_props(
        covered_by = "owner",
        reason = "only the split area's own body context reads its frames (`SplitFramesCx`), never a memoized view inside it"
    )]
    anchors: Arc<[P]>,
    #[memo_props(
        covered_by = "owner",
        reason = "only the split area's own body context reads its frames (`SplitFramesCx`), never a memoized view inside it"
    )]
    rects: Arc<[Rect]>,
}

impl<P: Send + Sync> SplitGroups<P> {
    fn empty() -> Self {
        SplitGroups { owner: None, anchors: Arc::from(Vec::new()), rects: Arc::from(Vec::new()) }
    }
}

impl<P: Clone + PartialEq + Hash + Send + Sync + 'static> EnvValue for SplitGroups<P> {
    fn root() -> Self {
        Self::empty()
    }
}

/// The docks of the split area that published them, each window edge with its rect, laid out and read as
/// [`SplitGroups`] are.
#[derive(Clone, PartialEq, crate::contract::MemoProps)]
struct SplitDocks {
    owner: Option<egui::Id>,
    #[memo_props(
        covered_by = "owner",
        reason = "only the split area's own body context reads its frames (`SplitFramesCx`), never a memoized view inside it"
    )]
    edges: Arc<[DockEdge]>,
    #[memo_props(
        covered_by = "owner",
        reason = "only the split area's own body context reads its frames (`SplitFramesCx`), never a memoized view inside it"
    )]
    rects: Arc<[Rect]>,
}

impl EnvValue for SplitDocks {
    fn root() -> Self {
        SplitDocks { owner: None, edges: Arc::from(Vec::new()), rects: Arc::from(Vec::new()) }
    }
}

/// What a split area's body reads of the area's frames, on its `BodyCx`.
pub trait SplitFramesCx {
    /// The groups of the split area whose own body this is, each as its anchor panel and its rect, with this pass's
    /// resize edits applied: a panel placed at its group's rect sits against the handle in the same pass. Empty on the
    /// body of any other view, including a container nested inside the area's closure.
    fn group_frames<P: Clone + PartialEq + Hash + Send + Sync + 'static>(&self) -> Vec<(P, Rect)>;

    /// The docks of the split area whose own body this is, each as its window edge and its rect, with this pass's
    /// resize edits applied. Empty on the body of any other view, including a container nested inside the area's
    /// closure.
    fn dock_frames(&self) -> Vec<(DockEdge, Rect)>;
}

impl SplitFramesCx for BodyCx<'_> {
    fn group_frames<P: Clone + PartialEq + Hash + Send + Sync + 'static>(&self) -> Vec<(P, Rect)> {
        let groups = self.env.get::<SplitGroups<P>>();
        if groups.owner != Some(self.resolved.id) {
            return Vec::new();
        }
        groups.anchors.iter().cloned().zip(groups.rects.iter().copied()).collect()
    }

    fn dock_frames(&self) -> Vec<(DockEdge, Rect)> {
        let docks = self.env.get::<SplitDocks>();
        if docks.owner != Some(self.resolved.id) {
            return Vec::new();
        }
        docks.edges.iter().copied().zip(docks.rects.iter().copied()).collect()
    }
}

/// The divider of `handle` in reading order, which can travel `range` from where it stands; `(0.0, 0.0)` where only
/// its place matters, as for its part and face.
fn divider_of(handle: &SplitHandle, range: (f32, f32), rect: Rect, sizes: &DockSizes, rtl: bool) -> Divider {
    let flow = Flow::new(rect, rtl);
    let (centre, split) = (flow.to_physical(handle.divider).center(), flow.to_physical(handle.split));
    let at = if handle.axis == Axis::X { centre.x } else { centre.y };
    Divider::new(handle.axis, at, split, (at + range.0, at + range.1), sizes.reach)
}

/// The layout with the boundary of `handle` moved by `delta` points in reading order; `None` when nothing moves.
fn moved<P: Clone>(
    layout: &Layout<P>,
    rect: Rect,
    sizes: &DockSizes,
    rules: &FrameRules<'_, P>,
    handle: &SplitHandle,
    delta: f32,
) -> Option<Layout<P>> {
    let root = layout.root.as_ref()?;
    let edits = tree::drag_sizes(root, rect, sizes, rules, &handle.path, delta);
    if edits.is_empty() {
        return None;
    }
    let mut next = layout.clone();
    tree::apply_sizes(next.root.as_mut()?, &edits);
    Some(next)
}

/// `edited`, an edit of the layout [`SplitArea::alone`] showed, put back into `layout`: its root as the first child of
/// `layout`'s root split, which keeps its second child and its share.
fn with_first<P: Clone>(layout: &Layout<P>, mut edited: Layout<P>) -> Layout<P> {
    let mut root = layout.root.clone();
    if let (Some(Node::Split { first, .. }), Some(body)) = (root.as_mut(), edited.root.take()) {
        **first = body;
    }
    edited.root = root;
    edited
}

impl<P: Clone + Eq + Hash + Debug + Send + Sync + 'static> Component for SplitArea<'_, P> {
    const ROLE: Role = Role::GROUP;
    /// The dividers' arrows, and Enter and Space for a pair's fold button: a part stop takes its component's keys.
    const KEYS: KeyUse = KeyUse::SPLITTER.with_activate(ActivateKeys::Both);
    type Style = SplitAreaStyle;
    type Output = SplitAreaOutput<P>;

    fn style(cx: &StyleCx<'_>, _: SplitAreaStyleKey<P>) -> SplitAreaStyle {
        // PLAN: the face cannot be measured with `cx.face` in `parts`: a body's measuring run lays the frames out in
        // `content_env` without running `parts`, so the thickness comes from the face's own size rule.
        SplitAreaStyle { metrics: Metrics::new(), focus: cx.focus_look(), sizes: DockSizes::style(cx), fold: Disclosure::side(cx.control()) }
    }

    fn sense(&self) -> Sense {
        Sense::empty()
    }

    fn bind(&mut self) -> Option<BindMut<'_, Layout<P>>> {
        Some(self.layout.reborrow())
    }

    /// The fold button is the area's one activation: Enter or Space on a focused divider moves nothing and asks
    /// nothing.
    fn activated(&self, cx: &Cx<'_, Self>) -> bool {
        cx.part_activated(FOLD).is_some()
    }

    fn flips_on_activation(&self, _: &Cx<'_, Self>, part: Option<craft_behavior::PartRef>) -> bool {
        part.is_some_and(|part| part.key == FOLD)
    }

    /// The handles: edge parts above the groups, each its own Tab stop that the arrow keys move. A pair with a fold
    /// adds the fold button at its handle's centre, its own Tab stop.
    fn parts(&mut self, rect: Rect, cx: &mut PartsCx<'_, Self>) {
        let Some(layout) = cx.value() else { return };
        let (sizes, rtl, side) = (self.sizes_of(cx.style), cx.flow.is_rtl(), cx.style.fold);
        let frames = self.frames_of(cx.ui.ctx(), cx.id, layout, rect, &sizes, rtl);
        for (at, (handle, _)) in frames.handles.iter().enumerate() {
            let divider = divider_of(handle, (0.0, 0.0), rect, &sizes, rtl);
            let hint = self.source_hint.and_then(|source_hint| source_hint(&SourceKind::Divider(DividerKind::Split(handle.path.clone()))));
            let part = divider::declare(cx, rect, HANDLE, at as u64, &divider);
            if let Some(hint) = hint {
                let _ = part.tooltip(hint);
            }
        }
        if self.fold.is_some()
            && let Some((handle, _)) = frames.handles.first()
        {
            // A tier above the divider's edge part: a press on the button folds, a press on the rest of the handle drags.
            cx.part(FOLD, Rect::from_center_size(handle.divider.center(), Vec2::splat(side)))
                .sense(Sense::CLICK | Sense::FOCUS)
                .priority(HitPriority::new(HitLevel::Handle, 0))
                .focusable()
                .over();
        }
        self.declared = frames.handles.iter().map(|(handle, _)| handle.path.clone()).collect();
        self.frames = Some(frames);
    }

    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        let Some(layout) = cx.value().cloned() else { return };
        let (rect, rtl, sizes, rules) = (cx.rect, cx.flow.is_rtl(), self.sizes_of(cx.style), self.rules);
        let folded = self.folded();
        let frames = self.frames_of(&cx.core.ctx, cx.core.id, &layout, rect, &sizes, rtl);
        if let Some((shown_folded, _)) = &self.fold
            && cx.part_activated(FOLD).is_some()
        {
            self.asked = Some(!*shown_folded);
        }
        // The divider edits apply to the layout as shown; with the first body alone, the edited body goes back in as the
        // root's first child, so the second body stays in the layout.
        let alone = self.alone(&layout, rect, &sizes);
        let shown = alone.as_ref().unwrap_or(&layout);
        let whole = |next: Layout<P>| if alone.is_some() { with_first(&layout, next) } else { next };
        let mut edited = false;
        for (at, (handle, _)) in frames.handles.iter().enumerate() {
            if cx.part(HANDLE.at(at as u64)).press.double_pressed() {
                self.reset = Some(handle.path.clone());
            }
            let divider = divider_of(handle, (0.0, 0.0), rect, &sizes, rtl);
            // Folded, the pair's handle has no travel: the folded body has no size to give. The first body's own dividers
            // still move.
            let dragged = divider::pointer(cx, HANDLE, at as u64, &divider).filter(|_| !(folded && handle.path.is_empty()));
            let slot = sub(cx.core.id, (DRAG_START, at));
            if let Some(Drag::Start(_)) = dragged {
                cx.begin();
                // A drag that ended without a release leaves its start behind.
                *cx.core.memory.shown::<Option<DragStart<P>>>(slot) = None;
            }
            // The drag's start moves the handle as each later move does, in the same pass.
            let coord = match dragged {
                Some(Drag::Start(coord) | Drag::To(coord)) => Some(coord),
                // The final moves can share a pass with the release. In that case the press reports
                // only Release, at the button-up position even if the pointer has since moved away. A gesture this pass
                // cancelled takes no position, so the release leaves the host's layout as it is.
                Some(Drag::Release) if cx.gesture().is_some_and(|phase| phase != GesturePhase::Cancel) => {
                    match cx.part(HANDLE.at(at as u64)).press.phase {
                        craft_behavior::PressPhase::Release { pos, .. } => Some(divider.along(rect, rtl, pos)),
                        _ => None,
                    }
                }
                _ => None,
            };
            // Every move applies the pointer's whole travel to the layout the press found, not to the one the last move
            // left.
            if let Some(coord) = coord {
                let start = cx.core.memory.recall::<Option<DragStart<P>>>(slot).filter(|start| start.alone == alone.is_some());
                let start = start.unwrap_or_else(|| {
                    let start = DragStart { alone: alone.is_some(), layout: shown.clone() };
                    *cx.core.memory.shown::<Option<DragStart<P>>>(slot) = Some(start.clone());
                    start
                });
                // Where the press's layout puts the divider under this pass's rect, fold and rules.
                let pressed = SplitFrames::of(&start.layout, rect, &sizes, &rules, rtl, folded);
                let from = pressed.handles.get(at).map_or(divider.at, |(handle, range)| divider_of(handle, *range, rect, &sizes, rtl).at);
                let next = frames.moved(&start.layout, rect, &sizes, &rules, handle, coord - from).unwrap_or(start.layout);
                if next != *shown {
                    cx.propose(whole(next));
                    edited = true;
                }
            }
            if let Some(Drag::Release) = dragged {
                cx.commit();
                *cx.core.memory.shown::<Option<DragStart<P>>>(slot) = None;
            }
        }
        let focused = cx.active_part().filter(|part| part.key == HANDLE).and_then(|part| part.index);
        if let Some(index) = focused
            && let Some((handle, range)) = frames.handles.get(index as usize)
            && !(folded && handle.path.is_empty())
        {
            let divider = divider_of(handle, *range, rect, &sizes, rtl);
            if let Some((_, coord)) = divider::keys(cx, HANDLE, &[(index, divider)], sizes.step, sizes.jump)
                && let Some(next) = frames.moved(shown, rect, &sizes, &rules, handle, coord - divider.at)
            {
                cx.set(whole(next));
                edited = true;
            }
        }
        // The layout this pass edited lays out from its own frames, in this pass.
        let frames = match cx.value() {
            Some(shown) if edited => Arc::new(self.laid_out(shown, rect, &sizes, rtl)),
            _ => frames,
        };
        self.frames = Some(frames);
    }

    /// The body lays the groups and docks out at the frames of this run: in a measuring run at its rect, in the real
    /// run after `update`'s divider edits.
    fn content_env(&self, cx: &Cx<'_, Self>, values: &mut AppValues) {
        let frames = match cx.value() {
            Some(layout) => self.frames_of(&cx.core.ctx, cx.core.id, layout, cx.rect, &self.sizes_of(cx.style), cx.flow.is_rtl()),
            None => Arc::new(SplitFrames::none()),
        };
        values.set(SplitGroups { owner: Some(cx.core.id), ..frames.groups.clone() });
        values.set(SplitDocks { owner: Some(cx.core.id), ..frames.docks.clone() });
    }

    fn paint_over(&mut self, ui: &mut PaintUi<'_>, cx: &Cx<'_, Self>) {
        let Some(layout) = cx.value() else { return };
        let (sizes, rtl) = (self.sizes_of(cx.style), cx.flow.is_rtl());
        let frames = self.frames_of(&cx.core.ctx, cx.core.id, layout, cx.rect, &sizes, rtl);
        for (at, (handle, _)) in frames.handles.iter().enumerate() {
            ui.face(HANDLE.at(at as u64), Splitter::new(handle.axis));
        }
        if let Some((folded, pane)) = &self.fold
            && let Some((handle, _)) = frames.handles.first()
        {
            // The caret points where a click moves the divider: toward the second body while it shows, back while it
            // is folded.
            let name = Self::fold_name(cx, *folded, pane);
            ui.face(FOLD, Disclosure::new(Bind::given(!*folded)).node(false).turn(DisclosureTurn::Along(handle.axis)).label(name));
        }
    }

    fn access(&self, access: &mut Access, cx: &Cx<'_, Self>) {
        let Some(layout) = cx.value() else { return };
        let (rect, rtl, sizes) = (cx.rect, cx.flow.is_rtl(), self.sizes_of(cx.style));
        let alone = self.alone(layout, rect, &sizes);
        let layout = alone.as_ref().unwrap_or(layout);
        let words = cx.words::<DockWords>();
        let given = self.divider_label.as_ref().map(|label| cx.env.resolve(label));
        let name = given.as_ref().map_or_else(|| words.resize.as_str(), Label::as_str);
        let frames = self.frames_of(&cx.core.ctx, cx.core.id, layout, rect, &sizes, rtl);
        for (at, (handle, range)) in frames.handles.iter().enumerate() {
            let divider = divider_of(handle, *range, rect, &sizes, rtl);
            let node = divider::describe(access, HANDLE, at as u64, &divider, name, sizes.step);
            // The node the area's divider source names (`SplitAreaOutput::dividers`) carries the host's whole key.
            if let Some(key) = self.source_key.and_then(|source_key| source_key(&SourceKind::Divider(DividerKind::Split(handle.path.clone())))) {
                node.full_key(key);
            }
        }
        if let Some((folded, pane)) = &self.fold
            && !frames.handles.is_empty()
        {
            let node = access.node(FOLD, Role::BUTTON);
            node.name = Name::Text(Self::fold_name(cx, *folded, pane));
            node.expanded = Some(!*folded);
        }
    }

    fn finish(self, cx: Cx<'_, Self>) -> SplitAreaOutput<P> {
        let dividers = self
            .declared
            .into_iter()
            .enumerate()
            .filter_map(|(at, path)| {
                let part = HANDLE.at(at as u64);
                let rect = cx.part_if_declared(part)?.rect;
                Some((path, rect, crate::runtime::access::sub_node_id(cx.core.id, part)))
            })
            .collect();
        SplitAreaOutput { edit: cx.edit_response(), dividers, reset: self.reset, fold: self.asked }
    }
}

impl<P: Clone + Eq + Hash + Debug + Send + Sync + 'static> Container for SplitArea<'_, P> {}
