//! `DocumentWindow`: a document's window, a container in its own OS viewport.

#[cfg(feature = "suite")]
pub(crate) mod stories;

use crate::contract::overlay::{OverlayFit, PlacementChange};
use crate::contract::{
    Bind, BindMut, BodyCx, Common, Component, Container, ContainerProps, Cx, DragBand, HeaderRegion, Mount, NoValue, Outcome, Overlay, Pad,
    Props as _, Role, SaveKey, Show as _, Sizing, WordSetCx as _,
};
use crate::runtime::env::Label;
use crate::runtime::memory::{Remember as _, sub};
use crate::runtime::overlay::{self, CloseReason};
use crate::runtime::windows::{WindowAction, WindowHost, WindowLevel, WindowSpec};
use crate::sections::{HeaderAction, HeaderStrength, TitleRow};
use crate::style::{ComponentStyle, StyleCx, SurfaceKind};
use craft_behavior::placement::{capped, cascade, monitor_of};
use craft_behavior::{Metrics, Monitor, Sense};
use craft_host::target::WindowState;
use craft_window::{WindowId, WindowList};
use egui::{Rect, Response, Ui, Vec2, ViewportId, pos2};

/// The style of a document window: the surface comes from the container.
#[derive(Clone, Debug, Default, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct DocumentWindowStyle {
    #[style(metrics)]
    metrics: Metrics,
    /// The offset between cascaded windows (`size.window.cascade`).
    cascade: f32,
}

/// What a document window reports: its response, how it was asked to close in this pass, and whether it has OS
/// focus.
#[derive(Debug)]
#[non_exhaustive]
pub struct DocumentWindowOutput {
    /// The window's response.
    pub response: Response,
    /// How the window was asked to close in this pass: its OS close button or the fallback layer's close action.
    /// Reported once for each request. The window stays until the app stops showing it.
    pub close_requested: Option<CloseReason>,
    /// The window has OS focus. False in the fallback layer, which has no window of its own.
    pub focused: bool,
    /// The step of a cascade of windows (`size.window.cascade`): the `step` of [`DocumentWindow::cascaded`].
    pub cascade: f32,
    /// The window gained OS focus in this pass.
    pub focus_gained: bool,
    /// Whether the window took the size a zoom edit asked for in this pass (`Fits`: the host centres the document) or
    /// the work area capped it (`Capped`: the zoomed spot stays); `None` when nothing was asked or sent.
    pub wrapped: Option<Wrapped>,
    /// Where the user's move or resize took the window in this pass, in the space
    /// [`first_placed`](DocumentWindow::first_placed) takes: on a cancel, where it was before the gesture. Native
    /// windows report their outer position and inner size. `None` when nothing moved it, or while the native window
    /// is maximized, minimized or full screen, so the caller keeps its normal placement for restore.
    pub placed: Option<Rect>,
}

/// How a window answered the size a zoom edit asked for ([`DocumentWindow::wrap_in`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Wrapped {
    /// The window took the wanted size.
    Fits,
    /// The monitor's work area capped the size.
    Capped,
}

/// What stays put when a window takes the size a zoom edit asked for ([`DocumentWindow::wrap_in_anchored`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum WrapAnchor {
    /// The window keeps its centre ([`DocumentWindow::wrap_in`]).
    #[default]
    Centre,
    /// The window keeps its top-left corner while the new size fits the monitor's work area there; else it moves up
    /// and left just enough to stay inside the work area.
    TopLeft,
}

impl Outcome for DocumentWindowOutput {
    type Value = NoValue;

    fn response(&self) -> &Response {
        &self.response
    }
}

/// A document's window: the container of one entry of the app's window list, in its own OS window.
///
/// The app shows one for each open document and stops showing it to close it. The body holds the document's whole
/// window, including its title bar and shell; the window adds none of its own where the OS window exists.
///
/// - **Placement.** The window opens where [`first_placed`](DocumentWindow::first_placed) puts it (see
///   [`cascaded`](DocumentWindow::cascaded)) until a placement saved under [`remember`](DocumentWindow::remember)
///   takes over. The minimum and maximum size (through [`overlay`](DocumentWindow::overlay)) and the resizability are the
///   fallback layer's, which the OS window reads.
/// - **Close.** The OS close button, and the close action of the fallback layer, report `close_requested`. The
///   window stays while the app shows it, for example while it asks about unsaved changes, and closes when the app
///   stops showing it.
/// - **Title and focus.** The title is the label given to `new`; it follows the document while the app changes it.
///   [`raise`](DocumentWindow::raise) brings the window forward in the pass it is set. With
///   [`in_list`](DocumentWindow::in_list) the window makes itself the list's active window when it gains OS focus.
/// - **Body.** The body is laid out in the window's room and never scrolls, in the OS window and on the fallback
///   layer alike; an app that wants scrolling puts a scroll region in the body.
/// - **Fallback.** Where OS windows are unavailable the document shows on a movable, resizable layer with a title row.
#[derive(crate::contract::Component, crate::contract::Props)]
#[component(container)]
pub struct DocumentWindow<'a> {
    #[common]
    common: Common,
    #[container]
    props: ContainerProps,
    /// The open state the pipeline reads: always open, so a close request never ends the window.
    open: Bind<'a, bool>,
    /// Makes the window the active one of the app's window list.
    activate: Option<Box<dyn FnMut() + 'a>>,
    /// Raises the window and gives it OS focus in this pass.
    #[prop(flag)]
    raise: bool,
    closed: Option<CloseReason>,
    placed: Option<Rect>,
}

impl<'a> DocumentWindow<'a> {
    /// Files the zoom edit's size request from the window's body: the window sizes itself so its `canvas` rect becomes
    /// `wanted`, in the pass `finish` reads it, keeping its centre and staying inside the monitor's work area.
    pub fn wrap_in(cx: &mut BodyCx<'_>, canvas: Rect, wanted: Vec2) {
        Self::wrap_in_anchored(cx, canvas, wanted, WrapAnchor::Centre);
    }

    /// [`wrap_in`](DocumentWindow::wrap_in), with `anchor` saying what of the window stays put: its centre, or its
    /// top-left corner, moved only as far as keeps the window inside the monitor's work area.
    pub fn wrap_in_anchored(cx: &mut BodyCx<'_>, canvas: Rect, wanted: Vec2, anchor: WrapAnchor) {
        let id = cx.id;
        *cx.memory.shown::<WrapAsk>(id) = WrapAsk(Some((canvas, wanted, anchor)));
    }

    /// Sizes the window in `viewport` so the body's `canvas` rect becomes `wanted`: at least the fallback layer's
    /// minimum, at most the work area of its monitor less its frame, about `anchor`. `None`, with nothing sent,
    /// where there is no OS window, it is maximised, minimised or full screen, or it has not reported its facts, its
    /// outer rect (the frame is unknown without it) and monitor.
    fn wrap(&self, host: &WindowHost, viewport: ViewportId, canvas: Rect, wanted: Vec2, anchor: WrapAnchor) -> Option<Wrapped> {
        if !host.viewports_available() {
            return None;
        }
        let facts = host.facts(viewport).filter(|facts| facts.state == WindowState::Normal)?;
        let scale = facts.scale?;
        let outer = facts.outer?;
        let frame = outer.size() - facts.inner.size();
        let monitors = host.monitors();
        // `capped` converts the monitor's work area to points itself, so `scale` only finds the monitor here.
        let monitor = monitor_of(&monitors, Rect::from_min_max(outer.min * scale, outer.max * scale))?;
        let min = match &self.props.mount {
            Mount::Viewport { fallback, .. } => fallback.size_limits.min,
            _ => Vec2::ZERO,
        };
        let asked = facts.inner.size() - canvas.size() + wanted;
        let size = capped(asked, monitor, frame, min);
        let placed = match anchor {
            WrapAnchor::Centre => Rect::from_center_size(outer.center(), size + frame),
            WrapAnchor::TopLeft => {
                // Back inside the work area only on an axis it would leave; past both edges, the top and left win.
                let area = monitor.work_points_at(scale);
                let outer_size = size + frame;
                let x = (area.max.x - outer_size.x).min(outer.min.x).max(area.min.x);
                let y = (area.max.y - outer_size.y).min(outer.min.y).max(area.min.y);
                Rect::from_min_size(pos2(x, y), outer_size)
            }
        };
        host.set_outer(viewport, placed);
        // A size the minimum raised still shows the whole document: `Fits`.
        if size.x < asked.x || size.y < asked.y { Some(Wrapped::Capped) } else { Some(Wrapped::Fits) }
    }

    /// A window titled `title`, resizable, with the installed decision's frame.
    pub fn new(title: impl Into<Label>) -> Self {
        let fallback = Overlay::floating().movable(true).resizable(true).fit(OverlayFit::Resizable).body_scroll(false);
        let props = ContainerProps::new()
            .surface(SurfaceKind::Background)
            .pad(Pad::None)
            .sizing(Sizing::Fill)
            .header(HeaderRegion::new().band(DragBand::Move))
            .mount(Mount::viewport_with(fallback, WindowSpec::document()));
        DocumentWindow { common: Common::new(), props, open: Bind::given(true), activate: None, raise: false, closed: None, placed: None }
            .label(title)
    }

    /// Changes the layer the window falls back to, for the settings without a setter of their own: the smallest and
    /// largest size (`Overlay::size_limits`), which the OS window takes as its limits.
    #[must_use]
    pub fn overlay(mut self, change: impl FnOnce(Overlay) -> Overlay) -> Self {
        self.props = match std::mem::take(&mut self.props.mount) {
            Mount::Viewport { fallback, spec } => self.props.mount(Mount::Viewport { fallback: change(fallback), spec }),
            other => self.props.mount(other),
        };
        self
    }

    /// Where the window is: its outer top-left and inner size in desktop points, or its layer rect on the fallback.
    /// A saved placement comes first. The window is kept at `rect` while the app shows it, so an app whose user moves
    /// the window keeps the placement [`DocumentWindowOutput::placed`] reports; else the window goes back at the next
    /// pass. The size is the content size from the first pass, before the native window reports its frame.
    #[must_use]
    pub fn first_placed(self, rect: Rect) -> Self {
        self.overlay(|overlay| overlay.placed(rect))
    }

    /// Stands the window at `level` among the windows, in place of an ordinary window's. With
    /// [`WindowLevel::Palette`] a document window stays above the app's main window while the app is active, as a
    /// floating document does in the references, drops below a blocking dialog in another window, and hides while the
    /// main window is minimized.
    #[must_use]
    pub fn level(mut self, level: WindowLevel) -> Self {
        self.props = match std::mem::take(&mut self.props.mount) {
            Mount::Viewport { fallback, spec } => {
                let spec = spec.unwrap_or_else(WindowSpec::document).level(level);
                self.props.mount(Mount::Viewport { fallback, spec: Some(spec) })
            }
            other => self.props.mount(other),
        };
        self
    }

    /// Whether the user can resize the window.
    #[must_use]
    pub fn resizable(self, on: bool) -> Self {
        self.overlay(|overlay| overlay.resizable(on))
    }

    /// Makes the window the active one of `windows` when it gains OS focus: the entry `id` the app opened for this
    /// document. The Window menu's check mark follows.
    #[must_use]
    pub fn in_list<T>(mut self, windows: &'a mut WindowList<T>, id: WindowId) -> Self {
        self.activate = Some(Box::new(move || {
            windows.focus(id);
        }));
        self
    }

    /// Saves the window's placement and size under `key`, so a reopened document sits where it was left. Build the key
    /// of each document with [`SaveKey::named`].
    #[must_use]
    pub fn remember(mut self, key: SaveKey) -> Self {
        self.props = self.props.save(key);
        self
    }

    /// Where a window of `size` opens when it follows the window at `previous`: one cascade `step` down and across
    /// on the monitor showing most of `previous`; an axis on which that would leave the monitor starts again at the
    /// monitor's edge. `previous`, `size` and `step` are points of a window whose scale is `scale`. Without
    /// `monitors` the step is not bounded.
    pub fn cascade_in(previous: Rect, size: Vec2, monitors: &[Monitor], scale: f32, step: f32) -> Rect {
        let previous_px = Rect::from_min_max(previous.min * scale, previous.max * scale);
        match monitor_of(monitors, previous_px) {
            Some(monitor) => cascade(previous, size, monitor.points_at(scale), step),
            None => Rect::from_min_size(previous.min + Vec2::splat(step), size),
        }
    }

    /// [`cascade_in`](DocumentWindow::cascade_in) over the monitors the window host lists. `step` is the
    /// [`cascade`](DocumentWindowOutput::cascade) a shown window reports.
    pub fn cascaded(ui: &Ui, previous: Rect, size: Vec2, step: f32) -> Rect {
        let host = WindowHost::of(ui.ctx());
        let scale = host.viewport_at(previous.center()).and_then(|viewport| host.facts(viewport)).and_then(|facts| facts.scale);
        let monitors = if scale.is_some() { host.monitors() } else { Vec::new() };
        Self::cascade_in(previous, size, &monitors, scale.unwrap_or(1.0), step)
    }
}

/// Whether the window had OS focus in the pass before.
#[derive(Clone, Copy, Default)]
struct HadFocus(bool);

/// The size a zoom edit asked for from the window's body in this pass ([`DocumentWindow::wrap_in`]): the body's canvas
/// rect, the size it wants and what stays put. `finish` takes it in the same pass, so no request outlives its pass.
#[derive(Clone, Copy, Default)]
struct WrapAsk(Option<(Rect, Vec2, WrapAnchor)>);

impl Component for DocumentWindow<'_> {
    const ROLE: Role = Role::GROUP;
    const PARTS: bool = false;
    const STOPS: bool = false;
    type Style = DocumentWindowStyle;
    type Output = DocumentWindowOutput;

    fn style(cx: &StyleCx<'_>, _: DocumentWindowStyleKey) -> DocumentWindowStyle {
        DocumentWindowStyle { cascade: cx.tokens.size.window.cascade, ..DocumentWindowStyle::default() }
    }

    fn sense(&self) -> Sense {
        Sense::empty()
    }

    fn finish(mut self, mut cx: Cx<'_, Self>) -> DocumentWindowOutput {
        let host = WindowHost::of(&cx.ctx);
        let viewport = host.viewport_of(cx.id);
        if self.raise {
            match viewport {
                Some(viewport) => {
                    host.act(viewport, WindowAction::Focus);
                }
                None => overlay::raise(&cx.ctx, cx.id),
            }
        }
        let facts = viewport.and_then(|viewport| host.facts(viewport));
        let focused = facts.is_some_and(|facts| facts.focused);
        let placed = self.placed.and_then(|rect| {
            let Some(facts) = facts else { return Some(rect) };
            if facts.state != WindowState::Normal {
                return None;
            }
            // Native gestures report outer bounds; first_placed takes an inner size. Feeding the frame back as
            // content would add the system borders on each pass. Keep the outer position, as the placement store does.
            let frame = facts.outer.map_or(Vec2::ZERO, |outer| (outer.size() - facts.inner.size()).max(Vec2::ZERO));
            Some(Rect::from_min_size(rect.min, (rect.size() - frame).max(Vec2::ZERO)))
        });
        let had_focus = std::mem::replace(&mut cx.keep::<HadFocus>().0, focused);
        let focus_gained = focused && !had_focus;
        if focus_gained && let Some(activate) = self.activate.as_mut() {
            activate();
        }
        let body = sub(cx.core.id, "body");
        let ask = std::mem::take(cx.core.memory.shown::<WrapAsk>(body)).0;
        let wrapped = ask.zip(viewport).and_then(|((canvas, wanted, anchor), viewport)| self.wrap(&host, viewport, canvas, wanted, anchor));
        DocumentWindowOutput {
            response: cx.response.clone(),
            close_requested: self.closed,
            focused,
            cascade: cx.style.cascade,
            focus_gained,
            wrapped,
            placed,
        }
    }
}

impl Container for DocumentWindow<'_> {
    fn open(&mut self) -> Option<BindMut<'_, bool>> {
        Some(self.open.reborrow())
    }

    /// The title row of the fallback layer; an OS window has the title bar the app composes in its body.
    fn header(&mut self, ui: &mut Ui, cx: &mut BodyCx<'_>) {
        if WindowHost::of(cx.memory.ctx()).viewports_available() {
            return;
        }
        let shown = TitleRow::new(cx.label()).strength(HeaderStrength::Strong).actions([HeaderAction::Close]).show(ui);
        if shown.action == Some(HeaderAction::Close) {
            cx.request_close();
        }
    }

    fn closed(&mut self, why: CloseReason) {
        self.closed.get_or_insert(why);
    }

    fn placement_changed(&mut self, change: &PlacementChange) {
        self.placed = Some(change.rect);
    }
}
