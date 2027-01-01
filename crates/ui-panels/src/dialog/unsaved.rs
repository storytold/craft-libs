//! `UnsavedChangesDialog` (24.4): the Save, Don't Save and Cancel question for one document, a configuration of
//! `Prompt`.

use super::held::{HeldAnswer, HeldOk, HoldsOk};
use super::host::{DialogResult, FieldRefusal, StackDialog};
use super::prompt::{Prompt, PromptLook, Reply, apply_to_all, buttons};
use super::stack::{DialogId, DialogStack, dialog_id};
use super::words::DialogWords;
use crate::contract::{Bind, NoValue, Outcome};
use crate::runtime::env::{Env, Label};
use crate::runtime::overlay::CloseReason;
use crate::runtime::words::CommonWords;
use crate::sections::DialogRole;
use craft_keymap::{Chord, Key, Mods};
use craft_quit::{CloseAnswer, CloseScope};
use craft_theme::variant::Tone;
use egui::{Context, Response, Ui};
use serde_json::{Value, json};

/// How the unsaved-changes question looks. An app sets it once at its root (`RootEnv::values`); the default is the
/// app's prompt look.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, crate::runtime::env::EnvValue, crate::contract::MemoProps)]
#[env(style)]
#[non_exhaustive]
pub enum SaveQuestionLook {
    /// As the app's other prompts ([`PromptLook`]).
    #[default]
    Prompt,
    /// As one of the app's form dialogs ([`PromptLook::Dialog`]: their title alignment, frame margin and line
    /// spacing), where its other prompts are message boxes apart from them. FilmCraft's, whose save question was one
    /// of its dialogs, which opened with no button focused. The revert question keeps the prompt look.
    Dialog,
}

/// How the revert question shows its Revert answer. An app sets it once at its root (`RootEnv::values`); the default
/// is the danger look. Under either look Enter answers nothing and Escape answers Cancel: only a click, Revert's
/// letter or Space on Revert reverts.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, crate::runtime::env::EnvValue, crate::contract::MemoProps)]
#[env(style)]
#[non_exhaustive]
pub enum RevertAnswerLook {
    /// Revert in the danger look, with the focus first on Cancel.
    #[default]
    Danger,
    /// Revert as the question's accented answer beside a plain Cancel, with no button focused first: the look of the
    /// app's other confirmations. FilmCraft's, whose revert question was its plain No and accented Yes.
    Accent,
}

/// The answer for one document, with whether it applies to the rest.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct UnsavedAnswer {
    /// The button the user pressed.
    pub answer: CloseAnswer,
    /// The "Apply to All" box was ticked: the app calls `CloseGuard::answer_all`.
    pub apply_to_all: bool,
}

/// What the unsaved-changes question reports: its response, how it closed and the answer given.
#[derive(Debug)]
#[non_exhaustive]
pub struct UnsavedChangesOutput {
    /// The dialog's response.
    pub response: Response,
    /// How the dialog closed in this pass; `None` while it stays open.
    pub closed: Option<CloseReason>,
    /// The answer given in this pass, Cancel included; `None` while the dialog stays open.
    pub answer: Option<UnsavedAnswer>,
}

impl Outcome for UnsavedChangesOutput {
    type Value = NoValue;

    fn response(&self) -> &Response {
        &self.response
    }
}

/// The question for one modified document: a prompt titled "Unsaved changes" with the document's name in the
/// message, Save (the accepting answer), Don't Save and Cancel, and, while the guard has more documents or the app
/// closes several, an "Apply to All" check box. Save has the focus first and Enter answers it, Escape answers Cancel,
/// and Cmd+D (Ctrl+D off macOS) answers Don't Save; Don't Save is never the default.
///
/// Reverting asks Cancel and Revert, Revert in the danger look; Revert answers `CloseAnswer::DontSave`. Cancel has the
/// focus first, so Space answers Cancel, Escape answers Cancel, and Enter answers nothing whatever has the focus: only a
/// click, Revert's letter or Space on Revert reverts. [`RevertAnswerLook::Accent`] shows Revert accented and focuses no
/// button first; the keys stay the same.
///
/// The buttons' words, order and keys are the same on every platform and in every app, and cannot be restyled. The
/// buttons stand Don't Save, Cancel, Save from the start edge (Cancel, Revert when reverting) on Windows, macOS and
/// Linux alike, while other Craft dialogs follow the platform's order. Only the app's `title` and `message`, the save
/// failure (`reason`), a blocked Save (`save_blocked`), the documents still to ask about (`remaining`) and whether
/// the command closes several (`closes_several`) change what it shows.
///
/// The node has the alert-dialog role (`Role::ALERT_DIALOG`), described by the consequence message and any save
/// failure reason.
///
/// The open state is the `opened` binding; without one the question is open whenever it is shown, so a question shown
/// after an answer asks afresh. `answer` is `Some` the pass the question is answered, Cancel included (the guard needs
/// it). On the dialog host it is a [`HostedUnsavedChangesDialog`].
#[derive(crate::contract::Pattern, crate::contract::Props)]
pub struct UnsavedChangesDialog<'a> {
    question: Question,
    /// Binds the open state to `open`.
    #[prop(name = "opened")]
    open: Option<Bind<'a, bool>>,
}

/// An [`UnsavedChangesDialog`] on the [`DialogHost`](super::DialogHost). The result is `Ok(UnsavedAnswer)` for every
/// answer, Cancel included, and `DialogResult::Cancel` only when the host closed the dialog from outside.
///
/// Opened with [`held_ok`](HoldsOk::held_ok), the accepting answer (Save, or Revert when reverting) files itself for
/// the app, which saves and answers it with [`answer_ok`](HoldsOk::answer_ok); meanwhile the question stays open with
/// its answers and its "Apply to All" box disabled. Don't Save and Cancel answer at once, and Escape and the close
/// action answer Cancel even while the answers are disabled, so the user can always leave the question.
///
/// ```ignore
/// host.open(HostedUnsavedChangesDialog::new(UnsavedChangesDialog::new(CloseScope::Close, "poster.psd")));
/// ```
pub struct HostedUnsavedChangesDialog {
    question: Question,
    open: bool,
    /// Whether the accepting reply files its answer for the app instead of closing the dialog.
    hold_ok: bool,
    /// The answer a held reply filed, and where the app's judgement of it stands.
    held: HeldAnswer<UnsavedAnswer>,
    /// The app runs a save the dialog did not start: every reply is disabled.
    busy: bool,
}

impl HostedUnsavedChangesDialog {
    /// `dialog` on the host; its own `opened` binding is not used.
    pub fn new(dialog: UnsavedChangesDialog<'_>) -> Self {
        HostedUnsavedChangesDialog { question: dialog.question, open: true, hold_ok: false, held: HeldAnswer::new(), busy: false }
    }

    /// Takes back the held reply without a reason: the save was cancelled, refused or superseded, and every reply is
    /// enabled again.
    pub fn withdraw_ok(&mut self) {
        self.held.withdraw();
    }

    /// While `on`, disables every reply because the app runs a save the dialog did not start; `false` enables them
    /// again. Escape and the close action still answer Cancel.
    pub fn hold(&mut self, on: bool) {
        self.busy = on;
    }

    /// Whether the replies wait: a held answer waits for the app, or the app runs a save of its own.
    fn waiting(&self) -> bool {
        self.held.is_waiting() || self.busy
    }
}

impl HoldsOk for HostedUnsavedChangesDialog {
    type Answer = UnsavedAnswer;

    /// The dialog with its accepting reply held: it files its answer, and the question stays open with its replies
    /// disabled until the app answers.
    fn held_ok(mut self) -> Self {
        self.hold_ok = true;
        self
    }

    fn take_ok(&mut self) -> Option<UnsavedAnswer> {
        self.held.take()
    }

    /// `Err(reason)` shows the reason with the replies enabled again.
    fn answer_ok(&mut self, answer: Result<(), Label>) {
        self.held.answer(answer);
    }
}

/// What an unsaved-changes question asks, without its open state.
struct Question {
    id: DialogId,
    scope: CloseScope,
    name: String,
    remaining: usize,
    /// The app closes several documents, so the last question offers "Apply to All" too.
    closes_several: bool,
    apply_to_all: bool,
    /// What a programmatic OK answers; the accepting answer's when `None`.
    chosen: Option<CloseAnswer>,
    /// Why the last save failed, shown under the message.
    reason: Option<String>,
    /// The app's title, replacing "Unsaved changes" (FilmCraft's "Save Project").
    title: Option<Label>,
    /// The app's question, replacing the catalog's (the document's name is the app's to put in).
    message: Option<Label>,
    save_blocked: Option<Label>,
    automation_key: Option<std::sync::Arc<str>>,
    /// The least width of the question's content in place of its look's (`Prompt::box_width`).
    box_width: Option<crate::contract::LeastWidth>,
}

impl UnsavedChangesDialog<'_> {
    /// The question for the document `document_name`, closing under `scope`; the guard asks about one document.
    pub fn new(scope: CloseScope, document_name: impl Into<String>) -> Self {
        let question = Question {
            id: dialog_id("unsaved-changes"),
            scope,
            name: document_name.into(),
            remaining: 1,
            closes_several: false,
            apply_to_all: false,
            chosen: None,
            reason: None,
            title: None,
            message: None,
            save_blocked: None,
            automation_key: None,
            box_width: None,
        };
        Self { question, open: None }
    }

    /// Names the dialog for automation.
    #[must_use]
    pub fn automation_key(mut self, key: impl Into<std::sync::Arc<str>>) -> Self {
        self.question.automation_key = Some(key.into());
        self
    }

    /// Replaces the title ("Unsaved changes") with the app's own, as FilmCraft's "Save Project". The buttons' words,
    /// order and keys stay the same in every app.
    #[must_use]
    pub fn title(mut self, title: impl Into<Label>) -> Self {
        self.question.title = Some(title.into());
        self
    }

    /// Keeps the question's content at least `width` wide in place of its look's least: a question an app keeps at the
    /// width its old interface gave it (FilmCraft's Save Project, 360 points across).
    #[must_use]
    pub fn box_width(mut self, width: crate::contract::LeastWidth) -> Self {
        self.question.box_width = Some(width);
        self
    }

    /// Replaces the question with the app's own words (the document's name is the app's to put in).
    #[must_use]
    pub fn message(mut self, message: impl Into<Label>) -> Self {
        self.question.message = Some(message.into());
        self
    }

    /// Disables Save with `reason` as its tooltip; while blocked no Save answer comes, `set_json_field("choice",
    /// "save")` refuses it and `json_fields` lists `saveBlocked`.
    #[must_use]
    pub fn save_blocked(mut self, reason: Option<Label>) -> Self {
        self.set_save_blocked(reason);
        self
    }

    /// Sets or clears the reason Save is blocked, as [`save_blocked`](Self::save_blocked) does.
    pub fn set_save_blocked(&mut self, reason: Option<Label>) {
        self.question.save_blocked = reason;
    }

    /// Shows why the last save failed, in the bad tone under the message.
    #[must_use]
    pub fn reason(mut self, reason: impl Into<String>) -> Self {
        self.question.reason = Some(reason.into());
        self
    }

    /// How many documents the guard still asks about, this one included; above one the "Apply to All" box shows.
    /// [`closes_several`](Self::closes_several) shows it for the last one too.
    #[must_use]
    pub fn remaining(mut self, remaining: usize) -> Self {
        self.question.remaining = remaining;
        self
    }

    /// While `on`, the "Apply to All" box shows also when this is the last document to ask about: the command closes
    /// several documents, and the others are unchanged or already answered. A revert never shows the box.
    #[must_use]
    pub fn closes_several(mut self, on: bool) -> Self {
        self.question.closes_several = on;
        self
    }

    /// Shows the question; `answer` is `Some` the pass a button, Enter, Escape or the close action answers. Without an
    /// `opened` binding it is open in every pass it is shown.
    pub fn show(mut self, ui: &mut Ui) -> UnsavedChangesOutput {
        match self.open.take() {
            Some(open) => self.question.present(ui, false, false, None, Some(open)),
            None => {
                // Open while the app shows it: a slot of its own would stay closed after an answer, and the next
                // question under the same id would not open.
                let mut open = true;
                self.question.present(ui, false, false, None, Some(Bind::bound(&mut open)))
            }
        }
    }
}

impl HostedUnsavedChangesDialog {
    /// The answer a host-side `confirm` gives, as pressing that button would; until set, Save, or Revert when reverting
    /// (a programmatic OK may revert though the user's Enter does not). An answer the question has no button for (Save
    /// while reverting) gives none.
    pub fn set_answer(&mut self, answer: CloseAnswer) {
        self.question.chosen = Some(answer);
    }

    /// Sets or clears the reason Save is blocked, as [`UnsavedChangesDialog::save_blocked`] does.
    pub fn set_save_blocked(&mut self, reason: Option<Label>) {
        self.question.save_blocked = reason;
    }
}

impl Question {
    /// The accepting answer: Save, or Don't Save (Revert) when reverting. A held dialog holds this one.
    fn accepting(&self) -> CloseAnswer {
        if self.scope == CloseScope::Revert { CloseAnswer::DontSave } else { CloseAnswer::Save }
    }

    /// What a programmatic OK answers.
    fn chosen(&self) -> CloseAnswer {
        self.chosen.unwrap_or(self.accepting())
    }

    /// Whether the "Apply to All" box shows: the guard has more documents or the command closes
    /// several, and the question is not a revert.
    fn offers_apply_to_all(&self) -> bool {
        (self.remaining > 1 || self.closes_several) && self.scope != CloseScope::Revert
    }

    /// Whether Save stands blocked, so no Save answer comes.
    fn blocks(&self, answer: CloseAnswer) -> bool {
        answer == CloseAnswer::Save && self.save_blocked.is_some()
    }

    /// The answers in the order they are given: what each means and how it is asked, in the same words on every
    /// platform; the footer stands them at their places (`place`). Cmd+D (Ctrl+D off macOS) also answers Don't Save;
    /// Revert, a destructive answer, has no such chord.
    fn replies(&self, words: &DialogWords, cancel: Label, revert_look: RevertAnswerLook) -> Vec<(CloseAnswer, Reply)> {
        let revert_role = match revert_look {
            RevertAnswerLook::Danger => DialogRole::Destructive,
            RevertAnswerLook::Accent => DialogRole::Accept,
        };
        self.offered()
            .iter()
            .map(|&answer| {
                let reply = match answer {
                    CloseAnswer::Save => {
                        Reply::new(words.unsaved_save.clone(), DialogRole::Accept).enabled(self.save_blocked.is_none(), self.save_blocked.clone())
                    }
                    CloseAnswer::DontSave if self.scope == CloseScope::Revert => Reply::new(words.unsaved_revert.clone(), revert_role),
                    CloseAnswer::DontSave => Reply::new(words.unsaved_dont_save.clone(), DialogRole::Alternate).chord(Chord::new(Mods::CMD, Key::D)),
                    CloseAnswer::Cancel => Reply::new(cancel.clone(), DialogRole::Cancel),
                };
                (answer, reply)
            })
            .collect()
    }

    /// Where `answer` stands in the row, from the start edge, on every OS: Don't Save, Cancel, Save; reverting, Cancel,
    /// Revert.
    fn place(&self, answer: CloseAnswer) -> u8 {
        match (self.scope, answer) {
            (CloseScope::Revert, CloseAnswer::Cancel) => 0,
            (CloseScope::Revert, _) => 1,
            (_, CloseAnswer::DontSave) => 0,
            (_, CloseAnswer::Cancel) => 1,
            (_, CloseAnswer::Save) => 2,
        }
    }

    /// The answers the question has buttons for, in the order given to the footer: reverting has no Save.
    fn offered(&self) -> &'static [CloseAnswer] {
        if self.scope == CloseScope::Revert {
            &[CloseAnswer::DontSave, CloseAnswer::Cancel]
        } else {
            &[CloseAnswer::Save, CloseAnswer::DontSave, CloseAnswer::Cancel]
        }
    }

    fn answer(&self, answer: CloseAnswer) -> UnsavedAnswer {
        UnsavedAnswer { answer, apply_to_all: self.apply_to_all && self.offers_apply_to_all() }
    }

    /// Shows the question with the open state `open`, else the prompt's own; `hosted` holds the "Apply to All" box in
    /// the question's own field, else in memory. While `waiting`, every answer and the box are disabled, so Enter, the
    /// letters and the chords answer nothing; Escape and the close action still answer Cancel. `refusal`, the app's
    /// reason for refusing a held answer, takes the place of the save failure under the message.
    fn present<'p>(
        &'p mut self,
        ui: &mut Ui,
        hosted: bool,
        waiting: bool,
        refusal: Option<Label>,
        open: Option<Bind<'p, bool>>,
    ) -> UnsavedChangesOutput {
        let env = Env::of(ui);
        let (words, common) = (env.words::<DialogWords>(), env.words::<CommonWords>());
        let template = match self.scope {
            CloseScope::Close => &words.unsaved_closing,
            CloseScope::Quit => &words.unsaved_quitting,
            CloseScope::Revert => &words.unsaved_reverting,
        };
        let message = template.fill(&[("name", self.name.as_str())]);
        let revert_look = env.get::<RevertAnswerLook>();
        let replies = self.replies(&words, common.cancel.clone(), revert_look);
        let answers: Vec<CloseAnswer> = replies.iter().map(|(answer, _)| *answer).collect();
        // While the replies wait every one is disabled; otherwise each keeps its own state (a blocked Save).
        let replies: Vec<Reply> = replies.into_iter().map(|(_, reply)| if waiting { reply.enabled(false, None) } else { reply }).collect();
        let title = self.title.clone().unwrap_or_else(|| words.unsaved_title.clone());
        let message = self.message.clone().unwrap_or_else(|| Label::from(message));
        // Each button stands at its fixed place and is keyed under the prompt's key by its answer (`<key>.save`,
        // `.dontSave`, `.cancel`).
        let placed =
            buttons(&env, replies).into_iter().zip(&answers).map(|(button, &answer)| button.fixed_place(self.place(answer)).key(answer_name(answer)));
        let mut prompt = Prompt::new(title, message).alert().answers(placed);
        if self.scope == CloseScope::Revert {
            prompt = prompt.no_default();
            if revert_look == RevertAnswerLook::Accent {
                prompt = prompt.no_first_focus();
            }
        }
        if let Some(key) = &self.automation_key {
            prompt = prompt.automation_key(key.clone());
        }
        if let Some(width) = self.box_width {
            prompt = prompt.box_width(width);
        }
        if let Some(reason) = refusal.or_else(|| self.reason.clone().map(Label::from)) {
            prompt = prompt.tone(Tone::Bad, reason);
        }
        let mut ticked = hosted && self.apply_to_all;
        if self.offers_apply_to_all() {
            prompt = apply_to_all(prompt, words.unsaved_apply_to_all.clone(), hosted.then_some(&mut self.apply_to_all), &mut ticked, !waiting);
        }
        if let Some(open) = open {
            prompt = prompt.opened(open);
        }
        // The revert question is no save question: it keeps the prompt look under either.
        let look = if self.scope == CloseScope::Revert { SaveQuestionLook::Prompt } else { Env::of(ui).get::<SaveQuestionLook>() };
        if look == SaveQuestionLook::Dialog {
            // As the app's form dialogs open: no button focused, while Enter still answers Save.
            prompt = prompt.no_first_focus();
        }
        let shown = match look {
            SaveQuestionLook::Prompt => prompt.show(ui),
            SaveQuestionLook::Dialog => crate::runtime::env::with_env(
                ui,
                |overrides| {
                    overrides.values.set(PromptLook::Dialog);
                },
                |ui| prompt.show(ui),
            ),
        };
        let answer =
            shown.picked.and_then(|at| answers.get(at)).map(|&answer| UnsavedAnswer { answer, apply_to_all: ticked && self.offers_apply_to_all() });
        UnsavedChangesOutput { response: shown.response, closed: shown.closed, answer }
    }
}

impl StackDialog for HostedUnsavedChangesDialog {
    type Result = UnsavedAnswer;

    fn id(&self) -> DialogId {
        self.question.id
    }

    /// The automation key the app gave the question (`quit`), so the host lists and keeps its result under it.
    fn key(&self) -> Option<&str> {
        self.question.automation_key.as_deref()
    }

    fn show(&mut self, ui: &mut Ui, _: &DialogStack) -> Option<DialogResult<UnsavedAnswer>> {
        if self.held.is_accepted() {
            return self.held.finish().map(DialogResult::Ok);
        }
        let waiting = self.waiting();
        let refusal = self.held.refusal().map(|(reason, _)| reason.clone());
        let answer = self.question.present(ui, true, waiting, refusal, Some(Bind::bound(&mut self.open))).answer?;
        if self.hold_ok && answer.answer == self.question.accepting() {
            self.held.file(answer);
            // The prompt wrote its open state closed as it answered; a held answer keeps the question open.
            self.open = true;
            return None;
        }
        Some(DialogResult::Ok(answer))
    }

    fn held_state(&self) -> Option<HeldOk> {
        self.held.state()
    }

    /// The answer set with `set_answer`; the accepting answer's (Save, or Don't Save when reverting) unless set.
    /// None for an answer the question has no button for, and while the replies wait. A held dialog files the
    /// accepting answer for the app and returns `None`; once the app accepted it, it returns that answer.
    fn confirm(&mut self, _: &Context) -> Option<UnsavedAnswer> {
        if self.held.is_accepted() {
            return self.held.finish();
        }
        if self.waiting() {
            return None;
        }
        let question = &self.question;
        let chosen = question.chosen();
        if !question.offered().contains(&chosen) || question.blocks(chosen) {
            return None;
        }
        let answer = question.answer(chosen);
        if self.hold_ok && chosen == question.accepting() {
            self.held.file(answer);
            return None;
        }
        Some(answer)
    }

    /// `choice` (`save`, `dontSave` or `cancel`), the answer a programmatic OK gives, and `applyToAll` while the
    /// box shows.
    fn json_fields(&self) -> Option<Value> {
        let question = &self.question;
        let mut fields = json!({ "choice": answer_name(question.chosen()) });
        if question.offers_apply_to_all() {
            fields["applyToAll"] = Value::Bool(question.apply_to_all);
        }
        if let Some(reason) = &question.reason {
            fields["reason"] = Value::String(reason.clone());
        }
        if let Some(reason) = &question.save_blocked {
            fields["saveBlocked"] = Value::String(reason.as_str().to_owned());
        }
        Some(fields)
    }

    fn set_json_field(&mut self, _: &Context, field: &str, value: Value) -> Result<(), String> {
        // While a held answer or a busy app waits, every answer and the box are disabled, as `confirm` refuses: the
        // choice filed stays the one `json_fields` reports.
        if self.waiting() && matches!(field, "choice" | "applyToAll") {
            return Err(FieldRefusal::Inactive.message(field));
        }
        match field {
            "choice" => {
                let answer = self.question.offered().iter().copied().find(|answer| value.as_str() == Some(answer_name(*answer)));
                let Some(answer) = answer else { return Err(FieldRefusal::Rejects(&value).message(field)) };
                if self.question.blocks(answer) {
                    return Err(FieldRefusal::Rejects(&value).message(field));
                }
                self.set_answer(answer);
            }
            "applyToAll" if self.question.offers_apply_to_all() => match value.as_bool() {
                Some(on) => self.question.apply_to_all = on,
                None => return Err(FieldRefusal::Rejects(&value).message(field)),
            },
            _ => return Err(FieldRefusal::Unknown.message(field)),
        }
        Ok(())
    }
}

/// What automation calls `answer`.
fn answer_name(answer: CloseAnswer) -> &'static str {
    match answer {
        CloseAnswer::Save => "save",
        CloseAnswer::DontSave => "dontSave",
        CloseAnswer::Cancel => "cancel",
    }
}
