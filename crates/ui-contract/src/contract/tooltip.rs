//! `contract::tooltip`: the one step-16 function that shows every tooltip (3.4, 15.5).
//!
//! A tooltip shows after one delay while the pointer rests on the component, or on keyboard focus after the same
//! delay, and at once while a neighbour's tooltip was hiding a moment ago. A press, a menu that owns keys, a popup the
//! component opened and a running drag hide it. A press on the component, or on one of its parts for the component's
//! own tooltip, keeps its tooltip hidden until the pointer leaves it, so what the press opens (a popover under a
//! swatch, a select's list) is not covered.
//! When the pointer goes from a part whose tooltip shows to another part of the component, that part's tooltip shows at
//! once. A part that a scroll brings under a resting pointer waits for the whole delay. The tooltip of a part goes
//! without a fade when the pointer leaves the part: the component then has only the text and the place of what the
//! pointer is on now.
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
//! A field (a container with a side label) shows its tooltip while it is hovered. A control inside that takes the
//! pointer covers it, so such a control with no text of its own to show (no tooltip, command hint, unpainted label or
//! cut text) shows the field's, as it does with the keyboard on it.
//! A tooltip the pointer opened stands clear of the pointer's picture ([`PointerExtent`]) where the pointer was when it
//! opened: past the picture on its side, or on the other side when only that has the room. One that is whole on
//! neither side stays at the control. A tooltip the keyboard opened hangs at the control wherever the pointer is.
//! A component that draws its content in one part of a wider hit area hangs its own tooltip from that part
//! (`Component::tooltip_anchor`).
//! An app's explanation of a component ([`super::explain`]) joins the same box after its own, longer rest, counted from
//! the pointer's or the keyboard's arrival on the component: the grace that shows a neighbour's name at once never brings
//! an explanation early. Nor does it bring the box early: a component with a tooltip is explained once that shows.

use super::cx::{Decls, PartExtras};
use super::explain::{self, Explained, Explainer};
use super::overlay::{self, Anchor, Layer, Overlay, Place};
use super::{Common, Component, Cx, Props as _, Show, TipFn, Tooltip, TooltipAt, TooltipSpec, TooltipWhen};
use crate::primitives::sensing::PartDecl;
use crate::primitives::{TextRun, Wrap};
use crate::runtime::access::scope::{self, LabelPatch};
use crate::runtime::access::{Access, Name};
use crate::runtime::cursor::PointerExtent;
use crate::runtime::egui::memory as store;
use crate::runtime::egui::{areas, pass, repaint};
use crate::runtime::env::Env;
use crate::runtime::memory::{self, sub};
use crate::runtime::motion;
use crate::runtime::pass_state;
use crate::runtime::tip::note_hint;
use crate::runtime::{drag, frame, keys, pointer};
use crate::style::{ComponentStyle, Flags, StyleColor, StyleCx, SurfaceKind, SurfaceLook};
use craft_behavior::PartRef;
use craft_behavior::overlay::{Align, Side};
use craft_behavior::{Metrics, OwnerClass};
use craft_theme::Stateful;
use egui::{Rect, Ui, Vec2};
use std::sync::Arc;

/// Seconds the pointer rests on a component before its tooltip shows, unless the tooltip sets its own
/// ([`TooltipSpec::delay`]).
pub const DELAY: f64 = 0.6;
/// Seconds after a tooltip hides during which the next one shows at once.
pub const GRACE: f64 = 0.3;
/// A menu needs this much room on one side, in points, for a tooltip to appear beside it.
const MIN_BESIDE: f32 = 120.0;
/// How wide a card with an explanation wraps, in points: lines short enough to read.
const EXPLAIN_WRAP: f32 = 300.0;

#[derive(Clone, Default)]
struct TipState {
    since: Option<f64>,
    shown: bool,
    /// The part the tooltip belongs to; `None` for the component's own.
    subject: Option<PartRef>,
    /// A press on the subject hid the tooltip; it stays hidden until neither the pointer nor the keyboard is on it.
    dismissed: bool,
    /// Where the pointer was, on the screen, when it opened the tooltip; `None` for one the keyboard opened. Kept while
    /// the tooltip shows and fades, so the card does not follow the pointer.
    opened_at: Option<egui::Pos2>,
    /// The subject came under a pointer that did not move, as a scrolled row does, or its explanation showed alone: its
    /// tooltip waits for the whole delay, also in the grace of another one.
    scrolled_in: bool,
    /// The rest on a component the app may explain; `None` while the pointer and the keyboard are off it. It stays while
    /// the subject changes within the component.
    rest: Option<Rest>,
    /// The box holds the component's own tooltip, not an explanation alone; kept for its fade.
    named: bool,
    /// The explanation the box holds, kept for its fade.
    explanation: Option<Arc<str>>,
}

/// What the app may explain under the pointer or the keyboard.
struct Explain<'a> {
    explainer: Explainer,
    control: Explained<'a>,
    /// The pointer or the keyboard is on a part with an action of its own, which has no explanation.
    on_part: bool,
    /// A press on the component or one of its parts runs.
    pressed: bool,
}

/// The pointer's or the keyboard's rest on a component.
#[derive(Clone)]
struct Rest {
    key: Option<Arc<str>>,
    command: Option<Arc<str>>,
    enabled: bool,
    explainer: Explainer,
    /// The app's answer; the outer `None` until it is asked.
    text: Option<Option<Arc<str>>>,
    since: f64,
    /// A press hid the explanation until the pointer leaves the component.
    dismissed: bool,
}

impl Rest {
    /// The rest in this pass: `held` while it is on the same control. The app is asked once, and not while `quiet` keeps
    /// every box hidden.
    fn on(held: Option<Rest>, explain: &Explain<'_>, quiet: bool, now: f64) -> Rest {
        let control = &explain.control;
        let same_control = |rest: &Rest| rest.key.as_deref() == control.key && rest.command.as_deref() == control.command;
        let mut rest = match held {
            Some(rest) if same_control(&rest) && rest.enabled == control.enabled && rest.explainer.same(&explain.explainer) => rest,
            held => Rest {
                key: control.key.map(Arc::from),
                command: control.command.map(Arc::from),
                enabled: control.enabled,
                explainer: explain.explainer.clone(),
                text: None,
                since: now,
                // A click that greys a button out does not make the pointer leave it.
                dismissed: held.is_some_and(|held| held.dismissed && same_control(&held)),
            },
        };
        rest.dismissed |= explain.pressed;
        if rest.text.is_none() && !quiet && !rest.dismissed && !explain.on_part {
            rest.text = Some(rest.explainer.explain(control).map(Arc::from));
        }
        rest
    }

    /// The explanation the box shows or will show, with the moment it is due.
    fn due(&self) -> Option<(&Arc<str>, f64)> {
        let text = self.text.as_ref()?.as_ref().filter(|_| !self.dismissed)?;
        Some((text, self.since + self.explainer.wait()))
    }
}

/// Whether the part `part` has an action of its own, apart from its component's: it takes a press, or is greyed out, and
/// it neither shows the component's value ([`value_part`](super::cx::PartBuilder::value_part)) nor covers the whole
/// component, as a select's face does.
fn acts_alone(core: &super::CxCore<'_>, parts: &Decls, part: PartRef) -> bool {
    let id = (part.key, part.index);
    let Some(result) = core.results.get(&id) else { return false };
    let Some(decl) = parts.parts().iter().find(|decl| (decl.key, decl.index) == id) else { return false };
    let greyed = result.inactive || core.paint.borrow().faces.iter().any(|face| face.part == part && !face.enabled);
    (decl.sense.takes_press() || greyed) && !core.value_parts.contains(&id) && !result.rect.contains_rect(core.rect)
}

/// Whether the keyboard is on a member of the component's run (a tab) or on a part with an action of its own.
pub(crate) fn keyboard_on_part(core: &super::CxCore<'_>, parts: &Decls) -> bool {
    core.member_lead || core.active.is_some_and(|part| acts_alone(core, parts, part))
}

/// Whether the pointer is on a part with an action of its own, or with the pointer elsewhere (`pointed` false) the
/// keyboard is.
fn on_own_part(core: &super::CxCore<'_>, parts: &Decls, pointed: bool) -> bool {
    if !pointed {
        return keyboard_on_part(core, parts);
    }
    parts.parts().iter().any(|decl| {
        let part = PartRef { key: decl.key, index: decl.index };
        core.results.get(&(part.key, part.index)).is_some_and(|result| result.hovered) && acts_alone(core, parts, part)
    })
}

/// Whether the box the keyboard opens on a component with rich content holds that content, not the tooltip of a part.
pub(crate) fn keyed_box_is_rich(core: &super::CxCore<'_>, parts: &Decls) -> bool {
    core.member_tip.is_none() && part_tip(core, parts).is_none()
}

/// Whether the component is an item of a collection (a list's row), which is not explained.
pub(crate) fn is_item_row(core: &super::CxCore<'_>) -> bool {
    core.env.facts_of(core.id).is_some()
}

/// Whether a component of the role `role` is a row of a menu, whose name says what it does.
pub(crate) fn is_menu_row(role: super::Role) -> bool {
    [super::Role::MENU_ITEM, super::Role::MENU_ITEM_CHECK_BOX, super::Role::MENU_ITEM_RADIO].contains(&role)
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
    /// Where the component's own tooltip hangs (`Component::tooltip_anchor`); `None` for its whole rect.
    pub anchor: Option<Rect>,
    /// The validity message no enclosing container shows as its status line (step 16's report).
    pub message: Option<String>,
    /// The component is a row of a menu ([`is_menu_row`]), which is not explained.
    pub menu_row: bool,
}

/// The text a tooltip shows for `spec`: the disabled text while disabled.
fn spec_text(ctx: &egui::Context, env: &crate::runtime::env::EnvView<'_>, spec: &TooltipSpec, enabled: bool) -> String {
    count_text(ctx);
    resolve_spec(env, spec, enabled)
}

pub use crate::runtime::tip::hovered_hint;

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
    let (spec, rect, hovered, subject, pointer_on) = match (&part, &cut) {
        (Some(part), _) => (Some(part.spec), part.rect, part.hovered || keyboard, Some(part.part), part.hovered),
        (None, Some(cut)) => (None, cut.rect, cut.hovered || keyboard, Some(cut.part), cut.hovered),
        // (a disabled root reports itself hovered by nothing, as egui's rule says, but it still explains itself: the
        // pointer over it counts for the tooltip, by the arena's hover of the root)
        (None, None) => {
            let on = core.response.hovered() || (!core.response.enabled() && crate::runtime::pointer::hovers(&core.ctx, core.id));
            (core.resolved.tooltip.map(Tooltip::spec), core.rect, on || keyboard, None, on)
        }
    };
    // An anchor the clip hides whole, as the far end of a control a scrolled view cuts, leaves the tooltip at the control.
    let anchor = input.anchor.filter(|at| subject.is_none() && core.visible.intersect(*at).is_positive());
    let (shows_label, canvas_control, message) = (input.shows_label, input.canvas_control, input.message.as_deref());
    // With only the keyboard on the root of a component with parts, the root implies nothing: its rect is every part's,
    // so a label hung under it names nothing the user points at.
    let implies = input.parts.parts().is_empty() || core.response.hovered();
    let own = || text_of(core, shows_label, canvas_control, implies, message, cut.as_ref().map(|cut| cut.text.as_str()));
    // A field's tooltip stands in where the component shows nothing of its own and the field, which shows it under the
    // pointer, is not hovered: the pointer is on a control that takes it, or only the keyboard is on the component.
    // That is asked only while the pointer or the keyboard is on the component or its tooltip is still up.
    let up = || hovered || store::exists::<TipState>(&core.ctx, sub(core.id, "tip_state"));
    let bare = part.is_none() && core.resolved.tooltip.is_none() && input.rich.is_none();
    let field = (bare && up())
        .then(|| scope::field_tooltip(&core.ctx))
        .flatten()
        .filter(|(field, _)| !core.ctx.read_response(*field).is_some_and(|response| response.hovered()))
        .filter(|_| own().is_none())
        .map(|(_, tooltip)| tooltip);
    let spec = spec.or(field.as_ref().map(Tooltip::spec));
    let text = || match (&part, &field) {
        (Some(part), _) => Some(spec_text(&core.ctx, &core.env, part.spec, core.resolved.enabled)),
        (None, Some(field)) => Some(spec_text(&core.ctx, &core.env, field.spec(), core.resolved.enabled)),
        (None, None) => own(),
    };
    // A part's tooltip is dismissed by a press on that part. The component's own tooltip is dismissed by a press on the
    // component or on any of its parts: a select's face is a part, and the press on it opens the list.
    let pressed = match subject {
        Some(part) => member_pressed
            .or_else(|| core.results.get(&(part.key, part.index)).map(|result| result.press.phase.is_press()))
            .unwrap_or_else(|| core.press.phase.is_press()),
        None => core.press.phase.is_press() || core.results.values().any(|result| result.press.phase.is_press()),
    };
    let plain = part.is_some() || input.rich.is_none();
    let row = input.menu_row || is_item_row(core);
    let explainer = if hovered && input.env.tooltips && plain && !row { explain::explainer(&core.ctx) } else { None };
    let explain = explainer.map(|explainer| {
        Explain {
            explainer,
            control: Explained {
                key: core.resolved.automation_key,
                command: core.command.as_deref().map(|command| command.command.id.as_ref()),
                enabled: core.resolved.enabled,
            },
            // A row or a tab under the pointer has an action of its own, as such a part does.
            on_part: core.item_hovered || on_own_part(core, input.parts, pointer_on),
            pressed: core.press.phase.is_press() || core.results.values().any(|result| result.press.phase.is_press()),
        }
    });
    let call = TipCall {
        ctx: &core.ctx,
        owner: core.memory.owner(),
        id: core.id,
        env: input.env,
        layer: input.ui.layer_id(),
        rect,
        anchor: anchor.unwrap_or(rect),
        text: &text,
        rich: if part.is_some() { None } else { input.rich },
        spec,
        at_pointer: false,
        wants_input: hovered,
        pointer_on,
        pressed,
        // A list, menu or panel the component opened hangs where its tooltip would, so none of its tooltips shows over it,
        // however it was opened.
        opened: core.state.flags.contains(Flags::OPEN),
        subject,
        describes: subject.is_none().then_some(core.id),
        explain,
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
        anchor: response.rect,
        text: &text,
        rich: None,
        spec: Some(spec),
        at_pointer: false,
        wants_input: response.hovered() || response.has_focus(),
        pointer_on: response.hovered(),
        pressed: crate::runtime::egui::response::is_pressed(response),
        opened: false,
        subject: None,
        describes: Some(response.id),
        explain: None,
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
    let rect = Rect::from_center_size(at.unwrap_or_default(), Vec2::ZERO);
    let call = TipCall {
        ctx,
        owner,
        id: sub(owner, "pointer tip"),
        env: &env,
        layer: ui.layer_id(),
        rect,
        anchor: rect,
        text: &text,
        rich: None,
        spec,
        at_pointer: true,
        wants_input: at.is_some(),
        pointer_on: at.is_some(),
        pressed,
        opened: false,
        subject: None,
        describes: Some(owner),
        explain: None,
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
    /// The layer the rects are in.
    layer: areas::Layer,
    /// The rect of the subject, in the layer's space: whether an open menu holds it decides if the tooltip shows, and
    /// beside which menu.
    rect: Rect,
    /// The rect the tooltip hangs from, in the layer's space: `rect`, or the part of it the component names
    /// (`Component::tooltip_anchor`).
    anchor: Rect,
    /// Builds the text; `show_tip` calls it only for a tooltip that is wanted or shown.
    text: &'a dyn Fn() -> Option<String>,
    rich: Option<TipFn<'a>>,
    spec: Option<&'a TooltipSpec>,
    /// The tooltip shows at the pointer whatever its spec's `at` says. Such a tip has no subject a press could
    /// dismiss it from: it hides only while the press lasts.
    at_pointer: bool,
    /// The pointer rests on the subject or the keyboard is on it.
    wants_input: bool,
    /// The pointer rests on the subject: its text is the frame's hovered hint ([`hovered_hint`]). Keyboard focus alone
    /// writes none.
    pointer_on: bool,
    pressed: bool,
    /// A popup or container the owner opened shows: the tooltip hides while it does.
    opened: bool,
    subject: Option<PartRef>,
    /// The node the tooltip describes; `None` for a part's tooltip.
    describes: Option<egui::Id>,
    /// What the app may explain here; `None` with no explainer.
    explain: Option<Explain<'a>>,
}

fn show_tip(call: TipCall<'_>) {
    let TipCall {
        ctx,
        owner,
        id,
        env,
        layer: rect_layer,
        rect,
        anchor: hang,
        text: build,
        rich,
        spec,
        at_pointer,
        wants_input,
        pointer_on,
        pressed,
        opened,
        subject,
        describes,
        explain,
    } = call;
    let built = std::cell::OnceCell::new();
    let text = || built.get_or_init(build).as_deref().filter(|text| !text.is_empty());
    // The hovered hint is the same text whether or not popups show, so it is written before the tooltips gate.
    // A pointer tip's own id names no shape: the pointer is on its owner.
    if pointer_on && let Some(hint) = text() {
        note_hint(ctx, if at_pointer { owner } else { id }, hint);
    }
    // The host turned tooltips off: none shows, and one that was showing goes as it does when the pointer leaves, except
    // rich content the tooltip spec shows independently of them.
    let independent = rich.is_some() && spec.is_some_and(|spec| spec.independent_rich_content);
    let wants_input = wants_input && (env.tooltips || independent);
    let state_id = sub(id, "tip_state");
    let wants = wants_input && (rich.is_some() || text().is_some());
    let explain = explain.filter(|_| wants_input);
    // A component no pointer or keyboard wants a tooltip of, with no timer or fading layer left from before, has
    // nothing to advance.
    if !wants && explain.is_none() && !store::exists::<TipState>(ctx, state_id) {
        return;
    }
    let now = frame::clock(ctx);
    let mut state = store::take::<TipState>(ctx, state_id).unwrap_or_else(|| {
        memory::adopt::<TipState>(ctx, owner, state_id);
        TipState::default()
    });
    if state.subject != subject {
        let moved = pointer::with_frame(ctx, |frame, _| frame.is_some_and(|frame| frame.delta != Vec2::ZERO));
        if state.shown && moved {
            note_hidden(ctx, now);
        }
        // The text and the place of the subject the pointer left are gone, so its layer ends without a fade.
        let left = tip_layer(id, state.subject);
        if motion::layer_fading(ctx, left) {
            motion::end_layer(ctx, left);
            overlay::forget_layer(ctx, left, owner);
        }
        state = TipState { subject, scrolled_in: pointer_on && !moved, rest: state.rest.take(), ..TipState::default() };
    }
    let when_now = spec.is_some_and(|spec| spec.when == TooltipWhen::Now);
    let to_screen = areas::layer_to_screen(ctx, rect_layer);
    let screen = to_screen * rect;
    if !wants_input {
        state.dismissed = false;
    } else if pressed && !at_pointer {
        state.dismissed = true;
    }
    let blocked = pressed || opened || overlay_blocks(ctx, screen.center()) || pointer::press_captured(ctx) || drag::running(ctx);
    let suppressed = blocked || state.dismissed;
    state.rest = explain.as_ref().map(|explain| Rest::on(state.rest.take(), explain, blocked || explain.pressed, now));
    if let Some(rest) = &mut state.rest
        && !pointer_on
        && keys::keyed(ctx)
    {
        rest.since = now;
    }
    let coming = state.rest.as_ref().filter(|_| explain.as_ref().is_some_and(|explain| !explain.on_part)).and_then(Rest::due);
    if wants {
        state.since.get_or_insert(now);
    } else {
        state.since = None;
    }
    let delay = spec.and_then(|spec| spec.delay).unwrap_or(DELAY);
    let due = state.since.map(|since| since + if when_now { 0.0 } else { delay });
    // A name that a component gets while its explanation shows alone comes after its whole delay, also in the grace.
    let alone = state.shown && !state.named;
    state.scrolled_in = wants_input && (state.scrolled_in || alone);
    let in_grace = !state.scrolled_in && pass_state::with::<Grace, _>(ctx, |grace| grace.0.is_some_and(|hid| now - hid < GRACE));
    // A tooltip the grace showed early stays when the grace ends before its own delay does.
    let named = wants && !suppressed && due.is_some_and(|due| (state.shown && state.named) || now >= due || in_grace);
    // With a wait shorter than the tooltip's own delay, the explanation waits for the tooltip, unless it already showed
    // alone when the component got one.
    let grown = !suppressed && (named || !wants || alone) && coming.is_some_and(|(_, due)| now >= due);
    let show = named || grown;
    // One request, for the next moment the box changes.
    let name = due.filter(|_| wants && !named);
    let next = [name, coming.map(|(_, due)| due)].into_iter().flatten().filter(|due| *due > now).reduce(f64::min);
    if let Some(next) = next.filter(|_| !suppressed) {
        repaint::request_after(ctx, pass::current_viewport(ctx), next - now);
    }
    // A box that fades out keeps what it showed.
    if show {
        state.named = named;
        state.explanation = coming.filter(|_| grown).map(|(text, _)| Arc::clone(text));
    }
    // An explanation alone that goes while the pointer or the keyboard stays gives its own component no grace.
    if state.shown && !show && (state.named || !wants_input) {
        note_hidden(ctx, now);
    }
    if show && !state.shown {
        state.opened_at = if pointer_on { areas::pointer_pos(ctx) } else { None };
    }
    state.shown = show;
    let (explanation, holds_name, opened_at) = (state.explanation.clone(), state.named, state.opened_at);
    let tip_id = tip_layer(id, subject);
    let policy = overlay::layer_motion(ctx, &Overlay::tooltip(), env.motion);
    let presence = motion::layer_presence(ctx, tip_id, owner, policy, show, overlay_motion());
    if state.shown || state.since.is_some() || state.dismissed || state.rest.is_some() || presence.visible {
        store::put(ctx, state_id, state);
    }
    if !presence.visible {
        overlay::forget_layer(ctx, tip_id, owner);
        return;
    }
    let at_pointer = at_pointer || spec.is_some_and(|spec| spec.at == TooltipAt::Pointer);
    let mut anchor = to_screen * hang;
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
        Place::anchored(Anchor::Rect(hang), Side::Below, Align::Start)
    };
    let place = match opened_at {
        Some(at) => place.avoiding(env.get::<PointerExtent>().rect_at(ctx, at)),
        None => place,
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
            let grown = explanation.as_deref().map(|more| match text().filter(|_| holds_name) {
                Some(name) => format!("{name}\n{more}"),
                None => more.to_owned(),
            });
            let shown: Option<&str> = match &grown {
                Some(grown) => Some(grown),
                None => text(),
            };
            if let Some(text) = shown {
                let wrap = explanation.is_some().then_some(EXPLAIN_WRAP);
                let tip = TipText { common: Common::default(), text, wrap }.id_salt(tip_id).show(ui);
                if let Some(node) = describes {
                    // The described control's node was written earlier in the pass; the relation joins it.
                    let patch = LabelPatch::DescribedBy { node, label: tip.id };
                    crate::runtime::egui::access::write_label_patch(ctx, &patch);
                }
            }
        }
    });
}

/// The layer of the tooltip of `subject` on the component `id`. Each part has its own, so its tooltip is placed by its
/// own size and side, not by those of the part the pointer came from.
fn tip_layer(id: egui::Id, subject: Option<PartRef>) -> egui::Id {
    let own = sub(id, "tip");
    subject.map_or(own, |part| sub(own, part))
}

/// Records that a tooltip hid at `now`, which starts the [`GRACE`]. A component that ran earlier in this pass has not
/// seen it, so the next pass is asked for: a tooltip that goes without a fade asks for none itself.
fn note_hidden(ctx: &egui::Context, now: f64) {
    pass_state::with::<Grace, _>(ctx, |grace| grace.0 = Some(now));
    repaint::request_next_frame(ctx, pass::current_viewport(ctx));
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
    /// The least a card drawn at the pointer stands below or above it; it also clears the pointer's picture
    /// ([`PointerExtent`]).
    below: f32,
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
    /// inside the clip in force: past the bottom it stands above the pointer, past an edge it moves back in. With no
    /// room for it whole above or below the pointer's picture, it stands by the pointer's hot spot alone.
    pub fn paint(&self, ui: &mut super::PaintUi<'_>, text: &str, at: egui::Pos2) {
        if text.is_empty() || !at.is_finite() {
            return;
        }
        let clip = ui.ui.clip_rect();
        let run = TextRun::new(text).wrap(Wrap::Wrap);
        let draw = ui.draw();
        let size = self.card_size(clip.width(), |width| draw.layout(&run, width).size());
        // The pointer keeps its size on the screen, whatever the scale of the layer the card is painted in.
        let to_screen = areas::layer_to_screen(ui.ui.ctx(), ui.ui.layer_id());
        let pointer = to_screen.inverse() * ui.env.get::<PointerExtent>().rect_at(ui.ui.ctx(), to_screen * at);
        let stand = |over: f32, under: f32| if under + size.y > clip.bottom() { over - size.y } else { under };
        let (over, under) = (at.y - self.below, at.y + self.below);
        let clear_under = under.max(pointer.bottom());
        let mut top = stand(over.min(pointer.top()), clear_under);
        if top < clip.top() && clip.top() + size.y > pointer.top() {
            // The card may still fit whole below the picture, nearer than `clear_under`. Otherwise it is whole on neither
            // side and stands by the hot spot alone.
            let lowest = clip.bottom() - size.y;
            top = if lowest >= pointer.bottom() { lowest.min(clear_under) } else { stand(over, under) };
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
        ui.draw().surface_look(rect, &self.surface, &state);
        let ink = super::steps::surface_ink(Some(&self.surface), &state, ui.ink);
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
    /// How wide the card wraps at most, in place of the room its layer offers.
    wrap: Option<f32>,
}

impl TipText<'static> {
    fn sample() -> Self {
        TipText { common: Common::default(), text: "Hides the layer", wrap: None }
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
        TipStyle {
            surface: SurfaceLook::new(Stateful::new(fill)).kind(SurfaceKind::Popup),
            card: cx.control().metrics(),
            metrics: Metrics::new(),
            below: cx.tokens.size.hit.target,
        }
    }

    fn measure(&mut self, cx: &super::MeasureCx<'_, Self>) -> Vec2 {
        let run = TextRun::new(self.text).wrap(Wrap::Wrap);
        let room = cx.room.unwrap_or(f32::INFINITY).min(self.wrap.unwrap_or(f32::INFINITY));
        cx.style.card_size(room, |width| cx.layout_at(&run, width).size())
    }

    fn sense(&self) -> craft_behavior::Sense {
        craft_behavior::Sense::empty()
    }

    fn access(&self, access: &mut Access, _: &Cx<'_, Self>) {
        access.name(Name::Text(self.text.to_owned()));
    }

    /// The card at the place the overlay gave the tip.
    fn paint(&mut self, ui: &mut super::PaintUi<'_>, cx: &Cx<'_, Self>) {
        cx.style.paint_card(ui, cx.rect, &TextRun::new(self.text).wrap(Wrap::Wrap));
    }

    fn finish(self, cx: Cx<'_, Self>) -> egui::Response {
        cx.response.clone()
    }
}
