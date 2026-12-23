//! `Prompt` (24.4): a question with answers on the modal preset of `Dialog`.

use super::BlockingOverlay;
use super::frame::DialogOutput;
use super::modal::Dialog;
use crate::choice::Checkbox;
use crate::contract::{Bind, Gap, NoValue, Outcome, Props as _, Show as _, ShowContainer as _};
use crate::display::{Icon, Shade, Text};
use crate::layout_components::{Row, Stack};
use crate::notices::{Notice, NoticeLayout};
use crate::primitives::IconSpec;
use crate::runtime::env::{Env, Label};
use crate::runtime::focus::{FocusTarget, Initial};
use crate::runtime::overlay::{CloseReason, LayerRole};
use crate::sections::{DialogRole, FooterButton, Section};
use craft_behavior::{CursorIcon, EditEvent, IconId, Mixed};
use craft_host::{AlertAnswer, AlertButton, AlertId, AlertRole, NativeAlert};
use craft_keymap::{Chord, mnemonic};
use craft_theme::variant::Tone;
use egui::{Context, Id, Response, Ui};
use std::sync::Arc;

#[cfg(feature = "suite")]
pub(crate) mod stories;

/// One answer of a prompt before its button exists: the label, what the button means, whether it has a letter and
/// whether it is available.
pub(super) struct Reply {
    label: Label,
    role: DialogRole,
    lettered: bool,
    chord: Option<Chord>,
    enabled: bool,
    reason: Option<Label>,
}

impl Reply {
    /// An answer with a letter.
    pub(super) fn new(label: impl Into<Label>, role: DialogRole) -> Self {
        Reply { label: label.into(), role, lettered: true, chord: None, enabled: true, reason: None }
    }

    /// The answer's label.
    pub(super) fn label(&self) -> &Label {
        &self.label
    }

    /// An answer without a letter.
    pub(super) fn plain(label: impl Into<Label>, role: DialogRole) -> Self {
        Reply { lettered: false, ..Reply::new(label, role) }
    }

    /// A modified chord that also gives this answer while the prompt is the top modal (Cmd+D for Don't Save on
    /// macOS), whatever control has the focus.
    pub(super) fn chord(mut self, chord: Chord) -> Self {
        self.chord = Some(chord);
        self
    }

    /// Whether the answer is available; `reason` is what the disabled button tells.
    pub(super) fn enabled(mut self, on: bool, reason: Option<Label>) -> Self {
        self.enabled = on;
        self.reason = reason;
        self
    }
}

/// The buttons of `replies`, in the given order. The letters are assigned over the labels in the scope's language and
/// compared under its text folding (`craft_keymap::mnemonic::assign` with [`Env::folder`]), so every language gets
/// letters from its own words; the footer shows them.
pub(super) fn buttons(env: &Env, replies: Vec<Reply>) -> Vec<FooterButton> {
    let view = env.view();
    let labels: Vec<Label> = replies.iter().map(|reply| view.resolve(&reply.label)).collect();
    let lettered: Vec<&str> = replies.iter().zip(&labels).filter(|(reply, _)| reply.lettered).map(|(_, label)| label.as_str()).collect();
    let mut letters = mnemonic::assign(&lettered, &env.folder()).into_iter();
    replies
        .into_iter()
        .zip(labels)
        .map(|(reply, label)| {
            let mut button = FooterButton::new(label, reply.role).enabled(reply.enabled);
            if let Some(reason) = reply.reason {
                button = button.disabled_reason(reason);
            }
            if let Some(chord) = reply.chord {
                button = button.chord(chord);
            }
            match reply.lettered.then(|| letters.next().flatten()).flatten() {
                Some((letter, _)) => button.letter(letter),
                None => button,
            }
        })
        .collect()
}

/// Adds the "Apply to All" box (`label`) under `prompt`'s message while `remaining`, the documents still asked about
/// this one included, is above one. `hosted` is the dialog's own field on the dialog host; without one the box keeps
/// its state in memory. `ticked` starts at the hosted state and holds the box's state once the prompt is shown.
/// `enabled` is off while the prompt's answers wait, so the box cannot change an answer already given.
pub(super) fn apply_to_all<'a>(
    prompt: Prompt<'a>,
    label: Label,
    remaining: usize,
    hosted: Option<&'a mut bool>,
    ticked: &'a mut bool,
    enabled: bool,
) -> Prompt<'a> {
    if remaining <= 1 {
        return prompt;
    }
    let mut hosted = hosted;
    prompt.extras(move |ui| {
        let bind = hosted.as_mut().map_or_else(Bind::kept, |value| Bind::bound(&mut **value));
        if let Some(Mixed::Same(shown)) = Checkbox::new(bind).enabled(enabled).label(label.clone()).show(ui).shown {
            *ticked = *shown;
        }
    })
}

/// What a prompt reports: its response, how it closed in this pass and the answer given.
#[derive(Debug)]
#[non_exhaustive]
pub struct PromptOutput {
    /// The dialog's response.
    pub response: Response,
    /// How the prompt closed in this pass; `None` while it stays open.
    pub closed: Option<CloseReason>,
    /// The index, in the order given to `answers`, of the answer given in this pass: the button clicked or lettered,
    /// the Accept answer for Enter, the escape answer for Escape and the close action.
    pub picked: Option<usize>,
}

impl Outcome for PromptOutput {
    type Value = NoValue;

    fn response(&self) -> &Response {
        &self.response
    }
}

/// The index Escape and the close action answer with: the answer of `chosen` when there is one, else Cancel, else
/// the first Alternate answer, else the first Other answer, else the default answer. Dismissable prompts use no escape answer.
fn escape_answer(answers: &[FooterButton], chosen: Option<DialogRole>) -> Option<usize> {
    let find = |wanted: DialogRole| answers.iter().position(|answer| answer.role() == wanted);
    chosen
        .and_then(find)
        .or_else(|| find(DialogRole::Cancel))
        .or_else(|| find(DialogRole::Alternate))
        .or_else(|| find(DialogRole::Other))
        .or_else(|| default_answer(answers))
}

/// The first Accept answer, else the first Destructive one, whether it is enabled or not.
fn default_position(answers: &[FooterButton]) -> Option<usize> {
    let find = |wanted: DialogRole| answers.iter().position(|answer| answer.role() == wanted);
    find(DialogRole::Accept).or_else(|| find(DialogRole::Destructive))
}

/// The index Enter answers with: the default answer, when it is available.
fn default_answer(answers: &[FooterButton]) -> Option<usize> {
    default_position(answers).filter(|at| answers[*at].is_enabled())
}

type Below<'a> = Box<dyn FnMut(&mut Ui) + 'a>;

/// The alert that a prompt asked the platform for, with what the alert asks. It is taken down as this is dropped: the
/// alert goes with the opening that asked it, so its answer never reaches another.
struct Ticket {
    host: Arc<craft_host::Host>,
    id: AlertId,
    asks: NativeAlert,
}

impl Drop for Ticket {
    fn drop(&mut self) {
        self.host.files().forget_alert(self.id);
    }
}

/// Where a prompt stands with the platform's own alert.
#[derive(Clone, Default)]
struct NativeState {
    /// The alert that waits.
    asked: Option<Arc<Ticket>>,
    /// The prompt draws itself for this opening: the alert could not show or carry it.
    drawn: bool,
    /// An answer of the alert closed the prompt, which has no binding that says so.
    closed: bool,
    /// The pass that last showed the prompt, so what an earlier opening left is dropped.
    pass: u64,
}

/// The layer that holds the window's input while the alert of the prompt with the dialog `dialog` waits.
fn hold_layer(dialog: Id) -> Id {
    dialog.with("native alert")
}

/// Runs `f` on the state of the prompt with the dialog `dialog`. It is kept beside the open state of the hold layer, in
/// the slot that a dialog host forgets when it ends the dialog that shows the layer (`overlay::end_stack_dialog`), so
/// that one opened in its place starts anew.
fn native_state<R>(ctx: &Context, dialog: Id, f: impl FnOnce(&mut NativeState) -> R) -> R {
    crate::runtime::memory::with_session(ctx, crate::runtime::memory::sub(hold_layer(dialog), "open"), f)
}

/// The pass's outcome of the platform's own alert, where the app's file service shows one (`Files::alert`; on Linux
/// and the BSDs, zenity's message box as a dialog of an X11 app window). `None` draws the prompt instead: the service
/// shows no alert (none on this platform or none installed, no X11 app window, a scripted service, the web), a native
/// alert cannot carry the prompt (a list of lines, a details section, the caller's own content such as Apply to All, an
/// answer that is unavailable, waits or leaves the prompt open, an Escape or a close action that gives no answer or
/// another than Cancel, buttons it cannot place), the alert could not show, or what the prompt asks changed while it
/// waited. The alert carries the title, the message, the tone line, paragraphs and note as text under it, and each answer
/// on a button placed by its role: Enter's answer as the default, Cancel as the one Escape and closing give. While it
/// waits the prompt draws nothing, but the window takes no pointer or keys of its own: the box is another program's
/// window, so a modal layer with no look ([`BlockingOverlay`]) holds the window's input as the drawn prompt would.
///
/// `dialog` is the id of the dialog that the prompt is when it is drawn: whatever its words, it is the same prompt as
/// long as that is the same dialog. `keys` are the answers of Escape, with the close action, and of Enter. `open` is the
/// prompt's bound open state, `None` when it keeps its own: a prompt that is closed has no alert.
fn native_alert(
    ui: &mut Ui,
    dialog: Id,
    (title, message): (&Label, &Label),
    answers: &[FooterButton],
    extras: &Extras<'_>,
    keys: (Option<usize>, Option<usize>),
    open: Option<bool>,
) -> Option<PromptOutput> {
    let ctx = ui.ctx().clone();
    // A measuring run shows nothing: the real run asks, and takes the answer that the app then gets.
    if crate::runtime::measure::active(&ctx) || ui.is_sizing_pass() {
        return None;
    }
    let (escape_at, enter_at) = keys;
    let cancel_at = answers.iter().position(|answer| answer.role() == DialogRole::Cancel);
    let unfit = escape_at.is_none()
        || answers.iter().any(|answer| !answer.live(0.0) || !answer.closes())
        || (answers.len() > 1 && escape_at != cancel_at)
        || !extras.lines.is_empty()
        || extras.details.is_some()
        || extras.below.is_some();
    let env = Env::of(ui);
    let view = env.view();
    let host = view.host()?.clone();
    let question = || {
        let informative: Vec<String> = extras
            .tone
            .iter()
            .map(|(_, text)| text)
            .chain(&extras.paragraphs)
            .chain(&extras.note)
            .map(|text| view.resolve(text).as_str().trim().to_owned())
            .filter(|text| !text.is_empty())
            .collect();
        let buttons = answers
            .iter()
            .enumerate()
            .map(|(at, answer)| {
                let role = match answer.role() {
                    _ if Some(at) == enter_at => AlertRole::Default,
                    DialogRole::Cancel => AlertRole::Cancel,
                    DialogRole::Destructive => AlertRole::Destructive,
                    _ => AlertRole::Other,
                };
                AlertButton::new(view.resolve(answer.label()).as_str(), role)
            })
            .collect();
        NativeAlert::new(view.resolve(message).as_str(), informative.join("\n\n"), buttons).title(view.resolve(title).as_str())
    };
    let pass = ctx.cumulative_pass_nr();
    let hold = hold_layer(dialog);
    // What had the focus before the hold layer took it: the focus goes back there when the answer comes, as a drawn
    // dialog gives it back when it closes.
    let opener = hold.with("opener");
    native_state(&ctx, dialog, |state| {
        if pass > state.pass + 1 {
            // A pass without the prompt ended that opening. One that keeps its own open state has it for the session,
            // hidden or not: so it was drawn, or closed.
            state.asked = None;
            state.drawn &= open.is_none();
        }
        state.pass = pass;
        let closed = open.map_or(state.closed, |open| !open);
        let asks = (!closed && !unfit && !state.drawn).then(question);
        let answer = match (state.asked.clone(), asks) {
            (None, None) => {
                // Once drawn, it stays drawn until it closes: no box takes the place of a dialog the user sees.
                state.drawn = !closed;
                return (closed && open.is_none()).then(|| PromptOutput { response: ui.response(), closed: None, picked: None });
            }
            (None, Some(asks)) => {
                let Some(id) = host.files().alert(asks.clone()) else {
                    state.drawn = true;
                    return None;
                };
                // A prompt that a host shows in place of a waiting one finds the layer up, and keeps that one's opener.
                if !crate::runtime::overlay::is_open(&ctx, hold) {
                    let focused = crate::runtime::focus::focused_rec(&ctx).map(|rec| match rec.stop.part {
                        Some(part) => FocusTarget::Part(rec.stop.id, part),
                        None => FocusTarget::Id(rec.stop.id),
                    });
                    crate::runtime::memory::with_session(&ctx, opener, |opener| *opener = focused);
                }
                state.asked = Some(Arc::new(Ticket { host: host.clone(), id, asks }));
                host.files().take_alert(id)
            }
            (Some(ticket), Some(asks)) if ticket.asks == asks => ticket.host.files().take_alert(ticket.id),
            // The app closed the prompt, or it asks something else by now: the box goes in this pass, so that it never
            // takes an answer beside the window, or one to a question that it didn't ask.
            (Some(_), _) => Some(AlertAnswer::Unavailable),
        };
        // The hold layer goes without a close of its own, so the focus it took goes back here, for every answer: a button
        // closes the prompt, and `Unavailable` draws it, whose dialog then gives the focus back to the same place.
        if answer.is_some()
            && let Some(opener) = crate::runtime::memory::with_session(&ctx, opener, Option::<FocusTarget>::take)
        {
            crate::runtime::focus::request(&ctx, opener);
        }
        match answer {
            None => {
                let shown = BlockingOverlay::new(title.clone()).id(hold).cursor(CursorIcon::Default).show(ui, |_, _| {});
                Some(PromptOutput { response: shown.output.response, closed: None, picked: None })
            }
            Some(AlertAnswer::Button(at)) if at < answers.len() => {
                *state = NativeState { closed: open.is_none(), pass, ..NativeState::default() };
                let why = if Some(at) == cancel_at { CloseReason::Requested } else { CloseReason::Activated };
                Some(PromptOutput { response: ui.response(), closed: Some(why), picked: Some(at) })
            }
            Some(_) => {
                *state = NativeState { drawn: !closed, pass, ..NativeState::default() };
                None
            }
        }
    })
}

/// What a prompt shows under its message, in this order: a tone line, paragraphs, a list of lines, a collapsible
/// section, and the caller's own content.
#[derive(Default)]
pub(super) struct Extras<'a> {
    tone: Option<(Tone, Label)>,
    paragraphs: Vec<Label>,
    /// A muted note after the paragraphs.
    note: Option<Label>,
    lines: Vec<Label>,
    details: Option<(Label, Label)>,
    below: Option<Below<'a>>,
}

impl Extras<'_> {
    fn is_empty(&self) -> bool {
        self.tone.is_none()
            && self.paragraphs.is_empty()
            && self.note.is_none()
            && self.lines.is_empty()
            && self.details.is_none()
            && self.below.is_none()
    }

    fn show(&mut self, ui: &mut Ui) {
        let Extras { tone, paragraphs, note, lines, details, below } = self;
        if let Some((tone, text)) = tone {
            Notice::new(*tone, text.clone()).layout(NoticeLayout::Inline).show(ui);
        }
        for paragraph in paragraphs.iter() {
            Text::new(paragraph.clone()).show(ui);
        }
        if let Some(note) = note {
            Text::new(note.clone()).shade(Shade::Muted).show(ui);
        }
        // A list's lines stand a row apart, closer than the paragraphs around them.
        if !lines.is_empty() {
            Stack::new().id_salt("lines").show(ui, |ui, _| {
                for line in lines.iter() {
                    Text::new(line.clone()).show(ui);
                }
            });
        }
        if let Some((label, text)) = details {
            Section::new(label.clone()).initially_open(false).show(ui, |ui, _| {
                Text::new(text.clone()).show(ui);
            });
        }
        if let Some(below) = below.as_mut() {
            below(ui);
        }
    }
}

/// How every prompt is laid out. An app sets it once at its root (`RootEnv::values`); the default is the app's dialog
/// look.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, crate::runtime::env::EnvValue, crate::contract::MemoProps)]
#[env(style)]
#[non_exhaustive]
pub enum PromptLook {
    /// As the app's other dialogs: its title alignment, frame margin and line spacing.
    #[default]
    Dialog,
    /// A message box apart from the app's form dialogs: the title at the start edge whatever `DialogTitleAlign` the
    /// app sets, the larger frame margin, the message and paragraphs a section gap apart, and content at least a
    /// paragraph's line wide (`size.dialog.wrap`) with its sentences breaking at the message line (`size.dialog.message`).
    /// FilmCraft's.
    Message,
}

/// A question with answers: a dialog on the modal preset, centred and not movable, with a message, optional extras
/// and one footer button per answer. [`PromptLook`] sets its layout.
///
/// - Answers: `FooterButton`s with a `DialogRole` each, placed in the platform's order. A bare letter given with
///   `FooterButton::letter` answers while the focus is inside the prompt and no text part owns keys; on Windows and
///   Linux, Alt with the letter answers while the prompt is the top modal. A button's `FooterButton::chord` (Cmd+D
///   for Don't Save on macOS) answers while the prompt is the top modal.
/// - Escape and the close action give the escape answer (Cancel, else Alternate, Other, or the default answer), or
///   no answer when dismissable; Enter gives the enabled Accept answer. Answers come back as
///   `PromptOutput::picked`.
/// - The open state is the `opened` binding, else the prompt's own, which starts open.
#[derive(crate::contract::Pattern, crate::contract::Props)]
pub struct Prompt<'a> {
    title: Label,
    message: Label,
    answers: Vec<FooterButton>,
    extras: Extras<'a>,
    /// An icon of the catalog beside the message, in the accent tone.
    #[prop]
    icon: Option<IconId>,
    /// Binds the open state to `open`.
    #[prop(name = "opened")]
    open: Option<Bind<'a, bool>>,
    /// The role whose answer Escape and the close action give, instead of the default choice.
    #[prop]
    escape: Option<DialogRole>,
    /// Whether Escape closes the prompt.
    #[prop(vis = "pub(super)")]
    close_on_escape: bool,
    /// Whether the prompt offers a title-bar close button.
    #[prop(vis = "pub(super)")]
    show_close_button: bool,
    /// Whether the dialog reports the alert-dialog role, described by the message and any tone.
    alert: bool,
    dismiss: bool,
    /// Sets the dialog's automation key.
    #[prop(into)]
    automation_key: Option<Arc<str>>,
    /// What the dialog's layer is for: `LayerRole::Progress` for a job's progress window.
    #[prop(vis = "pub(super)")]
    layer_role: LayerRole,
    /// Enter answers nothing and the focus starts on Cancel.
    no_default: bool,
    /// With `no_default`, the focus starts on no button rather than on Cancel.
    no_first_focus: bool,
    /// The least width of the prompt's content in place of its look's (`Dialog::least_width`): a prompt an app keeps at
    /// the width its old interface gave it.
    #[prop]
    box_width: Option<crate::contract::LeastWidth>,
}

impl<'a> Prompt<'a> {
    /// Escape, the close action and a press outside close the prompt with no answer: `PromptOutput::picked` is `None`
    /// and `closed` is set.
    #[must_use]
    pub fn dismissable(mut self) -> Self {
        self.dismiss = true;
        self
    }

    /// A prompt titled `title` asking `message`; add its answers with `answers`.
    pub fn new(title: impl Into<Label>, message: impl Into<Label>) -> Self {
        Prompt {
            title: title.into(),
            message: message.into(),
            answers: Vec::new(),
            extras: Extras::default(),
            icon: None,
            open: None,
            escape: None,
            close_on_escape: true,
            show_close_button: true,
            alert: false,
            dismiss: false,
            automation_key: None,
            layer_role: LayerRole::Plain,
            no_default: false,
            no_first_focus: false,
            box_width: None,
        }
    }

    /// The prompt has no default answer: Enter answers nothing, whatever has the focus, and the focus starts on the
    /// Cancel answer, so Space answers Cancel. For a question whose proceeding answer destroys (Revert), which a user
    /// answers only by a click, its letter or Space on its button.
    #[must_use]
    pub(super) fn no_default(mut self) -> Self {
        self.no_default = true;
        self
    }

    /// The focus starts on no button; Tab reaches the buttons and Enter answers as it would (nothing, with
    /// [`no_default`](Self::no_default)). For an app whose revert question focuses nothing first
    /// (`RevertAnswerLook::Accent`), and a save question in the form dialogs' look (`SaveQuestionLook::Dialog`).
    #[must_use]
    pub(super) fn no_first_focus(mut self) -> Self {
        self.no_first_focus = true;
        self
    }

    /// The prompt is an alert: its node has the alert-dialog role and the message (including any tone) as its
    /// description.
    #[must_use]
    pub(super) fn alert(mut self) -> Self {
        self.alert = true;
        self
    }

    /// The answers, one footer button each.
    #[must_use]
    pub fn answers(mut self, answers: impl IntoIterator<Item = FooterButton>) -> Self {
        self.answers = answers.into_iter().collect();
        self
    }

    /// A line under the message in the colour of `tone`, with the tone's icon.
    #[must_use]
    pub fn tone(mut self, tone: Tone, text: impl Into<Label>) -> Self {
        self.extras.tone = Some((tone, text.into()));
        self
    }

    /// A muted note after the paragraphs: secondary text.
    #[must_use]
    pub fn note(mut self, text: impl Into<Label>) -> Self {
        self.extras.note = Some(text.into());
        self
    }

    /// A paragraph after the message, a label of its own.
    #[must_use]
    pub fn paragraph(mut self, text: impl Into<Label>) -> Self {
        self.extras.paragraphs.push(text.into());
        self
    }

    /// Lines under the message, one text each (a file's warnings).
    #[must_use]
    pub fn lines(mut self, lines: impl IntoIterator<Item = Label>) -> Self {
        self.extras.lines = lines.into_iter().collect();
        self
    }

    /// A collapsible section under the message; `label` names its header ("Details").
    #[must_use]
    pub fn details(mut self, label: impl Into<Label>, text: impl Into<Label>) -> Self {
        self.extras.details = Some((label.into(), text.into()));
        self
    }

    /// The caller's content under the message and the extras: a "Don't show again" check box.
    #[must_use]
    pub fn extras(mut self, body: impl FnMut(&mut Ui) + 'a) -> Self {
        self.extras.below = Some(Box::new(body));
        self
    }

    /// Shows the prompt.
    pub fn show(self, ui: &mut Ui) -> PromptOutput {
        if Env::of(ui).get::<PromptLook>() != PromptLook::Message {
            return self.show_as(ui, false);
        }
        crate::runtime::env::with_env(
            ui,
            |overrides| {
                overrides.values.set(super::DialogTitleAlign::Start);
                // A message box has no title bar: its title heads it over the rule.
                overrides.values.set(super::DialogHeaderLook::Ruled);
                // Its answers stand in the platform's order, round-ended: the accent one solid, the others outlined.
                overrides.values.set(crate::sections::DialogFooterLook::Platform);
                overrides.values.set(crate::sections::DialogButtonLook::Pill);
            },
            |ui| self.show_as(ui, true),
        )
    }

    /// Shows the prompt in `ui`, the scope that its dialog takes its id in, with the message box's look or not.
    fn show_as(self, ui: &mut Ui, message_look: bool) -> PromptOutput {
        let Prompt {
            title,
            message,
            answers,
            extras,
            icon,
            mut open,
            escape,
            close_on_escape,
            show_close_button,
            alert,
            dismiss,
            automation_key,
            layer_role,
            no_default,
            no_first_focus,
            box_width,
        } = self;
        let escape_at = escape_answer(&answers, escape);
        let enter_at = if no_default { None } else { default_answer(&answers) };
        // The platform's own alert, where the app's file service shows one and it can carry the prompt; drawn below
        // everywhere else, and always for a job's progress window. The alert always closes on Escape and by its window,
        // and gives an answer either way: a prompt that says otherwise hands it no Escape answer, and is drawn.
        let alert_escape_at = escape_at.filter(|_| close_on_escape && show_close_button && !dismiss);
        let bound = open.as_mut().and_then(|open| open.reborrow().get()).map(|open| open == Mixed::Same(true));
        let mut dialog = Dialog::prompt(title.clone());
        let id = dialog.next_id(ui);
        if layer_role != LayerRole::Progress
            && let Some(output) = native_alert(ui, id, (&title, &message), &answers, &extras, (alert_escape_at, enter_at), bound)
        {
            if let Some(open) = open.as_mut().filter(|_| output.closed.is_some()) {
                let _ = open.reborrow().apply(&EditEvent::set(Mixed::Same(true), false, Arc::from(""), None));
            }
            // The dialog shows closed behind the alert, so that the next one shown here keeps an id of its own.
            let mut shut = false;
            dialog.opened(Bind::bound(&mut shut)).show(ui, |_, _| {});
            return output;
        }
        // A prompt with no default by design focuses Cancel, and its footer keeps Enter from every button.
        let cancel_at = answers.iter().position(|answer| answer.role() == DialogRole::Cancel).filter(|_| no_default);
        let answers: Vec<FooterButton> =
            answers.into_iter().enumerate().map(|(at, answer)| if cancel_at == Some(at) { answer.focus_without_enter() } else { answer }).collect();
        // With no available default answer (none, or a blocked one) focus stays off the buttons: landing on the first
        // other one would let Enter answer with it (Discard under a blocked Recover, Cancel in a job window).
        // A prompt asked to focus nothing first keeps Cancel holding Enter, but lands the focus on no button.
        let initial = if (enter_at.is_some() || cancel_at.is_some()) && !no_first_focus { Initial::Default } else { Initial::Keep };
        dialog = dialog
            .buttons(answers)
            .initial_focus(initial)
            .close_on_enter(enter_at.is_some())
            .closable(show_close_button)
            .overlay(|overlay| overlay.role(layer_role));
        if let Some(key) = automation_key {
            dialog = dialog.automation_key(key);
        }
        if alert {
            let env = Env::of(ui);
            let view = env.view();
            let message_str = view.resolve(&message);
            let description = match &extras.tone {
                Some((_, tone_label)) => {
                    let tone_str = view.resolve(tone_label);
                    let tone = tone_str.as_str().trim();
                    let msg = message_str.as_str().trim();
                    if tone.is_empty() {
                        msg.to_owned()
                    } else if msg.is_empty() {
                        tone.to_owned()
                    } else if msg.ends_with(['.', '!', '?']) {
                        format!("{msg} {tone}")
                    } else {
                        format!("{msg}. {tone}")
                    }
                }
                None => message_str.as_str().to_owned(),
            };
            dialog = dialog.alert().description(description);
        }
        if let Some(open) = open {
            dialog = dialog.opened(open);
        }
        let gap = if message_look {
            // A message box: its sentences keep to the message line, not the form dialogs' paragraph line. It stands off
            // its content by the message margins (`Pad::Message`) and reads in the message box's set: its own title,
            // text and answer sizes (production FilmCraft's 18 px title, 13.5 px text and 30 px buttons, 28 by 24 margins).
            dialog = dialog.message_margins().message_line().theme(crate::runtime::env::ThemeScope::new().message_box(true));
            Gap::Section
        } else {
            // The dialog look keeps a stack's own gap between its parts.
            Gap::Row
        };
        if let Some(width) = box_width {
            dialog = dialog.least_width(width);
        }
        if !close_on_escape {
            dialog = dialog.ignore_escape();
        }
        let mut extras = extras;
        let shown = dialog.show(ui, |ui, _| {
            // The message and each paragraph stand a row apart, or a paragraph apart in a message box.
            Stack::new().gap(gap).show(ui, |ui, _| {
                match &icon {
                    Some(icon) => {
                        Row::new().show(ui, |ui, _| {
                            Icon::new(IconSpec::svg(icon.clone())).tone(Tone::Accent).show(ui);
                            Text::new(message.clone()).show(ui);
                        });
                    }
                    None => {
                        Text::new(message.clone()).show(ui);
                    }
                }
                if !extras.is_empty() {
                    extras.show(ui);
                }
            });
        });
        let DialogOutput { response, closed, picked } = shown.output;
        if closed.is_some() && bound.is_some() {
            // This opening is over: the next question shown here asks the platform's alert.
            native_state(ui.ctx(), id, |state| state.drawn = false);
        }
        let picked = picked.or(match closed {
            Some(CloseReason::Enter) => enter_at,
            Some(_) if dismiss => None,
            Some(_) => escape_at,
            None => None,
        });
        PromptOutput { response, closed, picked }
    }
}
