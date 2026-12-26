//! `RecoveryDialog` (24.4): the offer to recover a document an earlier run autosaved and never saved, a
//! configuration of `Prompt`.

use super::host::{DialogResult, FieldRefusal, StackDialog};
use super::prompt::{Prompt, Reply, apply_to_all, buttons};
use super::stack::{DialogId, DialogStack, dialog_id};
use super::words::DialogWords;
use crate::choice::{Radio, RadioGroup};
use crate::contract::{Bind, NoValue, Outcome, Props as _, Show as _, ShowContainer as _};
use crate::display::{Shade, Text};
use crate::layout_components::Stack;
use crate::runtime::env::{Env, Label};
use crate::runtime::memory;
use crate::runtime::overlay::CloseReason;
use crate::sections::DialogRole;
use craft_i18n::AgeStyle;
use egui::{Context, Response, Ui};
use serde_json::{Value, json};
use std::time::Duration;

/// One autosaved document, as the app's recovery folder lists it.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct RecoveredDocument {
    /// The entry's key in the recovery folder; the app passes it back to recover or discard.
    pub key: String,
    /// The document's name ("poster.psd", "Untitled-2").
    pub name: String,
    /// How long before the app listed the recovery folder it was autosaved.
    pub age: Duration,
    /// Why Recover is disabled now ("Stop recording first"), the tooltip of the disabled button; `None` enables it.
    pub blocked: Option<String>,
    /// The copy is password-protected: the dialog says so, and Recover stays available (a flag apart from `blocked`).
    pub protected: bool,
    /// A line under the message, such as why the session ended.
    pub note: Option<String>,
    /// Where the copy lives, shown as the muted note.
    pub location: Option<String>,
}

impl RecoveredDocument {
    /// A document autosaved `age` ago, with Recover available.
    pub fn new(key: impl Into<String>, name: impl Into<String>, age: Duration) -> Self {
        RecoveredDocument { key: key.into(), name: name.into(), age, blocked: None, protected: false, note: None, location: None }
    }

    /// A line under the message.
    #[must_use]
    pub fn note(mut self, text: impl Into<String>) -> Self {
        self.note = Some(text.into());
        self
    }

    /// Where the copy lives, as the muted note.
    #[must_use]
    pub fn location(mut self, text: impl Into<String>) -> Self {
        self.location = Some(text.into());
        self
    }

    /// Marks the copy password-protected.
    #[must_use]
    pub fn protected(mut self) -> Self {
        self.protected = true;
        self
    }

    /// Disables Recover for `reason`.
    #[must_use]
    pub fn blocked(mut self, reason: impl Into<String>) -> Self {
        self.blocked = Some(reason.into());
        self
    }
}

/// What the user chose for one document. Closing the dialog (Escape, the close action, the session list's Not Now) is
/// `DialogResult::Cancel`: the copies stay and are offered again at the next launch.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub enum RecoveryAnswer {
    /// Open the autosaved copy as an unsaved document.
    Recover,
    /// Delete the autosaved copy.
    Discard,
}

/// The answer the recovery dialog gives: what to do with the document, and whether to do it for the documents
/// still waiting.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct RecoveryChoice {
    /// What to do with the document.
    pub answer: RecoveryAnswer,
    /// Apply the answer to every remaining document (the Apply to All box was ticked).
    pub apply_to_all: bool,
    /// The document answered, by its place in the documents given: the row chosen in the session list, else 0.
    pub document: usize,
}

/// What the recovery dialog reports: its response, how it closed and the answer given.
#[derive(Debug)]
#[non_exhaustive]
pub struct RecoveryOutput {
    /// The dialog's response.
    pub response: Response,
    /// How the dialog closed in this pass; `None` while it stays open.
    pub closed: Option<CloseReason>,
    /// Discard or Recover, the pass a button or Enter answers; `None` when the dialog stays open or was dismissed
    /// (Escape, the close action): the copy stays and is offered again at the next launch.
    pub answer: Option<RecoveryChoice>,
}

impl Outcome for RecoveryOutput {
    type Value = NoValue;

    fn response(&self) -> &Response {
        &self.response
    }
}

/// How the recovery dialog offers the documents an earlier run left.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Offer {
    /// One document at a time, with Apply to All while more wait (`RecoveryDialog::new`).
    OneByOne,
    /// Every document in one dialog: a list to choose from and a Not Now answer (`RecoveryDialog::sessions`).
    SessionList,
}

/// Recover Unsaved Work: a prompt saying when a document was autosaved, with Discard and Recover (the accepting
/// answer). Escape and the close action keep the copies for the next launch. It comes in two variants:
///
/// - One document at a time (`new`): the app enqueues the first document at `StartupStage::Recovery` and opens the
///   next after taking each answer; Apply to All shows while more wait.
/// - The session list (`sessions`), FilmCraft's: one dialog for every document, which lists them under the chosen
///   one's message when there are several, and adds Not Now, which closes it and keeps every copy. The answer names
///   the chosen row (`RecoveryChoice::document`); after a Discard the app opens the list of those left.
///
/// The answers have the automation keys `recovery.discard`, `recovery.later` (Not Now) and `recovery.recover`.
#[derive(crate::contract::Pattern)]
#[pattern(dialog)]
pub struct RecoveryDialog {
    id: DialogId,
    /// The first document offered; `more` holds the rest of the session list.
    first: RecoveredDocument,
    more: Vec<RecoveredDocument>,
    offer: Offer,
    /// The document the answer is for, by its place in the documents given.
    chosen: usize,
    choice: RecoveryAnswer,
    open: bool,
    /// The documents still waiting, this one included: the Apply to All box shows while it is above 1.
    remaining: usize,
    /// The state of the Apply to All box.
    apply_to_all: bool,
}

impl RecoveryDialog {
    /// A dialog offering to recover `document`, one document at a time.
    pub fn new(document: RecoveredDocument) -> Self {
        Self {
            id: dialog_id("recovery"),
            first: document,
            more: Vec::new(),
            offer: Offer::OneByOne,
            chosen: 0,
            choice: RecoveryAnswer::Recover,
            open: true,
            remaining: 1,
            apply_to_all: false,
        }
    }

    /// The session-list variant offering every one of `documents`, the first chosen; `None` when there are none.
    pub fn sessions(documents: impl IntoIterator<Item = RecoveredDocument>) -> Option<Self> {
        let mut documents = documents.into_iter();
        let first = documents.next()?;
        Some(Self { more: documents.collect(), offer: Offer::SessionList, ..Self::new(first) })
    }

    /// The documents still waiting, this one included; the Apply to All box shows while it is above 1. The session
    /// list shows every document instead.
    #[must_use]
    pub fn remaining(mut self, n: usize) -> Self {
        self.remaining = n;
        self
    }

    /// The document asked about, the chosen row of the session list; the app reads its key with the answer.
    pub fn document(&self) -> &RecoveredDocument {
        self.at(self.chosen)
    }
}

impl RecoveryDialog {
    /// The documents offered, in the order given.
    fn documents(&self) -> impl Iterator<Item = &RecoveredDocument> {
        std::iter::once(&self.first).chain(&self.more)
    }

    /// The document at `place`, the first one past the end.
    fn at(&self, place: usize) -> &RecoveredDocument {
        place.checked_sub(1).and_then(|at| self.more.get(at)).unwrap_or(&self.first)
    }

    /// Whether the Apply to All box shows: more documents wait after this one.
    fn offers_apply_to_all(&self) -> bool {
        self.offer == Offer::OneByOne && self.remaining > 1
    }

    /// The choice for `answer`; the box counts only while it shows.
    fn choice(&self, answer: RecoveryAnswer, ticked: bool) -> RecoveryChoice {
        RecoveryChoice { answer, apply_to_all: ticked && self.offers_apply_to_all(), document: self.chosen }
    }

    /// Shows the offer; `hosted` holds the open state, the chosen row and the Apply to All box in the dialog's own
    /// fields, else in memory.
    fn present(&mut self, ui: &mut Ui, hosted: bool) -> RecoveryOutput {
        let env = Env::of(ui);
        let words = env.words::<DialogWords>();
        // Unhosted, the chosen row is a shown slot of the dialog: it goes when the dialog stops showing.
        let chosen_memory = memory::sub(self.id, "chosen");
        if !hosted {
            self.chosen = memory::with_shown(ui.ctx(), self.id, chosen_memory, |kept: &mut Option<usize>| *kept).unwrap_or(self.chosen);
        }
        self.chosen = self.chosen.min(self.more.len());
        let document = self.at(self.chosen).clone();
        let age = env.relative_age(document.age.as_secs(), AgeStyle::Long);
        let message = words.recovery_message.fill(&[("name", document.name.as_str()), ("age", age.as_str())]);
        let reason = document.blocked.clone().map(|reason| Label::from_cow(reason.into()));
        let mut replies = vec![Reply::plain(words.recovery_discard.clone(), DialogRole::Alternate)];
        if self.offer == Offer::SessionList {
            replies.push(Reply::plain(words.recovery_later.clone(), DialogRole::Cancel));
        }
        replies.push(Reply::plain(words.recovery_recover.clone(), DialogRole::Accept).enabled(reason.is_none(), reason));
        let recover_at = replies.len() - 1;
        let answers = buttons(&env, replies)
            .into_iter()
            .enumerate()
            .map(|(at, button)| {
                button.key(match at {
                    0 => "discard",
                    at if at == recover_at => "recover",
                    _ => "later",
                })
            })
            .collect::<Vec<_>>();
        let mut prompt = Prompt::new(words.recovery_title.clone(), message).answers(answers).automation_key("recovery").dismissable();
        if document.protected {
            prompt = prompt.paragraph(words.recovery_protected.clone());
        }
        if let Some(note) = &document.note {
            prompt = prompt.paragraph(note.clone());
        }
        if let Some(location) = &document.location {
            prompt = prompt.note(location.clone());
        }
        let mut picked = self.chosen;
        let mut ticked = hosted && self.apply_to_all;
        if self.offer == Offer::SessionList {
            if !self.more.is_empty() {
                let rows: Vec<String> = self
                    .documents()
                    .map(|row| {
                        let age = env.relative_age(row.age.as_secs(), AgeStyle::Long);
                        words.recovery_session.fill(&[("name", row.name.as_str()), ("age", age.as_str())])
                    })
                    .collect();
                let n = u64::try_from(rows.len()).unwrap_or(u64::MAX);
                let heading = words.recovery_sessions.text(n, &env.format().integer(n));
                prompt = session_list(prompt, heading, rows, &mut picked);
            }
        } else {
            prompt =
                apply_to_all(prompt, words.unsaved_apply_to_all.clone(), self.remaining, hosted.then_some(&mut self.apply_to_all), &mut ticked, true);
        }
        if hosted {
            prompt = prompt.opened(Bind::bound(&mut self.open));
        }
        let shown = prompt.show(ui);
        // A row picked this pass shows its message from the next, which the pick requests.
        self.chosen = picked;
        if !hosted {
            memory::with_shown(ui.ctx(), self.id, chosen_memory, |kept: &mut Option<usize>| *kept = Some(picked));
        }
        let answer = shown.picked.and_then(|at| match at {
            0 => Some(RecoveryAnswer::Discard),
            at if at == recover_at => Some(RecoveryAnswer::Recover),
            _ => None,
        });
        let answer = answer.map(|answer| self.choice(answer, ticked));
        RecoveryOutput { response: shown.response, closed: shown.closed, answer }
    }

    /// Shows the offer; `answer` is `Some` the pass Discard or Recover answers, and `closed` without an answer means
    /// the dialog was dismissed.
    pub fn show(mut self, ui: &mut Ui) -> RecoveryOutput {
        self.present(ui, false)
    }
}

/// Adds the session list under `prompt`'s message: `heading`, then one radio per row of `rows` over `picked`, the
/// chosen row's place, which a pick this pass changes.
fn session_list<'a>(prompt: Prompt<'a>, heading: String, rows: Vec<String>, picked: &'a mut usize) -> Prompt<'a> {
    let chosen = *picked;
    prompt.extras(move |ui| {
        Stack::new().id_salt("sessions").show(ui, |ui, _| {
            Text::new(heading.clone()).shade(Shade::Muted).show(ui);
            let group = RadioGroup::new(heading.clone(), Bind::given(chosen)).show(ui, |ui, _| {
                Stack::new().show(ui, |ui, _| {
                    for (place, row) in rows.iter().enumerate() {
                        Radio::new(place).label(row.clone()).show(ui);
                    }
                });
            });
            if let Some(place) = group.output.value().copied() {
                *picked = place;
            }
        });
    })
}

impl StackDialog for RecoveryDialog {
    type Result = RecoveryChoice;

    fn id(&self) -> DialogId {
        self.id
    }

    /// `recovery`, the key its id is made from, so a host can give it values of its own (`DialogHost::key_env`). It
    /// answers no command: its [`key`](StackDialog::key) stays `None`, so the control channel lists it with key null.
    fn look_key(&self) -> Option<&str> {
        Some("recovery")
    }

    fn show(&mut self, ui: &mut Ui, _: &DialogStack) -> Option<DialogResult<RecoveryChoice>> {
        let shown = self.present(ui, true);
        shown.closed?;
        Some(shown.answer.map_or(DialogResult::Cancel, DialogResult::Ok))
    }

    /// The chosen answer, Recover by default; `None` for Recover while recovery is blocked.
    fn confirm(&mut self, _: &Context) -> Option<RecoveryChoice> {
        (self.choice != RecoveryAnswer::Recover || self.document().blocked.is_none()).then(|| self.choice(self.choice, self.apply_to_all))
    }

    /// `choice`, the answer OK gives, and in the session list `document`, the chosen row's key.
    fn json_fields(&self) -> Option<Value> {
        let mut fields = json!({ "choice": self.choice });
        if self.offers_apply_to_all() {
            fields["applyToAll"] = Value::Bool(self.apply_to_all);
        }
        if self.offer == Offer::SessionList {
            fields["document"] = Value::String(self.document().key.clone());
        }
        Some(fields)
    }

    /// `choice` takes `recover` (not while recovery is blocked) or `discard`; in the session list `document` takes the
    /// key of a listed document.
    fn set_json_field(&mut self, _: &Context, field: &str, value: Value) -> Result<(), String> {
        if field == "applyToAll" && self.offers_apply_to_all() {
            self.apply_to_all = value.as_bool().ok_or_else(|| FieldRefusal::Rejects(&value).message(field))?;
            return Ok(());
        }
        if field == "document" && self.offer == Offer::SessionList {
            let place = value.as_str().and_then(|key| self.documents().position(|document| document.key == key));
            self.chosen = place.ok_or_else(|| FieldRefusal::Rejects(&value).message(field))?;
            return Ok(());
        }
        if field != "choice" {
            return Err(FieldRefusal::Unknown.message(field));
        }
        match serde_json::from_value::<RecoveryAnswer>(value.clone()) {
            Ok(choice) if choice != RecoveryAnswer::Recover || self.document().blocked.is_none() => {
                self.choice = choice;
                Ok(())
            }
            _ => Err(FieldRefusal::Rejects(&value).message(field)),
        }
    }

    /// Sets the fields in turn, each over what the ones before it left. A refusal puts back the choice, the chosen
    /// document and the Apply to All box as they were before the first: `choice` refuses `recover` while the document
    /// the list chose cannot be recovered.
    fn set_json_fields(&mut self, ctx: &Context, fields: &[(String, Value)]) -> Result<(), String> {
        let before = (self.chosen, self.choice, self.apply_to_all);
        for (field, value) in fields {
            if let Err(refusal) = self.set_json_field(ctx, field, value.clone()) {
                (self.chosen, self.choice, self.apply_to_all) = before;
                return Err(refusal);
            }
        }
        Ok(())
    }
}
