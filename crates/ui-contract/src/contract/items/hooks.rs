//! The item step's `ShapeHooks`: the pipeline's calls into a collection's rows.

use super::drag::{Drags, PaintedNames};
use super::geometry::{OVERFLOW_TOLERANCE, bar_track};
use super::members::Member;
use super::{Held, ITEM_NODE, ItemsHooks, LastLayout, Lead, LeftEnd, Placement, Renaming, Rows, SCROLL, SCROLL_X, Scrolled, Source, section_part};
use super::{request, retained, rows};
use crate::contract::ValueOf;
use crate::contract::collection::{
    BarZoom, CollectionEvent, CollectionProps, ColumnLayout, DropAt, Gestures, HoverLead, ItemsOut, PendingDrop, Rename, RenameTab, RowState,
    ShownRow,
};
use crate::contract::cx::{BodyCx, CxCore, Pointer as _, THUMB_END, THUMB_START};
use crate::contract::run::{Measuring, ShapeHooks, ShowAt};
use crate::contract::steps::ShapeKind;
use crate::contract::steps::scroll_owner::AskedRect;
use crate::contract::{Bind, Collection, Cx, Internal, ItemCx, ItemOutput as _, Meta as _, PartsCx, Props, Show as _, Sizing};
use crate::fonts::earlier::Look;
use crate::primitives::{AutoScrollMark, HiddenContent, ScrollBar, SurfaceSlot};
use crate::runtime::access::{self, Role};
use crate::runtime::egui::{alloc, areas, child, pass, response};
use crate::runtime::env::WheelScope;
use crate::runtime::env::{AppValues, ArenaId, ColumnSweep, Env, ItemFacts, ListItemMotion, ThemeScope};
use crate::runtime::memory::{MemoryStage, Resting, sub};
use crate::runtime::{focus, keys, layout_memory, lazy, overlay, wheel};
use crate::style::auto_scroll_mark_look;
use crate::style::{ComponentStyle as _, ScrollBarKind, ScrollBarLook, ScrollStyle, StyleCx, SurfaceKind, UiTokens, surface_style};
use craft_behavior::{
    Axis, Buttons, CancelReason, EditEvent, GestureId, Intent, ItemLayout, MiddleButton, MiddleScroll, Mixed, MoveMods, NavMove, PointerButton,
    PressPhase, Proposal, ScrollPos, ScrollSpan, SelectionModel, Sense, WheelRoom, WheelTaker,
};
use craft_keymap::Chord;
use egui::{Context, Id, Pos2, Rect, Ui, UiBuilder, Vec2};
use std::borrow::Cow;
use std::rc::Rc;
use std::sync::Arc;

/// How far a distance from the end may differ from the one the binding held and still be that one: placing it as an
/// offset and back rounds it.
const SETTLED_SLACK: f64 = 0.01;

/// How near its end a bound distance from the end is at the end, as an offset left short of the end counts.
const AT_END: f64 = 0.5;
/// The room, in points, that a list whose end is in view and not followed gives the wheel, which starts the following again.
const TO_FOLLOW: f64 = 1.0;

impl<C: Collection> ShapeHooks<C> for ItemsHooks<'_, '_, C> {
    fn shape(&self) -> ShapeKind {
        ShapeKind::Item
    }

    fn shared_looks(&mut self, scx: &StyleCx<'_>) {
        self.scroll_look = Some(scx.scroll_style());
    }

    fn host(&mut self, _: &C, _: crate::contract::run::HostCx<'_>) -> Box<dyn crate::contract::run::Host> {
        Box::new(crate::contract::run::Inline)
    }

    fn arena(&self, _: &C) -> bool {
        true
    }

    /// A collection whose rows run along X is one line; one whose rows run along Y has no line of its own.
    #[inline(never)]
    fn first_line(&self, comp: &C, _ctx: &Context, _id: Id, height: f32) -> Option<f32> {
        (comp.items().overflow == Axis::X).then_some(height / 2.0)
    }

    /// A collection that keeps focus on press senses the press without taking focus.
    #[inline(never)]
    fn sense(&self, comp: &C, own: Sense) -> Sense {
        if comp.items().focus_on_press { own } else { own.difference(Sense::TAKE_FOCUS).union(Sense::KEEP_FOCUS) }
    }

    #[inline(never)]
    fn key_role(&self, comp: &C) -> craft_behavior::KeyRole {
        let props = comp.items();
        craft_behavior::KeyRole::new()
            .reorderable(props.reorder.map(|rule| rule.keys))
            .reorder_axis(props.overflow)
            .pages(props.pages)
            .rename(props.rename || self.lead.key.as_ref().is_some_and(|key| comp.can_rename_section(key)))
            .type_ahead(props.type_ahead)
            .digits(props.digit_keys)
            .space(props.space != crate::contract::collection::SpaceAction::None)
            .multi_select(matches!(props.select, crate::contract::collection::SelectMode::Multi | crate::contract::collection::SelectMode::Cells))
            .moves(true)
            .deletes(props.deletable)
            .owner_arrows(props.item_keys == crate::contract::collection::ItemKeys::Owner)
            .cursor_arrows(props.item_keys == crate::contract::collection::ItemKeys::Cursor)
            .stacked(self.stacked(comp))
            .home_row(self.layout.as_ref().map_or(0, |layout| layout.first_navigable()))
    }

    /// A collection whose Space is the app's (`SpaceAction::None`) does not activate on it either, so the press stays
    /// a shortcut candidate. A `copy_rows` collection takes Copy, inactive while nothing is selected, and a multi-select
    /// one takes Select All (`edit_commands`); other edit commands stay with the commands around it.
    #[inline(never)]
    fn keys(&self, comp: &C, own: focus::KeyUse) -> focus::KeyUse {
        let props = comp.items();
        let mut edits = own.edits;
        let mut inactive = own.inactive;
        if props.copy_rows {
            edits = edits.with(craft_behavior::EditCommand::Copy);
            if !self.selection.selects_any(&*self.source) {
                inactive = inactive.with(craft_behavior::EditCommand::Copy);
            }
        }
        if props.select == crate::contract::collection::SelectMode::Multi && props.select_all {
            edits = edits.with(craft_behavior::EditCommand::SelectAll);
        }
        let own = own.with_edits(edits).with_inactive(inactive);
        if props.space != crate::contract::collection::SpaceAction::None {
            return own;
        }
        own.with_activate(if own.activate.enter() { focus::ActivateKeys::Enter } else { focus::ActivateKeys::Neither })
    }

    #[inline(never)]
    fn instance_scope(&self, comp: &C) -> Option<crate::runtime::commands::CommandScope> {
        comp.props(Internal::new()).command_scope
    }

    #[inline(never)]
    fn theme_scope(&self, comp: &C) -> Option<ThemeScope> {
        comp.props(Internal::new()).theme.clone()
    }

    #[inline(never)]
    fn read(&mut self, comp: &mut C, stage: &mut MemoryStage, id: Id, env: &Env) {
        let ctx = stage.ctx().clone();
        self.input_at = crate::contract::steps::scroll_owner::input_moment(&ctx);
        let overflow = comp.items().overflow;
        self.capped = comp.items().max_rows.is_some();
        self.scrolls = scrolls_rows(comp.items(), env);
        self.bar_zooms = comp.items().docked_bar && comp.items().bar_zooms;
        self.own_wheel = crate::contract::Component::sense(comp).intersects(Sense::WHEELS);
        // A collection in the body of a view (a canvas's node graph) leaves the wheel to the view, which pans or zooms
        // what the collection shows.
        self.in_view = shares_view(comp.items(), env);
        self.overflow = overflow;
        self.selection = match comp.selection() {
            Some(bind) => match bind.get() {
                Some(Mixed::Same(held)) => held,
                _ => C::Selection::default(),
            },
            None => stage.recall_session::<Held<C::Selection>>(sub(id, "selection")).0,
        };
        self.selection_at_read = self.selection.clone();
        self.renaming = stage.recall_session::<Renaming<C::Key>>(sub(id, "rename"));
        self.take_window(comp, &ctx, id);
        // The pass walks the collection's view of the source. The view keeps the row whose rename runs, or is asked
        // for, whether or not it matches, so the row is named in place.
        // A Tab that stops at a row it only selects opens no field to keep in place: a row the filter excludes stays out
        // of the view and the Tab ends there, so no selection is made for a row that is not shown.
        let kept = self.renaming.key.clone().or_else(|| {
            let (key, picks) = request::peek_rename::<C::Key>(&ctx, id)?;
            (!picks || comp.rename_tab(&key) != Some(RenameTab::Select)).then_some(key)
        });
        if let Source::Given(given) = self.source
            && let Some(view) = comp.filtered(given, env, kept.as_ref())
        {
            self.source = Source::Filtered { given, view, positions: std::cell::OnceCell::new() };
        }
        if let Some(key) = self.renaming.key.as_ref()
            && self.source.index_of(key).is_some_and(|at| self.source.is_section(at))
        {
            comp.renaming_section(key);
        }
        self.previous = stage.shown::<LastLayout<C::ItemLayout>>(sub(id, "item_layout")).0.take();
        let bound = comp.column_layout().map(|bind| match bind.get() {
            Some(Mixed::Same(layout)) => layout,
            _ => ColumnLayout::default(),
        });
        self.column_layout_at_read = bound.clone();
        let hosted: Vec<_> = comp.items().columns.iter().map(|spec| spec.key.clone()).filter(|key| comp.hosts_header(key)).collect();
        self.header.read(stage, id, comp.items(), bound, hosted);
        self.drags = stage.recall_session::<Drags<C::Key>>(sub(id, "drags"));
        self.drags.names = stage.recall::<PaintedNames<C::Key>>(sub(id, "names")).0;
        self.lead = stage.recall_session::<Lead<C::Key>>(sub(id, "lead"));
        // A collection in a layer starts from `lead_on_open` at every opening of the layer, not only the first.
        let opening = overlay::drawing_parent(&ctx).is_some_and(|layer| overlay::opening(&ctx, layer));
        if opening {
            self.lead = Lead::default();
        }
        let stamp = comp.items().rows_stamp;
        if stamp != self.lead.stamp {
            self.lead = Lead::default();
            self.lead.stamp = stamp;
            // The selection follows the lead: the one the collection holds goes with it.
            if comp.selection().is_none() {
                self.selection = C::Selection::default();
            }
        }
        // A selection can hold items this source does not show; a lead that was never a shown row is not a lead that left.
        if self.lead.key.is_none() {
            self.lead.key = self.selection.lead().filter(|key| self.index_of(key).is_some()).cloned();
        }
        if comp.items().keyboard_lead.is_some() {
            self.follow_lead_source(comp);
        }
        (self.lead_at_read, self.renaming_at_read) = (self.lead.key.clone(), self.renaming.key.clone());
        // The rows of a window are where the window is, and stay at an end as it says. They have no zoom.
        let own = self.window.is_none();
        self.bar_zooms &= own;
        let bound = comp.scroll().filter(|_| own).map(|bind| match bind.get() {
            Some(Mixed::Same(pos)) => Scrolled { y: pos.y, x: pos.x, anchor: None },
            _ => Scrolled::default(),
        });
        // A collection in a view's body (a canvas's node graph) never scrolls: the view pans what it shows, and the
        // body it paints at its own origin (wires, captions) could not follow an offset.
        let scrolls = self.scrolls && !self.in_view;
        let reset_scroll_on_open = scrolls && opening && comp.items().reset_scroll_on_open && bound.is_none();
        if reset_scroll_on_open {
            stage.keep_session(sub(id, "scroll"), Scrolled::default());
            if let Some(window) = &mut self.window {
                window.rows.list_mut().reset();
            }
        }
        let scrolls = scrolls && own;
        self.end_anchor = scrolls && comp.items().scroll_anchor == crate::contract::ScrollAnchor::End;
        self.end_align = scrolls && comp.items().content_align == crate::contract::ContentAlign::End;
        let end = stage.recall_session::<LeftEnd>(sub(id, "left_end"));
        // The binding of rows aligned to their end holds the distance from the end. Until `geometry` knows this pass's
        // view, the rows stand that far from the last pass's end.
        self.from_end = bound.as_ref().filter(|_| self.end_align).map(|scrolled| scrolled.y);
        self.from_end_at_read = self.from_end;
        let bound = bound.map(|scrolled| match self.from_end {
            Some(distance) => Scrolled { y: end.end.unwrap_or(0.0) - distance, ..scrolled },
            None => scrolled,
        });
        let read = read_scroll(stage, id, bound, (self.scrolls, self.in_view), self.own_wheel);
        (self.offset, self.offset_x, self.anchor) = (read.offset.y, read.offset.x, read.anchor);
        (self.offset_at_read, self.offset_x_at_read, self.anchor_at_read) = (read.at_read.y, read.at_read.x, read.anchor);
        // A bound distance from the end follows the end at 0; otherwise the end is followed until the user leaves it.
        self.follows_end = should_follow_end(self.end_anchor, reset_scroll_on_open, self.from_end, end.left);
        // The wheel's share along y moves the rows off the end, and away from it by as much.
        let wheeled = read.at_read.y - read.offset.y;
        if let Some(distance) = self.from_end.as_mut() {
            *distance += wheeled;
        }
        self.follows_end &= wheeled == 0.0;
        if let Some(window) = &mut self.window
            && wheeled != 0.0
        {
            window.rows.list_mut().scroll_by(-wheeled);
        }
        if let Some((factor, about)) = read.zoom {
            self.events.push(CollectionEvent::Zoom { factor, about });
        }
    }

    #[inline(never)]
    fn measured_extent(&mut self, comp: &mut C, at: &Measuring<'_, '_>, cx: &mut Cx<'_, C>) -> Vec2 {
        let id = cx.core.id;
        self.take_style_pad(comp, cx.style, at.scx);
        self.record_largest(comp, at, id);
        self.items_extent(comp, at, id)
    }

    #[inline(never)]
    fn pass_extent(&mut self, comp: &mut C, at: &Measuring<'_, '_>, style: &C::Style, _shown: Option<Arc<ValueOf<C>>>) -> Vec2 {
        let id = at.resolved.id;
        self.take_style_pad(comp, style, at.scx);
        self.record_largest(comp, at, id);
        self.items_extent(comp, at, id)
    }

    #[inline(never)]
    fn pad(&self, comp: &C, tokens: &UiTokens) -> f32 {
        Self::props_pad(comp, tokens)
    }

    #[inline(never)]
    fn sized(&self, comp: &C, ui: &Ui, place: &Env, id: Id, size: Vec2) -> Vec2 {
        let sizing = comp.props(Internal::new()).sizing;
        let weight = crate::layout::body::weight_of(comp.common(Internal::new()));
        // A collection that measured its width from its content takes that width; the column it sits in holds it.
        let width = if let Some(role) = sizing.role_width() {
            let most = role.points(place.tokens.tokens());
            // One the row may narrow takes its room, never more than the role's width.
            if sizing.role_width_narrows() {
                crate::layout::body::fill_size(ui, place, id, Axis::X, size.x, self.room.x, true, weight).min(most)
            } else {
                most
            }
        } else if self.content_sized(comp) || self.from_content.0 {
            size.x
        } else {
            crate::layout::body::fill_size(ui, place, id, Axis::X, size.x, self.room.x, true, weight)
        };
        // A sibling may have taken part of the width. Account for the lane using the actual
        // share returned above, without registering another fill request.
        let tokens = &place.tokens;
        let around = self.style_room();
        let inner = (width - 2.0 * Self::props_pad(comp, tokens) - around.x).max(0.0);
        let lane = self.scrollbar_lane(inner);
        let mut size = size;
        if lane != self.measured_bar {
            size.y = (size.y - self.measured_bar).max(0.0) + lane;
            if matches!(sizing, Sizing::Content | Sizing::FillWidth) {
                size.y = self.whole_rows(size.y - around.y, self.inner_room(comp, tokens, self.room).y, self.header.height + lane) + around.y;
            }
        }
        // A collection that fills the height takes it by the fill rule: in a body that shares its height, its share.
        let height = match (self.scrolls && self.room.y.is_finite(), sizing) {
            // Rows that scroll in the collection fill its height as any child fills its body's: it takes its share of a
            // `Stack` beside the other children that fill, never less than its least.
            (true, Sizing::Fill | Sizing::FillHeight | Sizing::RoleWidth(_) | Sizing::RoleWidthAtMost(_)) if !self.from_content.1 && !self.capped => {
                self.tell_least(ui.ctx(), place, id);
                crate::layout::body::fill_size(ui, place, id, Axis::Y, size.y, self.room.y, true, weight)
            }
            (true, Sizing::Fill | Sizing::FillHeight | Sizing::RoleWidth(_) | Sizing::RoleWidthAtMost(_)) => size.y.min(self.room.y),
            (true, Sizing::Content | Sizing::FillWidth) => size.y.min(self.room.y),
            (false, _) => size.y,
        };
        Vec2::new(width, height)
    }

    #[inline(never)]
    fn geometry(
        &mut self,
        comp: &C,
        mcx: &crate::contract::MeasureCx<'_, C>,
        (_, content): (Rect, Rect),
        rtl: bool,
    ) -> Option<Rc<dyn std::any::Any>> {
        // Reserve the thumb's lane before calculating vertical overflow and hit rectangles.
        self.horizontal_bar = self.scrollbar_lane(content.width()).min((content.height() - self.header.height).max(0.0));
        let view = self.below_header(content);
        let bar = bar_look(&self.scroll_look(), comp.items().docked_bar).lane();
        if self.window.is_some() {
            self.place_window(comp, mcx.ui, view, bar);
            self.measure_window(comp, mcx.ui, (mcx.id, mcx.scope, mcx.resolved), true);
        } else {
            self.settle_layout(comp, (mcx.ui.ctx(), mcx.id), view, bar);
            self.place_from_end(view.height());
        }
        let clear = self.clear_of_bar(view, bar, rtl);
        let offset = ScrollPos { x: self.offset_x, y: self.in_range(self.offset, view.height()) };
        let mut layout = self.layout.take()?;
        Arc::make_mut(&mut layout).set_view(view.size(), offset);
        // `self.xf` is set later, in `updated`; the transform is read from the props here.
        let xf = comp.props(Internal::new()).transform.map(|zoom| areas::body_map(view.min, zoom.scale, zoom.offset));
        let (_, order) = self.built(&layout, view, offset, xf);
        let rects: Vec<(C::Key, Rect)> = order.iter().map(|&at| (self.source.key(at), self.screen(&layout, view, at, offset, rtl))).collect();
        self.row_parts.clear();
        for (&at, (key, rect)) in order.iter().zip(&rects) {
            // The row's hover part sits where the row shows: through the body transform, when there is one.
            let on_screen = xf.map_or(*rect, |map| Rect::from_two_pos(map.to_screen(rect.min), map.to_screen(rect.max)));
            let shown = on_screen.intersect(view);
            let is_there = self.window.as_ref().is_none_or(|window| window.shows(at));
            if !self.source.section_stop(at) && shown.is_positive() && is_there {
                self.row_parts.push((super::members::item_hash(mcx.ui.ctx(), mcx.id, key), at, shown));
            }
        }
        self.layout = Some(layout);
        Some(Rc::new(Rows { rects, offset, view: clear }))
    }

    #[inline(never)]
    fn parts(&mut self, comp: &mut C, _: Rect, pcx: &mut PartsCx<'_, C>) {
        self.header.parts(pcx, self.offset_x as f32, self.horizontal_bar);
        self.edge_parts(comp, pcx);
        self.row_parts(pcx);
        self.notch = comp.items().wheel_notch(pcx.tokens.typography.body.line_height);
        if !self.scrolls || self.in_view {
            return;
        }
        let view = self.below_header(pcx.content_rect);
        let looks = self.scroll_look();
        if self.horizontal_bar > 0.0 {
            let look = bar_look(&looks, true);
            let (lane, span) = horizontal_scroll(view, self.horizontal_bar, self.content.x as f32, self.offset_x);
            pcx.scroll_with(SCROLL_X, lane, Axis::X, span, look.min_thumb);
        }
        self.offset = self.in_range(self.offset, view.height());
        // Only a visible scrollbar owns clicks along the edge of a row.
        if !self.shows_bar(view) {
            return;
        }
        let look = bar_look(&looks, comp.items().docked_bar);
        let track = bar_track(view, look.lane(), pcx.flow.is_rtl());
        let span = self.bar_span((self.min_offset(view.height()), self.max_offset(view.height())), view.height());
        // The track takes presses only while the bar shows: rows that fit keep their end edge.
        if self.shows_bar(view) {
            pcx.scroll_with(SCROLL, track, Axis::Y, zoomable(span, self.bar_zooms), look.min_thumb);
        }
    }

    #[inline(never)]
    fn sensed(&mut self, comp: &mut C, cx: &mut Cx<'_, C>) {
        cx.core.collection_selection = Some(Box::new(self.selection.clone()));
        let sense = crate::contract::Component::sense(comp);
        let rows = self.below_header(cx.core.content_rect);
        // Along y the room runs over the scroll range, from its start.
        let (extent, along) = self.scroll_extent(rows.height());
        let to_follow = if self.can_follow_again() { TO_FOLLOW } else { 0.0 };
        let taker = RowsWheel {
            own: self.own_wheel,
            scrolls: self.scrolls && !self.in_view,
            notch: self.notch,
            overflow: self.overflow,
            width: self.content.x as f32,
            offset: ScrollPos { x: self.offset_x, y: along },
            rows,
            max_y: extent - f64::from(rows.height()) + to_follow,
            zooms: comp.zooms(),
        };
        register_wheel(cx.core, sense, &taker);
    }

    fn scrolls(&self, _comp: &C) -> (bool, bool) {
        self.reach
    }

    #[inline(never)]
    fn updated(&mut self, comp: &mut C, cx: &mut Cx<'_, C>) {
        let rect = self.rows_rect(cx);
        let view = rect.height();
        let rtl = cx.core.flow.is_rtl();
        self.xf = comp.props(Internal::new()).transform.map(|zoom| areas::body_map(rect.min, zoom.scale, zoom.offset));
        let before = self.offset;
        if self.window.is_some() {
            let min_thumb = bar_look(&self.scroll_look(), comp.items().docked_bar).min_thumb;
            self.bar_window(cx.core, view, min_thumb);
        } else if let Some(range) = cx.core.scroll_moved(SCROLL) {
            self.offset = range.start;
        }
        let moved = self.offset != before;
        let (offset, unpaged, ended) =
            scroll_rows(cx.core, (rect, self.xf), (self.scrolls, moved), self.offset, (self.min_offset(view), self.max_offset(view)));
        self.offset = self.bar_zoom(cx.core, rect, offset).unwrap_or(offset);
        let ended = self.scroll_by_access(cx.core, rect.size()).or(ended);
        let swallowed = self.scrolls && middle_scroll(cx.core, comp.items(), &mut self.offset);
        if self.offset != offset {
            focus::note_body_scroll(&cx.core.ctx, cx.core.id);
        }
        // A capped collection is the scroll owner of what its rows hold: a body in a row learns of a scroll move around
        // the collection from it.
        if let Some(around) = cx.core.env.scroll_owner() {
            focus::note_scroll_around(&cx.core.ctx, cx.core.id, around);
        }
        // A move of the bar, a page key, a reveal or the middle button leaves the end.
        self.follows_end &= self.offset == before;
        self.offset = self.in_range(self.offset, view);
        self.follow_offset(&cx.core.ctx, ended);
        // The span of the body below the rows a control in it asked to show in the last pass, taken once, in the real run.
        if self.scrolls && !self.in_view && !cx.core.memory.is_peek() && !crate::runtime::measure::active(&cx.core.ctx) {
            let slot = sub(cx.core.id, "tail_reveal");
            if let Some(span) = cx.core.memory.recall_session::<TailReveal>(slot).0 {
                cx.core.memory.keep_session(slot, TailReveal::default());
                self.revealing = Some(super::Revealing::Tail(span));
            }
        }
        let header_held = self.header_step(cx);
        if self.horizontal_bar > 0.0
            && let Some(range) = cx.core.scroll_moved(SCROLL_X)
        {
            self.offset_x = range.start;
            focus::note_body_scroll(&cx.core.ctx, cx.core.id);
        }
        self.offset_x = self.offset_x.clamp(0.0, self.max_offset_x(rect.width()));
        self.open_lead(comp);
        self.requested_lead(comp);
        self.follow_lead_source(comp);
        self.user_events_from = self.events.len();
        // A lead set in place (from the selection, `open_lead`, a row that left) has not rested yet: a lead that comes
        // back to a row it rested on before reports the rest again.
        if self.lead.rested != self.lead.key {
            self.lead.rested = None;
        }
        let lead_at = self.lead.key.as_ref().and_then(|key| self.index_of(key));
        let props = comp.items().clone();
        // The keys the collection has no use for are not taken under the pointer.
        let hover = crate::contract::HoverKeys {
            delete: props.hover_keys.delete && props.deletable,
            rename: props.hover_keys.rename && props.rename,
            activate: props.hover_keys.activate,
        };
        if cx.core.resolved.enabled && hover.any() && !cx.core.memory.is_peek() && !crate::runtime::measure::active(&cx.core.ctx) {
            crate::runtime::keys::register_hover_keys(&cx.core.ctx, cx.core.id, hover);
        }
        // A clone, not a take: the steps below read `self.layout` too (a free layout's picks add without a range).
        let Some(layout) = self.layout.clone() else { return };
        let offset = ScrollPos { x: self.offset_x, y: self.offset };
        let at = Placement { rect, offset, rtl };
        // A press lands on the rows the user saw: the offset of the last pass, before this pass's wheel share (8.3).
        let seen = Placement { offset: ScrollPos { x: self.offset_x_at_read, y: self.seen_offset(cx.core, rect) }, ..at };
        if !swallowed {
            self.edge_step(cx);
            self.press_step(comp, cx, &props, &layout, seen);
            if props.select_under_drag {
                self.drag_select(comp, cx, &layout, seen);
            }
            self.drag_step(comp, cx, &layout, (rect, offset, rtl), &props);
            if let Some(point) = comp.drag_scroll_pointer(cx) {
                self.edge_scroll(cx, &layout, rect.height(), Self::logical(&layout, rect, rtl, point).y);
            }
            self.marquee_step(comp, cx, &layout, (rect, offset, rtl), &props);
        }
        if props.hover_lead != HoverLead::Off {
            self.hover_lead(comp, cx, &layout, props.hover_lead);
        }
        // The moves a control in the rows left that do not page them (an arrow a region's fallback collection takes)
        // navigate the rows as the collection's own keys do.
        for (mv, mods) in unpaged {
            cx.core.intents.push(craft_behavior::Intent::Move(mv, mods));
        }
        self.navigate(comp, cx, &layout, view, header_held);
        // A page key without a lead turned the page of a window.
        let placed = self.layout.clone().filter(|_| self.window.is_some() && self.offset != offset.y);
        let (layout, offset) = placed.map_or((layout, offset), |placed| (placed, ScrollPos { y: self.offset, ..offset }));
        let at = Placement { offset, ..at };
        self.switch_page(comp, cx, &props, &layout);
        let lead_at = self.lead.key.as_ref().and_then(|key| self.index_of(key)).or(lead_at);
        if matches!(props.select, crate::contract::SelectMode::Multi | crate::contract::SelectMode::Cells)
            && props.escape_clears
            && !header_held
            && self.renaming.key.is_none()
            && cx.core.intents.untaken(&Intent::Cancel)
            && self.selection.selects_any(&*self.source)
            && cx.core.intents.take(Intent::Cancel)
        {
            self.change(craft_behavior::SelectionChange::Clear);
        }
        // A lead in a closed group is not shown, so Space and Enter do not act on it, and its Enter activates nothing.
        let shown_lead = lead_at.filter(|&at| layout.shown(at));
        if lead_at.is_some() && shown_lead.is_none() && cx.core.activation.is_some_and(|activation| activation.by_key) {
            cx.core.activation = None;
        }
        self.intent_actions(comp, cx, &props, shown_lead, header_held);
        self.menu_on_keyed_activation(cx, &props, &layout, at);
        self.context_key(cx, &layout, at, lead_at);
        self.delete_key(cx, &props, lead_at);
        if !header_held {
            self.edit_commands(comp, cx, &props, &layout);
        }
        self.toggle_by_access(cx, &layout, at);
        self.node_by_access(comp, cx, &props, &layout, at);
        self.reorder_and_rename(comp, cx, (&props, &layout), lead_at);
        self.requested_rename(comp, cx, &layout);
        self.requested_reveal(comp, &layout);
        self.type_ahead(comp, cx, &layout, lead_at);
        self.rest_lead(cx, &layout);
        let lead_now = self.lead.key.as_ref().and_then(|key| self.index_of(key));
        // The row the view keeps: the one being renamed, else the lead, else the first. A view shorter than it (a
        // capped layer's fixed parts took the room) cannot show it, nor its rename field.
        let kept = self.renaming.key.as_ref().and_then(|key| self.index_of(key)).or(lead_now).or((!self.source.is_empty()).then_some(0));
        let slack = kept.filter(|&at| self.scrolls && layout.shown(at)).map(|at| view - layout.rect(at, ScrollPos::default()).height());
        request::record_lead(&cx.core.ctx, cx.core.id, lead_now, slack);
        // A collection whose lead item shows the focus ring takes the ring around that item while it is shown, and
        // around itself while it has no lead or its lead is not shown, so its focus always shows.
        if comp.rings_lead() {
            cx.core.focus_shape = Some(match lead_now.filter(|&at| layout.shown(at)) {
                Some(at) => {
                    let row = self.screen(&layout, rect, at, offset, rtl);
                    focus::FocusShape::Polygon(vec![row.left_top(), row.right_top(), row.right_bottom(), row.left_bottom()])
                }
                None => focus::FocusShape::Rect,
            });
        }
        if let Some((at, asked)) = self.page_reveal.take() {
            let row = self.page_reveal_rect(&layout, rect, at, rtl);
            cx.core.reveal = row.map(|rect| AskedRect { rect, asked }).or(cx.core.reveal);
        }
    }

    #[inline(never)]
    fn apply(&mut self, comp: &mut C, cx: &mut Cx<'_, C>) {
        if self.selection == self.selection_at_read {
            return;
        }
        let id = cx.core.id;
        match comp.selection() {
            Some(mut bind) => {
                let (label, doc_key) = (cx.core.label_arc(), cx.core.resolved.doc_key);
                let before = self.selection_at_read.clone();
                bind.apply(&EditEvent::set(Mixed::Same(before), self.selection.clone(), label, doc_key));
                // A given selection is the host's to apply: the rows show the change this pass, and the next pass runs
                // the collection again, so a memoized view around it shows what the host then gives (the change, or
                // the old selection a host that keeps it gives back) instead of replaying this pass's rows, as a given
                // value's edit asks (`rerun_after_edit`).
                if bind.is_given() {
                    crate::runtime::egui::repaint::request(&cx.core.ctx);
                }
            }
            None => cx.core.memory.keep_session(sub(id, "selection"), Held(self.selection.clone())),
        }
    }

    #[inline(never)]
    fn content(&mut self, comp: &mut C, ui: &mut Ui, env: &Env, cx: &mut Cx<'_, C>, values: &AppValues) {
        let declared = self.offset;
        // What a drag at an edge scrolled since the rows were placed.
        self.follow_offset(ui.ctx(), None);
        self.measure_window(comp, ui, (cx.core.id, env, cx.core.resolved), false);
        let Some(mut layout) = self.layout.take() else { return };
        let (id, ctx) = (cx.core.id, cx.core.ctx.clone());
        let rect = self.rows_rect(cx);
        // The surface the props name lies under the header and the rows, as a container's lies under its regions.
        let props = comp.props(Internal::new());
        let surface = props.surface;
        if let Some(kind) = surface {
            SurfaceSlot::reserve(ui, false).paint(&env.tokens, kind, cx.core.rect, env.direction, props.framed_surface);
        }
        // What the collection lays out flows as its parts do (`CxCore::flow`).
        let kept = Self::kept_env(env, cx.core.resolved);
        let installed_kept = kept.clone().map(|kept| Env::install_for(ui, kept));
        let (env, view) = kept.as_ref().map_or((env, cx.core.env), |kept| (kept, kept.view()));
        let rtl = env.direction.is_rtl();
        let node = matches!(C::ROLE, Role::Node(_));
        // The rows sit on the surface the collection paints, else on the one the collection sits on.
        let own = surface.or_else(|| cx.style.surface().and_then(|look| look.kind_in(&cx.core.state)));
        let base_env = Self::rows_env(comp, env, id, cx.core.resolved.size, own).derive(|scoped| {
            scoped.extend_values(values);
            // The rows see the panel around the collection through the transform they are shown through.
            if let (Some(transform), Some(panel)) = (props.transform, scoped.panel) {
                let rows = areas::body_transform(rect.min, transform.scale, transform.offset);
                let parent = ui.layer_id();
                scoped.panel = Some(panel.seen_from(areas::body_layer(parent, id), areas::layer_to_screen(&ctx, parent), rows));
            }
        });
        let mut known = self.known(comp, false);
        let mut known_at_read = self.known(comp, true);
        let tail_span = match self.revealing {
            Some(super::Revealing::Tail(span)) => Some(span),
            _ => None,
        };
        let revealed = self.place_reveal(comp, ui, (id, view, &base_env), (&mut layout, &known), rect);
        if self.window.is_some() {
            // Of a window's rows the state of those it shows is known only, and a reveal shows others.
            (known, known_at_read) = (self.known(comp, false), self.known(comp, true));
        }
        // The part of the body's span the rows' view now shows goes on to the scroll owner around the collection, as
        // a descendant's reveal does.
        if let Some(super::TailSpan { top, bottom, asked }) = tail_span {
            let start = rect.min.y + (self.tail_top(comp, &ctx, id, &layout) - self.offset) as f32;
            let span = Rect::from_x_y_ranges(rect.x_range(), (start + top)..=(start + bottom));
            cx.core.reveal = Some(AskedRect { rect: span.intersect(rect), asked });
        }
        // The parts (the scroll bar's thumb among them) stand at the offset before the reveal moved it: the next pass
        // declares them where the rows now are, and a memoized view around the rows runs it instead of replaying this.
        if self.offset != declared {
            crate::runtime::egui::repaint::request(&ctx);
        }
        let offset = ScrollPos { x: self.offset_x, y: self.offset };
        if let Some((at, asked)) = self.reveal_around.take() {
            let row = self.page_reveal_rect(&layout, rect, at, rtl);
            cx.core.reveal = row.map(|rect| AskedRect { rect, asked }).or(cx.core.reveal);
        }
        Arc::make_mut(&mut layout).set_view(rect.size(), offset);
        if self.scrolls {
            let size = Vec2::new(self.content.x as f32, self.content.y as f32);
            note_scroll_regions(ui, rect, size, offset, rtl, self.header.view());
        }
        let sheet = Self::selects_cells(comp);
        let columns: Vec<u64> = match layout.grid() {
            Some(grid) => grid.sections.iter().flat_map(|section| section.columns.clone().map(u64::from)).collect(),
            None => (0..layout.column_count() as u64).collect(),
        };
        let grid = layout.grid().map(|grid| self.grid_screen(&layout, grid, rect, rtl));
        let (shown, order) = self.built(&layout, rect, offset, self.xf);
        self.visible = shown.first().copied().unwrap_or(0)..shown.last().map_or(0, |last| last + 1);
        let command_scope = comp.props(Internal::new()).command_scope;
        if let Some(scope) = command_scope {
            crate::runtime::commands::register_instance(&ctx, scope, id);
        }
        self.header.paint(ui, cx, comp, env, id, rtl);
        let len = self.source.len();
        let tree = matches!(layout.nav(), craft_behavior::NavShape::Tree);
        focus::registration::record_tree(&ctx, id, tree);
        let focus = focus::facts(&ctx, id);
        let focused = focus.focused;
        // A pointer click gives the collection focus too. On animated rows the lead's
        // fixed fill would hide the selection transition. Keep the lead for keyboard
        // focus and leave the actual active descendant and selection unchanged.
        let animated_items = base_env.motion.controls.is_some()
            && base_env.motion.mode == craft_behavior::MotionMode::Full
            && base_env.get::<ListItemMotion>() == ListItemMotion::Control;
        let lead = self.lead.key.clone();
        focus::registration::record_lead(&ctx, id, lead.as_ref().is_some_and(|key| self.index_of(key).is_some()));
        let mut lead_child = None;
        let striped = comp.items().striped;
        let mut stripe: Option<(usize, usize)> = None;
        let transform = comp.props(Internal::new()).transform;
        let batch = transform.is_some() && comp.batch_transformed_items();
        let members_mode = C::MEMBERS || batch;
        let mut lead_is_member = members_mode;
        let (parent, clip) = (ui.layer_id(), rect.intersect(ui.clip_rect()));
        // The collection's rect in the rows' space, where the rows' `Ui`s and clips lie: through a transform, its body
        // layer's.
        let in_rows =
            |shown: Rect| transform.map_or(shown, |transform| areas::body_transform(rect.min, transform.scale, transform.offset).inverse() * shown);
        let rows_rect = in_rows(rect);
        // A docked bar's gutter cuts the rows, so the bar takes the presses on it.
        let bar = bar_look(&self.scroll_look(), comp.items().docked_bar).lane();
        let shown_rect = if comp.items().docked_bar { in_rows(self.clear_of_bar(rect, bar, rtl)) } else { rows_rect };
        let forward = areas::Forward { root: id, sense: response::to_egui(cx.core.root_sense), rect: cx.core.rect.intersect(ui.clip_rect()) };
        let placed = known.placed.clone();
        let pixels = crate::runtime::egui::scale::pixels_per_point(&ctx);
        let tolerance = craft_behavior::layout_memory::measure_tolerance(pixels);
        let height_key = layout.height_cache_key();
        // What this pass measured of the rows it builds, before any of them is built: (width and height, widths).
        // Section stops build no item row, so they take no place among the item keys.
        let hashes: Vec<Option<u64>> =
            order.iter().map(|&at| (!self.source.section_stop(at)).then(|| super::members::item_hash(&ctx, id, &self.source.key(at)))).collect();
        let fresh: Vec<(Option<Vec2>, Option<Vec2>)> = rows::measured_this_pass(&ctx, id, |fresh| {
            hashes
                .iter()
                .map(|hash| {
                    hash.map_or((None, None), |hash| (fresh(rows::measured_id(id, hash, height_key)), fresh(rows::measured_width_id(id, hash))))
                })
                .collect()
        });
        let mut row_groups = Vec::with_capacity(order.len());
        let mut shown_rows: Vec<ShownRow<C::Key>> = Vec::with_capacity(order.len());
        self.drags.names.clear();
        // A section row the component declares as its own `section_part` reports its own node; any other one is the
        // collection's: a heading named by the row's text (a row with no text makes an unnamed heading, which the access
        // lint reports).
        for &at in order.iter().filter(|&&at| self.source.section_stop(at) && layout.shown(at)) {
            let key = self.source.key(at);
            let row = self.screen(&layout, rect, at, offset, rtl);
            if cx.part_if_declared(section_part(&key)).is_none() {
                // A scrolled section row slides under the frozen rows, as an ordinary row does.
                let below_frozen = Rect::from_min_max(Pos2::new(rect.min.x, rect.min.y + layout.frozen_band(at)), rect.max);
                self.report_section_node(&ctx, id, at, (row, below_frozen.intersect(clip)), cx.core.resolved.enabled);
            }
        }
        // The pointer counts as over a row only while the sensing pass puts it on this collection, so a popup or another
        // widget above it takes the hover as it does for the rows' parts.
        let outcome = crate::primitives::sensing::read_outcome(&ctx, ArenaId::new(cx.core.id));
        let under = self.row_under_pointer(&ctx, id);
        let hover_at = under.filter(|_| outcome.hover.any());
        let over_at = under.filter(|_| outcome.contains);
        self.hovered = None;
        let menu_open = self.drags.menu.is_some() && crate::contract::overlay::container_open::opened_from(&ctx, cx.core.id);
        // A double click on a column's edge fits the column to its widest cell among the rows built here, in view.
        let fit = self.header.fit.as_ref().map(|(column, _)| column.clone());
        let mut fit_widest = 0.0_f32;
        let aligns = self.header.aligns();
        // Where the body below the rows starts in an empty collection: under the empty state, as step 5 sized it.
        let empty_height = self.empty_height(comp, &ctx, id);
        let tail_area = self.clear_of_bar(rows_rect, bar_look(&self.scroll_look(), comp.items().docked_bar).lane(), rtl);
        // A sizing pass keeps nothing, so it leaves the body's reveals queued.
        let peek = cx.core.memory.is_peek();
        let mut tail_asked: Option<super::TailSpan> = None;
        cx.core.busy = self.window_waits();
        let place_rows = |ui: &mut Ui| {
            // The body parts and paint under the rows, in the rows' space: before the rows, so the rows stack over them.
            crate::primitives::sensing::place_body_parts(ui, id, false);
            comp.paint_body_under(&mut crate::contract::run::paint_ui(ui, env, &*cx.core, cx.style, C::ROLE), &*cx);
            self.paint_placeholders(comp, ui, env, &*cx, (&layout, rect, shown_rect, rtl));
            // The items of a collection whose items are members of its run share one `Ui` under the collection's env.
            let mut members_ui = members_mode.then(|| {
                let builder = UiBuilder::new().max_rect(rows_rect).layout(child::column_layout(rtl)).scope_id(sub(id, "members"));
                let members_ui = alloc::child(ui, builder);
                let installed = Env::install_for(&members_ui, base_env.derive_local(|scoped| scoped.sweep_group = None));
                (members_ui, installed)
            });
            let mut members = Vec::new();
            let mut idle = None;
            let mut routed = None;
            let outer_look = Look::current(&ctx);
            for (place, at) in order.into_iter().enumerate() {
                if self.source.section_stop(at) {
                    let key = self.source.key(at);
                    if self.renaming.key.as_ref() == Some(&key) {
                        comp.renaming_section(&key);
                        let label =
                            cx.part_if_declared(section_part(&key)).map_or_else(|| self.screen(&layout, rect, at, offset, rtl), |part| part.rect);
                        self.rename_row(comp, ui, (&ctx, id, rtl), (at, &key), label);
                    }
                    continue;
                }
                let key = self.source.key(at);
                let item_id = super::members::item_id(&ctx, id, &key);
                let item_hash = hashes[place].unwrap_or_else(|| super::members::item_hash(&ctx, id, &key));
                let row_group = rows::row_group(item_id);
                row_groups.push(row_group);
                let mut row = self.screen(&layout, rect, at, offset, rtl);
                // A row on screen keeps the faces it was laid out with when others come.
                let (extent_key, look) = self.laid_out_by(&key, row.width());
                let look = look.or(outer_look);
                let _look = look.map(|look| Look::enter(&ctx, Some(look)));
                let odd = striped && {
                    let run = self.stripe_run(stripe, at);
                    stripe = Some((at, run));
                    run.is_multiple_of(2) && !self.source.is_section(at)
                };
                let (known_state, mut flags) = self.known_row(at, &known, odd);
                // A row step 5 measured whose measured state this pass's input changed since is measured again.
                let restated = !revealed.contains(&at) && self.known_row(at, &known_at_read, odd).0 != known_state;
                let state = RowState {
                    dragging: self.drags.grabbed.as_ref() == Some(&key),
                    drop_target: matches!(&self.drags.pending, Some(PendingDrop::Drop(DropAt::Onto(over))) if *over == key),
                    hovered: hover_at == Some(at),
                    pointer_over: over_at == Some(at),
                    pressed: self.pressed.as_ref().filter(|(held, _)| *held == at).map(|(_, pressed)| pressed.clone()),
                    menu_open: self.drags.menu.as_ref().is_some_and(|request| request.key == key) && menu_open,
                    activated_by_key: self.keyed_activation.as_ref() == Some(&key),
                    ..known_state
                };
                // A drag's pointer is over the drop place, not a row the app reads as hovered.
                if state.hovered && self.drags.grabbed.is_none() {
                    self.hovered = Some(key.clone());
                }
                let child = if state.lead { rows::child_focus(&ctx, row_group) } else { None };
                lead_child = lead_child.or(child);
                flags.set(crate::style::Flags::DRAGGING, state.dragging);
                flags.set(crate::style::Flags::DROP_TARGET, state.drop_target);
                let position = self.row_position(Some(&layout), at, columns.len(), tree);
                let mut cells = Vec::new();
                layout.cells(at, offset, &mut cells);
                for (_, cell) in &mut cells {
                    *cell = self.to_screen(&layout, rect, *cell, rtl);
                }
                if sheet {
                    rows::put_cell_flags(&ctx, item_id, self.cell_flag_list(&placed, at, &columns, focused));
                }
                let column_keys: Vec<craft_behavior::ColumnKey> = cells.iter().map(|(key, _)| key.clone()).collect();
                let shown_cells = cells.clone();
                let toggle_keys: Vec<craft_behavior::ColumnKey> = self.header.toggle_columns().map(|(key, _)| key).collect();
                let closed_toggles: Vec<craft_behavior::ColumnKey> = toggle_keys.iter().filter(|key| !self.toggle_open(at, key)).cloned().collect();
                let mut icx = ItemCx {
                    static_leaf: None,
                    key: &key,
                    at: self.source.caller_at(at, Some(&key)),
                    rect: row,
                    row: state.clone(),
                    depth: self.source.depth(at),
                    set: position,
                    row_index: at,
                    row_count: len,
                    column_count: columns.len(),
                    extent_key,
                    shows_earlier: self.window.as_ref().is_some_and(|window| window.rows.shows_earlier(&key)),
                    env: view,
                    id: sub(item_id, "item"),
                    cells,
                    grid: grid.as_ref(),
                    tip: None,
                    detail: None,
                    openers: Vec::new(),
                    item: item_id,
                    memory: &mut *cx.core.memory,
                };
                icx.memory.claim(icx.id);
                #[cfg(feature = "testing")]
                crate::runtime::measure::count_row_build(&ctx, item_id);
                let item = (self.item)(&key, &mut icx);
                let mut item = crate::contract::changed(comp.dress(item, &state), &base_env);
                let animated = animated_items && ListItemMotion::applies_to(crate::contract::Component::feedback_role(&item));
                let show_lead = focused && (!animated || focus.visible);
                // A popup list whose host forwards keys always shows its lead.
                flags.set(crate::style::Flags::LEAD, state.lead && (show_lead || child.is_some() || !comp.items().focus_on_press));
                let static_leaf = icx.static_leaf.take();
                let tip = icx.tip.take();
                let detail = icx.take_detail(layout.is_auto(at));
                let openers = std::mem::take(&mut icx.openers);
                drop(icx);
                item = Props::id(item, item_id);
                // A scrolled row slides under the frozen rows: it never paints into their band.
                let below_frozen = Rect::from_min_max(Pos2::new(shown_rect.min.x, shown_rect.min.y + layout.frozen_band(at)), shown_rect.max);
                let clip = self.row_clip(at, row, below_frozen.intersect(ui.clip_rect()));
                let retained = static_leaf.filter(|_| {
                    !members_mode
                        && !peek
                        && look.is_none()
                        && cx.core.resolved.enabled
                        && tip.is_none()
                        && detail.is_none()
                        && openers.is_empty()
                        && shown_cells.is_empty()
                        && !layout.is_auto(at)
                        && !layout.auto_widths()
                        && state == RowState::default()
                        && *idle.get_or_insert_with(|| retained::idle(ui))
                });
                let pass = retained.map_or(retained::Pass::Live, |generation| {
                    let place = retained::Place {
                        layer: ui.layer_id(),
                        rect: row,
                        clip,
                        view: below_frozen,
                        position,
                        read_only: cx.core.resolved.read_only,
                        accessible: crate::runtime::egui::access::builds_nodes(&ctx),
                    };
                    let targets = routed.get_or_insert_with(|| keys::routed_to(&ctx));
                    place.begin(&ctx, item_id, generation, targets)
                });
                if matches!(pass, retained::Pass::Replayed) {
                    shown_rows.push(ShownRow::new(key, item_id, row, clip, shown_cells));
                    continue;
                }
                let member = members_mode && tip.is_none() && detail.is_none();
                if state.lead {
                    lead_is_member = member;
                }
                let row_ui = (!member).then(|| {
                    // Finish preceding cards before the independent row to preserve paint and access order.
                    if let Some((shared, _)) = &mut members_ui
                        && !members.is_empty()
                    {
                        self.show_members(comp, shared, cx, ((&ctx, id, rtl), &base_env), std::mem::take(&mut members), &mut shown_rows);
                    }
                    let builder = UiBuilder::new().max_rect(row).layout(child::column_layout(rtl)).scope_id(sub(item_id, "row"));
                    let builder = if node { access::with_parent(builder, id) } else { builder };
                    let mut row_ui = alloc::child(ui, builder);
                    row_ui.set_clip_rect(clip);
                    let facts = ItemFacts {
                        item: item_id,
                        flags,
                        position,
                        columns: column_keys,
                        toggles: toggle_keys,
                        toggle_keys: self.header.toggle_keys(),
                        closed_toggles,
                        aligns: aligns.clone(),
                        pressed: state.pressed.clone(),
                        menu_open: state.menu_open,
                        view: below_frozen,
                    };
                    let covered = (self.scrolls && !self.in_view).then(|| layout.frozen_band(at));
                    let installed = Env::install_for(&row_ui, row_env(&base_env, row_group, facts, covered));
                    (row_ui, installed)
                });
                // The height of the leaf of a row with a detail body; the slot is the leaf and the body.
                let mut leaf_height: Option<f32> = None;
                // A member measured here is the item its scope shows, as in the pass's own measure, so it ignores
                // `Component::inert` while the components it measures read it.
                let member_facts =
                    members_ui.as_ref().filter(|_| member).map(|(members_ui, _)| install_member_facts(members_ui, item_id, flags, position));
                // A row is a run or a member, so one of the two is there.
                if let Some((measure_ui, _)) = row_ui.as_ref().or(members_ui.as_ref()) {
                    // A row this pass measured is placed by that measure. A row it did not measure (one the reveal's
                    // scroll or a kept lead brings in) is measured here. A restated row is measured again with its new
                    // state; a size other than the one the pass placed by asks for the frame's discard pass, so the
                    // rerun places it from step 5. A row with a detail body measures its leaf here every pass: its
                    // height is the leaf's and the body's, recorded once the body is shown.
                    let (measured_size, measured_widths) = fresh[place];
                    if layout.auto_widths() && (measured_widths.is_none() || restated) {
                        let widths = Vec2::new(item.measure_in(measure_ui, Proposal::Ideal).x, item.measure_in(measure_ui, Proposal::Min).x);
                        rows::record_measure(&ctx, id, rows::measured_width_id(id, item_hash), widths);
                        if measured_widths.is_some_and(|before| (before - widths).abs().max_elem() > tolerance) {
                            layout_memory::ask_discard(&ctx);
                        }
                        Arc::make_mut(&mut layout).set_width(at, widths.x, widths.y);
                        row = self.screen(&layout, rect, at, offset, rtl);
                    }
                    let measured_size = measured_size.filter(|size| (size.x - row.width()).abs() <= tolerance);
                    if layout.is_auto(at) && (detail.is_some() || measured_size.is_none() || restated) {
                        let size = item.measure_in(measure_ui, Proposal::Width(row.width()));
                        let measured = size.y;
                        #[cfg(feature = "testing")]
                        crate::runtime::measure::count_row_measure(&ctx, rows::measured_id(id, item_hash, height_key));
                        if detail.is_some() {
                            leaf_height = Some(measured);
                        } else {
                            rows::record_measure(&ctx, id, rows::measured_id(id, item_hash, height_key), Vec2::new(row.width(), measured));
                            if measured_size.is_some_and(|before| (before.y - measured).abs() > tolerance) {
                                layout_memory::ask_discard(&ctx);
                            }
                            let fit = rows::fits(&item).then_some(size.x);
                            let refit = rows::keep_fit(&ctx, id, item_hash, fit);
                            if measured != row.height() || refit {
                                let held = Arc::make_mut(&mut layout);
                                held.set_height(at, measured);
                                held.set_fit(at, fit);
                                row = self.screen(&layout, rect, at, offset, rtl);
                            }
                        }
                    }
                    if let Some(column) = &fit {
                        fit_widest = fit_widest.max(cell_width(&ctx, &mut item, measure_ui, column).unwrap_or_default());
                    }
                }
                member_facts.into_iter().for_each(|installed| Env::restore(&ctx, installed));
                let leaf = leaf_height.map_or(row, |height| Rect::from_min_size(row.min, Vec2::new(row.width(), height)));
                // A member has no node of its own: it reports as a sub-node of the collection's.
                let row_node = if member { super::members::shown_item_node(&ctx, id, &key) } else { item_id };
                shown_rows.push(ShownRow::new(key.clone(), row_node, leaf, clip, shown_cells.clone()).with_hover(state.hovered));
                let Some((mut row_ui, installed)) = row_ui else {
                    debug_assert!(tip.is_none() && detail.is_none(), "a member of a collection's run takes no rich tooltip and no detail body");
                    let shown = shown_rows.len() - 1;
                    let body_view = batch.then_some(below_frozen);
                    members.push(Member { at, key, item, row, clip, body_view, flags, position, renaming: state.renaming, openers, shown, look });
                    continue;
                };
                // Read before the row is shown, which takes the item: its toggle cells are keyed under it.
                let row_key = item.common(Internal::new()).automation_key.clone();
                let out = match tip {
                    Some(tip) => item.show_at_with_tip(&mut row_ui, leaf, tip),
                    None => item.show_at(&mut row_ui, leaf),
                };
                if let Some(body) = detail {
                    // The body's stops follow the leaf's: it shows inside the item's scope, under the leaf.
                    let below = Rect::from_min_size(Pos2::new(row.min.x, leaf.max.y), Vec2::new(row.width(), f32::INFINITY));
                    let builder = UiBuilder::new().max_rect(below).layout(child::column_layout(rtl)).scope_id(sub(item_id, "detail"));
                    let mut body_ui = alloc::child(&mut row_ui, builder);
                    body_ui.set_clip_rect(clip);
                    body(&mut body_ui);
                    let total = leaf.height() + body_ui.min_rect().height();
                    rows::record_measure(&ctx, id, rows::measured_id(id, item_hash, height_key), Vec2::new(row.width(), total));
                    if (total - row.height()).abs() > tolerance {
                        Arc::make_mut(&mut layout).set_height(at, total);
                        // The rows after this one were placed by the old height: the frame's discard pass places them by the new one.
                        layout_memory::ask_discard(&ctx);
                    }
                }
                // After the row is shown: its toggle cells have recorded their names by then.
                self.report_toggle_cells(
                    &ctx,
                    (id, item_id, row_key.as_deref()),
                    (at, &key),
                    (shown_cells.as_slice(), clip, cx.core.resolved.enabled),
                    &cx.core.env,
                );
                self.press_label(&key, out.name_rect());
                self.keep_name(comp, &key, out.name_rect());
                self.slow_click_label(&key, out.label_rect());
                let label = out.label_rect().unwrap_or(leaf);
                crate::runtime::keys::redirect_node(&ctx, item_id, id, ITEM_NODE.at(item_hash));
                // The collection reports a menu request for the row, so its node offers the context menu; the row's
                // own shapes leave a secondary press to the collection, which selects the row and asks for its menu.
                crate::runtime::egui::access::offer_context_action(&ctx, item_id);
                if let Some(row) = shown_rows.last_mut() {
                    row.openers = self.item_openers(&row_ui, &ctx, id, cx.core.resolved.enabled, openers);
                }
                self.report_item_output(&ctx, id, &key, out);
                if state.renaming {
                    self.rename_row(comp, &mut row_ui, (&ctx, id, rtl), (at, &key), label);
                }
                Env::restore(&ctx, installed);
                drop(row_ui);
                pass.finish(&ctx, item_id);
            }
            if let Some((mut members_ui, installed)) = members_ui {
                let base = (&ctx, id, rtl);
                self.show_members(comp, &mut members_ui, cx, (base, &base_env), members, &mut shown_rows);
                Env::restore(&ctx, installed);
            }
            // After the rows, so its stops follow theirs.
            let tail_top = rows_rect.min.y + (layout.content_size().y.max(empty_height) - offset.y) as f32;
            tail_asked = self.place_tail_body(comp, ui, (&ctx, id, node, rtl), &base_env, (tail_area, tail_top, clip), (peek, tolerance));
            crate::primitives::sensing::place_body_parts(ui, id, true);
            comp.paint_body_over(&mut crate::contract::run::paint_ui(ui, env, &*cx.core, cx.style, C::ROLE), &*cx);
        };
        let body_layer = transform.map(|transform| {
            let layer = areas::body_layer(parent, id);
            let tf = areas::body_transform(rect.min, transform.scale, transform.offset);
            crate::primitives::sensing::set_layer(&ctx, ArenaId::new(id), layer);
            areas::BodyLayer { parent, layer, transform: tf, at: rect.min, clip, forward: Some(forward) }
        });
        // The rows are built from this one call, in the body layer or in `ui`.
        let mut place_rows = Some(place_rows);
        // A body layer's `Ui` is no descendant of `ui`, so what the body paints finds the env there by an install.
        let in_layer = body_layer.is_some();
        areas::show_in_body_layer(&ctx, ui, body_layer, &mut |ui| {
            if let Some(place) = place_rows.take() {
                let installed = in_layer.then(|| Env::install_for(ui, env.clone()));
                place(ui);
                if let Some(installed) = installed {
                    Env::restore(&ctx, installed);
                }
            }
        });
        if let Some(asked) = tail_asked {
            cx.core.memory.keep_session(sub(id, "tail_reveal"), TailReveal(Some(asked)));
            crate::runtime::egui::repaint::request(&ctx);
        }
        if self.header.fit.is_some() {
            self.header.apply_fit(ui, &cx.core.env, fit_widest);
            self.take_column_events();
        }
        self.paint_marquee(ui, env, &layout, (rect, offset, rtl));
        // The rows of a window are as high as what they say, as in a document.
        focus::register_row_groups(&ctx, id, (rtl, self.window.is_some()), row_groups);
        self.shown = shown_rows;
        cx.core.grid = crate::contract::GridPlace::grid(len, columns.len());
        cx.core.body_document = comp.body_is_document();
        self.take_extent(comp, &ctx, id, &layout);
        if self.source.is_empty() {
            self.content.y = self.content.y.max(empty_height + f64::from(Self::tail_height(comp, &ctx, id)));
        }
        if self.scrolls && self.window.is_none() && !ui.is_sizing_pass() && !crate::runtime::measure::active(&ctx) {
            self.follow_anchor(comp, (&ctx, id), &layout, (rect, rtl));
        }
        // The renamed item left the source (removed, renamed or hidden by the app, or folded away): its editor is gone, so the
        // rename ends rather than waiting for the item to return and open the old draft again. An item that stays in the
        // source inside a closed group has no editor either, so its rename ends the same way, restoring the item's name.
        if let Some(key) = self.renaming.key.clone()
            && !self.ended_rename
            && !ui.is_sizing_pass()
            && !crate::runtime::measure::active(&ctx)
            && self.index_of(&key).is_none_or(|at| !layout.shown(at))
        {
            // The name `rename_row` opened the editor over, for an item still in the source.
            let name = match self.index_of(&key) {
                Some(at) => self.rename_name(comp, at).unwrap_or_default(),
                None => self.renaming.draft.clone(),
            };
            let before = Rename { key, name };
            self.events.push(CollectionEvent::Rename(EditEvent::cancel(self.renaming.gesture, CancelReason::Removed, Some(Mixed::Same(before)))));
            self.ended_rename = true;
        }
        if self.renaming.key.is_some() && self.renaming.held && !self.ended_rename && comp.items().rename_plain_enter {
            // Held, the chords reach neither the field nor a command of the app, whose run would commit the open name. A
            // hold lasts through the next frame's input, so a rename that ended in this pass takes none, and a rename
            // whose editor never held the focus (`Collection::rename_editor` gives none) holds none.
            // Off macOS `CMD` is the Ctrl key; the Control key of macOS still commits.
            for mods in [craft_keymap::Mods::SHIFT, craft_keymap::Mods::CMD] {
                keys::capture(&ctx, id, Chord::new(mods, craft_keymap::Key::Enter));
            }
        }
        self.continue_tab_rename(comp, (&ctx, id), &layout);
        self.settle_rename(&ctx, id);
        if (focused || lead_child.is_some())
            && let Some(at) = lead.as_ref().and_then(|key| self.index_of(key))
        {
            // A row of a window has no node while it waits for a font: the list has the focus until it is there.
            let waits = self.window.is_some() && layout.rect(at, offset).height() <= 0.0;
            let node = if waits { id } else { self.lead_node((&ctx, id), at, lead_is_member, (lead_child, sheet)) };
            access::set_focus(&ctx, node);
        }
        if self.source.is_empty() {
            let mut open = true;
            // Over a body below it, the empty state takes its own height and scrolls with that body.
            let area = if comp.has_tail_body() {
                Rect::from_min_size(Pos2::new(rect.min.x, rect.min.y - offset.y as f32), Vec2::new(rect.width(), empty_height as f32))
            } else {
                rect
            };
            let builder = UiBuilder::new().max_rect(area).layout(child::column_layout(rtl)).scope_id(sub(id, "empty"));
            let mut empty_ui = alloc::child(ui, builder);
            empty_ui.set_clip_rect(rect.intersect(ui.clip_rect()));
            let installed = Env::install_for(&empty_ui, env.derive(|scoped| scoped.extend_values(values)));
            let resolved = cx.core.resolved;
            let mut bcx = BodyCx::new(sub(id, "body"), view, resolved, area, &mut *cx.core.memory, &mut open, None, None, id);
            comp.empty(&mut empty_ui, &mut bcx);
            Env::restore(&ctx, installed);
        }
        self.header.paint_grips(ui, cx, env, rtl);
        let frame = RowsFrame {
            rect,
            width: self.content.x as f32,
            offset: ScrollPos { x: self.offset_x, y: self.offset },
            range: (self.min_offset(rect.height()), self.max_offset(rect.height())),
            span: self.bar_span((self.min_offset(rect.height()), self.max_offset(rect.height())), rect.height()),
            bar: self.shows_bar(rect),
            horizontal_bar: self.horizontal_bar,
            docked: comp.items().docked_bar,
            zooms: self.bar_zooms,
            rtl,
            surface: own,
        };
        if self.scrolls {
            paint_scroll_bar(ui, env, cx.core, &self.scroll_look(), &frame);
        }
        if let Some(installed) = installed_kept {
            Env::restore(&ctx, installed);
        }
        self.layout = Some(layout);
    }

    #[inline(never)]
    fn settle(&mut self, comp: &mut C, cx: &mut Cx<'_, C>) {
        let id = cx.core.id;
        lazy::keep_area(&cx.core.ctx, id);
        self.settle_reveal(cx);
        let view = self.rows_rect(cx).height();
        // The binding of rows aligned to their end takes the distance from the end; one the pass never placed stays.
        // Only a bound offset is held from the end, so the session memory keeps the offset itself.
        let (y, y_at_read) = match self.from_end_at_read {
            Some(read) => {
                let distance = self.from_end.unwrap_or_else(|| self.max_offset(view) - self.offset);
                (if (distance - read).abs() < SETTLED_SLACK { read } else { distance }, read)
            }
            // The window is kept by the collection.
            None if self.window.is_some() => (self.offset_at_read, self.offset_at_read),
            None => (self.offset, self.offset_at_read),
        };
        if self.scrolls && (y != y_at_read || self.offset_x != self.offset_x_at_read || self.anchor != self.anchor_at_read) {
            let before = ScrollPos { x: self.offset_x_at_read, y: y_at_read };
            let after = Scrolled { y, x: self.offset_x, anchor: self.anchor };
            write_scroll(cx.core, comp.scroll().filter(|_| self.window.is_none()), before, after);
        }
        if !cx.core.memory.is_peek() && !crate::runtime::measure::active(&cx.core.ctx) {
            let lane = bar_look(&self.scroll_look(), comp.items().docked_bar).lane();
            let rows = self.rows_rect(cx);
            let acted_on = self.row_acted_on(cx, rows, self.clear_of_bar(rows, lane, cx.core.env.direction().is_rtl()));
            self.page_for_widget(cx.core, rows);
            self.keep_window(comp, &cx.core.ctx, acted_on);
        }
        // An end-anchored collection follows its end until the user leaves it, and again once they come back to it.
        if self.end_anchor || self.end_align {
            let end = self.max_offset(view);
            let left = self.end_anchor && !self.follows_end && self.offset < end - AT_END;
            // Only a bound distance from the end reads where the end was.
            let end = self.from_end_at_read.map(|_| end);
            cx.core.memory.keep_session(sub(id, "left_end"), LeftEnd { left, end });
        }
        cx.core.memory.keep_session(sub(id, "lead"), self.lead.clone());
        cx.core.memory.shown::<LastLayout<C::ItemLayout>>(sub(id, "item_layout")).0 = self.across.as_ref().or(self.layout.as_ref()).cloned();
        let requests = std::mem::take(&mut cx.core.column_requests);
        if !requests.is_empty() {
            self.header.apply_requests(&cx.core.ctx, requests, cx.core.flow.is_rtl());
            self.take_column_events();
        }
        if let Some(before) = self.column_layout_at_read.take()
            && *self.header.layout() != before
            && let Some(mut bind) = comp.column_layout()
        {
            let (label, doc_key) = (cx.core.label_arc(), cx.core.resolved.doc_key);
            bind.apply(&EditEvent::set(Mixed::Same(before), self.header.layout().clone(), label, doc_key));
        }
        cx.core.memory.keep_session(sub(id, "columns"), self.header.persist());
        // The menu a request of this pass asks for opens after the collection shows, so it counts as open in this
        // pass; an older request goes once no menu hung from the collection is open.
        let asked = self.events.iter().any(|event| matches!(event, CollectionEvent::ContextMenu(_)));
        if !asked && !crate::contract::overlay::container_open::opened_from(&cx.core.ctx, id) {
            self.drags.menu = None;
        }
        let (names, slot) = (std::mem::take(&mut self.drags.names), sub(id, "names"));
        if !names.is_empty() || cx.core.memory.recall_with(slot, |kept: Option<&PaintedNames<C::Key>>| kept.is_some()) {
            cx.core.memory.shown::<PaintedNames<C::Key>>(slot).0 = names;
        }
        cx.core.memory.keep_session(sub(id, "drags"), self.drags.clone());
        self.header.report(&cx.core.ctx, id, cx.core);
        cx.core.memory.keep_session(sub(id, "rename"), self.renaming.clone());
        cx.core.collection_selection = Some(Box::new(self.selection.clone()));
        cx.core.collection_events = Some(Box::new(ItemsOut {
            events: std::mem::take(&mut self.events),
            shown: std::mem::take(&mut self.shown),
            activation_clicks: self.activation_clicks,
            pending_drop: self.drags.pending.clone(),
            hovered: self.hovered.take(),
            menu: self.drags.menu.clone().filter(|request| self.index_of(&request.key).is_some()),
            auto_scrolling: cx.core.memory.recall_session::<MiddleScroll>(sub(id, "middle")).active(),
        }));
        cx.core.visible_rows = self.visible.clone();
        cx.core.gestures = Gestures::of(comp.items());
    }
}

/// A reset-on-open starts an unbound list at its leading origin, even if its previous opening left it following the
/// end. The regular settlement path records that it left the end; later scrolling back to the end resumes following.
fn should_follow_end(end_anchor: bool, reset_scroll_on_open: bool, from_end: Option<f64>, left: bool) -> bool {
    end_anchor && !reset_scroll_on_open && from_end.map_or(!left, |distance| distance <= AT_END)
}

impl<C: Collection> ItemsHooks<'_, '_, C> {
    /// The body below the rows (`Collection::show_tail_body`), when the collection has one: from `top` down, across
    /// `area`, the rows' rect clear of the scroll bar, clipped to `clip`. Its height is recorded for step 5, and a
    /// height other than the one the collection was sized and scrolled by asks for the frame's discard pass. Returns the
    /// span a control in the body asked the collection to show, top and bottom down from the body's top; a sizing pass
    /// (`peek`) keeps nothing, so it leaves the body's reveals queued and returns none.
    fn place_tail_body(
        &self,
        comp: &mut C,
        ui: &mut Ui,
        (ctx, id, node, rtl): (&Context, Id, bool, bool),
        base_env: &Env,
        (area, top, clip): (Rect, f32, Rect),
        (peek, tolerance): (bool, f32),
    ) -> Option<super::TailSpan> {
        if self.window.is_some() || !comp.has_tail_body() {
            return None;
        }
        let below = Rect::from_min_size(Pos2::new(area.min.x, top), Vec2::new(area.width(), f32::INFINITY));
        let builder = UiBuilder::new().max_rect(below).layout(child::column_layout(rtl)).scope_id(sub(id, "tail"));
        let builder = if node { access::with_parent(builder, id) } else { builder };
        let mut tail_ui = alloc::child(ui, builder);
        tail_ui.set_clip_rect(clip);
        let installed = Env::install_for(&tail_ui, base_env.derive_local(|_| {}));
        let before = Self::tail_height(comp, ctx, id);
        // The reveals the body's controls ask of the collection, their scroll owner, are placed by the next pass as a
        // span of the body (`Revealing::Tail`): the rows that scroll in above it are measured first, so their heights do
        // not push it back out of view.
        let queued = (!peek).then(|| crate::contract::steps::rect_reveal_count(ctx, id));
        comp.show_tail_body(&mut tail_ui);
        let asked = queued
            .and_then(|queued| crate::contract::steps::take_rect_reveals_from(ctx, id, queued).pop())
            .map(|AskedRect { rect, asked }| super::TailSpan { top: rect.min.y - below.min.y, bottom: rect.max.y - below.min.y, asked });
        let height = tail_ui.min_rect().height();
        Env::restore(ctx, installed);
        rows::record_measure(ctx, id, super::measure::tail_id(id), Vec2::new(below.width(), height));
        if (height - before).abs() > tolerance {
            // The collection was sized and scrolled by the old height.
            layout_memory::ask_discard(ctx);
        }
        asked
    }

    /// A drag of an end of the scroll bar's thumb zooms the rows (`CollectionProps::bar_zooms`): reports how much taller
    /// than at the press they are to be, and gives the offset that keeps the edge of the view at the thumb's other end
    /// on the rows it was on. What the rows grew to is read from them, as the app keeps their heights within bounds.
    /// `scrolled` is the offset this pass's other scrolling gives.
    fn bar_zoom(&mut self, core: &mut CxCore<'_>, rect: Rect, scrolled: f64) -> Option<f64> {
        if !self.bar_zooms {
            return None;
        }
        let view = f64::from(rect.height());
        let (least, most) = (self.min_offset(rect.height()), self.max_offset(rect.height()));
        let extent = most - least + view;
        let held = [(true, THUMB_START), (false, THUMB_END)].into_iter().find_map(|(at_start, index)| {
            Some((at_start, core.part_if_declared(SCROLL.at(index))?.press)).filter(|(_, press)| press.phase.is_press())
        });
        let Some((at_start, press)) = held else { return self.settle_zoom(core, rect.height(), scrolled) };
        let quiet = core.memory.is_peek() || crate::runtime::measure::active(&core.ctx);
        let id = core.id;
        if press.phase.start().is_some_and(|start| start.button != PointerButton::Primary) {
            return None;
        }
        let slot = core.memory.press::<HeldZoom>(id);
        if matches!(press.phase, PressPhase::Down { .. }) {
            let edge = if at_start { self.offset + view } else { self.offset };
            *slot = Some(HeldZoom { extent, edge: self.zoom_edge(edge, rect.size()), at_start, offset: self.offset, from_end: 0.0, ended: None });
        }
        let held = slot.clone()?;
        // The app puts the heights the drag ended with in place after this pass.
        let ends = matches!(press.phase, PressPhase::Release { .. } | PressPhase::Cancel { .. });
        // The thumb's end follows the pointer, so the view is to show that much less of the rows.
        let factor = |from: Pos2, to: Pos2| {
            let inward = f64::from(if at_start { to.y - from.y } else { from.y - to.y });
            let shown = view - inward * held.extent / view.max(1.0);
            (view / shown.max(1.0)) as f32
        };
        let event = match press.phase {
            PressPhase::DragStart { start, pos, .. } | PressPhase::Drag { start, pos, .. } => Some(BarZoom::Update(factor(start.origin, pos))),
            PressPhase::Release { start, pos, click: false, .. } => Some(BarZoom::Commit(factor(start.origin, pos))),
            PressPhase::Cancel { .. } => Some(BarZoom::Cancel),
            _ => None,
        };
        if let Some(event) = event.filter(|_| !quiet) {
            self.events.push(CollectionEvent::BarZoom(event));
        }
        let (offset, from_end) = self.zoomed_offset(&held, rect.height());
        let ended = ends.then(|| frame_nr(&core.ctx));
        *core.memory.press::<HeldZoom>(id) = Some(HeldZoom { offset, from_end, ended, ..held });
        Some(offset)
    }

    /// The offset of the rows in the frame after a zoom of the bar ended, whose rows have the heights it ended with: the
    /// held edge stays on its row through them too. None once that frame is over or anything else scrolled the rows.
    fn settle_zoom(&mut self, core: &mut CxCore<'_>, view: f32, scrolled: f64) -> Option<f64> {
        let (id, frame) = (core.id, frame_nr(&core.ctx));
        let slot = core.memory.press::<HeldZoom>(id);
        let held = slot.take()?;
        let settles = held.ended.is_some_and(|ended| frame <= ended + 1);
        // A bound pane keeps its offset from its start or from its end, which the new heights move; maybe in whole
        // points.
        let (least, most) = (self.min_offset(view), self.max_offset(view));
        let near = |offset: f64| (offset.clamp(least, most) - self.offset).abs() < 1.0;
        let stays = scrolled == self.offset && (near(held.offset) || near(most - held.from_end));
        if !settles || !stays {
            return None;
        }
        let (offset, from_end) = self.zoomed_offset(&held, view);
        *slot = Some(HeldZoom { offset, from_end, ..held });
        Some(offset)
    }

    /// The offset that keeps the edge a zoom holds where it was in a view `view` high, and how far that is from the
    /// end. A pane at its end leaves it for that.
    fn zoomed_offset(&self, held: &HeldZoom, view: f32) -> (f64, f64) {
        let edge = self.zoom_edge_at(held.edge);
        let (least, most) = (self.min_offset(view), self.max_offset(view));
        let offset = if held.at_start { edge - f64::from(view) } else { edge }.clamp(least, most);
        (offset, most - offset)
    }

    /// What lies at `edge` of the rows' coordinates, in a view of `size`.
    fn zoom_edge(&self, edge: f64, size: Vec2) -> ZoomEdge {
        let lead = f64::from(self.lead_room);
        if edge < 0.0 {
            return if lead > 0.0 { ZoomEdge::Lead(-edge / lead) } else { ZoomEdge::Before(-edge) };
        }
        let row = self.layout.as_ref().and_then(|layout| {
            let mut near = Vec::new();
            layout.visible(ScrollPos { x: 0.0, y: edge }, size, &mut near);
            // Where two rows meet, the edge is on the second.
            let mut spans = near.into_iter().filter(|&at| layout.shown(at)).map(|at| (at, layout.rect(at, ScrollPos::default()).y_range()));
            spans.rfind(|(_, span)| f64::from(span.min) <= edge && edge <= f64::from(span.max) && span.span() > 0.0)
        });
        match row {
            Some((at, span)) => ZoomEdge::Row(at, (edge - f64::from(span.min)) / f64::from(span.span())),
            None => ZoomEdge::After(edge - self.content.y),
        }
    }

    /// Where `edge` lies in the rows' coordinates now.
    fn zoom_edge_at(&self, edge: ZoomEdge) -> f64 {
        match edge {
            ZoomEdge::Lead(share) => -share * f64::from(self.lead_room),
            ZoomEdge::Before(by) => -by,
            ZoomEdge::Row(at, share) => self.layout.as_ref().filter(|layout| at < self.source.len() && layout.shown(at)).map_or(0.0, |layout| {
                let span = layout.rect(at, ScrollPos::default()).y_range();
                f64::from(span.min) + share * f64::from(span.span())
            }),
            ZoomEdge::After(by) => self.content.y + by,
        }
    }

    /// After the rows of the real run were built in the rows rect `rect`, at the offset the run read: the anchor rule
    /// (`lazy::follow`) moves the offset by how far a change of the heights of rows before the anchor's row moved it,
    /// and the pass runs again. A bound offset is the app's and keeps no anchor.
    ///
    /// A zoom the collection takes in this pass names its own anchor once the anchor an earlier pass named is in place:
    /// the row under `Collection::zoom_anchor`'s point, at its place in this pass's layout, the one the zoom changes
    /// from. `settle` keeps it with the offset and the next pass, laid out at the new zoom, puts that row back where it
    /// is now. While a zoom runs over several passes, the row that pass shifts back keeps its anchor.
    fn follow_anchor(&mut self, comp: &mut C, (ctx, id): (&Context, Id), layout: &C::ItemLayout, (rect, rtl): (Rect, bool)) {
        if comp.scroll().is_some() {
            self.anchor = None;
            return;
        }
        let view = rect.size();
        let offset = ScrollPos { x: self.offset_x, y: self.offset };
        let source = &*self.source;
        let named = self.anchor.map(|anchor| anchor.child);
        let mut placed = lazy::Placed::named(named, None, (false, true));
        // Frozen rows and section rows can stay put while the rows scroll: only a row that scrolls names the position.
        let first = layout.first_navigable();
        let scrolling = |at: usize| at >= first && layout.shown(at) && !source.section_stop(at);
        // The zoom event the read step reported in this pass, the only place the pass keeps its point.
        let wheel = self.events.iter().rev().find_map(|event| match event {
            CollectionEvent::Zoom { about, .. } => Some(*about),
            _ => None,
        });
        let zoom_at = comp.zoom_anchor(wheel);
        for at in self.visible.clone().filter(|&at| scrolling(at)) {
            let row = layout.rect(at, offset);
            let item = super::members::item_id(ctx, id, &self.source.key(at));
            placed.note(item, Vec2::new(0.0, row.min.y), row.size());
        }
        // A zoom reflows the rows, so the anchor's row may lie outside the rows this pass built: the layout still
        // knows where it is.
        if let (Some(child), None) = (named, placed.anchor) {
            let away = (0..source.len()).filter(|&at| scrolling(at)).find(|&at| super::members::item_id(ctx, id, &source.key(at)) == child);
            if let Some(at) = away {
                let row = layout.rect(at, offset);
                placed.note(child, Vec2::new(0.0, row.min.y), row.size());
            }
        }
        let moved = Vec2::new(0.0, (self.offset - self.offset_at_read) as f32);
        let room = (Vec2::new(0.0, (self.offset - self.min_offset(view.y)) as f32), Vec2::new(0.0, (self.max_offset(view.y) - self.offset) as f32));
        // The anchor an earlier pass named is followed first: egui spreads one wheel notch's zoom over the passes of
        // several frames, and each of them lays the rows out at the zoom the pass before it stepped to.
        if let Some(shift) = lazy::follow(&mut self.anchor, &placed, moved, view, room, (false, true)) {
            self.offset += f64::from(shift.y);
            log::debug!(target: crate::runtime::egui::sizing::RERUN_LOG, "collection {id:?} keeps its anchor row in place by {shift:?}");
            crate::runtime::egui::sizing::request_discard(ctx, crate::runtime::egui::sizing::Rerun::Layout);
            return;
        }
        // With the earlier anchor in place, a zoom in this pass names the row under its point, at its place in this
        // pass's layout.
        if let Some(point) = zoom_at {
            let point = self.xf.map_or(point, |map| map.to_layer(point));
            let under = self.visible.clone().filter(|&at| scrolling(at)).find(|&at| self.screen(layout, rect, at, offset, rtl).contains(point));
            if let Some(at) = under {
                let child = super::members::item_id(ctx, id, &source.key(at));
                self.anchor = Some(lazy::Anchor { child, at: Vec2::new(0.0, layout.rect(at, offset).min.y), edge: false });
            }
        }
    }
}

/// The latch's mark over the rows in `rect`, at the place the middle press latched; nothing while no latch is held.
fn middle_mark(ui: &Ui, env: &Env, scroll: &MiddleScroll, rect: Rect) {
    if let Some(anchor) = scroll.anchor() {
        let mark = AutoScrollMark::shapes(&auto_scroll_mark_look(&env.tokens), anchor);
        ui.painter().with_clip_rect(rect.intersect(ui.clip_rect())).extend(mark);
    }
}

/// The span of the body below the rows a control in it asked the collection to show: kept from the pass that showed the
/// body to the next one, which places it (`Revealing::Tail`).
#[derive(Clone, Copy, Default)]
struct TailReveal(Option<super::TailSpan>);

impl Resting for TailReveal {
    fn at_rest(&self) -> bool {
        self.0.is_none()
    }
}

/// The env an item row shows under: the rows' env `base` with the row's item, its row group `row`, its item facts and,
/// for rows that scroll in the collection, the height `covered` that the frozen rows cover at the top of their view.
fn row_env(base: &Env, row: Id, facts: ItemFacts, covered: Option<f32>) -> Env {
    base.derive_local(|scoped| {
        if let (Some(owner), Some(covered)) = (&mut scoped.scroll_owner, covered) {
            owner.covered = covered;
        }
        scoped.item = Some(facts.item);
        scoped.row = Some(row);
        scoped.item_facts = Some(Arc::new(facts));
        scoped.sweep_group = None;
    })
}

/// What a collection's wheel taker is made from in its sense step.
struct RowsWheel {
    /// The collection senses the wheel itself (a tab strip stepping its tabs).
    own: bool,
    /// The rows scroll and no view around the collection takes the wheel over them.
    scrolls: bool,
    notch: craft_behavior::WheelNotch,
    overflow: Axis,
    /// The width of the rows' content.
    width: f32,
    offset: ScrollPos,
    /// The rows' rect, below the header row.
    rows: Rect,
    /// The largest offset along y.
    max_y: f64,
    /// The collection takes the zoom chord of the wheel (`Collection::zooms`).
    zooms: bool,
}

/// Registers the wheel taker of a collection that senses `sense`: one in its own notches when the wheel is its own,
/// else one over the whole collection, header row and frame included, while its rows scroll.
fn register_wheel(core: &CxCore<'_>, sense: Sense, rows: &RowsWheel) {
    if rows.own {
        // A collection that takes the wheel itself reads it in its own notches, in place of the rows' scroll.
        if core.resolved.enabled
            && let Some(taker) = WheelTaker::for_sense(core.id, core.rect, sense)
        {
            wheel::register(&core.ctx, taker.notch(rows.notch).gated(taker.gated || core.env.wheel() == WheelScope::Gated), Some(core.clip));
        }
    } else if rows.scrolls {
        // The wheel over the header scrolls the rows (Shift sideways).
        let view = rows.rows;
        let (vertical, horizontal) = (rows.overflow == Axis::Y, rows.width > view.width());
        let max_x = (rows.width - view.width()).max(0.0);
        let before = Vec2::new(rows.offset.x as f32, rows.offset.y as f32);
        // Rounded once: far down a long list the `f32` offset and end say another distance, or none, between them.
        let after = Vec2::new(max_x - before.x, (rows.max_y - rows.offset.y) as f32);
        wheel::register(
            &core.ctx,
            WheelTaker::new(core.id, core.rect)
                .notch(rows.notch)
                .vertical((vertical && rows.max_y as f32 > 0.0) || horizontal)
                .horizontal(horizontal)
                .scrolls(true)
                .gated(core.env.wheel() == WheelScope::Gated)
                .room(WheelRoom::new(before, after))
                .zoom(rows.zooms),
            Some(core.clip),
        );
    }
}

/// Where the rows of a collection show at the end of its content step: what its scroll bar and fades are painted from.
struct RowsFrame {
    /// The rows' rect.
    rect: Rect,
    /// The width of the rows' content.
    width: f32,
    /// The scroll offset the rows end the pass at.
    offset: ScrollPos,
    /// The least and the most the rows' offset along y can be (`min_offset`, `max_offset`).
    range: (f64, f64),
    /// What the scroll bar shows of them (`ItemsHooks::bar_span`).
    span: ScrollSpan,
    /// The scroll bar shows (`ItemsHooks::shows_bar`).
    bar: bool,
    horizontal_bar: f32,
    /// The bar is docked (`CollectionProps::docked_bar`).
    docked: bool,
    /// The ends of the bar's thumb zoom the rows (`CollectionProps::bar_zooms`).
    zooms: bool,
    rtl: bool,
    /// The surface the collection paints, else the one it sits on.
    surface: Option<SurfaceKind>,
}

/// The rows at the press of an end of a bar that zooms them (`ItemsHooks::bar_zoom`).
#[derive(Clone, Default)]
struct HeldZoom {
    /// How tall the scroll range's content was.
    extent: f64,
    /// What lay at the edge of the view that stays where it is.
    edge: ZoomEdge,
    /// That is the view's end, as the thumb's start is dragged.
    at_start: bool,
    /// The rows' offset it gave last, and how far that was from the end.
    offset: f64,
    from_end: f64,
    /// The frame the press ended in.
    ended: Option<u64>,
}

/// The number of the frame under way in the viewport being shown.
fn frame_nr(ctx: &Context) -> u64 {
    pass::frame_nr(ctx, pass::current_viewport(ctx))
}

/// A place among the rows that stays on what it is on as they grow.
#[derive(Clone, Copy)]
enum ZoomEdge {
    /// This share of the lead room before the first row.
    Lead(f64),
    /// This far before the first row.
    Before(f64),
    /// In this row, this share of its height down.
    Row(usize, f64),
    /// This far after the last row.
    After(f64),
}

impl Default for ZoomEdge {
    fn default() -> Self {
        ZoomEdge::Before(0.0)
    }
}

/// `span` of a collection's scroll bar, whose thumb's ends are dragged too when it `zooms` the rows.
fn zoomable(span: ScrollSpan, zooms: bool) -> ScrollSpan {
    let length = span.content.end - span.content.start;
    if zooms { span.resize_ends(0.0..=length) } else { span }
}

/// The parts pass and paint pass use the same bounds. The vertical bar ends above this lane.
fn horizontal_scroll(view: Rect, height: f32, width: f32, offset: f64) -> (Rect, ScrollSpan) {
    let track = Rect::from_min_size(view.left_bottom(), Vec2::new(view.width(), height));
    let start = offset.clamp(0.0, f64::from((width - view.width()).max(0.0)));
    (track, ScrollSpan::new(0.0..f64::from(width), start..start + f64::from(view.width())))
}

/// A collection's scroll bar among `looks`, `docked` or floating.
fn bar_look(looks: &ScrollStyle, docked: bool) -> Cow<'_, ScrollBarLook> {
    if docked { looks.zooming(ScrollBarKind::Docked) } else { Cow::Borrowed(&looks.floating) }
}

/// The scroll fades of a collection whose rows scroll, its scroll bar while the rows run past their rect, and the
/// middle-button latch's mark.
fn paint_scroll_bar(ui: &Ui, env: &Env, core: &mut CxCore<'_>, looks: &ScrollStyle, frame: &RowsFrame) {
    let &RowsFrame { rect, width, offset, range: (least, most), rtl, .. } = frame;
    let look = bar_look(looks, frame.docked);
    // The rows blend into the surface they sit on.
    let background = surface_style(&env.tokens, SurfaceKind::under(frame.surface, env.surface)).fill;
    let mut hidden = HiddenContent::new(Vec2::new(width, 0.0), Vec2::new(rect.width(), 0.0), Vec2::new(offset.x as f32, 0.0), rtl);
    // Each side from the end of the range it leaves, before it narrows: at that end it is exactly nothing, where the
    // rounded extent and offset could leave a sliver that marks the edge.
    (hidden.top, hidden.bottom) = ((offset.y - least).max(0.0) as f32, (most - offset.y).max(0.0) as f32);
    ui.painter().extend(ScrollBar::edges(rect, hidden, background, &looks.rows_fade));
    if frame.horizontal_bar > 0.0 {
        let look = bar_look(looks, true);
        let (track, span) = horizontal_scroll(rect, frame.horizontal_bar, width, offset.x);
        let state = core.scroll_bar_state(SCROLL_X);
        ui.painter().extend(ScrollBar::shapes(&look, track, Axis::X, rtl, &span, &state));
    }
    if frame.bar {
        let track = bar_track(rect, look.lane(), rtl);
        let state = core.scroll_bar_state(SCROLL);
        ui.painter().extend(ScrollBar::shapes(&look, track, Axis::Y, rtl, &zoomable(frame.span.clone(), frame.zooms), &state));
    }
    let id = core.id;
    middle_mark(ui, env, &core.memory.recall_session::<MiddleScroll>(sub(id, "middle")), rect);
}

/// Middle-button auto-scroll (`MiddleButton::AutoScroll`) on the rows' offset `offset`, once per pass of the real run.
/// The collection's own middle press latches it (the arena gave the press to the collection, so a layer over the rows
/// keeps its own); while latched, any middle press ends it, as do Escape, the window losing focus and a wheel notch.
/// The press itself picks no row (`press_step`). A rerun pass of a frame carries none of the frame's presses, releases,
/// keys or wheel (`runtime/pointer.rs`, `PointerFrame`) and its elapsed time is 0 (`frame::facts`), so it steps no time
/// and counts no held pass: the offset moves once per frame. The latch, the gesture state of one press, lives in the
/// collection's session memory beside `Drags`. Returns whether the latch swallowed this pass's press.
fn middle_scroll(core: &mut CxCore<'_>, props: &CollectionProps, offset: &mut f64) -> bool {
    if props.middle_button != MiddleButton::AutoScroll {
        return false;
    }
    let (ctx, id) = (core.ctx.clone(), core.id);
    if core.memory.is_peek() || crate::runtime::measure::active(&ctx) {
        return false;
    }
    let frame = crate::runtime::pointer::frame(&ctx);
    let own_press = match core.press.phase {
        PressPhase::Down { start, .. } if start.button == PointerButton::Middle => Some(start.origin),
        _ => None,
    };
    // A middle press moves no focus, so a claim of the collection's own would miss Escape: the latch captures it as a
    // mode does (`keys::capture`), whichever component has focus.
    let escape = Chord::plain(craft_keymap::Key::Escape);
    let escaped = keys::take_claimed(&ctx, id, escape);
    let blurred = crate::runtime::pointer::with_pass_pointer(&ctx, |pointer| {
        pointer.focus_lost || pointer.events.iter().any(|event| matches!(event, craft_behavior::PointerEvent::Gone))
    });
    let wheeled = frame.scroll != Vec2::ZERO || frame.zoom != 1.0;
    let phase = core.press.phase;
    let scroll = core.memory.resting_session::<MiddleScroll>(sub(id, "middle"));
    let swallowed = scroll.swallows(phase);
    if scroll.active() && (escaped || blurred || wheeled) {
        scroll.cancel();
    } else if scroll.active() && !swallowed {
        if let Some(press) = frame.press.filter(|press| press.button == PointerButton::Middle) {
            scroll.press(press.origin, own_press.is_some());
        }
    } else if !swallowed && let Some(at) = own_press {
        scroll.press(at, true);
    }
    if scroll.active() && frame.release == Some(PointerButton::Middle) {
        scroll.release();
    }
    if !scroll.active() {
        return swallowed;
    }
    let dt = crate::runtime::frame::facts(&ctx).elapsed.clamp(0.0, 0.1);
    let held = frame.buttons.contains(Buttons::MIDDLE);
    let by = frame.pos.map_or(Vec2::ZERO, |pointer| scroll.step(pointer, held, dt, props.invert_middle));
    // `step` is negative with the pointer below the latch, as the wheel's share is: the rows scroll toward the end.
    *offset -= f64::from(by.y);
    keys::capture(&ctx, id, escape);
    crate::runtime::egui::repaint::request(&ctx);
    swallowed
}

impl<C: Collection> ItemsHooks<'_, '_, C> {
    /// Goes on renaming after a Shift+Enter commit: the field `field` keeps the focus and holds the applied name `name`,
    /// selected as when the rename opened, so typing replaces it, and the next commit is its own undo step. That step
    /// begins at the first change of the name (`begin_continued`).
    fn continue_rename(&mut self, ctx: &Context, field: Id, name: String) {
        crate::contract::text::arrive_again(ctx, field);
        self.renaming.original = Some(name.clone());
        self.renaming.draft = name;
        self.renaming.focused = false;
        self.renaming.proposed = false;
        self.renaming.gesture = crate::runtime::edit::next_gesture_id(ctx);
        self.renaming.unbegun = true;
        self.refocus = false;
    }

    /// Reports the begin of the rename of `key` that goes on after a Shift+Enter commit, once its name is no longer the
    /// applied one: the name `accepted` that the editor reports in this pass, else the draft.
    fn begin_continued(&mut self, key: &C::Key, accepted: Option<&str>) {
        let renaming = &mut self.renaming;
        if !renaming.unbegun || renaming.original.as_deref() == Some(accepted.unwrap_or(&renaming.draft)) {
            return;
        }
        renaming.unbegun = false;
        let before = Rename { key: key.clone(), name: renaming.original.clone().unwrap_or_default() };
        let begin = EditEvent::begin(renaming.gesture, Mixed::Same(before), Arc::clone(&renaming.label), None);
        self.events.push(CollectionEvent::Rename(begin));
    }

    /// A rename left by Tab continues on the next renamable row that is shown, past the rows of a closed group; past
    /// the last one focus returns to the collection. Where the collection says what Tab does at its items
    /// (`Collection::rename_tab`), the next pass selects the item it stops at.
    fn continue_tab_rename(&mut self, comp: &C, (ctx, id): (&Context, Id), layout: &C::ItemLayout) {
        let Some((at, forward)) = self.tab_rename.take() else { return };
        // Asked at the row left, which the collection answers as it does every other one.
        if comp.rename_tab(&self.source.key(at)).is_some() {
            let stop = |row: &usize| self.rename_tab_at(comp, layout, *row);
            let next = if forward {
                (at + 1..self.source.len()).find(|row| stop(row).is_some())
            } else {
                let ends = || (at + 1..self.source.len()).rev().find(|row| stop(row) == Some(RenameTab::Select));
                (0..at).rev().find(|row| stop(row).is_some()).or_else(ends)
            };
            self.refocus = next.is_none_or(|row| stop(&row) == Some(RenameTab::Select));
            if let Some(next) = next {
                request::request_pick(ctx, id, &self.source.key(next));
            }
            return;
        }
        let renamable = |row: &usize| layout.shown(*row) && self.can_rename_at(comp, *row);
        let next = if forward { (at + 1..self.source.len()).find(renamable) } else { (0..at).rev().find(renamable) };
        self.refocus = next.is_none();
        if let Some(next) = next {
            request::request_rename(ctx, id, &self.source.key(next));
        }
    }

    /// The rename editor of the row `(at, key)` being renamed, over its label rect `label`, and the end of the rename
    /// it reports.
    pub(super) fn rename_row(
        &mut self,
        comp: &mut C,
        row_ui: &mut Ui,
        (ctx, id, rtl): (&Context, Id, bool),
        (at, key): (usize, &C::Key),
        label: Rect,
    ) {
        let mut draft = std::mem::take(&mut self.renaming.draft);
        let name = self.rename_name(comp, at).unwrap_or_default();
        let editor = comp.rename_editor(row_ui, Bind::bound(&mut draft), label, &name);
        self.renaming.draft = draft;
        if let Some(editor) = editor {
            let accepted_name = editor.events.iter().rev().find_map(|event| match event {
                EditEvent::Commit { after, .. } | EditEvent::Set { after, .. } => Some(after.as_str()),
                _ => None,
            });
            self.begin_continued(key, accepted_name);
            if let Some(proposal) = accepted_name.or_else(|| editor.submitted.then_some(self.renaming.draft.as_str()))
                && (self.renaming.proposed || self.renaming.original.as_deref() != Some(proposal))
                && let Some(message) = comp.rename_problem(key, proposal)
            {
                self.renaming.proposed = self.renaming.original.as_deref() != Some(proposal);
                self.renaming.draft = proposal.to_owned();
                self.renaming.focused = false;
                self.refocus = false;
                let message = Env::of(row_ui).view().resolve(&message);
                crate::runtime::access::announce(ctx, message.as_str(), crate::contract::Politeness::Polite);
                focus::request_now(ctx, focus::FocusTarget::Id(editor.response.id));
                // The validation follows the editor's submitted value, so attach its immediate
                // framework tooltip to the response that already exists.
                let tip = crate::contract::TooltipSpec::new(message).when(crate::contract::TooltipWhen::Now).into();
                crate::contract::tooltip::attach(&editor.response, &tip);
                // The field keeps the focus (requested above), so the hold goes on through the refused name.
                if comp.items().rename_ignores_down && !row_ui.is_sizing_pass() && !crate::runtime::measure::active(ctx) {
                    hold_down(ctx, id);
                }
                return;
            }
            let gesture = self.renaming.gesture;
            let shifted = editor.submitted && editor.submit_mods.shift;
            let before = Mixed::Same(Rename { key: key.clone(), name: self.renaming.original.clone().unwrap_or_default() });
            let (end, escaped) = rename_input(ctx, &editor, (gesture, rtl), &mut self.renaming.focused, &mut self.refocus);
            if !escaped
                && focus::is_focused(ctx, editor.response.id)
                && (self.renaming.proposed || self.renaming.original.as_deref() != Some(self.renaming.draft.as_str()))
                && let Some(message) = comp.rename_problem(key, &self.renaming.draft)
            {
                let message = Env::of(row_ui).view().resolve(&message);
                let tip = crate::contract::TooltipSpec::new(message).when(crate::contract::TooltipWhen::Now).into();
                crate::contract::tooltip::attach(&editor.response, &tip);
            }
            // A pass that only measures keeps no focus, so it neither opens nor ends the hold.
            let real = !row_ui.is_sizing_pass() && !crate::runtime::measure::active(ctx);
            let has_focus = focus::is_focused(ctx, editor.response.id);
            // The field lost the focus with nothing typed (a click elsewhere): the text field reports no event for an
            // unedited name, so the rename ends here, as it does by Tab and as a typed name does by committing.
            // While the field's own edit menu is open the focus is with the menu, which gives it back as it closes. The
            // field shows the menu before this: this pass's state has the menu that opens now, last frame's the one that
            // closes now. Last frame's layer list still has a menu in this pass that has stopped showing it, and it loses
            // the menu only in a later pass (the end of its exit fade included), which nothing else asks for: the pass
            // that defers the end on it asks for that one.
            let in_edit_menu = || {
                let id = editor.response.id;
                let menu = crate::contract::overlay::PopupHandle::new(id, crate::contract::EDIT_MENU).id();
                if crate::contract::overlay::popups_shown(ctx, id).iter().any(|popup| popup.id == menu && popup.open) {
                    return true;
                }
                let closing = crate::runtime::overlay::is_open(ctx, menu);
                if closing {
                    crate::runtime::egui::repaint::request(ctx);
                }
                closing
            };
            let blurred = real && self.renaming.held && !has_focus && !in_edit_menu();
            self.renaming.held |= real && has_focus;
            match end {
                None if !editor.events.is_empty() => {}
                None if escaped => {
                    self.events.push(CollectionEvent::Rename(EditEvent::cancel(gesture, CancelReason::Escape, Some(before))));
                    self.ended_rename = true;
                    self.refocus = true;
                }
                // A value that arrives as one step (an accessibility value set) commits the rename as Enter does.
                Some(EditEvent::Commit { after, .. } | EditEvent::Set { after, .. }) => {
                    let after = Rename { key: key.clone(), name: after };
                    let applied = after.name.clone();
                    self.events.push(CollectionEvent::Rename(EditEvent::commit(gesture, before, after)));
                    if shifted {
                        self.continue_rename(ctx, editor.response.id, applied);
                    } else {
                        self.ended_rename = true;
                    }
                }
                Some(EditEvent::Cancel { reason, .. }) => {
                    self.events.push(CollectionEvent::Rename(EditEvent::cancel(gesture, reason, Some(before))));
                    self.ended_rename = true;
                }
                // Enter on a proposed draft nobody typed in commits it. Enter on the row's own name opens no edit run: the
                // rename ends with no event and no undo step, as a text field's empty commit does.
                None if editor.submitted => {
                    let applied = self.renaming.draft.clone();
                    if self.renaming.proposed {
                        let after = Rename { key: key.clone(), name: applied.clone() };
                        self.events.push(CollectionEvent::Rename(EditEvent::commit(gesture, before, after)));
                    }
                    if shifted {
                        self.continue_rename(ctx, editor.response.id, applied);
                    } else {
                        self.ended_rename = true;
                        self.refocus = true;
                    }
                }
                None if editor.left_by_tab.is_some() => {
                    self.events.push(CollectionEvent::Rename(EditEvent::cancel(gesture, CancelReason::Blur, Some(before))));
                    self.ended_rename = true;
                }
                None if blurred => {
                    self.events.push(CollectionEvent::Rename(EditEvent::cancel(gesture, CancelReason::Blur, Some(before))));
                    self.ended_rename = true;
                }
                _ => {}
            }
            if comp.items().rename_ignores_down && has_focus && real && !self.ended_rename {
                hold_down(ctx, id);
            }
            if let Some(forward) = editor.left_by_tab.filter(|_| self.ended_rename) {
                // The next row is chosen once the rows are drawn (`tab_rename`), where the layout tells which are shown.
                self.tab_rename = Some((at, forward));
            }
        }
    }
}

/// Holds the plain Down arrow for the next input pass of the collection `id`, whose rename field has the focus. The hold
/// is for an owner nothing reads, so the key reaches neither the collection (a toggle column's key would flip its cell)
/// nor a command of the app. A hold takes the key wherever the focus is, so it stands only while the field has the focus.
fn hold_down(ctx: &Context, id: Id) {
    keys::capture(ctx, sub(id, "rename-hold"), Chord::new(craft_keymap::Mods::NONE, craft_keymap::Key::Down));
}

/// The width `item` gives its cell in `column` at its ideal width in `ui`; `None` when it has no cell there.
fn cell_width(ctx: &Context, item: &mut impl crate::contract::Show, ui: &Ui, column: &craft_behavior::ColumnKey) -> Option<f32> {
    let (_, cells) = crate::runtime::measure::cell_widths(ctx, || item.measure_in(ui, Proposal::Ideal));
    cells.into_iter().find(|(held, _)| held == column).map(|(_, width)| width)
}

/// The scroll position the read step starts a collection's pass at.
struct ReadScroll {
    /// The offset after this pass's wheel share.
    offset: ScrollPos,
    /// The offset as the pass read it, before the wheel share.
    at_read: ScrollPos,
    anchor: Option<crate::runtime::lazy::Anchor>,
    /// The zoom factor and the pointer it is about, when the wheel share zooms.
    zoom: Option<(f32, Pos2)>,
}

/// Reads the scroll position of the collection `id`: the app's bound position `bound`, else the one the collection
/// keeps in session memory, then takes this pass's wheel share (peeks it while measuring) unless the collection
/// takes the wheel itself (`own_wheel`). `(scrolls, in_view)` say whether the rows scroll and whether the collection
/// sits in a view's body (a canvas's node graph), where the view pans what it shows and the body it paints at its own
/// origin (wires, captions) could not follow an offset. A collection whose rows do not scroll, or that sits in a view's
/// body, stays at the origin; the wheel share is still taken while the rows scroll.
fn read_scroll(stage: &mut MemoryStage, id: Id, bound: Option<Scrolled>, (scrolls, in_view): (bool, bool), own_wheel: bool) -> ReadScroll {
    let scrolled = match bound {
        Some(bound) => bound,
        None => stage.recall_session::<Scrolled>(sub(id, "scroll")),
    };
    let moves = scrolls && !in_view;
    let at_read = if moves { ScrollPos { x: scrolled.x, y: scrolled.y } } else { ScrollPos::default() };
    let mut read = ReadScroll { offset: at_read, at_read, anchor: scrolled.anchor.filter(|_| moves), zoom: None };
    if !scrolls {
        return read;
    }
    let ctx = stage.ctx().clone();
    let quiet = stage.is_peek() || crate::runtime::measure::active(&ctx);
    let taken = if own_wheel {
        None
    } else if quiet {
        wheel::peek(&ctx, id)
    } else {
        wheel::take(&ctx, id)
    };
    if let Some(share) = taken {
        read.offset.y -= f64::from(share.scroll.y);
        read.offset.x -= f64::from(share.scroll.x);
        if moves && !quiet && share.scroll != Vec2::ZERO {
            focus::note_body_scroll(&ctx, id);
        }
        if share.zoom != 1.0
            && let Some(about) = share.at
        {
            read.zoom = Some((share.zoom, about));
        }
    }
    read
}

/// Keeps the scroll position `after` the pass moved the rows to from `before`: through the app's binding `bound` as
/// one edit, else in the collection's session memory with its anchor.
fn write_scroll(core: &mut CxCore<'_>, bound: Option<crate::contract::BindMut<'_, ScrollPos>>, before: ScrollPos, after: Scrolled) {
    match bound {
        Some(mut bind) => {
            let (label, doc_key) = (core.label_arc(), core.resolved.doc_key);
            bind.apply(&EditEvent::set(Mixed::Same(before), ScrollPos { x: after.x, y: after.y }, label, doc_key));
        }
        None => core.memory.keep_session(sub(core.id, "scroll"), after),
    }
}

/// Apply the collection's wheel displacement, the page and end moves a descendant left untaken and any reveal left by
/// a descendant, which shows below the frozen rows. `rect` is the rows' view and `xf` the transform the rows show
/// through, and `moved` says that the bar moved them before this. Returns the offset, the moves addressed to the collection that
/// did not page its rows, in order, and the end the last move went to.
fn scroll_rows(
    core: &mut CxCore<'_>,
    (rect, xf): (Rect, Option<areas::LayerMap>),
    (scrolls, moved): (bool, bool),
    mut offset: f64,
    (least, most): (f64, f64),
) -> (f64, Vec<(NavMove, MoveMods)>, Option<NavMove>) {
    let (before, mut ended) = (offset, None);
    let (ctx, id) = (core.ctx.clone(), core.id);
    let quiet = core.memory.is_peek() || crate::runtime::measure::active(&ctx);
    // The moves are taken once, in the real run (peeked while measuring). A control in a row left a page or end move
    // untaken: the collection, its rows' scroll owner, pages the rows.
    let view = f64::from(rect.height());
    // A region's fallback collection (F-116) takes every move its region passed it as its own keys, page and end
    // included (L-319); the page and end moves a control in the rows left page the rows.
    let (scrolled, mut unpaged) = crate::contract::steps::scroll_and_fallback_moves(&ctx, id, quiet);
    for (mv, mods) in scrolled {
        let span = ScrollSpan::new(least..most + view, offset..offset + view);
        match craft_behavior::scroll::jump(&span, mv).filter(|_| scrolls) {
            Some(range) => {
                // A page down where nothing is left below goes to the end too.
                let is_last = mv == NavMove::PageDown && range.start == offset;
                offset = range.start;
                ended = if is_last { Some(NavMove::End) } else { Some(mv).filter(|mv| matches!(mv, NavMove::Start | NavMove::End)) };
            }
            None => unpaged.push((mv, mods)),
        }
    }
    // The user's own scrolling, which a resize of the body around does not undo; a reveal below is none.
    if !quiet && (moved || offset != before) {
        focus::note_body_scroll(&ctx, id);
    }
    if scrolls {
        // A descendant's reveal, left for this pass: taken against this pass's rows (peeked while measuring).
        if let Some((asked, covered)) = crate::contract::steps::row_reveal(&ctx, id, core.response.layer_id, quiet) {
            // The frozen rows cover the top of the view, in the rows' space.
            let covered = xf.map_or(covered, |map| map.to_screen(Pos2::new(0.0, covered)).y - map.to_screen(Pos2::ZERO).y);
            // The rows scroll along y only: the reveal moves them along it and passes the rest on.
            let along = Rect::from_min_max(Pos2::new(f32::NEG_INFINITY, rect.min.y + covered), Pos2::new(f32::INFINITY, rect.max.y));
            let (by, shown) = crate::contract::steps::reveal_move(asked.rect, along);
            // The offset is in the rows' space.
            offset += f64::from(xf.map_or(by, |map| map.delta_to_layer(by)).y);
            if !quiet {
                core.reveal = Some(AskedRect { rect: shown, asked: asked.asked });
            }
        }
    }
    (offset.clamp(least, most), unpaged, ended)
}

/// Installs on `members_ui` the facts of the member `item` while the item step measures it there.
fn install_member_facts(members_ui: &Ui, item: Id, flags: crate::style::Flags, position: access::SetPosition) -> crate::runtime::env::Installed {
    let facts = ItemFacts {
        item,
        flags,
        position,
        columns: Vec::new(),
        toggles: Vec::new(),
        toggle_keys: Vec::new(),
        closed_toggles: Vec::new(),
        aligns: Vec::new(),
        pressed: None,
        menu_open: false,
        // The item step measures the member: no collection view clips it there.
        view: Rect::EVERYTHING,
    };
    Env::install_for(members_ui, Env::of(members_ui).derive_local(|scoped| scoped.item_facts = Some(Arc::new(facts))))
}

/// Record the scrolled rows and their header at the same horizontal offset.
fn note_scroll_regions(ui: &Ui, rect: Rect, content_size: Vec2, offset: ScrollPos, rtl: bool, header: Option<Rect>) {
    let size = content_size.max(rect.size());
    let left = if rtl { rect.max.x + offset.x as f32 - size.x } else { rect.min.x - offset.x as f32 };
    let content = Rect::from_min_size(Pos2::new(left, rect.min.y - offset.y as f32), size);
    crate::runtime::egui::widgets::note_scroll_region(ui.ctx(), rect.intersect(ui.clip_rect()), content);
    // The header row scrolls sideways with the rows.
    if let Some(header) = header {
        let row = Rect::from_x_y_ranges(content.x_range(), header.y_range());
        crate::runtime::egui::widgets::note_scroll_region(ui.ctx(), header.intersect(ui.clip_rect()), row);
    }
}

/// Focus and Escape belong to the editor until the rename `gesture` ends, independent of the row's key type.
fn rename_input(
    ctx: &Context,
    editor: &crate::contract::EditResponse<String>,
    (gesture, rtl): (GestureId, bool),
    focused: &mut bool,
    refocus: &mut bool,
) -> (Option<EditEvent<String>>, bool) {
    let id = editor.response.id;
    if !*focused {
        focus::request_now(ctx, focus::FocusTarget::Id(id));
        *focused = true;
    }
    // A host that ended an earlier rename of the item took its field away with the typing still open. The field reports
    // that typing as removed the first time it shows again, which is no end of the rename that opened it now.
    let left_over = |event: &EditEvent<String>| matches!(event, EditEvent::Cancel { id, reason: CancelReason::Removed, .. } if *id < gesture);
    let end = editor
        .events
        .iter()
        .rev()
        .find(|event| matches!(event, EditEvent::Commit { .. } | EditEvent::Set { .. } | EditEvent::Cancel { .. }) && !left_over(event))
        .cloned();
    if end.is_some() {
        *refocus = focus::is_focused(ctx, id);
    }
    keys::hold_escape(ctx, id);
    let escaped = editor.events.is_empty() && focus::is_focused(ctx, id) && {
        let mut intents = keys::intents_of(ctx, Some(id), rtl);
        let left = intents.take(Intent::Cancel);
        keys::settle(ctx, Some(id), &intents);
        left
    };
    (end, escaped)
}

/// The height of the first `rows` rows of `layout` over `len` items: the rows it lays out, and the row height `row` for
/// each one it does not have. A grid's row is a visual row of items side by side, as tall as its tallest item (a
/// tile and its measured caption), from the layout's top, so the rows above it are whole; a run of hidden items is
/// no row.
pub(super) fn rows_height(layout: &impl ItemLayout, len: usize, rows: u16, row: f32) -> f32 {
    use craft_behavior::NavShape;
    let rows = usize::from(rows);
    let (laid, built) = match layout.nav() {
        NavShape::WrappedGrid { columns, .. } | NavShape::BoundedGrid { columns, .. } => {
            let columns = columns.max(1);
            let count = rows.saturating_mul(columns).min(len);
            let laid = count.div_ceil(columns);
            let last = laid.saturating_sub(1) * columns..count;
            (laid, last.map(|at| layout.rect(at, ScrollPos::default()).max.y).fold(0.0_f32, f32::max))
        }
        NavShape::RaggedGrid | NavShape::RaggedTree => {
            let (mut at, mut laid, mut built) = (0, 0, 0.0_f32);
            let mut index = 0;
            while at < len && laid < rows {
                let Some(count) = layout.row_len(index).filter(|count| *count > 0) else { break };
                let end = at.saturating_add(count).min(len);
                if let Some(tallest) = (at..end).filter(|&at| layout.shown(at)).map(|at| layout.rect(at, ScrollPos::default()).max.y).reduce(f32::max)
                {
                    built = built.max(tallest);
                    laid += 1;
                }
                at = end;
                index += 1;
            }
            (laid, built)
        }
        _ => {
            let laid = rows.min(len);
            if laid == 0 {
                return rows as f32 * row;
            }
            let (top, last) = (layout.rect(0, ScrollPos::default()).min.y, layout.rect(laid - 1, ScrollPos::default()));
            // The rows a list lacks stand as tall as its last row, so a list of rows taller than the item row height
            // (a caption under each name) keeps the height of `rows` of them as a search hides some.
            return last.max.y - top + rows.saturating_sub(laid) as f32 * last.height();
        }
    };
    built + rows.saturating_sub(laid) as f32 * row
}

impl<C: Collection> ItemsHooks<'_, '_, C> {
    /// The node that has the focus while the lead row `at` has it: the row's, or its section stop's, its cell's or that of the
    /// control `child` in it. `is_member` tells that the row has no component of its own, `sheet` that cells are selected.
    fn lead_node(&self, (ctx, id): (&egui::Context, Id), at: usize, is_member: bool, (child, sheet): (Option<focus::StopKey>, bool)) -> Id {
        let key = self.source.key(at);
        if self.source.section_stop(at) {
            return access::sub_node_id(id, section_part(&key));
        }
        if is_member {
            return super::members::shown_item_node(ctx, id, &key);
        }
        let cell = (sheet && self.selection.lead_column().is_some()).then_some(self.lead.column);
        access::items::focus_node(super::members::item_id(ctx, id, &key), child, cell)
    }

    /// The scroll bars and edge marks.
    #[expect(clippy::expect_used, reason = "step 2 takes the looks before any step that measures or draws")]
    fn scroll_look(&self) -> Arc<ScrollStyle> {
        Arc::clone(self.scroll_look.as_ref().expect("step 2 ran"))
    }

    fn scrollbar_lane(&self, width: f32) -> f32 {
        let overflows = self.max_offset_x(width) > OVERFLOW_TOLERANCE;
        if self.scrolls && self.header.has_columns() && overflows { bar_look(&self.scroll_look(), true).lane() } else { 0.0 }
    }

    /// Step 5 in both runs: what the rows take in the room `measuring` gives. The auto rows in view are measured
    /// first (`measure_ahead`), so the collection takes its size, and places its rows, by this pass's measure.
    fn items_extent(&mut self, comp: &C, measuring: &Measuring<'_, '_>, id: Id) -> Vec2 {
        let (ui, env, scx) = (measuring.ui, measuring.place, measuring.scx);
        // The rows measure in the direction they are shown in.
        let kept = Self::kept_env(env, measuring.resolved);
        let rows_in = (ui, kept.as_ref().unwrap_or(env));
        let mut room = match measuring.at {
            ShowAt::Rect(rect) => rect.size(),
            ShowAt::Flow => crate::layout::flow_room(ui, env),
        };
        let grid_sized = crate::layout::in_grid_sized_column(ui.ctx(), env);
        let fills_flow = matches!(measuring.at, ShowAt::Flow) && !self.content_sized(comp) && comp.props(Internal::new()).sizing.fills_width();
        let fills_cell = fills_flow && !env.content_column && grid_sized;
        // An unbounded body gives a filling collection no width in a content cell.
        let gives_width = env.gives_width() && (!fills_cell || room.x.is_finite());
        let in_cell = fills_cell && !gives_width;
        let settled = in_cell.then(|| crate::layout::settled_cell_width(ui, env)).flatten();
        if in_cell && let Some(width) = settled.or_else(|| crate::layout::held_cell_width(ui, env, id).map(|(_, column)| column)) {
            // The part of the column in the grid's room: the flow's room is only what the other columns leave.
            room.x = width;
        }
        // The layout reads the component's own motion memory (`StyleCx::exiting`): an item leaving its source keeps
        // its room until its exit ends.
        let scx = &scx.measured_by(ui).owned_by(id, env.motion);
        self.room = room;
        self.indent_step = comp.sub_row_indent(scx);
        let room = self.inner_room(comp, scx.tokens, room);
        // Where the enclosing body does not give the width, the collection takes its width from its content, whether
        // it fills or fills the width, as a container does. Held in a content-sized column it measures so, and shows
        // across the width the column settles on.
        let held = env.content_column || crate::layout::in_grid_content_column(ui.ctx(), env) || (fills_flow && grid_sized);
        self.from_content = (!gives_width && (crate::runtime::measure::active(ui.ctx()) || !held), env.content.1);
        self.header.measure(scx, comp.column_lead(scx));
        self.header.read_content(ui.ctx(), id);
        let item = comp.measures_items().then(|| self.largest(ui.ctx(), id)).flatten();
        // Under a body that does not give the width, the measuring run lays the rows out at the width the collection
        // asks for, so the height it reports is the one it has at that width (a grid's rows at its columns).
        let from_content = self.from_content.0 && !self.content_sized(comp);
        let mut asked = match (from_content, settled) {
            (true, Some(_)) => Some(room.x),
            (true, None) => Some(self.width_from_content(comp, rows_in, id, room, item, scx)),
            (false, _) => None,
        };
        // A collection that fills a content-sized column shows across the width the column settles on. The column's
        // first sweep learns the width the collection asks for, and the second lays the rows out across the column:
        // tiles take fewer lines there than at the width they ask for.
        let pad = 2.0 * Self::props_pad(comp, scx.tokens) + self.style_room().x;
        let across = |asked: f32, width: f32| asked.max(self.inner_room(comp, scx.tokens, Vec2::new(width, 0.0)).x).min(room.x);
        if let Some(asked) = asked.as_mut()
            && matches!(measuring.at, ShowAt::Flow)
            && env.content_column
            && comp.props(Internal::new()).sizing.fills_width()
        {
            match env.column {
                Some(ColumnSweep::Count(column)) => {
                    crate::layout::report_held(ui.ctx(), column, id, crate::layout::HeldKind::Fill, *asked + pad);
                }
                Some(ColumnSweep::Column(_, width)) => *asked = across(*asked, width),
                None => {}
            }
        }
        let bounded_room = room.x.is_finite().then_some(room.x);
        let row_room = asked.filter(|_| bounded_room.is_some() || in_cell).or(bounded_room);
        let width = match (row_room, self.content_sized(comp)) {
            // Unwrapped rows are as wide as the widest row (`record_largest` measures it for them), so a long row runs
            // past the room and the collection scrolls sideways to it.
            (Some(width), false) if comp.items().unwrapped_rows => {
                let widest = self.largest(ui.ctx(), id).map_or(0.0, |largest| largest.x);
                width.max(widest)
            }
            (Some(width), false) => width,
            // No rows: a collection that takes its width from its content, or is measured for a body sized from its
            // content, takes its header's and empty text's width, so an empty list leaves a dialog its rows' width;
            // otherwise the empty state takes the room, or its message's width where the room is unbounded.
            (_, _) if self.source.is_empty() => {
                if self.from_content.0 || self.content_sized(comp) {
                    self.width_from_content(comp, rows_in, id, room, item, scx)
                } else if room.x.is_finite() {
                    room.x
                } else {
                    Self::measure_empty(rows_in, scx, |ui, scx| comp.empty_width(ui, scx))
                }
            }
            // An unbounded room (a horizontally scrolling body) takes the widest row, as a content-sized collection does.
            (_, _) => {
                // The floor is of the whole collection, the style's padding included.
                let floor = env.get::<crate::contract::overlay::LayerFloor>().0 - self.style_room().x;
                let widest = self.largest(ui.ctx(), id).map_or(0.0, |largest| largest.x);
                // Columns side by side at their own widths: a `Content` column takes its widest cell, not the share of
                // the widest row it would get.
                let columns = if self.header.has_columns() { self.header.content_width() } else { 0.0 };
                widest.max(columns).max(comp.ideal_width(item, self.line(ui.ctx(), id), scx)).max(floor).min(room.x)
            }
        };
        let previous = self
            .across
            .take()
            .or(self.layout.take())
            .or_else(|| self.previous.take())
            .map(|held| Arc::try_unwrap(held).unwrap_or_else(|held| (*held).clone()));
        let guessed = self.guessed_layout(comp, ui, width, room.y);
        let windowed = guessed.is_some();
        let mut layout = guessed.unwrap_or_else(|| comp.item_layout_in_room(previous, &*self.source, Vec2::new(width, room.y), item, scx));
        // An auto-width layout sets its items side by side: where its width comes from its rows, it takes their run at
        // their ideal widths, not the widest one (a tab strip in a bar's unbounded row).
        let run = (layout.auto_widths() && (asked.is_some() || row_room.is_none()) && !self.source.is_empty())
            .then(|| self.run_in(ui, id, room).min(room.x))
            .filter(|run| *run > width);
        let (width, asked) = match run {
            Some(run) => {
                layout = comp.item_layout_in_room(Some(layout), &*self.source, Vec2::new(run, room.y), item, scx);
                (run, asked.map(|asked| asked.max(run)))
            }
            None => (width, asked),
        };
        if in_cell && asked.is_some() {
            crate::layout::report_held_cell(ui.ctx(), env, id, width + pad);
        } else if fills_flow && crate::runtime::measure::active(ui.ctx()) {
            // A container around it that fills a grid column lays it out across that column.
            crate::layout::report_view_held_cell(ui.ctx(), env, egui::Rangef::NOTHING);
        }
        if self.header.has_columns() {
            layout.set_column_lead(self.header.lead());
            layout.set_columns(&self.header.columns(width));
        }
        let ctx = ui.ctx();
        // The heights of a window's rows are in its layout already.
        if !windowed {
            self.restore_measures(ctx, id, &mut layout);
            self.measure_ahead(comp, measuring, id, &mut layout, (width, room));
        }
        let content = layout.content_size().y;
        let empty = if self.source.is_empty() { Self::measure_empty(rows_in, scx, |ui, scx| comp.empty_height(width, ui, scx)) } else { 0.0 };
        let tail = Self::tail_height(comp, ctx, id);
        self.take_extent(comp, ctx, id, &layout);
        // The body below an empty collection starts under the empty state.
        if comp.has_tail_body() {
            self.content.y = content.max(f64::from(empty)) + f64::from(tail);
        }
        let props = comp.items();
        let row = props.row_height.of(scx);
        let len = self.source.len();
        let floor_and_cap = |layout: &C::ItemLayout| {
            let floor = rows_height(layout, len, props.min_rows, row);
            (floor, props.max_rows.map(|rows| rows_height(layout, len, rows, row).max(floor)))
        };
        let (mut floor, mut cap) = floor_and_cap(&layout);
        self.columns = layout.column_count() as u32;
        let mut layout = Arc::new(layout);
        // The cap is of rows: the body below them scrolls inside it.
        let taken = (content as f32 + self.lead_room).max(empty).max(floor) + tail;
        // Space occupied by the header and scrollbar is outside the requested row count.
        let lane = self.scrollbar_lane(width);
        self.measured_bar = lane;
        let fixed = self.header.height + lane;
        // Rows known to scroll end the collection on a whole row (`max_rows`, `whole_rows`) as they lie beside the bar.
        let most = cap.unwrap_or(f32::INFINITY).min(room.y - fixed);
        let runs_past = self.content.y + f64::from(self.lead_room) - f64::from(most) > OVERFLOW_TOLERANCE;
        if runs_past && self.scrolls && !self.in_view && len > 0 && !windowed {
            let bar = bar_look(&self.scroll_look(), props.docked_bar).lane();
            if let Some(beside) = comp.layout_beside_bar(&layout, bar) {
                (floor, cap) = floor_and_cap(&beside);
                self.across = Some(std::mem::replace(&mut layout, Arc::new(beside)));
            }
        }
        self.least_height = floor + self.header.height + 2.0 * Self::props_pad(comp, scx.tokens) + self.style_room().y;
        self.layout = Some(layout);
        let height = cap.map_or(taken, |cap| taken.min(cap)) + fixed;
        // In a room with no bound a collection that scrolls its rows, with no `max_rows` of its own, takes at most
        // `unbounded_height`, or its `min_rows`: past `MAX_EXTENT` it, or a body that stacks it with others, would show
        // nothing (`steps::guard`).
        let height = if self.scrolls && !self.in_view && cap.is_none() && !room.y.is_finite() {
            height.min(unbounded_height(ctx).max(floor + fixed))
        } else {
            height
        };
        if !(self.scrolls && room.y.is_finite()) {
            let wide = if from_content {
                asked.unwrap_or_else(|| self.width_from_content(comp, rows_in, id, room, item, scx))
            } else {
                self.content.x as f32
            };
            return Vec2::new(wide, height);
        }
        // A scrolling collection in a bounded room: `Content` takes its rows up to the room, `Fill` the room.
        let wide = if self.content_sized(comp) {
            self.content.x as f32
        } else if from_content {
            asked.unwrap_or_else(|| self.width_from_content(comp, rows_in, id, room, item, scx))
        } else {
            0.0
        };
        match comp.props(Internal::new()).sizing {
            // Under a body sized from its content along the height, the rows take up to the room, as a content-sized
            // collection's do: the body has no room of its own to hand it.
            Sizing::Fill | Sizing::FillHeight | Sizing::RoleWidth(_) | Sizing::RoleWidthAtMost(_) => {
                Vec2::new(wide, if self.from_content.1 || self.capped { height.min(room.y) } else { 0.0 })
            }
            Sizing::Content | Sizing::FillWidth => Vec2::new(wide, self.whole_rows(height, room.y, fixed)),
        }
    }

    /// Gives `layout` what earlier passes measured of the rows.
    fn restore_measures(&self, ctx: &Context, id: Id, layout: &mut C::ItemLayout) {
        let height_key = layout.height_cache_key();
        // The rows out of view are read without recording their keys: only the rows a pass builds take places.
        // The held keys are taken out of memory once for all the rows, and only the rows the layout asks for are hashed.
        let source = &*self.source;
        let restored = source.indexed_auto_rows()
            && source.revision().is_some_and(|revision| {
                layout.measured_indexed(&mut || {
                    rows::measured_heights(ctx, id, |height| {
                        super::members::indexed_item_heights(ctx, id, source, revision, |hash| height(rows::measured_id(id, hash, height_key)))
                    })
                })
            });
        super::members::with_item_hashes(ctx, id, |hash| {
            let hash = |at: usize| hash(&source.key(at));
            if !restored {
                rows::measured_heights(ctx, id, |height| layout.measured(&|at| height(rows::measured_id(id, hash(at), height_key))));
            }
            rows::restore_fits(ctx, id, layout, source.len(), hash);
            if layout.auto_widths() {
                rows::measured_widths(ctx, id, |width| {
                    for at in 0..source.len() {
                        if let Some((ideal, min)) = width(rows::measured_width_id(id, hash(at))) {
                            layout.set_width(at, ideal, min);
                        }
                    }
                });
            }
        });
    }

    /// Tells the `Stack` body the collection fills along y its least height (`least_height`), as a leaf that fills
    /// tells its `Proposal::Min` answer: the body's share never cuts the collection below it (`layout::fill_least`).
    fn tell_least(&self, ctx: &egui::Context, place: &Env, id: Id) {
        if place.fill_body.is_none_or(|(_, along)| along != Axis::Y) {
            return;
        }
        let least = Vec2::new(0.0, self.least_height);
        let call = layout_memory::Call { proposal: Proposal::Min, room: None, inputs: layout_memory::Inputs::default(), took: least };
        layout_memory::leaf_call(ctx, id, &mut [call], |_, _| least);
    }

    /// `height` within `room`: where the rows run past the room, the height down to the last row that fits whole, so
    /// the collection ends on a whole row and scrolls the rest. A room too short for the first row is taken whole.
    fn whole_rows(&self, height: f32, room: f32, fixed: f32) -> f32 {
        let len = self.source.len();
        let Some(layout) = self.layout.as_deref().filter(|_| height > room && len > 0) else { return height.min(room) };
        let rows = room - fixed;
        // Rows that all fit over a body that does not: the room, so the body shows as far as it can.
        let content_rows = self.across.as_deref().unwrap_or(layout).content_size().y;
        let bottom_of_rows = layout.content_size().y as f32;
        if self.content.y > content_rows + 0.5 && bottom_of_rows <= rows {
            return room;
        }
        let mut fit = 0.0;
        // From the top of the content, an inset before the first row included.
        for at in 0..len {
            let bottom = layout.rect(at, ScrollPos::default()).max.y;
            if bottom > rows + 0.5 {
                break;
            }
            fit = bottom;
        }
        if fit > 0.0 { (fit + fixed).min(room) } else { room }
    }
}

/// The most height a collection that scrolls its rows takes in a room with no bound: an eighth of `MAX_EXTENT`, or the
/// height of a taller window, so a list measured for a dock's flyout can fill the dock on an 8K screen (4,320 points).
/// The window counts up to 4,369 points: seven such collections, as many as at an eighth, and the gaps between them then
/// still fit in `MAX_EXTENT`.
pub(super) fn unbounded_height(ctx: &egui::Context) -> f32 {
    let most = crate::contract::MAX_EXTENT;
    (most / 8.0).max(ctx.content_rect().height().min(most / 7.5))
}

/// Whether a body around the collection, as its scope `env` names it, scrolls along the rows' overflow axis too: the
/// scroll along that axis belongs to the collection, so such a body is a second owner.
fn shares_scroll(props: &CollectionProps, env: &Env) -> bool {
    env.scroll_owner.is_some() && if props.overflow == Axis::X { env.unbounded.0 } else { env.unbounded.1 }
}

/// Whether a collection shares the containing view's scroll and document key scope. A capped collection owns
/// its own scrolling even inside a view.
pub(super) fn shares_view(props: &CollectionProps, env: &Env) -> bool {
    env.in_view_body() && props.max_rows.is_none()
}

/// Whether the collection scrolls its rows itself in the scope `env`: a capped one does, bounded by its rows, inside a
/// scrolling body too; one with the natural height, or inside a body that scrolls along its rows, leaves the scroll to
/// that body. Its rows' scope names it as their scroll owner then (`rows_env`).
pub(super) fn scrolls_rows(props: &CollectionProps, env: &Env) -> bool {
    props.max_rows.is_some() || (!props.natural_height && !shares_scroll(props, env))
}
