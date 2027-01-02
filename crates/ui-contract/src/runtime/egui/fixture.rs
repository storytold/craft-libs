//! The egui calls `craft_ui::testing` needs: frames, raw input and options that apps reach only through the runtime.

use egui::emath::TSTransform;
use egui::epaint::ClippedShape;
use egui::{Context, Event, Key, Modifiers, Pos2, Rect, Shape, Ui, Vec2, ViewportCommand};
use std::sync::Arc;

use super::injected;
pub(crate) use super::injected::{key_press, key_release, key_repeat, modifiers_changed, pointer_moved, text_event};
use super::memory::Service;

thread_local! {
    /// How many frames a test fixture drives are open on this thread.
    static DRIVING: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}

/// Whether the running frame is one a test fixture drives. The records only trials read (the step log, findings, the
/// style record and the measuring-run guard) are kept in these frames only, so an app built with the testing
/// feature, such as the gallery, does not pay for them.
pub(crate) fn driving() -> bool {
    DRIVING.with(std::cell::Cell::get) > 0
}

/// Runs `f`, a frame a test fixture drives.
fn drive<R>(f: impl FnOnce() -> R) -> R {
    struct Driving;
    impl Drop for Driving {
        fn drop(&mut self) {
            DRIVING.with(|depth| depth.set(depth.get() - 1));
        }
    }
    DRIVING.with(|depth| depth.set(depth.get() + 1));
    let _driving = Driving;
    f()
}

/// What a frame sent out that trials read.
pub(crate) struct FrameResult {
    /// The frame sent a close command.
    pub closed: bool,
    /// The cursor the frame's output asked for.
    pub cursor: egui::CursorIcon,
    /// The cursor image the frame's output asked for.
    pub cursor_image: Option<egui::CustomCursorImage>,
    /// The wait egui asks for before the root viewport's next pass; `Duration::MAX` when it asks for none.
    pub repaint_delay: std::time::Duration,
    /// The AccessKit tree update of the frame, each node's bounds as the runtime laid it out.
    pub tree: Option<crate::runtime::egui::access::AccessTree>,
    /// The AccessKit tree update of the frame as the platform gets it: each node's bounds clamped into its clip.
    pub platform_tree: Option<crate::runtime::egui::access::AccessTree>,
    /// What the frame's `PlatformOutput.ime` said.
    pub ime: Option<ImeSeen>,
    /// The texts the frame put on the clipboard.
    pub copied: Vec<String>,
    /// What the frame asked the host to open (`FrameOutput::opened`).
    pub opened: Vec<crate::runtime::open::OpenRequest>,
    /// The text runs the frame painted.
    pub texts: Vec<PaintedText>,
    /// The visual bounds of every shape the frame painted, within its clip rect. A shape with no extent (egui reports an empty galley's
    /// bounds as NaN) has none, and a shadow (a blurred rect) is no paint bound.
    pub bounds: Vec<Rect>,
    /// Half the stroke width of the shape behind `bounds[i]`: how far its edge may overshoot a rect it was drawn to.
    pub overshoot: Vec<f32>,
    /// The texture changes the frame sent, for a renderer.
    pub textures: egui::TexturesDelta,
    /// The shapes the frame painted, as a renderer takes them.
    pub shapes: Vec<egui::epaint::ClippedShape>,
    /// The frame's pixels per point.
    pub pixels_per_point: f32,
}

/// A text run a frame painted.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct PaintedText {
    /// Where the run lies, in points.
    pub rect: Rect,
    /// The layout cut text.
    pub elided: bool,
    /// The run's full text.
    pub text: String,
    /// The screen y of the run's first baseline.
    pub baseline: f32,
    /// The clip rect the run was painted under.
    pub clip: Rect,
}

/// The IME output of a frame: the owner widget, whether it asks the OS to interrupt a composition, the caret rect.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct ImeSeen {
    /// The widget that owns the IME.
    pub owner: egui::Id,
    /// The OS composition is to be interrupted.
    pub interrupt: bool,
    /// The reset the frame asked for; a trial answers it with `Event::ImeResetCompleted`.
    pub reset: Option<egui::ImeResetId>,
    /// Where the candidate window opens.
    pub caret: Rect,

    /// The IME context the output belongs to; it changes with the owner, its epoch, its focus or its purpose.
    pub generation: u64,
    /// The bounded committed text around the caret, or `Unavailable`.
    pub surrounding: egui::output::IMESurroundingText,
    /// Whether the input method made the change to `surrounding`.
    pub cause: egui::output::ImeChangeCause,
}

/// The files the OS hovers over or drops on a frame's window, by name; a hovered file also has the media type the OS gave.
/// `read` are pathless files dropped in the frame whose bytes the page reads after it, by name with the bytes the read
/// gives. `given` are files dropped in the frame by a relative name with their bytes at hand, as a browser hands them over.
#[derive(Clone, Debug, Default)]
pub(crate) struct OsFiles {
    pub hovered: Vec<(String, String)>,
    pub dropped: Vec<String>,
    pub read: Vec<(String, Vec<u8>)>,
    pub given: Vec<(String, Vec<u8>)>,
}

/// The viewport facts a frame reports: the root window's inner rect when the frame is the root's (`inner`), and its
/// focus: a window-focus event also sets the root viewport's focus fact, as a host reports both, and the fact stays
/// until the next such event. Before any event the focus is unknown. The root's input
/// reports the same focus (`RawInput::focused`), a window with focus while it is unknown.
fn window_facts(
    ctx: &Context,
    events: &[Event],
    native_pixels_per_point: Option<f32>,
    inner: Option<Rect>,
) -> egui::ViewportIdMap<egui::ViewportInfo> {
    let last = events.iter().rev().find_map(|event| if let Event::WindowFocused(focused) = event { Some(*focused) } else { None });
    let focused = Service::<WindowFocus>::run(ctx, |state| {
        state.0 = last.or(state.0);
        state.0
    });
    std::iter::once((
        egui::ViewportId::ROOT,
        egui::ViewportInfo { focused, native_pixels_per_point, inner_rect: inner, ..egui::ViewportInfo::default() },
    ))
    .collect()
}

/// The focus the fixture's window last reported; unset before any focus event.
#[derive(Default)]
struct WindowFocus(Option<bool>);

/// The child windows of the root that are open: each opens with its first frame and stays listed in every frame's
/// viewports, as eframe lists every open viewport, until a test closes it ([`close_viewport`]) or the app sends it
/// `ViewportCommand::Close`.
#[derive(Default)]
struct OpenChildren(Vec<egui::ViewportId>);

/// The open child windows, with `viewport` opened first when it is a child.
fn open_children(ctx: &Context, viewport: egui::ViewportId) -> Vec<egui::ViewportId> {
    Service::<OpenChildren>::run(ctx, |open| {
        if viewport != egui::ViewportId::ROOT && !open.0.contains(&viewport) {
            open.0.push(viewport);
        }
        open.0.clone()
    })
}

/// One run of `ui` on `input`; a root pass declares the open `children` after it, as an eframe app shows each of its
/// windows every frame: egui keeps a child viewport only while its parent's passes show it. Each child's content runs
/// in its own frames, so the declaration shows nothing. A fault in the frame's accessibility tree is reported before the
/// next frame.
fn run_ui(ctx: &Context, input: RawInput, children: &[egui::ViewportId], mut ui: impl FnMut(&mut Ui)) -> egui::FullOutput {
    let root = input.viewport_id == egui::ViewportId::ROOT;
    let output = ctx.run_ui(input, |top| {
        ui(top);
        if root && !children.is_empty() {
            let embedded = ctx.embed_viewports();
            ctx.set_embed_viewports(false);
            for child in children {
                ctx.show_viewport_deferred(*child, egui::ViewportBuilder::default(), |_, _| {});
            }
            ctx.set_embed_viewports(embedded);
        }
    });
    super::access::report_kept_fault(ctx, None);
    output
}

/// Closes the child window `viewport`: later frames no longer list it.
pub(crate) fn close_viewport(ctx: &Context, viewport: egui::ViewportId) {
    Service::<OpenChildren>::run(ctx, |open| open.0.retain(|held| *held != viewport));
}

/// The fixture's reset bridge, as egui-winit keeps one per window: the reset request it holds for each viewport, and
/// the requests it dropped, which the next frame reports as `Event::ImeResetRetired`.
#[derive(Default)]
struct ImeResets {
    pending: egui::ViewportIdMap<(egui::ImeResetId, (egui::Id, u64, egui::IMEPurpose))>,
    retired: Vec<egui::ImeResetId>,
}

impl ImeResets {
    fn retire(&mut self, viewport: egui::ViewportId) {
        self.retired.extend(self.pending.remove(&viewport).map(|(id, _)| id));
    }

    /// The frame's input: a completion ends the request, a window focus loss drops it, and the requests dropped since
    /// the last frame are reported after the frame's own events.
    fn input(&mut self, viewport: egui::ViewportId, events: &mut Vec<Event>) {
        for event in events.iter() {
            match event {
                Event::ImeResetCompleted { request_id } if self.pending.get(&viewport).is_some_and(|(id, _)| id == request_id) => {
                    self.pending.remove(&viewport);
                }
                Event::WindowFocused(false) => self.retire(viewport),
                _ => {}
            }
        }
        events.extend(self.retired.drain(..).map(|request_id| Event::ImeResetRetired { request_id }));
    }

    /// The frame's output: egui's dropped requests, a pass with no IME output or another IME context, and a newer
    /// request each drop the request held.
    fn output(&mut self, viewport: egui::ViewportId, output: &egui::PlatformOutput) {
        self.retired.extend(output.retired_ime_resets.iter().copied());
        let Some(ime) = &output.ime else {
            self.retire(viewport);
            return;
        };
        let context = (ime.owner, ime.context_generation, ime.purpose);
        if self.pending.get(&viewport).is_some_and(|(_, held)| *held != context) {
            self.retire(viewport);
        }
        if let Some(id) = ime.reset_request
            && self.pending.get(&viewport).is_none_or(|(held, _)| *held != id)
        {
            self.retire(viewport);
            self.pending.insert(viewport, (id, context));
        }
    }
}

/// Runs one pass of `viewport` at `time` seconds with `events` and `files`, on a window of `native_pixels_per_point`
/// (egui's default when `None`). A viewport other than the root is a child window of the root, which stays live; the
/// child stays open in every later frame, the root's included, until it is closed.
#[expect(clippy::too_many_arguments, reason = "the arguments are the facts of one frame, and every caller passes them all")]
pub(crate) fn run_frame(
    ctx: &Context,
    time: f64,
    screen: Vec2,
    native_pixels_per_point: Option<f32>,
    viewport: egui::ViewportId,
    mut events: Vec<Event>,
    files: OsFiles,
    ui: impl FnMut(&mut Ui),
) -> FrameResult {
    let screen = Rect::from_min_size(Pos2::ZERO, screen);
    let hovered_files = files.hovered.iter().map(|(name, mime)| egui::HoveredFile { path: Some(name.into()), mime: mime.clone() }).collect();
    let dropped_files = files
        .dropped
        .iter()
        .map(|name| Arc::new(super::files::DroppedPath(name.into())) as egui::DroppedFileHandle)
        .chain(
            files.given.into_iter().map(|(name, bytes)| Arc::new(super::files::DroppedBytes { name: name.into(), bytes }) as egui::DroppedFileHandle),
        )
        .collect();
    // The web drop of a pathless file: its reads open in the pass of the drop, and their bytes arrive after it.
    if !files.read.is_empty() {
        super::files::open_reads(ctx, viewport, files.read.len());
    }
    Service::<ImeResets>::run(ctx, |resets| resets.input(viewport, &mut events));
    let mut viewports = window_facts(ctx, &events, native_pixels_per_point, (viewport == egui::ViewportId::ROOT).then_some(screen));
    let focused = viewport != egui::ViewportId::ROOT || viewports.get(&egui::ViewportId::ROOT).and_then(|info| info.focused).unwrap_or(true);
    let children = open_children(ctx, viewport);
    for child in &children {
        viewports
            .insert(*child, egui::ViewportInfo { parent: Some(egui::ViewportId::ROOT), native_pixels_per_point, ..egui::ViewportInfo::default() });
    }
    let input = RawInput {
        screen_rect: Some(screen),
        time: Some(time),
        viewport_id: viewport,
        focused,
        events,
        hovered_files,
        dropped_files,
        viewports,
        ..RawInput::default()
    };
    let mut output = drive(|| run_ui(ctx, input, &children, ui));
    Service::<ImeResets>::run(ctx, |resets| resets.output(viewport, &output.platform_output));
    for (name, bytes) in files.read {
        let file = crate::runtime::drag::OsFile { name, path: None, mime: String::new(), bytes: Some(bytes.into()), handle: None };
        super::files::post(ctx, viewport, Some(file));
    }
    let mut flat = Vec::new();
    for clipped in &output.shapes {
        flatten_ref(&clipped.shape, clipped.transform_after_tessellation, clipped.clip_rect, false, &mut flat);
    }
    let (pixels_per_point, options) = (output.pixels_per_point, ctx.tessellation_options(|options| *options));
    // A shape shows only inside its clip rect.
    let (bounds, overshoot): (Vec<Rect>, Vec<f32>) = flat
        .iter()
        .filter_map(|(shape, transform, clip, in_chunk)| {
            if !fixture_draws(shape, *transform, *clip, *in_chunk, pixels_per_point, options) || is_shadow(shape) {
                return None;
            }
            let rect = match shape {
                Shape::Text(text) if *transform != TSTransform::IDENTITY && options.round_text_to_pixels => {
                    let mut text = text.clone();
                    text.pos = egui::emath::GuiRounding::round_to_pixels(text.pos, pixels_per_point);
                    text.visual_bounding_rect()
                }
                _ => shape.visual_bounding_rect(),
            };
            if !rect.is_finite() {
                return None;
            }
            let moved = *transform * rect;
            // egui mirrors the vertices of a shape it draws under a negative scale, so its drawn rect is the moved one's
            // corners in order. A callback keeps the moved rect as egui passes it on.
            let flipped = transform.scaling < 0.0 && !matches!(shape, Shape::Callback(_));
            let moved = if flipped { Rect::from_two_pos(moved.min, moved.max) } else { moved };
            Some((moved.intersect(*clip), stroke_width(shape) * transform.scaling.abs() / 2.0))
        })
        .filter(|(rect, _)| rect.is_finite() && rect.min.x <= rect.max.x && rect.min.y <= rect.max.y)
        .unzip();
    let texts = flat
        .iter()
        .filter_map(|(shape, transform, clip, in_chunk)| match shape {
            Shape::Text(text) => {
                if !fixture_draws(shape, *transform, *clip, *in_chunk, pixels_per_point, options) {
                    return None;
                }
                let full = super::painted::full_text_of_painted(ctx, &text.galley);
                let baseline = text.galley.rows.first().map_or(0.0, |placed| match placed.row.glyphs.first() {
                    Some(glyph) => placed.pos.y + glyph.pos.y,
                    None => placed.pos.y + placed.row.size.y,
                });
                // egui snaps a text origin before a paint transform; an untransformed text is reported at its own origin.
                let pos = if options.round_text_to_pixels && *transform != TSTransform::IDENTITY {
                    egui::emath::GuiRounding::round_to_pixels(text.pos, pixels_per_point)
                } else {
                    text.pos
                };
                Some(PaintedText {
                    rect: {
                        let moved = *transform * text.galley.rect.translate(pos.to_vec2());
                        Rect::from_two_pos(moved.min, moved.max)
                    },
                    baseline: transform.scaling * (pos.y + baseline) + transform.translation.y,
                    elided: full.is_some(),
                    text: full.unwrap_or_else(|| text.galley.job.text.clone()),
                    clip: *clip,
                })
            }
            _ => None,
        })
        .collect();
    let closed = output.viewport_output.values().any(|viewport| viewport.commands.iter().any(|command| matches!(command, ViewportCommand::Close)));
    let closing: Vec<egui::ViewportId> = output
        .viewport_output
        .iter()
        .filter(|(id, out)| **id != egui::ViewportId::ROOT && out.commands.iter().any(|command| matches!(command, ViewportCommand::Close)))
        .map(|(id, _)| *id)
        .collect();
    for child in closing {
        close_viewport(ctx, child);
    }
    let repaint_delay = output.viewport_output.get(&egui::ViewportId::ROOT).map_or(std::time::Duration::MAX, |viewport| viewport.repaint_delay);
    let copied = output
        .platform_output
        .commands
        .iter()
        .filter_map(|command| if let egui::OutputCommand::CopyText(text) = command { Some(text.clone()) } else { None })
        .collect();
    // The pass's own open requests, then the egui `OpenUrl` commands no installed link opener took out of the output
    // (what the integration would open).
    let mut opened = crate::runtime::frame::take_opened(ctx);
    opened.extend(output.platform_output.commands.iter().filter_map(|command| match command {
        egui::OutputCommand::OpenUrl(open) => Some(crate::runtime::open::OpenRequest::url(open.url.clone(), open.new_tab)),
        _ => None,
    }));
    let platform_tree = crate::runtime::egui::access::tree_of(&mut output);
    // A context without the runtime keeps no settled update, and its platform update carries the bounds as laid out.
    // A frame's output carries no hinted set, so the fallback reports no node hinted.
    let tree = crate::runtime::egui::access::kept_tree(ctx, viewport).or_else(|| platform_tree.clone());
    FrameResult {
        closed,
        copied,
        opened,
        texts,
        bounds,
        overshoot,
        cursor: output.platform_output.cursor_icon,
        cursor_image: output.platform_output.cursor_image.clone(),
        repaint_delay,
        tree,
        platform_tree,
        ime: output.platform_output.ime.as_ref().map(|ime| ImeSeen {
            owner: ime.owner,
            interrupt: ime.should_interrupt_composition,
            reset: ime.reset_request,
            caret: ime.cursor_rect,
            generation: ime.context_generation,
            surrounding: ime.surrounding_text.clone(),
            cause: ime.change_cause,
        }),
        textures: std::mem::take(&mut output.textures_delta),
        shapes: output.shapes,
        pixels_per_point: output.pixels_per_point,
    }
}

/// Whether a press of `key` is in this pass's input, that is, no component took it.
pub(crate) fn key_reached(ctx: &Context, key: Key) -> bool {
    ctx.input(|input| input.key_pressed(key))
}

/// Gives egui back the option the runtime turns off at install: `Cmd` with `=` or `-` zooms the interface.
pub(crate) fn allow_zoom_keys(ctx: &Context) {
    ctx.options_mut(|options| options.zoom_with_keyboard = true);
}

/// Sets egui's click options, as an app does for its own widgets: the longest movement and the longest press that
/// still count as a click.
#[cfg(feature = "suite")]
pub(crate) fn set_click_options(ctx: &Context, distance: f32, seconds: f64) {
    ctx.options_mut(|options| {
        options.input_options.max_click_dist = distance;
        options.input_options.max_click_duration = seconds;
    });
}

/// Sets egui's surrender option, the app's rule for its own focused widgets: with `never`, a click elsewhere leaves
/// their focus; otherwise egui's default, which surrenders it on a click elsewhere.
#[cfg(feature = "suite")]
pub(crate) fn set_app_surrender(ctx: &Context, never: bool) {
    let rule = if never { egui::SurrenderFocusOn::Never } else { egui::SurrenderFocusOn::Clicks };
    ctx.options_mut(|options| options.input_options.surrender_focus_on = rule);
}

/// Whether egui's surrender option is egui's default, a click elsewhere.
#[cfg(feature = "suite")]
pub(crate) fn app_surrenders_on_click(ctx: &Context) -> bool {
    ctx.options(|options| options.input_options.surrender_focus_on == egui::SurrenderFocusOn::Clicks)
}

/// egui's click options: the longest movement and the longest press that still count as a click.
#[cfg(feature = "suite")]
pub(crate) fn click_options(ctx: &Context) -> (f32, f64) {
    ctx.options(|options| (options.input_options.max_click_dist, options.input_options.max_click_duration))
}

/// A fresh context with no plugin and AccessKit on.
pub(crate) fn bare_context() -> Context {
    let ctx = Context::default();
    super::fonts::set_definitions(&ctx, test_fonts());
    ctx.enable_accesskit();
    ctx
}

/// The font definitions of every test context: egui's default faces from `fonts::deflated_default_definitions`, the
/// set the font stack starts from. `egui::FontDefinitions::default()` would not do: it holds egui's faces only when
/// some crate in the build turns on egui's `default_fonts` feature, so the fixture would measure differently from
/// one build to the next.
fn test_fonts() -> egui::FontDefinitions {
    static FONTS: std::sync::OnceLock<egui::FontDefinitions> = std::sync::OnceLock::new();
    FONTS
        .get_or_init(|| {
            let mut definitions = crate::fonts::deflated_default_definitions();
            // A fixture reads text through the AccessKit tree and the painted bounds, never the atlas pixels, and
            // hinting changes only how outlines are rasterized (advances and layout do not read it). Without it no
            // face builds a hinting instance and no glyph runs the hinter. An app's own stack (`UiFonts::install`)
            // keeps hinting, which the review renders use.
            for data in definitions.font_data.values_mut() {
                let mut face = (**data).clone();
                face.tweak.hinting = Some(false);
                *data = Arc::new(face);
            }
            definitions
        })
        .clone()
}

/// A paragraph of `text` wrapped to the available width.
pub(crate) fn wrapped_text(ui: &mut Ui, text: &str) {
    ui.add(egui::Label::new(text).wrap());
}

/// The test font definitions with the proportional family's first font moved to the end, a change that
/// needs a new layout of every text.
pub(crate) fn reordered_fonts() -> egui::FontDefinitions {
    let mut definitions = test_fonts();
    if let Some(proportional) = definitions.families.get_mut(&egui::FontFamily::Proportional)
        && !proportional.is_empty()
    {
        proportional.rotate_left(1);
    }
    definitions
}

/// The `shapes` that a frame of `ctx` painted, flattened as [`flatten`] does, each with the clip rect it shows inside.
/// Mirrored text returns its visible underlines as separate line segments immediately after the text, whose underline is `Stroke::NONE`.
pub(crate) fn flattened(ctx: &Context, shapes: impl IntoIterator<Item = ClippedShape>, pixels_per_point: f32) -> Vec<(Shape, Rect)> {
    let mut flat = Vec::new();
    let options = ctx.tessellation_options(|options| *options);
    for clipped in shapes {
        flatten(clipped, pixels_per_point, options, &mut flat);
    }
    flat
}

/// Runs one frame like `run_frame`, without events, and returns egui's output with the texture changes, which the caller
/// takes or clears.
pub(crate) fn run_frame_output(
    ctx: &Context,
    time: f64,
    screen: Vec2,
    native_pixels_per_point: Option<f32>,
    ui: impl FnMut(&mut Ui),
) -> egui::FullOutput {
    let screen = Rect::from_min_size(Pos2::ZERO, screen);
    let children = open_children(ctx, egui::ViewportId::ROOT);
    let mut viewports = egui::ViewportIdMap::default();
    viewports.insert(egui::ViewportId::ROOT, egui::ViewportInfo { native_pixels_per_point, ..egui::ViewportInfo::default() });
    for child in &children {
        let info = egui::ViewportInfo { parent: Some(egui::ViewportId::ROOT), native_pixels_per_point, ..egui::ViewportInfo::default() };
        viewports.insert(*child, info);
    }
    let input = RawInput { screen_rect: Some(screen), time: Some(time), viewports, ..RawInput::default() };
    drive(|| run_ui(ctx, input, &children, ui))
}

/// Whether egui's tessellator draws `shape` moved by `transform` inside `clip`. Under a negative scale, egui tessellates
/// the shape against the clip mapped back through the inverse transform, which comes out inverted, so its coarse culling
/// keeps only shapes whose bounds enclose that clip. This asks the tessellator itself.
fn egui_draws(shape: &Shape, transform: TSTransform, clip: Rect, pixels_per_point: f32, options: egui::epaint::TessellationOptions) -> bool {
    if matches!(shape, Shape::Callback(_)) {
        return true;
    }
    let clipped = ClippedShape { clip_rect: clip, shape: shape.clone(), transform_after_tessellation: transform };
    let options = egui::epaint::TessellationOptions { debug_paint_clip_rects: false, ..options };
    let mut tessellator = egui::epaint::Tessellator::new(pixels_per_point, options, [1, 1], Vec::new());
    let mut primitives = Vec::new();
    tessellator.tessellate_clipped_shape(clipped, &mut primitives);
    primitives.into_iter().any(|primitive| {
        primitive.clip_rect.is_positive()
            && match primitive.primitive {
                egui::epaint::Primitive::Mesh(mesh) => !mesh.is_empty() && mesh.calc_bounds().intersects(primitive.clip_rect),
                egui::epaint::Primitive::Callback(_) => true,
            }
    })
}

fn fixture_draws(
    shape: &Shape,
    transform: TSTransform,
    clip: Rect,
    in_chunk: bool,
    pixels_per_point: f32,
    options: egui::epaint::TessellationOptions,
) -> bool {
    // A top-level shape that egui paints untransformed is reported as before, whatever its clip rect.
    if !in_chunk && transform == TSTransform::IDENTITY {
        return true;
    }
    // An untransformed chunk member is reported like a top-level shape, invisible paint included, unless its clip hides it.
    if transform == TSTransform::IDENTITY {
        let bounds = shape.visual_bounding_rect();
        return clip.is_positive() && (!bounds.is_finite() || bounds.intersects(clip));
    }
    transform.is_valid() && clip.is_positive() && egui_draws(shape, transform, clip, pixels_per_point, options)
}

fn transform_fixture_shape(shape: &mut Shape, transform: TSTransform) {
    let corner_radius = if let Shape::Rect(rect) = shape { Some(rect.corner_radius) } else { None };
    shape.transform(transform);
    if transform.scaling >= 0.0 {
        return;
    }
    match shape {
        Shape::Circle(circle) => {
            circle.radius = -circle.radius;
            circle.stroke.width = -circle.stroke.width;
        }
        Shape::Ellipse(ellipse) => {
            ellipse.radius = -ellipse.radius;
            ellipse.stroke.width = -ellipse.stroke.width;
        }
        Shape::LineSegment { stroke, .. } => stroke.width = -stroke.width,
        Shape::Path(path) => path.stroke.width = -path.stroke.width,
        Shape::QuadraticBezier(bezier) => bezier.stroke.width = -bezier.stroke.width,
        Shape::CubicBezier(bezier) => bezier.stroke.width = -bezier.stroke.width,
        Shape::Band(band) => {
            band.points.reverse();
            for point in &mut band.points {
                std::mem::swap(&mut point.y.min, &mut point.y.max);
            }
            band.stroke.width = -band.stroke.width;
        }
        Shape::Rect(rect) => {
            rect.rect = Rect::from_two_pos(rect.rect.min, rect.rect.max);
            if let Some(brush) = &mut rect.brush {
                let uv = &mut Arc::make_mut(brush).uv;
                std::mem::swap(&mut uv.min, &mut uv.max);
            }
            if let Some(corner_radius) = corner_radius {
                rect.corner_radius = egui::CornerRadius { nw: corner_radius.se, ne: corner_radius.sw, sw: corner_radius.ne, se: corner_radius.nw }
                    * transform.scaling.abs();
            }
            rect.stroke.width = -rect.stroke.width;
            rect.blur_width = -rect.blur_width;
        }
        Shape::Text(text) => {
            text.underline.width = -text.underline.width;
            let galley = Arc::make_mut(&mut text.galley);
            galley.rect = Rect::from_two_pos(galley.rect.min, galley.rect.max);
            galley.mesh_bounds = Rect::from_two_pos(galley.mesh_bounds.min, galley.mesh_bounds.max);
            for placed in &mut galley.rows {
                let row = Arc::make_mut(&mut placed.row);
                let bounds = &mut row.visuals.mesh_bounds;
                *bounds = Rect::from_two_pos(bounds.min, bounds.max);
            }
        }
        _ => {}
    }
}

/// A shape in a layer's paint list, as its component drew it.
#[cfg(feature = "suite")]
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Drawn {
    /// Its visual bounds, of a text what lies in its lines, whether or not its clip shows all of them.
    pub rect: Rect,
    pub clip: Rect,
    /// Half its stroke width: how far its edge may overshoot a rect it was drawn to.
    pub overshoot: f32,
    /// The text of a text run and the rect of its lines.
    pub text: Option<(String, Rect)>,
}

/// The shapes `ui`'s layer got since its paint list was `from` long. A shape with no extent or no colour and a shadow
/// are none.
#[cfg(feature = "suite")]
pub(crate) fn drawn_since(ui: &Ui, from: usize) -> Vec<Drawn> {
    ui.ctx().graphics(|layers| {
        let mut flat = Vec::new();
        for clipped in layers.get(ui.layer_id()).into_iter().flat_map(|list| list.all_entries().skip(from)) {
            flatten_ref(&clipped.shape, clipped.transform_after_tessellation, clipped.clip_rect, false, &mut flat);
        }
        flat.into_iter()
            .filter(|(shape, ..)| !is_shadow(shape))
            .filter_map(|(shape, transform, clip, _)| {
                let bounds = shape.visual_bounding_rect();
                let rect = transform * bounds;
                let text = match shape {
                    Shape::Text(text) => Some((text.galley.job.text.clone(), transform * text.galley.rect.translate(text.pos.to_vec2()))),
                    _ => None,
                };
                // A large face's ink reaches past its line, whoever draws it: the line is what a layout can hold.
                let rect = text.as_ref().map_or(rect, |(_, lines): &(String, Rect)| rect.intersect(*lines));
                let shown = bounds.is_finite() && rect.is_finite() && rect.min.x <= rect.max.x && rect.min.y <= rect.max.y;
                shown.then(|| Drawn { rect, clip, overshoot: stroke_width(shape) * transform.scaling.abs() / 2.0, text })
            })
            .collect()
    })
}

/// A blurred rect: the shadow of a surface.
fn is_shadow(shape: &Shape) -> bool {
    matches!(shape, Shape::Rect(rect) if rect.blur_width > 0.0)
}

fn stroke_width(shape: &Shape) -> f32 {
    match shape {
        Shape::Circle(circle) => circle.stroke.width,
        Shape::Ellipse(ellipse) => ellipse.stroke.width,
        Shape::LineSegment { stroke, .. } => stroke.width,
        Shape::Path(path) => path.stroke.width,
        Shape::Rect(rect) => rect.stroke.width,
        _ => 0.0,
    }
}

/// Pushes each shape in `shape`, nested shapes flattened, with the transform and clip rect egui paints it under: a paint
/// chunk's member moves by its own transform after the chunk's and shows only inside its own clip rect within the chunk's.
fn flatten_ref<'a>(shape: &'a Shape, transform: TSTransform, clip: Rect, in_chunk: bool, out: &mut Vec<(&'a Shape, TSTransform, Rect, bool)>) {
    match shape {
        Shape::Vec(shapes) => shapes.iter().for_each(|shape| flatten_ref(shape, transform, clip, in_chunk, out)),
        Shape::PaintChunk(shapes) => shapes.iter().for_each(|clipped| {
            let clip = clip.intersect(transform * clipped.clip_rect);
            flatten_ref(&clipped.shape, transform * clipped.transform_after_tessellation, clip, true, out);
        }),
        other => out.push((other, transform, clip, in_chunk)),
    }
}

/// Pushes each shape in `clipped`, nested shapes flattened as [`flatten_ref`] lists them, moved by its transform, with
/// the clip rect it shows inside.
/// Mirrored text with a visible underline uses `Stroke::NONE`. Its transformed underlines follow it as separate line segments under the same clip.
pub(crate) fn flatten(clipped: ClippedShape, pixels_per_point: f32, options: egui::epaint::TessellationOptions, out: &mut Vec<(Shape, Rect)>) {
    flatten_owned(clipped.shape, clipped.transform_after_tessellation, clipped.clip_rect, false, pixels_per_point, options, out);
}

fn flatten_owned(
    shape: Shape,
    transform: TSTransform,
    clip: Rect,
    in_chunk: bool,
    pixels_per_point: f32,
    options: egui::epaint::TessellationOptions,
    out: &mut Vec<(Shape, Rect)>,
) {
    match shape {
        Shape::Vec(shapes) => shapes.into_iter().for_each(|shape| flatten_owned(shape, transform, clip, in_chunk, pixels_per_point, options, out)),
        Shape::PaintChunk(shapes) => shapes.iter().for_each(|clipped| {
            let clip = clip.intersect(transform * clipped.clip_rect);
            let transform = transform * clipped.transform_after_tessellation;
            flatten_owned(clipped.shape.clone(), transform, clip, true, pixels_per_point, options, out);
        }),
        mut other => {
            if !fixture_draws(&other, transform, clip, in_chunk, pixels_per_point, options) {
                return;
            }
            let mut underlines = Vec::new();
            if transform.scaling < 0.0
                && let Shape::Text(text) = &mut other
                && !text.underline.is_empty()
                && !text.galley.is_empty()
                && text.opacity_factor > 0.0
            {
                let pos = if options.round_text_to_pixels { egui::emath::GuiRounding::round_to_pixels(text.pos, pixels_per_point) } else { text.pos };
                let rotation = egui::emath::Rot2::from_angle(text.angle);
                let source_clip = transform.inverse() * clip;
                for row in &text.galley.rows {
                    if row.visuals.mesh.is_empty() {
                        continue;
                    }
                    let mut rect = row.visuals.mesh_bounds;
                    if text.angle != 0.0 {
                        rect = rect.rotate_bb(rotation);
                    }
                    rect = rect.translate((pos + rotation * row.pos.to_vec2()).to_vec2());
                    if options.coarse_tessellation_culling && !source_clip.intersects(rect) {
                        continue;
                    }
                    let mut tessellator = egui::epaint::Tessellator::new(pixels_per_point, options, [1, 1], Vec::new());
                    tessellator.set_clip_rect(source_clip);
                    let mut mesh = egui::epaint::Mesh::default();
                    tessellator.tessellate_line_segment([rect.left_bottom(), rect.right_bottom()], text.underline, &mut mesh);
                    if mesh.is_empty() {
                        continue;
                    }
                    for vertex in &mut mesh.vertices {
                        vertex.pos = transform * vertex.pos;
                    }
                    underlines.push(Shape::Mesh(Arc::new(mesh)));
                }
                text.underline = egui::Stroke::NONE;
            }
            if transform != TSTransform::IDENTITY {
                if options.round_text_to_pixels
                    && let Shape::Text(text) = &mut other
                {
                    text.pos = egui::emath::GuiRounding::round_to_pixels(text.pos, pixels_per_point);
                }
                transform_fixture_shape(&mut other, transform);
                if transform.scaling != 1.0
                    && let Shape::Text(text) = &mut other
                {
                    for placed in &mut Arc::make_mut(&mut text.galley).rows {
                        let row = Arc::make_mut(&mut placed.row);
                        for glyph in &mut row.glyphs {
                            glyph.pos *= transform.scaling;
                            glyph.advance_width *= transform.scaling;
                            glyph.line_height *= transform.scaling;
                            glyph.font_ascent *= transform.scaling;
                            glyph.font_height *= transform.scaling;
                            glyph.font_face_ascent *= transform.scaling;
                            glyph.font_face_height *= transform.scaling;
                            glyph.uv_rect.offset *= transform.scaling;
                            glyph.uv_rect.size *= transform.scaling;
                            if transform.scaling < 0.0 {
                                let rect = glyph.logical_rect();
                                let uv_from = glyph.pos + glyph.uv_rect.offset;
                                let uv = Rect::from_two_pos(uv_from, uv_from + glyph.uv_rect.size);
                                glyph.advance_width = glyph.advance_width.abs();
                                glyph.line_height = glyph.line_height.abs();
                                glyph.font_ascent = glyph.font_ascent.abs();
                                glyph.font_height = glyph.font_height.abs();
                                glyph.font_face_ascent = glyph.font_face_ascent.abs();
                                glyph.font_face_height = glyph.font_face_height.abs();
                                glyph.pos = Rect::from_two_pos(rect.min, rect.max).min + egui::vec2(0.0, glyph.font_ascent);
                                glyph.uv_rect.offset = uv.min - glyph.pos;
                                glyph.uv_rect.size = uv.size();
                            }
                        }
                        if transform.scaling < 0.0 {
                            let offset = row.size;
                            placed.pos += offset;
                            row.size = -offset;
                            for glyph in &mut row.glyphs {
                                glyph.pos -= offset;
                            }
                            for vertex in &mut row.visuals.mesh.vertices {
                                vertex.pos -= offset;
                            }
                            row.visuals.mesh_bounds = row.visuals.mesh_bounds.translate(-offset);
                        }
                    }
                }
            }
            out.push((other, clip));
            out.extend(underlines.into_iter().map(|shape| (shape, clip)));
        }
    }
}

/// Shows a focusable egui widget of `id` at the `Ui` cursor, as the sensing core of a component root does.
pub(crate) fn focusable_widget(ui: &mut Ui, id: egui::Id) -> Rect {
    let rect = Rect::from_min_size(ui.cursor().min, ui.spacing().interact_size);
    ui.advance_cursor_after_rect(rect);
    ui.interact(rect, id, egui::Sense::click());
    rect
}

/// A host's own single-line egui text field of `id` over `text`, as an app that keeps its own widgets beside the
/// framework's draws it; returns its rect.
#[cfg(feature = "suite")]
pub(crate) fn host_field(ui: &mut Ui, id: egui::Id, text: &mut String) -> Rect {
    ui.add(egui::TextEdit::singleline(text).id(id)).rect
}

/// A host's own multi-line egui text field of `id` over `text` that locks focus, as a code editor of the app's own:
/// its egui key filter keeps Tab, which it types.
#[cfg(feature = "suite")]
pub(crate) fn host_code_field(ui: &mut Ui, id: egui::Id, text: &mut String) -> Rect {
    ui.add(egui::TextEdit::multiline(text).id(id).lock_focus(true)).rect
}

/// A host's own text editor of `id` at `rect`, as a canvas text tool draws it: it reads the IME events from egui's
/// input into `text` (a commit appends, a deletion before the caret removes characters from its end) and writes the
/// pass's IME output, context generation 1.
#[cfg(feature = "suite")]
pub(crate) fn host_ime_editor(ui: &Ui, id: egui::Id, rect: Rect, text: &mut String) {
    let _ = ui.interact(rect, id, egui::Sense::click());
    for event in ui.input(|input| input.events.clone()) {
        match event {
            Event::Ime(egui::ImeEvent::Commit(committed)) => text.push_str(&committed),
            Event::Ime(egui::ImeEvent::DeleteSurrounding { before_chars, .. }) => {
                for _ in 0..before_chars {
                    text.pop();
                }
            }
            _ => {}
        }
    }
    ui.ctx().output_mut(|output| output.ime = Some(egui::output::IMEOutput::new(id, 1, egui::IMEPurpose::Normal, rect, rect)));
}

/// What [`host_resetting_ime_editor`] holds between passes.
#[cfg(feature = "suite")]
#[derive(Default)]
pub(crate) struct ResettingEditor {
    pub(crate) text: String,
    pub(crate) composing: bool,
    /// The reset the editor asked for last, until its completion arrives; the editor takes no IME event meanwhile.
    pub(crate) reset: Option<egui::ImeResetId>,
    /// The editor also writes its request into its IME output's `reset_request`. Otherwise it leaves that field to egui,
    /// which publishes the request asked through `Context::request_ime_reset`, as EffectCraft's editor does.
    pub(crate) in_output: bool,
    /// Ask for a reset at the next pass, as EffectCraft's editor does when its caret moves after an outside press.
    pub(crate) ask: bool,
}

/// A host's own text editor of `id` at `rect` that fences its own interrupted composition, as EffectCraft's viewer text
/// editor does: a primary press on it while it composes ends the composition and asks the platform for a reset, and the
/// editor ignores IME events until that reset's completion. A press elsewhere asks for nothing. Otherwise as
/// [`host_ime_editor`].
#[cfg(feature = "suite")]
pub(crate) fn host_resetting_ime_editor(ui: &Ui, id: egui::Id, rect: Rect, editor: &mut ResettingEditor) {
    let _ = ui.interact(rect, id, egui::Sense::click());
    let pressed = ui.input(|input| input.pointer.primary_pressed() && input.pointer.press_origin().is_some_and(|at| rect.contains(at)));
    for event in ui.input(|input| input.events.clone()) {
        match event {
            Event::ImeResetCompleted { request_id } if editor.reset == Some(request_id) => editor.reset = None,
            _ if editor.reset.is_some() => {}
            Event::Ime(egui::ImeEvent::Preedit { text, .. }) => editor.composing = !text.is_empty(),
            Event::Ime(egui::ImeEvent::Commit(committed)) => {
                editor.text.push_str(&committed);
                editor.composing = false;
            }
            Event::Ime(egui::ImeEvent::DeleteSurrounding { before_chars, .. }) => {
                for _ in 0..before_chars {
                    editor.text.pop();
                }
            }
            _ => {}
        }
    }
    let mut ime = egui::output::IMEOutput::new(id, 1, egui::IMEPurpose::Normal, rect, rect);
    let interrupted = editor.composing && pressed;
    if interrupted || std::mem::take(&mut editor.ask) {
        editor.composing = false;
        editor.reset = ui.ctx().request_ime_reset(ui.ctx().viewport_id());
        ime.should_interrupt_composition = interrupted;
        if editor.in_output {
            ime.reset_request = editor.reset;
        }
    }
    ui.ctx().output_mut(|output| output.ime = Some(ime));
}

/// Gives the host's own egui widget `id` key focus, as the host's code does.
#[cfg(feature = "suite")]
pub(crate) fn host_focus(ctx: &Context, id: egui::Id) {
    ctx.memory_mut(|memory| memory.request_focus(id));
}

/// A host's own clickable egui widget `id` at `rect`, a focus stop for egui's own focus moves; returns whether egui
/// reports a click on it, by egui's click options.
#[cfg(feature = "suite")]
pub(crate) fn host_button(ui: &Ui, id: egui::Id, rect: Rect) -> bool {
    ui.interact(rect, id, egui::Sense::click()).clicked()
}

/// A host's own egui button with the text `name`, which egui reports as a button of that name.
#[cfg(any(test, feature = "suite"))]
pub(crate) fn host_named_button(ui: &mut Ui, name: &str) {
    ui.add(egui::Button::new(name));
}

/// A host's own egui drag area `id` at `rect`; returns whether egui reports it dragged and whether its drag stopped
/// this pass.
#[cfg(feature = "suite")]
pub(crate) fn host_drag_area(ui: &Ui, id: egui::Id, rect: Rect) -> (bool, bool) {
    let response = ui.interact(rect, id, egui::Sense::drag());
    (response.dragged(), response.drag_stopped())
}

/// A host's own clickable egui widget `id` at `rect` in a disabled `Ui`.
#[cfg(feature = "suite")]
pub(crate) fn host_disabled_button(ui: &mut Ui, id: egui::Id, rect: Rect) {
    ui.scope_builder(egui::UiBuilder::new().disabled(), |ui| host_button(ui, id, rect));
}

/// A host's own egui widget `id` at `rect` that senses drags and takes no focus.
#[cfg(feature = "suite")]
pub(crate) fn host_unfocusable_area(ui: &Ui, id: egui::Id, rect: Rect) {
    ui.interact(rect, id, egui::Sense::DRAG);
}

/// A host's own selectable egui label of `text`; returns its rect.
#[cfg(feature = "suite")]
pub(crate) fn host_label(ui: &mut Ui, text: &str) -> Rect {
    ui.add(egui::Label::new(text).selectable(true)).rect
}

/// The egui layer `ui` paints on.
pub(crate) fn layer_of(ui: &Ui) -> egui::LayerId {
    ui.layer_id()
}

/// The primary button going down or up at `pos`.
pub(crate) fn primary_button(pos: Pos2, pressed: bool) -> Event {
    injected::button(pos, egui::PointerButton::Primary, pressed, Modifiers::NONE)
}

/// The secondary button going down or up at `pos`.
pub(crate) fn secondary_button(pos: Pos2, pressed: bool) -> Event {
    injected::button(pos, egui::PointerButton::Secondary, pressed, Modifiers::NONE)
}

/// The middle button going down or up at `pos`.
pub(crate) fn middle_button(pos: Pos2, pressed: bool) -> Event {
    injected::button(pos, egui::PointerButton::Middle, pressed, Modifiers::NONE)
}

/// A wheel event of `dy` points with the zoom modifier held.
pub(crate) fn zoom_wheel_event(dy: f32) -> Event {
    Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        delta: egui::Vec2::new(0.0, dy),
        phase: egui::TouchPhase::Move,
        modifiers: Modifiers::COMMAND,
        source: egui::MouseWheelSource::Wheel,
    }
}

/// The actions the focus trials request.
#[derive(Clone, Copy, Debug)]
#[non_exhaustive]
pub enum AccessActionKind {
    /// AccessKit `Focus`.
    Focus,
    /// AccessKit `Click`.
    Click,
    /// AccessKit `Increment`.
    Increment,
    /// AccessKit `Decrement`.
    Decrement,
    /// AccessKit `SetValue` with a number.
    SetValue(f64),
    /// AccessKit `Expand`, an action with no intent of its own.
    Expand,
    /// AccessKit `Collapse`.
    Collapse,
    /// AccessKit `ScrollUp`.
    ScrollUp,
    /// AccessKit `ScrollDown`.
    ScrollDown,
    /// AccessKit `ScrollLeft`.
    ScrollLeft,
    /// AccessKit `ScrollRight`.
    ScrollRight,
    /// AccessKit `ScrollIntoView`.
    ScrollIntoView,
    /// AccessKit `ShowContextMenu`.
    ShowContextMenu,
}

impl AccessActionKind {
    /// Whether `action` is this one.
    pub fn is(self, action: &craft_behavior::AccessRequest) -> bool {
        action.action == self.action()
    }

    fn action(self) -> accesskit::Action {
        match self {
            AccessActionKind::Focus => accesskit::Action::Focus,
            AccessActionKind::Click => accesskit::Action::Click,
            AccessActionKind::Increment => accesskit::Action::Increment,
            AccessActionKind::Decrement => accesskit::Action::Decrement,
            AccessActionKind::SetValue(_) => accesskit::Action::SetValue,
            AccessActionKind::Expand => accesskit::Action::Expand,
            AccessActionKind::Collapse => accesskit::Action::Collapse,
            AccessActionKind::ScrollUp => accesskit::Action::ScrollUp,
            AccessActionKind::ScrollDown => accesskit::Action::ScrollDown,
            AccessActionKind::ScrollLeft => accesskit::Action::ScrollLeft,
            AccessActionKind::ScrollRight => accesskit::Action::ScrollRight,
            AccessActionKind::ScrollIntoView => accesskit::Action::ScrollIntoView,
            AccessActionKind::ShowContextMenu => accesskit::Action::ShowContextMenu,
        }
    }

    fn data(self) -> Option<accesskit::ActionData> {
        match self {
            AccessActionKind::SetValue(value) => Some(accesskit::ActionData::NumericValue(value)),
            _ => None,
        }
    }
}

/// An AccessKit action request for the node of `target`.
pub(crate) fn access_request(kind: AccessActionKind, target: egui::Id) -> Event {
    let action = kind.action();
    let target_node = accesskit::NodeId(crate::runtime::egui::access::node_key(target));
    Event::AccessKitActionRequest(accesskit::ActionRequest { action, target_tree: accesskit::TreeId::ROOT, target_node, data: kind.data() })
}

/// An AccessKit action request for the node `target`.
pub(crate) fn access_request_node(kind: AccessActionKind, target: crate::runtime::egui::access::NodeKey) -> Event {
    let target_node = accesskit::NodeId(target.raw());
    Event::AccessKitActionRequest(accesskit::ActionRequest {
        action: kind.action(),
        target_tree: accesskit::TreeId::ROOT,
        target_node,
        data: kind.data(),
    })
}

/// An AccessKit `SetValue` request carrying `value` for the node of `target`.
pub(crate) fn access_set_value(target: egui::Id, value: f64) -> Event {
    let target_node = accesskit::NodeId(crate::runtime::egui::access::node_key(target));
    Event::AccessKitActionRequest(accesskit::ActionRequest {
        action: accesskit::Action::SetValue,
        target_tree: accesskit::TreeId::ROOT,
        target_node,
        data: Some(accesskit::ActionData::NumericValue(value)),
    })
}

/// An IME preedit event of `text` with no cursor range.
pub fn ime_preedit(text: &str) -> Event {
    Event::Ime(egui::ImeEvent::Preedit { text: text.into(), active_range_chars: None })
}

pub use egui::{FullOutput, RawInput};

/// The id of the widget egui is dragging.
pub fn dragged_id(ctx: &Context) -> Option<egui::Id> {
    ctx.dragged_id()
}

/// Adds a plugin to `ctx` that records, for each input hook call, the viewport of the raw input and the
/// viewport that is current on the context.
pub fn record_input_hooks(ctx: &Context, log: std::sync::Arc<std::sync::Mutex<Vec<(egui::ViewportId, egui::ViewportId)>>>) {
    struct Recorder(std::sync::Arc<std::sync::Mutex<Vec<(egui::ViewportId, egui::ViewportId)>>>);
    impl egui::Plugin for Recorder {
        fn debug_name(&self) -> &'static str {
            "craft_ui.fixture.input_hooks"
        }

        fn input_hook(&mut self, ctx: &Context, input: &mut RawInput) {
            if let Ok(mut log) = self.0.lock() {
                log.push((input.viewport_id, ctx.viewport_id()));
            }
        }
    }
    ctx.add_plugin(Recorder(log));
}

/// The area `ui` has allocated so far.
pub(crate) fn used_rect(ui: &Ui) -> Rect {
    ui.min_rect()
}

/// An AccessKit `SetValue` request carrying `text` for the node of `target`.
pub fn set_value_request(target: egui::Id, text: &str) -> Event {
    let target_node = accesskit::NodeId(crate::runtime::egui::access::node_key(target));
    Event::AccessKitActionRequest(accesskit::ActionRequest {
        action: accesskit::Action::SetValue,
        target_tree: accesskit::TreeId::ROOT,
        target_node,
        data: Some(accesskit::ActionData::Value(text.into())),
    })
}

/// An AccessKit `SetTextSelection` request for the node of `target`, from character `anchor.1` of the run node
/// `anchor.0` to character `focus.1` of `focus.0`.
pub fn text_selection_request(target: egui::Id, anchor: (egui::Id, usize), focus: (egui::Id, usize)) -> Event {
    let target_node = accesskit::NodeId(crate::runtime::egui::access::node_key(target));
    let position = |(node, character_index): (egui::Id, usize)| accesskit::TextPosition { node: node.accesskit_id(), character_index };
    Event::AccessKitActionRequest(accesskit::ActionRequest {
        action: accesskit::Action::SetTextSelection,
        target_tree: accesskit::TreeId::ROOT,
        target_node,
        data: Some(accesskit::ActionData::SetTextSelection(accesskit::TextSelection { anchor: position(anchor), focus: position(focus) })),
    })
}

/// A globally unique id named by `name`.
pub(crate) fn named_id(name: &str) -> egui::Id {
    crate::runtime::egui::memory::unique(("focus-trial", name))
}

/// An allocating widget over `size` on `ui`: what app code may add over a canvas body.
pub(crate) fn allocate_blocker(ui: &mut Ui, size: egui::Vec2) {
    ui.allocate_response(size, egui::Sense::hover());
}

/// A clickable egui widget placed by hand in `rect`: what a component's own widgets never are.
pub(crate) fn raw_widget(ui: &mut Ui, rect: egui::Rect) -> egui::Id {
    ui.interact(rect, crate::runtime::egui::memory::unique("raw_widget"), egui::Sense::click()).id
}

/// Whether a component's `Response` reports a click, by pointer or by keyboard activation.
pub(crate) fn clicked(response: &egui::Response) -> bool {
    super::response::clicked(response)
}

/// The widget id egui's hit test chose as the click target at the latest pointer position.
pub(crate) fn click_target(ctx: &Context) -> Option<egui::Id> {
    crate::runtime::egui::input::hit_targets(ctx).0
}

/// A wheel event at the pointer, `dy` lines of vertical scroll.
pub(crate) fn wheel_lines_event(dy: f32) -> Event {
    Event::MouseWheel {
        unit: egui::MouseWheelUnit::Line,
        delta: egui::Vec2::new(0.0, dy),
        phase: egui::TouchPhase::Move,
        modifiers: Modifiers::NONE,
        source: egui::MouseWheelSource::Wheel,
    }
}

/// A wheel event at the pointer, `dy` points of vertical scroll.
pub(crate) fn wheel_event(dy: f32) -> Event {
    Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        delta: egui::Vec2::new(0.0, dy),
        phase: egui::TouchPhase::Move,
        modifiers: Modifiers::NONE,
        source: egui::MouseWheelSource::Wheel,
    }
}

/// The pointer leaving the window.
pub(crate) fn pointer_gone() -> Event {
    Event::PointerGone
}

/// The window losing focus.
pub(crate) fn window_blurred() -> Event {
    Event::WindowFocused(false)
}

/// Gives key focus to the widget `id`.
pub(crate) fn focus(ctx: &Context, id: egui::Id) {
    ctx.memory_mut(|memory| memory.request_focus(id));
}

/// Whether a repaint was requested since the last pass.
pub(crate) fn repaint_requested(ctx: &Context) -> bool {
    ctx.has_requested_repaint()
}
