//! The mount host (16.2): where steps 6 to 16 of a container run. `Inline` runs in the parent's `Ui`; the others
//! open a `Ui` of their own and call `pass` once for each pass that `Ui` gets.

use super::body::shown_placement;
use super::container::PaneEdge;
use super::overlay::{self, FloatPlace, Layer, Outside, Overlay, Place, ResizeEdges};
use super::run::{Host, HostCx, HostPass, Inline, ShowAt};
use super::{ContainerProps, Mount, ShellPane};
use crate::runtime::egui::areas;
use crate::runtime::egui::panels::{self, Edge};
use crate::runtime::env::{Env, Label, ShellEntry};
use crate::runtime::focus::FocusPolicy;
use crate::runtime::layout_memory;
use crate::runtime::memory::{MemoryStage, SaveKey, sub};
use crate::runtime::motion::{self, Presence};
use crate::runtime::overlay::CloseReason;
use crate::runtime::windows::{self, SizeOwner, ViewportOpen, WindowSpec};
use crate::style::BarRules;
use craft_behavior::ScopeKind;
use craft_behavior::overlay::MinWidth;
use egui::{Id, Pos2, Rect, Ui, Vec2};

/// The host a mount chose, and whether it shows the container fading out.
pub(super) struct Mounted {
    pub host: Box<dyn Host>,
    /// The container is closed and its layer is still fading: the body still shows, as it was.
    pub exiting: bool,
}

/// The host for `props.mount`. A layer-like mount of a closed container shows nothing once its exit fade ended.
/// `moving` is the rect a running drag of the container's move band puts its layer at in this pass; `gesture` is set
/// while any window gesture of the container runs (`Layer::gesture`).
pub(super) fn host(props: &ContainerProps, at: &HostCx<'_>, open: bool, title: &Label, moving: Option<Rect>, gesture: bool) -> Mounted {
    let ctx = at.ui.ctx();
    let layer = |overlay: &Overlay| {
        let presence = if at.ui.is_sizing_pass() {
            Presence { t: 1.0, visible: open, exiting: false }
        } else {
            let policy = overlay::layer_motion(ctx, overlay, at.env.motion);
            motion::layer_presence(ctx, sub(at.id, "presence"), props.owner.unwrap_or(at.id), policy, open, overlay.motion)
        };
        (presence.visible.then_some(presence.t), !open)
    };
    let closed = || Mounted { host: Box::new(ClosedHost { ended: None }), exiting: false };
    let full_window = |focus: FocusPolicy| match layer(&Overlay::full_window(focus)) {
        (Some(fade), exiting) => Mounted { host: Box::new(FullWindowHost { focus, exiting, fade, dismissed: None }), exiting },
        (None, _) => closed(),
    };
    let mounted = match &props.mount {
        Mount::Inline => Mounted { host: Box::new(Inline), exiting: false },
        Mount::Pane(pane) => Mounted { host: Box::new(PaneHost(*pane)), exiting: false },
        Mount::Window { .. } => Mounted { host: Box::new(WindowContentHost), exiting: false },
        Mount::Layer(overlay) => match layer(overlay) {
            (Some(fade), exiting) => {
                Mounted { host: Box::new(LayerHost::new(overlay.clone(), props, exiting, fade, at.size, moving, gesture)), exiting }
            }
            (None, _) => closed(),
        },
        Mount::FullWindow => full_window(props.focus),
        Mount::Viewport { fallback, spec } => {
            let viewports = windows::mount_window(ctx, at.id, spec.as_ref());
            if !viewports && open && props.implicit_viewport.is_some() {
                windows::keep_fallback(ctx, at.id);
            }
            // A full-window container without OS windows covers the main window, as `Mount::FullWindow` does.
            if !viewports && fallback.is_full_window() {
                full_window(fallback.focus)
            } else if !viewports {
                match layer(fallback) {
                    (Some(fade), exiting) => {
                        Mounted { host: Box::new(LayerHost::new(fallback.clone(), props, exiting, fade, at.size, moving, gesture)), exiting }
                    }
                    (None, _) => closed(),
                }
            } else if open {
                let viewport = ViewportHost {
                    overlay: fallback.clone(),
                    title: title.clone(),
                    save: props.save.as_ref().map(|key| key.as_str().to_owned()),
                    spec: spec.clone(),
                    dismissed: None,
                    unopened: None,
                    preferred: props.implicit_viewport.is_some(),
                };
                Mounted { host: Box::new(viewport), exiting: false }
            } else {
                closed()
            }
        }
    };
    if (open || mounted.exiting)
        && opens_dialog(&props.mount)
        && let Some(shell) = at.env.get::<ShellEntry>().0
    {
        shell.note_dialog();
    }
    mounted
}

/// Whether a shown container of `mount` is a dialog, a modal or a window for the shell it shows in
/// (`ShellCx::dialogs_shown`): an OS window or its fallback, a full-window layer, or a layer with a dialog's focus
/// scope, modal or not. Menus, list boxes, popovers, tooltips and floating panes are not.
fn opens_dialog(mount: &Mount) -> bool {
    match mount {
        Mount::Viewport { .. } | Mount::FullWindow => true,
        Mount::Layer(overlay) => overlay.focus.kind == ScopeKind::Dialog,
        Mount::Inline | Mount::Pane(_) | Mount::Window { .. } => false,
    }
}

/// A closed layer-like container: nothing shows and no layer is recorded. The layer forgets what it remembered while
/// shown, so a container closed through its binding, with no exit fade, also closes the popups opened from its body.
struct ClosedHost {
    /// The close a container that was open until this run has yet to write.
    ended: Option<CloseReason>,
}

impl Host for ClosedHost {
    fn run(&mut self, id: Id, parent: &mut Ui, _: &Env, _: &mut HostPass<'_>) {
        if !parent.is_sizing_pass() {
            overlay::forget_layer(parent.ctx(), id, id);
        }
    }

    fn unopened(&self) -> Option<CloseReason> {
        self.ended
    }
}

/// The host of an open container that closes for `why` with nothing of it shown again (`overlay::end_popups`).
pub(super) fn ended(why: CloseReason) -> Box<dyn Host> {
    Box::new(ClosedHost { ended: Some(why) })
}

/// The container fills the room of the `Ui` it is shown in: the window's content rect for the window's root `Ui`.
struct WindowContentHost;

impl Host for WindowContentHost {
    fn run(&mut self, _: Id, parent: &mut Ui, _: &Env, pass: &mut HostPass<'_>) {
        let window = parent.max_rect();
        pass(parent, Some(ShowAt::Rect(window)), None);
        crate::runtime::egui::alloc::advance_past(parent, window);
    }
}

/// A pane slot of the shell: the one place `egui::Panel` and `CentralPanel` are called.
struct PaneHost(ShellPane);

/// The pane memory of an edge pane with no fixed extent: the size it first took, or the extent the user gave it with
/// its grip.
pub(super) fn pane_extent_id(id: Id) -> Id {
    sub(id, "pane_extent")
}

/// The grip gesture of an edge pane, in shown memory: the extent the pane had when the gesture began and the extent the
/// pointer gives it. The body step writes it; the pane host shows the gesture's extent while it runs.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct PaneGrip {
    pub began: Option<f32>,
    pub extent: Option<f32>,
}

pub(super) fn pane_grip_id(id: Id) -> Id {
    sub(id, "pane_grip")
}

impl Host for PaneHost {
    fn run(&mut self, id: Id, parent: &mut Ui, env: &Env, pass: &mut HostPass<'_>) {
        // A pane the caller laid out shows in its rect and leaves the room of its siblings alone; one as large as its
        // content flows from the rect's outer edge and takes its extent in the parent's flow.
        if let Some(rect) = self.0.at {
            if self.0.content_extent {
                let rtl = env.direction.is_rtl();
                let builder = egui::UiBuilder::new().max_rect(rect);
                let builder = match self.0.edge {
                    PaneEdge::Bottom => builder.layout(egui::Layout::bottom_up(egui::Align::Min)),
                    PaneEdge::Start | PaneEdge::End if (self.0.edge == PaneEdge::Start) == rtl => {
                        builder.layout(egui::Layout::right_to_left(egui::Align::Min))
                    }
                    PaneEdge::Start | PaneEdge::End => builder.layout(egui::Layout::left_to_right(egui::Align::Min)),
                    _ => builder,
                };
                let mut ui = crate::runtime::egui::alloc::child(parent, builder);
                ui.set_clip_rect(ui.clip_rect().intersect(rect));
                // A layout room of its own, as a docked pane's.
                let room = env.new_room();
                Env::run_in(&mut ui, room.clone(), |ui| pass(ui, Some(ShowAt::Flow), Some(&room)));
                crate::runtime::egui::alloc::advance_past(parent, ui.min_rect().intersect(rect));
            } else if env.get::<BarRules>().0.is_some() {
                let pane = env.derive(|scoped| {
                    scoped.inherited_mut().values.set(BarRules::default());
                });
                Env::run_in(parent, pane.clone(), |ui| pass(ui, Some(ShowAt::Rect(rect)), Some(&pane)));
            } else {
                pass(parent, Some(ShowAt::Rect(rect)), None);
            }
            return;
        }
        let rtl = env.direction.is_rtl();
        let (edge, along_x) = match self.0.edge {
            PaneEdge::Start => (if rtl { Edge::Right } else { Edge::Left }, true),
            PaneEdge::End => (if rtl { Edge::Left } else { Edge::Right }, true),
            PaneEdge::Top => (Edge::Top, false),
            PaneEdge::Bottom => (Edge::Bottom, false),
            _ => (Edge::Center, false),
        };
        let ctx = parent.ctx().clone();
        // A grip gesture's extent wins while it runs. Else a fixed extent, else the pane's own memory, seeded from the
        // size the pane first took and kept until the user resizes it: the body's size does not carry it, since a
        // filling body takes what the pane gives.
        let extent = pane_extent_id(id);
        let grip = MemoryStage::peek::<PaneGrip>(&ctx, pane_grip_id(id)).extent;
        let last = grip.or(self.0.extent).or_else(|| layout_memory::read(&ctx, extent).map(|size| if along_x { size.x } else { size.y }));
        // A measuring run lays the pane out in a room that can differ from the real run's: its egui panel takes an id
        // of its own, so egui sees the real panel once per pass and keeps the state the real run gave it.
        let panel = sub(id, ("pane", self.0.name));
        let panel = if parent.is_sizing_pass() { sub(panel, "measuring") } else { panel };
        let outer = panels::show_pane(parent, edge, panel, last, |ui| {
            // The pane is a layout room of its own: the grid or content column its parent body flows in ends here.
            // It fills its panel's rect, so no rule of the parent's flow (a content column holding a filling child at
            // its measured width) sizes it, and the panel keeps the extent it offered.
            let room = env.new_room();
            let installed = Env::install_for(ui, room.clone());
            let panel = ui.max_rect();
            pass(ui, Some(ShowAt::Rect(panel)), Some(&room));
            crate::runtime::egui::alloc::advance_past(ui, panel);
            Env::restore(&ui.ctx().clone(), installed);
        });
        if last.is_none() && edge != Edge::Center && outer.is_positive() {
            layout_memory::record(&ctx, extent, outer.size());
        }
    }
}

/// A layer through the overlay host, at the container's placement: the overlay's own place until the user moves it.
/// The placement lives in the container's saved slot when it has a `SaveKey`, else in shown memory.
struct LayerHost {
    overlay: Overlay,
    save: Option<SaveKey>,
    /// The component whose memory holds the layer's bookkeeping (`ContainerProps::owner`), else the container.
    owner: Option<Id>,
    exiting: bool,
    fade: f32,
    /// The size the container measured for this pass.
    size: Vec2,
    /// The rect a running drag of the move band puts the layer at in this pass, in screen space.
    moving: Option<Rect>,
    /// A window gesture of the container runs, so the layer's placement is temporary.
    gesture: bool,
    dismissed: Option<CloseReason>,
}

impl LayerHost {
    fn new(overlay: Overlay, props: &ContainerProps, exiting: bool, fade: f32, size: Vec2, moving: Option<Rect>, gesture: bool) -> Self {
        LayerHost { overlay, save: props.save.clone(), owner: props.owner, exiting, fade, size, moving, gesture, dismissed: None }
    }
}

impl Host for LayerHost {
    fn run(&mut self, id: Id, parent: &mut Ui, env: &Env, pass: &mut HostPass<'_>) {
        // A sizing pass of the parent shows no layer: a layer takes no room in its parent.
        if parent.is_sizing_pass() {
            return;
        }
        let ctx = parent.ctx().clone();
        // A resizable layer with a default size is placed by it until the user or the caller sizes it.
        let region = overlay::region_for(&env.view(), &self.overlay);
        let mut overlay = self.overlay.opened_in(env);
        // The caller's placement, float position and bounds are in the parent's layer space; the layer is placed, and
        // its body moves and resizes it, in screen space. The body's reports go back to the parent's space.
        let to_screen = areas::layer_to_screen(&ctx, parent.layer_id());
        crate::runtime::overlay::note_parent_space(&ctx, id, to_screen);
        let mapped = match overlay.in_screen(to_screen) {
            std::borrow::Cow::Owned(mapped) => Some(mapped),
            std::borrow::Cow::Borrowed(_) => None,
        };
        if let Some(mapped) = mapped {
            overlay = mapped;
        }
        let screen = overlay::screen_for(&ctx, &env.view(), &overlay);
        if self.overlay.resize_from_start && !self.overlay.movable && crate::runtime::overlay::appears(&ctx, id, self.exiting) {
            crate::contract::body::forget_drop(&ctx, id);
        }
        let mut placement = shown_placement(&ctx, id, self.save.as_ref(), &overlay, self.moving, screen, &env.tokens);
        // An anchored resizable layer has no position to seed: its default size is held as its minimum until the
        // user resizes it.
        if overlay.fit == overlay::OverlayFit::Resizable
            && placement.size.is_none()
            && let Some(size) = overlay.size
        {
            overlay.size_limits.min = overlay.size_limits.min.max(size);
            // It opens at the raised minimum, so a layer whose own minimum is wider than the size is placed by the
            // size it shows at.
            if overlay.opens_at_size {
                placement.size = Some(overlay.size_limits.min.into());
            }
        }
        // A layer that resizes from its start edge stands where the user left it for the rest of the opening, which no
        // longer fits it to the room its anchor leaves: it shows within the screen on every side, so its free grips stay
        // in reach whichever edge the reading order frees, and keeps its saved size.
        if self.overlay.resize_from_start
            && let (Some(pos), Some(size)) = (placement.pos, placement.size)
        {
            let min = Pos2::from(pos).max(screen.min);
            let max = (Pos2::from(pos) + Vec2::from(size)).min(screen.max);
            // A least size larger than the room left from there moves the shown rect inward, within the screen; one
            // larger than the screen gives way to it.
            let size = (max - min).max(overlay.size_limits.min).min(screen.size());
            placement.pos = Some(min.min(screen.max - size).max(screen.min).into());
            placement.size = Some(size.into());
        }
        if let Some(pos) = placement.pos {
            // A float takes the width of an anchor below which it hangs (`Overlay::least_width`). One moved off its
            // opener's panel keeps the least width it had there.
            if overlay.min_width == MinWidth::Anchor && overlay.opener.as_ref().is_some_and(|first| first.active(&ctx, id, None).0.on_panel) {
                overlay.min_width = MinWidth::Points(overlay::anchor_floor(&ctx, id, &overlay, self.exiting));
            }
            overlay.place = Place::Float(FloatPlace::at(Pos2::from(pos)));
        }
        // The opening height holds a layer sized from its content; one the user or the caller sized keeps that size.
        if placement.size.is_some() {
            overlay.opening_height = None;
        }
        let sized = placement.size.map(Vec2::from);
        let at = placement.pos.zip(sized).map(|(pos, size)| ShowAt::Rect(Rect::from_min_size(Pos2::from(pos), size)));
        // Without an opener, an anchor given as a rect or point is in the parent's layer, and `Response` is the
        // parent's cursor.
        let own = Rect::from_min_max(parent.cursor().min, parent.cursor().min);
        let anchor = overlay::resolve_anchor(&ctx, (id, self.exiting), &overlay, own, to_screen);
        // The layer is placed by the size the container takes in this pass: its placed rect or the size the user gave
        // it, else what it measured.
        let size = at.map_or(sized.unwrap_or(self.size), |shown| match shown {
            ShowAt::Rect(rect) => rect.size(),
            ShowAt::Flow => self.size,
        });
        // A position the caller gives is not the gesture's: the float centres afresh once the caller takes it back.
        let caller_placed = self.overlay.placed.is_some()
            || self.overlay.placed_at.is_some()
            || matches!(&self.overlay.place, Place::Float(float) if !float.is_centered());
        let layer = Layer {
            id,
            owner: self.owner.unwrap_or(id),
            overlay: &overlay,
            anchor,
            env,
            exiting: self.exiting,
            fade: self.fade,
            size: Some(size),
            region,
            gesture: self.gesture && !caller_placed,
        };
        let out = overlay::host(&ctx, &layer, &mut |ui| {
            // A layer the user sized with no position of its own shows at that size where the host placed it from its
            // anchor, within the room the host leaves it.
            let at = at.or_else(|| sized.map(|size| ShowAt::Rect(Rect::from_min_size(ui.max_rect().min, size.min(ui.max_rect().size())))));
            // The container runs in the env the layer installed, not in its opener's.
            pass(ui, Some(at.unwrap_or(ShowAt::Flow)), Some(&Env::of(ui)));
            // A body shown at a rect takes no room in the layer's flow: the layer covers the rect, so the pointer
            // finds the layer under the body and its rect holds what the body paints.
            if let Some(ShowAt::Rect(rect)) = at {
                crate::runtime::egui::alloc::advance_past(ui, rect);
            }
        });
        self.dismissed = out.dismissed;
    }

    fn dismissed(&self) -> Option<CloseReason> {
        self.dismissed
    }
}

/// Over the whole window, on a layer of its own: [`Overlay::full_window`] of the container's focus policy, so the
/// layer stack gives it the key class, blocking and dismissal rules of a modal.
struct FullWindowHost {
    focus: FocusPolicy,
    exiting: bool,
    fade: f32,
    dismissed: Option<CloseReason>,
}

impl Host for FullWindowHost {
    fn run(&mut self, id: Id, parent: &mut Ui, env: &Env, pass: &mut HostPass<'_>) {
        if parent.is_sizing_pass() {
            return;
        }
        let ctx = parent.ctx().clone();
        // Opened in an embedded shell, the full-window layer fills the shell's region, as a modal there does.
        let overlay = Overlay::full_window(self.focus);
        let region = overlay::region_for(&env.view(), &overlay);
        let window = region.unwrap_or_else(|| ctx.content_rect());
        let overlay = overlay.place(Place::Float(FloatPlace::at(window.min)));
        let layer = Layer {
            id,
            owner: id,
            overlay: &overlay,
            anchor: Rect::ZERO,
            env,
            exiting: self.exiting,
            fade: self.fade,
            size: None,
            region,
            gesture: false,
        };
        // The body is shown at the window's rect, which takes no room in the layer; the layer claims the window, so its
        // recorded rect is the window's.
        let out = overlay::host(&ctx, &layer, &mut |ui| {
            ui.set_min_size(window.size());
            pass(ui, Some(ShowAt::Rect(window)), Some(&Env::of(ui)));
        });
        self.dismissed = out.dismissed;
    }

    fn dismissed(&self) -> Option<CloseReason> {
        self.dismissed
    }
}

/// Whether the OS window of a viewport mount with the fallback layer `fallback` takes its size from the container's
/// content: one whose fallback asks for it (`Overlay::window_from_content`), unless a placed rect, the default size of
/// a resizable fallback or covering the window sizes it.
pub(super) fn window_sized_by_content(fallback: &Overlay) -> bool {
    fallback.window_from_content
        && fallback.placed.is_none()
        && !fallback.is_full_window()
        && !(fallback.fit == overlay::OverlayFit::Resizable && fallback.size.is_some())
}

/// An OS viewport of the integration; the fallback layer is `LayerHost`. The fallback overlay's rank, key class,
/// focus scope and dismissal rules (but for outside presses, which an OS window has no outside for) apply to the
/// window as they do to the layer: the window is an entry of its viewport's layer stack.
struct ViewportHost {
    overlay: Overlay,
    title: Label,
    /// The key the window's placement is saved under.
    save: Option<String>,
    /// How the window opens; none opens by the fallback's rank.
    spec: Option<WindowSpec>,
    dismissed: Option<CloseReason>,
    /// Set when the window could not be opened in this frame.
    unopened: Option<CloseReason>,
    /// Only a preferred window can return to its layer after a failed attach.
    preferred: bool,
}

impl Host for ViewportHost {
    fn run(&mut self, id: Id, parent: &mut Ui, env: &Env, pass: &mut HostPass<'_>) {
        // A sizing pass of the parent shows no window: an OS window takes no room in its parent.
        if parent.is_sizing_pass() {
            return;
        }
        let ctx = parent.ctx().clone();
        // The window's content runs in its own viewport's pass, which no record of this one holds.
        crate::runtime::replay::block(&ctx);
        let focus = self.overlay.focus;
        let mut window_rules = self.overlay.clone();
        window_rules.dismiss.outside = Outside::Keep;
        let title = env.view().resolve(&self.title);
        // Without a spec, a modal fallback is a dialog window and anything else a tool window. The size limits,
        // the position and the resizability are the fallback overlay's, whichever form the container takes.
        let by_rank = || if self.overlay.rank.is_modal() { WindowSpec::dialog() } else { WindowSpec::tool() };
        let spec = self.spec.clone().unwrap_or_else(by_rank);
        let placed = self.overlay.placed;
        let full_window = self.overlay.is_full_window();
        // A full-window container fills its window and has no content size: its window opens at the opener's content
        // size, large enough for a workspace. What its body took is no size for the window: side panels, header and
        // footer are no part of it, and a window sent it shrank by them each pass (photocraft#16595).
        // A window sized by its content takes the size its measuring run recorded for the window; another opens at
        // what its body took in the window, once the window reported its place (`steps::record_body_size`).
        let by_content = window_sized_by_content(&self.overlay);
        let measured = || {
            if full_window {
                Some(ctx.content_rect().size())
            } else if by_content {
                layout_memory::read(&ctx, crate::contract::steps::window_size_key(id))
            } else {
                layout_memory::read(&ctx, id)
            }
        };
        let limits = self.overlay.size_limits;
        let natural = by_content.then(measured).flatten();
        let (least, most) = match natural {
            // A window sized by its content that nothing resizes is fixed at that size, within the overlay's limits: its
            // least and largest size are that size, so the window system offers no resize and no maximize. The OS
            // window would otherwise take the limits from the overlay, and an open window with no largest size is sent
            // an unbounded one.
            Some(natural) if self.overlay.resize.edges == ResizeEdges::NONE => {
                let fixed = natural.max(limits.min);
                let fixed = limits.max.map_or(fixed, |most| fixed.min(most));
                (fixed, Some(fixed))
            }
            // A resizable window sized by its content opens at that size and never gets smaller than it: the user
            // enlarges it, and the container fills it.
            Some(natural) if self.overlay.fit == overlay::OverlayFit::Resizable => {
                let least = natural.max(limits.min);
                (limits.max.map_or(least, |most| least.min(most)), limits.max)
            }
            _ => (limits.min, limits.max),
        };
        // The full-window overlay has no grips (it covers the window), but its OS window is one the user sizes. A
        // window its caller sizes takes no resize from the OS: the app runs its grips.
        let resizable = full_window || (self.overlay.resize.edges != ResizeEdges::NONE && !self.overlay.resize.by_caller);
        let open = ViewportOpen {
            id,
            title: title.as_str(),
            // A placed rect is the caller's size for the window, within the window's limits, which the OS would clamp it
            // to; then a resizable fallback's default size, as the layer takes it; then the measured size: for a window
            // sized by content (`window_sized_by_content`) the whole container as its measuring run sized it from its
            // content, recorded at step 5 of this pass (`steps::record_window_size`), for a full-window container its
            // opening size, and for any other window what its body took in it.
            size: placed
                .map(|rect| self.overlay.size_limits.clamp(rect.size()))
                .or(self.overlay.size.filter(|_| self.overlay.fit == overlay::OverlayFit::Resizable))
                .or_else(measured),
            // A window opened at its default size, or at a full-window container's, is the user's from then on.
            size_owner: match placed {
                Some(_) => SizeOwner::Caller,
                None if full_window || self.overlay.fit == overlay::OverlayFit::Resizable => SizeOwner::User,
                None if resizable => SizeOwner::CallerUntilResized,
                None => SizeOwner::Caller,
            },
            save: self.save.as_deref(),
            spec: &spec,
            limits: (Some(least), most),
            position: placed.map(|rect| rect.min),
            resizable,
            moved_by_app: self.overlay.moved_by_app,
            // A full-window container's opening size is the opener's: a maximized opener's would run off the screen.
            fits_opener: full_window,
            app_modal: self.overlay.rank.is_modal(),
        };
        let dismissed = &mut self.dismissed;
        let mut attached = false;
        windows::show_viewport(&ctx, &open, |ui| {
            attached = true;
            // The container's scope on the child viewport's own root: its scale, active state and window facts.
            let opener = env.capture().env();
            let scoped_env = Env::root_of(&ctx).map_or_else(|| opener.clone(), |root| opener.rebase(&root));
            let installed = Env::install_for(ui, scoped_env.clone());
            let window = ui.max_rect();
            let real = !ui.is_sizing_pass();
            let scoped = focus != FocusPolicy::NONE && real;
            if scoped {
                crate::runtime::focus::push_scope(&ctx, id, focus, window_rules.pane_title(&scoped_env));
                window_rules.mark_pane(&ctx, id);
            }
            if real {
                crate::runtime::overlay::begin_layer(&ctx, id, crate::runtime::egui::areas::Tier::Window, false, None);
            }
            pass(ui, Some(ShowAt::Rect(window)), Some(&scoped_env));
            if real {
                crate::runtime::overlay::end_layer(&ctx);
            }
            if scoped {
                crate::runtime::focus::pop_scope(&ctx);
            }
            if real {
                let layer = Layer {
                    id,
                    owner: id,
                    overlay: &window_rules,
                    anchor: Rect::ZERO,
                    env: &scoped_env,
                    exiting: false,
                    fade: 1.0,
                    size: None,
                    region: None,
                    gesture: false,
                };
                *dismissed = overlay::host_window(&ctx, &layer, window).dismissed;
            }
            Env::restore(&ctx, installed);
        });
        // A window that could not be opened ran no body to take the close request `show_viewport` queued for it.
        if !windows::take_close_request(&ctx, id) {
            // The window's pass has read the drag's pointer and keys, so a drag that ended in it shows no mark.
            windows::lift_drop_mark(&ctx, id);
            return;
        }
        if !attached && self.preferred && windows::fall_back_to_layer(&ctx, id) {
            return;
        }
        self.unopened = Some(CloseReason::Requested);
    }

    fn dismissed(&self) -> Option<CloseReason> {
        self.dismissed
    }

    fn unopened(&self) -> Option<CloseReason> {
        self.unopened
    }
}
