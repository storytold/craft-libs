//! An app's say in what a shared control does: input before the control reads it (`before_input`) and an edit before
//! it is applied (`before_edit`). A control with no hook pays one `None` test per stage.
//!
//! A hook decides and has no side effects, since a pass can run twice. It captures copies of what it needs, or an atomic
//! or a mutex if it has to record something. The app acts on what the control's response
//! reports, or on [`input_for_app`], and can then have the control's text selected ([`select_text`]).

use super::cx::CxCore;
use super::{Component, Internal, ValueOf};
use crate::runtime::egui::{input, memory as store};
pub use crate::runtime::keys::{EditCause, InputReply};
use craft_behavior::{EditEvent, Intent, Value, ValueText};
use craft_keymap::Mods;
use egui::{Context, Id};
use std::any::Any;
use std::sync::Arc;

/// One key, action, click or typed text on its way to a control.
#[non_exhaustive]
pub struct InputAsk<'a> {
    /// What it asks for: Enter is `Submit`, Escape `Cancel`, an arrow `Move`, a typed character `Text`, a click
    /// `Activate`.
    pub intent: &'a Intent,
    /// The modifiers held.
    pub mods: Mods,
    /// The text being typed in the control, when it has an edit open.
    pub draft: Option<&'a str>,
}

/// An edit about to be applied.
#[non_exhaustive]
pub struct EditAsk<'a, V> {
    /// The value the control wants to set.
    pub new: &'a V,
    /// The value before this edit; `None` when it is mixed.
    pub old: Option<&'a V>,
    /// What made it.
    pub cause: EditCause,
    /// What one key press or notch adds at `mods`, in the value's unit, for a number field's edit by a key or
    /// the wheel. `None` for any other edit, for a field whose steps lie on no grid and for other controls.
    pub step: Option<f64>,
    /// The modifiers of the arrow key's press or the wheel turn that made it, else those held as the frame ends.
    pub mods: Mods,
}

/// What happens to the edit.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum EditReply<V> {
    /// It applies.
    Accept,
    /// This value applies in its place.
    Use(V),
    /// The value stays.
    Refuse,
}

type InputHook = Arc<dyn Fn(&InputAsk<'_>) -> InputReply + Send + Sync>;
type EditHook<V> = Arc<dyn Fn(&EditAsk<'_, V>) -> EditReply<V> + Send + Sync>;

/// The hooks of one control.
#[derive(Clone, Debug, Default)]
pub(crate) struct Hooks {
    /// Those the changes of the scopes around it set (`Change`), the outermost first.
    scope: HookSet,
    /// Those set on the control itself: the nearest.
    own: HookSet,
}

/// The hooks set in one place, in the order they were set.
#[derive(Clone, Default)]
pub(crate) struct HookSet {
    input: Vec<InputHook>,
    /// `EditHook<V>` of the control's value type.
    edit: Vec<Arc<dyn Any + Send + Sync>>,
    /// How the control's number reads and is written.
    text: Option<&'static ValueText>,
}

impl std::fmt::Debug for HookSet {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "HookSet {{ input: {}, edit: {}, text: {:?} }}", self.input.len(), self.edit.len(), self.text)
    }
}

impl Hooks {
    /// Nearest first; the first reply other than `Control` counts.
    fn input(&self, ask: &InputAsk<'_>) -> InputReply {
        let nearest_first = self.own.input.iter().rev().chain(self.scope.input.iter().rev());
        nearest_first.map(|hook| hook(ask)).find(|reply| *reply != InputReply::Control).unwrap_or(InputReply::Control)
    }

    fn asks_input(&self) -> bool {
        !(self.scope.input.is_empty() && self.own.input.is_empty())
    }

    /// Outermost first, each on what the one before left, so the nearest has the last word.
    fn edit<V: Value>(&self, ask: EditAsk<'_, V>) -> EditReply<V> {
        let mut reply = EditReply::Accept;
        for hook in self.scope.edit.iter().chain(&self.own.edit).filter_map(|hook| hook.downcast_ref::<EditHook<V>>()) {
            let new = if let EditReply::Use(value) = &reply { value } else { ask.new };
            match hook(&EditAsk { new, ..ask }) {
                EditReply::Accept => {}
                changed @ EditReply::Use(_) => reply = changed,
                EditReply::Refuse => return EditReply::Refuse,
            }
        }
        reply
    }

    pub(crate) fn asks_edit(&self) -> bool {
        !(self.scope.edit.is_empty() && self.own.edit.is_empty())
    }

    /// The nearest text form.
    pub(crate) fn text(&self) -> Option<&'static ValueText> {
        self.own.text.or(self.scope.text)
    }
}

/// The hooks every control takes.
pub trait HookProps: Component {
    /// Asks `hook` about each key, action, click and typed text before the control reads it, in the order they came; a
    /// mouse click comes after the keys and the text of its pass. Pasted text, the text of an input method and a number a
    /// screen reader sets are not asked about; `before_edit` gets that number, with the cause `Assistive`. Where the system sends the composed text as typed
    /// text in the pass that ends the composition, the hook gets it as typed.
    ///
    /// The hook hears the input of this control, not that of a control it holds: one on a `SliderField` hears nothing of
    /// what is typed in its number field. Set the hook on the control inside, with a `Change` for the area.
    ///
    /// In a group, the group reads some of its members' input itself, and a member's hook doesn't hear that: the key that
    /// activates a `Radio` of a `RadioGroup`, or a click on a tab of a `TabStrip` and on its close button. Decide on the
    /// group's edit instead (`before_edit` on the group), or on what the group reports.
    ///
    /// A replacement keeps the modifiers held: `Intent::SubmitForce` in place of a plain key does not submit a multi-line
    /// text whose submit key is Command+Enter. Take the key with `App` and submit in the app.
    ///
    /// A mouse click, a screen reader's click and the key that activates the control all arrive as
    /// [`Intent::Activate`], and the hook can't tell them apart.
    ///
    /// ```ignore
    /// Slider::new(..).before_input(|input| match input.intent {
    ///     Intent::Move(NavMove::Back | NavMove::Forward, _) => InputReply::App,
    ///     _ => InputReply::Control,
    /// })
    /// ```
    #[must_use]
    fn before_input(mut self, hook: impl Fn(&InputAsk<'_>) -> InputReply + Send + Sync + 'static) -> Self {
        hooks_of(&mut self).input.push(Arc::new(hook));
        self
    }

    /// Asks `hook` about each edit of the control's own value before it is applied. The control's own check
    /// (`Bind::check`) runs after it. A value the hook gives is not held to the control's range. In a number control one
    /// that is not finite refuses the edit.
    ///
    /// This is how an app corrects a value. The text stays as typed until the edit ends, and then shows the corrected
    /// value; a drag runs on through the corrected values. A rule must accept its own corrections: for a value it gave
    /// it gives that value again, because the control can propose it.
    ///
    /// A value the rule let through stays decided until the control proposes another one. A rule that the app changes
    /// while a drag rests, or before the Enter after a typed value, counts from the next value on: an app that narrows its
    /// rule corrects its own value too. A drag or a turn of the wheel that ends at a refused value
    /// keeps the last value the rule let through; typed text that ends at one gives back the value from before the edit.
    ///
    /// Correct a value on the control the user edits. A control that shows another control over its own value and adopts
    /// its edits, such as one that holds a number field or a slider (`SliderField`, `UnitSelect`, `LinkedFields`,
    /// `LevelsEditor`), takes a hook of its own for refusing only. A correction there breaks the edit off: typing 4 and 2
    /// into a rule for multiples of five gives 50, and a drag ends at its first corrected value. A debug build logs it.
    /// Set the rule on each control inside instead, with a `Change` for the area:
    ///
    /// ```ignore
    /// fn fives(value: f64) -> f64 { (value / 5.0).round() * 5.0 }
    ///
    /// // Multiples of five: typing 4 and 2 shows "42" over 40, and Enter shows "40".
    /// static TYPED: Change<NumberField<'static, Option<f64>>> =
    ///     NumberField::change("myapp.fives-typed", |field, _| field.before_edit(|edit| EditReply::Use(edit.new.map(fives))));
    /// // The slider of a `SliderField` is a control of its own.
    /// static DRAGGED: Change<Slider<'static>> =
    ///     Slider::change("myapp.fives-dragged", |slider, _| slider.before_edit(|edit| EditReply::Use(fives(*edit.new))));
    ///
    /// with_env(ui, |scope| _ = scope.change(&TYPED).change(&DRAGGED), |ui| {
    ///     SliderField::new("Angle", Bind::bound(angle), 0.0..=90.0).show(ui)
    /// });
    /// ```
    #[must_use]
    fn before_edit(mut self, hook: impl Fn(&EditAsk<'_, ValueOf<Self>>) -> EditReply<ValueOf<Self>> + Send + Sync + 'static) -> Self {
        let hook: EditHook<ValueOf<Self>> = Arc::new(move |edit| match hook(edit) {
            EditReply::Use(value) if !Self::is_finite(&value) => EditReply::Refuse,
            reply => reply,
        });
        hooks_of(&mut self).edit.push(Arc::new(hook));
        self
    }
}

impl<C: Component> HookProps for C {}

/// Sets how the number of `comp` reads and is written; the setter `value_text` of each control that shows one calls it.
#[doc(hidden)]
pub fn set_value_text<C: Component>(comp: &mut C, text: &'static ValueText) {
    hooks_of(comp).text = Some(text);
}

fn hooks_of<C: Component>(comp: &mut C) -> &mut HookSet {
    let hooks = super::Meta::common_mut(comp, Internal::new()).hooks.get_or_insert_with(Arc::default);
    &mut Arc::make_mut(hooks).own
}

/// Takes the control's own hooks off it while a scope's changes run, whose setters are those of the control.
pub(super) fn lift_own<C: Component>(comp: &mut C) -> Option<HookSet> {
    let hooks = super::Meta::common_mut(comp, Internal::new()).hooks.as_mut()?;
    Some(std::mem::take(&mut Arc::make_mut(hooks).own))
}

/// Notes the hooks the changes set as those of the scope, inside those an outer scope set, and puts `own` back.
pub(super) fn set_down<C: Component>(comp: &mut C, own: Option<HookSet>) {
    let Some(hooks) = super::Meta::common_mut(comp, Internal::new()).hooks.as_mut() else { return };
    let hooks = Arc::make_mut(hooks);
    let set = std::mem::replace(&mut hooks.own, own.unwrap_or_default());
    hooks.scope.input.extend(set.input);
    hooks.scope.edit.extend(set.edit);
    hooks.scope.text = set.text.or(hooks.scope.text);
}

/// What the hooks of a control left to the app in this pass.
#[derive(Clone, Default)]
struct ForApp(u64, Vec<Intent>);

fn for_app_id(id: Id) -> Id {
    id.with("input_for_app")
}

/// The input a `before_input` hook of the control took for the app ([`InputReply::App`]) in the running pass, in
/// arrival order.
pub fn input_for_app(response: &egui::Response) -> Vec<Intent> {
    let pass = response.ctx.cumulative_pass_nr();
    store::peek_with(&response.ctx, for_app_id(response.id), |taken: Option<&ForApp>| {
        taken.filter(|taken| taken.0 == pass).map(|taken| taken.1.clone()).unwrap_or_default()
    })
}

/// Has a field's whole text selected at the start of its next pass, so what is typed then replaces it: an app that set
/// the field's value itself, or opened its list. `response` is that of the control whose text it is, such as a
/// `NumberField` or a `TextField`; a control that holds a field inside has no text of its own, and nothing happens. The
/// field has the focus or takes it in this pass. While an input method composes text in it, the request is dropped.
///
/// The request counts for that one pass, in a memoized view too: a field that is gone, hidden, disabled or takes no input then is not
/// selected when it comes back.
///
/// ```ignore
/// let out = NumberField::new("Opacity", Bind::bound(value)).before_input(takes_up_and_down).show(ui);
/// if !input_for_app(&out.edit.response).is_empty() {
///     *value = next_whole(*value);
///     select_text(&out.edit.response);
/// }
/// ```
pub fn select_text(response: &egui::Response) {
    super::text::select_all(&response.ctx, response.id);
}

fn report(ctx: &Context, id: Id, taken: Vec<Intent>) {
    if taken.is_empty() {
        return;
    }
    let (id, pass) = (for_app_id(id), ctx.cumulative_pass_nr());
    let mut held = store::take::<ForApp>(ctx, id).filter(|held| held.0 == pass).unwrap_or(ForApp(pass, Vec::new()));
    held.1.extend(taken);
    store::put(ctx, id, held);
}

/// Directly after the component's intents are read: asks the input hooks about each, and about what is typed into a
/// focused text part, whose widget reads the input events itself. `rtl`: the control reads right to left.
pub(crate) fn ask_input(core: &mut CxCore<'_>, text: Option<Id>, rtl: bool) {
    let Some(hooks) = core.resolved.hooks.filter(|hooks| hooks.asks_input()) else { return };
    let ctx = core.ctx.clone();
    let draft = super::text::draft(core.memory, core.id);
    let draft = draft.as_deref();
    let mut for_app = Vec::new();
    let typing = text.is_some_and(|widget| crate::runtime::egui::focus::has_focus(&ctx, widget) && !crate::runtime::ime::composing(&ctx, widget));
    // Each input is asked about once: the answer counts for the intent and for the event it came from.
    let mut answers = Vec::new();
    core.intents.ask(|intent, mods, place| {
        let reply = hooks.input(&InputAsk { intent, mods, draft });
        if typing && let Some(event) = place.and_then(|place| input::recorded_event(&ctx, intent, place)) {
            answers.push((event, input::fate_of(&ctx, &reply, rtl)));
        }
        if reply == InputReply::App {
            for_app.push(intent.clone());
        }
        reply
    });
    if typing {
        // A text typed before the field had the keys gave no intent.
        input::answer_events(&ctx, answers, |typed| {
            let intent = Intent::Text(typed.into());
            let reply = hooks.input(&InputAsk { intent: &intent, mods: Mods::NONE, draft });
            if reply == InputReply::App {
                for_app.push(intent);
            }
            input::fate_of(&ctx, &reply, rtl)
        });
    }
    report(&ctx, core.id, for_app);
}

/// After the text step, before `update`: asks the input hooks about a click on the control or on its text.
pub(crate) fn ask_click(core: &mut CxCore<'_>) {
    let Some(hooks) = core.resolved.hooks.filter(|hooks| hooks.asks_input()) else { return };
    let pointer = core.activation.as_ref().is_some_and(|activation| !activation.by_key);
    if !pointer && !super::text::clicked(core) {
        return;
    }
    let draft = super::text::draft(core.memory, core.id);
    let reply = hooks.input(&InputAsk { intent: &Intent::Activate, mods: core.press.mods, draft: draft.as_deref() });
    match reply {
        InputReply::Control | InputReply::ControlOnly => return,
        InputReply::App => report(&core.ctx, core.id, vec![Intent::Activate]),
        InputReply::Instead(intent) => core.intents.push(intent),
        InputReply::Around => {}
    }
    core.activation = None;
    core.click_taken = true;
    super::text::drop_click(core);
    core.response.flags.remove(egui::response::Flags::CLICKED | egui::response::Flags::FAKE_PRIMARY_CLICKED);
}

/// [`Component::is_finite`] for a number, an optional number and any type a NaN makes unequal to itself.
pub(super) fn finite<V: Value>(value: &V) -> bool {
    let any: &dyn Any = value;
    let single = any.downcast_ref::<f32>().copied().or_else(|| any.downcast_ref::<Option<f32>>().copied().flatten());
    let number = any.downcast_ref::<f64>().copied().or_else(|| any.downcast_ref::<Option<f64>>().copied().flatten());
    let same = value;
    value == same && single.is_none_or(f32::is_finite) && number.is_none_or(f64::is_finite)
}

/// The hook's answer to one event of the apply step.
pub(crate) enum Edited {
    /// The event stands, its value replaced or not.
    Keep {
        /// The value was replaced.
        changed: bool,
    },
    /// A refused proposal, whose value is the one before it again. The commit of what was proposed is refused in its turn.
    Back,
    /// A refused commit, which becomes a cancel.
    Cancel,
    /// A refused one-shot change, or a refused proposal with no value to show again, which reaches nothing.
    Drop,
}

/// Asks the edit hooks about `event`, whose value was `old` before it. A refused proposal of a running gesture shows
/// `old` again; over a mixed value it reaches nothing.
pub(crate) fn ask_edit<V: Value>(
    hooks: &Hooks,
    event: &mut EditEvent<V>,
    old: Option<&V>,
    cause: EditCause,
    step: Option<f64>,
    mods: Mods,
) -> Edited {
    let (EditEvent::Update { value, .. } | EditEvent::Commit { after: value, .. } | EditEvent::Set { after: value, .. }) = event else {
        return Edited::Keep { changed: false };
    };
    match (hooks.edit(EditAsk { new: &*value, old, cause, step, mods }), old) {
        (EditReply::Accept, _) => Edited::Keep { changed: false },
        (EditReply::Use(next), _) => {
            let changed = *value != next;
            *value = next;
            Edited::Keep { changed }
        }
        (EditReply::Refuse, old) => match (event, old) {
            (EditEvent::Update { value, .. }, Some(old)) => {
                value.clone_from(old);
                Edited::Back
            }
            (EditEvent::Set { .. } | EditEvent::Update { .. }, _) => Edited::Drop,
            _ => Edited::Cancel,
        },
    }
}
