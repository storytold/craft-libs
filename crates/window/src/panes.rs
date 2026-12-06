//! A window drawn by several egui contexts: the app's own and panes, each with its own zoom.
//!
//! egui keeps one zoom per [`egui::Context`], shared by every viewport, so a strip that must keep the platform's
//! size (a title bar or a status bar drawn by the app) cannot stay put while the rest of the window zooms. An app
//! that opts in makes a [`Pane`] for each such strip: a context of its own, run inside the window's pass and drawn
//! into the same surface. A pane lies over the window from its origin to the bottom right corner and is
//! transparent where it draws nothing; it takes the pointer over its strip ([`Pane::show`]'s `strip`) and over its
//! own popups, and the window's context takes everything else.
//!
//! Each pass of the window's context:
//!
//! - before input is read, each pane takes its events: the pointer where it lies (and through a press that began
//!   on it), the keys while it holds keyboard focus (shortcuts with the command key stay with the window), and
//!   the accessibility actions aimed at its nodes. Tab moves keyboard focus round the panes placed
//!   [`Place::Before`] the window's content, the window, and the panes placed [`Place::After`] it;
//! - [`Pane::show`] runs a pane's UI at its zoom, tessellates it at its own pixels per point, so text is
//!   rasterized for the size it has on screen, and hands its textures to the window's texture manager;
//! - after the window's pass, the panes' meshes are drawn over the window's, and their cursor, IME area, output
//!   commands, window commands and repaint requests are merged in. Each pane's accessibility tree becomes a
//!   subtree of the window's, in Tab order, with its own node ids and a transform from its points to the window's.
//!
//! A pane belongs to the viewport it is made in, and each viewport's panes are routed and merged on their own, so
//! every window of an app can have its panes. A viewport with no pane (a dialog's window) and apps that make no
//! pane are not affected.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use egui::accesskit::{self, NodeId};
use egui::epaint::{ClippedShape, Primitive};
use egui::{Context, Event, FullOutput, Id, Key, Modifiers, Order, PointerButton, Pos2, RawInput, Rect, Shape, TextureId, Ui, ViewportId};

/// Where a pane comes in the window's Tab order and accessibility tree: before the window's own content (a title
/// bar) or after it (a status bar).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Place {
    /// Before the window's own content.
    Before,
    /// After the window's own content.
    After,
}

/// Which context an input goes to: the window's own, or the pane at that index.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
enum Owner {
    #[default]
    Window,
    Pane(usize),
}

/// One pane, as the window's plugin sees it.
struct Slot {
    ctx: Context,
    /// False once the [`Pane`] is dropped.
    alive: bool,
    place: Place,
    /// Salts the pane's ids in the window (accessibility nodes, the IME owner).
    salt: Id,
    /// The name screen readers give the pane.
    label: String,
    /// The pane's pixels per point at its last run.
    ppp: f32,
    /// Where the pane always takes the pointer, in pane points.
    strip: Option<Rect>,
    /// The pane's top left corner, in window points.
    origin: Pos2,
    /// Events for the pane's next run.
    events: Vec<Event>,
    /// The first and last widget of the pane's Tab order at its last pass.
    tab: Option<(Id, Id)>,
    /// Pane texture → window texture.
    textures: HashMap<TextureId, TextureId>,
    /// Window node → pane node, for the nodes of the last merged tree.
    nodes: HashMap<NodeId, NodeId>,
    /// What the pane's last run leaves for the window's output.
    out: Option<PaneOutput>,
    /// The window's texture manager, to free the pane's textures when it is dropped.
    manager: Arc<egui::mutex::RwLock<egui::epaint::textures::TextureManager>>,
}

/// The panes of one window, shared by the [`Pane`]s and the plugin on the window's context.
#[derive(Default)]
struct Shared {
    slots: Vec<Slot>,
    hover: Owner,
    /// The context a pressed button belongs to until it is released.
    capture: Option<Owner>,
    keyboard: Owner,
    /// The first and last widget of the window's own Tab order at its last pass.
    window_tab: Option<(Id, Id)>,
    /// The window's focused widget at its last pass.
    window_focus: Option<Id>,
    /// A focus change for the window, applied in its next pass: its memory belongs to another viewport here.
    pending_focus: Option<Id>,
    /// Whether the window's focus is to be surrendered in its next pass.
    pending_surrender: bool,
    /// The viewport whose panes these are.
    viewport: ViewportId,
    /// The nodes egui would focus, in the merged tree of the last pass.
    focusable: HashSet<NodeId>,
}

/// The pane's last run, in window points.
struct PaneOutput {
    shapes: Vec<ClippedShape>,
    platform: egui::PlatformOutput,
    viewport: Option<egui::ViewportOutput>,
    /// Pane points → window points: `origin + p * scale`.
    origin: Pos2,
    scale: f32,
    /// The pane's strip on screen, in pane points: its node's bounds.
    bounds: Rect,
}

impl Slot {
    fn to_pane(&self, window: &Context, pos: Pos2, native: f32) -> Pos2 {
        let window_ppp = native * window.zoom_factor();
        Pos2::ZERO + (pos - self.origin) * window_ppp / self.ppp
    }

    /// Whether the pane takes the pointer at `pos` (pane points): its strip, or one of its areas (a popup).
    fn wants(&self, pos: Pos2) -> bool {
        self.strip.is_some_and(|s| s.contains(pos)) || self.ctx.layer_id_at(pos).is_some_and(|layer| layer.order != Order::Background)
    }
}

impl Shared {
    /// Who takes the pointer at `pos` (window points): the topmost pane that wants it, else the window.
    fn under(&self, window: &Context, pos: Pos2, native: f32) -> Owner {
        (0..self.slots.len())
            .rev()
            .find(|&i| self.slots[i].alive && self.slots[i].wants(self.slots[i].to_pane(window, pos, native)))
            .map_or(Owner::Window, Owner::Pane)
    }

    fn ctx(&self, window: &Context, owner: Owner) -> Context {
        match owner {
            Owner::Window => window.clone(),
            Owner::Pane(i) => self.slots[i].ctx.clone(),
        }
    }

    fn tab_ends(&self, owner: Owner) -> Option<(Id, Id)> {
        match owner {
            Owner::Window => self.window_tab,
            Owner::Pane(i) => self.slots[i].tab,
        }
    }

    /// The Tab order of the contexts: the panes placed before the window's content, the window, the panes after.
    fn cycle(&self) -> Vec<Owner> {
        let panes = |place| (0..self.slots.len()).filter(move |&i| self.slots[i].alive && self.slots[i].place == place).map(Owner::Pane);
        panes(Place::Before).chain([Owner::Window]).chain(panes(Place::After)).collect()
    }

    /// Delivers `event` to `owner`'s next pass, or to the window's events.
    fn send(&mut self, owner: Owner, event: Event, window_events: &mut Vec<Event>) {
        match owner {
            Owner::Window => window_events.push(event),
            Owner::Pane(i) => self.slots[i].events.push(event),
        }
    }

    /// Takes the keyboard from its owner. The window's memory is not current while another viewport's input is
    /// handled, so the window's surrender waits for its own pass.
    fn leave(&mut self, window: &Context) {
        if self.keyboard == Owner::Window {
            self.pending_surrender = true;
        } else {
            surrender(&self.ctx(window, self.keyboard));
        }
    }

    /// Gives keyboard focus to `to`, on the first or last widget of its Tab order.
    fn move_focus(&mut self, window: &Context, to: Owner, first: bool) {
        self.leave(window);
        if let Some((a, b)) = self.tab_ends(to) {
            let focus = if first { a } else { b };
            if to == Owner::Window {
                self.pending_focus = Some(focus);
            } else {
                self.ctx(window, to).memory_mut(|m| m.request_focus(focus));
            }
        }
        self.keyboard = to;
    }

    /// Where a Tab press goes: `None` when it moves focus to another context.
    fn tab(&mut self, window: &Context, back: bool) -> Option<Owner> {
        let here = self.keyboard;
        let focused = if here == Owner::Window && self.viewport != ViewportId::ROOT {
            self.window_focus
        } else {
            self.ctx(window, here).memory(|m| m.focused())
        };
        let at_end = match self.tab_ends(here) {
            None => true,
            Some((first, last)) => focused.is_some() && focused == Some(if back { first } else { last }),
        };
        // With nothing focused in the window, egui's own Tab picks its first widget, if it has one.
        if !at_end || (here == Owner::Window && focused.is_none() && self.tab_ends(here).is_some()) {
            return Some(here);
        }
        let cycle = self.cycle();
        let at = cycle.iter().position(|o| *o == here)?;
        let n = cycle.len();
        let next = (1..n).map(|k| cycle[if back { (at + n - k) % n } else { (at + k) % n }]).find(|o| self.tab_ends(*o).is_some());
        // With no other context to go to, Tab stays here and wraps round.
        let Some(next) = next else { return Some(here) };
        self.move_focus(window, next, !back);
        None
    }
}

/// A part of the window drawn by its own context at its own zoom. See the [module docs](self).
pub struct Pane {
    ctx: Context,
    shared: Arc<Mutex<Shared>>,
    index: usize,
}

/// Where the panes of `viewport` are kept in the window context's data.
fn shared_id(viewport: ViewportId) -> Id {
    Id::unique(("craft-window panes", viewport))
}

/// The panes of `viewport`, if it has any.
fn shared_of(ctx: &Context, viewport: ViewportId) -> Option<Arc<Mutex<Shared>>> {
    ctx.data(|d| d.get_temp(shared_id(viewport)))
}

/// A place in no context's layers, where a click is one elsewhere.
const ELSEWHERE: Pos2 = Pos2::new(-1.0e5, -1.0e5);

fn lock(shared: &Mutex<Shared>) -> MutexGuard<'_, Shared> {
    shared.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Pane {
    /// Makes a pane for the viewport of `window` being drawn, named `name` (unique in the window), coming at
    /// `place` in the window's Tab order and accessibility tree. A window can have several panes; one made later
    /// lies over one made earlier.
    pub fn new(window: &Context, name: &str, place: Place) -> Self {
        let ctx = Context::default();
        // The pane's zoom is the app's choice, made in `show`; egui's own zoom keys would fight it.
        ctx.options_mut(|o| {
            o.zoom_with_keyboard = false;
            o.quit_shortcuts.clear();
        });
        ctx.enable_accesskit();
        let host = window.clone();
        let viewport = window.viewport_id();
        // Repaints the pane's own window, whichever viewport's pass is running when the pane asks.
        ctx.set_request_repaint_callback(move |info| host.request_repaint_after_for(info.delay, viewport));
        let shared = window.data_mut(|d| d.get_temp_mut_or_insert_with(shared_id(viewport), || Arc::new(Mutex::new(Shared::default()))).clone());
        // egui keeps one plugin of a type per context: the first pane adds it, and it serves every viewport's panes.
        window.add_plugin(Plugin::default());
        let index = {
            let mut shared = lock(&shared);
            shared.slots.push(Slot {
                ctx: ctx.clone(),
                alive: true,
                place,
                salt: Id::unique(("craft-window pane", name)),
                label: String::new(),
                ppp: 1.0,
                strip: None,
                origin: Pos2::ZERO,
                events: Vec::new(),
                tab: None,
                textures: HashMap::new(),
                nodes: HashMap::new(),
                out: None,
                manager: window.tex_manager(),
            });
            shared.slots.len() - 1
        };
        Self { ctx, shared, index }
    }

    /// Names the pane for screen readers ("Title bar", "Status bar"), in the language the app is drawn in.
    pub fn set_label(&self, label: &str) {
        let mut shared = lock(&self.shared);
        let slot = &mut shared.slots[self.index];
        if slot.label != label {
            label.clone_into(&mut slot.label);
        }
    }

    /// The pane's own context, to give it the app's fonts, style and theme.
    pub fn context(&self) -> &Context {
        &self.ctx
    }

    /// Runs the pane's UI for this pass of `window` at `zoom` over the window's native scale, and draws it over
    /// the window when the pass ends. The pane's top left corner is at `origin` (window points) and it reaches the
    /// window's bottom right corner; `strip` (pane points) is where it always takes the pointer.
    /// Call it in every pass of the pane's viewport. `add_contents` runs again if the pane's pass is discarded.
    pub fn show(&self, window: &Context, zoom: f32, origin: Pos2, strip: Rect, mut add_contents: impl FnMut(&mut Ui)) {
        let native = window.native_pixels_per_point().unwrap_or(1.0);
        let window_ppp = window.pixels_per_point();
        let pane_ppp = native * zoom;
        let scale = pane_ppp / window_ppp;
        let size = (window.viewport_rect().max - origin) / scale;
        let mut info = window.input(|i| i.viewport().clone());
        info.native_pixels_per_point = Some(native);
        let mut raw = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size)),
            time: window.input(|i| Some(i.time)),
            max_texture_side: window.input(|i| Some(i.max_texture_side)),
            focused: window.input(|i| i.focused),
            system_theme: window.system_theme(),
            ..Default::default()
        };
        raw.viewports.insert(ViewportId::ROOT, info);
        {
            let mut shared = lock(&self.shared);
            let slot = &mut shared.slots[self.index];
            slot.ppp = pane_ppp;
            slot.strip = Some(strip);
            slot.origin = origin;
            raw.events = std::mem::take(&mut slot.events);
        }
        // Set at once: `set_zoom_factor` would rescale last pass's screen rect over the one given here.
        if self.ctx.zoom_factor() != zoom {
            self.ctx.options_mut(|o| o.zoom_factor = zoom);
        }
        let (surrender_window, focus_window) = {
            let mut shared = lock(&self.shared);
            shared.viewport = window.viewport_id();
            (std::mem::take(&mut shared.pending_surrender), shared.pending_focus.take())
        };
        if surrender_window || focus_window.is_some() {
            window.memory_mut(|m| {
                if surrender_window && let Some(id) = m.focused() {
                    m.surrender_focus(id);
                }
                if let Some(id) = focus_window {
                    m.request_focus(id);
                }
            });
        }
        let out = self.ctx.run_ui(raw, |ui| add_contents(ui));
        let tab = self.ctx.memory(|m| tab_ends(m.focus_candidates()));
        let mut shared = lock(&self.shared);
        let slot = &mut shared.slots[self.index];
        slot.tab = tab;
        let shapes = self.composite(window, slot, out.textures_delta, out.shapes, out.pixels_per_point, origin, scale);
        let mut viewport_output = out.viewport_output;
        let bounds = strip.intersect(Rect::from_min_size(Pos2::ZERO, size));
        slot.out =
            Some(PaneOutput { shapes, platform: out.platform_output, viewport: viewport_output.remove(&ViewportId::ROOT), origin, scale, bounds });
    }

    /// Hands the pane's textures to the window and turns its shapes into meshes in window points.
    #[expect(clippy::too_many_arguments)]
    fn composite(
        &self,
        window: &Context,
        slot: &mut Slot,
        mut textures: egui::TexturesDelta,
        shapes: Vec<ClippedShape>,
        pane_ppp: f32,
        origin: Pos2,
        scale: f32,
    ) -> Vec<ClippedShape> {
        let manager = window.tex_manager();
        let mut manager = manager.write();
        for (id, deltas) in textures.set.drain() {
            for delta in deltas {
                match slot.textures.get(&id) {
                    Some(&mapped) => manager.set(mapped, delta),
                    None if delta.pos.is_none() => {
                        let mapped = manager.alloc(format!("pane {id:?}"), delta.image, delta.options);
                        slot.textures.insert(id, mapped);
                    }
                    None => {}
                }
            }
        }
        drop(manager);
        let to_window = |p: Pos2| origin + p.to_vec2() * scale;
        let rect = |r: Rect| Rect::from_min_max(to_window(r.min), to_window(r.max));
        let meshes = self
            .ctx
            .tessellate(shapes, pane_ppp)
            .into_iter()
            .filter_map(|clipped| {
                // shortcut: paint callbacks are dropped; a pane that draws with the GPU needs them forwarded.
                let Primitive::Mesh(mut mesh) = clipped.primitive else { return None };
                mesh.texture_id = *slot.textures.get(&mesh.texture_id)?;
                for v in &mut mesh.vertices {
                    v.pos = to_window(v.pos);
                }
                Some(ClippedShape {
                    clip_rect: rect(clipped.clip_rect),
                    shape: Shape::mesh(mesh),
                    transform_after_tessellation: egui::emath::TSTransform::IDENTITY,
                })
            })
            .collect();
        // After the meshes: a texture freed in this pass may still be drawn in it.
        let mut manager = slot.manager.write();
        for id in std::mem::take(&mut textures.free) {
            if let Some(mapped) = slot.textures.remove(&id) {
                manager.free(mapped);
            }
        }
        meshes
    }
}

impl Drop for Pane {
    fn drop(&mut self) {
        let mut shared = lock(&self.shared);
        let index = self.index;
        if let Some(slot) = shared.slots.get_mut(index) {
            slot.alive = false;
            slot.out = None;
            let mut manager = slot.manager.write();
            for (_, mapped) in slot.textures.drain() {
                manager.free(mapped);
            }
            drop(manager);
            // The pane's context holds the window's in its repaint callback; let both go.
            slot.ctx = Context::default();
            slot.events = Vec::new();
            slot.nodes = HashMap::new();
            slot.tab = None;
        }
        let shared = &mut *shared;
        for owner in [&mut shared.hover, &mut shared.keyboard] {
            if *owner == Owner::Pane(index) {
                *owner = Owner::Window;
            }
        }
        if shared.capture == Some(Owner::Pane(index)) {
            shared.capture = None;
        }
    }
}

/// The first and last ids of a Tab order.
fn tab_ends(candidates: &[egui::FocusCandidate]) -> Option<(Id, Id)> {
    Some((candidates.first()?.id, candidates.last()?.id))
}

fn surrender(ctx: &Context) {
    ctx.memory_mut(|m| {
        if let Some(id) = m.focused() {
            m.surrender_focus(id);
        }
    });
}

/// The window context's side of its panes: routes each viewport's input to its panes before the pass and merges
/// their output after it.
#[derive(Default)]
struct Plugin {
    /// The viewports whose passes are running, innermost last: by the output hook egui has already left the
    /// pass, so `Context::viewport_id` names an immediate viewport's parent.
    passes: Vec<ViewportId>,
}

impl egui::plugin::Plugin for Plugin {
    fn debug_name(&self) -> &'static str {
        "craft-window panes"
    }

    /// The window's focus, read in the child viewport's own pass: by the output hook egui has left it and
    /// restored the parent's memory.
    fn on_end_pass(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx();
        let viewport = ctx.viewport_id();
        if viewport == ViewportId::ROOT {
            return;
        }
        let Some(shared) = shared_of(ctx, viewport) else { return };
        let mut shared = lock(&shared);
        shared.window_tab = ctx.memory(|m| tab_ends(m.focus_candidates()));
        shared.window_focus = ctx.memory(|m| m.focused());
    }

    fn input_hook(&mut self, ctx: &Context, input: &mut RawInput) {
        self.passes.push(input.viewport_id);
        let Some(shared) = shared_of(ctx, input.viewport_id) else { return };
        let mut shared = lock(&shared);
        // The viewport's own scale: a child viewport may sit on a monitor of another scale than its parent.
        let native = input
            .viewports
            .get(&input.viewport_id)
            .and_then(|v| v.native_pixels_per_point)
            .unwrap_or_else(|| ctx.native_pixels_per_point().unwrap_or(1.0));
        let mut window_events = Vec::with_capacity(input.events.len());
        for event in input.events.drain(..) {
            let to = match &event {
                Event::PointerMoved(pos) => {
                    let to = shared.capture.unwrap_or_else(|| shared.under(ctx, *pos, native));
                    let from = shared.hover;
                    if to != from {
                        shared.send(from, Event::PointerGone, &mut window_events);
                        shared.hover = to;
                    }
                    to
                }
                Event::PointerButton { pos, pressed, .. } => {
                    // A press goes where it is; a release, to where the press went.
                    let here = shared.under(ctx, *pos, native);
                    let to = if *pressed { here } else { shared.capture.unwrap_or(here) };
                    if *pressed {
                        if shared.capture.is_none() && shared.keyboard != to {
                            shared.leave(ctx);
                            shared.keyboard = to;
                        }
                        if shared.capture.is_none()
                            && let Event::PointerButton { button, modifiers, .. } = &event
                        {
                            // egui closes a popup only on a click in its own context, so the others see one elsewhere.
                            let elsewhere = [
                                Event::PointerButton { pos: ELSEWHERE, button: *button, pressed: true, modifiers: *modifiers },
                                Event::PointerButton { pos: ELSEWHERE, button: *button, pressed: false, modifiers: *modifiers },
                                Event::PointerGone,
                            ];
                            let others =
                                [Owner::Window].into_iter().chain((0..shared.slots.len()).filter(|&i| shared.slots[i].alive).map(Owner::Pane));
                            for owner in others.filter(|&o| o != to).collect::<Vec<_>>() {
                                for e in &elsewhere {
                                    shared.send(owner, e.clone(), &mut window_events);
                                }
                            }
                        }
                        shared.capture = Some(to);
                    } else {
                        // shortcut: one button at a time; a chord released in another order ends the capture early.
                        shared.capture = None;
                        // The wheel goes where the pointer is now.
                        if here != shared.hover {
                            let from = std::mem::replace(&mut shared.hover, here);
                            shared.send(from, Event::PointerGone, &mut window_events);
                            // and needs a position there to scroll.
                            let at = match here {
                                Owner::Window => *pos,
                                Owner::Pane(i) => shared.slots[i].to_pane(ctx, *pos, native),
                            };
                            shared.send(here, Event::PointerMoved(at), &mut window_events);
                        }
                    }
                    to
                }
                Event::MouseWheel { .. } => shared.hover,
                Event::PointerGone => {
                    shared.capture = None;
                    let hover = std::mem::take(&mut shared.hover);
                    shared.send(hover, Event::PointerGone, &mut window_events);
                    continue;
                }
                Event::WindowFocused(_) | Event::SystemTheme(_) | Event::ModifiersChanged(_) => {
                    for slot in shared.slots.iter_mut().filter(|s| s.alive) {
                        slot.events.push(event.clone());
                    }
                    Owner::Window
                }
                Event::Key { key: Key::Tab, pressed, modifiers, .. }
                    if (modifiers.is_none() || *modifiers == Modifiers::SHIFT)
                        // A widget that keeps Tab (a code editor) gets it.
                        && !shared.ctx(ctx, shared.keyboard).memory(|m| m.focus_lock_filter()).is_some_and(|f| f.tab) =>
                {
                    if *pressed {
                        match shared.tab(ctx, modifiers.shift) {
                            Some(to) => to,
                            None => continue,
                        }
                    } else {
                        shared.keyboard
                    }
                }
                // The window's shortcuts work wherever the focus is.
                Event::Key { modifiers, .. } if modifiers.command => Owner::Window,
                // A pane with nothing focused (pressed on to drag the window) leaves the keys to the window.
                Event::Key { .. } | Event::Text(_) | Event::Copy | Event::Cut | Event::Paste(_) | Event::Ime(_) => match shared.keyboard {
                    Owner::Pane(i) if shared.slots[i].ctx.memory(|m| m.focused()).is_none() => Owner::Window,
                    owner => owner,
                },
                Event::AccessKitActionRequest(request) => {
                    let found = shared
                        .slots
                        .iter()
                        .enumerate()
                        .filter(|(_, s)| s.alive)
                        .find_map(|(i, s)| s.nodes.get(&request.target_node).map(|n| (i, *n)));
                    match found {
                        Some((i, node)) => {
                            // `focusable` holds the merged tree's ids, so it is asked before the id turns pane-local.
                            if request.action == accesskit::Action::Focus
                                && shared.keyboard != Owner::Pane(i)
                                && shared.focusable.contains(&request.target_node)
                            {
                                shared.leave(ctx);
                                shared.keyboard = Owner::Pane(i);
                            }
                            let mut request = request.clone();
                            request.target_node = node;
                            shared.slots[i].events.push(Event::AccessKitActionRequest(request));
                            continue;
                        }
                        None => {
                            if request.action == accesskit::Action::Focus
                                && shared.keyboard != Owner::Window
                                && shared.focusable.contains(&request.target_node)
                            {
                                shared.leave(ctx);
                                shared.keyboard = Owner::Window;
                            }
                            Owner::Window
                        }
                    }
                }
                // shortcut: touches, pinches and drops stay with the window; a pane that scrolls by touch needs them.
                _ => Owner::Window,
            };
            let event = match (to, event) {
                (Owner::Window, event) => event,
                (Owner::Pane(i), Event::PointerMoved(pos)) => Event::PointerMoved(shared.slots[i].to_pane(ctx, pos, native)),
                (Owner::Pane(i), Event::PointerButton { pos, button, pressed, modifiers }) => {
                    Event::PointerButton { pos: shared.slots[i].to_pane(ctx, pos, native), button, pressed, modifiers }
                }
                (Owner::Pane(i), Event::MouseWheel { unit, delta, phase, source, modifiers }) => {
                    let window_ppp = native * ctx.zoom_factor();
                    let delta = if unit == egui::MouseWheelUnit::Point { delta * window_ppp / shared.slots[i].ppp } else { delta };
                    Event::MouseWheel { unit, delta, phase, source, modifiers }
                }
                (_, event) => event,
            };
            shared.send(to, event, &mut window_events);
        }
        input.events = window_events;
    }

    fn output_hook(&mut self, ctx: &Context, output: &mut FullOutput) {
        let Some(viewport_id) = self.passes.pop() else { return };
        let Some(shared) = shared_of(ctx, viewport_id) else { return };
        let mut shared = lock(&shared);
        // A child viewport's Tab ends were read in its own pass (`on_end_pass`); here egui holds its parent's memory.
        if viewport_id == ViewportId::ROOT {
            shared.window_tab = ctx.memory(|m| tab_ends(m.focus_candidates()));
        }
        let (hover, capture, keyboard) = (shared.hover, shared.capture, shared.keyboard);
        let mut drag = false;
        // Panes placed before the window's content come first among the root's children, in their order.
        let mut before = 0;
        for (i, slot) in shared.slots.iter_mut().enumerate() {
            let Some(pane) = slot.out.take() else { continue };
            output.shapes.extend(pane.shapes);
            let to_window = |r: Rect| Rect::from_min_max(pane.origin + r.min.to_vec2() * pane.scale, pane.origin + r.max.to_vec2() * pane.scale);
            let platform = &mut output.platform_output;
            if hover == Owner::Pane(i) || capture == Some(Owner::Pane(i)) {
                platform.cursor_icon = pane.platform.cursor_icon;
                platform.cursor_image = pane.platform.cursor_image.clone();
            }
            if keyboard == Owner::Pane(i)
                && let Some(mut ime) = pane.platform.ime
            {
                ime.rect = to_window(ime.rect);
                ime.cursor_rect = to_window(ime.cursor_rect);
                ime.owner = slot.salt.with(ime.owner);
                platform.ime = Some(ime);
            }
            platform.commands.extend(pane.platform.commands);
            if let Some(viewport) = pane.viewport
                && let Some(root) = output.viewport_output.get_mut(&viewport_id)
            {
                // The system takes the pointer for a window drag and may never report the release.
                if viewport.commands.iter().any(|c| matches!(c, egui::ViewportCommand::StartDrag)) {
                    drag = true;
                    // so end the pane's presses here: egui keeps a button down until it sees it go up.
                    let (pos, modifiers, down) = slot.ctx.input(|i| {
                        let down =
                            [PointerButton::Primary, PointerButton::Secondary, PointerButton::Middle, PointerButton::Extra1, PointerButton::Extra2]
                                .into_iter()
                                .filter(|&b| i.pointer.button_down(b))
                                .collect::<Vec<_>>();
                        (i.pointer.latest_pos().unwrap_or_default(), i.modifiers, down)
                    });
                    // Moving beyond a click's reach first, so the release isn't a click.
                    let pos = pos + egui::Vec2::splat(slot.ctx.options(|o| o.input_options.max_click_dist) + 1.0);
                    slot.events.push(Event::PointerMoved(pos));
                    for button in down {
                        slot.events.push(Event::PointerButton { pos, button, pressed: false, modifiers });
                    }
                    slot.events.push(Event::PointerGone);
                }
                root.commands.extend(viewport.commands);
                root.repaint_delay = root.repaint_delay.min(viewport.repaint_delay);
            }
            if let (Some(window_tree), Some(pane_tree)) = (output.platform_output.accesskit_update.as_mut(), pane.platform.accesskit_update) {
                let place = (pane.origin, pane.scale, pane.bounds);
                let at = (slot.place == Place::Before).then(|| {
                    before += 1;
                    before - 1
                });
                slot.nodes = merge_tree(window_tree, pane_tree, (slot.salt, &slot.label), place, at, keyboard == Owner::Pane(i));
            }
        }
        if drag {
            shared.capture = None;
        }
        // egui ignores a Focus on a node it doesn't know or that is disabled, so such a request leaves the keyboard.
        shared.focusable = output
            .platform_output
            .accesskit_update
            .iter()
            .flat_map(|t| &t.nodes)
            .filter(|(_, n)| n.supports_action(accesskit::Action::Focus) && !n.is_disabled())
            .map(|(id, _)| *id)
            .collect();
    }
}

/// Puts `pane`'s nodes under the root of `window`, as its child number `at` or, with `None`, its last child, and
/// returns window node → pane node.
fn merge_tree(
    window: &mut accesskit::TreeUpdate,
    pane: accesskit::TreeUpdate,
    (salt, label): (Id, &str),
    (origin, scale, b): (Pos2, f32, Rect),
    at: Option<usize>,
    focused: bool,
) -> HashMap<NodeId, NodeId> {
    let map = |n: NodeId| NodeId(salt.with(n.0).value());
    let Some(pane_root) = pane.tree.map(|t| t.root) else { return HashMap::new() };
    let mut back = HashMap::with_capacity(pane.nodes.len());
    for (id, mut node) in pane.nodes {
        remap_relations(&mut node, map);
        if id == pane_root {
            node.set_role(accesskit::Role::Pane);
            if !label.is_empty() {
                node.set_label(label);
            }
            node.set_bounds(accesskit::Rect::new(f64::from(b.min.x), f64::from(b.min.y), f64::from(b.max.x), f64::from(b.max.y)));
            node.set_transform(accesskit::Affine::translate((f64::from(origin.x), f64::from(origin.y))) * accesskit::Affine::scale(f64::from(scale)));
        }
        back.insert(map(id), id);
        window.nodes.push((map(id), node));
    }
    let window_root = window.tree.as_ref().map(|t| t.root);
    if let Some((_, root)) = window.nodes.iter_mut().find(|(id, _)| Some(*id) == window_root) {
        let mut children: Vec<NodeId> = root.children().to_vec();
        children.insert(at.unwrap_or(children.len()).min(children.len()), map(pane_root));
        root.set_children(children);
    }
    if focused && pane.focus != pane_root {
        window.focus = map(pane.focus);
    }
    back
}

/// Points every relation of `node` to other nodes at the window's ids for them.
fn remap_relations(node: &mut accesskit::Node, map: impl Fn(NodeId) -> NodeId) {
    macro_rules! lists {
        ($($get:ident $set:ident),*) => {$(
            if !node.$get().is_empty() {
                let ids: Vec<NodeId> = node.$get().iter().copied().map(&map).collect();
                node.$set(ids);
            }
        )*};
    }
    macro_rules! single {
        ($($get:ident $set:ident),*) => {$(
            if let Some(id) = node.$get() {
                node.$set(map(id));
            }
        )*};
    }
    lists!(children set_children, controls set_controls, details set_details, described_by set_described_by,
        flow_to set_flow_to, labelled_by set_labelled_by, owns set_owns, radio_group set_radio_group);
    single!(active_descendant set_active_descendant, error_message set_error_message,
        in_page_link_target set_in_page_link_target, member_of set_member_of, next_on_line set_next_on_line,
        previous_on_line set_previous_on_line, popup_for set_popup_for);
    if let Some(&selection) = node.text_selection() {
        let at = |p: accesskit::TextPosition| accesskit::TextPosition { node: map(p.node), ..p };
        node.set_text_selection(accesskit::TextSelection { anchor: at(selection.anchor), focus: at(selection.focus) });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::Vec2;
    use std::iter::once;

    /// A window 800 × 600 pixels at `zoom`, with a "Title" pane at zoom 1 over its top 40 pixels, a "Status" pane
    /// at zoom 1 over its bottom 30 pixels, and a "Page" button of its own between them.
    struct Window {
        ctx: Context,
        /// The panes of each viewport, made in its own pass as an app makes them.
        panes: HashMap<ViewportId, (Pane, Pane)>,
        clicked: Vec<&'static str>,
        /// Whether a press on "Title" starts a window drag.
        drag: bool,
        /// The viewport whose pass runs, and the monitor scale it sits on.
        viewport: ViewportId,
        native: f32,
    }

    impl Window {
        fn new(zoom: f32) -> Self {
            let ctx = Context::default();
            ctx.enable_accesskit();
            ctx.set_zoom_factor(zoom);
            let title = Pane::new(&ctx, "title", Place::Before);
            title.set_label("Title bar");
            let status = Pane::new(&ctx, "status", Place::After);
            Self {
                ctx,
                panes: HashMap::from([(ViewportId::ROOT, (title, status))]),
                clicked: Vec::new(),
                drag: false,
                viewport: ViewportId::ROOT,
                native: 1.0,
            }
        }

        fn title(&self) -> &Pane {
            &self.panes[&ViewportId::ROOT].0
        }

        fn status(&self) -> &Pane {
            &self.panes[&ViewportId::ROOT].1
        }

        fn frame(&mut self, events: Vec<Event>) -> FullOutput {
            self.frame_in(events, self.viewport, self.native)
        }

        fn frame_in(&mut self, events: Vec<Event>, viewport: ViewportId, native: f32) -> FullOutput {
            let viewports = once((viewport, egui::ViewportInfo { native_pixels_per_point: Some(native), ..Default::default() })).collect();
            let raw = RawInput {
                viewport_id: viewport,
                viewports,
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(800.0, 600.0) / self.ctx.zoom_factor())),
                events,
                ..Default::default()
            };
            let (panes, clicked, drag) = (&mut self.panes, &mut self.clicked, self.drag);
            let mut out = self.ctx.run_ui(raw, |ui| {
                let (title, status) = panes.entry(viewport).or_insert_with(|| {
                    let title = Pane::new(ui.ctx(), "title", Place::Before);
                    title.set_label("Title bar");
                    (title, Pane::new(ui.ctx(), "status", Place::After))
                });
                let ppp = ui.ctx().pixels_per_point();
                let top = ui.max_rect().min;
                title.show(ui.ctx(), 1.0, top, Rect::from_min_size(Pos2::ZERO, egui::vec2(800.0, 40.0)), |ui| {
                    let button = ui.button("Title");
                    if button.clicked() {
                        clicked.push("Title");
                    }
                    if drag && button.is_pointer_button_down_on() {
                        ui.ctx().send_viewport_cmd(egui::ViewportCommand::StartDrag);
                    }
                });
                let bottom = egui::pos2(top.x, 570.0 / ppp);
                status.show(ui.ctx(), 1.0, bottom, Rect::from_min_size(Pos2::ZERO, egui::vec2(800.0, 30.0)), |ui| {
                    if ui.button("Status").clicked() {
                        clicked.push("Status");
                    }
                });
                // The title's 40 pixels, in window points.
                ui.add_space(40.0 / ppp + 20.0);
                // Its own id scope, so no page id equals a pane's own id for its widget.
                ui.push_id("page", |ui| {
                    if ui.button("Page").clicked() {
                        clicked.push("Page");
                    }
                    ui.add_enabled(false, egui::Button::new("Off"));
                });
            });
            // No painter here.
            out.textures_delta.clear();
            out
        }

        /// Where the node labelled `label` is, in window points, from the window's accessibility tree.
        fn find(&mut self, label: &str) -> Rect {
            let out = self.frame(Vec::new());
            let tree = out.platform_output.accesskit_update.unwrap_or_else(|| accesskit::TreeUpdate {
                nodes: Vec::new(),
                tree: None,
                tree_id: accesskit::TreeId::ROOT,
                focus: NodeId(0),
            });
            let parent: HashMap<NodeId, NodeId> = tree.nodes.iter().flat_map(|(id, n)| n.children().iter().map(move |c| (*c, *id))).collect();
            let nodes: HashMap<NodeId, &accesskit::Node> = tree.nodes.iter().map(|(id, n)| (*id, n)).collect();
            let Some((mut id, node)) = tree.nodes.iter().find(|(_, n)| n.label() == Some(label)).map(|(id, n)| (*id, n)) else {
                return Rect::NOTHING;
            };
            let b = node.bounds().unwrap_or_default();
            let mut affine = accesskit::Affine::IDENTITY;
            while let Some(&p) = parent.get(&id) {
                // Up to the window's root, whose transform turns points into pixels.
                if parent.contains_key(&p)
                    && let Some(t) = nodes[&p].transform()
                {
                    affine = *t * affine;
                }
                id = p;
            }
            let r = affine.transform_rect_bbox(b);
            Rect::from_min_max(egui::pos2(r.x0 as f32, r.y0 as f32), egui::pos2(r.x1 as f32, r.y1 as f32))
        }

        fn click(&mut self, label: &str) {
            let at = self.find(label).center();
            self.click_at(at);
        }

        fn click_at(&mut self, at: Pos2) {
            let press = |pressed| Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
            self.frame(vec![Event::PointerMoved(at)]);
            self.frame(vec![press(true)]);
            self.frame(vec![press(false)]);
            self.frame(Vec::new());
        }

        /// The size in pixels of what the panes draw.
        fn pane_pixels(&mut self) -> Vec2 {
            let out = self.frame(Vec::new());
            let shared = lock(&self.title().shared);
            let mapped: Vec<TextureId> = shared.slots.iter().flat_map(|s| s.textures.values().copied()).collect();
            drop(shared);
            let mut bounds = Rect::NOTHING;
            for shape in &out.shapes {
                if let Shape::Mesh(mesh) = &shape.shape
                    && mapped.contains(&mesh.texture_id)
                {
                    for v in &mesh.vertices {
                        bounds.extend_with(v.pos);
                    }
                }
            }
            bounds.size() * out.pixels_per_point
        }
    }

    #[test]
    fn panes_keep_their_pixel_size_and_their_clicks_when_the_window_zooms() {
        let mut sizes = Vec::new();
        for zoom in [1.0, 2.0, 0.5] {
            let mut w = Window::new(zoom);
            for _ in 0..3 {
                w.frame(Vec::new());
            }
            sizes.push(w.pane_pixels());
            for label in ["Title", "Status"] {
                assert!(w.find(label).is_positive(), "the {label} pane's button is in the window's tree at zoom {zoom}");
            }
            for label in ["Title", "Page", "Status"] {
                w.click(label);
            }
            assert_eq!(w.clicked, ["Title", "Page", "Status"], "each click lands in its own context at zoom {zoom}");
        }
        assert!(sizes.iter().all(|s| (*s - sizes[0]).length() < 0.5 && s.y > 500.0), "the panes draw at the same pixel size: {sizes:?}");
    }

    #[test]
    fn a_child_viewport_at_another_scale_takes_its_own_pointer_events() {
        let mut w = Window::new(1.0);
        // The parent window sits on a 2× monitor; its child viewport opened on a 1× one.
        w.native = 2.0;
        for _ in 0..3 {
            w.frame(Vec::new());
        }
        w.native = 1.0;
        w.viewport = ViewportId::from_hash_of("child");
        let at = egui::pos2(20.0, 10.0);
        let press = |pressed| Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
        w.frame(vec![Event::PointerMoved(at)]);
        w.frame(vec![press(true)]);
        w.frame(vec![press(false)]);
        w.frame(Vec::new());
        assert_eq!(w.clicked, ["Title"], "the child viewport's scale maps the pointer onto its pane");
    }

    #[test]
    fn tab_stays_in_a_child_viewport() {
        let mut w = Window::new(1.0);
        w.viewport = ViewportId::from_hash_of("child");
        for _ in 0..3 {
            w.frame(Vec::new());
        }
        let tab = |shift| Event::Key {
            key: Key::Tab,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: if shift { Modifiers::SHIFT } else { Modifiers::NONE },
        };
        let focused = |w: &mut Window| {
            let out = w.frame(Vec::new());
            let tree = out.platform_output.accesskit_update.expect("accesskit is on");
            tree.nodes.iter().find(|(id, _)| *id == tree.focus).and_then(|(_, n)| n.label().map(str::to_owned))
        };
        w.frame(vec![tab(false)]);
        assert_eq!(focused(&mut w).as_deref(), Some("Page"), "Tab reaches the child viewport's page");
        w.frame(vec![tab(true)]);
        assert_eq!(focused(&mut w).as_deref(), Some("Title"), "Shift+Tab goes on to the child's title");
        w.frame(vec![tab(false)]);
        assert_eq!(focused(&mut w).as_deref(), Some("Page"), "the wrap from the child's title stays in the child viewport's memory");
    }

    #[test]
    fn tab_goes_round_the_title_the_page_and_the_status_bar() {
        let mut w = Window::new(2.0);
        for _ in 0..3 {
            w.frame(Vec::new());
        }
        let tab = |shift| Event::Key {
            key: Key::Tab,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: if shift { Modifiers::SHIFT } else { Modifiers::NONE },
        };
        let mut focused = Vec::new();
        for shift in [false, false, false, false, true] {
            w.frame(vec![tab(shift)]);
            let out = w.frame(Vec::new());
            let tree = out.platform_output.accesskit_update.expect("accesskit is on");
            let label = tree.nodes.iter().find(|(id, _)| *id == tree.focus).and_then(|(_, n)| n.label().map(str::to_owned));
            focused.push(label.unwrap_or_default());
        }
        assert_eq!(focused, ["Page", "Status", "Title", "Page", "Title"], "Tab goes round the three contexts, Shift+Tab back");
        // The tree reads in the same order.
        let out = w.frame(Vec::new());
        let tree = out.platform_output.accesskit_update.expect("accesskit is on");
        let root = tree.tree.map(|t| t.root);
        let order: Vec<accesskit::Role> = tree
            .nodes
            .iter()
            .find(|(id, _)| Some(*id) == root)
            .map(|(_, n)| n.children().iter().filter_map(|c| tree.nodes.iter().find(|(id, _)| id == c)).map(|(_, n)| n.role()).collect())
            .unwrap_or_default();
        assert_eq!(order.first(), Some(&accesskit::Role::Pane), "the title pane reads first: {order:?}");
        assert_eq!(order.last(), Some(&accesskit::Role::Pane), "the status pane reads last: {order:?}");
    }

    #[test]
    fn a_pane_reads_with_its_name_and_its_links_name_window_nodes() {
        let mut w = Window::new(1.0);
        for _ in 0..3 {
            w.frame(Vec::new());
        }
        let out = w.frame(Vec::new());
        let tree = out.platform_output.accesskit_update.expect("accesskit is on");
        let panes: Vec<Option<&str>> = tree.nodes.iter().filter(|(_, n)| n.role() == accesskit::Role::Pane).map(|(_, n)| n.label()).collect();
        assert_eq!(panes, [Some("Title bar"), None], "the title pane is named by the app, the status pane isn't");

        let mut node = accesskit::Node::new(accesskit::Role::ComboBox);
        node.set_controls(vec![NodeId(1)]);
        node.set_active_descendant(NodeId(2));
        node.set_described_by(vec![NodeId(3)]);
        remap_relations(&mut node, |n| NodeId(n.0 + 100));
        assert_eq!(node.controls(), [NodeId(101)]);
        assert_eq!(node.active_descendant(), Some(NodeId(102)));
        assert_eq!(node.described_by(), [NodeId(103)]);
        assert!(node.children().is_empty() && node.owns().is_empty(), "relations the node didn't have stay empty");

        let mut field = accesskit::Node::new(accesskit::Role::TextInput);
        let at = |node, character_index| accesskit::TextPosition { node: NodeId(node), character_index };
        field.set_text_selection(accesskit::TextSelection { anchor: at(4, 1), focus: at(5, 3) });
        remap_relations(&mut field, |n| NodeId(n.0 + 100));
        assert_eq!(
            field.text_selection(),
            Some(&accesskit::TextSelection { anchor: at(104, 1), focus: at(105, 3) }),
            "a caret names the pane's text runs"
        );
    }

    #[test]
    fn a_screen_reader_focus_takes_the_keyboard_only_to_a_node_the_window_has() {
        let mut w = Window::new(1.0);
        for _ in 0..3 {
            w.frame(Vec::new());
        }
        let focus = |target_node| {
            Event::AccessKitActionRequest(accesskit::ActionRequest {
                action: accesskit::Action::Focus,
                target_tree: accesskit::TreeId::ROOT,
                target_node,
                data: None,
            })
        };
        let node = |w: &mut Window, label: &str| {
            let tree = w.frame(Vec::new()).platform_output.accesskit_update.expect("accesskit is on");
            tree.nodes.iter().find(|(_, n)| n.label() == Some(label)).map(|(id, _)| *id).expect("labelled node")
        };
        let keyboard = |w: &Window| lock(&w.title().shared).keyboard;
        let page = node(&mut w, "Page");
        w.frame(vec![focus(page)]);
        assert_eq!(keyboard(&w), Owner::Window, "a focus on the page's button gives the window the keyboard");
        let title = node(&mut w, "Title");
        w.frame(vec![focus(title)]);
        let on_title = keyboard(&w);
        assert_ne!(on_title, Owner::Window, "a focus on the title's button gives it the keyboard");
        w.frame(vec![focus(NodeId(u64::MAX))]);
        assert_eq!(keyboard(&w), on_title, "a focus on an unknown node leaves the keyboard where it is");
        let off = node(&mut w, "Off");
        w.frame(vec![focus(off)]);
        assert_eq!(keyboard(&w), on_title, "a focus on a disabled button leaves the keyboard where it is");
    }

    #[test]
    fn a_pane_sees_the_modifiers_held_over_the_window() {
        let mut w = Window::new(1.0);
        w.frame(vec![Event::ModifiersChanged(Modifiers::SHIFT)]);
        w.frame(Vec::new());
        assert!(w.title().context().input(|i| i.modifiers.shift), "Shift reaches the title pane");
        w.frame(vec![Event::ModifiersChanged(Modifiers::NONE)]);
        w.frame(Vec::new());
        assert!(!w.title().context().input(|i| i.modifiers.shift), "and so does its release");
    }

    #[test]
    fn a_window_drag_from_a_pane_ends_the_panes_press() {
        let mut w = Window::new(1.0);
        w.drag = true;
        let at = w.find("Title").center();
        w.frame(vec![Event::PointerMoved(at)]);
        w.frame(vec![Event::PointerButton { pos: at, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE }]);
        // The system keeps the release; the pane must not stay pressed.
        w.drag = false;
        w.frame(Vec::new());
        w.frame(Vec::new());
        assert!(!w.title().context().input(|i| i.pointer.any_down()), "the title pane's button is up after the drag");
        assert!(w.clicked.is_empty(), "and the drag isn't a click: {:?}", w.clicked);
    }

    #[test]
    fn a_press_in_one_context_is_a_click_elsewhere_in_the_others() {
        let mut w = Window::new(1.0);
        let at = w.find("Page").center();
        w.frame(vec![Event::PointerMoved(at)]);
        w.frame(vec![Event::PointerButton { pos: at, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE }]);
        for pane in [w.title(), w.status()] {
            assert!(pane.context().input(|i| i.pointer.any_click()), "a press on the page closes a pane's click-outside popup");
        }
        w.frame(vec![Event::PointerButton { pos: at, button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE }]);
        let at = w.find("Title").center();
        w.frame(vec![Event::PointerMoved(at)]);
        w.frame(vec![Event::PointerButton { pos: at, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE }]);
        assert!(w.ctx.input(|i| i.pointer.any_click()), "a press on the title closes the page's click-outside popup");
        assert!(!w.title().context().input(|i| i.pointer.any_click()), "the title gets only its own press");
    }

    #[test]
    fn keys_go_to_the_window_after_a_press_on_a_pane_with_nothing_focused() {
        let mut w = Window::new(1.0);
        w.click("Title");
        assert_eq!(lock(&w.title().shared).keyboard, Owner::Pane(0));
        let key = |pressed| Event::Key { key: Key::Escape, physical_key: None, pressed, repeat: false, modifiers: Modifiers::NONE };
        w.frame(vec![key(true)]);
        assert!(w.ctx.input(|i| i.key_pressed(Key::Escape)), "Escape reaches the window");
        w.frame(vec![key(false)]);
    }

    #[test]
    fn each_viewport_routes_only_its_own_panes_and_a_viewport_without_any_is_left_alone() {
        let ctx = Context::default();
        let (other, dialog) = (ViewportId::from_hash_of("other window"), ViewportId::from_hash_of("dialog"));
        let mut panes: HashMap<ViewportId, Pane> = HashMap::new();
        let mut clicked = Vec::new();
        let at = egui::pos2(10.0, 10.0);
        let mut frame = |viewport: ViewportId, events: Vec<Event>| {
            let mut raw = RawInput {
                viewport_id: viewport,
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(800.0, 600.0))),
                events,
                ..Default::default()
            };
            raw.viewports.insert(viewport, egui::ViewportInfo::default());
            let mut pressed = false;
            let mut out = ctx.run_ui(raw, |ui| {
                pressed = ui.input(|i| i.pointer.any_pressed());
                if viewport != dialog {
                    let pane = panes.entry(viewport).or_insert_with(|| Pane::new(ui.ctx(), "title", Place::Before));
                    pane.show(ui.ctx(), 1.0, Pos2::ZERO, Rect::from_min_size(Pos2::ZERO, egui::vec2(800.0, 40.0)), |ui| {
                        if ui.button("Title").clicked() {
                            clicked.push(viewport);
                        }
                    });
                }
            });
            out.textures_delta.clear();
            (out, pressed)
        };
        let press = |pressed| Event::PointerButton { pos: at, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
        for viewport in [ViewportId::ROOT, other] {
            frame(viewport, Vec::new());
        }
        for events in [vec![Event::PointerMoved(at)], vec![press(true)], vec![press(false)], Vec::new()] {
            frame(other, events);
        }
        let (out, pressed) = frame(dialog, vec![Event::PointerMoved(at), press(true)]);
        assert_eq!(clicked, vec![other], "the press clicks only the other window's own pane");
        assert!(pressed, "a viewport with no pane keeps its press");
        assert!(out.shapes.is_empty(), "and draws no pane");
        assert!(lock(&panes[&ViewportId::ROOT].shared).slots.iter().all(|s| s.events.is_empty()), "the root's pane gets none of it");
    }

    #[test]
    fn a_drag_in_an_immediate_viewports_pane_moves_that_window_not_its_parent() {
        use std::cell::RefCell;
        thread_local! {
            static CHILD: RefCell<Option<FullOutput>> = const { RefCell::new(None) };
        }
        let child = ViewportId::from_hash_of("second window");
        let ctx = Context::default();
        ctx.set_embed_viewports(false);
        Context::set_immediate_viewport_renderer(move |ctx, mut viewport| {
            let mut raw = RawInput { viewport_id: viewport.ids.this, ..Default::default() };
            raw.viewports.insert(viewport.ids.this, egui::ViewportInfo::default());
            let mut out = ctx.run_ui(raw, |ui| (viewport.viewport_ui_cb)(ui));
            out.textures_delta.clear();
            CHILD.with(|c| *c.borrow_mut() = Some(out));
        });
        let mut pane = None;
        let mut frame = |drag: bool| {
            let mut out = ctx.run_ui(RawInput::default(), |ui| {
                ui.ctx().show_viewport_immediate(child, egui::ViewportBuilder::default(), |ui, _| {
                    let pane = pane.get_or_insert_with(|| Pane::new(ui.ctx(), "title", Place::Before));
                    pane.show(ui.ctx(), 1.0, Pos2::ZERO, Rect::from_min_size(Pos2::ZERO, Vec2::new(800.0, 40.0)), |ui| {
                        if drag {
                            ui.ctx().send_viewport_cmd(egui::ViewportCommand::StartDrag);
                        }
                    });
                });
            });
            out.textures_delta.clear();
            out
        };
        // The first pane adds the plugin mid-pass; the drag comes in a later pass, as a real one does.
        frame(false);
        let parent = frame(true);
        let starts = |out: &FullOutput, id| {
            out.viewport_output.get(&id).is_some_and(|v| v.commands.iter().any(|c| matches!(c, egui::ViewportCommand::StartDrag)))
        };
        let child_out = CHILD.with(|c| c.borrow_mut().take()).expect("the child viewport ran");
        assert!(starts(&child_out, child), "the drag goes to the window whose title bar was dragged");
        assert!(!starts(&parent, ViewportId::ROOT), "and not to its parent");
    }
}
