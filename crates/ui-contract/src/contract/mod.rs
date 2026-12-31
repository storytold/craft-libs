//! The component traits, context types, `PaintUi`, `Looks`, the pipeline and its step functions, the label, body and item steps, the mount and overlay hosts and `contract::tooltip`.

pub(crate) mod body;
mod canvas_layer;
mod change;
mod collection;
mod container;
mod container_style;
mod cx;
pub(crate) mod editor;
pub use editor::{EditorHandle, EditorStep};
mod entry;
mod faces;
pub(crate) mod footer_slot;
pub mod ghost;
mod group;
mod held;
mod hosted;
pub(crate) mod items;
pub(crate) mod label;
mod lazy;
#[cfg(feature = "suite")]
pub(crate) mod level;
#[cfg(feature = "suite")]
mod level_table;
mod live_room;
mod looks;
mod memo;
pub(crate) mod memo_view;
mod mount;
pub mod overlay;
mod pages;
mod paint_ui;
mod props;
mod registry;
#[doc(hidden)]
pub mod reorder;
mod run;
mod sampler;
mod settle;
mod shell;
pub(crate) mod steps;
pub(crate) mod text;
pub mod toast;
pub mod tooltip;
mod values;

pub use crate::bind_tracked;
pub use crate::layout::{BodyLayout, RowAlign};
pub use crate::primitives::FacesCx;
pub use crate::runtime::access::{
    Access, FieldLabel, GridPlace, Name, Numeric, OutlineLevel, Politeness, PopupKind, Role, RunDirection, SetPosition, SubNode, announce,
};
pub use crate::runtime::commands::{CommandSet, Commands};
pub use crate::runtime::env::changes::AnyChange;
pub use crate::runtime::keys::MenuKey;
pub use crate::runtime::memory::{Remember, Savable, SaveKey, Slot};
pub use crate::runtime::motion::{Animate, Interpolate, MotionSpec, Presence, Tween, spec};
pub use crate::runtime::pending::{Job, Pending, Progress};
#[doc(hidden)]
pub use body::REORDER_BAND;
#[doc(hidden)]
pub use body::grip_band;
pub use body::keep_inside;
pub(crate) use canvas_layer::CanvasUnderlay;
pub use canvas_layer::{CanvasControl, CanvasLayer, publish_canvas_underlay};
#[cfg(feature = "testing")]
pub(crate) use change::PROBE;
pub use change::{Change, ChangeCx, Changeable};
pub(crate) use change::{Taken, change_kept, changed, note_measured};
// PLAN: assumed body::scroll::scroll_position(ctx: &Context, owner: Id) -> ScrollPos (widgets-w2)
pub use body::scroll::{reset_scroll, scroll_extent, scroll_position, scroll_revealing, scrolled_down_around};
#[doc(hidden)]
pub use body::{STRIP_BACK, STRIP_FORWARD};
pub use body::{WindowKeys, pad_of};
pub use collection::{
    ActivateOn, BarZoom, CollectionEvent, CollectionProps, CollectionResponse, ColumnAlign, ColumnEvent, ColumnKind, ColumnLayout, ColumnRemove,
    ColumnRequest, ColumnSort, ColumnSpec, ContextMenuRequest, DragPayload, DragPicture, DragScope, DragSelection, DropAt, DropKind, DropPayload,
    DropPlace, EdgePress, HeaderMenuRequest, HoverKeys, HoverLead, ItemKeys, LeadOnOpen, LeadSource, Line, ListDrag, OpenChange, PendingDrop, Rename,
    RenameTab, ReorderMove, ReorderRule, RowHeight, RowPressed, RowPreview, RowState, SelectMode, ShownRow, SpaceAction, ToggleColumn, ToggleEdit,
};
#[doc(hidden)]
pub use container::InBar;
#[doc(hidden)]
pub use container::InMenu;
pub use container::{
    BandFill, Bracket, Collapse, ContainerProps, ContentAlign, DragBand, EndRegion, EnterConfirms, FooterPlace, FooterRegion, Gap, HeaderEdge,
    HeaderParts, HeaderRegion, HeaderRoom, LeastHeight, LeastWidth, MostHeight, Mount, MoveBandCursor, Notch, POPOVER_PAD, POPUP_PAD, Pad, PadEdges,
    PaneEdge, PanelRules, PastEnd, PressKeepsFocus, QuietHeader, Scroll, ScrollAnchor, ScrollAxes, ScrollIndicator, SectionRhythm, ShellPane, Sizing,
    ThemeScope, WrapWidth,
};
pub use container_style::ContainerStyle;
pub use craft_tracked::{PlainData, Revision, Tracked};
pub use craft_ui_macros::{CommandSet, Component, Pattern, PlainData, Props, register_contract};
pub use cx::{
    Accessible, Activation, BodyCx, Cx, CxCore, DragEnd, Edit, Focus, ItemCx, ItemOpener, MeasureCx, PartBuilder, PartsCx, Pointer, Styled, WordSetCx,
};
#[doc(hidden)]
pub use cx::{END_ARROW, START_ARROW};
pub use cx::{THUMB, THUMB_END, THUMB_START};
pub use entry::{Entry, step_stop, step_stops};
#[doc(hidden)]
pub use footer_slot::FooterSlot;
pub use group::{GroupHandle, GroupKind, GroupState};
pub use held::Held;
pub use hosted::{Hosted, HostedKey, Hosting, HostingBody};
pub use items::{item_node, item_node_in};
pub use items::{lead_position, lead_slack};
// PLAN: assumed items::cancel_rename<K>(ctx: &Context, collection: Id) (panels-w12)
pub use crate::runtime::tip::{Tooltip, TooltipAt, TooltipSpec, TooltipWhen};
pub use items::{ColumnCommands, SweepApply, SweepStep, cancel_rename, commit_rename, item_part_open, rename_pending, request_rename, section_part};
pub use items::{EmptyTextStyle, HeaderTextStyle, PlaceholderRow};
#[doc(hidden)]
pub use items::{RowToggle, put_toggle_names};
pub use items::{measure_built_item, measure_item, show_item, show_item_in_flow};
#[doc(hidden)]
pub use label::colon_of;
pub use label::{
    AfterInk, CaptionAlign, CaptionColon, CaptionColumn, CaptionInk, CellWidth, FieldLabelRole, FieldLayout, FormControls, FormLabelColumn,
    GlyphColon, GlyphLabel, HeadCaptionColon, InsideLabel, InspectorLabelColumn, LabelGap, LabelKind, LabelPress, LabelScheme, LabelStyle,
    LinkLabelInk, LinkLabelUnderline, Scrub, SideLabel, UncaptionedRows, child_inset,
};
pub use lazy::Lazy;
#[doc(hidden)]
#[cfg(feature = "suite")]
pub use level::{Catalog, CatalogEntry, Level, StoryLayout, Surface, catalog, stale_table_rows, story_title};
pub use live_room::LiveRoom;
pub use looks::Looks;
pub use memo::{MemoKey, MemoProps, Stateless};
pub use memo_view::{MemoView, Outbox};
pub use overlay::{Overlay, OverlayUi, Overlays, Popup, PopupHandle, SizeLimits, Trigger};
pub use pages::Pages;
pub use paint_ui::{ColumnLead, PaintUi};
pub use props::{Common, Live, Props, Resolved};

impl Common {
    /// The fill axis requested by the caller's sizing.
    pub fn sizing_fill_axis(&self) -> Option<craft_behavior::Axis> {
        matches!(self.sizing, Some(Sizing::FillWidth | Sizing::Fill)).then_some(craft_behavior::Axis::X)
    }
}

#[doc(hidden)]
pub use registry::{CollectionEntry, ContainerEntry, Exemption, LeafEntry, PatternKind, PatternProbe, Probe, Registration, ShowEntry};
pub use sampler::{CanvasGesture, Sampler};
pub use settle::SettleCx;
#[doc(hidden)]
pub use steps::scrub_press_blocked as edit_target_press_blocked;
#[doc(hidden)]
pub use steps::style_of;
pub use text::{EDIT_MENU, drafts_parse, retire_drafts, selection_click_of, with_draft_owner};
pub use values::{Bind, BindCheck, BindMut, EditResponse, Hover, ItemOutput, NoValue, Outcome, Validity, ValueOf, clicked, pressed, response_of};

use crate::runtime::memory::sub;
use crate::runtime::overlay::CloseReason;
use crate::style::{ComponentStyle, Flags, StyleCx, StyleKey};
pub use craft_behavior::Input;
use craft_behavior::{CellSpace, ExtentKey, ItemLayout, ItemSource, PartRef, Proposal, RowWindow, ScrollPos, SelectionModel, Sense};
use egui::{Id, IdSalt, Pos2, Rect, Ui, Vec2};
use run::ShowAt;
use std::any::TypeId;
use std::hash::Hash;
use std::ops::Deref;

pub use crate::runtime::drag::{DragPreview, DropMark, DropTarget, DropZone, DropZones, NameBeside, OsFile, OsFiles, WindowDropTarget, ZoneShape};
pub(crate) use body::MOVE_BAND;
pub use craft_behavior::ColumnKey;
pub use craft_behavior::DropOperation;
pub use craft_behavior::MiddleButton;
pub use craft_behavior::ReorderKeys;
pub(crate) use run::measure_under;
#[cfg(feature = "testing")]
pub(crate) use steps::queue_reveal;
pub use steps::scroll_step;
pub(crate) use steps::{child_reveal, peek_reveal, queue_child_reveal, take_reveal};
pub(crate) use steps::{draft, keeping_ids};

/// Adds the runtime to `ctx`: `runtime::install` with the overlay host's ghost-layer painter in the end hook.
pub fn install(ctx: &egui::Context, spec: crate::runtime::InstallSpec) -> Result<(), crate::runtime::InstallError> {
    crate::runtime::install(ctx, spec.frame_layers(Some(overlay::paint_frame_layers)))
}

/// Where an element's id comes from.
#[derive(Clone, Copy, Debug, Default)]
#[non_exhaustive]
pub enum IdSource {
    /// Derived from the parent scope and the order of its siblings.
    #[default]
    Auto,
    /// An automatic id whose sibling order is tracked under the enclosing pattern's type.
    AutoFor(TypeId),
    /// A salt added to the parent scope's id.
    Salt(IdSalt),
    /// The caller's id.
    Id(Id),
}

/// The shapes of component: which show trait applies.
pub mod shape {
    /// A component with no body and no items.
    #[derive(Clone, Copy, Debug)]
    pub struct Leaf;
    /// A component whose caller supplies a body closure.
    #[derive(Clone, Copy, Debug)]
    pub struct Body;
    /// A component that shows an item per visible entry of a source.
    #[derive(Clone, Copy, Debug)]
    pub struct Items;
}

mod sealed {
    pub trait ShowShape {}
    impl ShowShape for super::shape::Leaf {}
    impl ShowShape for super::shape::Body {}
    impl ShowShape for super::shape::Items {}

    pub trait Show {}
    pub trait ShowContainer {}
    pub trait ShowCollection {}
}

/// The shape of a component, as a value: what a registration records.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum ShapeKind {
    /// No body and no items.
    Leaf,
    /// The caller supplies a body.
    Body,
    /// An item per visible entry of a source.
    Items,
}

/// Which show trait applies, and the shape's default sense.
pub trait ShowShape: sealed::ShowShape {
    /// The shape as a value.
    const KIND: ShapeKind;
    /// Leaf `CLICK | FOCUS`; body empty; items `CLICK | DRAG | FOCUS | WHEEL | TAKE_FOCUS`.
    const DEFAULT_SENSE: Sense;
}

impl ShowShape for shape::Leaf {
    const KIND: ShapeKind = ShapeKind::Leaf;
    const DEFAULT_SENSE: Sense = Sense::CLICK.union(Sense::FOCUS);
}

impl ShowShape for shape::Body {
    const KIND: ShapeKind = ShapeKind::Body;
    const DEFAULT_SENSE: Sense = Sense::empty();
}

impl ShowShape for shape::Items {
    const KIND: ShapeKind = ShapeKind::Items;
    const DEFAULT_SENSE: Sense = Sense::CLICK.union(Sense::DRAG).union(Sense::FOCUS).union(Sense::TAKE_FOCUS);
}

/// A token only craft-ui can build: the private field and `pub(crate)` constructor let derive output in any
/// crate implement the accessors below, while only craft-ui can call them.
#[derive(Debug)]
pub struct Internal(());

impl Internal {
    pub(crate) const fn new() -> Self {
        Internal(())
    }
}

/// Written by `#[derive(Component)]`; never by hand.
pub trait Meta {
    /// The shape: leaf, body or items.
    type Shape: ShowShape;
    /// The instance inputs the style depends on.
    type StyleKey: StyleKey;
    /// A leaf the `Canvas` body shows (`#[component(canvas_control)]`): its default sense is empty, so a press away
    /// from its parts reaches the tool, and its type is a canvas control.
    const CANVAS_CONTROL: bool = false;

    /// The style key of this instance.
    fn style_key(&self) -> Self::StyleKey;
    #[doc(hidden)]
    fn common(&self, _: Internal) -> &Common;
    #[doc(hidden)]
    fn common_mut(&mut self, _: Internal) -> &mut Common;
    /// Takes the caller's `Props::sizing`: a leaf keeps it in its `Common`; the derive writes a container's or a
    /// collection's into its `ContainerProps`, over the default its constructor set.
    #[doc(hidden)]
    fn set_sizing(&mut self, sizing: Sizing, _: Internal) {
        self.common_mut(Internal::new()).sizing = Some(sizing);
    }
    /// The component after `change`, when that is a `Changeable::Change` of its type; the derive writes it.
    #[doc(hidden)]
    fn changed(self, _change: &dyn std::any::Any, _cx: &ChangeCx<'_>) -> Self
    where
        Self: Sized,
    {
        self
    }
    /// Whether `change` is a `Changeable::Change` of the component's type; the derive writes it.
    #[doc(hidden)]
    fn takes_change(_change: &dyn std::any::Any) -> bool {
        false
    }
}

/// Written by the derive from a `#[container]` field, for containers and collections.
pub trait HasProps {
    #[doc(hidden)]
    fn props(&self, _: Internal) -> &ContainerProps;
}

/// The container show output: the component's own output and the body's result.
#[derive(Debug)]
pub struct Inner<O, R> {
    /// The component's own output.
    pub output: O,
    /// The body's result; `None` when the body did not run. A body may run twice in a pass (the measuring run, then
    /// the real run), and `inner` is the last run's value. A state change or a report made from it goes in
    /// [`Inner::settle`], which runs once per pass after the real run.
    pub inner: Option<R>,
    #[doc(hidden)]
    pub settle: Option<settle::SettleAt>,
}

impl<O, R> Inner<O, R> {
    /// Runs `f` once, after the pass's real run, with the body's memory (`keep`, `memory`, `saved`, `pending`,
    /// `take`, as the body has it) and the real run's result. It is not called when no real run ran the body (an
    /// inert container, a sizing parent, a closed gate) or when the body returned nothing. Writes made in `f` show
    /// from the next pass.
    pub fn settle<T>(&mut self, f: impl FnOnce(&mut SettleCx<'_>, &mut R) -> T) -> Option<T> {
        let at = self.settle.take()?;
        let inner = self.inner.as_mut()?;
        Some(at.run(|cx| f(cx, inner)))
    }

    /// Maps the component's own output and keeps the body's result and its settle handle.
    pub fn map_output<O2>(self, f: impl FnOnce(O) -> O2) -> Inner<O2, R> {
        Inner { output: f(self.output), inner: self.inner, settle: self.settle }
    }
}

impl<O, R> Deref for Inner<O, R> {
    type Target = O;

    fn deref(&self) -> &O {
        &self.output
    }
}

/// The most a component may measure on either side, in points.
pub const MAX_EXTENT: f32 = 32_768.0;

/// A type that only assembles components: a composition with no contract shape of its own (24.4).
///
/// A pattern has no pipeline, no style, no sense and no props of the contract. It shows components, and the
/// AccessKit node of its root container is the pattern's node. `#[derive(Pattern)]` writes this impl and registers
/// the type, so the components index lists it and the suite runs the cases that apply to what it shows: the
/// container and collection cases of its contents, and the role and name checks of every node. A type is a
/// `Component` or a `Pattern`, never both: a type with its own sensing, painting, popups or focus is a component.
///
/// A canvas tool and a stack dialog are patterns of their own kind (`#[pattern(tool)]`, `#[pattern(dialog)]`): they
/// are not components, and their stories show them through a canvas (`testing::tool_story`) or
/// a dialog.
pub trait Pattern {}

/// How a component that is not enabled looks (`Component::DISABLED`). Either way it takes no input, its access node
/// is disabled and the children it shows inherit the disabled state.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum DisabledLook {
    /// The style's Disabled state: `text.disabled` ink, the theme's disabled fills, and the data colours its `Draw`
    /// and its content painter's data paths paint (a tone dot, a swatch icon, a gradient ramp, document text) at
    /// `Opacity::DISABLED`, each keeping its hue. Controls whose look is chrome (buttons, fields, sliders, a gradient
    /// bar's stops) take it.
    States,
    /// The component paints its enabled look, and step 13 lays one veil over it: a rect of the surface it sits on at
    /// `1 - Opacity::DISABLED`, over its surface, its paint, its faces, the children it shows from `paint` and
    /// `paint_over`, not its focus ring. Each colour under the veil shows mixed toward that surface by the disabled
    /// share, and its parts do not show through each other. A component that shows data (a picture, a colour, a plot)
    /// takes it, so the data dims with the rest. The children of its body are not under the veil; each shows its own
    /// disabled look. A `Ui` egui disabled with its disabled alpha already fades the colours painted in it, so there
    /// the veil covers only paint callbacks, which egui does not fade.
    Faded,
}

/// What Escape does to a value component's running gesture (step 9).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
#[non_exhaustive]
pub enum EscapeEdit {
    /// Escape ends the gesture with `Cancel { Escape }`: the value goes back to where the gesture began.
    #[default]
    Cancel,
    /// Escape ends the gesture with `Commit`: the value keeps what the gesture picked. A transient picker that the
    /// host drives (a HUD over the canvas) closes on Escape and keeps the pick.
    Commit,
}

/// The core trait: every UI type is a `Component`.
pub trait Component: Meta + Sized {
    /// The AccessKit role.
    const ROLE: Role;
    /// The role used only for control feedback timing. A row shown as a list-box
    /// option can request immediate paint without changing its component type.
    fn feedback_role(&self) -> Role {
        Self::ROLE
    }
    /// Roles `access` may pick per instance.
    const ALT_ROLES: &'static [Role] = &[];
    /// How input reaches the component.
    const INPUT: Input = Input::Pointer;
    /// What Escape does to the running gesture.
    const ESCAPE: EscapeEdit = EscapeEdit::Cancel;
    /// Whether the component hosts popups: `false` skips the overlay bookkeeping of steps 9, 10, 12, 15 and 16.
    const OVERLAYS: bool = true;
    /// Whether the component declares parts, a text part or an editor part: `false` skips the parts step (the parts
    /// hook, the measure view it reads and the memory of the last state) and leaves the sense step with no part
    /// regions. A shape that declares parts of its own (a body's scroll parts, an item layout) still runs its hook.
    const PARTS: bool = true;
    /// Whether the component or its parts can take key focus: `false` skips the stop registration of step 7, except
    /// for the roving group of a body the shape declares.
    const STOPS: bool = true;
    /// The focus scope a leaf runs in, as `ContainerProps::focus` gives a container's: the leaf's own stop and its
    /// parts lie inside it, and `FocusPolicy::NONE` (the default) opens none. A scope that restores
    /// (`FocusPolicy::TAB_LAYER`) makes the stop focus came from its opener, so focus goes back there when the leaf
    /// goes away with focus inside (a canvas text editor hands it back to the canvas). Containers and collections take
    /// their scope from their props, not from this.
    const FOCUS_SCOPE: crate::runtime::focus::FocusPolicy = crate::runtime::focus::FocusPolicy::NONE;
    /// The focus scope this instance runs in. The default is `FOCUS_SCOPE`; a component whose scope is a choice of its
    /// caller (an editor that hands focus back to where it came from, or not) overrides it.
    fn focus_scope(&self) -> crate::runtime::focus::FocusPolicy {
        Self::FOCUS_SCOPE
    }
    /// Keys the focused component keeps from egui and the shortcut dispatcher.
    const KEYS: crate::runtime::focus::KeyUse = crate::runtime::focus::KeyUse::of(Self::INPUT);
    /// The keys this instance keeps in its current state. The default is `KEYS`; a component whose key use depends
    /// on its state (a field that records chords while recording) overrides it, so one component serves every state.
    fn keys(&self) -> crate::runtime::focus::KeyUse {
        Self::KEYS
    }
    /// Whether the component paints its label as visible text. `false` for a face that shows only an icon or a
    /// glyph: with no tooltip set, its label is then its tooltip, since the label is the only visible name the
    /// pointer can reach. A component whose answer varies per instance overrides `shows_label`. A canvas control's
    /// label is never its tooltip, whatever this says: its rect is the canvas, and its parts name themselves.
    const SHOWS_LABEL: bool = true;
    /// Whether the control draws only its mark and its text is the label step's, placed after it: a check box, a
    /// radio button or a switch. `Show::show` then runs the label step for an instance that carries a label and sits
    /// in no label scope. The label of a leaf label step (its own, `labelled`) is part of the control's hit target:
    /// mark, gap and label hover, press and activate as one.
    const LABELLED_AFTER: bool = false;
    /// Whether the component edits one value that several selected things cannot disagree on (a colour picker's
    /// area, strip or ramp: it edits the colour it is given). Such a type has no mixed state and no mixed story.
    /// Two sources: a canvas control (`#[component(canvas_control)]`) is single-value by kind, since it edits one
    /// layer's geometry; any other component declares it here.
    const SINGLE_VALUE: bool = false;
    /// Whether the binding is the component's view of what it shows (a time area's scroll and zoom, a navigator's
    /// canvas view), not a value the user edits. The wheel moves a view without focus, as it scrolls a scroll
    /// region; a bound value control takes it only while focused or armed.
    const BINDS_VIEW: bool = false;
    /// Whether a press on the component takes the keyboard even in a region whose presses leave it where it is
    /// (`PressKeepsFocus`): a menu bar, whose keys (the arrows between titles, Enter, the menus it opens) work on the
    /// bar itself, not on what the region's controls act on.
    const PRESS_TAKES_FOCUS: bool = false;
    /// How a disabled instance looks: token states (the default), or its enabled look faded.
    const DISABLED: DisabledLook = DisabledLook::States;
    /// Whether the component is a rule between groups of members (a divider). In a bar's line the bar draws it, as a
    /// divider line along the axis the rule fills, only when the member after it shows: a rule before a member the bar
    /// hides, or with no member after it, is not drawn, and a rule with no member before it takes no place either.
    const RULE: bool = false;

    /// The style type.
    type Style: ComponentStyle;
    /// `Response`, `EditResponse<T>` or a richer type.
    type Output: Outcome;

    /// Whether this instance paints its label as visible text; `SHOWS_LABEL` unless an instance prop decides, as
    /// `icon_only` does. It reads props only, never the paint record.
    fn shows_label(&self) -> bool {
        Self::SHOWS_LABEL
    }

    /// The muted line a `LABELLED_AFTER` control's label shows after its text (`SideLabel::detail`), as a radio's
    /// `detail`; none by default. It reads props only.
    fn label_detail(&self) -> Option<crate::runtime::env::Label> {
        None
    }

    /// How far the component paints outside its rect by design, in points (a graph node's ports sit on its edge).
    /// Steps 13 and 14 clip to the rect grown by this much; the paint-bounds suite case reads it.
    fn paint_outset(_tokens: &crate::style::UiTokens) -> f32 {
        0.0
    }

    /// The variant an instance that asks for none takes in `env`; `None` takes the style's first. A variant the caller
    /// asks for always stands. Read only `#[env(style)]` values, which the style cache keys on.
    fn default_variant(_env: &crate::runtime::env::Env) -> Option<craft_theme::Variant> {
        None
    }

    /// Whether the bound command enables this component. A compound control may remain enabled for an
    /// independently available action; its command action must still follow the command's own enabled state.
    /// Instance and inherited disabled states always take precedence.
    fn command_enabled(&self, command: &crate::runtime::commands::ResolvedCommand) -> bool {
        command.enabled
    }

    /// Pure function of the resolved context and the key.
    fn style(cx: &StyleCx<'_>, key: Self::StyleKey) -> Self::Style;

    /// The insets from `rect` to the content rect where the component is shown: the style's padding. A component
    /// whose insets follow its rect computes them here (a sheet's row headers hold the digits of the last row its view
    /// shows). Measuring adds the style's padding.
    fn padding(&self, _rect: Rect, style: &Self::Style) -> craft_behavior::Insets {
        style.metrics().padding
    }

    /// Content size only; the pipeline adds padding and minimum size.
    fn measure(&mut self, _cx: &MeasureCx<'_, Self>) -> Vec2 {
        Vec2::ZERO
    }

    /// Whether the component takes no space and skips painting, accessibility and interaction, including at an explicit rect.
    /// Collection items ignore this method, regardless of `Collection::MEMBERS`.
    fn inert(&self) -> bool {
        false
    }

    /// The axis along which the component takes all the room the flow offers when that is more than it measured,
    /// as a container with `Sizing::Fill` does: the width when its caller set `Sizing::FillWidth` (a search field
    /// before a count) or `Sizing::Fill` (which takes the height as well). A component that fills by what it is
    /// overrides it: a vertical rule fills its row's height.
    fn fills(&self) -> Option<craft_behavior::Axis> {
        self.common(Internal::new()).sizing_fill_axis()
    }

    /// The most height a leaf that fills its body's height takes, in points: the room over it stays empty after the
    /// leaf's last sibling (a color ramp that grows with its panel up to a band's height). A leaf that measures taller
    /// keeps its measure. No limit by default.
    fn fill_most(&self, _style: &Self::Style) -> Option<f32> {
        None
    }

    /// Whether the component's height follows the width it is given (a well held at an aspect): one that fills the
    /// width is measured again at the width its body gave it, so its height is its content's at that width.
    fn height_follows_width(&self) -> bool {
        false
    }

    /// Whether the content is made to be cut where it does not fit: an elided line or a path. In a row too short for
    /// its children such a component narrows to its least before any other gives way, so labels beside it stay whole.
    fn cut_first(&self) -> bool {
        false
    }

    /// Whether the component breaks its content onto more lines where it does not fit, so it shows whole at its least (a
    /// link that wraps). In a row too short for its children it narrows before the labels beside it are cut. A
    /// component that takes no click or focus and is taller at its least does so without saying it. A bar does not narrow
    /// it first, and one that keeps its line there reports that line as its least.
    fn wraps_whole(&self) -> bool {
        false
    }

    /// The root's sense; the shape's default unless a canvas control.
    fn sense(&self) -> Sense {
        if Self::CANVAS_CONTROL { Sense::empty() } else { <Self::Shape as ShowShape>::DEFAULT_SENSE }
    }

    /// The distance one wheel line scrolls the component when it senses the wheel itself: the service converts the
    /// device's lines to points with it. A scroll region and a collection state theirs in their props.
    fn wheel_notch(&self) -> craft_behavior::WheelNotch {
        craft_behavior::WheelNotch::DEFAULT
    }

    /// The modifiers the component's own wheel taker is gated to (`WheelTaker::only_with`): it takes only the wheel
    /// turned with exactly these held, and every other turn goes on as if it were absent. `None`, the default, takes
    /// every turn the sense asks for. The `Sense` names the wheel shares the gate applies to (empty: every share the
    /// taker senses), so a component can scroll plainly and zoom only with a modifier (L-95).
    fn wheel_gate(&self) -> Option<(craft_keymap::Mods, craft_behavior::Sense)> {
        None
    }

    /// Named sub-rects: thumbs, chevrons, handles, segments and the roving groups over them.
    fn parts(&mut self, _rect: Rect, _cx: &mut PartsCx<'_, Self>) {}

    /// Value components return their binding; the same binding on every call, with no side effects.
    fn bind(&mut self) -> Option<BindMut<'_, ValueOf<Self>>> {
        None
    }

    /// Whether `host`, a value the app wrote back, is the value `proposed` as the component holds values: a host that
    /// stores a proposal rounded to the component's precision has not changed the document under a gesture. The
    /// gesture's host-change check compares with this.
    fn same_value(&self, proposed: &ValueOf<Self>, host: &ValueOf<Self>) -> bool {
        proposed == host
    }

    /// Lets a drag on the scrub's sources (the side label, the body, a part) change the value; the pipeline runs the
    /// gesture (16.3, B2).
    fn scrub(&self) -> Option<Scrub<ValueOf<Self>>> {
        None
    }

    /// The scroll offset's owner when the app drives scrolling; `None` keeps it in session memory. The app restores a
    /// scroll position, or keeps the content under the pointer fixed across a zoom, by writing it.
    /// A bound offset stays the app's plain offset: it does not follow content whose extents change before the view.
    /// A collection aligned to its end (`ContentAlign::End`) holds its vertical offset as the distance from its end
    /// instead, so the rows at the end stay put as rows come and go before them.
    fn scroll(&mut self) -> Option<BindMut<'_, ScrollPos>> {
        None
    }

    /// App values for content the component does not build: its body or its items. Runs at step 13, and in a measuring run of the body before it.
    fn content_env(&self, _cx: &Cx<'_, Self>, _values: &mut crate::runtime::env::AppValues) {}

    /// After sensing, before paint: value maths, memory, popup triggers.
    fn update(&mut self, _cx: &mut Cx<'_, Self>) {}

    /// Anchored popups. Runs before flags and paint.
    fn overlay(&mut self, _ui: &mut OverlayUi<'_>, _cx: &mut Cx<'_, Self>) {}

    /// Value-driven flags (checked, open, invalid, busy).
    fn flags(&self) -> Flags {
        Flags::empty()
    }

    /// The selection part whose primary click activates the component after paint.
    const SELECTION_ACTIVATION: Option<craft_behavior::PartKey> = None;

    /// When a bound command fires; the default is a primary click or `Intent::Activate`.
    fn activated(&self, cx: &Cx<'_, Self>) -> bool {
        cx.activation().is_some()
    }

    /// Whether an activation while `part` is the focused part (`None` for the component's own focus) flips something
    /// back and forth, as a check, a disclosure or a popup does: a held Enter or Space then activates at its press, and
    /// its auto-repeats activate nothing. The default is a component that shows a `bool`, with the focus on the
    /// component itself. A bound toggle command and the popup of the focused part (`PartBuilder::toggles`) flip
    /// whatever this returns.
    fn flips_on_activation(&self, cx: &Cx<'_, Self>, part: Option<PartRef>) -> bool {
        part.is_none() && steps::shows_two_states(cx)
    }

    /// Content only; surface, state fill and focus ring are painted by the pipeline.
    fn paint(&mut self, _ui: &mut PaintUi<'_>, _cx: &Cx<'_, Self>) {}

    /// Content above the body or items.
    fn paint_over(&mut self, _ui: &mut PaintUi<'_>, _cx: &Cx<'_, Self>) {}

    /// The rect inside the component its own tooltip hangs from, or its field's when it shows that one, in the
    /// component's layer; `None`, the default, hangs it from the whole rect. A component that draws its content at one
    /// edge of a wider hit area returns the part the content stands in (an icon button at the end of a caption row).
    /// The hit area stays the whole rect, and the tooltips of parts hang from the parts. An anchor the clip hides whole
    /// is not used.
    fn tooltip_anchor(&self, _cx: &Cx<'_, Self>) -> Option<Rect> {
        None
    }

    /// Whether what a click on `part` opens and closes is open now, for a part whose node says
    /// `SubNode::expands_by_click`; `None` when the click no longer opens and closes anything. The node said `shown`,
    /// which the default gives back, and the app can have changed it since. An Expand of an open part, or a Collapse of
    /// a closed one, then clicks nothing. The pipeline asks before `update`, for such a request only.
    fn part_expanded(&self, _part: craft_behavior::PartRef, shown: bool) -> Option<bool> {
        Some(shown)
    }

    /// Value, range, relations, sub-nodes and custom actions beyond role, label and flags.
    fn access(&self, _access: &mut Access, _cx: &Cx<'_, Self>) {}

    /// The shown value as the component words it ("40.0", "20 to 60"), which assistive technology reads and a viewer
    /// shows beside the component (`Outcome::value_text`); `None` for a component that words no value. Every pass
    /// asks it, measuring runs included, so it reads the props, the shown value and the environment only. Step 16
    /// gives it to the node, as the numeric value's text or else as the node's value.
    fn value_text(&self, _cx: &Cx<'_, Self>) -> Option<String> {
        None
    }

    /// Words `value` as the control shows it ("40.0", "20 to 60"); `None` for a component that words no value. The
    /// reset dot's tooltip names the default with it, and `value_text` of a slider or dial calls it with the shown
    /// value.
    fn word_value(&self, _value: &ValueOf<Self>, _cx: &Cx<'_, Self>) -> Option<String> {
        None
    }

    /// Builds the output from the finished context.
    fn finish(self, cx: Cx<'_, Self>) -> Self::Output;
}

/// Implemented by the allowlisted components that paint content with a raw painter (a preview, a waveform).
/// `PaintUi::content_painter` takes no other component.
pub trait ContentPainter: Component {}

/// A component whose caller supplies a body.
pub trait Container: Component + HasProps + Meta<Shape = shape::Body> {
    /// The open state's owner: the caller's binding. `None`: a session slot under the id.
    fn open(&mut self) -> Option<BindMut<'_, bool>> {
        None
    }

    /// Settles the props an app's root values decide, before the run reads them: a dialog's header under the app's
    /// dialog header look. Called at the start of every show and every measure, with the env the container shows in.
    fn adapt(&mut self, _env: &crate::runtime::env::Env) {}

    /// Fills the header region the body step laid out.
    fn header(&mut self, _ui: &mut Ui, _cx: &mut BodyCx<'_>) {}

    /// The room the container's own parts take at the edges of its header's line (a menu button, a drag band). The
    /// header's children take the rest; `parts` declares the parts in `PartsCx::header_slot` with
    /// `PartsCx::header_part`.
    fn header_parts(&self, _cx: &MeasureCx<'_, Self>) -> HeaderParts {
        HeaderParts::NONE
    }

    /// Fills the header's trailing region.
    fn controls(&mut self, _ui: &mut Ui, _cx: &mut BodyCx<'_>) {}

    /// The height of the band the container's own parts take right under its body (a docked scroll bar), above a
    /// footer region. The body is shorter by the band and the container taller; `parts` declares the parts in
    /// `PartsCx::footer_band`. Zero: no band.
    fn footer_parts(&self, _cx: &MeasureCx<'_, Self>) -> f32 {
        0.0
    }

    /// Fills the footer region.
    fn footer(&mut self, _ui: &mut Ui, _cx: &mut BodyCx<'_>) {}

    /// Fills the lead slot before the beside label (`ContainerProps::lead`): one icon-only control, outside the label's
    /// scope, so the label names the body's control, not the lead.
    fn lead(&mut self, _ui: &mut Ui, _cx: &mut BodyCx<'_>) {}

    /// The labels of the column buttons that may stand in a row in an end-region footer, or `None` when the footer
    /// keeps its layout. The fit cache compares these labels with the measured sizes.
    fn footer_reflow_labels(&self) -> Option<Vec<crate::runtime::env::Label>> {
        None
    }

    /// Fills the region under the body and above the footer, whatever the footer's place.
    fn body_end(&mut self, _ui: &mut Ui, _cx: &mut BodyCx<'_>) {}

    /// Fills the end region, after the body.
    fn end(&mut self, _ui: &mut Ui, _cx: &mut BodyCx<'_>) {}

    /// The container closed, and why: a layer's dismissal rule, a close the body or footer asked for with
    /// `BodyCx::request_close_as`, `overlay::request_close`, or the OS closing its window. Called once for a close,
    /// at step 15 or, for a dismissal rule, right after the pass.
    fn closed(&mut self, _why: CloseReason) {}

    /// The user moved or resized the container's layer: by the move band, a grip or the keyboard Move and Size
    /// modes. Called for each step of the gesture, so a container whose layer the caller places (`Overlay::placed`)
    /// can take the rect it reports. A viewport mount in an OS window is called once per change of the window's outer
    /// rect, with `Commit`.
    fn placement_changed(&mut self, _change: &overlay::PlacementChange) {}
}

/// A component that shows an item per visible entry of a source.
pub trait Collection: Component + HasProps + Meta<Shape = shape::Items> {
    /// The item key.
    type Key: Clone + Eq + Hash + Send + Sync + 'static;
    /// Kept in session memory so step 8 can hit-test against last frame's layout.
    type ItemLayout: ItemLayout + Clone + Send + Sync + 'static;
    /// The selection model.
    type Selection: SelectionModel<Self::Key>;
    /// The item component.
    type Item<'r>: Component<Output: ItemOutput<Self::ItemEvent>> + Meta<Shape = shape::Leaf>;
    /// Events an item reports.
    type ItemEvent: 'static;

    /// Whether the items are members of the collection's run instead of runs of their own. Each visible item is then
    /// sensed with its parts as a member of the collection's arena, painted at its row with the row's flags, and
    /// reported as an access sub-node of the collection, its parts' nodes under it; its `tooltip`, or its hovered part's,
    /// shows as the collection's while the pointer rests on it. The item's `style`, `measure`, `sense`, `flags`,
    /// `parts`, `update`, `paint`, `paint_over`, `access` and `finish` run, so its output gives the item event, open
    /// request and label rect as a run's does. A member has no stop and no focusable part, shows no popup, edits no
    /// value and takes no rich tooltip.
    const MEMBERS: bool = false;

    /// Opt draw-only items into a shared run in a transformed body. Unlike [`Self::MEMBERS`], these items can
    /// extend past their row and use the body's view to clip their accessible bounds. A row with a rich
    /// tooltip ([`ItemCx::tip`]) or an auto-height detail body ([`ItemCx::detail`]) keeps its own run.
    ///
    /// Switching between a shared run and a row's own run changes the row's accessibility ID even if
    /// its key stays the same. Keep batching, the presence of a body transform and each row's eligibility
    /// stable while an assistive client holds a target. If adding or removing a rich tooltip or opening
    /// or closing a detail changes the run, reacquire the row from the updated tree before retrying
    /// a click or focus request.
    fn batch_transformed_items(&self) -> bool {
        false
    }

    /// Plain data: selection mode, reorder, rename, columns.
    fn items(&self) -> &CollectionProps;

    /// The selection binding; `None` keeps it in session memory.
    fn selection(&mut self) -> Option<BindMut<'_, Self::Selection>> {
        None
    }

    /// The column arrangement binding; `None` keeps it in the header's own memory. The header starts each pass from
    /// the bound layout and writes each change into it.
    fn column_layout(&mut self) -> Option<BindMut<'_, ColumnLayout>> {
        None
    }

    /// The grid a model of cells selects in (17.7). The item step passes the grid it knows, the source's rows and the
    /// layout's columns with the rows the layout hides left out; a sheet adds its merged cells, hidden columns and
    /// locked cells from its model.
    fn cell_space<'s>(&'s self, space: CellSpace<'s, Self::Key>) -> CellSpace<'s, Self::Key> {
        space
    }

    /// A one-shot request to scroll an item into view.
    fn reveal(&self) -> Option<&Self::Key> {
        None
    }

    /// Centre an explicit reveal in the collection's own viewport so neighbouring rows are visible too.
    /// Key movement and other implicit reveals still use the nearer edge.
    fn center_reveal(&self) -> bool {
        false
    }

    /// A one-shot request to move the lead to an item, taken before the pass's keys act on the lead. It does not scroll
    /// and reports no lead move. A disabled item or a section header is not taken. The bound keyboard lead, when the
    /// collection has one, takes precedence.
    fn lead_to(&self) -> Option<&Self::Key> {
        None
    }

    /// The layout of `source` at `width`.
    fn item_layout(&self, source: &dyn ItemSource<Self::Key>, width: f32, cx: &StyleCx<'_>) -> Self::ItemLayout;

    /// The layout of `source` in `room`, given the layout of the last pass. An implementor may reuse `previous`
    /// when the width and the rows stamp are the same and the source's revision has not moved; the default builds
    /// the layout anew. `item` is the largest ideal size of the items when the collection `measures_items`.
    fn item_layout_in_room(
        &self,
        _previous: Option<Self::ItemLayout>,
        source: &dyn ItemSource<Self::Key>,
        room: Vec2,
        _item: Option<Vec2>,
        cx: &StyleCx<'_>,
    ) -> Self::ItemLayout {
        self.item_layout(source, room.x, cx)
    }

    /// `layout` made `bar` narrower and no higher, for rows that lie beside the scroll bar while it shows: a grid whose
    /// tiles fill the width answers it, so the bar covers no tile. `None`, the default, leaves the bar over the end of
    /// the rows. The items step asks for it when the rows run past the view or the bar zooms them, at most twice a pass.
    fn layout_beside_bar(&self, _layout: &Self::ItemLayout, _bar: f32) -> Option<Self::ItemLayout> {
        None
    }

    /// Told which layout the rows use once `layout_beside_bar` gave one: that layout, also where its rows then fit and no
    /// scroll bar shows, or the one across the full width where the rows fit at that width. Without this call the rows
    /// use the layout `item_layout_in_room` gave. A collection that keeps its layout for `parts` keeps this one in its
    /// place.
    fn layout_settled(&self, _layout: &Self::ItemLayout) {}

    /// Whether the layout sizes its items from their own measure: the items step measures every item at its ideal
    /// size and hands the largest to `item_layout_in_room` and `ideal_width`. The measure is kept while the items' inputs
    /// hold (the rows stamp or the source's revision, the item count, the room, the env, `dress_inputs`, in a view
    /// `filtered` made the items' positions in the caller's source, and in a scope with a `Change` every value of the
    /// scope).
    fn measures_items(&self) -> bool {
        false
    }

    /// Whether the width the collection asks for, where its body does not give it one, holds its widest row. A
    /// collection whose cells take their size from the collection (a grid of thumbnail cards) answers false: it asks
    /// for `ideal_width`, and the items step does not build its items to measure a width it does not read. On by
    /// default.
    fn width_from_items(&self) -> bool {
        true
    }

    /// What `dress` reads of the collection, hashed: a kept measure of the items serves only while it is the same.
    fn dress_inputs(&self) -> u64 {
        0
    }

    /// The width the collection asks for when it takes its width from its content, over its widest row: a grid of
    /// cards asks for its declared number of columns. 0 asks for nothing. `item` is as `item_layout_in_room` gets it;
    /// `line` is the rows side by side, their ideal widths added up and their count, for a collection whose rows
    /// stand in a line (measured with `measures_items`, else empty).
    fn ideal_width(&self, _item: Option<Vec2>, _line: Line, _cx: &StyleCx<'_>) -> f32 {
        0.0
    }

    /// A view of `source` for this pass, such as the rows a filter keeps; `None` shows `source` as it is. `kept` is the
    /// item whose rename runs: the view keeps it whether or not it matches, so it is named in place. `ItemCx::at` uses
    /// the position returned by `ItemSource::given_at`. When that returns `None`, it uses the first position of the
    /// item's key in `source`, or the position in the view if the key is absent.
    fn filtered<'s>(
        &self,
        _source: &'s dyn ItemSource<Self::Key>,
        _env: &crate::runtime::env::Env,
        _kept: Option<&Self::Key>,
    ) -> Option<Box<dyn ItemSource<Self::Key> + 's>> {
        None
    }

    /// Whether the focus ring goes around the lead item while the collection has keyboard-visible focus: the item step
    /// gives the ring the lead's rect (`Cx::focus_shape`), or the collection's own rect while it has no lead or its
    /// lead is not shown. Off by default.
    fn rings_lead(&self) -> bool {
        false
    }

    /// Adjusts the item the closure built for a row, from the row's state. An auto row's measure reads the item this
    /// makes, under the row-hook contract on `ItemCx`.
    fn dress<'r>(&self, item: Self::Item<'r>, _row: &RowState) -> Self::Item<'r> {
        item
    }

    /// An inline rename problem for an item's proposed name.
    fn rename_problem(&self, _key: &Self::Key, _name: &str) -> Option<crate::runtime::env::Label> {
        None
    }

    /// The rename editor at `label`: the label rect the renaming item reports (`ItemOutput::label_rect`), else its row.
    /// `name` is the item's name before the rename; the editor is named after it.
    fn rename_editor(&mut self, _ui: &mut Ui, _draft: Bind<'_, String>, _label: Rect, _name: &str) -> Option<EditResponse<String>> {
        None
    }

    /// Whether the collection hosts a component in the header cell of `column`: the header then calls `header_cell`
    /// for it and paints no label.
    fn hosts_header(&self, _column: &ColumnKey) -> bool {
        false
    }

    /// The room before the header label of `column`, past its usual inset, at the reading start edge: a column whose
    /// rows lead with a column of their own (a table's label chips) indents its header past it.
    fn header_lead(&self, _column: &ColumnKey, _style: &Self::Style) -> f32 {
        0.0
    }

    /// A strip this wide before the first column, outside every column (a table's label chips): the header leaves it
    /// blank, the rows' cells start past it, and the columns share what is left, so a saved column width keeps meaning
    /// the column's own width. Zero (no strip) by default.
    fn column_lead(&self, _cx: &StyleCx<'_>) -> f32 {
        0.0
    }

    /// The indent of one level of a sub-row (`ItemSource::sub_row`), by which its toggles take presses: the control's
    /// icon side by default. A collection whose rows draw them by a style returns the indent an app gave that style.
    fn sub_row_indent(&self, cx: &StyleCx<'_>) -> f32 {
        cx.control().icon
    }

    /// The part of the style's `metrics.padding`, on each side, that the collection counts itself: in `item_layout`,
    /// `item_layout_in_room` and `ideal_width`, or because its layout does not depend on the room (a tab strip's lead, the
    /// headers of a cell grid). The items step takes only the rest of the padding off the room it hands them. None by
    /// default: a collection that takes its style's padding off its width itself returns that padding here, or the
    /// padding comes off twice.
    fn padding_in_layout(&self, _style: &Self::Style, _cx: &StyleCx<'_>) -> craft_behavior::Insets {
        craft_behavior::Insets::default()
    }

    /// Hosts a component in the header cell of `column`, in `rect`, measured and shown under `key` (the column's index
    /// among the declared columns, so a move or a hide keeps it). Called only for a column `hosts_header` answers
    /// `true` for.
    fn header_cell(&mut self, _ui: &mut PaintUi<'_>, _column: &ColumnKey, _key: HostedKey, _rect: Rect) {}

    /// The text the rename field of the item `key` opens with; `None` for the item's own text.
    fn rename_draft(&self, _key: &Self::Key) -> Option<String> {
        None
    }

    /// Whether the item `key` may be renamed; a rename request on another item does nothing.
    fn can_rename(&self, _key: &Self::Key) -> bool {
        true
    }

    /// What Tab and Shift+Tab in an open rename do at the item `key`: they commit, select the next item to stop at and go
    /// on there. In a collection whose selection is a pick beside the current item
    /// ([`picks_beside_current`](CollectionProps::picks_beside_current)), they move the current item and keep the picks.
    /// `None`, the default, keeps the selection and opens the field of the next renamable item.
    fn rename_tab(&self, _key: &Self::Key) -> Option<RenameTab> {
        None
    }

    /// Whether the section `key` may use the collection's rename lifecycle, while remaining outside selection.
    fn can_rename_section(&self, _key: &Self::Key) -> bool {
        false
    }

    /// Marks the section whose editor is being placed in this pass, so its own face can leave the editor visible.
    fn renaming_section(&mut self, _key: &Self::Key) {}

    /// The pointer of a component-owned drag that uses the collection's ordinary edge scrolling.
    fn drag_scroll_pointer(&self, _cx: &Cx<'_, Self>) -> Option<Pos2> {
        None
    }

    /// Whether the item `key` may be dragged (reordered, moved in a free layout, or dragged to another collection).
    fn can_drag(&self, _key: &Self::Key) -> bool {
        true
    }

    /// Whether a primary drag pressed on the part `part` of the collection moves the selection, as a drag from an item
    /// does, in a spatial layout. The default keeps every collection as it is.
    fn moves_from_part(&self, _part: PartRef) -> bool {
        false
    }

    /// Whether the collection's own dragged items may land before `insert` (a position of the display order, `over` is
    /// the item the pointer is on, none over an empty collection). For a stacking key, `over` is the root row when a
    /// top-level gap is redirected to its first slot, otherwise `None`. A refused spot shows no drop mark.
    fn accepts(&self, _drag: &ListDrag<Self::Key>, _over: Option<&Self::Key>, _insert: usize) -> bool {
        true
    }

    /// Whether the collection takes the move a drop of its own dragged items, or a stacking key, would report: the items,
    /// the position they land at, the group row that holds them and whether they copy. Asked after
    /// [`accepts`](Self::accepts), which knows neither the group nor the copy. A refused move shows no drop mark.
    fn accepts_move(&self, _mv: &ReorderMove<Self::Key>) -> bool {
        true
    }

    /// Whether the dragged items may lie at the top level of a tree whose reorder rule lands `into_groups`. Where they may
    /// not, a drop over a root row lands inside it only if it allows a center drop; otherwise there is no spot
    /// ([`reorder::tree_gap_below_top`]). A stacking key keeps them in the group that holds them: one place is past the item
    /// before or after them there, with everything in it, and all the way is that group's start or end. Items of several
    /// groups do not move, and a row's own parts ([`NavOutline::is_part`](craft_behavior::NavOutline::is_part)) go where
    /// [`reorder::key_move`] takes them. A `siblings_only` rule does not ask for its drops.
    fn top_level_takes(&self, _drag: &ListDrag<Self::Key>) -> bool {
        true
    }

    /// Whether the dragged items lie only at the top level of a tree whose reorder rule lands `into_groups`, never inside
    /// a root row. A drop anywhere over the rows then takes the nearest gap between two root rows, each with everything in
    /// it, and a stacking key moves them past whole root rows. Items that [`top_level_takes`](Self::top_level_takes)
    /// refuses there have no place at all. A `siblings_only` rule does not ask.
    fn top_level_only(&self, _drag: &ListDrag<Self::Key>) -> bool {
        false
    }

    /// Whether the items `a` and `b` share a parent, for [`DragScope::Siblings`]. `None`,
    /// the default, reads it from the depths of the shown items. A collection that shows items without the groups that
    /// hold them, as a filtered tree does, answers from its own tree.
    fn siblings(&self, _a: &Self::Key, _b: &Self::Key) -> Option<bool> {
        None
    }

    /// Whether the selected item `row` moves along when `grabbed`, another selected item, is dragged or moved by a stacking
    /// key. A refused item stays where it is, unless an item that moves holds it: it counts for the landing place and not
    /// for the drag's count. The grabbed item, or for a key the lead, always moves. By default the whole selection goes, or
    /// the part of it that [`DragScope`] names, which is asked about after that choice. The free move of a spatial layout
    /// (`CollectionEvent::Move`) does not ask.
    fn drags_with(&self, _grabbed: &Self::Key, _row: &Self::Key) -> bool {
        true
    }

    /// What the collection takes from drags that did not start in it, in order: the first kind that takes the drag's
    /// payload at the place under the pointer gets the drop, reported as `CollectionEvent::Dropped`. None by default.
    fn drops(&self) -> &[DropKind<'_, Self::Key>] {
        &[]
    }

    /// The press on the line between two adjacent rows the collection takes, reported as
    /// `CollectionEvent::EdgePressed`; none by default, and without one the rows take every press as they do.
    fn edge_press(&self) -> Option<&EdgePress<'_, Self::Key>> {
        None
    }

    /// Whether the collection takes the zoom share of the wheel (Ctrl or Cmd with the wheel): the items step reports
    /// it as `CollectionEvent::Zoom`. A collection that leaves the zoom to the app reports the event and the app sets
    /// its zoom and, through `Component::scroll`, the scroll position. A collection that applies the zoom itself takes
    /// the event and names the point to keep in place through [`Collection::zoom_anchor`], so the step keeps the row
    /// under it where it is.
    fn zooms(&self) -> bool {
        false
    }

    /// The point whose row stays in place across a zoom step this collection takes in the current pass, in screen
    /// points. `wheel` is the point of the `CollectionEvent::Zoom` the items step reported in this pass, `None` when
    /// it reported none; a collection that also takes zoom keys answers the pointer it read with them. Read by the
    /// items step in `content` of the same pass, against the layout the zoom changes from. `None` by default: the
    /// step keeps its usual anchor.
    fn zoom_anchor(&self, _wheel: Option<Pos2>) -> Option<Pos2> {
        None
    }

    /// The height of the empty state at `width`: a `Sizing::Content` collection with no rows is this tall. The
    /// default is the height of `CollectionProps::empty` laid out at `width`; an override replaces the empty text, so
    /// it replaces `empty` as well.
    fn empty_height(&self, width: f32, ui: &Ui, cx: &StyleCx<'_>) -> f32 {
        self.items().empty.as_ref().map_or(0.0, |text| items::empty_text::height(ui, cx, text, width))
    }

    /// The width the empty state asks for where the collection takes its width from its content. The default is
    /// `CollectionProps::empty` on one line.
    fn empty_width(&self, ui: &Ui, cx: &StyleCx<'_>) -> f32 {
        self.items().empty.as_ref().map_or(0.0, |text| items::empty_text::width(ui, cx, text))
    }

    /// Whether the `PartsCx::in_body` parts are document content, whose places are data (a graph's wires and notes, as
    /// a `FreeLayout`'s items are): they keep their places under a right-to-left interface, and their nodes say so,
    /// as the nodes of `Props::ltr_axis` content do. False by default: body parts mirror with the collection.
    fn body_is_document(&self) -> bool {
        false
    }

    /// The window that places the rows, for a list of very many rows of any height: a log or a conversation. The app keeps it,
    /// one for each list, tells it of changes and measures rows between frames ([`RowWindow`]). `None`, the default, measures
    /// and places the rows as [`item_layout`](Self::item_layout) says.
    ///
    /// With one, the items step builds the rows in and near the view only and looks at no others, however many there are. It
    /// takes the height of a row from the source ([`ItemSource::extent`], [`ItemSource::measure_extent`]) or from the
    /// window's work. A row in view that has none from there is measured in the frame by the item the step builds for it, so a
    /// new width and a row that is being written show at once. Two kinds of row still wait for the window's work: one that
    /// is [slow](ItemSource::is_slow) and not on screen yet, and one with a detail body. While one in view waits, the step
    /// shows the last frame for at most eight frames and 0.12 s, and then a [placeholder](Self::paint_placeholder) in place
    /// of the row, and the collection is busy to assistive technology.
    ///
    /// The layout must place rows by given heights ([`ItemLayout::of_extents`], as
    /// [`ExtentLayout`](craft_behavior::ExtentLayout) does) and the collection must scroll its own rows; otherwise the window
    /// is not used. What it holds replaces the scroll binding, [`CollectionProps::scroll_anchor`],
    /// [`CollectionProps::content_align`] and [`CollectionProps::lead_room`]. It has no use for
    /// [`filtered`](Self::filtered) (give it the rows to show), a [tail body](Self::has_tail_body) (make it a row),
    /// [`CollectionProps::bar_zooms`] or the measured widths of rows. Stripes go by position, not from the last section.
    fn window(&mut self) -> Option<&mut RowWindow<Self::Key>> {
        None
    }

    /// What the rows of a [`window`](Self::window) are laid out by where they are `width` wide in `ui`. The default is that
    /// width, the scale, and the fonts and faces of [`FontsMeasure`](crate::primitives::FontsMeasure); a collection whose
    /// rows have an inset gives the width of what it measures. `None` where the fonts have no identity, as in the rest of a
    /// pass that was given others: the rows then stay at the heights they had, and without any yet the list shows no row.
    fn extent_key(&self, ui: &Ui, width: f32) -> Option<ExtentKey> {
        use craft_behavior::TextMeasure as _;
        let measure = crate::primitives::FontsMeasure::of(ui);
        Some(ExtentKey::new(width, ui.ctx().pixels_per_point(), measure.identity()?).faces(measure.faces()))
    }

    /// Paints a placeholder in the room of a row whose height is not known yet. The default is a bubble at the reading start
    /// with a slow wave of light. It is a drawing only: it takes no press, and assistive technology reads that the collection
    /// is busy instead.
    fn paint_placeholder(&mut self, ui: &mut PaintUi<'_>, _cx: &Cx<'_, Self>, row: PlaceholderRow) {
        items::paint_bubble(ui, &row);
    }

    /// Paints in the rows' space under the rows, where the `PartsCx::in_body` parts that are not `over` lie: on a
    /// transformed collection, inside its body's layer, so the paint follows the rows through the transform.
    fn paint_body_under(&mut self, _ui: &mut PaintUi<'_>, _cx: &Cx<'_, Self>) {}

    /// Paints in the rows' space over the rows, where the `over` body parts lie, as `paint_body_under` paints under them.
    fn paint_body_over(&mut self, _ui: &mut PaintUi<'_>, _cx: &Cx<'_, Self>) {}

    /// Whether the collection has a body below its last row ([`Collection::show_tail_body`]). None by default.
    fn has_tail_body(&self) -> bool {
        false
    }

    /// Shows the body below the last row, or below the empty state, in the rows' space: it scrolls and clips with the
    /// rows, its stops follow theirs, and its keys are its own. Its height is part of the content, measured as shown;
    /// it does not count toward `max_rows`. Called while `has_tail_body` is true.
    fn show_tail_body(&mut self, _ui: &mut Ui) {}

    /// The empty state at the rect the item step placed. The default shows `CollectionProps::empty`.
    fn empty(&mut self, ui: &mut Ui, cx: &mut BodyCx<'_>) {
        if let Some(text) = self.items().empty.clone() {
            let key = cx.resolved.automation_key.map(std::sync::Arc::<str>::from);
            items::empty_text::show(ui, sub(cx.id, "empty_text"), text, cx.rect, key);
        }
    }
}

/// Shows a leaf.
pub trait Show: Component + Meta<Shape = shape::Leaf> + sealed::Show {
    /// Shows the component in the flow of `ui`.
    fn show(self, ui: &mut Ui) -> Self::Output {
        // The label scope is read between the environment walk and the run. Keep all three in the same tree.
        if crate::runtime::pass_state::in_component_tree() {
            return label::show_leaf_in_flow(self, ui);
        }
        let ctx = ui.ctx().clone();
        crate::runtime::pass_state::with_component_tree(&ctx, || label::show_leaf_in_flow(self, ui))
    }

    /// Shows the component at `rect`, with no allocation.
    fn show_at(self, ui: &mut Ui, rect: Rect) -> Self::Output {
        run::show_leaf_at(&mut Some(self), ui, ShowAt::Rect(rect), None)
    }

    /// Shows the component with rich tooltip content from the same call.
    fn show_with_tip(self, ui: &mut Ui, tip: impl FnOnce(&mut Ui)) -> Self::Output {
        run::show_leaf_at(&mut Some(self), ui, ShowAt::Flow, Some(Box::new(tip)))
    }

    /// Shows the component at `rect` with rich tooltip content.
    fn show_at_with_tip(self, ui: &mut Ui, rect: Rect, tip: impl FnOnce(&mut Ui)) -> Self::Output {
        run::show_leaf_at(&mut Some(self), ui, ShowAt::Rect(rect), Some(Box::new(tip)))
    }

    /// Measures without allocating: steps 1 to 5 under the id `show` would use next. It registers no id, opens no
    /// memory stage and reads memory through a peek that moves no slot. In a scope an app may change components in
    /// (`Change`), measure `with_changes(ui)`: the component as it is shown.
    fn measure_in(&mut self, ui: &Ui, proposal: Proposal) -> Vec2 {
        run::measure_under(self, ui, None, proposal, None)
    }
}

/// Shows a container with its body.
pub trait ShowContainer: Container + sealed::ShowContainer {
    /// Shows the container in the flow of `ui`.
    fn show<R>(self, ui: &mut Ui, mut body: impl FnMut(&mut Ui, &mut BodyCx<'_>) -> R) -> Inner<Self::Output, R> {
        run::show_container_at(&mut run::container_slot(self), ui, ShowAt::Flow, &mut body, None)
    }

    /// Shows the container at `rect`, with no allocation: a frame over a split or a layer the parent places.
    fn show_at<R>(self, ui: &mut Ui, rect: Rect, mut body: impl FnMut(&mut Ui, &mut BodyCx<'_>) -> R) -> Inner<Self::Output, R> {
        run::show_container_at(&mut run::container_slot(self), ui, ShowAt::Rect(rect), &mut body, None)
    }

    /// Shows the container at `rect` and takes that rect's room in the flow of `ui`: what is shown after it lies
    /// past it, as after [`show`](Self::show).
    fn show_at_taking_room<R>(self, ui: &mut Ui, rect: Rect, mut body: impl FnMut(&mut Ui, &mut BodyCx<'_>) -> R) -> Inner<Self::Output, R> {
        run::show_container_taking(&mut run::container_slot(self), ui, rect, &mut body)
    }

    /// Measures the container with `body` without allocating: steps 1 to 5 under the id `show` would use next, with
    /// the body, header, footer and end regions run once in an invisible sizing pass, laid out as `show` lays them
    /// out. The size comes from this pass's content alone; along an axis the body scrolls on it is at most the room.
    /// In a scope an app may change components in (`Change`), measure `with_changes(ui)`: the container as it is shown.
    fn measure_in<R>(&mut self, ui: &Ui, proposal: Proposal, mut body: impl FnMut(&mut Ui, &mut BodyCx<'_>) -> R) -> Vec2 {
        run::measure_container(self, ui, proposal, &mut body, None, None)
    }

    /// Measures with the supplied environment when the caller has no parent `Ui`. The proposal supplies the room;
    /// the body, header, footer and end regions use the same read-only sizing pipeline as [`Self::measure_in`]. The
    /// container takes the changes of `env` from `with_changes_of(env)`.
    fn measure_with_env<R>(
        &mut self,
        ctx: &egui::Context,
        env: &crate::runtime::env::Env,
        proposal: Proposal,
        mut body: impl FnMut(&mut Ui, &mut BodyCx<'_>) -> R,
    ) -> Vec2 {
        let room = match proposal {
            Proposal::Size(size) => size,
            Proposal::Width(width) => Vec2::new(width, f32::INFINITY),
            _ => Vec2::INFINITY,
        };
        let mut ui = Ui::new(
            ctx.clone(),
            crate::runtime::egui::memory::unique("craft_ui::container_measure"),
            egui::UiBuilder::new().max_rect(Rect::from_min_size(Pos2::ZERO, room)).invisible(),
        );
        crate::runtime::env::Env::run_in(&mut ui, env.clone(), |ui| run::measure_container(self, ui, proposal, &mut body, None, None))
    }

    /// The container id the next [`show`](Self::show) of the container in `ui` takes (its body's `BodyCx::id` is
    /// derived from it). Nothing is registered, so `show` takes the same id after it.
    fn next_id(&self, ui: &Ui) -> Id {
        run::next_id(self, ui)
    }

    /// Shows the container with rich tooltip content.
    fn show_with_tip<R>(self, ui: &mut Ui, mut body: impl FnMut(&mut Ui, &mut BodyCx<'_>) -> R, tip: impl FnOnce(&mut Ui)) -> Inner<Self::Output, R> {
        run::show_container_at(&mut run::container_slot(self), ui, ShowAt::Flow, &mut body, Some(Box::new(tip)))
    }

    /// Shows the container at `rect` with rich tooltip content.
    fn show_at_with_tip<R>(
        self,
        ui: &mut Ui,
        rect: Rect,
        mut body: impl FnMut(&mut Ui, &mut BodyCx<'_>) -> R,
        tip: impl FnOnce(&mut Ui),
    ) -> Inner<Self::Output, R> {
        run::show_container_at(&mut run::container_slot(self), ui, ShowAt::Rect(rect), &mut body, Some(Box::new(tip)))
    }
}

/// Shows a collection's items.
pub trait ShowCollection: Collection + sealed::ShowCollection {
    /// Shows the visible items of `source`, one `item` call each.
    fn show_items<'r>(self, ui: &mut Ui, source: &dyn ItemSource<Self::Key>, item: &mut ItemFn<'r, Self>) -> Self::Output {
        run::show_items(&mut Some(self), ui, source, item)
    }
}

impl<C: Component + Meta<Shape = shape::Leaf>> sealed::Show for C {}
impl<C: Container> sealed::ShowContainer for C {}
impl<C: Collection> sealed::ShowCollection for C {}
impl<C: Component + Meta<Shape = shape::Leaf>> Show for C {}
impl<C: Container> ShowContainer for C {}
impl<C: Collection> ShowCollection for C {}

/// The item closure of `ShowCollection::show_items`: one call per visible key.
pub type ItemFn<'r, C> = dyn FnMut(&<C as Collection>::Key, &mut ItemCx<'_, 'r, <C as Collection>::Key>) -> <C as Collection>::Item<'r> + 'r;

/// A tooltip closure the pipeline runs at step 16.
pub(crate) type TipFn<'a> = Box<dyn FnOnce(&mut Ui) + 'a>;
