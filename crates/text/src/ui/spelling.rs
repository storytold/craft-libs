//! [`CheckSpellingDialog`]: Edit › Check Spelling on the dialog stack, and [`SpellingSettings`], the user's
//! dictionary as a settings section.
//!
//! The dialog walks a list of misspellings the app found (with [`crate::spell::Dictionary`] over its text objects).
//! Each button the app has to act on comes back from [`CheckSpellingDialog::take_action`]; the app changes its text,
//! finds the misspellings again and hands the dialog the new list with [`CheckSpellingDialog::set_items`]:
//!
//! ```ignore
//! dialogs.open(CheckSpellingDialog::new(find_misspellings(doc, false, &[])));
//! // each pass, while open:
//! if let Some(dialog) = dialogs.get_mut::<CheckSpellingDialog>() {
//!     if let Some(action) = dialog.take_action() {
//!         run_spelling_action(doc, &action, &mut settings);
//!         dialog.set_items(find_misspellings(doc, dialog.all_layers_checked(), dialog.ignored()));
//!     }
//! }
//! let _ = dialogs.take::<CheckSpellingDialog>(); // Done or the close box
//! ```

use std::cell::Cell;
use std::ops::Range;

use craft_behavior::{Selection, SelectionChange, keyed};
use craft_host::Section;
use craft_theme::variant::Tone;
use craft_ui::choice::Checkbox;
use craft_ui::contract::{
    Bind, CollectionEvent, NoValue, Outcome, Pad, Props as _, SelectMode, Show as _, ShowCollection as _, ShowContainer as _, Sizing,
};
use craft_ui::dialog::{ButtonPlace, Dialog, DialogId, DialogOutput, DialogResult, DialogStack, FieldRefusal, StackDialog, dialog_id};
use craft_ui::display::{Shade, Text};
use craft_ui::form::{Field, FieldGroup};
use craft_ui::list::{List, ListRow};
use craft_ui::notices::{Notice, NoticeLayout};
use craft_ui::runtime::env::{Env, Label};
use craft_ui::runtime::focus::{self, FocusTarget};
use craft_ui::runtime::overlay::CloseReason;
use craft_ui::sections::{DialogRole, FooterButton};
use craft_ui::style::{SurfaceKind, TypeRole};
use craft_ui::text::TextField;
use egui::{Context, Response, Ui};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

#[cfg(feature = "suite")]
pub(crate) mod stories;

craft_ui::words! {
    /// The dialog's words, English by default.
    pub struct CheckSpellingWords {
        title: "checkSpelling.title" = "Check Spelling";
        not_in_dictionary: "checkSpelling.notInDictionary" = "Not in Dictionary:";
        repeated: "checkSpelling.repeated" = "Repeated Word:";
        delete: "checkSpelling.delete" = "Delete Repeated Word";
        change_to: "checkSpelling.changeTo" = "Change To:";
        suggestions: "checkSpelling.suggestions" = "Suggestions:";
        all_layers: "checkSpelling.allLayers" = "Check All Layers";
        complete: "checkSpelling.complete" = "Spell check complete.";
        done: "checkSpelling.done" = "Done";
        ignore: "checkSpelling.ignore" = "Ignore";
        ignore_all: "checkSpelling.ignoreAll" = "Ignore All";
        change: "checkSpelling.change" = "Change";
        change_all: "checkSpelling.changeAll" = "Change All";
        add: "checkSpelling.add" = "Add";
    }
}

/// How many suggestions the app asks [`Dictionary::suggest`](crate::spell::Dictionary::suggest) for.
pub const SUGGESTION_COUNT: usize = 8;

/// The rows the suggestions list is at least tall, with fewer suggestions or none.
const MIN_SUGGESTION_ROWS: u16 = 5;

/// A button of the side column, or a body change, that the dialog or the app acts on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Press {
    Ignore,
    IgnoreAll,
    Change,
    ChangeAll,
    Add,
    /// Check All Layers changed to this.
    Relist(bool),
}

/// The user's dictionary, saved under `[spelling]`. Words are kept as added; read them through
/// [`UserWords::from_words`](crate::spell::UserWords::from_words).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
#[non_exhaustive]
pub struct SpellingSettings {
    /// The words the user added.
    pub user_words: Vec<String>,
}

impl Section for SpellingSettings {
    const KEY: &'static str = "spelling";
}

/// One misspelling in the app's text.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct SpellingItem {
    /// The text object holding it (the layer id, for example).
    pub object: u64,
    /// Range of the word in the units supplied by the app; the dialog never slices text with it.
    pub range: Range<usize>,
    /// Range Delete removes, in the app's units; the dialog never slices text with it.
    pub delete: Option<Range<usize>>,
    /// The misspelled word.
    pub word: String,
    /// At most [`SUGGESTION_COUNT`], best first.
    pub suggestions: Vec<String>,
    /// The sentence's text before the word; empty with `after` for the word alone.
    pub before: String,
    /// The sentence's text after the word.
    pub after: String,
    /// Optional display text for the language used to check this word.
    language_label: Option<String>,
}

/// A button the app acts on. Ignore is the dialog's own (it moves to the next item).
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum SpellingAction {
    /// Delete a repeated word using its app-supplied deletion range.
    #[non_exhaustive]
    Delete {
        /// The repeated item to delete.
        item: SpellingItem,
    },
    /// Replace this one occurrence with `to`.
    #[non_exhaustive]
    Change {
        /// The misspelling to replace.
        item: SpellingItem,
        /// The replacement text.
        to: String,
    },
    /// Replace the listed `item`'s word with `to`: in that occurrence's text object, or in every text object when
    /// `all_layers`.
    #[non_exhaustive]
    ChangeAll {
        /// The listed misspelling the button was pressed on.
        item: SpellingItem,
        /// The replacement text.
        to: String,
        /// Whether to change it in every text object, not only the current one.
        all_layers: bool,
    },
    /// Add `word` to the user's dictionary ([`SpellingSettings`]).
    Add(String),
    /// Ignore reports the item it skipped; the dialog still moves to the next item itself.
    Ignore(SpellingItem),
    /// Find the misspellings again: Ignore All added a word to [`CheckSpellingDialog::ignored`],
    /// or Check All Layers changed.
    Relist,
}

impl SpellingItem {
    /// Marks a repeated word with the range Delete removes, in the app's units.
    #[must_use]
    pub fn repeated(mut self, delete: Range<usize>) -> Self {
        self.delete = Some(delete);
        self
    }

    /// The misspelling `word` at `range` of the text object `object`, with the `suggestions` best first.
    pub fn new(object: u64, range: Range<usize>, word: impl Into<String>, suggestions: Vec<String>) -> Self {
        SpellingItem {
            object,
            range,
            delete: None,
            word: word.into(),
            suggestions,
            before: String::new(),
            after: String::new(),
            language_label: None,
        }
    }

    /// Shows the caller's localized language label for this result. Items without a label keep the default layout.
    #[must_use]
    pub fn language_label(mut self, label: impl Into<String>) -> Self {
        self.language_label = Some(label.into());
        self
    }

    /// Sets the sentence's text before and after the word.
    #[must_use]
    pub fn context(mut self, before: impl Into<String>, after: impl Into<String>) -> Self {
        self.before = before.into();
        self.after = after.into();
        self
    }
}

/// What a spelling dialog reports.
#[derive(Debug)]
#[non_exhaustive]
pub struct SpellingOutput {
    /// The dialog's response.
    pub response: Response,
    /// How the dialog closed in this pass (Done, Escape or the close action); `None` while it stays open.
    pub closed: Option<CloseReason>,
}

impl Outcome for SpellingOutput {
    type Value = NoValue;

    fn response(&self) -> &Response {
        &self.response
    }
}

/// The scope of a spelling check and its Change All action.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum SpellingScope {
    /// Offers Check All Layers to choose the scope.
    #[default]
    Layers,
    /// Checks the document without a layer checkbox; Change All includes every text object.
    Document,
}

/// Edit › Check Spelling. Photoshop's layout: at the left, "Not in Dictionary:" with the word (read only),
/// "Change To:" (a text field, opening with the first suggestion, or with the word itself when it has none),
/// "Suggestions:" (a list), Check All Layers, and "Spell check complete." once the list is empty; at the right, a column
/// of Done and the buttons Ignore, Ignore All, Change, Change All and Add, which are disabled when the list is empty.
///
/// - Each time a word comes up (when the dialog opens and each time it moves on), Change To takes the keyboard with its
///   whole text selected, so typing replaces it.
/// - A click on a suggestion puts it in Change To; a double click or Enter on the list also changes.
/// - Done is the default button: Enter runs it, also from Change To (where it does not change the word), and a
///   focused button keeps its own Enter. Escape and the close action are Done too (nothing to undo: every change was
///   made as it was asked for). Tab walks Change To, the suggestions (one stop, arrows inside), the check
///   box and the buttons.
/// - Result: `()`; every close from inside (Done, Escape, the close action, automation's confirm) is
///   [`DialogResult::Ok`], and a close from outside is `Cancel`.
/// - Automation fields: `word` and `count` (read only), `changeTo`, and `allLayers` under [`SpellingScope::Layers`]
///   (it reads `false` and takes no input while [`all_layers_locked`](Self::all_layers_locked)).
#[derive(Clone, Debug, PartialEq, craft_ui::contract::Pattern)]
pub struct CheckSpellingDialog {
    key: Option<String>,
    items: Vec<SpellingItem>,
    index: usize,
    /// Ignore All words for this check.
    ignored: Vec<String>,
    change_to: String,
    /// The remembered Check All Layers state; a locked check box shows it unticked but keeps this.
    all_layers: bool,
    /// Check All Layers is greyed and unticked: the app scoped this check itself.
    all_layers_locked: bool,
    scope: SpellingScope,
    note: Option<Label>,
    modeless: bool,
    action: Option<SpellingAction>,
    open: bool,
    /// The item Change To last took the keyboard for: a different current item takes it again.
    focused_for: Option<SpellingItem>,
}

/// What Change To opens with for `item`: its first suggestion, or the word itself when it has none. A repeated word
/// (Delete) keeps an empty field without suggestions.
fn change_to_for(item: Option<&SpellingItem>) -> String {
    let Some(item) = item else { return String::new() };
    match item.suggestions.first() {
        Some(first) => first.clone(),
        None if item.delete.is_none() => item.word.clone(),
        None => String::new(),
    }
}

impl CheckSpellingDialog {
    /// Associates the host's result, including cancellation, with this command key.
    #[must_use]
    pub fn key(mut self, key: String) -> Self {
        self.key = Some(key);
        self
    }

    /// Chooses the check's scope; Document hides and refuses the allLayers field.
    #[must_use]
    pub fn scope(mut self, scope: SpellingScope) -> Self {
        self.scope = scope;
        self
    }

    /// Sets a muted caption at the end of the dialog body.
    #[must_use]
    pub fn note(mut self, note: impl Into<Label>) -> Self {
        self.set_note(Some(note.into()));
        self
    }

    /// Sets or removes the muted caption at the end of the dialog body.
    pub fn set_note(&mut self, note: Option<Label>) {
        self.note = note;
    }

    /// The item currently shown, for the app to reveal in its document: the one at its position in the list, or
    /// `None` when the list is empty or the walk has passed its end. Ignore moves to the next one. [`set_items`](Self::set_items)
    /// keeps the position, so after an action that drops only the handled word the same position shows the next
    /// misspelling; a list that drops other words before the position (Change All) or ends before it leaves the app to
    /// read what that position now shows, and toggling Check All Layers resets the position before the list is set.
    pub fn current(&self) -> Option<&SpellingItem> {
        self.items.get(self.index)
    }

    /// Keeps the document editable behind the dialog; the default is modal.
    #[must_use]
    pub fn modeless(mut self) -> Self {
        self.modeless = true;
        self
    }

    /// The misspellings the dialog lists.
    pub fn items(&self) -> &[SpellingItem] {
        &self.items
    }

    /// Over `items` from a first search (the current layer: Check All Layers off).
    pub fn new(items: Vec<SpellingItem>) -> Self {
        let change_to = change_to_for(items.first());
        CheckSpellingDialog {
            key: None,
            items,
            index: 0,
            ignored: Vec::new(),
            change_to,
            all_layers: false,
            all_layers_locked: false,
            scope: SpellingScope::Layers,
            note: None,
            modeless: false,
            action: None,
            open: true,
            focused_for: None,
        }
    }

    /// Open with Check All Layers on.
    #[must_use]
    pub fn all_layers(mut self, on: bool) -> Self {
        self.all_layers = on;
        self
    }

    /// Greys Check All Layers and shows it unticked, for a check whose scope the app chose itself (for example only
    /// the text being edited, from the caret or in the selection). The remembered state stays as it was:
    /// [`all_layers_checked`](Self::all_layers_checked) still reports it, for the app to keep for its next check, while
    /// Change All and the `allLayers` field act as if the box were off and the box takes no input.
    #[must_use]
    pub fn all_layers_locked(mut self, locked: bool) -> Self {
        self.all_layers_locked = locked;
        self
    }

    /// Whether Check All Layers is greyed and shown unticked ([`all_layers_locked`](Self::all_layers_locked)).
    pub fn is_all_layers_locked(&self) -> bool {
        self.all_layers_locked
    }

    /// Whether this check covers every layer: Check All Layers is on and not locked.
    fn checks_all_layers(&self) -> bool {
        self.all_layers && !self.all_layers_locked
    }

    /// The button pressed this pass that the app must run, once.
    pub fn take_action(&mut self) -> Option<SpellingAction> {
        self.action.take()
    }

    /// Replaces the list and shows its first item (Change To from its first suggestion): a host that walks its text
    /// itself hands the dialog the words from its current place.
    pub fn restart(&mut self, items: Vec<SpellingItem>) {
        self.action = None;
        self.index = 0;
        self.set_items(items);
    }

    /// The misspellings found again after an action. The dialog keeps its position in the list (after Change, Ignore
    /// All and Add those words are gone, so the same position is the next misspelling; earlier ones skipped with
    /// Ignore stay skipped), except after Check All Layers changed, when it starts from the first. Change To gets the
    /// current item's first suggestion.
    pub fn set_items(&mut self, items: Vec<SpellingItem>) {
        self.items = items;
        self.change_to = change_to_for(self.items.get(self.index));
    }

    /// Whether Check All Layers is on: the remembered state, also while
    /// [`all_layers_locked`](Self::all_layers_locked) shows the box unticked.
    pub fn all_layers_checked(&self) -> bool {
        self.all_layers
    }

    /// Sets Check All Layers to `on`. A change starts the list again and asks the app to find the misspellings anew;
    /// the check box and automation both come here. A locked check box keeps its state.
    fn relist_all_layers(&mut self, on: bool) {
        if !self.all_layers_locked && self.all_layers != on {
            self.all_layers = on;
            self.index = 0;
            self.action = Some(SpellingAction::Relist);
        }
    }

    /// The words Ignore All added during this check, for the app's next search to skip.
    pub fn ignored(&self) -> &[String] {
        &self.ignored
    }

    /// Shows the dialog.
    pub fn show(&mut self, ui: &mut Ui) -> SpellingOutput {
        let words = Env::of(ui).words::<CheckSpellingWords>();
        let item = self.current().cloned();
        let has_item = item.is_some();
        let repeated = item.as_ref().is_some_and(|item| item.delete.is_some());
        let word_label = if repeated { &words.repeated } else { &words.not_in_dictionary };
        let body_press = Cell::new(None::<Press>);
        let focus_change_to = item.is_some() && item != self.focused_for;
        let focused_change_to = Cell::new(false);
        let CheckSpellingDialog { change_to, all_layers, all_layers_locked, scope, note, modeless, open, .. } = self;
        let all_layers_locked = *all_layers_locked;

        let actions = [
            (&words.ignore, Press::Ignore),
            (&words.ignore_all, Press::IgnoreAll),
            (if repeated { &words.delete } else { &words.change }, Press::Change),
            (&words.change_all, Press::ChangeAll),
            (&words.add, Press::Add),
        ];
        let buttons = std::iter::once(FooterButton::new(words.done.clone(), DialogRole::Accept)).chain(actions.iter().map(|(label, press)| {
            let enabled = has_item && (!repeated || !matches!(press, Press::ChangeAll | Press::Add));
            FooterButton::new((*label).clone(), DialogRole::Other).stays_open(true).enabled(enabled)
        }));
        let mut dialog =
            Dialog::new(words.title.clone()).button_place(ButtonPlace::Side).buttons(buttons).close_on_enter(true).opened(Bind::bound(open));
        if *modeless {
            dialog = dialog.modeless();
        }
        let shown = dialog.show(ui, |ui, _| {
            let word = item.as_ref().map_or_else(String::new, |i| i.word.clone());
            FieldGroup::new(words.title.clone()).show(ui, |ui, _| {
                Field::new(word_label.clone()).id_salt("word").show(ui, |ui, _| {
                    // PLAN: plan error: no display component accepts styled spans for the spelling context's emphasized word.
                    match item.as_ref().filter(|i| !i.before.is_empty() || !i.after.is_empty()) {
                        Some(i) => {
                            Text::new(format!("{}{}{}", i.before, i.word, i.after)).show(ui);
                        }
                        None => {
                            TextField::new(word_label.clone(), Bind::given(word.clone())).enabled(false).show(ui);
                        }
                    }
                });
                Field::new(words.change_to.clone()).id_salt("change-to").show(ui, |ui, _| {
                    let field =
                        TextField::new(words.change_to.clone(), Bind::bound(&mut *change_to)).enabled(has_item).select_all(focus_change_to).show(ui);
                    if focus_change_to {
                        // Asked each pass until the field holds the keyboard, so the dialog's own first focus and a
                        // measuring pass do not drop it.
                        focus::request(ui.ctx(), FocusTarget::Id(field.response.id));
                        focused_change_to.set(focus::is_focused(ui.ctx(), field.response.id));
                    }
                });
            });
            Text::new(words.suggestions.clone()).show(ui);
            let suggestions: &[String] = item.as_ref().map_or(&[], |i| i.suggestions.as_slice());
            let positions: Vec<usize> = (0..suggestions.len()).collect();
            let source = keyed(&positions, |at: &usize| *at);
            let mut selection = suggestions.iter().position(|s| s.as_str() == change_to.as_str()).map_or_else(Selection::default, Selection::single);
            let events = List::new(words.suggestions.clone())
                .select(SelectMode::Single)
                .sizing(Sizing::FillWidth)
                .surface(SurfaceKind::Sunken)
                .pad(Pad::Control)
                .natural_height(true)
                .min_rows(MIN_SUGGESTION_ROWS)
                .selection(Bind::bound(&mut selection))
                .show_items(ui, &source, &mut |at, _| ListRow::new(suggestions[*at].clone()))
                .events;
            for event in events {
                match event {
                    CollectionEvent::Selection { change: SelectionChange::Set(rows), .. } => {
                        if let Some(row) = rows.last() {
                            change_to.clone_from(&suggestions[*row]);
                        }
                    }
                    CollectionEvent::Activate(row) => {
                        change_to.clone_from(&suggestions[row]);
                        body_press.set(Some(Press::Change));
                    }
                    _ => {}
                }
            }
            if let Some(label) = item.as_ref().and_then(|item| item.language_label.as_ref()) {
                Text::new(label.clone()).show(ui);
            }
            if *scope == SpellingScope::Layers {
                // Locked, the box shows unticked and greyed; the remembered state stays in `all_layers`.
                let shown = *all_layers && !all_layers_locked;
                let mut checked = shown;
                Checkbox::new(Bind::bound(&mut checked)).label(words.all_layers.clone()).enabled(!all_layers_locked).show(ui);
                if !all_layers_locked && checked != shown {
                    body_press.set(Some(Press::Relist(checked)));
                }
            }
            if !has_item {
                Notice::new(Tone::Neutral, words.complete.clone()).layout(NoticeLayout::Centred).show(ui);
            }
            if let Some(note) = note {
                Text::new(note.clone()).role(TypeRole::Caption).shade(Shade::Muted).show(ui);
            }
        });
        let DialogOutput { response, closed, picked } = shown.output;
        if focused_change_to.get() {
            self.focused_for.clone_from(&item);
        }
        let button_press = picked.and_then(|at| actions.get(at.checked_sub(1)?)).map(|(_, which)| *which);

        match body_press.get().or(button_press) {
            Some(Press::Ignore) => {
                if let Some(item) = item {
                    self.action = Some(SpellingAction::Ignore(item));
                }
                self.index = (self.index + 1).min(self.items.len());
                self.change_to = change_to_for(self.items.get(self.index));
            }
            Some(Press::IgnoreAll) => {
                if let Some(item) = &item {
                    self.ignored.push(item.word.clone());
                    self.action = Some(SpellingAction::Relist);
                }
            }
            Some(Press::Change) => {
                if let Some(item) = item {
                    self.action =
                        Some(if repeated { SpellingAction::Delete { item } } else { SpellingAction::Change { item, to: self.change_to.clone() } });
                }
            }
            Some(Press::ChangeAll) => {
                if let Some(item) = item.filter(|_| !repeated) {
                    self.action = Some(SpellingAction::ChangeAll {
                        item,
                        to: self.change_to.clone(),
                        all_layers: self.scope == SpellingScope::Document || self.checks_all_layers(),
                    });
                }
            }
            Some(Press::Add) => {
                if let Some(item) = item.filter(|_| !repeated) {
                    self.action = Some(SpellingAction::Add(item.word));
                }
            }
            Some(Press::Relist(on)) => self.relist_all_layers(on),
            None => {}
        }
        SpellingOutput { response, closed }
    }
}

impl StackDialog for CheckSpellingDialog {
    type Result = ();

    fn key(&self) -> Option<&str> {
        self.key.as_deref()
    }

    /// Whether the document stays editable behind the dialog.
    fn modeless(&self) -> bool {
        self.modeless
    }

    fn id(&self) -> DialogId {
        dialog_id("check-spelling")
    }

    fn show(&mut self, ui: &mut Ui, _: &DialogStack) -> Option<DialogResult<()>> {
        let shown = CheckSpellingDialog::show(self, ui);
        shown.closed.map(|_| DialogResult::Ok(()))
    }

    fn json_fields(&self) -> Option<Value> {
        let word = self.current().map(|item| item.word.as_str());
        let mut fields = json!({ "word": word, "changeTo": self.change_to, "count": self.items.len() });
        if self.scope == SpellingScope::Layers {
            fields["allLayers"] = json!(self.checks_all_layers());
        }
        Some(fields)
    }

    fn set_json_field(&mut self, _: &Context, field: &str, value: Value) -> Result<(), String> {
        match field {
            "changeTo" => {
                if self.items.is_empty() {
                    return Err("`changeTo` takes no input: the list of misspellings is empty".to_owned());
                }
                let text = value.as_str().ok_or_else(|| FieldRefusal::Rejects(&value).message(field))?;
                self.change_to = text.to_owned();
                Ok(())
            }
            "allLayers" if self.scope == SpellingScope::Layers => {
                if self.all_layers_locked {
                    return Err(FieldRefusal::Inactive.message(field));
                }
                let on = value.as_bool().ok_or_else(|| FieldRefusal::Rejects(&value).message(field))?;
                self.relist_all_layers(on);
                Ok(())
            }
            "word" | "count" => Err(FieldRefusal::ReadOnly.message(field)),
            _ => Err(FieldRefusal::Unknown.message(field)),
        }
    }

    /// Sets the fields in turn, each over the values the ones before it left. A refusal puts back Change To, Check All
    /// Layers, the misspelling shown and the action the app has not taken as they were before the first, so the app is
    /// not asked for a new list.
    fn set_json_fields(&mut self, ctx: &Context, fields: &[(String, Value)]) -> Result<(), String> {
        let before = (self.change_to.clone(), self.all_layers, self.index, self.action.clone());
        for (field, value) in fields {
            if let Err(refusal) = self.set_json_field(ctx, field, value.clone()) {
                (self.change_to, self.all_layers, self.index, self.action) = before;
                return Err(refusal);
            }
        }
        Ok(())
    }

    fn confirm(&mut self, _: &Context) -> Option<()> {
        Some(())
    }
}
