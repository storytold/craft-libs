//! `PartsCx` and `PartBuilder`: step 7's part declarations.

use super::measure::MeasureCx;
use super::scroll::{ScrollDecl, THUMB, THUMB_END, THUMB_START, thumb_covers_centre};
use crate::contract::{Component, Tooltip, ValueOf};
use crate::primitives::sensing::PartDecl;
use crate::primitives::{LayoutRun, TextLayout};
use crate::runtime::focus::{ActivateKeys, FocusShape};
use crate::runtime::memory::{MemoryStage, Slot};
use craft_behavior::{
    Axis, Cursor, CursorIcon, Flow, Gesture, HitLevel, HitPriority, HitShape, KeyRole, PartKey, PartRef, Roving, ScrollSpan, Sense,
};
use craft_keymap::Mods;
use craft_theme::Flags;
use egui::{Id, Rect, Vec2};
use std::fmt::Debug;
use std::ops::Deref;

/// A part that opens and closes a popup of its component, from `PartBuilder::toggles`.
#[derive(Clone, Copy, Debug)]
#[doc(hidden)]
pub struct Toggle {
    pub part: PartRef,
    pub decl: crate::contract::overlay::ToggleDecl,
    /// The popup's open state after step 9's toggles, which the part's sub-node reports as `expanded`.
    pub open: bool,
}

/// A part as `PartsCx::part` declares it; the builder sets its flags.
pub struct PartBuilder<'a> {
    pub(in crate::contract) decl: &'a mut PartDecl,
    pub(in crate::contract) declared: &'a mut PartExtras,
    /// The context and component id the exclusive list is written under; none in a sizing pass, which declares
    /// the same parts again in the real one.
    pub(in crate::contract) window: Option<(&'a egui::Context, Id)>,
}

/// The parts a component declared, each with what it declares beyond the sensing core's `PartDecl`. The two lists
/// stand side by side, so the sensing step borrows the `PartDecl`s as they are.
#[derive(Default)]
pub(crate) struct Decls {
    parts: Vec<PartDecl>,
    extras: Vec<PartExtras>,
}

impl Decls {
    fn push(&mut self, decl: PartDecl) -> (&mut PartDecl, &mut PartExtras) {
        let at = self.parts.len();
        self.parts.push(decl);
        self.extras.push(PartExtras::default());
        (&mut self.parts[at], &mut self.extras[at])
    }

    /// The sensing core's declarations, in declaration order.
    pub(crate) fn parts(&self) -> &[PartDecl] {
        &self.parts
    }

    pub(crate) fn iter(&self) -> std::iter::Zip<std::slice::Iter<'_, PartDecl>, std::slice::Iter<'_, PartExtras>> {
        self.parts.iter().zip(&self.extras)
    }

    /// A press on any part leaves key focus where it is, as a press on the component itself does (`own_sense`).
    pub(crate) fn keep_focus(&mut self) {
        for part in &mut self.parts {
            part.sense = part.sense.difference(Sense::TAKE_FOCUS).union(Sense::KEEP_FOCUS);
        }
    }
}

impl<'a> IntoIterator for &'a Decls {
    type Item = (&'a PartDecl, &'a PartExtras);
    type IntoIter = std::iter::Zip<std::slice::Iter<'a, PartDecl>, std::slice::Iter<'a, PartExtras>>;

    fn into_iter(self) -> Self::IntoIter {
        self.iter()
    }
}

/// The parts of one kind a component declared (its value parts, its reset parts): seldom more than two.
pub(crate) type PartKeys = smallvec::SmallVec<[(PartKey, Option<u64>); 2]>;

/// What a part declares beyond the sensing core's `PartDecl`.
#[derive(Clone, Debug, Default)]
pub(crate) struct PartExtras {
    pub focusable: bool,
    pub key_role: Option<KeyRole>,
    /// The focus stop takes keys as a button does, not as its component does (`PartBuilder::button_keys`).
    pub button_keys: bool,
    pub focus_shape: Option<FocusShape>,
    pub drag_cursor: Option<CursorIcon>,
    pub tooltip: Option<Tooltip>,
    pub pointer_only: Option<&'static str>,
    /// The part senses a click but declares no AccessKit `Click`: a click would do nothing.
    pub no_access_click: bool,
    pub keyboard_via: Option<PartKey>,
    pub value: bool,
    pub own_reset: bool,
    pub state_layer: bool,
    pub selected: bool,
    pub default_stop: bool,
    pub nudges: bool,
    pub deletes: bool,
    /// The keys that activate the part's stop, in place of its component's `KeyUse::activate`.
    pub activate: Option<ActivateKeys>,
    pub toggles: Option<crate::contract::overlay::ToggleDecl>,
    /// A header part at the end edge: its stop registers after the header's children.
    pub after_header: bool,
    /// The part reports an access node of this role and name though no face is painted for it.
    pub node: Option<(crate::runtime::access::Role, String)>,
    /// The whole key that node carries (`SubNode::full_key`).
    pub node_key: Option<std::sync::Arc<str>>,
}

impl PartBuilder<'_> {
    /// Takes only primary presses with exactly `mods` at button down; hover follows the held modifiers.
    /// The rule is recorded with the shape, so a same-batch modifier release keeps its press route.
    /// Other buttons and nonmatching primary presses reach the ordinary shapes underneath.
    pub fn primary_modifiers(self, mods: Mods) -> Self {
        self.decl.primary_modifiers = Some(mods);
        self
    }

    /// Send a passed drag to the enclosing arena root or one of its draggable parts, retaining clicks on this part.
    /// Declare `CLICK | PASSES_DRAG` as the part's sense.
    pub fn drag_to_root(self) -> Self {
        self.decl.drag_to_root = true;
        self
    }

    /// What the part senses; hover only by default.
    pub fn sense(self, sense: Sense) -> Self {
        self.decl.sense = sense;
        self
    }

    /// The part's level and sub-level in the resolve order.
    pub fn priority(self, priority: HitPriority) -> Self {
        self.decl.priority = priority;
        self
    }

    /// The part's stacking order: stacked parts of one priority rank by it before the nearest centre, the higher winning.
    pub fn stacking(self, order: u32) -> Self {
        self.decl.stacking = order;
        self
    }

    /// The cursor while the pointer is over the part.
    pub fn cursor(self, cursor: impl Into<Cursor>) -> Self {
        self.decl.cursor = Some(cursor.into());
        self
    }

    /// The cursor while the part is dragged.
    pub fn drag_cursor(self, cursor: CursorIcon) -> Self {
        self.declared.drag_cursor = Some(cursor);
        self
    }

    /// The part is a focus stop.
    pub fn focusable(self) -> Self {
        self.declared.focusable = true;
        self
    }

    /// The part's focus stop takes keys as a button does: Enter and Space activate it, whatever keys its component
    /// takes. A chevron that is a stop of its own beside a text field opens its popup with them, where the field's
    /// own stop commits its text on Enter.
    pub fn button_keys(self) -> Self {
        self.declared.button_keys = true;
        self
    }

    /// Overrides the component's key role for this focus stop. The part's [`deletes`](Self::deletes) and
    /// [`nudges`](Self::nudges) declarations still apply.
    pub fn key_role(self, role: KeyRole) -> Self {
        self.declared.key_role = Some(role);
        self
    }

    /// The part is inactive (a switched-off clip): it paints with the Disabled state, and a `Draw` from
    /// `PaintUi::draw_part` fills data colours with the theme's disabled fill. The part keeps sensing and its access
    /// node stays enabled; whether it still acts is the component's rule.
    pub fn inactive(self, inactive: bool) -> Self {
        self.decl.inactive = inactive;
        self
    }

    /// The component holds a press on the part that the part does not sense itself (a collection's press on a row's
    /// toggle cell): the part paints pressed.
    pub fn held(self, held: bool) -> Self {
        self.decl.held = held;
        self
    }

    /// The part is the arrival of the component's part roving group: Tab and Shift+Tab into the group land here, not
    /// on the first member. The last part declared `selected` wins.
    pub fn selected(self) -> Self {
        self.declared.selected = true;
        self
    }

    /// The focused part takes the arrow keys, with any modifier, as nudges of its content (`Intents::take_nudge`),
    /// wherever it sits: in a collection item too.
    pub fn nudges(self) -> Self {
        self.declared.nudges = true;
        self
    }

    /// The focused part takes Delete and Backspace as deletion intents. Under `DeleteRouting::Declared` only a part
    /// that declares it does; by default every focused part of a component that acts on Delete (`KeyUse::deletes`) does.
    pub fn deletes(self) -> Self {
        self.declared.deletes = true;
        self
    }

    /// The keys that activate the part while it is the focused part, in place of its component's
    /// (`KeyUse::activate`): a component whose parts differ in what Enter does (a thumb row where only some thumbs
    /// open an editor) declares Enter on those parts only, so Enter on the others still reaches the host's default
    /// button.
    pub fn activates(self, keys: ActivateKeys) -> Self {
        self.declared.activate = Some(keys);
        self
    }

    /// The part's stop is its scope's default (`Initial::Default`); the scope focuses the first default stop in tab order.
    pub fn default_stop(self) -> Self {
        self.declared.default_stop = true;
        self
    }

    /// The part is what `hit` says for the OS window: its move area, one of its edge zones or a caption button. It
    /// joins the exclusive list of the window's viewport, which `WindowHost::caption_regions` reads for the Windows
    /// hit-test sink. The rect is the part's shape bounds, which lie in viewport points for a window's own content;
    /// presses inside the app on the part follow the press-target rule.
    pub fn exclusive(self, hit: crate::runtime::windows::WindowHit) -> Self {
        if let Some((ctx, owner)) = self.window {
            let part = PartRef { key: self.decl.key, index: self.decl.index };
            crate::runtime::windows::note_exclusive(ctx, owner, part, hit, self.decl.shape.bounds());
        }
        self
    }

    /// The shape the focus ring takes around the part.
    pub fn focus_shape(self, shape: FocusShape) -> Self {
        self.declared.focus_shape = Some(shape);
        self
    }

    /// Value flags of the part, merged into its state at step 12 and its sub-node at step 16.
    pub fn flags(self, flags: Flags) -> Self {
        self.decl.flags |= flags;
        self
    }

    /// The part sits above the body or items in the stacking order and is painted by `paint_over`.
    pub fn over(self) -> Self {
        self.decl.over = true;
        self
    }

    /// The part's hit area is its shape as declared, never grown to the pointer's target size (`size.hit.target`): a
    /// frame's resize grip, whose band is sized as its reach and whose neighbours (a title row, the content) own every
    /// point beside it.
    pub fn exact_hit(self) -> Self {
        self.decl.exact = true;
        self
    }

    /// The part's look is the plain state layer: the paint step fills its rect with `StyleCx::state_layer` in the
    /// part's state, under the component's paint, with control corners.
    pub fn state_layer(self) -> Self {
        self.declared.state_layer = true;
        self
    }

    /// The part's tooltip.
    pub fn tooltip(self, tooltip: impl Into<Tooltip>) -> Self {
        self.declared.tooltip = Some(tooltip.into());
        self
    }

    /// The part shows the component's value: a double click on it resets the value, as one on the root does. A
    /// stepper button or a scroll thumb is no value part.
    pub fn value_part(self) -> Self {
        self.declared.value = true;
        self
    }

    /// A reset aimed at the part (Reset while it is the focused part, a double click on it) does not reset the
    /// binding: `Cx::reset_part` names the part and `update` proposes the value with that part at its own default.
    /// Implies `value_part`.
    pub fn own_reset(self) -> Self {
        self.declared.value = true;
        self.declared.own_reset = true;
        self
    }

    /// Whether the part's node declares AccessKit `Click` when it senses a click; a part whose click does nothing in
    /// this pass turns it off.
    #[doc(hidden)]
    pub fn access_click(self, on: bool) -> Self {
        self.declared.no_access_click = !on;
        self
    }

    /// The part reports an access node of `role`, named `name`, for a part the component paints no face for.
    pub fn node(self, role: crate::runtime::access::Role, name: impl Into<String>) -> Self {
        self.declared.node = Some((role, name.into()));
        self
    }

    /// The node [`node`](Self::node) declares carries `key` as a whole: the key a host gives the body step's parts.
    pub(in crate::contract) fn full_key(self, key: std::sync::Arc<str>) -> Self {
        self.declared.node_key = Some(key);
        self
    }

    /// A part with no focus stop names its keyboard path: the intent or command that does the same.
    pub fn pointer_only(self, reason: &'static str) -> Self {
        self.declared.pointer_only = Some(reason);
        self
    }

    /// The part's area keeps a focused text draft unapplied on a press. A press holds when any part under its point on
    /// the press's layer declares it, sensing or not, whatever part wins the press.
    pub fn holds_drafts(self) -> Self {
        // A sizing pass has no window and records nothing, as for `exclusive`.
        if let Some((ctx, owner)) = self.window {
            crate::runtime::focus::note_holds_drafts(ctx, owner, PartRef { key: self.decl.key, index: self.decl.index });
        }
        self
    }

    /// The part opens and closes the component's popup `popup` (the name given to `cx.popup`): a press of the primary
    /// button on it toggles the popup, so press, drag and release over a row picks it, and a click leaves it open
    /// (`on_click` acts on the release instead), AccessKit Expand and Collapse on its sub-node open and close it,
    /// Alt+Down from the part (or from the component when no toggling part is focused) opens the first toggled popup
    /// that is closed and Alt+Up closes the open ones, and the sub-node reports `expanded`. The component declares the
    /// sub-node with `Access::node`; a component's one toggling part with no sub-node (a corner mark) leaves `expanded`,
    /// Expand and Collapse to the component's own node.
    pub fn toggles(self, popup: &'static str) -> Self {
        self.toggles_at(popup, 0)
    }

    /// A part with no focus stop of its own does the same as the focusable part `part` of this component, which
    /// carries the keyboard path.
    pub fn keyboard_via(self, part: PartKey) -> Self {
        self.declared.keyboard_via = Some(part);
        self
    }
}

/// Step 7's context: the step-5 read view plus the rect geometry and the part builders.
#[non_exhaustive]
pub struct PartsCx<'a, C: Component> {
    /// Visible clip in layer coordinates before the collection's document transform.
    pub clip: Rect,
    /// The rect minus padding, mirrored for right-to-left.
    pub content_rect: Rect,
    /// Start and end geometry of the rect.
    pub flow: Flow,
    pub(crate) decls: &'a mut Decls,
    pub(crate) rovings: &'a mut Vec<Roving>,
    pub(crate) scrolls: &'a mut Vec<ScrollDecl>,
    pub(crate) wheel_room: &'a mut Option<craft_behavior::WheelRoom>,
    pub(crate) text: &'a mut crate::contract::text::TextStep,
    pub(crate) last_state: (bool, bool),
    pub(crate) measure: MeasureCx<'a, C>,
    /// What the shape laid out before `parts`: a collection's rows as the item step places them this pass, a
    /// container's part slots.
    pub(crate) items: Option<std::rc::Rc<dyn std::any::Any>>,
    /// The component's memory and id for `press_slot`, `gesture_running` and `recall`. None for a collection's member.
    pub(crate) stage: Option<(&'a MemoryStage, Id)>,
}

impl<C: crate::contract::Container> PartsCx<'_, C> {
    /// The slot at `edge` of the header's line that `Container::header_parts` keeps for the container's own parts;
    /// `None` when it keeps none there.
    pub fn header_slot(&self, edge: crate::contract::HeaderEdge) -> Option<Rect> {
        let slots = self.items.as_ref()?.downcast_ref::<crate::contract::body::PartSlots>()?;
        match edge {
            crate::contract::HeaderEdge::Start => slots.start,
            crate::contract::HeaderEdge::End => slots.end,
        }
    }

    /// The band under the body that `Container::footer_parts` keeps for the container's own parts, across the body's
    /// width; `None` when it keeps none. A part declared in it with `part` takes no room from the body.
    pub fn footer_band(&self) -> Option<Rect> {
        self.items.as_ref()?.downcast_ref::<crate::contract::body::PartSlots>()?.footer
    }

    /// Declares a part in the header slot at `edge`. Its stop sits where the part sits: at the start edge before the
    /// header's children, at the end edge after them.
    pub fn header_part(&mut self, edge: crate::contract::HeaderEdge, part: impl Into<PartRef>, shape: impl Into<HitShape>) -> PartBuilder<'_> {
        let builder = self.part(part, shape);
        builder.declared.after_header = edge == crate::contract::HeaderEdge::End;
        builder
    }
}

impl<C: crate::contract::Collection> PartsCx<'_, C> {
    /// Declares a part in the rows' space, the one the item step lays rows out in: on a transformed collection it
    /// follows the rows through the transform (`ContainerProps::transform`), as `Collection::paint_body_under` and
    /// `paint_body_over` paint. It stacks under the rows, or above them when `over`. Its press, hover and result rect
    /// read in that space; its access node reports where it shows.
    pub fn in_body(&mut self, part: impl Into<PartRef>, shape: impl Into<HitShape>) -> PartBuilder<'_> {
        let builder = self.part(part, shape);
        builder.decl.body = true;
        builder
    }

    /// The rect of the item `key` this pass, in the coordinates the item step lays rows out in (a transformed
    /// collection's, before the transform). `None` for an item the step does not build: neither in view nor kept.
    pub fn rect_of(&self, key: &C::Key) -> Option<Rect> {
        let rows = self.items.as_ref()?.downcast_ref::<crate::contract::items::Rows<C::Key>>()?;
        rows.rects.iter().find(|(held, _)| held == key).map(|(_, rect)| *rect)
    }

    /// How far the rows are scrolled this pass.
    pub fn offset(&self) -> craft_behavior::ScrollPos {
        self.items
            .as_ref()
            .and_then(|rows| rows.downcast_ref::<crate::contract::items::Rows<C::Key>>())
            .map_or_else(Default::default, |rows| rows.offset)
    }

    /// Where the rows show this pass, less the scroll bar while it shows. Content the collection shows over its rows
    /// stays inside it, so it neither covers the bar nor takes its presses. `None` in a pass the item step has not
    /// laid out yet, which shows no scroll bar either.
    pub fn rows_view(&self) -> Option<Rect> {
        self.items.as_ref().and_then(|rows| rows.downcast_ref::<crate::contract::items::Rows<C::Key>>()).map(|rows| rows.view)
    }
}

impl<'a, C: Component> Deref for PartsCx<'a, C> {
    type Target = MeasureCx<'a, C>;

    fn deref(&self) -> &MeasureCx<'a, C> {
        &self.measure
    }
}

impl<C: Component> PartsCx<'_, C> {
    /// Last pass's pointer-over state of this component, so `parts` can register hover-revealed parts.
    pub fn hovered(&self) -> bool {
        self.last_state.0
    }

    /// Last pass's focus-visible state of this component.
    pub fn focus_visible(&self) -> bool {
        self.last_state.1
    }

    /// Whether the component holds key focus now (not last pass's state), so `parts` can declare a part that exists
    /// only while focused. False for a collection's member.
    pub fn is_focused(&self) -> bool {
        self.stage.is_some_and(|(_, id)| crate::runtime::focus::is_focused(self.measure.ui.ctx(), id))
    }

    /// The part that holds key focus now, when the component holds it on a part, so a component that declares only
    /// the parts in view keeps the focused one (and the parts its keys move to) declared out of view too. `None`
    /// for a collection's member.
    pub fn active_part(&self) -> Option<PartRef> {
        self.stage.and_then(|(_, id)| crate::runtime::focus::active_part(self.measure.ui.ctx(), id))
    }

    /// The component's value gesture runs: begun in an earlier pass and not yet committed or cancelled. A part that
    /// only a gesture keeps declared reads it.
    pub fn gesture_running(&self) -> bool {
        // Most components declare parts without consulting a gesture. Only read the typed slot on demand.
        self.stage.is_some_and(|(stage, id)| stage.recall::<Gesture<ValueOf<C>>>(super::gesture_key(id)).is_running())
    }

    /// A copy of the component's press slot as `update` left it (`Remember::press_slot`), so the parts can follow
    /// the open press as its handling does. `None` with nothing held, and for a collection's member.
    pub fn press_slot<T: Slot>(&self) -> Option<T> {
        self.stage.and_then(|(stage, id)| stage.recall_press::<T>(id))
    }

    /// A copy of the component's shown slot as `update` left it (`Remember::recall`), so a part can follow what the
    /// memory holds: the item a stepped strip's tile shows names the tile's tooltip. The default for a collection's
    /// member.
    pub fn recall<T: Slot>(&self) -> T {
        self.stage.map_or_else(T::default, |(stage, id)| stage.recall::<T>(id))
    }

    /// The rows of `layout` as [`Draw::galley`](crate::primitives::Draw::galley) paints them on this layer, for parts that
    /// lie on its words: `TextLayout::row_lines`, but where the zoom of the layer puts the letters. The rows of a turned
    /// run are given as they lie before the turn.
    pub fn painted_lines(&self, layout: &TextLayout) -> Vec<(String, Rect, Vec<LayoutRun>)> {
        layout.painted_lines(self.measure.ui.ctx(), self.measure.ui.layer_id())
    }

    /// Declares a part; a repeated part is named with its index: `cx.part(POINT.at(id), shape)`.
    pub fn part(&mut self, part: impl Into<PartRef>, shape: impl Into<HitShape>) -> PartBuilder<'_> {
        let part = part.into();
        let mut decl = PartDecl::new(part.key, shape, Sense::HOVER);
        decl.index = part.index;
        decl.priority = HitPriority::new(HitLevel::Body, 0);
        if part.key == PartKey::CELL
            && let Some(column) = part.index
        {
            decl.flags |= crate::contract::items::rows::cell_flags(self.measure.ui.ctx(), self.measure.id, column);
        }
        let (decl, declared) = self.decls.push(decl);
        let window = (!self.measure.ui.is_sizing_pass()).then(|| (self.measure.ui.ctx(), self.measure.id));
        PartBuilder { decl, declared, window }
    }

    /// Declares `rect`, the slot where the component shows its inside label (`EnvView::inside_label`), as the label's
    /// part (`InsideLabel::PART`): it shows the label's tooltip and, for a scrubbing label, takes the press a
    /// `Scrub::by_label` scrubs with, in edit too. Declares nothing without an inside label.
    pub fn label_part(&mut self, rect: Rect) {
        let Some(inside) = self.measure.env.inside_label() else { return };
        let sense = if inside.scrubs() { Sense::CLICK | Sense::DRAG | Sense::HOLD_DRAGS } else { Sense::HOVER };
        let tooltip = inside.tooltip().cloned();
        let builder = self
            .part(crate::contract::InsideLabel::PART, rect)
            .sense(sense)
            .priority(HitPriority::new(HitLevel::Handle, 0))
            .pointer_only("the control's own keys change its value as the label's drag does");
        if let Some(tooltip) = tooltip {
            builder.tooltip(tooltip);
        }
    }

    /// Declares a roving group over part and child keys.
    pub fn roving(&mut self, roving: Roving) {
        self.rovings.push(roving);
    }

    /// Declares one axis's scroll bar: the track as part `key` and the thumb as part `key.at(THUMB)`, inside
    /// `rect`. The pipeline runs thumb drag, end drag when the span resizes its ends, and page press on the
    /// track; `Pointer::scroll_moved(key)` reads the range the part moved to. With `span.resize_ends` the thumb's
    /// ends are the parts `key.at(THUMB_START)` and `key.at(THUMB_END)`. A component reads the press on the track,
    /// the thumb or an end through `Pointer::part_if_declared` with these refs, as for any part it declares. All
    /// parts take a secondary press (`Sense::CONTEXT_CLICK`), which pages nothing: a right-click on a bar is its
    /// component's, not the content's beneath it.
    pub fn scroll(&mut self, key: PartKey, rect: Rect, axis: Axis, span: ScrollSpan) {
        self.scroll_with(key, rect, axis, span, crate::style::min_thumb(self.measure.tokens));
    }

    /// [`scroll`](Self::scroll) for a bar whose look keeps its thumb at least `min_thumb` long
    /// (`ScrollBarLook::min_thumb`), so the thumb a press takes is the painted one.
    pub fn scroll_with(&mut self, key: PartKey, rect: Rect, axis: Axis, span: ScrollSpan, min_thumb: f32) {
        let rtl = self.flow.is_rtl();
        let thumb = crate::primitives::ScrollBar::thumb(min_thumb, rect, axis, rtl, &span);
        self.part(key, rect)
            .sense(Sense::CLICK | Sense::CONTEXT_CLICK)
            .access_click(!thumb_covers_centre(rect, thumb, axis))
            .priority(HitPriority::new(HitLevel::Body, 0))
            .pointer_only("Page Up and Page Down scroll the region");
        self.part(key.at(THUMB), thumb)
            .sense(Sense::DRAG | Sense::CONTEXT_CLICK)
            .priority(HitPriority::new(HitLevel::Body, 1))
            .pointer_only("Page Up and Page Down scroll the region");
        let ends = span.resize_ends.as_ref().map(|_| {
            let length = if axis == Axis::X { thumb.width() } else { thumb.height() };
            let zone = self.measure.tokens.size.hit.target.min(length / 3.0);
            let (first, last, cursor) = if axis == Axis::X {
                (
                    Rect::from_min_max(thumb.min, egui::pos2(thumb.min.x + zone, thumb.max.y)),
                    Rect::from_min_max(egui::pos2(thumb.max.x - zone, thumb.min.y), thumb.max),
                    CursorIcon::ResizeHorizontal,
                )
            } else {
                (
                    Rect::from_min_max(thumb.min, egui::pos2(thumb.max.x, thumb.min.y + zone)),
                    Rect::from_min_max(egui::pos2(thumb.min.x, thumb.max.y - zone), thumb.max),
                    CursorIcon::ResizeVertical,
                )
            };
            let ends = if axis == Axis::X && rtl { [last, first] } else { [first, last] };
            // Like the thumb, the ends are pointer-only: paging keys scroll rather than resize.
            for (index, rect) in [(THUMB_START, ends[0]), (THUMB_END, ends[1])] {
                self.part(key.at(index), rect)
                    .sense(Sense::DRAG | Sense::CONTEXT_CLICK)
                    .priority(HitPriority::new(HitLevel::Body, 2))
                    .exact_hit()
                    .cursor(cursor)
                    .drag_cursor(cursor)
                    .pointer_only("Page Up and Page Down scroll the region");
            }
            ends
        });
        self.scrolls.push(ScrollDecl { key, axis, rtl, track: rect, thumb, ends, span, min_thumb });
    }

    /// Notes a region the component scrolls itself: `view` shows it and cuts what lies outside, `content` is the whole
    /// of what scrolls through it, laid out where the scroll puts it. A text the view cuts lies in the region, not
    /// past the component's edge, as with a scroll area the framework shows. A bar declared with
    /// [`PartsCx::scroll`] moves the region; this names what it moves. A wheel the component senses is
    /// the region's: with Shift it goes sideways, and at the end of the content it goes on to the region around it.
    pub fn scroll_view(&mut self, view: Rect, content: Rect) {
        *self.wheel_room = Some(wheel_room(view, content));
        let ui = self.measure.ui;
        if !ui.is_sizing_pass() {
            crate::runtime::egui::widgets::note_scroll_region(ui.ctx(), view.intersect(ui.clip_rect()), content);
        }
    }
}

/// How far `content` still scrolls through `view` each way.
fn wheel_room(view: Rect, content: Rect) -> craft_behavior::WheelRoom {
    let (left, right) = room_along(view.x_range(), content.x_range());
    let (up, down) = room_along(view.y_range(), content.y_range());
    craft_behavior::WheelRoom::new(Vec2::new(left, up), Vec2::new(right, down))
}

/// How far `content` runs past the start and the end of `view` on one axis.
fn room_along(view: egui::Rangef, content: egui::Rangef) -> (f32, f32) {
    // The coordinates of a very long content are rounded, and what that leaves at an end is no room.
    let rounding = 4.0 * f32::EPSILON * content.min.abs().max(content.max.abs());
    let room = |past: f32| if past > rounding { past } else { 0.0 };
    (room(view.min - content.min), room(content.max - view.max))
}
