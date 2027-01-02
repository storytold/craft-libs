//! Window hit testing: resize edges, caption regions, the hit sink the OS asks, and exclusive parts.

#[cfg(doc)]
use super::WindowHost;
use super::{Record, WindowLevel};
use crate::runtime::egui::input::RawInput;
use crate::runtime::egui::{pass, scale, widgets};
use crate::runtime::frame::{PassStep, PerViewport, Stamped, Stored};
use crate::runtime::{overlay, pointer};
use craft_behavior::PartRef;
use craft_host::target::WindowKind;
use craft_window::Button;
use craft_window::native::{CaptionEvent, Edge, Hits, Zone};
use egui::{Context, Id, Pos2, Rect, ViewportId};
use std::sync::{Arc, Mutex};

/// An edge or corner a window resize starts from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum ResizeEdge {
    /// The top edge.
    Top,
    /// The bottom edge.
    Bottom,
    /// The left edge.
    Left,
    /// The right edge.
    Right,
    /// The top left corner.
    TopLeft,
    /// The top right corner.
    TopRight,
    /// The bottom left corner.
    BottomLeft,
    /// The bottom right corner.
    BottomRight,
}

crate::stays!(WindowHit);

/// What a part of the window does for the operating system: a press on it moves the window, resizes it from an edge,
/// or is a caption button. A component tags a part with it through `PartBuilder::exclusive`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum WindowHit {
    /// Drags the window.
    Move,
    /// Resizes the window from the edge or corner.
    Resize(ResizeEdge),
    /// A caption button.
    Caption(Button),
}

/// Where the exclusive parts of one window lie, in points of its viewport: the window procedure answers a Windows
/// hit test from them. Read it with [`WindowHost::caption_regions`].
#[derive(Clone, Debug, PartialEq, Default)]
#[non_exhaustive]
pub struct CaptionRegions {
    /// The caption buttons.
    pub buttons: Vec<(Button, Rect)>,
    /// The edge and corner zones.
    pub edges: Vec<(ResizeEdge, Rect)>,
    /// The areas that drag the window.
    pub moves: Vec<Rect>,
    /// For each drag area, at the same index in `moves`, the parts where an in-app hit lies over its band: an
    /// interactive widget shown above the band's component, such as a bar's button or menu. A press there goes to
    /// that widget under the press-target rule (8.3), so the window does not move from that area there. A cover
    /// belongs to its own area only: a drag area shown above another (a modal's strip over the title bar) covers
    /// the lower one and still answers itself.
    pub covers: Vec<Vec<Rect>>,
}

impl CaptionRegions {
    /// What lies at `point`: a button wins over an edge, and an edge over a drag area. A drag area answers only where
    /// none of its covers lies, so its band is the top in-app hit there.
    pub fn hit(&self, point: Pos2) -> Option<WindowHit> {
        let moves =
            || self.moves.iter().zip(&self.covers).any(|(rect, covers)| rect.contains(point) && !covers.iter().any(|cover| cover.contains(point)));
        self.buttons
            .iter()
            .find(|(_, rect)| rect.contains(point))
            .map(|(button, _)| WindowHit::Caption(*button))
            .or_else(|| self.edges.iter().find(|(_, rect)| rect.contains(point)).map(|(edge, _)| WindowHit::Resize(*edge)))
            .or_else(|| moves().then_some(WindowHit::Move))
    }
}

/// What a window's last complete pass published for its hit test: the regions and the scale they are in.
#[derive(Clone, Debug)]
struct Published {
    regions: CaptionRegions,
    /// Physical pixels per point of the viewport, interface zoom included.
    pixels_per_point: f32,
}

/// The Windows hit test of one window: the window procedure asks [`HitSink::answer`] where the OS asks for a hit
/// test, and the answer comes from the exclusive parts the window's last pass declared, so the caption buttons,
/// edges and drag areas the app draws are the ones the OS acts on (snap layouts, native move and resize). The sink
/// holds the scale with the regions, so the window procedure needs nothing from egui.
///
/// Over the maximize button the pointer lies in the non-client area and the app gets no client pointer, so the
/// procedure reports the button's hover, press and release through [`Hits::caption`]; the next pass turns them into
/// the pointer events the button would have had. [`WindowHost::install_hit_sink`] makes the sink; the platform layer
/// that owns the window procedure holds it.
#[derive(Clone, Debug, Default)]
pub struct HitSink {
    published: Arc<Mutex<Option<Published>>>,
    /// The caption events the window procedure reported since the last pass.
    events: Arc<Mutex<Vec<CaptionEvent>>>,
    /// The caption button the window procedure last reported the pointer over, until it reports it left.
    over: Arc<Mutex<Option<Button>>>,
    /// The window to repaint when an event arrives from the window procedure.
    wake: Option<(Context, ViewportId)>,
    /// The window's background as of its last pass (egui's panel fill, which the theme sets), for the window
    /// procedure to fill a growing window's new area with until the next frame reaches it.
    background: Arc<Mutex<Option<[u8; 3]>>>,
    /// The window shows a layer of another window above the palettes: a press leaves the keyboard with that window, and
    /// the window stays transparent.
    lifted: bool,
}

impl HitSink {
    pub(super) fn linked(ctx: &Context, viewport: ViewportId, lifted: bool) -> Self {
        HitSink { wake: Some((ctx.clone(), viewport)), lifted, ..HitSink::default() }
    }

    /// What lies at `pixel`, in physical pixels from the top left of the window's client area: the hit test's screen
    /// point after `ScreenToClient`. `None` where no exclusive part lies there: the window procedure leaves the hit
    /// test to the window's content.
    pub fn answer(&self, pixel: Pos2) -> Option<WindowHit> {
        let published = self.published.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let Published { regions, pixels_per_point } = published.as_ref()?;
        regions.hit((pixel.to_vec2() / *pixels_per_point).to_pos2())
    }

    fn publish(&self, published: Option<Published>) {
        *self.published.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = published;
    }

    fn set_background(&self, color: egui::Color32) {
        *self.background.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some([color.r(), color.g(), color.b()]);
    }

    fn take_events(&self) -> Vec<CaptionEvent> {
        std::mem::take(&mut *self.events.lock().unwrap_or_else(std::sync::PoisonError::into_inner))
    }

    fn over(&self) -> Option<Button> {
        *self.over.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

impl Hits for HitSink {
    fn zone_at(&self, pixel: [f32; 2]) -> Option<Zone> {
        Some(match self.answer(Pos2::new(pixel[0], pixel[1]))? {
            WindowHit::Move => Zone::Move,
            WindowHit::Resize(edge) => Zone::Edge(edge_of(edge)),
            WindowHit::Caption(button) => Zone::Button(button),
        })
    }

    fn caption(&self, event: CaptionEvent) {
        {
            let mut over = self.over.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            match event {
                CaptionEvent::Hover(button) => *over = Some(button),
                CaptionEvent::Leave | CaptionEvent::Cancel => *over = None,
                _ => {}
            }
        }
        self.events.lock().unwrap_or_else(std::sync::PoisonError::into_inner).push(event);
        if let Some((ctx, viewport)) = &self.wake {
            ctx.request_repaint_of(*viewport);
        }
    }
    fn background(&self) -> Option<[u8; 3]> {
        self.background.lock().unwrap_or_else(std::sync::PoisonError::into_inner).filter(|_| !self.lifted)
    }

    fn activates(&self) -> bool {
        !self.lifted
    }
}

/// The platform layer's name for `edge`.
fn edge_of(edge: ResizeEdge) -> Edge {
    match edge {
        ResizeEdge::Top => Edge::Top,
        ResizeEdge::Bottom => Edge::Bottom,
        ResizeEdge::Left => Edge::Left,
        ResizeEdge::Right => Edge::Right,
        ResizeEdge::TopLeft => Edge::TopLeft,
        ResizeEdge::TopRight => Edge::TopRight,
        ResizeEdge::BottomLeft => Edge::BottomLeft,
        ResizeEdge::BottomRight => Edge::BottomRight,
    }
}

/// Caption replay distinguishes physical evidence from synthetic numeric cleanup.
#[derive(Default)]
pub(super) struct CaptionReplay {
    pub pointed: bool,
    pub pressed: bool,
    pub numeric_cleanup: bool,
}

/// Turns the caption events the window procedure reported for `viewport` into the pointer events the caption button
/// would have had, so the button looks and acts as on the other platforms: a hover moves the pointer onto it, a press
/// presses the primary button, a release releases it there (a click), and a leave or a cancelled press moves the
/// pointer away first so the release is no click. A double click on a drag area moves the pointer there and is kept
/// for the pass ([`band_double_at`]) rather than replayed: its four button events in one pass would end the first press
/// with the second, and the second press's double click would never be reported (photocraft#26232).
///
/// A pointer that reaches the button from the client area also leaves the client area, so winit reports the pointer
/// gone in the same frame as the hover or a later one. While the procedure holds the pointer over the button, that
/// leave is the pointer moving onto the button, not away from the window: it moves the pointer onto the button
/// instead, so the button keeps its hover (photocraft#21947).
pub(super) fn replay_caption_events(ctx: &Context, viewport: ViewportId, input: &mut RawInput) -> CaptionReplay {
    let Some(sink) = PerViewport::<Record>::with(ctx, viewport, |record| record.sink.clone()) else { return CaptionReplay::default() };
    let events = sink.take_events();
    let over = sink.over();
    let client_left = over.is_some() && input.events.iter().any(|event| matches!(event, egui::Event::PointerGone));
    if events.is_empty() && !client_left {
        return CaptionReplay::default();
    }
    let (buttons, moves) =
        with_exclusive(ctx, viewport, |exclusive| exclusive.done.as_ref().map(|regions| (regions.buttons.clone(), regions.moves.clone())))
            .unwrap_or_default();
    let center = |button: Button| buttons.iter().find(|(held, _)| *held == button).map(|(_, rect)| rect.center());
    let press = |pos, button, pressed| egui::Event::PointerButton { pos, button, pressed, modifiers: egui::Modifiers::NONE };
    let primary = |pos, pressed| press(pos, egui::PointerButton::Primary, pressed);
    let scale = scale::pixels_per_point(ctx).max(f32::EPSILON);
    // Only a position on a drag area is replayed there.
    let on_band = |pixel: [f32; 2]| {
        let at = Pos2::new(pixel[0] / scale, pixel[1] / scale);
        moves.iter().any(|rect| rect.contains(at)).then_some(at)
    };
    let mut replay = Vec::new();
    let mut pointed = false;
    let mut numeric_cleanup = false;
    for event in events {
        let synthetic = matches!(&event, CaptionEvent::Cancel);
        // Cancel replays its own release, so H4 need not synthesize one. Retire the
        // lifted contact separately without claiming physical delivery or its origin.
        numeric_cleanup |= synthetic;
        let before = replay.len();
        match event {
            CaptionEvent::Hover(caption) => replay.extend(center(caption).map(egui::Event::PointerMoved)),
            CaptionEvent::Press(caption) => {
                if let Some(at) = center(caption) {
                    replay.extend([egui::Event::PointerMoved(at), primary(at, true)]);
                }
            }
            CaptionEvent::Release(caption) => replay.extend(center(caption).map(|at| primary(at, false))),
            CaptionEvent::Leave => replay.push(egui::Event::PointerGone),
            CaptionEvent::Cancel => replay.extend([egui::Event::PointerMoved(OUTSIDE), primary(OUTSIDE, false), egui::Event::PointerGone]),
            CaptionEvent::BandDouble(pixel) => {
                if let Some(at) = on_band(pixel) {
                    replay.push(egui::Event::PointerMoved(at));
                    PerViewport::<Record>::with(ctx, viewport, |record| record.band_double = Some(at));
                }
            }
            CaptionEvent::BandMenu(pixel) => {
                if let Some(at) = on_band(pixel) {
                    replay.extend([
                        egui::Event::PointerMoved(at),
                        press(at, egui::PointerButton::Secondary, true),
                        press(at, egui::PointerButton::Secondary, false),
                    ]);
                }
            }
            _ => {}
        }
        // Cancellation ends the press but is not evidence of physical pointer delivery.
        if !synthetic {
            pointed |= replay.iter().skip(before).any(|event| matches!(event, egui::Event::PointerMoved(_) | egui::Event::PointerButton { .. }));
        }
    }
    if let Some(at) = over.and_then(center) {
        for event in &mut input.events {
            if matches!(event, egui::Event::PointerGone) {
                *event = egui::Event::PointerMoved(at);
                pointed = true;
            }
        }
    }
    // Before the events winit delivered in the same frame: a pointer that moved on from the button to the client
    // area is the later fact.
    let pressed = replay.iter().any(|event| matches!(event, egui::Event::PointerButton { pressed: true, .. }));
    input.events.splice(0..0, replay);
    ctx.request_repaint_of(viewport);
    CaptionReplay { pointed, pressed, numeric_cleanup }
}

/// Whether the window procedure reported a double click inside `band`, a drag area of `viewport`'s window, for this
/// pass. The system took both presses of it (the drag area is the window's caption to it), so no press of the app
/// counts it.
pub(crate) fn band_double_at(ctx: &Context, viewport: ViewportId, band: Rect) -> bool {
    PerViewport::<Record>::with(ctx, viewport, |record| record.band_double.is_some_and(|at| band.contains(at)))
}

/// A position outside every window: a release there ends a press without a click.
const OUTSIDE: Pos2 = Pos2::new(-1.0, -1.0);

/// The regions the parts `parts` of the running pass declare; `None` for none. A drag area's covers are read from
/// the pass's widgets, so this runs at the end of the pass.
fn regions_of(ctx: &Context, viewport: ViewportId, parts: &[ExclusivePart]) -> Option<CaptionRegions> {
    if parts.is_empty() {
        return None;
    }
    let mut regions = CaptionRegions::default();
    for ExclusivePart { owner, part, hit, rect } in parts {
        match hit {
            WindowHit::Move => {
                regions.moves.push(*rect);
                regions.covers.push(covers_of(ctx, viewport, *owner, *part, *rect));
            }
            WindowHit::Resize(edge) => regions.edges.push((*edge, *rect)),
            WindowHit::Caption(button) => regions.buttons.push((*button, *rect)),
        }
    }
    Some(regions)
}

/// The parts of the drag area `band`, the part `part` of the component `owner`, where an in-app hit lies over it,
/// clipped to the band: each interactive egui widget of the running pass that egui's hit test puts above the
/// component's widgets, and each of the component's own shapes that a press there goes to instead of the band (a
/// member over it, a higher part). The component's widgets resolve as the component (8.3), so they are not hits
/// over the band themselves. Another component's widget resolves the same way: only its parts that take a press
/// cover the band, so a dialog's title row covers it with its close button and not with its whole row, whose title
/// leaves the press to the band (photocraft: Preferences in its own window did not move by its title row).
fn covers_of(ctx: &Context, viewport: ViewportId, owner: Id, part: PartRef, band: Rect) -> Vec<Rect> {
    let over = pointer::over_part(ctx, viewport, owner, part);
    widgets::above(ctx, owner, &over.widgets)
        .into_iter()
        .flat_map(|(widget, rect)| match pointer::press_shapes_of_widget(ctx, viewport, widget) {
            Some(shapes) => shapes.into_iter().map(|shape| shape.intersect(rect)).collect(),
            None => vec![rect],
        })
        .chain(over.above)
        .map(|cover| cover.intersect(band))
        .filter(|cover| cover.is_positive())
        .collect()
}

/// Keeps the regions of the running pass's exclusive parts for [`WindowHost::caption_regions`] and gives them to
/// the viewport's hit-test sink. A double click the window procedure reported for the pass ([`band_double_at`]) ends
/// with it. The sink of a palette that a modal in another window blocks gets none, so the system neither moves nor
/// resizes that palette.
pub(super) fn publish_regions(ctx: &Context, viewport: ViewportId) {
    PerViewport::<Record>::with(ctx, viewport, |record| record.band_double = None);
    let parts = with_exclusive(ctx, viewport, |exclusive| exclusive.current.clone());
    let regions = regions_of(ctx, viewport, &parts);
    with_exclusive(ctx, viewport, |exclusive| {
        exclusive.last = parts;
        exclusive.done = regions.clone();
    });
    let (sink, palette) = PerViewport::<Record>::with(ctx, viewport, |record| {
        let palette = record.level == Some(WindowLevel::Palette) && record.kind != Some(WindowKind::Document);
        (record.sink.clone(), palette)
    });
    if let Some(sink) = sink {
        let pixels_per_point = scale::pixels_per_point(ctx);
        let blocked = palette && overlay::modal_elsewhere(ctx, viewport);
        sink.publish(regions.filter(|_| !blocked).map(|regions| Published { regions, pixels_per_point }));
        sink.set_background(ctx.global_style().visuals.panel_fill);
    }
}

/// Whether the platform answers the hit test of `viewport`'s window from the app's exclusive parts.
pub(crate) fn hit_sink_installed(ctx: &Context, viewport: ViewportId) -> bool {
    PerViewport::<Record>::with(ctx, viewport, |record| record.sink.is_some())
}

/// An exclusive part as its component declared it.
#[derive(Clone, Debug)]
struct ExclusivePart {
    owner: Id,
    part: PartRef,
    hit: WindowHit,
    rect: Rect,
}

/// A viewport's exclusive parts as the running pass declares them, and as the last complete pass published them.
#[derive(Default)]
pub(super) struct Exclusive {
    current: Vec<ExclusivePart>,
    last: Vec<ExclusivePart>,
    pub(super) done: Option<CaptionRegions>,
}

impl Stored for Exclusive {}

pub(super) fn with_exclusive<R>(ctx: &Context, viewport: ViewportId, f: impl FnOnce(&mut Exclusive) -> R) -> R {
    PerViewport::<Stamped<Exclusive>>::with_pass(
        ctx,
        viewport,
        pass::pass_nr(ctx, viewport),
        |exclusive, step| {
            exclusive.current.clear();
            if matches!(step, PassStep::Skipped) {
                exclusive.last.clear();
                exclusive.done = None;
            }
        },
        f,
    )
}

/// The exclusive parts of the last complete pass at the pointer. Keep their identities so the
/// app-side hit test can apply caption precedence to the same shapes as the native hit sink.
pub(crate) fn exclusive_at(ctx: &Context, viewport: ViewportId, at: Pos2) -> smallvec::SmallVec<[(Id, PartRef, WindowHit); 4]> {
    with_exclusive(ctx, viewport, |exclusive| {
        exclusive.last.iter().filter(|part| part.rect.contains(at)).map(|part| (part.owner, part.part, part.hit)).collect()
    })
}

/// Records that `part` of the component `owner` is, over `rect`, what `hit` says for the running viewport's window. A
/// part declared again in the same pass replaces its entry. A settled memoized view that replays its last run declares
/// its parts again, so a settled title bar keeps its caption regions.
pub(crate) fn note_exclusive(ctx: &Context, owner: Id, part: PartRef, hit: WindowHit, rect: Rect) {
    crate::runtime::replay::journal(ctx, || (owner, part, hit, rect), |ctx, &(owner, part, hit, rect)| note_exclusive(ctx, owner, part, hit, rect));
    with_exclusive(ctx, pass::current_viewport(ctx), |exclusive| {
        let entry = ExclusivePart { owner, part, hit, rect };
        match exclusive.current.iter_mut().find(|held| held.owner == owner && held.part == part) {
            Some(held) => *held = entry,
            None => exclusive.current.push(entry),
        }
    });
}
