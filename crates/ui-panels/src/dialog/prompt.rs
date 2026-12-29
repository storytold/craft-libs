//! `Prompt` (24.4): a question with answers on the modal preset of `Dialog`.

use super::frame::DialogOutput;
use super::modal::Dialog;
use crate::choice::Checkbox;
use crate::contract::{Bind, Gap, NoValue, Outcome, Props as _, Show as _, ShowContainer as _};
use crate::display::{Icon, Shade, Text};
use crate::layout_components::{Row, Stack};
use crate::notices::{Notice, NoticeLayout};
use crate::primitives::IconSpec;
use crate::runtime::env::{Env, Label};
use crate::runtime::focus::Initial;
use crate::runtime::overlay::{CloseReason, LayerRole};
use crate::sections::{DialogRole, FooterButton, Section};
use craft_behavior::{IconId, Mixed};
use craft_keymap::{Chord, mnemonic};
use craft_theme::variant::Tone;
use egui::{Response, Ui};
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

/// Adds the "Apply to All" box (`label`) under `prompt`'s message. `hosted` is the dialog's own field on the dialog host;
/// without one the box keeps its state in memory. `ticked` starts at the hosted state and holds the box's state once the
/// prompt is shown. `enabled` is off while the prompt's answers wait, so the box cannot change an answer already given.
pub(super) fn apply_to_all<'a>(prompt: Prompt<'a>, label: Label, hosted: Option<&'a mut bool>, ticked: &'a mut bool, enabled: bool) -> Prompt<'a> {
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

/// A modal question with a message, optional extras and one footer button per answer. It opens centred and
/// moves by its title band. [`PromptLook`] sets its layout.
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
    /// The colour of the message icon. Defaults to the accent tone.
    #[prop]
    icon_tone: Tone,
    /// The side of the message icon in points. Defaults to the control's icon size.
    #[prop]
    icon_side: Option<f32>,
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
            icon_tone: Tone::Accent,
            icon_side: None,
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
        let Prompt {
            title,
            message,
            answers,
            extras,
            icon,
            icon_tone,
            icon_side,
            open,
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
        // A prompt with no default by design focuses Cancel, and its footer keeps Enter from every button.
        let cancel_at = answers.iter().position(|answer| answer.role() == DialogRole::Cancel).filter(|_| no_default);
        let answers: Vec<FooterButton> =
            answers.into_iter().enumerate().map(|(at, answer)| if cancel_at == Some(at) { answer.focus_without_enter() } else { answer }).collect();
        // With no available default answer (none, or a blocked one) focus stays off the buttons: landing on the first
        // other one would let Enter answer with it (Discard under a blocked Recover, Cancel in a job window).
        // A prompt asked to focus nothing first keeps Cancel holding Enter, but lands the focus on no button.
        let initial = if (enter_at.is_some() || cancel_at.is_some()) && !no_first_focus { Initial::Default } else { Initial::Keep };
        let mut dialog = Dialog::prompt(title)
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
        let message_look = Env::of(ui).get::<PromptLook>() == PromptLook::Message;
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
        let show = |ui: &mut Ui| {
            dialog.show(ui, |ui, _| {
                // The message and each paragraph stand a row apart, or a paragraph apart in a message box.
                Stack::new().gap(gap).show(ui, |ui, _| {
                    match &icon {
                        Some(icon) => {
                            Row::new().show(ui, |ui, _| {
                                let icon = Icon::new(IconSpec::svg(icon.clone())).tone(icon_tone);
                                if let Some(side) = icon_side.filter(|n| n.is_finite() && *n > 0.0) {
                                    let (_, rect) = ui.allocate_space(egui::Vec2::splat(side));
                                    icon.show_at(ui, rect);
                                    Row::new().least_height(crate::contract::LeastHeight::Points(side)).center_line().show(ui, |ui, _| {
                                        Text::new(message.clone()).show(ui);
                                    });
                                } else {
                                    icon.show(ui);
                                    Text::new(message.clone()).show(ui);
                                }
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
            })
        };
        let shown = if message_look {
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
                show,
            )
        } else {
            show(ui)
        };
        let DialogOutput { response, closed, picked } = shown.output;
        let picked = picked.or(match closed {
            Some(CloseReason::Enter) => enter_at,
            Some(_) if dismiss => None,
            Some(_) => escape_at,
            None => None,
        });
        PromptOutput { response, closed, picked }
    }
}
