//! `contract::tooltip`: the one step-16 function that shows every tooltip (3.4, 15.5).
//!
//! A tooltip shows after one delay while the pointer rests on the component, or on keyboard focus after the same
//! delay, and at once while a neighbour's tooltip was hiding a moment ago. A press, a menu that owns keys, a popup the
//! component opened and a running drag hide it. A press on the component, or on one of its parts for the component's
//! own tooltip, keeps its tooltip hidden until the pointer leaves it, so what the press opens (a popover under a
//! swatch, a select's list) is not covered.
//!
//! A component with no tooltip shows its own label as the tooltip when its type declares `Component::SHOWS_LABEL`
//! false (or an instance does, through `Component::shows_label`): no text paints that name, inside a field or not. A
//! component with no label of its own is named by its field label, which is on screen, and shows none.
//! A component that paints its label shows it whole as the tooltip when the paint cut it. A canvas control shows no
//! label as its tooltip: its rect is the canvas, and its parts carry their own tooltips. Text painted for a part
//! (`PaintUi::draw_part`) is the part's, so its cut is not the component's tooltip; and the keyboard on the root of a
//! component that declares parts shows none of the text it would only imply. A face (`PaintUi::face`) whose text the
//! paint cut shows that text whole as the tooltip of its part, on a rest or with the keyboard on the part, when neither
//! the part nor the component has a tooltip: a select narrower than its picked entry.

use super::cx::{Decls, PartExtras};
use super::overlay::{self, Anchor, Layer, Overlay, Place};
use super::{Common, Component, Cx, Props as _, Show, TipExit, TipFn, TipLook, Tooltip, TooltipAt, TooltipSpec, TooltipWhen};
use crate::primitives::sensing::PartDecl;
use crate::primitives::{TextRun, Wrap};
use crate::runtime::access::scope::LabelPatch;
use crate::runtime::access::{Access, Name};
use crate::runtime::egui::memory as store;
use crate::runtime::egui::{areas, pass, repaint};
use crate::runtime::env::Env;
use crate::runtime::memory::{self, sub};
use crate::runtime::motion;
use crate::runtime::pass_state;
use crate::runtime::{drag, frame, pointer};
use crate::style::{ComponentStyle, Flags, StyleColor, StyleCx, SurfaceKind, SurfaceLook};
use craft_behavior::PartRef;
use craft_behavior::overlay::{Align, Side};
use craft_behavior::{Metrics, MotionMode, OwnerClass};
use craft_theme::Stateful;
use egui::{Rect, Ui, Vec2};

/// Seconds the pointer rests on a component before its tooltip shows.
pub const DELAY: f64 = 0.6;
/// Seconds after a tooltip hides during which the next one shows at once.
pub const GRACE: f64 = 0.3;
/// A menu needs this much room on one side, in points, for a tooltip to appear beside it.
const MIN_BESIDE: f32 = 120.0;
/// Points between a control and a tooltip above or before it, or a [`TipLook::Card`] above or below it.
const TIP_GAP: f32 = 4.0;
/// The box a glyph button's icon fills, and the most air around it that a tooltip above or before the button ignores.
const ICON_BOX: f32 = 20.0;
const MAX_ICON_AIR: f32 = 2.0;
/// The part of a pixel that float arithmetic can be off by on a window's coordinates.
const PIXEL_NOISE: f32 = 0.01;

#[derive(Clone, Copy, Default)]
struct TipState {
    since: Option<f64>,
    shown: bool,
    /// The part the tooltip belongs to; `None` for the component's own.
    subject: Option<PartRef>,
    /// A press on the subject hid the tooltip; it stays hidden until neither the pointer nor the keyboard is on it.
    dismissed: bool,
}

/// When the last tooltip of the context hid.
#[derive(Default)]
pub(crate) struct Grace(Option<f64>);

/// What step 16 hands the tooltip: the component's facts and the pass's `Ui`.
pub(crate) struct TipIn<'a> {
    pub ui: &'a Ui,
    pub env: &'a Env,
    /// The rich content closure of `show_with_tip`.
    pub rich: Option<TipFn<'a>>,
    /// The parts the component declared this pass, with their tooltips.
    pub parts: &'a Decls,
    /// The instance's `shows_label` fact.
    pub shows_label: bool,
    /// The type is a canvas control (`Meta::CANVAS_CONTROL`): its label is never its tooltip.
    pub canvas_control: bool,
    /// The validity message no enclosing container shows as its status line (step 16's report).
    pub message: Option<String>,
}

/// The text a tooltip shows for `spec`: the disabled text while disabled.
fn spec_text(ctx: &egui::Context, env: &crate::runtime::env::EnvView<'_>, spec: &TooltipSpec, enabled: bool) -> String {
    count_text(ctx);
    resolve_spec(env, spec, enabled)
}

/// Counts a tooltip text built in this pass.
fn count_text(ctx: &egui::Context) {
    #[cfg(feature = "testing")]
    crate::runtime::measure::count_tip_text(ctx);
    #[cfg(not(feature = "testing"))]
    let _ = ctx;
}

/// [`spec_text`] without the count, for a builder that counted its text already, or one that is no tooltip (a
/// component's `tooltip_text`).
pub(crate) fn resolve_spec(env: &crate::runtime::env::EnvView<'_>, spec: &TooltipSpec, enabled: bool) -> String {
    let label = match (&spec.disabled_text, enabled) {
        (Some(disabled), false) => disabled,
        _ => &spec.text,
    };
    env.resolve(label).as_str().to_owned()
}

/// The text the component's own tooltip shows, or `None` when it has none: its validity message when no container
/// shows it (`message`); else a base text with the bound command's chord, and the bound command's hint on a line
/// after it; else, with no base text, the hint alone with the chord. The base is the tooltip's text, or its disabled
/// text while disabled; else the full label when the paint cut it, or its own label when the component declares it
/// paints no label (`shows_label`), its face dropped the label (`PaintRecord::label_dropped`) or its command has a
/// hint that is not shown alone (`CommandState::hint_alone`).
///
/// A canvas control (`canvas_control`) never shows its label: its rect is the canvas it is shown over, not a face of
/// its own, so the label would show wherever the pointer rests on the page ("Rulers margins" over a whole page). Its
/// parts name themselves with their own tooltips (a margin edge's "Left Margin").
///
/// The cut text is the component's own: a run painted for a part (`PaintUi::draw_part`, a clip's name in a track row)
/// is the part's, not the whole's. With `implies` false (only the keyboard on the root of a component with parts) the
/// component implies no text: only a tooltip of its own, a hint or a message shows. `cut` is the whole text a face cut
/// for the part the pointer or the keyboard is on ([`face_cut`]); with no tooltip it is the base.
fn text_of(
    core: &super::CxCore<'_>,
    shows_label: bool,
    canvas_control: bool,
    implies: bool,
    message: Option<&str>,
    cut: Option<&str>,
) -> Option<String> {
    count_text(&core.ctx);
    if let Some(message) = message {
        return Some(message.to_owned());
    }
    let hint = core.command.as_deref().and_then(|command| command.hint.as_deref()).filter(|hint| !hint.is_empty());
    let base = match core.resolved.tooltip.map(|tooltip| tooltip.spec()) {
        Some(spec) => Some(resolve_spec(&core.env, spec, core.resolved.enabled)),
        None if cut.is_some() => cut.map(str::to_owned),
        None if canvas_control => return None,
        None if !implies => None,
        None => {
            let paint = core.paint.borrow();
            // A hint shown alone (`CommandState::hint_alone`) does not bring the label that shows whole with it.
            let alone = hint.is_some() && core.command.as_deref().is_some_and(|command| command.hint_alone);
            let unpainted = !shows_label || paint.label_dropped || (hint.is_some() && !alone);
            paint.elided.clone().or_else(|| (unpainted && !core.resolved.label.is_empty()).then(|| core.resolved.label.to_owned()))
        }
    };
    let command = core.command.as_deref();
    let platform = crate::runtime::windows::os_of(&core.ctx);
    let chorded = |text: &str| match command.and_then(|command| command.chord.as_ref()) {
        Some(chord) => with_chord(text, chord, platform),
        None => text.to_owned(),
    };
    match (base, hint) {
        (Some(base), Some(hint)) => Some(format!("{}\n{hint}", chorded(&base))),
        (Some(base), None) => Some(chorded(&base)),
        (None, Some(hint)) => Some(chorded(hint)),
        (None, None) => None,
    }
}

/// A tooltip's text followed by the chord that does the same, as every tooltip shows a key: "Hide Layers (⌘,)".
pub fn with_chord(base: &str, chord: &craft_keymap::Chord, os: craft_keymap::Platform) -> String {
    format!("{base} ({})", chord.display(os))
}

/// The tooltip of a member of a collection's run (`Collection::MEMBERS`) the pointer rests on: shown by the
/// collection's step 16 as a part's, under the collection's timer, with the member's part as its subject.
pub(crate) struct MemberTip {
    pub part: PartRef,
    pub spec: TooltipSpec,
    pub rect: Rect,
    pub pressed: bool,
}

/// A part's tooltip, for the part the pointer is over or the keyboard is on.
struct PartTip<'a> {
    part: PartRef,
    spec: &'a TooltipSpec,
    rect: Rect,
    hovered: bool,
}

/// The part whose tooltip shows: the hovered one with a tooltip, else the keyboard's active part.
fn part_tip<'a>(core: &super::CxCore<'_>, parts: &'a Decls) -> Option<PartTip<'a>> {
    let tip = |decl: &PartDecl, extras: &'a PartExtras, hovered: bool| {
        let part = PartRef { key: decl.key, index: decl.index };
        let rect = core.results.get(&(part.key, part.index))?.rect;
        Some(PartTip { part, spec: extras.tooltip.as_ref()?.spec(), rect, hovered })
    };
    let hovered = parts.iter().find_map(|(decl, extras)| {
        let result = core.results.get(&(decl.key, decl.index))?;
        if result.hovered { tip(decl, extras, true) } else { None }
    });
    hovered.or_else(|| {
        let active = core.active.filter(|_| core.state.flags.contains(Flags::FOCUS_VISIBLE))?;
        parts.iter().find(|(decl, _)| decl.key == active.key && decl.index == active.index).and_then(|(decl, extras)| tip(decl, extras, false))
    })
}

/// The whole text a face cut, for the part it was painted for.
struct FaceCut {
    part: PartRef,
    rect: Rect,
    hovered: bool,
    text: String,
}

/// The function returns the hovered face's full cut text. With visible focus (`keyboard`), it returns the active
/// part's cut text. If focus is visible and no part is active, `single` enables the sole part's cut text when that
/// part has no explicit tooltip. It returns no cut text when the component has its own tooltip.
fn face_cut(core: &super::CxCore<'_>, keyboard: bool, single: bool) -> Option<FaceCut> {
    if core.resolved.tooltip.is_some() {
        return None;
    }
    let paint = core.paint.borrow();
    let cut = |part: PartRef, text: &str, hovered: bool| {
        let rect = core.results.get(&(part.key, part.index))?.rect;
        Some(FaceCut { part, rect, hovered, text: text.to_owned() })
    };
    let hovered = paint.cut_faces.iter().find(|(part, _)| core.results.get(&(part.key, part.index)).is_some_and(|result| result.hovered));
    match hovered {
        Some((part, text)) => cut(*part, text, true),
        None if !keyboard => None,
        None => {
            let keyed = match core.active {
                Some(active) => paint.cut_faces.iter().find(|(part, _)| *part == active),
                None if single => paint.cut_faces.first(),
                None => None,
            };
            keyed.and_then(|(part, text)| cut(*part, text, false))
        }
    }
}

/// Step 16, after the component's report: advances the component's tooltip timer and shows its tooltip, or the
/// tooltip of the part the pointer or the keyboard is on.
pub(crate) fn run(core: &super::CxCore<'_>, input: TipIn<'_>) {
    // A hovered part's tooltip, else the hovered member's, else the keyboard's active part's.
    let part = match (part_tip(core, input.parts), &core.member_tip) {
        (Some(tip), _) if tip.hovered => Some(tip),
        (_, Some(member)) => Some(PartTip { part: member.part, spec: &member.spec, rect: member.rect, hovered: true }),
        (tip, None) => tip,
    };
    let keyboard = core.state.flags.contains(Flags::FOCUS_VISIBLE);
    // A hovered cut face precedes a different part's keyboard tooltip.
    let single = input.parts.parts().len() == 1 && input.parts.iter().all(|(_, extras)| extras.tooltip.is_none());
    let cut = if input.rich.is_none() { face_cut(core, keyboard, single) } else { None };
    let cut = cut.filter(|cut| part.as_ref().is_none_or(|tip| cut.hovered && !tip.hovered && cut.part != tip.part));
    let part = part.filter(|_| cut.is_none());
    let member_pressed =
        core.member_tip.as_ref().filter(|member| part.as_ref().is_some_and(|tip| tip.part == member.part)).map(|member| member.pressed);
    let (spec, rect, hovered, subject) = match (&part, &cut) {
        (Some(part), _) => (Some(part.spec), part.rect, part.hovered || keyboard, Some(part.part)),
        (None, Some(cut)) => (None, cut.rect, cut.hovered || keyboard, Some(cut.part)),
        // (a disabled root reports itself hovered by nothing, as egui's rule says, but it still explains itself: the
        // pointer over it counts for the tooltip, by the arena's hover of the root)
        (None, None) => (
            core.resolved.tooltip.map(Tooltip::spec),
            core.rect,
            core.response.hovered() || (!core.response.enabled() && crate::runtime::pointer::hovers(&core.ctx, core.id)) || keyboard,
            None,
        ),
    };
    let (shows_label, canvas_control, message) = (input.shows_label, input.canvas_control, input.message.as_deref());
    // With only the keyboard on the root of a component with parts, the root implies nothing: its rect is every part's,
    // so a label hung under it names nothing the user points at.
    let implies = input.parts.parts().is_empty() || core.response.hovered();
    let text = || match &part {
        Some(part) => Some(spec_text(&core.ctx, &core.env, part.spec, core.resolved.enabled)),
        None => text_of(core, shows_label, canvas_control, implies, message, cut.as_ref().map(|cut| cut.text.as_str())),
    };
    // A part's tooltip is dismissed by a press on that part. The component's own tooltip is dismissed by a press on the
    // component or on any of its parts: a select's face is a part, and the press on it opens the list.
    let pressed = match subject {
        Some(part) => member_pressed
            .or_else(|| core.results.get(&(part.key, part.index)).map(|result| result.press.phase.is_press()))
            .unwrap_or_else(|| core.press.phase.is_press()),
        None => core.press.phase.is_press() || core.results.values().any(|result| result.press.phase.is_press()),
    };
    let call = TipCall {
        ctx: &core.ctx,
        owner: core.memory.owner(),
        id: core.id,
        env: input.env,
        layer: input.ui.layer_id(),
        rect,
        text: &text,
        rich: if part.is_some() { None } else { input.rich },
        spec,
        at_pointer: false,
        wants_input: hovered,
        pressed,
        // A list, menu or panel the component opened hangs where its tooltip would, so none of its tooltips shows over it,
        // however it was opened.
        opened: core.state.flags.contains(Flags::OPEN),
        subject,
        describes: subject.is_none().then_some(core.id),
    };
    show_tip(call);
}

/// Shows `tooltip` for a raw egui response during the app migration: the same delay, grace and placement as a
/// component's tooltip, none of its pipeline.
pub fn attach(response: &egui::Response, tooltip: &Tooltip) {
    let ctx = &response.ctx;
    let Some(env) = Env::root_of(ctx) else { return };
    memory::register_owner(ctx, response.id);
    let spec = tooltip.spec();
    let text = || Some(spec_text(ctx, &env.view(), spec, response.enabled()));
    let call = TipCall {
        ctx,
        owner: response.id,
        id: response.id,
        env: &env,
        layer: response.layer_id,
        rect: response.rect,
        text: &text,
        rich: None,
        spec: Some(spec),
        at_pointer: false,
        wants_input: response.hovered() || response.has_focus(),
        pressed: crate::runtime::egui::response::is_pressed(response),
        opened: false,
        subject: None,
        describes: Some(response.id),
    };
    show_tip(call);
}

/// Shows `tip` at the pointer for a surface whose tips have no part of their own (a canvas tool's hover tip): the same
/// delay, grace, look and hiding as a component's tooltip, placed at the pointer whatever the tip's `at` says.
///
/// `owner` is the component whose memory keeps the timer. `at` is where the pointer rests in `ui`'s layer, `None` once
/// it left; `pressed` is a press or drag that hides the tip. With no tip, a tip shown hides.
pub fn at_pointer(ui: &Ui, owner: egui::Id, tip: Option<&Tooltip>, at: Option<egui::Pos2>, pressed: bool) {
    let ctx = ui.ctx();
    let env = Env::of(ui);
    let spec = tip.map(Tooltip::spec);
    let text = || spec.map(|spec| spec_text(ctx, &env.view(), spec, true));
    let call = TipCall {
        ctx,
        owner,
        id: sub(owner, "pointer tip"),
        env: &env,
        layer: ui.layer_id(),
        rect: Rect::from_center_size(at.unwrap_or_default(), Vec2::ZERO),
        text: &text,
        rich: None,
        spec,
        at_pointer: true,
        wants_input: at.is_some(),
        pressed,
        opened: false,
        subject: None,
        describes: Some(owner),
    };
    show_tip(call);
}

/// What `show_tip` shows a tooltip from.
struct TipCall<'a> {
    ctx: &'a egui::Context,
    /// Whose memory holds the timer: the component, or the raw response.
    owner: egui::Id,
    id: egui::Id,
    env: &'a Env,
    /// The layer the rect is in.
    layer: areas::Layer,
    /// The rect the tooltip hangs from, in the layer's space.
    rect: Rect,
    /// Builds the text; `show_tip` calls it only for a tooltip that is wanted or shown.
    text: &'a dyn Fn() -> Option<String>,
    rich: Option<TipFn<'a>>,
    spec: Option<&'a TooltipSpec>,
    /// The tooltip shows at the pointer whatever its spec's `at` says. Such a tip has no subject a press could
    /// dismiss it from: it hides only while the press lasts.
    at_pointer: bool,
    /// The pointer rests on the subject or the keyboard is on it.
    wants_input: bool,
    pressed: bool,
    /// A popup or container the owner opened shows: the tooltip hides while it does.
    opened: bool,
    subject: Option<PartRef>,
    /// The node the tooltip describes; `None` for a part's tooltip.
    describes: Option<egui::Id>,
}

fn show_tip(call: TipCall<'_>) {
    let TipCall {
        ctx,
        owner,
        id,
        env,
        layer: rect_layer,
        rect,
        text: build,
        rich,
        spec,
        at_pointer,
        wants_input,
        pressed,
        opened,
        subject,
        describes,
    } = call;
    let independent = rich.is_some() && spec.is_some_and(|spec| spec.independent_rich_content);
    let wants_input = wants_input && (env.tooltips || independent);
    let state_id = sub(id, "tip_state");
    let built = std::cell::OnceCell::new();
    let text = || built.get_or_init(build).as_deref().filter(|text| !text.is_empty());
    let wants = wants_input && (rich.is_some() || text().is_some());
    // A component no pointer or keyboard wants a tooltip of, with no timer or fading layer left from before, has
    // nothing to advance.
    if !wants && !store::exists::<TipState>(ctx, state_id) {
        return;
    }
    let now = frame::clock(ctx);
    let mut state = store::take::<TipState>(ctx, state_id).unwrap_or_else(|| {
        memory::adopt::<TipState>(ctx, owner, state_id);
        TipState::default()
    });
    if state.subject != subject {
        state = TipState { subject, ..TipState::default() };
    }
    let when_now = spec.is_some_and(|spec| spec.when == TooltipWhen::Now);
    let screen = areas::layer_to_screen(ctx, rect_layer) * rect;
    if !wants_input {
        state.dismissed = false;
    } else if pressed && !at_pointer {
        state.dismissed = true;
    }
    let suppressed =
        pressed || opened || state.dismissed || overlay_blocks(ctx, screen.center()) || pointer::press_captured(ctx) || drag::running(ctx);
    if wants {
        state.since.get_or_insert(now);
    } else {
        state.since = None;
    }
    let due = state.since.map(|since| since + if when_now { 0.0 } else { DELAY });
    let in_grace = pass_state::with::<Grace, _>(ctx, |grace| grace.0.is_some_and(|hid| now - hid < GRACE));
    let show = wants && !suppressed && due.is_some_and(|due| now >= due || in_grace);
    if let (Some(due), true, false) = (due, wants, show)
        && !suppressed
        && due > now
    {
        repaint::request_after(ctx, pass::current_viewport(ctx), due - now);
    }
    if state.shown && !show {
        pass_state::with::<Grace, _>(ctx, |grace| grace.0 = Some(now));
    }
    state.shown = show;
    let tip_id = sub(id, "tip");
    let mut policy = env.motion;
    if !show && env.get::<TipExit>() == TipExit::AtOnce {
        policy.mode = MotionMode::Off;
    }
    let presence = motion::layer_presence(ctx, tip_id, owner, policy, show, overlay_motion());
    if state.shown || state.since.is_some() || state.dismissed || presence.visible {
        store::put(ctx, state_id, state);
    }
    if !presence.visible {
        overlay::forget_layer(ctx, tip_id, owner);
        return;
    }
    let at_pointer = at_pointer || spec.is_some_and(|spec| spec.at == TooltipAt::Pointer);
    let mut anchor = screen;
    let place = if at_pointer {
        Place::anchored(Anchor::Pointer, Side::Below, Align::Start)
    } else if let Some(menu) = menu_at(ctx, screen.center()) {
        // Menu tooltips sit outside the menu, including tooltips for individual icons.
        let room = overlay::layer_room(ctx);
        let beside = (menu.left() - room.left()).max(room.right() - menu.right());
        let side = if beside < MIN_BESIDE {
            anchor = menu;
            Side::Above
        } else {
            anchor.min.x = menu.left();
            anchor.max.x = menu.right();
            Side::End
        };
        Place::anchored(Anchor::Rect(anchor), side, Align::Start)
    } else {
        let (side, align, around) = control_place(ctx, env, tip_id, spec.map_or(TooltipAt::Control, |spec| spec.at), screen);
        anchor = around;
        Place::anchored(Anchor::Rect(anchor), side, align)
    };
    let tooltip = Overlay::tooltip().place(place);
    let layer = Layer { id: tip_id, owner, overlay: &tooltip, anchor, env, exiting: !show, fade: presence.t, size: None, region: None };
    let mut rich = rich;
    overlay::host(ctx, &layer, &mut |ui| match rich.take() {
        Some(content) => content(ui),
        // A rich tip that shows with plain tooltips off fades out empty once its host has none: the plain text the
        // control takes back must not show in its layer.
        None if !env.tooltips => {}
        None => {
            if let Some(text) = text() {
                let tip = TipText { common: Common::default(), text }.id_salt(tip_id).show(ui);
                if let Some(node) = describes {
                    // The described control's node was written earlier in the pass; the relation joins it.
                    let patch = LabelPatch::DescribedBy { node, label: tip.id };
                    crate::runtime::egui::access::write_label_patch(ctx, &patch);
                }
            }
        }
    });
}

/// Where a tooltip of `at` hangs from its control, which is `screen` on the screen: the side, the alignment, and the
/// rect it stands against. The gap is part of that rect, not an offset, so it stays on whichever side the tooltip opens.
/// The card's height is the one the layer `tip` had in the frame before, and 0 until it has shown once.
fn control_place(ctx: &egui::Context, env: &Env, tip: egui::Id, at: TooltipAt, screen: Rect) -> (Side, Align, Rect) {
    // Above and before stand off the icon, not off the air a press area has around it
    let icon = screen.shrink(((screen.height() - ICON_BOX) / 2.0).clamp(0.0, MAX_ICON_AIR));
    let height = crate::runtime::overlay::entry(ctx, tip).map_or(0.0, |entry| entry.rect.height());
    let pixels_per_point = ctx.pixels_per_point();
    let bottom = pixel_up(icon.top() - TIP_GAP, pixels_per_point);
    // The layer is drawn from its top, which has to lie on a pixel as well
    let above = pixel_up(bottom - height, pixels_per_point) + height;
    // The overlay flips a layer only to the opposite side, so the way from above to before is decided here, by the
    // place on the pixels: rounded up, a tooltip that just fits can miss the room by a part of a pixel
    let fits_above = above - overlay::layer_room(ctx).top() >= height;
    match at {
        TooltipAt::AboveEnd if fits_above => (Side::Above, Align::End, Rect::from_min_max(egui::pos2(icon.left(), above), icon.max)),
        TooltipAt::AboveEnd | TooltipAt::Before => (Side::Start, Align::Center, icon.expand2(Vec2::new(TIP_GAP, 0.0))),
        TooltipAt::Control | TooltipAt::Pointer => {
            let gap = if env.get::<TipLook>() == TipLook::Card { TIP_GAP } else { 0.0 };
            (Side::Below, Align::Start, screen.expand2(Vec2::new(0.0, gap)))
        }
    }
}

/// `y` on its nearest pixel, and on the upper one from halfway, so a tooltip above a control does not come closer to it
/// by the rounding of a half pixel.
fn pixel_up(y: f32, pixels_per_point: f32) -> f32 {
    (y * pixels_per_point - 0.5 - PIXEL_NOISE).ceil() / pixels_per_point
}

fn overlay_motion() -> motion::MotionSpec {
    motion::spec::OPEN_FADE
}

/// Whether a menu owns the keys: tooltips stay hidden then.
/// An open menu blocks the tooltips of what lies outside it; its own rows keep theirs.
fn overlay_blocks(ctx: &egui::Context, at: egui::Pos2) -> bool {
    crate::runtime::overlay::class_open_away_from(ctx, OwnerClass::Menu, at)
}

/// This returns the screen rect of an open menu that contains `at`.
fn menu_at(ctx: &egui::Context, at: egui::Pos2) -> Option<Rect> {
    crate::runtime::overlay::class_rect_at(ctx, OwnerClass::Menu, at)
}

/// Padding beside and above the text of a [`TipLook::Card`], and its corners.
const CARD_PAD: Vec2 = Vec2::new(7.0, 6.0);
/// Padding below the text, whose line sits a little high in its row.
const CARD_PAD_BELOW: f32 = 6.5;
const CARD_RADIUS: u8 = 8;
/// The least height of a [`TipLook::Card`]: one line of its text and the air above and below.
const CARD_HEIGHT: f32 = 28.5;
/// Where the text of a [`TipLook::Card`] wraps.
const CARD_TEXT_WIDTH: f32 = 500.0;
/// The soft shadow under a [`TipLook::Card`]: how far down it falls, how far it spreads, and its strength against the
/// theme's shadows on a dark and on a light card.
const CARD_SHADOW_DROP: i8 = 4;
const CARD_SHADOW_BLUR: u8 = 14;
const CARD_SHADOW_SHARE: [f32; 2] = [0.8, 1.2];

/// The look of a tooltip card.
///
/// The card's surface and metrics are its own, not the framework's `#[style(..)]` parts: [`TipStyle::paint`] and
/// `TipText` both lay out and paint the card through `card_size` and `paint_card`, so the framework neither pads nor
/// paints a surface for `TipText`, and the card paints once.
#[derive(Clone, Debug, PartialEq, ComponentStyle)]
#[non_exhaustive]
pub struct TipStyle {
    /// The card's surface.
    surface: SurfaceLook,
    /// The card's padding, least size and wrap width.
    card: Metrics,
    /// What the framework adds around `TipText`: nothing, as the card is its whole paint.
    #[style(metrics)]
    metrics: Metrics,
    /// How far below the pointer a card drawn at the pointer stands, clear of the cursor.
    below: f32,
    /// The text's size against a label's.
    text_scale: f32,
    /// The card's own shadow; none for the one its surface brings.
    shadow: Option<egui::Shadow>,
}

impl TipStyle {
    /// The tooltip card's look in the scope `ui` paints in: the style the tooltips themselves resolve, through the
    /// same style registry, so a theme's tooltip look applies to every card. It takes the `PaintUi`, not an `Env`: the
    /// registry is per context, and an `Env` carries none.
    pub fn of(ui: &super::PaintUi<'_>) -> std::sync::Arc<TipStyle> {
        let ctx = ui.ui.ctx();
        let cx = StyleCx::of_env(ctx, ui.env);
        crate::style::resolve_style(&cx, TipTextStyleKey, ctx, <TipText<'static> as Component>::style)
    }

    /// Paints `text` on a tooltip card below the pointer at `at`: a tip that follows a gesture (a drag's offset or
    /// level), which shows at once and through the press, where a hover tooltip would wait and hide. The card stays
    /// inside the clip in force: past the bottom it stands above the pointer, past an edge it moves back in.
    pub fn paint(&self, ui: &mut super::PaintUi<'_>, text: &str, at: egui::Pos2) {
        if text.is_empty() || !at.is_finite() {
            return;
        }
        let clip = ui.ui.clip_rect();
        let run = TextRun::new(text).wrap(Wrap::Wrap).size_scale(self.text_scale);
        let draw = ui.draw();
        let size = self.card_size(clip.width(), |width| draw.layout(&run, width).size());
        let mut top = at.y + self.below;
        if top + size.y > clip.bottom() {
            top = at.y - self.below - size.y;
        }
        let left = at.x.min(clip.right() - size.x).max(clip.left());
        let top = top.min(clip.bottom() - size.y).max(clip.top());
        self.paint_card(ui, Rect::from_min_size(egui::pos2(left, top), size), &run);
    }

    /// The size of the card for a text `room` points across: the text's size from `text_size` at the wrap width the
    /// card leaves it (the room less the padding, capped at the card's wrap width), plus the padding, and at least the
    /// card's least size.
    fn card_size(&self, room: f32, text_size: impl FnOnce(f32) -> Vec2) -> Vec2 {
        let pad = self.card.padding;
        let (across, down) = (pad.start + pad.end, pad.top + pad.bottom);
        let room = (room - across).max(0.0);
        let text = text_size(self.card.max_width.map_or(room, |max| max.min(room)));
        (text + Vec2::new(across, down)).max(self.card.min_size)
    }

    /// Paints the card over `rect`: its surface, and `run` inside its padding in the card's ink, not in that of the
    /// surface under it.
    fn paint_card(&self, ui: &super::PaintUi<'_>, rect: Rect, run: &TextRun<'_>) {
        let state = crate::style::StateSet::default();
        if let Some(shadow) = self.shadow {
            // The shadow falls outside the card's own rect, but not outside the clip the caller set
            let reach = f32::from(CARD_SHADOW_BLUR) + f32::from(CARD_SHADOW_DROP);
            let mut painter = ui.ui.painter().clone();
            painter.set_clip_rect(rect.expand(reach).intersect(ui.ui.clip_rect()));
            painter.add(shadow.as_shape(rect, self.surface.radius));
        }
        ui.draw().surface_look(rect, &self.surface, &state);
        let ink = super::steps::surface_ink(Some(&self.surface), &state, crate::style::Ink::OnPanel);
        let draw = crate::primitives::Draw::new(
            ui.ui.painter(),
            ui.record,
            crate::primitives::DrawEnv {
                tokens: &ui.env.tokens,
                direction: ui.env.direction,
                ink,
                mark: ui.env.get::<crate::primitives::FlagMark>(),
            },
        )
        .text_direction(ui.env.text_direction)
        .data(ui.data);
        let pad = self.card.padding;
        let inner = Rect::from_min_max(
            egui::pos2(rect.left() + pad.start, rect.top() + pad.top),
            egui::pos2(rect.right() - pad.end, rect.bottom() - pad.bottom),
        );
        draw.text(inner, run);
    }
}

/// The text of a tooltip, on a popup surface.
#[derive(crate::contract::Component)]
#[component(sample = TipText::sample)]
pub(crate) struct TipText<'a> {
    #[common]
    common: Common,
    text: &'a str,
}

impl TipText<'static> {
    fn sample() -> Self {
        TipText { common: Common::default(), text: "Hides the layer" }
    }
}

impl Component for TipText<'_> {
    const ROLE: super::Role = super::Role::TOOLTIP;
    const PARTS: bool = false;
    const INPUT: craft_behavior::Input = craft_behavior::Input::Display;
    type Style = TipStyle;
    type Output = egui::Response;

    fn style(cx: &StyleCx<'_>, _: TipTextStyleKey) -> TipStyle {
        let fill = StyleColor(cx.surface(SurfaceKind::Popup).fill);
        let plain = SurfaceLook::new(Stateful::new(fill));
        let control = cx.control().metrics();
        let (surface, card, text_scale, shadow) = match cx.env::<TipLook>() {
            TipLook::Control => (plain.kind(SurfaceKind::Popup), control, 1.0, None),
            TipLook::Card => {
                let mut card = control.padding(craft_behavior::Insets::new(CARD_PAD.x, CARD_PAD.x, CARD_PAD.y, CARD_PAD_BELOW));
                card.min_size.y = CARD_HEIGHT;
                card.max_width = Some(CARD_TEXT_WIDTH);
                let edge = Stateful::new(cx.color(cx.tokens.color.line.divider));
                let surface = plain.radius(egui::CornerRadius::same(CARD_RADIUS)).border(edge, 1.0);
                let [dark, light] = CARD_SHADOW_SHARE;
                let share = if fill.egui().intensity() < 0.5 { dark } else { light };
                let shadow = egui::Shadow {
                    offset: [0, CARD_SHADOW_DROP],
                    blur: CARD_SHADOW_BLUR,
                    spread: 0,
                    color: cx.color(cx.tokens.color.surface.shadow.faded(share)).egui(),
                };
                // A title's size in the label's font, so the text follows the Text Size setting
                let text_scale = cx.tokens.typography.title.size / cx.tokens.typography.label.size;
                (surface, card, text_scale, Some(shadow))
            }
        };
        TipStyle { surface, card, metrics: Metrics::new(), below: cx.tokens.size.hit.target, text_scale, shadow }
    }

    fn measure(&mut self, cx: &super::MeasureCx<'_, Self>) -> Vec2 {
        let run = TextRun::new(self.text).wrap(Wrap::Wrap).size_scale(cx.style.text_scale);
        cx.style.card_size(cx.room.unwrap_or(f32::INFINITY), |width| cx.layout_at(&run, width).size())
    }

    fn sense(&self) -> craft_behavior::Sense {
        craft_behavior::Sense::empty()
    }

    fn access(&self, access: &mut Access, _: &Cx<'_, Self>) {
        access.name(Name::Text(self.text.to_owned()));
    }

    /// The card at the place the overlay gave the tip.
    fn paint(&mut self, ui: &mut super::PaintUi<'_>, cx: &Cx<'_, Self>) {
        cx.style.paint_card(ui, cx.rect, &TextRun::new(self.text).wrap(Wrap::Wrap).size_scale(cx.style.text_scale));
    }

    fn finish(self, cx: Cx<'_, Self>) -> egui::Response {
        cx.response.clone()
    }
}
