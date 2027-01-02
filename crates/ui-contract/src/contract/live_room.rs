//! `LiveRoom`: a room a memoized view leaves in its flow for content that runs in every pass, so the view replays while
//! only that content changes.

use crate::runtime::egui::areas::Layer;
use crate::runtime::egui::sizing::{self, Rerun};
use crate::runtime::egui::{access, memory};
use crate::runtime::env::{AppValues, Env, Scoped};
use crate::runtime::reads::BindKey;
use crate::runtime::shift::{Clip, Shift};
use egui::{Align, Context, Direction, Id, Layout, RecordShift, Rect, Ui, UiBuilder, Vec2};
use std::hash::Hash;
use std::sync::Arc;

/// A room in the flow of a memoized view ([`MemoView`](super::MemoView)) for content whose values change in nearly every
/// pass while its size holds, as a status bar's frame-time readout. The view leaves the room with
/// [`reserve`](Self::reserve) and the code around the view fills it with [`show`](Self::show) after the view, so the
/// view replays while only the content changes, and the content runs alone.
///
/// The content shows as it would in the view at the room's place: in the layout and env the view had there, enabled
/// as the view was there, its AccessKit nodes at the room's place under the node of the `Ui` that reserved it, and its
/// focus stops in the place the room took among the view's. A replay of the view leaves the room again, moved with the
/// view.
///
/// The room is as large as the content was in its last run; before the content ran, `reserve` measures it, so the view
/// runs once in the frame that shows the room first, as it does with the content in it. While a run of the content takes
/// another size than the room's, it asks for the frame's discard pass, and the view, which read that size, runs at the
/// new size. Content whose size follows its values (a number without a sample width) runs the view each time it changes
/// size.
#[derive(Clone, Copy, Debug)]
pub struct LiveRoom {
    id: Id,
}

/// Where a view left a room in a pass: what [`LiveRoom::show`] fills.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Place {
    /// The room's key in its window ([`LiveRoom::key`]).
    key: Id,
    rect: Rect,
    /// The size the view took for the room: the content's last size when the view ran.
    asked: Vec2,
    /// The room the flow had for a child where the view reserved the room (`layout::room_in_flow`): the next cell of a
    /// `Grid` or spread `Row`, else the rest of the layout.
    reach: Vec2,
    layout: Layout,
    clip: Clip,
    layer: Layer,
    /// The `Ui` that reserved the room: the AccessKit parent of the room's node.
    parent: Id,
    enabled: bool,
    visible: bool,
    opacity: f32,
}

impl Shift for Place {
    fn shifted(&self, by: &RecordShift) -> Self {
        Place { rect: self.rect.shifted(by), clip: self.clip.shifted(by), ..*self }
    }

    fn snapped(&self, to: &Self, within: f32) -> Self {
        Place { rect: self.rect.snapped(&to.rect, within), clip: self.clip.snapped(&to.clip, within), ..*self }
    }
}

/// The room left in a pass, with the pass.
#[derive(Clone, Copy)]
struct Left {
    pass: u64,
    place: Place,
}

/// The env and the egui style the view had where it reserved the room, from its last real run: a replay keeps its env
/// in the view's key.
#[derive(Clone)]
struct RoomEnv(Env, Arc<egui::Style>);

impl LiveRoom {
    /// The room `id`. The id is unique among the live rooms of a window and stays the same from pass to pass: what the
    /// room keeps (the content's size, the env it shows in) stays for the life of the window.
    pub fn new(id: impl Hash) -> LiveRoom {
        LiveRoom { id: Id::NULL.with(("craft_ui::live_room", crate::runtime::lazy::lazy_key(id))) }
    }

    /// The room's key in the window that runs: its place, size and env, its node and its focus slot.
    fn key(self, ctx: &Context) -> Id {
        self.id.with(crate::runtime::egui::pass::current_viewport(ctx))
    }

    /// The size the content took in its last run in the window that runs, or in [`reserve`](Self::reserve)'s measure
    /// before it ran; zero before both. A memoized view that reads it runs when the content takes another size.
    pub fn size(self, ctx: &Context) -> Vec2 {
        let key = self.key(ctx);
        crate::runtime::replay::note_read(ctx, BindKey::Kept(key));
        memory::peek_copy::<Vec2>(ctx, key.with("size")).unwrap_or_else(|| {
            // Read before the content ran: `reserve`'s measure runs this reader again.
            memory::put(ctx, key.with("read early"), ());
            Vec2::ZERO
        })
    }

    /// Takes the room in `ui`'s flow, as large as the content was in its last run, and leaves it to [`show`](Self::show)
    /// later in the pass. Call it inside the view, where the content would stand. Returns the room's rect.
    ///
    /// `content` is what `show` runs in the room. `reserve` runs it only while the window has no size of it yet, in an
    /// invisible sizing pass that shows nothing; the view does not note what that run reads.
    pub fn reserve<R>(self, ui: &mut Ui, content: impl FnMut(&mut Ui) -> R) -> Rect {
        let ctx = ui.ctx().clone();
        let key = self.key(&ctx);
        let reach = crate::layout::room_in_flow(ui, key, crate::contract::Sizing::Content);
        if memory::peek_copy::<Vec2>(&ctx, key.with("size")).is_none() {
            let bound = |reach: f32, window: f32| if reach.is_finite() { reach.max(0.0) } else { window };
            let window = ctx.content_rect().size();
            let size = Vec2::new(bound(reach.x, window.x), bound(reach.y, window.y));
            let room = crate::layout::corner_of(ui.available_rect_before_wrap(), size);
            let env = Env::of(ui).derive_local(start_content);
            let style = Arc::clone(ui.style());
            let layout = content_layout(*ui.layout());
            let (took, first) = crate::runtime::replay::unnoted(&ctx, || measure(ui, (key, room, layout, style), &env, content));
            memory::put(&ctx, key.with("first"), first.unwrap_or(took.y / 2.0));
            memory::put(&ctx, key.with("size"), took);
            // A view that read the size before this measure has none of it: it runs again in the frame's discard pass.
            if memory::take::<()>(&ctx, key.with("read early")).is_some() && took != Vec2::ZERO {
                crate::runtime::lazy::note_late_edit(&ctx, BindKey::Kept(key));
                sizing::request_discard(&ctx, Rerun::Layout);
                // The next frame, when this one has no discard pass left.
                crate::runtime::egui::repaint::request(&ctx);
            }
        } else {
            // The measure's child takes one auto id of `ui`: what follows the room keeps its ids without it.
            ui.skip_ahead_auto_ids(1);
        }
        let asked = self.size(&ctx);
        let first = memory::peek_copy::<f32>(&ctx, key.with("first"));
        // In flow as the content's first line, where it has one, and as the one member of a memoized view: content a
        // view shows stands on the line of the flow around the view, as the content's own members would stand there.
        let props = [asked.x, asked.y, first.unwrap_or(asked.y / 2.0)];
        let leaf = |[x, y, first]: &mut [f32; 3], ui: &mut Ui| {
            let flow = Env::of(ui);
            crate::layout::place_in_cell(ui, &flow, Vec2::new(*x, *y), crate::layout::InFlow { fill: false, first: Some(*first), line: false })
        };
        let rect = super::MemoView::new(key.with("leaf"), props, leaf).show(ui).unwrap_or(Rect::NOTHING);
        // A view out of view in a scroll area places nothing: the content does not show.
        if ui.is_sizing_pass() || !rect.is_finite() || !crate::runtime::measure::effect(&ctx, "LiveRoom::reserve") {
            return rect;
        }
        // The content shows in the env captured here: the view keys on the geometry it hands down, as if it read it.
        crate::runtime::replay::note_app_values(&ctx, &[AppValues::whole_scope(), AppValues::enclosing_panel()]);
        let env = Env::of(ui);
        let style = Arc::clone(ui.style());
        memory::put(&ctx, key.with("env"), RoomEnv(env, style));
        let place = Place {
            key,
            rect,
            asked,
            reach,
            layout: *ui.layout(),
            clip: Clip::new(ui.clip_rect()),
            layer: ui.layer_id(),
            parent: ui.unique_id(),
            enabled: ui.is_enabled(),
            visible: ui.is_visible(),
            opacity: ui.opacity(),
        };
        // The room's node stands among its parent's children here, where the content would have made its nodes; the
        // content's `Ui` takes the node over.
        access::register_parent(&ctx, key, place.parent);
        if access::create_node(&ctx, key) {
            access::pass_through(&ctx, key);
        }
        leave(&ctx, &place);
        crate::runtime::replay::journal(&ctx, || place, leave);
        crate::runtime::focus::reserve_slot(&ctx, key);
        // A press or a pointer in the room is the content's, not the view's: the records open here beyond those open
        // where the content last ran close before it runs.
        let outer = memory::peek_copy::<usize>(&ctx, key.with("depth")).unwrap_or(0);
        crate::runtime::replay::hole(&ctx, rect, outer);
        rect
    }

    /// Runs `content` in the room a view left in this pass, by a run or a replay ([`reserve`](Self::reserve)). Call it
    /// after the view, outside every memoized view (a replay of a view around this call would add the content's last
    /// run again in place of running it), in an enabled `Ui` of the same window: a disabled `ui` disables the content
    /// too. A view takes a new size of the content in the frame's discard pass, so a context limited to one pass a frame
    /// keeps the room at its last size. The content's stops take their place in Tab order, but the focus a scope
    /// gives a stop when it opens goes to the scope's other stops. When the content takes a new size, a measuring run
    /// of it (an invisible sizing pass) finds where its first line lies, so the room stands on a row's line as the
    /// content would: `content` runs twice in that pass. Returns `None`,
    /// without running `content`, when no view left the room in this pass: the view did not show, or the room did not
    /// fit where it stands.
    pub fn show<R>(self, ui: &mut Ui, mut content: impl FnMut(&mut Ui) -> R) -> Option<R> {
        let ctx = ui.ctx().clone();
        // A measuring run of the code around the call shows nothing: the content runs once, in the real run.
        if ui.is_sizing_pass() || crate::runtime::measure::active(&ctx) {
            return None;
        }
        let key = self.key(&ctx);
        let depth = crate::runtime::replay::open_depth(&ctx);
        memory::put(&ctx, key.with("depth"), depth);
        let pass = ctx.cumulative_pass_nr();
        let place = memory::peek_copy::<Left>(&ctx, key).filter(|left| left.pass == pass)?.place;
        let RoomEnv(env, style) = memory::peek_clone::<RoomEnv>(&ctx, key.with("env"))?;
        // The content is a layout room of its own, under the reading-width cap and the scroll view around the room. It
        // reads the shell, the keyboard layout and the caret blink of this pass: a replay of the view keeps the ones of
        // its last run.
        let root = Env::root_of(&ctx);
        let env = env.derive_local(|scoped| {
            start_content(scoped);
            if let Some(root) = &root {
                let inherited = scoped.inherited_mut();
                inherited.shell = Arc::clone(&root.shell);
                inherited.keyboard = Arc::clone(&root.keyboard);
                inherited.motion.caret = root.motion.caret;
            }
        });
        let layout = content_layout(place.layout);
        let room = room(&ctx, &place);
        let mut builder = UiBuilder::new().scope_id(key).layer_id(place.layer).max_rect(room).layout(layout).style(Arc::clone(&style));
        builder = access::with_parent(builder, place.parent);
        if !place.enabled {
            builder = builder.disabled();
        }
        if !place.visible {
            builder = builder.invisible();
        }
        let known = memory::peek_copy::<f32>(&ctx, key.with("first"));
        let (out, took, first) = crate::runtime::focus::fill_slot(&ctx, key, || {
            let mut child = ui.new_child(builder);
            child.set_clip_rect(place.clip.rect());
            child.set_opacity(place.opacity);
            // Only reserve contributes to the enclosing layout. The real content runs outside its measuring sweep,
            // so checking it against that sweep would invalidate the bodies around show on every pass. A changed
            // size still reaches the reserving view through the late edit below.
            let out = crate::runtime::layout_memory::boundary(&ctx, true, || Env::run_in(&mut child, env.clone(), &mut content));
            let took = child.min_rect().size();
            if place.asked == took && known.is_some() {
                return (out, took, known);
            }
            // The room stands on a row's line by the content's first line, which a measure of it in the same room finds,
            // made in a child of the content's `Ui` so the caller's ids stay as they are.
            let (_, first) = measure(&mut child, (key, room, layout, style), &env, &mut content);
            (out, took, Some(first.unwrap_or(took.y / 2.0)))
        });
        // Until the view takes the content's size for the room, each pass that shows the room asks for it again: a
        // discard pass the frame could not run leaves the edit to the next frame's run of the content.
        if place.asked != took || known != first {
            if let Some(first) = first {
                memory::put(&ctx, key.with("first"), first);
            }
            memory::put(&ctx, key.with("size"), took);
            crate::runtime::lazy::note_late_edit(&ctx, BindKey::Kept(key));
            sizing::request_discard(&ctx, Rerun::Layout);
            // The next frame, when this one has no discard pass left.
            crate::runtime::egui::repaint::request(&ctx);
        }
        Some(out)
    }
}

/// Starts the content's layout room in `scoped`: it stands in no bracketed row of the view.
fn start_content(scoped: &mut Scoped) {
    scoped.start_room();
    scoped.bracket = None;
}

/// The layout of the content of a room left in `layout`: a row's member stands on the middle of the room, which stands
/// on the row's line.
fn content_layout(layout: Layout) -> Layout {
    if layout.is_horizontal() { layout.with_cross_align(Align::Center).with_cross_justify(false) } else { layout }
}

/// Runs `content` of the room `key` in an invisible sizing pass in `room`, in a child of `ui`, and returns the size it
/// took and where its first line lies below its top (`None` without one).
fn measure<R>(
    ui: &mut Ui,
    (key, room, layout, style): (Id, Rect, Layout, Arc<egui::Style>),
    env: &Env,
    mut content: impl FnMut(&mut Ui) -> R,
) -> (Vec2, Option<f32>) {
    let ctx = ui.ctx().clone();
    let target = key.with("first_line");
    crate::layout::open_first_lines(&ctx, &[target]);
    let rect = crate::runtime::measure::run(&ctx, || {
        let probe = UiBuilder::new().scope_id(key.with("measure")).max_rect(room).layout(layout).style(style);
        let mut probe = ui.new_child(probe.sizing_pass().invisible());
        let env = env.derive_local(|scoped| scoped.first_line = Some(target));
        Env::run_in(&mut probe, env, |ui| drop(content(ui)));
        probe.min_rect()
    });
    (rect.size(), crate::layout::close_first_line(&ctx, target).flatten().map(|at| at - rect.top()))
}

/// The room the content lays out in, from the room's corner: as large as the room the flow had for a child where the
/// view reserved it, so content that takes the room it has (a rule, wrapping text) follows that room as it narrows, and
/// a room smaller than the content takes the content's own size in the next pass; a flow with no room left gives an
/// empty one. Along an axis where that room has no bound, the window's extent, at least the room's. Across a row, the
/// room's own extent, whose middle the content takes as a member of that row takes its line's. The view's clip holds
/// what shows.
fn room(ctx: &Context, place: &Place) -> Rect {
    let window = ctx.content_rect().size();
    let rect = place.rect;
    let bound = |reach: f32, window: f32, size: f32| if reach.is_finite() { reach.max(0.0) } else { window.max(size) };
    let (x, y) = (bound(place.reach.x, window.x, rect.width()), bound(place.reach.y, window.y, rect.height()));
    // Across a column, the room stands where the column's alignment put the room.
    let across = match place.layout.cross_align {
        Align::Min => rect.min.x..=rect.min.x + x,
        Align::Center => rect.center().x - x / 2.0..=rect.center().x + x / 2.0,
        Align::Max => rect.max.x - x..=rect.max.x,
    };
    match place.layout.main_dir {
        Direction::LeftToRight => Rect::from_x_y_ranges(rect.min.x..=rect.min.x + x, rect.y_range()),
        Direction::RightToLeft => Rect::from_x_y_ranges(rect.max.x - x..=rect.max.x, rect.y_range()),
        Direction::TopDown => Rect::from_x_y_ranges(across, rect.min.y..=rect.min.y + y),
        Direction::BottomUp => Rect::from_x_y_ranges(across, rect.max.y - y..=rect.max.y),
    }
}

/// Notes `place` as the room its view left in the running pass: by the view's run, or by a replay of its record.
fn leave(ctx: &Context, place: &Place) {
    let pass = ctx.cumulative_pass_nr();
    memory::put(ctx, place.key, Left { pass, place: *place });
}
